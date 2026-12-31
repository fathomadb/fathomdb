//! Slice 50 (`W50-3`) MCP parity tests (`ADR #116`, `ADR #117`, `ADR #118`):
//! - `actuate` `activate_staged_source` (pre-drain refusal with drain-first remedy,
//!   post-drain / `require_embedded: false` cutover + supersede + replay + strict validation),
//! - opt-in bounded `properties` readback on `search` (standard + grouped + continuation),
//!   `fetch` (`refs` + `evidence_refs` + `graph_evidence_refs` + tight `max_tokens` refusal),
//!   `expand`, all 4 compact text renderers, and `D01` scope nondisclosure,
//! - optional `vector_retention` in MCP `config.rs` & `registry.rs` (`SC-03/05/06/10` +
//!   reopening persisted `ActiveOnly` stores via RO / roots / omitted config).

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;

use common::{text_of, Fixture, Harness};
use fathomdb_mcp::config::{Config, StoreEntry};
use fathomdb_mcp::{Adapter, AdapterError, HostedStorePolicy};
use fathomdb_sdk::{
    Engine, EngineConfig, InitialState, OpenOptions, PreparedWrite, ProjectionRole, ProjectionSpec,
    ProjectionVector, PropertyEntityClass, PropertyMap, PropertyValue, ScopePolicy, SourceId,
    VectorRetentionMode,
};
use serde_json::{json, Value};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn node_with_props(logical_id: &str, kind: &str, body: &str, props: PropertyMap) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.into(),
        body: body.into(),
        source_id: SourceId::new("fixture").unwrap(),
        logical_id: Some(logical_id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props),
    }
}

fn edge_simple(kind: &str, from: &str, to: &str) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.into(),
        from: from.into(),
        to: to.into(),
        source_id: SourceId::new("fixture").unwrap(),
        logical_id: None,
        body: None,
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

// =========================================================================
// 1. `actuate` — `activate_staged_source`
// =========================================================================

#[tokio::test(flavor = "multi_thread")]
async fn s50_actuate_activate_staged_source_pre_drain_refusal_cutover_supersede_and_replay() {
    let fixture = Fixture::new();
    let db = fixture.path("staged.sqlite");

    // Seed scoped store with vector-enrolled `vec_chunk` kind and non-vector `text_chunk` kind.
    {
        let engine = Engine::open(
            &db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "body_vec".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: [ProjectionRole::Searchable].into(),
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["vec_chunk".into()]),
                    }),
                    source: None,
                }],
                &[],
            )
            .unwrap();
        engine.close().unwrap();
    }

    let harness = Harness::start(fixture.config(json!({
        "stores": {"rw": {"path": "staged.sqlite", "allow_writes": true, "scope": "alpha"}},
        "default_store": "rw",
        "idle_timeout_secs": 0
    })))
    .await;

    // 1. Write Active v1 canonical parent + derived chunk via MCP `actuate`.
    let v1_body = "parent v1 alpha river guide";
    let v1_hash = sha256_hex(v1_body.as_bytes());
    let commit_v1 = harness
        .ok(
            "actuate",
            json!({
                "operation_id": "op-v1-seed",
                "operations": [
                    {
                        "op": "put_canonical_node",
                        "kind": "document",
                        "body": v1_body,
                        "source_id": "src:v1",
                        "logical_id": "l:doc:v1",
                        "state": "active",
                        "artifact_revision_id": "rev:doc:v1",
                        "source_version_id": "sv:1"
                    },
                    {
                        "op": "put_derived_node",
                        "kind": "vec_chunk",
                        "body": "v1 chunk alpha detail",
                        "source_id": "src:v1",
                        "logical_id": "l:chunk:v1:0",
                        "state": "active",
                        "artifact_revision_id": "rev:chunk:v1:0",
                        "source_version_id": "sv:1",
                        "source_revision_id": "rev:doc:v1",
                        "canonical_source_hash": v1_hash
                    },
                    {
                        "op": "register_source_dependency",
                        "dependency_id": "dep:v1:0",
                        "source_revision_id": "rev:doc:v1",
                        "derived_revision_id": "rev:chunk:v1:0"
                    }
                ]
            }),
        )
        .await;
    assert!(
        matches!(commit_v1["outcome"].as_str(), Some("committed" | "committed_closure_pending")),
        "{commit_v1}"
    );

    // 2. Stage v2 across multiple batches as `pending` with a vector-enrolled `vec_chunk`.
    let v2_body = "parent v2 beta canyon replacement";
    let v2_hash = sha256_hex(v2_body.as_bytes());
    harness
        .ok(
            "actuate",
            json!({
                "operation_id": "op-v2-stage-parent",
                "operations": [{
                    "op": "put_canonical_node",
                    "kind": "document",
                    "body": v2_body,
                    "source_id": "src:v2",
                    "logical_id": "l:doc:v2",
                    "state": "pending",
                    "artifact_revision_id": "rev:doc:v2",
                    "source_version_id": "sv:2"
                }]
            }),
        )
        .await;
    harness
        .ok(
            "actuate",
            json!({
                "operation_id": "op-v2-stage-chunk",
                "operations": [
                    {
                        "op": "put_derived_node",
                        "kind": "vec_chunk",
                        "body": "v2 chunk beta canyon detail",
                        "source_id": "src:v2",
                        "logical_id": "l:chunk:v2:0",
                        "state": "pending",
                        "artifact_revision_id": "rev:chunk:v2:0",
                        "source_version_id": "sv:2",
                        "source_revision_id": "rev:doc:v2",
                        "canonical_source_hash": v2_hash
                    },
                    {
                        "op": "register_source_dependency",
                        "dependency_id": "dep:v2:0",
                        "source_revision_id": "rev:doc:v2",
                        "derived_revision_id": "rev:chunk:v2:0"
                    }
                ]
            }),
        )
        .await;

    // Staged Pending rows must be invisible before cutover.
    let pre_search = harness.ok("search", json!({"query": "canyon"})).await;
    assert_eq!(pre_search["results"].as_array().unwrap().len(), 0, "{pre_search}");
    let pre_fetch = harness.ok("fetch", json!({"refs": ["l:doc:v2", "l:chunk:v2:0"]})).await;
    assert_eq!(pre_fetch["items"][0]["error"]["class"], "not_found");
    assert_eq!(pre_fetch["items"][1]["error"]["class"], "not_found");

    // 3. Pre-drain cutover with default (omitted -> true) AND explicit `require_embedded: true`
    //    must refuse with `conflict`/`lifecycle_conflict` and explicit drain-first remedy.
    for (op_id, op_payload) in [
        (
            "op-v2-activate-default",
            json!({
                "op": "activate_staged_source",
                "staged_logical_id": "l:doc:v2",
                "expected_staged_revision_id": "rev:doc:v2",
                "supersede_logical_id": "l:doc:v1",
                "expected_superseded_revision_id": "rev:doc:v1"
            }),
        ),
        (
            "op-v2-activate-explicit-true",
            json!({
                "op": "activate_staged_source",
                "staged_logical_id": "doc:v2",
                "expected_staged_revision_id": "rev:doc:v2",
                "supersede_logical_id": "doc:v1",
                "expected_superseded_revision_id": "rev:doc:v1",
                "require_embedded": true
            }),
        ),
    ] {
        let err = harness
            .err(
                "actuate",
                json!({
                    "operation_id": op_id,
                    "operations": [op_payload]
                }),
            )
            .await;
        assert_eq!(err["class"], "conflict", "{op_id}: {err}");
        assert_eq!(err["code"], "lifecycle_conflict", "{op_id}: {err}");
        let remedy = err["remedy"].as_str().unwrap();
        assert!(
            remedy.contains("require_embedded: false") && remedy.to_ascii_lowercase().contains("embed"),
            "expected drain-first remedy mentioning embedding and require_embedded: false, got: {remedy}"
        );
    }

    // 4. Cutover with `require_embedded: false` commits atomically, superseding v1.
    let cutover_req = json!({
        "operation_id": "op-v2-activate-false",
        "operations": [{
            "op": "activate_staged_source",
            "staged_logical_id": "l:doc:v2",
            "expected_staged_revision_id": "rev:doc:v2",
            "supersede_logical_id": "l:doc:v1",
            "expected_superseded_revision_id": "rev:doc:v1",
            "reason": "mcp-cutover-v2",
            "require_embedded": false
        }]
    });
    let cutover = harness.ok("actuate", cutover_req.clone()).await;
    assert!(
        matches!(cutover["outcome"].as_str(), Some("committed" | "committed_closure_pending")),
        "{cutover}"
    );
    assert_eq!(cutover["affected_revision_ids"], json!(["rev:doc:v2", "rev:doc:v1"]));

    // 5. Idempotent replay returns identical receipt.
    let replay = harness.ok("actuate", cutover_req).await;
    assert_eq!(replay["request_sha256"], cutover["request_sha256"]);
    assert_eq!(replay["resulting_write_boundary"], cutover["resulting_write_boundary"]);
    assert_eq!(replay["affected_revision_ids"], cutover["affected_revision_ids"]);

    // 6. Post-cutover visibility: v2 parent & chunk active; v1 parent superseded.
    let post_fetch =
        harness.ok("fetch", json!({"refs": ["l:doc:v2", "l:chunk:v2:0", "l:doc:v1"]})).await;
    assert_eq!(post_fetch["items"][0]["record"]["body"], v2_body);
    assert_eq!(post_fetch["items"][1]["record"]["body"], "v2 chunk beta canyon detail");
    assert_eq!(post_fetch["items"][2]["error"]["class"], "not_found");
    let v1_hist =
        harness.ok("fetch", json!({"refs": ["l:doc:v1"], "include_superseded": true})).await;
    assert_eq!(v1_hist["items"][0]["record"]["body"], v1_body);

    // 7. Non-vector-enrolled staged source activates cleanly with omitted `require_embedded` (default true).
    let v3_body = "parent v3 gamma plateau";
    let v3_hash = sha256_hex(v3_body.as_bytes());
    harness
        .ok(
            "actuate",
            json!({
                "operation_id": "op-v3-stage",
                "operations": [
                    {
                        "op": "put_canonical_node",
                        "kind": "document",
                        "body": v3_body,
                        "source_id": "src:v3",
                        "logical_id": "doc:v3",
                        "state": "pending",
                        "artifact_revision_id": "rev:doc:v3",
                        "source_version_id": "sv:3"
                    },
                    {
                        "op": "put_derived_node",
                        "kind": "text_chunk",
                        "body": "v3 text-only chunk plateau",
                        "source_id": "src:v3",
                        "logical_id": "chunk:v3:0",
                        "state": "pending",
                        "artifact_revision_id": "rev:chunk:v3:0",
                        "source_version_id": "sv:3",
                        "source_revision_id": "rev:doc:v3",
                        "canonical_source_hash": v3_hash
                    },
                    {
                        "op": "register_source_dependency",
                        "dependency_id": "dep:v3:0",
                        "source_revision_id": "rev:doc:v3",
                        "derived_revision_id": "rev:chunk:v3:0"
                    }
                ]
            }),
        )
        .await;
    let cutover_v3 = harness
        .ok(
            "actuate",
            json!({
                "operation_id": "op-v3-activate-default-true",
                "operations": [{
                    "op": "activate_staged_source",
                    "staged_logical_id": "doc:v3",
                    "expected_staged_revision_id": "rev:doc:v3",
                    "supersede_logical_id": "doc:v2",
                    "expected_superseded_revision_id": "rev:doc:v2"
                }]
            }),
        )
        .await;
    assert_eq!(cutover_v3["affected_revision_ids"], json!(["rev:doc:v3", "rev:doc:v2"]));
    let post_v3 = harness.ok("fetch", json!({"refs": ["l:doc:v3", "l:chunk:v3:0"]})).await;
    assert_eq!(post_v3["items"][0]["record"]["body"], v3_body);
    assert_eq!(post_v3["items"][1]["record"]["body"], "v3 text-only chunk plateau");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s50_actuate_activate_staged_source_validation_and_schema() {
    let fixture = Fixture::new();
    fixture.scoped_store("val.sqlite", "alpha", vec![]);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"rw": {"path": "val.sqlite", "allow_writes": true, "scope": "alpha"}},
        "default_store": "rw"
    })))
    .await;

    // Draft 2020-12 inputSchema check for `activate_staged_source`.
    let tools = serde_json::to_value(harness.tools().await).unwrap();
    let actuate_tool = tools.as_array().unwrap().iter().find(|t| t["name"] == "actuate").unwrap();
    let schema = jsonschema::JSONSchema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .compile(&actuate_tool["inputSchema"])
        .expect("actuate inputSchema compiles");
    assert!(schema.is_valid(&json!({
        "operation_id": "op-schema-ok",
        "operations": [{
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2",
            "require_embedded": false
        }]
    })));
    assert!(schema.is_valid(&json!({
        "operation_id": "op-schema-omitted",
        "operations": [{
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2"
        }]
    })));
    assert!(
        !schema.is_valid(&json!({
            "operation_id": "op-schema-null",
            "operations": [{
                "op": "activate_staged_source",
                "staged_logical_id": "doc:v2",
                "expected_staged_revision_id": "rev:v2",
                "require_embedded": null
            }]
        })),
        "inputSchema must reject null require_embedded"
    );

    // Runtime validation checks: explicit null, non-bool, unpaired supersede, unknown key.
    for (idx, bad_op) in [
        json!({
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2",
            "require_embedded": null
        }),
        json!({
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2",
            "require_embedded": 1
        }),
        json!({
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2",
            "supersede_logical_id": "doc:v1"
        }),
        json!({
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2",
            "expected_superseded_revision_id": "rev:v1"
        }),
        json!({
            "op": "activate_staged_source",
            "staged_logical_id": "doc:v2",
            "expected_staged_revision_id": "rev:v2",
            "bogus": true
        }),
    ]
    .into_iter()
    .enumerate()
    {
        let err = harness
            .err(
                "actuate",
                json!({"operation_id": format!("op-bad-{idx}"), "operations": [bad_op]}),
            )
            .await;
        assert_eq!(err["class"], "invalid_request", "case {idx}: {err}");
        assert_eq!(err["code"], "bad_argument", "case {idx}: {err}");
    }

    // Scope anti-spoof & forbidden op keys.
    let spoof = harness
        .err(
            "actuate",
            json!({
                "operation_id": "op-spoof",
                "operations": [{
                    "op": "activate_staged_source",
                    "staged_logical_id": "doc:v2",
                    "expected_staged_revision_id": "rev:v2",
                    "scope": "beta"
                }]
            }),
        )
        .await;
    assert_eq!(spoof["code"], "scope_violation", "{spoof}");

    let forbidden = harness
        .err(
            "actuate",
            json!({
                "operation_id": "op-forbid",
                "operations": [{
                    "op": "activate_staged_source",
                    "staged_logical_id": "doc:v2",
                    "expected_staged_revision_id": "rev:v2",
                    "bulk": true
                }]
            }),
        )
        .await;
    assert_eq!(forbidden["code"], "forbidden_operation", "{forbidden}");

    harness.shutdown().await;
}

// =========================================================================
// 2. Opt-in bounded `properties` readback on `search`, `fetch`, `expand`
// =========================================================================

#[tokio::test(flavor = "multi_thread")]
async fn s50_include_properties_search_grouped_continuation_and_bounds() {
    let fixture = Fixture::new();
    let db = fixture.path("props.sqlite");

    let mut small_props = PropertyMap::new();
    small_props.insert("doc_id".into(), PropertyValue::String("grp-1".into()));
    small_props.insert("active".into(), PropertyValue::Bool(true));
    small_props.insert("rank".into(), PropertyValue::Int(7));
    small_props.insert("ratio".into(), PropertyValue::Float(1.5));

    // >512 B multibyte UTF-8 string ('a' + 140 * '😀' = 561 B -> truncates cleanly at 509 B).
    let mut long_str_props = PropertyMap::new();
    long_str_props.insert("doc_id".into(), PropertyValue::String("grp-2".into()));
    long_str_props.insert("bio".into(), PropertyValue::String(format!("a{}", "😀".repeat(140))));

    // 40 keys (> 32 key cap).
    let mut many_keys_props = PropertyMap::new();
    many_keys_props.insert("doc_id".into(), PropertyValue::String("grp-3".into()));
    for i in 0..40 {
        many_keys_props.insert(format!("k{i:02}"), PropertyValue::Int(i));
    }

    // First key alone > 4,096 B after JSON escaping (key of 450 '\x01' -> 2702 B, value of 300 '\x01' -> 1802 B; total > 4500 B).
    let mut first_key_huge = PropertyMap::new();
    first_key_huge
        .insert(format!("\x01{}", "\x01".repeat(449)), PropertyValue::String("\x01".repeat(300)));
    first_key_huge.insert("doc_id".into(), PropertyValue::String("grp-4".into()));

    {
        let engine = Engine::open(&db, OpenOptions::default()).unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "doc_id".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: [ProjectionRole::Filterable].into(),
                    fts: None,
                    vector: None,
                    source: None,
                }],
                &[],
            )
            .unwrap();
        engine
            .write(&[
                node_with_props("n:small", "note", "propneedle small", small_props),
                node_with_props("n:utf8", "note", "propneedle utf8", long_str_props),
                node_with_props("n:many", "note", "propneedle many", many_keys_props),
                node_with_props("n:huge", "note", "propneedle huge", first_key_huge),
                PreparedWrite::Node {
                    kind: "note".into(),
                    body: "propneedle empty".into(),
                    source_id: SourceId::new("fixture").unwrap(),
                    logical_id: Some("n:empty".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
            ])
            .unwrap();
        engine.close().unwrap();
    }

    for format in ["structured", "text"] {
        let harness = Harness::start(fixture.config(json!({
            "stores": {"a": {"path": "props.sqlite"}},
            "default_store": "a",
            "hints": false,
            "result_format": format
        })))
        .await;

        // Default omitted vs explicit false produce identical output with zero properties bytes.
        let def_res =
            harness.call("search", json!({"query": "propneedle", "as_of": 1_900_000_000})).await;
        assert_ne!(def_res.is_error, Some(true), "{}", text_of(&def_res));
        let false_res = harness
            .call(
                "search",
                json!({"query": "propneedle", "as_of": 1_900_000_000, "include_properties": false}),
            )
            .await;
        assert_ne!(false_res.is_error, Some(true));
        assert_eq!(text_of(&def_res), text_of(&false_res), "{format}: false must equal omitted");
        assert!(!text_of(&def_res).contains("props="), "{format}: omitted must emit zero props");
        assert!(
            !text_of(&def_res).contains("properties"),
            "{format}: omitted must emit zero properties"
        );

        // Null rejected on search/fetch/expand and inputSchema.
        for (tool, bad_args) in [
            ("search", json!({"query": "propneedle", "include_properties": null})),
            ("fetch", json!({"refs": ["l:n:small"], "include_properties": null})),
            ("expand", json!({"refs": ["l:n:small"], "include_properties": null})),
        ] {
            let err_res = harness.call(tool, bad_args).await;
            assert_eq!(err_res.is_error, Some(true), "{format} {tool}: null must fail");
            assert!(text_of(&err_res).contains("bad_argument"), "{}", text_of(&err_res));
        }

        // Standard search with include_properties: true.
        let opt_res = harness
            .call(
                "search",
                json!({"query": "propneedle", "as_of": 1_900_000_000, "include_properties": true}),
            )
            .await;
        assert_ne!(opt_res.is_error, Some(true), "{}", text_of(&opt_res));
        if format == "structured" {
            let body = opt_res.structured_content.as_ref().unwrap();
            let by_ref: BTreeMap<&str, &Value> = body["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| (h["ref"].as_str().unwrap(), h))
                .collect();

            // Small record: all 4 typed properties, no properties_cut.
            let h_small = by_ref["l:n:small"];
            assert_eq!(
                h_small["properties"],
                json!({"active": true, "doc_id": "grp-1", "rank": 7, "ratio": 1.5})
            );
            assert!(h_small.get("properties_cut").is_none(), "{h_small}");

            // UTF-8 multibyte string truncated cleanly <= 512 B with properties_cut: true.
            let h_utf8 = by_ref["l:n:utf8"];
            let bio = h_utf8["properties"]["bio"].as_str().unwrap();
            assert!(bio.len() <= 512, "bio bytes {} > 512", bio.len());
            assert_eq!(bio.len(), 509, "expected 'a' + 127 * 4-byte emoji = 509 B");
            assert_eq!(h_utf8["properties_cut"], json!(true));

            // >32 keys capped at 32 keys with properties_cut: true.
            let h_many = by_ref["l:n:many"];
            let many_obj = h_many["properties"].as_object().unwrap();
            assert_eq!(many_obj.len(), 32);
            assert_eq!(h_many["properties_cut"], json!(true));

            // First key alone > 4096 B -> properties absent, properties_cut: true.
            let h_huge = by_ref["l:n:huge"];
            assert!(
                h_huge.get("properties").is_none(),
                "first-key oversize must omit properties: {h_huge}"
            );
            assert_eq!(h_huge["properties_cut"], json!(true));

            // Empty properties record -> neither field present.
            let h_empty = by_ref["l:n:empty"];
            assert!(h_empty.get("properties").is_none());
            assert!(h_empty.get("properties_cut").is_none());
        } else {
            let t = text_of(&opt_res);
            assert!(
                t.contains(r#"props={"active":true,"doc_id":"grp-1","rank":7,"ratio":1.5}"#),
                "compact search must render props JSON: {t}"
            );
            assert!(t.contains(" props_cut | "), "compact search must render props_cut: {t}");
        }

        // Standard continuation preserves include_properties: true and rejects override in only_paging.
        let p1 = harness
            .call(
                "search",
                json!({
                    "query": "propneedle",
                    "limit": 2,
                    "as_of": 1_900_000_000,
                    "include_properties": true
                }),
            )
            .await;
        assert_ne!(p1.is_error, Some(true));
        let cont = if format == "structured" {
            p1.structured_content.as_ref().unwrap()["continuation"].as_str().unwrap().to_string()
        } else {
            text_of(&p1)
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .find_map(|w| w.strip_prefix("continuation="))
                .unwrap()
                .to_string()
        };
        // Reject `include_properties` on continuation (both bool and null).
        for val in [json!(false), json!(true), Value::Null] {
            let bad = harness
                .call("search", json!({"continuation": &cont, "include_properties": val}))
                .await;
            assert_eq!(
                bad.is_error,
                Some(true),
                "{format}: continuation with include_properties={val} must fail"
            );
            assert!(text_of(&bad).contains("bad_argument"));
        }
        // Page 2 without passing include_properties inherits include_properties=true!
        let p2 = harness.call("search", json!({"continuation": &cont})).await;
        assert_ne!(p2.is_error, Some(true), "{}", text_of(&p2));
        if format == "structured" {
            let results = p2.structured_content.as_ref().unwrap()["results"].as_array().unwrap();
            assert!(!results.is_empty());
            assert!(
                results
                    .iter()
                    .any(|h| h.get("properties").is_some() || h.get("properties_cut").is_some()),
                "page 2 must preserve include_properties=true: {results:?}"
            );
        } else {
            let t2 = text_of(&p2);
            assert!(
                t2.contains("props=") || t2.contains("props_cut"),
                "compact page 2 must preserve include_properties=true: {t2}"
            );
        }

        // Grouped search (`collapse`) + continuation preserves include_properties=true and renders compact text.
        let gp_default = harness
            .call(
                "search",
                json!({
                    "query": "propneedle",
                    "limit": 2,
                    "as_of": 1_900_000_000,
                    "collapse": {"collapse_by": "doc_id", "max_per_group": 1}
                }),
            )
            .await;
        assert_ne!(gp_default.is_error, Some(true));
        assert!(!text_of(&gp_default).contains("props="));

        let gp1 = harness
            .call(
                "search",
                json!({
                    "query": "propneedle",
                    "limit": 2,
                    "as_of": 1_900_000_000,
                    "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                    "include_properties": true
                }),
            )
            .await;
        assert_ne!(gp1.is_error, Some(true), "{}", text_of(&gp1));
        let gcont = if format == "structured" {
            let body = gp1.structured_content.as_ref().unwrap();
            assert!(
                body["results"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|h| h.get("properties").is_some() || h.get("properties_cut").is_some()),
                "grouped page 1 must emit properties: {body}"
            );
            body["continuation"].as_str().unwrap().to_string()
        } else {
            let t = text_of(&gp1);
            assert!(t.contains("props=") || t.contains("props_cut"), "grouped compact page 1: {t}");
            t.lines()
                .next()
                .unwrap()
                .split_whitespace()
                .find_map(|w| w.strip_prefix("continuation="))
                .unwrap()
                .to_string()
        };
        let gp2 = harness.call("search", json!({"continuation": &gcont})).await;
        assert_ne!(gp2.is_error, Some(true), "{}", text_of(&gp2));
        if format == "structured" {
            let body = gp2.structured_content.as_ref().unwrap();
            assert!(
                body["results"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|h| h.get("properties").is_some() || h.get("properties_cut").is_some()),
                "grouped page 2 must preserve include_properties=true: {body}"
            );
        } else {
            let t = text_of(&gp2);
            assert!(t.contains("props=") || t.contains("props_cut"), "grouped compact page 2: {t}");
        }

        harness.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn s50_include_properties_fetch_evidence_expand_budget_and_d01() {
    let fixture = Fixture::new();
    let db = fixture.path("d01_props.sqlite");

    // Seed scope "alpha" with a provenanced parent + derived node + edge, and scope "beta" with secret props.
    {
        let eng_a = Engine::open(
            &db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap();
        let mut hub_props = PropertyMap::new();
        hub_props.insert("role".into(), PropertyValue::String("hub".into()));
        let mut leaf_props = PropertyMap::new();
        leaf_props.insert("tier".into(), PropertyValue::String("gold".into()));
        leaf_props.insert("weight".into(), PropertyValue::Int(42));
        let mut big_props = PropertyMap::new();
        for i in 0..8 {
            big_props.insert(format!("p{i}"), PropertyValue::String("x".repeat(400)));
        }

        let parent_body = "alpha canonical source body";
        let parent_hash = sha256_hex(parent_body.as_bytes());
        eng_a
            .write(&[
                PreparedWrite::ProvenancedNode(fathomdb_sdk::ProvenancedNodeV1 {
                    kind: "document".into(),
                    body: parent_body.into(),
                    source_id: SourceId::new("src:a").unwrap(),
                    logical_id: Some("a:hub".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(hub_props),
                    provenance: fathomdb_sdk::WriteProvenanceV1::canonical(
                        fathomdb_sdk::ArtifactRevisionId::new("rev:a:hub").unwrap(),
                        fathomdb_sdk::SourceVersionId::new("sv:a").unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedNode(fathomdb_sdk::ProvenancedNodeV1 {
                    kind: "note".into(),
                    body: "alpha leaf river".into(),
                    source_id: SourceId::new("src:a").unwrap(),
                    logical_id: Some("a:leaf".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(leaf_props),
                    provenance: fathomdb_sdk::WriteProvenanceV1::derived(
                        fathomdb_sdk::ArtifactRevisionId::new("rev:a:leaf").unwrap(),
                        fathomdb_sdk::SourceVersionId::new("sv:a").unwrap(),
                        fathomdb_sdk::SourceRevisionId::new("rev:a:hub").unwrap(),
                        fathomdb_sdk::SourceLocator::whole_body(),
                        fathomdb_sdk::CanonicalHash::sha256(parent_hash.clone()).unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedEdge(fathomdb_sdk::ProvenancedEdgeV1 {
                    kind: "link".into(),
                    from: "a:hub".into(),
                    to: "a:leaf".into(),
                    source_id: SourceId::new("src:a").unwrap(),
                    logical_id: None,
                    body: None,
                    t_valid: None,
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: fathomdb_sdk::WriteProvenanceV1::derived(
                        fathomdb_sdk::ArtifactRevisionId::new("rev:a:edge").unwrap(),
                        fathomdb_sdk::SourceVersionId::new("sv:a").unwrap(),
                        fathomdb_sdk::SourceRevisionId::new("rev:a:hub").unwrap(),
                        fathomdb_sdk::SourceLocator::whole_body(),
                        fathomdb_sdk::CanonicalHash::sha256(parent_hash).unwrap(),
                    ),
                }),
                node_with_props("a:big1", "note", "b1", big_props.clone()),
                node_with_props("a:big2", "note", "b2", big_props),
            ])
            .unwrap();
        eng_a.close().unwrap();

        let eng_b = Engine::open(
            &db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("beta")),
        )
        .unwrap();
        let mut secret_props = PropertyMap::new();
        secret_props.insert("secret".into(), PropertyValue::String("BETA-TOP-SECRET-PROP".into()));
        eng_b
            .write(&[
                node_with_props("b:secret", "note", "alpha leaf river secret", secret_props),
                edge_simple("link", "b:secret", "b:secret"),
            ])
            .unwrap();
        eng_b.close().unwrap();
    }

    // Structured harness scoped to "alpha"
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "d01_props.sqlite", "scope": "alpha"}},
        "default_store": "a",
        "hints": false
    })))
    .await;

    // 1. fetch(refs) default omits properties; include_properties: true returns them.
    let f_off = harness.ok("fetch", json!({"refs": ["l:a:leaf"]})).await;
    assert!(f_off["items"][0]["record"].get("properties").is_none());
    let f_on = harness.ok("fetch", json!({"refs": ["l:a:leaf"], "include_properties": true})).await;
    assert_eq!(f_on["items"][0]["record"]["properties"], json!({"tier": "gold", "weight": 42}));
    assert!(f_on["items"][0]["record"].get("properties_cut").is_none());

    // 2. fetch(evidence_refs) populates properties from ResolvedEvidenceV1; graph_evidence_refs leaves None.
    let frozen_search = harness
        .ok("search", json!({"query": "river", "freeze": true, "include_properties": true}))
        .await;
    let frozen_ctx = frozen_search["frozen_context"].as_str().unwrap();
    let ev_ref = frozen_search["results"][0]["evidence_ref"].as_str().unwrap();
    let ev_fetch_on = harness
        .ok(
            "fetch",
            json!({
                "frozen_context": frozen_ctx,
                "evidence_refs": [ev_ref],
                "include_properties": true
            }),
        )
        .await;
    assert_eq!(
        ev_fetch_on["items"][0]["record"]["properties"],
        json!({"tier": "gold", "weight": 42}),
        "{ev_fetch_on}"
    );
    let ev_fetch_off = harness
        .ok(
            "fetch",
            json!({
                "frozen_context": frozen_ctx,
                "evidence_refs": [ev_ref]
            }),
        )
        .await;
    assert!(ev_fetch_off["items"][0]["record"].get("properties").is_none());

    // expand with include_evidence_refs + include_properties
    let exp_off = harness.ok("expand", json!({"refs": ["l:a:hub"]})).await;
    assert!(exp_off["targets"][0].get("properties").is_none());
    let exp_on = harness
        .ok(
            "expand",
            json!({
                "refs": ["l:a:hub"],
                "include_evidence_refs": true,
                "include_properties": true
            }),
        )
        .await;
    assert_eq!(exp_on["targets"][0]["properties"], json!({"tier": "gold", "weight": 42}));
    let exp_frozen = exp_on["frozen_context"].as_str().unwrap();
    let graph_ev_ref = exp_on["targets"][0]["graph_evidence_ref"].as_str().unwrap();
    let graph_ev_fetch = harness
        .ok(
            "fetch",
            json!({
                "frozen_context": exp_frozen,
                "graph_evidence_refs": [graph_ev_ref],
                "include_properties": true
            }),
        )
        .await;
    assert!(
        graph_ev_fetch["items"][0]["record"].get("properties").is_none(),
        "graph_evidence_refs carries no properties: {graph_ev_fetch}"
    );
    assert!(graph_ev_fetch["items"][0]["record"].get("properties_cut").is_none());

    // 3. Tight max_tokens refusal on fetch when properties overhead alone exceeds max_tokens=256.
    let tight_err = harness
        .err(
            "fetch",
            json!({
                "refs": ["l:a:big1", "l:a:big2"],
                "include_properties": true,
                "max_tokens": 256
            }),
        )
        .await;
    assert_eq!(tight_err["class"], "invalid_request", "{tight_err}");
    assert_eq!(tight_err["code"], "bad_argument", "{tight_err}");

    // 4. D01 scope nondisclosure: out-of-scope "b:secret" returns uniform not_found with zero leakage.
    let d01_fetch =
        harness.ok("fetch", json!({"refs": ["l:b:secret"], "include_properties": true})).await;
    assert_eq!(d01_fetch["items"][0]["error"]["class"], "not_found");
    assert!(!d01_fetch.to_string().contains("BETA-TOP-SECRET-PROP"));

    let d01_search =
        harness.ok("search", json!({"query": "secret", "include_properties": true})).await;
    assert_eq!(d01_search["results"].as_array().unwrap().len(), 0);
    assert!(!d01_search.to_string().contains("BETA-TOP-SECRET-PROP"));

    let d01_expand =
        harness.err("expand", json!({"refs": ["l:b:secret"], "include_properties": true})).await;
    assert_eq!(d01_expand["class"], "not_found");
    assert!(!d01_expand.to_string().contains("BETA-TOP-SECRET-PROP"));

    harness.shutdown().await;

    // 5. Compact text renderers for fetch and expand: zero bytes when omitted, props={...} when enabled.
    let text_harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "d01_props.sqlite", "scope": "alpha"}},
        "default_store": "a",
        "hints": false,
        "result_format": "text"
    })))
    .await;
    let tf_off = text_of(&text_harness.call("fetch", json!({"refs": ["l:a:leaf"]})).await);
    assert!(!tf_off.contains("props="), "{tf_off}");
    let tf_on = text_of(
        &text_harness
            .call("fetch", json!({"refs": ["l:a:leaf"], "include_properties": true}))
            .await,
    );
    assert!(tf_on.contains(r#"props={"tier":"gold","weight":42}"#), "{tf_on}");

    let te_off = text_of(&text_harness.call("expand", json!({"refs": ["l:a:hub"]})).await);
    assert!(!te_off.contains("props="), "{te_off}");
    let te_on = text_of(
        &text_harness
            .call("expand", json!({"refs": ["l:a:hub"], "include_properties": true}))
            .await,
    );
    assert!(te_on.contains(r#"props={"tier":"gold","weight":42}"#), "{te_on}");
    text_harness.shutdown().await;
}

// =========================================================================
// 3. Optional `vector_retention` in MCP `config.rs` & `registry.rs`
// =========================================================================

#[tokio::test(flavor = "multi_thread")]
async fn s50_vector_retention_config_sc03_sc05_sc06_sc10_and_active_only_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("roots");
    fs::create_dir(&root_dir).unwrap();

    // Parsing valid & invalid values.
    let ok_cfg = Config::from_json_str(
        &json!({
            "stores": {
                "ao": {
                    "path": "ao.sqlite",
                    "allow_writes": true,
                    "create": true,
                    "scope": "alpha",
                    "vector_retention": "active_only"
                },
                "ar": {
                    "path": "ar.sqlite",
                    "allow_writes": true,
                    "create": true,
                    "scope": "alpha",
                    "vector_retention": "all_revisions"
                },
                "omitted": {
                    "path": "omitted.sqlite",
                    "allow_writes": true,
                    "scope": "alpha"
                }
            }
        })
        .to_string(),
        dir.path(),
    )
    .unwrap();
    assert_eq!(
        ok_cfg.resolve("ao").unwrap().vector_retention,
        Some(VectorRetentionMode::ActiveOnly)
    );
    assert_eq!(
        ok_cfg.resolve("ar").unwrap().vector_retention,
        Some(VectorRetentionMode::AllRevisions)
    );
    assert_eq!(
        ok_cfg.resolve("omitted").unwrap().vector_retention,
        None,
        "omitted vector_retention must stay None, NEVER defaulting to AllRevisions"
    );

    for bad_val in [json!("latest_only"), json!(null), json!(true), json!(1)] {
        let err = Config::from_json_str(
            &json!({
                "stores": {
                    "bad": {
                        "path": "bad.sqlite",
                        "allow_writes": true,
                        "scope": "alpha",
                        "vector_retention": bad_val
                    }
                }
            })
            .to_string(),
            dir.path(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("vector_retention"), "bad_val={bad_val}: {err}");
    }

    // SC-03: vector_retention on read-only store rejected.
    let sc03 = Config::from_json_str(
        &json!({
            "stores": {
                "ro": {"path": "ro.sqlite", "vector_retention": "active_only"}
            }
        })
        .to_string(),
        dir.path(),
    )
    .unwrap_err();
    assert!(
        sc03.to_string().contains("vector_retention") && sc03.to_string().contains("allow_writes"),
        "expected SC-03 rejection: {sc03}"
    );

    // SC-05: vector_retention on roots rejected.
    let sc05 = Config::from_json_str(
        &json!({
            "roots": [{"path": "roots", "vector_retention": "active_only"}]
        })
        .to_string(),
        dir.path(),
    )
    .unwrap_err();
    assert!(sc05.to_string().contains("roots[0].vector_retention"), "expected SC-05: {sc05}");

    // SC-06: hand-built duplicate alias differing in vector_retention rejected.
    let mut alias_cfg = Config::default();
    let shared_path = dir.path().join("shared.sqlite");
    alias_cfg.stores.insert(
        "a".into(),
        StoreEntry {
            path: shared_path.clone(),
            create: false,
            eager: false,
            allow_writes: false,
            scope: None,
            sync_mode: None,
            wal_replication_mode: None,
            vector_retention: None,
            allowed_kinds: None,
            allowed_node_kinds: None,
            allowed_edge_kinds: None,
            allowed_collections: None,
        },
    );
    alias_cfg.stores.insert(
        "b".into(),
        StoreEntry {
            path: shared_path,
            create: false,
            eager: false,
            allow_writes: false,
            scope: None,
            sync_mode: None,
            wal_replication_mode: None,
            vector_retention: Some(VectorRetentionMode::ActiveOnly),
            allowed_kinds: None,
            allowed_node_kinds: None,
            allowed_edge_kinds: None,
            allowed_collections: None,
        },
    );
    assert!(alias_cfg.validate().is_err(), "SC-06 alias conflict must fail");

    // SC-10 hosted parity against a persisted ActiveOnly engine.
    let hosted_db = dir.path().join("hosted-ao.sqlite");
    let mut open_cfg = EngineConfig::default().with_scope_policy(ScopePolicy::single("alpha"));
    open_cfg.vector_retention = Some(VectorRetentionMode::ActiveOnly);
    let ao_engine = Arc::new(
        Engine::open(&hosted_db, OpenOptions::default().with_config(open_cfg))
            .expect("open ActiveOnly hosted engine"),
    );
    assert_eq!(ao_engine.vector_retention(), VectorRetentionMode::ActiveOnly);

    let adapter = Adapter::new(Config::default()).unwrap();
    // (a) RO register_engine (vector_retention: None) admits ActiveOnly host cleanly.
    adapter
        .register_engine("ro_default", ao_engine.clone())
        .expect("RO register_engine must admit ActiveOnly host");
    // (b) RO with explicit Some(ActiveOnly) -> SC-03 PolicyConflict.
    let err_ro = adapter
        .register_engine_with_policy(
            "ro_explicit",
            ao_engine.clone(),
            HostedStorePolicy::default().with_vector_retention(VectorRetentionMode::ActiveOnly),
        )
        .unwrap_err();
    assert!(matches!(err_ro, AdapterError::PolicyConflict(_)), "{err_ro:?}");
    // (c) RW with omitted vector_retention (None) honors persisted ActiveOnly -> succeeds!
    adapter
        .register_engine_with_policy(
            "rw_omitted",
            ao_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .expect("RW omitted vector_retention must honor persisted ActiveOnly");
    // (d) RW with mismatching AllRevisions -> SC-10 PolicyConflict.
    let err_mismatch = adapter
        .register_engine_with_policy(
            "rw_mismatch",
            ao_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            }
            .with_vector_retention(VectorRetentionMode::AllRevisions),
        )
        .unwrap_err();
    assert!(matches!(err_mismatch, AdapterError::PolicyConflict(_)), "{err_mismatch:?}");
    // (e) RW with matching ActiveOnly -> succeeds!
    adapter
        .register_engine_with_policy(
            "rw_match",
            ao_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            }
            .with_vector_retention(VectorRetentionMode::ActiveOnly),
        )
        .expect("matching ActiveOnly hosted policy must succeed");
    adapter.shutdown().await;
    ao_engine.close().unwrap();

    // Real-DB MCP end-to-end: create ActiveOnly store via MCP config, verify persisted mode,
    // then reopen via RO explicit, roots, RW omitted (all succeed), and RW mismatch (fails closed).
    let ao_fixture = Fixture::new();
    let roots_sub = ao_fixture.path("roots_ao");
    fs::create_dir(&roots_sub).unwrap();
    let ao_path = roots_sub.join("created_ao.sqlite");

    // 1. Create via writable MCP store with vector_retention: "active_only".
    let create_harness = Harness::start(ao_fixture.config(json!({
        "stores": {
            "ao": {
                "path": "roots_ao/created_ao.sqlite",
                "allow_writes": true,
                "create": true,
                "scope": "alpha",
                "vector_retention": "active_only"
            }
        },
        "default_store": "ao"
    })))
    .await;
    create_harness.ok("orient", json!({})).await;
    create_harness.shutdown().await;

    // Confirm persisted mode in SQLite via SDK.
    {
        let check_engine = Engine::open_readonly(&ao_path, OpenOptions::default()).unwrap();
        assert_eq!(check_engine.vector_retention(), VectorRetentionMode::ActiveOnly);
        check_engine.close().unwrap();
    }

    // 2. Reopen via read-only explicit store (no vector_retention key) -> succeeds!
    let ro_harness = Harness::start(ao_fixture.config(json!({
        "stores": {"ro": {"path": "roots_ao/created_ao.sqlite"}},
        "default_store": "ro"
    })))
    .await;
    ro_harness.ok("orient", json!({})).await;
    ro_harness.shutdown().await;

    // 3. Reopen via auto-discovered roots -> succeeds!
    let roots_harness = Harness::start(ao_fixture.config(json!({
        "roots": [{"path": "roots_ao"}],
        "default_store": "created_ao"
    })))
    .await;
    roots_harness.ok("orient", json!({})).await;
    roots_harness.shutdown().await;

    // 4. Reopen via writable store omitting vector_retention -> succeeds!
    let rw_omitted_harness = Harness::start(ao_fixture.config(json!({
        "stores": {
            "rw": {
                "path": "roots_ao/created_ao.sqlite",
                "allow_writes": true,
                "scope": "alpha"
            }
        },
        "default_store": "rw"
    })))
    .await;
    rw_omitted_harness.ok("orient", json!({})).await;
    rw_omitted_harness.shutdown().await;

    // 5. Reopen via writable store with mismatching vector_retention: "all_revisions" -> fails closed!
    let rw_mismatch_harness = Harness::start(ao_fixture.config(json!({
        "stores": {
            "bad": {
                "path": "roots_ao/created_ao.sqlite",
                "allow_writes": true,
                "scope": "alpha",
                "vector_retention": "all_revisions"
            }
        },
        "default_store": "bad"
    })))
    .await;
    let err = rw_mismatch_harness.err("orient", json!({})).await;
    assert_eq!(err["class"], "unavailable", "{err}");
    assert_eq!(err["code"], "open_failed", "{err}");
    rw_mismatch_harness.shutdown().await;
}
