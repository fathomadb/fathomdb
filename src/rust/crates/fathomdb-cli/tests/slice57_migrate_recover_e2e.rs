//! Slice 57 (`E57-1` CLI part: `MTP-O1`, `MTP-O2`, `MTP-O3`) — Real CLI binary
//! migration, dirty-closure recovery, doctor contract, and `SIGKILL` crash E2E.
//!
//! Exercises the compiled `fathomdb` CLI binary against real golden fixtures
//! (`golden-0.8.31-schema38.sqlite`, `golden-0.8.32-schema39.sqlite`,
//! `golden-0.8.35-schema40.sqlite`) and fresh Schema 41 stores:
//! 1. `MTP-O1`: `--version`, `doctor data-plane-integrity --json` live exit `71`
//!    exact 6-field schema, bounded vs `--unbounded --json`, `--check` scoped
//!    profile, golden migrations `38 -> 41`, `39 -> 41`, `40 -> 41`, idempotent
//!    repeat `E_MIGRATE_ALREADY_CURRENT`, and `--restore` byte-for-byte
//!    restoration.
//! 2. `MTP-O2`:
//!    (a) Schema `38`/`39`/`40` dirty active erasure debt refuses `migrate`
//!    fail-closed with `E_MIGRATE_PENDING_ERASURE` (exit `70`, zero
//!    backup/DB mutation), while unadmitted `phase='queued'` requests
//!    survive `39/40 -> 41` migration cleanly.
//!    (b) Schema `41` dirty erasure closure clears via
//!    `recover --accept-data-loss --complete-erasures --json` with exit `64`
//!    (`RECOVERY_ACCEPTED_LOSS`), idempotent repeat exits `0`, `100%`
//!    surviving canonical body SHA-256 digests match verbatim, and
//!    `doctor check-integrity --full` exits `0`.
//! 3. `MTP-O3`: Memex `open_fresh` sequence + real child-process `SIGKILL`
//!    under both `SyncMode::Normal` and `SyncMode::Full`.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fathomdb::{
    ArtifactRevisionId, CanonicalHash, Engine, EngineConfig, InitialState, PreparedWrite,
    ProvenancedNodeV1, ReadView, SourceDependencyRegistrationV1, SourceId, SourceLocator,
    SourceRevisionId, SourceVersionId, SyncMode, WriteProvenanceV1,
};
use fathomdb_cli::exit_code;
use fathomdb_engine::EmbedderChoice;
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_fathomdb")
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../dev/fixtures").join(name)
}

fn sha256_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    sha256_bytes(&bytes)
}

fn run_cli_json(args: &[&str]) -> (i32, Value) {
    let out = Command::new(cli_bin()).args(args).output().expect("spawn fathomdb");
    let code = out.status.code().expect("normal exit code");
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    let stderr = String::from_utf8(out.stderr).expect("utf8 stderr");
    let val: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|err| {
        panic!("CLI JSON parse failed: {err}\ncode={code}\nstdout={stdout}\nstderr={stderr}")
    });
    (code, val)
}

fn copy_fixture(dir: &TempDir, fixture_name: &str, dest_name: &str) -> (PathBuf, String) {
    let src = fixture_path(fixture_name);
    let dst = dir.path().join(dest_name);
    fs::copy(&src, &dst)
        .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", src.display(), dst.display()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let digest = sha256_file(&dst);
    (dst, digest)
}

fn dir_entry_count(path: &Path) -> usize {
    if !path.exists() {
        return 0;
    }
    fs::read_dir(path).expect("read dir").count()
}

#[test]
fn mtp_o1_version_dpi_live_lock_and_golden_migrations_38_39_40_to_41() {
    // 1. --version succeeds with semver output.
    let ver_out = Command::new(cli_bin()).arg("--version").output().expect("run --version");
    assert!(ver_out.status.success(), "--version must exit 0");
    let ver_str = String::from_utf8(ver_out.stdout).expect("utf8 version");
    assert!(ver_str.contains("fathomdb"), "unexpected --version output: {ver_str}");

    // 2. Live-locked DB -> `doctor data-plane-integrity --json` exits 71 with exact 6-field schema.
    let lock_dir = TempDir::new().expect("tempdir");
    let locked_db = lock_dir.path().join("live.sqlite");
    let opened = Engine::open(&locked_db).expect("open live db");
    let (live_code, live_json) =
        run_cli_json(&["doctor", "data-plane-integrity", "--json", locked_db.to_str().unwrap()]);
    assert_eq!(live_code, exit_code::LOCK_HELD, "live DPI must exit 71: {live_json}");
    let obj = live_json.as_object().expect("JSON object");
    assert_eq!(obj.len(), 6, "live DPI error must have exact 6 fields: {live_json}");
    assert_eq!(obj["schemaVersion"], "fathomdb.doctor.data-plane-integrity.v1");
    assert_eq!(obj["status"], "error");
    assert_eq!(obj["verb"], "data-plane-integrity");
    assert_eq!(obj["code"], "FDB_DATA_PLANE_INTEGRITY");
    assert_eq!(obj["reason"], "inspection_not_quiescent");
    assert!(obj["fieldPath"].is_string());
    opened.engine.close().expect("close live db");

    // 3. Offline bounded vs --unbounded vs --check scoped profile on clean DB.
    let (b_code, b_json) =
        run_cli_json(&["doctor", "data-plane-integrity", "--json", locked_db.to_str().unwrap()]);
    assert_eq!(b_code, exit_code::OK, "{b_json}");
    assert_eq!(b_json["status"], "clean");

    let (u_code, u_json) = run_cli_json(&[
        "doctor",
        "data-plane-integrity",
        "--unbounded",
        "--json",
        locked_db.to_str().unwrap(),
    ]);
    assert_eq!(u_code, exit_code::OK, "{u_json}");
    assert_eq!(u_json["status"], "clean");
    assert_eq!(u_json["report"]["complete"], true);
    assert_eq!(u_json["report"]["findings"].as_array().unwrap().len(), 0);

    let (c_code, c_json) = run_cli_json(&[
        "doctor",
        "data-plane-integrity",
        "--check",
        "dependency_chain",
        "--check",
        "edge_endpoint_integrity",
        "--json",
        locked_db.to_str().unwrap(),
    ]);
    assert_eq!(c_code, exit_code::OK, "{c_json}");
    assert_eq!(c_json["status"], "clean");

    // 4. Golden migrations 38 -> 41, 39 -> 41, 40 -> 41 + idempotent repeat + --restore + DPI.
    let cases = [
        ("golden-0.8.31-schema38.sqlite", 38_u32),
        ("golden-0.8.32-schema39.sqlite", 39_u32),
        ("golden-0.8.35-schema40.sqlite", 40_u32),
    ];
    for (fixture_name, expected_from) in cases {
        let dir = TempDir::new().expect("tempdir");
        let (db, orig_sha) = copy_fixture(&dir, fixture_name, "target.sqlite");
        let backup_dir = dir.path().join("backups");

        let (code, body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(code, exit_code::OK, "migrate {fixture_name} failed: {body}");
        assert_eq!(body["status"], "ok", "{body}");
        assert_eq!(body["from_version"], expected_from, "{body}");
        assert_eq!(body["to_version"], 41, "{body}");
        let backup_path = body["backup_path"].as_str().expect("backup_path").to_string();

        // Idempotent repeat -> exit 70 E_MIGRATE_ALREADY_CURRENT.
        let (rep_code, rep_body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(rep_code, 70, "repeat migrate must exit 70: {rep_body}");
        assert_eq!(rep_body["code"], "E_MIGRATE_ALREADY_CURRENT", "{rep_body}");

        // Unbounded DPI reports 0 findings post-migration.
        let (dpi_code, dpi_body) = run_cli_json(&[
            "doctor",
            "data-plane-integrity",
            "--unbounded",
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(dpi_code, exit_code::OK, "DPI after migrate {fixture_name}: {dpi_body}");
        assert_eq!(dpi_body["status"], "clean");
        assert_eq!(dpi_body["report"]["complete"], true);
        assert_eq!(dpi_body["report"]["findings"].as_array().unwrap().len(), 0);

        // --restore restores the original fixture byte-for-byte.
        let (rest_code, rest_body) =
            run_cli_json(&["migrate", "--restore", &backup_path, "--json", db.to_str().unwrap()]);
        assert_eq!(rest_code, exit_code::OK, "--restore {fixture_name} failed: {rest_body}");
        assert_eq!(rest_body["restored_schema_version"], expected_from, "{rest_body}");
        assert_eq!(
            sha256_file(&db),
            orig_sha,
            "--restore must restore {fixture_name} byte-for-byte"
        );
    }
}

#[test]
fn mtp_o2_dirty_erasure_blocks_migrate_queued_survives_and_schema41_recover_clears() {
    let _ = fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance);
    // Part (a1): On Schema 38, 39, and 40, dirty active erasure debt refuses `migrate`
    // fail-closed with E_MIGRATE_PENDING_ERASURE (exit 70, zero backup/DB mutation).
    for fixture_name in [
        "golden-0.8.31-schema38.sqlite",
        "golden-0.8.32-schema39.sqlite",
        "golden-0.8.35-schema40.sqlite",
    ] {
        let dir = TempDir::new().expect("tempdir");
        let (db, _orig) = copy_fixture(&dir, fixture_name, "dirty.sqlite");
        let backup_dir = dir.path().join("backups");
        {
            let conn = Connection::open(&db).expect("open fixture");
            conn.execute(
                "INSERT INTO operational_mutations \
                 (collection_name, record_key, op_kind, payload_json, schema_id, write_cursor) \
                 VALUES ('erasure_pending_redaction', 's57-dirty', 'append', '{}', NULL, 9999)",
                [],
            )
            .expect("inject dirty erasure debt");
        }
        let before_sha = sha256_file(&db);

        let (code, body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(code, 70, "dirty {fixture_name} must exit 70: {body}");
        assert_eq!(body["status"], "error", "{body}");
        assert_eq!(body["code"], "E_MIGRATE_PENDING_ERASURE", "{body}");
        assert_eq!(sha256_file(&db), before_sha, "dirty DB must remain untouched");
        assert_eq!(dir_entry_count(&backup_dir), 0, "no backup should be written on refusal");
    }

    // Part (a2): Unadmitted `phase='queued'` requests survive 39/40 -> 41 migration cleanly.
    for fixture_name in ["golden-0.8.32-schema39.sqlite", "golden-0.8.35-schema40.sqlite"] {
        let dir = TempDir::new().expect("tempdir");
        let (db, _orig) = copy_fixture(&dir, fixture_name, "queued.sqlite");
        let backup_dir = dir.path().join("backups");
        let before_queued: i64 = {
            let conn = Connection::open(&db).expect("open fixture");
            conn.query_row(
                "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'queued'",
                [],
                |r| r.get(0),
            )
            .expect("count queued before")
        };
        assert!(before_queued >= 1, "{fixture_name} expected >= 1 queued erasure request");

        let (code, body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(code, exit_code::OK, "queued {fixture_name} must migrate cleanly: {body}");
        assert_eq!(body["to_version"], 41);

        let after_queued: i64 = {
            let conn = Connection::open(&db).expect("open migrated");
            conn.query_row(
                "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'queued'",
                [],
                |r| r.get(0),
            )
            .expect("count queued after")
        };
        assert_eq!(
            after_queued, before_queued,
            "queued erasure requests must survive {fixture_name} -> 41 migration"
        );
    }

    // Part (b): On Schema 41, construct a dirty erasure closure, run
    // `fathomdb recover --accept-data-loss --complete-erasures --json <db>`,
    // verify exit 64 (RECOVERY_ACCEPTED_LOSS), idempotent repeat exits 0,
    // 100% surviving canonical body SHA-256 parity, and doctor check-integrity --full exits 0.
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("schema41_dirty.sqlite");
    let mut expected_survivors: BTreeMap<String, String> = BTreeMap::new();
    {
        let opened = Engine::open(&db).expect("open schema 41 db");
        let src_body = "s57-erased-source-secret-body";
        let src_hash = sha256_bytes(src_body.as_bytes());
        let mut writes = vec![
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: src_body.into(),
                source_id: SourceId::new("src-s57-erase").unwrap(),
                logical_id: Some("erase-orig".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev-s57-orig").unwrap(),
                    SourceVersionId::new("sv-s57-1").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "doc".into(),
                body: "s57-derived-dependent-secret".into(),
                source_id: SourceId::new("src-s57-erase").unwrap(),
                logical_id: Some("erase-dep".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-s57-dep").unwrap(),
                    SourceVersionId::new("sv-s57-1").unwrap(),
                    SourceRevisionId::new("rev-s57-orig").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(src_hash).unwrap(),
                ),
            }),
        ];
        for i in 1..=10 {
            let id = format!("surv-{i:03}");
            let body = format!("s57 surviving canonical payload #{i} verbatim checksum check");
            expected_survivors.insert(id.clone(), sha256_bytes(body.as_bytes()));
            writes.push(PreparedWrite::Node {
                kind: "doc".into(),
                body,
                source_id: SourceId::new(format!("src-surv-{i:03}")).unwrap(),
                logical_id: Some(id),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            });
        }
        opened.engine.write(&writes).expect("write seed");
        opened
            .engine
            .register_source_dependency(
                SourceDependencyRegistrationV1::new("dep-s57-1", "rev-s57-orig", "rev-s57-dep")
                    .unwrap(),
            )
            .expect("register dependency");
        opened.engine.erase_source("src-s57-erase").expect("erase source");
        opened.engine.close().expect("close");
    }

    // Reopen raw SQLite to mark the real dependency closure as incomplete (simulating crash mid-checkpoint).
    let closure_id: String = {
        let conn = Connection::open(&db).expect("open raw");
        let id: String = conn
            .query_row(
                "SELECT closure_operation_id FROM _fathomdb_dependency_closures \
                 WHERE cause = 'source_erased' ORDER BY closure_sequence LIMIT 1",
                [],
                |r| r.get(0),
            )
            .expect("fetch closure id");
        conn.execute(
            "UPDATE _fathomdb_dependency_closures \
             SET phase = 'incomplete', blocker_code = 'wal_checkpoint' \
             WHERE closure_operation_id = ?1",
            [&id],
        )
        .expect("mark closure incomplete");
        id
    };

    let (rec_code, rec_json) = run_cli_json(&[
        "recover",
        "--accept-data-loss",
        "--complete-erasures",
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(
        rec_code,
        exit_code::RECOVERY_ACCEPTED_LOSS,
        "non-empty closure_ids recover must exit 64: {rec_json}"
    );
    let ids = rec_json["closure_ids"].as_array().expect("closure_ids array");
    assert!(ids.iter().any(|v| v.as_str() == Some(closure_id.as_str())), "{rec_json}");

    // Idempotent repeat exits 0.
    let (rep_code, rep_json) = run_cli_json(&[
        "recover",
        "--accept-data-loss",
        "--complete-erasures",
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(rep_code, exit_code::OK, "idempotent repeat recover must exit 0: {rep_json}");

    // 100% surviving canonical body SHA-256 parity.
    {
        let opened = Engine::open(&db).expect("reopen after recover");
        let view = ReadView::default();
        for (id, expected_sha) in &expected_survivors {
            let node = opened
                .engine
                .read_get(id, &view)
                .expect("read_get survivor")
                .unwrap_or_else(|| panic!("survivor {id} missing after recover"));
            assert_eq!(
                &sha256_bytes(node.body.as_bytes()),
                expected_sha,
                "survivor {id} body SHA-256 mismatch"
            );
        }
        opened.engine.close().expect("close after survivor verify");
    }

    // doctor check-integrity --full exits 0.
    let (chk_code, chk_json) =
        run_cli_json(&["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()]);
    assert_eq!(chk_code, exit_code::OK, "check-integrity --full must exit 0: {chk_json}");
}

#[test]
fn mtp_o3_open_fresh_and_sigkill_normal_and_full_recovery() {
    // Child worker branch invoked via env var; stdout/stderr are redirected to null by parent.
    if let (Ok(db_str), Ok(mode_str), Ok(ack_str)) = (
        std::env::var("FATHOMDB_S57_SIGKILL_DB"),
        std::env::var("FATHOMDB_S57_SIGKILL_MODE"),
        std::env::var("FATHOMDB_S57_SIGKILL_ACK"),
    ) {
        let sync_mode = if mode_str == "full" { SyncMode::Full } else { SyncMode::Normal };
        let cfg = EngineConfig::default().with_sync_mode(sync_mode);
        let opened = Engine::open_with_choice_config_and_create(
            PathBuf::from(&db_str),
            EmbedderChoice::None,
            cfg,
            true,
        )
        .expect("child open");
        let mut ack_file =
            OpenOptions::new().create(true).append(true).open(&ack_str).expect("open ack file");
        for seq in 1..=2000_u64 {
            let src = SourceId::new(format!("src-kill-{seq:05}")).unwrap();
            opened
                .engine
                .write(&[PreparedWrite::Node {
                    kind: "note".into(),
                    body: format!("sigkill {mode_str} record {seq:05} payload"),
                    source_id: src,
                    logical_id: Some(format!("kill-{seq:05}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                }])
                .expect("child write");
            writeln!(ack_file, "{seq}").expect("write ack");
            ack_file.flush().expect("flush ack");
        }
        return;
    }

    let current_exe = std::env::current_exe().expect("current_exe");
    for (mode_label, sync_mode) in [("normal", SyncMode::Normal), ("full", SyncMode::Full)] {
        let dir = TempDir::new().expect("tempdir");
        let db = dir.path().join(format!("sigkill_{mode_label}.sqlite"));
        let ack_path = dir.path().join(format!("acks_{mode_label}.txt"));

        // Memex open_fresh style initial open + seed + close.
        {
            let cfg = EngineConfig::default().with_sync_mode(sync_mode);
            let opened =
                Engine::open_with_choice_config_and_create(&db, EmbedderChoice::None, cfg, true)
                    .expect("open_fresh initial");
            opened
                .engine
                .write(&[PreparedWrite::Node {
                    kind: "note".into(),
                    body: "open_fresh baseline anchor".into(),
                    source_id: SourceId::new("src-baseline").unwrap(),
                    logical_id: Some("baseline-0".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                }])
                .expect("write baseline");
            opened.engine.drain(10_000).expect("drain baseline");
            opened.engine.close().expect("close baseline");
        }

        let mut child = Command::new(&current_exe)
            .args(["--exact", "mtp_o3_open_fresh_and_sigkill_normal_and_full_recovery"])
            .env("FATHOMDB_S57_SIGKILL_DB", &db)
            .env("FATHOMDB_S57_SIGKILL_MODE", mode_label)
            .env("FATHOMDB_S57_SIGKILL_ACK", &ack_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sigkill child");

        // Wait until child has ACK'd >= 20 commits, then kill abruptly with SIGKILL.
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut ack_count = 0_usize;
        while Instant::now() < deadline {
            if let Ok(raw) = fs::read_to_string(&ack_path) {
                ack_count = raw.lines().count();
                if ack_count >= 20 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ack_count >= 20, "child {mode_label} did not reach 20 ACKs (got {ack_count})");
        child.kill().expect("SIGKILL child");
        let _ = child.wait();

        let acked_seqs: Vec<u64> = fs::read_to_string(&ack_path)
            .expect("read acks")
            .lines()
            .filter_map(|l| l.trim().parse::<u64>().ok())
            .collect();
        let max_acked = *acked_seqs.iter().max().expect("non-empty acks");

        // Reopen cleanly after SIGKILL.
        let cfg = EngineConfig::default().with_sync_mode(sync_mode);
        let reopened =
            Engine::open_with_choice_config_and_create(&db, EmbedderChoice::None, cfg, false)
                .expect("reopen after SIGKILL");
        let view = ReadView::default();
        assert!(
            reopened.engine.read_get("baseline-0", &view).expect("read baseline").is_some(),
            "baseline must survive SIGKILL ({mode_label})"
        );

        // Under SyncMode::Full, ZERO acknowledged commits may be lost on process SIGKILL.
        if sync_mode == SyncMode::Full {
            for seq in 1..=max_acked {
                let id = format!("kill-{seq:05}");
                assert!(
                    reopened.engine.read_get(&id, &view).expect("read acked").is_some(),
                    "SyncMode::Full lost ACK'd commit {id} after SIGKILL"
                );
            }
        }
        reopened.engine.drain(10_000).expect("drain post-SIGKILL");
        let engine_check = reopened
            .engine
            .check_integrity(fathomdb::CheckIntegrityOpts { full: true })
            .expect("engine check_integrity(--full)");
        assert_eq!(engine_check.physical, fathomdb::Section::Clean);
        assert_eq!(engine_check.logical, fathomdb::Section::Clean);
        assert_eq!(engine_check.semantic, fathomdb::Section::Clean);
        reopened.engine.close().expect("close post-SIGKILL");

        // Discharge normal-write FTS5 retained-terms sanitation certificate so offline
        // `doctor check-integrity --full` exits 0 with all 3 sections clean.
        let (clr_code, clr_json) = run_cli_json(&[
            "recover",
            "--accept-data-loss",
            "--complete-erasures",
            "--json",
            db.to_str().unwrap(),
        ]);
        assert!(
            clr_code == exit_code::OK || clr_code == exit_code::RECOVERY_ACCEPTED_LOSS,
            "recover --complete-erasures post-SIGKILL ({mode_label}): code={clr_code} {clr_json}"
        );

        let (chk_code, chk_json) =
            run_cli_json(&["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()]);
        assert_eq!(
            chk_code,
            exit_code::OK,
            "check-integrity post-SIGKILL ({mode_label}): {chk_json}"
        );

        let (dpi_code, dpi_json) = run_cli_json(&[
            "doctor",
            "data-plane-integrity",
            "--unbounded",
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(dpi_code, exit_code::OK, "DPI post-SIGKILL ({mode_label}): {dpi_json}");
        assert_eq!(dpi_json["status"], "clean");
        assert_eq!(dpi_json["report"]["findings"].as_array().unwrap().len(), 0);
    }
}
