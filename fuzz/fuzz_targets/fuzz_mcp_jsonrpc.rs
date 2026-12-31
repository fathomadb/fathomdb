#![no_main]

use std::path::Path;

use arbitrary::Unstructured;
use fathomdb_mcp::config::Config;
use fathomdb_mcp::seams::{parse_property_predicates_for_fuzz, parse_tool_arguments_for_fuzz};
use libfuzzer_sys::fuzz_target;

const DECLARED_TOOLS: &[&str] = &[
    "list_stores",
    "use_store",
    "orient",
    "search",
    "fetch",
    "expand",
    "feedback",
    "actuate",
    "put_latest_state",
];

// Full 19 forbidden operator/bulk/day2 tools in lockstep with
// fathomdb-mcp/tests/slice50_fuzz_regressions.rs.
const FORBIDDEN_TOOLS: &[&str] = &[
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
];

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    let raw: String = u.arbitrary().unwrap_or_default();
    raw.chars().take(max_len).collect()
}

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }

    let base_dir = Path::new("/tmp/fathomdb-mcp-fuzz-base");

    // 1. Always fuzz Config::from_json_str and streaming PropertyPredicateArg DeserializeSeed directly on raw bytes.
    if let Ok(raw_text) = std::str::from_utf8(data) {
        let _ = Config::from_json_str(raw_text, base_dir);
    }
    let _ = parse_property_predicates_for_fuzz(data);

    let mut u = Unstructured::new(data);
    let mode = u.int_in_range(0..=4).unwrap_or(0);

    match mode {
        0 => {
            // Structured Config JSON exercising SC-01..SC-11, sync_mode, wal_replication_mode, telemetry_dir.
            let allow_writes = u.arbitrary().unwrap_or(false);
            let store_allow_writes = u.arbitrary().unwrap_or(false);
            let create = u.arbitrary().unwrap_or(false);
            let sync_mode_val: serde_json::Value = match u.int_in_range(0..=4).unwrap_or(0) {
                0 => serde_json::Value::Null,
                1 => serde_json::json!("normal"),
                2 => serde_json::json!("full"),
                3 => serde_json::json!(arb_str(&mut u, 16)),
                _ => serde_json::json!(u.arbitrary::<i64>().unwrap_or(0)),
            };
            let wal_mode_choice = u.int_in_range(0..=4).unwrap_or(0);
            let wal_mode_val: Option<serde_json::Value> = match wal_mode_choice {
                0 => None,
                1 => Some(serde_json::json!("standard")),
                2 => Some(serde_json::json!("external_litestream")),
                3 => Some(serde_json::json!(arb_str(&mut u, 24))),
                _ => Some(serde_json::json!(u.arbitrary::<i64>().unwrap_or(0))),
            };
            let retention_choice = u.int_in_range(0..=5).unwrap_or(0);
            let retention_val: Option<serde_json::Value> = match retention_choice {
                0 => None,
                1 => Some(serde_json::json!("all_revisions")),
                2 => Some(serde_json::json!("active_only")),
                3 => Some(serde_json::Value::Null),
                4 => Some(serde_json::json!(arb_str(&mut u, 24))),
                _ => Some(serde_json::json!(u.arbitrary::<i64>().unwrap_or(0))),
            };
            let include_sync = u.arbitrary().unwrap_or(true);
            let mut store_a = serde_json::Map::new();
            store_a.insert("path".to_string(), serde_json::json!(arb_str(&mut u, 48)));
            store_a.insert("allow_writes".to_string(), serde_json::json!(store_allow_writes));
            store_a.insert("create".to_string(), serde_json::json!(create));
            store_a.insert("eager".to_string(), serde_json::json!(u.arbitrary().unwrap_or(false)));
            if include_sync {
                store_a.insert("sync_mode".to_string(), sync_mode_val.clone());
            }
            if let Some(wm) = wal_mode_val {
                store_a.insert("wal_replication_mode".to_string(), wm);
            }
            if let Some(ref vr) = retention_val {
                store_a.insert("vector_retention".to_string(), vr.clone());
            }
            if u.arbitrary().unwrap_or(false) {
                let scope_count = u.int_in_range(0..=4).unwrap_or(1);
                let reads: Vec<String> = (0..scope_count).map(|_| arb_str(&mut u, 24)).collect();
                let write_scope = if u.arbitrary().unwrap_or(true) {
                    reads.first().cloned()
                } else {
                    Some(arb_str(&mut u, 24))
                };
                store_a.insert(
                    "scope".to_string(),
                    serde_json::json!({
                        "read": reads,
                        "write": write_scope,
                    }),
                );
            }
            if u.arbitrary().unwrap_or(false) {
                store_a
                    .insert("allowed_kinds".to_string(), serde_json::json!([arb_str(&mut u, 24)]));
            }

            let mut stores = serde_json::Map::new();
            let name_a = if u.arbitrary().unwrap_or(true) {
                "store_a".to_string()
            } else {
                arb_str(&mut u, 24)
            };
            stores.insert(name_a.clone(), serde_json::Value::Object(store_a.clone()));

            // Optional alias store sharing same path with potentially conflicting sync_mode/vector_retention/scope (SC-06).
            if u.arbitrary().unwrap_or(false) {
                let mut store_b = store_a;
                if u.arbitrary().unwrap_or(false) {
                    store_b.insert("sync_mode".to_string(), serde_json::json!("full"));
                }
                if u.arbitrary().unwrap_or(false) {
                    store_b
                        .insert("vector_retention".to_string(), serde_json::json!("active_only"));
                }
                stores.insert("store_b".to_string(), serde_json::Value::Object(store_b));
            }

            let mut root_obj = serde_json::Map::new();
            root_obj.insert("stores".to_string(), serde_json::Value::Object(stores));
            root_obj.insert("allow_writes".to_string(), serde_json::json!(allow_writes));
            let has_roots = u.arbitrary().unwrap_or(false);
            let mut root_has_retention = false;
            if has_roots {
                let mut r = serde_json::Map::new();
                r.insert("path".to_string(), serde_json::json!(arb_str(&mut u, 32)));
                if u.arbitrary().unwrap_or(false) {
                    r.insert("sync_mode".to_string(), sync_mode_val);
                }
                if u.arbitrary().unwrap_or(false) {
                    root_has_retention = true;
                    r.insert(
                        "vector_retention".to_string(),
                        retention_val.clone().unwrap_or_else(|| serde_json::json!("active_only")),
                    );
                }
                root_obj.insert(
                    "roots".to_string(),
                    serde_json::Value::Array(vec![serde_json::Value::Object(r)]),
                );
            }
            let has_telemetry = u.arbitrary().unwrap_or(false);
            if has_telemetry {
                root_obj.insert(
                    "telemetry_dir".to_string(),
                    serde_json::json!("/tmp/fathomdb-mcp-fuzz-telem"),
                );
            }
            if u.arbitrary().unwrap_or(false) {
                root_obj.insert("default_store".to_string(), serde_json::json!(name_a));
            }
            if u.arbitrary().unwrap_or(false) {
                root_obj.insert(
                    "search_mode".to_string(),
                    serde_json::json!(if u.arbitrary().unwrap_or(true) {
                        "text"
                    } else {
                        "hybrid"
                    }),
                );
            }
            if u.arbitrary().unwrap_or(false) {
                root_obj
                    .insert("result_format".to_string(), serde_json::json!(arb_str(&mut u, 16)));
            }
            if u.arbitrary().unwrap_or(false) {
                root_obj.insert(
                    "call_deadline_ms".to_string(),
                    serde_json::json!(u.arbitrary::<u64>().unwrap_or(1000)),
                );
                root_obj.insert(
                    "run_limit_ms".to_string(),
                    serde_json::json!(u.arbitrary::<u64>().unwrap_or(1000)),
                );
            }

            let text = serde_json::Value::Object(root_obj).to_string();
            let parsed = Config::from_json_str(&text, base_dir);
            let effective_writes = store_allow_writes;
            // SC-03/SC-05: vector_retention on read-only store or roots must fail closed.
            if retention_val.is_some() && !effective_writes {
                assert!(
                    parsed.is_err(),
                    "SC-03 violation: vector_retention accepted on read-only store"
                );
            }
            if root_has_retention {
                assert!(parsed.is_err(), "SC-05 violation: vector_retention accepted on roots");
            }
            // SC-09: create: true + external_litestream must fail closed.
            if effective_writes && create && wal_mode_choice == 2 {
                assert!(parsed.is_err(), "SC-09 violation: create + external_litestream accepted");
            }
            // SC-11: telemetry_dir + RO store or roots must fail closed.
            if has_telemetry && (!effective_writes || has_roots) {
                assert!(parsed.is_err(), "SC-11 violation: telemetry_dir accepted with RO/roots");
            }
        }
        1 => {
            // Raw JSON dispatched against any declared or forbidden MCP tool parser.
            let tool = match u.int_in_range(0..=2).unwrap_or(0) {
                0 => {
                    let idx = u.int_in_range(0..=(DECLARED_TOOLS.len() - 1)).unwrap_or(0);
                    DECLARED_TOOLS[idx].to_string()
                }
                1 => {
                    let idx = u.int_in_range(0..=(FORBIDDEN_TOOLS.len() - 1)).unwrap_or(0);
                    FORBIDDEN_TOOLS[idx].to_string()
                }
                _ => arb_str(&mut u, 32),
            };
            let rest = arb_str(&mut u, 2048);
            let res = parse_tool_arguments_for_fuzz(&tool, &rest);
            if FORBIDDEN_TOOLS.contains(&tool.as_str()) {
                assert!(res.is_err(), "forbidden MCP tool {tool} must always be refused");
            }
        }
        2 => {
            // Structured actuate operation payload fuzzing (anti-spoof scope, forbidden bulk keys,
            // locator bounds, properties typing, all 7 operation variants including activate_staged_source).
            let op_name = match u.int_in_range(0..=8).unwrap_or(0) {
                0 => "put_canonical_node",
                1 => "put_derived_node",
                2 => "put_derived_edge",
                3 => "register_source_dependency",
                4 => "transition_lifecycle",
                5 => "put_latest_state",
                6 => "activate_staged_source",
                7 => "recover",
                _ => "unknown_op",
            };
            let mut op = serde_json::Map::new();
            op.insert("op".to_string(), serde_json::json!(op_name));
            let inject_scope = u.arbitrary().unwrap_or(false);
            if inject_scope {
                op.insert("scope".to_string(), serde_json::json!(arb_str(&mut u, 16)));
            }
            let inject_forbidden = u.arbitrary().unwrap_or(false);
            let forbidden_key = match u.int_in_range(0..=5).unwrap_or(0) {
                0 => "bulk",
                1 => "non_strict",
                2 => "endpoint_validation",
                3 => "allow_dangling_edges",
                4 => "raw_sql",
                _ => "sql",
            };
            if inject_forbidden {
                op.insert(forbidden_key.to_string(), serde_json::json!(true));
            }
            let mut bad_require_embedded = false;
            if op_name == "activate_staged_source" {
                op.insert("staged_logical_id".to_string(), serde_json::json!(arb_str(&mut u, 32)));
                op.insert(
                    "expected_staged_revision_id".to_string(),
                    serde_json::json!(arb_str(&mut u, 32)),
                );
                if u.arbitrary().unwrap_or(false) {
                    op.insert(
                        "supersede_logical_id".to_string(),
                        serde_json::json!(arb_str(&mut u, 32)),
                    );
                }
                if u.arbitrary().unwrap_or(false) {
                    op.insert(
                        "expected_superseded_revision_id".to_string(),
                        serde_json::json!(arb_str(&mut u, 32)),
                    );
                }
                if u.arbitrary().unwrap_or(false) {
                    op.insert("reason".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                }
                match u.int_in_range(0..=4).unwrap_or(0) {
                    0 => {}
                    1 => {
                        op.insert("require_embedded".to_string(), serde_json::json!(true));
                    }
                    2 => {
                        op.insert("require_embedded".to_string(), serde_json::json!(false));
                    }
                    3 => {
                        bad_require_embedded = true;
                        op.insert("require_embedded".to_string(), serde_json::Value::Null);
                    }
                    _ => {
                        bad_require_embedded = true;
                        op.insert(
                            "require_embedded".to_string(),
                            serde_json::json!(arb_str(&mut u, 16)),
                        );
                    }
                }
            } else {
                op.insert("kind".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                op.insert("body".to_string(), serde_json::json!(arb_str(&mut u, 64)));
                op.insert("source_id".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                op.insert(
                    "artifact_revision_id".to_string(),
                    serde_json::json!(arb_str(&mut u, 24)),
                );
                op.insert("source_version_id".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                if op_name == "put_derived_node" || op_name == "put_derived_edge" {
                    op.insert(
                        "source_revision_id".to_string(),
                        serde_json::json!(arb_str(&mut u, 24)),
                    );
                    op.insert(
                        "canonical_source_hash".to_string(),
                        serde_json::json!(arb_str(&mut u, 70)),
                    );
                    if u.arbitrary().unwrap_or(false) {
                        op.insert(
                            "locator".to_string(),
                            serde_json::json!({
                                "type": if u.arbitrary().unwrap_or(true) { "utf8_bytes" } else { "whole_body" },
                                "start_inclusive": u.arbitrary::<u64>().unwrap_or(0),
                                "end_exclusive": u.arbitrary::<u64>().unwrap_or(0),
                            }),
                        );
                    }
                }
                if op_name == "put_derived_edge" {
                    op.insert("from".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                    op.insert("to".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                }
                if op_name == "put_latest_state" {
                    op.clear();
                    op.insert("op".to_string(), serde_json::json!("put_latest_state"));
                    if inject_scope {
                        op.insert("scope".to_string(), serde_json::json!("spoof"));
                    }
                    if inject_forbidden {
                        op.insert(forbidden_key.to_string(), serde_json::json!(true));
                    }
                    op.insert("collection".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                    op.insert("record_key".to_string(), serde_json::json!(arb_str(&mut u, 24)));
                    op.insert("payload_json".to_string(), serde_json::json!(arb_str(&mut u, 64)));
                }
            }

            let payload = serde_json::json!({
                "operation_id": arb_str(&mut u, 32),
                "expected_write_boundary": u.arbitrary::<Option<u64>>().unwrap_or(None),
                "operations": [serde_json::Value::Object(op)],
            })
            .to_string();
            let res = parse_tool_arguments_for_fuzz("actuate", &payload);
            if inject_scope || inject_forbidden || op_name == "recover" || bad_require_embedded {
                assert!(
                    res.is_err(),
                    "anti-spoof scope / forbidden bulk flag / forbidden op / non-bool require_embedded must always be refused"
                );
            }
        }
        3 => {
            // Structured 0.8.37–0.8.40 SearchArgs, FetchArgs, and ExpandArgs wire fields,
            // including `include_properties` strict bool enforcement (null is invalid).
            let mut obj = serde_json::Map::new();
            if u.arbitrary().unwrap_or(false) {
                obj.insert("store".to_string(), serde_json::json!(arb_str(&mut u, 32)));
            }
            let mut null_include_props = false;
            match u.int_in_range(0..=4).unwrap_or(0) {
                0 => {}
                1 => {
                    obj.insert("include_properties".to_string(), serde_json::json!(true));
                }
                2 => {
                    obj.insert("include_properties".to_string(), serde_json::json!(false));
                }
                3 => {
                    null_include_props = true;
                    obj.insert("include_properties".to_string(), serde_json::Value::Null);
                }
                _ => {
                    null_include_props = true;
                    obj.insert(
                        "include_properties".to_string(),
                        serde_json::json!(arb_str(&mut u, 16)),
                    );
                }
            }

            let submode = u.int_in_range(0..=2).unwrap_or(0);
            let tool_name = match submode {
                0 => {
                    obj.insert("query".to_string(), serde_json::json!(arb_str(&mut u, 128)));
                    if let Some(lim) = u.arbitrary::<Option<u64>>().unwrap_or(None) {
                        obj.insert("limit".to_string(), serde_json::json!(lim));
                    }
                    if let Some(mt) = u.arbitrary::<Option<u64>>().unwrap_or(None) {
                        obj.insert("max_tokens".to_string(), serde_json::json!(mt));
                    }
                    obj.insert(
                        "include_superseded".to_string(),
                        serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                    );
                    obj.insert(
                        "include_inactive".to_string(),
                        serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                    );
                    obj.insert(
                        "freeze".to_string(),
                        serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                    );
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "frozen_context".to_string(),
                            serde_json::json!(arb_str(&mut u, 64)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "continuation".to_string(),
                            serde_json::json!(arb_str(&mut u, 64)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "attributes".to_string(),
                            serde_json::json!({ arb_str(&mut u, 16): arb_str(&mut u, 24) }),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "collapse".to_string(),
                            serde_json::json!({
                                "collapse_by": arb_str(&mut u, 24),
                                "max_per_group": u.arbitrary::<u32>().unwrap_or(1),
                            }),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        let dim = u.int_in_range(0..=8u32).unwrap_or(2);
                        let vals: Vec<f64> =
                            (0..dim.min(4)).map(|_| u.arbitrary::<f64>().unwrap_or(0.5)).collect();
                        obj.insert(
                            "query_vector".to_string(),
                            serde_json::json!({
                                "profile": if u.arbitrary().unwrap_or(true) { serde_json::json!("default") } else { serde_json::json!(arb_str(&mut u, 16)) },
                                "embedder_name": arb_str(&mut u, 24),
                                "embedder_revision": arb_str(&mut u, 24),
                                "dimension": dim,
                                "representation": if u.arbitrary().unwrap_or(true) { serde_json::json!("uncentered_normalized_f32") } else { serde_json::json!(arb_str(&mut u, 24)) },
                                "values": vals,
                            }),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "ce_observations".to_string(),
                            serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "ce_windows".to_string(),
                            serde_json::json!({
                                "max_windows": u.arbitrary::<u32>().unwrap_or(1),
                                "max_total_pairs": u.arbitrary::<u32>().unwrap_or(10),
                            }),
                        );
                    }
                    "search"
                }
                1 => {
                    // Structured FetchArgs with `include_properties`, refs, evidence_refs, graph_evidence_refs.
                    let ref_count = u.int_in_range(0..=3).unwrap_or(1);
                    let refs: Vec<String> = (0..ref_count)
                        .map(|_| {
                            if u.arbitrary().unwrap_or(true) {
                                format!("l:{}", arb_str(&mut u, 24))
                            } else {
                                arb_str(&mut u, 24)
                            }
                        })
                        .collect();
                    obj.insert("refs".to_string(), serde_json::json!(refs));
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "frozen_context".to_string(),
                            serde_json::json!(arb_str(&mut u, 64)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "evidence_refs".to_string(),
                            serde_json::json!([arb_str(&mut u, 48)]),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "graph_evidence_refs".to_string(),
                            serde_json::json!([arb_str(&mut u, 48)]),
                        );
                    }
                    if let Some(mt) = u.arbitrary::<Option<u64>>().unwrap_or(None) {
                        obj.insert("max_tokens".to_string(), serde_json::json!(mt));
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "include_superseded".to_string(),
                            serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "include_inactive".to_string(),
                            serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "hints".to_string(),
                            serde_json::json!(u.arbitrary::<bool>().unwrap_or(true)),
                        );
                    }
                    "fetch"
                }
                _ => {
                    // Structured ExpandArgs with `include_properties`, direction, max_depth, predicates, cursor.
                    let ref_count = u.int_in_range(0..=3).unwrap_or(1);
                    let refs: Vec<String> =
                        (0..ref_count).map(|_| format!("l:{}", arb_str(&mut u, 24))).collect();
                    obj.insert("refs".to_string(), serde_json::json!(refs));
                    if u.arbitrary().unwrap_or(false) {
                        let dir = match u.int_in_range(0..=3).unwrap_or(0) {
                            0 => "out",
                            1 => "in",
                            2 => "both",
                            _ => "invalid_dir",
                        };
                        obj.insert("direction".to_string(), serde_json::json!(dir));
                    }
                    if let Some(md) = u.arbitrary::<Option<u64>>().unwrap_or(None) {
                        obj.insert("max_depth".to_string(), serde_json::json!(md));
                    }
                    if let Some(lim) = u.arbitrary::<Option<u64>>().unwrap_or(None) {
                        obj.insert("limit".to_string(), serde_json::json!(lim));
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "edge_kinds".to_string(),
                            serde_json::json!([arb_str(&mut u, 24)]),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "target_kinds".to_string(),
                            serde_json::json!([arb_str(&mut u, 24)]),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "edge_predicates".to_string(),
                            serde_json::json!([{
                                "key": arb_str(&mut u, 16),
                                "op": "eq",
                                "value": arb_str(&mut u, 16),
                            }]),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "target_predicates".to_string(),
                            serde_json::json!([{
                                "key": arb_str(&mut u, 16),
                                "op": "eq",
                                "value": u.arbitrary::<i64>().unwrap_or(1),
                            }]),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "frozen_context".to_string(),
                            serde_json::json!(arb_str(&mut u, 64)),
                        );
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert("cursor".to_string(), serde_json::json!(arb_str(&mut u, 64)));
                    }
                    if u.arbitrary().unwrap_or(false) {
                        obj.insert(
                            "include_evidence_refs".to_string(),
                            serde_json::json!(u.arbitrary::<bool>().unwrap_or(false)),
                        );
                    }
                    if let Some(mt) = u.arbitrary::<Option<u64>>().unwrap_or(None) {
                        obj.insert("max_tokens".to_string(), serde_json::json!(mt));
                    }
                    "expand"
                }
            };

            let payload = serde_json::Value::Object(obj).to_string();
            let res = parse_tool_arguments_for_fuzz(tool_name, &payload);
            if null_include_props {
                assert!(
                    res.is_err(),
                    "non-bool/null include_properties on {tool_name} must fail closed"
                );
            }
        }
        _ => {
            // Mode 4 (Slice 75): Structured raw-JSON fuzzing of MCP's streaming DeserializeSeed
            // `PropertyPredicateArg` parser: duplicate keys (including \uXXXX escapes), recursive
            // `and`/`or` depth up to 4+, `in` cardinality caps, mixed scalar domains, and unknown keys.
            fn build_raw_scalar(u: &mut Unstructured<'_>) -> String {
                match u.int_in_range(0..=6).unwrap_or(0) {
                    0 => serde_json::to_string(&arb_str(u, 16)).unwrap_or_else(|_| "\"\"".into()),
                    1 => u.arbitrary::<i64>().unwrap_or(0).to_string(),
                    2 => format!("{:.3}", u.int_in_range(-1000..=1000).unwrap_or(0) as f64 / 10.0),
                    3 => if u.arbitrary().unwrap_or(true) { "true" } else { "false" }.to_string(),
                    4 => "null".to_string(),
                    5 => "9223372036854775808".to_string(), // i64::MAX + 1 -> visit_u64 fail-closed
                    _ => "[]".to_string(),
                }
            }

            fn build_raw_pred(
                u: &mut Unstructured<'_>,
                depth: usize,
                dup_injected: &mut bool,
            ) -> String {
                if depth >= 4 || u.int_in_range(0..=2).unwrap_or(0) == 0 {
                    let is_in = u.arbitrary().unwrap_or(false);
                    let key_json =
                        serde_json::to_string(&arb_str(u, 12)).unwrap_or_else(|_| "\"k\"".into());
                    let inject_dup = u.arbitrary().unwrap_or(false);
                    if is_in {
                        let count = u.int_in_range(0..=8).unwrap_or(2);
                        let vals: Vec<String> = (0..count).map(|_| build_raw_scalar(u)).collect();
                        if inject_dup {
                            *dup_injected = true;
                            format!(
                                "{{\"key\":{key_json},\"op\":\"in\",\"values\":[{}],\"k\\u0065y\":\"dup\"}}",
                                vals.join(",")
                            )
                        } else {
                            format!(
                                "{{\"key\":{key_json},\"op\":\"in\",\"values\":[{}]}}",
                                vals.join(",")
                            )
                        }
                    } else {
                        let op = match u.int_in_range(0..=6).unwrap_or(0) {
                            0 => "eq",
                            1 => "ne",
                            2 => "lt",
                            3 => "lte",
                            4 => "gt",
                            5 => "gte",
                            _ => "bad_op",
                        };
                        let val = build_raw_scalar(u);
                        if inject_dup {
                            *dup_injected = true;
                            format!(
                                "{{\"key\":{key_json},\"op\":\"{op}\",\"\\u006fp\":\"eq\",\"value\":{val}}}"
                            )
                        } else {
                            format!("{{\"key\":{key_json},\"op\":\"{op}\",\"value\":{val}}}")
                        }
                    }
                } else {
                    let group_op = if u.arbitrary().unwrap_or(true) { "and" } else { "or" };
                    let count = u.int_in_range(0..=4).unwrap_or(2);
                    let children: Vec<String> =
                        (0..count).map(|_| build_raw_pred(u, depth + 1, dup_injected)).collect();
                    let inject_dup = u.arbitrary().unwrap_or(false);
                    if inject_dup {
                        *dup_injected = true;
                        format!(
                            "{{\"op\":\"{group_op}\",\"predicates\":[{}],\"\\u006fp\":\"or\"}}",
                            children.join(",")
                        )
                    } else {
                        format!("{{\"op\":\"{group_op}\",\"predicates\":[{}]}}", children.join(","))
                    }
                }
            }

            let mut dup_injected = false;
            let count = u.int_in_range(0..=4).unwrap_or(1);
            let items: Vec<String> =
                (0..count).map(|_| build_raw_pred(&mut u, 0, &mut dup_injected)).collect();
            let raw_array = format!("[{}]", items.join(","));
            let res = parse_property_predicates_for_fuzz(raw_array.as_bytes());
            if dup_injected {
                assert!(
                    res.is_err(),
                    "escaped/duplicate JSON key in PropertyPredicateArg must fail closed: {raw_array}"
                );
            }
        }
    }
});
