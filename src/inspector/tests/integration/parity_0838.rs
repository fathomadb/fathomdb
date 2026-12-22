use crate::{
    admission::admit, policy::Policy, process::OwnedWorker, session::Session, storage::Reader,
};
use fathomdb_engine::{
    compact_offline, verify_export_file, EmbedderChoice, Engine, EngineConfig, EngineOpenError,
    PhysicalErasurePolicy, WalReplicationMode, DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
};
use serde_json::json;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

fn inspector_bin() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let target_debug = exe.parent().and_then(Path::parent).unwrap();
    target_debug.join("fathomdb-inspector")
}

fn spawn_worker(
    db: &Path,
    scratch: &Path,
    policy: Policy,
) -> Result<OwnedWorker, crate::failure::Failure> {
    OwnedWorker::spawn(
        &inspector_bin(),
        scratch,
        json!({
            "path": db.to_string_lossy(),
            "policy": policy,
        }),
    )
}

struct DirModeGuard {
    dir: PathBuf,
    mode: u32,
}

impl Drop for DirModeGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(self.mode));
    }
}

struct ChildWriter {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl ChildWriter {
    fn spawn(db: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "parity_0838_tests::parity_writer_child", "--ignored", "--nocapture"])
            .env("INSPECTOR_PARITY_DB", db)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn parity_writer_child");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut writer = Self { child, stdin, stdout };
        writer.wait_for("PARITY_READY");
        writer
    }

    fn wait_for(&mut self, marker: &str) {
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.stdout.read_line(&mut line).expect("read child stdout");
            assert!(n > 0, "parity_writer_child exited before emitting {marker}");
            if line.trim() == marker {
                return;
            }
        }
    }

    fn command(&mut self, cmd: &str, expected: &str) {
        writeln!(self.stdin, "{cmd}").expect("write child stdin");
        self.stdin.flush().expect("flush child stdin");
        self.wait_for(expected);
    }

    fn stop(mut self) {
        let _ = writeln!(self.stdin, "CLOSE");
        let _ = self.stdin.flush();
        let status = self.child.wait().expect("wait parity_writer_child");
        assert!(status.success(), "parity_writer_child failed: {status}");
    }
}

impl Drop for ChildWriter {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
#[ignore = "child helper for parity_0838 multi-process writer coexistence"]
fn parity_writer_child() {
    let db = PathBuf::from(std::env::var_os("INSPECTOR_PARITY_DB").unwrap());
    let opened = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[
            crate::fixtures::node("live-seed-1", "initial live writer body one"),
            crate::fixtures::node("live-seed-2", "initial live writer body two"),
            crate::fixtures::edge(
                "rel",
                "live-seed-1",
                "live-seed-2",
                "fixture:parity",
                Some("live-edge-1"),
                Some("initial live edge".into()),
            ),
        ])
        .unwrap();
    println!("PARITY_READY");
    std::io::stdout().flush().unwrap();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let cmd = line.unwrap();
        match cmd.trim() {
            "COMMIT_MORE" => {
                opened
                    .engine
                    .write(&[
                        crate::fixtures::node(
                            "live-commit-3",
                            "committed while inspector attached live",
                        ),
                        crate::fixtures::edge(
                            "rel",
                            "live-seed-2",
                            "live-commit-3",
                            "fixture:parity",
                            Some("live-edge-2"),
                            Some("live edge while inspector attached".into()),
                        ),
                    ])
                    .unwrap();
                println!("PARITY_COMMITTED");
                std::io::stdout().flush().unwrap();
            }
            "COMMIT_BACKUP_BATCH" => {
                opened
                    .engine
                    .write(&[crate::fixtures::node(
                        "live-backup-4",
                        "committed concurrently with inspector live backup",
                    )])
                    .unwrap();
                println!("PARITY_BACKUP_BATCH_DONE");
                std::io::stdout().flush().unwrap();
            }
            "CLOSE" => break,
            other => panic!("unexpected child writer command: {other}"),
        }
    }
    opened.engine.close().unwrap();
}

#[test]
#[ignore = "child helper for parity_0838 compact_offline exclusion"]
fn parity_compact_child() {
    let db = PathBuf::from(std::env::var_os("INSPECTOR_PARITY_DB").unwrap());
    let expect_locked = std::env::var("INSPECTOR_PARITY_EXPECT_LOCKED").as_deref() == Ok("1");
    let res = compact_offline(&db, 100);
    if expect_locked {
        assert!(
            matches!(res, Err(EngineOpenError::DatabaseLocked { .. })),
            "expected DatabaseLocked while Inspector is attached, got: {res:?}"
        );
    } else {
        res.expect("compact_offline must succeed after Inspector closes");
    }
}

#[test]
fn scenario_1_live_active_writer_coexistence_and_live_backup() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let db = crate::fixtures::database(dir.path());
    let scratch = tempfile::tempdir().unwrap();
    let out_dir = tempfile::tempdir().unwrap();

    let mut writer = ChildWriter::spawn(&db);
    // Non-empty uncheckpointed -wal must be present from live writer commits.
    let wal_meta = fs::metadata(format!("{}-wal", db.display())).expect("live -wal sidecar");
    assert!(wal_meta.len() > 0, "live writer should leave non-empty -wal");

    let mut worker = spawn_worker(&db, scratch.path(), Policy::default())
        .expect("Inspector must attach concurrently with active writer");

    let catalog = worker.call(json!({"op": "catalog"})).unwrap();
    assert_eq!(catalog["status"], "complete");
    assert_eq!(catalog["database"]["mode"], "readonly_engine");
    assert_eq!(catalog["database"]["is_readonly"], true);
    assert_eq!(catalog["database"]["immutable"], false);
    assert_eq!(catalog["database"]["wal_exists"], true);
    assert!(catalog["database"]["wal_bytes"].as_u64().unwrap() > 0);
    assert_eq!(
        catalog["database"]["wal_warning_threshold_bytes"].as_u64(),
        Some(DEFAULT_WAL_WARNING_THRESHOLD_BYTES)
    );
    assert_eq!(catalog["database"]["wal_growth_warning"], false);
    assert!(
        catalog["database"].get("wal_replication_mode").is_none(),
        "must not expose inspector-local wal_replication_mode"
    );

    let initial_page = worker
        .call(json!({
            "op": "page",
            "class": "node",
            "after": "0",
            "limit": 50,
            "filter": {"identity": "live-seed-1"}
        }))
        .unwrap();
    assert_eq!(initial_page["items"].as_array().unwrap().len(), 1);
    let seed_handle = initial_page["items"][0]["handle"].as_str().unwrap().to_string();

    // Detail, lexical, stored graph, and frozen graph evidence all work live.
    let detail = worker.call(json!({"op": "detail", "handle": seed_handle})).unwrap();
    assert_eq!(detail["status"], "complete");
    assert!(detail["content"]["text"].as_str().unwrap().contains("initial live writer body one"));

    let lex = worker
        .call(json!({
            "op": "lexical",
            "route": "body",
            "query": "initial live writer",
            "limit": 10
        }))
        .unwrap();
    assert_eq!(lex["status"], "complete");
    assert!(!lex["items"].as_array().unwrap().is_empty());

    let graph = worker
        .call(json!({
            "op": "graph",
            "handle": seed_handle,
            "direction": "outgoing",
            "depth": 2,
            "expanded": [seed_handle]
        }))
        .unwrap();
    assert_eq!(graph["status"], "complete");
    assert!(!graph["edges"].as_array().unwrap().is_empty());

    // Frozen read context (`check` / `investigate`) works live alongside active writer.
    let inv = worker.call(json!({"op": "investigate", "handle": seed_handle})).unwrap();
    assert_eq!(inv["status"], "complete");

    // Step live writer to commit new rows while Inspector remains attached.
    writer.command("COMMIT_MORE", "PARITY_COMMITTED");

    let live_page = worker
        .call(json!({
            "op": "page",
            "class": "node",
            "after": "0",
            "limit": 50,
            "filter": {"identity": "live-commit-3"}
        }))
        .unwrap();
    assert_eq!(
        live_page["items"].as_array().unwrap().len(),
        1,
        "Inspector must observe new writer commits live"
    );
    let commit3_handle = live_page["items"][0]["handle"].as_str().unwrap().to_string();
    let commit3_detail = worker.call(json!({"op": "detail", "handle": commit3_handle})).unwrap();
    assert!(commit3_detail["content"]["text"]
        .as_str()
        .unwrap()
        .contains("committed while inspector attached live"));

    // Live backup while writer continues committing.
    writer.command("COMMIT_BACKUP_BATCH", "PARITY_BACKUP_BATCH_DONE");
    let backup_path = out_dir.path().join("live-coexisting-backup.db");
    let backup = worker
        .call(json!({
            "op": "database_backup",
            "destination": backup_path.to_string_lossy()
        }))
        .expect("live database_backup must succeed alongside active writer");
    assert_eq!(backup["status"], "complete");
    let report = verify_export_file(&backup_path).expect("verify live backup");
    assert_eq!(report.integrity, "ok");
    assert!(report.bytes > 0);
    assert_eq!(report.schema_version, fathomdb_schema::SCHEMA_VERSION);

    // .rlock destination guard must refuse with exact invalid_destination.
    let rlock_target = format!("{}.rlock", db.display());
    let backup_rlock_err =
        worker.call(json!({"op": "database_backup", "destination": rlock_target})).unwrap_err();
    assert_eq!(backup_rlock_err.error, "invalid_destination");
    let export_rlock_err = worker
        .call(json!({
            "op": "database_export",
            "destination": rlock_target,
            "format": "dir"
        }))
        .unwrap_err();
    assert_eq!(export_rlock_err.error, "invalid_destination");

    worker.close().unwrap();
    writer.stop();
}

#[test]
fn scenario_2_offline_compact_refused_while_inspector_attached_then_succeeds() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let db = crate::fixtures::database(dir.path());
    let scratch = tempfile::tempdir().unwrap();

    let worker = spawn_worker(&db, scratch.path(), Policy::default()).unwrap();

    let blocked = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "parity_0838_tests::parity_compact_child", "--ignored", "--nocapture"])
        .env("INSPECTOR_PARITY_DB", &db)
        .env("INSPECTOR_PARITY_EXPECT_LOCKED", "1")
        .output()
        .unwrap();
    assert!(
        blocked.status.success(),
        "compact_offline should fail closed while Inspector is attached:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&blocked.stdout),
        String::from_utf8_lossy(&blocked.stderr)
    );

    worker.close().unwrap();

    let allowed = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "parity_0838_tests::parity_compact_child", "--ignored", "--nocapture"])
        .env("INSPECTOR_PARITY_DB", &db)
        .env("INSPECTOR_PARITY_EXPECT_LOCKED", "0")
        .output()
        .unwrap();
    assert!(
        allowed.status.success(),
        "compact_offline must succeed after Inspector closes:\nstdout:{}\nstderr:{}",
        String::from_utf8_lossy(&allowed.stdout),
        String::from_utf8_lossy(&allowed.stderr)
    );
}

#[test]
fn scenario_3_database_export_fails_closed_under_live_writer_and_resumes_cleanly() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let db = crate::fixtures::database(dir.path());
    let scratch = tempfile::tempdir().unwrap();
    let out_dir = tempfile::tempdir().unwrap();

    let writer = ChildWriter::spawn(&db);
    let mut worker = spawn_worker(&db, scratch.path(), Policy::default()).unwrap();

    let export_dir = out_dir.path().join("contended-export");
    let err = worker
        .call(json!({
            "op": "database_export",
            "destination": export_dir.to_string_lossy(),
            "format": "dir",
            "include_vectors": false,
            "include_audit": false
        }))
        .unwrap_err();
    assert_eq!(err.error, "locked", "active writer must fail database_export with exact 'locked'");
    assert!(!export_dir.exists(), "no partial export directory may remain");
    assert!(
        !PathBuf::from(format!("{}.part", export_dir.display())).exists(),
        "no .part export staging may remain"
    );

    // Inspector open_readonly session must cleanly resume and continue serving reads.
    let catalog = worker.call(json!({"op": "catalog"})).expect("session must resume cleanly");
    assert_eq!(catalog["status"], "complete");
    assert_eq!(catalog["database"]["mode"], "readonly_engine");

    // Stop writer, rotate .lock inode via unlink + fresh writer cycle, and verify export succeeds
    // without false lock_device/lock_inode expiry!
    writer.stop();
    let lock_path = PathBuf::from(format!("{}.lock", db.display()));
    let _ = fs::remove_file(&lock_path);
    {
        let reopened = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap();
        reopened.engine.close().unwrap();
    }
    let ok_export = out_dir.path().join("uncontended-export");
    let res = worker
        .call(json!({
            "op": "database_export",
            "destination": ok_export.to_string_lossy(),
            "format": "dir",
            "include_vectors": false,
            "include_audit": false
        }))
        .expect("database_export must succeed after writer closes even with rotated .lock inode");
    assert_eq!(res["status"], "complete");
    assert!(ok_export.join("manifest.json").is_file());
    worker.close().unwrap();
}

#[test]
fn scenario_4_readonly_0555_dir_and_writable_0755_lockfile_free_snapshot() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let src_db = crate::fixtures::database(dir.path());
    let ro_dir = dir.path().join("ro-snapshot-dir");
    fs::create_dir(&ro_dir).unwrap();
    let ro_snap = ro_dir.join("clean-snapshot.sqlite");
    {
        let opened = Engine::open_with_choice(&src_db, EmbedderChoice::None).unwrap();
        opened.engine.backup(&ro_snap).unwrap();
        opened.engine.close().unwrap();
    }
    // Remove .sha256 so ro_dir contains ONLY the snapshot DB (no .lock, no .rlock, no -wal/-shm).
    let _ = fs::remove_file(format!("{}.sha256", ro_snap.display()));
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let _guard = DirModeGuard { dir: ro_dir.clone(), mode: 0o755 };

    let admitted = admit(&ro_snap).expect("0555 clean snapshot must admit");
    assert!(admitted.immutable, "0555 RO dir must set immutable = true");
    let entries_after_admit: Vec<_> =
        fs::read_dir(&ro_dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(entries_after_admit.len(), 1, "zero sidecars created in 0555 dir on admit");

    let scratch = tempfile::tempdir().unwrap();
    let mut worker = spawn_worker(&ro_snap, scratch.path(), Policy::default())
        .expect("worker must attach to 0555 RO dir snapshot");
    let catalog = worker.call(json!({"op": "catalog"})).unwrap();
    assert_eq!(catalog["status"], "complete");
    assert_eq!(catalog["database"]["mode"], "readonly_engine");
    assert_eq!(catalog["database"]["is_readonly"], true);
    assert_eq!(catalog["database"]["immutable"], true);
    assert_eq!(catalog["database"]["wal_exists"], false);
    assert_eq!(catalog["database"]["wal_bytes"], 0);

    let page = worker
        .call(json!({"op": "page", "class": "node", "after": "0", "limit": 20, "filter": {}}))
        .unwrap();
    assert_eq!(page["status"], "complete");
    assert!(!page["items"].as_array().unwrap().is_empty());

    // Live backup from 0555 immutable snapshot into writable dir succeeds with zero RO-dir sidecars.
    let out_dir = tempfile::tempdir().unwrap();
    let backup_out = out_dir.path().join("from-0555.db");
    let bak = worker
        .call(json!({"op": "database_backup", "destination": backup_out.to_string_lossy()}))
        .unwrap();
    assert_eq!(bak["status"], "complete");
    worker.close().unwrap();

    let entries_after_close: Vec<_> =
        fs::read_dir(&ro_dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(entries_after_close.len(), 1, "zero sidecars created in 0555 dir across lifecycle");

    // 0555 dir with non-empty -wal must fail closed with initial_sidecar.
    let ro_wal_dir = dir.path().join("ro-wal-dir");
    fs::create_dir(&ro_wal_dir).unwrap();
    let ro_wal_db = ro_wal_dir.join("with-wal.sqlite");
    fs::copy(&ro_snap, &ro_wal_db).unwrap();
    fs::write(format!("{}-wal", ro_wal_db.display()), b"nonempty-wal-bytes").unwrap();
    fs::set_permissions(&ro_wal_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let _wal_guard = DirModeGuard { dir: ro_wal_dir.clone(), mode: 0o755 };
    let wal_err = admit(&ro_wal_db).unwrap_err();
    assert_eq!(wal_err.error, "initial_sidecar");

    // Writable 0755 lockfile-free snapshot must open with immutable == false (acquiring .rlock)
    // and coexist cleanly with a subsequent live writer!
    let rw_dir = dir.path().join("rw-snapshot-dir");
    fs::create_dir(&rw_dir).unwrap();
    let rw_snap = rw_dir.join("rw-snapshot.sqlite");
    fs::copy(&ro_snap, &rw_snap).unwrap();
    let rw_admitted = admit(&rw_snap).expect("0755 lockfile-free snapshot must admit");
    assert!(!rw_admitted.immutable, "0755 writable dir MUST NOT set immutable = true");

    let mut rw_worker = spawn_worker(&rw_snap, scratch.path(), Policy::default()).unwrap();
    let rw_cat = rw_worker.call(json!({"op": "catalog"})).unwrap();
    assert_eq!(rw_cat["database"]["immutable"], false);
    assert!(
        PathBuf::from(format!("{}.rlock", rw_snap.display())).exists(),
        "0755 attachment must hold .rlock"
    );

    let mut later_writer = ChildWriter::spawn(&rw_snap);
    later_writer.command("COMMIT_MORE", "PARITY_COMMITTED");
    let observed = rw_worker
        .call(json!({
            "op": "page",
            "class": "node",
            "after": "0",
            "limit": 20,
            "filter": {"identity": "live-commit-3"}
        }))
        .unwrap();
    assert_eq!(observed["items"].as_array().unwrap().len(), 1);
    rw_worker.close().unwrap();
    later_writer.stop();
}

#[test]
fn scenario_5_external_litestream_wal_growth_warning_telemetry() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("litestream-wal-warning.sqlite");
    let opened = Engine::open_with_choice_and_config(
        &db,
        EmbedderChoice::None,
        EngineConfig {
            wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
            physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
            ..EngineConfig::default()
        },
    )
    .unwrap();
    opened.engine.write(&[crate::fixtures::node("wal-anchor", "anchor row before pin")]).unwrap();

    // Pin -wal via external DEFERRED SQLite reader so checkpoints cannot reclaim WAL pages.
    let pinner = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    pinner.execute_batch("BEGIN DEFERRED;").unwrap();
    let _: i64 =
        pinner.query_row("SELECT count(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();

    // Write ~20 batches of ~3.6 MiB canonical node payloads (> 64 MiB WAL in < 1s).
    let payload = "W".repeat(3_600_000);
    for i in 0..20_u32 {
        opened.engine.write(&[crate::fixtures::node(&format!("wal-bulk-{i}"), &payload)]).unwrap();
    }
    let wal_bytes_disk = fs::metadata(format!("{}-wal", db.display())).unwrap().len();
    assert!(
        wal_bytes_disk > DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
        "expected pinned WAL > 64 MiB, got {wal_bytes_disk}"
    );

    let session = Session::attach(&db, Policy::default())
        .expect("Inspector Session::attach must attach alongside ExternalLitestream writer");
    let mut reader = Reader::new(session);
    let catalog = reader.catalog_scoped(None).unwrap();
    assert_eq!(catalog["status"], "complete");
    assert_eq!(catalog["database"]["mode"], "readonly_engine");
    assert_eq!(catalog["database"]["is_readonly"], true);
    assert_eq!(catalog["database"]["immutable"], false);
    assert_eq!(catalog["database"]["wal_exists"], true);
    assert!(
        catalog["database"]["wal_bytes"].as_u64().unwrap() > DEFAULT_WAL_WARNING_THRESHOLD_BYTES
    );
    assert_eq!(
        catalog["database"]["wal_warning_threshold_bytes"].as_u64(),
        Some(DEFAULT_WAL_WARNING_THRESHOLD_BYTES)
    );
    assert_eq!(catalog["database"]["wal_growth_warning"], true);
    assert!(catalog["database"].get("wal_replication_mode").is_none());

    reader.session.close().unwrap();
    drop(pinner);
    opened.engine.close().unwrap();
}

#[test]
fn scenario_6_wal_scan_vanished_or_empty_vs_corrupt_and_immutable_posture_drift_expiry() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics);
    use crate::admission::{scan_wal_header_and_page1, WalScan};

    // P1-3: scan_wal_header_and_page1 treats absent or 0-byte -wal (concurrent writer
    // clean close or wal_checkpoint(TRUNCATE)) as VanishedOrEmpty, while non-zero <32B
    // garbage still refuses with "initial_sidecar".
    let dir = tempfile::tempdir().unwrap();
    let db = crate::fixtures::database(dir.path());
    let wal_path = PathBuf::from(format!("{}-wal", db.display()));
    let _ = fs::remove_file(&wal_path);
    assert_eq!(scan_wal_header_and_page1(&db).unwrap(), WalScan::VanishedOrEmpty);
    fs::write(&wal_path, b"").unwrap();
    assert_eq!(scan_wal_header_and_page1(&db).unwrap(), WalScan::VanishedOrEmpty);
    fs::write(&wal_path, b"preserve sidecar").unwrap();
    assert_eq!(scan_wal_header_and_page1(&db).unwrap_err().error, "initial_sidecar");
    let _ = fs::remove_file(&wal_path);

    // P2-2: Attaching to a clean snapshot in a 0555 dir sets `immutable = true`. If the
    // directory is later chmod 0755'd and a live writer opens it (creating -wal/-shm),
    // connection(), ensure_engine_scope(), and resume_engine() must fail closed with
    // "attachment_expired" instead of reading stale immutable=1 state.
    let ro_dir = dir.path().join("ro-drift-dir");
    fs::create_dir(&ro_dir).unwrap();
    let ro_snap = ro_dir.join("drift-snap.sqlite");
    {
        let opened = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap();
        opened.engine.backup(&ro_snap).unwrap();
        opened.engine.close().unwrap();
    }
    let _ = fs::remove_file(format!("{}.sha256", ro_snap.display()));
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let _guard = DirModeGuard { dir: ro_dir.clone(), mode: 0o755 };

    let mut session = Session::attach(&ro_snap, Policy::default()).unwrap();
    assert!(session.immutable);
    assert!(session.connection().is_ok());

    // Flip directory to writable 0755 and start a live writer that creates -wal/-shm.
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let writer = ChildWriter::spawn(&ro_snap);
    assert_eq!(
        session.connection().err(),
        Some("attachment_expired"),
        "connection() must expire immutable session once -wal/-shm appear"
    );
    assert_eq!(
        session.ensure_engine_scope("other").unwrap_err().error,
        "attachment_expired",
        "ensure_engine_scope() must expire immutable session after chmod 0555 -> 0755"
    );
    session.release_engine().unwrap();
    assert_eq!(
        session.resume_engine().unwrap_err(),
        "attachment_expired",
        "resume_engine() must expire immutable session after chmod 0555 -> 0755"
    );
    session.close().unwrap();
    writer.stop();
}
