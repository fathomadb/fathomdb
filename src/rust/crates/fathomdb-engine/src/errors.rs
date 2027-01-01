use super::*;
use fathomdb_schema::MigrationError as SchemaMigrationError;

/// Stable corruption-on-open detail carried by
/// [`EngineOpenError::Corruption`].
///
/// Layout owned by `dev/design/errors.md` § Corruption detail owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CorruptionDetail {
    pub kind: CorruptionKind,
    pub stage: OpenStage,
    pub locator: CorruptionLocator,
    pub recovery_hint: RecoveryHint,
}

/// Open-path corruption category.
///
/// Per `dev/design/errors.md` § Engine.open corruption table, doctor-only
/// finding codes are not represented here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CorruptionKind {
    WalReplayFailure,
    HeaderMalformed,
    SchemaInconsistent,
    EmbedderIdentityDrift,
    ProjectionGenerationDrift,
}

/// `Engine.open` stage at which corruption was detected.
///
/// Per ADR-0.6.0-corruption-open-behavior, `LockAcquisition` is intentionally
/// not a member here; lock contention is surfaced via
/// [`EngineOpenError::DatabaseLocked`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenStage {
    WalReplay,
    HeaderProbe,
    SchemaProbe,
    EmbedderIdentity,
    ProjectionGeneration,
}

/// Locator pointing at the corrupted region of the database file.
///
/// Variant set owned by `dev/design/errors.md` § CorruptionLocator
/// ownership. `OpaqueSqliteError` is the required fallback when SQLite
/// surfaces corruption without a usable structured locator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CorruptionLocator {
    FileOffset { offset: u64 },
    PageId { page: u32 },
    TableRow { table: &'static str, rowid: i64 },
    MigrationStep { from: u32, to: u32 },
    OpaqueSqliteError { sqlite_extended_code: i32 },
}

/// Recovery dispatch surface attached to a corruption detail.
///
/// `code` is the stable dispatch key used by bindings and doctor output;
/// `doc_anchor` points at the documentation section that explains the
/// remediation path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecoveryHint {
    pub code: &'static str,
    pub doc_anchor: &'static str,
}

/// Typed dispatch cause when an open-time vector verification cannot complete.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VectorVerificationFailure {
    /// No provider was configured for the requested verification.
    NotConfigured,
    /// The bounded dispatcher had no admission capacity.
    Saturated,
    /// The request deadline elapsed before provider execution.
    QueuedExpired,
    /// Provider execution exceeded its request deadline.
    StartedTimeout,
    /// The provider returned its original typed failure.
    Provider(RuntimeEmbedderError),
    /// The provider returned an unexpected output shape or dimension.
    InvalidOutput,
    /// The provider panicked; the original string payload is preserved when available.
    Panic { message: String },
    /// Stored verification metadata cannot be interpreted as the committed baseline.
    InvalidState { message: String },
    /// Dispatch was already closing.
    Closing,
    /// The request was cancelled before completion.
    Cancelled,
}

impl VectorVerificationFailure {
    /// Stable machine-readable cause code; provider details remain in the variant.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Saturated => "saturated",
            Self::QueuedExpired => "queued_expired",
            Self::StartedTimeout => "started_timeout",
            Self::Provider(_) => "provider",
            Self::InvalidOutput => "invalid_output",
            Self::Panic { .. } => "panic",
            Self::InvalidState { .. } => "invalid_state",
            Self::Closing => "closing",
            Self::Cancelled => "cancelled",
        }
    }
}

impl Display for VectorVerificationFailure {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider(error) => write!(f, "provider: {error}"),
            Self::Panic { message } => write!(f, "provider panic: {message}"),
            Self::InvalidState { message } => write!(f, "invalid verification state: {message}"),
            other => f.write_str(other.code()),
        }
    }
}

impl Error for VectorVerificationFailure {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Provider(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineOpenError {
    RuntimeConfiguration(RuntimeConfigurationError),
    /// Invalid per-engine settings, distinct from process-wide SQLite setup.
    EngineConfiguration(EngineConfigurationError),
    DatabaseLocked {
        holder_pid: Option<u32>,
    },
    /// Opening with `create_if_missing = false` refused a missing or zero-length path.
    DatabaseNotFound {
        path: PathBuf,
    },
    Corruption(CorruptionDetail),
    IncompatibleSchemaVersion {
        seen: u32,
        supported: u32,
    },
    MigrationError {
        schema_version_before: u32,
        schema_version_current: u32,
        step_id: u32,
    },
    EmbedderIdentityMismatch {
        stored: EmbedderIdentity,
        supplied: EmbedderIdentity,
    },
    EmbedderDimensionMismatch {
        stored: u32,
        supplied: u32,
    },
    /// The numeric compatibility comparison rejected this runtime.
    VectorEquivalenceMismatch {
        reason: String,
    },
    /// Required numeric verification could not complete; no engine is returned.
    /// `probe_ordinal` is zero for whole-baseline preflight failures; the cause
    /// names the affected state, not a claimed successful inference of probe zero.
    VectorVerification {
        probe_ordinal: u32,
        cause: VectorVerificationFailure,
    },
    /// Embedder runtime returned a typed error during `Engine::open`.
    Embedder(RuntimeEmbedderError),
    /// The default embedder's explicit CPU/CUDA policy could not be honored.
    EmbedDevicePolicy(EmbedDevicePolicyError),
    /// The cross-encoder's independent CPU/CUDA policy could not be honored.
    RerankerDevicePolicy(RerankerDevicePolicyError),
    /// The default embedder's private CUDA memory pool on device `ordinal`
    /// reached its cap of `max_size_bytes` while the model was loaded.
    CudaPoolExhausted {
        ordinal: usize,
        max_size_bytes: u64,
        message: String,
    },
    /// The recorded CUDA context (`recorded_context_id`) is gone;
    /// `current_context_id` is `None` when the primary context is inactive.
    /// `driver_error` exposed it during `operation`.
    CudaContextLost {
        recorded_context_id: u64,
        current_context_id: Option<u64>,
        driver_error: String,
        operation: String,
    },
    /// Building another private-pool CUDA context on device `ordinal` failed;
    /// no context on another allocator is built in its place.
    CudaPrivateBuildRefused {
        ordinal: usize,
        message: String,
    },
    Io {
        message: String,
    },
}

fn reranker_category_label(error: &RerankerDevicePolicyError) -> &'static str {
    match error {
        RerankerDevicePolicyError::CudaPoolExhausted { .. } => "capacity",
        RerankerDevicePolicyError::CudaContextLost { .. }
        | RerankerDevicePolicyError::CudaPrivateBuildRefused { .. } => "fatal",
        RerankerDevicePolicyError::ModelBusy
        | RerankerDevicePolicyError::InvalidPolicy(_)
        | RerankerDevicePolicyError::Resolution(_) => "caller",
    }
}

impl EngineOpenError {
    /// Stable lowercase programmatic error category matching `fathomdb_sdk::ErrorCategory`
    /// (`"transient"`, `"caller"`, `"capacity"`, or `"fatal"`, `ADR-0.8.39 #110`).
    #[must_use]
    pub fn category_label(&self) -> &'static str {
        match self {
            Self::CudaPoolExhausted { .. } => "capacity",
            Self::DatabaseLocked { .. } => "transient",
            Self::Embedder(err) => match err {
                RuntimeEmbedderError::CudaPoolExhausted { .. } => "capacity",
                RuntimeEmbedderError::CudaContextLost { .. }
                | RuntimeEmbedderError::CudaPrivateBuildRefused { .. } => "fatal",
                RuntimeEmbedderError::Failed { .. } | RuntimeEmbedderError::Timeout => "fatal",
                _ => "fatal",
            },
            Self::RerankerDevicePolicy(err) => reranker_category_label(err),
            Self::RuntimeConfiguration(_)
            | Self::EngineConfiguration(_)
            | Self::DatabaseNotFound { .. }
            | Self::EmbedderIdentityMismatch { .. }
            | Self::EmbedderDimensionMismatch { .. }
            | Self::EmbedDevicePolicy(_) => "caller",
            Self::Corruption(_)
            | Self::IncompatibleSchemaVersion { .. }
            | Self::MigrationError { .. }
            | Self::VectorEquivalenceMismatch { .. }
            | Self::VectorVerification { .. }
            | Self::CudaContextLost { .. }
            | Self::CudaPrivateBuildRefused { .. }
            | Self::Io { .. } => "fatal",
        }
    }

    /// Whether retrying the open may succeed (`category_label()` is
    /// `"transient"` or `"capacity"`).
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self.category_label(), "transient" | "capacity")
    }
}

impl Display for EngineOpenError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RuntimeConfiguration(error) => error.fmt(f),
            Self::EngineConfiguration(error) => error.fmt(f),
            Self::DatabaseLocked { holder_pid } => match holder_pid {
                Some(pid) => write!(f, "database is locked by process {pid}"),
                None => write!(f, "database is locked by another engine instance"),
            },
            Self::DatabaseNotFound { path } => {
                write!(f, "database not found at {}", path.display())
            }
            Self::Corruption(detail) => {
                write!(
                    f,
                    "engine corruption at {:?} stage: {}",
                    detail.stage, detail.recovery_hint.code
                )
            }
            Self::IncompatibleSchemaVersion { seen, supported } => {
                if (37..41).contains(seen) && *supported >= 41 {
                    write!(
                        f,
                        "database schema version {seen} is incompatible with supported version {supported}; use `fathomdb migrate --backup-dir <dir> <db_path>` to upgrade pre-41 databases"
                    )
                } else if *seen == 41 && *supported >= 42 {
                    write!(
                        f,
                        "database schema version {seen} is incompatible with supported version {supported}; reopen with `migrate = true` (with `migrate_backup_dir`) or run `fathomdb migrate --backup-dir <dir> <db_path>` to upgrade"
                    )
                } else {
                    write!(
                        f,
                        "database schema version {seen} is incompatible with supported version {supported}"
                    )
                }
            }
            Self::MigrationError {
                schema_version_before,
                schema_version_current,
                step_id,
            } => write!(
                f,
                "schema migration failed at step {step_id}; schema version remained between {schema_version_before} and {schema_version_current}"
            ),
            Self::EmbedderIdentityMismatch { stored, supplied } => write!(
                f,
                "embedder identity mismatch: stored {}@{}, supplied {}@{}",
                stored.name, stored.revision, supplied.name, supplied.revision,
            ),
            Self::EmbedderDimensionMismatch { stored, supplied } => write!(
                f,
                "embedder vector dimension mismatch: stored {stored}, supplied {supplied}",
            ),
            Self::VectorEquivalenceMismatch { reason } => write!(f, "vector compatibility mismatch: {reason}"),
            Self::VectorVerification { probe_ordinal, cause } => write!(f, "vector verification could not complete at probe {probe_ordinal}: {} ({cause:?})", cause.code()),
            Self::Embedder(err) => match err {
                RuntimeEmbedderError::Timeout => write!(f, "embedder timeout during open"),
                RuntimeEmbedderError::Failed { message } => {
                    write!(f, "embedder failure during open: {message}")
                }
                RuntimeEmbedderError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
                    write_pool_exhausted(f, *ordinal, *max_size_bytes, message)
                }
                RuntimeEmbedderError::CudaContextLost {
                    recorded_context_id,
                    current_context_id,
                    driver_error,
                    operation,
                } => write_context_lost(
                    f,
                    *recorded_context_id,
                    *current_context_id,
                    driver_error,
                    operation,
                ),
                RuntimeEmbedderError::CudaPrivateBuildRefused { ordinal, message } => {
                    write_private_build_refused(f, *ordinal, message)
                }
                // `EmbedderError` is `#[non_exhaustive]`; every variant known
                // to this release has an arm above.
                _ => write!(f, "embedder failure during open"),
            },
            Self::EmbedDevicePolicy(error) => error.fmt(f),
            Self::RerankerDevicePolicy(error) => error.fmt(f),
            Self::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
                write_pool_exhausted(f, *ordinal, *max_size_bytes, message)
            }
            Self::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            } => write_context_lost(
                f,
                *recorded_context_id,
                *current_context_id,
                driver_error,
                operation,
            ),
            Self::CudaPrivateBuildRefused { ordinal, message } => {
                write_private_build_refused(f, *ordinal, message)
            }
            Self::Io { message } => write!(f, "database I/O error: {message}"),
        }
    }
}

impl Error for EngineOpenError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::VectorVerification { cause, .. } => Some(cause),
            _ => None,
        }
    }
}

fn write_pool_exhausted(
    f: &mut Formatter<'_>,
    ordinal: usize,
    max_size_bytes: u64,
    message: &str,
) -> std::fmt::Result {
    write!(
        f,
        "the private CUDA memory pool of device {ordinal} reached its cap of \
         {max_size_bytes} bytes: {message}"
    )
}

fn write_context_lost(
    f: &mut Formatter<'_>,
    recorded_context_id: u64,
    current_context_id: Option<u64>,
    driver_error: &str,
    operation: &str,
) -> std::fmt::Result {
    match current_context_id {
        Some(current) => write!(
            f,
            "CUDA context {recorded_context_id} was replaced by context {current} \
             at {operation}: {driver_error}"
        ),
        None => write!(
            f,
            "CUDA context {recorded_context_id} is gone (no current context) \
             at {operation}: {driver_error}"
        ),
    }
}

fn write_private_build_refused(
    f: &mut Formatter<'_>,
    ordinal: usize,
    message: &str,
) -> std::fmt::Result {
    write!(f, "could not build a private-pool CUDA context on device {ordinal}: {message}")
}

/// Maps an embedder failure during `Engine::open`. The three CUDA pool kinds
/// become their typed open variants; every other failure stays
/// [`EngineOpenError::Embedder`].
impl From<RuntimeEmbedderError> for EngineOpenError {
    fn from(error: RuntimeEmbedderError) -> Self {
        match error {
            RuntimeEmbedderError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
                Self::CudaPoolExhausted { ordinal, max_size_bytes, message }
            }
            RuntimeEmbedderError::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            } => Self::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            },
            RuntimeEmbedderError::CudaPrivateBuildRefused { ordinal, message } => {
                Self::CudaPrivateBuildRefused { ordinal, message }
            }
            RuntimeEmbedderError::Failed { .. } | RuntimeEmbedderError::Timeout => {
                Self::Embedder(error)
            }
            // `EmbedderError` is `#[non_exhaustive]`; a kind added after this
            // release keeps the untyped embedder class.
            other => Self::Embedder(other),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    /// Typed, identity-free explicit maintenance refusal.
    Maintenance(MaintenanceError),
    Storage,
    Projection,
    Vector,
    Embedder,
    EmbedderNotConfigured,
    /// A forced cross-encoder CUDA policy could not be honored while loading or
    /// running the reranker. CPU fallback is forbidden for this request.
    RerankerDevicePolicy(RerankerDevicePolicyError),
    /// The process allocates from a private CUDA memory pool on device
    /// `ordinal`, and the driver reported `CUDA_ERROR_OUT_OF_MEMORY` because the
    /// pool reached its cap of `max_size_bytes`. Raised by embedding and
    /// reranking under every device policy. The device stays CUDA: the next
    /// request runs normally once memory is free.
    CudaPoolExhausted {
        ordinal: usize,
        max_size_bytes: u64,
        message: String,
    },
    /// The CUDA context the process recorded (`recorded_context_id`) is gone:
    /// the primary context is inactive (`current_context_id` is `None`) or was
    /// replaced. `driver_error` is the driver error that exposed it and
    /// `operation` the call that received it. CUDA cannot be used again in
    /// this process.
    CudaContextLost {
        recorded_context_id: u64,
        current_context_id: Option<u64>,
        driver_error: String,
        operation: String,
    },
    /// The process allocates from a private CUDA memory pool, and building
    /// another context on it for device `ordinal` failed for a reason other
    /// than exhaustion or context loss. No context on another allocator is
    /// built in its place.
    CudaPrivateBuildRefused {
        ordinal: usize,
        message: String,
    },
    /// Pending projection work requires an embedder that this session did not
    /// configure. Unlike [`Self::EmbedderNotConfigured`], this is a drain-time
    /// configuration outcome: the accepted write remains durable and can be
    /// completed by a later session with a usable embedder.
    EmbedderRequired(EmbedderRequired),
    KindNotVectorIndexed,
    EmbedderDimensionMismatch {
        expected: u32,
        actual: u32,
    },
    Scheduler,
    OpStore,
    /// Malformed typed write or request validation refusal carrying static-only,
    /// zero-echo constraint diagnostics (`ADR-0.8.39 #110`).
    WriteValidation {
        field: Option<&'static str>,
        reason: &'static str,
    },
    SchemaValidation,
    /// Immutable revision/source provenance validation or ownership refusal.
    Provenance(ProvenanceError),
    /// Immutable source-dependency validation, conflict, or bounded-read refusal.
    Dependency(DependencyError),
    /// Dependency-closure lookup validation refusal.
    DependencyClosure(DependencyClosureError),
    /// Bounded caller-decided actuation request or idempotency refusal.
    Actuation(ActuationError),
    /// A frozen read context was malformed, unauthenticated, addressed to a
    /// different database, or no longer matches the database read state.
    FrozenRead(FrozenReadError),
    /// A governed page request or operational-state selector was invalid.
    Page(PageError),
    /// Projection-generation request or persisted-authority failure.
    ProjectionGeneration(ProjectionGenerationError),
    /// An evidence request was invalid, unavailable, incomplete, or corrupt.
    Evidence(EvidenceErrorV1),
    /// A governed dependency trace request was invalid, unavailable, bounded, or corrupt.
    DependencyTrace(DependencyTraceErrorV1),
    /// A governed constrained graph-expansion request was refused.
    GraphExpansion(GraphExpansionErrorV1),
    /// An operator-only bounded data-plane integrity request failed.
    #[cfg(any(feature = "operator", feature = "integrity-check"))]
    DataPlaneIntegrity(DataPlaneIntegrityErrorV1),
    Overloaded,
    Closing,
    /// G11 (Slice 15) — BYO-LLM extractor subprocess error (protocol mismatch,
    /// spawn failure, or harness-returned error code).
    Extractor,
    /// 0.8.12 Slice 15 (OPP-2, ADR-0.8.12) — BYO-LLM consolidation provider
    /// error (protocol mismatch, spawn/handshake failure, task not advertised in
    /// `supported_tasks`, or a malformed/out-of-cluster verdict). Rides the SAME
    /// `provider_session` transport as `Extractor`; this is the task-specific leaf.
    Consolidator,
    /// G4 (Slice 35) — filter predicate construction error: non-allowlisted
    /// path or invalid filter argument. NOT a panic — returned as a typed error
    /// from [`Predicate::json_path_eq`] / [`Predicate::json_path_compare`].
    InvalidFilter {
        reason: String,
    },
    /// Slice 20 (G5/G6) — an argument is out of the accepted range (e.g.
    /// `depth > 3` for graph traversal). The `msg` field carries a
    /// human-readable explanation; it is intentionally non-exhaustive so the
    /// binding layer can forward it as a `ValueError` / `TypeError`.
    InvalidArgument {
        msg: String,
    },
    /// Low-level mismatch vocabulary retained for error interoperation.
    /// The compatibility checker emits [`EngineOpenError::VectorEquivalenceMismatch`]
    /// during admission and never returns an engine in a refused-provider state.
    /// This runtime variant is not emitted by that checker.
    VectorEquivalenceMismatch {
        reason: String,
    },
    /// OPP-12 Phase-1 (0.8.19 Slice 10) — a lifecycle `transition`/`purge` move
    /// that the engine-enforced legal-transition table (design §2) forbids.
    /// Raised for an illegal `transition` target (`purged`/`pending` are never
    /// `transition` targets; self-loops; a from→to pair not in the table) AND for
    /// a `purge` precondition failure (purge is legal only from `deleted`).
    /// `from_state`/`to_state` use the FULL, parity-safe field names (S7 — `from`
    /// is a Python reserved word); `legal` enumerates the target states reachable
    /// from `from_state` in the full state machine.
    IllegalTransition {
        from_state: LifecycleState,
        to_state: LifecycleState,
        legal: Vec<LifecycleState>,
    },
    /// OPP-12 Phase-1 (0.8.19 Slice 10) — a lifecycle verb (`transition`/`purge`)
    /// was addressed with a non-`Logical` id space (a `Content`/`h:` doc-seeded or
    /// `Passage`/`p:` synthetic id). Only the `Logical` (`l:`) space is
    /// lifecycle-addressable (design §3); this is a typed refusal, never a panic
    /// or a silent no-op. `id_space` carries the offending [`IdSpaceKind`].
    NotLifecycleAddressable {
        id_space: IdSpaceKind,
    },
    /// 0.8.20 Slice 5b (R-20-E5, design `0.8.20-slice0-erasure-design.md` §4
    /// item 4) — an erasure verb (`purge` / `excise_source` /
    /// `excise_collection_record`) deleted its rows but could NOT complete the
    /// erasure **at rest**, so it refuses to report success.
    ///
    /// The motivating case is the write-ahead log. `PRAGMA secure_delete=ON`
    /// zeroes pages freed inside the database file, but the erased content also
    /// sits in the WAL as committed frames from the ORIGINAL insert: an erasure
    /// DELETE appends new frames, it never rewrites old ones. Only a
    /// `wal_checkpoint(TRUNCATE)` removes them, and a concurrent reader pinning a
    /// WAL snapshot makes that checkpoint return `busy`. After a bounded retry
    /// the verb raises THIS error rather than returning `Ok` over erased bytes
    /// that are still `grep`-able on disk.
    ///
    /// **Contract: an erasure verb must never report success on an incomplete
    /// erasure.** The row deletions are committed and durable when this is
    /// raised; what failed is the at-rest scrub. The remedy is to retry the verb
    /// (or `recover --truncate-wal`) once the blocking reader has finished.
    /// `stage` names the uncompleted step (e.g. `"wal_checkpoint"`,
    /// `"telemetry_redaction"`); `detail` is a human-readable summary.
    ErasureIncomplete {
        stage: String,
        detail: String,
    },
    /// 0.8.20 Slice 15d (R-20-PR) — `configure_projections` refused an
    /// incompatible/DESTRUCTIVE change to an existing projection `name` that was
    /// NOT accompanied by an explicit `drop`. Omission from the spec never drops
    /// (C3, `api-surface.md:27`); a role REMOVAL or a tokenizer/embedder change
    /// on a live projection would silently discard an expensive-to-rebuild
    /// resource, so it is refused with the destructive `delta` surfaced. The
    /// caller re-issues with `drop: [name]` to consciously rebuild.
    ProjectionDestructive {
        name: String,
        delta: String,
    },
    /// Caller attempted an operation outside its bound [`ScopePolicy`].
    ScopeViolation {
        detail: String,
    },
    /// Caller attempted a mutating operation on an `Engine` opened via
    /// [`Engine::open_readonly`].
    ReadOnly,
}

/// Maps a reranker failure. The three CUDA pool kinds become their typed
/// variants; every other reranker error stays
/// [`EngineError::RerankerDevicePolicy`].
impl From<RerankerDevicePolicyError> for EngineError {
    fn from(error: RerankerDevicePolicyError) -> Self {
        match error {
            RerankerDevicePolicyError::ModelBusy => Self::Overloaded,
            RerankerDevicePolicyError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
                Self::CudaPoolExhausted { ordinal, max_size_bytes, message }
            }
            RerankerDevicePolicyError::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            } => Self::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            },
            RerankerDevicePolicyError::CudaPrivateBuildRefused { ordinal, message } => {
                Self::CudaPrivateBuildRefused { ordinal, message }
            }
            RerankerDevicePolicyError::InvalidPolicy(_)
            | RerankerDevicePolicyError::Resolution(_) => Self::RerankerDevicePolicy(error),
        }
    }
}

impl From<ProvenanceError> for EngineError {
    fn from(error: ProvenanceError) -> Self {
        Self::Provenance(error)
    }
}

impl From<DependencyError> for EngineError {
    fn from(error: DependencyError) -> Self {
        Self::Dependency(error)
    }
}

impl From<DependencyClosureError> for EngineError {
    fn from(error: DependencyClosureError) -> Self {
        Self::DependencyClosure(error)
    }
}

impl From<FrozenReadError> for EngineError {
    fn from(error: FrozenReadError) -> Self {
        Self::FrozenRead(error)
    }
}

impl From<PageError> for EngineError {
    fn from(error: PageError) -> Self {
        Self::Page(error)
    }
}

impl From<ProjectionGenerationError> for EngineError {
    fn from(error: ProjectionGenerationError) -> Self {
        Self::ProjectionGeneration(error)
    }
}

impl From<EvidenceErrorV1> for EngineError {
    fn from(error: EvidenceErrorV1) -> Self {
        Self::Evidence(error)
    }
}

impl From<DependencyTraceErrorV1> for EngineError {
    fn from(error: DependencyTraceErrorV1) -> Self {
        Self::DependencyTrace(error)
    }
}

impl From<GraphExpansionErrorV1> for EngineError {
    fn from(error: GraphExpansionErrorV1) -> Self {
        Self::GraphExpansion(error)
    }
}

#[cfg(any(feature = "operator", feature = "integrity-check"))]
impl From<DataPlaneIntegrityErrorV1> for EngineError {
    fn from(error: DataPlaneIntegrityErrorV1) -> Self {
        Self::DataPlaneIntegrity(error)
    }
}

impl Display for EngineError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Maintenance(error) => error.fmt(f),
            Self::Storage => write!(f, "storage error"),
            Self::Projection => write!(f, "projection error"),
            Self::Vector => write!(f, "vector error"),
            Self::Embedder => write!(f, "embedder error"),
            Self::EmbedderNotConfigured => write!(f, "embedder is not configured"),
            Self::RerankerDevicePolicy(error) => error.fmt(f),
            Self::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
                write_pool_exhausted(f, *ordinal, *max_size_bytes, message)
            }
            Self::CudaContextLost {
                recorded_context_id,
                current_context_id,
                driver_error,
                operation,
            } => write_context_lost(
                f,
                *recorded_context_id,
                *current_context_id,
                driver_error,
                operation,
            ),
            Self::CudaPrivateBuildRefused { ordinal, message } => {
                write_private_build_refused(f, *ordinal, message)
            }
            Self::EmbedderRequired(required) => write!(
                f,
                "{} requires a configured embedder; see {}",
                required.operation.as_str(),
                required.documentation_url
            ),
            Self::KindNotVectorIndexed => write!(f, "kind is not configured for vector indexing"),
            Self::EmbedderDimensionMismatch { expected, actual } => {
                write!(f, "embedder dimension mismatch: expected {expected}, actual {actual}")
            }
            Self::Scheduler => write!(f, "scheduler error"),
            Self::OpStore => write!(f, "op-store error"),
            Self::WriteValidation { field: Some(field), reason } => {
                write!(f, "write validation error: {field}: {reason}")
            }
            Self::WriteValidation { field: None, reason } => {
                write!(f, "write validation error: {reason}")
            }
            Self::SchemaValidation => write!(f, "schema validation error"),
            Self::Provenance(error) => write!(f, "provenance: {error}"),
            Self::Dependency(error) => write!(f, "dependency: {error}"),
            Self::DependencyClosure(error) => write!(f, "dependency closure: {error}"),
            Self::Actuation(error) => write!(f, "actuation: {error}"),
            Self::FrozenRead(error) => write!(f, "frozen read: {error}"),
            Self::Page(error) => write!(f, "page: {error}"),
            Self::ProjectionGeneration(error) => write!(f, "projection generation: {error}"),
            Self::Evidence(error) => write!(f, "evidence: {error}"),
            Self::DependencyTrace(error) => write!(f, "dependency trace: {error}"),
            Self::GraphExpansion(error) => write!(f, "graph expansion: {error}"),
            #[cfg(any(feature = "operator", feature = "integrity-check"))]
            Self::DataPlaneIntegrity(error) => write!(f, "data-plane integrity: {error}"),
            Self::Overloaded => write!(f, "engine overloaded"),
            Self::Closing => write!(f, "engine is closing"),
            Self::Extractor => write!(f, "extractor error"),
            Self::Consolidator => write!(f, "consolidator error"),
            Self::InvalidFilter { reason } => write!(f, "invalid filter: {reason}"),
            Self::InvalidArgument { msg } => write!(f, "invalid argument: {msg}"),
            Self::VectorEquivalenceMismatch { reason } => {
                write!(f, "vector-equivalence self-check failed; dense retrieval refused: {reason}")
            }
            Self::IllegalTransition { from_state, to_state, legal } => {
                let legal_list = legal.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
                write!(
                    f,
                    "illegal lifecycle transition {} -> {}; legal targets from {}: [{}]",
                    from_state.as_str(),
                    to_state.as_str(),
                    from_state.as_str(),
                    legal_list,
                )
            }
            Self::NotLifecycleAddressable { id_space } => write!(
                f,
                "id space {:?} ({}) is not lifecycle-addressable; only the logical (l:) space is",
                id_space,
                id_space.prefix(),
            ),
            Self::ErasureIncomplete { stage, detail } => write!(
                f,
                "erasure incomplete at stage '{stage}': the rows were deleted but the erasure \
                 could not be completed at rest ({detail})",
            ),
            Self::ProjectionDestructive { name, delta } => write!(
                f,
                "configure_projections refused a destructive change to projection '{name}' \
                 without an explicit drop ({delta}); re-issue with drop: [\"{name}\"] to rebuild",
            ),
            Self::ScopeViolation { detail } => write!(f, "scope violation: {detail}"),
            Self::ReadOnly => write!(f, "engine was opened read-only; mutations are forbidden"),
        }
    }
}

impl EngineError {
    /// Construct a static-only, zero-echo [`Self::WriteValidation`] error.
    #[must_use]
    pub const fn write_validation(field: Option<&'static str>, reason: &'static str) -> Self {
        Self::WriteValidation { field, reason }
    }

    /// Stable lowercase programmatic error category matching `fathomdb_sdk::ErrorCategory`
    /// (`"transient"`, `"caller"`, `"capacity"`, or `"fatal"`, `ADR-0.8.39 #110`).
    #[must_use]
    pub fn category_label(&self) -> &'static str {
        match self {
            Self::Overloaded | Self::CudaPoolExhausted { .. } => "capacity",
            Self::Scheduler => "transient",
            Self::Maintenance(me) => match me {
                MaintenanceError::MaintenanceBusy => "transient",
                MaintenanceError::Capacity => "capacity",
                _ => "caller",
            },
            Self::FrozenRead(fe) => {
                if fe.reason == FrozenReadErrorReason::StateDrifted {
                    "transient"
                } else {
                    "caller"
                }
            }
            Self::ErasureIncomplete { stage, .. } => match stage.as_str() {
                "wal_checkpoint" | "telemetry_redaction" => "transient",
                _ => "caller",
            },
            Self::RerankerDevicePolicy(err) => reranker_category_label(err),
            Self::EmbedderNotConfigured
            | Self::EmbedderRequired(_)
            | Self::KindNotVectorIndexed
            | Self::EmbedderDimensionMismatch { .. }
            | Self::OpStore
            | Self::WriteValidation { .. }
            | Self::SchemaValidation
            | Self::Provenance(_)
            | Self::Dependency(_)
            | Self::DependencyClosure(_)
            | Self::Actuation(_)
            | Self::Page(_)
            | Self::Evidence(_)
            | Self::DependencyTrace(_)
            | Self::GraphExpansion(_)
            | Self::InvalidFilter { .. }
            | Self::InvalidArgument { .. }
            | Self::IllegalTransition { .. }
            | Self::NotLifecycleAddressable { .. }
            | Self::ProjectionDestructive { .. }
            | Self::ScopeViolation { .. }
            | Self::ReadOnly => "caller",
            Self::Storage
            | Self::Projection
            | Self::Vector
            | Self::Embedder
            | Self::CudaContextLost { .. }
            | Self::CudaPrivateBuildRefused { .. }
            | Self::ProjectionGeneration(_)
            | Self::Closing
            | Self::Extractor
            | Self::Consolidator
            | Self::VectorEquivalenceMismatch { .. } => "fatal",
            #[cfg(any(feature = "operator", feature = "integrity-check"))]
            Self::DataPlaneIntegrity(_) => "fatal",
        }
    }

    /// Whether retrying the operation may succeed (`category_label()` is
    /// `"transient"` or `"capacity"`).
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self.category_label(), "transient" | "capacity")
    }

    /// Stable machine-readable code for `errors_by_code` keys.
    ///
    /// Names match the binding-facing class stems in
    /// `dev/design/errors.md` § Binding-facing class matrix.
    pub(crate) fn stable_code(&self) -> &'static str {
        crate::lifecycle::ErrorCodeSlot::NAMES[self.error_code_slot() as usize]
    }

    /// Fixed lock-free discriminant slot backing `Counters::errors_by_code`.
    pub(crate) fn error_code_slot(&self) -> crate::lifecycle::ErrorCodeSlot {
        use crate::lifecycle::ErrorCodeSlot;
        match self {
            Self::Maintenance(_) => ErrorCodeSlot::Maintenance,
            Self::Storage => ErrorCodeSlot::Storage,
            Self::Projection => ErrorCodeSlot::Projection,
            Self::Vector => ErrorCodeSlot::Vector,
            Self::Embedder => ErrorCodeSlot::Embedder,
            Self::EmbedderNotConfigured => ErrorCodeSlot::EmbedderNotConfigured,
            Self::RerankerDevicePolicy(_) => ErrorCodeSlot::RerankerDevicePolicy,
            Self::CudaPoolExhausted { .. } => ErrorCodeSlot::CudaPoolExhausted,
            Self::CudaContextLost { .. } => ErrorCodeSlot::CudaContextLost,
            Self::CudaPrivateBuildRefused { .. } => ErrorCodeSlot::CudaPrivateBuildRefused,
            Self::EmbedderRequired(_) => ErrorCodeSlot::EmbedderRequired,
            Self::KindNotVectorIndexed => ErrorCodeSlot::KindNotVectorIndexed,
            Self::EmbedderDimensionMismatch { .. } => ErrorCodeSlot::EmbedderDimensionMismatch,
            Self::Scheduler => ErrorCodeSlot::Scheduler,
            Self::OpStore => ErrorCodeSlot::OpStore,
            Self::WriteValidation { .. } => ErrorCodeSlot::WriteValidation,
            Self::SchemaValidation => ErrorCodeSlot::SchemaValidation,
            Self::Provenance(_) => ErrorCodeSlot::Provenance,
            Self::Dependency(_) => ErrorCodeSlot::Dependency,
            Self::DependencyClosure(_) => ErrorCodeSlot::DependencyClosure,
            Self::Actuation(_) => ErrorCodeSlot::Actuation,
            Self::FrozenRead(_) => ErrorCodeSlot::FrozenRead,
            Self::Page(_) => ErrorCodeSlot::Page,
            Self::ProjectionGeneration(_) => ErrorCodeSlot::ProjectionGeneration,
            Self::Evidence(_) => ErrorCodeSlot::Evidence,
            Self::DependencyTrace(_) => ErrorCodeSlot::DependencyTrace,
            Self::GraphExpansion(_) => ErrorCodeSlot::GraphExpansion,
            #[cfg(any(feature = "operator", feature = "integrity-check"))]
            Self::DataPlaneIntegrity(_) => ErrorCodeSlot::DataPlaneIntegrity,
            Self::Overloaded => ErrorCodeSlot::Overloaded,
            Self::Closing => ErrorCodeSlot::Closing,
            Self::Extractor => ErrorCodeSlot::Extractor,
            Self::Consolidator => ErrorCodeSlot::Consolidator,
            Self::InvalidFilter { .. } => ErrorCodeSlot::InvalidFilter,
            Self::InvalidArgument { .. } => ErrorCodeSlot::InvalidArgument,
            Self::VectorEquivalenceMismatch { .. } => ErrorCodeSlot::VectorEquivalenceMismatch,
            Self::IllegalTransition { .. } => ErrorCodeSlot::IllegalTransition,
            Self::NotLifecycleAddressable { .. } => ErrorCodeSlot::NotLifecycleAddressable,
            Self::ErasureIncomplete { .. } => ErrorCodeSlot::ErasureIncomplete,
            Self::ProjectionDestructive { .. } => ErrorCodeSlot::ProjectionDestructive,
            Self::ScopeViolation { .. } => ErrorCodeSlot::ScopeViolation,
            Self::ReadOnly => ErrorCodeSlot::ReadOnly,
        }
    }
}

impl Error for EngineError {}

pub(crate) fn map_migration_error(err: SchemaMigrationError) -> EngineOpenError {
    match err {
        SchemaMigrationError::IncompatibleSchemaVersion { seen, supported } => {
            EngineOpenError::IncompatibleSchemaVersion { seen, supported }
        }
        SchemaMigrationError::MigrationError(report) => EngineOpenError::MigrationError {
            schema_version_before: report.schema_version_before,
            schema_version_current: report.schema_version_current,
            step_id: report.migration_steps.last().map_or(0, |step| step.step_id),
        },
        SchemaMigrationError::Storage { message } => {
            EngineOpenError::Io { message: message.to_string() }
        }
    }
}

pub(crate) fn map_open_sqlite_error(err: rusqlite::Error, stage: OpenStage) -> EngineOpenError {
    let Some(sqlite_error) = err.sqlite_error() else {
        return EngineOpenError::Io { message: "could not open database".to_string() };
    };
    match sqlite_error.extended_code {
        rusqlite::ffi::SQLITE_CORRUPT | rusqlite::ffi::SQLITE_NOTADB => {
            EngineOpenError::Corruption(CorruptionDetail {
                kind: match stage {
                    OpenStage::WalReplay => CorruptionKind::WalReplayFailure,
                    OpenStage::HeaderProbe => CorruptionKind::HeaderMalformed,
                    OpenStage::SchemaProbe => CorruptionKind::SchemaInconsistent,
                    OpenStage::EmbedderIdentity => CorruptionKind::EmbedderIdentityDrift,
                    OpenStage::ProjectionGeneration => CorruptionKind::ProjectionGenerationDrift,
                },
                stage,
                locator: CorruptionLocator::OpaqueSqliteError {
                    sqlite_extended_code: sqlite_error.extended_code,
                },
                recovery_hint: RecoveryHint {
                    code: match stage {
                        OpenStage::WalReplay => "E_CORRUPT_WAL_REPLAY",
                        OpenStage::HeaderProbe => "E_CORRUPT_HEADER",
                        OpenStage::SchemaProbe => "E_CORRUPT_SCHEMA",
                        OpenStage::EmbedderIdentity => "E_CORRUPT_EMBEDDER_IDENTITY",
                        OpenStage::ProjectionGeneration => "E_CORRUPT_PROJECTION_GENERATION",
                    },
                    doc_anchor: match stage {
                        OpenStage::WalReplay => "design/recovery.md#wal-replay-failures",
                        OpenStage::HeaderProbe => "design/recovery.md#header-malformed",
                        OpenStage::SchemaProbe => "design/recovery.md#schema-inconsistent",
                        OpenStage::EmbedderIdentity => "design/recovery.md#embedder-identity-drift",
                        OpenStage::ProjectionGeneration => {
                            "design/recovery.md#projection-generation"
                        }
                    },
                },
            })
        }
        _ => EngineOpenError::Io { message: "could not open database".to_string() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn github_heading_slug(heading: &str) -> String {
        let mut slug = String::new();
        for ch in heading.trim().chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
            } else if ch == ' ' || ch == '-' {
                slug.push('-');
            }
        }
        slug
    }

    fn recovery_doc_slugs() -> BTreeSet<String> {
        let repo_root =
            Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(4).expect("workspace root");
        let recovery_md = std::fs::read_to_string(repo_root.join("dev/design/recovery.md"))
            .expect("read dev/design/recovery.md");
        let mut slugs = BTreeSet::new();
        let mut in_fence: Option<char> = None;
        for line in recovery_md.lines() {
            let trimmed = line.trim_start();
            if let Some(fence_ch) = in_fence {
                if (fence_ch == '`' && trimmed.starts_with("```"))
                    || (fence_ch == '~' && trimmed.starts_with("~~~"))
                {
                    in_fence = None;
                }
                continue;
            }
            if trimmed.starts_with("```") {
                in_fence = Some('`');
                continue;
            }
            if trimmed.starts_with("~~~") {
                in_fence = Some('~');
                continue;
            }
            let Some(rest) = trimmed.strip_prefix('#') else {
                continue;
            };
            let rest = rest.trim_start_matches('#');
            if rest.starts_with(' ') {
                slugs.insert(github_heading_slug(rest));
            }
        }
        slugs
    }

    #[test]
    fn recovery_hint_doc_anchors_resolve_to_consolidated_recovery_doc() {
        let slugs = recovery_doc_slugs();
        let stages = [
            OpenStage::WalReplay,
            OpenStage::HeaderProbe,
            OpenStage::SchemaProbe,
            OpenStage::EmbedderIdentity,
            OpenStage::ProjectionGeneration,
        ];
        for stage in stages {
            let err = rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ffi::ErrorCode::DatabaseCorrupt,
                    extended_code: rusqlite::ffi::SQLITE_CORRUPT,
                },
                None,
            );
            let mapped = map_open_sqlite_error(err, stage);
            let EngineOpenError::Corruption(detail) = mapped else {
                panic!("expected Corruption for stage {stage:?}, got {mapped:?}");
            };
            let anchor = detail.recovery_hint.doc_anchor;
            assert!(
                !anchor.contains("recovery-0.8.25.md"),
                "stage {stage:?} still references superseded recovery-0.8.25.md: {anchor}"
            );
            let slug = anchor.strip_prefix("design/recovery.md#").unwrap_or_else(|| {
                panic!(
                    "stage {stage:?} doc_anchor must point to design/recovery.md#<slug>: {anchor}"
                )
            });
            assert!(
                slugs.contains(slug),
                "stage {stage:?} anchor slug #{slug} not found in dev/design/recovery.md"
            );
        }

        // Also validate every doc_anchor literal in open.rs (including multiline literals).
        let open_rs =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/open.rs"))
                .expect("read src/open.rs");
        let mut found_open_anchors = 0usize;
        let mut offset = 0usize;
        while let Some(rel) = open_rs[offset..].find("doc_anchor:") {
            let key_pos = offset + rel;
            let after_key = &open_rs[key_pos + "doc_anchor:".len()..];
            let trimmed = after_key.trim_start();
            let line_no = open_rs[..key_pos].bytes().filter(|&b| b == b'\n').count() + 1;
            if let Some(after_quote) = trimmed.strip_prefix('"') {
                let end = after_quote.find('"').unwrap_or_else(|| {
                    panic!("open.rs:{line_no} unterminated doc_anchor string literal")
                });
                let anchor = &after_quote[..end];
                found_open_anchors += 1;
                assert!(
                    !anchor.contains("recovery-0.8.25.md"),
                    "open.rs:{line_no} still references superseded recovery-0.8.25.md: {anchor}"
                );
                let slug = anchor.strip_prefix("design/recovery.md#").unwrap_or_else(|| {
                    panic!(
                        "open.rs:{line_no} doc_anchor must point to design/recovery.md#<slug>: {anchor}"
                    )
                });
                assert!(
                    slugs.contains(slug),
                    "open.rs:{line_no} anchor slug #{slug} not found in dev/design/recovery.md"
                );
            }
            offset = key_pos + "doc_anchor:".len();
        }
        assert!(
            found_open_anchors > 0,
            "expected to inspect at least one doc_anchor literal in open.rs"
        );
    }

    #[test]
    fn engine_error_category_label_and_retryability_cover_all_variants() {
        use fathomdb_embedder::{
            RerankerDevicePolicyError, RerankerDevicePolicyParseError,
            RerankerDeviceResolutionError,
        };

        let cases: Vec<(EngineError, &'static str, bool)> = vec![
            // Capacity (retryable)
            (EngineError::Overloaded, "capacity", true),
            (
                EngineError::CudaPoolExhausted {
                    ordinal: 0,
                    max_size_bytes: 64 << 20,
                    message: "oom".into(),
                },
                "capacity",
                true,
            ),
            (EngineError::Maintenance(MaintenanceError::Capacity), "capacity", true),
            (
                EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaPoolExhausted {
                    ordinal: 0,
                    max_size_bytes: 64 << 20,
                    message: "oom".into(),
                }),
                "capacity",
                true,
            ),
            // Transient (retryable)
            (EngineError::Scheduler, "transient", true),
            (EngineError::Maintenance(MaintenanceError::MaintenanceBusy), "transient", true),
            (
                EngineError::FrozenRead(FrozenReadError {
                    reason: FrozenReadErrorReason::StateDrifted,
                    field_path: "/context".into(),
                }),
                "transient",
                true,
            ),
            (
                EngineError::ErasureIncomplete {
                    stage: "wal_checkpoint".into(),
                    detail: "busy".into(),
                },
                "transient",
                true,
            ),
            (
                EngineError::ErasureIncomplete {
                    stage: "telemetry_redaction".into(),
                    detail: "busy".into(),
                },
                "transient",
                true,
            ),
            // Caller (non-retryable)
            (EngineError::Maintenance(MaintenanceError::InvalidKey), "caller", false),
            (
                EngineError::FrozenRead(FrozenReadError {
                    reason: FrozenReadErrorReason::TokenMalformed,
                    field_path: "/token".into(),
                }),
                "caller",
                false,
            ),
            (
                EngineError::ErasureIncomplete {
                    stage: "physical_admission".into(),
                    detail: "refused".into(),
                },
                "caller",
                false,
            ),
            // Direct RerankerDevicePolicy(ModelBusy) stays "caller"; From converts to Overloaded ("capacity").
            (
                EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::ModelBusy),
                "caller",
                false,
            ),
            (EngineError::from(RerankerDevicePolicyError::ModelBusy), "capacity", true),
            (
                EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::InvalidPolicy(
                    RerankerDevicePolicyParseError::InvalidPolicy { raw: "bad".into() },
                )),
                "caller",
                false,
            ),
            (
                EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::Resolution(
                    RerankerDeviceResolutionError::CudaNotCompiled { ordinal: 0 },
                )),
                "caller",
                false,
            ),
            (EngineError::EmbedderNotConfigured, "caller", false),
            (
                EngineError::EmbedderRequired(EmbedderRequired {
                    code: "FDB_EMBEDDER_REQUIRED",
                    operation: EmbeddingOperation::GraphEdgeBodyProjection,
                    state: EmbeddingReadinessState::Blocked,
                    remediations: vec!["configure_default_embedder"],
                    documentation_url: "https://fathomdb.dev/errors/FDB_EMBEDDER_REQUIRED",
                }),
                "caller",
                false,
            ),
            (EngineError::KindNotVectorIndexed, "caller", false),
            (
                EngineError::EmbedderDimensionMismatch { expected: 384, actual: 768 },
                "caller",
                false,
            ),
            (EngineError::OpStore, "caller", false),
            (EngineError::write_validation(Some("batch"), "empty_batch"), "caller", false),
            (EngineError::SchemaValidation, "caller", false),
            (
                EngineError::Provenance(ProvenanceError::new(
                    ProvenanceErrorReason::RevisionIdInvalid,
                    "/revisionId",
                )),
                "caller",
                false,
            ),
            (
                EngineError::Dependency(DependencyError::new(
                    DependencyErrorReason::DependencyIdInvalid,
                    "/dependencyId",
                )),
                "caller",
                false,
            ),
            (
                EngineError::DependencyClosure(DependencyClosureError::new(
                    DependencyClosureErrorReason::ClosureOperationIdInvalid,
                    "/operationId",
                )),
                "caller",
                false,
            ),
            (
                EngineError::Actuation(ActuationError::new(
                    ActuationErrorReason::FieldMissing,
                    "/field",
                )),
                "caller",
                false,
            ),
            (
                EngineError::Page(PageError::new(PageErrorReason::CursorMalformed, "/cursor")),
                "caller",
                false,
            ),
            (
                EngineError::Evidence(EvidenceErrorV1::new(
                    EvidenceErrorReasonV1::EvidenceUnavailable,
                    "/evidenceRef",
                )),
                "caller",
                false,
            ),
            (
                EngineError::DependencyTrace(DependencyTraceErrorV1::new(
                    DependencyTraceErrorReasonV1::TraceRootInvalid,
                    "/root",
                )),
                "caller",
                false,
            ),
            (
                EngineError::GraphExpansion(GraphExpansionErrorV1 {
                    schema_version: 1,
                    reason: GraphExpansionErrorReasonV1::GraphSeedInvalid,
                    field_path: "/seed".into(),
                }),
                "caller",
                false,
            ),
            (EngineError::InvalidFilter { reason: "bad".into() }, "caller", false),
            (EngineError::InvalidArgument { msg: "bad".into() }, "caller", false),
            (
                EngineError::IllegalTransition {
                    from_state: LifecycleState::Active,
                    to_state: LifecycleState::Purged,
                    legal: vec![LifecycleState::Deleted],
                },
                "caller",
                false,
            ),
            (
                EngineError::NotLifecycleAddressable { id_space: IdSpaceKind::Content },
                "caller",
                false,
            ),
            (
                EngineError::ProjectionDestructive { name: "p".into(), delta: "role".into() },
                "caller",
                false,
            ),
            (EngineError::ScopeViolation { detail: "denied".into() }, "caller", false),
            (EngineError::ReadOnly, "caller", false),
            // Fatal (non-retryable)
            (EngineError::Storage, "fatal", false),
            (EngineError::Projection, "fatal", false),
            (EngineError::Vector, "fatal", false),
            (EngineError::Embedder, "fatal", false),
            (
                EngineError::CudaContextLost {
                    recorded_context_id: 1,
                    current_context_id: None,
                    driver_error: "err".into(),
                    operation: "op".into(),
                },
                "fatal",
                false,
            ),
            (
                EngineError::CudaPrivateBuildRefused { ordinal: 0, message: "refused".into() },
                "fatal",
                false,
            ),
            (
                EngineError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaContextLost {
                    recorded_context_id: 1,
                    current_context_id: None,
                    driver_error: "err".into(),
                    operation: "op".into(),
                }),
                "fatal",
                false,
            ),
            (
                EngineError::RerankerDevicePolicy(
                    RerankerDevicePolicyError::CudaPrivateBuildRefused {
                        ordinal: 0,
                        message: "refused".into(),
                    },
                ),
                "fatal",
                false,
            ),
            (
                EngineError::ProjectionGeneration(ProjectionGenerationError {
                    reason: ProjectionGenerationErrorReason::ProjectionGenerationCorrupt,
                    field_path: "/projectionGenerationId".into(),
                }),
                "fatal",
                false,
            ),
            (EngineError::Closing, "fatal", false),
            (EngineError::Extractor, "fatal", false),
            (EngineError::Consolidator, "fatal", false),
            (EngineError::VectorEquivalenceMismatch { reason: "drift".into() }, "fatal", false),
        ];

        for (err, expected_label, expected_retryable) in cases {
            assert_eq!(err.category_label(), expected_label, "EngineError: {err:?}");
            assert_eq!(err.is_retryable(), expected_retryable, "EngineError retryable: {err:?}");
        }

        #[cfg(any(feature = "operator", feature = "integrity-check"))]
        {
            let dpi = EngineError::DataPlaneIntegrity(DataPlaneIntegrityErrorV1::new(
                DataPlaneIntegrityErrorReasonV1::InspectionNotQuiescent,
                "",
            ));
            assert_eq!(dpi.category_label(), "fatal");
            assert!(!dpi.is_retryable());
        }
    }

    #[test]
    fn engine_open_error_category_label_and_retryability_cover_all_variants() {
        use fathomdb_embedder::{
            DeviceResolutionError, EmbedDevicePolicyError, RerankerDevicePolicyError,
            RerankerDevicePolicyParseError, RerankerDeviceResolutionError,
        };

        let sample_identity =
            EmbedderIdentity { name: "model-a".into(), revision: "rev-1".into(), dimension: 384 };
        let cases: Vec<(EngineOpenError, &'static str, bool)> = vec![
            // Capacity (retryable)
            (
                EngineOpenError::CudaPoolExhausted {
                    ordinal: 0,
                    max_size_bytes: 64 << 20,
                    message: "oom".into(),
                },
                "capacity",
                true,
            ),
            (
                EngineOpenError::Embedder(RuntimeEmbedderError::CudaPoolExhausted {
                    ordinal: 0,
                    max_size_bytes: 64 << 20,
                    message: "oom".into(),
                }),
                "capacity",
                true,
            ),
            (
                EngineOpenError::RerankerDevicePolicy(
                    RerankerDevicePolicyError::CudaPoolExhausted {
                        ordinal: 0,
                        max_size_bytes: 64 << 20,
                        message: "oom".into(),
                    },
                ),
                "capacity",
                true,
            ),
            // Transient (retryable)
            (EngineOpenError::DatabaseLocked { holder_pid: Some(42) }, "transient", true),
            // Caller (non-retryable)
            (
                EngineOpenError::RuntimeConfiguration(RuntimeConfigurationError::TooLate),
                "caller",
                false,
            ),
            (
                EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::PhysicalErasurePolicyMismatch,
                ),
                "caller",
                false,
            ),
            (
                EngineOpenError::DatabaseNotFound { path: PathBuf::from("/missing.fdb") },
                "caller",
                false,
            ),
            (
                EngineOpenError::EmbedderIdentityMismatch {
                    stored: sample_identity.clone(),
                    supplied: sample_identity,
                },
                "caller",
                false,
            ),
            (
                EngineOpenError::EmbedderDimensionMismatch { stored: 384, supplied: 768 },
                "caller",
                false,
            ),
            (
                EngineOpenError::EmbedDevicePolicy(EmbedDevicePolicyError::Resolution(
                    DeviceResolutionError::CudaNotCompiled { ordinal: 0 },
                )),
                "caller",
                false,
            ),
            (
                EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::ModelBusy),
                "caller",
                false,
            ),
            (
                EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::InvalidPolicy(
                    RerankerDevicePolicyParseError::InvalidPolicy { raw: "bad".into() },
                )),
                "caller",
                false,
            ),
            (
                EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::Resolution(
                    RerankerDeviceResolutionError::CudaNotCompiled { ordinal: 0 },
                )),
                "caller",
                false,
            ),
            // Fatal (non-retryable)
            (
                EngineOpenError::Corruption(CorruptionDetail {
                    kind: CorruptionKind::HeaderMalformed,
                    stage: OpenStage::HeaderProbe,
                    locator: CorruptionLocator::FileOffset { offset: 0 },
                    recovery_hint: RecoveryHint {
                        code: "E_CORRUPT_HEADER",
                        doc_anchor: "design/recovery.md#header-malformed",
                    },
                }),
                "fatal",
                false,
            ),
            (
                EngineOpenError::IncompatibleSchemaVersion { seen: 40, supported: 41 },
                "fatal",
                false,
            ),
            (
                EngineOpenError::MigrationError {
                    schema_version_before: 40,
                    schema_version_current: 40,
                    step_id: 41,
                },
                "fatal",
                false,
            ),
            (EngineOpenError::VectorEquivalenceMismatch { reason: "drift".into() }, "fatal", false),
            (
                EngineOpenError::VectorVerification {
                    probe_ordinal: 0,
                    cause: VectorVerificationFailure::NotConfigured,
                },
                "fatal",
                false,
            ),
            (
                EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
                    message: "failed".into(),
                }),
                "fatal",
                false,
            ),
            (EngineOpenError::Embedder(RuntimeEmbedderError::Timeout), "fatal", false),
            (
                EngineOpenError::Embedder(RuntimeEmbedderError::CudaContextLost {
                    recorded_context_id: 1,
                    current_context_id: None,
                    driver_error: "err".into(),
                    operation: "op".into(),
                }),
                "fatal",
                false,
            ),
            (
                EngineOpenError::Embedder(RuntimeEmbedderError::CudaPrivateBuildRefused {
                    ordinal: 0,
                    message: "refused".into(),
                }),
                "fatal",
                false,
            ),
            (
                EngineOpenError::RerankerDevicePolicy(RerankerDevicePolicyError::CudaContextLost {
                    recorded_context_id: 1,
                    current_context_id: None,
                    driver_error: "err".into(),
                    operation: "op".into(),
                }),
                "fatal",
                false,
            ),
            (
                EngineOpenError::RerankerDevicePolicy(
                    RerankerDevicePolicyError::CudaPrivateBuildRefused {
                        ordinal: 0,
                        message: "refused".into(),
                    },
                ),
                "fatal",
                false,
            ),
            (
                EngineOpenError::CudaContextLost {
                    recorded_context_id: 1,
                    current_context_id: None,
                    driver_error: "err".into(),
                    operation: "op".into(),
                },
                "fatal",
                false,
            ),
            (
                EngineOpenError::CudaPrivateBuildRefused { ordinal: 0, message: "refused".into() },
                "fatal",
                false,
            ),
            (EngineOpenError::Io { message: "io".into() }, "fatal", false),
        ];

        for (err, expected_label, expected_retryable) in cases {
            assert_eq!(err.category_label(), expected_label, "EngineOpenError: {err:?}");
            assert_eq!(
                err.is_retryable(),
                expected_retryable,
                "EngineOpenError retryable: {err:?}"
            );
        }
    }
}
