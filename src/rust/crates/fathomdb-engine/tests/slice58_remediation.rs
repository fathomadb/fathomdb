//! FathomDB 0.8.38 Slice 58 (`PRE-QUAL-REVIEW-REMEDIATION`) deterministic
//! real-DB, real-OS-lock, and multi-process regression suite.
//!
//! Covers:
//! - `P1-1`: Same-process writer admission never drops sibling same-process RO POSIX WAL locks.
//! - `P1-2`: `immutable=1` RO-dir fallback retains shared `.lock` (and `.rlock`) across `chmod 0555 -> 0755`,
//!   while preserving lockfile-free `0555` admission (`ADR-0.8.38 #108` §1.6).
//! - `P1-3`: Crate-wide deletion of destructive `ShmSnapshot` so active external SQLite / Litestream
//!   readers never see `-shm` truncation, unlink, or inode replacement.
//! - `P2-01`: Long-lived `open_readonly` reads newly-committed external dependency closure proofs.
//! - `P2-02`: Live `open_readonly` doctor helpers (`trace_source_ref`, `dump_row_counts`, `dump_schema`,
//!   `dump_profile`, `read_migration_history`) pin a single consistent SQLite read snapshot.
//! - `P2-05`: `ExternalLitestream` zero-sidecar policy preflight preserves `DatabaseLocked` precedence.
//! - `P2-07`: `safe_export` writes companion `<out>.sha256` with case-insensitive collision protection
//!   and atomic zero-leftover rollback.
//! - `EXT-P2-01`: End-to-end dense-only `search` matches typed `Int`/`Float`/`Bool` canonical-text attributes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    compact_offline, export_logical_archive_v2, inspect_data_plane_integrity, plan_migration_chain,
    read_migration_history, verify_export_file, ActuationBatchV1, ActuationOperationV1,
    ArtifactRevisionId, CanonicalHash, ClosureLookupV1, DataPlaneIntegrityCheckV1,
    DataPlaneIntegrityRequestV1, EmbedderChoice, Engine, EngineConfig, EngineConfigurationError,
    EngineError, EngineOpenError, InitialState, LogicalExportV2Options, PhysicalErasurePolicy,
    PreparedWrite, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyEntityClass,
    PropertyValue, ProvenancedNodeV1, ReadView, SearchFilter, SourceDependencyRegistrationV1,
    SourceId, SourceLocator, SourceRevisionId, SourceVersionId, TestEmbedderChoice,
    WalReplicationMode, WriteProvenanceV1,
};
use rusqlite::Connection;
use tempfile::TempDir;

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut s = db.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn node_write(logical_id: &str, body: &str, source: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "note".to_string(),
        body: body.to_string(),
        source_id: SourceId::new(source).unwrap(),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn seed_db(db: &Path, count: usize) {
    let opened = Engine::open_with_choice(db, EmbedderChoice::None).expect("open seed db");
    let batch: Vec<_> = (0..count)
        .map(|i| node_write(&format!("seed-{i}"), &format!("seed body {i}"), "s58-seed"))
        .collect();
    if !batch.is_empty() {
        opened.engine.write(&batch).expect("write seed batch");
    }
    opened.engine.close().expect("close seed db");
}

#[cfg(unix)]
struct RestoreDirMode {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl Drop for RestoreDirMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

#[cfg(unix)]
fn spawn_child_helper(test_fn: &str, db: &Path) -> Child {
    Command::new(std::env::current_exe().expect("current_exe"))
        .arg("--exact")
        .arg(test_fn)
        .arg("--ignored")
        .arg("--nocapture")
        .env("FATHOMDB_S58_CHILD_DB", db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn child helper")
}

#[cfg(unix)]
fn read_marker_line(reader: &mut BufReader<std::process::ChildStdout>, prefix: &str) -> String {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read child stdout");
        assert!(n > 0, "child exited before emitting marker {prefix}");
        let trimmed = line.trim();
        if trimmed.starts_with(prefix) {
            return trimmed.to_string();
        }
    }
}

// ---------------------------------------------------------------------------
// Child helpers (invoked with `--exact <name> --ignored --nocapture`)
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
#[ignore]
fn _s58_child_try_wal_truncate() {
    let db = PathBuf::from(std::env::var_os("FATHOMDB_S58_CHILD_DB").expect("child db env"));
    let conn = Connection::open(&db).expect("child open raw sqlite");
    conn.busy_timeout(Duration::from_millis(50)).unwrap();
    conn.execute(
        "UPDATE canonical_nodes SET body = 'external child write' WHERE write_cursor = 1",
        [],
    )
    .expect("child raw update");
    let (busy, log, ckpt): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("child wal_checkpoint(TRUNCATE)");
    println!("CKPT_RESULT:{busy}:{log}:{ckpt}");
    std::io::stdout().flush().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore]
fn _s58_child_try_exclusive_main_lock() {
    let db = PathBuf::from(std::env::var_os("FATHOMDB_S58_CHILD_DB").expect("child db env"));
    let conn = Connection::open(&db).expect("child open raw sqlite");
    conn.busy_timeout(Duration::ZERO).unwrap();
    match conn.execute_batch("BEGIN EXCLUSIVE;") {
        Ok(()) => {
            let _ = conn.execute_batch("ROLLBACK;");
            println!("MAIN_LOCK:ACQUIRED");
        }
        Err(_) => println!("MAIN_LOCK:BUSY"),
    }
    std::io::stdout().flush().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore]
fn _s58_child_try_open_writer_expect_locked() {
    let db = PathBuf::from(std::env::var_os("FATHOMDB_S58_CHILD_DB").expect("child db env"));
    let res = Engine::open_with_choice(&db, EmbedderChoice::None);
    match res {
        Err(EngineOpenError::DatabaseLocked { .. }) => {
            println!("OPEN_RESULT:LOCKED");
        }
        Ok(opened) => {
            let _ = opened.engine.close();
            println!("OPEN_RESULT:OK");
        }
        Err(other) => {
            println!("OPEN_RESULT:OTHER:{other}");
        }
    }
    std::io::stdout().flush().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore]
fn _s58_child_try_compact_offline() {
    let db = PathBuf::from(std::env::var_os("FATHOMDB_S58_CHILD_DB").expect("child db env"));
    match compact_offline(&db, 16) {
        Err(EngineOpenError::DatabaseLocked { .. }) => println!("COMPACT_RESULT:LOCKED"),
        Ok(_) => println!("COMPACT_RESULT:OK"),
        Err(other) => println!("COMPACT_RESULT:OTHER:{other}"),
    }
    std::io::stdout().flush().unwrap();
}

#[cfg(unix)]
#[test]
#[ignore]
fn _s58_child_external_sqlite_reader() {
    let db = PathBuf::from(std::env::var_os("FATHOMDB_S58_CHILD_DB").expect("child db env"));
    let conn = Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("external sqlite reader open");
    conn.execute_batch("BEGIN DEFERRED;").expect("begin deferred");
    let initial: i64 =
        conn.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).expect("initial");

    // Continuous background external SQLite WAL reader over mmap'd `-shm` so any
    // destructive `-shm` truncation (`set_len(0)`) triggers SIGBUS / SQLite error.
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let db_bg = db.clone();
    let bg = std::thread::spawn(move || -> u64 {
        let bg_conn = Connection::open_with_flags(
            &db_bg,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .expect("bg external sqlite reader open");
        let mut reads = 0u64;
        while !stop_bg.load(Ordering::Relaxed) {
            let cnt: i64 = bg_conn
                .query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0))
                .expect("bg external sqlite reader query");
            assert_eq!(cnt, 5);
            reads += 1;
            std::thread::yield_now();
        }
        reads
    });

    println!("EXT_READY:{initial}");
    std::io::stdout().flush().unwrap();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let cmd = match line {
            Ok(s) => s,
            Err(_) => break,
        };
        if cmd.trim() == "STOP" {
            break;
        }
        let cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0))
            .expect("external sqlite reader query");
        println!("EXT_COUNT:{cnt}");
        std::io::stdout().flush().unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    let bg_reads = bg.join().expect("bg external reader panicked");
    assert!(bg_reads > 0, "bg external reader must execute live mmap reads");
    let _ = conn.execute_batch("COMMIT;");
}

#[cfg(unix)]
#[test]
#[ignore]
fn _s58_child_hold_exclusive_rlock() {
    let db = PathBuf::from(std::env::var_os("FATHOMDB_S58_CHILD_DB").expect("child db env"));
    let rlock_path = sidecar(&db, ".rlock");
    let file =
        fs::OpenOptions::new().read(true).write(true).open(&rlock_path).expect("child open .rlock");
    file.try_lock().expect("child acquire exclusive .rlock");
    println!("RLOCK_HELD");
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    drop(file);
}

// ---------------------------------------------------------------------------
// P1-1: Same-process writer admission must never drop sibling POSIX WAL locks
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn s58_p1_1_same_process_writer_admission_preserves_sibling_ro_posix_wal_locks() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p1_1_posix_lock.sqlite");
    seed_db(&db, 4);

    // Case 1: Same-process SQLite WAL reader holding `-shm` POSIX `fcntl` read-mark lock
    // (with NO FathomDB `open_readonly` holding `.rlock`, so previously `allow_shm_snapshot`
    // was true and `ShmSnapshot::capture` opened+closed `<db>-shm`, dropping the process's
    // POSIX `fcntl` WAL locks on `<db>-shm`!).
    let raw_writer = Connection::open(&db).expect("open raw writer");
    raw_writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    raw_writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();

    let same_proc_pin = Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open same-process sqlite WAL reader");
    same_proc_pin.execute_batch("BEGIN DEFERRED;").unwrap();
    let pinned_count: i64 =
        same_proc_pin.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    assert_eq!(pinned_count, 4);

    // Commit a new frame into `-wal` while `same_proc_pin` holds its earlier WAL read mark,
    // then close `raw_writer` so `-wal` and `-shm` remain active on disk.
    raw_writer
        .execute(
            "UPDATE canonical_nodes SET body = 'uncheckpointed wal frame' WHERE write_cursor = 1",
            [],
        )
        .unwrap();
    drop(raw_writer);
    assert!(
        fs::metadata(sidecar(&db, "-wal")).unwrap().len() >= 32,
        "precondition: non-empty -wal required"
    );
    assert!(sidecar(&db, "-shm").exists(), "precondition: -shm must exist");

    // Attempt a same-process writer `Engine::open` that fails policy admission AFTER running
    // header/schema probing. Before P1-1/P1-3 fix, raw `File::open` on `<db>` / `<db>-shm`
    // dropped ALL process-wide POSIX `fcntl` locks on those inodes!
    let ls_cfg = EngineConfig {
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        ..EngineConfig::default()
    };
    let err = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, ls_cfg.clone())
        .expect_err("ExternalLitestream on Autonomous store must fail admission");
    assert!(
        matches!(
            err,
            EngineOpenError::EngineConfiguration(
                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
            )
        ),
        "unexpected admission error: {err:?}"
    );

    // Spawn repeated external child writers executing `UPDATE` + `PRAGMA wal_checkpoint(TRUNCATE)`.
    // Because our same-process POSIX WAL read lock MUST still be held on `-shm`, every child's
    // `wal_checkpoint(TRUNCATE)` MUST observe `busy != 0` (blocked by our held read mark)!
    for round in 0..3 {
        let mut child = spawn_child_helper("_s58_child_try_wal_truncate", &db);
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let line = read_marker_line(&mut stdout, "CKPT_RESULT:");
        let status = child.wait().unwrap();
        assert!(status.success(), "child writer failed in round {round}");
        let parts: Vec<&str> = line.trim_start_matches("CKPT_RESULT:").split(':').collect();
        let busy: i64 = parts[0].parse().unwrap();
        assert_ne!(
            busy, 0,
            "P1-1 VIOLATION (round {round}): external wal_checkpoint(TRUNCATE) succeeded with busy=0 — same-process writer admission dropped sibling POSIX fcntl WAL lock! ({line})"
        );
        // Same-process pinned snapshot must still see exact pre-write body with zero errors.
        let pinned_body: String = same_proc_pin
            .query_row("SELECT body FROM canonical_nodes WHERE write_cursor = 1", [], |r| r.get(0))
            .expect("pinned snapshot read after child checkpoint attempt");
        assert_eq!(pinned_body, "seed body 0", "pinned WAL snapshot must remain coherent");
    }

    // Case 2: Also verify with a live same-process `Engine::open_readonly` holding `.rlock`
    // (which takes the `read_sqlite_header_user_version` path on `<db>`) that a sibling
    // same-process POSIX `fcntl` lock on `<db>` itself is NEVER dropped!
    let ro_engine = Engine::open_readonly(&db).expect("open same-process RO engine").engine;
    let err2 = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, ls_cfg)
        .expect_err("ExternalLitestream on Autonomous store must fail admission under RO reader");
    assert!(matches!(
        err2,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    let rows = ro_engine.read_list("note", &[], 20, &ReadView::default()).unwrap();
    assert_eq!(rows.len(), 4);

    let _ = same_proc_pin.execute_batch("COMMIT;");
    drop(same_proc_pin);
    ro_engine.close().expect("close ro_engine");

    // Case 3: Verify directly on `<db>` inode that `read_sqlite_header_user_version` does NOT
    // drop a same-process POSIX `fcntl` SHARED lock on `<db>` (rollback journal mode where
    // SQLite holds POSIX `fcntl` SHARED locks on `<db>` bytes 0x40000002..).
    let db_del = dir.path().join("p1_1_main_inode_lock.sqlite");
    seed_db(&db_del, 2);
    {
        let c = Connection::open(&db_del).unwrap();
        c.pragma_update(None, "journal_mode", "DELETE").unwrap();
    }
    // Create a dummy 1-byte `-wal`? No: keep `journal_mode=DELETE` with an active same-process
    // `BEGIN DEFERRED` read transaction holding SQLite's POSIX `fcntl` SHARED lock on `<db_del>`.
    // Also place a 32-byte dummy `-wal`? No, just open a same-process `Engine::open_readonly`
    // AND a `BEGIN DEFERRED` reader on `<db_del>` with `wal_autocheckpoint=0`:
    // First hold a real POSIX `fcntl(F_SETLK, F_RDLCK)` on `<db_del>` via a `rusqlite` `BEGIN DEFERRED`
    // reader in `journal_mode=DELETE` AND create a valid WAL-header `-wal`? Wait: in `DELETE` mode,
    // `has_no_shm_and_empty_wal` is true, so `Engine::open` uses `immutable=1`. To specifically
    // exercise `read_sqlite_header_user_version` on `<db>` inode, create a `-shm` file alongside
    // `<db_del>` (so `!has_no_shm_and_empty_wal(&db_del)` is true while `same_proc_del` holds a
    // real POSIX `fcntl` `SHARED` lock on `<db_del>`!).
    let same_proc_del = Connection::open_with_flags(
        &db_del,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    same_proc_del.execute_batch("BEGIN DEFERRED;").unwrap();
    let _: i64 =
        same_proc_del.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    // Touch a 0-byte `-shm` sidecar so `!has_no_shm_and_empty_wal(&db_del)` forces the
    // `read_sqlite_header_user_version(&db_del)` path under an active `open_readonly`!
    fs::write(sidecar(&db_del, "-shm"), b"").unwrap();
    let ro_del = Engine::open_readonly(&db_del).expect("ro_del").engine;
    let ls_cfg2 = EngineConfig {
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        ..EngineConfig::default()
    };
    let _ = Engine::open_with_choice_and_config(&db_del, EmbedderChoice::None, ls_cfg2);
    // Ask an external child to attempt `BEGIN EXCLUSIVE` on `<db_del>`: MUST fail `SQLITE_BUSY`
    // because `same_proc_del`'s POSIX `fcntl` SHARED lock on `<db_del>` MUST still be held!
    let mut child_ex = spawn_child_helper("_s58_child_try_exclusive_main_lock", &db_del);
    let mut out_ex = BufReader::new(child_ex.stdout.take().unwrap());
    let line_ex = read_marker_line(&mut out_ex, "MAIN_LOCK:");
    assert!(child_ex.wait().unwrap().success());
    assert_eq!(
        line_ex, "MAIN_LOCK:BUSY",
        "P1-1 VIOLATION: read_sqlite_header_user_version dropped sibling same-process POSIX fcntl SHARED lock on <db>!"
    );
    let _ = same_proc_del.execute_batch("COMMIT;");
    drop(same_proc_del);
    ro_del.close().unwrap();
}

// ---------------------------------------------------------------------------
// P1-2: `immutable=1` RO-dir fallback must retain shared `.lock` (+ `.rlock`)
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn s58_p1_2_immutable_ro_dir_holds_shared_lock_across_chmod_0555_to_0755() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }

    // (a) Real 0.8.38 layout: BOTH `<db>.lock` AND `<db>.rlock` exist in `0555` dir.
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("store_both_locks");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("main.sqlite");
        seed_db(&db, 2);
        // Cleanly closed 0.8.38 store has `.lock` and `.rlock`, absent `-shm` and `-wal`.
        assert!(sidecar(&db, ".lock").exists(), "precondition: .lock must exist");
        assert!(sidecar(&db, ".rlock").exists(), "precondition: .rlock must exist");
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, "-wal"));

        let _restore = RestoreDirMode { path: ro_dir.clone(), mode: 0o755 };
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let ro1 = Engine::open_readonly(&db).expect("0555 immutable=1 open_readonly (1)").engine;
        // Concurrent second open_readonly MUST succeed (LOCK_SH + LOCK_SH).
        let ro2 = Engine::open_readonly(&db).expect("0555 immutable=1 open_readonly (2)").engine;
        assert_eq!(ro1.read_list("note", &[], 10, &ReadView::default()).unwrap().len(), 2);
        assert_eq!(ro2.read_list("note", &[], 10, &ReadView::default()).unwrap().len(), 2);

        // Now chmod back to 0755 while `ro1` and `ro2` remain open in `immutable=1` mode!
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();

        // External writer MUST fail closed with `DatabaseLocked`!
        let mut child_w = spawn_child_helper("_s58_child_try_open_writer_expect_locked", &db);
        let mut out_w = BufReader::new(child_w.stdout.take().unwrap());
        let res_w = read_marker_line(&mut out_w, "OPEN_RESULT:");
        assert!(child_w.wait().unwrap().success());
        assert_eq!(
            res_w, "OPEN_RESULT:LOCKED",
            "P1-2: external writer must fail with DatabaseLocked while immutable=1 reader holds .lock+.rlock"
        );

        // External offline maintenance MUST ALSO fail closed with `DatabaseLocked`!
        let mut child_c = spawn_child_helper("_s58_child_try_compact_offline", &db);
        let mut out_c = BufReader::new(child_c.stdout.take().unwrap());
        let res_c = read_marker_line(&mut out_c, "COMPACT_RESULT:");
        assert!(child_c.wait().unwrap().success());
        assert_eq!(
            res_c, "COMPACT_RESULT:LOCKED",
            "P1-2: offline compact must fail with DatabaseLocked while immutable=1 reader is open"
        );

        // Closing ro1 alone still keeps ro2's shared locks held.
        ro1.close().unwrap();
        let mut child_w2 = spawn_child_helper("_s58_child_try_open_writer_expect_locked", &db);
        let mut out_w2 = BufReader::new(child_w2.stdout.take().unwrap());
        let res_w2 = read_marker_line(&mut out_w2, "OPEN_RESULT:");
        assert!(child_w2.wait().unwrap().success());
        assert_eq!(res_w2, "OPEN_RESULT:LOCKED");

        // Closing ro2 releases the final shared locks -> external writer succeeds!
        ro2.close().unwrap();
        let mut child_w3 = spawn_child_helper("_s58_child_try_open_writer_expect_locked", &db);
        let mut out_w3 = BufReader::new(child_w3.stdout.take().unwrap());
        let res_w3 = read_marker_line(&mut out_w3, "OPEN_RESULT:");
        assert!(child_w3.wait().unwrap().success());
        assert_eq!(res_w3, "OPEN_RESULT:OK");
    }

    // (b) `.lock`-only `0555` dir (`.rlock` absent): still holds shared `.lock` across `0555 -> 0755`.
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("store_lock_only");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("main.sqlite");
        seed_db(&db, 1);
        let _ = fs::remove_file(sidecar(&db, ".rlock"));
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, "-wal"));
        assert!(sidecar(&db, ".lock").exists());
        assert!(!sidecar(&db, ".rlock").exists());

        let _restore = RestoreDirMode { path: ro_dir.clone(), mode: 0o755 };
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let ro = Engine::open_readonly(&db).expect("0555 .lock-only immutable=1").engine;
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();

        let mut child_w = spawn_child_helper("_s58_child_try_open_writer_expect_locked", &db);
        let mut out_w = BufReader::new(child_w.stdout.take().unwrap());
        let res_w = read_marker_line(&mut out_w, "OPEN_RESULT:");
        assert!(child_w.wait().unwrap().success());
        assert_eq!(res_w, "OPEN_RESULT:LOCKED");
        ro.close().unwrap();
    }

    // (c) Lockfile-free `0555` exported snapshot (neither `.lock` nor `.rlock`): admitted cleanly!
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("store_lockfree");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("snapshot.sqlite");
        seed_db(&db, 3);
        let _ = fs::remove_file(sidecar(&db, ".lock"));
        let _ = fs::remove_file(sidecar(&db, ".rlock"));
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, "-wal"));

        let _restore = RestoreDirMode { path: ro_dir.clone(), mode: 0o755 };
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let ro =
            Engine::open_readonly(&db).expect("lockfile-free 0555 immutable=1 admission").engine;
        assert_eq!(ro.read_list("note", &[], 10, &ReadView::default()).unwrap().len(), 3);
        let (uv, _hist) =
            read_migration_history(&db).expect("lockfile-free 0555 migration history");
        assert_eq!(uv, 41);
        ro.close().unwrap();
    }
}

// ---------------------------------------------------------------------------
// P1-3: Zero `-shm` truncation/unlink under active external SQLite reader
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn s58_p1_3_zero_shm_destruction_under_active_external_sqlite_reader() {
    use std::os::unix::fs::MetadataExt;

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p1_3_litestream_reader.sqlite");
    let bak_dir = dir.path().join("backups");
    fs::create_dir_all(&bak_dir).unwrap();
    seed_db(&db, 5);

    // Create a non-empty `-wal` + `-shm` while a raw writer commits a frame.
    let mut ext_reader = spawn_child_helper("_s58_child_external_sqlite_reader", &db);
    let mut ext_out = BufReader::new(ext_reader.stdout.take().unwrap());
    let mut ext_in = ext_reader.stdin.take().unwrap();
    let ready = read_marker_line(&mut ext_out, "EXT_READY:");
    assert_eq!(ready, "EXT_READY:5");

    {
        let raw_w = Connection::open(&db).expect("raw writer");
        raw_w.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        raw_w
            .execute(
                "UPDATE canonical_nodes SET body = 'live wal row for external reader' WHERE write_cursor = 1",
                [],
            )
            .unwrap();
    }

    let shm_path = sidecar(&db, "-shm");
    let shm_before = fs::symlink_metadata(&shm_path).expect("-shm must exist");
    let expected_dev_ino = (shm_before.dev(), shm_before.ino());
    let initial_len = shm_before.len();
    assert!(initial_len >= 32_768);

    let mut verify_ext_and_shm = |label: &str| {
        let meta = fs::symlink_metadata(&shm_path)
            .unwrap_or_else(|e| panic!("P1-3 ({label}): -shm vanished! ({e})"));
        assert_eq!(
            (meta.dev(), meta.ino()),
            expected_dev_ino,
            "P1-3 ({label}): -shm inode was unlinked/replaced under active external reader!"
        );
        assert!(
            meta.len() >= initial_len,
            "P1-3 ({label}): -shm was truncated from {initial_len} to {} under active external reader!",
            meta.len()
        );
        writeln!(ext_in, "PING").unwrap();
        ext_in.flush().unwrap();
        let resp = read_marker_line(&mut ext_out, "EXT_COUNT:");
        assert_eq!(resp, "EXT_COUNT:5", "P1-3 ({label}): external SQLite reader failed or drifted");
    };

    // 1. Successful `open_readonly`
    let ro = Engine::open_readonly(&db).expect("open_readonly").engine;
    ro.close().unwrap();
    verify_ext_and_shm("open_readonly");

    // 2. Successful `open`
    let rw = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open rw").engine;
    rw.close().unwrap();
    verify_ext_and_shm("open");

    // 3. Successful `open(..., migrate: true)` on Schema 41 (`already_current`)
    let mig = Engine::open_with_choice_config_create_and_migrate(
        &db,
        EmbedderChoice::None,
        EngineConfig::default(),
        true,
        true,
        Some(bak_dir),
    )
    .expect("open migrate=true on Schema 41")
    .engine;
    mig.close().unwrap();
    verify_ext_and_shm("open_migrate_true_already_current");

    // 4. `plan_migration_chain`
    let plan = plan_migration_chain(&db).expect("plan_migration_chain");
    assert!(plan.already_current);
    verify_ext_and_shm("plan_migration_chain");

    // 5. `inspect_data_plane_integrity` (unbounded, dirty WAL)
    let mut dpi_req = DataPlaneIntegrityRequestV1::new(
        vec![DataPlaneIntegrityCheckV1::ProjectionGeneration],
        100,
        10,
    )
    .unwrap();
    dpi_req.unbounded = true;
    let _dpi = inspect_data_plane_integrity(&db, dpi_req).expect("inspect_data_plane_integrity");
    verify_ext_and_shm("inspect_data_plane_integrity");

    // 6. `export_logical_archive_v2` (dirty WAL with active external SQLite reader)
    let export_dir = dir.path().join("logical_v2_out");
    let _exp = export_logical_archive_v2(&db, &export_dir, LogicalExportV2Options::default())
        .expect("export_logical_archive_v2");
    verify_ext_and_shm("export_logical_archive_v2");

    // 7. Rejected `ExternalLitestream` on `Autonomous` store
    let ls_cfg = EngineConfig {
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        ..EngineConfig::default()
    };
    assert!(Engine::open_with_choice_and_config(&db, EmbedderChoice::None, ls_cfg).is_err());
    verify_ext_and_shm("rejected_external_litestream");

    // 7. Rejected policy mismatch (`ExplicitMaintenance` on `Autonomous` store)
    let mismatch_cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        ..EngineConfig::default()
    };
    assert!(Engine::open_with_choice_and_config(&db, EmbedderChoice::None, mismatch_cfg).is_err());
    verify_ext_and_shm("rejected_policy_mismatch");

    let _ = writeln!(ext_in, "STOP");
    let _ = ext_in.flush();
    assert!(ext_reader.wait().unwrap().success());
}

// ---------------------------------------------------------------------------
// P2-01: Long-lived `open_readonly` reads new external dependency closure proof
// ---------------------------------------------------------------------------

#[test]
fn s58_p2_01_long_lived_ro_reads_new_external_dependency_closure_proof() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p2_01_dep_closure.sqlite");
    seed_db(&db, 2);

    // Open long-lived `open_readonly` BEFORE any dependency closure exists (its cached
    // `self.next_cursor` is pinned to the initial small cursor!).
    let ro = Engine::open_readonly(&db).expect("open long-lived RO").engine;

    // Open writer, register a source + derived artifact + dependency, then supersede via actuate
    // so a dependency closure proof is committed with `proof_write_boundary > ro.next_cursor`.
    let rw = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open writer").engine;
    let sha256_hex = |bytes: &[u8]| -> String {
        use sha2::Digest as _;
        let mut h = sha2::Sha256::new();
        h.update(bytes);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    };
    let src_id = SourceId::new("p2-01-src").unwrap();
    let v1_body = "version one source text for dependency closure";
    let v1_hash = CanonicalHash::sha256(sha256_hex(v1_body.as_bytes())).unwrap();
    let sv1 = SourceVersionId::new("sv-p2-01-v1").unwrap();
    let sr1_art = ArtifactRevisionId::new("sr-p2-01-v1").unwrap();
    let sr1 = SourceRevisionId::new("sr-p2-01-v1").unwrap();
    let k1 = ArtifactRevisionId::new("art-p2-01-v1").unwrap();

    let _r1 = rw
        .actuate(
            ActuationBatchV1::new(
                "op-p2-01-seed",
                vec![
                    ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                        kind: "source_doc".to_string(),
                        body: v1_body.to_string(),
                        source_id: src_id.clone(),
                        logical_id: Some("src-doc-p2-01".to_string()),
                        state: InitialState::Active,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: None,
                        provenance: WriteProvenanceV1::canonical(sr1_art, sv1.clone()),
                    }),
                    ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                        kind: "derived_chunk".to_string(),
                        body: "derived chunk v1".to_string(),
                        source_id: src_id.clone(),
                        logical_id: Some("chunk-p2-01-v1".to_string()),
                        state: InitialState::Active,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: None,
                        provenance: WriteProvenanceV1::derived(
                            k1.clone(),
                            sv1.clone(),
                            sr1.clone(),
                            SourceLocator::utf8_bytes(0, v1_body.len() as u64),
                            v1_hash,
                        ),
                    }),
                    ActuationOperationV1::RegisterSourceDependency(
                        SourceDependencyRegistrationV1::new(
                            "dep-p2-01-v1",
                            sr1.as_str(),
                            k1.as_str(),
                        )
                        .unwrap(),
                    ),
                ],
            )
            .unwrap(),
        )
        .expect("actuate seed");

    // Supersede the source revision to mint a dependency closure proof with higher boundary!
    let v2_body = "version two source text replacing v1";
    let sv2 = SourceVersionId::new("sv-p2-01-v2").unwrap();
    let sr2_art = ArtifactRevisionId::new("sr-p2-01-v2").unwrap();
    let r2 = rw
        .actuate(
            ActuationBatchV1::new(
                "op-p2-01-supersede",
                vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "source_doc".to_string(),
                    body: v2_body.to_string(),
                    source_id: src_id,
                    logical_id: Some("src-doc-p2-01".to_string()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(sr2_art, sv2),
                })],
            )
            .unwrap(),
        )
        .expect("actuate supersede");
    rw.drain(5_000).expect("drain closure proof");
    assert!(!r2.closure_operation_ids.is_empty(), "supersede must mint a closure_operation_id");

    let closure_id = r2.closure_operation_ids[0].as_str().to_string();
    let lookup = ClosureLookupV1::new(&closure_id).unwrap();

    // Long-lived RO handle MUST read `Ok(Some(status))`, NEVER `Err(EngineError::Storage)`!
    let status = ro
        .read_dependency_closure(lookup)
        .expect("P2-01: long-lived open_readonly must read external closure proof without Storage error")
        .expect("closure row must exist");
    assert_eq!(status.closure_operation_id.as_str(), closure_id);

    rw.close().unwrap();
    ro.close().unwrap();
}

// ---------------------------------------------------------------------------
// P2-02: Live `open_readonly` doctor helpers pin one consistent read snapshot
// ---------------------------------------------------------------------------

#[test]
fn s58_p2_02_live_ro_doctor_helpers_pin_single_read_snapshot() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p2_02_doctor_snapshot.sqlite");
    let rw = Arc::new(Engine::open_with_choice(&db, EmbedderChoice::None).expect("open rw").engine);
    // Seed anchor node so edges have a valid target.
    rw.write(&[node_write("anchor", "anchor node", "anchor-src")]).unwrap();
    let ro = Engine::open_readonly(&db).expect("open ro").engine;

    let stop = Arc::new(AtomicBool::new(false));
    let stop_w = Arc::clone(&stop);
    let rw_w = Arc::clone(&rw);
    let writer_thread = std::thread::spawn(move || {
        let mut i = 0u64;
        while !stop_w.load(Ordering::Relaxed) && i < 150 {
            let lid = format!("pair-node-{i}");
            let src = SourceId::new("pair-src").unwrap();
            rw_w.write(&[
                PreparedWrite::Node {
                    kind: "pair_kind".to_string(),
                    body: format!("pair body {i}"),
                    source_id: src.clone(),
                    logical_id: Some(lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Edge {
                    from: lid,
                    to: "anchor".to_string(),
                    kind: "links".to_string(),
                    body: None,
                    source_id: src,
                    logical_id: None,
                    t_valid: None,
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                },
            ])
            .expect("atomic node+edge pair write");
            i += 1;
        }
    });

    for _ in 0..80 {
        let trace = ro.trace_source_ref("pair-src").expect("trace_source_ref");
        let n_nodes = trace.events.iter().filter(|e| e.table == "canonical_nodes").count();
        let n_edges = trace.events.iter().filter(|e| e.table == "canonical_edges").count();
        assert_eq!(
            n_nodes, n_edges,
            "P2-02: trace_source_ref saw torn snapshot (nodes={n_nodes} != edges={n_edges})"
        );

        let counts = ro.dump_row_counts().expect("dump_row_counts");
        let total_nodes = counts.counts.iter().find(|c| c.name == "canonical_nodes").unwrap().rows;
        let total_edges = counts.counts.iter().find(|c| c.name == "canonical_edges").unwrap().rows;
        // 1 anchor node + K paired nodes vs K paired edges => total_nodes == total_edges + 1.
        assert_eq!(
            total_nodes,
            total_edges + 1,
            "P2-02: dump_row_counts saw torn snapshot (nodes={total_nodes}, edges={total_edges})"
        );

        let _schema = ro.dump_schema().expect("dump_schema");
        let _profile = ro.dump_profile().expect("dump_profile");
        let (uv, _hist) = read_migration_history(&db).expect("read_migration_history");
        assert_eq!(uv, 41);
    }

    stop.store(true, Ordering::Relaxed);
    writer_thread.join().unwrap();
    ro.close().unwrap();
    rw.close().unwrap();
}

// ---------------------------------------------------------------------------
// P2-05: ExternalLitestream zero-sidecar preflight + DatabaseLocked precedence
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn s58_p2_05_external_litestream_zero_sidecar_preflight_and_lock_precedence() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p2_05_litestream.sqlite");
    let bak_dir = dir.path().join("bak");
    fs::create_dir_all(&bak_dir).unwrap();

    // Open & cleanly close an Autonomous store -> leaves 0-byte `<db>.rlock`, absent `-shm`/`-wal`.
    seed_db(&db, 2);
    assert!(sidecar(&db, ".rlock").exists(), "precondition: .rlock exists after clean close");
    assert!(!sidecar(&db, "-shm").exists(), "precondition: -shm absent after clean close");
    assert!(!sidecar(&db, "-wal").exists(), "precondition: -wal absent after clean close");

    let ls_cfg = EngineConfig {
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        ..EngineConfig::default()
    };

    // (a) `open_readonly`, `open`, and `open(..., migrate: true)` all reject with
    //     `ExternalLitestreamRequiresExplicitMaintenance` AND create ZERO `-shm`/`-wal`!
    let err_ro = Engine::open_readonly_with_config(&db, ls_cfg.clone()).unwrap_err();
    assert!(
        matches!(
            err_ro,
            EngineOpenError::EngineConfiguration(
                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
            )
        ),
        "expected ExternalLitestreamRequiresExplicitMaintenance from open_readonly, got {err_ro:?}"
    );
    assert!(!sidecar(&db, "-shm").exists(), "P2-05: open_readonly refusal must not create -shm");
    assert!(!sidecar(&db, "-wal").exists(), "P2-05: open_readonly refusal must not create -wal");

    let err_rw =
        Engine::open_with_choice_and_config(&db, EmbedderChoice::None, ls_cfg.clone()).unwrap_err();
    assert!(
        matches!(
            err_rw,
            EngineOpenError::EngineConfiguration(
                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
            )
        ),
        "expected ExternalLitestreamRequiresExplicitMaintenance from open, got {err_rw:?}"
    );
    assert!(!sidecar(&db, "-shm").exists(), "P2-05: open refusal must not create -shm");
    assert!(!sidecar(&db, "-wal").exists(), "P2-05: open refusal must not create -wal");

    let err_mig = Engine::open_with_choice_config_create_and_migrate(
        &db,
        EmbedderChoice::None,
        ls_cfg.clone(),
        true,
        true,
        Some(bak_dir),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_mig,
            EngineOpenError::EngineConfiguration(
                EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
            )
        ),
        "expected ExternalLitestreamRequiresExplicitMaintenance from migrate=true, got {err_mig:?}"
    );
    assert!(!sidecar(&db, "-shm").exists(), "P2-05: migrate=true refusal must not create -shm");
    assert!(!sidecar(&db, "-wal").exists(), "P2-05: migrate=true refusal must not create -wal");

    // (b) Hold exclusive `.rlock` via child process -> `open_readonly` with ExternalLitestream
    //     MUST still return `DatabaseLocked` (lock precedence preserved!).
    let mut holder = spawn_child_helper("_s58_child_hold_exclusive_rlock", &db);
    let mut holder_out = BufReader::new(holder.stdout.take().unwrap());
    let mut holder_in = holder.stdin.take().unwrap();
    let _ = read_marker_line(&mut holder_out, "RLOCK_HELD");

    let err_locked = Engine::open_readonly_with_config(&db, ls_cfg).unwrap_err();
    assert!(
        matches!(err_locked, EngineOpenError::DatabaseLocked { .. }),
        "P2-05: exclusive .rlock must return DatabaseLocked precedence over ExternalLitestream, got {err_locked:?}"
    );
    assert!(!sidecar(&db, "-shm").exists());

    let _ = writeln!(holder_in, "RELEASE");
    let _ = holder_in.flush();
    assert!(holder.wait().unwrap().success());
}

// ---------------------------------------------------------------------------
// P2-07: `safe_export` `.sha256` companion + collision protection + rollback
// ---------------------------------------------------------------------------

#[test]
fn s58_p2_07_safe_export_writes_sha256_companion_with_collision_and_rollback() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p2_07_source.sqlite");
    seed_db(&db, 3);
    let engine = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open").engine;

    // 1. Custom manifest in another directory -> `<out>.sha256` is created alongside `<out>`
    //    and `verify_export_file(&out)` returns Clean!
    let out_dir = dir.path().join("out");
    let mf_dir = dir.path().join("manifests");
    fs::create_dir_all(&out_dir).unwrap();
    fs::create_dir_all(&mf_dir).unwrap();
    let out = out_dir.join("export.sqlite");
    let custom_mf = mf_dir.join("custom.manifest.json");

    let artifact = engine.safe_export(&out, &custom_mf).expect("safe_export with custom manifest");
    let sha_path = sidecar(&out, ".sha256");
    assert!(sha_path.is_file(), "P2-07: safe_export must write companion <out>.sha256");
    let report = verify_export_file(&out).expect("verify_export_file on safe_export output");
    assert_eq!(report.integrity, "ok");
    assert_eq!(report.sha256, artifact.manifest_sha256);

    // 2. Collision refusal: `manifest == <out>.sha256` and case-variant on same parent dir.
    let col_out = out_dir.join("collide.sqlite");
    let col_sha = sidecar(&col_out, ".sha256");
    assert_eq!(engine.safe_export(&col_out, &col_sha).unwrap_err(), EngineError::Storage);
    assert!(!col_out.exists() && !col_sha.exists());

    let col_out2 = out_dir.join("collide2.sqlite");
    let col_sha_upper = out_dir.join("COLLIDE2.SQLITE.SHA256");
    assert_eq!(engine.safe_export(&col_out2, &col_sha_upper).unwrap_err(), EngineError::Storage);
    assert!(!col_out2.exists() && !col_sha_upper.exists());

    // 3. Pre-existing `<out>.sha256` refusal without clobbering.
    let pre_out = out_dir.join("preexisting.sqlite");
    let pre_sha = sidecar(&pre_out, ".sha256");
    fs::write(&pre_sha, b"sentinel-do-not-clobber\n").unwrap();
    assert_eq!(
        engine.safe_export(&pre_out, &mf_dir.join("pre.manifest.json")).unwrap_err(),
        EngineError::Storage
    );
    assert!(!pre_out.exists());
    assert_eq!(fs::read(&pre_sha).unwrap(), b"sentinel-do-not-clobber\n");

    // 4. `0555` manifest dir rollback leaves ZERO files in `rollback_out_dir` (including `.sha256`!).
    #[cfg(unix)]
    if unsafe { libc::geteuid() } != 0 {
        use std::os::unix::fs::PermissionsExt;
        let rb_out_dir = dir.path().join("rb_out");
        let rb_mf_dir = dir.path().join("rb_ro_mf");
        fs::create_dir_all(&rb_out_dir).unwrap();
        fs::create_dir_all(&rb_mf_dir).unwrap();
        let _restore = RestoreDirMode { path: rb_mf_dir.clone(), mode: 0o755 };
        fs::set_permissions(&rb_mf_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let rb_out = rb_out_dir.join("rolled.sqlite");
        let rb_mf = rb_mf_dir.join("manifest.json");
        assert_eq!(engine.safe_export(&rb_out, &rb_mf).unwrap_err(), EngineError::Storage);
        let leftovers: Vec<_> = fs::read_dir(&rb_out_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            leftovers.is_empty(),
            "P2-07: failed safe_export rollback left orphaned files in out_dir: {leftovers:?}"
        );
    }

    engine.close().unwrap();
}

// ---------------------------------------------------------------------------
// EXT-P2-01 (End-to-End): Dense-only search matches typed Int/Float/Bool attrs
// ---------------------------------------------------------------------------

struct ConstEmbedder;

impl Embedder for ConstEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity {
            name: "s58-const-embedder".to_string(),
            revision: "1".to_string(),
            dimension: 4,
        }
    }

    fn embed(&self, _input: &str) -> Result<Vector, EmbedderError> {
        Ok(vec![1.0, 0.0, 0.0, 0.0])
    }
}

#[test]
fn s58_ext_p2_01_dense_search_matches_typed_int_float_bool_attrs() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("ext_p2_01_dense_attrs.sqlite");
    let embedder: Arc<dyn Embedder> = Arc::new(ConstEmbedder);
    let engine = Engine::open_with_test_choice_for_test(&db, TestEmbedderChoice::Caller(embedder))
        .expect("open with test embedder")
        .engine;

    let mut projections: Vec<ProjectionSpec> = vec![ProjectionSpec {
        name: "body".to_string(),
        roles: BTreeSet::from([ProjectionRole::Searchable]),
        fts: None,
        vector: Some(ProjectionVector {
            kinds: Some(vec!["note".to_string()]),
            ..Default::default()
        }),
        source: None,
        entity_class: PropertyEntityClass::Node,
    }];
    let filterable_keys: Vec<String> = (0..9)
        .map(|i| format!("k{i}"))
        .chain(["n", "x", "flag"].into_iter().map(String::from))
        .collect();
    for key in &filterable_keys {
        projections.push(ProjectionSpec {
            name: key.clone(),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        });
    }
    engine.configure_projections(&projections, &[]).expect("configure projections");

    let make_props = |extra: Vec<(&str, PropertyValue)>| {
        let mut map = BTreeMap::new();
        for i in 0..9 {
            map.insert(format!("k{i}"), PropertyValue::String(format!("v{i}")));
        }
        for (k, v) in extra {
            map.insert(k.to_string(), v);
        }
        Some(map)
    };

    let src = SourceId::new("ext-p2-01").unwrap();
    // Use kind `"note"` (default vectorized kind) with unique bodies that do NOT match
    // the search query `"zzzzunmatchedtoken"` so every hit comes strictly from the dense arm!
    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "typed integer one".to_string(),
                source_id: src.clone(),
                logical_id: Some("item-int".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: make_props(vec![("n", PropertyValue::Int(1))]),
            },
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "string one".to_string(),
                source_id: src.clone(),
                logical_id: Some("item-str".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: make_props(vec![("n", PropertyValue::String("1".to_string()))]),
            },
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "typed float one point five".to_string(),
                source_id: src.clone(),
                logical_id: Some("item-float".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: make_props(vec![("x", PropertyValue::Float(1.5))]),
            },
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "typed bool true".to_string(),
                source_id: src,
                logical_id: Some("item-bool".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: make_props(vec![("flag", PropertyValue::Bool(true))]),
            },
        ])
        .expect("write typed property nodes");
    engine.drain(5_000).expect("drain embeddings");

    let run_dense = |key: &str, val: &str| {
        let mut attrs: Vec<(String, String)> =
            (0..9).map(|i| (format!("k{i}"), format!("v{i}"))).collect();
        attrs.push((key.to_string(), val.to_string()));
        let mut filter = SearchFilter::default();
        filter.kind = Some("note".to_string());
        filter.attributes = attrs;
        engine
            .search_filtered_with_limit("zzzzunmatchedtoken", Some(filter), 10)
            .expect("dense search")
            .results
    };

    let n_hits = run_dense("n", "1");
    assert_eq!(
        n_hits.len(),
        2,
        "EXT-P2-01: attributes n=1 must match BOTH Int(1) and String(\"1\")"
    );

    let x_hits = run_dense("x", "1.5");
    assert_eq!(x_hits.len(), 1, "EXT-P2-01: attributes x=1.5 must match Float(1.5)");

    let flag_hits = run_dense("flag", "true");
    assert_eq!(flag_hits.len(), 1, "EXT-P2-01: attributes flag=true must match Bool(true)");

    engine.close().unwrap();
}
