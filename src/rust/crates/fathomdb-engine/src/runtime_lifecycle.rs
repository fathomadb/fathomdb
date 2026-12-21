use super::*;
use crate::record_lifecycle::LIFECYCLE_DRAIN_TIMEOUT_MS;

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl Engine {
    /// Stop admission, quiesce all SQLite owners, then drain provider workers.
    /// Active database work can extend the total duration; the provider drain
    /// uses one 30-second deadline shared by concurrent and repeated calls.
    /// Returns [`EngineError::Scheduler`] while a provider worker remains.
    pub fn close(&self) -> Result<(), EngineError> {
        self.maintenance_admission.begin_close()?;
        self.closed.store(true, Ordering::SeqCst);
        self.embed_dispatch.close();
        self.maintenance_admission.wait_for_quiescence()?;
        let close_guard = self.close_lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.physical_maintenance.stop();
        self.projection_runtime.stop();
        // Uninstall profile callbacks before dropping the connections so
        // SQLite cannot fire one last callback against a profile context
        // whose Box is about to free. Per `dev/design/engine.md` § Close
        // path step 6, readers drain before the writer connection so
        // SQLite's last-handle checkpointer runs on the writer. Each
        // reader worker uninstalls its own callback inside
        // `reader_worker_loop` before dropping its connection, then
        // exits — `shutdown` joins those threads here.
        self.reader_pool.shutdown();
        if let Ok(mut connection) = self.connection.lock() {
            if let Some(conn) = connection.as_ref() {
                uninstall_profile_callback(conn);
            }
            connection.take();
        }
        #[cfg(any(test, feature = "test-hooks"))]
        if let Ok(mut registration) = self.writer_connection_registration.lock() {
            registration.take();
        }
        if let Ok(mut contexts) = self.profile_contexts.lock() {
            contexts.clear();
        }
        // Release locks in reverse canonical order (`.rlock` first, then `.lock`):
        // writable/recovery handles store exclusive `.rlock`/`.lock` here, while
        // `open_readonly` handles store shared `.rlock` and (in `immutable=1` RO-dir
        // fallback) shared `.lock` (`P1-2`).
        if let Ok(mut exclusive_rlock) = self.exclusive_rlock.lock() {
            if let Some(file) = exclusive_rlock.take() {
                let _ = file.unlock();
            }
        }
        if let Ok(mut lock) = self.lock.lock() {
            if let Some(file) = lock.take() {
                let _ = file.unlock();
            }
        }
        #[cfg(test)]
        self.embed_dispatch.observe_sqlite_quiescence_for_test(
            self.managed_connections.live.lock().expect("registry").len(),
        );
        let drained = self.embed_dispatch.join_after_quiescence();
        drop(close_guard);
        // The released provider may be the last reference to a caller embedder
        // whose `Drop` re-enters `close`, so it is dropped only after the guard.
        drop(drained.ok_or(EngineError::Scheduler)?);
        Ok(())
    }

    /// Block until in-flight writes drain or `timeout_ms` elapses.
    ///
    /// On writable handles in [`WalReplicationMode::Standard`] with
    /// `timeout_ms > 0`, also runs a non-blocking coordinated WAL checkpoint
    /// within the remaining drain budget (`ADR-0.8.38 #109`).
    ///
    /// Surface owned by `dev/interfaces/rust.md` § Engine-attached
    /// instrumentation; semantics are owned by `dev/design/lifecycle.md`.
    pub fn drain(&self, timeout_ms: u64) -> Result<(), EngineError> {
        let _operation = self.ensure_open()?;
        if self.is_readonly {
            return Ok(());
        }
        let started = Instant::now();
        self.drain_projections_only(timeout_ms)?;
        self.coordinate_post_drain_wal_checkpoint(timeout_ms, started);
        Ok(())
    }

    /// Wait for pending projection work without running a post-drain WAL
    /// checkpoint. Used by internal pre-mutation, pre-erasure, and rebuild
    /// barriers that immediately open a write transaction or run their own
    /// erasure `wal_checkpoint(TRUNCATE)`.
    pub(crate) fn drain_projections_only(&self, timeout_ms: u64) -> Result<(), EngineError> {
        let _operation = self.ensure_open()?;
        if self.is_readonly {
            return Ok(());
        }
        // Only a session with no configured embedder can produce the typed
        // missing-configuration result. A configured usable
        // runtime goes straight to the scheduler's authoritative idle check,
        // avoiding an otherwise duplicate full pending-work scan.
        if self.runtime_embedder.is_none() {
            let readiness = self.read_embedding_readiness()?;
            if let Some(blocked) = readiness.blocked {
                return Err(EngineError::EmbedderRequired(blocked));
            }
            // The readiness read already uses the same durable pending-work
            // predicate as `wait_for_idle`. When it finds no pending row, wait
            // only for any worker finishing its post-commit bookkeeping;
            // opening a second connection for an identical database scan cannot
            // add evidence.
            if readiness.pending_count == 0 {
                return if self.projection_runtime.wait_for_workers_idle(timeout_ms) {
                    Ok(())
                } else {
                    Err(EngineError::Scheduler)
                };
            }
        }
        if self.projection_runtime.wait_for_idle(timeout_ms, || match self.connection.try_lock() {
            Ok(connection) => Some(
                connection
                    .as_ref()
                    .and_then(|connection| connection_has_pending_projection_work(connection).ok())
                    .unwrap_or(true),
            ),
            Err(std::sync::TryLockError::WouldBlock) => None,
            Err(std::sync::TryLockError::Poisoned(_)) => Some(true),
        }) {
            Ok(())
        } else {
            Err(EngineError::Scheduler)
        }
    }

    /// Wait before a metadata-only mutation that must not turn an absent
    /// embedder into an unrelated operation failure. Direct [`Self::drain`]
    /// still reports the typed Slice-30 feedback; with no configured runtime
    /// no embedding worker can be concurrently committing the durable pending
    /// rows, so registry and lifecycle metadata may be updated safely.
    pub(crate) fn drain_for_non_embedding_mutation(&self) -> Result<(), EngineError> {
        match self.drain_projections_only(LIFECYCLE_DRAIN_TIMEOUT_MS) {
            Ok(()) | Err(EngineError::EmbedderRequired(_)) => Ok(()),
            Err(error) => Err(error),
        }
    }
}
