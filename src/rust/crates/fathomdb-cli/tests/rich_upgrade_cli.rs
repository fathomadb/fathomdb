//! End-to-end CLI & SDK rich multi-hop upgrade path tests (`37/38/39/40 -> 41`).
//!
//! Covers:
//! 1. Single-command `fathomdb migrate` across enriched legacy stores (`37 -> 41`, `38 -> 41`,
//!    `39 -> 41`, `40 -> 41`) carrying actuation receipts (all 4 outcomes + source refs + scoped
//!    PKs), > 8 `Filterable` node projections, > 64 KiB attribute payloads, 3-step supersession
//!    chains, and multi-hop graphs — verifying complete ordered `_fathomdb_schema_migrations`
//!    history, `fathomdb doctor check-integrity --full`, `fathomdb doctor data-plane-integrity`,
//!    `PRAGMA integrity_check`, Path A attr digest/materialization, and 100% receipt fidelity.
//! 2. Pre-migration pending erasure fail-closed refusal (exit 70, exact SHA-256 unchanged,
//!    zero backups), retry success once cleared, and `fathomdb migrate --restore` byte-identical
//!    snapshot restoration.
//! 3. `ADR-0.8.36 #105` `H2` SDK carve-out via `fathomdb_sdk::Engine::open(..., with_migrate(...))`
//!    refusing `< 41 -> 41` (`37..=40`) with zero byte mutation (exact SHA-256 unchanged).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::{params, Connection};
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

const CLI_BIG_ATTR_LEN: usize = 70_000;

const TWELVE_FILTERABLE_PROJS: &[(&str, Option<&str>)] = &[
    ("c01_tier", None),
    ("c02_region", Some(r#"["meta","region"]"#)),
    ("c03_score", None),
    ("c04_ratio", None),
    ("c05_flag", None),
    ("c06_owner", None),
    ("c07_env", None),
    ("c08_group", None),
    ("c09_cluster", None),
    ("c10_shard", None),
    ("c11_label", None),
    ("c12_big_payload", None),
];

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn dir_file_count(path: &Path) -> usize {
    if !path.exists() {
        return 0;
    }
    fs::read_dir(path).unwrap().count()
}

fn big_attr_payload() -> String {
    let prefix = "cli-big-attr-v1:";
    let mut s = String::with_capacity(CLI_BIG_ATTR_LEN);
    s.push_str(prefix);
    while s.len() < CLI_BIG_ATTR_LEN {
        s.push('K');
    }
    s
}

fn golden_info(schema_version: u32) -> (&'static str, &'static str) {
    match schema_version {
        37 => ("golden-0.8.30-schema37.sqlite", GOLDEN_SCHEMA_37_SHA256),
        38 => ("golden-0.8.31-schema38.sqlite", GOLDEN_SCHEMA_38_SHA256),
        39 => ("golden-0.8.32-schema39.sqlite", GOLDEN_SCHEMA_39_SHA256),
        40 => ("golden-0.8.35-schema40.sqlite", GOLDEN_SCHEMA_40_SHA256),
        other => panic!("unsupported legacy golden schema version: {other}"),
    }
}

/// Copy a tracked golden fixture to `TempDir` and verify its checksum.
/// Never opens or mutates `dev/fixtures/*.sqlite` in place.
fn copy_golden_to_temp(dir: &TempDir, schema_version: u32, name: &str) -> PathBuf {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Performance)
        .expect("configure runtime");
    let (file_name, expected_sha) = golden_info(schema_version);
    let src =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../dev/fixtures").join(file_name);
    let dst = dir.path().join(name);
    fs::copy(&src, &dst)
        .unwrap_or_else(|err| panic!("copy {} -> {}: {err}", src.display(), dst.display()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dst, fs::Permissions::from_mode(0o644)).unwrap();
    }
    assert_eq!(sha256_file(&dst), expected_sha, "golden checksum mismatch for {file_name}");
    dst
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

fn transition_serving_projection_generation(conn: &Connection, schema_version: u32) {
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

struct CliRichExpectations {
    expected_receipts: i64,
    expected_source_refs: i64,
    has_existing_node_vectors: bool,
}

/// Enrich a copied legacy fixture (`37`, `38`, `39`, or `40`) with actuation receipts,
/// more than 8 Filterable projections, a > 64 KiB attribute payload, and a 3-step supersession
/// chain using pure SQLite DDL matching that exact legacy schema version.
fn enrich_cli_legacy_fixture(db_path: &Path, schema_version: u32) -> CliRichExpectations {
    let conn = Connection::open(db_path).expect("open copied legacy db");
    let existing_node_vecs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_vector_rows WHERE kind != 'edge_fact'",
            [],
            |r| r.get(0),
        )
        .unwrap();

    // 1. Register 12 Filterable node projections (> 8 legacy vec0 cap).
    for (name, source_json) in TWELVE_FILTERABLE_PROJS {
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

    // 2. Attach all 12 attributes (including > 64 KiB `c12_big_payload` and nested `meta.region`)
    //    onto an existing live vectorized node (on Schema 38/40) or a fresh non-vectorized kind node
    //    so Path A `40 -> 41` backfills > 8 attrs & > 64 KiB payload into `_fathomdb_vector_chunk_attrs`!
    let big_val = big_attr_payload();
    if existing_node_vecs > 0 {
        let target_cursor: i64 = conn
            .query_row(
                "SELECT vr.write_cursor FROM _fathomdb_vector_rows vr
                 JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor
                 WHERE vr.kind != 'edge_fact'
                   AND cn.superseded_at IS NULL
                   AND cn.state = 'active'
                   AND NOT EXISTS (
                       SELECT 1 FROM _fathomdb_artifact_revisions ar
                       JOIN _fathomdb_source_links sl
                         ON sl.artifact_revision_id = ar.revision_id
                       WHERE ar.artifact_class = 'node' AND ar.write_cursor = vr.write_cursor
                   )
                 ORDER BY vr.write_cursor ASC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // Ensure `target_cursor`'s body carries nested `{"meta": {"region": "cli-west-2"}}` so
        // `c02_region` (`["meta","region"]`) is extracted and backfilled into Path A chunk attrs,
        // keeping `search_index`, `search_index_v2`, and `_fathomdb_vector_spans` byte-exact.
        let (existing_body, existing_kind): (String, String) = conn
            .query_row(
                "SELECT body, kind FROM canonical_nodes WHERE write_cursor = ?1",
                [target_cursor],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let updated_body = match serde_json::from_str::<Value>(&existing_body) {
            Ok(Value::Object(mut obj)) => {
                obj.insert("meta".to_string(), serde_json::json!({ "region": "cli-west-2" }));
                Value::Object(obj).to_string()
            }
            _ => serde_json::json!({
                "text": existing_body,
                "meta": { "region": "cli-west-2" }
            })
            .to_string(),
        };
        conn.execute(
            "UPDATE canonical_nodes SET body = ?1 WHERE write_cursor = ?2",
            params![updated_body, target_cursor],
        )
        .unwrap();
        conn.execute("DELETE FROM search_index WHERE write_cursor = ?1", [target_cursor]).unwrap();
        conn.execute(
            "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, ?2, ?3, ?1)",
            params![target_cursor, updated_body, existing_kind],
        )
        .unwrap();
        conn.execute("DELETE FROM search_index_v2 WHERE write_cursor = ?1", [target_cursor])
            .unwrap();
        conn.execute(
            "INSERT INTO search_index_v2(kind, body, status, write_cursor) VALUES (?1, ?2, '', ?3)",
            params![existing_kind, updated_body, target_cursor],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_spans
             SET body_length = ?1,
                 byte_end = CASE WHEN byte_end IS NOT NULL THEN ?1 ELSE NULL END
             WHERE write_cursor = ?2",
            params![updated_body.len() as i64, target_cursor],
        )
        .unwrap();

        let props_json = serde_json::json!({
            "c01_tier": "gold-cli",
            "c03_score": 77,
            "c04_ratio": 0.875,
            "c05_flag": true,
            "c06_owner": "cli-ops",
            "c07_env": "staging",
            "c08_group": "cli-grp",
            "c09_cluster": "cli-north",
            "c10_shard": "cli-shard-10",
            "c11_label": "cli-eleven-label",
            "c12_big_payload": big_val,
        })
        .to_string();
        // Merge with any existing properties on the target row so pre-existing projections stay valid.
        let existing_props_raw: Option<String> = conn
            .query_row(
                "SELECT properties FROM canonical_nodes WHERE write_cursor = ?1",
                [target_cursor],
                |r| r.get(0),
            )
            .unwrap();
        let merged_props = if let Some(raw) = existing_props_raw {
            let mut base_map: serde_json::Map<String, Value> = serde_json::from_str(&raw).unwrap();
            let extra_map: serde_json::Map<String, Value> =
                serde_json::from_str(&props_json).unwrap();
            for (k, v) in extra_map {
                base_map.insert(k, v);
            }
            serde_json::Value::Object(base_map).to_string()
        } else {
            props_json
        };
        conn.execute(
            "UPDATE canonical_nodes SET properties = ?1 WHERE write_cursor = ?2",
            params![merged_props, target_cursor],
        )
        .unwrap();
        for (name, eav, vtype, tval, nval, bval) in [
            ("c01_tier", "gold-cli", "string", Some("gold-cli"), None, None),
            ("c02_region", "cli-west-2", "string", Some("cli-west-2"), None, None),
            ("c03_score", "77", "integer", None, Some(77.0), None),
            ("c04_ratio", "0.875", "float", None, Some(0.875), None),
            ("c05_flag", "true", "boolean", None, None, Some(1)),
            ("c06_owner", "cli-ops", "string", Some("cli-ops"), None, None),
            ("c07_env", "staging", "string", Some("staging"), None, None),
            ("c08_group", "cli-grp", "string", Some("cli-grp"), None, None),
            ("c09_cluster", "cli-north", "string", Some("cli-north"), None, None),
            ("c10_shard", "cli-shard-10", "string", Some("cli-shard-10"), None, None),
            ("c11_label", "cli-eleven-label", "string", Some("cli-eleven-label"), None, None),
            ("c12_big_payload", big_val.as_str(), "string", Some(big_val.as_str()), None, None),
        ] {
            conn.execute(
                "INSERT OR REPLACE INTO canonical_attributes(write_cursor, attr_name, attr_value)
                 VALUES (?1, ?2, ?3)",
                params![target_cursor, name, eav],
            )
            .unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO canonical_property_values(
                    entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val
                 ) VALUES ('node', ?1, ?2, ?3, ?4, ?5, ?6)",
                params![target_cursor, name, vtype, tval, nval, bval],
            )
            .unwrap();
        }
    }

    // 3. Add a 3-step supersession chain (`v1 -> v2 -> v3`) of an unenrolled kind `cli_audit_doc`
    //    so every hop exercises multi-step supersession without requiring sqlite-vec in the CLI test crate.
    let max_cursor: i64 = conn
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
    let c1 = max_cursor + 10;
    let c2 = c1 + 1;
    let c3 = c2 + 1;
    let body1 = r#"{"text":"cli chain v1","meta":{"region":"us-east-1"},"c01_tier":"bronze"}"#;
    let body2 = r#"{"text":"cli chain v2","meta":{"region":"us-east-1"},"c01_tier":"silver"}"#;
    let body3 = serde_json::json!({
        "text": "cli chain v3 live tip",
        "meta": { "region": "us-east-1" },
        "c01_tier": "gold-cli",
        "c11_label": "cli-chain-tip",
        "c12_big_payload": big_val,
    })
    .to_string();

    for (cursor, body, sup) in
        [(c1, body1, Some(c2)), (c2, body2, Some(c3)), (c3, body3.as_str(), None)]
    {
        if schema_version == 37 {
            conn.execute(
                "INSERT INTO canonical_nodes(
                    write_cursor, kind, body, source_id, logical_id, superseded_at,
                    row_kind, importance, state, reason, valid_from, valid_until
                 ) VALUES (?1, 'cli_audit_doc', ?2, 'src-cli-chain', 'cli:chain-1', ?3, 'leaf', NULL, 'active', NULL, NULL, NULL)",
                params![cursor, body, sup],
            )
            .unwrap();
        } else {
            conn.execute(
                "INSERT INTO canonical_nodes(
                    write_cursor, kind, body, source_id, logical_id, superseded_at,
                    row_kind, importance, state, reason, valid_from, valid_until, properties, scope
                 ) VALUES (?1, 'cli_audit_doc', ?2, 'src-cli-chain', 'cli:chain-1', ?3, 'leaf', NULL, 'active', NULL, NULL, NULL, NULL, '')",
                params![cursor, body, sup],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, ?2, 'cli_audit_doc', ?1)",
            params![cursor, body],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO search_index_v2(kind, body, status, write_cursor) VALUES ('cli_audit_doc', ?1, '', ?2)",
            params![body, cursor],
        )
        .unwrap();
        if schema_version >= 39 {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_projection_terminal(write_cursor, state, owner_kind)
                 VALUES (?1, 'up_to_date', 'canonical')",
                [cursor],
            )
            .unwrap();
        } else {
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_projection_terminal(write_cursor, state)
                 VALUES (?1, 'up_to_date')",
                [cursor],
            )
            .unwrap();
        }
    }
    // Project active tip `c3` attributes & property values.
    for (name, val) in [
        ("c01_tier", "gold-cli"),
        ("c02_region", "us-east-1"),
        ("c11_label", "cli-chain-tip"),
        ("c12_big_payload", big_val.as_str()),
    ] {
        conn.execute(
            "INSERT OR REPLACE INTO canonical_attributes(write_cursor, attr_name, attr_value)
             VALUES (?1, ?2, ?3)",
            params![c3, name, val],
        )
        .unwrap();
        if schema_version >= 38 {
            conn.execute(
                "INSERT OR REPLACE INTO canonical_property_values(
                    entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val
                 ) VALUES ('node', ?1, ?2, 'string', ?3, NULL, NULL)",
                params![c3, name, val],
            )
            .unwrap();
        }
    }

    // 4. Insert actuation receipts covering ALL 4 outcomes + source refs (+ scoped PK on 39/40).
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let sha_c = "c".repeat(64);
    let closure_id = format!("_fdb:c:{}", "d".repeat(64));
    let expected_receipts;
    let expected_source_refs;
    if schema_version <= 38 {
        expected_receipts = 4;
        expected_source_refs = 3;
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(
                operation_id, schema_version, request_sha256, operations_count, outcome,
                refused_operation_index, refused_field_path, reason_codes_json,
                affected_revision_ids_json, resulting_write_boundary, resulting_dependency_generation,
                pending_projection_write_cursors_json, closure_operation_ids_json, projection_generation_id
             ) VALUES
             ('cli-op-committed', 1, ?1, 1, 'committed', NULL, NULL, '[]', '[\"cli-rev-1\"]', ?2, NULL, '[]', '[]', NULL),
             ('cli-op-closure', 1, ?3, 1, 'committed_closure_pending', NULL, NULL, '[]', '[\"cli-rev-2\"]', ?2, 1, '[]', ?4, NULL),
             ('cli-op-refused', 1, ?5, 1, 'refused', 0, '/operations/0/record', '[\"write_refused\"]', '[]', NULL, NULL, '[]', '[]', NULL),
             ('cli-op-erased', 1, NULL, NULL, 'erased', NULL, NULL, '[]', '[]', NULL, NULL, '[]', '[]', NULL)",
            params![sha_a, c3, sha_b, serde_json::to_string(&vec![&closure_id]).unwrap(), sha_c],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipt_source_refs(
                operation_id, schema_version, ref_kind, ref_value
             ) VALUES
             ('cli-op-committed', 1, 'source_id', 'src-cli-chain'),
             ('cli-op-committed', 1, 'artifact_revision_id', 'cli-rev-1'),
             ('cli-op-closure', 1, 'source_id', 'src-cli-chain')",
            [],
        )
        .unwrap();
    } else {
        expected_receipts = 5;
        expected_source_refs = 4;
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(
                operation_id, schema_version, request_sha256, operations_count, outcome,
                refused_operation_index, refused_field_path, reason_codes_json,
                affected_revision_ids_json, resulting_write_boundary, resulting_dependency_generation,
                pending_projection_write_cursors_json, closure_operation_ids_json, projection_generation_id, scope
             ) VALUES
             ('cli-op-committed', 1, ?1, 1, 'committed', NULL, NULL, '[]', '[\"cli-rev-1\"]', ?2, NULL, '[]', '[]', NULL, ''),
             ('cli-op-closure', 1, ?3, 1, 'committed_closure_pending', NULL, NULL, '[]', '[\"cli-rev-2\"]', ?2, 1, '[]', ?4, NULL, ''),
             ('cli-op-refused', 1, ?5, 1, 'refused', 0, '/operations/0/record', '[\"write_refused\"]', '[]', NULL, NULL, '[]', '[]', NULL, ''),
             ('cli-op-erased', 1, NULL, NULL, 'erased', NULL, NULL, '[]', '[]', NULL, NULL, '[]', '[]', NULL, ''),
             ('cli-op-committed', 1, ?1, 1, 'committed', NULL, NULL, '[]', '[\"cli-rev-1\"]', ?2, NULL, '[]', '[]', NULL, 'tenant-alpha')",
            params![sha_a, c3, sha_b, serde_json::to_string(&vec![&closure_id]).unwrap(), sha_c],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipt_source_refs(
                operation_id, schema_version, ref_kind, ref_value, scope
             ) VALUES
             ('cli-op-committed', 1, 'source_id', 'src-cli-chain', ''),
             ('cli-op-committed', 1, 'artifact_revision_id', 'cli-rev-1', ''),
             ('cli-op-closure', 1, 'source_id', 'src-cli-chain', ''),
             ('cli-op-committed', 1, 'source_id', 'src-cli-chain', 'tenant-alpha')",
            [],
        )
        .unwrap();
    }

    // 5. Transition serving projection generation digest & advance `projection_cursor`.
    transition_serving_projection_generation(&conn, schema_version);
    conn.execute(
        "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES ('projection_cursor', ?1)",
        [c3.to_string()],
    )
    .unwrap();

    CliRichExpectations {
        expected_receipts,
        expected_source_refs,
        has_existing_node_vectors: existing_node_vecs > 0,
    }
}

#[test]
fn cli_rich_multihop_matrix_37_38_39_40_to_41() {
    for schema_version in [37_u32, 38, 39, 40] {
        let dir = TempDir::new().unwrap();
        let db = copy_golden_to_temp(
            &dir,
            schema_version,
            &format!("cli_rich_s{schema_version}.sqlite"),
        );
        let exp = enrich_cli_legacy_fixture(&db, schema_version);
        let pre_sha = sha256_file(&db);
        let backup_dir = dir.path().join(format!("backups_s{schema_version}"));

        // 1. Single-command `fathomdb migrate` upgrades 37/38/39/40 -> 41 cleanly.
        let (code, body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(code, 0, "schema {schema_version}: {body}");
        assert_eq!(body["verb"], "migrate");
        assert_eq!(body["status"], "ok");
        assert_eq!(body["from_version"], schema_version);
        assert_eq!(body["to_version"], 42);
        assert_eq!(body["backup_sha256"], pre_sha);
        let expected_step_count = (42 - schema_version) as usize;
        assert_eq!(body["completed_steps"].as_array().unwrap().len(), expected_step_count);
        assert_eq!(dir_file_count(&backup_dir), 2, "must write exactly one backup + .sha256");
        assert_eq!(body["integrity"]["status"], "clean");
        assert_eq!(body["integrity"]["full"], true);

        // 2. `fathomdb doctor migration-history --json` reports the complete ordered chain.
        let (hist_code, hist_body) =
            run_cli_json(&["doctor", "migration-history", "--json", db.to_str().unwrap()]);
        assert_eq!(hist_code, 0, "schema {schema_version} history: {hist_body}");
        assert_eq!(hist_body["schema_version"], 42);
        let recorded_targets: Vec<u64> = hist_body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["to_version"].as_u64().unwrap())
            .collect();
        let expected_targets: Vec<u64> = if schema_version == 40 {
            vec![40, 41, 42]
        } else {
            ((u64::from(schema_version) + 1)..=42).collect()
        };
        assert_eq!(
            recorded_targets, expected_targets,
            "schema {schema_version}: migration-history mismatch: {hist_body}"
        );

        // 3. `fathomdb doctor check-integrity --full --json` passes cleanly.
        let (doc_code, doc_body) =
            run_cli_json(&["doctor", "check-integrity", "--full", "--json", db.to_str().unwrap()]);
        assert_eq!(doc_code, 0, "schema {schema_version} check-integrity: {doc_body}");
        assert_eq!(doc_body["physical"]["status"], "clean");
        assert_eq!(doc_body["logical"]["status"], "clean");
        assert_eq!(doc_body["semantic"]["status"], "clean");

        // 4. `fathomdb doctor data-plane-integrity --unbounded --json` passes with 0 findings.
        let (dpi_code, dpi_body) = run_cli_json(&[
            "doctor",
            "data-plane-integrity",
            "--unbounded",
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(dpi_code, 0, "schema {schema_version} data-plane-integrity: {dpi_body}");

        // 5. Raw SQLite verification: PRAGMA integrity_check, zero vec0, Path A attr digest &
        //    >8th/>64KiB attr materialization, and 100% actuation receipt fidelity.
        let conn = Connection::open(&db).unwrap();
        let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ic, "ok");
        let vec0_left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type='table' AND (name='vector_default' OR name LIKE 'vector_default\\_%' ESCAPE '\\')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(vec0_left, 0);

        let digest: String = conn
            .query_row(
                "SELECT value FROM _fathomdb_open_state WHERE key = '_fathomdb_vector_attr_digest'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(digest.len(), 64);

        if exp.has_existing_node_vectors {
            let keys: BTreeSet<String> = conn
                .prepare("SELECT DISTINCT attr_key FROM _fathomdb_vector_chunk_attrs")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<BTreeSet<_>, _>>()
                .unwrap();
            assert!(
                keys.contains("c02_region"),
                "expected nested JSON attr c02_region in {keys:?}"
            );
            assert!(keys.contains("c11_label"), "expected >8th attr c11_label in {keys:?}");
            assert!(
                keys.contains("c12_big_payload"),
                "expected >64 KiB attr c12_big_payload in {keys:?}"
            );
            assert!(
                keys.len() >= 12,
                "expected >= 12 Path A Filterable attrs materialized (proving >8 vec0 cap lifted), got {}: {keys:?}",
                keys.len()
            );
            let big_len: i64 = conn
                .query_row(
                    "SELECT MAX(length(values_blob)) FROM _fathomdb_vector_chunk_attrs WHERE attr_key = 'c12_big_payload'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(big_len > CLI_BIG_ATTR_LEN as i64);
        }

        let receipt_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_actuation_receipts", [], |r| r.get(0))
            .unwrap();
        let ref_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_actuation_receipt_source_refs", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(receipt_cnt, exp.expected_receipts);
        assert_eq!(ref_cnt, exp.expected_source_refs);
        let refused_path: String = conn
            .query_row(
                "SELECT refused_field_path FROM _fathomdb_actuation_receipts
                 WHERE scope = '' AND operation_id = 'cli-op-refused'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(refused_path, "/operations/0/record");
    }
}

#[test]
fn cli_rich_restore_byte_identical_and_pending_erasure_roundtrip() {
    for schema_version in [37_u32, 40] {
        let dir = TempDir::new().unwrap();
        let db = copy_golden_to_temp(
            &dir,
            schema_version,
            &format!("cli_restore_s{schema_version}.sqlite"),
        );
        let _exp = enrich_cli_legacy_fixture(&db, schema_version);

        // 1. Inject pending erasure debt -> CLI refuses with exit 70, zero byte mutation, no backup.
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO operational_mutations(
                    collection_name, record_key, op_kind, payload_json, schema_id, write_cursor
                 ) VALUES ('erasure_pending_redaction', 'cli-r1', 'append', '{}', NULL, 999)",
                [],
            )
            .unwrap();
        }
        let blocked_sha = sha256_file(&db);
        let backup_dir = dir.path().join("backups");
        let (fail_code, fail_body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(fail_code, 70, "{fail_body}");
        assert_eq!(fail_body["code"], "E_MIGRATE_PENDING_ERASURE");
        assert_eq!(sha256_file(&db), blocked_sha);
        assert_eq!(dir_file_count(&backup_dir), 0);

        // 2. Clear pending erasure debt -> CLI upgrades cleanly to Schema 41.
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "DELETE FROM operational_mutations WHERE collection_name = 'erasure_pending_redaction'",
                [],
            )
            .unwrap();
        }
        let pre_migrate_sha = sha256_file(&db);
        let (ok_code, ok_body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(ok_code, 0, "{ok_body}");
        assert_eq!(ok_body["to_version"], 42);
        assert_eq!(ok_body["backup_sha256"], pre_migrate_sha);

        // 3. `fathomdb migrate --restore <backup>` restores byte-identical pre-upgrade snapshot.
        let backup_path = PathBuf::from(ok_body["backup_path"].as_str().unwrap());
        let (rest_code, rest_body) = run_cli_json(&[
            "migrate",
            "--restore",
            backup_path.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(rest_code, 0, "{rest_body}");
        assert_eq!(rest_body["mode"], "restore");
        assert_eq!(rest_body["restored_schema_version"], schema_version);
        assert_eq!(
            sha256_file(&db),
            pre_migrate_sha,
            "restored schema {schema_version} DB must be byte-identical to pre-upgrade snapshot"
        );
    }
}

#[test]
fn cli_sdk_h2_carveout_all_legacy_versions_unchanged_sha256() {
    for schema_version in [37_u32, 38, 39, 40] {
        let dir = TempDir::new().unwrap();
        let db =
            copy_golden_to_temp(&dir, schema_version, &format!("sdk_h2_s{schema_version}.sqlite"));
        let _exp = enrich_cli_legacy_fixture(&db, schema_version);
        let pre_sha = sha256_file(&db);
        let sdk_backup_dir = dir.path().join("sdk_backups");

        // ADR-0.8.36 #105 H2: `fathomdb_sdk::Engine::open` with `migrate = true` refuses
        // `< 41 -> 41` cleanly without mutating the database file or writing any backup.
        let opts = fathomdb_sdk::OpenOptions::default()
            .with_create_if_missing(false)
            .with_migrate(&sdk_backup_dir);
        let err = match fathomdb_sdk::Engine::open(&db, opts) {
            Ok(_) => panic!(
                "fathomdb_sdk::Engine::open(migrate=true) must refuse schema {schema_version}"
            ),
            Err(err) => err,
        };
        assert_eq!(
            err.kind(),
            fathomdb_sdk::ErrorKind::IncompatibleSchemaVersion,
            "expected typed IncompatibleSchemaVersion for schema {schema_version}, got {err:?}"
        );
        let err_text = err.to_string();
        assert!(
            err_text.contains(&schema_version.to_string()) || err_text.contains("41"),
            "unexpected H2 refusal display for schema {schema_version}: {err_text}"
        );
        assert_eq!(
            sha256_file(&db),
            pre_sha,
            "SDK H2 refusal must leave schema {schema_version} DB byte-identical"
        );
        assert_eq!(dir_file_count(&sdk_backup_dir), 0, "SDK H2 refusal must not write backups");

        // Following CLI `fathomdb migrate` succeeds cleanly on the untouched DB.
        let cli_backup_dir = dir.path().join("cli_backups");
        let (code, body) = run_cli_json(&[
            "migrate",
            "--backup-dir",
            cli_backup_dir.to_str().unwrap(),
            "--json",
            db.to_str().unwrap(),
        ]);
        assert_eq!(
            code, 0,
            "CLI migrate after H2 refusal failed for schema {schema_version}: {body}"
        );
        assert_eq!(body["to_version"], 42);
        assert_eq!(body["backup_sha256"], pre_sha);
    }
}
