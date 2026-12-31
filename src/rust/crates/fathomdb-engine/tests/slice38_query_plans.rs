//! 0.8.31 Slice 20 (`PROPERTY-SCHEMA`) — Layer 3 `EXPLAIN QUERY PLAN` pins
//! for Schema 38 indexes and fast paths.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// Serializes process-global `FATHOMDB_FTS_QUERY_PLAN_WITNESS_FOR_TEST` env-var
/// mutations across concurrent test threads in this integration binary.
static FTS_WITNESS_ENV_LOCK: Mutex<()> = Mutex::new(());

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    preview_deleted_logical_cursors_for_test, slice35_ranked_eligibility_sql_for_test,
    vector_phase1_sql_for_test, Engine, InitialState, PreparedWrite, ProjectionRole,
    ProjectionSpec, PropertyComparisonOp, PropertyEntityClass, PropertyPredicate, PropertyValue,
    ReadView, SearchFilter, SourceId, TraversalDirection, ERASURE_DELETE_EDGE_ARMS_SQL,
    ERASURE_QUEUE_DELETED_LOGICAL_EDGES_SQL, ERASURE_TOUCHING_EDGES_SQL,
    ERASURE_TOUCHING_EDGE_CURSORS_SQL,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::{params, Connection};
use tempfile::TempDir;

fn explain(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).expect("prepare explain");
    stmt.query_map([], |r| r.get::<_, String>(3))
        .expect("query explain")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect explain")
}

fn explain_with_scope_id(conn: &Connection, sql: &str, scope: &str, id: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).expect("prepare explain");
    stmt.query_map(params![scope, id], |r| r.get::<_, String>(3))
        .expect("query explain")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("collect explain")
}

fn assert_uses_index(plan: &[String], index: &str) {
    assert!(
        plan.iter().any(|line| line.contains(index)),
        "expected EXPLAIN QUERY PLAN to use `{index}`, got:\n{}",
        plan.join("\n")
    );
}

#[test]
fn slice38_query_plans_use_declared_indexes_and_skip_cpv_on_unpredicated_search() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("qp{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).expect("open");
    let engine = opened.engine;

    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "p_text".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "p_num".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "p_bool".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure projections");

    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".into(),
                body: "planner fixture alpha".into(),
                source_id: SourceId::new("src:qp").unwrap(),
                logical_id: Some("qp-n1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(BTreeMap::from([
                    ("p_text".into(), PropertyValue::String("v".into())),
                    ("p_num".into(), PropertyValue::Int(10)),
                    ("p_bool".into(), PropertyValue::Bool(true)),
                ])),
            },
            PreparedWrite::Node {
                kind: "note".into(),
                body: "planner fixture beta".into(),
                source_id: SourceId::new("src:qp").unwrap(),
                logical_id: Some("qp-n2".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "supports".into(),
                from: "qp-n1".into(),
                to: "qp-n2".into(),
                source_id: SourceId::new("src:qp").unwrap(),
                logical_id: Some("qp-e1".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write");

    // 1. Unpredicated phase-1 vector SQL & search eligibility must emit ZERO canonical_property_values or canonical_edges joins.
    let unpred_vec_sql = vector_phase1_sql_for_test(None);
    assert!(
        !unpred_vec_sql.contains("canonical_property_values")
            && !unpred_vec_sql.contains("canonical_edges"),
        "unpredicated vector phase-1 SQL must not join canonical_property_values or canonical_edges: {unpred_vec_sql}"
    );
    let mut pred_filter = SearchFilter::default();
    pred_filter.property_predicates = vec![PropertyPredicate::Compare {
        key: "p_num".into(),
        op: PropertyComparisonOp::Gt,
        value: PropertyValue::Int(5),
    }];
    let pred_vec_sql = vector_phase1_sql_for_test(Some(&pred_filter));
    assert!(
        pred_vec_sql.contains("canonical_property_values"),
        "numeric range vector phase-1 SQL should pre-select via canonical_property_values: {pred_vec_sql}"
    );

    // Confirm unpredicated search_text_only query plan trace contains zero canonical_property_values joins.
    let plan_witness_path = dir.path().join("fts-plan-witness.jsonl");
    {
        let _env_guard = FTS_WITNESS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            std::env::set_var("FATHOMDB_FTS_QUERY_PLAN_WITNESS_FOR_TEST", &plan_witness_path);
        }
        let _ = engine.search_text_only("planner").expect("search_text_only");
        let _ = engine.search("planner").expect("search");
        unsafe {
            std::env::remove_var("FATHOMDB_FTS_QUERY_PLAN_WITNESS_FOR_TEST");
        }
    }
    if plan_witness_path.exists() {
        let content = std::fs::read_to_string(&plan_witness_path).expect("read fts witness");
        assert!(
            !content.contains("canonical_property_values") && !content.contains("canonical_edges"),
            "unpredicated search/search_text_only must emit zero joins on canonical_property_values or canonical_edges:\n{content}"
        );
    }

    // 2. Endpoint graph_expand plans via Engine seam remain indexed.
    for direction in
        [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
    {
        let plan = engine.explain_graph_expand_for_test(direction).unwrap();
        assert!(
            !plan.iter().any(|l| l.contains("SCAN canonical_edges") && !l.contains("USING INDEX")),
            "full scan in explain_graph_expand_for_test({direction:?}): {plan:?}"
        );
    }

    engine.close().expect("close");

    // 3. Direct SQLite EXPLAIN QUERY PLAN pins on Schema 38 indexes.
    let conn = Connection::open(&path).expect("open sqlite");

    let text_plan = explain(
        &conn,
        "SELECT write_cursor FROM canonical_property_values WHERE entity_class = 'node' AND attr_name = 'p_text' AND text_val IS NOT NULL AND text_val = 'v'",
    );
    assert_uses_index(&text_plan, "canonical_property_values_text_idx");

    let num_plan = explain(
        &conn,
        "SELECT write_cursor FROM canonical_property_values WHERE entity_class = 'node' AND attr_name = 'p_num' AND num_val IS NOT NULL AND num_val > 5",
    );
    assert_uses_index(&num_plan, "canonical_property_values_num_idx");

    let bool_plan = explain(
        &conn,
        "SELECT write_cursor FROM canonical_property_values WHERE entity_class = 'node' AND attr_name = 'p_bool' AND bool_val IS NOT NULL AND bool_val = 1",
    );
    assert_uses_index(&bool_plan, "canonical_property_values_bool_idx");

    let cpv_delete_one_plan = explain(
        &conn,
        "DELETE FROM canonical_property_values WHERE entity_class IN ('node', 'edge') AND write_cursor = 1",
    );
    assert!(
        cpv_delete_one_plan
            .iter()
            .any(|l| l.contains("SEARCH canonical_property_values USING PRIMARY KEY")),
        "single-cursor CPV delete must use PRIMARY KEY search; got:\n{}",
        cpv_delete_one_plan.join("\n")
    );
    assert!(
        !cpv_delete_one_plan.iter().any(|l| l.contains("SCAN canonical_property_values")),
        "single-cursor CPV delete must never SCAN; got:\n{}",
        cpv_delete_one_plan.join("\n")
    );

    let cpv_delete_many_plan = explain(
        &conn,
        "DELETE FROM canonical_property_values WHERE entity_class IN ('node', 'edge') AND write_cursor IN (SELECT value FROM json_each('[1,2]'))",
    );
    assert!(
        cpv_delete_many_plan
            .iter()
            .any(|l| l.contains("SEARCH canonical_property_values USING PRIMARY KEY")),
        "multi-cursor CPV delete must use PRIMARY KEY search; got:\n{}",
        cpv_delete_many_plan.join("\n")
    );
    assert!(
        !cpv_delete_many_plan.iter().any(|l| l.contains("SCAN canonical_property_values")),
        "multi-cursor CPV delete must never SCAN; got:\n{}",
        cpv_delete_many_plan.join("\n")
    );

    let cursor_plan =
        explain(&conn, "SELECT kind, body, properties FROM canonical_nodes WHERE write_cursor = 1");
    assert_uses_index(&cursor_plan, "canonical_nodes_write_cursor_idx");

    let ts_plan = explain(
        &conn,
        "SELECT write_cursor FROM _fathomdb_commit_timestamps WHERE committed_at_ms >= 100 AND committed_at_ms <= 1800000000000 ORDER BY committed_at_ms, write_cursor",
    );
    assert_uses_index(&ts_plan, "_fathomdb_commit_timestamps_ms_idx");

    let node_sup_plan = explain(
        &conn,
        "SELECT kind, body, write_cursor FROM canonical_nodes WHERE scope = '' AND logical_id = 'qp-n1' AND superseded_at IS NOT NULL AND superseded_at > 10 ORDER BY write_cursor DESC LIMIT 1",
    );
    assert_uses_index(&node_sup_plan, "canonical_nodes_scope_logical_sup_idx");

    // Slice 30 (`AC31-30-02`) — write-time strict endpoint probe must use indexed SEARCH
    // on canonical_nodes_scope_logical_active_idx or canonical_nodes_scope_logical_sup_idx with zero SCAN.
    let endpoint_probe_plan = explain(
        &conn,
        "SELECT 1 FROM canonical_nodes WHERE scope = '' AND logical_id = 'qp-n1' AND superseded_at IS NULL AND state = 'active' LIMIT 1",
    );
    assert!(
        endpoint_probe_plan.iter().any(|l| {
            l.contains("SEARCH canonical_nodes USING INDEX canonical_nodes_scope_logical_active_idx")
                || l.contains("SEARCH canonical_nodes USING INDEX canonical_nodes_scope_logical_sup_idx")
        }),
        "write-time endpoint probe must use indexed SEARCH on canonical_nodes_scope_logical_{{active,sup}}_idx; got:\n{}",
        endpoint_probe_plan.join("\n")
    );
    assert!(
        !endpoint_probe_plan.iter().any(|l| l.contains("SCAN canonical_nodes")),
        "write-time endpoint probe must never SCAN canonical_nodes; got:\n{}",
        endpoint_probe_plan.join("\n")
    );

    // Edge active indexes (empty edge_kinds) and sup_kind indexes (non-empty edge_kinds / suppressed-aware lookup)
    let edge_from_active = explain(
        &conn,
        "SELECT to_id, kind FROM canonical_edges WHERE scope = '' AND from_id = 'qp-n1' AND superseded_at IS NULL",
    );
    assert!(
        edge_from_active.iter().any(|l| {
            l.contains("canonical_edges_scope_from_active_idx")
                || l.contains("canonical_edges_scope_from_sup_kind_idx")
        }),
        "expected from active/sup_kind index, got {edge_from_active:?}"
    );
    let edge_from_active_pinned = explain(
        &conn,
        "SELECT to_id, kind FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx WHERE scope = '' AND from_id = 'qp-n1' AND superseded_at IS NULL",
    );
    assert_uses_index(&edge_from_active_pinned, "canonical_edges_scope_from_active_idx");

    let edge_to_active = explain(
        &conn,
        "SELECT from_id, kind FROM canonical_edges WHERE scope = '' AND to_id = 'qp-n2' AND superseded_at IS NULL",
    );
    assert!(
        edge_to_active.iter().any(|l| {
            l.contains("canonical_edges_scope_to_active_idx")
                || l.contains("canonical_edges_scope_to_sup_kind_idx")
        }),
        "expected to active/sup_kind index, got {edge_to_active:?}"
    );
    let edge_to_active_pinned = explain(
        &conn,
        "SELECT from_id, kind FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx WHERE scope = '' AND to_id = 'qp-n2' AND superseded_at IS NULL",
    );
    assert_uses_index(&edge_to_active_pinned, "canonical_edges_scope_to_active_idx");

    let edge_from_kind = explain(
        &conn,
        "SELECT to_id FROM canonical_edges WHERE scope = '' AND from_id = 'qp-n1' AND superseded_at IS NULL AND kind = 'supports'",
    );
    assert!(
        edge_from_kind.iter().any(|l| {
            l.contains("canonical_edges_scope_from_sup_kind_idx")
                || l.contains("canonical_edges_scope_from_active_idx")
        }),
        "expected from sup_kind/active index, got {edge_from_kind:?}"
    );
    // Explicitly check sup_kind planner usability when querying specific superseded_at + kind.
    let edge_from_sup_kind = explain(
        &conn,
        "SELECT to_id FROM canonical_edges INDEXED BY canonical_edges_scope_from_sup_kind_idx WHERE scope = '' AND from_id = 'qp-n1' AND superseded_at IS NOT NULL AND superseded_at > 10 AND kind = 'supports'",
    );
    assert_uses_index(&edge_from_sup_kind, "canonical_edges_scope_from_sup_kind_idx");

    let edge_to_sup_kind = explain(
        &conn,
        "SELECT from_id FROM canonical_edges INDEXED BY canonical_edges_scope_to_sup_kind_idx WHERE scope = '' AND to_id = 'qp-n2' AND superseded_at IS NOT NULL AND superseded_at > 10 AND kind = 'supports'",
    );
    assert_uses_index(&edge_to_sup_kind, "canonical_edges_scope_to_sup_kind_idx");
}

#[derive(Clone, Debug)]
struct QpEmbedder;

impl Embedder for QpEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice38-qp-embedder", "v1", 8)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut vec = vec![0.0_f32; 8];
        for (i, b) in text.bytes().enumerate() {
            vec[i % 8] += f32::from(b) / 255.0;
        }
        if vec.iter().all(|v| *v == 0.0) {
            vec[0] = 1.0;
        }
        Ok(vec)
    }
}

#[test]
fn slice38_vector_preselection_uses_cpv_indexes_and_never_scans_canonical_nodes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("qp-vec{SQLITE_SUFFIX}"));
    let opened =
        Engine::open_with_embedder_for_test(&path, Arc::new(QpEmbedder)).expect("open embedder");
    let engine = opened.engine;

    // Declare 8 filler slots + 3 overflow slots (`z_text`, `z_num`, `z_bool`) so all three
    // predicate types route through pre-selection (`canonical_property_values`) even on `Eq`.
    let mut specs: Vec<ProjectionSpec> = (0..8)
        .map(|i| ProjectionSpec {
            name: format!("a_slot_{i}"),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        })
        .collect();
    for name in ["z_text", "z_num", "z_bool"] {
        specs.push(ProjectionSpec {
            name: name.into(),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        });
    }
    engine.configure_projections(&specs, &[]).expect("configure projections");

    engine
        .write(&[PreparedWrite::Node {
            kind: "note".into(),
            body: "vector preselection plan fixture".into(),
            source_id: SourceId::new("src:qp-vec").unwrap(),
            logical_id: Some("qp-vec-1".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("z_text".into(), PropertyValue::String("alpha".into())),
                ("z_num".into(), PropertyValue::Int(42)),
                ("z_bool".into(), PropertyValue::Bool(true)),
            ])),
        }])
        .expect("write");

    // Path A supports >8 Filterable String/Bool Eq and Ne predicates natively on
    // `_fathomdb_vector_chunks`; ranges and numeric predicates pre-select via
    // `canonical_property_values` indexes.
    for (label, pred) in [
        (
            "slot9_string_eq",
            PropertyPredicate::Compare {
                key: "z_text".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("alpha".into()),
            },
        ),
        (
            "slot9_string_ne",
            PropertyPredicate::Compare {
                key: "z_text".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("alpha".into()),
            },
        ),
        (
            "slot11_bool_eq",
            PropertyPredicate::Compare {
                key: "z_bool".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::Bool(true),
            },
        ),
        (
            "slot11_bool_ne",
            PropertyPredicate::Compare {
                key: "z_bool".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::Bool(true),
            },
        ),
    ] {
        let mut filter = SearchFilter::default();
        filter.property_predicates = vec![pred];
        let plan = engine
            .explain_vector_phase1_for_test(Some(&filter))
            .unwrap_or_else(|e| panic!("explain vector phase1 ({label}) failed: {e:?}"));
        assert!(
            plan.iter().any(|line| line.contains("_fathomdb_vector_chunks")),
            "Path A must handle >8 Filterable Eq/Ne natively ({label}):\n{}",
            plan.join("\n")
        );
    }

    let cases: &[(&str, Vec<PropertyPredicate>, &str)] = &[
        (
            "string_range",
            vec![PropertyPredicate::Compare {
                key: "z_text".into(),
                op: PropertyComparisonOp::Gt,
                value: PropertyValue::String("alpha".into()),
            }],
            "canonical_property_values_text_idx",
        ),
        (
            "numeric_range",
            vec![PropertyPredicate::Compare {
                key: "z_num".into(),
                op: PropertyComparisonOp::Gt,
                value: PropertyValue::Int(10),
            }],
            "canonical_property_values_num_idx",
        ),
        (
            "numeric_eq",
            vec![PropertyPredicate::Compare {
                key: "z_num".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::Int(42),
            }],
            "canonical_property_values_num_idx",
        ),
        (
            "boolean_plus_num_ne",
            vec![
                PropertyPredicate::Compare {
                    key: "z_bool".into(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::Bool(true),
                },
                PropertyPredicate::Compare {
                    key: "z_num".into(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::Int(99),
                },
            ],
            "canonical_property_values_bool_idx",
        ),
    ];

    for (label, preds, expected_idx) in cases {
        let mut filter = SearchFilter::default();
        filter.property_predicates = preds.clone();
        let plan = engine
            .explain_vector_phase1_for_test(Some(&filter))
            .unwrap_or_else(|e| panic!("explain vector phase1 ({label}) failed: {e:?}"));
        assert_uses_index(&plan, expected_idx);
        assert!(
            !plan.iter().any(|line| line.contains("SCAN canonical_nodes")),
            "vector preselection ({label}) must NOT emit SCAN canonical_nodes:\n{}",
            plan.join("\n")
        );
    }

    engine.close().expect("close");
}

#[test]
fn fvp_preselection_merges_same_key_range_and_drives_bounded_range_with_and_without_analyze() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("qp-fvp-range{SQLITE_SUFFIX}"));
    let opened =
        Engine::open_with_embedder_for_test(&path, Arc::new(QpEmbedder)).expect("open embedder");
    let engine = opened.engine;

    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "state".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "ts".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure projections");

    // Populate a skewed corpus: 95% state="delegated", 5% state="transient", ts=1..=400.
    let writes: Vec<PreparedWrite> = (1..=400i64)
        .map(|i| PreparedWrite::Node {
            kind: "note".into(),
            body: format!("skewed preselection doc {i}"),
            source_id: SourceId::new("src:fvp-qp").unwrap(),
            logical_id: Some(format!("fvp-qp-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                (
                    "state".into(),
                    PropertyValue::String(
                        if i % 20 == 0 { "transient" } else { "delegated" }.into(),
                    ),
                ),
                ("ts".into(), PropertyValue::Int(i)),
            ])),
        })
        .collect();
    engine.write(&writes).expect("write skewed corpus");

    let ne_plus_range = {
        let mut f = SearchFilter::default();
        f.kind = Some("note".into());
        f.property_predicates = vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Ne,
                value: PropertyValue::String("transient".into()),
            },
            PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Gte,
                value: PropertyValue::Int(100),
            },
            PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Lte,
                value: PropertyValue::Int(110),
            },
        ];
        f
    };

    let eq_plus_range = {
        let mut f = SearchFilter::default();
        f.kind = Some("note".into());
        f.property_predicates = vec![
            PropertyPredicate::Compare {
                key: "state".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("delegated".into()),
            },
            PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Gte,
                value: PropertyValue::Int(100),
            },
            PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Lte,
                value: PropertyValue::Int(110),
            },
        ];
        f
    };

    for phase in ["before_analyze", "after_analyze"] {
        if phase == "after_analyze" {
            engine.execute_for_test("ANALYZE;").expect("ANALYZE");
        }
        for (label, filter) in
            [("ne_plus_range", &ne_plus_range), ("eq_plus_range", &eq_plus_range)]
        {
            let plan = engine
                .explain_vector_phase1_for_test(Some(filter))
                .unwrap_or_else(|e| panic!("explain ({phase}/{label}) failed: {e:?}"));
            let first_search = plan
                .iter()
                .find(|line| line.contains("SEARCH ") || line.contains("SCAN "))
                .expect("expected SEARCH/SCAN line");
            assert!(
                first_search.contains("canonical_property_values_num_idx")
                    && first_search.contains("num_val>?")
                    && first_search.contains("num_val<?"),
                "{phase}/{label} must drive from single covering bounded range on canonical_property_values_num_idx, got:\n{}",
                plan.join("\n")
            );
            assert!(
                !plan.iter().any(|line| line.contains("cpv_v2")),
                "{phase}/{label} must merge same-key bounds onto one cpv alias:\n{}",
                plan.join("\n")
            );
            assert!(
                !plan.iter().any(|line| line.contains("SCAN canonical_nodes")),
                "{phase}/{label} must never SCAN canonical_nodes:\n{}",
                plan.join("\n")
            );
        }
    }

    engine.close().expect("close");
}

#[test]
fn slice38_graph_expand_incident_query_plans_use_active_or_sup_kind_indexes_zero_scan() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("graph-qp{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).expect("open");
    let engine = opened.engine;

    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".into(),
                body: "a".into(),
                source_id: SourceId::new("src:gqp").unwrap(),
                logical_id: Some("gqp-a".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "note".into(),
                body: "b".into(),
                source_id: SourceId::new("src:gqp").unwrap(),
                logical_id: Some("gqp-b".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "supports".into(),
                from: "gqp-a".into(),
                to: "gqp-b".into(),
                source_id: SourceId::new("src:gqp").unwrap(),
                logical_id: Some("gqp-e1".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write");

    let kind_sets: &[&[&str]] = &[&[], &["supports"], &["supports", "contradicts"]];
    for direction in
        [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
    {
        for kinds in kind_sets {
            let kinds_vec: Vec<String> = kinds.iter().map(|s| (*s).to_string()).collect();
            let plan = engine
                .explain_graph_expand_with_kinds_for_test(direction, &kinds_vec)
                .unwrap_or_else(|e| panic!("explain ({direction:?}, {kinds:?}) failed: {e:?}"));
            let has_from = plan.iter().any(|l| {
                l.contains("SEARCH canonical_edges USING INDEX canonical_edges_scope_from_active_idx")
                    || l.contains(
                        "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_from_active_idx",
                    )
                    || l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_sup_kind_idx",
                    )
            });
            let has_to = plan.iter().any(|l| {
                l.contains("SEARCH canonical_edges USING INDEX canonical_edges_scope_to_active_idx")
                    || l.contains(
                        "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_to_active_idx",
                    )
                    || l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_sup_kind_idx",
                    )
            });
            match direction {
                TraversalDirection::Outgoing => {
                    assert!(has_from && !has_to, "Outgoing {kinds:?} plan:\n{}", plan.join("\n"));
                }
                TraversalDirection::Incoming => {
                    assert!(has_to && !has_from, "Incoming {kinds:?} plan:\n{}", plan.join("\n"));
                }
                TraversalDirection::Both => {
                    assert!(has_from && has_to, "Both {kinds:?} plan:\n{}", plan.join("\n"));
                }
            }
            assert!(
                !plan.iter().any(|l| l.contains("SCAN canonical_edges")),
                "{direction:?} {kinds:?} must never SCAN canonical_edges:\n{}",
                plan.join("\n")
            );
        }
    }

    engine.close().expect("close");
}

#[test]
fn slice38_graph_arm_phase2_union_all_uses_active_or_sup_kind_indexes_zero_scan() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("graph-arm-qp{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).expect("open");
    let engine = opened.engine;

    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".into(),
                body: "a".into(),
                source_id: SourceId::new("src:gaqp").unwrap(),
                logical_id: Some("gaqp-a".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "note".into(),
                body: "b".into(),
                source_id: SourceId::new("src:gaqp").unwrap(),
                logical_id: Some("gaqp-b".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "supports".into(),
                from: "gaqp-a".into(),
                to: "gaqp-b".into(),
                source_id: SourceId::new("src:gaqp").unwrap(),
                logical_id: Some("gaqp-e1".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write");

    let kind_sets: &[&[&str]] = &[&[], &["supports"], &["supports", "contradicts"]];
    for kinds in kind_sets {
        let kinds_vec: Vec<String> = kinds.iter().map(|s| (*s).to_string()).collect();
        let plan = engine
            .explain_graph_arm_phase2_for_test(&kinds_vec)
            .unwrap_or_else(|e| panic!("explain graph arm phase2 ({kinds:?}) failed: {e:?}"));
        let has_from = plan.iter().any(|l| {
            l.contains("SEARCH e USING INDEX canonical_edges_scope_from_active_idx")
                || l.contains("SEARCH e USING COVERING INDEX canonical_edges_scope_from_active_idx")
                || l.contains("SEARCH e USING INDEX canonical_edges_scope_from_sup_kind_idx")
                || l.contains(
                    "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_active_idx",
                )
                || l.contains(
                    "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_from_active_idx",
                )
                || l.contains(
                    "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_sup_kind_idx",
                )
        });
        let has_to = plan.iter().any(|l| {
            l.contains("SEARCH e USING INDEX canonical_edges_scope_to_active_idx")
                || l.contains("SEARCH e USING COVERING INDEX canonical_edges_scope_to_active_idx")
                || l.contains("SEARCH e USING INDEX canonical_edges_scope_to_sup_kind_idx")
                || l.contains(
                    "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_active_idx",
                )
                || l.contains(
                    "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_to_active_idx",
                )
                || l.contains(
                    "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_sup_kind_idx",
                )
        });
        assert!(
            has_from && has_to,
            "use_graph_arm Phase 2 UNION ALL ({kinds:?}) must use from+to active/sup_kind indexes; got:\n{}",
            plan.join("\n")
        );
        assert!(
            !plan.iter().any(|l| l.contains("SCAN e") || l.contains("SCAN canonical_edges")),
            "use_graph_arm Phase 2 UNION ALL ({kinds:?}) must never SCAN canonical_edges:\n{}",
            plan.join("\n")
        );
    }

    engine.close().expect("close");
}

#[test]
fn slice40_historical_graph_expand_production_plans_use_dual_indexes_and_reverse_timestamp_seek() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("hist-qp{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).expect("open");
    let engine = opened.engine;

    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".into(),
                body: "a v1".into(),
                source_id: SourceId::new("src:hqp").unwrap(),
                logical_id: Some("hqp-a".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "note".into(),
                body: "b v1".into(),
                source_id: SourceId::new("src:hqp").unwrap(),
                logical_id: Some("hqp-b".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "supports".into(),
                from: "hqp-a".into(),
                to: "hqp-b".into(),
                source_id: SourceId::new("src:hqp").unwrap(),
                logical_id: Some("hqp-e1".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write v1");
    engine
        .write(&[PreparedWrite::Node {
            kind: "note".into(),
            body: "a v2".into(),
            source_id: SourceId::new("src:hqp").unwrap(),
            logical_id: Some("hqp-a".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("write v2");

    // 1. EdgeViewBoundary::AsOf production incident-edge plans across directions & kind sets.
    let kind_sets: &[&[&str]] = &[&[], &["supports"], &["supports", "contradicts"]];
    for check_derived in [false, true] {
        for direction in
            [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
        {
            for kinds in kind_sets {
                let kinds_vec: Vec<String> = kinds.iter().map(|s| (*s).to_string()).collect();
                let plan = engine
                    .explain_graph_expand_as_of_with_kinds_for_test(
                        direction,
                        &kinds_vec,
                        3,
                        check_derived,
                    )
                    .unwrap_or_else(|e| {
                        panic!("as_of explain ({direction:?}, {kinds:?}, derived={check_derived}) failed: {e:?}")
                    });
                let has_from_active = plan.iter().any(|l| {
                    l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_from_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_sup_kind_idx",
                    )
                });
                let has_from_sup = plan.iter().any(|l| {
                    l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_sup_kind_idx",
                    )
                });
                let has_to_active = plan.iter().any(|l| {
                    l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_to_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_sup_kind_idx",
                    )
                });
                let has_to_sup = plan.iter().any(|l| {
                    l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_sup_kind_idx",
                    )
                });
                match direction {
                    TraversalDirection::Outgoing => {
                        assert!(
                            has_from_active && has_from_sup && !has_to_active && !has_to_sup,
                            "AsOf Outgoing {kinds:?} derived={check_derived} plan:\n{}",
                            plan.join("\n")
                        );
                    }
                    TraversalDirection::Incoming => {
                        assert!(
                            has_to_active && has_to_sup && !has_from_active && !has_from_sup,
                            "AsOf Incoming {kinds:?} derived={check_derived} plan:\n{}",
                            plan.join("\n")
                        );
                    }
                    TraversalDirection::Both => {
                        assert!(
                            has_from_active && has_from_sup && has_to_active && has_to_sup,
                            "AsOf Both {kinds:?} derived={check_derived} plan:\n{}",
                            plan.join("\n")
                        );
                    }
                }
                assert!(
                    !plan.iter().any(|l| l.contains("SCAN canonical_edges")),
                    "AsOf {direction:?} {kinds:?} derived={check_derived} must never SCAN canonical_edges:\n{}",
                    plan.join("\n")
                );
            }
        }
    }

    // 2. Historical two-arm load_node production plan uses logical_active_idx + logical_sup_idx.
    let load_node_plan = engine
        .explain_graph_expand_load_node_as_of_for_test("hqp-a", 3)
        .expect("explain load_node");
    assert!(
        load_node_plan.iter().any(|l| {
            l.contains("SEARCH n USING INDEX canonical_nodes_scope_logical_active_idx")
                || l.contains("SEARCH n USING INDEX canonical_nodes_scope_logical_sup_idx")
        }),
        "historical load_node arm 1 must use active/sup logical index:\n{}",
        load_node_plan.join("\n")
    );
    assert!(
        load_node_plan
            .iter()
            .any(|l| l.contains("SEARCH n USING INDEX canonical_nodes_scope_logical_sup_idx")),
        "historical load_node arm 2 must use canonical_nodes_scope_logical_sup_idx:\n{}",
        load_node_plan.join("\n")
    );
    assert!(
        !load_node_plan.iter().any(|l| l.contains("SCAN n") || l.contains("SCAN canonical_nodes")),
        "historical load_node must never SCAN canonical_nodes:\n{}",
        load_node_plan.join("\n")
    );

    // 3. _fathomdb_commit_timestamps O(log N) reverse-seek production plan.
    let ts_plan = engine
        .explain_commit_timestamp_resolve_for_test(1_800_000_000_000)
        .expect("explain commit timestamp resolve");
    assert_uses_index(&ts_plan, "_fathomdb_commit_timestamps_ms_idx");
    assert!(
        !ts_plan.iter().any(|l| l.contains("SCAN") || l.contains("USE TEMP B-TREE")),
        "commit timestamp resolution must be a single reverse index seek with zero SCAN/TEMP B-TREE:\n{}",
        ts_plan.join("\n")
    );

    engine.close().expect("close");
}

#[test]
fn fvp_correlated_cpv_exists_always_uses_primary_key_never_secondary_index_scan() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("qp-cpv-exists{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).expect("open");
    let engine = opened.engine;

    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "state".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "ts".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "tag".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "flag".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure projections");

    // Populate 1,000 nodes with shared search term + diverse Filterable properties.
    let writes: Vec<PreparedWrite> = (1..=1000i64)
        .map(|i| PreparedWrite::Node {
            kind: "note".into(),
            body: format!("commonterm lexical document number {i}"),
            source_id: SourceId::new("src:cpv-exists").unwrap(),
            logical_id: Some(format!("ce-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                (
                    "state".into(),
                    PropertyValue::String(if i % 20 == 0 { "transient" } else { "active" }.into()),
                ),
                ("ts".into(), PropertyValue::Int(1_700_000_000 + i)),
                ("tag".into(), PropertyValue::String(format!("t{}", i % 5))),
                ("flag".into(), PropertyValue::Bool(i % 2 == 0)),
            ])),
        })
        .collect();
    engine.write(&writes).expect("write corpus");

    let mk_filter = |preds: Vec<PropertyPredicate>| {
        let mut f = SearchFilter::default();
        f.property_predicates = preds;
        f
    };
    let cases: Vec<(&str, SearchFilter)> = vec![
        (
            "ts_gte",
            mk_filter(vec![PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Gte,
                value: PropertyValue::Int(1_700_000_001),
            }]),
        ),
        (
            "ts_lte",
            mk_filter(vec![PropertyPredicate::Compare {
                key: "ts".into(),
                op: PropertyComparisonOp::Lte,
                value: PropertyValue::Int(1_700_001_000),
            }]),
        ),
        (
            "ts_bounded_range",
            mk_filter(vec![
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Gte,
                    value: PropertyValue::Int(1_700_000_001),
                },
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Lte,
                    value: PropertyValue::Int(1_700_001_000),
                },
            ]),
        ),
        (
            "state_ne_and_ts_gte",
            mk_filter(vec![
                PropertyPredicate::Compare {
                    key: "state".into(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String("transient".into()),
                },
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Gte,
                    value: PropertyValue::Int(1_700_000_001),
                },
            ]),
        ),
        (
            "tag_eq_and_ts_gte",
            mk_filter(vec![
                PropertyPredicate::Compare {
                    key: "tag".into(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String("t1".into()),
                },
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Gte,
                    value: PropertyValue::Int(1_700_000_001),
                },
            ]),
        ),
        (
            "flag_eq_and_ts_lte",
            mk_filter(vec![
                PropertyPredicate::Compare {
                    key: "flag".into(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::Bool(true),
                },
                PropertyPredicate::Compare {
                    key: "ts".into(),
                    op: PropertyComparisonOp::Lte,
                    value: PropertyValue::Int(1_700_001_000),
                },
            ]),
        ),
    ];

    let witness_path = dir.path().join("cpv-exists-fts-witness.jsonl");

    let check_plan_lines = |context: &str, lines: &[String]| {
        let cpv_lines: Vec<&String> = lines
            .iter()
            .filter(|l| {
                l.contains("cpv_p")
                    || l.contains("cpv_t")
                    || l.contains("canonical_property_values")
            })
            .collect();
        assert!(
            !cpv_lines.is_empty(),
            "{context}: expected at least one CPV EXISTS plan line, got:\n{}",
            lines.join("\n")
        );
        for line in &cpv_lines {
            assert!(
                line.contains("USING PRIMARY KEY (entity_class=? AND write_cursor=? AND attr_name=?)"),
                "{context}: correlated CPV EXISTS must use PRIMARY KEY point lookup, NEVER secondary index scan!\nOffending line: {line}\nFull plan:\n{}",
                lines.join("\n")
            );
            assert!(
                !line.contains("canonical_property_values_num_idx")
                    && !line.contains("canonical_property_values_text_idx")
                    && !line.contains("canonical_property_values_bool_idx"),
                "{context}: correlated CPV EXISTS must NOT touch secondary index:\n{}",
                lines.join("\n")
            );
        }
    };

    for phase in ["before_analyze", "after_analyze"] {
        if phase == "after_analyze" {
            engine.execute_for_test("ANALYZE;").expect("ANALYZE");
        }
        // 1. Live `search_text_only_filtered` (`rank_sql`) plans via FTS query-plan witness.
        for (label, filter) in &cases {
            let content = {
                let _env_guard = FTS_WITNESS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                let _ = std::fs::remove_file(&witness_path);
                unsafe {
                    std::env::set_var("FATHOMDB_FTS_QUERY_PLAN_WITNESS_FOR_TEST", &witness_path);
                }
                let hits = engine
                    .search_text_only_filtered(
                        "commonterm",
                        Some(filter.clone()),
                        &ReadView::default(),
                        10,
                    )
                    .unwrap_or_else(|e| {
                        panic!("search_text_only_filtered ({phase}/{label}) failed: {e:?}")
                    });
                unsafe {
                    std::env::remove_var("FATHOMDB_FTS_QUERY_PLAN_WITNESS_FOR_TEST");
                }
                assert!(!hits.results.is_empty(), "{phase}/{label} must return hits");
                std::fs::read_to_string(&witness_path)
                    .unwrap_or_else(|e| panic!("missing FTS witness for {phase}/{label}: {e}"))
            };
            let mut found_plan = false;
            for raw_line in content.lines() {
                if raw_line.trim().is_empty() {
                    continue;
                }
                let val: serde_json::Value = serde_json::from_str(raw_line).expect("json witness");
                let details: Vec<String> = val["details"]
                    .as_array()
                    .expect("details array")
                    .iter()
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                    .collect();
                found_plan = true;
                check_plan_lines(&format!("{phase}/rank_sql/{label}"), &details);
            }
            assert!(found_plan, "{phase}/{label}: witness file had no plan records");
        }

        // 2. Direct `body_fts_rank_sql` plans on the same bundled SQLite DB.
        let conn = Connection::open(&path).expect("open sqlite");
        for (label, filter) in &cases {
            let ranked = slice35_ranked_eligibility_sql_for_test(filter);
            let (_, body_sql) = &ranked[0];
            let mut stmt =
                conn.prepare(&format!("EXPLAIN QUERY PLAN {body_sql}")).expect("prepare body_fts");
            let nparams = stmt.parameter_count();
            let binds: Vec<rusqlite::types::Value> = (0..nparams)
                .map(|idx| {
                    if idx == 0 {
                        rusqlite::types::Value::Text("commonterm".into())
                    } else {
                        rusqlite::types::Value::Integer(1_700_000_500)
                    }
                })
                .collect();
            let plan: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(binds.iter()), |r| r.get::<_, String>(3))
                .expect("query explain")
                .collect::<rusqlite::Result<Vec<_>>>()
                .expect("collect explain");
            check_plan_lines(&format!("{phase}/body_fts_rank_sql/{label}"), &plan);
        }
    }

    engine.close().expect("close");
}

#[test]
fn schema42_erasure_and_queue_edge_queries_seek_partial_indexes_pre_and_post_analyze() {
    use fathomdb_engine::LifecycleState;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("s42_erasure_eqp{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).expect("open");
    let engine = opened.engine;

    // Seed active + superseded nodes, active + superseded outgoing/incoming/self-loop edges,
    // plus enough unrelated edges so post-ANALYZE statistics represent a non-trivial graph.
    let mut batch = vec![
        PreparedWrite::Node {
            kind: "note".into(),
            body: "target node v1".into(),
            source_id: SourceId::new("src:erasure").unwrap(),
            logical_id: Some("n-target".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        },
        PreparedWrite::Node {
            kind: "note".into(),
            body: "peer node".into(),
            source_id: SourceId::new("src:erasure").unwrap(),
            logical_id: Some("n-peer".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        },
    ];
    for idx in 0..40 {
        batch.push(PreparedWrite::Node {
            kind: "note".into(),
            body: format!("bg node {idx}"),
            source_id: SourceId::new("src:bg").unwrap(),
            logical_id: Some(format!("bg-{idx}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        });
    }
    engine.write(&batch).unwrap();

    let mut edges_v1 = vec![
        PreparedWrite::Edge {
            kind: "supports".into(),
            from: "n-target".into(),
            to: "n-peer".into(),
            source_id: SourceId::new("src:erasure").unwrap(),
            logical_id: Some("e-out".into()),
            body: Some("out v1".into()),
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        },
        PreparedWrite::Edge {
            kind: "supports".into(),
            from: "n-peer".into(),
            to: "n-target".into(),
            source_id: SourceId::new("src:erasure").unwrap(),
            logical_id: Some("e-in".into()),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        },
        PreparedWrite::Edge {
            kind: "references".into(),
            from: "n-target".into(),
            to: "n-target".into(),
            source_id: SourceId::new("src:erasure").unwrap(),
            logical_id: Some("e-self".into()),
            body: Some("self v1".into()),
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        },
    ];
    for idx in 0..39 {
        edges_v1.push(PreparedWrite::Edge {
            kind: "links".into(),
            from: format!("bg-{idx}"),
            to: format!("bg-{}", idx + 1),
            source_id: SourceId::new("src:bg").unwrap(),
            logical_id: Some(format!("bg-e-{idx}")),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        });
    }
    engine.write(&edges_v1).unwrap();

    // Supersede all three target edges so both active AND superseded partial indexes are populated.
    engine
        .write(&[
            PreparedWrite::Edge {
                kind: "supports".into(),
                from: "n-target".into(),
                to: "n-peer".into(),
                source_id: SourceId::new("src:erasure").unwrap(),
                logical_id: Some("e-out".into()),
                body: Some("out v2".into()),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "supports".into(),
                from: "n-peer".into(),
                to: "n-target".into(),
                source_id: SourceId::new("src:erasure").unwrap(),
                logical_id: Some("e-in".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "references".into(),
                from: "n-target".into(),
                to: "n-target".into(),
                source_id: SourceId::new("src:erasure").unwrap(),
                logical_id: Some("e-self".into()),
                body: Some("self v2".into()),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .unwrap();

    // Verify all 4 engine erasure production SQL constants (erasure.rs and erasure_queue.rs)
    // seek partial indexes with ZERO SCAN canonical_edges both before AND after ANALYZE.
    let conn = Connection::open(&path).unwrap();
    let expected_indexes = [
        "canonical_edges_scope_from_active_idx",
        "canonical_edges_scope_from_sup_kind_idx",
        "canonical_edges_scope_to_active_idx",
        "canonical_edges_scope_to_sup_kind_idx",
    ];

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            conn.execute_batch("ANALYZE;").unwrap();
        }
        for (label, sql) in [
            ("erasure::ERASURE_TOUCHING_EDGES_SQL", ERASURE_TOUCHING_EDGES_SQL),
            ("erasure::ERASURE_TOUCHING_EDGE_CURSORS_SQL", ERASURE_TOUCHING_EDGE_CURSORS_SQL),
            (
                "erasure_queue::ERASURE_QUEUE_DELETED_LOGICAL_EDGES_SQL",
                ERASURE_QUEUE_DELETED_LOGICAL_EDGES_SQL,
            ),
        ] {
            let plan = explain_with_scope_id(&conn, sql, "", "n-target");
            assert!(
                !plan.iter().any(|l| l.contains("SCAN canonical_edges")),
                "{phase} {label} must not SCAN canonical_edges:\n{}",
                plan.join("\n")
            );
            for idx in expected_indexes {
                assert_uses_index(&plan, idx);
            }
        }
        for (idx, sql) in ERASURE_DELETE_EDGE_ARMS_SQL {
            let plan = explain_with_scope_id(&conn, sql, "", "n-target");
            assert!(
                !plan.iter().any(|l| l.contains("SCAN canonical_edges")),
                "{phase} DELETE ({idx}) must not SCAN canonical_edges:\n{}",
                plan.join("\n")
            );
            assert_uses_index(&plan, idx);
        }
    }

    // Functional preview + purge verification: after transitioning n-target to Deleted,
    // `erasure_queue::preview` on `DeletedLogicalAllAtCut` must return the exact node +
    // all 6 touching edge revision cursors (active + superseded outgoing, incoming, AND
    // self-loop) with zero duplicates and zero background edges.
    engine.transition("n-target", LifecycleState::Deleted, Some("test-purge".to_string())).unwrap();

    let mut expected_preview_cursors: Vec<i64> = {
        let mut out = Vec::new();
        let mut n_stmt = conn
            .prepare(
                "SELECT write_cursor FROM canonical_nodes WHERE scope='' AND logical_id='n-target'",
            )
            .unwrap();
        for row in n_stmt.query_map([], |r| r.get::<_, i64>(0)).unwrap() {
            out.push(row.unwrap());
        }
        let mut e_stmt = conn
            .prepare(
                "SELECT write_cursor FROM canonical_edges WHERE scope='' AND (from_id='n-target' OR to_id='n-target')",
            )
            .unwrap();
        let mut edge_count = 0usize;
        for row in e_stmt.query_map([], |r| r.get::<_, i64>(0)).unwrap() {
            out.push(row.unwrap());
            edge_count += 1;
        }
        assert_eq!(
            edge_count, 6,
            "fixture must contain 6 touching edge revisions (active+sup out/in/self)"
        );
        out.sort_unstable();
        out
    };
    let preview_cursors = preview_deleted_logical_cursors_for_test(&conn, "", "n-target")
        .expect("erasure_queue::preview DeletedLogicalAllAtCut must succeed");
    expected_preview_cursors.dedup();
    assert_eq!(
        preview_cursors, expected_preview_cursors,
        "erasure_queue::preview must match exact node + active/superseded/self-loop edge cursors"
    );

    engine.purge("n-target").unwrap();
    engine.close().unwrap();

    let remaining_target_edges: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM canonical_edges WHERE scope='' AND (from_id='n-target' OR to_id='n-target')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        remaining_target_edges, 0,
        "purge must erase active, superseded, and self-loop edges"
    );
    let remaining_bg_edges: i64 = conn
        .query_row("SELECT COUNT(*) FROM canonical_edges WHERE scope=''", [], |r| r.get(0))
        .unwrap();
    assert_eq!(remaining_bg_edges, 39, "unrelated edges must survive purge");
}

#[test]
fn schema42_traversal_bfs_both_and_superseded_seek_partial_indexes_pre_and_post_analyze() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(format!("qp-schema42-traversal{SQLITE_SUFFIX}"));
    {
        let opened = Engine::open(&path).expect("open");
        let engine = opened.engine;
        let mut nodes = Vec::new();
        for idx in 0..40 {
            nodes.push(PreparedWrite::Node {
                kind: "note".into(),
                body: format!("traversal node {idx}"),
                source_id: SourceId::new("src:trav").unwrap(),
                logical_id: Some(format!("tn-{idx}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            });
        }
        engine.write(&nodes).unwrap();

        let mut edges = Vec::new();
        for idx in 1..40 {
            edges.push(PreparedWrite::Edge {
                kind: "links".into(),
                from: format!("tn-{}", idx - 1),
                to: format!("tn-{idx}"),
                source_id: SourceId::new("src:trav").unwrap(),
                logical_id: Some(format!("te-{idx}")),
                body: Some(format!("v1 edge {idx}")),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            });
        }
        engine.write(&edges).unwrap();

        // Supersede a slice of edges so both active and superseded partial indexes are populated.
        let sup_edges: Vec<PreparedWrite> = (1..=10)
            .map(|idx| PreparedWrite::Edge {
                kind: "links".into(),
                from: format!("tn-{}", idx - 1),
                to: format!("tn-{idx}"),
                source_id: SourceId::new("src:trav").unwrap(),
                logical_id: Some(format!("te-{idx}")),
                body: Some(format!("v2 edge {idx}")),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            })
            .collect();
        engine.write(&sup_edges).unwrap();
        engine.close().unwrap();
    }

    for phase in ["pre-ANALYZE", "post-ANALYZE"] {
        if phase == "post-ANALYZE" {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("ANALYZE;").unwrap();
        }
        let engine = Engine::open(&path).expect("reopen").engine;

        // 1. build_bfs_sql (graph_neighbors depth=2, TraversalDirection::Both)
        let bfs_both = engine
            .explain_graph_neighbors_for_test("tn-5", 2, TraversalDirection::Both)
            .expect("explain graph_neighbors depth=2 Both");
        assert!(
            !bfs_both.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
            "{phase} build_bfs_sql(Both) must not SCAN canonical_edges:\n{}",
            bfs_both.join("\n")
        );
        assert_uses_index(&bfs_both, "canonical_edges_scope_from_active_idx");
        assert_uses_index(&bfs_both, "canonical_edges_scope_to_active_idx");

        // 2. build_bfs_with_depth_sql (include_superseded = false)
        let bfs_active = engine
            .explain_bfs_with_depth_for_test("tn-5", 2, false)
            .expect("explain build_bfs_with_depth_sql active");
        assert!(
            !bfs_active.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
            "{phase} build_bfs_with_depth_sql(active) must not SCAN canonical_edges:\n{}",
            bfs_active.join("\n")
        );
        assert_uses_index(&bfs_active, "canonical_edges_scope_from_active_idx");
        assert_uses_index(&bfs_active, "canonical_edges_scope_to_active_idx");

        // 3. build_bfs_with_depth_sql (include_superseded = true)
        let bfs_sup = engine
            .explain_bfs_with_depth_for_test("tn-5", 2, true)
            .expect("explain build_bfs_with_depth_sql superseded");
        assert!(
            !bfs_sup.iter().any(|l| l.contains("SCAN canonical_edges") || l.contains("SCAN e")),
            "{phase} build_bfs_with_depth_sql(include_superseded=true) must not SCAN canonical_edges:\n{}",
            bfs_sup.join("\n")
        );
        for idx in [
            "canonical_edges_scope_from_active_idx",
            "canonical_edges_scope_from_sup_kind_idx",
            "canonical_edges_scope_to_active_idx",
            "canonical_edges_scope_to_sup_kind_idx",
        ] {
            assert_uses_index(&bfs_sup, idx);
        }

        engine.close().unwrap();
    }
}
