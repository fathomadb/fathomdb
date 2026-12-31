//! End-to-end binary execution tests for `fathomdb migrate` (Schema 37..=39 -> 40).

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

use fathomdb::Engine;
use rusqlite::Connection;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const GOLDEN_SCHEMA_37_SHA256: &str =
    "59d56eabb9a6e817168c5c540b4bb2ec6eb7f741fb24a72c7617df4aa5004548";
const GOLDEN_SCHEMA_38_SHA256: &str =
    "e0a078bde37ec3e973bba8b03c9bfb7c42505b16da1b038ca946fb08332c8036";
const GOLDEN_SCHEMA_39_SHA256: &str =
    "8f2a4cb11bc670e7a245f733436a180bb6287d761296efbfaaf1be795121e680";
const GOLDEN_SCHEMA_40_SHA256: &str =
    "53e23f16cbb05861519bc27df950898b3e14385a88ff93e2a771196baa5e92a9";
const GOLDEN_SCHEMA_41_SHA256: &str =
    "8c1eb1a36c7b926691bd4ea5e97fd4b38d408eeef966c7440ef1bbcce113e33b";

fn golden_schema_37_path() -> PathBuf {
    if let Some(path) =
        std::env::var_os("FATHOMDB_GOLDEN_SCHEMA_37_PATH").filter(|value| !value.is_empty())
    {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.30-schema37.sqlite")
}

fn golden_schema_38_path() -> PathBuf {
    if let Some(path) =
        std::env::var_os("FATHOMDB_GOLDEN_SCHEMA_38_PATH").filter(|value| !value.is_empty())
    {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.31-schema38.sqlite")
}

fn golden_schema_39_path() -> PathBuf {
    if let Some(path) =
        std::env::var_os("FATHOMDB_GOLDEN_SCHEMA_39_PATH").filter(|value| !value.is_empty())
    {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.32-schema39.sqlite")
}

fn golden_schema_40_path() -> PathBuf {
    if let Some(path) =
        std::env::var_os("FATHOMDB_GOLDEN_SCHEMA_40_PATH").filter(|value| !value.is_empty())
    {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.35-schema40.sqlite")
}

fn golden_schema_41_path() -> PathBuf {
    if let Some(path) =
        std::env::var_os("FATHOMDB_GOLDEN_SCHEMA_41_PATH").filter(|value| !value.is_empty())
    {
        return PathBuf::from(path);
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.39-schema41.sqlite")
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn configure_test_runtime() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance)
        .expect("configure test runtime");
}

fn copy_golden(dir: &TempDir, name: &str) -> PathBuf {
    configure_test_runtime();
    let dst = dir.path().join(name);
    let src = golden_schema_37_path();
    fs::copy(&src, &dst).unwrap_or_else(|err| {
        panic!("copy golden schema-37 fixture from {}: {err}", src.display())
    });
    assert_eq!(sha256_file(&dst), GOLDEN_SCHEMA_37_SHA256, "golden fixture checksum mismatch");
    dst
}

fn copy_golden_38(dir: &TempDir, name: &str) -> PathBuf {
    configure_test_runtime();
    let dst = dir.path().join(name);
    let src = golden_schema_38_path();
    fs::copy(&src, &dst).unwrap_or_else(|err| {
        panic!("copy golden schema-38 fixture from {}: {err}", src.display())
    });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert_eq!(sha256_file(&dst), GOLDEN_SCHEMA_38_SHA256, "golden schema-38 checksum mismatch");
    dst
}

fn dir_file_count(path: &Path) -> usize {
    if !path.exists() {
        return 0;
    }
    fs::read_dir(path).unwrap().count()
}

fn run_cli_raw(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args(args)
        .output()
        .expect("spawn fathomdb binary");
    (
        output.status.code().expect("normal exit code"),
        String::from_utf8(output.stdout).expect("utf8 stdout"),
        String::from_utf8(output.stderr).expect("utf8 stderr"),
    )
}

fn run_cli_json(args: &[&str]) -> (i32, Value) {
    let (code, stdout, stderr) = run_cli_raw(args);
    let value: Value = serde_json::from_str(&stdout).unwrap_or_else(|err| {
        panic!("invalid JSON stdout: {err}\nstdout={stdout}\nstderr={stderr}")
    });
    (code, value)
}

#[test]
fn migrate_lock_held_exits_71_with_json_error_and_no_backup() {
    let dir = TempDir::new().unwrap();
    let db = copy_golden(&dir, "locked.sqlite");
    let backup_dir = dir.path().join("backups");

    let mut lock_os = db.as_os_str().to_os_string();
    lock_os.push(".lock");
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(PathBuf::from(lock_os))
        .unwrap();
    lock_file.try_lock().unwrap();

    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 71, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "error");
    assert_eq!(body["code"], "E_MIGRATE_LOCK_HELD");
    assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
    assert_eq!(dir_file_count(&backup_dir), 0);
    assert_eq!(sha256_file(&db), GOLDEN_SCHEMA_37_SHA256);

    drop(lock_file);
}

#[test]
fn migrate_wrong_versions_36_39_40_exit_70_untouched() {
    configure_test_runtime();
    let dir = TempDir::new().unwrap();
    let backup_dir = dir.path().join("backups");

    // Version 39 (fresh) -> AlreadyCurrent (exit 70)
    let db39 = dir.path().join("v39.sqlite");
    {
        let opened = Engine::open(&db39).unwrap();
        opened.engine.close().unwrap();
    }
    let before39 = sha256_file(&db39);
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db39.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "error");
    assert_eq!(body["code"], "E_MIGRATE_ALREADY_CURRENT");
    assert_eq!(sha256_file(&db39), before39);
    assert_eq!(dir_file_count(&backup_dir), 0);

    // Versions 36 and 43 -> UnsupportedVersion (exit 70)
    for version in [36u32, 43u32] {
        let db = copy_golden(&dir, &format!("v{version}.sqlite"));
        {
            let conn = Connection::open(&db).unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
        }
        let before = sha256_file(&db);
        let (code, body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(code, 70, "version={version}: {body}");
        assert_eq!(body["verb"], "migrate");
        assert_eq!(body["status"], "error");
        assert_eq!(body["code"], "E_MIGRATE_UNSUPPORTED_VERSION");
        assert_eq!(sha256_file(&db), before);
        assert_eq!(dir_file_count(&backup_dir), 0);
    }
}

#[test]
fn migrate_pending_erasure_exits_70_without_backup_or_mutation() {
    let dir = TempDir::new().unwrap();
    let db = copy_golden(&dir, "pending_erasure.sqlite");
    let backup_dir = dir.path().join("backups");

    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT INTO operational_mutations(
                collection_name, record_key, op_kind, payload_json, schema_id, write_cursor
             ) VALUES ('erasure_pending_redaction', 'r1', 'append', '{}', NULL, 99)",
            [],
        )
        .unwrap();
    }
    let before = sha256_file(&db);

    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "error");
    assert_eq!(body["code"], "E_MIGRATE_PENDING_ERASURE");
    assert_eq!(sha256_file(&db), before);
    assert_eq!(dir_file_count(&backup_dir), 0);
}

#[test]
fn migrate_dangling_edges_fail_closed_70_and_superseded_only_admitted_0() {
    let dir = TempDir::new().unwrap();

    // 1. Dangling edge endpoint -> exit 70, E_MIGRATE_DANGLING_EDGES, no backup, DB untouched
    let dangling_db = copy_golden(&dir, "dangling.sqlite");
    let dangling_backup = dir.path().join("backups_dangling");
    {
        let conn = Connection::open(&dangling_db).unwrap();
        conn.execute(
            "INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, source_id)
             VALUES (50, 'relates', 'ver:1', 'missing:node', 'src-keep-1')",
            [],
        )
        .unwrap();
    }
    let before_dangling = sha256_file(&dangling_db);

    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        dangling_backup.to_str().unwrap(),
        "--json",
        dangling_db.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "error");
    assert_eq!(body["code"], "E_MIGRATE_DANGLING_EDGES");
    assert_eq!(body["preflight"]["dangling_edge_endpoints"], 1);
    assert_eq!(body["preflight"]["superseded_edge_endpoints"], 0);
    assert_eq!(dir_file_count(&dangling_backup), 0);
    assert_eq!(sha256_file(&dangling_db), before_dangling);

    // 2. Superseded-only target endpoint (dangling == 0, superseded == 1) -> exit 0
    let sup_db = copy_golden(&dir, "superseded.sqlite");
    let sup_backup = dir.path().join("backups_superseded");
    {
        let conn = Connection::open(&sup_db).unwrap();
        conn.execute(
            "DELETE FROM canonical_attributes
             WHERE write_cursor IN (
                 SELECT write_cursor FROM canonical_nodes
                 WHERE logical_id = 'req:1' AND superseded_at IS NULL
             )",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE canonical_nodes SET superseded_at = 7 WHERE logical_id = 'req:1' AND superseded_at IS NULL",
            [],
        )
        .unwrap();
    }
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        sup_backup.to_str().unwrap(),
        "--json",
        sup_db.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["from_version"], 37);
    assert_eq!(body["to_version"], 42);
    assert_eq!(body["preflight"]["dangling_edge_endpoints"], 0);
    assert_eq!(body["preflight"]["superseded_edge_endpoints"], 1);
    assert_eq!(body["integrity"]["status"], "clean");
    assert_eq!(body["integrity"]["full"], true);

    let (doc_code, doc_body) =
        run_cli_json(&["doctor", "check-integrity", "--full", "--json", sup_db.to_str().unwrap()]);
    assert_eq!(doc_code, 0, "{doc_body}");
}

#[test]
fn migrate_golden_schema_37_db_json_and_human_and_full_integrity_check() {
    let dir = TempDir::new().unwrap();

    // JSON mode on golden copy (37 -> 38 -> 39 preserving original schema-37 backup)
    let db = copy_golden(&dir, "golden_json.sqlite");
    let backup_dir = dir.path().join("backups_json");
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["from_version"], 37);
    assert_eq!(body["to_version"], 42);
    assert_eq!(body["backup_sha256"], GOLDEN_SCHEMA_37_SHA256);
    assert_eq!(body["completed_steps"].as_array().unwrap().len(), 5);
    assert_eq!(
        dir_file_count(&backup_dir),
        2,
        "chained 37->42 must create exactly one backup + .sha256"
    );
    assert_eq!(body["preflight"]["dangling_edge_endpoints"], 0);
    assert_eq!(body["preflight"]["superseded_edge_endpoints"], 0);
    assert_eq!(body["integrity"]["status"], "clean");
    assert_eq!(body["integrity"]["full"], true);

    let backup_path = PathBuf::from(body["backup_path"].as_str().expect("backup_path string"));
    assert!(backup_path.is_file());
    assert_eq!(sha256_file(&backup_path), GOLDEN_SCHEMA_37_SHA256);

    // Follow-up doctor check-integrity --full exits 0
    let (doc_code, doc_body) =
        run_cli_json(&["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()]);
    assert_eq!(doc_code, 0, "{doc_body}");
    assert_eq!(doc_body["verb"], "check-integrity");
    assert_eq!(doc_body["physical"]["status"], "clean");
    assert_eq!(doc_body["logical"]["status"], "clean");
    assert_eq!(doc_body["semantic"]["status"], "clean");

    // Verify `_fathomdb_projection_registry` upgraded cleanly to PRIMARY KEY(entity_class, name).
    {
        let conn = Connection::open(&db).unwrap();
        let mut pk_cols: Vec<(i64, String)> = conn
            .prepare("PRAGMA table_info(_fathomdb_projection_registry)")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, i64>(5)?, r.get::<_, String>(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .into_iter()
            .filter(|(pk, _)| *pk > 0)
            .collect();
        pk_cols.sort_by_key(|(pk, _)| *pk);
        assert_eq!(pk_cols, vec![(1, "entity_class".to_string()), (2, "name".to_string())]);
    }

    // Human text mode on a second golden copy
    let db_human = copy_golden(&dir, "golden_human.sqlite");
    let backup_human = dir.path().join("backups_human");
    let (human_code, stdout, stderr) = run_cli_raw(&[
        "migrate",
        "--backup-dir",
        backup_human.to_str().unwrap(),
        db_human.to_str().unwrap(),
    ]);
    assert_eq!(human_code, 0, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("37") && stdout.contains("42"), "stdout={stdout}");
    assert!(stdout.contains(GOLDEN_SCHEMA_37_SHA256), "stdout={stdout}");
}

#[test]
fn migrate_golden_schema_38_db_json_and_human_and_full_integrity_check() {
    let dir = TempDir::new().unwrap();

    // JSON mode on golden Schema-38 copy (38 -> 42)
    let db = copy_golden_38(&dir, "golden38_json.sqlite");
    let backup_dir = dir.path().join("backups_38_json");
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["from_version"], 38);
    assert_eq!(body["to_version"], 42);
    assert_eq!(body["backup_sha256"], GOLDEN_SCHEMA_38_SHA256);
    assert_eq!(body["completed_steps"].as_array().unwrap().len(), 4);
    assert_eq!(
        dir_file_count(&backup_dir),
        2,
        "chained 38->42 must create exactly one backup + .sha256"
    );
    assert_eq!(body["preflight"]["dangling_edge_endpoints"], 0);
    assert_eq!(body["preflight"]["superseded_edge_endpoints"], 0);
    assert_eq!(body["integrity"]["status"], "clean");
    assert_eq!(body["integrity"]["full"], true);

    let backup_path = PathBuf::from(body["backup_path"].as_str().expect("backup_path string"));
    assert!(backup_path.is_file());
    assert_eq!(sha256_file(&backup_path), GOLDEN_SCHEMA_38_SHA256);

    // Follow-up doctor check-integrity --full exits 0
    let (doc_code, doc_body) =
        run_cli_json(&["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()]);
    assert_eq!(doc_code, 0, "{doc_body}");
    assert_eq!(doc_body["verb"], "check-integrity");
    assert_eq!(doc_body["physical"]["status"], "clean");
    assert_eq!(doc_body["logical"]["status"], "clean");
    assert_eq!(doc_body["semantic"]["status"], "clean");

    // Verify `_fathomdb_projection_registry` upgraded cleanly to PRIMARY KEY(entity_class, name).
    {
        let conn = Connection::open(&db).unwrap();
        let mut pk_cols: Vec<(i64, String)> = conn
            .prepare("PRAGMA table_info(_fathomdb_projection_registry)")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, i64>(5)?, r.get::<_, String>(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .into_iter()
            .filter(|(pk, _)| *pk > 0)
            .collect();
        pk_cols.sort_by_key(|(pk, _)| *pk);
        assert_eq!(pk_cols, vec![(1, "entity_class".to_string()), (2, "name".to_string())]);
    }

    // Human text mode on a second golden Schema-38 copy
    let db_human = copy_golden_38(&dir, "golden38_human.sqlite");
    let backup_human = dir.path().join("backups_38_human");
    let (human_code, stdout, stderr) = run_cli_raw(&[
        "migrate",
        "--backup-dir",
        backup_human.to_str().unwrap(),
        db_human.to_str().unwrap(),
    ]);
    assert_eq!(human_code, 0, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("38") && stdout.contains("42"), "stdout={stdout}");
    assert!(stdout.contains(GOLDEN_SCHEMA_38_SHA256), "stdout={stdout}");
}

#[test]
fn golden_0832_schema39_fixture_invariants() {
    let path = golden_schema_39_path();
    let bytes = fs::read(&path)
        .unwrap_or_else(|err| panic!("read golden schema-39 fixture {}: {err}", path.display()));
    assert!(bytes.len() <= 1_572_864, "golden-0.8.32-schema39.sqlite exceeds 1.5 MiB");
    assert_eq!(sha256_file(&path), GOLDEN_SCHEMA_39_SHA256, "golden schema-39 checksum mismatch");
    assert!(
        !bytes.windows(b"CANARY_ERASED_PII".len()).any(|w| w == b"CANARY_ERASED_PII"),
        "CANARY_ERASED_PII must be absent from raw golden-0.8.32-schema39.sqlite bytes"
    );

    let dir = TempDir::new().unwrap();
    let copy = dir.path().join("golden39.sqlite");
    fs::copy(&path, &copy).unwrap();
    let conn = Connection::open(&copy).unwrap();
    let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(uv, 39);
    let fts_san_raw: String = conn
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key = '_fathomdb_fts_sanitation'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let fts_san: serde_json::Value = serde_json::from_str(&fts_san_raw).unwrap();
    assert_eq!(
        fts_san.get("phase").and_then(|v| v.as_str()),
        Some("clean"),
        "golden-0.8.32-schema39.sqlite must have clean FTS sanitation so Slice 20+ upgrades do not trip PendingErasure: {fts_san_raw}"
    );
    let queued: i64 = conn
        .query_row(
            "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'queued'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(queued, 1);
    let completed: i64 = conn
        .query_row(
            "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'complete'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(completed >= 1);
    let scopes: i64 = conn
        .query_row("SELECT count(DISTINCT scope) FROM canonical_nodes", [], |r| r.get(0))
        .unwrap();
    assert!(scopes >= 2, "expected multi-scope nodes");
    let superseded: i64 = conn
        .query_row(
            "SELECT count(*) FROM canonical_nodes WHERE superseded_at IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(superseded >= 1, "expected at least 1 superseded node");
    for table in [
        "canonical_nodes",
        "canonical_edges",
        "canonical_attributes",
        "canonical_property_values",
        "_fathomdb_source_versions",
        "_fathomdb_source_links",
        "_fathomdb_source_dependencies",
        "_fathomdb_vector_kinds",
        "_fathomdb_vector_rows",
        "_fathomdb_vector_spans",
        "_fathomdb_projection_registry",
        "_fathomdb_projection_state",
        "search_index_edges",
        "operational_collections",
        "operational_state",
        "operational_mutations",
    ] {
        let count: i64 =
            conn.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| r.get(0)).unwrap();
        assert!(count >= 1, "expected >= 1 row in {table} for SM-AC-10 coverage, got {count}");
    }
    assert!(
        !path.with_extension("sqlite-wal").exists(),
        "golden fixture must not carry a committed -wal sidecar"
    );
}

#[test]
fn golden_0835_schema40_fixture_invariants() {
    configure_test_runtime();
    let path = golden_schema_40_path();
    let bytes = fs::read(&path)
        .unwrap_or_else(|err| panic!("read golden schema-40 fixture {}: {err}", path.display()));
    assert!(bytes.len() <= 1_572_864, "golden-0.8.35-schema40.sqlite exceeds 1.5 MiB");
    assert_eq!(sha256_file(&path), GOLDEN_SCHEMA_40_SHA256, "golden schema-40 checksum mismatch");
    assert!(
        !bytes.windows(b"CANARY_ERASED_PII".len()).any(|w| w == b"CANARY_ERASED_PII"),
        "CANARY_ERASED_PII must be absent from raw golden-0.8.35-schema40.sqlite bytes"
    );
    for suffix in ["-wal", "-shm", ".lock"] {
        assert!(
            !PathBuf::from(format!("{}{suffix}", path.display())).exists(),
            "golden schema-40 fixture must not carry a committed {suffix} sidecar"
        );
    }

    let dir = TempDir::new().unwrap();
    let copy = dir.path().join("golden40.sqlite");
    fs::copy(&path, &copy).unwrap();
    // Run read-only migration preflight via the CLI-configured facade (which enables
    // `legacy-vec0-migrate`) so `sqlite-vec` is registered in-process across both
    // Slice 40 and Slice 50+ (when `Engine::open` stops registering `vec0`).
    let plan = fathomdb::plan_migration_chain(&copy).unwrap();
    assert_eq!(plan.from_version, 40);
    let conn = Connection::open(&copy).unwrap();
    let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(uv, 40);
    let fts_san_raw: String = conn
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key = '_fathomdb_fts_sanitation'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let fts_san: serde_json::Value = serde_json::from_str(&fts_san_raw).unwrap();
    assert_eq!(
        fts_san.get("phase").and_then(|v| v.as_str()),
        Some("clean"),
        "golden-0.8.35-schema40.sqlite must have clean FTS sanitation: {fts_san_raw}"
    );
    let queued: i64 = conn
        .query_row(
            "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'queued'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(queued, 1);
    let completed: i64 = conn
        .query_row(
            "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'complete'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(completed >= 1);
    let scopes: i64 = conn
        .query_row("SELECT count(DISTINCT scope) FROM canonical_nodes", [], |r| r.get(0))
        .unwrap();
    assert!(scopes >= 2, "expected multi-scope nodes");
    let superseded: i64 = conn
        .query_row(
            "SELECT count(*) FROM canonical_nodes WHERE superseded_at IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(superseded >= 1, "expected at least 1 superseded node");
    for table in [
        "canonical_nodes",
        "canonical_edges",
        "canonical_attributes",
        "canonical_property_values",
        "_fathomdb_source_versions",
        "_fathomdb_source_links",
        "_fathomdb_source_dependencies",
        "_fathomdb_vector_kinds",
        "_fathomdb_vector_rows",
        "_fathomdb_vector_spans",
        "_fathomdb_projection_registry",
        "_fathomdb_projection_state",
        "search_index_edges",
        "operational_collections",
        "operational_state",
        "operational_mutations",
    ] {
        let count: i64 =
            conn.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| r.get(0)).unwrap();
        assert!(count >= 1, "expected >= 1 row in {table}, got {count}");
    }

    // Path A migration richness invariants: pinned mean_vec, multi-scope/lifecycle/edge_fact,
    // and all 4 Filterable attr_<hex> states (String, empty String "", Bool(false), absent "").
    let mean_len: Option<i64> = conn
        .query_row(
            "SELECT length(mean_vec) FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mean_len, Some(384 * 4), "expected pinned 384-d mean_vec");
    let vec_rows: Vec<(String, String, i64, i64, String, String, String)> = conn
        .prepare(
            "SELECT source_type, kind, lifecycle, valid_until, scope, attr_746167, attr_666c6167
             FROM vector_default ORDER BY rowid ASC",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(vec_rows.len() >= 7, "expected >= 7 vector_default rows, got {}", vec_rows.len());
    assert!(
        vec_rows.iter().any(|r| r.0 == "edge_fact" && r.3 == 1_849_999_999),
        "expected edge_fact vector with finite inclusive valid_until (t_invalid - 1)"
    );
    assert!(vec_rows.iter().any(|r| r.2 == 1), "expected lifecycle=1 (pending) vector row");
    assert!(vec_rows.iter().any(|r| r.2 == 2), "expected lifecycle=2 (superseded) vector row");
    assert!(vec_rows.iter().any(|r| r.4 == "tenant-alpha"), "expected tenant-alpha scoped vector");
    assert!(vec_rows.iter().any(|r| r.5 == "\u{1}alpha"), "expected non-empty String attr");
    assert!(vec_rows.iter().any(|r| r.5 == "\u{1}"), "expected present empty String(\"\") attr");
    assert!(vec_rows.iter().any(|r| r.5.is_empty()), "expected absent attr sentinel \"\"");
    assert!(vec_rows.iter().any(|r| r.6 == "\u{2}b:0"), "expected Bool(false) attr");
    assert!(vec_rows.iter().any(|r| r.6 == "\u{2}b:1"), "expected Bool(true) attr");
}

#[test]
fn migrate_golden_schema_39_plan_allow_current_restore_and_history() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("golden39.sqlite");
    fs::copy(golden_schema_39_path(), &db).unwrap();
    let before_sha = sha256_file(&db);
    let lock = PathBuf::from(format!("{}.lock", db.display()));
    assert!(!lock.exists());

    // 1) --plan / --dry-run exits 0, mutates neither DB nor .lock
    let (plan_code, plan_body) =
        run_cli_json(&["migrate", "--plan", "--json", db.to_str().unwrap()]);
    assert_eq!(plan_code, 0, "{plan_body}");
    assert_eq!(plan_body["mode"], "plan");
    assert_eq!(plan_body["status"], "plan");
    assert_eq!(plan_body["from_version"], 39);
    assert_eq!(plan_body["to_version"], 42);
    assert_eq!(plan_body["steps"].as_array().unwrap().len(), 3);
    assert_eq!(plan_body["steps"][0]["step_id"], "S40-LEDGER");
    assert_eq!(plan_body["steps"][1]["step_id"], "S41-PATH-A-VECTOR");
    assert_eq!(plan_body["steps"][2]["step_id"], "S42-SCALE-RETENTION");
    assert_eq!(plan_body["queued_erasure_requests"], 1);
    assert_eq!(sha256_file(&db), before_sha);
    assert!(!lock.exists(), "--plan must not leave .lock behind");

    // 2) Parent-dir collision refused fail-closed with E_MIGRATE_BACKUP_DIR
    let (coll_code, coll_body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        dir.path().to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(coll_code, 70, "{coll_body}");
    assert_eq!(coll_body["code"], "E_MIGRATE_BACKUP_DIR");
    assert_eq!(sha256_file(&db), before_sha);
    assert!(!lock.exists(), "backup-dir refusal must clean up created .lock");

    // 3) Real 39 -> 42 upgrade preserves phase='queued' & 0 CANARY_ERASED_PII bytes
    let backup_dir = dir.path().join("backups");
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["from_version"], 39);
    assert_eq!(body["to_version"], 42);
    assert_eq!(body["queued_erasure_requests"], 1);
    assert_eq!(body["completed_steps"].as_array().unwrap().len(), 3);
    assert_eq!(body["completed_steps"][0]["step_id"], "S40-LEDGER");
    assert_eq!(body["completed_steps"][1]["step_id"], "S41-PATH-A-VECTOR");
    assert_eq!(body["completed_steps"][2]["step_id"], "S42-SCALE-RETENTION");
    assert_eq!(dir_file_count(&backup_dir), 2);

    let upgraded_bytes = fs::read(&db).unwrap();
    assert!(
        !upgraded_bytes.windows(b"CANARY_ERASED_PII".len()).any(|w| w == b"CANARY_ERASED_PII"),
        "CANARY_ERASED_PII must remain absent after 39->42 upgrade"
    );
    {
        let conn = Connection::open(&db).unwrap();
        let queued: i64 = conn
            .query_row(
                "SELECT count(*) FROM _fathomdb_erasure_requests WHERE phase = 'queued'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(queued, 1, "HITL-3: phase='queued' erasure request must survive migrate");
    }

    // 4) doctor migration-history reports S40-LEDGER, S41-PATH-A-VECTOR, and S42-SCALE-RETENTION audit rows
    let (hist_code, hist_body) =
        run_cli_json(&["doctor", "migration-history", "--json", db.to_str().unwrap()]);
    assert_eq!(hist_code, 0, "{hist_body}");
    assert_eq!(hist_body["verb"], "migration-history");
    assert_eq!(hist_body["schema_version"], 42);
    let entries = hist_body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["from_version"], 39);
    assert_eq!(entries[0]["to_version"], 40);
    assert_eq!(entries[0]["step_id"], "S40-LEDGER");
    assert_eq!(entries[0]["mode"], "offline_migrate");
    assert_eq!(entries[0]["backup_sha256"], GOLDEN_SCHEMA_39_SHA256);
    assert_eq!(entries[1]["from_version"], 40);
    assert_eq!(entries[1]["to_version"], 41);
    assert_eq!(entries[1]["step_id"], "S41-PATH-A-VECTOR");
    assert_eq!(entries[2]["from_version"], 41);
    assert_eq!(entries[2]["to_version"], 42);
    assert_eq!(entries[2]["step_id"], "S42-SCALE-RETENTION");

    // 5) --allow-current exits 0 with status="already_current"
    let (cur_code, cur_body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--allow-current",
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(cur_code, 0, "{cur_body}");
    assert_eq!(cur_body["status"], "already_current");

    // 6) --restore reverts cleanly back to Schema 39 and removes stale sidecars
    let backup_path = PathBuf::from(body["backup_path"].as_str().unwrap());
    let (rest_code, rest_body) = run_cli_json(&[
        "migrate",
        "--restore",
        backup_path.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(rest_code, 0, "{rest_body}");
    assert_eq!(rest_body["mode"], "restore");
    assert_eq!(rest_body["restored_schema_version"], 39);
    assert_eq!(sha256_file(&db), GOLDEN_SCHEMA_39_SHA256);
}

#[test]
fn restore_rejects_tampered_sha256_and_corrupt_backup_without_touching_live_db() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("live.sqlite");
    let opened = Engine::open(&db).unwrap();
    opened.engine.close().unwrap();
    let live_sha_before = sha256_file(&db);

    // 1) Tampered .sha256 receipt is refused without touching live DB.
    let bad_sha_backup = dir.path().join("bad_sha.sqlite");
    fs::copy(&db, &bad_sha_backup).unwrap();
    fs::write(
        dir.path().join("bad_sha.sqlite.sha256"),
        format!("{}  bad_sha.sqlite\n", "0".repeat(64)),
    )
    .unwrap();
    let (code, body) = run_cli_json(&[
        "migrate",
        "--restore",
        bad_sha_backup.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(sha256_file(&db), live_sha_before);

    // 2) Corrupt backup file with a MATCHING .sha256 receipt must fail PRAGMA integrity_check
    //    on .restore.part BEFORE overwriting the live DB!
    let corrupt_backup = dir.path().join("corrupt_backup.sqlite");
    fs::write(&corrupt_backup, b"not-a-valid-sqlite-database-at-all-0123456789").unwrap();
    let corrupt_sha = sha256_file(&corrupt_backup);
    fs::write(
        dir.path().join("corrupt_backup.sqlite.sha256"),
        format!("{corrupt_sha}  corrupt_backup.sqlite\n"),
    )
    .unwrap();
    let (code, body) = run_cli_json(&[
        "migrate",
        "--restore",
        corrupt_backup.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(
        sha256_file(&db),
        live_sha_before,
        "corrupt backup must NOT overwrite live DB before integrity_check"
    );
}

#[test]
fn doctor_migration_history_safe_on_live_engine_and_readonly_dir_with_zero_wal() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("live_history.sqlite");
    let opened = Engine::open(&db).unwrap();

    // 1) Running doctor migration-history against a live open Engine succeeds and
    //    leaves the live Engine healthy.
    let (code, body) =
        run_cli_json(&["doctor", "migration-history", "--json", db.to_str().unwrap()]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["schema_version"], 42);
    let entries = body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["mode"], "bootstrap");
    opened.engine.close().unwrap();

    // 2) Quiescent DB with a 0-byte -wal file in a read-only directory succeeds via immutable=1.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_dir = dir.path().join("ro_dir");
        fs::create_dir(&ro_dir).unwrap();
        let ro_db = ro_dir.join("quiescent.sqlite");
        fs::copy(&db, &ro_db).unwrap();
        fs::write(ro_dir.join("quiescent.sqlite-wal"), b"").unwrap();
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let (ro_code, ro_body) =
            run_cli_json(&["doctor", "migration-history", "--json", ro_db.to_str().unwrap()]);
        // Restore perms before assertions so TempDir cleanup always succeeds.
        fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(ro_code, 0, "{ro_body}");
        assert_eq!(ro_body["schema_version"], 42);
        assert!(!ro_dir.join("quiescent.sqlite-shm").exists());
    }
}

#[test]
fn migrate_golden_schema_40_to_41_path_a_cli_end_to_end() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("golden40_e2e.sqlite");
    fs::copy(golden_schema_40_path(), &db).unwrap();
    let backup_dir = dir.path().join("backups_40");

    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["from_version"], 40);
    assert_eq!(body["to_version"], 42);
    assert_eq!(body["backup_sha256"], GOLDEN_SCHEMA_40_SHA256);
    assert_eq!(body["completed_steps"].as_array().unwrap().len(), 2);
    assert_eq!(body["completed_steps"][0]["step_id"], "S41-PATH-A-VECTOR");
    assert_eq!(body["completed_steps"][1]["step_id"], "S42-SCALE-RETENTION");
    assert_eq!(body["integrity"]["status"], "clean");
    assert_eq!(body["integrity"]["full"], true);

    {
        let conn = Connection::open(&db).unwrap();
        let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(uv, 42);
        let vec0_tables: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND (name='vector_default' OR name LIKE 'vector_default\\_%' ESCAPE '\\')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vec0_tables, 0, "vec0 tables must be dropped after 40->42 CLI migrate");
        let path_a_rows: i64 = conn
            .query_row("SELECT count(*) FROM _fathomdb_vector_row_loc", [], |r| r.get(0))
            .unwrap();
        assert!(
            path_a_rows >= 7,
            "expected >= 7 Path A rows after 40->42 migrate, got {path_a_rows}"
        );
    }

    let (dpi_code, dpi_body) = run_cli_json(&[
        "doctor",
        "data-plane-integrity",
        "--unbounded",
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(dpi_code, 0, "{dpi_body}");
}

#[test]
fn migrate_golden_schema_41_to_42_cli_end_to_end() {
    let fixture = golden_schema_41_path();
    let bytes = fs::read(&fixture)
        .unwrap_or_else(|err| panic!("read golden schema-41 fixture {}: {err}", fixture.display()));
    assert!(
        bytes.len() <= 524_288,
        "golden-0.8.39-schema41.sqlite exceeds 512 KiB ({} bytes)",
        bytes.len()
    );
    assert_eq!(
        sha256_file(&fixture),
        GOLDEN_SCHEMA_41_SHA256,
        "golden schema-41 checksum mismatch"
    );
    assert!(
        !bytes
            .windows(b"GDPR-CANARY-SCHEMA41-GOLDEN-0.8.39-MUST-NOT-PERSIST".len())
            .any(|w| w == b"GDPR-CANARY-SCHEMA41-GOLDEN-0.8.39-MUST-NOT-PERSIST"),
        "GDPR canary must be absent from raw golden-0.8.39-schema41.sqlite bytes"
    );

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("golden41_e2e.sqlite");
    fs::copy(&fixture, &db).unwrap();
    let pre_declaration_sha256: String = {
        let conn = Connection::open(&db).unwrap();
        conn.query_row(
            "SELECT g.declaration_sha256 \
             FROM _fathomdb_projection_generation_current c \
             JOIN _fathomdb_projection_generations g ON g.generation_id = c.generation_id \
             WHERE c.singleton = 1 AND g.role = 'serving'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let backup_dir = dir.path().join("backups_41");

    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["verb"], "migrate");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["from_version"], 41);
    assert_eq!(body["to_version"], 42);
    assert_eq!(body["backup_sha256"], GOLDEN_SCHEMA_41_SHA256);
    assert_eq!(body["completed_steps"].as_array().unwrap().len(), 1);
    assert_eq!(body["completed_steps"][0]["step_id"], "S42-SCALE-RETENTION");
    assert_eq!(body["integrity"]["status"], "clean");
    assert_eq!(body["integrity"]["full"], true);

    {
        let conn = Connection::open(&db).unwrap();
        let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(uv, 42);
        let vector_retention: String = conn
            .query_row(
                "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vector_retention, "all_revisions");
        let edge_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM canonical_edges", [], |r| r.get(0)).unwrap();
        assert_eq!(edge_count, 5, "all 5 golden Schema-41 canonical edges must survive 41->42");
        let post_declaration_sha256: String = conn
            .query_row(
                "SELECT g.declaration_sha256 \
                 FROM _fathomdb_projection_generation_current c \
                 JOIN _fathomdb_projection_generations g ON g.generation_id = c.generation_id \
                 WHERE c.singleton = 1 AND g.role = 'serving'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(post_declaration_sha256.len(), 64);
        assert_ne!(
            post_declaration_sha256, pre_declaration_sha256,
            "serving declaration_sha256 must refresh to include Schema-42 vector_retention"
        );
        let mut stmt = conn
            .prepare(
                "SELECT kind, live_count, active_head_count FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC",
            )
            .unwrap();
        let chunks: Vec<(String, i64, i64)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(chunks.len() >= 2, "expected >= 2 vector chunks: {chunks:?}");
        assert!(
            chunks.iter().any(|(_, lc, ahc)| *ahc > 0 && *ahc < *lc),
            "expected mixed active+superseded chunk: {chunks:?}"
        );
        assert!(
            chunks.iter().any(|(_, lc, ahc)| *ahc == 0 && *lc > 0),
            "expected all-non-head chunk with active_head_count==0: {chunks:?}"
        );
    }

    let (dpi_code, dpi_body) = run_cli_json(&[
        "doctor",
        "data-plane-integrity",
        "--unbounded",
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(dpi_code, 0, "{dpi_body}");
    assert_eq!(dpi_body["status"], "clean");
    assert_eq!(dpi_body["report"]["findings"].as_array().unwrap().len(), 0);
}

#[cfg(unix)]
#[test]
fn migrate_and_restore_refuse_symlink_lock_without_touching_target() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("sym39.sqlite");
    fs::copy(golden_schema_39_path(), &db).unwrap();
    let target = dir.path().join("sentinel.txt");
    fs::write(&target, b"do-not-touch").unwrap();
    let lock_path = dir.path().join("sym39.sqlite.lock");
    symlink(&target, &lock_path).unwrap();

    let backup_dir = dir.path().join("backups");
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(fs::read(&target).unwrap(), b"do-not-touch");
    assert!(!backup_dir.exists());

    // Also verify `--restore` refuses symlink `.lock` without touching symlink target.
    let valid_backup = dir.path().join("valid.sqlite");
    fs::copy(golden_schema_39_path(), &valid_backup).unwrap();
    let valid_sha = sha256_file(&valid_backup);
    fs::write(dir.path().join("valid.sqlite.sha256"), format!("{valid_sha}  valid.sqlite\n"))
        .unwrap();
    let (rest_code, rest_body) = run_cli_json(&[
        "migrate",
        "--restore",
        valid_backup.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(rest_code, 70, "{rest_body}");
    assert_eq!(fs::read(&target).unwrap(), b"do-not-touch");
}

#[test]
fn migrate_refuses_deleted_node_with_active_historical_row_and_cross_scope_edges() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("tombstone39.sqlite");
    fs::copy(golden_schema_39_path(), &db).unwrap();
    {
        let conn = Connection::open(&db).unwrap();
        // Give `node-gamma` a superseded active historical row + a current deleted tombstone:
        // Stage 2 MUST classify `edge-alpha-gamma` as dangling (matching Stage 7).
        conn.execute_batch(
            "UPDATE canonical_nodes SET superseded_at = 1 WHERE logical_id = 'node-gamma';
             INSERT INTO canonical_nodes(
                 write_cursor, kind, body, source_id, logical_id, superseded_at, row_kind,
                 importance, state, reason, valid_from, valid_until, properties, scope
             ) SELECT
                 write_cursor + 1000, kind, '', source_id, logical_id, NULL, row_kind,
                 importance, 'deleted', reason, valid_from, valid_until, properties, scope
             FROM canonical_nodes WHERE logical_id = 'node-gamma' LIMIT 1;",
        )
        .unwrap();
    }
    let backup_dir = dir.path().join("backups");
    let (code, body) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir.to_str().unwrap(),
        "--json",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, 70, "{body}");
    assert_eq!(body["code"], "E_MIGRATE_DANGLING_EDGES");
    assert!(body["preflight"]["dangling_edge_endpoints"].as_u64().unwrap_or(0) >= 1);

    // 2) Cross-scope edge endpoint (edge in scope 'other' pointing at default-scope nodes)
    //    must also fail closed with E_MIGRATE_DANGLING_EDGES.
    let db_cross = dir.path().join("cross_scope39.sqlite");
    fs::copy(golden_schema_39_path(), &db_cross).unwrap();
    {
        let conn = Connection::open(&db_cross).unwrap();
        conn.execute(
            "UPDATE canonical_edges SET scope = 'other-scope' WHERE logical_id = 'edge-alpha-gamma'",
            [],
        )
        .unwrap();
    }
    let backup_dir2 = dir.path().join("backups2");
    let (code2, body2) = run_cli_json(&[
        "migrate",
        "--backup-dir",
        backup_dir2.to_str().unwrap(),
        "--json",
        db_cross.to_str().unwrap(),
    ]);
    assert_eq!(code2, 70, "{body2}");
    assert_eq!(body2["code"], "E_MIGRATE_DANGLING_EDGES");
    assert!(body2["preflight"]["dangling_edge_endpoints"].as_u64().unwrap_or(0) >= 2);
}

#[test]
fn cli_help_advertises_schema_42_and_no_stale_schema_41_ranges() {
    for args in [
        &["--help"][..],
        &["migrate", "--help"][..],
        &["export", "--help"][..],
        &["import", "--help"][..],
    ] {
        let (code, stdout, stderr) = run_cli_raw(args);
        assert_eq!(code, 0, "args={args:?} stderr={stderr}");
        assert!(
            !stdout.contains("Schema 41")
                && !stdout.contains("Schema-41")
                && !stdout.contains("37..=40"),
            "stale pre-0.8.40 schema version in `fathomdb {}`: {stdout}",
            args.join(" ")
        );
    }
    let (_, root_help, _) = run_cli_raw(&["--help"]);
    assert!(root_help.contains("Schema-37..=41") && root_help.contains("Schema 42"), "{root_help}");
    let (_, export_help, _) = run_cli_raw(&["export", "--help"]);
    assert!(export_help.contains("Schema-42"), "{export_help}");
    let (_, import_help, _) = run_cli_raw(&["import", "--help"]);
    assert!(import_help.contains("Schema-42"), "{import_help}");
}
