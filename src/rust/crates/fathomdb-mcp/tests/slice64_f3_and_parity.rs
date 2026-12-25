//! Slice 64 (`MCP-F3-PREDICATES-AND-PARITY`, `seq-457`) real-DB differential and
//! adversarial integration suite.
//!
//! Zero DB mocking: every test hits real SQLite-backed `fathomdb_sdk::Engine`
//! databases through the live MCP adapter (`Harness`) and validates every
//! `structuredContent` response against Draft 2020-12 `outputSchema`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use common::{text_of, Fixture, Harness};
use fathomdb_sdk::{
    graph, ActuationBatchV1, ActuationOperationV1, ActuationOutcomeV1, ArtifactRevisionId,
    CanonicalHash, CollapseOptions, Engine, EvidenceSearchRequestV1, GraphExpandRequestV1,
    GraphReadContextV1, GraphSeedV1, IdSpace, InitialState, OpenOptions, PreparedWrite,
    ProjectionRole, ProjectionSpec, PropertyComparisonOp, PropertyEntityClass, PropertyPredicate,
    PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1, ReadView, ScopePolicy,
    SearchFilter, SearchFilterArg, SearchHit, SearchOptions, SourceId, SourceLocator,
    SourceRevisionId, SourceVersionId, TextSearchOptions, TraversalDirection, WriteProvenanceV1,
};
use serde_json::{json, Value};

fn assert_hits_and_scores_match(mcp_resp: &Value, sdk_hits: &[SearchHit], label: &str) {
    let mcp_results = mcp_resp["results"].as_array().expect("mcp results array");
    let mcp_refs: Vec<String> =
        mcp_results.iter().map(|h| h["ref"].as_str().expect("ref").to_string()).collect();
    let sdk_refs: Vec<String> = sdk_hits.iter().map(|h| h.id.to_prefixed()).collect();
    assert_eq!(mcp_refs, sdk_refs, "{label}: refs mismatch");
    for (idx, (m, s)) in mcp_results.iter().zip(sdk_hits.iter()).enumerate() {
        let m_score = m["score"].as_f64().expect("mcp score f64");
        assert!(
            (m_score - s.score).abs() <= 1e-9,
            "{label}[{idx}]: score mismatch mcp={m_score} sdk={}",
            s.score
        );
    }
}

fn assert_all_fetch_items_are_records(resp: &Value, expected_len: usize, label: &str) {
    let items = resp["items"].as_array().expect("fetch items array");
    assert_eq!(items.len(), expected_len, "{label}: unexpected item count: {resp}");
    for (idx, item) in items.iter().enumerate() {
        assert!(
            item.get("record").is_some() && item.get("error").is_none(),
            "{label}[{idx}]: expected record without error: {item}"
        );
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn prop_node_op(
    logical_id: &str,
    kind: &str,
    body: &str,
    props: BTreeMap<String, PropertyValue>,
) -> ActuationOperationV1 {
    ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: SourceId::new("slice64:fixture").expect("source id"),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(props),
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(format!("rev-{logical_id}")).unwrap(),
            SourceVersionId::new(format!("sv-{logical_id}")).unwrap(),
        ),
    })
}

#[allow(clippy::too_many_arguments)]
fn prop_edge_op(
    logical_id: &str,
    kind: &str,
    from: &str,
    to: &str,
    source_rev_id: &str,
    source_ver_id: &str,
    source_body_hash: &CanonicalHash,
    props: BTreeMap<String, PropertyValue>,
) -> ActuationOperationV1 {
    ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
        kind: kind.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        source_id: SourceId::new("slice64:fixture").expect("source id"),
        logical_id: Some(logical_id.to_string()),
        body: Some(format!("edge evidence {logical_id}")),
        t_valid: None,
        t_invalid: None,
        confidence: Some(0.9),
        extractor_model_id: None,
        temporal_fallback: None,
        properties: Some(props),
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new(format!("rev-{logical_id}")).unwrap(),
            SourceVersionId::new(source_ver_id).unwrap(),
            SourceRevisionId::new(source_rev_id).unwrap(),
            SourceLocator::whole_body(),
            source_body_hash.clone(),
        ),
    })
}

fn seed_f3_search_db(path: &Path) {
    let engine = Engine::open(path, OpenOptions::default()).expect("open f3 search db");
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "doc_id".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "tier".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "score_f".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "rank_i".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "active_b".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure filterable projections");

    let ops = vec![
        prop_node_op(
            "n0",
            "note",
            "river delta alpha benchmark record zero",
            BTreeMap::from([
                ("doc_id".into(), PropertyValue::String("d0".into())),
                ("tier".into(), PropertyValue::String("gold".into())),
                ("rank_i".into(), PropertyValue::Int(1)),
                ("score_f".into(), PropertyValue::Float(0.0)),
                ("active_b".into(), PropertyValue::Bool(true)),
            ]),
        ),
        prop_node_op(
            "n1",
            "note",
            "river delta beta benchmark record one",
            BTreeMap::from([
                ("doc_id".into(), PropertyValue::String("d0".into())),
                ("tier".into(), PropertyValue::String("silver".into())),
                ("rank_i".into(), PropertyValue::Int(2)),
                ("score_f".into(), PropertyValue::Float(1.0)),
                ("active_b".into(), PropertyValue::Bool(true)),
            ]),
        ),
        prop_node_op(
            "n2",
            "note",
            "river delta gamma benchmark record two",
            BTreeMap::from([
                ("doc_id".into(), PropertyValue::String("d1".into())),
                ("tier".into(), PropertyValue::String("bronze".into())),
                ("rank_i".into(), PropertyValue::Int(3)),
                ("score_f".into(), PropertyValue::Float(2.5)),
                ("active_b".into(), PropertyValue::Bool(false)),
            ]),
        ),
        prop_node_op(
            "n3",
            "note",
            "river delta epsilon benchmark record three",
            BTreeMap::from([
                ("doc_id".into(), PropertyValue::String("d2".into())),
                ("tier".into(), PropertyValue::String("gold".into())),
                ("rank_i".into(), PropertyValue::Int(10)),
                ("score_f".into(), PropertyValue::Float(-0.0)),
                ("active_b".into(), PropertyValue::Bool(false)),
            ]),
        ),
        prop_node_op(
            "n4",
            "note",
            "river delta omega benchmark record four",
            BTreeMap::from([
                ("doc_id".into(), PropertyValue::String("d3".into())),
                ("tier".into(), PropertyValue::String("platinum".into())),
                // Intentionally Float(1.0) on `rank_i` to prove Int(1) vs Float(1.0) separation!
                ("rank_i".into(), PropertyValue::Float(1.0)),
                ("score_f".into(), PropertyValue::Float(1.0)),
                ("active_b".into(), PropertyValue::Bool(true)),
            ]),
        ),
    ];
    let receipt = engine
        .actuate(ActuationBatchV1::new("seed-f3-search", ops).unwrap())
        .expect("actuate f3 search nodes");
    assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
    engine.close().expect("close f3 search db");
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_search_f3_differential_sdk_parity_across_text_hybrid_grouped_and_frozen() {
    let fixture = Fixture::new();
    let db_path = fixture.path("f3_search.sqlite");
    seed_f3_search_db(&db_path);

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "f3_search.sqlite"}},
        "default_store": "a"
    })))
    .await;

    // 1. Differential parity: depth-2 nested OR + AND + IN (String/Int/Float/Bool) + Compare + -0.0
    let mcp_preds = json!([
        {
            "op": "or",
            "predicates": [
                {
                    "op": "and",
                    "predicates": [
                        {"key": "tier", "op": "in", "values": ["silver", "gold"]},
                        {"key": "active_b", "op": "in", "values": [true]}
                    ]
                },
                {"key": "score_f", "op": "eq", "value": -0.0},
                {"key": "rank_i", "op": "in", "values": [3]}
            ]
        }
    ]);
    let sdk_preds = vec![PropertyPredicate::or(vec![
        PropertyPredicate::and(vec![
            PropertyPredicate::in_list(
                "tier",
                vec![PropertyValue::String("gold".into()), PropertyValue::String("silver".into())],
            ),
            PropertyPredicate::in_list("active_b", vec![PropertyValue::Bool(true)]),
        ]),
        PropertyPredicate::compare("score_f", PropertyComparisonOp::Eq, PropertyValue::Float(-0.0)),
        PropertyPredicate::in_list("rank_i", vec![PropertyValue::Int(3)]),
    ])];

    let pinned_as_of = 1_900_000_000_i64;
    let view = ReadView { valid_as_of: Some(pinned_as_of), ..ReadView::default() };

    let engine = Engine::open_readonly(&db_path, OpenOptions::default()).expect("open ro oracle");

    // 1. Ungrouped text mode parity (refs + scores)
    let mcp_text = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "as_of": pinned_as_of,
                "property_predicates": mcp_preds
            }),
        )
        .await;
    let mut text_opts = TextSearchOptions::default();
    text_opts.view = view;
    text_opts.limit = 10;
    let mut filter = SearchFilter::default();
    filter.property_predicates = sdk_preds.clone();
    text_opts.filter = Some(filter.clone());
    let sdk_text = engine.search_text_only("river delta", text_opts).expect("sdk text search");
    assert_hits_and_scores_match(&mcp_text, &sdk_text.results, "ungrouped text F3");
    assert_eq!(
        common::refs(&mcp_text).into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["l:n0".into(), "l:n1".into(), "l:n2".into(), "l:n3".into()])
    );

    // 2. Ungrouped hybrid mode parity (refs + scores)
    let mcp_hybrid = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "as_of": pinned_as_of,
                "property_predicates": mcp_preds
            }),
        )
        .await;
    let mut hyb_opts = SearchOptions::default();
    hyb_opts.view = view;
    hyb_opts.limit = 10;
    hyb_opts.filter = Some(SearchFilterArg::Search(filter.clone()));
    let sdk_hybrid = engine.search("river delta", hyb_opts).expect("sdk hybrid search");
    assert_hits_and_scores_match(&mcp_hybrid, &sdk_hybrid.results, "ungrouped hybrid F3");

    // 3. Ungrouped frozen (`freeze: true`) parity against `engine.search_with_evidence` + non-vacuous fetch
    let mcp_frozen = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "as_of": pinned_as_of,
                "freeze": true,
                "property_predicates": mcp_preds
            }),
        )
        .await;
    let sdk_rc = ReadContextV1::new(view, filter.clone()).expect("sdk read context");
    let sdk_frozen_ctx = engine.freeze_read_context(&sdk_rc).expect("sdk freeze context");
    let sdk_ev_req =
        EvidenceSearchRequestV1::new("river delta".to_string(), sdk_frozen_ctx.clone())
            .with_limit(10);
    let sdk_frozen = engine.search_with_evidence(&sdk_ev_req).expect("sdk frozen evidence search");
    assert_hits_and_scores_match(
        &mcp_frozen,
        &sdk_frozen.search_result.results,
        "ungrouped frozen F3",
    );
    let frozen_handle = mcp_frozen["frozen_context"].as_str().expect("frozen_context").to_string();
    let ev_refs: Vec<String> = mcp_frozen["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["evidence_ref"].as_str().expect("evidence_ref").to_string())
        .collect();
    let fetched = harness
        .ok("fetch", json!({"frozen_context": frozen_handle, "evidence_refs": ev_refs}))
        .await;
    assert_all_fetch_items_are_records(&fetched, 4, "ungrouped frozen evidence fetch");

    // 4. Grouped (`collapse`) text parity (refs + scores)
    let collapse_opts = CollapseOptions::new("doc_id").unwrap().with_max_per_group(1).unwrap();
    let mcp_grouped_text = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "as_of": pinned_as_of,
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": mcp_preds
            }),
        )
        .await;
    let mut grp_text_opts = TextSearchOptions::default();
    grp_text_opts.view = view;
    grp_text_opts.limit = 100;
    grp_text_opts.collapse = Some(collapse_opts.clone());
    grp_text_opts.filter = Some(filter.clone());
    let sdk_grouped_text =
        engine.search_text_only("river delta", grp_text_opts).expect("sdk grouped text");
    assert_hits_and_scores_match(&mcp_grouped_text, &sdk_grouped_text.results, "grouped text F3");
    // n0 and n1 share doc_id=d0 so max_per_group=1 collapses 4 matching rows to 3 groups!
    assert_eq!(mcp_grouped_text["grouping"]["returned_groups"], 3);
    assert_eq!(mcp_grouped_text["grouping"]["returned_rows"], 3);

    // 5. Grouped (`collapse`) hybrid parity (refs + scores)
    let mcp_grouped_hybrid = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "as_of": pinned_as_of,
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": mcp_preds
            }),
        )
        .await;
    let mut grp_hyb_opts = SearchOptions::default();
    grp_hyb_opts.view = view;
    grp_hyb_opts.limit = 100;
    grp_hyb_opts.collapse = Some(collapse_opts.clone());
    grp_hyb_opts.filter = Some(SearchFilterArg::Search(filter.clone()));
    let sdk_grouped_hybrid =
        engine.search("river delta", grp_hyb_opts).expect("sdk grouped hybrid");
    assert_hits_and_scores_match(
        &mcp_grouped_hybrid,
        &sdk_grouped_hybrid.results,
        "grouped hybrid F3",
    );
    assert_eq!(mcp_grouped_hybrid["grouping"]["returned_groups"], 3);
    assert_eq!(mcp_grouped_hybrid["grouping"]["returned_rows"], 3);

    // 6. Grouped (`collapse`) frozen (`freeze: true`) parity against `engine.search_with_evidence`
    let mcp_grouped_frozen = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "as_of": pinned_as_of,
                "freeze": true,
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": mcp_preds
            }),
        )
        .await;
    let mut sdk_grp_ev_req =
        EvidenceSearchRequestV1::new("river delta".to_string(), sdk_frozen_ctx).with_limit(100);
    sdk_grp_ev_req.collapse = Some(collapse_opts);
    let sdk_grouped_frozen =
        engine.search_with_evidence(&sdk_grp_ev_req).expect("sdk grouped frozen evidence");
    assert_hits_and_scores_match(
        &mcp_grouped_frozen,
        &sdk_grouped_frozen.search_result.results,
        "grouped frozen F3",
    );
    assert_eq!(mcp_grouped_frozen["grouping"]["returned_groups"], 3);
    let grp_frozen_handle =
        mcp_grouped_frozen["frozen_context"].as_str().expect("grouped frozen_context").to_string();
    let grp_ev_refs: Vec<String> = mcp_grouped_frozen["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["evidence_ref"].as_str().expect("grouped evidence_ref").to_string())
        .collect();
    let grp_fetched = harness
        .ok("fetch", json!({"frozen_context": grp_frozen_handle, "evidence_refs": grp_ev_refs}))
        .await;
    assert_all_fetch_items_are_records(&grp_fetched, 3, "grouped frozen evidence fetch");

    // Int(1) vs Float(1.0): matches SDK numeric evaluation identically, keeps distinct canonical
    // response_ids (`Int(1)` vs `Float(1.0)`), and rejects mixed `[1, 1.0]` in `in`.
    let int_hit = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "as_of": pinned_as_of,
                "property_predicates": [{"key": "rank_i", "op": "eq", "value": 1}]
            }),
        )
        .await;
    let mut int_opts = TextSearchOptions::default();
    int_opts.view = view;
    int_opts.limit = 10;
    let mut int_filter = SearchFilter::default();
    int_filter.property_predicates =
        vec![PropertyPredicate::compare("rank_i", PropertyComparisonOp::Eq, PropertyValue::Int(1))];
    int_opts.filter = Some(int_filter);
    let sdk_int = engine.search_text_only("river delta", int_opts).expect("sdk int eq");
    assert_eq!(
        common::refs(&int_hit),
        sdk_int.results.iter().map(|h| h.id.to_prefixed()).collect::<Vec<_>>()
    );

    let float_hit = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "as_of": pinned_as_of,
                "property_predicates": [{"key": "rank_i", "op": "eq", "value": 1.0}]
            }),
        )
        .await;
    let mut flt_opts = TextSearchOptions::default();
    flt_opts.view = view;
    flt_opts.limit = 10;
    let mut flt_filter = SearchFilter::default();
    flt_filter.property_predicates = vec![PropertyPredicate::compare(
        "rank_i",
        PropertyComparisonOp::Eq,
        PropertyValue::Float(1.0),
    )];
    flt_opts.filter = Some(flt_filter);
    let sdk_flt = engine.search_text_only("river delta", flt_opts).expect("sdk float eq");
    assert_eq!(
        common::refs(&float_hit),
        sdk_flt.results.iter().map(|h| h.id.to_prefixed()).collect::<Vec<_>>()
    );
    assert_ne!(
        int_hit["response_id"], float_hit["response_id"],
        "Int(1) and Float(1.0) must remain canonically distinct in handle hashes"
    );
    let mixed_in_err = harness
        .err(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "property_predicates": [{"key": "rank_i", "op": "in", "values": [1, 1.0]}]
            }),
        )
        .await;
    assert_eq!(mixed_in_err["code"], "bad_argument");

    // Float `in` list with -0.0 matches both n0 (+0.0) and n3 (-0.0)
    let float_in = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "as_of": pinned_as_of,
                "property_predicates": [{"key": "score_f", "op": "in", "values": [-0.0, 2.5]}]
            }),
        )
        .await;
    assert_eq!(
        common::refs(&float_in).into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["l:n0".into(), "l:n2".into(), "l:n3".into()])
    );

    engine.close().expect("close oracle");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_search_f3_continuation_and_canonical_handle_hashing() {
    let fixture = Fixture::new();
    let db_path = fixture.path("f3_cont.sqlite");
    seed_f3_search_db(&db_path);

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "f3_cont.sqlite"}},
        "default_store": "a"
    })))
    .await;

    let pinned = 1_900_000_000_i64;
    // Equivalent reordered `in` lists and `-0.0` vs `+0.0` MUST produce identical response_id and continuation!
    let p1 = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "limit": 2,
                "as_of": pinned,
                "property_predicates": [
                    {"op": "or", "predicates": [
                        {"key": "tier", "op": "in", "values": ["silver", "gold", "bronze"]},
                        {"key": "score_f", "op": "eq", "value": -0.0}
                    ]}
                ]
            }),
        )
        .await;
    let p1_reordered = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "limit": 2,
                "as_of": pinned,
                "property_predicates": [
                    {"op": "or", "predicates": [
                        {"key": "score_f", "op": "eq", "value": 0.0},
                        {"key": "tier", "op": "in", "values": ["bronze", "gold", "silver", "gold"]}
                    ]}
                ]
            }),
        )
        .await;
    assert_eq!(p1["response_id"], p1_reordered["response_id"]);
    assert_eq!(p1["continuation"], p1_reordered["continuation"]);

    // Distinct predicate tree yields distinct response_id
    let p1_distinct = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "limit": 2,
                "as_of": pinned,
                "property_predicates": [
                    {"op": "and", "predicates": [
                        {"key": "tier", "op": "in", "values": ["silver", "gold", "bronze"]},
                        {"key": "score_f", "op": "eq", "value": 0.0}
                    ]}
                ]
            }),
        )
        .await;
    assert_ne!(p1["response_id"], p1_distinct["response_id"]);

    // Continuation call rejects property_predicates (and property_predicates: null)
    let cont = p1["continuation"].as_str().expect("continuation handle").to_string();
    for bad in [
        json!({"continuation": &cont, "property_predicates": []}),
        json!({"continuation": &cont, "property_predicates": null}),
        json!({"continuation": &cont, "include_timings": true}),
        json!({"continuation": &cont, "include_timings": null}),
    ] {
        let err = harness.err("search", bad).await;
        assert_eq!(err["class"], "invalid_request");
        assert_eq!(err["code"], "bad_argument");
    }

    // Valid ungrouped continuation preserves exact predicates across pages (4 total: n0,n1,n2,n3)
    let p2 = harness.ok("search", json!({"continuation": &cont})).await;
    let mut all_ungrouped: Vec<String> = common::refs(&p1);
    all_ungrouped.extend(common::refs(&p2));
    assert_eq!(
        all_ungrouped.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["l:n0".into(), "l:n1".into(), "l:n2".into(), "l:n3".into()])
    );

    // Valid grouped continuation preserves exact predicates across pages (3 groups: d0,d1,d2)
    let gp1 = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "limit": 2,
                "as_of": pinned,
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": [
                    {"key": "tier", "op": "in", "values": ["gold", "silver", "bronze"]}
                ]
            }),
        )
        .await;
    let gcont = gp1["continuation"].as_str().expect("grouped continuation").to_string();
    let gp2 = harness.ok("search", json!({"continuation": &gcont})).await;
    let mut all_grouped = common::refs(&gp1);
    all_grouped.extend(common::refs(&gp2));
    assert_eq!(all_grouped.len(), 3);
    assert!(!all_grouped.contains(&"l:n4".to_string()), "platinum n4 must stay excluded on replay");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_collapse_f3_ceilings_fail_closed_without_mutating_session_or_frozen_context() {
    let fixture = Fixture::new();
    let db_path = fixture.path("f3_ceilings.sqlite");
    seed_f3_search_db(&db_path);

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "f3_ceilings.sqlite"}},
        "default_store": "a"
    })))
    .await;

    // Mint a valid frozen_context before testing ceiling refusals; it must survive untouched.
    let seeded_frozen = harness.ok("search", json!({"query": "river delta", "freeze": true})).await;
    let frozen_handle =
        seeded_frozen["frozen_context"].as_str().expect("minted frozen_context").to_string();

    // Case A: 49,152 B preflight working bound (`collapse/sources.rs:311`)
    let big_vals: Vec<String> = (0..10).map(|i| format!("v{i:02}_{}", "x".repeat(1000))).collect();
    let err_preflight = harness
        .err(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": [
                    {"key": "tier", "op": "in", "values": big_vals}
                ]
            }),
        )
        .await;
    assert_eq!(err_preflight["class"], "invalid_request");
    assert_eq!(err_preflight["code"], "bad_argument");
    assert_eq!(err_preflight["detail"], "InvalidArgumentError");
    assert_eq!(err_preflight["category"], "caller");
    assert_eq!(err_preflight["is_retryable"], false);

    // Case B: 16,384 B SQL/params working bound with preflight upper <= 49,152 B
    // 4 `In` predicates x 64 distinct 1-2 B ASCII strings on declared filterable keys = 256 binds (<= 512)
    let filterable_keys = ["tier", "doc_id", "tier", "doc_id"];
    let mut four_ins = Vec::new();
    for (g, key) in filterable_keys.iter().enumerate() {
        let vals: Vec<String> = (0..64).map(|i| format!("{g}{:x}", i)).collect();
        four_ins.push(json!({"key": key, "op": "in", "values": vals}));
    }
    let err_sql_params = harness
        .err(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": four_ins
            }),
        )
        .await;
    assert_eq!(err_sql_params["class"], "invalid_request");
    assert_eq!(err_sql_params["code"], "bad_argument");
    assert_eq!(err_sql_params["detail"], "InvalidArgumentError");
    assert_eq!(err_sql_params["category"], "caller");
    assert_eq!(err_sql_params["is_retryable"], false);

    // Case C1: >= 8 MiB `property_predicates` payload hits 16 MiB pre-acquire grouped envelope cap
    // (`tools.rs:1409`) BEFORE acquiring the store (adapter-synthesized error -> `detail` absent).
    let huge_str = "m".repeat(4_500_000);
    let err_envelope = harness
        .err(
            "search",
            json!({
                "query": "river delta",
                "mode": "text",
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1},
                "property_predicates": [
                    {"key": "a", "op": "eq", "value": &huge_str},
                    {"key": "b", "op": "eq", "value": &huge_str}
                ]
            }),
        )
        .await;
    assert_eq!(err_envelope["class"], "invalid_request");
    assert_eq!(err_envelope["code"], "bad_argument");
    assert!(
        err_envelope.get("detail").is_none(),
        "pre-acquire envelope refusal must not touch SDK: {err_envelope}"
    );

    // Existing frozen_context remains intact and usable after all refusals.
    let reused = harness
        .ok("search", json!({"query": "river delta", "frozen_context": frozen_handle}))
        .await;
    assert!(!reused["results"].as_array().unwrap().is_empty());

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_expand_f3_predicates_pagination_and_cursor_binding() {
    let fixture = Fixture::new();
    let db_path = fixture.path("f3_expand.sqlite");
    {
        let engine = Engine::open(&db_path, OpenOptions::default()).expect("open expand db");
        let seed_body = "seed root";
        let seed_hash = CanonicalHash::sha256(sha256_hex(seed_body.as_bytes())).unwrap();
        let mut ops = vec![
            prop_node_op(
                "seed",
                "hub",
                seed_body,
                BTreeMap::from([("tier".into(), PropertyValue::String("root".into()))]),
            ),
            // Intermediate hop node intentionally FAILS target_predicates (`tier = "transit"`),
            // proving multi-hop traversal passes through it to reach qualifying hop-2 targets!
            prop_node_op(
                "mid",
                "relay",
                "intermediate transit node",
                BTreeMap::from([("tier".into(), PropertyValue::String("transit".into()))]),
            ),
            prop_edge_op(
                "e-seed-mid",
                "hop",
                "seed",
                "mid",
                "rev-seed",
                "sv-seed",
                &seed_hash,
                BTreeMap::from([
                    ("weight".into(), PropertyValue::Int(10)),
                    ("channel".into(), PropertyValue::String("fast".into())),
                ]),
            ),
        ];
        // 5 qualifying hop-2 leaves + 2 disqualified by edge_predicate + 2 disqualified by target_predicate
        for i in 0..5 {
            let id = format!("leaf-{i}");
            ops.push(prop_node_op(
                &id,
                "doc",
                &format!("qualifying leaf {i}"),
                BTreeMap::from([
                    (
                        "tier".into(),
                        PropertyValue::String(if i % 2 == 0 { "gold" } else { "silver" }.into()),
                    ),
                    ("rank".into(), PropertyValue::Int(i)),
                ]),
            ));
            ops.push(prop_edge_op(
                &format!("e-mid-{i}"),
                "hop",
                "mid",
                &id,
                "rev-seed",
                "sv-seed",
                &seed_hash,
                BTreeMap::from([
                    ("weight".into(), PropertyValue::Int(5 + i)),
                    ("channel".into(), PropertyValue::String("fast".into())),
                ]),
            ));
        }
        ops.push(prop_node_op(
            "bad-edge-leaf",
            "doc",
            "blocked by edge predicate",
            BTreeMap::from([("tier".into(), PropertyValue::String("gold".into()))]),
        ));
        ops.push(prop_edge_op(
            "e-mid-bad-edge",
            "hop",
            "mid",
            "bad-edge-leaf",
            "rev-seed",
            "sv-seed",
            &seed_hash,
            BTreeMap::from([
                ("weight".into(), PropertyValue::Int(1)),
                ("channel".into(), PropertyValue::String("slow".into())),
            ]),
        ));
        ops.push(prop_node_op(
            "bad-target-leaf",
            "doc",
            "blocked by target predicate",
            BTreeMap::from([("tier".into(), PropertyValue::String("bronze".into()))]),
        ));
        ops.push(prop_edge_op(
            "e-mid-bad-target",
            "hop",
            "mid",
            "bad-target-leaf",
            "rev-seed",
            "sv-seed",
            &seed_hash,
            BTreeMap::from([
                ("weight".into(), PropertyValue::Int(9)),
                ("channel".into(), PropertyValue::String("fast".into())),
            ]),
        ));
        let receipt = engine
            .actuate(ActuationBatchV1::new("seed-f3-expand", ops).unwrap())
            .expect("actuate graph");
        assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
        engine.close().expect("close graph");
    }

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "f3_expand.sqlite"}},
        "default_store": "a"
    })))
    .await;

    let edge_preds_json = json!([
        {"key": "weight", "op": "gte", "value": 5},
        {"key": "channel", "op": "in", "values": ["fast"]}
    ]);
    let target_preds_json = json!([
        {"key": "tier", "op": "in", "values": ["silver", "gold"]}
    ]);
    let target_preds_reordered = json!([
        {"key": "tier", "op": "in", "values": ["gold", "silver", "gold"]}
    ]);

    // Differential check against direct SDK graph::expand
    let ro = Engine::open_readonly(&db_path, OpenOptions::default()).expect("open ro");
    let sdk_req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("seed")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        },
        2,
        50,
        10_000,
    )
    .with_edge_predicates(vec![
        PropertyPredicate::compare("weight", PropertyComparisonOp::Gte, PropertyValue::Int(5)),
        PropertyPredicate::in_list("channel", vec![PropertyValue::String("fast".into())]),
    ])
    .with_target_predicates(vec![PropertyPredicate::in_list(
        "tier",
        vec![PropertyValue::String("gold".into()), PropertyValue::String("silver".into())],
    )]);
    let sdk_out = graph::expand(&ro, &sdk_req).expect("sdk expand");
    let expected_refs: Vec<String> =
        sdk_out.targets.iter().map(|t| format!("l:{}", t.logical_id)).collect();
    assert_eq!(
        expected_refs.len(),
        5,
        "all 5 hop-2 qualifying leaves via transit mid: {expected_refs:?}"
    );
    ro.close().unwrap();

    // Paginate via MCP with limit=2 and include_evidence_refs=true; assert zero `fdbgc1.` leaks!
    let mut collected: Vec<String> = Vec::new();
    let mut ev_refs: Vec<String> = Vec::new();
    let p1 = harness
        .ok(
            "expand",
            json!({
                "refs": ["l:seed"],
                "max_depth": 2,
                "limit": 2,
                "edge_predicates": edge_preds_json,
                "target_predicates": target_preds_json,
                "include_evidence_refs": true
            }),
        )
        .await;
    assert!(!p1.to_string().contains("fdbgc1."), "raw cursor leaked in p1");
    assert_eq!(p1["complete"], false);
    assert_eq!(p1["truncation_reason"], "result_limit");
    let c1 = p1["next_cursor"].as_str().expect("c1").to_string();
    let frozen_ctx = p1["frozen_context"].as_str().expect("frozen_context").to_string();
    for t in p1["targets"].as_array().unwrap() {
        collected.push(t["ref"].as_str().unwrap().to_string());
        ev_refs.push(t["graph_evidence_ref"].as_str().expect("graph_evidence_ref").to_string());
    }

    // Tampered / swapped predicates with valid cursor MUST fail closed BEFORE engine (no `detail`).
    for bad in [
        json!({
            "refs": ["l:seed"], "max_depth": 2, "limit": 2,
            "cursor": &c1, "frozen_context": &frozen_ctx,
            "edge_predicates": target_preds_json,
            "target_predicates": edge_preds_json,
            "include_evidence_refs": true
        }),
        json!({
            "refs": ["l:seed"], "max_depth": 2, "limit": 2,
            "cursor": &c1, "frozen_context": &frozen_ctx,
            "edge_predicates": edge_preds_json,
            "include_evidence_refs": true
        }),
        json!({
            "refs": ["l:seed"], "max_depth": 2, "limit": 2,
            "cursor": &c1, "frozen_context": &frozen_ctx,
            "edge_predicates": [{"key": "weight", "op": "gte", "value": 6}],
            "target_predicates": target_preds_json,
            "include_evidence_refs": true
        }),
    ] {
        let err = harness.err("expand", bad).await;
        assert_eq!(err["class"], "invalid_request");
        assert_eq!(err["code"], "bad_argument");
        assert!(
            err.get("detail").is_none(),
            "cursor predicate mismatch must fail pre-acquire: {err}"
        );
    }

    // Resume page 2 using canonically equivalent reordered `target_predicates`!
    let p2 = harness
        .ok(
            "expand",
            json!({
                "refs": ["l:seed"],
                "max_depth": 2,
                "limit": 2,
                "cursor": &c1,
                "frozen_context": &frozen_ctx,
                "edge_predicates": edge_preds_json,
                "target_predicates": target_preds_reordered,
                "include_evidence_refs": true
            }),
        )
        .await;
    assert!(!p2.to_string().contains("fdbgc1."));
    assert_eq!(p2["complete"], false);
    let c2 = p2["next_cursor"].as_str().expect("c2").to_string();
    for t in p2["targets"].as_array().unwrap() {
        collected.push(t["ref"].as_str().unwrap().to_string());
    }

    let p3 = harness
        .ok(
            "expand",
            json!({
                "refs": ["l:seed"],
                "max_depth": 2,
                "limit": 2,
                "cursor": &c2,
                "frozen_context": &frozen_ctx,
                "edge_predicates": edge_preds_json,
                "target_predicates": target_preds_json,
                "include_evidence_refs": true
            }),
        )
        .await;
    assert!(!p3.to_string().contains("fdbgc1."));
    assert_eq!(p3["complete"], true);
    assert!(p3.get("next_cursor").is_none());
    for t in p3["targets"].as_array().unwrap() {
        collected.push(t["ref"].as_str().unwrap().to_string());
    }

    assert_eq!(collected, expected_refs, "paginated F3 expand must match SDK order and full set");

    // Resolve graph evidence refs under the minted frozen_context (non-vacuous record assertions)
    let resolved = harness
        .ok("fetch", json!({"frozen_context": &frozen_ctx, "graph_evidence_refs": ev_refs}))
        .await;
    assert_all_fetch_items_are_records(&resolved, 2, "expand graph evidence fetch");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_orient_include_schema_opt_in_zero_byte_default_and_d01_isolation() {
    let fixture = Fixture::new();

    // 1. Store with > 200 distinct edge kinds + declared projections
    let many_edges_path = fixture.path("many_edges.sqlite");
    {
        let engine = Engine::open(&many_edges_path, OpenOptions::default()).unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "tier".into(),
                    roles: [ProjectionRole::Filterable, ProjectionRole::Searchable]
                        .into_iter()
                        .collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .unwrap();
        let mut writes =
            vec![common::node("hub", "node", "hub body"), common::node("dst", "node", "dst body")];
        for i in 0..205 {
            writes.push(common::edge(&format!("ek_{i:04}"), "hub", "dst"));
        }
        engine.write(&writes).unwrap();
        engine.close().unwrap();
    }

    // 2. Scoped store with tenant_a vs tenant_b edges
    let scoped_path = fixture.path("scoped_edges.sqlite");
    {
        let a = Engine::open(
            &scoped_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant_a")),
        )
        .unwrap();
        a.write(&[
            common::node("a1", "ak", "alpha 1"),
            common::node("a2", "ak", "alpha 2"),
            common::edge("alpha_edge", "a1", "a2"),
        ])
        .unwrap();
        a.close().unwrap();

        let b = Engine::open(
            &scoped_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant_b")),
        )
        .unwrap();
        b.write(&[
            common::node("b1", "bk", "beta 1"),
            common::node("b2", "bk", "beta 2"),
            common::edge("secret_beta_edge_kind", "b1", "b2"),
        ])
        .unwrap();
        b.close().unwrap();
    }

    // Test both structured and compact text modes
    let harness_struct = Harness::start(fixture.config(json!({
        "stores": {
            "many": {"path": "many_edges.sqlite"},
            "scoped": {"path": "scoped_edges.sqlite", "scope": "tenant_a"}
        },
        "default_store": "many"
    })))
    .await;

    let def_omitted = harness_struct.ok("orient", json!({})).await;
    let def_false = harness_struct.ok("orient", json!({"include_schema": false})).await;
    assert!(def_omitted.get("schema").is_none());
    assert!(def_false.get("schema").is_none());
    // Compare serialized length with validity_instant normalized -> exact 0 B delta.
    let mut a_norm = def_omitted.clone();
    let mut b_norm = def_false.clone();
    a_norm["validity_instant"] = json!(0);
    b_norm["validity_instant"] = json!(0);
    a_norm["budget"]["used_tokens"] = json!(0);
    b_norm["budget"]["used_tokens"] = json!(0);
    assert_eq!(serde_json::to_string(&a_norm).unwrap(), serde_json::to_string(&b_norm).unwrap());

    // `include_schema: null` rejected
    let null_err = harness_struct.err("orient", json!({"include_schema": null})).await;
    assert_eq!(null_err["class"], "invalid_request");
    assert_eq!(null_err["code"], "bad_argument");

    // > 200 edge kinds reports partial / exact: false + declared property_keys
    let with_schema = harness_struct.ok("orient", json!({"include_schema": true})).await;
    assert_eq!(with_schema["schema"]["edge_kinds"]["status"], "partial");
    assert_eq!(with_schema["schema"]["edge_kinds"]["exact"], false);
    assert_eq!(with_schema["schema"]["edge_kinds"]["items"].as_array().unwrap().len(), 200);
    assert_eq!(with_schema["schema"]["property_keys"]["status"], "available");
    assert_eq!(with_schema["schema"]["property_keys"]["exact"], true);
    let pkeys = with_schema["schema"]["property_keys"]["items"].as_array().unwrap();
    let tier_key = pkeys.iter().find(|p| p["key"] == "tier").expect("tier property_key");
    assert_eq!(tier_key["entity_class"], "node");
    assert_eq!(tier_key["declared_filterable"], true);
    assert_eq!(tier_key["declared_searchable"], true);

    // Scoped store leaks zero tenant_b edge_kinds
    let scoped_schema =
        harness_struct.ok("orient", json!({"store": "scoped", "include_schema": true})).await;
    assert!(!scoped_schema.to_string().contains("secret_beta_edge_kind"));
    let ek_items = scoped_schema["schema"]["edge_kinds"]["items"].as_array().unwrap();
    assert_eq!(ek_items.len(), 1);
    assert_eq!(ek_items[0]["kind"], "alpha_edge");
    assert_eq!(ek_items[0]["count"], 1);
    assert_eq!(scoped_schema["schema"]["edge_kinds"]["exact"], true);
    harness_struct.shutdown().await;

    // Compact text mode: default has no `edge_kinds:`/`property_keys:`; opt-in emits both
    let mut text_cfg = fixture.config(json!({
        "stores": {"scoped": {"path": "scoped_edges.sqlite", "scope": "tenant_a"}},
        "default_store": "scoped"
    }));
    text_cfg.result_format = "text".into();
    let harness_text = Harness::start(text_cfg).await;
    let t_def = text_of(&harness_text.call("orient", json!({})).await);
    assert!(!t_def.contains("edge_kinds:"));
    assert!(!t_def.contains("property_keys:"));
    let t_opt = text_of(&harness_text.call("orient", json!({"include_schema": true})).await);
    assert!(t_opt.contains("\nedge_kinds: "));
    assert!(t_opt.contains("\nproperty_keys: "));
    assert!(!t_opt.contains("secret_beta_edge_kind"));
    harness_text.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_search_include_timings_opt_in_and_mr043_preservation() {
    let fixture = Fixture::new();
    let db_path = fixture.path("f3_timings.sqlite");
    seed_f3_search_db(&db_path);

    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "f3_timings.sqlite"}},
        "default_store": "a"
    })))
    .await;

    // Invalid combinations fail closed with bad_argument
    for bad in [
        json!({"query": "river", "mode": "hybrid", "include_timings": true}),
        json!({"query": "river", "mode": "hybrid", "explain": false, "include_timings": true}),
        json!({"query": "river", "mode": "text", "explain": true, "include_timings": true}),
        json!({"query": "river", "explain": true, "include_timings": true}),
        json!({"query": "river", "mode": "hybrid", "explain": true, "include_timings": null}),
    ] {
        let err = harness.err("search", bad).await;
        assert_eq!(err["class"], "invalid_request");
        assert_eq!(err["code"], "bad_argument");
    }

    let pinned = 1_900_000_000_i64;
    // Default explain: true omits timings_ms (MR-043 preserved)
    let without_timings = harness
        .ok(
            "search",
            json!({"query": "river delta", "mode": "hybrid", "explain": true, "as_of": pinned}),
        )
        .await;
    assert!(without_timings["explanation"]["trace"].get("timings_ms").is_none());

    // Opt-in include_timings: true emits all 11 finite >= 0.0 fields & keeps identical response_id
    let with_timings = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "explain": true,
                "include_timings": true,
                "as_of": pinned
            }),
        )
        .await;
    assert_eq!(with_timings["response_id"], without_timings["response_id"]);
    let timings =
        with_timings["explanation"]["trace"]["timings_ms"].as_object().expect("timings_ms object");
    let expected_keys = [
        "embed_wait_ms",
        "embed_compute_ms",
        "fts_node_ms",
        "fts_edge_ms",
        "vec_phase1_bit_ms",
        "vec_phase2_f32_ms",
        "graph_arm_ms",
        "fusion_ms",
        "rerank_ms",
        "snapshot_wait_ms",
        "total_tx_ms",
    ];
    assert_eq!(timings.len(), expected_keys.len());
    for key in expected_keys {
        let v = timings[key].as_f64().unwrap_or_else(|| panic!("missing float {key}"));
        assert!(v.is_finite() && v >= 0.0, "{key}={v}");
    }

    // Grouped hybrid search also respects opt-in include_timings
    let grp_with = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "explain": true,
                "include_timings": true,
                "as_of": pinned,
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1}
            }),
        )
        .await;
    assert!(grp_with["explanation"]["trace"]["timings_ms"].is_object());
    let grp_without = harness
        .ok(
            "search",
            json!({
                "query": "river delta",
                "mode": "hybrid",
                "explain": true,
                "as_of": pinned,
                "collapse": {"collapse_by": "doc_id", "max_per_group": 1}
            }),
        )
        .await;
    assert!(grp_without["explanation"]["trace"].get("timings_ms").is_none());

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_actuate_write_validation_zero_echo_and_put_latest_state_refusal() {
    let fixture = Fixture::new();
    let db_path = fixture.path("rw_wv.sqlite");
    {
        let engine = Engine::open(
            &db_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap();
        engine
            .write(&[PreparedWrite::AdminSchema {
                name: "checkpoints".to_string(),
                kind: "latest_state".to_string(),
                schema_json:
                    r#"{"type":"object","required":["step"],"properties":{"step":{"type":"integer"}},"additionalProperties":false}"#
                        .to_string(),
                retention_json: "{}".to_string(),
            }])
            .unwrap();
        engine.close().unwrap();
    }

    let harness = Harness::start(fixture.config(json!({
        "stores": {"w": {"path": "rw_wv.sqlite", "allow_writes": true, "scope": "alpha"}},
        "default_store": "w"
    })))
    .await;

    const SENTINEL: &str = "S64_ZERO_ECHO_SENTINEL_44901";

    // 1. PutCanonicalNode with NUL in property key -> WriteValidationError { field: "properties", reason: "invalid_property_key" }
    let key_err = harness
        .err(
            "actuate",
            json!({
                "operation_id": "s64-wv-key",
                "operations": [{
                    "op": "put_canonical_node",
                    "kind": "note",
                    "body": SENTINEL,
                    "source_id": "slice64:wv",
                    "logical_id": format!("id-{SENTINEL}"),
                    "properties": { format!("k\0{SENTINEL}"): "ok" },
                    "artifact_revision_id": "rev-1",
                    "source_version_id": "sv-1"
                }]
            }),
        )
        .await;
    assert_eq!(key_err["class"], "invalid_request");
    assert_eq!(key_err["code"], "bad_argument");
    assert_eq!(key_err["detail"], "WriteValidationError");
    assert_eq!(key_err["category"], "caller");
    assert_eq!(key_err["is_retryable"], false);
    assert_eq!(
        key_err["validation"],
        json!({"field": "properties", "reason": "invalid_property_key"})
    );
    assert!(!key_err.to_string().contains(SENTINEL));

    // 2. PutDerivedNode with \x1e in property string value -> WriteValidationError { field: "properties", reason: "invalid_property_value" }
    let val_err = harness
        .err(
            "actuate",
            json!({
                "operation_id": "s64-wv-val",
                "operations": [{
                    "op": "put_derived_node",
                    "kind": "note",
                    "body": SENTINEL,
                    "source_id": "slice64:wv",
                    "logical_id": format!("did-{SENTINEL}"),
                    "properties": { "tag": format!("bad\x1e{SENTINEL}") },
                    "artifact_revision_id": "rev-2",
                    "source_version_id": "sv-2",
                    "source_revision_id": "srev-2",
                    "canonical_source_hash": "a".repeat(64)
                }]
            }),
        )
        .await;
    assert_eq!(val_err["code"], "bad_argument");
    assert_eq!(val_err["detail"], "WriteValidationError");
    assert_eq!(val_err["category"], "caller");
    assert_eq!(val_err["is_retryable"], false);
    assert_eq!(
        val_err["validation"],
        json!({"field": "properties", "reason": "invalid_property_value"})
    );
    assert!(!val_err.to_string().contains(SENTINEL));

    // 3. PutDerivedEdge with empty property key -> WriteValidationError { field: "properties", reason: "invalid_property_key" }
    let edge_err = harness
        .err(
            "actuate",
            json!({
                "operation_id": "s64-wv-edge",
                "operations": [{
                    "op": "put_derived_edge",
                    "kind": "link",
                    "from": "a",
                    "to": "b",
                    "source_id": "slice64:wv",
                    "properties": { "": SENTINEL },
                    "artifact_revision_id": "rev-3",
                    "source_version_id": "sv-3",
                    "source_revision_id": "srev-3",
                    "canonical_source_hash": "b".repeat(64)
                }]
            }),
        )
        .await;
    assert_eq!(edge_err["code"], "bad_argument");
    assert_eq!(edge_err["detail"], "WriteValidationError");
    assert_eq!(edge_err["category"], "caller");
    assert_eq!(edge_err["is_retryable"], false);
    assert_eq!(
        edge_err["validation"],
        json!({"field": "properties", "reason": "invalid_property_key"})
    );
    assert!(!edge_err.to_string().contains(SENTINEL));

    // 4. `put_latest_state` receipt refusal remains zero-echo adapter `bad_argument` without `detail`/`validation`
    let pls_err = harness
        .err(
            "put_latest_state",
            json!({
                "operation_id": "s64-pls-refuse",
                "collection": "checkpoints",
                "record_key": format!("k-{SENTINEL}"),
                "payload_json": format!(r#"{{"wrong":"{SENTINEL}"}}"#)
            }),
        )
        .await;
    assert_eq!(pls_err["class"], "invalid_request");
    assert_eq!(pls_err["code"], "bad_argument");
    assert!(pls_err.get("detail").is_none(), "receipt refusal must stay adapter-level: {pls_err}");
    assert!(pls_err.get("category").is_none());
    assert!(pls_err.get("is_retryable").is_none());
    assert!(pls_err.get("validation").is_none());
    assert!(!pls_err.to_string().contains(SENTINEL));

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s64_input_schema_draft_2020_12_rejects_null_unknown_nested_keys_and_bad_ops() {
    let harness = Harness::start(common::structured_config()).await;
    let tools = serde_json::to_value(harness.tools().await).unwrap();
    let compile_input = |name: &str| {
        let tool = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap_or_else(|| panic!("tool {name} missing"));
        jsonschema::JSONSchema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .compile(&tool["inputSchema"])
            .unwrap_or_else(|e| panic!("{name} inputSchema failed to compile: {e}"))
    };

    let search_schema = compile_input("search");
    assert!(search_schema.is_valid(&json!({
        "query": "river",
        "include_timings": true,
        "property_predicates": [
            {"key": "tier", "op": "in", "values": ["gold"]},
            {"op": "or", "predicates": [{"key": "rank", "op": "gte", "value": 1}]}
        ]
    })));
    for bad in [
        json!({"query": "river", "property_predicates": null}),
        json!({"query": "river", "include_timings": null}),
        json!({"query": "river", "property_predicates": [{"key": "a", "op": "eq", "value": 1, "extra": 2}]}),
        json!({"query": "river", "property_predicates": [{"key": "a", "op": "regex", "value": ".*"}]}),
        json!({"query": "river", "property_predicates": [{"key": "a", "op": "in", "values": []}]}),
        json!({"query": "river", "property_predicates": [{"op": "or", "predicates": []}]}),
    ] {
        assert!(!search_schema.is_valid(&bad), "search inputSchema must reject {bad}");
    }

    let expand_schema = compile_input("expand");
    assert!(expand_schema.is_valid(&json!({
        "refs": ["l:a"],
        "edge_predicates": [{"key": "w", "op": "gt", "value": 0.5}],
        "target_predicates": [{"key": "tier", "op": "in", "values": ["gold"]}]
    })));
    for bad in [
        json!({"refs": ["l:a"], "edge_predicates": null}),
        json!({"refs": ["l:a"], "target_predicates": null}),
        json!({"refs": ["l:a"], "property_predicates": []}),
        json!({"refs": ["l:a"], "edge_predicates": [{"key": "w", "op": "eq", "value": null}]}),
        json!({"refs": ["l:a"], "target_predicates": [{"key": "w", "op": "bad", "value": 1}]}),
    ] {
        assert!(!expand_schema.is_valid(&bad), "expand inputSchema must reject {bad}");
    }

    let orient_schema = compile_input("orient");
    assert!(orient_schema.is_valid(&json!({})));
    assert!(orient_schema.is_valid(&json!({"include_schema": false})));
    assert!(orient_schema.is_valid(&json!({"include_schema": true})));
    assert!(!orient_schema.is_valid(&json!({"include_schema": null})));

    harness.shutdown().await;
}

#[test]
fn s64_stdio_smoke_script_with_real_fixture_and_fail_closed_checks() {
    use std::process::Command;

    let fixture = Fixture::new();
    let db_path = fixture.path("smoke_f3.sqlite");
    seed_f3_search_db(&db_path);
    // Add a real edge from n0 -> n1 so expand returns a live neighbor under F3 predicates.
    {
        let engine = Engine::open(&db_path, OpenOptions::default()).unwrap();
        let body = "river delta alpha benchmark record zero";
        let hash = CanonicalHash::sha256(sha256_hex(body.as_bytes())).unwrap();
        let receipt = engine
            .actuate(
                ActuationBatchV1::new(
                    "seed-smoke-edge",
                    vec![prop_edge_op(
                        "smoke-e1",
                        "links",
                        "n0",
                        "n1",
                        "rev-n0",
                        "sv-n0",
                        &hash,
                        BTreeMap::from([("weight".into(), PropertyValue::Int(5))]),
                    )],
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
        engine.close().unwrap();
    }

    let smoke_script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../scripts/release/smoke/mcp-stdio-smoke.py");
    assert!(smoke_script.is_file(), "smoke script missing at {}", smoke_script.display());
    let bin = std::env::var("FATHOMDB_S64_SMOKE_BIN")
        .ok()
        .filter(|p| Path::new(p).is_file())
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_fathomdb-mcp").to_string());

    // 1. Positive --with-fixture run exits 0 and reports with-fixture ok
    let out = Command::new("python3")
        .arg(&smoke_script)
        .arg("--binary")
        .arg(&bin)
        .arg("--with-fixture")
        .arg(&db_path)
        .arg("--query")
        .arg("river delta")
        .arg("--seed-ref")
        .arg("l:n0")
        .output()
        .expect("run mcp-stdio-smoke.py --with-fixture");
    assert!(
        out.status.success(),
        "mcp-stdio-smoke.py --with-fixture failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("with-fixture"));

    // 2. Fail-closed check: fixture with ZERO declared filterable keys MUST fail non-zero
    let bare_path = fixture.store("bare.sqlite", vec![common::node("b0", "note", "river delta")]);
    let fail_out = Command::new("python3")
        .arg(&smoke_script)
        .arg("--binary")
        .arg(&bin)
        .arg("--with-fixture")
        .arg(&bare_path)
        .arg("--query")
        .arg("river delta")
        .output()
        .expect("run mcp-stdio-smoke.py on bare fixture");
    assert!(
        !fail_out.status.success(),
        "mcp-stdio-smoke.py --with-fixture must fail closed when no filterable property keys exist"
    );
}
