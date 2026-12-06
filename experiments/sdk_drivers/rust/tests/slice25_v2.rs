use std::fs;
use std::path::Path;
use std::process::Command;

use fathomdb_sdk::{
    admin, ArtifactRevisionId, CanonicalHash, Engine, InitialState, LifecycleState, OpenOptions,
    PreparedWrite, ProvenancedEdgeV1, ProvenancedNodeV1, RuntimeSqliteMode, SourceId,
    SourceLocator, SourceRevisionId, SourceVersionId, WriteProvenanceV1,
};
use fathomdb_sdk_benchmark_driver::{handle_request, parse_request};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn v2_request(op: &str, args: Value) -> Value {
    json!({
        "schema_version": "sdk.driver.v2",
        "mode": "run-repetition",
        "sdk": "rust",
        "operation_id": op,
        "operation_version": 1,
        "database_path": "/tmp/nonexistent-sdk-driver-v2-fixture.sqlite",
        "queries": [{"id": "q_1.alpha-2", "text": "alpha"}],
        "arguments": args,
        "warmup_per_query": 0,
        "timeout_ms": 1000,
        "expected_native_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    })
}

fn clone_db(src: &Path, dst: &Path) {
    fs::copy(src, dst).expect("clone sqlite db");
    for suffix in ["-wal", "-shm"] {
        let wal_src_s = format!("{}{}", src.display(), suffix);
        let wal_src = Path::new(&wal_src_s);
        if wal_src.exists() {
            let wal_dst_s = format!("{}{}", dst.display(), suffix);
            let wal_dst = Path::new(&wal_dst_s);
            fs::copy(wal_src, wal_dst).expect("clone sqlite sidecar");
        }
    }
}

fn invoke_driver(binary: &str, request_path: &Path, req: &Value) -> Value {
    fs::write(request_path, req.to_string()).expect("write request");
    let output = Command::new(binary).arg(request_path).output().expect("run driver");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).expect("JSON response")
}

#[test]
fn v2_capabilities_advertises_all_20_operations() {
    let response = handle_request(r#"{"schema_version":"sdk.driver.v2","mode":"capabilities"}"#);
    assert_eq!(response["schema_version"], "sdk.driver.v2");
    assert_eq!(response["status"], "complete");
    let ops = response["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 20);
    for expected in [
        "engine.search_text_only",
        "engine.search_projected_text",
        "engine.search",
        "read.get",
        "graph.neighbors",
        "engine.open",
        "engine.write",
        "engine.write_with_options",
        "engine.actuate",
        "engine.erase_source",
        "engine.purge",
        "engine.freeze_read_context",
        "graph.expand",
        "graph.search_expand",
        "engine.search_frozen",
        "engine.search_expand_frozen",
        "engine.search_with_evidence",
        "engine.resolve_evidence",
        "engine.resolve_evidence_many",
        "engine.resolve_graph_evidence",
    ] {
        assert!(
            ops.iter().any(|o| o["operation_id"] == expected && o["operation_version"] == 1),
            "missing op {expected}"
        );
    }
}

#[test]
fn v1_rejects_all_v2_only_fields() {
    let base_v1 = || {
        json!({
            "schema_version": "sdk.driver.v1",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.search_text_only",
            "operation_version": 1,
            "database_path": "/tmp/nonexistent-sdk-driver-v1.sqlite",
            "queries": [{"id": "q1", "text": "alpha"}],
            "arguments": {"limit": 10, "view": {"valid_as_of": 1700000000}},
            "warmup_per_query": 0,
            "timeout_ms": 1000,
            "expected_native_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        })
    };

    for (key, val) in [
        ("scope_policy", json!("unscoped")),
        ("query_database_paths", json!({"q1": "/tmp/q1.sqlite"})),
        ("warmup_database_paths", json!({"q1": ["/tmp/w1.sqlite"]})),
        ("per_query_open", json!(true)),
    ] {
        let mut r = base_v1();
        r[key] = val;
        assert!(parse_request(&r.to_string()).is_err(), "v1 must reject {key}");
    }

    for (qkey, qval) in [("seed_id", json!("doc-1")), ("op_payload", json!({}))] {
        let mut r = base_v1();
        r["queries"][0][qkey] = qval;
        assert!(parse_request(&r.to_string()).is_err(), "v1 must reject query.{qkey}");
    }
}

#[test]
fn v2_validation_parity_query_id_depth_neutral_u64_and_scope_policy() {
    // Valid query.id and depth=0 for graph.expand
    let req = v2_request(
        "graph.expand",
        json!({"depth": 0, "limit": "10", "view": {"valid_as_of": 1700000000}}),
    );
    assert!(parse_request(&req.to_string()).is_ok());

    // Invalid query.id
    let mut bad_qid = req.clone();
    bad_qid["queries"][0]["id"] = json!("-invalid");
    assert!(parse_request(&bad_qid.to_string()).is_err());

    let mut space_qid = req.clone();
    space_qid["queries"][0]["id"] = json!("bad id");
    assert!(parse_request(&space_qid.to_string()).is_err());

    // depth=0 rejected for graph.neighbors, depth=4 rejected for graph.expand
    let bad_neighbors =
        v2_request("graph.neighbors", json!({"depth": 0, "view": {"valid_as_of": 1700000000}}));
    assert!(parse_request(&bad_neighbors.to_string()).is_err());

    let bad_expand =
        v2_request("graph.expand", json!({"depth": 4, "view": {"valid_as_of": 1700000000}}));
    assert!(parse_request(&bad_expand.to_string()).is_err());

    // Neutral u64 decimal string in op_payload + scope_policy variants
    let mut scoped = req.clone();
    scoped["scope_policy"] = json!({"scoped": "bench"});
    scoped["queries"][0]["op_payload"] = json!({"graph_expand": {"max_work_units": "500"}});
    assert!(parse_request(&scoped.to_string()).is_ok());

    let mut bad_scope = req;
    bad_scope["scope_policy"] = json!({"scoped": ""});
    assert!(parse_request(&bad_scope.to_string()).is_err());
}

#[test]
fn real_database_exercises_all_15_new_v2_ops_and_bt_r13_isolation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let base_db = dir.path().join("base.sqlite");
    admin::configure_runtime(RuntimeSqliteMode::Performance).expect("configure runtime");
    let engine = Engine::open(&base_db, OpenOptions::default()).expect("open base");

    let doc1_hash: String =
        Sha256::digest(b"amber otter river").iter().map(|b| format!("{b:02x}")).collect();
    // Seed provenanced canonical nodes + edge + a deleted node for purge.
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: "amber otter river".into(),
                source_id: SourceId::new("src-doc-1").expect("source_id"),
                logical_id: Some("doc-1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(1_700_000_001),
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("art-doc-1").expect("art"),
                    SourceVersionId::new("ver-1").expect("ver"),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: "blue fox canyon".into(),
                source_id: SourceId::new("src-doc-2").expect("source_id"),
                logical_id: Some("doc-2".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(1_700_000_001),
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("art-doc-2").expect("art"),
                    SourceVersionId::new("ver-1").expect("ver"),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: "deleted target".into(),
                source_id: SourceId::new("src-del-1").expect("source_id"),
                logical_id: Some("doc-del".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(1_700_000_001),
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("art-del-1").expect("art"),
                    SourceVersionId::new("ver-1").expect("ver"),
                ),
            }),
            PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "doc-1".into(),
                to: "doc-2".into(),
                source_id: SourceId::new("src-doc-1").expect("source_id"),
                logical_id: None,
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("art-edge-1").expect("art"),
                    SourceVersionId::new("ver-1").expect("ver"),
                    SourceRevisionId::new("art-doc-1").expect("src_rev"),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(&doc1_hash).expect("hash"),
                ),
            }),
        ])
        .expect("write base corpus");
    engine.transition("doc-del", LifecycleState::Deleted, None).expect("delete doc-del");
    engine.drain(10_000).expect("drain");
    engine.close().expect("close");

    let binary = env!("CARGO_BIN_EXE_fathomdb-sdk-benchmark-driver");
    let digest: String = Sha256::digest(fs::read(binary).expect("read binary"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let req_path = dir.path().join("req.json");
    let view = json!({"valid_as_of": 1_700_000_002});

    // 1. engine.open (with per_query_open + query_database_paths + warmup_database_paths)
    let open_w1 = dir.path().join("open_w1.sqlite");
    let open_q1 = dir.path().join("open_q1.sqlite");
    clone_db(&base_db, &open_w1);
    clone_db(&base_db, &open_q1);
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.open",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "open"}],
            "arguments": {"view": view},
            "warmup_per_query": 1,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
            "per_query_open": true,
            "query_database_paths": {"q1": open_q1},
            "warmup_database_paths": {"q1": [open_w1]},
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["schema_version"], "sdk.driver.v2");
    assert_eq!(resp["samples"][0]["ids"], json!([]));
    assert_eq!(resp["samples"][0]["receipt"], json!({"opened": true}));

    // 2. engine.write with BT-R13 isolation (q1 and q2 both write logical_id "new-doc" cleanly)
    let write_w1 = dir.path().join("write_w1.sqlite");
    let write_w2 = dir.path().join("write_w2.sqlite");
    let write_q1 = dir.path().join("write_q1.sqlite");
    let write_q2 = dir.path().join("write_q2.sqlite");
    clone_db(&base_db, &write_w1);
    clone_db(&base_db, &write_w2);
    clone_db(&base_db, &write_q1);
    clone_db(&base_db, &write_q2);
    let write_payload = json!({
        "writes": [{
            "kind": "doc",
            "body": "isolated write",
            "source_id": "src-iso",
            "logical_id": "new-doc"
        }]
    });
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.write",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [
                {"id": "q1", "text": "w", "op_payload": write_payload},
                {"id": "q2", "text": "w", "op_payload": write_payload},
            ],
            "arguments": {"view": view},
            "warmup_per_query": 1,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
            "query_database_paths": {"q1": write_q1, "q2": write_q2},
            "warmup_database_paths": {"q1": [write_w1], "q2": [write_w2]},
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!([]));
    assert_eq!(
        resp["samples"][0]["receipt"],
        json!({"row_count": 1, "dangling_edge_endpoints": 0, "has_cursor": true})
    );
    assert_eq!(
        resp["samples"][1]["receipt"],
        json!({"row_count": 1, "dangling_edge_endpoints": 0, "has_cursor": true})
    );

    // 3. engine.write_with_options (bulk_non_strict dangling edge)
    let wwo_q1 = dir.path().join("wwo_q1.sqlite");
    clone_db(&base_db, &wwo_q1);
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.write_with_options",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{
                "id": "q1",
                "text": "wwo",
                "op_payload": {
                    "writes": [{
                        "kind": "links",
                        "from": "missing-a",
                        "to": "missing-b",
                        "source_id": "src-dangle"
                    }],
                    "write_options": {"endpoint_validation": "bulk_non_strict"}
                }
            }],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
            "query_database_paths": {"q1": wwo_q1},
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(
        resp["samples"][0]["receipt"],
        json!({"row_count": 1, "dangling_edge_endpoints": 2, "has_cursor": true})
    );

    // 4. engine.actuate
    let act_q1 = dir.path().join("act_q1.sqlite");
    clone_db(&base_db, &act_q1);
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.actuate",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{
                "id": "q1",
                "text": "act",
                "op_payload": {
                    "actuation": {
                        "operation_id": "act-op-1",
                        "operations": [{
                            "op": "put_canonical_node",
                            "kind": "doc",
                            "body": "actuated node",
                            "source_id": "src-act-1",
                            "logical_id": "doc-act-1",
                            "provenance": {
                                "role": "canonical",
                                "artifact_revision_id": "art-act-1",
                                "source_version_id": "ver-1"
                            }
                        }]
                    }
                }
            }],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
            "query_database_paths": {"q1": act_q1},
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(
        resp["samples"][0]["receipt"],
        json!({"outcome": "committed", "affected_revision_count": 1})
    );

    // 5. engine.erase_source
    let erase_q1 = dir.path().join("erase_q1.sqlite");
    clone_db(&base_db, &erase_q1);
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.erase_source",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{
                "id": "q1",
                "text": "src-doc-2",
                "op_payload": {"source_id": "src-doc-2"}
            }],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
            "query_database_paths": {"q1": erase_q1},
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["receipt"], json!({"nodes_excised": 1, "edges_excised": 0}));

    // 6. engine.purge (with post-timing read.get(include_inactive: true) verification)
    let purge_q1 = dir.path().join("purge_q1.sqlite");
    clone_db(&base_db, &purge_q1);
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.purge",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{
                "id": "q1",
                "text": "doc-del",
                "op_payload": {"logical_id": "doc-del"}
            }],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
            "query_database_paths": {"q1": purge_q1},
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["receipt"], json!({"purged": true, "logical_id": "doc-del"}));

    // 7. engine.freeze_read_context
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.freeze_read_context",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "freeze"}],
            "arguments": {"view": view},
            "warmup_per_query": 1,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["receipt"]["token_prefix"], "fdbfr1.");
    assert_eq!(resp["samples"][0]["receipt"]["schema_version"], 1);

    // 8. engine.search_frozen
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.search_frozen",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "amber otter"}],
            "arguments": {"limit": 10, "view": view},
            "warmup_per_query": 1,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!(["l:doc-1"]));

    // 9. engine.search_expand_frozen
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.search_expand_frozen",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "amber otter"}],
            "arguments": {"limit": 10, "depth": 1, "view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!(["l:doc-1", "l:doc-2"]));

    // 10. engine.search_with_evidence
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.search_with_evidence",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "amber otter"}],
            "arguments": {"limit": 10, "view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!(["l:doc-1"]));

    // 11. engine.resolve_evidence (and invalid_fixture on 0 evidence refs)
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.resolve_evidence",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "amber otter"}],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!([]));
    assert_eq!(resp["samples"][0]["receipt"]["pairs"], json!([["art-doc-1", "src-doc-1"]]));

    let resp_empty = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.resolve_evidence",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "zzzznonexistent"}],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp_empty["status"], "blocked", "{resp_empty}");
    assert_eq!(resp_empty["error"]["kind"], "invalid_fixture");

    // 12. engine.resolve_evidence_many
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.resolve_evidence_many",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "amber otter"}],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["receipt"]["pairs"], json!([["art-doc-1", "src-doc-1"]]));

    // 13. graph.expand (with explicit seed_id + neutral u64 max_work_units)
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "graph.expand",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{
                "id": "q1",
                "text": "doc-1",
                "seed_id": "doc-1",
                "op_payload": {"graph_expand": {"max_work_units": "500"}}
            }],
            "arguments": {"depth": 1, "view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!(["l:doc-2"]));

    // 14. graph.search_expand
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "graph.search_expand",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "amber otter"}],
            "arguments": {"limit": 10, "depth": 1, "view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!(["l:doc-1", "l:doc-2"]));

    // 15. engine.resolve_graph_evidence
    let resp = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.resolve_graph_evidence",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{"id": "q1", "text": "doc-1", "seed_id": "doc-1"}],
            "arguments": {"depth": 1, "view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp["status"], "complete", "{resp}");
    assert_eq!(resp["samples"][0]["ids"], json!([]));
    assert_eq!(resp["samples"][0]["receipt"]["pairs"], json!([["art-doc-2", "src-doc-2"]]));

    // 16. canonical op_payload.read_context -> 5-key eligibility receipt
    let resp_rc = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.freeze_read_context",
            "operation_version": 1,
            "database_path": base_db,
            "queries": [{
                "id": "q1",
                "text": "rc",
                "op_payload": {
                    "read_context": {
                        "view": {"valid_as_of": 1_700_000_002},
                        "eligibility": {"kind": "doc", "source_type": "user"}
                    }
                }
            }],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp_rc["status"], "complete", "{resp_rc}");
    assert_eq!(
        resp_rc["samples"][0]["receipt"]["eligibility"],
        json!({
            "source_type": "user",
            "kind": "doc",
            "created_after": null,
            "status": null,
            "attributes": [],
        })
    );

    // 17. canonical op_payload.writes (wrapped node/edge + provenance) and op_payload.actuation (nested type/record)
    let cw_db = dir.path().join("canon_w.sqlite");
    clone_db(&base_db, &cw_db);
    let cw_hash: String =
        Sha256::digest(b"canonical wrapped").iter().map(|b| format!("{b:02x}")).collect();
    let resp_cw = invoke_driver(
        binary,
        &req_path,
        &json!({
            "schema_version": "sdk.driver.v2",
            "mode": "run-repetition",
            "sdk": "rust",
            "operation_id": "engine.write",
            "operation_version": 1,
            "database_path": base_db,
            "query_database_paths": {"q1": cw_db},
            "queries": [{
                "id": "q1",
                "text": "canon-write",
                "op_payload": {
                    "writes": [
                        {
                            "node": {
                                "kind": "doc",
                                "body": "canonical wrapped",
                                "source_id": "src-cw",
                                "logical_id": "doc-cw-1"
                            },
                            "provenance": {
                                "schema_version": 1,
                                "role": "canonical",
                                "artifact_revision_id": "art-cw-1",
                                "source_version_id": "ver-1"
                            }
                        },
                        {
                            "edge": {
                                "kind": "links",
                                "from": "doc-cw-1",
                                "to": "doc-1",
                                "source_id": "src-cw"
                            },
                            "provenance": {
                                "schema_version": 1,
                                "role": "derived",
                                "artifact_revision_id": "art-cw-e1",
                                "source_version_id": "ver-1",
                                "source_revision_id": "art-cw-1",
                                "source_locator": {"kind": "whole_body"},
                                "canonical_source_hash": {"algorithm": "sha256", "digest_hex": cw_hash}
                            }
                        }
                    ]
                }
            }],
            "arguments": {"view": view},
            "warmup_per_query": 0,
            "timeout_ms": 10000,
            "expected_native_sha256": digest,
        }),
    );
    assert_eq!(resp_cw["status"], "complete", "{resp_cw}");
    assert_eq!(resp_cw["samples"][0]["receipt"]["row_count"], 2);

    // 18. graph.search_expand rejects expand-only options
    let bad_gse = v2_request(
        "graph.search_expand",
        json!({"limit": 5, "depth": 1, "direction": "outgoing", "view": view}),
    );
    assert!(parse_request(&bad_gse.to_string()).is_err());
}
