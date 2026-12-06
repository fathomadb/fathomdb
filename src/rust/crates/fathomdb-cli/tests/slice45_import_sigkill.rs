//! Slice 45 Item 3: SIGKILL mid-`fathomdb import` recovery verification.
//!
//! Verifies frozen `.import.part` fail-closed semantics:
//! - Killing `fathomdb import` mid-flight while `<new_db>.import.part` is growing
//!   never promotes `<new_db>`.
//! - Direct retry onto `<same_new_db>` while `.import.part` remains fails closed
//!   with `E_LOGICAL_EXPORT_TARGET_EXISTS` (exit 66).
//! - Retry onto a clean target path (and after removing `.import.part*`)
//!   succeeds and passes `fathomdb doctor check-integrity --full`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use fathomdb::{Engine, InitialState, PreparedWrite, SourceId};
use fathomdb_cli::exit_code;
use serde_json::Value;
use tempfile::TempDir;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_fathomdb")
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = OsString::from(base.as_os_str());
    os.push(suffix);
    PathBuf::from(os)
}

fn seed_multi_thousand_row_archive(dir: &Path, total_rows: usize) -> PathBuf {
    let src_db = dir.join("src.sqlite");
    let engine = Engine::open(&src_db).expect("open src db").engine;
    let source = SourceId::new("src-sigkill").expect("source id");
    let batch_size = 500;
    for start in (0..total_rows).step_by(batch_size) {
        let end = (start + batch_size).min(total_rows);
        let batch: Vec<PreparedWrite> = (start..end)
            .map(|i| PreparedWrite::Node {
                kind: "note".to_string(),
                body: format!(
                    "slice45 sigkill import recovery row {i:05} with enough payload text for fts5 indexing and realistic page growth"
                ),
                source_id: source.clone(),
                logical_id: Some(format!("sigkill-node-{i:05}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            })
            .collect();
        engine.write(&batch).expect("write batch");
    }
    engine.close().expect("close src db");

    let tar_path = dir.join("archive.tar");
    let exp_out = Command::new(bin_path())
        .args(["export", "--out", tar_path.to_str().unwrap(), "--json", src_db.to_str().unwrap()])
        .output()
        .expect("run fathomdb export");
    assert_eq!(exp_out.status.code(), Some(exit_code::OK), "export failed: {exp_out:?}");
    tar_path
}

#[test]
fn slice45_sigkill_mid_import_fails_closed_and_recovers_cleanly() {
    let dir = TempDir::new().expect("tempdir");
    let total_rows = 6_000;
    let tar_path = seed_multi_thousand_row_archive(dir.path(), total_rows);

    let dst_db = dir.path().join("dst.sqlite");
    let part_path = sidecar_path(&dst_db, ".import.part");

    let mut child = Command::new(bin_path())
        .args(["import", "--in", tar_path.to_str().unwrap(), "--json", dst_db.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fathomdb import");

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut initial_len: Option<u64> = None;
    let mut observed_growth = false;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("try_wait import") {
            panic!(
                "fathomdb import exited ({status}) before .import.part could be SIGKILLed; increase total_rows"
            );
        }
        if let Ok(meta) = fs::metadata(&part_path) {
            let len = meta.len();
            match initial_len {
                None if len > 0 => {
                    initial_len = Some(len);
                }
                Some(first) if len > first => {
                    observed_growth = true;
                    break;
                }
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert!(
        initial_len.is_some() && observed_growth,
        "did not observe .import.part creation and growth before timeout (initial_len={initial_len:?})"
    );

    child.kill().expect("SIGKILL import child");
    let killed_status = child.wait().expect("wait killed import child");
    assert!(!killed_status.success(), "killed import must not report success: {killed_status:?}");

    // 1. `<new_db>` must NOT be promoted, and `<new_db>.import.part` remains.
    assert!(!dst_db.exists(), "dst_db must not be promoted after SIGKILL");
    assert!(part_path.exists(), "dst_db.import.part must exist after SIGKILL");

    // 2. Direct retry onto `<same_new_db>` while `.import.part` remains fails closed with TargetExists.
    let retry_same = Command::new(bin_path())
        .args(["import", "--in", tar_path.to_str().unwrap(), "--json", dst_db.to_str().unwrap()])
        .output()
        .expect("retry import onto same path");
    assert_eq!(retry_same.status.code(), Some(exit_code::EXPORT_FAILURE), "{retry_same:?}");
    let retry_same_json: Value =
        serde_json::from_slice(&retry_same.stdout).expect("retry same json");
    assert_eq!(retry_same_json["verb"], "import");
    assert_eq!(retry_same_json["status"], "error");
    assert_eq!(retry_same_json["code"], "E_LOGICAL_EXPORT_TARGET_EXISTS");
    assert!(!dst_db.exists(), "failed retry must not promote dst_db");

    // 3. Retry onto a clean target path succeeds and passes `fathomdb doctor check-integrity`.
    let clean_dst = dir.path().join("clean_dst.sqlite");
    let retry_clean = Command::new(bin_path())
        .args(["import", "--in", tar_path.to_str().unwrap(), "--json", clean_dst.to_str().unwrap()])
        .output()
        .expect("retry import onto clean path");
    assert_eq!(retry_clean.status.code(), Some(exit_code::OK), "{retry_clean:?}");
    let retry_clean_json: Value =
        serde_json::from_slice(&retry_clean.stdout).expect("retry clean json");
    assert_eq!(retry_clean_json["verb"], "import");
    assert_eq!(retry_clean_json["status"], "ok");

    let check_clean = Command::new(bin_path())
        .args(["doctor", "check-integrity", "--full", "--json", clean_dst.to_str().unwrap()])
        .output()
        .expect("check-integrity clean_dst");
    assert_eq!(check_clean.status.code(), Some(exit_code::OK), "{check_clean:?}");
    let check_clean_json: Value =
        serde_json::from_slice(&check_clean.stdout).expect("check-integrity json");
    assert_eq!(check_clean_json["verb"], "check-integrity");

    // 4. Removing `.import.part*` and retrying on `<same_new_db>` also succeeds and passes check-integrity.
    for suffix in [".import.part", ".import.part-wal", ".import.part-shm", ".import.part-journal"] {
        let p = sidecar_path(&dst_db, suffix);
        if p.exists() {
            fs::remove_file(&p).expect("remove leftover .import.part sidecar");
        }
    }
    let retry_after_cleanup = Command::new(bin_path())
        .args(["import", "--in", tar_path.to_str().unwrap(), "--json", dst_db.to_str().unwrap()])
        .output()
        .expect("retry import after .import.part cleanup");
    assert_eq!(retry_after_cleanup.status.code(), Some(exit_code::OK), "{retry_after_cleanup:?}");
    let check_dst = Command::new(bin_path())
        .args(["doctor", "check-integrity", "--full", "--json", dst_db.to_str().unwrap()])
        .output()
        .expect("check-integrity dst_db");
    assert_eq!(check_dst.status.code(), Some(exit_code::OK), "{check_dst:?}");
}
