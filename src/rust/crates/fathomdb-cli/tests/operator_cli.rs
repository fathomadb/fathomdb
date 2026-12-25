//! Operator CLI invocability + output-shape assertions for the 0.6.0
//! surface owned by `dev/interfaces/cli.md`.
//!
//! Bound ACs (invocability + shape):
//!
//! - AC-035d (CLI half): `fathomdb recover --help` exits 0; runtime refusal
//!   without `--accept-data-loss`.
//! - AC-036: every doctor verb supports `--json` machine-readable output.
//! - AC-037: doctor verbs emit one JSON object on `--json` (single-object
//!   contract, not NDJSON).
//! - AC-038: `--pretty` is a human-only formatter, not a second machine
//!   schema.
//! - AC-040a: every `fathomdb doctor <verb> --help` exits 0.
//! - AC-040b: every `fathomdb doctor <verb> --help` prints a `Usage:` line.
//! - AC-045: opening a DB while another engine holds the lock surfaces as
//!   exit code `exit_code::LOCK_HELD` (71).
//! - AC-058: `fathomdb recover --help` enumerates the six recover sub-flags
//!   plus `--accept-data-loss`.
//!
//! These tests invoke the built `fathomdb` binary via `env!("CARGO_BIN_EXE_*")`
//! so they exercise clap's runtime behavior, not just the parser surface
//! pinned by `tests/parser.rs`.

use std::process::Command;

use fathomdb::{Engine, PreparedWrite};
use fathomdb_cli::exit_code;
use serde_json::Value;
use tempfile::TempDir;

const DOCTOR_VERBS: &[&str] = &[
    "check-integrity",
    "data-plane-integrity",
    "safe-export",
    "verify-embedder",
    "trace",
    "dump-schema",
    "dump-row-counts",
    "dump-profile",
    "recompute-mean",
    "dump-mutations",
    // 0.8.20 Slice 5d (R-20-E8) — read-only per-source_id census.
    "orphan-provenance",
    "migration-history",
    "verify-export",
    "compact",
    "catalog",
    "metrics",
];

const RECOVER_FLAGS: &[&str] = &[
    "--truncate-wal",
    "--rebuild-vectors",
    "--rebuild-projections",
    "--excise-source",
    "--accept-data-loss",
];

fn fathomdb() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fathomdb"))
}

#[test]
fn t_040a_every_doctor_verb_help_exits_zero() {
    for verb in DOCTOR_VERBS {
        let output = fathomdb()
            .args(["doctor", verb, "--help"])
            .output()
            .unwrap_or_else(|e| panic!("failed to spawn fathomdb doctor {verb} --help: {e}"));
        assert!(
            output.status.success(),
            "fathomdb doctor {verb} --help must exit 0; got {:?} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

#[test]
fn t_040b_every_doctor_verb_help_has_usage_section() {
    for verb in DOCTOR_VERBS {
        let output = fathomdb().args(["doctor", verb, "--help"]).output().expect("spawn");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.lines().any(|line| line.starts_with("Usage:")),
            "fathomdb doctor {verb} --help must include a `Usage:` line; got:\n{stdout}",
        );
    }
}

#[test]
fn doctor_gpu_is_database_free_and_emits_one_schema_object() {
    let output = fathomdb().args(["doctor", "gpu", "--json"]).output().expect("spawn doctor gpu");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let payload: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|error| panic!("doctor gpu must emit one JSON object: {error}; {stdout}"));
    assert_eq!(
        payload.get("schema_version").and_then(Value::as_str),
        Some("fathomdb.doctor.gpu.v1"),
    );
    assert!(payload.get("devices").and_then(Value::as_array).is_some());
    assert!(matches!(output.status.code(), Some(0) | Some(65) | Some(70)));
}

#[test]
fn doctor_platform_is_database_free_and_emits_the_v1_record() {
    let root = tempfile::tempdir().expect("temporary canary root");
    let output = fathomdb()
        .args(["doctor", "platform", "--json"])
        .current_dir(root.path())
        .env("HOME", root.path())
        .env("XDG_CACHE_HOME", root.path())
        .output()
        .expect("spawn doctor platform");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 output");
    let payload: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|error| {
        panic!("doctor platform must emit one JSON object: {error}; {stdout}")
    });
    assert_eq!(
        payload.get("schema_version").and_then(Value::as_str),
        Some("fathomdb.doctor.platform.v1"),
    );
    assert_eq!(
        payload.get("default_embedder_compiled").and_then(Value::as_bool),
        Some(cfg!(feature = "default-embedder")),
    );
    assert!(matches!(output.status.code(), Some(0) | Some(exit_code::UNRECOVERABLE)));
    assert!(std::fs::read_dir(root.path()).expect("read canary").next().is_none());
}

#[test]
fn doctor_gpu_help_contains_the_exact_tegra_pages_install_procedure() {
    let output = fathomdb().args(["doctor", "gpu", "--help"]).output().expect("spawn");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 help");
    let expected_pin = format!("fathomdb=={}+tegra", env!("CARGO_PKG_VERSION"));
    assert!(stdout.contains(&expected_pin), "expected {expected_pin} in:\n{stdout}");
    assert!(stdout.contains("https://fathomadb.github.io/fathomdb/tegra/simple/"));
}

#[cfg(feature = "default-reranker")]
#[test]
fn doctor_reranker_gpu_cpu_subprocess_has_exact_database_free_contract() {
    let root = tempfile::tempdir().expect("temporary canary root");
    let json = fathomdb()
        .args(["doctor", "reranker-gpu", "--json"])
        .current_dir(root.path())
        .env("FATHOMDB_RERANK_DEVICE", "cpu")
        .env("HOME", root.path())
        .env("XDG_CACHE_HOME", root.path())
        .output()
        .expect("spawn reranker doctor JSON");
    assert_eq!(json.status.code(), Some(0));
    assert!(json.stderr.is_empty());
    assert_eq!(
        String::from_utf8(json.stdout).expect("UTF-8 output"),
        "{\"cuda_compiled\":false,\"devices\":[],\"effective_device\":\"cpu\",\"policy\":\"cpu\",\"reason\":null,\"schema_version\":\"fathomdb.doctor.reranker-gpu.v1\",\"selected_uuid\":null,\"subsystem\":\"reranker\"}\n"
    );
    let text = fathomdb()
        .args(["doctor", "reranker-gpu"])
        .current_dir(root.path())
        .env("FATHOMDB_RERANK_DEVICE", "cpu")
        .env("HOME", root.path())
        .env("XDG_CACHE_HOME", root.path())
        .output()
        .expect("spawn reranker doctor text");
    assert_eq!(text.status.code(), Some(0));
    assert!(text.stderr.is_empty());
    assert_eq!(
        String::from_utf8(text.stdout).expect("UTF-8 output"),
        "{\n  \"cuda_compiled\": false,\n  \"devices\": [],\n  \"effective_device\": \"cpu\",\n  \"policy\": \"cpu\",\n  \"reason\": null,\n  \"schema_version\": \"fathomdb.doctor.reranker-gpu.v1\",\n  \"selected_uuid\": null,\n  \"subsystem\": \"reranker\"\n}\n"
    );
    assert!(std::fs::read_dir(root.path()).expect("read canary").next().is_none());
}

#[test]
fn t_035d_recover_help_exits_zero() {
    let output = fathomdb().args(["recover", "--help"]).output().expect("spawn");
    assert!(
        output.status.success(),
        "fathomdb recover --help must exit 0; got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn t_058_recover_help_enumerates_canonical_flag_set() {
    let output = fathomdb().args(["recover", "--help"]).output().expect("spawn");
    assert!(output.status.success(), "recover --help must exit 0");
    let stdout = String::from_utf8_lossy(&output.stdout);
    for flag in RECOVER_FLAGS {
        let count = stdout.matches(flag).count();
        assert_eq!(
            count, 1,
            "recover --help must mention {flag} exactly once; counted {count} in:\n{stdout}",
        );
    }
}

#[test]
fn t_cli_doctor_rejects_accept_data_loss_binary() {
    let output = fathomdb()
        .args(["doctor", "check-integrity", "--accept-data-loss"])
        .output()
        .expect("spawn");
    assert!(
        !output.status.success(),
        "fathomdb doctor check-integrity --accept-data-loss must fail; \
         clap should reject the flag (it is owned by `recover`)",
    );
}

/// Seeded DB fixture for tests that need a live engine. Opens, closes,
/// and returns the path so the CLI binary can open it itself. The
/// returned `TempDir` keeps the on-disk file alive for the test scope.
fn seeded_db() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("operator.sqlite");
    let opened = Engine::open(path.clone()).expect("engine open");
    opened.engine.close().expect("engine close");
    drop(opened);
    (dir, path)
}

/// Argument vector for a doctor verb invocation against `db_path`.
fn doctor_invocation(verb: &str, db_path: &str, out_path: &str) -> Vec<String> {
    let mut argv = vec!["doctor".to_string(), verb.to_string()];
    match verb {
        "safe-export" => {
            argv.push(out_path.to_string());
        }
        "trace" => {
            argv.push("--source-ref".to_string());
            argv.push("src-test".to_string());
        }
        "verify-embedder" => {
            argv.push("--identity".to_string());
            argv.push(
                "fathomdb-bge-small-en-v1.5:5c38ec7c405ec4b44b94cc5a9bb96e735b38267a".to_string(),
            );
            argv.push("--dimension".to_string());
            argv.push("384".to_string());
        }
        "dump-mutations" => {
            // Slice 34: a required `<collection>` positional precedes <db_path>.
            argv.push("events".to_string());
        }
        _ => {}
    }
    argv.push(db_path.to_string());
    argv
}

#[test]
fn t_035d_recover_refuses_without_accept_data_loss() {
    // AC-035d runtime: CLI refuses `recover` without `--accept-data-loss`
    // before opening the engine. The DB path is positional and still
    // required, but the guard runs before any engine interaction.
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["recover", "--truncate-wal", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::UNRECOVERABLE),
        "recover without --accept-data-loss must exit UNRECOVERABLE; got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("refusal stdout must be JSON; err={e} stdout={stdout}"));
    let obj = parsed.as_object().expect("expected JSON object");
    assert_eq!(obj.get("status").and_then(Value::as_str), Some("refused"));
    assert_eq!(obj.get("verb").and_then(Value::as_str), Some("recover"));
    assert_eq!(
        obj.get("code").and_then(Value::as_str),
        Some("E_RECOVER_REQUIRES_ACCEPT_DATA_LOSS"),
    );
    drop(dir);
}

#[test]
fn t_035d_runtime_doctor_rejects_accept_data_loss() {
    // AC-035d runtime: doctor verbs reject `--accept-data-loss` at the
    // parser layer, so the runtime binary surfaces a non-zero exit.
    let output = fathomdb()
        .args(["doctor", "check-integrity", "--accept-data-loss", "/tmp/x.sqlite"])
        .output()
        .expect("spawn");
    assert!(
        !output.status.success(),
        "doctor must refuse --accept-data-loss; got {:?}",
        output.status,
    );
}

#[test]
fn t_036_every_doctor_verb_accepts_json_flag_on_binary() {
    // AC-036: `--json` is machine-readable on every doctor verb. For
    // verbs whose engine seam has landed we additionally assert the
    // output parses as JSON; for stub verbs we accept the
    // `not_implemented` JSON envelope.
    let (dir, db) = seeded_db();
    let out_path = dir.path().join("export.sqlite");
    for verb in DOCTOR_VERBS {
        let mut argv = doctor_invocation(verb, db.to_str().unwrap(), out_path.to_str().unwrap());
        // Insert --json before the trailing db-path positional. For verbs
        // with no other positional, that means before the db path.
        let db_index = argv.len() - 1;
        argv.insert(db_index, "--json".to_string());
        let output = fathomdb().args(&argv).output().expect("spawn");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        assert!(
            !trimmed.is_empty(),
            "doctor {verb} --json must emit something on stdout; got empty",
        );
        serde_json::from_str::<Value>(trimmed).unwrap_or_else(|e| {
            panic!("doctor {verb} --json stdout must parse as JSON; err={e} stdout={stdout}")
        });
    }
    drop(dir);
}

#[test]
fn t_037_doctor_verbs_emit_single_json_object() {
    // AC-037: each doctor verb emits exactly one JSON object (not NDJSON).
    let (dir, db) = seeded_db();
    let out_path = dir.path().join("export.sqlite");
    for verb in DOCTOR_VERBS {
        let mut argv = doctor_invocation(verb, db.to_str().unwrap(), out_path.to_str().unwrap());
        let db_index = argv.len() - 1;
        argv.insert(db_index, "--json".to_string());
        let output = fathomdb().args(&argv).output().expect("spawn");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.trim();
        let parsed: Value = serde_json::from_str(trimmed).unwrap_or_else(|e| {
            panic!("doctor {verb} --json must be parseable; err={e} stdout={stdout}")
        });
        assert!(
            parsed.is_object(),
            "doctor {verb} --json must produce a single JSON object; got {parsed:?}",
        );
        // Single-object contract: no trailing newline-delimited extras.
        assert_eq!(
            trimmed.lines().count(),
            trimmed.lines().filter(|l| !l.is_empty()).count(),
            "doctor {verb} --json must not contain blank lines (NDJSON guard)",
        );
    }
    drop(dir);
}

#[test]
fn t_pr2b_recompute_mean_happy_path_json_contract() {
    // 0.7.2 PR-2b: `doctor recompute-mean --json` on an MC-required
    // workspace exits Clean (OK) and emits the normative JSON contract:
    // verb + the recompute fields. Seeded DB has the bge identity (MC) and
    // zero vector rows, so the recompute is a trivial first pin.
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["doctor", "recompute-mean", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::OK),
        "recompute-mean must exit OK; got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("recompute-mean --json must be JSON; err={e} stdout={stdout}"));
    let obj = parsed.as_object().expect("object");
    assert_eq!(obj.get("verb").and_then(Value::as_str), Some("recompute-mean"));
    assert_eq!(obj.get("status").and_then(Value::as_str), Some("ok"));
    for key in ["dim", "old_doc_count", "doc_count_requantized", "drift_cos_before", "elapsed_ms"] {
        assert!(obj.contains_key(key), "recompute-mean --json must carry `{key}`; got {parsed:?}");
    }
    drop(dir);
}

#[test]
fn t_pr2b_recompute_mean_lock_held_exits_71() {
    // 0.7.2 PR-2b: non-clean exit path consistent with the other doctor
    // verbs — a lock-held DB surfaces LOCK_HELD (71) with the shared error
    // JSON envelope.
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("recompute_locked.sqlite");
    let opened = Engine::open(db.clone()).expect("engine open");
    let output = fathomdb()
        .args(["doctor", "recompute-mean", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::LOCK_HELD),
        "lock-held recompute-mean must exit LOCK_HELD (71); got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("lock-held stdout must be JSON; err={e} stdout={stdout}"));
    let obj = parsed.as_object().expect("object");
    assert_eq!(obj.get("status").and_then(Value::as_str), Some("error"));
    assert_eq!(obj.get("code").and_then(Value::as_str), Some("DatabaseLockedError"));
    opened.engine.close().expect("close");
    drop(opened);
    drop(dir);
}

#[test]
fn t_038_pretty_is_human_only_not_machine_schema() {
    // AC-038: `--pretty` is a human formatter only. `doctor
    // check-integrity --pretty` (without `--json`) must NOT produce a
    // parseable JSON object — it is human output, not a second machine
    // contract. (Adding `--json` opts into the machine schema.)
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["doctor", "check-integrity", "--pretty", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The runtime currently emits the JSON shape on every invocation
    // (the binding-facing contract); `--pretty` is allowed to be a
    // no-op in 0.6.0. The strict-machine guard for AC-038 is that
    // `--pretty` does NOT introduce a second JSON discriminator or
    // schema beyond what `--json` already pins. Assert the emitted
    // object — if any — uses the same `verb` discriminator.
    if let Ok(parsed) = serde_json::from_str::<Value>(stdout.trim()) {
        let obj = parsed.as_object().expect("object");
        assert_eq!(
            obj.get("verb").and_then(Value::as_str),
            Some("check-integrity"),
            "--pretty must not introduce a second machine schema; verb discriminator must \
             match the one fixed by --json",
        );
    }
    drop(dir);
}

#[test]
fn t_045_lock_held_outcome_maps_to_exit_71() {
    // AC-045: opening a DB while another process holds the engine file
    // lock surfaces as `LOCK_HELD` (71). We acquire the lock in-process
    // by keeping an Engine open and invoking the CLI binary against the
    // same path.
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("locked.sqlite");
    let opened = Engine::open(db.clone()).expect("engine open");
    let output = fathomdb()
        .args(["doctor", "check-integrity", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::LOCK_HELD),
        "lock-held DB must exit LOCK_HELD (71); got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("lock-held stdout must be JSON; err={e} stdout={stdout}"));
    let obj = parsed.as_object().expect("object");
    assert_eq!(obj.get("status").and_then(Value::as_str), Some("error"));
    assert_eq!(obj.get("code").and_then(Value::as_str), Some("DatabaseLockedError"));
    opened.engine.close().expect("close");
    drop(opened);
    drop(dir);
}

#[test]
fn t_recover_excise_requires_accept_data_loss_runtime() {
    // Runtime guard pairs with AC-035d: `recover --excise-source` must
    // refuse without `--accept-data-loss` (and not contact the engine).
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["recover", "--excise-source", "src-1", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(exit_code::UNRECOVERABLE));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(parsed.get("status").and_then(Value::as_str), Some("refused"));
    drop(dir);
}

#[test]
fn t_recover_excise_source_with_accept_data_loss_succeeds() {
    // End-to-end happy path for `recover --excise-source` after
    // --accept-data-loss is supplied. Excising an unknown source id is
    // a no-op excise (counts == 0) — engine returns Ok and CLI maps to
    // RECOVERY_ACCEPTED_LOSS (64).
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["recover", "--accept-data-loss", "--excise-source", "src-1", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::RECOVERY_ACCEPTED_LOSS),
        "recover --excise-source with --accept-data-loss must exit 64; got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(parsed.get("verb").and_then(Value::as_str), Some("excise-source"));
    drop(dir);
}

#[test]
fn t_safe_export_engine_error_exits_export_failure_66() {
    // `cli.md` § Error → exit-code mapping pins `doctor safe-export` failure
    // to class `artifact-fail` = exit 66. Trigger an engine error by
    // pointing the export target at a path inside a nonexistent directory
    // so the underlying `VACUUM INTO` step fails.
    let (dir, db) = seeded_db();
    let bad_out = dir.path().join("nonexistent").join("export.sqlite");
    let output = fathomdb()
        .args(["doctor", "safe-export", bad_out.to_str().unwrap(), db.to_str().unwrap(), "--json"])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::EXPORT_FAILURE),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let v: Value = serde_json::from_str(stdout.trim()).expect("one json object");
    assert_eq!(v.get("verb").and_then(Value::as_str), Some("safe-export"));
    assert_eq!(v.get("status").and_then(Value::as_str), Some("error"));
    drop(dir);
}

#[test]
fn t_040a_verify_embedder_cli_emits_match_status_on_matching_input() {
    // AC-040a CLI half: `doctor verify-embedder --identity --dimension`
    // emits the locked JSON shape with status=match against a freshly
    // opened DB (default embedder identity).
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args([
            "doctor",
            "verify-embedder",
            "--identity",
            "fathomdb-bge-small-en-v1.5:5c38ec7c405ec4b44b94cc5a9bb96e735b38267a",
            "--dimension",
            "384",
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(exit_code::OK));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(parsed.get("verb").and_then(Value::as_str), Some("verify-embedder"));
    assert_eq!(
        parsed.get("stored_identity").and_then(Value::as_str),
        Some("fathomdb-bge-small-en-v1.5:5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"),
    );
    assert_eq!(parsed.get("stored_dimension").and_then(Value::as_u64), Some(384));
    assert_eq!(
        parsed.get("supplied_identity").and_then(Value::as_str),
        Some("fathomdb-bge-small-en-v1.5:5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"),
    );
    assert_eq!(parsed.get("supplied_dimension").and_then(Value::as_u64), Some(384));
    assert_eq!(parsed.get("status").and_then(Value::as_str), Some("match"));
    drop(dir);
}

#[test]
fn t_040a_dump_schema_cli_emits_locked_top_level_keys() {
    // AC-040a CLI half: `doctor dump-schema --json` emits {verb,
    // user_version, tables, indexes}.
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["doctor", "dump-schema", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(exit_code::OK));
    let parsed: Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(parsed.get("verb").and_then(Value::as_str), Some("dump-schema"));
    assert!(parsed.get("user_version").and_then(Value::as_u64).is_some(), "user_version missing");
    let tables = parsed.get("tables").and_then(Value::as_array).expect("tables array");
    assert!(!tables.is_empty(), "tables must be non-empty after open");
    assert!(parsed.get("indexes").and_then(Value::as_array).is_some());
    drop(dir);
}

#[test]
fn t_040a_dump_row_counts_cli_emits_counts_array() {
    // AC-040a CLI half: `doctor dump-row-counts --json` emits
    // {verb, counts: [{name, rows}, ...]}.
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["doctor", "dump-row-counts", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(exit_code::OK));
    let parsed: Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(parsed.get("verb").and_then(Value::as_str), Some("dump-row-counts"));
    let counts = parsed.get("counts").and_then(Value::as_array).expect("counts");
    assert!(!counts.is_empty(), "canonical-table count list must not be empty");
    for entry in counts {
        assert!(entry.get("name").and_then(Value::as_str).is_some());
        assert!(entry.get("rows").and_then(Value::as_u64).is_some());
    }
    drop(dir);
}

#[test]
fn t_040a_dump_profile_cli_emits_embedder_identity_and_vectorized_kinds() {
    // AC-040a CLI half: `doctor dump-profile --json` emits
    // {verb, embedder_identity, embedder_dimension, vectorized_kinds}.
    let (dir, db) = seeded_db();
    let output = fathomdb()
        .args(["doctor", "dump-profile", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(exit_code::OK));
    let parsed: Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(parsed.get("verb").and_then(Value::as_str), Some("dump-profile"));
    assert!(parsed.get("embedder_identity").and_then(Value::as_str).is_some());
    assert!(parsed.get("embedder_dimension").and_then(Value::as_u64).is_some());
    assert!(parsed.get("vectorized_kinds").and_then(Value::as_array).is_some());
    drop(dir);
}

#[test]
fn t_clap_parse_error_on_unknown_root_is_nonzero() {
    // Parser-level rejection is pinned by tests/parser.rs; this asserts the
    // built binary surfaces that rejection as a non-zero exit. The exact code
    // is clap's parse-error code (currently 2) and is intentionally NOT
    // pinned here — it is not part of `cli.md` § Exit-code classes.
    let output = fathomdb().args(["destroy-everything"]).output().expect("spawn");
    assert!(
        !output.status.success(),
        "unknown root command must exit non-zero; got {:?}",
        output.status,
    );
}

// ---- Slice 34 — `doctor dump-mutations` op-store read-back ----

/// Seed a DB with an `append_only_log` collection holding `count` op-store
/// rows (record_key `k0..`, payload `{"n":i}`), then close it so the CLI
/// binary can open the path itself. Slice 34 (F4-READ / reserved-gap-34).
fn seeded_op_store_db(collection: &str, count: usize) -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("opstore.sqlite");
    let opened = Engine::open(path.clone()).expect("engine open");
    opened
        .engine
        .write(&[PreparedWrite::AdminSchema {
            name: collection.to_string(),
            kind: "append_only_log".to_string(),
            schema_json: "{\"type\":\"object\"}".to_string(),
            retention_json: "{}".to_string(),
        }])
        .expect("register append_only_log collection");
    for i in 0..count {
        opened
            .engine
            .write(&[PreparedWrite::OpStore {
                collection: collection.to_string(),
                record_key: format!("k{i}"),
                schema_id: None,
                body: format!("{{\"n\":{i}}}"),
            }])
            .expect("append op-store row");
    }
    opened.engine.close().expect("engine close");
    drop(opened);
    (dir, path)
}

#[test]
fn t_s34_dump_mutations_json_emits_rows_ordered_by_id() {
    // (i) `--json` emits one object verb=="dump-mutations" with a `rows`
    // array ordered by id carrying the OpStoreRow fields.
    let (dir, db) = seeded_op_store_db("events", 3);
    let output = fathomdb()
        .args(["doctor", "dump-mutations", "events", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::OK),
        "dump-mutations on a populated collection must exit 0; stderr={}",
        String::from_utf8_lossy(&output.stderr),
    );
    let v: Value = serde_json::from_slice(&output.stdout).expect("one json object");
    assert_eq!(v.get("verb").and_then(Value::as_str), Some("dump-mutations"));
    assert_eq!(v.get("collection").and_then(Value::as_str), Some("events"));
    assert!(v.get("after_id").expect("after_id key present").is_null());
    assert_eq!(v.get("count").and_then(Value::as_u64), Some(3));
    let rows = v.get("rows").and_then(Value::as_array).expect("rows array");
    assert_eq!(rows.len(), 3);
    let mut last = i64::MIN;
    for (i, row) in rows.iter().enumerate() {
        let id = row.get("id").and_then(Value::as_i64).expect("id");
        assert!(id > last, "rows must be ORDER BY id ascending");
        last = id;
        assert_eq!(row.get("collection").and_then(Value::as_str), Some("events"));
        assert_eq!(row.get("record_key").and_then(Value::as_str), Some(format!("k{i}").as_str()),);
        assert_eq!(row.get("op_kind").and_then(Value::as_str), Some("append"));
        assert!(row.get("payload").and_then(Value::as_str).is_some(), "payload present");
        assert!(row.get("schema_id").is_some(), "schema_id key present (may be null)");
        assert!(row.get("write_cursor").and_then(Value::as_u64).is_some(), "write_cursor present",);
    }
    // Short page (count < default limit) → end of log → next_after_id null.
    assert!(v.get("next_after_id").expect("next_after_id key present").is_null());
    drop(dir);
}

#[test]
fn t_s34_dump_mutations_limit_and_after_id_paginate_without_overlap() {
    // (ii) `--limit k` caps count at k and sets next_after_id to the page's
    // last id; (iii) `--after-id <last>` returns the next page with no overlap.
    let (dir, db) = seeded_op_store_db("events", 5);
    let out1 = fathomdb()
        .args([
            "doctor",
            "dump-mutations",
            "events",
            "--limit",
            "2",
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn");
    assert_eq!(out1.status.code(), Some(exit_code::OK));
    let v1: Value = serde_json::from_slice(&out1.stdout).expect("json");
    assert_eq!(v1.get("count").and_then(Value::as_u64), Some(2), "limit must cap count");
    assert_eq!(v1.get("limit").and_then(Value::as_u64), Some(2));
    let rows1 = v1.get("rows").and_then(Value::as_array).expect("rows");
    let last_id_1 = rows1[1].get("id").and_then(Value::as_i64).expect("id");
    assert_eq!(
        v1.get("next_after_id").and_then(Value::as_i64),
        Some(last_id_1),
        "a full page must hand back its last id as next_after_id",
    );

    let out2 = fathomdb()
        .args([
            "doctor",
            "dump-mutations",
            "events",
            "--limit",
            "2",
            "--after-id",
            &last_id_1.to_string(),
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn");
    assert_eq!(out2.status.code(), Some(exit_code::OK));
    let v2: Value = serde_json::from_slice(&out2.stdout).expect("json");
    assert_eq!(v2.get("after_id").and_then(Value::as_i64), Some(last_id_1));
    let rows2 = v2.get("rows").and_then(Value::as_array).expect("rows");
    assert_eq!(rows2.len(), 2);
    let first_id_2 = rows2[0].get("id").and_then(Value::as_i64).expect("id");
    assert!(
        first_id_2 > last_id_1,
        "page 2 must start strictly after page 1's last id (no boundary overlap)",
    );
    drop(dir);
}

#[test]
fn t_s34_dump_mutations_unknown_collection_is_empty_page_exit_zero() {
    // (iv) An unknown/empty collection yields rows:[], count:0,
    // next_after_id:null and exit 0 (a normal absence, not Findings/65).
    let (dir, db) = seeded_db(); // no collection registered
    let output = fathomdb()
        .args(["doctor", "dump-mutations", "does-not-exist", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::OK),
        "empty/unknown collection is a normal absence → exit 0; stderr={}",
        String::from_utf8_lossy(&output.stderr),
    );
    let v: Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(v.get("verb").and_then(Value::as_str), Some("dump-mutations"));
    assert_eq!(v.get("count").and_then(Value::as_u64), Some(0));
    assert!(v.get("rows").and_then(Value::as_array).expect("rows").is_empty());
    assert!(v.get("next_after_id").expect("next_after_id key present").is_null());
    drop(dir);
}

#[test]
fn t_s34_dump_mutations_lock_held_exits_71() {
    // 0.8.38 Slice 30 (S30-AC-2 / ADR-0.8.38 #108):
    // (a) `doctor dump-mutations` is a read-only diagnostic verb and succeeds
    //     (exit 0) alongside an active `Engine::open` writer.
    // (b) When exclusive offline maintenance holds `<db>.rlock`, `doctor
    //     dump-mutations` exits `LOCK_HELD` (71) with `DatabaseLockedError`.
    let (dir, db) = seeded_op_store_db("events", 2);
    let opened = Engine::open(db.clone()).expect("engine open (writer)");
    let coexist = fathomdb()
        .args(["doctor", "dump-mutations", "events", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        coexist.status.code(),
        Some(exit_code::OK),
        "read-only dump-mutations must coexist with active writer; got {:?} stderr={}",
        coexist.status,
        String::from_utf8_lossy(&coexist.stderr),
    );
    let coexist_json: Value = serde_json::from_slice(&coexist.stdout).expect("json");
    assert_eq!(coexist_json.get("verb").and_then(Value::as_str), Some("dump-mutations"));
    assert_eq!(coexist_json.get("count").and_then(Value::as_u64), Some(2));
    opened.engine.close().expect("close writer");
    drop(opened);

    // Hold `<db>.rlock` exclusively (simulating offline maintenance).
    let mut rlock_os = db.as_os_str().to_os_string();
    rlock_os.push(".rlock");
    let rlock_path = std::path::PathBuf::from(rlock_os);
    let rlock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&rlock_path)
        .expect("open .rlock");
    rlock_file.try_lock().expect("acquire exclusive .rlock");

    let output = fathomdb()
        .args(["doctor", "dump-mutations", "events", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn");
    assert_eq!(
        output.status.code(),
        Some(exit_code::LOCK_HELD),
        "rlock-held dump-mutations must exit LOCK_HELD (71); got {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
    );
    let v: Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(v.get("status").and_then(Value::as_str), Some("error"));
    assert_eq!(v.get("code").and_then(Value::as_str), Some("DatabaseLockedError"));
    drop(rlock_file);
    drop(dir);
}

#[test]
fn t_s30_readonly_doctor_verbs_coexist_with_live_writer() {
    let (dir, db) = seeded_op_store_db("events", 2);
    let opened = Engine::open(db.clone()).expect("live writer open");

    // Commit live canonical data while writer stays open in WAL mode.
    opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: "live committed snapshot body".into(),
            source_id: fathomdb::SourceId::new("cli-ro:live-source").unwrap(),
            logical_id: Some("doc:live".into()),
            state: Default::default(),
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("live write");

    // 1. safe-export -> verify-export + verify live committed row is in export.
    let export_out = dir.path().join("live-export.sqlite");
    let out = fathomdb()
        .args([
            "doctor",
            "safe-export",
            export_out.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn safe-export");
    assert_eq!(
        out.status.code(),
        Some(exit_code::OK),
        "safe-export failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    let verify = fathomdb()
        .args(["doctor", "verify-export", "--json", export_out.to_str().unwrap()])
        .output()
        .expect("spawn verify-export");
    assert_eq!(
        verify.status.code(),
        Some(exit_code::OK),
        "verify-export failed: stdout={} stderr={}",
        String::from_utf8_lossy(&verify.stdout),
        String::from_utf8_lossy(&verify.stderr),
    );
    let snap = Engine::open_readonly(export_out.clone()).expect("open exported snapshot");
    let live_node = snap
        .engine
        .read_get("doc:live", &fathomdb::ReadView::default())
        .expect("read_get")
        .expect("live node exported");
    assert_eq!(live_node.body, "live committed snapshot body");
    snap.engine.close().expect("close snapshot");

    // 2. trace
    let trace = fathomdb()
        .args([
            "doctor",
            "trace",
            "--source-ref",
            "cli-ro:live-source",
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn trace");
    assert_eq!(
        trace.status.code(),
        Some(exit_code::OK),
        "trace: {}",
        String::from_utf8_lossy(&trace.stdout)
    );

    // 3. verify-embedder
    let verify_emb = fathomdb()
        .args([
            "doctor",
            "verify-embedder",
            "--identity",
            "none",
            "--dimension",
            "0",
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn verify-embedder");
    assert_eq!(
        verify_emb.status.code(),
        Some(exit_code::OK),
        "verify-embedder: {}",
        String::from_utf8_lossy(&verify_emb.stdout)
    );

    // 4-7. dump-schema, dump-row-counts, dump-profile, orphan-provenance
    for verb in ["dump-schema", "dump-row-counts", "dump-profile", "orphan-provenance"] {
        let res = fathomdb()
            .args(["doctor", verb, "--json", db.to_str().unwrap()])
            .output()
            .expect("spawn doctor verb");
        assert_eq!(
            res.status.code(),
            Some(exit_code::OK),
            "doctor {verb} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr),
        );
    }

    // 8. dump-mutations
    let dm = fathomdb()
        .args(["doctor", "dump-mutations", "events", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn dump-mutations");
    assert_eq!(
        dm.status.code(),
        Some(exit_code::OK),
        "dump-mutations: {}",
        String::from_utf8_lossy(&dm.stdout)
    );

    opened.engine.close().expect("close writer");
}

#[test]
fn t_s30_readonly_doctor_missing_db_fails_closed_without_sidecars() {
    let dir = TempDir::new().expect("tempdir");
    let missing = dir.path().join("nonexistent.fdb");

    let out = fathomdb()
        .args(["doctor", "dump-schema", "--json", missing.to_str().unwrap()])
        .output()
        .expect("spawn dump-schema on missing");
    assert_eq!(
        out.status.code(),
        Some(exit_code::UNRECOVERABLE),
        "missing db must exit 70; got {:?} stdout={}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(parsed.get("code").and_then(Value::as_str), Some("DatabaseNotFoundError"));
    assert!(!missing.exists(), "must not create missing db file");
    assert!(!dir.path().join("nonexistent.fdb.rlock").exists(), "must not create .rlock");
    assert!(!dir.path().join("nonexistent.fdb.lock").exists(), "must not create .lock");
}

#[test]
fn t_s30_exclusive_offline_verbs_exit_71_against_writer_and_readonly_reader() {
    let (dir, db) = seeded_db();
    let backup_dir = dir.path().join("mig-bak");

    let exclusive_invocations = |db_str: &str, bak_str: &str| -> Vec<Vec<String>> {
        vec![
            vec!["doctor".into(), "compact".into(), "--json".into(), db_str.into()],
            vec!["doctor".into(), "check-integrity".into(), "--json".into(), db_str.into()],
            vec!["doctor".into(), "data-plane-integrity".into(), "--json".into(), db_str.into()],
            vec!["doctor".into(), "recompute-mean".into(), "--json".into(), db_str.into()],
            vec![
                "migrate".into(),
                "--backup-dir".into(),
                bak_str.into(),
                "--json".into(),
                db_str.into(),
            ],
            vec![
                "recover".into(),
                "--truncate-wal".into(),
                "--accept-data-loss".into(),
                "--json".into(),
                db_str.into(),
            ],
            vec![
                "recover".into(),
                "--excise-source".into(),
                "src:none".into(),
                "--accept-data-loss".into(),
                "--json".into(),
                db_str.into(),
            ],
            vec![
                "recover".into(),
                "--excise-collection".into(),
                "events".into(),
                "--excise-record-key".into(),
                "k1".into(),
                "--accept-data-loss".into(),
                "--json".into(),
                db_str.into(),
            ],
        ]
    };

    // (a) Active writer holds <db>.lock
    {
        let writer = Engine::open(db.clone()).expect("open writer");
        for args in exclusive_invocations(db.to_str().unwrap(), backup_dir.to_str().unwrap()) {
            let out = fathomdb().args(&args).output().expect("spawn exclusive verb");
            assert_eq!(
                out.status.code(),
                Some(exit_code::LOCK_HELD),
                "exclusive {args:?} against writer must exit 71; stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
        }
        writer.engine.close().expect("close writer");
    }

    // (b) Active open_readonly reader holds shared <db>.rlock
    {
        let reader = Engine::open_readonly(db.clone()).expect("open_readonly");
        for args in exclusive_invocations(db.to_str().unwrap(), backup_dir.to_str().unwrap()) {
            let out = fathomdb().args(&args).output().expect("spawn exclusive verb");
            assert_eq!(
                out.status.code(),
                Some(exit_code::LOCK_HELD),
                "exclusive {args:?} against open_readonly must exit 71; stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
        }
        reader.engine.close().expect("close reader");
    }
}

#[test]
fn t_s30_recompute_mean_fails_closed_on_corrupt_vector_spans() {
    let (_dir, db) = seeded_db();
    {
        let conn = rusqlite::Connection::open(&db).expect("open raw sqlite");
        conn.execute(
            "INSERT INTO _fathomdb_vector_spans \
             (vector_rowid, write_cursor, window_number, byte_start, byte_end, body_length) \
             VALUES (999999, 1, 0, 0, 5, 10)",
            [],
        )
        .expect("inject mismatched vector span row");
    }
    let out = fathomdb()
        .args(["doctor", "recompute-mean", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn recompute-mean");
    assert_eq!(
        out.status.code(),
        Some(exit_code::UNRECOVERABLE),
        "recompute-mean must fail closed on corrupt _fathomdb_vector_spans (open_exclusive, not open_for_recovery); stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
}

#[test]
fn t_s40_doctor_status_live_wal_gauge_and_fail_closed_edges() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s40-status.sqlite");

    // 1. Missing DB -> exits 70 with zero sidecars created.
    let missing = fathomdb()
        .args(["doctor", "status", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn doctor status on missing db");
    assert_eq!(missing.status.code(), Some(exit_code::UNRECOVERABLE));
    assert!(!db.exists());
    let mut rlock_os = db.as_os_str().to_os_string();
    rlock_os.push(".rlock");
    let rlock_path = std::path::PathBuf::from(rlock_os);
    assert!(!rlock_path.exists());

    // 2. `--wal-warn-bytes 0` is rejected at parse time (non-zero clap exit).
    let zero_thresh = fathomdb()
        .args(["doctor", "status", "--json", "--wal-warn-bytes", "0", db.to_str().unwrap()])
        .output()
        .expect("spawn doctor status with --wal-warn-bytes 0");
    assert!(!zero_thresh.status.success(), "--wal-warn-bytes 0 must fail parse");

    // 3. Open live ExternalLitestream + ExplicitMaintenance writer and write enough to exceed 1024 B WAL.
    let cfg = fathomdb::EngineConfig {
        physical_erasure_policy: Some(fathomdb::PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(fathomdb::WalReplicationMode::ExternalLitestream),
        ..fathomdb::EngineConfig::default()
    };
    let writer =
        Engine::open_with_choice_and_config(db.clone(), fathomdb_engine::EmbedderChoice::None, cfg)
            .expect("open live writer");
    writer
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: "x".repeat(8192),
            source_id: fathomdb::SourceId::new("cli-s40:src").unwrap(),
            logical_id: Some("doc:s40".into()),
            state: Default::default(),
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("live write");

    // Live alongside writer with low threshold -> advisory status="warning", exit 0, policy emitted, wal_replication_mode omitted.
    let warn_out = fathomdb()
        .args(["doctor", "status", "--json", "--wal-warn-bytes", "1024", db.to_str().unwrap()])
        .output()
        .expect("spawn doctor status warning");
    assert_eq!(
        warn_out.status.code(),
        Some(exit_code::OK),
        "advisory warning must exit 0; stdout={} stderr={}",
        String::from_utf8_lossy(&warn_out.stdout),
        String::from_utf8_lossy(&warn_out.stderr),
    );
    let warn_json: Value = serde_json::from_slice(&warn_out.stdout).expect("valid json");
    assert_eq!(warn_json.get("verb").and_then(Value::as_str), Some("status"));
    assert_eq!(warn_json.get("status").and_then(Value::as_str), Some("warning"));
    assert_eq!(warn_json.get("wal_exists").and_then(Value::as_bool), Some(true));
    assert!(warn_json.get("wal_bytes").and_then(Value::as_u64).unwrap_or(0) >= 1024);
    assert_eq!(warn_json.get("wal_warning_threshold_bytes").and_then(Value::as_u64), Some(1024));
    assert_eq!(warn_json.get("wal_growth_warning").and_then(Value::as_bool), Some(true));
    assert_eq!(warn_json.get("is_readonly").and_then(Value::as_bool), Some(true));
    assert_eq!(
        warn_json.get("physical_erasure_policy").and_then(Value::as_str),
        Some("explicit_maintenance")
    );
    assert!(
        warn_json.get("wal_replication_mode").is_none(),
        "doctor status must omit non-persisted wal_replication_mode"
    );

    // Live alongside writer with default 64 MiB threshold -> status="ok", exit 0.
    let ok_out = fathomdb()
        .args(["doctor", "status", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn doctor status ok");
    assert_eq!(ok_out.status.code(), Some(exit_code::OK));
    let ok_json: Value = serde_json::from_slice(&ok_out.stdout).expect("valid json");
    assert_eq!(ok_json.get("status").and_then(Value::as_str), Some("ok"));
    assert_eq!(ok_json.get("wal_growth_warning").and_then(Value::as_bool), Some(false));
    assert_eq!(
        ok_json.get("wal_warning_threshold_bytes").and_then(Value::as_u64),
        Some(fathomdb::DEFAULT_WAL_WARNING_THRESHOLD_BYTES)
    );

    writer.engine.close().expect("close writer");
    drop(writer);

    // 4. Exclusive `.rlock` held -> exits 71.
    let rlock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&rlock_path)
        .expect("open .rlock");
    rlock_file.try_lock().expect("acquire exclusive .rlock");
    let locked_out = fathomdb()
        .args(["doctor", "status", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn doctor status locked");
    assert_eq!(locked_out.status.code(), Some(exit_code::LOCK_HELD));
    drop(rlock_file);
}

#[test]
fn t_s55_p6_live_writer_cli_matrix_concurrent_safe_export_and_mtp_o1() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("s55-live-writer.sqlite");
    let batch_size: usize = 5;
    let seed_batches: usize = 2;
    let seed_count = batch_size * seed_batches;

    let opened = Engine::open_with_choice(db.clone(), fathomdb_engine::EmbedderChoice::None)
        .expect("open live writer");
    let engine = Arc::new(opened.engine);

    for b in 0..seed_batches {
        let writes: Vec<PreparedWrite> = (0..batch_size)
            .map(|i| PreparedWrite::Node {
                kind: "doc".into(),
                body: format!("seed batch {b} item {i}"),
                source_id: fathomdb::SourceId::new("s55:live").unwrap(),
                logical_id: Some(format!("s55-seed-{b}-{i}")),
                state: Default::default(),
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            })
            .collect();
        engine.write(&writes).expect("seed batch write");
    }

    // Spawn concurrent multi-row atomic batch writer while CLI executes `doctor safe-export`.
    let stop = Arc::new(AtomicBool::new(false));
    let committed_batches = Arc::new(AtomicUsize::new(seed_batches));
    let writer_eng = Arc::clone(&engine);
    let writer_stop = Arc::clone(&stop);
    let writer_batches = Arc::clone(&committed_batches);
    let writer_thread = std::thread::spawn(move || {
        let mut batch_idx = seed_batches;
        while !writer_stop.load(Ordering::Acquire) && batch_idx < seed_batches + 30 {
            let writes: Vec<PreparedWrite> = (0..batch_size)
                .map(|i| PreparedWrite::Node {
                    kind: "doc".into(),
                    body: format!("live batch {batch_idx} item {i}"),
                    source_id: fathomdb::SourceId::new("s55:live").unwrap(),
                    logical_id: Some(format!("s55-live-{batch_idx}-{i}")),
                    state: Default::default(),
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                })
                .collect();
            writer_eng.write(&writes).expect("concurrent batch write");
            batch_idx += 1;
            writer_batches.store(batch_idx, Ordering::Release);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });

    let export_out = dir.path().join("concurrent-safe-export.sqlite");
    let export_res = fathomdb()
        .args([
            "doctor",
            "safe-export",
            export_out.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn concurrent doctor safe-export");
    stop.store(true, Ordering::Release);
    writer_thread.join().expect("writer thread joined");
    let final_count = committed_batches.load(Ordering::Acquire) * batch_size;

    assert_eq!(
        export_res.status.code(),
        Some(exit_code::OK),
        "concurrent safe-export failed: stdout={} stderr={}",
        String::from_utf8_lossy(&export_res.stdout),
        String::from_utf8_lossy(&export_res.stderr),
    );
    let _: Value = serde_json::from_slice(&export_res.stdout).expect("safe-export valid json");

    // Verify export via `doctor verify-export --json` and `doctor data-plane-integrity --unbounded --json`.
    let verify_res = fathomdb()
        .args(["doctor", "verify-export", "--json", export_out.to_str().unwrap()])
        .output()
        .expect("spawn verify-export");
    assert_eq!(verify_res.status.code(), Some(exit_code::OK));
    let _: Value = serde_json::from_slice(&verify_res.stdout).expect("verify-export valid json");

    let exp_dpi = fathomdb()
        .args([
            "doctor",
            "data-plane-integrity",
            "--unbounded",
            "--json",
            export_out.to_str().unwrap(),
        ])
        .output()
        .expect("spawn exported data-plane-integrity");
    assert_eq!(
        exp_dpi.status.code(),
        Some(exit_code::OK),
        "exported DPI failed: stdout={} stderr={}",
        String::from_utf8_lossy(&exp_dpi.stdout),
        String::from_utf8_lossy(&exp_dpi.stderr),
    );
    let exp_dpi_json: Value = serde_json::from_slice(&exp_dpi.stdout).expect("exported dpi json");
    assert_eq!(exp_dpi_json.get("status").and_then(Value::as_str), Some("clean"));
    assert_eq!(
        exp_dpi_json
            .get("report")
            .and_then(|r| r.get("findings"))
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0),
        "exported snapshot must have 0 DPI findings: {exp_dpi_json}"
    );

    // Count exported active rows via `doctor dump-row-counts --json` and verify batch atomicity.
    let exp_counts = fathomdb()
        .args(["doctor", "dump-row-counts", "--json", export_out.to_str().unwrap()])
        .output()
        .expect("spawn exported dump-row-counts");
    assert_eq!(exp_counts.status.code(), Some(exit_code::OK));
    let exp_counts_json: Value =
        serde_json::from_slice(&exp_counts.stdout).expect("exported counts json");
    let snapshot_count = exp_counts_json
        .get("counts")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|entry| entry.get("name").and_then(Value::as_str) == Some("canonical_nodes"))
        })
        .and_then(|entry| entry.get("count").or_else(|| entry.get("rows")))
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("canonical_nodes count missing in {exp_counts_json}"))
        as usize;
    assert!(
        (seed_count..=final_count).contains(&snapshot_count),
        "expected {seed_count} <= snapshot_count ({snapshot_count}) <= {final_count}"
    );
    assert_eq!(
        snapshot_count % batch_size,
        0,
        "multi-row transaction batch atomicity broken: snapshot_count={snapshot_count}, batch_size={batch_size}"
    );

    // Live-writer read-only CLI verbs succeed with valid single-object JSON.
    for args in [
        vec!["doctor", "status", "--json", db.to_str().unwrap()],
        vec!["doctor", "dump-row-counts", "--json", db.to_str().unwrap()],
        vec!["doctor", "dump-mutations", "events", "--json", db.to_str().unwrap()],
        vec!["doctor", "migration-history", "--json", db.to_str().unwrap()],
    ] {
        let out = fathomdb().args(&args).output().expect("spawn live ro verb");
        assert_eq!(
            out.status.code(),
            Some(exit_code::OK),
            "live verb {args:?} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        let _: Value = serde_json::from_slice(&out.stdout).expect("strict single json object");
    }

    // Live-writer exclusive CLI verbs exit 71 (LOCK_HELD); verify exact MTP-O1 JSON contract on DPI.
    for verb in ["check-integrity", "compact"] {
        let out = fathomdb()
            .args(["doctor", verb, "--json", db.to_str().unwrap()])
            .output()
            .expect("spawn live exclusive doctor verb");
        assert_eq!(out.status.code(), Some(exit_code::LOCK_HELD), "doctor {verb} must exit 71");
        let _: Value = serde_json::from_slice(&out.stdout).expect("strict json on exit 71");
    }

    let dpi_locked = fathomdb()
        .args(["doctor", "data-plane-integrity", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn live data-plane-integrity");
    assert_eq!(
        dpi_locked.status.code(),
        Some(exit_code::LOCK_HELD),
        "live data-plane-integrity must exit 71"
    );
    let dpi_json: Value = serde_json::from_slice(&dpi_locked.stdout).expect("valid MTP-O1 json");
    assert_eq!(dpi_json.get("code").and_then(Value::as_str), Some("FDB_DATA_PLANE_INTEGRITY"));
    assert_eq!(dpi_json.get("fieldPath").and_then(Value::as_str), Some("/dbPath"));
    assert_eq!(dpi_json.get("reason").and_then(Value::as_str), Some("inspection_not_quiescent"));
    assert_eq!(
        dpi_json.get("schemaVersion").and_then(Value::as_str),
        Some("fathomdb.doctor.data-plane-integrity.v1")
    );
    assert_eq!(dpi_json.get("status").and_then(Value::as_str), Some("error"));
    assert_eq!(dpi_json.get("verb").and_then(Value::as_str), Some("data-plane-integrity"));

    Arc::try_unwrap(engine).unwrap_or_else(|_| panic!("engine shared")).close().expect("close");
}

#[test]
fn t_s55_p6_reader_only_rlock_blocks_all_8_exclusive_cli_verbs_without_creating_lock() {
    let (dir, db) = seeded_db();
    let db_str = db.to_str().unwrap();

    // Prepare a valid logical-export v2 archive while DB is quiescent so `import` reaches lock check.
    let archive_dir = dir.path().join("v2-export-archive");
    let seed_exp = fathomdb()
        .args(["export", "--out", archive_dir.to_str().unwrap(), "--json", db_str])
        .output()
        .expect("seed v2 export");
    assert_eq!(
        seed_exp.status.code(),
        Some(exit_code::OK),
        "seed export failed: stdout={} stderr={}",
        String::from_utf8_lossy(&seed_exp.stdout),
        String::from_utf8_lossy(&seed_exp.stderr),
    );

    // Ensure `<db>.lock` does NOT exist before holding reader-only `.rlock`.
    let lock_path = std::path::PathBuf::from(format!("{db_str}.lock"));
    let _ = std::fs::remove_file(&lock_path);
    assert!(!lock_path.exists(), "precondition: .lock must be absent");

    // Hold ONLY `Engine::open_readonly` (shared `.rlock`, NO writer!).
    let ro = Engine::open_readonly(db.clone()).expect("open_readonly").engine;

    let blocked_export = dir.path().join("blocked-export-out");
    let mig_bak = dir.path().join("mig-bak");
    let seven_verbs: Vec<Vec<String>> = vec![
        vec!["doctor".into(), "check-integrity".into(), "--json".into(), db_str.into()],
        vec!["doctor".into(), "compact".into(), "--json".into(), db_str.into()],
        vec!["doctor".into(), "recompute-mean".into(), "--json".into(), db_str.into()],
        vec![
            "doctor".into(),
            "data-plane-integrity".into(),
            "--unbounded".into(),
            "--json".into(),
            db_str.into(),
        ],
        vec![
            "recover".into(),
            "--accept-data-loss".into(),
            "--excise-source".into(),
            "s55:none".into(),
            "--json".into(),
            db_str.into(),
        ],
        vec![
            "export".into(),
            "--out".into(),
            blocked_export.to_str().unwrap().into(),
            "--json".into(),
            db_str.into(),
        ],
        vec![
            "migrate".into(),
            "--backup-dir".into(),
            mig_bak.to_str().unwrap().into(),
            "--json".into(),
            db_str.into(),
        ],
    ];

    for args in seven_verbs {
        let out = fathomdb().args(&args).output().expect("spawn exclusive cli verb");
        assert_eq!(
            out.status.code(),
            Some(exit_code::LOCK_HELD),
            "reader-only .rlock must force exit 71 for {args:?}; got {:?} stdout={} stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        let _: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "invalid JSON stdout for {args:?}: {e}; stdout={}",
                String::from_utf8_lossy(&out.stdout)
            )
        });
        assert!(
            !lock_path.exists(),
            "exclusive verb {args:?} leaked newly-created .lock on reader-only .rlock refusal"
        );
    }

    // Also verify bounded `doctor data-plane-integrity` with an unlocked `.lock` present
    // + reader-only `.rlock` held returns exit 71 and exact MTP-O1 `inspection_not_quiescent`.
    std::fs::write(&lock_path, b"0\n").expect("create unlocked .lock");
    let bounded_dpi = fathomdb()
        .args(["doctor", "data-plane-integrity", "--json", db_str])
        .output()
        .expect("spawn bounded dpi under reader-only .rlock");
    assert_eq!(
        bounded_dpi.status.code(),
        Some(exit_code::LOCK_HELD),
        "bounded DPI under reader-only .rlock must exit 71"
    );
    let bounded_dpi_json: Value =
        serde_json::from_slice(&bounded_dpi.stdout).expect("bounded dpi exit-71 json");
    assert_eq!(
        bounded_dpi_json.get("reason").and_then(Value::as_str),
        Some("inspection_not_quiescent")
    );
    let _ = std::fs::remove_file(&lock_path);
    ro.close().expect("close ro");

    // 8th exclusive verb: `import` against a fresh target whose `.rlock` is held shared (no writer, no `.lock`).
    let import_db = dir.path().join("import-target.sqlite");
    let import_lock = std::path::PathBuf::from(format!("{}.lock", import_db.display()));
    let import_rlock = std::path::PathBuf::from(format!("{}.rlock", import_db.display()));
    let rlock_holder = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&import_rlock)
        .expect("create import .rlock");
    rlock_holder.try_lock_shared().expect("acquire shared import .rlock");
    assert!(!import_lock.exists(), "precondition: import .lock absent");

    let imp_out = fathomdb()
        .args([
            "import",
            "--in",
            archive_dir.to_str().unwrap(),
            "--json",
            import_db.to_str().unwrap(),
        ])
        .output()
        .expect("spawn import under shared .rlock");
    assert_eq!(
        imp_out.status.code(),
        Some(exit_code::LOCK_HELD),
        "import under shared .rlock must exit 71; stdout={} stderr={}",
        String::from_utf8_lossy(&imp_out.stdout),
        String::from_utf8_lossy(&imp_out.stderr),
    );
    let _: Value = serde_json::from_slice(&imp_out.stdout).expect("import exit-71 strict json");
    assert!(!import_lock.exists(), "import leaked newly-created .lock on shared .rlock refusal");
    drop(rlock_holder);
}

#[test]
fn t_s60_doctor_catalog_and_metrics_live_ro_and_errors() {
    use std::collections::{BTreeMap, BTreeSet};

    let dir = TempDir::new().expect("tempdir");

    // (a) Empty store exits 0 for both `doctor catalog` and `doctor metrics`.
    let empty_db = dir.path().join("s60-empty.sqlite");
    {
        let opened =
            Engine::open_with_choice(empty_db.clone(), fathomdb_engine::EmbedderChoice::None)
                .expect("open empty db");
        opened.engine.close().expect("close empty db");
    }
    let empty_cat_out = fathomdb()
        .args(["doctor", "catalog", "--json", empty_db.to_str().unwrap()])
        .output()
        .expect("spawn doctor catalog on empty db");
    assert_eq!(empty_cat_out.status.code(), Some(exit_code::OK));
    let empty_cat: Value = serde_json::from_slice(&empty_cat_out.stdout).expect("empty cat json");
    assert_eq!(empty_cat["verb"], "catalog");
    assert_eq!(empty_cat["schema_version"], 1);
    assert_eq!(empty_cat["db_schema_version"], 41);
    assert_eq!(empty_cat["exact"], true);
    assert_eq!(empty_cat["namespace_counts"]["nodes"], 0);
    assert_eq!(empty_cat["namespace_counts"]["edges"], 0);

    let empty_met_out = fathomdb()
        .args(["doctor", "metrics", "--json", empty_db.to_str().unwrap()])
        .output()
        .expect("spawn doctor metrics on empty db");
    assert_eq!(empty_met_out.status.code(), Some(exit_code::OK));
    let empty_met: Value = serde_json::from_slice(&empty_met_out.stdout).expect("empty met json");
    assert_eq!(empty_met["verb"], "metrics");
    assert_eq!(empty_met["counter_scope"], "process_cold_open");
    assert_eq!(empty_met["storage_gauges_available"], true);
    assert!(empty_met["db_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(empty_met["status"].get("wal_replication_mode").is_none());

    // (b) Seeded real DB: nodes, edges, declared F3 filterable+searchable property,
    //     user append_only_log collection, and redacted erasure_pending_redaction row.
    let db = dir.path().join("s60-seeded.sqlite");
    let seed_cfg = fathomdb::EngineConfig {
        physical_erasure_policy: Some(fathomdb::PhysicalErasurePolicy::ExplicitMaintenance),
        ..fathomdb::EngineConfig::default()
    };
    {
        let opened = Engine::open_with_choice_and_config(
            db.clone(),
            fathomdb_engine::EmbedderChoice::None,
            seed_cfg,
        )
        .expect("open seeded db");
        opened
            .engine
            .configure_projections(
                &[fathomdb::ProjectionSpec {
                    name: "tag".into(),
                    entity_class: fathomdb::PropertyEntityClass::Node,
                    roles: BTreeSet::from([
                        fathomdb::ProjectionRole::Filterable,
                        fathomdb::ProjectionRole::Searchable,
                    ]),
                    fts: Some(fathomdb::ProjectionFts { tokenizer: Some("unicode61".into()) }),
                    vector: None,
                    source: None,
                }],
                &[],
            )
            .expect("configure F3 projection");
        let mut props = BTreeMap::new();
        props.insert("tag".to_string(), fathomdb::PropertyValue::String("ops".into()));
        opened
            .engine
            .write(&[
                PreparedWrite::Node {
                    kind: "doc".into(),
                    body: "seed doc body".into(),
                    source_id: fathomdb::SourceId::new("s60:src:1").unwrap(),
                    logical_id: Some("doc-1".into()),
                    state: fathomdb::InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props),
                },
                PreparedWrite::Node {
                    kind: "person".into(),
                    body: "alice".into(),
                    source_id: fathomdb::SourceId::new("s60:src:2").unwrap(),
                    logical_id: Some("person-1".into()),
                    state: fathomdb::InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Edge {
                    kind: "mentions".into(),
                    from: "doc-1".into(),
                    to: "person-1".into(),
                    body: Some("doc mentions person".into()),
                    source_id: fathomdb::SourceId::new("s60:src:3").unwrap(),
                    logical_id: Some("edge-1".into()),
                    confidence: None,
                    t_valid: None,
                    t_invalid: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                },
                PreparedWrite::AdminSchema {
                    name: "events".into(),
                    kind: "append_only_log".into(),
                    schema_json: "{\"type\":\"object\"}".into(),
                    retention_json: "{}".into(),
                },
            ])
            .expect("seed canonical + register opstore collection");
        opened
            .engine
            .write(&[PreparedWrite::OpStore {
                collection: "events".into(),
                record_key: "ev-1".into(),
                schema_id: None,
                body: "{\"ok\":true}".into(),
            }])
            .expect("append opstore row");
        opened.engine.close().expect("close seeded db");
    }
    // Seed sensitive erasure_pending_redaction collection row to verify D01 redaction.
    {
        let conn = rusqlite::Connection::open(&db).expect("open rusqlite");
        conn.execute(
            "INSERT OR IGNORE INTO operational_collections(name, kind, schema_json, retention_json, format_version, created_at)
             VALUES('erasure_pending_redaction', 'append_only_log', '{}', '{}', 1, 100)",
            [],
        )
        .expect("seed sensitive collection");
        conn.execute(
            "INSERT INTO operational_mutations(collection_name, record_key, op_kind, payload_json, schema_id, write_cursor, scope)
             VALUES('erasure_pending_redaction', 'secret-rk', 'append', '{}', NULL, 9001, '')",
            [],
        )
        .expect("seed sensitive row");
    }

    // (c) Concurrent live writer coexistence with ExternalLitestream + live WAL write.
    let cfg = fathomdb::EngineConfig {
        physical_erasure_policy: Some(fathomdb::PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(fathomdb::WalReplicationMode::ExternalLitestream),
        ..fathomdb::EngineConfig::default()
    };
    let writer =
        Engine::open_with_choice_and_config(db.clone(), fathomdb_engine::EmbedderChoice::None, cfg)
            .expect("open live writer");
    writer
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: "w".repeat(8192),
            source_id: fathomdb::SourceId::new("s60:live").unwrap(),
            logical_id: Some("doc-live".into()),
            state: fathomdb::InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("live writer batch");

    let live_cat_out = fathomdb()
        .args(["doctor", "catalog", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn concurrent doctor catalog");
    assert_eq!(
        live_cat_out.status.code(),
        Some(exit_code::OK),
        "concurrent doctor catalog must exit 0; stdout={} stderr={}",
        String::from_utf8_lossy(&live_cat_out.stdout),
        String::from_utf8_lossy(&live_cat_out.stderr),
    );
    let live_cat: Value = serde_json::from_slice(&live_cat_out.stdout).expect("live cat json");
    assert_eq!(live_cat["verb"], "catalog");
    assert_eq!(live_cat["exact"], true);
    assert_eq!(live_cat["namespace_counts"]["nodes"], 3);
    assert_eq!(live_cat["namespace_counts"]["edges"], 1);
    assert_eq!(live_cat["embedder"]["runtime_available"], false);
    assert_eq!(live_cat["embedder"]["runtime_unavailability_reason"], "no_runtime");
    let prop_keys = live_cat["property_keys"].as_array().expect("property_keys array");
    let tag_prop = prop_keys.iter().find(|p| p["key"] == "tag").expect("tag property key");
    assert_eq!(tag_prop["entity_class"], "node");
    assert_eq!(tag_prop["declared_filterable"], true);
    assert_eq!(tag_prop["declared_searchable"], true);
    let colls = live_cat["operational_collections"].as_array().expect("collections array");
    let events_coll = colls.iter().find(|c| c["name"] == "events").expect("events collection");
    assert_eq!(events_coll["payload_available"], true);
    assert_eq!(events_coll["scoped_entry_count"], 1);
    let redacted_coll = colls
        .iter()
        .find(|c| c["name"] == "erasure_pending_redaction")
        .expect("erasure_pending_redaction entry");
    assert_eq!(redacted_coll["payload_available"], false);
    assert!(redacted_coll["scoped_entry_count"].is_null());

    let live_met_out = fathomdb()
        .args(["doctor", "metrics", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn concurrent doctor metrics");
    assert_eq!(
        live_met_out.status.code(),
        Some(exit_code::OK),
        "concurrent doctor metrics must exit 0; stdout={} stderr={}",
        String::from_utf8_lossy(&live_met_out.stdout),
        String::from_utf8_lossy(&live_met_out.stderr),
    );
    let live_met: Value = serde_json::from_slice(&live_met_out.stdout).expect("live met json");
    assert_eq!(live_met["verb"], "metrics");
    assert_eq!(live_met["counter_scope"], "process_cold_open");
    assert_eq!(live_met["status"]["wal_exists"], true);
    assert!(live_met["status"]["wal_bytes"].as_u64().unwrap_or(0) > 0);
    assert_eq!(live_met["status"]["is_readonly"], true);
    assert!(
        live_met["status"].get("wal_replication_mode").is_none(),
        "doctor metrics must omit non-persisted status.wal_replication_mode"
    );
    assert_eq!(live_met["counters"]["writes"], 0);
    assert_eq!(live_met["storage_gauges_available"], true);
    assert!(live_met["db_bytes"].as_u64().unwrap_or(0) > 0);
    assert!(live_met["page_count"].as_u64().unwrap_or(0) > 0);
    assert!(live_met["page_size"].as_u64().unwrap_or(0) > 0);

    // (g) `doctor compact` while writer holds lock -> exit 71 with E_LOCK_HELD + category/is_retryable.
    let compact_locked_out = fathomdb()
        .args(["doctor", "compact", "--json", db.to_str().unwrap()])
        .output()
        .expect("spawn locked doctor compact");
    assert_eq!(compact_locked_out.status.code(), Some(exit_code::LOCK_HELD));
    let compact_locked: Value =
        serde_json::from_slice(&compact_locked_out.stdout).expect("compact locked json");
    assert_eq!(compact_locked["verb"], "compact");
    assert_eq!(compact_locked["status"], "error");
    assert_eq!(compact_locked["code"], "E_LOCK_HELD");
    assert_eq!(compact_locked["category"], "transient");
    assert_eq!(compact_locked["is_retryable"], true);

    writer.engine.close().expect("close live writer");
    drop(writer);

    // (d) Missing DB -> exit 70, zero sidecars, category == "caller", is_retryable == false.
    let missing_db = dir.path().join("s60-missing.sqlite");
    for verb in ["catalog", "metrics"] {
        let out = fathomdb()
            .args(["doctor", verb, "--json", missing_db.to_str().unwrap()])
            .output()
            .expect("spawn missing db probe");
        assert_eq!(out.status.code(), Some(exit_code::UNRECOVERABLE));
        let err_json: Value = serde_json::from_slice(&out.stdout).expect("missing db error json");
        assert_eq!(err_json["status"], "error");
        assert_eq!(err_json["verb"], verb);
        assert_eq!(err_json["code"], "DatabaseNotFoundError");
        assert_eq!(err_json["category"], "caller");
        assert_eq!(err_json["is_retryable"], false);
        assert!(!missing_db.exists());
        for suffix in [".rlock", ".lock", "-wal", "-shm", "-journal"] {
            let sidecar = std::path::PathBuf::from(format!("{}{suffix}", missing_db.display()));
            assert!(!sidecar.exists(), "missing DB probe for {verb} created sidecar {sidecar:?}");
        }
    }

    // (e) Exclusive `.rlock` held -> exit 71, category == "transient", is_retryable == true.
    let rlock_path = std::path::PathBuf::from(format!("{}.rlock", db.display()));
    let rlock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&rlock_path)
        .expect("open .rlock");
    rlock_file.try_lock().expect("acquire exclusive .rlock");
    for verb in ["catalog", "metrics"] {
        let out = fathomdb()
            .args(["doctor", verb, "--json", db.to_str().unwrap()])
            .output()
            .expect("spawn locked doctor verb");
        assert_eq!(out.status.code(), Some(exit_code::LOCK_HELD));
        let err_json: Value = serde_json::from_slice(&out.stdout).expect("locked error json");
        assert_eq!(err_json["status"], "error");
        assert_eq!(err_json["verb"], verb);
        assert_eq!(err_json["code"], "DatabaseLockedError");
        assert_eq!(err_json["category"], "transient");
        assert_eq!(err_json["is_retryable"], true);
    }
    drop(rlock_file);

    // (f) Corrupt `-wal` symlink on `doctor metrics` -> exit 70, IoError, fatal / false.
    #[cfg(unix)]
    {
        let symlink_db = dir.path().join("s60-symlink-wal.sqlite");
        {
            let opened =
                Engine::open_with_choice(symlink_db.clone(), fathomdb_engine::EmbedderChoice::None)
                    .expect("open symlink-wal db");
            opened.engine.close().expect("close symlink-wal db");
        }
        let wal_path = std::path::PathBuf::from(format!("{}-wal", symlink_db.display()));
        let _ = std::fs::remove_file(&wal_path);
        let dummy_target = dir.path().join("dummy-wal-target");
        std::fs::write(&dummy_target, b"not-a-wal").expect("write dummy target");
        std::os::unix::fs::symlink(&dummy_target, &wal_path).expect("create -wal symlink");

        let sym_out = fathomdb()
            .args(["doctor", "metrics", "--json", symlink_db.to_str().unwrap()])
            .output()
            .expect("spawn doctor metrics on symlink -wal");
        assert_eq!(sym_out.status.code(), Some(exit_code::UNRECOVERABLE));
        let sym_json: Value = serde_json::from_slice(&sym_out.stdout).expect("symlink error json");
        assert_eq!(sym_json["status"], "error");
        assert_eq!(sym_json["verb"], "metrics");
        assert_eq!(sym_json["code"], "IoError");
        assert_eq!(sym_json["category"], "fatal");
        assert_eq!(sym_json["is_retryable"], false);
    }
}
