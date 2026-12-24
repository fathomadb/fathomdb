mod common;

use common::{node, Fixture, Harness};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn s90_unsupported_fields_are_absent_and_disclosed() {
    let fixture = Fixture::new();
    fixture.store("a.sqlite", vec![node("n", "note", "river crossing")]);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite"}}, "default_store": "a"
    })))
    .await;
    let orient = harness.ok("orient", json!({})).await;
    assert_eq!(
        orient["state"]["status"], "available",
        "live EP-01 state must be present: {orient}"
    );
    assert_eq!(orient["not_in_this_release"], json!(["verdict"]));
    assert_eq!(orient["kinds"]["status"], "available");
    assert_eq!(orient["kinds"]["exact"], true);
    assert_eq!(orient["kinds"]["time_capped"], false);
    assert_eq!(
        orient["kinds"]["items"],
        json!([{"kind": "note", "name_complete": true, "count": 1, "exact": true}])
    );
    assert_eq!(orient["counts"]["status"], "available");
    assert_eq!(orient["counts"]["exact"], true);
    assert_eq!(orient["counts"]["nodes"], 1);
    assert_eq!(orient["counts"]["edges"], 0);
    assert_eq!(orient["counts"]["nodes_exact"], true);
    assert_eq!(orient["counts"]["edges_exact"], true);
    assert_eq!(orient["counts"]["operational_state_exact"], true);
    assert_eq!(orient["counts"]["operational_mutations_exact"], true);
    let search = harness.ok("search", json!({"query": "river"})).await;
    assert_eq!(search["state"]["status"], "available");
    assert!(search.get("verdict").is_none(), "unavailable-only verdict must be absent");
    // Slice 40: MCP search & expand MUST still reject property_predicates as unknown_argument.
    let search_err = harness
        .err(
            "search",
            json!({
                "query": "river",
                "property_predicates": [{"key": "tag", "op": "in", "values": ["a"]}]
            }),
        )
        .await;
    assert_eq!(search_err["class"], "invalid_request");
    assert_eq!(search_err["code"], "unknown_argument");
    let expand_err = harness
        .err(
            "expand",
            json!({
                "refs": ["l:n"],
                "property_predicates": [{"key": "tag", "op": "in", "values": ["a"]}]
            }),
        )
        .await;
    assert_eq!(expand_err["class"], "invalid_request");
    assert_eq!(expand_err["code"], "unknown_argument");
    for (tool, args) in [("fetch", json!({"refs": ["l:n"]})), ("expand", json!({"refs": ["l:n"]}))]
    {
        assert_eq!(harness.ok(tool, args).await["state"]["status"], "available", "{tool}");
    }
    // Unrecorded feedback (telemetry disabled) has no engine read so state is absent.
    let fb =
        harness.ok("feedback", json!({"response_id": search["response_id"], "used": []})).await;
    assert!(fb.get("state").is_none(), "not_recorded feedback has no live engine snapshot");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s40_orient_reports_partial_status_when_kinds_exceed_200_and_isolates_scopes() {
    let fixture = Fixture::new();
    let mut nodes = Vec::with_capacity(205);
    for i in 0..205 {
        nodes.push(node(&format!("n{i:04}"), &format!("kind_{i:04}"), "body"));
    }
    fixture.store("many.sqlite", nodes);
    // Also seed a scoped store with two tenants and assert orient under tenant_a never leaks tenant_b.
    fixture.scoped_store("scoped.sqlite", "tenant_a", vec![node("a1", "alpha_kind", "alpha body")]);
    fixture.scoped_store(
        "scoped.sqlite",
        "tenant_b",
        vec![node("b1", "secret_beta_kind", "beta body")],
    );
    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "many": {"path": "many.sqlite"},
            "scoped": {"path": "scoped.sqlite", "scope": "tenant_a"}
        },
        "default_store": "many"
    })))
    .await;
    let orient = harness.ok("orient", json!({})).await;
    assert_eq!(orient["kinds"]["status"], "partial");
    assert_eq!(orient["kinds"]["exact"], false);
    assert_eq!(orient["kinds"]["items"].as_array().unwrap().len(), 200);
    assert_eq!(orient["counts"]["status"], "available");
    assert_eq!(orient["counts"]["exact"], true);
    assert_eq!(orient["counts"]["nodes"], 205);

    let scoped_orient = harness.ok("orient", json!({"store": "scoped"})).await;
    assert_eq!(scoped_orient["kinds"]["status"], "available");
    assert_eq!(scoped_orient["kinds"]["exact"], true);
    let scoped_items = scoped_orient["kinds"]["items"].as_array().unwrap();
    assert_eq!(scoped_items.len(), 1);
    assert_eq!(scoped_items[0]["kind"], "alpha_kind");
    assert!(!scoped_orient.to_string().contains("secret_beta_kind"));
    assert_eq!(scoped_orient["counts"]["nodes"], 1);
    harness.shutdown().await;
}
