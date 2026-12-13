//! ADR107 hand-derived collector and exact borrowed-decoder witnesses.

use crate::collapse::arena::{Arena, PhysicalIdentity};
use crate::collapse::decode::{decode_body_scalar, decode_properties_scalar};
use crate::{EngineError, PropertyValue};
use proptest::prelude::*;

fn int(i: i64) -> Option<PropertyValue> {
    Some(PropertyValue::Int(i))
}

#[test]
fn nested_duplicate_ancestors_replace_the_entire_previous_subtree() {
    assert_eq!(decode_body_scalar(r#"{"a":{"b":1},"a":{"c":2}}"#, &["a", "b"]).unwrap(), None);
    assert_eq!(decode_body_scalar(r#"{"a":1,"a":{"b":2}}"#, &["a", "b"]).unwrap(), int(2));
    assert_eq!(decode_body_scalar(r#"{"a":{"b":2},"a":false}"#, &["a", "b"]).unwrap(), None);
    assert_eq!(decode_body_scalar(r#"{"a.b\"":{"c\\d":3}}"#, &["a.b\"", "c\\d"]).unwrap(), int(3));
}

#[test]
fn decoder_preserves_number_tags_and_rejects_partial_body_results() {
    assert_eq!(
        decode_body_scalar(r#"{"n":9007199254740993}"#, &["n"]).unwrap(),
        int(9_007_199_254_740_993)
    );
    assert!(
        matches!(decode_body_scalar(r#"{"n":1.0}"#, &["n"]).unwrap(), Some(PropertyValue::Float(v)) if v.to_bits() == 1.0f64.to_bits())
    );
    assert!(
        matches!(decode_body_scalar(r#"{"n":-0.0}"#, &["n"]).unwrap(), Some(PropertyValue::Float(v)) if v.to_bits() == 0.0f64.to_bits())
    );
    assert_eq!(decode_body_scalar(r#"{"n":3,"bad":}"#, &["n"]).unwrap(), None);
    assert_eq!(decode_body_scalar("[1,2,3]", &["n"]).unwrap(), None);
}

#[test]
fn stored_properties_validate_the_final_last_wins_map() {
    assert_eq!(decode_properties_scalar(r#"{"n":{},"n":2}"#, "n").unwrap(), int(2));
    assert_eq!(decode_properties_scalar(r#"{"x":{},"n":2,"x":true}"#, "n").unwrap(), int(2));
    assert!(matches!(
        decode_properties_scalar(r#"{"n":2,"x":{}}"#, "n"),
        Err(EngineError::Storage)
    ));
    assert!(matches!(
        decode_properties_scalar(r#"{"n":2,"x":false,"x":[]}"#, "n"),
        Err(EngineError::Storage)
    ));
    assert!(decode_properties_scalar("{", "n").is_err());
}

#[test]
fn decoder_bounds_escape_scratch_before_serde_and_borrows_long_ignored_strings() {
    let escaped = format!("{{\"unused\":\"{}\",\"n\":1}}", "\\u0061".repeat(20_000));
    assert!(matches!(
        decode_body_scalar(&escaped, &["n"]),
        Err(EngineError::InvalidArgument { .. })
    ));
    let borrowed = format!("{{\"unused\":\"{}\",\"n\":1}}", "a".repeat(100_000));
    assert_eq!(decode_body_scalar(&borrowed, &["n"]).unwrap(), int(1));
}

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
fn final_duplicate_can_replace_a_borrowed_oversized_selected_string() {
    let value = "x".repeat(5000);
    let body = format!("{{\"a\":{{\"n\":\"{value}\"}},\"a\":{{\"n\":2}}}}");
    assert_eq!(decode_body_scalar(&body, &["a", "n"]).unwrap(), int(2));
    let props = format!("{{\"n\":\"{value}\",\"n\":2}}");
    assert_eq!(decode_properties_scalar(&props, "n").unwrap(), int(2));
}
