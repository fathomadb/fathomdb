//! Slice 50 (`GRAPH-PAGINATION-1F`, ADR #113) — real-DB TDD test suite covering:
//! - `graph.neighbors` direct-keyset pagination (49, 50, 51, 100, 150, 250, 2600 direct neighbors)
//! - `cte_cap = 2500` saturation & sentinel probes at depths 2..=3 (`< 50` and `0` unique nodes,
//!   exact 2500 vs 2501 boundary, and `search_expand` BFS truthfulness)
//! - `EXPLAIN QUERY PLAN` indexed lookup checks for Outgoing, Incoming, Both, and depth=2 CTE
//! - `D01` scope-partitioned watermark invariance, `coalescing = 1`, `open_readonly`, `valid_as_of`
//! - `graph.expand` pagination (49/50/51/150, multi-seed depth 2..=3, eviction safety,
//!   filtered-edge #51, evidence sidecar across pages, `max_work_units` fail-closed)
//! - Full `fdbgc1.` cursor tamper, oversize, cross-DB/op/scope, param mismatch & drift matrix
//! - Root `schemaVersion: 2` vs nested `schemaVersion: 1` & `validate_response_coherence` matrix

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fathomdb_engine::{
    decode_graph_expand_request_v1, decode_graph_expand_result_v1, encode_graph_expand_request_v1,
    encode_graph_expand_result_v1, ArtifactRevisionId, CanonicalHash, EmbedderChoice, Engine,
    EngineConfig, EngineError, FrozenReadErrorReason, GraphEvidenceResolveRequestV1,
    GraphExpandRequestV1, GraphExpansionErrorReasonV1, GraphNeighborsPageV1, GraphReadContextV1,
    GraphSeedV1, GraphTruncationReasonV1, IdSpace, InitialState, NodeRecord, PageErrorReason,
    PreparedWrite, PropertyComparisonOp, PropertyMap, PropertyPredicate, PropertyValue,
    ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1, ReadView, ScopePolicy, SearchFilter,
    SourceId, SourceLocator, SourceRevisionId, SourceVersionId, TraversalDirection,
    WriteProvenanceV1,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

fn db_path(dir: &TempDir, name: &str) -> PathBuf {
    dir.path().join(format!("{name}.fathom.sqlite3"))
}

fn open_fast(path: &std::path::Path) -> Engine {
    Engine::open_with_choice(path, EmbedderChoice::None).expect("open engine").engine
}

fn open_scoped(path: &std::path::Path, policy: ScopePolicy) -> Engine {
    Engine::open_with_choice_and_config(
        path,
        EmbedderChoice::None,
        EngineConfig { scope_policy: policy, ..EngineConfig::default() },
    )
    .expect("open scoped engine")
    .engine
}

fn src() -> SourceId {
    SourceId::new("slice50-test").expect("valid source")
}

fn node(id: &str, kind: &str, body: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: src(),
        logical_id: Some(id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn node_with_window(
    id: &str,
    kind: &str,
    body: &str,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: src(),
        logical_id: Some(id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from,
        valid_until,
        properties: None,
    }
}

fn node_with_props(id: &str, kind: &str, body: &str, props: PropertyMap) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: src(),
        logical_id: Some(id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props),
    }
}

fn edge(id: &str, kind: &str, from: &str, to: &str) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        body: None,
        source_id: src(),
        logical_id: Some(id.to_string()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn edge_with_props(
    id: &str,
    kind: &str,
    from: &str,
    to: &str,
    props: PropertyMap,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        body: None,
        source_id: src(),
        logical_id: Some(id.to_string()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: Some(props),
    }
}

fn write_batched(engine: &Engine, writes: &[PreparedWrite]) {
    for chunk in writes.chunks(6000) {
        engine.write(chunk).expect("batched write");
    }
}

fn build_star(engine: &Engine, root: &str, count: usize, direction: TraversalDirection) {
    let mut writes = Vec::with_capacity(count * 2 + 1);
    writes.push(node(root, "root", "root body"));
    for idx in 0..count {
        let id = format!("nbr-{idx:04}");
        writes.push(node(&id, "fact", &format!("neighbor {idx}")));
        let (from, to) = match direction {
            TraversalDirection::Outgoing => (root, id.as_str()),
            TraversalDirection::Incoming => (id.as_str(), root),
            TraversalDirection::Both => {
                if idx % 2 == 0 {
                    (root, id.as_str())
                } else {
                    (id.as_str(), root)
                }
            }
        };
        writes.push(edge(&format!("e-{idx:04}"), "rel", from, to));
    }
    write_batched(engine, &writes);
}

fn collect_all_neighbor_pages(
    engine: &Engine,
    root: &str,
    depth: u32,
    direction: TraversalDirection,
    view: &ReadView,
    limit: Option<usize>,
) -> (Vec<NodeRecord>, usize) {
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    let expected_limit = limit.unwrap_or(50);
    loop {
        let page: GraphNeighborsPageV1 = engine
            .graph_neighbors(root, depth, direction, view, limit, cursor.as_deref())
            .expect("graph_neighbors page");
        assert_eq!(page.schema_version, 1);
        assert!(page.nodes.len() <= expected_limit);
        pages += 1;
        all.extend(page.nodes);
        if page.complete {
            assert_eq!(page.truncation_reason, None);
            assert_eq!(page.next_cursor, None);
            break;
        }
        assert_eq!(page.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
        let next = page.next_cursor.expect("next_cursor must be present on ResultLimit");
        assert!(next.starts_with("fdbgc1."), "expected fdbgc1. cursor, got {next}");
        assert!(next.len() <= 2048);
        cursor = Some(next);
        assert!(pages <= 200, "pagination loop safety bound");
    }
    (all, pages)
}

fn explicit_expand_request(
    seeds: &[&str],
    direction: TraversalDirection,
    max_depth: u32,
    result_limit: u32,
    max_work_units: u64,
) -> GraphExpandRequestV1 {
    GraphExpandRequestV1::new(
        GraphSeedV1::Explicit {
            schema_version: 1,
            logical_ids: seeds.iter().map(|s| IdSpace::logical(*s)).collect(),
        },
        direction,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        },
        max_depth,
        result_limit,
        max_work_units,
    )
}

// ===========================================================================
// 1. `graph.neighbors` direct-keyset completeness (49, 50, 51, 100, 150, 250, 2600)
// ===========================================================================

#[test]
fn graph_neighbors_direct_completeness_matrix_across_directions_and_limits() {
    for direction in
        [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
    {
        for count in [49usize, 50, 51, 100, 150, 250] {
            let dir = TempDir::new().unwrap();
            let engine = open_fast(&db_path(&dir, &format!("star-{direction:?}-{count}")));
            build_star(&engine, "ROOT", count, direction);

            let (nodes, pages) = collect_all_neighbor_pages(
                &engine,
                "ROOT",
                1,
                direction,
                &ReadView::default(),
                Some(50),
            );
            let expected_pages = if count == 0 { 1 } else { count.div_ceil(50) };
            assert_eq!(pages, expected_pages, "direction={direction:?} count={count}");
            assert_eq!(nodes.len(), count, "direction={direction:?} count={count}");

            let ids: Vec<String> = nodes.iter().map(|n| n.logical_id.clone()).collect();
            let expected: Vec<String> = (0..count).map(|i| format!("nbr-{i:04}")).collect();
            assert_eq!(ids, expected, "deterministic ascending logical_id order");
            let uniq: HashSet<&str> = ids.iter().map(String::as_str).collect();
            assert_eq!(uniq.len(), count, "zero duplicates");

            engine.close().unwrap();
        }
    }
}

fn assert_direct_2600_neighbors_bypasses_cte_cap(direction: TraversalDirection) {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, &format!("star-2600-{direction:?}")));
    build_star(&engine, "ROOT", 2600, direction);

    // limit = 50 -> 52 exact pages
    let (nodes_50, pages_50) =
        collect_all_neighbor_pages(&engine, "ROOT", 1, direction, &ReadView::default(), Some(50));
    assert_eq!(pages_50, 52, "2600 / 50 = 52 pages ({direction:?})");
    assert_eq!(nodes_50.len(), 2600);
    let expected: Vec<String> = (0..2600).map(|i| format!("nbr-{i:04}")).collect();
    assert_eq!(nodes_50.iter().map(|n| n.logical_id.clone()).collect::<Vec<_>>(), expected);

    // limit = 250 -> 11 pages (10 * 250 + 100)
    let (nodes_250, pages_250) =
        collect_all_neighbor_pages(&engine, "ROOT", 1, direction, &ReadView::default(), Some(250));
    assert_eq!(pages_250, 11, "2600 / 250 = 11 pages ({direction:?})");
    assert_eq!(nodes_250.len(), 2600);
    assert_eq!(nodes_250.iter().map(|n| n.logical_id.clone()).collect::<Vec<_>>(), expected);

    engine.close().unwrap();
}

#[test]
fn graph_neighbors_direct_2600_outgoing_bypasses_cte_cap() {
    assert_direct_2600_neighbors_bypasses_cte_cap(TraversalDirection::Outgoing);
}

#[test]
fn graph_neighbors_direct_2600_incoming_bypasses_cte_cap() {
    assert_direct_2600_neighbors_bypasses_cte_cap(TraversalDirection::Incoming);
}

#[test]
fn graph_neighbors_direct_2600_both_bypasses_cte_cap() {
    assert_direct_2600_neighbors_bypasses_cte_cap(TraversalDirection::Both);
}

#[test]
fn graph_neighbors_rejects_invalid_limits() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "invalid-limits"));
    engine.write(&[node("ROOT", "root", "root")]).unwrap();

    for bad_limit in [0usize, 251, usize::MAX] {
        let err = engine
            .graph_neighbors(
                "ROOT",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(bad_limit),
                None,
            )
            .unwrap_err();
        assert!(
            matches!(err, EngineError::InvalidArgument { .. }),
            "limit={bad_limit} must fail InvalidArgument, got {err:?}"
        );
    }
    engine.close().unwrap();
}

// ===========================================================================
// 2. `cte_cap = 2500` saturation & sentinel probes (depth 2..=3, 2500 vs 2501, search_expand)
// ===========================================================================

#[test]
fn graph_neighbors_depth2_and_depth3_cte_cap_saturation_reports_cte_cap_even_below_50_unique_nodes()
{
    // Depth 2: 40 unique nodes M_0..M_39, ROOT -> all 40 (40 rows), each M_i -> 70 parallel edges
    // to other M_j (2800+ CTE rows), collapsing to only 40 (< 50) unique nodes!
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "cte-cap-collapse"));
    let mut writes = vec![node("ROOT", "root", "root")];
    for i in 0..40 {
        writes.push(node(&format!("M-{i:02}"), "fact", "mid"));
        writes.push(edge(&format!("r-{i:02}"), "rel", "ROOT", &format!("M-{i:02}")));
    }
    // Complete graph among M_0..M_39 (40 * 39 = 1560 depth-2 edges) with 2 parallel edges each
    // -> 40 + 3120 > 2500 CTE rows at depth 2, collapsing to only 40 unique nodes!
    for i in 0..40 {
        for j in 0..40 {
            if i == j {
                continue;
            }
            for k in 0..2 {
                writes.push(edge(
                    &format!("m-{i:02}-{j:02}-{k}"),
                    "rel",
                    &format!("M-{i:02}"),
                    &format!("M-{j:02}"),
                ));
            }
        }
    }
    write_batched(&engine, &writes);

    for depth in [2u32, 3u32] {
        let page = engine
            .graph_neighbors(
                "ROOT",
                depth,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(50),
                None,
            )
            .expect("depth 2/3 cte_cap page");
        assert!(page.nodes.len() <= 40, "only 40 unique non-root nodes exist");
        assert!(!page.complete, "depth={depth} must be complete=false on cte_cap saturation");
        assert_eq!(page.truncation_reason, Some(GraphTruncationReasonV1::CteCap));
        assert_eq!(page.next_cursor, None, "CteCap must not emit a cursor");
    }

    engine.close().unwrap();
}

#[test]
fn graph_neighbors_depth2_exact_2500_vs_2501_cte_boundary() {
    // SQLite counts anchor row inside LIMIT 2501:
    // - 2499 parallel edges ROOT -> A: 1 anchor + 2499 recursive = 2500 rows -> NOT truncated!
    // - 2500 parallel edges ROOT -> A: 1 anchor + 2500 recursive = 2501 rows -> CteCap!
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "cte-boundary"));
    let mut writes = vec![node("ROOT", "root", "root"), node("A", "fact", "only neighbor")];
    for idx in 0..2499 {
        writes.push(edge(&format!("p-{idx:04}"), "rel", "ROOT", "A"));
    }
    write_batched(&engine, &writes);

    let at_2500 = engine
        .graph_neighbors(
            "ROOT",
            2,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            None,
        )
        .expect("exact 2500 cte rows");
    assert_eq!(at_2500.nodes.len(), 1);
    assert_eq!(at_2500.nodes[0].logical_id, "A");
    assert!(at_2500.complete, "exact 2500 CTE rows (1 anchor + 2499 edges) must NOT truncate");
    assert_eq!(at_2500.truncation_reason, None);
    assert_eq!(at_2500.next_cursor, None);

    // Add 1 more edge -> 1 anchor + 2500 edges = 2501 CTE rows -> CteCap!
    engine.write(&[edge("p-2499", "rel", "ROOT", "A")]).unwrap();
    let at_2501 = engine
        .graph_neighbors(
            "ROOT",
            2,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(50),
            None,
        )
        .expect("exact 2501 cte rows");
    assert_eq!(at_2501.nodes.len(), 1);
    assert!(!at_2501.complete, "2501 CTE rows must report complete=false");
    assert_eq!(at_2501.truncation_reason, Some(GraphTruncationReasonV1::CteCap));
    assert_eq!(at_2501.next_cursor, None);

    engine.close().unwrap();
}

#[test]
fn search_expand_reports_cte_cap_including_zero_expanded_and_result_limit_without_conflating_search_limit(
) {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "search-expand-truthfulness"));

    // Case A: search_limit truncates search hits (10 docs, search_limit=2), BFS has only 1 neighbor
    // -> complete MUST be true (search_limit is NOT BFS truncation).
    let mut writes = Vec::new();
    for i in 0..10 {
        writes.push(node(&format!("sl-hit-{i}"), "doc", "xylophone alpha marker"));
    }
    writes.push(node("sl-nbr", "doc", "plain neighbor"));
    writes.push(edge("sl-e", "rel", "sl-hit-0", "sl-nbr"));
    write_batched(&engine, &writes);

    let sl_res = engine
        .search_expand_with_limit("xylophone alpha", None, 1, 2, None)
        .expect("search_expand search_limit");
    assert_eq!(sl_res.search_hits.len(), 2);
    assert!(sl_res.complete, "search_limit alone must not mark BFS incomplete");
    assert_eq!(sl_res.truncation_reason, None);

    // Case B: single search hit with 60 direct neighbors -> hits BFS cap=50 -> ResultLimit
    let mut b_writes = vec![node("cap-root", "doc", "quasar unique caproot")];
    for i in 0..60 {
        let id = format!("cap-n-{i:02}");
        b_writes.push(node(&id, "doc", "leaf body"));
        b_writes.push(edge(&format!("cap-e-{i:02}"), "rel", "cap-root", &id));
    }
    write_batched(&engine, &b_writes);
    let cap_res = engine
        .search_expand_with_limit("quasar unique caproot", None, 1, 5, None)
        .expect("search_expand cap50");
    assert_eq!(cap_res.expanded.len(), 50);
    assert!(!cap_res.complete);
    assert_eq!(cap_res.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));

    // Case C: CTE saturation collapsing to 0 expanded nodes (both nodes are in search_hits,
    // connected by 2500 parallel edges so BFS hits 2501 CTE rows while expanded is empty!).
    let mut c_writes = vec![
        node("zero-a", "doc", "zephyr sentinel token"),
        node("zero-b", "doc", "zephyr sentinel token"),
    ];
    for i in 0..2500 {
        c_writes.push(edge(&format!("zero-e-{i:04}"), "rel", "zero-a", "zero-b"));
    }
    write_batched(&engine, &c_writes);
    let cte_zero_res = engine
        .search_expand_with_limit("zephyr sentinel token", None, 2, 10, None)
        .expect("search_expand cte zero expanded");
    assert_eq!(cte_zero_res.search_hits.len(), 2);
    assert!(cte_zero_res.expanded.is_empty(), "all reached nodes are already search hits");
    assert!(!cte_zero_res.complete, "CTE saturation with 0 expanded nodes must be complete=false");
    assert_eq!(cte_zero_res.truncation_reason, Some(GraphTruncationReasonV1::CteCap));

    engine.close().unwrap();
}

// ===========================================================================
// 3. `EXPLAIN QUERY PLAN` indexed lookup checks
// ===========================================================================

#[test]
fn explain_graph_neighbors_uses_indexes_for_all_directions_at_depth1_and_depth2() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "explain-matrix");
    {
        let engine = open_fast(&path);
        build_star(&engine, "ROOT", 100, TraversalDirection::Both);
        engine.close().unwrap();
    }

    type AfterCursor<'a> = (u32, &'a str, &'a str);
    let sqlite_version = rusqlite::version();
    let after_cases: [(&str, Option<AfterCursor<'_>>); 2] =
        [("after=None", None), ("after=Some", Some((1, "nbr-0050", "")))];

    for (phase, run_analyze) in [("pre-ANALYZE", false), ("post-ANALYZE", true)] {
        if run_analyze {
            let conn = rusqlite::Connection::open(&path).expect("open for ANALYZE");
            conn.execute_batch("ANALYZE;").expect("ANALYZE");
        }
        let engine = open_fast(&path);
        for depth in [1u32, 2u32] {
            for direction in [
                TraversalDirection::Outgoing,
                TraversalDirection::Incoming,
                TraversalDirection::Both,
            ] {
                for (after_label, after) in after_cases {
                    let plan = engine
                        .explain_graph_neighbors_after_for_test("ROOT", depth, direction, after)
                        .expect("explain");
                    let joined = plan.join("\n");
                    eprintln!(
                        "[EQP sqlite={sqlite_version} {phase} depth={depth} dir={direction:?} {after_label}]\n{joined}"
                    );

                    // Never allow table scans or index scans on `canonical_edges` (`e`) or `next_n`.
                    let has_edge_scan = plan.iter().any(|line| {
                        line.contains("SCAN e ")
                            || line.ends_with("SCAN e")
                            || line.contains("SCAN canonical_edges")
                    });
                    let has_next_node_scan = plan
                        .iter()
                        .any(|line| line.contains("SCAN next_n ") || line.ends_with("SCAN next_n"));
                    assert!(
                        !has_edge_scan,
                        "{phase} depth={depth} dir={direction:?} {after_label} must NOT scan edges (`SCAN e` / `SCAN e USING INDEX`):\n{joined}"
                    );
                    assert!(
                        !has_next_node_scan,
                        "{phase} depth={depth} dir={direction:?} {after_label} must NOT scan `next_n`:\n{joined}"
                    );

                    if depth == 1 {
                        let has_from_seek = plan.iter().any(|line| {
                            line.contains(
                                "SEARCH e USING INDEX canonical_edges_scope_from_active_idx (scope=? AND from_id=?)",
                            ) || line.contains(
                                "SEARCH e USING COVERING INDEX canonical_edges_scope_from_active_idx (scope=? AND from_id=?)",
                            )
                        });
                        let has_to_seek = plan.iter().any(|line| {
                            line.contains(
                                "SEARCH e USING INDEX canonical_edges_scope_to_active_idx (scope=? AND to_id=?)",
                            ) || line.contains(
                                "SEARCH e USING COVERING INDEX canonical_edges_scope_to_active_idx (scope=? AND to_id=?)",
                            )
                        });
                        let has_next_node_seek = plan.iter().any(|line| {
                            line.contains(
                                "SEARCH next_n USING INDEX canonical_nodes_scope_logical_active_idx (scope=? AND logical_id=?)",
                            )
                        });
                        match direction {
                            TraversalDirection::Outgoing => {
                                assert!(
                                    has_from_seek,
                                    "{phase} depth=1 Outgoing {after_label} must seek canonical_edges_scope_from_active_idx:\n{joined}"
                                );
                                assert!(
                                    !has_to_seek,
                                    "{phase} depth=1 Outgoing {after_label} must not touch canonical_edges_scope_to_active_idx:\n{joined}"
                                );
                            }
                            TraversalDirection::Incoming => {
                                assert!(
                                    has_to_seek,
                                    "{phase} depth=1 Incoming {after_label} must seek canonical_edges_scope_to_active_idx:\n{joined}"
                                );
                                assert!(
                                    !has_from_seek,
                                    "{phase} depth=1 Incoming {after_label} must not touch canonical_edges_scope_from_active_idx:\n{joined}"
                                );
                            }
                            TraversalDirection::Both => {
                                assert!(
                                    has_from_seek && has_to_seek,
                                    "{phase} depth=1 Both {after_label} must seek BOTH from_active and to_active edge indexes:\n{joined}"
                                );
                            }
                        }
                        assert!(
                            has_next_node_seek,
                            "{phase} depth=1 {direction:?} {after_label} must seek next_n via canonical_nodes_scope_logical_active_idx:\n{joined}"
                        );
                    } else {
                        let has_index_seek = plan.iter().any(|line| {
                            line.contains("SEARCH e USING")
                                && line.contains("INDEX")
                                && line.contains("canonical_edges_scope_")
                        });
                        assert!(
                            has_index_seek,
                            "{phase} depth={depth} dir={direction:?} {after_label} must use an indexed seek on canonical_edges:\n{joined}"
                        );
                    }
                }
            }
        }
        engine.close().unwrap();
    }
}

// ===========================================================================
// 4. D01 scope-partitioned watermark invariance, coalescing=1, open_readonly, valid_as_of
// ===========================================================================

#[test]
fn graph_neighbors_disjoint_scope_write_succeeds_while_same_scope_write_and_coalescing_drift() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "d01-watermarks");

    // Populate tenant:a with 10 neighbors, then close and populate tenant:c.
    {
        let eng_a = open_scoped(&path, ScopePolicy::single("tenant:a"));
        build_star(&eng_a, "ROOT", 10, TraversalDirection::Outgoing);
        eng_a.close().unwrap();
    }
    {
        let eng_c = open_scoped(&path, ScopePolicy::single("tenant:c"));
        eng_c.write(&[node("c-init", "fact", "c init")]).unwrap();
        eng_c.close().unwrap();
    }

    // Page 1 on tenant:a with limit=4
    let cursor1 = {
        let eng_a = open_scoped(&path, ScopePolicy::single("tenant:a"));
        let p1 = eng_a
            .graph_neighbors(
                "ROOT",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(4),
                None,
            )
            .expect("page 1");
        assert_eq!(p1.nodes.len(), 4);
        assert!(!p1.complete);
        let c = p1.next_cursor.clone().unwrap();
        eng_a.close().unwrap();
        c
    };

    // Mutate DISJOINT scope tenant:c between pages!
    {
        let eng_c = open_scoped(&path, ScopePolicy::single("tenant:c"));
        eng_c
            .write(&[
                node("c-new", "fact", "disjoint write"),
                edge("c-e", "rel", "c-init", "c-new"),
            ])
            .unwrap();
        eng_c.close().unwrap();
    }

    // Reopen tenant:a -> Page 2 MUST SUCCEED despite disjoint-scope write!
    let eng_a = open_scoped(&path, ScopePolicy::single("tenant:a"));
    let p2 = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(4),
            Some(&cursor1),
        )
        .expect("disjoint-scope write must NOT invalidate tenant:a cursor");
    assert_eq!(p2.nodes.len(), 4);
    assert!(!p2.complete);
    let cursor2 = p2.next_cursor.clone().unwrap();

    // Simulate uncoalesced raw SQL (coalescing = 1) -> Page 3 MUST fail with StateDrifted!
    eng_a
        .execute_for_test(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1",
        )
        .unwrap();
    let coalescing_err = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(4),
            Some(&cursor2),
        )
        .unwrap_err();
    eng_a
        .execute_for_test(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1",
        )
        .unwrap();
    assert!(
        matches!(
            coalescing_err,
            EngineError::FrozenRead(ref e)
                if e.reason == FrozenReadErrorReason::StateDrifted && e.field_path == "/cursor"
        ),
        "coalescing=1 must return FrozenRead(StateDrifted at /cursor), got {coalescing_err:?}"
    );

    // Same-scope mutation on tenant:a -> Page 3 MUST fail with StateDrifted!
    eng_a.write(&[node("a-extra", "fact", "same scope drift")]).unwrap();
    let drift_err = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(4),
            Some(&cursor2),
        )
        .unwrap_err();
    assert!(
        matches!(
            drift_err,
            EngineError::FrozenRead(ref e)
                if e.reason == FrozenReadErrorReason::StateDrifted && e.field_path == "/cursor"
        ),
        "same-scope write must return FrozenRead(StateDrifted at /cursor), got {drift_err:?}"
    );

    eng_a.close().unwrap();
}

#[test]
fn graph_pagination_works_on_open_readonly_and_multi_scope_identical_logical_ids() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir, "readonly-and-multiscope");

    {
        let eng_a = open_scoped(&path, ScopePolicy::single("tenant:a"));
        let mut wa = vec![node("ROOT", "root", "root-a")];
        for i in 0..8 {
            let id = format!("shared-{i:02}");
            wa.push(node(&id, "fact", &format!("a-{i}")));
            wa.push(edge(&format!("ea-{i:02}"), "rel", "ROOT", &id));
        }
        eng_a.write(&wa).unwrap();
        eng_a.close().unwrap();
    }
    {
        let eng_b = open_scoped(&path, ScopePolicy::single("tenant:b"));
        let mut wb = vec![node("ROOT", "root", "root-b")];
        for i in 0..8 {
            let id = format!("shared-{i:02}");
            wb.push(node(&id, "fact", &format!("b-{i}")));
            wb.push(edge(&format!("eb-{i:02}"), "rel", "ROOT", &id));
        }
        eng_b.write(&wb).unwrap();
        eng_b.close().unwrap();
    }

    // Multi-scope read over ["tenant:a", "tenant:b"] returns all 16 rows (2 per logical_id),
    // ordered (logical_id ASC, scope ASC), with zero skips or duplicates across pages.
    let multi = open_scoped(&path, ScopePolicy::read_only(["tenant:b", "tenant:a"]));
    let (all, pages) = collect_all_neighbor_pages(
        &multi,
        "ROOT",
        1,
        TraversalDirection::Outgoing,
        &ReadView::default(),
        Some(5),
    );
    assert_eq!(pages, 4);
    assert_eq!(all.len(), 16);
    for i in 0..8 {
        let id = format!("shared-{i:02}");
        assert_eq!(all[i * 2].logical_id, id);
        assert_eq!(all[i * 2].body, format!("a-{i}"));
        assert_eq!(all[i * 2 + 1].logical_id, id);
        assert_eq!(all[i * 2 + 1].body, format!("b-{i}"));
    }
    multi.close().unwrap();

    // Engine::open_readonly pagination parity for both graph_neighbors and graph_expand
    let ro = Engine::open_readonly_with_choice_and_config(
        &path,
        EmbedderChoice::None,
        EngineConfig {
            scope_policy: ScopePolicy::read_only(["tenant:a"]),
            ..EngineConfig::default()
        },
    )
    .expect("open readonly")
    .engine;
    let (ro_nodes, ro_pages) = collect_all_neighbor_pages(
        &ro,
        "ROOT",
        1,
        TraversalDirection::Outgoing,
        &ReadView::default(),
        Some(3),
    );
    assert_eq!(ro_pages, 3);
    assert_eq!(ro_nodes.len(), 8);

    let mut req = explicit_expand_request(&["ROOT"], TraversalDirection::Outgoing, 1, 3, 100);
    let mut expanded = Vec::new();
    loop {
        let res = ro.graph_expand(&req).expect("ro graph_expand");
        assert_eq!(res.schema_version, 2);
        expanded.extend(res.targets.into_iter().map(|t| t.logical_id));
        if res.complete {
            assert_eq!(res.truncation_reason, None);
            assert_eq!(res.next_cursor, None);
            break;
        }
        assert_eq!(res.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
        req = req.with_cursor(res.next_cursor.unwrap());
    }
    assert_eq!(expanded.len(), 8);
    ro.close().unwrap();
}

#[test]
fn graph_neighbors_valid_as_of_none_pins_wall_clock_and_some_change_fails_mismatch() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "valid-as-of-pin"));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let expires_soon = now + 2;

    let mut writes = vec![node("ROOT", "root", "root")];
    for i in 0..6 {
        let id = format!("exp-{i:02}");
        writes.push(node_with_window(&id, "fact", "expiring", Some(0), Some(expires_soon)));
        writes.push(edge(&format!("e-{i:02}"), "rel", "ROOT", &id));
    }
    engine.write(&writes).unwrap();

    // Explicit valid_as_of: Some(1000) -> Some(2000) MUST fail with CursorMismatch
    let p1_fixed = engine
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView { valid_as_of: Some(1000), ..ReadView::default() },
            Some(2),
            None,
        )
        .unwrap();
    let c_fixed = p1_fixed.next_cursor.unwrap();
    let mismatch = engine
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView { valid_as_of: Some(2000), ..ReadView::default() },
            Some(2),
            Some(&c_fixed),
        )
        .unwrap_err();
    assert!(
        matches!(
            mismatch,
            EngineError::Page(ref e)
                if e.reason == PageErrorReason::CursorMismatch && e.field_path == "/cursor"
        ),
        "changing valid_as_of Some(1000)->Some(2000) must be CursorMismatch, got {mismatch:?}"
    );

    // valid_as_of: None pins Page 1's effective_valid_at so sleeping past `expires_soon`
    // STILL returns the remaining 4 nodes on pages 2..3!
    let p1 = engine
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(2),
            None,
        )
        .unwrap();
    assert_eq!(p1.nodes.len(), 2);
    let mut cursor = p1.next_cursor;
    let mut collected: Vec<String> = p1.nodes.into_iter().map(|n| n.logical_id).collect();

    std::thread::sleep(Duration::from_secs(3));
    while let Some(c) = cursor {
        let next_page = engine
            .graph_neighbors(
                "ROOT",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(2),
                Some(&c),
            )
            .expect("pinned effective_valid_at must keep paginating after wall clock advances");
        collected.extend(next_page.nodes.into_iter().map(|n| n.logical_id));
        cursor = next_page.next_cursor;
    }
    assert_eq!(collected, vec!["exp-00", "exp-01", "exp-02", "exp-03", "exp-04", "exp-05"]);
    engine.close().unwrap();
}

// ===========================================================================
// 5. `graph.expand` pagination (49/50/51/150, depth 2..=3, eviction, filtered #51, evidence)
// ===========================================================================

#[test]
fn graph_expand_pagination_completeness_at_49_50_51_and_150_targets() {
    for count in [49usize, 50, 51, 150] {
        let dir = TempDir::new().unwrap();
        let engine = open_fast(&db_path(&dir, &format!("expand-{count}")));
        build_star(&engine, "ROOT", count, TraversalDirection::Outgoing);

        for page_limit in [20u32, 50u32] {
            let mut req = explicit_expand_request(
                &["ROOT"],
                TraversalDirection::Outgoing,
                1,
                page_limit,
                10_000,
            );
            let mut collected = Vec::new();
            let mut pages = 0usize;
            loop {
                let res = engine.graph_expand(&req).expect("graph_expand page");
                assert_eq!(res.schema_version, 2);
                assert!(res.targets.len() <= page_limit as usize);
                pages += 1;
                collected.extend(res.targets.into_iter().map(|t| t.logical_id));
                if res.complete {
                    assert_eq!(res.truncation_reason, None);
                    assert_eq!(res.next_cursor, None);
                    break;
                }
                assert_eq!(res.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
                let next = res.next_cursor.expect("next_cursor required");
                assert!(next.starts_with("fdbgc1."));
                req = req.with_cursor(next);
            }
            assert_eq!(pages, count.div_ceil(page_limit as usize));
            let expected: Vec<String> = (0..count).map(|i| format!("nbr-{i:04}")).collect();
            assert_eq!(collected, expected, "count={count} limit={page_limit}");
        }
        engine.close().unwrap();
    }
}

#[test]
fn graph_expand_multi_seed_depth3_preserves_intermediate_nodes_and_handles_eviction_safely() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "expand-multiseed-d3"));
    // Two seeds S0, S1; S0 reaches depth-1 intermediates M0..M2, each leading to depth-2 D2_i
    // and depth-3 D3_i; S1 also reaches M0 and D2_0 (testing already_emitted suppression and
    // worst_candidate_id removal safety!).
    let mut writes = vec![node("S0", "seed", "seed 0"), node("S1", "seed", "seed 1")];
    for i in 0..3 {
        let m = format!("M{i}");
        let d2 = format!("D2-{i}");
        let d3 = format!("D3-{i}");
        writes.push(node(&m, "fact", "mid"));
        writes.push(node(&d2, "fact", "hop2"));
        writes.push(node(&d3, "fact", "hop3"));
        writes.push(edge(&format!("e-s0-m{i}"), "rel", "S0", &m));
        writes.push(edge(&format!("e-m{i}-d2"), "rel", &m, &d2));
        writes.push(edge(&format!("e-d2-d3-{i}"), "rel", &d2, &d3));
        // Secondary longer/later paths from S1 to already-emitted nodes
        writes.push(edge(&format!("e-s1-m{i}"), "rel", "S1", &m));
        writes.push(edge(&format!("e-s1-d2-{i}"), "rel", "S1", &d2));
    }
    engine.write(&writes).unwrap();

    // Unpaginated full oracle (limit = 50)
    let full = engine
        .graph_expand(&explicit_expand_request(
            &["S0", "S1"],
            TraversalDirection::Outgoing,
            3,
            50,
            1_000,
        ))
        .unwrap();
    assert!(full.complete);
    assert_eq!(full.targets.len(), 9);
    let expected_ids: Vec<String> = full.targets.iter().map(|t| t.logical_id.clone()).collect();

    // Paginate with result_limit = 2 -> must visit M0..M2 on earlier pages yet STILL traverse
    // through M0..M2 to reach D2-* and D3-* on later pages without duplicating M0..M2 via S1!
    let mut req = explicit_expand_request(&["S0", "S1"], TraversalDirection::Outgoing, 3, 2, 1_000);
    let mut paged_ids = Vec::new();
    let mut pages = 0usize;
    loop {
        let res = engine.graph_expand(&req).expect("multiseed page");
        pages += 1;
        paged_ids.extend(res.targets.into_iter().map(|t| t.logical_id));
        if res.complete {
            assert_eq!(res.truncation_reason, None);
            assert_eq!(res.next_cursor, None);
            break;
        }
        req = req.with_cursor(res.next_cursor.unwrap());
        assert!(pages <= 20);
    }
    assert_eq!(paged_ids, expected_ids, "paginated order must exactly match full oracle");
    engine.close().unwrap();
}

#[test]
fn graph_expand_filtered_51st_edge_does_not_cause_false_incomplete() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "expand-filtered-51"));
    let mut writes = vec![node("ROOT", "root", "root")];
    for i in 0..50 {
        let id = format!("ok-{i:02}");
        let mut p = PropertyMap::new();
        p.insert("keep".into(), PropertyValue::Bool(true));
        writes.push(node_with_props(&id, "fact", "keep", p));
        writes.push(edge(&format!("e-ok-{i:02}"), "rel", "ROOT", &id));
    }
    // 51st node filtered out by target_kinds, 52nd filtered out by target_predicates,
    // 53rd edge filtered out by edge_predicates.
    writes.push(node("skip-kind", "other", "skip"));
    writes.push(edge("e-skip-kind", "rel", "ROOT", "skip-kind"));

    let mut drop_p = PropertyMap::new();
    drop_p.insert("keep".into(), PropertyValue::Bool(false));
    writes.push(node_with_props("skip-prop", "fact", "skip", drop_p));
    writes.push(edge("e-skip-prop", "rel", "ROOT", "skip-prop"));

    let mut ok_p = PropertyMap::new();
    ok_p.insert("keep".into(), PropertyValue::Bool(true));
    let mut bad_ep = PropertyMap::new();
    bad_ep.insert("allow".into(), PropertyValue::Bool(false));
    writes.push(node_with_props("skip-edge-prop", "fact", "skip", ok_p));
    writes.push(edge_with_props("e-skip-ep", "rel", "ROOT", "skip-edge-prop", bad_ep));
    write_batched(&engine, &writes);

    let req = explicit_expand_request(&["ROOT"], TraversalDirection::Outgoing, 1, 50, 1_000)
        .with_target_kinds(vec!["fact".into()])
        .with_target_predicates(vec![PropertyPredicate::Compare {
            key: "keep".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::Bool(true),
        }]);
    let res = engine.graph_expand(&req).unwrap();
    // Note: skip-edge-prop has no edge predicate yet -> add one edge predicate test below;
    // first verify with 51 eligible nodes -> incomplete, then filter skip-edge-prop out -> complete!
    assert_eq!(res.targets.len(), 50);
    assert!(!res.complete, "skip-edge-prop was eligible without edge_predicate");

    // Now add edge_predicate requiring allow != false -> only 50 eligible targets remain!
    let mut ok_ep = PropertyMap::new();
    ok_ep.insert("allow".into(), PropertyValue::Bool(true));
    let mut e_updates = Vec::new();
    for i in 0..50 {
        e_updates.push(edge_with_props(
            &format!("e-ok-{i:02}"),
            "rel",
            "ROOT",
            &format!("ok-{i:02}"),
            ok_ep.clone(),
        ));
    }
    engine.write(&e_updates).unwrap();

    let req2 = req.with_edge_predicates(vec![PropertyPredicate::Compare {
        key: "allow".into(),
        op: PropertyComparisonOp::Eq,
        value: PropertyValue::Bool(true),
    }]);
    let res2 = engine.graph_expand(&req2).unwrap();
    assert_eq!(res2.targets.len(), 50);
    assert!(res2.complete, "filtered-out 51st/52nd/53rd edges must NOT trigger complete=false");
    assert_eq!(res2.truncation_reason, None);
    assert_eq!(res2.next_cursor, None);
    engine.close().unwrap();
}

#[test]
fn graph_expand_frozen_with_evidence_paginates_and_resolves_all_pages() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "expand-evidence-pages"));
    let source_body = "canonical slice50 evidence source";
    let digest_hex: String =
        Sha256::digest(source_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("sv-1").unwrap(),
            SourceRevisionId::new("sr-1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest_hex.clone()).unwrap(),
        )
    };
    let mut writes = vec![
        PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some("source-doc".into()),
            kind: "document".into(),
            body: source_body.into(),
            source_id: src(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("sr-1").unwrap(),
                SourceVersionId::new("sv-1").unwrap(),
            ),
            properties: None,
        }),
        PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some("ROOT".into()),
            kind: "claim".into(),
            body: "root claim".into(),
            source_id: src(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: derived("root-r1"),
            properties: None,
        }),
    ];
    for i in 0..7 {
        let id = format!("nbr-{i:04}");
        writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some(id.clone()),
            kind: "claim".into(),
            body: format!("claim {i}"),
            source_id: src(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: derived(&format!("node-r-{i}")),
            properties: None,
        }));
        writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
            kind: "supports".into(),
            from: "ROOT".into(),
            to: id,
            source_id: src(),
            logical_id: Some(format!("e-{i:04}")),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            provenance: derived(&format!("edge-r-{i}")),
            properties: None,
        }));
    }
    engine.write(&writes).unwrap();

    let ctx = ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap();
    let frozen = engine.freeze_read_context(&ctx).unwrap();

    let mut req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("ROOT")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Frozen { schema_version: 1, context: frozen.clone() },
        1,
        3,
        1_000,
    )
    .with_evidence(true);

    let mut seen_ids = Vec::new();
    let mut pages = 0usize;
    loop {
        let res = engine.graph_expand(&req).expect("frozen evidence page");
        pages += 1;
        let sidecar = res.evidence.as_ref().expect("evidence sidecar present");
        assert_eq!(sidecar.entries.len(), res.targets.len());
        for (idx, entry) in sidecar.entries.iter().enumerate() {
            assert_eq!(entry.target_index as usize, idx);
            let resolved_node = engine
                .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                    schema_version: 1,
                    evidence_ref: entry.target_evidence_ref.clone(),
                    context: frozen.clone(),
                })
                .expect("resolve target evidence on paginated result");
            assert_eq!(resolved_node.artifact_revision_id, entry.target_artifact_revision_id);
            let resolved_edge = engine
                .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
                    schema_version: 1,
                    evidence_ref: entry.terminal_edge_evidence_ref.clone(),
                    context: frozen.clone(),
                })
                .expect("resolve edge evidence on paginated result");
            assert_eq!(
                resolved_edge.artifact_revision_id,
                entry.terminal_edge_artifact_revision_id
            );
        }
        seen_ids.extend(res.targets.into_iter().map(|t| t.logical_id));
        if res.complete {
            assert_eq!(res.truncation_reason, None);
            assert_eq!(res.next_cursor, None);
            break;
        }
        req = req.with_cursor(res.next_cursor.unwrap());
    }
    assert_eq!(pages, 3);
    assert_eq!(seen_ids.len(), 7);
    engine.close().unwrap();
}

#[test]
fn graph_expand_max_work_units_overflow_remains_fail_closed_bound_exceeded() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "expand-work-bound"));
    build_star(&engine, "ROOT", 10, TraversalDirection::Outgoing);

    let req = explicit_expand_request(&["ROOT"], TraversalDirection::Outgoing, 1, 5, 5);
    let err = engine.graph_expand(&req).unwrap_err();
    assert!(
        matches!(
            err,
            EngineError::GraphExpansion(ref e)
                if e.reason == GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded
                    && e.field_path == "/maxWorkUnits"
        ),
        "expected GraphExpansionBoundExceeded at /maxWorkUnits, got {err:?}"
    );
    engine.close().unwrap();
}

// ===========================================================================
// 6. Full cursor tamper, oversize, cross-DB/op/scope & param mismatch matrix
// ===========================================================================

fn flip_last_hex_char(s: &str) -> String {
    let mut bytes = s.as_bytes().to_vec();
    let last = bytes.last_mut().unwrap();
    *last = if *last == b'0' { b'1' } else { b'0' };
    String::from_utf8(bytes).unwrap()
}

#[test]
fn graph_cursor_tamper_oversize_cross_db_cross_op_cross_scope_and_mismatch_fail_closed() {
    let dir = TempDir::new().unwrap();
    let path_a = db_path(&dir, "cursor-sec-a");
    let path_b = db_path(&dir, "cursor-sec-b");

    // Populate tenant:a, tenant:b on path_a sequentially, and tenant:a on path_b.
    {
        let eng = open_scoped(&path_a, ScopePolicy::single("tenant:a"));
        build_star(&eng, "ROOT", 10, TraversalDirection::Outgoing);
        eng.close().unwrap();
    }
    {
        let eng = open_scoped(&path_a, ScopePolicy::single("tenant:b"));
        build_star(&eng, "ROOT", 10, TraversalDirection::Outgoing);
        eng.close().unwrap();
    }
    let eng_a = open_scoped(&path_a, ScopePolicy::single("tenant:a"));
    let eng_b = open_scoped(&path_b, ScopePolicy::single("tenant:a"));
    build_star(&eng_b, "ROOT", 10, TraversalDirection::Outgoing);

    // Mint valid neighbors cursor and valid expand cursor on eng_a
    let nbr_p1 = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(3),
            None,
        )
        .unwrap();
    let nbr_cursor = nbr_p1.next_cursor.unwrap();

    let exp_req = explicit_expand_request(&["ROOT"], TraversalDirection::Outgoing, 1, 3, 1_000);
    let exp_p1 = eng_a.graph_expand(&exp_req).unwrap();
    let exp_cursor = exp_p1.next_cursor.unwrap();

    // 1. Malformed cursors (empty, wrong prefix, wrong segment count, uppercase, trailing bytes)
    let malformed_cases = [
        String::new(),
        "fdbpg1.00.00".to_string(),
        "fdbgc1.00.00".to_string(),
        format!("{nbr_cursor}.extra"),
        nbr_cursor.to_uppercase(),
        format!("{nbr_cursor}00"),
    ];
    for bad in &malformed_cases {
        let e1 = eng_a
            .graph_neighbors(
                "ROOT",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(3),
                Some(bad),
            )
            .unwrap_err();
        assert!(
            matches!(
                e1,
                EngineError::Page(ref e)
                    if e.reason == PageErrorReason::CursorMalformed && e.field_path == "/cursor"
            ),
            "neighbors malformed `{bad}` -> {e1:?}"
        );
        let e2 = eng_a.graph_expand(&exp_req.clone().with_cursor(bad.clone())).unwrap_err();
        assert!(
            matches!(
                e2,
                EngineError::Page(ref e)
                    if e.reason == PageErrorReason::CursorMalformed && e.field_path == "/cursor"
            ),
            "expand malformed `{bad}` -> {e2:?}"
        );
    }

    // 2. Oversize (> 2048 B) on direct Rust AND wire JSON round-trip
    let oversize = "a".repeat(2049);
    let e_nbr_big = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(3),
            Some(&oversize),
        )
        .unwrap_err();
    assert!(matches!(
        e_nbr_big,
        EngineError::Page(ref e)
            if e.reason == PageErrorReason::CursorTooLarge && e.field_path == "/cursor"
    ));
    let wire_oversize_bytes =
        encode_graph_expand_request_v1(&exp_req.clone().with_cursor(oversize.clone())).unwrap();
    let decoded_oversize = decode_graph_expand_request_v1(&wire_oversize_bytes).unwrap();
    let e_exp_big = eng_a.graph_expand(&decoded_oversize).unwrap_err();
    assert!(matches!(
        e_exp_big,
        EngineError::Page(ref e)
            if e.reason == PageErrorReason::CursorTooLarge && e.field_path == "/cursor"
    ));

    // 3. Bit-flip ciphertext and bit-flip MAC -> CursorAuthenticationFailed
    let parts: Vec<&str> = nbr_cursor.split('.').collect();
    assert_eq!(parts.len(), 4);
    let bad_ct = format!("{}.{}.{}.{}", parts[0], parts[1], flip_last_hex_char(parts[2]), parts[3]);
    let bad_mac =
        format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], flip_last_hex_char(parts[3]));
    for tampered in [bad_ct, bad_mac] {
        let err = eng_a
            .graph_neighbors(
                "ROOT",
                1,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                Some(3),
                Some(&tampered),
            )
            .unwrap_err();
        assert!(
            matches!(
                err,
                EngineError::Page(ref e)
                    if e.reason == PageErrorReason::CursorAuthenticationFailed
                        && e.field_path == "/cursor"
            ),
            "tampered cursor must fail auth, got {err:?}"
        );
    }

    // 4. Cross-scope reuse (tenant:a cursor on tenant:b readonly engine) -> CursorAuthenticationFailed
    let eng_a_other_scope = Engine::open_readonly_with_choice_and_config(
        &path_a,
        EmbedderChoice::None,
        EngineConfig {
            scope_policy: ScopePolicy::read_only(["tenant:b"]),
            ..EngineConfig::default()
        },
    )
    .expect("open readonly tenant:b")
    .engine;
    let cross_scope = eng_a_other_scope
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(3),
            Some(&nbr_cursor),
        )
        .unwrap_err();
    assert!(matches!(
        cross_scope,
        EngineError::Page(ref e)
            if e.reason == PageErrorReason::CursorAuthenticationFailed && e.field_path == "/cursor"
    ));

    // 5. Cross-DB (different key) -> CursorAuthenticationFailed
    let cross_db = eng_b
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(3),
            Some(&nbr_cursor),
        )
        .unwrap_err();
    assert!(matches!(
        cross_db,
        EngineError::Page(ref e)
            if e.reason == PageErrorReason::CursorAuthenticationFailed && e.field_path == "/cursor"
    ));

    // 6. Cross-DB (cloned DB with rotated database_id, same MAC key) -> DatabaseMismatch
    let cloned_path = db_path(&dir, "cursor-sec-cloned");
    eng_a_other_scope.close().unwrap();
    eng_b.close().unwrap();
    eng_a.close().unwrap();
    std::fs::copy(&path_a, &cloned_path).unwrap();
    let eng_cloned = open_scoped(&cloned_path, ScopePolicy::single("tenant:a"));
    eng_cloned
        .execute_for_test(
            "UPDATE _fathomdb_open_state SET value = '0123456789abcdef0123456789abcdef' WHERE key = '_fathomdb_database_id'",
        )
        .unwrap();
    let db_mismatch = eng_cloned
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(3),
            Some(&nbr_cursor),
        )
        .unwrap_err();
    assert!(
        matches!(
            db_mismatch,
            EngineError::Page(ref e)
                if e.reason == PageErrorReason::DatabaseMismatch && e.field_path == "/cursor"
        ),
        "expected DatabaseMismatch, got {db_mismatch:?}"
    );
    eng_cloned.close().unwrap();

    // Reopen eng_a for cross-op and param mismatch checks
    let eng_a = open_scoped(&path_a, ScopePolicy::single("tenant:a"));

    // 7. Cross-op reuse (expand <-> neighbors) -> CursorMismatch
    let cross_op_1 = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(3),
            Some(&exp_cursor),
        )
        .unwrap_err();
    assert!(matches!(
        cross_op_1,
        EngineError::Page(ref e)
            if e.reason == PageErrorReason::CursorMismatch && e.field_path == "/cursor"
    ));
    let cross_op_2 =
        eng_a.graph_expand(&exp_req.clone().with_cursor(nbr_cursor.clone())).unwrap_err();
    assert!(matches!(
        cross_op_2,
        EngineError::Page(ref e)
            if e.reason == PageErrorReason::CursorMismatch && e.field_path == "/cursor"
    ));

    // 8. Changed params -> CursorMismatch (limit, direction, edge_kinds, edge_predicates)
    let changed_limit = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(4),
            Some(&nbr_cursor),
        )
        .unwrap_err();
    assert!(matches!(
        changed_limit,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));
    let changed_dir = eng_a
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Both,
            &ReadView::default(),
            Some(3),
            Some(&nbr_cursor),
        )
        .unwrap_err();
    assert!(matches!(
        changed_dir,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));
    let changed_kinds = eng_a
        .graph_expand(
            &exp_req.clone().with_edge_kinds(vec!["rel".into()]).with_cursor(exp_cursor.clone()),
        )
        .unwrap_err();
    assert!(matches!(
        changed_kinds,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));
    let changed_preds = eng_a
        .graph_expand(
            &exp_req
                .clone()
                .with_edge_predicates(vec![PropertyPredicate::Compare {
                    key: "w".into(),
                    op: PropertyComparisonOp::Gt,
                    value: PropertyValue::Int(0),
                }])
                .with_cursor(exp_cursor.clone()),
        )
        .unwrap_err();
    assert!(matches!(
        changed_preds,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));
    let changed_target_preds = eng_a
        .graph_expand(
            &exp_req
                .clone()
                .with_target_predicates(vec![PropertyPredicate::Compare {
                    key: "k".into(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String("v".into()),
                }])
                .with_cursor(exp_cursor.clone()),
        )
        .unwrap_err();
    assert!(matches!(
        changed_target_preds,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));

    // Changing explicit valid_as_of Some(1000) -> Some(2000) on Current graph.expand -> CursorMismatch
    let exp_as_of_1000 = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("ROOT")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(
                ReadView { valid_as_of: Some(1000), ..ReadView::default() },
                SearchFilter::default(),
            )
            .unwrap(),
        },
        1,
        3,
        1_000,
    );
    let as_of_cursor = eng_a.graph_expand(&exp_as_of_1000).unwrap().next_cursor.unwrap();
    let exp_as_of_2000 = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("ROOT")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(
                ReadView { valid_as_of: Some(2000), ..ReadView::default() },
                SearchFilter::default(),
            )
            .unwrap(),
        },
        1,
        3,
        1_000,
    )
    .with_cursor(as_of_cursor);
    let changed_as_of = eng_a.graph_expand(&exp_as_of_2000).unwrap_err();
    assert!(matches!(
        changed_as_of,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));

    // 9. Swapped FrozenReadContextV1 token -> CursorMismatch
    let ctx = ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap();
    let frozen1 = eng_a.freeze_read_context(&ctx).unwrap();
    let f_req1 = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("ROOT")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Frozen { schema_version: 1, context: frozen1 },
        1,
        3,
        1_000,
    );
    let fp1 = eng_a.graph_expand(&f_req1).unwrap();
    let f_cursor = fp1.next_cursor.unwrap();
    // Freeze a second context with a different effective_valid_at (valid_as_of = Some(100)) -> token differs
    let ctx2 = ReadContextV1::new(
        ReadView { valid_as_of: Some(100), ..ReadView::default() },
        SearchFilter::default(),
    )
    .unwrap();
    let frozen2 = eng_a.freeze_read_context(&ctx2).unwrap();
    let f_req2 = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("ROOT")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Frozen { schema_version: 1, context: frozen2 },
        1,
        3,
        1_000,
    )
    .with_cursor(f_cursor);
    let swapped = eng_a.graph_expand(&f_req2).unwrap_err();
    assert!(matches!(
        swapped,
        EngineError::Page(ref e) if e.reason == PageErrorReason::CursorMismatch
    ));

    eng_a.close().unwrap();
}

#[test]
fn graph_cursor_mint_time_oversize_logical_id_fails_closed_bound_exceeded() {
    let dir = TempDir::new().unwrap();
    let engine = open_fast(&db_path(&dir, "mint-oversize"));
    let huge_id_1 = format!("a{}", "x".repeat(900));
    let huge_id_2 = format!("b{}", "y".repeat(900));
    engine
        .write(&[
            node("ROOT", "root", "root"),
            node(&huge_id_1, "fact", "1"),
            node(&huge_id_2, "fact", "2"),
            edge("e1", "rel", "ROOT", &huge_id_1),
            edge("e2", "rel", "ROOT", &huge_id_2),
        ])
        .unwrap();

    // Limit 1 forces minting a cursor carrying the 901-byte logical_id (> 971 B raw payload cap
    // once header + database_id + digests are included -> > 2048 B encoded!).
    let err_nbr = engine
        .graph_neighbors(
            "ROOT",
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
            Some(1),
            None,
        )
        .unwrap_err();
    assert!(
        matches!(
            err_nbr,
            EngineError::GraphExpansion(ref e)
                if e.reason == GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded
                    && e.field_path == "/nextCursor"
        ),
        "oversize neighbors cursor mint must fail GraphExpansionBoundExceeded at /nextCursor, got {err_nbr:?}"
    );

    let err_exp = engine
        .graph_expand(&explicit_expand_request(&["ROOT"], TraversalDirection::Outgoing, 1, 1, 100))
        .unwrap_err();
    assert!(
        matches!(
            err_exp,
            EngineError::GraphExpansion(ref e)
                if e.reason == GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded
                    && e.field_path == "/nextCursor"
        ),
        "oversize expand cursor mint must fail GraphExpansionBoundExceeded at /nextCursor, got {err_exp:?}"
    );

    engine.close().unwrap();
}

// ===========================================================================
// 7. Root `schemaVersion: 2` vs nested `schemaVersion: 1` & coherence matrix
// ===========================================================================

fn base_v2_response() -> Value {
    json!({
        "schemaVersion": 2,
        "seeds": [{
            "schemaVersion": 1,
            "logicalId": "seed-a",
            "seedOrdinal": 0,
            "queryScore": null
        }],
        "targets": [{
            "schemaVersion": 1,
            "logicalId": "target-c",
            "kind": "fact",
            "body": "target body",
            "writeCursor": "3",
            "origin": {
                "schemaVersion": 1,
                "seedLogicalId": "seed-a",
                "seedOrdinal": 0,
                "predecessorLogicalId": "seed-a",
                "targetLogicalId": "target-c",
                "hopCount": 1,
                "terminalEdgeKind": "supports",
                "terminalDirection": "outgoing"
            }
        }],
        "complete": true,
        "truncationReason": null,
        "nextCursor": null,
        "workUnits": "1",
        "degradationCodes": [],
        "explanation": null
    })
}

#[test]
fn codec_option_a_root_schema_v2_nested_v1_and_truncation_coherence_matrix() {
    let base = base_v2_response();
    let decoded = decode_graph_expand_result_v1(&serde_json::to_vec(&base).unwrap()).unwrap();
    assert_eq!(decoded.schema_version, 2);
    assert!(decoded.complete);
    assert_eq!(decoded.truncation_reason, None);
    assert_eq!(decoded.next_cursor, None);
    let reencoded = encode_graph_expand_result_v1(&decoded).unwrap();
    assert_eq!(decode_graph_expand_result_v1(&reencoded).unwrap(), decoded);

    // Root schemaVersion 1 or 3 must be rejected; nested schemaVersion 2 must be rejected.
    for (ptr, bad_ver) in [
        ("/schemaVersion", json!(1)),
        ("/schemaVersion", json!(3)),
        ("/seeds/0/schemaVersion", json!(2)),
        ("/targets/0/schemaVersion", json!(2)),
        ("/targets/0/origin/schemaVersion", json!(2)),
    ] {
        let mut v = base.clone();
        *v.pointer_mut(ptr).unwrap() = bad_ver;
        let err = decode_graph_expand_result_v1(&serde_json::to_vec(&v).unwrap()).unwrap_err();
        assert_eq!(err.reason, GraphExpansionErrorReasonV1::UnsupportedSchemaVersion);
        assert_eq!(err.field_path, ptr);
    }

    // Valid incomplete responses MUST succeed!
    for (reason_str, reason_enum, cursor) in [
        ("result_limit", GraphTruncationReasonV1::ResultLimit, json!("fdbgc1.aa.bb.cc")),
        ("work_limit", GraphTruncationReasonV1::WorkLimit, json!(null)),
        ("cte_cap", GraphTruncationReasonV1::CteCap, json!(null)),
    ] {
        let mut v = base.clone();
        v["complete"] = json!(false);
        v["truncationReason"] = json!(reason_str);
        v["nextCursor"] = cursor.clone();
        let res = decode_graph_expand_result_v1(&serde_json::to_vec(&v).unwrap())
            .expect("valid incomplete response must decode");
        assert!(!res.complete);
        assert_eq!(res.truncation_reason, Some(reason_enum));
        assert_eq!(res.next_cursor.as_deref(), cursor.as_str());
        let bytes = encode_graph_expand_result_v1(&res).unwrap();
        assert_eq!(decode_graph_expand_result_v1(&bytes).unwrap(), res);
    }

    // Incoherent tuples MUST fail with GraphCorrupt at exact field_path!
    let oversize_cursor = "x".repeat(2049);
    let incoherent_cases: Vec<(bool, Value, Value, &str)> = vec![
        (true, json!("result_limit"), json!(null), "/truncationReason"),
        (true, json!(null), json!("fdbgc1.aa.bb.cc"), "/nextCursor"),
        (false, json!(null), json!(null), "/truncationReason"),
        (false, json!("unknown_reason"), json!(null), "/truncationReason"),
        (false, json!("result_limit"), json!(null), "/nextCursor"),
        (false, json!("result_limit"), json!(""), "/nextCursor"),
        (false, json!("result_limit"), json!(oversize_cursor), "/nextCursor"),
        (false, json!("work_limit"), json!("fdbgc1.aa.bb.cc"), "/nextCursor"),
        (false, json!("cte_cap"), json!("fdbgc1.aa.bb.cc"), "/nextCursor"),
    ];
    for (complete, reason, cursor, expected_path) in incoherent_cases {
        let mut v = base.clone();
        v["complete"] = json!(complete);
        v["truncationReason"] = reason.clone();
        v["nextCursor"] = cursor.clone();
        let err = decode_graph_expand_result_v1(&serde_json::to_vec(&v).unwrap()).unwrap_err();
        assert_eq!(
            err.reason,
            GraphExpansionErrorReasonV1::GraphCorrupt,
            "complete={complete} reason={reason} cursor={cursor}"
        );
        assert_eq!(
            err.field_path, expected_path,
            "complete={complete} reason={reason} cursor={cursor}"
        );
    }

    // Request wire: non-string or JSON null `cursor` rejected as GraphContextInvalid at /cursor
    let req_bytes = encode_graph_expand_request_v1(&explicit_expand_request(
        &["seed-a"],
        TraversalDirection::Outgoing,
        1,
        10,
        100,
    ))
    .unwrap();
    let req_base: Value = serde_json::from_slice(&req_bytes).unwrap();
    for bad_cursor in [json!(null), json!(123), json!(true), json!([])] {
        let mut v = req_base.clone();
        v.as_object_mut().unwrap().insert("cursor".into(), bad_cursor.clone());
        let err = decode_graph_expand_request_v1(&serde_json::to_vec(&v).unwrap()).unwrap_err();
        assert_eq!(err.reason, GraphExpansionErrorReasonV1::GraphContextInvalid);
        assert_eq!(err.field_path, "/cursor");
    }
}
