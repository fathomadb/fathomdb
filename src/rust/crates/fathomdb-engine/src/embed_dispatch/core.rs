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

enum RequestBody {
    One(String),
    Batch(Vec<String>),
    ProjectionOne(String),
    ProjectionBatch(Vec<String>),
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
    active: Vec<Arc<ReplyState>>,
    closing: bool,
    live_workers: usize,
    late_results: usize,
    late_panics: usize,
}

struct Shared {
    provider: Mutex<Option<Arc<dyn Embedder>>>,
    dimension: usize,
    queue_capacity: usize,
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
            queued: state.waiting.len(),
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
        let dimension = provider.identity().dimension as usize;
        let shared = Arc::new(Shared {
            provider: Mutex::new(Some(provider)),
            dimension,
            queue_capacity,
            timeout_ms: AtomicU64::new(timeout.as_millis() as u64),
            state: Mutex::new(QueueState {
                waiting: VecDeque::with_capacity(queue_capacity),
                active: Vec::with_capacity(pool_size),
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
        state.waiting.retain(|request| match request.reply.check_queued_retention(now) {
            RetainDisposition::Keep => true,
            RetainDisposition::NewlyExpired => {
                newly_expired += 1;
                false
            }
            RetainDisposition::AlreadyFinished => false,
        });
        if newly_expired > 0 {
            if let Some(sink) = shared.metrics.get() {
                for _ in 0..newly_expired {
                    sink.record_overloaded();
                }
            }
        }
        if state.waiting.len() == shared.queue_capacity {
            if let Some(sink) = shared.metrics.get() {
                sink.record_overloaded();
            }
            #[cfg(feature = "test-hooks")]
            reply.resolve(Err(DispatchError::Saturated));
            return Err(DispatchError::Saturated);
        }
        #[cfg(feature = "test-hooks")]
        reply.observe_queued();
        state.waiting.push_back(Request { body, reply: Arc::clone(&reply), queued_at: now });
        shared.changed.notify_one();
        Ok(EmbedReply { reply })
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
                if let Some(request) = state.waiting.pop_front() {
                    match request.reply.start() {
                        StartDisposition::Started => {
                            let waited = request.queued_at.elapsed();
                            request.reply.queue_wait_us.store(
                                u64::try_from(waited.as_micros()).unwrap_or(u64::MAX),
                                Ordering::Relaxed,
                            );
                            if let Some(sink) = shared.metrics.get() {
                                sink.record_wait(waited);
                            }
                            state.active.push(Arc::clone(&request.reply));
                            break Some(request);
                        }
                        StartDisposition::NewlyExpired => {
                            if let Some(sink) = shared.metrics.get() {
                                sink.record_overloaded();
                            }
                        }
                        StartDisposition::AlreadyFinished => {}
                    }
                    continue;
                }
                state = shared.changed.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        let Some(request) = request else {
            break;
        };
        let result = invoke(&shared, request.body);
        let is_panic = matches!(result, Err(DispatchError::Panic(_)));
        let mut state = shared.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.active.retain(|reply| !Arc::ptr_eq(reply, &request.reply));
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
