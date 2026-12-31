//! Slice 30 (`HIGH-SCALE-GRAPH-AND-OPS-1F`, ADR #117) — TDD verification suite covering:
//! - W30-1: Bounded iterative Rust BFS (`graph_neighbors` d2..d3, `search_expand`)
//! - W30-2: `graph.expand` covering-index streaming keyset pushdown & caching
//! - W30-3: Bounded `search(use_graph_arm = true)` per-arm LIMIT & `INDEXED BY`
//! - W30-4: `pending_edge_projection_probe`, `doctor` `DependencyChain` sp=2/3,
//!          `check_integrity(full=true)`, and Gate 1 Ruling #4 zero-blind-window
//!          watermarked `status()` (happy paths + all 12 failure modes + E2E)
//! - W30-5: Streaming Day-2 ops (`check_integrity`, `projection_rebuild`, DPI chunk units)
#![cfg(all(feature = "operator", feature = "test-hooks"))]

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;

use fathomdb_engine::{
    set_slice41_sql_trace_enabled_for_test, take_slice41_sql_trace_for_test, ArtifactRevisionId,
    CanonicalHash, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
    DataPlaneIntegrityRequestV1, EmbedderChoice, Engine, EngineConfig, GraphArmOptions,
    GraphEvidenceResolveRequestV1, GraphExpandRequestV1, GraphReadContextV1, GraphSeedV1,
    GraphTruncationReasonV1, IdSpace, InitialState, PreparedWrite, PropertyComparisonOp,
    PropertyMap, PropertyPredicate, PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1,
    ReadContextV1, ReadView, ScopePolicy, SearchFilter, Section, SourceId, SourceLocator,
    SourceRevisionId, SourceVersionId, TraversalDirection, WriteProvenanceV1,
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
        props.insert("weight".into(), PropertyValue::Int(if i < 50 { 10 } else { 1 }));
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

    // 1. Without graph_edge_predicates: must use per-arm LIMIT 64 + INDEXED BY.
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
    let ids1: Vec<u64> = res1.results.iter().map(|h| h.write_cursor).collect();
    let ids2: Vec<u64> = res2.results.iter().map(|h| h.write_cursor).collect();
    assert_eq!(ids1, ids2, "graph_arm output must be strictly deterministic");
    assert!(
        sqls_plain.iter().any(|s| {
            s.contains("INDEXED BY canonical_edges_scope_from_active_idx") && s.contains("LIMIT 64")
        }),
        "Phase-2 graph_arm without edge predicates must lock INDEXED BY + per-arm LIMIT 64"
    );

    // 2. With graph_edge_predicates: must use per-arm LIMIT 256 + INDEXED BY.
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
            20,
            false,
            &view,
            20,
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
            20,
            false,
            &view,
            20,
            None,
            &opts_pred,
        )
        .unwrap();
    assert!(!res_p1.results.is_empty());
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
            assert!(
                plan.iter().any(|l| l.contains("canonical_edges_write_cursor_body_idx")),
                "{phase} {label} must seek canonical_edges_write_cursor_body_idx:\n{joined}"
            );
            assert!(
                !plan.iter().any(|l| l.contains("SCAN ce") || l.contains("SCAN canonical_edges")),
                "{phase} {label} must not SCAN canonical_edges:\n{joined}"
            );
            assert!(
                !plan
                    .iter()
                    .any(|l| l.contains("USE TEMP B-TREE FOR ORDER BY") && l.contains("ce")),
                "{phase} {label} edge arm must not use temp B-tree:\n{joined}"
            );
        }
        engine.close().unwrap();
    }
}
