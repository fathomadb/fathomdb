use crate::{
    failure::Failure,
    fixtures,
    policy::Policy,
    server::Server,
    session::Session,
    storage::{lexical, Reader},
    worker::{dispatch, dispatch_result},
};
use fathomdb_engine::{
    ArtifactRevisionId, CanonicalHash, EmbedderChoice, Engine, EngineError, InitialState,
    PreparedWrite, PropertyMap, PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1, SourceId,
    SourceLocator, SourceRevisionId, SourceVersionId, WriteProvenanceV1,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;

fn find_node_handle(reader: &mut Reader, logical_id: &str, scope: Option<&str>) -> String {
    let mut filter = json!({"identity": logical_id});
    if let Some(s) = scope {
        filter["scope"] = json!(s);
    }
    let page = dispatch(
        reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": filter}),
    )
    .expect("page seed node");
    page["items"]
        .as_array()
        .expect("page items")
        .iter()
        .find(|item| {
            item["logical_id"] == logical_id && (scope.is_none() || item["scope"] == scope.unwrap())
        })
        .expect("matching seed node")
        .get("handle")
        .and_then(Value::as_str)
        .expect("seed handle")
        .to_string()
}

fn is_opaque_graph_cursor(cursor: &str) -> bool {
    cursor.len() == 33
        && cursor.starts_with('g')
        && cursor[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn graph_serving_paginates_opaque_handles_without_fdbgc1_leak_and_validates_f3_predicates() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    fixtures::add_parity_0839(&path);
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let root = find_node_handle(&mut reader, "parity-root", Some(""));

    // 1. Multi-page pagination with result_limit: 2 across 6 neighbors -> 3 pages, zero duplicates.
    let mut collected = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    loop {
        pages += 1;
        assert!(pages <= 5, "pagination loop did not terminate");
        let mut req = json!({
            "op": "graph_serving",
            "handle": root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 2,
        });
        if let Some(c) = &cursor {
            req["cursor"] = json!(c);
        }
        let resp = dispatch(&mut reader, req).expect("graph_serving page");
        let serialized = resp.to_string();
        assert!(
            !serialized.contains("fdbgc1."),
            "graph_serving response must never expose raw fdbgc1. tokens: {serialized}"
        );
        assert_eq!(resp["status"], "complete");
        assert_eq!(resp["request"]["result_limit"], 2);
        assert_eq!(resp["request"]["edge_predicates"], json!([]));
        assert_eq!(resp["request"]["target_predicates"], json!([]));
        assert_eq!(resp["request"]["cursor"], json!(cursor));

        for item in resp["items"].as_array().unwrap() {
            let id = item["target"]["logical_id"].as_str().unwrap().to_string();
            collected.push(id);
        }

        let qc = &resp["query_context"];
        if pages < 3 {
            assert_eq!(qc["complete"], false);
            assert_eq!(qc["truncation_reason"], "result_limit");
            let next = qc["next_cursor"].as_str().expect("next_cursor on truncated page");
            assert!(
                is_opaque_graph_cursor(next),
                "next_cursor must be opaque g<32-hex>, got {next}"
            );
            cursor = Some(next.to_string());
        } else {
            assert_eq!(qc["complete"], true);
            assert_eq!(qc["truncation_reason"], Value::Null);
            assert_eq!(qc["next_cursor"], Value::Null);
            break;
        }
    }
    assert_eq!(pages, 3);
    assert_eq!(collected.len(), 6, "all 6 targets must be returned without misses or duplicates");
    let unique: BTreeSet<_> = collected.iter().cloned().collect();
    assert_eq!(
        unique,
        BTreeSet::from([
            "parity-target-1".to_string(),
            "parity-target-2".to_string(),
            "parity-target-3".to_string(),
            "parity-target-4".to_string(),
            "parity-target-5".to_string(),
            "parity-target-6".to_string(),
        ])
    );

    // 2. Reject raw fdbgc1. token and malformed cursor immediately.
    for bad_cursor in
        ["fdbgc1.aa.bb.cc", "not-a-cursor", "g1234", "gZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ"]
    {
        assert_eq!(
            dispatch(
                &mut reader,
                json!({
                    "op": "graph_serving",
                    "handle": root,
                    "direction": "outgoing",
                    "kind": "links",
                    "depth": 1,
                    "cursor": bad_cursor,
                }),
            )
            .unwrap_err(),
            "reference_expired",
            "cursor {bad_cursor} must fail with reference_expired"
        );
    }

    // 3. F3 edge_predicates and target_predicates (Compare, In, And, Or).
    let filtered = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "edge_predicates": [
                {"key": "priority", "op": "gte", "value": 4},
                {"key": "tag", "op": "in", "values": ["alpha", "gamma"]}
            ],
            "target_predicates": [
                {
                    "op": "or",
                    "predicates": [
                        {"key": "tier", "op": "eq", "value": "gold"},
                        {"key": "score", "op": "lt", "value": 0.6}
                    ]
                }
            ]
        }),
    )
    .expect("F3 filtered graph_serving");
    let ids: BTreeSet<String> = filtered["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["target"]["logical_id"].as_str().unwrap().to_string())
        .collect();
    // Target 1: priority 10, tag alpha, tier gold -> match
    // Target 3: priority 6, tag alpha, tier silver, score 0.70 -> excluded by target_predicates
    // Target 4: priority 4, tag gamma, tier silver, score 0.55 -> match
    assert_eq!(ids, BTreeSet::from(["parity-target-1".to_string(), "parity-target-4".to_string()]));
    assert_eq!(filtered["query_context"]["complete"], true);
    assert_eq!(filtered["request"]["edge_predicates"].as_array().unwrap().len(), 2);
    assert_eq!(filtered["request"]["target_predicates"].as_array().unwrap().len(), 1);

    // 4. Bounds & invalid predicates rejected fail-closed with invalid_range.
    let invalid_cases = vec![
        // result_limit out of range
        json!({"op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,"result_limit":0}),
        json!({"op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,"result_limit":51}),
        // depth > 2 (top-level 0 -> or 1 -> and 2 -> or 3)
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"op":"or","predicates":[{"op":"and","predicates":[{"op":"or","predicates":[{"key":"priority","op":"eq","value":1}]}]}]}]
        }),
        // heterogeneous `in`
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"key":"priority","op":"in","values":[1,"two"]}]
        }),
        // ordering op on bool
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"key":"active","op":"gt","value":false}]
        }),
        // > 8 branches in `or`
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"op":"or","predicates": (0..9).map(|i| json!({"key":"priority","op":"eq","value":i})).collect::<Vec<_>>()}]
        }),
        // > 64 items in `in`
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"key":"priority","op":"in","values": (0..65).collect::<Vec<i64>>()}]
        }),
        // NUL in key
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"key":"bad\0key","op":"eq","value":1}]
        }),
        // \x1e in string value
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"key":"tag","op":"eq","value":"bad\x1eval"}]
        }),
        // u64 > i64::MAX
        json!({
            "op":"graph_serving","handle":root,"direction":"outgoing","kind":null,"depth":1,
            "edge_predicates":[{"key":"priority","op":"eq","value": u64::MAX}]
        }),
    ];
    for (idx, bad_req) in invalid_cases.into_iter().enumerate() {
        assert_eq!(
            dispatch(&mut reader, bad_req).unwrap_err(),
            "invalid_range",
            "invalid predicate case #{idx} must return invalid_range"
        );
    }

    reader.session.close().unwrap();
}

#[test]
fn graph_serving_cursor_rejected_after_scope_switch_and_parameter_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    fixtures::add_parity_0839(&path);
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    let alpha_root = find_node_handle(&mut reader, "parity-root", Some("alpha"));
    let beta_root = find_node_handle(&mut reader, "parity-root", Some("beta"));

    // Mint page-1 cursor in scope "alpha".
    let page1 = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": alpha_root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 2,
            "edge_predicates": [
                {"key": "priority", "op": "gte", "value": 1},
                {"key": "tag", "op": "in", "values": ["alpha", "beta"]}
            ]
        }),
    )
    .expect("alpha page 1");
    let cursor = page1["query_context"]["next_cursor"].as_str().unwrap().to_string();
    assert!(is_opaque_graph_cursor(&cursor));

    // Parameter mismatches (altered depth, kind, result_limit, predicate order, cross-scope handle)
    // must all fail with indistinguishable "reference_expired".
    let mismatch_cases = vec![
        json!({"op":"graph_serving","handle":alpha_root,"direction":"outgoing","kind":"links","depth":2,"result_limit":2,"edge_predicates":[{"key":"priority","op":"gte","value":1},{"key":"tag","op":"in","values":["alpha","beta"]}],"cursor":cursor}),
        json!({"op":"graph_serving","handle":alpha_root,"direction":"outgoing","kind":null,"depth":1,"result_limit":2,"edge_predicates":[{"key":"priority","op":"gte","value":1},{"key":"tag","op":"in","values":["alpha","beta"]}],"cursor":cursor}),
        json!({"op":"graph_serving","handle":alpha_root,"direction":"outgoing","kind":"links","depth":1,"result_limit":3,"edge_predicates":[{"key":"priority","op":"gte","value":1},{"key":"tag","op":"in","values":["alpha","beta"]}],"cursor":cursor}),
        // Reordered edge_predicates must also be rejected (order-sensitive fingerprint).
        json!({"op":"graph_serving","handle":alpha_root,"direction":"outgoing","kind":"links","depth":1,"result_limit":2,"edge_predicates":[{"key":"tag","op":"in","values":["alpha","beta"]},{"key":"priority","op":"gte","value":1}],"cursor":cursor}),
        // Same logical_id ("parity-root") in foreign scope "beta".
        json!({"op":"graph_serving","handle":beta_root,"direction":"outgoing","kind":"links","depth":1,"result_limit":2,"edge_predicates":[{"key":"priority","op":"gte","value":1},{"key":"tag","op":"in","values":["alpha","beta"]}],"cursor":cursor}),
    ];
    for (idx, req) in mismatch_cases.into_iter().enumerate() {
        assert_eq!(
            dispatch(&mut reader, req).unwrap_err(),
            "reference_expired",
            "mismatch case #{idx} must return reference_expired"
        );
    }

    // Invalid scope ("*") must fail with invalid_range WITHOUT wiping active cursors.
    assert_eq!(
        dispatch(&mut reader, json!({"op": "metrics", "scope": "*"})).unwrap_err(),
        "invalid_range"
    );
    assert!(
        reader.graph_cursors.contains_key(&cursor),
        "invalid scope typo must not evict valid active graph cursors"
    );

    // Switching scope via `metrics` to "beta" clears cursor cache.
    let _ = dispatch(&mut reader, json!({"op": "metrics", "scope": "beta"})).expect("beta metrics");
    // Even after switching back to "alpha", old cursor remains rejected.
    let _ =
        dispatch(&mut reader, json!({"op": "metrics", "scope": "alpha"})).expect("alpha metrics");
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "graph_serving",
                "handle": alpha_root,
                "direction": "outgoing",
                "kind": "links",
                "depth": 1,
                "result_limit": 2,
                "edge_predicates": [
                    {"key": "priority", "op": "gte", "value": 1},
                    {"key": "tag", "op": "in", "values": ["alpha", "beta"]}
                ],
                "cursor": cursor,
            }),
        )
        .unwrap_err(),
        "reference_expired"
    );

    // Mint a fresh cursor in "alpha" and switch via `lexical` to "" -> cleared too.
    let page1b = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": alpha_root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 2,
        }),
    )
    .expect("alpha fresh page 1");
    let cursor_b = page1b["query_context"]["next_cursor"].as_str().unwrap().to_string();
    let _ = dispatch(
        &mut reader,
        json!({"op": "lexical", "route": "body", "query": "orchid", "limit": 5}),
    )
    .expect("default scope lexical");
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "graph_serving",
                "handle": alpha_root,
                "direction": "outgoing",
                "kind": "links",
                "depth": 1,
                "result_limit": 2,
                "cursor": cursor_b,
            }),
        )
        .unwrap_err(),
        "reference_expired"
    );

    reader.session.close().unwrap();
}

#[test]
fn graph_serving_policy_withheld_row_does_not_stall_pagination_and_byte_cap_suppresses_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy-and-cap.sqlite");
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics).unwrap();

    let src_body = "policy and cap canonical source";
    let digest: String =
        Sha256::digest(src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("pc-v1").unwrap(),
            SourceRevisionId::new("pc-src-r1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest.clone()).unwrap(),
        )
    };

    // Part A: policy-withheld row on page 1 must NOT suppress next_cursor.
    let as_of_cursor: u64 = {
        let opened = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();
        let mut writes = vec![
            fixtures::provenanced_node(
                Some("pc-src"),
                src_body,
                "fixture:pc",
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("pc-src-r1").unwrap(),
                    SourceVersionId::new("pc-v1").unwrap(),
                ),
            ),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "policy hub root".into(),
                source_id: SourceId::new("fixture:pc").unwrap(),
                logical_id: Some("pc-root".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived("pc-root-r1"),
            }),
        ];
        for i in 1..=4 {
            writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!("target {i}"),
                source_id: SourceId::new("fixture:pc").unwrap(),
                logical_id: Some(format!("pc-t{i}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived(&format!("pc-t{i}-r1")),
            }));
            writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "pc-root".into(),
                to: format!("pc-t{i}"),
                source_id: SourceId::new("fixture:pc").unwrap(),
                logical_id: Some(format!("pc-e{i}")),
                body: Some(format!("edge {i}")),
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.9),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: derived(&format!("pc-e{i}-r1")),
            }));
        }
        let receipt = opened.engine.write(&writes).unwrap();
        // Supersede pc-t1 so at `receipt.write_cursor`, pc-t1's historical revision is inactive.
        opened
            .engine
            .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "target 1 updated".into(),
                source_id: SourceId::new("fixture:pc").unwrap(),
                logical_id: Some("pc-t1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived("pc-t1-r2"),
            })])
            .unwrap();
        opened.engine.close().unwrap();
        receipt.cursor
    };

    let policy = Policy { no_show_inactive: true, show_erased: false, show_payloads: false };
    let mut reader = Reader::new(Session::attach(&path, policy).unwrap());
    let root = find_node_handle(&mut reader, "pc-root", Some(""));
    let p1 = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 2,
            "as_of_write_cursor": as_of_cursor.to_string(),
        }),
    )
    .expect("policy page 1");
    assert_eq!(p1["status"], "partial", "withheld row keeps status == partial");
    assert_eq!(p1["scope"]["withheld"], 1);
    assert_eq!(p1["items"].as_array().unwrap().len(), 1);
    assert_eq!(p1["query_context"]["complete"], false);
    assert_eq!(p1["query_context"]["truncation_reason"], "result_limit");
    let next = p1["query_context"]["next_cursor"]
        .as_str()
        .expect("policy withholding must NOT stall pagination / suppress next_cursor")
        .to_string();
    assert!(is_opaque_graph_cursor(&next));

    let p2 = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 2,
            "as_of_write_cursor": as_of_cursor.to_string(),
            "cursor": next,
        }),
    )
    .expect("policy page 2");
    assert_eq!(p2["items"].as_array().unwrap().len(), 2);
    assert_eq!(p2["query_context"]["complete"], true);
    assert_eq!(p2["query_context"]["next_cursor"], Value::Null);
    reader.session.close().unwrap();

    // Part B: response byte cap (`budget.include` false) sets `page_truncated = true`,
    // forcing `complete == false` and suppressing `next_cursor` so dropped targets are never skipped.
    let cap_path = dir.path().join("byte-cap.sqlite");
    {
        let opened = Engine::open_with_choice(&cap_path, EmbedderChoice::None).unwrap();
        let mut big_props = PropertyMap::new();
        for k in 0..32 {
            big_props.insert(format!("blob_{k:02}"), PropertyValue::String("X".repeat(3800)));
        }
        let mut writes = vec![
            fixtures::provenanced_node(
                Some("pc-src"),
                src_body,
                "fixture:cap",
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("pc-src-r1").unwrap(),
                    SourceVersionId::new("pc-v1").unwrap(),
                ),
            ),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "cap hub root".into(),
                source_id: SourceId::new("fixture:cap").unwrap(),
                logical_id: Some("cap-root".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived("cap-root-r1"),
            }),
        ];
        // 30 targets each carrying ~120 KiB of properties -> 25-item page exceeds 2 MiB budget.
        for i in 1..=30 {
            writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!("cap target {i}"),
                source_id: SourceId::new("fixture:cap").unwrap(),
                logical_id: Some(format!("cap-t{i:02}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(big_props.clone()),
                provenance: derived(&format!("cap-t{i:02}-r1")),
            }));
            writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "cap-root".into(),
                to: format!("cap-t{i:02}"),
                source_id: SourceId::new("fixture:cap").unwrap(),
                logical_id: Some(format!("cap-e{i:02}")),
                body: Some(format!("cap edge {i}")),
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.9),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: derived(&format!("cap-e{i:02}-r1")),
            }));
        }
        opened.engine.write(&writes).unwrap();
        opened.engine.close().unwrap();
    }
    let mut cap_reader = Reader::new(Session::attach(&cap_path, Policy::default()).unwrap());
    let cap_root = find_node_handle(&mut cap_reader, "cap-root", Some(""));
    let capped = dispatch(
        &mut cap_reader,
        json!({
            "op": "graph_serving",
            "handle": cap_root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 25,
        }),
    )
    .expect("byte-capped graph_serving");
    assert_eq!(capped["status"], "partial");
    assert!(capped["items"].as_array().unwrap().len() < 25, "byte cap must truncate page");
    assert_eq!(capped["query_context"]["complete"], false);
    assert_eq!(
        capped["query_context"]["next_cursor"],
        Value::Null,
        "byte-capped page must suppress next_cursor so dropped targets are not skipped"
    );
    cap_reader.session.close().unwrap();
}

#[test]
fn graph_serving_work_limit_and_mid_pagination_drift_return_no_cursor_or_expired() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    fixtures::add_parity_0839(&path);
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let root = find_node_handle(&mut reader, "parity-root", Some(""));

    // Part A: mid-pagination drift on coexisting writer commit -> reference_expired.
    let p1 = dispatch(
        &mut reader,
        json!({
            "op": "graph_serving",
            "handle": root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 1,
            "result_limit": 2,
        }),
    )
    .expect("page 1 before drift");
    let cursor = p1["query_context"]["next_cursor"].as_str().unwrap().to_string();

    {
        let writer = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();
        writer.engine.write(&[fixtures::node("drift-node", "causes snapshot drift")]).unwrap();
        writer.engine.close().unwrap();
    }

    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "graph_serving",
                "handle": root,
                "direction": "outgoing",
                "kind": "links",
                "depth": 1,
                "result_limit": 2,
                "cursor": cursor,
            }),
        )
        .unwrap_err(),
        "reference_expired",
        "mid-pagination writer commit must expire cursor cleanly"
    );
    reader.session.close().unwrap();

    // Part B: exceeding `max_work_units` triggers Engine `GraphExpansionBoundExceeded` ->
    // `native_query_refused`, refusing cleanly without minting any worker cursor.
    let wl_path = dir.path().join("work-limit.sqlite");
    let src_body = "work limit canonical source";
    let digest: String =
        Sha256::digest(src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("wl-v1").unwrap(),
            SourceRevisionId::new("wl-src-r1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest.clone()).unwrap(),
        )
    };
    {
        let opened = Engine::open_with_choice(&wl_path, EmbedderChoice::None).unwrap();
        let mut writes = vec![
            fixtures::provenanced_node(
                Some("wl-src"),
                src_body,
                "fixture:wl",
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("wl-src-r1").unwrap(),
                    SourceVersionId::new("wl-v1").unwrap(),
                ),
            ),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "wl hub".into(),
                source_id: SourceId::new("fixture:wl").unwrap(),
                logical_id: Some("wl-root".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived("wl-root-r1"),
            }),
        ];
        // Dense 2-hop graph: 40 hop-1 nodes x 35 hop-2 edges (> 1000 work units) with
        // edge_predicates filtering out hop-2 edges so result_limit is NOT hit before work_limit.
        for i in 0..40 {
            writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!("h1-{i}"),
                source_id: SourceId::new("fixture:wl").unwrap(),
                logical_id: Some(format!("h1-{i:02}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived(&format!("h1-{i:02}-r1")),
            }));
            writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "wl-root".into(),
                to: format!("h1-{i:02}"),
                source_id: SourceId::new("fixture:wl").unwrap(),
                logical_id: Some(format!("e1-{i:02}")),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: derived(&format!("e1-{i:02}-r1")),
            }));
        }
        for j in 0..35 {
            writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!("h2-{j}"),
                source_id: SourceId::new("fixture:wl").unwrap(),
                logical_id: Some(format!("h2-{j:02}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: derived(&format!("h2-{j:02}-r1")),
            }));
        }
        for i in 0..40 {
            for j in 0..35 {
                writes.push(PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                    kind: "links".into(),
                    from: format!("h1-{i:02}"),
                    to: format!("h2-{j:02}"),
                    source_id: SourceId::new("fixture:wl").unwrap(),
                    logical_id: Some(format!("e2-{i:02}-{j:02}")),
                    body: None,
                    t_valid: None,
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: derived(&format!("e2-{i:02}-{j:02}-r1")),
                }));
            }
        }
        opened.engine.write(&writes).unwrap();
        opened.engine.close().unwrap();
    }
    let mut wl_reader = Reader::new(Session::attach(&wl_path, Policy::default()).unwrap());
    let wl_root = find_node_handle(&mut wl_reader, "wl-root", Some(""));
    let wl_err = dispatch(
        &mut wl_reader,
        json!({
            "op": "graph_serving",
            "handle": wl_root,
            "direction": "outgoing",
            "kind": "links",
            "depth": 2,
            "result_limit": 50,
            "target_predicates": [{"key": "nonexistent_prop", "op": "eq", "value": "never"}]
        }),
    )
    .expect_err("exceeding max_work_units must refuse cleanly without minting a cursor");
    assert_eq!(wl_err, "native_query_refused");
    assert!(
        wl_reader.graph_cursors.is_empty(),
        "refused work-limit expansion must not mint any cursor entry"
    );
    wl_reader.session.close().unwrap();
}

#[test]
fn lexical_property_predicates_filter_and_write_validation_zero_echo_detail() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    fixtures::add_parity_0839(&path);
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());

    // 1. Body route with F3 property_predicates (`tier == "gold"` AND `rank >= 2`).
    let body_res = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "body",
            "query": "orchid",
            "filter": {
                "property_predicates": [
                    {"key": "tier", "op": "eq", "value": "gold"},
                    {"key": "rank", "op": "gte", "value": 2}
                ]
            },
            "limit": 10
        }),
    )
    .expect("lexical body with property_predicates");
    let body_ids: BTreeSet<String> = body_res["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["native_id"]["value"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(body_ids, BTreeSet::from(["parity-target-2".to_string()]));
    assert_eq!(body_res["request"]["filter"]["property_predicates"].as_array().unwrap().len(), 2);

    // 2. Property route with `in` + `or` property_predicates.
    let prop_res = dispatch(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "property",
            "property": "summary",
            "query": "orchid",
            "filter": {
                "property_predicates": [
                    {
                        "op": "or",
                        "predicates": [
                            {"key": "tier", "op": "in", "values": ["bronze"]},
                            {"key": "rank", "op": "eq", "value": 1}
                        ]
                    }
                ]
            },
            "limit": 10
        }),
    )
    .expect("lexical property with property_predicates");
    let prop_ids: BTreeSet<String> = prop_res["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["native_id"]["value"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        prop_ids,
        BTreeSet::from([
            "parity-target-1".to_string(),
            "parity-target-5".to_string(),
            "parity-target-6".to_string(),
        ])
    );

    // 3. BM25F route rejects property_predicates with unsupported_constraint.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "bm25f",
                "query": "orchid",
                "filter": {
                    "property_predicates": [{"key": "tier", "op": "eq", "value": "gold"}]
                },
                "limit": 10
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );

    // 4. Unindexed/undeclared filterable key -> unsupported_constraint.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "body",
                "query": "orchid",
                "filter": {
                    "property_predicates": [{"key": "undeclared_key", "op": "eq", "value": "x"}]
                },
                "limit": 10
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );

    // 5. Over-bound predicate tree -> invalid_range.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "lexical",
                "route": "body",
                "query": "orchid",
                "filter": {
                    "property_predicates": [{"key": "tier", "op": "in", "values": []}]
                },
                "limit": 10
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );

    // 6. Static zero-echo WriteValidation detail round-trip via lexical::engine_failure + Failure::decode.
    const SENTINEL: &str = "SECRET_CALLER_SENTINEL_99182";
    let wv = EngineError::WriteValidation { field: Some("query"), reason: "empty_or_whitespace" };
    let mapped = lexical::engine_failure(wv);
    assert_eq!(mapped.error, "invalid_range");
    assert_eq!(mapped.status, "refused");
    let wire = mapped.json();
    assert!(!wire.to_string().contains(SENTINEL));
    assert_eq!(wire["validation"], json!({"field": "query", "reason": "empty_or_whitespace"}));
    let decoded =
        Failure::decode(&wire).expect("Failure::decode must accept valid static validation");
    assert_eq!(decoded.error, "invalid_range");
    assert_eq!(
        decoded.validation.as_ref().map(|v| (v.field.as_deref(), v.reason.as_str())),
        Some((Some("query"), "empty_or_whitespace"))
    );

    // Confirm dispatch_result refuses malformed predicates via parse_predicates with
    // zero-echo `invalid_range` (no caller sentinel or bad key echoed in the Failure frame).
    let err_fail = dispatch_result(
        &mut reader,
        json!({
            "op": "lexical",
            "route": "body",
            "query": format!("   {SENTINEL}   "),
            "filter": {"property_predicates": [{"key": "bad\0key", "op": "eq", "value": 1}]},
            "limit": 10
        }),
    )
    .unwrap_err();
    assert_eq!(err_fail.error, "invalid_range");
    assert_eq!(err_fail.status, "refused");
    assert!(err_fail.validation.is_none());
    let err_wire = err_fail.json().to_string();
    assert!(!err_wire.contains(SENTINEL));
    assert!(!err_wire.contains("bad\0key"));

    reader.session.close().unwrap();
}

#[cfg(feature = "cached-cpu")]
#[test]
fn serving_property_predicates_and_trace_timings_and_graph_frontier() {
    let cache_root = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .expect("XDG_CACHE_HOME or HOME must be set");
    let bge_dir = cache_root.join("fathomdb/embedders/0b2926f8a9b1");
    assert!(
        bge_dir.join("model.safetensors").is_file(),
        "pinned BGE cache prerequisite missing at {}",
        bge_dir.display()
    );

    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::parity_0839_vector(dir.path());
    let mut reader = Reader::new(Session::attach_mode(&path, Policy::default(), true).unwrap());

    // 1. Default use_graph_arm = false with F3 property_predicates (`tier == "gold"`).
    let gold_only = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "orbital telemetry calibration beacon",
            "limit": 10,
            "property_predicates": [{"key": "tier", "op": "eq", "value": "gold"}]
        }),
    )
    .expect("serving with property_predicates");
    assert_eq!(gold_only["status"], "complete");
    assert_eq!(gold_only["request"]["use_graph_arm"], false);
    assert_eq!(
        gold_only["request"]["filter"],
        json!({"property_predicates": [{"key": "tier", "op": "eq", "value": "gold"}]})
    );
    let ids: BTreeSet<String> = gold_only["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["native_id"]["value"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.contains("vec-anchor-gold"), "expected vec-anchor-gold in {ids:?}");
    assert!(!ids.contains("vec-peer-silver"), "silver node must be filtered out: {ids:?}");
    let timings = gold_only["query_context"]["timings_ms"]
        .as_object()
        .expect("timings_ms must be present on serving");
    assert!(timings.get("total_tx_ms").and_then(Value::as_f64).is_some());
    assert!(timings.get("fusion_ms").and_then(Value::as_f64).is_some());
    assert_eq!(
        gold_only["query_context"]["graph_frontier"],
        Value::Null,
        "graph_frontier must be null when use_graph_arm == false"
    );

    // 2. Opt-in use_graph_arm = true surfaces non-null graph_frontier + timings_ms.
    let with_graph = dispatch(
        &mut reader,
        json!({
            "op": "serving",
            "query": "orbital telemetry calibration beacon",
            "limit": 10,
            "use_graph_arm": true
        }),
    )
    .expect("serving with use_graph_arm: true");
    assert_eq!(with_graph["request"]["use_graph_arm"], true);
    assert!(with_graph["query_context"]["timings_ms"].is_object());
    let frontier = with_graph["query_context"]["graph_frontier"]
        .as_object()
        .expect("graph_frontier must be non-null when use_graph_arm == true");
    assert!(frontier.get("seeds_considered").and_then(Value::as_u64).unwrap_or(0) >= 1);
    assert!(frontier.get("seeds_resolved").and_then(Value::as_u64).unwrap_or(0) >= 1);
    assert_eq!(frontier.get("frontier_nonempty").and_then(Value::as_bool), Some(true));
    assert!(frontier.get("graph_candidates_emitted").and_then(Value::as_u64).is_some());
    assert!(frontier.get("bound_reached").and_then(Value::as_bool).is_some());

    // 3. Unindexed property key on serving must map InvalidFilter -> unsupported_constraint (P2-1).
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "serving",
                "query": "orbital telemetry",
                "limit": 5,
                "property_predicates": [{"key": "undeclared_prop", "op": "eq", "value": "x"}]
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );

    reader.session.close().unwrap();
}

fn http_raw(address: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut buf = String::new();
    stream.read_to_string(&mut buf).unwrap();
    buf
}

fn http_body_json(raw: &str) -> Value {
    let idx = raw.find("\r\n\r\n").expect("HTTP headers");
    serde_json::from_str(&raw[idx + 4..]).expect("JSON body")
}

#[test]
fn metrics_op_under_allowlist_d01_redaction_and_confinement() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    fixtures::add_parity_0839(&path);
    let scratch = tempfile::tempdir().unwrap();

    // 1. Verify Server closed allowlist permits "metrics" over HTTP /api and still rejects writes.
    let exe = std::env::current_exe().unwrap();
    let inspector_bin =
        exe.parent().and_then(std::path::Path::parent).unwrap().join("fathomdb-inspector");
    let server = Server::start_with_executable(
        &scratch.path().canonicalize().unwrap(),
        Some(path.to_string_lossy().into_owned()),
        Policy::default(),
        &inspector_bin,
    )
    .unwrap();
    let bootstrap_html = std::fs::read_to_string(&server.bootstrap).unwrap();
    let secret =
        bootstrap_html.split("name=\"secret\" value=\"").nth(1).unwrap().split('"').next().unwrap();
    let boot_body = format!("secret={secret}");
    let boot_resp = http_raw(
        &server.address,
        &format!(
            "POST /bootstrap HTTP/1.1\r\nHost: {}\r\nOrigin: null\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            server.address,
            boot_body.len(),
            boot_body
        ),
    );
    let cookie = boot_resp
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: ").or_else(|| l.strip_prefix("set-cookie: ")))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let hs_resp = http_raw(
        &server.address,
        &format!(
            "GET /handshake HTTP/1.1\r\nHost: {}\r\nCookie: {}\r\nConnection: close\r\n\r\n",
            server.address, cookie
        ),
    );
    let hs = http_body_json(&hs_resp);

    let call_api = |attachment: Option<&str>, req: Value| -> Value {
        let payload = json!({
            "build": hs["build"],
            "protocol": hs["protocol"],
            "launch": hs["launch"],
            "attachment": attachment,
            "request": req,
        })
        .to_string();
        let resp = http_raw(
            &server.address,
            &format!(
                "POST /api HTTP/1.1\r\nHost: {}\r\nOrigin: http://{}\r\nCookie: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                server.address,
                server.address,
                cookie,
                payload.len(),
                payload
            ),
        );
        http_body_json(&resp)
    };

    let attached = call_api(None, json!({"op": "attach", "path": path.to_string_lossy()}));
    assert_eq!(attached["status"], "complete");
    let att = attached["attachment"].as_str().unwrap().to_string();

    // Unscoped metrics succeeds with live storage gauges.
    let unscoped = call_api(Some(&att), json!({"op": "metrics"}));
    assert_eq!(unscoped["status"], "complete");
    assert_eq!(unscoped["scope"]["engine_scope"], "");
    assert_eq!(unscoped["scope"]["storage_gauges_available"], true);
    assert_eq!(unscoped["engine_status"]["is_readonly"], true);
    assert_eq!(unscoped["engine_status"]["immutable"], false);
    assert!(unscoped["engine_status"].get("wal_replication_mode").is_none());
    assert!(unscoped["storage_gauges"]["db_bytes"].as_u64().unwrap() > 0);
    assert!(unscoped["storage_gauges"]["page_count"].as_u64().unwrap() > 0);
    assert!(unscoped["storage_gauges"]["page_size"].as_u64().unwrap() > 0);
    for hname in ["write_commit", "writer_lock_wait", "embed_dispatch_wait", "reader_pool_wait"] {
        let hist = &unscoped["histograms"][hname];
        assert_eq!(hist["buckets"].as_array().unwrap().len(), 24);
        assert!(hist.get("p50_us").is_some());
        assert!(hist.get("p95_us").is_some());
        assert!(hist.get("p99_us").is_some());
    }

    // Scoped metrics ("alpha") enforces D01 redaction across all 7 SQLite storage gauges.
    let scoped = call_api(Some(&att), json!({"op": "metrics", "scope": "alpha"}));
    assert_eq!(scoped["status"], "complete");
    assert_eq!(scoped["scope"]["engine_scope"], "alpha");
    assert_eq!(scoped["scope"]["storage_gauges_available"], false);
    for key in [
        "db_bytes",
        "page_count",
        "freelist_count",
        "page_size",
        "fragmentation_ratio",
        "projection_lag_rows",
        "owed_physical_erasures_count",
    ] {
        assert_eq!(
            scoped["storage_gauges"][key],
            Value::Null,
            "scoped metrics must redact storage_gauges.{key}"
        );
    }

    // Unknown/write op still refused by closed allowlist.
    let rejected = call_api(Some(&att), json!({"op": "write_node"}));
    assert_eq!(rejected["error"], "unsupported_operation");

    // Duplicate JSON object keys on HTTP POST /api must fail closed before serde_json::Value
    // collapses keys (covers direct, nested, and escaped duplicate keys with zero echo).
    const DUP_SENTINEL: &str = "DUP_KEY_SECRET_SENTINEL_44821";
    let build_str = hs["build"].as_str().unwrap();
    let launch_str = hs["launch"].as_str().unwrap();
    let raw_dup_payloads = [
        // Duplicate value key inside edge_predicates (`bad\u0000` shadowed by valid `1`).
        format!(
            r#"{{"build":"{build_str}","protocol":1,"launch":"{launch_str}","attachment":"{att}","request":{{"op":"graph_serving","handle":"seed","direction":"outgoing","kind":null,"depth":1,"edge_predicates":[{{"key":"priority","op":"eq","value":"{DUP_SENTINEL}\u0000","value":1}}]}}}}"#
        ),
        // Duplicate op key inside target_predicates group.
        format!(
            r#"{{"build":"{build_str}","protocol":1,"launch":"{launch_str}","attachment":"{att}","request":{{"op":"graph_serving","handle":"seed","direction":"outgoing","kind":null,"depth":1,"target_predicates":[{{"op":"or","predicates":[{{"key":"tier","op":"eq","value":"{DUP_SENTINEL}"}}],"op":"and"}}]}}}}"#
        ),
        // Escaped duplicate key (`\u006fp` == `op`) inside lexical property_predicates.
        format!(
            r#"{{"build":"{build_str}","protocol":1,"launch":"{launch_str}","attachment":"{att}","request":{{"op":"lexical","route":"body","query":"orchid","limit":5,"filter":{{"property_predicates":[{{"key":"tier","op":"eq","\u006fp":"ne","value":"{DUP_SENTINEL}"}}]}}}}}}"#
        ),
    ];
    for (idx, payload) in raw_dup_payloads.iter().enumerate() {
        let raw_resp = http_raw(
            &server.address,
            &format!(
                "POST /api HTTP/1.1\r\nHost: {}\r\nOrigin: http://{}\r\nCookie: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                server.address,
                server.address,
                cookie,
                payload.len(),
                payload
            ),
        );
        assert!(
            raw_resp.starts_with("HTTP/1.1 400 "),
            "duplicate-key payload #{idx} must return HTTP 400: {raw_resp}"
        );
        assert!(
            !raw_resp.contains(DUP_SENTINEL),
            "duplicate-key refusal #{idx} must never echo input: {raw_resp}"
        );
        let body = http_body_json(&raw_resp);
        assert_eq!(body, json!({"status": "refused", "error": "invalid_request"}));
        // Also verify IPC-layer validator rejects the exact same raw bytes.
        assert_eq!(
            crate::process::reject_duplicate_json_keys(payload.as_bytes()),
            Err("invalid_frame")
        );
    }

    let _ = call_api(Some(&att), json!({"op": "close"}));
    drop(server);

    // 2. 0555 read-only immutable directory succeeds for metrics with zero sidecars created.
    let ro_dir = tempfile::tempdir().unwrap();
    let ro_db = ro_dir.path().join("ro-metrics.sqlite");
    {
        let opened = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();
        opened.engine.backup(&ro_db).unwrap();
        opened.engine.close().unwrap();
    }
    let _ = std::fs::remove_file(format!("{}.sha256", ro_db.display()));
    let bytes_before = std::fs::read(&ro_db).unwrap();
    std::fs::set_permissions(ro_dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();

    let ro_result = (|| -> Result<Value, String> {
        let mut reader =
            Reader::new(Session::attach(&ro_db, Policy::default()).map_err(|f| format!("{f:?}"))?);
        let m = dispatch(&mut reader, json!({"op": "metrics"})).map_err(|e| e.to_string())?;
        reader.session.close().map_err(|e| e.to_string())?;
        Ok(m)
    })();
    let entries: Vec<_> =
        std::fs::read_dir(ro_dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    let bytes_after = std::fs::read(&ro_db).unwrap();
    let _ = std::fs::set_permissions(ro_dir.path(), std::fs::Permissions::from_mode(0o755));

    let ro_metrics = ro_result.expect("0555 immutable metrics must succeed");
    assert_eq!(ro_metrics["engine_status"]["immutable"], true);
    assert_eq!(ro_metrics["scope"]["storage_gauges_available"], true);
    assert_eq!(entries.len(), 1, "zero sidecars created in 0555 dir");
    assert_eq!(bytes_after, bytes_before, "immutable DB bytes must remain untouched");
}

#[test]
fn failure_decode_accepts_static_validation_only_on_invalid_range_and_rejects_arbitrary_echo() {
    // Valid static validation with field.
    let f1 = Failure::write_validation(Some("query"), "empty_or_whitespace");
    let v1 = f1.json();
    let d1 = Failure::decode(&v1).expect("decode valid validation with field");
    assert_eq!(d1.error, "invalid_range");
    assert_eq!(
        d1.validation.as_ref().map(|v| (v.field.as_deref(), v.reason.as_str())),
        Some((Some("query"), "empty_or_whitespace"))
    );

    // Valid static validation without field (`field: None`).
    let f2 = Failure::write_validation(None, "invalid_utf8");
    let v2 = f2.json();
    let d2 = Failure::decode(&v2).expect("decode valid validation without field");
    assert_eq!(
        d2.validation.as_ref().map(|v| (v.field.as_deref(), v.reason.as_str())),
        Some((None, "invalid_utf8"))
    );

    // Reject explicit `"validation": null`.
    let mut null_val = Failure::read("invalid_range").json();
    null_val["validation"] = Value::Null;
    assert_eq!(Failure::decode(&null_val).unwrap_err(), "invalid_frame");

    // Reject `"validation"` on error != "invalid_range".
    for code in ["storage", "refused", "unsupported_constraint", "reference_expired"] {
        let mut wrong_code = Failure::read(code).json();
        wrong_code["validation"] = json!({"field": "query", "reason": "bad_value"});
        assert_eq!(
            Failure::decode(&wrong_code).unwrap_err(),
            "invalid_frame",
            "validation must be rejected for error={code}"
        );
    }

    // Reject unknown keys, missing reason, non-static echo strings, uppercase, spaces, >64 chars.
    let bad_validations = vec![
        json!({"field": "query", "reason": "ok", "extra": "leak"}),
        json!({"field": "query"}),
        json!({"field": "query", "reason": ""}),
        json!({"field": "", "reason": "bad_value"}),
        json!({"field": "query", "reason": "user input echoed here"}),
        json!({"field": "Query", "reason": "empty_or_whitespace"}),
        json!({"field": "query", "reason": "bad-dash"}),
        json!({"field": "query", "reason": "a".repeat(65)}),
        json!({"field": "b".repeat(65), "reason": "ok"}),
        json!("raw string"),
    ];
    for (idx, bad) in bad_validations.into_iter().enumerate() {
        let mut frame = Failure::read("invalid_range").json();
        frame["validation"] = bad;
        assert_eq!(
            Failure::decode(&frame).unwrap_err(),
            "invalid_frame",
            "bad validation case #{idx} must be rejected"
        );
    }
}
