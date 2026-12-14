//! Slice 50 `fathomdb-sdk` real-DB integration tests: `SearchOptions`,
//! `FrozenSearchOptions`, `EvidenceSearchRequestV1.query_vector`, error
//! precedence, and provider-capture -> `use_default_embedder: false` equality.

use fathomdb_sdk::{
    ArtifactRevisionId, CollapseOptions, Engine, EngineError, Error, ErrorKind,
    EvidenceErrorReasonV1, EvidenceResolveRequestV1, EvidenceSearchRequestV1,
    FrozenReadErrorReason, FrozenSearchOptions, InitialState, OpenOptions, PreparedWrite,
    ProvenancedNodeV1, QueryVectorInput, QueryVectorRepresentation, ReadContextV1, ReadView,
    SearchExpandOptions, SearchFilter, SearchOptions, SourceId, SourceVersionId, WriteProvenanceV1,
};

const DEFAULT_NAME: &str = "fathomdb-bge-small-en-v1.5";
const DEFAULT_REVISION: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
const DEFAULT_DIM: u32 = 384;

fn unit_vec_384() -> Vec<f32> {
    let mut v = vec![0.0_f32; DEFAULT_DIM as usize];
    v[0] = 1.0;
    v
}

#[test]
fn sdk_query_vector_validation_and_frozen_evidence_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sdk-s50.sqlite");
    let engine = Engine::open(&path, OpenOptions::default()).unwrap();

    engine
        .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "note".into(),
            body: "alpha glacier beacon".into(),
            logical_id: Some("doc-1".into()),
            source_id: SourceId::new("src-1").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-1").unwrap(),
                SourceVersionId::new("sv-1").unwrap(),
            ),
        })])
        .unwrap();

    // Valid unit vector executes cleanly on None-opened SDK engine with zero EmbedderAbsent.
    let valid_qv =
        QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM, unit_vec_384())
            .with_profile("default")
            .with_representation(QueryVectorRepresentation::UncenteredNormalizedF32);
    let mut opts = SearchOptions::default();
    opts.query_vector = Some(valid_qv.clone());
    let res = engine.search("alpha", opts).unwrap();
    assert!(res.degradations.is_empty());

    // Invalid query_vector rejects with InvalidArgument on ordinary search.
    let invalid_qv =
        QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM, vec![0.0_f32; 384]);
    let mut bad_opts = SearchOptions::default();
    bad_opts.query_vector = Some(invalid_qv.clone());
    assert_eq!(engine.search("alpha", bad_opts).unwrap_err().kind(), ErrorKind::InvalidArgument);

    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(
                ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                SearchFilter::default(),
            )
            .unwrap(),
        )
        .unwrap();

    // Valid query_vector on search_frozen & search_with_evidence.
    let mut fopts = FrozenSearchOptions::default();
    fopts.query_vector = Some(valid_qv.clone());
    let fres = engine.search_frozen("alpha", &frozen, fopts).unwrap();
    assert!(fres.degradations.is_empty());

    let ev_req =
        EvidenceSearchRequestV1::new("alpha".into(), frozen.clone()).with_query_vector(valid_qv);
    let ev_res = engine.search_with_evidence(&ev_req).unwrap();
    assert!(ev_res.search_result.degradations.is_empty());
    assert!(!ev_res.evidence.is_empty());
    let resolved = engine
        .resolve_evidence(&EvidenceResolveRequestV1 {
            schema_version: 1,
            evidence_ref: ev_res.evidence[0].evidence_ref.clone(),
            context: frozen.clone(),
        })
        .unwrap();
    assert_eq!(resolved.artifact_revision_id, ev_res.evidence[0].artifact_revision_id);

    // Forged frozen context precedence:
    let mut forged = frozen.clone();
    forged.token.replace_range(forged.token.len() - 4.., "0000");

    // 1. search_frozen: FrozenRead FIRST (before limit=0, empty query, invalid query_vector).
    let mut bad_fopts = FrozenSearchOptions::default();
    bad_fopts.limit = 0;
    bad_fopts.query_vector = Some(invalid_qv.clone());
    assert_eq!(
        engine.search_frozen("", &forged, bad_fopts).unwrap_err().kind(),
        ErrorKind::FrozenRead
    );

    // 2. search_with_evidence: schema_version != 1 FIRST (Evidence/UnsupportedSchemaVersion).
    let mut bad_ver = EvidenceSearchRequestV1::new("".into(), forged.clone())
        .with_limit(0)
        .with_query_vector(invalid_qv.clone());
    bad_ver.schema_version = 7;
    assert_eq!(engine.search_with_evidence(&bad_ver).unwrap_err().kind(), ErrorKind::Evidence);

    // 3. search_with_evidence: forged frozen context -> Evidence (EvidenceUnavailable)
    //    BEFORE limit=0, empty query, and invalid query_vector (NOT FrozenRead / InvalidArgument).
    let bad_ev = EvidenceSearchRequestV1::new("".into(), forged)
        .with_limit(0)
        .with_query_vector(invalid_qv.clone());
    assert_eq!(engine.search_with_evidence(&bad_ev).unwrap_err().kind(), ErrorKind::Evidence);

    // 4. Drifted frozen context on search_with_evidence -> Evidence BEFORE invalid options/query_vector.
    engine
        .write(&[PreparedWrite::Node {
            kind: "note".into(),
            body: "drift trigger note".into(),
            source_id: SourceId::new("src-drift").unwrap(),
            logical_id: Some("doc-drift".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    let drifted_ev = EvidenceSearchRequestV1::new("".into(), frozen.clone())
        .with_limit(0)
        .with_query_vector(invalid_qv.clone());
    assert_eq!(engine.search_with_evidence(&drifted_ev).unwrap_err().kind(), ErrorKind::Evidence);

    // Drifted frozen context on search_frozen -> FrozenRead BEFORE invalid options/query_vector.
    let mut drifted_fopts = FrozenSearchOptions::default();
    drifted_fopts.limit = 0;
    drifted_fopts.query_vector = Some(invalid_qv);
    assert_eq!(
        engine.search_frozen("", &frozen, drifted_fopts).unwrap_err().kind(),
        ErrorKind::FrozenRead
    );

    engine.close().unwrap();
}

#[test]
fn graph_or_edge_frozen_drift_precedes_option_and_query_vector_validation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sdk-s50-graph-drift.sqlite");
    let engine = Engine::open(&path, OpenOptions::default()).unwrap();

    engine
        .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "Doc".into(),
            body: "alpha glacier beacon".into(),
            logical_id: Some("doc-1".into()),
            source_id: SourceId::new("src-1").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-1").unwrap(),
                SourceVersionId::new("sv-1").unwrap(),
            ),
        })])
        .unwrap();

    let mut eligibility = SearchFilter::default();
    eligibility.kind = Some("Doc".into());
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(
                ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                eligibility,
            )
            .unwrap(),
        )
        .unwrap();

    // Disjoint edge write drifts GraphOrEdge surfaces while leaving SearchNoGraph valid.
    engine
        .write(&[PreparedWrite::Edge {
            kind: "supports".into(),
            from: "doc-1".into(),
            to: "doc-1".into(),
            source_id: SourceId::new("src-edge").unwrap(),
            logical_id: Some("edge-1".into()),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        }])
        .unwrap();

    // Positive contrast: non-graph search_frozen still succeeds under kind="Doc".
    let ok = engine.search_frozen("alpha", &frozen, FrozenSearchOptions::default()).unwrap();
    assert!(!ok.results.is_empty());

    // (a) search_expand_frozen with unsupported collapse fails closed with StateDrifted first.
    let expand_opts = SearchExpandOptions {
        collapse: Some(CollapseOptions::new("doc_id").unwrap()),
        ..SearchExpandOptions::default()
    };
    let expand_err = engine.search_expand_frozen("alpha", &frozen, 1, expand_opts).unwrap_err();
    assert!(
        matches!(
            expand_err,
            Error::Engine(EngineError::FrozenRead(ref fr))
                if fr.reason == FrozenReadErrorReason::StateDrifted
        ),
        "expected FrozenRead(StateDrifted), got {expand_err:?}"
    );

    // (b) search_frozen with use_graph_arm=true and invalid query_vector fails closed with StateDrifted first.
    let bad_qv =
        QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM, vec![0.0_f32; 384]);
    let mut graph_fopts = FrozenSearchOptions::default();
    graph_fopts.use_graph_arm = true;
    graph_fopts.query_vector = Some(bad_qv);
    let frozen_err = engine.search_frozen("alpha", &frozen, graph_fopts).unwrap_err();
    assert!(
        matches!(
            frozen_err,
            Error::Engine(EngineError::FrozenRead(ref fr))
                if fr.reason == FrozenReadErrorReason::StateDrifted
        ),
        "expected FrozenRead(StateDrifted), got {frozen_err:?}"
    );

    // (c) search_with_evidence with use_graph_arm=true and collapse fails closed with EvidenceUnavailable first.
    let mut ev_req =
        EvidenceSearchRequestV1::new("alpha".into(), frozen.clone()).with_use_graph_arm(true);
    ev_req.collapse = Some(CollapseOptions::new("doc_id").unwrap());
    let ev_err = engine.search_with_evidence(&ev_req).unwrap_err();
    assert!(
        matches!(
            ev_err,
            Error::Engine(EngineError::Evidence(ref ev))
                if ev.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ),
        "expected Evidence(EvidenceUnavailable), got {ev_err:?}"
    );

    engine.close().unwrap();
}

#[cfg(feature = "default-embedder")]
#[test]
fn sdk_default_embedder_capture_matches_reopen_none_equality() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sdk-real-bge.sqlite");
    let query = "orbital mechanics transfer trajectory";
    let fixed_view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };

    let mut open_default = OpenOptions::default();
    open_default.use_default_embedder = true;
    let engine = Engine::open(&path, open_default).unwrap();
    engine
        .configure_projections(
            &[fathomdb_sdk::ProjectionSpec {
                name: "body_vec".into(),
                roles: std::collections::BTreeSet::from([fathomdb_sdk::ProjectionRole::Searchable]),
                fts: None,
                vector: Some(fathomdb_sdk::ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["note".into()]),
                }),
                source: None,
                entity_class: fathomdb_sdk::PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "note".into(),
                body: "hohmann transfer orbit delta-v calculation for interplanetary trajectory"
                    .into(),
                logical_id: Some("orb-1".into()),
                source_id: SourceId::new("src-orb-1").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev-orb-1").unwrap(),
                    SourceVersionId::new("sv-orb-1").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "note".into(),
                body: "botanical taxonomy of alpine wildflowers in rocky soil".into(),
                logical_id: Some("bot-1".into()),
                source_id: SourceId::new("src-bot-1").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev-bot-1").unwrap(),
                    SourceVersionId::new("sv-bot-1").unwrap(),
                ),
            }),
        ])
        .unwrap();
    engine.drain(60_000).unwrap();

    let captured = engine.embed(query).unwrap();
    let mut base_opts = SearchOptions::default();
    base_opts.view = fixed_view;
    base_opts.explain = true;
    let base_res = engine.search(query, base_opts).unwrap();
    engine.close().unwrap();

    // Reopen without embedder (`use_default_embedder: false`).
    let none_engine = Engine::open(&path, OpenOptions::default()).unwrap();
    let qv = QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM, captured);
    let mut none_opts = SearchOptions::default();
    none_opts.view = fixed_view;
    none_opts.explain = true;
    none_opts.query_vector = Some(qv.clone());
    let none_res = none_engine.search(query, none_opts).unwrap();

    assert!(none_res.degradations.is_empty());
    assert!(
        none_res.explanation.as_ref().unwrap().per_hit.iter().any(|p| p.vector_rank.is_some()),
        "SDK dense vector arm must execute non-vacuously under use_default_embedder=false"
    );
    assert_eq!(base_res.results.len(), none_res.results.len());
    for (a, b) in base_res.results.iter().zip(&none_res.results) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.score.to_bits(), b.score.to_bits());
    }

    let frozen = none_engine
        .freeze_read_context(&ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap())
        .unwrap();
    let mut fopts = FrozenSearchOptions::default();
    fopts.query_vector = Some(qv);
    let frozen_res = none_engine.search_frozen(query, &frozen, fopts).unwrap();
    assert!(frozen_res.degradations.is_empty());
    assert_eq!(base_res.results.len(), frozen_res.results.len());
    for (a, b) in base_res.results.iter().zip(&frozen_res.results) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.score.to_bits(), b.score.to_bits());
    }
    none_engine.close().unwrap();
}
