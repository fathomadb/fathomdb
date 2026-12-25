//! Fixed, engine-owned provider dispatch. This module owns no database state.

use crate::maintenance_admission::callback::Callback;
use std::any::Any;
use std::collections::VecDeque;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(test)]
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(feature = "test-hooks")]
use super::d27_observation;
#[cfg(feature = "test-hooks")]
use d27_observation::Collector;
use fathomdb_embedder_api::{Embedder, EmbedderError, Vector};

pub(crate) enum DispatchError {
    NotConfigured,
    Saturated,
    QueuedExpired,
    StartedTimeout,
    Provider(EmbedderError),
    InvalidOutput,
    Panic(Box<dyn Any + Send>),
    Closing,
    Cancelled,
}

impl std::fmt::Debug for DispatchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => formatter.write_str("NotConfigured"),
            Self::Saturated => formatter.write_str("Saturated"),
            Self::QueuedExpired => formatter.write_str("QueuedExpired"),
            Self::StartedTimeout => formatter.write_str("StartedTimeout"),
            Self::Provider(error) => formatter.debug_tuple("Provider").field(error).finish(),
            Self::InvalidOutput => formatter.write_str("InvalidOutput"),
            Self::Panic(_) => formatter.write_str("Panic"),
            Self::Closing => formatter.write_str("Closing"),
            Self::Cancelled => formatter.write_str("Cancelled"),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum EmbedOutput {
    One(Vector),
    Batch(Vec<Vector>),
    Projection(Vec<ProjectedEmbedding>),
}

#[derive(Debug, PartialEq)]
pub(crate) struct ProjectedEmbedding {
    pub(crate) vector: Vector,
    pub(crate) byte_end: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DispatchSnapshot {
    pub(crate) queue_capacity: usize,
    pub(crate) queued: usize,
    pub(crate) active: usize,
    pub(crate) live_workers: usize,
    pub(crate) late_results: usize,
    pub(crate) late_panics: usize,
}

#[derive(Clone)]
pub(crate) struct DispatchAccounting {
    shared: Arc<Shared>,
}

impl DispatchAccounting {
    pub(crate) fn snapshot(&self) -> DispatchSnapshot {
        self.shared.snapshot()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CpuDispatchPacing {
    pub(crate) priority_fg: bool,
    pub(crate) yield_proj_to_fg: bool,
    pub(crate) max_active_proj: usize,
    /// Maximum consecutive foreground requests dispatched while at least one
    /// non-expired projection request waits and `active_proj < max_active_proj`.
    pub(crate) max_consecutive_fg: usize,
    /// Reserved admission slots for `waiting_proj` when `priority_fg` is true,
    /// ensuring a foreground queue flood cannot reject projection submissions.
    pub(crate) proj_queue_capacity: usize,
}

impl CpuDispatchPacing {
    #[allow(dead_code)] // Standalone dispatcher tests and non-CPU paths use disabled pacing.
    pub(crate) const fn disabled() -> Self {
        Self {
            priority_fg: false,
            yield_proj_to_fg: false,
            max_active_proj: usize::MAX,
            max_consecutive_fg: usize::MAX,
            proj_queue_capacity: 0,
        }
    }
}

enum RequestBody {
    One(String),
    Batch(Vec<String>),
    ProjectionOne(String),
    ProjectionBatch(Vec<String>),
}

impl RequestBody {
    fn is_foreground(&self) -> bool {
        matches!(self, Self::One(_) | Self::Batch(_))
    }
}

#[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
pub(crate) trait DispatchMetricsSink: Send + Sync {
    fn record_wait(&self, wait: Duration);
    fn record_overloaded(&self);
}

struct Request {
    body: RequestBody,
    reply: Arc<ReplyState>,
    queued_at: Instant,
}

enum ReplyPhase {
    Queued,
    Started,
    Finished,
}

struct ReplyValue {
    phase: ReplyPhase,
    outcome: Option<Result<EmbedOutput, DispatchError>>,
}

struct ReplyState {
    deadline: Instant,
    queue_wait_us: AtomicU64,
    value: Mutex<ReplyValue>,
    ready: Condvar,
    #[cfg(feature = "test-hooks")]
    observation: Option<(Arc<Collector>, u64)>,
    #[cfg(test)]
    start_pause: Mutex<Option<StartPause>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum StartDisposition {
    Started,
    NewlyExpired,
    AlreadyFinished,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum RetainDisposition {
    Keep,
    NewlyExpired,
    AlreadyFinished,
}

#[cfg(test)]
struct StartPause {
    reached: mpsc::Sender<()>,
    resume: mpsc::Receiver<()>,
    completed: mpsc::Sender<()>,
}

impl ReplyState {
    fn new(
        deadline: Instant,
        #[cfg(feature = "test-hooks")] observation: Option<(Arc<Collector>, u64)>,
    ) -> Self {
        Self {
            deadline,
            queue_wait_us: AtomicU64::new(0),
            value: Mutex::new(ReplyValue { phase: ReplyPhase::Queued, outcome: None }),
            ready: Condvar::new(),
            #[cfg(feature = "test-hooks")]
            observation,
            #[cfg(test)]
            start_pause: Mutex::new(None),
        }
    }

    #[cfg(feature = "test-hooks")]
    fn observe_start(&self) {
        if let Some((collector, id)) = &self.observation {
            collector.start(*id);
        }
    }

    #[cfg(feature = "test-hooks")]
    fn observe_queued(&self) {
        if let Some((collector, id)) = &self.observation {
            collector.queued(*id);
        }
    }

    #[cfg(feature = "test-hooks")]
    fn observe_terminal(&self) {
        if let Some((collector, id)) = &self.observation {
            collector.terminal(*id);
        }
    }

    fn resolve(&self, outcome: Result<EmbedOutput, DispatchError>) -> bool {
        let mut value = self.value.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(value.phase, ReplyPhase::Finished) {
            return false;
        }
        if Instant::now() >= self.deadline {
            let error = if matches!(value.phase, ReplyPhase::Queued) {
                DispatchError::QueuedExpired
            } else {
                DispatchError::StartedTimeout
            };
            value.phase = ReplyPhase::Finished;
            value.outcome = Some(Err(error));
            #[cfg(feature = "test-hooks")]
            self.observe_terminal();
            self.ready.notify_all();
            return false;
        }
        value.phase = ReplyPhase::Finished;
        value.outcome = Some(outcome);
        #[cfg(feature = "test-hooks")]
        self.observe_terminal();
        self.ready.notify_all();
        true
    }

    fn start(&self) -> StartDisposition {
        #[cfg(test)]
        let pause = self.start_pause.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        #[cfg(test)]
        if let Some(gate) = &pause {
            gate.reached.send(()).expect("report pre-lock start handoff");
            gate.resume.recv_timeout(Duration::from_secs(2)).expect("release start handoff");
        }
        let disposition = {
            let mut value = self.value.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let now = Instant::now();
            if !matches!(value.phase, ReplyPhase::Queued) {
                StartDisposition::AlreadyFinished
            } else if now >= self.deadline {
                value.phase = ReplyPhase::Finished;
                value.outcome = Some(Err(DispatchError::QueuedExpired));
                #[cfg(feature = "test-hooks")]
                self.observe_terminal();
                self.ready.notify_all();
                StartDisposition::NewlyExpired
            } else {
                value.phase = ReplyPhase::Started;
                #[cfg(feature = "test-hooks")]
                self.observe_start();
                StartDisposition::Started
            }
        };
        #[cfg(test)]
        if let Some(gate) = pause {
            gate.completed.send(()).expect("report completed start handoff");
        }
        disposition
    }

    fn check_queued_retention(&self, now: Instant) -> RetainDisposition {
        let mut value = self.value.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(value.phase, ReplyPhase::Finished) {
            return RetainDisposition::AlreadyFinished;
        }
        if now >= self.deadline && matches!(value.phase, ReplyPhase::Queued) {
            value.phase = ReplyPhase::Finished;
            value.outcome = Some(Err(DispatchError::QueuedExpired));
            #[cfg(feature = "test-hooks")]
            self.observe_terminal();
            self.ready.notify_all();
            return RetainDisposition::NewlyExpired;
        }
        RetainDisposition::Keep
    }

    fn wait(&self) -> Result<EmbedOutput, DispatchError> {
        let mut value = self.value.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(outcome) = value.outcome.take() {
                return outcome;
            }
            let now = Instant::now();
            if now >= self.deadline && !matches!(value.phase, ReplyPhase::Finished) {
                let error = if matches!(value.phase, ReplyPhase::Queued) {
                    DispatchError::QueuedExpired
                } else {
                    DispatchError::StartedTimeout
                };
                value.phase = ReplyPhase::Finished;
                #[cfg(feature = "test-hooks")]
                self.observe_terminal();
                self.ready.notify_all();
                return Err(error);
            }
            let remaining = self.deadline.saturating_duration_since(now);
            value = self
                .ready
                .wait_timeout(value, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

pub(crate) struct EmbedReply {
    reply: Arc<ReplyState>,
}

impl EmbedReply {
    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn wait_with_queue_wait(self) -> (Result<EmbedOutput, DispatchError>, Duration) {
        let outcome = self.reply.wait();
        let waited = Duration::from_micros(self.reply.queue_wait_us.load(Ordering::Relaxed));
        (outcome, waited)
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.reply.deadline
    }

    pub(crate) fn wait(self) -> Result<EmbedOutput, DispatchError> {
        self.reply.wait()
    }

    pub(crate) fn cancel(&self) {
        self.reply.resolve(Err(DispatchError::Cancelled));
    }

    #[cfg(test)]
    pub(crate) fn pause_before_start_for_test(
        &self,
    ) -> (mpsc::Receiver<()>, mpsc::Sender<()>, mpsc::Receiver<()>) {
        let (reached, reached_reply) = mpsc::channel();
        let (resume, resume_reply) = mpsc::channel();
        let (completed, completed_reply) = mpsc::channel();
        let gate = StartPause { reached, resume: resume_reply, completed };
        *self.reply.start_pause.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(gate);
        (reached_reply, resume, completed_reply)
    }
}

impl Drop for EmbedReply {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// A provider taken from a drained dispatcher; dropping it may run caller code.
pub(crate) type ReleasedProvider = Option<Arc<dyn Embedder>>;

struct QueueState {
    waiting: VecDeque<Request>,
    waiting_fg: VecDeque<Request>,
    waiting_proj: VecDeque<Request>,
    active: Vec<Arc<ReplyState>>,
    active_fg: usize,
    active_proj: usize,
    consecutive_fg: usize,
    closing: bool,
    live_workers: usize,
    late_results: usize,
    late_panics: usize,
}

impl QueueState {
    fn queued_len(&self) -> usize {
        self.waiting.len() + self.waiting_fg.len() + self.waiting_proj.len()
    }

    fn has_fg_pending(&self) -> bool {
        self.active_fg > 0
            || !self.waiting_fg.is_empty()
            || self.waiting.iter().any(|req| req.body.is_foreground())
    }

    fn assert_active_invariant(&self) {
        debug_assert_eq!(
            self.active_fg + self.active_proj,
            self.active.len(),
            "active_fg ({}) + active_proj ({}) must equal active.len() ({})",
            self.active_fg,
            self.active_proj,
            self.active.len()
        );
    }
}

struct Shared {
    provider: Mutex<Option<Arc<dyn Embedder>>>,
    dimension: usize,
    queue_capacity: usize,
    pacing: CpuDispatchPacing,
    timeout_ms: AtomicU64,
    state: Mutex<QueueState>,
    changed: Condvar,
    metrics: OnceLock<Arc<dyn DispatchMetricsSink>>,
    #[cfg(feature = "test-hooks")]
    observation: Mutex<Option<Arc<Collector>>>,
}

impl Shared {
    fn snapshot(&self) -> DispatchSnapshot {
        let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        DispatchSnapshot {
            queue_capacity: self.queue_capacity,
            queued: state.queued_len(),
            active: state.active.len(),
            live_workers: state.live_workers,
            late_results: state.late_results,
            late_panics: state.late_panics,
        }
    }
}

#[cfg(test)]
#[allow(dead_code)] // Standalone dispatcher tests do not observe Engine close.
#[derive(Clone, Debug)]
pub(crate) struct DrainDecision {
    pub(crate) proposed_deadline: Instant,
    pub(crate) selected_deadline: Instant,
    pub(crate) timeout_at: Option<Instant>,
    pub(crate) waits: usize,
}

#[cfg(test)]
#[allow(dead_code)] // Only Engine close tests consume this std-only observation.
#[derive(Clone, Debug, Default)]
pub(crate) struct DrainObservation {
    pub(crate) sqlite_boundaries: Vec<(Instant, usize)>,
    pub(crate) proposals: Vec<(Instant, Instant)>,
    pub(crate) decisions: Vec<DrainDecision>,
}

pub(crate) struct EmbedDispatcher {
    shared: Option<Arc<Shared>>,
    handles: Mutex<Vec<JoinHandle<()>>>,
    drain_deadline: Mutex<Option<Instant>>,
    #[cfg(test)]
    drain_observation: Arc<Mutex<DrainObservation>>,
    #[cfg(test)]
    #[allow(dead_code)] // Standalone core tests include this module without engine lifecycle.
    drain_budget_ms: AtomicU64,
}

impl EmbedDispatcher {
    pub(crate) fn new(
        provider: Option<Arc<dyn Embedder>>,
        pool_size: usize,
        timeout: Duration,
    ) -> io::Result<Self> {
        Self::new_with_pacing(provider, pool_size, timeout, CpuDispatchPacing::disabled())
    }

    pub(crate) fn new_with_pacing(
        provider: Option<Arc<dyn Embedder>>,
        pool_size: usize,
        timeout: Duration,
        pacing: CpuDispatchPacing,
    ) -> io::Result<Self> {
        let Some(provider) = provider else {
            return Ok(Self {
                shared: None,
                handles: Mutex::new(Vec::new()),
                drain_deadline: Mutex::new(None),
                #[cfg(test)]
                drain_observation: Arc::default(),
                #[cfg(test)]
                drain_budget_ms: AtomicU64::new(30_000),
            });
        };
        if !(1..=64).contains(&pool_size) || timeout.is_zero() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid embed pool settings"));
        }
        let queue_capacity = pool_size
            .checked_mul(4)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "embed queue overflow"))?;
        let pacing = if pacing.priority_fg {
            CpuDispatchPacing {
                priority_fg: true,
                yield_proj_to_fg: pacing.yield_proj_to_fg,
                max_active_proj: pacing.max_active_proj.clamp(1, pool_size),
                max_consecutive_fg: pacing.max_consecutive_fg.max(1),
                proj_queue_capacity: if pacing.proj_queue_capacity == 0 {
                    pool_size.saturating_mul(2).max(1)
                } else {
                    pacing.proj_queue_capacity
                },
            }
        } else {
            CpuDispatchPacing::disabled()
        };
        let dimension = provider.identity().dimension as usize;
        let shared = Arc::new(Shared {
            provider: Mutex::new(Some(provider)),
            dimension,
            queue_capacity,
            pacing,
            timeout_ms: AtomicU64::new(timeout.as_millis() as u64),
            state: Mutex::new(QueueState {
                waiting: VecDeque::with_capacity(if pacing.priority_fg {
                    0
                } else {
                    queue_capacity
                }),
                waiting_fg: VecDeque::with_capacity(if pacing.priority_fg {
                    queue_capacity
                } else {
                    0
                }),
                waiting_proj: VecDeque::with_capacity(if pacing.priority_fg {
                    pacing.proj_queue_capacity
                } else {
                    0
                }),
                active: Vec::with_capacity(pool_size),
                active_fg: 0,
                active_proj: 0,
                consecutive_fg: 0,
                closing: false,
                live_workers: 0,
                late_results: 0,
                late_panics: 0,
            }),
            changed: Condvar::new(),
            metrics: OnceLock::new(),
            #[cfg(feature = "test-hooks")]
            observation: Mutex::new(None),
        });
        let mut handles = Vec::with_capacity(pool_size);
        for index in 0..pool_size {
            let worker_shared = Arc::clone(&shared);
            match thread::Builder::new()
                .name(format!("fathomdb-embed-{index}"))
                .spawn(move || worker_loop(worker_shared))
            {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    stop(&shared);
                    for handle in handles {
                        let _ = handle.join();
                    }
                    return Err(error);
                }
            }
        }
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while state.live_workers != pool_size {
            state = shared.changed.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        drop(state);
        Ok(Self {
            shared: Some(shared),
            handles: Mutex::new(handles),
            drain_deadline: Mutex::new(None),
            #[cfg(test)]
            drain_observation: Arc::default(),
            #[cfg(test)]
            drain_budget_ms: AtomicU64::new(30_000),
        })
    }

    pub(crate) fn submit_text(&self, text: String) -> Result<EmbedReply, DispatchError> {
        self.submit(RequestBody::One(text))
    }

    pub(crate) fn submit_projection(&self, text: String) -> Result<EmbedReply, DispatchError> {
        self.submit(RequestBody::ProjectionOne(text))
    }

    pub(crate) fn submit_projection_batch(
        &self,
        texts: Vec<String>,
    ) -> Result<EmbedReply, DispatchError> {
        self.submit(RequestBody::ProjectionBatch(texts))
    }

    pub(crate) fn submit_batch(&self, texts: Vec<String>) -> Result<EmbedReply, DispatchError> {
        self.submit(RequestBody::Batch(texts))
    }

    fn submit(&self, body: RequestBody) -> Result<EmbedReply, DispatchError> {
        let Some(shared) = &self.shared else {
            return Err(DispatchError::NotConfigured);
        };
        let deadline =
            Instant::now() + Duration::from_millis(shared.timeout_ms.load(Ordering::Relaxed));
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        #[cfg(feature = "test-hooks")]
        let observation =
            shared.observation.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(
                |collector| {
                    (Arc::clone(collector), collector.admit(d27_observation::current_owner()))
                },
            );
        let reply = Arc::new(ReplyState::new(
            deadline,
            #[cfg(feature = "test-hooks")]
            observation,
        ));
        if state.closing {
            #[cfg(feature = "test-hooks")]
            reply.resolve(Err(DispatchError::Closing));
            return Err(DispatchError::Closing);
        }
        let now = Instant::now();
        let mut newly_expired: usize = 0;
        let mut prune_queue = |queue: &mut VecDeque<Request>| {
            queue.retain(|request| match request.reply.check_queued_retention(now) {
                RetainDisposition::Keep => true,
                RetainDisposition::NewlyExpired => {
                    newly_expired += 1;
                    false
                }
                RetainDisposition::AlreadyFinished => false,
            });
        };
        prune_queue(&mut state.waiting);
        prune_queue(&mut state.waiting_fg);
        prune_queue(&mut state.waiting_proj);
        if newly_expired > 0 {
            if let Some(sink) = shared.metrics.get() {
                for _ in 0..newly_expired {
                    sink.record_overloaded();
                }
            }
        }
        let is_fg = body.is_foreground();
        let saturated = if shared.pacing.priority_fg {
            if is_fg {
                state.waiting_fg.len() == shared.queue_capacity
            } else {
                state.waiting_proj.len() == shared.pacing.proj_queue_capacity
            }
        } else {
            state.waiting.len() == shared.queue_capacity
        };
        if saturated {
            if let Some(sink) = shared.metrics.get() {
                sink.record_overloaded();
            }
            #[cfg(feature = "test-hooks")]
            reply.resolve(Err(DispatchError::Saturated));
            return Err(DispatchError::Saturated);
        }
        #[cfg(feature = "test-hooks")]
        reply.observe_queued();
        let request = Request { body, reply: Arc::clone(&reply), queued_at: now };
        if shared.pacing.priority_fg {
            if is_fg {
                state.waiting_fg.push_back(request);
            } else {
                state.waiting_proj.push_back(request);
            }
        } else {
            state.waiting.push_back(request);
        }
        shared.changed.notify_all();
        Ok(EmbedReply { reply })
    }

    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn has_foreground_pending(&self) -> bool {
        let Some(shared) = &self.shared else {
            return false;
        };
        let state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.has_fg_pending()
    }

    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn wait_for_foreground_idle(
        &self,
        timeout: Duration,
        should_stop: impl Fn() -> bool,
    ) -> bool {
        let Some(shared) = &self.shared else {
            return !should_stop();
        };
        let deadline = Instant::now() + timeout;
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if should_stop() || state.closing {
                return false;
            }
            if !state.has_fg_pending() {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            let slice = deadline.saturating_duration_since(now).min(Duration::from_millis(5));
            state = shared
                .changed
                .wait_timeout(state, slice)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    #[cfg(test)]
    #[allow(dead_code)] // Standalone dispatcher tests verify unconditional active-lane invariants.
    pub(crate) fn active_lane_counts_for_test(&self) -> (usize, usize, usize) {
        let Some(shared) = &self.shared else {
            return (0, 0, 0);
        };
        let state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.active_fg, state.active_proj, state.active.len())
    }

    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn attach_metrics_sink(&self, sink: Arc<dyn DispatchMetricsSink>) {
        if let Some(shared) = &self.shared {
            let _ = shared.metrics.set(sink);
        }
    }

    #[cfg(feature = "test-hooks")]
    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn begin_d27_observation(&self, origin: Instant) {
        if let Some(shared) = &self.shared {
            *shared.observation.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(Arc::new(Collector::new(origin)));
        }
    }

    #[cfg(feature = "test-hooks")]
    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn d27_observation(
        &self,
        scheduler: usize,
        embedder: usize,
    ) -> Option<d27_observation::D27Observation> {
        self.shared
            .as_ref()?
            .observation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|collector| collector.snapshot(scheduler, embedder))
    }

    #[cfg(feature = "test-hooks")]
    #[allow(dead_code)] // Standalone dispatcher tests include this module without Engine.
    pub(crate) fn observe_projection_admission(&self, count: usize) {
        if let Some(shared) = &self.shared {
            if let Some(collector) =
                shared.observation.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            {
                collector.projection_admitted(count);
            }
        }
    }

    pub(crate) fn close(&self) {
        if let Some(shared) = &self.shared {
            stop(shared);
        }
    }

    #[cfg(test)]
    #[allow(dead_code)] // Standalone core tests include this module without engine lifecycle.
    pub(crate) fn set_drain_budget_ms_for_test(&self, budget_ms: u64) {
        self.drain_budget_ms.store(budget_ms, Ordering::Relaxed);
    }

    #[cfg(test)]
    #[allow(dead_code)] // Standalone dispatcher tests do not observe Engine close.
    pub(crate) fn drain_observation_for_test(&self) -> Arc<Mutex<DrainObservation>> {
        Arc::clone(&self.drain_observation)
    }

    #[cfg(test)]
    #[allow(dead_code)] // Standalone core tests have no SQLite owners.
    pub(crate) fn observe_sqlite_quiescence_for_test(&self, owners: usize) {
        self.drain_observation
            .lock()
            .expect("drain observation")
            .sqlite_boundaries
            .push((Instant::now(), owners));
    }

    /// Returns `None` while a provider worker remains. On success the caller
    /// receives the released provider so it can drop it after leaving every
    /// engine lock: a caller-supplied `Drop` may re-enter `Engine::close`.
    #[allow(dead_code)] // Standalone core tests include this module without engine lifecycle.
    pub(crate) fn join_after_quiescence(&self) -> Option<ReleasedProvider> {
        #[cfg(test)]
        let budget = Duration::from_millis(self.drain_budget_ms.load(Ordering::Relaxed));
        #[cfg(not(test))]
        let budget = Duration::from_secs(30);
        #[cfg(test)]
        {
            let proposed_at = Instant::now();
            let deadline = proposed_at + budget;
            self.drain_observation
                .lock()
                .expect("drain observation")
                .proposals
                .push((proposed_at, deadline));
            self.drain_until(deadline)
        }
        #[cfg(not(test))]
        self.drain_until(Instant::now() + budget)
    }

    #[allow(dead_code)] // Standalone core tests include this module without calling the engine test seam.
    pub(crate) fn set_timeout_ms_for_test(&self, timeout_ms: u64) {
        if let Some(shared) = &self.shared {
            shared.timeout_ms.store(timeout_ms, Ordering::Relaxed);
        }
    }

    #[allow(dead_code)] // Only the close-deadline test seam calls this outside `Engine::close`.
    pub(crate) fn join_until(&self, deadline: Instant) -> bool {
        self.drain_until(deadline).is_some()
    }

    fn drain_until(&self, deadline: Instant) -> Option<ReleasedProvider> {
        let Some(shared) = &self.shared else {
            return Some(None);
        };
        #[cfg(test)]
        let proposed_deadline = deadline;
        let deadline = {
            let mut first =
                self.drain_deadline.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *first.get_or_insert(deadline)
        };
        #[cfg(test)]
        let decision = {
            let mut observation = self.drain_observation.lock().expect("drain observation");
            let index = observation.decisions.len();
            observation.decisions.push(DrainDecision {
                proposed_deadline,
                selected_deadline: deadline,
                timeout_at: None,
                waits: 0,
            });
            index
        };
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while state.live_workers != 0 {
            let now = Instant::now();
            if now >= deadline {
                #[cfg(test)]
                {
                    self.drain_observation.lock().expect("drain observation").decisions[decision]
                        .timeout_at = Some(now);
                }
                return None;
            }
            #[cfg(test)]
            {
                self.drain_observation.lock().expect("drain observation").decisions[decision]
                    .waits += 1;
            }
            state = shared
                .changed
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        drop(state);
        for handle in self.handles.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).drain(..)
        {
            let _ = handle.join();
        }
        let released =
            shared.provider.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        Some(released)
    }

    pub(crate) fn snapshot(&self) -> DispatchSnapshot {
        self.shared.as_ref().map_or_else(DispatchSnapshot::default, |shared| shared.snapshot())
    }

    pub(crate) fn accounting(&self) -> Option<DispatchAccounting> {
        self.shared.as_ref().map(|shared| DispatchAccounting { shared: Arc::clone(shared) })
    }
}

impl Drop for EmbedDispatcher {
    fn drop(&mut self) {
        self.close();
    }
}

fn stop(shared: &Shared) {
    let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.closing {
        return;
    }
    state.closing = true;
    for request in state.waiting.drain(..) {
        request.reply.resolve(Err(DispatchError::Closing));
    }
    for request in state.waiting_fg.drain(..) {
        request.reply.resolve(Err(DispatchError::Closing));
    }
    for request in state.waiting_proj.drain(..) {
        request.reply.resolve(Err(DispatchError::Closing));
    }
    for reply in &state.active {
        reply.resolve(Err(DispatchError::Closing));
    }
    shared.changed.notify_all();
}

fn valid(vector: &Vector, dimension: usize) -> bool {
    vector.len() == dimension && vector.iter().all(|value| value.is_finite())
}

fn invoke(shared: &Shared, body: RequestBody) -> Result<EmbedOutput, DispatchError> {
    let _callback = Callback::enter();
    let provider = shared
        .provider
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .cloned()
        .ok_or(DispatchError::Closing)?;
    let expected_rows = match &body {
        RequestBody::One(_) => None,
        RequestBody::ProjectionOne(_) => Some(1),
        RequestBody::Batch(texts) | RequestBody::ProjectionBatch(texts) => Some(texts.len()),
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| match body {
        RequestBody::One(text) => {
            provider.embed(&text).map(EmbedOutput::One).map_err(DispatchError::Provider)
        }
        RequestBody::Batch(texts) => {
            let inputs: Vec<&str> = texts.iter().map(String::as_str).collect();
            provider.embed_batch(&inputs).map(EmbedOutput::Batch).map_err(DispatchError::Provider)
        }
        RequestBody::ProjectionOne(text) => {
            let vector = provider.embed(&text).map_err(DispatchError::Provider)?;
            projection_output(provider.as_ref(), &[text], vec![vector])
        }
        RequestBody::ProjectionBatch(texts) => {
            let inputs: Vec<&str> = texts.iter().map(String::as_str).collect();
            let vectors = provider.embed_batch(&inputs).map_err(DispatchError::Provider)?;
            projection_output(provider.as_ref(), &texts, vectors)
        }
    }));
    match outcome {
        Err(payload) => Err(DispatchError::Panic(payload)),
        Ok(Err(error)) => Err(error),
        Ok(Ok(EmbedOutput::One(vector))) if valid(&vector, shared.dimension) => {
            Ok(EmbedOutput::One(vector))
        }
        Ok(Ok(EmbedOutput::Batch(vectors)))
            if Some(vectors.len()) == expected_rows
                && !vectors.is_empty()
                && vectors.iter().all(|vector| valid(vector, shared.dimension)) =>
        {
            Ok(EmbedOutput::Batch(vectors))
        }
        Ok(Ok(EmbedOutput::Projection(rows)))
            if Some(rows.len()) == expected_rows
                && !rows.is_empty()
                && rows.iter().all(|row| valid(&row.vector, shared.dimension)) =>
        {
            Ok(EmbedOutput::Projection(rows))
        }
        Ok(Ok(_)) => Err(DispatchError::InvalidOutput),
    }
}

fn projection_output(
    provider: &dyn Embedder,
    texts: &[String],
    vectors: Vec<Vector>,
) -> Result<EmbedOutput, DispatchError> {
    if texts.len() != vectors.len() {
        return Err(DispatchError::InvalidOutput);
    }
    let rows = texts
        .iter()
        .zip(vectors)
        .map(|(text, vector)| {
            let byte_end = provider.truncation_offset(text).map_err(DispatchError::Provider)?;
            if byte_end.is_some_and(|end| end > text.len() || !text.is_char_boundary(end)) {
                return Err(DispatchError::InvalidOutput);
            }
            Ok(ProjectedEmbedding { vector, byte_end })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(EmbedOutput::Projection(rows))
}

fn try_start_request(shared: &Shared, state: &mut QueueState, request: Request) -> Option<Request> {
    match request.reply.start() {
        StartDisposition::Started => {
            let waited = request.queued_at.elapsed();
            request
                .reply
                .queue_wait_us
                .store(u64::try_from(waited.as_micros()).unwrap_or(u64::MAX), Ordering::Relaxed);
            if let Some(sink) = shared.metrics.get() {
                sink.record_wait(waited);
            }
            if request.body.is_foreground() {
                state.active_fg += 1;
            } else {
                state.active_proj += 1;
            }
            state.active.push(Arc::clone(&request.reply));
            state.assert_active_invariant();
            Some(request)
        }
        StartDisposition::NewlyExpired => {
            if let Some(sink) = shared.metrics.get() {
                sink.record_overloaded();
            }
            None
        }
        StartDisposition::AlreadyFinished => None,
    }
}

struct ActiveSlotGuard<'a> {
    shared: &'a Shared,
    reply: &'a Arc<ReplyState>,
    is_fg: bool,
    armed: bool,
}

impl Drop for ActiveSlotGuard<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.is_fg {
            state.active_fg = state.active_fg.saturating_sub(1);
        } else {
            state.active_proj = state.active_proj.saturating_sub(1);
        }
        state.active.retain(|reply| !Arc::ptr_eq(reply, self.reply));
        state.assert_active_invariant();
        self.shared.changed.notify_all();
    }
}

fn worker_loop(shared: Arc<Shared>) {
    {
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.live_workers += 1;
        shared.changed.notify_all();
    }
    loop {
        let request = {
            let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            loop {
                if state.closing {
                    break None;
                }
                if shared.pacing.priority_fg {
                    let proj_eligible = state.active_proj < shared.pacing.max_active_proj
                        && !state.waiting_proj.is_empty();
                    if proj_eligible && state.consecutive_fg >= shared.pacing.max_consecutive_fg {
                        if let Some(request) = state.waiting_proj.pop_front() {
                            if let Some(started) = try_start_request(&shared, &mut state, request) {
                                state.consecutive_fg = 0;
                                break Some(started);
                            }
                            continue;
                        }
                    }
                    if let Some(request) = state.waiting_fg.pop_front() {
                        if let Some(started) = try_start_request(&shared, &mut state, request) {
                            if !state.waiting_proj.is_empty() {
                                state.consecutive_fg = state.consecutive_fg.saturating_add(1);
                            } else {
                                state.consecutive_fg = 0;
                            }
                            break Some(started);
                        }
                        continue;
                    }
                    if proj_eligible && (!shared.pacing.yield_proj_to_fg || !state.has_fg_pending())
                    {
                        if let Some(request) = state.waiting_proj.pop_front() {
                            if let Some(started) = try_start_request(&shared, &mut state, request) {
                                state.consecutive_fg = 0;
                                break Some(started);
                            }
                            continue;
                        }
                    }
                    state =
                        shared.changed.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
                } else if let Some(request) = state.waiting.pop_front() {
                    if let Some(started) = try_start_request(&shared, &mut state, request) {
                        break Some(started);
                    }
                    continue;
                } else {
                    state =
                        shared.changed.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
        };
        let Some(request) = request else {
            break;
        };
        let is_fg = request.body.is_foreground();
        let mut active_guard =
            ActiveSlotGuard { shared: &shared, reply: &request.reply, is_fg, armed: true };
        let result = invoke(&shared, request.body);
        let is_panic = matches!(result, Err(DispatchError::Panic(_)));
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        active_guard.armed = false;
        if is_fg {
            state.active_fg = state.active_fg.saturating_sub(1);
        } else {
            state.active_proj = state.active_proj.saturating_sub(1);
        }
        state.active.retain(|reply| !Arc::ptr_eq(reply, &request.reply));
        state.assert_active_invariant();
        if !request.reply.resolve(result) {
            if is_panic {
                state.late_panics += 1;
            } else {
                state.late_results += 1;
            }
        }
        shared.changed.notify_all();
    }
    let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.live_workers -= 1;
    shared.changed.notify_all();
}

#[cfg(test)]
#[test]
fn slice75_whitebox_active_lane_counts_anti_starvation_and_cancel_drop_invariants() {
    use fathomdb_embedder_api::EmbedderIdentity;
    use std::sync::atomic::AtomicUsize;

    // Part A: Deterministic barrier-gated preemption proof for `max_consecutive_fg = 2`.
    // Hold the single worker inside `"blocker"` while populating both `waiting_fg` (4 items)
    // and `waiting_proj` (2 items), then release the gate and assert `"proj:0"` is dispatched
    // strictly before `waiting_fg` empties (exact sequence: blocker, fg:0, fg:1, proj:0, fg:2, fg:3, proj:1).
    {
        struct GatedEmbedder {
            blocker_entered: Arc<(Mutex<bool>, Condvar)>,
            blocker_release: Arc<(Mutex<bool>, Condvar)>,
            dispatch_order: Arc<Mutex<Vec<String>>>,
        }

        impl Embedder for GatedEmbedder {
            fn identity(&self) -> EmbedderIdentity {
                EmbedderIdentity {
                    name: "slice75-gated".into(),
                    revision: "1".into(),
                    dimension: 2,
                }
            }

            fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
                self.dispatch_order.lock().unwrap().push(text.to_string());
                if text == "blocker" {
                    let (lock, cvar) = &*self.blocker_entered;
                    *lock.lock().unwrap() = true;
                    cvar.notify_all();
                    let (rlock, rcvar) = &*self.blocker_release;
                    let mut released = rlock.lock().unwrap();
                    while !*released {
                        released = rcvar.wait(released).unwrap();
                    }
                }
                Ok(vec![1.0, 0.0])
            }
        }

        let blocker_entered = Arc::new((Mutex::new(false), Condvar::new()));
        let blocker_release = Arc::new((Mutex::new(false), Condvar::new()));
        let dispatch_order = Arc::new(Mutex::new(Vec::<String>::new()));
        let embedder: Arc<dyn Embedder> = Arc::new(GatedEmbedder {
            blocker_entered: Arc::clone(&blocker_entered),
            blocker_release: Arc::clone(&blocker_release),
            dispatch_order: Arc::clone(&dispatch_order),
        });
        let pacing = CpuDispatchPacing {
            priority_fg: true,
            yield_proj_to_fg: true,
            max_active_proj: 1,
            max_consecutive_fg: 2,
            proj_queue_capacity: 4,
        };
        let dispatcher =
            EmbedDispatcher::new_with_pacing(Some(embedder), 1, Duration::from_secs(5), pacing)
                .expect("construct single-worker gated dispatcher");

        let blocker_h = dispatcher.submit_text("blocker".to_string()).expect("admit blocker");
        {
            let (lock, cvar) = &*blocker_entered;
            let mut entered = lock.lock().unwrap();
            while !*entered {
                entered = cvar.wait(entered).unwrap();
            }
        }

        let mut fg_hs = Vec::new();
        for i in 0..4 {
            fg_hs.push(dispatcher.submit_text(format!("fg:{i}")).expect("admit fg"));
        }
        let mut proj_hs = Vec::new();
        for i in 0..2 {
            proj_hs.push(dispatcher.submit_projection(format!("proj:{i}")).expect("admit proj"));
        }
        {
            let state = dispatcher.shared.as_ref().unwrap().state.lock().unwrap();
            assert_eq!(state.waiting_fg.len(), 4, "all 4 fg jobs must be queued behind blocker");
            assert_eq!(state.waiting_proj.len(), 2, "both proj jobs must be queued behind blocker");
        }

        // Release blocker so the single worker drains with both queues populated.
        {
            let (rlock, rcvar) = &*blocker_release;
            *rlock.lock().unwrap() = true;
            rcvar.notify_all();
        }
        assert!(blocker_h.wait().is_ok());
        for h in fg_hs {
            assert!(h.wait().is_ok());
        }
        for h in proj_hs {
            assert!(matches!(h.wait(), Ok(EmbedOutput::Projection(_))));
        }

        let order = dispatch_order.lock().unwrap().clone();
        assert_eq!(
            order,
            vec!["blocker", "fg:0", "fg:1", "proj:0", "fg:2", "fg:3", "proj:1"],
            "max_consecutive_fg=2 must dispatch proj:0 strictly before waiting_fg empties"
        );
        dispatcher.close();
        assert!(dispatcher.join_until(Instant::now() + Duration::from_secs(2)));
    }

    // Part B: Concurrent 2-worker flood with mid-flight handle cancellation/drop verifying
    // `active_fg + active_proj == active.len()`, `active_proj <= 1`, and `(0, 0, 0)` on quiescence.
    struct DelayEmbedder {
        sleep: Duration,
        proj_calls: Arc<AtomicUsize>,
        fg_calls: Arc<AtomicUsize>,
    }

    impl Embedder for DelayEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity { name: "slice75-whitebox".into(), revision: "1".into(), dimension: 2 }
        }

        fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
            thread::sleep(self.sleep);
            if text.starts_with("proj:") {
                self.proj_calls.fetch_add(1, Ordering::Relaxed);
            } else {
                self.fg_calls.fetch_add(1, Ordering::Relaxed);
            }
            Ok(vec![1.0, 0.0])
        }

        fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
            thread::sleep(self.sleep);
            self.proj_calls.fetch_add(texts.len(), Ordering::Relaxed);
            Ok(vec![vec![1.0, 0.0]; texts.len()])
        }
    }

    let proj_calls = Arc::new(AtomicUsize::new(0));
    let fg_calls = Arc::new(AtomicUsize::new(0));
    let embedder: Arc<dyn Embedder> = Arc::new(DelayEmbedder {
        sleep: Duration::from_millis(2),
        proj_calls: Arc::clone(&proj_calls),
        fg_calls: Arc::clone(&fg_calls),
    });
    let pacing = CpuDispatchPacing {
        priority_fg: true,
        yield_proj_to_fg: true,
        max_active_proj: 1,
        max_consecutive_fg: 2,
        proj_queue_capacity: 4,
    };
    let dispatcher =
        EmbedDispatcher::new_with_pacing(Some(embedder), 2, Duration::from_secs(5), pacing)
            .expect("construct paced dispatcher");

    let mut proj_handles = Vec::new();
    for i in 0..4 {
        proj_handles.push(dispatcher.submit_projection(format!("proj:{i}")).expect("admit proj"));
    }
    let mut fg_handles = Vec::new();
    for i in 0..16 {
        let h = dispatcher.submit_text(format!("fg:{i}"));
        let (afg, aproj, total) = dispatcher.active_lane_counts_for_test();
        assert_eq!(
            afg + aproj,
            total,
            "active_fg ({afg}) + active_proj ({aproj}) must equal active.len() ({total})"
        );
        assert!(aproj <= 1, "max_active_proj=1 violated: active_proj={aproj}");
        if let Ok(handle) = h {
            if i % 3 == 0 {
                // Explicit cancel/drop mid-flight.
                drop(handle);
            } else {
                fg_handles.push(handle);
            }
        }
    }

    let mut bg_completed = 0usize;
    for h in proj_handles {
        if matches!(h.wait(), Ok(EmbedOutput::Projection(_))) {
            bg_completed += 1;
        }
    }
    for h in fg_handles {
        let _ = h.wait();
    }
    assert!(bg_completed > 0);
    assert!(proj_calls.load(Ordering::Relaxed) > 0);
    assert!(fg_calls.load(Ordering::Relaxed) > 0);

    let deadline = Instant::now() + Duration::from_secs(2);
    while dispatcher.active_lane_counts_for_test() != (0, 0, 0) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        dispatcher.active_lane_counts_for_test(),
        (0, 0, 0),
        "active_fg/active_proj/active.len() must return to (0, 0, 0) after quiescence"
    );
    assert_eq!(dispatcher.snapshot().active, 0);

    dispatcher.close();
    assert!(dispatcher.join_until(Instant::now() + Duration::from_secs(2)));
}
