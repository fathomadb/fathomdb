//! Slice 40B Track C (`fathomdb-mcp`) real-DB tests:
//! - Closed `collapse` input validation, schema bounds, CE/historical/expand refusals,
//!   `SearchOutput.grouping` without witness leakage, and `dropped_edge_hits` contract.
//! - Fixed-100 same-route initial & continuation replay across page sizes, highlights,
//!   hints, text/hybrid/evidence routes, managed writes/erasure/epoch/scope drift,
//!   raw ownerless FTS rowid swap, original evidence ref preservation with zero resolver
//!   calls, and evidence witness `None` refusal without globally invalidating frozen_context.
//! - Shared 16 MiB request/output/owned-stdio ledger (`F = I + P + 34`), control-heavy IDs,
//!   low `max_tokens` pre-allocation refusal, and 1 MiB / 16 MiB cross-bucket session LRU.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{refs, text_of, Fixture, Harness};
use fathomdb_mcp::config::Config;
use fathomdb_mcp::Adapter;
use fathomdb_sdk::{
    ActuationBatchV1, ActuationOperationV1, ArtifactRevisionId, CanonicalHash, Engine,
    InitialState, OpenOptions, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
    PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1, ScopePolicy, SourceId, SourceLocator,
    SourceRevisionId, SourceVersionId, WriteProvenanceV1,
};
use serde_json::{json, Value};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn doc_projection() -> ProjectionSpec {
    ProjectionSpec {
        name: "doc_id".into(),
        entity_class: PropertyEntityClass::Node,
        roles: [ProjectionRole::Filterable].into(),
        fts: None,
        vector: None,
        source: None,
    }
}

fn props_doc(doc_id: &str) -> BTreeMap<String, PropertyValue> {
    BTreeMap::from([("doc_id".to_string(), PropertyValue::String(doc_id.to_string()))])
}

fn doc_node(logical_id: &str, doc_id: &str, body: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "note".into(),
        body: body.into(),
        source_id: SourceId::new(format!("src:{doc_id}")).unwrap(),
        logical_id: Some(logical_id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props_doc(doc_id)),
    }
}

fn seed_grouped_corpus(path: &Path, docs: usize, chunks_per_doc: usize) {
    let engine = Engine::open(path, OpenOptions::default()).unwrap();
    engine.configure_projections(&[doc_projection()], &[]).unwrap();
    let mut writes = Vec::with_capacity(docs * chunks_per_doc);
    for d in 0..docs {
        let doc_id = format!("doc-{d:03}");
        for c in 0..chunks_per_doc {
            let id = format!("n:{d:03}:{c:02}");
            let body = format!(
                "river crossing beacon document {d:03} chunk {c:02} detail {}",
                "river ".repeat((docs - d).min(6) + (chunks_per_doc - c))
            );
            writes.push(doc_node(&id, &doc_id, &body));
        }
    }
    engine.write(&writes).unwrap();
    engine.close().unwrap();
}

fn seed_provenanced_grouped_store(path: &Path, scope: &str, docs: usize, chunks_per_doc: usize) {
    let engine =
        Engine::open(path, OpenOptions::default().with_scope_policy(ScopePolicy::single(scope)))
            .unwrap();
    engine.configure_projections(&[doc_projection()], &[]).unwrap();
    let mut ops = Vec::new();
    for d in 0..docs {
        let doc_id = format!("doc-{d:03}");
        for c in 0..chunks_per_doc {
            let id = format!("ev:{d:03}:{c:02}");
            let body = format!(
                "provenanced river evidence doc {d:03} chunk {c:02} {}",
                "river ".repeat((docs - d).min(5) + (chunks_per_doc - c))
            );
            ops.push(ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                kind: "note".into(),
                body,
                source_id: SourceId::new(format!("src:{doc_id}")).unwrap(),
                logical_id: Some(id),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props_doc(&doc_id)),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("rev-{d:03}-{c:02}")).unwrap(),
                    SourceVersionId::new(format!("sv-{d:03}-{c:02}")).unwrap(),
                ),
            }));
        }
    }
    let batch = ActuationBatchV1::new("seed-grouped-ev", ops).unwrap();
    engine.actuate(batch).unwrap();
    engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_collapse_input_validation_schema_and_output_contract() {
    let fixture = Fixture::new();
    let path = fixture.path("grouped.sqlite");
    seed_grouped_corpus(&path, 5, 3);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "grouped.sqlite"}},
        "default_store": "a"
    })))
    .await;

    // 1. Draft 2020-12 inputSchema declares `collapse` with closed bounds.
    let tools = serde_json::to_value(harness.tools().await).unwrap();
    let search_tool = tools.as_array().unwrap().iter().find(|t| t["name"] == "search").unwrap();
    let input_schema = jsonschema::JSONSchema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .compile(&search_tool["inputSchema"])
        .expect("search inputSchema compiles");
    assert!(
        input_schema.is_valid(&json!({"query": "river", "collapse": {"collapse_by": "doc_id"}}))
    );
    assert!(input_schema.is_valid(
        &json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": 2}})
    ));
    assert!(!input_schema.is_valid(&json!({"query": "river", "collapse": null})));
    assert!(!input_schema.is_valid(
        &json!({"query": "river", "collapse": {"collapse_by": "doc_id", "mode": "exact"}})
    ));
    assert!(!input_schema.is_valid(
        &json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": 0}})
    ));
    assert!(!input_schema.is_valid(
        &json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": 101}})
    ));

    // 2. Invalid collapse arguments refuse before reaching SDK search routes.
    let routes_before = harness.adapter.seams().search_route_calls();
    for bad in [
        json!({"query": "river", "collapse": null}),
        json!({"query": "river", "collapse": {}}),
        json!({"query": "river", "collapse": {"collapse_by": ""}}),
        json!({"query": "river", "collapse": {"collapse_by": "a\0b"}}),
        json!({"query": "river", "collapse": {"collapse_by": "a\x1eb"}}),
        json!({"query": "river", "collapse": {"collapse_by": "x".repeat(4097)}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": 0}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": 101}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": -1}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": 1.5}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": true}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "max_per_group": null}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id", "unknown": 1}}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id"}, "include_superseded": true}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id"}, "include_inactive": true}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id"}, "ce_observations": true}),
        json!({"query": "river", "collapse": {"collapse_by": "doc_id"}, "ce_windows": {"max_windows": 2, "max_total_pairs": 16}}),
    ] {
        let err = harness.err("search", bad.clone()).await;
        assert_eq!(err["code"], "bad_argument", "expected bad_argument for {bad}: {err}");
    }
    assert_eq!(
        harness.adapter.seams().search_route_calls(),
        routes_before,
        "invalid collapse/view/CE requests must refuse before SDK search"
    );

    // 3. `expand` rejects `collapse` cleanly as unknown_argument.
    let expand_err = harness
        .err("expand", json!({"refs": ["l:n:000:00"], "collapse": {"collapse_by": "doc_id"}}))
        .await;
    assert_eq!(expand_err["code"], "unknown_argument");

    // 4. Default max_per_group = 1 and grouping output omits private witness completely.
    let grouped = harness
        .ok("search", json!({"query": "river", "limit": 2, "collapse": {"collapse_by": "doc_id"}}))
        .await;
    let grouping = grouped.get("grouping").expect("grouping present when collapse requested");
    assert_eq!(grouping["schema_version"], 1);
    assert_eq!(grouping["policy_id"], "grouped_v1");
    assert_eq!(grouping["max_per_group"], 1);
    assert_eq!(grouping["returned_rows"], 5);
    assert_eq!(grouping["returned_groups"], 5);
    assert!(grouping.get("sequence_witness").is_none());
    let serialized = serde_json::to_string(&grouped).unwrap();
    assert!(!serialized.contains("sequence_witness"), "witness must never serialize: {serialized}");
    assert!(!serialized.contains("witness"), "no witness field/presence on wire: {serialized}");

    // 5. Caller-supplied collapse is rejected on continuation calls (including collapse: null).
    let cont = grouped["continuation"].as_str().expect("continuation on page 1");
    for bad_cont in [
        json!({"continuation": cont, "collapse": {"collapse_by": "doc_id"}}),
        json!({"continuation": cont, "collapse": null}),
    ] {
        let err = harness.err("search", bad_cont.clone()).await;
        assert_eq!(err["code"], "bad_argument", "continuation must refuse {bad_cont}: {err}");
    }

    // 6. Ungrouped search omits `grouping`.
    let ungrouped = harness.ok("search", json!({"query": "river", "limit": 2})).await;
    assert!(ungrouped.get("grouping").is_none(), "ungrouped search omits grouping");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_dropped_edge_hits_contract_preserves_grouping_context() {
    let fixture = Fixture::new();
    let path = fixture.path("dropped_edge.sqlite");
    {
        let engine = Engine::open(&path, OpenOptions::default()).unwrap();
        engine
            .configure_projections(
                &[
                    doc_projection(),
                    ProjectionSpec {
                        name: "topic".into(),
                        entity_class: PropertyEntityClass::Node,
                        roles: [ProjectionRole::Filterable].into(),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                ],
                &[],
            )
            .unwrap();
        let mut node_props = props_doc("doc-1");
        node_props.insert("topic".into(), PropertyValue::String("water".into()));
        engine
            .write(&[
                PreparedWrite::Node {
                    kind: "note".into(),
                    body: "river crossing node".into(),
                    source_id: SourceId::new("src:1").unwrap(),
                    logical_id: Some("n:1".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(node_props),
                },
                PreparedWrite::Node {
                    kind: "note".into(),
                    body: "target anchor".into(),
                    source_id: SourceId::new("src:1").unwrap(),
                    logical_id: Some("n:2".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Edge {
                    kind: "mentions".into(),
                    from: "n:1".into(),
                    to: "n:2".into(),
                    source_id: SourceId::new("src:1").unwrap(),
                    logical_id: Some("e:1".into()),
                    body: Some("river crossing edge".into()),
                    t_valid: None,
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                },
            ])
            .unwrap();
        engine.close().unwrap();
    }

    for format in ["structured", "text"] {
        let harness = Harness::start(fixture.config(json!({
            "stores": {"a": {"path": "dropped_edge.sqlite"}},
            "default_store": "a",
            "result_format": format
        })))
        .await;
        let ungrouped = harness
            .call(
                "search",
                json!({
                    "query": "river",
                    "mode": "hybrid",
                    "attributes": {"topic": "water"},
                    "explain": true
                }),
            )
            .await;
        let grouped = harness
            .call(
                "search",
                json!({
                    "query": "river",
                    "mode": "hybrid",
                    "attributes": {"topic": "water"},
                    "collapse": {"collapse_by": "doc_id"},
                    "explain": true
                }),
            )
            .await;
        if format == "structured" {
            let ug = ungrouped.structured_content.unwrap();
            let g = grouped.structured_content.unwrap();
            assert_eq!(ug["explanation"]["trace"]["dropped_edge_hits"], 1);
            assert!(ug.get("grouping").is_none());
            assert_eq!(g["explanation"]["trace"]["dropped_edge_hits"], 0);
            assert_eq!(g["grouping"]["policy_id"], "grouped_v1");
        } else {
            let ug_text = text_of(&ungrouped);
            let g_text = text_of(&grouped);
            assert!(ug_text.contains("\"dropped_edge_hits\":1"), "{ug_text}");
            assert!(!ug_text.contains("\ngrouping: "), "{ug_text}");
            assert!(g_text.contains("\"dropped_edge_hits\":0"), "{g_text}");
            assert!(
                g_text.contains("\ngrouping: ") && g_text.contains("\"policy_id\":\"grouped_v1\""),
                "{g_text}"
            );
        }
        harness.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_multipage_prefix_stability_across_page_sizes_highlights_and_hints() {
    let fixture = Fixture::new();
    let path = fixture.path("paging.sqlite");
    seed_grouped_corpus(&path, 12, 3);
    let engine = Arc::new(Engine::open(&path, OpenOptions::default()).unwrap());
    let harness = Harness::start(common::structured_config()).await;
    harness.adapter.register_engine("hosted", Arc::clone(&engine)).unwrap();

    for mode in ["text", "hybrid"] {
        for max_per_group in [1_u32, 2_u32] {
            let full = harness
                .ok(
                    "search",
                    json!({
                        "store": "hosted",
                        "query": "river",
                        "mode": mode,
                        "limit": 100,
                        "as_of": 1_900_000_000,
                        "max_tokens": 200_000,
                        "collapse": {"collapse_by": "doc_id", "max_per_group": max_per_group}
                    }),
                )
                .await;
            let expected_refs = refs(&full);
            assert_eq!(
                expected_refs.len(),
                12 * max_per_group as usize,
                "mode={mode} max_per_group={max_per_group}"
            );
            assert!(full["continuation"].is_null(), "full 100-limit list needs no continuation");
            assert_eq!(
                full["continuation_exact"], false,
                "hosted preserves continuation_exact=false"
            );

            // Paginate with limit=3 and toggle highlights & hints between pages!
            let mut collected = Vec::new();
            let mut page = harness
                .ok(
                    "search",
                    json!({
                        "store": "hosted",
                        "query": "river",
                        "mode": mode,
                        "limit": 3,
                        "as_of": 1_900_000_000,
                        "highlights": false,
                        "hints": true,
                        "collapse": {"collapse_by": "doc_id", "max_per_group": max_per_group}
                    }),
                )
                .await;
            let mut page_idx = 0_usize;
            loop {
                assert_eq!(page["continuation_exact"], false);
                assert_eq!(page["grouping"]["max_per_group"], max_per_group);
                collected.extend(refs(&page));
                let Some(handle) = page["continuation"].as_str() else {
                    break;
                };
                page_idx += 1;
                page = harness
                    .ok(
                        "search",
                        json!({
                            "store": "hosted",
                            "continuation": handle,
                            "highlights": page_idx % 2 == 1,
                            "hints": page_idx.is_multiple_of(2),
                            "max_tokens": if page_idx == 1 { 950 } else { 50_000 }
                        }),
                    )
                    .await;
                if page_idx % 2 == 1 {
                    for hit in page["results"].as_array().unwrap() {
                        assert!(
                            hit.get("highlights").is_some(),
                            "highlights requested on odd page"
                        );
                    }
                } else {
                    for hit in page["results"].as_array().unwrap() {
                        assert!(hit.get("highlights").is_none(), "highlights omitted on even page");
                    }
                }
            }
            assert_eq!(
                collected, expected_refs,
                "mode={mode} max_per_group={max_per_group}: paginated prefix union must equal fixed-100 list"
            );
        }
    }

    harness.shutdown().await;
    engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_continuation_refuses_managed_write_erase_and_epoch_drift() {
    let fixture = Fixture::new();
    let path = fixture.path("drift.sqlite");
    seed_grouped_corpus(&path, 6, 2);
    let engine = Arc::new(Engine::open(&path, OpenOptions::default()).unwrap());
    let harness = Harness::start(common::structured_config()).await;
    harness.adapter.register_engine("hosted", Arc::clone(&engine)).unwrap();

    // Managed write after page 1 stales the continuation.
    let page1 = harness
        .ok(
            "search",
            json!({
                "store": "hosted",
                "query": "river",
                "mode": "text",
                "limit": 2,
                "as_of": 1_900_000_000,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    let cont = page1["continuation"].as_str().unwrap().to_string();
    engine.write(&[doc_node("n:new:0", "doc-new", "brand new unrelated pebble")]).unwrap();
    let err = harness.err("search", json!({"store": "hosted", "continuation": cont})).await;
    assert_eq!(
        err["code"], "stale_handle",
        "managed write must stale unscoped continuation: {err}"
    );

    // Erasure after page 1 stales the continuation.
    let page1_erase = harness
        .ok(
            "search",
            json!({
                "store": "hosted",
                "query": "river",
                "mode": "text",
                "limit": 2,
                "as_of": 1_900_000_000,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    let cont_erase = page1_erase["continuation"].as_str().unwrap().to_string();
    engine.erase_source("src:doc-005").unwrap();
    let err_erase =
        harness.err("search", json!({"store": "hosted", "continuation": cont_erase})).await;
    assert_eq!(err_erase["code"], "stale_handle", "erasure must stale continuation: {err_erase}");

    harness.shutdown().await;
    engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_continuation_refuses_raw_ownerless_fts_rowid_swap_with_unchanged_visibility() {
    let fixture = Fixture::new();
    let path = fixture.path("ownerless_swap.sqlite");
    seed_grouped_corpus(&path, 4, 2);

    // Insert an ownerless FTS row directly in `search_index` (no canonical_nodes owner).
    // Both original and swapped rows share the EXACT same `write_cursor`, `kind`, and `body`
    // so every public field and `VisibilityStateV1` remain identical after the rowid swap!
    let original_rowid: i64 = 999_001;
    let swapped_rowid: i64 = 999_002;
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, 'river crossing ownerless singleton unique', 'note', 999999)",
            [original_rowid],
        )
        .unwrap();
    }

    let engine = Arc::new(Engine::open(&path, OpenOptions::default()).unwrap());
    let harness = Harness::start(common::structured_config()).await;
    harness.adapter.register_engine("hosted", Arc::clone(&engine)).unwrap();

    // Page 1 succeeds and includes the ownerless hit in the fixed-100 list (5 total rows: 4 docs + 1 ownerless).
    let page1 = harness
        .ok(
            "search",
            json!({
                "store": "hosted",
                "query": "river",
                "mode": "text",
                "limit": 2,
                "as_of": 1_900_000_000,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(page1["grouping"]["returned_rows"], 5);
    let cont = page1["continuation"].as_str().unwrap().to_string();

    // Swap ONLY the ownerless FTS rowid, keeping identical kind/body/write_cursor AND unchanged visibility state!
    let vis_before = fathomdb_sdk::read::visibility_state(&engine).unwrap();
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute("DELETE FROM search_index WHERE rowid = ?1", [original_rowid]).unwrap();
        conn.execute(
            "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, 'river crossing ownerless singleton unique', 'note', 999999)",
            [swapped_rowid],
        )
        .unwrap();
    }
    let vis_after = fathomdb_sdk::read::visibility_state(&engine).unwrap();
    assert_eq!(vis_before, vis_after, "precondition: VisibilityStateV1 is unchanged");

    // Continuation MUST refuse because the physical sequence witness detects the ownerless rowid swap!
    let err = harness.err("search", json!({"store": "hosted", "continuation": cont})).await;
    assert_eq!(
        err["code"], "stale_handle",
        "ownerless FTS rowid swap must refuse continuation even with unchanged visibility/public fields: {err}"
    );

    harness.shutdown().await;
    engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_evidence_continuation_renders_original_refs_with_zero_resolver_calls() {
    let fixture = Fixture::new();
    let path = fixture.path("ev_grouped.sqlite");
    seed_provenanced_grouped_store(&path, "alpha", 6, 2);

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "ev_grouped.sqlite", "scope": "alpha"}},
        "default_store": "a"
    })))
    .await;

    // Initial grouped frozen search (even with mode="text", uses search_with_evidence!).
    let page1 = harness
        .ok(
            "search",
            json!({
                "query": "river",
                "mode": "text",
                "limit": 2,
                "freeze": true,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    let frozen_handle = page1["frozen_context"].as_str().expect("frozen_context").to_string();
    let cont1 = page1["continuation"].as_str().expect("page 1 continuation").to_string();
    assert_eq!(page1["results"].as_array().unwrap().len(), 2);
    assert_eq!(page1["grouping"]["returned_rows"], 6);

    // Follow continuation to page 2 and page 3 — proving ZERO resolver calls during replay!
    let resolver_before = harness.adapter.seams().evidence_resolver_calls();
    let page2 = harness.ok("search", json!({"continuation": cont1, "highlights": true})).await;
    assert_eq!(page2["frozen_context"].as_str().unwrap(), frozen_handle);
    let cont2 = page2["continuation"].as_str().expect("page 2 continuation").to_string();
    let page2_ev_ref_0 = page2["results"][0]["evidence_ref"].as_str().unwrap().to_string();

    // Replay the SAME cont1 handle again: because original engine-minted refs are preserved
    // (NOT replaced by freshly randomized refs on each replay!), page 2's evidence_ref MUST be
    // byte-identical across replays!
    let page2_again = harness.ok("search", json!({"continuation": cont1})).await;
    assert_eq!(
        page2_again["results"][0]["evidence_ref"].as_str().unwrap(),
        page2_ev_ref_0,
        "continuation replay must render ORIGINAL immutable engine-minted evidence_ref, not freshly randomized refs"
    );

    let page3 = harness.ok("search", json!({"continuation": cont2})).await;
    assert!(page3["continuation"].is_null());
    assert_eq!(
        harness.adapter.seams().evidence_resolver_calls(),
        resolver_before,
        "grouped evidence continuation must NEVER invoke the full-body evidence resolver"
    );

    // Original evidence_ref from page 2 resolves cleanly via `fetch` under the original frozen_context!
    let fetched = harness
        .ok(
            "fetch",
            json!({
                "frozen_context": frozen_handle,
                "evidence_refs": [page2_ev_ref_0]
            }),
        )
        .await;
    assert!(
        fetched["items"][0].get("record").is_some(),
        "original evidence_ref resolves: {fetched}"
    );
    assert_eq!(
        harness.adapter.seams().evidence_resolver_calls(),
        resolver_before + 1,
        "fetch invokes the resolver exactly once"
    );

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_evidence_witness_none_refused_without_invalidating_frozen_context() {
    let fixture = Fixture::new();
    let path = fixture.path("ev_witness_none.sqlite");
    let body_a = "provenanced river node alpha";
    let hash_a = CanonicalHash::sha256(sha256_hex(body_a.as_bytes())).unwrap();
    {
        let engine = Engine::open(
            &path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap();
        engine.configure_projections(&[doc_projection()], &[]).unwrap();
        let batch = ActuationBatchV1::new(
            "seed-ev-edge",
            vec![
                ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "links".into(),
                    body: body_a.into(),
                    source_id: SourceId::new("src:a").unwrap(),
                    logical_id: Some("n:a".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props_doc("doc-a")),
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("rev-n-a").unwrap(),
                        SourceVersionId::new("sv-a").unwrap(),
                    ),
                }),
                ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "links".into(),
                    body: "provenanced anchor target".into(),
                    source_id: SourceId::new("src:b").unwrap(),
                    logical_id: Some("n:b".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props_doc("doc-b")),
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("rev-n-b").unwrap(),
                        SourceVersionId::new("sv-b").unwrap(),
                    ),
                }),
                ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                    kind: "links".into(),
                    from: "n:a".into(),
                    to: "n:b".into(),
                    source_id: SourceId::new("src:a").unwrap(),
                    logical_id: Some("e:ab".into()),
                    body: Some("provenanced river edge link".into()),
                    t_valid: None,
                    t_invalid: None,
                    confidence: Some(0.9),
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("rev-e-ab").unwrap(),
                        SourceVersionId::new("sv-a").unwrap(),
                        SourceRevisionId::new("rev-n-a").unwrap(),
                        SourceLocator::whole_body(),
                        hash_a.clone(),
                    ),
                }),
            ],
        )
        .unwrap();
        engine.actuate(batch).unwrap();
        engine.close().unwrap();
    }

    let engine = Arc::new(
        Engine::open(&path, OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")))
            .unwrap(),
    );
    let harness = Harness::start(common::structured_config()).await;
    harness
        .adapter
        .register_engine_with_policy(
            "hosted",
            Arc::clone(&engine),
            fathomdb_mcp::HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..Default::default()
            },
        )
        .unwrap();

    // 1. Mint a frozen_context scoped to `kind: "links"` via initial grouped frozen search
    //    (returns both the `links` node `n:a` and the `links` edge `e:ab`!).
    //    Also fetch a node-specific evidence_ref on the same frozen_context so step 4 proves
    //    the frozen_context stays valid after EvidenceGraph-only drift!
    let page1 = harness
        .ok(
            "search",
            json!({
                "store": "hosted",
                "query": "river",
                "kind": "links",
                "mode": "hybrid",
                "limit": 1,
                "freeze": true,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    let frozen_handle = page1["frozen_context"].as_str().unwrap().to_string();
    let cont1 = page1["continuation"].as_str().unwrap().to_string();
    let node_only = harness
        .ok(
            "search",
            json!({
                "store": "hosted",
                "query": "alpha",
                "kind": "links",
                "mode": "hybrid",
                "frozen_context": frozen_handle
            }),
        )
        .await;
    let node_ev_ref = node_only["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit["ref"] == "l:n:a")
        .expect("node n:a hit")["evidence_ref"]
        .as_str()
        .unwrap()
        .to_string();

    // 2. Add an unrelated derived edge (drifts EvidenceGraph partition while keeping node evidence valid!).
    let drift_batch = ActuationBatchV1::new(
        "drift-edge-2",
        vec![ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
            kind: "mentions".into(),
            from: "n:a".into(),
            to: "n:b".into(),
            source_id: SourceId::new("src:a").unwrap(),
            logical_id: Some("e:ab:2".into()),
            body: Some("unrelated pebble edge".into()),
            t_valid: None,
            t_invalid: None,
            confidence: Some(0.5),
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new("rev-e-ab-2").unwrap(),
                SourceVersionId::new("sv-a").unwrap(),
                SourceRevisionId::new("rev-n-a").unwrap(),
                SourceLocator::whole_body(),
                hash_a,
            ),
        })],
    )
    .unwrap();
    engine.actuate(drift_batch).unwrap();

    // 3. Initial grouped search reusing that frozen_context MUST refuse (witness is None due to
    //    EvidenceGraph `edge_any` drift while `SearchNoGraph`/`EvidenceNode` for `kind="links"` stay valid!),
    //    AND continuation replay MUST refuse (scope-private not_found), WITHOUT globally invalidating frozen_context!
    let initial_err = harness
        .err(
            "search",
            json!({
                "store": "hosted",
                "query": "river",
                "kind": "links",
                "mode": "hybrid",
                "frozen_context": frozen_handle,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(
        initial_err["code"], "state_drift",
        "witness None must refuse initial: {initial_err}"
    );

    let cont_err = harness.err("search", json!({"store": "hosted", "continuation": cont1})).await;
    assert_eq!(
        cont_err["code"], "not_found",
        "scoped continuation stale/drift must be nondisclosing not_found: {cont_err}"
    );

    // 4. The original frozen_context is STILL alive in session and can resolve its node evidence_ref via fetch!
    let fetched = harness
        .ok(
            "fetch",
            json!({
                "store": "hosted",
                "frozen_context": frozen_handle,
                "evidence_refs": [node_ev_ref]
            }),
        )
        .await;
    assert!(
        fetched["items"][0].get("record").is_some(),
        "continuation/initial grouped refusal must NOT globally invalidate valid frozen_context: {fetched}"
    );

    harness.shutdown().await;
    engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_huge_request_id_refuses_before_output_without_echoing_id() {
    let fixture = Fixture::new();
    let path = fixture.path("huge_id.sqlite");
    seed_grouped_corpus(&path, 3, 2);
    let config: Config = fixture.config(json!({
        "stores": {"a": {"path": "huge_id.sqlite"}},
        "default_store": "a"
    }));
    let adapter = Adapter::new(config).unwrap();

    // A control-heavy request id whose escaped JSON length I exceeds the 16 MiB envelope
    // once 3F + 3*min(F, 2MiB) is charged (600_000 bytes of `\u0001` => I = 3_600_002+ bytes).
    let secret_marker = "SECRET_ID_MARKER_DO_NOT_ECHO";
    let huge_id = format!("{secret_marker}{}", "\u{0001}".repeat(600_000));
    let req = json!({
        "jsonrpc": "2.0",
        "id": huge_id,
        "method": "tools/call",
        "params": {
            "name": "search",
            "arguments": {
                "query": "river",
                "collapse": {"collapse_by": "doc_id"}
            }
        }
    });

    let (server_io, client_io) = tokio::io::duplex(16 * 1024 * 1024);
    let server = adapter.connection();
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    use rmcp::ServiceExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let (reader, mut writer) = tokio::io::split(client_io);
    let mut reader = tokio::io::BufReader::new(reader);
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": common::initialize_params()});
    writer.write_all(format!("{init}\n").as_bytes()).await.unwrap();
    writer.flush().await.unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    let notif = json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}});
    writer.write_all(format!("{notif}\n").as_bytes()).await.unwrap();
    writer.write_all(format!("{req}\n").as_bytes()).await.unwrap();
    writer.flush().await.unwrap();

    line.clear();
    reader.read_line(&mut line).await.unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    let result = &response["result"];
    assert_eq!(result["isError"], true, "oversized escaped request id must refuse: {result}");
    assert_eq!(
        result["structuredContent"]["error"]["code"], "bad_argument",
        "oversized request id must refuse with bad_argument envelope error: {result}"
    );
    assert_eq!(
        adapter.seams().grouped_output_allocations(),
        0,
        "oversized request id must refuse BEFORE allocating owned output/DOM/text"
    );
    let err_msg = result["structuredContent"]["error"]["message"].as_str().unwrap_or("");
    assert!(err_msg.contains("16 MiB"), "expected 16 MiB envelope refusal message: {err_msg}");
    assert!(
        !err_msg.contains(secret_marker),
        "error message must never echo context.id: {err_msg}"
    );
    let text = result["content"][0]["text"].as_str().unwrap_or("");
    assert!(!text.contains(secret_marker), "error text must never echo context.id: {text}");

    adapter.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_low_max_tokens_with_huge_metadata_refuses_before_output_allocation() {
    let fixture = Fixture::new();
    let path = fixture.path("low_budget.sqlite");
    seed_grouped_corpus(&path, 4, 2);
    let long_store = "s".repeat(60);
    let harness = Harness::start(fixture.config(json!({
        "stores": { long_store.clone(): {"path": "low_budget.sqlite"} },
        "default_store": long_store
    })))
    .await;
    let allocs_before = harness.adapter.seams().grouped_output_allocations();
    // Request explain=true + hybrid + grouping + long store name at minimum max_tokens=256 (1024 B):
    // structured mode doubles JSON size, so mandatory metadata alone cannot fit 256 tokens.
    let err = harness
        .err(
            "search",
            json!({
                "query": "river",
                "mode": "hybrid",
                "explain": true,
                "max_tokens": 256,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(err["code"], "bad_argument", "mandatory metadata overflow must refuse: {err}");
    assert_eq!(
        harness.adapter.seams().grouped_output_allocations(),
        allocs_before,
        "mandatory metadata overflow must refuse BEFORE owned output/DOM/text allocation"
    );
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_continuation_refuses_epoch_change_and_cross_scope_access() {
    let fixture = Fixture::new();
    let path_a = fixture.path("epoch_scope_a.sqlite");
    let path_b = fixture.path("epoch_scope_b.sqlite");
    seed_provenanced_grouped_store(&path_a, "alpha", 4, 2);
    seed_provenanced_grouped_store(&path_b, "beta", 4, 2);

    // 1. Cross-scope isolation: continuation from scope alpha is nondisclosing not_found on scope beta.
    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "a": {"path": "epoch_scope_a.sqlite", "scope": "alpha"},
            "b": {"path": "epoch_scope_b.sqlite", "scope": "beta"}
        },
        "default_store": "a"
    })))
    .await;
    let page1 = harness
        .ok(
            "search",
            json!({
                "store": "a",
                "query": "river",
                "mode": "text",
                "limit": 1,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    let cont = page1["continuation"].as_str().unwrap().to_string();
    let cross_err = harness.err("search", json!({"store": "b", "continuation": cont})).await;
    assert_eq!(
        cross_err["code"], "not_found",
        "cross-scope continuation must fail nondisclosing not_found: {cross_err}"
    );
    harness.shutdown().await;

    // 2. Epoch bump (store idle close + reopen) stales grouped continuation.
    let harness2 = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "epoch_scope_a.sqlite", "scope": "alpha"}},
        "default_store": "a",
        "idle_timeout_secs": 1
    })))
    .await;
    let page1_ep = harness2
        .ok(
            "search",
            json!({
                "query": "river",
                "mode": "text",
                "limit": 1,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    let cont_ep = page1_ep["continuation"].as_str().unwrap().to_string();
    assert!(
        common::wait_for_readiness(
            &harness2.client,
            "a",
            "closed",
            std::time::Duration::from_secs(5)
        )
        .await,
        "store should idle-close to bump epoch"
    );
    let ep_err = harness2.err("search", json!({"continuation": cont_ep})).await;
    assert_eq!(
        ep_err["code"], "not_found",
        "epoch bump on scoped store must refuse continuation: {ep_err}"
    );
    harness2.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_compact_text_multipage_and_evicted_frozen_context_refusal() {
    let fixture = Fixture::new();
    let path = fixture.path("compact_evict.sqlite");
    seed_provenanced_grouped_store(&path, "alpha", 6, 2);

    // 1. Compact text mode grouped pagination emits `\ngrouping: {...}` without witness fields
    //    and paginates the fixed-100 list cleanly.
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "compact_evict.sqlite", "scope": "alpha"}},
        "default_store": "a",
        "result_format": "text"
    })))
    .await;
    let first = harness
        .call(
            "search",
            json!({
                "query": "river",
                "mode": "text",
                "limit": 2,
                "freeze": true,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_ne!(first.is_error, Some(true));
    assert!(first.structured_content.is_none());
    let first_text = text_of(&first);
    assert!(first_text.contains("\ngrouping: "), "{first_text}");
    assert!(first_text.contains("\"policy_id\":\"grouped_v1\""), "{first_text}");
    assert!(!first_text.contains("witness"), "{first_text}");
    let header = first_text.lines().next().unwrap();
    let cont = header
        .split_whitespace()
        .find_map(|w| w.strip_prefix("continuation="))
        .expect("compact text header carries continuation")
        .to_string();
    let second = harness.call("search", json!({"continuation": cont, "highlights": true})).await;
    assert_ne!(second.is_error, Some(true));
    let second_text = text_of(&second);
    assert!(second_text.contains("\ngrouping: "), "{second_text}");
    assert!(second_text.contains(" hl="), "{second_text}");

    // 2. Evicting the original frozen_context from the 256-entry per-(store, scope) LRU
    //    causes grouped continuation replay to refuse under scope-private not_found!
    for i in 0..260_usize {
        let mint = harness
            .call(
                "search",
                json!({
                    "query": "river",
                    "mode": "text",
                    "limit": 1,
                    "as_of": 1_900_000_000 + i as i64,
                    "freeze": true
                }),
            )
            .await;
        assert_ne!(mint.is_error, Some(true));
    }
    let evicted = harness.call("search", json!({"continuation": cont})).await;
    assert_eq!(evicted.is_error, Some(true));
    assert!(
        text_of(&evicted).contains("not_found/not_found"),
        "evicted original frozen_context must fail nondisclosing not_found: {}",
        text_of(&evicted)
    );
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_multi_mib_query_limit_100_refuses_before_output_allocation() {
    let fixture = Fixture::new();
    let path = fixture.path("huge_query.sqlite");
    seed_grouped_corpus(&path, 2, 1);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "huge_query.sqlite"}},
        "default_store": "a"
    })))
    .await;

    // A 9 MiB query with limit=100 (where continuation would be None) exceeds the shared
    // 16 MiB phase envelope when canonical + clone/canonical_json are accounted, and must
    // refuse BEFORE any owned output allocation (`grouped_output_allocations == 0`).
    let allocs_before = harness.adapter.seams().grouped_output_allocations();
    let huge_query = format!("river {}", "a".repeat(9 * 1024 * 1024));
    let err = harness
        .err(
            "search",
            json!({
                "query": huge_query,
                "mode": "text",
                "limit": 100,
                "max_tokens": 100_000,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(err["code"], "bad_argument", "multi-MiB query must refuse: {err}");
    assert!(
        err["message"].as_str().unwrap_or("").contains("16 MiB"),
        "expected 16 MiB envelope refusal: {err}"
    );
    assert_eq!(
        harness.adapter.seams().grouped_output_allocations(),
        allocs_before,
        "multi-MiB query must refuse BEFORE allocating owned output"
    );
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_oversized_canonical_entry_refuses_before_output_and_preserves_existing_frozen_contexts(
) {
    let fixture = Fixture::new();
    let path = fixture.path("entry_cap_frozen.sqlite");
    seed_provenanced_grouped_store(&path, "alpha", 4, 2);

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "entry_cap_frozen.sqlite", "scope": "alpha"}},
        "default_store": "a"
    })))
    .await;

    // 1. Fill the 256-slot frozen_context LRU for ("a", "alpha") and keep handle #0 (the oldest).
    let first_mint = harness
        .ok(
            "search",
            json!({
                "query": "river",
                "mode": "text",
                "limit": 1,
                "as_of": 1_900_000_000,
                "freeze": true
            }),
        )
        .await;
    let oldest_frozen = first_mint["frozen_context"].as_str().unwrap().to_string();
    for i in 1..256_usize {
        let mint = harness
            .ok(
                "search",
                json!({
                    "query": "river",
                    "mode": "text",
                    "limit": 1,
                    "as_of": 1_900_000_000 + i as i64,
                    "freeze": true
                }),
            )
            .await;
        assert!(mint["frozen_context"].is_string());
    }

    // 2. Issue a grouped `freeze: true` search whose `canonical` query is > 1 MiB (~1.1 MiB)
    //    with limit=1 (needs a continuation -> EntryTooLarge!).
    //    - Must refuse BEFORE `on_grouped_output_alloc()` (`grouped_output_allocations == 0`)!
    //    - Must NOT call `put_frozen_context`, so `oldest_frozen` (slot #0 of 256) is NOT evicted!
    let allocs_before = harness.adapter.seams().grouped_output_allocations();
    let big_query = format!("river {}", "q".repeat(1_100_000));
    let err = harness
        .err(
            "search",
            json!({
                "query": big_query,
                "mode": "text",
                "limit": 1,
                "as_of": 1_900_010_000,
                "freeze": true,
                "max_tokens": 100_000,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(err["code"], "bad_argument", "oversized canonical continuation must refuse: {err}");
    assert_eq!(
        harness.adapter.seams().grouped_output_allocations(),
        allocs_before,
        "EntryTooLarge must refuse BEFORE allocating owned output"
    );

    // 3. Also issue a grouped `freeze: true` search that fails `max_tokens` (mandatory metadata overflow):
    //    must likewise NOT evict `oldest_frozen`!
    let budget_err = harness
        .err(
            "search",
            json!({
                "query": "river",
                "mode": "hybrid",
                "explain": true,
                "as_of": 1_900_020_000,
                "freeze": true,
                "max_tokens": 256,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(budget_err["code"], "bad_argument");
    assert_eq!(
        harness.adapter.seams().grouped_output_allocations(),
        allocs_before,
        "max_tokens refusal must not allocate owned output"
    );

    // 4. Verify `oldest_frozen` is STILL in the session (was NOT evicted by either refused freeze:true)!
    let reuse = harness
        .ok(
            "search",
            json!({
                "query": "river",
                "mode": "text",
                "limit": 1,
                "frozen_context": oldest_frozen
            }),
        )
        .await;
    assert_eq!(reuse["frozen_context"].as_str().unwrap(), oldest_frozen);
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_large_logical_id_explain_and_freeze_accurately_preflighted() {
    let fixture = Fixture::new();
    let path = fixture.path("large_ids.sqlite");
    {
        let engine = Engine::open(
            &path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap();
        engine.configure_projections(&[doc_projection()], &[]).unwrap();
        let mut ops = Vec::new();
        for d in 0..4_usize {
            let doc_id = format!("doc-{d:02}");
            let long_logical_id = format!("longid:{d:02}:{}", "k".repeat(4000));
            ops.push(ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                kind: "note".into(),
                body: format!("river crossing large logical id doc {d}"),
                source_id: SourceId::new(format!("src:{doc_id}")).unwrap(),
                logical_id: Some(long_logical_id),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props_doc(&doc_id)),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("rev-{d}")).unwrap(),
                    SourceVersionId::new(format!("sv-{d}")).unwrap(),
                ),
            }));
        }
        engine.actuate(ActuationBatchV1::new("seed-large-ids", ops).unwrap()).unwrap();
        engine.close().unwrap();
    }

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "large_ids.sqlite", "scope": "alpha"}},
        "default_store": "a"
    })))
    .await;

    // Exercises exact planned_grouped_page_bytes with >4 KiB logical_ids + explain=true + freeze=true
    // (each hit needs >8 KiB for Hit.reference + PerHitOut.reference + evidence_ref, far above 512 B!).
    let page1 = harness
        .ok(
            "search",
            json!({
                "query": "river",
                "mode": "hybrid",
                "limit": 2,
                "explain": true,
                "freeze": true,
                "max_tokens": 50_000,
                "collapse": {"collapse_by": "doc_id"}
            }),
        )
        .await;
    assert_eq!(page1["results"].as_array().unwrap().len(), 2);
    assert!(page1["results"][0]["ref"].as_str().unwrap().len() > 4000);
    assert!(page1["results"][0]["evidence_ref"].is_string());
    assert!(page1["explanation"]["per_hit"].as_array().unwrap().len() == 2);
    let cont = page1["continuation"].as_str().unwrap().to_string();
    let page2 = harness.ok("search", json!({"continuation": cont, "max_tokens": 50_000})).await;
    assert_eq!(page2["results"].as_array().unwrap().len(), 2);
    assert!(page2["continuation"].is_null());
    harness.shutdown().await;
}
