//! Slice 30 (`HIGH-SCALE-GRAPH-AND-OPS-1F`, ADR #117) — TDD verification suite covering:
//! - W30-1: Bounded iterative Rust BFS (`graph_neighbors` d2..d3, `search_expand`)
//! - W30-2: `graph.expand` covering-index streaming keyset pushdown & caching
//! - W30-3: Bounded `search(use_graph_arm = true)` per-arm LIMIT & `INDEXED BY`
//! - W30-4: `pending_edge_projection_probe`, `doctor` `DependencyChain` sp=2/3,
//!   `check_integrity(full=true)`, and Gate 1 Ruling #4 zero-blind-window
//!   watermarked `status()` (happy paths + all 12 failure modes + E2E)
//! - W30-5: Streaming Day-2 ops (`check_integrity`, `projection_rebuild`, DPI chunk units)
#![cfg(all(feature = "operator", feature = "test-hooks"))]

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Barrier, Mutex};
use std::thread;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    set_slice41_sql_trace_enabled_for_test, take_slice41_sql_trace_for_test, ActuationBatchV1,
    ActuationOperationV1, ArtifactRevisionId, CanonicalHash, CheckIntegrityOpts,
    DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1, DataPlaneIntegrityRequestV1,
    EmbedderChoice, Engine, EngineConfig, EngineError, GraphArmOptions,
    GraphEvidenceResolveRequestV1, GraphExpandRequestV1, GraphReadContextV1, GraphSeedV1,
    GraphTruncationReasonV1, IdSpace, InitialState, LatestStateActuationV1, LifecycleActuationV1,
    LifecycleState, PreparedWrite, ProjectionFts, ProjectionGenerationErrorReason, ProjectionRole,
    ProjectionSpec, ProjectionVector, PropertyComparisonOp, PropertyEntityClass, PropertyMap,
    PropertyPredicate, PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1,
    ReadView, ScopePolicy, SearchFilter, Section, SourceDependencyRegistrationV1, SourceId,
    SourceLocator, SourceRevisionId, SourceVersionId, TraversalDirection, WriteProvenanceV1,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn lock_trace() -> std::sync::MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

struct SqlTraceGuard;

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

fn open_fast(path: &std::path::Path) -> Engine {
    Engine::open_with_choice(path, EmbedderChoice::None).expect("open_fast").engine
}

fn open_fast_scoped(path: &std::path::Path, policy: ScopePolicy) -> Engine {
    Engine::open_with_choice_and_config(
        path,
        EmbedderChoice::None,
        EngineConfig { scope_policy: policy, ..EngineConfig::default() },
    )
    .expect("open_fast_scoped")
    .engine
}

fn node_write(id: &str, kind: &str, body: &str) -> PreparedWrite {
    PreparedWrite::Node {
        logical_id: Some(id.to_string()),
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: SourceId::new("test:slice30").unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn edge_write(from: &str, to: &str, kind: &str) -> PreparedWrite {
    PreparedWrite::Edge {
        logical_id: None,
        from: from.to_string(),
        to: to.to_string(),
        kind: kind.to_string(),
        source_id: SourceId::new("test:slice30").unwrap(),
        body: None,
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn edge_write_logical(lid: &str, from: &str, to: &str, kind: &str) -> PreparedWrite {
    PreparedWrite::Edge {
        logical_id: Some(lid.to_string()),
        from: from.to_string(),
        to: to.to_string(),
        kind: kind.to_string(),
        source_id: SourceId::new("test:slice30").unwrap(),
        body: None,
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

// ===========================================================================
// W30-1: Bounded Iterative Rust BFS (`graph_expand/traversal.rs`)
// ===========================================================================

#[test]
fn w30_1_bfs_eqp_no_recursive_cte_and_indexed_seeks_pre_and_post_analyze() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-1-eqp");

    {
        let engine = open_fast(&path);
        let mut batch = Vec::new();
        for i in 0..30 {
            batch.push(node_write(&format!("n{i}"), "entity", &format!("node {i}")));
        }
        for i in 0..29 {
            batch.push(edge_write_logical(
                &format!("e{i}"),
                &format!("n{i}"),
                &format!("n{}", i + 1),
                "links",
            ));
        }
        engine.write(&batch).unwrap();
        // Create a superseded edge so post-ANALYZE sees both active and superseded rows.
        engine.write(&[edge_write_logical("e0", "n0", "n2", "links")]).unwrap();
        engine.close().unwrap();
    }

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let engine = open_fast(&path);
        for depth in [1u32, 2, 3] {
            for direction in [
                TraversalDirection::Outgoing,
                TraversalDirection::Incoming,
                TraversalDirection::Both,
            ] {
                let plan = engine
                    .explain_graph_neighbors_for_test("n5", depth, direction)
                    .expect("explain_graph_neighbors_for_test");
                let joined = plan.join("\n");
                assert!(
                    !plan.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
                    "{phase} depth={depth} dir={direction:?} must never SCAN canonical_edges:\n{joined}"
                );
                if depth >= 2 {
                    assert!(
                        !plan
                            .iter()
                            .any(|l| l.contains("CO-ROUTINE traversal") || l.contains("SCAN traversal")),
                        "{phase} depth={depth} dir={direction:?} must replace WITH RECURSIVE with iterative Rust BFS:\n{joined}"
                    );
                }
                match direction {
                    TraversalDirection::Outgoing => {
                        assert!(
                            plan.iter()
                                .any(|l| l.contains("canonical_edges_scope_from_active_idx")),
                            "{phase} depth={depth} Outgoing must seek from_active_idx:\n{joined}"
                        );
                    }
                    TraversalDirection::Incoming => {
                        assert!(
                            plan.iter().any(|l| l.contains("canonical_edges_scope_to_active_idx")),
                            "{phase} depth={depth} Incoming must seek to_active_idx:\n{joined}"
                        );
                    }
                    TraversalDirection::Both => {
                        assert!(
                            plan.iter().any(|l| l.contains("canonical_edges_scope_from_active_idx"))
                                && plan
                                    .iter()
                                    .any(|l| l.contains("canonical_edges_scope_to_active_idx")),
                            "{phase} depth={depth} Both must seek both active edge indexes:\n{joined}"
                        );
                    }
                }
            }
        }

        for include_superseded in [false, true] {
            let plan = engine
                .explain_bfs_with_depth_for_test("n5", 2, include_superseded)
                .expect("explain_bfs_with_depth_for_test");
            let joined = plan.join("\n");
            assert!(
                !plan.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
                "{phase} search_expand(sup={include_superseded}) must not SCAN canonical_edges:\n{joined}"
            );
            assert!(
                !plan
                    .iter()
                    .any(|l| l.contains("CO-ROUTINE traversal") || l.contains("SCAN traversal")),
                "{phase} search_expand(sup={include_superseded}) must replace WITH RECURSIVE:\n{joined}"
            );
            assert!(plan.iter().any(|l| l.contains("canonical_edges_scope_from_active_idx")));
            assert!(plan.iter().any(|l| l.contains("canonical_edges_scope_to_active_idx")));
            if include_superseded {
                assert!(plan.iter().any(|l| l.contains("canonical_edges_scope_from_sup_kind_idx")));
                assert!(plan.iter().any(|l| l.contains("canonical_edges_scope_to_sup_kind_idx")));
            }
        }

        engine.close().unwrap();
    }
}

#[test]
fn w30_1_bfs_oracle_parity_cycles_parallel_multiscope_and_cte_cap() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-1-oracle");

    // 1. Multi-scope graph with cycles, self-loops, parallel edges, bidirectional edges.
    let edges_a = vec![
        ("root", "a1", "k1"),
        ("root", "a1", "k2"),     // parallel
        ("root", "root", "self"), // self-loop
        ("a1", "a2", "k1"),
        ("a2", "root", "k1"), // cycle back to root
        ("a2", "a3", "k1"),
        ("a3", "a1", "k1"), // cycle
        ("in1", "root", "k1"),
        ("in2", "in1", "k1"),
    ];
    let edges_b = vec![("root", "b1", "k1"), ("b1", "b2", "k1"), ("b2", "b3", "k1")];

    {
        let eng_a = open_fast_scoped(&path, ScopePolicy::single("scope:a"));
        let mut writes = Vec::new();
        for id in ["root", "a1", "a2", "a3", "in1", "in2"] {
            writes.push(node_write(id, "entity", &format!("scope:a {id} unique_root_token")));
        }
        for (f, t, k) in &edges_a {
            writes.push(edge_write(f, t, k));
        }
        eng_a.write(&writes).unwrap();
        eng_a.close().unwrap();
    }
    {
        let eng_b = open_fast_scoped(&path, ScopePolicy::single("scope:b"));
        let mut writes = Vec::new();
        for id in ["root", "b1", "b2", "b3"] {
            writes.push(node_write(id, "entity", &format!("scope:b {id} unique_root_token")));
        }
        for (f, t, k) in &edges_b {
            writes.push(edge_write(f, t, k));
        }
        eng_b.write(&writes).unwrap();
        eng_b.close().unwrap();
    }

    let policy = ScopePolicy::read_write(vec!["scope:a", "scope:b"], "scope:a");
    let engine = open_fast_scoped(&path, policy);

    let compute_oracle = |dir: TraversalDirection, max_depth: u32| -> Vec<(u32, String, String)> {
        let mut reached: HashMap<(String, String), u32> = HashMap::new();
        for (sc, edge_list) in [("scope:a", &edges_a), ("scope:b", &edges_b)] {
            let mut q: VecDeque<(String, u32, Vec<String>)> = VecDeque::new();
            q.push_back(("root".into(), 0, vec!["root".into()]));
            while let Some((curr, d, anc)) = q.pop_front() {
                if d >= max_depth {
                    continue;
                }
                for (f, t, _) in edge_list {
                    let next = match dir {
                        TraversalDirection::Outgoing if *f == curr => Some(*t),
                        TraversalDirection::Incoming if *t == curr => Some(*f),
                        TraversalDirection::Both if *f == curr => Some(*t),
                        TraversalDirection::Both if *t == curr => Some(*f),
                        _ => None,
                    };
                    if let Some(nxt) = next {
                        if anc.iter().any(|x| x == nxt) {
                            continue;
                        }
                        if nxt != "root" {
                            reached
                                .entry((sc.into(), nxt.into()))
                                .and_modify(|m| *m = (*m).min(d + 1))
                                .or_insert(d + 1);
                        }
                        let mut next_anc = anc.clone();
                        next_anc.push(nxt.into());
                        q.push_back((nxt.into(), d + 1, next_anc));
                    }
                }
            }
        }
        let mut rows: Vec<(u32, String, String)> =
            reached.into_iter().map(|((sc, id), d)| (d, id, sc)).collect();
        rows.sort();
        rows
    };

    let view = ReadView::default();
    for depth in [2u32, 3] {
        for direction in
            [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
        {
            let expected = compute_oracle(direction, depth);
            let mut actual_ids = Vec::new();
            let mut cursor: Option<String> = None;
            loop {
                let page = engine
                    .graph_neighbors("root", depth, direction, &view, Some(2), cursor.as_deref())
                    .unwrap();
                for n in &page.nodes {
                    actual_ids.push(n.logical_id.clone());
                }
                if let Some(tok) = page.next_cursor {
                    assert!(!page.complete);
                    assert_eq!(page.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
                    cursor = Some(tok);
                } else {
                    assert!(page.complete);
                    assert_eq!(page.truncation_reason, None);
                    break;
                }
            }
            let expected_ids: Vec<String> = expected.into_iter().map(|(_, id, _)| id).collect();
            assert_eq!(
                actual_ids, expected_ids,
                "BFS oracle mismatch for depth={depth} dir={direction:?}"
            );
        }
    }
    engine.close().unwrap();

    // 2. Exact 2500 vs 2501 CteCap boundary at depth=2 (1 anchor + 2499 steps vs 1 anchor + 2500 steps).
    let path_cap = db_path(&dir, "w30-1-cte-cap");
    let eng_cap = open_fast(&path_cap);
    let mut writes = vec![
        node_write("root", "entity", "root_cap_anchor"),
        node_write("hub", "entity", "hub_node"),
        edge_write("root", "hub", "links"),
    ];
    // 1 anchor (root) + 1 step (hub) + 2498 leaves = 2500 exact CTE rows!
    for i in 0..2498 {
        let lid = format!("leaf-{i:04}");
        writes.push(node_write(&lid, "entity", "leaf"));
        writes.push(edge_write("hub", &lid, "links"));
    }
    eng_cap.write(&writes).unwrap();

    let page_2500 = eng_cap
        .graph_neighbors("root", 2, TraversalDirection::Outgoing, &view, Some(50), None)
        .unwrap();
    assert_eq!(page_2500.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
    assert!(page_2500.next_cursor.is_some(), "exact 2500 rows must NOT trigger CteCap");

    // Add 1 more leaf -> 1 + 1 + 2499 = 2501 -> CteCap!
    eng_cap
        .write(&[
            node_write("leaf-2498", "entity", "leaf"),
            edge_write("hub", "leaf-2498", "links"),
        ])
        .unwrap();
    let page_2501 = eng_cap
        .graph_neighbors("root", 2, TraversalDirection::Outgoing, &view, Some(50), None)
        .unwrap();
    assert!(!page_2501.complete);
    assert_eq!(page_2501.truncation_reason, Some(GraphTruncationReasonV1::CteCap));
    assert!(page_2501.next_cursor.is_none());
    eng_cap.close().unwrap();
}

#[test]
fn w30_1_superhub_depth2_bounded_early_halt() {
    let _guard = lock_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-1-superhub");
    let engine = open_fast(&path);

    let mut writes = vec![
        node_write("root", "entity", "superhub_anchor_token"),
        node_write("superhub", "entity", "hub"),
        edge_write("root", "superhub", "links"),
    ];
    for i in 0..6000 {
        let lid = format!("sh-{i:05}");
        writes.push(node_write(&lid, "entity", "spoke"));
        writes.push(edge_write("superhub", &lid, "links"));
    }
    engine.write(&writes).unwrap();
    engine.drain(30_000).unwrap();

    let view = ReadView::default();
    let trace = SqlTraceGuard::start();
    let page = engine
        .graph_neighbors("root", 2, TraversalDirection::Outgoing, &view, Some(50), None)
        .unwrap();
    let sqls = trace.take();

    assert!(!page.complete);
    assert_eq!(page.truncation_reason, Some(GraphTruncationReasonV1::CteCap));
    assert!(page.next_cursor.is_none());
    assert!(
        !sqls.iter().any(|s| s.contains("WITH RECURSIVE")),
        "graph_neighbors depth=2 must not execute WITH RECURSIVE; saw {} statements",
        sqls.len()
    );

    // search_expand depth=2 on superhub must also halt early with CteCap and no WITH RECURSIVE.
    let _ = trace.take();
    let exp = engine.search_expand("superhub_anchor_token", None, 2, Some(view)).unwrap();
    let exp_sqls = trace.take();
    assert!(!exp.complete);
    assert_eq!(exp.truncation_reason, Some(GraphTruncationReasonV1::CteCap));
    assert!(
        !exp_sqls.iter().any(|s| s.contains("WITH RECURSIVE")),
        "search_expand depth=2 must not execute WITH RECURSIVE"
    );

    engine.close().unwrap();
}

// ===========================================================================
// W30-2: `graph.expand` Covering-Index Streaming Keyset Pushdown & Caching
// ===========================================================================

fn current_graph_context() -> GraphReadContextV1 {
    GraphReadContextV1::Current {
        schema_version: 1,
        context: ReadContextV1::new(
            ReadView { valid_as_of: Some(1_750_000_000), ..ReadView::default() },
            SearchFilter::default(),
        )
        .unwrap(),
    }
}

#[test]
fn w30_2_hub_25000_depth1_streaming_pagination_no_work_unit_cliff() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-2-hub25000");
    let engine = open_fast(&path);

    let mut writes = Vec::with_capacity(1 + 25_000 * 2);
    writes.push(node_write("hub", "entity", "hub node"));
    for i in 0..25_000usize {
        let tid = format!("t-{i:05}");
        writes.push(node_write(&tid, "entity", "spoke"));
        writes.push(edge_write_logical(&format!("e-{i:05}"), "hub", &tid, "rel"));
    }
    engine.write(&writes).unwrap();

    // Case A: single edge_kind, Outgoing, 20 pages x 50 targets, max_work_units = 10_000.
    let mut cursor: Option<String> = None;
    let mut seen_ids = Vec::with_capacity(1000);
    for page_idx in 0..20usize {
        let mut req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("hub")] },
            TraversalDirection::Outgoing,
            current_graph_context(),
            1,
            50,
            10_000,
        );
        req.edge_kinds = vec!["rel".into()];
        req.cursor = cursor.clone();
        let res = engine
            .graph_expand(&req)
            .unwrap_or_else(|e| panic!("page {page_idx} failed on hub-25000: {e:?}"));
        assert_eq!(res.targets.len(), 50, "page {page_idx} target count");
        assert_eq!(
            res.work_units, 51,
            "page {page_idx} must stream exactly 51 work units (50 + 1 probe), got {}",
            res.work_units
        );
        assert!(!res.complete);
        assert_eq!(res.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
        assert!(res.next_cursor.is_some());
        for t in &res.targets {
            seen_ids.push(t.logical_id.clone());
        }
        cursor = res.next_cursor;
    }
    let expected: Vec<String> = (0..1000).map(|i| format!("t-{i:05}")).collect();
    assert_eq!(seen_ids, expected);

    // Case C: unconstrained edge_kinds + Both direction on hub-25000 (5 pages x 50).
    let mut cursor_c: Option<String> = None;
    let mut seen_c = Vec::with_capacity(250);
    for page_idx in 0..5usize {
        let mut req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("hub")] },
            TraversalDirection::Both,
            current_graph_context(),
            1,
            50,
            10_000,
        );
        req.cursor = cursor_c.clone();
        let res = engine
            .graph_expand(&req)
            .unwrap_or_else(|e| panic!("unconstrained page {page_idx} failed: {e:?}"));
        assert_eq!(res.targets.len(), 50);
        assert!(
            res.work_units <= 200,
            "page {page_idx} work_units={} should stay tiny",
            res.work_units
        );
        for t in &res.targets {
            seen_c.push(t.logical_id.clone());
        }
        cursor_c = res.next_cursor;
    }
    let expected_c: Vec<String> = (0..250).map(|i| format!("t-{i:05}")).collect();
    assert_eq!(seen_c, expected_c);

    engine.close().unwrap();
}

#[test]
fn w30_2_depth1_streaming_oracle_parity_multiseed_multikind_parallel_predicates_evidence() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-2-oracle");
    let engine = open_fast(&path);

    let source_body = "source doc";
    let digest_hex: String =
        Sha256::digest(source_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("sv:1").unwrap(),
            SourceRevisionId::new("srev:1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest_hex.clone()).unwrap(),
        )
    };
    let pnode = |lid: &str, rev: &str, kind: &str, body: &str| {
        PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some(lid.into()),
            kind: kind.into(),
            body: body.into(),
            source_id: SourceId::new("src:w30").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: derived(rev),
            properties: None,
        })
    };
    let pedge = |lid: &str, rev: &str, from: &str, to: &str, kind: &str, weight: i64| {
        let mut props = PropertyMap::new();
        props.insert("weight".into(), PropertyValue::Int(weight));
        PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
            logical_id: Some(lid.into()),
            kind: kind.into(),
            from: from.into(),
            to: to.into(),
            source_id: SourceId::new("src:w30").unwrap(),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            provenance: derived(rev),
            properties: Some(props),
        })
    };

    // Register source node first so provenance is valid for include_evidence!
    let src_node = PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        logical_id: Some("source_doc".into()),
        kind: "source".into(),
        body: source_body.into(),
        source_id: SourceId::new("src:w30").unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("srev:1").unwrap(),
            SourceVersionId::new("sv:1").unwrap(),
        ),
        properties: None,
    });

    engine
        .write(&[
            src_node,
            pnode("s0", "rev:s0", "entity", "seed 0"),
            pnode("s1", "rev:s1", "entity", "seed 1"),
            pnode("t_a", "rev:ta", "entity", "target a"),
            pnode("t_b", "rev:tb", "entity", "target b"),
            pnode("t_c", "rev:tc", "entity", "target c"),
            pnode("t_d", "rev:td", "other", "target d filtered out"),
            // Self-loop & seed-to-seed (must be excluded by all_seed_ids)
            pedge("e_self", "rev:e_self", "s0", "s0", "a", 10),
            pedge("e_s0_s1", "rev:e_s0_s1", "s0", "s1", "a", 10),
            // Parallel edges on (s0, a, t_a): e_p2 written first, e_p1 second -> e_p1 MUST win (logical_id min)!
            pedge("e_p2", "rev:e_p2", "s0", "t_a", "a", 10),
            pedge("e_p1", "rev:e_p1", "s0", "t_a", "a", 10),
            // Earlier kind "a" to t_b fails inline predicate weight>=5; later kind "b" passes!
            pedge("e_tb_fail", "rev:e_tb_fail", "s0", "t_b", "a", 1),
            pedge("e_tb_pass", "rev:e_tb_pass", "s0", "t_b", "b", 10),
            // Duplicate target t_a reachable via later kind "c" and incoming and s1 -> must NOT re-emit!
            pedge("e_ta_c", "rev:e_ta_c", "s0", "t_a", "c", 10),
            pedge("e_ta_in", "rev:e_ta_in", "t_a", "s0", "a", 10),
            pedge("e_s1_ta", "rev:e_s1_ta", "s1", "t_a", "a", 10),
            // Target t_c reachable via s0 Incoming and s1 Outgoing -> s0 Incoming must win!
            pedge("e_tc_in", "rev:e_tc_in", "t_c", "s0", "b", 10),
            pedge("e_s1_tc", "rev:e_s1_tc", "s1", "t_c", "a", 10),
            // Target t_d filtered by target_kinds = ["entity"]
            pedge("e_td", "rev:e_td", "s0", "t_d", "a", 10),
        ])
        .unwrap();

    let ctx = ReadContextV1::new(
        ReadView { valid_as_of: Some(1_750_000_000), ..ReadView::default() },
        SearchFilter::default(),
    )
    .unwrap();
    let frozen = engine.freeze_read_context(&ctx).unwrap();

    let make_req = |limit: u32, cursor: Option<String>, kinds: Vec<String>| {
        let mut req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("s0"), IdSpace::logical("s1")],
            },
            TraversalDirection::Both,
            GraphReadContextV1::Frozen { schema_version: 1, context: frozen.clone() },
            1,
            limit,
            10_000,
        );
        req.edge_kinds = kinds;
        req.target_kinds = vec!["entity".into()];
        req.edge_predicates = vec![PropertyPredicate::Compare {
            key: "weight".into(),
            op: PropertyComparisonOp::Gte,
            value: PropertyValue::Int(5),
        }];
        req.include_evidence = true;
        req.cursor = cursor;
        req
    };

    for edge_kinds in [vec![], vec!["c".into(), "a".into(), "b".into()]] {
        // Full single-page result as ground truth (and verified against hand-computed oracle).
        let full = engine.graph_expand(&make_req(50, None, edge_kinds.clone())).unwrap();
        assert!(full.complete);
        let full_summary: Vec<(String, u32, TraversalDirection, String)> = full
            .targets
            .iter()
            .map(|t| {
                (
                    t.logical_id.clone(),
                    t.origin.seed_ordinal,
                    t.origin.terminal_direction,
                    t.origin.terminal_edge_kind.clone(),
                )
            })
            .collect();
        assert_eq!(
            full_summary,
            vec![
                ("t_a".into(), 0, TraversalDirection::Outgoing, "a".into()),
                ("t_b".into(), 0, TraversalDirection::Outgoing, "b".into()),
                ("t_c".into(), 0, TraversalDirection::Incoming, "b".into()),
            ]
        );
        // Verify parallel edge winner on t_a is e_p1 (rev:e_p1), NOT e_p2!
        let ev_full = full.evidence.as_ref().expect("evidence sidecar");
        assert_eq!(ev_full.entries[0].terminal_edge_artifact_revision_id.as_str(), "rev:e_p1");

        // Now paginate at limit = 1 and assert 100% bit-identical targets + evidence resolution!
        let mut paged_summary = Vec::new();
        let mut paged_edge_revs = Vec::new();
        let mut cursor = None;
        loop {
            let page = engine.graph_expand(&make_req(1, cursor, edge_kinds.clone())).unwrap();
            let ev = page.evidence.as_ref().expect("paged evidence");
            for (t, entry) in page.targets.iter().zip(ev.entries.iter()) {
                paged_summary.push((
                    t.logical_id.clone(),
                    t.origin.seed_ordinal,
                    t.origin.terminal_direction,
                    t.origin.terminal_edge_kind.clone(),
                ));
                paged_edge_revs.push(entry.terminal_edge_artifact_revision_id.as_str().to_string());
                let resolved = engine
                    .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                        schema_version: 1,
                        context: frozen.clone(),
                        evidence_ref: entry.terminal_edge_evidence_ref.clone(),
                    })
                    .unwrap();
                assert_eq!(
                    resolved.artifact_revision_id.as_str(),
                    entry.terminal_edge_artifact_revision_id.as_str()
                );
            }
            if page.complete {
                assert!(page.next_cursor.is_none());
                break;
            }
            cursor = page.next_cursor;
            assert!(cursor.is_some());
        }
        assert_eq!(paged_summary, full_summary);
        assert_eq!(paged_edge_revs, vec!["rev:e_p1", "rev:e_tb_pass", "rev:e_tc_in"]);
    }

    engine.close().unwrap();
}

#[test]
fn w30_2_multiseed_multihop_fallback_pagination_zero_duplicates() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-2-multihop");
    let engine = open_fast(&path);

    engine
        .write(&[
            node_write("s0", "entity", "s0"),
            node_write("s1", "entity", "s1"),
            node_write("m0", "entity", "m0"),
            node_write("m1", "entity", "m1"),
            node_write("shared", "entity", "shared"),
            node_write("only0", "entity", "only0"),
            node_write("only1", "entity", "only1"),
            edge_write("s0", "m0", "rel"),
            edge_write("s1", "m1", "rel"),
            edge_write("m0", "shared", "rel"),
            edge_write("m0", "only0", "rel"),
            edge_write("m1", "shared", "rel"),
            edge_write("m1", "only1", "rel"),
        ])
        .unwrap();

    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let mut req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("s0"), IdSpace::logical("s1")],
            },
            TraversalDirection::Outgoing,
            current_graph_context(),
            2,
            1,
            10_000,
        );
        req.cursor = cursor;
        let page = engine.graph_expand(&req).unwrap();
        for t in &page.targets {
            seen.push(t.logical_id.clone());
        }
        if page.complete {
            break;
        }
        cursor = page.next_cursor;
    }
    let unique: std::collections::HashSet<&String> = seen.iter().collect();
    assert_eq!(
        seen.len(),
        unique.len(),
        "multi-seed multi-hop pagination emitted duplicate: {seen:?}"
    );
    assert_eq!(seen.len(), 5);
    engine.close().unwrap();
}

#[test]
fn w30_2_streaming_d1_and_as_of_eqp_true_4col_seeks_zero_temp_btree_pre_and_post_analyze() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-2-eqp");
    {
        let engine = open_fast(&path);
        let mut writes = vec![node_write("fixture", "entity", "seed")];
        for i in 0..40 {
            let tid = format!("t-{i:03}");
            writes.push(node_write(&tid, "entity", "target"));
            writes.push(edge_write_logical(&format!("e-{i:03}"), "fixture", &tid, "rel"));
        }
        engine.write(&writes).unwrap();
        engine.write(&[edge_write_logical("e-000", "fixture", "t-001", "rel")]).unwrap();
        engine.close().unwrap();
    }

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let engine = open_fast(&path);

        // Case A/B: kind = ? AND target > ? (true 4-column B-tree seek, zero temp B-tree).
        for (req_dir, arm_dir, expected_idx, expected_col) in [
            (
                TraversalDirection::Outgoing,
                TraversalDirection::Outgoing,
                "canonical_edges_scope_from_active_idx",
                "to_id>?",
            ),
            (
                TraversalDirection::Incoming,
                TraversalDirection::Incoming,
                "canonical_edges_scope_to_active_idx",
                "from_id>?",
            ),
            (
                TraversalDirection::Both,
                TraversalDirection::Incoming,
                "canonical_edges_scope_to_active_idx",
                "from_id>?",
            ),
        ] {
            let plan = engine
                .explain_graph_expand_streaming_d1_for_test(
                    req_dir,
                    arm_dir,
                    Some("rel"),
                    Some("t-010"),
                    None,
                )
                .unwrap();
            let joined = plan.join("\n");
            assert!(
                plan.iter().any(|l| l.contains(expected_idx) && l.contains("kind=?") && l.contains(expected_col)),
                "{phase} streaming 4-col seek ({req_dir:?}/{arm_dir:?}) must use {expected_idx} with kind=? AND {expected_col}:\n{joined}"
            );
            assert!(
                !plan.iter().any(|l| l.contains("USE TEMP B-TREE FOR ORDER BY")),
                "{phase} streaming 4-col seek ({req_dir:?}/{arm_dir:?}) must have zero temp B-tree:\n{joined}"
            );

            // Case C step 2: kind > ? ORDER BY kind, target (zero temp B-tree).
            let plan_gt = engine
                .explain_graph_expand_streaming_d1_for_test(
                    req_dir,
                    arm_dir,
                    None,
                    None,
                    Some("rel"),
                )
                .unwrap();
            let joined_gt = plan_gt.join("\n");
            assert!(
                plan_gt.iter().any(|l| l.contains(expected_idx) && l.contains("kind>?")),
                "{phase} streaming kind>? ({req_dir:?}/{arm_dir:?}) must seek {expected_idx} with kind>?:\n{joined_gt}"
            );
            assert!(
                !plan_gt.iter().any(|l| l.contains("USE TEMP B-TREE FOR ORDER BY")),
                "{phase} streaming kind>? ({req_dir:?}/{arm_dir:?}) must have zero temp B-tree:\n{joined_gt}"
            );

            // Unconstrained ORDER BY kind, target (zero temp B-tree).
            let plan_any = engine
                .explain_graph_expand_streaming_d1_for_test(req_dir, arm_dir, None, None, None)
                .unwrap();
            let joined_any = plan_any.join("\n");
            assert!(
                plan_any.iter().any(|l| l.contains(expected_idx)),
                "{phase} streaming Any ({req_dir:?}/{arm_dir:?}) must seek {expected_idx}:\n{joined_any}"
            );
            assert!(
                !plan_any.iter().any(|l| l.contains("USE TEMP B-TREE FOR ORDER BY")),
                "{phase} streaming Any ({req_dir:?}/{arm_dir:?}) must have zero temp B-tree:\n{joined_any}"
            );
        }

        // AsOf active + superseded arms locked via INDEXED BY (zero SCAN canonical_edges).
        let as_of_plan = engine
            .explain_graph_expand_as_of_with_kinds_for_test(
                TraversalDirection::Both,
                &[],
                10,
                false,
            )
            .unwrap();
        let joined_as_of = as_of_plan.join("\n");
        assert!(
            !as_of_plan.iter().any(|l| l.contains("SCAN canonical_edges")),
            "{phase} AsOf must not SCAN canonical_edges:\n{joined_as_of}"
        );
        for idx in [
            "canonical_edges_scope_from_active_idx",
            "canonical_edges_scope_from_sup_kind_idx",
            "canonical_edges_scope_to_active_idx",
            "canonical_edges_scope_to_sup_kind_idx",
        ] {
            assert!(
                as_of_plan.iter().any(|l| l.contains(idx)),
                "{phase} AsOf must seek {idx}:\n{joined_as_of}"
            );
        }
        engine.close().unwrap();
    }
}

// ===========================================================================
// W30-3: Bounded `search(use_graph_arm = true)` (`search/graph_arm.rs`)
// ===========================================================================

#[test]
fn w30_3_graph_arm_hub_bounded_per_arm_limit_and_indexed_by_with_and_without_predicates() {
    let _guard = lock_trace();
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-3-graph-arm");
    let engine = open_fast(&path);

    let mut writes = vec![node_write("anchor", "entity", "unique_w30_3_anchor_query")];
    for i in 0..400usize {
        let tid = format!("spoke-{i:04}");
        writes.push(node_write(&tid, "entity", &format!("spoke body {i}")));
        let mut props = PropertyMap::new();
        props.insert("weight".into(), PropertyValue::Int(if i < 80 { 10 } else { 1 }));
        writes.push(PreparedWrite::Edge {
            logical_id: Some(format!("edge-{i:04}")),
            kind: "rel".into(),
            from: "anchor".into(),
            to: tid,
            source_id: SourceId::new("test:slice30").unwrap(),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();
    engine.drain(30_000).unwrap();

    // 1. Without graph_edge_predicates: must use per-arm LIMIT 64 + INDEXED BY and return actual spoke-* neighbors.
    let view = ReadView::default();
    let opts_plain = GraphArmOptions::default();
    let trace = SqlTraceGuard::start();
    let res1 = engine
        .search_reranked_view_with_graph_options(
            "unique_w30_3_anchor_query",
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
        .unwrap();
    let sqls_plain = trace.take();
    let res2 = engine
        .search_reranked_view_with_graph_options(
            "unique_w30_3_anchor_query",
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
        .unwrap();
    assert!(!res1.results.is_empty());
    let plain_spokes: Vec<&str> = res1
        .results
        .iter()
        .map(|h| h.id.value.as_str())
        .filter(|id| id.starts_with("spoke-"))
        .collect();
    assert!(
        !plain_spokes.is_empty(),
        "plain GraphArm search must return actual spoke-* neighbor hits: {:#?}",
        res1.results
    );
    let ids1: Vec<u64> = res1.results.iter().map(|h| h.write_cursor).collect();
    let ids2: Vec<u64> = res2.results.iter().map(|h| h.write_cursor).collect();
    assert_eq!(ids1, ids2, "graph_arm output must be strictly deterministic");
    assert!(
        sqls_plain.iter().any(|s| {
            s.contains("INDEXED BY canonical_edges_scope_from_active_idx") && s.contains("LIMIT 64")
        }),
        "Phase-2 graph_arm without edge predicates must lock INDEXED BY + per-arm LIMIT 64"
    );

    // 2. With graph_edge_predicates (`weight >= 5`, 80 matching spokes > MAX_NEIGHBORS_PER_HOP = 64):
    //    must use per-arm LIMIT 256 + INDEXED BY, return actual matching spoke-* hits, exclude all
    //    non-matching `weight = 1` spokes (`>= 80`), and cap returned neighbors at `<= 64`.
    let mut opts_pred = GraphArmOptions::default();
    opts_pred.graph_edge_predicates = vec![PropertyPredicate::Compare {
        key: "weight".into(),
        op: PropertyComparisonOp::Gte,
        value: PropertyValue::Int(5),
    }];
    let _ = trace.take();
    let res_p1 = engine
        .search_reranked_view_with_graph_options(
            "unique_w30_3_anchor_query",
            None,
            0,
            true,
            0.5,
            100,
            false,
            &view,
            100,
            None,
            &opts_pred,
        )
        .unwrap();
    let sqls_pred = trace.take();
    let res_p2 = engine
        .search_reranked_view_with_graph_options(
            "unique_w30_3_anchor_query",
            None,
            0,
            true,
            0.5,
            100,
            false,
            &view,
            100,
            None,
            &opts_pred,
        )
        .unwrap();
    let pred_spokes: Vec<&str> = res_p1
        .results
        .iter()
        .map(|h| h.id.value.as_str())
        .filter(|id| id.starts_with("spoke-"))
        .collect();
    assert!(
        !pred_spokes.is_empty(),
        "predicate GraphArm search must return actual spoke-* neighbor hits: {:#?}",
        res_p1.results
    );
    assert!(
        pred_spokes.len() <= 64,
        "MAX_NEIGHBORS_PER_HOP = 64 must cap 80 passing predicate edges, got {}",
        pred_spokes.len()
    );
    for spoke_id in &pred_spokes {
        let idx: usize = spoke_id
            .strip_prefix("spoke-")
            .expect("spoke prefix")
            .parse()
            .expect("numeric spoke suffix");
        assert!(
            idx < 80,
            "non-matching weight=1 spoke {spoke_id} leaked past graph_edge_predicates!"
        );
    }
    assert_eq!(
        res_p1.results.iter().map(|h| h.write_cursor).collect::<Vec<_>>(),
        res_p2.results.iter().map(|h| h.write_cursor).collect::<Vec<_>>(),
    );
    assert!(
        sqls_pred.iter().any(|s| {
            s.contains("INDEXED BY canonical_edges_scope_from_active_idx")
                && s.contains("LIMIT 256")
        }),
        "Phase-2 graph_arm with edge predicates must lock INDEXED BY + per-arm LIMIT 256"
    );

    engine.close().unwrap();
}

#[test]
fn w30_3_graph_arm_eqp_pre_and_post_analyze_active_and_superseded() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-3-eqp");
    {
        let engine = open_fast(&path);
        let mut writes = vec![node_write("fixture", "entity", "anchor")];
        for i in 0..30 {
            let tid = format!("t-{i:03}");
            writes.push(node_write(&tid, "entity", "target"));
            writes.push(edge_write_logical(&format!("e-{i:03}"), "fixture", &tid, "supports"));
        }
        engine.write(&writes).unwrap();
        engine.write(&[edge_write_logical("e-000", "fixture", "t-001", "supports")]).unwrap();
        engine.close().unwrap();
    }

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let engine = open_fast(&path);
        for include_superseded in [false, true] {
            for has_preds in [false, true] {
                for kinds in [vec![], vec!["supports".to_string()]] {
                    let plan = engine
                        .explain_graph_arm_phase2_options_for_test(
                            &kinds,
                            include_superseded,
                            has_preds,
                        )
                        .unwrap();
                    let joined = plan.join("\n");
                    assert!(
                        !plan.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
                        "{phase} graph_arm(sup={include_superseded}, preds={has_preds}, kinds={kinds:?}) must not SCAN canonical_edges:\n{joined}"
                    );
                    assert!(plan
                        .iter()
                        .any(|l| l.contains("canonical_edges_scope_from_active_idx")));
                    assert!(plan.iter().any(|l| l.contains("canonical_edges_scope_to_active_idx")));
                    if include_superseded {
                        assert!(plan
                            .iter()
                            .any(|l| l.contains("canonical_edges_scope_from_sup_kind_idx")));
                        assert!(plan
                            .iter()
                            .any(|l| l.contains("canonical_edges_scope_to_sup_kind_idx")));
                    }
                }
            }
        }
        engine.close().unwrap();
    }
}

// ===========================================================================
// W30-4a: `pending_edge_projection_from_where`, `doctor` `DependencyChain`
//         `sp = 2/3`, and `Engine::check_integrity(full = true)` (FIRST per Gate 1 #4)
// ===========================================================================

#[test]
fn w30_4a_doctor_dependency_chain_sp2_sp3_and_check_integrity_full_detect_all_provenance_corruption(
) {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4a-provenance");
    let engine = open_fast(&path);

    let source_body = "canonical provenance source body";
    let digest_hex: String =
        Sha256::digest(source_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("sv-w30").unwrap(),
            SourceRevisionId::new("sr-w30").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest_hex.clone()).unwrap(),
        )
    };
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("src-node".into()),
                kind: "document".into(),
                body: source_body.into(),
                source_id: SourceId::new("src:w30-4a").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("sr-w30").unwrap(),
                    SourceVersionId::new("sv-w30").unwrap(),
                ),
                properties: None,
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("derived-node".into()),
                kind: "claim".into(),
                body: "derived claim".into(),
                source_id: SourceId::new("src:w30-4a").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: derived("dr-node-1"),
                properties: None,
            }),
            PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                logical_id: Some("derived-edge".into()),
                kind: "supports".into(),
                from: "src-node".into(),
                to: "derived-node".into(),
                source_id: SourceId::new("src:w30-4a").unwrap(),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                provenance: derived("dr-edge-1"),
                properties: None,
            }),
        ])
        .unwrap();

    // Clean baseline: both doctor DependencyChain and check_integrity(full=true) are clean.
    let clean_dpi = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::DependencyChain],
                10_000,
                100,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(clean_dpi.findings.is_empty(), "clean store must have 0 findings: {clean_dpi:#?}");
    let clean_ci =
        engine.check_integrity(fathomdb_engine::CheckIntegrityOpts { full: true }).unwrap();
    assert!(matches!(clean_ci.semantic, Section::Clean), "clean store check_integrity(full=true)");

    // 1. Delete the provenanced canonical edge (no _fathomdb_source_dependencies row!) -> sp=3 & check_integrity(full=true) MUST catch it!
    engine.execute_for_test("DELETE FROM canonical_edges WHERE logical_id='derived-edge'").unwrap();
    let dpi_edge = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::DependencyChain],
                10_000,
                100,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        dpi_edge
            .findings
            .iter()
            .any(|f| f.code == DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing
                && f.artifact_revision_ids.iter().any(|r| r == "dr-edge-1")),
        "doctor DependencyChain sp=3 must detect missing canonical edge owner: {dpi_edge:#?}"
    );
    let ci_edge =
        engine.check_integrity(fathomdb_engine::CheckIntegrityOpts { full: true }).unwrap();
    let Section::Findings(sem_findings) = &ci_edge.semantic else {
        panic!("check_integrity(full=true) must detect missing canonical edge provenance owner");
    };
    assert!(
        sem_findings.iter().any(|f| f.code == "E_CORRUPT_PROVENANCE_INTEGRITY"),
        "expected E_CORRUPT_PROVENANCE_INTEGRITY in {sem_findings:#?}"
    );

    // 2. Inject an orphan _fathomdb_source_links row at rowid = i64::MIN (testing full signed rowid domain!).
    engine
        .execute_for_test(
            "INSERT INTO _fathomdb_source_links(\
               rowid, schema_version, scope, artifact_revision_id, source_id, source_version_id,\
               source_revision_id, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest\
             ) VALUES (\
               -9223372036854775808, 1, '', 'orphan-link-min-rowid', 'src:w30-4a', 'sv-w30',\
               'missing-source-rev', 'whole_body', NULL, NULL, 'sha256',\
               '0000000000000000000000000000000000000000000000000000000000000000'\
             )",
        )
        .unwrap();

    // Unbounded vs max_work_units = 1 resumable pagination across sp = 0 -> 1 -> 2 -> 3 MUST match!
    let unbounded_req = DataPlaneIntegrityRequestV1::new(
        vec![DataPlaneIntegrityCheckV1::DependencyChain],
        10_000,
        100,
    )
    .unwrap();
    let unbounded_res = engine.check_data_plane_integrity(unbounded_req).unwrap();
    assert!(
        unbounded_res.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::DependencySourceLinkMismatch
                && f.artifact_revision_ids.iter().any(|r| r == "orphan-link-min-rowid")
        }),
        "doctor DependencyChain sp=2 must detect orphan link at rowid=i64::MIN: {unbounded_res:#?}"
    );

    let mut stepped_findings = Vec::new();
    let mut cursor: Option<String> = None;
    let mut total_checked = 0u32;
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::DependencyChain],
            1,
            100,
        )
        .unwrap();
        req.resume_cursor = cursor;
        let step = engine.check_data_plane_integrity(req).unwrap();
        total_checked += step.checked_count;
        stepped_findings.extend(step.findings);
        if step.complete {
            break;
        }
        cursor = step.next_cursor;
        assert!(cursor.is_some());
    }
    assert_eq!(total_checked, unbounded_res.checked_count);
    assert_eq!(stepped_findings.len(), unbounded_res.findings.len());
    let stepped_codes: Vec<_> = stepped_findings.iter().map(|f| f.code).collect();
    let unbounded_codes: Vec<_> = unbounded_res.findings.iter().map(|f| f.code).collect();
    assert_eq!(stepped_codes, unbounded_codes);

    engine.close().unwrap();
}

#[test]
fn w30_4a_pending_edge_projection_eqp_pre_and_post_analyze_uses_body_index_zero_temp_btree() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4a-edge-proj-eqp");
    {
        let engine = open_fast(&path);
        let mut writes = vec![node_write("a", "entity", "a"), node_write("b", "entity", "b")];
        for i in 0..200 {
            writes.push(edge_write("a", "b", &format!("bodyless-{i}")));
        }
        // Write 3 body-bearing edges to register `edge_fact` and populate `write_cursor_body_idx`.
        for i in 0..3 {
            writes.push(PreparedWrite::Edge {
                logical_id: Some(format!("body-edge-{i}")),
                kind: "rel".into(),
                from: "a".into(),
                to: "b".into(),
                source_id: SourceId::new("test:slice30").unwrap(),
                body: Some(format!("edge body text {i}")),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            });
        }
        engine.write(&writes).unwrap();
        engine.close().unwrap();
    }

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let engine = open_fast(&path);
        let (cand_plan, sched_plan) = engine.explain_pending_edge_projection_for_test().unwrap();
        for (label, plan) in [("candidate_page_sql", cand_plan), ("scheduler_scan_sql", sched_plan)]
        {
            let joined = plan.join("\n");
            let parsed: Vec<(i64, i64, &str)> = plan
                .iter()
                .map(|line| {
                    let mut parts = line.splitn(3, '|');
                    (
                        parts.next().unwrap().parse::<i64>().unwrap(),
                        parts.next().unwrap().parse::<i64>().unwrap(),
                        parts.next().unwrap(),
                    )
                })
                .collect();
            let edge_arm_parent = parsed
                .iter()
                .find(|(_, _, detail)| detail.contains("canonical_edges_write_cursor_body_idx"))
                .map(|(_, parent, _)| *parent)
                .unwrap_or_else(|| {
                    panic!(
                        "{phase} {label} must seek canonical_edges_write_cursor_body_idx:\n{joined}"
                    )
                });
            assert!(
                !parsed
                    .iter()
                    .any(|(_, _, d)| d.contains("SCAN ce") || d.contains("SCAN canonical_edges")),
                "{phase} {label} must not SCAN canonical_edges:\n{joined}"
            );
            // Collect `edge_arm_parent` and all its descendant EQP node IDs so we genuinely verify
            // the inner edge arm has zero `USE TEMP B-TREE FOR ORDER BY` (outer UNION ALL merge
            // sort at parent=0 is allowed).
            let mut edge_subtree = std::collections::HashSet::from([edge_arm_parent]);
            loop {
                let before = edge_subtree.len();
                for &(id, parent, _) in &parsed {
                    if edge_subtree.contains(&parent) {
                        edge_subtree.insert(id);
                    }
                }
                if edge_subtree.len() == before {
                    break;
                }
            }
            assert!(
                !parsed.iter().any(|(_, parent, d)| {
                    edge_subtree.contains(parent) && d.contains("USE TEMP B-TREE FOR ORDER BY")
                }),
                "{phase} {label} edge arm (parent={edge_arm_parent}) must not use temp B-tree:\n{joined}"
            );
        }
        engine.close().unwrap();
    }
}

#[test]
fn w30_4a_dependency_chain_sp2_sp3_min_rowid_and_corrupt_dynamic_sqlite_types() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4a-min-rowid-dynamic-types");
    let engine = open_fast(&path);
    seed_provenanced_fixture(&engine);

    // 1. Insert missing-owner `_fathomdb_artifact_revisions` row at `rowid = i64::MIN` (`sp = 3`)
    //    AND corrupt dynamic SQLite types in both `_fathomdb_source_links` (`sp = 2`) and
    //    `_fathomdb_artifact_revisions` (`sp = 3`) via `PRAGMA ignore_check_constraints = ON`.
    {
        let ext = Connection::open(&path).unwrap();
        ext.execute_batch(
            "PRAGMA ignore_check_constraints = ON;\
             INSERT INTO _fathomdb_artifact_revisions(\
               rowid, schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness, scope\
             ) VALUES (\
               -9223372036854775808, 1, 'min-rowid-missing-edge', 'edge', 999999, 'derived_semantic', 'complete', ''\
             );\
             INSERT INTO _fathomdb_artifact_revisions(\
               schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness, scope\
             ) VALUES (\
               1, X'deadbeef', 12345, 'not-an-int', 'derived_semantic', 'complete', ''\
             );\
             INSERT INTO _fathomdb_source_links(\
               schema_version, scope, artifact_revision_id, source_id, source_version_id,\
               source_revision_id, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest\
             ) VALUES (\
               1, '', X'cafe', 'src:w30-4a', 'sv-sr-1', 987654, 'whole_body', NULL, NULL, 'sha256',\
               '0000000000000000000000000000000000000000000000000000000000000000'\
             );\
             UPDATE _fathomdb_artifact_revisions SET artifact_role = 'corrupt_role' WHERE revision_id = 'dr-node-1';",
        )
        .unwrap();
    }

    // Unbounded DependencyChain must detect:
    // - `sp = 3` at `rowid = i64::MIN` (`min-rowid-missing-edge`)
    // - `sp = 3` corrupt dynamic types row (no Storage error / panic!)
    // - `sp = 2` corrupt dynamic types row (`DependencySourceLinkMismatch`)
    let unbounded = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::DependencyChain],
                10_000,
                100,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(unbounded.complete);
    assert!(
        unbounded.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing
                && f.artifact_revision_ids.iter().any(|r| r == "min-rowid-missing-edge")
        }),
        "sp = 3 must detect missing owner at rowid = i64::MIN: {unbounded:#?}"
    );
    assert!(
        unbounded.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::DependencySourceLinkMismatch
        }),
        "sp = 2 must classify corrupt dynamic types as DependencySourceLinkMismatch: {unbounded:#?}"
    );

    // Resumable `max_work_units = 1` across sp = 0 -> 1 -> 2 -> 3 MUST match unbounded!
    let mut stepped = Vec::new();
    let mut cursor = None;
    let mut total_checked = 0u32;
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::DependencyChain],
            1,
            100,
        )
        .unwrap();
        req.resume_cursor = cursor;
        let step = engine.check_data_plane_integrity(req).unwrap();
        total_checked += step.checked_count;
        stepped.extend(step.findings);
        if step.complete {
            break;
        }
        cursor = step.next_cursor;
        assert!(cursor.is_some());
    }
    assert_eq!(total_checked, unbounded.checked_count);
    assert_eq!(
        stepped.iter().map(|f| f.code).collect::<Vec<_>>(),
        unbounded.findings.iter().map(|f| f.code).collect::<Vec<_>>()
    );

    // P2-3: `check_integrity(full = true)` MUST classify schema-bypassed `NULL` `artifact_role`
    // in Arm 1 via `COALESCE(..., 1)` as `E_CORRUPT_PROVENANCE_INTEGRITY` (never SQL NULL error!).
    let ci = engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
    let Section::Findings(sem) = &ci.semantic else {
        panic!("check_integrity(full=true) must report findings for NULL artifact_role & missing owners");
    };
    assert!(
        sem.iter().any(|f| {
            f.code == "E_CORRUPT_PROVENANCE_INTEGRITY"
                && matches!(
                    f.locator,
                    fathomdb_engine::CorruptionLocator::TableRow {
                        table: "_fathomdb_source_dependencies",
                        ..
                    }
                )
        }),
        "Arm 1 COALESCE(..., 1) must flag NULL artifact_role in _fathomdb_source_dependencies: {sem:#?}"
    );
    engine.close().unwrap();
}

// ===========================================================================
// W30-4b: Gate 1 Ruling #4 Zero-Blind-Window Watermarked `status()` Suite
//         (EQP + Happy Paths + ALL 12 Mandatory Failure Modes + E2E)
// ===========================================================================

#[derive(Clone, Debug)]
struct FixedW30Embedder;

impl Embedder for FixedW30Embedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice30-w30-4b-test", "v1", 8)
    }

    fn embed(&self, _text: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0])
    }
}

fn w30_vector_spec() -> ProjectionSpec {
    ProjectionSpec {
        name: "memory".into(),
        roles: [ProjectionRole::Searchable].into_iter().collect(),
        fts: Some(ProjectionFts { tokenizer: None }),
        vector: Some(ProjectionVector { embedder: None, dense_readiness: None, kinds: None }),
        source: None,
        entity_class: PropertyEntityClass::Node,
    }
}

fn open_with_fixed_embedder(path: &std::path::Path) -> Engine {
    Engine::open_with_embedder_for_test(path, Arc::new(FixedW30Embedder))
        .expect("open with fixed embedder")
        .engine
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn canonical_prov_node(lid: &str, rev: &str, body: &str, src: &str) -> ProvenancedNodeV1 {
    ProvenancedNodeV1 {
        logical_id: Some(lid.into()),
        kind: "document".into(),
        body: body.into(),
        source_id: SourceId::new(src).unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new(format!("sv-{rev}")).unwrap(),
        ),
        properties: None,
    }
}

fn derived_prov_node(
    lid: &str,
    rev: &str,
    src_rev: &str,
    src_body: &str,
    src: &str,
) -> ProvenancedNodeV1 {
    ProvenancedNodeV1 {
        logical_id: Some(lid.into()),
        kind: "claim".into(),
        body: format!("derived body for {lid}"),
        source_id: SourceId::new(src).unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new(format!("sv-{src_rev}")).unwrap(),
            SourceRevisionId::new(src_rev).unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(sha256_hex(src_body)).unwrap(),
        ),
        properties: None,
    }
}

fn derived_prov_edge(
    lid: &str,
    from: &str,
    to: &str,
    rev: &str,
    src_rev: &str,
    src_body: &str,
    src: &str,
) -> ProvenancedEdgeV1 {
    ProvenancedEdgeV1 {
        logical_id: Some(lid.into()),
        kind: "supports".into(),
        from: from.into(),
        to: to.into(),
        source_id: SourceId::new(src).unwrap(),
        body: None,
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new(format!("sv-{src_rev}")).unwrap(),
            SourceRevisionId::new(src_rev).unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(sha256_hex(src_body)).unwrap(),
        ),
        properties: None,
    }
}

fn assert_projection_gen_corrupt<T: std::fmt::Debug>(res: Result<T, EngineError>, ctx: &str) {
    match res {
        Err(EngineError::ProjectionGeneration(ref e))
            if e.reason == ProjectionGenerationErrorReason::ProjectionGenerationCorrupt => {}
        other => panic!("{ctx}: expected ProjectionGenerationCorrupt, got {other:?}"),
    }
}

fn seed_provenanced_fixture(engine: &Engine) {
    let body = "aurora canonical telemetry source text";
    engine
        .actuate(
            ActuationBatchV1::new(
                "seed-prov-fixture",
                vec![
                    ActuationOperationV1::PutCanonicalNode(canonical_prov_node(
                        "src-1",
                        "sr-1",
                        body,
                        "src:w30-4b",
                    )),
                    ActuationOperationV1::PutDerivedNode(derived_prov_node(
                        "der-node-1",
                        "dr-node-1",
                        "sr-1",
                        body,
                        "src:w30-4b",
                    )),
                    ActuationOperationV1::PutDerivedEdge(derived_prov_edge(
                        "der-edge-1",
                        "src-1",
                        "der-node-1",
                        "dr-edge-1",
                        "sr-1",
                        body,
                        "src:w30-4b",
                    )),
                    ActuationOperationV1::RegisterSourceDependency(
                        SourceDependencyRegistrationV1::new("dep-1", "sr-1", "dr-node-1").unwrap(),
                    ),
                ],
            )
            .unwrap(),
        )
        .unwrap();
}

#[test]
fn w30_4b_incremental_provenance_eqp_pre_and_post_analyze_uses_integer_primary_key_seek() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4b-eqp");
    {
        let engine = open_fast(&path);
        let body = "aurora canonical telemetry source text";
        let mut ops = vec![ActuationOperationV1::PutCanonicalNode(canonical_prov_node(
            "src-eqp",
            "sr-eqp",
            body,
            "src:w30-4b-eqp",
        ))];
        for i in 0..25 {
            let dr = format!("dr-eqp-{i:02}");
            ops.push(ActuationOperationV1::PutDerivedNode(derived_prov_node(
                &format!("der-eqp-{i:02}"),
                &dr,
                "sr-eqp",
                body,
                "src:w30-4b-eqp",
            )));
            ops.push(ActuationOperationV1::RegisterSourceDependency(
                SourceDependencyRegistrationV1::new(format!("dep-eqp-{i:02}"), "sr-eqp", dr)
                    .unwrap(),
            ));
        }
        engine.actuate(ActuationBatchV1::new("seed-eqp-25", ops).unwrap()).unwrap();
        engine.close().unwrap();
    }
    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let engine = open_fast(&path);
        let plans = engine.explain_incremental_provenance_queries_for_test().unwrap();
        assert_eq!(plans.len(), 3);
        for (label, lines) in plans {
            let joined = lines.join("\n");
            assert!(
                lines.iter().any(|l| l.contains("USING INTEGER PRIMARY KEY (rowid>?)")),
                "{phase} {label} must use INTEGER PRIMARY KEY (rowid>?) seek:\n{joined}"
            );
        }
        engine.close().unwrap();
    }
}

#[test]
fn w30_4b_watermarked_status_happy_paths_write_actuate_and_background_worker() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4b-happy");
    let engine = open_with_fixed_embedder(&path);
    engine.configure_projections(&[w30_vector_spec()], &[]).unwrap();
    engine
        .write(&[PreparedWrite::AdminSchema {
            name: "checkpoints".into(),
            kind: "latest_state".into(),
            schema_json: r#"{"type":"object"}"#.into(),
            retention_json: "{}".into(),
        }])
        .unwrap();
    seed_provenanced_fixture(&engine);
    engine.drain(30_000).unwrap();

    // 1. Cold open: first status() MUST run full scan.
    let s0 = engine.read_projection_generation_status().unwrap();
    assert_eq!(engine.provenance_full_scan_count(), 1);
    assert_eq!(engine.provenance_incremental_scan_count(), 0);

    // 2. Pure additive Engine::write (bodyless edge — no background worker race) -> hits watermark.
    engine.write(&[edge_write_logical("add-edge-0", "src-1", "der-node-1", "rel")]).unwrap();
    let s1 = engine.read_projection_generation_status().unwrap();
    assert_eq!(engine.provenance_full_scan_count(), 1, "additive edge write must hit watermark");
    assert_eq!(engine.provenance_incremental_scan_count(), 1);
    assert!(s1.observed_boundary > s0.observed_boundary);

    // 3. Vector-enrolled additive Engine::write + Background ProjectionWorker commit (`drain()`) ->
    //    subsequent Primary status() MUST preserve watermark with zero full scan!
    engine
        .write(&[
            node_write("add-node-1", "doc", "aurora fresh write node"),
            edge_write_logical("add-edge-1", "src-1", "add-node-1", "rel"),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let s2 = engine.read_projection_generation_status().unwrap();
    assert_eq!(
        engine.provenance_full_scan_count(),
        1,
        "post-drain Primary status() must preserve watermark"
    );
    assert!(
        engine.provenance_incremental_scan_count() >= 2,
        "post-drain status() must use incremental path"
    );
    assert!(s2.observed_boundary > s1.observed_boundary);

    // 4. Additive Engine::actuate covering all 5 allowlisted ops -> hits watermark!
    let src2_body = "aurora second canonical source body";
    engine
        .actuate(
            ActuationBatchV1::new(
                "w30-4b-additive-5-ops",
                vec![
                    ActuationOperationV1::PutCanonicalNode(canonical_prov_node(
                        "src-2",
                        "sr-2",
                        src2_body,
                        "src:w30-4b",
                    )),
                    ActuationOperationV1::PutDerivedNode(derived_prov_node(
                        "der-node-2",
                        "dr-node-2",
                        "sr-2",
                        src2_body,
                        "src:w30-4b",
                    )),
                    ActuationOperationV1::PutDerivedEdge(derived_prov_edge(
                        "der-edge-2",
                        "src-2",
                        "der-node-2",
                        "dr-edge-2",
                        "sr-2",
                        src2_body,
                        "src:w30-4b",
                    )),
                    ActuationOperationV1::RegisterSourceDependency(
                        SourceDependencyRegistrationV1::new("dep-2", "sr-2", "dr-node-2").unwrap(),
                    ),
                    ActuationOperationV1::PutLatestState(
                        LatestStateActuationV1::new("checkpoints", "k1", r#"{"step":1}"#).unwrap(),
                    ),
                ],
            )
            .unwrap(),
        )
        .unwrap();
    engine.drain(30_000).unwrap();

    // Observe on ReaderWorker (`search_explained`) first (still watermarked, zero full scan!).
    let search_res = engine.search_explained("aurora canonical", None, 0, false, 0.3, 10).unwrap();
    assert!(search_res.explanation.is_some());
    assert_eq!(
        engine.provenance_full_scan_count(),
        1,
        "post-actuate + drain ReaderWorker search_explained must preserve watermark"
    );

    let s3 = engine.read_projection_generation_status().unwrap();
    assert_eq!(engine.provenance_full_scan_count(), 1);
    engine.close().unwrap();

    // Must match an uncached fresh Engine::open!
    let fresh = open_with_fixed_embedder(&path);
    let fresh_status = fresh.read_projection_generation_status().unwrap();
    assert_eq!(fresh.provenance_full_scan_count(), 1);
    assert_eq!(s3.observed_boundary, fresh_status.observed_boundary);
    assert_eq!(s3.ready_through, fresh_status.ready_through);
    assert_eq!(s3.readiness, fresh_status.readiness);
    assert_eq!(s3.pending_count, fresh_status.pending_count);
    assert_eq!(s3.failed_count, fresh_status.failed_count);
    fresh.close().unwrap();
}

#[test]
fn w30_4b_fm1_fm2_fm3_external_sql_tamper_on_nodes_edges_and_provenance_tables() {
    let cases: &[(&str, &str, DataPlaneIntegrityFindingCodeV1)] = &[
        (
            "fm1-canonical-nodes",
            "DELETE FROM canonical_nodes WHERE logical_id = 'der-node-1'",
            DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing,
        ),
        (
            "fm2-canonical-edges",
            "DELETE FROM canonical_edges WHERE logical_id = 'der-edge-1'",
            DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing,
        ),
        (
            "fm3a-artifact-revisions",
            "DELETE FROM _fathomdb_artifact_revisions WHERE revision_id = 'dr-node-1'",
            DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing,
        ),
        (
            "fm3b-source-links-dep",
            "DELETE FROM _fathomdb_source_links WHERE artifact_revision_id = 'dr-node-1'",
            DataPlaneIntegrityFindingCodeV1::DependencySourceLinkMissing,
        ),
        (
            "fm3c-source-links-orphan",
            "INSERT INTO _fathomdb_source_links(schema_version, scope, artifact_revision_id, source_id, source_version_id, source_revision_id, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest) \
             VALUES (1, '', 'orphan-art', 'src:w30-4b', 'sv-sr-1', 'missing-src', 'whole_body', NULL, NULL, 'sha256', '0000000000000000000000000000000000000000000000000000000000000000')",
            DataPlaneIntegrityFindingCodeV1::DependencySourceLinkMismatch,
        ),
        (
            "fm3d-source-dependencies",
            "INSERT INTO _fathomdb_source_dependencies(schema_version, dependency_id, derived_revision_id, registered_dependency_generation, scope) \
             VALUES (1, 'dep-bad', 'missing-derived-rev', 1, '')",
            DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing,
        ),
    ];

    for (name, tamper_sql, expected_dpi_code) in cases {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, name);
        let engine = open_fast(&path);
        seed_provenanced_fixture(&engine);

        let _ = engine.read_projection_generation_status().unwrap();
        assert_eq!(engine.provenance_full_scan_count(), 1);

        {
            let ext = Connection::open(&path).unwrap();
            ext.execute_batch(tamper_sql).unwrap();
        }

        assert_projection_gen_corrupt(
            engine.read_projection_generation_status(),
            &format!("{name}: status() after external tamper"),
        );

        let dpi = engine
            .check_data_plane_integrity(
                DataPlaneIntegrityRequestV1::new(
                    vec![DataPlaneIntegrityCheckV1::DependencyChain],
                    10_000,
                    100,
                )
                .unwrap(),
            )
            .unwrap();
        assert!(
            dpi.findings.iter().any(|f| f.code == *expected_dpi_code),
            "{name}: doctor DependencyChain must report {expected_dpi_code:?}, got {dpi:#?}"
        );

        let ci = engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
        let Section::Findings(sem) = &ci.semantic else {
            panic!("{name}: check_integrity(full=true) must report findings");
        };
        assert!(
            sem.iter().any(|f| f.code == "E_CORRUPT_PROVENANCE_INTEGRITY"),
            "{name}: expected E_CORRUPT_PROVENANCE_INTEGRITY in {sem:#?}"
        );
        engine.close().unwrap();
    }
}

#[test]
fn w30_4b_fm4_same_connection_tamper_caught_via_total_changes() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4b-fm4");
    let engine = open_fast(&path);
    seed_provenanced_fixture(&engine);

    let _ = engine.read_projection_generation_status().unwrap();
    assert_eq!(engine.provenance_full_scan_count(), 1);

    engine
        .execute_for_test(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_edges WHERE logical_id = 'der-edge-1';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        )
        .unwrap();

    assert_projection_gen_corrupt(
        engine.read_projection_generation_status(),
        "FM4: same-connection tamper",
    );
    assert!(engine.provenance_full_scan_count() >= 2, "FM4 must fall back to full scan");
    engine.close().unwrap();
}

#[test]
fn w30_4b_fm5_external_trigger_bypassing_tamper_coalescing_and_drop_trigger() {
    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm5-coalescing");
        let engine = open_fast(&path);
        seed_provenanced_fixture(&engine);
        let _ = engine.read_projection_generation_status().unwrap();

        {
            let ext = Connection::open(&path).unwrap();
            ext.execute_batch(
                "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
                 DELETE FROM _fathomdb_artifact_revisions WHERE revision_id = 'dr-edge-1';\
                 UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
            )
            .unwrap();
        }
        assert_projection_gen_corrupt(
            engine.read_projection_generation_status(),
            "FM5a: coalescing=1 external tamper",
        );
        engine.close().unwrap();
    }

    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm5-drop-trigger");
        let engine = open_fast(&path);
        seed_provenanced_fixture(&engine);
        let _ = engine.read_projection_generation_status().unwrap();

        {
            let ext = Connection::open(&path).unwrap();
            let trigger_sql: String = ext
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'canonical_edges' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let trigger_name: String = ext
                .query_row(
                    "SELECT name FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'canonical_edges' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            ext.execute_batch(&format!(
                "DROP TRIGGER \"{trigger_name}\";\
                 DELETE FROM canonical_edges WHERE logical_id = 'der-edge-1';\
                 {trigger_sql};"
            ))
            .unwrap();
        }
        assert_projection_gen_corrupt(
            engine.read_projection_generation_status(),
            "FM5b: DROP TRIGGER + edit + recreate",
        );
        engine.close().unwrap();
    }
}

#[test]
fn w30_4b_fm6_fm7_fm8_p1_1_trigger_bypass_after_worker_before_write_and_on_reader_worker() {
    // FM6 (P1-1 #1): Trigger-bypassing tamper IMMEDIATELY AFTER a background ProjectionWorker commit.
    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm6");
        let engine = open_with_fixed_embedder(&path);
        engine.configure_projections(&[w30_vector_spec()], &[]).unwrap();
        seed_provenanced_fixture(&engine);
        engine.drain(30_000).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        assert_eq!(engine.provenance_full_scan_count(), 1);

        engine.write(&[node_write("worker-doc", "doc", "aurora worker embed doc")]).unwrap();
        engine.drain(30_000).unwrap();

        {
            let ext = Connection::open(&path).unwrap();
            ext.execute_batch(
                "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
                 DELETE FROM canonical_nodes WHERE logical_id = 'der-node-1';\
                 UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
            )
            .unwrap();
        }

        assert_projection_gen_corrupt(
            engine.read_projection_generation_status(),
            "FM6 (P1-1 #1): tamper immediately after ProjectionWorker commit",
        );
        assert!(engine.provenance_full_scan_count() >= 2);
        engine.close().unwrap();
    }

    // FM7 (P1-1 #2): Trigger-bypassing tamper FOLLOWED BY a clean additive Engine::write (MUST NOT launder!).
    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm7");
        let engine = open_fast(&path);
        seed_provenanced_fixture(&engine);
        let _ = engine.read_projection_generation_status().unwrap();
        assert_eq!(engine.provenance_full_scan_count(), 1);

        {
            let ext = Connection::open(&path).unwrap();
            ext.execute_batch(
                "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
                 DELETE FROM canonical_nodes WHERE logical_id = 'der-node-1';\
                 UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
            )
            .unwrap();
        }

        engine.write(&[node_write("clean-after-tamper", "doc", "clean additive")]).unwrap();

        assert_projection_gen_corrupt(
            engine.read_projection_generation_status(),
            "FM7 (P1-1 #2): clean Engine::write after external tamper must not launder",
        );
        assert!(engine.provenance_full_scan_count() >= 2);
        engine.close().unwrap();
    }

    // FM8 (P1-1 #3): Trigger-bypassing tamper OBSERVED ON A ReaderWorker (`search_explained` AND `graph_expand(Query)`).
    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm8");
        let engine = open_with_fixed_embedder(&path);
        engine.configure_projections(&[w30_vector_spec()], &[]).unwrap();
        seed_provenanced_fixture(&engine);
        engine.drain(30_000).unwrap();

        let _ = engine.read_projection_generation_status().unwrap();
        let _ = engine.search_explained("aurora", None, 0, false, 0.3, 10).unwrap();
        assert_eq!(engine.provenance_full_scan_count(), 1);

        {
            let ext = Connection::open(&path).unwrap();
            ext.execute_batch(
                "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
                 DELETE FROM canonical_nodes WHERE logical_id = 'der-node-1';\
                 UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
            )
            .unwrap();
        }

        assert_projection_gen_corrupt(
            engine.search_explained("aurora", None, 0, false, 0.3, 10),
            "FM8a (P1-1 #3): ReaderWorker search_explained after trigger-bypass tamper",
        );

        let req = GraphExpandRequestV1::new(
            GraphSeedV1::Query { schema_version: 1, text: "aurora".into(), ranked_limit: 5 },
            TraversalDirection::Outgoing,
            current_graph_context(),
            1,
            10,
            1_000,
        );
        assert_projection_gen_corrupt(
            engine.graph_expand(&req),
            "FM8b (P1-1 #3): ReaderWorker graph_expand(Query) after trigger-bypass tamper",
        );
        engine.close().unwrap();
    }
}

#[test]
fn w30_4b_fm9_destructive_ops_erasure_supersession_lifecycle_and_custom_trigger_invalidate() {
    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm9-supersede");
        let engine = open_fast(&path);
        engine.write(&[node_write("n1", "doc", "v1")]).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        let before = engine.provenance_full_scan_count();
        engine.write(&[node_write("n1", "doc", "v2 superseded")]).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        assert_eq!(
            engine.provenance_full_scan_count(),
            before + 1,
            "superseding write must invalidate watermark"
        );
        engine.close().unwrap();
    }

    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm9-ops");
        let engine = open_fast(&path);
        seed_provenanced_fixture(&engine);
        engine.write(&[node_write("ephemeral", "doc", "to purge")]).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        let mut expected_full = engine.provenance_full_scan_count();

        engine
            .actuate(
                ActuationBatchV1::new(
                    "fm9-lifecycle",
                    vec![ActuationOperationV1::TransitionLifecycle(
                        LifecycleActuationV1::new(
                            "der-node-1",
                            ArtifactRevisionId::new("dr-node-1").unwrap(),
                            LifecycleState::Deleted,
                            Some("test delete".into()),
                        )
                        .unwrap(),
                    )],
                )
                .unwrap(),
            )
            .unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        expected_full += 1;
        assert_eq!(
            engine.provenance_full_scan_count(),
            expected_full,
            "TransitionLifecycle must invalidate watermark"
        );

        engine
            .transition("ephemeral", LifecycleState::Deleted, Some("fm9 pre-purge delete".into()))
            .unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        expected_full += 1;
        assert_eq!(
            engine.provenance_full_scan_count(),
            expected_full,
            "soft_delete must invalidate watermark"
        );

        engine.purge("ephemeral").unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        expected_full += 1;
        assert_eq!(
            engine.provenance_full_scan_count(),
            expected_full,
            "purge must invalidate watermark"
        );

        engine.erase_source("src:w30-4b").unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        expected_full += 1;
        assert_eq!(
            engine.provenance_full_scan_count(),
            expected_full,
            "erase_source must invalidate watermark"
        );

        engine.rebuild_projections().unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        expected_full += 1;
        assert_eq!(
            engine.provenance_full_scan_count(),
            expected_full,
            "rebuild_projections must invalidate watermark"
        );

        engine.close().unwrap();
    }

    {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, "w30-4b-fm9-trigger");
        let engine = open_fast(&path);
        engine.write(&[node_write("seed", "doc", "seed")]).unwrap();
        engine
            .execute_for_test(
                "CREATE TABLE IF NOT EXISTS _custom_audit_log(id INTEGER PRIMARY KEY AUTOINCREMENT, lid TEXT);\
                 CREATE TRIGGER custom_w30_trigger AFTER INSERT ON canonical_nodes BEGIN \
                   INSERT INTO _custom_audit_log(lid) VALUES (NEW.logical_id); \
                 END;",
            )
            .unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        let before = engine.provenance_full_scan_count();
        engine.write(&[node_write("after-trig", "doc", "after trigger")]).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
        assert_eq!(
            engine.provenance_full_scan_count(),
            before + 1,
            "custom SQL trigger disabling coalescing must invalidate watermark"
        );
        engine.close().unwrap();
    }
}

#[test]
fn w30_4b_fm10_concurrent_writers_status_pooled_readers_and_readonly_handle() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4b-fm10");
    let engine = Arc::new(open_with_fixed_embedder(&path));
    engine.configure_projections(&[w30_vector_spec()], &[]).unwrap();
    seed_provenanced_fixture(&engine);
    engine.drain(30_000).unwrap();
    let _ = engine.read_projection_generation_status().unwrap();

    let ro = Arc::new(Engine::open_readonly(&path).unwrap().engine);
    let _ = ro.read_projection_generation_status().unwrap();
    assert_eq!(ro.provenance_full_scan_count(), 1);

    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();

    {
        let eng = Arc::clone(&engine);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            for i in 0..20 {
                eng.write(&[node_write(&format!("conc-{i}"), "doc", &format!("aurora conc {i}"))])
                    .unwrap();
            }
        }));
    }
    {
        let eng = Arc::clone(&engine);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            for _ in 0..25 {
                let _ = eng.read_projection_generation_status().unwrap();
            }
        }));
    }
    {
        let eng = Arc::clone(&engine);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            for _ in 0..25 {
                let res = eng.search_explained("aurora", None, 0, false, 0.3, 10).unwrap();
                assert!(res.explanation.is_some());
            }
        }));
    }
    {
        let ro_eng = Arc::clone(&ro);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            for _ in 0..15 {
                let _ = ro_eng.read_projection_generation_status().unwrap();
            }
        }));
    }

    for h in handles {
        h.join().expect("concurrent thread must not panic or deadlock");
    }

    assert_eq!(ro.provenance_incremental_scan_count(), 0);
    engine.drain(30_000).unwrap();
    let _ = engine.read_projection_generation_status().unwrap();
    {
        let ext = Connection::open(&path).unwrap();
        ext.execute_batch(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_edges WHERE logical_id = 'der-edge-1';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        )
        .unwrap();
    }
    assert_projection_gen_corrupt(
        engine.read_projection_generation_status(),
        "FM10: tamper after concurrent workload",
    );
    assert_projection_gen_corrupt(
        ro.read_projection_generation_status(),
        "FM10: readonly handle tamper after concurrent workload",
    );

    Arc::try_unwrap(ro).ok().unwrap().close().unwrap();
    Arc::try_unwrap(engine).ok().unwrap().close().unwrap();
}

#[test]
fn w30_4b_fm11_corrupted_missing_or_extra_scope_visibility_watermarks_fail_closed() {
    let cases: &[(&str, &str, bool)] = &[
        ("delete-row", "DELETE FROM _fathomdb_scope_visibility_watermarks;", false),
        (
            "bad-nonce",
            "UPDATE _fathomdb_scope_visibility_watermarks SET state_nonce = 'zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz';",
            true,
        ),
        (
            "neg-gen",
            "PRAGMA ignore_check_constraints = ON; UPDATE _fathomdb_scope_visibility_watermarks SET add_generation = -5;",
            true,
        ),
        (
            "extra-row",
            "INSERT INTO _fathomdb_scope_visibility_watermarks(scope, partition_kind, add_generation, max_cursor, destructive_generation, state_nonce) \
             VALUES ('rogue-scope', 'node:doc', 1, 1, 0, '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef');",
            false,
        ),
    ];

    for (name, sql, must_err_corrupt) in cases {
        let dir = TempDir::new().unwrap();
        let path = db_path(&dir, &format!("w30-4b-fm11-{name}"));
        let engine = open_fast(&path);
        seed_provenanced_fixture(&engine);
        let _ = engine.read_projection_generation_status().unwrap();
        let full_before = engine.provenance_full_scan_count();
        let incr_before = engine.provenance_incremental_scan_count();

        {
            let ext = Connection::open(&path).unwrap();
            ext.execute_batch(sql).unwrap();
        }

        let res = engine.read_projection_generation_status();
        if *must_err_corrupt {
            assert_projection_gen_corrupt(res, &format!("FM11 {name}"));
        } else {
            let _ = res.unwrap();
            assert_eq!(
                engine.provenance_incremental_scan_count(),
                incr_before,
                "FM11 {name} must never take incremental fast path"
            );
            assert!(
                engine.provenance_full_scan_count() > full_before,
                "FM11 {name} must fall back to full scan"
            );
        }
        engine.close().unwrap();
    }
}

#[test]
fn w30_4b_fm12_crash_rollback_mid_write_and_subcase_a1_error_never_reseed_watermark() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4b-fm12");
    let engine = open_fast(&path);
    seed_provenanced_fixture(&engine);

    let s0 = engine.read_projection_generation_status().unwrap();
    assert_eq!(engine.provenance_full_scan_count(), 1);
    assert_eq!(engine.provenance_incremental_scan_count(), 0);

    // Part A1: Genuine in-transaction `Engine::write` abort AFTER `prepare_trusted_commit` and
    // domain INSERT via SQLite `commit_hook` (`_fathomdb_test_abort_next_write_commit`).
    engine
        .execute_for_test("CREATE TEMP TABLE _fathomdb_test_abort_next_write_commit(x INT);")
        .unwrap();
    let write_err = engine.write(&[node_write("rolled-back-write", "doc", "abort in commit hook")]);
    assert!(write_err.is_err(), "in-tx commit_hook abort on write() must return Err");
    {
        let verify_conn = Connection::open(&path).unwrap();
        let count: i64 = verify_conn
            .query_row(
                "SELECT COUNT(*) FROM canonical_nodes WHERE logical_id = 'rolled-back-write'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "aborted write() row must have rolled back");
    }
    let s1 = engine.read_projection_generation_status().unwrap();
    assert_eq!(s1.observed_boundary, s0.observed_boundary);
    assert_eq!(
        engine.provenance_full_scan_count(),
        2,
        "post-abort status() must NOT falsely advance or trust rolled-back watermark"
    );
    assert_eq!(engine.provenance_incremental_scan_count(), 0);

    // Part A2: Genuine in-transaction `Engine::actuate` abort AFTER `prepare_trusted_commit` and
    // operation 0's canonical write (`force_actuation_failure_after_operation_for_test(0)`).
    engine.force_actuation_failure_after_operation_for_test(0);
    let act_err = engine.actuate(
        ActuationBatchV1::new(
            "fm12-aborted-actuate",
            vec![ActuationOperationV1::PutCanonicalNode(canonical_prov_node(
                "rolled-back-act",
                "sr-rolled-back-act",
                "should roll back mid-actuate",
                "src:w30-4b",
            ))],
        )
        .unwrap(),
    );
    assert!(act_err.is_err(), "in-tx mid-actuate failure must return Err");
    {
        let verify_conn = Connection::open(&path).unwrap();
        let count: i64 = verify_conn
            .query_row(
                "SELECT COUNT(*) FROM canonical_nodes WHERE logical_id = 'rolled-back-act'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "aborted actuate() row must have rolled back");
    }
    let s2 = engine.read_projection_generation_status().unwrap();
    assert_eq!(s2.observed_boundary, s0.observed_boundary);
    assert_eq!(
        engine.provenance_full_scan_count(),
        3,
        "post-actuate-abort status() must fall back to full scan and stay truthful"
    );
    assert_eq!(engine.provenance_incremental_scan_count(), 0);

    // Part B: Genuine Subcase A1 trigger (`coalescing = 1` keeps `(visibility_generation, state_nonce)`
    // equal to `slots[Primary]` while bumping `PRAGMA main.data_version`!).
    {
        let ext = Connection::open(&path).unwrap();
        ext.execute_batch(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_edges WHERE logical_id = 'der-edge-1';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        )
        .unwrap();
    }
    let incr_before = engine.provenance_incremental_scan_count();
    let full_before = engine.provenance_full_scan_count();
    assert_projection_gen_corrupt(
        engine.read_projection_generation_status(),
        "FM12 Part B: first status() after Subcase A1 corruption",
    );
    assert_eq!(
        engine.provenance_full_scan_count(),
        full_before + 1,
        "FM12 Part B: first status() must run full scan via Subcase A1"
    );
    assert_projection_gen_corrupt(
        engine.read_projection_generation_status(),
        "FM12 Part B: second status() must remain unseeded and fail closed",
    );
    assert_eq!(
        engine.provenance_full_scan_count(),
        full_before + 2,
        "FM12 Part B: second status() must run full scan (wm stayed None)"
    );
    assert_eq!(
        engine.provenance_incremental_scan_count(),
        incr_before,
        "FM12 Part B: watermark must stay None after Subcase A1 Err(corruption())"
    );
    engine.close().unwrap();
}

#[test]
fn w30_4b_e2e_reliability_and_watermarked_status_avoids_full_scan() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-4b-e2e");
    let engine = open_with_fixed_embedder(&path);
    engine.configure_projections(&[w30_vector_spec()], &[]).unwrap();
    seed_provenanced_fixture(&engine);
    engine.drain(30_000).unwrap();

    let _ = engine.read_projection_generation_status().unwrap();
    assert_eq!(engine.provenance_full_scan_count(), 1);
    assert_eq!(engine.provenance_incremental_scan_count(), 0);

    for round in 0..5 {
        engine
            .write(&[
                node_write(&format!("e2e-n-{round}"), "doc", &format!("aurora e2e round {round}")),
                edge_write_logical(
                    &format!("e2e-e-{round}"),
                    "src-1",
                    &format!("e2e-n-{round}"),
                    "rel",
                ),
            ])
            .unwrap();
        engine.drain(30_000).unwrap();
        let _ = engine.read_projection_generation_status().unwrap();
    }
    assert_eq!(
        engine.provenance_full_scan_count(),
        1,
        "E2E steady-state post-write + drain status() must avoid full provenance scan"
    );
    assert!(
        engine.provenance_incremental_scan_count() >= 5,
        "E2E steady-state post-write + drain status() must hit incremental watermark"
    );

    let dpi_clean = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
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
            .unwrap(),
        )
        .unwrap();
    assert!(
        dpi_clean.findings.is_empty(),
        "clean E2E store must have 0 DPI findings: {dpi_clean:#?}"
    );
    let ci_clean = engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
    assert!(matches!(ci_clean.semantic, Section::Clean));

    {
        let ext = Connection::open(&path).unwrap();
        ext.execute_batch(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1;\
             DELETE FROM canonical_nodes WHERE logical_id = 'der-node-1';\
             UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1;",
        )
        .unwrap();
    }

    assert_projection_gen_corrupt(
        engine.read_projection_generation_status(),
        "E2E status() after tamper",
    );
    let dpi_corrupt = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::DependencyChain],
                10_000,
                100,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        dpi_corrupt
            .findings
            .iter()
            .any(|f| f.code == DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing),
        "E2E doctor DependencyChain must detect tamper: {dpi_corrupt:#?}"
    );
    let ci_corrupt = engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
    let Section::Findings(sem) = &ci_corrupt.semantic else {
        panic!("E2E check_integrity(full=true) must detect tamper");
    };
    assert!(sem.iter().any(|f| f.code == "E_CORRUPT_PROVENANCE_INTEGRITY"));

    engine.close().unwrap();
}

// ===========================================================================
// W30-5: Streaming Day-2 Ops (`check_integrity`, `projection_rebuild`, DPI)
// ===========================================================================

#[test]
fn w30_5_check_integrity_edge_endpoints_multibatch_4200_edges_and_nonpositive_cursor_parity() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-5-edge-endpoints");
    let engine = open_fast(&path);

    let mut writes = vec![
        node_write("a", "entity", "active a"),
        node_write("b", "entity", "active b"),
        node_write("hist", "entity", "historical superseded-only"),
    ];
    for i in 0..4_200usize {
        writes.push(edge_write_logical(&format!("ok-e-{i:04}"), "a", "b", "rel"));
    }
    writes.push(edge_write_logical("hist-edge", "a", "hist", "rel"));
    writes.push(edge_write_logical("dangling-tail", "a", "b", "rel"));
    engine.write(&writes).unwrap();

    // Create a genuine historical superseded-only active node for `hist` (superseded_at IS NOT NULL,
    // no superseded_at IS NULL row, state = 'active'), and inject:
    // 1. A dangling active edge at write_cursor = -1 (tests non-positive signed cursor!).
    // 2. A dangling active edge at write_cursor = 0.
    // 3. A cross-scope active edge whose `to_id` only exists in scope `'other'`.
    // 4. Make `dangling-tail` point to a nonexistent node past the 4,096 batch boundary!
    engine
        .execute_for_test(
            "UPDATE canonical_nodes SET superseded_at = 100 WHERE logical_id = 'hist';\
             INSERT INTO canonical_nodes(write_cursor, kind, body, source_id, logical_id, row_kind, state, scope) \
               VALUES (900001, 'entity', 'other scope node', 'src:other', 'only-in-other', 'leaf', 'active', 'other');\
             INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, source_id, logical_id, scope) \
               VALUES (-1, 'rel', 'a', 'missing-neg1', 'src:neg', 'e-neg1', '');\
             INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, source_id, logical_id, scope) \
               VALUES (0, 'rel', 'a', 'missing-zero', 'src:zero', 'e-zero', '');\
             INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, source_id, logical_id, scope) \
               VALUES (900002, 'rel', 'a', 'only-in-other', 'src:xscope', 'e-xscope', '');\
             UPDATE canonical_edges SET to_id = 'missing-tail' WHERE logical_id = 'dangling-tail';",
        )
        .unwrap();

    let report = engine.check_integrity(CheckIntegrityOpts { full: false }).unwrap();
    let Section::Findings(findings) = &report.semantic else {
        panic!("expected semantic findings, got Clean");
    };
    let edge_findings: Vec<(&str, &str)> = findings
        .iter()
        .filter(|f| f.code == "E_DANGLING_EDGE_ENDPOINT" || f.code == "E_CROSS_SCOPE_EDGE_ENDPOINT")
        .map(|f| (f.code, f.detail.as_str()))
        .collect();

    // Must find exactly 4 edge endpoint findings in ascending write_cursor order:
    // -1 (dangling), 0 (dangling), dangling-tail (dangling, past 4096 boundary), 900002 (cross-scope).
    // Must NOT flag `hist-edge` (historical superseded-only active node is admitted!).
    assert_eq!(
        edge_findings.len(),
        4,
        "expected exactly 4 edge endpoint findings (neg1, zero, tail, cross-scope): {edge_findings:#?}"
    );
    assert_eq!(edge_findings[0].0, "E_DANGLING_EDGE_ENDPOINT");
    assert!(edge_findings[0].1.contains("write_cursor -1"));
    assert_eq!(edge_findings[1].0, "E_DANGLING_EDGE_ENDPOINT");
    assert!(edge_findings[1].1.contains("write_cursor 0"));
    assert_eq!(edge_findings[2].0, "E_DANGLING_EDGE_ENDPOINT");
    assert_eq!(edge_findings[3].0, "E_CROSS_SCOPE_EDGE_ENDPOINT");
    assert!(edge_findings[3].1.contains("write_cursor 900002"));

    engine.close().unwrap();
}

#[test]
fn w30_5_projection_rebuild_batched_terminals_and_gated_eligibility_empty_and_nonempty_deps() {
    for with_deps in [false, true] {
        let dir = TempDir::new().unwrap();
        let path =
            db_path(&dir, if with_deps { "w30-5-rebuild-deps" } else { "w30-5-rebuild-nodeps" });
        let engine = open_with_fixed_embedder(&path);
        engine.configure_projections(&[w30_vector_spec()], &[]).unwrap();

        if with_deps {
            seed_provenanced_fixture(&engine);
        }
        // Write a mix of nodes (including superseded revisions) and bodyless + body-bearing edges.
        let mut writes = Vec::new();
        for i in 0..30 {
            writes.push(node_write(&format!("rb-n-{i}"), "doc", &format!("rebuild doc {i}")));
        }
        for i in 0..25 {
            writes.push(edge_write_logical(
                &format!("rb-e-{i}"),
                &format!("rb-n-{i}"),
                &format!("rb-n-{}", i + 1),
                "rel",
            ));
        }
        writes.push(PreparedWrite::Edge {
            logical_id: Some("rb-body-edge".into()),
            kind: "rel".into(),
            from: "rb-n-0".into(),
            to: "rb-n-1".into(),
            source_id: SourceId::new("test:slice30").unwrap(),
            body: Some("rebuild body edge text".into()),
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        });
        engine.write(&writes).unwrap();
        // Supersede a few nodes & edges so ActiveOnly terminal batching is exercised on both loops.
        engine
            .write(&[
                node_write("rb-n-0", "doc", "rebuild doc 0 v2"),
                edge_write_logical("rb-e-0", "rb-n-0", "rb-n-2", "rel"),
            ])
            .unwrap();
        engine.drain(30_000).unwrap();

        engine.rebuild_projections().unwrap();
        engine.drain(30_000).unwrap();

        // Doctor data-plane-integrity MUST report 0 findings after rebuild + drain!
        let dpi = engine
            .check_data_plane_integrity(
                DataPlaneIntegrityRequestV1::new(
                    vec![
                        DataPlaneIntegrityCheckV1::DependencyChain,
                        DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
                        DataPlaneIntegrityCheckV1::ProjectionGeneration,
                        DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
                    ],
                    10_000,
                    100,
                )
                .unwrap(),
            )
            .unwrap();
        assert!(
            dpi.findings.is_empty(),
            "rebuild(with_deps={with_deps}) must leave 0 DPI findings: {dpi:#?}"
        );
        engine.close().unwrap();
    }
}

#[test]
fn w30_5_dpi_chunk_pass_per_active_slot_work_units_and_resume_parity() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "w30-5-dpi-chunks");
    let engine = open_with_fixed_embedder(&path);

    // Declare searchable vector projection + Node Filterable projection attribute (`tag`).
    let filter_spec = ProjectionSpec {
        name: "tag".into(),
        roles: [ProjectionRole::Filterable].into_iter().collect(),
        fts: None,
        vector: None,
        source: None,
        entity_class: PropertyEntityClass::Node,
    };
    engine.configure_projections(&[w30_vector_spec(), filter_spec], &[]).unwrap();

    // Write 600 embedded nodes (>= 3 chunks of 256 vectors each!) with property `tag`.
    let mut writes = Vec::with_capacity(600);
    for i in 0..600usize {
        let mut props = PropertyMap::new();
        props.insert("tag".into(), PropertyValue::String(format!("t-{}", i % 7)));
        writes.push(PreparedWrite::Node {
            kind: "doc".into(),
            body: format!("chunk parity vector document {i}"),
            source_id: SourceId::new("src:w30-5-chunks").unwrap(),
            logical_id: Some(format!("cv-{i:04}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();
    engine.drain(60_000).unwrap();

    // Inject controlled anomalies across chunks:
    // 1. An unregistered `chunk_attrs` key on chunk 1 (chunk-level finding).
    // 2. Delete sidecar `_fathomdb_vector_rows` for one mid-chunk slot (slot-level orphan finding).
    // 3. Corrupt `canonical_nodes.properties` on a different mid-chunk slot (`write_cursor = 160`)
    //    so `Node + Filterable` chunk_attrs value parity catches a mid-chunk attr mismatch!
    // 4. An empty chunk (`chunk_id = 9001`, 0 active slots, valid zero-count chunk).
    // 5. A corrupt chunk (`chunk_id = 9002`, invalid blob -> `verify_single_chunk_on_conn` Err).
    engine
        .execute_for_test(
            "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob) \
               SELECT chunk_id, 'unregistered_rogue_key', values_blob \
               FROM _fathomdb_vector_chunk_attrs \
               WHERE chunk_id = (SELECT MAX(chunk_id) FROM _fathomdb_vector_chunks) \
                 AND attr_key = 'tag';\
             DELETE FROM _fathomdb_vector_rows WHERE write_cursor = 150;\
             UPDATE canonical_nodes SET properties = '{\"tag\":\"tampered-attr\"}' WHERE write_cursor = 160;\
             INSERT INTO _fathomdb_vector_chunks(\
               chunk_id, scope, kind, source_type, row_count, live_count,\
               min_valid_from, max_valid_until, min_created_at, max_created_at,\
               rowids_blob, bin_blob, active_mask, lifecycle_blob,\
               valid_from_blob, valid_until_blob, created_at_blob, statuses_blob, quant_factors_blob\
             ) VALUES (\
               9001, '', 'doc', 'doc', 0, 0, 0, 0, 0, 0,\
               X'', X'', X'', X'', X'', X'', X'', X'', NULL\
             );\
             INSERT INTO _fathomdb_vector_chunks(\
               chunk_id, scope, kind, source_type, row_count, live_count,\
               min_valid_from, max_valid_until, min_created_at, max_created_at,\
               rowids_blob, bin_blob, active_mask, lifecycle_blob,\
               valid_from_blob, valid_until_blob, created_at_blob, statuses_blob, quant_factors_blob\
             ) VALUES (\
               9002, '', 'doc', 'doc', 1, 1, 0, 0, 0, 0,\
               X'deadbeef', X'00', X'01', X'00', X'00', X'00', X'00', X'00', NULL\
             );",
        )
        .unwrap();

    // Also verify `ProjectionGeneration` charges per active slot (600 active slots + empty + corrupt
    // chunk = 602 units in `sp = 6`, vs only 5 chunk units before W30-5!).
    let pg_unbounded = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::ProjectionGeneration],
                10_000,
                100,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(pg_unbounded.complete);
    // ProjectionGeneration checks: sp0..sp5 (~3,000 units) + sp6 (chunks: 602 active-slot/empty/corrupt units) + sp8 (chunk_attrs).
    // Before W30-5 (`1 unit per chunk`), `pg_unbounded.checked_count` is ~3,010; with per-active-slot
    // accounting, it MUST be >= 3,550!
    assert!(
        pg_unbounded.checked_count >= 3_550,
        "ProjectionGeneration must charge per active slot in sp_chunks (>= 3,550), got {}",
        pg_unbounded.checked_count
    );

    // Unbounded reference run (max_work_units = 10_000).
    let unbounded = engine
        .check_data_plane_integrity(
            DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
                10_000,
                100,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(unbounded.complete, "unbounded run must complete within 10_000 units");
    // Must charge per active slot (600 active slots + empty + corrupt chunk = 602 units in sp_chunks),
    // NOT 1 unit per chunk (5 units total)! With 600 vectors across earlier subpasses (~3,600 units),
    // per-active-slot accounting MUST yield >= 4,200 total work units!
    assert!(
        unbounded.checked_count >= 4_200,
        "expected per-active-slot work units (>= 4,200 total including 602 chunk-slot units), got {}",
        unbounded.checked_count
    );
    assert!(
        unbounded.findings.len() >= 4,
        "expected unregistered attr + missing sidecar + attr mismatch + corrupt chunk findings: {:#?}",
        unbounded.findings
    );

    // Pause/resume parity at max_work_units = 1, 2, 7, 100, 256, 300!
    // (For max_work_units = 1 and 2, run enough steps to cover the entire pass; all 600+ items.)
    for step_budget in [1u32, 2, 7, 100, 256, 300] {
        let mut findings = Vec::new();
        let mut total_checked = 0u32;
        let mut cursor: Option<String> = None;
        loop {
            let mut req = DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
                step_budget,
                100,
            )
            .unwrap();
            req.resume_cursor = cursor;
            let step = engine.check_data_plane_integrity(req).unwrap();
            assert!(
                step.checked_count <= step_budget,
                "step_budget={step_budget} exceeded budget: {}",
                step.checked_count
            );
            total_checked += step.checked_count;
            findings.extend(step.findings);
            if step.complete {
                break;
            }
            cursor = step.next_cursor;
            assert!(cursor.is_some(), "incomplete step must emit next_cursor");
        }
        assert_eq!(
            total_checked, unbounded.checked_count,
            "step_budget={step_budget} checked_count mismatch"
        );
        assert_eq!(
            findings.len(),
            unbounded.findings.len(),
            "step_budget={step_budget} finding count mismatch (no duplicates or skips!): {findings:#?} vs {:#?}",
            unbounded.findings
        );
        let stepped_sig: Vec<_> = findings.iter().map(|f| (f.code, f.write_cursor)).collect();
        let unbounded_sig: Vec<_> =
            unbounded.findings.iter().map(|f| (f.code, f.write_cursor)).collect();
        assert_eq!(stepped_sig, unbounded_sig, "step_budget={step_budget} finding parity mismatch");
    }

    engine.close().unwrap();
}
