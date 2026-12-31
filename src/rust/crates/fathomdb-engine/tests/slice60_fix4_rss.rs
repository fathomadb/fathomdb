//! Slice 60 FIX-4 RED: graph expansion reports isolated current-RSS samples.

#![cfg(feature = "test-hooks")]

use fathomdb_engine::{
    Engine, GraphExpandRequestV1, GraphReadContextV1, GraphSeedV1, IdSpace, ReadContextV1,
    ReadView, SearchFilter, TraversalDirection,
};

fn request() -> GraphExpandRequestV1 {
    // Filter out all `"fact"` target nodes via `target_kinds` so depth-1 streaming genuinely
    // scans all `10,000` incident edges while retaining strictly O(1) state in RAM.
    let mut req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("root")] },
        TraversalDirection::Both,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(
                ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                SearchFilter::default(),
            )
            .unwrap(),
        },
        1,
        1,
        10_000,
    );
    req.target_kinds = vec!["nonexistent".into()];
    req
}

#[test]
fn isolated_current_rss_compares_small_exact_work_and_unrelated_database_size() {
    let samples = Engine::graph_expand_current_rss_samples_for_test(
        &request(),
        &[1, 10_000, 10_000],
        &[0, 0, 100_000],
    )
    .unwrap();
    assert_eq!(samples.len(), 3);
    assert!(
        samples[1].current_rss_delta_bytes <= samples[0].current_rss_delta_bytes + 4 * 1024 * 1024
    );
    assert!(
        samples[2].current_rss_delta_bytes <= samples[1].current_rss_delta_bytes + 4 * 1024 * 1024
    );
    assert_eq!(samples[1].work_units, 10_000);
}
