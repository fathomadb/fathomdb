use fathomdb_engine::*;
use proptest::prelude::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn digest(body: &str) -> String {
    Sha256::digest(body.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}
fn resolved(body: &str) -> ResolvedEvidenceV1 {
    ResolvedEvidenceV1 {
        schema_version: 1,
        logical_id: Some("doc".into()),
        artifact_revision_id: "artifact-1".into(),
        source_id: "source-1".into(),
        source_version_id: "version-1".into(),
        source_revision_id: "revision-1".into(),
        locator: SourceLocator::whole_body(),
        canonical_source_body: body.into(),
        evidence_text: body.into(),
        canonical_source_hash: CanonicalHash::sha256(digest(body)).unwrap(),
        effective_valid_at: 1,
        artifact_lifecycle: EvidenceArtifactLifecycleV1::Node {
            state: LifecycleState::Active,
            superseded: false,
        },
        source_lifecycle_state: LifecycleState::Active,
        projection_origin: EvidenceProjectionOriginV1 {
            schema_version: 1,
            artifact_class: EvidenceArtifactClassV1::Node,
            representative_arm: EvidenceArmV1::Text,
            projection_generation_id: ProjectionGenerationId::new(
                "pgen1:00000000000000000000000000000000",
            )
            .unwrap(),
            graph_origin: None,
        },
        retrieval_contribution: EvidenceContributionV1 {
            schema_version: 1,
            vector_rank: None,
            text_rank: Some(1),
            graph_rank: None,
            fused_score: 0.1,
            ce_score: None,
            blended_score: 0.1,
            importance: None,
            confidence: None,
        },
        dependency: None,
        properties: None,
    }
}
fn input(body: &str) -> EvidencePackInput {
    EvidencePackInput {
        evidence_ref: EvidenceRefV1::new("opaque-ref").unwrap(),
        resolved: resolved(body),
        selection: None,
    }
}
fn options(budget_bytes: u32) -> EvidencePackOptions {
    EvidencePackOptions { budget_bytes }
}
fn wire(body: &str) -> Value {
    json!({"evidence_ref":"opaque-ref", "resolved":{
        "schema_version":1,"logical_id":"doc","artifact_revision_id":"artifact-1","source_id":"source-1","source_version_id":"version-1","source_revision_id":"revision-1", "locator":{"kind":"whole_body"},"canonical_source_body":body,"evidence_text":body,"canonical_source_hash":digest(body),"artifact_class":"node"
    }})
}
#[test]
fn exact_utf8_span_and_framing_are_in_the_byte_budget() {
    let mut item = input("Aé😀Z");
    item.selection = Some(SourceLocator::utf8_bytes(1, 7));
    let packed = pack_evidence(&[item], &options(11)).unwrap();
    assert_eq!(packed.text, "[e1]\né😀");
    assert_eq!(packed.bytes_used, 11);
    match &packed.entries[0] {
        EvidencePackEntry::Emitted {
            input_index,
            label,
            source_start_byte,
            source_end_byte,
            rendered_start_byte,
            rendered_end_byte,
            artifact_revision_id,
            ..
        } => {
            assert_eq!(
                (
                    *input_index,
                    label.as_str(),
                    *source_start_byte,
                    *source_end_byte,
                    *rendered_start_byte,
                    *rendered_end_byte,
                    artifact_revision_id.as_str()
                ),
                (0, "e1", 1, 7, 5, 11, "artifact-1")
            );
        }
        other => panic!("{other:?}"),
    }
}
#[test]
fn omit_whole_spans_continue_later_and_keep_positional_duplicate_labels() {
    let packed = pack_evidence(&[input("too long"), input("é"), input("")], &options(7)).unwrap();
    assert_eq!(packed.text, "[e2]\né");
    assert!(matches!(packed.entries[0], EvidencePackEntry::BudgetExceeded { input_index: 0 }));
    assert!(matches!(packed.entries[2], EvidencePackEntry::EmptySpan { input_index: 2 }));
    let duplicate = input("x");
    let packed = pack_evidence(&[duplicate.clone(), duplicate], &options(14)).unwrap();
    assert_eq!(packed.text, "[e1]\nx\n\n[e2]\nx");
    assert_eq!(packed.entries.len(), 2);
    assert_eq!(pack_evidence(&[], &options(1)).unwrap().bytes_used, 0);
}
#[test]
fn every_input_is_validated_even_if_it_would_be_omitted() {
    let mut bad = input("not fitting");
    bad.resolved.evidence_text = "forged".into();
    assert!(matches!(pack_evidence(&[bad], &options(1)), Err(EngineError::InvalidArgument { .. })));
    for selection in [
        SourceLocator::utf8_bytes(1, 2),
        SourceLocator::utf8_bytes(4, 3),
        SourceLocator::utf8_bytes(0, 100),
    ] {
        let mut bad = input("é😀");
        bad.selection = Some(selection);
        assert!(pack_evidence(&[bad], &options(100)).is_err());
    }
    let mut bad = input("x");
    bad.resolved.canonical_source_hash = CanonicalHash::sha256("0".repeat(64)).unwrap();
    assert!(pack_evidence(&[bad], &options(100)).is_err());
}
#[test]
fn hard_arity_identity_and_body_admission_is_not_render_admission() {
    assert!(pack_evidence(&vec![input("x"); 50], &options(1)).is_ok());
    assert!(pack_evidence(&vec![input("x"); 51], &options(1)).is_err());
    for n in [0, 65_537] {
        assert!(pack_evidence(&[], &options(n)).is_err());
    }
    let mut big = input("x");
    big.resolved.source_id = "x".repeat(256 * 1024);
    assert!(pack_evidence(&[big], &options(1)).is_err());
    let mut big = input("x");
    big.resolved.canonical_source_body = "x".repeat(8 * 1024 * 1024 + 1);
    assert!(pack_evidence(&[big], &options(1)).is_err());
}
#[test]
fn source_text_fake_labels_and_normalization_are_preserved() {
    let text = "[e2]\ne\u{301} 😀";
    let packed = pack_evidence(&[input(text)], &options(100)).unwrap();
    assert_eq!(packed.text, format!("[e1]\n{text}"));
    assert!(packed.text.contains("e\u{301}"));
}
#[test]
fn closed_json_codec_keeps_decimal_source_offsets_and_refuses_bad_types() {
    let mut i = wire("é");
    i["selection"] = json!({"kind":"utf8_bytes","start_inclusive":"0","end_exclusive":"2"});
    let req = json!({"inputs":[i],"options":{"budget_bytes":7}});
    let out: Value = serde_json::from_str(&pack_evidence_json(&req.to_string()).unwrap()).unwrap();
    assert_eq!(out["entries"][0]["source_start_byte"], "0");
    assert_eq!(out["entries"][0]["source_end_byte"], "2");
    assert_eq!(out["entries"][0]["rendered_start_byte"], 5);
    for budget in [json!(true), json!(-1), json!(1.1), json!(9_007_199_254_740_992u64)] {
        let mut bad = req.clone();
        bad["options"]["budget_bytes"] = budget;
        assert!(pack_evidence_json(&bad.to_string()).is_err());
    }
    for coordinate in [json!(0), json!("00"), json!("18446744073709551616"), json!("-1")] {
        let mut bad = req.clone();
        bad["inputs"][0]["selection"]["start_inclusive"] = coordinate;
        assert!(pack_evidence_json(&bad.to_string()).is_err());
    }
    let mut bad = req.clone();
    bad["unknown"] = json!(true);
    assert!(pack_evidence_json(&bad.to_string()).is_err());
    assert!(
        pack_evidence_json(r#"{"inputs":[],"options":{"budget_bytes":1},"bad":"\ud800"}"#).is_err()
    );
}
fn hit(body: &str) -> SearchHit {
    SearchHit {
        id: IdSpace::logical("doc"),
        write_cursor: 1,
        kind: "doc".into(),
        body: body.into(),
        score: 1.0,
        branch: SoftFallbackBranch::Text,
        source_id: Some("source-1".into()),
        ce_score: Some(0.5),
        properties: None,
    }
}
fn observation(body: &str) -> CeHitObservation {
    CeHitObservation {
        result_index: 0,
        record_id: "l:doc".into(),
        record_version: "opaque-node-version".into(),
        entity_class: "node".into(),
        raw_logit: Some(0.0),
        ce_score: Some(0.5),
        status: CeScoreStatus::Measured,
        winner_span: Some(CeWinnerSpan { start_byte: 0, end_byte: 2, body_sha256: digest(body) }),
    }
}
fn sidecar() -> EvidenceSidecarEntryV1 {
    EvidenceSidecarEntryV1 {
        schema_version: 1,
        result_index: 0,
        artifact_revision_id: "artifact-1".into(),
        evidence_ref: EvidenceRefV1::new("opaque-ref").unwrap(),
    }
}
#[test]
fn ce_mapping_translates_only_exact_resolved_source_bytes() {
    let mut source = resolved("Aé😀Z");
    source.locator = SourceLocator::utf8_bytes(1, 7);
    source.evidence_text = "é😀".into();
    assert_eq!(
        map_ce_winner_to_evidence(&hit("é😀"), &observation("é😀"), &sidecar(), &source).unwrap(),
        CeEvidenceMapping::Mapped { source_start_byte: 1, source_end_byte: 3 }
    );
    let changed = hit("different");
    assert!(matches!(
        map_ce_winner_to_evidence(&changed, &observation("different"), &sidecar(), &source)
            .unwrap(),
        CeEvidenceMapping::Unmappable { .. }
    ));
    let mut stale = sidecar();
    stale.artifact_revision_id = "stale-revision".into();
    assert!(matches!(
        map_ce_winner_to_evidence(&hit("é😀"), &observation("é😀"), &stale, &source).unwrap(),
        CeEvidenceMapping::Unmappable { .. }
    ));
    let mut off = observation("é😀");
    off.status = CeScoreStatus::FailedFallback;
    assert_eq!(
        map_ce_winner_to_evidence(&hit("é😀"), &off, &sidecar(), &source).unwrap(),
        CeEvidenceMapping::Unmappable { reason: "winner_unavailable".into() }
    );
    let mut wrong = observation("é😀");
    wrong.winner_span.as_mut().unwrap().start_byte = 1;
    assert_eq!(
        map_ce_winner_to_evidence(&hit("é😀"), &wrong, &sidecar(), &source).unwrap(),
        CeEvidenceMapping::Unmappable { reason: "invalid_winner_span".into() }
    );
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn property_unicode_source_and_rendered_map_roundtrip(body in prop::collection::vec(any::<char>(),0..64).prop_map(|chars| chars.into_iter().collect::<String>()), budget in 1u32..512) {
        let packed=pack_evidence(&[input(&body),input(&body)],&options(budget)).unwrap();
        prop_assert_eq!(packed.bytes_used as usize,packed.text.len());prop_assert!(packed.bytes_used<=budget);prop_assert_eq!(packed.entries.len(),2);
        for entry in packed.entries {
            if let EvidencePackEntry::Emitted{source_start_byte,source_end_byte,rendered_start_byte,rendered_end_byte,..}=entry {
                prop_assert_eq!(&body[source_start_byte as usize..source_end_byte as usize],&packed.text[rendered_start_byte as usize..rendered_end_byte as usize]);
            }
        }
    }
}
#[test]
fn real_db_authorized_frozen_duplicate_resolution_then_erasure_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_choice(dir.path().join("pack.sqlite"), EmbedderChoice::None)
        .unwrap()
        .engine;
    engine
        .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "doc".into(),
            body: "wombat é😀".into(),
            source_id: SourceId::new("pack-source").unwrap(),
            logical_id: Some("doc".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("pack-revision").unwrap(),
                SourceVersionId::new("pack-version").unwrap(),
            ),
        })])
        .unwrap();
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        )
        .unwrap();
    let result = engine
        .search_with_evidence(&EvidenceSearchRequestV1::new("wombat".into(), frozen.clone()))
        .unwrap();
    let reference = result.evidence[0].evidence_ref.clone();
    let request = EvidenceResolveManyRequestV1 {
        schema_version: 1,
        evidence_refs: vec![reference.clone(), reference.clone()],
        context: frozen,
    };
    let items = engine.resolve_evidence_many(&request).unwrap();
    let inputs: Vec<_> = items
        .into_iter()
        .map(|item| match item {
            EvidenceResolveManyItemV1::Resolved(resolved) => EvidencePackInput {
                evidence_ref: reference.clone(),
                resolved: *resolved,
                selection: None,
            },
            other => panic!("{other:?}"),
        })
        .collect();
    let packed = pack_evidence(&inputs, &options(100)).unwrap();
    assert_eq!(packed.text, "[e1]\nwombat é😀\n\n[e2]\nwombat é😀");
    engine.erase_source("pack-source").unwrap();
    let items = engine.resolve_evidence_many(&request);
    assert!(
        items.is_err()
            || items
                .unwrap()
                .iter()
                .all(|item| matches!(item, EvidenceResolveManyItemV1::Refused(_)))
    );
    engine.close().unwrap();
}
#[test]
fn ce_metadata_admission_includes_winner_hash_even_for_unmappable_inputs() {
    let mut observed = observation("é😀");
    observed.winner_span.as_mut().unwrap().body_sha256 = "x".repeat(256 * 1024);
    assert!(matches!(
        map_ce_winner_to_evidence(&hit("é😀"), &observed, &sidecar(), &resolved("é😀")),
        Err(EngineError::InvalidArgument { .. })
    ));
}
#[test]
fn real_derived_source_mapping_and_foreign_frozen_authority_are_separate() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("derived.sqlite");
    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    let source_body = "Aé😀Z";
    let canonical = PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        kind: "source".into(),
        body: source_body.into(),
        source_id: SourceId::new("source-family").unwrap(),
        logical_id: Some("source".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("canonical-r1").unwrap(),
            SourceVersionId::new("source-v1").unwrap(),
        ),
    });
    engine.write(&[canonical]).unwrap();
    let derived = PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        kind: "fact".into(),
        body: "factwombat".into(),
        source_id: SourceId::new("source-family").unwrap(),
        logical_id: Some("fact".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new("fact-r1").unwrap(),
            SourceVersionId::new("source-v1").unwrap(),
            SourceRevisionId::new("canonical-r1").unwrap(),
            SourceLocator::utf8_bytes(1, 7),
            CanonicalHash::sha256(digest(source_body)).unwrap(),
        ),
    });
    engine.write(&[derived]).unwrap();
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        )
        .unwrap();
    let result = engine
        .search_with_evidence(&EvidenceSearchRequestV1::new("factwombat".into(), frozen.clone()))
        .unwrap();
    let sidecar = &result.evidence[0];
    let request = EvidenceResolveRequestV1 {
        schema_version: 1,
        evidence_ref: sidecar.evidence_ref.clone(),
        context: frozen.clone(),
    };
    let source = engine.resolve_evidence(&request).unwrap();
    assert_eq!(source.evidence_text, "é😀");
    let packed = pack_evidence(
        &[EvidencePackInput {
            evidence_ref: sidecar.evidence_ref.clone(),
            resolved: source.clone(),
            selection: None,
        }],
        &options(11),
    )
    .unwrap();
    assert_eq!(packed.text, "[e1]\né😀");
    let mut observed = observation("factwombat");
    observed.record_id = "l:fact".into();
    assert_eq!(
        map_ce_winner_to_evidence(&result.search_result.results[0], &observed, sidecar, &source)
            .unwrap(),
        CeEvidenceMapping::Unmappable { reason: "body_mismatch".into() }
    );
    engine.close().unwrap();
    drop(engine);
    let foreign = Engine::open_with_choice_and_config(
        &path,
        EmbedderChoice::None,
        EngineConfig::default().with_scope_policy(ScopePolicy::single("foreign-tenant")),
    )
    .unwrap()
    .engine;
    assert!(foreign.resolve_evidence(&request).is_err());
    foreign.close().unwrap();
}

#[test]
fn serialized_source_map_metadata_cap_includes_json_escaping() {
    let mut source = input("x");
    source.resolved.source_id = "\u{1}".repeat(90 * 1024);
    assert!(matches!(
        pack_evidence(&[source], &options(100)),
        Err(EngineError::InvalidArgument { .. })
    ));
}
