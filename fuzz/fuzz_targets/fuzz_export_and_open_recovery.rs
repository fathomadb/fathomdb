#![no_main]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use arbitrary::Unstructured;
use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    decode_logical_export_v1, inspect_data_plane_integrity, restore_logical_archive_v1,
    verify_ustar_archive_bytes, DataPlaneIntegrityRequestV1, EmbedderChoice, Engine, EngineConfig,
    InitialState, PreparedWrite, ProjectionFts, ProjectionRole, ProjectionSpec, ProjectionVector,
    PropertyEntityClass, SourceId, TestEmbedderChoice, VectorRetentionMode,
    LOGICAL_EXPORT_FORMAT_V1,
};
use libfuzzer_sys::fuzz_target;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct TinyFuzzEmbedder;

impl Embedder for TinyFuzzEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("fuzz-tiny-emb", "v1", 4)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut h = 0x811c_9dc5_u32;
        for b in text.as_bytes() {
            h ^= u32::from(*b);
            h = h.wrapping_mul(0x0100_0193);
        }
        let mut v = [
            ((h & 0xff) as f32) + 1.0,
            (((h >> 8) & 0xff) as f32) + 1.0,
            (((h >> 16) & 0xff) as f32) + 1.0,
            (((h >> 24) & 0xff) as f32) + 1.0,
        ];
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        for x in &mut v {
            *x /= norm;
        }
        Ok(v.to_vec())
    }
}

struct RecoveryFixture {
    _dir: TempDir,
    template_bytes: Vec<u8>,
    active_only_template_bytes: Vec<u8>,
    restore_db_path: PathBuf,
    open_db_path: PathBuf,
}

fn fixture() -> &'static Mutex<RecoveryFixture> {
    static FIXTURE: OnceLock<Mutex<RecoveryFixture>> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_export_and_open_recovery");
        let template_path = dir.path().join("template_schema42.sqlite");
        let engine = Engine::open_with_choice(&template_path, EmbedderChoice::None)
            .expect("bootstrap template schema 42 db")
            .engine;
        engine.close().expect("close template engine");
        // Checkpoint to flush WAL cleanly into the main file so template_bytes is self-contained.
        {
            let conn = Connection::open(&template_path).expect("open template for checkpoint");
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        let template_bytes = fs::read(&template_path).expect("read template db bytes");

        // Second Schema 42 template seeded with an ActiveOnly embedder profile and 1 embedded
        // vector chunk so Mode 3 corruptions against `_fathomdb_embedder_profiles.vector_retention`
        // and `_fathomdb_vector_chunks.active_head_count` mutate real rows.
        let ao_path = dir.path().join("template_schema42_active_only.sqlite");
        let ao_cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        let ao_engine = Engine::open_with_test_choice_and_config_for_test(
            &ao_path,
            TestEmbedderChoice::Caller(Arc::new(TinyFuzzEmbedder)),
            ao_cfg,
        )
        .expect("bootstrap active_only schema 42 db")
        .engine;
        ao_engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "memory".to_string(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["note".to_string()]),
                    }),
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .expect("configure vector projection for active_only template");
        let src = SourceId::new("fuzz-ao-src").expect("valid source");
        ao_engine
            .write(&[PreparedWrite::Node {
                kind: "note".to_string(),
                body: "active only template seed body".to_string(),
                source_id: src,
                logical_id: Some("ao-n1".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .expect("seed active_only template write");
        ao_engine.drain(5_000).expect("drain active_only template");
        ao_engine.close().expect("close active_only template engine");
        {
            let conn =
                Connection::open(&ao_path).expect("open active_only template for checkpoint");
            let chunk_rows: i64 = conn
                .query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0))
                .expect("count _fathomdb_vector_chunks in active_only template");
            assert!(
                chunk_rows >= 1,
                "active_only template must have >= 1 _fathomdb_vector_chunks row"
            );
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        let active_only_template_bytes =
            fs::read(&ao_path).expect("read active_only template db bytes");

        let restore_db_path = dir.path().join("restore_target.sqlite");
        let open_db_path = dir.path().join("open_target.sqlite");
        Mutex::new(RecoveryFixture {
            _dir: dir,
            template_bytes,
            active_only_template_bytes,
            restore_db_path,
            open_db_path,
        })
    })
}

fn cleanup_sidecars(db_path: &Path) {
    let base = db_path.as_os_str().to_string_lossy();
    for suffix in ["", "-wal", "-shm", "-journal", ".lock", ".rlock"] {
        let p = PathBuf::from(format!("{base}{suffix}"));
        let _ = fs::remove_file(p);
    }
}

fn sha256_regular_file(path: &Path) -> Option<[u8; 32]> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(Sha256::digest(&bytes).into())
}

fn snapshot_hashes(db: &Path) -> [Option<[u8; 32]>; 3] {
    let base = db.as_os_str().to_string_lossy();
    [
        sha256_regular_file(db),
        sha256_regular_file(&PathBuf::from(format!("{base}-wal"))),
        sha256_regular_file(&PathBuf::from(format!("{base}-shm"))),
    ]
}

fn assert_ro_byte_identity(
    before: [Option<[u8; 32]>; 3],
    after: [Option<[u8; 32]>; 3],
    context: &str,
) {
    let empty_sha: [u8; 32] = Sha256::digest(b"").into();
    assert_eq!(after[0], before[0], "{context}: open_readonly mutated main DB bytes");
    if before[1].is_some() {
        assert_eq!(after[1], before[1], "{context}: open_readonly mutated pre-existing -wal bytes");
    } else if let Some(h) = after[1] {
        assert_eq!(h, empty_sha, "{context}: open_readonly wrote non-empty bytes to absent -wal");
    }
}

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    let raw: String = u.arbitrary().unwrap_or_default();
    raw.chars().take(max_len).collect()
}

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }

    let _ = verify_ustar_archive_bytes(data);

    let mut u = Unstructured::new(data);
    let mode = u.int_in_range(0..=3).unwrap_or(0);
    let guard = fixture().lock().unwrap_or_else(|p| p.into_inner());

    match mode {
        0 => {
            // Raw or truncated fathomdb.logical-export/v1 payload decode + restore attempt.
            let payload = &data[1..];
            if let Ok(archive) = decode_logical_export_v1(payload) {
                cleanup_sidecars(&guard.restore_db_path);
                if fs::write(&guard.restore_db_path, &guard.template_bytes).is_ok() {
                    if let Ok(mut conn) = Connection::open(&guard.restore_db_path) {
                        let _ = restore_logical_archive_v1(&mut conn, &archive);
                    }
                }
                cleanup_sidecars(&guard.restore_db_path);
            }
        }
        1 => {
            // Structured semi-valid LogicalExportV1 archive with Schema 42 (+ occasional mutated version)
            // and required `non_canonical_terminal_cursors` so decode & restore actively execute!
            let include_vectors = u.arbitrary().unwrap_or(false);
            let dim = u.int_in_range(1..=4).unwrap_or(4);
            let schema_version = if u.int_in_range(0..=7).unwrap_or(0) == 0 {
                u.int_in_range(37..=43u32).unwrap_or(fathomdb_schema::SCHEMA_VERSION)
            } else {
                fathomdb_schema::SCHEMA_VERSION
            };
            let archive_json = serde_json::json!({
                "format_version": LOGICAL_EXPORT_FORMAT_V1,
                "schema_version": schema_version,
                "include_audit": false,
                "include_vectors": include_vectors,
                "physical_erasure_policy": "autonomous",
                "dependency_generation": u.int_in_range(0..=10).unwrap_or(0),
                "authority": {
                    "canonical_nodes": [{
                        "write_cursor": u.int_in_range(1..=100).unwrap_or(1),
                        "kind": arb_str(&mut u, 24),
                        "body": arb_str(&mut u, 64),
                        "source_id": Some("src-1"),
                        "logical_id": if u.arbitrary().unwrap_or(true) { Some(arb_str(&mut u, 24)) } else { None },
                        "superseded_at": Option::<i64>::None,
                        "row_kind": match u.int_in_range(0..=3).unwrap_or(0) {
                            0 => "leaf".to_string(),
                            1 => "coverage".to_string(),
                            2 => "graph".to_string(),
                            _ => arb_str(&mut u, 16),
                        },
                        "importance": Option::<f64>::None,
                        "state": match u.int_in_range(0..=3).unwrap_or(0) {
                            0 => "active".to_string(),
                            1 => "pending".to_string(),
                            2 => "deleted".to_string(),
                            _ => arb_str(&mut u, 16),
                        },
                        "reason": Option::<String>::None,
                        "valid_from": if u.arbitrary().unwrap_or(false) { Some(u.arbitrary().unwrap_or(0)) } else { None },
                        "valid_until": if u.arbitrary().unwrap_or(false) { Some(u.arbitrary().unwrap_or(0)) } else { None },
                        "properties": if u.arbitrary().unwrap_or(false) { Some(arb_str(&mut u, 64)) } else { None },
                        "scope": if u.arbitrary().unwrap_or(true) { "".to_string() } else { arb_str(&mut u, 24) },
                    }],
                    "canonical_edges": [],
                    "operational_collections": [],
                    "operational_mutations": [],
                    "operational_state": [],
                    "artifact_revisions": [],
                    "source_versions": [],
                    "source_links": [],
                    "source_dependencies": [],
                    "projection_registry": [],
                    "vector_kinds": [],
                    "commit_timestamps": [],
                    "non_canonical_terminal_cursors": []
                },
                "audit": null,
                "vectors": if include_vectors {
                    Some(serde_json::json!({
                        "embedder": {
                            "profile": "default",
                            "name": "fuzz-embedder",
                            "revision": "rev-1",
                            "dimension": dim
                        },
                        "rows": [{
                            "rowid": 1,
                            "write_cursor": 1,
                            "kind": "note",
                            "created_at": 1700000000,
                            "window_number": 0,
                            "byte_start": 0,
                            "byte_end": 5,
                            "body_length": 10,
                            "embedding": vec![0.1_f32; dim as usize]
                        }]
                    }))
                } else {
                    None
                }
            })
            .to_string();
            if let Ok(archive) = decode_logical_export_v1(archive_json.as_bytes()) {
                cleanup_sidecars(&guard.restore_db_path);
                if fs::write(&guard.restore_db_path, &guard.template_bytes).is_ok() {
                    if let Ok(mut conn) = Connection::open(&guard.restore_db_path) {
                        let _ = restore_logical_archive_v1(&mut conn, &archive);
                    }
                }
                cleanup_sidecars(&guard.restore_db_path);
            }
        }
        2 => {
            // Malformed / truncated raw SQLite file or corrupted Schema 42 header/WAL bytes
            // passed to Engine::open_readonly (with AC-024b byte-identity check) and Engine::open_with_choice.
            cleanup_sidecars(&guard.open_db_path);
            let submode = u.int_in_range(0..=2).unwrap_or(0);
            match submode {
                0 => {
                    let rest = &data[1..data.len().min(4096)];
                    let _ = fs::write(&guard.open_db_path, rest);
                }
                1 => {
                    let cut = u.int_in_range(0..=guard.template_bytes.len()).unwrap_or(0);
                    let _ = fs::write(&guard.open_db_path, &guard.template_bytes[..cut]);
                }
                _ => {
                    let mut buf = guard.template_bytes.clone();
                    let flips = u.int_in_range(1..=4).unwrap_or(1);
                    for _ in 0..flips {
                        if !buf.is_empty() {
                            let idx = u.int_in_range(0..=(buf.len() - 1)).unwrap_or(0);
                            let xor_byte: u8 = u.arbitrary().unwrap_or(0xFF);
                            buf[idx] ^= xor_byte;
                        }
                    }
                    let _ = fs::write(&guard.open_db_path, &buf);
                    if u.arbitrary().unwrap_or(false) {
                        let wal_path =
                            PathBuf::from(format!("{}-wal", guard.open_db_path.to_string_lossy()));
                        let wal_bytes: Vec<u8> = u.arbitrary().unwrap_or_default();
                        let _ = fs::write(wal_path, &wal_bytes[..wal_bytes.len().min(2048)]);
                    }
                }
            }
            // Read-only probe first: must preserve main & pre-existing -wal bytes (AC-024b).
            let before = snapshot_hashes(&guard.open_db_path);
            if let Ok(opened_ro) = Engine::open_readonly(&guard.open_db_path) {
                let _ = opened_ro.engine.close();
            }
            let after = snapshot_hashes(&guard.open_db_path);
            assert_ro_byte_identity(before, after, "corrupted recovery");

            if let Ok(opened) = Engine::open_with_choice(&guard.open_db_path, EmbedderChoice::None)
            {
                let _ = opened.engine.close();
            }
            cleanup_sidecars(&guard.open_db_path);
        }
        _ => {
            // Targeted recovery metadata corruption inside a valid Schema 42 SQLite container
            // (_fathomdb_open_state, _fathomdb_read_visibility_state, user_version, triggers,
            // _fathomdb_embedder_profiles.vector_retention, _fathomdb_vector_chunks.active_head_count).
            cleanup_sidecars(&guard.open_db_path);
            let variant = u.int_in_range(0..=11).unwrap_or(0);
            let use_ao_template = variant >= 8 || u.arbitrary().unwrap_or(false);
            let seed_bytes = if use_ao_template {
                &guard.active_only_template_bytes
            } else {
                &guard.template_bytes
            };
            if fs::write(&guard.open_db_path, seed_bytes).is_ok() {
                if let Ok(conn) = Connection::open(&guard.open_db_path) {
                    let val = arb_str(&mut u, 96);
                    match variant {
                        0 => {
                            let _ = conn.execute(
                                "UPDATE _fathomdb_open_state SET value = ?1 WHERE key = '_fathomdb_database_id'",
                                [&val],
                            );
                        }
                        1 => {
                            let _ = conn.execute(
                                "UPDATE _fathomdb_open_state SET value = ?1 WHERE key = '_fathomdb_read_context_key'",
                                [&val],
                            );
                        }
                        2 => {
                            let _ = conn.execute(
                                "UPDATE _fathomdb_open_state SET value = ?1 WHERE key = '_fathomdb_physical_erasure_policy'",
                                [&val],
                            );
                        }
                        3 => {
                            let _ = conn.execute(
                                "UPDATE _fathomdb_open_state SET value = ?1 WHERE key = '_fathomdb_dependency_generation'",
                                [&val],
                            );
                        }
                        4 => {
                            let _ = conn.execute(
                                "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1",
                                [],
                            );
                        }
                        5 => {
                            let _ = conn.execute(
                                "UPDATE _fathomdb_read_visibility_state SET state_nonce = ?1, global_struct_nonce = ?1 WHERE singleton = 1",
                                [&val],
                            );
                        }
                        6 => {
                            let ver: u32 = match u.int_in_range(0..=4).unwrap_or(0) {
                                0 => 0,
                                1 => 37,
                                2 => 40,
                                3 => 41,
                                _ => 999,
                            };
                            let _ = conn.execute_batch(&format!("PRAGMA user_version = {ver};"));
                        }
                        7 => {
                            let _ = conn.execute_batch(
                                "DROP TABLE IF EXISTS _fathomdb_scope_visibility_watermarks;",
                            );
                        }
                        8 => {
                            // Corrupt `_fathomdb_embedder_profiles.vector_retention` with invalid strings.
                            let _ = conn.execute_batch("PRAGMA ignore_check_constraints = ON;");
                            let bad_retention = match u.int_in_range(0..=3).unwrap_or(0) {
                                0 => String::new(),
                                1 => "ACTIVE_ONLY".to_string(),
                                2 => "corrupt_mode".to_string(),
                                _ => val,
                            };
                            let _ = conn.execute(
                                "UPDATE _fathomdb_embedder_profiles SET vector_retention = ?1 WHERE profile = 'default'",
                                [&bad_retention],
                            );
                        }
                        9 => {
                            // Corrupt `_fathomdb_embedder_profiles.vector_retention` with NULL by
                            // recreating the table schema without NOT NULL / CHECK constraints and
                            // reloading the schema via `PRAGMA writable_schema = RESET`.
                            let _ = conn.execute_batch(
                                "PRAGMA writable_schema = ON;
                                 UPDATE sqlite_master
                                 SET sql = 'CREATE TABLE _fathomdb_embedder_profiles(profile TEXT PRIMARY KEY, name TEXT NOT NULL, revision TEXT NOT NULL, dimension INTEGER NOT NULL, mean_vec BLOB, chunk_rows INTEGER NOT NULL DEFAULT 256, quant_mode TEXT NOT NULL DEFAULT ''bin1_f32'', model_blob BLOB, vector_retention TEXT)'
                                 WHERE type = 'table' AND name = '_fathomdb_embedder_profiles';
                                 PRAGMA writable_schema = RESET;",
                            );
                            let _ = conn.execute(
                                "UPDATE _fathomdb_embedder_profiles SET vector_retention = NULL WHERE profile = 'default'",
                                [],
                            );
                        }
                        10 => {
                            // Corrupt `_fathomdb_vector_chunks.active_head_count` (negative, > live_count, or 0 mismatch).
                            let _ = conn.execute_batch("PRAGMA ignore_check_constraints = ON;");
                            let bad_count: i64 = match u.int_in_range(0..=4).unwrap_or(0) {
                                0 => -1,
                                1 => 0,
                                2 => 2,
                                3 => i64::MAX,
                                _ => u.arbitrary::<i64>().unwrap_or(-7),
                            };
                            let _ = conn.execute(
                                "UPDATE _fathomdb_vector_chunks SET active_head_count = ?1",
                                [bad_count],
                            );
                        }
                        _ => {
                            // Flip persisted mode to all_revisions while caller requests ActiveOnly (and vice versa).
                            let _ = conn.execute(
                                "UPDATE _fathomdb_embedder_profiles SET vector_retention = 'all_revisions' WHERE profile = 'default'",
                                [],
                            );
                        }
                    }
                }
                let before = snapshot_hashes(&guard.open_db_path);
                if let Ok(opened_ro) = Engine::open_readonly(&guard.open_db_path) {
                    let _ = opened_ro.engine.close();
                }
                let after = snapshot_hashes(&guard.open_db_path);
                assert_ro_byte_identity(before, after, "metadata-corrupted recovery");

                let cfg = if u.arbitrary().unwrap_or(variant >= 8) {
                    EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly)
                } else {
                    EngineConfig::default()
                };
                if let Ok(opened) = Engine::open_with_choice_and_config(
                    &guard.open_db_path,
                    EmbedderChoice::None,
                    cfg,
                ) {
                    let _ = opened.engine.close();
                }
                if variant == 10 {
                    if let Ok(req) = DataPlaneIntegrityRequestV1::all(1_000, 100) {
                        let _ = inspect_data_plane_integrity(
                            &guard.open_db_path,
                            req.with_unbounded(true),
                        );
                    }
                }
            }
            cleanup_sidecars(&guard.open_db_path);
        }
    }
});
