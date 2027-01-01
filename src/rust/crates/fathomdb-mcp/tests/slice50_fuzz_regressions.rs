//! Slice 50 (`WP-50C`, `AC32-FUZZ-03`) — Deterministic, zero-fuzz-dep regressions for
//! Surface 6 (`fuzz_mcp_jsonrpc`): `Config::from_json_str` (`SC-01`–`SC-10`, `sync_mode`)
//! and strict MCP tool argument deserialization / anti-spoof / forbidden-tool checks.

use std::path::Path;

use fathomdb_mcp::config::Config;
use fathomdb_mcp::seams::parse_tool_arguments_for_fuzz;

#[test]
fn fuzz_regression_mcp_config_malformed_and_sync_mode_conflicts() {
    let base = Path::new("/tmp/fathomdb-mcp-regressions");

    // Malformed / non-object / unknown-key JSON inputs must fail closed.
    for raw in [
        "",
        "{",
        "[]",
        "null",
        "42",
        r#"{"unknown_top_level": true}"#,
        r#"{"max_open_stores": 2}"#,
        r#"{"admission_cap": 0}"#,
        r#"{"admission_cap": 8}"#,
        r#"{"call_deadline_ms": 5000, "run_limit_ms": 1000}"#,
        r#"{"search_mode": "hybrid", "use_default_embedder": false}"#,
        r#"{"result_format": "xml"}"#,
    ] {
        assert!(Config::from_json_str(raw, base).is_err(), "must reject config: {raw}");
    }

    // SC-03: sync_mode on read-only store fails closed.
    assert!(Config::from_json_str(
        r#"{"stores":{"s1":{"path":"/tmp/a.sqlite","allow_writes":false,"sync_mode":"full"}}}"#,
        base
    )
    .is_err());

    // SC-05: sync_mode on roots fails closed.
    assert!(
        Config::from_json_str(r#"{"roots":[{"path":"/tmp/r","sync_mode":"full"}]}"#, base).is_err()
    );

    // Invalid sync_mode spelling fails closed.
    assert!(Config::from_json_str(
        r#"{"allow_writes":true,"stores":{"s1":{"path":"/tmp/a.sqlite","allow_writes":true,"scope":{"read":["a"],"write":"a"},"sync_mode":"extra"}}}"#,
        base
    )
    .is_err());

    // SC-06: conflicting sync_mode across canonical path aliases fails closed.
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "stores": {
                "a": {"path": "/tmp/same.sqlite", "allow_writes": true, "scope": {"read": ["t1"], "write": "t1"}, "sync_mode": "normal"},
                "b": {"path": "/tmp/same.sqlite", "allow_writes": true, "scope": {"read": ["t1"], "write": "t1"}, "sync_mode": "full"}
            }
        }"#,
        base
    )
    .is_err());

    // Valid write-enabled full sync_mode config succeeds.
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "stores": {
                "a": {"path": "/tmp/valid_full.sqlite", "allow_writes": true, "scope": {"read": ["t1"], "write": "t1"}, "sync_mode": "full"}
            }
        }"#,
        base
    )
    .is_ok());

    // SC-09: create: true + wal_replication_mode: "external_litestream" must fail closed.
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "stores": {
                "a": {
                    "path": "/tmp/sc09.sqlite",
                    "allow_writes": true,
                    "create": true,
                    "scope": {"read": ["t1"], "write": "t1"},
                    "wal_replication_mode": "external_litestream"
                }
            }
        }"#,
        base
    )
    .is_err());

    // SC-03: wal_replication_mode on a read-only store must fail closed.
    assert!(Config::from_json_str(
        r#"{
            "stores": {
                "a": {
                    "path": "/tmp/sc03_wal.sqlite",
                    "allow_writes": false,
                    "wal_replication_mode": "external_litestream"
                }
            }
        }"#,
        base
    )
    .is_err());

    // Invalid wal_replication_mode spelling must fail closed.
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "stores": {
                "a": {
                    "path": "/tmp/bad_wal.sqlite",
                    "allow_writes": true,
                    "scope": {"read": ["t1"], "write": "t1"},
                    "wal_replication_mode": "litestream"
                }
            }
        }"#,
        base
    )
    .is_err());

    // SC-11: telemetry_dir with any RO store or any roots entry must fail closed.
    assert!(Config::from_json_str(
        r#"{
            "telemetry_dir": "/tmp/sc11_telem",
            "stores": {
                "ro": {"path": "/tmp/sc11_ro.sqlite", "allow_writes": false}
            }
        }"#,
        base
    )
    .is_err());
    assert!(Config::from_json_str(
        r#"{
            "telemetry_dir": "/tmp/sc11_telem_roots",
            "roots": [{"path": "/tmp/sc11_root"}]
        }"#,
        base
    )
    .is_err());

    // Valid writable existing store with external_litestream + telemetry_dir succeeds.
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "telemetry_dir": "/tmp/sc11_telem_ok",
            "stores": {
                "a": {
                    "path": "/tmp/sc09_ok.sqlite",
                    "allow_writes": true,
                    "create": false,
                    "scope": {"read": ["t1"], "write": "t1"},
                    "wal_replication_mode": "external_litestream"
                }
            }
        }"#,
        base
    )
    .is_ok());
}

#[test]
fn fuzz_regression_mcp_tool_args_anti_spoof_and_forbidden_tools() {
    // All 19 forbidden operator/bulk/day2 tool names must be refused unconditionally
    // with the exact "forbidden tool name" diagnostic (H4).
    for tool in [
        "recover",
        "restore",
        "repair",
        "fix",
        "rebuild",
        "purge",
        "erase_source",
        "erase_sources",
        "migrate",
        "safe_export",
        "backup",
        "compact",
        "export",
        "import",
        "verify_export",
        "sql",
        "execute_sql",
        "bulk_write",
        "write_with_options",
    ] {
        assert_eq!(
            parse_tool_arguments_for_fuzz(tool, "{}"),
            Err("forbidden tool name".to_string()),
            "tool '{tool}' must be rejected as a forbidden tool name"
        );
    }

    // Anti-spoof scope & forbidden bulk/raw-SQL keys must be refused across actuate ops,
    // including put_latest_state (regression pinned from fuzz_mcp_jsonrpc campaign harness fix).
    for forbidden in [
        "scope",
        "bulk",
        "non_strict",
        "endpoint_validation",
        "allow_dangling_edges",
        "raw_sql",
        "sql",
    ] {
        let payload = serde_json::json!({
            "operation_id": "op-1",
            "operations": [{
                "op": "put_latest_state",
                "collection": "c",
                "record_key": "k",
                "payload_json": "{}",
                forbidden: true,
            }]
        })
        .to_string();
        assert!(
            parse_tool_arguments_for_fuzz("actuate", &payload).is_err(),
            "actuate put_latest_state must refuse forbidden key {forbidden}"
        );
    }

    // Strict deny_unknown_fields + out-of-range search/fetch/expand limits fail closed.
    assert!(parse_tool_arguments_for_fuzz("search", r#"{"limit": 0}"#).is_err());
    assert!(parse_tool_arguments_for_fuzz("search", r#"{"limit": 101}"#).is_err());
    assert!(parse_tool_arguments_for_fuzz("search", r#"{"max_tokens": 10}"#).is_err());
    assert!(parse_tool_arguments_for_fuzz("search", r#"{"include_superseded": null}"#).is_err());
    assert!(parse_tool_arguments_for_fuzz("expand", r#"{"refs": []}"#).is_err());
    assert!(parse_tool_arguments_for_fuzz("use_store", r#"{"store": "../bad"}"#).is_err());
}

#[test]
fn fuzz_regression_0840_mcp_retention_activate_and_include_properties() {
    let base = Path::new("/tmp/fathomdb-mcp-regressions-0840");

    // 1. Config vector_retention: RO store (SC-03), roots (SC-05), alias conflict (SC-06), bad values.
    assert!(Config::from_json_str(
        r#"{"stores":{"ro":{"path":"/tmp/vr_ro.sqlite","allow_writes":false,"vector_retention":"active_only"}}}"#,
        base
    )
    .is_err());
    assert!(Config::from_json_str(
        r#"{"roots":[{"path":"/tmp/vr_root","vector_retention":"active_only"}]}"#,
        base
    )
    .is_err());
    for bad in ["null", "\"ACTIVE_ONLY\"", "\"bogus\"", "1"] {
        let cfg = format!(
            r#"{{"allow_writes":true,"stores":{{"a":{{"path":"/tmp/vr_bad.sqlite","allow_writes":true,"scope":{{"read":["t"],"write":"t"}},"vector_retention":{bad}}}}}}}"#
        );
        assert!(Config::from_json_str(&cfg, base).is_err(), "must reject vector_retention={bad}");
    }
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "stores": {
                "a": {"path": "/tmp/vr_alias.sqlite", "allow_writes": true, "scope": {"read": ["t"], "write": "t"}, "vector_retention": "active_only"},
                "b": {"path": "/tmp/vr_alias.sqlite", "allow_writes": true, "scope": {"read": ["t"], "write": "t"}, "vector_retention": "all_revisions"}
            }
        }"#,
        base
    )
    .is_err());
    assert!(Config::from_json_str(
        r#"{
            "allow_writes": true,
            "stores": {
                "a": {"path": "/tmp/vr_ok.sqlite", "allow_writes": true, "scope": {"read": ["t"], "write": "t"}, "vector_retention": "active_only"}
            }
        }"#,
        base
    )
    .is_ok());

    // 2. actuate activate_staged_source: valid, strict require_embedded bool, anti-spoof, paired supersede.
    assert!(parse_tool_arguments_for_fuzz(
        "actuate",
        r#"{
            "operation_id": "op-act-1",
            "operations": [{
                "op": "activate_staged_source",
                "staged_logical_id": "l:doc-v2",
                "expected_staged_revision_id": "rev-v2",
                "supersede_logical_id": "l:doc-v1",
                "expected_superseded_revision_id": "rev-v1",
                "reason": "cutover",
                "require_embedded": true
            }]
        }"#
    )
    .is_ok());
    for bad_op in [
        r#"{"op":"activate_staged_source","staged_logical_id":"doc-v2","expected_staged_revision_id":"rev-v2","require_embedded":null}"#,
        r#"{"op":"activate_staged_source","staged_logical_id":"doc-v2","expected_staged_revision_id":"rev-v2","require_embedded":"true"}"#,
        r#"{"op":"activate_staged_source","staged_logical_id":"doc-v2","expected_staged_revision_id":"rev-v2","supersede_logical_id":"doc-v1"}"#,
        r#"{"op":"activate_staged_source","staged_logical_id":"doc-v2","expected_staged_revision_id":"rev-v2","scope":"spoof"}"#,
        r#"{"op":"activate_staged_source","staged_logical_id":"doc-v2","expected_staged_revision_id":"rev-v2","bulk":true}"#,
    ] {
        let payload = format!(r#"{{"operation_id":"op-bad","operations":[{bad_op}]}}"#);
        assert!(
            parse_tool_arguments_for_fuzz("actuate", &payload).is_err(),
            "must reject activate_staged_source: {bad_op}"
        );
    }

    // 3. search / fetch / expand include_properties: bool accepted, null/non-bool rejected.
    assert!(parse_tool_arguments_for_fuzz("search", r#"{"query":"hi","include_properties":true}"#)
        .is_ok());
    assert!(parse_tool_arguments_for_fuzz(
        "fetch",
        r#"{"refs":["l:n1"],"include_properties":true}"#
    )
    .is_ok());
    assert!(parse_tool_arguments_for_fuzz(
        "expand",
        r#"{"refs":["l:n1"],"include_properties":true}"#
    )
    .is_ok());
    for (tool, base_args) in [
        ("search", r#""query":"hi""#),
        ("fetch", r#""refs":["l:n1"]"#),
        ("expand", r#""refs":["l:n1"]"#),
    ] {
        for bad_val in ["null", "\"true\"", "1"] {
            let payload = format!(r#"{{{base_args},"include_properties":{bad_val}}}"#);
            assert!(
                parse_tool_arguments_for_fuzz(tool, &payload).is_err(),
                "{tool} must reject include_properties={bad_val}"
            );
        }
    }
}
