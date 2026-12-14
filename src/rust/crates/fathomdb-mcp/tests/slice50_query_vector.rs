//! Slice 50 Phase 50.2 real-DB MCP integration tests: compatible precomputed
//! `query_vector` on MCP `search` (ordinary, grouped `collapse`, and frozen
//! `freeze`/`frozen_context` routes), fail-closed validation without raw
//! vector/model leaks, continuation & `GroupedState` binding, and post-mint
//! `mean_vec` / DB drift refusal.

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::{Fixture, Harness};
use fathomdb_sdk::{
    ArtifactRevisionId, Engine, InitialState, OpenOptions, PreparedWrite, ProjectionRole,
    ProjectionSpec, PropertyEntityClass, PropertyMap, PropertyValue, ProvenancedNodeV1, SourceId,
    SourceVersionId, WriteProvenanceV1,
};
use rusqlite::Connection;
use serde_json::{json, Value};

const DEFAULT_NAME: &str = "fathomdb-bge-small-en-v1.5";
const DEFAULT_REVISION: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
const DEFAULT_DIM: u32 = 384;

fn unit_vec_384(active_idx: usize) -> Vec<f64> {
    let mut v = vec![0.0_f64; DEFAULT_DIM as usize];
    v[active_idx % (DEFAULT_DIM as usize)] = 1.0;
    v
}

fn query_vector_json(values: &[f64]) -> Value {
    json!({
        "embedder_name": DEFAULT_NAME,
        "embedder_revision": DEFAULT_REVISION,
        "dimension": DEFAULT_DIM,
        "values": values,
    })
}

fn zero_mean_vec_blob() -> Vec<u8> {
    vec![0_u8; (DEFAULT_DIM as usize) * 4]
}

fn shifted_mean_vec_blob(first: f32) -> Vec<u8> {
    let mut bytes = vec![0_u8; (DEFAULT_DIM as usize) * 4];
    bytes[..4].copy_from_slice(&first.to_le_bytes());
    bytes
}

fn build_provider_free_store(path: &Path, count: usize, mean_vec: Option<&[u8]>) {
    let engine = Engine::open(path, OpenOptions::default()).expect("open fixture store");
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "topic".to_string(),
                entity_class: PropertyEntityClass::Node,
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                fts: None,
                vector: None,
                source: None,
            }],
            &[],
        )
        .expect("configure topic projection");

    let mut writes = Vec::with_capacity(count);
    for i in 0..count {
        let mut props = PropertyMap::new();
        props.insert("topic".to_string(), PropertyValue::String(format!("grp-{}", i % 5)));
        writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "note".to_string(),
            body: format!("obsidian glacier compass beacon entry {i} navigation signal"),
            logical_id: Some(format!("doc-{i:03}")),
            source_id: SourceId::new(format!("src-{}", i % 7)).unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: Some(props),
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new(format!("rev-doc-{i:03}-v1")).unwrap(),
                SourceVersionId::new(format!("sv-{i:03}")).unwrap(),
            ),
        }));
    }
    engine.write(&writes).expect("write fixture nodes");
    engine.close().expect("close fixture store");

    // Seed a valid supported default stored profile row (no runtime embedder needed).
    let conn = Connection::open(path).expect("open sqlite for profile seed");
    conn.execute(
        "INSERT OR REPLACE INTO _fathomdb_embedder_profiles \
         (profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob) \
         VALUES ('default', ?1, ?2, ?3, ?4, 256, 'bin1_f32', NULL)",
        rusqlite::params![DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM as i64, mean_vec],
    )
    .expect("seed default embedder profile");
}

#[tokio::test]
async fn query_vector_schema_validation_and_fail_closed_refusals_without_leaks() {
    let fixture = Fixture::new();
    let db = fixture.path("refusals.sqlite");
    build_provider_free_store(&db, 12, None);

    let harness = Harness::start(fixture.config(json!({
        "default_store": "notes",
        "use_default_embedder": false,
        "search_mode": "text",
        "stores": {"notes": {"path": "refusals.sqlite"}}
    })))
    .await;

    // 1. Draft 2020-12 inputSchema documents query_vector and rejects null / unknown fields / booleans.
    let tools = harness.tools().await;
    let search_tool = tools.iter().find(|t| t.name == "search").expect("search tool");
    let schema_val = serde_json::to_value(&*search_tool.input_schema).unwrap();
    let compiled = jsonschema::JSONSchema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .compile(&schema_val)
        .expect("search inputSchema compiles");

    let valid_qv = query_vector_json(&unit_vec_384(0));
    assert!(compiled.is_valid(&json!({"query": "obsidian", "query_vector": valid_qv})));
    assert!(compiled.is_valid(&json!({
        "query": "obsidian",
        "query_vector": {
            "profile": "default",
            "embedder_name": DEFAULT_NAME,
            "embedder_revision": DEFAULT_REVISION,
            "dimension": DEFAULT_DIM,
            "representation": "uncentered_normalized_f32",
            "values": unit_vec_384(0),
        }
    })));
    assert!(!compiled.is_valid(&json!({"query": "obsidian", "query_vector": null})));
    assert!(!compiled.is_valid(&json!({
        "query": "obsidian",
        "query_vector": {
            "embedder_name": DEFAULT_NAME,
            "embedder_revision": DEFAULT_REVISION,
            "dimension": DEFAULT_DIM,
            "values": unit_vec_384(0),
            "unexpected_key": 1,
        }
    })));
    assert!(!compiled.is_valid(&json!({
        "query": "obsidian",
        "query_vector": {
            "embedder_name": DEFAULT_NAME,
            "embedder_revision": DEFAULT_REVISION,
            "dimension": DEFAULT_DIM,
            "values": [true],
        }
    })));

    // 2. Live refusal matrix — all must refuse with bad_argument BEFORE hitting engine,
    //    with zero leaked model/vector strings or values.
    let secret_model = "top-secret-proprietary-model-999";
    let secret_rev = "secret-commit-abcdef0123456789";
    let secret_profile = "secret-profile-alpha";

    let mut overflow_vals = unit_vec_384(0);
    overflow_vals[1] = 1e300_f64;
    let mut neg_overflow_vals = unit_vec_384(0);
    neg_overflow_vals[1] = -1e300_f64;
    let mut bad_norm_high = unit_vec_384(0);
    bad_norm_high[0] = 1.0002;
    let mut bad_norm_low = unit_vec_384(0);
    bad_norm_low[0] = 0.9998;
    let zero_vals = vec![0.0_f64; DEFAULT_DIM as usize];

    let invalid_cases = vec![
        // mode="text" + query_vector
        json!({"query": "obsidian", "mode": "text", "query_vector": valid_qv}),
        // empty / whitespace query + query_vector
        json!({"query": "", "query_vector": valid_qv}),
        json!({"query": "   ", "query_vector": valid_qv}),
        // explicit null query_vector
        json!({"query": "obsidian", "query_vector": null}),
        // unknown nested key
        json!({
            "query": "obsidian",
            "query_vector": {
                "embedder_name": DEFAULT_NAME,
                "embedder_revision": DEFAULT_REVISION,
                "dimension": DEFAULT_DIM,
                "values": unit_vec_384(0),
                "extra_secret_key": secret_model,
            }
        }),
        // f64 -> f32 overflow (+ and -)
        json!({"query": "obsidian", "query_vector": query_vector_json(&overflow_vals)}),
        json!({"query": "obsidian", "query_vector": query_vector_json(&neg_overflow_vals)}),
        // zero norm and norm outside 1.0 +/- 1e-4
        json!({"query": "obsidian", "query_vector": query_vector_json(&zero_vals)}),
        json!({"query": "obsidian", "query_vector": query_vector_json(&bad_norm_high)}),
        json!({"query": "obsidian", "query_vector": query_vector_json(&bad_norm_low)}),
        // wrong dimension & wrong values length
        json!({
            "query": "obsidian",
            "query_vector": {
                "embedder_name": DEFAULT_NAME,
                "embedder_revision": DEFAULT_REVISION,
                "dimension": 768,
                "values": unit_vec_384(0),
            }
        }),
        json!({"query": "obsidian", "query_vector": query_vector_json(&[1.0_f64; 16])}),
        // wrong cohort (name, revision, profile)
        json!({
            "query": "obsidian",
            "query_vector": {
                "embedder_name": secret_model,
                "embedder_revision": secret_rev,
                "dimension": DEFAULT_DIM,
                "values": unit_vec_384(0),
            }
        }),
        json!({
            "query": "obsidian",
            "query_vector": {
                "profile": secret_profile,
                "embedder_name": DEFAULT_NAME,
                "embedder_revision": DEFAULT_REVISION,
                "dimension": DEFAULT_DIM,
                "values": unit_vec_384(0),
            }
        }),
        // wrong representation
        json!({
            "query": "obsidian",
            "query_vector": {
                "embedder_name": DEFAULT_NAME,
                "embedder_revision": DEFAULT_REVISION,
                "dimension": DEFAULT_DIM,
                "representation": "centered_normalized_f32",
                "values": unit_vec_384(0),
            }
        }),
        // boolean inside values
        json!({
            "query": "obsidian",
            "query_vector": {
                "embedder_name": DEFAULT_NAME,
                "embedder_revision": DEFAULT_REVISION,
                "dimension": DEFAULT_DIM,
                "values": [true, false],
            }
        }),
    ];

    for case in &invalid_cases {
        let err = harness.err("search", case.clone()).await;
        assert_eq!(err["class"], "invalid_request", "case={case}: {err}");
        assert_eq!(err["code"], "bad_argument", "case={case}: {err}");
        let serialized = err.to_string();
        for forbidden in [secret_model, secret_rev, secret_profile, "1e300", "1.0002", "0.9998"] {
            assert!(
                !serialized.contains(forbidden),
                "error leaked sensitive input {forbidden:?}: {serialized}"
            );
        }
    }
    assert_eq!(
        harness.adapter.seams().search_route_calls(),
        (0, 0),
        "all invalid query_vector calls must refuse before hitting SDK search"
    );

    // 3. Fuzz parser seam mirrors MCP refusal rules.
    assert!(fathomdb_mcp::seams::parse_tool_arguments_for_fuzz(
        "search",
        &json!({"query": "obsidian", "query_vector": valid_qv}).to_string()
    )
    .is_ok());
    assert!(fathomdb_mcp::seams::parse_tool_arguments_for_fuzz(
        "search",
        &json!({"continuation": "c1-0000000000000000", "query_vector": valid_qv}).to_string()
    )
    .is_err());
    assert!(fathomdb_mcp::seams::parse_tool_arguments_for_fuzz(
        "search",
        &json!({"query": "obsidian", "mode": "text", "query_vector": valid_qv}).to_string()
    )
    .is_err());
    assert!(fathomdb_mcp::seams::parse_tool_arguments_for_fuzz(
        "search",
        &json!({"query": "obsidian", "query_vector": query_vector_json(&overflow_vals)})
            .to_string()
    )
    .is_err());

    harness.shutdown().await;
}

#[tokio::test]
async fn provider_free_search_defaults_to_hybrid_canonicalizes_neg_zero_and_pages_cleanly() {
    let fixture = Fixture::new();
    let db = fixture.path("provider_free.sqlite");
    build_provider_free_store(&db, 14, Some(&zero_mean_vec_blob()));

    let harness = Harness::start(fixture.config(json!({
        "default_store": "notes",
        "use_default_embedder": false,
        "search_mode": "text",
        "stores": {"notes": {"path": "provider_free.sqlite"}}
    })))
    .await;

    let pos_vec = unit_vec_384(0);
    let mut neg_vec = pos_vec.clone();
    neg_vec[1] = -0.0_f64;
    neg_vec[2] = -0.0_f64;

    // 1. Ordinary provider-free search with omitted mode -> Hybrid, no embedder_unavailable degradation!
    let r_pos = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 3,
                "as_of": 1_700_000_000,
                "explain": true,
                "query_vector": query_vector_json(&pos_vec),
            }),
        )
        .await;
    assert_eq!(r_pos["mode"], "hybrid", "{r_pos}");
    assert!(
        r_pos["degradation"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["reason"] != "embedder_unavailable"),
        "embedder_unavailable must be suppressed when query_vector is provided: {r_pos}"
    );
    assert_eq!(
        r_pos["explanation"]["trace"]["embedder_id"],
        format!("{DEFAULT_NAME}@{DEFAULT_REVISION} (dim={DEFAULT_DIM})"),
        "{r_pos}"
    );
    assert_eq!(harness.adapter.seams().search_route_calls(), (0, 1));

    // 2. Identical vector with -0.0 produces identical response_id and continuation handle!
    let r_neg = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 3,
                "as_of": 1_700_000_000,
                "explain": true,
                "query_vector": query_vector_json(&neg_vec),
            }),
        )
        .await;
    assert_eq!(r_pos["response_id"], r_neg["response_id"]);
    assert_eq!(r_pos["continuation"], r_neg["continuation"]);
    assert_eq!(common::refs(&r_pos), common::refs(&r_neg));

    // A distinct unit vector produces a distinct handle!
    let r_other = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 3,
                "as_of": 1_700_000_000,
                "explain": true,
                "query_vector": query_vector_json(&unit_vec_384(7)),
            }),
        )
        .await;
    assert_ne!(r_pos["continuation"], r_other["continuation"]);

    // 3. continuation + query_vector (and continuation + query_vector: null) refused with bad_argument.
    let cont1 = r_pos["continuation"].as_str().expect("continuation handle").to_string();
    for bad in [
        json!({"continuation": cont1, "query_vector": query_vector_json(&pos_vec)}),
        json!({"continuation": cont1, "query_vector": null}),
    ] {
        let err = harness.err("search", bad).await;
        assert_eq!(err["class"], "invalid_request");
        assert_eq!(err["code"], "bad_argument");
    }

    // 4. Ordinary continuation paging works cleanly on unchanged store without embedder_unavailable.
    let page2 = harness.ok("search", json!({"continuation": cont1})).await;
    assert_eq!(page2["mode"], "hybrid");
    assert!(
        page2["degradation"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["reason"] != "embedder_unavailable"),
        "{page2}"
    );
    let page1_refs = common::refs(&r_pos);
    let page2_refs = common::refs(&page2);
    assert_eq!(page1_refs.len(), 3);
    assert_eq!(page2_refs.len(), 3);
    assert!(page1_refs.iter().all(|r| !page2_refs.contains(r)), "pages must not overlap");

    // 5. Grouped (`collapse`) provider-free search & continuation chain works across pages!
    let g1 = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "as_of": 1_700_000_000,
                "collapse": {"collapse_by": "topic", "max_per_group": 1},
                "query_vector": query_vector_json(&pos_vec),
            }),
        )
        .await;
    assert_eq!(g1["mode"], "hybrid", "{g1}");
    assert!(g1.get("grouping").is_some(), "{g1}");
    assert!(
        g1["degradation"].as_array().unwrap().iter().all(|d| d["reason"] != "embedder_unavailable"),
        "{g1}"
    );
    let g1_neg = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "as_of": 1_700_000_000,
                "collapse": {"collapse_by": "topic", "max_per_group": 1},
                "query_vector": query_vector_json(&neg_vec),
            }),
        )
        .await;
    assert_eq!(g1["continuation"], g1_neg["continuation"]);

    let g1_other = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "as_of": 1_700_000_000,
                "collapse": {"collapse_by": "topic", "max_per_group": 1},
                "query_vector": query_vector_json(&unit_vec_384(9)),
            }),
        )
        .await;
    assert_ne!(g1["continuation"], g1_other["continuation"]);

    let g_cont = g1["continuation"].as_str().expect("grouped continuation");
    let g2 = harness.ok("search", json!({"continuation": g_cont})).await;
    assert_eq!(g2["mode"], "hybrid");
    assert!(g2.get("grouping").is_some());
    assert!(
        g2["degradation"].as_array().unwrap().iter().all(|d| d["reason"] != "embedder_unavailable"),
        "{g2}"
    );
    let g1_refs = common::refs(&g1);
    let g2_refs = common::refs(&g2);
    assert_eq!(g1_refs.len(), 2);
    assert_eq!(g2_refs.len(), 2);
    assert!(g1_refs.iter().all(|r| !g2_refs.contains(r)), "grouped pages must not overlap");

    harness.shutdown().await;
}

#[tokio::test]
async fn frozen_and_grouped_query_vector_refuse_post_mint_mean_vec_drift_without_leaks() {
    let fixture = Fixture::new();
    let db = fixture.path("drift.sqlite");
    build_provider_free_store(&db, 10, Some(&zero_mean_vec_blob()));

    let harness = Harness::start(fixture.config(json!({
        "default_store": "notes",
        "use_default_embedder": false,
        "search_mode": "text",
        "stores": {"notes": {"path": "drift.sqlite"}}
    })))
    .await;

    let qv = query_vector_json(&unit_vec_384(0));

    // 1. Mint frozen ordinary search + grouped frozen search with query_vector.
    let frozen_ord = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "as_of": 1_700_000_000,
                "freeze": true,
                "query_vector": qv,
            }),
        )
        .await;
    let frozen_handle = frozen_ord["frozen_context"].as_str().expect("frozen_context").to_string();
    let first_ev_ref =
        frozen_ord["results"][0]["evidence_ref"].as_str().expect("evidence_ref").to_string();

    // Unchanged store: fetch with minted evidence_ref succeeds!
    let fetched = harness
        .ok(
            "fetch",
            json!({
                "frozen_context": frozen_handle,
                "evidence_refs": [first_ev_ref],
            }),
        )
        .await;
    assert!(fetched["items"][0]["record"]["body"].as_str().unwrap().contains("obsidian glacier"));

    // Mint grouped frozen search and verify page 2 succeeds on unchanged store!
    let grouped_frozen = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "as_of": 1_700_000_000,
                "freeze": true,
                "collapse": {"collapse_by": "topic", "max_per_group": 1},
                "query_vector": qv,
            }),
        )
        .await;
    let grouped_cont = grouped_frozen["continuation"].as_str().expect("grouped cont").to_string();
    let grouped_p2_ok = harness.ok("search", json!({"continuation": grouped_cont})).await;
    assert_eq!(grouped_p2_ok["mode"], "hybrid");
    assert_eq!(grouped_p2_ok["results"].as_array().unwrap().len(), 2);

    // 2. Simulate post-mint trigger-bypass mutation of _fathomdb_embedder_profiles.mean_vec!
    {
        let conn = Connection::open(&db).expect("open sqlite for mean_vec drift");
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = ?1 WHERE profile = 'default'",
            rusqlite::params![shifted_mean_vec_blob(0.25_f32)],
        )
        .expect("mutate mean_vec");
    }

    // Reusing frozen_context with query_vector MUST refuse cleanly as state_drift!
    let drift_reuse = harness
        .err(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "frozen_context": frozen_handle,
                "query_vector": qv,
            }),
        )
        .await;
    assert_eq!(drift_reuse["class"], "conflict", "{drift_reuse}");
    assert_eq!(drift_reuse["code"], "state_drift", "{drift_reuse}");
    assert!(!drift_reuse.to_string().contains("obsidian glacier"), "{drift_reuse}");
    assert!(!drift_reuse.to_string().contains(DEFAULT_NAME), "{drift_reuse}");

    // Replaying grouped frozen continuation after mean_vec drift MUST refuse cleanly as stale_handle!
    let drift_grouped = harness.err("search", json!({"continuation": grouped_cont})).await;
    assert_eq!(drift_grouped["class"], "invalid_request", "{drift_grouped}");
    assert_eq!(drift_grouped["code"], "stale_handle", "{drift_grouped}");
    assert!(!drift_grouped.to_string().contains("obsidian glacier"), "{drift_grouped}");
    assert!(!drift_grouped.to_string().contains(DEFAULT_NAME), "{drift_grouped}");

    // Resolving previously minted evidence_ref after mean_vec drift MUST refuse cleanly!
    let drift_fetch = harness
        .call(
            "fetch",
            json!({
                "frozen_context": frozen_handle,
                "evidence_refs": [first_ev_ref],
            }),
        )
        .await;
    let drift_fetch_val = drift_fetch.structured_content.expect("structuredContent");
    if drift_fetch.is_error == Some(true) {
        assert_eq!(drift_fetch_val["error"]["code"], "state_drift", "{drift_fetch_val}");
    } else {
        assert_eq!(drift_fetch_val["items"][0]["error"]["code"], "not_found", "{drift_fetch_val}");
    }
    assert!(!drift_fetch_val.to_string().contains("obsidian glacier"), "{drift_fetch_val}");
    assert!(!drift_fetch_val.to_string().contains(DEFAULT_NAME), "{drift_fetch_val}");

    harness.shutdown().await;
}

#[tokio::test]
async fn grouped_and_frozen_query_vector_refuse_post_mint_managed_write_drift() {
    let fixture = Fixture::new();
    let db = fixture.path("write_drift.sqlite");
    {
        let opts =
            OpenOptions::default().with_scope_policy(fathomdb_sdk::ScopePolicy::single("alpha"));
        let engine = Engine::open(&db, opts).expect("open scoped fixture");
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "topic".to_string(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                }],
                &[],
            )
            .expect("configure topic projection");
        let mut writes = Vec::new();
        for i in 0..8_usize {
            let mut props = PropertyMap::new();
            props.insert("topic".to_string(), PropertyValue::String(format!("grp-{}", i % 4)));
            writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "note".to_string(),
                body: format!("obsidian glacier compass beacon entry {i}"),
                logical_id: Some(format!("wdoc-{i:02}")),
                source_id: SourceId::new(format!("src-{i}")).unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: Some(props),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("rev-wdoc-{i:02}-v1")).unwrap(),
                    SourceVersionId::new(format!("sv-w-{i:02}")).unwrap(),
                ),
            }));
        }
        engine.write(&writes).expect("write scoped nodes");
        engine.close().expect("close scoped fixture");
    }

    let harness = Harness::start(fixture.config(json!({
        "default_store": "notes",
        "allow_writes": true,
        "use_default_embedder": false,
        "search_mode": "text",
        "stores": {
            "notes": {
                "path": "write_drift.sqlite",
                "allow_writes": true,
                "scope": "alpha"
            }
        }
    })))
    .await;

    let qv = query_vector_json(&unit_vec_384(0));
    let grp = harness
        .ok(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "as_of": 1_700_000_000,
                "freeze": true,
                "collapse": {"collapse_by": "topic", "max_per_group": 1},
                "query_vector": qv,
            }),
        )
        .await;
    let frozen_handle = grp["frozen_context"].as_str().expect("frozen_context").to_string();
    let cont = grp["continuation"].as_str().expect("continuation").to_string();

    // Commit a managed write via MCP actuate inside scope "alpha" -> advances write boundary.
    let secret_new_body = "secret-post-mint-obsidian-glacier-payload";
    let _ = harness
        .ok(
            "actuate",
            json!({
                "operation_id": "op-s50-drift-1",
                "operations": [{
                    "op": "put_canonical_node",
                    "logical_id": "wdoc-new",
                    "kind": "note",
                    "body": secret_new_body,
                    "source_id": "src-new",
                    "artifact_revision_id": "rev-wdoc-new-v1",
                    "source_version_id": "sv-new-1"
                }]
            }),
        )
        .await;

    // Replaying grouped continuation on scoped store refuses cleanly without leaking body/model.
    let err_cont = harness.err("search", json!({"continuation": cont})).await;
    assert_eq!(err_cont["class"], "not_found", "{err_cont}");
    assert_eq!(err_cont["code"], "not_found", "{err_cont}");
    assert!(!err_cont.to_string().contains(secret_new_body), "{err_cont}");
    assert!(!err_cont.to_string().contains(DEFAULT_NAME), "{err_cont}");

    // Reusing frozen_context with query_vector refuses cleanly as state_drift without leaking body/model.
    let err_frz = harness
        .err(
            "search",
            json!({
                "query": "obsidian glacier",
                "limit": 2,
                "frozen_context": frozen_handle,
                "query_vector": qv,
            }),
        )
        .await;
    assert_eq!(err_frz["class"], "conflict", "{err_frz}");
    assert_eq!(err_frz["code"], "state_drift", "{err_frz}");
    assert!(!err_frz.to_string().contains(secret_new_body), "{err_frz}");
    assert!(!err_frz.to_string().contains(DEFAULT_NAME), "{err_frz}");

    harness.shutdown().await;
}

#[tokio::test]
async fn stored_non_default_cohort_refuses_fail_closed_without_leaks() {
    let fixture = Fixture::new();
    let db = fixture.path("legacy_cohort.sqlite");
    build_provider_free_store(&db, 4, None);

    let harness = Harness::start(fixture.config(json!({
        "default_store": "notes",
        "use_default_embedder": false,
        "search_mode": "text",
        "stores": {"notes": {"path": "legacy_cohort.sqlite"}}
    })))
    .await;

    // Open the store cleanly first via orient, then switch the stored profile row
    // to an unsupported historical cohort to exercise read-tx snapshot validation.
    let _ = harness.ok("orient", json!({})).await;
    let stored_secret = "legacy-historical-embedder-v0";
    {
        let conn = Connection::open(&db).expect("open sqlite");
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET name = ?1, revision = 'rev-old' WHERE profile = 'default'",
            rusqlite::params![stored_secret],
        )
        .expect("update profile to unsupported cohort");
    }

    let err = harness
        .err(
            "search",
            json!({
                "query": "obsidian",
                "query_vector": query_vector_json(&unit_vec_384(0)),
            }),
        )
        .await;
    assert_eq!(err["class"], "invalid_request", "{err}");
    assert_eq!(err["code"], "bad_argument", "{err}");
    assert!(!err.to_string().contains(stored_secret), "{err}");
    assert!(!err.to_string().contains(DEFAULT_NAME), "{err}");

    harness.shutdown().await;
}

#[cfg(feature = "default-embedder")]
#[tokio::test]
async fn default_embedder_capture_and_provider_free_reopen_match_exactly() {
    let fixture = Fixture::new();
    let db = fixture.path("capture_reopen.sqlite");

    // 1. Populate a real vector-indexed corpus using the pinned default embedder,
    //    capture the exact query embedding, and run the provider-loaded MCP baseline
    //    against the hosted engine (avoiding a redundant second debug-CPU model load).
    let query = "obsidian glacier compass navigation";
    let (captured_f64, base_ord, base_grp, base_frz) = {
        let opts = OpenOptions { use_default_embedder: true, ..OpenOptions::default() };
        let engine =
            std::sync::Arc::new(Engine::open(&db, opts).expect("open with default embedder"));
        engine
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "topic".to_string(),
                        entity_class: PropertyEntityClass::Node,
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                    ProjectionSpec {
                        name: "body_vec".to_string(),
                        entity_class: PropertyEntityClass::Node,
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        fts: None,
                        vector: Some(fathomdb_sdk::ProjectionVector {
                            embedder: None,
                            dense_readiness: None,
                            kinds: Some(vec!["note".to_string()]),
                        }),
                        source: None,
                    },
                ],
                &[],
            )
            .expect("configure projections");

        let mut writes = Vec::new();
        for i in 0..16_usize {
            let mut props = PropertyMap::new();
            props.insert("topic".to_string(), PropertyValue::String(format!("group-{}", i % 4)));
            let body = match i % 4 {
                0 => format!("obsidian glacier compass navigation route {i}"),
                1 => format!("alpine mountaineering ice axe polar route {i}"),
                2 => format!("maritime sextant star chart ocean voyage {i}"),
                _ => format!("sourdough bread bakery fermentation journal {i}"),
            };
            writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "note".to_string(),
                body,
                logical_id: Some(format!("cap-{i:02}")),
                source_id: SourceId::new(format!("src-{}", i % 5)).unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: Some(props),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("rev-cap-{i:02}-v1")).unwrap(),
                    SourceVersionId::new(format!("sv-cap-{i:02}")).unwrap(),
                ),
            }));
        }
        engine.write(&writes).expect("write corpus");
        engine.drain(60_000).expect("drain vector projections");
        let captured_f64: Vec<f64> = engine
            .embed(query)
            .expect("embed query with default provider")
            .into_iter()
            .map(f64::from)
            .collect();

        let baseline_harness = Harness::start(fixture.config(json!({
            "use_default_embedder": true,
            "search_mode": "hybrid",
            "call_deadline_ms": 120_000,
            "run_limit_ms": 120_000
        })))
        .await;
        baseline_harness
            .adapter
            .register_engine("notes", std::sync::Arc::clone(&engine))
            .expect("register baseline engine");

        let base_ord = baseline_harness
            .ok(
                "search",
                json!({
                    "store": "notes",
                    "query": query,
                    "limit": 8,
                    "as_of": 1_700_000_000,
                    "explain": true,
                }),
            )
            .await;
        let base_grp = baseline_harness
            .ok(
                "search",
                json!({
                    "store": "notes",
                    "query": query,
                    "limit": 4,
                    "as_of": 1_700_000_000,
                    "explain": true,
                    "collapse": {"collapse_by": "topic", "max_per_group": 1},
                }),
            )
            .await;
        let base_frz = baseline_harness
            .ok(
                "search",
                json!({
                    "store": "notes",
                    "query": query,
                    "limit": 6,
                    "max_tokens": 16_000,
                    "as_of": 1_700_000_000,
                    "freeze": true,
                    "explain": true,
                }),
            )
            .await;
        baseline_harness.shutdown().await;
        std::sync::Arc::try_unwrap(engine)
            .expect("sole owner of baseline engine")
            .close()
            .expect("close provider engine");
        (captured_f64, base_ord, base_grp, base_frz)
    };

    // 2. Reopen the SAME store provider-free (`use_default_embedder: false`) and
    //    verify exact result, arm, score, and trace equality with `query_vector`!
    let qv_harness = Harness::start(fixture.config(json!({
        "default_store": "notes",
        "use_default_embedder": false,
        "search_mode": "text",
        "stores": {"notes": {"path": "capture_reopen.sqlite"}}
    })))
    .await;

    let qv = query_vector_json(&captured_f64);
    let qv_ord = qv_harness
        .ok(
            "search",
            json!({
                "query": query,
                "limit": 8,
                "as_of": 1_700_000_000,
                "explain": true,
                "query_vector": qv,
            }),
        )
        .await;
    let qv_grp = qv_harness
        .ok(
            "search",
            json!({
                "query": query,
                "limit": 4,
                "as_of": 1_700_000_000,
                "explain": true,
                "collapse": {"collapse_by": "topic", "max_per_group": 1},
                "query_vector": qv,
            }),
        )
        .await;
    let qv_frz = qv_harness
        .ok(
            "search",
            json!({
                "query": query,
                "limit": 6,
                "max_tokens": 16_000,
                "as_of": 1_700_000_000,
                "freeze": true,
                "explain": true,
                "query_vector": qv,
            }),
        )
        .await;

    for (label, base, actual) in [
        ("ordinary", &base_ord, &qv_ord),
        ("grouped", &base_grp, &qv_grp),
        ("frozen", &base_frz, &qv_frz),
    ] {
        assert_eq!(actual["mode"], "hybrid", "{label}");
        assert_eq!(actual["degradation"], base["degradation"], "{label}: degradation mismatch");
        assert_eq!(
            actual["explanation"]["trace"]["embedder_id"],
            base["explanation"]["trace"]["embedder_id"],
            "{label}: embedder_id mismatch"
        );
        assert_eq!(
            actual["explanation"]["trace"]["vector_hits"],
            base["explanation"]["trace"]["vector_hits"],
            "{label}: vector_hits mismatch"
        );
        assert!(
            actual["explanation"]["trace"]["vector_hits"].as_u64().unwrap() > 0,
            "{label}: expected real vector hits"
        );
        let base_hits = base["results"].as_array().unwrap();
        let actual_hits = actual["results"].as_array().unwrap();
        assert_eq!(actual_hits.len(), base_hits.len(), "{label}: hit count mismatch");
        for (idx, (b, a)) in base_hits.iter().zip(actual_hits.iter()).enumerate() {
            assert_eq!(a["ref"], b["ref"], "{label}[{idx}]: ref mismatch");
            assert_eq!(a["arm"], b["arm"], "{label}[{idx}]: arm mismatch");
            assert_eq!(a["score"], b["score"], "{label}[{idx}]: score mismatch");
        }
    }

    qv_harness.shutdown().await;
}
