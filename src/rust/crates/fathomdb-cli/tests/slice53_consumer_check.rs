//! Slice 53 Part B — Real downstream consumer check for `fathomdb-cli`.
//!
//! Exercises the compiled `fathomdb` binary against real on-disk SQLite stores
//! (zero mocks; zero `default-embedder` added to `fathomdb-cli` dev-dependencies):
//! 1. `doctor platform --json` `default_embedder_compiled` matches build feature.
//! 2. `doctor` read-only verbs (`check-integrity`, `data-plane-integrity`,
//!    `dump-row-counts`, `dump-profile`) validate a real `0.8.39` store (`F3`
//!    typed properties, `> 50`-neighbor hub) with zero DB/WAL/SHM/lock mutation.
//! 3. Dedicated `#[cfg(feature = "default-embedder")] #[ignore]` test requires
//!    `FATHOMDB_S53_SEED_BIN` (never silently falling back) to seed a real
//!    CPU-paced 384-dim BGE store and verify `dump-profile` + `verify-embedder`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fathomdb::{Engine, InitialState, PreparedWrite, PropertyValue, SourceId};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn fathomdb_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fathomdb"))
}

fn sha256_file_if_present(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    Some(digest.iter().map(|b| format!("{b:02x}")).collect())
}

fn snapshot_db_digests(db_path: &Path) -> BTreeMap<String, Option<String>> {
    let mut out = BTreeMap::new();
    out.insert("db".to_string(), sha256_file_if_present(db_path));
    for suffix in ["-wal", "-shm", ".lock"] {
        let mut os = db_path.as_os_str().to_os_string();
        os.push(suffix);
        out.insert(suffix.to_string(), sha256_file_if_present(&PathBuf::from(os)));
    }
    out
}

fn seed_0839_store(db_path: &Path) {
    let opened = Engine::open(db_path.to_path_buf()).expect("open cli consumer store");
    let source = SourceId::new("slice53:cli").expect("source id");
    let mut writes = Vec::with_capacity(61);
    writes.push(PreparedWrite::Node {
        kind: "hub".to_string(),
        body: "central architecture hub node for slice 53 downstream consumer verification"
            .to_string(),
        source_id: source.clone(),
        logical_id: Some("hub-root".to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(BTreeMap::from([
            ("tier".to_string(), PropertyValue::String("gold".to_string())),
            ("priority".to_string(), PropertyValue::Int(1)),
        ])),
    });
    for i in 0..60 {
        let tier = if i % 3 == 0 {
            "gold"
        } else if i % 3 == 1 {
            "silver"
        } else {
            "bronze"
        };
        writes.push(PreparedWrite::Node {
            kind: "doc".to_string(),
            body: format!(
                "downstream consumer document {i} discussing SQLite WAL isolation and vector pacing"
            ),
            source_id: source.clone(),
            logical_id: Some(format!("doc-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("tier".to_string(), PropertyValue::String(tier.to_string())),
                ("rank".to_string(), PropertyValue::Int(i as i64)),
            ])),
        });
    }
    opened.engine.write(&writes).expect("write nodes");
    let edge_writes: Vec<PreparedWrite> = (0..60)
        .map(|i| PreparedWrite::Edge {
            kind: "references".to_string(),
            from: "hub-root".to_string(),
            to: format!("doc-{i}"),
            source_id: source.clone(),
            logical_id: Some(format!("hub-edge-{i}")),
            body: None,
            confidence: Some(0.9),
            t_valid: None,
            t_invalid: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: Some(BTreeMap::from([("slot".to_string(), PropertyValue::Int(i as i64))])),
        })
        .collect();
    opened.engine.write(&edge_writes).expect("write edges");
    opened.engine.close().expect("close store");
}

fn run_doctor_json(args: &[&str]) -> Value {
    let output = fathomdb_bin()
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("failed to spawn fathomdb {args:?}: {e}"));
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "fathomdb {args:?} failed with {:?}\nstdout={stdout}\nstderr={stderr}",
        output.status
    );
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("expected single JSON object for {args:?}: {e}\n{stdout}"))
}

fn verify_doctor_suite_on_store(db_path: &Path, expect_bge_profile: bool) {
    let db_arg = db_path.to_str().expect("utf-8 db path");

    // Discharge post-seed FTS sanitation certificate before read-only doctor checks
    // (mirrors slice50_backup_restore_rebuild.rs:381-397).
    let complete_out = fathomdb_bin()
        .args(["recover", "--accept-data-loss", "--complete-erasures", "--json", db_arg])
        .output()
        .expect("spawn recover --complete-erasures");
    assert_eq!(
        complete_out.status.code(),
        Some(64),
        "recover --complete-erasures expected exit 64: stdout={} stderr={}",
        String::from_utf8_lossy(&complete_out.stdout),
        String::from_utf8_lossy(&complete_out.stderr)
    );

    let integrity = run_doctor_json(&["doctor", "check-integrity", "--full", "--json", db_arg]);
    assert_eq!(integrity["verb"], "check-integrity");
    assert_eq!(integrity["physical"]["status"], "clean", "physical not clean: {integrity}");
    assert_eq!(integrity["logical"]["status"], "clean", "logical not clean: {integrity}");
    assert_eq!(integrity["semantic"]["status"], "clean", "semantic not clean: {integrity}");

    // Snapshot DB/WAL/SHM/lock right before `data-plane-integrity` (immutable zero-mutation inspect).
    let before_dpi = snapshot_db_digests(db_path);
    assert!(before_dpi["db"].is_some(), "seeded sqlite file must exist");

    let dpi = run_doctor_json(&["doctor", "data-plane-integrity", "--json", db_arg]);
    assert_eq!(dpi["status"], "clean", "expected clean data-plane-integrity: {dpi}");

    let after_dpi = snapshot_db_digests(db_path);
    assert_eq!(before_dpi, after_dpi, "data-plane-integrity must not mutate DB/WAL/SHM/lock files");

    let counts = run_doctor_json(&["doctor", "dump-row-counts", "--json", db_arg]);
    assert_eq!(counts["verb"], "dump-row-counts");
    let count_map: BTreeMap<String, u64> = counts["counts"]
        .as_array()
        .expect("counts array")
        .iter()
        .map(|row| {
            (
                row["name"].as_str().expect("table name").to_string(),
                row["rows"].as_u64().expect("row count"),
            )
        })
        .collect();
    assert_eq!(count_map.get("canonical_nodes").copied(), Some(61));
    assert_eq!(count_map.get("canonical_edges").copied(), Some(60));

    // After first WAL-mode `open_readonly`, subsequent read-only doctor verbs must leave
    // DB, `.lock`, `-wal` (0 bytes), and `-shm` SHA-256 byte-identical.
    let after_first_ro = snapshot_db_digests(db_path);
    assert_eq!(before_dpi["db"], after_first_ro["db"], "dump-row-counts must not mutate DB bytes");
    assert_eq!(
        before_dpi[".lock"], after_first_ro[".lock"],
        "dump-row-counts must not mutate .lock bytes"
    );
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    if let Ok(meta) = fs::metadata(PathBuf::from(&wal_os)) {
        assert_eq!(meta.len(), 0, "read-only doctor verb must write zero WAL bytes");
    }

    let profile = run_doctor_json(&["doctor", "dump-profile", "--json", db_arg]);
    assert_eq!(profile["verb"], "dump-profile");
    if expect_bge_profile {
        let identity = profile["embedder_identity"]
            .as_str()
            .expect("real BGE store must record embedder_identity");
        let dimension = profile["embedder_dimension"]
            .as_u64()
            .expect("real BGE store must record embedder_dimension");
        assert_eq!(dimension, 384, "BGE-small-en-v1.5 dimension must be 384: {profile}");
        let kinds = profile["vectorized_kinds"].as_array().expect("vectorized_kinds array");
        assert!(
            kinds.iter().any(|k| k == "doc") && kinds.iter().any(|k| k == "hub"),
            "expected vectorized_kinds to include doc and hub: {profile}"
        );
        let dim_str = dimension.to_string();
        let verified = run_doctor_json(&[
            "doctor",
            "verify-embedder",
            "--identity",
            identity,
            "--dimension",
            &dim_str,
            "--json",
            db_arg,
        ]);
        assert_eq!(verified["verb"], "verify-embedder");
        assert_eq!(verified["status"], "match", "verify-embedder must match: {verified}");
        assert_eq!(verified["stored_identity"], identity);
        assert_eq!(verified["stored_dimension"], dimension);
    }

    let after_ro = snapshot_db_digests(db_path);
    assert_eq!(
        after_first_ro, after_ro,
        "subsequent read-only doctor verbs must not mutate DB/WAL/SHM/lock digests"
    );
}

#[test]
fn s53_cli_doctor_platform_reports_default_embedder_compiled() {
    let root = tempfile::tempdir().expect("tempdir");
    let output = fathomdb_bin()
        .args(["doctor", "platform", "--json"])
        .current_dir(root.path())
        .env("HOME", root.path())
        .env("XDG_CACHE_HOME", root.path())
        .output()
        .expect("spawn doctor platform");
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
    assert!(
        output.status.success(),
        "doctor platform failed: {:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let payload: Value = serde_json::from_str(stdout.trim()).expect("single JSON object");
    assert_eq!(payload["schema_version"], "fathomdb.doctor.platform.v1");
    assert_eq!(
        payload["default_embedder_compiled"],
        Value::Bool(cfg!(feature = "default-embedder")),
        "default_embedder_compiled must reflect compile feature: {payload}"
    );
}

#[test]
fn s53_cli_doctor_verbs_verify_0839_store_with_zero_mutation() {
    // Fail loudly if caller configured FATHOMDB_S53_SEED_BIN to a missing path
    // instead of silently falling back.
    if let Ok(bin) = std::env::var("FATHOMDB_S53_SEED_BIN") {
        assert!(
            Path::new(&bin).is_file(),
            "FATHOMDB_S53_SEED_BIN is set to non-existent file: {bin}"
        );
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("s53_cli_consumer.sqlite");
    seed_0839_store(&db_path);
    verify_doctor_suite_on_store(&db_path, false);
}

#[cfg(feature = "default-embedder")]
#[test]
#[ignore = "requires FATHOMDB_S53_SEED_BIN pointing to built slice53_cpu_pacing_qual binary"]
fn s53_cli_doctor_verify_embedder_on_paced_bge_store() {
    let bin = std::env::var("FATHOMDB_S53_SEED_BIN").expect(
        "FATHOMDB_S53_SEED_BIN must be set to the built slice53_cpu_pacing_qual binary; refusing silent skip",
    );
    assert!(
        Path::new(&bin).is_file(),
        "FATHOMDB_S53_SEED_BIN does not point to an existing file: {bin}"
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("s53_cli_bge_consumer.sqlite");
    let db_arg = db_path.to_str().expect("utf-8 db path");

    let seed_out = Command::new(&bin)
        .args(["seed_cli_consumer", db_arg])
        .env("FATHOMDB_EMBED_DEVICE", "cpu")
        .env("CUDA_VISIBLE_DEVICES", "")
        .env("FATHOMDB_CPU_PACING", "1")
        .env("FATHOMDB_PROJECTION_MAX_BATCH", "8")
        .env("FATHOMDB_PROJECTION_TOKEN_BUDGET", "256")
        .env("FATHOMDB_PROJECTION_MAX_ACTIVE", "1")
        .env("FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG", "4")
        .output()
        .unwrap_or_else(|e| panic!("failed to run FATHOMDB_S53_SEED_BIN {bin}: {e}"));
    assert!(
        seed_out.status.success(),
        "seed_cli_consumer failed: {:?}\nstdout={}\nstderr={}",
        seed_out.status,
        String::from_utf8_lossy(&seed_out.stdout),
        String::from_utf8_lossy(&seed_out.stderr)
    );

    verify_doctor_suite_on_store(&db_path, true);
}
