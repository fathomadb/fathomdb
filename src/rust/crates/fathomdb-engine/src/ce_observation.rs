//! Opt-in cross-encoder observations from the query's actual scoring path.

use serde::{Deserialize, Serialize};

/// Bounded best-window request; both limits are checked before CE work starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CeWindowOptions {
    /// Maximum sampled windows for any one candidate (`1..=4`).
    pub max_windows: u32,
    /// Maximum distinct query/passage pairs across all CE phases (`1..=160`).
    pub max_total_pairs: u32,
}

impl CeWindowOptions {
    /// Validate the fixed first-release work envelope without loading a model.
    pub fn validate(&self) -> Result<(), crate::EngineError> {
        if !(1..=4).contains(&self.max_windows) || !(1..=160).contains(&self.max_total_pairs) {
            return Err(crate::EngineError::InvalidArgument {
                msg: "ce_windows requires max_windows in 1..=4 and max_total_pairs in 1..=160"
                    .into(),
            });
        }
        Ok(())
    }
}

/// Optional CE work/observation controls; the default preserves the head scorer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CeSearchOptions {
    /// Request actual raw scores and full scored-pool statistics.
    pub observations: bool,
    /// Request bounded sampled-window scoring, which also returns observations.
    pub windows: Option<CeWindowOptions>,
}

impl CeSearchOptions {
    /// Whether this request needs CE observation machinery.
    #[must_use]
    pub fn is_requested(&self) -> bool {
        self.observations || self.windows.is_some()
    }

    /// Refuse opt-in query bytes before query compilation, embedding or model work.
    pub fn validate_query(&self, query: &str) -> Result<(), crate::EngineError> {
        if self.windows.is_some() && query.len() > 4096 {
            return Err(crate::EngineError::InvalidArgument {
                msg: "CE window query exceeds 4096 UTF-8 bytes".into(),
            });
        }
        Ok(())
    }

    /// Refuse invalid window controls before candidate collection or inference.
    pub fn validate(&self, rerank_depth: usize) -> Result<(), crate::EngineError> {
        if let Some(windows) = &self.windows {
            windows.validate()?;
            if rerank_depth == 0 {
                return Err(crate::EngineError::InvalidArgument {
                    msg: "ce_windows requires rerank_depth greater than zero".into(),
                });
            }
        }
        Ok(())
    }
}

/// Provenance of a returned candidate's CE score; synthetic fallback is explicit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CeScoreStatus {
    /// A finite raw logit was returned by the scorer.
    Measured,
    /// An ordinary inference failure retained the legacy neutral ranking score.
    FailedFallback,
    /// The CE runtime was not available for the admitted pool.
    ModelUnavailable,
    /// Reranking was disabled for this query.
    Disabled,
    /// This candidate was outside the final admitted CE pool.
    OutOfPool,
}

/// One separately identifiable scoring population in the query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CePhase {
    /// CE-ranked seeds used by graph expansion.
    GraphSeed,
    /// The final scored pool before the result page is truncated.
    Final,
}

/// Original UTF-8 bytes of the winning sampled passage, never vector-head coverage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CeWinnerSpan {
    /// Inclusive original-body byte coordinate.
    pub start_byte: u32,
    /// Exclusive original-body byte coordinate.
    pub end_byte: u32,
    /// SHA-256 of the exact original body scored under this query snapshot.
    pub body_sha256: String,
}

/// CE evidence parallel to one returned hit; result position disambiguates duplicates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CeHitObservation {
    /// Position in the returned search result.
    pub result_index: u32,
    /// Existing public prefixed hit identity.
    pub record_id: String,
    /// Opaque store/snapshot-local version locator; not global revision/provenance.
    pub record_version: String,
    /// Physical entity class (`node`, `edge` or `ownerless_node_fts`).
    pub entity_class: String,
    /// Actual scorer logit, absent for failures and unscored candidates.
    pub raw_logit: Option<f64>,
    /// Existing normalized CE surface, absent outside the final scored pool.
    pub ce_score: Option<f64>,
    /// Whether this value was measured, unavailable, disabled or a fallback.
    pub status: CeScoreStatus,
    /// Present only after all required sampled windows were successfully scored.
    pub winner_span: Option<CeWinnerSpan>,
}

/// Full admitted pool statistics, including candidates absent from the returned page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CePoolSummary {
    /// Seed or final ranking phase.
    pub phase: CePhase,
    /// Number of admitted candidate records before result truncation.
    pub population: u32,
    /// New unique candidate/window pairs attempted in this phase.
    pub attempted: u32,
    /// Population entries with a finite measured raw score (including cache reuse).
    pub measured: u32,
    /// Population entries retaining ordinary-failure fallback scores.
    pub failed: u32,
    /// Population entries for which no model score was available.
    pub unscored: u32,
    /// Population entries reused from the query cache.
    pub cache_hits: u32,
    /// Minimum measured finite logit, absent when none were measured.
    pub raw_min: Option<f64>,
    /// Maximum measured finite logit, absent when none were measured.
    pub raw_max: Option<f64>,
    /// Mean over measured finite logits only, absent when none were measured.
    pub raw_mean: Option<f64>,
    /// All admitted entries were successfully measured.
    pub complete: bool,
}

/// Opt-in query receipt, never a global ranking or model-provenance guarantee.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CeObservations {
    /// Receipt schema version, currently one.
    pub schema_version: u32,
    /// Fixed scoring policy identifier.
    pub policy_id: String,
    /// Whether rerank_depth requested CE scoring.
    pub rerank_enabled: bool,
    /// Per-returned-hit values in exactly the result order.
    pub per_hit: Vec<CeHitObservation>,
    /// Full per-phase populations, sampled before returning the result page.
    pub pools: Vec<CePoolSummary>,
    /// New unique candidate/window pairs attempted across the whole query.
    pub unique_pairs_attempted: u32,
    /// Calls to the scorer's batch API; not an inferred model-forward count.
    pub scorer_batch_calls: u32,
    /// Per-pair scorer API calls after ordinary head-only batch failure.
    pub scorer_pair_calls: u32,
    /// Total admitted window-pair reservation upper bound.
    pub reserved_pairs: u32,
    /// Every requested population was fully measured; false when CE was disabled.
    pub complete: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn ce_window_options_closed_codec_preserves_every_valid_budget() {
        proptest::test_runner::TestRunner::default().run(
            &(1u32..=4, 1u32..=160, any::<bool>()),
            |(max_windows, max_total_pairs, observations)| {
                let request = CeSearchOptions { observations, windows: Some(CeWindowOptions { max_windows, max_total_pairs }) };
                let encoded = serde_json::to_string(&request).unwrap();
                let decoded: CeSearchOptions = serde_json::from_str(&encoded).unwrap();
                prop_assert_eq!(decoded, request);
                let unknown = format!("{{\"max_windows\":{max_windows},\"max_total_pairs\":{max_total_pairs},\"stride\":1}}");
                prop_assert!(serde_json::from_str::<CeWindowOptions>(&unknown).is_err());
                Ok(())
            },
        ).unwrap();
    }
}
