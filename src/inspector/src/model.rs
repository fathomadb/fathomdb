use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::FromRawFd;
use std::path::Path;
fn seal(path: &Path, pin: &str, max: u64) -> Result<File, &'static str> {
    let mut source = File::open(path).map_err(|_| "model_unavailable")?;
    if !source.metadata().map_err(|_| "model_unavailable")?.is_file() {
        return Err("model_unavailable");
    }
    let fd = unsafe {
        libc::memfd_create(
            c"inspector-pinned-asset".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err("model_unavailable");
    }
    let mut target = unsafe { File::from_raw_fd(fd) };
    let mut bytes = 0u64;
    let mut buffer = [0u8; 65536];
    loop {
        let n = source.read(&mut buffer).map_err(|_| "model_unavailable")?;
        if n == 0 {
            break;
        }
        bytes = bytes.checked_add(n as u64).ok_or("model_unavailable")?;
        if bytes > max {
            return Err("model_unavailable");
        }
        target.write_all(&buffer[..n]).map_err(|_| "model_unavailable")?;
    }
    let seals = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } != 0
        || unsafe { libc::fcntl(fd, libc::F_GET_SEALS) } != seals
    {
        return Err("model_unavailable");
    }
    target.seek(SeekFrom::Start(0)).map_err(|_| "model_unavailable")?;
    let mut hash = Sha256::new();
    loop {
        let n = target.read(&mut buffer).map_err(|_| "model_unavailable")?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if actual != pin {
        return Err("model_unavailable");
    }
    target.seek(SeekFrom::Start(0)).map_err(|_| "model_unavailable")?;
    Ok(target)
}
pub(crate) struct Snapshot {
    _files: Vec<File>,
}
impl Snapshot {
    pub(crate) fn new(source: &Path, view: &Path) -> Result<Self, &'static str> {
        use std::os::fd::AsRawFd;
        let description: serde_json::Value =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/build-description.json")))
                .map_err(|_| "model_unavailable")?;
        let identity = format!(
            "{}@{}",
            description["model_repository"].as_str().ok_or("model_unavailable")?,
            description["model_revision"].as_str().ok_or("model_unavailable")?
        );
        let digest: String =
            Sha256::digest(identity.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let relative = Path::new("fathomdb/embedders").join(&digest[..12]);
        let target = view.join(&relative);
        std::fs::create_dir_all(&target).map_err(|_| "model_unavailable")?;
        let mut files = vec![];
        for (name, max) in [
            ("config.json", 65536),
            ("tokenizer.json", 4 * 1024 * 1024),
            ("model.safetensors", 150 * 1024 * 1024),
        ] {
            let file = seal(
                &source.join(&relative).join(name),
                description["assets"][name].as_str().ok_or("model_unavailable")?,
                max,
            )?;
            std::os::unix::fs::symlink(
                format!("/proc/self/fd/{}", file.as_raw_fd()),
                target.join(name),
            )
            .map_err(|_| "model_unavailable")?;
            files.push(file);
        }
        Ok(Self { _files: files })
    }
}
pub(crate) fn ready(path: &Path, immutable: bool) -> bool {
    // Use `immutable=1` on quiescent stores (`!shm_exists && !wal_nonempty`) too so
    // `model::ready` never creates `-shm` before `Session::attach_admitted` acquires `.rlock`.
    let use_immutable = immutable || crate::admission::has_no_shm_and_empty_wal(path);
    let Ok(mut c) = crate::admission::readonly(path, use_immutable) else {
        return false;
    };
    let start = std::time::Instant::now();
    let mut ticks = 0;
    if c.progress_handler(
        1000,
        Some(move || {
            ticks += 1;
            ticks > 100000 || start.elapsed().as_secs() >= 5
        }),
    )
    .is_err()
    {
        return false;
    }
    // Pin a single DEFERRED read snapshot so concurrent writer commits (e.g.
    // projection registration + _fathomdb_vector_attr_digest update) cannot tear.
    if c.execute_batch("BEGIN").is_err() {
        return false;
    }
    let identity:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_embedder_profiles WHERE profile='default' AND name=?1 AND revision=?2 AND dimension=?3)",rusqlite::params![env!("INSPECTOR_DEFAULT_NAME"),env!("INSPECTOR_DEFAULT_REVISION"),env!("INSPECTOR_DEFAULT_DIMENSION").parse::<u32>().unwrap()],|r|r.get(0)).unwrap_or(false);
    if !identity {
        return false;
    }
    let probes: i64 = c
        .query_row("SELECT count(*) FROM (SELECT 1 FROM _fathomdb_embed_probe LIMIT 46)", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);
    if probes != 45 {
        return false;
    }
    let active_only = c
        .query_row(
            "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile='default'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .is_some_and(|mode| mode == "active_only");
    let debt_sql = if active_only {
        "SELECT EXISTS(SELECT 1 FROM canonical_nodes n JOIN _fathomdb_vector_kinds k ON k.kind=n.kind WHERE octet_length(n.body)>0 AND (NOT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal t WHERE t.write_cursor=n.write_cursor AND t.state='up_to_date') OR (n.superseded_at IS NULL AND NOT EXISTS(SELECT 1 FROM _fathomdb_vector_rows r JOIN _fathomdb_vector_spans s ON s.vector_rowid=r.rowid JOIN _fathomdb_vector_row_loc v ON v.rowid=r.rowid JOIN _fathomdb_vector_f32 f ON f.rowid=r.rowid WHERE r.write_cursor=n.write_cursor))))"
    } else {
        "SELECT EXISTS(SELECT 1 FROM canonical_nodes n JOIN _fathomdb_vector_kinds k ON k.kind=n.kind WHERE octet_length(n.body)>0 AND (NOT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal t WHERE t.write_cursor=n.write_cursor AND t.state='up_to_date') OR NOT EXISTS(SELECT 1 FROM _fathomdb_vector_rows r JOIN _fathomdb_vector_spans s ON s.vector_rowid=r.rowid JOIN _fathomdb_vector_row_loc v ON v.rowid=r.rowid JOIN _fathomdb_vector_f32 f ON f.rowid=r.rowid WHERE r.write_cursor=n.write_cursor)))"
    };
    let debt: bool = c.query_row(debt_sql, [], |r| r.get(0)).unwrap_or(true);
    if debt {
        return false;
    }
    vector_attr_digest_reconciled(&c)
}

fn vector_attr_digest_reconciled(c: &rusqlite::Connection) -> bool {
    use rusqlite::OptionalExtension as _;
    use std::collections::BTreeMap;

    let Ok(has_vec_rows): Result<bool, _> =
        c.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc LIMIT 1)", [], |r| {
            r.get(0)
        })
    else {
        return false;
    };
    let Ok(has_chunk_attrs): Result<bool, _> =
        c.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_chunk_attrs LIMIT 1)", [], |r| {
            r.get(0)
        })
    else {
        return false;
    };
    if !has_vec_rows && !has_chunk_attrs {
        return true;
    }

    let mut desired: BTreeMap<String, Option<Vec<String>>> = BTreeMap::new();
    let Ok(mut stmt) = c.prepare(
        "SELECT name, roles, source FROM _fathomdb_projection_registry \
         WHERE entity_class='node' ORDER BY name ASC",
    ) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?))
    }) else {
        return false;
    };
    for row in rows {
        let Ok((name, roles, source_json)) = row else {
            return false;
        };
        if !roles.split(',').any(|t| t.trim() == "filterable") {
            continue;
        }
        let source = match source_json {
            Some(raw) => match serde_json::from_str::<Vec<String>>(&raw) {
                Ok(path) => Some(path),
                Err(_) => return false,
            },
            None => None,
        };
        desired.insert(name, source);
    }

    if has_chunk_attrs {
        let Ok(mut attr_stmt) =
            c.prepare("SELECT DISTINCT attr_key FROM _fathomdb_vector_chunk_attrs")
        else {
            return false;
        };
        let Ok(attr_rows) = attr_stmt.query_map([], |r| r.get::<_, String>(0)) else {
            return false;
        };
        for key in attr_rows {
            let Ok(key) = key else {
                return false;
            };
            if !desired.contains_key(&key) {
                return false;
            }
        }
    }

    if !has_vec_rows || (desired.is_empty() && !has_chunk_attrs) {
        return true;
    }

    let mut hasher = Sha256::new();
    hasher.update(b"fathomdb-vector-attr-spec-v1\0");
    for (name, source) in &desired {
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        match source {
            Some(path) => {
                hasher.update([1u8]);
                hasher.update((path.len() as u64).to_le_bytes());
                for seg in path {
                    hasher.update((seg.len() as u64).to_le_bytes());
                    hasher.update(seg.as_bytes());
                }
            }
            None => hasher.update([0u8]),
        }
    }
    let expected: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let stored: Option<String> = match c
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_vector_attr_digest'",
            [],
            |r| r.get(0),
        )
        .optional()
    {
        Ok(value) => value,
        Err(_) => return false,
    };
    stored.as_deref() == Some(expected.as_str())
}
#[repr(C)]
struct Ruleset {
    access: u64,
}
#[repr(C, packed)]
struct Beneath {
    access: u64,
    fd: i32,
}
pub(crate) fn confine(writable: &[&Path], snapshot: &Path) -> Result<(), &'static str> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let snapshot = snapshot.canonicalize().map_err(|_| "model_confinement")?;
    let roots = writable
        .iter()
        .map(|p| p.canonicalize().map_err(|_| "model_confinement"))
        .collect::<Result<Vec<_>, _>>()?;
    if roots.iter().any(|p| snapshot.starts_with(p)) {
        return Err("model_confinement");
    }
    let abi =
        unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u8>(), 0, 1) };
    if abi < 3 {
        return Err("model_confinement");
    }
    let rights = (1u64 << 1) | (((1u64 << 15) - 1) & !((1u64 << 4) - 1));
    let ruleset = Ruleset { access: rights };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &ruleset,
            std::mem::size_of::<Ruleset>(),
            0,
        )
    };
    if fd < 0 {
        return Err("model_confinement");
    }
    let ruleset_fd = unsafe { File::from_raw_fd(fd as i32) };
    for root in &roots {
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(root)
            .map_err(|_| "model_confinement")?;
        let rule = Beneath { access: rights, fd: dir.as_raw_fd() };
        if unsafe {
            libc::syscall(libc::SYS_landlock_add_rule, ruleset_fd.as_raw_fd(), 1, &rule, 0)
        } != 0
        {
            return Err("model_confinement");
        }
    }
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0
        || unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset_fd.as_raw_fd(), 0) }
            != 0
    {
        return Err("model_confinement");
    }
    deny_network()
}
fn deny_network() -> Result<(), &'static str> {
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    return Err("model_confinement");
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        let instruction = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
        let mut filter = vec![
            instruction(0x20, 0, 0, 4),
            instruction(0x15, 1, 0, ARCH),
            instruction(0x06, 0, 0, 0x80000000),
            instruction(0x20, 0, 0, 0),
            instruction(0x35, 0, 1, 0x40000000),
            instruction(0x06, 0, 0, 0x00050000 | libc::EACCES as u32),
        ];
        for syscall in [libc::SYS_socket, libc::SYS_socketpair, libc::SYS_connect] {
            filter.push(instruction(0x15, 0, 1, syscall as u32));
            filter.push(instruction(0x06, 0, 0, 0x00050000 | libc::EACCES as u32));
        }
        filter.push(instruction(0x06, 0, 0, 0x7fff0000));
        let program = libc::sock_fprog { len: filter.len() as u16, filter: filter.as_mut_ptr() };
        if unsafe { libc::prctl(libc::PR_SET_SECCOMP, 2, &program, 0, 0) } != 0 {
            return Err("model_confinement");
        }
        Ok(())
    }
}
fn protected(name: *const std::os::raw::c_char) -> bool {
    if name.is_null() {
        return false;
    }
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_bytes();
    name.starts_with(b"_fathomdb_vector_")
        || name == b"_fathomdb_embedder_profiles"
        || name == b"_fathomdb_embed_probe"
}
fn is_vacuum_schema(db: *const std::os::raw::c_char) -> bool {
    if db.is_null() {
        return false;
    }
    let bytes = unsafe { std::ffi::CStr::from_ptr(db) }.to_bytes();
    if bytes == b"vacuum_db" {
        return true;
    }
    let Some(hex) = bytes.strip_prefix(b"vacuum_") else {
        return false;
    };
    hex.len() == 16 && hex.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
unsafe extern "C" fn authorize(
    _context: *mut std::ffi::c_void,
    action: i32,
    a: *const std::os::raw::c_char,
    b: *const std::os::raw::c_char,
    db: *const std::os::raw::c_char,
    _source: *const std::os::raw::c_char,
) -> i32 {
    use rusqlite::ffi::*;
    // Production boot graft always prepares an idempotent enrollment INSERT.
    // This table has no embedding bytes; all other dense/probe writes stay denied.
    if action == SQLITE_INSERT
        && !a.is_null()
        && unsafe { std::ffi::CStr::from_ptr(a) }.to_bytes() == b"_fathomdb_vector_kinds"
    {
        return SQLITE_OK;
    }
    // `Engine::backup` (`VACUUM INTO ?1`) attaches the backup output file as
    // SQLite's vacuum schema (`"vacuum_<16-hex>"` or `"vacuum_db"`) and copies
    // rows via `INSERT INTO <vacuum>.<table>`. Permit inserts strictly into
    // that vacuum output schema while keeping every write to `"main"` (and all
    // UPDATE/DELETE/DROP/ALTER everywhere) denied.
    if action == SQLITE_INSERT && is_vacuum_schema(db) {
        return SQLITE_OK;
    }
    let denied = match action {
        SQLITE_INSERT | SQLITE_UPDATE | SQLITE_DELETE | SQLITE_DROP_TABLE | SQLITE_DROP_VTABLE => {
            protected(a)
        }
        SQLITE_ALTER_TABLE | SQLITE_DROP_INDEX | SQLITE_DROP_TRIGGER => protected(b),
        _ => false,
    };
    if denied {
        SQLITE_DENY
    } else {
        SQLITE_OK
    }
}
unsafe extern "C" fn guard_connection(
    connection: *mut rusqlite::ffi::sqlite3,
    _error: *mut *mut std::os::raw::c_char,
    _api: *const rusqlite::ffi::sqlite3_api_routines,
) -> i32 {
    unsafe {
        rusqlite::ffi::sqlite3_set_authorizer(connection, Some(authorize), std::ptr::null_mut())
    }
}
pub(crate) fn deny_dense_writes() -> Result<(), &'static str> {
    let entry: unsafe extern "C" fn(
        *mut rusqlite::ffi::sqlite3,
        *mut *mut std::os::raw::c_char,
        *const rusqlite::ffi::sqlite3_api_routines,
    ) -> std::os::raw::c_int = guard_connection;
    if unsafe { rusqlite::ffi::sqlite3_auto_extension(Some(entry)) } != rusqlite::ffi::SQLITE_OK {
        return Err("model_confinement");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek, SeekFrom, Write};
    const PIN: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    #[test]
    fn sealed_asset_stays_pinned_after_source_replacement_and_refuses_all_mutation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("asset");
        std::fs::write(&path, b"abc").unwrap();
        let result = seal(&path, PIN, 3);
        assert!(result.is_ok(), "pinned asset must be sealed: {result:?}");
        let mut file = result.unwrap();
        std::fs::write(&path, b"xyz").unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut bytes = vec![];
        file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abc");
        assert!(file.write_all(b"x").is_err());
        assert!(file.set_len(0).is_err());
        assert!(file.set_len(100).is_err());
        assert!(seal(&path, PIN, 3).is_err());
        std::fs::write(&path, b"abcx").unwrap();
        assert!(seal(&path, PIN, 3).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(seal(&path, PIN, 3).is_err());
    }
}

#[cfg(test)]
mod boundary_tests {
    #[test]
    fn actual_confinement_blocks_cache_network_and_dense_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = crate::fixtures::database(dir.path());
        let scratch = tempfile::tempdir().unwrap();
        let cache = scratch.path().join("model");
        let work = scratch.path().join("work");
        std::fs::create_dir(&cache).unwrap();
        std::fs::create_dir(&work).unwrap();
        std::fs::write(cache.join("asset"), b"abc").unwrap();
        let db_before = std::fs::read(&path).unwrap();
        let lock_path = std::path::PathBuf::from(format!("{}.lock", path.display()));
        let lock_before = std::fs::read(&lock_path).ok();
        let wal_path = std::path::PathBuf::from(format!("{}-wal", path.display()));
        let wal_before = std::fs::read(&wal_path).ok();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::model::boundary_tests::confinement_child",
                "--ignored",
                "--nocapture",
            ])
            .env("INSPECTOR_BOUNDARY_DB", &path)
            .env("INSPECTOR_BOUNDARY_CACHE", &cache)
            .env("INSPECTOR_BOUNDARY_WORK", &work)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(std::fs::read(cache.join("asset")).unwrap(), b"abc");
        assert_eq!(std::fs::read(&path).unwrap(), db_before, "open_readonly must not mutate <db>");
        assert_eq!(
            std::fs::read(&lock_path).ok(),
            lock_before,
            "open_readonly must not mutate <db>.lock"
        );
        assert_eq!(
            std::fs::read(&wal_path).ok(),
            wal_before,
            "open_readonly must not mutate <db>-wal"
        );

        // Also prove confinement on a 0555 read-only directory snapshot (immutable=1):
        // zero sidecars created or mutated in parent dir while Engine::backup into work/ succeeds.
        use std::os::unix::fs::PermissionsExt;
        let ro_parent = tempfile::tempdir().unwrap();
        let ro_db = ro_parent.path().join("ro-confined.sqlite");
        {
            let opened = fathomdb_engine::Engine::open_with_choice(
                &path,
                fathomdb_engine::EmbedderChoice::None,
            )
            .unwrap();
            opened.engine.backup(&ro_db).unwrap();
            opened.engine.close().unwrap();
        }
        let _ = std::fs::remove_file(format!("{}.sha256", ro_db.display()));
        let ro_bytes_before = std::fs::read(&ro_db).unwrap();
        std::fs::set_permissions(ro_parent.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        let ro_work = scratch.path().join("ro-work");
        std::fs::create_dir(&ro_work).unwrap();
        let ro_res = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::model::boundary_tests::confinement_ro_dir_child",
                "--ignored",
                "--nocapture",
            ])
            .env("INSPECTOR_BOUNDARY_DB", &ro_db)
            .env("INSPECTOR_BOUNDARY_CACHE", &cache)
            .env("INSPECTOR_BOUNDARY_WORK", &ro_work)
            .output()
            .unwrap();
        let ro_entries: Vec<_> =
            std::fs::read_dir(ro_parent.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        let ro_bytes_after = std::fs::read(&ro_db).unwrap();
        let _ = std::fs::set_permissions(ro_parent.path(), std::fs::Permissions::from_mode(0o755));
        assert!(
            ro_res.status.success(),
            "0555 confinement child failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&ro_res.stdout),
            String::from_utf8_lossy(&ro_res.stderr)
        );
        assert_eq!(ro_entries.len(), 1, "zero sidecars may be created in 0555 RO dir");
        assert_eq!(ro_bytes_after, ro_bytes_before);
    }
    #[test]
    #[ignore = "owned subprocess only; mutates its process security boundary"]
    fn confinement_ro_dir_child() {
        let path = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_DB").unwrap());
        let cache = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_CACHE").unwrap());
        let work = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_WORK").unwrap());
        super::confine(&[path.parent().unwrap(), &work], &cache).unwrap();
        fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance)
            .unwrap();
        super::deny_dense_writes().unwrap();
        let opened = fathomdb_engine::Engine::open_readonly_with_choice_and_config(
            &path,
            fathomdb_engine::EmbedderChoice::None,
            fathomdb_engine::EngineConfig::default(),
        )
        .expect("Engine::open_readonly must succeed on 0555 RO dir under confinement");
        let ro_snap = opened
            .engine
            .metrics_snapshot()
            .expect("Engine::metrics_snapshot must succeed on 0555 RO dir under confinement");
        assert!(ro_snap.status.is_readonly);
        assert!(ro_snap.storage_gauges_available);
        let bak_path = work.join("ro-confined-backup.sqlite");
        let report = opened
            .engine
            .backup(&bak_path)
            .expect("Engine::backup from 0555 RO dir into work/ must succeed under confinement");
        assert!(report.bytes > 0);
        assert_eq!(report.sha256.len(), 64);
        assert!(std::path::PathBuf::from(format!("{}.sha256", report.path.display())).is_file());
        opened.engine.close().unwrap();
    }
    #[test]
    #[ignore = "owned subprocess only; mutates its process security boundary"]
    fn confinement_child() {
        let path = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_DB").unwrap());
        let cache = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_CACHE").unwrap());
        let work = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_WORK").unwrap());
        super::confine(&[path.parent().unwrap(), &work], &cache).unwrap();
        assert!(
            std::fs::write(cache.join("asset"), b"bad").is_err(),
            "cache mutation must be denied"
        );
        assert!(std::fs::write(cache.join("new"), b"new").is_err());
        assert!(std::fs::remove_file(cache.join("asset")).is_err());
        std::fs::write(work.join("allowed"), b"ok").unwrap();
        for domain in [libc::AF_INET, libc::AF_INET6, libc::AF_UNIX] {
            assert_eq!(
                unsafe { libc::socket(domain, libc::SOCK_STREAM, 0) },
                -1,
                "new sockets must be denied"
            );
        }
        fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance)
            .unwrap();
        super::deny_dense_writes().unwrap();
        // `Engine::open_readonly_with_choice_and_config` + `Engine::backup` (`VACUUM INTO ?1`)
        // writes only to SQLite's attached `"vacuum_db"` schema inside `work/` and must succeed
        // under both Landlock confinement and `deny_dense_writes()`.
        let opened = fathomdb_engine::Engine::open_readonly_with_choice_and_config(
            &path,
            fathomdb_engine::EmbedderChoice::None,
            fathomdb_engine::EngineConfig::default(),
        )
        .unwrap();
        let snap = opened
            .engine
            .metrics_snapshot()
            .expect("Engine::metrics_snapshot must succeed under Landlock + deny_dense_writes()");
        assert!(snap.status.is_readonly);
        assert!(snap.storage_gauges_available);
        assert!(snap.db_bytes.unwrap_or(0) > 0);
        let bak_path = work.join("confined-backup.sqlite");
        let report = opened
            .engine
            .backup(&bak_path)
            .expect("Engine::backup (VACUUM INTO) must succeed under deny_dense_writes()");
        assert!(report.bytes > 0);
        assert_eq!(report.sha256.len(), 64);
        assert!(std::path::PathBuf::from(format!("{}.sha256", report.path.display())).is_file());
        opened.engine.close().unwrap();
        let bak_conn = rusqlite::Connection::open_with_flags(
            &report.path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let check: String = bak_conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(check, "ok");
        drop(bak_conn);

        let c = rusqlite::Connection::open(&path).unwrap();
        let result = c.execute("DELETE FROM _fathomdb_embed_probe", []);
        assert!(result.is_err(), "probe embedding mutations must be denied");
        assert!(c.execute("DELETE FROM _fathomdb_vector_rows", []).is_err());
        assert!(c.execute("DROP TABLE _fathomdb_vector_spans", []).is_err());
        for path_a_table in [
            "_fathomdb_vector_chunks",
            "_fathomdb_vector_chunk_sq8",
            "_fathomdb_vector_chunk_attrs",
            "_fathomdb_vector_row_loc",
            "_fathomdb_vector_f32",
        ] {
            assert!(
                c.execute(&format!("DELETE FROM {path_a_table}"), []).is_err(),
                "DELETE on Path A table {path_a_table} must be denied under deny_dense_writes()"
            );
            assert!(
                c.execute(&format!("DROP TABLE {path_a_table}"), []).is_err(),
                "DROP TABLE on Path A table {path_a_table} must be denied under deny_dense_writes()"
            );
        }
        assert!(
            c.execute(
                "INSERT INTO _fathomdb_embedder_profiles (profile, name, revision, dimension) \
                 VALUES ('bad', 'bad', 'bad', 1)",
                [],
            )
            .is_err(),
            "direct INSERT into main protected dense tables must remain denied"
        );
        let _: i64 = c.query_row("SELECT count(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    }

    #[test]
    fn deny_dense_writes_opens_cleanly_with_numeric_and_unpopulated_filterable_attrs() {
        use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity};
        use fathomdb_engine::{
            Engine, EngineConfig, InitialState, PreparedWrite, ProjectionRole, PropertyMap,
            PropertyValue, SourceId, TestEmbedderChoice,
        };
        use std::sync::Arc;

        struct DeterministicEmbedder;
        impl Embedder for DeterministicEmbedder {
            fn identity(&self) -> EmbedderIdentity {
                EmbedderIdentity::new(
                    env!("INSPECTOR_DEFAULT_NAME"),
                    env!("INSPECTOR_DEFAULT_REVISION"),
                    env!("INSPECTOR_DEFAULT_DIMENSION").parse().unwrap(),
                )
            }
            fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedderError> {
                let mut v = vec![0.0_f32; 384];
                for (i, b) in text.bytes().enumerate() {
                    v[i % 384] += (b as f32 + 1.0) * 0.01;
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                for x in &mut v {
                    *x /= norm;
                }
                Ok(v)
            }
        }

        fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("filterable-attrs.sqlite");
        {
            let engine = Engine::open_with_test_choice_and_config_for_test(
                &path,
                TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
                EngineConfig::default(),
            )
            .unwrap()
            .engine;
            engine
                .configure_projections(
                    &[
                        crate::fixtures::projection_spec(
                            "priority",
                            &[ProjectionRole::Filterable],
                            None,
                            None,
                            None,
                        ),
                        crate::fixtures::projection_spec(
                            "unpopulated_tag",
                            &[ProjectionRole::Filterable],
                            None,
                            None,
                            None,
                        ),
                    ],
                    &[],
                )
                .unwrap();
            engine.configure_vector_kind_for_test("note").unwrap();
            let mut props = PropertyMap::new();
            props.insert("priority".into(), PropertyValue::Int(42));
            engine
                .write(&[PreparedWrite::Node {
                    kind: "note".into(),
                    body: "node with numeric filterable property and no unpopulated_tag".into(),
                    source_id: SourceId::new("src-filterable").unwrap(),
                    logical_id: Some("filterable-node-1".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props),
                }])
                .unwrap();
            engine.drain(30_000).unwrap();
            engine.close().unwrap();
        }

        // Preconditions: Path A vector row exists, _fathomdb_vector_attr_digest is recorded,
        // and no text _fathomdb_vector_chunk_attrs rows were materialized for the numeric or
        // unpopulated Filterable keys.
        let digest_before: String = {
            let c = rusqlite::Connection::open_with_flags(
                &path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let vec_rows: i64 = c
                .query_row("SELECT count(*) FROM _fathomdb_vector_row_loc", [], |r| r.get(0))
                .unwrap();
            assert!(vec_rows >= 1, "expected >= 1 Path A vector row, got {vec_rows}");
            let attr_rows: i64 = c
                .query_row("SELECT count(*) FROM _fathomdb_vector_chunk_attrs", [], |r| r.get(0))
                .unwrap();
            assert_eq!(
                attr_rows, 0,
                "numeric/unpopulated Filterable keys should produce zero text chunk attr rows"
            );
            c.query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_vector_attr_digest'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(digest_before.len(), 64);

        let scratch = tempfile::tempdir().unwrap();
        let cache = scratch.path().join("model");
        let work = scratch.path().join("work");
        std::fs::create_dir(&cache).unwrap();
        std::fs::create_dir(&work).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::model::boundary_tests::confinement_filterable_attrs_child",
                "--ignored",
                "--nocapture",
            ])
            .env("INSPECTOR_BOUNDARY_DB", &path)
            .env("INSPECTOR_BOUNDARY_CACHE", &cache)
            .env("INSPECTOR_BOUNDARY_WORK", &work)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        let c = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let digest_after: String = c
            .query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key='_fathomdb_vector_attr_digest'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(digest_after, digest_before);
        drop(c);

        // Seed the 45-row embed probe baseline so `model::ready()` exercises the
        // `_fathomdb_vector_attr_digest` and `_fathomdb_vector_chunk_attrs` checks.
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            let probe_vec = vec![0_u8; 384 * 4];
            for ordinal in 0..45_i64 {
                c.execute(
                    "INSERT OR REPLACE INTO _fathomdb_embed_probe(\
                         probe_ordinal, probe_text, reference_vec, embedder_name, embedder_revision, dim\
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        ordinal,
                        format!("probe-{ordinal}"),
                        probe_vec,
                        env!("INSPECTOR_DEFAULT_NAME"),
                        env!("INSPECTOR_DEFAULT_REVISION"),
                        env!("INSPECTOR_DEFAULT_DIMENSION").parse::<u32>().unwrap(),
                    ],
                )
                .unwrap();
            }
            c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        }
        // P2-1: quiescent writable store must report ready() == true without creating -shm.
        assert!(
            !std::path::PathBuf::from(format!("{}-shm", path.display())).exists(),
            "checkpointed closed store should start without -shm"
        );
        assert!(
            super::ready(&path, false),
            "clean reconciled store must report model::ready() == true"
        );
        assert!(
            !std::path::PathBuf::from(format!("{}-shm", path.display())).exists(),
            "model::ready on quiescent writable store must not spuriously create -shm"
        );

        // P2-4: clean 45-probe snapshot in a chmod 0555 RO dir must report ready(true) == true
        // with zero sidecar files created.
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_ready_dir = tempfile::tempdir().unwrap();
            let ro_ready_db = ro_ready_dir.path().join("ro-ready.sqlite");
            std::fs::copy(&path, &ro_ready_db).unwrap();
            std::fs::set_permissions(ro_ready_dir.path(), std::fs::Permissions::from_mode(0o555))
                .unwrap();
            let ok = super::ready(&ro_ready_db, true);
            let entries: Vec<_> = std::fs::read_dir(ro_ready_dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            let _ = std::fs::set_permissions(
                ro_ready_dir.path(),
                std::fs::Permissions::from_mode(0o755),
            );
            assert!(ok, "0555 RO dir 45-probe store must report model::ready(true) == true");
            assert_eq!(entries.len(), 1, "zero sidecars created in 0555 dir by model::ready");
        }

        // Tampering _fathomdb_vector_attr_digest must make model::ready() return false.
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute(
                "UPDATE _fathomdb_open_state SET value=?1 WHERE key='_fathomdb_vector_attr_digest'",
                ["0".repeat(64)],
            )
            .unwrap();
        }
        assert!(
            !super::ready(&path, false),
            "tampered _fathomdb_vector_attr_digest must make model::ready() return false"
        );

        // Restoring the valid digest returns ready() to true, while an unregistered
        // _fathomdb_vector_chunk_attrs key makes ready() return false.
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute(
                "UPDATE _fathomdb_open_state SET value=?1 WHERE key='_fathomdb_vector_attr_digest'",
                [&digest_before],
            )
            .unwrap();
        }
        assert!(super::ready(&path, false));
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            let chunk_id: i64 = c
                .query_row("SELECT chunk_id FROM _fathomdb_vector_chunks LIMIT 1", [], |r| r.get(0))
                .unwrap();
            c.execute(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob) \
                 VALUES (?1, 'unregistered_attr', X'00')",
                [chunk_id],
            )
            .unwrap();
        }
        assert!(
            !super::ready(&path, false),
            "unregistered _fathomdb_vector_chunk_attrs key must make model::ready() return false"
        );
    }

    #[test]
    #[ignore = "owned subprocess only; mutates its process security boundary"]
    fn confinement_filterable_attrs_child() {
        let path = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_DB").unwrap());
        let cache = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_CACHE").unwrap());
        let work = std::path::PathBuf::from(std::env::var_os("INSPECTOR_BOUNDARY_WORK").unwrap());
        super::confine(&[path.parent().unwrap(), &work], &cache).unwrap();
        fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance)
            .unwrap();
        super::deny_dense_writes().unwrap();
        let opened = fathomdb_engine::Engine::open_readonly_with_choice_and_config(
            &path,
            fathomdb_engine::EmbedderChoice::None,
            fathomdb_engine::EngineConfig::default(),
        )
        .expect(
            "Engine::open_readonly must succeed under deny_dense_writes() without writing \
             _fathomdb_vector_chunk_attrs when _fathomdb_vector_attr_digest matches",
        );
        opened.engine.close().unwrap();
        let c = rusqlite::Connection::open(&path).unwrap();
        assert!(
            c.execute(
                "INSERT INTO _fathomdb_vector_chunk_attrs(chunk_id, attr_key, values_blob) \
                 VALUES (1, 'priority', X'00')",
                [],
            )
            .is_err(),
            "writes to _fathomdb_vector_chunk_attrs must remain denied"
        );
    }
}
