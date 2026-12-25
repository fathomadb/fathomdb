//! **FathomDB embedder** — the built-in embedder implementations behind the
//! `fathomdb-embedder-api` trait.
//!
//! An internal workspace crate. **To use FathomDB, depend on the `fathomdb`
//! facade crate** and opt into the default embedder at open; you do not need to
//! name this crate. Low-level implementations and constructors remain available
//! for standalone use, tests and offline evaluation. Custom provider attachment
//! to a production engine is not supported before 1.x.
//!
//! The default embedder is `bge-small-en-v1.5` (384-dim) running on a pure-Rust
//! `candle-transformers` BERT in process: no Python, no sidecar. It is gated
//! behind the `default-embedder` cargo feature so a consumer who never uses it
//! pays neither the dependency nor the binary-size cost, and it is **opt-in per
//! engine** at open — a fresh engine has no embedder configured.
//!
//! On first use the loader downloads and sha256-verifies the weights into the
//! platform cache; that is the crate's only network access, and it happens only
//! when the feature is on and the embedder is opted into.

#[doc(hidden)]
pub mod module_models;
#[doc(hidden)]
pub use module_models::{
    model_runtime_snapshot, tegra_pool_bytes, ModuleModelDevice, ModuleModelRuntimeSnapshot,
};

use std::path::PathBuf;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};

#[cfg(any(test, feature = "cuda-pool-observer"))]
mod cuda_pool_observation;
#[cfg(feature = "cuda-pool-observer")]
#[doc(hidden)]
pub use cuda_pool_observation::{
    observe_cuda_pool_for_qualification, CudaPoolObservation, CudaPoolObservationError,
};
#[cfg(any(
    test,
    feature = "default-embedder",
    feature = "default-reranker",
    feature = "onnx-embedder"
))]
mod bert_pretruncate;
#[cfg(feature = "default-reranker")]
mod ce_windows;
#[cfg(feature = "default-reranker")]
pub use ce_windows::WindowPreparationError as RerankerWindowError;
#[cfg(any(feature = "default-embedder", feature = "onnx-embedder"))]
mod bge_tokenizer;
#[cfg(any(feature = "embed-cuda", feature = "rerank-cuda"))]
mod cuda_lifetime;
#[cfg(any(feature = "default-embedder", feature = "default-reranker"))]
mod cuda_operation;
mod cuda_pool_policy;
pub use cuda_pool_policy::{
    CudaAllocatorPath, CudaAllocatorReason, CudaAllocatorReport, CudaPoolFailure, CudaPoolRequest,
    CudaPoolSettingConflict, CudaPoolSettingValue, ModuleLoadInit, PoolMode, PoolSettingSource,
    ReleaseThreshold, UnknownPoolMode, CUDA_POOL_MAX_SIZE_MIN,
};
// The process's pool configuration; engine binding support, not SDK surface.
#[doc(hidden)]
pub use cuda_pool_policy::{
    claim_pool_config, fix_pool_config_from_env, parse_pool_max_size_bytes, pool_settings_in_force,
    PoolSettingsInForce,
};
// Driver facts for `doctor cuda-allocator`; binding support, not SDK surface.
#[doc(hidden)]
pub use cuda_pool_policy::{cuda_context_state, CudaPrimaryContextState};
mod cuda_libraries;
pub use cuda_libraries::{CudaLibraryRefusal, CudaLibraryRefusalReason, CudaLibraryReport};
// `doctor cuda-libraries` support; binding support, not SDK surface.
#[cfg(any(feature = "embed-cuda", feature = "rerank-cuda"))]
#[doc(hidden)]
pub use cuda_libraries::cuda_libraries_diagnostic;
#[doc(hidden)]
pub use cuda_libraries::CudaLibrariesDiagnostic;
mod device_policy;
pub use device_policy::{
    diagnose_gpu, parse_compute_capability_floor, resolve_embed_device_policy,
    resolve_embed_device_policy_from_env, CudaDeviceInfo, CudaProbeError, CudaProvider,
    CudaVisibleDevice, DeviceResolution, DeviceResolutionError, DeviceResolutionReason,
    DoctorGpuDiagnosticResult, DoctorGpuStatus, EffectiveEmbedDevice, EmbedDevicePolicy,
    EmbedDevicePolicyError, EmbedDevicePolicyParseError,
};

mod reranker_device_policy;
pub use reranker_device_policy::{
    resolve_reranker_device_policy, resolve_reranker_device_policy_from_env,
    EffectiveRerankerDevice, RerankerDevicePolicy, RerankerDevicePolicyError,
    RerankerDevicePolicyParseError, RerankerDeviceResolution, RerankerDeviceResolutionError,
    RerankerDeviceResolutionReason, ENV_RERANK_DEVICE,
};

// cuInit outcomes, read by the Node addon on aarch64 Linux to initialise the
// driver when it is registered and to explain an out-of-memory cuInit in a
// forced-CUDA refusal. Binding support, not a public SDK surface: hidden and
// unstable (dev/interfaces/rust.md). Its record type is also unit-tested on
// every host.
mod cuda_driver_init;
#[cfg(all(
    target_os = "linux",
    target_arch = "aarch64",
    any(feature = "embed-cuda", feature = "rerank-cuda")
))]
#[doc(hidden)]
pub use cuda_driver_init::{
    cuda_driver_init_seen_by, initialize_cuda_driver, last_cuda_driver_init,
    run_module_load_early_init, CudaDriverInit, CudaInitCaller,
};
#[doc(hidden)]
pub use cuda_driver_init::{
    early_cuda_init_opted_out, early_cuda_init_wanted, recorded_module_load_init,
    ENV_CUDA_EARLY_INIT,
};

// 0.8.23 Slice 80.5 (D-80.5-4) — the Tegra-portable GPU allocation witness.
// Compiled UNCONDITIONALLY: only its driver sampler/allocator and end-to-end
// runner are `embed-cuda`-gated, so the verdict, the typed failures, the floor
// comparison, the UUID normalization and the serialization stay testable on a
// host with no GPU (AC80-18, AC80-20). This is not a public SDK surface; the
// consumer is the release evidence lane.
#[cfg(any(feature = "embed-cuda", test))]
mod gpu_pool_diagnostic;
mod gpu_witness;
mod gpu_witness_measurement;
#[cfg(any(feature = "embed-cuda", test))]
mod gpu_witness_private;
pub use gpu_witness::{
    evaluate_allocation_witness, normalize_cuda_uuid, observe_control_allocation,
    AllocationWitnessInputs, ControlAllocationObservation, GpuAllocationWitness,
    GpuControlAllocator, GpuMemorySample, GpuMemorySampler, GpuWitnessError, GpuWitnessSkip,
    WitnessStage, CUDA_ERROR_INVALID_CONTEXT, DEFAULT_CONTROL_ALLOCATION_BYTES,
    DEFAULT_DELTA_FLOOR_BYTES, MAX_CONTROL_BLOCKS, SOLE_GPU_CONSUMER_PRECONDITION,
    TEGRA_GPU_ALLOCATION_WITNESS_SCHEMA, WITNESS_VECTOR_DIM,
};
#[cfg(feature = "embed-cuda")]
pub use gpu_witness::{
    run_default_embedder_allocation_witness, sample_with_driver_initialized_only,
    AllocationWitnessConfig, CudaDriverControlAllocator, CudaDriverMemorySampler,
};
pub use gpu_witness_measurement::{
    GpuAllocationMeasurement, PRIVATE_POOL_EXCLUSIVITY_PRECONDITION,
};

#[cfg(feature = "default-embedder")]
pub mod loader;

/// Structured event surfaced through `OpenReport.embedder_events`
/// (`dev/design/embedder.md` §7).
///
/// Defined unconditionally at the crate root so the engine can reference
/// it regardless of the `default-embedder` feature; the loader (under
/// `default-embedder`) emits these variants and re-exports the enum for
/// ergonomic in-module use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbedderEvent {
    /// A file was fetched from the network and written to the cache.
    DefaultEmbedderDownload {
        file: String,
        url: String,
        bytes: u64,
        sha256: String,
        cache_path: PathBuf,
        duration_ms: u64,
    },
    /// A file was found in the cache and verified by sha256. No network.
    DefaultEmbedderCacheHit { file: String, sha256: String, cache_path: PathBuf },
    /// EU-5a2 — emitted at the commit that materializes the per-workspace
    /// mean vector into `_fathomdb_embedder_profiles.mean_vec`. `dim`
    /// matches the default embedder identity's dimension; `doc_count` is
    /// the number of pre-pin rows the same transaction's re-quantize
    /// pass updated (per `dev/design/embedder.md` §0.5, §7).
    ///
    /// EU-5a2's only live identity is NoopEmbedder, which does NOT
    /// request mean-centering, so this event is dormant until EU-5b
    /// flips the default identity. Defined now so EU-5b is a no-op
    /// addition to this enum.
    MeanVecPinned { dim: u32, doc_count: u64 },
    /// 0.7.2 PR-2b — emitted after the transaction that REFRESHES an
    /// already-pinned `mean_vec` is durable. `dim` is the embedder
    /// identity dimension; `doc_count` is the number of rows the
    /// re-quantize pass re-centered; `trigger` records what drove the
    /// refresh. As of 0.7.2 PR-2bc the only trigger is the explicit
    /// `doctor recompute-mean` verb (`Manual`); the automatic in-ingest
    /// drift detector was carved out and deferred to 0.8.x. See
    /// `dev/design/embedder.md` §0.3/§0.5 and
    /// `dev/design/embedder-decision.md` §3.4.
    MeanVecRecomputed { dim: u32, doc_count: u64, trigger: MeanRecomputeTrigger },
}

/// 0.7.2 PR-2b — what drove a [`EmbedderEvent::MeanVecRecomputed`].
///
/// As of 0.7.2 PR-2bc the only variant is `Manual` (the explicit
/// `doctor recompute-mean` CLI verb). The `DriftAuto` variant for the
/// automatic in-ingest drift detector was REMOVED when that path was carved
/// out and deferred to 0.8.x (see
/// `dev/plans/prompts/0.8.x-auto-mean-drift-DEFERRED.md`); the enum is kept
/// (rather than collapsed to a unit) so reviving the auto path in 0.8.x is a
/// pure additive re-introduction of a variant + tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeanRecomputeTrigger {
    /// Fired explicitly by the `doctor recompute-mean` CLI verb.
    Manual,
}

impl MeanRecomputeTrigger {
    /// Stable lowercase tag used in machine-readable surfaces (CLI/py/napi).
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            MeanRecomputeTrigger::Manual => "manual",
        }
    }
}

#[cfg(feature = "default-embedder")]
mod candle_bge;
#[cfg(feature = "default-embedder")]
mod nomic;

// 0.8.16 Slice 10 (ADR-0.8.16-onnx-embedder-backend) — cross-vendor ONNX
// Runtime BGE-small embedder. Behind its own NON-default `onnx-embedder`
// feature so the thin default build pulls in zero ONNX code/deps. Retained for
// standalone/offline evaluation; production engine admission cannot attach it.
// Explicit test/evaluation admission can record its resolved session outcome.
#[cfg(feature = "onnx-embedder")]
mod ort_bge;

// 0.8.2 Slice E1: the default cross-encoder reranker (TinyBERT-L-2).
// Lives behind its own `default-reranker` feature so the default build pulls
// in zero ML code. The engine's `default-reranker` feature forwards to this.
#[cfg(feature = "default-reranker")]
mod candle_reranker;

#[cfg(feature = "default-embedder")]
pub use candle_bge::{
    diagnose_default_embedder_gpu_from_env, resolve_cpu_rayon_threads,
    resolve_default_embedder_device_from_env, CandleBgeEmbedder, Pooling, DEFAULT_EMBEDDER_DIM,
    DEFAULT_EMBEDDER_NAME,
};
#[cfg(feature = "tc5-benchmark")]
pub use candle_bge::{ExplicitCandleDevice, Tc5CandleConstruction, Tc5DeviceAttestation};
#[cfg(feature = "tc5-benchmark")]
pub use loader::tc5_local_asset_directory_identity;
/// Retained standalone/evaluation backend; no production engine attachment before 1.x.
#[cfg(feature = "default-embedder")]
pub use nomic::{NomicEmbedder, NOMIC_DIM};

#[cfg(feature = "onnx-embedder")]
pub use ort_bge::{OrtBgeEmbedder, OrtPooling, ORT_BGE_EMBEDDER_DIM, ORT_BGE_EMBEDDER_NAME};

#[cfg(feature = "default-reranker")]
pub use candle_reranker::resolve_default_reranker_device_from_env;
#[cfg(all(feature = "default-reranker", any(test, feature = "loader-test-hooks")))]
pub use candle_reranker::RERANKER_REVISION;
#[cfg(feature = "default-reranker")]
pub use candle_reranker::{CandleTinyBertReranker, RerankerLoadError, DEFAULT_RERANKER_NAME};

/// Return whether the built-in cross-encoder reranker is locally ready without
/// performing network I/O, creating cache directories, or initializing CUDA.
///
/// Always returns `false` when the `default-reranker` feature is not compiled
/// in. When `default-reranker` is enabled, checks the in-process reranker
/// singleton first (`Loaded` -> `true`, memoized `Unavailable` / `DevicePolicy`
/// -> `false`), then verifies the pinned SHA-256 digests of `config.json`,
/// `tokenizer.json`, and `model.safetensors` under `FATHOMDB_RERANKER_CACHE` or
/// `dirs::cache_dir()`.
#[must_use]
pub fn reranker_locally_ready() -> bool {
    #[cfg(feature = "default-reranker")]
    {
        if let Some(ready) = module_models::reranker_singleton_readiness() {
            return ready;
        }
        candle_reranker::weights_cached_and_verified()
    }
    #[cfg(not(feature = "default-reranker"))]
    {
        false
    }
}

/// Deterministic low-level test fixture, not a production engine provider.
#[derive(Clone, Debug)]
pub struct NoopEmbedder {
    identity: EmbedderIdentity,
}

impl Default for NoopEmbedder {
    fn default() -> Self {
        Self { identity: EmbedderIdentity::new("fathomdb-noop", "0.6.0-scaffold", 384) }
    }
}

impl Embedder for NoopEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        self.identity.clone()
    }

    fn embed(&self, _input: &str) -> Result<Vector, EmbedderError> {
        let mut vector = vec![0.0_f32; self.identity.dimension as usize];
        if let Some(first) = vector.first_mut() {
            *first = 1.0;
        }
        Ok(vector)
    }
}

#[cfg(all(test, any(feature = "onnx-embedder", feature = "default-reranker")))]
#[path = "../tests/support/live.rs"]
mod live;
