use std::collections::BTreeMap;

use crate::engine::{collapse_options_from_json, refuse_expand_collapse};
use crate::grouped_output::{
    admit_evidence, admit_search, count_json, encode_entries, encode_json, plan_evidence_peak,
    plan_search_peak, EVIDENCE_REF_TOKEN_MAX_BYTES, LIMIT,
};
use crate::read_search::{conversion_entries, convert_evidence_result, convert_search_result};
use fathomdb_engine::{
    ArtifactRevisionId, CeHitObservation, CeObservations, CePhase, CePoolSummary, CeScoreStatus,
    CeWinnerSpan, CollapseOptions, EmbedderChoice, Engine, EvidenceSearchRequestV1, InitialState,
    PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass, PropertyValue,
    ProvenancedNodeV1, ReadContextV1, ReadView, SearchFilter, SourceId, SourceVersionId,
    WriteProvenanceV1,
};

fn configure_doc_id(engine: &Engine) {
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "doc_id".into(),
                roles: [ProjectionRole::Filterable].into(),
                fts: None,
                vector: None,
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
}

fn empty_grouped() -> fathomdb_engine::SearchResult {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_choice(dir.path().join("grouped.sqlite"), EmbedderChoice::None)
        .unwrap()
        .engine;
    configure_doc_id(&engine);
    let result = engine
        .search_text_only_filtered_with_snippets(
            "outputneedle",
            None,
            &Default::default(),
            10,
            None,
            Some(&CollapseOptions::new("doc_id").unwrap()),
        )
        .unwrap();
    engine.close().unwrap();
    result
}

fn provenanced_node(
    logical_id: &str,
    body: String,
    rev: &str,
    ver: &str,
    properties: Option<BTreeMap<String, PropertyValue>>,
) -> PreparedWrite {
    PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        kind: "doc".into(),
        body,
        source_id: SourceId::new("group-output-test").unwrap(),
        logical_id: Some(logical_id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new(ver).unwrap(),
        ),
    })
}

#[test]
fn counting_matches_actual_escaping_and_refuses_before_output_allocation() {
    for text in ["plain", "\u{1}\"\\\n", "café 中 🦀", "\u{0001}\u{0002}\"\\/\t\r\n"] {
        let expected = serde_json::to_vec(&text).unwrap();
        assert_eq!(count_json(&text, expected.len()).unwrap(), expected.len());
        assert!(count_json(&text, expected.len() - 1).is_err());
        assert_eq!(encode_json(&text, expected.len()).unwrap().as_bytes(), expected);
        assert!(encode_json(&text, expected.len() - 1).is_err());
    }
}

#[test]
fn ce_and_grouping_receipt_serializers_match_actual_escape_bytes() {
    let result = empty_grouped();
    let grouping = result.grouping.as_ref().unwrap();
    let expected_grouping = serde_json::to_vec(grouping).unwrap();
    assert_eq!(count_json(grouping, expected_grouping.len()).unwrap(), expected_grouping.len());
    assert!(count_json(grouping, expected_grouping.len() - 1).is_err());
    assert_eq!(
        encode_json(grouping, expected_grouping.len()).unwrap().as_bytes(),
        expected_grouping
    );

    let ce = CeObservations {
        schema_version: 1,
        policy_id: "ce_win_\u{0001}\"\\café_🦀".into(),
        rerank_enabled: true,
        per_hit: vec![CeHitObservation {
            result_index: 0,
            record_id: "l:id_\u{0001}\"\\中🦀".into(),
            record_version: "v1_\\\"".into(),
            entity_class: "node".into(),
            raw_logit: Some(1.25),
            ce_score: Some(0.75),
            status: CeScoreStatus::Measured,
            winner_span: Some(CeWinnerSpan {
                start_byte: 0,
                end_byte: 12,
                body_sha256: "a".repeat(64),
            }),
        }],
        pools: vec![CePoolSummary {
            phase: CePhase::Final,
            population: 1,
            attempted: 1,
            measured: 1,
            failed: 0,
            unscored: 0,
            cache_hits: 0,
            raw_min: Some(1.25),
            raw_max: Some(1.25),
            raw_mean: Some(1.25),
            complete: true,
        }],
        unique_pairs_attempted: 1,
        scorer_batch_calls: 1,
        scorer_pair_calls: 0,
        reserved_pairs: 1,
        complete: true,
    };
    let expected_ce = serde_json::to_vec(&ce).unwrap();
    assert_eq!(count_json(&ce, expected_ce.len()).unwrap(), expected_ce.len());
    assert!(count_json(&ce, expected_ce.len() - 1).is_err());
    assert_eq!(encode_json(&ce, expected_ce.len()).unwrap().as_bytes(), expected_ce);
}

#[test]
fn grouped_plan_counts_retained_capacity_before_native_or_host_copy() {
    let mut result = empty_grouped();
    assert!(admit_search(&result).is_ok());
    // Empty but reserved metadata is retained ownership, independent of JSON length.
    result.results.reserve(LIMIT / std::mem::size_of::<fathomdb_engine::SearchHit>() + 1);
    assert!(admit_search(&result).is_err());
    result.grouping = None;
    assert!(admit_search(&result).is_ok(), "legacy absence is unchanged");
}

#[test]
fn overflowing_grouped_result_refuses_before_native_conversion_and_encoder_entry() {
    let mut result = empty_grouped();
    result.results.reserve(LIMIT / std::mem::size_of::<fathomdb_engine::SearchHit>() + 1);
    let before_conv = conversion_entries();
    let before_enc = encode_entries();
    assert!(convert_search_result(result).is_err());
    assert_eq!(conversion_entries(), before_conv);
    assert_eq!(encode_entries(), before_enc);
}

#[test]
fn real_db_large_grouped_bodies_under_core_cap_refuse_before_converter_and_release_phase() {
    let dir = tempfile::tempdir().unwrap();
    let engine =
        Engine::open_with_choice(dir.path().join("large-bodies.sqlite"), EmbedderChoice::None)
            .unwrap()
            .engine;
    configure_doc_id(&engine);
    // 6 docs x 400 KiB = 2.4 MiB raw UTF-8: comfortably below core's 16 MiB
    // hydration allowance, but 8x combined bridge ownership/copies exceed 16 MiB.
    let chunk = "outputcapneedle \u{0001}\"\\ café 中 🦀 ".repeat(12_000);
    assert!(chunk.len() > 350_000);
    let writes: Vec<PreparedWrite> = (0..6)
        .map(|i| {
            let mut props = BTreeMap::new();
            props.insert("doc_id".into(), PropertyValue::String(format!("g-{i}")));
            PreparedWrite::Node {
                kind: "doc".into(),
                body: format!("{chunk} doc{i}"),
                source_id: SourceId::new("large-body-test").unwrap(),
                logical_id: Some(format!("large-{i}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            }
        })
        .collect();
    engine.write(&writes).unwrap();

    // Core hydration succeeds (< 16 MiB).
    let oversized = engine
        .search_text_only_filtered_with_snippets(
            "outputcapneedle",
            None,
            &Default::default(),
            6,
            None,
            Some(&CollapseOptions::new("doc_id").unwrap()),
        )
        .unwrap();
    assert_eq!(oversized.results.len(), 6);
    assert!(oversized.grouping.is_some());

    // Bridge admission refuses BEFORE converter/clone/JSON-encoder entry.
    let before_conv = conversion_entries();
    let before_enc = encode_entries();
    assert!(convert_search_result(oversized).is_err());
    assert_eq!(conversion_entries(), before_conv);
    assert_eq!(encode_entries(), before_enc);

    // Phase release: after dropping the refused result, a bounded grouped query succeeds.
    let bounded = engine
        .search_text_only_filtered_with_snippets(
            "outputcapneedle",
            None,
            &Default::default(),
            1,
            None,
            Some(&CollapseOptions::new("doc_id").unwrap()),
        )
        .unwrap();
    assert_eq!(bounded.results.len(), 1);
    assert!(convert_search_result(bounded).is_ok());
    assert_eq!(conversion_entries(), before_conv + 1);
    assert_eq!(encode_entries(), before_enc + 1);
    engine.close().unwrap();
}

#[test]
fn exact_cap_cap_plus_one_checked_overflow_and_many_small_metadata_nodes() {
    let mut base = empty_grouped();
    let base_peak = plan_search_peak(&base).unwrap();
    assert!(base_peak < LIMIT);

    // Exact cap (LIMIT) admits and cap + 1 (LIMIT + 1) refuses.
    let remaining = LIMIT - base_peak;
    let old_policy = base.grouping.as_ref().unwrap().policy_id.clone();
    let old_cap = base.grouping.as_ref().unwrap().policy_id.capacity();
    let mut exact = String::with_capacity(old_cap + remaining);
    exact.push_str(&old_policy);
    assert_eq!(exact.capacity(), old_cap + remaining);
    base.grouping.as_mut().unwrap().policy_id = exact;
    assert_eq!(plan_search_peak(&base).unwrap(), LIMIT);
    assert!(admit_search(&base).is_ok());

    let mut over = String::with_capacity(old_cap + remaining + 1);
    over.push_str(&old_policy);
    assert_eq!(over.capacity(), old_cap + remaining + 1);
    base.grouping.as_mut().unwrap().policy_id = over;
    let before_conv = conversion_entries();
    let before_enc = encode_entries();
    assert!(admit_search(&base).is_err());
    assert!(convert_search_result(base).is_err());
    assert_eq!(conversion_entries(), before_conv);
    assert_eq!(encode_entries(), before_enc);

    // Checked arithmetic overflow never panics.
    assert!(crate::grouped_output::checked_plan_overflow_for_test().is_err());

    // Many small metadata nodes (properties map entries) exceed 16 MiB and refuse before converter.
    let dir = tempfile::tempdir().unwrap();
    let engine =
        Engine::open_with_choice(dir.path().join("many-props.sqlite"), EmbedderChoice::None)
            .unwrap()
            .engine;
    configure_doc_id(&engine);
    let mut writes = Vec::new();
    for i in 0..100 {
        let mut props = BTreeMap::new();
        props.insert("doc_id".into(), PropertyValue::String(format!("m-{i}")));
        for k in 0..60 {
            props.insert(format!("k{k:02}"), PropertyValue::String(format!("v{k}")));
        }
        writes.push(PreparedWrite::Node {
            kind: "doc".into(),
            body: format!("manymetaneedle {i}"),
            source_id: SourceId::new("many-meta").unwrap(),
            logical_id: Some(format!("meta-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();
    let many = engine
        .search_text_only_filtered_with_snippets(
            "manymetaneedle",
            None,
            &Default::default(),
            100,
            None,
            Some(&CollapseOptions::new("doc_id").unwrap()),
        )
        .unwrap();
    assert_eq!(many.results.len(), 100);
    let before_conv = conversion_entries();
    let before_enc = encode_entries();
    assert!(convert_search_result(many).is_err());
    assert_eq!(conversion_entries(), before_conv);
    assert_eq!(encode_entries(), before_enc);
    engine.close().unwrap();
}

#[test]
fn evidence_ref_charges_2048_byte_upper_bound_and_refuses_before_converter_entry() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_choice(dir.path().join("evidence.sqlite"), EmbedderChoice::None)
        .unwrap()
        .engine;
    configure_doc_id(&engine);
    let mut props = BTreeMap::new();
    props.insert("doc_id".into(), PropertyValue::String("doc-a".into()));
    engine
        .write(&[provenanced_node(
            "ev-1",
            "evidenceneedle \u{0001}\"\\ café 中 🦀".into(),
            "rev-1",
            "ver-1",
            Some(props),
        )])
        .unwrap();
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        )
        .unwrap();
    let mut req = EvidenceSearchRequestV1::new("evidenceneedle".to_string(), frozen).with_limit(10);
    req.collapse = Some(CollapseOptions::new("doc_id").unwrap());
    let mut ev = engine.search_with_evidence(&req).unwrap();
    assert_eq!(ev.evidence.len(), 1);
    let token_len = ev.evidence[0].evidence_ref.as_str().len();
    assert!(token_len < EVIDENCE_REF_TOKEN_MAX_BYTES);

    let search_peak = plan_search_peak(&ev.search_result).unwrap();
    let ev_peak = plan_evidence_peak(&ev).unwrap();
    // Evidence plan MUST charge at least EVIDENCE_REF_TOKEN_MAX_BYTES (2048) for the token capacity,
    // plus the nested search result and evidence vector/string overhead.
    assert!(
        ev_peak >= search_peak + EVIDENCE_REF_TOKEN_MAX_BYTES,
        "ev_peak={ev_peak} must charge >= {EVIDENCE_REF_TOKEN_MAX_BYTES} above search_peak={search_peak}"
    );
    assert!(admit_evidence(&ev).is_ok());

    // Push evidence sidecar over LIMIT while inner search_result still passes admit_search alone!
    let extra_entries =
        (LIMIT - search_peak) / std::mem::size_of::<fathomdb_engine::EvidenceSidecarEntryV1>() + 1;
    ev.evidence.reserve(extra_entries);
    assert!(admit_search(&ev.search_result).is_ok());
    assert!(admit_evidence(&ev).is_err());

    let before_conv = conversion_entries();
    let before_enc = encode_entries();
    assert!(convert_evidence_result(ev).is_err());
    assert_eq!(conversion_entries(), before_conv);
    assert_eq!(encode_entries(), before_enc);
    engine.close().unwrap();
}

#[test]
fn collapse_transport_limit_closed_schema_and_expand_refusals() {
    // Valid default quota = 1
    let parsed = collapse_options_from_json(Some(r#"{"collapse_by":"doc_id"}"#)).unwrap().unwrap();
    assert_eq!(parsed.collapse_by, "doc_id");
    assert_eq!(parsed.max_per_group, 1);

    // Exact 32 KiB transport accepted; 32 KiB + 1 refused before serde.
    let prefix = r#"{"collapse_by":"doc_id","max_per_group":1"#;
    let exact_32k = format!("{prefix}{}}}", " ".repeat(32 * 1024 - prefix.len() - 1));
    assert_eq!(exact_32k.len(), 32 * 1024);
    assert!(collapse_options_from_json(Some(&exact_32k)).is_ok());
    let over_32k = format!("{prefix}{}}}", " ".repeat(32 * 1024 - prefix.len()));
    assert_eq!(over_32k.len(), 32 * 1024 + 1);
    assert!(collapse_options_from_json(Some(&over_32k)).is_err());

    // Closed schema: unknown fields, explicit null quota, out-of-range quota refused.
    for bad in [
        r#"{"collapse_by":"doc_id","mode":"Exact"}"#,
        r#"{"collapse_by":"doc_id","max_per_group":null}"#,
        r#"{"collapse_by":"doc_id","max_per_group":0}"#,
        r#"{"collapse_by":"doc_id","max_per_group":101}"#,
        r#"{"collapse_by":""}"#,
    ] {
        assert!(collapse_options_from_json(Some(bad)).is_err(), "expected refusal for {bad}");
    }

    // Explicit search_expand collapse refusal helper.
    assert!(refuse_expand_collapse(None).is_ok());
    let err = refuse_expand_collapse(Some(r#"{"collapse_by":"doc_id"}"#)).unwrap_err();
    assert!(matches!(err, fathomdb_engine::EngineError::InvalidArgument { .. }));
}

#[test]
fn pattern3_100_hit_rich_metadata_admitted_under_16_mib() {
    let dir = tempfile::tempdir().unwrap();
    let engine =
        Engine::open_with_choice(dir.path().join("pattern3-100.sqlite"), EmbedderChoice::None)
            .unwrap()
            .engine;
    configure_doc_id(&engine);
    let mut writes = Vec::with_capacity(100);
    let breadcrumbs = "docs/architecture/section-4/".repeat(25);
    for i in 0..100usize {
        let mut props = BTreeMap::new();
        props.insert("doc_id".into(), PropertyValue::String(format!("p3-doc-{i:03}")));
        props.insert("parent_id".into(), PropertyValue::String(format!("parent-{i:03}")));
        props.insert("url".into(), PropertyValue::String(format!("https://example.test/p3/{i}")));
        props.insert("breadcrumbs".into(), PropertyValue::String(breadcrumbs.clone()));
        props.insert("section".into(), PropertyValue::String(format!("Section {i}")));
        props.insert("start_byte".into(), PropertyValue::Int((i * 512) as i64));
        props.insert("end_byte".into(), PropertyValue::Int(((i + 1) * 512) as i64));
        props.insert("chunk_idx".into(), PropertyValue::Int(i as i64));
        writes.push(PreparedWrite::Node {
            kind: "doc".into(),
            body: format!("pattern3richneedle chunk {i} passage text"),
            source_id: SourceId::new("pattern3-rich").unwrap(),
            logical_id: Some(format!("p3-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();
    let res = engine
        .search_text_only_filtered_with_snippets(
            "pattern3richneedle",
            None,
            &Default::default(),
            100,
            None,
            Some(&CollapseOptions::new("doc_id").unwrap()),
        )
        .unwrap();
    assert_eq!(res.results.len(), 100);
    assert!(admit_search(&res).is_ok(), "100-hit Pattern 3 rich metadata must fit under 16 MiB");
    let before_conv = conversion_entries();
    let _converted = convert_search_result(res).unwrap();
    assert!(
        conversion_entries() > before_conv,
        "converter must run for admitted 100-hit Pattern 3 result"
    );
    engine.close().unwrap();
}
