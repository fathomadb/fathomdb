use std::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "test-hooks")]
use std::sync::Arc;
use std::time::Instant;

#[cfg(feature = "test-hooks")]
use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
#[cfg(feature = "test-hooks")]
use fathomdb_engine::TestEmbedderChoice;
use fathomdb_engine::{
    ArtifactRevisionId, CanonicalHash, EmbedderChoice, Engine, EngineConfig, EngineError,
    InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
    PropertyValue, ProvenancedNodeV1, ReadView, SourceDependencyRegistrationV1, SourceId,
    SourceLocator, SourceRevisionId, SourceVersionId, WriteProvenanceV1,
};
use rusqlite::Connection;
use sha2::{Digest as _, Sha256};
use tempfile::tempdir;

#[cfg(feature = "test-hooks")]
struct FixedDimEmbedder {
    dim: usize,
}

#[cfg(feature = "test-hooks")]
impl Embedder for FixedDimEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("fixed-dim-test-embedder", "1", self.dim as u32)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut out = vec![0.0f32; self.dim];
        let hash =
            text.bytes().fold(0u64, |acc, b| acc.wrapping_mul(131).wrapping_add(u64::from(b)));
        for (i, slot) in out.iter_mut().enumerate() {
            let v = ((hash.wrapping_add((i as u64).wrapping_mul(31))) % 997) as f32 / 997.0;
            *slot = v + 0.01;
        }
        let norm: f32 = out.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut out {
                *x /= norm;
            }
        }
        Ok(out)
    }
}

fn open_test_engine(path: &std::path::Path) -> Engine {
    Engine::open_with_choice_and_config(path, EmbedderChoice::None, EngineConfig::default())
        .expect("open test engine")
        .engine
}

#[cfg(feature = "test-hooks")]
fn open_vector_engine(path: &std::path::Path, dim: usize) -> Engine {
    let embedder: Arc<dyn Embedder> = Arc::new(FixedDimEmbedder { dim });
    Engine::open_with_test_choice_and_config_for_test(
        path,
        TestEmbedderChoice::Caller(embedder),
        EngineConfig::default(),
    )
    .expect("open vector engine")
    .engine
}

fn sha256_hex(body: &str) -> String {
    let mut h = Sha256::new();
    h.update(body.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn erase_sources_empty_is_noop_and_single_delegates() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("empty_single.db");
    let engine = open_test_engine(&db);

    engine
        .write(&[PreparedWrite::Node {
            logical_id: Some("n1".into()),
            kind: "doc".into(),
            body: "alpha content".into(),
            source_id: SourceId::new("src-1").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();

    let empty = engine.erase_sources(&[]).unwrap();
    assert_eq!(empty.source_ref, "");
    assert_eq!(empty.nodes_excised, 0);
    assert_eq!(empty.edges_excised, 0);
    assert_eq!(empty.projections_invalidated, 0);
    assert!(!empty.completed_pending_erasure);

    // Duplicate single unique id delegates directly to single-source erasure.
    let single = engine.erase_sources(&["src-1", "src-1"]).unwrap();
    assert_eq!(single.source_ref, "src-1");
    assert_eq!(single.nodes_excised, 1);
    assert_eq!(single.edges_excised, 0);
    assert!(engine.read_get("n1", &ReadView::default()).unwrap().is_none());
}

#[test]
fn erase_sources_rejects_invalid_or_reserved_source_fail_closed() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("fail_closed.db");
    let engine = open_test_engine(&db);

    engine
        .write(&[PreparedWrite::Node {
            logical_id: Some("keep".into()),
            kind: "doc".into(),
            body: "must survive".into(),
            source_id: SourceId::new("valid-src").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();

    for bad in ["", "   ", "_engine:internal", "_legacy:pre-0.8.20"] {
        let err = engine.erase_sources(&["valid-src", bad]).unwrap_err();
        assert!(
            matches!(err, EngineError::WriteValidation { .. }),
            "expected WriteValidation for {bad:?}, got {err:?}"
        );
    }
    assert!(engine.read_get("keep", &ReadView::default()).unwrap().is_some());

    // Distinct source_ids exceeding MAX_TARGET_CURSORS (16_384) fail closed before
    // mutating even when matching 0 rows (bounding RootDebt.denied_sources).
    let oversized: Vec<String> = (0..16_385).map(|i| format!("empty-src-{i}")).collect();
    let oversized_refs: Vec<&str> = oversized.iter().map(String::as_str).collect();
    let cap_err = engine.erase_sources(&oversized_refs).unwrap_err();
    assert!(
        matches!(&cap_err, EngineError::ErasureIncomplete { stage, detail } if stage == "physical_admission" && detail.contains("target_cursors")),
        "expected physical_admission target_cursors cap error, got {cap_err:?}"
    );
}

#[test]
fn erase_sources_erases_multi_source_nodes_edges_fts_and_nul_ids() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("multi_source.db");
    #[cfg(feature = "test-hooks")]
    let engine = open_vector_engine(&db, 16);
    #[cfg(not(feature = "test-hooks"))]
    let engine = open_test_engine(&db);
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "tag".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable, ProjectionRole::Searchable]),
                fts: Some(fathomdb_engine::ProjectionFts { tokenizer: None }),
                vector: None,
                entity_class: PropertyEntityClass::Node,
                source: None,
            }],
            &[],
        )
        .unwrap();

    let nul_src = "tenant\0nul-source";
    let mut props = BTreeMap::new();
    props.insert("tag".to_string(), PropertyValue::String("ephemeral".to_string()));
    engine
        .write(&[
            PreparedWrite::Node {
                logical_id: Some("n-a".into()),
                kind: "doc".into(),
                body: "secret alpha banana".into(),
                source_id: SourceId::new("src-a").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props.clone()),
            },
            PreparedWrite::Node {
                logical_id: Some("n-b".into()),
                kind: "doc".into(),
                body: "secret beta mango".into(),
                source_id: SourceId::new(nul_src).unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props.clone()),
            },
            PreparedWrite::Edge {
                from: "n-a".into(),
                to: "n-b".into(),
                kind: "links".into(),
                logical_id: Some("e-ab".into()),
                body: Some("secret edge note".into()),
                t_valid: None,
                t_invalid: None,
                source_id: SourceId::new("src-b").unwrap(),
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
            PreparedWrite::Node {
                logical_id: Some("n-keep".into()),
                kind: "doc".into(),
                body: "survivor cedar pine".into(),
                source_id: SourceId::new("src-keep").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            },
        ])
        .unwrap();
    #[cfg(feature = "test-hooks")]
    engine.drain(10_000).unwrap();

    // Unordered + duplicate inputs normalize deterministically.
    let report = engine.erase_sources(&["src-b", nul_src, "src-a", "src-a"]).unwrap();
    assert!(
        report.source_ref.starts_with("batch:3:"),
        "unexpected source_ref: {}",
        report.source_ref
    );
    assert_eq!(report.nodes_excised, 2);
    assert_eq!(report.edges_excised, 1);
    assert!(report.projections_invalidated > 0);
    assert!(!report.completed_pending_erasure);

    assert!(engine.read_get("n-a", &ReadView::default()).unwrap().is_none());
    assert!(engine.read_get("n-b", &ReadView::default()).unwrap().is_none());
    assert!(engine.read_get("n-keep", &ReadView::default()).unwrap().is_some());

    // Idempotent repeat returns identical batch ref with zero counts.
    let repeat = engine.erase_sources(&["src-a", "src-b", nul_src]).unwrap();
    assert_eq!(repeat.source_ref, report.source_ref);
    assert_eq!(repeat.nodes_excised, 0);
    assert_eq!(repeat.edges_excised, 0);

    engine.close().unwrap();

    // Verify SQLite integrity & zero leftover rows for erased sources.
    let conn = Connection::open(&db).unwrap();
    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(integrity, "ok");
    let remaining_nodes: i64 =
        conn.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    let remaining_edges: i64 =
        conn.query_row("SELECT COUNT(*) FROM canonical_edges", [], |r| r.get(0)).unwrap();
    assert_eq!(remaining_nodes, 1);
    assert_eq!(remaining_edges, 0);
}

#[test]
fn erase_sources_handles_multiple_sources_with_registered_dependencies() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("deps_batch.db");
    let engine = open_test_engine(&db);

    let body1 = "canonical source one";
    let body2 = "canonical source two";
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("src-doc-1".into()),
                kind: "source".into(),
                body: body1.into(),
                source_id: SourceId::new("dep-src-1").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev-src-1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
                properties: None,
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("src-doc-2".into()),
                kind: "source".into(),
                body: body2.into(),
                source_id: SourceId::new("dep-src-2").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev-src-2").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
                properties: None,
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("der-1".into()),
                kind: "chunk".into(),
                body: "derived from one".into(),
                source_id: SourceId::new("dep-src-1").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-der-1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    SourceRevisionId::new("rev-src-1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(sha256_hex(body1)).unwrap(),
                ),
                properties: None,
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("der-2".into()),
                kind: "chunk".into(),
                body: "derived from two".into(),
                source_id: SourceId::new("dep-src-2").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-der-2").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    SourceRevisionId::new("rev-src-2").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(sha256_hex(body2)).unwrap(),
                ),
                properties: None,
            }),
        ])
        .unwrap();

    engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("dep-1", "rev-src-1", "rev-der-1").unwrap(),
        )
        .unwrap();
    engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("dep-2", "rev-src-2", "rev-der-2").unwrap(),
        )
        .unwrap();

    let report = engine.erase_sources(&["dep-src-1", "dep-src-2"]).unwrap();
    assert_eq!(report.nodes_excised, 4);
    assert!(report.source_ref.starts_with("batch:2:"));
    assert!(engine.read_get("src-doc-1", &ReadView::default()).unwrap().is_none());
    assert!(engine.read_get("der-1", &ReadView::default()).unwrap().is_none());
    assert!(engine.read_get("src-doc-2", &ReadView::default()).unwrap().is_none());
    assert!(engine.read_get("der-2", &ReadView::default()).unwrap().is_none());

    engine.close().unwrap();
    let conn = Connection::open(&db).unwrap();
    let complete_closures: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_dependency_closures \
             WHERE phase = 'complete' AND cause = 'source_erased'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(complete_closures, 2);
}

#[test]
fn erase_sources_retries_after_wal_busy_in_any_order() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("retry_batch.db");
    let engine = open_test_engine(&db);

    engine
        .write(&[
            PreparedWrite::Node {
                logical_id: Some("r1".into()),
                kind: "doc".into(),
                body: "retry alpha".into(),
                source_id: SourceId::new("retry-a").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                logical_id: Some("r2".into()),
                kind: "doc".into(),
                body: "retry beta".into(),
                source_id: SourceId::new("retry-b").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
        ])
        .unwrap();

    // Pin a WAL read snapshot on an external connection so WAL truncation returns BUSY.
    let reader = Connection::open(&db).unwrap();
    reader.execute_batch("BEGIN DEFERRED; SELECT COUNT(*) FROM canonical_nodes;").unwrap();

    let first = engine.erase_sources(&["retry-a", "retry-b"]);
    assert!(
        matches!(&first, Err(EngineError::ErasureIncomplete { stage, .. }) if stage == "wal_checkpoint"),
        "expected wal_checkpoint ErasureIncomplete while reader holds WAL snapshot, got {first:?}"
    );

    // Release external reader and retry in REVERSED order: canonical batch_ref matches!
    // Under `test-hooks`, release the WAL pin inside `erasure_before_primary_lock_hook`
    // (after `erase_sources` holds `physical_service_gate`) so background
    // `PhysicalMaintenance` cannot race ahead and finalize pending debt first.
    #[cfg(feature = "test-hooks")]
    let retry = {
        let reader_slot = std::sync::Arc::new(std::sync::Mutex::new(Some(reader)));
        let hook_slot = std::sync::Arc::clone(&reader_slot);
        engine.arm_erasure_before_primary_lock_hook_for_test(Box::new(move || {
            if let Some(r) = hook_slot.lock().unwrap().take() {
                r.execute_batch("COMMIT;").unwrap();
            }
        }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let report = loop {
            match engine.erase_sources(&["retry-b", "retry-a"]) {
                Ok(report) => break report,
                Err(EngineError::ErasureIncomplete { ref stage, .. })
                    if stage == "physical_admission" && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(err) => panic!("erase_sources retry failed unexpectedly: {err:?}"),
            }
        };
        assert!(report.completed_pending_erasure);
        report
    };
    #[cfg(not(feature = "test-hooks"))]
    let retry = {
        reader.execute_batch("COMMIT;").unwrap();
        drop(reader);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match engine.erase_sources(&["retry-b", "retry-a"]) {
                Ok(report) => break report,
                Err(EngineError::ErasureIncomplete { ref stage, .. })
                    if stage == "physical_admission" && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(err) => panic!("erase_sources retry failed unexpectedly: {err:?}"),
            }
        }
    };
    assert!(retry.source_ref.starts_with("batch:2:"));
    assert!(engine.read_get("r1", &ReadView::default()).unwrap().is_none());
    assert!(engine.read_get("r2", &ReadView::default()).unwrap().is_none());
}

#[test]
fn erase_sources_5011_sources_with_vectors_and_fts_completes_in_seconds() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("batch_5011.db");
    #[cfg(feature = "test-hooks")]
    let engine = open_vector_engine(&db, 32);
    #[cfg(not(feature = "test-hooks"))]
    let engine = open_test_engine(&db);

    #[cfg(feature = "test-hooks")]
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "chunk".into(),
                roles: BTreeSet::from([ProjectionRole::Searchable]),
                fts: Some(fathomdb_engine::ProjectionFts { tokenizer: None }),
                vector: Some(fathomdb_engine::ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["chunk".into()]),
                }),
                entity_class: PropertyEntityClass::Node,
                source: None,
            }],
            &[],
        )
        .unwrap();

    const ERASE_COUNT: usize = 5_011;
    const KEEP_COUNT: usize = 200;

    let mut batch_ids: Vec<String> = Vec::with_capacity(ERASE_COUNT);
    for chunk_start in (0..ERASE_COUNT).step_by(500) {
        let chunk_end = (chunk_start + 500).min(ERASE_COUNT);
        let mut writes = Vec::with_capacity(chunk_end - chunk_start);
        for i in chunk_start..chunk_end {
            let sid = format!("legacy-chunk-{i:05}");
            writes.push(PreparedWrite::Node {
                logical_id: Some(format!("legacy-node-{i:05}")),
                kind: "chunk".into(),
                body: format!(
                    "legacy chunk number {i} discussing quarterly telemetry archive and batch erasure throughput"
                ),
                source_id: SourceId::new(&sid).unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            });
            batch_ids.push(sid);
        }
        engine.write(&writes).unwrap();
    }
    let keep_writes: Vec<PreparedWrite> = (0..KEEP_COUNT)
        .map(|i| PreparedWrite::Node {
            logical_id: Some(format!("keep-node-{i:04}")),
            kind: "chunk".into(),
            body: format!("surviving document {i} retained after batch cohort retirement"),
            source_id: SourceId::new(format!("keep-src-{i:04}")).unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect();
    engine.write(&keep_writes).unwrap();
    #[cfg(feature = "test-hooks")]
    engine.drain(60_000).unwrap();

    let refs: Vec<&str> = batch_ids.iter().map(String::as_str).collect();
    let started = Instant::now();
    let report = engine.erase_sources(&refs).unwrap();
    let elapsed = started.elapsed();
    eprintln!(
        "erase_sources(5011 sources, FTS+PathA vectors): elapsed={:.3}s nodes={} projections={}",
        elapsed.as_secs_f64(),
        report.nodes_excised,
        report.projections_invalidated
    );

    assert_eq!(report.nodes_excised, ERASE_COUNT as u64);
    assert_eq!(report.edges_excised, 0);
    assert!(report.source_ref.starts_with("batch:5011:"));
    assert!(
        elapsed.as_secs_f64() < 30.0,
        "expected 5,011-source batch erasure to finish well within seconds, took {:.3}s",
        elapsed.as_secs_f64()
    );

    engine.close().unwrap();
    let conn = Connection::open(&db).unwrap();
    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(integrity, "ok");
    let surviving_nodes: i64 =
        conn.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    assert_eq!(surviving_nodes, KEEP_COUNT as i64);
    #[cfg(feature = "test-hooks")]
    {
        let surviving_vecs: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_row_loc", [], |r| r.get(0))
            .unwrap();
        assert_eq!(surviving_vecs, KEEP_COUNT as i64);
    }
}

#[test]
fn blast_audit_p2_1_erase_fails_closed_when_derived_artifact_revision_missing_with_live_dependency()
{
    let dir = tempdir().unwrap();
    let db = dir.path().join("p2_1_corrupt_dep.sqlite");
    let engine = open_test_engine(&db);

    let src_body = "source body for p2-1";
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("p21-src".into()),
                kind: "source".into(),
                body: src_body.into(),
                source_id: SourceId::new("src:p21").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("src-rev-p21").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
                properties: None,
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("p21-derived".into()),
                kind: "chunk".into(),
                body: "derived chunk for p2-1".into(),
                source_id: SourceId::new("src:p21").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("art-derived-p21").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    SourceRevisionId::new("src-rev-p21").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(sha256_hex(src_body)).unwrap(),
                ),
                properties: None,
            }),
        ])
        .unwrap();
    engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("p21-dep-1", "src-rev-p21", "art-derived-p21")
                .unwrap(),
        )
        .unwrap();
    engine
        .write(&[PreparedWrite::Node {
            logical_id: Some("unrelated-control".into()),
            kind: "doc".into(),
            body: "kept on rollback".into(),
            source_id: SourceId::new("sibling").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    engine.close().unwrap();

    // Corrupt DB: delete the derived artifact's `_fathomdb_artifact_revisions` row while leaving
    // `_fathomdb_source_links` and `_fathomdb_source_dependencies` intact.
    {
        let conn = Connection::open(&db).unwrap();
        let removed = conn
            .execute(
                "DELETE FROM _fathomdb_artifact_revisions WHERE revision_id = 'art-derived-p21'",
                [],
            )
            .unwrap();
        assert_eq!(removed, 1);
    }

    let engine = open_test_engine(&db);
    let res = engine.erase_sources(&["src:p21"]);
    assert!(
        matches!(res, Err(EngineError::Storage)),
        "erase_sources must fail closed with EngineError::Storage instead of orphaning _fathomdb_source_dependencies, got {res:?}"
    );
    engine.close().unwrap();

    for missing_source_revision in [false, true] {
        let conn = Connection::open(&db).unwrap();
        if missing_source_revision {
            assert_eq!(
                conn.execute(
                    "DELETE FROM _fathomdb_artifact_revisions WHERE revision_id='src-rev-p21'",
                    []
                )
                .unwrap(),
                1
            );
        }
        let snapshot = |c: &Connection| -> (i64, i64, i64, i64) {
            c.query_row("SELECT
                (SELECT count(*) FROM canonical_nodes WHERE logical_id='unrelated-control' AND body='kept on rollback'),
                (SELECT count(*) FROM _fathomdb_source_dependencies),
                (SELECT count(*) FROM _fathomdb_source_links),
                (SELECT count(*) FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure')",
                [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap()
        };
        let before = snapshot(&conn);
        assert_eq!((before.0, before.1, before.3), (1, 1, 0));
        drop(conn);
        let engine = open_test_engine(&db);
        assert!(matches!(engine.erase_sources(&["sibling", "src:p21"]), Err(EngineError::Storage)));
        engine.close().unwrap();
        assert_eq!(snapshot(&Connection::open(&db).unwrap()), before);
    }
}

#[test]
fn oversized_erasure_refuses_as_soon_as_distinct_target_count_exceeds_cap() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("oversized-batch.sqlite");
    open_test_engine(&db).close().unwrap();
    let connection = Connection::open(&db).unwrap();
    connection
        .execute_batch(
            "WITH RECURSIVE owners(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM owners WHERE i<20000)
             INSERT INTO canonical_nodes(write_cursor,scope,kind,row_kind,logical_id,source_id,body,state,superseded_at)
             SELECT i,'','doc','leaf','versioned','oversized','retained','deleted',CASE WHEN i<20000 THEN i+1 END FROM owners",
        )
        .unwrap();
    drop(connection);

    let engine = open_test_engine(&db);
    for err in [
        engine.erase_sources(&["oversized", "absent"]).unwrap_err(),
        engine.erase_source("oversized").unwrap_err(),
        engine.purge("versioned").unwrap_err(),
    ] {
        match err {
            EngineError::ErasureIncomplete { stage, detail } => {
                assert_eq!(stage, "physical_admission");
                assert!(detail.contains("measured=16385 cap=16384"), "{detail}");
            }
            other => panic!("expected target cursor cap, got {other:?}"),
        }
    }
    engine.close().unwrap();
    let connection = Connection::open(db).unwrap();
    let count: i64 = connection
        .query_row("SELECT count(*) FROM canonical_nodes WHERE source_id='oversized'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(count, 20_000);
}

#[cfg(feature = "operator")]
#[test]
fn operator_excise_bounds_targets_before_enumerating_unrelated_scope_metadata() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("global.sqlite");
    open_test_engine(&path).close().unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "WITH RECURSIVE owners(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM owners WHERE i<20000)
         INSERT INTO canonical_nodes(write_cursor,scope,kind,row_kind,logical_id,source_id,body,state)
         SELECT i,CAST(i AS TEXT),'doc','leaf','same','global','retained','active' FROM owners;
         INSERT INTO _fathomdb_source_versions(schema_version,scope,source_id,source_version_id,source_revision_id)
         VALUES(1,X'FF','global','v','r');"
    ).unwrap();
    drop(conn);
    let engine = open_test_engine(&path);
    let error = engine.excise_source("global").unwrap_err();
    assert!(
        matches!(error, EngineError::ErasureIncomplete { ref detail, .. } if detail.contains("measured=16385 cap=16384")),
        "{error:?}"
    );
    engine.close().unwrap();
    let count: i64 = Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM canonical_nodes WHERE source_id='global'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, 20_000);
}
