//! Slice 40 (`STAGE1-REPLICATION-AND-GDPR`) — Real multi-process Stage 1
//! single-writer replication (Path B `Engine::backup` + Path A opt-in
//! `WalReplicationMode::ExternalLitestream` under Option 2 `NO_CKPT_ON_CLOSE=0`),
//! universal `PRAGMA wal_autocheckpoint = 0` across writer & projection runtime
//! connections, fail-closed GDPR `ExplicitMaintenance` guards, `Engine::status()`
//! `stat("-wal")` health gauge, and GDPR maintenance handoff proofs.
//!
//! Declared in `Cargo.toml` with `required-features = ["operator"]` and ZERO
//! item-level `#[cfg(feature = ...)]` attributes so nothing silently skips.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fathomdb_engine::{
    inspect_data_plane_integrity, verify_export_file, CleanupResult, DataPlaneIntegrityRequestV1,
    EmbedderChoice, Engine, EngineConfig, EngineConfigurationError, EngineError, EngineOpenError,
    ErasureBlocker, ErasurePhase, InitialState, PhysicalErasurePolicy, PhysicalErasureSelector,
    PreparedWrite, QueueResult, ReadView, SourceId, WalReplicationMode,
    DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
};
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;

const ENV_DB_PATH: &str = "FATHOMDB_S40_DB_PATH";
const ENV_WITNESS_VAR: &str = "FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST";

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn node_write(logical_id: &str, body: &str, source_id: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "doc".to_string(),
        body: body.to_string(),
        source_id: SourceId::new(source_id).expect("valid source_id"),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn read_wal_salt(wal_path: &Path) -> Option<[u8; 8]> {
    let bytes = fs::read(wal_path).ok()?;
    if bytes.len() < 24 {
        return None;
    }
    let mut salt = [0u8; 8];
    salt.copy_from_slice(&bytes[16..24]);
    Some(salt)
}

fn file_contains_bytes(path: &Path, needle: &[u8]) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    bytes.windows(needle.len()).any(|w| w == needle)
}

fn read_witness_jsonl(path: &Path) -> Vec<serde_json::Value> {
    let raw = fs::read_to_string(path).unwrap_or_default();
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid witness jsonl"))
        .collect()
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }
    fn inner_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("child present")
    }
    fn finish(mut self) {
        if let Some(mut child) = self.0.take() {
            let status = child.wait().expect("wait child");
            assert!(status.success(), "child helper failed: {status:?}");
        }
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

fn spawn_external_wal_pin_child(db: &Path) -> (ChildGuard, BufReader<std::process::ChildStdout>) {
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "--ignored", "s40_child_external_wal_pin", "--nocapture"])
        .env(ENV_DB_PATH, db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn external WAL pin child");
    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read child ready line");
        assert!(n > 0, "external WAL pin child exited before PINNED");
        if line.trim() == "PINNED" {
            break;
        }
    }
    (ChildGuard::new(child), reader)
}

/// Real OS child process mimicking Litestream's long-lived `BEGIN DEFERRED` +
/// `SELECT` WAL read transaction on `<db>`.
#[test]
#[ignore]
fn s40_child_external_wal_pin() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S40_DB_PATH"));
    let conn = Connection::open_with_flags(
        &db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("child open sqlite ro");
    conn.pragma_update(None, "query_only", "ON").expect("child query_only");
    conn.execute_batch("BEGIN DEFERRED;").expect("child begin deferred");
    let _count: i64 = conn
        .query_row("SELECT COUNT(*) FROM canonical_nodes", [], |row| row.get(0))
        .expect("child select count");
    println!("PINNED");
    let _ = std::io::stdout().flush();

    let mut stdin_line = String::new();
    let _ = std::io::stdin().read_line(&mut stdin_line);
    let _ = conn.execute_batch("COMMIT;");
    drop(conn);
}

fn litestream_explicit_config() -> EngineConfig {
    EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    }
}

/// 1. Path B (`Engine::backup`) GDPR canary & WAL-growth proofs.
#[test]
fn s40_path_b_backup_gdpr_canary_and_wal_growth() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("path-b.sqlite");
    let canary = "S40_PATHB_GDPR_CANARY_9821F04A_DO_NOT_LEAK";

    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    };
    let engine = Arc::new(
        Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
            .expect("open Path B explicit maintenance")
            .engine,
    );

    engine
        .write(&[
            node_write("n-canary", &format!("secret {canary} payload"), "src-canary"),
            node_write("n-keep", "survivor payload alpha", "src-keep"),
        ])
        .expect("seed write");
    engine.drain(5_000).expect("drain seed");

    // Queue ExplicitMaintenance erasure (Queued only — not yet executed).
    let ticket = {
        let mut qm = engine.begin_erasure_maintenance(5_000).expect("begin maint for queue");
        let ticket = match qm
            .queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src-canary".into() },
                "00000000000000000000000000000001",
            )
            .expect("queue erasure")
        {
            QueueResult::Accepted { ticket, .. } => ticket,
            other => panic!("expected QueueResult::Accepted, got {other:?}"),
        };
        qm.close().expect("close queue maint window");
        ticket
    };
    let st_queued = engine
        .physical_erasure_status(&ticket)
        .expect("status queued")
        .expect("ticket status present");
    assert_eq!(st_queued.phase, ErasurePhase::Queued);

    // Live concurrent open_readonly reader coexists with Engine::backup while erasure is Queued.
    let ro = Engine::open_readonly(&db).expect("open_readonly alongside writer");
    assert!(ro.engine.is_readonly());

    // Pre-maintenance Engine::backup MUST still contain the Queued canary.
    let snap_before = dir.path().join("snap-before.sqlite");
    let rep_before = engine.backup(&snap_before).expect("pre-maintenance backup");
    let verified_before = verify_export_file(&rep_before.path).expect("verify pre-maint backup");
    assert_eq!(verified_before.sha256, rep_before.sha256);
    assert!(
        file_contains_bytes(&rep_before.path, canary.as_bytes()),
        "Queued (unexecuted) erasure canary must still be present in pre-maintenance backup"
    );

    // Close RO reader so maintenance WAL TRUNCATE can finish cleanly.
    ro.engine.close().expect("close ro");

    // Execute physical erasure under exclusive maintenance window.
    let mut maint = engine.begin_erasure_maintenance(5_000).expect("begin maintenance");
    match maint.complete_physical_erasure(&ticket).expect("complete erasure") {
        CleanupResult::Complete { receipt } => assert_eq!(receipt.phase, ErasurePhase::Complete),
        other => panic!("expected CleanupResult::Complete, got {other:?}"),
    }
    maint.close().expect("close maintenance");

    // Post-maintenance backup + raw-byte scans across [main, -wal, subsequent backup] = 0 canary bytes.
    let snap_after = dir.path().join("snap-after.sqlite");
    let rep_after = engine.backup(&snap_after).expect("post-maintenance backup");
    let verified_after = verify_export_file(&rep_after.path).expect("verify post-maint backup");
    assert_eq!(verified_after.sha256, rep_after.sha256);

    assert!(
        !file_contains_bytes(&db, canary.as_bytes()),
        "canary leaked in main.sqlite after ExplicitMaintenance"
    );
    assert!(
        !file_contains_bytes(&sidecar(&db, "-wal"), canary.as_bytes()),
        "canary leaked in -wal after ExplicitMaintenance"
    );
    assert!(
        !file_contains_bytes(&rep_after.path, canary.as_bytes()),
        "canary leaked in post-maintenance Engine::backup"
    );

    // Sustained writes + backup in Standard mode keep WAL bounded by SQLite autocheckpoint.
    for i in 0..30 {
        let mut batch = Vec::with_capacity(4);
        for j in 0..4 {
            batch.push(node_write(
                &format!("sustained-{i}-{j}"),
                &"z".repeat(4096),
                "src-sustained",
            ));
        }
        engine.write(&batch).expect("sustained write");
    }
    let snap_final = dir.path().join("snap-final.sqlite");
    let rep_final = engine.backup(&snap_final).expect("final backup");
    verify_export_file(&rep_final.path).expect("verify final backup");
    let st = engine.status().expect("status");
    assert_eq!(st.wal_replication_mode, WalReplicationMode::Standard);
    assert!(
        st.wal_bytes < DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
        "Standard mode WAL unexpectedly exceeded warning threshold: {} B",
        st.wal_bytes
    );

    engine.close().expect("close Path B engine");
}

/// 2. Path A (`ExternalLitestream`) zero-sidecar fail-closed GDPR enforcement.
#[test]
fn s40_path_a_zero_sidecar_fail_closed_gdpr_guard() {
    let dir = TempDir::new().unwrap();

    // (a) Fresh DB + None (migrate: false) -> rejected with 0 files created.
    let fresh_a = dir.path().join("fresh-none.sqlite");
    let err = Engine::open_with_choice_and_config(
        &fresh_a,
        EmbedderChoice::None,
        EngineConfig::default().with_wal_replication_mode(WalReplicationMode::ExternalLitestream),
    )
    .expect_err("fresh DB + ExternalLitestream + None must fail closed");
    assert!(matches!(
        err,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    assert!(
        !fresh_a.exists()
            && !sidecar(&fresh_a, ".lock").exists()
            && !sidecar(&fresh_a, ".rlock").exists()
    );

    // (b) Fresh DB + None (migrate: true) -> rejected with 0 files created.
    let fresh_b = dir.path().join("fresh-migrate.sqlite");
    let bak_dir = dir.path().join("backups");
    fs::create_dir_all(&bak_dir).unwrap();
    let err = Engine::open_with_choice_config_create_and_migrate(
        &fresh_b,
        EmbedderChoice::None,
        EngineConfig::default().with_wal_replication_mode(WalReplicationMode::ExternalLitestream),
        true,
        true,
        Some(bak_dir.clone()),
    )
    .expect_err("fresh DB + migrate=true + ExternalLitestream + None must fail closed");
    assert!(matches!(
        err,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    assert!(
        !fresh_b.exists()
            && !sidecar(&fresh_b, ".lock").exists()
            && !sidecar(&fresh_b, ".rlock").exists()
    );

    // (c) Fresh DB + Autonomous -> rejected at config layer before touching disk.
    let fresh_c = dir.path().join("fresh-auto.sqlite");
    let err = Engine::open_with_choice_and_config(
        &fresh_c,
        EmbedderChoice::None,
        EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::Autonomous),
            wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
            ..EngineConfig::default()
        },
    )
    .expect_err("fresh DB + ExternalLitestream + Autonomous must fail closed");
    assert!(matches!(
        err,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    assert!(
        !fresh_c.exists()
            && !sidecar(&fresh_c, ".lock").exists()
            && !sidecar(&fresh_c, ".rlock").exists()
    );

    // (d) Existing Autonomous DB (no .lock/.rlock/-wal/-shm) + requested: None across:
    //     1) open_with_choice_and_config
    //     2) open_with_choice_config_create_and_migrate(..., migrate: true)
    //     3) open_readonly_with_config
    //     MUST reject with zero .lock/.rlock/-shm/-wal creation or mutation!
    let auto_db = dir.path().join("existing-auto.sqlite");
    {
        let e = Engine::open_with_choice(&auto_db, EmbedderChoice::None).expect("create auto db");
        assert_eq!(e.engine.physical_erasure_policy(), PhysicalErasurePolicy::Autonomous);
        e.engine.close().expect("close auto db");
    }
    let _ = fs::remove_file(sidecar(&auto_db, ".lock"));
    let _ = fs::remove_file(sidecar(&auto_db, ".rlock"));
    assert!(!sidecar(&auto_db, ".lock").exists());
    assert!(!sidecar(&auto_db, ".rlock").exists());
    assert!(!sidecar(&auto_db, "-wal").exists());
    assert!(!sidecar(&auto_db, "-shm").exists());
    let auto_bytes_before = fs::read(&auto_db).unwrap();

    let ls_none =
        EngineConfig::default().with_wal_replication_mode(WalReplicationMode::ExternalLitestream);

    let err1 = Engine::open_with_choice_and_config(&auto_db, EmbedderChoice::None, ls_none.clone())
        .expect_err("existing Autonomous DB + ExternalLitestream + None must fail");
    assert!(matches!(
        err1,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    assert!(!sidecar(&auto_db, ".lock").exists(), "open left .lock behind");
    assert!(!sidecar(&auto_db, ".rlock").exists(), "open created .rlock");
    assert!(!sidecar(&auto_db, "-wal").exists(), "open created -wal");
    assert!(!sidecar(&auto_db, "-shm").exists(), "open created -shm");
    assert_eq!(fs::read(&auto_db).unwrap(), auto_bytes_before);

    let err2 = Engine::open_with_choice_config_create_and_migrate(
        &auto_db,
        EmbedderChoice::None,
        ls_none.clone(),
        true,
        true,
        Some(bak_dir),
    )
    .expect_err("existing Autonomous DB + migrate=true + ExternalLitestream + None must fail");
    assert!(matches!(
        err2,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    assert!(!sidecar(&auto_db, ".lock").exists(), "migrate open left .lock behind");
    assert!(!sidecar(&auto_db, ".rlock").exists(), "migrate open created .rlock");
    assert!(!sidecar(&auto_db, "-wal").exists(), "migrate open created -wal");
    assert!(!sidecar(&auto_db, "-shm").exists(), "migrate open created -shm");
    assert_eq!(fs::read(&auto_db).unwrap(), auto_bytes_before);

    let err3 = Engine::open_readonly_with_config(&auto_db, ls_none.clone())
        .expect_err("existing Autonomous DB + open_readonly + ExternalLitestream + None must fail");
    assert!(matches!(
        err3,
        EngineOpenError::EngineConfiguration(
            EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
        )
    ));
    assert!(!sidecar(&auto_db, ".lock").exists(), "readonly created .lock");
    assert!(!sidecar(&auto_db, ".rlock").exists(), "readonly created .rlock");
    assert!(!sidecar(&auto_db, "-wal").exists(), "readonly created -wal");
    assert!(!sidecar(&auto_db, "-shm").exists(), "readonly created -shm");
    assert_eq!(fs::read(&auto_db).unwrap(), auto_bytes_before);

    // (e) Existing ExplicitMaintenance DB + requested: None -> opens cleanly (both RW and RO).
    let explicit_db = dir.path().join("existing-explicit.sqlite");
    {
        let e = Engine::open_with_choice_and_config(
            &explicit_db,
            EmbedderChoice::None,
            litestream_explicit_config(),
        )
        .expect("create explicit db");
        assert_eq!(e.engine.physical_erasure_policy(), PhysicalErasurePolicy::ExplicitMaintenance);
        assert_eq!(
            e.engine.status().expect("status").wal_replication_mode,
            WalReplicationMode::ExternalLitestream
        );
        e.engine.close().expect("close explicit db");
    }
    let reopened =
        Engine::open_with_choice_and_config(&explicit_db, EmbedderChoice::None, ls_none.clone())
            .expect("reopen existing ExplicitMaintenance DB with requested: None");
    assert_eq!(
        reopened.engine.status().expect("status").wal_replication_mode,
        WalReplicationMode::ExternalLitestream
    );
    let ro_ok = Engine::open_readonly_with_config(&explicit_db, ls_none)
        .expect("open_readonly existing ExplicitMaintenance DB with ExternalLitestream");
    assert_eq!(
        ro_ok.engine.status().expect("ro status").wal_replication_mode,
        WalReplicationMode::ExternalLitestream
    );
    ro_ok.engine.close().expect("close ro");
    reopened.engine.close().expect("close reopened");
}

/// Child helper isolated in its own OS process so `FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST`
/// never races with sibling test threads in the same binary.
#[test]
#[ignore]
fn s40_child_b4_pragma_witness() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S40_DB_PATH"));
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(2),
        ..EngineConfig::default()
    };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("child open ExternalLitestream")
        .engine;
    engine
        .write(&[node_write("witness-seed", "pragma witness projection seed", "src-b4")])
        .expect("child seed write");
    engine.drain(5_000).expect("child drain seed");
    engine.close().expect("child close");
}

/// 3. B4 universal `wal_autocheckpoint == 0` across writer, dispatcher, and worker
/// + crossing 1,000-page WAL threshold with 0 unsolicited checkpoints & 0 salt resets.
#[test]
fn s40_b4_universal_wal_autocheckpoint_zero_and_no_unsolicited_checkpoints() {
    let dir = TempDir::new().unwrap();
    let witness_db = dir.path().join("b4-witness.sqlite");
    let witness_path = dir.path().join("pragma-witness.jsonl");

    // Capture pragma witnesses in an isolated child process so sibling parallel tests
    // running Standard mode cannot pollute the witness file.
    let exe = std::env::current_exe().expect("current_exe");
    let out = Command::new(exe)
        .args(["--exact", "--ignored", "s40_child_b4_pragma_witness", "--nocapture"])
        .env(ENV_DB_PATH, &witness_db)
        .env(ENV_WITNESS_VAR, &witness_path)
        .output()
        .expect("run child pragma witness");
    assert!(
        out.status.success(),
        "s40_child_b4_pragma_witness failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let witnesses = read_witness_jsonl(&witness_path);
    for role in ["writer", "projection_dispatcher", "projection_worker"] {
        let matching: Vec<_> = witnesses
            .iter()
            .filter(|v| v.get("role").and_then(|r| r.as_str()) == Some(role))
            .collect();
        assert!(!matching.is_empty(), "missing pragma witness for role={role}: {witnesses:?}");
        for entry in matching {
            assert_eq!(
                entry.get("wal_autocheckpoint").and_then(|v| v.as_i64()),
                Some(0),
                "role={role} must have wal_autocheckpoint=0, got: {entry:?}"
            );
        }
    }

    let db = dir.path().join("b4-autockpt.sqlite");
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(2),
        ..EngineConfig::default()
    };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open ExternalLitestream")
        .engine;
    engine
        .write(&[node_write("seed-0", "initial projection seed alpha", "src-b4")])
        .expect("seed write");
    engine.drain(5_000).expect("drain seed");

    let wal_path = sidecar(&db, "-wal");
    let salt_before = read_wal_salt(&wal_path).expect("initial WAL header salt present");
    let initial_wal_bytes = fs::metadata(&wal_path).expect("wal meta").len();

    // Cross SQLite's 1,000-page WAL threshold (~4.2 MiB+) in ~35 batched commits (~16 KiB/row * 10 rows = ~160 KiB/batch -> >5.5 MiB / >1,350 frames) + projection commits.
    let payload = "x".repeat(16 * 1024);
    let mut prev_wal_bytes = initial_wal_bytes;
    for batch_idx in 0..35 {
        let batch: Vec<PreparedWrite> = (0..10)
            .map(|row_idx| {
                node_write(
                    &format!("b4-{batch_idx}-{row_idx}"),
                    &format!("batch-{batch_idx}-row-{row_idx} {payload}"),
                    "src-b4",
                )
            })
            .collect();
        engine.write(&batch).expect("b4 batch write");
        if batch_idx % 7 == 0 {
            engine.drain(5_000).expect("drain b4 batch");
        }
        let cur_wal_bytes = fs::metadata(&wal_path).expect("wal meta during b4").len();
        assert!(
            cur_wal_bytes >= prev_wal_bytes,
            "WAL shrank unexpectedly ({cur_wal_bytes} < {prev_wal_bytes}) — unsolicited checkpoint!"
        );
        prev_wal_bytes = cur_wal_bytes;
        assert_eq!(
            read_wal_salt(&wal_path),
            Some(salt_before),
            "WAL salt reset at batch {batch_idx} — unsolicited checkpoint!"
        );
    }
    engine.drain(10_000).expect("final drain b4");

    // Confirm we genuinely crossed >1,200 4 KiB WAL frames (~4.8 MiB+).
    let final_wal_bytes = fs::metadata(&wal_path).expect("final wal meta").len();
    assert!(
        final_wal_bytes > 1_200 * 4_096,
        "expected >1,200 WAL frames (~4.9 MiB), got {final_wal_bytes} bytes"
    );
    assert_eq!(
        read_wal_salt(&wal_path),
        Some(salt_before),
        "WAL salt must remain completely unchanged after crossing >1,200 frames"
    );
    assert_eq!(engine.status().expect("status").wal_bytes, final_wal_bytes);

    engine.close().expect("close b4 engine");
}

/// 4. R3b(b) 50-cycle writer restart WAL/salt preservation reusing 1 persistent child reader.
#[test]
fn s40_r3b_b_50_cycle_writer_restart_preserves_wal_and_salt() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("r3b-b.sqlite");
    let wal_path = sidecar(&db, "-wal");

    // Bootstrap DB and keep a WAL active before attaching the external pin child.
    let e0 = Engine::open_with_choice_and_config(
        &db,
        EmbedderChoice::None,
        litestream_explicit_config(),
    )
    .expect("bootstrap r3b-b")
    .engine;
    e0.write(&[node_write("seed", "initial r3b-b row", "src-r3b")]).expect("seed write");
    e0.drain(5_000).expect("drain seed");

    // Spawn ONE persistent external reader child holding BEGIN DEFERRED + SELECT.
    let (mut child, _reader) = spawn_external_wal_pin_child(&db);
    let salt_initial = read_wal_salt(&wal_path).expect("initial WAL salt");
    let mut prev_wal_len = fs::metadata(&wal_path).expect("initial WAL meta").len();

    e0.close().expect("close initial writer");
    assert!(wal_path.exists(), "cycle 0: -wal deleted while external reader pinned");
    assert_eq!(read_wal_salt(&wal_path), Some(salt_initial), "cycle 0: WAL salt mutated");

    for cycle in 1..=50 {
        let opened = Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            litestream_explicit_config(),
        )
        .unwrap_or_else(|e| panic!("cycle {cycle}: open failed: {e}"));
        opened
            .engine
            .write(&[node_write(
                &format!("cycle-{cycle}"),
                &format!("r3b-b cycle {cycle} payload"),
                "src-r3b",
            )])
            .unwrap_or_else(|e| panic!("cycle {cycle}: write failed: {e}"));
        opened.engine.close().unwrap_or_else(|e| panic!("cycle {cycle}: close failed: {e}"));

        assert!(wal_path.exists(), "cycle {cycle}: -wal deleted while pinned");
        let cur_len = fs::metadata(&wal_path).expect("wal meta").len();
        assert!(
            cur_len >= prev_wal_len,
            "cycle {cycle}: -wal truncated ({cur_len} < {prev_wal_len})"
        );
        prev_wal_len = cur_len;
        assert_eq!(
            read_wal_salt(&wal_path),
            Some(salt_initial),
            "cycle {cycle}: WAL salt mutated while pinned"
        );
    }

    // Fresh reader observes all 51 committed rows.
    let ro = Engine::open_readonly(&db).expect("fresh reader after 50 cycles");
    for cycle in 1..=50 {
        let got = ro
            .engine
            .read_get(&format!("cycle-{cycle}"), &ReadView::default())
            .expect("read_get")
            .unwrap_or_else(|| panic!("missing row cycle-{cycle}"));
        assert!(got.body.contains(&format!("cycle {cycle}")));
    }
    ro.engine.close().expect("close ro");

    // Release external child cleanly.
    if let Some(mut stdin) = child.inner_mut().stdin.take() {
        let _ = writeln!(stdin, "RELEASE");
    }
    child.finish();
}

/// 5. R3b(a) Option 2 clean self-contained close when external reader is stopped.
#[test]
fn s40_r3b_a_option2_clean_close_self_contained_copy() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("r3b-a.sqlite");

    let engine = Engine::open_with_choice_and_config(
        &db,
        EmbedderChoice::None,
        litestream_explicit_config(),
    )
    .expect("open r3b-a")
    .engine;
    for i in 0..25 {
        engine
            .write(&[node_write(&format!("row-{i}"), &format!("option2 row {i}"), "src-r3ba")])
            .expect("write");
    }
    engine.drain(5_000).expect("drain");
    assert!(sidecar(&db, "-wal").exists(), "expected -wal while writer active");
    engine.close().expect("clean close with no external reader");

    // Option 2 (`NO_CKPT_ON_CLOSE = 0`): SQLite cleanly checkpoints & unlinks -wal and -shm.
    assert!(!sidecar(&db, "-wal").exists(), "Option 2 clean close must unlink -wal");
    assert!(!sidecar(&db, "-shm").exists(), "Option 2 clean close must unlink -shm");

    // Raw file copy of main.sqlite alone retains 100% of rows (zero R1 silent data loss).
    let copy_db = dir.path().join("raw-copy.sqlite");
    fs::copy(&db, &copy_db).expect("raw copy main.sqlite");
    let opened_copy = Engine::open_readonly(&copy_db).expect("open_readonly raw copy");
    for i in 0..25 {
        let got = opened_copy
            .engine
            .read_get(&format!("row-{i}"), &ReadView::default())
            .expect("read_get copy")
            .unwrap_or_else(|| panic!("R1 loss: missing row-{i} in raw copy"));
        assert_eq!(got.body, format!("option2 row {i}"));
    }
    opened_copy.engine.close().expect("close copy");

    // Bounded data-plane integrity on the cleanly closed store returns Ok(0 findings).
    let req = DataPlaneIntegrityRequestV1::all(10_000, 100).expect("integrity request");
    let report = inspect_data_plane_integrity(&db, req).expect("inspect integrity");
    assert!(
        report.findings.is_empty(),
        "expected 0 integrity findings on cleanly closed store, got {:?}",
        report.findings
    );
}

/// 6. R4 `stat("-wal")` health gauge + ErasureMaintenance non-blocking + fail-closed edges.
#[test]
fn s40_r4_status_wal_health_gauge_and_fail_closed_edges() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("r4-status.sqlite");
    let wal_path = sidecar(&db, "-wal");

    // Live writer: status reports real wal_bytes == metadata("-wal").len(), works during active ErasureMaintenance.
    let engine = Arc::new(
        Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            litestream_explicit_config(),
        )
        .expect("open r4 writer")
        .engine,
    );
    engine.write(&[node_write("r4-1", &"w".repeat(16 * 1024), "src-r4")]).expect("write r4");
    let real_wal_len = fs::metadata(&wal_path).expect("real wal meta").len();
    assert!(real_wal_len > 0);
    let st = engine.status().expect("status live writer");
    assert_eq!(st.wal_bytes, real_wal_len);
    assert!(st.wal_exists);
    assert_eq!(st.wal_warning_threshold_bytes, DEFAULT_WAL_WARNING_THRESHOLD_BYTES);
    assert!(!st.wal_growth_warning);
    assert_eq!(st.wal_replication_mode, WalReplicationMode::ExternalLitestream);
    assert!(!st.is_readonly);

    // Must succeed without blocking or failing during an active ErasureMaintenance window.
    let mut maint = engine.begin_erasure_maintenance(5_000).expect("begin maint");
    let start = Instant::now();
    let st_maint = engine.status().expect("status during ErasureMaintenance");
    assert!(start.elapsed() < Duration::from_secs(1), "status blocked during maintenance");
    assert_eq!(st_maint.wal_bytes, fs::metadata(&wal_path).expect("wal meta").len());
    maint.close().expect("close maint");

    // Close -> status returns Err(EngineError::Closing).
    engine.close().expect("close writer");
    assert_eq!(engine.status(), Err(EngineError::Closing));

    // Cleanly closed store has no -wal on disk; verify open_readonly reports is_readonly=true
    // and zero wal_bytes.
    assert!(!wal_path.exists());
    let ro = Engine::open_readonly(&db).expect("open_readonly clean db").engine;
    let st_ro = ro.status().expect("status open_readonly");
    assert_eq!(st_ro.wal_bytes, 0);
    assert!(!st_ro.wal_growth_warning);
    assert!(st_ro.is_readonly);
    ro.close().expect("close ro");
    assert_eq!(ro.status(), Err(EngineError::Closing));

    // On Unix, open_readonly inside a 0555 read-only directory enters `immutable=1` mode
    // (zero SQLite -wal handle), enabling live end-to-end Engine::status() verification of
    // genuinely absent -wal, exact 64 MiB warning threshold flip, directory -wal, and symlink -wal.
    #[cfg(unix)]
    {
        use std::fs::File;
        use std::os::unix::fs::PermissionsExt;

        let ro_dir = dir.path().join("ro-status-dir");
        fs::create_dir_all(&ro_dir).unwrap();
        let ro_db = ro_dir.join("imm-status.sqlite");
        let ro_wal = sidecar(&ro_db, "-wal");
        {
            let e = Engine::open_with_choice(&ro_db, EmbedderChoice::None)
                .expect("seed imm-status db")
                .engine;
            e.close().expect("close imm-status db");
        }
        assert!(!ro_wal.exists());
        let _ = fs::remove_file(sidecar(&ro_db, ".rlock"));
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let imm_ro = Engine::open_readonly(&ro_db).expect("open_readonly immutable 0555").engine;

        // Absent -wal: wal_bytes == 0, wal_exists == false, wal_growth_warning == false.
        let st_absent = imm_ro.status().expect("status absent wal");
        assert_eq!(st_absent.wal_bytes, 0);
        assert!(!st_absent.wal_exists);
        assert!(!st_absent.wal_growth_warning);
        assert!(st_absent.is_readonly);

        // Restore write bit on directory while `imm_ro` holds zero `-wal` fd.
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();

        // Threshold boundary: threshold - 1 -> false, exact threshold -> true.
        {
            let f = File::create(&ro_wal).expect("create sparse wal below threshold");
            f.set_len(DEFAULT_WAL_WARNING_THRESHOLD_BYTES - 1).expect("set_len threshold - 1");
        }
        let st_below = imm_ro.status().expect("status below threshold");
        assert_eq!(st_below.wal_bytes, DEFAULT_WAL_WARNING_THRESHOLD_BYTES - 1);
        assert!(st_below.wal_exists);
        assert!(!st_below.wal_growth_warning);

        {
            let f = File::create(&ro_wal).expect("create sparse wal at threshold");
            f.set_len(DEFAULT_WAL_WARNING_THRESHOLD_BYTES).expect("set_len threshold");
        }
        let st_at = imm_ro.status().expect("status at threshold");
        assert_eq!(st_at.wal_bytes, DEFAULT_WAL_WARNING_THRESHOLD_BYTES);
        assert!(st_at.wal_exists);
        assert!(st_at.wal_growth_warning);
        fs::remove_file(&ro_wal).expect("remove synthetic wal");

        // Directory at -wal fails closed with EngineError::Storage.
        fs::create_dir(&ro_wal).expect("create dir at -wal");
        assert_eq!(imm_ro.status(), Err(EngineError::Storage));
        fs::remove_dir(&ro_wal).expect("remove dir at -wal");

        // Symlink at -wal fails closed with EngineError::Storage.
        let target = dir.path().join("symlink-target.bin");
        fs::write(&target, b"not-a-real-wal").expect("write target");
        std::os::unix::fs::symlink(&target, &ro_wal).expect("create symlink -wal");
        assert_eq!(imm_ro.status(), Err(EngineError::Storage));
        fs::remove_file(&ro_wal).expect("remove symlink -wal");

        imm_ro.close().expect("close imm_ro");
        assert_eq!(imm_ro.status(), Err(EngineError::Closing));
    }
}

/// 7. B6 `Engine::compact` safety (PASSIVE-only, salt unchanged, pinned reader undisturbed)
///    and B5 GDPR maintenance handoff (blocked while pinned -> succeeds after pause -> 0 canary bytes).
#[test]
fn s40_b5_b6_compact_passive_and_gdpr_maintenance_handoff() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("b5-b6.sqlite");
    let wal_path = sidecar(&db, "-wal");
    let canary = "S40_PATHA_LITESTREAM_GDPR_CANARY_7741D9C0_ERASE_ME";

    let engine = Arc::new(
        Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            litestream_explicit_config(),
        )
        .expect("open b5-b6")
        .engine,
    );

    engine
        .write(&[
            node_write("ls-canary", &format!("sensitive {canary} content"), "src-ls-canary"),
            node_write("ls-keep", "retained content beta", "src-ls-keep"),
        ])
        .expect("seed write");
    engine.drain(5_000).expect("drain seed");

    // Attach external reader child pinning WAL (mimicking active Litestream).
    let (mut child, _reader) = spawn_external_wal_pin_child(&db);
    let salt_before = read_wal_salt(&wal_path).expect("WAL salt before compact");

    // B6: Engine::compact stays PASSIVE-only (WAL salt unchanged, pinned reader undisturbed).
    let compact = engine.compact(64).expect("compact under ExternalLitestream");
    assert_eq!(compact.auto_vacuum_mode, "incremental");
    assert_eq!(
        read_wal_salt(&wal_path),
        Some(salt_before),
        "Engine::compact must stay PASSIVE-only and preserve WAL salt under ExternalLitestream"
    );

    // B5: Queue erasure and attempt physical completion while child pins WAL -> MUST fail closed with WalCheckpoint blocker.
    let ticket = {
        let mut maint = engine.begin_erasure_maintenance(5_000).expect("begin maint while pinned");
        let ticket = match maint
            .queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src-ls-canary".into() },
                "00000000000000000000000000000002",
            )
            .expect("queue erasure")
        {
            QueueResult::Accepted { ticket, .. } => ticket,
            other => panic!("expected QueueResult::Accepted, got {other:?}"),
        };
        match maint.complete_physical_erasure(&ticket).expect("complete returns blocked result") {
            CleanupResult::Incomplete { status } => {
                assert_ne!(
                    status.phase,
                    ErasurePhase::Complete,
                    "physical erasure must NOT report Complete while external reader pins WAL"
                );
                assert_eq!(
                    status.blocker,
                    Some(ErasureBlocker::WalCheckpoint),
                    "expected ErasureBlocker::WalCheckpoint while external child pins WAL, got {status:?}"
                );
            }
            other => panic!(
                "expected CleanupResult::Incomplete with WalCheckpoint while child pins WAL, got {other:?}"
            ),
        }
        maint.close().expect("close blocked maint");
        ticket
    };

    // Pause external child (mimicking Litestream pause for GDPR handoff).
    if let Some(mut stdin) = child.inner_mut().stdin.take() {
        let _ = writeln!(stdin, "RELEASE");
    }
    child.finish();

    // Retry maintenance handoff -> TRUNCATE completes cleanly!
    {
        let mut maint = engine.begin_erasure_maintenance(5_000).expect("begin maint after pause");
        match maint.complete_physical_erasure(&ticket).expect("complete after child paused") {
            CleanupResult::Complete { receipt } => {
                assert_eq!(receipt.phase, ErasurePhase::Complete);
                assert_eq!(receipt.blocker, None);
            }
            other => panic!("expected CleanupResult::Complete after child paused, got {other:?}"),
        }
        maint.close().expect("close completed maint");
    }

    // Raw-byte scan of [main.sqlite, -wal, subsequent Engine::backup] -> 0 canary bytes!
    let backup_path = dir.path().join("post-handoff-backup.sqlite");
    let backup = engine.backup(&backup_path).expect("post-handoff backup");
    verify_export_file(&backup.path).expect("verify post-handoff backup");

    assert!(
        !file_contains_bytes(&db, canary.as_bytes()),
        "canary leaked in main.sqlite after B5 handoff"
    );
    assert!(
        !file_contains_bytes(&wal_path, canary.as_bytes()),
        "canary leaked in -wal after B5 handoff"
    );
    assert!(
        !file_contains_bytes(&backup.path, canary.as_bytes()),
        "canary leaked in post-handoff Engine::backup"
    );

    engine.close().expect("close b5-b6 engine");
}

/// 8. Carbon review `P2-1` & `P2-2` regressions:
///    - `0555` RO dir + held `<db>.lock` + `Autonomous` store + `open_readonly(..., ExternalLitestream)`
///      preserves `EngineOpenError::DatabaseLocked` precedence.
///    - Non-current WAL store (Schema 40, non-empty `-wal`, no `-shm`, no `.rlock`) and corrupt header
///      preserve `IncompatibleSchemaVersion` / `E_CORRUPT_HEADER` precedence across all 3 open entry
///      points under `ExternalLitestream`, with zero `-shm` creation on the non-current WAL store.
#[test]
fn s40_p2_ro_dir_locked_and_schema_corrupt_precedence() {
    let dir = TempDir::new().unwrap();
    let ls_none =
        EngineConfig::default().with_wal_replication_mode(WalReplicationMode::ExternalLitestream);
    let bak_dir = dir.path().join("backups");
    fs::create_dir_all(&bak_dir).unwrap();

    // (a) P2-1: Unix `0555` RO dir + held `<db>.lock` + `Autonomous` store (no `.rlock`, no `-wal`/`-shm`)
    //     + `open_readonly_with_config(..., ExternalLitestream)` -> `DatabaseLocked` (never policy error).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreDirMode(PathBuf);
        impl Drop for RestoreDirMode {
            fn drop(&mut self) {
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
        }

        let ro_dir = dir.path().join("ro-locked-dir");
        fs::create_dir_all(&ro_dir).unwrap();
        let ro_db = ro_dir.join("locked-auto.sqlite");
        {
            let e = Engine::open_with_choice(&ro_db, EmbedderChoice::None)
                .expect("create auto db in ro_dir");
            e.engine.close().expect("close auto db in ro_dir");
        }
        let _ = fs::remove_file(sidecar(&ro_db, ".rlock"));
        let _ = fs::remove_file(sidecar(&ro_db, "-wal"));
        let _ = fs::remove_file(sidecar(&ro_db, "-shm"));
        assert!(!sidecar(&ro_db, ".rlock").exists());

        // Hold an exclusive OS lock on `<db>.lock` (simulating an active writer) before chmod 0555.
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(sidecar(&ro_db, ".lock"))
            .expect("open lock file");
        lock_file.lock().expect("acquire exclusive lock on .lock");

        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let _restore = RestoreDirMode(ro_dir.clone());

        let err = Engine::open_readonly_with_config(&ro_db, ls_none.clone())
            .expect_err("0555 RO dir with held .lock must refuse open_readonly");
        assert!(
            matches!(err, EngineOpenError::DatabaseLocked { .. }),
            "expected EngineOpenError::DatabaseLocked for 0555 RO dir + held .lock, got {err:?}"
        );
        drop(lock_file);
    }

    // (b) P2-2: Non-current WAL store (Schema 40, non-empty `-wal`, no `-shm`, no `.rlock`)
    //     preserves `IncompatibleSchemaVersion { seen: 40, supported: 41 }` across all 3 open
    //     entry points under `ExternalLitestream` with zero `-shm` creation on non-current WAL store.
    let src_wal_db = dir.path().join("src-schema40.sqlite");
    {
        let e =
            Engine::open_with_choice(&src_wal_db, EmbedderChoice::None).expect("bootstrap base db");
        e.engine.close().expect("close base db");
    }
    let s40_wal_db = dir.path().join("noncurrent-wal-schema40.sqlite");
    {
        // Rewrite `user_version = 40` into a live non-empty `-wal` while keeping a second reader
        // pinned so SQLite leaves `-wal` populated on close, then copy main + `-wal` (without `-shm`).
        let writer = rusqlite::Connection::open(&src_wal_db).expect("open raw writer");
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        let pin = rusqlite::Connection::open(&src_wal_db).expect("open raw pin");
        pin.execute_batch("BEGIN DEFERRED; SELECT COUNT(*) FROM sqlite_master;").unwrap();
        writer.pragma_update(None, "user_version", 40_u32).unwrap();
        let stream_copy = |src_path: &Path, dst_path: &Path| {
            let mut src = fs::File::open(src_path).expect("open source for streaming copy");
            let mut dst = fs::File::create(dst_path).expect("create target for streaming copy");
            std::io::copy(&mut src, &mut dst).expect("stream-copy live file");
            dst.flush().expect("flush copied file");
        };
        stream_copy(&src_wal_db, &s40_wal_db);
        stream_copy(&sidecar(&src_wal_db, "-wal"), &sidecar(&s40_wal_db, "-wal"));
        drop(pin);
        drop(writer);
    }
    assert!(
        fs::metadata(sidecar(&s40_wal_db, "-wal")).unwrap().len() >= 32,
        "precondition: non-current WAL store must have non-empty -wal"
    );
    assert!(!sidecar(&s40_wal_db, "-shm").exists());
    assert!(!sidecar(&s40_wal_db, ".rlock").exists());

    let err_open =
        Engine::open_with_choice_and_config(&s40_wal_db, EmbedderChoice::None, ls_none.clone())
            .expect_err("open on Schema 40 WAL store must fail");
    assert!(
        matches!(err_open, EngineOpenError::IncompatibleSchemaVersion { seen: 40, supported: 41 }),
        "expected IncompatibleSchemaVersion(40, 41) from open, got {err_open:?}"
    );
    assert!(
        !sidecar(&s40_wal_db, "-shm").exists(),
        "open on non-current Schema 40 WAL store must not create -shm"
    );
    assert!(
        !sidecar(&s40_wal_db, ".rlock").exists(),
        "open on non-current Schema 40 WAL store must not create .rlock"
    );

    let err_migrate = Engine::open_with_choice_config_create_and_migrate(
        &s40_wal_db,
        EmbedderChoice::None,
        ls_none.clone(),
        true,
        true,
        Some(bak_dir.clone()),
    )
    .expect_err("migrate=true on Schema 40 WAL store must fail");
    assert!(
        matches!(
            err_migrate,
            EngineOpenError::IncompatibleSchemaVersion { seen: 40, supported: 41 }
        ),
        "expected IncompatibleSchemaVersion(40, 41) from migrate=true, got {err_migrate:?}"
    );
    assert!(
        !sidecar(&s40_wal_db, "-shm").exists(),
        "migrate=true on non-current Schema 40 WAL store must not leave -shm"
    );
    let _ = fs::remove_file(sidecar(&s40_wal_db, ".rlock"));

    let err_ro = Engine::open_readonly_with_config(&s40_wal_db, ls_none.clone())
        .expect_err("open_readonly on Schema 40 WAL store must fail");
    assert!(
        matches!(err_ro, EngineOpenError::IncompatibleSchemaVersion { seen: 40, supported: 41 }),
        "expected IncompatibleSchemaVersion(40, 41) from open_readonly, got {err_ro:?}"
    );

    // (c) P2-2: Corrupt header preserves `E_CORRUPT_HEADER` across all 3 open entry points.
    let corrupt_db = dir.path().join("corrupt-header.sqlite");
    fs::write(&corrupt_db, b"not a valid sqlite database header at all!").unwrap();

    for (label, res) in [
        (
            "open",
            Engine::open_with_choice_and_config(&corrupt_db, EmbedderChoice::None, ls_none.clone()),
        ),
        ("open_readonly", Engine::open_readonly_with_config(&corrupt_db, ls_none.clone())),
    ] {
        let err = res.expect_err("corrupt header must fail");
        match err {
            EngineOpenError::Corruption(detail) => {
                assert_eq!(
                    detail.recovery_hint.code, "E_CORRUPT_HEADER",
                    "{label}: expected E_CORRUPT_HEADER, got {detail:?}"
                );
            }
            other => panic!("{label}: expected Corruption(E_CORRUPT_HEADER), got {other:?}"),
        }
    }
    let err_migrate_corrupt = Engine::open_with_choice_config_create_and_migrate(
        &corrupt_db,
        EmbedderChoice::None,
        ls_none,
        true,
        true,
        Some(bak_dir),
    )
    .expect_err("migrate on corrupt header must fail");
    match err_migrate_corrupt {
        EngineOpenError::Corruption(detail) => {
            assert_eq!(detail.recovery_hint.code, "E_CORRUPT_HEADER");
        }
        EngineOpenError::Io { message } => {
            assert!(
                message.contains("E_CORRUPT_HEADER"),
                "migrate: expected E_CORRUPT_HEADER in Io diagnostic, got {message:?}"
            );
        }
        other => panic!("migrate: expected E_CORRUPT_HEADER diagnostic, got {other:?}"),
    }
}
