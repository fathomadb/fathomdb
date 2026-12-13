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
