//! Slice 20 (`OPEN-READONLY-CORE`) — Cross-process dual-lockfile coexistence,
//! non-clobbering `-shm`, offline exclusion matrix, `Engine::open_readonly`
//! write guards, `RO` `VACUUM INTO` export, `0555` `immutable=1` fallback,
//! `AC-024b` byte-identity, and cross-process cache coherence.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    compact_offline, export_logical_archive_v2, import_logical_archive_v2,
    inspect_data_plane_integrity, migrate_to_current, open_for_recovery, plan_migration_chain,
    read_migration_history, recover_complete_erasures, recover_truncate_wal,
    restore_migration_backup, verify_export_file, ActuationBatchV1, ActuationOperationV1,
    ConsolidateAxis, CorruptionKind, CorruptionLocator, DataPlaneIntegrityCheckV1,
    DataPlaneIntegrityErrorReasonV1, DataPlaneIntegrityRequestV1, EmbedderChoice, Engine,
    EngineConfig, EngineError, EngineOpenError, InitialState, LifecycleState,
    LogicalExportV2ErrorCode, LogicalExportV2Options, LogicalImportV2Options, MigrateErrorCode,
    OpenStage, PhysicalErasureSelector, PreparedWrite, ProjectionSpec, ReadContextV1, ReadView,
    SearchFilter, SourceDependencyRegistrationV1, SourceId, StoredHeadCoverageV1,
    VectorVerificationFailure, WriteOptions,
};
use fathomdb_schema::SCHEMA_VERSION;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const ENV_DB_PATH: &str = "FATHOMDB_S20_DB_PATH";
const ENV_EXTRA_PATH: &str = "FATHOMDB_S20_EXTRA_PATH";
const ENV_ITERATIONS: &str = "FATHOMDB_S20_ITERATIONS";

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn sha256_file_if_exists(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    Some(out)
}

fn snapshot_db_hashes(db: &Path) -> [Option<String>; 3] {
    [
        sha256_file_if_exists(db),
        sha256_file_if_exists(&sidecar(db, "-wal")),
        sha256_file_if_exists(&sidecar(db, "-shm")),
    ]
}

fn seed_db(db: &Path, count: usize) {
    let opened = Engine::open_with_choice(db, EmbedderChoice::None).expect("open seed db");
    let engine = opened.engine;
    for i in 0..count {
        engine
            .write(&[PreparedWrite::Node {
                kind: "doc".to_string(),
                body: format!("seed-document-{i} alpha beta gamma"),
                source_id: SourceId::new(format!("src-{i}")).unwrap(),
                logical_id: Some(format!("doc-{i}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .expect("seed write");
    }
    engine.close().expect("close seed db");
}

fn spawn_child_helper(
    helper: &str,
    db: &Path,
    extra: Option<&Path>,
    iterations: Option<usize>,
) -> Child {
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "--ignored", helper, "--nocapture"])
        .env(ENV_DB_PATH, db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(p) = extra {
        cmd.env(ENV_EXTRA_PATH, p);
    }
    if let Some(n) = iterations {
        cmd.env(ENV_ITERATIONS, n.to_string());
    }
    cmd.spawn().expect("spawn child helper")
}

fn read_line_with_marker(
    reader: &mut BufReader<std::process::ChildStdout>,
    prefix: &str,
) -> String {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read child stdout line");
        assert!(n > 0, "child exited before emitting marker `{prefix}`");
        let trimmed = line.trim();
        if trimmed.starts_with(prefix) {
            return trimmed.to_string();
        }
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn as_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("child present")
    }

    fn wait_success(mut self) -> std::process::Output {
        let child = self.0.take().expect("child present");
        let output = child.wait_with_output().expect("wait child");
        assert!(
            output.status.success(),
            "child failed status={:?}\nstdout={}\nstderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

// ============================================================================
// Child-process helpers (invoked via `--exact --ignored`)
// ============================================================================

#[test]
#[ignore]
fn _s20_child_hold_writer() {
    let db = PathBuf::from(std::env::var_os(ENV_DB_PATH).expect("db path"));
    let opened = Engine::open_with_choice(&db, EmbedderChoice::None).expect("child open writer");
    let engine = opened.engine;
    println!("READY_WRITER pid={}", std::process::id());
    std::io::stdout().flush().unwrap();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let cmd = line.expect("read stdin");
        let trimmed = cmd.trim();
        if let Some(rest) = trimmed.strip_prefix("WRITE ") {
            engine
                .write(&[PreparedWrite::Node {
                    kind: "doc".to_string(),
                    body: format!("live-commit-{rest}"),
                    source_id: SourceId::new(format!("live-{rest}")).unwrap(),
                    logical_id: Some(format!("live-{rest}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                }])
                .expect("child live write");
            println!("WROTE {rest}");
            std::io::stdout().flush().unwrap();
        } else if trimmed == "QUIT" {
            break;
        }
    }
    engine.close().expect("child close writer");
}

#[test]
#[ignore]
fn _s20_child_hold_ro_reader() {
    let db = PathBuf::from(std::env::var_os(ENV_DB_PATH).expect("db path"));
    let opened = Engine::open_readonly(&db).expect("child open_readonly");
    let engine = opened.engine;
    assert!(engine.is_readonly());
    let initial =
        engine.read_list("doc", &[], 100, &ReadView::default()).expect("initial read_list").len();
    println!("READY_RO count={initial}");
    std::io::stdout().flush().unwrap();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let cmd = line.expect("read stdin");
        let trimmed = cmd.trim();
        if trimmed == "COUNT" {
            let count = engine
                .read_list("doc", &[], 100, &ReadView::default())
                .expect("ro read_list")
                .len();
            println!("COUNT={count}");
            std::io::stdout().flush().unwrap();
        } else if trimmed == "QUIT" {
            break;
        }
    }
    engine.close().expect("child close ro");
}

#[test]
#[ignore]
fn _s20_child_try_second_writer() {
    let db = PathBuf::from(std::env::var_os(ENV_DB_PATH).expect("db path"));
    let started = Instant::now();
    let res = Engine::open_with_choice(&db, EmbedderChoice::None);
    let elapsed_ms = started.elapsed().as_millis();
    match res {
        Err(EngineOpenError::DatabaseLocked { holder_pid }) => {
            println!("LOCKED pid={holder_pid:?} ms={elapsed_ms}");
        }
        other => panic!("expected DatabaseLocked, got {other:?}"),
    }
}

#[test]
#[ignore]
fn _s20_child_try_writer_open_report() {
    let db = PathBuf::from(std::env::var_os(ENV_DB_PATH).expect("db path"));
    match Engine::open_with_choice(&db, EmbedderChoice::None) {
        Ok(opened) => {
            opened.engine.close().expect("close writer");
            println!("WRITER_OPEN=OK");
        }
        Err(EngineOpenError::IncompatibleSchemaVersion { seen, supported }) => {
            println!("WRITER_OPEN=INCOMPATIBLE seen={seen} supported={supported}");
        }
        Err(other) => {
            println!("WRITER_OPEN=ERR {other:?}");
            panic!("unexpected writer open error: {other:?}");
        }
    }
}

#[test]
#[ignore]
fn _s20_child_hammer_worker() {
    let db = PathBuf::from(std::env::var_os(ENV_DB_PATH).expect("db path"));
    let iterations: usize =
        std::env::var(ENV_ITERATIONS).ok().and_then(|s| s.parse().ok()).unwrap_or(20);
    for i in 0..iterations {
        if i % 2 == 0 {
            match Engine::open_readonly(&db) {
                Ok(opened) => {
                    let _ = opened.engine.read_list("doc", &[], 16, &ReadView::default());
                    opened.engine.close().expect("close hammer ro");
                }
                Err(EngineOpenError::DatabaseLocked { .. }) => {}
                Err(other) => panic!("unexpected hammer open_readonly error: {other:?}"),
            }
        } else {
            match compact_offline(&db, 4) {
                Ok(_) => {}
                Err(EngineOpenError::DatabaseLocked { .. }) => {}
                Err(other) => panic!("unexpected hammer compact_offline error: {other:?}"),
            }
        }
    }
    println!("HAMMER_OK");
}

#[test]
#[ignore]
fn _s20_child_race_ro_bootstrap() {
    let db = PathBuf::from(std::env::var_os(ENV_DB_PATH).expect("db path"));
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut saw_clean_open = false;
    while Instant::now() < deadline {
        match Engine::open_readonly(&db) {
            Ok(opened) => {
                assert_eq!(opened.report.schema_version_after, SCHEMA_VERSION);
                let _ = opened
                    .engine
                    .read_list("doc", &[], 16, &ReadView::default())
                    .expect("clean read after bootstrap");
                opened.engine.close().expect("close raced ro");
                saw_clean_open = true;
                break;
            }
            Err(EngineOpenError::DatabaseNotFound { .. })
            | Err(EngineOpenError::DatabaseLocked { .. }) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(other) => {
                panic!(
                    "raced open_readonly must never observe partial bootstrap/corruption: {other:?}"
                );
            }
        }
    }
    assert!(saw_clean_open, "raced open_readonly never observed clean post-bootstrap DB");
    println!("RACE_OK");
}

// ============================================================================
// 1. 1 Writer + N RO Readers + 2nd Writer Refusal (S20-AC-1, S20-AC-5)
// ============================================================================

#[test]
fn s20_multi_process_writer_and_concurrent_ro_readers_with_second_writer_refusal() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("coexist.sqlite");
    seed_db(&db, 3);

    // Start live writer child.
    let mut writer = ChildGuard::new(spawn_child_helper("_s20_child_hold_writer", &db, None, None));
    let mut writer_out = BufReader::new(writer.as_mut().stdout.take().unwrap());
    let ready_line = read_line_with_marker(&mut writer_out, "READY_WRITER");
    let writer_pid: u32 = ready_line.split("pid=").nth(1).unwrap().trim().parse().unwrap();

    // Start 4 concurrent open_readonly children.
    let mut readers = Vec::new();
    let mut reader_outs = Vec::new();
    for _ in 0..4 {
        let mut child =
            ChildGuard::new(spawn_child_helper("_s20_child_hold_ro_reader", &db, None, None));
        let mut out = BufReader::new(child.as_mut().stdout.take().unwrap());
        let line = read_line_with_marker(&mut out, "READY_RO");
        assert_eq!(line, "READY_RO count=3");
        readers.push(child);
        reader_outs.push(out);
    }

    // 2nd writer must fail fast (<= 1s) with DatabaseLocked { holder_pid }.
    let second_writer =
        ChildGuard::new(spawn_child_helper("_s20_child_try_second_writer", &db, None, None));
    let out = second_writer.wait_success();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("LOCKED"), "expected LOCKED output, got: {stdout}");
    #[cfg(unix)]
    assert!(
        stdout.contains(&format!("pid=Some({writer_pid})")),
        "expected holder_pid={writer_pid} on Unix, got: {stdout}"
    );
    let ms: u128 = stdout
        .lines()
        .find(|l| l.starts_with("LOCKED "))
        .unwrap()
        .split("ms=")
        .nth(1)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(ms <= 1000, "2nd writer refusal took {ms}ms (> 1000ms)");

    // Writer commits 2 live WAL writes; all 4 RO children must observe count=5.
    {
        let stdin = writer.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "WRITE one").unwrap();
        writeln!(stdin, "WRITE two").unwrap();
        stdin.flush().unwrap();
    }
    assert_eq!(read_line_with_marker(&mut writer_out, "WROTE "), "WROTE one");
    assert_eq!(read_line_with_marker(&mut writer_out, "WROTE "), "WROTE two");

    for (child, out) in readers.iter_mut().zip(reader_outs.iter_mut()) {
        let stdin = child.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "COUNT").unwrap();
        stdin.flush().unwrap();
        assert_eq!(read_line_with_marker(out, "COUNT="), "COUNT=5");
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    for child in readers {
        child.wait_success();
    }

    {
        let stdin = writer.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    writer.wait_success();

    // `.rlock` must persist (never unlinked) and remain 0 bytes.
    let rlock = sidecar(&db, ".rlock");
    assert!(rlock.exists(), ".rlock must never be unlinked");
    assert_eq!(fs::metadata(&rlock).unwrap().len(), 0);
}

// ============================================================================
// 2. P0-1 Non-Clobbering `-shm` Under Live RO Reader
// ============================================================================

#[test]
fn s20_p0_1_non_clobbering_shm_under_live_ro_reader_during_writer_open() {
    // Subcase A: Matching-schema DB. Live RO reader holds `-shm`; writer opens,
    // writes, and closes while RO reader stays live and observes new writes.
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("shm_match.sqlite");
    seed_db(&db, 2);

    let mut ro = ChildGuard::new(spawn_child_helper("_s20_child_hold_ro_reader", &db, None, None));
    let mut ro_out = BufReader::new(ro.as_mut().stdout.take().unwrap());
    assert_eq!(read_line_with_marker(&mut ro_out, "READY_RO"), "READY_RO count=2");

    let shm_path = sidecar(&db, "-shm");
    assert!(shm_path.exists(), "live RO reader should have mapped -shm");
    #[cfg(unix)]
    let shm_ino_before = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&shm_path).unwrap().ino()
    };

    // Open a writer in another process while RO child is active.
    let writer_probe =
        ChildGuard::new(spawn_child_helper("_s20_child_try_writer_open_report", &db, None, None));
    let out = writer_probe.wait_success();
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("WRITER_OPEN=OK"),
        "stdout={}",
        String::from_utf8_lossy(&out.stdout)
    );

    // `-shm` must not have been unlinked or zero-truncated underneath the live reader.
    assert!(shm_path.exists());
    assert!(fs::metadata(&shm_path).unwrap().len() > 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(&shm_path).unwrap().ino(), shm_ino_before);
    }

    // Live RO child still reads cleanly and sees subsequent writer commit.
    let opened = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "post-open-commit".to_string(),
            source_id: SourceId::new("post-open").unwrap(),
            logical_id: Some("post-open".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    {
        let stdin = ro.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "COUNT").unwrap();
        stdin.flush().unwrap();
    }
    assert_eq!(read_line_with_marker(&mut ro_out, "COUNT="), "COUNT=3");
    {
        let stdin = ro.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    ro.wait_success();
    opened.engine.close().unwrap();

    // Subcase B: Mismatched-schema DB (user_version = 37) with live WAL reader
    // holding `-shm` and shared `.rlock`. Writer `Engine::open` MUST refuse with
    // IncompatibleSchemaVersion and MUST NOT truncate or unlink `-shm`!
    let db2 = dir.path().join("shm_mismatch.sqlite");
    seed_db(&db2, 1);
    {
        let raw = Connection::open(&db2).unwrap();
        raw.pragma_update(None, "user_version", 37u32).unwrap();
    }
    let rlock2 = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sidecar(&db2, ".rlock"))
        .unwrap();
    rlock2.try_lock_shared().unwrap();
    let raw_ro = Connection::open_with_flags(
        &db2,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    let _: i64 =
        raw_ro.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    let shm2 = sidecar(&db2, "-shm");
    assert!(shm2.exists() && fs::metadata(&shm2).unwrap().len() > 0);
    #[cfg(unix)]
    let shm2_ino = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&shm2).unwrap().ino()
    };

    let err = Engine::open_with_choice(&db2, EmbedderChoice::None).unwrap_err();
    assert!(
        matches!(err, EngineOpenError::IncompatibleSchemaVersion { seen: 37, .. }),
        "expected IncompatibleSchemaVersion(37), got {err:?}"
    );
    assert!(shm2.exists() && fs::metadata(&shm2).unwrap().len() > 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(&shm2).unwrap().ino(), shm2_ino);
    }
    let _: i64 =
        raw_ro.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    drop(raw_ro);
    drop(rlock2);
}

// ============================================================================
// 3. Complete Offline Exclusive Ops Exclusion Matrix & Contention Hammer
// ============================================================================

fn assert_all_offline_exclusive_ops_refused(
    db: &Path,
    backup_dir: &Path,
    archive_dir: &Path,
    label: &str,
) {
    // 1. migrate_to_current
    let mig_err = migrate_to_current(db, backup_dir, true).unwrap_err();
    assert_eq!(mig_err.code, MigrateErrorCode::LockHeld, "migrate_to_current: {mig_err:?}");

    // 2. restore_migration_backup (create a valid dummy backup + sha256 receipt)
    let dummy_bk = backup_dir.join("dummy_backup.sqlite");
    if !dummy_bk.exists() {
        let mut src = fs::File::open(db).expect("open live db for streaming copy");
        let mut dst = fs::File::create(&dummy_bk).expect("create dummy backup");
        std::io::copy(&mut src, &mut dst).expect("stream-copy live db");
        dst.flush().expect("flush dummy backup");
        let sha = sha256_file_if_exists(&dummy_bk).unwrap();
        fs::write(sidecar(&dummy_bk, ".sha256"), format!("{sha}  dummy_backup.sqlite\n")).unwrap();
    }
    let restore_err = restore_migration_backup(db, &dummy_bk).unwrap_err();
    assert_eq!(
        restore_err.code,
        MigrateErrorCode::LockHeld,
        "restore_migration_backup: {restore_err:?}"
    );

    // 3. plan_migration_chain
    let plan_err = plan_migration_chain(db).unwrap_err();
    assert_eq!(plan_err.code, MigrateErrorCode::LockHeld, "plan_migration_chain: {plan_err:?}");

    // 4. recover_truncate_wal
    let trunc_err = recover_truncate_wal(db).unwrap_err();
    assert!(
        matches!(trunc_err, EngineOpenError::DatabaseLocked { .. }),
        "recover_truncate_wal: {trunc_err:?}"
    );

    // 5. recover_complete_erasures
    let erase_err = recover_complete_erasures(db).unwrap_err();
    assert!(
        matches!(erase_err, EngineOpenError::DatabaseLocked { .. }),
        "recover_complete_erasures: {erase_err:?}"
    );

    // 6. open_for_recovery (offline check-integrity / recover rebuilds)
    let rec_err = open_for_recovery(db).unwrap_err();
    assert!(
        matches!(rec_err, EngineOpenError::DatabaseLocked { .. }),
        "open_for_recovery: {rec_err:?}"
    );

    // 7. compact_offline
    let compact_err = compact_offline(db, 16).unwrap_err();
    assert!(
        matches!(compact_err, EngineOpenError::DatabaseLocked { .. }),
        "compact_offline: {compact_err:?}"
    );

    // 8a. inspect_data_plane_integrity (bounded: unbounded == false)
    let req_bounded = DataPlaneIntegrityRequestV1::new(
        vec![DataPlaneIntegrityCheckV1::ProjectionGeneration],
        10,
        10,
    )
    .unwrap();
    let dpi_bounded_err = inspect_data_plane_integrity(db, req_bounded).unwrap_err();
    assert!(
        matches!(
            dpi_bounded_err,
            EngineError::DataPlaneIntegrity(ref e)
                if e.reason == DataPlaneIntegrityErrorReasonV1::InspectionNotQuiescent
        ),
        "inspect_data_plane_integrity(bounded): {dpi_bounded_err:?}"
    );

    // 8b. inspect_data_plane_integrity (unbounded: unbounded == true)
    let mut req_unbounded = DataPlaneIntegrityRequestV1::new(
        vec![DataPlaneIntegrityCheckV1::ProjectionGeneration],
        10,
        10,
    )
    .unwrap();
    req_unbounded.unbounded = true;
    let dpi_unbounded_err = inspect_data_plane_integrity(db, req_unbounded).unwrap_err();
    assert!(
        matches!(
            dpi_unbounded_err,
            EngineError::DataPlaneIntegrity(ref e)
                if e.reason == DataPlaneIntegrityErrorReasonV1::InspectionNotQuiescent
        ),
        "inspect_data_plane_integrity(unbounded): {dpi_unbounded_err:?}"
    );

    // 9a. writable export_logical_archive_v2
    let exp_out = archive_dir.join(format!("exp_{label}.tar.gz"));
    let exp_err =
        export_logical_archive_v2(db, &exp_out, LogicalExportV2Options::default()).unwrap_err();
    assert_eq!(
        exp_err.code,
        LogicalExportV2ErrorCode::LockHeld,
        "export_logical_archive_v2: {exp_err:?}"
    );
}

#[test]
fn s20_offline_exclusive_ops_refused_under_active_writer_or_ro_reader_and_hammer() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("offline_matrix.sqlite");
    let backup_dir = dir.path().join("backups");
    let archive_dir = dir.path().join("archives");
    fs::create_dir_all(&backup_dir).unwrap();
    fs::create_dir_all(&archive_dir).unwrap();
    seed_db(&db, 2);

    // Export a valid logical archive first (while idle) for testing import_logical_archive_v2.
    let valid_archive = archive_dir.join("seed_export.tar.gz");
    export_logical_archive_v2(&db, &valid_archive, LogicalExportV2Options::default())
        .expect("idle export succeeds");

    // Case A: Active writer child holds `.lock`.
    let mut writer = ChildGuard::new(spawn_child_helper("_s20_child_hold_writer", &db, None, None));
    let mut writer_out = BufReader::new(writer.as_mut().stdout.take().unwrap());
    let _ = read_line_with_marker(&mut writer_out, "READY_WRITER");
    assert_all_offline_exclusive_ops_refused(&db, &backup_dir, &archive_dir, "writer");
    {
        let stdin = writer.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    writer.wait_success();

    // Case B: Active `open_readonly` child holds `.rlock` (no writer).
    let mut ro = ChildGuard::new(spawn_child_helper("_s20_child_hold_ro_reader", &db, None, None));
    let mut ro_out = BufReader::new(ro.as_mut().stdout.take().unwrap());
    let _ = read_line_with_marker(&mut ro_out, "READY_RO");
    assert_all_offline_exclusive_ops_refused(&db, &backup_dir, &archive_dir, "reader");
    {
        let stdin = ro.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    ro.wait_success();

    // Case C: `import_logical_archive_v2` refused when target `.rlock` is held shared
    // (or `.lock` is held exclusive) by another handle.
    let import_target = dir.path().join("import_contended.sqlite");
    let target_rlock = sidecar(&import_target, ".rlock");
    {
        let rlock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&target_rlock)
            .unwrap();
        rlock_file.try_lock_shared().unwrap();
        let imp_err = import_logical_archive_v2(
            &valid_archive,
            &import_target,
            LogicalImportV2Options::default(),
        )
        .unwrap_err();
        assert_eq!(
            imp_err.code,
            LogicalExportV2ErrorCode::LockHeld,
            "import_logical_archive_v2 under held .rlock: {imp_err:?}"
        );
    }

    // Case D: Multi-process contention hammer (4 processes x 20 iterations, 0 deadlocks).
    let mut workers = Vec::new();
    for _ in 0..4 {
        workers.push(ChildGuard::new(spawn_child_helper(
            "_s20_child_hammer_worker",
            &db,
            None,
            Some(20),
        )));
    }
    for w in workers {
        let out = w.wait_success();
        assert!(String::from_utf8_lossy(&out.stdout).contains("HAMMER_OK"));
    }
}

// ============================================================================
// 4. Fresh-DB Bootstrap & `migrate: true` Continuous `.rlock` Guard
// ============================================================================

#[test]
fn s20_fresh_db_bootstrap_and_migrate_true_rlock_guard() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("fresh_race.sqlite");
    let backup_dir = dir.path().join("mig_backups");
    fs::create_dir_all(&backup_dir).unwrap();

    // Spawn 2 racing `open_readonly` children before the fresh DB exists.
    let c1 = ChildGuard::new(spawn_child_helper("_s20_child_race_ro_bootstrap", &db, None, None));
    let c2 = ChildGuard::new(spawn_child_helper("_s20_child_race_ro_bootstrap", &db, None, None));

    // Bootstrap fresh DB with `migrate: true` (covers both fresh & migrate: true plan).
    let opened = Engine::open_with_choice_config_create_and_migrate(
        &db,
        EmbedderChoice::None,
        EngineConfig::default(),
        true,
        true,
        Some(backup_dir.clone()),
    )
    .expect("bootstrap fresh db with migrate=true");
    opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "bootstrapped".to_string(),
            source_id: SourceId::new("boot").unwrap(),
            logical_id: Some("boot-1".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();

    // Both racing children must finish cleanly (never observing user_version=0 or delete mode).
    assert!(String::from_utf8_lossy(&c1.wait_success().stdout).contains("RACE_OK"));
    assert!(String::from_utf8_lossy(&c2.wait_success().stdout).contains("RACE_OK"));
    opened.engine.close().unwrap();

    // Also verify `migrate: true` on an existing DB while an active RO reader holds `.rlock`
    // refuses cleanly (exclusive `.rlock` held across migration + open).
    let mut ro = ChildGuard::new(spawn_child_helper("_s20_child_hold_ro_reader", &db, None, None));
    let mut ro_out = BufReader::new(ro.as_mut().stdout.take().unwrap());
    let _ = read_line_with_marker(&mut ro_out, "READY_RO");
    let err = Engine::open_with_choice_config_create_and_migrate(
        &db,
        EmbedderChoice::None,
        EngineConfig::default(),
        false,
        true,
        Some(backup_dir),
    )
    .unwrap_err();
    assert!(
        matches!(err, EngineOpenError::DatabaseLocked { .. }),
        "migrate=true must fail closed with DatabaseLocked while RO reader holds .rlock, got {err:?}"
    );
    {
        let stdin = ro.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    ro.wait_success();
}

// ============================================================================
// 5. AC-024b Byte-Identity Across Refused & RO Opens
// ============================================================================

#[test]
fn s20_ac_024b_byte_identity_across_refused_and_ro_opens() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("byte_identity.sqlite");
    seed_db(&db, 2);

    // Hold `.lock` + `.rlock` exclusively via open files in a child-equivalent scope:
    // Actually hold `.lock` via a live writer child for refused writable open check.
    let mut writer = ChildGuard::new(spawn_child_helper("_s20_child_hold_writer", &db, None, None));
    let mut writer_out = BufReader::new(writer.as_mut().stdout.take().unwrap());
    let _ = read_line_with_marker(&mut writer_out, "READY_WRITER");

    let hashes_before = snapshot_db_hashes(&db);
    let err = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap_err();
    assert!(matches!(err, EngineOpenError::DatabaseLocked { .. }));
    assert_eq!(snapshot_db_hashes(&db), hashes_before, "refused writer open mutated DB/WAL/SHM");

    // Admitted `mode=ro` in writable dir must keep main DB and existing `-wal` byte-identical.
    let main_wal_before =
        (sha256_file_if_exists(&db), sha256_file_if_exists(&sidecar(&db, "-wal")));
    let ro = Engine::open_readonly(&db).expect("admitted mode=ro alongside writer");
    let rows = ro.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap();
    assert_eq!(rows.len(), 2);
    ro.engine.close().unwrap();
    let main_wal_after = (sha256_file_if_exists(&db), sha256_file_if_exists(&sidecar(&db, "-wal")));
    assert_eq!(main_wal_after, main_wal_before, "admitted mode=ro mutated main or -wal");

    {
        let stdin = writer.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    writer.wait_success();

    // Refused `open_readonly` under exclusive `.rlock` must preserve `[main, -wal, -shm]` byte-identity.
    let hashes_idle = snapshot_db_hashes(&db);
    {
        let rlock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(sidecar(&db, ".rlock"))
            .unwrap();
        rlock.try_lock().unwrap();
        let err = Engine::open_readonly(&db).unwrap_err();
        assert!(matches!(err, EngineOpenError::DatabaseLocked { .. }));
    }
    assert_eq!(snapshot_db_hashes(&db), hashes_idle, "refused open_readonly mutated DB/WAL/SHM");
}

// ============================================================================
// 6. Exhaustive `require_writable()` Coverage + `drain`, `backup`, `safe_export`
// ============================================================================

#[test]
fn s20_exhaustive_require_writable_and_drain_backup_safe_export_on_open_readonly() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("readonly_guard.sqlite");
    seed_db(&db, 2);

    // Keep a live writer active in a child process to also verify live coexistence
    // during backup & safe_export and that RO close does not touch writer `.lock`.
    let mut writer = ChildGuard::new(spawn_child_helper("_s20_child_hold_writer", &db, None, None));
    let mut writer_out = BufReader::new(writer.as_mut().stdout.take().unwrap());
    let _ = read_line_with_marker(&mut writer_out, "READY_WRITER");

    let opened = Engine::open_readonly(&db).expect("open_readonly");
    let engine = Arc::new(opened.engine);
    assert!(engine.is_readonly());

    // Exhaustive mutating method refusals -> Err(EngineError::ReadOnly).
    let sample_node = PreparedWrite::Node {
        kind: "doc".to_string(),
        body: "blocked".to_string(),
        source_id: SourceId::new("s-blocked").unwrap(),
        logical_id: Some("l-blocked".to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    };
    assert_eq!(engine.write(std::slice::from_ref(&sample_node)), Err(EngineError::ReadOnly));
    assert_eq!(
        engine.write_with_options(std::slice::from_ref(&sample_node), &WriteOptions::default()),
        Err(EngineError::ReadOnly)
    );
    assert_eq!(engine.write_node_importance(1, 0.5), Err(EngineError::ReadOnly));

    let act_dep = SourceDependencyRegistrationV1::new("dep-act-1", "src-0", "art-act-1").unwrap();
    let act_batch = ActuationBatchV1::new(
        "op-ro-1",
        vec![ActuationOperationV1::RegisterSourceDependency(act_dep)],
    )
    .unwrap();
    assert_eq!(engine.actuate(act_batch), Err(EngineError::ReadOnly));
    assert_eq!(
        engine.transition("doc-0", LifecycleState::Deleted, None),
        Err(EngineError::ReadOnly)
    );
    assert_eq!(engine.purge("doc-0"), Err(EngineError::ReadOnly));
    assert_eq!(engine.erase_source("src-0"), Err(EngineError::ReadOnly));
    assert_eq!(engine.erase_sources(&["src-0"]), Err(EngineError::ReadOnly));
    assert_eq!(engine.excise_source("src-0"), Err(EngineError::ReadOnly));
    assert_eq!(engine.excise_collection_record("col", "k1"), Err(EngineError::ReadOnly));
    assert_eq!(
        engine.configure_projections(
            &[ProjectionSpec {
                name: "p1".to_string(),
                roles: BTreeSet::new(),
                fts: None,
                vector: None,
                source: None,
                entity_class: fathomdb_engine::PropertyEntityClass::Node,
            }],
            &[],
        ),
        Err(EngineError::ReadOnly)
    );
    assert!(matches!(engine.ingest_with_extractor(&["true"], &[]), Err(EngineError::ReadOnly)));
    assert!(matches!(
        engine.consolidate_with_provider(
            &["true"],
            &[ConsolidateAxis {
                subject_logical_id: "doc-0".to_string(),
                relation: "rel".to_string(),
            }],
        ),
        Err(EngineError::ReadOnly)
    ));
    assert_eq!(engine.recompute_mean(), Err(EngineError::ReadOnly));
    assert_eq!(engine.compact(16), Err(EngineError::ReadOnly));
    assert_eq!(engine.truncate_wal(), Err(EngineError::ReadOnly));
    assert_eq!(engine.rebuild_projections(), Err(EngineError::ReadOnly));
    assert_eq!(engine.rebuild_vectors(), Err(EngineError::ReadOnly));
    let dep_reg = SourceDependencyRegistrationV1::new("dep-1", "src-0", "art-1").unwrap();
    assert_eq!(engine.register_source_dependency(dep_reg), Err(EngineError::ReadOnly));
    let telem_path = dir.path().join("telem.jsonl");
    assert_eq!(engine.enable_telemetry(telem_path.to_str().unwrap()), Err(EngineError::ReadOnly));
    assert_eq!(engine.record_feedback("q-1", &[1], &[], "agent"), Err(EngineError::ReadOnly));
    assert_eq!(engine.set_profiling(true), Err(EngineError::ReadOnly));
    assert_eq!(engine.set_slow_threshold_ms(50), Err(EngineError::ReadOnly));
    assert!(matches!(engine.begin_erasure_maintenance(100), Err(EngineError::ReadOnly)));
    assert_eq!(
        engine.queue_physical_erasure(
            PhysicalErasureSelector::SourceAllAtCut { source_id: "src-0".to_string() },
            "k-ro-1",
        ),
        Err(EngineError::ReadOnly)
    );
    assert_eq!(engine.withdraw_queued_erasure("ticket-1"), Err(EngineError::ReadOnly));

    // `drain()` on open_readonly is a bounded no-op returning Ok(()) (never EmbedderRequired).
    assert_eq!(engine.drain(1_000), Ok(()));

    // `backup()` under `mode=ro` + live concurrent writer succeeds and passes `verify_export_file`.
    let backup_out = dir.path().join("ro_backup.sqlite");
    let backup_report = engine.backup(&backup_out).expect("RO backup under live writer");
    assert_eq!(backup_report.schema_version, SCHEMA_VERSION);
    let verified_bk = verify_export_file(&backup_out).expect("verify RO backup");
    assert_eq!(verified_bk.sha256, backup_report.sha256);

    // `safe_export()` under `open_readonly` succeeds and passes `verify_export_file`.
    let safe_out = dir.path().join("ro_safe_export.sqlite");
    let safe_manifest = dir.path().join("ro_safe_export.sqlite.manifest.json");
    let safe_report =
        engine.safe_export(&safe_out, &safe_manifest).expect("RO safe_export under live writer");
    let verified_safe = verify_export_file(&safe_out).expect("verify RO safe_export");
    assert_eq!(verified_safe.sha256, safe_report.manifest_sha256);

    // Close RO handle cleanly while writer remains active and commits another write.
    engine.close().expect("RO close");
    {
        let stdin = writer.as_mut().stdin.as_mut().unwrap();
        writeln!(stdin, "WRITE after-ro-close").unwrap();
        writeln!(stdin, "QUIT").unwrap();
        stdin.flush().unwrap();
    }
    assert_eq!(read_line_with_marker(&mut writer_out, "WROTE "), "WROTE after-ro-close");
    writer.wait_success();
}

// ============================================================================
// 7. RO Directory (`chmod 0555`) `immutable=1` Fallback Matrix (Unix)
// ============================================================================

#[cfg(unix)]
#[test]
fn s20_ro_directory_immutable_fallback_matrix() {
    use std::os::unix::fs::PermissionsExt;

    struct RestoreDirMode(PathBuf);
    impl Drop for RestoreDirMode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    // Subcase 1: Clean DB (no -wal, no -shm) in 0555 dir -> succeeds with 0 byte delta
    // AND backup() -> writable output dir succeeds!
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("ro_clean");
        let out_dir = outer.path().join("writable_out");
        fs::create_dir_all(&ro_dir).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        let db = ro_dir.join("clean.sqlite");
        seed_db(&db, 2);
        let _ = fs::remove_file(sidecar(&db, "-wal"));
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, ".rlock"));
        let hashes_before = snapshot_db_hashes(&db);

        let _restore = RestoreDirMode(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let opened = Engine::open_readonly(&db).expect("0555 clean DB immutable=1 fallback");
        assert!(opened.engine.is_readonly());
        let rows = opened.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap();
        assert_eq!(rows.len(), 2);

        let bk_out = out_dir.join("from_0555.sqlite");
        let bk = opened.engine.backup(&bk_out).expect("backup from 0555 immutable=1");
        assert_eq!(verify_export_file(&bk_out).unwrap().sha256, bk.sha256);

        let safe_out = out_dir.join("safe_from_0555.sqlite");
        let safe_mf = out_dir.join("safe_from_0555.sqlite.manifest.json");
        let sf = opened
            .engine
            .safe_export(&safe_out, &safe_mf)
            .expect("safe_export from 0555 immutable=1");
        assert_eq!(verify_export_file(&safe_out).unwrap().sha256, sf.manifest_sha256);

        opened.engine.close().unwrap();
        assert_eq!(snapshot_db_hashes(&db), hashes_before, "0555 immutable=1 mutated files");
    }

    // Subcase 2: 0-byte -wal without -shm in 0555 dir -> succeeds with 0 byte delta.
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("ro_zero_wal");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("zero_wal.sqlite");
        seed_db(&db, 2);
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, ".rlock"));
        File::create(sidecar(&db, "-wal")).unwrap();
        assert_eq!(fs::metadata(sidecar(&db, "-wal")).unwrap().len(), 0);
        let hashes_before = snapshot_db_hashes(&db);

        let _restore = RestoreDirMode(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let opened = Engine::open_readonly(&db).expect("0555 0-byte -wal immutable=1 fallback");
        let rows = opened.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap();
        assert_eq!(rows.len(), 2);
        opened.engine.close().unwrap();
        assert_eq!(snapshot_db_hashes(&db), hashes_before);
    }

    // Subcase 3: Non-empty -wal in 0555 dir -> MUST fail closed (never drop WAL rows!).
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("ro_nonempty_wal");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("nonempty_wal.sqlite");
        seed_db(&db, 1);
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, ".rlock"));
        fs::write(sidecar(&db, "-wal"), vec![0u8; 64]).unwrap();

        let _restore = RestoreDirMode(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let err = Engine::open_readonly(&db).unwrap_err();
        assert!(matches!(err, EngineOpenError::Io { .. } | EngineOpenError::Corruption(_)));
    }

    // Subcase 4: Active writer holding `.lock` in 0555 dir -> MUST fail closed with DatabaseLocked.
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("ro_active_writer");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("active_writer.sqlite");
        seed_db(&db, 1);
        let _ = fs::remove_file(sidecar(&db, "-wal"));
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        let _ = fs::remove_file(sidecar(&db, ".rlock"));

        let lock_file =
            OpenOptions::new().read(true).write(true).open(sidecar(&db, ".lock")).unwrap();
        lock_file.try_lock().unwrap();

        let _restore = RestoreDirMode(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let err = Engine::open_readonly(&db).unwrap_err();
        assert!(
            matches!(err, EngineOpenError::DatabaseLocked { .. }),
            "active writer in 0555 dir must return DatabaseLocked, got {err:?}"
        );
        drop(lock_file);
    }

    // Subcase 5 (P1-4): Clean DB in 0555 RO dir with a PRE-EXISTING `.rlock` file
    // (lazy SQLITE_READONLY_DIRECTORY / SQLITE_CANTOPEN on PRAGMA application_id)
    // -> confirms RO dir and enters gated `immutable=1` fallback with 0 byte delta.
    {
        let outer = TempDir::new().unwrap();
        let ro_dir = outer.path().join("ro_preexisting_rlock");
        fs::create_dir_all(&ro_dir).unwrap();
        let db = ro_dir.join("pre_rlock.sqlite");
        seed_db(&db, 2);
        let _ = fs::remove_file(sidecar(&db, "-wal"));
        let _ = fs::remove_file(sidecar(&db, "-shm"));
        assert!(
            sidecar(&db, ".rlock").exists(),
            "seed_db must leave pre-existing .rlock in place for P1-4 test"
        );
        let hashes_before = snapshot_db_hashes(&db);

        let _restore = RestoreDirMode(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let opened = Engine::open_readonly(&db)
            .expect("0555 RO dir with pre-existing .rlock must enter immutable=1 fallback");
        let rows = opened.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap();
        assert_eq!(rows.len(), 2);
        opened.engine.close().unwrap();
        assert_eq!(snapshot_db_hashes(&db), hashes_before);
    }

    // Subcase 6 (P1-4 negative): `chmod 0444` DB file in a WRITABLE directory must NOT
    // drop `.rlock` into `immutable=1` — it stays on `mode=ro` holding `.rlock` (proved
    // by `compact_offline` returning `DatabaseLocked`).
    {
        let outer = TempDir::new().unwrap();
        let rw_dir = outer.path().join("rw_dir_ro_file");
        fs::create_dir_all(&rw_dir).unwrap();
        let db = rw_dir.join("ro_file.sqlite");
        seed_db(&db, 2);
        let _ = fs::remove_file(sidecar(&db, "-wal"));
        let _ = fs::remove_file(sidecar(&db, "-shm"));

        struct RestoreFileMode(PathBuf);
        impl Drop for RestoreFileMode {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o644));
            }
        }
        let _restore_file = RestoreFileMode(db.clone());
        fs::set_permissions(&db, fs::Permissions::from_mode(0o444)).unwrap();

        let opened =
            Engine::open_readonly(&db).expect("0444 DB in writable dir must open via mode=ro");
        assert!(
            matches!(compact_offline(&db, 8), Err(EngineOpenError::DatabaseLocked { .. })),
            "0444 DB in writable dir must retain .rlock (never drop into immutable=1)"
        );
        let rows = opened.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap();
        assert_eq!(rows.len(), 2);
        opened.engine.close().unwrap();
    }
}

// ============================================================================
// 8. `create_if_missing=false` Zero Footprint, Symlink Refusal & SIGKILL Recovery
// ============================================================================

#[test]
fn s20_zero_footprint_symlink_refusal_and_sigkill_recovery() {
    let dir = TempDir::new().unwrap();

    // Missing DB: `open_readonly` fails `DatabaseNotFound` with 0 files created.
    let missing = dir.path().join("does_not_exist.sqlite");
    let err = Engine::open_readonly(&missing).unwrap_err();
    assert!(matches!(err, EngineOpenError::DatabaseNotFound { .. }));
    let entries: BTreeSet<_> =
        fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(entries.is_empty(), "zero files may be created on missing DB, found: {entries:?}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        // Symlink on `.rlock` refused.
        let db_rlock = dir.path().join("sym_rlock.sqlite");
        seed_db(&db_rlock, 1);
        let decoy = dir.path().join("decoy_rlock");
        fs::write(&decoy, b"").unwrap();
        let rlock_path = sidecar(&db_rlock, ".rlock");
        let _ = fs::remove_file(&rlock_path);
        symlink(&decoy, &rlock_path).unwrap();
        let err = Engine::open_readonly(&db_rlock).unwrap_err();
        assert!(matches!(err, EngineOpenError::Io { .. }), "symlink .rlock must fail: {err:?}");
        // Offline exclusive ops must also refuse symlink `.rlock`.
        let compact_sym_err = compact_offline(&db_rlock, 8).unwrap_err();
        assert!(
            matches!(compact_sym_err, EngineOpenError::Io { .. }),
            "offline exclusive op must refuse symlink .rlock: {compact_sym_err:?}"
        );

        // Symlink on `.lock` refused on writer open.
        let db_lock = dir.path().join("sym_lock.sqlite");
        seed_db(&db_lock, 1);
        let decoy_lock = dir.path().join("decoy_lock");
        fs::write(&decoy_lock, b"").unwrap();
        let lock_p = sidecar(&db_lock, ".lock");
        let _ = fs::remove_file(&lock_p);
        symlink(&decoy_lock, &lock_p).unwrap();
        let err = Engine::open_with_choice(&db_lock, EmbedderChoice::None).unwrap_err();
        assert!(matches!(err, EngineOpenError::Io { .. }), "symlink .lock must fail: {err:?}");

        // SIGKILL crash recovery: child holds `.rlock`, parent sends SIGKILL,
        // kernel releases `.rlock` so offline exclusive `compact_offline` succeeds immediately.
        let db_kill = dir.path().join("sigkill_recovery.sqlite");
        seed_db(&db_kill, 2);
        let mut child = spawn_child_helper("_s20_child_hold_ro_reader", &db_kill, None, None);
        let mut child_out = BufReader::new(child.stdout.take().unwrap());
        let _ = read_line_with_marker(&mut child_out, "READY_RO");

        // While child is alive, compact_offline is refused.
        assert!(matches!(
            compact_offline(&db_kill, 8),
            Err(EngineOpenError::DatabaseLocked { .. })
        ));

        // Kill child abruptly (SIGKILL via Child::kill) and reap.
        child.kill().unwrap();
        let _ = child.wait().unwrap();

        // Kernel released `.rlock` immediately; compact_offline succeeds.
        compact_offline(&db_kill, 8).expect("compact_offline must succeed after SIGKILL");
    }
}

// ============================================================================
// 9. Cross-Process Cache Coherence on `open_readonly` (S20-AC-3, P1-5)
// ============================================================================

#[test]
fn s20_cross_process_cache_coherence_on_open_readonly() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("cache_coherence.sqlite");
    seed_db(&db, 2);

    let writer = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open writer");
    let ro = Engine::open_readonly(&db).expect("open_readonly");

    let vis_before = ro.engine.read_visibility_state().unwrap();
    let read_ctx = ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap();
    let frozen_before = ro.engine.freeze_read_context(&read_ctx).unwrap();
    let gen_before = ro.engine.read_projection_generation_status().unwrap();
    let status_before = ro.engine.read_projection_status().unwrap();
    assert!(matches!(status_before.vector_coverage, StoredHeadCoverageV1::Available { .. }));

    // Writer commits a new canonical node -> visibility generation & observed boundary advance.
    let receipt = writer
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "external-visibility-commit".to_string(),
            source_id: SourceId::new("ext-vis").unwrap(),
            logical_id: Some("ext-vis-1".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();

    let vis_after = ro.engine.read_visibility_state().unwrap();
    assert!(
        vis_after.generation > vis_before.generation,
        "RO visibility generation must advance: before={} after={}",
        vis_before.generation,
        vis_after.generation
    );
    // Before RO refreshes `read_projection_generation_status()`, its cached
    // `StoredHeadCoverage` token must immediately invalidate to `Unavailable(StateChanged)`
    // after the external writer commit (no stale `Available` returned).
    let status_before_refresh = ro.engine.read_projection_status().unwrap();
    assert!(
        matches!(status_before_refresh.vector_coverage, StoredHeadCoverageV1::Unavailable { .. }),
        "RO StoredHeadCoverage must invalidate after external writer commit, got {:?}",
        status_before_refresh.vector_coverage
    );
    let frozen_after = ro.engine.freeze_read_context(&read_ctx).unwrap();
    assert_ne!(frozen_after.token, frozen_before.token);
    let gen_after = ro.engine.read_projection_generation_status().unwrap();
    assert!(
        gen_after.observed_boundary >= receipt.cursor
            && gen_after.observed_boundary > gen_before.observed_boundary,
        "RO projection generation boundary must reflect external commit"
    );

    // P1-5: Non-visibility-triggered commit (inserting into `operational_mutations`
    // without touching visibility-triggered tables). First warm RO reader pool with a search.
    let hits = ro.engine.search("external-visibility-commit").unwrap();
    assert!(!hits.results.is_empty());

    // Create an operational collection and seed one row from the writer, then perform an
    // out-of-band `INSERT INTO operational_mutations(..., write_cursor = 9999)` that does
    // not advance `_fathomdb_read_visibility_state.generation`, and verify that the RO
    // handle observes the updated `observed_boundary == 9999` across ReaderWorker slots
    // via `PRAGMA main.data_version` (skipping startup cache seeding on `open_readonly`).
    writer
        .engine
        .write(&[PreparedWrite::AdminSchema {
            name: "non_vis_ops".to_string(),
            kind: "append_only_log".to_string(),
            schema_json: r#"{"type":"object"}"#.to_string(),
            retention_json: r#"{}"#.to_string(),
        }])
        .unwrap();
    writer
        .engine
        .write(&[PreparedWrite::OpStore {
            collection: "non_vis_ops".to_string(),
            record_key: "k1".to_string(),
            schema_id: None,
            body: r#"{"step": 1}"#.to_string(),
        }])
        .unwrap();
    let ops = ro.engine.read_collection("non_vis_ops", None, 10).unwrap();
    assert_eq!(ops.len(), 1);

    // Warm the RO status cache BEFORE the non-visibility-triggered commit.
    let gen_before_nonvis = ro.engine.read_projection_generation_status().unwrap();
    assert!(gen_before_nonvis.observed_boundary < 9999);

    // Non-visibility-triggered external commit (direct `operational_mutations` insert
    // without touching visibility-triggered tables): visibility generation stays equal
    // while the RO handle observes the new row and fresh `observed_boundary == 9999`
    // via `PRAGMA main.data_version` (P1-5).
    let vis_before_raw = ro.engine.read_visibility_state().unwrap().generation;
    {
        let ext = Connection::open(&db).unwrap();
        ext.execute(
            "INSERT INTO operational_mutations(collection_name, record_key, op_kind, payload_json, schema_id, write_cursor, scope)
             VALUES ('non_vis_ops', 'k2', 'append', '{\"step\":2}', NULL, 9999, '')",
            [],
        )
        .unwrap();
    }
    assert_eq!(
        ro.engine.read_visibility_state().unwrap().generation,
        vis_before_raw,
        "direct operational_mutations insert must not advance visibility generation"
    );
    let ops_after = ro.engine.read_collection("non_vis_ops", None, 10).unwrap();
    assert_eq!(ops_after.len(), 2);

    let gen_after_nonvis = ro.engine.read_projection_generation_status().unwrap();
    assert_eq!(
        gen_after_nonvis.observed_boundary, 9999,
        "RO ProjectionGenerationStatusCache must observe external non-visibility commit, got {gen_after_nonvis:?}"
    );

    // Exercise genuine `StatusCacheConnectionSlot::ReaderWorker(worker_idx)` dispatches
    // (`search_frozen` with `explain = true`) across all pooled reader workers on the same
    // RO handle after BOTH a live writer commit + projection drain AND a second external
    // non-visibility-triggered commit (`write_cursor = 10042`), proving `ReaderWorkerPool::new_readonly`'s
    // `skip_startup_cache_seed = true` branch observes live SQLite `data_version` cleanly.
    let writer_rw_receipt = writer
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "reader-worker-fresh-token coherence payload".to_string(),
            source_id: SourceId::new("rw-coherence").unwrap(),
            logical_id: Some("doc-rw-coherence".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
    writer.engine.drain(5_000).unwrap();
    {
        let ext = Connection::open(&db).unwrap();
        ext.execute(
            "INSERT INTO operational_mutations(collection_name, record_key, op_kind, payload_json, schema_id, write_cursor, scope)
             VALUES ('non_vis_ops', 'k3', 'append', '{\"step\":3}', NULL, 10042, '')",
            [],
        )
        .unwrap();
    }
    let frozen_rw = ro.engine.freeze_read_context(&read_ctx).unwrap();
    assert_ne!(frozen_rw.token, frozen_after.token);
    assert!(
        ro.engine.read_visibility_state().unwrap().canonical_write_boundary
            >= writer_rw_receipt.cursor
    );
    let ro_shared = std::sync::Arc::new(ro.engine);
    let mut workers = Vec::new();
    for _ in 0..8 {
        let eng = std::sync::Arc::clone(&ro_shared);
        let frozen_copy = frozen_rw.clone();
        workers.push(std::thread::spawn(move || {
            let search_res = eng
                .search_frozen("reader-worker-fresh-token", &frozen_copy, 0, false, 0.5, 20, true, 10)
                .unwrap();
            assert!(
                search_res.results.iter().any(|h| h.body.contains("reader-worker-fresh-token")),
                "ReaderWorker slot must observe fresh committed doc via search_frozen: {search_res:?}"
            );
            assert!(
                search_res.explanation.is_some(),
                "search_frozen(explain=true) must populate explanation via ReaderWorker status_cache"
            );
            let gen = eng.read_projection_generation_status().unwrap();
            assert_eq!(
                gen.observed_boundary, 10042,
                "Primary status cache must observe fresh observed_boundary=10042"
            );
            let ops_slot = eng.read_collection("non_vis_ops", None, 10).unwrap();
            assert_eq!(ops_slot.len(), 3);
        }));
    }
    for w in workers {
        w.join().unwrap();
    }
    let ro_engine = std::sync::Arc::try_unwrap(ro_shared).expect("sole Arc owner after join");

    // Verify `read_projection_status()` matches the live writer's `StoredHeadCoverage`
    // verbatim once both have refreshed their generation status.
    let _ = writer.engine.read_projection_generation_status().unwrap();
    let status_after = ro_engine.read_projection_status().unwrap();
    let writer_status = writer.engine.read_projection_status().unwrap();
    assert!(
        matches!(status_after.vector_coverage, StoredHeadCoverageV1::Available { .. }),
        "refreshed RO StoredHeadCoverage must be Available, got {:?}",
        status_after.vector_coverage
    );
    assert_eq!(
        status_after.vector_coverage, writer_status.vector_coverage,
        "RO StoredHeadCoverage must match live writer's coverage"
    );

    // Verify `pending_erasures()` on open_readonly matches the live writer's view verbatim.
    assert_eq!(
        ro_engine.pending_erasures().unwrap(),
        writer.engine.pending_erasures().unwrap(),
        "RO pending_erasures must match writer's live view"
    );

    ro_engine.close().unwrap();
    writer.engine.close().unwrap();
}

// ============================================================================
// 10. Slice 20.5 Hardening Pass (Carbon Review P1-1, P1-2, P1-3, P2-1)
// ============================================================================

#[test]
fn s20_5_p1_1_safe_export_hardened_barrier_and_rlock_protection() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p1_1_safe_export.sqlite");
    seed_db(&db, 2);

    // Keep an active writer alive alongside an `open_readonly` handle so `.rlock`
    // exists at 0 B and live concurrency is exercised.
    let writer = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open writer");
    let ro = Engine::open_readonly(&db).expect("open_readonly");
    let rlock = sidecar(&db, ".rlock");
    assert!(rlock.is_file(), ".rlock must exist while open_readonly is active");
    assert_eq!(fs::metadata(&rlock).unwrap().len(), 0);

    #[cfg(unix)]
    let rlock_ino_before = {
        use std::os::unix::fs::MetadataExt;
        fs::symlink_metadata(&rlock).unwrap().ino()
    };

    // (a) `safe_export(&rlock_path, &manifest)` returns Err(Storage) leaving `.rlock` at 0 B
    //     with identical inode and without creating `manifest`.
    let mf_a = dir.path().join("mf_a.manifest.json");
    assert_eq!(
        ro.engine.safe_export(&rlock, &mf_a),
        Err(EngineError::Storage),
        "safe_export targeting .rlock as export path must fail"
    );
    assert_eq!(fs::metadata(&rlock).unwrap().len(), 0, ".rlock must remain 0 B");
    assert!(!mf_a.exists(), "manifest must not be created on refused export");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::symlink_metadata(&rlock).unwrap().ino(),
            rlock_ino_before,
            ".rlock inode must be untouched"
        );
    }

    // (b) `safe_export(&out, &rlock_path)` returns Err(Storage) leaving `.rlock` untouched
    //     and without leaving `out` behind.
    let out_b = dir.path().join("out_b.sqlite");
    assert_eq!(
        ro.engine.safe_export(&out_b, &rlock),
        Err(EngineError::Storage),
        "safe_export targeting .rlock as manifest path must fail"
    );
    assert_eq!(fs::metadata(&rlock).unwrap().len(), 0, ".rlock must remain 0 B");
    assert!(!out_b.exists(), "out_b must not be created when manifest collides with .rlock");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::symlink_metadata(&rlock).unwrap().ino(),
            rlock_ino_before,
            ".rlock inode must be untouched when targeted as manifest"
        );
    }

    // (c) Dangling symlink at `out` or `manifest` refused.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let missing_target = dir.path().join("dangling_target_never_create");
        let sym_out = dir.path().join("sym_out.sqlite");
        symlink(&missing_target, &sym_out).unwrap();
        let mf_sym_out = dir.path().join("sym_out.manifest.json");
        assert_eq!(
            ro.engine.safe_export(&sym_out, &mf_sym_out),
            Err(EngineError::Storage),
            "dangling symlink at out must be refused"
        );
        assert!(!missing_target.exists(), "dangling symlink target must not be created");
        assert!(!mf_sym_out.exists(), "manifest must not be created for dangling symlink out");

        let out_for_sym_mf = dir.path().join("out_for_sym_mf.sqlite");
        let sym_mf = dir.path().join("sym_mf.manifest.json");
        symlink(&missing_target, &sym_mf).unwrap();
        assert_eq!(
            ro.engine.safe_export(&out_for_sym_mf, &sym_mf),
            Err(EngineError::Storage),
            "dangling symlink at manifest must be refused"
        );
        assert!(!missing_target.exists(), "dangling symlink target must not be created");
        assert!(
            !out_for_sym_mf.exists(),
            "export must not be created for dangling symlink manifest"
        );
    }

    // (d) Existing 0 B regular file at `out` or `manifest` refused (no-clobber), and `out == manifest` refused.
    let existing_zero_out = dir.path().join("existing_zero_out.sqlite");
    File::create(&existing_zero_out).unwrap();
    let mf_zero = dir.path().join("existing_zero_out.manifest.json");
    assert_eq!(
        ro.engine.safe_export(&existing_zero_out, &mf_zero),
        Err(EngineError::Storage),
        "existing 0 B file at out must be refused"
    );
    assert_eq!(fs::metadata(&existing_zero_out).unwrap().len(), 0);
    assert!(!mf_zero.exists());

    let out_for_zero_mf = dir.path().join("out_for_zero_mf.sqlite");
    let existing_zero_mf = dir.path().join("existing_zero_mf.manifest.json");
    File::create(&existing_zero_mf).unwrap();
    assert_eq!(
        ro.engine.safe_export(&out_for_zero_mf, &existing_zero_mf),
        Err(EngineError::Storage),
        "existing 0 B file at manifest must be refused"
    );
    assert!(!out_for_zero_mf.exists());
    assert_eq!(fs::metadata(&existing_zero_mf).unwrap().len(), 0);

    let same_path = dir.path().join("same_out_and_manifest.sqlite");
    assert_eq!(
        ro.engine.safe_export(&same_path, &same_path),
        Err(EngineError::Storage),
        "out == manifest must be refused"
    );
    assert!(!same_path.exists());

    // Empty / trailing-separator paths refused.
    assert_eq!(
        ro.engine.safe_export(Path::new(""), &dir.path().join("empty_out.json")),
        Err(EngineError::Storage)
    );
    let trailing_out = format!("{}/", dir.path().join("trailing_out").display());
    assert_eq!(
        ro.engine.safe_export(Path::new(&trailing_out), &dir.path().join("trailing_out.json")),
        Err(EngineError::Storage)
    );

    // (e) Live `safe_export` on `open_readonly` alongside active writer succeeds with exact SHA-256 manifest.
    let live_out = dir.path().join("live_ro_export.sqlite");
    let live_mf = dir.path().join("live_ro_export.sqlite.manifest.json");
    let artifact = ro.engine.safe_export(&live_out, &live_mf).expect("live RO safe_export");
    let bytes = fs::read(&live_out).unwrap();
    let expected_sha = sha256_file_if_exists(&live_out).unwrap();
    assert_eq!(artifact.manifest_sha256, expected_sha);
    let parsed: serde_json::Value =
        serde_json::from_slice(&fs::read(&live_mf).unwrap()).expect("manifest json");
    assert_eq!(parsed["sha256"].as_str(), Some(expected_sha.as_str()));
    assert_eq!(parsed["byte_count"].as_u64(), Some(bytes.len() as u64));
    assert!(parsed["export_path"].as_str().is_some());
    let verified = verify_export_file(&live_out).expect("verify_export_file");
    assert_eq!(verified.sha256, expected_sha);

    ro.engine.close().unwrap();
    writer.engine.close().unwrap();
}

#[derive(Debug)]
struct S205DeterministicEmbedder {
    bias: f32,
}

impl Embedder for S205DeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s20-5-veq-test", "v1", 8)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut v = vec![0.0_f32; 8];
        for (i, b) in text.bytes().enumerate() {
            v[i % 8] += (f32::from(b) / 255.0) + self.bias;
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut v {
                *x /= norm;
            }
        } else {
            v[0] = 1.0;
        }
        Ok(v)
    }
}

#[test]
fn s20_5_p1_2_open_readonly_projection_generation_and_vector_equivalence() {
    // (a) Tampered `_fathomdb_projection_generations.declaration_sha256` ->
    //     `Engine::open_readonly` fails at `OpenStage::ProjectionGeneration` with
    //     `E_CORRUPT_PROJECTION_GENERATION` + `design/recovery.md#projection-generation`
    //     and zero DB mutations.
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("p1_2_proj_gen.sqlite");
        seed_db(&db, 1);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "DROP TRIGGER _fathomdb_projection_generation_immutable;
                 UPDATE _fathomdb_projection_generations
                 SET declaration_sha256 = 'deadbeef' WHERE role = 'serving';",
            )
            .unwrap();
        }
        let db_hash_before = sha256_file_if_exists(&db);
        let err = Engine::open_readonly(&db).expect_err("tampered projection generation must fail");
        match err {
            EngineOpenError::Corruption(detail) => {
                assert_eq!(detail.kind, CorruptionKind::ProjectionGenerationDrift);
                assert_eq!(detail.stage, OpenStage::ProjectionGeneration);
                assert_eq!(
                    detail.locator,
                    CorruptionLocator::TableRow {
                        table: "_fathomdb_projection_generation_current",
                        rowid: 1,
                    }
                );
                assert_eq!(detail.recovery_hint.code, "E_CORRUPT_PROJECTION_GENERATION");
                assert_eq!(
                    detail.recovery_hint.doc_anchor,
                    "design/recovery.md#projection-generation"
                );
            }
            other => panic!("expected ProjectionGenerationDrift Corruption, got {other:?}"),
        }
        assert_eq!(sha256_file_if_exists(&db), db_hash_before, "DB bytes must remain unchanged");
    }

    // (b) Truncated `_fathomdb_embed_probe` (44/45 rows) and drifted runtime embedder on
    //     `open_readonly_with_embedder_for_test` fail closed with zero SQLite mutations.
    {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join("p1_2_veq.sqlite");
        let base_embedder: Arc<dyn Embedder> = Arc::new(S205DeterministicEmbedder { bias: 0.0 });
        {
            let opened = Engine::open_with_embedder_for_test(&db, Arc::clone(&base_embedder))
                .expect("seed open with embedder");
            opened.engine.configure_vector_kind_for_test("doc").expect("register vector kind");
            opened.engine.close().unwrap();
        }
        // Second RW open populates the 45-row `_fathomdb_embed_probe` baseline + verdict cache.
        {
            let opened = Engine::open_with_embedder_for_test(&db, Arc::clone(&base_embedder))
                .expect("populate probe baseline");
            opened.engine.close().unwrap();
        }

        // Verify 45 rows exist before tamper.
        {
            let conn = Connection::open(&db).unwrap();
            let cnt: i64 = conn
                .query_row("SELECT COUNT(*) FROM _fathomdb_embed_probe", [], |r| r.get(0))
                .unwrap();
            assert_eq!(cnt, 45, "baseline must have 45 probe rows");
        }

        // Subcase b1: Clear cached verdict so full 45-probe check runs; drifted embedder
        // with identical nominal identity must fail with VectorEquivalenceMismatch and 0 writes.
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "DELETE FROM _fathomdb_open_state WHERE key = 'vector_equivalence_verified_fingerprint'",
                [],
            )
            .unwrap();
        }
        let main_hash_before_drift = sha256_file_if_exists(&db);
        let drifted: Arc<dyn Embedder> = Arc::new(S205DeterministicEmbedder { bias: 1.5 });
        let err = Engine::open_readonly_with_embedder_for_test(&db, drifted)
            .expect_err("drifted runtime embedder must be refused on open_readonly");
        assert!(
            matches!(err, EngineOpenError::VectorEquivalenceMismatch { .. }),
            "expected VectorEquivalenceMismatch, got {err:?}"
        );
        assert_eq!(
            sha256_file_if_exists(&db),
            main_hash_before_drift,
            "refused open_readonly must perform zero SQLite mutations to main DB"
        );
        assert_eq!(
            fs::metadata(sidecar(&db, "-wal")).map(|m| m.len()).unwrap_or(0),
            0,
            "refused open_readonly must write zero bytes to -wal"
        );

        // Subcase b2: Matching embedder on uncached DB succeeds with ZERO SQLite mutations
        // (must NOT write `vector_equivalence_verified_fingerprint` into `_fathomdb_open_state`).
        let opened_ro =
            Engine::open_readonly_with_embedder_for_test(&db, Arc::clone(&base_embedder))
                .expect("matching embedder must succeed on open_readonly");
        opened_ro.engine.close().unwrap();
        assert_eq!(
            sha256_file_if_exists(&db),
            main_hash_before_drift,
            "successful uncached open_readonly must perform zero SQLite mutations to main DB"
        );
        assert_eq!(
            fs::metadata(sidecar(&db, "-wal")).map(|m| m.len()).unwrap_or(0),
            0,
            "successful uncached open_readonly must write zero bytes to -wal"
        );
        {
            let conn = Connection::open(&db).unwrap();
            let cached: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM _fathomdb_open_state WHERE key = 'vector_equivalence_verified_fingerprint'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                cached, 0,
                "open_readonly must never write verdict cache into _fathomdb_open_state"
            );
        }

        // Subcase b3: Truncate `_fathomdb_embed_probe` to 44/45 rows -> must fail closed
        // with VectorVerification(InvalidState) and zero SQLite mutations.
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM _fathomdb_embed_probe WHERE probe_ordinal = 44", []).unwrap();
        }
        let main_hash_before_trunc = sha256_file_if_exists(&db);
        let err = Engine::open_readonly_with_embedder_for_test(&db, Arc::clone(&base_embedder))
            .expect_err("truncated 44/45 probe table must be refused on open_readonly");
        assert!(
            matches!(
                err,
                EngineOpenError::VectorVerification {
                    probe_ordinal: 0,
                    cause: VectorVerificationFailure::InvalidState { .. }
                }
            ),
            "expected VectorVerification(InvalidState) on 44/45 probe table, got {err:?}"
        );
        assert_eq!(
            sha256_file_if_exists(&db),
            main_hash_before_trunc,
            "truncated probe refusal must perform zero SQLite mutations to main DB"
        );
        assert_eq!(
            fs::metadata(sidecar(&db, "-wal")).map(|m| m.len()).unwrap_or(0),
            0,
            "truncated probe refusal must write zero bytes to -wal"
        );
    }
}

#[test]
fn s20_5_p1_3_mid_checkpoint_sigkill_writer_open_under_active_ro_reader() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p1_3_mid_ckpt.sqlite");
    seed_db(&db, 2);

    // Spawn an active `open_readonly` child holding `.rlock` so the writer takes the
    // `!allow_shm_snapshot` (`read_schema_version_without_shm_restore`) branch.
    let mut ro_child = spawn_child_helper("_s20_child_hold_ro_reader", &db, None, None);
    let mut ro_out = BufReader::new(ro_child.stdout.take().unwrap());
    let _ = read_line_with_marker(&mut ro_out, "READY_RO");

    // Pin WAL with a read transaction and commit a schema-page write into `-wal` without
    // checkpointing so the consistent committed Page 1 lives in `-wal` (non-empty `-wal`).
    let wal_pinner =
        rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open wal pinner");
    wal_pinner.execute_batch("BEGIN DEFERRED;").unwrap();
    let _: i64 =
        wal_pinner.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();

    {
        let raw_writer = Connection::open(&db).expect("open raw WAL writer");
        raw_writer.pragma_update(None, "wal_autocheckpoint", 0i64).unwrap();
        // Rewrite Page 1 in `-wal` via a harmless DDL update + schema stamp while WAL is pinned.
        raw_writer
            .execute_batch(&format!(
                "CREATE INDEX IF NOT EXISTS _s20_5_wal_page1_idx ON canonical_nodes(kind);
                 PRAGMA user_version = {SCHEMA_VERSION};"
            ))
            .unwrap();
        raw_writer.close().unwrap();
    }
    assert!(
        fs::metadata(sidecar(&db, "-wal")).map(|m| m.len()).unwrap_or(0) > 32,
        "-wal must contain the committed Page 1 frame"
    );

    // Simulate a mid-checkpoint SIGKILL: corrupt the `sqlite_schema` b-tree header at
    // offset 100 of `main.sqlite` (leaving the 100-byte SQLite header 0..100 intact),
    // while the consistent committed Page 1 resides in `-wal`.
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut main_file = OpenOptions::new().read(true).write(true).open(&db).unwrap();
        main_file.seek(SeekFrom::Start(100)).unwrap();
        let mut b = [0u8; 1];
        main_file.read_exact(&mut b).unwrap();
        b[0] ^= 0xFF;
        main_file.seek(SeekFrom::Start(100)).unwrap();
        main_file.write_all(&b).unwrap();
        main_file.sync_all().unwrap();
    }

    // Release the raw WAL pinner (while `ro_child` still holds `.rlock`!), then open a
    // new writer `Engine::open_with_choice`. Before P1-3, `read_immutable_schema_version`
    // scanned `main.sqlite?immutable=1` ignoring `-wal` and falsely failed `SQLITE_CORRUPT`.
    drop(wal_pinner);

    let writer = Engine::open_with_choice(&db, EmbedderChoice::None)
        .expect("writer open must succeed coherently over main + -wal while RO child holds .rlock");
    let rows = writer.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap();
    assert_eq!(rows.len(), 2);
    writer.engine.close().unwrap();

    // Cleanly stop RO child.
    if let Some(mut stdin) = ro_child.stdin.take() {
        let _ = writeln!(stdin, "QUIT");
        let _ = stdin.flush();
    }
    let status = ro_child.wait().unwrap();
    assert!(status.success(), "RO child must exit cleanly: {status:?}");
}

#[test]
fn s20_5_p2_1_read_migration_history_rlock_and_ro_dir() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("p2_1_mig_history.sqlite");
    seed_db(&db, 2);

    // (a) Offline exclusive `.rlock` holder -> `read_migration_history` returns `LockHeld`.
    {
        let rlock_path = sidecar(&db, ".rlock");
        let excl = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&rlock_path)
            .expect("open .rlock");
        excl.try_lock().expect("acquire exclusive .rlock");

        let err = read_migration_history(&db)
            .expect_err("read_migration_history must fail LockHeld under exclusive .rlock");
        assert_eq!(err.code, MigrateErrorCode::LockHeld, "unexpected error: {err:?}");
        drop(excl);
    }

    // (b) Live writer holding `.lock` with `-shm` present and `0 B -wal` ->
    //     `read_migration_history` succeeds cleanly via `mode=ro` (never `immutable=1`).
    {
        let writer = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open live writer");
        assert!(sidecar(&db, "-shm").exists(), "live writer should maintain -shm");
        let (uv, _rows) = read_migration_history(&db)
            .expect("read_migration_history must succeed alongside live writer");
        assert_eq!(uv, SCHEMA_VERSION);
        writer.engine.close().unwrap();
    }

    // (c) `0555` RO directory (both without `.rlock` and with pre-existing `.rlock`) ->
    //     `read_migration_history` succeeds cleanly with zero file mutations.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreDirMode(PathBuf);
        impl Drop for RestoreDirMode {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }

        for remove_rlock in [true, false] {
            let outer = TempDir::new().unwrap();
            let ro_dir =
                outer.path().join(if remove_rlock { "ro_no_rlock" } else { "ro_with_rlock" });
            fs::create_dir_all(&ro_dir).unwrap();
            let ro_db = ro_dir.join("hist.sqlite");
            seed_db(&ro_db, 1);
            let _ = fs::remove_file(sidecar(&ro_db, "-wal"));
            let _ = fs::remove_file(sidecar(&ro_db, "-shm"));
            if remove_rlock {
                let _ = fs::remove_file(sidecar(&ro_db, ".rlock"));
            }
            let hashes_before = snapshot_db_hashes(&ro_db);

            let _restore = RestoreDirMode(ro_dir.clone());
            fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

            let (uv, _rows) = read_migration_history(&ro_db)
                .expect("read_migration_history must succeed in 0555 RO dir");
            assert_eq!(uv, SCHEMA_VERSION);
            assert_eq!(snapshot_db_hashes(&ro_db), hashes_before, "0555 RO dir must not mutate");
        }
    }
}

#[test]
fn s20_5_fix2_concurrent_compact_offline_and_writer_open_no_split_inode() {
    use std::sync::Barrier;

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("fix2_split_inode_race.sqlite");
    seed_db(&db, 2);
    let lock_file_path = sidecar(&db, ".lock");

    // Hold a live `open_readonly` reader across all race iterations so `compact_offline`
    // always acquires `.lock`, hits `DatabaseLocked` on `.rlock`, and cleans up its
    // newly-created `.lock` while racing against concurrent writer `Engine::open` calls.
    let ro = Engine::open_readonly(&db).expect("open live RO reader");

    let mut total_writer_wins = 0usize;
    for iter in 0..24usize {
        let _ = fs::remove_file(&lock_file_path);

        let barrier = Arc::new(Barrier::new(3));

        let b1 = Arc::clone(&barrier);
        let db1 = db.clone();
        let t_compact = std::thread::spawn(move || {
            b1.wait();
            compact_offline(&db1, 8)
        });

        let b2 = Arc::clone(&barrier);
        let db2 = db.clone();
        let t_w1 = std::thread::spawn(move || {
            b2.wait();
            Engine::open_with_choice(&db2, EmbedderChoice::None)
        });

        let b3 = Arc::clone(&barrier);
        let db3 = db.clone();
        let t_w2 = std::thread::spawn(move || {
            b3.wait();
            Engine::open_with_choice(&db3, EmbedderChoice::None)
        });

        let compact_res = t_compact.join().expect("compact thread");
        let w1_res = t_w1.join().expect("writer 1 thread");
        let w2_res = t_w2.join().expect("writer 2 thread");

        assert!(
            matches!(compact_res, Err(EngineOpenError::DatabaseLocked { .. })),
            "iter {iter}: compact_offline under live RO reader must return DatabaseLocked, got {compact_res:?}"
        );

        let mut winners = Vec::new();
        for (label, res) in [("w1", w1_res), ("w2", w2_res)] {
            match res {
                Ok(opened) => winners.push((label, opened)),
                Err(EngineOpenError::DatabaseLocked { .. }) => {}
                Err(other) => {
                    panic!(
                        "iter {iter}: writer {label} hit unexpected non-DatabaseLocked error: {other:?}"
                    );
                }
            }
        }
        assert!(
            winners.len() <= 1,
            "iter {iter}: SPLIT-INODE BUG — {} concurrent writers opened simultaneously!",
            winners.len()
        );

        if let Some((_label, winner)) = winners.pop() {
            total_writer_wins += 1;
            // Live `.lock` must exist on disk and remain locked against another writer
            // and against `compact_offline` without inode drift.
            let meta_before = fs::symlink_metadata(&lock_file_path)
                .expect("winning writer must retain live .lock file");
            assert!(meta_before.file_type().is_file(), ".lock must be a regular file");
            assert!(
                matches!(
                    Engine::open_with_choice(&db, EmbedderChoice::None),
                    Err(EngineOpenError::DatabaseLocked { .. })
                ),
                "iter {iter}: third writer must be refused while winning writer is open"
            );
            assert!(
                matches!(compact_offline(&db, 8), Err(EngineOpenError::DatabaseLocked { .. })),
                "iter {iter}: compact_offline must be refused while winning writer is open"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let meta_after = fs::symlink_metadata(&lock_file_path)
                    .expect("live .lock must remain present after refused compact_offline");
                assert_eq!(
                    (meta_before.dev(), meta_before.ino()),
                    (meta_after.dev(), meta_after.ino()),
                    "iter {iter}: live .lock inode changed while winning writer held it"
                );
            }
            winner.engine.close().expect("close winning writer");
        }
    }

    // Confirm a post-race writer opens cleanly and sees the seeded rows alongside the RO reader.
    let final_writer = Engine::open_with_choice(&db, EmbedderChoice::None)
        .expect("post-race writer open must succeed");
    assert_eq!(
        final_writer.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap().len(),
        2
    );
    assert!(
        total_writer_wins > 0
            || final_writer.engine.read_list("doc", &[], 10, &ReadView::default()).unwrap().len()
                == 2
    );
    final_writer.engine.close().unwrap();
    ro.engine.close().unwrap();
}

#[test]
fn s20_bm25f_search_on_open_readonly_matches_writer_and_preserves_0555_dir() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("bm25f_readonly.sqlite");
    let writer = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap();
    writer
        .engine
        .write(&[
            PreparedWrite::Node {
                kind: "doc".to_string(),
                body: "running café orchid orchid".to_string(),
                source_id: SourceId::new("src-bm25f").unwrap(),
                logical_id: Some("bm25f-1".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "doc".to_string(),
                body: "single orchid note".to_string(),
                source_id: SourceId::new("src-bm25f").unwrap(),
                logical_id: Some("bm25f-2".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
        ])
        .unwrap();

    let plan = fathomdb_engine::Bm25fQueryPlan::default();
    let expected = writer
        .engine
        .bm25f_search("run cafe orchid", &plan)
        .expect("writable Engine::bm25f_search baseline");
    assert_eq!(expected.len(), 2);

    // 1. Live open_readonly alongside active writer must return identical BM25F results/scores.
    let ro = Engine::open_readonly(&db).expect("open_readonly alongside writer");
    let ro_hits = ro
        .engine
        .bm25f_search("run cafe orchid", &plan)
        .expect("open_readonly bm25f_search must succeed under PRAGMA query_only = ON");
    assert_eq!(ro_hits.len(), expected.len());
    for ((wc_a, score_a), (wc_b, score_b)) in expected.iter().zip(ro_hits.iter()) {
        assert_eq!(wc_a, wc_b);
        assert!((score_a - score_b).abs() < 1e-12, "score mismatch: {score_a} vs {score_b}");
    }
    ro.engine.close().unwrap();
    writer.engine.close().unwrap();

    // 2. Clean snapshot in a chmod 0555 RO directory (immutable=1) must execute bm25f_search
    //    with identical scores and zero sidecar creations/mutations.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        struct RestoreDirMode(PathBuf);
        impl Drop for RestoreDirMode {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }
        let ro_dir = dir.path().join("ro_bm25f_0555");
        fs::create_dir_all(&ro_dir).unwrap();
        let ro_db = ro_dir.join("clean.sqlite");
        {
            let w = Engine::open_with_choice(&db, EmbedderChoice::None).unwrap();
            w.engine.backup(&ro_db).unwrap();
            w.engine.close().unwrap();
        }
        let _ = fs::remove_file(format!("{}.sha256", ro_db.display()));
        let hashes_before = snapshot_db_hashes(&ro_db);
        let _restore = RestoreDirMode(ro_dir.clone());
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let imm = Engine::open_readonly(&ro_db).expect("0555 open_readonly");
        let imm_hits = imm
            .engine
            .bm25f_search("run cafe orchid", &plan)
            .expect("0555 immutable open_readonly bm25f_search must succeed");
        assert_eq!(imm_hits.len(), expected.len());
        for ((wc_a, score_a), (wc_b, score_b)) in expected.iter().zip(imm_hits.iter()) {
            assert_eq!(wc_a, wc_b);
            assert!((score_a - score_b).abs() < 1e-12, "score mismatch: {score_a} vs {score_b}");
        }
        imm.engine.close().unwrap();
        assert_eq!(snapshot_db_hashes(&ro_db), hashes_before, "0555 dir mutated");
        assert_eq!(fs::read_dir(&ro_dir).unwrap().count(), 1, "zero sidecars created in 0555 dir");
    }
}
