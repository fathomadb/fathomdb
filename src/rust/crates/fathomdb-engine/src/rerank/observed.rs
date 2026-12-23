use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub(crate) struct CePairScore {
    pub(crate) raw_logit: Option<f64>,
    pub(crate) ce_score: f64,
    pub(crate) status: CeScoreStatus,
    pub(crate) winner_span: Option<CeWinnerSpan>,
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
impl CePairScore {
    pub(super) fn measured(raw_logit: f64) -> Self {
        Self {
            raw_logit: Some(raw_logit),
            ce_score: 1.0 / (1.0 + (-raw_logit).exp()),
            status: CeScoreStatus::Measured,
            winner_span: None,
        }
    }

    pub(super) fn failed() -> Self {
        Self {
            raw_logit: None,
            ce_score: 0.5,
            status: CeScoreStatus::FailedFallback,
            winner_span: None,
        }
    }
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
#[derive(Debug)]
pub(super) enum CeObservationError {
    InvalidOutput,
    Request(String),
    Reranker(RerankerDevicePolicyError),
}

#[cfg(test)]
pub(super) fn score_pool_observed<S: CeScorer + ?Sized>(
    scorer: &S,
    query: &str,
    passages: &[&str],
) -> Result<Vec<CePairScore>, CeObservationError> {
    score_pool_observed_counted(scorer, query, passages, &mut 0)
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
pub(super) fn score_pool_observed_counted<S: CeScorer + ?Sized>(
    scorer: &S,
    query: &str,
    passages: &[&str],
    pair_calls: &mut u32,
) -> Result<Vec<CePairScore>, CeObservationError> {
    let finite = |logit: f32| {
        if logit.is_finite() {
            Ok(CePairScore::measured(f64::from(logit)))
        } else {
            Err(CeObservationError::InvalidOutput)
        }
    };
    match scorer.score_pairs(query, passages) {
        Ok(logits) => {
            if logits.len() != passages.len() {
                return Err(CeObservationError::InvalidOutput);
            }
            logits.into_iter().map(finite).collect()
        }
        Err(Some(error)) => Err(CeObservationError::Reranker(error)),
        Err(None) => {
            if let Some(error) = scorer.forced_cuda_runtime_error() {
                return Err(CeObservationError::Reranker(error));
            }
            *pair_calls += passages.len() as u32;
            passages
                .iter()
                .map(|passage| match scorer.score_pair(query, passage) {
                    Ok(logit) => finite(logit),
                    Err(Some(error)) => Err(CeObservationError::Reranker(error)),
                    Err(None) => Ok(CePairScore::failed()),
                })
                .collect()
        }
    }
}

pub(super) fn summarize_pool(
    phase: CePhase,
    scores: &[CePairScore],
    attempted: u32,
    cache_hits: u32,
) -> CePoolSummary {
    let mut measured = 0_u32;
    let mut raw_min: Option<f64> = None;
    let mut raw_max: Option<f64> = None;
    let mut sum = 0.0_f64;
    let mut failed = 0_u32;
    for score in scores {
        if let Some(logit) = score.raw_logit {
            measured += 1;
            raw_min = Some(raw_min.map_or(logit, |cur| cur.min(logit)));
            raw_max = Some(raw_max.map_or(logit, |cur| cur.max(logit)));
            sum += logit;
        }
        if score.status == CeScoreStatus::FailedFallback {
            failed += 1;
        }
    }
    CePoolSummary {
        phase,
        population: scores.len() as u32,
        attempted,
        measured,
        failed,
        unscored: 0,
        cache_hits,
        raw_min,
        raw_max,
        raw_mean: (measured > 0).then(|| sum / f64::from(measured)),
        complete: failed == 0 && measured as usize == scores.len(),
    }
}

pub(crate) struct CeQueryContext {
    depth: usize,
    scores: HashMap<RecordKey, CePairScore>,
    final_members: HashSet<RecordKey>,
    pools: Vec<CePoolSummary>,
    pub(super) unique_pairs: u32,
    pub(super) batch_calls: u32,
    pub(super) pair_calls: u32,
    windows: Option<CeWindowOptions>,
    pre_reserved: Option<u32>,
    pub(super) reserved_pairs: u32,
}

impl CeQueryContext {
    pub(crate) fn new(depth: usize) -> Self {
        Self {
            depth,
            scores: HashMap::new(),
            final_members: HashSet::new(),
            pools: Vec::new(),
            unique_pairs: 0,
            batch_calls: 0,
            pair_calls: 0,
            windows: None,
            pre_reserved: None,
            reserved_pairs: 0,
        }
    }

    pub(crate) fn new_windows(
        depth: usize,
        windows: CeWindowOptions,
        pre_reserved: Option<u32>,
    ) -> Self {
        Self {
            windows: Some(windows),
            pre_reserved,
            reserved_pairs: pre_reserved.unwrap_or(0),
            ..Self::new(depth)
        }
    }

    fn validate_admission(
        &self,
        query: &str,
        hits: &[FusionHit],
        pool: usize,
    ) -> Result<(), EngineError> {
        if let Some(windows) = &self.windows {
            windows.validate()?;
            if query.len() > 4096
                || hits[..pool.min(hits.len())].iter().any(|hit| hit.body.len() > 65_536)
            {
                return Err(EngineError::InvalidArgument {
                    msg: "CE window query/body byte bound exceeded".into(),
                });
            }
            if pool.min(hits.len()) > windows.max_total_pairs as usize
                || self.pre_reserved.is_some_and(|pairs| pairs > windows.max_total_pairs)
            {
                return Err(EngineError::InvalidArgument {
                    msg: "CE window reservation exceeds max_total_pairs".into(),
                });
            }
        }
        Ok(())
    }

    fn membership(&mut self, phase: CePhase, hits: &[FusionHit]) {
        if phase == CePhase::Final {
            self.final_members = hits.iter().map(FusionHit::key).collect();
        }
    }

    pub(crate) fn unavailable(&mut self, phase: CePhase, hits: &[FusionHit]) {
        self.membership(phase, hits);
        let mut summary = summarize_pool(phase, &[], 0, 0);
        summary.population = hits.len() as u32;
        summary.unscored = hits.len() as u32;
        summary.complete = hits.is_empty();
        self.pools.push(summary);
    }

    pub(crate) fn finish(self, hits: &[FusionHit]) -> CeObservations {
        let per_hit = hits
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                let in_final = self.final_members.contains(&hit.key());
                let score = in_final.then(|| self.scores.get(&hit.key())).flatten();
                let status = if self.depth == 0 {
                    CeScoreStatus::Disabled
                } else if !in_final {
                    CeScoreStatus::OutOfPool
                } else {
                    score.map_or(CeScoreStatus::ModelUnavailable, |score| score.status)
                };
                CeHitObservation {
                    result_index: index as u32,
                    record_id: hit.id.to_prefixed(),
                    record_version: match hit.key() {
                        RecordKey::CanonicalNode(cursor) => format!("node:{cursor}"),
                        RecordKey::CanonicalEdge(cursor) => format!("edge:{cursor}"),
                        RecordKey::OwnerlessNodeFts(rowid) => format!("ownerless_node_fts:{rowid}"),
                    },
                    entity_class: match hit.key() {
                        RecordKey::CanonicalNode(_) => "node",
                        RecordKey::CanonicalEdge(_) => "edge",
                        RecordKey::OwnerlessNodeFts(_) => "ownerless_node_fts",
                    }
                    .into(),
                    raw_logit: score.and_then(|score| score.raw_logit),
                    ce_score: score.map(|score| score.ce_score),
                    status,
                    winner_span: score.and_then(|score| score.winner_span.clone()),
                }
            })
            .collect();
        CeObservations {
            schema_version: 1,
            policy_id: if self.windows.is_some() { "uniform_original_utf8_v1" } else { "head_v1" }
                .into(),
            rerank_enabled: self.depth > 0,
            per_hit,
            complete: self.depth > 0
                && !self.pools.is_empty()
                && self.pools.iter().all(|pool| pool.complete),
            pools: self.pools,
            unique_pairs_attempted: self.unique_pairs,
            scorer_batch_calls: self.batch_calls,
            scorer_pair_calls: self.pair_calls,
            reserved_pairs: self.reserved_pairs,
        }
    }
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
pub(super) fn rerank_observed_with_scorer<S: CeScorer + ?Sized>(
    scorer: &S,
    query: &str,
    hits: &[FusionHit],
    alpha: f64,
    pool_n: usize,
    phase: CePhase,
    context: &mut CeQueryContext,
) -> Result<Vec<FusionHit>, CeObservationError> {
    let n = pool_n.min(hits.len());
    let top = &hits[..n];
    context.membership(phase, top);
    let missing: Vec<&FusionHit> =
        top.iter().filter(|hit| !context.scores.contains_key(&hit.key())).collect();
    let cached = n - missing.len();
    let mut attempted = 0;
    if !missing.is_empty() {
        let scores = if let Some(windows) = context.windows.clone() {
            let (scores, pairs) =
                score_window_candidates(scorer, query, &missing, &windows, context)?;
            attempted = pairs;
            scores
        } else {
            let bodies: Vec<&str> = missing.iter().map(|hit| hit.body.as_str()).collect();
            attempted = bodies.len() as u32;
            context.unique_pairs += attempted;
            context.batch_calls += 1;
            // API calls may contain multiple provider chunks; these are not model forwards.
            let mut pair_calls = 0;
            let scores = score_pool_observed_counted(scorer, query, &bodies, &mut pair_calls)?;
            context.pair_calls += pair_calls;
            scores
        };
        for (hit, score) in missing.into_iter().zip(scores) {
            context.scores.insert(hit.key(), score);
        }
    }
    let scores: Vec<CePairScore> =
        top.iter().map(|hit| context.scores[&hit.key()].clone()).collect();
    context.pools.push(summarize_pool(phase, &scores, attempted, cached as u32));
    let norms: Vec<f64> = scores.iter().map(|score| score.ce_score).collect();
    Ok(blend_ce_norms(
        hits,
        &norms,
        if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 0.3 },
        pool_n,
    ))
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
fn score_window_candidates<S: CeScorer + ?Sized>(
    scorer: &S,
    query: &str,
    missing: &[&FusionHit],
    windows: &CeWindowOptions,
    context: &mut CeQueryContext,
) -> Result<(Vec<CePairScore>, u32), CeObservationError> {
    let bodies: Vec<&str> = missing.iter().map(|hit| hit.body.as_str()).collect();
    score_window_bodies(scorer, query, &bodies, windows, context)
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
pub(super) fn score_window_bodies<S: CeScorer + ?Sized>(
    scorer: &S,
    query: &str,
    bodies: &[&str],
    windows: &CeWindowOptions,
    context: &mut CeQueryContext,
) -> Result<(Vec<CePairScore>, u32), CeObservationError> {
    windows
        .validate()
        .map_err(|_| CeObservationError::Request("invalid CE window bounds".into()))?;
    if query.len() > 4096 || bodies.iter().any(|body| body.len() > 65_536) {
        return Err(CeObservationError::Request("CE window query/body byte bound exceeded".into()));
    }
    if context.pre_reserved.is_some_and(|pairs| pairs > windows.max_total_pairs) {
        return Err(CeObservationError::Request(
            "CE window phase reservation exceeds max_total_pairs".into(),
        ));
    }
    let plans: Vec<Vec<(u32, u32)>> = bodies
        .iter()
        .map(|body| {
            let mut spans = scorer.window_spans(query, body, windows.max_windows)?;
            if spans.is_empty() || spans.len() > windows.max_windows as usize {
                return Err(CeObservationError::InvalidOutput);
            }
            spans.sort_unstable();
            spans.dedup();
            if spans.iter().any(|&(start, end)| {
                start > end
                    || end as usize > body.len()
                    || !body.is_char_boundary(start as usize)
                    || !body.is_char_boundary(end as usize)
            }) {
                return Err(CeObservationError::InvalidOutput);
            }
            Ok(spans)
        })
        .collect::<Result<_, _>>()?;
    let attempted = plans
        .iter()
        .try_fold(0u32, |total, spans| total.checked_add(spans.len() as u32))
        .ok_or_else(|| CeObservationError::Request("CE pair count overflow".into()))?;
    let total = context
        .unique_pairs
        .checked_add(attempted)
        .ok_or_else(|| CeObservationError::Request("CE pair count overflow".into()))?;
    let reservation = context.pre_reserved.unwrap_or(total);
    if total > windows.max_total_pairs
        || reservation > windows.max_total_pairs
        || total > reservation
    {
        return Err(CeObservationError::Request("CE window pairs exceed max_total_pairs".into()));
    }
    context.reserved_pairs = reservation;
    let mut passages: Vec<&str> = Vec::with_capacity(attempted as usize);
    for (body, spans) in bodies.iter().zip(&plans) {
        for &(start, end) in spans {
            passages.push(&body[start as usize..end as usize]);
        }
    }
    context.unique_pairs = total;
    context.batch_calls += 1;
    let logits = match scorer.score_pairs(query, &passages) {
        Ok(logits) => {
            if logits.len() != passages.len() || logits.iter().any(|score| !score.is_finite()) {
                return Err(CeObservationError::InvalidOutput);
            }
            logits
        }
        Err(Some(error)) => return Err(CeObservationError::Reranker(error)),
        Err(None) => {
            if let Some(error) = scorer.forced_cuda_runtime_error() {
                return Err(CeObservationError::Reranker(error));
            }
            // Retrying would spend unreserved inference pairs. No partial winner survives.
            return Ok((vec![CePairScore::failed(); bodies.len()], attempted));
        }
    };
    let mut offset = 0;
    let scores = bodies
        .iter()
        .zip(plans)
        .map(|(body, spans)| {
            let mut winner = 0;
            for index in 1..spans.len() {
                if logits[offset + index] > logits[offset + winner] {
                    winner = index;
                }
            }
            let mut score = CePairScore::measured(f64::from(logits[offset + winner]));
            offset += spans.len();
            score.winner_span = Some(CeWinnerSpan {
                start_byte: spans[winner].0,
                end_byte: spans[winner].1,
                body_sha256: crate::identity::hex_encode(&Sha256::digest(body.as_bytes())),
            });
            score
        })
        .collect();
    Ok((scores, attempted))
}

pub(crate) fn try_rerank_observed(
    query: &str,
    hits: Vec<FusionHit>,
    depth: usize,
    alpha: f64,
    pool_n: usize,
    phase: CePhase,
    context: &mut CeQueryContext,
) -> Result<Vec<FusionHit>, EngineError> {
    context.validate_admission(query, &hits, pool_n)?;
    if depth == 0 || hits.is_empty() || pool_n == 0 {
        return Ok(hits);
    }
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(scorer) = test_ce_scorers().lock().ok().and_then(|map| map.get(query).cloned()) {
        return rerank_observed_with_scorer(
            &ClosureCeScorer(scorer),
            query,
            &hits,
            alpha,
            pool_n,
            phase,
            context,
        )
        .map_err(observed_error);
    }
    #[cfg(feature = "default-reranker")]
    {
        let scored = fathomdb_embedder::module_models::with_reranker(|model| {
            Ok(rerank_observed_with_scorer(model, query, &hits, alpha, pool_n, phase, context))
        })
        .map_err(EngineError::from)?;
        if let Some(scored) = scored {
            return scored.map_err(observed_error);
        }
    }
    #[cfg(not(feature = "default-reranker"))]
    let _ = (query, alpha);
    context.unavailable(phase, &hits[..pool_n.min(hits.len())]);
    Ok(hits)
}

#[cfg(any(feature = "default-reranker", test, feature = "test-hooks"))]
pub(super) fn observed_error(error: CeObservationError) -> EngineError {
    match error {
        CeObservationError::InvalidOutput => {
            EngineError::write_validation(Some("ce_output"), "invalid_output")
        }
        CeObservationError::Request(msg) => EngineError::InvalidArgument { msg },
        CeObservationError::Reranker(error) => EngineError::from(error),
    }
}
