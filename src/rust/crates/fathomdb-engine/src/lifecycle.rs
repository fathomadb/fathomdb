//! Lifecycle observability data types.
//!
//! Pure data types and the subscriber boundary trait. Public type shape,
//! phase semantics, diagnostic source/category taxonomy, counter snapshot
//! key set, profile record shape, and stress-failure payload are owned by
//! `dev/design/lifecycle.md`.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::errors::{CorruptionLocator, EngineError, EngineOpenError};
use crate::frozen_read::FrozenReadErrorReason;
use crate::search_types::DegradationReason;
use crate::telemetry::{CounterSnapshot, HistogramSnapshot, LatencyHistogram};
use crate::Engine;

/// Lifecycle phase tag.
///
/// Five-value enum locked by AC-001 / AC-008 and `dev/design/lifecycle.md`
/// § Phase enum.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum Phase {
    Started,
    Slow,
    Heartbeat,
    Finished,
    Failed,
}

/// Origin of a structured diagnostic.
///
/// Pinned by `dev/design/lifecycle.md` § Diagnostic source and category.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum EventSource {
    Engine,
    SqliteInternal,
}

/// Stable diagnostic category.
///
/// `Writer`, `Search`, `Admin`, `Error` pair with `EventSource::Engine`.
/// `Corruption`, `Recovery`, `Io` pair with `EventSource::SqliteInternal`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum EventCategory {
    Writer,
    Search,
    Admin,
    Error,
    Corruption,
    Recovery,
    Io,
}

/// Public lifecycle event payload.
///
/// The required public shape in 0.6.0 is the typed phase + source + category
/// triple. Producing surfaces may attach additional structured operation
/// identity or timing context per `dev/design/lifecycle.md` § Public event
/// contract.
///
/// `code` carries a stable machine-readable identifier for events that
/// represent a concrete failure: SQLite-internal events use the SQLite
/// extended-code name (e.g. `"SQLITE_SCHEMA"`, `"SQLITE_BUSY"`); engine
/// errors use the stable `EngineError::stable_code` value (e.g.
/// `"StorageError"`, `"WriteValidationError"` — matching the binding
/// matrix in `dev/design/errors.md`). Non-error events leave `code`
/// `None`. AC-021 dispatches on `code` rather than counting all error
/// events — without it the test cannot distinguish `SQLITE_SCHEMA` from
/// any other engine error.
#[derive(Debug, Clone)]
pub struct Event {
    pub phase: Phase,
    pub source: EventSource,
    pub category: EventCategory,
    pub code: Option<&'static str>,
}

/// Host-routed subscriber boundary.
///
/// `dev/design/lifecycle.md` § Host-routed diagnostics requires that all
/// engine and SQLite-internal diagnostics flow through the host's chosen
/// subscriber. No private sink, no stderr fallback.
///
/// `on_profile` and `on_slow_statement` are default-no-op so existing
/// subscribers compile unchanged. Their payload shapes are owned by
/// `dev/design/lifecycle.md` § Per-statement profiling and § Slow and
/// heartbeat policy. A statement that crosses the slow threshold emits
/// both a [`SlowStatement`] signal here AND a `Phase::Slow` lifecycle
/// event via `on_event`, per the design's two-correlated-facts contract.
pub trait Subscriber: Send + Sync {
    fn on_event(&self, event: &Event);

    fn on_profile(&self, _record: &ProfileRecord) {}

    fn on_slow_statement(&self, _signal: &SlowStatement) {}

    fn on_stress_failure(&self, _context: &StressFailureContext) {}
}

/// Statement-level slow signal.
///
/// `dev/design/lifecycle.md` § Slow and heartbeat policy: when a
/// statement crosses the configured threshold, "a slow signal must
/// surface and identify the statement that crossed the threshold."
/// `statement` is the SQL text of the slow statement (or a synthetic
/// label for non-SQL operations such as the `search` / `write` outer
/// envelope). `wall_clock_ms` is the measured duration.
#[derive(Debug, Clone)]
pub struct SlowStatement {
    pub statement: String,
    pub wall_clock_ms: u64,
}

/// Engine-side registry of attached subscribers.
///
/// Holds attached subscribers behind a `Mutex<Vec<...>>`. Dispatch fans
/// the event out to every live subscriber. Drop of a [`Subscription`]
/// detaches that subscriber by id.
#[derive(Default)]
pub(crate) struct SubscriberRegistry {
    next_id: AtomicU64,
    subscriber_count: AtomicUsize,
    entries: Mutex<Vec<(u64, Arc<dyn Subscriber>)>>,
}

impl std::fmt::Debug for SubscriberRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self.subscriber_count.load(Ordering::Relaxed);
        f.debug_struct("SubscriberRegistry").field("subscribers", &count).finish()
    }
}

impl SubscriberRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn has_subscribers(&self) -> bool {
        self.subscriber_count.load(Ordering::Acquire) > 0
    }

    pub(crate) fn attach(self: &Arc<Self>, subscriber: Arc<dyn Subscriber>) -> Subscription {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut entries) = self.entries.lock() {
            entries.push((id, subscriber));
            self.subscriber_count.fetch_add(1, Ordering::Release);
        }
        Subscription { id, registry: Arc::downgrade(self) }
    }

    pub(crate) fn attach_persistent(&self, subscriber: Arc<dyn Subscriber>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut entries) = self.entries.lock() {
            entries.push((id, subscriber));
            self.subscriber_count.fetch_add(1, Ordering::Release);
        }
    }

    fn detach(&self, id: u64) {
        if let Ok(mut entries) = self.entries.lock() {
            let before = entries.len();
            entries.retain(|(eid, _)| *eid != id);
            let removed = before.saturating_sub(entries.len());
            if removed > 0 {
                self.subscriber_count.fetch_sub(removed, Ordering::Release);
            }
        }
    }

    pub(crate) fn dispatch(&self, event: &Event) {
        self.notify_each(|sub| sub.on_event(event));
    }

    pub(crate) fn dispatch_profile(&self, record: &ProfileRecord) {
        self.notify_each(|sub| sub.on_profile(record));
    }

    pub(crate) fn dispatch_slow_statement(&self, signal: &SlowStatement) {
        self.notify_each(|sub| sub.on_slow_statement(signal));
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn dispatch_stress_failure(&self, context: &StressFailureContext) {
        self.notify_each(|sub| sub.on_stress_failure(context));
    }

    fn notify_each(&self, notify: impl Fn(&dyn Subscriber)) {
        let _callback = crate::maintenance_admission::Callback::enter();
        for sub in self.snapshot() {
            // SQLite profile callbacks cross an extern "C" boundary, where a
            // subscriber unwind would abort the process. No registry lock is
            // held while invoking host code.
            let _ = catch_unwind(AssertUnwindSafe(|| notify(sub.as_ref())));
        }
    }

    fn snapshot(&self) -> Vec<Arc<dyn Subscriber>> {
        // Snapshot the subscriber list so callbacks may not call back into the
        // registry while we hold the lock.
        match self.entries.lock() {
            Ok(entries) => entries.iter().map(|(_, s)| Arc::clone(s)).collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// Handle returned by `Engine::subscribe`.
///
/// Dropping the handle detaches the subscriber. Subscriber payload
/// semantics are owned by `dev/design/lifecycle.md` and
/// `dev/design/migrations.md`.
#[derive(Debug)]
pub struct Subscription {
    id: u64,
    registry: Weak<SubscriberRegistry>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.detach(self.id);
        }
    }
}

/// Per-statement profile record shape.
///
/// Field set locked by AC-005b / `dev/design/lifecycle.md` § Per-statement
/// profiling. `cache_delta` is signed because cache counters can decrease
/// across a statement window when SQLite evicts.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct ProfileRecord {
    pub wall_clock_ms: u64,
    pub step_count: u64,
    pub cache_delta: i64,
}

/// Projection-status enum surfaced by the projection-status query.
///
/// Locked by AC-010.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum ProjectionStatus {
    Pending,
    Failed,
    UpToDate,
}

/// Stress-failure context payload.
///
/// Required field set locked by AC-009 / REQ-007. The payload exists so
/// stress / robustness failure events do not degrade into ad hoc free-text
/// metadata; consumers must be able to reach all four fields without
/// message parsing.
#[derive(Debug, Clone)]
pub struct StressFailureContext {
    pub thread_group_id: u64,
    pub op_kind: String,
    pub last_error_chain: Vec<String>,
    pub projection_state: String,
}

/// Default slot capacity for [`BoundedChannelSubscriber`] (matches Python and
/// TypeScript non-blocking subscriber channels per `ADR-0.8.39 #110`).
pub const BOUNDED_SUBSCRIBER_CAPACITY: usize = 4096;

/// Owned diagnostic message transported through [`BoundedChannelSubscriber`].
#[derive(Debug, Clone)]
pub enum SubscriberMessage {
    Event(Event),
    Profile(ProfileRecord),
    SlowStatement(SlowStatement),
    StressFailure(StressFailureContext),
}

/// Non-blocking bounded push-channel [`Subscriber`] (`ADR-0.8.39 #110`).
///
/// Enqueues owned [`SubscriberMessage`] values via `try_send` so slow or
/// stalled downstream sinks never back-pressure reader workers or the single
/// writer. Drops on full queue increment both the local drop counter and the
/// shared engine-wide `dropped_events` atomic counter.
#[derive(Debug)]
pub struct BoundedChannelSubscriber {
    sender: SyncSender<SubscriberMessage>,
    dropped_local: Arc<AtomicU64>,
    dropped_engine: Arc<AtomicU64>,
}

impl BoundedChannelSubscriber {
    /// Create a bounded non-blocking subscriber with the default `4096`-slot
    /// channel wired into `engine_dropped_events`.
    #[must_use]
    pub fn new(engine_dropped_events: Arc<AtomicU64>) -> (Arc<Self>, Receiver<SubscriberMessage>) {
        Self::with_capacity(BOUNDED_SUBSCRIBER_CAPACITY, engine_dropped_events)
    }

    /// Create a bounded non-blocking subscriber with an explicit slot capacity.
    #[must_use]
    pub fn with_capacity(
        capacity: usize,
        engine_dropped_events: Arc<AtomicU64>,
    ) -> (Arc<Self>, Receiver<SubscriberMessage>) {
        let (sender, receiver) = mpsc::sync_channel(capacity.max(1));
        let sub = Arc::new(Self {
            sender,
            dropped_local: Arc::new(AtomicU64::new(0)),
            dropped_engine: engine_dropped_events,
        });
        (sub, receiver)
    }

    /// Total messages dropped by this subscriber due to a full channel.
    #[must_use]
    pub fn dropped_count(&self) -> u64 {
        self.dropped_local.load(Ordering::Relaxed)
    }

    /// Drain messages from `receiver`, invoking `handler` inside a
    /// [`crate::maintenance_admission::Callback`] guard so re-entrant
    /// maintenance calls fail closed instead of deadlocking.
    pub fn drain_with_callback(
        receiver: Receiver<SubscriberMessage>,
        mut handler: impl FnMut(SubscriberMessage),
    ) {
        while let Ok(message) = receiver.recv() {
            let _callback = crate::maintenance_admission::Callback::enter();
            let _ = catch_unwind(AssertUnwindSafe(|| handler(message)));
        }
    }

    fn enqueue(&self, message: SubscriberMessage) {
        if let Err(TrySendError::Full(_)) = self.sender.try_send(message) {
            self.dropped_local.fetch_add(1, Ordering::Relaxed);
            self.dropped_engine.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Subscriber for BoundedChannelSubscriber {
    fn on_event(&self, event: &Event) {
        self.enqueue(SubscriberMessage::Event(event.clone()));
    }

    fn on_profile(&self, record: &ProfileRecord) {
        self.enqueue(SubscriberMessage::Profile(*record));
    }

    fn on_slow_statement(&self, signal: &SlowStatement) {
        self.enqueue(SubscriberMessage::SlowStatement(signal.clone()));
    }

    fn on_stress_failure(&self, context: &StressFailureContext) {
        self.enqueue(SubscriberMessage::StressFailure(context.clone()));
    }
}

/// Fixed lock-free discriminant slots for `Counters::errors_by_code`.
///
/// `DataPlaneIntegrity` is reserved unconditionally so slot indices never shift
/// across `operator` / default builds (`ADR-0.8.39 #110`).
#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ErrorCodeSlot {
    Maintenance = 0,
    Storage,
    Projection,
    Vector,
    Embedder,
    EmbedderNotConfigured,
    RerankerDevicePolicy,
    CudaPoolExhausted,
    CudaContextLost,
    CudaPrivateBuildRefused,
    EmbedderRequired,
    KindNotVectorIndexed,
    EmbedderDimensionMismatch,
    Scheduler,
    OpStore,
    WriteValidation,
    SchemaValidation,
    Provenance,
    Dependency,
    DependencyClosure,
    Actuation,
    FrozenRead,
    Page,
    ProjectionGeneration,
    Evidence,
    DependencyTrace,
    GraphExpansion,
    #[allow(dead_code)]
    DataPlaneIntegrity,
    Overloaded,
    Closing,
    Extractor,
    Consolidator,
    InvalidFilter,
    InvalidArgument,
    VectorEquivalenceMismatch,
    IllegalTransition,
    NotLifecycleAddressable,
    ErasureIncomplete,
    ProjectionDestructive,
    ScopeViolation,
    ReadOnly,
    Count,
}

impl ErrorCodeSlot {
    pub(crate) const COUNT: usize = Self::Count as usize;

    pub(crate) const NAMES: [&'static str; Self::COUNT] = [
        "MaintenanceError",
        "StorageError",
        "ProjectionError",
        "VectorError",
        "EmbedderError",
        "EmbedderNotConfiguredError",
        "RerankerDevicePolicyError",
        "CudaPoolExhaustedError",
        "CudaContextLostError",
        "CudaPrivateBuildRefusedError",
        "EmbedderRequiredError",
        "KindNotVectorIndexedError",
        "EmbedderDimensionMismatchError",
        "SchedulerError",
        "OpStoreError",
        "WriteValidationError",
        "SchemaValidationError",
        "ProvenanceError",
        "DependencyError",
        "DependencyClosureError",
        "ActuationError",
        "FrozenReadError",
        "PageError",
        "ProjectionGenerationError",
        "EvidenceError",
        "DependencyTraceError",
        "GraphExpansionError",
        "DataPlaneIntegrityError",
        "OverloadedError",
        "ClosingError",
        "ExtractorError",
        "ConsolidatorError",
        "InvalidFilterError",
        "InvalidArgumentError",
        "VectorEquivalenceMismatchError",
        "IllegalTransitionError",
        "NotLifecycleAddressableError",
        "ErasureIncompleteError",
        "ProjectionDestructiveError",
        "ScopeViolationError",
        "ReadOnlyError",
    ];
}

#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DegradationReasonSlot {
    EmbedderAbsent = 0,
    EmbedderTimeout,
    EmbedderOverloaded,
    Count,
}

impl DegradationReasonSlot {
    pub(crate) const COUNT: usize = Self::Count as usize;

    pub(crate) const NAMES: [&'static str; Self::COUNT] =
        ["embedder_absent", "embedder_timeout", "embedder_overloaded"];

    pub(crate) const fn from_reason(reason: DegradationReason) -> Option<Self> {
        match reason {
            DegradationReason::EmbedderAbsent => Some(Self::EmbedderAbsent),
            DegradationReason::EmbedderTimeout => Some(Self::EmbedderTimeout),
            DegradationReason::EmbedderOverloaded => Some(Self::EmbedderOverloaded),
        }
    }
}

#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ErasureStageSlot {
    WalCheckpoint = 0,
    TelemetryRedaction,
    PhysicalAdmission,
    DependencyClosure,
    Count,
}

impl ErasureStageSlot {
    pub(crate) const COUNT: usize = Self::Count as usize;

    pub(crate) const NAMES: [&'static str; Self::COUNT] =
        ["wal_checkpoint", "telemetry_redaction", "physical_admission", "dependency_closure"];

    pub(crate) fn from_stage(stage: &str) -> Option<Self> {
        match stage {
            "wal_checkpoint" => Some(Self::WalCheckpoint),
            "telemetry_redaction" => Some(Self::TelemetryRedaction),
            "physical_admission" => Some(Self::PhysicalAdmission),
            "dependency_closure" => Some(Self::DependencyClosure),
            _ => None,
        }
    }
}

/// Snapshot of extended always-on counters and latency histograms read by
/// [`Engine::metrics_snapshot`] without perturbing any counter (`AC-004c`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExtendedCountersSnapshot {
    pub(crate) counters: CounterSnapshot,
    pub(crate) degradations_by_reason: BTreeMap<String, u64>,
    pub(crate) soft_fallback_count: u64,
    pub(crate) rerank_fallback_count: u64,
    pub(crate) frozen_read_state_drifted_count: u64,
    pub(crate) projection_commit_failures: u64,
    pub(crate) overloaded_rejections: u64,
    pub(crate) wal_checkpoint_busy_count: u64,
    pub(crate) incremental_vacuum_pages_reclaimed: u64,
    pub(crate) reader_pool_busy_count: u64,
    pub(crate) dropped_events: u64,
    pub(crate) cuda_pool_exhausted_count: u64,
    pub(crate) cuda_context_lost_count: u64,
    pub(crate) erasure_incomplete_by_stage: BTreeMap<String, u64>,
    pub(crate) actuation_idempotent_replay_count: u64,
    pub(crate) write_commit: HistogramSnapshot,
    pub(crate) writer_lock_wait: HistogramSnapshot,
    pub(crate) embed_dispatch_wait: HistogramSnapshot,
    pub(crate) reader_pool_wait: HistogramSnapshot,
}

/// Internal lock-free cumulative counters backing [`CounterSnapshot`] and
/// [`crate::telemetry::MetricsSnapshot`].
///
/// Every hot-path `record_*` method performs strictly `Ordering::Relaxed`
/// atomic increments with zero mutexes, zero heap allocations, and zero string
/// formatting (`ADR-0.8.39 #110`). String keys are materialized strictly on
/// snapshot pull, omitting zero-count entries (preserving `AC-004a`/`AC-004c`).
#[derive(Debug)]
pub(crate) struct Counters {
    queries: AtomicU64,
    writes: AtomicU64,
    write_rows: AtomicU64,
    admin_ops: AtomicU64,
    cache_hit: AtomicU64,
    cache_miss: AtomicU64,
    errors_by_code: [AtomicU64; ErrorCodeSlot::COUNT],
    degradations_by_reason: [AtomicU64; DegradationReasonSlot::COUNT],
    soft_fallback_count: AtomicU64,
    rerank_fallback_count: AtomicU64,
    frozen_read_state_drifted_count: AtomicU64,
    projection_commit_failures: AtomicU64,
    overloaded_rejections: AtomicU64,
    wal_checkpoint_busy_count: AtomicU64,
    reader_pool_busy_count: AtomicU64,
    cuda_pool_exhausted_count: AtomicU64,
    cuda_context_lost_count: AtomicU64,
    erasure_incomplete_by_stage: [AtomicU64; ErasureStageSlot::COUNT],
    actuation_idempotent_replay_count: AtomicU64,
    dropped_events: Arc<AtomicU64>,
    incremental_vacuum_pages_reclaimed: AtomicU64,
    write_commit_hist: LatencyHistogram,
    writer_lock_wait_hist: LatencyHistogram,
    embed_dispatch_wait_hist: LatencyHistogram,
    reader_pool_wait_hist: LatencyHistogram,
}

impl Counters {
    pub(crate) fn new() -> Self {
        Self {
            queries: AtomicU64::new(0),
            writes: AtomicU64::new(0),
            write_rows: AtomicU64::new(0),
            admin_ops: AtomicU64::new(0),
            cache_hit: AtomicU64::new(0),
            cache_miss: AtomicU64::new(0),
            errors_by_code: std::array::from_fn(|_| AtomicU64::new(0)),
            degradations_by_reason: std::array::from_fn(|_| AtomicU64::new(0)),
            soft_fallback_count: AtomicU64::new(0),
            rerank_fallback_count: AtomicU64::new(0),
            frozen_read_state_drifted_count: AtomicU64::new(0),
            projection_commit_failures: AtomicU64::new(0),
            overloaded_rejections: AtomicU64::new(0),
            wal_checkpoint_busy_count: AtomicU64::new(0),
            reader_pool_busy_count: AtomicU64::new(0),
            cuda_pool_exhausted_count: AtomicU64::new(0),
            cuda_context_lost_count: AtomicU64::new(0),
            erasure_incomplete_by_stage: std::array::from_fn(|_| AtomicU64::new(0)),
            actuation_idempotent_replay_count: AtomicU64::new(0),
            dropped_events: Arc::new(AtomicU64::new(0)),
            incremental_vacuum_pages_reclaimed: AtomicU64::new(0),
            write_commit_hist: LatencyHistogram::new(),
            writer_lock_wait_hist: LatencyHistogram::new(),
            embed_dispatch_wait_hist: LatencyHistogram::new(),
            reader_pool_wait_hist: LatencyHistogram::new(),
        }
    }

    pub(crate) fn dropped_events_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.dropped_events)
    }

    pub(crate) fn record_write(&self, rows: u64) {
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.write_rows.fetch_add(rows, Ordering::Relaxed);
    }

    pub(crate) fn record_query(&self) {
        self.queries.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_admin(&self) {
        self.admin_ops.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_error(&self, slot: ErrorCodeSlot) {
        self.errors_by_code[slot as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// Record an [`EngineError`] in `errors_by_code` plus any specialized
    /// domain counter (`cuda_pool_exhausted_count`, `cuda_context_lost_count`,
    /// `erasure_incomplete_by_stage`, `frozen_read_state_drifted_count`) once.
    pub(crate) fn record_engine_error(&self, err: &EngineError) {
        self.record_error(err.error_code_slot());
        match err {
            EngineError::CudaPoolExhausted { .. } => self.record_cuda_pool_exhausted(),
            EngineError::CudaContextLost { .. } => self.record_cuda_context_lost(),
            EngineError::ErasureIncomplete { stage, .. } => self.record_erasure_incomplete(stage),
            EngineError::FrozenRead(fe) if fe.reason == FrozenReadErrorReason::StateDrifted => {
                self.record_frozen_read_state_drifted();
            }
            _ => {}
        }
    }

    pub(crate) fn record_degradation(&self, reason: DegradationReason) {
        if let Some(slot) = DegradationReasonSlot::from_reason(reason) {
            self.degradations_by_reason[slot as usize].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_soft_fallback(&self) {
        self.soft_fallback_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_rerank_fallback(&self) {
        self.rerank_fallback_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_frozen_read_state_drifted(&self) {
        self.frozen_read_state_drifted_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_projection_commit_failure(&self) {
        self.projection_commit_failures.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_overloaded_rejection(&self) {
        self.overloaded_rejections.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_wal_checkpoint_busy(&self) {
        self.wal_checkpoint_busy_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_reader_pool_busy(&self) {
        self.reader_pool_busy_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_cuda_pool_exhausted(&self) {
        self.cuda_pool_exhausted_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_cuda_context_lost(&self) {
        self.cuda_context_lost_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_erasure_incomplete(&self, stage: &str) {
        if let Some(slot) = ErasureStageSlot::from_stage(stage) {
            self.erasure_incomplete_by_stage[slot as usize].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_actuation_idempotent_replay(&self) {
        self.actuation_idempotent_replay_count.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_incremental_vacuum_pages(&self, pages: u64) {
        if pages > 0 {
            self.incremental_vacuum_pages_reclaimed.fetch_add(pages, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_write_commit_duration(&self, duration: Duration) {
        self.write_commit_hist.record_duration(duration);
    }

    pub(crate) fn record_writer_lock_wait_duration(&self, duration: Duration) {
        self.writer_lock_wait_hist.record_duration(duration);
    }

    pub(crate) fn record_embed_dispatch_wait_duration(&self, duration: Duration) {
        self.embed_dispatch_wait_hist.record_duration(duration);
    }

    pub(crate) fn record_reader_pool_wait_duration(&self, duration: Duration) {
        self.reader_pool_wait_hist.record_duration(duration);
    }

    #[allow(dead_code)]
    pub(crate) fn record_cache_hit(&self) {
        self.cache_hit.fetch_add(1, Ordering::Relaxed);
    }

    #[allow(dead_code)]
    pub(crate) fn record_cache_miss(&self) {
        self.cache_miss.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn snapshot(&self) -> CounterSnapshot {
        let mut errors_by_code = BTreeMap::new();
        for (idx, atomic) in self.errors_by_code.iter().enumerate() {
            let count = atomic.load(Ordering::Relaxed);
            if count > 0 {
                errors_by_code.insert(ErrorCodeSlot::NAMES[idx].to_owned(), count);
            }
        }
        CounterSnapshot {
            queries: self.queries.load(Ordering::Relaxed),
            writes: self.writes.load(Ordering::Relaxed),
            write_rows: self.write_rows.load(Ordering::Relaxed),
            errors_by_code,
            admin_ops: self.admin_ops.load(Ordering::Relaxed),
            cache_hit: self.cache_hit.load(Ordering::Relaxed),
            cache_miss: self.cache_miss.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn extended_snapshot(&self) -> ExtendedCountersSnapshot {
        let mut degradations_by_reason = BTreeMap::new();
        for (idx, atomic) in self.degradations_by_reason.iter().enumerate() {
            let count = atomic.load(Ordering::Relaxed);
            if count > 0 {
                degradations_by_reason.insert(DegradationReasonSlot::NAMES[idx].to_owned(), count);
            }
        }
        let mut erasure_incomplete_by_stage = BTreeMap::new();
        for (idx, atomic) in self.erasure_incomplete_by_stage.iter().enumerate() {
            let count = atomic.load(Ordering::Relaxed);
            if count > 0 {
                erasure_incomplete_by_stage.insert(ErasureStageSlot::NAMES[idx].to_owned(), count);
            }
        }
        ExtendedCountersSnapshot {
            counters: self.snapshot(),
            degradations_by_reason,
            soft_fallback_count: self.soft_fallback_count.load(Ordering::Relaxed),
            rerank_fallback_count: self.rerank_fallback_count.load(Ordering::Relaxed),
            frozen_read_state_drifted_count: self
                .frozen_read_state_drifted_count
                .load(Ordering::Relaxed),
            projection_commit_failures: self.projection_commit_failures.load(Ordering::Relaxed),
            overloaded_rejections: self.overloaded_rejections.load(Ordering::Relaxed),
            wal_checkpoint_busy_count: self.wal_checkpoint_busy_count.load(Ordering::Relaxed),
            incremental_vacuum_pages_reclaimed: self
                .incremental_vacuum_pages_reclaimed
                .load(Ordering::Relaxed),
            reader_pool_busy_count: self.reader_pool_busy_count.load(Ordering::Relaxed),
            dropped_events: self.dropped_events.load(Ordering::Relaxed),
            cuda_pool_exhausted_count: self.cuda_pool_exhausted_count.load(Ordering::Relaxed),
            cuda_context_lost_count: self.cuda_context_lost_count.load(Ordering::Relaxed),
            erasure_incomplete_by_stage,
            actuation_idempotent_replay_count: self
                .actuation_idempotent_replay_count
                .load(Ordering::Relaxed),
            write_commit: self.write_commit_hist.snapshot(),
            writer_lock_wait: self.writer_lock_wait_hist.snapshot(),
            embed_dispatch_wait: self.embed_dispatch_wait_hist.snapshot(),
            reader_pool_wait: self.reader_pool_wait_hist.snapshot(),
        }
    }
}

impl Engine {
    pub(crate) fn detect_slow(&self, started: Instant, category: EventCategory) {
        let elapsed = started.elapsed();
        let threshold = self.slow_threshold_ms.load(Ordering::Relaxed);
        let threshold_duration = std::time::Duration::from_millis(threshold);
        if elapsed > threshold_duration {
            // `dev/design/lifecycle.md` § Slow and heartbeat policy: a slow
            // operation produces TWO correlated facts. The
            // statement-level slow-statement signal is dispatched by the
            // sqlite3_profile callback (`profile_callback_trampoline`).
            // This site emits the lifecycle `Phase::Slow` event for the
            // outer operation envelope (AC-008).
            self.emit_event(Phase::Slow, category, None);
        }
    }

    pub(crate) fn emit_event(
        &self,
        phase: Phase,
        category: EventCategory,
        code: Option<&'static str>,
    ) {
        let event = Event { phase, source: EventSource::Engine, category, code };
        self.subscribers.dispatch(&event);
    }

    /// Emit a `(SqliteInternal, Error, code: <SQLITE_*>)` lifecycle
    /// event for a rusqlite error. Per `dev/design/lifecycle.md`
    /// § Diagnostic source and category, SQLite-originated diagnostics
    /// route through the same host subscriber as engine-originated
    /// events with `source` preserved. AC-021 dispatches on
    /// `code == "SQLITE_SCHEMA"`.
    pub(crate) fn emit_sqlite_internal_error(&self, err: &rusqlite::Error) {
        if let Some(code) = sqlite_extended_code_name(err) {
            let event = Event {
                phase: Phase::Failed,
                source: EventSource::SqliteInternal,
                category: EventCategory::Error,
                code: Some(code),
            };
            self.subscribers.dispatch(&event);
        }
    }

    /// Attach a host subscriber to engine events.
    ///
    /// Dropping the returned [`Subscription`] detaches the subscriber.
    /// Payload shape owned by `dev/design/lifecycle.md` and
    /// `dev/design/migrations.md`.
    #[must_use]
    pub fn subscribe(&self, subscriber: Arc<dyn Subscriber>) -> Subscription {
        self.subscribers.attach(subscriber)
    }
}

/// Map a rusqlite error to its stable SQLite extended-code name.
///
/// Returns `None` for non-`SqliteFailure` variants (e.g. JSON conversion
/// failures, type mismatches at the rusqlite layer) — those are not
/// SQLite-internal events and should not be surfaced under
/// `EventSource::SqliteInternal`. The names returned here are the
/// canonical `SQLITE_*` symbol names from `sqlite3.h` and are stable
/// dispatch keys for AC-021 / AC-006 binding adapters.
///
/// Only the subset of codes the engine can reach in 0.6.0 is enumerated
/// — bare-extended-code matching covers the rest with a stable
/// `"SQLITE_UNKNOWN"` fallback so subscribers always see a typed code.
///
/// Diagnostic completeness for unmapped codes — **corrected 0.8.20 Slice 21a-2
/// (TC-57)**. This comment used to claim that when the helper returns
/// `"SQLITE_UNKNOWN"` the numeric extended code "is not lost — it remains on the
/// underlying `rusqlite::Error::SqliteFailure` carried in the engine error chain
/// that subscribers can inspect via `EngineError`'s `source()`". **That is
/// false.** There is no such chain: `EngineError::Storage` is a UNIT variant with
/// no payload and no `source()`, and `write_inner` drops the `rusqlite::Error`
/// immediately after emitting the lifecycle event. So for an unmapped code the
/// numeric value IS lost, and the only signal a host receives is the string
/// `"SQLITE_UNKNOWN"`.
///
/// Concretely: `SQLITE_BUSY_SNAPSHOT` (517) matches none of the PRIMARY constants
/// below — the match is on the EXTENDED value — so it reaches subscribers as
/// `"SQLITE_UNKNOWN"` and is unrecoverable from the public API. Restructuring the
/// error path so busy codes are distinguishable (and surfacing the numeric code as
/// a typed payload field) is candidate R2 of
/// `dev/design/0.8.20-tc57-write-race-characterization.md` §7, explicitly OUT of
/// scope for the 21a-2 fix and recorded here rather than silently carried.
pub(crate) fn sqlite_extended_code_name(err: &rusqlite::Error) -> Option<&'static str> {
    let sqlite_error = err.sqlite_error()?;
    let extended = sqlite_error.extended_code;
    Some(match extended {
        rusqlite::ffi::SQLITE_SCHEMA => "SQLITE_SCHEMA",
        rusqlite::ffi::SQLITE_BUSY => "SQLITE_BUSY",
        rusqlite::ffi::SQLITE_LOCKED => "SQLITE_LOCKED",
        rusqlite::ffi::SQLITE_CORRUPT => "SQLITE_CORRUPT",
        rusqlite::ffi::SQLITE_NOTADB => "SQLITE_NOTADB",
        rusqlite::ffi::SQLITE_IOERR => "SQLITE_IOERR",
        rusqlite::ffi::SQLITE_FULL => "SQLITE_FULL",
        rusqlite::ffi::SQLITE_READONLY => "SQLITE_READONLY",
        rusqlite::ffi::SQLITE_CONSTRAINT => "SQLITE_CONSTRAINT",
        rusqlite::ffi::SQLITE_MISUSE => "SQLITE_MISUSE",
        rusqlite::ffi::SQLITE_INTERRUPT => "SQLITE_INTERRUPT",
        rusqlite::ffi::SQLITE_NOMEM => "SQLITE_NOMEM",
        rusqlite::ffi::SQLITE_PERM => "SQLITE_PERM",
        rusqlite::ffi::SQLITE_ABORT => "SQLITE_ABORT",
        rusqlite::ffi::SQLITE_PROTOCOL => "SQLITE_PROTOCOL",
        rusqlite::ffi::SQLITE_RANGE => "SQLITE_RANGE",
        rusqlite::ffi::SQLITE_TOOBIG => "SQLITE_TOOBIG",
        rusqlite::ffi::SQLITE_MISMATCH => "SQLITE_MISMATCH",
        rusqlite::ffi::SQLITE_AUTH => "SQLITE_AUTH",
        rusqlite::ffi::SQLITE_NOTFOUND => "SQLITE_NOTFOUND",
        rusqlite::ffi::SQLITE_CANTOPEN => "SQLITE_CANTOPEN",
        _ => "SQLITE_UNKNOWN",
    })
}

fn sqlite_extended_code_name_from_int(extended: i32) -> &'static str {
    match extended {
        rusqlite::ffi::SQLITE_SCHEMA => "SQLITE_SCHEMA",
        rusqlite::ffi::SQLITE_BUSY => "SQLITE_BUSY",
        rusqlite::ffi::SQLITE_LOCKED => "SQLITE_LOCKED",
        rusqlite::ffi::SQLITE_CORRUPT => "SQLITE_CORRUPT",
        rusqlite::ffi::SQLITE_NOTADB => "SQLITE_NOTADB",
        rusqlite::ffi::SQLITE_IOERR => "SQLITE_IOERR",
        rusqlite::ffi::SQLITE_FULL => "SQLITE_FULL",
        rusqlite::ffi::SQLITE_READONLY => "SQLITE_READONLY",
        rusqlite::ffi::SQLITE_CONSTRAINT => "SQLITE_CONSTRAINT",
        rusqlite::ffi::SQLITE_MISUSE => "SQLITE_MISUSE",
        rusqlite::ffi::SQLITE_INTERRUPT => "SQLITE_INTERRUPT",
        rusqlite::ffi::SQLITE_NOMEM => "SQLITE_NOMEM",
        rusqlite::ffi::SQLITE_PERM => "SQLITE_PERM",
        rusqlite::ffi::SQLITE_ABORT => "SQLITE_ABORT",
        rusqlite::ffi::SQLITE_PROTOCOL => "SQLITE_PROTOCOL",
        rusqlite::ffi::SQLITE_RANGE => "SQLITE_RANGE",
        rusqlite::ffi::SQLITE_TOOBIG => "SQLITE_TOOBIG",
        rusqlite::ffi::SQLITE_MISMATCH => "SQLITE_MISMATCH",
        rusqlite::ffi::SQLITE_AUTH => "SQLITE_AUTH",
        rusqlite::ffi::SQLITE_NOTFOUND => "SQLITE_NOTFOUND",
        rusqlite::ffi::SQLITE_CANTOPEN => "SQLITE_CANTOPEN",
        _ => "SQLITE_UNKNOWN",
    }
}

pub(crate) fn emit_open_error_event(subscriber: &Arc<dyn Subscriber>, err: &EngineOpenError) {
    let diagnostic = match err {
        EngineOpenError::VectorEquivalenceMismatch { .. } => {
            Some((EventSource::Engine, EventCategory::Error, "VectorEquivalenceMismatchError"))
        }
        EngineOpenError::VectorVerification { .. } => {
            Some((EventSource::Engine, EventCategory::Error, "VectorVerificationError"))
        }
        EngineOpenError::Io { .. } => {
            Some((EventSource::SqliteInternal, EventCategory::Io, "IoError"))
        }
        _ => None,
    };
    if let Some((source, category, code)) = diagnostic {
        let event = Event { phase: Phase::Failed, source, category, code: Some(code) };
        // Host callbacks cannot replace the original open failure.
        let _ = catch_unwind(AssertUnwindSafe(|| subscriber.on_event(&event)));
    }
    if let EngineOpenError::Corruption(detail) = err {
        let code = match detail.locator {
            CorruptionLocator::OpaqueSqliteError { sqlite_extended_code } => {
                Some(sqlite_extended_code_name_from_int(sqlite_extended_code))
            }
            _ => None,
        };
        let event = Event {
            phase: Phase::Failed,
            source: EventSource::SqliteInternal,
            category: EventCategory::Corruption,
            code,
        };
        subscriber.on_event(&event);
    }
}
