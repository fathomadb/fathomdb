mod common;

use std::sync::Arc;

use common::{node, structured_config, Fixture, Harness};
use fathomdb_sdk::{Engine, OpenOptions};
use serde_json::json;

#[tokio::test]
async fn ce_controls_are_explicitly_refused_by_real_handler_before_search() {
    let fixture = Fixture::new();
    let engine = Arc::new(Engine::open(fixture.path("ce.sqlite"), OpenOptions::default()).unwrap());
    engine.write(&[node("ce", "doc", "cemcpneedle")]).unwrap();
    let harness = Harness::start(structured_config()).await;
    harness.adapter.register_engine("a", Arc::clone(&engine)).unwrap();
    let before = engine.counters().queries;
    for options in [
        json!({"ce_observations": true}),
        json!({"ce_windows": {"max_windows": 2, "max_total_pairs": 40}}),
    ] {
        let mut args = json!({"store": "a", "query": "cemcpneedle"});
        args.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
        let error = harness.err("search", args).await;
        assert_eq!(error["code"], "bad_argument");
        assert!(error["message"].as_str().unwrap().contains("SDK"));
        assert_eq!(engine.counters().queries, before);
    }
    let result = harness
        .ok(
            "search",
            json!({"store": "a", "query": "cemcpneedle", "mode": "text", "ce_observations": false}),
        )
        .await;
    assert_eq!(result["results"].as_array().unwrap().len(), 1);
    harness.shutdown().await;
    engine.close().unwrap();
}
