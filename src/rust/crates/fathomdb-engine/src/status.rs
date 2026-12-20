use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};

use super::{Engine, EngineError, WalReplicationMode};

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
