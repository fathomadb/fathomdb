#![no_main]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use arbitrary::Unstructured;
use fathomdb_engine::{
    open_exclusive, read_migration_history, EmbedderChoice, Engine, EngineOpenError,
};
use libfuzzer_sys::fuzz_target;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct SidecarTemplate {
    _dir: TempDir,
    template_bytes: Vec<u8>,
}

fn template() -> &'static SidecarTemplate {
    static TPL: OnceLock<SidecarTemplate> = OnceLock::new();
    TPL.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_readonly_admission_sidecars");
        let path = dir.path().join("template_schema41.sqlite");
        let engine = Engine::open_with_choice(&path, EmbedderChoice::None)
            .expect("bootstrap schema41 template")
            .engine;
        engine.close().expect("close template");
        {
            let conn = Connection::open(&path).expect("checkpoint template");
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        let template_bytes = fs::read(&path).expect("read template bytes");
        SidecarTemplate { _dir: dir, template_bytes }
    })
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// FIFO- and symlink-safe SHA-256 helper (`AC-024b`): ONLY opens regular files.
fn sha256_regular_file(path: &Path) -> Option<[u8; 32]> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).into())
}

#[cfg(unix)]
struct DirModeGuard {
    dir: PathBuf,
    files: Vec<PathBuf>,
    restored: bool,
}

#[cfg(unix)]
impl DirModeGuard {
    fn set_readonly(dir: &Path) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;
        // Skip 0555 test when running as root (uid 0 bypasses DAC permissions).
        if unsafe { libc::geteuid() } == 0 {
            return None;
        }
        let mut files = Vec::new();
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_file()) {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o444));
                    files.push(p);
                }
            }
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).ok()?;
        Some(Self { dir: dir.to_path_buf(), files, restored: false })
    }

    fn restore(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        if !self.restored {
            let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o755));
            for p in &self.files {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(0o644));
            }
            self.restored = true;
        }
    }
}

#[cfg(unix)]
impl Drop for DirModeGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

#[cfg(unix)]
fn create_fifo(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(cstr) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::mkfifo(cstr.as_ptr(), 0o600) == 0 }
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let mut u = Unstructured::new(data);
    let tpl = template();

    let iter_dir = tempfile::Builder::new()
        .prefix("s56-ro-")
        .tempdir_in(tpl._dir.path())
        .expect("iter tempdir");
    let store_dir = iter_dir.path().join("store");
    fs::create_dir_all(&store_dir).expect("create store dir");
    let db = store_dir.join("target.sqlite");

    // Sentinel file outside store_dir used as symlink target to prove zero clobber.
    let sentinel = iter_dir.path().join("sentinel.bin");
    let sentinel_bytes = b"F56_SENTINEL_MUST_NOT_CHANGE_0123456789";
    fs::write(&sentinel, sentinel_bytes).expect("write sentinel");
    let sentinel_sha = sha256_regular_file(&sentinel).expect("sentinel sha");

    // 1. Main DB state.
    let db_mode: u8 = u.int_in_range(0..=4).unwrap_or(0);
    let mut db_absent = db_mode == 0;
    let mut main_corrupted = false;
    match db_mode {
        0 => { /* absent */ }
        1 => {
            fs::write(&db, &tpl.template_bytes).expect("write clean template");
        }
        2 => {
            // Header byte flips
            let mut buf = tpl.template_bytes.clone();
            let flips = u.int_in_range(1..=4).unwrap_or(1);
            for _ in 0..flips {
                let idx = u.int_in_range(0..=99.min(buf.len() - 1)).unwrap_or(0);
                let mask = u.int_in_range(1..=255u8).unwrap_or(0xFF);
                buf[idx] ^= mask;
            }
            fs::write(&db, &buf).expect("write header-flipped db");
            main_corrupted = true;
        }
        3 => {
            // Truncated DB (0-byte file is intentionally treated as absent/DatabaseNotFound).
            let cut = u.int_in_range(0..=tpl.template_bytes.len().saturating_sub(1)).unwrap_or(0);
            fs::write(&db, &tpl.template_bytes[..cut]).expect("write truncated db");
            if cut == 0 {
                db_absent = true;
            } else {
                main_corrupted = true;
            }
        }
        _ => {
            // Clean + garbage tail
            let mut buf = tpl.template_bytes.clone();
            let tail: Vec<u8> = u.arbitrary().unwrap_or_default();
            let take = tail.len().min(512).max(1);
            if tail.is_empty() {
                buf.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
            } else {
                buf.extend_from_slice(&tail[..take]);
            }
            fs::write(&db, &buf).expect("write garbage-tail db");
        }
    }

    // 2. Sidecar mutations across all 5 sidecars.
    let suffixes = ["-wal", "-shm", "-journal", ".lock", ".rlock"];
    let mut has_nonempty_wal = false;
    let mut has_wal_ge_32 = false;
    let mut has_shm = false;
    let mut has_adversarial_sidecar = false;
    for suffix in suffixes {
        let p = sidecar(&db, suffix);
        let kind: u8 = u.int_in_range(0..=7).unwrap_or(0);
        match kind {
            0 => { /* absent */ }
            1 => {
                // 0-byte regular file
                let _ = fs::write(&p, b"");
                if suffix == "-shm" {
                    has_shm = true;
                }
            }
            2 => {
                // Random / corrupt bytes
                let bytes: Vec<u8> = u.arbitrary().unwrap_or_default();
                let payload = if bytes.is_empty() {
                    vec![0x37, 0x7f, 0x06, 0x82, 0x00, 0x01, 0x02, 0x03]
                } else {
                    bytes[..bytes.len().min(1024)].to_vec()
                };
                let _ = fs::write(&p, &payload);
                if suffix == "-wal" && !payload.is_empty() {
                    has_nonempty_wal = true;
                    if payload.len() >= 32 {
                        has_wal_ge_32 = true;
                    }
                }
                if suffix == "-shm" {
                    has_shm = true;
                }
            }
            3 => {
                // Stale or self PID / invalid UTF-8 (especially interesting for .lock)
                let content: &[u8] = match u.int_in_range(0..=2).unwrap_or(0) {
                    0 => b"99999999\n",
                    1 => b"\xff\xfe\xfd\x00invalid",
                    _ => b"1\n",
                };
                let _ = fs::write(&p, content);
                if suffix == "-wal" {
                    has_nonempty_wal = true;
                }
                if suffix == "-shm" {
                    has_shm = true;
                }
            }
            4 => {
                // Directory in sidecar path
                let _ = fs::create_dir(&p);
                has_adversarial_sidecar = true;
            }
            #[cfg(unix)]
            5 => {
                // Symlink to sentinel
                let _ = std::os::unix::fs::symlink(&sentinel, &p);
                has_adversarial_sidecar = true;
            }
            #[cfg(unix)]
            6 => {
                // Dangling symlink
                let _ = std::os::unix::fs::symlink(iter_dir.path().join("does-not-exist"), &p);
                has_adversarial_sidecar = true;
            }
            #[cfg(unix)]
            _ => {
                // Unix FIFO (must NEVER block or hang on open!)
                if create_fifo(&p) {
                    has_adversarial_sidecar = true;
                }
            }
            #[cfg(not(unix))]
            _ => {}
        }
    }

    // 3. Optional 0555 directory mode.
    #[cfg(unix)]
    let use_0555 = u.arbitrary().unwrap_or(false);
    #[cfg(not(unix))]
    let use_0555 = false;

    let hashes_before = [
        sha256_regular_file(&db),
        sha256_regular_file(&sidecar(&db, "-wal")),
        sha256_regular_file(&sidecar(&db, "-shm")),
    ];
    let rlock_existed_before = fs::symlink_metadata(sidecar(&db, ".rlock")).is_ok();
    let lock_existed_before = fs::symlink_metadata(sidecar(&db, ".lock")).is_ok();

    #[cfg(unix)]
    let mut mode_guard = if use_0555 { DirModeGuard::set_readonly(&store_dir) } else { None };

    // 4. Probe Engine::open_readonly.
    let ro_res = Engine::open_readonly(&db);
    match &ro_res {
        Ok(opened) => {
            assert!(!db_absent, "open_readonly succeeded on absent DB!");
            if use_0555 && cfg!(unix) {
                #[cfg(unix)]
                if mode_guard.is_some() {
                    if !rlock_existed_before {
                        // Without pre-existing .rlock in 0555 dir, open_readonly MUST enter
                        // immutable=1, which strictly refuses any non-empty -wal or present -shm.
                        assert!(
                            !has_nonempty_wal,
                            "0555 immutable fallback admitted DB with non-empty -wal!"
                        );
                        assert!(!has_shm, "0555 immutable fallback admitted DB with -shm present!");
                    } else {
                        // With pre-existing .rlock in 0555 dir, SQLite mode=ro may admit a DB
                        // with absent/short (<32-byte, zero-frame) -wal without entering
                        // immutable=1, but must never admit a >=32-byte -wal (and AC-024b below
                        // asserts [main, -wal, -shm] stay 100% byte-identical).
                        assert!(
                            !has_wal_ge_32,
                            "0555 open_readonly admitted DB with >=32-byte -wal!"
                        );
                    }
                }
            }
            let _ = opened.engine.read_list("doc", &[], 10, &fathomdb_engine::ReadView::default());
        }
        Err(err) => {
            if db_absent && !has_adversarial_sidecar {
                assert!(
                    matches!(err, EngineOpenError::DatabaseNotFound { .. }),
                    "absent DB must return DatabaseNotFound, got {err:?}"
                );
            }
            if main_corrupted && !db_absent {
                assert!(
                    !matches!(err, EngineOpenError::DatabaseNotFound { .. }),
                    "corrupted DB must never be misreported as DatabaseNotFound"
                );
            }
        }
    }
    if let Ok(opened) = ro_res {
        let _ = opened.engine.close();
    }

    // AC-024b byte-identity check after open_readonly:
    // - Under 0555 RO dir, ALL of [main, -wal, -shm] must remain 100% byte-identical.
    // - Under writable dir, SQLite WAL-mode mode=ro may map/initialize `-shm` or touch
    //   a 0-byte `-wal`, so `main` and any pre-existing `-wal` must stay 100% byte-identical,
    //   and an absent `-wal` must never gain non-empty frames.
    let hashes_after_ro = [
        sha256_regular_file(&db),
        sha256_regular_file(&sidecar(&db, "-wal")),
        sha256_regular_file(&sidecar(&db, "-shm")),
    ];
    let empty_sha: [u8; 32] = Sha256::digest(b"").into();
    assert_eq!(hashes_after_ro[0], hashes_before[0], "open_readonly mutated main DB bytes!");
    if hashes_before[1].is_some() {
        assert_eq!(
            hashes_after_ro[1], hashes_before[1],
            "open_readonly mutated pre-existing -wal bytes!"
        );
    } else if let Some(h) = hashes_after_ro[1] {
        assert_eq!(h, empty_sha, "open_readonly wrote non-empty bytes to absent -wal!");
    }
    #[cfg(unix)]
    if mode_guard.is_some() {
        assert_eq!(
            hashes_after_ro, hashes_before,
            "0555 open_readonly mutated [main, -wal, -shm] bytes!"
        );
    }
    assert_eq!(
        sha256_regular_file(&sentinel),
        Some(sentinel_sha),
        "open_readonly clobbered symlink sentinel target!"
    );
    if db_absent && !has_adversarial_sidecar {
        if !rlock_existed_before {
            assert!(!sidecar(&db, ".rlock").exists(), "open_readonly on absent DB created .rlock!");
        }
        if !lock_existed_before {
            assert!(!sidecar(&db, ".lock").exists(), "open_readonly on absent DB created .lock!");
        }
    }

    // 5. Probe read_migration_history (read-only).
    let _ = read_migration_history(&db);
    let hashes_after_hist = [
        sha256_regular_file(&db),
        sha256_regular_file(&sidecar(&db, "-wal")),
        sha256_regular_file(&sidecar(&db, "-shm")),
    ];
    assert_eq!(
        hashes_after_hist[0], hashes_before[0],
        "read_migration_history mutated main DB bytes!"
    );
    if hashes_before[1].is_some() {
        assert_eq!(
            hashes_after_hist[1], hashes_before[1],
            "read_migration_history mutated pre-existing -wal bytes!"
        );
    } else if let Some(h) = hashes_after_hist[1] {
        assert_eq!(h, empty_sha, "read_migration_history wrote non-empty bytes to absent -wal!");
    }
    #[cfg(unix)]
    if mode_guard.is_some() {
        assert_eq!(
            hashes_after_hist, hashes_before,
            "0555 read_migration_history mutated [main, -wal, -shm] bytes!"
        );
    }

    // 6. Probe open_with_choice / open_exclusive (on mode selector byte).
    // Restore 0755 before cleanup or if exercising writable open on non-0555.
    let probe_writable = u.arbitrary().unwrap_or(false);
    if probe_writable {
        let res = if u.arbitrary().unwrap_or(true) {
            Engine::open_with_choice(&db, EmbedderChoice::None)
        } else {
            open_exclusive(&db)
        };
        match res {
            Ok(opened) => {
                let _ = opened.engine.close();
            }
            Err(_) => {
                // Refused writable open must never clobber symlink sentinel.
                assert_eq!(
                    sha256_regular_file(&sentinel),
                    Some(sentinel_sha),
                    "refused writable open clobbered symlink sentinel target!"
                );
            }
        }
    }

    #[cfg(unix)]
    if let Some(mut g) = mode_guard.take() {
        g.restore();
    }
});
