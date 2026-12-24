//! Package-root operations that need no open engine: passage reranking,
//! CLS-pooled batch embedding, the context pack, search hints and snippet
//! selection.

use crate::error::{Error, ErrorKind, Result};
use crate::guard;
use crate::options::RerankOptions;
use crate::{Hint, SearchFacts, SnippetOptions, SnippetV1};
use fathomdb_engine::{ContextItem, ContextPack, ContextPart, ContextPolicy, SearchHit};

/// One caller-supplied passage for [`rerank`].
#[derive(Clone, Debug, PartialEq)]
pub struct RerankPassage {
    pub id: u64,
    pub body: String,
    /// The caller's first-stage score; must be finite.
    pub score: f64,
}

/// One reranked passage. `ce_score` is `None` on the identity path.
#[derive(Clone, Debug, PartialEq)]
pub struct RerankResult {
    pub id: u64,
    pub score: f64,
    pub ce_score: Option<f64>,
}

/// Rerank caller passages with the engine's cross-encoder blend.
///
/// `rerank_depth == 0`, empty input, or a build without `default-reranker`
/// returns the passages in input order (identity path).
///
/// # Errors
/// `InvalidArgument` for a non-finite `alpha`; `WriteValidation` for a
/// non-finite score or an embedded NUL; `RerankerDevicePolicy` when the
/// reranker device policy cannot be honored; a CUDA pool kind
/// (`CudaPoolExhausted`, `CudaContextLost`, `CudaPrivateBuildRefused`, with
/// [`Error::cuda_details`]) when the cross-encoder fails with one.
pub fn rerank(
    query: &str,
    passages: &[RerankPassage],
    rerank_depth: usize,
    options: RerankOptions,
) -> Result<Vec<RerankResult>> {
    let alpha = guard::alpha(options.alpha)?;
    guard::text(query)?;
    let mut tuples = Vec::with_capacity(passages.len());
    for passage in passages {
        guard::text(&passage.body)?;
        if !passage.score.is_finite() {
            return Err(Error::sdk(ErrorKind::WriteValidation, "passage score must be finite"));
        }
        tuples.push((passage.id, passage.body.clone(), passage.score));
    }
    let pool_n = options.pool_n.unwrap_or(rerank_depth);
    let reranked = fathomdb_engine::rerank_passages(query, tuples, rerank_depth, alpha, pool_n)
        .map_err(rerank_error)?;
    Ok(reranked
        .into_iter()
        .map(|(id, score, ce_score)| RerankResult { id, score, ce_score })
        .collect())
}

fn rerank_error(error: fathomdb_engine::RerankPassagesError) -> Error {
    match error {
        fathomdb_engine::RerankPassagesError::WriteValidation { .. } => Error::sdk(
            ErrorKind::WriteValidation,
            "write validation error: passages: non_finite_score",
        ),
        fathomdb_engine::RerankPassagesError::Reranker(error) => {
            Error::from(fathomdb_engine::EngineError::from(error))
        }
    }
}

#[cfg_attr(not(feature = "default-embedder"), allow(dead_code))]
fn cls_forward_error(error: fathomdb_embedder_api::EmbedderError) -> Error {
    Error::embedder(&error, "embed_batch_cls")
}

/// Embed `texts` with the pinned default BGE weights using CLS pooling and
/// L2 normalization; one vector per input, in order. Distinct from
/// [`crate::Engine::embed`], which is mean-pooled.
///
/// # Errors
/// `EmbedderNotConfigured` without the `default-embedder` feature (for every
/// input, including empty) or when the weights cannot be loaded; a CUDA pool
/// kind (with [`Error::cuda_details`]) when loading or embedding fails with
/// one; `Embedder` when embedding otherwise fails; `WriteValidation` for an
/// embedded NUL.
pub fn embed_batch_cls(texts: &[&str]) -> Result<Vec<Vec<f32>>> {
    guard::texts(texts)?;
    cls::embed(texts)
}

/// Release module-level CLS and reranker caches after their admitted work ends.
/// Empty/repeated release succeeds without loading models. Engine-owned providers
/// and terminal CUDA generation loss are unaffected; healthy calls may reload.
///
/// # Errors
/// Returns `Overloaded` immediately if inference, loading or release is active;
/// neither cache is cleared on refusal.
pub fn release_models() -> Result<()> {
    fathomdb_embedder::module_models::release_models()
        .map_err(|error| Error::from(fathomdb_engine::EngineError::from(error)))
}

#[cfg(feature = "default-embedder")]
mod cls {

    use fathomdb_embedder::loader::EmbedderLoadError;

    use crate::error::{CudaErrorDetails, Error, ErrorKind, Result};

    /// A CUDA pool kind keeps its typed class; any other load failure means
    /// the default weights are unavailable.
    pub(super) fn load_error(error: EmbedderLoadError) -> Error {
        match error {
            EmbedderLoadError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
                Error::Cuda(CudaErrorDetails::PoolExhausted { ordinal, max_size_bytes, message })
            }
            EmbedderLoadError::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            } => Error::Cuda(CudaErrorDetails::ContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            }),
            EmbedderLoadError::CudaPrivateBuildRefused { ordinal, message } => {
                Error::Cuda(CudaErrorDetails::PrivateBuildRefused { ordinal, message })
            }
            other => Error::sdk(
                ErrorKind::EmbedderNotConfigured,
                format!("default embedder weights unavailable: {other}"),
            ),
        }
    }

    pub(super) fn embed(texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        use fathomdb_embedder::module_models::ModuleEmbeddingError;
        fathomdb_embedder::module_models::embed_batch_cls(texts).map_err(|error| match error {
            ModuleEmbeddingError::Busy => {
                Error::sdk(ErrorKind::Overloaded, "module models are busy")
            }
            ModuleEmbeddingError::Load(error) => load_error(error),
            ModuleEmbeddingError::Forward(error) => super::cls_forward_error(error),
        })
    }
}

#[cfg(not(feature = "default-embedder"))]
mod cls {
    use crate::error::{Error, ErrorKind, Result};

    pub(super) fn embed(_texts: &[&str]) -> Result<Vec<Vec<f32>>> {
        Err(Error::sdk(
            ErrorKind::EmbedderNotConfigured,
            "embed_batch_cls requires the `default-embedder` feature",
        ))
    }
}

#[cfg(test)]
mod tests {
    use fathomdb_embedder::RerankerDevicePolicyError;
    use fathomdb_embedder_api::EmbedderError;
    use fathomdb_engine::RerankPassagesError;

    use super::*;
    use crate::error::CudaErrorDetails;

    #[test]
    fn rerank_failures_keep_their_typed_kinds() {
        let error = rerank_error(RerankPassagesError::Reranker(
            RerankerDevicePolicyError::CudaPoolExhausted {
                ordinal: 0,
                max_size_bytes: 1,
                message: "oom".to_owned(),
            },
        ));
        assert_eq!(error.kind(), ErrorKind::CudaPoolExhausted);
        assert_eq!(
            error.cuda_details(),
            Some(&CudaErrorDetails::PoolExhausted {
                ordinal: 0,
                max_size_bytes: 1,
                message: "oom".to_owned(),
            })
        );
        let error =
            rerank_error(RerankPassagesError::Reranker(RerankerDevicePolicyError::Resolution(
                fathomdb_embedder::RerankerDeviceResolutionError::CudaNotCompiled { ordinal: 0 },
            )));
        assert_eq!(error.kind(), ErrorKind::RerankerDevicePolicy);
        let error =
            rerank_error(RerankPassagesError::WriteValidation { message: "non-finite".into() });
        assert_eq!(error.kind(), ErrorKind::WriteValidation);
        assert!(error.to_string().contains("non_finite_score"));
    }

    #[test]
    fn embed_batch_cls_forward_failures_keep_their_typed_kinds() {
        let error = cls_forward_error(EmbedderError::CudaContextLost {
            recorded_context_id: 1,
            current_context_id: None,
            driver_error: "d".to_owned(),
            operation: "o".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::CudaContextLost);
        let error = cls_forward_error(EmbedderError::CudaPrivateBuildRefused {
            ordinal: 0,
            message: "m".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::CudaPrivateBuildRefused);
        let error = cls_forward_error(EmbedderError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 1,
            message: "m".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::CudaPoolExhausted);
        let error = cls_forward_error(EmbedderError::Failed { message: "boom".to_owned() });
        assert_eq!(error.kind(), ErrorKind::Embedder);
        assert!(error.to_string().contains("boom"));
    }

    #[cfg(feature = "default-embedder")]
    #[test]
    fn embed_batch_cls_load_failures_keep_their_typed_kinds() {
        use fathomdb_embedder::loader::EmbedderLoadError;
        let error = cls::load_error(EmbedderLoadError::CudaPoolExhausted {
            ordinal: 0,
            max_size_bytes: 1,
            message: "m".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::CudaPoolExhausted);
        let error = cls::load_error(EmbedderLoadError::CudaContextLost {
            recorded_context_id: 1,
            current_context_id: None,
            driver_error: "d".to_owned(),
            operation: "o".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::CudaContextLost);
        let error = cls::load_error(EmbedderLoadError::CudaPrivateBuildRefused {
            ordinal: 0,
            message: "m".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::CudaPrivateBuildRefused);
        let error = cls::load_error(EmbedderLoadError::DeviceInitialization {
            message: "no device".to_owned(),
        });
        assert_eq!(error.kind(), ErrorKind::EmbedderNotConfigured);
    }
}

/// Optional item fields for [`context_item_from_hit`]; all default to `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextHitOptions {
    pub group: Option<String>,
    pub position: Option<u64>,
    pub order_key: Option<String>,
    pub header: Option<String>,
}

fn context_pack_error(error: fathomdb_engine::ContextPackError) -> Error {
    Error::invalid_argument(error.message())
}

/// Render ranked `hits` (and, with group expansion, `context`) into prompt
/// context within `policy`'s character budget, with per-item provenance.
///
/// # Errors
/// `InvalidArgument`, with a message naming the field, for a zero
/// `budget_chars` or `item_chars`, an empty or repeated id, a grouped
/// `context` item without `position` while `expand_groups` is on, or a
/// `full_ids` entry that is empty, repeated or matches no item in `hits` or
/// `context` (named `policy.full_ids[i]`, checked after the other rules).
pub fn pack_context(
    hits: &[ContextItem],
    policy: &ContextPolicy,
    context: &[ContextItem],
) -> Result<ContextPack> {
    fathomdb_engine::pack_context(hits, policy, context).map_err(context_pack_error)
}

/// Encode parts as an opt-in role-tagged round body.
///
/// # Errors
/// `InvalidArgument` for an empty part list, a role outside `user`,
/// `assistant`, `system`, `tool` or `None`, or a part text containing U+001E
/// or a role code.
pub fn encode_round_body(parts: &[ContextPart]) -> Result<String> {
    fathomdb_engine::encode_round_body(parts).map_err(context_pack_error)
}

/// Decode a body into parts; an untagged body is one part with role `None`.
///
/// # Errors
/// `InvalidArgument` for a body that starts with U+001E but does not decode.
pub fn decode_round_body(body: &str) -> Result<Vec<ContextPart>> {
    fathomdb_engine::decode_round_body(body).map_err(context_pack_error)
}

/// Build a [`ContextItem`] from a search hit: the id is the hit's prefixed id
/// and the parts are `decode_round_body(hit.body)`.
///
/// # Errors
/// `InvalidArgument` when the hit body starts with U+001E but does not decode.
pub fn context_item_from_hit(hit: &SearchHit, options: ContextHitOptions) -> Result<ContextItem> {
    Ok(ContextItem {
        id: hit.id.to_prefixed(),
        parts: decode_round_body(&hit.body)?,
        group: options.group,
        position: options.position,
        order_key: options.order_key,
        header: options.header,
    })
}

/// Append the engine-subset hints for one search page to `out`
/// (ADR-0.8.29-agent-hints-sidecar): at most one per reason, in the order
/// `degraded`, `no_results`, `more_results`.
///
/// - `degraded` when `facts.degradations` is non-empty, naming its first
///   entry.
/// - `no_results` when `facts.returned` is zero, with `mode: Hybrid` only for
///   a text-mode search with `hybrid_available`.
/// - `more_results` when the page reached its limit and the limit is below
///   [`crate::HINT_LIMIT_CAP`], suggesting the smaller of twice the limit and
///   the cap.
///
/// Reads nothing but `facts`; never panics.
pub fn search_hints(facts: &SearchFacts<'_>, out: &mut Vec<Hint>) {
    fathomdb_engine::search_hints(facts, out);
}

/// Select the EP-17 match-centred snippet for `body` from its match `spans`
/// (byte ranges `[start, end)`) under `options`; the selector the engine
/// runs, for re-running selection under another budget.
///
/// Empty spans, spans past the end of the body and spans off `char`
/// boundaries are ignored; options outside their documented ranges are
/// clamped ([`SnippetOptions::validate`] is the rejecting check). Pure: the
/// result depends only on the arguments and the build's Unicode tables.
#[must_use]
pub fn snippet_for(body: &str, spans: &[(u32, u32)], options: &SnippetOptions) -> SnippetV1 {
    fathomdb_engine::snippet_for(body, spans, options)
}

/// Render exact previously resolved source selections under a full UTF-8 byte budget.
/// Order and duplicate arity survive; oversized spans are omitted, never clipped.
/// This pure helper cannot authenticate references or detect subsequent revocation.
///
/// # Errors
/// `InvalidArgument` for inconsistent source bytes or fixed input/output admission.
pub fn pack_evidence(
    inputs: &[crate::EvidencePackInput],
    options: &crate::EvidencePackOptions,
) -> Result<crate::EvidencePack> {
    fathomdb_engine::pack_evidence(inputs, options).map_err(Error::from)
}

/// Map a measured CE winner only when its artifact body equals resolved evidence bytes.
/// Returns an explicit unmappable reason without substituting another source span.
/// This structural join does not authenticate caller-created values.
///
/// # Errors
/// `InvalidArgument` for malformed or oversized input; mapping mismatches are outcomes.
pub fn map_ce_winner_to_evidence(
    hit: &SearchHit,
    observation: &crate::CeHitObservation,
    sidecar: &crate::EvidenceSidecarEntryV1,
    resolved: &crate::ResolvedEvidenceV1,
) -> Result<crate::CeEvidenceMapping> {
    fathomdb_engine::map_ce_winner_to_evidence(hit, observation, sidecar, resolved)
        .map_err(Error::from)
}
