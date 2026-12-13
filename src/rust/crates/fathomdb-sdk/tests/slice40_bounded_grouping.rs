//! ADR107 bounded grouping: human-approved semantic witnesses on real stores.

use std::collections::{BTreeMap, BTreeSet};

use fathomdb_sdk::{
    CollapseOptions, Engine, ErrorKind, FrozenSearchOptions, InitialState, OpenOptions,
    PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass, PropertyValue,
    ReadContextV1, ReadView, SearchFilter, SearchOptions, SourceId, TextSearchOptions,
};
use proptest::prelude::*;
use tempfile::TempDir;

fn projection(entity_class: PropertyEntityClass) -> ProjectionSpec {
    ProjectionSpec {
        name: "parent".into(),
        roles: BTreeSet::from([ProjectionRole::Filterable]),
        source: None,
        fts: None,
        vector: None,
        entity_class,
    }
}

fn node(id: &str, parent: Option<PropertyValue>) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "chunk".into(),
        body: "needle common evidence".into(),
        source_id: SourceId::new("s40-grouping").unwrap(),
        logical_id: Some(id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: parent.map(|value| BTreeMap::from([("parent".into(), value)])),
    }
}

fn store() -> (TempDir, Engine) {
    let dir = TempDir::new().unwrap();
    let engine = Engine::open(dir.path().join("grouping.sqlite"), OpenOptions::default()).unwrap();
    engine
        .configure_projections(
            &[projection(PropertyEntityClass::Node), projection(PropertyEntityClass::Edge)],
            &[],
        )
        .unwrap();
    (dir, engine)
}

fn collapse() -> CollapseOptions {
    CollapseOptions::new("parent").unwrap()
}

#[test]
fn lexical_duplicate_skew_preserves_b_and_c_beyond_the_old_shortlist() {
    let (_dir, engine) = store();
    let mut writes: Vec<_> = (0..300)
        .map(|i| node(&format!("a{i:03}"), Some(PropertyValue::String("a".into()))))
        .collect();
    writes.push(node("b", Some(PropertyValue::String("b".into()))));
    writes.push(node("c", Some(PropertyValue::String("c".into()))));
    engine.write(&writes).unwrap();
    engine.drain(30_000).unwrap();
    let baseline = engine.search_text_only("needle", TextSearchOptions::default()).unwrap();
    assert_eq!(baseline.results.len(), 10);
    assert!(baseline.results.iter().all(|hit| hit.id.to_prefixed().starts_with("l:a")));
    assert!(baseline.grouping.is_none());
    let mut options = TextSearchOptions::default();
    options.collapse = Some(collapse());
    let grouped = engine.search_text_only("needle", options).unwrap();
    let ids: Vec<_> = grouped.results.iter().map(|hit| hit.id.to_prefixed()).collect();
    assert_eq!(ids, ["l:a000", "l:b", "l:c"]);
    let receipt = grouped.grouping.unwrap();
    assert_eq!(receipt.policy_id, "grouped_v1");
    assert_eq!(receipt.returned_rows, 3);
    assert_eq!(receipt.returned_groups, 3);
    assert!(receipt.sources.iter().any(|source| source.source == "node_fts"));
    engine.close().unwrap();
}

#[test]
fn limit_counts_rows_and_missing_records_are_distinct_singletons() {
    let (_dir, engine) = store();
    engine
        .write(&[
            node("a1", Some(PropertyValue::String("a".into()))),
            node("a2", Some(PropertyValue::String("a".into()))),
            node("a3", Some(PropertyValue::String("a".into()))),
            node("missing1", None),
            node("missing2", None),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let mut options = TextSearchOptions::default();
    options.limit = 4;
    options.collapse = Some(collapse().with_max_per_group(2).unwrap());
    let result = engine.search_text_only("needle", options).unwrap();
    let ids: Vec<_> = result.results.iter().map(|hit| hit.id.to_prefixed()).collect();
    assert_eq!(ids, ["l:a1", "l:a2", "l:missing1", "l:missing2"]);
    assert_eq!(result.grouping.unwrap().returned_groups, 3);
    engine.close().unwrap();
}

#[test]
fn numeric_tags_boolean_and_signed_zero_have_the_locked_identity() {
    let (_dir, engine) = store();
    engine
        .write(&[
            node("int-one", Some(PropertyValue::Int(1))),
            node("float-one", Some(PropertyValue::Float(1.0))),
            node("false", Some(PropertyValue::Bool(false))),
            node("int-zero", Some(PropertyValue::Int(0))),
            node("float-negative-zero", Some(PropertyValue::Float(-0.0))),
            node("float-positive-zero", Some(PropertyValue::Float(0.0))),
            node("large-a", Some(PropertyValue::Int(9_007_199_254_740_992))),
            node("large-b", Some(PropertyValue::Int(9_007_199_254_740_993))),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let mut options = TextSearchOptions::default();
    options.collapse = Some(collapse());
    let result = engine.search_text_only("needle", options).unwrap();
    assert_eq!(result.results.len(), 7);
    assert!(!result.results.iter().any(|hit| hit.id.to_prefixed() == "l:float-positive-zero"));
    engine.close().unwrap();
}

#[test]
fn reusable_frozen_eligibility_can_change_collapse_and_zero_ce_ignores_large_pool() {
    let (_dir, engine) = store();
    engine
        .write(&[
            node("a1", Some(PropertyValue::String("a".into()))),
            node("a2", Some(PropertyValue::String("a".into()))),
            node("b", Some(PropertyValue::String("b".into()))),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap(),
        )
        .unwrap();
    let mut options = FrozenSearchOptions::default();
    options.collapse = Some(collapse());
    options.pool_n = Some(10_000);
    let grouped = engine.search_frozen("needle", &frozen, options).unwrap();
    assert_eq!(grouped.results.len(), 2);
    let ungrouped =
        engine.search_frozen("needle", &frozen, FrozenSearchOptions::default()).unwrap();
    assert_eq!(ungrouped.results.len(), 3);
    assert!(ungrouped.grouping.is_none());
    engine.close().unwrap();
}

#[test]
fn undeclared_key_and_grouped_graph_refuse_instead_of_ignoring_the_option() {
    let (_dir, engine) = store();
    let mut options = SearchOptions::default();
    options.collapse = Some(CollapseOptions::new("not_declared").unwrap());
    assert_eq!(engine.search("needle", options).unwrap_err().kind(), ErrorKind::InvalidFilter);
    let mut options = SearchOptions::default();
    options.collapse = Some(collapse());
    options.use_graph_arm = true;
    assert_eq!(engine.search("needle", options).unwrap_err().kind(), ErrorKind::InvalidArgument);
    engine.close().unwrap();
}

proptest! {
    #[test]
    fn collapse_codec_is_closed_and_preserves_valid_quotas(quota in 1u32..=100) {
        let options = collapse().with_max_per_group(quota).unwrap();
        let encoded = serde_json::to_string(&options).unwrap();
        let decoded: CollapseOptions = serde_json::from_str(&encoded).unwrap();
        prop_assert_eq!(options, decoded);
        let unknown = serde_json::from_str::<CollapseOptions>(
            "{\"collapse_by\":\"parent\",\"max_per_group\":1,\"mode\":\"exact\"}"
        );
        prop_assert!(unknown.is_err());
    }
}

#[test]
fn node_only_declaration_suffices_for_a_route_that_can_return_edges() {
    let dir = TempDir::new().unwrap();
    let engine = Engine::open(dir.path().join("node-only.sqlite"), OpenOptions::default()).unwrap();
    engine.configure_projections(&[projection(PropertyEntityClass::Node)], &[]).unwrap();
    engine
        .write(&[
            node("a1", Some(PropertyValue::String("a".into()))),
            node("a2", Some(PropertyValue::String("a".into()))),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let mut options = SearchOptions::default();
    options.collapse = Some(collapse());
    let grouped = engine.search("needle", options).unwrap();
    assert_eq!(grouped.results.len(), 1);
    engine.close().unwrap();
}

#[test]
fn grouped_lifecycle_relaxations_refuse_but_ungrouped_history_remains_supported() {
    let (_dir, engine) = store();
    engine.write(&[node("revision", Some(PropertyValue::String("a".into())))]).unwrap();
    engine.write(&[node("revision", Some(PropertyValue::String("b".into())))]).unwrap();
    engine.drain(30_000).unwrap();
    for view in [
        ReadView { include_superseded: true, ..ReadView::default() },
        ReadView { include_inactive: true, ..ReadView::default() },
    ] {
        let mut options = TextSearchOptions::default();
        options.view = view;
        options.collapse = Some(collapse());
        assert_eq!(
            engine.search_text_only("needle", options).unwrap_err().kind(),
            ErrorKind::InvalidArgument
        );
    }
    let mut historical = TextSearchOptions::default();
    historical.view.include_superseded = true;
    let ungrouped = engine.search_text_only("needle", historical).unwrap();
    assert_eq!(ungrouped.results.len(), 2);
    assert!(ungrouped.grouping.is_none());
    engine.close().unwrap();
}

#[test]
fn active_world_time_and_frozen_context_are_not_rejected_as_history() {
    let (_dir, engine) = store();
    engine
        .write(&[
            node("a1", Some(PropertyValue::String("a".into()))),
            node("a2", Some(PropertyValue::String("a".into()))),
            node("b", Some(PropertyValue::String("b".into()))),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let frozen = engine
        .freeze_read_context(&ReadContextV1::new(view, SearchFilter::default()).unwrap())
        .unwrap();
    let mut options = FrozenSearchOptions::default();
    options.collapse = Some(collapse());
    let grouped = engine.search_frozen("needle", &frozen, options).unwrap();
    assert_eq!(grouped.results.len(), 2);
    engine.close().unwrap();
}

#[test]
fn active_projected_property_search_groups_before_its_rank_limit() {
    let (_dir, engine) = store();
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "title".into(),
                roles: BTreeSet::from([ProjectionRole::Searchable]),
                source: None,
                fts: Some(fathomdb_sdk::ProjectionFts { tokenizer: None }),
                vector: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let document = |id: &str, parent: &str| {
        let mut item = node(id, Some(PropertyValue::String(parent.into())));
        if let PreparedWrite::Node { body, .. } = &mut item {
            *body = r#"{"title":"needle common evidence"}"#.into();
        }
        item
    };
    let mut writes: Vec<_> = (0..300).map(|i| document(&format!("a{i:03}"), "a")).collect();
    writes.extend([document("b", "b"), document("c", "c")]);
    engine.write(&writes).unwrap();
    engine.drain(30_000).unwrap();
    let mut options = fathomdb_sdk::ProjectedTextSearchOptions::default();
    options.collapse = Some(collapse());
    let result = engine.search_projected_text("needle", "title", options.clone()).unwrap();
    assert_eq!(
        result.results.iter().map(|hit| hit.id.to_prefixed()).collect::<Vec<_>>(),
        ["l:a000", "l:b", "l:c"]
    );
    let receipt = result.grouping.unwrap();
    assert_eq!(receipt.sources.len(), 1);
    assert_eq!(receipt.sources[0].source, "property_fts");
    assert!(receipt.source_domains_complete);
    options.view.include_inactive = true;
    assert_eq!(
        engine.search_projected_text("needle", "title", options).unwrap_err().kind(),
        ErrorKind::InvalidArgument
    );
    engine.close().unwrap();
}

#[test]
fn zero_depth_grouped_observations_keep_physical_positions_without_admitting_ce() {
    let (_dir, engine) = store();
    engine
        .write(&[
            node("a1", Some(PropertyValue::String("a".into()))),
            node("a2", Some(PropertyValue::String("a".into()))),
            node("b", Some(PropertyValue::String("b".into()))),
        ])
        .unwrap();
    engine.drain(30_000).unwrap();
    let mut options = SearchOptions::default();
    options.collapse = Some(collapse());
    options.ce_observations = true;
    options.pool_n = Some(10_000);
    let result = engine.search("needle", options).unwrap();
    let receipt = result.ce_observations.unwrap();
    assert_eq!(receipt.unique_pairs_attempted, 0);
    assert_eq!(receipt.reserved_pairs, 0);
    assert!(receipt.pools.is_empty());
    assert_eq!(receipt.per_hit.len(), result.results.len());
    for (position, (observation, hit)) in receipt.per_hit.iter().zip(&result.results).enumerate() {
        assert_eq!(observation.result_index, position as u32);
        assert_eq!(observation.record_id, hit.id.to_prefixed());
        assert_eq!(observation.status, fathomdb_sdk::CeScoreStatus::Disabled);
        assert!(observation.record_version.starts_with("node:"));
    }
    assert!(result.grouping.unwrap().stages.iter().all(|stage| stage.stage != "ce_admission"));
    engine.close().unwrap();
}
