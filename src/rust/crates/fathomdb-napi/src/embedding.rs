use super::*;

// ===== CLS batch embedder =============================================

/// Embed a batch with the pinned default BGE-small model using CLS pooling.
///
/// This is the TypeScript peer of Python's module-level `embed_batch_cls`.
/// It is deliberately distinct from [`Engine::embed`], which uses the
/// engine's Mean-pooling read path. Work runs on a blocking worker so the Node
/// event loop remains available while model loading or the forward pass runs.
#[napi(js_name = "embedBatchCls", ts_return_type = "Promise<Array<Array<number>>>")]
pub fn embed_batch_cls(env: Env, texts: Vec<String>) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    for text in &texts {
        validate_ffi_string_napi(text)?;
    }
    spawn_napi_future(env, async move { embed_batch_cls_impl(texts).await })
}

/// One caller-supplied passage accepted by standalone reranking.
#[napi(object)]
pub struct RerankPassageInput {
    pub id: i64,
    pub body: String,
    pub score: f64,
}

/// One standalone reranking result in final order.
#[napi(object)]
pub struct RerankResult {
    pub id: i64,
    pub score: f64,
    pub ce_score: Option<f64>,
}

/// Rerank an arbitrary caller-supplied passage pool with the engine CE helper.
///
/// `rerank_depth == 0` or an empty input is a model-free identity path. Builds
/// without the default reranker retain that identity behavior for every depth.
#[napi(js_name = "rerank", ts_return_type = "Promise<Array<RerankResult>>")]
pub fn rerank(
    env: Env,
    query: String,
    passages: Vec<RerankPassageInput>,
    rerank_depth: u32,
    alpha: Option<f64>,
    pool_n: Option<u32>,
) -> Result<JsObject> {
    subscriber::reject_reentry()?;
    validate_ffi_string_napi(&query)?;
    if !alpha.unwrap_or(0.3).is_finite() {
        return Err(write_validation_napi_err(Some("alpha"), "non_finite"));
    }
    let mut tuples = Vec::with_capacity(passages.len());
    for passage in passages {
        if passage.id < 0 {
            return Err(write_validation_napi_err(Some("passages"), "negative_id"));
        }
        validate_ffi_string_napi(&passage.body)?;
        if !passage.score.is_finite() {
            return Err(write_validation_napi_err(Some("passages"), "non_finite_score"));
        }
        tuples.push((passage.id as u64, passage.body, passage.score));
    }
    let depth = rerank_depth as usize;
    let alpha = alpha.unwrap_or(0.3);
    let pool_n = pool_n.map(|value| value as usize).unwrap_or(depth);
    spawn_napi_future::<Vec<RerankResult>, _>(env, async move {
        let joined = tokio::task::spawn_blocking(move || {
            catch_unwind(AssertUnwindSafe(|| {
                rust_rerank_passages(&query, tuples, depth, alpha, pool_n)
            }))
        })
        .await;
        match joined {
            Ok(Ok(Ok(values))) => values
                .into_iter()
                .map(|(id, score, ce_score)| {
                    let id = i64::try_from(id).map_err(|_| {
                        write_validation_napi_err(Some("passages"), "id_out_of_range")
                    })?;
                    Ok(RerankResult { id, score, ce_score })
                })
                .collect(),
            Ok(Ok(Err(error))) => Err(rerank_passages_error_to_napi(error)),
            Ok(Err(_panic)) => Err(panic_error()),
            Err(join_error) => Err(typed_error(
                CODE_PANIC,
                format!("spawn_blocking join error: {join_error}"),
                JsonValue::Null,
            )),
        }
    })
}

/// A standalone rerank refusal: invalid input is `FDB_WRITE_VALIDATION`; a
/// reranker refusal keeps its typed class (a CUDA pool kind or
/// `FDB_RERANKER_DEVICE_POLICY`).
pub(crate) fn rerank_passages_error_to_napi(error: fathomdb_engine::RerankPassagesError) -> Error {
    match error {
        fathomdb_engine::RerankPassagesError::WriteValidation { .. } => {
            write_validation_napi_err(Some("score"), "non_finite")
        }
        fathomdb_engine::RerankPassagesError::Reranker(error) => {
            reranker_device_policy_error_to_napi(error)
        }
    }
}

/// A CLS forward failure: a CUDA pool kind keeps its typed class.
#[cfg_attr(not(feature = "default-embedder"), allow(dead_code))]
pub(crate) fn cls_forward_error_to_napi(error: fathomdb_embedder_api::EmbedderError) -> Error {
    embedder_api_error_to_napi(error, "embed_batch_cls")
}

/// A CLS model-load failure: a CUDA pool kind keeps its typed class; any
/// other failure means the default weights are unavailable.
#[cfg(feature = "default-embedder")]
pub(crate) fn cls_load_error_to_napi(error: fathomdb_embedder::loader::EmbedderLoadError) -> Error {
    use fathomdb_embedder::loader::EmbedderLoadError;
    match error {
        EmbedderLoadError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
            cuda_pool_exhausted_to_napi(ordinal, max_size_bytes, message)
        }
        EmbedderLoadError::CudaContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        } => cuda_context_lost_to_napi(
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        ),
        EmbedderLoadError::CudaPrivateBuildRefused { ordinal, message } => {
            cuda_private_build_refused_to_napi(ordinal, message)
        }
        other => typed_error(
            CODE_EMBEDDER_NOT_CONFIGURED,
            format!("default embedder weights unavailable: {other}"),
            JsonValue::Null,
        ),
    }
}

#[cfg(feature = "default-embedder")]
pub(crate) async fn embed_batch_cls_impl(texts: Vec<String>) -> Result<Vec<Vec<f64>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let join_result = tokio::task::spawn_blocking(move || {
        catch_unwind(AssertUnwindSafe(|| {
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            fathomdb_embedder::module_models::embed_batch_cls(&refs).map_err(|error| {
                use fathomdb_embedder::module_models::ModuleEmbeddingError;
                match error {
                    ModuleEmbeddingError::Busy => {
                        typed_error(CODE_OVERLOADED, "module models are busy", JsonValue::Null)
                    }
                    ModuleEmbeddingError::Load(error) => cls_load_error_to_napi(error),
                    ModuleEmbeddingError::Forward(error) => cls_forward_error_to_napi(error),
                }
            })
        }))
    })
    .await;
    match join_result {
        Ok(Ok(Ok(vectors))) => Ok(vectors
            .into_iter()
            .map(|vector| vector.into_iter().map(f64::from).collect())
            .collect()),
        Ok(Ok(Err(err))) => Err(err),
        Ok(Err(_panic)) => Err(panic_error()),
        Err(join_err) => Err(typed_error(
            CODE_PANIC,
            format!("spawn_blocking join error: {join_err}"),
            JsonValue::Null,
        )),
    }
}

#[cfg(not(feature = "default-embedder"))]
pub(crate) async fn embed_batch_cls_impl(_texts: Vec<String>) -> Result<Vec<Vec<f64>>> {
    Err(typed_error(
        CODE_EMBEDDER_NOT_CONFIGURED,
        "embedBatchCls requires a build with the `default-embedder` feature",
        JsonValue::Null,
    ))
}

/// Release module CLS and reranker caches on a blocking worker. Returns
/// FDB_OVERLOADED without clearing either cache during admitted model work or
/// teardown. Empty/repeated release is model-free; engine providers and terminal
/// CUDA generation loss are unaffected.
#[napi(js_name = "releaseModels", ts_return_type = "Promise<void>")]
pub fn release_models(env: Env) -> Result<JsObject> {
    spawn_napi_future(env, async move {
        match tokio::task::spawn_blocking(|| {
            catch_unwind(AssertUnwindSafe(fathomdb_embedder::module_models::release_models))
        })
        .await
        {
            Ok(Ok(result)) => result.map_err(reranker_device_policy_error_to_napi),
            Ok(Err(_)) => Err(panic_error()),
            Err(error) => Err(typed_error(
                CODE_PANIC,
                format!("spawn_blocking join error: {error}"),
                JsonValue::Null,
            )),
        }
    })
}
