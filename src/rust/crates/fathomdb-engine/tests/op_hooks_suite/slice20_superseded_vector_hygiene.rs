//! Slice 20 (`0.8.40`) real-DB TDD test suite for `ADR-0.8.40` (`#116`):
//! P1 differential oracle, P2 `VectorRetentionMode::ActiveOnly`, and P3 unchanged-body vector reuse.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    compact_offline, export_logical_archive_v2, import_logical_archive_v2,
    inspect_data_plane_integrity, CeSearchOptions, CollapseOptions, DataPlaneIntegrityCheckV1,
    DataPlaneIntegrityFindingCodeV1, DataPlaneIntegrityRequestV1, EmbedderChoice, Engine,
    EngineConfig, EngineConfigurationError, EngineOpenError, GraphArmOptions, InitialState,
    LogicalExportV2Options, LogicalImportV2Options, PreparedWrite, ProjectionRole, ProjectionSpec,
    ProjectionVector, PropertyEntityClass, PropertyValue, ReadView, SearchFilter,
    SoftFallbackBranch, SourceId, TestEmbedderChoice, VectorRetentionMode,
};
use fathomdb_schema::SQLITE_SUFFIX;
use tempfile::TempDir;

#[derive(Clone, Debug)]
struct DeterministicEmbedder {
    dim: u32,
    calls: Arc<AtomicUsize>,
}

impl DeterministicEmbedder {
    fn new(dim: u32) -> Self {
        Self { dim, calls: Arc::new(AtomicUsize::new(0)) }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn reset_calls(&self) {
        self.calls.store(0, Ordering::SeqCst);
    }

    fn vector_for(&self, text: &str) -> Vector {
        if text.contains("GDPR_CANARY_VEC") && self.dim == 8 {
            return vec![
                0.1337_1337_f32,
                -0.4242_4242_f32,
                0.9876_543_f32,
                -0.1122_3344_f32,
                0.5566_7788_f32,
                -0.3141_5927_f32,
                0.2718_2818_f32,
                -0.8675_309_f32,
            ];
        }
        let mut out = vec![0.0_f32; self.dim as usize];
        let mut h: u64 = 0xcbf29ce484222325;
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        for (i, slot) in out.iter_mut().enumerate() {
            h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
            h = h.wrapping_mul(0x100000001b3);
            let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
            *slot = (unit * 2.0) - 1.0;
        }
        let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut out {
                *v /= norm;
            }
        }
        out
    }
}

impl Embedder for DeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s20-deterministic", "rev-1", self.dim)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.vector_for(text))
    }
}

#[derive(Clone)]
struct BarrierEmbedder {
    inner: DeterministicEmbedder,
    trigger_substring: String,
    fail_on_trigger: bool,
    triggered: Arc<AtomicBool>,
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
}

impl Embedder for BarrierEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        self.inner.identity()
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        if text.contains(&self.trigger_substring) && !self.triggered.swap(true, Ordering::SeqCst) {
            self.entered.wait();
            self.release.wait();
            if self.fail_on_trigger {
                return Err(EmbedderError::Failed {
                    message: "injected in-flight embed failure".into(),
                });
            }
        }
        self.inner.embed(text)
    }
}

fn db_path(dir: &TempDir, name: &str) -> PathBuf {
    dir.path().join(format!("{name}{SQLITE_SUFFIX}"))
}

fn open_with_emb_and_cfg(
    path: &Path,
    emb: Arc<dyn Embedder>,
    cfg: EngineConfig,
) -> Result<fathomdb_engine::OpenedEngine, EngineOpenError> {
    Engine::open_with_test_choice_and_config_for_test(path, TestEmbedderChoice::Caller(emb), cfg)
}

fn node_write(
    kind: &str,
    logical_id: &str,
    body: &str,
    props: Option<BTreeMap<String, PropertyValue>>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: SourceId::new("test:s20").unwrap(),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: props,
    }
}

fn edge_write(logical_id: &str, from: &str, to: &str, body: Option<&str>) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: "relates".to_string(),
        from: from.to_string(),
        to: to.to_string(),
        source_id: SourceId::new("test:s20").unwrap(),
        logical_id: Some(logical_id.to_string()),
        body: body.map(ToString::to_string),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn assert_dpi_clean(path: &Path) {
    let report = inspect_data_plane_integrity(
        path,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .expect("dpi audit");
    assert!(report.findings.is_empty(), "expected 0 DPI findings, got {:?}", report.findings);
}

#[test]
fn s20_p2_open_reopen_and_pre_cuda_claim_validation() {
    let dir = TempDir::new().unwrap();
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new(8));

    // 1. Default store persists 'all_revisions'.
    let p_default = db_path(&dir, "default_retention");
    let default_gen_id = {
        let opened = Engine::open_with_embedder_for_test(&p_default, Arc::clone(&emb)).unwrap();
        assert_eq!(opened.engine.vector_retention(), VectorRetentionMode::AllRevisions);
        let st = opened.engine.read_projection_generation_status().unwrap();
        opened.engine.close().unwrap();
        st.declaration_sha256
    };
    {
        let conn = rusqlite::Connection::open(&p_default).unwrap();
        let stored: String = conn
            .query_row(
                "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, "all_revisions");
    }

    // 2. Opt-in ActiveOnly store persists 'active_only' and distinguishes declaration_digest.
    let p_active = db_path(&dir, "active_only_retention");
    let active_gen_id = {
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        let opened = open_with_emb_and_cfg(&p_active, Arc::clone(&emb), cfg).unwrap();
        assert_eq!(opened.engine.vector_retention(), VectorRetentionMode::ActiveOnly);
        let st = opened.engine.read_projection_generation_status().unwrap();
        opened.engine.close().unwrap();
        st.declaration_sha256
    };
    assert_ne!(
        default_gen_id, active_gen_id,
        "vector_retention must be included in declaration_digest"
    );
    {
        let conn = rusqlite::Connection::open(&p_active).unwrap();
        let stored: String = conn
            .query_row(
                "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, "active_only");
    }

    // Reopen with vector_retention = None honors persisted ActiveOnly.
    {
        let opened = Engine::open_with_embedder_for_test(&p_active, Arc::clone(&emb)).unwrap();
        assert_eq!(opened.engine.vector_retention(), VectorRetentionMode::ActiveOnly);
        opened.engine.close().unwrap();
    }

    // Writable mismatch fails closed with VectorRetentionMismatch BEFORE CUDA claim.
    {
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::AllRevisions);
        let err =
            Engine::open_with_choice_and_config(&p_active, EmbedderChoice::None, cfg).unwrap_err();
        assert!(
            matches!(
                err,
                EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::VectorRetentionMismatch
                )
            ),
            "expected VectorRetentionMismatch, got {err:?}"
        );
    }

    // Read-only reopen with None honors ActiveOnly; mismatch fails closed.
    {
        let ro = Engine::open_readonly_with_choice_and_config(
            &p_active,
            EmbedderChoice::None,
            EngineConfig::default(),
        )
        .unwrap();
        assert_eq!(ro.engine.vector_retention(), VectorRetentionMode::ActiveOnly);
        ro.engine.close().unwrap();
    }
    {
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::AllRevisions);
        let err =
            Engine::open_readonly_with_choice_and_config(&p_active, EmbedderChoice::None, cfg)
                .unwrap_err();
        assert!(
            matches!(
                err,
                EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::VectorRetentionMismatch
                )
            ),
            "readonly mismatch expected VectorRetentionMismatch, got {err:?}"
        );
    }

    // Read-only open on absent 'default' profile row treats persisted as 'all_revisions',
    // so requesting Some(ActiveOnly) fails closed with VectorRetentionMismatch.
    let p_absent = db_path(&dir, "absent_profile");
    {
        let opened = Engine::open_with_choice(&p_absent, EmbedderChoice::None).unwrap();
        opened.engine.close().unwrap();
        let conn = rusqlite::Connection::open(&p_absent).unwrap();
        conn.execute("DELETE FROM _fathomdb_embedder_profiles", []).unwrap();
    }
    {
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        let err =
            Engine::open_readonly_with_choice_and_config(&p_absent, EmbedderChoice::None, cfg)
                .unwrap_err();
        assert!(
            matches!(
                err,
                EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::VectorRetentionMismatch
                )
            ),
            "readonly absent-profile Some(ActiveOnly) must fail with VectorRetentionMismatch, got {err:?}"
        );
    }
}

#[test]
fn s20_p2_churn_lifted_cap_compaction_gdpr_canary_and_dpi() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p2_compaction_gdpr");
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new(8));
    let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        opened.engine.close().unwrap();
    }
    // Use chunk_rows = 4 so 70 chunks = 280 rows (fast, exercises > 64 sparse chunks!).
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4 WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }

    let canary_attr_tag = "GDPR_S20_CANARY_9f8e7d6c5b4a";
    {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        opened
            .engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "secret_tag".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .unwrap();
        // Seed 70 chunks x 4 rows = 280 rows. Slot 0 in each chunk stays active; slots 1..4 get superseded.
        let mut writes = Vec::with_capacity(280);
        for c in 0..70_usize {
            for s in 0..4_usize {
                let lid = format!("doc-{c}-{s}");
                let body = if s == 0 {
                    format!("initial body chunk {c} slot {s}")
                } else {
                    format!("GDPR_CANARY_VEC initial body chunk {c} slot {s}")
                };
                let props = if s == 0 {
                    Some(BTreeMap::from([(
                        "secret_tag".to_string(),
                        PropertyValue::String("keep-active".to_string()),
                    )]))
                } else {
                    Some(BTreeMap::from([(
                        "secret_tag".to_string(),
                        PropertyValue::String(format!("{canary_attr_tag}-{c}-{s}")),
                    )]))
                };
                writes.push(node_write("doc", &lid, &body, props));
            }
        }
        opened.engine.write(&writes).unwrap();
        opened.engine.drain(30_000).unwrap();

        // Supersede slots 1..4 in every chunk (75% dead -> 70 sparse chunks > 64!).
        let mut updates = Vec::with_capacity(210);
        for c in 0..70_usize {
            for s in 1..4_usize {
                let lid = format!("doc-{c}-{s}");
                let body = format!("updated body chunk {c} slot {s}");
                let props = Some(BTreeMap::from([(
                    "secret_tag".to_string(),
                    PropertyValue::String("scrubbed-replacement".to_string()),
                )]));
                updates.push(node_write("doc", &lid, &body, props));
            }
        }
        opened.engine.write(&updates).unwrap();
        opened.engine.drain(30_000).unwrap();

        // Compact(1) must respect tiny max_pages cap = 1 chunk.
        let tiny = opened.engine.compact(1).unwrap();
        assert_eq!(tiny.vector_chunks_compacted, 1, "compact(1) must bound to 1 chunk");

        // Compact(u32::MAX) must lift the old 64-chunk cap and repack all remaining >= 65 chunks!
        let full = opened.engine.compact(u32::MAX).unwrap();
        assert!(
            full.vector_chunks_compacted >= 65,
            "expected >= 65 compacted chunks with lifted cap, got {}",
            full.vector_chunks_compacted
        );
        assert!(
            full.page_count_after <= full.page_count_before,
            "compaction should not grow page_count: before={} after={}",
            full.page_count_before,
            full.page_count_after
        );
        opened.engine.close().unwrap();
    }

    // Verify zero superseded vectors remain, zero raw canary bytes in vector chunk attrs,
    // and full DPI passes with 0 findings.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let active_vecs: i64 =
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0)).unwrap();
        assert_eq!(active_vecs, 280, "only the 280 active heads should retain vectors");
        let sup_vecs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_rows vr \
                 JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor \
                 WHERE cn.superseded_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sup_vecs, 0, "0 superseded rows may retain vectors under ActiveOnly");
        let attr_canary_hits: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_chunk_attrs WHERE instr(CAST(values_blob AS TEXT), ?1) > 0",
                [canary_attr_tag],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attr_canary_hits, 0, "retired vector attrs must not retain GDPR canary");
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    }
    // Raw-byte .sqlite file scan: under PRAGMA secure_delete = ON, zero raw bytes of the
    // superseded canary f32 embedding may survive anywhere in the database file!
    let canary_vec_bytes: Vec<u8> = [
        0.1337_1337_f32,
        -0.4242_4242_f32,
        0.9876_543_f32,
        -0.1122_3344_f32,
        0.5566_7788_f32,
        -0.3141_5927_f32,
        0.2718_2818_f32,
        -0.8675_309_f32,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .collect();
    let raw_db_bytes = std::fs::read(&path).unwrap();
    assert!(
        !raw_db_bytes.windows(canary_vec_bytes.len()).any(|w| w == canary_vec_bytes.as_slice()),
        "raw-byte GDPR canary vector leaked in .sqlite file after ActiveOnly retirement + compact"
    );
    assert_dpi_clean(&path);

    // Offline compact_offline also lifts the 64-chunk cap (> 64 sparse chunks)!
    let path_offline = db_path(&dir, "p2_compaction_offline");
    {
        let opened = open_with_emb_and_cfg(&path_offline, Arc::clone(&emb), cfg.clone()).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        opened.engine.close().unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path_offline).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4 WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }
    {
        let opened = open_with_emb_and_cfg(&path_offline, Arc::clone(&emb), cfg.clone()).unwrap();
        let mut writes = Vec::with_capacity(280);
        for c in 0..70_usize {
            for s in 0..4_usize {
                writes.push(node_write(
                    "doc",
                    &format!("o-{c}-{s}"),
                    &format!("off v1 {c} {s}"),
                    None,
                ));
            }
        }
        opened.engine.write(&writes).unwrap();
        opened.engine.drain(30_000).unwrap();
        let mut updates = Vec::with_capacity(210);
        for c in 0..70_usize {
            for s in 1..4_usize {
                updates.push(node_write(
                    "doc",
                    &format!("o-{c}-{s}"),
                    &format!("off v2 {c} {s}"),
                    None,
                ));
            }
        }
        opened.engine.write(&updates).unwrap();
        opened.engine.drain(30_000).unwrap();
        opened.engine.close().unwrap();
    }
    let offline_report = compact_offline(&path_offline, u32::MAX).unwrap();
    assert!(
        offline_report.vector_chunks_compacted > 64,
        "offline compact_offline must lift 64-chunk cap, got {}",
        offline_report.vector_chunks_compacted
    );
    assert_dpi_clean(&path_offline);
}

#[test]
fn s20_p2_dpi_negative_tamper_catches_unpruned_superseded_vector() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p2_dpi_tamper");
    let det = Arc::new(DeterministicEmbedder::new(8));
    let emb: Arc<dyn Embedder> = det.clone();
    let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    let v1_cursor = {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        let c1 = opened
            .engine
            .write(&[node_write("doc", "item-1", "alpha version one", None)])
            .unwrap()
            .cursor;
        opened.engine.drain(10_000).unwrap();
        opened.engine.close().unwrap();
        c1
    };

    // Reopen, supersede v1 -> v2, verify clean.
    {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        opened.engine.write(&[node_write("doc", "item-1", "beta version two", None)]).unwrap();
        opened.engine.drain(10_000).unwrap();
        opened.engine.close().unwrap();
    }
    assert_dpi_clean(&path);

    // Tamper: manually re-insert a complete vector tuple for superseded v1_cursor!
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let emb_bytes: Vec<u8> =
            det.vector_for("alpha version one").into_iter().flat_map(f32::to_le_bytes).collect();
        conn.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES(?1, 'doc', ?1)",
            [v1_cursor as i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_spans(vector_rowid, write_cursor, window_number, byte_start, byte_end, body_length) \
             VALUES(?1, ?1, 0, 0, 17, 17)",
            [v1_cursor as i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_chunks(\
             chunk_id, scope, kind, source_type, row_count, live_count, active_head_count,\
             min_valid_from, max_valid_until, min_created_at, max_created_at,\
             rowids_blob, bin_blob, active_mask, lifecycle_blob,\
             valid_from_blob, valid_until_blob, created_at_blob, statuses_blob)\
             VALUES(99999, '', 'doc', 'article', 1, 1, 0, ?1, ?2, 0, 0, ?3, ?4, X'01', X'02', ?5, ?6, ?7, X'0000')",
            rusqlite::params![
                i64::MIN,
                i64::MAX,
                (v1_cursor as i64).to_le_bytes().as_slice(),
                [0u8].as_slice(),
                i64::MIN.to_le_bytes().as_slice(),
                i64::MAX.to_le_bytes().as_slice(),
                0i64.to_le_bytes().as_slice(),
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_row_loc(rowid, chunk_id, slot, created_at, status) VALUES(?1, 99999, 0, 0, '')",
            [v1_cursor as i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_f32(rowid, embedding) VALUES(?1, ?2)",
            rusqlite::params![v1_cursor as i64, emb_bytes],
        )
        .unwrap();
    }

    // 1. DPI ActiveSearchableOrphans must flag the unpruned superseded vector as DenseProjectionOutsideMembership!
    let report = inspect_data_plane_integrity(
        &path,
        DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            10_000,
            100,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        report.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::DenseProjectionOutsideMembership
                && f.write_cursor == Some(v1_cursor)
        }),
        "DPI must catch unpruned superseded vector on ActiveOnly store: {:?}",
        report.findings
    );

    // 2. read_projection_generation_status must fail closed (4-way completion SQL)!
    let reopened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg).unwrap();
    let status_res = reopened.engine.read_projection_generation_status();
    assert!(
        status_res.is_err(),
        "read_projection_generation_status must fail closed on unpruned superseded vector: {status_res:?}"
    );
    reopened.engine.close().unwrap();
}

#[test]
fn s20_p2_supersession_before_drain_race_success_and_failure() {
    for fail_on_trigger in [false, true] {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, &format!("p2_race_fail_{fail_on_trigger}"));
        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let embedder: Arc<dyn Embedder> = Arc::new(BarrierEmbedder {
            inner: DeterministicEmbedder::new(8),
            trigger_substring: "RACE_TARGET_V1".to_string(),
            fail_on_trigger,
            triggered: Arc::new(AtomicBool::new(false)),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        });
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        let opened = open_with_emb_and_cfg(&path, embedder, cfg).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();

        // Write v1 (will block inside embedder.embed while in-flight).
        let c1 = opened
            .engine
            .write(&[node_write("doc", "race-1", "RACE_TARGET_V1 payload", None)])
            .unwrap()
            .cursor;
        // Wait until worker is actively inside embed() for c1.
        entered.wait();

        // Supersede c1 -> c2 WHILE c1's embedding is still in flight!
        let c2 = opened
            .engine
            .write(&[node_write("doc", "race-1", "replacement v2 payload", None)])
            .unwrap()
            .cursor;
        assert!(c2 > c1);

        // Release worker so ProjectionOutcome::Success (or Failure) arrives for superseded c1.
        release.wait();
        opened.engine.drain(15_000).unwrap();

        let status = opened.engine.read_projection_generation_status().unwrap();
        assert_eq!(status.pending_count, 0, "advance_projection_cursor must not stall");
        assert_eq!(
            status.failed_count, 0,
            "raced Failure must not record failure for superseded row"
        );
        opened.engine.close().unwrap();

        // Verify c1 has 0 vector rows and terminal='up_to_date', and DPI is clean.
        let conn = rusqlite::Connection::open(&path).unwrap();
        let c1_vecs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_rows WHERE write_cursor = ?1",
                [c1 as i64],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c1_vecs, 0, "superseded raced cursor must have 0 vector rows");
        let c1_term: String = conn
            .query_row(
                "SELECT state FROM _fathomdb_projection_terminal WHERE write_cursor = ?1",
                [c1 as i64],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(c1_term, "up_to_date");
        assert_dpi_clean(&path);
    }
}

#[test]
fn s20_p2_include_superseded_o1_soft_fallback() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p2_soft_fallback");
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new(8));
    let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
    let opened = open_with_emb_and_cfg(&path, emb, cfg).unwrap();
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    opened
        .engine
        .write(&[node_write("doc", "only-active", "quantum entanglement photon", None)])
        .unwrap();
    opened.engine.drain(10_000).unwrap();

    // Even with 0 superseded rows on an ActiveOnly store, include_superseded = true must
    // return lexical hits with SoftFallback { branch: Vector } in O(1).
    let view = ReadView { include_superseded: true, ..ReadView::default() };
    let res = opened.engine.search_view("quantum", &view).unwrap();
    assert!(!res.results.is_empty(), "lexical hits must still be returned");
    let fb = res
        .soft_fallback
        .as_ref()
        .expect("expected SoftFallback on ActiveOnly + include_superseded");
    assert_eq!(fb.branch, SoftFallbackBranch::Vector);

    // CollapseOptions with include_superseded = true is refused cleanly by validate_view.
    let collapse = CollapseOptions::new("parent").unwrap();
    let err = opened
        .engine
        .search_reranked_view_with_ce_options(
            "quantum",
            None,
            0,
            false,
            0.5,
            20,
            false,
            &view,
            10,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            Some(&collapse),
        )
        .unwrap_err();
    let _ = err;

    opened.engine.close().unwrap();
}

#[test]
fn s20_p2_rebuild_and_logical_export_v2_roundtrip() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p2_rebuild_export");
    let det = Arc::new(DeterministicEmbedder::new(8));
    let emb: Arc<dyn Embedder> = det.clone();
    let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        opened
            .engine
            .write(&[
                node_write("doc", "n1", "alpha node v1", None),
                node_write("doc", "n2", "beta node v1", None),
                edge_write("e1", "n1", "n2", Some("edge body v1")),
            ])
            .unwrap();
        opened.engine.drain(10_000).unwrap();
        opened
            .engine
            .write(&[
                node_write("doc", "n1", "alpha node v2", None),
                edge_write("e1", "n1", "n2", Some("edge body v2")),
            ])
            .unwrap();
        opened.engine.drain(10_000).unwrap();

        // 1. rebuild_projections (include_fts = true): superseded rows get FTS + terminal, 0 vector re-enqueues.
        det.reset_calls();
        opened.engine.rebuild_projections().unwrap();
        opened.engine.drain(10_000).unwrap();
        assert_eq!(
            det.call_count(),
            3,
            "rebuild_projections under ActiveOnly must only re-embed the 3 active heads (n1 v2, n2 v1, e1 v2)"
        );
        // Historical lexical search still sees v1 via rebuilt FTS!
        let hist = opened
            .engine
            .search_view("v1", &ReadView { include_superseded: true, ..ReadView::default() })
            .unwrap();
        assert!(
            hist.results.iter().any(|h| h.body.contains("alpha node v1")),
            "rebuild_projections must rebuild FTS for superseded rows"
        );

        // 2. rebuild_vectors (include_fts = false): only re-embeds 3 active heads.
        det.reset_calls();
        opened.engine.rebuild_vectors().unwrap();
        opened.engine.drain(10_000).unwrap();
        assert_eq!(
            det.call_count(),
            3,
            "rebuild_vectors under ActiveOnly must only re-embed the 3 active heads"
        );
        opened.engine.close().unwrap();
    }
    assert_dpi_clean(&path);

    // 3. logical-export/v2 roundtrip (both reuse_vectors=true and reuse_vectors=false).
    let archive_path = dir.path().join("export_v2.tar.zst");
    let exp = export_logical_archive_v2(
        &path,
        &archive_path,
        LogicalExportV2Options { include_vectors: true, ..LogicalExportV2Options::default() },
    )
    .unwrap();
    assert!(exp.include_vectors);

    for reuse_vectors in [true, false] {
        let imported_path = db_path(&dir, &format!("imported_reuse_{reuse_vectors}"));
        let imp = import_logical_archive_v2(
            &archive_path,
            &imported_path,
            LogicalImportV2Options { reuse_vectors, ..LogicalImportV2Options::default() },
        )
        .unwrap();
        if reuse_vectors {
            assert!(imp.reused_vectors);
            let opened =
                open_with_emb_and_cfg(&imported_path, Arc::clone(&emb), EngineConfig::default())
                    .unwrap();
            assert_eq!(opened.engine.vector_retention(), VectorRetentionMode::ActiveOnly);
            opened.engine.drain(10_000).unwrap();
            let st = opened.engine.read_projection_generation_status().unwrap();
            assert_eq!(st.pending_count, 0);
            assert_eq!(st.failed_count, 0);
            opened.engine.close().unwrap();
            assert_dpi_clean(&imported_path);
        } else {
            assert!(!imp.reused_vectors);
            // Without `--reuse-vectors`, import seeds the default embedder profile and keeps
            // `vector_retention = 'active_only'`, enqueuing ONLY the 3 active heads (0 superseded!).
            let opened = Engine::open_with_choice(&imported_path, EmbedderChoice::None).unwrap();
            assert_eq!(opened.engine.vector_retention(), VectorRetentionMode::ActiveOnly);
            let st = opened.engine.read_projection_generation_status().unwrap();
            assert_eq!(
                st.pending_count, 3,
                "only the 3 active heads must be pending after !reuse_vectors import"
            );
            assert_eq!(st.failed_count, 0);
            opened.engine.close().unwrap();
            assert_dpi_clean(&imported_path);
        }
    }
}

#[test]
fn s20_p2_fault_injection_crash_mid_compaction_rolls_back_cleanly() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p2_compact_rollback");
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new(8));
    let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);

    {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        opened.engine.configure_vector_kind_for_test("doc").unwrap();
        opened.engine.close().unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4 WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }
    {
        let opened = open_with_emb_and_cfg(&path, Arc::clone(&emb), cfg.clone()).unwrap();
        let writes: Vec<_> = (0..12)
            .map(|i| node_write("doc", &format!("k-{i}"), &format!("body one {i}"), None))
            .collect();
        opened.engine.write(&writes).unwrap();
        opened.engine.drain(10_000).unwrap();
        let updates: Vec<_> = (0..12)
            .filter(|i| i % 4 != 0)
            .map(|i| node_write("doc", &format!("k-{i}"), &format!("body two {i}"), None))
            .collect();
        opened.engine.write(&updates).unwrap();
        opened.engine.drain(10_000).unwrap();
        opened.engine.close().unwrap();
    }

    // Install a fault trigger that aborts on INSERT INTO _fathomdb_vector_chunks (mid-repack,
    // AFTER the sparse source chunks have already been deleted inside the SAVEPOINT!).
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER test_abort_compact_insert \
             BEFORE INSERT ON _fathomdb_vector_chunks \
             BEGIN SELECT RAISE(ABORT, 'simulated crash mid-compact'); END;",
        )
        .unwrap();
    }
    let err = compact_offline(&path, u32::MAX);
    assert!(err.is_err(), "injected mid-compaction fault must fail compact");

    // Drop fault trigger and verify SAVEPOINT rolled back atomically: 0 data loss, 0 DPI findings.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TRIGGER test_abort_compact_insert;").unwrap();
    }
    assert_dpi_clean(&path);
    let ok = compact_offline(&path, u32::MAX).unwrap();
    assert!(ok.vector_chunks_compacted >= 3);
    assert_dpi_clean(&path);
}

#[test]
fn s20_p1_disabled_optimization_differential_oracle() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "p1_oracle");
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new(8));
    let opened = Engine::open_with_embedder_for_test(&path, Arc::clone(&emb)).unwrap();
    opened
        .engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "tag".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "body".into(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    source: None,
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .unwrap();

    // Seed 40 active docs, then supersede half of them twice to create superseded chunks.
    let initial: Vec<_> = (0..40)
        .map(|i| {
            node_write(
                "doc",
                &format!("doc-{i}"),
                &format!("oracle corpus topic_{} item_{i}", i % 5),
                Some(BTreeMap::from([
                    ("parent".to_string(), PropertyValue::String(format!("g-{}", i % 8))),
                    ("tag".to_string(), PropertyValue::String(format!("t-{}", i % 3))),
                ])),
            )
        })
        .collect();
    opened.engine.write(&initial).unwrap();
    opened.engine.drain(15_000).unwrap();

    for rev in 1..=2 {
        let updates: Vec<_> = (0..20)
            .map(|i| {
                node_write(
                    "doc",
                    &format!("doc-{i}"),
                    &format!("oracle corpus rev_{rev} topic_{} item_{i}", i % 5),
                    Some(BTreeMap::from([
                        ("parent".to_string(), PropertyValue::String(format!("g-{}", i % 8))),
                        ("tag".to_string(), PropertyValue::String(format!("t-{}", i % 3))),
                    ])),
                )
            })
            .collect();
        opened.engine.write(&updates).unwrap();
        opened.engine.drain(15_000).unwrap();
    }

    // Collect P1 (active_head_count > 0) results across hybrid, f3_selective, collapse_grouped.
    let q = "oracle corpus topic_2";
    let mut f3_filter = SearchFilter::default();
    f3_filter.kind = Some("doc".into());
    f3_filter.property_predicates.push(fathomdb_engine::PropertyPredicate::Compare {
        key: "tag".into(),
        op: fathomdb_engine::PropertyComparisonOp::Eq,
        value: PropertyValue::String("t-1".into()),
    });
    let collapse = CollapseOptions::new("parent").unwrap();

    let p1_hybrid = opened.engine.search(q).unwrap();
    let p1_f3 = opened.engine.search_filtered(q, Some(f3_filter.clone())).unwrap();
    let p1_grouped = opened
        .engine
        .search_reranked_view_with_ce_options(
            q,
            None,
            0,
            false,
            0.5,
            20,
            false,
            &ReadView::default(),
            10,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            Some(&collapse),
        )
        .unwrap();
    opened.engine.close().unwrap();

    // Disabled-optimization oracle: bump active_head_count = live_count on every chunk in a clone
    // so every chunk is scanned as if `WHERE live_count > 0` were used (full scan, zero skipping).
    let oracle_path = db_path(&dir, "p1_oracle_fullscan");
    std::fs::copy(&path, &oracle_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&oracle_path).unwrap();
        conn.execute("UPDATE _fathomdb_vector_chunks SET active_head_count = live_count", [])
            .unwrap();
    }
    let oracle = Engine::open_with_embedder_for_test(&oracle_path, emb).unwrap();
    let b0_hybrid = oracle.engine.search(q).unwrap();
    let b0_f3 = oracle.engine.search_filtered(q, Some(f3_filter)).unwrap();
    let b0_grouped = oracle
        .engine
        .search_reranked_view_with_ce_options(
            q,
            None,
            0,
            false,
            0.5,
            20,
            false,
            &ReadView::default(),
            10,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            Some(&collapse),
        )
        .unwrap();
    oracle.engine.close().unwrap();

    for (label, p1, b0) in [
        ("hybrid", &p1_hybrid.results, &b0_hybrid.results),
        ("f3_selective", &p1_f3.results, &b0_f3.results),
        ("collapse_grouped", &p1_grouped.results, &b0_grouped.results),
    ] {
        assert_eq!(p1.len(), b0.len(), "{label}: result count mismatch");
        for (idx, (a, b)) in p1.iter().zip(b0.iter()).enumerate() {
            assert_eq!(a.write_cursor, b.write_cursor, "{label}: rank change at index {idx}");
            assert_eq!(
                (a.score - b.score).abs(),
                0.0,
                "{label}: score diff at index {idx}: {} vs {}",
                a.score,
                b.score
            );
        }
    }
}
