use super::*;
use crate::embedding::EDGE_FACT_KIND;
use crate::lifecycle::sqlite_extended_code_name;
use crate::projection_runtime::PROJECTION_COMMIT_BATCH;
use crate::projection_runtime::PROJECTION_TEMPORAL_WAKE_POLL;

struct ProjectionScan(Arc<ProjectionRuntimeShared>);
impl Drop for ProjectionScan {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|p| p.into_inner());
        state.active_scans -= 1;
        self.0.state_cvar.notify_all();
    }
}

#[cfg(any(test, feature = "test-hooks"))]
fn report_runtime_connection_inventory_for_test(
    shared: &ProjectionRuntimeShared,
    connection: &Connection,
    role: WalAttributionRole,
    index: usize,
) {
    let respond = {
        let Ok(mut request_slot) = shared.runtime_inventory_request.lock() else {
            return;
        };
        let Some(request) = request_slot.as_mut() else {
            return;
        };
        if !request.pending.remove(&(role, index)) {
            return;
        }
        let respond = request.respond.clone();
        if request.pending.is_empty() {
            *request_slot = None;
        }
        respond
    };
    let _ = respond.send((role, index, connection.is_autocommit()));
}

#[cfg(any(test, feature = "test-hooks"))]
fn report_runtime_native_state_inventory_for_test(
    shared: &ProjectionRuntimeShared,
    connection: &Connection,
    role: WalAttributionRole,
    index: usize,
) {
    let respond = {
        let Ok(mut request_slot) = shared.runtime_native_state_request.lock() else {
            return;
        };
        let Some(request) = request_slot.as_mut() else {
            return;
        };
        if !request.pending.remove(&(role, index)) {
            return;
        }
        let respond = request.respond.clone();
        if request.pending.is_empty() {
            *request_slot = None;
        }
        respond
    };
    let _ = respond.send(native_connection_state_for_test(connection, role, index));
}

fn report_projection_runtime_startup_failure(
    startup: &mpsc::Sender<ProjectionRuntimeStartupMessage>,
    role: ProjectionRuntimeStartupRole,
    stage: &'static str,
) {
    let _ = startup.send(ProjectionRuntimeStartupMessage::Setup(ProjectionRuntimeStartupReport {
        role,
        stage: Err(stage),
    }));
}

#[cfg(test)]
fn projection_runtime_injected_setup_failure(
    startup: &mpsc::Sender<ProjectionRuntimeStartupMessage>,
    role: ProjectionRuntimeStartupRole,
    fault: Option<ProjectionRuntimeStartupFaultForTest>,
) -> bool {
    if matches!(fault, Some(fault) if fault.targets(role))
        && matches!(fault, Some(ProjectionRuntimeStartupFaultForTest::SetupFailure(_)))
    {
        report_projection_runtime_startup_failure(startup, role, "injected_setup");
        return true;
    }
    false
}

fn complete_projection_runtime_startup(
    _shared: &ProjectionRuntimeShared,
    startup: mpsc::Sender<ProjectionRuntimeStartupMessage>,
    service_request: Receiver<()>,
    role: ProjectionRuntimeStartupRole,
    #[cfg(test)] fault: Option<ProjectionRuntimeStartupFaultForTest>,
) -> Option<mpsc::Sender<ProjectionRuntimeStartupMessage>> {
    #[cfg(test)]
    let setup_role = if let Some(fault) = fault.filter(|fault| fault.targets(role)) {
        match fault {
            ProjectionRuntimeStartupFaultForTest::SetupFailure(_) => unreachable!(),
            ProjectionRuntimeStartupFaultForTest::DuplicateReport { reported_as, .. } => {
                Some(reported_as)
            }
            ProjectionRuntimeStartupFaultForTest::MissingReport(_) => None,
            ProjectionRuntimeStartupFaultForTest::StallUntilStop(_) => {
                let mut state = match _shared.state.lock() {
                    Ok(state) => state,
                    Err(_) => return None,
                };
                while !state.stopping {
                    state = match _shared.state_cvar.wait(state) {
                        Ok(state) => state,
                        Err(_) => return None,
                    };
                }
                return None;
            }
            ProjectionRuntimeStartupFaultForTest::ExitAfterReport(_) => {
                let _ = startup.send(ProjectionRuntimeStartupMessage::Setup(
                    ProjectionRuntimeStartupReport { role, stage: Ok(()) },
                ));
                return None;
            }
        }
    } else {
        Some(role)
    };
    #[cfg(not(test))]
    let setup_role = Some(role);

    if let Some(setup_role) = setup_role {
        if startup
            .send(ProjectionRuntimeStartupMessage::Setup(ProjectionRuntimeStartupReport {
                role: setup_role,
                stage: Ok(()),
            }))
            .is_err()
        {
            return None;
        }
    }
    service_request.recv().ok().map(|()| startup)
}

pub(crate) fn projection_dispatcher_loop(
    shared: Arc<ProjectionRuntimeShared>,
    dispatcher_idx: usize,
    startup: mpsc::Sender<ProjectionRuntimeStartupMessage>,
    service_request: Receiver<()>,
    #[cfg(test)] startup_fault: Option<ProjectionRuntimeStartupFaultForTest>,
) {
    let startup_role = ProjectionRuntimeStartupRole::Dispatcher(dispatcher_idx);
    #[cfg(test)]
    if projection_runtime_injected_setup_failure(&startup, startup_role, startup_fault) {
        return;
    }
    let connection = match open_runtime_connection(
        &shared.path,
        shared.sync_mode,
        shared.wal_replication_mode,
        #[cfg(any(test, feature = "test-hooks"))]
        ManagedConnectionCategory::ProjectionDispatcher,
        #[cfg(any(test, feature = "test-hooks"))]
        &shared.managed_connections,
    ) {
        Ok(connection) => connection,
        Err(_) => {
            report_projection_runtime_startup_failure(&startup, startup_role, "connection_setup");
            return;
        }
    };
    #[cfg(any(test, feature = "test-hooks"))]
    let _connection_registration = shared
        .managed_connections
        .register(WalAttributionRole::ProjectionDispatcher, dispatcher_idx);
    shared.wal_attribution.register(WalAttributionRole::ProjectionDispatcher, dispatcher_idx);
    // 0.8.20 Slice 20c fix-4 (codex §9 round 3 [P1]) — read ONCE:
    // `ProjectionRuntimeShared::has_embedder` is fixed for the session's lifetime.
    let dense_arm_live = shared.has_embedder;
    let mut startup = complete_projection_runtime_startup(
        &shared,
        startup,
        service_request,
        startup_role,
        #[cfg(test)]
        startup_fault,
    );
    if startup.is_none() {
        return;
    }
    loop {
        #[cfg(any(test, feature = "test-hooks"))]
        report_runtime_connection_inventory_for_test(
            &shared,
            &connection,
            WalAttributionRole::ProjectionDispatcher,
            dispatcher_idx,
        );
        #[cfg(any(test, feature = "test-hooks"))]
        report_runtime_native_state_inventory_for_test(
            &shared,
            &connection,
            WalAttributionRole::ProjectionDispatcher,
            dispatcher_idx,
        );
        if let Some(startup) = startup.take() {
            if startup.send(ProjectionRuntimeStartupMessage::ServiceReady(startup_role)).is_err() {
                return;
            }
        }
        let in_flight = {
            let mut state = match shared.state.lock() {
                Ok(state) => state,
                Err(_) => return,
            };
            while !state.stopping
                && (!state.pending_scan
                    || state.frozen
                    || state.active_jobs + state.queued_jobs >= shared.admission_capacity)
            {
                #[cfg(any(test, feature = "test-hooks"))]
                report_runtime_connection_inventory_for_test(
                    &shared,
                    &connection,
                    WalAttributionRole::ProjectionDispatcher,
                    dispatcher_idx,
                );
                #[cfg(any(test, feature = "test-hooks"))]
                report_runtime_native_state_inventory_for_test(
                    &shared,
                    &connection,
                    WalAttributionRole::ProjectionDispatcher,
                    dispatcher_idx,
                );
                let can_arm_temporal_scan = !state.frozen
                    && !state.pending_scan
                    && state.active_jobs + state.queued_jobs < shared.admission_capacity;
                if can_arm_temporal_scan {
                    if let Some(boundary) = state.next_temporal_scan_epoch_s {
                        let now = current_epoch_seconds();
                        if now >= boundary {
                            state.next_temporal_scan_epoch_s = None;
                            state.pending_scan = true;
                            continue;
                        }
                        let until_boundary = Duration::from_secs(
                            u64::try_from(boundary.saturating_sub(now)).unwrap_or(u64::MAX),
                        );
                        let wait = until_boundary.min(PROJECTION_TEMPORAL_WAKE_POLL);
                        state = match shared.state_cvar.wait_timeout(state, wait) {
                            Ok((state, _)) => state,
                            Err(_) => return,
                        };
                        continue;
                    }
                }
                state = match shared.state_cvar.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
            if state.stopping {
                return;
            }
            state.pending_scan = false;
            state.next_temporal_scan_epoch_s = None;
            state.active_scans += 1;
            state.in_flight.clone()
        };

        let _scan = ProjectionScan(Arc::clone(&shared));
        #[cfg(any(test, feature = "test-hooks"))]
        {
            let pause = shared.projection_scan_pause.lock().unwrap().take();
            if let Some((ready, release)) = pause {
                let _ = ready.send(());
                let _ = release.recv_timeout(Duration::from_secs(5));
            }
        }

        // Fetch up to the in-flight budget in one SQL roundtrip and
        // enqueue them as a batch — previously this loop fetched ONE job
        // per cycle, which capped projection throughput at one row per
        // scanner/worker handshake regardless of how much work was queued
        // in canonical_nodes.
        let budget = {
            let state = match shared.state.lock() {
                Ok(state) => state,
                Err(_) => return,
            };
            shared.admission_capacity.saturating_sub(state.active_jobs + state.queued_jobs)
        };
        let fetch_cap = budget.clamp(1, shared.admission_capacity);
        // A session without a configured runtime dispatches no embedding jobs.
        // Its pending rows stay recoverable for a later configured session; see
        // `next_pending_projection_jobs` for the Slice-30 no-dispatch boundary.
        let fetched = next_pending_projection_jobs(
            &connection,
            &in_flight,
            fetch_cap,
            dense_arm_live,
            &shared.wal_attribution,
            dispatcher_idx,
        )
        .and_then(|jobs| {
            let next_temporal_scan_epoch_s = if dense_arm_live && jobs.is_empty() {
                projection_generation::next_status_membership_boundary(
                    &connection,
                    current_epoch_seconds(),
                )
                .map_err(|_| rusqlite::Error::InvalidQuery)?
            } else {
                None
            };
            Ok((jobs, next_temporal_scan_epoch_s))
        });
        // Keep the no-runtime no-dispatch contract local to the dispatcher too:
        // a future scan change must not turn configuration absence into a worker
        // terminal behind the caller's back.
        debug_assert!(
            fetched.as_ref().map(|(jobs, _)| dense_arm_live || jobs.is_empty()).unwrap_or(true),
            "no-runtime scan returned embedding jobs despite the no-dispatch contract"
        );
        match fetched {
            Ok((jobs, _)) if !jobs.is_empty() => {
                if let Ok(mut state) = shared.state.lock() {
                    state.queued_jobs = state.queued_jobs.saturating_add(jobs.len());
                    #[cfg(feature = "test-hooks")]
                    shared
                        .embed_dispatch
                        .observe_projection_admission(state.active_jobs + state.queued_jobs);
                    for job in &jobs {
                        state.in_flight.insert(job.cursor);
                    }
                    state.pending_scan = true;
                    shared.state_cvar.notify_all();
                }
                if let Ok(mut queue) = shared.queue.lock() {
                    for job in jobs {
                        queue.push_back(job);
                    }
                    shared.queue_cvar.notify_all();
                }
            }
            Ok((_, next_temporal_scan_epoch_s)) => {
                if let Ok(mut state) = shared.state.lock() {
                    state.next_temporal_scan_epoch_s = next_temporal_scan_epoch_s;
                    shared.state_cvar.notify_all();
                }
            }
            Err(_) => {
                if let Ok(mut state) = shared.state.lock() {
                    state.pending_scan = false;
                    state.next_temporal_scan_epoch_s = None;
                    shared.state_cvar.notify_all();
                }
            }
        }
    }
}

pub(crate) fn projection_worker_loop(
    shared: Arc<ProjectionRuntimeShared>,
    worker_idx: usize,
    startup: mpsc::Sender<ProjectionRuntimeStartupMessage>,
    service_request: Receiver<()>,
    #[cfg(test)] startup_fault: Option<ProjectionRuntimeStartupFaultForTest>,
) {
    let startup_role = ProjectionRuntimeStartupRole::Worker(worker_idx);
    #[cfg(test)]
    if projection_runtime_injected_setup_failure(&startup, startup_role, startup_fault) {
        return;
    }
    let connection = match open_runtime_connection(
        &shared.path,
        shared.sync_mode,
        shared.wal_replication_mode,
        #[cfg(any(test, feature = "test-hooks"))]
        ManagedConnectionCategory::ProjectionWorker,
        #[cfg(any(test, feature = "test-hooks"))]
        &shared.managed_connections,
    ) {
        Ok(connection) => connection,
        Err(_) => {
            report_projection_runtime_startup_failure(&startup, startup_role, "connection_setup");
            return;
        }
    };
    struct WorkerConnCleanup(Arc<Mutex<Option<Connection>>>);
    impl Drop for WorkerConnCleanup {
        fn drop(&mut self) {
            if let Ok(mut guard) = self.0.lock() {
                *guard = None;
            }
        }
    }
    let worker_conn = Arc::new(Mutex::new(Some(connection)));
    let _worker_conn_cleanup = WorkerConnCleanup(Arc::clone(&worker_conn));
    if let Some(cache) = &shared.status_cache {
        cache.register_worker_connection(worker_idx, Arc::clone(&worker_conn));
    }
    #[cfg(any(test, feature = "test-hooks"))]
    let _connection_registration =
        shared.managed_connections.register(WalAttributionRole::ProjectionWorker, worker_idx);
    shared.wal_attribution.register(WalAttributionRole::ProjectionWorker, worker_idx);
    let mut startup = complete_projection_runtime_startup(
        &shared,
        startup,
        service_request,
        startup_role,
        #[cfg(test)]
        startup_fault,
    );
    if startup.is_none() {
        return;
    }
    loop {
        // A failed trigger-state restoration poisons this connection. Never
        // reuse it for another projection commit with schema triggers disabled.
        {
            let guard = match worker_conn.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            let Some(connection) = guard.as_ref() else {
                return;
            };
            if !connection.db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER).unwrap_or(false) {
                return;
            }
            #[cfg(any(test, feature = "test-hooks"))]
            report_runtime_connection_inventory_for_test(
                &shared,
                connection,
                WalAttributionRole::ProjectionWorker,
                worker_idx,
            );
            #[cfg(any(test, feature = "test-hooks"))]
            report_runtime_native_state_inventory_for_test(
                &shared,
                connection,
                WalAttributionRole::ProjectionWorker,
                worker_idx,
            );
        }
        if let Some(startup) = startup.take() {
            if startup.send(ProjectionRuntimeStartupMessage::ServiceReady(startup_role)).is_err() {
                return;
            }
        }
        let jobs = {
            let mut queue = match shared.queue.lock() {
                Ok(queue) => queue,
                Err(_) => return,
            };
            loop {
                let stopping = shared.state.lock().map(|state| state.stopping).unwrap_or(true);
                if stopping && queue.is_empty() {
                    return;
                }
                #[cfg(feature = "test-hooks")]
                if !queue.is_empty() {
                    if let Some((queued, release)) = shared
                        .projection_worker_queued_pause
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .take()
                    {
                        queued.wait();
                        release.wait();
                    }
                }
                if let Some(job) = queue.pop_front() {
                    let mut jobs = vec![job];
                    while jobs.len() < PROJECTION_COMMIT_BATCH {
                        let Some(job) = queue.pop_front() else {
                            break;
                        };
                        jobs.push(job);
                    }
                    if let Ok(mut state) = shared.state.lock() {
                        state.queued_jobs = state.queued_jobs.saturating_sub(jobs.len());
                        state.active_jobs = state.active_jobs.saturating_add(jobs.len());
                        shared.state_cvar.notify_all();
                    }
                    break jobs;
                }
                #[cfg(any(test, feature = "test-hooks"))]
                if let Ok(guard) = worker_conn.lock() {
                    if let Some(connection) = guard.as_ref() {
                        report_runtime_connection_inventory_for_test(
                            &shared,
                            connection,
                            WalAttributionRole::ProjectionWorker,
                            worker_idx,
                        );
                        report_runtime_native_state_inventory_for_test(
                            &shared,
                            connection,
                            WalAttributionRole::ProjectionWorker,
                            worker_idx,
                        );
                    }
                }
                queue = match shared.queue_cvar.wait(queue) {
                    Ok(queue) => queue,
                    Err(_) => return,
                };
            }
        };

        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let observation_ticket = crate::slice30_observer::projection_group_admission(
            &shared.wal_attribution,
            jobs.iter().map(|job| &job.observation),
        );
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let observation_scope = crate::slice30_observer::enter_projection(
            &shared.wal_attribution,
            observation_ticket.as_ref(),
        );
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let observed_cursors = if observation_ticket.is_some() {
            jobs.iter().map(|job| job.cursor).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        crate::slice30_observer::projection_dequeue(
            &observed_cursors,
            worker_idx,
            observation_ticket.as_ref(),
        );
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let observation = crate::slice30_observer::span("projection_processing");

        // EU-5f — isolate worker faults. A panic inside `embed()` (or the
        // commit) must not skip the state cleanup below, or `active_jobs`
        // would stay elevated forever and `wait_for_idle` / `drain` would
        // wedge into `EngineError::Scheduler` (Finding A). Mirrors the
        // reader pool's `LiveGuard` panic-safety. The local commit tx rolls
        // back on unwind, leaving the connection clean for reuse.
        // Slice 53 (`P2-2`): lift `uncommitted_indices` outside `catch_unwind`
        // so early-committed rows under contention are never overwritten with
        // `ProjectionPanic` if a subsequent micro-batch panics.
        let mut uncommitted_indices: Vec<usize> = (0..jobs.len()).collect();
        let commit_result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_projection_jobs(&shared, &worker_conn, &jobs, worker_idx, &mut uncommitted_indices)
        })) {
            Ok(result) => result,
            Err(_) => {
                let triggers_enabled = worker_conn
                    .lock()
                    .ok()
                    .and_then(|g| {
                        g.as_ref().map(|c| {
                            c.db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER).unwrap_or(false)
                        })
                    })
                    .unwrap_or(false);
                if triggers_enabled {
                    if uncommitted_indices.is_empty() {
                        Ok(())
                    } else {
                        let remaining: Vec<ProjectionJob> =
                            uncommitted_indices.iter().map(|&idx| jobs[idx].clone()).collect();
                        if let Ok(mut guard) = worker_conn.lock() {
                            if let Some(conn) = guard.as_mut() {
                                commit_projection_panic_failures_with_committer(
                                    &shared,
                                    conn,
                                    &remaining,
                                    worker_idx,
                                    Some(crate::projection_generation::TrustedCommitter::ProjectionWorker(
                                        worker_idx,
                                    )),
                                )
                            } else {
                                Err(rusqlite::Error::InvalidQuery)
                            }
                        } else {
                            Err(rusqlite::Error::InvalidQuery)
                        }
                    }
                } else {
                    Err(rusqlite::Error::InvalidQuery)
                }
            }
        };
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            observation.projection_result(
                &observed_cursors,
                commit_result.is_ok(),
                Some(worker_idx),
            );
            drop(observation);
            drop(observation_scope);
        }
        #[cfg(feature = "tracing-spans")]
        let _span = tracing::debug_span!(
            target: "fathomdb::projection",
            "projection_commit",
            jobs = jobs.len()
        )
        .entered();
        if let Err(err) = commit_result {
            // Host subscribers are arbitrary application code. Their panic must
            // not bypass the mandatory state cleanup below, or the durable
            // pending row would stay stranded in `in_flight` forever.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                report_projection_commit_failure(&shared, &err);
            }));
            #[cfg(any(test, feature = "test-hooks"))]
            if let Some((reported, release)) = shared
                .projection_commit_failure_pause
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                reported.wait();
                release.wait();
            }
        }

        if let Ok(mut state) = shared.state.lock() {
            state.active_jobs = state.active_jobs.saturating_sub(jobs.len());
            for job in &jobs {
                state.in_flight.remove(&job.cursor);
            }
            if !state.stopping {
                state.pending_scan = true;
            }
            shared.state_cvar.notify_all();
        }
    }
}

pub(crate) enum ProjectionOutcome {
    /// `blob` is the un-centered f32 BLOB persisted to
    /// `vector_default.embedding`. `bin_blob` is the (possibly centered)
    /// f32 BLOB fed to `vec_quantize_binary` for the sign-bit column.
    /// EU-5a2: `bin_blob == blob` unless the identity is MC-required
    /// AND a mean_vec is pinned.
    Success {
        cursor: u64,
        kind: String,
        blob: Vec<u8>,
        bin_blob: Vec<u8>,
        body_length: usize,
        byte_end: Option<usize>,
        generation_id: ProjectionGenerationId,
    },
    Failure {
        cursor: u64,
        failure_code: &'static str,
        generation_id: ProjectionGenerationId,
    },
    /// 0.8.20 Slice 20c fix-4 (codex §9 round 3 [P1]) — the ENVIRONMENT could
    /// not serve this row, as distinct from the embed FAILING. Records nothing
    /// at all: no `projection_failures` audit row and, decisively, **no
    /// terminal**. The row stays `terminal IS NULL`, i.e. PENDING, so the next
    /// session that DOES have an embedder picks it up through the ordinary
    /// scheduler — no graft path and no recovery machinery.
    ///
    /// The absent-embedder check, dispatch capacity waits interrupted by close,
    /// and dispatch cancellation all leave this same durable pending state.
    /// Provider failures and started timeouts instead use the retry budget.
    ///
    /// It carries NO cursor, deliberately: the other two variants carry one
    /// because they identify the row they are about to WRITE, and this variant
    /// writes nothing at all. A row's deferral is represented on disk by the
    /// continued ABSENCE of its `_fathomdb_projection_terminal` row, which is
    /// exactly the state it was already in.
    Deferred,
}

const EARLY_COMMIT_MIN_ITEMS: usize = 8;
const EARLY_COMMIT_INTERVAL: Duration = Duration::from_millis(50);

/// Partition `jobs` into exact-token-length micro-batches so every multi-row
/// batch has zero padding tokens, `group.len() <= max_batch`, and
/// `group.len() * token_len <= token_budget`. Buckets are ordered by ascending
/// token length while preserving FIFO index order within each bucket.
pub(crate) fn pack_exact_len_microbatches(
    jobs: &[ProjectionJob],
    token_lengths: &[usize],
    max_batch: usize,
    token_budget: usize,
) -> Vec<Vec<usize>> {
    debug_assert_eq!(jobs.len(), token_lengths.len());
    let mut buckets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (idx, &tok_len) in token_lengths.iter().enumerate() {
        buckets.entry(tok_len).or_default().push(idx);
    }
    let max_b = max_batch.max(1);
    let mut groups = Vec::new();
    for (tok_len, idxs) in buckets {
        let cap = (token_budget / tok_len.max(1)).clamp(1, max_b);
        for chunk in idxs.chunks(cap) {
            groups.push(chunk.to_vec());
        }
    }
    groups
}

fn commit_worker_outcomes(
    worker_conn: &Arc<Mutex<Option<Connection>>>,
    outcomes: &[ProjectionOutcome],
    shared: &ProjectionRuntimeShared,
    worker_idx: usize,
) -> rusqlite::Result<()> {
    let mut guard = worker_conn.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let connection = guard.as_mut().ok_or(rusqlite::Error::InvalidQuery)?;
    commit_projection_outcomes(
        connection,
        outcomes,
        shared,
        worker_idx,
        Some(crate::projection_generation::TrustedCommitter::ProjectionWorker(worker_idx)),
    )
}

fn flush_pending_commit(
    shared: &ProjectionRuntimeShared,
    worker_conn: &Arc<Mutex<Option<Connection>>>,
    worker_idx: usize,
    pending_commit: &mut Vec<(usize, ProjectionOutcome)>,
    uncommitted_indices: &mut Vec<usize>,
) -> rusqlite::Result<()> {
    if pending_commit.is_empty() {
        return Ok(());
    }
    // Restore original `jobs` (`write_cursor`) order before committing so
    // uncontended single-tx commits feed `MeanAccumulator` identically to `batch = 1`.
    pending_commit.sort_by_key(|(idx, _)| *idx);
    let committed_set: BTreeSet<usize> = pending_commit.iter().map(|(idx, _)| *idx).collect();
    let outcomes: Vec<ProjectionOutcome> =
        pending_commit.drain(..).map(|(_, outcome)| outcome).collect();
    commit_worker_outcomes(worker_conn, &outcomes, shared, worker_idx)?;
    uncommitted_indices.retain(|idx| !committed_set.contains(idx));
    Ok(())
}

fn run_projection_jobs_paced(
    shared: &ProjectionRuntimeShared,
    worker_conn: &Arc<Mutex<Option<Connection>>>,
    jobs: &[ProjectionJob],
    worker_idx: usize,
    uncommitted_indices: &mut Vec<usize>,
) -> rusqlite::Result<()> {
    let pacing = shared.cpu_pacing;
    let body_refs: Vec<&str> = jobs.iter().map(|job| job.body.as_str()).collect();
    let lengths = shared
        .token_lengths_fn()
        .and_then(|f| f(&body_refs).ok())
        .filter(|lens| lens.len() == jobs.len());
    let Some(token_lengths) = lengths else {
        // Defensive fallback on tokenizer error or mismatched length: per-row `embed()`.
        let outcomes: Vec<ProjectionOutcome> =
            jobs.iter().map(|job| run_projection_job(shared, job)).collect();
        commit_worker_outcomes(worker_conn, &outcomes, shared, worker_idx)?;
        uncommitted_indices.clear();
        return Ok(());
    };

    let groups =
        pack_exact_len_microbatches(jobs, &token_lengths, pacing.max_batch, pacing.token_budget);
    let total_groups = groups.len();
    let yield_max_wait = Duration::from_millis(pacing.yield_max_wait_ms);
    let mut pending_commit: Vec<(usize, ProjectionOutcome)> = Vec::with_capacity(jobs.len());
    let mut last_commit_at = Instant::now();

    'groups: for (group_pos, group) in groups.into_iter().enumerate() {
        if shared.state.lock().map(|state| state.stopping).unwrap_or(true) {
            break;
        }
        if pacing.yield_proj_to_fg
            && !shared.embed_dispatch.wait_for_foreground_idle(yield_max_wait, || {
                shared.state.lock().map(|state| state.stopping).unwrap_or(true)
            })
        {
            break;
        }

        if group.len() == 1 {
            let idx = group[0];
            let outcome = run_projection_job(shared, &jobs[idx]);
            let deferred = matches!(outcome, ProjectionOutcome::Deferred);
            pending_commit.push((idx, outcome));
            if deferred {
                break 'groups;
            }
        } else {
            let bodies: Vec<String> = group.iter().map(|&idx| jobs[idx].body.clone()).collect();
            let vectors = loop {
                #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                let observation = crate::slice30_observer::span("projection_embed_dispatch_wall");
                #[cfg(feature = "test-hooks")]
                let owner = Some(crate::embed_dispatch::d27_observation::Owner::Projection {
                    projection_cursors: group.iter().map(|&idx| jobs[idx].cursor).collect(),
                });
                #[cfg(feature = "test-hooks")]
                let result = crate::embed_dispatch::d27_observation::with_owner(owner, || {
                    shared
                        .embed_dispatch
                        .submit_projection_batch(bodies.clone())
                        .and_then(EmbedReply::wait)
                });
                #[cfg(not(feature = "test-hooks"))]
                let result = shared
                    .embed_dispatch
                    .submit_projection_batch(bodies.clone())
                    .and_then(EmbedReply::wait);
                #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                {
                    let group_cursors: Vec<u64> =
                        group.iter().map(|&idx| jobs[idx].cursor).collect();
                    observation.projection_result(&group_cursors, result.is_ok(), None);
                    drop(observation);
                }
                match result {
                    Ok(EmbedOutput::Projection(vectors)) => break Some(vectors),
                    Err(DispatchError::Saturated | DispatchError::QueuedExpired) => {
                        if !wait_for_projection_retry(shared, Duration::from_millis(25)) {
                            break 'groups;
                        }
                    }
                    Err(DispatchError::Closing | DispatchError::Cancelled) => {
                        break 'groups;
                    }
                    Err(DispatchError::Panic(payload)) => std::panic::resume_unwind(payload),
                    _ => {
                        for &idx in &group {
                            let outcome = run_projection_job(shared, &jobs[idx]);
                            let deferred = matches!(outcome, ProjectionOutcome::Deferred);
                            pending_commit.push((idx, outcome));
                            if deferred {
                                break 'groups;
                            }
                        }
                        break None;
                    }
                }
            };
            if let Some(vectors) = vectors {
                if vectors.len() != group.len() {
                    for &idx in &group {
                        let outcome = run_projection_job(shared, &jobs[idx]);
                        let deferred = matches!(outcome, ProjectionOutcome::Deferred);
                        pending_commit.push((idx, outcome));
                        if deferred {
                            break 'groups;
                        }
                    }
                } else {
                    for (&idx, projected) in group.iter().zip(vectors) {
                        let job = &jobs[idx];
                        let blob = encode_vector_blob(&projected.vector);
                        pending_commit.push((
                            idx,
                            ProjectionOutcome::Success {
                                cursor: job.cursor,
                                kind: job.kind.clone(),
                                bin_blob: blob.clone(),
                                blob,
                                body_length: job.body.len(),
                                byte_end: projected.byte_end,
                                generation_id: job.generation_id.clone(),
                            },
                        ));
                    }
                }
            }
        }

        let is_last_group = group_pos + 1 == total_groups;
        if !is_last_group
            && !pending_commit.is_empty()
            && shared.embed_dispatch.has_foreground_pending()
            && (pending_commit.len() >= EARLY_COMMIT_MIN_ITEMS
                || last_commit_at.elapsed() >= EARLY_COMMIT_INTERVAL)
        {
            flush_pending_commit(
                shared,
                worker_conn,
                worker_idx,
                &mut pending_commit,
                uncommitted_indices,
            )?;
            last_commit_at = Instant::now();
        }
    }

    flush_pending_commit(shared, worker_conn, worker_idx, &mut pending_commit, uncommitted_indices)
}

fn run_projection_jobs(
    shared: &ProjectionRuntimeShared,
    worker_conn: &Arc<Mutex<Option<Connection>>>,
    jobs: &[ProjectionJob],
    worker_idx: usize,
    uncommitted_indices: &mut Vec<usize>,
) -> rusqlite::Result<()> {
    if shared.has_embedder && shared.cpu_pacing.enabled && shared.has_token_lengths_fn() {
        return run_projection_jobs_paced(
            shared,
            worker_conn,
            jobs,
            worker_idx,
            uncommitted_indices,
        );
    }
    let outcomes = embed_projection_batch(shared, jobs);
    commit_worker_outcomes(worker_conn, &outcomes, shared, worker_idx)?;
    uncommitted_indices.clear();
    Ok(())
}

/// The optional batch fast path uses the same fixed provider slot and single
/// absolute deadline as per-row projection. A failed batch falls back to the
/// row retry policy after the dispatch reply is released.
fn projection_batch_enabled() -> bool {
    matches!(
        std::env::var("FATHOMDB_PROJECTION_BATCH").ok().as_deref(),
        Some("1") | Some("true") | Some("on")
    )
}

fn wait_for_projection_retry(shared: &ProjectionRuntimeShared, delay: Duration) -> bool {
    let deadline = Instant::now() + delay;
    let mut state = match shared.state.lock() {
        Ok(state) => state,
        Err(_) => return false,
    };
    loop {
        if state.stopping {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        state = match shared.state_cvar.wait_timeout(state, deadline.saturating_duration_since(now))
        {
            Ok((state, _)) => state,
            Err(_) => return false,
        };
    }
}

fn embed_projection_batch(
    shared: &ProjectionRuntimeShared,
    jobs: &[ProjectionJob],
) -> Vec<ProjectionOutcome> {
    let per_job = || jobs.iter().map(|job| run_projection_job(shared, job)).collect();
    if !shared.has_embedder || jobs.len() < 2 || !projection_batch_enabled() {
        return per_job();
    }
    let bodies: Vec<String> = jobs.iter().map(|job| job.body.clone()).collect();
    let vectors = loop {
        #[cfg(feature = "test-hooks")]
        let owner = Some(crate::embed_dispatch::d27_observation::Owner::Projection {
            projection_cursors: jobs.iter().map(|job| job.cursor).collect(),
        });
        #[cfg(feature = "test-hooks")]
        let result = crate::embed_dispatch::d27_observation::with_owner(owner, || {
            shared.embed_dispatch.submit_projection_batch(bodies.clone()).and_then(EmbedReply::wait)
        });
        #[cfg(not(feature = "test-hooks"))]
        let result = shared
            .embed_dispatch
            .submit_projection_batch(bodies.clone())
            .and_then(EmbedReply::wait);
        match result {
            Ok(EmbedOutput::Projection(vectors)) => break vectors,
            Err(DispatchError::Saturated | DispatchError::QueuedExpired) => {
                if !wait_for_projection_retry(shared, Duration::from_millis(25)) {
                    return jobs.iter().map(|_| ProjectionOutcome::Deferred).collect();
                }
            }
            Err(DispatchError::Closing | DispatchError::Cancelled) => {
                return jobs.iter().map(|_| ProjectionOutcome::Deferred).collect();
            }
            Err(DispatchError::Panic(payload)) => std::panic::resume_unwind(payload),
            _ => return per_job(),
        }
    };
    if vectors.len() != jobs.len() {
        return per_job();
    }
    jobs.iter()
        .zip(vectors)
        .map(|(job, projected)| {
            let blob = encode_vector_blob(&projected.vector);
            ProjectionOutcome::Success {
                cursor: job.cursor,
                kind: job.kind.clone(),
                bin_blob: blob.clone(),
                blob,
                body_length: job.body.len(),
                byte_end: projected.byte_end,
                generation_id: job.generation_id.clone(),
            }
        })
        .collect()
}

/// EU-5f — record every job in a panicked batch as a terminal projection
/// failure so the scheduler does not re-enqueue and re-panic on the same
/// cursors. Best-effort; runs after the worker caught a panic.
#[cfg(test)]
fn commit_projection_panic_failures(
    shared: &ProjectionRuntimeShared,
    connection: &mut Connection,
    jobs: &[ProjectionJob],
    worker_idx: usize,
) -> rusqlite::Result<()> {
    commit_projection_panic_failures_with_committer(shared, connection, jobs, worker_idx, None)
}

fn commit_projection_panic_failures_with_committer(
    shared: &ProjectionRuntimeShared,
    connection: &mut Connection,
    jobs: &[ProjectionJob],
    worker_idx: usize,
    committer: Option<crate::projection_generation::TrustedCommitter>,
) -> rusqlite::Result<()> {
    let outcomes: Vec<ProjectionOutcome> = jobs
        .iter()
        .map(|job| ProjectionOutcome::Failure {
            cursor: job.cursor,
            failure_code: "ProjectionPanic",
            generation_id: job.generation_id.clone(),
        })
        .collect();
    commit_projection_outcomes(connection, &outcomes, shared, worker_idx, committer)
}

/// Route a background projection-commit failure through the engine's existing
/// host subscriber path. A SQLite error retains its stable SQLite code; a
/// rusqlite-layer error is an engine storage failure rather than a fabricated
/// SQLite diagnostic.
fn report_projection_commit_failure(shared: &ProjectionRuntimeShared, err: &rusqlite::Error) {
    shared.counters.record_projection_commit_failure();
    let event = if let Some(code) = sqlite_extended_code_name(err) {
        lifecycle::Event {
            phase: lifecycle::Phase::Failed,
            source: lifecycle::EventSource::SqliteInternal,
            category: lifecycle::EventCategory::Error,
            code: Some(code),
        }
    } else {
        lifecycle::Event {
            phase: lifecycle::Phase::Failed,
            source: lifecycle::EventSource::Engine,
            category: lifecycle::EventCategory::Error,
            code: Some("StorageError"),
        }
    };
    shared.subscribers.dispatch(&event);
}

fn run_projection_job(shared: &ProjectionRuntimeShared, job: &ProjectionJob) -> ProjectionOutcome {
    // 0.8.20 Slice 20c fix-4 (codex §9 round 3 [P1]) — an ABSENT embedder is an
    // ENVIRONMENT fact, not an embed failure, and it CANNOT appear mid-job:
    // `ProjectionRuntimeShared::embedder` is fixed for the whole session. So for a
    // NODE row the whole retry ladder (0 + 1 + 4 + 16 s) can only reach a
    // conclusion that was already knowable at entry — answer it NOW, with the
    // NON-TERMINAL `Deferred`: no audit row, no terminal, and therefore a write
    // the next live-embedder session can still recover.
    //
    // That is codex's finding. With the kind already ENROLLED, the shipped
    // `'failed'` terminal was PERMANENT (nothing reopens one, and nothing should:
    // re-enqueueing one would loop a genuinely-failing row forever), so the write
    // was lost while `dense_readiness` read `ready`.
    //
    // `projection_dispatcher_loop` already declines to dispatch node jobs in a
    // no-embedder session — it must, or the still-pending row would be re-scanned
    // in a hot loop. This check is the LOCAL backstop for the same invariant:
    // whatever reaches a worker with no embedder must not be TERMINATED. Keeping
    // the invariant beside the code that would otherwise write the terminal is
    // what makes it hold if that dispatcher-side filter is ever loosened.
    //
    // EDGE rows deliberately fall THROUGH to the shipped path, ladder and all.
    // `'edge_fact'` is auto-registered by the edge write itself, UN-gated on the
    // embedder (`project_canonical_edge_row`, G11 — see the note in
    // `batch_vector_kinds_needing_enrolment`), so an edge body written with no embedder is
    // outstanding the moment it lands. Deferring it would leave `drain` and
    // `excise_source` returning `EngineError::Scheduler` on paths with nothing to
    // do with the dense arm (MEASURED: 4 shipped tests across
    // `tc31_source_id_on_every_hit`, `provenance_mandatory` and
    // `multidoc_extractor_provenance`). Making edges recoverable needs their
    // enrolment gated the way fix-2 gated node kinds — reported as OOS-13, and
    // outside codex's finding, which is the node path.
    //
    // Their LADDER is left alone for a second, separately MEASURED reason:
    // shortening it makes the worker's terminal-commit land while a caller's own
    // write is still open, which used to trip the governed write-race. Measured on
    // `consolidate_provider` under 6-way concurrency: 0/48 failures with the
    // ladder, 8/48 without. Left byte-for-byte as shipped; the ladder length is
    // reported as OOS-17 rather than newly exposed by a fix round.
    //
    // 0.8.20 Slice 21 (TC-57) — this note used to name that race
    // `SQLITE_BUSY_SNAPSHOT` and call it PRE-EXISTING. Both are corrected: the
    // characterized mechanism is plain `SQLITE_BUSY` (5) on a read→write lock
    // PROMOTION, with the busy handler invoked ZERO times (SQLite skips it for
    // deadlock avoidance), so no `busy_timeout` could absorb it;
    // `SQLITE_BUSY_SNAPSHOT` (517) is only a second, narrower exit of the same
    // shape. And the race is FIXED — `commit_batch` now takes `BEGIN IMMEDIATE`
    // (see the note there), so the governed path never promotes. The 0/48-vs-8/48
    // measurement above stands as the reason not to shorten the ladder, but it is
    // no longer load-bearing for correctness of the governed write path.
    if !shared.has_embedder && job.kind != EDGE_FACT_KIND {
        return ProjectionOutcome::Deferred;
    }
    let delays = shared.retry_delays_ms.lock().map(|delays| delays.clone()).unwrap_or_default();
    let mut spent_attempts = 0_usize;
    let mut retry_delay_due = false;
    let mut last_code = "EmbedderError";
    loop {
        if retry_delay_due {
            if !wait_for_projection_retry(shared, Duration::from_millis(delays[spent_attempts - 1]))
            {
                return ProjectionOutcome::Deferred;
            }
            retry_delay_due = false;
        }
        if shared.state.lock().map(|state| state.stopping).unwrap_or(true) {
            return ProjectionOutcome::Deferred;
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let observation = crate::slice30_observer::span("projection_embed_dispatch_wall");
        #[cfg(feature = "test-hooks")]
        let result = crate::embed_dispatch::d27_observation::with_owner(
            Some(crate::embed_dispatch::d27_observation::Owner::Projection {
                projection_cursors: vec![job.cursor],
            }),
            || shared.embed_dispatch.submit_projection(job.body.clone()).and_then(EmbedReply::wait),
        );
        #[cfg(not(feature = "test-hooks"))]
        let result =
            shared.embed_dispatch.submit_projection(job.body.clone()).and_then(EmbedReply::wait);
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            observation.projection_result(&[job.cursor], result.is_ok(), None);
            drop(observation);
        }
        let mut byte_end = None;
        let vector = match result {
            Ok(EmbedOutput::Projection(mut rows)) => {
                let row = rows.pop().expect("single projection output");
                byte_end = row.byte_end;
                row.vector
            }
            Err(DispatchError::Saturated | DispatchError::QueuedExpired) => {
                if !wait_for_projection_retry(shared, Duration::from_millis(25)) {
                    return ProjectionOutcome::Deferred;
                }
                continue;
            }
            Err(DispatchError::Closing | DispatchError::Cancelled) => {
                return ProjectionOutcome::Deferred;
            }
            Err(DispatchError::Panic(payload)) => std::panic::resume_unwind(payload),
            Err(DispatchError::NotConfigured) => {
                last_code = "EmbedderNotConfiguredError";
                Vec::new()
            }
            Err(DispatchError::InvalidOutput) => {
                last_code = "EmbedderDimensionMismatchError";
                Vec::new()
            }
            Err(DispatchError::StartedTimeout) => {
                last_code = "EmbedderError";
                Vec::new()
            }
            // A CUDA pool kind records its own stable code and keeps the
            // retry ladder; every other provider failure is `EmbedderError`.
            Err(DispatchError::Provider(error)) => {
                last_code = crate::embedding::map_runtime_embedder_error(error).stable_code();
                Vec::new()
            }
            Ok(EmbedOutput::Batch(_) | EmbedOutput::One(_)) => {
                unreachable!("projection returned foreground output")
            }
        };
        if vector.is_empty() {
            if spent_attempts >= delays.len() {
                break;
            }
            spent_attempts += 1;
            retry_delay_due = true;
            continue;
        }
        if u32::try_from(vector.len()).unwrap_or(u32::MAX) != shared.embedder_identity.dimension {
            last_code = "EmbedderDimensionMismatchError";
            if spent_attempts >= delays.len() {
                break;
            }
            spent_attempts += 1;
            retry_delay_due = true;
            continue;
        }

        let blob = encode_vector_blob(&vector);
        // EU-5a2 mean-centering apply path (projection write side). The
        // f32 BLOB persisted is ALWAYS un-centered; `bin_blob` carries
        // the (possibly centered) f32 fed to `vec_quantize_binary`. The
        // centering decision is finalized in `commit_projection_outcomes`
        // where the writer connection is in-hand and the read of
        // `_fathomdb_embedder_profiles.mean_vec` is in the same tx as
        // the INSERT. NoopEmbedder (EU-5a2's only live identity) is not
        // MC-required, so `bin_blob == blob` throughout EU-5a2.
        let bin_blob = blob.clone();
        return ProjectionOutcome::Success {
            cursor: job.cursor,
            kind: job.kind.clone(),
            blob,
            bin_blob,
            body_length: job.body.len(),
            byte_end,
            generation_id: job.generation_id.clone(),
        };
    }

    ProjectionOutcome::Failure {
        cursor: job.cursor,
        failure_code: last_code,
        generation_id: job.generation_id.clone(),
    }
}

/// 0.8.20 Slice 20 fix-1 (codex §9 [P2]) — the ONE definition of "a canonical
/// EDGE row the vector pipeline still owes an embed for".
///
/// Two call sites must agree on this predicate and had drifted:
///
/// - [`next_pending_projection_jobs`] — the SCHEDULER, and therefore the
///   authority on what will actually be embedded. It joins
///   `_fathomdb_vector_kinds` on `'edge_fact'`, so an edge body is only ever
///   scheduled when that kind is registered.
/// - [`connection_has_pending_projection_work`] — the PROBE behind
///   `drain`/`wait_for_idle` and, since this slice, `dense_readiness`. It
///   omitted that join.
///
/// The consequence of the drift: a live edge body written while `edge_fact` was
/// not a registered vector kind (e.g. edges carried forward from before the G11
/// edge-vector pipeline, which is what auto-registers the kind) counted as
/// outstanding work the scheduler would NEVER take. `dense_readiness` reported
/// `embedding` forever and `drain` could never report idle — both the mirror
/// image of R-20-DR's property. Building both edge arms from this one fragment
/// makes a repeat drift unrepresentable.
///
/// Emits the `FROM`/`JOIN` clauses plus the shared `WHERE` predicates, with the
/// edge table aliased `ce` and the projection terminal aliased `pt`; `now_idx`
/// is the 1-based bind index of the `:now` seam that [`edge_validity_sql`]
/// consumes. Callers may append further `AND` predicates.
///
/// **The one predicate deliberately NOT shared** is the scheduler's
/// `write_cursor > :cursor` watermark filter, which the scheduler appends and
/// the probe must not: per the G11 (Slice 15) fix-1 note on the probe, the
/// probe has to see edge bodies left un-projected BELOW the watermark when the
/// engine closed mid-flight, or `drain` would report idle with edge vectors
/// still missing on reopen. That asymmetry is intentional and load-bearing; the
/// row-eligibility predicates above are not, and are shared.
fn pending_edge_projection_from_where(now_idx: usize) -> String {
    format!(
        "FROM _fathomdb_vector_kinds
         CROSS JOIN canonical_edges ce INDEXED BY canonical_edges_write_cursor_body_idx
         LEFT JOIN _fathomdb_projection_terminal pt
           ON pt.write_cursor = ce.write_cursor
         WHERE _fathomdb_vector_kinds.kind = 'edge_fact'
           AND ce.body IS NOT NULL
           {}
           AND pt.write_cursor IS NULL",
        edge_validity_sql("ce", now_idx)
    )
}

const PROJECTION_CANDIDATE_PAGE: usize = 256;

// Each arm must stream its write_cursor index and stop after one page of
// matching rows. The outer sort then receives at most two pages; an outer
// LIMIT alone sorts the whole pending backlog on every scan. Predicates may
// still reject arbitrarily many index entries before an arm fills its page.
pub(crate) fn candidate_page_sql() -> String {
    format!(
        "SELECT pending.write_cursor,pending.kind FROM (
           SELECT * FROM (SELECT n.write_cursor,n.kind
           FROM canonical_nodes n
           JOIN _fathomdb_vector_kinds vk ON vk.kind=n.kind
           LEFT JOIN _fathomdb_projection_terminal pt ON pt.write_cursor=n.write_cursor
           WHERE n.write_cursor>?1 AND (?2 IS NULL OR n.write_cursor<=?2)
             AND pt.write_cursor IS NULL
           ORDER BY n.write_cursor LIMIT {PROJECTION_CANDIDATE_PAGE})
           UNION ALL
           SELECT * FROM (SELECT ce.write_cursor,'edge_fact'
           {}
             AND ce.write_cursor>?1 AND (?2 IS NULL OR ce.write_cursor<=?2)
           ORDER BY ce.write_cursor LIMIT {PROJECTION_CANDIDATE_PAGE})
         ) AS pending ORDER BY pending.write_cursor LIMIT {PROJECTION_CANDIDATE_PAGE}",
        pending_edge_projection_from_where(3),
    )
}

pub(crate) fn scheduler_scan_sql() -> String {
    format!(
        "SELECT pending.write_cursor, pending.kind, pending.body, current.generation_id FROM (
             SELECT * FROM (SELECT canonical_nodes.write_cursor AS write_cursor,
                    canonical_nodes.kind AS kind,
                    canonical_nodes.body AS body
             FROM canonical_nodes
             JOIN _fathomdb_vector_kinds
               ON _fathomdb_vector_kinds.kind = canonical_nodes.kind
             LEFT JOIN _fathomdb_projection_terminal
               ON _fathomdb_projection_terminal.write_cursor = canonical_nodes.write_cursor
             WHERE canonical_nodes.write_cursor > ?1
               AND _fathomdb_projection_terminal.write_cursor IS NULL
             ORDER BY canonical_nodes.write_cursor LIMIT {PROJECTION_CANDIDATE_PAGE})

             UNION ALL

             SELECT * FROM (SELECT ce.write_cursor AS write_cursor,
                    'edge_fact' AS kind,
                    ce.body AS body
             {edge_arm}
               AND ce.write_cursor > ?1
             ORDER BY ce.write_cursor LIMIT {PROJECTION_CANDIDATE_PAGE})
         ) AS pending
         CROSS JOIN _fathomdb_projection_generation_current AS current
         WHERE current.singleton=1
         ORDER BY pending.write_cursor
         LIMIT {PROJECTION_CANDIDATE_PAGE}",
        // The persisted projection cursor remains the healthy fast path. TC-33:
        // `?1` is the page cursor and the edge validity instant binds at `?2`.
        edge_arm = pending_edge_projection_from_where(2),
    )
}

#[cfg(feature = "test-hooks")]
impl Engine {
    /// Slice 30 (`W30-4`) test seam — return `EXPLAIN QUERY PLAN` lines for both
    /// `candidate_page_sql()` (backing `pending_projection_members_in_range`,
    /// `first_pending_projection_member_in_range`, `lowest_pending_projection_member_at_or_below`,
    /// and `connection_has_pending_projection_work`) and `scheduler_scan_sql()`.
    #[doc(hidden)]
    pub fn explain_pending_edge_projection_for_test(
        &self,
    ) -> Result<(Vec<String>, Vec<String>), EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        let explain =
            |sql: &str, params: &[rusqlite::types::Value]| -> Result<Vec<String>, EngineError> {
                let mut stmt = connection
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                    .map_err(|_| EngineError::Storage)?;
                let rows = stmt
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        Ok(format!(
                            "{}|{}|{}",
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(3)?
                        ))
                    })
                    .map_err(|_| EngineError::Storage)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| EngineError::Storage)
            };
        let cand_plan = explain(
            &candidate_page_sql(),
            &[
                rusqlite::types::Value::Integer(0),
                rusqlite::types::Value::Null,
                rusqlite::types::Value::Integer(1_750_000_000),
            ],
        )?;
        let sched_plan = explain(
            &scheduler_scan_sql(),
            &[rusqlite::types::Value::Integer(0), rusqlite::types::Value::Integer(1_750_000_000)],
        )?;
        Ok((cand_plan, sched_plan))
    }
}

fn pending_projection_candidate_page(
    connection: &Connection,
    after_cursor: u64,
    through_cursor: Option<u64>,
    effective_at: i64,
) -> rusqlite::Result<Vec<(u64, String)>> {
    let sql = candidate_page_sql();
    connection
        .prepare_cached(&sql)?
        .query_map(params![after_cursor, through_cursor, effective_at], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
}

fn pending_projection_members_in_range(
    connection: &Connection,
    after_cursor: u64,
    through_cursor: Option<u64>,
    effective_at: i64,
) -> rusqlite::Result<Vec<(u64, String)>> {
    let mut members = Vec::new();
    let mut page_cursor = after_cursor;
    loop {
        let page = pending_projection_candidate_page(
            connection,
            page_cursor,
            through_cursor,
            effective_at,
        )?;
        let page_len = page.len();
        for (cursor, kind) in page {
            page_cursor = cursor;
            if projection_generation::dense_member_kind_at(connection, cursor, effective_at)
                .map_err(|_| rusqlite::Error::InvalidQuery)?
                .as_deref()
                == Some(kind.as_str())
            {
                members.push((cursor, kind));
            }
        }
        if page_len < PROJECTION_CANDIDATE_PAGE {
            break;
        }
    }
    Ok(members)
}

fn first_pending_projection_member_in_range(
    connection: &Connection,
    after_cursor: u64,
    through_cursor: Option<u64>,
    effective_at: i64,
) -> rusqlite::Result<Option<(u64, String)>> {
    let mut page_cursor = after_cursor;
    loop {
        let page = pending_projection_candidate_page(
            connection,
            page_cursor,
            through_cursor,
            effective_at,
        )?;
        let page_len = page.len();
        for (cursor, kind) in page {
            page_cursor = cursor;
            if projection_generation::dense_member_kind_at(connection, cursor, effective_at)
                .map_err(|_| rusqlite::Error::InvalidQuery)?
                .as_deref()
                == Some(kind.as_str())
            {
                return Ok(Some((cursor, kind)));
            }
        }
        if page_len < PROJECTION_CANDIDATE_PAGE {
            return Ok(None);
        }
    }
}

fn lowest_pending_projection_member_at_or_below(
    connection: &Connection,
    watermark: u64,
    effective_at: i64,
) -> rusqlite::Result<Option<u64>> {
    if watermark == 0 {
        return Ok(None);
    }
    Ok(first_pending_projection_member_in_range(connection, 0, Some(watermark), effective_at)?
        .map(|(cursor, _)| cursor))
}

/// The SCHEDULER's scan: the next `max_jobs` pending projection jobs in
/// `write_cursor` order.
///
/// `dense_arm_live` is `ProjectionRuntimeShared::embedder.is_some()`, read once
/// per dispatcher because it is fixed for the session's lifetime.
///
/// # No configured embedder
///
/// A session with no configured runtime does not dispatch either node or edge
/// embedding jobs. Dispatching an edge into the retry ladder used to record a
/// durable `failed` terminal, contradicting Slice 30's immediate
/// `FDB_EMBEDDER_REQUIRED` configuration feedback and losing work that a later
/// configured session must be able to complete. The durable rows stay pending;
/// `drain` names the configuration error and an erasure verb can remove them.
fn next_pending_projection_jobs(
    connection: &Connection,
    in_flight: &BTreeSet<u64>,
    max_jobs: usize,
    dense_arm_live: bool,
    attribution: &Arc<WalAttributionCollector>,
    dispatcher_idx: usize,
) -> rusqlite::Result<Vec<ProjectionJob>> {
    if max_jobs == 0 || !dense_arm_live {
        return Ok(Vec::new());
    }
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let ticket = crate::slice30_observer::projection_admission(attribution);
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let _observation_scope =
        crate::slice30_observer::enter_projection(attribution, ticket.as_ref());
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let observation = crate::slice30_observer::span("projection_scan");
    let result = (|| {
        let effective_at = current_epoch_seconds();
        let persisted_cursor = load_projection_cursor(connection)?;
        // G11 (Slice 15) — UNION extends the projection queue to include edge bodies.
        // Edge bodies use kind `'edge_fact'` so `resolve_source_type` maps them to
        // `source_type = 'edge_fact'` in `vector_default` (partition correctness).
        // The UNION is ordered by write_cursor so projection proceeds in
        // insertion order across nodes and edges.
        //
        let sql = scheduler_scan_sql();
        let mut statement = connection.prepare_cached(&sql)?;
        // SQLite starts the implicit read transaction at statement execution; do
        // not call this a transaction before `query_map` succeeds.
        let _activity = WalAttributionActivity::begin(
            Arc::clone(attribution),
            WalAttributionRole::ProjectionDispatcher,
            dispatcher_idx,
            "snapshot_acquired",
        );
        let mut scan_cursor = persisted_cursor;
        let mut checked_below_watermark = false;
        loop {
            let mut jobs = Vec::with_capacity(max_jobs);
            let mut after_cursor = scan_cursor;
            loop {
                let page = statement
                    .query_map(params![after_cursor, effective_at], |row| {
                        let generation_id =
                            projection_generation::parse_persisted_generation_id(row.get(3)?)
                                .map_err(|_| rusqlite::Error::InvalidQuery)?;
                        Ok(ProjectionJob {
                            cursor: row.get(0)?,
                            kind: row.get(1)?,
                            body: row.get(2)?,
                            generation_id,
                            #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                            observation: ticket.clone(),
                        })
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                let page_len = page.len();
                let mut superseded_to_terminalize: Vec<u64> = Vec::new();
                for job in page {
                    after_cursor = job.cursor;
                    if in_flight.contains(&job.cursor) {
                        continue;
                    }
                    if projection_generation::dense_member_kind_at(
                        connection,
                        job.cursor,
                        effective_at,
                    )
                    .map_err(|_| rusqlite::Error::InvalidQuery)?
                    .as_deref()
                        != Some(job.kind.as_str())
                    {
                        if crate::vector_storage::active_only_superseded_owner_for_cursor(
                            connection, job.cursor,
                        )?
                        .is_some()
                            && crate::projection_commit::terminal_state_for_cursor(
                                connection, job.cursor,
                            )?
                            .is_none()
                        {
                            superseded_to_terminalize.push(job.cursor);
                        }
                        continue;
                    }
                    jobs.push(job);
                    if jobs.len() >= max_jobs {
                        break;
                    }
                }
                if !superseded_to_terminalize.is_empty() {
                    let tx = crate::frozen_read::begin_visibility_writer(connection)?;
                    for cursor in superseded_to_terminalize {
                        if crate::projection_commit::terminal_state_for_cursor(&tx, cursor)?
                            .is_none()
                            && crate::vector_storage::active_only_superseded_owner_for_cursor(
                                &tx, cursor,
                            )?
                            .is_some()
                        {
                            if !crate::projection_commit::projection_physical_tuple_is_empty(
                                &tx, cursor,
                            )? {
                                return Err(crate::projection_commit::projection_tuple_corruption());
                            }
                            crate::projection_commit::record_projection_terminal(
                                &tx,
                                cursor,
                                "up_to_date",
                                crate::ProjectionTerminalOwnerKind::Canonical,
                            )?;
                        }
                    }
                    advance_projection_cursor(&tx)?;
                    tx.commit()?;
                }
                if jobs.len() >= max_jobs {
                    return Ok(jobs);
                }
                if page_len < PROJECTION_CANDIDATE_PAGE {
                    break;
                }
            }
            if !jobs.is_empty() || checked_below_watermark {
                return Ok(jobs);
            }
            checked_below_watermark = true;
            let Some(cursor) = lowest_pending_projection_member_at_or_below(
                connection,
                persisted_cursor,
                effective_at,
            )?
            else {
                return Ok(Vec::new());
            };
            scan_cursor = cursor.saturating_sub(1);
            if scan_cursor < persisted_cursor {
                let tx = crate::frozen_read::begin_visibility_writer(connection)?;
                store_projection_cursor(&tx, scan_cursor)?;
                tx.commit()?;
            }
        }
    })();
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    if ticket.is_some() {
        observation.projection_result(
            &result
                .as_ref()
                .map(|jobs| jobs.iter().map(|job| job.cursor).collect::<Vec<_>>())
                .unwrap_or_default(),
            result.is_ok(),
            Some(dispatcher_idx),
        );
    }
    result
}

pub(crate) fn database_has_pending_projection_work(
    path: &Path,
    sync_mode: SyncMode,
    wal_replication_mode: WalReplicationMode,
    #[cfg(any(test, feature = "test-hooks"))] managed_connections: &Arc<ManagedConnectionRegistry>,
) -> rusqlite::Result<bool> {
    let connection = open_runtime_connection(
        path,
        sync_mode,
        wal_replication_mode,
        #[cfg(any(test, feature = "test-hooks"))]
        ManagedConnectionCategory::RuntimeProbe,
        #[cfg(any(test, feature = "test-hooks"))]
        managed_connections,
    )?;
    connection_has_pending_projection_work(&connection)
}

/// 0.8.20 Slice 20 (R-20-DR) — the body of
/// [`database_has_pending_projection_work`], lifted so it can also run on a
/// connection the caller ALREADY holds (the engine's own connection, inside
/// [`Engine::read_projections`]) instead of opening a runtime connection from a
/// path. Both callers run the same two arms and the same predicates — which is
/// the point. Readiness and `drain`/`wait_for_idle` must key off ONE definition
/// of "outstanding embed", or readiness could report `ready` for work `drain`
/// still waits on.
///
/// fix-1 (codex §9 [P2]) — the edge arm is no longer a hand-copied mirror of
/// the scheduler's: both are built from
/// [`pending_edge_projection_from_where`]. The copy had lost the
/// `_fathomdb_vector_kinds` join, so this probe reported permanent pending work
/// for edge bodies the scheduler would never schedule. That was PRE-EXISTING —
/// it reached `Engine::drain` through `wait_for_idle` before readiness existed.
pub(crate) fn connection_has_pending_projection_work(
    connection: &Connection,
) -> rusqlite::Result<bool> {
    // G11 (Slice 15) fix-1 [P2] — also check canonical_edges for edge bodies
    // that were not projected before the engine closed. Without this check,
    // drain() returns idle while edge vectors remain unembedded on reopen.
    // 0.8.12 Slice A (R-CON-2 named default-ON blocker; Slice-20 codex §9
    // [P2]) — also exclude t_invalid-excluded (recency-consolidated) edges,
    // mirroring `next_pending_projection_jobs`'s edge arm. Required: without
    // this mirror, a rebuild-truncated t_invalid edge that
    // `next_pending_projection_jobs` now correctly skips would never gain a
    // `_fathomdb_projection_terminal` row, so this probe would flag it as
    // phantom-pending forever and `drain()`/`wait_for_idle` would hang.
    // Slice-20 fix-1 [P2]: the mirror is now STRUCTURAL — the arm is built from
    // `pending_edge_projection_from_where`, the same fragment the scheduler
    // uses — because the hand-copied mirror had already lost the
    // `_fathomdb_vector_kinds` join and produced exactly the phantom-pending
    // hang described above for edge bodies under an unregistered `edge_fact`.
    let effective_at = current_epoch_seconds();
    let watermark = load_projection_cursor(connection)?;
    if first_pending_projection_member_in_range(connection, watermark, None, effective_at)?
        .is_some()
    {
        return Ok(true);
    }
    Ok(lowest_pending_projection_member_at_or_below(connection, watermark, effective_at)?.is_some())
}

/// One pure, count-preserving view of the projection rows that are presently
/// eligible for embedding. It shares the scheduler and drain predicates, so a
/// readiness report never names work that `drain` does not wait for.
pub(crate) fn pending_embedding_work(
    connection: &Connection,
) -> rusqlite::Result<Vec<(String, u64)>> {
    let effective_at = current_epoch_seconds();
    let watermark = load_projection_cursor(connection)?;
    let mut rows = pending_projection_members_in_range(connection, watermark, None, effective_at)?;
    rows.extend(pending_projection_members_in_range(connection, 0, Some(watermark), effective_at)?);
    let mut counts = BTreeMap::<String, u64>::new();
    for (_, kind) in rows {
        let count = counts.entry(kind).or_default();
        *count = count.saturating_add(1);
    }
    Ok(counts.into_iter().collect())
}

#[cfg(test)]
#[test]
fn dispatcher_cursor_repair_refuses_committed_armed_visibility() {
    let dir = tempfile::tempdir().unwrap();
    let opened = Engine::open(dir.path().join("dispatcher-admission.sqlite")).unwrap();
    let guard = opened.engine.connection.lock().unwrap();
    let connection = guard.as_ref().unwrap();
    connection
        .execute_batch(
            "INSERT INTO canonical_nodes(write_cursor,kind,body,source_id)
         VALUES(1,'doc','pending','test:s95-dispatcher');",
        )
        .unwrap();
    crate::projection_registry::register_vector_kind(connection, "doc").unwrap();
    store_projection_cursor(connection, 5).unwrap();
    assert_eq!(
        lowest_pending_projection_member_at_or_below(connection, 5, current_epoch_seconds())
            .unwrap(),
        Some(1)
    );
    let clean = next_pending_projection_jobs(
        connection,
        &BTreeSet::new(),
        1,
        true,
        &opened.engine.projection_runtime.shared.wal_attribution,
        0,
    )
    .unwrap();
    assert_eq!(clean.iter().map(|job| job.cursor).collect::<Vec<_>>(), vec![1]);
    assert_eq!(load_projection_cursor(connection).unwrap(), 0);
    store_projection_cursor(connection, 5).unwrap();
    connection.execute("UPDATE _fathomdb_read_visibility_state SET coalescing=1", []).unwrap();
    let changes = connection.total_changes();
    let result = next_pending_projection_jobs(
        connection,
        &BTreeSet::new(),
        1,
        true,
        &opened.engine.projection_runtime.shared.wal_attribution,
        0,
    );
    assert!(result.is_err(), "dispatcher admitted a durable cursor repair while armed");
    assert_eq!(load_projection_cursor(connection).unwrap(), 5);
    assert_eq!(connection.total_changes(), changes);
}

#[cfg(test)]
mod s53_pacing_tests {
    use super::*;
    use crate::embed_dispatch::CpuDispatchPacing;
    use crate::projection_runtime::{CpuBatchPacingConfig, ProjectionRuntimeState, TokenLengthFn};
    use fathomdb_embedder_api::{EmbedderError, Vector};
    use proptest::prelude::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn make_job(cursor: u64, body: &str) -> ProjectionJob {
        ProjectionJob {
            cursor,
            kind: "doc".to_string(),
            body: body.to_string(),
            generation_id: ProjectionGenerationId::new(
                "pgen1:deadbeefdeadbeefdeadbeefdeadbeef".to_string(),
            )
            .expect("gen id"),
            #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
            observation: None,
        }
    }

    #[test]
    fn pack_exact_len_microbatches_invariants() {
        let mut runner = proptest::test_runner::TestRunner::default();
        let strategy = (prop::collection::vec(1usize..=600, 0..=64), 1usize..=16, 1usize..=1024);
        runner
            .run(&strategy, |(lens, max_batch, token_budget)| {
                let jobs: Vec<ProjectionJob> = lens
                    .iter()
                    .enumerate()
                    .map(|(i, _)| make_job((i + 1) as u64, &format!("body-{i}")))
                    .collect();
                let groups = pack_exact_len_microbatches(&jobs, &lens, max_batch, token_budget);

                let mut seen = vec![false; jobs.len()];
                for group in &groups {
                    prop_assert!(!group.is_empty());
                    prop_assert!(group.len() <= max_batch);
                    let first_len = lens[group[0]];
                    if group.len() >= 2 {
                        for &idx in group {
                            prop_assert_eq!(
                                lens[idx],
                                first_len,
                                "all rows in multi-item batch must share exact token length"
                            );
                        }
                        prop_assert!(group.len() * first_len <= token_budget);
                    }
                    for &idx in group {
                        prop_assert!(!seen[idx], "duplicate job index {idx}");
                        seen[idx] = true;
                    }
                }
                prop_assert!(seen.into_iter().all(|v| v), "bijection over 0..jobs.len()");
                Ok(())
            })
            .expect("pack_exact_len_microbatches invariants");
    }

    #[test]
    fn pack_exact_len_microbatches_emits_singleton_when_len_exceeds_budget() {
        let jobs = vec![make_job(1, "a"), make_job(2, "b"), make_job(3, "c")];
        let lens = vec![512, 512, 16];
        let groups = pack_exact_len_microbatches(&jobs, &lens, 8, 256);
        assert_eq!(groups, vec![vec![2], vec![0], vec![1]]);
    }

    #[test]
    fn cpu_pacing_config_defaults_kill_switch_and_bounds() {
        // Phase-1 qualification default is enabled = false when env unset.
        let default_cfg = CpuBatchPacingConfig::resolve_for_cpu_with_env(5, true, |_| None);
        assert!(!default_cfg.enabled);
        assert_eq!(default_cfg.dispatch_pacing(), CpuDispatchPacing::disabled());

        // Missing token_lengths_fn (CUDA / readonly / None / test embedder) stays disabled even if env=1.
        let no_tok = CpuBatchPacingConfig::resolve_for_cpu_with_env(5, false, |k| {
            (k == "FATHOMDB_CPU_PACING").then(|| "1".to_string())
        });
        assert!(!no_tok.enabled);

        // Kill-switch = 0 forces disabled.
        let killed = CpuBatchPacingConfig::resolve_for_cpu_with_env(5, true, |k| match k {
            "FATHOMDB_CPU_PACING" => Some("0".to_string()),
            _ => None,
        });
        assert!(!killed.enabled);

        // Enabled with out-of-range/invalid overrides clamps safely without panicking or zeroing.
        let enabled = CpuBatchPacingConfig::resolve_for_cpu_with_env(5, true, |k| match k {
            "FATHOMDB_CPU_PACING" => Some("1".to_string()),
            "FATHOMDB_PROJECTION_MAX_ACTIVE" => Some("0".to_string()),
            "FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG" => Some("999".to_string()),
            "FATHOMDB_PROJECTION_MAX_BATCH" => Some("999".to_string()),
            "FATHOMDB_PROJECTION_TOKEN_BUDGET" => Some("bad".to_string()),
            "FATHOMDB_PROJECTION_YIELD_MAX_MS" => Some("5000".to_string()),
            _ => None,
        });
        assert!(enabled.enabled);
        assert!(enabled.priority_fg);
        assert!(enabled.yield_proj_to_fg);
        assert_eq!(enabled.max_active_proj, 1);
        assert_eq!(enabled.max_consecutive_fg, 64);
        assert_eq!(enabled.max_batch, PROJECTION_COMMIT_BATCH);
        assert_eq!(enabled.token_budget, 256);
        assert_eq!(enabled.yield_max_wait_ms, 1000);
        assert_eq!(enabled.proj_queue_capacity, 10);
    }

    type FgHoldGate = (mpsc::Sender<()>, Mutex<Option<mpsc::Receiver<()>>>);

    struct CountingTestEmbedder {
        single_calls: AtomicUsize,
        batch_calls: AtomicUsize,
        panic_on_prefix: Option<String>,
        hold_fg: Option<FgHoldGate>,
    }

    impl CountingTestEmbedder {
        fn new(panic_on_prefix: Option<&str>) -> Arc<Self> {
            Arc::new(Self {
                single_calls: AtomicUsize::new(0),
                batch_calls: AtomicUsize::new(0),
                panic_on_prefix: panic_on_prefix.map(ToOwned::to_owned),
                hold_fg: None,
            })
        }

        fn with_fg_hold(
            panic_on_prefix: Option<&str>,
        ) -> (Arc<Self>, mpsc::Receiver<()>, mpsc::Sender<()>) {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let emb = Arc::new(Self {
                single_calls: AtomicUsize::new(0),
                batch_calls: AtomicUsize::new(0),
                panic_on_prefix: panic_on_prefix.map(ToOwned::to_owned),
                hold_fg: Some((entered_tx, Mutex::new(Some(release_rx)))),
            });
            (emb, entered_rx, release_tx)
        }
    }

    impl Embedder for CountingTestEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("s53-test-emb", "rev-1", 4)
        }

        fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
            if text == "HOLD_FG" {
                if let Some((tx, rx)) = &self.hold_fg {
                    let _ = tx.send(());
                    if let Some(rx) = rx.lock().unwrap().take() {
                        let _ = rx.recv_timeout(Duration::from_secs(5));
                    }
                }
                return Ok(vec![1.0, 0.0, 0.0, 0.0]);
            }
            if let Some(prefix) = &self.panic_on_prefix {
                if text.starts_with(prefix) {
                    panic!("injected s53 embed panic on {text}");
                }
            }
            self.single_calls.fetch_add(1, Ordering::SeqCst);
            Ok(vec![1.0, 0.0, 0.0, 0.0])
        }

        fn embed_batch(&self, inputs: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
            if let Some(prefix) = &self.panic_on_prefix {
                if inputs.iter().any(|s| s.starts_with(prefix)) {
                    panic!("injected s53 batch panic");
                }
            }
            self.batch_calls.fetch_add(1, Ordering::SeqCst);
            Ok(vec![vec![1.0, 0.0, 0.0, 0.0]; inputs.len()])
        }
    }

    fn setup_seeded_db_and_jobs(
        dir: &tempfile::TempDir,
        name: &str,
        embedder: Arc<dyn Embedder>,
        bodies: &[&str],
    ) -> (Engine, Vec<ProjectionJob>) {
        let path = dir.path().join(name);
        let opened = Engine::open_with_embedder_for_test(&path, embedder).expect("open base db");
        opened.engine.projection_runtime.shared.state.lock().unwrap().frozen = true;
        let guard = opened.engine.connection.lock().unwrap();
        let conn = guard.as_ref().unwrap();
        crate::projection_registry::register_vector_kind(conn, "doc").unwrap();
        let gen_id: String = conn
            .query_row(
                "SELECT generation_id FROM _fathomdb_projection_generation_current WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let gen = ProjectionGenerationId::new(gen_id).unwrap();
        let mut jobs = Vec::with_capacity(bodies.len());
        for (idx, body) in bodies.iter().enumerate() {
            let cursor = (idx + 1) as u64;
            conn.execute(
                "INSERT INTO canonical_nodes(write_cursor, kind, body, source_id) VALUES (?1, 'doc', ?2, 'test:s53')",
                params![cursor, body],
            )
            .unwrap();
            jobs.push(ProjectionJob {
                cursor,
                kind: "doc".to_string(),
                body: (*body).to_string(),
                generation_id: gen.clone(),
                #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                observation: None,
            });
        }
        drop(guard);
        (opened.engine, jobs)
    }

    fn make_shared_for_paced_test(
        base_engine: &Engine,
        embedder: Arc<dyn Embedder>,
        pacing: CpuBatchPacingConfig,
        token_lengths_fn: Option<TokenLengthFn>,
    ) -> Arc<ProjectionRuntimeShared> {
        let dispatch = Arc::new(
            EmbedDispatcher::new_with_pacing(
                Some(embedder.clone()),
                2,
                Duration::from_secs(5),
                pacing.dispatch_pacing(),
            )
            .unwrap(),
        );
        let base = &base_engine.projection_runtime.shared;
        Arc::new(ProjectionRuntimeShared {
            path: base.path.clone(),
            sync_mode: base.sync_mode,
            wal_replication_mode: base.wal_replication_mode,
            worker_count: 1,
            admission_capacity: 64,
            has_embedder: true,
            embedder_identity: embedder.identity(),
            subscribers: Arc::clone(&base.subscribers),
            counters: Arc::clone(&base.counters),
            wal_attribution: Arc::clone(&base.wal_attribution),
            managed_connections: Arc::clone(&base.managed_connections),
            status_cache: None,
            runtime_inventory_request: Mutex::new(None),
            runtime_native_state_request: Mutex::new(None),
            state: Mutex::new(ProjectionRuntimeState::default()),
            state_cvar: Condvar::new(),
            queue: Mutex::new(VecDeque::new()),
            queue_cvar: Condvar::new(),
            retry_delays_ms: Mutex::new(vec![10]),
            embed_dispatch: dispatch,
            cpu_pacing: pacing,
            token_lengths_fn: Mutex::new(token_lengths_fn),
            mean_accumulator: Mutex::new(None),
            pending_events: Mutex::new(Vec::new()),
            commit_gate: Mutex::new(()),
            search_limit_override: AtomicUsize::new(SEARCH_RERANK_LIMIT),
            recency_reweight_enabled: AtomicBool::new(false),
            importance_reweight_enabled: AtomicBool::new(false),
            vector_stage_only_for_test: AtomicBool::new(false),
            force_recompute_failure: AtomicBool::new(false),
            force_projection_commit_failure: AtomicUsize::new(0),
            projection_commit_failure_pause: Mutex::new(None),
            projection_worker_transaction_pause: Mutex::new(None),
            projection_scan_pause: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            projection_worker_queued_pause: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            projection_worker_before_write_lock_pause: Mutex::new(None),
            projection_stop_ack: Mutex::new(None),
        })
    }

    #[test]
    fn token_lengths_fn_err_and_len_mismatch_fall_back_to_per_row_embed() {
        for mode in ["err", "mismatch"] {
            let dir = tempfile::tempdir().unwrap();
            let emb = CountingTestEmbedder::new(None);
            let (engine, jobs) =
                setup_seeded_db_and_jobs(&dir, "fallback.sqlite", emb.clone(), &["a", "b", "c"]);
            let pacing = CpuBatchPacingConfig {
                enabled: true,
                priority_fg: true,
                yield_proj_to_fg: false,
                max_active_proj: 1,
                max_consecutive_fg: 4,
                proj_queue_capacity: 4,
                max_batch: 8,
                token_budget: 256,
                yield_max_wait_ms: 0,
            };
            let tok_fn: TokenLengthFn = if mode == "err" {
                Arc::new(|_| Err(EmbedderError::Failed { message: "injected tok err".to_string() }))
            } else {
                Arc::new(|_| Ok(vec![10])) // mismatched len != 3
            };
            let shared = make_shared_for_paced_test(&engine, emb.clone(), pacing, Some(tok_fn));
            let conn = Arc::new(Mutex::new(Some(
                open_runtime_connection(
                    &shared.path,
                    shared.sync_mode,
                    shared.wal_replication_mode,
                    ManagedConnectionCategory::ProjectionWorker,
                    &shared.managed_connections,
                )
                .unwrap(),
            )));
            let mut uncommitted: Vec<usize> = (0..jobs.len()).collect();
            run_projection_jobs(&shared, &conn, &jobs, 0, &mut uncommitted).unwrap();
            assert!(uncommitted.is_empty());
            assert_eq!(
                emb.batch_calls.load(Ordering::SeqCst),
                0,
                "mode={mode} must fall back to embed()"
            );
            assert_eq!(
                emb.single_calls.load(Ordering::SeqCst),
                3,
                "mode={mode} must embed all 3 rows"
            );
            shared.embed_dispatch.close();
        }
    }

    #[test]
    fn early_commit_under_contention_and_panic_on_later_group_preserves_committed_success_rows() {
        let dir = tempfile::tempdir().unwrap();
        // Group 1 (len 10): 8 rows ("ok-0".."ok-7") -> reaches early-commit threshold (>= 8 items)!
        // Group 2 (len 20): 2 rows ("PANIC-8", "PANIC-9") -> panics during batch embed!
        let bodies: Vec<String> = (0..8)
            .map(|i| format!("ok-{i}"))
            .chain(["PANIC-8".to_string(), "PANIC-9".to_string()])
            .collect();
        let body_refs: Vec<&str> = bodies.iter().map(String::as_str).collect();
        let (emb, fg_entered, fg_release) = CountingTestEmbedder::with_fg_hold(Some("PANIC-"));
        let (engine, jobs) =
            setup_seeded_db_and_jobs(&dir, "early-panic.sqlite", emb.clone(), &body_refs);
        let pacing = CpuBatchPacingConfig {
            enabled: true,
            priority_fg: true,
            yield_proj_to_fg: false,
            max_active_proj: 1,
            max_consecutive_fg: 4,
            proj_queue_capacity: 4,
            max_batch: 8,
            token_budget: 256,
            yield_max_wait_ms: 0,
        };
        let tok_fn: TokenLengthFn = Arc::new(|inputs| {
            Ok(inputs.iter().map(|s| if s.starts_with("ok-") { 10 } else { 20 }).collect())
        });
        let shared = make_shared_for_paced_test(&engine, emb.clone(), pacing, Some(tok_fn));

        // Hold a foreground request active so `has_foreground_pending()` is true!
        let fg_reply = shared.embed_dispatch.submit_text("HOLD_FG".to_string()).unwrap();
        fg_entered.recv_timeout(Duration::from_secs(2)).expect("fg active");

        let conn_arc = Arc::new(Mutex::new(Some(
            open_runtime_connection(
                &shared.path,
                shared.sync_mode,
                shared.wal_replication_mode,
                ManagedConnectionCategory::ProjectionWorker,
                &shared.managed_connections,
            )
            .unwrap(),
        )));
        let mut uncommitted: Vec<usize> = (0..jobs.len()).collect();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_projection_jobs(&shared, &conn_arc, &jobs, 0, &mut uncommitted)
        }));
        assert!(res.is_err(), "group 2 panic must unwind out of run_projection_jobs");
        // Group 1 (indices 0..8) was already committed early and pruned from uncommitted_indices!
        assert_eq!(uncommitted, vec![8, 9]);

        let remaining_jobs: Vec<ProjectionJob> =
            uncommitted.iter().map(|&i| jobs[i].clone()).collect();
        let mut guard = conn_arc.lock().unwrap();
        let conn = guard.as_mut().unwrap();
        commit_projection_panic_failures(&shared, conn, &remaining_jobs, 0).unwrap();

        let ok_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_projection_terminal WHERE write_cursor BETWEEN 1 AND 8 AND state = 'up_to_date'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let fail_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_projection_terminal WHERE write_cursor BETWEEN 9 AND 10 AND state = 'failed'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            ok_count, 8,
            "early-committed Success rows must never be overwritten by ProjectionPanic"
        );
        assert_eq!(fail_count, 2, "uncommitted rows 9..=10 must record ProjectionPanic failure");

        let _ = fg_release.send(());
        let _ = fg_reply.wait();
        shared.embed_dispatch.close();
    }

    #[test]
    fn early_commit_error_aborts_immediately_without_embedding_later_groups() {
        let dir = tempfile::tempdir().unwrap();
        // Group 1 (len 10): 8 rows; Group 2 (len 20): 2 rows
        let bodies: Vec<String> = (0..8)
            .map(|i| format!("g1-{i}"))
            .chain(["g2-8".to_string(), "g2-9".to_string()])
            .collect();
        let body_refs: Vec<&str> = bodies.iter().map(String::as_str).collect();
        let (emb, fg_entered, fg_release) = CountingTestEmbedder::with_fg_hold(None);
        let (engine, jobs) =
            setup_seeded_db_and_jobs(&dir, "early-err.sqlite", emb.clone(), &body_refs);
        let pacing = CpuBatchPacingConfig {
            enabled: true,
            priority_fg: true,
            yield_proj_to_fg: false,
            max_active_proj: 1,
            max_consecutive_fg: 4,
            proj_queue_capacity: 4,
            max_batch: 8,
            token_budget: 256,
            yield_max_wait_ms: 0,
        };
        let tok_fn: TokenLengthFn = Arc::new(|inputs| {
            Ok(inputs.iter().map(|s| if s.starts_with("g1-") { 10 } else { 20 }).collect())
        });
        let shared = make_shared_for_paced_test(&engine, emb.clone(), pacing, Some(tok_fn));
        // Inject one-shot commit failure on group 1 early commit.
        shared.force_projection_commit_failure.store(1, Ordering::SeqCst);

        let fg_reply = shared.embed_dispatch.submit_text("HOLD_FG".to_string()).unwrap();
        fg_entered.recv_timeout(Duration::from_secs(2)).expect("fg active");

        let conn_arc = Arc::new(Mutex::new(Some(
            open_runtime_connection(
                &shared.path,
                shared.sync_mode,
                shared.wal_replication_mode,
                ManagedConnectionCategory::ProjectionWorker,
                &shared.managed_connections,
            )
            .unwrap(),
        )));
        let mut uncommitted: Vec<usize> = (0..jobs.len()).collect();
        let err = run_projection_jobs(&shared, &conn_arc, &jobs, 0, &mut uncommitted);
        assert!(err.is_err(), "early commit failure must abort and return Err immediately");
        assert_eq!(
            emb.batch_calls.load(Ordering::SeqCst),
            1,
            "must NOT embed group 2 after group 1 early commit returned Err"
        );
        assert_eq!(uncommitted.len(), 10, "failed early commit must NOT prune uncommitted_indices");

        let _ = fg_release.send(());
        let _ = fg_reply.wait();
        shared.embed_dispatch.close();
    }

    #[test]
    fn uncontended_paced_commit_restores_original_write_cursor_order() {
        let dir = tempfile::tempdir().unwrap();
        // Token lengths [30, 10, 30, 10] pack into [1, 3] (len 10) then [0, 2] (len 30).
        // Restored commit order MUST feed MeanAccumulator in original write_cursor order [0, 1, 2, 3].
        struct OrderEmbedder;
        impl Embedder for OrderEmbedder {
            fn identity(&self) -> EmbedderIdentity {
                EmbedderIdentity::new("s53-order", "rev-1", 4)
            }
            fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
                let tag = text.rsplit('-').next().unwrap().parse::<f32>().unwrap();
                Ok(vec![tag + 1.0, 0.0, 0.0, 0.0])
            }
            fn embed_batch(&self, inputs: &[&str]) -> Result<Vec<Vector>, EmbedderError> {
                inputs.iter().map(|s| self.embed(s)).collect()
            }
        }

        let emb = Arc::new(OrderEmbedder);
        let (engine, jobs) = setup_seeded_db_and_jobs(
            &dir,
            "order.sqlite",
            emb.clone(),
            &["long-0", "short-1", "long-2", "short-3"],
        );
        let pacing = CpuBatchPacingConfig {
            enabled: true,
            priority_fg: true,
            yield_proj_to_fg: false,
            max_active_proj: 1,
            max_consecutive_fg: 4,
            proj_queue_capacity: 4,
            max_batch: 8,
            token_budget: 256,
            yield_max_wait_ms: 0,
        };
        let tok_fn: TokenLengthFn = Arc::new(|inputs| {
            Ok(inputs.iter().map(|s| if s.starts_with("short-") { 10 } else { 30 }).collect())
        });
        let shared = make_shared_for_paced_test(&engine, emb, pacing, Some(tok_fn));
        let conn_arc = Arc::new(Mutex::new(Some(
            open_runtime_connection(
                &shared.path,
                shared.sync_mode,
                shared.wal_replication_mode,
                ManagedConnectionCategory::ProjectionWorker,
                &shared.managed_connections,
            )
            .unwrap(),
        )));
        let mut uncommitted: Vec<usize> = (0..jobs.len()).collect();
        run_projection_jobs(&shared, &conn_arc, &jobs, 0, &mut uncommitted).unwrap();
        assert!(uncommitted.is_empty());

        let guard = conn_arc.lock().unwrap();
        let conn = guard.as_ref().unwrap();
        let stored_cursors: Vec<u64> = conn
            .prepare("SELECT write_cursor FROM _fathomdb_projection_terminal ORDER BY rowid ASC")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            stored_cursors,
            vec![1, 2, 3, 4],
            "uncontended single-tx commit must preserve exact original write_cursor order"
        );
        shared.embed_dispatch.close();
    }

    #[test]
    fn rate_limited_early_commit_does_not_commit_singletons_unconditionally_and_readonly_is_inert()
    {
        let dir = tempfile::tempdir().unwrap();
        // 3 singletons (unique token lengths 10, 11, 12) < EARLY_COMMIT_MIN_ITEMS (8) and < 50ms.
        let (emb, fg_entered, fg_release) = CountingTestEmbedder::with_fg_hold(None);
        let (engine, jobs) =
            setup_seeded_db_and_jobs(&dir, "rate.sqlite", emb.clone(), &["a", "b", "c"]);
        let pacing = CpuBatchPacingConfig {
            enabled: true,
            priority_fg: true,
            yield_proj_to_fg: false,
            max_active_proj: 1,
            max_consecutive_fg: 4,
            proj_queue_capacity: 4,
            max_batch: 8,
            token_budget: 256,
            yield_max_wait_ms: 0,
        };
        let tok_fn: TokenLengthFn = Arc::new(|_| Ok(vec![10, 11, 12]));
        let shared = make_shared_for_paced_test(&engine, emb.clone(), pacing, Some(tok_fn));
        let fg_reply = shared.embed_dispatch.submit_text("HOLD_FG".to_string()).unwrap();
        fg_entered.recv_timeout(Duration::from_secs(2)).expect("fg active");

        let mut conn = open_runtime_connection(
            &shared.path,
            shared.sync_mode,
            shared.wal_replication_mode,
            ManagedConnectionCategory::ProjectionWorker,
            &shared.managed_connections,
        )
        .unwrap();
        let commits = Arc::new(AtomicUsize::new(0));
        let commits_hook = Arc::clone(&commits);
        let _ = conn.commit_hook(Some(move || {
            commits_hook.fetch_add(1, Ordering::SeqCst);
            false
        }));
        let conn_arc = Arc::new(Mutex::new(Some(conn)));
        let mut uncommitted: Vec<usize> = (0..jobs.len()).collect();
        run_projection_jobs(&shared, &conn_arc, &jobs, 0, &mut uncommitted).unwrap();
        assert!(uncommitted.is_empty());
        assert_eq!(emb.single_calls.load(Ordering::SeqCst), 3);
        assert_eq!(
            commits.load(Ordering::SeqCst),
            1,
            "3 singletons (< 8 items, < 50 ms) must not commit unconditionally on every singleton"
        );

        let _ = fg_release.send(());
        let _ = fg_reply.wait();
        shared.embed_dispatch.close();

        // Readonly engine always leaves token_lengths_fn = None and cpu_pacing disabled.
        let ro_path = dir.path().join("rate.sqlite");
        drop(conn_arc);
        drop(engine);
        let ro = Engine::open_readonly_with_choice_and_config(
            &ro_path,
            EmbedderChoice::None,
            EngineConfig::default(),
        )
        .unwrap();
        assert!(!ro.engine.projection_runtime.shared.cpu_pacing.enabled);
        assert!(!ro.engine.projection_runtime.shared.has_token_lengths_fn());
    }
}
