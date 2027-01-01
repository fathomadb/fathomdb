//! Slice 65 (`ALMOST-ESCAPE-HUNT-AND-SCALE-QUAL`) — CLI multi-hop Schema `40 -> 41 -> 42`
//! upgrade probe against real `dev/fixtures/golden-0.8.35-schema40.sqlite` (`vec0` shards).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

fn fathomdb_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fathomdb"))
}

fn run_cli_json(args: &[&str], expected_exit: i32) -> Value {
    let out = fathomdb_bin().args(args).output().expect("spawn fathomdb CLI");
    assert_eq!(
        out.status.code(),
        Some(expected_exit),
        "args={args:?}\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON from {args:?}: {e}\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        )
    })
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn p65_1_cli_golden_schema40_multi_hop_upgrade_to_42_and_doctor_oracles() {
    let golden = repo_root().join("dev/fixtures/golden-0.8.35-schema40.sqlite");
    assert!(golden.is_file(), "missing golden Schema-40 fixture at {}", golden.display());

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("golden-40-to-42.sqlite");
    let backup_dir = dir.path().join("backups");
    fs::copy(&golden, &db_path).expect("clone golden-0.8.35-schema40.sqlite");

    // Pre-upgrade precondition: fixture is genuine Schema 40 with legacy vec0 shards.
    {
        let conn = Connection::open(&db_path).expect("open pre-upgrade db");
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 40, "golden fixture must start at Schema 40");
    }

    // Real shipped CLI multi-hop migrate: 40 -> 41 -> 42.
    let mig = run_cli_json(
        &[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db_path.to_str().unwrap(),
        ],
        0,
    );
    assert_eq!(mig["status"], "ok", "CLI migrate failed: {mig}");
    assert_eq!(mig["from_version"], 40, "expected from_version == 40: {mig}");
    assert_eq!(mig["to_version"], 42, "expected to_version == 42: {mig}");

    // Verify user_version == 42 and exact SUM(active_head_count) SQL parity.
    {
        let conn = Connection::open(&db_path).expect("open post-upgrade db");
        let ver: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(ver, 42, "post-migrate PRAGMA user_version must be 42");

        let sum_active_head: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(active_head_count), 0) FROM _fathomdb_vector_chunks",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let ground_truth_active_head: i64 = conn
            .query_row(
                "SELECT COUNT(*) \
                 FROM _fathomdb_vector_rows vr \
                 LEFT JOIN canonical_nodes n ON n.write_cursor = vr.write_cursor \
                 LEFT JOIN canonical_edges e ON e.write_cursor = vr.write_cursor \
                 WHERE (n.write_cursor IS NOT NULL AND n.superseded_at IS NULL AND n.state = 'active') \
                    OR (e.write_cursor IS NOT NULL AND e.superseded_at IS NULL)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            ground_truth_active_head > 0,
            "golden Schema-40 fixture must produce non-zero active-head vectors after 40->41->42"
        );
        assert_eq!(
            sum_active_head, ground_truth_active_head,
            "SUM(active_head_count) must equal exact SQL active-head vector count"
        );

        let total_vec_rows: i64 =
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0)).unwrap();
        assert!(
            total_vec_rows > ground_truth_active_head,
            "golden Schema-40 fixture includes superseded/pending vectors (total={total_vec_rows}, active={ground_truth_active_head})"
        );
    }

    // doctor status reports vector_retention == "all_revisions".
    let st = run_cli_json(&["doctor", "status", "--json", db_path.to_str().unwrap()], 0);
    assert_eq!(st["verb"], "status");
    assert_eq!(st["vector_retention"], "all_revisions", "unexpected status: {st}");

    // doctor check-integrity --full reports Clean.
    let ci = run_cli_json(
        &["doctor", "check-integrity", "--full", "--json", db_path.to_str().unwrap()],
        0,
    );
    assert_eq!(ci["verb"], "check-integrity");
    assert_eq!(ci["semantic"]["status"], "clean", "unexpected check-integrity: {ci}");

    // doctor data-plane-integrity (all checks, unbounded) reports 0 findings.
    let dpi = run_cli_json(
        &["doctor", "data-plane-integrity", "--unbounded", "--json", db_path.to_str().unwrap()],
        0,
    );
    assert_eq!(dpi["status"], "clean", "unexpected DPI status: {dpi}");
    let findings = dpi["report"]["findings"].as_array().expect("DPI findings array");
    assert!(findings.is_empty(), "expected 0 DPI findings after 40->41->42, got {findings:?}");
}
