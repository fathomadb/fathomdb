//! Slice 40 (`PARENT-CHUNK-AND-SCORED-TEXT-1E`, ADR #118) — TDD verification suite covering:
//! - W40-1: `dependency_closure::vector_arm_requires_fallback` P0 fix, fail-closed invariants, EQP
//! - W40-2: Hoisted `VerifiedPersistedSource`, per-batch cache, batched `apply_soft_effects`, 9-query `soft_proof`
//! - W40-3: `ActuationOperationV1::ActivateStagedSource` (`O(1)` atomic cutover, Option B2)
//! - W40-4: `collapse/hydrate.rs` `TextLedger` tuning & Pattern 3 rich-metadata admission
#![cfg(all(feature = "operator", feature = "test-hooks"))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    export_logical_archive_v2, import_logical_archive_v2, set_slice41_sql_trace_enabled_for_test,
    take_slice41_sql_trace_for_test, ActivateStagedSourceV1, ActuationBatchV1,
    ActuationOperationV1, ActuationOutcomeV1, ActuationRefusalReasonV1, ArtifactRevisionId,
    CanonicalHash, CeSearchOptions, CheckIntegrityOpts, ClosureLookupV1, ClosurePhaseV1,
    CollapseOptions, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
    DataPlaneIntegrityRequestV1, EmbedderChoice, Engine, EngineConfig, EngineError,
    EvidenceSearchRequestV1, GraphArmOptions, GraphExpandRequestV1, GraphReadContextV1,
    GraphSeedV1, IdSpace, InitialState, LifecycleActuationV1, LifecycleState,
    LogicalExportV2Options, LogicalImportV2Options, ProjectionFts, ProjectionRole, ProjectionSpec,
    ProjectionVector, PropertyEntityClass, PropertyMap, PropertyValue, ProvenancedEdgeV1,
    ProvenancedNodeV1, ReadContextV1, ReadView, SearchFilter, SearchResult, Section,
    SoftFallbackBranch, SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, TestEmbedderChoice, TraversalDirection, VectorRetentionMode,
    WriteProvenanceV1,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

static TRACE_LOCK: RwLock<()> = RwLock::new(());

fn lock_non_trace() -> std::sync::RwLockReadGuard<'static, ()> {
    TRACE_LOCK.read().unwrap_or_else(|p| p.into_inner())
}

fn lock_trace() -> std::sync::RwLockWriteGuard<'static, ()> {
    TRACE_LOCK.write().unwrap_or_else(|p| p.into_inner())
}

#[allow(dead_code)]
struct SqlTraceGuard;

#[allow(dead_code)]
impl SqlTraceGuard {
    fn start() -> Self {
        take_slice41_sql_trace_for_test();
        set_slice41_sql_trace_enabled_for_test(true);
        Self
    }

    fn take(&self) -> Vec<String> {
        take_slice41_sql_trace_for_test()
    }
}

impl Drop for SqlTraceGuard {
    fn drop(&mut self) {
        set_slice41_sql_trace_enabled_for_test(false);
        take_slice41_sql_trace_for_test();
    }
}

fn db_path(dir: &TempDir, name: &str) -> PathBuf {
    dir.path().join(format!("{name}{SQLITE_SUFFIX}"))
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Deterministic 8-dim semantic embedder mapping orthogonal topic tags (`topic0`..`topic7`)
/// and query aliases (`qalpha`..`qtheta`) to identical unit basis vectors with zero lexical overlap.
#[derive(Clone, Debug)]
struct TopicSemanticEmbedder;

impl Embedder for TopicSemanticEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice40-topic-semantic", "v1", 8)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut v = vec![0.0f32; 8];
        let lower = text.to_ascii_lowercase();
        let pairs = [
            ("topic0", "qalpha", 0usize),
            ("topic1", "qbeta", 1),
            ("topic2", "qgamma", 2),
            ("topic3", "qdelta", 3),
            ("topic4", "qepsilon", 4),
            ("topic5", "qzeta", 5),
            ("topic6", "qeta", 6),
            ("topic7", "qtheta", 7),
        ];
        for (doc_tok, query_tok, idx) in pairs {
            if lower.contains(doc_tok) || lower.contains(query_tok) {
                v[idx] = 1.0;
            }
        }
        if v.iter().all(|&x| x == 0.0) {
            v[7] = 1.0;
        }
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        for x in &mut v {
            *x /= norm;
        }
        Ok(v)
    }
}

fn open_semantic(path: &Path) -> Engine {
    Engine::open_with_embedder_for_test(path, Arc::new(TopicSemanticEmbedder))
        .expect("open_semantic")
        .engine
}

fn search_collapsed(
    engine: &Engine,
    query: &str,
    collapse: &CollapseOptions,
    limit: usize,
) -> SearchResult {
    engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            0,
            false,
            0.5,
            20,
            false,
            &ReadView::default(),
            limit,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            Some(collapse),
        )
        .expect("search_collapsed")
}

fn configure_parent_id_projection(engine: &Engine) {
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent_id".into(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "memory".into(),
                    roles: [ProjectionRole::Searchable].into_iter().collect(),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["parent_doc".into(), "chunk".into()]),
                    }),
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure projections");
}

fn props_parent(parent_id: &str) -> PropertyMap {
    let mut map = BTreeMap::new();
    map.insert("parent_id".into(), PropertyValue::String(parent_id.into()));
    map
}

fn canonical_node(
    logical_id: &str,
    revision_id: &str,
    version_id: &str,
    source_id: &str,
    body: &str,
    state: InitialState,
    valid_until: Option<i64>,
) -> ProvenancedNodeV1 {
    ProvenancedNodeV1 {
        kind: "parent_doc".into(),
        body: body.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: Some(logical_id.into()),
        state,
        reason: None,
        valid_from: None,
        valid_until,
        properties: Some(props_parent(logical_id)),
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(revision_id).unwrap(),
            SourceVersionId::new(version_id).unwrap(),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn derived_chunk(
    logical_id: &str,
    revision_id: &str,
    parent_rev: &str,
    parent_ver: &str,
    source_id: &str,
    parent_id: &str,
    body: &str,
    parent_body: &str,
    state: InitialState,
) -> ProvenancedNodeV1 {
    ProvenancedNodeV1 {
        kind: "chunk".into(),
        body: body.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: Some(logical_id.into()),
        state,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props_parent(parent_id)),
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new(revision_id).unwrap(),
            SourceVersionId::new(parent_ver).unwrap(),
            SourceRevisionId::new(parent_rev).unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(sha256_hex(parent_body)).unwrap(),
        ),
    }
}

fn dep_reg(dep_id: &str, src_rev: &str, derived_rev: &str) -> SourceDependencyRegistrationV1 {
    SourceDependencyRegistrationV1::new(dep_id, src_rev, derived_rev).unwrap()
}

// ---------------------------------------------------------------------------
// W40-1: P0 dependency_closure::vector_arm_requires_fallback regression & EQP
// ---------------------------------------------------------------------------

#[test]
fn w40_1_p0_superseded_parent_keeps_scope_dense_search_active_with_zero_v1_leakage() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_1_p0");
    let engine = open_semantic(&path);
    configure_parent_id_projection(&engine);

    // Seed 5 unrelated documents (topics 0..5) with derived chunks in the same scope.
    let mut seed_ops = Vec::new();
    for i in 0..5 {
        let p_lid = format!("unrelated-parent-{i}");
        let p_rev = format!("unrelated-rev-{i}");
        let p_ver = format!("unrelated-ver-{i}");
        let p_body = format!("canonical unrelated source {i} body content");
        let c_lid = format!("unrelated-chunk-{i}");
        let c_rev = format!("unrelated-chunk-rev-{i}");
        let c_body = format!("passage for topic{i} unique semantic payload");
        seed_ops.push(ActuationOperationV1::PutCanonicalNode(canonical_node(
            &p_lid,
            &p_rev,
            &p_ver,
            "src-unrelated",
            &p_body,
            InitialState::Active,
            None,
        )));
        seed_ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk(
            &c_lid,
            &c_rev,
            &p_rev,
            &p_ver,
            "src-unrelated",
            &p_lid,
            &c_body,
            &p_body,
            InitialState::Active,
        )));
        seed_ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
            &format!("dep-unrel-{i}"),
            &p_rev,
            &c_rev,
        )));
    }

    // Seed a target parent v1 with derived chunk on topic5.
    let target_v1_body = "target parent document version one body";
    seed_ops.push(ActuationOperationV1::PutCanonicalNode(canonical_node(
        "target-parent",
        "target-rev-v1",
        "target-ver-v1",
        "src-target",
        target_v1_body,
        InitialState::Active,
        None,
    )));
    seed_ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk(
        "target-chunk-v1",
        "target-chunk-rev-v1",
        "target-rev-v1",
        "target-ver-v1",
        "src-target",
        "target-parent",
        "retired v1 passage on topic5",
        target_v1_body,
        InitialState::Active,
    )));
    seed_ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
        "dep-target-v1",
        "target-rev-v1",
        "target-chunk-rev-v1",
    )));

    let receipt = engine.actuate(ActuationBatchV1::new("seed-w40-1", seed_ops).unwrap()).unwrap();
    assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
    engine.drain(30_000).unwrap();

    // Baseline check: 5/5 semantic recall before supersession.
    let queries = ["qalpha", "qbeta", "qgamma", "qdelta", "qepsilon"];
    let collapse = CollapseOptions::new("parent_id").unwrap();
    for (i, q) in queries.iter().enumerate() {
        let res = engine.search(q).unwrap();
        assert!(
            res.soft_fallback.is_none(),
            "baseline standard search degraded vector arm for {q}: soft_fallback={:?} degradations={:?}",
            res.soft_fallback,
            res.degradations
        );
        assert!(
            res.results.iter().any(|h| h.body.contains(&format!("topic{i}"))),
            "baseline standard search missed topic{i}; soft_fallback={:?}, degradations={:?}, results={:?}",
            res.soft_fallback,
            res.degradations,
            res.results.iter().map(|h| (&h.kind, &h.body, h.branch)).collect::<Vec<_>>()
        );
    }

    // Now supersede target-parent with v2 (which soft-closes target-chunk-v1, leaving
    // `_fathomdb_source_dependencies` intact until physical purge).
    let target_v2_body = "target parent document version two body";
    let sup_receipt = engine
        .actuate(
            ActuationBatchV1::new(
                "supersede-target",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "target-parent",
                    "target-rev-v2",
                    "target-ver-v2",
                    "src-target",
                    target_v2_body,
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        sup_receipt.outcome,
        ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending
    ));
    engine.drain(30_000).unwrap();

    // P0 verification: ALL 5 unrelated semantic queries (zero lexical overlap!) MUST still
    // achieve 5/5 recall with 0 Vector SoftFallback in BOTH standard hybrid search AND
    // CollapseOptions("parent_id"), with 0 retired-v1 leakage!
    for (i, q) in queries.iter().enumerate() {
        let res = engine.search(q).unwrap();
        assert!(
            res.soft_fallback.is_none(),
            "P0 REGRESSION: standard search disabled vector arm after parent supersede for {q}: soft_fallback={:?} degradations={:?}",
            res.soft_fallback,
            res.degradations
        );
        assert!(
            res.results.iter().any(|h| h.body.contains(&format!("topic{i}"))),
            "P0 REGRESSION: standard search lost semantic recall for topic{i}; hits={:?}",
            res.results.iter().map(|h| &h.body).collect::<Vec<_>>()
        );
        assert!(
            !res.results.iter().any(|h| h.body.contains("retired v1")),
            "retired v1 chunk leaked into standard search"
        );

        let collapsed = search_collapsed(&engine, q, &collapse, 5);
        assert!(
            collapsed.soft_fallback.is_none(),
            "P0 REGRESSION: collapsed search disabled vector arm after parent supersede for {q}: soft_fallback={:?} degradations={:?}",
            collapsed.soft_fallback,
            collapsed.degradations
        );
        assert!(
            collapsed.results.iter().any(|h| h.body.contains(&format!("topic{i}"))),
            "P0 REGRESSION: collapsed search lost semantic recall for topic{i}"
        );
        assert!(
            !collapsed.results.iter().any(|h| h.body.contains("retired v1")),
            "retired v1 chunk leaked into collapsed search"
        );
    }

    // Explicitly query retired topic5 ("qzeta") -> must NEVER leak retired v1 chunk.
    let v1_check = engine.search("qzeta").unwrap();
    assert!(
        v1_check.soft_fallback.is_none(),
        "vector arm should stay active for qzeta: {:?}",
        v1_check.soft_fallback
    );
    assert!(
        !v1_check.results.iter().any(|h| h.body.contains("retired v1")),
        "retired v1 chunk leaked when directly queried on topic5"
    );

    engine.close().unwrap();
}

#[test]
fn w40_1_fail_closed_invariants_and_eqp_index_seeks() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_1_fail_closed");
    let engine = open_semantic(&path);
    configure_parent_id_projection(&engine);

    // 1. Expired valid_until on an active parent with an ACTIVE derived chunk MUST still
    // trigger fail-closed vector fallback.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
        as i64;
    let exp_body = "expiring parent body";
    let ops = vec![
        ActuationOperationV1::PutCanonicalNode(canonical_node(
            "exp-parent",
            "exp-rev-1",
            "exp-ver-1",
            "src-exp",
            exp_body,
            InitialState::Active,
            Some(now + 60),
        )),
        ActuationOperationV1::PutDerivedNode(derived_chunk(
            "exp-chunk-1",
            "exp-chunk-rev-1",
            "exp-rev-1",
            "exp-ver-1",
            "src-exp",
            "exp-parent",
            "expiring chunk topic0",
            exp_body,
            InitialState::Active,
        )),
        ActuationOperationV1::RegisterSourceDependency(dep_reg(
            "dep-exp-1",
            "exp-rev-1",
            "exp-chunk-rev-1",
        )),
    ];
    let receipt = engine.actuate(ActuationBatchV1::new("seed-exp", ops).unwrap()).unwrap();
    assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
    engine.drain(30_000).unwrap();

    // Simulate expiry by updating valid_until in SQLite to past while chunk remains active.
    engine.close().unwrap();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE canonical_nodes SET valid_until = ?1 WHERE logical_id = 'exp-parent'",
            [now - 10],
        )
        .unwrap();
    }
    let engine = open_semantic(&path);
    let res = engine.search("qalpha").unwrap();
    assert!(
        res.soft_fallback.as_ref().is_some_and(|sf| sf.branch == SoftFallbackBranch::Vector),
        "expired parent with still-active derived chunk MUST fail closed to vector fallback; soft_fallback={:?} degradations={:?}",
        res.soft_fallback,
        res.degradations
    );
    assert!(
        !res.results.iter().any(|h| h.body.contains("expiring chunk")),
        "derived chunk of expired parent must not appear in results"
    );

    // 2. Restore validity, soft-delete parent, then verify:
    //    - default read: vector arm active (no fallback)
    //    - include_inactive read: still fail-closed!
    engine.close().unwrap();
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE canonical_nodes SET valid_until = NULL WHERE logical_id = 'exp-parent'",
            [],
        )
        .unwrap();
    }
    let engine = open_semantic(&path);
    engine.transition("exp-parent", LifecycleState::Deleted, Some("retire".to_string())).unwrap();
    engine.drain(30_000).unwrap();

    let default_res = engine.search("qalpha").unwrap();
    assert!(
        default_res.soft_fallback.is_none(),
        "deleted parent with soft-closed derived chunk must NOT trigger vector fallback on default read; soft_fallback={:?}",
        default_res.soft_fallback
    );

    let hist_view = ReadView { include_inactive: true, ..ReadView::default() };
    let hist_res = engine.search_view("qalpha", &hist_view).unwrap();
    assert!(
        hist_res.soft_fallback.as_ref().is_some_and(|sf| sf.branch == SoftFallbackBranch::Vector),
        "include_inactive read MUST stay unfiltered / fail-closed when derived owner has deleted parent; soft_fallback={:?}",
        hist_res.soft_fallback
    );

    // 2b. Incomplete closure barrier on an ACTIVE derived node MUST trigger fail-closed vector fallback.
    let live_body = "live barrier parent body";
    let live_ops = vec![
        ActuationOperationV1::PutCanonicalNode(canonical_node(
            "barrier-parent",
            "barrier-rev-1",
            "barrier-ver-1",
            "src-barrier",
            live_body,
            InitialState::Active,
            None,
        )),
        ActuationOperationV1::PutDerivedNode(derived_chunk(
            "barrier-chunk-1",
            "barrier-chunk-rev-1",
            "barrier-rev-1",
            "barrier-ver-1",
            "src-barrier",
            "barrier-parent",
            "barrier chunk topic1",
            live_body,
            InitialState::Active,
        )),
        ActuationOperationV1::RegisterSourceDependency(dep_reg(
            "dep-barrier-1",
            "barrier-rev-1",
            "barrier-chunk-rev-1",
        )),
    ];
    let live_receipt =
        engine.actuate(ActuationBatchV1::new("seed-barrier", live_ops).unwrap()).unwrap();
    assert_eq!(live_receipt.outcome, ActuationOutcomeV1::Committed);
    engine.drain(30_000).unwrap();
    // Before incomplete closure barrier: default search has vector arm active.
    let before_barrier = engine.search("qbeta").unwrap();
    assert!(before_barrier.soft_fallback.is_none());
    // Re-open with a synthetic `phase = 'proving'` closure barrier row targeting `barrier-rev-1`.
    engine.close().unwrap();
    {
        let conn = Connection::open(&path).unwrap();
        let next_seq: i64 = conn
            .query_row(
                "SELECT CAST(value AS INTEGER) + 1 FROM _fathomdb_open_state WHERE key='_fathomdb_closure_sequence'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let fake_id = format!("_fdb:c:{}", "a".repeat(64));
        let fake_fp = "b".repeat(64);
        conn.execute(
            "INSERT INTO _fathomdb_dependency_closures(\
               schema_version,closure_operation_id,root_kind,root_value,cause,\
               effective_at_epoch_s,admitted_write_boundary,admitted_dependency_generation,\
               closure_sequence,retry_fingerprint,phase,affected_count,blocker_code,\
               structural_proof_write_boundary,proof_json,scope\
             ) VALUES(1,?1,'source_revision','barrier-rev-1','superseded',?2,1,1,?3,?4,'proving',1,NULL,NULL,NULL,'')",
            rusqlite::params![fake_id, now, next_seq, fake_fp],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_open_state SET value=?1 WHERE key='_fathomdb_closure_sequence'",
            [next_seq.to_string()],
        )
        .unwrap();
    }
    let engine = open_semantic(&path);
    let during_barrier = engine.search("qbeta").unwrap();
    assert!(
        during_barrier
            .soft_fallback
            .as_ref()
            .is_some_and(|sf| sf.branch == SoftFallbackBranch::Vector),
        "incomplete closure barrier with still-active derived node MUST fail closed to vector fallback; soft_fallback={:?}",
        during_barrier.soft_fallback
    );
    engine.close().unwrap();

    // 3. Pre- and post-ANALYZE EQP check on the exact active-owner predicate query.
    let conn = Connection::open(&path).unwrap();
    let active_owner_eqp_sql = "\
        EXPLAIN QUERY PLAN \
        SELECT EXISTS(\
          SELECT 1 FROM (\
            SELECT DISTINCT owner.scope AS src_scope, derived_link.source_revision_id AS src_rev \
            FROM _fathomdb_artifact_revisions owner \
            JOIN _fathomdb_source_dependencies dependency \
              ON dependency.scope=owner.scope AND dependency.derived_revision_id=owner.revision_id \
            JOIN _fathomdb_source_links derived_link \
              ON derived_link.scope=owner.scope AND derived_link.artifact_revision_id=owner.revision_id \
            WHERE (owner.scope = '') \
              AND (\
                (owner.artifact_class='node' AND EXISTS(\
                  SELECT 1 FROM canonical_nodes own \
                  WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor \
                    AND own.superseded_at IS NULL AND own.state='active'\
                )) \
                OR \
                (owner.artifact_class='edge' AND EXISTS(\
                  SELECT 1 FROM canonical_edges own \
                  WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor \
                    AND own.superseded_at IS NULL\
                ))\
              )\
          ) src \
          WHERE NOT EXISTS(\
            SELECT 1 FROM _fathomdb_artifact_revisions source_revision \
            JOIN canonical_nodes source_node \
              ON source_node.scope=source_revision.scope \
             AND source_node.write_cursor=source_revision.write_cursor \
            WHERE source_revision.scope=src.src_scope \
              AND source_revision.revision_id=src.src_rev \
              AND source_revision.artifact_class='node' \
              AND source_revision.artifact_role='canonical_source' \
              AND source_revision.completeness='complete' \
              AND source_node.superseded_at IS NULL AND source_node.state='active'\
          )\
        )";
    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            conn.execute_batch("ANALYZE").unwrap();
        }
        let mut stmt = conn.prepare(active_owner_eqp_sql).unwrap();
        let details: Vec<String> =
            stmt.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect();
        let joined = details.join("\n");
        assert!(
            !joined.contains("SCAN own"),
            "{phase} EQP performed full table scan on own:\n{joined}"
        );
        let own_index_seeks = details
            .iter()
            .filter(|l| l.contains("SEARCH own USING") && !l.contains("AUTOMATIC"))
            .count();
        assert_eq!(
            own_index_seeks, 2,
            "{phase} EQP must use real indexes for both canonical_nodes own and canonical_edges own:\n{joined}"
        );
    }
}

// ---------------------------------------------------------------------------
// W40-2: Hoisted VerifiedPersistedSource, per-batch cache, batched soft_effects
//        & 9-query soft_proof
// ---------------------------------------------------------------------------

#[test]
fn w40_2_soft_proof_query_count_bound_and_batched_soft_closure_parity() {
    let _guard = lock_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_2_soft_proof");
    let engine = open_semantic(&path);
    configure_parent_id_projection(&engine);

    let parent_body = "A".repeat(100 * 1024);
    let r0 = engine
        .actuate(
            ActuationBatchV1::new(
                "w40-2-parent",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "big-parent",
                    "big-parent-v1",
                    "big-ver-v1",
                    "src-big",
                    &parent_body,
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(r0.outcome, ActuationOutcomeV1::Committed);

    // Stage 200 derived chunks + 200 dependencies across 4 batches (100 ops each).
    for batch_idx in 0..4usize {
        let mut ops = Vec::with_capacity(100);
        for j in 0..50usize {
            let idx = batch_idx * 50 + j;
            let c_lid = format!("big-chunk-{idx}");
            let c_rev = format!("big-chunk-rev-{idx}");
            ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk(
                &c_lid,
                &c_rev,
                "big-parent-v1",
                "big-ver-v1",
                "src-big",
                "big-parent",
                &format!("chunk {idx} body topic0"),
                &parent_body,
                InitialState::Active,
            )));
            ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
                &format!("big-dep-{idx}"),
                "big-parent-v1",
                &c_rev,
            )));
        }
        let rec = engine
            .actuate(ActuationBatchV1::new(format!("w40-2-chunks-{batch_idx}"), ops).unwrap())
            .unwrap();
        assert_eq!(rec.outcome, ActuationOutcomeV1::Committed);
    }
    engine.drain(30_000).unwrap();

    // Supersede parent_v1 and trace SQL statements executed during soft closure & soft_proof.
    let trace = SqlTraceGuard::start();
    let sup = engine
        .actuate(
            ActuationBatchV1::new(
                "w40-2-supersede",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "big-parent",
                    "big-parent-v2",
                    "big-ver-v2",
                    "src-big",
                    "replacement parent body",
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    let sqls = trace.take();
    assert_eq!(sup.outcome, ActuationOutcomeV1::CommittedClosurePending);
    assert_eq!(sup.closure_operation_ids.len(), 1);

    // Count SELECT COUNT(*) queries emitted by soft_proof (excluding write_commit's
    // provenance_row_cap checks on _fathomdb_artifact_revisions / _fathomdb_source_links
    // that run once in simulate and once in execute for the replacement PutCanonicalNode).
    let soft_proof_count_queries = sqls
        .iter()
        .filter(|s| {
            s.contains("SELECT COUNT(*)")
                && (s.contains("FROM _fathomdb_source_dependencies") || s.contains("json_each"))
        })
        .count();
    assert!(
        soft_proof_count_queries <= 15,
        "soft_proof should execute <= 15 batched SELECT COUNT(*) queries (3 canonical/dep + ROW_OWNED_PROJECTIONS), got {soft_proof_count_queries}"
    );
    // And verify total SELECT COUNT(*) across the entire 200-chunk supersede + finalize_soft_closure
    // stays O(1) (16 = 4 provenance_row_cap + 12 soft_proof; down from 1,807 on baseline!).
    let total_count_star_queries = sqls.iter().filter(|s| s.contains("SELECT COUNT(*)")).count();
    assert!(
        total_count_star_queries <= 20,
        "total SELECT COUNT(*) during 200-chunk supersede should be O(1) <= 20, got {total_count_star_queries}"
    );

    // Verify ClosureProofV1 is complete and exact.
    let status = engine
        .read_dependency_closure(ClosureLookupV1::new(&sup.closure_operation_ids[0]).unwrap())
        .unwrap()
        .expect("closure status present");
    assert_eq!(status.phase, ClosurePhaseV1::Complete);
    assert_eq!(status.affected_count, 200);
    let proof = status.proof.expect("proof present");
    assert_eq!(proof.current_active_dependent_nodes, 0);
    assert_eq!(proof.current_derived_edges, 0);
    assert_eq!(proof.view_eligible_dependents, 0);
    assert_eq!(proof.ownerless_projection_rows, 0);
    assert_eq!(proof.post_admission_registrations, 0);
    engine.close().unwrap();

    // Fault-detection parity: corrupt hash, missing self-link, missing version, tampered derived link.
    for fault in
        ["corrupt_parent_hash", "missing_self_link", "missing_version", "tampered_derived_link"]
    {
        let fdir = TempDir::new().unwrap();
        let fpath = db_path(&fdir, fault);
        let eng = Engine::open_with_choice(&fpath, EmbedderChoice::None).unwrap().engine;
        let body = "fault parent body";
        let ops = vec![
            ActuationOperationV1::PutCanonicalNode(canonical_node(
                "fp",
                "fp-v1",
                "fv-1",
                "src-f",
                body,
                InitialState::Active,
                None,
            )),
            ActuationOperationV1::PutDerivedNode(derived_chunk(
                "fc-0",
                "fc-rev-0",
                "fp-v1",
                "fv-1",
                "src-f",
                "fp",
                "fc body 0",
                body,
                InitialState::Active,
            )),
            ActuationOperationV1::RegisterSourceDependency(dep_reg("fd-0", "fp-v1", "fc-rev-0")),
            ActuationOperationV1::PutDerivedNode(derived_chunk(
                "fc-1",
                "fc-rev-1",
                "fp-v1",
                "fv-1",
                "src-f",
                "fp",
                "fc body 1",
                body,
                InitialState::Active,
            )),
            ActuationOperationV1::RegisterSourceDependency(dep_reg("fd-1", "fp-v1", "fc-rev-1")),
        ];
        eng.actuate(ActuationBatchV1::new("seed-fault", ops).unwrap()).unwrap();
        eng.close().unwrap();
        {
            let conn = Connection::open(&fpath).unwrap();
            match fault {
                "corrupt_parent_hash" => {
                    conn.execute(
                        "UPDATE _fathomdb_source_links SET hash_digest = ?1 WHERE artifact_revision_id = 'fp-v1'",
                        ["0".repeat(64)],
                    )
                    .unwrap();
                }
                "missing_self_link" => {
                    conn.execute(
                        "DELETE FROM _fathomdb_source_links WHERE artifact_revision_id = 'fp-v1'",
                        [],
                    )
                    .unwrap();
                }
                "missing_version" => {
                    conn.execute(
                        "DELETE FROM _fathomdb_source_versions WHERE source_revision_id = 'fp-v1'",
                        [],
                    )
                    .unwrap();
                }
                "tampered_derived_link" => {
                    conn.execute(
                        "UPDATE _fathomdb_source_links SET hash_digest = ?1 WHERE artifact_revision_id = 'fc-rev-1'",
                        ["f".repeat(64)],
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
        }
        let eng = Engine::open_with_choice(&fpath, EmbedderChoice::None).unwrap().engine;
        let err = eng.transition("fp", LifecycleState::Deleted, Some("retire".into())).unwrap_err();
        assert!(
            matches!(err, EngineError::Storage),
            "fault={fault} must fail closed with EngineError::Storage, got {err:?}"
        );
        eng.close().unwrap();
    }
}

#[test]
fn w40_2_batch_cache_invalidation_and_custom_trigger_bypass() {
    let _guard = lock_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_2_batch_cache");
    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;

    let body = "B".repeat(32 * 1024);
    // 1. Same-batch mutation invalidation: write parent, write chunk1 + dep, delete parent,
    //    then try to write chunk2 referencing the now-deleted parent -> MUST refuse cleanly.
    let ops = vec![
        ActuationOperationV1::PutCanonicalNode(canonical_node(
            "p-mut",
            "p-mut-v1",
            "p-mut-ver-1",
            "src-mut",
            &body,
            InitialState::Active,
            None,
        )),
        ActuationOperationV1::PutDerivedNode(derived_chunk(
            "c-mut-1",
            "c-mut-rev-1",
            "p-mut-v1",
            "p-mut-ver-1",
            "src-mut",
            "p-mut",
            "chunk 1",
            &body,
            InitialState::Active,
        )),
        ActuationOperationV1::RegisterSourceDependency(dep_reg(
            "d-mut-1",
            "p-mut-v1",
            "c-mut-rev-1",
        )),
        ActuationOperationV1::TransitionLifecycle(
            LifecycleActuationV1::new(
                "p-mut",
                ArtifactRevisionId::new("p-mut-v1").unwrap(),
                LifecycleState::Deleted,
                Some("retire mid-batch".into()),
            )
            .unwrap(),
        ),
        ActuationOperationV1::PutDerivedNode(derived_chunk(
            "c-mut-2",
            "c-mut-rev-2",
            "p-mut-v1",
            "p-mut-ver-1",
            "src-mut",
            "p-mut",
            "chunk 2",
            &body,
            InitialState::Active,
        )),
    ];
    let receipt = engine.actuate(ActuationBatchV1::new("mut-invalidate", ops).unwrap()).unwrap();
    assert_eq!(receipt.outcome, ActuationOutcomeV1::Refused);
    assert_eq!(receipt.refused_operation_index, Some(4));
    assert_eq!(receipt.reason_codes, vec![ActuationRefusalReasonV1::WriteRefused]);

    // 2. Verify batch cache deduplicates parent canonical_nodes body loads across 40 chunks.
    let p_ok = engine
        .actuate(
            ActuationBatchV1::new(
                "cache-parent",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "p-cache",
                    "p-cache-v1",
                    "p-cache-ver-1",
                    "src-cache",
                    &body,
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(p_ok.outcome, ActuationOutcomeV1::Committed);

    let mut batch_ops = Vec::with_capacity(80);
    for i in 0..40usize {
        batch_ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk(
            &format!("c-cache-{i}"),
            &format!("c-cache-rev-{i}"),
            "p-cache-v1",
            "p-cache-ver-1",
            "src-cache",
            "p-cache",
            &format!("cached chunk {i}"),
            &body,
            InitialState::Active,
        )));
        batch_ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
            &format!("d-cache-{i}"),
            "p-cache-v1",
            &format!("c-cache-rev-{i}"),
        )));
    }
    let trace = SqlTraceGuard::start();
    let rec = engine.actuate(ActuationBatchV1::new("cache-batch", batch_ops).unwrap()).unwrap();
    let sqls = trace.take();
    assert_eq!(rec.outcome, ActuationOutcomeV1::Committed);
    let source_version_lookups = sqls
        .iter()
        .filter(|s| {
            s.contains("FROM _fathomdb_source_versions") && s.contains("source_revision_id")
        })
        .count();
    // Without per-batch cache: 40 (simulate) + 40 (execute) = 80 lookups just in RegisterSourceDependency!
    // With per-batch cache: <= 6 lookups total across simulate + execute.
    assert!(
        source_version_lookups <= 6,
        "expected per-batch VerifiedPersistedSource cache to bound _fathomdb_source_versions lookups to <= 6, got {source_version_lookups}"
    );
    engine.close().unwrap();

    // 3. Custom trigger sets `!coalesce_visibility` -> batch cache MUST be disabled (None).
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER custom_audit_trigger AFTER INSERT ON canonical_nodes \
             BEGIN SELECT 1; END;",
        )
        .unwrap();
    }
    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    let mut trig_ops = Vec::new();
    for i in 0..10usize {
        trig_ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk(
            &format!("c-trig-{i}"),
            &format!("c-trig-rev-{i}"),
            "p-cache-v1",
            "p-cache-ver-1",
            "src-cache",
            "p-cache",
            &format!("trig chunk {i}"),
            &body,
            InitialState::Active,
        )));
        trig_ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
            &format!("d-trig-{i}"),
            "p-cache-v1",
            &format!("c-trig-rev-{i}"),
        )));
    }
    let trace2 = SqlTraceGuard::start();
    let trig_rec = engine.actuate(ActuationBatchV1::new("trig-batch", trig_ops).unwrap()).unwrap();
    let trig_sqls = trace2.take();
    assert_eq!(trig_rec.outcome, ActuationOutcomeV1::Committed);
    let trig_sv_lookups = trig_sqls
        .iter()
        .filter(|s| {
            s.contains("FROM _fathomdb_source_versions") && s.contains("source_revision_id")
        })
        .count();
    assert!(
        trig_sv_lookups >= 20,
        "custom trigger (!coalesce_visibility) MUST disable batch cache; expected >= 20 uncached lookups, got {trig_sv_lookups}"
    );
    engine.close().unwrap();
}

// ---------------------------------------------------------------------------
// W40-3: ActuationOperationV1::ActivateStagedSource (Option B2)
// ---------------------------------------------------------------------------

fn dpi_all_request() -> DataPlaneIntegrityRequestV1 {
    let mut req = DataPlaneIntegrityRequestV1::new(
        vec![
            DataPlaneIntegrityCheckV1::DependencyChain,
            DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
            DataPlaneIntegrityCheckV1::ProjectionGeneration,
            DataPlaneIntegrityCheckV1::MutationReadiness,
            DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
        ],
        10_000,
        100,
    )
    .unwrap();
    req.unbounded = true;
    req
}

#[allow(clippy::too_many_arguments)]
fn stage_parent_and_chunks(
    engine: &Engine,
    op_prefix: &str,
    parent_lid: &str,
    parent_rev: &str,
    parent_ver: &str,
    source_id: &str,
    parent_body: &str,
    chunk_count: usize,
    topic_tag: &str,
    state: InitialState,
) {
    let r_parent = engine
        .actuate(
            ActuationBatchV1::new(
                format!("{op_prefix}-parent"),
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    parent_lid,
                    parent_rev,
                    parent_ver,
                    source_id,
                    parent_body,
                    state,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(r_parent.outcome, ActuationOutcomeV1::Committed);

    // Stage in 60-chunk (120-op <= 128) batches.
    let mut start = 0usize;
    let mut batch_idx = 0usize;
    while start < chunk_count {
        let end = (start + 60).min(chunk_count);
        let mut ops = Vec::with_capacity((end - start) * 2);
        for i in start..end {
            let c_lid = format!("{parent_rev}-chunk-{i}");
            let c_rev = format!("{parent_rev}-chunk-rev-{i}");
            ops.push(ActuationOperationV1::PutDerivedNode(derived_chunk(
                &c_lid,
                &c_rev,
                parent_rev,
                parent_ver,
                source_id,
                parent_lid,
                &format!("staged chunk {i} of {parent_rev} {topic_tag}"),
                parent_body,
                state,
            )));
            ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
                &format!("{parent_rev}-dep-{i}"),
                parent_rev,
                &c_rev,
            )));
        }
        let rec = engine
            .actuate(ActuationBatchV1::new(format!("{op_prefix}-b{batch_idx}"), ops).unwrap())
            .unwrap();
        assert_eq!(rec.outcome, ActuationOutcomeV1::Committed, "batch {batch_idx} failed: {rec:?}");
        start = end;
        batch_idx += 1;
    }
}

#[test]
fn w40_3_strict_pending_only_staging_guard() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_3_pending_guard");
    let engine = open_semantic(&path);
    configure_parent_id_projection(&engine);

    let p_body = "pending staged parent document body";
    // 1. Same-batch PutCanonicalNode(Pending) + PutDerivedNode(Pending) + RegisterSourceDependency SUCCEEDS.
    let same_batch = engine
        .actuate(
            ActuationBatchV1::new(
                "same-batch-pending",
                vec![
                    ActuationOperationV1::PutCanonicalNode(canonical_node(
                        "staged-p",
                        "staged-p-rev",
                        "staged-p-ver",
                        "src-stage",
                        p_body,
                        InitialState::Pending,
                        None,
                    )),
                    ActuationOperationV1::PutDerivedNode(derived_chunk(
                        "staged-c-0",
                        "staged-c-rev-0",
                        "staged-p-rev",
                        "staged-p-ver",
                        "src-stage",
                        "staged-p",
                        "chunk 0 topic0",
                        p_body,
                        InitialState::Pending,
                    )),
                    ActuationOperationV1::RegisterSourceDependency(dep_reg(
                        "staged-dep-0",
                        "staged-p-rev",
                        "staged-c-rev-0",
                    )),
                ],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(same_batch.outcome, ActuationOutcomeV1::Committed);

    // 2. Subsequent multi-batch PutDerivedNode(Pending) + RegisterSourceDependency SUCCEEDS.
    let next_batch = engine
        .actuate(
            ActuationBatchV1::new(
                "next-batch-pending",
                vec![
                    ActuationOperationV1::PutDerivedNode(derived_chunk(
                        "staged-c-1",
                        "staged-c-rev-1",
                        "staged-p-rev",
                        "staged-p-ver",
                        "src-stage",
                        "staged-p",
                        "chunk 1 topic0",
                        p_body,
                        InitialState::Pending,
                    )),
                    ActuationOperationV1::RegisterSourceDependency(dep_reg(
                        "staged-dep-1",
                        "staged-p-rev",
                        "staged-c-rev-1",
                    )),
                ],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(next_batch.outcome, ActuationOutcomeV1::Committed);

    // 3. PutDerivedNode(Active) targeting a Pending parent MUST REFUSE!
    let active_derived = engine
        .actuate(
            ActuationBatchV1::new(
                "active-derived-under-pending",
                vec![ActuationOperationV1::PutDerivedNode(derived_chunk(
                    "bad-active-c",
                    "bad-active-c-rev",
                    "staged-p-rev",
                    "staged-p-ver",
                    "src-stage",
                    "staged-p",
                    "should fail",
                    p_body,
                    InitialState::Active,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(active_derived.outcome, ActuationOutcomeV1::Refused);
    assert_eq!(active_derived.reason_codes, vec![ActuationRefusalReasonV1::WriteRefused]);
    assert_eq!(
        active_derived.refused_field_path.as_deref(),
        Some("/operations/0/record/provenance/sourceRevisionId")
    );

    // 4. PutDerivedEdge targeting a Pending parent MUST REFUSE!
    // Create two active endpoint nodes so edge endpoint validation is not the cause.
    engine
        .actuate(
            ActuationBatchV1::new(
                "edge-endpoints",
                vec![
                    ActuationOperationV1::PutCanonicalNode(canonical_node(
                        "ep-a",
                        "ep-a-rev",
                        "ep-a-ver",
                        "src-ep",
                        "endpoint a",
                        InitialState::Active,
                        None,
                    )),
                    ActuationOperationV1::PutCanonicalNode(canonical_node(
                        "ep-b",
                        "ep-b-rev",
                        "ep-b-ver",
                        "src-ep",
                        "endpoint b",
                        InitialState::Active,
                        None,
                    )),
                ],
            )
            .unwrap(),
        )
        .unwrap();
    let derived_edge = ProvenancedEdgeV1 {
        kind: "mentions".into(),
        from: "ep-a".into(),
        to: "ep-b".into(),
        source_id: SourceId::new("src-stage").unwrap(),
        logical_id: Some("bad-edge".into()),
        body: Some("edge body".into()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new("bad-edge-rev").unwrap(),
            SourceVersionId::new("staged-p-ver").unwrap(),
            SourceRevisionId::new("staged-p-rev").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(sha256_hex(p_body)).unwrap(),
        ),
    };
    let edge_res = engine
        .actuate(
            ActuationBatchV1::new(
                "derived-edge-under-pending",
                vec![ActuationOperationV1::PutDerivedEdge(derived_edge)],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(edge_res.outcome, ActuationOutcomeV1::Refused);
    assert_eq!(edge_res.reason_codes, vec![ActuationRefusalReasonV1::WriteRefused]);
    assert_eq!(
        edge_res.refused_field_path.as_deref(),
        Some("/operations/0/record/provenance/sourceRevisionId")
    );

    engine.close().unwrap();
}

#[test]
fn w40_3_staging_invisibility_dpi_and_logical_export_v2_roundtrip() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_3_staging_dpi_export");
    let engine = open_semantic(&path);
    configure_parent_id_projection(&engine);

    // Seed live v1 parent + 10 active chunks on topic0.
    stage_parent_and_chunks(
        &engine,
        "seed-v1",
        "doc-v1",
        "doc-rev-v1",
        "doc-ver-v1",
        "src-doc",
        "live v1 parent body",
        10,
        "topic0",
        InitialState::Active,
    );
    engine.drain(30_000).unwrap();

    // Pause projection worker scan so we can inspect pre-drain DPI while staged!
    let scan_pause = engine.pause_projection_scan_for_test();
    stage_parent_and_chunks(
        &engine,
        "stage-v2",
        "doc-v2",
        "doc-rev-v2",
        "doc-ver-v2",
        "src-doc",
        "staged v2 parent body",
        200,
        "topic1",
        InitialState::Pending,
    );

    // Before drain(): 0 v2 hits, v1 100% live with soft_fallback == None.
    let collapse = CollapseOptions::new("parent_id").unwrap();
    let q_v1 = engine.search("qalpha").unwrap();
    assert!(q_v1.soft_fallback.is_none());
    assert!(q_v1.results.iter().any(|h| h.body.contains("doc-rev-v1")));
    let q_v2_pre = engine.search("qbeta").unwrap();
    assert!(q_v2_pre.soft_fallback.is_none());
    assert!(
        !q_v2_pre.results.iter().any(|h| h.body.contains("doc-rev-v2")),
        "staged Pending chunks must never leak before activation"
    );
    let q_v2_col_pre = search_collapsed(&engine, "qbeta", &collapse, 10);
    assert!(!q_v2_col_pre.results.iter().any(|h| h.body.contains("doc-rev-v2")));

    // Before drain(): DPI has 0 SearchProjectionOutsideMembership & 0 DenseProjectionOutsideMembership!
    let pre_dpi = engine.check_data_plane_integrity(dpi_all_request()).unwrap();
    let outside_findings: Vec<_> = pre_dpi
        .findings
        .iter()
        .filter(|f| {
            matches!(
                f.code,
                DataPlaneIntegrityFindingCodeV1::SearchProjectionOutsideMembership
                    | DataPlaneIntegrityFindingCodeV1::DenseProjectionOutsideMembership
            )
        })
        .collect();
    assert!(
        outside_findings.is_empty(),
        "pre-drain staged DPI must report 0 OutsideMembership findings, got {outside_findings:?}"
    );
    drop(scan_pause);

    // After drain() (still staged!): DPI returns ZERO findings total!
    engine.drain(30_000).unwrap();
    let post_dpi = engine.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(
        post_dpi.findings.is_empty(),
        "post-drain mid-staging DPI must return 0 findings, got {:?}",
        post_dpi.findings
    );
    // Still 0 v2 hits while staged, v1 still 100% live with 0 fallback.
    let q_v2_drained = engine.search("qbeta").unwrap();
    assert!(q_v2_drained.soft_fallback.is_none());
    assert!(!q_v2_drained.results.iter().any(|h| h.body.contains("doc-rev-v2")));
    engine.close().unwrap();

    // logical-export/v2 round-trip of mid-staging DB preserves staged FTS + vectors!
    let export_dir = dir.path().join("export-mid-stage");
    let restored_path = db_path(&dir, "w40_3_restored");
    let exp_rep = export_logical_archive_v2(
        &path,
        &export_dir,
        LogicalExportV2Options { include_vectors: true, include_audit: true },
    )
    .unwrap();
    assert!(exp_rep.file_count > 0);
    let _imp_rep = import_logical_archive_v2(
        &export_dir,
        &restored_path,
        LogicalImportV2Options {
            reuse_vectors: true,
            expected_embedder: Some(TopicSemanticEmbedder.identity()),
            ..Default::default()
        },
    )
    .unwrap();

    let restored = open_semantic(&restored_path);
    let restored_dpi = restored.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(
        restored_dpi.findings.is_empty(),
        "restored mid-staging DB DPI must have 0 findings, got {:?}",
        restored_dpi.findings
    );
    // ActivateStagedSource { require_embedded: true } on restored DB makes 100% of v2 searchable!
    let cutover = ActivateStagedSourceV1::new("doc-v2", "doc-rev-v2")
        .unwrap()
        .with_supersede("doc-v1", "doc-rev-v1")
        .unwrap()
        .with_require_embedded(true);
    let rec = restored
        .actuate(
            ActuationBatchV1::new(
                "cutover-restored",
                vec![ActuationOperationV1::ActivateStagedSource(cutover)],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(rec.outcome, ActuationOutcomeV1::CommittedClosurePending);
    assert_eq!(rec.affected_revision_ids, vec!["doc-rev-v2", "doc-rev-v1"]);

    // 0 ms post-cutover lag: NO drain() needed! Search v2 immediately!
    let after_v2 = restored.search("qbeta").unwrap();
    assert!(after_v2.soft_fallback.is_none());
    assert!(after_v2.results.iter().any(|h| h.body.contains("doc-rev-v2")));
    assert!(!after_v2.results.iter().any(|h| h.body.contains("doc-rev-v1")));
    let after_v1 = restored.search("qalpha").unwrap();
    assert!(after_v1.soft_fallback.is_none());
    assert!(!after_v1.results.iter().any(|h| h.body.contains("doc-rev-v1")));

    let final_dpi = restored.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(
        final_dpi.findings.is_empty(),
        "post-cutover restored DB DPI must have 0 findings, got {:?}",
        final_dpi.findings
    );
    restored.close().unwrap();
}

#[test]
fn w40_3_require_embedded_guard_refusal_replay_redaction_failed_and_false_mode() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w40_3_require_embedded");
    {
        // Initialize vector profile + projections with live embedder, then close so
        // reopening with EmbedderChoice::None deterministically keeps staged rows unembedded.
        let init = open_semantic(&path);
        configure_parent_id_projection(&init);
        init.close().unwrap();
    }

    // Case A: require_embedded = true while rows are unembedded -> Refused at /operations/0/requireEmbedded
    {
        let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
        stage_parent_and_chunks(
            &engine,
            "req-emb-a",
            "p-req",
            "p-req-rev",
            "p-req-ver",
            "src-req",
            "parent body req",
            10,
            "topic2",
            InitialState::Pending,
        );
        let req_batch = ActuationBatchV1::new(
            "cutover-unembedded-refuse",
            vec![ActuationOperationV1::ActivateStagedSource(
                ActivateStagedSourceV1::new("p-req", "p-req-rev")
                    .unwrap()
                    .with_require_embedded(true),
            )],
        )
        .unwrap();
        let refused = engine.actuate(req_batch.clone()).unwrap();
        assert_eq!(refused.outcome, ActuationOutcomeV1::Refused);
        assert_eq!(refused.reason_codes, vec![ActuationRefusalReasonV1::LifecycleRefused]);
        assert_eq!(refused.refused_operation_index, Some(0));
        assert_eq!(refused.refused_field_path.as_deref(), Some("/operations/0/requireEmbedded"));
        // P1-3: Idempotent replay of refused receipt succeeds and matches!
        let replayed = engine.actuate(req_batch).unwrap();
        assert_eq!(replayed, refused);
        engine.close().unwrap();
    }

    // Reopen with live embedder, drain, then verify P1-3 erase_source redaction of the refused receipt!
    let engine = open_semantic(&path);
    engine.drain(30_000).unwrap();
    let erase_rep = engine.erase_source("src-req").unwrap();
    assert!(erase_rep.nodes_excised > 0);
    // Replaying erased operation_id returns OperationIdErased.
    let err = engine
        .actuate(
            ActuationBatchV1::new(
                "cutover-unembedded-refuse",
                vec![ActuationOperationV1::ActivateStagedSource(
                    ActivateStagedSourceV1::new("p-req", "p-req-rev")
                        .unwrap()
                        .with_require_embedded(true),
                )],
            )
            .unwrap(),
        )
        .unwrap_err();
    assert!(matches!(err, EngineError::Actuation(_)), "expected OperationIdErased, got {err:?}");

    // Case B: terminal = 'failed' on one staged chunk -> require_embedded = true MUST refuse!
    stage_parent_and_chunks(
        &engine,
        "req-emb-failed",
        "p-fail",
        "p-fail-rev",
        "p-fail-ver",
        "src-fail",
        "parent body fail",
        5,
        "topic3",
        InitialState::Pending,
    );
    engine.drain(30_000).unwrap();
    engine.close().unwrap();
    {
        let conn = Connection::open(&path).unwrap();
        let chunk_cursor: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'p-fail-rev-chunk-2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "UPDATE _fathomdb_projection_terminal SET state = 'failed' WHERE write_cursor = ?1",
            [chunk_cursor],
        )
        .unwrap();
    }
    let engine = open_semantic(&path);
    let fail_refused = engine
        .actuate(
            ActuationBatchV1::new(
                "cutover-failed-terminal",
                vec![ActuationOperationV1::ActivateStagedSource(
                    ActivateStagedSourceV1::new("p-fail", "p-fail-rev")
                        .unwrap()
                        .with_require_embedded(true),
                )],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(fail_refused.outcome, ActuationOutcomeV1::Refused);
    assert_eq!(fail_refused.reason_codes, vec![ActuationRefusalReasonV1::LifecycleRefused]);
    assert_eq!(fail_refused.refused_field_path.as_deref(), Some("/operations/0/requireEmbedded"));
    engine.close().unwrap();

    // Case C & D: require_embedded = false at 200 unembedded chunks -> commits cleanly without
    // exceeding MAX_PENDING_CURSORS (128), replay & erase_source succeed (P1-4), and drain() catches up!
    let dir2 = TempDir::new().unwrap();
    let path2 = db_path(&dir2, "w40_3_require_embedded_false");
    {
        let init2 = open_semantic(&path2);
        configure_parent_id_projection(&init2);
        init2.close().unwrap();
    }
    {
        let eng2_none = Engine::open_with_choice(&path2, EmbedderChoice::None).unwrap().engine;
        stage_parent_and_chunks(
            &eng2_none,
            "unemb-200",
            "p-unemb",
            "p-unemb-rev",
            "p-unemb-ver",
            "src-unemb",
            "parent body unemb 200",
            200,
            "topic4",
            InitialState::Pending,
        );
        let batch_false = ActuationBatchV1::new(
            "cutover-false-200",
            vec![ActuationOperationV1::ActivateStagedSource(
                ActivateStagedSourceV1::new("p-unemb", "p-unemb-rev")
                    .unwrap()
                    .with_require_embedded(false),
            )],
        )
        .unwrap();
        let committed = eng2_none.actuate(batch_false.clone()).unwrap();
        assert_eq!(committed.outcome, ActuationOutcomeV1::Committed);
        assert_eq!(
            committed.pending_projection_write_cursors.len(),
            1,
            "parent-only pending cursor must have exactly 1 entry (parent_v2), got {:?}",
            committed.pending_projection_write_cursors
        );
        // P1-4: Idempotent replay of committed receipt with pending parent cursor succeeds!
        let replayed = eng2_none.actuate(batch_false).unwrap();
        assert_eq!(replayed, committed);
        eng2_none.close().unwrap();
    }
    let eng2 = open_semantic(&path2);
    eng2.drain(30_000).unwrap();
    let dpi2 = eng2.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(dpi2.findings.is_empty(), "DPI after async catch-up: {:?}", dpi2.findings);
    let hits = eng2.search("qepsilon").unwrap();
    assert!(hits.soft_fallback.is_none());
    assert!(hits.results.iter().any(|h| h.body.contains("p-unemb-rev")));
    // P1-4: erase_source redacts the committed receipt cleanly!
    let _ = eng2.erase_source("src-unemb").unwrap();
    let dpi2_after = eng2.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(dpi2_after.findings.is_empty(), "DPI after erase_source: {:?}", dpi2_after.findings);
    eng2.close().unwrap();
}

#[test]
fn w40_3_scale_shrink_grow_zero_dep_cursor_and_active_only_parity() {
    let _no_trace = lock_non_trace();
    // Route large scale DBs into target/ so root /tmp stays lean and cleans up on drop.
    let target_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..").join("target");
    let dir = tempfile::tempdir_in(&target_dir).unwrap();

    // 1. Scale shrink/replace matrix: 200->100, 500->250, 1500->800, 2500->1500.
    for (v1_n, v2_n) in [(200usize, 100usize), (500, 250), (1500, 800), (2500, 1500)] {
        let path = db_path(&dir, &format!("scale_{v1_n}_to_{v2_n}"));
        let engine = open_semantic(&path);
        configure_parent_id_projection(&engine);

        let v1_body = format!("scale parent v1 ({v1_n} chunks)");
        let v2_body = format!("scale parent v2 ({v2_n} chunks)");
        stage_parent_and_chunks(
            &engine,
            "v1",
            "scale-v1",
            "scale-rev-v1",
            "scale-ver-v1",
            "src-scale",
            &v1_body,
            v1_n,
            "topic0",
            InitialState::Active,
        );
        stage_parent_and_chunks(
            &engine,
            "v2",
            "scale-v2",
            "scale-rev-v2",
            "scale-ver-v2",
            "src-scale",
            &v2_body,
            v2_n,
            "topic1",
            InitialState::Pending,
        );
        engine.drain(120_000).unwrap();

        let cutover = ActivateStagedSourceV1::new("scale-v2", "scale-rev-v2")
            .unwrap()
            .with_supersede("scale-v1", "scale-rev-v1")
            .unwrap()
            .with_reason("atomic scale cutover")
            .with_require_embedded(true);
        let t0 = std::time::Instant::now();
        let receipt = engine
            .actuate(
                ActuationBatchV1::new(
                    format!("cutover-{v1_n}-{v2_n}"),
                    vec![ActuationOperationV1::ActivateStagedSource(cutover)],
                )
                .unwrap(),
            )
            .unwrap();
        let cutover_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!("[W40-3] cutover {v1_n} -> {v2_n}: {cutover_ms:.1} ms");

        assert_eq!(receipt.outcome, ActuationOutcomeV1::CommittedClosurePending);
        assert_eq!(receipt.affected_revision_ids, vec!["scale-rev-v2", "scale-rev-v1"]);
        let affected_json = serde_json::to_string(&receipt.affected_revision_ids).unwrap();
        assert!(affected_json.len() <= 300, "parent-only receipt must stay compact");

        // Zero post-cutover lag: search v2 immediately, zero v1 leakage!
        let r_v2 = engine.search("qbeta").unwrap();
        assert!(r_v2.soft_fallback.is_none());
        assert!(r_v2.results.iter().any(|h| h.body.contains("scale-rev-v2")));
        assert!(!r_v2.results.iter().any(|h| h.body.contains("scale-rev-v1")));
        let r_v1 = engine.search("qalpha").unwrap();
        assert!(r_v1.soft_fallback.is_none());
        assert!(!r_v1.results.iter().any(|h| h.body.contains("scale-rev-v1")));

        // Verify Path A active_head_count matches live active vectors (v2_n + 1 v2 parent).
        let dpi = engine.check_data_plane_integrity(dpi_all_request()).unwrap();
        assert!(dpi.findings.is_empty(), "scale {v1_n}->{v2_n} DPI findings: {:?}", dpi.findings);
        let integrity = engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
        assert!(
            matches!(integrity.physical, Section::Clean)
                && matches!(integrity.logical, Section::Clean)
                && matches!(integrity.semantic, Section::Clean),
            "scale {v1_n}->{v2_n} check_integrity failed: {integrity:?}"
        );
        engine.close().unwrap();

        let conn = Connection::open(&path).unwrap();
        let sum_active_heads: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(active_head_count), 0) FROM _fathomdb_vector_chunks",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let expected_active_heads: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM canonical_nodes \
                 WHERE superseded_at IS NULL AND state = 'active'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            sum_active_heads, expected_active_heads,
            "scale {v1_n}->{v2_n} SUM(active_head_count) drift"
        );
        assert_eq!(expected_active_heads, (v2_n + 1) as i64);
    }

    // 2. 0-dependent supersede (`RESERVED_WRITE_CURSOR_KEY`) AND parent_v1 written AFTER parent_v2 (`AsOf`).
    let path_edge = db_path(&dir, "zero_dep_and_as_of");
    let engine = open_semantic(&path_edge);
    configure_parent_id_projection(&engine);
    // Write parent_v2 (Pending) FIRST, then parent_v1 (Active) SECOND -> v1.write_cursor > v2.write_cursor!
    engine
        .actuate(
            ActuationBatchV1::new(
                "v2-first",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "zero-v2",
                    "zero-rev-v2",
                    "zero-ver-v2",
                    "src-zero",
                    "zero dep v2 topic1",
                    InitialState::Pending,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    let v1_rec = engine
        .actuate(
            ActuationBatchV1::new(
                "v1-second",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "zero-v1",
                    "zero-rev-v1",
                    "zero-ver-v1",
                    "src-zero",
                    "zero dep v1 topic0",
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    let v1_cursor = v1_rec.resulting_write_boundary.unwrap();
    engine.drain(30_000).unwrap();

    let cutover_zero = ActivateStagedSourceV1::new("zero-v2", "zero-rev-v2")
        .unwrap()
        .with_supersede("zero-v1", "zero-rev-v1")
        .unwrap()
        .with_require_embedded(true);
    let z_rec = engine
        .actuate(
            ActuationBatchV1::new(
                "cutover-zero-dep",
                vec![ActuationOperationV1::ActivateStagedSource(cutover_zero)],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(z_rec.outcome, ActuationOutcomeV1::Committed);
    let boundary = z_rec.resulting_write_boundary.unwrap();
    assert!(
        boundary > v1_cursor,
        "superseded_at boundary {boundary} must exceed v1_cursor {v1_cursor}"
    );

    // Verify AsOf(v1_cursor) via graph_expand still sees parent_v1 while default view sees parent_v2!
    let as_of_req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("zero-v1")] },
        TraversalDirection::Both,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        },
        1,
        10,
        1_000,
    )
    .with_as_of_write_cursor(v1_cursor);
    let as_of_res = engine.graph_expand(&as_of_req).unwrap();
    assert!(
        as_of_res.seeds.iter().any(|s| s.logical_id == "zero-v1"),
        "AsOf(v1_cursor) should still see parent_v1 written before supersede boundary: {as_of_res:?}"
    );
    let cur_hits = engine.search("zero dep v2").unwrap();
    assert!(cur_hits.results.iter().any(|h| h.body.contains("zero dep v2")));
    assert!(!cur_hits.results.iter().any(|h| h.body.contains("zero dep v1")));
    engine.close().unwrap();

    // Verify RESERVED_WRITE_CURSOR_KEY persisted as canonical decimal u64 in _fathomdb_open_state!
    {
        let conn = Connection::open(&path_edge).unwrap();
        let reserved: String = conn
            .query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key = ?1",
                [fathomdb_schema::RESERVED_WRITE_CURSOR_KEY],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(reserved, boundary.to_string());
        let sup_at: i64 = conn
            .query_row(
                "SELECT superseded_at FROM canonical_nodes WHERE logical_id = 'zero-v1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sup_at as u64, boundary);
    }
    // Reopen and verify next write cursor > boundary.
    let reopened = open_semantic(&path_edge);
    let next_rec = reopened
        .actuate(
            ActuationBatchV1::new(
                "after-zero-dep",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "after-node",
                    "after-rev",
                    "after-ver",
                    "src-after",
                    "after node body",
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    assert!(next_rec.resulting_write_boundary.unwrap() > boundary);
    reopened.close().unwrap();

    // 3. ActiveOnly vs AllRevisions vector retention parity!
    for mode in [VectorRetentionMode::ActiveOnly, VectorRetentionMode::AllRevisions] {
        let p = db_path(&dir, &format!("retention_{mode:?}"));
        let cfg = EngineConfig::default().with_vector_retention(mode);
        let eng = Engine::open_with_test_choice_and_config_for_test(
            &p,
            TestEmbedderChoice::Caller(Arc::new(TopicSemanticEmbedder)),
            cfg,
        )
        .unwrap()
        .engine;
        configure_parent_id_projection(&eng);
        stage_parent_and_chunks(
            &eng,
            "ret-v1",
            "ret-p1",
            "ret-rev-1",
            "ret-ver-1",
            "src-ret",
            "ret v1 body",
            10,
            "topic0",
            InitialState::Active,
        );
        stage_parent_and_chunks(
            &eng,
            "ret-v2",
            "ret-p2",
            "ret-rev-2",
            "ret-ver-2",
            "src-ret",
            "ret v2 body",
            10,
            "topic1",
            InitialState::Pending,
        );
        eng.drain(30_000).unwrap();
        let cut = ActivateStagedSourceV1::new("ret-p2", "ret-rev-2")
            .unwrap()
            .with_supersede("ret-p1", "ret-rev-1")
            .unwrap()
            .with_require_embedded(true);
        let rec = eng
            .actuate(
                ActuationBatchV1::new(
                    "ret-cut",
                    vec![ActuationOperationV1::ActivateStagedSource(cut)],
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(rec.outcome, ActuationOutcomeV1::CommittedClosurePending);
        let dpi = eng.check_data_plane_integrity(dpi_all_request()).unwrap();
        assert!(dpi.findings.is_empty(), "mode={mode:?} DPI findings: {:?}", dpi.findings);
        eng.close().unwrap();

        let conn = Connection::open(&p).unwrap();
        let v1_vec_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_rows vr \
                 JOIN canonical_nodes n ON n.write_cursor = vr.write_cursor \
                 WHERE n.logical_id = 'ret-p1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        match mode {
            VectorRetentionMode::ActiveOnly => assert_eq!(
                v1_vec_rows, 0,
                "ActiveOnly must physically retire superseded parent_v1 vector"
            ),
            VectorRetentionMode::AllRevisions => assert_eq!(
                v1_vec_rows, 1,
                "AllRevisions must retain superseded parent_v1 vector with lifecycle=2"
            ),
        }
    }
}

#[test]
fn w40_3_abandoned_staging_gc_crash_rollback_erasure_and_watermark() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();

    // 1. Abandoned-staging GC: 200 Pending chunks -> drain -> transition(Deleted) -> 0 orphans, 0 DPI findings.
    let gc_path = db_path(&dir, "w40_3_abandoned_gc");
    let gc_eng = open_semantic(&gc_path);
    configure_parent_id_projection(&gc_eng);
    stage_parent_and_chunks(
        &gc_eng,
        "abandon",
        "abandoned-p",
        "abandoned-rev",
        "abandoned-ver",
        "src-abandon",
        "abandoned staging parent body",
        200,
        "topic2",
        InitialState::Pending,
    );
    gc_eng.drain(30_000).unwrap();
    gc_eng
        .transition("abandoned-p", LifecycleState::Deleted, Some("abandoned_staging_gc".into()))
        .unwrap();
    let gc_dpi = gc_eng.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(gc_dpi.findings.is_empty(), "abandoned GC DPI findings: {:?}", gc_dpi.findings);
    gc_eng.close().unwrap();
    {
        let conn = Connection::open(&gc_path).unwrap();
        let non_deleted: i64 = conn
            .query_row("SELECT COUNT(*) FROM canonical_nodes WHERE state != 'deleted'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(non_deleted, 0, "all staged parent + 200 chunks must be deleted");
        let chunk_vecs: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_rows vr \
                 JOIN canonical_nodes n ON n.write_cursor = vr.write_cursor \
                 WHERE n.kind = 'chunk'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(chunk_vecs, 0, "all staged chunk vector rows must be erased");
        let chunk_fts: i64 = conn
            .query_row("SELECT COUNT(*) FROM search_index WHERE kind = 'chunk'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(chunk_fts, 0, "all staged chunk FTS rows must be erased");
    }

    // 2. Crash / fault rollback mid-cutover + clean retry + idempotent replay + watermark invalidation + erase_source!
    let crash_path = db_path(&dir, "w40_3_crash_rollback");
    let eng = open_semantic(&crash_path);
    configure_parent_id_projection(&eng);
    stage_parent_and_chunks(
        &eng,
        "cr-v1",
        "cr-p1",
        "cr-rev-1",
        "cr-ver-1",
        "src-cr1",
        "crash v1 parent body",
        20,
        "topic0",
        InitialState::Active,
    );
    stage_parent_and_chunks(
        &eng,
        "cr-v2",
        "cr-p2",
        "cr-rev-2",
        "cr-ver-2",
        "src-cr2",
        "crash v2 parent body",
        20,
        "topic1",
        InitialState::Pending,
    );
    eng.drain(30_000).unwrap();

    // Prime Slice 30 provenance watermark so we can verify ActivateStagedSource invalidates it!
    let _ = eng.read_projection_generation_status().unwrap();
    let scans_before = eng.provenance_full_scan_count();
    assert!(scans_before >= 1);

    let cutover_batch = ActuationBatchV1::new(
        "crash-cutover-op",
        vec![ActuationOperationV1::ActivateStagedSource(
            ActivateStagedSourceV1::new("cr-p2", "cr-rev-2")
                .unwrap()
                .with_supersede("cr-p1", "cr-rev-1")
                .unwrap()
                .with_require_embedded(true),
        )],
    )
    .unwrap();

    // Fault 1: force_actuation_failure_after_operation_for_test(0)
    eng.force_actuation_failure_after_operation_for_test(0);
    let err1 = eng.actuate(cutover_batch.clone()).unwrap_err();
    assert!(matches!(err1, EngineError::Storage));

    // Fault 2: force_next_commit_failure_for_test()
    eng.force_next_commit_failure_for_test();
    let err2 = eng.actuate(cutover_batch.clone()).unwrap_err();
    assert!(matches!(err2, EngineError::Storage));
    eng.close().unwrap();

    // Reopen after both faults: v1 100% live, v2 still Pending, 0 torn reads, 0 DPI findings!
    let reopened = open_semantic(&crash_path);
    let r1 = reopened.search("qalpha").unwrap();
    assert!(r1.soft_fallback.is_none());
    assert!(r1.results.iter().any(|h| h.body.contains("cr-rev-1")));
    let r2 = reopened.search("qbeta").unwrap();
    assert!(!r2.results.iter().any(|h| h.body.contains("cr-rev-2")));
    let dpi_mid = reopened.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(dpi_mid.findings.is_empty(), "post-rollback DPI: {:?}", dpi_mid.findings);

    // Prime watermark again on reopened handle before clean retry.
    let _ = reopened.read_projection_generation_status().unwrap();
    let scans_pre_cutover = reopened.provenance_full_scan_count();

    // Clean retry with same operation_id succeeds!
    let committed = reopened.actuate(cutover_batch.clone()).unwrap();
    assert_eq!(committed.outcome, ActuationOutcomeV1::CommittedClosurePending);
    // Exact idempotent replay returns identical stored receipt.
    let replayed = reopened.actuate(cutover_batch).unwrap();
    assert_eq!(replayed, committed);

    // Verify Slice 30 watermark invalidation: next status() must increment provenance_full_scan_count!
    let _ = reopened.read_projection_generation_status().unwrap();
    assert!(
        reopened.provenance_full_scan_count() > scans_pre_cutover,
        "ActivateStagedSource MUST invalidate ProvenanceVerifiedWatermark"
    );

    // Verify erase_source on v1 redacts cutover receipt with zero orphans and 0 DPI findings!
    let _ = reopened.erase_source("src-cr1").unwrap();
    let dpi_after_erase = reopened.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(dpi_after_erase.findings.is_empty(), "post-erase DPI: {:?}", dpi_after_erase.findings);
    reopened.close().unwrap();
}

// ---------------------------------------------------------------------------
// W40-4: collapse/hydrate.rs TextLedger tuning & Pattern 3 100-hit admission
// ---------------------------------------------------------------------------

#[test]
fn w40_4_text_ledger_admits_100_hit_pattern3_and_fails_closed_over_16mib() {
    let _no_trace = lock_non_trace();
    let dir = TempDir::new().unwrap();

    // Test 1,532 B, 2,556 B, and 4,092 B inline properties at limit = 100 with a 100 KiB shared parent body.
    for target_props_bytes in [1_532usize, 2_556, 4_092] {
        let path = db_path(&dir, &format!("w40_4_props_{target_props_bytes}"));
        let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "parent_id".into(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .unwrap();

        let shared_parent_body = "P".repeat(100 * 1024);
        let r0 = engine
            .actuate(
                ActuationBatchV1::new(
                    "p3-parent",
                    vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                        "p3-parent",
                        "p3-parent-rev",
                        "p3-parent-ver",
                        "src-p3",
                        &shared_parent_body,
                        InitialState::Active,
                        None,
                    ))],
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(r0.outcome, ActuationOutcomeV1::Committed);

        // Insert 100 derived chunks under the shared 100 KiB parent, each with a distinct
        // `parent_id` group key (so limit=100 returns all 100 groups!) and ~target_props_bytes
        // of inline properties JSON.
        let pad_len = target_props_bytes.saturating_sub(140);
        let pad_str = "x".repeat(pad_len);
        let parent_hash = sha256_hex(&shared_parent_body);
        for batch in 0..2usize {
            let mut ops = Vec::with_capacity(100);
            for j in 0..50usize {
                let i = batch * 50 + j;
                let c_rev = format!("p3-c-rev-{i}");
                let mut props = BTreeMap::new();
                props.insert("parent_id".into(), PropertyValue::String(format!("grp-{i:03}")));
                props.insert(
                    "url".into(),
                    PropertyValue::String(format!("https://example.test/doc/{i}")),
                );
                props.insert("start_byte".into(), PropertyValue::Int((i * 512) as i64));
                props.insert("end_byte".into(), PropertyValue::Int(((i + 1) * 512) as i64));
                props.insert("breadcrumbs".into(), PropertyValue::String(pad_str.clone()));
                ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                    kind: "chunk".into(),
                    body: format!("pattern3needle chunk {i} scored text passage"),
                    source_id: SourceId::new("src-p3").unwrap(),
                    logical_id: Some(format!("p3-chunk-{i}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props),
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new(&c_rev).unwrap(),
                        SourceVersionId::new("p3-parent-ver").unwrap(),
                        SourceRevisionId::new("p3-parent-rev").unwrap(),
                        SourceLocator::whole_body(),
                        CanonicalHash::sha256(&parent_hash).unwrap(),
                    ),
                }));
                ops.push(ActuationOperationV1::RegisterSourceDependency(dep_reg(
                    &format!("p3-dep-{i}"),
                    "p3-parent-rev",
                    &c_rev,
                )));
            }
            let rec = engine
                .actuate(ActuationBatchV1::new(format!("p3-b{batch}"), ops).unwrap())
                .unwrap();
            assert_eq!(rec.outcome, ActuationOutcomeV1::Committed);
        }

        // 1. Standard collapsed search at limit = 100 MUST succeed.
        let collapse = CollapseOptions::new("parent_id").unwrap();
        let std_res = search_collapsed(&engine, "pattern3needle", &collapse, 100);
        assert_eq!(
            std_res.results.len(),
            100,
            "collapsed standard search at {target_props_bytes} B props must return 100 hits"
        );

        // 2. Collapsed search_with_evidence at limit = 100 (sharing the 100 KiB parent body!) MUST succeed!
        let frozen = engine
            .freeze_read_context(
                &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
            )
            .unwrap();
        let mut ev_req =
            EvidenceSearchRequestV1::new("pattern3needle".to_string(), frozen).with_limit(100);
        ev_req.collapse = Some(collapse);
        let ev_res = engine.search_with_evidence(&ev_req).unwrap_or_else(|err| {
            panic!(
                "collapsed search_with_evidence failed at {target_props_bytes} B props + 100 KiB shared parent: {err:?}"
            )
        });
        assert_eq!(ev_res.search_result.results.len(), 100);
        assert_eq!(ev_res.evidence.len(), 100);
        engine.close().unwrap();
    }

    // 3. Genuinely > 16 MiB payload MUST still fail closed with EngineError::InvalidArgument!
    let over_path = db_path(&dir, "w40_4_over_16mib");
    let over_eng = Engine::open_with_choice(&over_path, EmbedderChoice::None).unwrap().engine;
    over_eng
        .configure_projections(
            &[ProjectionSpec {
                name: "parent_id".into(),
                roles: [ProjectionRole::Filterable].into_iter().collect(),
                fts: None,
                vector: None,
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    // 100 hits * (60 KiB body * 3) = 18 MiB > 16 MiB TextLedger::CAP_BYTES!
    let huge_body_suffix = "Z".repeat(60 * 1024);
    let mut writes = Vec::with_capacity(100);
    for i in 0..100usize {
        writes.push(fathomdb_engine::PreparedWrite::Node {
            kind: "chunk".into(),
            body: format!("overcapneedle {i} {huge_body_suffix}"),
            source_id: SourceId::new("src-over").unwrap(),
            logical_id: Some(format!("over-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props_parent(&format!("over-grp-{i}"))),
        });
    }
    over_eng.write(&writes).unwrap();
    let collapse = CollapseOptions::new("parent_id").unwrap();
    let err = over_eng
        .search_reranked_view_with_ce_options(
            "overcapneedle",
            None,
            0,
            false,
            0.5,
            20,
            false,
            &ReadView::default(),
            100,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            Some(&collapse),
        )
        .unwrap_err();
    assert!(
        matches!(err, EngineError::InvalidArgument { .. }),
        "genuinely > 16 MiB collapsed payload MUST fail closed with InvalidArgument, got {err:?}"
    );
    over_eng.close().unwrap();
}

// ---------------------------------------------------------------------------
// S40 FIX-1: Code Review B-P1-1, B-P1-2, B-P2-3, B-P2-4 regression tests
// ---------------------------------------------------------------------------

#[test]
fn w40_3_fix1_builtin_kind_enrolls_via_register_vector_kind_under_no_embedder() {
    let _g = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "fix1_builtin_enroll");

    // 0. Bind DB's embedder profile to TopicSemanticEmbedder with ZERO projections and ZERO vector kinds.
    open_semantic(&path).close().unwrap();

    // 1. Open with EmbedderChoice::None and declare wildcard vector projection (`kinds: None`).
    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent_id".into(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "body".into(),
                    roles: [ProjectionRole::Searchable].into_iter().collect(),
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: None,
                    }),
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .unwrap();

    // 2. Stage a built-in kind ("doc") parent + derived chunk while no embedder is attached
    //    so "doc" is NOT yet registered in `_fathomdb_vector_kinds`.
    let parent_body = "builtin doc parent topic1";
    let parent_hash = sha256_hex(parent_body);
    let mut stage_ops = vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
        kind: "doc".into(),
        body: parent_body.into(),
        source_id: SourceId::new("src-fix1-builtin").unwrap(),
        logical_id: Some("fix1-doc-p".into()),
        state: InitialState::Pending,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props_parent("fix1-doc-p")),
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("fix1-doc-rev").unwrap(),
            SourceVersionId::new("fix1-doc-ver").unwrap(),
        ),
    })];
    stage_ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
        kind: "doc".into(),
        body: "builtin doc derived passage alpha topic1".into(),
        source_id: SourceId::new("src-fix1-builtin").unwrap(),
        logical_id: Some("fix1-doc-c0".into()),
        state: InitialState::Pending,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props_parent("fix1-doc-p")),
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new("fix1-doc-c0-rev").unwrap(),
            SourceVersionId::new("fix1-doc-ver").unwrap(),
            SourceRevisionId::new("fix1-doc-rev").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(&parent_hash).unwrap(),
        ),
    }));
    stage_ops.push(ActuationOperationV1::RegisterSourceDependency(
        SourceDependencyRegistrationV1::new("dep-fix1-doc-c0", "fix1-doc-rev", "fix1-doc-c0-rev")
            .unwrap(),
    ));
    let staged_rec =
        engine.actuate(ActuationBatchV1::new("fix1-stage-builtin", stage_ops).unwrap()).unwrap();
    assert_eq!(staged_rec.outcome, ActuationOutcomeV1::Committed);

    {
        let conn = Connection::open(&path).unwrap();
        let enrolled_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_kinds WHERE kind = 'doc'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(enrolled_before, 0, "precondition: 'doc' must not be enrolled yet");
    }

    // 3. ActivateStagedSource with require_embedded = false MUST commit cleanly and enroll "doc"
    //    via register_vector_kind (supplying NOT NULL profile + created_at).
    let act = ActivateStagedSourceV1::new("fix1-doc-p", "fix1-doc-rev")
        .unwrap()
        .with_require_embedded(false);
    let act_rec = engine
        .actuate(
            ActuationBatchV1::new(
                "fix1-activate-builtin",
                vec![ActuationOperationV1::ActivateStagedSource(act)],
            )
            .unwrap(),
        )
        .expect(
            "B-P1-1: ActivateStagedSource must not fail on _fathomdb_vector_kinds.profile NOT NULL",
        );
    assert_eq!(act_rec.outcome, ActuationOutcomeV1::Committed);
    engine.close().unwrap();

    {
        let conn = Connection::open(&path).unwrap();
        let profile: String = conn
            .query_row("SELECT profile FROM _fathomdb_vector_kinds WHERE kind = 'doc'", [], |r| {
                r.get(0)
            })
            .expect("'doc' must be enrolled in _fathomdb_vector_kinds");
        assert!(!profile.is_empty());
    }

    // 4. Reopen with live embedder, drain, and verify 0 doctor findings + full dense recall.
    let live = open_semantic(&path);
    live.drain(15_000).unwrap();
    let res = live.search("qalpha").unwrap();
    assert!(res.soft_fallback.is_none(), "expected dense vector search: {:?}", res.soft_fallback);
    assert!(
        res.results.iter().any(|h| h.body.contains("builtin doc derived passage alpha")),
        "expected activated builtin-kind chunk in dense search results"
    );
    let dpi = live.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(dpi.findings.is_empty(), "unexpected DPI findings: {:?}", dpi.findings);
    live.close().unwrap();
}

#[test]
fn w40_3_fix1_custom_declared_vector_kinds_under_no_embedder_enforces_require_embedded_and_enrolls()
{
    let _g = lock_non_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "fix1_custom_declared");

    // 0. Bind DB's embedder profile to TopicSemanticEmbedder with ZERO projections and ZERO vector kinds.
    open_semantic(&path).close().unwrap();

    // 1. Open with EmbedderChoice::None and declare custom vector.kinds = ["parent_doc", "chunk"].
    //    Because dense_arm_live == false, projection_registry skips register_vector_kind.
    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    configure_parent_id_projection(&engine);

    {
        let conn = Connection::open(&path).unwrap();
        let enrolled_before: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_kinds", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            enrolled_before, 0,
            "precondition: _fathomdb_vector_kinds must be empty under EmbedderChoice::None"
        );
    }

    // 2. Stage Pending custom-kind parent_doc + chunk.
    stage_parent_and_chunks(
        &engine,
        "fix1-custom-stage",
        "fix1-custom-p",
        "fix1-custom-rev",
        "fix1-custom-ver",
        "src-fix1-custom",
        "custom parent body topic1",
        2,
        "topic1",
        InitialState::Pending,
    );

    // 3a. require_embedded: true MUST refuse with LifecycleRefused at /operations/0/requireEmbedded!
    let strict_act = ActivateStagedSourceV1::new("fix1-custom-p", "fix1-custom-rev")
        .unwrap()
        .with_require_embedded(true);
    let refused = engine
        .actuate(
            ActuationBatchV1::new(
                "fix1-custom-strict-refuse",
                vec![ActuationOperationV1::ActivateStagedSource(strict_act)],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(
        refused.outcome,
        ActuationOutcomeV1::Refused,
        "B-P1-2: require_embedded=true must refuse unembedded declared custom vector kinds"
    );
    assert_eq!(refused.reason_codes, vec![ActuationRefusalReasonV1::LifecycleRefused]);
    assert_eq!(refused.refused_operation_index, Some(0));
    assert_eq!(refused.refused_field_path.as_deref(), Some("/operations/0/requireEmbedded"));

    // 3b. require_embedded: false MUST commit cleanly and enroll BOTH custom kinds.
    let relaxed_act = ActivateStagedSourceV1::new("fix1-custom-p", "fix1-custom-rev")
        .unwrap()
        .with_require_embedded(false);
    let committed = engine
        .actuate(
            ActuationBatchV1::new(
                "fix1-custom-relaxed-commit",
                vec![ActuationOperationV1::ActivateStagedSource(relaxed_act)],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(committed.outcome, ActuationOutcomeV1::Committed);
    engine.close().unwrap();

    {
        let conn = Connection::open(&path).unwrap();
        let enrolled_kinds: std::collections::BTreeSet<String> = conn
            .prepare("SELECT kind FROM _fathomdb_vector_kinds")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(
            enrolled_kinds.contains("parent_doc") && enrolled_kinds.contains("chunk"),
            "B-P1-2: both custom vector kinds must be enrolled, got {enrolled_kinds:?}"
        );
    }

    // 4. Reopen with live embedder, drain, and verify 0 doctor findings + full dense recall.
    let live = open_semantic(&path);
    live.drain(15_000).unwrap();
    let res = live.search("qalpha").unwrap();
    assert!(res.soft_fallback.is_none(), "expected dense vector search: {:?}", res.soft_fallback);
    assert!(
        res.results.iter().any(|h| h.body.contains("fix1-custom-rev")),
        "expected activated custom-kind chunk in dense vector search"
    );
    let dpi = live.check_data_plane_integrity(dpi_all_request()).unwrap();
    assert!(dpi.findings.is_empty(), "unexpected DPI findings: {:?}", dpi.findings);
    live.close().unwrap();
}

#[test]
fn w40_3_fix1_corrupt_reserved_write_cursor_and_deny_unknown_fields() {
    let _g = lock_non_trace();

    // 1. B-P2-4: ActivateStagedSourceV1 must reject unknown JSON fields fail-closed.
    let unknown_json = r#"{"stagedLogicalId":"a","expectedStagedRevisionId":"r1","unexpected":1}"#;
    let err = serde_json::from_str::<ActivateStagedSourceV1>(unknown_json);
    assert!(err.is_err(), "B-P2-4: ActivateStagedSourceV1 must deny_unknown_fields");

    // 2. B-P2-3: Corrupt RESERVED_WRITE_CURSOR_KEY in _fathomdb_open_state must fail closed
    //    with EngineError::Corruption instead of silently overwriting with boundary.
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "fix1_corrupt_reserved");
    let engine = open_semantic(&path);
    configure_parent_id_projection(&engine);

    engine
        .actuate(
            ActuationBatchV1::new(
                "fix1-v1",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "corrupt-p1",
                    "corrupt-rev-v1",
                    "corrupt-ver-v1",
                    "src-corrupt",
                    "v1 body topic1",
                    InitialState::Active,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    engine
        .actuate(
            ActuationBatchV1::new(
                "fix1-v2",
                vec![ActuationOperationV1::PutCanonicalNode(canonical_node(
                    "corrupt-p2",
                    "corrupt-rev-v2",
                    "corrupt-ver-v2",
                    "src-corrupt",
                    "v2 body topic2",
                    InitialState::Pending,
                    None,
                ))],
            )
            .unwrap(),
        )
        .unwrap();
    engine.drain(15_000).unwrap();

    // Tamper RESERVED_WRITE_CURSOR_KEY to non-canonical value while engine is open/idle.
    {
        let tamper = Connection::open(&path).unwrap();
        tamper
            .execute(
                "INSERT INTO _fathomdb_open_state(key, value) VALUES(?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                rusqlite::params![fathomdb_schema::RESERVED_WRITE_CURSOR_KEY, "00042-corrupt"],
            )
            .unwrap();
    }

    let act = ActivateStagedSourceV1::new("corrupt-p2", "corrupt-rev-v2")
        .unwrap()
        .with_supersede("corrupt-p1", "corrupt-rev-v1")
        .unwrap();
    let err = engine
        .actuate(
            ActuationBatchV1::new(
                "fix1-corrupt-cutover",
                vec![ActuationOperationV1::ActivateStagedSource(act)],
            )
            .unwrap(),
        )
        .expect_err("B-P2-3: corrupt RESERVED_WRITE_CURSOR_KEY must fail closed");
    assert!(
        matches!(
            err,
            EngineError::ProjectionGeneration(ref e)
                if e.reason == fathomdb_engine::ProjectionGenerationErrorReason::ProjectionGenerationCorrupt
        ),
        "expected ProjectionGenerationCorrupt on corrupt RESERVED_WRITE_CURSOR_KEY, got {err:?}"
    );
    engine.close().unwrap();

    // Verify the corrupt sentinel was NOT silently overwritten.
    let verify = Connection::open(&path).unwrap();
    let stored: String = verify
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key = ?1",
            [fathomdb_schema::RESERVED_WRITE_CURSOR_KEY],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, "00042-corrupt");
}
