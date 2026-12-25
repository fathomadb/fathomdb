//! Slice 75 (`ALMOST-ESCAPE-HUNT`, FathomDB 0.8.39) — Pre-tag adversarial &
//! 2-core stress test suite covering `P75-0`, `P75-1`, `P75-2`, `P75-3`, and `P75-5`.
//!
//! Runnable unconditionally under `--features "operator test-hooks"` (including
//! via `scripts/check-low-core-concurrency.sh --target slice75_almost_escape_hunt`).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    inspect_data_plane_integrity, ArtifactRevisionId, CanonicalHash, CollapseOptions,
    DataPlaneIntegrityRequestV1, DependencyTraceDirectionV1, DependencyTraceRequestV1,
    EmbedderChoice, Engine, EngineConfig, EngineError, EvidenceErrorReasonV1, EvidenceRefV1,
    EvidenceResolveManyRequestV1, EvidenceResolveRequestV1, EvidenceSearchRequestV1, Filter,
    FrozenReadErrorReason, GraphArmOptions, GraphEvidenceRefV1, GraphEvidenceResolveRequestV1,
    GraphExpandRequestV1, GraphReadContextV1, GraphSeedMode, GraphSeedV1, GraphTruncationReasonV1,
    HistogramSnapshot, IdSpace, InitialState, PageErrorReason, PageRequestV1, PreparedWrite,
    ProjectionFts, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyComparisonOp,
    PropertyEntityClass, PropertyMap, PropertyPredicate, PropertyValue, ProvenancedEdgeV1,
    ProvenancedNodeV1, ReadContextV1, ReadView, ScopePolicy, SearchFilter, SnippetOptions,
    SourceId, SourceLocator, SourceRevisionId, SourceVersionId, SyncMode, TestEmbedderChoice,
    TraversalDirection, WriteProvenanceV1,
};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

/// Lowercase hex encoder matching `frozen_read::hex_encode` and `graph_expand::cursor`.
fn hex_encode(input: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Lowercase hex decoder matching `frozen_read::hex_decode` and `graph_expand::cursor`.
fn hex_decode(input: &str) -> Vec<u8> {
    assert_eq!(input.len() % 2, 0, "hex segment must have even length: {input}");
    fn nibble(b: u8) -> u8 {
        match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            other => panic!("unexpected non-lowercase-hex byte: {other}"),
        }
    }
    input.as_bytes().chunks_exact(2).map(|pair| (nibble(pair[0]) << 4) | nibble(pair[1])).collect()
}

fn make_filter(kind: Option<&str>, preds: Vec<PropertyPredicate>) -> SearchFilter {
    let mut filter = SearchFilter::default();
    filter.kind = kind.map(str::to_string);
    filter.property_predicates = preds;
    filter
}

/// Process-wide serialization lock for all tests touching `CatalogTestOverrideGuard`
/// statics (`set_catalog_*_for_test`) or concurrently calling `read_catalog()`.
static CATALOG_OVERRIDE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug)]
struct ConstantUnitEmbedder;

impl Embedder for ConstantUnitEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s75-const-unit", "v1", 4)
    }

    fn embed(&self, _text: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![1.0, 0.0, 0.0, 0.0])
    }
}

#[derive(Debug)]
struct SlowDeterministicEmbedder {
    delay: Duration,
    calls: Arc<AtomicUsize>,
}

impl Embedder for SlowDeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s75-slow-det", "v1", 4)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        thread::sleep(self.delay);
        self.calls.fetch_add(1, Ordering::Relaxed);
        let b = text.bytes().fold(1u32, |acc, x| acc.wrapping_mul(31).wrapping_add(u32::from(x)));
        let v0 = ((b & 0xff) as f32 + 1.0) / 256.0;
        let v1 = (((b >> 8) & 0xff) as f32 + 1.0) / 256.0;
        let norm = (v0 * v0 + v1 * v1).sqrt();
        Ok(vec![v0 / norm, v1 / norm, 0.0, 0.0])
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn prop_map(entries: impl IntoIterator<Item = (&'static str, PropertyValue)>) -> PropertyMap {
    entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn make_node(
    kind: &str,
    body: &str,
    logical_id: &str,
    source: &str,
    properties: Option<PropertyMap>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.into(),
        body: body.into(),
        logical_id: Some(logical_id.into()),
        source_id: SourceId::new(source).expect("valid source_id"),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties,
    }
}

fn make_edge(
    kind: &str,
    from: &str,
    to: &str,
    logical_id: &str,
    source: &str,
    properties: Option<PropertyMap>,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.into(),
        from: from.into(),
        to: to.into(),
        body: None,
        logical_id: Some(logical_id.into()),
        source_id: SourceId::new(source).expect("valid source_id"),
        confidence: None,
        t_valid: None,
        t_invalid: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties,
    }
}

fn assert_histogram_invariants(name: &str, h: &HistogramSnapshot) {
    let bucket_sum: u64 = h.buckets.iter().copied().sum();
    assert_eq!(bucket_sum, h.count, "{name}: sum(buckets) ({bucket_sum}) != count ({})", h.count);
    if let Some(mean) = h.sum_us.checked_div(h.count) {
        assert!(h.max_us >= mean, "{name}: max_us ({}) < mean ({mean})", h.max_us);
        let p100 = h.percentile_upper_us(1.0).expect("non-empty p1.0");
        assert!(p100 >= h.max_us, "{name}: p1.0 ({p100}) < max_us ({})", h.max_us);
        let qs = [0.0_f64, 0.25, 0.5, 0.9, 0.99, 1.0];
        let mut prev = 0u64;
        for q in qs {
            let val = h.percentile_upper_us(q).expect("valid quantile");
            assert!(val >= prev, "{name}: non-monotonic quantile at p={q}: {val} < {prev}");
            prev = val;
        }
    } else {
        assert_eq!(h.sum_us, 0, "{name}: count == 0 must imply sum_us == 0");
        assert_eq!(h.max_us, 0, "{name}: count == 0 must imply max_us == 0");
        assert_eq!(h.percentile_upper_us(0.5), None);
    }
}

#[cfg(target_os = "linux")]
fn linux_rss_kib() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn linux_open_fd_count() -> usize {
    std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn linux_thread_count() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
    status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0)
}

fn eval_reference_oracle(props: Option<&PropertyMap>, pred: &PropertyPredicate) -> bool {
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            let Some(lhs) = props.and_then(|m| m.get(key)) else {
                return false;
            };
            let cmp_ord = |ord: std::cmp::Ordering| match op {
                PropertyComparisonOp::Eq => ord == std::cmp::Ordering::Equal,
                PropertyComparisonOp::Ne => ord != std::cmp::Ordering::Equal,
                PropertyComparisonOp::Lt => ord == std::cmp::Ordering::Less,
                PropertyComparisonOp::Lte => ord != std::cmp::Ordering::Greater,
                PropertyComparisonOp::Gt => ord == std::cmp::Ordering::Greater,
                PropertyComparisonOp::Gte => ord != std::cmp::Ordering::Less,
            };
            match (lhs, value) {
                (PropertyValue::String(a), PropertyValue::String(b)) => cmp_ord(a.cmp(b)),
                (PropertyValue::Bool(a), PropertyValue::Bool(b)) => match op {
                    PropertyComparisonOp::Eq => a == b,
                    PropertyComparisonOp::Ne => a != b,
                    _ => false,
                },
                (PropertyValue::Int(a), PropertyValue::Int(b)) => cmp_ord(a.cmp(b)),
                (PropertyValue::Float(a), PropertyValue::Float(b)) => {
                    let an = if *a == 0.0 { 0.0 } else { *a };
                    let bn = if *b == 0.0 { 0.0 } else { *b };
                    an.partial_cmp(&bn).is_some_and(cmp_ord)
                }
                (PropertyValue::Int(a), PropertyValue::Float(b)) => {
                    let bn = if *b == 0.0 { 0.0 } else { *b };
                    (*a as f64).partial_cmp(&bn).is_some_and(cmp_ord)
                }
                (PropertyValue::Float(a), PropertyValue::Int(b)) => {
                    let an = if *a == 0.0 { 0.0 } else { *a };
                    an.partial_cmp(&(*b as f64)).is_some_and(cmp_ord)
                }
                _ => false,
            }
        }
        PropertyPredicate::In { key, values } => values.iter().any(|v| {
            eval_reference_oracle(
                props,
                &PropertyPredicate::Compare {
                    key: key.clone(),
                    op: PropertyComparisonOp::Eq,
                    value: v.clone(),
                },
            )
        }),
        PropertyPredicate::And(children) => {
            children.iter().all(|c| eval_reference_oracle(props, c))
        }
        PropertyPredicate::Or(children) => children.iter().any(|c| eval_reference_oracle(props, c)),
    }
}

// ============================================================================
// P75-0: Slice 20 Remediation Regression & Stress Probes (EXT-P2-03, EXT-P2-06)
// ============================================================================

#[test]
fn s75_p0_packed_vector_active_mask_popcount_corruption_and_boundaries() {
    let dir = tempdir().expect("tempdir");

    // 1. Valid active row counts across exact word boundaries: 0, 63, 64, 65, 128.
    for count in [0usize, 63, 64, 65, 128] {
        let db = dir.path().join(format!("p0_boundary_{count}.sqlite"));
        let engine = Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(ConstantUnitEmbedder)),
            EngineConfig::default(),
        )
        .expect("open boundary engine")
        .engine;
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "vec_doc".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    source: None,
                }],
                &[],
            )
            .expect("configure vector projection");
        if count > 0 {
            let writes: Vec<PreparedWrite> = (0..count)
                .map(|i| {
                    make_node(
                        "doc",
                        &format!("packed boundary needle item {i}"),
                        &format!("b-{i}"),
                        "src:p0",
                        None,
                    )
                })
                .collect();
            engine.write(&writes).expect("write boundary rows");
            engine.drain(30_000).expect("drain boundary vectors");
        }
        let res = engine
            .search_filtered_with_limit(
                "packed boundary needle",
                Some(make_filter(Some("doc"), vec![])),
                100,
            )
            .expect("search boundary store");
        assert_eq!(res.results.len(), count.min(100), "count mismatch at boundary {count}");
        engine.close().expect("close boundary engine");

        let dpi = inspect_data_plane_integrity(
            &db,
            DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
        )
        .expect("inspect boundary store");
        assert!(dpi.findings.is_empty(), "boundary {count} store must pass DPI cleanly: {dpi:?}");
        let conn = rusqlite::Connection::open(&db).expect("open sqlite");
        let sql_vec_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0))
            .expect("count _fathomdb_vector_rows");
        assert_eq!(sql_vec_count as usize, count);
    }

    // 2. Corrupt active_mask popcount in BOTH directions (> live_count and < live_count).
    for (label, mutate_extra_bit) in [("popcount_gt_live", true), ("popcount_lt_live", false)] {
        let db = dir.path().join(format!("p0_corrupt_{label}.sqlite"));
        let engine = Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(ConstantUnitEmbedder)),
            EngineConfig::default(),
        )
        .expect("open corrupt test engine")
        .engine;
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "vec_doc".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    source: None,
                }],
                &[],
            )
            .expect("configure vector");
        let writes: Vec<PreparedWrite> = (0..10)
            .map(|i| {
                make_node(
                    "doc",
                    &format!("corrupt mask row {i}"),
                    &format!("c-{i}"),
                    if i == 0 { "src:c0" } else { "src:c" },
                    None,
                )
            })
            .collect();
        engine.write(&writes).expect("write initial rows");
        engine.drain(30_000).expect("drain initial rows");
        // Erase c-0 so packed chunk has row_count=10, live_count=9 (one cleared slot in active_mask).
        engine.erase_source("src:c0").expect("erase c-0 to create inactive slot");
        engine.drain(30_000).expect("drain after erase");
        engine.close().expect("close before corruption");

        // Directly corrupt `_fathomdb_vector_chunks.active_mask` on disk.
        {
            let conn = rusqlite::Connection::open(&db).expect("open sqlite for corruption");
            let (chunk_id, row_count, live_count, mut mask): (i64, usize, usize, Vec<u8>) = conn
                .query_row(
                    "SELECT chunk_id, row_count, live_count, active_mask FROM _fathomdb_vector_chunks LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .expect("read chunk row");
            assert!(
                row_count > live_count && live_count > 0,
                "need both active and inactive slots"
            );
            let mut flipped = false;
            for s in 0..row_count {
                let is_set = (mask[s >> 3] & (1u8 << (s & 7))) != 0;
                if mutate_extra_bit && !is_set {
                    mask[s >> 3] |= 1u8 << (s & 7);
                    flipped = true;
                    break;
                }
                if !mutate_extra_bit && is_set {
                    mask[s >> 3] &= !(1u8 << (s & 7));
                    flipped = true;
                    break;
                }
            }
            assert!(flipped, "failed to flip target bit for {label}");
            conn.execute(
                "UPDATE _fathomdb_vector_chunks SET active_mask = ?1 WHERE chunk_id = ?2",
                rusqlite::params![mask, chunk_id],
            )
            .expect("write corrupted active_mask");
        }

        // Data-plane integrity inspection MUST fail closed with non-clean findings (never clean).
        let dpi = inspect_data_plane_integrity(
            &db,
            DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
        )
        .expect("inspect corrupted store");
        assert!(
            !dpi.findings.is_empty(),
            "{label}: corrupted active_mask popcount must report findings: {dpi:?}"
        );

        // Reopen & append another vector: projection commit / validate_active_mask_popcount must fail
        // closed (zero panic, recorded projection failure rather than silent corruption).
        let reopened = Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(ConstantUnitEmbedder)),
            EngineConfig::default(),
        )
        .expect("reopen corrupted store")
        .engine;
        reopened
            .write(&[make_node("doc", "append after mask corrupt", "c-extra", "src:c", None)])
            .expect("canonical write succeeds");
        let _ = reopened.drain(10_000);
        let snap = reopened.metrics_snapshot().expect("metrics snapshot");
        assert!(
            snap.projection_commit_failures > 0 || snap.projection_lag_rows.unwrap_or(0) > 0,
            "{label}: corrupted chunk upsert must fail closed without silently succeeding: {snap:?}"
        );
        reopened.close().expect("close reopened corrupted store");
    }
}

#[test]
fn s75_p0_snippet_and_fusion_high_match_density_parity() {
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("p0_snippet_fusion.sqlite");
    let engine = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open").engine;

    // Dense repeated-token bodies stressing snippet windowing and multi-term fusion.
    let repeated = "alpha beta gamma delta ".repeat(200);
    let writes: Vec<PreparedWrite> = (0..40)
        .map(|i| {
            make_node(
                "doc",
                &format!("doc-{i} {repeated} omega-{i}"),
                &format!("d-{i}"),
                "src:snip",
                None,
            )
        })
        .collect();
    engine.write(&writes).expect("write dense snippet docs");

    let mut snip_opts = SnippetOptions::default();
    snip_opts.max_bytes = 120;
    let res = engine
        .search_text_only_filtered_with_snippets(
            "alpha beta gamma delta",
            Some(make_filter(Some("doc"), vec![])),
            &ReadView::default(),
            40,
            Some(&snip_opts),
            None,
        )
        .expect("high-density snippet search");
    assert_eq!(res.results.len(), 40);
    let snips = res.snippets.as_ref().expect("snippets populated");
    assert_eq!(snips.len(), 40);
    for snip in snips {
        assert!(!snip.text.is_empty());
        assert!(
            snip.text.len() <= 256,
            "snippet text length {} must stay bounded near max_bytes",
            snip.text.len()
        );
    }
    engine.close().expect("close");
}

// ============================================================================
// P75-1: Slice 30 Lock-Free Telemetry, WAL Busy, Erasure & Zero-Echo Canaries
// ============================================================================

#[test]
fn s75_p1_telemetry_hammer_wal_busy_erasure_and_zero_echo_canaries() {
    let _cat_lock = CATALOG_OVERRIDE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("p1_telemetry.sqlite");

    let engine = Arc::new(
        Engine::open_with_choice(&db, EmbedderChoice::None).expect("open telemetry engine").engine,
    );

    // Positive control: fresh engine counters & histograms start at exact zero.
    let fresh = engine.metrics_snapshot().expect("fresh snapshot");
    assert_eq!(fresh.counters.queries, 0);
    assert_eq!(fresh.counters.writes, 0);
    assert_eq!(fresh.frozen_read_state_drifted_count, 0);
    assert_eq!(fresh.wal_checkpoint_busy_count, 0);
    assert!(fresh.erasure_incomplete_by_stage.is_empty());
    assert_eq!(fresh.owed_physical_erasures_count, Some(0));
    assert_histogram_invariants("fresh.write_commit", &fresh.write_commit);
    assert_histogram_invariants("fresh.writer_lock_wait", &fresh.writer_lock_wait);
    assert_histogram_invariants("fresh.embed_dispatch_wait", &fresh.embed_dispatch_wait);
    assert_histogram_invariants("fresh.reader_pool_wait", &fresh.reader_pool_wait);

    // Seed initial rows so readers have live content immediately.
    engine
        .write(&[make_node("doc", "telemetry seed document", "seed-0", "src:seed", None)])
        .expect("seed write");

    // 4 reader threads + 2 writer threads hammering concurrently.
    let stop = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::new();
    for r in 0..4usize {
        let eng = Arc::clone(&engine);
        let stop_flag = Arc::clone(&stop);
        handles.push(thread::spawn(move || {
            let mut iters = 0usize;
            while !stop_flag.load(Ordering::Relaxed) || iters < 15 {
                let _ = eng.search_text_only("telemetry");
                let cat = eng.read_catalog().expect("concurrent read_catalog");
                assert_eq!(cat.schema_version, 1);
                let snap = eng.metrics_snapshot().expect("concurrent metrics_snapshot");
                assert_histogram_invariants("concurrent.write_commit", &snap.write_commit);
                assert_histogram_invariants("concurrent.writer_lock_wait", &snap.writer_lock_wait);
                assert_histogram_invariants("concurrent.reader_pool_wait", &snap.reader_pool_wait);
                iters += 1;
                if iters >= 40 && r % 2 == 0 {
                    break;
                }
            }
        }));
    }
    for w in 0..2usize {
        let eng = Arc::clone(&engine);
        handles.push(thread::spawn(move || {
            for i in 0..25usize {
                eng.write(&[make_node(
                    "doc",
                    &format!("telemetry batch w{w} i{i}"),
                    &format!("w{w}-{i}"),
                    &format!("src:w{w}"),
                    None,
                )])
                .expect("concurrent write");
            }
        }));
    }
    // Wait for writers (last 2 handles), then signal readers to stop.
    let w2 = handles.pop().unwrap();
    let w1 = handles.pop().unwrap();
    w1.join().expect("writer 1");
    w2.join().expect("writer 2");
    stop.store(true, Ordering::Relaxed);
    for r in handles {
        r.join().expect("reader thread");
    }

    // Exact frozen_read_state_drifted_count == 3 (zero double-counting).
    let frozen = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: SearchFilter::default(),
        })
        .expect("freeze before drift");
    engine
        .write(&[make_node("doc", "drift trigger", "drift-1", "src:drift", None)])
        .expect("advance write boundary");
    let before_drift =
        engine.metrics_snapshot().expect("before drift").frozen_read_state_drifted_count;
    for _ in 0..3 {
        let err = engine
            .read_canonical_page(
                "doc",
                &frozen,
                &PageRequestV1 { schema_version: 1, limit: 10, cursor: None },
            )
            .expect_err("must drift");
        assert!(
            matches!(
                err,
                EngineError::FrozenRead(ref f) if f.reason == FrozenReadErrorReason::StateDrifted
            ),
            "expected StateDrifted, got {err:?}"
        );
    }
    let after_drift =
        engine.metrics_snapshot().expect("after drift").frozen_read_state_drifted_count;
    assert_eq!(
        after_drift - before_drift,
        3,
        "DEF-S75-01: read_canonical_page StateDrifted must increment frozen_read_state_drifted_count once per call"
    );

    // DEF-S75-01 coverage across graph_expand, graph_neighbors, and search_with_evidence preflight:
    {
        // Seed a small hub+edges for graph_neighbors / graph_expand drift checks.
        let mut g_seed = vec![make_node("hub", "drift hub", "dhub", "src:dhub", None)];
        for i in 0..4usize {
            g_seed.push(make_node(
                "leaf",
                &format!("dleaf {i}"),
                &format!("dl-{i}"),
                "src:dhub",
                None,
            ));
            g_seed.push(make_edge(
                "rel",
                "dhub",
                &format!("dl-{i}"),
                &format!("de-{i}"),
                "src:dhub",
                None,
            ));
        }
        engine.write(&g_seed).expect("write drift graph");
        let n_page1 = engine
            .graph_neighbors(
                "dhub",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(2),
                None,
            )
            .expect("neighbors page 1");
        let n_cur = n_page1.next_cursor.expect("neighbors cursor");
        let g_frozen = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: SearchFilter::default(),
            })
            .expect("freeze before graph/ev drift");
        // Advance write boundary so all three surfaces hit StateDrifted.
        engine
            .write(&[make_node("doc", "post-graph-freeze", "pgf-1", "src:pgf", None)])
            .expect("advance boundary");

        let d0 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert!(engine
            .graph_neighbors(
                "dhub",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(2),
                Some(&n_cur)
            )
            .is_err());
        let d1 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d1 - d0, 1, "DEF-S75-01: graph_neighbors cursor drift must increment frozen_read_state_drifted_count by 1");

        let g_req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("dhub")],
            },
            TraversalDirection::Outgoing,
            GraphReadContextV1::Frozen { schema_version: 1, context: g_frozen.clone() },
            1,
            10,
            100,
        );
        assert!(engine.graph_expand(&g_req).is_err());
        let d2 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d2 - d1, 1, "DEF-S75-01: graph_expand frozen drift must increment frozen_read_state_drifted_count by 1");

        let ev_req = EvidenceSearchRequestV1::new("telemetry".into(), g_frozen.clone());
        assert!(engine.search_with_evidence(&ev_req).is_err());
        let d3 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d3 - d2, 1, "DEF-S75-01: search_with_evidence preflight drift must increment frozen_read_state_drifted_count by 1");

        // Remaining DEF-S75-01 surfaces: binding preflight, resolve_evidence*, resolve_graph_evidence, trace_dependency.
        let err_preflight = engine
            .validate_frozen_read_context_for_binding_surface(&g_frozen, false)
            .expect_err("binding preflight must drift");
        assert!(matches!(
            err_preflight,
            EngineError::FrozenRead(ref f) if f.reason == FrozenReadErrorReason::StateDrifted
        ));
        let d4 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d4 - d3, 1, "DEF-S75-01: validate_frozen_read_context_for_binding_surface must increment frozen_read_state_drifted_count by 1");

        let dummy_ev_ref = EvidenceRefV1::new("fdbev1.00").expect("valid ref wrapper");
        let err_rev = engine
            .resolve_evidence(&EvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: dummy_ev_ref.clone(),
                context: g_frozen.clone(),
            })
            .expect_err("resolve_evidence must fail on drifted context");
        assert!(matches!(
            err_rev,
            EngineError::Evidence(ref e) if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ));
        let d5 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d5 - d4, 1, "DEF-S75-01: resolve_evidence drift must increment frozen_read_state_drifted_count by 1");

        let err_revm = engine
            .resolve_evidence_many(&EvidenceResolveManyRequestV1 {
                schema_version: 1,
                evidence_refs: vec![dummy_ev_ref],
                context: g_frozen.clone(),
            })
            .expect_err("resolve_evidence_many must fail on drifted context");
        assert!(matches!(
            err_revm,
            EngineError::Evidence(ref e) if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ));
        let d6 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d6 - d5, 1, "DEF-S75-01: resolve_evidence_many drift must increment frozen_read_state_drifted_count by 1");

        let dummy_gev_ref = GraphEvidenceRefV1::new("fdbgev1.00").expect("valid graph ref wrapper");
        let err_rgev = engine
            .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: dummy_gev_ref,
                context: g_frozen.clone(),
            })
            .expect_err("resolve_graph_evidence must fail on drifted context");
        assert!(matches!(
            err_rgev,
            EngineError::Evidence(ref e) if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ));
        let d7 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d7 - d6, 1, "DEF-S75-01: resolve_graph_evidence drift must increment frozen_read_state_drifted_count by 1");

        let trace_req = DependencyTraceRequestV1::new(
            "rev-drift-check",
            DependencyTraceDirectionV1::ToSource,
            g_frozen,
        )
        .expect("trace req");
        let err_trace =
            engine.trace_dependency(trace_req).expect_err("trace_dependency must drift");
        assert!(matches!(
            err_trace,
            EngineError::FrozenRead(ref f) if f.reason == FrozenReadErrorReason::StateDrifted
        ));
        let d8 = engine.metrics_snapshot().unwrap().frozen_read_state_drifted_count;
        assert_eq!(d8 - d7, 1, "DEF-S75-01: trace_dependency drift must increment frozen_read_state_drifted_count by 1");
    }

    // Deliberate wal_checkpoint_busy + erasure_incomplete_by_stage via pinned external RO reader.
    engine
        .write(&[make_node("doc", "erasable secret row", "erase-me", "src:erase-p1", None)])
        .expect("write erasable row");
    {
        let pin_conn =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("open pinning reader");
        pin_conn.execute_batch("BEGIN DEFERRED;").expect("begin deferred");
        let _pinned_cnt: i64 = pin_conn
            .query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0))
            .expect("pin wal snapshot");

        // Write fresh WAL frames while reader holds older WAL mark.
        engine
            .write(&[make_node("doc", "post-pin wal frame", "post-pin-1", "src:pin", None)])
            .expect("post-pin write");

        let busy_before = engine.metrics_snapshot().expect("busy before").wal_checkpoint_busy_count;
        let report = engine.truncate_wal().expect("truncate_wal under pinned wal");
        assert_ne!(report.busy, 0, "truncate_wal must observe busy != 0 under pinned reader");
        let busy_after = engine.metrics_snapshot().expect("busy after").wal_checkpoint_busy_count;
        assert_eq!(
            busy_after - busy_before,
            1,
            "wal_checkpoint_busy_count must increment exactly by 1 for 1 busy truncate_wal"
        );

        // Trigger ErasureIncomplete while WAL is still pinned by pin_conn.
        let erase_res = engine.erase_source("src:erase-p1");
        assert!(
            matches!(erase_res, Err(EngineError::ErasureIncomplete { .. })),
            "erase_source under pinned WAL must return ErasureIncomplete, got {erase_res:?}"
        );
        let inc_snap = engine.metrics_snapshot().expect("incomplete erasure snapshot");
        let inc_total: u64 = inc_snap.erasure_incomplete_by_stage.values().copied().sum();
        assert_eq!(
            inc_total, 1,
            "erasure_incomplete_by_stage must record exact 1 incomplete erasure: {:?}",
            inc_snap.erasure_incomplete_by_stage
        );

        pin_conn.execute_batch("ROLLBACK;").expect("release wal pin");
    }

    // Complete erasure after pin releases; verify owed_physical_erasures_count returns to 0.
    let retry_erase = engine.erase_source("src:erase-p1");
    assert!(retry_erase.is_ok(), "erase_source after pin release must complete: {retry_erase:?}");
    let cleared = engine.metrics_snapshot().expect("cleared snapshot");
    assert_eq!(cleared.owed_physical_erasures_count, Some(0));

    // Zero-echo WriteValidationError canary check.
    let canary = "CANARY_SECRET_75_ENGINE_9f8a7b6c";
    let invalid_writes = vec![
        // Empty kind / invalid control chars / invalid source_id / oversized property key
        PreparedWrite::Node {
            kind: format!("{canary}\0bad"),
            body: format!("body {canary}"),
            logical_id: Some(format!("id-{canary}")),
            source_id: SourceId::new("src:canary").unwrap(),
            state: InitialState::Active,
            reason: Some(canary.into()),
            valid_from: Some(200),
            valid_until: Some(100), // invalid window: valid_until < valid_from
            properties: Some(prop_map([("k", PropertyValue::String(canary.into()))])),
        },
        PreparedWrite::Node {
            kind: String::new(),
            body: canary.into(),
            logical_id: Some(canary.into()),
            source_id: SourceId::new("src:canary").unwrap(),
            state: InitialState::Active,
            reason: Some(canary.into()),
            valid_from: None,
            valid_until: None,
            properties: None,
        },
    ];
    for w in invalid_writes {
        let err = engine.write(&[w]).expect_err("invalid write must fail");
        let disp = format!("{err}");
        let dbg = format!("{err:?}");
        assert!(!disp.contains(canary), "canary leaked in Display: {disp}");
        assert!(!dbg.contains(canary), "canary leaked in Debug: {dbg}");
        assert_eq!(err.category_label(), "caller");
        assert!(!err.is_retryable());
    }

    // Verify post-close FD, thread, and RSS bounds in an isolated child process so parallel
    // sibling Cargo tests never contaminate `/proc/self/{fd,status}` measurements.
    let exe = std::env::current_exe().expect("current_exe");
    let child_db = dir.path().join("p1_bounds_child.sqlite");
    let status = Command::new(exe)
        .arg("--exact")
        .arg("_s75_child_p1_resource_bounds")
        .arg("--ignored")
        .arg("--nocapture")
        .env("S75_BOUNDS_DB", &child_db)
        .status()
        .expect("spawn resource-bounds child");
    assert!(status.success(), "isolated P75-1 FD/thread/RSS bounds child failed: {status:?}");

    let final_snap = engine.metrics_snapshot().expect("final snapshot");
    assert!(final_snap.write_commit.count >= 50);
    assert_histogram_invariants("final.write_commit", &final_snap.write_commit);

    let eng = Arc::try_unwrap(engine).expect("sole engine owner");
    eng.close().expect("close telemetry engine");
    drop(eng);
}

/// Isolated child process verifying exact `/proc/self/{fd,status}` FD/thread teardown
/// and `< 32 MiB` RSS growth across 500 write/snapshot loops with zero sibling test noise.
#[test]
#[ignore]
fn _s75_child_p1_resource_bounds() {
    let db = std::env::var("S75_BOUNDS_DB").expect("S75_BOUNDS_DB");
    #[cfg(target_os = "linux")]
    let baseline_fds = linux_open_fd_count();
    #[cfg(target_os = "linux")]
    let baseline_threads = linux_thread_count();

    let engine = Engine::open_with_choice(Path::new(&db), EmbedderChoice::None)
        .expect("open bounds engine")
        .engine;

    #[cfg(target_os = "linux")]
    let rss_before = linux_rss_kib();
    for i in 0..500usize {
        engine
            .write(&[make_node(
                "doc",
                &format!("rss loop {i}"),
                &format!("rss-{i}"),
                "src:rss",
                None,
            )])
            .expect("rss write");
        let snap = engine.metrics_snapshot().expect("rss snapshot");
        assert_histogram_invariants("rss.write_commit", &snap.write_commit);
    }
    #[cfg(target_os = "linux")]
    {
        let rss_after = linux_rss_kib();
        let delta_kib = rss_after.saturating_sub(rss_before);
        assert!(
            delta_kib < 32 * 1024,
            "RSS growth across 500 write/snapshot loops exceeded 32 MiB: {delta_kib} KiB"
        );
    }

    engine.close().expect("close bounds engine");
    drop(engine);

    #[cfg(target_os = "linux")]
    {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while linux_thread_count() > baseline_threads && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(15));
        }
        assert!(
            linux_thread_count() <= baseline_threads,
            "thread leak after close: before={baseline_threads}, after={}",
            linux_thread_count()
        );
        assert!(
            linux_open_fd_count() <= baseline_fds + 2,
            "FD leak after close: before={baseline_fds}, after={}",
            linux_open_fd_count()
        );
    }
}

// ============================================================================
// P75-2: Slice 40 read.catalog() Concurrency/Redaction/Caps, F3 Differential,
//        and 0x50 0x02 Corruption + Cross-Process SIGKILL Reopen
// ============================================================================

#[test]
fn s75_p2_catalog_concurrency_redaction_and_serialized_caps() {
    let _cat_lock = CATALOG_OVERRIDE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("p2_catalog.sqlite");

    // Seed tenant_b secret kinds/properties/edges that MUST NEVER leak to tenant_a.
    {
        let cfg_b = EngineConfig::default().with_scope_policy(ScopePolicy::single("tenant_b"));
        let eng_b = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg_b)
            .expect("open tenant_b")
            .engine;
        eng_b
            .write(&[
                make_node(
                    "secret_beta_kind",
                    "classified beta body",
                    "b-1",
                    "src:beta",
                    Some(prop_map([("secret_beta_prop", PropertyValue::String("top".into()))])),
                ),
                make_node("secret_beta_kind", "classified beta body 2", "b-2", "src:beta", None),
                make_edge("secret_beta_edge", "b-1", "b-2", "be-1", "src:beta", None),
            ])
            .expect("write tenant_b");
        eng_b.close().expect("close tenant_b");
    }

    // Open writable tenant_a + concurrent open_readonly tenant_a.
    let cfg_a = EngineConfig::default().with_scope_policy(ScopePolicy::single("tenant_a"));
    let eng_a = Arc::new(
        Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg_a.clone())
            .expect("open tenant_a rw")
            .engine,
    );
    eng_a
        .write(&[
            make_node("alpha_doc", "alpha seed", "a-0", "src:a0", None),
            make_node("erased_alpha_kind", "will be erased", "a-erase", "src:a-erase", None),
        ])
        .expect("seed tenant_a");
    eng_a.erase_source("src:a-erase").expect("erase tenant_a secret kind");

    let db_ro = db.clone();
    let cfg_ro = cfg_a.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_ro = Arc::clone(&stop);
    let ro_checks = Arc::new(AtomicU64::new(0));
    let ro_checks_t = Arc::clone(&ro_checks);
    let reader = thread::spawn(move || {
        let ro = Engine::open_readonly_with_config(&db_ro, cfg_ro)
            .expect("open_readonly tenant_a")
            .engine;
        while !stop_ro.load(Ordering::Relaxed) || ro_checks_t.load(Ordering::Relaxed) < 10 {
            let cat = ro.read_catalog().expect("RO read_catalog under concurrent writes");
            let dbg = format!("{cat:?}");
            assert!(
                !dbg.contains("secret_beta"),
                "D01 violation: tenant_b leaked into tenant_a catalog: {dbg}"
            );
            assert!(!dbg.contains("erased_alpha_kind"), "erased kind leaked into catalog: {dbg}");
            ro_checks_t.fetch_add(1, Ordering::Relaxed);
        }
        ro.close().expect("close ro");
    });

    for i in 1..=30usize {
        eng_a
            .write(&[make_node(
                &format!("alpha_k_{}", i % 5),
                &format!("alpha body {i}"),
                &format!("a-{i}"),
                "src:a",
                None,
            )])
            .expect("concurrent tenant_a write");
    }
    stop.store(true, Ordering::Relaxed);
    reader.join().expect("RO catalog reader");
    assert!(ro_checks.load(Ordering::Relaxed) >= 10);

    // Forced CatalogBudget caps (serialized under CATALOG_OVERRIDE_LOCK).
    // Seed 60 distinct kinds so 65_540 byte cap hits partial truncation cleanly.
    let many_kinds: Vec<PreparedWrite> = (0..60usize)
        .map(|i| {
            make_node(
                &format!("cap_kind_{i:03}_{}", "x".repeat(40)),
                "cap body",
                &format!("cap-{i}"),
                "src:cap",
                None,
            )
        })
        .collect();
    eng_a.write(&many_kinds).expect("write many kinds");

    {
        let _g = fathomdb_engine::set_catalog_work_deadline_ms_for_test(Some(0));
        let c = eng_a.read_catalog().expect("deadline=0 catalog");
        assert!(!c.exact, "deadline=0 must set exact=false");
        assert!(c.time_capped, "deadline=0 must set time_capped=true");
    }
    {
        let _g = fathomdb_engine::set_catalog_row_scan_cap_for_test(Some(1));
        let c = eng_a.read_catalog().expect("row_scan_cap=1 catalog");
        assert!(!c.exact, "row_scan_cap=1 must set exact=false");
    }
    {
        let _g = fathomdb_engine::set_catalog_response_byte_cap_for_test(Some(128));
        let c = eng_a.read_catalog().expect("byte_cap=128 catalog");
        assert!(!c.exact, "byte_cap=128 must set exact=false");
        assert!(c.kinds.is_empty(), "byte_cap=128 must saturate before emitting kinds");
        assert!(!c.kinds_complete);
    }
    {
        // Exercise the 65_540 cap with many large kind names so mid-list partial truncation latches.
        let long_kinds: Vec<PreparedWrite> = (0..180usize)
            .map(|i| {
                make_node(
                    &format!("big_kind_{i:03}_{}", "z".repeat(420)),
                    "big cap",
                    &format!("big-{i}"),
                    "src:big",
                    None,
                )
            })
            .collect();
        eng_a.write(&long_kinds).expect("write long kinds");
        let _g = fathomdb_engine::set_catalog_response_byte_cap_for_test(Some(65_540));
        let c = eng_a.read_catalog().expect("byte_cap=65_540 catalog");
        assert!(!c.exact, "byte_cap=65_540 must set exact=false");
        assert!(
            !c.collections_complete || !c.kinds_complete,
            "byte_cap=65_540 must trip byte budget cutoff"
        );
    }
    {
        // Mid-list partial truncation after the 65_536-byte reserved envelope + collections header.
        let _g = fathomdb_engine::set_catalog_response_byte_cap_for_test(Some(65_536 + 2_500));
        let c = eng_a.read_catalog().expect("mid-list byte_cap catalog");
        assert!(!c.exact, "mid-list byte_cap must set exact=false");
        assert!(
            !c.kinds.is_empty() && !c.kinds_complete,
            "mid-list byte_cap must partially truncate kinds (len={}, complete={})",
            c.kinds.len(),
            c.kinds_complete
        );
    }

    let eng_a = Arc::try_unwrap(eng_a).expect("sole eng_a");
    eng_a.close().expect("close eng_a");
}

#[test]
fn s75_p2_f3_differential_path_a_cpv_and_graph_arm() {
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("p2_f3_diff.sqlite");
    let engine = Engine::open_with_test_choice_and_config_for_test(
        &db,
        TestEmbedderChoice::Caller(Arc::new(ConstantUnitEmbedder)),
        EngineConfig::default(),
    )
    .expect("open f3 diff engine")
    .engine;

    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "p".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "q".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "ep".into(),
                    entity_class: PropertyEntityClass::Edge,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "eq".into(),
                    entity_class: PropertyEntityClass::Edge,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "vec_doc".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    source: None,
                },
            ],
            &[],
        )
        .expect("configure f3 projections");

    let src_body = "canonical provenanced source text";
    let src_hash = CanonicalHash::sha256(sha256_hex(src_body.as_bytes())).unwrap();
    let src_id = SourceId::new("src:f3").unwrap();
    let src_ver = SourceVersionId::new("sv-f3-1").unwrap();
    engine
        .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some("hub_root".into()),
            kind: "hub".into(),
            body: src_body.into(),
            source_id: src_id.clone(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-hub").unwrap(),
                src_ver.clone(),
            ),
            properties: None,
        })])
        .expect("write hub");

    let rows: Vec<(&str, Option<PropertyMap>)> = vec![
        (
            "r_empty",
            Some(prop_map([
                ("p", PropertyValue::String(String::new())),
                ("q", PropertyValue::Int(0)),
            ])),
        ),
        (
            "r_str1",
            Some(prop_map([
                ("p", PropertyValue::String("1".into())),
                ("q", PropertyValue::Float(-0.0)),
            ])),
        ),
        (
            "r_int0",
            Some(prop_map([("p", PropertyValue::Int(0)), ("q", PropertyValue::Float(0.0))])),
        ),
        (
            "r_int1",
            Some(prop_map([("p", PropertyValue::Int(1)), ("q", PropertyValue::Bool(true))])),
        ),
        (
            "r_flt1",
            Some(prop_map([("p", PropertyValue::Float(1.0)), ("q", PropertyValue::Bool(false))])),
        ),
        (
            "r_bfalse",
            Some(prop_map([
                ("p", PropertyValue::Bool(false)),
                ("q", PropertyValue::String("a".into())),
            ])),
        ),
        (
            "r_btrue",
            Some(prop_map([
                ("p", PropertyValue::Bool(true)),
                ("q", PropertyValue::String(String::new())),
            ])),
        ),
        ("r_missing", None),
    ];

    let mut writes = Vec::new();
    for (idx, (lid, props)) in rows.iter().enumerate() {
        writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some((*lid).into()),
            kind: "doc".into(),
            body: format!("f3diff sentinel token {lid}"),
            source_id: src_id.clone(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new(format!("rev-doc-{idx}")).unwrap(),
                src_ver.clone(),
                SourceRevisionId::new("rev-hub").unwrap(),
                SourceLocator::whole_body(),
                src_hash.clone(),
            ),
            properties: props.clone(),
        }));
        let edge_props = props.as_ref().map(|m| {
            let mut em = PropertyMap::new();
            if let Some(v) = m.get("p") {
                em.insert("ep".into(), v.clone());
            }
            if let Some(v) = m.get("q") {
                em.insert("eq".into(), v.clone());
            }
            em
        });
        writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
            logical_id: Some(format!("e_{lid}")),
            kind: "links".into(),
            from: "hub_root".into(),
            to: (*lid).into(),
            body: None,
            source_id: src_id.clone(),
            confidence: Some(0.9),
            t_valid: None,
            t_invalid: None,
            extractor_model_id: None,
            temporal_fallback: Some(false),
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new(format!("rev-edge-{idx}")).unwrap(),
                src_ver.clone(),
                SourceRevisionId::new("rev-hub").unwrap(),
                SourceLocator::whole_body(),
                src_hash.clone(),
            ),
            properties: edge_props,
        }));
    }
    engine.write(&writes).expect("write f3 dataset");
    engine.drain(30_000).expect("drain f3 vectors");

    let cases: Vec<Vec<PropertyPredicate>> = vec![
        // Path A pushable String InSet with Schema 41 "" sentinel
        vec![PropertyPredicate::in_list(
            "p",
            vec![PropertyValue::String(String::new()), PropertyValue::String("1".into())],
        )],
        // Path A pushable Bool InSet
        vec![PropertyPredicate::in_list("p", vec![PropertyValue::Bool(false)])],
        // CPV SQL Int/Float -0.0 / 0.0 / 1.0 parity
        vec![PropertyPredicate::in_list("q", vec![PropertyValue::Float(0.0)])],
        // Deep And/Or (max legal depth = 2)
        vec![PropertyPredicate::or(vec![
            PropertyPredicate::and(vec![
                PropertyPredicate::in_list(
                    "p",
                    vec![PropertyValue::String(String::new()), PropertyValue::String("1".into())],
                ),
                PropertyPredicate::compare("q", PropertyComparisonOp::Eq, PropertyValue::Int(0)),
            ]),
            PropertyPredicate::and(vec![
                PropertyPredicate::compare("p", PropertyComparisonOp::Gte, PropertyValue::Int(1)),
                PropertyPredicate::in_list(
                    "q",
                    vec![PropertyValue::Bool(true), PropertyValue::Bool(false)],
                ),
            ]),
        ])],
        // Duplicate key predicates
        vec![
            PropertyPredicate::compare(
                "p",
                PropertyComparisonOp::Ne,
                PropertyValue::String("1".into()),
            ),
            PropertyPredicate::in_list(
                "p",
                vec![PropertyValue::String(String::new()), PropertyValue::String("1".into())],
            ),
        ],
    ];

    let base_ctx = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: SearchFilter::default(),
        })
        .expect("base frozen ctx");

    let mut collapse_ok_count = 0usize;
    let mut collapse_ceiling_count = 0usize;
    for preds in &cases {
        let expected: BTreeSet<String> = rows
            .iter()
            .filter(|(_, props)| preds.iter().all(|p| eval_reference_oracle(props.as_ref(), p)))
            .map(|(lid, _)| (*lid).to_string())
            .collect();
        let filter = make_filter(Some("doc"), preds.clone());

        // 1. read.list
        let list_ids: BTreeSet<String> = engine
            .read_list_filter("doc", &Filter::try_from(&filter).unwrap(), 50, &ReadView::default())
            .expect("read_list_filter")
            .into_iter()
            .map(|r| r.logical_id)
            .collect();
        assert_eq!(list_ids, expected, "read.list mismatch for {preds:?}");

        // 2. search_text_only
        let text_ids: BTreeSet<String> = engine
            .search_text_only_filtered_with_snippets(
                "f3diff",
                Some(filter.clone()),
                &ReadView::default(),
                50,
                None,
                None,
            )
            .expect("search_text_only")
            .results
            .into_iter()
            .map(|h| h.id.value)
            .collect();
        assert_eq!(text_ids, expected, "search_text_only mismatch for {preds:?}");

        // 3. search_hybrid (Path A vector arm + FTS)
        let hybrid_ids: BTreeSet<String> = engine
            .search_filtered_with_limit("f3diff", Some(filter.clone()), 50)
            .expect("search_hybrid")
            .results
            .into_iter()
            .map(|h| h.id.value)
            .collect();
        assert_eq!(hybrid_ids, expected, "search_hybrid mismatch for {preds:?}");

        // 4. search_with_evidence under 0x50 0x02 frozen context
        let frozen_f3 = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: filter.clone(),
            })
            .expect("freeze f3");
        let mut ev_req = EvidenceSearchRequestV1::new("f3diff".into(), frozen_f3);
        ev_req.limit = 50;
        let ev_ids: BTreeSet<String> = engine
            .search_with_evidence(&ev_req)
            .expect("search_with_evidence")
            .search_result
            .results
            .into_iter()
            .map(|h| h.id.value)
            .collect();
        assert_eq!(ev_ids, expected, "search_with_evidence mismatch for {preds:?}");

        // 5. grouped collapse (exact parity within 49,152 B ceiling; fail closed above ceiling)
        match engine.search_text_only_filtered_with_snippets(
            "f3diff",
            Some(filter.clone()),
            &ReadView::default(),
            10,
            None,
            Some(&CollapseOptions::new("p").unwrap().with_max_per_group(10).unwrap()),
        ) {
            Ok(res) => {
                let collapse_ids: BTreeSet<String> =
                    res.results.into_iter().map(|h| h.id.value).collect();
                assert_eq!(collapse_ids, expected, "collapse mismatch for {preds:?}");
                collapse_ok_count += 1;
            }
            Err(EngineError::InvalidArgument { msg })
                if msg.contains("bounded grouping input or resource envelope exceeded") =>
            {
                collapse_ceiling_count += 1;
            }
            Err(other) => panic!("unexpected collapse error for {preds:?}: {other:?}"),
        }

        // Map node keys p/q -> edge keys ep/eq for graph surfaces (6 & 7).
        fn remap_keys(p: &PropertyPredicate) -> PropertyPredicate {
            match p {
                PropertyPredicate::Compare { key, op, value } => {
                    PropertyPredicate::compare(format!("e{key}"), *op, value.clone())
                }
                PropertyPredicate::In { key, values } => {
                    PropertyPredicate::in_list(format!("e{key}"), values.clone())
                }
                PropertyPredicate::And(cs) => {
                    PropertyPredicate::and(cs.iter().map(remap_keys).collect())
                }
                PropertyPredicate::Or(cs) => {
                    PropertyPredicate::or(cs.iter().map(remap_keys).collect())
                }
            }
        }
        let edge_preds: Vec<PropertyPredicate> = preds.iter().map(remap_keys).collect();

        // 6. graph.expand (both target_predicates and edge_predicates)
        let g_target = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("hub_root")],
                    },
                    TraversalDirection::Outgoing,
                    GraphReadContextV1::Frozen { schema_version: 1, context: base_ctx.clone() },
                    1,
                    50,
                    200,
                )
                .with_edge_kinds(vec!["links".into()])
                .with_target_kinds(vec!["doc".into()])
                .with_target_predicates(preds.clone()),
            )
            .expect("graph_expand target_predicates");
        let g_target_ids: BTreeSet<String> =
            g_target.targets.into_iter().map(|t| t.logical_id).collect();
        assert_eq!(g_target_ids, expected, "graph_expand target_predicates mismatch");

        let g_edge = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("hub_root")],
                    },
                    TraversalDirection::Outgoing,
                    GraphReadContextV1::Frozen { schema_version: 1, context: base_ctx.clone() },
                    1,
                    50,
                    200,
                )
                .with_edge_kinds(vec!["links".into()])
                .with_target_kinds(vec!["doc".into()])
                .with_edge_predicates(edge_preds.clone()),
            )
            .expect("graph_expand edge_predicates");
        let g_edge_ids: BTreeSet<String> =
            g_edge.targets.into_iter().map(|t| t.logical_id).collect();
        assert_eq!(g_edge_ids, expected, "graph_expand edge_predicates mismatch");

        // 7. search with graph_arm pushed edge_predicates (isolated on a text-only store so
        // ConstantUnitEmbedder vector arm cannot bypass graph_arm edge traversal!).
        let db_ga = dir.path().join("p2_f3_graph_arm.sqlite");
        let eng_ga =
            Engine::open_with_choice(&db_ga, EmbedderChoice::None).expect("open ga").engine;
        eng_ga
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "ep".into(),
                        entity_class: PropertyEntityClass::Edge,
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                    ProjectionSpec {
                        name: "eq".into(),
                        entity_class: PropertyEntityClass::Edge,
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                ],
                &[],
            )
            .expect("configure ga edge filterable");
        let mut ga_writes = vec![make_node("hub", src_body, "hub_root", "src:ga", None)];
        for (lid, props) in &rows {
            ga_writes.push(make_node(
                "doc",
                &format!("unreachable_fts_token_{lid}"),
                lid,
                "src:ga",
                None,
            ));
            let edge_props = props.as_ref().map(|m| {
                let mut em = PropertyMap::new();
                if let Some(v) = m.get("p") {
                    em.insert("ep".into(), v.clone());
                }
                if let Some(v) = m.get("q") {
                    em.insert("eq".into(), v.clone());
                }
                em
            });
            ga_writes.push(make_edge(
                "links",
                "hub_root",
                lid,
                &format!("e_{lid}"),
                "src:ga",
                edge_props,
            ));
        }
        eng_ga.write(&ga_writes).expect("write ga graph");
        let mut g_opts = GraphArmOptions::default();
        g_opts.graph_seed = GraphSeedMode::FusedTopK;
        g_opts.graph_seed_k = 5;
        g_opts.graph_edge_kinds = vec!["links".into()];
        g_opts.graph_edge_predicates = edge_preds;
        let g_arm = eng_ga
            .search_reranked_view_with_graph_options(
                "canonical provenanced source text",
                None,
                0,
                true,
                0.3,
                0,
                false,
                &ReadView::default(),
                50,
                None,
                &g_opts,
            )
            .expect("graph_arm search");
        let g_arm_doc_ids: BTreeSet<String> =
            g_arm.results.into_iter().filter(|h| h.kind == "doc").map(|h| h.id.value).collect();
        assert_eq!(g_arm_doc_ids, expected, "graph_arm pushed edge_predicates mismatch");
        eng_ga.close().expect("close ga");
        let _ = std::fs::remove_file(&db_ga);
        let _ = std::fs::remove_file(db_ga.with_extension("sqlite-wal"));
        let _ = std::fs::remove_file(db_ga.with_extension("sqlite-shm"));
    }

    assert!(
        collapse_ok_count >= 3 && collapse_ceiling_count >= 1,
        "non-vacuous collapse oracle: expected >=3 exact passes and >=1 49,152 B ceiling refusal, got ok={collapse_ok_count}, ceiling={collapse_ceiling_count}"
    );

    // Over-cap In (>64) and over-depth And/Or (>2) fail closed.
    let over_in = PropertyPredicate::in_list(
        "p",
        (0..65).map(|i| PropertyValue::String(format!("v{i}"))).collect(),
    );
    let over_depth = PropertyPredicate::or(vec![PropertyPredicate::and(vec![
        PropertyPredicate::or(vec![PropertyPredicate::compare(
            "p",
            PropertyComparisonOp::Eq,
            PropertyValue::String("1".into()),
        )]),
    ])]);
    for bad in [over_in, over_depth] {
        let bad_sf = make_filter(None, vec![bad]);
        let s_err = engine
            .search_filtered_with_limit("f3diff", Some(bad_sf.clone()), 10)
            .expect_err("over-cap search must fail");
        assert!(matches!(s_err, EngineError::InvalidFilter { .. }), "got {s_err:?}");

        let f_err = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: bad_sf,
            })
            .expect_err("over-cap freeze must fail");
        assert!(
            matches!(
                f_err,
                EngineError::FrozenRead(ref f)
                    if f.reason == FrozenReadErrorReason::ContextInvalid
                        && f.field_path == "/eligibility/propertyPredicates"
            ),
            "got {f_err:?}"
        );
    }

    engine.close().expect("close f3 diff engine");
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn kill_and_wait(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// Ignored child helper for `s75_p2_frozen_context_0x50_0x02_corruption_and_sigkill_reopen`.
#[test]
#[ignore]
fn _s75_child_sigkill_writer() {
    let db = std::env::var("S75_KILL_DB").expect("S75_KILL_DB");
    let cfg = EngineConfig { sync_mode: Some(SyncMode::Full), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(Path::new(&db), EmbedderChoice::None, cfg)
        .expect("child open")
        .engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "p".into(),
                entity_class: PropertyEntityClass::Node,
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                fts: None,
                vector: None,
                source: None,
            }],
            &[],
        )
        .expect("child configure");
    let acked: Vec<PreparedWrite> = (0..12usize)
        .map(|i| {
            make_node(
                "doc",
                &format!("acked-body-{i}"),
                &format!("ack-{i}"),
                "src:ack",
                Some(prop_map([(
                    "p",
                    PropertyValue::String(if i % 2 == 0 { "even".into() } else { "odd".into() }),
                )])),
            )
        })
        .collect();
    engine.write(&acked).expect("child acked SyncMode::Full write");

    let tok_v1 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: make_filter(
                Some("doc"),
                vec![PropertyPredicate::compare(
                    "p",
                    PropertyComparisonOp::Eq,
                    PropertyValue::String("even".into()),
                )],
            ),
        })
        .expect("freeze v1");
    let tok_v2 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: make_filter(
                Some("doc"),
                vec![PropertyPredicate::in_list(
                    "p",
                    vec![PropertyValue::String("even".into()), PropertyValue::String("alt".into())],
                )],
            ),
        })
        .expect("freeze v2");

    println!("TOK1:{}", tok_v1.token);
    println!("EFF1:{}", tok_v1.effective_valid_at);
    println!("TOK2:{}", tok_v2.token);
    println!("EFF2:{}", tok_v2.effective_valid_at);
    println!("READY");
    std::io::stdout().flush().expect("flush");

    // Continuously write additional SyncMode::Full rows until parent sends SIGKILL.
    let mut seq = 0u64;
    loop {
        let _ = engine.write(&[make_node(
            "doc",
            &format!("inflight-{seq}"),
            &format!("inf-{seq}"),
            "src:inf",
            None,
        )]);
        seq += 1;
    }
}

#[test]
fn s75_p2_frozen_context_0x50_0x02_corruption_and_sigkill_reopen() {
    let dir = tempdir().expect("tempdir");

    // Part A: Exhaustive bit-flip, prefix truncation, trailing junk, and 0x01<->0x02 trailer swap.
    let db_tok = dir.path().join("p2_tokens.sqlite");
    let engine = Engine::open_with_choice(&db_tok, EmbedderChoice::None).expect("open").engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "p".into(),
                entity_class: PropertyEntityClass::Node,
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                fts: None,
                vector: None,
                source: None,
            }],
            &[],
        )
        .expect("configure");
    engine
        .write(&[make_node(
            "doc",
            "token probe body",
            "t-1",
            "src:tok",
            Some(prop_map([("p", PropertyValue::String("even".into()))])),
        )])
        .expect("write");

    let frozen_v1 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: make_filter(
                Some("doc"),
                vec![PropertyPredicate::compare(
                    "p",
                    PropertyComparisonOp::Eq,
                    PropertyValue::String("even".into()),
                )],
            ),
        })
        .expect("freeze v1");
    let frozen_v2 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: make_filter(
                Some("doc"),
                vec![PropertyPredicate::in_list(
                    "p",
                    vec![PropertyValue::String("even".into()), PropertyValue::String("odd".into())],
                )],
            ),
        })
        .expect("freeze v2");

    // Positive controls before mutation.
    let page_req = PageRequestV1 { schema_version: 1, limit: 10, cursor: None };
    assert_eq!(engine.read_canonical_page("doc", &frozen_v1, &page_req).unwrap().items.len(), 1);
    assert_eq!(engine.read_canonical_page("doc", &frozen_v2, &page_req).unwrap().items.len(), 1);

    for (label, base) in [("0x50_0x01", &frozen_v1), ("0x50_0x02", &frozen_v2)] {
        let segs: Vec<&str> = base.token.split('.').collect();
        assert_eq!(
            segs.len(),
            3,
            "{label}: expected fdbfr1.<payload_hex>.<mac_hex>: {}",
            base.token
        );
        assert_eq!(segs[0], "fdbfr1");

        // 1. Flip every decoded byte of the 32-byte MAC segment and re-encode as valid lowercase hex;
        //    must always reach HMAC verification and return exact TokenAuthenticationFailed.
        let mac_raw = hex_decode(segs[2]);
        assert_eq!(mac_raw.len(), 32, "{label}: expected 32-byte HMAC");
        for offset in 0..mac_raw.len() {
            let mut mutated = mac_raw.clone();
            mutated[offset] ^= 0x01;
            let mut bad = base.clone();
            bad.token = format!("{}.{}.{}", segs[0], segs[1], hex_encode(&mutated));
            let err = engine
                .read_canonical_page("doc", &bad, &page_req)
                .expect_err("bit-flipped MAC must fail closed");
            assert!(
                matches!(
                    err,
                    EngineError::FrozenRead(ref f)
                        if f.reason == FrozenReadErrorReason::TokenAuthenticationFailed
                ),
                "{label} mac offset {offset}: expected TokenAuthenticationFailed, got {err:?}"
            );
        }

        // 2. Flip every decoded byte of the payload segment (re-encoded as valid lowercase hex):
        //    fixed-width digest/surface-tag bytes must pass decode_binding and hit exact
        //    TokenAuthenticationFailed; structural header/length/magic bytes fail closed cleanly.
        let payload_raw = hex_decode(segs[1]);
        let mut saw_payload_auth_fail = 0usize;
        for offset in 0..payload_raw.len() {
            let mut mutated = payload_raw.clone();
            mutated[offset] ^= 0x01;
            let mut bad = base.clone();
            bad.token = format!("{}.{}.{}", segs[0], hex_encode(&mutated), segs[2]);
            let err = engine
                .read_canonical_page("doc", &bad, &page_req)
                .expect_err("bit-flipped payload must fail closed");
            match err {
                EngineError::FrozenRead(ref f)
                    if f.reason == FrozenReadErrorReason::TokenAuthenticationFailed =>
                {
                    saw_payload_auth_fail += 1;
                }
                EngineError::FrozenRead(ref f)
                    if matches!(
                        f.reason,
                        FrozenReadErrorReason::TokenMalformed
                            | FrozenReadErrorReason::UnsupportedSchemaVersion
                    ) => {}
                other => panic!("{label} payload offset {offset}: unexpected error {other:?}"),
            }
        }
        assert!(
            saw_payload_auth_fail >= 120,
            "{label}: expected >=120 payload offsets to reach TokenAuthenticationFailed, got {saw_payload_auth_fail}"
        );

        // 3. Every prefix truncation 0..base.token.len() must fail closed with TokenMalformed
        //    (except if a truncated MAC happened to be valid-length hex, which cannot happen since len < 64).
        for cut in 0..base.token.len() {
            let mut bad = base.clone();
            bad.token = base.token[..cut].to_string();
            let err = engine
                .read_canonical_page("doc", &bad, &page_req)
                .expect_err("truncated token must fail closed");
            assert!(
                matches!(
                    err,
                    EngineError::FrozenRead(ref f)
                        if f.reason == FrozenReadErrorReason::TokenMalformed
                            || f.reason == FrozenReadErrorReason::TokenAuthenticationFailed
                ),
                "{label} cut {cut}: expected TokenMalformed/TokenAuthenticationFailed, got {err:?}"
            );
        }

        // 4. Non-hex junk must fail closed with exact TokenMalformed.
        let mut bad_junk = base.clone();
        bad_junk.token = format!("{}Z", base.token);
        let err_junk = engine
            .read_canonical_page("doc", &bad_junk, &page_req)
            .expect_err("non-hex junk must fail closed");
        assert!(
            matches!(
                err_junk,
                EngineError::FrozenRead(ref f) if f.reason == FrozenReadErrorReason::TokenMalformed
            ),
            "{label} junk: expected TokenMalformed, got {err_junk:?}"
        );
    }

    // Real 0x50 0x01 <-> 0x50 0x02 swaps:
    // (a) Context swap (valid 0x50 0x02 token paired with 0x50 0x01 context and vice-versa) -> ContextInvalid.
    let mut swapped_ctx_12 = frozen_v1.clone();
    swapped_ctx_12.token = frozen_v2.token.clone();
    assert!(matches!(
        engine.read_canonical_page("doc", &swapped_ctx_12, &page_req),
        Err(EngineError::FrozenRead(ref f)) if f.reason == FrozenReadErrorReason::ContextInvalid
    ));
    let mut swapped_ctx_21 = frozen_v2.clone();
    swapped_ctx_21.token = frozen_v1.token.clone();
    assert!(matches!(
        engine.read_canonical_page("doc", &swapped_ctx_21, &page_req),
        Err(EngineError::FrozenRead(ref f)) if f.reason == FrozenReadErrorReason::ContextInvalid
    ));
    // (b) Raw hex payload swap between 0x50 0x01 and 0x50 0x02 keeping original MAC -> TokenAuthenticationFailed.
    {
        let s1: Vec<&str> = frozen_v1.token.split('.').collect();
        let s2: Vec<&str> = frozen_v2.token.split('.').collect();
        let mut payload_swapped = frozen_v1.clone();
        payload_swapped.token = format!("{}.{}.{}", s1[0], s2[1], s1[2]);
        assert!(matches!(
            engine.read_canonical_page("doc", &payload_swapped, &page_req),
            Err(EngineError::FrozenRead(ref f))
                if f.reason == FrozenReadErrorReason::TokenAuthenticationFailed
        ));
    }

    // Real `fdbgev1.` tag 1 (Compare-only) <-> tag 4 (F3) swap & hex byte-flip assertions.
    {
        let src_body = "provenanced graph source body";
        let src_hash = CanonicalHash::sha256(sha256_hex(src_body.as_bytes())).unwrap();
        let src_id = SourceId::new("src:gev").unwrap();
        let src_ver = SourceVersionId::new("sv-gev-1").unwrap();
        let mut props_b = PropertyMap::new();
        props_b.insert("p".into(), PropertyValue::String("even".into()));
        engine
            .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("gev-root".into()),
                kind: "doc".into(),
                body: src_body.into(),
                source_id: src_id.clone(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev-gev-root").unwrap(),
                    src_ver.clone(),
                ),
                properties: Some(props_b.clone()),
            })])
            .expect("write provenanced root for fdbgev1");
        engine
            .write(&[
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    logical_id: Some("gev-tgt".into()),
                    kind: "doc".into(),
                    body: "provenanced graph target".into(),
                    source_id: src_id.clone(),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("rev-gev-tgt").unwrap(),
                        src_ver.clone(),
                        SourceRevisionId::new("rev-gev-root").unwrap(),
                        SourceLocator::whole_body(),
                        src_hash.clone(),
                    ),
                    properties: Some(props_b),
                }),
                PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                    logical_id: Some("gev-edge".into()),
                    kind: "links".into(),
                    from: "gev-root".into(),
                    to: "gev-tgt".into(),
                    body: Some("links".into()),
                    source_id: src_id,
                    confidence: Some(0.9),
                    t_valid: None,
                    t_invalid: None,
                    extractor_model_id: None,
                    temporal_fallback: Some(false),
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("rev-gev-edge").unwrap(),
                        src_ver,
                        SourceRevisionId::new("rev-gev-root").unwrap(),
                        SourceLocator::whole_body(),
                        src_hash,
                    ),
                    properties: None,
                }),
            ])
            .expect("write provenanced graph for fdbgev1");

        let g_frozen_tag1 = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: make_filter(
                    Some("doc"),
                    vec![PropertyPredicate::compare(
                        "p",
                        PropertyComparisonOp::Eq,
                        PropertyValue::String("even".into()),
                    )],
                ),
            })
            .expect("freeze tag1 graph ctx");
        let g_frozen_tag4 = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: make_filter(
                    Some("doc"),
                    vec![PropertyPredicate::in_list(
                        "p",
                        vec![
                            PropertyValue::String("even".into()),
                            PropertyValue::String("odd".into()),
                        ],
                    )],
                ),
            })
            .expect("freeze tag4 graph ctx");

        let exp_tag1 = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("gev-root")],
                    },
                    TraversalDirection::Outgoing,
                    GraphReadContextV1::Frozen {
                        schema_version: 1,
                        context: g_frozen_tag1.clone(),
                    },
                    1,
                    10,
                    100,
                )
                .with_target_predicates(vec![PropertyPredicate::compare(
                    "p",
                    PropertyComparisonOp::Eq,
                    PropertyValue::String("even".into()),
                )])
                .with_evidence(true),
            )
            .expect("expand tag1 with evidence");
        let exp_tag4 = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("gev-root")],
                    },
                    TraversalDirection::Outgoing,
                    GraphReadContextV1::Frozen {
                        schema_version: 1,
                        context: g_frozen_tag4.clone(),
                    },
                    1,
                    10,
                    100,
                )
                .with_target_predicates(vec![PropertyPredicate::in_list(
                    "p",
                    vec![PropertyValue::String("even".into()), PropertyValue::String("odd".into())],
                )])
                .with_evidence(true),
            )
            .expect("expand tag4 with evidence");

        let ref_tag1 = exp_tag1.evidence.unwrap().entries[0].target_evidence_ref.clone();
        let ref_tag4 = exp_tag4.evidence.unwrap().entries[0].target_evidence_ref.clone();
        assert!(ref_tag1.as_str().starts_with("fdbgev1."));
        assert!(ref_tag4.as_str().starts_with("fdbgev1."));

        // Positive controls: each resolves under its own frozen context.
        engine
            .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: ref_tag1.clone(),
                context: g_frozen_tag1.clone(),
            })
            .expect("resolve tag1 under tag1 context");
        engine
            .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: ref_tag4.clone(),
                context: g_frozen_tag4.clone(),
            })
            .expect("resolve tag4 under tag4 context");

        // Tag 1 <-> Tag 4 cross-context swaps must fail closed with EvidenceUnavailable.
        assert!(matches!(
            engine.resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: ref_tag1.clone(),
                context: g_frozen_tag4.clone(),
            }),
            Err(EngineError::Evidence(ref e))
                if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ));
        assert!(matches!(
            engine.resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                schema_version: 1,
                evidence_ref: ref_tag4.clone(),
                context: g_frozen_tag1.clone(),
            }),
            Err(EngineError::Evidence(ref e))
                if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ));

        // Decoded-byte tamper across nonce, ciphertext, and MAC of `fdbgev1.` (valid lowercase hex).
        let raw_gev = hex_decode(ref_tag4.as_str().strip_prefix("fdbgev1.").unwrap());
        for flip_pos in [0usize, 16, raw_gev.len() / 2, raw_gev.len() - 1] {
            let mut mutated = raw_gev.clone();
            mutated[flip_pos] ^= 0x01;
            let bad_ref = GraphEvidenceRefV1::new(format!("fdbgev1.{}", hex_encode(&mutated)))
                .expect("valid hex graph evidence ref");
            assert!(
                matches!(
                    engine.resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                        schema_version: 1,
                        evidence_ref: bad_ref,
                        context: g_frozen_tag4.clone(),
                    }),
                    Err(EngineError::Evidence(ref e))
                        if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
                ),
                "tampered fdbgev1 byte {flip_pos} must return EvidenceUnavailable"
            );
        }
    }
    engine.close().expect("close token db");

    // Part B: Cross-process Child::kill() (SIGKILL) mid-write + RO/RW reopen + token checks.
    let db_kill = dir.path().join("p2_sigkill.sqlite");
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    cmd.arg("--exact")
        .arg("_s75_child_sigkill_writer")
        .arg("--ignored")
        .arg("--nocapture")
        .env("S75_KILL_DB", &db_kill)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = cmd.spawn().expect("spawn sigkill child");
    let stdout = child.stdout.take().expect("child stdout");
    let mut guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut tok1 = String::new();
    let mut eff1: i64 = 0;
    let mut tok2 = String::new();
    let mut eff2: i64 = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read child stdout");
        assert!(n > 0, "child exited before READY");
        let trimmed = line.trim();
        if let Some(t) = trimmed.strip_prefix("TOK1:") {
            tok1 = t.to_string();
        } else if let Some(e) = trimmed.strip_prefix("EFF1:") {
            eff1 = e.parse::<i64>().expect("parse eff1");
        } else if let Some(t) = trimmed.strip_prefix("TOK2:") {
            tok2 = t.to_string();
        } else if let Some(e) = trimmed.strip_prefix("EFF2:") {
            eff2 = e.parse::<i64>().expect("parse eff2");
        } else if trimmed == "READY" {
            break;
        }
    }
    // Let child run active inflight SyncMode::Full writes briefly, then SIGKILL mid-flight.
    thread::sleep(Duration::from_millis(60));
    guard.kill_and_wait();

    // 1. SQLite PRAGMA integrity_check == "ok"
    {
        let conn = rusqlite::Connection::open(&db_kill).expect("open killed sqlite");
        let ic: String =
            conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).expect("integrity_check");
        assert_eq!(ic, "ok", "post-SIGKILL PRAGMA integrity_check failed: {ic}");
    }

    // 2. open_readonly succeeds cleanly after SIGKILL.
    {
        let ro = Engine::open_readonly(&db_kill).expect("post-SIGKILL open_readonly").engine;
        for i in 0..12usize {
            let rec = ro
                .read_get(&format!("ack-{i}"), &ReadView::default())
                .expect("read_get acked")
                .expect("acked row must survive SIGKILL");
            assert_eq!(
                sha256_hex(rec.body.as_bytes()),
                sha256_hex(format!("acked-body-{i}").as_bytes())
            );
        }
        ro.close().expect("close ro");
    }

    // 3. Writable reopen recovers cleanly, passes DPI with 0 findings, and validates pre-kill tokens.
    {
        let rw = Engine::open_with_choice(&db_kill, EmbedderChoice::None)
            .expect("post-SIGKILL writable reopen")
            .engine;
        // Pre-kill tokens must decode cleanly (either Ok if no inflight commit landed, or
        // StateDrifted if an inflight write committed before SIGKILL — NEVER malformed/panic!).
        for (tok_str, eff_ts, pred) in [
            (
                tok1,
                eff1,
                PropertyPredicate::compare(
                    "p",
                    PropertyComparisonOp::Eq,
                    PropertyValue::String("even".into()),
                ),
            ),
            (
                tok2,
                eff2,
                PropertyPredicate::in_list(
                    "p",
                    vec![PropertyValue::String("even".into()), PropertyValue::String("alt".into())],
                ),
            ),
        ] {
            let pinned_view = ReadView { valid_as_of: Some(eff_ts), ..ReadView::default() };
            let fresh = rw
                .freeze_read_context(&ReadContextV1 {
                    schema_version: 1,
                    view: pinned_view,
                    eligibility: make_filter(Some("doc"), vec![pred]),
                })
                .expect("re-freeze");
            let mut pre_kill = fresh;
            pre_kill.token = tok_str;
            match rw.read_canonical_page("doc", &pre_kill, &page_req) {
                Ok(p) => assert!(p.items.len() >= 6),
                Err(EngineError::FrozenRead(f))
                    if f.reason == FrozenReadErrorReason::StateDrifted => {}
                Err(other) => panic!("unexpected pre-kill token outcome after SIGKILL: {other:?}"),
            }
        }
        rw.close().expect("close rw");
    }

    let dpi = inspect_data_plane_integrity(
        &db_kill,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .expect("post-SIGKILL DPI");
    assert!(dpi.findings.is_empty(), "post-SIGKILL DPI not clean: {dpi:?}");
}

// ============================================================================
// P75-3: Slice 50 1F Graph Pagination Mutation, Cursor Tamper & cte_cap = 2500
// ============================================================================

#[test]
fn s75_p3_graph_pagination_2600_hub_cte_cap_mutation_and_cursor_tamper() {
    let dir = tempdir().expect("tempdir");

    // 1. 2,600-neighbor depth=1 hub across Outgoing, Incoming (dedicated hub_in), and Both.
    let db_hub = dir.path().join("p3_hub_2600.sqlite");
    let eng_hub = Engine::open_with_choice(&db_hub, EmbedderChoice::None).expect("open hub").engine;
    let mut batch = Vec::with_capacity(10_402);
    batch.push(make_node("hub", "central hub", "hub", "src:hub", None));
    batch.push(make_node("hub", "incoming hub", "hub_in", "src:hub", None));
    for i in 0..2_600usize {
        let lid = format!("n-{i:04}");
        batch.push(make_node("leaf", &format!("leaf {i}"), &lid, "src:hub", None));
        batch.push(make_edge("rel", "hub", &lid, &format!("e-{i:04}"), "src:hub", None));
        let in_lid = format!("in-{i:04}");
        batch.push(make_node("leaf", &format!("in leaf {i}"), &in_lid, "src:hub", None));
        batch.push(make_edge("rel", &in_lid, "hub_in", &format!("ein-{i:04}"), "src:hub", None));
    }
    eng_hub.write(&batch).expect("write 2600 hub");

    for (root_id, dir_mode) in [
        ("hub", TraversalDirection::Outgoing),
        ("hub_in", TraversalDirection::Incoming),
        ("hub", TraversalDirection::Both),
    ] {
        let mut visited = BTreeSet::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0usize;
        loop {
            let page = eng_hub
                .graph_neighbors(
                    root_id,
                    1,
                    dir_mode,
                    &ReadView::default(),
                    Some(250),
                    cursor.as_deref(),
                )
                .expect("paginate 2600 hub");
            pages += 1;
            for item in &page.nodes {
                assert!(
                    visited.insert(item.logical_id.clone()),
                    "duplicate neighbor {} on page {pages}",
                    item.logical_id
                );
            }
            if page.next_cursor.is_some() {
                assert!(!page.complete, "intermediate page must have complete=false");
                assert_eq!(page.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
                cursor = page.next_cursor;
            } else {
                assert!(page.complete, "final page must have complete=true");
                assert_eq!(page.truncation_reason, None);
                break;
            }
        }
        assert_eq!(
            visited.len(),
            2_600,
            "must visit exact 2,600 unique neighbors ({root_id} {dir_mode:?})"
        );
        assert!(pages >= 11);
    }

    // Verify GraphExpandResultV1 root schema_version == 2 while nested sub-objects stay 1.
    let base_expand_req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("hub")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: SearchFilter::default(),
            },
        },
        1,
        50,
        10_000,
    );
    let g_res = eng_hub.graph_expand(&base_expand_req).expect("graph_expand page 1");
    assert_eq!(g_res.schema_version, 2, "root GraphExpandResultV1 must be schema_version 2");
    assert!(!g_res.complete);
    assert_eq!(g_res.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
    let cur1 = g_res.next_cursor.clone().expect("page 1 next_cursor");
    assert!(cur1.starts_with("fdbgc1."));
    assert!(cur1.len() <= 2048);

    // Positive control on unmodified `cur1` in `graph_expand`.
    let g_res2 = eng_hub
        .graph_expand(&base_expand_req.clone().with_cursor(cur1.clone()))
        .expect("unmodified graph_expand cur1 must succeed");
    assert_eq!(g_res2.targets.len(), 50);

    // Cross-operation replay: `cur1` (minted for graph_expand) passed to `graph_neighbors` -> CursorMismatch.
    let cross_op_err = eng_hub
        .graph_neighbors(
            "hub",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            Some(&cur1),
        )
        .expect_err("graph_expand cursor replayed into graph_neighbors must fail");
    assert!(
        matches!(
            cross_op_err,
            EngineError::Page(ref p) if p.reason == PageErrorReason::CursorMismatch
        ),
        "expected CursorMismatch for cross-op cursor replay, got {cross_op_err:?}"
    );

    // Hex-decoded tamper matrix on `cur1` against `graph_expand` -> exact CursorAuthenticationFailed.
    let cur1_segs: Vec<&str> = cur1.split('.').collect();
    assert_eq!(cur1_segs.len(), 4, "expected fdbgc1.<nonce>.<ct>.<mac>: {cur1}");
    for (seg_idx, seg) in cur1_segs.iter().enumerate().skip(1) {
        let raw = hex_decode(seg);
        for idx in [0usize, raw.len() / 2, raw.len() - 1] {
            let mut mut_bytes = raw.clone();
            mut_bytes[idx] ^= 0x80;
            let mut new_segs = cur1_segs.clone();
            let enc = hex_encode(&mut_bytes);
            new_segs[seg_idx] = &enc;
            let bad_cur = new_segs.join(".");
            let err = eng_hub
                .graph_expand(&base_expand_req.clone().with_cursor(bad_cur))
                .expect_err("tampered graph_expand cursor must fail");
            assert!(
                matches!(
                    err,
                    EngineError::Page(ref p)
                        if p.reason == PageErrorReason::CursorAuthenticationFailed
                ),
                "graph_expand tamper seg {seg_idx} byte {idx}: expected CursorAuthenticationFailed, got {err:?}"
            );
        }
    }

    // Mint `ncur` from `graph_neighbors`, assert positive control, then hex-tamper -> CursorAuthenticationFailed.
    let page1_n = eng_hub
        .graph_neighbors(
            "hub",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            None,
        )
        .expect("neighbors page 1");
    let ncur = page1_n.next_cursor.expect("neighbors cursor");
    let page2_n = eng_hub
        .graph_neighbors(
            "hub",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            Some(&ncur),
        )
        .expect("positive control on unmodified graph_neighbors cursor");
    assert_eq!(page2_n.nodes.len(), 50);

    let ncur_segs: Vec<&str> = ncur.split('.').collect();
    assert_eq!(ncur_segs.len(), 4, "expected fdbgc1.<nonce>.<ct>.<mac>: {ncur}");
    for (seg_idx, seg) in ncur_segs.iter().enumerate().skip(1) {
        let raw = hex_decode(seg);
        for idx in [0usize, raw.len() / 2, raw.len() - 1] {
            let mut mut_bytes = raw.clone();
            mut_bytes[idx] ^= 0x80;
            let mut new_segs = ncur_segs.clone();
            let enc = hex_encode(&mut_bytes);
            new_segs[seg_idx] = &enc;
            let bad_cur = new_segs.join(".");
            let err = eng_hub
                .graph_neighbors(
                    "hub",
                    1,
                    TraversalDirection::Outgoing,
                    &ReadView::default(),
                    Some(50),
                    Some(&bad_cur),
                )
                .expect_err("tampered graph_neighbors cursor must fail closed");
            assert!(
                matches!(
                    err,
                    EngineError::Page(ref p)
                        if p.reason == PageErrorReason::CursorAuthenticationFailed
                ),
                "graph_neighbors tamper seg {seg_idx} byte {idx}: expected CursorAuthenticationFailed, got {err:?}"
            );
        }
    }

    // 2,049-byte cursor (> GRAPH_CURSOR_MAX_BYTES = 2048) must fail closed with exact CursorTooLarge.
    let oversize = format!("fdbgc1.{}", "a".repeat(2042)); // total len = 2049
    assert_eq!(oversize.len(), 2049);
    let err_over = eng_hub
        .graph_neighbors(
            "hub",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            Some(&oversize),
        )
        .expect_err("oversize cursor must fail");
    assert!(matches!(
        err_over,
        EngineError::Page(ref p) if p.reason == PageErrorReason::CursorTooLarge
    ));

    // Parameter mismatch replay (direction / depth / limit) and as_of + cursor combo.
    assert!(matches!(
        eng_hub.graph_neighbors(
            "hub",
            1,
            TraversalDirection::Incoming,
            &ReadView::default(),
            Some(50),
            Some(&ncur)
        ),
        Err(EngineError::Page(ref p)) if p.reason == PageErrorReason::CursorMismatch
    ));
    assert!(matches!(
        eng_hub.graph_neighbors(
            "hub",
            2,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            Some(&ncur)
        ),
        Err(EngineError::Page(ref p)) if p.reason == PageErrorReason::CursorMismatch
    ));
    assert!(eng_hub
        .graph_neighbors(
            "hub",
            1,
            TraversalDirection::Outgoing,
            &ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
            Some(50),
            Some(&ncur)
        )
        .is_err());

    // Live mutation between page 1 and page 2: mutating edges/nodes triggers fail-closed drift.
    eng_hub
        .write(&[make_node("leaf", "mutated leaf", "n-0000", "src:hub", None)])
        .expect("mutate between pages");
    assert!(
        matches!(
            eng_hub.graph_neighbors(
                "hub",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(50),
                Some(&ncur)
            ),
            Err(EngineError::FrozenRead(ref f)) if f.reason == FrozenReadErrorReason::StateDrifted
        ),
        "mutating store between paginated graph_neighbors pages must fail closed with StateDrifted"
    );
    eng_hub.close().expect("close hub");

    // 2. Depth 2 fanout crossing GRAPH_BFS_CTE_CAP = 2500 with STRICTLY < 50 unique reachable nodes!
    // 25 intermediate nodes + 20 target nodes = 45 (< 50) unique reachable nodes, with
    // 25 x 105 = 2,625 depth-2 edges (+ 25 depth-1 = 2,650 > 2,500 CTE rows).
    let db_cte = dir.path().join("p3_cte_cap.sqlite");
    let eng_cte = Engine::open_with_choice(&db_cte, EmbedderChoice::None).expect("open cte").engine;
    let mut cte_writes = Vec::new();
    cte_writes.push(make_node("root", "cte root", "r0", "src:cte", None));
    for m in 0..25usize {
        cte_writes.push(make_node("mid", "m", &format!("m-{m}"), "src:cte", None));
        cte_writes.push(make_edge(
            "step",
            "r0",
            &format!("m-{m}"),
            &format!("e-rm-{m}"),
            "src:cte",
            None,
        ));
    }
    for t in 0..20usize {
        cte_writes.push(make_node("tgt", "t", &format!("t-{t}"), "src:cte", None));
    }
    for m in 0..25usize {
        for j in 0..105usize {
            let t = j % 20;
            cte_writes.push(make_edge(
                "step",
                &format!("m-{m}"),
                &format!("t-{t}"),
                &format!("e-mt-{m}-{j}"),
                "src:cte",
                None,
            ));
        }
    }
    eng_cte.write(&cte_writes).expect("write cte saturation graph");

    let cte_page = eng_cte
        .graph_neighbors(
            "r0",
            2,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(200),
            None,
        )
        .expect("depth 2 cte_cap query");
    assert!(
        cte_page.nodes.len() < 50,
        "CTE saturation graph must have strictly < 50 unique reachable targets, got {}",
        cte_page.nodes.len()
    );
    assert!(
        !cte_page.complete,
        "depth=2 crossing GRAPH_BFS_CTE_CAP=2500 MUST report complete=false even with <50 unique targets"
    );
    assert_eq!(
        cte_page.truncation_reason,
        Some(GraphTruncationReasonV1::CteCap),
        "depth=2 CTE saturation must report truncation_reason=cte_cap, got {:?}",
        cte_page.truncation_reason
    );
    eng_cte.close().expect("close cte");

    // 3. Cross-scope cursor replay must fail closed.
    let db_sc = dir.path().join("p3_scope_cursor.sqlite");
    {
        let a = Engine::open_with_choice_and_config(
            &db_sc,
            EmbedderChoice::None,
            EngineConfig::default().with_scope_policy(ScopePolicy::single("scope_a")),
        )
        .unwrap()
        .engine;
        let mut ws = vec![make_node("n", "root", "root", "src:a", None)];
        for i in 0..10 {
            ws.push(make_node("n", "leaf", &format!("a-{i}"), "src:a", None));
            ws.push(make_edge("rel", "root", &format!("a-{i}"), &format!("ea-{i}"), "src:a", None));
        }
        a.write(&ws).unwrap();
        let p = a
            .graph_neighbors(
                "root",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(3),
                None,
            )
            .unwrap();
        let cur_a = p.next_cursor.expect("scope_a cursor");
        a.close().unwrap();

        let b = Engine::open_with_choice_and_config(
            &db_sc,
            EmbedderChoice::None,
            EngineConfig::default().with_scope_policy(ScopePolicy::single("scope_b")),
        )
        .unwrap()
        .engine;
        assert!(
            b.graph_neighbors(
                "root",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(3),
                Some(&cur_a)
            )
            .is_err(),
            "cross-scope cursor replay from scope_a into scope_b must fail closed"
        );
        b.close().unwrap();
    }
}

// ============================================================================
// P75-5: Concurrent Foreground Search Flood + Background Projection Ingest
// ============================================================================

#[test]
fn s75_p5_concurrent_foreground_flood_and_background_projection_drain() {
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("p5_conc_embed.sqlite");
    let calls = Arc::new(AtomicUsize::new(0));
    let embedder = Arc::new(SlowDeterministicEmbedder {
        delay: Duration::from_millis(2),
        calls: Arc::clone(&calls),
    });
    let engine = Arc::new(
        Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(embedder),
            EngineConfig {
                sync_mode: Some(SyncMode::Full),
                scheduler_runtime_threads: Some(2),
                ..EngineConfig::default()
            },
        )
        .expect("open slow embedder engine")
        .engine,
    );
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "dense".into(),
                entity_class: PropertyEntityClass::Node,
                roles: BTreeSet::from([ProjectionRole::Searchable]),
                fts: Some(ProjectionFts { tokenizer: None }),
                vector: Some(ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["doc".into(), "bg".into()]),
                }),
                source: None,
            }],
            &[],
        )
        .expect("configure dense");

    // Seed initial searchable docs and drain.
    let fg_docs: Vec<PreparedWrite> = (0..6usize)
        .map(|i| {
            make_node(
                "doc",
                &format!("foreground indexed doc {i}"),
                &format!("fg-{i}"),
                "src:fg",
                None,
            )
        })
        .collect();
    engine.write(&fg_docs).expect("write fg docs");
    engine.drain(30_000).expect("drain fg docs");

    // Queue 30 background rows, then run a continuous foreground search flood while draining.
    let bg_docs: Vec<PreparedWrite> = (0..30usize)
        .map(|i| {
            make_node(
                "bg",
                &format!("background batch doc {i}"),
                &format!("bg-{i}"),
                "src:bg",
                None,
            )
        })
        .collect();
    engine.write(&bg_docs).expect("write bg backlog");

    let stop = Arc::new(AtomicBool::new(false));
    let fg_ok = Arc::new(AtomicUsize::new(0));
    let mut fg_threads = Vec::new();
    for _ in 0..2 {
        let eng = Arc::clone(&engine);
        let stop_f = Arc::clone(&stop);
        let ok_c = Arc::clone(&fg_ok);
        fg_threads.push(thread::spawn(move || {
            let filter = make_filter(Some("doc"), vec![]);
            while !stop_f.load(Ordering::Relaxed) {
                let res = eng
                    .search_filtered_with_limit("foreground indexed", Some(filter.clone()), 5)
                    .expect("concurrent foreground search");
                assert!(!res.results.is_empty());
                ok_c.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }

    engine.drain(60_000).expect("drain bg under continuous foreground flood");
    stop.store(true, Ordering::Relaxed);
    for t in fg_threads {
        t.join().expect("fg thread");
    }
    assert!(fg_ok.load(Ordering::Relaxed) > 0, "foreground flood must execute queries");

    let readiness = engine.read_embedding_readiness().expect("readiness");
    assert_eq!(readiness.pending_count, 0, "all background projections must complete");
    let snap = engine.metrics_snapshot().expect("final metrics");
    assert_eq!(snap.projection_commit_failures, 0, "zero projection commit failures");
    assert_eq!(snap.embed_dispatch_active, 0, "zero leaked active dispatch slots");

    // Confirm zero ProjectionPanic rows in projection_failures.
    let failures: BTreeMap<String, usize> = {
        let conn =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("open ro sqlite");
        let mut stmt = conn
            .prepare("SELECT record_key FROM operational_state WHERE collection_name = 'projection_failures'")
            .expect("query projection_failures");
        let mut m = BTreeMap::new();
        for row in stmt.query_map([], |r| r.get::<_, String>(0)).unwrap() {
            *m.entry(row.unwrap()).or_insert(0) += 1;
        }
        m
    };
    assert!(failures.is_empty(), "expected zero projection failures, got {failures:?}");

    let eng = Arc::try_unwrap(engine).expect("sole owner");
    eng.close().expect("close p5 engine");
}
