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
                filter.property_predicates.push(crate::PropertyPredicate::Compare {
                    key: "gate".into(),
                    op: crate::PropertyComparisonOp::Eq,
                    value: PropertyValue::Int(1),
                });
            }
            let options = crate::CollapseOptions::new("parent").unwrap();
            let declarations =
                crate::collapse::keys::Declarations::load(&connection, &options, true, true)
                    .unwrap();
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
    filter.property_predicates.push(crate::PropertyPredicate::Compare {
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

#[cfg(test)]
mod store_helpers {
    pub(super) fn lexical_contract_store(
        name: &str,
    ) -> (tempfile::TempDir, crate::Engine, rusqlite::Connection) {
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
}
use store_helpers::lexical_contract_store;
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

#[test]
fn grouped_vector_preflight_refuses_corrupt_or_oversized_quant_mode_before_load_meta() {
    use crate::{
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, ProjectionVector,
        PropertyEntityClass, SourceId, TestEmbedderChoice,
    };
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    struct TinyEmbedder;
    impl Embedder for TinyEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("tiny-quant-guard", "1", 8)
        }
        fn embed(&self, _input: &str) -> Result<Vector, EmbedderError> {
            Ok(vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quant-guard.sqlite");
    let engine = Engine::open_with_test_choice_for_test(
        &path,
        TestEmbedderChoice::Caller(Arc::new(TinyEmbedder)),
    )
    .unwrap()
    .engine;
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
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
    engine
        .write(&[PreparedWrite::Node {
            kind: "chunk".into(),
            body: "quantguardneedle".into(),
            source_id: SourceId::new("quant-guard").unwrap(),
            logical_id: Some("q1".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([(
                "parent".into(),
                PropertyValue::String("g1".into()),
            )])),
        }])
        .unwrap();
    engine.drain(30_000).unwrap();

    let connection = rusqlite::Connection::open(&path).unwrap();
    let options = crate::CollapseOptions::new("parent").unwrap();
    let declarations =
        crate::collapse::keys::Declarations::load(&connection, &options, true, true).unwrap();
    let scope = crate::scope::ScopePredicate::unscoped();
    let input = crate::collapse::sources::LexicalInput {
        expression: "quantguardneedle",
        filter: None,
        view: crate::ReadView::default().freeze(),
        scope: &scope,
        options: &options,
    };
    let query_vec = TinyEmbedder.embed("quantguardneedle").unwrap();
    let db_key = path.to_string_lossy().to_string();

    // Positive control: valid bin1_f32 enters load_meta exactly once.
    crate::packed_vector::reset_load_meta_entries_for_test(&db_key);
    let mut arena = Arena::new(1).unwrap();
    crate::packed_vector::grouped::collect(
        &connection,
        &input,
        &declarations,
        &mut arena,
        &query_vec,
        &mut Vec::new(),
        &mut Vec::new(),
        false,
    )
    .unwrap();
    assert_eq!(crate::packed_vector::load_meta_entries_for_test(&db_key), 1);

    // Corrupt cases: oversized text, unsupported short tag, and non-text BLOB.
    let huge = "x".repeat(128 * 1024);
    for (label, sql, param) in [
        (
            "oversized_text",
            "UPDATE _fathomdb_embedder_profiles SET quant_mode=?1 WHERE profile='default'",
            rusqlite::types::Value::Text(huge),
        ),
        (
            "unknown_tag",
            "UPDATE _fathomdb_embedder_profiles SET quant_mode=?1 WHERE profile='default'",
            rusqlite::types::Value::Text("pq8_unsupported".into()),
        ),
        (
            "blob_type",
            "UPDATE _fathomdb_embedder_profiles SET quant_mode=?1 WHERE profile='default'",
            rusqlite::types::Value::Blob(b"bin1_f32".to_vec()),
        ),
    ] {
        connection.execute(sql, [param]).unwrap();
        crate::packed_vector::reset_load_meta_entries_for_test(&db_key);
        let mut arena = Arena::new(1).unwrap();
        let err = crate::packed_vector::grouped::collect(
            &connection,
            &input,
            &declarations,
            &mut arena,
            &query_vec,
            &mut Vec::new(),
            &mut Vec::new(),
            false,
        )
        .unwrap_err();
        assert!(
            matches!(err, crate::search::SearchReaderError::Evidence(crate::EngineError::Storage)),
            "{label}: expected Storage error, got {err:?}"
        );
        assert_eq!(
            crate::packed_vector::load_meta_entries_for_test(&db_key),
            0,
            "{label}: load_meta must not be entered before quant_mode is validated"
        );
    }

    // Restore valid quant_mode before close.
    connection
        .execute(
            "UPDATE _fathomdb_embedder_profiles SET quant_mode='bin1_f32' WHERE profile='default'",
            [],
        )
        .unwrap();
    engine.close().unwrap();
}

#[test]
fn grouped_dropped_edge_hits_contract_distinguishes_legacy_census_skips_census_and_propagates_decode_errors(
) {
    use crate::{
        InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        SearchFilter, SourceId,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let (_dir, engine, connection) = lexical_contract_store("dropped-edge-contract");
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "env".into(),
                roles: BTreeSet::from([ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let query = "droppededgewitness";
    engine
        .write(&[
            PreparedWrite::Node {
                kind: "chunk".into(),
                body: format!("{query} node body"),
                source_id: SourceId::new("dropped-edge").unwrap(),
                logical_id: Some("n1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(BTreeMap::from([
                    ("parent".into(), PropertyValue::String("g1".into())),
                    ("env".into(), PropertyValue::String("prod".into())),
                ])),
            },
            PreparedWrite::Node {
                kind: "chunk".into(),
                body: "unmatched endpoint".into(),
                source_id: SourceId::new("dropped-edge").unwrap(),
                logical_id: Some("n2".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "rel".into(),
                from: "n1".into(),
                to: "n2".into(),
                source_id: SourceId::new("dropped-edge").unwrap(),
                logical_id: Some("e1".into()),
                body: Some(format!("{query} edge body")),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .unwrap();
    engine.drain(30_000).unwrap();

    let match_expr =
        fathomdb_query::compile_text_query_with(query, &fathomdb_query::StopWordSet::default())
            .match_expression;
    let mut attr_filter = SearchFilter::default();
    attr_filter.attributes.push(("env".into(), "prod".into()));
    let collapse = crate::CollapseOptions::new("parent").unwrap();

    // (a) Legacy ungrouped explain search enters counterfactual census and reports dropped_edge_hits == 1.
    crate::search::reset_dropped_edge_census_calls_for_test(&match_expr);
    let legacy = engine
        .search_reranked_view_with_ce_options(
            query,
            Some(attr_filter.clone()),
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
            None,
        )
        .unwrap();
    assert!(legacy.grouping.is_none());
    assert_eq!(legacy.explanation.as_ref().unwrap().trace.dropped_edge_hits, 1);
    assert_eq!(crate::search::dropped_edge_census_calls_for_test(&match_expr), 1);

    // (b) Grouped explain search reports known-post-admission-work 0 with explicit grouped_v1
    // context and NEVER enters the legacy counterfactual census query.
    crate::search::reset_dropped_edge_census_calls_for_test(&match_expr);
    let grouped = engine
        .search_reranked_view_with_ce_options(
            query,
            Some(attr_filter),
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
            Some(&collapse),
        )
        .unwrap();
    assert_eq!(grouped.grouping.as_ref().unwrap().policy_id, "grouped_v1");
    assert_eq!(grouped.explanation.as_ref().unwrap().trace.dropped_edge_hits, 0);
    assert_eq!(crate::search::dropped_edge_census_calls_for_test(&match_expr), 0);

    // (c) Empty/no-attribute grouped explain preserves grouped_v1 context and u32 0.
    let no_attr = engine
        .search_reranked_view_with_ce_options(
            query,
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
            Some(&collapse),
        )
        .unwrap();
    assert_eq!(no_attr.grouping.as_ref().unwrap().policy_id, "grouped_v1");
    assert_eq!(no_attr.explanation.as_ref().unwrap().trace.dropped_edge_hits, 0);
    assert_eq!(crate::search::dropped_edge_census_calls_for_test(&match_expr), 0);

    // (d) Grouped row/query decode error propagates as Err(Storage), never collapsing to 0.
    connection
        .execute(
            "UPDATE search_index_edges SET body=CAST(body AS BLOB) WHERE write_cursor=(SELECT write_cursor FROM canonical_edges WHERE logical_id='e1')",
            [],
        )
        .unwrap();
    let decode_err = engine
        .search_reranked_view_with_ce_options(
            query,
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
            Some(&collapse),
        )
        .unwrap_err();
    assert!(matches!(decode_err, crate::EngineError::Storage));
    assert_eq!(crate::search::dropped_edge_census_calls_for_test(&match_expr), 0);
    engine.close().unwrap();
}

#[test]
fn grouped_scratch_envelope_is_quantified_and_bounded_under_64kib_across_collector_sql_and_ce() {
    use crate::collapse::ce::Ranking;
    use crate::collapse::sources::{sql_params_working_bytes, working_bound, LexicalInput};
    use crate::collapse::witness::PhysicalSequence;
    use crate::{
        CePoolSummary, CollapseOptions, GroupingSourceDiagnostics, GroupingStageDiagnostics,
        PropertyComparisonOp, PropertyPredicate, ReadView, SearchFilter,
    };
    use rusqlite::types::Value;
    use std::mem::size_of;

    // Transparently excluded per ADR-0.8.37 §11: SQLite internal VM/sort allocations,
    // embedder/reranker model weights, and packed vector chunk buffers.
    const SCRATCH_BUDGET: usize = 65_536;

    // 1. Collector / arena / witness fixed scratch upper bound.
    let collector_scratch = 4096 // incoming key [u8; 4096]
        + 1024 * size_of::<u16>() // order [u16; 1024]
        + 100 * size_of::<u16>() // selected [u16; 100]
        + 100 * size_of::<bool>() // vector_membership [bool; 100]
        + 4 * size_of::<GroupingSourceDiagnostics>()
        + 11 * size_of::<GroupingStageDiagnostics>()
        + size_of::<PhysicalSequence>();
    assert!(
        collector_scratch <= 16_384,
        "collector scratch {collector_scratch} exceeded 16 KiB partition"
    );

    // 2. Adversarial SQL / parameter working bound vs actual built capacities.
    let (_dir, engine, connection) = lexical_contract_store("scratch-sql");
    engine
        .configure_projections(
            &[crate::ProjectionSpec {
                name: "tag".into(),
                roles: std::collections::BTreeSet::from([crate::ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: crate::PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let options = CollapseOptions::new("parent").unwrap();
    let view = ReadView::default().freeze();
    let scope = crate::scope::ScopePredicate::unscoped();

    // Oversized filter refuses BEFORE SQL construction.
    let mut oversized_filter = SearchFilter::default();
    for i in 0..6 {
        oversized_filter.property_predicates.push(PropertyPredicate::Compare {
            key: "tag".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String(format!("{i:02}-{}", "x".repeat(512))),
        });
    }
    let oversized_input = LexicalInput {
        expression: "scratchneedle",
        filter: Some(&oversized_filter),
        view,
        scope: &scope,
        options: &options,
    };
    assert!(working_bound(&oversized_input).is_err());

    // Maximal accepted filter stays strictly within working_bound and 64 KiB total scratch.
    let mut max_filter = SearchFilter {
        kind: Some("k".repeat(128)),
        source_type: Some("s".repeat(128)),
        status: Some("active".into()),
        created_after: Some(1_700_000_000),
        attributes: vec![("tag".into(), "a".repeat(200)), ("parent".into(), "b".repeat(200))],
        property_predicates: vec![
            PropertyPredicate::Compare {
                key: "tag".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("p".repeat(200)),
            },
            PropertyPredicate::Compare {
                key: "parent".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("q".repeat(200)),
            },
        ],
    };
    let max_input = LexicalInput {
        expression: "scratchneedle",
        filter: Some(&max_filter),
        view,
        scope: &scope,
        options: &options,
    };
    let predicted = working_bound(&max_input).unwrap();
    assert!(predicted <= 49_152);

    let mut node_params = vec![Value::Null, Value::Integer(view.edge_now())];
    let mut node_scope = String::new();
    scope.append_sql_values("+cn.scope", &mut node_scope, &mut node_params);
    let node_filter_sql = crate::filter::append_node_eligibility_sql_view(
        &connection,
        Some(&max_filter),
        "cn",
        &mut node_params,
        &view.view,
    )
    .unwrap();
    let node_sql = format!(
        "SELECT search_index.write_cursor,search_index.rowid,bm25(search_index),cn.write_cursor IS NOT NULL AS owned,\
         search_index.body,search_index.kind,cn.write_cursor IS NULL OR search_index.body IS cn.body,\
         cn.write_cursor IS NULL OR search_index.kind IS cn.kind \
         FROM search_index LEFT JOIN canonical_nodes cn ON cn.write_cursor=search_index.write_cursor \
         WHERE search_index MATCH ?1 AND ?2 IS NOT NULL AND ({node_scope} OR cn.write_cursor IS NULL){node_filter_sql}"
    );
    let node_working =
        sql_params_working_bytes(node_sql.capacity(), node_params.capacity(), &node_params)
            .unwrap();
    assert!(
        node_working <= 16_384 && node_working <= predicted,
        "node_working={node_working}, predicted={predicted}"
    );
    assert!(
        node_working + collector_scratch <= SCRATCH_BUDGET,
        "node_working ({node_working}) + collector ({collector_scratch}) > {SCRATCH_BUDGET}"
    );

    // 3. Adversarial CE max-admission (n=160, max_windows=4, max_total_pairs=160) scratch bound.
    // Owned CE bodies are accounted to the 16 MiB TextLedger, not the 64 KiB scratch envelope.
    let ce_scratch_upper = size_of::<Ranking>()
        + 1024 * size_of::<u16>() // diverse / next index array
        + 160 * size_of::<&str>() // bodies slice vec
        + 160 * size_of::<Vec<(u32, u32)>>() // outer plans vec
        + 160 * 4 * size_of::<(u32, u32)>() // inner spans up to 4 per candidate
        + 160 * size_of::<&str>() // exact-capacity passages vec (<= max_total_pairs)
        + 160 * size_of::<f32>() // logits vec
        + 160 * (size_of::<crate::CeWinnerSpan>() + 32 + 64) // CePairScore + 64B hex sha256
        + size_of::<CePoolSummary>();
    assert!(
        ce_scratch_upper <= SCRATCH_BUDGET,
        "quantified CE max-admission scratch {ce_scratch_upper} exceeded {SCRATCH_BUDGET}"
    );

    // Live 160-candidate CE admission succeeds, while 161 refuses before scoring.
    max_filter.kind = None;
    let writes: Vec<_> = (0..165)
        .map(|i| crate::PreparedWrite::Node {
            kind: "chunk".into(),
            body: format!("cescratch160 doc-{i:03}"),
            source_id: crate::SourceId::new("scratch-ce").unwrap(),
            logical_id: Some(format!("c{i:03}")),
            state: crate::InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(std::collections::BTreeMap::from([(
                "parent".into(),
                PropertyValue::Int(i),
            )])),
        })
        .collect();
    engine.write(&writes).unwrap();
    engine.drain(30_000).unwrap();
    let scorer_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let scorer_calls_ref = scorer_calls.clone();
    let _scorer = crate::rerank::install_test_ce_scorer_for_test(
        "cescratch160",
        std::sync::Arc::new(move |_, bodies| {
            scorer_calls_ref.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            vec![1.0; bodies.len()]
        }),
    );
    let ok_160 = engine
        .search_reranked_view_with_ce_options(
            "cescratch160",
            None,
            160,
            false,
            0.5,
            160,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions { observations: true, windows: None },
            Some(&options),
        )
        .unwrap();
    assert_eq!(ok_160.ce_observations.as_ref().unwrap().unique_pairs_attempted, 160);
    assert_eq!(scorer_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    let err_161 = engine
        .search_reranked_view_with_ce_options(
            "cescratch160",
            None,
            161,
            false,
            0.5,
            161,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&options),
        )
        .unwrap_err();
    assert!(matches!(err_161, crate::EngineError::InvalidArgument { .. }));
    assert_eq!(
        scorer_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "161-candidate admission must refuse before invoking CE scorer"
    );
    engine.close().unwrap();
}

#[test]
fn grouped_evidence_source_precopy_counter_and_16mib_coexistence_proof() {
    use crate::provenance::SourceLocator;
    use crate::{
        ArtifactRevisionId, CanonicalHash, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, ProvenancedNodeV1, SourceDependencyRegistrationV1,
        SourceId, SourceRevisionId, SourceVersionId, TestEmbedderChoice, WriteProvenanceV1,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("source-coexistence.sqlite"),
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

    let pnode = |id: &str, body: String, props: Option<BTreeMap<String, PropertyValue>>, prov| {
        PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            logical_id: Some(id.into()),
            kind: "document".into(),
            body,
            source_id: SourceId::new("coexist-src").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: props,
            provenance: prov,
        })
    };

    // (a) 17 MiB source behind a short claim refuses BEFORE entering source loader.
    let huge_body = "h".repeat(17 * 1024 * 1024);
    let huge_hash = crate::canonical_body_hash(&huge_body);
    engine
        .write(&[
            pnode(
                "huge-root",
                huge_body,
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("huge-root-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
            ),
            pnode(
                "huge-claim",
                "precopyhugeclaim".into(),
                None,
                WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("huge-claim-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    SourceRevisionId::new("huge-root-r1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(huge_hash).unwrap(),
                ),
            ),
        ])
        .unwrap();

    // (b) Coexistence within 16 MiB: 3 MiB source + 1.5 MiB derived body + properties + dependency + explain + token.
    let fit_source = "f".repeat(3 * 1024 * 1024);
    let fit_hash = crate::canonical_body_hash(&fit_source);
    let fit_claim_body = format!("coexistfitclaim {}", "c".repeat(1_500_000));
    engine
        .write(&[
            pnode(
                "fit-root",
                fit_source,
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("fit-root-r1").unwrap(),
                    SourceVersionId::new("v2").unwrap(),
                ),
            ),
            pnode(
                "fit-claim",
                fit_claim_body,
                Some(BTreeMap::from([("parent".into(), PropertyValue::String("grp-fit".into()))])),
                WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("fit-claim-r1").unwrap(),
                    SourceVersionId::new("v2").unwrap(),
                    SourceRevisionId::new("fit-root-r1").unwrap(),
                    SourceLocator::utf8_bytes(0, 64),
                    CanonicalHash::sha256(fit_hash).unwrap(),
                ),
            ),
        ])
        .unwrap();
    engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("dep-fit-1", "fit-root-r1", "fit-claim-r1")
                .unwrap(),
        )
        .unwrap();

    // (c) Coexistence OVERFLOW: 4 MiB claim body (*3 = 12 MiB) + 3 MiB source (*2 = 6 MiB) = 18 MiB > 16 MiB,
    // even though neither body alone exceeds 16 MiB. Must refuse BEFORE entering source loader.
    let overflow_source = "o".repeat(3 * 1024 * 1024);
    let overflow_hash = crate::canonical_body_hash(&overflow_source);
    let overflow_claim = format!("coexistoverflowclaim {}", "z".repeat(4 * 1024 * 1024));
    engine
        .write(&[
            pnode(
                "overflow-root",
                overflow_source,
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("overflow-root-r1").unwrap(),
                    SourceVersionId::new("v3").unwrap(),
                ),
            ),
            pnode(
                "overflow-claim",
                overflow_claim,
                Some(BTreeMap::from([("parent".into(), PropertyValue::String("grp-ovf".into()))])),
                WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("overflow-claim-r1").unwrap(),
                    SourceVersionId::new("v3").unwrap(),
                    SourceRevisionId::new("overflow-root-r1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(overflow_hash).unwrap(),
                ),
            ),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();

    let frozen = engine
        .freeze_read_context(
            &crate::ReadContextV1::new(crate::ReadView::default(), crate::SearchFilter::default())
                .unwrap(),
        )
        .unwrap();
    let collapse = crate::CollapseOptions::new("parent").unwrap();

    // Check (a): 17 MiB refused BEFORE source loader copy.
    crate::evidence::reset_source_loader_entries_for_test("huge-root-r1");
    let mut req_huge =
        crate::EvidenceSearchRequestV1::new("precopyhugeclaim".into(), frozen.clone());
    req_huge.collapse = Some(collapse.clone());
    assert!(matches!(
        engine.search_with_evidence(&req_huge),
        Err(crate::EngineError::InvalidArgument { .. })
    ));
    assert_eq!(
        crate::evidence::source_loader_entries_for_test("huge-root-r1"),
        0,
        "17 MiB canonical source must be refused before load_canonical_source_artifact_row copies it"
    );

    // Check (b): Coexistence within 16 MiB succeeds with source loader entered exactly once.
    crate::evidence::reset_source_loader_entries_for_test("fit-root-r1");
    let mut req_fit = crate::EvidenceSearchRequestV1::new("coexistfitclaim".into(), frozen.clone());
    req_fit.collapse = Some(collapse.clone());
    req_fit.include_explanation = true;
    let fit_res = engine.search_with_evidence(&req_fit).unwrap();
    assert_eq!(fit_res.evidence.len(), 1);
    assert_eq!(crate::evidence::source_loader_entries_for_test("fit-root-r1"), 1);
    let fit_grouping = fit_res.search_result.grouping.as_ref().unwrap();
    assert!(fit_grouping.same_grouped_sequence(fit_grouping));
    let resolved = engine
        .resolve_evidence(&crate::EvidenceResolveRequestV1 {
            schema_version: 1,
            evidence_ref: fit_res.evidence[0].evidence_ref.clone(),
            context: frozen.clone(),
        })
        .unwrap();
    assert_eq!(resolved.dependency.as_ref().unwrap().dependency_id.as_str(), "dep-fit-1");

    // Check (c): Combined output + source coexistence overflow refuses BEFORE source loader copy.
    crate::evidence::reset_source_loader_entries_for_test("overflow-root-r1");
    let mut req_ovf = crate::EvidenceSearchRequestV1::new("coexistoverflowclaim".into(), frozen);
    req_ovf.collapse = Some(collapse);
    req_ovf.include_explanation = true;
    assert!(matches!(
        engine.search_with_evidence(&req_ovf),
        Err(crate::EngineError::InvalidArgument { .. })
    ));
    assert_eq!(
        crate::evidence::source_loader_entries_for_test("overflow-root-r1"),
        0,
        "combined 16 MiB ledger overflow must refuse before source loader copies canonical source"
    );
    engine.close().unwrap();
}

#[test]
fn grouped_scope_and_eligibility_precede_observable_key_and_row_errors() {
    use crate::{
        InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass, ReadView,
        SearchFilter, SourceId, TestEmbedderChoice,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("eligibility-precedence.sqlite");
    let engine = crate::Engine::open_with_test_choice_for_test(
        &path,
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

    let mk_node = |id: &str, kind: &str, state: InitialState, until: Option<i64>, parent: &str| {
        PreparedWrite::Node {
            kind: kind.into(),
            body: format!("eligprecedence {id}"),
            source_id: SourceId::new("elig-prec").unwrap(),
            logical_id: Some(id.into()),
            state,
            reason: None,
            valid_from: None,
            valid_until: until,
            properties: Some(BTreeMap::from([(
                "parent".into(),
                PropertyValue::String(parent.into()),
            )])),
        }
    };
    let r_ok =
        engine.write(&[mk_node("eligible", "chunk", InitialState::Active, None, "ok")]).unwrap();
    let r_sup = engine
        .write(&[mk_node("superseded-n", "chunk", InitialState::Active, None, "s1")])
        .unwrap();
    engine.write(&[mk_node("superseded-n", "chunk", InitialState::Active, None, "s2")]).unwrap();
    let r_inact =
        engine.write(&[mk_node("inactive-n", "chunk", InitialState::Pending, None, "in")]).unwrap();
    let r_kind =
        engine.write(&[mk_node("wrong-kind", "other", InitialState::Active, None, "wk")]).unwrap();
    let r_exp = engine
        .write(&[mk_node("expired-n", "chunk", InitialState::Active, Some(100), "ex")])
        .unwrap();
    let r_scope =
        engine.write(&[mk_node("other-scope", "chunk", InitialState::Active, None, "os")]).unwrap();
    engine.drain(30_000).unwrap();

    let connection = rusqlite::Connection::open(&path).unwrap();
    // Move `other-scope` to a different scope so a default-scoped query cannot see it.
    connection
        .execute(
            "UPDATE canonical_nodes SET scope='forbidden' WHERE write_cursor=?1",
            [r_scope.row_cursors[0]],
        )
        .unwrap();
    // Poison CPV rows of EVERY ineligible node with >4096-byte strings, invalid boolean, or NUL.
    let huge = "p".repeat(5000);
    for (cursor, vtype, text, bool_val) in [
        (r_sup.row_cursors[0], "string", Some(huge.as_str()), None::<i64>),
        (r_inact.row_cursors[0], "boolean", None, Some(2)),
        (r_kind.row_cursors[0], "string", Some("nul\0byte"), None),
        (r_exp.row_cursors[0], "string", Some(huge.as_str()), None),
        (r_scope.row_cursors[0], "string", Some("nul\0byte"), None),
    ] {
        connection
            .execute(
                "UPDATE canonical_property_values SET value_type=?1, text_val=?2, bool_val=?3 WHERE entity_class='node' AND write_cursor=?4 AND attr_name='parent'",
                rusqlite::params![vtype, text, bool_val, cursor],
            )
            .unwrap();
    }
    // Also poison the superseded node's FTS row with a BLOB body.
    connection
        .execute(
            "UPDATE search_index SET body=CAST(body AS BLOB) WHERE write_cursor=?1",
            [r_sup.row_cursors[0]],
        )
        .unwrap();

    let filter = SearchFilter { kind: Some("chunk".into()), ..SearchFilter::default() };
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let collapse = crate::CollapseOptions::new("parent").unwrap();
    let res = engine
        .search_text_only_filtered_with_snippets(
            "eligprecedence",
            Some(filter.clone()),
            &view,
            10,
            None,
            Some(&collapse),
        )
        .unwrap();
    let ids: Vec<_> = res.results.iter().map(|h| h.id.to_prefixed()).collect();
    assert_eq!(ids, ["l:eligible", "l:superseded-n"]);

    // Now poison the ELIGIBLE node's CPV row: >4096 bytes -> InvalidArgument, invalid bool -> Storage.
    connection
        .execute(
            "UPDATE canonical_property_values SET text_val=?1 WHERE entity_class='node' AND write_cursor=?2 AND attr_name='parent'",
            rusqlite::params![huge, r_ok.row_cursors[0]],
        )
        .unwrap();
    assert!(matches!(
        engine.search_text_only_filtered_with_snippets(
            "eligprecedence",
            Some(filter.clone()),
            &view,
            10,
            None,
            Some(&collapse),
        ),
        Err(crate::EngineError::InvalidArgument { .. })
    ));
    connection
        .execute(
            "UPDATE canonical_property_values SET value_type='string', text_val=?1, bool_val=NULL WHERE entity_class='node' AND write_cursor=?2 AND attr_name='parent'",
            rusqlite::params!["nul\0byte", r_ok.row_cursors[0]],
        )
        .unwrap();
    assert!(matches!(
        engine.search_text_only_filtered_with_snippets(
            "eligprecedence",
            Some(filter),
            &view,
            10,
            None,
            Some(&collapse),
        ),
        Err(crate::EngineError::Storage)
    ));
    engine.close().unwrap();
}

#[test]
fn grouped_exact_100000_observation_cap_has_no_lookahead_on_lexical_and_vector_sources() {
    use crate::{
        Engine, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyEntityClass,
        TestEmbedderChoice,
    };
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    struct EightDim;
    impl Embedder for EightDim {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("exact-cap-8d", "1", 8)
        }
        fn embed(&self, _input: &str) -> Result<Vector, EmbedderError> {
            Ok(vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exact-100k.sqlite");
    let engine = Engine::open_with_test_choice_for_test(
        &path,
        TestEmbedderChoice::Caller(Arc::new(EightDim)),
    )
    .unwrap()
    .engine;
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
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
    engine.drain(30_000).unwrap();

    // Seed one active eligible canonical node (unrelated body so Part B's `exactcap100k` FTS
    // table stays clean) so `Eligibility::lookup` admits its `write_cursor`.
    let active_cursor = engine
        .write(&[crate::PreparedWrite::Node {
            kind: "chunk".into(),
            body: "vec_cap_eligible_seed".into(),
            source_id: crate::SourceId::new("test:vec-cap").unwrap(),
            logical_id: Some("vec-cap-eligible-seed".into()),
            state: crate::InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(std::collections::BTreeMap::from([(
                "parent".to_string(),
                crate::PropertyValue::String("p1".to_string()),
            )])),
        }])
        .unwrap()
        .cursor as i64;
    engine.drain(30_000).unwrap();

    let mut connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute("DELETE FROM _fathomdb_vector_chunks", []).unwrap();
    connection.execute("DELETE FROM search_index", []).unwrap();
    let options = crate::CollapseOptions::new("parent").unwrap();
    let declarations =
        crate::collapse::keys::Declarations::load(&connection, &options, true, true).unwrap();
    let scope = crate::scope::ScopePredicate::unscoped();
    let query_vec = EightDim.embed("exactcap100k").unwrap();

    // Part A1 (ADR #116 P0): 100,000 tombstoned/superseded slots ahead of 1 active head MUST NOT
    // exhaust the 100,000 observation budget or lose recall.
    let chunk_rows: usize = 250;
    let mut active_rowids_blob = Vec::with_capacity(chunk_rows * 8);
    for _ in 0..chunk_rows {
        active_rowids_blob.extend_from_slice(&active_cursor.to_le_bytes());
    }
    let zero_rowids_blob = vec![0u8; chunk_rows * 8];
    let bin_blob = vec![0u8; chunk_rows]; // 8 dim -> 1 byte per slot
    let mut full_mask = vec![0xffu8; chunk_rows.div_ceil(8)];
    let rem = chunk_rows & 7;
    if rem != 0 {
        let last = full_mask.len() - 1;
        full_mask[last] = (1u8 << rem) - 1;
    }
    let empty_mask = vec![0u8; chunk_rows.div_ceil(8)];
    let active_lc_blob = vec![0u8; chunk_rows];
    let superseded_lc_blob = vec![2u8; chunk_rows];
    let ts_blob = vec![0u8; chunk_rows * 8];
    let statuses_blob = vec![0u8; chunk_rows * 2];
    {
        let tx = connection.transaction().unwrap();
        let mut stmt = tx
            .prepare(
                "INSERT INTO _fathomdb_vector_chunks(\
                 chunk_id,scope,kind,source_type,row_count,live_count,active_head_count,\
                 min_valid_from,max_valid_until,min_created_at,max_created_at,\
                 rowids_blob,bin_blob,active_mask,lifecycle_blob,\
                 valid_from_blob,valid_until_blob,created_at_blob,statuses_blob)\
                 VALUES(?1,'','chunk','doc',?2,?3,?4,0,?11,0,?11,\
                        ?5,?6,?7,?8,?9,?9,?9,?10)",
            )
            .unwrap();
        // 400 chunks x 250 superseded slots = 100,000 superseded slots (active_head_count = 0)
        // plus 1 mixed chunk (249 tombstoned/superseded + 1 active head at slot 249).
        for cid in 1..=400_i64 {
            stmt.execute(rusqlite::params![
                cid,
                chunk_rows as i64,
                chunk_rows as i64,
                0_i64,
                &active_rowids_blob,
                &bin_blob,
                &full_mask,
                &superseded_lc_blob,
                &ts_blob,
                &statuses_blob,
                i64::MAX
            ])
            .unwrap();
        }
        let mut mixed_lc = vec![2u8; chunk_rows];
        mixed_lc[chunk_rows - 1] = 0;
        stmt.execute(rusqlite::params![
            401_i64,
            chunk_rows as i64,
            chunk_rows as i64,
            1_i64,
            &active_rowids_blob,
            &bin_blob,
            &full_mask,
            &mixed_lc,
            &ts_blob,
            &statuses_blob,
            i64::MAX
        ])
        .unwrap();
        // Also add a tombstoned-only chunk with live_count = 0 and active_head_count = 0
        // (consistent with empty_mask) to prove dead slots don't charge budget.
        stmt.execute(rusqlite::params![
            402_i64,
            chunk_rows as i64,
            0_i64,
            0_i64,
            &zero_rowids_blob,
            &bin_blob,
            &empty_mask,
            &active_lc_blob,
            &ts_blob,
            &statuses_blob,
            i64::MAX
        ])
        .unwrap();
        drop(stmt);
        tx.commit().unwrap();
    }
    let input = crate::collapse::sources::LexicalInput {
        expression: "exactcap100k",
        filter: None,
        view: crate::ReadView::default().freeze(),
        scope: &scope,
        options: &options,
    };
    {
        let mut arena = Arena::new(1).unwrap();
        let mut sources = Vec::new();
        let mut stages = Vec::new();
        crate::packed_vector::grouped::collect(
            &connection,
            &input,
            &declarations,
            &mut arena,
            &query_vec,
            &mut sources,
            &mut stages,
            false,
        )
        .unwrap();
        assert_eq!(sources[0].source, "vector");
        assert!(sources[0].domain_complete, "superseded/tombstoned slots must not exhaust budget");
        assert_eq!(sources[0].stop_reason, "domain_end");
        assert_eq!(
            sources[0].retained_candidates, 1,
            "active head behind 100k superseded must be recalled"
        );
    }

    // Part A2 (ADR #116 P0): Exact 100,000 active eligible heads => domain_end;
    // 100,001 active eligible heads => observation_budget and stops BEFORE corrupt chunk 402!
    connection.execute("DELETE FROM _fathomdb_vector_chunks", []).unwrap();
    {
        let tx = connection.transaction().unwrap();
        let mut stmt = tx
            .prepare(
                "INSERT INTO _fathomdb_vector_chunks(\
                 chunk_id,scope,kind,source_type,row_count,live_count,active_head_count,\
                 min_valid_from,max_valid_until,min_created_at,max_created_at,\
                 rowids_blob,bin_blob,active_mask,lifecycle_blob,\
                 valid_from_blob,valid_until_blob,created_at_blob,statuses_blob)\
                 VALUES(?1,'','chunk','doc',?2,?3,?4,0,?11,0,?11,\
                        ?5,?6,?7,?8,?9,?9,?9,?10)",
            )
            .unwrap();
        for cid in 1..=400_i64 {
            stmt.execute(rusqlite::params![
                cid,
                chunk_rows as i64,
                chunk_rows as i64,
                chunk_rows as i64,
                &active_rowids_blob,
                &bin_blob,
                &full_mask,
                &active_lc_blob,
                &ts_blob,
                &statuses_blob,
                i64::MAX
            ])
            .unwrap();
        }
        // Chunk 401 supplies the 100,001st active eligible head.
        stmt.execute(rusqlite::params![
            401_i64,
            1_i64,
            1_i64,
            1_i64,
            active_cursor.to_le_bytes().as_slice(),
            [0u8].as_slice(),
            [1u8].as_slice(),
            [0u8].as_slice(),
            0i64.to_le_bytes().as_slice(),
            [0u8, 0u8].as_slice(),
            i64::MAX
        ])
        .unwrap();
        // Chunk 402 has a corrupt 1-byte rowids_blob: if collect() reads past the 100,001st slot, it errors!
        stmt.execute(rusqlite::params![
            402_i64,
            1_i64,
            1_i64,
            1_i64,
            b"X".as_slice(),
            b"X".as_slice(),
            b"X".as_slice(),
            b"X".as_slice(),
            b"X".as_slice(),
            b"X".as_slice(),
            i64::MAX
        ])
        .unwrap();
        drop(stmt);
        tx.commit().unwrap();
    }
    let mut arena = Arena::new(1).unwrap();
    let mut sources = Vec::new();
    let mut stages = Vec::new();
    crate::packed_vector::grouped::collect(
        &connection,
        &input,
        &declarations,
        &mut arena,
        &query_vec,
        &mut sources,
        &mut stages,
        false,
    )
    .unwrap();
    assert_eq!(sources[0].source, "vector");
    assert_eq!(sources[0].eligible_observations, None);
    assert!(!sources[0].domain_complete);
    assert_eq!(sources[0].stop_reason, "observation_budget");

    // Drop chunks 401 and 402 -> exact 100,000 active eligible heads => domain_end (no off-by-one)!
    connection
        .execute("DELETE FROM _fathomdb_vector_chunks WHERE chunk_id IN (401, 402)", [])
        .unwrap();
    let mut arena = Arena::new(1).unwrap();
    let mut sources = Vec::new();
    let mut stages = Vec::new();
    crate::packed_vector::grouped::collect(
        &connection,
        &input,
        &declarations,
        &mut arena,
        &query_vec,
        &mut sources,
        &mut stages,
        false,
    )
    .unwrap();
    assert!(
        sources[0].domain_complete,
        "exact 100,000 active eligible heads must complete at domain_end"
    );
    assert_eq!(sources[0].stop_reason, "domain_end");

    // Part B: Lexical node_fts exact 100,000 rows + poisoned row 100,001 (worse BM25, BLOB body).
    {
        let tx = connection.transaction().unwrap();
        let mut stmt = tx
            .prepare(
                "INSERT INTO search_index(rowid,body,kind,write_cursor) VALUES(?1,?2,'chunk',?3)",
            )
            .unwrap();
        for i in 1..=100_000_i64 {
            stmt.execute(rusqlite::params![i, "exactcap100k", 900_000_000 + i]).unwrap();
        }
        // Row 100,001 has worse BM25 (longer doc) AND BLOB body: any lookahead fails with Storage!
        stmt.execute(rusqlite::params![
            100_001_i64,
            b"exactcap100k pad1 pad2 pad3 pad4 pad5 pad6 pad7 pad8".as_slice(),
            900_100_001_i64
        ])
        .unwrap();
        drop(stmt);
        tx.commit().unwrap();
    }
    let at_cap = grouped_lexical(&engine, "exactcap100k").unwrap();
    let at_cap_grp = at_cap.grouping.as_ref().unwrap();
    let node_src = at_cap_grp.sources.iter().find(|s| s.source == "node_fts").unwrap();
    assert_eq!(node_src.eligible_observations, Some(100_000));
    assert!(!node_src.domain_complete);
    assert_eq!(node_src.stop_reason, "observation_budget");
    assert!(!at_cap_grp.source_domains_complete);

    // Delete poisoned row 100,001 and one valid row -> 99,999 rows => domain_end!
    connection.execute("DELETE FROM search_index WHERE rowid IN (100000, 100001)", []).unwrap();
    let under_cap = grouped_lexical(&engine, "exactcap100k").unwrap();
    let under_grp = under_cap.grouping.as_ref().unwrap();
    let node_src = under_grp.sources.iter().find(|s| s.source == "node_fts").unwrap();
    assert_eq!(node_src.eligible_observations, Some(99_999));
    assert!(node_src.domain_complete);
    assert_eq!(node_src.stop_reason, "domain_end");
    assert!(under_grp.source_domains_complete);
    engine.close().unwrap();
}

#[test]
fn grouped_preselection_branch_skips_superseded_and_enforces_exact_100000_cap() {
    use crate::{Engine, TestEmbedderChoice};
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    struct EightDim;
    impl Embedder for EightDim {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("preselect-cap-8d", "1", 8)
        }
        fn embed(&self, _input: &str) -> Result<Vector, EmbedderError> {
            Ok(vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("grouped-preselect-cap.sqlite");
    let opened = Engine::open_with_test_choice_for_test(
        &path,
        TestEmbedderChoice::Caller(Arc::new(EightDim)),
    )
    .unwrap();
    let engine = opened.engine;
    engine
        .configure_projections(
            &[
                crate::ProjectionSpec {
                    name: "parent".into(),
                    roles: BTreeSet::from([crate::ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: crate::PropertyEntityClass::Node,
                },
                crate::ProjectionSpec {
                    name: "flag".into(),
                    roles: BTreeSet::from([crate::ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: crate::PropertyEntityClass::Node,
                },
                crate::ProjectionSpec {
                    name: "body".into(),
                    roles: BTreeSet::from([crate::ProjectionRole::Searchable]),
                    source: None,
                    fts: None,
                    vector: Some(crate::ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["chunk".into()]),
                    }),
                    entity_class: crate::PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .unwrap();
    let active_c = engine
        .write(&[crate::PreparedWrite::Node {
            kind: "chunk".into(),
            body: "preselect_active_seed".into(),
            source_id: crate::SourceId::new("test:preselect").unwrap(),
            logical_id: Some("pre-active".into()),
            state: crate::InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(std::collections::BTreeMap::from([
                ("parent".to_string(), crate::PropertyValue::String("p1".to_string())),
                ("flag".to_string(), crate::PropertyValue::String("true".to_string())),
            ])),
        }])
        .unwrap()
        .cursor as i64;
    engine.drain(30_000).unwrap();
    let sup_c = engine
        .write(&[crate::PreparedWrite::Node {
            kind: "chunk".into(),
            body: "preselect_sup_v1".into(),
            source_id: crate::SourceId::new("test:preselect").unwrap(),
            logical_id: Some("pre-sup".into()),
            state: crate::InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(std::collections::BTreeMap::from([
                ("parent".to_string(), crate::PropertyValue::String("p2".to_string())),
                ("flag".to_string(), crate::PropertyValue::String("true".to_string())),
            ])),
        }])
        .unwrap()
        .cursor as i64;
    engine.drain(30_000).unwrap();
    engine
        .write(&[crate::PreparedWrite::Node {
            kind: "chunk".into(),
            body: "preselect_sup_v2".into(),
            source_id: crate::SourceId::new("test:preselect").unwrap(),
            logical_id: Some("pre-sup".into()),
            state: crate::InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(std::collections::BTreeMap::from([
                ("parent".to_string(), crate::PropertyValue::String("p2".to_string())),
                ("flag".to_string(), crate::PropertyValue::String("false".to_string())),
            ])),
        }])
        .unwrap();
    engine.drain(30_000).unwrap();
    engine.close().unwrap();

    let conn = rusqlite::Connection::open(&path).unwrap();
    let pre_filter = crate::SearchFilter {
        kind: Some("chunk".into()),
        attributes: vec![("flag".into(), "true".into())],
        ..Default::default()
    };
    assert!(
        crate::filter::filter_needs_preselection(
            Some(&conn),
            Some(&pre_filter),
            &crate::ReadView::default(),
        )
        .unwrap(),
        "flag='true' must exercise the grouped.rs preselection branch"
    );
    let chunk_id: i64 = conn
        .query_row("SELECT chunk_id FROM _fathomdb_vector_row_loc WHERE rowid = ?1", [sup_c], |r| {
            r.get(0)
        })
        .unwrap();
    let scope = crate::scope::ScopePredicate::unscoped();
    let query_vec = EightDim.embed("preselect").unwrap();
    let opts = crate::CollapseOptions::new("parent").unwrap();
    let decls = crate::collapse::keys::Declarations::load(&conn, &opts, true, true).unwrap();
    let input = crate::collapse::sources::LexicalInput {
        expression: "preselect",
        filter: Some(&pre_filter),
        view: crate::ReadView::default().freeze(),
        scope: &scope,
        options: &opts,
    };

    // Populate 200 ineligible rows ahead of exact 100,000 active eligible rows (lc=0):
    // - 100 rows pointing at slot 1 (active_mask=1, lc=2 superseded)
    // - 100 rows pointing at slot 2 (active_mask=0 dead, lc=0)
    // All 200 are yielded by `build_vector_preselection_sql` and must be skipped by `grouped.rs`
    // WITHOUT consuming `observed` budget.
    let tx = conn.unchecked_transaction().unwrap();
    tx.execute("DELETE FROM _fathomdb_vector_row_loc", []).unwrap();
    tx.execute("DELETE FROM _fathomdb_vector_rows", []).unwrap();
    tx.execute("DELETE FROM canonical_attributes", []).unwrap();
    tx.execute("DELETE FROM canonical_nodes WHERE write_cursor != ?1", [active_c]).unwrap();
    tx.execute("DELETE FROM _fathomdb_vector_chunks", []).unwrap();
    let three_rowids: Vec<u8> =
        [active_c, sup_c, 9_999_999_i64].into_iter().flat_map(i64::to_le_bytes).collect();
    let three_ts: Vec<u8> = [0_i64, 0_i64, 0_i64].into_iter().flat_map(i64::to_le_bytes).collect();
    tx.execute(
        "INSERT INTO _fathomdb_vector_chunks(\
         chunk_id,scope,kind,source_type,row_count,live_count,active_head_count,\
         min_valid_from,max_valid_until,min_created_at,max_created_at,\
         rowids_blob,bin_blob,active_mask,lifecycle_blob,\
         valid_from_blob,valid_until_blob,created_at_blob,statuses_blob)\
         VALUES(?1,'','chunk','doc',3,2,1,0,?2,0,?2,?3,X'000000',X'03',X'000200',?4,?4,?4,X'000000000000')",
        rusqlite::params![chunk_id, i64::MAX, three_rowids, three_ts],
    )
    .unwrap();
    {
        let mut ins_cn = tx
            .prepare(
                "INSERT OR REPLACE INTO canonical_nodes(\
                 write_cursor,kind,body,source_id,logical_id,superseded_at,row_kind,state,scope)\
                 VALUES(?1,'chunk','b','test:preselect',NULL,NULL,'leaf','active','')",
            )
            .unwrap();
        let mut ins_vr = tx
            .prepare(
                "INSERT INTO _fathomdb_vector_rows(rowid,kind,write_cursor) VALUES(?1,'chunk',?1)",
            )
            .unwrap();
        let mut ins_ca = tx
            .prepare(
                "INSERT INTO canonical_attributes(write_cursor,attr_name,attr_value) VALUES(?1,?2,?3)",
            )
            .unwrap();
        let mut ins_loc = tx
            .prepare(
                "INSERT INTO _fathomdb_vector_row_loc(rowid,chunk_id,slot,created_at,status) \
                 VALUES(?1,?2,?3,0,'')",
            )
            .unwrap();
        for c in 10..210_i64 {
            ins_cn.execute(rusqlite::params![c]).unwrap();
            ins_vr.execute(rusqlite::params![c]).unwrap();
            ins_ca.execute(rusqlite::params![c, "flag", "true"]).unwrap();
            let slot = if c < 110 { 1_i64 } else { 2_i64 };
            ins_loc.execute(rusqlite::params![c, chunk_id, slot]).unwrap();
        }
        for c in 1_000..101_000_i64 {
            ins_cn.execute(rusqlite::params![c]).unwrap();
            ins_vr.execute(rusqlite::params![c]).unwrap();
            ins_ca.execute(rusqlite::params![c, "flag", "true"]).unwrap();
            ins_ca.execute(rusqlite::params![c, "parent", "p1"]).unwrap();
            ins_loc.execute(rusqlite::params![c, chunk_id, 0_i64]).unwrap();
        }
    }
    let sample_f32: Vec<u8> = tx
        .query_row("SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1", [active_c], |r| {
            r.get(0)
        })
        .unwrap();
    let sample_sq8: Option<Vec<u8>> = tx
        .query_row(
            "SELECT sq8_blob FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id = ?1",
            [chunk_id],
            |r| r.get(0),
        )
        .ok();
    tx.execute("DELETE FROM _fathomdb_vector_f32", []).unwrap();
    {
        let mut ins_f32 = tx
            .prepare("INSERT INTO _fathomdb_vector_f32(rowid, embedding) VALUES(?1, ?2)")
            .unwrap();
        for c in 1_000..1_260_i64 {
            ins_f32.execute(rusqlite::params![c, &sample_f32]).unwrap();
        }
    }
    if let Some(sq8) = sample_sq8 {
        let stride = 8 + 8;
        let mut three_sq8 = Vec::with_capacity(3 * stride);
        for _ in 0..3 {
            three_sq8.extend_from_slice(&sq8[..stride]);
        }
        tx.execute(
            "INSERT OR REPLACE INTO _fathomdb_vector_chunk_sq8(chunk_id, sq8_blob, quant_factors_blob) VALUES(?1, ?2, NULL)",
            rusqlite::params![chunk_id, three_sq8],
        )
        .unwrap();
    }
    tx.commit().unwrap();

    // Exact 100,000 active eligible preselected rows (behind 200 ineligible rows) => domain_end!
    let mut arena_exact = Arena::new(1).unwrap();
    let mut src_exact = Vec::new();
    let mut stg_exact = Vec::new();
    crate::packed_vector::grouped::collect(
        &conn,
        &input,
        &decls,
        &mut arena_exact,
        &query_vec,
        &mut src_exact,
        &mut stg_exact,
        false,
    )
    .unwrap();
    assert_eq!(src_exact[0].source, "vector");
    assert!(
        src_exact[0].domain_complete,
        "preselection exact 100,000 active (behind 200 ineligible) must complete with domain_end"
    );
    assert_eq!(src_exact[0].stop_reason, "domain_end");

    // Add the 100,001st active eligible row => observation_budget!
    conn.execute(
        "INSERT INTO canonical_nodes(write_cursor,kind,body,source_id,logical_id,superseded_at,row_kind,state,scope) \
         VALUES(101000,'chunk','b','test:preselect',NULL,NULL,'leaf','active','')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_vector_rows(rowid,kind,write_cursor) VALUES(101000,'chunk',101000)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO canonical_attributes(write_cursor,attr_name,attr_value) VALUES(101000,'flag','true')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO canonical_attributes(write_cursor,attr_name,attr_value) VALUES(101000,'parent','p1')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_vector_row_loc(rowid,chunk_id,slot,created_at,status) \
         VALUES(101000,?1,0,0,'')",
        [chunk_id],
    )
    .unwrap();
    let mut arena_over = Arena::new(1).unwrap();
    let mut src_over = Vec::new();
    let mut stg_over = Vec::new();
    crate::packed_vector::grouped::collect(
        &conn,
        &input,
        &decls,
        &mut arena_over,
        &query_vec,
        &mut src_over,
        &mut stg_over,
        false,
    )
    .unwrap();
    assert!(
        !src_over[0].domain_complete,
        "preselection 100,001 active eligible rows must hit observation_budget"
    );
    assert_eq!(src_over[0].stop_reason, "observation_budget");
}

#[test]
fn grouped_no_default_cpv_lookup_and_envelope_overflow_and_cancellation() {
    use crate::collapse::hydrate::TextLedger;
    use crate::{
        CollapseOptions, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec,
        PropertyEntityClass, SourceId,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let (_dir, engine, mut connection) = lexical_contract_store("cpv-overflow-cancel");
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "searchable_only".into(),
                roles: BTreeSet::from([ProjectionRole::Searchable]),
                source: None,
                fts: Some(crate::ProjectionFts { tokenizer: None }),
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();

    // Write two nodes with inline properties AND JSON body carrying `"parent":"same"`.
    let mk = |id: &str| PreparedWrite::Node {
        kind: "chunk".into(),
        body: r#"{"parent":"same","text":"nodefaultcpvneedle"}"#.into(),
        source_id: SourceId::new("cpv-only").unwrap(),
        logical_id: Some(id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(BTreeMap::from([("parent".into(), PropertyValue::String("same".into()))])),
    };
    engine.write(&[mk("n1"), mk("n2")]).unwrap();
    engine.drain(30_000).unwrap();

    // Delete CPV rows: grouping MUST treat both as distinct missing singletons (never fall back
    // to canonical_nodes.properties JSON, body JSON, or any default value).
    connection
        .execute("DELETE FROM canonical_property_values WHERE attr_name='parent'", [])
        .unwrap();
    let res = grouped_lexical(&engine, "nodefaultcpvneedle").unwrap();
    assert_eq!(res.results.len(), 2);
    assert_eq!(res.grouping.as_ref().unwrap().returned_groups, 2);

    // Non-filterable Searchable-only declaration refuses with InvalidFilter.
    let err = engine
        .search_text_only_filtered_with_snippets(
            "nodefaultcpvneedle",
            None,
            &crate::ReadView::default(),
            10,
            None,
            Some(&CollapseOptions::new("searchable_only").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(err, crate::EngineError::InvalidFilter { .. }));

    // Quota, name, TextLedger overflow, and 1 MiB Arena key-bytes overflow refusals.
    assert!(CollapseOptions::new("").is_err());
    assert!(CollapseOptions::new("bad\0name").is_err());
    assert!(CollapseOptions::new("bad\x1ename").is_err());
    assert!(CollapseOptions::new("a".repeat(4097)).is_err());
    assert!(CollapseOptions::new("parent").unwrap().with_max_per_group(0).is_err());
    assert!(CollapseOptions::new("parent").unwrap().with_max_per_group(101).is_err());
    let mut ledger = TextLedger::new();
    assert!(matches!(ledger.reserve(usize::MAX), Err(crate::EngineError::InvalidArgument { .. })));
    let mut arena = Arena::new(1).unwrap();
    let mut overflowed = false;
    for source in 0..4 {
        for slot in 0..256_i64 {
            let key = format!("{source:02}-{slot:03}-{}", "k".repeat(3900));
            match arena.offer(
                source,
                256,
                identity(source as i64 * 1000 + slot + 1),
                "scope",
                Some(&PropertyValue::String(key)),
                slot as f64,
            ) {
                Ok(_) => {}
                Err(crate::EngineError::InvalidArgument { .. }) => {
                    overflowed = true;
                    break;
                }
                Err(other) => panic!("unexpected error on 1 MiB key-byte overflow: {other:?}"),
            }
        }
        if overflowed {
            break;
        }
    }
    assert!(overflowed, "300+ distinct 3900B keys must hit the 1 MiB owned key-bytes ceiling");
    assert!(arena.owned_key_capacity() <= 1_048_576);

    // Cancellation witness: SQLite progress-handler interrupt cancels grouped query cleanly without panic.
    let options = CollapseOptions::new("parent").unwrap();
    let declarations =
        crate::collapse::keys::Declarations::load(&connection, &options, true, true).unwrap();
    let scope = crate::scope::ScopePredicate::unscoped();
    let input = crate::collapse::sources::LexicalInput {
        expression: "nodefaultcpvneedle",
        filter: None,
        view: crate::ReadView::default().freeze(),
        scope: &scope,
        options: &options,
    };
    let _ = connection.progress_handler(1, Some(|| true));
    let cancelled = crate::collapse::query::run(
        &connection,
        &input,
        &declarations,
        "nodefaultcpvneedle",
        None,
        10,
        0,
        0,
        0.3,
        None,
        false,
        false,
        false,
        false,
    );
    let _ = connection.progress_handler(0, None::<fn() -> bool>);
    assert!(
        matches!(
            cancelled,
            Err(crate::search::SearchReaderError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error { code: rusqlite::ErrorCode::OperationInterrupted, .. },
                _
            )))
        ),
        "interrupted SQLite connection must fail closed with OperationInterrupted"
    );
    engine.close().unwrap();
}

#[test]
fn f02_reachable_class_declaration_and_pre_embed_filter_validation() {
    use crate::{
        CollapseOptions, Engine, EngineError, InitialState, PreparedWrite, ProjectionFts,
        ProjectionRole, ProjectionSpec, PropertyEntityClass, ReadView, SearchFilter, SourceId,
        TestEmbedderChoice,
    };
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct CountingEmbedder(Arc<AtomicUsize>);
    impl Embedder for CountingEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("counting-f02", "1", 8)
        }
        fn embed(&self, _input: &str) -> Result<Vector, EmbedderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        }
    }

    let embed_calls = Arc::new(AtomicUsize::new(0));
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("f02-reachable-class.sqlite"),
        TestEmbedderChoice::Caller(Arc::new(CountingEmbedder(Arc::clone(&embed_calls)))),
    )
    .unwrap()
    .engine;

    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "edge_only_key".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Edge,
                },
                ProjectionSpec {
                    name: "node_only_key".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "title".into(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    source: None,
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .unwrap();

    engine
        .write(&[PreparedWrite::Node {
            kind: "note".into(),
            body: "needle alpha body".into(),
            source_id: SourceId::new("src-f02").unwrap(),
            logical_id: Some("n1".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("node_only_key".into(), PropertyValue::String("g1".into())),
                ("title".into(), PropertyValue::String("needle title".into())),
            ])),
        }])
        .unwrap();
    engine.drain(30_000).unwrap();
    embed_calls.store(0, Ordering::SeqCst);

    // (a) Edge-only Filterable key + source_type="note" (only nodes reachable) -> InvalidFilter, 0 embeds.
    let err_a = engine
        .search_reranked_view_with_ce_options(
            "needle",
            Some(SearchFilter { source_type: Some("note".into()), ..SearchFilter::default() }),
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&CollapseOptions::new("edge_only_key").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(err_a, EngineError::InvalidFilter { .. }), "got {err_a:?}");
    assert_eq!(embed_calls.load(Ordering::SeqCst), 0);

    // (b1) Node-only Filterable key + source_type="edge_fact" on hybrid -> InvalidFilter, 0 embeds.
    let err_b1 = engine
        .search_reranked_view_with_ce_options(
            "needle",
            Some(SearchFilter { source_type: Some("edge_fact".into()), ..SearchFilter::default() }),
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&CollapseOptions::new("node_only_key").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(err_b1, EngineError::InvalidFilter { .. }), "got {err_b1:?}");
    assert_eq!(embed_calls.load(Ordering::SeqCst), 0);

    // (b2) Node-only Filterable key + source_type="edge_fact" on text-only -> InvalidFilter.
    let err_b2 = engine
        .search_text_only_filtered_with_snippets(
            "needle",
            Some(SearchFilter { source_type: Some("edge_fact".into()), ..SearchFilter::default() }),
            &ReadView::default(),
            10,
            None,
            Some(&CollapseOptions::new("node_only_key").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(err_b2, EngineError::InvalidFilter { .. }), "got {err_b2:?}");

    // (b3) Node-only Filterable key + source_type="edge_fact" on search_projected_text -> InvalidFilter.
    let err_b3 = engine
        .search_projected_text_with_limit(
            "needle",
            "title",
            Some(SearchFilter { source_type: Some("edge_fact".into()), ..SearchFilter::default() }),
            &ReadView::default(),
            10,
            Some(&CollapseOptions::new("node_only_key").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(err_b3, EngineError::InvalidFilter { .. }), "got {err_b3:?}");

    // (c) Valid collapse + undeclared filter attribute -> InvalidFilter BEFORE embedder inference.
    let err_c = engine
        .search_reranked_view_with_ce_options(
            "needle",
            Some(SearchFilter {
                attributes: vec![("undeclared_attr".into(), "x".into())],
                ..SearchFilter::default()
            }),
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &crate::CeSearchOptions::default(),
            Some(&CollapseOptions::new("node_only_key").unwrap()),
        )
        .unwrap_err();
    assert!(matches!(err_c, EngineError::InvalidFilter { .. }), "got {err_c:?}");
    assert_eq!(embed_calls.load(Ordering::SeqCst), 0);

    engine.close().unwrap();
}

#[test]
fn f03_grouped_ce_windows_fails_closed_when_reranker_offline() {
    use crate::{
        CeSearchOptions, CeWindowOptions, CollapseOptions, Engine, EngineError, InitialState,
        PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass, ReadView, SourceId,
        TestEmbedderChoice,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with_test_choice_for_test(
        dir.path().join("f03-offline-ce-windows.sqlite"),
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

    let writes: Vec<_> = (0..4)
        .map(|i| PreparedWrite::Node {
            kind: "note".into(),
            body: format!("glacier beacon group {i}"),
            source_id: SourceId::new("src-f03").unwrap(),
            logical_id: Some(format!("doc-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([(
                "parent".into(),
                PropertyValue::String(format!("g-{i}")),
            )])),
        })
        .collect();
    engine.write(&writes).unwrap();
    engine.drain(30_000).unwrap();

    // (a) 4 matching groups, pool_n = 4, max_total_pairs = 2 -> InvalidArgument even without reranker.
    let err_a = engine
        .search_reranked_view_with_ce_options(
            "glacier",
            None,
            4,
            false,
            0.3,
            4,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &CeSearchOptions {
                observations: false,
                windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 2 }),
            },
            Some(&CollapseOptions::new("parent").unwrap()),
        )
        .unwrap_err();
    assert!(
        matches!(err_a, EngineError::InvalidArgument { .. }),
        "expected InvalidArgument for pool_n=4 > max_total_pairs=2 offline, got {err_a:?}"
    );

    // (b) 0 hits + 4097-byte query + CeWindowOptions::default() -> InvalidArgument even without reranker.
    let oversized_query = "q".repeat(4097);
    let err_b = engine
        .search_reranked_view_with_ce_options(
            &oversized_query,
            None,
            4,
            false,
            0.3,
            4,
            false,
            &ReadView::default(),
            10,
            None,
            &crate::GraphArmOptions::default(),
            false,
            &CeSearchOptions {
                observations: false,
                windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 160 }),
            },
            Some(&CollapseOptions::new("parent").unwrap()),
        )
        .unwrap_err();
    assert!(
        matches!(err_b, EngineError::InvalidArgument { .. }),
        "expected InvalidArgument for 4097B query on 0-hit grouped ce_windows, got {err_b:?}"
    );

    engine.close().unwrap();
}

#[test]
fn w40_4_reserve_evidence_deduplicates_shared_source_body_and_uses_10x_12x_bounds() {
    use crate::collapse::hydrate::{reserve_evidence, TextLedger};
    use crate::fusion::{FusionHit, FusionOwnership};
    use crate::identity::derive_stable_id;
    use crate::{
        ActuationBatchV1, ActuationOperationV1, ArtifactRevisionId, CanonicalHash, EmbedderChoice,
        Engine, InitialState, PropertyValue, ProvenancedNodeV1, SearchHit, SoftFallbackBranch,
        SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId, SourceVersionId,
        WriteProvenanceV1,
    };
    use sha2::{Digest, Sha256};

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("w40_4_unit.sqlite");
    let engine = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap().engine;
    let parent_body = "S".repeat(100 * 1024);
    let parent_hash: String =
        Sha256::digest(parent_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();

    let mut ops = vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
        kind: "parent_doc".into(),
        body: parent_body.clone(),
        source_id: SourceId::new("src-u").unwrap(),
        logical_id: Some("u-parent".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("u-parent-rev").unwrap(),
            SourceVersionId::new("u-parent-ver").unwrap(),
        ),
    })];
    let pad = "p".repeat(4_000);
    for i in 0..20usize {
        let rev = format!("u-c-rev-{i}");
        let mut props = std::collections::BTreeMap::new();
        props.insert("parent_id".into(), PropertyValue::String(format!("g-{i}")));
        props.insert("meta".into(), PropertyValue::String(pad.clone()));
        ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
            kind: "chunk".into(),
            body: format!("unit chunk {i}"),
            source_id: SourceId::new("src-u").unwrap(),
            logical_id: Some(format!("u-c-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new(&rev).unwrap(),
                SourceVersionId::new("u-parent-ver").unwrap(),
                SourceRevisionId::new("u-parent-rev").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(&parent_hash).unwrap(),
            ),
        }));
        ops.push(ActuationOperationV1::RegisterSourceDependency(
            SourceDependencyRegistrationV1::new(format!("u-dep-{i}"), "u-parent-rev", &rev)
                .unwrap(),
        ));
    }
    engine.actuate(ActuationBatchV1::new("u-seed", ops).unwrap()).unwrap();
    engine.close().unwrap();

    let conn = rusqlite::Connection::open(&db).unwrap();
    let cursors: Vec<u64> = conn
        .prepare(
            "SELECT write_cursor FROM canonical_nodes WHERE kind='chunk' ORDER BY write_cursor",
        )
        .unwrap()
        .query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .map(|r| r.unwrap() as u64)
        .collect();
    assert_eq!(cursors.len(), 20);

    let hits: Vec<FusionHit> = cursors
        .iter()
        .enumerate()
        .map(|(i, &cursor)| FusionHit {
            hit: SearchHit {
                id: derive_stable_id(Some(&format!("u-c-{i}")), &format!("unit chunk {i}")),
                kind: "chunk".into(),
                body: format!("unit chunk {i}"),
                write_cursor: cursor,
                score: 1.0,
                branch: SoftFallbackBranch::Text,
                source_id: Some("src-u".into()),
                ce_score: None,
                properties: None,
            },
            ownership: FusionOwnership::CanonicalNode,
        })
        .collect();

    let mut ledger = TextLedger::new();
    let base = ledger.used();
    reserve_evidence(&conn, &hits, &mut ledger).unwrap();
    let evidence_delta = ledger.used() - base;
    // Shared 100 KiB parent body charged ONCE (200 KiB), NOT 20 * 200 KiB = 4 MiB,
    // and duplicate properties charge is omitted (previously 20 * 4030 * 64 = 5.1 MiB)!
    assert!(
        evidence_delta >= 200 * 1024 && evidence_delta < 1024 * 1024,
        "evidence_delta={evidence_delta} must deduplicate shared 100 KiB parent body (200 KiB once) and omit duplicate properties charge"
    );
}
