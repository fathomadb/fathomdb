use crate::{fixtures, policy::Policy, session::Session, storage::Reader, worker::dispatch};
use fathomdb_engine::{
    ArtifactRevisionId, EmbedderChoice, Engine, EngineConfig, InitialState, PhysicalErasurePolicy,
    PhysicalErasureSelector, ProvenancedNodeV1, QueueResult, SourceId, SourceVersionId,
    WriteProvenanceV1,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

fn find_node_handle(reader: &mut Reader, logical_id: &str) -> String {
    let page = dispatch(
        reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"identity": logical_id}}),
    )
    .expect("page node");
    page["items"]
        .as_array()
        .expect("page items")
        .iter()
        .find(|item| item["logical_id"] == logical_id && item["superseded_at"].is_null())
        .or_else(|| {
            page["items"].as_array().unwrap().iter().find(|item| item["logical_id"] == logical_id)
        })
        .expect("matching node")
        .get("handle")
        .and_then(Value::as_str)
        .expect("handle")
        .to_string()
}

fn find_superseded_node_handle(reader: &mut Reader, logical_id: &str) -> String {
    let page = dispatch(
        reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"identity": logical_id}}),
    )
    .expect("page superseded node");
    page["items"]
        .as_array()
        .expect("page items")
        .iter()
        .find(|item| item["logical_id"] == logical_id && !item["superseded_at"].is_null())
        .expect("matching superseded node")
        .get("handle")
        .and_then(Value::as_str)
        .expect("handle")
        .to_string()
}

fn is_opaque_receipt_cursor(cursor: &str) -> bool {
    cursor.len() == 33
        && cursor.starts_with('r')
        && cursor[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn is20_01_collapse_options_lexical_and_serving_and_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::retrieval_lifecycle_0840(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // 1. Lexical Route::Body with CollapseOptions (max_per_group: 1 across 3 groups).
    let ungrouped = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "body",
            "query": "beacon collapse",
            "property": null,
            "filter": {},
            "view": {},
            "limit": 20,
        }),
    )
    .expect("ungrouped lexical body");
    assert_eq!(ungrouped["items"].as_array().unwrap().len(), 8);
    assert_eq!(ungrouped["query_context"]["grouping"], Value::Null);
    assert_eq!(ungrouped["request"]["collapse"], Value::Null);

    let grouped_body = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "body",
            "query": "beacon collapse",
            "property": null,
            "filter": {},
            "view": {},
            "limit": 20,
            "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
        }),
    )
    .expect("grouped lexical body");
    assert_eq!(grouped_body["status"], "complete");
    assert_eq!(grouped_body["items"].as_array().unwrap().len(), 3);
    assert_eq!(grouped_body["request"]["collapse"]["collapse_by"], "parent_doc");
    assert_eq!(grouped_body["request"]["collapse"]["max_per_group"], 1);
    let grouping = &grouped_body["query_context"]["grouping"];
    assert_eq!(grouping["policy_id"], "grouped_v1");
    assert_eq!(grouping["returned_groups"], 3);
    assert_eq!(grouping["returned_rows"], 3);
    assert_eq!(grouping["max_per_group"], 1);

    // Default max_per_group omits cleanly to 1.
    let grouped_default_max = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "body",
            "query": "beacon collapse",
            "property": null,
            "filter": {},
            "view": {},
            "limit": 20,
            "collapse": {"collapse_by": "parent_doc"},
        }),
    )
    .expect("grouped default max_per_group");
    assert_eq!(grouped_default_max["query_context"]["grouping"]["max_per_group"], 1);
    assert_eq!(grouped_default_max["items"].as_array().unwrap().len(), 3);

    // 2. Lexical Route::Property with CollapseOptions (max_per_group: 2 -> 6 hits across 3 groups).
    let grouped_prop = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "property",
            "query": "beacon",
            "property": "summary",
            "filter": {},
            "view": {},
            "limit": 20,
            "collapse": {"collapse_by": "parent_doc", "max_per_group": 2},
        }),
    )
    .expect("grouped lexical property");
    assert_eq!(grouped_prop["status"], "complete");
    assert_eq!(grouped_prop["items"].as_array().unwrap().len(), 6);
    assert_eq!(grouped_prop["query_context"]["grouping"]["returned_groups"], 3);
    assert_eq!(grouped_prop["query_context"]["grouping"]["returned_rows"], 6);
    assert_eq!(grouped_prop["query_context"]["grouping"]["max_per_group"], 2);

    // 3. Bm25f emits grouping: null without collapse, and refuses Bm25f + collapse with unsupported_constraint.
    let bm25f_ok = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "bm25f",
            "query": "beacon",
            "property": null,
            "filter": {},
            "view": {},
            "limit": 10,
        }),
    )
    .expect("bm25f without collapse");
    assert_eq!(bm25f_ok["query_context"]["grouping"], Value::Null);
    assert_eq!(bm25f_ok["request"]["collapse"], Value::Null);

    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "bm25f",
                "query": "beacon",
                "property": null,
                "filter": {},
                "view": {},
                "limit": 10,
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );

    // 4. Lexical collapse + include_superseded / include_inactive -> invalid_range.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "body",
                "query": "beacon",
                "property": null,
                "filter": {},
                "view": {"include_superseded": true},
                "limit": 10,
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "body",
                "query": "beacon",
                "property": null,
                "filter": {},
                "view": {"include_inactive": true},
                "limit": 10,
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "body",
                "query": "beacon",
                "property": null,
                "filter": {},
                "view": {},
                "limit": 10,
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 0},
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );

    // 5. Serving collapse + refusals (enabled via cached_cpu = true on EmbedderChoice::None engine).
    reader.session.cached_cpu = true;
    let served_collapsed = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "beacon collapse",
            "limit": 20,
            "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
        }),
    )
    .expect("serving with collapse");
    assert_eq!(served_collapsed["status"], "complete");
    assert_eq!(served_collapsed["items"].as_array().unwrap().len(), 3);
    assert_eq!(served_collapsed["query_context"]["grouping"]["returned_groups"], 3);
    assert_eq!(served_collapsed["query_context"]["grouping"]["returned_rows"], 3);
    assert_eq!(served_collapsed["query_context"]["grouping"]["max_per_group"], 1);
    assert_eq!(served_collapsed["query_context"]["ce_active"], false);
    assert_eq!(served_collapsed["query_context"]["rerank_depth"], 0);
    assert_eq!(
        served_collapsed["request"]["collapse"],
        json!({"collapse_by": "parent_doc", "max_per_group": 1})
    );

    // Serving collapse + use_graph_arm / include_superseded / include_inactive -> invalid_range.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 10,
                "use_graph_arm": true,
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 10,
                "view": {"include_superseded": true},
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 10,
                "view": {"include_inactive": true},
                "collapse": {"collapse_by": "parent_doc", "max_per_group": 1},
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );

    reader.session.close().unwrap();
}

#[test]
fn is20_02_serving_read_view_filter_graph_options_snippets_hints_and_vectors_attribution() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::retrieval_lifecycle_0840(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    reader.session.cached_cpu = true;

    // 1. ReadView include_superseded on ActiveOnly DB -> SoftFallback { branch: "Vector" } (no fabricated reason!).
    let sup_res = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "superseded vector note sentinel",
            "limit": 10,
            "view": {"include_superseded": true},
            "include_snippets": true,
            "include_hints": true,
        }),
    )
    .expect("serving with include_superseded");
    assert_eq!(sup_res["query_context"]["soft_fallback"], json!({"branch": "Vector"}));
    assert!(
        sup_res["query_context"]["soft_fallback"].get("reason").is_none(),
        "SoftFallback must never fabricate a reason field"
    );
    assert_eq!(sup_res["request"]["view"]["include_superseded"], true);
    assert_eq!(sup_res["request"]["include_snippets"], true);
    assert_eq!(sup_res["request"]["include_hints"], true);
    assert!(sup_res["query_context"]["hints"].is_array());
    let items = sup_res["items"].as_array().unwrap();
    assert!(items.len() >= 2, "expected both historical and current revisions: {items:?}");
    for item in items {
        assert_eq!(item["snippet"]["state"], "available");
        assert!(item["snippet"]["text"].is_string());
        assert_eq!(item["snippet"]["byte_ranges"], "half_open_utf8");
    }

    // 2. SearchFilter: kind, attributes, property_predicates, status, and conflict check.
    let filtered = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "beacon collapse",
            "limit": 20,
            "filter": {
                "kind": "chunk",
                "attributes": [["summary", "beacon guide-alpha summary 0"]],
                "property_predicates": [{"key": "parent_doc", "op": "eq", "value": "guide-alpha"}]
            },
        }),
    )
    .expect("serving with SearchFilter");
    let f_items = filtered["items"].as_array().unwrap();
    assert_eq!(f_items.len(), 1);
    assert_eq!(f_items[0]["native_id"]["value"], "collapse:guide-alpha:0");
    assert_eq!(filtered["request"]["filter"]["kind"], "chunk");
    assert_eq!(
        filtered["request"]["filter"]["attributes"],
        json!([["summary", "beacon guide-alpha summary 0"]])
    );
    // status filter is forwarded to Engine ReadContextV1 (filtering out non-matching status).
    let status_filtered = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "beacon collapse",
            "limit": 20,
            "filter": {
                "kind": "chunk",
                "status": "nonexistent_status"
            },
        }),
    )
    .expect("serving with status filter");
    assert_eq!(status_filtered["items"].as_array().unwrap().len(), 0);
    assert_eq!(status_filtered["request"]["filter"]["status"], "nonexistent_status");

    // Dual top-level property_predicates + filter.property_predicates -> unsupported_constraint.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 10,
                "property_predicates": [{"key": "parent_doc", "op": "eq", "value": "guide-alpha"}],
                "filter": {
                    "property_predicates": [{"key": "parent_doc", "op": "eq", "value": "guide-beta"}]
                }
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );

    // 3. GraphArmOptions: valid and invalid (validated even when use_graph_arm = false!).
    let ok_graph_opts = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "beacon",
            "limit": 5,
            "use_graph_arm": false,
            "graph_options": {
                "graph_seed": "fused_top_k",
                "graph_seed_k": 5,
                "graph_edge_kinds": ["links"],
                "graph_edge_predicates": [{"key": "weight", "op": "gte", "value": 1}]
            }
        }),
    )
    .expect("valid graph_options with use_graph_arm=false");
    assert_eq!(ok_graph_opts["request"]["graph_options"]["graph_seed"], "fused_top_k");
    assert_eq!(ok_graph_opts["request"]["graph_options"]["graph_seed_k"], 5);

    // Invalid graph_seed -> invalid_range (even when use_graph_arm = false).
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 5,
                "use_graph_arm": false,
                "graph_options": {"graph_seed": "bogus"}
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );
    // graph_seed_k out of 1..=100 -> invalid_range.
    for bad_k in [0_usize, 101] {
        assert_eq!(
            dispatch(
                &mut reader,
                json!({
                    "op": "serving",
                    "query": "beacon",
                    "limit": 5,
                    "use_graph_arm": false,
                    "graph_options": {"graph_seed_k": bad_k}
                }),
            )
            .unwrap_err(),
            "invalid_range"
        );
    }
    // Empty graph_edge_kinds entry -> unsupported_constraint.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 5,
                "use_graph_arm": false,
                "graph_options": {"graph_edge_kinds": [""]}
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );
    // > 32 graph_edge_predicates -> unsupported_constraint.
    let too_many_preds: Vec<Value> =
        (0..33).map(|i| json!({"key": "k", "op": "eq", "value": i})).collect();
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "beacon",
                "limit": 5,
                "use_graph_arm": false,
                "graph_options": {"graph_edge_predicates": too_many_preds}
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );

    // 4. D-01 withholding: --no-show-inactive hides superseded/pending rows returned by serving.
    reader.session.close().unwrap();
    let mut no_inactive = Reader::new(
        Session::attach(
            &path,
            Policy { no_show_inactive: true, show_erased: false, show_payloads: false },
        )
        .unwrap(),
    );
    no_inactive.session.cached_cpu = true;
    let withheld_res = dispatch(
        &mut no_inactive,
        json!({
            "op": "serving",
            "query": "superseded vector note sentinel",
            "limit": 10,
            "view": {"include_superseded": true},
        }),
    )
    .expect("serving with no_show_inactive");
    assert!(
        withheld_res["scope"]["withheld"].as_u64().unwrap() >= 1,
        "superseded row must be withheld under --no-show-inactive: {withheld_res}"
    );
    let visible_items = withheld_res["items"].as_array().unwrap();
    assert!(!visible_items.is_empty());
    for item in visible_items {
        for origin in item["origin"]["targets"].as_array().unwrap() {
            assert_eq!(origin["record"]["inactive_or_history"], false);
            assert_eq!(origin["record"]["superseded_at"], Value::Null);
        }
    }
    no_inactive.session.close().unwrap();

    // 5. vectors() ActiveOnly attribution (strict positive + all negative guards).
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // Positive: ActiveOnly + superseded active-state non-graph enrolled kind + up_to_date terminal -> note!
    let sup_note_h = find_superseded_node_handle(&mut reader, "vec-sup-note");
    let sup_vec = dispatch(&mut reader, json!({"op": "vectors", "handle": sup_note_h})).unwrap();
    assert_eq!(sup_vec["items"], json!([]));
    assert_eq!(sup_vec["scope"]["vector_retention"], "active_only");
    assert_eq!(
        sup_vec["scope"]["materialization_note"],
        "absent_under_active_only_retention_policy"
    );

    // Negative 1: current active vector exists -> items non-empty -> null.
    let cur_note_h = find_node_handle(&mut reader, "vec-sup-note");
    let cur_vec = dispatch(&mut reader, json!({"op": "vectors", "handle": cur_note_h})).unwrap();
    assert!(!cur_vec["items"].as_array().unwrap().is_empty());
    assert_eq!(cur_vec["scope"]["vector_retention"], "active_only");
    assert_eq!(cur_vec["scope"]["materialization_note"], Value::Null);

    // Negative 2: superseded non-vectorized kind ("memo") -> null.
    let sup_memo_h = find_superseded_node_handle(&mut reader, "vec-nonvec-memo");
    let sup_memo_vec =
        dispatch(&mut reader, json!({"op": "vectors", "handle": sup_memo_h})).unwrap();
    assert_eq!(sup_memo_vec["scope"]["materialization_note"], Value::Null);

    // Negative 3: Pending / Deleted rows -> null.
    let pending_h = find_node_handle(&mut reader, "staged-pending-parent");
    let pending_vec = dispatch(&mut reader, json!({"op": "vectors", "handle": pending_h})).unwrap();
    assert_eq!(pending_vec["scope"]["materialization_note"], Value::Null);

    let deleted_h = find_node_handle(&mut reader, "retired-deleted-node");
    let deleted_vec = dispatch(&mut reader, json!({"op": "vectors", "handle": deleted_h})).unwrap();
    assert_eq!(deleted_vec["scope"]["materialization_note"], Value::Null);
    reader.session.close().unwrap();

    // Negative 4: AllRevisions DB -> always null even for superseded enrolled node.
    let dir2 = tempfile::tempdir().unwrap();
    let path2 = fixtures::database(dir2.path());
    {
        let opened = Engine::open_with_choice(&path2, EmbedderChoice::None).unwrap();
        opened.engine.write(&[fixtures::node("alpha", "updated text")]).unwrap();
        opened.engine.close().unwrap();
    }
    let mut r2 = Reader::new(Session::attach(&path2, Policy::default()).unwrap());
    let sup_alpha = find_superseded_node_handle(&mut r2, "alpha");
    let vec_all = dispatch(&mut r2, json!({"op": "vectors", "handle": sup_alpha})).unwrap();
    assert_eq!(vec_all["scope"]["vector_retention"], "all_revisions");
    assert_eq!(vec_all["scope"]["materialization_note"], Value::Null);
    r2.session.close().unwrap();

    // Negative 5..8 on ActiveOnly DB: row_kind='graph', whitespace-only body,
    // missing _fathomdb_projection_terminal, and Class::Edge ('edge_fact' unenrolled).
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        // Superseded enrolled-kind ('note') node with row_kind = 'graph'.
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, source_id, logical_id, state, row_kind, superseded_at, scope) \
             VALUES (980001, 'note', 'graph node body', 'fixture:is20', 'vec-neg-graph', 'active', 'graph', 1700000000, '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_projection_terminal(write_cursor, state) VALUES (980001, 'up_to_date')",
            [],
        )
        .unwrap();
        // Superseded enrolled-kind ('note') node with whitespace-only body.
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, source_id, logical_id, state, row_kind, superseded_at, scope) \
             VALUES (980002, 'note', '   \t\n  ', 'fixture:is20', 'vec-neg-ws', 'active', 'document', 1700000000, '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_projection_terminal(write_cursor, state) VALUES (980002, 'up_to_date')",
            [],
        )
        .unwrap();
        // Superseded Class::Edge with non-empty body (eligible while default 'edge_fact' is enrolled)
        // and superseded Class::Edge with whitespace-only body (always ineligible).
        conn.execute(
            "INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, body, source_id, logical_id, superseded_at, scope) \
             VALUES (980003, 'relates', 'vec-sup-note', 'doc:fanout-parent', 'edge fact body', 'fixture:is20', 'vec-pos-edge', 1700000000, '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_projection_terminal(write_cursor, state) VALUES (980003, 'up_to_date')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, body, source_id, logical_id, superseded_at, scope) \
             VALUES (980004, 'relates', 'vec-sup-note', 'doc:fanout-parent', '   \t ', 'fixture:is20', 'vec-neg-edge-ws', 1700000000, '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_projection_terminal(write_cursor, state) VALUES (980004, 'up_to_date')",
            [],
        )
        .unwrap();
        // Delete _fathomdb_projection_terminal for vec-sup-note's superseded row so it becomes ineligible.
        conn.execute(
            "DELETE FROM _fathomdb_projection_terminal WHERE write_cursor IN \
             (SELECT write_cursor FROM canonical_nodes WHERE scope='' AND logical_id='vec-sup-note' AND superseded_at IS NOT NULL)",
            [],
        )
        .unwrap();
    }
    let mut r_neg = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let graph_h = find_superseded_node_handle(&mut r_neg, "vec-neg-graph");
    let graph_vec = dispatch(&mut r_neg, json!({"op": "vectors", "handle": graph_h})).unwrap();
    assert_eq!(graph_vec["scope"]["materialization_note"], Value::Null);

    let ws_h = find_superseded_node_handle(&mut r_neg, "vec-neg-ws");
    let ws_vec = dispatch(&mut r_neg, json!({"op": "vectors", "handle": ws_h})).unwrap();
    assert_eq!(ws_vec["scope"]["materialization_note"], Value::Null);

    let missing_term_h = find_superseded_node_handle(&mut r_neg, "vec-sup-note");
    let missing_term_vec =
        dispatch(&mut r_neg, json!({"op": "vectors", "handle": missing_term_h})).unwrap();
    assert_eq!(missing_term_vec["scope"]["materialization_note"], Value::Null);

    // Without 'edge_fact' enrolled in _fathomdb_vector_kinds -> superseded Class::Edge returns null.
    let edge_pos_page = dispatch(
        &mut r_neg,
        json!({"op": "page", "class": "edge", "after": "0", "limit": 50, "filter": {"identity": "vec-pos-edge"}}),
    )
    .expect("page superseded body edge");
    let edge_pos_h = edge_pos_page["items"][0]["handle"].as_str().expect("edge handle").to_string();
    let edge_pos_vec =
        dispatch(&mut r_neg, json!({"op": "vectors", "handle": edge_pos_h})).unwrap();
    assert_eq!(edge_pos_vec["scope"]["materialization_note"], Value::Null);
    r_neg.session.close().unwrap();

    // Enroll 'edge_fact' in _fathomdb_vector_kinds: non-empty body edge becomes eligible,
    // while whitespace-only body edge remains null.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_kinds(kind, profile) SELECT 'edge_fact', profile FROM _fathomdb_vector_kinds LIMIT 1",
            [],
        )
        .unwrap();
    }
    let mut r_ef = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let edge_ef_page = dispatch(
        &mut r_ef,
        json!({"op": "page", "class": "edge", "after": "0", "limit": 50, "filter": {"identity": "vec-pos-edge"}}),
    )
    .expect("page edge with edge_fact");
    let edge_ef_h = edge_ef_page["items"][0]["handle"].as_str().expect("edge handle").to_string();
    let edge_ef_vec = dispatch(&mut r_ef, json!({"op": "vectors", "handle": edge_ef_h})).unwrap();
    assert_eq!(
        edge_ef_vec["scope"]["materialization_note"],
        "absent_under_active_only_retention_policy"
    );

    let edge_ws_page = dispatch(
        &mut r_ef,
        json!({"op": "page", "class": "edge", "after": "0", "limit": 50, "filter": {"identity": "vec-neg-edge-ws"}}),
    )
    .expect("page superseded whitespace edge");
    let edge_ws_h =
        edge_ws_page["items"][0]["handle"].as_str().expect("edge ws handle").to_string();
    let edge_ws_vec = dispatch(&mut r_ef, json!({"op": "vectors", "handle": edge_ws_h})).unwrap();
    assert_eq!(edge_ws_vec["scope"]["materialization_note"], Value::Null);
    r_ef.session.close().unwrap();
}

#[cfg(feature = "cached-cpu")]
#[test]
fn is20_01_02_cached_cpu_live_active_only_soft_fallback_and_collapse() {
    use fathomdb_engine::{
        EmbedderChoice, Engine, EngineConfig, PreparedWrite, PropertyMap, PropertyValue,
        VectorRetentionMode,
    };
    let cache_root = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .expect("XDG_CACHE_HOME or HOME must be set");
    let bge_dir = cache_root.join("fathomdb/embedders/0b2926f8a9b1");
    assert!(bge_dir.join("model.safetensors").is_file(), "BGE cache missing");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("is20-cached-cpu.sqlite");
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics).unwrap();
    let open_bge = || {
        Engine::open_with_choice_and_config(
            &path,
            EmbedderChoice::Default,
            EngineConfig {
                scheduler_runtime_threads: Some(1),
                embedder_pool_size: Some(1),
                embedder_call_timeout_ms: Some(25_000),
                ..EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly)
            },
        )
        .unwrap()
    };
    {
        let opened = open_bge();
        opened.engine.configure_vector_kind_for_test("chunk").unwrap();
        opened
            .engine
            .configure_projections(
                &[fixtures::projection_spec(
                    "parent_doc",
                    &[fathomdb_engine::ProjectionRole::Filterable],
                    None,
                    None,
                    None,
                )],
                &[],
            )
            .unwrap();
        let mut writes = Vec::new();
        for (grp, n) in [("g1", 2_usize), ("g2", 2)] {
            for i in 0..n {
                let mut props = PropertyMap::new();
                props.insert("parent_doc".into(), PropertyValue::String(grp.into()));
                writes.push(PreparedWrite::Node {
                    kind: "chunk".into(),
                    body: format!("orbital beacon {grp} passage {i}"),
                    source_id: SourceId::new("fixture:cached-is20").unwrap(),
                    logical_id: Some(format!("c:{grp}:{i}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props),
                });
            }
        }
        opened.engine.write(&writes).unwrap();
        opened.engine.drain(30_000).unwrap();
        // Supersede c:g1:0 so historical version exists under ActiveOnly.
        let mut props = PropertyMap::new();
        props.insert("parent_doc".into(), PropertyValue::String("g1".into()));
        opened
            .engine
            .write(&[PreparedWrite::Node {
                kind: "chunk".into(),
                body: "orbital beacon g1 passage 0 v2".into(),
                source_id: SourceId::new("fixture:cached-is20").unwrap(),
                logical_id: Some("c:g1:0".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            }])
            .unwrap();
        opened.engine.drain(30_000).unwrap();
        opened.engine.close().unwrap();
    }
    // Second open establishes 45-probe baseline for read-only attach_mode(..., true).
    open_bge().engine.close().unwrap();

    let mut reader = Reader::new(Session::attach_mode(&path, Policy::default(), true).unwrap());
    // 1. Live CollapseOptions with real dense vector hits + zero CE.
    let collapsed = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "orbital beacon passage",
            "limit": 10,
            "collapse": {"collapse_by": "parent_doc", "max_per_group": 1}
        }),
    )
    .expect("live cached-cpu serving collapse");
    assert_eq!(collapsed["items"].as_array().unwrap().len(), 2);
    assert!(collapsed["query_context"]["vector_hits"].as_u64().unwrap() >= 2);
    assert_eq!(collapsed["query_context"]["degradations"], json!([]));
    assert_eq!(collapsed["query_context"]["grouping"]["returned_groups"], 2);
    assert_eq!(collapsed["query_context"]["ce_active"], false);

    // 2. Live ActiveOnly SoftFallback { branch: "Vector" } with empty degradations and truthful hints.
    let fallback = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "orbital beacon passage",
            "limit": 10,
            "view": {"include_superseded": true},
            "include_hints": true,
        }),
    )
    .expect("live ActiveOnly SoftFallback");
    assert_eq!(fallback["query_context"]["degradations"], json!([]));
    assert_eq!(fallback["query_context"]["soft_fallback"], json!({"branch": "Vector"}));
    assert!(fallback["query_context"]["soft_fallback"].get("reason").is_none());
    // Hints inspects degradations (empty here), not soft_fallback.
    let hints = fallback["query_context"]["hints"].as_array().unwrap();
    assert!(!hints.iter().any(|h| h["reason"] == "degraded"));

    reader.session.close().unwrap();
}

#[test]
fn is20_03_browse_lifecycle_state_filter_and_actuation_receipts_d01_matrix() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::retrieval_lifecycle_0840(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // 1. Browse filter.state: pending / deleted / active + error ordering.
    let pending_page = dispatch(
        &mut reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"state": "pending"}}),
    )
    .expect("page state=pending");
    let pending_ids: BTreeSet<String> = pending_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["logical_id"].as_str().unwrap().to_string())
        .collect();
    assert!(pending_ids.contains("staged-pending-parent"));
    assert!(pending_ids.contains("staged-pending-chunk-1"));
    assert!(pending_page["items"].as_array().unwrap().iter().all(|v| v["state"] == "pending"));

    let deleted_page = dispatch(
        &mut reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"state": "deleted"}}),
    )
    .expect("page state=deleted");
    assert!(deleted_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["logical_id"] == "retired-deleted-node"));
    assert!(deleted_page["items"].as_array().unwrap().iter().all(|v| v["state"] == "deleted"));

    // Non-node class with bogus state must return unsupported_constraint BEFORE invalid_range!
    for class in ["edge", "current", "log"] {
        assert_eq!(
            dispatch(
                &mut reader,
                json!({"op": "page", "class": class, "after": "0", "limit": 10, "filter": {"state": "bogus"}}),
            )
            .unwrap_err(),
            "unsupported_constraint"
        );
    }
    // Node class with bogus state -> invalid_range.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "page", "class": "node", "after": "0", "limit": 10, "filter": {"state": "bogus"}}),
        )
        .unwrap_err(),
        "invalid_range"
    );

    // 2. Actuation receipts listing, exact handle links, and opaque r<32-hex> pagination.
    let page1 = dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 2}))
        .expect("actuation_receipts page 1");
    assert_eq!(page1["status"], "partial");
    assert_eq!(page1["items"].as_array().unwrap().len(), 2);
    let cursor1 = page1["scope"]["continuation"].as_str().expect("receipt cursor").to_string();
    assert!(is_opaque_receipt_cursor(&cursor1), "expected r<32-hex>, got {cursor1}");
    // Cursor must not leak raw operation_id.
    assert!(!cursor1.contains("act:is20"));

    // Mismatched filter/outcome with cursor -> reference_expired.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "actuation_receipts", "limit": 2, "outcome": "committed", "after": cursor1}),
        )
        .unwrap_err(),
        "reference_expired"
    );
    assert_eq!(
        dispatch(&mut reader, json!({"op": "actuation_receipts", "after": "not-a-cursor"}))
            .unwrap_err(),
        "reference_expired"
    );
    assert_eq!(
        dispatch(&mut reader, json!({"op": "actuation_receipts", "outcome": "bogus"})).unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 0})).unwrap_err(),
        "invalid_range"
    );

    let page2 =
        dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 2, "after": cursor1}))
            .expect("actuation_receipts page 2");
    assert_eq!(page2["status"], "complete");
    assert_eq!(page2["scope"]["continuation"], Value::Null);
    let all_receipts: Vec<Value> = page1["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(page2["items"].as_array().unwrap().iter())
        .cloned()
        .collect();
    assert_eq!(all_receipts.len(), 3);

    // Cutover receipt has affected_targets with live handles that open in detail().
    let cutover = all_receipts
        .iter()
        .find(|r| r["operation_id"] == "act:is20-01-cutover-v2")
        .expect("cutover receipt");
    assert_eq!(cutover["redacted_by_policy"], false);
    let targets = cutover["affected_targets"].as_array().unwrap();
    assert!(!targets.is_empty());
    let first_handle = targets[0]["handle"].as_str().unwrap();
    let detail = dispatch(&mut reader, json!({"op": "detail", "handle": first_handle}))
        .expect("open affected target handle");
    assert_eq!(detail["status"], "complete");

    // Refused receipt is visible when its refs are permitted, or redacted if its ref is missing!
    let refused = all_receipts
        .iter()
        .find(|r| r["operation_id"] == "act:is20-02-refused-mismatch")
        .expect("refused receipt");
    // `rev:wrong-staged-rev` does not exist in _fathomdb_artifact_revisions -> MUST fail closed!
    assert_eq!(refused["outcome"], "refused");
    assert_eq!(refused["redacted_by_policy"], true);
    assert_eq!(refused["scope"], Value::Null, "unscoped redacted receipt must redact scope");
    assert_eq!(refused["request_sha256"], Value::Null);
    assert_eq!(refused["refused_operation_index"], Value::Null);
    assert_eq!(refused["refused_field_path"], Value::Null);
    assert_eq!(refused["reason_codes"], json!([]));
    assert_eq!(refused["affected_revision_ids"], json!([]));
    assert_eq!(refused["affected_targets"], json!([]));
    assert_eq!(refused["source_refs"], json!([]));
    assert_eq!(refused["pending_projection_write_cursors"], json!([]));
    assert_eq!(refused["closure_operation_ids"], json!([]));
    assert_eq!(refused["projection_generation_id"], Value::Null);
    assert_eq!(refused["resulting_dependency_generation"], Value::Null);

    // Scoped request (`scope: ""`) retains `scope: ""` on a redacted receipt while still redacting all 11 sensitive columns.
    let scoped_list =
        dispatch(&mut reader, json!({"op": "actuation_receipts", "scope": "", "limit": 50}))
            .expect("scoped actuation_receipts");
    let scoped_refused = scoped_list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation_id"] == "act:is20-02-refused-mismatch")
        .expect("scoped refused receipt");
    assert_eq!(scoped_refused["redacted_by_policy"], true);
    assert_eq!(scoped_refused["scope"], "");
    assert_eq!(scoped_refused["request_sha256"], Value::Null);
    assert_eq!(scoped_refused["reason_codes"], json!([]));

    // Receipt cursor FIFO eviction (> 64 cursors) & policy-mismatch rejection.
    let first_fifo_cursor = dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 1}))
        .unwrap()["scope"]["continuation"]
        .as_str()
        .unwrap()
        .to_string();
    let mut last_fifo_cursor = first_fifo_cursor.clone();
    for _ in 0..64 {
        last_fifo_cursor = dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 1}))
            .unwrap()["scope"]["continuation"]
            .as_str()
            .unwrap()
            .to_string();
    }
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "actuation_receipts", "limit": 1, "after": first_fifo_cursor})
        )
        .unwrap_err(),
        "reference_expired",
        "oldest receipt cursor must be evicted once >64 cursors are minted"
    );
    // 65th cursor is still valid under the matching policy.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "actuation_receipts", "limit": 1, "after": last_fifo_cursor})
        )
        .unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // Policy mismatch must reject cursor with reference_expired.
    let pol_cursor = dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 1}))
        .unwrap()["scope"]["continuation"]
        .as_str()
        .unwrap()
        .to_string();
    reader.session.policy.show_erased = true;
    assert_eq!(
        dispatch(&mut reader, json!({"op": "actuation_receipts", "limit": 1, "after": pol_cursor}))
            .unwrap_err(),
        "reference_expired",
        "policy change must invalidate previously minted receipt cursor"
    );
    reader.session.close().unwrap();

    // 3. --no-show-inactive hides pending browse AND redacts cutover receipt (which references superseded rev:cutover-v1).
    let mut no_inactive = Reader::new(
        Session::attach(
            &path,
            Policy { no_show_inactive: true, show_erased: false, show_payloads: false },
        )
        .unwrap(),
    );
    let pending_hidden = dispatch(
        &mut no_inactive,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"state": "pending"}}),
    )
    .unwrap();
    assert_eq!(pending_hidden["items"].as_array().unwrap().len(), 0);

    let r_ni =
        dispatch(&mut no_inactive, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
    let cutover_ni = r_ni["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation_id"] == "act:is20-01-cutover-v2")
        .unwrap();
    assert_eq!(cutover_ni["redacted_by_policy"], true);
    assert_eq!(cutover_ni["scope"], Value::Null);
    assert_eq!(cutover_ni["affected_targets"], json!([]));
    // Normal active canonical put receipt remains unredacted under --no-show-inactive.
    let put_ni = r_ni["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation_id"] == "act:is20-03-put-canonical")
        .unwrap();
    assert_eq!(put_ni["redacted_by_policy"], false);
    no_inactive.session.close().unwrap();

    // 4. Deep D-01 matrix on a dedicated DB: >256 refs display truncation vs ref #260 unpermitted,
    //    >1024 refs fail-closed, erased tombstone (valid & tampered), and queued + executing erasure requests (Nit #1).
    let d01_dir = tempfile::tempdir().unwrap();
    let d01_path = d01_dir.path().join("d01-receipts.sqlite");
    {
        let opened = Engine::open_with_choice_and_config(
            &d01_path,
            EmbedderChoice::None,
            EngineConfig {
                physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
                ..Default::default()
            },
        )
        .unwrap();
        let batch = fathomdb_engine::ActuationBatchV1::new(
            "op:01-many-ok",
            vec![fathomdb_engine::ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "many refs ok".into(),
                source_id: SourceId::new("src:many-ok").unwrap(),
                logical_id: Some("doc:many-ok".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:many-ok").unwrap(),
                    SourceVersionId::new("ver:many-ok").unwrap(),
                ),
            })],
        )
        .unwrap();
        opened.engine.actuate(batch).unwrap();
        let batch2 = fathomdb_engine::ActuationBatchV1::new(
            "op:02-tail-bad",
            vec![fathomdb_engine::ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "tail bad ref".into(),
                source_id: SourceId::new("src:tail-bad").unwrap(),
                logical_id: Some("doc:tail-bad".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:tail-bad").unwrap(),
                    SourceVersionId::new("ver:tail-bad").unwrap(),
                ),
            })],
        )
        .unwrap();
        opened.engine.actuate(batch2).unwrap();
        let batch3 = fathomdb_engine::ActuationBatchV1::new(
            "op:03-over-1024",
            vec![fathomdb_engine::ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "over 1024 refs".into(),
                source_id: SourceId::new("src:over-1024").unwrap(),
                logical_id: Some("doc:over-1024".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:over-1024").unwrap(),
                    SourceVersionId::new("ver:over-1024").unwrap(),
                ),
            })],
        )
        .unwrap();
        opened.engine.actuate(batch3).unwrap();
        opened.engine.close().unwrap();
    }
    // Insert extra valid source_id refs (>256 for op:01-many-ok; >256 + 1 missing artifact_revision_id at #260 for op:02-tail-bad;
    // 1025 refs for op:03-over-1024; plus valid & tampered erased tombstones).
    {
        let conn = rusqlite::Connection::open(&d01_path).unwrap();
        for i in 0..260_usize {
            conn.execute(
                "INSERT OR IGNORE INTO _fathomdb_actuation_receipt_source_refs(scope,operation_id,schema_version,ref_kind,ref_value) VALUES ('','op:01-many-ok',1,'source_id',?1)",
                [format!("src:ok-{i:04}")],
            )
            .unwrap();
            conn.execute(
                "INSERT OR IGNORE INTO _fathomdb_actuation_receipt_source_refs(scope,operation_id,schema_version,ref_kind,ref_value) VALUES ('','op:02-tail-bad',1,'source_id',?1)",
                [format!("src:ok-{i:04}")],
            )
            .unwrap();
        }
        // Ref #261 (sorts after 'source_id' or at end of 'artifact_revision_id' > 256): missing artifact_revision_id!
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipt_source_refs(scope,operation_id,schema_version,ref_kind,ref_value) VALUES ('','op:02-tail-bad',1,'source_revision_id','zzz-missing-ref-past-256')",
            [],
        )
        .unwrap();
        for i in 0..1025_usize {
            conn.execute(
                "INSERT OR IGNORE INTO _fathomdb_actuation_receipt_source_refs(scope,operation_id,schema_version,ref_kind,ref_value) VALUES ('','op:03-over-1024',1,'source_id',?1)",
                [format!("src:cap-{i:04}")],
            )
            .unwrap();
        }
        // Valid erased tombstone.
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(scope,operation_id,schema_version,request_sha256,operations_count,outcome,refused_operation_index,refused_field_path,reason_codes_json,affected_revision_ids_json,resulting_write_boundary,resulting_dependency_generation,pending_projection_write_cursors_json,closure_operation_ids_json,projection_generation_id) \
             VALUES ('','op:04-erased-valid',1,NULL,NULL,'erased',NULL,NULL,'[]','[]',NULL,NULL,'[]','[]',NULL)",
            [],
        )
        .unwrap();
        // Tampered erased tombstone (non-null projection_generation_id).
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(scope,operation_id,schema_version,request_sha256,operations_count,outcome,refused_operation_index,refused_field_path,reason_codes_json,affected_revision_ids_json,resulting_write_boundary,resulting_dependency_generation,pending_projection_write_cursors_json,closure_operation_ids_json,projection_generation_id) \
             VALUES ('','op:05-erased-tampered',1,NULL,NULL,'erased',NULL,NULL,'[]','[]',NULL,NULL,'[]','[]','tampered-gen')",
            [],
        )
        .unwrap();
        // Refused ActivateStagedSource receipt referencing ONLY an active artifact_revision_id (no source_id ref).
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(scope,operation_id,schema_version,request_sha256,operations_count,outcome,refused_operation_index,refused_field_path,reason_codes_json,affected_revision_ids_json,resulting_write_boundary,resulting_dependency_generation,pending_projection_write_cursors_json,closure_operation_ids_json,projection_generation_id) \
             VALUES ('','op:06-refused-rev-only',1,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',1,'refused',0,'operations[0].staged_revision_id','[\"staged_revision_mismatch\"]','[]',NULL,NULL,'[]','[]',NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipt_source_refs(scope,operation_id,schema_version,ref_kind,ref_value) \
             VALUES ('','op:06-refused-rev-only',1,'artifact_revision_id','rev:many-ok')",
            [],
        )
        .unwrap();
    }

    // Default policy (!show_erased):
    let mut r_def = Reader::new(Session::attach(&d01_path, Policy::default()).unwrap());
    let list_def = dispatch(&mut r_def, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
    let items_def = list_def["items"].as_array().unwrap();
    // Revision-only refused receipt referencing an active revision is unredacted when no erasure is active.
    let rev_only_def =
        items_def.iter().find(|r| r["operation_id"] == "op:06-refused-rev-only").unwrap();
    assert_eq!(rev_only_def["redacted_by_policy"], false);
    // Both erased tombstones withheld when !show_erased.
    assert!(!items_def.iter().any(|r| r["outcome"] == "erased"));
    let many_ok = items_def.iter().find(|r| r["operation_id"] == "op:01-many-ok").unwrap();
    assert_eq!(many_ok["redacted_by_policy"], false);
    assert_eq!(many_ok["source_refs"].as_array().unwrap().len(), 256);
    assert_eq!(many_ok["source_refs_truncated"], true);
    assert!(many_ok["source_refs_total"].as_u64().unwrap() > 256);

    let tail_bad = items_def.iter().find(|r| r["operation_id"] == "op:02-tail-bad").unwrap();
    assert_eq!(tail_bad["redacted_by_policy"], true, "unpermitted ref past 256 must fail closed");

    let over_1024 = items_def.iter().find(|r| r["operation_id"] == "op:03-over-1024").unwrap();
    assert_eq!(over_1024["redacted_by_policy"], true, ">1024 source refs must fail closed");
    r_def.session.close().unwrap();

    // --show-erased: valid erased tombstone emitted; tampered erased tombstone STILL withheld!
    let mut r_er = Reader::new(
        Session::attach(
            &d01_path,
            Policy { no_show_inactive: false, show_erased: true, show_payloads: false },
        )
        .unwrap(),
    );
    let list_er = dispatch(&mut r_er, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
    let items_er = list_er["items"].as_array().unwrap();
    assert!(items_er
        .iter()
        .any(|r| r["operation_id"] == "op:04-erased-valid" && r["outcome"] == "erased"));
    assert!(
        !items_er.iter().any(|r| r["operation_id"] == "op:05-erased-tampered"),
        "tampered erased tombstone must fail closed even under --show-erased"
    );
    r_er.session.close().unwrap();

    // Queued & in-flight (`executing` — Nit #1!) erasure request in scope "" fails closed on source_id refs when !show_erased!
    {
        let opened = Engine::open_with_choice_and_config(
            &d01_path,
            EmbedderChoice::None,
            EngineConfig {
                physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
                ..Default::default()
            },
        )
        .unwrap();
        opened
            .engine
            .write(&[fixtures::node_with(
                "document",
                Some("doc:unrelated-for-queue"),
                "unrelated row for queued erasure test",
                "src:unrelated",
                InitialState::Active,
                None,
                None,
                None,
            )])
            .unwrap();
        let eng = Arc::new(opened.engine);
        let mut maint = eng.begin_erasure_maintenance(1000).unwrap();
        assert!(matches!(
            maint.queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src:unrelated".into() },
                "a1b2c3d4e5f60718293a4b5c6d7e8f90",
            ),
            Ok(QueueResult::Accepted { .. })
        ));
        maint.close().unwrap();
        drop(maint);
        eng.close().unwrap();
    }
    let mut r_q = Reader::new(Session::attach(&d01_path, Policy::default()).unwrap());
    for phase in ["queued", "executing", "sanitizing", "finalizing"] {
        if phase != "queued" {
            let conn = rusqlite::Connection::open(&d01_path).unwrap();
            conn.execute(
                "UPDATE _fathomdb_erasure_requests SET payload = json_set(payload, '$.status.phase', ?1)",
                [phase],
            )
            .unwrap();
        }
        let list_q = dispatch(&mut r_q, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
        let rec_q = list_q["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["operation_id"] == "op:01-many-ok")
            .unwrap();
        assert_eq!(
            rec_q["redacted_by_policy"], true,
            "in-flight erasure phase={phase} must redact receipts with source_id refs when !show_erased"
        );
        // P2-4: revision-only refused ActivateStagedSource receipt must ALSO be redacted under non-terminal erasure!
        let rev_only_q = list_q["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["operation_id"] == "op:06-refused-rev-only")
            .unwrap();
        assert_eq!(
            rev_only_q["redacted_by_policy"], true,
            "in-flight erasure phase={phase} must redact revision-only refused receipts when !show_erased"
        );
    }
    // Terminal phase ('complete') must NOT spuriously redact unrelated receipts.
    {
        let conn = rusqlite::Connection::open(&d01_path).unwrap();
        conn.execute(
            "UPDATE _fathomdb_erasure_requests SET payload = json_set(payload, '$.status.phase', 'complete')",
            [],
        )
        .unwrap();
    }
    let list_done = dispatch(&mut r_q, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
    let rec_done = list_done["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation_id"] == "op:01-many-ok")
        .unwrap();
    assert_eq!(rec_done["redacted_by_policy"], false);
    let rev_only_done = list_done["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation_id"] == "op:06-refused-rev-only")
        .unwrap();
    assert_eq!(rev_only_done["redacted_by_policy"], false);

    // IS-50 hardening: active _fathomdb_physical_erasure and _fathomdb_fts_sanitation
    // (phase IN ('cleaning', 'finalizing')) in _fathomdb_open_state must redact receipts when
    // !show_erased, while phase='dirty' must not, and show_erased=true must still permit them.
    for (open_key, open_val, should_redact) in [
        ("_fathomdb_physical_erasure", r#"{"phase":"executing"}"#, true),
        ("_fathomdb_fts_sanitation", r#"{"phase":"cleaning"}"#, true),
        ("_fathomdb_fts_sanitation", r#"{"phase":"finalizing"}"#, true),
        ("_fathomdb_fts_sanitation", r#"{"phase":"unknown_future_phase"}"#, true),
        ("_fathomdb_fts_sanitation", r#"{}"#, true),
        ("_fathomdb_fts_sanitation", r#"{"phase":"clean"}"#, false),
        ("_fathomdb_fts_sanitation", r#"{"phase":"dirty"}"#, false),
    ] {
        {
            let conn = rusqlite::Connection::open(&d01_path).unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES (?1, ?2)",
                rusqlite::params![open_key, open_val],
            )
            .unwrap();
        }
        let list_os = dispatch(&mut r_q, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
        let rec_os = list_os["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["operation_id"] == "op:01-many-ok")
            .unwrap();
        assert_eq!(
            rec_os["redacted_by_policy"], should_redact,
            "open_state {open_key}={open_val} expected redacted={should_redact} under !show_erased"
        );
        let rev_os = list_os["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["operation_id"] == "op:06-refused-rev-only")
            .unwrap();
        assert_eq!(
            rev_os["redacted_by_policy"], should_redact,
            "open_state {open_key}={open_val} expected rev-only redacted={should_redact}"
        );
        // Also verify classify_receipt_row directly (used by data_plane_integrity).
        {
            let conn_ro = r_q.session.connection().unwrap();
            let mut cache = std::collections::HashMap::new();
            let permitted_cls = Reader::classify_receipt_row(
                &conn_ro,
                "",
                "op:01-many-ok",
                Policy::default(),
                std::time::Instant::now() + std::time::Duration::from_secs(5),
                &mut cache,
            )
            .unwrap();
            assert_eq!(
                permitted_cls, !should_redact,
                "classify_receipt_row for {open_key}={open_val}"
            );
            let mut cache_se = std::collections::HashMap::new();
            let permitted_se = Reader::classify_receipt_row(
                &conn_ro,
                "",
                "op:01-many-ok",
                Policy { show_erased: true, ..Policy::default() },
                std::time::Instant::now() + std::time::Duration::from_secs(5),
                &mut cache_se,
            )
            .unwrap();
            assert!(
                permitted_se,
                "classify_receipt_row with show_erased=true must permit {open_key}={open_val}"
            );
        }
        {
            let conn = rusqlite::Connection::open(&d01_path).unwrap();
            conn.execute("DELETE FROM _fathomdb_open_state WHERE key=?1", [open_key]).unwrap();
        }
    }
    r_q.session.close().unwrap();

    // Remove the raw-SQL-mutated test erasure row before re-attaching a fresh Session.
    {
        let conn = rusqlite::Connection::open(&d01_path).unwrap();
        conn.execute("DELETE FROM _fathomdb_erasure_requests", []).unwrap();
    }

    // Verify show_erased=true permits actuation_receipts while _fathomdb_physical_erasure is active.
    let mut r_se2 = Reader::new(
        Session::attach(&d01_path, Policy { show_erased: true, ..Policy::default() }).unwrap(),
    );
    {
        let conn = rusqlite::Connection::open(&d01_path).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES ('_fathomdb_physical_erasure', '{\"phase\":\"executing\"}')",
            [],
        )
        .unwrap();
    }
    let list_se = dispatch(&mut r_se2, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
    let rec_se = list_se["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation_id"] == "op:01-many-ok")
        .unwrap();
    assert_eq!(
        rec_se["redacted_by_policy"], false,
        "show_erased=true must permit receipts during active _fathomdb_physical_erasure"
    );
    {
        let conn = rusqlite::Connection::open(&d01_path).unwrap();
        conn.execute("DELETE FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'", [])
            .unwrap();
    }

    // IS-50 hardening: whitespace-padded "[ ]" on erased tombstones must fail closed, and
    // non-canonical pending_projection_write_cursors ("+1", "01", "0") must fail closed.
    {
        let conn = rusqlite::Connection::open(&d01_path).unwrap();
        let valid_cursor: i64 = conn
            .query_row("SELECT write_cursor FROM canonical_nodes LIMIT 1", [], |r| r.get(0))
            .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(\
                scope,operation_id,schema_version,request_sha256,operations_count,outcome,\
                refused_operation_index,refused_field_path,reason_codes_json,affected_revision_ids_json,\
                resulting_write_boundary,resulting_dependency_generation,\
                pending_projection_write_cursors_json,closure_operation_ids_json,projection_generation_id\
             ) VALUES ('','op:07-erased-ws',1,NULL,NULL,'erased',NULL,NULL,'[ ]','[]',NULL,NULL,'[]','[]',NULL)",
            [],
        )
        .unwrap();
        for (op_id, cur_str) in [
            ("op:08-plus-cursor", format!("[ \"+{valid_cursor}\" ]")),
            ("op:09-leading-zero", format!("[\"0{valid_cursor}\"]")),
            ("op:10-zero-cursor", "[\"0\"]".to_string()),
        ] {
            conn.execute(
                "INSERT INTO _fathomdb_actuation_receipts(\
                    scope,operation_id,schema_version,request_sha256,operations_count,outcome,\
                    refused_operation_index,refused_field_path,reason_codes_json,affected_revision_ids_json,\
                    resulting_write_boundary,resulting_dependency_generation,\
                    pending_projection_write_cursors_json,closure_operation_ids_json,projection_generation_id\
                 ) VALUES ('',?1,1,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',1,'committed',NULL,NULL,'[]','[]',1,1,?2,'[]','pg-1')",
                rusqlite::params![op_id, cur_str],
            )
            .unwrap();
        }
    }
    let list_strict =
        dispatch(&mut r_se2, json!({"op": "actuation_receipts", "limit": 50})).unwrap();
    let items_strict = list_strict["items"].as_array().unwrap();
    assert!(
        items_strict.iter().all(|r| r["operation_id"] != "op:07-erased-ws"),
        "whitespace-padded '[ ]' erased tombstone must be withheld even with show_erased=true"
    );
    for op_id in ["op:08-plus-cursor", "op:09-leading-zero", "op:10-zero-cursor"] {
        let row = items_strict
            .iter()
            .find(|r| r["operation_id"] == op_id)
            .unwrap_or_else(|| panic!("missing {op_id}"));
        assert_eq!(
            row["redacted_by_policy"], true,
            "non-canonical pending cursor in {op_id} must fail closed"
        );
    }
    {
        let conn_ro = r_se2.session.connection().unwrap();
        let mut cache = std::collections::HashMap::new();
        for op_id in
            ["op:07-erased-ws", "op:08-plus-cursor", "op:09-leading-zero", "op:10-zero-cursor"]
        {
            assert!(
                !Reader::classify_receipt_row(
                    &conn_ro,
                    "",
                    op_id,
                    Policy { show_erased: true, ..Policy::default() },
                    std::time::Instant::now() + std::time::Duration::from_secs(5),
                    &mut cache,
                )
                .unwrap(),
                "classify_receipt_row must reject {op_id}"
            );
        }
    }
    r_se2.session.close().unwrap();
}

#[test]
fn is20_04_associations_and_investigate_paginate_over_210_derived_children_and_validate_guards() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::retrieval_lifecycle_0840(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    let parent_h = find_node_handle(&mut reader, "doc:fanout-parent");

    // 1. associations pagination across all 215 derived chunks with derived_limit = 80.
    let mut assoc_seen = Vec::new();
    let mut derived_after: Option<String> = None;
    let mut pages = 0usize;
    loop {
        pages += 1;
        assert!(pages <= 10, "associations pagination did not terminate");
        let mut req = json!({
            "op": "associations",
            "handle": parent_h,
            "derived_limit": 80,
        });
        if let Some(ref after) = derived_after {
            req["derived_after"] = json!(after);
        }
        let resp = dispatch(&mut reader, req).expect("associations page");
        let links = resp["links"].as_array().unwrap();
        if derived_after.is_some() {
            // Subsequent pages skip recorded_source/attributes/property_values/projections.
            assert_eq!(links.len(), 1);
            assert_eq!(links[0]["kind"], "recorded_derived");
            assert_eq!(resp["attributes"], json!([]));
            assert_eq!(resp["property_values"], json!([]));
            assert_eq!(resp["projections"], json!([]));
        }
        let derived_link =
            links.iter().find(|l| l["kind"] == "recorded_derived").expect("recorded_derived link");
        for target in derived_link["targets"].as_array().unwrap() {
            assoc_seen.push(target["revision_id"].as_str().unwrap().to_string());
        }
        match derived_link["continuation"].as_str() {
            Some(next) => derived_after = Some(next.to_string()),
            None => {
                assert_eq!(derived_link["truncated"], false);
                break;
            }
        }
    }
    assert_eq!(pages, 3, "215 children at derived_limit=80 must span 3 pages (80+80+55)");
    assert_eq!(assoc_seen.len(), 215);
    assert_eq!(assoc_seen.iter().collect::<BTreeSet<_>>().len(), 215, "zero duplicates");

    // associations invalid cursor/limit guards.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "associations", "handle": parent_h, "derived_limit": 0})
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "associations", "handle": parent_h, "derived_limit": 201})
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "associations", "handle": parent_h, "derived_after": ""})
        )
        .unwrap_err(),
        "invalid_range"
    );
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "associations", "handle": parent_h, "derived_after": "bad\0cursor"})
        )
        .unwrap_err(),
        "invalid_range"
    );

    // 2. investigate section="recorded_derived" pagination across all 215 children.
    let mut inv_derived = Vec::new();
    let mut cursor: Option<String> = None;
    let mut inv_pages = 0usize;
    loop {
        inv_pages += 1;
        assert!(inv_pages <= 5, "investigate recorded_derived did not terminate");
        let mut req = json!({
            "op": "investigate",
            "handle": parent_h,
            "section": "recorded_derived",
        });
        if let Some(ref c) = cursor {
            req["derived_after"] = json!(c);
        }
        let resp = dispatch(&mut reader, req).expect("investigate recorded_derived page");
        assert_eq!(resp["revisions"], json!([]));
        for link in resp["links"].as_array().unwrap() {
            assert_eq!(link["kind"], "recorded_derived");
            inv_derived.push(link["target"]["revision_id"].as_str().unwrap().to_string());
        }
        match resp["scope"]["derived_continuation"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => {
                assert_eq!(resp["status"], "complete");
                break;
            }
        }
    }
    assert_eq!(inv_pages, 2, "215 children at 200/page must span 2 pages (200+15)");
    assert_eq!(inv_derived.len(), 215);
    assert_eq!(inv_derived.iter().collect::<BTreeSet<_>>().len(), 215);

    // 3. investigate section="registered_dependency_to_dependents" pagination across all 215 dependents.
    let mut inv_deps = Vec::new();
    let mut dep_cursor: Option<String> = None;
    let mut dep_pages = 0usize;
    loop {
        dep_pages += 1;
        assert!(dep_pages <= 5, "investigate dependents did not terminate");
        let mut req = json!({
            "op": "investigate",
            "handle": parent_h,
            "section": "registered_dependency_to_dependents",
        });
        if let Some(ref c) = dep_cursor {
            req["dependents_after"] = json!(c);
        }
        let resp = dispatch(&mut reader, req).expect("investigate dependents page");
        assert_eq!(resp["revisions"], json!([]));
        for link in resp["links"].as_array().unwrap() {
            assert_eq!(link["kind"], "registered_dependency_to_dependents");
            inv_deps.push(link["target"]["revision_id"].as_str().unwrap().to_string());
        }
        match resp["scope"]["dependents_continuation"].as_str() {
            Some(next) => dep_cursor = Some(next.to_string()),
            None => {
                assert_eq!(resp["status"], "complete");
                break;
            }
        }
    }
    assert_eq!(dep_pages, 2);
    assert_eq!(inv_deps.len(), 215);
    assert_eq!(inv_deps.iter().collect::<BTreeSet<_>>().len(), 215);

    // 4. Nit #2: reject unknown section & mismatched cursor args with invalid_range.
    for bad_req in [
        json!({"op": "investigate", "handle": parent_h, "section": "unknown_section"}),
        json!({"op": "investigate", "handle": parent_h, "derived_after": "rev:fanout-chunk-000"}),
        json!({"op": "investigate", "handle": parent_h, "section": "all", "derived_after": "rev:fanout-chunk-000"}),
        json!({"op": "investigate", "handle": parent_h, "section": "registered_dependency_to_dependents", "derived_after": "rev:fanout-chunk-000"}),
        json!({"op": "investigate", "handle": parent_h, "dependents_after": "rev:fanout-chunk-000"}),
        json!({"op": "investigate", "handle": parent_h, "section": "recorded_derived", "dependents_after": "rev:fanout-chunk-000"}),
        json!({"op": "investigate", "handle": parent_h, "section": "recorded_derived", "derived_after": "bad\0id"}),
    ] {
        assert_eq!(
            dispatch(&mut reader, bad_req).unwrap_err(),
            "invalid_range",
            "mismatched/unknown investigate args must fail with invalid_range"
        );
    }
    reader.session.close().unwrap();

    // 5. Nit #2: oversized >65536 B artifact_revision_id fails closed with continuation: None in BOTH associations & investigate.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let huge_rev = "z".repeat(70_000);
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, source_id, logical_id, state, row_kind, scope) \
             VALUES (999999, 'memo', 'huge rev row', 'fixture:is20:fanout', 'chunk:huge', 'active', 'document', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_artifact_revisions(schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness, scope) \
             VALUES (1, ?1, 'node', 999999, 'derived_semantic', 'complete', '')",
            [&huge_rev],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_source_links(schema_version, artifact_revision_id, source_id, source_version_id, source_revision_id, locator_kind, hash_algorithm, hash_digest, scope) \
             VALUES (1, ?1, 'fixture:is20:fanout', 'ver:fanout-parent-v1', 'rev:fanout-parent-r1', 'whole_body', 'sha256', '0000000000000000000000000000000000000000000000000000000000000000', '')",
            [&huge_rev],
        )
        .unwrap();
    }
    let mut r_huge = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let huge_parent_h = find_node_handle(&mut r_huge, "doc:fanout-parent");

    // In associations: starting right after rev:fanout-chunk-214 encounters the >65536 B row -> continuation: None + truncated: true!
    let assoc_huge = dispatch(
        &mut r_huge,
        json!({
            "op": "associations",
            "handle": huge_parent_h,
            "derived_after": "rev:fanout-chunk-214",
            "derived_limit": 50,
        }),
    )
    .expect("associations encounters oversized revision");
    let dl = &assoc_huge["links"][0];
    assert_eq!(dl["truncated"], true);
    assert_eq!(dl["continuation"], Value::Null);
    assert_eq!(dl["continuation_reason"], "oversized_artifact_revision_id");

    // In investigate: starting right after rev:fanout-chunk-214 encounters the >65536 B row -> derived_continuation: None + explicit reason!
    let inv_huge = dispatch(
        &mut r_huge,
        json!({
            "op": "investigate",
            "handle": huge_parent_h,
            "section": "recorded_derived",
            "derived_after": "rev:fanout-chunk-214",
        }),
    )
    .expect("investigate encounters oversized revision");
    assert_eq!(inv_huge["status"], "partial");
    assert_eq!(inv_huge["scope"]["derived_continuation"], Value::Null);
    assert_eq!(inv_huge["scope"]["reason"], "oversized_artifact_revision_id");

    r_huge.session.close().unwrap();
}
