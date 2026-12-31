use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::embed_dispatch::DEFAULT_EMBED_TIMEOUT_MS;
use super::projection_runtime::PROJECTION_COMMIT_BATCH;
use super::provenance::DEFAULT_PROVENANCE_ROW_CAP;
use super::telemetry::DEFAULT_SLOW_THRESHOLD_MS;
use super::Engine;

/// SQLite runtime mode selected before FathomDB opens its first connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeSqliteMode {
    /// Disable SQLite's process-global memory statistics and heap-limit
    /// enforcement to remove their shared allocator lock from read traffic.
    Performance,
    /// Enable SQLite's process-global memory statistics and heap-limit
    /// enforcement for diagnostic applications.
    Diagnostics,
}

/// Effective process-wide SQLite runtime configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RuntimeConfiguration {
    pub sqlite_mode: RuntimeSqliteMode,
}

/// Startup configuration failure. Changing modes requires a process restart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeConfigurationError {
    /// SQLite was already initialized before FathomDB could configure it.
    TooLate,
    /// The runtime is already configured in a different mode.
    Conflict { requested: RuntimeSqliteMode, effective: RuntimeSqliteMode },
    /// SQLite rejected configuration or initialization with this result code.
    SqliteFailure { code: i32 },
}

impl Display for RuntimeConfigurationError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLate => write!(
                f,
                "SQLite runtime configuration is too late: SQLite was initialized in this process \
                 before FathomDB configured it; call configure_runtime or open an Engine before \
                 any other SQLite connection (this process must restart)"
            ),
            Self::Conflict { requested, effective } => write!(
                f,
                "SQLite runtime is already configured as {effective:?}, not {requested:?}; restart required"
            ),
            Self::SqliteFailure { code } => {
                write!(f, "SQLite runtime configuration failed with code {code}")
            }
        }
    }
}

impl Error for RuntimeConfigurationError {}

#[derive(Clone, Copy, Debug)]
enum RuntimeState {
    Unconfigured,
    Configured(RuntimeConfiguration),
    Failed(RuntimeConfigurationError),
}

static SQLITE_RUNTIME_STATE: Mutex<RuntimeState> = Mutex::new(RuntimeState::Unconfigured);

/// Configure the SQLite runtime before opening any FathomDB Engine.
///
/// Repeating the effective mode is idempotent, even after an Engine opens.
/// Selecting a different mode fails. A first configuration request made after
/// SQLite was initialized elsewhere fails without shutdown or reconfiguration.
/// The setting applies to the SQLite image linked into this artifact and
/// persists for the process lifetime.
pub fn configure_runtime(
    sqlite_mode: RuntimeSqliteMode,
) -> Result<RuntimeConfiguration, RuntimeConfigurationError> {
    configure_runtime_locked(Some(sqlite_mode))
}

pub(crate) fn configure_runtime_for_open() -> Result<RuntimeConfiguration, RuntimeConfigurationError>
{
    configure_runtime_locked(None)
}

fn configure_runtime_locked(
    requested: Option<RuntimeSqliteMode>,
) -> Result<RuntimeConfiguration, RuntimeConfigurationError> {
    let mut state = SQLITE_RUNTIME_STATE.lock().map_err(|_| {
        RuntimeConfigurationError::SqliteFailure { code: rusqlite::ffi::SQLITE_ERROR }
    })?;
    match *state {
        RuntimeState::Configured(effective) => {
            if requested.is_none_or(|mode| mode == effective.sqlite_mode) {
                return Ok(effective);
            }
            return Err(RuntimeConfigurationError::Conflict {
                requested: requested.expect("checked Some"),
                effective: effective.sqlite_mode,
            });
        }
        RuntimeState::Failed(error) => return Err(error),
        RuntimeState::Unconfigured => {}
    }

    let mode = requested.unwrap_or(RuntimeSqliteMode::Performance);
    let memstatus = match mode {
        RuntimeSqliteMode::Performance => 0_i32,
        RuntimeSqliteMode::Diagnostics => 1_i32,
    };
    let config_rc =
        unsafe { rusqlite::ffi::sqlite3_config(rusqlite::ffi::SQLITE_CONFIG_MEMSTATUS, memstatus) };
    if config_rc != rusqlite::ffi::SQLITE_OK {
        let error = if config_rc == rusqlite::ffi::SQLITE_MISUSE {
            RuntimeConfigurationError::TooLate
        } else {
            RuntimeConfigurationError::SqliteFailure { code: config_rc }
        };
        *state = RuntimeState::Failed(error);
        return Err(error);
    }
    let initialize_rc = unsafe { rusqlite::ffi::sqlite3_initialize() };
    if initialize_rc != rusqlite::ffi::SQLITE_OK {
        let error = RuntimeConfigurationError::SqliteFailure { code: initialize_rc };
        *state = RuntimeState::Failed(error);
        return Err(error);
    }
    let effective = RuntimeConfiguration { sqlite_mode: mode };
    *state = RuntimeState::Configured(effective);
    Ok(effective)
}

pub(crate) fn effective_runtime_configuration() -> RuntimeConfiguration {
    match *SQLITE_RUNTIME_STATE.lock().expect("SQLite runtime state") {
        RuntimeState::Configured(configuration) => configuration,
        RuntimeState::Unconfigured | RuntimeState::Failed(_) => {
            unreachable!("an opened Engine always has a configured SQLite runtime")
        }
    }
}

const MAX_SAFE_INTEGER: u64 = (1_u64 << 53) - 1;

/// Declared SQLite WAL durability sync mode (`ADR-0.8.32`).
///
/// - [`Self::Normal`] (default): `PRAGMA synchronous = NORMAL`. Guarantees zero
///   database corruption and atomic prefix recovery to the last flushed or
///   checkpointed WAL frame; un-checkpointed commits buffered in volatile caches
///   at power loss may roll back atomically as a contiguous suffix.
/// - [`Self::Full`] (opt-in): `PRAGMA synchronous = FULL`. Issues per-commit
///   WAL `fsync` (`SQLITE_SYNC_FULL`) for strict zero loss of client-acknowledged
///   commits on an `fsync`/`FLUSH`/`FUA`-honoring storage stack.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SyncMode {
    /// `PRAGMA synchronous = NORMAL` — checkpoint-bounded prefix-recovery default.
    #[default]
    Normal,
    /// `PRAGMA synchronous = FULL` — strict per-commit WAL `fsync` durability.
    Full,
}

impl SyncMode {
    /// SQLite `PRAGMA synchronous` keyword (`"NORMAL"` or `"FULL"`).
    #[must_use]
    pub const fn as_pragma(&self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Full => "FULL",
        }
    }

    /// Canonical lowercase wire spelling (`"normal"` or `"full"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Full => "full",
        }
    }
}

/// Explicit SQLite `PRAGMA wal_autocheckpoint` page threshold used in
/// [`WalReplicationMode::Standard`] (`ADR-0.8.38 #109`, `ADR-0.6.0 #7b`).
pub(crate) const STANDARD_WAL_AUTOCHECKPOINT_PAGES: i64 = 1_000;

/// Declared Stage 1 single-writer WAL replication coordination mode (`ADR-0.8.38 #109`).
///
/// - [`Self::Standard`] (default): Applies explicit `PRAGMA wal_autocheckpoint = 1000`
///   across writer and projection/runtime connections and coordinates bounded
///   post-`drain()` and bulk-ingest WAL checkpoints.
/// - [`Self::ExternalLitestream`]: Opt-in external Litestream WAL shipping mode.
///   Disables SQLite autocheckpointing (`PRAGMA wal_autocheckpoint = 0`) on both
///   the primary writer and all projection/runtime connections, suppresses
///   coordinated post-`drain()` and bulk-ingest checkpoints, retains SQLite's
///   Option 2 default close behavior (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`),
///   and requires persisted [`super::PhysicalErasurePolicy::ExplicitMaintenance`]
///   (failing closed before disk, CUDA pool, or embedder initialization).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalReplicationMode {
    /// Default managed WAL checkpointing.
    #[default]
    Standard,
    /// Opt-in external Litestream WAL replication mode.
    ExternalLitestream,
}

impl WalReplicationMode {
    /// Canonical lowercase wire spelling (`"standard"` or `"external_litestream"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::ExternalLitestream => "external_litestream",
        }
    }

    /// Effective `PRAGMA wal_autocheckpoint` page threshold for writable connections.
    pub(crate) const fn wal_autocheckpoint_pages(self) -> i64 {
        match self {
            Self::Standard => STANDARD_WAL_AUTOCHECKPOINT_PAGES,
            Self::ExternalLitestream => 0,
        }
    }
}

/// Persisted Path A vector retention policy for superseded revisions (`ADR-0.8.40 #116`).
///
/// - [`Self::AllRevisions`] (default): Retains dense vectors across superseded revisions
///   so `ReadView { include_superseded: true, .. }` can execute full historical dense recall.
/// - [`Self::ActiveOnly`] (opt-in): Retires superseded vector slots inline under
///   `PRAGMA secure_delete = ON` for bounded disk footprint on high-churn workloads;
///   historical queries with `include_superseded = true` degrade cleanly to lexical search
///   with `SoftFallback { branch: Vector }`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VectorRetentionMode {
    /// Default retention of dense vectors across all revisions.
    #[default]
    AllRevisions,
    /// Opt-in retention of dense vectors for active heads only (inline retirement on supersession).
    ActiveOnly,
}

impl VectorRetentionMode {
    /// Canonical lowercase persisted/wire spelling (`"all_revisions"` or `"active_only"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::AllRevisions => "all_revisions",
            Self::ActiveOnly => "active_only",
        }
    }

    /// Parse a persisted/wire `vector_retention` value; rejects any unknown string.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "all_revisions" => Some(Self::AllRevisions),
            "active_only" => Some(Self::ActiveOnly),
            _ => None,
        }
    }
}

/// Requested per-engine settings. `None` selects each documented default; an
/// omitted physical-erasure policy or vector-retention mode honors the persisted
/// setting on reopen.
///
/// All values are validated before the open touches the filesystem or an embedder.
/// This requested value is retained unchanged even if an effective setting is
/// subsequently changed by an engine setter.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EngineConfig {
    /// Fresh-store policy request; omitted on reopen honors persisted policy.
    pub physical_erasure_policy: Option<super::PhysicalErasurePolicy>,
    /// Fresh-store vector retention mode (`ADR-0.8.40 #116`); `None` resolves to
    /// [`VectorRetentionMode::AllRevisions`] on fresh creation and honors the
    /// persisted mode on reopen. Explicit mismatches fail closed at open before
    /// CUDA pool claims or embedder initialization.
    pub vector_retention: Option<VectorRetentionMode>,
    /// WAL durability sync mode (`ADR-0.8.32`); `None` resolves to
    /// [`SyncMode::Normal`]. Applied to both the writer and projection/runtime
    /// connections at open.
    pub sync_mode: Option<SyncMode>,
    /// WAL replication coordination mode (`ADR-0.8.38 #109`); `None` resolves to
    /// [`WalReplicationMode::Standard`]. Selecting
    /// [`WalReplicationMode::ExternalLitestream`] requires persisted
    /// [`super::PhysicalErasurePolicy::ExplicitMaintenance`].
    pub wal_replication_mode: Option<WalReplicationMode>,
    /// Projection orchestration threads, `1..=64`; default `2`.
    pub scheduler_runtime_threads: Option<u64>,
    /// Provider dispatch workers, `1..=64`; default `5`.
    pub embedder_pool_size: Option<u64>,
    /// Absolute provider-call deadline in milliseconds, `1..=u32::MAX`; default `30_000`.
    pub embedder_call_timeout_ms: Option<u64>,
    /// Retained provenance rows, `0..=2^53-1`; default `1_000_000`. Zero disables retention.
    pub provenance_row_cap: Option<u64>,
    /// Slow-operation threshold in milliseconds, `0..=2^53-1`; default `100`.
    pub slow_threshold_ms: Option<u64>,
    /// The GPU memory pool mode (`auto`, `on`, `off`); `None` leaves it to
    /// `FATHOMDB_POOL_MODE`, else `auto`. Fixed once per process: see
    /// [`EngineConfigurationError::CudaPoolSettingConflict`].
    pub cuda_pool: Option<fathomdb_embedder::PoolMode>,
    /// The GPU memory pool's cap in bytes, at least 32 MiB; `None` leaves it
    /// to `FATHOMDB_POOL_MAXSIZE`, else derived from device memory. Fixed
    /// once per process.
    pub cuda_pool_max_size: Option<u64>,
    /// The GPU memory pool's release threshold (`0` or `max`); `None` leaves
    /// it to `FATHOMDB_POOL_RELEASE_THRESHOLD`, else `0`. Fixed once per
    /// process.
    pub cuda_pool_release_threshold: Option<fathomdb_embedder::ReleaseThreshold>,
    /// Query stop words for every text-query compile of this engine; `None`
    /// is the built-in list. Validated at open and fixed for the engine's
    /// life; not stored in the database.
    pub query_stop_words: Option<fathomdb_query::QueryStopWords>,
    /// Caller-scope isolation policy for this handle (ADR-0.8.32). Defaults to
    /// [`crate::scope::ScopePolicy::Unscoped`].
    pub scope_policy: crate::scope::ScopePolicy,
}

impl EngineConfig {
    /// Builder helper setting [`Self::scope_policy`].
    #[must_use]
    pub fn with_scope_policy(mut self, scope_policy: crate::scope::ScopePolicy) -> Self {
        self.scope_policy = scope_policy;
        self
    }

    /// Builder helper setting [`Self::sync_mode`].
    #[must_use]
    pub fn with_sync_mode(mut self, sync_mode: SyncMode) -> Self {
        self.sync_mode = Some(sync_mode);
        self
    }

    /// Builder helper setting [`Self::wal_replication_mode`].
    #[must_use]
    pub fn with_wal_replication_mode(mut self, mode: WalReplicationMode) -> Self {
        self.wal_replication_mode = Some(mode);
        self
    }

    /// Builder helper setting [`Self::vector_retention`].
    #[must_use]
    pub fn with_vector_retention(mut self, mode: VectorRetentionMode) -> Self {
        self.vector_retention = Some(mode);
        self
    }

    pub(crate) const fn cuda_pool_request(&self) -> fathomdb_embedder::CudaPoolRequest {
        fathomdb_embedder::CudaPoolRequest {
            mode: self.cuda_pool,
            max_size: self.cuda_pool_max_size,
            release_threshold: self.cuda_pool_release_threshold,
        }
    }
}

/// Invalid per-engine settings. Process-wide SQLite mode failures use
/// [`RuntimeConfigurationError`] instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum EngineConfigurationError {
    /// An explicit open policy differs from the persisted store policy.
    PhysicalErasurePolicyMismatch,
    /// A requested value is outside its inclusive accepted range.
    OutOfRange { field: &'static str, value: u64, min: u64, max: u64 },
    /// A derived bounded capacity cannot fit the native platform width.
    CapacityOverflow { field: &'static str },
    /// A GPU pool setting differs from the one already in force in this
    /// process. The pool configuration is fixed by the first open that sets
    /// any pool setting, or else by the environment at the first GPU use,
    /// and closing every engine does not reset it.
    CudaPoolSettingConflict(fathomdb_embedder::CudaPoolSettingConflict),
    /// A `query_stop_words` word or list was refused. `field` is
    /// `query_stop_words.extra` or `query_stop_words.keep`; `index` is the
    /// word's position, `None` for a whole-list refusal.
    QueryStopWords {
        field: &'static str,
        index: Option<usize>,
        reason: fathomdb_query::StopWordRejection,
    },
    /// A `scope_policy` configuration failed validation.
    ScopePolicy { reason: crate::scope::ScopePolicyError },
    /// [`WalReplicationMode::ExternalLitestream`] requires persisted
    /// [`super::PhysicalErasurePolicy::ExplicitMaintenance`] (`ADR-0.8.38 #109`).
    ExternalLitestreamRequiresExplicitMaintenance,
    /// An explicit [`EngineConfig::vector_retention`] differs from the store's
    /// persisted `_fathomdb_embedder_profiles.vector_retention` (`ADR-0.8.40 #116`).
    VectorRetentionMismatch,
}

impl Display for EngineConfigurationError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PhysicalErasurePolicyMismatch => write!(f, "physical erasure policy mismatch"),
            Self::OutOfRange { field, value, min, max } => {
                write!(f, "engine configuration {field}={value} is outside {min}..={max}")
            }
            Self::CapacityOverflow { field } => {
                write!(f, "engine configuration capacity {field} exceeds the platform width")
            }
            Self::CudaPoolSettingConflict(conflict) => conflict.fmt(f),
            Self::QueryStopWords { field, index, reason } => {
                let error = fathomdb_query::StopWordError { field, index: *index, reason: *reason };
                write!(f, "engine configuration {error}")
            }
            Self::ScopePolicy { reason } => write!(f, "engine configuration {reason}"),
            Self::ExternalLitestreamRequiresExplicitMaintenance => write!(
                f,
                "engine configuration wal_replication_mode=external_litestream requires \
                 physical_erasure_policy=explicit_maintenance"
            ),
            Self::VectorRetentionMismatch => write!(f, "vector retention mode mismatch"),
        }
    }
}

impl Error for EngineConfigurationError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResolvedRuntimeConfiguration {
    pub(crate) sync_mode: SyncMode,
    pub(crate) wal_replication_mode: WalReplicationMode,
    pub(crate) scheduler_runtime_threads: usize,
    pub(crate) embedder_pool_size: usize,
    pub(crate) embedder_call_timeout_ms: u64,
    pub(crate) provenance_row_cap: u64,
    pub(crate) slow_threshold_ms: u64,
    pub(crate) embed_waiting_capacity: usize,
    pub(crate) projection_admission_capacity: usize,
    pub(crate) scope_policy: crate::scope::ScopePolicy,
}

impl ResolvedRuntimeConfiguration {
    pub(crate) fn resolve(requested: &EngineConfig) -> Result<Self, EngineConfigurationError> {
        let sync_mode = requested.sync_mode.unwrap_or_default();
        let wal_replication_mode = requested.wal_replication_mode.unwrap_or_default();
        if wal_replication_mode == WalReplicationMode::ExternalLitestream
            && requested.physical_erasure_policy == Some(super::PhysicalErasurePolicy::Autonomous)
        {
            return Err(EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance);
        }
        let scheduler = checked_value(
            "scheduler_runtime_threads",
            requested.scheduler_runtime_threads,
            2,
            1,
            64,
        )?;
        let embedder = checked_value("embedder_pool_size", requested.embedder_pool_size, 5, 1, 64)?;
        let embedder_call_timeout_ms = checked_value(
            "embedder_call_timeout_ms",
            requested.embedder_call_timeout_ms,
            DEFAULT_EMBED_TIMEOUT_MS,
            1,
            u64::from(u32::MAX),
        )?;
        let provenance_row_cap = checked_value(
            "provenance_row_cap",
            requested.provenance_row_cap,
            DEFAULT_PROVENANCE_ROW_CAP,
            0,
            MAX_SAFE_INTEGER,
        )?;
        let slow_threshold_ms = checked_value(
            "slow_threshold_ms",
            requested.slow_threshold_ms,
            DEFAULT_SLOW_THRESHOLD_MS,
            0,
            MAX_SAFE_INTEGER,
        )?;
        if let Some(max_size) = requested.cuda_pool_max_size {
            checked_value(
                "cuda_pool_max_size",
                Some(max_size),
                max_size,
                fathomdb_embedder::CUDA_POOL_MAX_SIZE_MIN,
                u64::MAX,
            )?;
        }
        let scheduler_runtime_threads = usize::try_from(scheduler).map_err(|_| {
            EngineConfigurationError::CapacityOverflow { field: "scheduler_runtime_threads" }
        })?;
        let embedder_pool_size = usize::try_from(embedder).map_err(|_| {
            EngineConfigurationError::CapacityOverflow { field: "embedder_pool_size" }
        })?;
        let embed_waiting_capacity = embedder_pool_size.checked_mul(4).ok_or(
            EngineConfigurationError::CapacityOverflow { field: "embed_waiting_capacity" },
        )?;
        let projection_admission_capacity = scheduler_runtime_threads
            .checked_mul(PROJECTION_COMMIT_BATCH)
            .ok_or(EngineConfigurationError::CapacityOverflow {
                field: "projection_admission_capacity",
            })?;
        let scope_policy = requested
            .scope_policy
            .validated()
            .map_err(|reason| EngineConfigurationError::ScopePolicy { reason })?;
        Ok(Self {
            sync_mode,
            wal_replication_mode,
            scheduler_runtime_threads,
            embedder_pool_size,
            embedder_call_timeout_ms,
            provenance_row_cap,
            slow_threshold_ms,
            embed_waiting_capacity,
            projection_admission_capacity,
            scope_policy,
        })
    }
}

/// Validate `query_stop_words` and build the engine's effective set; unset is
/// the built-in list.
pub(crate) fn resolve_query_stop_words(
    config: &EngineConfig,
) -> Result<fathomdb_query::StopWordSet, EngineConfigurationError> {
    match &config.query_stop_words {
        None => Ok(fathomdb_query::StopWordSet::default()),
        Some(setting) => {
            setting.validate().map_err(|error| EngineConfigurationError::QueryStopWords {
                field: error.field,
                index: error.index,
                reason: error.reason,
            })
        }
    }
}

fn checked_value(
    field: &'static str,
    requested: Option<u64>,
    default: u64,
    min: u64,
    max: u64,
) -> Result<u64, EngineConfigurationError> {
    let value = requested.unwrap_or(default);
    if !(min..=max).contains(&value) {
        return Err(EngineConfigurationError::OutOfRange { field, value, min, max });
    }
    Ok(value)
}

/// Fixes the process's GPU pool configuration for this open, or checks it
/// against the one in force. Runs before any device probe, so the probe's
/// first CUDA device build uses it.
pub(crate) fn claim_cuda_pool(config: &EngineConfig) -> Result<(), EngineConfigurationError> {
    fathomdb_embedder::claim_pool_config(&config.cuda_pool_request())
        .map_err(EngineConfigurationError::CudaPoolSettingConflict)
}

impl Engine {
    /// Return the immutable settings requested at open. Omitted fields remain
    /// `None`; this does not reflect later effective-value setter calls.
    pub fn config(&self) -> &EngineConfig {
        &self.requested_config
    }

    /// Return the validated persisted vector retention mode honored by this open incarnation.
    #[must_use]
    pub fn vector_retention(&self) -> VectorRetentionMode {
        self.vector_retention
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_accepted_scheduler_and_embed_pair_has_exact_distinct_capacities() {
        for scheduler in 1..=64_u64 {
            for embedder in 1..=64_u64 {
                let resolved = ResolvedRuntimeConfiguration::resolve(&EngineConfig {
                    scheduler_runtime_threads: Some(scheduler),
                    embedder_pool_size: Some(embedder),
                    ..EngineConfig::default()
                })
                .unwrap();
                assert_eq!(
                    resolved.projection_admission_capacity,
                    scheduler as usize * PROJECTION_COMMIT_BATCH
                );
                assert_eq!(resolved.embed_waiting_capacity, embedder as usize * 4);
            }
        }
    }

    #[test]
    fn omission_and_explicit_zero_keep_their_distinct_meaning() {
        let default = ResolvedRuntimeConfiguration::resolve(&EngineConfig::default()).unwrap();
        assert_eq!((default.scheduler_runtime_threads, default.embedder_pool_size), (2, 5));
        assert_eq!(default.embed_waiting_capacity, 20);
        assert_eq!(default.embedder_call_timeout_ms, 30_000);
        assert_eq!((default.provenance_row_cap, default.slow_threshold_ms), (1_000_000, 100));
        let zero = ResolvedRuntimeConfiguration::resolve(&EngineConfig {
            provenance_row_cap: Some(0),
            slow_threshold_ms: Some(0),
            ..EngineConfig::default()
        })
        .unwrap();
        assert_eq!((zero.provenance_row_cap, zero.slow_threshold_ms), (0, 0));
    }

    #[test]
    fn upper_bound_and_overflow_policy_are_exact() {
        let max = ResolvedRuntimeConfiguration::resolve(&EngineConfig {
            scheduler_runtime_threads: Some(64),
            embedder_pool_size: Some(64),
            embedder_call_timeout_ms: Some(u64::from(u32::MAX)),
            provenance_row_cap: Some(MAX_SAFE_INTEGER),
            slow_threshold_ms: Some(MAX_SAFE_INTEGER),
            ..EngineConfig::default()
        })
        .unwrap();
        assert_eq!(max.embed_waiting_capacity, 256);
        assert_eq!(max.projection_admission_capacity, 64 * PROJECTION_COMMIT_BATCH);
        assert_eq!(max.embedder_call_timeout_ms, u64::from(u32::MAX));
        assert_eq!(max.provenance_row_cap, MAX_SAFE_INTEGER);
        assert_eq!(max.slow_threshold_ms, MAX_SAFE_INTEGER);

        let invalid = ResolvedRuntimeConfiguration::resolve(&EngineConfig {
            scheduler_runtime_threads: Some(u64::MAX),
            ..EngineConfig::default()
        });
        assert_eq!(
            invalid,
            Err(EngineConfigurationError::OutOfRange {
                field: "scheduler_runtime_threads",
                value: u64::MAX,
                min: 1,
                max: 64,
            })
        );
    }
}
