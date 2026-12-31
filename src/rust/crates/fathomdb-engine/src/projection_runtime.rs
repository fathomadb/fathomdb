use super::*;

/// Production pending scan selected by the test-only page inspector.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug)]
pub enum ProjectionScanForTest {
    /// Scheduler candidates, including their current projection generation.
    Scheduler,
    /// Readiness candidates, optionally bounded above by a cursor.
    CandidatePage,
}

/// One execution of the production pending scan on the engine connection.
#[cfg(feature = "test-hooks")]
#[derive(Debug)]
pub struct ProjectionScanPageForTest {
    /// Exact production query text.
    pub sql: String,
    /// Returned cursor and kind pairs, in query order.
    pub rows: Vec<(u64, String)>,
    /// SQLite virtual-machine steps for this execution only.
    pub vm_steps: i32,
    /// Query-plan entries encoded as `id|parent|detail`.
    pub plan: Vec<String>,
}

/// The reason [`ProjectionRuntimeStatus::runtime_embedder_available`] is false.
///
/// This facade is deliberately distinct from the internal lifecycle
/// `ProjectionStatus`: it describes this open engine session's ability to run
/// the shared dense pipeline, not the terminal state of a canonical row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectionRuntimeUnavailabilityReason {
    /// A usable dense runtime is attached, so there is no unavailability.
    None,
    /// This engine session was opened without an attached embedder.
    NoRuntime,
}

impl ProjectionRuntimeUnavailabilityReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NoRuntime => "no_runtime",
        }
    }
}

/// The dense-readiness projection of [`ProjectionRuntimeStatusEntry`].
///
/// `NotDeclared` means that the declaration has no *effective* vector arm.
/// The remaining states reuse the shared runtime/readiness facts, which are
/// corpus-wide until the engine gains per-projection dense work tracking.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectionStatusDenseReadiness {
    /// The declaration has no `searchable` + vector sub-object pair.
    NotDeclared,
    /// An effective vector arm exists but this session has no usable runtime.
    Unavailable,
    /// An effective vector arm has eligible outstanding shared dense work.
    Embedding,
    /// An effective vector arm's shared dense work is quiescent.
    Ready,
}

impl ProjectionStatusDenseReadiness {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotDeclared => "not_declared",
            Self::Unavailable => "unavailable",
            Self::Embedding => "embedding",
            Self::Ready => "ready",
        }
    }
}

/// One declaration's current dense status in [`ProjectionRuntimeStatus`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectionRuntimeStatusEntry {
    /// Declared projection name. Entries are returned in ascending `(name, entity_class)` order.
    pub name: String,
    /// Entity class targeted by this declaration (`Node` or `Edge`).
    pub entity_class: PropertyEntityClass,
    /// Current dense state for this declaration's effective vector arm.
    pub dense_readiness: ProjectionStatusDenseReadiness,
}

/// A pure, current view of projection-runtime facts for one open engine session.
///
/// `runtime_embedder_available` and its reason describe the dense runtime, not
/// whether any projection is declared. `projections` contains one entry per
/// durable declaration, sorted by name. `vector_unsupported_kinds` is current
/// and declaration-scoped: it is empty unless at least one declaration has an
/// effective (`searchable` + vector) arm.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectionRuntimeStatus {
    /// Committed stored-head extent facts or truthful cache availability.
    pub vector_coverage: StoredHeadCoverageV1,
    /// Whether an attached embedder passed the identity/equivalence safeguards.
    pub runtime_embedder_available: bool,
    /// `None` exactly when `runtime_embedder_available` is true.
    pub runtime_unavailability_reason: ProjectionRuntimeUnavailabilityReason,
    /// One sorted entry for every durable declaration.
    pub projections: Vec<ProjectionRuntimeStatusEntry>,
    /// Sorted, deduplicated permanently non-committable kinds for an effective arm.
    pub vector_unsupported_kinds: Vec<String>,
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn projection_status(
    connection: &Connection,
    kind: &str,
) -> Result<lifecycle::ProjectionStatus, EngineError> {
    let latest = connection
        .query_row(
            "SELECT COALESCE(MAX(write_cursor), 0) FROM canonical_nodes WHERE kind = ?1",
            [kind],
            |row| row.get::<_, u64>(0),
        )
        .map_err(|_| EngineError::Storage)?;
    if latest == 0 {
        return Ok(lifecycle::ProjectionStatus::UpToDate);
    }
    let pending: u64 = connection
        .query_row(
            "SELECT COUNT(*)
             FROM canonical_nodes
             LEFT JOIN _fathomdb_projection_terminal
               ON _fathomdb_projection_terminal.write_cursor = canonical_nodes.write_cursor
             WHERE canonical_nodes.kind = ?1
               AND _fathomdb_projection_terminal.write_cursor IS NULL",
            [kind],
            |row| row.get(0),
        )
        .map_err(|_| EngineError::Storage)?;
    if pending > 0 {
        return Ok(lifecycle::ProjectionStatus::Pending);
    }
    match terminal_state_for_cursor(connection, latest).map_err(|_| EngineError::Storage)? {
        Some(state) if state == "failed" => Ok(lifecycle::ProjectionStatus::Failed),
        _ => Ok(lifecycle::ProjectionStatus::UpToDate),
    }
}

const PROJECTION_RUNTIME_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_PROJECTION_RETRY_DELAYS_MS: [u64; 3] = [1_000, 4_000, 16_000];
pub(crate) const PROJECTION_TEMPORAL_WAKE_POLL: Duration = Duration::from_secs(1);
pub(crate) const PROJECTION_CURSOR_KEY: &str = "projection_cursor";
pub(crate) const PROJECTION_COMMIT_BATCH: usize = 64;

/// Internal closure computing exact post-truncation token lengths for a batch
/// of texts using the active CPU `CandleBgeEmbedder`'s tokenizer without
/// widening the `Axis E` (`fathomdb-embedder-api`) trait.
pub(crate) type TokenLengthFn =
    Arc<dyn Fn(&[&str]) -> Result<Vec<usize>, fathomdb_embedder_api::EmbedderError> + Send + Sync>;

/// Phase-1 qualification default (fail-closed until all 5 ADR #115 gates pass
/// with ratified `scale-10k.json` provenance).
pub(crate) const CPU_PACING_DEFAULT_ENABLED: bool = false;

/// Internal Candle CPU micro-batch + foreground-yield pacing configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CpuBatchPacingConfig {
    pub(crate) enabled: bool,
    pub(crate) priority_fg: bool,
    pub(crate) yield_proj_to_fg: bool,
    pub(crate) max_active_proj: usize,
    pub(crate) max_consecutive_fg: usize,
    pub(crate) proj_queue_capacity: usize,
    pub(crate) max_batch: usize,
    pub(crate) token_budget: usize,
    pub(crate) yield_max_wait_ms: u64,
}

impl CpuBatchPacingConfig {
    pub(crate) const fn disabled() -> Self {
        Self {
            enabled: false,
            priority_fg: false,
            yield_proj_to_fg: false,
            max_active_proj: usize::MAX,
            max_consecutive_fg: usize::MAX,
            proj_queue_capacity: 0,
            max_batch: 1,
            token_budget: 256,
            yield_max_wait_ms: 50,
        }
    }

    pub(crate) fn resolve_for_cpu(pool_size: usize, has_token_lengths: bool) -> Self {
        Self::resolve_for_cpu_with_env(pool_size, has_token_lengths, |name| {
            std::env::var(name).ok()
        })
    }

    pub(crate) fn resolve_for_cpu_with_env(
        pool_size: usize,
        has_token_lengths: bool,
        env_var: impl Fn(&str) -> Option<String>,
    ) -> Self {
        if !has_token_lengths {
            return Self::disabled();
        }
        let parse_bool = |name: &str, default: bool| -> bool {
            match env_var(name).as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
                Some("0" | "false" | "off") => false,
                Some("1" | "true" | "on") => true,
                _ => default,
            }
        };
        let enabled = parse_bool("FATHOMDB_CPU_PACING", CPU_PACING_DEFAULT_ENABLED);
        if !enabled {
            return Self::disabled();
        }
        let parse_usize_clamped = |name: &str, default: usize, min: usize, max: usize| -> usize {
            env_var(name)
                .and_then(|s| s.trim().parse::<usize>().ok())
                .filter(|&v| v >= min)
                .map(|v| v.clamp(min, max))
                .unwrap_or(default.clamp(min, max))
        };
        let parse_u64_clamped = |name: &str, default: u64, min: u64, max: u64| -> u64 {
            env_var(name)
                .and_then(|s| s.trim().parse::<u64>().ok())
                .map(|v| v.clamp(min, max))
                .unwrap_or(default.clamp(min, max))
        };
        let pool_cap = pool_size.max(1);
        let priority_fg = parse_bool("FATHOMDB_EMBED_PRIORITY", true);
        let yield_proj_to_fg = parse_bool("FATHOMDB_PROJECTION_YIELD", true);
        let max_active_proj = parse_usize_clamped("FATHOMDB_PROJECTION_MAX_ACTIVE", 1, 1, pool_cap);
        let max_consecutive_fg =
            parse_usize_clamped("FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG", 4, 1, 64);
        let max_batch =
            parse_usize_clamped("FATHOMDB_PROJECTION_MAX_BATCH", 8, 1, PROJECTION_COMMIT_BATCH);
        let token_budget = parse_usize_clamped("FATHOMDB_PROJECTION_TOKEN_BUDGET", 256, 1, 8192);
        let yield_max_wait_ms = parse_u64_clamped("FATHOMDB_PROJECTION_YIELD_MAX_MS", 50, 0, 1000);
        Self {
            enabled: true,
            priority_fg,
            yield_proj_to_fg,
            max_active_proj,
            max_consecutive_fg,
            proj_queue_capacity: pool_cap.saturating_mul(2).max(1),
            max_batch,
            token_budget,
            yield_max_wait_ms,
        }
    }

    pub(crate) const fn dispatch_pacing(&self) -> crate::embed_dispatch::CpuDispatchPacing {
        if !self.enabled {
            crate::embed_dispatch::CpuDispatchPacing::disabled()
        } else {
            crate::embed_dispatch::CpuDispatchPacing {
                priority_fg: self.priority_fg,
                yield_proj_to_fg: self.yield_proj_to_fg,
                max_active_proj: self.max_active_proj,
                max_consecutive_fg: self.max_consecutive_fg,
                proj_queue_capacity: self.proj_queue_capacity,
            }
        }
    }
}

/// One private numeric runtime instant; row counts are not active thread counts.
#[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
#[derive(Clone, Debug, serde::Serialize)]
#[doc(hidden)]
pub struct Slice30ProjectionSnapshotForTest {
    /// Resolved number of projection scheduler worker threads.
    pub scheduler_runtime_threads: usize,
    /// Resolved provider dispatch worker count.
    pub embedder_pool_size: usize,
    /// Resolved row admission limit shared by queued and active jobs.
    pub admission_capacity: usize,
    /// Rows currently assigned to projection workers.
    pub active_jobs: usize,
    /// Currently executing dispatcher scans.
    pub active_scans: usize,
    /// Rows in the projection worker queue.
    pub queued_jobs: usize,
    /// Number of actual admitted write cursors retained in-flight.
    pub in_flight_count: usize,
    /// Whether dispatcher scheduling is held.
    pub frozen: bool,
    /// Whether a dispatcher scan is pending.
    pub pending_scan: bool,
    /// Whether runtime shutdown has been requested.
    pub stopping: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ProjectionJob {
    pub(crate) cursor: u64,
    pub(crate) kind: String,
    pub(crate) body: String,
    pub(crate) generation_id: ProjectionGenerationId,
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    pub(crate) observation: Option<crate::slice30_observer::ProjectionTicket>,
}

#[derive(Debug, Default)]
pub(crate) struct ProjectionRuntimeState {
    pub(crate) active_jobs: usize,
    pub(crate) active_scans: usize,
    pub(crate) queued_jobs: usize,
    pub(crate) frozen: bool,
    pub(crate) pending_scan: bool,
    pub(crate) next_temporal_scan_epoch_s: Option<i64>,
    pub(crate) stopping: bool,
    pub(crate) in_flight: BTreeSet<u64>,
}

pub(crate) struct ProjectionRuntimeShared {
    pub(crate) path: PathBuf,
    pub(crate) sync_mode: SyncMode,
    pub(crate) wal_replication_mode: WalReplicationMode,
    pub(crate) worker_count: usize,
    pub(crate) admission_capacity: usize,
    pub(crate) has_embedder: bool,
    pub(crate) embedder_identity: EmbedderIdentity,
    /// Host-owned lifecycle diagnostics for worker failures, which occur on
    /// background connections rather than through an `Engine` method call.
    pub(crate) subscribers: Arc<lifecycle::SubscriberRegistry>,
    pub(crate) counters: Arc<lifecycle::Counters>,
    pub(crate) wal_attribution: Arc<WalAttributionCollector>,
    pub(crate) status_cache:
        Option<Arc<crate::projection_generation::ProjectionGenerationStatusCache>>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) managed_connections: Arc<ManagedConnectionRegistry>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) runtime_inventory_request: Mutex<Option<RuntimeConnectionInventoryRequest>>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) runtime_native_state_request: Mutex<Option<RuntimeNativeStateRequest>>,
    pub(crate) state: Mutex<ProjectionRuntimeState>,
    pub(crate) state_cvar: Condvar,
    pub(crate) queue: Mutex<VecDeque<ProjectionJob>>,
    pub(crate) queue_cvar: Condvar,
    pub(crate) retry_delays_ms: Mutex<Vec<u64>>,
    pub(crate) embed_dispatch: Arc<EmbedDispatcher>,
    pub(crate) cpu_pacing: CpuBatchPacingConfig,
    pub(crate) token_lengths_fn: Mutex<Option<TokenLengthFn>>,
    /// EU-5b — streaming mean accumulator for the per-workspace mean
    /// pinning lifecycle (`dev/design/embedder.md` §0.3). `Some(_)` iff
    /// the identity is MC-required AND no mean has been pinned yet on
    /// disk. The accumulator graduates to `None` after the at-pin
    /// commit; subsequent docs feed nothing.
    pub(crate) mean_accumulator: Mutex<Option<MeanAccumulator>>,
    /// EU-5b — `MeanVecPinned` events queued by the projection-commit
    /// transaction for the next test-seam drain. Production callers
    /// consume these via the `OpenReport.embedder_events` channel; the
    /// drain seam is `Engine::drain_mean_centering_events_for_test`.
    pub(crate) pending_events: Mutex<Vec<EmbedderEvent>>,
    /// EU-5f — serializes the body of `commit_projection_outcomes` across
    /// the configured projection worker connections. Each worker commits on
    /// its own connection; holding this gate for the whole commit makes the
    /// commit transactions totally ordered, which is what makes the at-pin
    /// re-quantize pass provably complete (every row is wholly before or
    /// after the unique pin tx, so none can survive un-centered). Embedding
    /// (`run_projection_job`) runs OUTSIDE the gate and stays parallel.
    pub(crate) commit_gate: Mutex<()>,
    /// Test-only vector-candidate fanout override for the search hot path.
    /// It defaults to `SEARCH_RERANK_LIMIT` (10); the test seam may raise it
    /// so recall tests can inspect deeper vector candidates. It never changes
    /// the caller-requested final result limit or visible result cardinality.
    pub(crate) search_limit_override: AtomicUsize,
    /// Slice 10 / G12-recency — dedicated recency-reweight flag, **off by
    /// default** (NOT `fusion_mode`). When set, fused hits are reweighted toward
    /// the more recent `write_cursor` AFTER bit-KNN. Flipped by the
    /// `set_recency_reweight_enabled_for_test` seam; no production toggle yet.
    pub(crate) recency_reweight_enabled: AtomicBool,
    /// 0.8.16 Slice 5 / F9 — dedicated importance/confidence reweight flag,
    /// **off by default** (mirrors `recency_reweight_enabled`; NOT `fusion_mode`).
    /// When set, fused hits are multiplicatively reweighted by node `importance`
    /// (`canonical_nodes.importance`) and edge `confidence`
    /// (`canonical_edges.confidence`) AFTER bit-KNN + RRF fusion — `NULL ⇒ neutral
    /// (1.0)`. Flipped by `set_importance_reweight_enabled_for_test`; no production
    /// toggle yet (F9 ships OFF-by-default as a MECHANISM, no eval-quality claim).
    pub(crate) importance_reweight_enabled: AtomicBool,
    /// GA-2 / Slice-40 (◆ B-1) measurement seam, **off by default**. When set,
    /// `read_search_in_tx` returns the pre-fusion VECTOR-branch ranking
    /// (bit-KNN K=192 + f32 rerank) verbatim — the ANN-quantization fidelity
    /// signal — INSTEAD of the unconditional RRF-fused result. This changes
    /// nothing for any production caller (the flag is never set outside the
    /// `eu7` recall harness via `set_vector_stage_only_for_test`); it does NOT
    /// reintroduce a `fusion_mode` knob (RRF stays unconditional) and does NOT
    /// alter `fuse_rrf` / `rerank_fused` / recency. It only lets the AC-075
    /// recall gate measure ANN+ vector top-10 vs the exact-f32 VECTOR top-10
    /// ground truth in isolation (the quantization-FIDELITY axis the 0.90 floor
    /// is defined to measure), not the hybrid `search()` output.
    pub(crate) vector_stage_only_for_test: AtomicBool,
    /// 0.7.2 PR-2b — test-only fault injection: when set, `recompute_mean_in_tx`
    /// errors AFTER writing `mean_vec` but BEFORE finishing the re-quantize
    /// pass, so the crash-atomicity test can prove the whole recompute rolls
    /// back (no half-recentered corpus). One-shot (cleared on consume).
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) force_recompute_failure: AtomicBool,
    /// TC-91 — one-shot worker-commit fault seam. `0` is disabled, `1`
    /// requests a synthetic SQLite busy error, and `2` a rusqlite-layer
    /// storage error immediately before commit.
    /// Kept entirely in the runtime and compiled only for tests.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) force_projection_commit_failure: AtomicUsize,
    /// TC-91 test-only rendezvous after error reporting and before worker
    /// cleanup. It proves a stop in that window leaves canonical pending work
    /// for the next open rather than relying on an in-memory retry queue.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) projection_commit_failure_pause: Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>>,
    /// Slice 65: test-only rendezvous after a projection worker acquires its
    /// real `BEGIN IMMEDIATE` transaction. It must not report queued work as a
    /// live transaction.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) projection_worker_transaction_pause: Mutex<Option<(mpsc::Sender<()>, Receiver<()>)>>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) projection_scan_pause: Mutex<Option<(mpsc::Sender<()>, Receiver<()>)>>,
    /// Slice 40: one-shot rendezvous after dispatch has queued a captured-
    /// generation job and before any worker removes it from the queue.
    #[cfg(feature = "test-hooks")]
    pub(crate) projection_worker_queued_pause: Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>>,
    /// Slice 40: one-shot rendezvous after embedding and immediately before
    /// the worker attempts to acquire SQLite's write lock.
    #[cfg(feature = "test-hooks")]
    pub(crate) projection_worker_before_write_lock_pause:
        Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>>,
    /// TC-91 test-only acknowledgement after `stopping` is set and before a
    /// close joins workers, used with `projection_commit_failure_pause`.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) projection_stop_ack: Mutex<Option<Arc<Barrier>>>,
}

impl std::fmt::Debug for ProjectionRuntimeShared {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectionRuntimeShared")
            .field("path", &self.path)
            .field("embedder_identity", &self.embedder_identity)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub(crate) struct ProjectionRuntime {
    pub(crate) shared: Arc<ProjectionRuntimeShared>,
    dispatcher: Mutex<Option<JoinHandle<()>>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum ProjectionRuntimeStartupRole {
    Dispatcher(usize),
    Worker(usize),
}

impl ProjectionRuntimeStartupRole {
    fn label(self) -> String {
        match self {
            Self::Dispatcher(index) => format!("dispatcher:{index}"),
            Self::Worker(index) => format!("worker:{index}"),
        }
    }
}

#[derive(Debug)]
pub(crate) struct ProjectionRuntimeStartupReport {
    pub(crate) role: ProjectionRuntimeStartupRole,
    pub(crate) stage: Result<(), &'static str>,
}

#[derive(Debug)]
pub(crate) enum ProjectionRuntimeStartupMessage {
    Setup(ProjectionRuntimeStartupReport),
    ServiceReady(ProjectionRuntimeStartupRole),
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum ProjectionRuntimeStartupFaultForTest {
    SetupFailure(ProjectionRuntimeStartupRole),
    DuplicateReport {
        role: ProjectionRuntimeStartupRole,
        reported_as: ProjectionRuntimeStartupRole,
    },
    MissingReport(ProjectionRuntimeStartupRole),
    StallUntilStop(ProjectionRuntimeStartupRole),
    ExitAfterReport(ProjectionRuntimeStartupRole),
}

#[cfg(test)]
impl ProjectionRuntimeStartupFaultForTest {
    pub(crate) fn targets(self, role: ProjectionRuntimeStartupRole) -> bool {
        match self {
            Self::SetupFailure(target)
            | Self::MissingReport(target)
            | Self::StallUntilStop(target)
            | Self::ExitAfterReport(target) => target == role,
            Self::DuplicateReport { role: target, .. } => target == role,
        }
    }
}

fn missing_projection_runtime_roles(
    expected: &BTreeSet<ProjectionRuntimeStartupRole>,
    observed: &BTreeSet<ProjectionRuntimeStartupRole>,
) -> String {
    expected.difference(observed).map(|role| role.label()).collect::<Vec<_>>().join(",")
}

fn projection_startup_roles(worker_count: usize) -> BTreeSet<ProjectionRuntimeStartupRole> {
    std::iter::once(ProjectionRuntimeStartupRole::Dispatcher(0))
        .chain((0..worker_count).map(ProjectionRuntimeStartupRole::Worker))
        .collect()
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn projection_wal_roles(worker_count: usize) -> BTreeSet<(WalAttributionRole, usize)> {
    std::iter::once((WalAttributionRole::ProjectionDispatcher, 0))
        .chain((0..worker_count).map(|index| (WalAttributionRole::ProjectionWorker, index)))
        .collect()
}

impl ProjectionRuntime {
    /// Construct a zero-thread inert runtime for `Engine::open_readonly`.
    /// Spawns zero dispatcher and zero projection worker threads.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn readonly_inert(
        path: PathBuf,
        embed_dispatch: Arc<EmbedDispatcher>,
        embedder_identity: EmbedderIdentity,
        has_embedder: bool,
        subscribers: Arc<lifecycle::SubscriberRegistry>,
        counters: Arc<lifecycle::Counters>,
        wal_attribution: Arc<WalAttributionCollector>,
        config: ResolvedRuntimeConfiguration,
        #[cfg(any(test, feature = "test-hooks"))] managed_connections: Arc<
            ManagedConnectionRegistry,
        >,
    ) -> Self {
        let shared = Arc::new(ProjectionRuntimeShared {
            path,
            sync_mode: config.sync_mode,
            wal_replication_mode: config.wal_replication_mode,
            worker_count: 0,
            admission_capacity: config.projection_admission_capacity,
            has_embedder,
            embed_dispatch,
            cpu_pacing: CpuBatchPacingConfig::disabled(),
            token_lengths_fn: Mutex::new(None),
            embedder_identity,
            subscribers,
            counters,
            wal_attribution,
            status_cache: None,
            #[cfg(any(test, feature = "test-hooks"))]
            managed_connections,
            #[cfg(any(test, feature = "test-hooks"))]
            runtime_inventory_request: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            runtime_native_state_request: Mutex::new(None),
            state: Mutex::new(ProjectionRuntimeState {
                stopping: true,
                ..ProjectionRuntimeState::default()
            }),
            state_cvar: Condvar::new(),
            queue: Mutex::new(VecDeque::new()),
            queue_cvar: Condvar::new(),
            retry_delays_ms: Mutex::new(DEFAULT_PROJECTION_RETRY_DELAYS_MS.to_vec()),
            mean_accumulator: Mutex::new(None),
            pending_events: Mutex::new(Vec::new()),
            commit_gate: Mutex::new(()),
            search_limit_override: AtomicUsize::new(SEARCH_RERANK_LIMIT),
            recency_reweight_enabled: AtomicBool::new(false),
            importance_reweight_enabled: AtomicBool::new(false),
            vector_stage_only_for_test: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            force_recompute_failure: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            force_projection_commit_failure: AtomicUsize::new(0),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_commit_failure_pause: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_worker_transaction_pause: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_scan_pause: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            projection_worker_queued_pause: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            projection_worker_before_write_lock_pause: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_stop_ack: Mutex::new(None),
        });
        Self { shared, dispatcher: Mutex::new(None), workers: Mutex::new(Vec::new()) }
    }

    pub(crate) fn queue_depth(&self) -> usize {
        self.shared.queue.lock().map(|q| q.len()).unwrap_or(0)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        path: PathBuf,
        embedder: Option<Arc<dyn Embedder>>,
        embed_dispatch: Arc<EmbedDispatcher>,
        embedder_identity: EmbedderIdentity,
        mean_already_pinned: bool,
        subscribers: Arc<lifecycle::SubscriberRegistry>,
        counters: Arc<lifecycle::Counters>,
        wal_attribution: Arc<WalAttributionCollector>,
        status_cache: Option<Arc<crate::projection_generation::ProjectionGenerationStatusCache>>,
        config: ResolvedRuntimeConfiguration,
        cpu_pacing: CpuBatchPacingConfig,
        token_lengths_fn: Option<TokenLengthFn>,
        #[cfg(any(test, feature = "test-hooks"))] managed_connections: Arc<
            ManagedConnectionRegistry,
        >,
    ) -> Result<Self, EngineOpenError> {
        Self::new_with_startup_control(
            path,
            embedder,
            embed_dispatch,
            embedder_identity,
            mean_already_pinned,
            subscribers,
            counters,
            wal_attribution,
            status_cache,
            config,
            cpu_pacing,
            token_lengths_fn,
            #[cfg(any(test, feature = "test-hooks"))]
            managed_connections,
            PROJECTION_RUNTIME_STARTUP_TIMEOUT,
            #[cfg(test)]
            None,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_for_test(
        path: PathBuf,
        embedder: Option<Arc<dyn Embedder>>,
        embedder_identity: EmbedderIdentity,
        mean_already_pinned: bool,
        subscribers: Arc<lifecycle::SubscriberRegistry>,
        wal_attribution: Arc<WalAttributionCollector>,
        config: ResolvedRuntimeConfiguration,
        managed_connections: Arc<ManagedConnectionRegistry>,
        startup_timeout: Duration,
        startup_fault: Option<ProjectionRuntimeStartupFaultForTest>,
    ) -> Result<Self, EngineOpenError> {
        let embed_dispatch = Arc::new(
            EmbedDispatcher::new(
                embedder.clone(),
                config.embedder_pool_size,
                Duration::from_millis(config.embedder_call_timeout_ms),
            )
            .map_err(|error| EngineOpenError::Io { message: error.to_string() })?,
        );
        Self::new_with_startup_control(
            path,
            embedder,
            embed_dispatch,
            embedder_identity,
            mean_already_pinned,
            subscribers,
            Arc::new(lifecycle::Counters::new()),
            wal_attribution,
            None,
            config,
            CpuBatchPacingConfig::disabled(),
            None,
            managed_connections,
            startup_timeout,
            startup_fault,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_startup_control(
        path: PathBuf,
        embedder: Option<Arc<dyn Embedder>>,
        embed_dispatch: Arc<EmbedDispatcher>,
        embedder_identity: EmbedderIdentity,
        mean_already_pinned: bool,
        subscribers: Arc<lifecycle::SubscriberRegistry>,
        counters: Arc<lifecycle::Counters>,
        wal_attribution: Arc<WalAttributionCollector>,
        status_cache: Option<Arc<crate::projection_generation::ProjectionGenerationStatusCache>>,
        config: ResolvedRuntimeConfiguration,
        cpu_pacing: CpuBatchPacingConfig,
        token_lengths_fn: Option<TokenLengthFn>,
        #[cfg(any(test, feature = "test-hooks"))] managed_connections: Arc<
            ManagedConnectionRegistry,
        >,
        startup_timeout: Duration,
        #[cfg(test)] startup_fault: Option<ProjectionRuntimeStartupFaultForTest>,
    ) -> Result<Self, EngineOpenError> {
        // EU-5b/EU-5f — only allocate the streaming accumulator when the
        // workspace's identity is MC-required AND no mean has been pinned
        // yet on disk. Allocating it for an already-pinned workspace would
        // let a later 256-doc run RE-pin and overwrite the compute-once
        // mean (violating `dev/design/embedder.md` §0.3). Other identities
        // pay no memory cost (`Option::None`).
        let mc_required = identity_requires_mean_centering(&embedder_identity);
        let mean_accumulator = if mc_required && !mean_already_pinned {
            Some(MeanAccumulator::new(embedder_identity.dimension as usize))
        } else {
            None
        };
        let shared = Arc::new(ProjectionRuntimeShared {
            path,
            sync_mode: config.sync_mode,
            wal_replication_mode: config.wal_replication_mode,
            worker_count: config.scheduler_runtime_threads,
            admission_capacity: config.projection_admission_capacity,
            has_embedder: embedder.is_some(),
            embed_dispatch,
            cpu_pacing,
            token_lengths_fn: Mutex::new(token_lengths_fn),
            embedder_identity,
            subscribers,
            counters,
            wal_attribution,
            status_cache,
            #[cfg(any(test, feature = "test-hooks"))]
            managed_connections,
            #[cfg(any(test, feature = "test-hooks"))]
            runtime_inventory_request: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            runtime_native_state_request: Mutex::new(None),
            state: Mutex::new(ProjectionRuntimeState::default()),
            state_cvar: Condvar::new(),
            queue: Mutex::new(VecDeque::new()),
            queue_cvar: Condvar::new(),
            retry_delays_ms: Mutex::new(DEFAULT_PROJECTION_RETRY_DELAYS_MS.to_vec()),
            mean_accumulator: Mutex::new(mean_accumulator),
            pending_events: Mutex::new(Vec::new()),
            commit_gate: Mutex::new(()),
            search_limit_override: AtomicUsize::new(SEARCH_RERANK_LIMIT),
            recency_reweight_enabled: AtomicBool::new(false),
            importance_reweight_enabled: AtomicBool::new(false),
            vector_stage_only_for_test: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            force_recompute_failure: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-hooks"))]
            force_projection_commit_failure: AtomicUsize::new(0),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_commit_failure_pause: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_worker_transaction_pause: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_scan_pause: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            projection_worker_queued_pause: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            projection_worker_before_write_lock_pause: Mutex::new(None),
            #[cfg(any(test, feature = "test-hooks"))]
            projection_stop_ack: Mutex::new(None),
        });

        let (startup_send, startup_receive) = mpsc::channel();
        let mut service_requests = BTreeMap::new();
        let (dispatcher_service_send, dispatcher_service_receive) = mpsc::channel();
        service_requests
            .insert(ProjectionRuntimeStartupRole::Dispatcher(0), dispatcher_service_send);
        let dispatcher_shared = Arc::clone(&shared);
        let dispatcher_startup = startup_send.clone();
        let dispatcher = thread::Builder::new()
            .name("fathomdb-projection-dispatcher-0".to_string())
            .spawn(move || {
                projection_dispatcher_loop(
                    dispatcher_shared,
                    0,
                    dispatcher_startup,
                    dispatcher_service_receive,
                    #[cfg(test)]
                    startup_fault,
                )
            })
            .map_err(|_| EngineOpenError::Io {
                message: "could not start projection dispatcher".to_string(),
            })?;

        let mut workers = Vec::with_capacity(shared.worker_count);
        for worker_idx in 0..shared.worker_count {
            let (worker_service_send, worker_service_receive) = mpsc::channel();
            service_requests
                .insert(ProjectionRuntimeStartupRole::Worker(worker_idx), worker_service_send);
            let worker_shared = Arc::clone(&shared);
            let worker_startup = startup_send.clone();
            let spawn_result = thread::Builder::new()
                .name(format!("fathomdb-projection-worker-{worker_idx}"))
                .spawn(move || {
                    projection_worker_loop(
                        worker_shared,
                        worker_idx,
                        worker_startup,
                        worker_service_receive,
                        #[cfg(test)]
                        startup_fault,
                    )
                });
            match spawn_result {
                Ok(worker) => workers.push(worker),
                Err(_) => {
                    drop(startup_send);
                    drop(service_requests);
                    let runtime = Self {
                        shared,
                        dispatcher: Mutex::new(Some(dispatcher)),
                        workers: Mutex::new(workers),
                    };
                    runtime.stop();
                    return Err(EngineOpenError::Io {
                        message: format!("could not start projection worker:{worker_idx}"),
                    });
                }
            }
        }
        drop(startup_send);

        let runtime =
            Self { shared, dispatcher: Mutex::new(Some(dispatcher)), workers: Mutex::new(workers) };
        if let Err(error) =
            runtime.await_startup(startup_receive, service_requests, startup_timeout)
        {
            runtime.stop();
            return Err(error);
        }
        Ok(runtime)
    }

    fn await_startup(
        &self,
        startup: Receiver<ProjectionRuntimeStartupMessage>,
        service_requests: BTreeMap<ProjectionRuntimeStartupRole, mpsc::Sender<()>>,
        timeout: Duration,
    ) -> Result<(), EngineOpenError> {
        let expected = projection_startup_roles(self.shared.worker_count);
        let mut observed = BTreeSet::new();
        let deadline = Instant::now() + timeout;

        while observed.len() < expected.len() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let message = match startup.recv_timeout(remaining) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(EngineOpenError::Io {
                        message: format!(
                            "projection runtime startup timed out after {}ms; missing roles: {}",
                            timeout.as_millis(),
                            missing_projection_runtime_roles(&expected, &observed)
                        ),
                    });
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(EngineOpenError::Io {
                        message: format!(
                            "projection runtime startup disconnected; missing roles: {}",
                            missing_projection_runtime_roles(&expected, &observed)
                        ),
                    });
                }
            };
            let ProjectionRuntimeStartupMessage::Setup(report) = message else {
                return Err(EngineOpenError::Io {
                    message: "projection runtime reported service readiness before setup completed"
                        .to_string(),
                });
            };
            if !expected.contains(&report.role) {
                return Err(EngineOpenError::Io {
                    message: format!(
                        "projection runtime startup reported unexpected role {}",
                        report.role.label()
                    ),
                });
            }
            if !observed.insert(report.role) {
                return Err(EngineOpenError::Io {
                    message: format!(
                        "projection runtime startup reported duplicate role {}",
                        report.role.label()
                    ),
                });
            }
            if let Err(stage) = report.stage {
                return Err(EngineOpenError::Io {
                    message: format!(
                        "projection runtime {} failed during {stage}",
                        report.role.label()
                    ),
                });
            }
        }

        for (role, request) in service_requests {
            request.send(()).map_err(|_| EngineOpenError::Io {
                message: format!(
                    "projection runtime service request disconnected for {}",
                    role.label()
                ),
            })?;
        }

        let mut service_ready = BTreeSet::new();
        while service_ready.len() < expected.len() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let message = match startup.recv_timeout(remaining) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(EngineOpenError::Io {
                        message: format!(
                            "projection runtime service readiness timed out after {}ms; missing roles: {}",
                            timeout.as_millis(),
                            missing_projection_runtime_roles(&expected, &service_ready)
                        ),
                    });
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(EngineOpenError::Io {
                        message: format!(
                            "projection runtime service readiness disconnected; missing roles: {}",
                            missing_projection_runtime_roles(&expected, &service_ready)
                        ),
                    });
                }
            };
            let ProjectionRuntimeStartupMessage::ServiceReady(role) = message else {
                return Err(EngineOpenError::Io {
                    message: "projection runtime reported an extra setup message during service readiness"
                        .to_string(),
                });
            };
            if !expected.contains(&role) {
                return Err(EngineOpenError::Io {
                    message: format!(
                        "projection runtime service readiness reported unexpected role {}",
                        role.label()
                    ),
                });
            }
            if !service_ready.insert(role) {
                return Err(EngineOpenError::Io {
                    message: format!(
                        "projection runtime service readiness reported duplicate role {}",
                        role.label()
                    ),
                });
            }
        }
        Ok(())
    }

    pub(crate) fn notify_new_work(&self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.pending_scan = true;
            state.next_temporal_scan_epoch_s = None;
            self.shared.state_cvar.notify_all();
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn report_runtime_connection_inventory_for_test(
        &self,
    ) -> Result<Vec<(WalAttributionRole, usize, bool)>, &'static str> {
        let pending = projection_wal_roles(self.shared.worker_count);
        let expected_count = pending.len();
        let (respond, received) = mpsc::sync_channel(expected_count);
        let mut request =
            self.shared.runtime_inventory_request.lock().map_err(|_| "request_lock")?;
        if request.is_some() {
            return Err("request_already_active");
        }
        *request = Some(RuntimeConnectionInventoryRequest { pending, respond });
        drop(request);
        self.shared.state_cvar.notify_all();
        self.shared.queue_cvar.notify_all();

        let mut facts = Vec::with_capacity(expected_count);
        for _ in 0..expected_count {
            facts.push(
                received
                    .recv_timeout(Duration::from_secs(2))
                    .map_err(|_| "runtime_reply_timeout")?,
            );
        }
        Ok(facts)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn report_runtime_native_state_inventory_for_test(
        &self,
    ) -> Result<Vec<NativeConnectionStateFact>, &'static str> {
        let pending = projection_wal_roles(self.shared.worker_count);
        let expected_count = pending.len();
        let (respond, received) = mpsc::sync_channel(expected_count);
        let mut request =
            self.shared.runtime_native_state_request.lock().map_err(|_| "native_request_lock")?;
        if request.is_some() {
            return Err("native_request_already_active");
        }
        *request = Some(RuntimeNativeStateRequest { pending, respond });
        drop(request);
        self.shared.state_cvar.notify_all();
        self.shared.queue_cvar.notify_all();

        let result = (|| {
            let mut facts = Vec::with_capacity(expected_count);
            for _ in 0..expected_count {
                facts.push(
                    received
                        .recv_timeout(Duration::from_millis(250))
                        .map_err(|_| "runtime_native_reply_timeout")?,
                );
            }
            Ok(facts)
        })();
        if result.is_err() {
            if let Ok(mut request) = self.shared.runtime_native_state_request.lock() {
                *request = None;
            }
        }
        result
    }

    pub(crate) fn set_frozen(&self, frozen: bool) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.frozen = frozen;
            if !frozen {
                state.pending_scan = true;
                state.next_temporal_scan_epoch_s = None;
            }
            self.shared.state_cvar.notify_all();
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn pending_scan_for_test(&self) -> bool {
        self.shared.state.lock().map(|state| state.pending_scan).unwrap_or(true)
    }

    pub(crate) fn wait_for_idle(
        &self,
        timeout_ms: u64,
        mut has_pending_projection_work: impl FnMut() -> Option<bool>,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut state = match self.shared.state.lock() {
            Ok(state) => state,
            Err(_) => return false,
        };
        loop {
            let mut retry_pending_probe = false;
            if state.active_jobs == 0 && state.queued_jobs == 0 && state.active_scans == 0 {
                drop(state);
                match has_pending_projection_work() {
                    Some(false) => return true,
                    Some(true) => {}
                    None => retry_pending_probe = true,
                }
                state = match self.shared.state.lock() {
                    Ok(state) => state,
                    Err(_) => return false,
                };
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let mut wait = deadline.saturating_duration_since(now);
            if retry_pending_probe {
                wait = wait.min(Duration::from_millis(1));
            }
            let Ok((next_state, _)) = self.shared.state_cvar.wait_timeout(state, wait) else {
                return false;
            };
            state = next_state;
        }
    }

    /// Wait until the runtime has no queued or active jobs, deliberately
    /// without consulting durable pending work. Erasure uses this only after it
    /// has frozen the dispatcher for a session with no configured embedder:
    /// those pending rows cannot be projected in that session and will instead
    /// be deleted by the erasure transaction.
    pub(crate) fn wait_for_workers_idle(&self, timeout_ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut state = match self.shared.state.lock() {
            Ok(state) => state,
            Err(_) => return false,
        };
        loop {
            if state.active_jobs == 0 && state.queued_jobs == 0 && state.active_scans == 0 {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let wait = deadline.saturating_duration_since(now);
            let Ok((next_state, _)) = self.shared.state_cvar.wait_timeout(state, wait) else {
                return false;
            };
            state = next_state;
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn set_retry_delays_for_test(&self, delays_ms: &[u64]) {
        if let Ok(mut delays) = self.shared.retry_delays_ms.lock() {
            *delays = delays_ms.to_vec();
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn force_next_projection_commit_failure_for_test(&self) {
        self.shared.force_projection_commit_failure.store(1, Ordering::SeqCst);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn force_next_projection_storage_failure_for_test(&self) {
        self.shared.force_projection_commit_failure.store(2, Ordering::SeqCst);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn pause_projection_commit_failure_cleanup_for_test(
        &self,
        reported: Arc<Barrier>,
        release: Arc<Barrier>,
    ) {
        *self
            .shared
            .projection_commit_failure_pause
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((reported, release));
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[allow(dead_code)]
    pub(crate) fn pause_projection_worker_after_wal_transaction_for_test(
        &self,
    ) -> ProjectionWorkerTransactionPauseForTest {
        let (transaction_ready_tx, transaction_ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self
            .shared
            .projection_worker_transaction_pause
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((transaction_ready_tx, release_rx));
        ProjectionWorkerTransactionPauseForTest {
            ready: Some(transaction_ready_rx),
            release: Some(release_tx),
            ready_observed: false,
        }
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) fn pause_projection_worker_while_queued_for_test(
        &self,
    ) -> (Arc<Barrier>, Arc<Barrier>) {
        let queued = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        *self
            .shared
            .projection_worker_queued_pause
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((Arc::clone(&queued), Arc::clone(&release)));
        (queued, release)
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) fn pause_projection_worker_before_write_lock_for_test(
        &self,
    ) -> (Arc<Barrier>, Arc<Barrier>) {
        let waiting = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        *self
            .shared
            .projection_worker_before_write_lock_pause
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((Arc::clone(&waiting), Arc::clone(&release)));
        (waiting, release)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn acknowledge_projection_stop_for_test(&self, acknowledged: Arc<Barrier>) {
        *self.shared.projection_stop_ack.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(acknowledged);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn set_embed_timeout_ms_for_test(&self, timeout_ms: u64) {
        self.shared.embed_dispatch.set_timeout_ms_for_test(timeout_ms);
    }

    pub(crate) fn stop(&self) {
        if let Ok(mut state) = self.shared.state.lock() {
            if state.stopping {
                return;
            }
            state.stopping = true;
            state.pending_scan = false;
            self.shared.state_cvar.notify_all();
        }
        self.shared.embed_dispatch.close();
        #[cfg(any(test, feature = "test-hooks"))]
        if let Some(acknowledged) = self
            .shared
            .projection_stop_ack
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            acknowledged.wait();
        }
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.clear();
            self.shared.queue_cvar.notify_all();
        }

        if let Ok(mut dispatcher) = self.dispatcher.lock() {
            if let Some(handle) = dispatcher.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut workers) = self.workers.lock() {
            for handle in workers.drain(..) {
                let _ = handle.join();
            }
        }
        // Release any retained tokenizer closure outside the lock after all workers join
        // so `Engine::close(&self)` retains zero references to the embedder handle.
        let dropped_tok_fn = self
            .shared
            .token_lengths_fn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        drop(dropped_tok_fn);
    }
}

impl ProjectionRuntimeShared {
    pub(crate) fn token_lengths_fn(&self) -> Option<TokenLengthFn> {
        self.token_lengths_fn.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub(crate) fn has_token_lengths_fn(&self) -> bool {
        self.token_lengths_fn.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_some()
    }
}

impl Engine {
    #[cfg(any(test, feature = "test-hooks"))]
    #[allow(dead_code)]
    #[doc(hidden)]
    pub fn pause_projection_worker_after_wal_transaction_for_test(
        &self,
    ) -> ProjectionWorkerTransactionPauseForTest {
        self.projection_runtime.pause_projection_worker_after_wal_transaction_for_test()
    }

    /// Pause one captured-generation job while it remains in the worker queue.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn pause_projection_worker_while_queued_for_test(&self) -> (Arc<Barrier>, Arc<Barrier>) {
        self.projection_runtime.pause_projection_worker_while_queued_for_test()
    }

    /// Pause one computed job immediately before SQLite write-lock acquisition.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn pause_projection_worker_before_write_lock_for_test(
        &self,
    ) -> (Arc<Barrier>, Arc<Barrier>) {
        self.projection_runtime.pause_projection_worker_before_write_lock_for_test()
    }

    /// Force the next background projection terminal commit to fail with a
    /// synthetic SQLite busy error. Test-only seam for TC-91 rollback and
    /// redispatch coverage; it does not affect the caller's write transaction.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn force_next_projection_commit_failure_for_test(&self) {
        self.projection_runtime.force_next_projection_commit_failure_for_test();
    }

    /// Force the next background projection terminal commit to fail with a
    /// rusqlite-layer storage error. Test-only TC-91 diagnostic classifier seam.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn force_next_projection_storage_failure_for_test(&self) {
        self.projection_runtime.force_next_projection_storage_failure_for_test();
    }

    /// Pause a worker after a forced projection-commit error was reported and
    /// before its state cleanup. TC-91 test-only shutdown/reopen rendezvous.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn pause_projection_commit_failure_cleanup_for_test(
        &self,
        reported: Arc<Barrier>,
        release: Arc<Barrier>,
    ) {
        self.projection_runtime.pause_projection_commit_failure_cleanup_for_test(reported, release);
    }

    /// Acknowledge after `Engine::close` marks the projection runtime stopping
    /// and before it joins workers. TC-91 test-only shutdown rendezvous.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn acknowledge_projection_stop_for_test(&self, acknowledged: Arc<Barrier>) {
        self.projection_runtime.acknowledge_projection_stop_for_test(acknowledged);
    }

    /// Execute a production pending-scan page at a fixed validity instant.
    ///
    /// `through_cursor` applies only to `CandidatePage`; scheduler scans ignore
    /// it. Uses a fresh statement so VM steps cover exactly this execution.
    /// Returns `Closing` for a closed engine and `Storage` for lock/SQL errors.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn projection_scan_page_for_test(
        &self,
        scan: ProjectionScanForTest,
        after_cursor: u64,
        through_cursor: Option<u64>,
        effective_at: i64,
    ) -> Result<ProjectionScanPageForTest, EngineError> {
        let guard = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = guard.as_ref().ok_or(EngineError::Closing)?;
        let (sql, values) = match scan {
            ProjectionScanForTest::Scheduler => (
                projection_worker::scheduler_scan_sql(),
                vec![rusqlite::types::Value::from(after_cursor as i64), effective_at.into()],
            ),
            ProjectionScanForTest::CandidatePage => (
                projection_worker::candidate_page_sql(),
                vec![
                    rusqlite::types::Value::from(after_cursor as i64),
                    through_cursor
                        .map(|v| rusqlite::types::Value::from(v as i64))
                        .unwrap_or(rusqlite::types::Value::Null),
                    effective_at.into(),
                ],
            ),
        };
        let run = || -> rusqlite::Result<_> {
            let mut statement = connection.prepare(&sql)?;
            let rows = statement
                .query_map(rusqlite::params_from_iter(&values), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let vm_steps = statement.get_status(rusqlite::StatementStatus::VmStep);
            let plan = connection
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                .query_map(rusqlite::params_from_iter(&values), |row| {
                    Ok(format!(
                        "{}|{}|{}",
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(3)?
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((rows, vm_steps, plan))
        };
        let (rows, vm_steps, plan) = run().map_err(|_| EngineError::Storage)?;
        Ok(ProjectionScanPageForTest { sql, rows, vm_steps, plan })
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn pause_projection_scan_for_test(&self) -> ProjectionWorkerTransactionPauseForTest {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self.projection_runtime.shared.projection_scan_pause.lock().unwrap() =
            Some((ready_tx, release_rx));
        ProjectionWorkerTransactionPauseForTest {
            ready: Some(ready_rx),
            release: Some(release_tx),
            ready_observed: false,
        }
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn set_projection_scheduler_frozen_for_test(&self, frozen: bool) {
        self.projection_runtime.set_frozen(frozen);
    }

    /// Test-only snapshot of whether the dispatcher has a scan wake pending.
    ///
    /// This exists to prove pure observers do not notify the scheduler. It is
    /// deliberately narrower than a scheduler control or diagnostic surface.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn projection_scheduler_pending_scan_for_test(&self) -> bool {
        self.projection_runtime.pending_scan_for_test()
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn set_projection_retry_delays_for_test(&self, delays_ms: &[u64]) {
        self.projection_runtime.set_retry_delays_for_test(delays_ms);
    }

    /// Set the provider dispatch deadline for projection tests; production
    /// requests use the validated engine-open configuration.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn set_embed_timeout_ms_for_test(&self, timeout_ms: u64) {
        self.projection_runtime.set_embed_timeout_ms_for_test(timeout_ms);
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn projection_status_for_test(
        &self,
        kind: &str,
    ) -> Result<lifecycle::ProjectionStatus, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        projection_status(connection, kind)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn has_vector_for_cursor_for_test(&self, cursor: u64) -> Result<bool, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        terminal_state_for_cursor(connection, cursor)
            .map(|state| matches!(state.as_deref(), Some("up_to_date")))
            .map_err(|_| EngineError::Storage)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn projection_failure_count_for_test(&self, cursor: u64) -> Result<u64, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        connection
            .query_row(
                "SELECT COUNT(*) FROM operational_mutations
                 WHERE collection_name = 'projection_failures'
                   AND record_key = ?1",
                [cursor.to_string()],
                |row| row.get::<_, u64>(0),
            )
            .map_err(|_| EngineError::Storage)
    }
}

impl Engine {
    /// Read a private numeric runtime instant, separate from durable SQL status.
    /// Closed engines return Closing; unavailable state returns Storage, never
    /// fabricated zero counters. Copy state under one short runtime lock and
    /// release it before the caller serializes or performs separate SQL reads.
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn slice30_projection_snapshot_for_test(
        &self,
    ) -> Result<Slice30ProjectionSnapshotForTest, EngineError> {
        let _operation = self.ensure_open()?;
        let snapshot = {
            let state =
                self.projection_runtime.shared.state.lock().map_err(|_| EngineError::Storage)?;
            Slice30ProjectionSnapshotForTest {
                scheduler_runtime_threads: self.resolved_config.scheduler_runtime_threads,
                embedder_pool_size: self.resolved_config.embedder_pool_size,
                admission_capacity: self.resolved_config.projection_admission_capacity,
                active_jobs: state.active_jobs,
                active_scans: state.active_scans,
                queued_jobs: state.queued_jobs,
                in_flight_count: state.in_flight.len(),
                frozen: state.frozen,
                pending_scan: state.pending_scan,
                stopping: state.stopping,
            }
        };
        Ok(snapshot)
    }
}
