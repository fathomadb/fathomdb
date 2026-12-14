use super::*;
use observed::CePairScore;

pub(crate) struct Scores {
    pub(crate) values: Option<Vec<CePairScore>>,
    pub(crate) pool: CePoolSummary,
    pub(crate) pairs: u32,
    pub(crate) batches: u32,
    pub(crate) pair_calls: u32,
    pub(crate) reserved: u32,
}

pub(crate) fn score(
    query: &str,
    bodies: &[&str],
    windows: Option<&CeWindowOptions>,
) -> Result<Scores, EngineError> {
    if bodies.len() > 160 {
        return Err(crate::collapse::bound_error());
    }
    if let Some(windows) = windows {
        windows.validate()?;
        if query.len() > 4096 || bodies.len() > windows.max_total_pairs as usize {
            return Err(crate::collapse::bound_error());
        }
    }
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(scorer) = test_ce_scorers().lock().ok().and_then(|map| map.get(query).cloned()) {
        return score_with(&ClosureCeScorer(scorer), query, bodies, windows);
    }
    #[cfg(feature = "default-reranker")]
    {
        let scores = fathomdb_embedder::module_models::with_reranker(|model| {
            Ok(score_with(model, query, bodies, windows))
        })
        .map_err(EngineError::from)?;
        if let Some(scores) = scores {
            return scores;
        }
    }
    let _ = (query, windows);
    let mut pool = observed::summarize_pool(CePhase::Final, &[], 0, 0);
    pool.population = bodies.len() as u32;
    pool.unscored = bodies.len() as u32;
    pool.complete = bodies.is_empty();
    Ok(Scores { values: None, pool, pairs: 0, batches: 0, pair_calls: 0, reserved: 0 })
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
fn score_with<S: CeScorer + ?Sized>(
    scorer: &S,
    query: &str,
    bodies: &[&str],
    windows: Option<&CeWindowOptions>,
) -> Result<Scores, EngineError> {
    let mut context = CeQueryContext::new(1);
    let values = if let Some(windows) = windows {
        observed::score_window_bodies(scorer, query, bodies, windows, &mut context)
            .map_err(observed::observed_error)?
            .0
    } else {
        context.unique_pairs = bodies.len() as u32;
        context.batch_calls = 1;
        observed::score_pool_observed_counted(scorer, query, bodies, &mut context.pair_calls)
            .map_err(observed::observed_error)?
    };
    let pool = observed::summarize_pool(CePhase::Final, &values, context.unique_pairs, 0);
    Ok(Scores {
        values: Some(values),
        pool,
        pairs: context.unique_pairs,
        batches: context.batch_calls,
        pair_calls: context.pair_calls,
        reserved: context.reserved_pairs,
    })
}
