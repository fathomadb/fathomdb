//! ADR107 amended active-only collector and traversal-status witnesses.

use crate::collapse::arena::{Arena, PhysicalIdentity};
use crate::PropertyValue;
use proptest::prelude::*;

fn identity(locator: i64) -> PhysicalIdentity {
    PhysicalIdentity { class: 0, locator }
}

fn offer(arena: &mut Arena, capacity: usize, id: i64, group: &str, metric: f64) {
    arena
        .offer(
            0,
            capacity,
            identity(id),
            "scope",
            Some(&PropertyValue::String(group.into())),
            metric,
        )
        .unwrap();
}

fn ids(arena: &mut Arena) -> Vec<i64> {
    arena.sort_source(0);
    arena.records(0).map(|record| record.identity.locator).collect()
}

#[test]
fn layer_collector_prioritizes_first_children_and_exports_metric_order() {
    let mut arena = Arena::new(1).unwrap();
    for (id, group, distance) in
        [(1, "a", 1.), (2, "a", 2.), (3, "a", 3.), (4, "b", 8.), (5, "c", 9.)]
    {
        offer(&mut arena, 3, id, group, distance);
    }
    assert_eq!(ids(&mut arena), [1, 4, 5]);
    assert_eq!(arena.live_groups(), 3);
    assert_eq!(arena.live_descriptors(), 3);
}

#[test]
fn layer_collector_preserves_best_alternative_and_full_physical_ties() {
    let mut arena = Arena::new(1).unwrap();
    for (id, group, distance) in [(1, "a", 1.), (2, "a", 4.), (3, "b", 1.), (4, "b", 2.)] {
        offer(&mut arena, 3, id, group, distance);
    }
    assert_eq!(ids(&mut arena), [1, 3, 4]);
    let mut arena = Arena::new(1).unwrap();
    for (id, group, distance) in [(1, "a", 1.), (2, "b", 9.), (3, "c", 8.), (4, "b", 0.)] {
        offer(&mut arena, 2, id, group, distance);
    }
    assert_eq!(ids(&mut arena), [4, 1]);
    assert_eq!(arena.live_groups(), 2);
}

#[test]
fn arena_quotas_and_key_bytes_apply_across_four_source_reservations() {
    let mut arena = Arena::new(1).unwrap();
    for source in 0..4 {
        for id in 0..300 {
            arena
                .offer(
                    source,
                    256,
                    identity(source as i64 * 1000 + id),
                    "scope",
                    Some(&PropertyValue::Int(id)),
                    id as f64,
                )
                .unwrap();
        }
    }
    assert_eq!(arena.live_descriptors(), 1024);
    assert_eq!(arena.live_groups(), 256);
    assert!(arena.owned_key_capacity() <= 1_048_576);
    assert_eq!(arena.stale_entries(), 0);
    assert!(std::mem::size_of_val(arena.records(0).next().unwrap()) <= 256);
    assert!(arena
        .offer(0, 256, identity(9000), "scope", Some(&PropertyValue::String("x".repeat(4096))), -1.)
        .is_err());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn bounded_collector_never_retains_more_than_capacity_or_internal_quota(
        stream in prop::collection::vec((0u8..15, 0i16..1000), 0..150), quota in 1u32..6,
    ) {
        let mut arena = Arena::new(quota).unwrap();
        for (id, (group, score)) in stream.iter().enumerate() {
            arena.offer(0, 17, identity(id as i64), "scope", Some(&PropertyValue::Int(*group as i64)), *score as f64).unwrap();
            prop_assert!(arena.live_descriptors() <= 17);
            prop_assert!(arena.live_groups() <= 17);
            prop_assert_eq!(arena.stale_entries(), 0);
        }
        let mut counts = std::collections::BTreeMap::new();
        for record in arena.records(0) {
            let group = stream[record.identity.locator as usize].0;
            *counts.entry(group).or_insert(0) += 1;
        }
        prop_assert!(counts.values().all(|count| *count <= quota.max(2)));
    }
}

#[test]
fn equal_metrics_use_scope_before_physical_locator_for_admission() {
    let mut arena = Arena::new(1).unwrap();
    arena.offer(0, 1, identity(1), "z", Some(&PropertyValue::Int(1)), 1.).unwrap();
    arena.offer(0, 1, identity(2), "a", Some(&PropertyValue::Int(1)), 1.).unwrap();
    assert_eq!(ids(&mut arena), [2]);
}

#[test]
fn amended_vector_traversal_status_is_truthful_boolean_with_withheld_counts() {
    let source: crate::GroupingSourceDiagnostics = serde_json::from_str(
        r#"{"source":"vector","eligible_observations":null,"retained_candidates":2,"resident_groups":2,"domain_complete":false,"stop_reason":"observation_budget"}"#,
    ).unwrap();
    assert!(!source.domain_complete);
    assert_eq!(source.eligible_observations, None);
    assert_eq!(source.stop_reason, "observation_budget");
    let summary: crate::GroupingDiagnostics = serde_json::from_str(
        r#"{"schema_version":1,"policy_id":"grouped_v1","max_per_group":1,"sources":[],"stages":[],"returned_rows":0,"returned_groups":0,"selection_pruned":null,"source_domains_complete":false}"#,
    ).unwrap();
    assert!(!summary.source_domains_complete);
}

#[test]
fn amended_undeclared_edge_class_keeps_its_inline_values_as_missing_singletons() {
    use crate::{
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        SourceId, TestEmbedderChoice,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("node-edge-groups.sqlite"),
        TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
    )
    .unwrap()
    .engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "parent".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let props = || Some(BTreeMap::from([("parent".into(), PropertyValue::String("a".into()))]));
    let node = |id: &str| PreparedWrite::Node {
        kind: "chunk".into(),
        body: "needle common evidence".into(),
        source_id: SourceId::new("s40-grouping").unwrap(),
        logical_id: Some(id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: props(),
    };
    let edge = |id: &str, kind: &str| PreparedWrite::Edge {
        kind: kind.into(),
        from: "a1".into(),
        to: "a2".into(),
        source_id: SourceId::new("s40-grouping").unwrap(),
        logical_id: Some(id.into()),
        body: Some("needle common evidence".into()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: props(),
    };
    engine.write(&[node("a1"), node("a2"), edge("e1", "rel-one"), edge("e2", "rel-two")]).unwrap();
    engine.drain(30_000).unwrap();
    let result = engine
        .search_reranked_view_with_ce_options(
            "needle",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &crate::ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&crate::CollapseOptions::new("parent").unwrap()),
        )
        .unwrap();
    let ids: BTreeSet<_> = result.results.iter().map(|hit| hit.id.to_prefixed()).collect();
    assert_eq!(ids, BTreeSet::from(["l:a1".to_string(), "l:e1".to_string(), "l:e2".to_string()]));
    engine.close().unwrap();
}

#[test]
fn compact_survivor_ranks_credit_actual_children_and_one_merged_text_arm() {
    let mut arena = Arena::new(1).unwrap();
    offer(&mut arena, 256, 1, "a", 1.);
    offer(&mut arena, 256, 3, "b", 2.);
    arena
        .offer(1, 256, identity(2), "scope", Some(&PropertyValue::String("a".into())), -2.)
        .unwrap();
    arena
        .offer(1, 256, identity(3), "scope", Some(&PropertyValue::String("b".into())), -1.)
        .unwrap();
    arena.merge_text().unwrap();
    arena.fuse().unwrap();
    let mut order = [0u16; 1024];
    let count = arena.order(&mut order);
    let records: Vec<_> =
        order[..count].iter().map(|slot| arena.descriptor(*slot).unwrap()).collect();
    assert_eq!(records.iter().map(|record| record.identity.locator).collect::<Vec<_>>(), [3, 2, 1]);
    assert!((-records[0].metric - 0.125).abs() < 1e-12);
    assert!((-records[1].metric - 3.0 / 31.0).abs() < 1e-12);
    assert_eq!((records[0].vector_rank, records[0].text_rank), (2, 2));
    assert_eq!((records[1].vector_rank, records[1].text_rank), (0, 1));
    assert_eq!(arena.live_descriptors(), 3);
    assert_eq!(arena.live_groups(), 2);
}

#[test]
fn vector_group_alternatives_survive_hamming_sq8_and_exact_f32_recuts() {
    use crate::{
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, ProjectionVector,
        PropertyEntityClass, SourceId, TestEmbedderChoice,
    };
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    struct Geometry;
    impl Embedder for Geometry {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("grouped-geometry", "1", 8)
        }
        fn embed(&self, input: &str) -> Result<Vector, EmbedderError> {
            let almost_one = 0.9999f32.sqrt();
            let pair = if input.contains("one") {
                [0.01, almost_one]
            } else if input.contains("two") {
                [almost_one, -0.01]
            } else if input.contains("three") {
                [0.6, 0.8]
            } else {
                [0.8, 0.6]
            };
            let mut vector = vec![0.0; 8];
            vector[..2].copy_from_slice(&pair);
            Ok(vector)
        }
    }
    for quant_mode in ["bin1_f32", "bin1_sq8_f32"] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("geometry.sqlite");
        let engine = Engine::open_with_test_choice_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::new(Geometry)),
        )
        .unwrap()
        .engine;
        let connection = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            connection
                .execute(
                    "UPDATE _fathomdb_embedder_profiles SET quant_mode=?1 WHERE profile='default'",
                    [quant_mode]
                )
                .unwrap(),
            1
        );
        let declaration = |name: &str| ProjectionSpec {
            name: name.into(),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            source: None,
            fts: None,
            vector: None,
            entity_class: PropertyEntityClass::Node,
        };
        engine
            .configure_projections(
                &[
                    declaration("parent"),
                    declaration("gate"),
                    ProjectionSpec {
                        name: "body".into(),
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        source: None,
                        fts: None,
                        vector: Some(ProjectionVector {
                            embedder: None,
                            dense_readiness: None,
                            kinds: Some(vec!["chunk".into()]),
                        }),
                        entity_class: PropertyEntityClass::Node,
                    },
                ],
                &[],
            )
            .unwrap();
        let node = |id: &str, parent: &str| PreparedWrite::Node {
            kind: "chunk".into(),
            body: format!("needle {id}"),
            source_id: SourceId::new("grouped-vector").unwrap(),
            logical_id: Some(id.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("parent".into(), PropertyValue::String(parent.into())),
                ("gate".into(), PropertyValue::Int(1)),
            ])),
        };
        engine.write(&[node("one", "a"), node("two", "a"), node("three", "b")]).unwrap();
        engine.drain(30_000).unwrap();
        let cursor = |id: &str| {
            connection
                .query_row(
                    "SELECT write_cursor FROM canonical_nodes WHERE logical_id=?1",
                    [id],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
        };
        for preselected in [false, true] {
            let mut filter = crate::SearchFilter::default();
            if preselected {
                filter.property_predicates.push(crate::PropertyPredicate {
                    key: "gate".into(),
                    op: crate::PropertyComparisonOp::Eq,
                    value: PropertyValue::Int(1),
                });
            }
            let options = crate::CollapseOptions::new("parent").unwrap();
            let declarations =
                crate::collapse::keys::Declarations::load(&connection, &options, true).unwrap();
            let scope = crate::scope::ScopePredicate::unscoped();
            let input = crate::collapse::sources::LexicalInput {
                expression: "needle",
                filter: preselected.then_some(&filter),
                view: crate::ReadView::default().freeze(),
                scope: &scope,
                options: &options,
            };
            let mut arena = Arena::new(1).unwrap();
            let mut sources = Vec::new();
            let mut stages = Vec::new();
            crate::packed_vector::grouped::collect(
                &connection,
                &input,
                &declarations,
                &mut arena,
                &Geometry.embed("needle").unwrap(),
                &mut sources,
                &mut stages,
                true,
            )
            .unwrap();
            let result = ids(&mut arena);
            assert_eq!(result, [cursor("three"), cursor("two"), cursor("one")]);
            assert_eq!(sources[0].eligible_observations, None);
            assert!(sources[0].domain_complete);
            assert_eq!(sources[0].stop_reason, "domain_end");
            assert!(stages[0].considered.is_none() && stages[0].pruned.is_none());
            assert!(stages.iter().any(|stage| stage.stage == "vector_f32"));
            assert_eq!(
                stages.iter().any(|stage| stage.stage == "vector_sq8"),
                quant_mode == "bin1_sq8_f32"
            );
            let public = engine
                .search_reranked_view_with_ce_options(
                    "needle",
                    preselected.then_some(filter.clone()),
                    0,
                    false,
                    0.3,
                    0,
                    true,
                    &crate::ReadView::default(),
                    10,
                    None,
                    &crate::GraphArmOptions::default(),
                    false,
                    &crate::CeSearchOptions::default(),
                    Some(&options),
                )
                .unwrap();
            let grouping = public.grouping.as_ref().unwrap();
            let vector = grouping.sources.iter().find(|source| source.source == "vector").unwrap();
            assert!(vector.retained_candidates > 0);
            assert_eq!(
                public.explanation.as_ref().unwrap().trace.vector_hits,
                vector.retained_candidates
            );
            assert!(vector.eligible_observations.is_none());
            assert!(grouping
                .stages
                .iter()
                .find(|stage| stage.stage == "vector_hamming")
                .unwrap()
                .considered
                .is_none());
            assert!(public
                .explanation
                .as_ref()
                .unwrap()
                .per_hit
                .iter()
                .all(|hit| hit.vector_cosine.is_some()));
        }
        engine.close().unwrap();
    }
}

#[test]
fn grouped_ce_admission_is_diverse_once_and_receipts_follow_emitted_children() {
    use crate::{
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        SourceId, TestEmbedderChoice,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("ce-groups.sqlite"),
        TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
    )
    .unwrap()
    .engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "parent".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let node = |id: &str, parent: &str| PreparedWrite::Node {
        kind: "chunk".into(),
        body: format!("needle {id}"),
        source_id: SourceId::new("ce-groups").unwrap(),
        logical_id: Some(id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(BTreeMap::from([("parent".into(), PropertyValue::String(parent.into()))])),
    };
    engine.write(&[node("a1", "a"), node("a2", "a"), node("b", "b"), node("c", "c")]).unwrap();
    engine.drain(30_000).unwrap();
    let calls = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
    let counted = calls.clone();
    let _scorer = crate::rerank::install_test_ce_scorer_for_test(
        "needle",
        Arc::new(move |_, bodies| {
            counted.lock().unwrap().push(bodies.iter().map(|body| (*body).to_owned()).collect());
            bodies
                .iter()
                .map(|body| {
                    if body.ends_with("a2") {
                        10.0
                    } else if body.ends_with("c") {
                        5.0
                    } else {
                        0.0
                    }
                })
                .collect()
        }),
    );
    let search = |pool| {
        engine
            .search_reranked_view_with_ce_options(
                "needle",
                None,
                4,
                false,
                1.0,
                pool,
                false,
                &crate::ReadView::default(),
                10,
                None,
                &crate::GraphArmOptions::default(),
                false,
                &crate::CeSearchOptions { observations: true, windows: None },
                Some(&crate::CollapseOptions::new("parent").unwrap()),
            )
            .unwrap()
    };
    let first = search(3);
    assert_eq!(calls.lock().unwrap()[0], ["needle a1", "needle b", "needle c"]);
    assert_eq!(
        first.results.iter().map(|hit| hit.id.to_prefixed()).collect::<Vec<_>>(),
        ["l:c", "l:a1", "l:b"]
    );
    let receipt = first.ce_observations.unwrap();
    assert_eq!(receipt.unique_pairs_attempted, 3);
    assert_eq!(receipt.pools[0].population, 3);
    assert_eq!(receipt.pools[0].measured, 3);
    assert!(receipt.complete);
    assert!(first
        .grouping
        .unwrap()
        .stages
        .iter()
        .any(|stage| stage.stage == "ce_admission" && stage.retained == 3));
    let second = search(4);
    assert_eq!(second.results[0].id.to_prefixed(), "l:a2");
    assert_eq!(second.ce_observations.as_ref().unwrap().per_hit[0].raw_logit, Some(10.0));
    for (index, (observation, hit)) in
        second.ce_observations.unwrap().per_hit.iter().zip(&second.results).enumerate()
    {
        assert_eq!(observation.result_index, index as u32);
        assert_eq!(observation.record_id, hit.id.to_prefixed());
        assert_eq!(observation.status, crate::CeScoreStatus::Measured);
    }
    assert_eq!(calls.lock().unwrap().len(), 2);
    engine.close().unwrap();
}

#[test]
fn node_only_property_filter_cannot_borrow_an_unreachable_edge_declaration() {
    use crate::{
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        SourceId, TestEmbedderChoice,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("reachable.sqlite"),
        TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
    )
    .unwrap()
    .engine;
    let declaration = |name: &str, entity_class| ProjectionSpec {
        name: name.into(),
        roles: BTreeSet::from([ProjectionRole::Filterable]),
        source: None,
        fts: None,
        vector: None,
        entity_class,
    };
    engine
        .configure_projections(
            &[
                declaration("parent", PropertyEntityClass::Edge),
                declaration("gate", PropertyEntityClass::Node),
            ],
            &[],
        )
        .unwrap();
    engine
        .write(&[PreparedWrite::Node {
            kind: "chunk".into(),
            body: "reachablenode".into(),
            source_id: SourceId::new("reachability").unwrap(),
            logical_id: Some("n".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([("gate".into(), PropertyValue::Int(1))])),
        }])
        .unwrap();
    let mut filter = crate::SearchFilter::default();
    filter.property_predicates.push(crate::PropertyPredicate {
        key: "gate".into(),
        op: crate::PropertyComparisonOp::Eq,
        value: PropertyValue::Int(1),
    });
    let error = engine
        .search_reranked_view_with_ce_options(
            "reachablenode",
            Some(filter),
            0,
            false,
            0.3,
            0,
            false,
            &crate::ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&crate::CollapseOptions::new("parent").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(error, crate::EngineError::InvalidFilter { .. }));
    engine.close().unwrap();
}

#[test]
fn grouped_evidence_source_body_shares_the_request_text_envelope_before_copy() {
    use crate::provenance::SourceLocator;
    use crate::{
        ArtifactRevisionId, CanonicalHash, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, ProvenancedNodeV1, SourceId, SourceRevisionId,
        SourceVersionId, TestEmbedderChoice, WriteProvenanceV1,
    };
    use std::collections::BTreeSet;
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("source-budget.sqlite"),
        TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
    )
    .unwrap()
    .engine;
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "parent".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let source_body = "x".repeat(17 * 1024 * 1024);
    let hash = crate::canonical_body_hash(&source_body);
    let node = |id: &str, body: String, provenance| {
        PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some(id.into()),
            kind: "document".into(),
            body,
            source_id: SourceId::new("source-budget").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance,
        })
    };
    engine
        .write(&[
            node(
                "root",
                source_body,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("root-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
            ),
            node(
                "claim",
                "budgetsourceclaim".into(),
                WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("claim-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    SourceRevisionId::new("root-r1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(hash).unwrap(),
                ),
            ),
        ])
        .unwrap();
    let frozen = engine
        .freeze_read_context(
            &crate::ReadContextV1::new(crate::ReadView::default(), crate::SearchFilter::default())
                .unwrap(),
        )
        .unwrap();
    let mut request = crate::EvidenceSearchRequestV1::new("budgetsourceclaim".into(), frozen);
    request.collapse = Some(crate::CollapseOptions::new("parent").unwrap());
    assert!(matches!(
        engine.search_with_evidence(&request),
        Err(crate::EngineError::InvalidArgument { .. })
    ));
    engine.close().unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn collapse_options_closed_codec_roundtrips_valid_unicode_names(
        name in "[a-zA-Zé中🦀 ]{1,32}", quota in 1u32..=100,
    ) {
        let options=crate::CollapseOptions::new(name).unwrap().with_max_per_group(quota).unwrap();
        let encoded=serde_json::to_string(&options).unwrap();
        let decoded:crate::CollapseOptions=serde_json::from_str(&encoded).unwrap();
        prop_assert_eq!(&decoded,&options);
        let mut unknown=serde_json::to_value(&options).unwrap();
        unknown.as_object_mut().unwrap().insert("mode".into(),serde_json::Value::String("exact".into()));
        prop_assert!(serde_json::from_value::<crate::CollapseOptions>(unknown).is_err());
    }
}

#[test]
fn diverse_ce_admission_keeps_vector_membership_preference_on_equal_fused_scores() {
    use crate::{Engine, InitialState, PreparedWrite, SourceId, TestEmbedderChoice};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ce-tie.sqlite");
    let engine = Engine::open_with_test_choice_for_test(
        &path,
        TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
    )
    .unwrap()
    .engine;
    let node = |id: &str| PreparedWrite::Node {
        kind: "chunk".into(),
        body: format!("cetie {id}"),
        source_id: SourceId::new("ce-tie").unwrap(),
        logical_id: Some(id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    };
    engine.write(&[node("text"), node("vector")]).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    let cursor = |id: &str| {
        connection
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id=?1",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    let text = cursor("text");
    let vector = cursor("vector");
    let mut arena = Arena::new(1).unwrap();
    arena.offer(0, 256, identity(vector), "scope", None, -0.01).unwrap();
    arena.offer(3, 256, identity(text), "scope", None, -0.01).unwrap();
    arena.descriptor_mut(0).unwrap().vector_rank = 1;
    arena.descriptor_mut(768).unwrap().text_rank = 1;
    let _scorer = crate::rerank::install_test_ce_scorer_for_test(
        "cetie",
        Arc::new(|_, bodies| vec![1.; bodies.len()]),
    );
    let mut ranking = crate::collapse::ce::Ranking::new(&arena);
    ranking
        .apply(
            &connection,
            "cetie",
            &mut arena,
            1,
            1,
            1.,
            None,
            &mut crate::collapse::hydrate::TextLedger::new(),
            &mut Vec::new(),
        )
        .unwrap();
    assert_eq!(arena.descriptor(0).unwrap().ce_status, Some(crate::CeScoreStatus::Measured));
    assert_eq!(arena.descriptor(768).unwrap().ce_status, None);
    engine.close().unwrap();
}

fn lexical_contract_store(name: &str) -> (tempfile::TempDir, crate::Engine, rusqlite::Connection) {
    use crate::{ProjectionRole, ProjectionSpec, PropertyEntityClass, TestEmbedderChoice};
    use std::{collections::BTreeSet, sync::Arc};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("{name}.sqlite"));
    let engine = crate::Engine::open_with_test_choice_for_test(
        &path,
        TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
    )
    .unwrap()
    .engine;
    let spec = |entity_class| ProjectionSpec {
        name: "parent".into(),
        roles: BTreeSet::from([ProjectionRole::Filterable]),
        source: None,
        fts: None,
        vector: None,
        entity_class,
    };
    engine
        .configure_projections(
            &[spec(PropertyEntityClass::Node), spec(PropertyEntityClass::Edge)],
            &[],
        )
        .unwrap();
    let connection = rusqlite::Connection::open(path).unwrap();
    (dir, engine, connection)
}
fn lexical_node(id: &str, body: &str) -> crate::PreparedWrite {
    crate::PreparedWrite::Node {
        kind: "chunk".into(),
        body: body.into(),
        source_id: crate::SourceId::new("lexical-contract").unwrap(),
        logical_id: Some(id.into()),
        state: crate::InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}
fn grouped_lexical(
    engine: &crate::Engine,
    query: &str,
) -> Result<crate::SearchResult, crate::EngineError> {
    engine.search_text_only_filtered_with_snippets(
        query,
        None,
        &crate::ReadView::default(),
        10,
        None,
        Some(&crate::CollapseOptions::new("parent").unwrap()),
    )
}

#[test]
fn grouped_canonical_fts_conflicts_refuse_instead_of_becoming_ownerless() {
    for edge in [false, true] {
        for column in ["body", "kind"] {
            let (_dir, engine, connection) = lexical_contract_store("canonical-corrupt");
            engine.write(&[lexical_node("a", "seed one"), lexical_node("b", "seed two")]).unwrap();
            let write = if edge {
                crate::PreparedWrite::Edge {
                    kind: "link".into(),
                    from: "a".into(),
                    to: "b".into(),
                    source_id: crate::SourceId::new("lexical-contract").unwrap(),
                    logical_id: Some("target".into()),
                    body: Some("groupedcorruption original".into()),
                    t_valid: None,
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                }
            } else {
                lexical_node("target", "groupedcorruption original")
            };
            let receipt = engine.write(&[write]).unwrap();
            let table = if edge { "search_index_edges" } else { "search_index" };
            let value = if column == "body" { "groupedcorruption forged" } else { "forged-kind" };
            connection
                .execute(
                    &format!("UPDATE {table} SET {column}=?1 WHERE write_cursor=?2"),
                    rusqlite::params![value, receipt.row_cursors[0]],
                )
                .unwrap();
            assert!(
                matches!(
                    grouped_lexical(&engine, "groupedcorruption"),
                    Err(crate::EngineError::Storage)
                ),
                "{table}.{column}"
            );
            engine.close().unwrap();
        }
    }
}

#[test]
fn grouped_losing_ownerless_blob_refuses_before_the_diversity_cut() {
    let (_dir, engine, connection) = lexical_contract_store("losing-blob");
    let writes: Vec<_> =
        (0..300).map(|index| lexical_node(&format!("valid{index}"), "losingmalformed")).collect();
    engine.write(&writes).unwrap();
    let long = format!("losingmalformed {}", "noise ".repeat(1000));
    connection.execute("INSERT INTO search_index(rowid,body,kind,write_cursor) VALUES(10001,CAST(?1 AS BLOB),'chunk',999999)",[long]).unwrap();
    assert!(matches!(
        grouped_lexical(&engine, "losingmalformed"),
        Err(crate::EngineError::Storage)
    ));
    engine.close().unwrap();
}

#[test]
fn grouped_ownerless_keeps_snippets_and_o8_but_refuses_explain_and_evidence() {
    let (_dir, engine, connection) = lexical_contract_store("ownerless-boundary");
    engine.write(&[lexical_node("seed", "unmatched seed")]).unwrap();
    let body = format!("{} ownerlessneedle {}", "before ".repeat(30), "after ".repeat(30));
    for rowid in [-12i64, 10001] {
        connection.execute("INSERT INTO search_index(rowid,body,kind,write_cursor) VALUES(?1,?2,'chunk',999999)",rusqlite::params![rowid,&body]).unwrap();
    }
    let snippet = crate::SnippetOptions {
        max_bytes: 80,
        highlights: true,
        ..crate::SnippetOptions::default()
    };
    let result = engine
        .search_text_only_filtered_with_snippets(
            "ownerlessneedle",
            None,
            &crate::ReadView::default(),
            10,
            Some(&snippet),
            Some(&crate::CollapseOptions::new("parent").unwrap()),
        )
        .unwrap();
    assert_eq!(result.results.len(), 2);
    assert_eq!(result.grouping.as_ref().unwrap().returned_groups, 2);
    assert!(result
        .results
        .iter()
        .all(|hit| hit.id.space == crate::IdSpaceKind::Content && hit.source_id.is_none()));
    assert!(result.snippets.as_ref().unwrap().iter().all(|value| !value.spans.is_empty()));
    let search = |explain| {
        engine.search_reranked_view_with_ce_options(
            "ownerlessneedle",
            None,
            0,
            false,
            0.3,
            0,
            explain,
            &crate::ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions { observations: true, windows: None },
            Some(&crate::CollapseOptions::new("parent").unwrap()),
        )
    };
    let result = search(false).unwrap();
    let receipt = result.ce_observations.unwrap();
    assert_eq!(
        receipt.per_hit.iter().map(|hit| hit.record_version.as_str()).collect::<Vec<_>>(),
        ["ownerless_node_fts:-12", "ownerless_node_fts:10001"]
    );
    assert!(matches!(search(true), Err(crate::EngineError::Storage)));
    let frozen = engine
        .freeze_read_context(
            &crate::ReadContextV1::new(crate::ReadView::default(), crate::SearchFilter::default())
                .unwrap(),
        )
        .unwrap();
    let mut request = crate::EvidenceSearchRequestV1::new("ownerlessneedle".into(), frozen);
    request.collapse = Some(crate::CollapseOptions::new("parent").unwrap());
    assert!(matches!(engine.search_with_evidence(&request), Err(crate::EngineError::Evidence(_))));
    engine.close().unwrap();
}

#[test]
fn grouped_lexical_edge_kind_and_confidence_match_its_canonical_owner() {
    use crate::{
        EmbedderChoice, Engine, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        SourceId,
    };
    use std::collections::BTreeSet;
    let dir = tempfile::tempdir().unwrap();
    let engine =
        Engine::open_with_choice(dir.path().join("edge-kind.sqlite"), EmbedderChoice::None)
            .unwrap()
            .engine;
    let spec = |entity_class| ProjectionSpec {
        name: "parent".into(),
        roles: BTreeSet::from([ProjectionRole::Filterable]),
        source: None,
        fts: None,
        vector: None,
        entity_class,
    };
    engine
        .configure_projections(
            &[spec(PropertyEntityClass::Node), spec(PropertyEntityClass::Edge)],
            &[],
        )
        .unwrap();
    engine.write(&[lexical_node("a", "seed one"), lexical_node("b", "seed two")]).unwrap();
    let edge = |id: &str, confidence| PreparedWrite::Edge {
        kind: "link".into(),
        from: if id == "high" { "b" } else { "a" }.into(),
        to: if id == "high" { "a" } else { "b" }.into(),
        source_id: SourceId::new("lexical-contract").unwrap(),
        logical_id: Some(id.into()),
        body: Some("edgekindneedle evidence".into()),
        t_valid: None,
        t_invalid: None,
        confidence: Some(confidence),
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    };
    engine.write(&[edge("low", 0.1), edge("high", 0.9)]).unwrap();
    let text = grouped_lexical(&engine, "edgekindneedle").unwrap();
    assert!(text
        .results
        .iter()
        .all(|hit| hit.kind == "link" && hit.branch == crate::SoftFallbackBranch::TextEdge));
    engine.set_importance_reweight_enabled_for_test(true);
    let result = engine
        .search_reranked_view_with_ce_options(
            "edgekindneedle",
            None,
            0,
            false,
            0.3,
            0,
            true,
            &crate::ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&crate::CollapseOptions::new("parent").unwrap()),
        )
        .unwrap();
    assert_eq!(
        result.results.iter().map(|hit| hit.id.to_prefixed()).collect::<Vec<_>>(),
        ["l:high", "l:low"]
    );
    assert!((result.results[0].score - 3. / 32. * 0.9).abs() < 1e-12);
    assert!((result.results[1].score - 3. / 31. * 0.1).abs() < 1e-12);
    assert_eq!(result.explanation.as_ref().unwrap().per_hit[0].confidence, Some(0.9));
    assert_eq!(result.explanation.as_ref().unwrap().per_hit[1].confidence, Some(0.1));
    engine.close().unwrap();
}

#[test]
fn engine_minted_physical_witness_detects_ownerless_swap_without_public_or_visibility_drift() {
    let (_dir, engine, connection) = lexical_contract_store("physical-swap");
    engine.write(&[lexical_node("seed", "unmatched seed")]).unwrap();
    engine.drain(30_000).unwrap();
    connection.execute("INSERT INTO search_index(rowid,body,kind,write_cursor) VALUES(10001,'physicalwitnessneedle','chunk',999999)",[]).unwrap();
    let before_visibility = engine.read_visibility_state().unwrap();
    let first = grouped_lexical(&engine, "physicalwitnessneedle").unwrap();
    let first_grouping = first.grouping.as_ref().unwrap();
    assert!(first_grouping.same_grouped_sequence(first_grouping));
    assert!(first_grouping.same_grouped_sequence(&first_grouping.clone()));
    let encoded = serde_json::to_string(first_grouping).unwrap();
    let decoded: crate::GroupingDiagnostics = serde_json::from_str(&encoded).unwrap();
    assert_eq!(first_grouping, &decoded);
    assert_eq!(format!("{first_grouping:?}"), format!("{decoded:?}"));
    assert!(!first_grouping.same_grouped_sequence(&decoded));
    assert!(!decoded.same_grouped_sequence(&decoded));
    connection.execute("DELETE FROM search_index WHERE rowid=10001", []).unwrap();
    connection.execute("INSERT INTO search_index(rowid,body,kind,write_cursor) VALUES(-12,'physicalwitnessneedle','chunk',999999)",[]).unwrap();
    let second = grouped_lexical(&engine, "physicalwitnessneedle").unwrap();
    assert_eq!(engine.read_visibility_state().unwrap(), before_visibility);
    assert_eq!(first.results, second.results);
    assert_eq!(first.grouping, second.grouping);
    assert!(!first_grouping.same_grouped_sequence(second.grouping.as_ref().unwrap()));
    let empty = grouped_lexical(&engine, "nothingmatchesthis").unwrap().grouping.unwrap();
    assert_eq!(empty.returned_rows, 0);
    assert!(empty.same_grouped_sequence(&empty));
    assert!(!empty.same_grouped_sequence(first_grouping));
    engine.close().unwrap();
}

#[test]
fn physical_witness_is_not_a_public_material_or_authorization_commitment() {
    let (_dir, engine, connection) = lexical_contract_store("physical-material");
    engine.write(&[lexical_node("seed", "unmatched seed")]).unwrap();
    engine.drain(30_000).unwrap();
    connection.execute("INSERT INTO search_index(rowid,body,kind,write_cursor) VALUES(10001,'physicalmaterial first','chunk',999999)",[]).unwrap();
    let first = grouped_lexical(&engine, "physicalmaterial").unwrap();
    connection
        .execute("UPDATE search_index SET body='physicalmaterial other' WHERE rowid=10001", [])
        .unwrap();
    let second = grouped_lexical(&engine, "physicalmaterial").unwrap();
    assert_ne!(first.results[0].body, second.results[0].body);
    assert!(first.grouping.unwrap().same_grouped_sequence(second.grouping.as_ref().unwrap()));
    engine.close().unwrap();
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn physical_sequence_codec_distinguishes_scope_class_order_and_multiplicity(
        scope in "[a-z ]{0,16}", cursor in 1i64..100000,
    ) {
        use crate::collapse::witness::PhysicalSequence;
        let digest=|values:&[(&[u8],PhysicalIdentity)]| {
            let mut hash=PhysicalSequence::new(values.len()).unwrap();
            for (ordinal,(scope,identity)) in values.iter().enumerate() {hash.push(ordinal,scope,*identity).unwrap();}
            hash.finish().unwrap()
        };
        let node=PhysicalIdentity {class:0,locator:cursor};
        let edge=PhysicalIdentity {class:1,locator:cursor};
        let ownerless=PhysicalIdentity {class:2,locator:-cursor};
        let a=digest(&[(scope.as_bytes(),node),(scope.as_bytes(),ownerless)]);
        prop_assert_eq!(a,digest(&[(scope.as_bytes(),node),(scope.as_bytes(),ownerless)]));
        prop_assert_ne!(a,digest(&[(scope.as_bytes(),ownerless),(scope.as_bytes(),node)]));
        prop_assert_ne!(a,digest(&[(scope.as_bytes(),node)]));
        prop_assert_ne!(digest(&[(scope.as_bytes(),node)]),digest(&[(scope.as_bytes(),edge)]));
        let other=format!("{scope}x");
        prop_assert_ne!(digest(&[(scope.as_bytes(),node)]),digest(&[(other.as_bytes(),node)]));
        let mut hash=PhysicalSequence::new(1).unwrap();
        prop_assert!(hash.push(0,b"scope",PhysicalIdentity {class:0,locator:0}).is_err(), "zero canonical cursor must be refused");
    }
}
