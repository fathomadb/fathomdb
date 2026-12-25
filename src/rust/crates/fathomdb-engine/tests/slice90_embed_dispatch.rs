//! Executor-only tests for the bounded engine-owned embed dispatcher.

#[cfg(feature = "test-hooks")]
#[allow(dead_code)] // The standalone dispatcher tests exercise the collector, not owner scopes.
#[path = "../src/embed_dispatch/d27_observation.rs"]
mod d27_observation;

#[path = "../src/maintenance_admission/callback.rs"]
pub(crate) mod callback;

mod maintenance_admission {
    pub(crate) use crate::callback;
}

#[path = "../src/embed_dispatch/core.rs"]
mod embed_dispatch;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use embed_dispatch::{CpuDispatchPacing, DispatchError, EmbedDispatcher, EmbedOutput};
use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};

const DIMENSION: u32 = 2;

struct Invocation {
    release: mpsc::Sender<()>,
}

impl Invocation {
    fn release(self) {
        self.release.send(()).expect("release provider call");
    }
}

struct ActiveCall<'a>(&'a AtomicUsize);

impl Drop for ActiveCall<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct RendezvousEmbedder {
    started: mpsc::Sender<Invocation>,
    calls: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
}

impl RendezvousEmbedder {
    fn new() -> (Arc<Self>, mpsc::Receiver<Invocation>) {
        let (started, receiver) = mpsc::channel();
        (
            Arc::new(Self {
                started,
                calls: AtomicUsize::new(0),
                active: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
            }),
            receiver,
        )
    }

    fn invoke(&self, text: &str) -> Result<Vector, EmbedderError> {
        assert!(maintenance_admission::callback::in_callback());
        self.calls.fetch_add(1, Ordering::SeqCst);
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        let _guard = ActiveCall(&self.active);
        let (release, wait) = mpsc::channel();
        self.started.send(Invocation { release }).expect("report provider entry");
        wait.recv().expect("test must release provider call");
        if text == "panic" {
            panic!("controlled provider panic");
        }
        if text == "error" {
            return Err(EmbedderError::Failed { message: "controlled".to_owned() });
        }
        if text == "short" {
            return Ok(vec![1.0]);
        }
        if text == "nan" {
            return Ok(vec![f32::NAN, 0.0]);
        }
        Ok(vec![1.0, 0.0])
    }
}

impl Embedder for RendezvousEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("rendezvous", "rev-a", DIMENSION)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        self.invoke(text)
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        let first = texts.first().copied().expect("nonempty test batch");
        let vector = self.invoke(first)?;
        if first == "short-batch" {
            return Ok(vec![vector]);
        }
        Ok(vec![vector; texts.len()])
    }
}

fn entered(receiver: &mpsc::Receiver<Invocation>) -> Invocation {
    receiver.recv_timeout(Duration::from_secs(2)).expect("provider call must start")
}

fn join(dispatcher: &EmbedDispatcher) {
    assert!(
        dispatcher.join_until(Instant::now() + Duration::from_secs(2)),
        "released workers must join"
    );
}

#[test]
fn absent_provider_allocates_no_queue_or_worker() {
    let dispatcher = EmbedDispatcher::new(None, 4, Duration::from_secs(1)).expect("construct");
    let snapshot = dispatcher.snapshot();
    assert_eq!(snapshot.queue_capacity, 0);
    assert_eq!(snapshot.live_workers, 0);
    assert!(dispatcher.accounting().is_none());
    assert!(matches!(dispatcher.submit_text("x".to_owned()), Err(DispatchError::NotConfigured)));
    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn exact_waiting_capacity_and_provider_overlap_for_one_two_and_four_workers() {
    for size in [1, 2, 4] {
        let (provider, entered_calls) = RendezvousEmbedder::new();
        let dispatcher = EmbedDispatcher::new(Some(provider.clone()), size, Duration::from_secs(5))
            .expect("construct");
        assert_eq!(dispatcher.snapshot().live_workers, size);
        assert_eq!(dispatcher.snapshot().queue_capacity, 4 * size);

        let mut running = Vec::new();
        for index in 0..size {
            running
                .push(dispatcher.submit_text(format!("running-{index}")).expect("admit running"));
        }
        let calls: Vec<_> = (0..size).map(|_| entered(&entered_calls)).collect();
        assert_eq!(provider.peak.load(Ordering::SeqCst), size);

        let mut queued = Vec::new();
        for index in 0..4 * size {
            queued.push(dispatcher.submit_text(format!("queued-{index}")).expect("admit queue"));
        }
        assert_eq!(dispatcher.snapshot().queued, 4 * size);
        assert!(matches!(
            dispatcher.submit_text("overflow".to_owned()),
            Err(DispatchError::Saturated)
        ));

        dispatcher.close();
        for reply in running.into_iter().chain(queued) {
            assert!(matches!(reply.wait(), Err(DispatchError::Closing)));
        }
        for call in calls {
            call.release();
        }
        join(&dispatcher);
        assert_eq!(provider.calls.load(Ordering::SeqCst), size);
        assert_eq!(dispatcher.snapshot().live_workers, 0);
    }
}

#[test]
fn queued_deadline_expires_without_invoking_provider() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        EmbedDispatcher::new(Some(provider.clone()), 1, Duration::from_millis(100)).unwrap();
    let running = dispatcher.submit_text("running".to_owned()).unwrap();
    let call = entered(&entered_calls);
    let queued = dispatcher.submit_text("queued".to_owned()).unwrap();
    assert!(matches!(queued.wait(), Err(DispatchError::QueuedExpired)));
    assert!(matches!(running.wait(), Err(DispatchError::StartedTimeout)));
    call.release();
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn queued_request_expiring_during_start_lock_handoff_never_enters_provider() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        EmbedDispatcher::new(Some(provider.clone()), 1, Duration::from_millis(200)).unwrap();
    let first = dispatcher.submit_text("first".to_owned()).unwrap();
    let first_call = entered(&entered_calls);
    let queued = dispatcher.submit_text("queued".to_owned()).unwrap();
    let deadline = queued.deadline();
    let (reached, resume, completed) = queued.pause_before_start_for_test();

    first_call.release();
    reached.recv_timeout(Duration::from_secs(2)).expect("worker captured pre-lock time");
    let (_never_send, elapsed) = mpsc::channel::<()>();
    assert!(
        elapsed
            .recv_timeout(
                deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(20)
            )
            .is_err(),
        "request must expire before the worker can acquire its reply lock"
    );
    resume.send(()).expect("release worker handoff");
    completed.recv_timeout(Duration::from_secs(2)).expect("worker settles start decision");

    let outcome = queued.wait();
    let unexpected = entered_calls.recv_timeout(Duration::from_millis(100)).ok();
    let provider_called = unexpected.is_some();
    if let Some(call) = unexpected {
        call.release();
    }
    dispatcher.close();
    join(&dispatcher);
    drop(first);
    assert!(
        matches!(&outcome, Err(DispatchError::QueuedExpired)),
        "outcome={outcome:?}, provider_called={provider_called}"
    );
    assert!(!provider_called, "expired queued work must never call the provider");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn explicit_queued_cancellation_does_not_invoke_provider_or_renew_deadline() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        EmbedDispatcher::new(Some(provider.clone()), 1, Duration::from_secs(2)).unwrap();
    let running = dispatcher.submit_text("running".to_owned()).unwrap();
    let call = entered(&entered_calls);
    let queued = dispatcher.submit_text("queued".to_owned()).unwrap();
    let deadline = queued.deadline();
    assert!(deadline > Instant::now());
    queued.cancel();
    assert_eq!(queued.deadline(), deadline, "polling/cancellation never resets the request clock");
    assert!(matches!(queued.wait(), Err(DispatchError::Cancelled)));
    call.release();
    assert!(matches!(running.wait(), Ok(EmbedOutput::One(_))));
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn started_timeout_keeps_slot_occupied_then_discards_late_result() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        EmbedDispatcher::new(Some(provider.clone()), 1, Duration::from_millis(150)).unwrap();
    let first = dispatcher.submit_text("first".to_owned()).unwrap();
    let first_call = entered(&entered_calls);
    assert!(matches!(first.wait(), Err(DispatchError::StartedTimeout)));
    assert_eq!(dispatcher.snapshot().active, 1);
    assert_eq!(dispatcher.snapshot().live_workers, 1);

    let second = dispatcher.submit_text("second".to_owned()).unwrap();
    assert_eq!(dispatcher.snapshot().queued, 1);
    assert_eq!(provider.peak.load(Ordering::SeqCst), 1);
    first_call.release();
    entered(&entered_calls).release();
    assert!(matches!(second.wait(), Ok(EmbedOutput::One(_))));
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(dispatcher.snapshot().late_results, 1);
    assert_eq!(provider.peak.load(Ordering::SeqCst), 1);
}

#[test]
fn completion_after_deadline_is_late_even_before_first_wait() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher = EmbedDispatcher::new(Some(provider), 1, Duration::from_millis(100)).unwrap();
    let reply = dispatcher.submit_text("late".to_owned()).unwrap();
    let call = entered(&entered_calls);
    let (_never_send, elapsed) = mpsc::channel::<()>();
    assert!(
        elapsed
            .recv_timeout(
                reply.deadline().saturating_duration_since(Instant::now())
                    + Duration::from_millis(20)
            )
            .is_err(),
        "test must cross the original request deadline without polling the reply"
    );
    call.release();
    let started = Instant::now();
    while dispatcher.snapshot().active != 0 {
        assert!(started.elapsed() < Duration::from_secs(2), "provider completion must settle");
        std::thread::yield_now();
    }
    assert!(matches!(reply.wait(), Err(DispatchError::StartedTimeout)));
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(dispatcher.snapshot().late_results, 1);
}

#[test]
fn batch_uses_one_deadline_instead_of_row_count_times_timeout() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        Arc::new(EmbedDispatcher::new(Some(provider), 1, Duration::from_millis(100)).unwrap());
    let batch = dispatcher.submit_batch(vec!["row".to_owned(); 8]).unwrap();
    let call = entered(&entered_calls);
    let (finished, received) = mpsc::channel();
    std::thread::spawn(move || finished.send(batch.wait()).expect("report batch result"));
    let outcome =
        received.recv_timeout(Duration::from_millis(500)).expect("one fixed batch deadline");
    assert!(matches!(outcome, Err(DispatchError::StartedTimeout)));
    call.release();
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(dispatcher.snapshot().late_results, 1);
}

#[test]
fn batch_row_count_mismatch_is_invalid_output_and_worker_recovers() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher = EmbedDispatcher::new(Some(provider), 1, Duration::from_secs(2)).unwrap();
    let malformed = dispatcher.submit_batch(vec!["short-batch".to_owned(); 3]).unwrap();
    entered(&entered_calls).release();
    assert!(matches!(malformed.wait(), Err(DispatchError::InvalidOutput)));

    let healthy = dispatcher.submit_batch(vec!["healthy".to_owned(); 3]).unwrap();
    entered(&entered_calls).release();
    match healthy.wait() {
        Ok(EmbedOutput::Batch(vectors)) => assert_eq!(vectors.len(), 3),
        other => panic!("expected complete batch result after invalid output, got {other:?}"),
    }
    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn service_keeps_only_the_budget_left_after_queue_wait() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher = EmbedDispatcher::new(Some(provider), 1, Duration::from_millis(600)).unwrap();
    let first = dispatcher.submit_text("first".to_owned()).unwrap();
    let first_call = entered(&entered_calls);
    let second = dispatcher.submit_text("second".to_owned()).unwrap();
    let deadline = second.deadline();
    let (_never_send, elapsed) = mpsc::channel::<()>();
    assert!(elapsed.recv_timeout(Duration::from_millis(350)).is_err());
    first_call.release();
    let second_call = entered(&entered_calls);
    let (finished, received) = mpsc::channel();
    std::thread::spawn(move || finished.send(second.wait()).expect("report queued result"));
    assert!(matches!(
        received.recv_timeout(Duration::from_millis(400)).expect("remaining deadline budget"),
        Err(DispatchError::StartedTimeout)
    ));
    assert!(Instant::now() >= deadline, "service must not receive a renewed request deadline");
    second_call.release();
    assert!(matches!(first.wait(), Ok(EmbedOutput::One(_))));
    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn timely_error_and_panic_transport_leave_fixed_worker_reusable() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher = EmbedDispatcher::new(Some(provider), 1, Duration::from_secs(2)).unwrap();
    let error = dispatcher.submit_text("error".to_owned()).unwrap();
    entered(&entered_calls).release();
    assert!(matches!(error.wait(), Err(DispatchError::Provider(_))));

    let panic = dispatcher.submit_text("panic".to_owned()).unwrap();
    entered(&entered_calls).release();
    match panic.wait() {
        Err(DispatchError::Panic(payload)) => {
            assert!(
                payload.is::<&str>() || payload.is::<String>(),
                "panic payload must be preserved"
            );
        }
        other => panic!("expected transported provider panic, got {other:?}"),
    }

    for invalid in ["short", "nan"] {
        let malformed = dispatcher.submit_text(invalid.to_owned()).unwrap();
        entered(&entered_calls).release();
        assert!(matches!(malformed.wait(), Err(DispatchError::InvalidOutput)));
    }

    let healthy = dispatcher.submit_text("healthy".to_owned()).unwrap();
    entered(&entered_calls).release();
    assert!(matches!(healthy.wait(), Ok(EmbedOutput::One(_))));
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(dispatcher.snapshot().live_workers, 0);
}

#[test]
fn late_panic_is_discarded_and_retained_worker_accounting_survives_front_end_drop() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher = EmbedDispatcher::new(Some(provider), 1, Duration::from_millis(100)).unwrap();
    let accounting = dispatcher.accounting().expect("provider accounting");
    let panic = dispatcher.submit_text("panic".to_owned()).unwrap();
    let call = entered(&entered_calls);
    assert!(matches!(panic.wait(), Err(DispatchError::StartedTimeout)));
    dispatcher.close();
    assert!(!dispatcher.join_until(Instant::now() + Duration::from_millis(20)));
    assert_eq!(accounting.snapshot().live_workers, 1);
    drop(dispatcher);
    assert_eq!(accounting.snapshot().live_workers, 1);
    call.release();
    let started = Instant::now();
    while accounting.snapshot().live_workers != 0 {
        assert!(started.elapsed() < Duration::from_secs(2), "retained worker must exit");
        std::thread::yield_now();
    }
    assert_eq!(accounting.snapshot().late_panics, 1);
}

#[test]
fn worker_drain_uses_one_absolute_budget_across_four_retained_slots() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        Arc::new(EmbedDispatcher::new(Some(provider), 4, Duration::from_secs(2)).unwrap());
    let replies: Vec<_> =
        (0..4).map(|index| dispatcher.submit_text(format!("held-{index}")).unwrap()).collect();
    let calls: Vec<_> = (0..4).map(|_| entered(&entered_calls)).collect();
    dispatcher.close();
    for reply in replies {
        assert!(matches!(reply.wait(), Err(DispatchError::Closing)));
    }

    let (finished, received) = mpsc::channel();
    let draining = Arc::clone(&dispatcher);
    std::thread::spawn(move || {
        finished
            .send(draining.join_until(Instant::now() + Duration::from_millis(100)))
            .expect("report bounded drain");
    });
    assert!(!received.recv_timeout(Duration::from_millis(250)).expect("one shared drain budget"));
    assert_eq!(dispatcher.snapshot().live_workers, 4);
    for call in calls {
        call.release();
    }
    // The first absolute budget is spent. A second join must not wait under
    // a renewed deadline; success is valid only after the workers have exited.
    let started = Instant::now();
    while dispatcher.snapshot().live_workers != 0 {
        assert!(started.elapsed() < Duration::from_secs(2), "released workers must exit");
        std::thread::yield_now();
    }
    join(&dispatcher);
}

#[test]
fn independent_executors_keep_queues_and_workers_separate() {
    let (provider_one, calls_one) = RendezvousEmbedder::new();
    let (provider_two, calls_two) = RendezvousEmbedder::new();
    let one = EmbedDispatcher::new(Some(provider_one), 1, Duration::from_secs(5)).unwrap();
    let two = EmbedDispatcher::new(Some(provider_two), 2, Duration::from_secs(5)).unwrap();
    let one_active = one.submit_text("one".to_owned()).unwrap();
    let one_call = entered(&calls_one);
    let two_active = [
        two.submit_text("two-a".to_owned()).unwrap(),
        two.submit_text("two-b".to_owned()).unwrap(),
    ];
    let two_calls = [entered(&calls_two), entered(&calls_two)];
    assert_eq!(one.snapshot().queue_capacity, 4);
    assert_eq!(two.snapshot().queue_capacity, 8);
    assert_eq!(one.snapshot().active, 1);
    assert_eq!(two.snapshot().active, 2);
    one.close();
    assert!(matches!(one_active.wait(), Err(DispatchError::Closing)));
    assert_eq!(two.snapshot().active, 2, "closing one engine must not cancel another");
    two.close();
    for reply in two_active {
        assert!(matches!(reply.wait(), Err(DispatchError::Closing)));
    }
    one_call.release();
    for call in two_calls {
        call.release();
    }
    join(&one);
    join(&two);
}

#[test]
fn projection_batch_uses_one_deadline_instead_of_row_count_times_timeout() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        Arc::new(EmbedDispatcher::new(Some(provider), 1, Duration::from_millis(100)).unwrap());
    let batch = dispatcher.submit_projection_batch(vec!["row".to_owned(); 8]).unwrap();
    let call = entered(&entered_calls);
    let (finished, received) = mpsc::channel();
    std::thread::spawn(move || finished.send(batch.wait()).expect("report batch result"));
    let outcome =
        received.recv_timeout(Duration::from_millis(500)).expect("one fixed batch deadline");
    assert!(matches!(outcome, Err(DispatchError::StartedTimeout)));
    call.release();
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(dispatcher.snapshot().late_results, 1);
}

#[test]
fn projection_batch_row_count_mismatch_is_invalid_output_and_worker_recovers() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher = EmbedDispatcher::new(Some(provider), 1, Duration::from_secs(2)).unwrap();
    let malformed = dispatcher.submit_projection_batch(vec!["short-batch".to_owned(); 3]).unwrap();
    entered(&entered_calls).release();
    assert!(matches!(malformed.wait(), Err(DispatchError::InvalidOutput)));

    let healthy = dispatcher.submit_projection_batch(vec!["healthy".to_owned(); 3]).unwrap();
    entered(&entered_calls).release();
    match healthy.wait() {
        Ok(EmbedOutput::Projection(vectors)) => assert_eq!(vectors.len(), 3),
        other => panic!("expected complete batch result after invalid output, got {other:?}"),
    }
    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn projection_explicit_queued_cancellation_does_not_invoke_provider_or_renew_deadline() {
    let (provider, entered_calls) = RendezvousEmbedder::new();
    let dispatcher =
        EmbedDispatcher::new(Some(provider.clone()), 1, Duration::from_secs(2)).unwrap();
    let running = dispatcher.submit_projection("running".to_owned()).unwrap();
    let call = entered(&entered_calls);
    let queued = dispatcher.submit_projection("queued".to_owned()).unwrap();
    let deadline = queued.deadline();
    assert!(deadline > Instant::now());
    queued.cancel();
    assert_eq!(queued.deadline(), deadline, "polling/cancellation never resets the request clock");
    assert!(matches!(queued.wait(), Err(DispatchError::Cancelled)));
    call.release();
    assert!(matches!(running.wait(), Ok(EmbedOutput::Projection(_))));
    dispatcher.close();
    join(&dispatcher);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

struct LabeledInvocation {
    label: String,
    release: mpsc::Sender<()>,
}

impl LabeledInvocation {
    fn release(self) {
        self.release.send(()).expect("release labeled provider call");
    }
}

struct LabeledRendezvousEmbedder {
    started: mpsc::Sender<LabeledInvocation>,
}

impl LabeledRendezvousEmbedder {
    fn new() -> (Arc<Self>, mpsc::Receiver<LabeledInvocation>) {
        let (started, receiver) = mpsc::channel();
        (Arc::new(Self { started }), receiver)
    }

    fn invoke(&self, text: &str) -> Result<Vector, EmbedderError> {
        let (release, wait) = mpsc::channel();
        self.started
            .send(LabeledInvocation { label: text.to_owned(), release })
            .expect("report labeled provider entry");
        wait.recv().expect("release labeled provider call");
        Ok(vec![1.0, 0.0])
    }
}

impl Embedder for LabeledRendezvousEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("labeled-rendezvous", "rev-a", DIMENSION)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        self.invoke(text)
    }

    fn embed_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
        let first = texts.first().copied().expect("nonempty batch");
        let v = self.invoke(first)?;
        Ok(vec![v; texts.len()])
    }
}

fn recv_labeled(rx: &mpsc::Receiver<LabeledInvocation>) -> LabeledInvocation {
    rx.recv_timeout(Duration::from_secs(2)).expect("labeled provider call must start")
}

#[test]
fn priority_fg_drains_foreground_ahead_of_projection_and_caps_active_proj() {
    let (provider, started) = LabeledRendezvousEmbedder::new();
    let pacing = CpuDispatchPacing {
        priority_fg: true,
        yield_proj_to_fg: true,
        max_active_proj: 1,
        max_consecutive_fg: 4,
        proj_queue_capacity: 4,
    };
    let dispatcher =
        EmbedDispatcher::new_with_pacing(Some(provider), 2, Duration::from_secs(5), pacing)
            .expect("construct paced dispatcher");

    // Occupy 1 projection slot; a second projection must wait because max_active_proj == 1.
    let p1 = dispatcher.submit_projection("proj-1".to_owned()).unwrap();
    let c_p1 = recv_labeled(&started);
    assert_eq!(c_p1.label, "proj-1");
    assert_eq!(dispatcher.active_lane_counts_for_test(), (0, 1, 1));

    let p2 = dispatcher.submit_projection("proj-2".to_owned()).unwrap();
    // Second projection must NOT start while proj-1 is active (max_active_proj == 1).
    assert!(
        started.recv_timeout(Duration::from_millis(80)).is_err(),
        "max_active_proj=1 must keep proj-2 queued while proj-1 is active"
    );
    assert_eq!(dispatcher.snapshot().queued, 1);

    // Foreground request immediately takes the second worker slot!
    let fg1 = dispatcher.submit_text("fg-1".to_owned()).unwrap();
    let c_fg1 = recv_labeled(&started);
    assert_eq!(c_fg1.label, "fg-1");
    assert_eq!(dispatcher.active_lane_counts_for_test(), (1, 1, 2));
    assert!(dispatcher.has_foreground_pending());

    // Queue another foreground request while both workers are busy; releasing proj-1
    // must dispatch fg-2 ahead of queued proj-2.
    let fg2 = dispatcher.submit_text("fg-2".to_owned()).unwrap();
    assert_eq!(dispatcher.snapshot().queued, 2);
    c_p1.release();
    let c_fg2 = recv_labeled(&started);
    assert_eq!(c_fg2.label, "fg-2", "waiting_fg must dispatch ahead of waiting_proj");
    assert_eq!(dispatcher.active_lane_counts_for_test(), (2, 0, 2));

    c_fg1.release();
    c_fg2.release();
    let c_p2 = recv_labeled(&started);
    assert_eq!(c_p2.label, "proj-2");
    c_p2.release();

    assert!(matches!(p1.wait(), Ok(EmbedOutput::Projection(_))));
    assert!(matches!(fg1.wait(), Ok(EmbedOutput::One(_))));
    assert!(matches!(fg2.wait(), Ok(EmbedOutput::One(_))));
    assert!(matches!(p2.wait(), Ok(EmbedOutput::Projection(_))));
    assert_eq!(dispatcher.active_lane_counts_for_test(), (0, 0, 0));
    assert!(!dispatcher.has_foreground_pending());

    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn priority_fg_reserves_proj_queue_capacity_under_foreground_saturation() {
    let (provider, started) = LabeledRendezvousEmbedder::new();
    let pacing = CpuDispatchPacing {
        priority_fg: true,
        yield_proj_to_fg: true,
        max_active_proj: 1,
        max_consecutive_fg: 2,
        proj_queue_capacity: 2,
    };
    let dispatcher =
        EmbedDispatcher::new_with_pacing(Some(provider), 1, Duration::from_secs(5), pacing)
            .expect("construct paced dispatcher");

    // Occupy the sole worker with fg-active.
    let fg_active = dispatcher.submit_text("fg-active".to_owned()).unwrap();
    let c_active = recv_labeled(&started);
    assert_eq!(c_active.label, "fg-active");

    // Completely saturate waiting_fg (queue_capacity = 4 * 1 = 4).
    let mut fg_queued = Vec::new();
    for i in 0..4 {
        fg_queued.push(dispatcher.submit_text(format!("fg-q-{i}")).unwrap());
    }
    assert!(matches!(
        dispatcher.submit_text("fg-overflow".to_owned()),
        Err(DispatchError::Saturated)
    ));

    // Even at 100% foreground queue saturation, projection admission succeeds via reserved proj_queue_capacity!
    let proj1 = dispatcher.submit_projection("proj-reserved-1".to_owned()).unwrap();
    let proj2 = dispatcher.submit_projection("proj-reserved-2".to_owned()).unwrap();
    assert!(matches!(
        dispatcher.submit_projection("proj-overflow".to_owned()),
        Err(DispatchError::Saturated)
    ));
    assert_eq!(dispatcher.snapshot().queued, 6, "DispatchSnapshot.queued sums fg + proj queues");

    // Drain: after <= max_consecutive_fg (2) foreground dispatches, proj-reserved-1 MUST start!
    c_active.release();
    let mut order = Vec::new();
    for _ in 0..6 {
        let inv = recv_labeled(&started);
        order.push(inv.label.clone());
        inv.release();
    }
    let proj1_pos = order.iter().position(|l| l == "proj-reserved-1").expect("proj-1 ran");
    assert!(
        proj1_pos <= 2,
        "reserved projection must start within <= max_consecutive_fg (2) fg dispatches, order={order:?}"
    );

    assert!(matches!(fg_active.wait(), Ok(EmbedOutput::One(_))));
    for r in fg_queued {
        assert!(matches!(r.wait(), Ok(EmbedOutput::One(_))));
    }
    assert!(matches!(proj1.wait(), Ok(EmbedOutput::Projection(_))));
    assert!(matches!(proj2.wait(), Ok(EmbedOutput::Projection(_))));

    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn priority_fg_anti_starvation_caps_consecutive_fg_at_three() {
    let (provider, started) = LabeledRendezvousEmbedder::new();
    let pacing = CpuDispatchPacing {
        priority_fg: true,
        yield_proj_to_fg: true,
        max_active_proj: 1,
        max_consecutive_fg: 3,
        proj_queue_capacity: 4,
    };
    let dispatcher =
        EmbedDispatcher::new_with_pacing(Some(provider), 1, Duration::from_secs(5), pacing)
            .expect("construct paced dispatcher");

    // Hold worker busy with initial fg.
    let fg0 = dispatcher.submit_text("fg-0".to_owned()).unwrap();
    let c0 = recv_labeled(&started);

    // Enqueue 4 foreground + 1 projection while worker is busy.
    let fg1 = dispatcher.submit_text("fg-1".to_owned()).unwrap();
    let fg2 = dispatcher.submit_text("fg-2".to_owned()).unwrap();
    let fg3 = dispatcher.submit_text("fg-3".to_owned()).unwrap();
    let fg4 = dispatcher.submit_text("fg-4".to_owned()).unwrap();
    let proj = dispatcher.submit_projection("proj-starved".to_owned()).unwrap();

    c0.release();
    let mut order = Vec::new();
    for _ in 0..5 {
        let inv = recv_labeled(&started);
        order.push(inv.label.clone());
        inv.release();
    }
    // Exactly 3 consecutive fg (fg-1, fg-2, fg-3), then proj-starved, then fg-4!
    assert_eq!(order, vec!["fg-1", "fg-2", "fg-3", "proj-starved", "fg-4"]);

    for r in [fg0, fg1, fg2, fg3, fg4] {
        assert!(matches!(r.wait(), Ok(EmbedOutput::One(_))));
    }
    assert!(matches!(proj.wait(), Ok(EmbedOutput::Projection(_))));
    assert_eq!(dispatcher.active_lane_counts_for_test(), (0, 0, 0));

    dispatcher.close();
    join(&dispatcher);
}

#[test]
fn priority_fg_expired_requests_and_stop_and_wait_for_foreground_idle() {
    let (provider, started) = LabeledRendezvousEmbedder::new();
    let pacing = CpuDispatchPacing {
        priority_fg: true,
        yield_proj_to_fg: true,
        max_active_proj: 1,
        max_consecutive_fg: 2,
        proj_queue_capacity: 4,
    };
    let dispatcher = Arc::new(
        EmbedDispatcher::new_with_pacing(Some(provider), 1, Duration::from_millis(120), pacing)
            .expect("construct paced dispatcher"),
    );

    let fg0 = dispatcher.submit_text("fg-0".to_owned()).unwrap();
    let c0 = recv_labeled(&started);

    // wait_for_foreground_idle wakes early when should_stop() turns true.
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);
    let disp_clone = Arc::clone(&dispatcher);
    let t_wait = Instant::now();
    let waiter = std::thread::spawn(move || {
        disp_clone
            .wait_for_foreground_idle(Duration::from_secs(2), || stop_clone.load(Ordering::SeqCst))
    });
    std::thread::sleep(Duration::from_millis(20));
    stop_flag.store(true, Ordering::SeqCst);
    assert!(!waiter.join().unwrap(), "wait_for_foreground_idle must return false on should_stop");
    assert!(t_wait.elapsed() < Duration::from_millis(500));

    // Queue an expired fg and an expired proj; after timeout, both must expire cleanly without leaking active counts.
    let exp_fg = dispatcher.submit_text("fg-exp".to_owned()).unwrap();
    let exp_proj = dispatcher.submit_projection("proj-exp".to_owned()).unwrap();
    std::thread::sleep(Duration::from_millis(160));
    assert!(matches!(exp_fg.wait(), Err(DispatchError::QueuedExpired)));
    assert!(matches!(exp_proj.wait(), Err(DispatchError::QueuedExpired)));
    c0.release();
    assert!(matches!(fg0.wait(), Err(DispatchError::StartedTimeout)));

    // Wait for worker to drain expired items and return to idle.
    let settle = Instant::now();
    while dispatcher.snapshot().active != 0 || dispatcher.snapshot().queued != 0 {
        assert!(settle.elapsed() < Duration::from_secs(2));
        std::thread::yield_now();
    }
    assert_eq!(dispatcher.active_lane_counts_for_test(), (0, 0, 0));

    // Stop drains waiting_fg and waiting_proj cleanly with Closing.
    dispatcher.set_timeout_ms_for_test(5_000);
    let live = dispatcher.submit_text("fg-live".to_owned()).unwrap();
    let c_live = recv_labeled(&started);
    let q_fg = dispatcher.submit_text("fg-q".to_owned()).unwrap();
    let q_proj = dispatcher.submit_projection("proj-q".to_owned()).unwrap();
    assert_eq!(dispatcher.snapshot().queued, 2);
    dispatcher.close();
    assert!(matches!(live.wait(), Err(DispatchError::Closing)));
    assert!(matches!(q_fg.wait(), Err(DispatchError::Closing)));
    assert!(matches!(q_proj.wait(), Err(DispatchError::Closing)));
    c_live.release();
    join(&dispatcher);
    assert_eq!(dispatcher.active_lane_counts_for_test(), (0, 0, 0));
}
