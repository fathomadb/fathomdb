use crate::failure::{Failure, Phase};
use fathomdb_engine::{configure_runtime, RuntimeSqliteMode, MEAN_VEC_PIN_THRESHOLD};
use rusqlite::{Connection, OpenFlags};
use std::fs::{File, Metadata, OpenOptions, TryLockError};
use std::io::{BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub(crate) device: u64,
    pub(crate) inode: u64,
}
#[derive(Debug)]
pub(crate) struct Admitted {
    pub(crate) path: PathBuf,
    pub(crate) fingerprint: Fingerprint,
    pub(crate) immutable: bool,
    pub(crate) quiescent: bool,
}
pub(crate) fn fingerprint(path: &Path) -> Result<Fingerprint, &'static str> {
    let metadata = path.metadata().map_err(|_| "missing")?;
    Ok(Fingerprint { device: metadata.dev(), inode: metadata.ino() })
}
pub(crate) fn initialize() -> Result<(), &'static str> {
    configure_runtime(RuntimeSqliteMode::Diagnostics).map_err(|_| "runtime_configuration")?;
    Ok(())
}
fn readonly_uri(path: &Path, immutable: bool) -> Result<String, &'static str> {
    let path = path.to_str().ok_or("invalid_path")?;
    let encoded: String = path
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"/-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    Ok(format!("file:{encoded}?mode=ro{}", if immutable { "&immutable=1" } else { "" }))
}
pub(crate) const DEFAULT_READONLY_TICK_LIMIT: u64 = 100_000;
pub(crate) const ADMISSION_READONLY_TICK_LIMIT: u64 = 2_000_000;
pub(crate) const INTEGRITY_READONLY_TICK_LIMIT: u64 = 2_000_000;
pub(crate) const DEFAULT_READONLY_WALL_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const INTEGRITY_READONLY_WALL_TIMEOUT: Duration = Duration::from_secs(25);

pub(crate) fn readonly(path: &Path, immutable: bool) -> Result<Connection, &'static str> {
    readonly_with_tick_limit(path, immutable, DEFAULT_READONLY_TICK_LIMIT)
}
pub(crate) fn readonly_with_tick_limit(
    path: &Path,
    immutable: bool,
    max_ticks: u64,
) -> Result<Connection, &'static str> {
    readonly_with_budget(path, immutable, max_ticks, DEFAULT_READONLY_WALL_TIMEOUT)
}
pub(crate) fn readonly_with_budget(
    path: &Path,
    immutable: bool,
    max_ticks: u64,
    wall_timeout: Duration,
) -> Result<Connection, &'static str> {
    let mut connection = Connection::open_with_flags(
        readonly_uri(path, immutable)?,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| "malformed_layout")?;
    connection.busy_timeout(Duration::from_millis(100)).map_err(|_| "storage")?;
    connection.pragma_update(None, "query_only", true).map_err(|_| "storage")?;
    let start = Instant::now();
    let mut ticks = 0_u64;
    connection
        .progress_handler(
            1000,
            Some(move || {
                ticks += 1;
                ticks > max_ticks || start.elapsed() >= wall_timeout
            }),
        )
        .map_err(|_| "progress_handler")?;
    Ok(connection)
}
pub(crate) fn decode_sql_aggregate_u64(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> Result<u64, &'static str> {
    match row.get_ref(index).map_err(|_| "storage")? {
        rusqlite::types::ValueRef::Null => Ok(0),
        rusqlite::types::ValueRef::Integer(n) if n >= 0 => Ok(n as u64),
        rusqlite::types::ValueRef::Real(_) | rusqlite::types::ValueRef::Integer(_) => {
            Err("budget_exhausted")
        }
        _ => Err("storage"),
    }
}
pub(crate) fn map_admission_query_err(error: rusqlite::Error) -> &'static str {
    if error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
        "budget_exhausted"
    } else {
        "storage"
    }
}
pub(crate) fn admit(path: &Path) -> Result<Admitted, Failure> {
    preflight_inner(path).map_err(|mut error| {
        error.phase = Phase::Preflight;
        error.status = "refused";
        error.effects_possible = false;
        error
    })
}
#[cfg(test)]
pub(crate) fn preflight(path: &Path) -> Result<Admitted, &'static str> {
    admit(path).map_err(|error| error.error)
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn is_reparse_point(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn is_readonly_or_permission_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        return true;
    }
    #[cfg(unix)]
    {
        matches!(err.raw_os_error(), Some(libc::EACCES | libc::EROFS))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

fn open_ro_nofollow(path: &Path) -> Result<File, std::io::Error> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if meta.file_type().is_symlink() || is_reparse_point(&meta) || !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "non-regular or symlink sidecar",
        ));
    }
    Ok(file)
}

pub(crate) fn has_no_shm_and_empty_wal(path: &Path) -> bool {
    let shm_absent = matches!(
        std::fs::symlink_metadata(sidecar_path(path, "-shm")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    );
    if !shm_absent {
        return false;
    }
    match std::fs::symlink_metadata(sidecar_path(path, "-wal")) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
        Ok(meta) => {
            !meta.file_type().is_symlink()
                && !is_reparse_point(&meta)
                && meta.file_type().is_file()
                && meta.len() == 0
        }
        Err(_) => false,
    }
}

pub(crate) fn is_parent_dir_readonly(canonical_path: &Path) -> bool {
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
        let rlock = sidecar_path(canonical_path, ".rlock");
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        match opts.open(&rlock) {
            Ok(_) => false,
            Err(err) => is_readonly_or_permission_error(&err),
        }
    }
}

/// Read the 100-byte SQLite header through SQLite's own `immutable=1` VFS
/// (`SQLITE_FCNTL_FILE_POINTER` + `xRead(0..100)`), avoiding any raw `File::open`
/// on `<db>` (`P1-1` POSIX lock safety).
fn read_header_via_vfs(path: &Path) -> Result<[u8; 100], Failure> {
    let uri = readonly_uri(path, true).map_err(Failure::preflight)?;
    let connection = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| Failure::preflight("malformed_header"))?;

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
        return Err(Failure::preflight("malformed_header"));
    }

    let mut header = [0_u8; 100];
    // SAFETY: `p_file` is owned by `connection` (alive across this call); we verify
    // `pMethods` and `xRead` are non-null before reading 100 bytes at offset 0.
    let read_rc = unsafe {
        let methods = (*p_file).pMethods;
        if methods.is_null() {
            return Err(Failure::preflight("malformed_header"));
        }
        let Some(x_read) = (*methods).xRead else {
            return Err(Failure::preflight("malformed_header"));
        };
        x_read(p_file, header.as_mut_ptr().cast::<std::ffi::c_void>(), 100, 0)
    };
    drop(connection);
    if read_rc != rusqlite::ffi::SQLITE_OK || &header[..16] != b"SQLite format 3\0" {
        return Err(Failure::preflight("malformed_header"));
    }
    Ok(header)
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WalScan {
    /// `<db>-wal` had a valid 32-byte header; `Some((encoding, user_version))` if a
    /// committed Page-1 frame was observed, otherwise `None`.
    Found(Option<(u32, u32)>),
    /// `<db>-wal` vanished (`NotFound`) or was truncated to 0 bytes concurrently
    /// (e.g. writer clean close or `wal_checkpoint(TRUNCATE)`).
    VanishedOrEmpty,
}

/// Validate a non-empty `<db>-wal` header and scan committed Page-1 frames for
/// effective `(encoding, user_version)`. Opens only `-wal` read-only (zero SQLite
/// `fcntl` locks).
pub(crate) fn scan_wal_header_and_page1(path: &Path) -> Result<WalScan, Failure> {
    let wal_path = sidecar_path(path, "-wal");
    let file = match open_ro_nofollow(&wal_path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(WalScan::VanishedOrEmpty);
        }
        Err(_) => return Err(Failure::preflight("initial_sidecar")),
    };
    let meta = file.metadata().map_err(|_| Failure::preflight("initial_sidecar"))?;
    if meta.len() == 0 {
        return Ok(WalScan::VanishedOrEmpty);
    }
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut header = [0_u8; 32];
    reader.read_exact(&mut header).map_err(|_| Failure::preflight("initial_sidecar"))?;
    let magic = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
    let big_endian = match magic {
        0x377f_0682 => false,
        0x377f_0683 => true,
        _ => return Err(Failure::preflight("initial_sidecar")),
    };
    let format = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
    if format != 3_007_000 {
        return Err(Failure::preflight("initial_sidecar"));
    }
    let raw_page_size = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
    let page_size: usize = match raw_page_size {
        1 => 65_536,
        n if (512..=65_536).contains(&n) && n.is_power_of_two() => n as usize,
        _ => return Err(Failure::preflight("initial_sidecar")),
    };
    let salt1 = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
    let salt2 = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
    let hdr_s0 = u32::from_be_bytes([header[24], header[25], header[26], header[27]]);
    let hdr_s1 = u32::from_be_bytes([header[28], header[29], header[30], header[31]]);
    let mut cksum = wal_checksum(&header[0..24], (0, 0), big_endian);
    if cksum != (hdr_s0, hdr_s1) {
        return Err(Failure::preflight("initial_sidecar"));
    }

    let mut frame_hdr = [0_u8; 24];
    let mut page_buf = vec![0_u8; page_size];
    let mut pending_page1: Option<(u32, u32)> = None;
    let mut committed_page1: Option<(u32, u32)> = None;
    loop {
        if reader.read_exact(&mut frame_hdr).is_err() || reader.read_exact(&mut page_buf).is_err() {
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
            let enc = u32::from_be_bytes([page_buf[56], page_buf[57], page_buf[58], page_buf[59]]);
            let uv = u32::from_be_bytes([page_buf[60], page_buf[61], page_buf[62], page_buf[63]]);
            pending_page1 = Some((enc, uv));
        }
        if db_size != 0 {
            if let Some(vals) = pending_page1.take() {
                committed_page1 = Some(vals);
            }
        }
    }
    Ok(WalScan::Found(committed_page1))
}

fn cleanup_newly_created_shm(path: &Path) {
    let shm = sidecar_path(path, "-shm");
    if let Ok(meta) = std::fs::symlink_metadata(&shm) {
        if !meta.file_type().is_symlink() && !is_reparse_point(&meta) && meta.file_type().is_file()
        {
            let _ = std::fs::remove_file(&shm);
        }
    }
}

fn preflight_inner(path: &Path) -> Result<Admitted, Failure> {
    initialize()?;
    let metadata = path.metadata().map_err(|_| "missing")?;
    if !metadata.is_file() {
        return Err(Failure::preflight("not_regular"));
    }
    if metadata.len() == 0 {
        return Err(Failure::preflight("empty"));
    }
    if metadata.len() < 100 {
        return Err(Failure::preflight("malformed_header"));
    }
    let path = path.canonicalize().map_err(|_| "missing")?;

    let mut wal_nonempty = false;
    let mut shm_exists = false;
    for suffix in ["-wal", "-shm", "-journal"] {
        match std::fs::symlink_metadata(sidecar_path(&path, suffix)) {
            Ok(m) => {
                if m.file_type().is_symlink() || is_reparse_point(&m) || !m.file_type().is_file() {
                    return Err(Failure::preflight("initial_sidecar"));
                }
                if suffix == "-journal" && m.len() != 0 {
                    return Err(Failure::preflight("initial_sidecar"));
                }
                if suffix == "-wal" && m.len() != 0 {
                    wal_nonempty = true;
                }
                if suffix == "-shm" {
                    shm_exists = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(Failure::preflight("initial_sidecar")),
        }
    }

    let mut lock_exists = false;
    let mut rlock_exists = false;
    for (suffix, flag) in
        [(fathomdb_schema::LOCK_SUFFIX, &mut lock_exists), (".rlock", &mut rlock_exists)]
    {
        match std::fs::symlink_metadata(sidecar_path(&path, suffix)) {
            Ok(m) => {
                if m.file_type().is_symlink() || is_reparse_point(&m) || !m.file_type().is_file() {
                    return Err(Failure::preflight("missing_lock"));
                }
                *flag = true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(Failure::preflight("missing_lock")),
        }
    }

    // Enforce Spike A A6 preconditions strictly for EACCES/EROFS read-only parent dirs,
    // acquiring `.lock` before `.rlock` (canonical ADR #108 §1.2 lock order).
    // Writable 0755 directories always remain `immutable = false`.
    let ro_dir = is_parent_dir_readonly(&path);
    let (_ro_lock_guard, immutable) = if ro_dir {
        if shm_exists || wal_nonempty {
            return Err(Failure::preflight("initial_sidecar"));
        }
        let guard = if lock_exists {
            let lock = open_ro_nofollow(&sidecar_path(&path, fathomdb_schema::LOCK_SUFFIX))
                .map_err(|_| Failure::preflight("missing_lock"))?;
            match lock.try_lock_shared() {
                Ok(()) => Some(lock),
                Err(TryLockError::WouldBlock) | Err(_) => return Err(Failure::preflight("locked")),
            }
        } else {
            None
        };
        (guard, true)
    } else {
        (None, false)
    };

    // Probe existing `.rlock` with shared flock before reading schema/layout
    // (also prevents racing writer bootstrap when writer holds exclusive `.rlock`).
    let _rlock_guard = if rlock_exists {
        let rlock = open_ro_nofollow(&sidecar_path(&path, ".rlock"))
            .map_err(|_| Failure::preflight("missing_lock"))?;
        match rlock.try_lock_shared() {
            Ok(()) => Some(rlock),
            Err(TryLockError::WouldBlock) | Err(_) => return Err(Failure::preflight("locked")),
        }
    } else {
        None
    };

    let header = read_header_via_vfs(&path)?;
    let main_encoding = u32::from_be_bytes(header[56..60].try_into().unwrap());
    let main_uv = u32::from_be_bytes(header[60..64].try_into().unwrap());
    let quiescent = !shm_exists && !wal_nonempty;

    if quiescent {
        // Branch A: quiescent store, snapshot, or 0555 read-only directory.
        if main_encoding != 1 {
            return Err(Failure::preflight("unsupported_encoding"));
        }
        if main_uv != fathomdb_schema::SCHEMA_VERSION {
            return Err(Failure::schema(main_uv));
        }
        let connection = readonly(&path, true)?;
        validate_layout(&connection)?;
        drop(connection);
    } else {
        // Branch B: active WAL or SHM in a writable directory.
        let (effective_encoding, effective_uv) = if wal_nonempty {
            match scan_wal_header_and_page1(&path)? {
                WalScan::Found(Some(vals)) => vals,
                WalScan::Found(None) => (main_encoding, main_uv),
                WalScan::VanishedOrEmpty => {
                    // Writer cleanly closed or ran wal_checkpoint(TRUNCATE) between
                    // symlink_metadata and WAL scan: re-read post-checkpoint Page 1.
                    let refreshed = read_header_via_vfs(&path)?;
                    (
                        u32::from_be_bytes(refreshed[56..60].try_into().unwrap()),
                        u32::from_be_bytes(refreshed[60..64].try_into().unwrap()),
                    )
                }
            }
        } else {
            (main_encoding, main_uv)
        };
        if effective_encoding != 1 {
            return Err(Failure::preflight("unsupported_encoding"));
        }
        if effective_uv != fathomdb_schema::SCHEMA_VERSION {
            return Err(Failure::schema(effective_uv));
        }
        let shm_existed_before = shm_exists;
        let layout_result = (|| -> Result<(), Failure> {
            let connection = readonly(&path, false)?;
            validate_layout(&connection)?;
            Ok(())
        })();
        if let Err(err) = layout_result {
            if !shm_existed_before {
                cleanup_newly_created_shm(&path);
            }
            return Err(err);
        }
    }

    // Release in reverse acquisition order: `.rlock` then `.lock`.
    drop(_rlock_guard);
    drop(_ro_lock_guard);
    Ok(Admitted { fingerprint: fingerprint(&path)?, path, immutable, quiescent })
}
fn manifest_columns(table: &str) -> &'static str {
    match table {
        "canonical_nodes" => "write_cursor,kind,body,source_id,logical_id,superseded_at,row_kind,importance,state,reason,valid_from,valid_until,properties,scope",
        "canonical_edges" => "write_cursor,kind,from_id,to_id,source_id,logical_id,superseded_at,body,t_valid,t_invalid,confidence,extractor_model_id,temporal_fallback,properties,scope",
        "operational_collections" => "name,kind,schema_json,retention_json,format_version,created_at",
        "operational_mutations" => "id,collection_name,record_key,op_kind,payload_json,schema_id,write_cursor,scope",
        "operational_state" => "collection_name,record_key,payload_json,schema_id,write_cursor,scope",
        "_fathomdb_artifact_revisions" => "schema_version,revision_id,artifact_class,write_cursor,artifact_role,completeness,scope",
        "_fathomdb_source_links" => "schema_version,artifact_revision_id,source_id,source_version_id,source_revision_id,locator_kind,start_byte,end_byte,hash_algorithm,hash_digest,scope",
        "_fathomdb_source_versions" => "schema_version,source_id,source_version_id,source_revision_id,scope",
        "_fathomdb_source_dependencies" => "schema_version,dependency_id,derived_revision_id,registered_dependency_generation,scope",
        "_fathomdb_dependency_closures" => "schema_version,closure_operation_id,root_kind,root_value,cause,phase,proof_json,closure_sequence,scope",
        "_fathomdb_projection_registry" => "name,roles,fts_tokenizer,vector_embedder,vector_declared,source,entity_class,vector_kinds",
        "canonical_attributes" => "write_cursor,attr_name,attr_value",
        "canonical_property_values" => "entity_class,write_cursor,attr_name,value_type,text_val,num_val,bool_val",
        "_fathomdb_commit_timestamps" => "write_cursor,committed_at_ms",
        "_fathomdb_projection_state" => "kind,last_enqueued_cursor,updated_at",
        "_fathomdb_projection_terminal" => "write_cursor,state,owner_kind",
        "_fathomdb_vector_kinds" => "kind,profile,created_at",
        "_fathomdb_vector_rows" => "rowid,kind,write_cursor",
        "_fathomdb_vector_spans" => "vector_rowid,write_cursor,window_number,byte_start,byte_end,body_length",
        "_fathomdb_erasure_requests" => "ticket,idempotency_key,payload,phase,scope",
        "_fathomdb_embedder_profiles" => "profile,name,revision,dimension,mean_vec,chunk_rows,quant_mode,model_blob,vector_retention",
        "_fathomdb_embed_probe" => "probe_ordinal,probe_text,reference_vec,embedder_name,embedder_revision,dim",
        "_fathomdb_actuation_receipts" => "projection_generation_id,scope",
        "_fathomdb_actuation_receipt_source_refs" => "operation_id,ref_kind,ref_value,scope",
        "_fathomdb_schema_migrations" => "to_version,from_version,step_id,step_checksum_sha256,applied_at_ms,fathomdb_version,backup_sha256,duration_ms,mode",
        "_fathomdb_schema_meta" => "key,value",
        "_fathomdb_read_visibility_state" => "singleton,generation,state_nonce,coalescing,global_struct_gen,global_struct_nonce",
        "_fathomdb_scope_visibility_watermarks" => "scope,partition_kind,add_generation,max_cursor,destructive_generation,state_nonce",
        "_fathomdb_open_state" => "key,value",
        "_fathomdb_projection_generations" => "schema_version,generation_id,declaration_sha256,transition_boundary,role,origin,retired_boundary",
        "_fathomdb_projection_generation_current" => "singleton,generation_id",
        "search_index" | "search_index_v2" | "search_index_edges" => "body,kind,write_cursor",
        "property_search_index" => "attr_value,attr_name,write_cursor",
        "_fathomdb_vector_chunks" => "chunk_id,scope,kind,source_type,row_count,live_count,active_head_count,min_valid_from,max_valid_until,min_created_at,max_created_at,rowids_blob,bin_blob,active_mask,lifecycle_blob,valid_from_blob,valid_until_blob,created_at_blob,statuses_blob,quant_factors_blob",
        "_fathomdb_vector_chunk_sq8" => "chunk_id,sq8_blob",
        "_fathomdb_vector_chunk_attrs" => "chunk_id,attr_key,values_blob",
        "_fathomdb_vector_row_loc" => "rowid,chunk_id,slot,created_at,status",
        "_fathomdb_vector_f32" => "rowid,embedding",
        _ => "1",
    }
}
fn validate_layout(c: &Connection) -> Result<(), &'static str> {
    // Pin a single DEFERRED read snapshot across all layout, marker, profile,
    // vector-shape, and visibility queries so a concurrent live writer cannot
    // cause torn reads (e.g. mean_vec vs vector row count).
    c.execute_batch("BEGIN").map_err(|_| "storage")?;
    for entry in fathomdb_schema::TABLE_MANIFEST {
        let table = entry.name;
        let columns = manifest_columns(table);
        c.prepare(&format!("SELECT {columns} FROM {table} LIMIT 0"))
            .map_err(|_| "malformed_layout")?;
    }
    for key in ["search_index_tokenizer_reproject_complete", "tc33_edge_vector_prune_complete"] {
        let value: String = c
            .query_row("SELECT value FROM _fathomdb_open_state WHERE key=?1", [key], |r| r.get(0))
            .map_err(|_| "missing_marker")?;
        if value != "1" {
            return Err("missing_marker");
        }
    }
    let valid: i64 = c.query_row("SELECT count(*) FROM _fathomdb_projection_generation_current c JOIN _fathomdb_projection_generations g USING(generation_id) WHERE c.singleton=1 AND g.role='serving' AND g.schema_version=1 AND length(g.declaration_sha256)=64", [], |r| r.get(0)).map_err(|_| "invalid_generation")?;
    if valid != 1 {
        return Err("invalid_generation");
    }
    struct DefaultProfileRow {
        name: String,
        revision: String,
        dimension: u32,
        mean_vec: Option<Vec<u8>>,
        chunk_rows: i64,
        quant_mode: String,
        model_blob: Option<Vec<u8>>,
        vector_retention: String,
    }
    let profile = c
        .query_row(
            "SELECT name,revision,dimension,mean_vec,chunk_rows,quant_mode,model_blob,vector_retention FROM _fathomdb_embedder_profiles WHERE profile='default'",
            [],
            |r| {
                Ok(DefaultProfileRow {
                    name: r.get(0)?,
                    revision: r.get(1)?,
                    dimension: r.get(2)?,
                    mean_vec: r.get(3)?,
                    chunk_rows: r.get(4)?,
                    quant_mode: r.get(5)?,
                    model_blob: r.get(6)?,
                    vector_retention: r.get(7)?,
                })
            },
        )
        .map_err(|_| "missing_profile")?;
    let DefaultProfileRow {
        name,
        revision,
        dimension,
        mean_vec,
        chunk_rows,
        quant_mode,
        model_blob,
        vector_retention,
    } = profile;
    if dimension == 0
        || dimension > 65_536
        || mean_vec.as_ref().is_some_and(|bytes| {
            bytes.len() != (dimension as usize).saturating_mul(4)
                || bytes
                    .chunks_exact(4)
                    .any(|ch| !f32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]).is_finite())
        })
    {
        return Err("invalid_profile");
    }
    if name != env!("INSPECTOR_DEFAULT_NAME")
        || revision != env!("INSPECTOR_DEFAULT_REVISION")
        || dimension.to_string() != env!("INSPECTOR_DEFAULT_DIMENSION")
    {
        return Err("incompatible_profile");
    }
    let rogue_vec0: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND (name='vector_default' OR name LIKE 'vector\\_default\\_%' ESCAPE '\\')",
            [],
            |r| r.get(0),
        )
        .map_err(|_| "malformed_vector_shape")?;
    if rogue_vec0 > 0 {
        return Err("malformed_vector_shape");
    }
    if chunk_rows <= 0
        || chunk_rows > 4_096
        || !matches!(quant_mode.as_str(), "bin1_f32" | "bin1_sq8_f32")
        || model_blob.is_some()
        || !matches!(vector_retention.as_str(), "all_revisions" | "active_only")
    {
        return Err("malformed_vector_shape");
    }
    if name == env!("INSPECTOR_MEAN_NAME") && mean_vec.is_none() {
        let count: u64 = c
            .query_row(
                "SELECT MAX(\
                    (SELECT count(*) FROM (SELECT rowid FROM _fathomdb_vector_f32 LIMIT ?1)), \
                    (SELECT count(*) FROM (SELECT rowid FROM _fathomdb_vector_row_loc LIMIT ?1))\
                 )",
                [MEAN_VEC_PIN_THRESHOLD],
                |r| r.get(0),
            )
            .map_err(|_| "malformed_layout")?;
        if count >= MEAN_VEC_PIN_THRESHOLD {
            return Err("mean_recovery_required");
        }
    }
    let visibility: i64 = c.query_row("SELECT count(*) FROM _fathomdb_read_visibility_state WHERE singleton=1 AND generation>=0 AND length(state_nonce)=64 AND typeof(coalescing)='integer' AND coalescing=0 AND global_struct_gen>=0 AND length(global_struct_nonce)=64 AND global_struct_nonce NOT GLOB '*[^0-9a-f]*'", [], |r| r.get(0)).map_err(|_| "invalid_visibility")?;
    if visibility != 1 {
        return Err("invalid_visibility");
    }
    Ok(())
}
