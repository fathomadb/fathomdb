//! Slice 50 (0.8.40) — real-DB `fathomdb-cli` parity tests for:
//! 1. `doctor status` & `doctor dump-profile` `vector_retention` (`all_revisions` vs `active_only`)
//!    plus post-`migrate` `golden-0.8.39-schema41.sqlite` -> Schema 42 reporting `all_revisions`.
//! 2. `doctor compact` on a churned `ActiveOnly` store proving `vector_chunks_compacted > 0`
//!    and reclaimed pages.
//! 3. `doctor check-integrity --full` catching out-of-band provenance tamper
//!    (`E_CORRUPT_PROVENANCE_INTEGRITY`) and tampered `_fathomdb_vector_chunks.active_head_count`
//!    (`E_CORRUPT_VECTOR_PROJECTION`).
//! 4. `doctor data-plane-integrity --check dependency_chain` catching
//!    `dependency_derived_owner_missing`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use fathomdb_cli::exit_code;
use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    ArtifactRevisionId, CanonicalHash, Engine as RawEngine, EngineConfig, InitialState,
    PreparedWrite, ProvenancedEdgeV1, ProvenancedNodeV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, TestEmbedderChoice, VectorRetentionMode, WriteProvenanceV1,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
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
    // CARGO_MANIFEST_DIR is `<root>/src/rust/crates/fathomdb-cli`.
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

#[derive(Clone, Debug)]
struct DeterministicEmbedder {
    dim: u32,
}

impl DeterministicEmbedder {
    fn new(dim: u32) -> Self {
        Self { dim }
    }
}

impl Embedder for DeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s50-cli-deterministic", "rev-1", self.dim)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut out = vec![0.0_f32; self.dim as usize];
        let mut h: u64 = 0xcbf29ce484222325;
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        for (i, slot) in out.iter_mut().enumerate() {
            h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
            h = h.wrapping_mul(0x100000001b3);
            let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
            *slot = (unit * 2.0) - 1.0;
        }
        let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut out {
                *v /= norm;
            }
        }
        Ok(out)
    }
}

fn open_embedded_store(
    path: &std::path::Path,
    retention: VectorRetentionMode,
    dim: u32,
) -> RawEngine {
    let cfg = EngineConfig::default().with_vector_retention(retention);
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder::new(dim));
    RawEngine::open_with_test_choice_and_config_for_test(path, TestEmbedderChoice::Caller(emb), cfg)
        .expect("open store with deterministic embedder")
        .engine
}

fn note_write(logical_id: &str, body: &str, source: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "note".into(),
        body: body.into(),
        source_id: SourceId::new(source).unwrap(),
        logical_id: Some(logical_id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

#[test]
fn doctor_status_and_dump_profile_report_vector_retention_including_migrated_v41() {
    let dir = TempDir::new().unwrap();

    // 1. Default AllRevisions store.
    let all_rev_db = dir.path().join("all_rev.sqlite");
    {
        let engine = open_embedded_store(&all_rev_db, VectorRetentionMode::AllRevisions, 16);
        engine.close().unwrap();
    }
    let st_all = run_cli_json(&["doctor", "status", "--json", all_rev_db.to_str().unwrap()], 0);
    assert_eq!(st_all["verb"], "status");
    assert_eq!(st_all["vector_retention"], "all_revisions");
    let dp_all =
        run_cli_json(&["doctor", "dump-profile", "--json", all_rev_db.to_str().unwrap()], 0);
    assert_eq!(dp_all["verb"], "dump-profile");
    assert_eq!(dp_all["vector_retention"], "all_revisions");

    // 2. ActiveOnly store.
    let active_only_db = dir.path().join("active_only.sqlite");
    {
        let engine = open_embedded_store(&active_only_db, VectorRetentionMode::ActiveOnly, 16);
        engine.close().unwrap();
    }
    let st_ao = run_cli_json(&["doctor", "status", "--json", active_only_db.to_str().unwrap()], 0);
    assert_eq!(st_ao["verb"], "status");
    assert_eq!(st_ao["vector_retention"], "active_only");
    let dp_ao =
        run_cli_json(&["doctor", "dump-profile", "--json", active_only_db.to_str().unwrap()], 0);
    assert_eq!(dp_ao["verb"], "dump-profile");
    assert_eq!(dp_ao["vector_retention"], "active_only");

    // 3. Migrated golden-0.8.39-schema41.sqlite -> Schema 42 reports vector_retention == "all_revisions".
    let golden = repo_root().join("dev/fixtures/golden-0.8.39-schema41.sqlite");
    assert!(golden.is_file(), "missing golden fixture at {}", golden.display());
    let migrated_db = dir.path().join("migrated-v41.sqlite");
    let backup_dir = dir.path().join("backups");
    fs::copy(&golden, &migrated_db).unwrap();

    let mig = run_cli_json(
        &[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            migrated_db.to_str().unwrap(),
        ],
        0,
    );
    assert_eq!(mig["status"], "ok");
    assert_eq!(mig["to_version"], 42);

    let st_mig = run_cli_json(&["doctor", "status", "--json", migrated_db.to_str().unwrap()], 0);
    assert_eq!(st_mig["vector_retention"], "all_revisions");
    let dp_mig =
        run_cli_json(&["doctor", "dump-profile", "--json", migrated_db.to_str().unwrap()], 0);
    assert_eq!(dp_mig["vector_retention"], "all_revisions");
}

#[test]
fn doctor_compact_reports_vector_chunks_compacted_and_reclaims_pages_on_active_only_churn() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("active_only_churn.sqlite");
    {
        let engine = open_embedded_store(&db, VectorRetentionMode::ActiveOnly, 384);
        engine.configure_vector_kind_for_test("note").unwrap();
        engine.close().unwrap();
    }
    // Use chunk_rows = 8 so 80 notes span 10 packed chunks; superseding 75% of each chunk
    // guarantees sparse chunks (>= 25% dead) and frees SQLite pages during compact.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 8 WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }
    {
        let engine = open_embedded_store(&db, VectorRetentionMode::ActiveOnly, 384);
        let batch_v1: Vec<PreparedWrite> = (0..80)
            .map(|i| {
                note_write(
                    &format!("doc:{i}"),
                    &format!("initial version {i} payload alpha"),
                    "src:v1",
                )
            })
            .collect();
        engine.write(&batch_v1).unwrap();
        engine.drain(30_000).unwrap();

        // Supersede slots 1..8 of each 8-slot chunk (87.5% dead) twice so ActiveOnly retires
        // prior slots and creates compactable vector chunks + freelist pages.
        let batch_v2: Vec<PreparedWrite> = (0..80)
            .filter(|i| i % 8 != 0)
            .map(|i| {
                note_write(
                    &format!("doc:{i}"),
                    &format!("second version {i} payload beta"),
                    "src:v2",
                )
            })
            .collect();
        engine.write(&batch_v2).unwrap();
        engine.drain(30_000).unwrap();

        let batch_v3: Vec<PreparedWrite> = (0..80)
            .filter(|i| i % 8 != 0)
            .map(|i| {
                note_write(
                    &format!("doc:{i}"),
                    &format!("third version {i} payload gamma"),
                    "src:v3",
                )
            })
            .collect();
        engine.write(&batch_v3).unwrap();
        engine.drain(30_000).unwrap();

        engine.close().unwrap();
    }

    let compact = run_cli_json(
        &["doctor", "compact", "--max-pages", "4096", "--json", db.to_str().unwrap()],
        0,
    );
    assert_eq!(compact["verb"], "compact");
    assert_eq!(compact["status"], "ok");
    let chunks_compacted = compact["vector_chunks_compacted"]
        .as_u64()
        .expect("doctor compact must emit integer vector_chunks_compacted");
    assert!(
        chunks_compacted > 0,
        "expected vector_chunks_compacted > 0 on churned ActiveOnly store, got {compact}"
    );
    let pages_reclaimed = compact["pages_reclaimed"].as_u64().unwrap_or(0);
    assert!(
        pages_reclaimed > 0,
        "expected pages_reclaimed > 0 on churned ActiveOnly store, got {compact}"
    );

    // Second immediate compact should find 0 chunks remaining to compact.
    let second = run_cli_json(
        &["doctor", "compact", "--max-pages", "4096", "--json", db.to_str().unwrap()],
        0,
    );
    assert_eq!(second["vector_chunks_compacted"], 0);
}

#[test]
fn doctor_check_integrity_full_and_dpi_catch_0840_provenance_and_active_head_count_tamper() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("tamper.sqlite");

    // 1. Build a clean provenanced store with a derived edge and an embedded vector chunk.
    let source_body = "canonical provenance source body for cli tamper test";
    let digest_hex: String =
        Sha256::digest(source_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("sv-cli").unwrap(),
            SourceRevisionId::new("sr-cli").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest_hex.clone()).unwrap(),
        )
    };
    {
        let engine = open_embedded_store(&db, VectorRetentionMode::ActiveOnly, 16);
        engine.configure_vector_kind_for_test("document").unwrap();
        engine
            .write(&[
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    logical_id: Some("src-doc".into()),
                    kind: "document".into(),
                    body: source_body.into(),
                    source_id: SourceId::new("src:cli-tamper").unwrap(),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("sr-cli").unwrap(),
                        SourceVersionId::new("sv-cli").unwrap(),
                    ),
                    properties: None,
                }),
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    logical_id: Some("derived-claim".into()),
                    kind: "claim".into(),
                    body: "derived claim body".into(),
                    source_id: SourceId::new("src:cli-tamper").unwrap(),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    provenance: derived("dr-claim-1"),
                    properties: None,
                }),
                PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                    logical_id: Some("derived-edge".into()),
                    kind: "supports".into(),
                    from: "src-doc".into(),
                    to: "derived-claim".into(),
                    source_id: SourceId::new("src:cli-tamper").unwrap(),
                    body: None,
                    t_valid: None,
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    provenance: derived("dr-edge-1"),
                    properties: None,
                }),
            ])
            .unwrap();
        engine.drain(30_000).unwrap();
        engine.close().unwrap();
    }
    run_cli_json(
        &["recover", "--accept-data-loss", "--complete-erasures", "--json", db.to_str().unwrap()],
        exit_code::RECOVERY_ACCEPTED_LOSS,
    );

    // Baseline: both check-integrity --full and data-plane-integrity --check dependency_chain are clean.
    let clean_ci =
        run_cli_json(&["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()], 0);
    assert_eq!(clean_ci["semantic"]["status"], "clean");
    let clean_dpi = run_cli_json(
        &[
            "doctor",
            "data-plane-integrity",
            "--check",
            "dependency_chain",
            "--json",
            db.to_str().unwrap(),
        ],
        0,
    );
    assert_eq!(clean_dpi["status"], "clean");

    // 2. Out-of-band provenance tamper: delete the provenanced canonical edge without clearing its
    //    source link / artifact revision -> catches both E_CORRUPT_PROVENANCE_INTEGRITY and
    //    dependency_derived_owner_missing!
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let deleted = conn
            .execute("DELETE FROM canonical_edges WHERE logical_id = 'derived-edge'", [])
            .unwrap();
        assert_eq!(deleted, 1);
    }

    let dpi_tampered = run_cli_json(
        &[
            "doctor",
            "data-plane-integrity",
            "--check",
            "dependency_chain",
            "--json",
            db.to_str().unwrap(),
        ],
        exit_code::DOCTOR_FOUND_ISSUES,
    );
    assert_eq!(dpi_tampered["status"], "findings");
    let dpi_findings = dpi_tampered["report"]["findings"].as_array().unwrap();
    assert!(
        dpi_findings.iter().any(|f| f["code"] == "dependency_derived_owner_missing"),
        "expected dependency_derived_owner_missing in {dpi_tampered}"
    );

    let ci_prov = run_cli_json(
        &["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()],
        exit_code::DOCTOR_FOUND_ISSUES,
    );
    let sem_findings = ci_prov["semantic"]["findings"].as_array().unwrap();
    assert!(
        sem_findings.iter().any(|f| f["code"] == "E_CORRUPT_PROVENANCE_INTEGRITY"),
        "expected E_CORRUPT_PROVENANCE_INTEGRITY in {ci_prov}"
    );

    // 3. Out-of-band tamper on _fathomdb_vector_chunks.active_head_count -> catches E_CORRUPT_VECTOR_PROJECTION.
    let vec_db = dir.path().join("vec_tamper.sqlite");
    {
        let engine = open_embedded_store(&vec_db, VectorRetentionMode::ActiveOnly, 16);
        engine.configure_vector_kind_for_test("note").unwrap();
        engine.write(&[note_write("v-doc", "embedded vector body", "src:vec")]).unwrap();
        engine.drain(30_000).unwrap();
        engine.close().unwrap();
    }
    run_cli_json(
        &[
            "recover",
            "--accept-data-loss",
            "--complete-erasures",
            "--json",
            vec_db.to_str().unwrap(),
        ],
        exit_code::RECOVERY_ACCEPTED_LOSS,
    );
    {
        let conn = rusqlite::Connection::open(&vec_db).unwrap();
        let updated = conn
            .execute(
                "UPDATE _fathomdb_vector_chunks SET active_head_count = active_head_count + 7",
                [],
            )
            .unwrap();
        assert!(updated >= 1, "expected at least one vector chunk to tamper");
    }

    let ci_vec = run_cli_json(
        &["doctor", "check-integrity", "--full", "--json", vec_db.to_str().unwrap()],
        exit_code::DOCTOR_FOUND_ISSUES,
    );
    let vec_findings = ci_vec["semantic"]["findings"].as_array().unwrap();
    assert!(
        vec_findings.iter().any(|f| f["code"] == "E_CORRUPT_VECTOR_PROJECTION"),
        "expected E_CORRUPT_VECTOR_PROJECTION in {ci_vec}"
    );
}
