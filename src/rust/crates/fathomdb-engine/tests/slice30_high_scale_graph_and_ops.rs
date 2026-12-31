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
    set_slice41_sql_trace_enabled_for_test, take_slice41_sql_trace_for_test, EmbedderChoice,
    Engine, EngineConfig, GraphTruncationReasonV1, InitialState, PreparedWrite, ReadView,
    ScopePolicy, SourceId, TraversalDirection,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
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
