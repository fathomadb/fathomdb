//! Store registry: names to files, the per-store lifecycle state machine
//! (`closed → opening → ready → draining → closed`), open epochs, the idle
//! clock, the open-store limit and the apply-on-open list (design §4, §5).
//!
//! One `std::sync::Mutex` guards state transitions only. It is never held
//! across an `.await` or an engine call: opens and drains run on spawned
//! tasks and blocking threads, and report back under the mutex.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use fathomdb_sdk::{
    read, Engine, OpenOptions, ScopePolicy, SyncMode, VectorRetentionMode, WalReplicationMode,
};
use tokio::sync::{watch, Notify, OwnedSemaphorePermit, Semaphore};

use crate::config::{
    canonical_scope_key, same_canonical_target_path, validate_hosted_policy, Config,
    HostedStorePolicy,
};
use crate::error::{Busy, BusyReason, ToolError};
use crate::hooks::Hooks;
use crate::names::{validate_store_name, NameError};

/// Resolved runtime policy for one store slot (managed or hosted).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct StorePolicy {
    pub(crate) allow_writes: bool,
    pub(crate) scope: ScopePolicy,
    pub(crate) scope_key: String,
    pub(crate) allowed_kinds: Option<BTreeSet<String>>,
    pub(crate) allowed_node_kinds: Option<BTreeSet<String>>,
    pub(crate) allowed_edge_kinds: Option<BTreeSet<String>>,
    pub(crate) allowed_collections: Option<BTreeSet<String>>,
}

impl StorePolicy {
    fn from_parts(
        allow_writes: bool,
        scope: ScopePolicy,
        allowed_kinds: Option<Vec<String>>,
        allowed_node_kinds: Option<Vec<String>>,
        allowed_edge_kinds: Option<Vec<String>>,
        allowed_collections: Option<Vec<String>>,
    ) -> Self {
        let scope_key = canonical_scope_key(Some(&scope));
        Self {
            allow_writes,
            scope,
            scope_key,
            allowed_kinds: allowed_kinds.map(|v| v.into_iter().collect()),
            allowed_node_kinds: allowed_node_kinds.map(|v| v.into_iter().collect()),
            allowed_edge_kinds: allowed_edge_kinds.map(|v| v.into_iter().collect()),
            allowed_collections: allowed_collections.map(|v| v.into_iter().collect()),
        }
    }

    pub(crate) fn check_node_kind(&self, kind: &str) -> Result<(), ToolError> {
        if let Some(allowed) = &self.allowed_kinds {
            if !allowed.contains(kind) {
                return Err(ToolError::kind_not_allowed());
            }
        }
        if let Some(allowed) = &self.allowed_node_kinds {
            if !allowed.contains(kind) {
                return Err(ToolError::kind_not_allowed());
            }
        }
        Ok(())
    }

    pub(crate) fn check_edge_kind(&self, kind: &str) -> Result<(), ToolError> {
        if let Some(allowed) = &self.allowed_kinds {
            if !allowed.contains(kind) {
                return Err(ToolError::kind_not_allowed());
            }
        }
        if let Some(allowed) = &self.allowed_edge_kinds {
            if !allowed.contains(kind) {
                return Err(ToolError::kind_not_allowed());
            }
        }
        Ok(())
    }

    pub(crate) fn check_collection(&self, collection: &str) -> Result<(), ToolError> {
        if let Some(allowed) = &self.allowed_collections {
            if !allowed.contains(collection) {
                return Err(ToolError::kind_not_allowed());
            }
        }
        Ok(())
    }
}

/// Store lifecycle phase.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Phase {
    Closed,
    Opening,
    Reopening,
    Ready,
    Draining,
}

impl Phase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Opening => "opening",
            Self::Reopening => "reopening",
            Self::Ready => "ready",
            Self::Draining => "draining",
        }
    }
}

/// Facts captured by the apply-on-open list for one open epoch.
#[derive(Debug)]
pub(crate) struct OpenInfo {
    /// A telemetry sink was enabled for this epoch.
    pub(crate) telemetry: bool,
    /// The engine's dense runtime is usable (`embedding_readiness`).
    pub(crate) embedder_usable: bool,
    /// The engine belongs to an embedding host (MR-004).
    pub(crate) hosted: bool,
}

/// Fires when the client cancels the call (`notifications/cancelled`).
#[derive(Clone)]
pub(crate) struct Cancel(watch::Receiver<bool>);

impl Cancel {
    pub(crate) fn new(cancelled: watch::Receiver<bool>) -> Self {
        Self(cancelled)
    }

    /// Resolves once the call is cancelled; never, if it is not.
    pub(crate) async fn cancelled(&mut self) {
        if self.0.wait_for(|cancelled| *cancelled).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// What a call brings to admission.
pub(crate) struct Admission<'a> {
    /// The call deadline; `None` (internal callers only) never waits.
    pub(crate) wait_until: Option<Instant>,
    /// Progress notifications while the call waits.
    pub(crate) progress: Option<&'a ProgressFn>,
    /// The client's cancel; a waiting call leaves the queue on it.
    pub(crate) cancel: Option<&'a Cancel>,
}

/// Progress callback for a call that waits on an open, waits for an
/// admission permit or runs: the message; the edge numbers them.
pub(crate) type ProgressFn = Arc<dyn Fn(String) + Send + Sync>;

enum Source {
    Managed {
        path: PathBuf,
        create: bool,
        sync_mode: SyncMode,
        wal_replication_mode: WalReplicationMode,
        vector_retention: Option<VectorRetentionMode>,
    },
    Hosted,
}

struct Slot {
    source: Source,
    policy: Arc<StorePolicy>,
    phase: Phase,
    epoch: u64,
    attempt: u64,
    engine: Option<Arc<Engine>>,
    info: Option<Arc<OpenInfo>>,
    load: Arc<Load>,
    last_used: LastUsed,
    last_error: Option<ToolError>,
    changed: watch::Sender<u64>,
}

impl Slot {
    fn new(source: Source, policy: StorePolicy, cap: usize) -> Self {
        Self {
            source,
            policy: Arc::new(policy),
            phase: Phase::Closed,
            epoch: 0,
            attempt: 0,
            engine: None,
            info: None,
            load: Arc::new(Load::new(cap)),
            last_used: LastUsed::default(),
            last_error: None,
            changed: watch::channel(0).0,
        }
    }

    fn managed(&self) -> bool {
        matches!(self.source, Source::Managed { .. })
    }

    fn bump(&self) {
        self.changed.send_modify(|version| *version += 1);
    }

    fn readiness(&self) -> &'static str {
        match (self.phase, &self.last_error) {
            (Phase::Closed, Some(_)) => "failed",
            (phase, _) => phase.as_str(),
        }
    }
}

/// Admission state of one store. Kept across reopens, so waiters and
/// per-store write serialization survive a drain.
struct Load {
    cap: usize,
    /// `admission_cap` permits, handed out in request order.
    permits: Arc<Semaphore>,
    /// Calls waiting for a permit.
    queued: AtomicUsize,
    /// Abandoned calls whose engine work still holds a permit.
    abandoned: AtomicUsize,
    /// Active blocking SDK closures currently executing on blocking threads.
    active_blocking: AtomicUsize,
    /// Serializes mutating calls (`actuate`, `put_latest_state`) per canonical store (`AC32-MCP-SAFETY-01`).
    write_lock: Arc<tokio::sync::Mutex<()>>,
    /// Fires when the last permit and blocking closure return.
    idle: Notify,
}

impl Load {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            permits: Arc::new(Semaphore::new(cap)),
            queued: AtomicUsize::new(0),
            abandoned: AtomicUsize::new(0),
            active_blocking: AtomicUsize::new(0),
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
            idle: Notify::new(),
        }
    }

    /// Permits held. A call counts from the moment it holds a permit, before
    /// its guard exists, so idle expiry and drains never miss it.
    fn in_flight(&self) -> usize {
        self.cap - self.permits.available_permits()
    }

    fn is_idle(&self) -> bool {
        self.in_flight() == 0 && self.active_blocking.load(Ordering::SeqCst) == 0
    }

    /// Calls holding or waiting for a permit or running on a blocking thread.
    fn busy_calls(&self) -> usize {
        self.in_flight()
            + self.queued.load(Ordering::SeqCst)
            + self.active_blocking.load(Ordering::SeqCst)
    }

    fn busy(&self, reason: BusyReason) -> Busy {
        let abandoned = self.abandoned.load(Ordering::SeqCst);
        Busy {
            reason,
            in_flight: self.in_flight(),
            queued: self.queued.load(Ordering::SeqCst),
            abandoned,
            // Abandoned work has no known end, so a store whose every permit
            // it holds cannot say when it frees up.
            stuck: abandoned >= self.cap,
        }
    }
}

/// An admission permit. Dropping it returns the permit and wakes drains
/// waiting for the store to go idle.
struct Permit {
    permit: Option<OwnedSemaphorePermit>,
    load: Arc<Load>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        drop(self.permit.take());
        if self.load.is_idle() {
            self.load.idle.notify_waiters();
        }
    }
}

/// RAII guard for one active `spawn_blocking` SDK closure (`AC32-MCP-SAFETY-06`).
pub(crate) struct BlockingGuard {
    load: Arc<Load>,
}

impl Drop for BlockingGuard {
    fn drop(&mut self) {
        self.load.active_blocking.fetch_sub(1, Ordering::SeqCst);
        if self.load.is_idle() {
            self.load.idle.notify_waiters();
        }
    }
}

/// One call counted in `queued`. Dropping it, on every exit from the wait
/// (permit, timeout, cancel, phase change, panic), uncounts it.
struct QueueTicket<'a>(&'a Load);

impl<'a> QueueTicket<'a> {
    /// Join the line, bounded by `limit`; the test and the increment are
    /// one atomic step, so concurrent arrivals cannot overfill it.
    fn join(load: &'a Load, limit: usize) -> Option<Self> {
        load.queued
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |queued| {
                (queued < limit).then_some(queued + 1)
            })
            .ok()?;
        Some(Self(load))
    }
}

impl Drop for QueueTicket<'_> {
    fn drop(&mut self) {
        self.0.queued.fetch_sub(1, Ordering::SeqCst);
    }
}

/// When a store last admitted or finished a call. Shared with its guards,
/// which stamp it on release without taking the registry mutex.
#[derive(Clone)]
struct LastUsed(Arc<Mutex<Instant>>);

impl Default for LastUsed {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }
}

impl LastUsed {
    fn touch(&self) {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner()) = Instant::now();
    }

    fn get(&self) -> Instant {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

#[derive(Default)]
struct Inner {
    slots: BTreeMap<String, Slot>,
    shutting_down: bool,
}

/// One row of `list_stores`.
pub(crate) struct Listing {
    pub(crate) name: String,
    pub(crate) open: bool,
    pub(crate) readiness: &'static str,
}

/// An admitted call on a ready store. Holding it keeps the store from going
/// idle or draining; dropping it releases the admission slot without taking
/// the registry mutex.
pub(crate) struct StoreGuard {
    pub(crate) name: String,
    pub(crate) epoch: u64,
    pub(crate) engine: Arc<Engine>,
    pub(crate) info: Arc<OpenInfo>,
    pub(crate) policy: Arc<StorePolicy>,
    last_used: LastUsed,
    /// When the permit was acquired.
    started: Instant,
    run: Arc<AtomicU8>,
    permit: Permit,
    #[cfg(feature = "test-seams")]
    pub(crate) pre_enqueue: Option<crate::seams::PreEnqueueLease>,
}

impl Drop for StoreGuard {
    fn drop(&mut self) {
        // Stamp before releasing the slot, so the idle clock never sees a
        // finished call as idle since its start (FIX-1 CR-5).
        self.last_used.touch();
        let load = &self.permit.load;
        if self.run.compare_exchange(RUNNING, DONE, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            load.abandoned.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

const RUNNING: u8 = 0;
const DONE: u8 = 1;
const ABANDONED: u8 = 2;

impl StoreGuard {
    /// When the call got its admission permit.
    pub(crate) fn admitted_at(&self) -> Instant {
        self.started
    }

    /// A handle that marks this call abandoned after the guard has moved
    /// into the blocking closure.
    pub(crate) fn abandoner(&self) -> Abandoner {
        Abandoner { run: self.run.clone(), load: self.permit.load.clone() }
    }

    /// Enter the blocking SDK drain fence for this call (`AC32-MCP-SAFETY-06`).
    pub(crate) fn enter_blocking(&self) -> BlockingGuard {
        self.permit.load.active_blocking.fetch_add(1, Ordering::SeqCst);
        BlockingGuard { load: self.permit.load.clone() }
    }
}

/// Marks a running call abandoned: its permit stays held until its thread
/// returns, and it is counted in `abandoned`.
pub(crate) struct Abandoner {
    run: Arc<AtomicU8>,
    load: Arc<Load>,
}

impl Abandoner {
    /// Returns false when the call had already finished.
    pub(crate) fn abandon(&self) -> bool {
        // Counted before the flag flips, so the guard's decrement can never
        // run first and wrap the counter.
        self.load.abandoned.fetch_add(1, Ordering::SeqCst);
        if self.run.compare_exchange(RUNNING, ABANDONED, Ordering::SeqCst, Ordering::SeqCst).is_ok()
        {
            return true;
        }
        self.load.abandoned.fetch_sub(1, Ordering::SeqCst);
        false
    }

    /// The store's load as a busy object with `reason`.
    pub(crate) fn busy(&self, reason: BusyReason) -> Busy {
        self.load.busy(reason)
    }
}

/// What `acquire` does after one look at the slot under the mutex.
enum Next {
    Admit { load: Arc<Load>, epoch: u64, changed: watch::Receiver<u64> },
    Wait(watch::Receiver<u64>, Phase),
}

/// How a wait for a permit ended.
enum Waited {
    Permit(OwnedSemaphorePermit),
    Expired,
    Moved,
    Cancelled,
}

/// Why a host engine could not be registered.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum RegisterError {
    BadName,
    Duplicate,
    PolicyConflict(String),
}

pub(crate) struct Registry {
    config: Arc<Config>,
    hooks: Hooks,
    inner: Mutex<Inner>,
    me: Weak<Registry>,
}

/// How long shutdown waits beyond the call deadline for stores to drain. A
/// started call may run longer (up to the run limit), and a stuck one
/// forever; neither may hold the process open.
const SHUTDOWN_MARGIN: Duration = Duration::from_secs(5);

impl Registry {
    pub(crate) fn new(config: Arc<Config>, hooks: Hooks) -> Arc<Registry> {
        Arc::new_cyclic(|me| Registry {
            config,
            hooks,
            inner: Mutex::new(Inner::default()),
            me: me.clone(),
        })
    }

    fn cap(&self) -> usize {
        self.config.admission_cap as usize
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn this(&self) -> Arc<Registry> {
        self.me.upgrade().expect("registry is alive while its methods run")
    }

    /// Register a host-owned engine under `name` (MR-004, `SC-10`). The registry
    /// validates `policy` against `engine.config().scope_policy` and configured
    /// `stores[name]` before touching `engine`. The registry never opens, drains
    /// or closes hosted engines.
    pub(crate) fn register_hosted_with_policy(
        &self,
        name: &str,
        engine: Arc<Engine>,
        policy: HostedStorePolicy,
    ) -> Result<(), RegisterError> {
        validate_store_name(name).map_err(|_| RegisterError::BadName)?;
        if self.config.stores.contains_key(name) {
            return Err(RegisterError::PolicyConflict(format!(
                "store {name:?} collides with configured filesystem stores[{name:?}]"
            )));
        }
        // SC-05: auto-discovered `roots` are strictly read-only and cannot be paired
        // with any write-enabled store (top-level, per-store, or hosted).
        if policy.allow_writes && !self.config.roots.is_empty() {
            return Err(RegisterError::PolicyConflict(format!(
                "hosted.{name}: allow_writes: true cannot be paired with auto-discovered roots; \
                 roots are strictly read-only (SC-05)"
            )));
        }
        let validated_scope = validate_hosted_policy(
            name,
            &policy,
            &engine.config().scope_policy,
            engine.config().sync_mode.unwrap_or_default(),
            engine.config().wal_replication_mode.unwrap_or_default(),
            engine.vector_retention(),
            engine.is_readonly(),
        )
        .map_err(RegisterError::PolicyConflict)?;
        // SC-11: telemetry_dir is forbidden whenever a hosted store is read-only
        // (`allow_writes: false` or `Engine::open_readonly`).
        if self.config.telemetry_dir.is_some() && (!policy.allow_writes || engine.is_readonly()) {
            return Err(RegisterError::PolicyConflict(format!(
                "hosted.{name}: telemetry_dir cannot be enabled for a read-only hosted store \
                 (allow_writes: false or Engine::open_readonly; SC-11)"
            )));
        }
        let store_policy = StorePolicy::from_parts(
            policy.allow_writes,
            validated_scope,
            policy.allowed_kinds,
            policy.allowed_node_kinds,
            policy.allowed_edge_kinds,
            policy.allowed_collections,
        );
        // Reserve the name before touching the engine, so a rejected
        // duplicate never re-runs apply-on-open (which would restart the
        // engine's telemetry sequence). The list itself runs outside the
        // mutex because it does file I/O.
        {
            let mut inner = self.lock();
            if inner.slots.contains_key(name) {
                return Err(RegisterError::Duplicate);
            }
            let mut slot = Slot::new(Source::Hosted, store_policy, self.cap());
            slot.phase = Phase::Opening;
            inner.slots.insert(name.to_string(), slot);
        }
        let info = apply_on_open(&engine, name, 1, &self.config, true);
        let mut inner = self.lock();
        let slot = inner.slots.get_mut(name).expect("reserved above");
        slot.phase = Phase::Ready;
        slot.epoch = 1;
        slot.attempt = 1;
        slot.engine = Some(engine);
        slot.info = Some(Arc::new(info));
        slot.bump();
        Ok(())
    }

    /// Whether any configured or hosted store enables writes.
    pub(crate) fn writes_enabled(&self) -> bool {
        if self.config.any_writes_enabled() {
            return true;
        }
        self.lock().slots.values().any(|slot| slot.policy.allow_writes)
    }

    /// Return the resolved policy for `name` without opening the store.
    pub(crate) fn store_policy(&self, name: &str) -> Result<Arc<StorePolicy>, ToolError> {
        self.ensure_slot(name)?;
        let inner = self.lock();
        let slot = inner.slots.get(name).expect("slot exists after ensure_slot");
        Ok(slot.policy.clone())
    }

    /// Return the per-store write-serialization mutex without opening the store.
    pub(crate) fn write_lock(&self, name: &str) -> Result<Arc<tokio::sync::Mutex<()>>, ToolError> {
        self.ensure_slot(name)?;
        let inner = self.lock();
        let slot = inner.slots.get(name).expect("slot exists after ensure_slot");
        Ok(slot.load.write_lock.clone())
    }

    /// Validate that `name` is addressable, creating its slot on first use.
    /// The grammar is checked before any filesystem access (MR-005.3).
    pub(crate) fn ensure_slot(&self, name: &str) -> Result<(), ToolError> {
        if validate_store_name(name).is_err() {
            return Err(ToolError::bad_store_name(name));
        }
        if self.config.stores.contains_key(name) {
            if self.lock().slots.contains_key(name) {
                return Ok(());
            }
        } else {
            let existing_managed_path = {
                let inner = self.lock();
                match inner.slots.get(name) {
                    Some(slot) => match &slot.source {
                        Source::Hosted => return Ok(()),
                        Source::Managed { path, .. } => Some(path.clone()),
                    },
                    None => None,
                }
            };
            if let Some(cached_path) = existing_managed_path {
                // Re-resolve root-discovered slots outside the registry mutex so
                // earlier-root shadowing (including SC-06 conflicts), cross-root
                // moves, and live symlink replacements cannot serve a stale slot
                // even while `Phase::Ready` with `idle_timeout_secs == 0`.
                match self.config.resolve(name) {
                    Ok(resolution)
                        if same_canonical_target_path(&resolution.path, &cached_path) =>
                    {
                        return Ok(());
                    }
                    Ok(resolution) => {
                        let mut inner = self.lock();
                        if let Some(slot) = inner.slots.get_mut(name) {
                            if let Source::Managed {
                                path,
                                create,
                                sync_mode,
                                wal_replication_mode,
                                vector_retention,
                            } = &mut slot.source
                            {
                                *path = resolution.path;
                                *create = resolution.create;
                                *sync_mode = resolution.sync_mode;
                                *wal_replication_mode = resolution.wal_replication_mode;
                                *vector_retention = resolution.vector_retention;
                            }
                            slot.last_error = None;
                            if slot.phase == Phase::Ready {
                                self.start_drain_locked(&mut inner, name);
                            }
                        }
                        return Ok(());
                    }
                    Err(NameError::BadName) => return Err(ToolError::bad_store_name(name)),
                    Err(NameError::Unknown) => {
                        let mut inner = self.lock();
                        if let Some(slot) = inner.slots.get(name) {
                            if slot.phase == Phase::Ready {
                                self.start_drain_locked(&mut inner, name);
                            }
                        }
                        drop(inner);
                        return Err(ToolError::unknown_store(name, self.candidates(name)));
                    }
                }
            }
        }
        match self.config.resolve(name) {
            Ok(resolution) => {
                let mut inner = self.lock();
                let cap = self.cap();
                inner.slots.entry(name.to_string()).or_insert_with(|| {
                    let policy = StorePolicy::from_parts(
                        resolution.allow_writes,
                        resolution.scope.unwrap_or_default(),
                        resolution.allowed_kinds,
                        resolution.allowed_node_kinds,
                        resolution.allowed_edge_kinds,
                        resolution.allowed_collections,
                    );
                    Slot::new(
                        Source::Managed {
                            path: resolution.path,
                            create: resolution.create,
                            sync_mode: resolution.sync_mode,
                            wal_replication_mode: resolution.wal_replication_mode,
                            vector_retention: resolution.vector_retention,
                        },
                        policy,
                        cap,
                    )
                });
                Ok(())
            }
            Err(NameError::BadName) => Err(ToolError::bad_store_name(name)),
            Err(NameError::Unknown) => Err(ToolError::unknown_store(name, self.candidates(name))),
        }
    }

    fn all_names(&self) -> BTreeSet<String> {
        let mut names: BTreeSet<String> = self.config.addressable_names().into_iter().collect();
        let inner = self.lock();
        names.extend(
            inner.slots.iter().filter(|(_, slot)| !slot.managed()).map(|(name, _)| name.clone()),
        );
        names
    }

    fn candidates(&self, name: &str) -> Vec<String> {
        let mut scored: Vec<(usize, String)> = self
            .all_names()
            .into_iter()
            .map(|candidate| (edit_distance(name, &candidate), candidate))
            .collect();
        scored.sort();
        let threshold = (name.chars().count() / 2).max(3);
        let near: Vec<String> = scored
            .iter()
            .filter(|(distance, _)| *distance <= threshold)
            .take(5)
            .map(|(_, candidate)| candidate.clone())
            .collect();
        if near.is_empty() {
            scored.into_iter().take(5).map(|(_, candidate)| candidate).collect()
        } else {
            near
        }
    }

    /// Every addressable or registered store with its state (MR-005.2).
    pub(crate) fn listing(&self) -> Vec<Listing> {
        let names = self.all_names();
        let inner = self.lock();
        names
            .into_iter()
            .map(|name| match inner.slots.get(&name) {
                Some(slot) => Listing {
                    open: matches!(slot.phase, Phase::Ready | Phase::Draining),
                    readiness: slot.readiness(),
                    name,
                },
                None => Listing { name, open: false, readiness: "closed" },
            })
            .collect()
    }

    /// The current epoch of `name` when it is ready.
    pub(crate) fn ready_epoch(&self, name: &str) -> Option<u64> {
        let inner = self.lock();
        inner.slots.get(name).filter(|slot| slot.phase == Phase::Ready).map(|slot| slot.epoch)
    }

    /// Admit one call on `name`.
    ///
    /// A ready store admits the call when a permit is free; otherwise the
    /// call waits for one, in arrival order, until its deadline
    /// (`call.wait_until`; queue-admission § 6.1) and starts on any permit
    /// that comes before it. It is refused as `busy/admission` when the line
    /// is full on arrival (`queue_full`) or when no permit comes before the
    /// deadline (`deadline`), and
    /// returns `timeout/cancelled` when the client cancels it while it
    /// waits. A closed store starts opening (draining the least recently
    /// used idle store when the open limit is reached, else
    /// `busy/store_switch`). A call with a deadline waits for the open until
    /// then and returns `not_ready` with the phase at the deadline. Waiting
    /// calls with `call.progress` get progress notifications. Without a
    /// deadline (internal callers only) it never waits: it is refused
    /// `busy/admission` when no permit is free, returns `not_ready` at once
    /// on a store that is not ready, or the error the previous open recorded
    /// while the retry starts (MR-003.2, MR-006.6).
    pub(crate) async fn acquire(
        &self,
        name: &str,
        call: &Admission<'_>,
    ) -> Result<StoreGuard, ToolError> {
        let wait_until = call.wait_until;
        self.ensure_slot(name)?;
        let mut waited_attempt: Option<u64> = None;
        #[cfg(feature = "test-seams")]
        let mut observation = None;
        loop {
            let next = {
                let mut inner = self.lock();
                if inner.shutting_down {
                    return Err(ToolError::not_ready(name, "draining"));
                }
                let slot = inner.slots.get_mut(name).expect("slot exists after ensure_slot");
                match slot.phase {
                    Phase::Ready => Next::Admit {
                        load: slot.load.clone(),
                        epoch: slot.epoch,
                        changed: slot.changed.subscribe(),
                    },
                    Phase::Closed => {
                        if let (Some(attempt), Some(error)) = (waited_attempt, &slot.last_error) {
                            if slot.attempt == attempt {
                                return Err(error.clone());
                            }
                        }
                        let recorded = slot.last_error.clone();
                        self.start_open_locked(&mut inner, name)?;
                        let slot = inner.slots.get(name).expect("slot exists");
                        if wait_until.is_none() {
                            return Err(recorded.unwrap_or_else(|| {
                                ToolError::not_ready(name, slot.phase.as_str())
                            }));
                        }
                        waited_attempt = Some(slot.attempt);
                        Next::Wait(slot.changed.subscribe(), slot.phase)
                    }
                    phase @ (Phase::Opening | Phase::Reopening | Phase::Draining) => {
                        if wait_until.is_none() {
                            return Err(ToolError::not_ready(name, phase.as_str()));
                        }
                        if phase != Phase::Draining {
                            waited_attempt = Some(slot.attempt);
                        }
                        Next::Wait(slot.changed.subscribe(), phase)
                    }
                }
            };
            let (mut changed, phase) = match next {
                Next::Admit { load, epoch, changed } => {
                    #[cfg(feature = "test-seams")]
                    if observation.is_none() {
                        observation = self
                            .hooks
                            .seams
                            .before_enqueue(
                                name,
                                epoch,
                                load.queued.load(Ordering::SeqCst),
                                load.in_flight(),
                                wait_until,
                            )
                            .await;
                    }
                    match self
                        .admit(
                            name,
                            load,
                            epoch,
                            changed,
                            call,
                            #[cfg(feature = "test-seams")]
                            observation.as_ref(),
                        )
                        .await?
                    {
                        Some(guard) => {
                            #[cfg(feature = "test-seams")]
                            let guard = {
                                let mut guard = guard;
                                guard.pre_enqueue = observation.take();
                                guard
                            };
                            return Ok(guard);
                        }
                        None => continue,
                    }
                }
                Next::Wait(changed, phase) => (changed, phase),
            };
            let deadline = wait_until.expect("only waiting calls reach here");
            let now = Instant::now();
            if now >= deadline {
                return Err(ToolError::not_ready(name, phase.as_str()));
            }
            if let Some(progress) = call.progress {
                progress(format!("store {}", phase.as_str()));
            }
            let step = (deadline - now).min(Duration::from_secs(1));
            let _ = tokio::time::timeout(step, changed.changed()).await;
        }
    }

    /// Wait for a permit of a ready store. `None` means the store left
    /// `Ready` (or reopened) meanwhile, and the caller goes back to the open
    /// wait.
    async fn admit(
        &self,
        name: &str,
        load: Arc<Load>,
        epoch: u64,
        mut changed: watch::Receiver<u64>,
        call: &Admission<'_>,
        #[cfg(feature = "test-seams")] observation: Option<&crate::seams::PreEnqueueLease>,
    ) -> Result<Option<StoreGuard>, ToolError> {
        let refuse = |reason| {
            let busy = load.busy(reason);
            tracing::info!(
                store = %name,
                reason = busy.reason.as_str(),
                in_flight = busy.in_flight,
                queued = busy.queued,
                abandoned = busy.abandoned,
                "admission refused"
            );
            ToolError::admission(name, busy)
        };
        let arrived = Instant::now();
        let mut must_wait = false;
        let permit = match call.wait_until {
            None => load
                .permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| refuse(BusyReason::Deadline))?,
            // A free permit is taken at once, without joining the queue.
            Some(_) if let Ok(permit) = load.permits.clone().try_acquire_owned() => permit,
            Some(deadline) => {
                must_wait = true;
                // Step 2: the only test on arrival.
                let Some(ticket) = QueueTicket::join(&load, self.config.queue_limit as usize)
                else {
                    return Err(refuse(BusyReason::QueueFull));
                };
                self.hooks.after_arrival_check(name).await;
                self.hooks.after_queued(name);
                let waited = async {
                    // Pinned once: dropping the acquire future would lose
                    // the call's place in the queue.
                    let acquire = load.permits.clone().acquire_owned();
                    tokio::pin!(acquire);
                    // A permit that comes before the deadline starts the
                    // call, however little time is left.
                    let expired = tokio::time::sleep_until(deadline.into());
                    tokio::pin!(expired);
                    let mut cancel = call.cancel.cloned();
                    let cancelled = async {
                        match cancel.as_mut() {
                            Some(cancel) => cancel.cancelled().await,
                            None => std::future::pending().await,
                        }
                    };
                    tokio::pin!(cancelled);
                    // The first tick is immediate: a queued call hears so at
                    // once, then each second.
                    let mut progress_tick = tokio::time::interval(Duration::from_secs(1));
                    loop {
                        tokio::select! {
                            biased;
                            permit = &mut acquire => {
                                return Waited::Permit(
                                    permit.expect("admission semaphores are never closed"),
                                );
                            }
                            () = &mut expired => return Waited::Expired,
                            () = &mut cancelled => return Waited::Cancelled,
                            _ = changed.changed() => {
                                if self.ready_epoch(name) != Some(epoch) {
                                    return Waited::Moved;
                                }
                            }
                            _ = progress_tick.tick(), if call.progress.is_some() => {
                                if let Some(progress) = call.progress {
                                    let message = format!(
                                        "queued: {} waiting, {} running",
                                        load.queued.load(Ordering::SeqCst),
                                        load.in_flight()
                                    );
                                    progress(message);
                                }
                            }
                        }
                    }
                }
                .await;
                drop(ticket);
                match waited {
                    Waited::Permit(permit) => permit,
                    Waited::Expired => return Err(refuse(BusyReason::Deadline)),
                    Waited::Moved => return Ok(None),
                    Waited::Cancelled => return Err(ToolError::cancelled()),
                }
            }
        };
        let started = Instant::now();
        let permit = Permit { permit: Some(permit), load: load.clone() };
        self.hooks.after_permit(name).await;
        let mut inner = self.lock();
        if inner.shutting_down {
            return Err(ToolError::not_ready(name, "draining"));
        }
        let slot = inner.slots.get_mut(name).expect("slot exists after ensure_slot");
        if slot.phase != Phase::Ready || slot.epoch != epoch {
            #[cfg(feature = "test-seams")]
            if let Some(observation) = observation {
                observation.stale(epoch);
            }
            return Ok(None);
        }
        slot.last_used.touch();
        if must_wait {
            let busy = load.busy(BusyReason::Deadline);
            tracing::debug!(
                store = %name,
                waited_ms = arrived.elapsed().as_millis() as u64,
                in_flight = busy.in_flight,
                queued = busy.queued,
                abandoned = busy.abandoned,
                "admitted after a wait"
            );
        }
        Ok(Some(StoreGuard {
            name: name.to_string(),
            epoch: slot.epoch,
            engine: slot.engine.clone().expect("ready slots hold an engine"),
            info: slot.info.clone().expect("ready slots hold open info"),
            policy: slot.policy.clone(),
            last_used: slot.last_used.clone(),
            started,
            run: Arc::new(AtomicU8::new(RUNNING)),
            permit,
            #[cfg(feature = "test-seams")]
            pre_enqueue: None,
        }))
    }

    fn start_open_locked(&self, inner: &mut Inner, name: &str) -> Result<(), ToolError> {
        let limit = self.config.max_open_stores as usize;
        let others: Vec<(String, Phase, usize, Instant)> = inner
            .slots
            .iter()
            .filter(|(other, slot)| {
                other.as_str() != name && slot.managed() && slot.phase != Phase::Closed
            })
            .map(|(other, slot)| {
                (other.clone(), slot.phase, slot.load.busy_calls(), slot.last_used.get())
            })
            .collect();
        let mut waits = Vec::new();
        if others.len() >= limit {
            let mut to_free = others.len() + 1 - limit;
            let mut drainable: Vec<&(String, Phase, usize, Instant)> = others
                .iter()
                .filter(|(_, phase, busy_calls, _)| *phase == Phase::Ready && *busy_calls == 0)
                .collect();
            drainable.sort_by_key(|(_, _, _, last_used)| *last_used);
            let draining: Vec<&String> = others
                .iter()
                .filter(|(_, phase, _, _)| *phase == Phase::Draining)
                .map(|(other, _, _, _)| other)
                .collect();
            if draining.len() + drainable.len() < to_free {
                return Err(ToolError::store_switch(name));
            }
            for other in draining.into_iter().take(to_free) {
                waits.push(other.clone());
                to_free -= 1;
            }
            for (other, _, _, _) in drainable.into_iter().take(to_free) {
                self.start_drain_locked(inner, other);
                waits.push(other.clone());
            }
        }
        let registry = self.this();
        let slot = inner.slots.get_mut(name).expect("slot exists");
        let Source::Managed { path, create, sync_mode, wal_replication_mode, vector_retention } =
            &slot.source
        else {
            unreachable!("hosted slots are always ready");
        };
        let (path, create, sync_mode, wal_replication_mode, vector_retention) =
            (path.clone(), *create, *sync_mode, *wal_replication_mode, *vector_retention);
        let allow_writes = slot.policy.allow_writes;
        let scope = slot.policy.scope.clone();
        slot.phase = if slot.epoch > 0 { Phase::Reopening } else { Phase::Opening };
        slot.attempt += 1;
        slot.bump();
        let next_epoch = slot.epoch + 1;
        let waits: Vec<(String, watch::Receiver<u64>)> = waits
            .into_iter()
            .map(|other| {
                let receiver = inner.slots[&other].changed.subscribe();
                (other, receiver)
            })
            .collect();
        let name = name.to_string();
        tokio::spawn(async move {
            for (other, mut receiver) in waits {
                while registry.phase(&other) != Some(Phase::Closed) {
                    if receiver.changed().await.is_err() {
                        break;
                    }
                }
            }
            let config = registry.config.clone();
            let hooks = registry.hooks.clone();
            let task_name = name.clone();
            let open_path = path.clone();
            let opened = tokio::task::spawn_blocking(move || {
                open_store(
                    &task_name,
                    &open_path,
                    allow_writes,
                    create,
                    scope,
                    sync_mode,
                    wal_replication_mode,
                    vector_retention,
                    next_epoch,
                    &config,
                    &hooks,
                )
            })
            .await
            .unwrap_or_else(|_| Err(ToolError::panic()));
            registry.finish_open(&name, next_epoch, &path, opened);
        });
        Ok(())
    }

    fn phase(&self, name: &str) -> Option<Phase> {
        self.lock().slots.get(name).map(|slot| slot.phase)
    }

    fn finish_open(
        &self,
        name: &str,
        epoch: u64,
        opened_path: &Path,
        opened: Result<(Arc<Engine>, OpenInfo), ToolError>,
    ) {
        // Re-check root resolution once outside the mutex so a root file moved,
        // shadowed, or replaced while `open_store` ran on the blocking pool
        // retargets `slot.source` and either drains the stale handle (`Ok`) or
        // clears `last_error` (`Err`) so waiting callers immediately retry on
        // the new path.
        let current_root =
            (!self.config.stores.contains_key(name)).then(|| self.config.resolve(name));
        let mut inner = self.lock();
        let shutting_down = inner.shutting_down;
        let slot = inner.slots.get_mut(name).expect("slot exists");

        if let Some(Ok(resolution)) = current_root.as_ref() {
            if !same_canonical_target_path(resolution.path.as_path(), opened_path) {
                if let Source::Managed {
                    path,
                    create,
                    sync_mode,
                    wal_replication_mode,
                    vector_retention,
                } = &mut slot.source
                {
                    if same_canonical_target_path(path.as_path(), opened_path) {
                        *path = resolution.path.clone();
                        *create = resolution.create;
                        *sync_mode = resolution.sync_mode;
                        *wal_replication_mode = resolution.wal_replication_mode;
                        *vector_retention = resolution.vector_retention;
                    }
                }
            }
        }

        match opened {
            Ok((engine, info)) => {
                let root_still_matches = match current_root.as_ref() {
                    Some(Ok(res)) => same_canonical_target_path(res.path.as_path(), opened_path),
                    Some(Err(_)) => false,
                    None => true,
                };
                let source_matches = match &slot.source {
                    Source::Managed { path, .. } => {
                        same_canonical_target_path(path.as_path(), opened_path)
                    }
                    Source::Hosted => true,
                };
                slot.engine = Some(engine);
                slot.info = Some(Arc::new(info));
                slot.epoch = epoch;
                slot.phase = Phase::Ready;
                slot.last_used.touch();
                slot.last_error = None;
                slot.bump();
                if shutting_down || !root_still_matches || !source_matches {
                    self.start_drain_locked(&mut inner, name);
                }
            }
            Err(error) => {
                let source_retargeted = matches!(
                    &slot.source,
                    Source::Managed { path, .. }
                        if !same_canonical_target_path(path.as_path(), opened_path)
                );
                slot.phase = Phase::Closed;
                slot.last_error =
                    if !shutting_down && source_retargeted { None } else { Some(error) };
                slot.bump();
            }
        }
    }

    fn start_drain_locked(&self, inner: &mut Inner, name: &str) {
        let slot = inner.slots.get_mut(name).expect("slot exists");
        debug_assert_eq!(slot.phase, Phase::Ready);
        slot.phase = Phase::Draining;
        slot.bump();
        let engine = slot.engine.clone();
        let load = slot.load.clone();
        let registry = self.this();
        let name = name.to_string();
        let drain_ms = self.config.call_deadline_ms;
        tokio::spawn(async move {
            wait_idle(&load).await;
            if let Some(engine) = engine {
                let store = name.clone();
                // `close` runs whether or not `drain` succeeded, so a failed
                // drain (EmbedderRequired, Scheduler) never keeps the file
                // locked.
                let _ = tokio::task::spawn_blocking(move || {
                    if let Err(error) = engine.drain(drain_ms) {
                        tracing::warn!(store = %store, error = %error, "drain before close failed; closing anyway");
                    }
                    if let Err(error) = engine.close() {
                        tracing::warn!(store = %store, error = %error, "close failed");
                    }
                })
                .await;
            }
            registry.finish_drain(&name);
        });
    }

    fn finish_drain(&self, name: &str) {
        let mut inner = self.lock();
        let slot = inner.slots.get_mut(name).expect("slot exists");
        slot.engine = None;
        slot.info = None;
        slot.phase = Phase::Closed;
        slot.bump();
        tracing::info!(store = %name, "store closed");
    }

    /// Start opening every `eager` store.
    pub(crate) fn open_eager(&self) {
        let eager: Vec<String> = self
            .config
            .stores
            .iter()
            .filter(|(_, entry)| entry.eager)
            .map(|(name, _)| name.clone())
            .collect();
        for name in eager {
            if self.ensure_slot(&name).is_err() {
                continue;
            }
            let mut inner = self.lock();
            if inner.slots[&name].phase == Phase::Closed {
                if let Err(error) = self.start_open_locked(&mut inner, &name) {
                    tracing::warn!(store = %name, code = %error.code, "eager open deferred");
                }
            }
        }
    }

    /// Drain every ready store idle for at least `idle_timeout_secs`.
    pub(crate) fn expire_idle(&self) {
        let timeout = Duration::from_secs(self.config.idle_timeout_secs);
        if timeout.is_zero() {
            return;
        }
        let mut inner = self.lock();
        if inner.shutting_down {
            return;
        }
        let expired: Vec<String> = inner
            .slots
            .iter()
            .filter(|(_, slot)| {
                slot.managed()
                    && slot.phase == Phase::Ready
                    && slot.load.busy_calls() == 0
                    && slot.last_used.get().elapsed() >= timeout
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in expired {
            tracing::info!(store = %name, "idle timeout; closing");
            self.start_drain_locked(&mut inner, &name);
        }
    }

    /// Immediately begin draining every idle `Ready` managed store without
    /// waiting for `idle_timeout_secs` (feature `test-seams`).
    #[cfg(feature = "test-seams")]
    pub(crate) fn expire_idle_now(&self) -> usize {
        let mut inner = self.lock();
        if inner.shutting_down {
            return 0;
        }
        let expired: Vec<String> = inner
            .slots
            .iter()
            .filter(|(_, slot)| {
                slot.managed() && slot.phase == Phase::Ready && slot.load.busy_calls() == 0
            })
            .map(|(name, _)| name.clone())
            .collect();
        let count = expired.len();
        for name in expired {
            tracing::info!(store = %name, "test-seam immediate idle eviction; closing");
            self.start_drain_locked(&mut inner, &name);
        }
        count
    }

    /// Stop admitting calls, drain every active blocking call (managed and
    /// hosted), and close every adapter-opened store (`AC32-MCP-SAFETY-06`).
    /// Host engines are left open for their host.
    pub(crate) async fn shutdown(&self) {
        let started = Instant::now();
        let bound = Duration::from_millis(self.config.call_deadline_ms) + SHUTDOWN_MARGIN;
        loop {
            enum Pending {
                Managed(watch::Receiver<u64>),
                Hosted(Arc<Load>),
            }
            let pending = {
                let mut inner = self.lock();
                if !inner.shutting_down {
                    inner.shutting_down = true;
                    for slot in inner.slots.values() {
                        slot.bump();
                    }
                }
                let ready: Vec<String> = inner
                    .slots
                    .iter()
                    .filter(|(_, slot)| slot.managed() && slot.phase == Phase::Ready)
                    .map(|(name, _)| name.clone())
                    .collect();
                for name in ready {
                    self.start_drain_locked(&mut inner, &name);
                }
                if let Some(slot) =
                    inner.slots.values().find(|slot| slot.managed() && slot.phase != Phase::Closed)
                {
                    Some(Pending::Managed(slot.changed.subscribe()))
                } else {
                    inner
                        .slots
                        .values()
                        .find(|slot| !slot.managed() && !slot.load.is_idle())
                        .map(|slot| Pending::Hosted(slot.load.clone()))
                }
            };
            let Some(pending) = pending else { return };
            let Some(remaining) = bound.checked_sub(started.elapsed()) else {
                tracing::warn!("shutdown: stores still busy after the bound; exiting anyway");
                return;
            };
            match pending {
                Pending::Managed(mut changed) => {
                    let _ = tokio::time::timeout(remaining, changed.changed()).await;
                }
                Pending::Hosted(load) => {
                    let _ = tokio::time::timeout(remaining, wait_idle(&load)).await;
                }
            }
        }
    }
}

async fn wait_idle(load: &Load) {
    loop {
        let notified = load.idle.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if load.is_idle() {
            return;
        }
        notified.await;
    }
}

#[allow(clippy::too_many_arguments)]
fn open_store(
    name: &str,
    path: &Path,
    allow_writes: bool,
    create: bool,
    scope: ScopePolicy,
    sync_mode: SyncMode,
    wal_replication_mode: WalReplicationMode,
    vector_retention: Option<VectorRetentionMode>,
    epoch: u64,
    config: &Config,
    hooks: &Hooks,
) -> Result<(Arc<Engine>, OpenInfo), ToolError> {
    hooks.before_open(name);
    // Re-validate root-discovered paths after awaiting async LRU drain waits so
    // replacing an idle-closed root file with a symlink or shadowing it via an
    // earlier root / SC-06 alias fails closed before touching `Engine::open_readonly`.
    if !config.stores.contains_key(name)
        && (!config.is_root_path_valid(name, path)
            || !matches!(config.resolve(name), Ok(ref res) if same_canonical_target_path(&res.path, path)))
    {
        return Err(ToolError::unknown_store(name, config.addressable_names()));
    }
    // EP-07 + ADR-0.8.38 #108: read-only stores (`!allow_writes`, including
    // auto-discovered `roots`) open via `Engine::open_readonly` (shared `.rlock`,
    // zero boot mutations, never creating missing files), coexisting with a
    // live external writer. Write-enabled stores continue opening exclusively
    // via `Engine::open`.
    let open_result = if allow_writes {
        let mut options = OpenOptions::default()
            .with_create_if_missing(create)
            .with_scope_policy(scope)
            .with_sync_mode(sync_mode)
            .with_wal_replication_mode(wal_replication_mode);
        if let Some(mode) = vector_retention {
            options = options.with_vector_retention(mode);
        }
        options.use_default_embedder = config.use_default_embedder;
        Engine::open(path, options)
    } else {
        let mut options = OpenOptions::default()
            .with_scope_policy(scope)
            .with_sync_mode(sync_mode)
            .with_wal_replication_mode(wal_replication_mode);
        options.use_default_embedder = config.use_default_embedder;
        Engine::open_readonly(path, options)
    };
    let engine = open_result.map_err(|error| {
        let mapped = ToolError::from_open(name, &error);
        tracing::warn!(
            store = %name,
            class = "unavailable",
            code = %mapped.code,
            detail = error.kind().name(),
            "store open failed"
        );
        mapped
    })?;
    let info = apply_on_open(&engine, name, epoch, config, false);
    tracing::info!(store = %name, epoch, readonly = !allow_writes, "store ready");
    Ok((Arc::new(engine), info))
}

/// The apply-on-open list (design §5): run after every successful open, first
/// or reopen, so both take the same path (MR-006.2).
fn apply_on_open(
    engine: &Engine,
    name: &str,
    epoch: u64,
    config: &Config,
    hosted: bool,
) -> OpenInfo {
    let embedder_usable = read::embedding_readiness(engine)
        .map(|readiness| readiness.usable_embedder)
        .unwrap_or(false);
    // A fresh sink file per epoch: engine query ids are `q0-<seq>` and the
    // sequence restarts on every enable, so reusing a file would repeat ids
    // (MR-024.7).
    let telemetry = match &config.telemetry_dir {
        None => false,
        Some(dir) => {
            let file = dir.join(format!("{name}.{}.{epoch}.jsonl", std::process::id()));
            let enabled = std::fs::create_dir_all(dir).is_ok()
                && file.to_str().is_some_and(|file| engine.enable_telemetry(file).is_ok());
            if !enabled {
                tracing::warn!(store = %name, sink = %file.display(), "telemetry sink could not be enabled");
            }
            enabled
        }
    };
    OpenInfo { telemetry, embedder_usable, hosted }
}

fn edit_distance(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, l) in left.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, r) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(l != *r);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[right.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test(flavor = "multi_thread")]
    async fn finish_open_ok_arm_retargets_and_drains_when_earlier_root_shadows_mid_open() {
        let dir = tempfile::tempdir().unwrap();
        let root1 = dir.path().join("root1");
        let root2 = dir.path().join("root2");
        std::fs::create_dir(&root1).unwrap();
        std::fs::create_dir(&root2).unwrap();

        let r2_db = root2.join("notes.sqlite");
        {
            let e = Engine::open(&r2_db, OpenOptions::default()).unwrap();
            e.close().unwrap();
        }
        let cfg_str = json!({
            "idle_timeout_secs": 0,
            "roots": [{"path": "root1"}, {"path": "root2"}]
        })
        .to_string();
        let config = Arc::new(Config::from_json_str(&cfg_str, dir.path()).unwrap());
        let registry = Registry::new(config, Hooks::default());

        // Populate slot pointing to root2/notes.sqlite and simulate in-flight open.
        registry.ensure_slot("notes").unwrap();
        {
            let mut inner = registry.lock();
            let slot = inner.slots.get_mut("notes").unwrap();
            slot.phase = Phase::Opening;
            slot.attempt = 1;
        }
        let opened_r2 = Arc::new(Engine::open_readonly(&r2_db, OpenOptions::default()).unwrap());

        // Materialize root1/notes.sqlite AFTER `open_store` opened root2, BEFORE `finish_open`.
        let r1_db = root1.join("notes.sqlite");
        {
            let e = Engine::open(&r1_db, OpenOptions::default()).unwrap();
            e.close().unwrap();
        }

        registry.finish_open(
            "notes",
            1,
            &r2_db,
            Ok((opened_r2, OpenInfo { telemetry: false, embedder_usable: false, hosted: false })),
        );

        // `slot.source` must now point to root1/notes.sqlite and the stale root2 handle must drain to Closed.
        let cached_path = {
            let inner = registry.lock();
            match &inner.slots["notes"].source {
                Source::Managed { path, .. } => path.clone(),
                Source::Hosted => panic!("expected Managed slot"),
            }
        };
        assert_eq!(cached_path, r1_db, "finish_open Ok arm must retarget slot.source to root1");

        let deadline = Instant::now() + Duration::from_secs(5);
        while registry.phase("notes") != Some(Phase::Closed) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            registry.phase("notes"),
            Some(Phase::Closed),
            "stale root2 engine must drain and close after mid-open shadowing"
        );
    }
}
