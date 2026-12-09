//! Slice 55 CLI contract for the separate operator integrity verb.

use std::process::Command;

use fathomdb::{Engine, IntegrityReport};
use fathomdb_cli::exit_code;
use serde_json::Value;
use tempfile::TempDir;

#[test]
fn slice55_existing_operator_contracts_are_unchanged() {
    let _legacy: Option<IntegrityReport> = None;
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("legacy.sqlite");
    Engine::open(&db).unwrap().engine.close().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args(["doctor", "check-integrity", "--json", db.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success());
}

#[test]
fn slice55_data_plane_integrity_cli() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("integrity.sqlite");
    Engine::open(&db).unwrap().engine.close().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args(["doctor", "data-plane-integrity", "--json", db.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(exit_code::OK));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["schemaVersion"], "fathomdb.doctor.data-plane-integrity.v1");
    assert_eq!(value["status"], "clean");
}

#[test]
fn slice55_data_plane_integrity_cli_indexes_invalid_checks() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("invalid-check.sqlite");
    Engine::open(&db).unwrap().engine.close().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args([
            "doctor",
            "data-plane-integrity",
            "--json",
            "--check",
            "dependency_chain",
            "--check",
            "not_a_check",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(exit_code::UNRECOVERABLE));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["reason"], "integrity_check_invalid");
    assert_eq!(value["fieldPath"], "/checks/1");
}

#[test]
fn slice55_data_plane_integrity_unbounded_defaults_max_findings_to_10000() {
    use fathomdb::{PreparedWrite, SourceId, WriteOptions};

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("many-findings.sqlite");
    let opened = Engine::open(&db).unwrap();
    let edges: Vec<PreparedWrite> = (0..105)
        .map(|i| PreparedWrite::Edge {
            kind: "mentions".into(),
            from: format!("missing-from-{i}"),
            to: format!("missing-to-{i}"),
            source_id: SourceId::new("cli-unbounded-default").unwrap(),
            logical_id: Some(format!("dangling-edge-{i}")),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        })
        .collect();
    opened.engine.write_with_options(&edges, &WriteOptions::bulk_non_strict()).unwrap();
    opened.engine.close().unwrap();

    // Without --max-findings, --unbounded defaults to 10,000 so all 210 endpoint
    // findings (2 missing endpoints per dangling edge) are returned without truncation.
    let output = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args([
            "doctor",
            "data-plane-integrity",
            "--unbounded",
            "--check",
            "edge_endpoint_integrity",
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(exit_code::DOCTOR_FOUND_ISSUES));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["status"], "findings");
    assert_eq!(value["report"]["complete"], true);
    assert!(
        value["report"]["findingsTruncated"].is_null()
            || value["report"]["findingsTruncated"] == false
    );
    let findings = value["report"]["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 210, "expected all 210 findings without 100-finding cap");

    // Explicit --max-findings still overrides the --unbounded default and truncates cleanly.
    let capped = Command::new(env!("CARGO_BIN_EXE_fathomdb"))
        .args([
            "doctor",
            "data-plane-integrity",
            "--unbounded",
            "--check",
            "edge_endpoint_integrity",
            "--max-findings",
            "50",
            "--json",
            db.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(capped.status.code(), Some(exit_code::DOCTOR_FOUND_ISSUES));
    let capped_val: Value = serde_json::from_slice(&capped.stdout).unwrap();
    assert_eq!(capped_val["status"], "findings");
    assert_eq!(capped_val["report"]["complete"], false);
    assert_eq!(capped_val["report"]["findingsTruncated"], true);
    assert_eq!(capped_val["report"]["findings"].as_array().unwrap().len(), 50);
}
