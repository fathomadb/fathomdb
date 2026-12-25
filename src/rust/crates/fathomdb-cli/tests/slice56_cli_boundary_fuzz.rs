//! Slice 56 (`M56-3`) — Deterministic randomized & boundary CLI parser + real
//! `CARGO_BIN_EXE_fathomdb` binary contract suite covering all CLI subcommands,
//! `--resume` cursor rejection, `--check` validation, live writer vs. reader-only
//! `.rlock` exit `71` JSON schema (`MTP-O1`), and exit-code class bounds.

use std::fs;
use std::path::Path;
use std::process::Command;

use clap::Parser;
use fathomdb::{Engine, InitialState, PreparedWrite, SourceId};
use fathomdb_cli::{engine_error_to_outcome, exit_code, outcome_to_exit_code, Cli, CliOutcome};
use serde_json::Value;
use tempfile::TempDir;

const ALLOWED_EXIT_CODES: &[i32] = &[
    exit_code::OK,
    exit_code::RECOVERY_ACCEPTED_LOSS,
    exit_code::DOCTOR_FOUND_ISSUES,
    exit_code::EXPORT_FAILURE,
    exit_code::UNRECOVERABLE,
    exit_code::LOCK_HELD,
];

/// Deterministic SplitMix64 PRNG so randomized CLI suites are 100% reproducible.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }

    fn gen_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn gen_token(&mut self, max_len: usize) -> String {
        const ALPHABET: &[u8] =
            b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_./:=+~@!";
        let len = self.gen_range(max_len + 1);
        let mut s = String::with_capacity(len);
        for _ in 0..len {
            let ch = ALPHABET[self.gen_range(ALPHABET.len())] as char;
            s.push(ch);
        }
        s
    }
}

fn seed_store(path: &Path) {
    let engine = Engine::open(path).expect("open seed store").engine;
    engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "slice56 cli boundary seed".to_string(),
            source_id: SourceId::new("src-s56-cli").expect("source_id"),
            logical_id: Some("doc-s56-1".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("seed write");
    engine.close().expect("close seed");
}

fn run_bin(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args(args)
        .output()
        .expect("execute fathomdb binary");
    let code = output.status.code().expect("process exit code");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (code, stdout, stderr)
}

#[test]
fn slice56_randomized_cli_try_parse_from_1200_cases() {
    let mut rng = Rng::new(0x56_C11B_0000_0001);
    let mut parsed_ok = 0usize;
    let mut parsed_err = 0usize;

    let known_verbs: &[&[&str]] = &[
        &["doctor", "data-plane-integrity"],
        &["doctor", "dump-mutations"],
        &["doctor", "compact"],
        &["doctor", "status"],
        &["doctor", "catalog"],
        &["doctor", "metrics"],
        &["doctor", "safe-export"],
        &["doctor", "check-integrity"],
        &["doctor", "verify-export"],
        &["doctor", "migration-history"],
        &["doctor", "orphan-provenance"],
        &["export"],
        &["import"],
        &["migrate"],
        &["recover"],
    ];

    for case in 0..1200usize {
        let mut argv: Vec<String> = vec!["fathomdb".to_string()];
        if case % 4 == 0 {
            // Completely arbitrary token soup
            let argc = 1 + rng.gen_range(8);
            for _ in 0..argc {
                let tok = if rng.gen_bool() {
                    format!("--{}", rng.gen_token(16))
                } else {
                    rng.gen_token(24)
                };
                argv.push(tok);
            }
        } else {
            // Grammar-guided invocations over real CLI flags and adversarial boundary values
            let verb = known_verbs[rng.gen_range(known_verbs.len())];
            for &part in verb {
                argv.push(part.to_string());
            }
            match verb {
                ["doctor", "data-plane-integrity"] => {
                    if rng.gen_bool() {
                        argv.push("--resume".to_string());
                        argv.push(rng.gen_token(64));
                    }
                    if rng.gen_bool() {
                        argv.push("--max-work".to_string());
                        let vals = ["0", "1", "10000", "10001", "999999", "-1", "abc"];
                        argv.push(vals[rng.gen_range(vals.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--max-findings".to_string());
                        let vals = ["0", "1", "100", "10001", "-5"];
                        argv.push(vals[rng.gen_range(vals.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--check".to_string());
                        let checks = [
                            "dependency_chain",
                            "active_searchable_orphans",
                            "projection_generation",
                            "mutation_readiness",
                            "edge_endpoint_integrity",
                            "unknown_check",
                        ];
                        argv.push(checks[rng.gen_range(checks.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--unbounded".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["doctor", "dump-mutations"] => {
                    argv.push(rng.gen_token(16));
                    if rng.gen_bool() {
                        argv.push("--after-id".to_string());
                        let vals = ["-1", "0", "42", "9223372036854775807", "bad"];
                        argv.push(vals[rng.gen_range(vals.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--limit".to_string());
                        let vals = ["0", "1", "1000", "2000000", "-1"];
                        argv.push(vals[rng.gen_range(vals.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["doctor", "compact"] => {
                    if rng.gen_bool() {
                        argv.push("--max-pages".to_string());
                        let vals = ["0", "1", "4096", "4294967295", "-1"];
                        argv.push(vals[rng.gen_range(vals.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["doctor", "status"] => {
                    if rng.gen_bool() {
                        argv.push("--wal-warn-bytes".to_string());
                        let vals = ["0", "1", "67108864", "18446744073709551615", "nan"];
                        argv.push(vals[rng.gen_range(vals.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["doctor", "safe-export"] => {
                    argv.push("/tmp/s56-out.sqlite".to_string());
                    if rng.gen_bool() {
                        argv.push("--manifest".to_string());
                        argv.push("/tmp/s56-manifest.json".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["export"] => {
                    if rng.gen_bool() {
                        argv.push("--out".to_string());
                        argv.push("/tmp/s56-export".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--include-vectors".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--include-audit".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["import"] => {
                    if rng.gen_bool() {
                        argv.push("--in".to_string());
                        argv.push("/tmp/s56-export".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--auto-vacuum".to_string());
                        let modes = ["incremental", "none", "full"];
                        argv.push(modes[rng.gen_range(modes.len())].to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-new.sqlite".to_string());
                }
                ["migrate"] => {
                    match rng.gen_range(4) {
                        0 => {
                            argv.push("--backup-dir".to_string());
                            argv.push("/tmp/s56-bak".to_string());
                        }
                        1 => argv.push("--plan".to_string()),
                        2 => argv.push("--dry-run".to_string()),
                        _ => {
                            argv.push("--restore".to_string());
                            argv.push("/tmp/s56-bak/old.sqlite".to_string());
                        }
                    }
                    if rng.gen_bool() {
                        argv.push("--allow-current".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                ["recover"] => {
                    if rng.gen_bool() {
                        argv.push("--accept-data-loss".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--truncate-wal".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--complete-erasures".to_string());
                    }
                    if rng.gen_bool() {
                        argv.push("--excise-source".to_string());
                        argv.push(rng.gen_token(12));
                    }
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
                _ => {
                    if rng.gen_bool() {
                        argv.push("--json".to_string());
                    }
                    argv.push("/tmp/s56-dummy.sqlite".to_string());
                }
            }
        }

        match Cli::try_parse_from(&argv) {
            Ok(_) => parsed_ok += 1,
            Err(_) => parsed_err += 1,
        }
    }

    assert!(parsed_ok > 200, "expected >200 valid parsed CLI invocations, got {parsed_ok}");
    assert!(parsed_err > 200, "expected >200 rejected CLI invocations, got {parsed_err}");

    // Verify every CliOutcome variant maps into the closed allowed exit-code set.
    for outcome in [
        CliOutcome::Clean,
        CliOutcome::Findings,
        CliOutcome::ExportFailure,
        CliOutcome::RecoveryAcceptedLoss,
        CliOutcome::LockHeld,
        CliOutcome::Unrecoverable,
    ] {
        assert!(ALLOWED_EXIT_CODES.contains(&outcome_to_exit_code(outcome)));
    }
    assert_eq!(
        outcome_to_exit_code(engine_error_to_outcome(&fathomdb::EngineError::Closing)),
        exit_code::LOCK_HELD
    );
    assert_eq!(
        outcome_to_exit_code(engine_error_to_outcome(&fathomdb::EngineError::ReadOnly)),
        exit_code::UNRECOVERABLE
    );
}

#[test]
fn slice56_cli_binary_json_cursors_checks_and_lock_exit_71_contract() {
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("cli-contract.sqlite");
    seed_store(&db);
    let db_str = db.to_str().expect("utf8 db path");

    // 1. Clean `doctor data-plane-integrity --json` exits 0 with valid JSON.
    let (code, stdout, stderr) = run_bin(&["doctor", "data-plane-integrity", "--json", db_str]);
    assert_eq!(code, exit_code::OK, "stderr: {stderr}");
    let clean_json: Value = serde_json::from_str(&stdout).expect("valid clean dpi json");
    assert_eq!(clean_json["schemaVersion"], "fathomdb.doctor.data-plane-integrity.v1");

    // 2. Malformed, truncated, and tampered `--resume` cursors fail closed with valid JSON and allowed exit code.
    let bad_cursors = [
        "",
        "not-a-cursor",
        "fdbic1",
        "fdbic1.deadbeef",
        "fdbic1.zz.00",
        "fdbic1.0000.0000000000000000000000000000000000000000000000000000000000000000",
        &"a".repeat(2048),
    ];
    for cursor in bad_cursors {
        let (c, out, err) =
            run_bin(&["doctor", "data-plane-integrity", "--resume", cursor, "--json", db_str]);
        assert!(
            c != exit_code::OK && ALLOWED_EXIT_CODES.contains(&c),
            "bad cursor {cursor:?} returned unexpected exit {c} (stderr={err})"
        );
        let parsed: Value = serde_json::from_str(&out).unwrap_or_else(|e| {
            panic!("bad cursor {cursor:?} emitted non-JSON stdout: {out:?} ({e})")
        });
        assert!(parsed.is_object());
    }

    // 3. Invalid `--check` filter fails closed with valid JSON and allowed exit code.
    for bad_check in ["", "does_not_exist", "dependency_chain;DROP", "ALL"] {
        let (c, out, err) =
            run_bin(&["doctor", "data-plane-integrity", "--check", bad_check, "--json", db_str]);
        assert!(
            c != exit_code::OK && ALLOWED_EXIT_CODES.contains(&c),
            "bad check {bad_check:?} returned unexpected exit {c} (stderr={err})"
        );
        let parsed: Value = serde_json::from_str(&out).unwrap_or_else(|e| {
            panic!("bad check {bad_check:?} emitted non-JSON stdout: {out:?} ({e})")
        });
        assert!(parsed.is_object());
    }

    // 4. `doctor status --json` succeeds on quiescent DB and validates `--wal-warn-bytes 0` rejection by clap.
    let (sc, sout, serr) =
        run_bin(&["doctor", "status", "--wal-warn-bytes", "1", "--json", db_str]);
    assert_eq!(sc, exit_code::OK, "stderr: {serr}");
    let status_json: Value = serde_json::from_str(&sout).expect("valid doctor status json");
    assert_eq!(status_json["verb"], "status");

    let (zero_code, _, _) =
        run_bin(&["doctor", "status", "--wal-warn-bytes", "0", "--json", db_str]);
    assert_ne!(zero_code, exit_code::OK, "--wal-warn-bytes 0 must be rejected");

    let assert_mtp_o1_dpi_lock_json = |label: &str, code: i32, out: &str| {
        assert_eq!(code, exit_code::LOCK_HELD, "{label} must exit 71, stdout={out}");
        let v: Value =
            serde_json::from_str(out).unwrap_or_else(|e| panic!("{label} non-JSON {out:?}: {e}"));
        assert_eq!(v["schemaVersion"], "fathomdb.doctor.data-plane-integrity.v1", "{label}: {v}");
        assert_eq!(v["status"], "error", "{label}: {v}");
        assert_eq!(v["verb"], "data-plane-integrity", "{label}: {v}");
        assert_eq!(v["code"], "FDB_DATA_PLANE_INTEGRITY", "{label}: {v}");
        assert_eq!(v["reason"], "inspection_not_quiescent", "{label}: {v}");
        assert_eq!(v["fieldPath"], "/dbPath", "{label}: {v}");
    };

    // 5. MTP-O1: Live writer holding `.lock` forces offline exclusive verbs (`doctor compact --json`
    //    and `doctor data-plane-integrity --json`) to exit 71 with governed structured JSON.
    {
        let writer = Engine::open(&db).expect("hold writer").engine;
        let (wc, wout, _werr) = run_bin(&["doctor", "compact", "--json", db_str]);
        assert_eq!(wc, exit_code::LOCK_HELD, "live writer must force exit 71, stdout={wout}");
        let wjson: Value = serde_json::from_str(&wout).expect("writer lock exit 71 json");
        assert_eq!(wjson["status"], "error", "writer compact error status: {wjson}");
        assert_eq!(wjson["verb"], "compact", "writer compact error verb: {wjson}");
        assert!(
            wjson["code"].as_str().is_some_and(|s| !s.is_empty()),
            "writer compact error code: {wjson}"
        );

        let (dpi_c, dpi_out, _dpi_err) =
            run_bin(&["doctor", "data-plane-integrity", "--json", db_str]);
        assert_mtp_o1_dpi_lock_json("writer-held doctor data-plane-integrity", dpi_c, &dpi_out);

        // Read-only `doctor status --json` still succeeds alongside live writer!
        let (st_c, st_out, st_err) = run_bin(&["doctor", "status", "--json", db_str]);
        assert_eq!(st_c, exit_code::OK, "doctor status alongside writer failed: {st_err}");
        let _: Value = serde_json::from_str(&st_out).expect("status json alongside writer");
        writer.close().expect("release writer");
    }

    // 6. MTP-O1: Reader-only `.rlock` held (no writer) also forces offline exclusive verbs
    //    (`doctor compact --json` and `doctor data-plane-integrity --unbounded --json`) to exit 71
    //    with governed structured JSON.
    {
        let reader = Engine::open_readonly(&db).expect("hold reader").engine;
        let (rc, rout, _rerr) = run_bin(&["doctor", "compact", "--json", db_str]);
        assert_eq!(
            rc,
            exit_code::LOCK_HELD,
            "live reader .rlock must force exit 71, stdout={rout}"
        );
        let rjson: Value = serde_json::from_str(&rout).expect("reader .rlock exit 71 json");
        assert_eq!(rjson["status"], "error", "reader compact error status: {rjson}");
        assert_eq!(rjson["verb"], "compact", "reader compact error verb: {rjson}");
        assert!(
            rjson["code"].as_str().is_some_and(|s| !s.is_empty()),
            "reader compact error code: {rjson}"
        );

        let (dpi_rc, dpi_rout, _dpi_rerr) =
            run_bin(&["doctor", "data-plane-integrity", "--unbounded", "--json", db_str]);
        assert_mtp_o1_dpi_lock_json(
            "reader-held doctor data-plane-integrity --unbounded",
            dpi_rc,
            &dpi_rout,
        );
        reader.close().expect("release reader");
    }

    // 7. Once quiescent again, `doctor compact --json` succeeds with exit 0.
    let (cc, cout, cerr) = run_bin(&["doctor", "compact", "--max-pages", "64", "--json", db_str]);
    assert_eq!(cc, exit_code::OK, "quiescent compact failed: {cerr}");
    let cjson: Value = serde_json::from_str(&cout).expect("compact json");
    assert_eq!(cjson["verb"], "compact");

    // 8. Corrupt DB fails closed with allowed exit code and valid JSON.
    let corrupt = dir.path().join("corrupt.sqlite");
    fs::write(&corrupt, b"corrupt-not-sqlite").expect("write corrupt");
    let (ec, eout, _) = run_bin(&[
        "doctor",
        "data-plane-integrity",
        "--json",
        corrupt.to_str().expect("corrupt path"),
    ]);
    assert!(ec != exit_code::OK && ALLOWED_EXIT_CODES.contains(&ec));
    let ejson: Value = serde_json::from_str(&eout).expect("corrupt json");
    assert!(ejson.is_object());
}
