use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};

use super::{Engine, EngineError, MetricsSnapshot, ModelDeviceState, WalReplicationMode};

/// Default `-wal` byte threshold at or above which
/// [`EngineStatus::wal_growth_warning`] becomes `true` (`64 MiB`,
/// `ADR-0.8.38 #109`, Spike B `R4`).
pub const DEFAULT_WAL_WARNING_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024;

/// Non-SQLite point-in-time health snapshot returned by [`Engine::status`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EngineStatus {
    /// Current byte size of `<db>-wal` measured via `lstat` (`0` when absent).
    pub wal_bytes: u64,
    /// Whether `<db>-wal` currently exists as a regular file on disk.
    pub wal_exists: bool,
    /// Threshold at or above which [`Self::wal_growth_warning`] is `true`.
    pub wal_warning_threshold_bytes: u64,
    /// `true` iff `wal_bytes >= wal_warning_threshold_bytes`.
    pub wal_growth_warning: bool,
    /// Effective WAL replication coordination mode for this open handle.
    pub wal_replication_mode: WalReplicationMode,
    /// Whether this handle was opened via `Engine::open_readonly`.
    pub is_readonly: bool,
}

fn wal_sidecar_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

pub(crate) fn stat_wal_sidecar(db_path: &Path) -> Result<(u64, bool), EngineError> {
    let wal_path = wal_sidecar_path(db_path);
    match std::fs::symlink_metadata(&wal_path) {
        Ok(meta) => {
            if !meta.file_type().is_file() {
                return Err(EngineError::Storage);
            }
            Ok((meta.len(), true))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((0, false)),
        Err(_) => Err(EngineError::Storage),
    }
}

impl Engine {
    /// Return a deterministic, non-SQLite `lstat("-wal")` health snapshot
    /// (`ADR-0.8.38 #109`, Spike B `R4`).
    ///
    /// Does not acquire SQLite locks or enter `maintenance_admission`, so health
    /// polling never blocks or fails during an active `ErasureMaintenance`
    /// window. Fails closed with [`EngineError::Closing`] after [`Self::close`]
    /// and with [`EngineError::Storage`] if `<db>-wal` is not a regular file
    /// (for example a symlink, directory, FIFO, or device node).
    pub fn status(&self) -> Result<EngineStatus, EngineError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(EngineError::Closing);
        }
        let (wal_bytes, wal_exists) = stat_wal_sidecar(&self.path)?;
        let wal_warning_threshold_bytes = DEFAULT_WAL_WARNING_THRESHOLD_BYTES;
        Ok(EngineStatus {
            wal_bytes,
            wal_exists,
            wal_warning_threshold_bytes,
            wal_growth_warning: wal_bytes >= wal_warning_threshold_bytes,
            wal_replication_mode: self.resolved_config.wal_replication_mode,
            is_readonly: self.is_readonly,
        })
    }

    /// Pull-first operational metrics snapshot (`ADR-0.8.39 #110`).
    ///
    /// Composes [`Engine::status`] with lock-free atomic counters, fixed
    /// 24-bucket microsecond histograms, on-demand RO SQLite storage/projection/
    /// erasure gauges (`D01`-redacted to `None` when scoped), and cached
    /// model/GPU/`tegra-pool` gauges (`tegra_pool_*_bytes` reflect cached
    /// samples when populated by diagnostic probes or Tegra pool updates and
    /// never invoke CUDA driver APIs on pull). Fails closed with
    /// [`EngineError::Closing`] after [`Engine::close`] and
    /// [`crate::MaintenanceError::MaintenanceBusy`] during an active exclusive
    /// `ErasureMaintenance` window. Never perturbs any counter or histogram
    /// (`AC-004c`).
    pub fn metrics_snapshot(&self) -> Result<MetricsSnapshot, EngineError> {
        let _operation = self.ensure_open()?;
        let status = self.status()?;
        let ext = self.counters.extended_snapshot();

        let (
            storage_gauges_available,
            db_bytes,
            page_count,
            freelist_count,
            page_size,
            fragmentation_ratio,
            projection_lag_rows,
            owed_physical_erasures_count,
        ) = if self.scope_policy().is_unscoped() {
            let gauges = self.read_metrics_storage_gauges()?;
            (
                true,
                Some(gauges.db_bytes),
                Some(gauges.page_count),
                Some(gauges.freelist_count),
                Some(gauges.page_size),
                Some(gauges.fragmentation_ratio),
                Some(gauges.projection_lag_rows),
                Some(gauges.owed_physical_erasures_count),
            )
        } else {
            (false, None, None, None, None, None, None, None)
        };

        let dispatch_snap = self.embed_dispatch.accounting().map(|acc| acc.snapshot());
        let embed_dispatch_queue_depth =
            dispatch_snap.as_ref().map_or(0, |s| u64::try_from(s.queued).unwrap_or(u64::MAX));
        let embed_dispatch_active =
            dispatch_snap.as_ref().map_or(0, |s| u64::try_from(s.active).unwrap_or(u64::MAX));
        let projection_queue_depth =
            u64::try_from(self.projection_runtime.queue_depth()).unwrap_or(u64::MAX);

        let mean_device = self.mean_device;
        let module_snap = fathomdb_embedder::model_runtime_snapshot();
        let cls_device = ModelDeviceState::from(module_snap.cls_device);
        let reranker_device = ModelDeviceState::from(module_snap.reranker_device);
        let mut models_loaded_bitmap: u8 = 0;
        if mean_device.is_loaded() {
            models_loaded_bitmap |= 1 << 0;
        }
        if module_snap.cls_loaded {
            models_loaded_bitmap |= 1 << 1;
        }
        if module_snap.reranker_loaded {
            models_loaded_bitmap |= 1 << 2;
        }
        let (tegra_pool_used_bytes, tegra_pool_reserved_bytes) =
            match fathomdb_embedder::tegra_pool_bytes() {
                Some((used, reserved)) => (Some(used), Some(reserved)),
                None => (None, None),
            };

        Ok(MetricsSnapshot {
            status,
            counters: ext.counters,
            degradations_by_reason: ext.degradations_by_reason,
            soft_fallback_count: ext.soft_fallback_count,
            rerank_fallback_count: ext.rerank_fallback_count,
            frozen_read_state_drifted_count: ext.frozen_read_state_drifted_count,
            projection_lag_rows,
            projection_queue_depth,
            projection_commit_failures: ext.projection_commit_failures,
            embed_dispatch_queue_depth,
            embed_dispatch_active,
            overloaded_rejections: ext.overloaded_rejections,
            storage_gauges_available,
            db_bytes,
            page_count,
            freelist_count,
            page_size,
            fragmentation_ratio,
            wal_checkpoint_busy_count: ext.wal_checkpoint_busy_count,
            incremental_vacuum_pages_reclaimed: ext.incremental_vacuum_pages_reclaimed,
            reader_pool_busy_count: ext.reader_pool_busy_count,
            dropped_events: ext.dropped_events,
            write_commit: ext.write_commit,
            writer_lock_wait: ext.writer_lock_wait,
            embed_dispatch_wait: ext.embed_dispatch_wait,
            reader_pool_wait: ext.reader_pool_wait,
            mean_device,
            cls_device,
            reranker_device,
            models_loaded_bitmap,
            release_models_calls: module_snap.release_models_calls,
            release_models_busy_rejections: module_snap.release_models_busy_rejections,
            tegra_pool_used_bytes,
            tegra_pool_reserved_bytes,
            cuda_pool_exhausted_count: ext.cuda_pool_exhausted_count,
            cuda_context_lost_count: ext.cuda_context_lost_count,
            owed_physical_erasures_count,
            erasure_incomplete_by_stage: ext.erasure_incomplete_by_stage,
            actuation_idempotent_replay_count: ext.actuation_idempotent_replay_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use tempfile::TempDir;

    #[test]
    fn stat_wal_sidecar_handles_absent_regular_threshold_and_non_regular_files() {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("unit-status.sqlite");
        let wal = wal_sidecar_path(&db);

        assert_eq!(stat_wal_sidecar(&db), Ok((0, false)));

        {
            let f = File::create(&wal).unwrap();
            f.set_len(DEFAULT_WAL_WARNING_THRESHOLD_BYTES - 1).unwrap();
        }
        assert_eq!(stat_wal_sidecar(&db), Ok((DEFAULT_WAL_WARNING_THRESHOLD_BYTES - 1, true)));

        {
            let f = File::create(&wal).unwrap();
            f.set_len(DEFAULT_WAL_WARNING_THRESHOLD_BYTES).unwrap();
        }
        assert_eq!(stat_wal_sidecar(&db), Ok((DEFAULT_WAL_WARNING_THRESHOLD_BYTES, true)));
        fs::remove_file(&wal).unwrap();

        fs::create_dir(&wal).unwrap();
        assert_eq!(stat_wal_sidecar(&db), Err(EngineError::Storage));
        fs::remove_dir(&wal).unwrap();

        #[cfg(unix)]
        {
            let target = dir.path().join("target.bin");
            fs::write(&target, b"not-a-wal").unwrap();
            std::os::unix::fs::symlink(&target, &wal).unwrap();
            assert_eq!(stat_wal_sidecar(&db), Err(EngineError::Storage));
            fs::remove_file(&wal).unwrap();
        }
    }
}
