//! Slice 53 (0.8.36) — Rich multi-hop & production-state upgrade path verification (`37/38/39/40 -> 41`).
//!
//! Exercises realistic, enriched legacy databases across every supported single-hop and
//! multi-hop migration path into Schema 41 (Path A packed-BLOB vectors), verifying:
//! 1. Heterogeneous kinds, multi-scope isolation, 14 `Filterable` attributes (> 8 `vec0` cap),
//!    nested JSON source paths, and > 64 KiB attribute values (`_fathomdb_vector_attr_digest`).
//! 2. Multi-step supersession chains (`v1 -> v2 -> v3`) with current vs temporal (`valid_as_of`
//!    and `as_of_epoch_ms`) history resolution.
//! 3. Multi-hop graph traversal, admitted superseded-only edge endpoints, and scope isolation.
//! 4. Actuation receipts (all 4 outcomes + source refs + scoped composite PKs) with 100% row
//!    fidelity and live `Engine::actuate` idempotent replay / conflict / erased-refusal semantics.
//! 5. Soft-deleted / excised records, erasure audit trails, and fail-closed pending erasure gates
//!    (zero mutation until cleared, then clean upgrade).
//! 6. Vector & embedder fidelity across node & edge vectors and post-upgrade filtered hybrid search.
//! 7. `ADR-0.8.36 #105` `H2` SDK `migrate = true` carve-out across all legacy versions (`37..=40`).
//! 8. Mid-chain Step-41 fault injection, rollback integrity, and clean resumption.
//! 9. Post-upgrade Day-2 lifecycle parity (new >8-attr/>64KiB ingests, supersession, physical
//!    erasure / Slice 52 explicit maintenance, hot `Engine::backup`, and `logical-export/v2`
//!    round-trip with `--reuse-vectors` & audit preservation).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    arm_migrate_before_version_stamp_hook_for_test, configure_runtime, export_logical_archive_v2,
    import_logical_archive_v2, inspect_data_plane_integrity, migrate_to_current,
    read_migration_history, register_sqlite_vec_extension, ActuationBatchV1, ActuationErrorReason,
    ActuationOperationV1, ActuationOutcomeV1, ArtifactRevisionId, CheckIntegrityOpts,
    CleanupResult, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1, EmbedderChoice, Engine,
    EngineConfig, EngineError, EngineOpenError, ErasurePhase, GraphExpandRequestV1,
    GraphExpansionErrorReasonV1, GraphReadContextV1, GraphSeedV1, IdSpace, InitialState,
    LifecycleState, LogicalExportV2Options, LogicalImportV2Options, MaintenanceError,
    MigrateErrorCode, PhysicalErasureSelector, PreparedWrite, ProjectionRole, ProjectionSpec,
    PropertyComparisonOp, PropertyEntityClass, PropertyMap, PropertyPredicate, PropertyValue,
    ProvenancedNodeV1, QueueResult, ReadContextV1, ReadView, RuntimeSqliteMode, ScopePolicy,
    SearchFilter, Section, SourceId, SourceVersionId, TestEmbedderChoice, TraversalDirection,
    WriteProvenanceV1,
};
use fathomdb_schema::SCHEMA_VERSION;
use rusqlite::{params, Connection};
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

const EMBEDDER_NAME: &str = "fathomdb-bge-small-en-v1.5";
const EMBEDDER_REV: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
const EMBEDDER_DIM: usize = 384;

const TOPIC_RICH_14ATTR: &str = "TOPIC_RICH_14ATTR_ALPHA";
const TOPIC_TELEMETRY: &str = "TOPIC_TELEMETRY_BETA";
const TOPIC_CHAIN_V1: &str = "TOPIC_CHAIN_REV_ONE";
const TOPIC_CHAIN_V2: &str = "TOPIC_CHAIN_REV_TWO";
const TOPIC_CHAIN_V3: &str = "TOPIC_CHAIN_REV_THREE";
const TOPIC_TENANT_BETA: &str = "TOPIC_TENANT_BETA_ISOLATED";
const TOPIC_HOP_CHAIN: &str = "TOPIC_HOP_GRAPH_CHAIN";
const TOPIC_EDGE_LINK: &str = "TOPIC_EDGE_SUPPORT_VECTOR";
const TOPIC_DAY2_NEW: &str = "TOPIC_DAY2_POST_UPGRADE_NEW";
const TOPIC_DAY2_ERASE: &str = "TOPIC_DAY2_ERASE_TARGET_CANARY";

const SOFT_DELETED_CANARY: &str = "canarysoftdeletedabsent991";
const DAY2_ERASE_CANARY: &str = "canaryday2erasedunique773";
const CHAIN_V1_UNIQUE: &str = "uniqchainrevone441";
const CHAIN_V2_UNIQUE: &str = "uniqchainrevtwo442";
const CHAIN_V3_UNIQUE: &str = "uniqchainrevthree443";
const BIG_ATTR_LEN: usize = 70_000;
const DAY2_BIG_ATTR_LEN: usize = 72_000;

/// Deterministic 384-d orthogonal embedder matching the golden fixtures' BGE identity.
/// Assigns each known topic marker to a disjoint 16-dim orthogonal block so cosine rankings
/// remain exact and unambiguous even when mean-centered against a pinned `mean_vec`.
#[derive(Clone, Debug)]
struct DeterministicBgeEmbedder {
    name: &'static str,
    revision: &'static str,
}

impl DeterministicBgeEmbedder {
    const fn default_bge() -> Self {
        Self { name: EMBEDDER_NAME, revision: EMBEDDER_REV }
    }

    const fn custom() -> Self {
        Self { name: "custom-rich-upgrade-384", revision: "rev-rich-1" }
    }
    fn topic_block(text: &str) -> usize {
        if text.contains(TOPIC_RICH_14ATTR) {
            0
        } else if text.contains(TOPIC_TELEMETRY) {
            1
        } else if text.contains(TOPIC_CHAIN_V1) {
            2
        } else if text.contains(TOPIC_CHAIN_V2) {
            3
        } else if text.contains(TOPIC_CHAIN_V3) {
            4
        } else if text.contains(TOPIC_TENANT_BETA) {
            5
        } else if text.contains(TOPIC_HOP_CHAIN) {
            6
        } else if text.contains(TOPIC_EDGE_LINK) {
            7
        } else if text.contains(TOPIC_DAY2_NEW) {
            8
        } else if text.contains(TOPIC_DAY2_ERASE) {
            9
        } else {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in text.bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            10 + (h as usize % 14)
        }
    }

    fn vector_for_text(text: &str) -> Vec<f32> {
        let block = Self::topic_block(text);
        let mut v = vec![0.0_f32; EMBEDDER_DIM];
        let start = block * 16;
        let val = 1.0_f32 / (16.0_f32).sqrt();
        for slot in &mut v[start..start + 16] {
            *slot = val;
        }
        v
    }
}

impl Embedder for DeterministicBgeEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new(self.name, self.revision, EMBEDDER_DIM as u32)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        Ok(Self::vector_for_text(text))
    }
}

fn encode_f32_le(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &x in v {
        out.extend_from_slice(&x.to_le_bytes());
    }
    out
}

fn encode_bit_packed(v: &[f32]) -> Vec<u8> {
    let mut out = vec![0u8; v.len().div_ceil(8)];
    for (i, &x) in v.iter().enumerate() {
        if x >= 0.0 {
            out[i / 8] |= 1u8 << (i % 8);
        }
    }
    out
}

fn big_attr_value() -> String {
    let prefix = "big-payload-v1:";
    let mut s = String::with_capacity(BIG_ATTR_LEN);
    s.push_str(prefix);
    while s.len() < BIG_ATTR_LEN {
        s.push('P');
    }
    s
}

fn day2_big_attr_value() -> String {
    let prefix = "day2-big-payload-v2:";
    let mut s = String::with_capacity(DAY2_BIG_ATTR_LEN);
    s.push_str(prefix);
    while s.len() < DAY2_BIG_ATTR_LEN {
        s.push('D');
    }
    s
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn recompute_serving_declaration_digest(conn: &Connection, schema_version: u32) {
    let put_scalar = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend_from_slice(&(value.len() as u64).to_be_bytes());
        bytes.extend_from_slice(value.as_bytes());
    };
    let put_base = |bytes: &mut Vec<u8>,
                    name: &str,
                    roles_json: &str,
                    fts: Option<String>,
                    embedder: Option<String>,
                    declared: i64,
                    source: Option<String>| {
        put_scalar(bytes, name);
        let mut roles: Vec<String> = roles_json
            .split(',')
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect();
        roles.sort();
        bytes.extend_from_slice(&(roles.len() as u64).to_be_bytes());
        for role in roles {
            put_scalar(bytes, &role);
        }
        for v in [fts, embedder] {
            match v {
                Some(s) => {
                    bytes.push(1);
                    put_scalar(bytes, &s);
                }
                None => bytes.push(0),
            }
        }
        bytes.push(u8::from(declared != 0));
        match source {
            Some(s) => {
                bytes.push(1);
                let segs: Vec<String> = serde_json::from_str(&s).unwrap();
                bytes.extend_from_slice(&(segs.len() as u64).to_be_bytes());
                for seg in segs {
                    put_scalar(bytes, &seg);
                }
            }
            None => bytes.push(0),
        }
    };

    let mut bytes = b"fathomdb.projection-serving-declaration.v1\0".to_vec();
    put_scalar(&mut bytes, "projection-serving-set/1");
    for arm in
        ["node_fts_v2", "edge_fts_v1", "attributes_v1", "property_fts_v1", "dense_default_v1"]
    {
        put_scalar(&mut bytes, arm);
    }
    if schema_version >= 38 {
        let mut stmt = conn
            .prepare(
                "SELECT name,roles,fts_tokenizer,vector_embedder,vector_declared,source,entity_class,vector_kinds
                 FROM _fathomdb_projection_registry ORDER BY CAST(name AS BLOB), entity_class",
            )
            .unwrap();
        let rows: Vec<_> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        bytes.extend_from_slice(&(rows.len() as u64).to_be_bytes());
        for (name, roles, fts, emb, decl, src, entity_class, vec_kinds) in rows {
            put_base(&mut bytes, &name, &roles, fts, emb, decl, src);
            put_scalar(&mut bytes, &entity_class);
            match vec_kinds {
                Some(v) => {
                    bytes.push(1);
                    put_scalar(&mut bytes, &v);
                }
                None => bytes.push(0),
            }
        }
    } else {
        let mut stmt = conn
            .prepare(
                "SELECT name,roles,fts_tokenizer,vector_embedder,vector_declared,source
                 FROM _fathomdb_projection_registry ORDER BY CAST(name AS BLOB)",
            )
            .unwrap();
        let rows: Vec<_> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        bytes.extend_from_slice(&(rows.len() as u64).to_be_bytes());
        for (name, roles, fts, emb, decl, src) in rows {
            put_base(&mut bytes, &name, &roles, fts, emb, decl, src);
        }
    }
    let profile: (String, String, String, u32) = conn
        .query_row(
            "SELECT profile,name,revision,dimension FROM _fathomdb_embedder_profiles WHERE profile='default'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    for v in [profile.0, profile.1, profile.2] {
        put_scalar(&mut bytes, &v);
    }
    bytes.extend_from_slice(&u64::from(profile.3).to_be_bytes());
    if schema_version >= 42 {
        let vector_retention: String = conn
            .query_row(
                "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        put_scalar(&mut bytes, &vector_retention);
    }
    let digest: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let current_id: String = conn
        .query_row(
            "SELECT generation_id FROM _fathomdb_projection_generation_current WHERE singleton = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let boundary: i64 = conn
        .query_row(
            "SELECT MAX(c) FROM (
                SELECT COALESCE(MAX(write_cursor), 0) AS c FROM canonical_nodes
                UNION ALL SELECT COALESCE(MAX(write_cursor), 0) FROM canonical_edges
                UNION ALL SELECT COALESCE(MAX(write_cursor), 0) FROM operational_mutations
            )",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let next_id = format!("pgen1:{}", &digest[..32]);
    conn.execute(
        "UPDATE _fathomdb_projection_generations SET role = 'retired', retired_boundary = ?2
         WHERE generation_id = ?1 AND role = 'serving' AND retired_boundary IS NULL",
        params![current_id, boundary],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_projection_generations(
            schema_version, generation_id, declaration_sha256, transition_boundary, role, origin
         ) VALUES (1, ?1, ?2, ?3, 'serving', 'configuration')",
        params![next_id, digest, boundary],
    )
    .unwrap();
    conn.execute(
        "UPDATE _fathomdb_projection_generation_current SET generation_id = ?1 WHERE singleton = 1",
        [&next_id],
    )
    .unwrap();
}

fn golden_fixture_info(schema_version: u32) -> (&'static str, &'static str) {
    match schema_version {
        37 => ("golden-0.8.30-schema37.sqlite", GOLDEN_SCHEMA_37_SHA256),
        38 => ("golden-0.8.31-schema38.sqlite", GOLDEN_SCHEMA_38_SHA256),
        39 => ("golden-0.8.32-schema39.sqlite", GOLDEN_SCHEMA_39_SHA256),
        40 => ("golden-0.8.35-schema40.sqlite", GOLDEN_SCHEMA_40_SHA256),
        other => panic!("unsupported legacy golden schema version: {other}"),
    }
}

/// Copy a tracked golden fixture into `TempDir` and verify its SHA-256 before any inspection.
/// Never opens or mutates `dev/fixtures/*.sqlite` in place.
fn copy_golden_to_temp(dir: &TempDir, schema_version: u32, dst_name: &str) -> PathBuf {
    configure_runtime(RuntimeSqliteMode::Performance).expect("configure runtime");
    let (file_name, expected_sha) = golden_fixture_info(schema_version);
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../dev/fixtures").join(file_name);
    let dst = dir.path().join(dst_name);
    fs::copy(&src, &dst).unwrap_or_else(|err| {
        panic!("failed copying {} -> {}: {err}", src.display(), dst.display())
    });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert_eq!(sha256_file(&dst), expected_sha, "golden fixture checksum mismatch for {file_name}");
    dst
}

fn canonical_replay_actuation_batch(operation_id: &str) -> ActuationBatchV1 {
    let node = ProvenancedNodeV1 {
        kind: "note".to_string(),
        body: "Canonical actuation replay payload for upgrade verification".to_string(),
        source_id: SourceId::new("src-act-replay").unwrap(),
        logical_id: Some("act:replay-1".to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("rev-act-replay-1").unwrap(),
            SourceVersionId::new("sv-act-1").unwrap(),
        ),
        properties: None,
    };
    ActuationBatchV1::new(operation_id, vec![ActuationOperationV1::PutCanonicalNode(node)]).unwrap()
}

/// Capture the exact canonical `request_sha256` and `_fathomdb_actuation_receipt_source_refs`
/// produced by `Engine::actuate` for `batch` using an isolated scratch Schema 41 database.
fn canonical_actuation_snapshot(batch: &ActuationBatchV1) -> (String, Vec<(String, String)>) {
    let scratch = TempDir::new().unwrap();
    let db = scratch.path().join("act_digest_scratch.sqlite");
    let opened = Engine::open(&db).unwrap();
    let receipt = opened.engine.actuate(batch.clone()).unwrap();
    assert_eq!(receipt.outcome, ActuationOutcomeV1::Committed);
    opened.engine.close().unwrap();
    let conn = Connection::open(&db).unwrap();
    let sha: String = conn
        .query_row(
            "SELECT request_sha256 FROM _fathomdb_actuation_receipts WHERE operation_id = ?1",
            [&batch.operation_id],
            |r| r.get(0),
        )
        .unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT ref_kind, ref_value FROM _fathomdb_actuation_receipt_source_refs
             WHERE operation_id = ?1 ORDER BY ref_kind, ref_value",
        )
        .unwrap();
    let refs: Vec<(String, String)> = stmt
        .query_map([&batch.operation_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    (sha, refs)
}

#[derive(Debug, Clone)]
struct EnrichedExpectations {
    schema_version: u32,
    replay_batch: ActuationBatchV1,
    replay_request_sha256: String,
    expected_receipt_count: i64,
    expected_source_ref_count: i64,
    expected_total_vector_rows: i64,
    expected_chain_v1_cursor: i64,
    expected_chain_v2_cursor: i64,
    expected_chain_v3_cursor: i64,
    expected_sup_edge_cursor: i64,
    final_cursor: i64,
    has_scoped_records: bool,
    has_commit_timestamps: bool,
}

const FOURTEEN_FILTERABLE_PROJS: &[(&str, Option<&str>)] = &[
    ("p01_tier", None),
    ("p02_region", Some(r#"["meta","region"]"#)),
    ("p03_score", None),
    ("p04_ratio", None),
    ("p05_active", None),
    ("p06_owner", None),
    ("p07_env", None),
    ("p08_group", None),
    ("p09_cluster", None),
    ("p10_shard", None),
    ("p11_label", None),
    ("p12_flag_hi", None),
    ("p13_rank", None),
    ("p14_big_payload", None),
];

/// Enrich a copied legacy fixture (`37`, `38`, `39`, or `40`) with realistic production-like
/// state matching that exact schema version's DDL and FathomDB invariants.
fn enrich_legacy_fixture(db_path: &Path, schema_version: u32) -> EnrichedExpectations {
    register_sqlite_vec_extension();
    let replay_batch = canonical_replay_actuation_batch("op-rich-committed-1");
    let (replay_request_sha256, replay_source_refs) = canonical_actuation_snapshot(&replay_batch);

    let conn = Connection::open(db_path).expect("open copied legacy db for enrichment");
    let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(uv, schema_version, "copied fixture schema mismatch");

    let pre_vec_rows: i64 =
        conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0)).unwrap();

    // Determine existing vector_default attr_* columns so raw INSERTs match the exact legacy DDL.
    let vec0_sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='vector_default'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let vec0_has_scope = schema_version >= 39;
    let vec0_attr_cols: Vec<String> = vec0_sql
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|tok| tok.starts_with("attr_"))
        .map(ToString::to_string)
        .collect();

    // Read current max write_cursor across canonical tables + operational_mutations.
    let max_cursor: i64 = conn
        .query_row(
            "SELECT MAX(c) FROM (
                SELECT COALESCE(MAX(write_cursor), 0) AS c FROM canonical_nodes
                UNION ALL SELECT COALESCE(MAX(write_cursor), 0) FROM canonical_edges
                UNION ALL SELECT COALESCE(MAX(write_cursor), 0) FROM operational_mutations
                UNION ALL SELECT COALESCE(MAX(rowid), 0) FROM _fathomdb_vector_rows
            )",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut next_cursor = max_cursor + 10;
    let mut alloc_cursor = || {
        let c = next_cursor;
        next_cursor += 1;
        c
    };

    // 1. Register 14 Filterable node projections (> 8 legacy vec0 cap), including a nested JSON
    //    source path (`["meta","region"]`) and a > 64 KiB string attribute (`p14_big_payload`).
    for (name, source_json) in FOURTEEN_FILTERABLE_PROJS {
        if schema_version == 37 {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_projection_registry(
                    name, roles, fts_tokenizer, vector_embedder, vector_declared, source
                 ) VALUES (?1, 'filterable', NULL, NULL, 0, ?2)",
                params![name, source_json],
            )
            .unwrap();
        } else {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_projection_registry(
                    name, roles, fts_tokenizer, vector_embedder, vector_declared, source, entity_class, vector_kinds
                 ) VALUES (?1, 'filterable', NULL, NULL, 0, ?2, 'node', NULL)",
                params![name, source_json],
            )
            .unwrap();
        }
    }
    if schema_version >= 38 {
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_projection_registry(
                name, roles, fts_tokenizer, vector_embedder, vector_declared, source, entity_class, vector_kinds
             ) VALUES ('edge_weight', 'filterable', NULL, NULL, 0, NULL, 'edge', NULL)",
            [],
        )
        .unwrap();
    }

    // Ensure all node/edge kinds we vectorize are registered in `_fathomdb_vector_kinds`.
    for kind in ["note", "domain_fact", "telemetry_log", "edge_fact"] {
        conn.execute(
            "INSERT OR IGNORE INTO _fathomdb_vector_kinds(kind, profile, created_at)
             VALUES (?1, 'default', 1700000000)",
            [kind],
        )
        .unwrap();
    }

    // Helper to insert a vector row into legacy `vector_default` + `_fathomdb_vector_rows` + `_fathomdb_vector_spans`.
    let insert_legacy_vector = |conn: &Connection,
                                rowid: i64,
                                kind: &str,
                                source_type: &str,
                                body_text: &str,
                                status: &str,
                                lifecycle: i64,
                                valid_from: i64,
                                valid_until: i64,
                                scope: &str| {
        let emb = DeterministicBgeEmbedder::vector_for_text(body_text);
        let emb_bytes = encode_f32_le(&emb);
        let bit_bytes = encode_bit_packed(&emb);
        conn.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES (?1, ?2, ?3)",
            params![rowid, kind, rowid],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_vector_spans(
                vector_rowid, write_cursor, window_number, byte_start, byte_end, body_length
             ) VALUES (?1, ?2, 0, 0, ?3, ?3)",
            params![rowid, rowid, body_text.len() as i64],
        )
        .unwrap();

        let mut cols = String::from(
            "rowid, embedding, embedding_bin, source_type, kind, created_at, status, lifecycle, valid_from, valid_until",
        );
        let mut placeholders = String::from("?1, ?2, vec_bit(?3), ?4, ?5, ?6, ?7, ?8, ?9, ?10");
        let mut vals: Vec<rusqlite::types::Value> = vec![
            rowid.into(),
            emb_bytes.into(),
            bit_bytes.into(),
            source_type.to_string().into(),
            kind.to_string().into(),
            1_700_000_100_i64.into(),
            status.to_string().into(),
            lifecycle.into(),
            valid_from.into(),
            valid_until.into(),
        ];
        let mut idx = 11usize;
        if vec0_has_scope {
            cols.push_str(", scope");
            placeholders.push_str(&format!(", ?{idx}"));
            vals.push(scope.to_string().into());
            idx += 1;
        }
        for col in &vec0_attr_cols {
            cols.push_str(&format!(", {col}"));
            placeholders.push_str(&format!(", ?{idx}"));
            vals.push(String::new().into());
            idx += 1;
        }
        let sql = format!("INSERT INTO vector_default({cols}) VALUES({placeholders})");
        conn.execute(&sql, rusqlite::params_from_iter(vals.iter())).unwrap();
        if schema_version >= 39 {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_projection_terminal(write_cursor, state, owner_kind)
                 VALUES (?1, 'up_to_date', 'canonical')",
                [rowid],
            )
            .unwrap();
        } else {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_projection_terminal(write_cursor, state)
                 VALUES (?1, 'up_to_date')",
                [rowid],
            )
            .unwrap();
        }
    };

    // Helper to insert a canonical node matching schema 37 vs 38+ columns.
    #[allow(clippy::too_many_arguments)]
    let insert_node = |conn: &Connection,
                       cursor: i64,
                       kind: &str,
                       body: &str,
                       source_id: &str,
                       logical_id: &str,
                       superseded_at: Option<i64>,
                       state: &str,
                       valid_from: Option<i64>,
                       valid_until: Option<i64>,
                       properties_json: Option<&str>,
                       scope: &str,
                       index_fts: bool| {
        if schema_version == 37 {
            conn.execute(
                "INSERT INTO canonical_nodes(
                    write_cursor, kind, body, source_id, logical_id, superseded_at,
                    row_kind, importance, state, reason, valid_from, valid_until
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'leaf', NULL, ?7, NULL, ?8, ?9)",
                params![
                    cursor,
                    kind,
                    body,
                    source_id,
                    logical_id,
                    superseded_at,
                    state,
                    valid_from,
                    valid_until
                ],
            )
            .unwrap();
        } else {
            conn.execute(
                "INSERT INTO canonical_nodes(
                    write_cursor, kind, body, source_id, logical_id, superseded_at,
                    row_kind, importance, state, reason, valid_from, valid_until, properties, scope
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'leaf', NULL, ?7, NULL, ?8, ?9, ?10, ?11)",
                params![
                    cursor,
                    kind,
                    body,
                    source_id,
                    logical_id,
                    superseded_at,
                    state,
                    valid_from,
                    valid_until,
                    properties_json,
                    scope
                ],
            )
            .unwrap();
        }
        if index_fts {
            conn.execute(
                "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, ?2, ?3, ?4)",
                params![cursor, body, kind, cursor],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO search_index_v2(kind, body, status, write_cursor) VALUES (?1, ?2, '', ?3)",
                params![kind, body, cursor],
            )
            .unwrap();
        }
    };

    let insert_edge = |conn: &Connection,
                       cursor: i64,
                       kind: &str,
                       from_id: &str,
                       to_id: &str,
                       source_id: &str,
                       logical_id: &str,
                       body: &str,
                       properties_json: Option<&str>,
                       scope: &str| {
        if schema_version == 37 {
            conn.execute(
                "INSERT INTO canonical_edges(
                    write_cursor, kind, from_id, to_id, source_id, logical_id, superseded_at,
                    body, t_valid, t_invalid, confidence, extractor_model_id, temporal_fallback
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, 1700000000, NULL, 0.95, NULL, 0)",
                params![cursor, kind, from_id, to_id, source_id, logical_id, body],
            )
            .unwrap();
        } else {
            conn.execute(
                "INSERT INTO canonical_edges(
                    write_cursor, kind, from_id, to_id, source_id, logical_id, superseded_at,
                    body, t_valid, t_invalid, confidence, extractor_model_id, temporal_fallback,
                    properties, scope
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, 1700000000, NULL, 0.95, NULL, 0, ?8, ?9)",
                params![cursor, kind, from_id, to_id, source_id, logical_id, body, properties_json, scope],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO search_index_edges(body, kind, write_cursor) VALUES (?1, ?2, ?3)",
            params![body, kind, cursor],
        )
        .unwrap();
    };

    let insert_node_prop_val = |conn: &Connection,
                                cursor: i64,
                                name: &str,
                                eav_str: &str,
                                val_type: &str,
                                text_val: Option<&str>,
                                num_val: Option<f64>,
                                bool_val: Option<i64>| {
        conn.execute(
            "INSERT OR REPLACE INTO canonical_attributes(write_cursor, attr_name, attr_value)
             VALUES (?1, ?2, ?3)",
            params![cursor, name, eav_str],
        )
        .unwrap();
        if schema_version >= 38 {
            conn.execute(
                "INSERT OR REPLACE INTO canonical_property_values(
                    entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val
                 ) VALUES ('node', ?1, ?2, ?3, ?4, ?5, ?6)",
                params![cursor, name, val_type, text_val, num_val, bool_val],
            )
            .unwrap();
        }
    };

    let mut added_vec_rows = 0_i64;
    let big_val = big_attr_value();

    // 2. Rich heterogeneous node with 14 Filterable attributes + nested JSON + >64 KiB string value.
    let c_rich14 = alloc_cursor();
    let rich14_body = serde_json::json!({
        "text": format!("{TOPIC_RICH_14ATTR} multi-attribute rich node with nested metadata"),
        "meta": { "region": "us-west-2", "nested_list": [1, 2, 3] },
        "p01_tier": "platinum",
        "p03_score": 88,
        "p04_ratio": 0.925,
        "p05_active": true,
        "p06_owner": "team-core",
        "p07_env": "prod",
        "p08_group": "alpha-grp",
        "p09_cluster": "cluster-north",
        "p10_shard": "shard-09",
        "p11_label": "rich-fourteen-target",
        "p12_flag_hi": true,
        "p13_rank": 7,
        "p14_big_payload": big_val,
    })
    .to_string();
    // On Schema 38+, inline properties carry typed scalars while `p02_region` resolves from nested body JSON.
    let rich14_props = serde_json::json!({
        "p01_tier": "platinum",
        "p03_score": 88,
        "p04_ratio": 0.925,
        "p05_active": true,
        "p06_owner": "team-core",
        "p07_env": "prod",
        "p08_group": "alpha-grp",
        "p09_cluster": "cluster-north",
        "p10_shard": "shard-09",
        "p11_label": "rich-fourteen-target",
        "p12_flag_hi": true,
        "p13_rank": 7,
        "p14_big_payload": big_val,
    })
    .to_string();
    insert_node(
        &conn,
        c_rich14,
        "domain_fact",
        &rich14_body,
        "src-rich-core",
        "rich:14attr",
        None,
        "active",
        None,
        None,
        Some(&rich14_props),
        "",
        true,
    );
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p01_tier",
        "platinum",
        "string",
        Some("platinum"),
        None,
        None,
    );
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p02_region",
        "us-west-2",
        "string",
        Some("us-west-2"),
        None,
        None,
    );
    insert_node_prop_val(&conn, c_rich14, "p03_score", "88", "integer", None, Some(88.0), None);
    insert_node_prop_val(&conn, c_rich14, "p04_ratio", "0.925", "float", None, Some(0.925), None);
    insert_node_prop_val(&conn, c_rich14, "p05_active", "true", "boolean", None, None, Some(1));
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p06_owner",
        "team-core",
        "string",
        Some("team-core"),
        None,
        None,
    );
    insert_node_prop_val(&conn, c_rich14, "p07_env", "prod", "string", Some("prod"), None, None);
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p08_group",
        "alpha-grp",
        "string",
        Some("alpha-grp"),
        None,
        None,
    );
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p09_cluster",
        "cluster-north",
        "string",
        Some("cluster-north"),
        None,
        None,
    );
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p10_shard",
        "shard-09",
        "string",
        Some("shard-09"),
        None,
        None,
    );
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p11_label",
        "rich-fourteen-target",
        "string",
        Some("rich-fourteen-target"),
        None,
        None,
    );
    insert_node_prop_val(&conn, c_rich14, "p12_flag_hi", "true", "boolean", None, None, Some(1));
    insert_node_prop_val(&conn, c_rich14, "p13_rank", "7", "integer", None, Some(7.0), None);
    insert_node_prop_val(
        &conn,
        c_rich14,
        "p14_big_payload",
        &big_val,
        "string",
        Some(&big_val),
        None,
        None,
    );
    insert_legacy_vector(
        &conn,
        c_rich14,
        "domain_fact",
        "domain_fact",
        &rich14_body,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;

    // Secondary distinct-kind node (`telemetry_log`) for heterogeneous kind + numeric/bool filtering.
    let c_tel = alloc_cursor();
    let tel_body = serde_json::json!({
        "text": format!("{TOPIC_TELEMETRY} telemetry sensor observation"),
        "meta": { "region": "eu-central-1" },
        "p03_score": 42,
        "p04_ratio": 3.25,
        "p05_active": false,
        "p11_label": "telemetry-ok",
        "p12_flag_hi": false,
        "p13_rank": 99
    })
    .to_string();
    let tel_props = serde_json::json!({
        "p03_score": 42,
        "p04_ratio": 3.25,
        "p05_active": false,
        "p11_label": "telemetry-ok",
        "p12_flag_hi": false,
        "p13_rank": 99
    })
    .to_string();
    insert_node(
        &conn,
        c_tel,
        "telemetry_log",
        &tel_body,
        "src-rich-core",
        "rich:telemetry",
        None,
        "active",
        None,
        None,
        Some(&tel_props),
        "",
        true,
    );
    insert_node_prop_val(
        &conn,
        c_tel,
        "p02_region",
        "eu-central-1",
        "string",
        Some("eu-central-1"),
        None,
        None,
    );
    insert_node_prop_val(&conn, c_tel, "p03_score", "42", "integer", None, Some(42.0), None);
    insert_node_prop_val(&conn, c_tel, "p04_ratio", "3.25", "float", None, Some(3.25), None);
    insert_node_prop_val(&conn, c_tel, "p05_active", "false", "boolean", None, None, Some(0));
    insert_node_prop_val(
        &conn,
        c_tel,
        "p11_label",
        "telemetry-ok",
        "string",
        Some("telemetry-ok"),
        None,
        None,
    );
    insert_node_prop_val(&conn, c_tel, "p12_flag_hi", "false", "boolean", None, None, Some(0));
    insert_node_prop_val(&conn, c_tel, "p13_rank", "99", "integer", None, Some(99.0), None);
    insert_legacy_vector(
        &conn,
        c_tel,
        "telemetry_log",
        "telemetry_log",
        &tel_body,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;

    // 3. Three-step supersession chain (`v1 -> v2 -> v3`) with validity windows, incoming anchor
    //    edge (`chain:seed -> chain:doc-1`), and monotonic commit timestamps for non-tautological
    //    `with_as_of_epoch_ms` target-resolution tests.
    let c_chain_seed = alloc_cursor();
    let c_v1 = alloc_cursor();
    let c_e_chain = alloc_cursor();
    let c_v2 = alloc_cursor();
    let c_v3 = alloc_cursor();
    let body_chain_seed = "chain anchor seed node for historical as_of traversal";
    let body_v1 = format!(
        r#"{{"text":"{TOPIC_CHAIN_V1} chain document revision one {CHAIN_V1_UNIQUE}","p11_label":"chain-v1"}}"#
    );
    let body_v2 = format!(
        r#"{{"text":"{TOPIC_CHAIN_V2} chain document revision two {CHAIN_V2_UNIQUE}","p11_label":"chain-v2"}}"#
    );
    let body_v3 = format!(
        r#"{{"text":"{TOPIC_CHAIN_V3} chain document revision three {CHAIN_V3_UNIQUE}","p11_label":"chain-v3-tip"}}"#
    );
    insert_node(
        &conn,
        c_chain_seed,
        "note",
        body_chain_seed,
        "src-chain",
        "chain:seed",
        None,
        "active",
        None,
        None,
        None,
        "",
        true,
    );
    insert_legacy_vector(
        &conn,
        c_chain_seed,
        "note",
        "note",
        body_chain_seed,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;

    insert_node(
        &conn,
        c_v1,
        "note",
        &body_v1,
        "src-chain",
        "chain:doc-1",
        Some(c_v2),
        "active",
        Some(1_700_001_000),
        Some(1_700_002_000),
        Some(r#"{"p11_label":"chain-v1"}"#),
        "",
        true,
    );
    insert_legacy_vector(
        &conn,
        c_v1,
        "note",
        "note",
        &body_v1,
        "active",
        2, // Superseded
        1_700_001_000,
        1_700_001_999,
        "",
    );
    added_vec_rows += 1;

    insert_edge(
        &conn,
        c_e_chain,
        "supports",
        "chain:seed",
        "chain:doc-1",
        "src-chain",
        "edge:chain:seed-doc",
        "chain seed points to chain doc",
        None,
        "",
    );
    insert_legacy_vector(
        &conn,
        c_e_chain,
        "edge_fact",
        "edge_fact",
        "chain seed points to chain doc",
        "active",
        0,
        1_700_000_000,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;

    insert_node(
        &conn,
        c_v2,
        "note",
        &body_v2,
        "src-chain",
        "chain:doc-1",
        Some(c_v3),
        "active",
        Some(1_700_002_000),
        Some(1_700_003_000),
        Some(r#"{"p11_label":"chain-v2"}"#),
        "",
        true,
    );
    insert_legacy_vector(
        &conn,
        c_v2,
        "note",
        "note",
        &body_v2,
        "active",
        2, // Superseded
        1_700_002_000,
        1_700_002_999,
        "",
    );
    added_vec_rows += 1;

    insert_node(
        &conn,
        c_v3,
        "note",
        &body_v3,
        "src-chain",
        "chain:doc-1",
        None,
        "active",
        Some(1_700_003_000),
        None,
        Some(r#"{"p11_label":"chain-v3-tip"}"#),
        "",
        true,
    );
    insert_node_prop_val(
        &conn,
        c_v3,
        "p11_label",
        "chain-v3-tip",
        "string",
        Some("chain-v3-tip"),
        None,
        None,
    );
    insert_legacy_vector(
        &conn,
        c_v3,
        "note",
        "note",
        &body_v3,
        "active",
        0, // Active live tip
        1_700_003_000,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;

    if schema_version >= 38 {
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_commit_timestamps(write_cursor, committed_at_ms) VALUES (?1, ?2)",
            params![c_chain_seed, 1_700_001_200_000_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_commit_timestamps(write_cursor, committed_at_ms) VALUES (?1, ?2)",
            params![c_v1, 1_700_001_500_000_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_commit_timestamps(write_cursor, committed_at_ms) VALUES (?1, ?2)",
            params![c_e_chain, 1_700_001_500_000_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_commit_timestamps(write_cursor, committed_at_ms) VALUES (?1, ?2)",
            params![c_v2, 1_700_002_500_000_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_commit_timestamps(write_cursor, committed_at_ms) VALUES (?1, ?2)",
            params![c_v3, 1_700_003_500_000_i64],
        )
        .unwrap();
    }

    // 4. Multi-hop graph chain (`hop:a -> hop:b -> hop:c`) + admitted superseded-only edge target.
    let c_hop_a = alloc_cursor();
    let c_hop_b = alloc_cursor();
    let c_hop_c = alloc_cursor();
    let c_sup_target = alloc_cursor();
    let c_sup_mark = c_sup_target + 1;
    let body_hop_a = format!("{TOPIC_HOP_CHAIN} graph root node hop_a");
    let body_hop_b = format!("{TOPIC_HOP_CHAIN} graph middle node hop_b");
    let body_hop_c = format!("{TOPIC_HOP_CHAIN} graph leaf node hop_c");
    insert_node(
        &conn,
        c_hop_a,
        "note",
        &body_hop_a,
        "src-graph",
        "hop:a",
        None,
        "active",
        None,
        None,
        None,
        "",
        true,
    );
    insert_node(
        &conn,
        c_hop_b,
        "note",
        &body_hop_b,
        "src-graph",
        "hop:b",
        None,
        "active",
        None,
        None,
        None,
        "",
        true,
    );
    insert_node(
        &conn,
        c_hop_c,
        "note",
        &body_hop_c,
        "src-graph",
        "hop:c",
        None,
        "active",
        None,
        None,
        None,
        "",
        true,
    );
    insert_node(
        &conn,
        c_sup_target,
        "note",
        "Historical superseded-only target node",
        "src-graph",
        "sup_only:target",
        Some(c_sup_mark),
        "active",
        None,
        None,
        None,
        "",
        true,
    );
    insert_legacy_vector(
        &conn,
        c_hop_a,
        "note",
        "note",
        &body_hop_a,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    insert_legacy_vector(
        &conn,
        c_hop_b,
        "note",
        "note",
        &body_hop_b,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    insert_legacy_vector(
        &conn,
        c_hop_c,
        "note",
        "note",
        &body_hop_c,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    added_vec_rows += 3;

    let c_e_ab = alloc_cursor();
    let c_e_bc = alloc_cursor();
    let c_e_sup = alloc_cursor();
    let e_ab_body = format!("{TOPIC_EDGE_LINK} hop_a verifies hop_b");
    insert_edge(
        &conn,
        c_e_ab,
        "verifies",
        "hop:a",
        "hop:b",
        "src-graph",
        "edge:hop:ab",
        &e_ab_body,
        Some(r#"{"edge_weight":900}"#),
        "",
    );
    insert_edge(
        &conn,
        c_e_bc,
        "supports",
        "hop:b",
        "hop:c",
        "src-graph",
        "edge:hop:bc",
        "hop_b supports hop_c",
        Some(r#"{"edge_weight":750}"#),
        "",
    );
    insert_edge(
        &conn,
        c_e_sup,
        "derived_from",
        "hop:a",
        "sup_only:target",
        "src-graph",
        "edge:hop:sup",
        "hop_a references superseded target",
        None,
        "",
    );
    if schema_version >= 38 {
        conn.execute(
            "INSERT OR REPLACE INTO canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)
             VALUES ('edge', ?1, 'edge_weight', 'integer', NULL, 900.0, NULL)",
            [c_e_ab],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)
             VALUES ('edge', ?1, 'edge_weight', 'integer', NULL, 750.0, NULL)",
            [c_e_bc],
        )
        .unwrap();
    }
    insert_legacy_vector(
        &conn,
        c_e_ab,
        "edge_fact",
        "edge_fact",
        &e_ab_body,
        "active",
        0,
        1_700_000_000,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;

    // 5. Custom named scope `tenant-beta` with nodes, edge, and vectors (Schema 38/39/40).
    let has_scoped_records = schema_version >= 38;
    if has_scoped_records {
        let c_beta_a = alloc_cursor();
        let c_beta_b = alloc_cursor();
        let c_beta_e = alloc_cursor();
        let body_beta_a = serde_json::json!({
            "text": format!("{TOPIC_TENANT_BETA} isolated tenant beta root"),
            "p11_label": "beta-secret",
            "p14_big_payload": big_val,
        })
        .to_string();
        let props_beta_a = serde_json::json!({
            "p11_label": "beta-secret",
            "p14_big_payload": big_val,
        })
        .to_string();
        let body_beta_b = "tenant beta leaf node".to_string();
        insert_node(
            &conn,
            c_beta_a,
            "note",
            &body_beta_a,
            "src-beta",
            "beta:a",
            None,
            "active",
            None,
            None,
            Some(&props_beta_a),
            "tenant-beta",
            true,
        );
        insert_node_prop_val(
            &conn,
            c_beta_a,
            "p11_label",
            "beta-secret",
            "string",
            Some("beta-secret"),
            None,
            None,
        );
        insert_node_prop_val(
            &conn,
            c_beta_a,
            "p14_big_payload",
            &big_val,
            "string",
            Some(&big_val),
            None,
            None,
        );
        insert_node(
            &conn,
            c_beta_b,
            "note",
            &body_beta_b,
            "src-beta",
            "beta:b",
            None,
            "active",
            None,
            None,
            None,
            "tenant-beta",
            true,
        );
        insert_edge(
            &conn,
            c_beta_e,
            "supports",
            "beta:a",
            "beta:b",
            "src-beta",
            "edge:beta:ab",
            "tenant beta scoped support edge",
            None,
            "tenant-beta",
        );
        insert_legacy_vector(
            &conn,
            c_beta_a,
            "note",
            "note",
            &body_beta_a,
            "active",
            0,
            i64::MIN,
            i64::MAX,
            "tenant-beta",
        );
        insert_legacy_vector(
            &conn,
            c_beta_e,
            "edge_fact",
            "edge_fact",
            "tenant beta scoped support edge",
            "active",
            0,
            1_700_000_000,
            i64::MAX,
            "tenant-beta",
        );
        added_vec_rows += 2;
    }

    // 6. Soft-deleted canary node (must stay absent from default reads, lexical, vector, hybrid, graph).
    //    FathomDB's soft-delete retains body FTS rows while filtering them out via `state = 'active'`.
    let c_soft_del = alloc_cursor();
    insert_node(
        &conn,
        c_soft_del,
        "note",
        &format!("soft deleted node carrying {SOFT_DELETED_CANARY}"),
        "src-soft-del",
        "erased:soft-1",
        None,
        "deleted",
        None,
        None,
        None,
        "",
        true,
    );

    // 7. Actuation receipts covering ALL 4 outcomes + matching provenance/source refs (+ scoped PK on 39/40).
    let c_act = alloc_cursor();
    let act_body = "Canonical actuation replay payload for upgrade verification";
    let act_body_sha: String =
        Sha256::digest(act_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    insert_node(
        &conn,
        c_act,
        "note",
        act_body,
        "src-act-replay",
        "act:replay-1",
        None,
        "active",
        None,
        None,
        None,
        "",
        true,
    );
    insert_legacy_vector(
        &conn,
        c_act,
        "note",
        "note",
        act_body,
        "active",
        0,
        i64::MIN,
        i64::MAX,
        "",
    );
    added_vec_rows += 1;
    if schema_version <= 38 {
        conn.execute(
            "INSERT INTO _fathomdb_artifact_revisions(
                schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness
             ) VALUES (1, 'rev-act-replay-1', 'node', ?1, 'canonical_source', 'complete')",
            [c_act],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_source_versions(
                schema_version, source_id, source_version_id, source_revision_id
             ) VALUES (1, 'src-act-replay', 'sv-act-1', 'rev-act-replay-1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_source_links(
                schema_version, artifact_revision_id, source_id, source_version_id,
                source_revision_id, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest
             ) VALUES (1, 'rev-act-replay-1', 'src-act-replay', 'sv-act-1', 'rev-act-replay-1', 'whole_body', NULL, NULL, 'sha256', ?1)",
            [&act_body_sha],
        )
        .unwrap();
    } else {
        conn.execute(
            "INSERT INTO _fathomdb_artifact_revisions(
                schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness, scope
             ) VALUES (1, 'rev-act-replay-1', 'node', ?1, 'canonical_source', 'complete', '')",
            [c_act],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_source_versions(
                schema_version, source_id, source_version_id, source_revision_id, scope
             ) VALUES (1, 'src-act-replay', 'sv-act-1', 'rev-act-replay-1', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_source_links(
                schema_version, artifact_revision_id, source_id, source_version_id,
                source_revision_id, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest, scope
             ) VALUES (1, 'rev-act-replay-1', 'src-act-replay', 'sv-act-1', 'rev-act-replay-1', 'whole_body', NULL, NULL, 'sha256', ?1, '')",
            [&act_body_sha],
        )
        .unwrap();
    }

    let hex_c2 = "2".repeat(64);
    let hex_r3 = "3".repeat(64);
    let closure_id = format!("_fdb:c:{}", "b".repeat(64));
    let mut expected_receipt_count = 4_i64;
    let mut expected_source_ref_count = replay_source_refs.len() as i64 + 1;

    if schema_version <= 38 {
        // Pre-39 schema: PRIMARY KEY(operation_id), no `scope` column yet.
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(
                operation_id, schema_version, request_sha256, operations_count, outcome,
                refused_operation_index, refused_field_path, reason_codes_json,
                affected_revision_ids_json, resulting_write_boundary, resulting_dependency_generation,
                pending_projection_write_cursors_json, closure_operation_ids_json, projection_generation_id
             ) VALUES
             ('op-rich-committed-1', 1, ?1, 1, 'committed', NULL, NULL, '[]', '[\"rev-act-replay-1\"]', ?2, NULL, '[]', '[]', NULL),
             ('op-rich-closure-2', 1, ?3, 2, 'committed_closure_pending', NULL, NULL, '[]', '[\"rev-act-2\"]', ?2, 1, '[]', ?4, NULL),
             ('op-rich-refused-3', 1, ?5, 1, 'refused', 0, '/operations/0/record', '[\"write_refused\"]', '[]', NULL, NULL, '[]', '[]', NULL),
             ('op-rich-erased-4', 1, NULL, NULL, 'erased', NULL, NULL, '[]', '[]', NULL, NULL, '[]', '[]', NULL)",
            params![
                replay_request_sha256,
                c_v3,
                hex_c2,
                serde_json::to_string(&vec![&closure_id]).unwrap(),
                hex_r3,
            ],
        )
        .unwrap();
        for (rk, rv) in &replay_source_refs {
            conn.execute(
                "INSERT INTO _fathomdb_actuation_receipt_source_refs(
                    operation_id, schema_version, ref_kind, ref_value
                 ) VALUES ('op-rich-committed-1', 1, ?1, ?2)",
                params![rk, rv],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipt_source_refs(
                operation_id, schema_version, ref_kind, ref_value
             ) VALUES ('op-rich-closure-2', 1, 'source_id', 'src-rich-core')",
            [],
        )
        .unwrap();
    } else {
        // Schema 39/40: PRIMARY KEY(scope, operation_id), including same `operation_id` across two scopes!
        expected_receipt_count = 5;
        expected_source_ref_count = replay_source_refs.len() as i64 + 2;
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(
                operation_id, schema_version, request_sha256, operations_count, outcome,
                refused_operation_index, refused_field_path, reason_codes_json,
                affected_revision_ids_json, resulting_write_boundary, resulting_dependency_generation,
                pending_projection_write_cursors_json, closure_operation_ids_json, projection_generation_id, scope
             ) VALUES
             ('op-rich-committed-1', 1, ?1, 1, 'committed', NULL, NULL, '[]', '[\"rev-act-replay-1\"]', ?2, NULL, '[]', '[]', NULL, ''),
             ('op-rich-closure-2', 1, ?3, 2, 'committed_closure_pending', NULL, NULL, '[]', '[\"rev-act-2\"]', ?2, 1, '[]', ?4, NULL, ''),
             ('op-rich-refused-3', 1, ?5, 1, 'refused', 0, '/operations/0/record', '[\"write_refused\"]', '[]', NULL, NULL, '[]', '[]', NULL, ''),
             ('op-rich-erased-4', 1, NULL, NULL, 'erased', NULL, NULL, '[]', '[]', NULL, NULL, '[]', '[]', NULL, ''),
             ('op-rich-committed-1', 1, ?1, 1, 'committed', NULL, NULL, '[]', '[\"rev-act-replay-1\"]', ?2, NULL, '[]', '[]', NULL, 'tenant-alpha')",
            params![
                replay_request_sha256,
                c_v3,
                hex_c2,
                serde_json::to_string(&vec![&closure_id]).unwrap(),
                hex_r3,
            ],
        )
        .unwrap();
        for (rk, rv) in &replay_source_refs {
            conn.execute(
                "INSERT INTO _fathomdb_actuation_receipt_source_refs(
                    operation_id, schema_version, ref_kind, ref_value, scope
                 ) VALUES ('op-rich-committed-1', 1, ?1, ?2, '')",
                params![rk, rv],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipt_source_refs(
                operation_id, schema_version, ref_kind, ref_value, scope
             ) VALUES
             ('op-rich-closure-2', 1, 'source_id', 'src-rich-core', ''),
             ('op-rich-committed-1', 1, 'source_id', 'src-act-replay', 'tenant-alpha')",
            [],
        )
        .unwrap();
    }

    // Ensure any pre-existing nodes of enrolled vector kinds (both active and superseded, e.g.
    // golden-37/39 notes) and active edges also have legacy `vector_default` + terminal entries
    // so `data_plane_integrity` and `drain()` see zero missing projections.
    {
        let missing_nodes: Vec<(i64, String, String, String, Option<i64>)> = if schema_version == 37
        {
            let mut stmt = conn
                .prepare(
                    "SELECT cn.write_cursor, cn.kind, cn.body, '', cn.superseded_at
                     FROM canonical_nodes cn
                     JOIN _fathomdb_vector_kinds vk ON vk.kind = cn.kind
                     LEFT JOIN _fathomdb_vector_rows vr ON vr.write_cursor = cn.write_cursor
                     WHERE cn.state = 'active' AND vr.rowid IS NULL",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT cn.write_cursor, cn.kind, cn.body, cn.scope, cn.superseded_at
                     FROM canonical_nodes cn
                     JOIN _fathomdb_vector_kinds vk ON vk.kind = cn.kind
                     LEFT JOIN _fathomdb_vector_rows vr ON vr.write_cursor = cn.write_cursor
                     WHERE cn.state = 'active' AND vr.rowid IS NULL",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        for (cursor, kind, body, scope, sup) in missing_nodes {
            let lifecycle = if sup.is_some() { 2 } else { 0 };
            insert_legacy_vector(
                &conn,
                cursor,
                &kind,
                &kind,
                &body,
                "active",
                lifecycle,
                i64::MIN,
                i64::MAX,
                &scope,
            );
            added_vec_rows += 1;
        }

        let missing_edges: Vec<(i64, String, String)> = if schema_version == 37 {
            let mut stmt = conn
                .prepare(
                    "SELECT ce.write_cursor, COALESCE(ce.body, ''), ''
                     FROM canonical_edges ce
                     LEFT JOIN _fathomdb_vector_rows vr ON vr.write_cursor = ce.write_cursor
                     WHERE ce.superseded_at IS NULL AND vr.rowid IS NULL",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT ce.write_cursor, COALESCE(ce.body, ''), ce.scope
                     FROM canonical_edges ce
                     LEFT JOIN _fathomdb_vector_rows vr ON vr.write_cursor = ce.write_cursor
                     WHERE ce.superseded_at IS NULL AND vr.rowid IS NULL",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        for (cursor, body, scope) in missing_edges {
            insert_legacy_vector(
                &conn,
                cursor,
                "edge_fact",
                "edge_fact",
                &body,
                "active",
                0,
                1_700_000_000,
                i64::MAX,
                &scope,
            );
            added_vec_rows += 1;
        }
    }

    // 8. Recompute the serving `_fathomdb_projection_generations.declaration_digest` so
    //    the enriched legacy `_fathomdb_projection_registry` matches FathomDB's pre-upgrade contract.
    recompute_serving_declaration_digest(&conn, schema_version);

    // 9. Advance `projection_cursor` and `_fathomdb_projection_state` so projections are caught up.
    let final_cursor = next_cursor - 1;
    conn.execute(
        "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES ('projection_cursor', ?1)",
        [final_cursor.to_string()],
    )
    .unwrap();
    for kind in ["note", "domain_fact", "telemetry_log", "edge_fact"] {
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_projection_state(kind, last_enqueued_cursor, updated_at)
             VALUES (?1, ?2, 1700000100)",
            params![kind, final_cursor],
        )
        .unwrap();
    }

    EnrichedExpectations {
        schema_version,
        replay_batch,
        replay_request_sha256,
        expected_receipt_count,
        expected_source_ref_count,
        expected_total_vector_rows: pre_vec_rows + added_vec_rows,
        expected_chain_v1_cursor: c_v1,
        expected_chain_v2_cursor: c_v2,
        expected_chain_v3_cursor: c_v3,
        expected_sup_edge_cursor: c_e_sup,
        final_cursor,
        has_scoped_records,
        has_commit_timestamps: schema_version >= 38,
    }
}

fn verify_upgraded_rich_store(db: &Path, exp: &EnrichedExpectations, use_custom_embedder: bool) {
    // A. Raw SQLite structural & Path A verification.
    {
        let conn = Connection::open(db).unwrap();
        let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(uv, SCHEMA_VERSION, "expected Schema {SCHEMA_VERSION} after upgrade");
        let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ic, "ok");

        // Zero legacy vec0 virtual or shadow tables remain.
        let vec0_left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type='table' AND (name='vector_default' OR name LIKE 'vector_default\\_%' ESCAPE '\\')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vec0_left, 0, "legacy vec0 tables must be completely removed after upgrade");

        // Path A tables populated and 1:1 with `_fathomdb_vector_rows`.
        let vec_rows: i64 =
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0)).unwrap();
        let row_loc: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_row_loc", [], |r| r.get(0))
            .unwrap();
        let vec_f32: i64 =
            conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_f32", [], |r| r.get(0)).unwrap();
        let (chunks, chunk_rows_sum, chunk_live_sum): (i64, i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(row_count), 0), COALESCE(SUM(live_count), 0)
                 FROM _fathomdb_vector_chunks",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let kinds: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_kinds", [], |r| r.get(0))
            .unwrap();
        assert_eq!(vec_rows, exp.expected_total_vector_rows);
        assert_eq!(row_loc, exp.expected_total_vector_rows);
        assert_eq!(vec_f32, exp.expected_total_vector_rows);
        assert!(chunks >= 1, "Path A chunks must be populated");
        assert_eq!(chunk_rows_sum, exp.expected_total_vector_rows);
        assert_eq!(
            chunk_live_sum, chunk_rows_sum,
            "freshly packed Path A migration must have zero tombstoned slots"
        );
        assert!(kinds >= 4, "expected note/domain_fact/telemetry_log/edge_fact in vector_kinds");

        // `_fathomdb_vector_attr_digest` must be populated and non-empty 64-char hex.
        let digest: String = conn
            .query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key = '_fathomdb_vector_attr_digest'",
                [],
                |r| r.get(0),
            )
            .expect("_fathomdb_vector_attr_digest must be recorded in _fathomdb_open_state");
        assert_eq!(digest.len(), 64, "expected 64-char SHA-256 hex digest, got {digest:?}");

        // Verify > 8 Filterable keys AND the > 64 KiB attribute are materialized in `_fathomdb_vector_chunk_attrs`.
        let attr_keys: BTreeSet<String> = conn
            .prepare("SELECT DISTINCT attr_key FROM _fathomdb_vector_chunk_attrs")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<BTreeSet<_>, _>>()
            .unwrap();
        for expected_key in [
            "p01_tier",
            "p02_region",
            "p05_active",
            "p06_owner",
            "p07_env",
            "p08_group",
            "p09_cluster",
            "p10_shard",
            "p11_label",
            "p12_flag_hi",
            "p14_big_payload",
        ] {
            assert!(
                attr_keys.contains(expected_key),
                "schema {}->41 missing Path A attr_key {expected_key:?} in {attr_keys:?}",
                exp.schema_version
            );
        }
        let big_blob_len: i64 = conn
            .query_row(
                "SELECT MAX(length(values_blob)) FROM _fathomdb_vector_chunk_attrs WHERE attr_key = 'p14_big_payload'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            big_blob_len > BIG_ATTR_LEN as i64,
            "expected > 64 KiB values_blob for p14_big_payload, got {big_blob_len}"
        );

        // Actuation receipts: 100% row count + column fidelity across every hop.
        let receipt_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_actuation_receipts", [], |r| r.get(0))
            .unwrap();
        let ref_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_actuation_receipt_source_refs", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(receipt_cnt, exp.expected_receipt_count, "actuation receipt count mismatch");
        assert_eq!(ref_cnt, exp.expected_source_ref_count, "actuation source ref count mismatch");

        let (outcome, req_sha, ops_cnt, affected_json, boundary): (
            String,
            Option<String>,
            Option<i64>,
            String,
            Option<i64>,
        ) = conn
            .query_row(
                "SELECT outcome, request_sha256, operations_count, affected_revision_ids_json, resulting_write_boundary
                 FROM _fathomdb_actuation_receipts WHERE scope = '' AND operation_id = 'op-rich-committed-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(outcome, "committed");
        assert_eq!(req_sha.as_deref(), Some(exp.replay_request_sha256.as_str()));
        assert_eq!(ops_cnt, Some(1));
        assert_eq!(affected_json, r#"["rev-act-replay-1"]"#);
        assert_eq!(boundary, Some(exp.expected_chain_v3_cursor));

        let (refused_outcome, refused_idx, refused_path, refused_reasons): (
            String,
            Option<i64>,
            Option<String>,
            String,
        ) = conn
            .query_row(
                "SELECT outcome, refused_operation_index, refused_field_path, reason_codes_json
                 FROM _fathomdb_actuation_receipts WHERE scope = '' AND operation_id = 'op-rich-refused-3'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(refused_outcome, "refused");
        assert_eq!(refused_idx, Some(0));
        assert_eq!(refused_path.as_deref(), Some("/operations/0/record"));
        assert_eq!(refused_reasons, r#"["write_refused"]"#);

        // Migration ledger check: ordered transitions up to SCHEMA_VERSION (Schema 40 fixtures also carry their bootstrap 40 row).
        let (ver, hist) = read_migration_history(db).unwrap();
        assert_eq!(ver, SCHEMA_VERSION);
        let expected_targets: Vec<u32> = if exp.schema_version == 40 {
            (40..=SCHEMA_VERSION).collect()
        } else {
            ((exp.schema_version + 1)..=SCHEMA_VERSION).collect()
        };
        let actual_targets: Vec<u32> = hist.iter().map(|e| e.to_version).collect();
        assert_eq!(
            actual_targets, expected_targets,
            "migration ledger must record exact ordered chain {} -> {}",
            exp.schema_version, SCHEMA_VERSION
        );
    }

    // B. Full data-plane integrity audit:
    //    - DependencyChain, ActiveSearchableOrphans, ProjectionGeneration, MutationReadiness: 0 findings.
    //    - EdgeEndpointIntegrity: ONLY our intentional superseded-only target edge (`expected_sup_edge_cursor`),
    //      which migration preflight explicitly admits (`superseded_edge_endpoints >= 1`).
    let dp = inspect_data_plane_integrity(
        db,
        DataPlaneIntegrityRequestV1 {
            schema_version: 1,
            checks: vec![
                DataPlaneIntegrityCheckV1::DependencyChain,
                DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
                DataPlaneIntegrityCheckV1::ProjectionGeneration,
                DataPlaneIntegrityCheckV1::MutationReadiness,
                DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
            ],
            max_work_units: 50_000,
            max_findings: 100,
            resume_cursor: None,
            unbounded: true,
        },
    )
    .unwrap();
    let unexpected_findings: Vec<_> = dp
        .findings
        .iter()
        .filter(|f| f.write_cursor != Some(exp.expected_sup_edge_cursor as u64))
        .collect();
    assert!(
        unexpected_findings.is_empty(),
        "schema {}->41 had unexpected data-plane integrity findings: {:?}",
        exp.schema_version,
        unexpected_findings
    );

    // C. Open upgraded store and verify live reads, filtered hybrid/vector search,
    //    supersession/temporal queries, graph traversal, and actuation replay!
    //    Note: `golden-0.8.35-schema40.sqlite` carries a real pinned BGE `mean_vec` + vector
    //    equivalence baseline, so when opened with the synthetic BGE embedder (not custom),
    //    we first assert fail-closed `VectorEquivalenceMismatch` (proving mean_vec & equivalence
    //    survived 40->41), then open with `EmbedderChoice::None` for live non-embedding reads.
    let has_pinned_bge_mean = exp.schema_version == 40 && !use_custom_embedder;
    let embedder = if use_custom_embedder {
        DeterministicBgeEmbedder::custom()
    } else {
        DeterministicBgeEmbedder::default_bge()
    };
    if has_pinned_bge_mean {
        let eq_err = Engine::open_with_test_choice_and_config_for_test(
            db,
            TestEmbedderChoice::Caller(Arc::new(embedder.clone())),
            EngineConfig::default(),
        )
        .expect_err(
            "pinned BGE mean_vec on golden-40 must reject non-equivalent synthetic vectors",
        );
        assert!(
            matches!(eq_err, EngineOpenError::VectorEquivalenceMismatch { .. }),
            "expected VectorEquivalenceMismatch for synthetic embedder on pinned BGE mean_vec, got {eq_err:?}"
        );
    }
    let opened = if has_pinned_bge_mean {
        Engine::open_with_choice_and_config(db, EmbedderChoice::None, EngineConfig::default())
            .unwrap_or_else(|err| {
                panic!(
                    "open upgraded schema {}->41 (EmbedderChoice::None) failed: {err:?}",
                    exp.schema_version
                )
            })
    } else {
        Engine::open_with_test_choice_and_config_for_test(
            db,
            TestEmbedderChoice::Caller(Arc::new(embedder.clone())),
            EngineConfig::default(),
        )
        .unwrap_or_else(|err| {
            panic!("open upgraded schema {}->41 failed: {err:?}", exp.schema_version)
        })
    };
    let engine = &opened.engine;

    let integrity = engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
    assert_eq!(integrity.physical, Section::Clean);
    assert_eq!(integrity.logical, Section::Clean);
    assert_eq!(integrity.semantic, Section::Clean);

    // 1. Supersession chain (`v1 -> v2 -> v3`): current read returns ONLY v3.
    let tip = engine.read_get("chain:doc-1", &ReadView::default()).unwrap().expect("chain tip");
    assert_eq!(tip.write_cursor, exp.expected_chain_v3_cursor as u64);
    assert!(tip.body.contains(TOPIC_CHAIN_V3));

    // Historical ReadView (`include_superseded + include_out_of_window`) returns all 3 revisions.
    let all_notes_hist = engine
        .read_list(
            "note",
            &[],
            100,
            &ReadView {
                include_superseded: true,
                include_inactive: false,
                include_out_of_window: true,
                valid_as_of: None,
            },
        )
        .unwrap();
    let chain_revs: Vec<u64> = all_notes_hist
        .iter()
        .filter(|n| n.logical_id == "chain:doc-1")
        .map(|n| n.write_cursor)
        .collect();
    assert_eq!(
        chain_revs,
        vec![
            exp.expected_chain_v1_cursor as u64,
            exp.expected_chain_v2_cursor as u64,
            exp.expected_chain_v3_cursor as u64,
        ],
        "historical ReadView must return full v1->v2->v3 supersession chain"
    );

    // Temporal `valid_as_of` resolves v1 at T1 and v2 at T2 accurately.
    let at_t1 = engine
        .read_get(
            "chain:doc-1",
            &ReadView {
                include_superseded: true,
                include_inactive: false,
                include_out_of_window: false,
                valid_as_of: Some(1_700_001_500),
            },
        )
        .unwrap()
        .expect("v1 valid at T1");
    assert_eq!(at_t1.write_cursor, exp.expected_chain_v1_cursor as u64);
    let at_t2 = engine
        .read_get(
            "chain:doc-1",
            &ReadView {
                include_superseded: true,
                include_inactive: false,
                include_out_of_window: false,
                valid_as_of: Some(1_700_002_500),
            },
        )
        .unwrap()
        .expect("v2 valid at T2");
    assert_eq!(at_t2.write_cursor, exp.expected_chain_v2_cursor as u64);

    // Transaction-time `graph_expand(...with_as_of_epoch_ms(...))` on Schema 38+ resolves
    // historical commit timestamps accurately:
    // - Before v1 (`1_700_001_200_000`): `chain:doc-1` is unavailable as seed and absent from targets.
    // - At T1 (`1_700_001_500_000`): traversing `chain:seed -> chain:doc-1` yields `v1` cursor + body.
    // - At T2 (`1_700_002_500_000`): traversing `chain:seed -> chain:doc-1` yields `v2` cursor + body.
    // - At T3 (`1_700_003_500_000`): traversing `chain:seed -> chain:doc-1` yields `v3` cursor + body.
    if exp.has_commit_timestamps {
        let live_ctx = GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(
                ReadView {
                    include_superseded: false,
                    include_inactive: false,
                    include_out_of_window: true,
                    valid_as_of: None,
                },
                SearchFilter::default(),
            )
            .unwrap(),
        };
        let pre_v1_err = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("chain:doc-1")],
                    },
                    TraversalDirection::Outgoing,
                    live_ctx.clone(),
                    1,
                    10,
                    10_000,
                )
                .with_as_of_epoch_ms(1_700_001_200_000),
            )
            .expect_err("chain:doc-1 must be unavailable before v1 commit timestamp");
        assert!(
            matches!(
                pre_v1_err,
                EngineError::GraphExpansion(ref ge)
                    if ge.reason == GraphExpansionErrorReasonV1::GraphSeedUnavailable
            ),
            "expected GraphSeedUnavailable before v1 commit, got {pre_v1_err:?}"
        );
        let pre_v1_from_seed = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("chain:seed")],
                    },
                    TraversalDirection::Outgoing,
                    live_ctx.clone(),
                    1,
                    10,
                    10_000,
                )
                .with_as_of_epoch_ms(1_700_001_200_000),
            )
            .unwrap();
        assert!(
            pre_v1_from_seed.targets.is_empty(),
            "chain:seed must have zero targets before edge + v1 committed"
        );

        let hist_v1 = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("chain:seed")],
                    },
                    TraversalDirection::Outgoing,
                    live_ctx.clone(),
                    1,
                    10,
                    10_000,
                )
                .with_as_of_epoch_ms(1_700_001_500_000),
            )
            .unwrap();
        assert_eq!(hist_v1.targets.len(), 1);
        assert_eq!(hist_v1.targets[0].logical_id, "chain:doc-1");
        assert_eq!(hist_v1.targets[0].write_cursor, exp.expected_chain_v1_cursor as u64);
        assert!(
            hist_v1.targets[0].body.contains(CHAIN_V1_UNIQUE),
            "expected v1 body at T1, got: {}",
            hist_v1.targets[0].body
        );

        let hist_v2 = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("chain:seed")],
                    },
                    TraversalDirection::Outgoing,
                    live_ctx.clone(),
                    1,
                    10,
                    10_000,
                )
                .with_as_of_epoch_ms(1_700_002_500_000),
            )
            .unwrap();
        assert_eq!(hist_v2.targets.len(), 1);
        assert_eq!(hist_v2.targets[0].logical_id, "chain:doc-1");
        assert_eq!(hist_v2.targets[0].write_cursor, exp.expected_chain_v2_cursor as u64);
        assert!(
            hist_v2.targets[0].body.contains(CHAIN_V2_UNIQUE),
            "expected v2 body at T2, got: {}",
            hist_v2.targets[0].body
        );

        let hist_v3 = engine
            .graph_expand(
                &GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("chain:seed")],
                    },
                    TraversalDirection::Outgoing,
                    live_ctx,
                    1,
                    10,
                    10_000,
                )
                .with_as_of_epoch_ms(1_700_003_500_000),
            )
            .unwrap();
        assert_eq!(hist_v3.targets.len(), 1);
        assert_eq!(hist_v3.targets[0].logical_id, "chain:doc-1");
        assert_eq!(hist_v3.targets[0].write_cursor, exp.expected_chain_v3_cursor as u64);
        assert!(
            hist_v3.targets[0].body.contains(CHAIN_V3_UNIQUE),
            "expected v3 body at T3, got: {}",
            hist_v3.targets[0].body
        );
    }

    // 2. Lexical, vector-only, and hybrid search return ONLY live tip `v3` (zero v1/v2 or soft-deleted hits).
    let lex_v1 = engine.search_text_only(CHAIN_V1_UNIQUE).unwrap();
    assert!(
        lex_v1.results.is_empty(),
        "superseded v1 must not appear in lexical search: {:?}",
        lex_v1.results
    );
    let lex_v2 = engine.search_text_only(CHAIN_V2_UNIQUE).unwrap();
    assert!(
        lex_v2.results.is_empty(),
        "superseded v2 must not appear in lexical search: {:?}",
        lex_v2.results
    );
    let lex_v3 = engine.search_text_only(CHAIN_V3_UNIQUE).unwrap();
    assert_eq!(lex_v3.results.len(), 1);
    assert_eq!(lex_v3.results[0].id.value, "chain:doc-1");

    let lex_deleted = engine.search_text_only(SOFT_DELETED_CANARY).unwrap();
    assert!(
        lex_deleted.results.is_empty(),
        "soft-deleted canary must not appear in lexical search"
    );
    assert!(
        engine.read_get("erased:soft-1", &ReadView::default()).unwrap().is_none(),
        "soft-deleted node must be absent from default read_get"
    );

    // Vector-only search for v3 returns live tip with zero soft-fallback (including on
    // golden-39 default scope, which carries a superseded derived source dependency
    // `dep-alpha-beta`: under ratified 0.8.40 ADR #118 W40-1, default active-only vector
    // search succeeds without `SoftFallback { branch: Vector }` and without retired/superseded
    // leakage, and `include_superseded = true` retrieves preserved historical vectors).
    let default_scope_has_superseded_dep = exp.schema_version == 39;
    let big_val = big_attr_value();
    let mut filter_14th_and_big = SearchFilter::default();
    filter_14th_and_big.property_predicates = vec![
        PropertyPredicate::Compare {
            key: "p11_label".to_string(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String("rich-fourteen-target".to_string()),
        },
        PropertyPredicate::Compare {
            key: "p12_flag_hi".to_string(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::Bool(true),
        },
        PropertyPredicate::Compare {
            key: "p14_big_payload".to_string(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String(big_val.clone()),
        },
    ];
    if !has_pinned_bge_mean {
        engine.set_vector_stage_only_for_test(true);
        let vec_v3 = engine.search_with_limit(TOPIC_CHAIN_V3, 5).unwrap();
        assert!(
            vec_v3.soft_fallback.is_none(),
            "schema {}->42: default active-only vector search must not soft-fallback (vec_v3={vec_v3:?})",
            exp.schema_version
        );
        assert_eq!(
            vec_v3.results.first().map(|h| h.id.value.as_str()),
            Some("chain:doc-1"),
            "schema {}->42: vector search for TOPIC_CHAIN_V3 must rank chain:doc-1 #1 (vec_v3={vec_v3:?})",
            exp.schema_version
        );
        assert!(
            vec_v3.results.iter().all(|h| {
                h.write_cursor != exp.expected_chain_v1_cursor as u64
                    && h.write_cursor != exp.expected_chain_v2_cursor as u64
                    && h.id.value != "erased:soft-1"
                    && h.id.value != "beta:a"
            }),
            "vector search must exclude superseded v1/v2, soft-deleted, and out-of-scope tenant-beta rows"
        );
        let vec_v1_probe = engine.search_with_limit(TOPIC_CHAIN_V1, 5).unwrap();
        assert!(
            vec_v1_probe
                .results
                .iter()
                .all(|h| h.write_cursor != exp.expected_chain_v1_cursor as u64),
            "superseded v1 vector must never leak into live vector search"
        );

        // 3. Vector-only filtered search on > 8th Filterable attribute (`p11_label`, `p12_flag_hi`)
        //    and > 64 KiB attribute (`p14_big_payload`).
        let vec_big_hits = engine
            .search_filtered_with_limit(TOPIC_RICH_14ATTR, Some(filter_14th_and_big.clone()), 5)
            .unwrap();
        assert_eq!(
            vec_big_hits.results.len(),
            1,
            "vector-only filter on 11th/12th/14th(>64KiB) attrs must hit rich:14attr"
        );
        assert_eq!(vec_big_hits.results[0].id.value, "rich:14attr");

        if default_scope_has_superseded_dep {
            let hist_view = ReadView {
                include_superseded: true,
                include_out_of_window: true,
                ..ReadView::default()
            };
            let vec_hist = engine.search_view_with_limit(TOPIC_CHAIN_V1, &hist_view, 5).unwrap();
            assert!(
                vec_hist.soft_fallback.is_none(),
                "golden-39 migrated historical vector search must succeed without soft-fallback (vec_hist={vec_hist:?})"
            );
            assert!(
                vec_hist
                    .results
                    .iter()
                    .any(|h| h.write_cursor == exp.expected_chain_v1_cursor as u64),
                "golden-39 include_superseded=true vector search must retrieve preserved historical v1 cursor (vec_hist={vec_hist:?})"
            );
        }
        engine.set_vector_stage_only_for_test(false);
    }

    // Hybrid/filtered search verifying > 8th Filterable attr, > 64 KiB attr, nested JSON path, and numeric/bool.
    let hybrid_big =
        engine.search_filtered_with_limit(TOPIC_RICH_14ATTR, Some(filter_14th_and_big), 5).unwrap();
    assert_eq!(hybrid_big.results.len(), 1);
    assert_eq!(hybrid_big.results[0].id.value, "rich:14attr");

    let mut filter_nested_num = SearchFilter::default();
    filter_nested_num.property_predicates = vec![
        PropertyPredicate::Compare {
            key: "p02_region".to_string(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String("us-west-2".to_string()),
        },
        PropertyPredicate::Compare {
            key: "p03_score".to_string(),
            op: PropertyComparisonOp::Gt,
            value: PropertyValue::Int(50),
        },
    ];
    let nested_hits =
        engine.search_filtered_with_limit(TOPIC_RICH_14ATTR, Some(filter_nested_num), 5).unwrap();
    assert_eq!(nested_hits.results.len(), 1);
    assert_eq!(nested_hits.results[0].id.value, "rich:14attr");

    let mut filter_tel = SearchFilter::default();
    filter_tel.kind = Some("telemetry_log".to_string());
    filter_tel.property_predicates = vec![
        PropertyPredicate::Compare {
            key: "p04_ratio".to_string(),
            op: PropertyComparisonOp::Gt,
            value: PropertyValue::Float(3.0),
        },
        PropertyPredicate::Compare {
            key: "p05_active".to_string(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::Bool(false),
        },
    ];
    let tel_hits = engine.search_filtered_with_limit(TOPIC_TELEMETRY, Some(filter_tel), 5).unwrap();
    assert_eq!(tel_hits.results.len(), 1);
    assert_eq!(tel_hits.results[0].id.value, "rich:telemetry");

    // 4. Multi-hop graph traversal (`hop:a -> hop:b -> hop:c`) in default scope.
    let hops = engine
        .graph_neighbors("hop:a", 2, TraversalDirection::Outgoing, &ReadView::default(), None, None)
        .unwrap()
        .nodes;
    let hop_ids: BTreeSet<String> = hops.into_iter().map(|n| n.logical_id).collect();
    assert!(hop_ids.contains("hop:b"), "expected hop:b in 2-hop outgoing traversal: {hop_ids:?}");
    assert!(hop_ids.contains("hop:c"), "expected hop:c in 2-hop outgoing traversal: {hop_ids:?}");
    assert!(
        !hop_ids.contains("beta:a"),
        "custom scope tenant-beta must not leak into default graph"
    );
    assert!(
        !hop_ids.contains("erased:soft-1"),
        "soft-deleted node must not appear in graph traversal"
    );

    // 5. Actuation receipt live queryability & replay semantics.
    //    On golden-39 and golden-40, the HITL-3 preserved `phase = 'queued'` erasure request in
    //    default scope MUST fence `actuate` with `QueuedScopeFenced`; withdrawing that queued
    //    ticket unblocks the scope so exact replay / conflict / erased-refusal can be verified!
    let mut preserved_queued_ticket: Option<String> = None;
    if exp.schema_version >= 39 {
        let fenced = engine
            .actuate(exp.replay_batch.clone())
            .expect_err("preserved queued erasure request must fence actuate");
        assert!(
            matches!(fenced, EngineError::Maintenance(MaintenanceError::QueuedScopeFenced)),
            "expected QueuedScopeFenced on migrated queued erasure scope, got {fenced:?}"
        );
        let q_ticket: Option<String> = {
            let conn = Connection::open(db).unwrap();
            rusqlite::OptionalExtension::optional(conn.query_row(
                "SELECT ticket FROM _fathomdb_erasure_requests WHERE phase = 'queued' AND scope = '' LIMIT 1",
                [],
                |r| r.get(0),
            ))
            .unwrap()
        };
        if let Some(ticket) = q_ticket {
            engine.withdraw_queued_erasure(&ticket).unwrap();
            preserved_queued_ticket = Some(ticket);
        }
    }
    let _ = preserved_queued_ticket;

    let replayed = engine.actuate(exp.replay_batch.clone()).unwrap();
    assert_eq!(replayed.operation_id, "op-rich-committed-1");
    assert_eq!(replayed.outcome, ActuationOutcomeV1::Committed);
    assert_eq!(replayed.affected_revision_ids, vec!["rev-act-replay-1".to_string()]);
    assert_eq!(replayed.resulting_write_boundary, Some(exp.expected_chain_v3_cursor as u64));

    // Same operation_id with different body must be rejected with OperationIdConflict.
    let mut conflicting_batch = canonical_replay_actuation_batch("op-rich-committed-1");
    if let ActuationOperationV1::PutCanonicalNode(ref mut n) = conflicting_batch.operations[0] {
        n.body = "DIFFERENT_PAYLOAD_MUST_CONFLICT".to_string();
    }
    let conflict_err = engine.actuate(conflicting_batch).unwrap_err();
    assert!(
        matches!(conflict_err, EngineError::Actuation(ref a) if a.reason == ActuationErrorReason::OperationIdConflict),
        "expected OperationIdConflict for altered payload on migrated receipt, got {conflict_err:?}"
    );

    // Migrated erased receipt must refuse replay with OperationIdErased.
    let erased_err =
        engine.actuate(canonical_replay_actuation_batch("op-rich-erased-4")).unwrap_err();
    assert!(
        matches!(erased_err, EngineError::Actuation(ref a) if a.reason == ActuationErrorReason::OperationIdErased),
        "expected OperationIdErased on migrated erased receipt, got {erased_err:?}"
    );

    opened.engine.close().unwrap();

    // 6. Strict custom-scope isolation post-upgrade (`tenant-beta` on Schema 38/39/40).
    if exp.has_scoped_records {
        let beta_config =
            EngineConfig { scope_policy: ScopePolicy::single("tenant-beta"), ..Default::default() };
        let beta_opened = if has_pinned_bge_mean {
            Engine::open_with_choice_and_config(db, EmbedderChoice::None, beta_config).unwrap()
        } else {
            Engine::open_with_test_choice_and_config_for_test(
                db,
                TestEmbedderChoice::Caller(Arc::new(embedder)),
                beta_config,
            )
            .unwrap()
        };
        let beta = &beta_opened.engine;
        assert!(beta.read_get("beta:a", &ReadView::default()).unwrap().is_some());
        assert!(beta.read_get("rich:14attr", &ReadView::default()).unwrap().is_none());
        assert!(beta.read_get("chain:doc-1", &ReadView::default()).unwrap().is_none());

        let beta_hops = beta
            .graph_neighbors(
                "beta:a",
                2,
                TraversalDirection::Outgoing,
                &ReadView::default(),
                None,
                None,
            )
            .unwrap()
            .nodes;
        let beta_hop_ids: BTreeSet<String> = beta_hops.into_iter().map(|n| n.logical_id).collect();
        assert_eq!(beta_hop_ids, BTreeSet::from(["beta:b".to_string()]));

        // Scoped vector-only + filtered search finds ONLY `tenant-beta` vector (including
        // filtering on BOTH the 11th attr `p11_label` AND the > 64 KiB 14th attr `p14_big_payload`)!
        if !has_pinned_bge_mean {
            beta.set_vector_stage_only_for_test(true);
            let mut beta_filter = SearchFilter::default();
            beta_filter.property_predicates = vec![
                PropertyPredicate::Compare {
                    key: "p11_label".to_string(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String("beta-secret".to_string()),
                },
                PropertyPredicate::Compare {
                    key: "p14_big_payload".to_string(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String(big_val),
                },
            ];
            let beta_hits =
                beta.search_filtered_with_limit(TOPIC_TENANT_BETA, Some(beta_filter), 5).unwrap();
            assert_eq!(beta_hits.results.len(), 1);
            assert_eq!(beta_hits.results[0].id.value, "beta:a");
        }

        beta_opened.engine.close().unwrap();
    }
}

#[test]
fn rich_multihop_upgrade_matrix_37_38_39_40_to_41() {
    for schema_version in [37_u32, 38, 39, 40] {
        let dir = TempDir::new().unwrap();
        let db =
            copy_golden_to_temp(&dir, schema_version, &format!("rich_s{schema_version}.sqlite"));
        let exp = enrich_legacy_fixture(&db, schema_version);
        let pre_sha = sha256_file(&db);

        let backup_dir = dir.path().join(format!("backups_s{schema_version}"));
        let report = migrate_to_current(&db, &backup_dir, false).unwrap_or_else(|err| {
            panic!("migrate_to_current failed for enriched schema {schema_version} -> 41: {err:?}")
        });
        assert_eq!(report.from_version, schema_version);
        assert_eq!(report.to_version, SCHEMA_VERSION);
        assert_eq!(report.backup_sha256, pre_sha);
        assert_eq!(sha256_file(&report.backup_path), pre_sha);
        assert_eq!(
            report.preflight.dangling_edge_endpoints, 0,
            "enriched schema {schema_version} must have zero dangling edges"
        );
        assert!(
            report.preflight.superseded_edge_endpoints >= 1,
            "enriched schema {schema_version} must exercise admitted superseded-only edge endpoint"
        );
        assert!(
            report.integrity_clean(),
            "post-upgrade integrity not clean for schema {schema_version}: {:?}",
            report.integrity
        );

        verify_upgraded_rich_store(&db, &exp, false);
    }

    // Also verify Schema 40 -> 41 with a custom non-BGE embedder identity (`mean_vec = NULL`)
    // so live Path A vector-only & filtered hybrid search on 40 -> 41 (including > 8th attr
    // and > 64 KiB attr) is exercised end-to-end without real BGE weights.
    {
        let dir = TempDir::new().unwrap();
        let db = copy_golden_to_temp(&dir, 40, "rich_s40_custom_embedder.sqlite");
        {
            let conn = Connection::open(&db).unwrap();
            let custom = DeterministicBgeEmbedder::custom();
            conn.execute(
                "UPDATE _fathomdb_embedder_profiles
                 SET name = ?1, revision = ?2, mean_vec = NULL
                 WHERE profile = 'default'",
                params![custom.name, custom.revision],
            )
            .unwrap();
            conn.execute(
                "DELETE FROM _fathomdb_open_state WHERE key = 'vector_equivalence_verified_fingerprint'",
                [],
            )
            .unwrap();
            conn.execute("DELETE FROM _fathomdb_embed_probe", []).unwrap();
        }
        let exp = enrich_legacy_fixture(&db, 40);
        let backup_dir = dir.path().join("backups_s40_custom");
        let report = migrate_to_current(&db, &backup_dir, false).unwrap();
        assert_eq!(report.from_version, 40);
        assert_eq!(report.to_version, SCHEMA_VERSION);
        assert!(report.integrity_clean());
        verify_upgraded_rich_store(&db, &exp, true);
    }
}

#[test]
fn pending_erasure_queue_fails_closed_unchanged_then_succeeds_when_cleared() {
    for schema_version in [37_u32, 38, 39, 40] {
        let dir = TempDir::new().unwrap();
        let db =
            copy_golden_to_temp(&dir, schema_version, &format!("pending_s{schema_version}.sqlite"));
        let exp = enrich_legacy_fixture(&db, schema_version);

        // Inject unfinished active erasure debt (`executing` request + physical erasure root + FTS sanitation).
        let ticket = {
            let conn = Connection::open(&db).unwrap();
            let store_id: String = conn
                .query_row(
                    "SELECT value FROM _fathomdb_open_state WHERE key = '_fathomdb_erasure_store'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let key = "f".repeat(32);
            let ticket = format!("{store_id}:{key}");
            let dep_gen: i64 = conn
                .query_row(
                    "SELECT CAST(value AS INTEGER) FROM _fathomdb_open_state WHERE key = '_fathomdb_dependency_generation'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let payload = serde_json::json!({
                "version": 1,
                "metadata_budget": 1024,
                "ticket": ticket,
                "key": key,
                "selector": { "kind": "source_all_at_cut", "source_id": "src-chain" },
                "cut": exp.final_cursor,
                "scope": { "cursors": [], "sources": [], "identities": [] },
                "originals": [],
                "status": {
                    "phase": "executing",
                    "logical_state": "removed",
                    "blocker": null,
                    "service_state": "normal_with_queued_restrictions",
                    "target_count": 0
                }
            })
            .to_string();
            if schema_version <= 38 {
                conn.execute(
                    "INSERT INTO _fathomdb_erasure_requests(ticket, idempotency_key, payload)
                     VALUES (?1, ?2, ?3)",
                    params![ticket, key, payload],
                )
                .unwrap();
            } else {
                conn.execute(
                    "INSERT INTO _fathomdb_erasure_requests(ticket, idempotency_key, payload, scope)
                     VALUES (?1, ?2, ?3, '')",
                    params![ticket, key, payload],
                )
                .unwrap();
            }
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_open_state(key, value)
                 VALUES ('_fathomdb_fts_sanitation', '{\"version\":1,\"phase\":\"cleaning\",\"family\":0,\"started\":true}')",
                [],
            )
            .unwrap();
            let root_json = serde_json::json!({
                "ticket": ticket,
                "version": 2,
                "retry": "0".repeat(64),
                "cursors": [],
                "vectors": [],
                "boundary": exp.final_cursor,
                "generation": dep_gen,
                "closures": [],
                "safe_boundary": exp.final_cursor,
                "denied_sources": ["a".repeat(64)],
                "denied_identities": [],
                "redacted": false,
                "blocker": null
            })
            .to_string();
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_open_state(key, value)
                 VALUES ('_fathomdb_physical_erasure', ?1)",
                [root_json],
            )
            .unwrap();
            ticket
        };

        let sha_blocked = sha256_file(&db);
        let backup_dir = dir.path().join("backups");
        let err = migrate_to_current(&db, &backup_dir, false)
            .expect_err("pending erasure must fail closed pre-migration");
        assert_eq!(
            err.code,
            MigrateErrorCode::PendingErasure,
            "schema {schema_version}: expected PendingErasure, got {err:?}"
        );
        assert_eq!(
            sha256_file(&db),
            sha_blocked,
            "pending erasure refusal must leave schema {schema_version} DB byte-identical"
        );
        assert!(
            !backup_dir.exists() || fs::read_dir(&backup_dir).unwrap().count() == 0,
            "pending erasure refusal must not create backups"
        );

        // Mark erasure complete / sanitation clean, then retry migration -> must succeed cleanly!
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM _fathomdb_erasure_requests WHERE ticket = ?1", [&ticket])
                .unwrap();
            conn.execute(
                "DELETE FROM _fathomdb_open_state WHERE key = '_fathomdb_physical_erasure'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_open_state(key, value)
                 VALUES ('_fathomdb_fts_sanitation', '{\"version\":1,\"phase\":\"clean\",\"family\":4,\"started\":false}')",
                [],
            )
            .unwrap();
        }

        let report = migrate_to_current(&db, &backup_dir, false)
            .expect("upgrade must succeed once pending erasure debt is cleared");
        assert_eq!(report.from_version, schema_version);
        assert_eq!(report.to_version, SCHEMA_VERSION);
        assert!(report.integrity_clean());
        verify_upgraded_rich_store(&db, &exp, false);
    }
}

#[test]
fn sdk_h2_carveout_refuses_all_legacy_schemas_without_mutating_bytes() {
    for schema_version in [37_u32, 38, 39, 40] {
        let dir = TempDir::new().unwrap();
        let db = copy_golden_to_temp(&dir, schema_version, &format!("h2_s{schema_version}.sqlite"));
        let _exp = enrich_legacy_fixture(&db, schema_version);
        let sha_before = sha256_file(&db);
        let backup_dir = dir.path().join("sdk_backups");

        let err = Engine::open_with_choice_config_create_and_migrate(
            &db,
            EmbedderChoice::None,
            EngineConfig::default(),
            false,
            true,
            Some(backup_dir.clone()),
        )
        .expect_err("ADR-0.8.36 #105 H2: SDK migrate=true must refuse < 41 -> 41");
        assert!(
            matches!(
                err,
                EngineOpenError::IncompatibleSchemaVersion { seen, supported }
                    if seen == schema_version && supported == SCHEMA_VERSION
            ),
            "expected IncompatibleSchemaVersion({schema_version}/{SCHEMA_VERSION}), got {err:?}"
        );
        assert_eq!(
            sha256_file(&db),
            sha_before,
            "H2 SDK refusal must leave schema {schema_version} DB byte-identical"
        );
        assert!(
            !backup_dir.exists() || fs::read_dir(&backup_dir).unwrap().count() == 0,
            "H2 SDK refusal must not write backups"
        );
    }
}

#[test]
fn mid_chain_step41_fault_rolls_back_cleanly_and_resumes_to_schema_41() {
    // 1. Multi-hop 37 -> 41 with injected fault at Step 41 (S41-PATH-A-VECTOR):
    //    Steps 38, 39, 40 commit; Step 41 aborts cleanly leaving DB consistent at Schema 40
    //    with `vector_default` intact; subsequent resume finishes 40 -> 41 cleanly.
    {
        let dir = TempDir::new().unwrap();
        let db = copy_golden_to_temp(&dir, 37, "fault_37_to_41.sqlite");
        let exp = enrich_legacy_fixture(&db, 37);
        let pre_sha = sha256_file(&db);
        let backup_dir = dir.path().join("backups_fault");

        arm_migrate_before_version_stamp_hook_for_test(&db, 41, || {
            Err("injected Step 41 fault after Path A packing".to_string())
        });
        let err = migrate_to_current(&db, &backup_dir, false)
            .expect_err("injected Step 41 fault must fail closed");
        assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
        assert_eq!(err.seen_version, Some(37));
        assert_eq!(err.failed_step.as_deref(), Some("S41-PATH-A-VECTOR"));
        let done_vers: Vec<u32> = err.completed_steps.iter().map(|s| s.to_version).collect();
        assert_eq!(done_vers, vec![38, 39, 40]);
        assert_eq!(err.backup_sha256.as_deref(), Some(pre_sha.as_str()));
        assert_eq!(sha256_file(err.backup_path.as_ref().unwrap()), pre_sha);

        {
            let conn = Connection::open(&db).unwrap();
            let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(uv, 40, "aborted Step 41 must roll back to Schema 40");
            let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
            assert_eq!(ic, "ok");
            let vec0_still_present: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='vector_default'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(vec0_still_present, 1, "rolled-back Step 41 must retain vector_default");
        }

        // Resume finishes 40 -> 41 and preserves full ledger history [38, 39, 40, 41].
        let backup_resume = dir.path().join("backups_resume");
        let report = migrate_to_current(&db, &backup_resume, false)
            .expect("resumed 40 -> 41 migration must succeed");
        assert_eq!(report.from_version, 40);
        assert_eq!(report.to_version, SCHEMA_VERSION);
        assert!(report.integrity_clean());
        verify_upgraded_rich_store(&db, &exp, false);
    }

    // 2. Single-hop 40 -> 41 with injected fault at Step 41 leaves Schema 40 byte-consistent
    //    and pre-upgrade backup byte-identical.
    {
        let dir = TempDir::new().unwrap();
        let db = copy_golden_to_temp(&dir, 40, "fault_40_to_41.sqlite");
        let exp = enrich_legacy_fixture(&db, 40);
        let pre_sha = sha256_file(&db);
        let backup_dir = dir.path().join("backups_40_fault");

        arm_migrate_before_version_stamp_hook_for_test(&db, 41, || {
            Err("injected Step 41 fault on single-hop 40->41".to_string())
        });
        let err = migrate_to_current(&db, &backup_dir, false).unwrap_err();
        assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
        assert_eq!(err.seen_version, Some(40));
        assert_eq!(err.failed_step.as_deref(), Some("S41-PATH-A-VECTOR"));
        assert!(err.completed_steps.is_empty());
        assert_eq!(sha256_file(err.backup_path.as_ref().unwrap()), pre_sha);

        let backup_resume = dir.path().join("backups_40_resume");
        let report = migrate_to_current(&db, &backup_resume, false).unwrap();
        assert_eq!(report.from_version, 40);
        assert_eq!(report.to_version, SCHEMA_VERSION);
        assert!(report.integrity_clean());
        verify_upgraded_rich_store(&db, &exp, false);
    }
}

#[test]
fn day2_lifecycle_parity_on_upgraded_37_to_41_and_39_to_41_stores() {
    const DAY2_HUGE_ATTR: &str = "p16_day2_huge";
    for schema_version in [37_u32, 39] {
        let dir = TempDir::new().unwrap();
        let db =
            copy_golden_to_temp(&dir, schema_version, &format!("day2_s{schema_version}.sqlite"));
        let embedder = if schema_version == 39 {
            // golden-39 carries real-BGE probe refs; align profile + clear real-BGE probes so
            // our deterministic in-process embedder captures consistent probes across export/import.
            let custom = DeterministicBgeEmbedder::custom();
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE _fathomdb_embedder_profiles SET name = ?1, revision = ?2, mean_vec = NULL WHERE profile = 'default'",
                params![custom.name, custom.revision],
            )
            .unwrap();
            conn.execute("DELETE FROM _fathomdb_embed_probe", []).unwrap();
            conn.execute(
                "DELETE FROM _fathomdb_open_state WHERE key = 'vector_equivalence_verified_fingerprint'",
                [],
            )
            .unwrap();
            custom
        } else {
            DeterministicBgeEmbedder::default_bge()
        };
        let exp = enrich_legacy_fixture(&db, schema_version);
        let backup_dir = dir.path().join("migrate_backups");
        let report = migrate_to_current(&db, &backup_dir, false).unwrap();
        assert!(report.integrity_clean());

        let opened = Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(embedder.clone())),
            EngineConfig::default(),
        )
        .unwrap();
        let engine = Arc::new(opened.engine);

        // 1. Register an additional 15th & 16th Filterable projection post-upgrade and ingest
        //    new records carrying 16 Filterable attributes + a 72 KiB attribute payload!
        let make_filterable = |name: &str| ProjectionSpec {
            name: name.to_string(),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        };
        if schema_version == 39 {
            // HITL-3: golden-39 carries a preserved `phase = 'queued'` erasure request which
            // MUST fence admin mutations until completed via Slice 52 explicit maintenance!
            let fenced = engine
                .configure_projections(
                    &[make_filterable("p15_day2_tag"), make_filterable("p16_day2_huge")],
                    &[],
                )
                .expect_err("migrated queued erasure request must fence configure_projections");
            assert!(
                matches!(fenced, EngineError::Maintenance(MaintenanceError::QueuedScopeFenced)),
                "expected QueuedScopeFenced, got {fenced:?}"
            );
            let migrated_ticket: String = {
                let conn = Connection::open(&db).unwrap();
                conn.query_row(
                    "SELECT ticket FROM _fathomdb_erasure_requests WHERE phase = 'queued' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
            };
            let mut maint = engine.begin_erasure_maintenance(5_000).unwrap();
            let res = maint.complete_physical_erasure(&migrated_ticket).unwrap();
            assert!(
                matches!(res, CleanupResult::Complete { .. }),
                "expected migrated queued erasure to complete cleanly, got {res:?}"
            );
            maint.close().unwrap();
            assert_eq!(
                engine.physical_erasure_status(&migrated_ticket).unwrap().unwrap().phase,
                ErasurePhase::Complete
            );
        }
        engine
            .configure_projections(
                &[make_filterable("p15_day2_tag"), make_filterable("p16_day2_huge")],
                &[],
            )
            .unwrap();

        let huge_day2 = day2_big_attr_value();
        let mut day2_props = PropertyMap::new();
        day2_props.insert("p01_tier".into(), PropertyValue::String("diamond".into()));
        day2_props.insert("p03_score".into(), PropertyValue::Int(95));
        day2_props.insert("p04_ratio".into(), PropertyValue::Float(0.99));
        day2_props.insert("p05_active".into(), PropertyValue::Bool(true));
        day2_props.insert("p06_owner".into(), PropertyValue::String("day2-ops".into()));
        day2_props.insert("p07_env".into(), PropertyValue::String("prod".into()));
        day2_props.insert("p08_group".into(), PropertyValue::String("day2-grp".into()));
        day2_props.insert("p09_cluster".into(), PropertyValue::String("cluster-south".into()));
        day2_props.insert("p10_shard".into(), PropertyValue::String("shard-16".into()));
        day2_props.insert("p11_label".into(), PropertyValue::String("day2-live".into()));
        day2_props.insert("p12_flag_hi".into(), PropertyValue::Bool(true));
        day2_props.insert("p13_rank".into(), PropertyValue::Int(1));
        day2_props.insert("p14_big_payload".into(), PropertyValue::String(big_attr_value()));
        day2_props.insert("p15_day2_tag".into(), PropertyValue::String("post-upgrade-v41".into()));
        day2_props.insert("p16_day2_huge".into(), PropertyValue::String(huge_day2.clone()));

        engine
            .write(&[
                PreparedWrite::Node {
                    kind: "domain_fact".into(),
                    body: format!(
                        r#"{{"text":"{TOPIC_DAY2_NEW} day2 record v1","meta":{{"region":"ap-northeast-1"}}}}"#
                    ),
                    source_id: SourceId::new("src-day2-keep").unwrap(),
                    logical_id: Some("day2:rec-1".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(day2_props.clone()),
                },
                PreparedWrite::Node {
                    kind: "note".into(),
                    body: format!("{TOPIC_DAY2_ERASE} secret day2 record {DAY2_ERASE_CANARY}"),
                    source_id: SourceId::new("src-day2-erase").unwrap(),
                    logical_id: Some("day2:erase-me".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
            ])
            .unwrap();
        engine.drain(10_000).unwrap();

        // Verify filtered hybrid search matches the newly ingested record on BOTH the 15th/16th
        // attributes AND the 72 KiB payload!
        let mut day2_filter = SearchFilter::default();
        day2_filter.property_predicates = vec![
            PropertyPredicate::Compare {
                key: "p15_day2_tag".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("post-upgrade-v41".into()),
            },
            PropertyPredicate::Compare {
                key: DAY2_HUGE_ATTR.into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String(huge_day2.clone()),
            },
        ];
        let hits = engine.search_filtered_with_limit(TOPIC_DAY2_NEW, Some(day2_filter), 5).unwrap();
        assert_eq!(hits.results.len(), 1);
        assert_eq!(hits.results[0].id.value, "day2:rec-1");

        // 2. Supersede a PRE-UPGRADE record (`chain:doc-1` -> v4) AND supersede a POST-UPGRADE
        //    record (`day2:rec-1` -> v2); verify both current and historical views!
        let mut day2_props_v2 = day2_props;
        day2_props_v2
            .insert("p15_day2_tag".into(), PropertyValue::String("post-upgrade-v41-rev2".into()));
        engine
            .write(&[
                PreparedWrite::Node {
                    kind: "note".into(),
                    body: format!("{TOPIC_CHAIN_V3} superseded pre-upgrade record now at rev4"),
                    source_id: SourceId::new("src-chain").unwrap(),
                    logical_id: Some("chain:doc-1".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "domain_fact".into(),
                    body: format!(
                        r#"{{"text":"{TOPIC_DAY2_NEW} day2 record v2 tip","meta":{{"region":"ap-northeast-1"}}}}"#
                    ),
                    source_id: SourceId::new("src-day2-keep").unwrap(),
                    logical_id: Some("day2:rec-1".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(day2_props_v2),
                },
            ])
            .unwrap();
        engine.drain(10_000).unwrap();

        let chain_v4 = engine.read_get("chain:doc-1", &ReadView::default()).unwrap().unwrap();
        assert!(chain_v4.body.contains("rev4"));
        assert!(chain_v4.write_cursor > exp.expected_chain_v3_cursor as u64);

        let chain_hist = engine
            .read_list(
                "note",
                &[],
                100,
                &ReadView {
                    include_superseded: true,
                    include_inactive: false,
                    include_out_of_window: true,
                    valid_as_of: None,
                },
            )
            .unwrap();
        let chain_count = chain_hist.iter().filter(|n| n.logical_id == "chain:doc-1").count();
        assert_eq!(chain_count, 4, "expected v1->v2->v3->v4 chain across pre- and post-upgrade");

        // Verify post-upgrade record `day2:rec-1` supersession (`v1 -> v2`): current read & search
        // see ONLY v2, while historical `ReadView` sees both v1 and v2.
        let day2_tip = engine.read_get("day2:rec-1", &ReadView::default()).unwrap().unwrap();
        assert!(day2_tip.body.contains("day2 record v2 tip"));
        let day2_hist = engine
            .read_list(
                "domain_fact",
                &[],
                100,
                &ReadView {
                    include_superseded: true,
                    include_inactive: false,
                    include_out_of_window: true,
                    valid_as_of: None,
                },
            )
            .unwrap();
        let day2_revs: Vec<_> = day2_hist.iter().filter(|n| n.logical_id == "day2:rec-1").collect();
        assert_eq!(day2_revs.len(), 2, "expected v1->v2 history for post-upgrade day2:rec-1");
        assert!(day2_revs.iter().any(|n| n.body.contains("day2 record v1")));
        assert!(day2_revs.iter().any(|n| n.body.contains("day2 record v2 tip")));

        // 3. Physically erase/excise a pre-upgrade record AND a post-upgrade record!
        if schema_version == 37 {
            // Autonomous policy: exercise `erase_source` (erasing pre-upgrade `src-chain`
            // and post-upgrade `src-day2-erase`) AND `transition(Deleted) + purge`!
            let r_pre = engine.erase_source("src-chain").unwrap();
            assert!(r_pre.nodes_excised >= 4);
            let r_post = engine.erase_source("src-day2-erase").unwrap();
            assert_eq!(r_post.nodes_excised, 1);

            // Soft-delete & purge pre-upgrade `rich:telemetry`.
            engine.transition("rich:telemetry", LifecycleState::Deleted, None).unwrap();
            engine.purge("rich:telemetry").unwrap();

            // Verify zero residual reads/lexical/vector hits for erased pre- & post-upgrade records.
            assert!(engine.read_get("chain:doc-1", &ReadView::default()).unwrap().is_none());
            assert!(engine.read_get("day2:erase-me", &ReadView::default()).unwrap().is_none());
            assert!(engine.read_get("rich:telemetry", &ReadView::default()).unwrap().is_none());
            assert!(engine.search_text_only(DAY2_ERASE_CANARY).unwrap().results.is_empty());
            assert!(engine.search_text_only(CHAIN_V3_UNIQUE).unwrap().results.is_empty());
        } else {
            // Schema 39 -> 41 has `explicit_maintenance` policy: exercise Slice 52 bounded
            // maintenance queue (`begin_erasure_maintenance` -> `queue_physical_erasure` ->
            // `complete_physical_erasure`) on BOTH a pre-upgrade source (`src-chain`) AND a
            // post-upgrade source (`src-day2-erase`)!
            let mut maint = engine.begin_erasure_maintenance(5_000).unwrap();
            let mut completed_tickets = Vec::new();
            for (src, key) in [
                ("src-chain", "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1"),
                ("src-day2-erase", "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2"),
            ] {
                let ticket = match maint
                    .queue_physical_erasure(
                        PhysicalErasureSelector::SourceAllAtCut { source_id: src.to_string() },
                        key,
                    )
                    .unwrap()
                {
                    QueueResult::Accepted { ticket, .. } => ticket,
                    other => panic!("expected Accepted for {src}, got {other:?}"),
                };
                let res = maint.complete_physical_erasure(&ticket).unwrap();
                assert!(
                    matches!(res, CleanupResult::Complete { .. }),
                    "expected CleanupResult::Complete for {src}, got {res:?}"
                );
                completed_tickets.push(ticket);
            }
            maint.close().unwrap();
            for ticket in completed_tickets {
                assert_eq!(
                    engine.physical_erasure_status(&ticket).unwrap().unwrap().phase,
                    ErasurePhase::Complete
                );
            }

            assert!(engine.read_get("chain:doc-1", &ReadView::default()).unwrap().is_none());
            assert!(engine.read_get("day2:erase-me", &ReadView::default()).unwrap().is_none());
            assert!(engine.search_text_only(DAY2_ERASE_CANARY).unwrap().results.is_empty());
        }

        // Verify raw file has ZERO bytes of the physically erased post-upgrade canary after checkpoint.
        let hot_backup_path = dir.path().join(format!("hot_backup_s{schema_version}.sqlite"));
        let backup_rep = engine.backup(&hot_backup_path).unwrap();
        assert!(backup_rep.bytes > 0);
        engine.close().unwrap();

        let db_bytes = fs::read(&db).unwrap();
        assert!(
            !db_bytes.windows(DAY2_ERASE_CANARY.len()).any(|w| w == DAY2_ERASE_CANARY.as_bytes()),
            "physically erased canary must not survive in upgraded DB bytes"
        );
        // Verify zero residual canonical or Path A vector rows for physically erased sources.
        {
            let conn = Connection::open(&db).unwrap();
            let residual_nodes: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM canonical_nodes WHERE source_id IN ('src-chain', 'src-day2-erase')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(residual_nodes, 0, "erased sources must leave zero canonical_nodes rows");
            let orphan_vec_locs: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM _fathomdb_vector_row_loc l
                     LEFT JOIN _fathomdb_vector_rows r ON r.rowid = l.rowid
                     WHERE r.rowid IS NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(orphan_vec_locs, 0, "erasure must leave zero orphan Path A vector rows");
        }

        // 4. Verify hot backup opens cleanly with full integrity and live Day-2 data.
        {
            let bak_opened = Engine::open_with_test_choice_and_config_for_test(
                &hot_backup_path,
                TestEmbedderChoice::Caller(Arc::new(embedder.clone())),
                EngineConfig::default(),
            )
            .unwrap();
            let bak_ic =
                bak_opened.engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
            assert_eq!(bak_ic.physical, Section::Clean);
            assert_eq!(bak_ic.logical, Section::Clean);
            assert_eq!(bak_ic.semantic, Section::Clean);
            let rec =
                bak_opened.engine.read_get("day2:rec-1", &ReadView::default()).unwrap().unwrap();
            assert!(rec.body.contains("day2 record v2 tip"));
            bak_opened.engine.close().unwrap();
        }

        // 5. Run `logical-export/v2` (with vectors + audit) and `import_logical_archive_v2`
        //    (reusing vectors), then reopen and verify full integrity + filtered search + actuation receipts!
        let export_dir = dir.path().join(format!("export_v2_s{schema_version}"));
        let export_rep = export_logical_archive_v2(
            &db,
            &export_dir,
            LogicalExportV2Options { include_vectors: true, include_audit: true },
        )
        .unwrap();
        assert!(export_rep.file_count > 0);
        assert!(export_rep.total_bytes > 0);

        let reimported_db = dir.path().join(format!("reimported_s{schema_version}.sqlite"));
        let import_rep = import_logical_archive_v2(
            &export_dir,
            &reimported_db,
            LogicalImportV2Options {
                reuse_vectors: true,
                expected_embedder: Some(embedder.identity()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(import_rep.reused_vectors);
        assert!(import_rep.vector_count > 0);

        let imp_opened = Engine::open_with_test_choice_and_config_for_test(
            &reimported_db,
            TestEmbedderChoice::Caller(Arc::new(embedder)),
            EngineConfig::default(),
        )
        .unwrap();
        let imp_ic = imp_opened.engine.check_integrity(CheckIntegrityOpts { full: true }).unwrap();
        assert_eq!(imp_ic.physical, Section::Clean);
        assert_eq!(imp_ic.logical, Section::Clean);
        assert_eq!(imp_ic.semantic, Section::Clean);

        // Verify filtered search on the 16th (>64 KiB) attribute works on the re-imported store!
        let mut imp_filter = SearchFilter::default();
        imp_filter.property_predicates = vec![
            PropertyPredicate::Compare {
                key: "p15_day2_tag".into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("post-upgrade-v41-rev2".into()),
            },
            PropertyPredicate::Compare {
                key: DAY2_HUGE_ATTR.into(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String(huge_day2),
            },
        ];
        let imp_hits = imp_opened
            .engine
            .search_filtered_with_limit(TOPIC_DAY2_NEW, Some(imp_filter), 5)
            .unwrap();
        assert_eq!(imp_hits.results.len(), 1);
        assert_eq!(imp_hits.results[0].id.value, "day2:rec-1");

        // Verify migrated actuation receipt survived logical-export/v2 + import and still replays!
        let imp_replayed = imp_opened.engine.actuate(exp.replay_batch.clone()).unwrap();
        assert_eq!(imp_replayed.outcome, ActuationOutcomeV1::Committed);
        assert_eq!(imp_replayed.operation_id, "op-rich-committed-1");

        imp_opened.engine.close().unwrap();

        let imp_dp = inspect_data_plane_integrity(
            &reimported_db,
            DataPlaneIntegrityRequestV1::all(10_000, 100).unwrap().with_unbounded(true),
        )
        .unwrap();
        let unexpected_imp_dp: Vec<_> = imp_dp
            .findings
            .iter()
            .filter(|f| f.write_cursor != Some(exp.expected_sup_edge_cursor as u64))
            .collect();
        assert!(
            unexpected_imp_dp.is_empty(),
            "reimported DB had unexpected integrity findings: {:?}",
            unexpected_imp_dp
        );
    }
}

#[test]
fn dirty_normal_write_fts_sanitation_is_admitted_and_cleaned_by_migrate() {
    let dir = TempDir::new().unwrap();
    let db = copy_golden_to_temp(&dir, 39, "dirty-fts-39.sqlite");
    // Simulate a normal-write 0.8.32 store: `_fathomdb_fts_sanitation.phase = "dirty"`,
    // zero owed closures, zero root debt, zero active requests.
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) \
             VALUES ('_fathomdb_fts_sanitation', '{\"version\":1,\"phase\":\"dirty\",\"family\":0,\"started\":false}')",
            [],
        )
        .unwrap();
    }

    // Preflight plan and offline migrate must both succeed without PendingErasure.
    let plan = fathomdb_engine::plan_migration_chain(&db)
        .expect("normal-write dirty FTS must pass preflight");
    assert_eq!(plan.from_version, 39);
    assert_eq!(plan.to_version, SCHEMA_VERSION);

    let backup_dir = dir.path().join("backups");
    let report = migrate_to_current(&db, &backup_dir, false)
        .expect("normal-write dirty FTS must migrate cleanly");
    assert_eq!(report.from_version, 39);
    assert_eq!(report.to_version, SCHEMA_VERSION);

    // Post-migrate FTS sanitation state must be clean (`phase == "clean"`).
    let conn = Connection::open(&db).unwrap();
    let fts_raw: String = conn
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key = '_fathomdb_fts_sanitation'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let fts_json: serde_json::Value = serde_json::from_str(&fts_raw).unwrap();
    assert_eq!(
        fts_json.get("phase").and_then(|v| v.as_str()),
        Some("clean"),
        "migrate must leave normal-write dirty FTS sanitized as clean: {fts_raw}"
    );
}
