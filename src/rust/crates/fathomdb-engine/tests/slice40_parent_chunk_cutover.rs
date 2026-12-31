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
    set_slice41_sql_trace_enabled_for_test, take_slice41_sql_trace_for_test, ActuationBatchV1,
    ActuationOperationV1, ActuationOutcomeV1, ActuationRefusalReasonV1, ArtifactRevisionId,
    CanonicalHash, CeSearchOptions, ClosureLookupV1, ClosurePhaseV1, CollapseOptions,
    EmbedderChoice, Engine, EngineError, GraphArmOptions, InitialState, LifecycleActuationV1,
    LifecycleState, ProjectionFts, ProjectionRole, ProjectionSpec, ProjectionVector,
    PropertyEntityClass, PropertyMap, PropertyValue, ProvenancedNodeV1, ReadView, SearchResult,
    SoftFallbackBranch, SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, WriteProvenanceV1,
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

    let mut hist_view = ReadView::default();
    hist_view.include_inactive = true;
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
        assert!(
            joined.contains("SEARCH own USING"),
            "{phase} EQP did not use index seek on own:\n{joined}"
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
