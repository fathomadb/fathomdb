//! 0.8.28 Slice 30 (R30-04a, F-1, F-2) — the cross-encoder's scoring and
//! singleton seams.

use std::sync::Mutex;

use fathomdb_embedder::{RerankerDeviceResolutionError, RerankerDeviceResolutionReason};

use super::*;

fn exhausted() -> RerankerDevicePolicyError {
    RerankerDevicePolicyError::CudaPoolExhausted {
        ordinal: 0,
        max_size_bytes: 3 << 30,
        message: "rerank forward: CUDA_ERROR_OUT_OF_MEMORY".to_owned(),
    }
}

fn context_lost() -> RerankerDevicePolicyError {
    RerankerDevicePolicyError::CudaContextLost {
        recorded_context_id: 1,
        current_context_id: None,
        driver_error: "CUDA_ERROR_CONTEXT_IS_DESTROYED".to_owned(),
        operation: "rerank forward".to_owned(),
    }
}

fn forced() -> RerankerDevicePolicyError {
    RerankerDevicePolicyError::Resolution(RerankerDeviceResolutionError::ForcedCudaUnavailable {
        ordinal: 0,
        reason: RerankerDeviceResolutionReason::CudaProbeFailed,
    })
}

type Outcome<T> = Result<T, Option<RerankerDevicePolicyError>>;

struct FakeScorer {
    batch: Outcome<Vec<f32>>,
    pairs: Mutex<Vec<Outcome<f32>>>,
    forced: Option<RerankerDevicePolicyError>,
}

impl FakeScorer {
    fn auto(batch: Outcome<Vec<f32>>, pairs: Vec<Outcome<f32>>) -> Self {
        Self { batch, pairs: Mutex::new(pairs), forced: None }
    }
}

impl CeScorer for FakeScorer {
    fn score_pair(&self, _query: &str, _passage: &str) -> Outcome<f32> {
        self.pairs.lock().unwrap().remove(0)
    }

    fn score_pairs(&self, _query: &str, _passages: &[&str]) -> Outcome<Vec<f32>> {
        self.batch.clone()
    }

    fn forced_cuda_runtime_error(&self) -> Option<RerankerDevicePolicyError> {
        self.forced.clone()
    }
}

#[test]
fn a_successful_batch_returns_its_logits() {
    let scorer = FakeScorer::auto(Ok(vec![1.0, -1.0]), vec![]);
    assert_eq!(score_pool(&scorer, "q", &["a", "b"]), Ok(vec![1.0, -1.0]));
}

#[test]
fn pool_exhaustion_of_the_batch_propagates_under_auto() {
    let scorer = FakeScorer::auto(Err(Some(exhausted())), vec![Ok(1.0), Ok(2.0)]);
    assert_eq!(score_pool(&scorer, "q", &["a", "b"]), Err(exhausted()));
}

#[test]
fn context_loss_of_the_batch_propagates_under_auto() {
    let scorer = FakeScorer::auto(Err(Some(context_lost())), vec![Ok(1.0)]);
    assert_eq!(score_pool(&scorer, "q", &["a"]), Err(context_lost()));
}

#[test]
fn an_ordinary_batch_failure_keeps_the_per_pair_neutral_fallback() {
    let scorer = FakeScorer::auto(Err(None), vec![Ok(2.0), Err(None)]);
    assert_eq!(score_pool(&scorer, "q", &["a", "b"]), Ok(vec![2.0, 0.0]));
}

#[test]
fn pool_exhaustion_of_one_pair_propagates_instead_of_a_neutral_score() {
    let scorer = FakeScorer::auto(Err(None), vec![Ok(2.0), Err(Some(exhausted()))]);
    assert_eq!(score_pool(&scorer, "q", &["a", "b"]), Err(exhausted()));
}

#[test]
fn a_forced_policy_turns_an_ordinary_batch_failure_into_its_refusal() {
    let scorer =
        FakeScorer { batch: Err(None), pairs: Mutex::new(vec![Ok(1.0)]), forced: Some(forced()) };
    assert_eq!(score_pool(&scorer, "q", &["a"]), Err(forced()));
}

#[test]
fn a_forced_policy_still_reports_pool_exhaustion_as_itself() {
    let scorer = FakeScorer {
        batch: Err(Some(exhausted())),
        pairs: Mutex::new(vec![]),
        forced: Some(forced()),
    };
    assert_eq!(score_pool(&scorer, "q", &["a"]), Err(exhausted()));
}

#[test]
fn ce_blend_retains_exact_key_and_representative_through_reordering() {
    use crate::fusion::{FusionHit, FusionOwnership};
    let make = |ownership, source: &str, score| FusionHit {
        ownership,
        hit: SearchHit {
            id: IdSpace::content("shared"),
            write_cursor: 7,
            kind: "doc".into(),
            body: "same".into(),
            score,
            branch: SoftFallbackBranch::Text,
            source_id: Some(source.into()),
            ce_score: None,
            properties: None,
        },
    };
    let hits = vec![
        make(FusionOwnership::CanonicalNode, "node", 2.0),
        make(FusionOwnership::CanonicalEdge, "edge", 1.0),
        make(FusionOwnership::OwnerlessNodeFts { rowid: 999 }, "ownerless", 0.01),
    ];
    let ranked = blend_ce_ranked(&hits, vec![0.0, 1.0], 1.0, 2);
    assert_eq!(ranked.len(), 3);
    assert_eq!(
        ranked.iter().map(|hit| hit.key()).collect::<Vec<_>>(),
        [hits[1].key(), hits[0].key(), hits[2].key()]
    );
    for (output, input) in [(0, 1), (1, 0), (2, 2)] {
        assert_eq!(ranked[output].id, hits[input].id);
        assert_eq!(ranked[output].write_cursor, hits[input].write_cursor);
        assert_eq!(ranked[output].kind, hits[input].kind);
        assert_eq!(ranked[output].body, hits[input].body);
        assert_eq!(ranked[output].source_id, hits[input].source_id);
        assert_eq!(ranked[output].ownership, hits[input].ownership);
    }
    assert_eq!(ranked[0].score, 1.0 / (1.0 + (-1.0_f64).exp()));
    assert_eq!(ranked[0].ce_score, Some(ranked[0].score));
    assert_eq!(ranked[1].score, 0.5);
    assert_eq!(ranked[1].ce_score, Some(0.5));
    assert_eq!(ranked[2].score, 0.01);
    assert_eq!(ranked[2].ce_score, None);
}

#[test]
fn cached_ce_rerank_scores_two_arm_hits_once_and_only_scores_new_graph_hits_in_pass_two() {
    use crate::fusion::{FusionHit, FusionOwnership};

    struct CountingScorer {
        seen: Mutex<Vec<String>>,
    }

    impl CeScorer for CountingScorer {
        fn score_pair(&self, _query: &str, passage: &str) -> Outcome<f32> {
            self.seen.lock().unwrap().push(passage.to_string());
            Ok(0.5)
        }

        fn score_pairs(&self, _query: &str, passages: &[&str]) -> Outcome<Vec<f32>> {
            let mut seen = self.seen.lock().unwrap();
            Ok(passages
                .iter()
                .map(|p| {
                    seen.push((*p).to_string());
                    match *p {
                        "body-a" => -2.0,
                        "body-b" => 2.0,
                        "body-g" => 4.0,
                        _ => 0.0,
                    }
                })
                .collect())
        }

        fn forced_cuda_runtime_error(&self) -> Option<RerankerDevicePolicyError> {
            None
        }
    }

    let make = |cursor: u64, body: &str, branch: SoftFallbackBranch, score: f64| FusionHit {
        ownership: FusionOwnership::CanonicalNode,
        hit: SearchHit {
            id: IdSpace::logical(format!("n-{cursor}")),
            write_cursor: cursor,
            kind: "note".into(),
            body: body.into(),
            score,
            branch,
            source_id: None,
            ce_score: None,
            properties: None,
        },
    };

    let scorer = CountingScorer { seen: Mutex::new(Vec::new()) };
    let mut cache = CeScoreCache::default();

    let pass1_hits = vec![
        make(1, "body-a", SoftFallbackBranch::Vector, 0.9),
        make(2, "body-b", SoftFallbackBranch::Text, 0.8),
    ];
    let seed_ranked =
        ce_rerank_with_scorer_and_cache(&scorer, "q", &pass1_hits, 0.9, 10, &mut cache).unwrap();
    assert_eq!(seed_ranked[0].write_cursor, 2, "CE promotes body-b ahead of body-a");
    assert_eq!(scorer.seen.lock().unwrap().as_slice(), ["body-a", "body-b"]);

    // Pass 2 adds a new GraphArm hit (cursor 3). Only cursor 3 should invoke the scorer.
    let pass2_hits = vec![
        make(1, "body-a", SoftFallbackBranch::Vector, 0.9),
        make(2, "body-b", SoftFallbackBranch::Text, 0.8),
        make(3, "body-g", SoftFallbackBranch::GraphArm, 0.7),
    ];
    let final_ranked =
        ce_rerank_with_scorer_and_cache(&scorer, "q", &pass2_hits, 0.9, 10, &mut cache).unwrap();
    assert_eq!(final_ranked[0].write_cursor, 3, "body-g scores highest in pass 2");
    assert_eq!(final_ranked[1].write_cursor, 2);
    assert_eq!(final_ranked[2].write_cursor, 1);
    assert_eq!(
        scorer.seen.lock().unwrap().as_slice(),
        ["body-a", "body-b", "body-g"],
        "two-arm hits must never be scored a second time"
    );

    // If pass 2 had NO uncached hits, zero additional scorer calls occur.
    let _again =
        ce_rerank_with_scorer_and_cache(&scorer, "q", &pass2_hits, 0.9, 10, &mut cache).unwrap();
    assert_eq!(scorer.seen.lock().unwrap().as_slice(), ["body-a", "body-b", "body-g"]);
}

#[test]
fn ce_observations_distinguish_measured_zero_from_neutral_failure() {
    let scorer = FakeScorer::auto(Err(None), vec![Ok(0.0), Err(None)]);
    let scores = score_pool_observed(&scorer, "q", &["measured", "failed"]).unwrap();
    assert_eq!(scores[0].raw_logit, Some(0.0));
    assert_eq!(scores[0].ce_score, 0.5);
    assert_eq!(scores[0].status, CeScoreStatus::Measured);
    assert_eq!(scores[1].raw_logit, None);
    assert_eq!(scores[1].ce_score, 0.5);
    assert_eq!(scores[1].status, CeScoreStatus::FailedFallback);
}

#[test]
fn ce_observations_summarize_measured_full_pool_including_losing_candidates() {
    let scores = vec![
        CePairScore::measured(-4.0),
        CePairScore::measured(0.0),
        CePairScore::measured(8.0),
        CePairScore::failed(),
    ];
    let summary = summarize_pool(CePhase::Final, &scores, 4, 0);
    assert_eq!(summary.population, 4);
    assert_eq!(summary.measured, 3);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.raw_min, Some(-4.0));
    assert_eq!(summary.raw_max, Some(8.0));
    assert_eq!(summary.raw_mean, Some(4.0 / 3.0));
    assert!(!summary.complete);
}

#[test]
fn ce_observations_reject_nonfinite_and_wrong_length_model_output() {
    let nonfinite = FakeScorer::auto(Ok(vec![f32::NAN]), vec![]);
    assert!(score_pool_observed(&nonfinite, "q", &["a"]).is_err());
    let missing = FakeScorer::auto(Ok(vec![1.0]), vec![]);
    assert!(score_pool_observed(&missing, "q", &["a", "b"]).is_err());
}

#[test]
fn ce_observations_share_query_cache_but_keep_distinct_full_phase_populations() {
    use crate::fusion::{FusionHit, FusionOwnership};
    let make = |cursor: u64, body: &str| FusionHit {
        hit: SearchHit {
            id: IdSpace::logical(format!("record-{cursor}")),
            write_cursor: cursor,
            kind: "doc".into(),
            body: body.into(),
            score: 1.0 / cursor as f64,
            branch: SoftFallbackBranch::Text,
            source_id: None,
            ce_score: None,
            properties: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    let seed = vec![make(1, "a"), make(2, "b")];
    let final_pool = vec![make(2, "b"), make(3, "g")];
    let first = FakeScorer::auto(Ok(vec![0.0, 2.0]), vec![]);
    let second = FakeScorer::auto(Ok(vec![4.0]), vec![]);
    let mut context = CeQueryContext::new(2);
    rerank_observed_with_scorer(&first, "q", &seed, 1.0, 2, CePhase::GraphSeed, &mut context)
        .unwrap();
    let final_hits = rerank_observed_with_scorer(
        &second,
        "q",
        &final_pool,
        1.0,
        2,
        CePhase::Final,
        &mut context,
    )
    .unwrap();
    let observation = context.finish(&final_hits[..1]);
    assert_eq!(observation.per_hit.len(), 1);
    assert_eq!(observation.per_hit[0].raw_logit, Some(4.0));
    assert_eq!(observation.pools.len(), 2);
    let pool = &observation.pools[1];
    assert_eq!((pool.population, pool.measured, pool.cache_hits, pool.attempted), (2, 2, 1, 1));
    assert_eq!((pool.raw_min, pool.raw_max, pool.raw_mean), (Some(2.0), Some(4.0), Some(3.0)));
    assert_eq!(observation.unique_pairs_attempted, 3);
    assert_eq!(observation.scorer_batch_calls, 2);
    assert_eq!(observation.scorer_pair_calls, 0);
    assert!(observation.complete);
}

#[test]
fn ce_observations_unavailable_runtime_never_fabricates_a_neutral_model_score() {
    use crate::fusion::{FusionHit, FusionOwnership};
    let hit = FusionHit {
        hit: SearchHit {
            id: IdSpace::logical("record-a"),
            write_cursor: 1,
            kind: "doc".into(),
            body: "body".into(),
            score: 1.0,
            branch: SoftFallbackBranch::Text,
            source_id: None,
            ce_score: None,
            properties: None,
        },
        ownership: FusionOwnership::CanonicalNode,
    };
    let mut context = CeQueryContext::new(1);
    context.unavailable(CePhase::Final, std::slice::from_ref(&hit));
    let observation = context.finish(std::slice::from_ref(&hit));
    assert_eq!(observation.per_hit[0].status, CeScoreStatus::ModelUnavailable);
    assert_eq!(observation.per_hit[0].raw_logit, None);
    assert_eq!(observation.per_hit[0].ce_score, None);
    assert_eq!(observation.pools[0].unscored, 1);
    assert_eq!(observation.pools[0].raw_mean, None);
    assert_eq!(observation.unique_pairs_attempted, 0);
    assert!(!observation.complete);
}

#[test]
fn ce_observations_are_opt_in_and_capture_full_pool_before_result_limit() {
    let dir = tempfile::tempdir().unwrap();
    let opened = Engine::open(dir.path().join("ce.sqlite")).unwrap();
    let engine = &opened.engine;
    let query = "ceobservedneedle";
    let rows: Vec<PreparedWrite> = ["low", "mid", "high"]
        .into_iter()
        .map(|name| PreparedWrite::Node {
            kind: "doc".into(),
            body: format!("{query} {name}"),
            logical_id: Some(name.into()),
            source_id: SourceId::new(format!("source-{name}")).unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: None,
        })
        .collect();
    engine.write(&rows).unwrap();
    let _guard = install_test_ce_scorer_for_test(
        query,
        std::sync::Arc::new(|_, bodies| {
            bodies
                .iter()
                .map(|body| {
                    if body.ends_with("high") {
                        4.0
                    } else if body.ends_with("mid") {
                        2.0
                    } else {
                        0.0
                    }
                })
                .collect()
        }),
    );
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let plain = engine
        .search_reranked_view_with_limit(query, None, 0, false, 0.3, 0, false, &view, 1)
        .unwrap();
    assert!(plain.ce_observations.is_none());
    let options = CeSearchOptions { observations: true, windows: None };
    let result = engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            3,
            false,
            1.0,
            3,
            false,
            &view,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None,
        )
        .unwrap();
    assert_eq!(result.results.len(), 1);
    assert_eq!(result.results[0].body, "ceobservedneedle high");
    let receipt = result.ce_observations.unwrap();
    assert_eq!(receipt.per_hit[0].raw_logit, Some(4.0));
    assert_eq!(receipt.pools[0].population, 3);
    assert_eq!(receipt.pools[0].raw_min, Some(0.0));
    assert_eq!(receipt.pools[0].raw_mean, Some(2.0));
    assert_eq!(receipt.unique_pairs_attempted, 3);
}

#[test]
fn ce_observations_frozen_route_uses_same_scores_without_weakening_token_binding() {
    let dir = tempfile::tempdir().unwrap();
    let opened = Engine::open(dir.path().join("frozen-ce.sqlite")).unwrap();
    let engine = &opened.engine;
    let query = "frozenceobservedneedle";
    engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: query.into(),
            logical_id: Some("frozen-hit".into()),
            source_id: SourceId::new("frozen-source").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: None,
        }])
        .unwrap();
    let context = ReadContextV1::new(
        ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
        SearchFilter::default(),
    )
    .unwrap();
    let frozen = engine.freeze_read_context(&context).unwrap();
    let _guard = install_test_ce_scorer_for_test(
        query,
        std::sync::Arc::new(|_, bodies| vec![0.0; bodies.len()]),
    );
    let options = CeSearchOptions { observations: true, windows: None };
    let result = engine
        .search_frozen_with_ce_options(
            query,
            &frozen,
            1,
            false,
            1.0,
            1,
            false,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None,
        )
        .unwrap();
    assert_eq!(result.ce_observations.unwrap().per_hit[0].raw_logit, Some(0.0));
    let mut tampered = frozen;
    tampered.token.push('x');
    let invalid = CeSearchOptions {
        observations: true,
        windows: Some(CeWindowOptions { max_windows: 0, max_total_pairs: 0 }),
    };
    assert!(matches!(
        engine.search_frozen_with_ce_options(
            query,
            &tampered,
            1,
            false,
            1.0,
            1,
            false,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &invalid,
            None
        ),
        Err(EngineError::FrozenRead(_))
    ));
}

#[test]
fn ce_observations_preserve_search_observability_on_success_and_failure() {
    #[derive(Default)]
    struct Events(Mutex<Vec<(crate::lifecycle::Phase, crate::lifecycle::EventCategory)>>);
    impl crate::lifecycle::Subscriber for Events {
        fn on_event(&self, event: &crate::lifecycle::Event) {
            self.0.lock().unwrap().push((event.phase, event.category));
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let opened = Engine::open(dir.path().join("observability.sqlite")).unwrap();
    let engine = &opened.engine;
    let events = std::sync::Arc::new(Events::default());
    let _subscription = engine.subscribe(events.clone());
    let options = CeSearchOptions { observations: true, windows: None };
    let before = engine.counters();
    let result = engine
        .search_reranked_view_with_ce_options(
            "observationlifecycle",
            None,
            0,
            false,
            0.3,
            0,
            true,
            &ReadView::default(),
            10,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None,
        )
        .unwrap();
    assert!(!result.explanation.unwrap().correlation_id.is_empty());
    assert_eq!(engine.counters().queries, before.queries + 1);
    use crate::lifecycle::{EventCategory, Phase};
    let observed = events.0.lock().unwrap().clone();
    assert!(observed.contains(&(Phase::Started, EventCategory::Search)));
    assert!(observed.contains(&(Phase::Finished, EventCategory::Search)));
    let failed = engine.search_reranked_view_with_ce_options(
        "",
        None,
        0,
        false,
        0.3,
        0,
        true,
        &ReadView::default(),
        10,
        None,
        &GraphArmOptions::default(),
        false,
        &options,
        None,
    );
    assert!(failed.is_err());
    assert_ne!(engine.counters().errors_by_code, before.errors_by_code);
    assert!(events.0.lock().unwrap().contains(&(Phase::Failed, EventCategory::Search)));
}

#[test]
fn ce_observations_version_locators_do_not_alias_physical_namespaces() {
    use crate::fusion::{FusionHit, FusionOwnership};
    let base = SearchHit {
        id: IdSpace::logical("same-public-id"),
        write_cursor: 7,
        kind: "doc".into(),
        body: "old body".into(),
        score: 1.0,
        branch: SoftFallbackBranch::Text,
        source_id: None,
        ce_score: None,
        properties: None,
    };
    let hits = vec![
        FusionHit { hit: base.clone(), ownership: FusionOwnership::CanonicalNode },
        FusionHit { hit: base.clone(), ownership: FusionOwnership::CanonicalEdge },
        FusionHit { hit: base.clone(), ownership: FusionOwnership::OwnerlessNodeFts { rowid: 7 } },
        FusionHit {
            hit: SearchHit { write_cursor: 8, body: "new body".into(), ..base },
            ownership: FusionOwnership::CanonicalNode,
        },
    ];
    let mut context = CeQueryContext::new(1);
    context.unavailable(CePhase::Final, &hits);
    let receipt = context.finish(&hits);
    let versions: std::collections::HashSet<_> =
        receipt.per_hit.iter().map(|hit| &hit.record_version).collect();
    assert_eq!(versions.len(), 4);
    assert!(receipt.per_hit.iter().all(|hit| hit.record_id == "l:same-public-id"));
}

struct LiteralWindowScorer {
    calls: std::sync::atomic::AtomicUsize,
    fail: bool,
}

impl CeScorer for LiteralWindowScorer {
    fn score_pair(&self, _: &str, _: &str) -> Outcome<f32> {
        panic!("window batches must never retry unreserved per-pair inference")
    }
    fn score_pairs(&self, _: &str, passages: &[&str]) -> Outcome<Vec<f32>> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if self.fail {
            Err(None)
        } else {
            Ok(vec![2.0; passages.len()])
        }
    }
    fn forced_cuda_runtime_error(&self) -> Option<RerankerDevicePolicyError> {
        None
    }
    fn window_spans(
        &self,
        _: &str,
        passage: &str,
        _: u32,
    ) -> Result<Vec<(u32, u32)>, observed::CeObservationError> {
        Ok(if passage == "aé中🦀z" { vec![(0, 3), (3, 11)] } else { vec![(0, 2), (2, 5)] })
    }
}

fn literal_window_hits() -> Vec<crate::fusion::FusionHit> {
    use crate::fusion::{FusionHit, FusionOwnership};
    ["aé中🦀z", "other"]
        .iter()
        .enumerate()
        .map(|(i, body)| FusionHit {
            hit: SearchHit {
                id: IdSpace::logical("same-public-id"),
                write_cursor: i as u64 + 1,
                kind: "doc".into(),
                body: (*body).into(),
                score: 1.0,
                branch: SoftFallbackBranch::Text,
                source_id: None,
                ce_score: None,
                properties: None,
            },
            ownership: FusionOwnership::CanonicalNode,
        })
        .collect()
}

#[test]
fn ce_windows_reserve_all_pairs_before_forward_and_tie_on_earliest_original_span() {
    let hits = literal_window_hits();
    let scorer = LiteralWindowScorer { calls: 0.into(), fail: false };
    let mut insufficient = CeQueryContext::new_windows(
        2,
        CeWindowOptions { max_windows: 2, max_total_pairs: 3 },
        None,
    );
    assert!(rerank_observed_with_scorer(
        &scorer,
        "q",
        &hits,
        1.0,
        2,
        CePhase::Final,
        &mut insufficient
    )
    .is_err());
    assert_eq!(scorer.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    let mut context = CeQueryContext::new_windows(
        2,
        CeWindowOptions { max_windows: 2, max_total_pairs: 4 },
        None,
    );
    let ranked =
        rerank_observed_with_scorer(&scorer, "q", &hits, 1.0, 2, CePhase::Final, &mut context)
            .unwrap();
    assert_eq!(ranked[0].write_cursor, 1);
    let receipt = context.finish(&ranked);
    assert_eq!(receipt.unique_pairs_attempted, 4);
    assert_eq!(receipt.reserved_pairs, 4);
    let winner = receipt.per_hit[0].winner_span.as_ref().unwrap();
    assert_eq!((winner.start_byte, winner.end_byte), (0, 3));
    assert_eq!(&hits[0].body[winner.start_byte as usize..winner.end_byte as usize], "aé");
    assert_eq!(
        winner.body_sha256,
        crate::identity::hex_encode(&sha2::Sha256::digest(hits[0].body.as_bytes()))
    );
    assert_ne!(receipt.per_hit[0].record_version, receipt.per_hit[1].record_version);
    assert!(receipt.complete);
}

#[test]
fn ce_windows_batch_failure_never_claims_a_winner_or_retries_pairs() {
    let hits = literal_window_hits();
    let scorer = LiteralWindowScorer { calls: 0.into(), fail: true };
    let mut context = CeQueryContext::new_windows(
        2,
        CeWindowOptions { max_windows: 2, max_total_pairs: 4 },
        None,
    );
    let ranked =
        rerank_observed_with_scorer(&scorer, "q", &hits, 1.0, 2, CePhase::Final, &mut context)
            .unwrap();
    let receipt = context.finish(&ranked);
    assert_eq!(scorer.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(receipt.unique_pairs_attempted, 4);
    assert_eq!(receipt.scorer_pair_calls, 0);
    assert!(receipt.per_hit.iter().all(|hit| hit.raw_logit.is_none()
        && hit.winner_span.is_none()
        && hit.status == CeScoreStatus::FailedFallback));
    assert!(!receipt.complete);
}

#[test]
fn ce_windows_graph_reservation_counts_both_phases_without_speculative_cache_credit() {
    let seed = literal_window_hits();
    let mut discovered = seed[1].clone();
    discovered.hit.write_cursor = 3;
    let final_pool = vec![seed[1].clone(), discovered];
    let scorer = LiteralWindowScorer { calls: 0.into(), fail: false };
    let mut refused = CeQueryContext::new_windows(
        2,
        CeWindowOptions { max_windows: 2, max_total_pairs: 6 },
        Some(8),
    );
    assert!(rerank_observed_with_scorer(
        &scorer,
        "q",
        &seed,
        1.0,
        2,
        CePhase::GraphSeed,
        &mut refused
    )
    .is_err());
    assert_eq!(scorer.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    let mut context = CeQueryContext::new_windows(
        2,
        CeWindowOptions { max_windows: 2, max_total_pairs: 8 },
        Some(8),
    );
    rerank_observed_with_scorer(&scorer, "q", &seed, 1.0, 2, CePhase::GraphSeed, &mut context)
        .unwrap();
    let ranked = rerank_observed_with_scorer(
        &scorer,
        "q",
        &final_pool,
        1.0,
        2,
        CePhase::Final,
        &mut context,
    )
    .unwrap();
    let receipt = context.finish(&ranked);
    assert_eq!(receipt.reserved_pairs, 8);
    assert_eq!(receipt.unique_pairs_attempted, 6);
    assert_eq!(receipt.scorer_batch_calls, 2);
    assert_eq!(receipt.pools[1].cache_hits, 1);
    assert_eq!(receipt.pools[1].population, 2);
}

#[test]
fn ce_windows_same_logical_id_new_revision_cannot_reuse_old_body_witness() {
    let hits = literal_window_hits();
    let scorer = LiteralWindowScorer { calls: 0.into(), fail: false };
    let mut context = CeQueryContext::new_windows(
        2,
        CeWindowOptions { max_windows: 2, max_total_pairs: 4 },
        None,
    );
    let ranked =
        rerank_observed_with_scorer(&scorer, "q", &hits, 1.0, 2, CePhase::Final, &mut context)
            .unwrap();
    let receipt = context.finish(&ranked);
    assert_eq!(receipt.per_hit[0].record_id, receipt.per_hit[1].record_id);
    assert_ne!(receipt.per_hit[0].record_version, receipt.per_hit[1].record_version);
    assert_ne!(
        receipt.per_hit[0].winner_span.as_ref().unwrap().body_sha256,
        receipt.per_hit[1].winner_span.as_ref().unwrap().body_sha256
    );
    assert_eq!(receipt.unique_pairs_attempted, 4);
}

fn ce_window_route_fixture(query: &str) -> (tempfile::TempDir, OpenedEngine) {
    let dir = tempfile::tempdir().unwrap();
    let opened = Engine::open(dir.path().join("windows.sqlite")).unwrap();
    let mut writes: Vec<PreparedWrite> = (1..=4)
        .map(|index| {
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: if index == 4 {
                    "graph target".into()
                } else {
                    format!("{query} head{index} | late café 中🦀")
                },
                logical_id: Some(format!("window-{index}")),
                source_id: SourceId::new("ce-route-source").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("window-r{index}")).unwrap(),
                    SourceVersionId::new(format!("window-v{index}")).unwrap(),
                ),
                properties: None,
            })
        })
        .collect();
    writes.push(PreparedWrite::Edge {
        kind: "link".into(),
        from: "window-1".into(),
        to: "window-4".into(),
        source_id: SourceId::new("ce-route-source").unwrap(),
        logical_id: None,
        body: None,
        t_valid: Some(100),
        t_invalid: Some(4_000_000_000),
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    });
    opened.engine.write(&writes).unwrap();
    (dir, opened)
}

#[test]
fn ce_windows_actual_current_frozen_evidence_routes_and_disabled_offset_tripwire() {
    let query = "cewindowroutes";
    let (_dir, opened) = ce_window_route_fixture(query);
    let engine = &opened.engine;
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = calls.clone();
    let _scorer = install_test_ce_scorer_for_test(
        query,
        std::sync::Arc::new(move |_, bodies| {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            bodies.iter().map(|body| if body.starts_with("late") { 5.0 } else { 1.0 }).collect()
        }),
    );
    test_ce_windows().lock().unwrap().insert(
        query.into(),
        std::sync::Arc::new(|_, body, _| {
            let marker = body.find(" | ").unwrap();
            vec![(0, marker as u32), ((marker + 3) as u32, body.len() as u32)]
        }),
    );
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let frozen = engine
        .freeze_read_context(&ReadContextV1::new(view, SearchFilter::default()).unwrap())
        .unwrap();
    let windows = CeWindowOptions { max_windows: 2, max_total_pairs: 6 };
    let options = CeSearchOptions { observations: false, windows: Some(windows.clone()) };
    let current = engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            3,
            false,
            1.0,
            3,
            false,
            &view,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None,
        )
        .unwrap();
    let fixed = engine
        .search_frozen_with_ce_options(
            query,
            &frozen,
            3,
            false,
            1.0,
            3,
            false,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None,
        )
        .unwrap();
    let evidence = engine
        .search_with_evidence(
            &EvidenceSearchRequestV1::new(query.into(), frozen.clone())
                .with_rerank_depth(3)
                .with_pool_n(3)
                .with_alpha(1.0)
                .with_limit(1)
                .with_ce_windows(windows),
        )
        .unwrap();
    for result in [current, fixed, evidence.search_result] {
        let receipt = result.ce_observations.unwrap();
        assert_eq!(receipt.policy_id, "uniform_original_utf8_v1");
        assert_eq!(receipt.unique_pairs_attempted, 6);
        assert_eq!(receipt.pools[0].population, 3);
        assert_eq!(receipt.pools[0].attempted, 6);
        assert_eq!(receipt.per_hit[0].raw_logit, Some(5.0));
        let span = receipt.per_hit[0].winner_span.as_ref().unwrap();
        assert_eq!(
            &result.results[0].body[span.start_byte as usize..span.end_byte as usize],
            "late café 中🦀"
        );
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    let mut tampered = frozen;
    tampered.token.push('x');
    assert!(matches!(
        engine.search_frozen_with_ce_options(
            query,
            &tampered,
            3,
            false,
            1.0,
            3,
            false,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None
        ),
        Err(EngineError::FrozenRead(_))
    ));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
    test_ce_windows().lock().unwrap().insert(
        query.into(),
        std::sync::Arc::new(|_, _, _| panic!("head/O8-only route requested offsets")),
    );
    let head = engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            3,
            false,
            1.0,
            3,
            false,
            &view,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions { observations: true, windows: None },
            None,
        )
        .unwrap();
    assert_eq!(head.ce_observations.unwrap().policy_id, "head_v1");
    let disabled = engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            0,
            false,
            1.0,
            3,
            false,
            &view,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            None,
        )
        .unwrap();
    assert!(disabled.ce_observations.is_none());
}

#[test]
fn ce_windows_actual_graph_phase_bounds_and_final_only_admission_on_both_hydration_routes() {
    use crate::slice30_observer::RankProbeRoute;
    let query = "cewindowgraph";
    let (_dir, opened) = ce_window_route_fixture(query);
    let engine = &opened.engine;
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = calls.clone();
    let _scorer = install_test_ce_scorer_for_test(
        query,
        std::sync::Arc::new(move |_, bodies| {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            vec![2.0; bodies.len()]
        }),
    );
    test_ce_windows().lock().unwrap().insert(
        query.into(),
        std::sync::Arc::new(|_, body, _| vec![(0, 1), (1, body.len() as u32)]),
    );
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let observer = engine.begin_slice30_observation(1024).unwrap();
    for (index, route) in
        [RankProbeRoute::Optimized, RankProbeRoute::Reference].into_iter().enumerate()
    {
        let mut graph =
            GraphArmOptions { graph_seed: GraphSeedMode::FusedTopK, ..GraphArmOptions::default() };
        let denied = CeSearchOptions {
            observations: false,
            windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 15 }),
        };
        let before = calls.load(std::sync::atomic::Ordering::Relaxed);
        let refusal = observer.with_rank_probe(index as u64 * 10, route, || {
            engine.search_reranked_view_with_ce_options(
                query, None, 4, true, 1.0, 4, false, &view, 1, None, &graph, false, &denied, None,
            )
        });
        assert!(matches!(refusal, Err(EngineError::InvalidArgument { .. })));
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), before);
        let accepted = CeSearchOptions {
            observations: false,
            windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 16 }),
        };
        let result = observer
            .with_rank_probe(index as u64 * 10 + 1, route, || {
                engine.search_reranked_view_with_ce_options(
                    query, None, 4, true, 1.0, 4, false, &view, 1, None, &graph, false, &accepted,
                    None,
                )
            })
            .unwrap();
        let receipt = result.ce_observations.unwrap();
        assert_eq!(receipt.reserved_pairs, 16);
        assert_eq!(
            receipt.pools.iter().map(|pool| pool.phase).collect::<Vec<_>>(),
            vec![CePhase::GraphSeed, CePhase::Final]
        );
        assert_eq!(receipt.pools[1].population, 4);
        assert_eq!(receipt.pools[1].cache_hits, 3);
        assert_eq!(receipt.unique_pairs_attempted, 8);
        graph.graph_seed = GraphSeedMode::GraphFts;
        graph.graph_edge_kinds = vec!["fixture-excluded-link".into()];
        let exact = CeSearchOptions {
            observations: false,
            windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 6 }),
        };
        let result = observer
            .with_rank_probe(index as u64 * 10 + 2, route, || {
                engine.search_reranked_view_with_ce_options(
                    query, None, 100, true, 1.0, 100, false, &view, 1, None, &graph, false, &exact,
                    None,
                )
            })
            .unwrap();
        let receipt = result.ce_observations.unwrap();
        assert_eq!(receipt.reserved_pairs, 6);
        assert_eq!(
            receipt.pools.iter().map(|pool| pool.phase).collect::<Vec<_>>(),
            vec![CePhase::Final]
        );
    }
}

#[cfg(not(feature = "default-reranker"))]
#[test]
fn ce_windows_feature_off_actual_route_reports_unavailable_without_inference_witness() {
    let query = "cewindowfeatureoff";
    let (_dir, opened) = ce_window_route_fixture(query);
    let options = CeSearchOptions {
        observations: false,
        windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 6 }),
    };
    let result = opened
        .engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            3,
            false,
            1.0,
            3,
            false,
            &ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None,
        )
        .unwrap();
    let receipt = result.ce_observations.unwrap();
    assert_eq!(receipt.per_hit[0].status, CeScoreStatus::ModelUnavailable);
    assert!(receipt.per_hit[0].raw_logit.is_none());
    assert!(receipt.per_hit[0].ce_score.is_none());
    assert!(receipt.per_hit[0].winner_span.is_none());
    assert_eq!(receipt.pools[0].unscored, 3);
    assert_eq!(receipt.unique_pairs_attempted, 0);
    assert_eq!(receipt.scorer_batch_calls, 0);
    assert!(!receipt.complete);
}

#[test]
fn ce_windows_actual_route_refuses_late_oversize_candidate_and_graph_overflow_before_scoring() {
    let query = "cewindowbounds";
    let (_dir, opened) = ce_window_route_fixture(query);
    let engine = &opened.engine;
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = calls.clone();
    let _scorer = install_test_ce_scorer_for_test(
        query,
        std::sync::Arc::new(move |_, bodies| {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            vec![0.0; bodies.len()]
        }),
    );
    test_ce_windows().lock().unwrap().insert(
        query.into(),
        std::sync::Arc::new(|_, _, _| panic!("refused input reached window preparation")),
    );
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let options = CeSearchOptions {
        observations: false,
        windows: Some(CeWindowOptions { max_windows: 2, max_total_pairs: 8 }),
    };
    let graph =
        GraphArmOptions { graph_seed: GraphSeedMode::FusedTopK, ..GraphArmOptions::default() };
    assert!(matches!(
        engine.search_reranked_view_with_ce_options(
            query,
            None,
            3,
            true,
            1.0,
            usize::MAX,
            false,
            &view,
            1,
            None,
            &graph,
            false,
            &options,
            None
        ),
        Err(EngineError::InvalidArgument { .. })
    ));
    engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: format!("{query} {}", "x".repeat(65_537)),
            logical_id: Some("oversize".into()),
            source_id: SourceId::new("oversize").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: None,
        }])
        .unwrap();
    assert!(matches!(
        engine.search_reranked_view_with_ce_options(
            query,
            None,
            4,
            false,
            1.0,
            4,
            false,
            &view,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None
        ),
        Err(EngineError::InvalidArgument { .. })
    ));
    assert!(matches!(
        engine.search_reranked_view_with_ce_options(
            &" ".repeat(4097),
            None,
            4,
            false,
            1.0,
            4,
            false,
            &view,
            1,
            None,
            &GraphArmOptions::default(),
            false,
            &options,
            None
        ),
        Err(EngineError::InvalidArgument { .. })
    ));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[test]
fn grouped_windows_freeze_pair_plans_and_preserve_evidence_and_explain_positions() {
    let query = "groupedwindowreceipts";
    let (_dir, opened) = ce_window_route_fixture(query);
    let engine = &opened.engine;
    engine
        .configure_projections(
            &[crate::ProjectionSpec {
                name: "parent".into(),
                roles: std::collections::BTreeSet::from([crate::ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: crate::PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = calls.clone();
    let _scorer = install_test_ce_scorer_for_test(
        query,
        std::sync::Arc::new(move |_, bodies| {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            bodies.iter().map(|body| if body.starts_with("late") { 5. } else { 1. }).collect()
        }),
    );
    test_ce_windows().lock().unwrap().insert(
        query.into(),
        std::sync::Arc::new(|_, body, _| {
            let marker = body.find(" | ").unwrap();
            vec![(0, marker as u32), ((marker + 3) as u32, body.len() as u32)]
        }),
    );
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let frozen = engine
        .freeze_read_context(&ReadContextV1::new(view, SearchFilter::default()).unwrap())
        .unwrap();
    let mut request = EvidenceSearchRequestV1::new(query.into(), frozen)
        .with_rerank_depth(3)
        .with_pool_n(3)
        .with_alpha(1.)
        .with_limit(2)
        .with_ce_windows(CeWindowOptions { max_windows: 2, max_total_pairs: 5 });
    request.collapse = Some(crate::CollapseOptions::new("parent").unwrap());
    assert!(matches!(
        engine.search_with_evidence(&request),
        Err(EngineError::InvalidArgument { .. })
    ));
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    request.ce_windows = Some(CeWindowOptions { max_windows: 2, max_total_pairs: 6 });
    request.include_explanation = true;
    let result = engine.search_with_evidence(&request).unwrap();
    let receipt = result.search_result.ce_observations.as_ref().unwrap();
    assert_eq!(receipt.unique_pairs_attempted, 6);
    assert_eq!(receipt.reserved_pairs, 6);
    assert_eq!(receipt.pools[0].population, 3);
    assert_eq!(receipt.per_hit.len(), 2);
    assert_eq!(result.evidence.len(), 2);
    for (index, (hit, observation)) in
        result.search_result.results.iter().zip(&receipt.per_hit).enumerate()
    {
        assert_eq!(observation.result_index, index as u32);
        let span = observation.winner_span.as_ref().unwrap();
        assert_eq!(&hit.body[span.start_byte as usize..span.end_byte as usize], "late café 中🦀");
        assert_eq!(
            result.search_result.explanation.as_ref().unwrap().per_hit[index].id,
            hit.write_cursor
        );
        assert!(result.search_result.explanation.as_ref().unwrap().per_hit[index]
            .text_rank
            .is_some());
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn grouped_recency_uses_the_bounded_population_before_ce_and_output() {
    let query = "groupedrecencyweights";
    let (_dir, opened) = ce_window_route_fixture(query);
    let engine = &opened.engine;
    engine
        .configure_projections(
            &[crate::ProjectionSpec {
                name: "parent".into(),
                roles: std::collections::BTreeSet::from([crate::ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: crate::PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let search = || {
        engine
            .search_reranked_view_with_ce_options(
                query,
                None,
                0,
                false,
                0.3,
                0,
                false,
                &ReadView::default(),
                10,
                None,
                &GraphArmOptions::default(),
                false,
                &CeSearchOptions::default(),
                Some(&crate::CollapseOptions::new("parent").unwrap()),
            )
            .unwrap()
    };
    engine.set_recency_reweight_enabled_for_test(false);
    let before = search();
    assert_eq!(
        before.results.iter().map(|hit| hit.id.to_prefixed()).collect::<Vec<_>>(),
        ["l:window-1", "l:window-2", "l:window-3"]
    );
    engine.set_recency_reweight_enabled_for_test(true);
    let after = search();
    assert_eq!(
        after.results.iter().map(|hit| hit.id.to_prefixed()).collect::<Vec<_>>(),
        ["l:window-1", "l:window-2", "l:window-3"]
    );
    let min = before.results.iter().map(|hit| hit.write_cursor).min().unwrap();
    let max = before.results.iter().map(|hit| hit.write_cursor).max().unwrap();
    for old in &before.results {
        let current =
            after.results.iter().find(|hit| hit.write_cursor == old.write_cursor).unwrap();
        let expected = old.score + 0.002 * (old.write_cursor - min) as f64 / (max - min) as f64;
        assert!((current.score - expected).abs() < 1e-12);
    }
}

#[test]
fn grouped_evidence_mint_witness_ignores_nonce_and_binds_payload_and_current_key() {
    let query = "groupedmintproof";
    let (dir, opened) = ce_window_route_fixture(query);
    let engine = &opened.engine;
    engine
        .configure_projections(
            &[crate::ProjectionSpec {
                name: "parent".into(),
                roles: std::collections::BTreeSet::from([crate::ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: crate::PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    engine.drain(30_000).unwrap();
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let frozen = engine
        .freeze_read_context(&ReadContextV1::new(view, SearchFilter::default()).unwrap())
        .unwrap();
    let mut request = EvidenceSearchRequestV1::new(query.into(), frozen.clone()).with_limit(2);
    request.collapse = Some(crate::CollapseOptions::new("parent").unwrap());
    let first = engine.search_with_evidence(&request).unwrap();
    let second = engine.search_with_evidence(&request).unwrap();
    let first_grouping = first.search_result.grouping.as_ref().unwrap();
    assert!(first_grouping.same_grouped_sequence(first_grouping));
    assert!(first_grouping.same_grouped_sequence(second.search_result.grouping.as_ref().unwrap()));
    assert_ne!(first.evidence[0].evidence_ref, second.evidence[0].evidence_ref);
    let ordinary = engine
        .search_frozen_with_ce_options(
            query,
            &frozen,
            0,
            false,
            0.3,
            0,
            false,
            2,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            request.collapse.as_ref(),
        )
        .unwrap();
    assert!(!first_grouping.same_grouped_sequence(ordinary.grouping.as_ref().unwrap()));
    engine.set_recency_reweight_enabled_for_test(true);
    let changed = engine.search_with_evidence(&request).unwrap();
    assert_eq!(
        first.search_result.results.iter().map(|hit| &hit.id).collect::<Vec<_>>(),
        changed.search_result.results.iter().map(|hit| &hit.id).collect::<Vec<_>>()
    );
    assert!(!first_grouping.same_grouped_sequence(changed.search_result.grouping.as_ref().unwrap()));
    engine.set_recency_reweight_enabled_for_test(false);
    let restored = engine.search_with_evidence(&request).unwrap();
    assert!(first_grouping.same_grouped_sequence(restored.search_result.grouping.as_ref().unwrap()));
    let connection = rusqlite::Connection::open(dir.path().join("windows.sqlite")).unwrap();
    let original: String = connection
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_read_context_key'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    connection
        .execute(
            "UPDATE _fathomdb_open_state SET value=?1 WHERE key='_fathomdb_read_context_key'",
            [crate::identity::hex_encode(&[29u8; 32])],
        )
        .unwrap();
    assert!(
        matches!(engine.search_with_evidence(&request),Err(EngineError::Evidence(error)) if error.reason==crate::EvidenceErrorReasonV1::EvidenceUnavailable)
    );
    connection
        .execute(
            "UPDATE _fathomdb_open_state SET value=?1 WHERE key='_fathomdb_read_context_key'",
            [original],
        )
        .unwrap();
    let valid_again = engine.search_with_evidence(&request).unwrap();
    assert!(
        first_grouping.same_grouped_sequence(valid_again.search_result.grouping.as_ref().unwrap())
    );
}

#[test]
fn grouped_edge_mint_withholds_stronger_proof_on_all_edge_partition_drift() {
    let query = "groupededgemintproof";
    let dir = tempfile::tempdir().unwrap();
    let opened = Engine::open_with_test_choice_for_test(
        dir.path().join("windows.sqlite"),
        crate::TestEmbedderChoice::Caller(std::sync::Arc::new(
            fathomdb_embedder::NoopEmbedder::default(),
        )),
    )
    .unwrap();
    let engine = &opened.engine;
    let writes: Vec<_> = (1..=3)
        .map(|index| {
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: format!("sourceforedgemint canonical {index}"),
                logical_id: Some(format!("window-{index}")),
                source_id: SourceId::new("ce-route-source").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("window-r{index}")).unwrap(),
                    SourceVersionId::new(format!("window-v{index}")).unwrap(),
                ),
            })
        })
        .collect();
    engine.write(&writes).unwrap();
    engine
        .configure_projections(
            &[crate::ProjectionSpec {
                name: "parent".into(),
                roles: std::collections::BTreeSet::from([crate::ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: crate::PropertyEntityClass::Edge,
            }],
            &[],
        )
        .unwrap();
    let connection = rusqlite::Connection::open(dir.path().join("windows.sqlite")).unwrap();
    let source_body: String = connection
        .query_row("SELECT body FROM canonical_nodes WHERE logical_id='window-1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    engine
        .write(&[PreparedWrite::ProvenancedEdge(crate::ProvenancedEdgeV1 {
            kind: "link".into(),
            from: "window-1".into(),
            to: "window-2".into(),
            source_id: SourceId::new("ce-route-source").unwrap(),
            logical_id: Some("proof-edge".into()),
            body: Some(query.into()),
            t_valid: Some(100),
            t_invalid: Some(4_000_000_000),
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new("proof-edge-r1").unwrap(),
                SourceVersionId::new("window-v1").unwrap(),
                crate::SourceRevisionId::new("window-r1").unwrap(),
                crate::SourceLocator::whole_body(),
                crate::CanonicalHash::sha256(crate::canonical_body_hash(&source_body)).unwrap(),
            ),
        })])
        .unwrap();
    engine.drain(30_000).unwrap();
    let filter = SearchFilter { kind: Some("link".into()), ..SearchFilter::default() };
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(
                ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                filter,
            )
            .unwrap(),
        )
        .unwrap();
    let mut request = EvidenceSearchRequestV1::new(query.into(), frozen.clone());
    request.collapse = Some(crate::CollapseOptions::new("parent").unwrap());
    let first = engine.search_with_evidence(&request).unwrap();
    assert_eq!(first.search_result.results.len(), 1);
    let grouping = first.search_result.grouping.as_ref().unwrap();
    assert!(grouping.same_grouped_sequence(grouping));
    engine
        .write(&[PreparedWrite::Edge {
            kind: "other".into(),
            from: "window-2".into(),
            to: "window-3".into(),
            source_id: SourceId::new("ce-route-source").unwrap(),
            logical_id: Some("unrelated-proof-edge".into()),
            body: None,
            t_valid: Some(100),
            t_invalid: Some(4_000_000_000),
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        }])
        .unwrap();
    let after = engine.search_with_evidence(&request).unwrap();
    assert_eq!(first.search_result.results, after.search_result.results);
    let unavailable = after.search_result.grouping.as_ref().unwrap();
    assert!(!unavailable.same_grouped_sequence(unavailable));
    assert!(
        matches!(engine.resolve_evidence(&crate::EvidenceResolveRequestV1 {schema_version:1,evidence_ref:first.evidence[0].evidence_ref.clone(),context:frozen}),Err(EngineError::Evidence(error)) if error.reason==crate::EvidenceErrorReasonV1::EvidenceUnavailable)
    );
}

#[test]
fn grouped_evidence_mint_witness_covers_drift_mutation_errors_and_no_extra_source_load() {
    let query = "broadmintwitness";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broad-mint.sqlite");
    let opened = Engine::open_with_test_choice_for_test(
        &path,
        crate::TestEmbedderChoice::Caller(std::sync::Arc::new(
            fathomdb_embedder::NoopEmbedder::default(),
        )),
    )
    .unwrap();
    let engine = &opened.engine;
    engine
        .configure_projections(
            &[crate::ProjectionSpec {
                name: "parent".into(),
                roles: std::collections::BTreeSet::from([crate::ProjectionRole::Filterable]),
                source: None,
                fts: None,
                vector: None,
                entity_class: crate::PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();
    let source_body = "shared canonical source body for broad mint verification";
    let source_hash = crate::canonical_body_hash(source_body);
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: source_body.into(),
                logical_id: Some("src-root".into()),
                source_id: SourceId::new("broad-mint-src").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("shared-src-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "claim".into(),
                body: format!("{query} claim one"),
                logical_id: Some("claim-1".into()),
                source_id: SourceId::new("broad-mint-src").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: Some(std::collections::BTreeMap::from([(
                    "parent".into(),
                    crate::PropertyValue::String("g1".into()),
                )])),
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("claim-1-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    crate::SourceRevisionId::new("shared-src-r1").unwrap(),
                    crate::SourceLocator::utf8_bytes(0, 16),
                    crate::CanonicalHash::sha256(source_hash.clone()).unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "claim".into(),
                body: format!("{query} claim two"),
                logical_id: Some("claim-2".into()),
                source_id: SourceId::new("broad-mint-src").unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: Some(std::collections::BTreeMap::from([(
                    "parent".into(),
                    crate::PropertyValue::String("g2".into()),
                )])),
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("claim-2-r1").unwrap(),
                    SourceVersionId::new("v1").unwrap(),
                    crate::SourceRevisionId::new("shared-src-r1").unwrap(),
                    crate::SourceLocator::utf8_bytes(7, 25),
                    crate::CanonicalHash::sha256(source_hash).unwrap(),
                ),
            }),
        ])
        .unwrap();
    engine
        .register_source_dependency(
            crate::SourceDependencyRegistrationV1::new(
                "dep-broad-1",
                "shared-src-r1",
                "claim-1-r1",
            )
            .unwrap(),
        )
        .unwrap();
    engine.drain(30_000).unwrap();

    let filter = SearchFilter { kind: Some("claim".into()), ..SearchFilter::default() };
    let frozen = engine
        .freeze_read_context(
            &ReadContextV1::new(
                ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                filter,
            )
            .unwrap(),
        )
        .unwrap();
    let mut request = EvidenceSearchRequestV1::new(query.into(), frozen.clone()).with_limit(5);
    request.collapse = Some(crate::CollapseOptions::new("parent").unwrap());

    // (a) No-extra-body-lookup witness: 2 claims sharing 1 canonical source enter source loader ONCE.
    crate::evidence::reset_source_loader_entries_for_test("shared-src-r1");
    let first = engine.search_with_evidence(&request).unwrap();
    assert_eq!(first.evidence.len(), 2);
    assert_eq!(
        crate::evidence::source_loader_entries_for_test("shared-src-r1"),
        1,
        "MintWitness must borrow StoredEvidence without extra source-body lookups"
    );
    let first_grp = first.search_result.grouping.as_ref().unwrap();
    assert!(first_grp.same_grouped_sequence(first_grp));

    // (b) Node-partition drift: writing an unrelated kind leaves the frozen `kind='claim'`
    // EvidenceNode partition valid (matching witness preserved), whereas writing a node in the
    // frozen `kind='claim'` partition invalidates the frozen read surface with EvidenceUnavailable.
    engine
        .write(&[PreparedWrite::Node {
            kind: "other".into(),
            body: "unrelated kind write".into(),
            source_id: SourceId::new("broad-mint-src").unwrap(),
            logical_id: Some("unrelated-other-node".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    let after_other = engine.search_with_evidence(&request).unwrap();
    assert_eq!(first.search_result.results, after_other.search_result.results);
    assert!(first_grp.same_grouped_sequence(after_other.search_result.grouping.as_ref().unwrap()));

    engine
        .write(&[PreparedWrite::Node {
            kind: "claim".into(),
            body: "unrelated partition write".into(),
            source_id: SourceId::new("broad-mint-src").unwrap(),
            logical_id: Some("unrelated-claim-node".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    assert!(matches!(
        engine.search_with_evidence(&request),
        Err(EngineError::Evidence(e)) if e.reason == crate::EvidenceErrorReasonV1::EvidenceUnavailable
    ));

    // (c) Required-error preservation on hash, locator, link, dependency, and lifecycle mutations.
    // Reopen after raw SQL tamper so visibility is recomputed cleanly before freezing, verifying
    // grouped evidence mint preserves exact required errors and ordering.
    let connection = rusqlite::Connection::open(&path).unwrap();
    let orig_hash: String = connection
        .query_row(
            "SELECT hash_digest FROM _fathomdb_source_links WHERE artifact_revision_id='claim-1-r1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let saved_link: (String, String, String, String, Option<i64>, Option<i64>, String) = connection
        .query_row(
            "SELECT scope,source_id,source_version_id,source_revision_id,start_byte,end_byte,hash_digest \
             FROM _fathomdb_source_links WHERE artifact_revision_id='claim-1-r1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .unwrap();
    drop(connection);
    opened.engine.close().unwrap();

    let run_after_sql = |sql: &str, restore: &str| {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(sql).unwrap();
        drop(conn);
        let reopened = Engine::open_with_test_choice_for_test(
            &path,
            crate::TestEmbedderChoice::Caller(std::sync::Arc::new(
                fathomdb_embedder::NoopEmbedder::default(),
            )),
        )
        .unwrap()
        .engine;
        let fresh_frozen = reopened
            .freeze_read_context(
                &ReadContextV1::new(
                    ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                    SearchFilter { kind: Some("claim".into()), ..SearchFilter::default() },
                )
                .unwrap(),
            )
            .unwrap();
        let mut req = EvidenceSearchRequestV1::new(query.into(), fresh_frozen).with_limit(5);
        req.collapse = Some(crate::CollapseOptions::new("parent").unwrap());
        let outcome = reopened.search_with_evidence(&req);
        reopened.close().unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(restore).unwrap();
        outcome
    };

    // Corrupt hash_digest -> EvidenceCorrupt.
    let res = run_after_sql(
        &format!(
            "UPDATE _fathomdb_source_links SET hash_digest='{}' WHERE artifact_revision_id='claim-1-r1';",
            "0".repeat(64)
        ),
        &format!(
            "UPDATE _fathomdb_source_links SET hash_digest='{orig_hash}' WHERE artifact_revision_id='claim-1-r1';"
        ),
    );
    assert!(
        matches!(res, Err(EngineError::Evidence(ref e)) if e.reason == crate::EvidenceErrorReasonV1::EvidenceCorrupt),
        "expected EvidenceCorrupt on hash mutation, got {res:?}"
    );

    // Corrupt locator end_byte beyond source length -> EvidenceCorrupt.
    let res = run_after_sql(
        "UPDATE _fathomdb_source_links SET end_byte=999999 WHERE artifact_revision_id='claim-1-r1';",
        "UPDATE _fathomdb_source_links SET end_byte=16 WHERE artifact_revision_id='claim-1-r1';",
    );
    assert!(
        matches!(res, Err(EngineError::Evidence(ref e)) if e.reason == crate::EvidenceErrorReasonV1::EvidenceCorrupt),
        "expected EvidenceCorrupt on locator mutation, got {res:?}"
    );

    // Corrupt dependency row grammar -> EvidenceCorrupt.
    let res = run_after_sql(
        "UPDATE _fathomdb_source_dependencies SET dependency_id='_bad-dep' WHERE dependency_id='dep-broad-1';",
        "UPDATE _fathomdb_source_dependencies SET dependency_id='dep-broad-1' WHERE dependency_id='_bad-dep';",
    );
    assert!(
        matches!(res, Err(EngineError::Evidence(ref e)) if e.reason == crate::EvidenceErrorReasonV1::EvidenceCorrupt),
        "expected EvidenceCorrupt on dependency mutation, got {res:?}"
    );

    // Source lifecycle archived alongside corrupt locator -> EvidenceUnavailable (intrinsic lifecycle precedes corrupt locator).
    let res = run_after_sql(
        "UPDATE canonical_nodes SET state='archived' WHERE logical_id='src-root';\
         UPDATE _fathomdb_source_links SET end_byte=999999 WHERE artifact_revision_id='claim-1-r1';",
        "UPDATE canonical_nodes SET state='active' WHERE logical_id='src-root';\
         UPDATE _fathomdb_source_links SET end_byte=16 WHERE artifact_revision_id='claim-1-r1';",
    );
    assert!(
        matches!(res, Err(EngineError::Evidence(ref e)) if e.reason == crate::EvidenceErrorReasonV1::EvidenceUnavailable),
        "expected EvidenceUnavailable when archived source precedes corrupt locator, got {res:?}"
    );

    // Missing source link -> EvidenceIncomplete.
    let restore_link = format!(
        "INSERT INTO _fathomdb_source_links(\
         schema_version,scope,artifact_revision_id,source_id,source_version_id,source_revision_id,\
         locator_kind,start_byte,end_byte,hash_algorithm,hash_digest) \
         VALUES(1,'{}','claim-1-r1','{}','{}','{}','utf8_bytes',{},{},'sha256','{}');",
        saved_link.0,
        saved_link.1,
        saved_link.2,
        saved_link.3,
        saved_link.4.unwrap(),
        saved_link.5.unwrap(),
        saved_link.6
    );
    let res = run_after_sql(
        "DELETE FROM _fathomdb_source_links WHERE artifact_revision_id='claim-1-r1';",
        &restore_link,
    );
    assert!(
        matches!(res, Err(EngineError::Evidence(ref e)) if e.reason == crate::EvidenceErrorReasonV1::EvidenceIncomplete),
        "expected EvidenceIncomplete on missing source link, got {res:?}"
    );

    // Restored state succeeds again with valid stronger witness.
    let restored = run_after_sql("", "").unwrap();
    let restored_grp = restored.search_result.grouping.as_ref().unwrap();
    assert!(restored_grp.same_grouped_sequence(restored_grp));
}
