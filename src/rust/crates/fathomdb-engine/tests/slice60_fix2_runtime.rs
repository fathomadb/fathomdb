//! Slice 60 FIX-2 RED: production-plan identity and real high-bound fixtures.

use fathomdb_engine::{
    Engine, EngineError, GraphExpandRequestV1, GraphExpansionErrorReasonV1, GraphReadContextV1,
    GraphSeedV1, GraphTruncationReasonV1, IdSpace, InitialState, PreparedWrite, ReadContextV1,
    ReadView, SearchFilter, SourceId, TraversalDirection,
};
use fathomdb_schema::SQLITE_SUFFIX;
use rusqlite::Connection;
use tempfile::TempDir;

fn request(work: u64) -> GraphExpandRequestV1 {
    // Use `max_depth = 2, Outgoing` on the 1-hop star fixture so the test exercises the
    // general frontier path (scanning all `work` outgoing edges from `root` and zero outgoing
    // edges from leaves) rather than the W30-2 depth-1 streaming pushdown.
    GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("root")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(
                ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                SearchFilter::default(),
            )
            .unwrap(),
        },
        2,
        1,
        work,
    )
}

fn node(id: impl Into<String>) -> PreparedWrite {
    PreparedWrite::Node {
        logical_id: Some(id.into()),
        kind: "fact".into(),
        body: "fixture".into(),
        source_id: SourceId::new("test:slice60-fix2").unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn edge(id: String, to: String) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: "link".into(),
        from: "root".into(),
        to,
        source_id: SourceId::new("test:slice60-fix2").unwrap(),
        logical_id: Some(id),
        body: None,
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn open_populated(directory: &TempDir, name: &str, rows: usize) -> (std::path::PathBuf, Engine) {
    let path = directory.path().join(format!("{name}{SQLITE_SUFFIX}"));
    let opened = Engine::open(&path).unwrap();
    let mut writes = Vec::with_capacity(1 + rows * 2);
    writes.push(node("root"));
    for index in 0..rows {
        let target = format!("target-{index:05}");
        writes.push(node(target.clone()));
        writes.push(edge(format!("edge-{index:05}"), target));
    }
    opened.engine.write(&writes).unwrap();
    (path, opened.engine)
}

#[test]
fn both_explain_is_the_exact_production_union_all_statement_and_binds() {
    let directory = TempDir::new().unwrap();
    let (path, engine) = open_populated(&directory, "both-plan", 1);
    let observed = engine.explain_graph_expand_for_test(TraversalDirection::Both).unwrap();
    let connection = Connection::open(path).unwrap();
    let sql = "EXPLAIN QUERY PLAN \
        SELECT canonical_edges.write_cursor,canonical_edges.kind,canonical_edges.from_id,canonical_edges.to_id,canonical_edges.logical_id,canonical_edges.superseded_at,canonical_edges.t_invalid,canonical_edges.properties \
        FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx \
        WHERE canonical_edges.scope=?2 AND canonical_edges.from_id=?1 AND canonical_edges.superseded_at IS NULL AND (canonical_edges.t_valid IS NULL OR canonical_edges.t_valid<=?3) AND (canonical_edges.t_invalid IS NULL OR canonical_edges.t_invalid>?3) \
        UNION ALL \
        SELECT canonical_edges.write_cursor,canonical_edges.kind,canonical_edges.from_id,canonical_edges.to_id,canonical_edges.logical_id,canonical_edges.superseded_at,canonical_edges.t_invalid,canonical_edges.properties \
        FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx \
        WHERE canonical_edges.scope=?2 AND canonical_edges.to_id=?1 AND canonical_edges.from_id!=?1 AND canonical_edges.superseded_at IS NULL AND (canonical_edges.t_valid IS NULL OR canonical_edges.t_valid<=?3) AND (canonical_edges.t_invalid IS NULL OR canonical_edges.t_invalid>?3) \
        LIMIT ?4";
    let mut statement = connection.prepare(sql).unwrap();
    let expected = statement
        .query_map(rusqlite::params!["root", "", 1_750_000_000_i64, 10_i64], |row| {
            row.get::<_, String>(3)
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(observed, expected);
}

#[test]
fn real_sqlite_exactly_w_and_w_plus_one_rows_have_typed_all_or_nothing_outcomes() {
    let directory = TempDir::new().unwrap();
    let (_, success_engine) = open_populated(&directory, "w-success", 10_000);
    let success = success_engine.graph_expand(&request(10_000)).unwrap();
    assert_eq!(success.targets.len(), 1);
    assert!(!success.complete);
    assert_eq!(success.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
    assert!(
        success.next_cursor.as_deref().is_some_and(|cursor| cursor.starts_with("fdbgc1.")),
        "expected fdbgc1. cursor on ResultLimit truncation, got {:?}",
        success.next_cursor
    );
    assert_eq!(success.work_units, 10_000);

    let (_, failure_engine) = open_populated(&directory, "w-failure", 10_001);
    let error = failure_engine.graph_expand(&request(10_000)).unwrap_err();
    assert!(matches!(
        error,
        EngineError::GraphExpansion(ref graph)
            if graph.reason == GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded
                && graph.field_path == "/maxWorkUnits"
    ));
}

#[test]
#[cfg(target_os = "linux")]
fn measurement_is_observed_from_the_real_high_bound_execution_not_a_placeholder() {
    let directory = TempDir::new().unwrap();
    let (_, engine) = open_populated(&directory, "rss", 10_000);
    let _ = engine.graph_expand(&request(10_000)).unwrap();
    let measurement = engine.measure_graph_expand_for_test();
    assert!(measurement.peak_rss_delta_bytes > 0);
    assert!(measurement.peak_rss_delta_bytes < 128 * 1024 * 1024);
}
