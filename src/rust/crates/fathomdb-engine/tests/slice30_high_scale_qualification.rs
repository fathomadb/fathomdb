//! Slice 30 (`HIGH-SCALE-GRAPH-AND-OPS-1F`, ADR #117) — `100k` nodes / `1M` bodyless
//! edges / `100k` active vectors scale qualification suite.
//!
//! Gated on `AGENT_LONG=1` or `FATHOMDB_SCALE_QUAL=1` (fast no-op skip in default
//! `agent-test.sh`; executed under `AGENT_LONG=1 ./scripts/check.sh` and Slice `65`).
//!
//! Routes scratch DBs to `FATHOMDB_SCALE_TMPDIR` or `/mnt/data/worktrees/.scale-scratch-...`
//! (falling back to `std::env::temp_dir()` if `/mnt/data/worktrees` is absent) with an RAII
//! cleanup guard.
#![cfg(all(feature = "operator", feature = "test-hooks"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    set_slice41_sql_trace_enabled_for_test, take_slice41_sql_trace_for_test, ActuationBatchV1,
    ActuationOperationV1, ArtifactRevisionId, CanonicalHash, CheckIntegrityOpts,
    DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1, DataPlaneIntegrityRequestV1,
    Engine, EngineError, GraphArmOptions, GraphExpandRequestV1, GraphReadContextV1, GraphSeedV1,
    GraphTruncationReasonV1, IdSpace, InitialState, PreparedWrite, ProjectionFts,
    ProjectionGenerationErrorReason, ProjectionRole, ProjectionSpec, ProjectionVector,
    PropertyComparisonOp, PropertyEntityClass, PropertyMap, PropertyPredicate, PropertyValue,
    ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1, ReadView, SearchFilter, Section,
    SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId, SourceVersionId,
    TraversalDirection, WriteProvenanceV1,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
struct FixedScaleEmbedder;

impl Embedder for FixedScaleEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice30-scale-qual", "v1", 8)
    }

    fn embed(&self, _text: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0])
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        Ok(vec![vec![0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0]; texts.len()])
    }
}

struct ScaleScratchDir {
    path: PathBuf,
}

impl ScaleScratchDir {
    fn create() -> Self {
        let base = if let Some(dir) = std::env::var_os("FATHOMDB_SCALE_TMPDIR") {
            PathBuf::from(dir)
        } else {
            let worktrees_root = Path::new("/mnt/data/worktrees");
            if worktrees_root.is_dir() {
                worktrees_root.to_path_buf()
            } else {
                std::env::temp_dir()
            }
        };
        let pid = std::process::id();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = base.join(format!(".scale-scratch-s30-{pid}-{nanos}"));
        std::fs::create_dir_all(&path).expect("create scale scratch dir");
        Self { path }
    }

    fn db_path(&self, name: &str) -> PathBuf {
        self.path.join(format!("{name}{SQLITE_SUFFIX}"))
    }
}

impl Drop for ScaleScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn read_proc_status_kb(field: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(field) {
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(kb);
        }
    }
    None
}

fn vm_hwm_bytes() -> u64 {
    read_proc_status_kb("VmHWM:").unwrap_or(0) * 1024
}

fn vm_rss_bytes() -> u64 {
    read_proc_status_kb("VmRSS:").unwrap_or(0) * 1024
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn vector_spec() -> ProjectionSpec {
    ProjectionSpec {
        name: "memory".into(),
        roles: [ProjectionRole::Searchable].into_iter().collect(),
        fts: Some(ProjectionFts { tokenizer: None }),
        vector: Some(ProjectionVector { embedder: None, dense_readiness: None, kinds: None }),
        source: None,
        entity_class: PropertyEntityClass::Node,
    }
}

fn node_write(id: &str, kind: &str, body: &str) -> PreparedWrite {
    PreparedWrite::Node {
        logical_id: Some(id.into()),
        kind: kind.into(),
        body: body.into(),
        source_id: SourceId::new("src:scale-qual").unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn edge_write(
    lid: String,
    from: String,
    to: String,
    kind: &str,
    weight: Option<i64>,
) -> PreparedWrite {
    let properties = weight.map(|w| {
        let mut props = PropertyMap::new();
        props.insert("weight".into(), PropertyValue::Int(w));
        props
    });
    PreparedWrite::Edge {
        logical_id: Some(lid),
        kind: kind.into(),
        from,
        to,
        source_id: SourceId::new("src:scale-qual").unwrap(),
        body: None,
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties,
    }
}

#[test]
fn slice30_100k_nodes_1m_edges_100k_vectors_high_scale_qualification() {
    if std::env::var_os("AGENT_LONG").is_none() && std::env::var_os("FATHOMDB_SCALE_QUAL").is_none()
    {
        return;
    }

    const TOTAL_NODES: usize = 100_000;
    const TOTAL_EDGES: usize = 1_000_000;
    const SUPERHUB_DEGREE: usize = 130_000;
    const HUB25K_DEGREE: usize = 25_000;
    const HUB500_DEGREE: usize = 500;

    let scratch = ScaleScratchDir::create();
    let db_path = scratch.db_path("scale-100k-1m-100k");
    let t_setup = Instant::now();

    // Phase 0: Build genuine Schema-42 100k-node / 1M-edge / 100k-vector database.
    {
        let engine = Engine::open_with_embedder_for_test(&db_path, Arc::new(FixedScaleEmbedder))
            .expect("open scale db")
            .engine;
        engine.configure_projections(&[vector_spec()], &[]).expect("configure projections");

        // 1. Write 100,000 nodes (including hub-500, superhub-130k, hub-25000, and 99,997 indexed nodes).
        let special = [
            ("hub-500", "scale hub500 anchor node"),
            ("superhub-130k", "scale superhub 130k node"),
            ("hub-25000", "unique_scale_qual_hub25k_anchor_token"),
        ];
        let mut batch = Vec::with_capacity(10_000);
        for (lid, body) in special {
            batch.push(node_write(lid, "doc", body));
        }
        for i in 0..(TOTAL_NODES - special.len()) {
            batch.push(node_write(
                &format!("n-{i:06}"),
                "doc",
                &format!("scale qualification document node {i}"),
            ));
            if batch.len() >= 10_000 {
                engine.write(&batch).expect("write node batch");
                batch.clear();
                engine.drain(120_000).expect("drain 10k node batch");
            }
        }
        if !batch.is_empty() {
            engine.write(&batch).expect("write final node batch");
            batch.clear();
            engine.drain(120_000).expect("drain final node batch");
        }

        // 2. Seed provenanced fixture (canonical source + derived node + derived edge + dependency).
        let prov_body = "scale qualification canonical provenance source";
        let prov_hash = sha256_hex(prov_body);
        engine
            .actuate(
                ActuationBatchV1::new(
                    "scale-qual-prov",
                    vec![
                        ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                            logical_id: Some("prov-src".into()),
                            kind: "doc".into(),
                            body: prov_body.into(),
                            source_id: SourceId::new("src:scale-prov").unwrap(),
                            state: InitialState::Active,
                            reason: None,
                            valid_from: None,
                            valid_until: None,
                            provenance: WriteProvenanceV1::canonical(
                                ArtifactRevisionId::new("sr-qual").unwrap(),
                                SourceVersionId::new("sv-qual").unwrap(),
                            ),
                            properties: None,
                        }),
                        ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                            logical_id: Some("prov-der-node".into()),
                            kind: "doc".into(),
                            body: "scale qualification derived node".into(),
                            source_id: SourceId::new("src:scale-prov").unwrap(),
                            state: InitialState::Active,
                            reason: None,
                            valid_from: None,
                            valid_until: None,
                            provenance: WriteProvenanceV1::derived(
                                ArtifactRevisionId::new("dr-qual-node").unwrap(),
                                SourceVersionId::new("sv-qual").unwrap(),
                                SourceRevisionId::new("sr-qual").unwrap(),
                                SourceLocator::whole_body(),
                                CanonicalHash::sha256(prov_hash.clone()).unwrap(),
                            ),
                            properties: None,
                        }),
                        ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                            logical_id: Some("prov-der-edge".into()),
                            kind: "supports".into(),
                            from: "prov-src".into(),
                            to: "prov-der-node".into(),
                            source_id: SourceId::new("src:scale-prov").unwrap(),
                            body: None,
                            t_valid: None,
                            t_invalid: None,
                            confidence: None,
                            extractor_model_id: None,
                            temporal_fallback: None,
                            provenance: WriteProvenanceV1::derived(
                                ArtifactRevisionId::new("dr-qual-edge").unwrap(),
                                SourceVersionId::new("sv-qual").unwrap(),
                                SourceRevisionId::new("sr-qual").unwrap(),
                                SourceLocator::whole_body(),
                                CanonicalHash::sha256(prov_hash).unwrap(),
                            ),
                            properties: None,
                        }),
                        ActuationOperationV1::RegisterSourceDependency(
                            SourceDependencyRegistrationV1::new(
                                "dep-qual-1",
                                "sr-qual",
                                "dr-qual-node",
                            )
                            .unwrap(),
                        ),
                    ],
                )
                .unwrap(),
            )
            .expect("actuate provenance fixture");

        // 3. Embed all 100k+ active nodes into packed Path A vector chunks (~391 chunks).
        let t_embed = Instant::now();
        engine.drain(300_000).expect("drain 100k vectors");
        eprintln!(
            "[scale-qual] 100k nodes written & embedded in {:.2}s (drain {:.2}s)",
            t_setup.elapsed().as_secs_f64(),
            t_embed.elapsed().as_secs_f64()
        );

        // 4. Write 1,000,000 bodyless edges in bounded 10,000-edge batches.
        let t_edges = Instant::now();
        let mut edge_batch = Vec::with_capacity(10_000);
        let mut edges_written = 0usize;
        let flush_edges = |eng: &Engine, buf: &mut Vec<PreparedWrite>| {
            if !buf.is_empty() {
                eng.write(buf).expect("write edge batch");
                buf.clear();
            }
        };

        // 4a. hub-500 -> superhub-130k + 499 other spokes (500 edges).
        edge_batch.push(edge_write(
            "h500-e-0000".into(),
            "hub-500".into(),
            "superhub-130k".into(),
            "rel",
            None,
        ));
        edges_written += 1;
        for i in 1..HUB500_DEGREE {
            edge_batch.push(edge_write(
                format!("h500-e-{i:04}"),
                "hub-500".into(),
                format!("n-{i:06}"),
                "rel",
                None,
            ));
            edges_written += 1;
        }
        flush_edges(&engine, &mut edge_batch);

        // 4b. superhub-130k -> 130,000 outgoing edges across 99k nodes (some multi-kind).
        for i in 0..SUPERHUB_DEGREE {
            let target_idx = i % 99_997;
            let kind = if i < 99_997 { "rel" } else { "links" };
            edge_batch.push(edge_write(
                format!("sh-e-{i:06}"),
                "superhub-130k".into(),
                format!("n-{target_idx:06}"),
                kind,
                None,
            ));
            edges_written += 1;
            if edge_batch.len() >= 10_000 {
                flush_edges(&engine, &mut edge_batch);
            }
        }
        flush_edges(&engine, &mut edge_batch);

        // 4c. hub-25000 -> 25,000 outgoing edges (first 500 carry weight=10 for predicate arm).
        for i in 0..HUB25K_DEGREE {
            let weight = if i < 500 { Some(10) } else { None };
            edge_batch.push(edge_write(
                format!("h25k-e-{i:05}"),
                "hub-25000".into(),
                format!("n-{i:06}"),
                "rel",
                weight,
            ));
            edges_written += 1;
            if edge_batch.len() >= 10_000 {
                flush_edges(&engine, &mut edge_batch);
            }
        }
        flush_edges(&engine, &mut edge_batch);

        // 4d. Background bulk edges to reach exact 1,000,000 bodyless edges.
        let remaining = TOTAL_EDGES - edges_written;
        for i in 0..remaining {
            let from_idx = (i * 7) % 99_997;
            let to_idx = (from_idx + 1 + (i % 13)) % 99_997;
            edge_batch.push(edge_write(
                format!("bg-e-{i:06}"),
                format!("n-{from_idx:06}"),
                format!("n-{to_idx:06}"),
                "rel",
                None,
            ));
            edges_written += 1;
            if edge_batch.len() >= 10_000 {
                flush_edges(&engine, &mut edge_batch);
            }
        }
        flush_edges(&engine, &mut edge_batch);
        assert_eq!(edges_written, TOTAL_EDGES);
        eprintln!(
            "[scale-qual] 1M bodyless edges written in {:.2}s (total setup {:.2}s)",
            t_edges.elapsed().as_secs_f64(),
            t_setup.elapsed().as_secs_f64()
        );
        engine.close().expect("close after setup");
    }

    // Run ANALYZE to test realistic post-ANALYZE query plans at 100k/1M scale!
    {
        let conn = Connection::open(&db_path).expect("open for ANALYZE");
        conn.execute_batch("ANALYZE;").expect("ANALYZE 100k/1M db");
    }

    // Reopen fresh so cold-open full-scan status() and streaming op HWM deltas are measured cleanly.
    let engine = Engine::open_with_embedder_for_test(&db_path, Arc::new(FixedScaleEmbedder))
        .expect("reopen scale db")
        .engine;

    // -----------------------------------------------------------------------
    // 1. Iterative Rust BFS on hub-500 d2 hitting 130k-edge superhub
    // -----------------------------------------------------------------------
    take_slice41_sql_trace_for_test();
    set_slice41_sql_trace_enabled_for_test(true);
    let t_bfs = Instant::now();
    let bfs_page = engine
        .graph_neighbors(
            "hub-500",
            2,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            None,
        )
        .expect("hub-500 d2 graph_neighbors");
    let bfs_ms = t_bfs.elapsed().as_secs_f64() * 1000.0;
    set_slice41_sql_trace_enabled_for_test(false);
    let bfs_sqls = take_slice41_sql_trace_for_test();
    assert!(!bfs_page.complete, "hub-500 d2 -> superhub-130k must hit CteCap");
    assert_eq!(bfs_page.truncation_reason, Some(GraphTruncationReasonV1::CteCap));
    assert!(
        !bfs_sqls.iter().any(|s| s.to_ascii_uppercase().contains("WITH RECURSIVE")),
        "BFS must not use WITH RECURSIVE"
    );
    assert!(
        bfs_sqls.len() < 3_000,
        "BFS SQL step count must stay O(cte_cap), got {}",
        bfs_sqls.len()
    );
    eprintln!(
        "[scale-qual] W30-1 hub-500 d2 -> 130k superhub: {:.2}ms, sql_stmts={}, complete={}, reason={:?}",
        bfs_ms,
        bfs_sqls.len(),
        bfs_page.complete,
        bfs_page.truncation_reason
    );

    // -----------------------------------------------------------------------
    // 2. graph.expand hub-25000 depth-1 streaming pagination (20 pages)
    // -----------------------------------------------------------------------
    let t_expand = Instant::now();
    let mut cursor = None;
    let mut total_targets = 0usize;
    for page_idx in 0..20usize {
        let mut req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("hub-25000")],
            },
            TraversalDirection::Outgoing,
            GraphReadContextV1::Current {
                schema_version: 1,
                context: ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
            },
            1,
            50,
            10_000,
        );
        req.edge_kinds = vec!["rel".into()];
        req.cursor = cursor;
        let page = engine.graph_expand(&req).expect("hub-25000 d1 page must not hit bound");
        assert_eq!(page.targets.len(), 50, "page {page_idx} must return 50 targets");
        assert_eq!(
            page.work_units, 51,
            "page {page_idx} must scan exactly 51 raw edge rows (50 + 1 probe)"
        );
        assert!(!page.complete);
        total_targets += page.targets.len();
        cursor = page.next_cursor;
        assert!(cursor.is_some());
    }
    let expand_ms = t_expand.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(total_targets, 1_000);
    eprintln!(
        "[scale-qual] W30-2 hub-25000 d1 20 pages (1,000 targets): {:.2}ms total ({:.2}ms/page), work_units=51/page",
        expand_ms,
        expand_ms / 20.0
    );

    // -----------------------------------------------------------------------
    // 3. search(use_graph_arm = true) on hub-25000 with & without predicates
    // -----------------------------------------------------------------------
    let view = ReadView::default();
    let opts_plain = GraphArmOptions::default();
    let t_ga = Instant::now();
    let ga1 = engine
        .search_reranked_view_with_graph_options(
            "unique_scale_qual_hub25k_anchor_token",
            None,
            0,
            true,
            0.5,
            20,
            false,
            &view,
            20,
            None,
            &opts_plain,
        )
        .expect("graph_arm plain");
    let ga_plain_ms = t_ga.elapsed().as_secs_f64() * 1000.0;
    let ga2 = engine
        .search_reranked_view_with_graph_options(
            "unique_scale_qual_hub25k_anchor_token",
            None,
            0,
            true,
            0.5,
            20,
            false,
            &view,
            20,
            None,
            &opts_plain,
        )
        .expect("graph_arm plain repeat");
    assert!(
        ga1.results.iter().map(|h| h.id.value.as_str()).any(|id| id.starts_with("n-")),
        "graph_arm plain on hub-25000 must return actual n-* neighbor hits"
    );
    assert_eq!(
        ga1.results.iter().map(|h| h.write_cursor).collect::<Vec<_>>(),
        ga2.results.iter().map(|h| h.write_cursor).collect::<Vec<_>>(),
        "graph_arm plain must be strictly deterministic"
    );

    let mut opts_pred = GraphArmOptions::default();
    opts_pred.graph_edge_predicates = vec![PropertyPredicate::Compare {
        key: "weight".into(),
        op: PropertyComparisonOp::Gte,
        value: PropertyValue::Int(5),
    }];
    let t_ga_p = Instant::now();
    let gap1 = engine
        .search_reranked_view_with_graph_options(
            "unique_scale_qual_hub25k_anchor_token",
            None,
            0,
            true,
            0.5,
            20,
            false,
            &view,
            20,
            None,
            &opts_pred,
        )
        .expect("graph_arm pred");
    let ga_pred_ms = t_ga_p.elapsed().as_secs_f64() * 1000.0;
    let pred_neighbors: Vec<&str> = gap1
        .results
        .iter()
        .map(|h| h.id.value.as_str())
        .filter(|id| id.starts_with("n-"))
        .collect();
    assert!(
        !pred_neighbors.is_empty(),
        "graph_arm pred on hub-25000 must return actual n-* neighbor hits"
    );
    for nid in &pred_neighbors {
        let idx: usize =
            nid.strip_prefix("n-").expect("n- prefix").parse().expect("numeric n- suffix");
        assert!(
            idx < 500,
            "non-matching hub-25000 spoke {nid} (weight=None) leaked past graph_edge_predicates!"
        );
    }
    eprintln!(
        "[scale-qual] W30-3 graph_arm on hub-25000: plain={:.2}ms ({} hits), pred={:.2}ms ({} hits)",
        ga_plain_ms,
        ga1.results.len(),
        ga_pred_ms,
        gap1.results.len()
    );

    // -----------------------------------------------------------------------
    // 4. Watermarked post-write status() vs cold full-scan baseline
    // -----------------------------------------------------------------------
    let t_cold_status = Instant::now();
    let _ = engine.read_projection_generation_status().expect("cold full-scan status()");
    let cold_status_ms = t_cold_status.elapsed().as_secs_f64() * 1000.0;
    let full_after_cold = engine.provenance_full_scan_count();
    assert_eq!(full_after_cold, 1);

    engine
        .write(&[edge_write(
            "wm-probe-edge".into(),
            "n-000001".into(),
            "n-000002".into(),
            "rel",
            None,
        )])
        .expect("additive write for watermark probe");
    let t_wm_status = Instant::now();
    let _ = engine.read_projection_generation_status().expect("watermarked post-write status()");
    let wm_status_ms = t_wm_status.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        engine.provenance_full_scan_count(),
        full_after_cold,
        "post-write status() must NOT run full provenance scan"
    );
    assert!(
        engine.provenance_incremental_scan_count() >= 1,
        "post-write status() must hit incremental watermark"
    );
    eprintln!(
        "[scale-qual] W30-4b status(): cold_full_scan={:.2}ms, post_write_watermarked={:.2}ms (full_scans={}, incr_scans={})",
        cold_status_ms,
        wm_status_ms,
        engine.provenance_full_scan_count(),
        engine.provenance_incremental_scan_count()
    );

    // -----------------------------------------------------------------------
    // 5. Streaming check_integrity, projection_rebuild, and DPI chunk step
    // -----------------------------------------------------------------------
    let hwm_before_ci = vm_hwm_bytes();
    let rss_before_ci = vm_rss_bytes();
    let t_ci = Instant::now();
    let ci_report = engine
        .check_integrity(CheckIntegrityOpts { full: true })
        .expect("check_integrity(full=true)");
    let ci_ms = t_ci.elapsed().as_secs_f64() * 1000.0;
    let hwm_after_ci = vm_hwm_bytes();
    let rss_after_ci = vm_rss_bytes();
    let ci_hwm_delta = hwm_after_ci.saturating_sub(hwm_before_ci);
    assert!(matches!(ci_report.semantic, Section::Clean), "100k/1M clean store check_integrity");
    assert!(
        ci_hwm_delta < 64 * 1024 * 1024,
        "streaming check_integrity VmHWM delta must be < 64 MiB, got {:.2} MiB",
        ci_hwm_delta as f64 / (1024.0 * 1024.0)
    );
    eprintln!(
        "[scale-qual] W30-5 check_integrity(full=true): {:.2}ms, VmHWM delta={:.2} MiB (VmRSS {:.2} -> {:.2} MiB)",
        ci_ms,
        ci_hwm_delta as f64 / (1024.0 * 1024.0),
        rss_before_ci as f64 / (1024.0 * 1024.0),
        rss_after_ci as f64 / (1024.0 * 1024.0)
    );

    // DPI chunk pass step: 10,000 exact work units per bounded step!
    let t_dpi = Instant::now();
    let dpi_step = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::ProjectionGeneration],
                10_000,
                100,
            )
            .unwrap(),
        )
        .expect("DPI step");
    let dpi_ms = t_dpi.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        dpi_step.checked_count, 10_000,
        "bounded DPI step on 100k vectors must execute exact 10,000 work units"
    );
    assert!(!dpi_step.complete);
    assert!(dpi_step.next_cursor.is_some());
    eprintln!(
        "[scale-qual] W30-5 DPI ProjectionGeneration 10k-unit step: {:.2}ms, checked_count={}",
        dpi_ms, dpi_step.checked_count
    );

    // Streaming projection_rebuild (batched terminals + gated eligibility) with VmHWM delta < 256 MiB.
    let hwm_before_rb = vm_hwm_bytes();
    let rss_before_rb = vm_rss_bytes();
    let t_rb = Instant::now();
    let rb_report = engine.rebuild_projections().expect("rebuild_projections on 100k/1M");
    let rb_ms = t_rb.elapsed().as_secs_f64() * 1000.0;
    let hwm_after_rb = vm_hwm_bytes();
    let rss_after_rb = vm_rss_bytes();
    let rb_hwm_delta = hwm_after_rb.saturating_sub(hwm_before_rb);
    assert!(
        rb_hwm_delta < 256 * 1024 * 1024,
        "projection_rebuild VmHWM delta must be < 256 MiB, got {:.2} MiB",
        rb_hwm_delta as f64 / (1024.0 * 1024.0)
    );
    eprintln!(
        "[scale-qual] W30-5 projection_rebuild: {:.2}ms (rows_rebuilt={}), VmHWM delta={:.2} MiB (VmRSS {:.2} -> {:.2} MiB)",
        rb_ms,
        rb_report.rows_rebuilt,
        rb_hwm_delta as f64 / (1024.0 * 1024.0),
        rss_before_rb as f64 / (1024.0 * 1024.0),
        rss_after_rb as f64 / (1024.0 * 1024.0)
    );

    // -----------------------------------------------------------------------
    // 6. E2E tamper catch at 100k/1M scale across status(), doctor, check_integrity
    // -----------------------------------------------------------------------
    // Close the embedding engine (so background rebuild re-embedding does not contend on the
    // SQLite write lock) and reopen with `EmbedderChoice::None` to warm the watermark and verify
    // external trigger-bypassing tamper detection at full 100k/1M scale.
    engine.close().expect("close scale db before tamper check");
    let engine = Engine::open_with_choice(&db_path, fathomdb_engine::EmbedderChoice::None)
        .expect("reopen scale db for tamper check")
        .engine;
    let _ = engine.read_projection_generation_status().expect("re-warm status() after rebuild");
    {
        let ext = Connection::open(&db_path).expect("open ext for tamper");
        ext.busy_timeout(std::time::Duration::from_secs(30)).expect("set ext busy_timeout");
        ext.execute_batch(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_edges WHERE logical_id = 'prov-der-edge';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        )
        .expect("inject tamper");
    }
    match engine.read_projection_generation_status() {
        Err(EngineError::ProjectionGeneration(ref e))
            if e.reason == ProjectionGenerationErrorReason::ProjectionGenerationCorrupt => {}
        other => panic!("100k/1M tamper must fail status() closed, got {other:?}"),
    }
    let mut dpi_tamper_findings = Vec::new();
    let mut dpi_cursor = None;
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::DependencyChain],
            10_000,
            100,
        )
        .unwrap();
        req.resume_cursor = dpi_cursor;
        let step = engine
            .check_data_plane_integrity(req)
            .expect("doctor DependencyChain step after tamper");
        dpi_tamper_findings.extend(step.findings);
        if step.complete {
            break;
        }
        dpi_cursor = step.next_cursor;
        assert!(dpi_cursor.is_some());
    }
    assert!(
        dpi_tamper_findings
            .iter()
            .any(|f| f.code == DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing),
        "100k/1M doctor DependencyChain must detect tamper: {dpi_tamper_findings:#?}"
    );
    let ci_tamper = engine
        .check_integrity(CheckIntegrityOpts { full: true })
        .expect("check_integrity(full=true) after tamper");
    let Section::Findings(sem) = &ci_tamper.semantic else {
        panic!("100k/1M check_integrity(full=true) must detect tamper");
    };
    assert!(sem.iter().any(|f| f.code == "E_CORRUPT_PROVENANCE_INTEGRITY"));
    eprintln!("[scale-qual] E2E tamper catch at 100k/1M scale VERIFIED across status(), doctor, check_integrity(full=true)!");

    engine.close().expect("close scale db");
}
