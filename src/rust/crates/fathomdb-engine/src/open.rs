use super::*;
#[cfg(feature = "test-hooks")]
use crate::connection_runtime::record_writer_pragma_witness_for_test;
use crate::connection_runtime::sqlite_runtime_path;
use crate::dependency_trace::{DEPENDENCY_GENERATION_KEY, SOURCE_DEPENDENCY_SCHEMA_VERSION};
use crate::errors::{map_migration_error, map_open_sqlite_error};
use crate::lifecycle::emit_open_error_event;
use crate::mean::MEAN_VEC_PIN_THRESHOLD;
use crate::reader_pool::READER_POOL_SIZE;
use crate::temporal::EDGE_TEMPORAL_EPOCH_SCHEMA_VERSION;
use crate::vector_storage::DEFAULT_VECTOR_PROFILE;
use crate::write_commit::load_next_cursor;

type OpenLockedResult = (
    Connection,
    Vec<Connection>,
    OpenReport,
    Vec<i32>,
    Option<crate::stored_coverage::CachedStoredHeadCoverage>,
);

struct OpenEmbedDispatchGuard(Option<Arc<EmbedDispatcher>>);

impl OpenEmbedDispatchGuard {
    fn disarm(&mut self) {
        self.0.take();
    }
}

impl Drop for OpenEmbedDispatchGuard {
    fn drop(&mut self) {
        if let Some(dispatch) = self.0.take() {
            dispatch.close();
            let _ = dispatch.join_after_quiescence();
        }
    }
}

struct OpenPostProbeGuard {
    connection: Option<Connection>,
    readers: Option<Vec<Connection>>,
    projection_runtime: Option<ProjectionRuntime>,
    #[allow(clippy::vec_box)]
    profile_contexts: Vec<Box<ProfileContext>>,
    lock: Option<File>,
    #[cfg(any(test, feature = "test-hooks"))]
    writer_registration: Option<ManagedConnectionRegistration>,
    embed_dispatch: Arc<EmbedDispatcher>,
    #[cfg(test)]
    profile_release_observer: Option<Arc<ProfileReleaseObserver>>,
}

struct OpenPostProbeParts {
    connection: Connection,
    readers: Vec<Connection>,
    projection_runtime: ProjectionRuntime,
    profile_contexts: ProfileContexts,
    lock: File,
    #[cfg(any(test, feature = "test-hooks"))]
    writer_registration: ManagedConnectionRegistration,
}

impl OpenPostProbeGuard {
    fn new(
        connection: Connection,
        readers: Vec<Connection>,
        lock: File,
        embed_dispatch: Arc<EmbedDispatcher>,
    ) -> Self {
        Self {
            connection: Some(connection),
            readers: Some(readers),
            projection_runtime: None,
            profile_contexts: Vec::new(),
            lock: Some(lock),
            #[cfg(any(test, feature = "test-hooks"))]
            writer_registration: None,
            embed_dispatch,
            #[cfg(test)]
            profile_release_observer: None,
        }
    }

    fn connection(&self) -> &Connection {
        self.connection.as_ref().expect("open writer connection")
    }

    fn install_profiles(
        &mut self,
        subscribers: &Arc<lifecycle::SubscriberRegistry>,
        profiling_enabled: &Arc<AtomicBool>,
        slow_threshold_ms: &Arc<AtomicU64>,
    ) {
        install_profile_callback(
            self.connection.as_ref().expect("open writer connection"),
            subscribers,
            profiling_enabled,
            slow_threshold_ms,
            &mut self.profile_contexts,
        );
        for reader in self.readers.as_ref().expect("open readers") {
            install_profile_callback(
                reader,
                subscribers,
                profiling_enabled,
                slow_threshold_ms,
                &mut self.profile_contexts,
            );
        }
    }

    fn into_parts(mut self) -> OpenPostProbeParts {
        #[cfg(test)]
        let profile_contexts = ProfileContexts::from(std::mem::take(&mut self.profile_contexts));
        #[cfg(not(test))]
        let profile_contexts = std::mem::take(&mut self.profile_contexts);
        OpenPostProbeParts {
            connection: self.connection.take().expect("open writer connection"),
            readers: self.readers.take().expect("open readers"),
            projection_runtime: self.projection_runtime.take().expect("open projection runtime"),
            profile_contexts,
            lock: self.lock.take().expect("open admission lock"),
            #[cfg(any(test, feature = "test-hooks"))]
            writer_registration: self.writer_registration.take().expect("writer registration"),
        }
    }
}

impl Drop for OpenPostProbeGuard {
    fn drop(&mut self) {
        if self.connection.is_none() {
            return;
        }
        self.embed_dispatch.close();
        if let Some(runtime) = self.projection_runtime.take() {
            runtime.stop();
        }
        if let Some(readers) = self.readers.as_ref() {
            for reader in readers {
                uninstall_profile_callback(reader);
            }
        }
        self.readers.take();
        if let Some(connection) = self.connection.as_ref() {
            uninstall_profile_callback(connection);
        }
        self.connection.take();
        #[cfg(any(test, feature = "test-hooks"))]
        self.writer_registration.take();
        #[cfg(test)]
        if let Some(observer) = self.profile_release_observer.take() {
            let mut contexts = ProfileContexts {
                contexts: std::mem::take(&mut self.profile_contexts),
                observer: Some(observer),
            };
            contexts.clear();
        } else {
            self.profile_contexts.clear();
        }
        #[cfg(not(test))]
        self.profile_contexts.clear();
        self.lock.take();
    }
}

#[cfg(test)]
struct AdmissionLockedHookForTest {
    path: PathBuf,
    rendezvous: Arc<Barrier>,
}

#[cfg(test)]
static ADMISSION_LOCKED_HOOK_FOR_TEST: Mutex<Option<AdmissionLockedHookForTest>> = Mutex::new(None);

#[cfg(test)]
struct PostProbeStartupFaultForTest {
    path: PathBuf,
    observed: std::sync::mpsc::Sender<PostProbeStartupObservationForTest>,
}

#[cfg(test)]
pub(crate) struct PostProbeStartupObservationForTest {
    pub(crate) accounting: embed_dispatch::DispatchAccounting,
    pub(crate) registry: Arc<ManagedConnectionRegistry>,
    pub(crate) profiles_at_fault: usize,
    pub(crate) profile_releases: Arc<ProfileReleaseObserver>,
}

#[cfg(test)]
static POST_PROBE_STARTUP_FAULT_FOR_TEST: Mutex<Option<PostProbeStartupFaultForTest>> =
    Mutex::new(None);

#[cfg(test)]
struct PostProbeVisibilityFaultForTest {
    path: PathBuf,
    observed: std::sync::mpsc::Sender<(
        embed_dispatch::DispatchAccounting,
        Arc<ManagedConnectionRegistry>,
    )>,
}

#[cfg(test)]
static POST_PROBE_VISIBILITY_FAULT_FOR_TEST: Mutex<Option<PostProbeVisibilityFaultForTest>> =
    Mutex::new(None);

#[cfg(test)]
pub(crate) fn install_post_probe_visibility_fault_for_test(
    path: PathBuf,
    observed: std::sync::mpsc::Sender<(
        embed_dispatch::DispatchAccounting,
        Arc<ManagedConnectionRegistry>,
    )>,
) {
    let path = canonical_database_path(&path).expect("canonical visibility fault database path");
    *POST_PROBE_VISIBILITY_FAULT_FOR_TEST.lock().expect("visibility fault hook lock") =
        Some(PostProbeVisibilityFaultForTest { path, observed });
}

#[cfg(test)]
fn take_post_probe_visibility_fault_for_test(
    path: &Path,
) -> Option<PostProbeVisibilityFaultForTest> {
    let mut hook = POST_PROBE_VISIBILITY_FAULT_FOR_TEST.lock().expect("visibility fault hook lock");
    if hook.as_ref().is_some_and(|candidate| candidate.path == path) {
        hook.take()
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) fn install_post_probe_startup_fault_for_test(
    path: PathBuf,
    observed: std::sync::mpsc::Sender<PostProbeStartupObservationForTest>,
) {
    let path = canonical_database_path(&path).expect("canonical startup fault database path");
    *POST_PROBE_STARTUP_FAULT_FOR_TEST.lock().expect("startup fault hook lock") =
        Some(PostProbeStartupFaultForTest { path, observed });
}

#[cfg(test)]
fn take_post_probe_startup_fault_for_test(path: &Path) -> Option<PostProbeStartupFaultForTest> {
    let mut hook = POST_PROBE_STARTUP_FAULT_FOR_TEST.lock().expect("startup fault hook lock");
    if hook.as_ref().is_some_and(|candidate| candidate.path == path) {
        hook.take()
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) fn install_admission_locked_hook_for_test(path: PathBuf, rendezvous: Arc<Barrier>) {
    let path = canonical_database_path(&path).expect("canonical admission hook database path");
    *ADMISSION_LOCKED_HOOK_FOR_TEST.lock().expect("admission hook lock") =
        Some(AdmissionLockedHookForTest { path, rendezvous });
}

#[cfg(test)]
fn run_admission_locked_hook_for_test(path: &Path) {
    let rendezvous = {
        let mut hook = ADMISSION_LOCKED_HOOK_FOR_TEST.lock().expect("admission hook lock");
        match hook.as_ref() {
            Some(candidate) if candidate.path == path => {
                hook.take().map(|candidate| candidate.rendezvous)
            }
            _ => None,
        }
    };
    if let Some(rendezvous) = rendezvous {
        rendezvous.wait();
        rendezvous.wait();
    }
}

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DatabaseAdmission {
    CurrentOnly,
    #[cfg(feature = "migration-test-hooks")]
    TestMigrations,
}

pub(crate) struct DatabaseOpenPlan {
    pub(crate) migrations: &'static [fathomdb_schema::Migration],
    pub(crate) admission: DatabaseAdmission,
    pub(crate) config: EngineConfig,
    pub(crate) create_if_missing: bool,
    pub(crate) pre_locked: Option<(PathBuf, PendingDatabaseLock)>,
    pub(crate) pre_locked_rlock: Option<File>,
    pub(crate) operator_recovery_open: bool,
    pub(crate) hold_exclusive_rlock: bool,
    pub(crate) current_policy_prevalidated: bool,
}

/// Check whether `<db>-shm` currently exists as a regular file via `symlink_metadata`
/// (`lstat`, zero `open`/`close` FDs so sibling same-process POSIX `fcntl` locks on
/// `<db>-shm` are never released).
pub(crate) fn shm_sidecar_exists(database_path: &Path) -> Result<bool, EngineOpenError> {
    let mut shm_path = database_path.as_os_str().to_os_string();
    shm_path.push("-shm");
    let path = PathBuf::from(shm_path);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if !meta.file_type().is_symlink() && meta.file_type().is_file() => Ok(true),
        Ok(_) => Err(EngineOpenError::Io {
            message: "database shared-memory sidecar is a symlink or non-regular file".to_string(),
        }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(EngineOpenError::Io {
            message: "database shared-memory sidecar is not accessible".to_string(),
        }),
    }
}

/// Unlink a `-shm` sidecar created ONLY by our own `mode=ro` probe when `-shm` was
/// verified absent beforehand (`!shm_existed_before`) and admission/preflight refused.
/// Never called when `-shm` pre-existed (`P1-3`).
pub(crate) fn cleanup_newly_created_shm(database_path: &Path) {
    let mut shm_path = database_path.as_os_str().to_os_string();
    shm_path.push("-shm");
    let path = PathBuf::from(shm_path);
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if !meta.file_type().is_symlink() && meta.file_type().is_file() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn read_effective_schema_version(path: &Path) -> Result<u32, EngineOpenError> {
    probe_wal_sidecar(path)?;
    let connection = Connection::open_with_flags(
        read_only_sqlite_uri(path),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| map_open_sqlite_error(error, OpenStage::HeaderProbe))?;
    connection
        .pragma_update(None, "query_only", "ON")
        .map_err(|error| map_open_sqlite_error(error, OpenStage::SchemaProbe))?;
    probe_database_header(&connection)?;
    probe_open_integrity(&connection)?;
    connection
        .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
        .map_err(|error| map_open_sqlite_error(error, OpenStage::SchemaProbe))
}

fn read_immutable_schema_version(path: &Path) -> Result<u32, EngineOpenError> {
    let connection = Connection::open_with_flags(
        immutable_uri(path),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| map_open_sqlite_error(error, OpenStage::HeaderProbe))?;
    connection
        .pragma_update(None, "query_only", "ON")
        .map_err(|error| map_open_sqlite_error(error, OpenStage::SchemaProbe))?;
    probe_database_header(&connection)?;
    probe_open_integrity(&connection)?;
    connection
        .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
        .map_err(|error| map_open_sqlite_error(error, OpenStage::SchemaProbe))
}

pub(crate) fn has_no_shm_and_empty_wal(path: &Path) -> bool {
    let mut shm = path.as_os_str().to_os_string();
    shm.push("-shm");
    let shm_absent = matches!(
        std::fs::symlink_metadata(PathBuf::from(shm)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    );
    if !shm_absent {
        return false;
    }
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    match std::fs::symlink_metadata(PathBuf::from(wal)) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Ok(meta) => meta.file_type().is_file() && meta.len() == 0,
        Err(_) => false,
    }
}

fn wal_checksum(bytes: &[u8], (mut s0, mut s1): (u32, u32), big_endian: bool) -> (u32, u32) {
    for chunk in bytes.chunks_exact(8) {
        let (x0, x1) = if big_endian {
            (
                u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
            )
        } else {
            (
                u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
            )
        };
        s0 = s0.wrapping_add(x0).wrapping_add(s1);
        s1 = s1.wrapping_add(x1).wrapping_add(s0);
    }
    (s0, s1)
}

/// Pure read-only scan of `<db>-wal` committed frames for Page 1's `user_version`
/// (SQLite file format §1.3.12 offset 60, §4 WAL checksums). Opens only `-wal`
/// (where SQLite holds zero `fcntl` locks) so legacy prior-schema WAL DBs are refused
/// without creating or mutating `-shm` and without dropping same-process POSIX locks.
pub(crate) fn read_committed_wal_user_version(path: &Path) -> Option<u32> {
    use std::io::Read;

    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    let wal_path = PathBuf::from(wal);
    let mut file = open_regular_file_nofollow(&wal_path, false, false).ok()?;
    let mut header = [0u8; 32];
    file.read_exact(&mut header).ok()?;
    let magic = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
    let big_endian = match magic {
        0x377f_0682 => false,
        0x377f_0683 => true,
        _ => return None,
    };
    let format = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    if format != 3_007_000 {
        return None;
    }
    let raw_page_size = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
    let page_size: usize = match raw_page_size {
        1 => 65_536,
        n if (512..=65_536).contains(&n) && n.is_power_of_two() => n as usize,
        _ => return None,
    };
    let salt1 = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
    let salt2 = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
    let hdr_s0 = u32::from_be_bytes([header[24], header[25], header[26], header[27]]);
    let hdr_s1 = u32::from_be_bytes([header[28], header[29], header[30], header[31]]);
    let mut cksum = wal_checksum(&header[0..24], (0, 0), big_endian);
    if cksum != (hdr_s0, hdr_s1) {
        return None;
    }

    let mut frame_hdr = [0u8; 24];
    let mut page_buf = vec![0u8; page_size];
    let mut pending_page1_uv: Option<u32> = None;
    let mut committed_uv: Option<u32> = None;
    loop {
        if file.read_exact(&mut frame_hdr).is_err() {
            break;
        }
        if file.read_exact(&mut page_buf).is_err() {
            break;
        }
        let pgno = u32::from_be_bytes([frame_hdr[0], frame_hdr[1], frame_hdr[2], frame_hdr[3]]);
        let db_size = u32::from_be_bytes([frame_hdr[4], frame_hdr[5], frame_hdr[6], frame_hdr[7]]);
        let f_salt1 =
            u32::from_be_bytes([frame_hdr[8], frame_hdr[9], frame_hdr[10], frame_hdr[11]]);
        let f_salt2 =
            u32::from_be_bytes([frame_hdr[12], frame_hdr[13], frame_hdr[14], frame_hdr[15]]);
        if f_salt1 != salt1 || f_salt2 != salt2 {
            break;
        }
        let f_s0 = u32::from_be_bytes([frame_hdr[16], frame_hdr[17], frame_hdr[18], frame_hdr[19]]);
        let f_s1 = u32::from_be_bytes([frame_hdr[20], frame_hdr[21], frame_hdr[22], frame_hdr[23]]);
        cksum = wal_checksum(&frame_hdr[0..8], cksum, big_endian);
        cksum = wal_checksum(&page_buf, cksum, big_endian);
        if cksum != (f_s0, f_s1) {
            break;
        }
        if pgno == 1 && page_buf.len() >= 64 {
            pending_page1_uv =
                Some(u32::from_be_bytes([page_buf[60], page_buf[61], page_buf[62], page_buf[63]]));
        }
        if db_size != 0 {
            if let Some(uv) = pending_page1_uv.take() {
                committed_uv = Some(uv);
            }
        }
    }
    committed_uv
}

/// Read the SQLite 100-byte file header via SQLite's own `immutable=1` VFS file handle
/// (`SQLITE_FCNTL_FILE_POINTER` + `xRead(0..100)`), verifying regular-file / non-symlink /
/// length preconditions via `symlink_metadata` (`lstat`, zero raw `File::open` on `<db>` so
/// closing never drops sibling same-process POSIX `fcntl` locks on `<db>` — `P1-1`).
///
/// Skips `sqlite3Init` offset-100 schema parsing (preserving mid-checkpoint Page-1 recovery),
/// creates/mutates zero `-shm` bytes, and returns the big-endian `u32` `user_version` at
/// bytes `60..64`.
pub(crate) fn read_sqlite_header_user_version(path: &Path) -> Result<u32, EngineOpenError> {
    let header_malformed = || {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::HeaderMalformed,
            stage: OpenStage::HeaderProbe,
            locator: CorruptionLocator::FileOffset { offset: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_HEADER",
                doc_anchor: "design/recovery.md#header-malformed",
            },
        })
    };

    let meta = std::fs::symlink_metadata(path).map_err(|_| EngineOpenError::Io {
        message: "database file is inaccessible or a symlink".to_string(),
    })?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(EngineOpenError::Io {
                message: "database file is inaccessible or a symlink".to_string(),
            });
        }
    }
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(EngineOpenError::Io {
            message: "database file is inaccessible or a symlink".to_string(),
        });
    }
    if meta.len() < 100 {
        return Err(header_malformed());
    }

    let connection = Connection::open_with_flags(
        immutable_uri(path),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| map_open_sqlite_error(error, OpenStage::HeaderProbe))?;

    let mut p_file: *mut rusqlite::ffi::sqlite3_file = std::ptr::null_mut();
    // SAFETY: `connection.handle()` is a valid live `sqlite3*`, `c"main"` is NUL-terminated
    // `*const c_char`, and `p_file` is a valid aligned out-pointer for `SQLITE_FCNTL_FILE_POINTER`.
    let fcntl_rc = unsafe {
        rusqlite::ffi::sqlite3_file_control(
            connection.handle(),
            c"main".as_ptr(),
            rusqlite::ffi::SQLITE_FCNTL_FILE_POINTER,
            (&raw mut p_file).cast::<std::ffi::c_void>(),
        )
    };
    if fcntl_rc != rusqlite::ffi::SQLITE_OK || p_file.is_null() {
        return Err(EngineOpenError::Io {
            message: "database file header VFS handle could not be obtained".to_string(),
        });
    }

    let mut header = [0u8; 100];
    // SAFETY: `p_file` is owned by `connection` (alive across this call); we check
    // `pMethods` and `xRead` non-null before invoking `xRead(p_file, buf, 100, 0)`.
    let read_rc = unsafe {
        let methods = (*p_file).pMethods;
        if methods.is_null() {
            return Err(EngineOpenError::Io {
                message: "database file header VFS methods unavailable".to_string(),
            });
        }
        let Some(x_read) = (*methods).xRead else {
            return Err(EngineOpenError::Io {
                message: "database file header VFS xRead unavailable".to_string(),
            });
        };
        x_read(p_file, header.as_mut_ptr().cast::<std::ffi::c_void>(), 100, 0)
    };
    if read_rc == rusqlite::ffi::SQLITE_IOERR_SHORT_READ {
        return Err(header_malformed());
    }
    if read_rc != rusqlite::ffi::SQLITE_OK {
        return Err(EngineOpenError::Io {
            message: "database file header could not be read".to_string(),
        });
    }
    if &header[0..16] != b"SQLite format 3\0" {
        return Err(header_malformed());
    }
    Ok(u32::from_be_bytes([header[60], header[61], header[62], header[63]]))
}

pub(crate) fn read_schema_version_without_shm_restore(path: &Path) -> Result<u32, EngineOpenError> {
    validate_sqlite_sidecars(path)?;
    probe_wal_sidecar(path)?;
    if has_no_shm_and_empty_wal(path) {
        return read_immutable_schema_version(path);
    }
    // Check main DB's 100-byte header directly + pure read-only WAL Page 1 before
    // touching SQLite WAL/SHM. Never open `main.sqlite?immutable=1` here: it scans
    // `sqlite_schema` ignoring `-wal` and falsely fails `SQLITE_CORRUPT` after a
    // mid-checkpoint crash while committed schema pages live in `-wal`.
    // If the effective schema version is non-current (e.g. legacy Schema 32/33/34),
    // refuse immediately with zero `-shm` creation or mutation and zero `ShmSnapshot`.
    let main_uv = read_sqlite_header_user_version(path)?;
    let wal_uv = read_committed_wal_user_version(path);
    let effective_uv = wal_uv.unwrap_or(main_uv);
    if effective_uv != SCHEMA_VERSION {
        return Ok(effective_uv);
    }
    // Current schema candidate with active WAL/SHM: run full WAL-aware SQLite
    // read-only probe (`mode=ro`) coherently over `main + -wal` without touching
    // or restoring `-shm`.
    read_effective_schema_version(path)
}

pub(crate) fn ensure_existing_database_present(path: &Path) -> Result<(), EngineOpenError> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(EngineOpenError::DatabaseNotFound { path: path.to_path_buf() });
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "database candidate metadata is not accessible".to_string(),
            });
        }
    };
    if metadata.len() == 0 {
        return Err(EngineOpenError::DatabaseNotFound { path: path.to_path_buf() });
    }
    Ok(())
}

pub(crate) fn admit_current_database(path: &Path) -> Result<(), EngineOpenError> {
    admit_current_database_with_create(path, true)
}

fn admit_current_database_with_create(
    path: &Path,
    create_if_missing: bool,
) -> Result<(), EngineOpenError> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if create_if_missing {
                validate_sqlite_sidecars(path)?;
                Ok(())
            } else {
                Err(EngineOpenError::DatabaseNotFound { path: path.to_path_buf() })
            };
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "database candidate metadata is not accessible".to_string(),
            })
        }
    };
    if metadata.len() == 0 {
        return if create_if_missing {
            validate_sqlite_sidecars(path)?;
            Ok(())
        } else {
            Err(EngineOpenError::DatabaseNotFound { path: path.to_path_buf() })
        };
    }
    validate_sqlite_sidecars(path)?;
    let shm_existed_before = shm_sidecar_exists(path)?;
    let schema_result = read_schema_version_without_shm_restore(path);
    match schema_result {
        Ok(seen) if seen == SCHEMA_VERSION => Ok(()),
        Ok(seen) => {
            if !shm_existed_before {
                cleanup_newly_created_shm(path);
            }
            Err(EngineOpenError::IncompatibleSchemaVersion { seen, supported: SCHEMA_VERSION })
        }
        Err(error) => {
            if !shm_existed_before {
                cleanup_newly_created_shm(path);
            }
            Err(error)
        }
    }
}

/// Verify that database sidecars (`-wal`, `-shm`, `-journal`, `.rlock`), if
/// present, are regular files and not symlinks, directories, FIFOs, sockets,
/// device nodes, or Windows reparse points. Must run before SQLite opens `<db>`.
pub(crate) fn validate_sqlite_sidecars(db_path: &Path) -> Result<(), EngineOpenError> {
    for suffix in ["-wal", "-shm", "-journal", ".rlock"] {
        let mut sidecar = db_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar_path = PathBuf::from(sidecar);
        let meta = match std::fs::symlink_metadata(&sidecar_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                return Err(EngineOpenError::Io {
                    message: format!("database {suffix} sidecar metadata is not accessible"),
                });
            }
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return Err(EngineOpenError::Io {
                    message: format!("database {suffix} sidecar is a reparse point"),
                });
            }
        }
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(EngineOpenError::Io {
                message: format!("database {suffix} sidecar is not a regular file"),
            });
        }
    }
    Ok(())
}

pub(crate) fn is_fresh_database_path(path: &Path) -> bool {
    ["", "-wal", "-shm", "-journal"].iter().all(|suffix| {
        let mut candidate = path.as_os_str().to_os_string();
        candidate.push(suffix);
        match std::fs::symlink_metadata(PathBuf::from(candidate)) {
            Ok(metadata) => {
                !metadata.file_type().is_symlink()
                    && metadata.file_type().is_file()
                    && metadata.len() == 0
            }
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        }
    })
}

pub(crate) fn canonical_database_path(path: &Path) -> Result<PathBuf, EngineOpenError> {
    #[cfg(windows)]
    crate::connection_runtime::ensure_sqlite_local_verbatim_path_safe(path)?;
    match path.canonicalize() {
        Ok(canonical) => {
            #[cfg(windows)]
            crate::connection_runtime::ensure_sqlite_local_verbatim_path_safe(&canonical)?;
            return Ok(canonical);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "database path is not accessible".to_string(),
            })
        }
    }
    // `canonicalize` reports NotFound for both a genuinely absent file and a
    // dangling final-component symlink. Only the former is a legal fresh-path
    // bootstrap; treating the latter as a filename would create a split lock
    // namespace beside the alias. If a concurrent writer created a regular file
    // between `canonicalize()` and `symlink_metadata()`, retry canonicalize.
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_symlink() => match path.canonicalize() {
            Ok(canonical) => {
                #[cfg(windows)]
                crate::connection_runtime::ensure_sqlite_local_verbatim_path_safe(&canonical)?;
                return Ok(canonical);
            }
            Err(err)
                if err.kind() == std::io::ErrorKind::NotFound
                    && std::fs::symlink_metadata(path)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
            Err(_) => {
                return Err(EngineOpenError::Io {
                    message: "database path does not resolve to an accessible file".to_string(),
                })
            }
        },
        Ok(_) => {
            return Err(EngineOpenError::Io {
                message: "database path does not resolve to an accessible file".to_string(),
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "database path is not accessible".to_string(),
            })
        }
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canonical_parent = parent.canonicalize().map_err(|_| EngineOpenError::Io {
        message: "database parent directory is not accessible".to_string(),
    })?;
    let file_name = path.file_name().ok_or_else(|| EngineOpenError::Io {
        message: "database path has no file name".to_string(),
    })?;

    let canonical = canonical_parent.join(file_name);
    #[cfg(windows)]
    crate::connection_runtime::ensure_sqlite_local_verbatim_path_safe(&canonical)?;
    Ok(canonical)
}

pub(crate) struct PendingDatabaseLock {
    file: Option<File>,
    lock_path: PathBuf,
    created: bool,
}

impl PendingDatabaseLock {
    pub(crate) fn initialize_in_place(&mut self) -> Result<(), EngineOpenError> {
        let pid = std::process::id().to_string();
        let write_res = {
            let file = self.file.as_mut().expect("pending database lock retains its file");
            file.set_len(0)
                .and_then(|()| file.seek(SeekFrom::Start(0)))
                .and_then(|_| file.write_all(pid.as_bytes()))
        };
        if write_res.is_err() {
            self.cleanup_inner();
            return Err(EngineOpenError::Io {
                message: "could not initialize database lock file".to_string(),
            });
        }
        self.created = false;
        Ok(())
    }

    pub(crate) fn initialize(mut self) -> Result<File, EngineOpenError> {
        self.initialize_in_place()?;
        Ok(self.file.take().expect("initialized database lock retains its file"))
    }

    pub(crate) fn cleanup_if_created(mut self) {
        self.cleanup_inner();
    }

    fn cleanup_inner(&mut self) {
        #[cfg(unix)]
        {
            // Unlink while holding the exclusive flock so another opener cannot
            // create and lock a new sidecar at the same path before we unlink it.
            if self.created && self.file.is_some() {
                let _ = std::fs::remove_file(&self.lock_path);
                self.created = false;
            }
            if let Some(file) = self.file.take() {
                let _ = file.unlock();
            }
        }
        #[cfg(not(unix))]
        {
            let mut unlinked = false;
            if self.created {
                if let Some(file) = self.file.as_ref() {
                    unlinked = windows_unlink_locked_file(file, &self.lock_path);
                    self.created = false;
                }
            }
            if let Some(file) = self.file.take() {
                // When POSIX-semantics delete disposition succeeded, let `drop(file)` /
                // `CloseHandle` commit the namespace unlink and release the lock atomically
                // in `NtClose` rather than calling `unlock()` beforehand.
                if !unlinked {
                    let _ = file.unlock();
                }
            }
        }
    }
}

#[cfg(windows)]
fn windows_unlink_locked_file(file: &File, path: &Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        FileDispositionInfoEx, SetFileInformationByHandle, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX,
    };

    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    // SAFETY: `file` is a valid open handle with DELETE access requested when created;
    // `info` is a stack-allocated `FILE_DISPOSITION_INFO_EX` struct with exact byte size.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as HANDLE,
            FileDispositionInfoEx,
            (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok != 0 {
        return true;
    }
    // Fallback for filesystems that do not support POSIX-delete disposition (e.g. FAT32):
    // attempt `remove_file` while still holding the exclusive lock.
    std::fs::remove_file(path).is_ok()
}

impl Drop for PendingDatabaseLock {
    fn drop(&mut self) {
        self.cleanup_inner();
    }
}

/// Open a regular file without following symlinks or Windows reparse points.
///
/// Rejects symlinks, FIFOs, sockets, device nodes, directories, and Windows
/// reparse points fail-closed before any flock or I/O occurs (`PR-06`).
pub(crate) fn open_regular_file_nofollow(
    path: &Path,
    write: bool,
    create_new: bool,
) -> std::io::Result<File> {
    open_regular_file_nofollow_inner(path, write, create_new, false)
}

fn open_regular_file_nofollow_inner(
    path: &Path,
    write: bool,
    create_new: bool,
    request_delete: bool,
) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    if write {
        opts.write(true);
    }
    if create_new {
        opts.create_new(true);
    }
    #[cfg(unix)]
    {
        let _ = request_delete;
        if create_new {
            opts.mode(0o600);
        }
        // Include O_NONBLOCK so a FIFO planted at a lock/sidecar path never
        // blocks indefinitely in open(2); clear O_NONBLOCK below once regular
        // file verification succeeds.
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const DELETE: u32 = 0x0001_0000;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;
        if create_new && request_delete {
            opts.access_mode(GENERIC_READ | GENERIC_WRITE | DELETE);
            opts.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
        }
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "lock path is a reparse point",
            ));
        }
    }
    if !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "lock path is not a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let fd = file.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 {
            return Err(std::io::Error::last_os_error());
        }
        if (flags & libc::O_NONBLOCK) != 0 {
            let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) };
            if rc < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
    }
    Ok(file)
}

pub(crate) const RLOCK_SUFFIX: &str = ".rlock";

pub(crate) fn rlock_path(path: &Path) -> PathBuf {
    let mut out = path.as_os_str().to_os_string();
    out.push(RLOCK_SUFFIX);
    PathBuf::from(out)
}

pub(crate) fn is_readonly_or_permission_error(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
    ) {
        return true;
    }
    #[cfg(unix)]
    {
        matches!(err.raw_os_error(), Some(libc::EACCES | libc::EROFS | libc::EPERM))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Emit a structured `tracing::warn!` if `path` resides on a detected network or
/// remote filesystem (NFS, SMB/CIFS, FUSE, remote Windows drive / UNC path).
/// Never writes probe files and never prints to stdout.
pub(crate) fn warn_if_network_filesystem(path: &Path) {
    if let Some(fs_label) = detect_network_filesystem(path) {
        tracing::warn!(
            "fathomdb::locking: database path appears to be on a network/remote filesystem ({fs_label}); FathomDB file locking and SQLite WAL require a local filesystem"
        );
    }
}

fn detect_network_filesystem(path: &Path) -> Option<&'static str> {
    let _ = path;
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let probe = if path.exists() { path } else { path.parent().unwrap_or(path) };
        let c_path = CString::new(probe.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c_path.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let f_type = stat.f_type as u32;
        return match f_type {
            0x6969 => Some("nfs"),
            0x517b => Some("smb"),
            0xfe53_4d42 => Some("smb2"),
            0xff53_4d42 => Some("cifs"),
            0x6573_5546 | 0x6573_5543 => Some("fuse"),
            0x5346_414f => Some("afs"),
            0x00c3_6400 => Some("ceph"),
            0x0102_1997 => Some("9p"),
            _ => None,
        };
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{CStr, CString};
        use std::os::unix::ffi::OsStrExt;

        let probe = if path.exists() { path } else { path.parent().unwrap_or(path) };
        let c_path = CString::new(probe.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c_path.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        // Always use `std::os::raw::c_char` at C interop boundaries (portable across x86_64/aarch64).
        let fstype_ptr: *const std::os::raw::c_char = stat.f_fstypename.as_ptr();
        let fstype = unsafe { CStr::from_ptr(fstype_ptr) }.to_str().ok()?;
        return match fstype {
            "nfs" => Some("nfs"),
            "smbfs" => Some("smbfs"),
            "afpfs" => Some("afpfs"),
            "webdav" => Some("webdav"),
            "macfuse" | "osxfuse" | "fuse" | "fusefs" => Some("fuse"),
            _ => None,
        };
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

        const DRIVE_REMOTE: u32 = 4;
        let raw = path.to_string_lossy();
        let is_unc =
            (raw.starts_with(r"\\") && !raw.starts_with(r"\\?\") && !raw.starts_with(r"\\.\"))
                || raw.get(..8).is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"));
        if is_unc {
            return Some("unc");
        }
        let simplified = crate::connection_runtime::sqlite_runtime_path(path);
        let text = simplified.to_string_lossy();
        let bytes = text.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let root = format!("{}:\\", bytes[0] as char);
            let wide: Vec<u16> = std::ffi::OsStr::new(&root).encode_wide().chain(Some(0)).collect();
            // SAFETY: `wide` is a NUL-terminated UTF-16 drive root string.
            if unsafe { GetDriveTypeW(wide.as_ptr()) } == DRIVE_REMOTE {
                return Some("remote_drive");
            }
        }
        return None;
    }
    #[allow(unreachable_code)]
    None
}

/// Held exclusive maintenance locks after `.lock` has been initialized.
///
/// Field declaration order guarantees `_rlock` is dropped strictly before `_lock`
/// (exact reverse of canonical acquisition order `<db>.lock -> <db>.rlock`).
#[allow(dead_code)]
pub(crate) struct InitializedMaintenanceLock {
    _rlock: File,
    _lock: File,
}

/// Exclusive maintenance lock enforcing canonical order `<db>.lock -> <db>.rlock`.
///
/// Field declaration order guarantees reverse drop order (`_rlock` dropped before
/// `pending_lock`). `<db>.rlock` is never unlinked (eliminating split-inode races).
#[allow(dead_code)]
pub(crate) struct ExclusiveMaintenanceLock {
    _rlock: File,
    pending_lock: PendingDatabaseLock,
}

#[allow(dead_code)]
impl ExclusiveMaintenanceLock {
    pub(crate) fn acquire(canonical_path: &Path) -> Result<Self, EngineOpenError> {
        let pending_lock = acquire_lock_without_metadata_mutation(canonical_path)?;
        let rlock = match acquire_rlock_exclusive(canonical_path) {
            Ok(file) => file,
            Err(err) => {
                pending_lock.cleanup_if_created();
                return Err(err);
            }
        };
        Ok(Self { _rlock: rlock, pending_lock })
    }

    /// Acquire canonical `.lock -> .rlock` exclusively, returning `Ok(None)` only
    /// when opening/creating `.lock` or `.rlock` genuinely fails with `EACCES`/`EROFS`
    /// (read-only directory or read-only sidecar, after bounded Windows delete-pending
    /// retries). Never unlinks a lockfile while unlocked.
    pub(crate) fn acquire_or_ro_dir(
        canonical_path: &Path,
    ) -> Result<Option<Self>, EngineOpenError> {
        let lp = lock_path(canonical_path);
        let Some(pending_lock) = acquire_pending_lock_inner(&lp, true)? else {
            return Ok(None);
        };

        let rp = rlock_path(canonical_path);
        let rlock_file = match open_regular_file_nofollow(&rp, true, true) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                match open_regular_file_nofollow(&rp, true, false) {
                    Ok(file) => file,
                    Err(open_err) if is_readonly_or_permission_error(&open_err) => {
                        pending_lock.cleanup_if_created();
                        return Ok(None);
                    }
                    Err(_) => {
                        pending_lock.cleanup_if_created();
                        return Err(EngineOpenError::Io {
                            message: "could not open database reader lock file (symlink or non-regular file refused)"
                                .to_string(),
                        });
                    }
                }
            }
            Err(error) if is_readonly_or_permission_error(&error) => {
                pending_lock.cleanup_if_created();
                return Ok(None);
            }
            Err(_) => {
                pending_lock.cleanup_if_created();
                return Err(EngineOpenError::Io {
                    message: "could not open database reader lock file".to_string(),
                });
            }
        };
        match rlock_file.try_lock() {
            Ok(()) => Ok(Some(Self { _rlock: rlock_file, pending_lock })),
            Err(std::fs::TryLockError::WouldBlock) => {
                drop(rlock_file);
                pending_lock.cleanup_if_created();
                Err(EngineOpenError::DatabaseLocked { holder_pid: None })
            }
            Err(_) => {
                drop(rlock_file);
                pending_lock.cleanup_if_created();
                Err(EngineOpenError::Io {
                    message: "could not acquire exclusive database reader lock".to_string(),
                })
            }
        }
    }

    pub(crate) fn pending_lock_mut(&mut self) -> &mut PendingDatabaseLock {
        &mut self.pending_lock
    }

    pub(crate) fn initialize(mut self) -> Result<InitializedMaintenanceLock, EngineOpenError> {
        self.pending_lock.initialize_in_place()?;
        let lock =
            self.pending_lock.file.take().expect("initialized database lock retains its file");
        Ok(InitializedMaintenanceLock { _rlock: self._rlock, _lock: lock })
    }

    pub(crate) fn cleanup_if_created(self) {
        let Self { _rlock, pending_lock } = self;
        drop(_rlock);
        pending_lock.cleanup_if_created();
    }
}

/// Ensure the 0-byte `<db>.rlock` sidecar exists after a writable open has passed
/// admission (never unlinked). Allows subsequent `open_readonly` readers to take the
/// fast shared-lock path without contending on `.lock`.
fn ensure_rlock_exists(canonical_path: &Path) {
    let rlock = rlock_path(canonical_path);
    match open_regular_file_nofollow(&rlock, true, true) {
        Ok(file) => drop(file),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => {}
    }
}

/// Acquire an exclusive lock on `<db>.rlock` (creating the 0-byte sidecar if absent,
/// never unlinking it on close or error).
pub(crate) fn acquire_rlock_exclusive(canonical_path: &Path) -> Result<File, EngineOpenError> {
    let rlock = rlock_path(canonical_path);
    let file = match open_regular_file_nofollow(&rlock, true, true) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            open_regular_file_nofollow(&rlock, true, false).map_err(|_| EngineOpenError::Io {
                message:
                    "could not open database reader lock file (symlink or non-regular file refused)"
                        .to_string(),
            })?
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "could not open database reader lock file".to_string(),
            });
        }
    };
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err(EngineOpenError::DatabaseLocked { holder_pid: None })
        }
        Err(_) => Err(EngineOpenError::Io {
            message: "could not acquire exclusive database reader lock".to_string(),
        }),
    }
}

pub(crate) enum ReadOnlyLockAcquisition {
    /// Held shared lock on 0-byte `<db>.rlock` (`O_RDONLY`-compatible handle; never unlinked).
    Shared(File),
    /// Read-only directory fallback gated on Spike A `A6` preconditions (`immutable=1`),
    /// retaining an `O_RDONLY` shared lock on `<db>.lock` whenever `<db>.lock` exists (`P1-2`).
    ImmutableRoDir { shared_lock: Option<File> },
}

enum ReadOnlyEmbedderSource {
    Choice(EmbedderChoice),
    #[cfg(any(test, feature = "test-hooks"))]
    Injected(Arc<dyn Embedder>),
}

/// Strictly verify all three Spike A `A6` preconditions before permitting `immutable=1`:
/// 1. If `<db>.lock` exists, acquire and RETAIN an `O_RDONLY` `try_lock_shared()` handle
///    for the lifetime of the reader (`P1-2`, even when `<db>.rlock` also exists, so a
///    subsequent `chmod 0555 -> 0755` cannot admit a concurrent writer underneath `immutable=1`).
///    When neither `<db>.lock` nor `<db>.rlock` exists (exported read-only snapshot on
///    read-only media per `ADR-0.8.38 #108` §1.6), returns `Ok(None)` without ever opening
///    a raw-FD lock on `<db>` itself (`P1-1`).
/// 2. `<db>-shm` is absent.
/// 3. `<db>-wal` is absent or has length `0` bytes (never drop uncommitted WAL rows).
pub(crate) fn check_ro_dir_immutable_preconditions(
    canonical_path: &Path,
) -> Result<Option<File>, EngineOpenError> {
    let lock = lock_path(canonical_path);
    let shared_lock = match open_regular_file_nofollow(&lock, false, false) {
        Ok(file) => match file.try_lock_shared() {
            Ok(()) => Some(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(EngineOpenError::DatabaseLocked { holder_pid: read_holder_pid(&lock) });
            }
            Err(_) => {
                return Err(EngineOpenError::Io {
                    message: "could not probe database writer lock in read-only directory"
                        .to_string(),
                });
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "database lock file is inaccessible or a symlink".to_string(),
            });
        }
    };

    let mut shm = canonical_path.as_os_str().to_os_string();
    shm.push("-shm");
    match std::fs::symlink_metadata(PathBuf::from(shm)) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(EngineOpenError::Io {
                message: "read-only directory immutable fallback refused: -shm sidecar is present"
                    .to_string(),
            });
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "could not inspect -shm sidecar in read-only directory".to_string(),
            });
        }
    }

    let mut wal = canonical_path.as_os_str().to_os_string();
    wal.push("-wal");
    match std::fs::symlink_metadata(PathBuf::from(wal)) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Ok(meta) if meta.file_type().is_file() && meta.len() == 0 => {}
        Ok(_) => {
            return Err(EngineOpenError::Io {
                message:
                    "read-only directory immutable fallback refused: non-empty or non-regular -wal sidecar"
                        .to_string(),
            });
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "could not inspect -wal sidecar in read-only directory".to_string(),
            });
        }
    }

    Ok(shared_lock)
}

/// Acquire a shared reader lock on `<db>.rlock` (using an `O_RDONLY`-compatible handle
/// once created; never unlinking `<db>.rlock`), or fall back to gated `immutable=1`
/// when `<db>.rlock` creation/open fails with `EACCES`/`EROFS` and all Spike A `A6`
/// preconditions hold.
pub(crate) fn acquire_rlock_shared(
    canonical_path: &Path,
) -> Result<ReadOnlyLockAcquisition, EngineOpenError> {
    let rlock = rlock_path(canonical_path);
    let file = match open_regular_file_nofollow(&rlock, false, false) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match open_regular_file_nofollow(&rlock, true, true) {
                Ok(created) => {
                    // Drop the write-creating handle and reopen `O_RDONLY` so the held
                    // descriptor carries no write permission (`.rlock` is never unlinked).
                    drop(created);
                    open_regular_file_nofollow(&rlock, false, false).map_err(|_| {
                        EngineOpenError::Io {
                            message: "could not reopen newly created database reader lock file"
                                .to_string(),
                        }
                    })?
                }
                Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {
                    open_regular_file_nofollow(&rlock, false, false).map_err(|_| {
                        EngineOpenError::Io {
                            message: "could not open database reader lock file (symlink or non-regular file refused)"
                                .to_string(),
                        }
                    })?
                }
                Err(create_err) if is_readonly_or_permission_error(&create_err) => {
                    let shared_lock = check_ro_dir_immutable_preconditions(canonical_path)?;
                    return Ok(ReadOnlyLockAcquisition::ImmutableRoDir { shared_lock });
                }
                Err(_) => {
                    return Err(EngineOpenError::Io {
                        message: "could not create database reader lock file".to_string(),
                    });
                }
            }
        }
        Err(err) if is_readonly_or_permission_error(&err) => {
            let shared_lock = check_ro_dir_immutable_preconditions(canonical_path)?;
            return Ok(ReadOnlyLockAcquisition::ImmutableRoDir { shared_lock });
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message:
                    "could not open database reader lock file (symlink or non-regular file refused)"
                        .to_string(),
            });
        }
    };

    match file.try_lock_shared() {
        Ok(()) => Ok(ReadOnlyLockAcquisition::Shared(file)),
        Err(std::fs::TryLockError::WouldBlock) => Err(EngineOpenError::DatabaseLocked {
            holder_pid: read_holder_pid(&lock_path(canonical_path)),
        }),
        Err(_) => Err(EngineOpenError::Io {
            message: "could not acquire shared database reader lock".to_string(),
        }),
    }
}

/// Shared `.lock` open helper with bounded retries on transient unlink races
/// (`AlreadyExists` -> `NotFound`) and Windows delete-pending `PermissionDenied`
/// windows (preventing false RO-dir fallback or spurious open failures).
fn open_lock_file_with_retry(lock_path: &Path) -> Result<(File, bool), std::io::Error> {
    let mut attempts = 0u8;
    loop {
        match open_regular_file_nofollow_inner(lock_path, true, true, true) {
            Ok(file) => return Ok((file, true)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                match open_regular_file_nofollow_inner(lock_path, true, false, false) {
                    Ok(file) => return Ok((file, false)),
                    Err(open_err)
                        if open_err.kind() == std::io::ErrorKind::NotFound && attempts < 8 =>
                    {
                        attempts += 1;
                        continue;
                    }
                    #[cfg(windows)]
                    Err(open_err)
                        if open_err.kind() == std::io::ErrorKind::PermissionDenied
                            && attempts < 5 =>
                    {
                        attempts += 1;
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(open_err) => return Err(open_err),
                }
            }
            #[cfg(windows)]
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied && attempts < 5 => {
                // Transient delete-pending window on Windows when a sibling process is
                // unlinking its newly-created lockfile on refusal.
                attempts += 1;
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
fn locked_file_matches_live_path(lock_file: &File, lock_path: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let fd_meta = lock_file.metadata()?;
    match std::fs::symlink_metadata(lock_path) {
        Ok(path_meta) => Ok(path_meta.file_type().is_file()
            && fd_meta.dev() == path_meta.dev()
            && fd_meta.ino() == path_meta.ino()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
fn windows_file_identity(file: &File) -> std::io::Result<(u32, u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `file` is a valid open handle and `info` is a stack-allocated
    // `BY_HANDLE_FILE_INFORMATION` struct initialized to zero.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut info) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((info.nNumberOfLinks, info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

#[cfg(windows)]
fn locked_file_matches_live_path(lock_file: &File, lock_path: &Path) -> std::io::Result<bool> {
    let (links, vol, hi, lo) = windows_file_identity(lock_file)?;
    if links == 0 {
        return Ok(false);
    }
    match open_regular_file_nofollow(lock_path, false, false) {
        Ok(probe) => {
            let (p_links, p_vol, p_hi, p_lo) = windows_file_identity(&probe)?;
            Ok(p_links > 0 && (vol, hi, lo) == (p_vol, p_hi, p_lo))
        }
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

const LOCK_ACQUIRE_INODE_RETRIES: u8 = 8;

/// Acquire an exclusive OS lock on `lp` and verify the locked handle still matches
/// the live directory entry at `lp` before constructing [`PendingDatabaseLock`].
///
/// Never constructs `PendingDatabaseLock` prior to `try_lock()` succeeding, so an
/// unlocked handle can never unlink `lp` on drop.
fn acquire_pending_lock_inner(
    lp: &Path,
    allow_ro_dir_none: bool,
) -> Result<Option<PendingDatabaseLock>, EngineOpenError> {
    for _ in 0..LOCK_ACQUIRE_INODE_RETRIES {
        let (lock_file, created) = match open_lock_file_with_retry(lp) {
            Ok(pair) => pair,
            Err(error) if allow_ro_dir_none && is_readonly_or_permission_error(&error) => {
                return Ok(None);
            }
            Err(_) => {
                return Err(EngineOpenError::Io {
                    message:
                        "could not open database lock file (symlink or non-regular file refused)"
                            .to_string(),
                });
            }
        };

        match lock_file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                drop(lock_file);
                return Err(EngineOpenError::DatabaseLocked { holder_pid: read_holder_pid(lp) });
            }
            Err(_) => {
                drop(lock_file);
                return Err(EngineOpenError::Io {
                    message: "could not acquire database lock".to_string(),
                });
            }
        }

        match locked_file_matches_live_path(&lock_file, lp) {
            Ok(true) => {
                return Ok(Some(PendingDatabaseLock {
                    file: Some(lock_file),
                    lock_path: lp.to_path_buf(),
                    created,
                }));
            }
            Ok(false) => {
                let _ = lock_file.unlock();
                drop(lock_file);
                continue;
            }
            Err(_) => {
                let _ = lock_file.unlock();
                drop(lock_file);
                return Err(EngineOpenError::Io {
                    message: "could not verify database lock file identity".to_string(),
                });
            }
        }
    }

    Err(EngineOpenError::Io {
        message: "database lock file changed repeatedly during acquisition".to_string(),
    })
}

pub(crate) fn acquire_lock_without_metadata_mutation(
    path: &Path,
) -> Result<PendingDatabaseLock, EngineOpenError> {
    let lp = lock_path(path);
    Ok(acquire_pending_lock_inner(&lp, false)?
        .expect("allow_ro_dir_none=false never returns Ok(None)"))
}

pub(crate) fn lock_path(path: &Path) -> PathBuf {
    let mut lock_path = path.as_os_str().to_os_string();
    lock_path.push(LOCK_SUFFIX);
    PathBuf::from(lock_path)
}

fn read_holder_pid(path: &Path) -> Option<u32> {
    let mut file = open_regular_file_nofollow(path, false, false).ok()?;
    let mut buf = String::new();
    std::io::Read::read_to_string(&mut file, &mut buf).ok()?;
    buf.trim().parse().ok()
}

/// Non-creating read-only preflight for `open_with_choice_config_create_and_migrate`
/// when `wal_replication_mode == ExternalLitestream` and `<db>.rlock` does not yet
/// exist. Rejects persisted `Autonomous` stores before `acquire_rlock_exclusive`
/// creates `<db>.rlock`; older schemas or corrupt headers fall through to the
/// canonical migration/open error precedence.
pub(crate) fn preflight_external_litestream_policy_if_no_rlock(
    canonical_path: &Path,
    requested_policy: Option<PhysicalErasurePolicy>,
) -> Result<(), EngineOpenError> {
    if !matches!(
        open_regular_file_nofollow(&rlock_path(canonical_path), false, false),
        Err(ref err) if err.kind() == std::io::ErrorKind::NotFound
    ) {
        return Ok(());
    }
    configure_runtime_for_open().map_err(EngineOpenError::RuntimeConfiguration)?;
    if !matches!(
        read_schema_version_without_shm_restore(canonical_path),
        Ok(version) if version == SCHEMA_VERSION
    ) {
        return Ok(());
    }
    let prefer_immutable = has_no_shm_and_empty_wal(canonical_path);
    match erasure_maintenance::validate_policy_before_open(
        canonical_path,
        requested_policy,
        WalReplicationMode::ExternalLitestream,
        prefer_immutable,
        None,
    ) {
        Err(
            err @ EngineOpenError::EngineConfiguration(
                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
                | EngineConfigurationError::PhysicalErasurePolicyMismatch,
            ),
        ) => Err(err),
        _ => Ok(()),
    }
}

/// Shared `CurrentOnly` admission + persisted erasure-policy & vector-retention preflight
/// (`P1-1`, `P1-3`, `P2-05` `-shm` hygiene preserved without `ShmSnapshot`). Called
/// under `.lock` before CUDA pool claims / default-embedder load and skipped in
/// `open_with_migrations` when already pre-validated.
fn preflight_current_database_admission_and_policy(
    canonical_path: &Path,
    create_if_missing: bool,
    requested_policy: Option<PhysicalErasurePolicy>,
    wal_replication_mode: WalReplicationMode,
    requested_vector_retention: Option<VectorRetentionMode>,
) -> Result<(), EngineOpenError> {
    configure_runtime_for_open().map_err(EngineOpenError::RuntimeConfiguration)?;
    let shm_existed_before = shm_sidecar_exists(canonical_path)?;
    admit_current_database_with_create(canonical_path, create_if_missing)?;
    let prefer_immutable_policy_probe = has_no_shm_and_empty_wal(canonical_path);
    let policy_res = erasure_maintenance::validate_policy_before_open(
        canonical_path,
        requested_policy,
        wal_replication_mode,
        prefer_immutable_policy_probe,
        requested_vector_retention,
    );
    if let Err(error) = policy_res {
        if !shm_existed_before {
            cleanup_newly_created_shm(canonical_path);
        }
        return Err(error);
    }
    Ok(())
}

impl Engine {
    pub fn open(path: impl Into<PathBuf>) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_embedder_and_subscriber(
            path,
            default_embedder_identity(),
            None,
            None,
            None,
            &mut |_| {},
        )
    }

    /// Open an engine with an explicit [`EmbedderChoice`].
    ///
    /// Per `dev/design/embedder.md` §0 + the 0.7.1 EU-5 campaign, this is
    /// the canonical entry point for selecting how the workspace's
    /// default embedder is supplied. See [`EmbedderChoice`] for the
    /// semantics of each variant; in particular `Default` materializes
    /// the pinned BGE embedder via the loader when the `default-embedder`
    /// feature is enabled.
    pub fn open_with_choice(
        path: impl Into<PathBuf>,
        choice: EmbedderChoice,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_choice_and_config(path, choice, EngineConfig::default())
    }

    /// Open with an embedder choice and per-engine settings. Invalid settings
    /// fail before path, lock, provider, or SQLite side effects.
    pub fn open_with_choice_and_config(
        path: impl Into<PathBuf>,
        choice: EmbedderChoice,
        config: EngineConfig,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_choice_config_and_create(path, choice, config, true)
    }

    /// Open with an embedder choice, per-engine settings, and explicit missing-file
    /// policy (`EP-07`). Invalid settings fail before path, lock, provider, or
    /// SQLite side effects. When `create_if_missing` is `false`, missing or
    /// zero-length paths fail under the sidecar lock with
    /// [`EngineOpenError::DatabaseNotFound`] before CUDA pool claims or default
    /// embedder loading, removing the lock file only if this call created it.
    pub fn open_with_choice_config_and_create(
        path: impl Into<PathBuf>,
        choice: EmbedderChoice,
        config: EngineConfig,
        create_if_missing: bool,
    ) -> Result<OpenedEngine, EngineOpenError> {
        let resolved_config = ResolvedRuntimeConfiguration::resolve(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        crate::runtime_configuration::resolve_query_stop_words(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        let canonical_path = canonical_database_path(&path.into())?;
        if create_if_missing
            && is_fresh_database_path(&canonical_path)
            && resolved_config.wal_replication_mode == WalReplicationMode::ExternalLitestream
            && config.physical_erasure_policy != Some(PhysicalErasurePolicy::ExplicitMaintenance)
        {
            return Err(EngineOpenError::EngineConfiguration(
                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
            ));
        }
        let pending_lock = acquire_lock_without_metadata_mutation(&canonical_path)?;
        #[cfg(test)]
        run_admission_locked_hook_for_test(&canonical_path);
        if !create_if_missing {
            if let Err(error) = ensure_existing_database_present(&canonical_path) {
                pending_lock.cleanup_if_created();
                return Err(error);
            }
        }
        Self::open_with_choice_config_and_create_pre_locked(
            canonical_path,
            pending_lock,
            None,
            choice,
            config,
            create_if_missing,
        )
    }

    /// Open an existing FathomDB store in cross-process read-only mode
    /// (`ADR-0.8.38 #108`).
    ///
    /// Acquires a shared lock on `<db>.rlock` (coexisting with one live writer
    /// and `N` other read-only readers), opens SQLite strictly read-only with
    /// `PRAGMA query_only = ON`, performs zero boot-time writes, and spawns zero
    /// projection or physical-maintenance background threads.
    ///
    /// # Errors
    ///
    /// Returns [`EngineOpenError::DatabaseNotFound`] (with zero sidecar files
    /// created) when `path` does not exist or is empty,
    /// [`EngineOpenError::DatabaseLocked`] when an exclusive bootstrap or offline
    /// maintenance operation holds `<db>.rlock` (or a live writer holds `<db>.lock`
    /// inside a read-only directory), or typed schema/corruption/configuration/I/O
    /// errors.
    pub fn open_readonly(path: impl Into<PathBuf>) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_readonly_with_choice_and_config(
            path,
            EmbedderChoice::None,
            EngineConfig::default(),
        )
    }

    /// Open an existing FathomDB store in cross-process read-only mode with
    /// explicit per-engine settings.
    pub fn open_readonly_with_config(
        path: impl Into<PathBuf>,
        config: EngineConfig,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_readonly_with_choice_and_config(path, EmbedderChoice::None, config)
    }

    /// Open an existing FathomDB store in cross-process read-only mode with an
    /// explicit [`EmbedderChoice`] and [`EngineConfig`].
    pub fn open_readonly_with_choice_and_config(
        path: impl Into<PathBuf>,
        choice: EmbedderChoice,
        config: EngineConfig,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_readonly_inner(path.into(), ReadOnlyEmbedderSource::Choice(choice), config)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn open_readonly_with_embedder_for_test(
        path: impl Into<PathBuf>,
        embedder: Arc<dyn Embedder>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_readonly_inner(
            path.into(),
            ReadOnlyEmbedderSource::Injected(embedder),
            EngineConfig::default(),
        )
    }

    pub(crate) fn open_with_choice_config_and_create_pre_locked(
        canonical_path: PathBuf,
        pending_lock: PendingDatabaseLock,
        pre_locked_rlock: Option<File>,
        choice: EmbedderChoice,
        config: EngineConfig,
        create_if_missing: bool,
    ) -> Result<OpenedEngine, EngineOpenError> {
        let resolved_config = match ResolvedRuntimeConfiguration::resolve(&config) {
            Ok(resolved) => resolved,
            Err(error) => {
                drop(pre_locked_rlock);
                pending_lock.cleanup_if_created();
                return Err(EngineOpenError::EngineConfiguration(error));
            }
        };
        // Pre-validate fresh-DB / existing-DB admission and GDPR erasure policy
        // under `.lock` BEFORE irreversible CUDA pool claims or default embedder
        // loading (`ADR-0.8.38 #109`).
        let fresh_database = is_fresh_database_path(&canonical_path);
        if fresh_database {
            if !create_if_missing {
                drop(pre_locked_rlock);
                pending_lock.cleanup_if_created();
                return Err(EngineOpenError::DatabaseNotFound { path: canonical_path });
            }
            if resolved_config.wal_replication_mode == WalReplicationMode::ExternalLitestream
                && config.physical_erasure_policy
                    != Some(PhysicalErasurePolicy::ExplicitMaintenance)
            {
                drop(pre_locked_rlock);
                pending_lock.cleanup_if_created();
                return Err(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
                ));
            }
        } else if let Err(error) = preflight_current_database_admission_and_policy(
            &canonical_path,
            create_if_missing,
            config.physical_erasure_policy,
            resolved_config.wal_replication_mode,
            config.vector_retention,
        ) {
            drop(pre_locked_rlock);
            pending_lock.cleanup_if_created();
            return Err(error);
        }
        // Before the embedder choice: the default embedder's device probe
        // builds the process's first CUDA device.
        if let Err(error) = crate::runtime_configuration::claim_cuda_pool(&config) {
            drop(pre_locked_rlock);
            pending_lock.cleanup_if_created();
            return Err(EngineOpenError::EngineConfiguration(error));
        }
        #[cfg(feature = "default-reranker")]
        if let Err(error) = fathomdb_embedder::resolve_default_reranker_device_from_env() {
            drop(pre_locked_rlock);
            pending_lock.cleanup_if_created();
            return Err(EngineOpenError::RerankerDevicePolicy(error));
        }
        match choice {
            EmbedderChoice::Default => Self::open_default_embedder(
                canonical_path,
                Some(pending_lock),
                pre_locked_rlock,
                config,
                create_if_missing,
            ),
            EmbedderChoice::None => Self::open_with_migrations(
                canonical_path.clone(),
                DatabaseOpenPlan {
                    migrations: MIGRATIONS,
                    admission: DatabaseAdmission::CurrentOnly,
                    config,
                    create_if_missing,
                    pre_locked: Some((canonical_path, pending_lock)),
                    pre_locked_rlock,
                    operator_recovery_open: false,
                    hold_exclusive_rlock: false,
                    current_policy_prevalidated: true,
                },
                default_embedder_identity(),
                None,
                None,
                None,
                &mut |_| {},
                None,
            ),
        }
    }

    /// Open a test/evaluation engine with injected provider behavior.
    /// This entry point is absent from ordinary production features.
    #[cfg(any(test, feature = "test-hooks", feature = "tc5-benchmark"))]
    #[doc(hidden)]
    pub fn open_with_test_choice_for_test(
        path: impl Into<PathBuf>,
        choice: TestEmbedderChoice,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_test_choice_and_config_for_test(path, choice, EngineConfig::default())
    }

    /// Open with an embedder choice and per-engine settings. Invalid settings
    /// fail before path, lock, provider, or SQLite side effects.
    #[cfg(any(test, feature = "test-hooks", feature = "tc5-benchmark"))]
    #[doc(hidden)]
    pub fn open_with_test_choice_and_config_for_test(
        path: impl Into<PathBuf>,
        choice: TestEmbedderChoice,
        config: EngineConfig,
    ) -> Result<OpenedEngine, EngineOpenError> {
        ResolvedRuntimeConfiguration::resolve(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        crate::runtime_configuration::resolve_query_stop_words(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        // Before the embedder choice: the default embedder's device probe
        // builds the process's first CUDA device.
        crate::runtime_configuration::claim_cuda_pool(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        match choice {
            TestEmbedderChoice::Default => {
                Self::open_default_embedder(path, None, None, config, true)
            }
            TestEmbedderChoice::Caller(embedder) => {
                let identity = embedder.identity();
                Self::open_with_embedder_and_subscriber_config(
                    path,
                    identity,
                    Some(embedder),
                    None,
                    None,
                    &mut |_| {},
                    config,
                )
            }
            TestEmbedderChoice::CallerWithDeviceResolution { embedder, device_resolution } => {
                let identity = embedder.identity();
                Self::open_with_embedder_and_subscriber_config(
                    path,
                    identity,
                    Some(embedder),
                    Some(LoaderInfo {
                        download_ms: None,
                        events: Vec::new(),
                        device_resolution,
                        // A caller-supplied embedder was not constructed here,
                        // so nothing in this process measured an allocation.
                        gpu_allocation_witness: None,
                    }),
                    None,
                    &mut |_| {},
                    config,
                )
            }
            TestEmbedderChoice::None => Self::open_with_embedder_and_subscriber_config(
                path,
                default_embedder_identity(),
                None,
                None,
                None,
                &mut |_| {},
                config,
            ),
        }
    }

    /// EU-5b: materialize the engine's pinned default embedder
    /// (`CandleBgeEmbedder` backed by the EU-3 loader) and open the
    /// workspace with it. Without the `default-embedder` feature, fails
    /// with a typed `Embedder` error rather than touching the network.
    #[cfg(feature = "default-embedder")]
    fn open_default_embedder(
        path: impl Into<PathBuf>,
        pre_locked: Option<PendingDatabaseLock>,
        pre_locked_rlock: Option<File>,
        config: EngineConfig,
        create_if_missing: bool,
    ) -> Result<OpenedEngine, EngineOpenError> {
        use std::time::Instant as DownloadInstant;
        type LoadedDefaultEmbedder = (
            EmbedderIdentity,
            Arc<dyn Embedder>,
            Option<crate::projection_runtime::TokenLengthFn>,
            LoaderInfo,
        );
        let path = path.into();
        let loaded: Result<LoadedDefaultEmbedder, EngineOpenError> = (|| {
            let device_resolution = fathomdb_embedder::resolve_default_embedder_device_from_env()
                .map_err(embed_device_policy_open_error)?;
            // 0.8.23 Slice 80.6 (D-80.6-6) — the witness runs BEFORE this open's
            // own model reaches the device, so its `free_before`/`free_after`
            // bracket surrounds nothing but the load it is measuring. Opted in
            // only; see `ENV_GPU_ALLOCATION_WITNESS`.
            let gpu_allocation_witness = witness_gpu_allocation_if_requested(&device_resolution)?;
            let download_start = DownloadInstant::now();
            let weights = fathomdb_embedder::loader::load_pinned_default_embedder()
                .map_err(|err| default_embedder_load_error("loader", err))?;
            let events = weights.events.clone();
            let download_ms = if weights.bytes_downloaded > 0 {
                Some(u64::try_from(download_start.elapsed().as_millis()).unwrap_or(u64::MAX))
            } else {
                None
            };
            let embedder =
                fathomdb_embedder::CandleBgeEmbedder::new_from_weights_with_device_resolution(
                    weights,
                    &device_resolution,
                )
                .map_err(|err| default_embedder_load_error("construct", err))?;
            let candle = Arc::new(embedder);
            let token_lengths_fn: Option<crate::projection_runtime::TokenLengthFn> = if matches!(
                device_resolution.effective_device,
                fathomdb_embedder::EffectiveEmbedDevice::Cpu
            ) {
                // Capture a `Weak` reference so `token_lengths_fn` can never extend
                // `CandleBgeEmbedder` (or its private CPU Rayon pool) past `Engine::close()`.
                let tok_embedder = Arc::downgrade(&candle);
                Some(Arc::new(move |inputs: &[&str]| {
                    let Some(emb) = tok_embedder.upgrade() else {
                        return Err(fathomdb_embedder_api::EmbedderError::Failed {
                            message: "embedder closed before token_lengths_batch".to_string(),
                        });
                    };
                    emb.token_lengths_batch(inputs)
                }))
            } else {
                None
            };
            let embedder: Arc<dyn Embedder> = candle;
            let identity = embedder.identity();
            let loader_info =
                LoaderInfo { download_ms, events, device_resolution, gpu_allocation_witness };
            Ok((identity, embedder, token_lengths_fn, loader_info))
        })();
        let (identity, embedder, token_lengths_fn, loader_info) = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                drop(pre_locked_rlock);
                if let Some(lock) = pre_locked {
                    lock.cleanup_if_created();
                }
                return Err(error);
            }
        };
        let current_policy_prevalidated = pre_locked.is_some();
        let pre_locked = pre_locked.map(|lock| (path.clone(), lock));
        Self::open_with_migrations(
            path,
            DatabaseOpenPlan {
                migrations: MIGRATIONS,
                admission: DatabaseAdmission::CurrentOnly,
                config,
                create_if_missing,
                pre_locked,
                pre_locked_rlock,
                operator_recovery_open: false,
                hold_exclusive_rlock: false,
                current_policy_prevalidated,
            },
            identity,
            Some(embedder),
            token_lengths_fn,
            Some(loader_info),
            &mut |_| {},
            None,
        )
    }

    #[cfg(not(feature = "default-embedder"))]
    fn open_default_embedder(
        _path: impl Into<PathBuf>,
        pre_locked: Option<PendingDatabaseLock>,
        pre_locked_rlock: Option<File>,
        _config: EngineConfig,
        _create_if_missing: bool,
    ) -> Result<OpenedEngine, EngineOpenError> {
        drop(pre_locked_rlock);
        if let Some(lock) = pre_locked {
            lock.cleanup_if_created();
        }
        Err(EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
            message: "EmbedderChoice::Default requires the `default-embedder` Cargo feature"
                .to_string(),
        }))
    }

    pub fn open_with_migration_event_sink(
        path: impl Into<PathBuf>,
        mut emit_migration_event: impl FnMut(&MigrationStepReport),
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_embedder_and_subscriber(
            path,
            default_embedder_identity(),
            None,
            None,
            None,
            &mut emit_migration_event,
        )
    }

    #[cfg(feature = "migration-test-hooks")]
    #[doc(hidden)]
    pub fn open_with_migrations_for_test(
        path: impl Into<PathBuf>,
        migrations: &'static [fathomdb_schema::Migration],
        mut emit_migration_event: impl FnMut(&MigrationStepReport),
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_migrations(
            path,
            DatabaseOpenPlan {
                migrations,
                admission: DatabaseAdmission::TestMigrations,
                config: EngineConfig::default(),
                create_if_missing: true,
                pre_locked: None,
                pre_locked_rlock: None,
                operator_recovery_open: false,
                hold_exclusive_rlock: false,
                current_policy_prevalidated: false,
            },
            default_embedder_identity(),
            None,
            None,
            None,
            &mut emit_migration_event,
            None,
        )
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn open_with_subscriber_for_test(
        path: impl Into<PathBuf>,
        subscriber: Arc<dyn lifecycle::Subscriber>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_embedder_and_subscriber(
            path,
            default_embedder_identity(),
            None,
            None,
            Some(subscriber),
            &mut |_| {},
        )
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn open_without_embedder_for_test(
        path: impl Into<PathBuf>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_embedder_and_subscriber(
            path,
            default_embedder_identity(),
            None,
            None,
            None,
            &mut |_| {},
        )
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn open_with_embedder_for_test(
        path: impl Into<PathBuf>,
        embedder: Arc<dyn Embedder>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        let identity = embedder.identity();
        Self::open_with_embedder_and_subscriber(
            path,
            identity,
            Some(embedder),
            None,
            None,
            &mut |_| {},
        )
    }

    pub(crate) fn open_with_embedder_and_subscriber(
        path: impl Into<PathBuf>,
        embedder_identity: EmbedderIdentity,
        runtime_embedder: Option<Arc<dyn Embedder>>,
        loader_info: Option<LoaderInfo>,
        initial_subscriber: Option<Arc<dyn lifecycle::Subscriber>>,
        emit_migration_event: &mut impl FnMut(&MigrationStepReport),
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_embedder_and_subscriber_config(
            path,
            embedder_identity,
            runtime_embedder,
            loader_info,
            initial_subscriber,
            emit_migration_event,
            EngineConfig::default(),
        )
    }

    fn open_with_embedder_and_subscriber_config(
        path: impl Into<PathBuf>,
        embedder_identity: EmbedderIdentity,
        runtime_embedder: Option<Arc<dyn Embedder>>,
        loader_info: Option<LoaderInfo>,
        initial_subscriber: Option<Arc<dyn lifecycle::Subscriber>>,
        emit_migration_event: &mut impl FnMut(&MigrationStepReport),
        config: EngineConfig,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_migrations(
            path,
            DatabaseOpenPlan {
                migrations: MIGRATIONS,
                admission: DatabaseAdmission::CurrentOnly,
                config,
                create_if_missing: true,
                pre_locked: None,
                pre_locked_rlock: None,
                operator_recovery_open: false,
                hold_exclusive_rlock: false,
                current_policy_prevalidated: false,
            },
            embedder_identity,
            runtime_embedder,
            None,
            loader_info,
            emit_migration_event,
            initial_subscriber,
        )
    }

    #[cfg(feature = "operator")]
    pub(crate) fn open_for_operator_recovery(
        path: impl Into<PathBuf>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_migrations(
            path,
            DatabaseOpenPlan {
                migrations: MIGRATIONS,
                admission: DatabaseAdmission::CurrentOnly,
                config: EngineConfig::default(),
                create_if_missing: true,
                pre_locked: None,
                pre_locked_rlock: None,
                operator_recovery_open: true,
                hold_exclusive_rlock: true,
                current_policy_prevalidated: false,
            },
            default_embedder_identity(),
            None,
            None,
            None,
            &mut |_| {},
            None,
        )
    }

    #[cfg(feature = "operator")]
    pub(crate) fn open_for_operator_exclusive(
        path: impl Into<PathBuf>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        Self::open_with_migrations(
            path,
            DatabaseOpenPlan {
                migrations: MIGRATIONS,
                admission: DatabaseAdmission::CurrentOnly,
                config: EngineConfig::default(),
                create_if_missing: true,
                pre_locked: None,
                pre_locked_rlock: None,
                operator_recovery_open: false,
                hold_exclusive_rlock: true,
                current_policy_prevalidated: false,
            },
            default_embedder_identity(),
            None,
            None,
            None,
            &mut |_| {},
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_with_migrations(
        path: impl Into<PathBuf>,
        plan: DatabaseOpenPlan,
        embedder_identity: EmbedderIdentity,
        runtime_embedder: Option<Arc<dyn Embedder>>,
        token_lengths_fn: Option<crate::projection_runtime::TokenLengthFn>,
        loader_info: Option<LoaderInfo>,
        emit_migration_event: &mut impl FnMut(&MigrationStepReport),
        initial_subscriber: Option<Arc<dyn lifecycle::Subscriber>>,
    ) -> Result<OpenedEngine, EngineOpenError> {
        let DatabaseOpenPlan {
            migrations,
            admission,
            config,
            create_if_missing,
            pre_locked,
            mut pre_locked_rlock,
            operator_recovery_open,
            hold_exclusive_rlock,
            current_policy_prevalidated,
        } = plan;
        let report_preopen_error = |error| {
            if let Some(subscriber) = initial_subscriber.as_ref() {
                emit_open_error_event(subscriber, &error);
            }
            error
        };
        let resolved_config = match ResolvedRuntimeConfiguration::resolve(&config) {
            Ok(resolved) => resolved,
            Err(error) => {
                drop(pre_locked_rlock);
                if let Some((_, lock)) = pre_locked {
                    lock.cleanup_if_created();
                }
                return Err(EngineOpenError::EngineConfiguration(error));
            }
        };
        let query_stop_words = match crate::runtime_configuration::resolve_query_stop_words(&config)
        {
            Ok(stop_words) => Arc::new(stop_words),
            Err(error) => {
                drop(pre_locked_rlock);
                if let Some((_, lock)) = pre_locked {
                    lock.cleanup_if_created();
                }
                return Err(EngineOpenError::EngineConfiguration(error));
            }
        };
        // Every open path passes here; repeating the claim is idempotent.
        if let Err(error) = crate::runtime_configuration::claim_cuda_pool(&config) {
            drop(pre_locked_rlock);
            if let Some((_, lock)) = pre_locked {
                lock.cleanup_if_created();
            }
            return Err(EngineOpenError::EngineConfiguration(error));
        }
        // Resolve at open rather than piggybacking on embedding selection. This
        // probes no model/cache/database and makes an invalid or forced CUDA
        // policy visible to every SDK before a query could silently fall back.
        #[cfg(feature = "default-reranker")]
        let reranker_device_resolution =
            match fathomdb_embedder::resolve_default_reranker_device_from_env() {
                Ok(res) => Some(res),
                Err(error) => {
                    drop(pre_locked_rlock);
                    if let Some((_, lock)) = pre_locked {
                        lock.cleanup_if_created();
                    }
                    return Err(reranker_device_policy_open_error(error));
                }
            };
        #[cfg(not(feature = "default-reranker"))]
        let reranker_device_resolution = None;
        let (canonical_path, pending_lock, ran_admission_hook) = match pre_locked {
            Some((canonical_path, pending_lock)) => (canonical_path, pending_lock, true),
            None => {
                let canonical_path = canonical_database_path(&path.into())?;
                let pending_lock = acquire_lock_without_metadata_mutation(&canonical_path)
                    .map_err(&report_preopen_error)?;
                (canonical_path, pending_lock, false)
            }
        };
        warn_if_network_filesystem(&canonical_path);
        #[cfg(test)]
        if !ran_admission_hook {
            run_admission_locked_hook_for_test(&canonical_path);
        }
        #[cfg(not(test))]
        let _ = ran_admission_hook;

        // Compute `fresh_database` under `.lock` BEFORE spawning `EmbedDispatcher`
        // threads or touching SQLite (Spike A `A3`, `ADR-0.8.38 #109`).
        let fresh_database = is_fresh_database_path(&canonical_path);
        if fresh_database {
            if !create_if_missing {
                drop(pre_locked_rlock);
                pending_lock.cleanup_if_created();
                return Err(report_preopen_error(EngineOpenError::DatabaseNotFound {
                    path: canonical_path,
                }));
            }
            if resolved_config.wal_replication_mode == WalReplicationMode::ExternalLitestream
                && config.physical_erasure_policy
                    != Some(PhysicalErasurePolicy::ExplicitMaintenance)
            {
                drop(pre_locked_rlock);
                pending_lock.cleanup_if_created();
                return Err(report_preopen_error(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
                )));
            }
        }
        if let Err(error) = validate_sqlite_sidecars(&canonical_path) {
            drop(pre_locked_rlock);
            pending_lock.cleanup_if_created();
            return Err(report_preopen_error(error));
        }
        let cpu_pacing = crate::projection_runtime::CpuBatchPacingConfig::resolve_for_cpu(
            resolved_config.embedder_pool_size,
            token_lengths_fn.is_some(),
        );
        let token_lengths_fn = if cpu_pacing.enabled { token_lengths_fn } else { None };
        let embed_dispatch = match EmbedDispatcher::new_with_pacing(
            runtime_embedder.clone(),
            resolved_config.embedder_pool_size,
            Duration::from_millis(resolved_config.embedder_call_timeout_ms),
            cpu_pacing.dispatch_pacing(),
        ) {
            Ok(dispatch) => Arc::new(dispatch),
            Err(error) => {
                drop(pre_locked_rlock);
                pending_lock.cleanup_if_created();
                return Err(report_preopen_error(EngineOpenError::Io {
                    message: error.to_string(),
                }));
            }
        };
        let mut embed_dispatch_guard = OpenEmbedDispatchGuard(Some(Arc::clone(&embed_dispatch)));
        if let Err(error) = configure_runtime_for_open() {
            drop(pre_locked_rlock);
            pending_lock.cleanup_if_created();
            return Err(report_preopen_error(EngineOpenError::RuntimeConfiguration(error)));
        }

        let needs_exclusive_rlock = fresh_database
            || operator_recovery_open
            || hold_exclusive_rlock
            || admission != DatabaseAdmission::CurrentOnly;
        let mut bootstrap_rlock: Option<File> = match pre_locked_rlock.take() {
            Some(rlock) => Some(rlock),
            None if needs_exclusive_rlock => match acquire_rlock_exclusive(&canonical_path) {
                Ok(rlock) => Some(rlock),
                Err(error) => {
                    pending_lock.cleanup_if_created();
                    return Err(report_preopen_error(error));
                }
            },
            None => None,
        };

        if admission == DatabaseAdmission::CurrentOnly
            && !fresh_database
            && !current_policy_prevalidated
        {
            if let Err(error) = preflight_current_database_admission_and_policy(
                &canonical_path,
                create_if_missing,
                config.physical_erasure_policy,
                resolved_config.wal_replication_mode,
                config.vector_retention,
            ) {
                drop(bootstrap_rlock);
                pending_lock.cleanup_if_created();
                return Err(report_preopen_error(error));
            }
        }
        let lock = match pending_lock.initialize() {
            Ok(lock) => lock,
            Err(error) => {
                drop(bootstrap_rlock);
                return Err(report_preopen_error(error));
            }
        };
        if bootstrap_rlock.is_none() {
            ensure_rlock_exists(&canonical_path);
        }
        #[cfg(any(test, feature = "test-hooks"))]
        let managed_connections = Arc::new(ManagedConnectionRegistry::default());
        #[cfg(feature = "migration-test-hooks")]
        let allow_populated_legacy_projection_bootstrap =
            admission == DatabaseAdmission::TestMigrations;
        #[cfg(not(feature = "migration-test-hooks"))]
        let allow_populated_legacy_projection_bootstrap = false;
        let open_result = Self::open_locked(
            canonical_path.clone(),
            fresh_database,
            migrations,
            allow_populated_legacy_projection_bootstrap,
            operator_recovery_open,
            &embedder_identity,
            runtime_embedder.is_some(),
            query_stop_words.sha256(),
            config.physical_erasure_policy,
            config.vector_retention,
            resolved_config.sync_mode,
            resolved_config.wal_replication_mode,
            emit_migration_event,
            #[cfg(any(test, feature = "test-hooks"))]
            Arc::clone(&managed_connections),
        );

        match open_result {
            Ok((connection, readers, mut report, reader_lookaside_rcs, coverage_seed)) => {
                let embedder_identity = report.default_embedder.clone();
                // EU-5b — splice the loader's measurements + structured
                // events into the report. The loader path is the only
                // surface that produces these today; test/evaluation
                // providers and EmbedderChoice::None leave them as the
                // open_locked defaults (None / empty).
                if let Some(info) = loader_info {
                    if info.download_ms.is_some() {
                        report.embedder_download_ms = info.download_ms;
                    }
                    if !info.events.is_empty() {
                        report.embedder_events = info.events;
                    }
                    report.embedder_device_resolution = Some(info.device_resolution);
                    // D-80.6-6 — assigned, not merged: `None` here means this
                    // open measured no witness, and there is no earlier value
                    // that a `None` could be hiding.
                    report.embedder_gpu_allocation_witness = info.gpu_allocation_witness;
                }
                report.reranker_device_resolution = reranker_device_resolution;
                #[cfg(feature = "default-reranker")]
                {
                    report.rerank_available = report.reranker_device_resolution.is_some()
                        && fathomdb_embedder::reranker_locally_ready();
                }
                #[cfg(not(feature = "default-reranker"))]
                {
                    report.rerank_available = false;
                }

                // Verify after existing mean recovery and before projection startup.
                // The existing cache may accept; an actual refusal returns no engine.
                let prospective_dense_arm =
                    vector_projection_declared(&connection).map_err(|_| EngineOpenError::Io {
                        message: "could not inspect declared vector projection on open".to_string(),
                    })?;
                let mut startup =
                    OpenPostProbeGuard::new(connection, readers, lock, Arc::clone(&embed_dispatch));
                if runtime_embedder.is_some() {
                    let registry =
                        load_projection_registry(startup.connection()).map_err(|_| {
                            EngineOpenError::Io {
                                message: "could not inspect stored vector provider selection"
                                    .to_owned(),
                            }
                        })?;
                    if let Some(((_, name), _)) = registry.iter().find(|(_, projection)| {
                        projection.vector_declared && projection.vector_embedder.is_some()
                    }) {
                        return Err(EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
                            message: format!("projection {name:?} has an unsupported historical embedder selector; select no provider for metadata access"),
                        }));
                    }
                }
                #[cfg(test)]
                let visibility_fault = take_post_probe_visibility_fault_for_test(&canonical_path);
                #[cfg(test)]
                if let Some(fault) = visibility_fault.as_ref() {
                    startup.embed_dispatch.set_drain_budget_ms_for_test(40);
                    fault
                        .observed
                        .send((
                            startup.embed_dispatch.accounting().expect("provider accounting"),
                            Arc::clone(&managed_connections),
                        ))
                        .expect("report visibility fault observation");
                }
                if !operator_recovery_open {
                    run_vector_equivalence_probe(
                        startup.connection(),
                        runtime_embedder.as_ref().map(|_| embed_dispatch.as_ref()),
                        &embedder_identity,
                        report.embedder_mean_vec_pinned,
                        prospective_dense_arm,
                    )
                    .inspect_err(|error| {
                        if let Some(subscriber) = initial_subscriber.as_ref() {
                            emit_open_error_event(subscriber, error);
                        }
                    })?;
                }

                let physical_debt =
                    physical_erasure::active(startup.connection()).map_err(|_| {
                        EngineOpenError::Io {
                            message: "physical erasure metadata is malformed".into(),
                        }
                    })?;
                let edge_history_enqueued = if physical_debt || operator_recovery_open {
                    false
                } else {
                    crate::projection_registry::reconcile_edge_history_on_boot(startup.connection())
                        .map_err(|_| EngineOpenError::Io {
                            message: "could not reconcile historical edge projections".into(),
                        })?
                };
                let dense_runtime_usable = runtime_embedder.is_some();
                let boot_graft_enqueued =
                    if dense_runtime_usable && !physical_debt && !operator_recovery_open {
                        boot_graft_declared_vector_backfill(startup.connection()).map_err(|_| {
                            EngineOpenError::Io {
                                message: "could not graft declared vector projection on boot"
                                    .to_string(),
                            }
                        })?
                    } else {
                        false
                    };

                let next_cursor = load_next_cursor(startup.connection());
                #[cfg(test)]
                if visibility_fault.is_some() {
                    startup
                        .connection()
                        .execute_batch(
                            "DELETE FROM _fathomdb_read_visibility_state WHERE singleton=1",
                        )
                        .expect("inject missing visibility singleton");
                }
                let read_visibility_generation = frozen_read::load_visibility_generation(
                    startup.connection(),
                )
                .map_err(|_| EngineOpenError::Io {
                    message: "could not load frozen-read visibility generation".to_string(),
                })?;
                let subscribers = Arc::new(lifecycle::SubscriberRegistry::new());
                let profiling_enabled = Arc::new(AtomicBool::new(false));
                let slow_threshold_ms = Arc::new(AtomicU64::new(resolved_config.slow_threshold_ms));
                let wal_attribution = Arc::new(WalAttributionCollector::new());
                wal_attribution.register(WalAttributionRole::Writer, 0);
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    startup.writer_registration =
                        Some(managed_connections.register(WalAttributionRole::Writer, 0));
                }
                let scheduler_embedder =
                    if dense_runtime_usable { runtime_embedder.clone() } else { None };
                let coverage_seed = crate::stored_coverage::retain_matching_open_seed(
                    startup.connection(),
                    coverage_seed,
                )
                .map_err(|_| EngineOpenError::Io {
                    message: "could not validate stored-head coverage token".into(),
                })?;
                let counters = Arc::new(lifecycle::Counters::new());
                embed_dispatch
                    .attach_metrics_sink(Arc::clone(&counters)
                        as Arc<dyn crate::embed_dispatch::DispatchMetricsSink>);
                let mean_device = telemetry::ModelDeviceState::from_embedder_resolution(
                    report.embedder_device_resolution.as_ref(),
                    runtime_embedder.is_some(),
                );
                #[cfg(feature = "test-hooks")]
                let projection_generation_status_full_owner_scan_count =
                    Arc::new(AtomicU64::new(0));
                #[cfg(feature = "test-hooks")]
                let provenance_full_scan_count = Arc::new(AtomicU64::new(0));
                #[cfg(feature = "test-hooks")]
                let provenance_incremental_scan_count = Arc::new(AtomicU64::new(0));
                let status_cache =
                    Arc::new(projection_generation::ProjectionGenerationStatusCache::new(
                        startup.readers.as_ref().map_or(0, Vec::len),
                        true,
                        #[cfg(feature = "test-hooks")]
                        Arc::clone(&projection_generation_status_full_owner_scan_count),
                        #[cfg(feature = "test-hooks")]
                        provenance_full_scan_count,
                        #[cfg(feature = "test-hooks")]
                        provenance_incremental_scan_count,
                    ));
                let projection_runtime = ProjectionRuntime::new(
                    canonical_path.clone(),
                    scheduler_embedder,
                    Arc::clone(&embed_dispatch),
                    embedder_identity.clone(),
                    report.embedder_mean_vec_pinned,
                    Arc::clone(&subscribers),
                    Arc::clone(&counters),
                    Arc::clone(&wal_attribution),
                    Some(Arc::clone(&status_cache)),
                    resolved_config.clone(),
                    cpu_pacing,
                    token_lengths_fn,
                    #[cfg(any(test, feature = "test-hooks"))]
                    Arc::clone(&managed_connections),
                )?;
                startup.projection_runtime = Some(projection_runtime);
                startup.install_profiles(&subscribers, &profiling_enabled, &slow_threshold_ms);

                #[cfg(test)]
                if let Some(fault) = take_post_probe_startup_fault_for_test(&canonical_path) {
                    embed_dispatch.set_drain_budget_ms_for_test(40);
                    let profile_releases = Arc::new(ProfileReleaseObserver {
                        registry: Arc::clone(&managed_connections),
                        live_workers: Arc::new(AtomicUsize::new(0)),
                        releases: Mutex::new(Vec::new()),
                        custody: Mutex::new(Vec::new()),
                    });
                    fault
                        .observed
                        .send(PostProbeStartupObservationForTest {
                            accounting: embed_dispatch.accounting().expect("provider accounting"),
                            registry: Arc::clone(&managed_connections),
                            profiles_at_fault: startup.profile_contexts.len(),
                            profile_releases: Arc::clone(&profile_releases),
                        })
                        .expect("report injected startup fault");
                    startup.profile_release_observer = Some(profile_releases);
                    return Err(EngineOpenError::Io {
                        message: "injected post-probe startup failure".to_owned(),
                    });
                }

                let reader_scope = resolved_config.scope_policy.predicate();
                let provenance_row_cap = resolved_config.provenance_row_cap;
                let parts = startup.into_parts();
                if report.schema_version_after >= 37 {
                    status_cache
                        .observe_connection(
                            &parts.connection,
                            projection_generation::StatusCacheConnectionSlot::Primary,
                        )
                        .map_err(|_| EngineOpenError::Io {
                            message: "could not seed projection-generation status cache".into(),
                        })?;
                }
                let primary_connection = Arc::new(Mutex::new(Some(parts.connection)));
                status_cache.register_primary_connection(Arc::clone(&primary_connection));
                let opened = OpenedEngine {
                    engine: Self {
                        path: canonical_path.clone(),
                        physical_policy: if report.schema_version_after >= 36 {
                            let guard = primary_connection
                                .lock()
                                .map_err(|_| erasure_maintenance::policy_open_error())?;
                            let conn = guard
                                .as_ref()
                                .ok_or_else(erasure_maintenance::policy_open_error)?;
                            erasure_maintenance::read_policy(conn)
                                .map_err(|_| erasure_maintenance::policy_open_error())?
                        } else {
                            PhysicalErasurePolicy::Autonomous
                        },
                        vector_retention: if report.schema_version_after >= 42 {
                            let guard = primary_connection.lock().map_err(|_| {
                                EngineOpenError::Corruption(CorruptionDetail {
                                    kind: CorruptionKind::EmbedderIdentityDrift,
                                    stage: OpenStage::EmbedderIdentity,
                                    locator: CorruptionLocator::TableRow {
                                        table: "_fathomdb_embedder_profiles",
                                        rowid: 0,
                                    },
                                    recovery_hint: RecoveryHint {
                                        code: "E_CORRUPT_EMBEDDER_IDENTITY",
                                        doc_anchor: "design/recovery.md#embedder-identity-drift",
                                    },
                                })
                            })?;
                            let conn = guard.as_ref().expect("primary connection present");
                            crate::vector_storage::vector_retention_mode_on_conn(conn).map_err(
                                |_| {
                                    EngineOpenError::Corruption(CorruptionDetail {
                                        kind: CorruptionKind::EmbedderIdentityDrift,
                                        stage: OpenStage::EmbedderIdentity,
                                        locator: CorruptionLocator::TableRow {
                                            table: "_fathomdb_embedder_profiles",
                                            rowid: 0,
                                        },
                                        recovery_hint: RecoveryHint {
                                            code: "E_CORRUPT_EMBEDDER_IDENTITY",
                                            doc_anchor:
                                                "design/recovery.md#embedder-identity-drift",
                                        },
                                    })
                                },
                            )?
                        } else {
                            VectorRetentionMode::AllRevisions
                        },
                        explicit_debt: AtomicBool::new(physical_debt),
                        requested_config: config,
                        query_stop_words: Arc::clone(&query_stop_words),
                        resolved_config,
                        next_cursor: AtomicU64::new(next_cursor),
                        read_visibility_generation: Arc::new(AtomicU64::new(
                            read_visibility_generation,
                        )),
                        stored_head_coverage: Mutex::new(coverage_seed),
                        projection_generation_status_cache: Arc::clone(&status_cache),
                        mutation_projection_status_cache: Mutex::new(None),
                        #[cfg(feature = "test-hooks")]
                        projection_generation_status_full_owner_scan_count,
                        #[cfg(feature = "test-hooks")]
                        graph_expand_rss_baseline_bytes: AtomicU64::new(0),
                        #[cfg(feature = "test-hooks")]
                        graph_expand_rss_delta_bytes: AtomicU64::new(0),
                        #[cfg(any(test, feature = "test-hooks"))]
                        evidence_before_sidecar_hook: Arc::default(),
                        #[cfg(any(test, feature = "test-hooks"))]
                        evidence_before_resolve_return_hook: Default::default(),
                        #[cfg(feature = "test-hooks")]
                        graph_evidence_before_resolve_return_hook: Mutex::new(None),
                        #[cfg(feature = "test-hooks")]
                        erasure_before_primary_lock_hook: Mutex::new(None),
                        closed: AtomicBool::new(false),
                        close_lock: Mutex::new(()),
                        maintenance_admission: Arc::new(maintenance_admission::Admission::default()),
                        physical_service_gate: Arc::new(Mutex::new(())),
                        physical_maintenance: physical_maintenance::PhysicalMaintenance::default(),
                        is_readonly: false,
                        exclusive_rlock: Mutex::new(
                            if operator_recovery_open || hold_exclusive_rlock {
                                bootstrap_rlock.take()
                            } else {
                                None
                            },
                        ),
                        lock: Mutex::new(Some(parts.lock)),
                        connection: primary_connection,
                        reader_pool: ReaderWorkerPool::new(
                            parts.readers,
                            Arc::clone(&wal_attribution),
                            Arc::clone(&query_stop_words),
                            reader_scope,
                            status_cache,
                            #[cfg(any(test, feature = "test-hooks"))]
                            Arc::clone(&managed_connections),
                        )
                        .with_counters(Arc::clone(&counters)),
                        counters,
                        mean_device,
                        subscribers,
                        profiling_enabled,
                        slow_threshold_ms,
                        runtime_embedder: runtime_embedder.as_ref().map(Arc::downgrade),
                        embed_dispatch,
                        runtime_embedder_identity: embedder_identity,
                        projection_runtime: Arc::new(parts.projection_runtime),
                        wal_attribution,
                        coordinated_wal_checkpoints: Arc::new(
                            wal_runtime::CoordinatedWalCheckpointMetrics::default(),
                        ),
                        #[cfg(any(test, feature = "test-hooks"))]
                        managed_connections,
                        #[cfg(any(test, feature = "test-hooks"))]
                        writer_connection_registration: Mutex::new(Some(parts.writer_registration)),
                        #[cfg(any(test, feature = "test-hooks"))]
                        actual_checkpoint_observations: Mutex::new(None),
                        #[cfg(any(test, feature = "test-hooks"))]
                        binding_native_state_observations: Mutex::new(None),
                        provenance_row_cap: AtomicU64::new(provenance_row_cap),
                        profile_contexts: Mutex::new(parts.profile_contexts),
                        reader_lookaside_rcs,
                        telemetry: Arc::new(Mutex::new(None)),
                        telemetry_enabled: AtomicBool::new(false),
                        explanation_open_nonce: mint_explanation_open_nonce(),
                        explanation_sequence: AtomicU64::new(0),

                        #[cfg(any(test, feature = "test-hooks"))]
                        force_next_commit_failure: AtomicBool::new(false),
                        #[cfg(any(test, feature = "test-hooks"))]
                        actuation_after_initial_lookup_delay_ms: AtomicU64::new(0),
                        #[cfg(any(test, feature = "test-hooks"))]
                        actuation_failure_after_operation: AtomicUsize::new(usize::MAX),
                    },
                    report,
                };
                if let Some(subscriber) = initial_subscriber {
                    opened.engine.subscribers.attach_persistent(subscriber);
                }
                if !operator_recovery_open
                    && dense_runtime_usable
                    && !physical_debt
                    && (boot_graft_enqueued
                        || edge_history_enqueued
                        || database_has_pending_projection_work(
                            &canonical_path,
                            opened.engine.resolved_config.sync_mode,
                            opened.engine.resolved_config.wal_replication_mode,
                            #[cfg(any(test, feature = "test-hooks"))]
                            &opened.engine.managed_connections,
                        )
                        .unwrap_or(false))
                {
                    opened.engine.projection_runtime.notify_new_work();
                }
                if !operator_recovery_open
                    && opened.engine.physical_policy == PhysicalErasurePolicy::Autonomous
                {
                    opened.engine.physical_maintenance.start(&opened.engine).map_err(|_| {
                        EngineOpenError::Io {
                            message: "physical cleanup worker startup failed".into(),
                        }
                    })?;
                }
                embed_dispatch_guard.disarm();
                // Release bootstrap `.rlock` now that DELETE->WAL + schema + policy +
                // profile + visibility bootstrap are complete, while retaining `<db>.lock`.
                // (`operator_recovery_open` moved its `.rlock` into `engine.exclusive_rlock`.)
                drop(bootstrap_rlock);
                Ok(opened)
            }
            Err(err) => {
                if let Some(subscriber) = initial_subscriber {
                    emit_open_error_event(&subscriber, &err);
                }
                drop(bootstrap_rlock);
                drop(lock);
                Err(err)
            }
        }
    }

    /// Dedicated mutation-free cross-process read-only open path (`ADR-0.8.38 #108`).
    ///
    /// Performs zero boot-time SQLite writes, bypasses `ShmSnapshot::capture/restore`,
    /// enforces `CurrentOnly` (`SCHEMA_VERSION`), spawns zero `ProjectionRuntime` or
    /// `PhysicalMaintenance` worker threads, and skips `observe_reader_startup` cache
    /// seeding so long-lived readers observe cross-process commits via `data_version`.
    fn open_readonly_inner(
        path: PathBuf,
        source: ReadOnlyEmbedderSource,
        config: EngineConfig,
    ) -> Result<OpenedEngine, EngineOpenError> {
        let resolved_config = ResolvedRuntimeConfiguration::resolve(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        let query_stop_words = Arc::new(
            crate::runtime_configuration::resolve_query_stop_words(&config)
                .map_err(EngineOpenError::EngineConfiguration)?,
        );

        let canonical_path = canonical_database_path(&path)?;
        warn_if_network_filesystem(&canonical_path);

        // Stat `<db>` BEFORE opening or creating `<db>.rlock` (Spike A `A5`):
        // missing or zero-length DB fails `DatabaseNotFound` with zero files created.
        ensure_existing_database_present(&canonical_path)?;

        configure_runtime_for_open().map_err(EngineOpenError::RuntimeConfiguration)?;
        validate_sqlite_sidecars(&canonical_path)?;
        probe_wal_sidecar(&canonical_path)?;

        #[cfg(any(test, feature = "test-hooks"))]
        let managed_connections = Arc::new(ManagedConnectionRegistry::default());

        // Open primary strictly read-only connection. If `.rlock` already existed inside
        // a `0555` RO directory, `mode=ro` fails with `SQLITE_READONLY_DIRECTORY (1544)`
        // or `SQLITE_CANTOPEN (14)` when SQLite tries to create `-shm`; fall back to
        // `immutable=1` ONLY when all 3 Spike A `A6` preconditions hold.
        let open_primary = |use_immutable: bool,
                            #[cfg(any(test, feature = "test-hooks"))] registry: &Arc<
            ManagedConnectionRegistry,
        >| {
            crate::connection_runtime::open_managed_readonly_connection(
                &canonical_path,
                use_immutable,
                false,
                #[cfg(any(test, feature = "test-hooks"))]
                ManagedConnectionCategory::RuntimeProbe,
                #[cfg(any(test, feature = "test-hooks"))]
                registry,
            )
        };

        // Prevent `acquire_rlock_shared` from creating `<db>.rlock` on an existing
        // `Autonomous` DB when `wal_replication_mode == ExternalLitestream` and
        // `.rlock` does not yet exist (`ADR-0.8.38 #109`). Only short-circuits when
        // header + `SCHEMA_VERSION` + `read_policy` cleanly confirm refusal; all
        // header, schema-version, or I/O errors fall through to the canonical path.
        if resolved_config.wal_replication_mode == WalReplicationMode::ExternalLitestream
            && matches!(
                open_regular_file_nofollow(&rlock_path(&canonical_path), false, false),
                Err(ref err) if err.kind() == std::io::ErrorKind::NotFound
            )
            && !(is_parent_dir_or_rlock_readonly(&canonical_path)
                && check_ro_dir_immutable_preconditions(&canonical_path).is_err())
        {
            #[cfg(any(test, feature = "test-hooks"))]
            let preflight_registry = Arc::new(ManagedConnectionRegistry::default());
            let initial_immutable = has_no_shm_and_empty_wal(&canonical_path);
            let probe_conn = match open_primary(
                initial_immutable,
                #[cfg(any(test, feature = "test-hooks"))]
                &preflight_registry,
            ) {
                Ok((conn, _)) => {
                    if !initial_immutable {
                        match conn
                            .query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))
                        {
                            Ok(_) => Some(conn),
                            Err(err)
                                if is_ro_dir_sqlite_open_error(&err)
                                    && is_parent_dir_or_rlock_readonly(&canonical_path)
                                    && check_ro_dir_immutable_preconditions(&canonical_path)
                                        .is_ok() =>
                            {
                                drop(conn);
                                open_primary(
                                    true,
                                    #[cfg(any(test, feature = "test-hooks"))]
                                    &preflight_registry,
                                )
                                .ok()
                                .map(|(c, _)| c)
                            }
                            Err(_) => None,
                        }
                    } else {
                        Some(conn)
                    }
                }
                Err(err)
                    if !initial_immutable
                        && is_ro_dir_sqlite_open_error(&err)
                        && is_parent_dir_or_rlock_readonly(&canonical_path)
                        && check_ro_dir_immutable_preconditions(&canonical_path).is_ok() =>
                {
                    open_primary(
                        true,
                        #[cfg(any(test, feature = "test-hooks"))]
                        &preflight_registry,
                    )
                    .ok()
                    .map(|(c, _)| c)
                }
                Err(_) => None,
            };
            if let Some(conn) = probe_conn {
                if probe_database_header(&conn).is_ok()
                    && conn
                        .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
                        .ok()
                        == Some(SCHEMA_VERSION)
                {
                    if let Ok(effective) = erasure_maintenance::read_policy(&conn) {
                        if config.physical_erasure_policy.is_some_and(|p| p != effective) {
                            return Err(EngineOpenError::EngineConfiguration(
                                EngineConfigurationError::PhysicalErasurePolicyMismatch,
                            ));
                        }
                        if effective != PhysicalErasurePolicy::ExplicitMaintenance {
                            return Err(EngineOpenError::EngineConfiguration(
                                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
                            ));
                        }
                    }
                }
            }
        }

        // Acquire shared `<db>.rlock` or enter gated `0555` RO-dir `immutable=1` fallback.
        // Declare `shared_lock_file` BEFORE `rlock_file` so early `?` unwinds drop `.rlock`
        // first and `.lock` second (reverse canonical order, `P1-2`).
        let (mut shared_lock_file, rlock_file, mut immutable) =
            match acquire_rlock_shared(&canonical_path)? {
                ReadOnlyLockAcquisition::Shared(file) => (None, Some(file), false),
                ReadOnlyLockAcquisition::ImmutableRoDir { shared_lock } => {
                    (shared_lock, None, true)
                }
            };

        // `P2-05`: When `<db>.rlock` ALREADY existed, `acquire_rlock_shared` ran first
        // (preserving `DatabaseLocked` precedence over an exclusive `.rlock` holder). Now
        // run an `immutable=1` policy preflight when `has_no_shm_and_empty_wal` holds so
        // `ExternalLitestream` refuses `Autonomous` stores BEFORE `open_primary(false)`
        // (`mode=ro`) can create `-shm`.
        if resolved_config.wal_replication_mode == WalReplicationMode::ExternalLitestream
            && !immutable
            && has_no_shm_and_empty_wal(&canonical_path)
        {
            #[cfg(any(test, feature = "test-hooks"))]
            let preflight_registry = Arc::new(ManagedConnectionRegistry::default());
            if let Ok((conn, _)) = open_primary(
                true,
                #[cfg(any(test, feature = "test-hooks"))]
                &preflight_registry,
            ) {
                if probe_database_header(&conn).is_ok()
                    && conn
                        .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
                        .ok()
                        == Some(SCHEMA_VERSION)
                {
                    if let Ok(effective) = erasure_maintenance::read_policy(&conn) {
                        if config.physical_erasure_policy.is_some_and(|p| p != effective) {
                            return Err(EngineOpenError::EngineConfiguration(
                                EngineConfigurationError::PhysicalErasurePolicyMismatch,
                            ));
                        }
                        if effective != PhysicalErasurePolicy::ExplicitMaintenance {
                            return Err(EngineOpenError::EngineConfiguration(
                                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
                            ));
                        }
                    }
                }
            }
        }

        let (connection, _) = match open_primary(
            immutable,
            #[cfg(any(test, feature = "test-hooks"))]
            &managed_connections,
        ) {
            Ok((conn, rc)) => {
                if !immutable {
                    match conn.query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0)) {
                        Ok(_) => (conn, rc),
                        Err(err)
                            if is_ro_dir_sqlite_open_error(&err)
                                && is_parent_dir_or_rlock_readonly(&canonical_path) =>
                        {
                            drop(conn);
                            // `P1-2`: retain shared `.lock` UNCONDITIONALLY alongside `.rlock`
                            // (never drop `rlock_file`!).
                            shared_lock_file =
                                check_ro_dir_immutable_preconditions(&canonical_path)?;
                            immutable = true;
                            open_primary(
                                true,
                                #[cfg(any(test, feature = "test-hooks"))]
                                &managed_connections,
                            )
                            .map_err(|e| map_open_sqlite_error(e, OpenStage::HeaderProbe))?
                        }
                        Err(err) => {
                            return Err(map_open_sqlite_error(err, OpenStage::HeaderProbe));
                        }
                    }
                } else {
                    (conn, rc)
                }
            }
            Err(err)
                if !immutable
                    && is_ro_dir_sqlite_open_error(&err)
                    && is_parent_dir_or_rlock_readonly(&canonical_path) =>
            {
                // `P1-2`: retain shared `.lock` UNCONDITIONALLY alongside `.rlock`.
                shared_lock_file = check_ro_dir_immutable_preconditions(&canonical_path)?;
                immutable = true;
                open_primary(
                    true,
                    #[cfg(any(test, feature = "test-hooks"))]
                    &managed_connections,
                )
                .map_err(|e| map_open_sqlite_error(e, OpenStage::HeaderProbe))?
            }
            Err(err) => return Err(map_open_sqlite_error(err, OpenStage::HeaderProbe)),
        };
        connection.set_prepared_statement_cache_capacity(64);

        // Pure read-only admission & validation (zero SQLite writes).
        probe_database_header(&connection)?;
        probe_open_integrity(&connection)?;
        reject_legacy_shape(&connection)?;

        let seen_version: u32 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|err| map_open_sqlite_error(err, OpenStage::SchemaProbe))?;
        if seen_version != SCHEMA_VERSION {
            return Err(EngineOpenError::IncompatibleSchemaVersion {
                seen: seen_version,
                supported: SCHEMA_VERSION,
            });
        }

        // Pin ONE consistent SQLite read snapshot across every multi-statement
        // cross-table/cross-row open validation so a concurrent writer committing
        // an atomic erasure transition, dependency registration, or projection
        // update cannot produce a torn read (e.g. `physical_erasure::root` vs
        // `state` falsely raising `E_CORRUPT_ERASURE_POLICY`).
        let (physical_policy, vector_retention, coverage_seed, physical_debt) = {
            let tx = rusqlite::Transaction::new_unchecked(
                &connection,
                rusqlite::TransactionBehavior::Deferred,
            )
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            let physical_policy = erasure_maintenance::read_policy(&tx)
                .map_err(|_| erasure_maintenance::policy_open_error())?;
            if config.physical_erasure_policy.is_some_and(|p| p != physical_policy) {
                return Err(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::PhysicalErasurePolicyMismatch,
                ));
            }
            if resolved_config.wal_replication_mode == WalReplicationMode::ExternalLitestream
                && physical_policy != PhysicalErasurePolicy::ExplicitMaintenance
            {
                return Err(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
                ));
            }
            let vector_retention = crate::vector_storage::vector_retention_mode_on_conn(&tx)
                .map_err(|_| {
                    EngineOpenError::Corruption(CorruptionDetail {
                        kind: CorruptionKind::EmbedderIdentityDrift,
                        stage: OpenStage::EmbedderIdentity,
                        locator: CorruptionLocator::TableRow {
                            table: "_fathomdb_embedder_profiles",
                            rowid: 0,
                        },
                        recovery_hint: RecoveryHint {
                            code: "E_CORRUPT_EMBEDDER_IDENTITY",
                            doc_anchor: "design/recovery.md#embedder-identity-drift",
                        },
                    })
                })?;
            if config.vector_retention.is_some_and(|req| req != vector_retention) {
                return Err(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::VectorRetentionMismatch,
                ));
            }
            erasure_queue::validate(&tx).map_err(|_| erasure_maintenance::policy_open_error())?;
            validate_dependency_generation_on_open(&tx, seen_version)?;
            let counts = crate::vector_spans::capture(&tx).map_err(|_| EngineOpenError::Io {
                message: "vector span tuple is partial or mismatched".to_string(),
            })?;
            let seed = crate::stored_coverage::capture_with_counts(&tx, counts).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not capture stored-head coverage token".into(),
                }
            })?;
            frozen_read::validate_on_open(&tx, seen_version)
                .map_err(|message| EngineOpenError::Io { message })?;
            dependency_closure::validate_closure_state_on_open(&tx, seen_version)?;
            physical_erasure::validate_state(&tx).map_err(|_| EngineOpenError::Io {
                message: "physical erasure metadata is malformed".into(),
            })?;
            let physical_debt = physical_erasure::active(&tx).map_err(|_| EngineOpenError::Io {
                message: "physical erasure metadata is malformed".into(),
            })?;
            tx.commit().map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            (physical_policy, vector_retention, seed, physical_debt)
        };

        // Claim CUDA pool, resolve reranker policy, and load optional runtime
        // embedder strictly AFTER header, schema-version, and GDPR policy
        // validation so refused opens never pin process-wide CUDA settings or
        // spawn `EmbedDispatcher` threads (`ADR-0.8.38 #109`).
        crate::runtime_configuration::claim_cuda_pool(&config)
            .map_err(EngineOpenError::EngineConfiguration)?;
        #[cfg(feature = "default-reranker")]
        let reranker_device_resolution = Some(
            fathomdb_embedder::resolve_default_reranker_device_from_env()
                .map_err(reranker_device_policy_open_error)?,
        );
        #[cfg(not(feature = "default-reranker"))]
        let reranker_device_resolution = None;

        // Load optional runtime embedder (zero SQLite writes).
        let (supplied_identity, runtime_embedder, loader_info): (
            Option<EmbedderIdentity>,
            Option<Arc<dyn Embedder>>,
            Option<LoaderInfo>,
        ) = match source {
            ReadOnlyEmbedderSource::Choice(EmbedderChoice::None) => (None, None, None),
            #[cfg(any(test, feature = "test-hooks"))]
            ReadOnlyEmbedderSource::Injected(embedder) => {
                let identity = embedder.identity();
                (Some(identity), Some(embedder), None)
            }
            ReadOnlyEmbedderSource::Choice(EmbedderChoice::Default) => {
                #[cfg(feature = "default-embedder")]
                {
                    use std::time::Instant as DownloadInstant;
                    let device_resolution =
                        fathomdb_embedder::resolve_default_embedder_device_from_env()
                            .map_err(embed_device_policy_open_error)?;
                    let gpu_allocation_witness =
                        witness_gpu_allocation_if_requested(&device_resolution)?;
                    let download_start = DownloadInstant::now();
                    let weights = fathomdb_embedder::loader::load_pinned_default_embedder()
                        .map_err(|err| default_embedder_load_error("loader", err))?;
                    let events = weights.events.clone();
                    let download_ms = if weights.bytes_downloaded > 0 {
                        Some(
                            u64::try_from(download_start.elapsed().as_millis()).unwrap_or(u64::MAX),
                        )
                    } else {
                        None
                    };
                    let embedder =
                        fathomdb_embedder::CandleBgeEmbedder::new_from_weights_with_device_resolution(
                            weights,
                            &device_resolution,
                        )
                        .map_err(|err| default_embedder_load_error("construct", err))?;
                    let embedder: Arc<dyn Embedder> = Arc::new(embedder);
                    let identity = embedder.identity();
                    let loader_info = LoaderInfo {
                        download_ms,
                        events,
                        device_resolution,
                        gpu_allocation_witness,
                    };
                    (Some(identity), Some(embedder), Some(loader_info))
                }
                #[cfg(not(feature = "default-embedder"))]
                {
                    return Err(EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
                        message:
                            "EmbedderChoice::Default requires the `default-embedder` Cargo feature"
                                .to_string(),
                    }));
                }
            }
        };

        let embed_dispatch = Arc::new(
            EmbedDispatcher::new(
                runtime_embedder.clone(),
                resolved_config.embedder_pool_size,
                Duration::from_millis(resolved_config.embedder_call_timeout_ms),
            )
            .map_err(|error| EngineOpenError::Io { message: error.to_string() })?,
        );
        let mut embed_dispatch_guard = OpenEmbedDispatchGuard(Some(Arc::clone(&embed_dispatch)));

        // Pin ONE consistent SQLite read snapshot across the remaining
        // multi-statement metadata/projection/visibility reads so concurrent
        // writer `configure_projections` or projection generation updates
        // cannot produce torn reads (e.g. false `E_CORRUPT_PROJECTION_GENERATION`).
        // `Transaction`'s default `DropBehavior::Rollback` guarantees
        // `connection.is_autocommit() == true` on any early `?` error path.
        let (embedder_identity, embedder_mean_vec_pinned, next_cursor, read_visibility_generation) = {
            let tx = rusqlite::Transaction::new_unchecked(
                &connection,
                rusqlite::TransactionBehavior::Deferred,
            )
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            let (embedder_identity, embedder_mean_vec_pinned) = validate_embedder_profile_readonly(
                &tx,
                supplied_identity.as_ref(),
                config.vector_retention,
            )?;

            projection_generation::current_generation(&tx).map_err(|error| match error {
                EngineError::ProjectionGeneration(_) => {
                    EngineOpenError::Corruption(CorruptionDetail {
                        kind: CorruptionKind::ProjectionGenerationDrift,
                        stage: OpenStage::ProjectionGeneration,
                        locator: CorruptionLocator::TableRow {
                            table: "_fathomdb_projection_generation_current",
                            rowid: 1,
                        },
                        recovery_hint: RecoveryHint {
                            code: "E_CORRUPT_PROJECTION_GENERATION",
                            doc_anchor: "design/recovery.md#projection-generation",
                        },
                    })
                }
                _ => EngineOpenError::Io {
                    message: "could not validate projection generation".to_string(),
                },
            })?;

            let prospective_dense_arm =
                vector_projection_declared(&tx).map_err(|_| EngineOpenError::Io {
                    message: "could not inspect declared vector projection on open".to_string(),
                })?;
            if runtime_embedder.is_some() {
                let registry = load_projection_registry(&tx).map_err(|_| EngineOpenError::Io {
                    message: "could not inspect stored vector provider selection".to_owned(),
                })?;
                if let Some(((_, name), _)) = registry.iter().find(|(_, projection)| {
                    projection.vector_declared && projection.vector_embedder.is_some()
                }) {
                    return Err(EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
                        message: format!(
                            "projection {name:?} has an unsupported historical embedder selector; select no provider for metadata access"
                        ),
                    }));
                }
            }
            run_vector_equivalence_probe_readonly(
                &tx,
                runtime_embedder.as_ref().map(|_| embed_dispatch.as_ref()),
                &embedder_identity,
                embedder_mean_vec_pinned,
                prospective_dense_arm,
            )?;

            let next_cursor = load_next_cursor(&tx);
            let read_visibility_generation =
                frozen_read::load_visibility_generation(&tx).map_err(|_| EngineOpenError::Io {
                    message: "could not load frozen-read visibility generation".to_string(),
                })?;
            tx.commit().map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            (embedder_identity, embedder_mean_vec_pinned, next_cursor, read_visibility_generation)
        };

        let mut readers = Vec::with_capacity(READER_POOL_SIZE);
        let mut reader_lookaside_rcs: Vec<i32> = Vec::with_capacity(READER_POOL_SIZE);
        for _ in 0..READER_POOL_SIZE {
            let (reader, rc) = crate::connection_runtime::open_managed_readonly_connection(
                &canonical_path,
                immutable,
                true,
                #[cfg(any(test, feature = "test-hooks"))]
                ManagedConnectionCategory::ReaderWorker,
                #[cfg(any(test, feature = "test-hooks"))]
                &managed_connections,
            )
            .map_err(|err| map_open_sqlite_error(err, OpenStage::HeaderProbe))?;
            debug_assert_eq!(
                rc,
                rusqlite::ffi::SQLITE_OK,
                "sqlite3_db_config(LOOKASIDE) must return SQLITE_OK on a freshly opened reader",
            );
            reader_lookaside_rcs.push(rc);
            apply_perf_experiment_reader_pragmas(&reader);
            readers.push(reader);
        }

        let subscribers = Arc::new(lifecycle::SubscriberRegistry::new());
        let profiling_enabled = Arc::new(AtomicBool::new(false));
        let slow_threshold_ms = Arc::new(AtomicU64::new(resolved_config.slow_threshold_ms));
        let wal_attribution = Arc::new(WalAttributionCollector::new());
        wal_attribution.register(WalAttributionRole::Writer, 0);
        #[cfg(any(test, feature = "test-hooks"))]
        let writer_registration = managed_connections.register(WalAttributionRole::Writer, 0);

        let mut raw_profile_contexts: Vec<Box<ProfileContext>> = Vec::new();
        install_profile_callback(
            &connection,
            &subscribers,
            &profiling_enabled,
            &slow_threshold_ms,
            &mut raw_profile_contexts,
        );
        for reader in &readers {
            install_profile_callback(
                reader,
                &subscribers,
                &profiling_enabled,
                &slow_threshold_ms,
                &mut raw_profile_contexts,
            );
        }
        #[cfg(test)]
        let profile_contexts = ProfileContexts::from(raw_profile_contexts);
        #[cfg(not(test))]
        let profile_contexts = raw_profile_contexts;

        let counters = Arc::new(lifecycle::Counters::new());
        embed_dispatch.attach_metrics_sink(
            Arc::clone(&counters) as Arc<dyn crate::embed_dispatch::DispatchMetricsSink>
        );
        let projection_runtime = ProjectionRuntime::readonly_inert(
            canonical_path.clone(),
            Arc::clone(&embed_dispatch),
            embedder_identity.clone(),
            runtime_embedder.is_some(),
            Arc::clone(&subscribers),
            Arc::clone(&counters),
            Arc::clone(&wal_attribution),
            resolved_config.clone(),
            #[cfg(any(test, feature = "test-hooks"))]
            Arc::clone(&managed_connections),
        );

        #[cfg(feature = "test-hooks")]
        let projection_generation_status_full_owner_scan_count = Arc::new(AtomicU64::new(0));
        #[cfg(feature = "test-hooks")]
        let provenance_full_scan_count = Arc::new(AtomicU64::new(0));
        #[cfg(feature = "test-hooks")]
        let provenance_incremental_scan_count = Arc::new(AtomicU64::new(0));
        // `P1-5`: On `open_readonly`, do NOT pre-seed `status_cache` from `Primary` or
        // `observe_reader_startup` so each slot validates directly against live SQLite
        // `PRAGMA main.data_version` and Case B on first observation.
        let status_cache = Arc::new(projection_generation::ProjectionGenerationStatusCache::new(
            readers.len(),
            false,
            #[cfg(feature = "test-hooks")]
            Arc::clone(&projection_generation_status_full_owner_scan_count),
            #[cfg(feature = "test-hooks")]
            provenance_full_scan_count,
            #[cfg(feature = "test-hooks")]
            provenance_incremental_scan_count,
        ));

        let embedder_mean_centering_required = embedder_identity.name == BGE_SMALL_EMBEDDER_NAME;
        let mut report = OpenReport {
            schema_version_before: seen_version,
            schema_version_after: seen_version,
            migration_steps: Vec::new(),
            embedder_warmup_ms: 0,
            query_backend: "fathomdb-query + fathomdb-vector-simd",
            default_embedder: embedder_identity.clone(),
            embedder_download_ms: None,
            embedder_events: Vec::new(),
            embedder_mean_centering_required,
            embedder_mean_vec_pinned,
            embedder_device_resolution: None,
            reranker_device_resolution,
            reranker_compiled: cfg!(feature = "default-reranker"),
            cuda_compiled: cfg!(any(feature = "embed-cuda", feature = "rerank-cuda")),
            rerank_available: false,
            embedder_gpu_allocation_witness: None,
            stop_words_sha256: query_stop_words.sha256().to_string(),
        };
        if let Some(info) = loader_info {
            if info.download_ms.is_some() {
                report.embedder_download_ms = info.download_ms;
            }
            if !info.events.is_empty() {
                report.embedder_events = info.events;
            }
            report.embedder_device_resolution = Some(info.device_resolution);
            report.embedder_gpu_allocation_witness = info.gpu_allocation_witness;
        }
        #[cfg(feature = "default-reranker")]
        {
            report.rerank_available = report.reranker_device_resolution.is_some()
                && fathomdb_embedder::reranker_locally_ready();
        }

        let mean_device = telemetry::ModelDeviceState::from_embedder_resolution(
            report.embedder_device_resolution.as_ref(),
            runtime_embedder.is_some(),
        );
        let reader_scope = resolved_config.scope_policy.predicate();
        let provenance_row_cap = resolved_config.provenance_row_cap;
        let opened = OpenedEngine {
            engine: Self {
                path: canonical_path,
                physical_policy,
                vector_retention,
                explicit_debt: AtomicBool::new(physical_debt),
                requested_config: config,
                query_stop_words: Arc::clone(&query_stop_words),
                resolved_config,
                next_cursor: AtomicU64::new(next_cursor),
                read_visibility_generation: Arc::new(AtomicU64::new(read_visibility_generation)),
                stored_head_coverage: Mutex::new(coverage_seed),
                projection_generation_status_cache: Arc::clone(&status_cache),
                mutation_projection_status_cache: Mutex::new(None),
                #[cfg(feature = "test-hooks")]
                projection_generation_status_full_owner_scan_count,
                #[cfg(feature = "test-hooks")]
                graph_expand_rss_baseline_bytes: AtomicU64::new(0),
                #[cfg(feature = "test-hooks")]
                graph_expand_rss_delta_bytes: AtomicU64::new(0),
                #[cfg(any(test, feature = "test-hooks"))]
                evidence_before_sidecar_hook: Arc::default(),
                #[cfg(any(test, feature = "test-hooks"))]
                evidence_before_resolve_return_hook: Default::default(),
                #[cfg(feature = "test-hooks")]
                graph_evidence_before_resolve_return_hook: Mutex::new(None),
                #[cfg(feature = "test-hooks")]
                erasure_before_primary_lock_hook: Mutex::new(None),
                closed: AtomicBool::new(false),
                close_lock: Mutex::new(()),
                maintenance_admission: Arc::new(maintenance_admission::Admission::default()),
                physical_service_gate: Arc::new(Mutex::new(())),
                physical_maintenance: physical_maintenance::PhysicalMaintenance::default(),
                is_readonly: true,
                // Canonical drop order in `runtime_lifecycle.rs`: `.rlock` first, `.lock` second.
                exclusive_rlock: Mutex::new(rlock_file),
                lock: Mutex::new(shared_lock_file),
                connection: Arc::new(Mutex::new(Some(connection))),
                reader_pool: ReaderWorkerPool::new_readonly(
                    readers,
                    Arc::clone(&wal_attribution),
                    Arc::clone(&query_stop_words),
                    reader_scope,
                    status_cache,
                    #[cfg(any(test, feature = "test-hooks"))]
                    Arc::clone(&managed_connections),
                )
                .with_counters(Arc::clone(&counters)),
                counters,
                mean_device,
                subscribers,
                profiling_enabled,
                slow_threshold_ms,
                runtime_embedder: runtime_embedder.as_ref().map(Arc::downgrade),
                embed_dispatch,
                runtime_embedder_identity: embedder_identity,
                projection_runtime: Arc::new(projection_runtime),
                wal_attribution,
                coordinated_wal_checkpoints: Arc::new(
                    wal_runtime::CoordinatedWalCheckpointMetrics::default(),
                ),
                #[cfg(any(test, feature = "test-hooks"))]
                managed_connections,
                #[cfg(any(test, feature = "test-hooks"))]
                writer_connection_registration: Mutex::new(Some(writer_registration)),
                #[cfg(any(test, feature = "test-hooks"))]
                actual_checkpoint_observations: Mutex::new(None),
                #[cfg(any(test, feature = "test-hooks"))]
                binding_native_state_observations: Mutex::new(None),
                provenance_row_cap: AtomicU64::new(provenance_row_cap),
                profile_contexts: Mutex::new(profile_contexts),
                reader_lookaside_rcs,
                telemetry: Arc::new(Mutex::new(None)),
                telemetry_enabled: AtomicBool::new(false),
                explanation_open_nonce: mint_explanation_open_nonce(),
                explanation_sequence: AtomicU64::new(0),
                #[cfg(any(test, feature = "test-hooks"))]
                force_next_commit_failure: AtomicBool::new(false),
                #[cfg(any(test, feature = "test-hooks"))]
                actuation_after_initial_lookup_delay_ms: AtomicU64::new(0),
                #[cfg(any(test, feature = "test-hooks"))]
                actuation_failure_after_operation: AtomicUsize::new(usize::MAX),
            },
            report,
        };
        embed_dispatch_guard.disarm();
        Ok(opened)
    }

    #[allow(clippy::too_many_arguments)]
    fn open_locked(
        path: PathBuf,
        fresh_database: bool,
        migrations: &'static [fathomdb_schema::Migration],
        allow_populated_legacy_projection_bootstrap: bool,
        operator_recovery_open: bool,
        embedder_identity: &EmbedderIdentity,
        provider_attached: bool,
        stop_words_sha256: &str,
        physical_policy: Option<PhysicalErasurePolicy>,
        requested_vector_retention: Option<VectorRetentionMode>,
        sync_mode: SyncMode,
        wal_replication_mode: WalReplicationMode,
        emit_migration_event: &mut impl FnMut(&MigrationStepReport),
        #[cfg(any(test, feature = "test-hooks"))] managed_connections: Arc<
            ManagedConnectionRegistry,
        >,
    ) -> Result<OpenLockedResult, EngineOpenError> {
        validate_sqlite_sidecars(&path)?;
        let mut connection = open_managed_connection(
            &path,
            #[cfg(any(test, feature = "test-hooks"))]
            ManagedConnectionCategory::Writer,
            #[cfg(any(test, feature = "test-hooks"))]
            &managed_connections,
        )
        .map_err(|err| map_open_sqlite_error(err, OpenStage::HeaderProbe))?;
        // Keep hot-path write-batch cached statements resident without LRU eviction
        // while avoiding excessive VDBE memory overhead on smaller stores.
        connection.set_prepared_statement_cache_capacity(64);
        // Order pinned by `dev/design/errors.md` § OpenStage matrix: each
        // step routes its own SQLite-level error to a distinct
        // `CorruptionKind` (Header → WalReplay → Schema → EmbedderIdentity).
        // The schema and WAL probes both happen BEFORE `pragma WAL`
        // because that pragma also reads page 1 — letting it run first
        // would reclassify schema-side corruption as a WAL replay
        // failure, breaking the AC-035b stable-code contract.
        probe_database_header(&connection)?;
        probe_open_integrity(&connection)?;
        probe_wal_sidecar(&path)?;
        // Size the single writer connection's page cache to 4 MiB (~1,000 pages)
        // so 200-row batches (~550 touched pages) avoid mid-transaction dirty-page
        // spills without increasing reader-worker RSS. Set before experiment
        // overrides so `FATHOMDB_PERF_WRITER_PRAGMAS` can still override it.
        connection
            .pragma_update(None, "cache_size", -4000)
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
        // 0.7.0 perf-experiments: apply writer-side experiment PRAGMAs
        // (page_size, etc.) BEFORE journal_mode + migrations. page_size
        // is silently ignored once any table exists; this is the only
        // legal window to set it on a fresh DB. Gated on
        // Runs only when FATHOMDB_PERF_EXPERIMENTS is present.
        apply_perf_experiment_writer_pragmas(&connection);
        // OPP-12 Phase-1 (0.8.19 Slice 10, design §3 gap-4) — standing
        // `secure_delete=ON` on the writer, applied at EVERY open (fresh + migrated).
        // It zeroes every page freed by a future DELETE, so the Slice-10 `purge`
        // hard-erase is complete WITHOUT a per-purge `VACUUM`. It is a connection
        // PRAGMA (not schema DDL), so it belongs here, not in the 19→20 migration.
        // RESIDUAL (documented, not forced): pages freed on a pre-20 DB BEFORE this
        // was enabled are not retroactively scrubbed; there is no migration-time
        // full `VACUUM` (O(db-size)). NOTE: this is a standing pragma set at EVERY
        // connection open (writer here, plus the reader-pool and
        // `open_runtime_connection`), NOT the writer alone — non-writer connections
        // also free pages (projection / vector-rewrite DELETEs), so a writer-only
        // `secure_delete` would leak freed content on disk. See the matching
        // reader/runtime open comment (~lines 3335-3336).
        connection
            .pragma_update(None, "secure_delete", "ON")
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
        if fresh_database {
            connection
                .pragma_update(None, "auto_vacuum", "INCREMENTAL")
                .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
        }
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
        connection
            .pragma_update(
                None,
                "wal_autocheckpoint",
                wal_replication_mode.wal_autocheckpoint_pages(),
            )
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
        connection
            .pragma_update(None, "synchronous", sync_mode.as_pragma())
            .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
        #[cfg(feature = "test-hooks")]
        record_writer_pragma_witness_for_test(&connection);

        reject_legacy_shape(&connection)?;
        let migration = migrate_with_event_sink(&connection, migrations, emit_migration_event)
            .map_err(map_migration_error)?;
        if migration.schema_version_after >= 36 {
            if fresh_database && migration.schema_version_before == 0 {
                erasure_maintenance::initialize_policy(
                    &connection,
                    physical_policy.unwrap_or_default(),
                )
                .map_err(|_| erasure_maintenance::policy_open_error())?;
            }
            erasure_maintenance::read_policy(&connection)
                .map_err(|_| erasure_maintenance::policy_open_error())?;
            erasure_queue::validate(&connection)
                .map_err(|_| erasure_maintenance::policy_open_error())?;
        }
        validate_dependency_generation_on_open(&connection, migration.schema_version_after)?;
        let coverage_seed = {
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)
                .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            let seed = if migration.schema_version_after >= 35 {
                match crate::vector_spans::capture(&tx) {
                    Ok(counts) => crate::stored_coverage::capture_with_counts(&tx, counts),
                    Err(_) if operator_recovery_open => Ok(None),
                    Err(_) => {
                        return Err(EngineOpenError::Io {
                            message: "vector span tuple is partial or mismatched".to_string(),
                        });
                    }
                }
            } else {
                Ok(None)
            };
            frozen_read::validate_on_open(&tx, migration.schema_version_after)
                .map_err(|message| EngineOpenError::Io { message })?;
            tx.commit().map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            seed
        };
        dependency_closure::validate_closure_state_on_open(
            &connection,
            migration.schema_version_after,
        )?;
        if migration.schema_version_after >= 35 {
            physical_erasure::validate_state(&connection).map_err(|_| EngineOpenError::Io {
                message: "physical erasure metadata is malformed".into(),
            })?;
        }
        let physical_debt = physical_erasure::active(&connection).map_err(|_| {
            EngineOpenError::Io { message: "physical erasure metadata is malformed".into() }
        })?;
        // 0.8.0 Slice 5 (G1) — global FTS5 tokenizer-default upgrade. Step 11
        // drops + recreates `search_index` with the new tokenizer, leaving it
        // EMPTY on a migrated DB. The projection scheduler will NOT
        // repopulate it (`database_has_pending_projection_work` keys "pending"
        // off `_fathomdb_projection_terminal`, which the migration does not
        // clear). Re-tokenize from the canonical source rows here, on the
        // writer connection, single-threaded, before readers spawn —
        // projection-only, no source-record migration.
        //
        // Crash-retryable (fix-1): step 11 commits `user_version = 11` with an
        // empty index in its OWN transaction; this reproject commits in a
        // LATER transaction. A crash in that window leaves a durable v11 + empty
        // index, on which a boundary-crossing guard (`before < 11`) is FALSE,
        // skipping repair forever. So gate on the completion marker's ABSENCE
        // (written atomically with the reindex) instead: idempotent, and a
        // crash before the reindex commit simply re-runs on the next open.
        if !physical_debt
            && !operator_recovery_open
            && migration.schema_version_after >= SEARCH_INDEX_TOKENIZER_SCHEMA_VERSION
            && !search_index_tokenizer_reproject_complete(&connection).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not read search_index tokenizer reproject marker".to_string(),
                }
            })?
        {
            reproject_search_index_after_tokenizer_upgrade(&connection).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not re-tokenize search_index after tokenizer upgrade"
                        .to_string(),
                }
            })?;
        }
        // Without a provider, the profile describes stored data rather than a
        // claimed execution backend. Attached providers still match strictly.
        let stored_identity = if provider_attached {
            None
        } else {
            let fetched = connection
                .query_row(
                    "SELECT name, revision, dimension FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                    [],
                    |row| Ok(EmbedderIdentity::new(row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, u32>(2)?)),
                )
                .optional()
                .map_err(|error| match error {
                    rusqlite::Error::FromSqlConversionFailure(..)
                    | rusqlite::Error::IntegralValueOutOfRange(..)
                    | rusqlite::Error::Utf8Error(..)
                    | rusqlite::Error::InvalidColumnType(..) => {
                        EngineOpenError::Corruption(CorruptionDetail {
                            kind: CorruptionKind::EmbedderIdentityDrift,
                            stage: OpenStage::EmbedderIdentity,
                            locator: CorruptionLocator::TableRow {
                                table: "_fathomdb_embedder_profiles", rowid: 0,
                            },
                            recovery_hint: RecoveryHint {
                                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                                doc_anchor: "design/recovery.md#embedder-identity-drift",
                            },
                        })
                    }
                    other => map_open_sqlite_error(other, OpenStage::EmbedderIdentity),
                })?;
            if let Some(ref id) = fetched {
                if id.dimension == 0
                    || (id.dimension as usize) > crate::packed_vector::MAX_PROFILE_DIMENSION
                {
                    return Err(EngineOpenError::Corruption(CorruptionDetail {
                        kind: CorruptionKind::EmbedderIdentityDrift,
                        stage: OpenStage::EmbedderIdentity,
                        locator: CorruptionLocator::TableRow {
                            table: "_fathomdb_embedder_profiles",
                            rowid: 0,
                        },
                        recovery_hint: RecoveryHint {
                            code: "E_CORRUPT_EMBEDDER_IDENTITY",
                            doc_anchor: "design/recovery.md#embedder-identity-drift",
                        },
                    }));
                }
            }
            fetched
        };
        let embedder_identity = stored_identity.as_ref().unwrap_or(embedder_identity);
        let (mut embedder_mean_vec_pinned, coverage_seed) = {
            let tx = frozen_read::begin_visibility_writer(&connection).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not admit vector storage initialization".into(),
                }
            })?;
            let pinned =
                check_embedder_profile(&tx, embedder_identity, requested_vector_retention)?;
            // Preserve typed profile/admission errors before coverage-token errors;
            // both token and counts still belong to the earlier validation snapshot.
            let coverage_seed = coverage_seed.map_err(|_| EngineOpenError::Io {
                message: "could not capture stored-head coverage token".into(),
            })?;
            tx.commit().map_err(|_| EngineOpenError::Io {
                message: "could not commit vector storage initialization".into(),
            })?;
            (pinned, coverage_seed)
        };
        projection_generation::bootstrap(
            &mut connection,
            migration.schema_version_after,
            allow_populated_legacy_projection_bootstrap,
        )
        .map_err(|error| match error {
            EngineError::ProjectionGeneration(_) => EngineOpenError::Corruption(CorruptionDetail {
                kind: CorruptionKind::ProjectionGenerationDrift,
                stage: OpenStage::ProjectionGeneration,
                locator: CorruptionLocator::TableRow {
                    table: "_fathomdb_projection_generation_current",
                    rowid: 1,
                },
                recovery_hint: RecoveryHint {
                    code: "E_CORRUPT_PROJECTION_GENERATION",
                    doc_anchor: "design/recovery.md#projection-generation",
                },
            }),
            _ => EngineOpenError::Io {
                message: "could not initialize projection generation".to_string(),
            },
        })?;

        // 0.8.20 Slice 15c (TC-33) fix-6 [codex §9 P1] — the step-23
        // `canonical_edges` recreate drops every edge row (NO DATA MIGRATION) and
        // removes their `_fathomdb_vector_rows` sidecar rows, but the vec0
        // `vector_default` shadow those mirror is engine-created + dim-aware, so
        // the migration cannot delete its rows. Left behind, an orphaned edge vec0
        // row (whose `canonical_edges` row is gone) still occupies a top-K KNN
        // candidate slot — `build_vector_phase1_sql` reads candidates DIRECTLY
        // from `vector_default` before hydrating them through the canonical tables
        // — and is then discarded at hydration, so an upgraded DB silently returns
        // too few / no vector results. Prune the orphans now that
        // `ensure_vector_partition` guarantees `vector_default` exists, BEFORE the
        // mean-vec row-count recovery below (so the count excludes them). One-time
        // and crash-retryable via the durable completion marker; a no-op on any
        // healthy corpus (every vec0 row has a sidecar entry), so recall / eu7
        // fidelity are unchanged on a DB that never dropped edges.
        if !physical_debt
            && !operator_recovery_open
            && migration.schema_version_after >= EDGE_TEMPORAL_EPOCH_SCHEMA_VERSION
            && !edge_vector_prune_complete(&connection).map_err(|_| EngineOpenError::Io {
                message: "could not read edge-vector prune marker".to_string(),
            })?
        {
            prune_orphaned_edge_vectors(&connection).map_err(|_| EngineOpenError::Io {
                message: "could not prune orphaned edge vector rows".to_string(),
            })?;
        }

        // 0.8.20 Slice 15d (R-20-PR, Q5) — boot re-derive the projection registry
        // (the engine `ProjectionSpec` is a derived cache). For every persisted
        // declaration, clear + backfill its EAV / property-FTS rows from the
        // canonical nodes so a crash window (registry row survives, projection
        // rows partial) self-heals idempotently. A no-op single empty-table read
        // on every DB that has not declared a projection. On the writer
        // connection, single-threaded, before readers spawn — like the tokenizer
        // reproject above. Runs after the fix-6 edge-vector prune above; the two
        // are independent boot reconciliations.
        if !operator_recovery_open
            && !physical_erasure::active(&connection).map_err(|_| EngineOpenError::Io {
                message: "physical erasure metadata is malformed".into(),
            })?
        {
            rederive_projections_on_boot(&connection).map_err(|_| EngineOpenError::Io {
                message: "could not re-derive projection registry on boot".to_string(),
            })?;
        }

        // 0.8.20 Slice 21 fix-1 (codex §9 round 1 [P2], ledger `TC-71`) — bring an
        // ALREADY-ENROLLED inert vector kind into agreement with the role-aware
        // decision. Slice 21c closed the three forward doors, but a database that
        // already ran the old code under `{roles:[filterable], vector:{}}` keeps
        // its `_fathomdb_vector_kinds` rows — `vector_kind_needs_enrolment`
        // short-circuits on `kind_is_vector_indexed` and never reaches the new
        // predicate, and `project_canonical_node_row` reads only the registry
        // membership — so upgrading did not actually stop the unwanted embeddings.
        // Narrowly authorised (registry EXISTS, declares a `vector` sub-object,
        // and declares no `searchable→vector` projection) so a LEGACY workspace
        // with a working dense arm is never touched; see
        // [`registry_governs_an_inert_dense_arm`]. Deletes no embedding. Runs
        // BEFORE `run_vector_equivalence_probe` (which fires after `open_locked`
        // returns), so a database whose only enrolment was the inert one pays no
        // probe embeds on the healing open. Another boot reconciliation on the
        // writer connection, single-threaded, before readers spawn.
        if !physical_debt && !operator_recovery_open {
            reconcile_inert_vector_enrolments_on_boot(&connection).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not reconcile inert vector kind enrolments on boot".to_string(),
                }
            })?;
        }

        // 0.8.20 Slice 15e — reconcile the live `vector_default` attribute columns
        // with the registry's `filterable` set. On a DB whose vec0 shape already
        // matches the registry (the common case, incl. every reopen of a DB that
        // declared filterable projections in a prior session) this is a pure
        // no-op: the diff is empty, so boot never re-inserts and NEVER silently
        // wipes the corpus. It converges only a shape that drifted from the
        // registry (e.g. a restored registry row). A no-op when the table is
        // absent (no embedder). Runs on the writer connection, single-threaded,
        // before readers spawn — like the boot re-derive above.
        if !physical_debt && !operator_recovery_open {
            let tx = frozen_read::begin_visibility_writer(&connection).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not begin vector-attr reconcile on boot".to_string(),
                }
            })?;
            reconcile_vector_attr_columns(&tx, embedder_identity.dimension).map_err(|_| {
                EngineOpenError::Io {
                    message: "could not reconcile vector attribute columns on boot".to_string(),
                }
            })?;
            tx.commit().map_err(|_| EngineOpenError::Io {
                message: "could not commit vector-attr reconcile on boot".to_string(),
            })?;
        }

        // EU-5f — recovery pin (`dev/design/embedder.md` §0.3, Hazard 4). If
        // the identity is MC-required, no mean is pinned, yet the workspace
        // already holds >= MEAN_VEC_PIN_THRESHOLD vector rows (e.g. a crash
        // between the threshold-crossing write and its pin commit), derive
        // the mean from the existing un-centered rows and pin+re-quantize
        // now, single-threaded, before the projection workers spawn. The
        // NULL guard makes this idempotent on subsequent opens.
        if !physical_debt
            && !operator_recovery_open
            && identity_requires_mean_centering(embedder_identity)
            && !embedder_mean_vec_pinned
        {
            let row_count: u64 = connection
                .query_row("SELECT COUNT(*) FROM _fathomdb_vector_row_loc", [], |row| row.get(0))
                .unwrap_or(0);
            if row_count >= MEAN_VEC_PIN_THRESHOLD {
                recover_mean_vec_pin(&mut connection, embedder_identity).map_err(|_| {
                    EngineOpenError::Io {
                        message: "could not recover mean-centering pin".to_string(),
                    }
                })?;
                embedder_mean_vec_pinned = true;
            }
        }

        if fresh_database
            && migration.schema_version_before == 0
            && migration.schema_version_after >= 35
        {
            physical_erasure::initialize_fresh(&connection).map_err(|_| EngineOpenError::Io {
                message: "could not initialize fresh sanitation state".into(),
            })?;
        }

        let warmup_started = Instant::now();
        // Static identity capability — see `dev/design/embedder.md`
        // §0.6. Today only the bge-small identity reports `true`; the
        // noop scaffolding identity is `false`. EU-5b's identity flip
        // makes the Default path return `true` here automatically.
        let embedder_mean_centering_required = embedder_identity.name == BGE_SMALL_EMBEDDER_NAME;
        // EU-5a2 — populated from `_fathomdb_embedder_profiles.mean_vec`
        // by `check_embedder_profile` above (was hard-coded `false` in
        // EU-5a1). Dimension invariant (§0.2) enforced by that check.
        let report = OpenReport {
            schema_version_before: migration.schema_version_before,
            schema_version_after: migration.schema_version_after,
            migration_steps: migration.migration_steps,
            embedder_warmup_ms: u64::try_from(warmup_started.elapsed().as_millis())
                .unwrap_or(u64::MAX),
            query_backend: "fathomdb-query + fathomdb-vector-simd",
            default_embedder: embedder_identity.clone(),
            // TODO(EU-5b): surface `LoadedWeights.download_ms` from the
            // loader once the Default path materializes through it.
            embedder_download_ms: None,
            // TODO(EU-5b): surface `LoadedWeights.events` from the loader.
            embedder_events: Vec::new(),
            embedder_mean_centering_required,
            embedder_mean_vec_pinned,
            embedder_device_resolution: None,
            reranker_device_resolution: None,
            reranker_compiled: cfg!(feature = "default-reranker"),
            cuda_compiled: cfg!(any(feature = "embed-cuda", feature = "rerank-cuda")),
            rerank_available: false,
            // 0.8.23 Slice 80.6 (D-80.6-6) — set by `open_with_migrations`
            // only when an opted-in CUDA default-embedder open measured one.
            embedder_gpu_allocation_witness: None,
            stop_words_sha256: stop_words_sha256.to_string(),
        };

        let mut readers = Vec::with_capacity(READER_POOL_SIZE);
        let mut lookaside_rcs: Vec<i32> = Vec::with_capacity(READER_POOL_SIZE);
        for _ in 0..READER_POOL_SIZE {
            let reader = open_managed_connection(
                &path,
                #[cfg(any(test, feature = "test-hooks"))]
                ManagedConnectionCategory::ReaderWorker,
                #[cfg(any(test, feature = "test-hooks"))]
                &managed_connections,
            )
            .map_err(|err| map_open_sqlite_error(err, OpenStage::HeaderProbe))?;
            // Pack 6.G G.1: configure per-connection lookaside BEFORE
            // any PRAGMA / prepare runs on this reader. Reordering this
            // after the journal-mode / query_only PRAGMAs would let
            // SQLite silently ignore the lookaside setting.
            let rc: i32 = configure_reader_lookaside(&reader);
            debug_assert_eq!(
                rc,
                rusqlite::ffi::SQLITE_OK,
                "sqlite3_db_config(LOOKASIDE) must return SQLITE_OK on a freshly opened reader",
            );
            lookaside_rcs.push(rc);
            // The writer connection already ensured persistent WAL mode on the
            // database file header above; skipping a redundant per-reader
            // `PRAGMA journal_mode = WAL` avoids forcing eager `sqlite3Init()`
            // across all 8 reader connections during `Engine::open`.
            //
            // OPP-12 Phase-1 (0.8.19 Slice 10, design §3 gap-4) — `secure_delete=ON`
            // at EVERY connection open, not just the writer. `secure_delete` is a
            // per-connection pager flag, so a reader-pool connection that frees a
            // page (vector-rewrite / projection DELETEs run off non-writer
            // connections) would otherwise leave that freed content on disk,
            // defeating GDPR erasure. Set BEFORE `query_only=ON` so the ordering is
            // unambiguous (the flag is a pager setting, not a DB write).
            reader
                .pragma_update(None, "secure_delete", "ON")
                .map_err(|err| map_open_sqlite_error(err, OpenStage::WalReplay))?;
            reader
                .pragma_update(None, "query_only", "ON")
                .map_err(|err| map_open_sqlite_error(err, OpenStage::SchemaProbe))?;
            apply_perf_experiment_reader_pragmas(&reader);
            readers.push(reader);
        }

        Ok((connection, readers, report, lookaside_rcs, coverage_seed))
    }
}

/// 0.8.20 Slice 15c (TC-33) fix-6 — `_fathomdb_open_state` key set once the
/// one-time edge-vector prune commits durably (written in the SAME transaction
/// as the vec0 DELETEs). Gating repair on this marker's ABSENCE — not on
/// crossing the step-23 boundary — makes it crash-retryable: the step-23
/// migration commits `user_version = 23` (edges dropped, sidecar cleared) in its
/// own transaction, and the prune runs in a later transaction on open. A crash
/// in that window leaves a durable `user_version = 23` with orphaned vec0 rows;
/// a boundary-crossing gate (`before < 23`) would skip the prune forever on the
/// next open (it sees `before == 23`). The marker is absent on any DB upgraded
/// before this fix shipped, so the prune runs once and cleans the lingering
/// orphans; thereafter the paired vec0/sidecar insert+delete keeps the invariant
/// so no new orphans arise.
const EDGE_VECTOR_PRUNE_MARKER_KEY: &str = "tc33_edge_vector_prune_complete";

/// 0.8.20 Slice 15c (TC-33) fix-6 — has the one-time edge-vector prune committed
/// durably on this DB? Keys off the [`EDGE_VECTOR_PRUNE_MARKER_KEY`] row written
/// inside the prune transaction; its absence means the prune never ran (a DB
/// upgraded before this fix shipped, or a crash between the step-23 commit and
/// the prune commit) and must (re-)run.
///
/// A MISSING `_fathomdb_open_state` table is reported as "complete" (skip the
/// prune) — that table is created by migration step 1, so its absence means the
/// DB never ran our migrations (a synthetic/foreign shape rejected downstream);
/// the prune must not run, and must not mask those errors, on it. Mirrors
/// [`search_index_tokenizer_reproject_complete`].
fn edge_vector_prune_complete(connection: &Connection) -> rusqlite::Result<bool> {
    match connection.query_row(
        "SELECT value FROM _fathomdb_open_state WHERE key = ?1",
        [EDGE_VECTOR_PRUNE_MARKER_KEY],
        |row| row.get::<_, String>(0),
    ) {
        Ok(value) => Ok(value == "1"),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
        Err(rusqlite::Error::SqliteFailure(_, Some(ref message)))
            if message.contains("no such table") =>
        {
            Ok(true)
        }
        Err(err) => Err(err),
    }
}

/// Prune any Path A packed vector row (`_fathomdb_vector_row_loc`) that has NO
/// `_fathomdb_vector_rows` sidecar entry, then record the durable completion
/// marker, all in one `BEGIN IMMEDIATE` transaction (crash-retryable: a crash
/// before COMMIT leaves no marker and the next open re-runs).
///
/// A packed vector row and its `_fathomdb_vector_rows` sidecar are written and
/// deleted together in the same transaction on every steady-state path, so this
/// targets only historical orphaned edge vectors and touches nothing on a
/// healthy corpus. Node vector rows retain their sidecar entry and are never
/// pruned.
fn prune_orphaned_edge_vectors(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| {
        crate::frozen_read::require_clean_visibility(connection)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let sidecar: std::collections::HashSet<i64> = {
            let mut statement = connection.prepare("SELECT rowid FROM _fathomdb_vector_rows")?;
            let rows = statement.query_map([], |row| row.get::<_, i64>(0))?;
            let mut set = std::collections::HashSet::new();
            for r in rows {
                set.insert(r?);
            }
            set
        };
        let vec_rowids: Vec<i64> = {
            let mut statement = connection.prepare("SELECT rowid FROM _fathomdb_vector_row_loc")?;
            let rows = statement.query_map([], |row| row.get::<_, i64>(0))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out
        };
        for rowid in vec_rowids {
            if !sidecar.contains(&rowid) {
                // Delete orphaned Path A packed vector row by `rowid` through
                // the single shared vector-row delete primitive.
                delete_vector_partition_row(connection, rowid)?;
            }
        }
        connection.execute(
            "INSERT INTO _fathomdb_open_state(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![EDGE_VECTOR_PRUNE_MARKER_KEY, "1"],
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => connection.execute_batch("COMMIT"),
        Err(err) => {
            let _ = connection.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

pub(crate) fn probe_open_integrity(connection: &Connection) -> Result<(), EngineOpenError> {
    // `SELECT COUNT(*) FROM sqlite_schema` forces a full traversal of the
    // sqlite_schema b-tree; this surfaces page-1 b-tree corruption that a
    // bare `PRAGMA schema_version` (which only reads the schema cookie
    // out of the file header) would miss.
    connection
        .query_row("SELECT COUNT(*) FROM sqlite_schema", [], |row| row.get::<_, i64>(0))
        .map_err(|err| map_open_sqlite_error(err, OpenStage::SchemaProbe))?;
    let user_version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|err| map_open_sqlite_error(err, OpenStage::SchemaProbe))?;
    if user_version == SCHEMA_VERSION {
        let has_legacy_vec0: bool = connection
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_schema
                    WHERE type = 'table'
                      AND (name = 'vector_default' OR name LIKE 'vector\\_default\\_%' ESCAPE '\\')
                )",
                [],
                |row| row.get(0),
            )
            .map_err(|err| map_open_sqlite_error(err, OpenStage::SchemaProbe))?;
        if has_legacy_vec0 {
            return Err(EngineOpenError::Corruption(CorruptionDetail {
                kind: CorruptionKind::SchemaInconsistent,
                stage: OpenStage::SchemaProbe,
                locator: CorruptionLocator::TableRow { table: "vector_default", rowid: 0 },
                recovery_hint: RecoveryHint {
                    code: "E_CORRUPT_SCHEMA",
                    doc_anchor: "design/recovery.md#schema-inconsistent",
                },
            }));
        }
    }
    Ok(())
}

pub(crate) fn probe_database_header(connection: &Connection) -> Result<(), EngineOpenError> {
    connection
        .query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))
        .map(|_| ())
        .map_err(|err| map_open_sqlite_error(err, OpenStage::HeaderProbe))
}

/// Pre-`pragma WAL` sidecar validation. SQLite silently discards a WAL
/// file whose header magic is wrong or whose advertised page size is
/// outside `[512, SQLITE_MAX_PAGE_SIZE]`, which would cause us to lose
/// committed frames at open time. AC-035a requires that we instead
/// refuse to open with `Corruption(WalReplayFailure)` rather than
/// silently rebuild from a truncated WAL.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WalSidecarHeader {
    AbsentOrShort,
    Valid,
    Malformed { offset: u64 },
}

pub(crate) fn classify_wal_sidecar(db_path: &Path) -> Result<WalSidecarHeader, EngineOpenError> {
    let mut wal_path = db_path.as_os_str().to_owned();
    wal_path.push("-wal");
    let wal_path = PathBuf::from(wal_path);
    // Bounded read: the WAL header is fixed-layout in the first 32
    // bytes (magic + format + page-size + checkpoint-seq + salts +
    // checksums); frame data starts at offset 32 and is irrelevant to
    // the magic + page-size pre-check. A `std::fs::read` of the whole
    // sidecar would force an unclean-shutdown open path to allocate
    // and copy the entire WAL into memory before SQLite touches
    // recovery — a real latency + RSS regression on AC-035.
    use std::io::Read;
    let mut file = match open_regular_file_nofollow(&wal_path, false, false) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WalSidecarHeader::AbsentOrShort)
        }
        Err(_) => {
            return Err(EngineOpenError::Io {
                message: "database WAL sidecar is not accessible".to_string(),
            })
        }
    };
    let mut bytes = [0u8; 32];
    if let Err(error) = file.read_exact(&mut bytes) {
        if error.kind() == std::io::ErrorKind::UnexpectedEof {
            // A short (< 32-byte) sidecar carries no committed frames;
            // SQLite treats it as empty and re-initializes WAL state.
            return Ok(WalSidecarHeader::AbsentOrShort);
        }
        return Err(EngineOpenError::Io {
            message: "database WAL sidecar could not be read".to_string(),
        });
    }
    let magic = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let page_size = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    // WAL_MAGIC mask per SQLite `walIndexRecover`: low bit distinguishes
    // big-endian vs little-endian checksum encoding; the rest of the
    // magic is fixed.
    const WAL_MAGIC_MASK: u32 = 0xFFFF_FFFE;
    const WAL_MAGIC: u32 = 0x377F_0682;
    const SQLITE_MAX_PAGE_SIZE: u32 = 65536;
    let magic_ok = (magic & WAL_MAGIC_MASK) == WAL_MAGIC;
    let page_size_ok =
        page_size.is_power_of_two() && (512..=SQLITE_MAX_PAGE_SIZE).contains(&page_size);
    if magic_ok && page_size_ok {
        return Ok(WalSidecarHeader::Valid);
    }
    Ok(WalSidecarHeader::Malformed { offset: if !magic_ok { 0 } else { 8 } })
}

fn probe_wal_sidecar(db_path: &Path) -> Result<(), EngineOpenError> {
    let WalSidecarHeader::Malformed { offset } = classify_wal_sidecar(db_path)? else {
        return Ok(());
    };
    Err(EngineOpenError::Corruption(CorruptionDetail {
        kind: CorruptionKind::WalReplayFailure,
        stage: OpenStage::WalReplay,
        locator: CorruptionLocator::FileOffset { offset },
        recovery_hint: RecoveryHint {
            code: "E_CORRUPT_WAL_REPLAY",
            doc_anchor: "design/recovery.md#wal-replay-failures",
        },
    }))
}

pub(crate) fn reject_legacy_shape(connection: &Connection) -> Result<(), EngineOpenError> {
    let has_legacy_table = table_exists(connection, "fathom_nodes")
        || table_exists(connection, "fathom_edges")
        || table_exists(connection, "fathom_chunks");
    if !has_legacy_table {
        return Ok(());
    }

    let seen =
        connection.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0)).unwrap_or(0);
    Err(EngineOpenError::IncompatibleSchemaVersion { seen, supported: SCHEMA_VERSION })
}

pub(crate) fn validate_dependency_generation_on_open(
    connection: &Connection,
    schema_version: u32,
) -> Result<(), EngineOpenError> {
    if schema_version < SOURCE_DEPENDENCY_SCHEMA_VERSION {
        return Ok(());
    }
    let valid = (|| -> Result<bool, rusqlite::Error> {
        let value: String = connection.query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key=?1",
            [DEPENDENCY_GENERATION_KEY],
            |row| row.get(0),
        )?;
        let Some(generation) = canonical_dependency_generation(&value) else {
            return Ok(false);
        };
        let max_generation: i64 = connection.query_row(
            "SELECT COALESCE(MAX(registered_dependency_generation), 0) \
             FROM _fathomdb_source_dependencies",
            [],
            |row| row.get(0),
        )?;
        Ok(max_generation >= 0 && generation >= max_generation as u64)
    })()
    .unwrap_or(false);
    if valid {
        return Ok(());
    }
    Err(EngineOpenError::Corruption(CorruptionDetail {
        kind: CorruptionKind::SchemaInconsistent,
        stage: OpenStage::SchemaProbe,
        locator: CorruptionLocator::TableRow { table: "_fathomdb_open_state", rowid: 0 },
        recovery_hint: RecoveryHint {
            code: "E_CORRUPT_SCHEMA",
            doc_anchor: "design/recovery.md#schema-inconsistent",
        },
    }))
}

fn table_exists(connection: &Connection, table: &str) -> bool {
    connection
        .query_row(
            "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1",
            [table],
            |_row| Ok(()),
        )
        .is_ok()
}

// Historical profiles remain readable through explicit no-provider admission;
// production Default must match the pinned built-in identity.
pub(crate) const DEFAULT_EMBEDDER_NAME: &str = "fathomdb-bge-small-en-v1.5";
pub(crate) const DEFAULT_EMBEDDER_REVISION: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
pub(crate) const DEFAULT_EMBEDDER_DIMENSION: u32 = 384;

// Mean-centering follows the admitted built-in identity, not a device/backend name.
pub(crate) const BGE_SMALL_EMBEDDER_NAME: &str = "fathomdb-bge-small-en-v1.5";

static EXPLANATION_OPEN_NONCE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn mint_explanation_open_nonce() -> u128 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let sequence = EXPLANATION_OPEN_NONCE_SEQUENCE.fetch_add(1, Ordering::Relaxed) as u128;
    time.rotate_left(17) ^ sequence
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpenReport {
    pub schema_version_before: u32,
    pub schema_version_after: u32,
    pub migration_steps: Vec<MigrationStepReport>,
    pub embedder_warmup_ms: u64,
    pub query_backend: &'static str,
    pub default_embedder: EmbedderIdentity,
    /// Total wall time the loader spent materializing default-embedder
    /// weights — covers HF GETs, sha256 verification, atomic rename,
    /// parent-dir fsync (POSIX), and cache directory writes. This is
    /// the "engine open paid by the embedder" envelope, useful for SLA
    /// budgeting; it is intentionally wider than just the bytes-flowing
    /// time so callers see the full first-use cost.
    ///
    /// `Some(ms)` when network bytes flowed (`bytes_downloaded > 0`);
    /// `None` for injected test/evaluation providers (loader bypassed) and on
    /// full cache hits (no bytes flowed). For pure per-file network
    /// analysis, use the `DefaultEmbedderDownload` events on
    /// [`embedder_events`](Self::embedder_events) — each event carries
    /// the file's bytes + sha256 + cache path.
    pub embedder_download_ms: Option<u64>,
    /// Structured loader events (`dev/design/embedder.md` §7). Empty for
    /// injected test/evaluation providers; populated from `LoadedWeights.events`
    /// for the Default path.
    pub embedder_events: Vec<EmbedderEvent>,
    /// Static identity capability (`dev/design/embedder.md` §0.6). True
    /// iff the live embedder identity is the bge-small default, which is
    /// the only identity that ships with the EU-5a2 mean-centering apply
    /// paths. `false` for `fathomdb-noop` and for any other
    /// injected test/evaluation identity. EU-5b's identity flip makes the Default
    /// path return `true` here.
    pub embedder_mean_centering_required: bool,
    /// Dynamic workspace state (`dev/design/embedder.md` §0.6). True iff
    /// `_fathomdb_embedder_profiles.mean_vec IS NOT NULL` for the default
    /// profile. EU-5a2 reads from the schema column added in migration
    /// step 10; the value is dimension-validated (§0.2) at open time
    /// and fails closed via `EmbedderIdentityMismatch` on drift.
    pub embedder_mean_vec_pinned: bool,
    /// Strict CPU/CUDA policy resolution used to construct the default
    /// embedder. `None` for injected test/evaluation providers or None.
    /// A present report is the one selection passed into default-embedder
    /// construction; forced CUDA failures return
    /// [`EngineOpenError::EmbedDevicePolicy`] rather than report CPU.
    pub embedder_device_resolution: Option<DeviceResolution>,
    /// Independent CPU/CUDA selection for the optional cross-encoder. This is
    /// never inferred from embedding-device state and makes no claim about
    /// database candidate retrieval or scoring.
    pub reranker_device_resolution: Option<RerankerDeviceResolution>,
    /// Compile-time truth: `true` iff this binary was built with the
    /// `default-reranker` feature (also implied by `rerank-cuda` / `rerank-metal`).
    pub reranker_compiled: bool,
    /// Compile-time truth: `true` iff this binary was built with CUDA support
    /// for embedding or reranking (`embed-cuda` or `rerank-cuda`).
    pub cuda_compiled: bool,
    /// Open-time runtime readiness for cross-encoder reranking, evaluated with
    /// zero network I/O and zero GPU tensor allocation: `true` iff the reranker
    /// feature is compiled in, its open-time device policy succeeded, and its
    /// weights are loaded in-process or SHA-256-verified in the local cache.
    pub rerank_available: bool,
    /// Retained in-process allocation witness v2 from an opted-in built-in
    /// default-embedder open. `None` means no witness was taken, including
    /// caller/no-provider paths; a requested default-embedder witness failure
    /// refuses the open rather than degrading to `None`.
    ///
    /// Common device/process identity and global samples remain truthful.
    /// Private success uses the tagged live USED proof, so its common global
    /// delta may be zero or negative. Both methods retain the model floor and
    /// a real forward. The actual integrated/private method uses one touched
    /// 64 MiB same-pool control with exact release; discrete/global retains its
    /// bounded raw control. See `ADR-0.8.28-attributable-cuda-allocation-witness.md`.
    ///
    /// This opt-in costs a second model load and deliberate control work;
    /// ordinary opens do not perform it ([`ENV_GPU_ALLOCATION_WITNESS`]).
    pub embedder_gpu_allocation_witness: Option<GpuAllocationWitness>,
    /// SHA-256 (lowercase hex) of the effective query stop words this engine
    /// compiles with ([`DEFAULT_STOP_WORDS_SHA256`](crate::DEFAULT_STOP_WORDS_SHA256)
    /// for the built-in list), so a receipt can record it without a query.
    pub stop_words_sha256: String,
}

#[derive(Debug)]
pub struct OpenedEngine {
    pub engine: Engine,
    pub report: OpenReport,
}

impl OpenedEngine {
    /// Return the process-wide SQLite configuration effective for this open.
    pub fn runtime_configuration(&self) -> RuntimeConfiguration {
        effective_runtime_configuration()
    }
}

/// EU-5b — loader-supplied open-time telemetry threaded into
/// `OpenReport.embedder_download_ms` and `OpenReport.embedder_events`.
#[derive(Clone, Debug)]
pub(crate) struct LoaderInfo {
    pub(crate) download_ms: Option<u64>,
    pub(crate) events: Vec<EmbedderEvent>,
    pub(crate) device_resolution: DeviceResolution,
    /// 0.8.23 Slice 80.6 (D-80.6-6) — the opted-in in-process GPU allocation
    /// witness. `None` for every path that measured none.
    pub(crate) gpu_allocation_witness: Option<GpuAllocationWitness>,
}

/// 0.8.23 Slice 80.6 (D-80.6-6) — opt-in switch for the in-process GPU
/// allocation witness carried on [`OpenReport::embedder_gpu_allocation_witness`].
///
/// Built-in default-embedder opens parse this switch. Witnessing loads the
/// pinned model a second time and performs the selected method's control:
/// integrated/private uses touched 64 MiB live USED accounting, while
/// discrete/non-private retains its bounded raw/global control. This work is
/// not imposed on ordinary opens. Current records use the v2 tagged schema.
///
/// On that path `1`/`true` enable it; unset, empty, `0`/`false` disable it.
/// Other values are rejected rather than read as off. A requested witness
/// failure refuses that default-embedder open with a named error.
pub const ENV_GPU_ALLOCATION_WITNESS: &str = "FATHOMDB_GPU_ALLOCATION_WITNESS";

/// Parse [`ENV_GPU_ALLOCATION_WITNESS`]. Pure, so every arm is testable on a
/// host with no GPU and on a build with no CUDA.
#[cfg(any(feature = "default-embedder", test))]
pub(crate) fn parse_gpu_allocation_witness_opt_in(raw: Option<&str>) -> Result<bool, String> {
    match raw.map(str::trim) {
        None | Some("") => Ok(false),
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "1" | "true" => Ok(true),
            "0" | "false" => Ok(false),
            other => Err(format!(
                "{ENV_GPU_ALLOCATION_WITNESS} must be 1/true or 0/false, got {other:?}"
            )),
        },
    }
}

#[cfg(any(test, feature = "default-embedder", feature = "default-reranker"))]
fn cuda_pool_open_error(failure: fathomdb_embedder::CudaPoolFailure) -> EngineOpenError {
    use fathomdb_embedder::CudaPoolFailure;
    match failure {
        CudaPoolFailure::Exhausted { ordinal, max_size_bytes, message } => {
            EngineOpenError::CudaPoolExhausted { ordinal, max_size_bytes, message }
        }
        CudaPoolFailure::ContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        } => EngineOpenError::CudaContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        },
        CudaPoolFailure::PrivateBuildRefused { ordinal, message } => {
            EngineOpenError::CudaPrivateBuildRefused { ordinal, message }
        }
    }
}

/// A failed embedder device resolution at open: a private-pool probe failure
/// is its typed open kind under every policy, never a CPU move.
#[cfg(any(test, feature = "default-embedder"))]
fn embed_device_policy_open_error(
    error: fathomdb_embedder::EmbedDevicePolicyError,
) -> EngineOpenError {
    use fathomdb_embedder::{DeviceResolutionError, EmbedDevicePolicyError};
    match error {
        EmbedDevicePolicyError::Resolution(DeviceResolutionError::CudaPool(failure)) => {
            cuda_pool_open_error(failure)
        }
        error => EngineOpenError::EmbedDevicePolicy(error),
    }
}

/// A failed reranker device resolution at open: the three CUDA pool kinds
/// are their typed open variants; every other refusal is unchanged.
#[cfg(any(test, feature = "default-reranker"))]
fn reranker_device_policy_open_error(error: RerankerDevicePolicyError) -> EngineOpenError {
    use fathomdb_embedder::RerankerDeviceResolutionError;
    match error {
        RerankerDevicePolicyError::Resolution(RerankerDeviceResolutionError::CudaPool(failure)) => {
            cuda_pool_open_error(failure)
        }
        RerankerDevicePolicyError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
            EngineOpenError::CudaPoolExhausted { ordinal, max_size_bytes, message }
        }
        RerankerDevicePolicyError::CudaContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        } => EngineOpenError::CudaContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        },
        RerankerDevicePolicyError::CudaPrivateBuildRefused { ordinal, message } => {
            EngineOpenError::CudaPrivateBuildRefused { ordinal, message }
        }
        error => EngineOpenError::RerankerDevicePolicy(error),
    }
}

/// Map a default-embedder load failure at `stage` (`loader` or `construct`).
/// The three CUDA pool kinds become their typed open variants rather than an
/// untyped embedder failure.
#[cfg(feature = "default-embedder")]
fn default_embedder_load_error(
    stage: &str,
    error: fathomdb_embedder::loader::EmbedderLoadError,
) -> EngineOpenError {
    use fathomdb_embedder::loader::EmbedderLoadError;
    match error {
        EmbedderLoadError::CudaPoolExhausted { ordinal, max_size_bytes, message } => {
            EngineOpenError::CudaPoolExhausted { ordinal, max_size_bytes, message }
        }
        EmbedderLoadError::CudaContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        } => EngineOpenError::CudaContextLost {
            recorded_context_id,
            current_context_id,
            driver_error,
            operation,
        },
        EmbedderLoadError::CudaPrivateBuildRefused { ordinal, message } => {
            EngineOpenError::CudaPrivateBuildRefused { ordinal, message }
        }
        other => EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
            message: format!("default embedder {stage}: {other}"),
        }),
    }
}

/// Measure the in-process GPU allocation witness when the operator asked for
/// one, and only then.
///
/// The contract is deliberately binary: opted in means this open carries a
/// witness or it fails, and not opted in means `None`. There is no third
/// outcome where the field is `None` while the operator believes a witness was
/// taken, because that is how a missing measurement becomes indistinguishable
/// from a measurement of zero (R80-12).
#[cfg(feature = "default-embedder")]
fn witness_gpu_allocation_if_requested(
    device_resolution: &DeviceResolution,
) -> Result<Option<GpuAllocationWitness>, EngineOpenError> {
    let raw = std::env::var(ENV_GPU_ALLOCATION_WITNESS).ok();
    let requested = parse_gpu_allocation_witness_opt_in(raw.as_deref())
        .map_err(|message| EngineOpenError::Embedder(RuntimeEmbedderError::Failed { message }))?;
    if !requested {
        return Ok(None);
    }
    run_requested_gpu_allocation_witness(device_resolution).map(Some)
}

/// Name a refusal rather than degrading to `None`, carrying the witness's own
/// stable failure tag so the caller reads the same vocabulary the retained
/// record uses.
#[cfg(feature = "default-embedder")]
fn gpu_allocation_witness_refusal(tag: &str, detail: &str) -> EngineOpenError {
    EngineOpenError::Embedder(RuntimeEmbedderError::Failed {
        message: format!(
            "{ENV_GPU_ALLOCATION_WITNESS} was requested but no GPU allocation witness \
             could be produced ({tag}): {detail}"
        ),
    })
}

#[cfg(all(feature = "default-embedder", feature = "embed-cuda"))]
fn run_requested_gpu_allocation_witness(
    device_resolution: &DeviceResolution,
) -> Result<GpuAllocationWitness, EngineOpenError> {
    use fathomdb_embedder::{AllocationWitnessConfig, EffectiveEmbedDevice};

    let ordinal = match &device_resolution.effective_device {
        EffectiveEmbedDevice::Cuda(info) => info.ordinal,
        EffectiveEmbedDevice::Cpu => {
            return Err(gpu_allocation_witness_refusal(
                "cpu_fallback",
                "the embedder device policy resolved to CPU, so there is no GPU \
                 allocation to witness",
            ));
        }
    };
    fathomdb_embedder::run_default_embedder_allocation_witness(AllocationWitnessConfig {
        ordinal,
        ..AllocationWitnessConfig::default()
    })
    .map_err(|error| gpu_allocation_witness_refusal(error.as_str(), &error.to_string()))
}

#[cfg(all(feature = "default-embedder", not(feature = "embed-cuda")))]
fn run_requested_gpu_allocation_witness(
    _device_resolution: &DeviceResolution,
) -> Result<GpuAllocationWitness, EngineOpenError> {
    Err(gpu_allocation_witness_refusal(
        "cuda_not_compiled",
        "this artifact has no CUDA provider compiled in",
    ))
}

/// Supported production provider selection before 1.x.
#[derive(Clone)]
pub enum EmbedderChoice {
    /// Load the pinned built-in BGE/Mean implementation. Requires `default-embedder`.
    Default,
    /// Open without a provider, validating existing profile metadata without inference.
    None,
}

/// Hidden provider injection for explicitly enabled tests and offline evaluation.
/// It is not accepted by production engine admission.
// Built once per open and moved into it, so the size of the device
// resolution variant costs nothing; boxing it would change the public shape.
#[cfg(any(test, feature = "test-hooks", feature = "tc5-benchmark"))]
#[doc(hidden)]
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum TestEmbedderChoice {
    /// Use the engine's default embedder. With the `default-embedder`
    /// Cargo feature enabled, this materializes a `CandleBgeEmbedder`
    /// via the EU-3 loader at `Engine::open`; on first use the loader
    /// downloads pinned bge-small-en-v1.5 weights from HuggingFace per
    /// `ADR-0.7.1-default-embedder-weight-fetch`. Without the feature,
    /// this returns `EmbedderError::Failed` directing the caller to
    /// rebuild with `--features default-embedder` or supply
    /// `TestEmbedderChoice::Caller`.
    Default,
    /// Caller supplies the embedder instance. The supplied embedder's
    /// `identity()` becomes the workspace's default-profile identity.
    Caller(Arc<dyn Embedder>),
    /// Caller supplies an embedder plus its already-resolved device outcome.
    ///
    /// The resolution is recorded in [`OpenReport::embedder_device_resolution`]
    /// exactly once. This is for opt-in embedders, such as ONNX Runtime, whose
    /// final CUDA/CPU outcome is known only after their own construction.
    CallerWithDeviceResolution {
        /// The caller-supplied runtime embedder.
        embedder: Arc<dyn Embedder>,
        /// The embedder's final CPU/CUDA resolution.
        device_resolution: DeviceResolution,
    },
    /// No embedder configured. Engine opens; subsequent vector writes
    /// fail with `EngineError::EmbedderNotConfigured`. Useful for
    /// read-only or canonical-only flows.
    None,
}

pub(crate) fn default_embedder_identity() -> EmbedderIdentity {
    EmbedderIdentity::new(
        DEFAULT_EMBEDDER_NAME,
        DEFAULT_EMBEDDER_REVISION,
        DEFAULT_EMBEDDER_DIMENSION,
    )
}

pub(crate) fn is_ro_dir_sqlite_open_error(error: &rusqlite::Error) -> bool {
    const SQLITE_READONLY_DIRECTORY: i32 = 1544;
    const SQLITE_CANTOPEN: i32 = 14;
    let Some(sqlite) = error.sqlite_error() else {
        return false;
    };
    sqlite.extended_code == SQLITE_READONLY_DIRECTORY || sqlite.extended_code == SQLITE_CANTOPEN
}

/// Confirm that the parent directory is read-only (Unix `access(W_OK)`) or that
/// `<db>.rlock` cannot be opened writable (non-Unix) before dropping `.rlock` into
/// the gated `immutable=1` fallback. Prevents a read-only (`0444`) DB or `.rlock`
/// file inside a writable directory from silently bypassing `.rlock`.
pub(crate) fn is_parent_dir_or_rlock_readonly(canonical_path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        if let Some(parent) = canonical_path.parent() {
            if let Ok(c_parent) = CString::new(parent.as_os_str().as_bytes()) {
                if unsafe { libc::access(c_parent.as_ptr(), libc::W_OK) } != 0 {
                    let err = std::io::Error::last_os_error();
                    return is_readonly_or_permission_error(&err);
                }
            }
        }
        false
    }
    #[cfg(not(unix))]
    {
        match open_regular_file_nofollow(&rlock_path(canonical_path), true, false) {
            Ok(_) => false,
            Err(err) => is_readonly_or_permission_error(&err),
        }
    }
}

/// Strictly read-only embedder profile validation for [`Engine::open_readonly`].
/// Never writes or inserts into `_fathomdb_embedder_profiles`.
fn validate_embedder_profile_readonly(
    connection: &Connection,
    supplied: Option<&EmbedderIdentity>,
    requested_vector_retention: Option<VectorRetentionMode>,
) -> Result<(EmbedderIdentity, bool), EngineOpenError> {
    let drift = || {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    };
    let mut statement = connection
        .prepare(
            "SELECT name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob, vector_retention
             FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
        )
        .map_err(|error| map_open_sqlite_error(error, OpenStage::EmbedderIdentity))?;
    let mut rows = statement.query([]).map_err(|_| drift())?;
    let Some(row) = rows.next().map_err(|_| drift())? else {
        if requested_vector_retention.is_some_and(|req| req != VectorRetentionMode::AllRevisions) {
            return Err(EngineOpenError::EngineConfiguration(
                EngineConfigurationError::VectorRetentionMismatch,
            ));
        }
        return Ok((supplied.cloned().unwrap_or_else(default_embedder_identity), false));
    };

    let stored_name = row.get::<_, String>(0).map_err(|_| drift())?;
    let stored_revision = row.get::<_, String>(1).map_err(|_| drift())?;
    let dimension = row.get::<_, u32>(2).map_err(|_| drift())?;
    if dimension == 0 || (dimension as usize) > crate::packed_vector::MAX_PROFILE_DIMENSION {
        return Err(drift());
    }
    let stored = EmbedderIdentity::new(stored_name, stored_revision, dimension);
    if let Some(supplied) = supplied {
        if stored.name != supplied.name || stored.revision != supplied.revision {
            return Err(EngineOpenError::EmbedderIdentityMismatch {
                stored,
                supplied: supplied.clone(),
            });
        }
        if dimension != supplied.dimension {
            return Err(EngineOpenError::EmbedderDimensionMismatch {
                stored: dimension,
                supplied: supplied.dimension,
            });
        }
    }

    let mean_vec: Option<Vec<u8>> = row.get::<_, Option<Vec<u8>>>(3).map_err(|_| drift())?;
    let pinned = match mean_vec {
        Some(bytes) => {
            let expected_len = (dimension as usize).saturating_mul(4);
            if bytes.len() != expected_len {
                if let Some(supplied) = supplied {
                    return Err(EngineOpenError::EmbedderIdentityMismatch {
                        stored,
                        supplied: supplied.clone(),
                    });
                }
                return Err(drift());
            }
            for chunk in bytes.chunks_exact(4) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if !v.is_finite() {
                    return Err(drift());
                }
            }
            true
        }
        None => false,
    };

    let chunk_rows = row.get::<_, i64>(4).map_err(|_| drift())?;
    let quant_mode = row.get::<_, String>(5).map_err(|_| drift())?;
    let model_blob = row.get::<_, Option<Vec<u8>>>(6).map_err(|_| drift())?;
    let retention_raw = row.get::<_, String>(7).map_err(|_| drift())?;
    let stored_retention = VectorRetentionMode::parse(&retention_raw).ok_or_else(drift)?;
    if requested_vector_retention.is_some_and(|req| req != stored_retention) {
        return Err(EngineOpenError::EngineConfiguration(
            EngineConfigurationError::VectorRetentionMismatch,
        ));
    }
    let parsed_mode = crate::packed_vector::QuantMode::parse(&quant_mode).map_err(|_| drift())?;
    if chunk_rows <= 0 || chunk_rows > crate::packed_vector::MAX_CHUNK_ROWS as i64 {
        return Err(drift());
    }
    match parsed_mode {
        crate::packed_vector::QuantMode::Bin1F32 | crate::packed_vector::QuantMode::Bin1Sq8F32 => {
            if model_blob.is_some() {
                return Err(drift());
            }
        }
    }
    Ok((stored, pinned))
}

fn check_embedder_profile(
    connection: &Connection,
    supplied: &EmbedderIdentity,
    requested_vector_retention: Option<VectorRetentionMode>,
) -> Result<bool, EngineOpenError> {
    // Returns `true` iff `_fathomdb_embedder_profiles.mean_vec IS NOT NULL`
    // for the default profile (and its byte length matches `4 * dimension`
    // per `dev/design/embedder.md` §0.2). EU-5a2: column lands in step 10.
    let has_retention_col: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_embedder_profiles') WHERE name = 'vector_retention')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    let select_sql = if has_retention_col {
        "SELECT name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob, vector_retention
         FROM _fathomdb_embedder_profiles WHERE profile = 'default'"
    } else {
        "SELECT name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob, 'all_revisions'
         FROM _fathomdb_embedder_profiles WHERE profile = 'default'"
    };
    let mut statement = match connection.prepare(select_sql) {
        Ok(statement) => statement,
        Err(_) => return Ok(false),
    };
    let mut rows = statement.query([]).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::OpaqueSqliteError { sqlite_extended_code: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;

    let Some(row) = rows.next().map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::OpaqueSqliteError { sqlite_extended_code: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?
    else {
        if has_retention_col {
            let retention = requested_vector_retention.unwrap_or_default();
            connection
                .execute(
                    "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension, vector_retention)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![
                        DEFAULT_VECTOR_PROFILE,
                        supplied.name,
                        supplied.revision,
                        supplied.dimension,
                        retention.as_str()
                    ],
                )
                .map_err(|_| EngineOpenError::Io {
                    message: "could not persist embedder profile".to_string(),
                })?;
        } else {
            connection
                .execute(
                    "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension)
                     VALUES(?1, ?2, ?3, ?4)",
                    params![
                        DEFAULT_VECTOR_PROFILE,
                        supplied.name,
                        supplied.revision,
                        supplied.dimension
                    ],
                )
                .map_err(|_| EngineOpenError::Io {
                    message: "could not persist embedder profile".to_string(),
                })?;
        }
        return Ok(false);
    };

    let stored_name = row.get::<_, String>(0).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    let stored_revision = row.get::<_, String>(1).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    let dimension = row.get::<_, u32>(2).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;

    let stored = EmbedderIdentity::new(stored_name, stored_revision, dimension);

    if stored.name != supplied.name || stored.revision != supplied.revision {
        return Err(EngineOpenError::EmbedderIdentityMismatch {
            stored,
            supplied: supplied.clone(),
        });
    }
    if dimension != supplied.dimension {
        return Err(EngineOpenError::EmbedderDimensionMismatch {
            stored: dimension,
            supplied: supplied.dimension,
        });
    }

    // EU-5a2 / `dev/design/embedder.md` §0.2 invariant: if `mean_vec` is
    // populated, byte length MUST equal `4 * dimension`. Debug builds
    // assert; release builds fail closed via EmbedderIdentityMismatch
    // (the same fail-closed channel the rest of profile drift takes).
    let mean_vec: Option<Vec<u8>> = row.get::<_, Option<Vec<u8>>>(3).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    if dimension == 0 || (dimension as usize) > crate::packed_vector::MAX_PROFILE_DIMENSION {
        return Err(EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        }));
    }
    let pinned = match mean_vec {
        Some(bytes) => {
            let expected_len = (dimension as usize).saturating_mul(4);
            // `dev/design/embedder.md` §0.2 invariant: when populated,
            // `mean_vec` byte length MUST equal `4 * dimension` and every
            // stored `f32` must be finite.
            if bytes.len() != expected_len {
                return Err(EngineOpenError::EmbedderIdentityMismatch {
                    stored,
                    supplied: supplied.clone(),
                });
            }
            for chunk in bytes.chunks_exact(4) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if !v.is_finite() {
                    return Err(EngineOpenError::Corruption(CorruptionDetail {
                        kind: CorruptionKind::EmbedderIdentityDrift,
                        stage: OpenStage::EmbedderIdentity,
                        locator: CorruptionLocator::TableRow {
                            table: "_fathomdb_embedder_profiles",
                            rowid: 0,
                        },
                        recovery_hint: RecoveryHint {
                            code: "E_CORRUPT_EMBEDDER_IDENTITY",
                            doc_anchor: "design/recovery.md#embedder-identity-drift",
                        },
                    }));
                }
            }
            true
        }
        None => false,
    };

    let chunk_rows = row.get::<_, i64>(4).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    let quant_mode = row.get::<_, String>(5).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    let model_blob = row.get::<_, Option<Vec<u8>>>(6).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    let retention_raw = row.get::<_, String>(7).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    let stored_retention = VectorRetentionMode::parse(&retention_raw).ok_or(
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        }),
    )?;
    if requested_vector_retention.is_some_and(|req| req != stored_retention) {
        return Err(EngineOpenError::EngineConfiguration(
            EngineConfigurationError::VectorRetentionMismatch,
        ));
    }
    let parsed_mode = crate::packed_vector::QuantMode::parse(&quant_mode).map_err(|_| {
        EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        })
    })?;
    if chunk_rows <= 0 || chunk_rows > crate::packed_vector::MAX_CHUNK_ROWS as i64 {
        return Err(EngineOpenError::Corruption(CorruptionDetail {
            kind: CorruptionKind::EmbedderIdentityDrift,
            stage: OpenStage::EmbedderIdentity,
            locator: CorruptionLocator::TableRow { table: "_fathomdb_embedder_profiles", rowid: 0 },
            recovery_hint: RecoveryHint {
                code: "E_CORRUPT_EMBEDDER_IDENTITY",
                doc_anchor: "design/recovery.md#embedder-identity-drift",
            },
        }));
    }
    match parsed_mode {
        crate::packed_vector::QuantMode::Bin1F32 | crate::packed_vector::QuantMode::Bin1Sq8F32 => {
            if model_blob.is_some() {
                return Err(EngineOpenError::Corruption(CorruptionDetail {
                    kind: CorruptionKind::EmbedderIdentityDrift,
                    stage: OpenStage::EmbedderIdentity,
                    locator: CorruptionLocator::TableRow {
                        table: "_fathomdb_embedder_profiles",
                        rowid: 0,
                    },
                    recovery_hint: RecoveryHint {
                        code: "E_CORRUPT_EMBEDDER_IDENTITY",
                        doc_anchor: "design/recovery.md#embedder-identity-drift",
                    },
                }));
            }
        }
    }

    Ok(pinned)
}

pub(crate) fn read_only_sqlite_uri(path: &Path) -> String {
    sqlite_uri(path, "mode=ro")
}

pub(crate) fn immutable_uri(path: &Path) -> String {
    sqlite_uri(path, "immutable=1")
}

pub(crate) fn sqlite_uri(path: &Path, query: &str) -> String {
    let mut uri = String::from("file:");
    for byte in sqlite_runtime_path(path).as_os_str().as_encoded_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(char::from(*byte))
            }
            byte => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                uri.push('%');
                uri.push(char::from(HEX[usize::from(byte >> 4)]));
                uri.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
        }
    }
    uri.push('?');
    uri.push_str(query);
    uri
}

impl Engine {
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn default_embedder_profile_for_test(&self) -> Result<EmbedderIdentity, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        load_default_profile(connection).map_err(|_| EngineError::Storage)
    }
}

#[cfg(all(test, feature = "default-embedder"))]
mod default_embedder_load_error_tests {
    use fathomdb_embedder::loader::EmbedderLoadError;

    use super::*;

    #[test]
    fn pool_kind_load_failures_become_the_typed_open_variants() {
        assert_eq!(
            default_embedder_load_error(
                "construct",
                EmbedderLoadError::CudaPoolExhausted {
                    ordinal: 0,
                    max_size_bytes: 9,
                    message: "m".to_owned(),
                },
            ),
            EngineOpenError::CudaPoolExhausted {
                ordinal: 0,
                max_size_bytes: 9,
                message: "m".into()
            }
        );
        assert_eq!(
            default_embedder_load_error(
                "construct",
                EmbedderLoadError::CudaContextLost {
                    recorded_context_id: 3,
                    current_context_id: None,
                    driver_error: "d".to_owned(),
                    operation: "o".to_owned(),
                },
            ),
            EngineOpenError::CudaContextLost {
                recorded_context_id: 3,
                current_context_id: None,
                driver_error: "d".into(),
                operation: "o".into(),
            }
        );
        assert_eq!(
            default_embedder_load_error(
                "construct",
                EmbedderLoadError::CudaPrivateBuildRefused { ordinal: 1, message: "m".to_owned() },
            ),
            EngineOpenError::CudaPrivateBuildRefused { ordinal: 1, message: "m".into() }
        );
    }

    #[test]
    fn other_load_failures_keep_the_embedder_failure() {
        let error = default_embedder_load_error(
            "construct",
            EmbedderLoadError::DeviceInitialization { message: "no device".to_owned() },
        );
        let EngineOpenError::Embedder(RuntimeEmbedderError::Failed { message }) = error else {
            panic!("expected Embedder(Failed), got {error:?}")
        };
        assert!(message.contains("default embedder construct"), "{message}");
        assert!(message.contains("no device"), "{message}");
    }
}

#[cfg(test)]
mod device_policy_open_error_tests {
    use fathomdb_embedder::{
        CudaPoolFailure, DeviceResolutionError, EmbedDevicePolicyError, RerankerDevicePolicyError,
        RerankerDeviceResolutionError, RerankerDeviceResolutionReason,
    };

    use super::*;

    fn exhausted() -> CudaPoolFailure {
        CudaPoolFailure::Exhausted { ordinal: 0, max_size_bytes: 9, message: "m".to_owned() }
    }

    #[test]
    fn a_pool_failure_in_the_embedder_probe_is_the_typed_open_kind() {
        assert_eq!(
            embed_device_policy_open_error(EmbedDevicePolicyError::Resolution(
                DeviceResolutionError::CudaPool(exhausted())
            )),
            EngineOpenError::CudaPoolExhausted {
                ordinal: 0,
                max_size_bytes: 9,
                message: "m".into()
            }
        );
        assert_eq!(
            embed_device_policy_open_error(EmbedDevicePolicyError::Resolution(
                DeviceResolutionError::CudaPool(CudaPoolFailure::ContextLost {
                    recorded_context_id: 3,
                    current_context_id: None,
                    driver_error: "d".to_owned(),
                    operation: "device probe".to_owned(),
                })
            )),
            EngineOpenError::CudaContextLost {
                recorded_context_id: 3,
                current_context_id: None,
                driver_error: "d".into(),
                operation: "device probe".into(),
            }
        );
        assert_eq!(
            embed_device_policy_open_error(EmbedDevicePolicyError::Resolution(
                DeviceResolutionError::CudaPool(CudaPoolFailure::PrivateBuildRefused {
                    ordinal: 1,
                    message: "m".to_owned(),
                })
            )),
            EngineOpenError::CudaPrivateBuildRefused { ordinal: 1, message: "m".into() }
        );
        let other = EmbedDevicePolicyError::Resolution(DeviceResolutionError::CudaNotCompiled {
            ordinal: 0,
        });
        assert_eq!(
            embed_device_policy_open_error(other.clone()),
            EngineOpenError::EmbedDevicePolicy(other)
        );
    }

    #[test]
    fn a_pool_failure_in_the_reranker_probe_is_the_typed_open_kind() {
        assert_eq!(
            reranker_device_policy_open_error(RerankerDevicePolicyError::CudaPoolExhausted {
                ordinal: 0,
                max_size_bytes: 9,
                message: "m".to_owned(),
            }),
            EngineOpenError::CudaPoolExhausted {
                ordinal: 0,
                max_size_bytes: 9,
                message: "m".into()
            }
        );
        assert_eq!(
            reranker_device_policy_open_error(RerankerDevicePolicyError::Resolution(
                RerankerDeviceResolutionError::CudaPool(exhausted())
            )),
            EngineOpenError::CudaPoolExhausted {
                ordinal: 0,
                max_size_bytes: 9,
                message: "m".into()
            }
        );
        assert_eq!(
            reranker_device_policy_open_error(RerankerDevicePolicyError::CudaPrivateBuildRefused {
                ordinal: 1,
                message: "m".to_owned(),
            }),
            EngineOpenError::CudaPrivateBuildRefused { ordinal: 1, message: "m".into() }
        );
        let other = RerankerDevicePolicyError::Resolution(
            RerankerDeviceResolutionError::ForcedCudaUnavailable {
                ordinal: 0,
                reason: RerankerDeviceResolutionReason::CudaProbeFailed,
            },
        );
        assert_eq!(
            reranker_device_policy_open_error(other.clone()),
            EngineOpenError::RerankerDevicePolicy(other)
        );
    }
}

#[cfg(test)]
#[test]
fn slice70_orphan_prune_compares_vector_identity() {
    let conn = crate::vector_storage::slice70_mapping_fixture(false);
    let vec_data = [1.0f32; 8];
    crate::packed_vector::PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &conn,
        "",
        "doc",
        "article",
        &[crate::packed_vector::PackedVecItem {
            rowid: 103,
            vector: &vec_data,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 0,
            status: "",
            attrs: &[],
        }],
    )
    .unwrap();
    prune_orphaned_edge_vectors(&conn).unwrap();
    let ids = conn
        .prepare("SELECT rowid FROM _fathomdb_vector_row_loc ORDER BY rowid")
        .unwrap()
        .query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(ids, [101, 102]);
}

#[cfg(test)]
#[test]
fn ep07_deleted_under_admission_lock_returns_database_not_found_without_artifacts() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join(format!("raced{}", fathomdb_schema::SQLITE_SUFFIX));
    {
        let opened = Engine::open(&path).unwrap();
        opened.engine.close().unwrap();
    }
    // Remove the pre-existing lock so this open creates it fresh and must clean it up on refusal.
    let _ = std::fs::remove_file(lock_path(&path));
    assert!(path.exists());
    assert!(!lock_path(&path).exists());

    let rendezvous = Arc::new(Barrier::new(2));
    install_admission_locked_hook_for_test(path.clone(), Arc::clone(&rendezvous));
    let open_path = path.clone();
    let handle = std::thread::spawn(move || {
        Engine::open_with_choice_config_and_create(
            &open_path,
            EmbedderChoice::None,
            EngineConfig::default(),
            false,
        )
    });

    // Opener now holds PendingDatabaseLock before existence check.
    rendezvous.wait();
    std::fs::remove_file(&path).unwrap();
    rendezvous.wait();

    let result = handle.join().unwrap();
    assert!(
        matches!(result, Err(EngineOpenError::DatabaseNotFound { .. })),
        "expected DatabaseNotFound when deleted under lock, got {result:?}"
    );
    assert!(!path.exists(), "must not recreate deleted database");
    assert!(!lock_path(&path).exists(), "must remove newly created lockfile on refusal");
}

#[cfg(test)]
#[test]
fn reader_connections_defer_sqlite_schema_init() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join(format!("reader-defer-schema{}", fathomdb_schema::SQLITE_SUFFIX));
    let (embedder_identity, stop_words_sha256) = {
        let opened = Engine::open(&path).unwrap();
        let id = opened.report.default_embedder.clone();
        let sw = opened.report.stop_words_sha256.clone();
        opened.engine.close().unwrap();
        (id, sw)
    };
    let managed = Arc::new(ManagedConnectionRegistry::default());
    let mut noop_emit = |_: &MigrationStepReport| {};
    let (_writer, readers, _report, _rcs, _seed) = Engine::open_locked(
        path,
        false,
        fathomdb_schema::MIGRATIONS,
        false,
        false,
        &embedder_identity,
        false,
        &stop_words_sha256,
        None,
        None,
        SyncMode::Normal,
        WalReplicationMode::Standard,
        &mut noop_emit,
        managed,
    )
    .unwrap();
    assert_eq!(readers.len(), READER_POOL_SIZE);
    for (idx, reader) in readers.iter().enumerate() {
        let mut schema_used: i32 = -1;
        let mut schema_hi: i32 = 0;
        unsafe {
            rusqlite::ffi::sqlite3_db_status(
                reader.handle(),
                rusqlite::ffi::SQLITE_DBSTATUS_SCHEMA_USED,
                &mut schema_used,
                &mut schema_hi,
                0,
            );
        }
        assert_eq!(schema_used, 0, "reader {idx} must defer sqlite3Init() during Engine::open");
    }
    for (idx, reader) in readers.iter().enumerate() {
        let cache_size: i64 = reader.query_row("PRAGMA cache_size", [], |row| row.get(0)).unwrap();
        assert_eq!(
            cache_size, -2000,
            "reader {idx} must retain SQLite default -2000 KiB cache_size"
        );
    }
}
