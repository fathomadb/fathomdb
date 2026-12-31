//! **FathomDB schema** — the versioned migration registry and bootstrap.
//!
//! An internal leaf crate of the FathomDB workspace. It owns `SCHEMA_VERSION`,
//! the ordered `MIGRATIONS` table, and the routine that bootstraps the current
//! on-disk shape. `fathomdb-engine` uses the full sequence for fresh databases;
//! historical migration fixtures can invoke it only through a private
//! feature-gated test seam. **Application code should depend on the `fathomdb`
//! facade crate instead** and never invoke migration directly.
//!
//! The on-disk sentinel is SQLite's `PRAGMA user_version`. A migration step is
//! applied inside one `BEGIN IMMEDIATE` together with the version bump, so a
//! crash mid-step rolls back and the step re-runs whole.
//!
//! The ordered historical steps remain testable, but current opens have no public
//! automatic-upgrade route: every non-empty database must already carry the
//! exact current `PRAGMA user_version` before product open.

mod schema;
pub use schema::*;

/// Exact admitted on-disk format; nonempty stores at another version are refused.
pub const SCHEMA_VERSION: u32 = 42;

/// SQLite `PRAGMA` name carrying the on-disk schema-version sentinel.
///
/// Public on-disk surface per `dev/interfaces/wire.md` § Schema-version
/// sentinel; advanced by successful migrations per `dev/design/migrations.md`.
pub const PRAGMA_USER_VERSION: &str = "user_version";

/// Suffix of the canonical SQLite database file (`<db-name>.sqlite`).
pub const SQLITE_SUFFIX: &str = ".sqlite";

/// Suffix of the SQLite write-ahead log file (`<db-name>.sqlite-wal`).
pub const WAL_SUFFIX: &str = "-wal";

/// Suffix of the sidecar lock file (`<db-name>.sqlite.lock`).
///
/// Per `dev/design/bindings.md` § 7, this sidecar flock is the load-bearing
/// cross-process exclusion layer; it surfaces lock contention before SQLite
/// I/O begins.
pub const LOCK_SUFFIX: &str = ".lock";

/// Suffix of the optional SQLite rollback journal file
/// (`<db-name>.sqlite-journal`).
pub const JOURNAL_SUFFIX: &str = "-journal";

#[must_use]
pub fn bootstrap_steps() -> &'static [&'static str] {
    &["create canonical tables", "register projection metadata", "seed rewrite-era configuration"]
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{
        check_migration_accretion, check_migration_logical_id_pin, compute_step_checksum_sha256,
        expected_visibility_trigger_sql, migrate, migrate_with_steps, MIGRATIONS, SCHEMA_VERSION,
        STEP_38_SQL, STEP_39_SQL, STEP_40_SQL, STEP_41_SQL, STEP_42_SQL, TABLE_MANIFEST,
        UPGRADE_STEPS,
    };

    fn normalize(sql: &str) -> String {
        sql.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn step38_sql_constant_matches_migration_38() {
        assert_eq!(MIGRATIONS[37].step_id, 38);
        assert_eq!(MIGRATIONS[37].sql, STEP_38_SQL);
    }

    #[test]
    fn step39_sql_triggers_match_expected_visibility_trigger_sql_manifest() {
        assert_eq!(SCHEMA_VERSION, 42);
        assert_eq!(MIGRATIONS[38].step_id, 39);
        assert_eq!(MIGRATIONS[38].sql, STEP_39_SQL);
        assert_eq!(MIGRATIONS[39].step_id, 40);
        assert_eq!(MIGRATIONS[39].sql, STEP_40_SQL);
        assert_eq!(MIGRATIONS[40].step_id, 41);
        assert_eq!(MIGRATIONS[40].sql, STEP_41_SQL);
        assert_eq!(MIGRATIONS[41].step_id, 42);
        assert_eq!(MIGRATIONS[41].sql, STEP_42_SQL);
        assert_eq!(TABLE_MANIFEST.len(), 40);
        check_migration_accretion("step_39", STEP_39_SQL).unwrap();
        check_migration_logical_id_pin("step_39", STEP_39_SQL).unwrap();
        check_migration_accretion("step_40", STEP_40_SQL).unwrap();
        check_migration_logical_id_pin("step_40", STEP_40_SQL).unwrap();
        check_migration_accretion("step_41", STEP_41_SQL).unwrap();
        check_migration_logical_id_pin("step_41", STEP_41_SQL).unwrap();
        check_migration_accretion("step_42", STEP_42_SQL).unwrap();
        check_migration_logical_id_pin("step_42", STEP_42_SQL).unwrap();

        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();

        let mut trigger_count = 0usize;
        for entry in TABLE_MANIFEST.iter().filter(|e| e.visibility_trigger_prefix.is_some()) {
            let short = entry.visibility_trigger_prefix.unwrap();
            assert!(
                entry.visibility_trigger_class.is_some(),
                "missing visibility_trigger_class for {}",
                entry.name
            );
            for (suffix, operation) in [("ai", "INSERT"), ("au", "UPDATE"), ("ad", "DELETE")] {
                trigger_count += 1;
                let name = format!("_fathomdb_read_visibility_{short}_{suffix}");
                let actual: String = conn
                    .query_row(
                        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name=?1",
                        [&name],
                        |row| row.get(0),
                    )
                    .unwrap_or_else(|e| panic!("missing trigger {name}: {e}"));
                let expected = expected_visibility_trigger_sql(entry, suffix, operation, 39);
                assert_eq!(
                    normalize(&actual),
                    normalize(&expected),
                    "trigger {name} SQL drift between STEP_39_SQL and expected_visibility_trigger_sql"
                );
            }
        }
        assert_eq!(trigger_count, 60);
    }

    #[test]
    fn step40_bootstrap_sets_auto_vacuum_and_records_ledger_row() {
        let conn = Connection::open_in_memory().unwrap();
        let report = migrate(&conn).unwrap();
        assert_eq!(report.schema_version_before, 0);
        assert_eq!(report.schema_version_after, 42);

        let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |row| row.get(0)).unwrap();
        assert_eq!(
            auto_vacuum, 2,
            "fresh Schema-42 DB must set PRAGMA auto_vacuum = INCREMENTAL (2)"
        );

        let legacy_exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='_fathomdb_migrations'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy_exists, 0, "_fathomdb_migrations must be dropped in Step 40");

        let (from_v, to_v, step_id, mode, backup_sha): (u32, u32, String, String, Option<String>) =
            conn.query_row(
                "SELECT from_version, to_version, step_id, mode, backup_sha256 FROM _fathomdb_schema_migrations",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            (from_v, to_v, step_id.as_str(), mode.as_str(), backup_sha),
            (0, 42, "BOOTSTRAP", "bootstrap", None)
        );

        for step in UPGRADE_STEPS {
            let computed =
                compute_step_checksum_sha256(step.id, step.sql, step.rust_apply_version_tag);
            assert_eq!(
                step.step_checksum_sha256, computed,
                "step {} checksum mismatch (computed {computed})",
                step.id
            );
        }
    }

    #[test]
    fn step39_visibility_triggers_use_compact_single_upsert_ddl() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();

        let mut total_bytes = 0usize;
        let mut scope_trigger_bytes = 0usize;
        let mut scope_trigger_count = 0usize;
        let mut multi_upsert_triggers = Vec::new();
        for entry in TABLE_MANIFEST.iter().filter(|e| e.visibility_trigger_prefix.is_some()) {
            let short = entry.visibility_trigger_prefix.unwrap();
            let class = entry.visibility_trigger_class.unwrap();
            for suffix in ["ai", "au", "ad"] {
                let name = format!("_fathomdb_read_visibility_{short}_{suffix}");
                let sql: String = conn
                    .query_row(
                        "SELECT sql FROM sqlite_master WHERE type='trigger' AND name=?1",
                        [&name],
                        |row| row.get(0),
                    )
                    .unwrap();
                total_bytes += sql.len();
                if class != super::VisibilityTriggerClass::GlobalStruct {
                    scope_trigger_count += 1;
                    scope_trigger_bytes += sql.len();
                    let upsert_count =
                        sql.matches("INSERT INTO _fathomdb_scope_visibility_watermarks").count();
                    if upsert_count != 1 {
                        multi_upsert_triggers.push((name, upsert_count));
                    }
                }
            }
        }
        assert!(
            multi_upsert_triggers.is_empty(),
            "scope triggers should compact all watermark upserts into one statement, offenders: {multi_upsert_triggers:?}"
        );
        assert_eq!(scope_trigger_count, 24);
        assert!(
            scope_trigger_bytes < 40 * 1024,
            "compact 24 scope-classified trigger DDL should be < 40 KiB (down from 52.8 KB), got {scope_trigger_bytes} bytes"
        );
        assert!(
            total_bytes < 70 * 1024,
            "compact 60 visibility trigger DDL should be < 70 KiB (down from 83.9 KB), got {total_bytes} bytes"
        );
    }

    #[test]
    fn step39_compact_visibility_triggers_preserve_watermark_semantics_and_overflow_abort() {
        fn watermark(conn: &Connection, scope: &str, pk: &str) -> (i64, i64, i64, String) {
            conn.query_row(
                "SELECT add_generation, max_cursor, destructive_generation, state_nonce \
                 FROM _fathomdb_scope_visibility_watermarks \
                 WHERE scope=?1 AND partition_kind=?2",
                [scope, pk],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap_or_else(|e| panic!("missing watermark ({scope}, {pk}): {e}"))
        }

        fn assert_valid_nonce(nonce: &str) {
            assert_eq!(nonce.len(), 64);
            assert!(nonce.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        }

        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();

        // 1. ScopedCanonicalNode: INSERT, same-scope UPDATE, cross-scope/cross-kind UPDATE, DELETE.
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, logical_id, scope) \
             VALUES (10, 'note', '{}', 'n1', 's1')",
            [],
        )
        .unwrap();
        let (a1, c1, d1, n1) = watermark(&conn, "s1", "node:note");
        assert_eq!((a1, c1, d1), (1, 10, 0));
        assert_valid_nonce(&n1);
        let (a2, c2, d2, n2) = watermark(&conn, "s1", "node_all");
        assert_eq!((a2, c2, d2), (1, 10, 0));
        assert_valid_nonce(&n2);

        // Same-scope / same-kind UPDATE increments both OLD and NEW rows (add +2, dest +2).
        conn.execute(
            "UPDATE canonical_nodes SET body='{\"v\":2}', write_cursor=25 WHERE logical_id='n1' AND scope='s1'",
            [],
        )
        .unwrap();
        let (a1u, c1u, d1u, n1u) = watermark(&conn, "s1", "node:note");
        assert_eq!((a1u, c1u, d1u), (3, 25, 0));
        assert_ne!(n1u, n1);
        let (a2u, c2u, d2u, n2u) = watermark(&conn, "s1", "node_all");
        assert_eq!((a2u, c2u, d2u), (3, 25, 0));
        assert_ne!(n2u, n2);
        let (ad, cd, dd, nd) = watermark(&conn, "s1", "scope_destructive");
        assert_eq!((ad, cd, dd), (0, 0, 2));
        assert_valid_nonce(&nd);

        // Cross-scope & cross-kind UPDATE updates both s1 (OLD) and s2 (NEW).
        conn.execute(
            "UPDATE canonical_nodes SET scope='s2', kind='fact', write_cursor=40 WHERE logical_id='n1' AND scope='s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "s1", "scope_destructive").2, 3);
        assert_eq!(watermark(&conn, "s2", "scope_destructive").2, 1);
        assert_eq!(watermark(&conn, "s1", "node:note").0, 4);
        assert_eq!(watermark(&conn, "s1", "node:note").1, 25);
        assert_eq!(watermark(&conn, "s1", "node_all").0, 4);
        assert_eq!(watermark(&conn, "s2", "node:fact").0, 1);
        assert_eq!(watermark(&conn, "s2", "node:fact").1, 40);
        assert_eq!(watermark(&conn, "s2", "node_all").0, 1);
        assert_eq!(watermark(&conn, "s2", "node_all").1, 40);

        // DELETE on s2 bumps destructive +1 and additive +1 while preserving max_cursor.
        conn.execute("DELETE FROM canonical_nodes WHERE logical_id='n1' AND scope='s2'", [])
            .unwrap();
        assert_eq!(watermark(&conn, "s2", "scope_destructive").2, 2);
        assert_eq!(watermark(&conn, "s2", "node:fact").0, 2);
        assert_eq!(watermark(&conn, "s2", "node:fact").1, 40);
        assert_eq!(watermark(&conn, "s2", "node_all").0, 2);
        assert_eq!(watermark(&conn, "s2", "node_all").1, 40);

        // 2. ScopedCanonicalEdge: INSERT, same-scope UPDATE, cross-scope UPDATE, DELETE.
        conn.execute(
            "INSERT INTO canonical_edges(write_cursor, kind, from_id, to_id, logical_id, scope) \
             VALUES (12, 'rel', 'a', 'b', 'e1', 'e_s1')",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "e_s1", "edge:rel").0, 1);
        assert_eq!(watermark(&conn, "e_s1", "edge:rel").1, 12);
        assert_eq!(watermark(&conn, "e_s1", "edge_any").0, 1);
        assert_eq!(watermark(&conn, "e_s1", "edge_any").1, 12);

        conn.execute(
            "UPDATE canonical_edges SET write_cursor=19 WHERE logical_id='e1' AND scope='e_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "e_s1", "scope_destructive").2, 2);
        assert_eq!(watermark(&conn, "e_s1", "edge:rel").0, 3);
        assert_eq!(watermark(&conn, "e_s1", "edge:rel").1, 19);
        assert_eq!(watermark(&conn, "e_s1", "edge_any").0, 3);
        assert_eq!(watermark(&conn, "e_s1", "edge_any").1, 19);

        conn.execute(
            "UPDATE canonical_edges SET scope='e_s2', kind='ref', write_cursor=30 WHERE logical_id='e1' AND scope='e_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "e_s1", "scope_destructive").2, 3);
        assert_eq!(watermark(&conn, "e_s2", "scope_destructive").2, 1);
        assert_eq!(watermark(&conn, "e_s1", "edge:rel").0, 4);
        assert_eq!(watermark(&conn, "e_s2", "edge:ref").0, 1);
        assert_eq!(watermark(&conn, "e_s2", "edge:ref").1, 30);
        assert_eq!(watermark(&conn, "e_s2", "edge_any").0, 1);
        assert_eq!(watermark(&conn, "e_s2", "edge_any").1, 30);

        conn.execute("DELETE FROM canonical_edges WHERE logical_id='e1' AND scope='e_s2'", [])
            .unwrap();
        assert_eq!(watermark(&conn, "e_s2", "scope_destructive").2, 2);
        assert_eq!(watermark(&conn, "e_s2", "edge:ref").0, 2);
        assert_eq!(watermark(&conn, "e_s2", "edge:ref").1, 30);
        assert_eq!(watermark(&conn, "e_s2", "edge_any").0, 2);

        // 3. ScopedProvenance (_fathomdb_artifact_revisions): INSERT, same-scope UPDATE, cross-scope UPDATE, DELETE.
        conn.execute(
            "INSERT INTO _fathomdb_artifact_revisions(schema_version, revision_id, artifact_class, write_cursor, artifact_role, completeness, scope) \
             VALUES (1, 'rev1', 'node', 50, 'canonical_source', 'complete', 'p_s1')",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "p_s1", "scope_destructive").2, 1);
        assert_eq!(watermark(&conn, "p_s1", "node_all").0, 1);
        assert_eq!(watermark(&conn, "p_s1", "edge_any").0, 1);

        conn.execute(
            "UPDATE _fathomdb_artifact_revisions SET completeness='migrated_incomplete' WHERE revision_id='rev1' AND scope='p_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "p_s1", "scope_destructive").2, 3);
        assert_eq!(watermark(&conn, "p_s1", "node_all").0, 3);
        assert_eq!(watermark(&conn, "p_s1", "edge_any").0, 3);

        conn.execute(
            "UPDATE _fathomdb_artifact_revisions SET scope='p_s2' WHERE revision_id='rev1' AND scope='p_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "p_s1", "scope_destructive").2, 4);
        assert_eq!(watermark(&conn, "p_s2", "scope_destructive").2, 1);
        assert_eq!(watermark(&conn, "p_s1", "node_all").0, 4);
        assert_eq!(watermark(&conn, "p_s2", "node_all").0, 1);
        assert_eq!(watermark(&conn, "p_s1", "edge_any").0, 4);
        assert_eq!(watermark(&conn, "p_s2", "edge_any").0, 1);

        conn.execute(
            "DELETE FROM _fathomdb_artifact_revisions WHERE revision_id='rev1' AND scope='p_s2'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "p_s2", "scope_destructive").2, 2);
        assert_eq!(watermark(&conn, "p_s2", "node_all").0, 2);
        assert_eq!(watermark(&conn, "p_s2", "edge_any").0, 2);

        // 4. ScopedDependency (_fathomdb_source_dependencies): INSERT, same-scope UPDATE, cross-scope UPDATE, DELETE.
        conn.execute(
            "INSERT INTO _fathomdb_source_dependencies(schema_version, dependency_id, derived_revision_id, registered_dependency_generation, scope) \
             VALUES (1, 'dep1', 'drev1', 1, 'd_s1')",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "d_s1", "scope_dependency").0, 1);
        assert_eq!(watermark(&conn, "d_s1", "scope_dependency").2, 0);

        conn.execute(
            "UPDATE _fathomdb_source_dependencies SET registered_dependency_generation=2 WHERE dependency_id='dep1' AND scope='d_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "d_s1", "scope_dependency").0, 3);
        assert_eq!(watermark(&conn, "d_s1", "scope_destructive").2, 2);

        conn.execute(
            "UPDATE _fathomdb_source_dependencies SET scope='d_s2' WHERE dependency_id='dep1' AND scope='d_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "d_s1", "scope_dependency").0, 4);
        assert_eq!(watermark(&conn, "d_s2", "scope_dependency").0, 1);
        assert_eq!(watermark(&conn, "d_s1", "scope_destructive").2, 3);
        assert_eq!(watermark(&conn, "d_s2", "scope_destructive").2, 1);

        conn.execute(
            "DELETE FROM _fathomdb_source_dependencies WHERE dependency_id='dep1' AND scope='d_s2'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "d_s2", "scope_dependency").0, 2);
        assert_eq!(watermark(&conn, "d_s2", "scope_destructive").2, 2);

        // 5. ScopedOperationalState (operational_state): INSERT, same-scope UPDATE, cross-scope UPDATE, DELETE.
        conn.execute(
            "INSERT INTO operational_state(collection_name, record_key, payload_json, write_cursor, scope) \
             VALUES ('c1', 'k1', '{}', 7, 'o_s1')",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "o_s1", "op_state").0, 1);
        assert_eq!(watermark(&conn, "o_s1", "op_state").1, 7);

        conn.execute(
            "UPDATE operational_state SET payload_json='{\"a\":1}', write_cursor=15 WHERE collection_name='c1' AND record_key='k1' AND scope='o_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "o_s1", "op_state").0, 3);
        assert_eq!(watermark(&conn, "o_s1", "op_state").1, 15);

        conn.execute(
            "UPDATE operational_state SET scope='o_s2', write_cursor=22 WHERE collection_name='c1' AND record_key='k1' AND scope='o_s1'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "o_s1", "op_state").0, 4);
        assert_eq!(watermark(&conn, "o_s1", "op_state").1, 15);
        assert_eq!(watermark(&conn, "o_s2", "op_state").0, 1);
        assert_eq!(watermark(&conn, "o_s2", "op_state").1, 22);

        conn.execute(
            "DELETE FROM operational_state WHERE collection_name='c1' AND record_key='k1' AND scope='o_s2'",
            [],
        )
        .unwrap();
        assert_eq!(watermark(&conn, "o_s2", "op_state").0, 2);
        assert_eq!(watermark(&conn, "o_s2", "op_state").1, 22);

        // 6. i64::MAX overflow abort on add_generation and destructive_generation (both add-only & mixed).
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, logical_id, scope) \
             VALUES (100, 'ovf', '{}', 'ovf1', 'ovf_add')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_scope_visibility_watermarks \
             SET add_generation=9223372036854775807 \
             WHERE scope='ovf_add' AND partition_kind='node:ovf'",
            [],
        )
        .unwrap();
        let err = conn
            .execute(
                "INSERT INTO canonical_nodes(write_cursor, kind, body, logical_id, scope) \
                 VALUES (101, 'ovf', '{}', 'ovf2', 'ovf_add')",
                [],
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("read visibility generation exhausted"),
            "add-only overflow must abort with expected message, got: {err}"
        );
        let err = conn
            .execute("DELETE FROM canonical_nodes WHERE logical_id='ovf1' AND scope='ovf_add'", [])
            .unwrap_err();
        assert!(
            err.to_string().contains("read visibility generation exhausted"),
            "mixed trigger add_generation overflow must abort with expected message, got: {err}"
        );

        // Destructive overflow abort on mixed trigger.
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, logical_id, scope) \
             VALUES (102, 'ovf', '{}', 'ovf3', 'ovf_dest')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_scope_visibility_watermarks(scope, partition_kind, add_generation, max_cursor, destructive_generation, state_nonce) \
             VALUES ('ovf_dest', 'scope_destructive', 0, 0, 9223372036854775807, lower(hex(randomblob(32))))",
            [],
        )
        .unwrap();
        let err = conn
            .execute("DELETE FROM canonical_nodes WHERE logical_id='ovf3' AND scope='ovf_dest'", [])
            .unwrap_err();
        assert!(
            err.to_string().contains("read visibility generation exhausted"),
            "mixed trigger destructive_generation overflow must abort with expected message, got: {err}"
        );

        // Cross-field non-interference: destructive_generation=i64::MAX on an additive partition does not abort an additive update,
        // and add_generation=i64::MAX on 'scope_destructive' does not abort a destructive update.
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, kind, body, logical_id, scope) \
             VALUES (103, 'iso', '{}', 'iso1', 'ovf_iso')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_scope_visibility_watermarks \
             SET destructive_generation=9223372036854775807 \
             WHERE scope='ovf_iso' AND partition_kind='node:iso'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_scope_visibility_watermarks(scope, partition_kind, add_generation, max_cursor, destructive_generation, state_nonce) \
             VALUES ('ovf_iso', 'scope_destructive', 9223372036854775807, 0, 5, lower(hex(randomblob(32))))",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM canonical_nodes WHERE logical_id='iso1' AND scope='ovf_iso'", [])
            .expect("zero-delta column at i64::MAX must not falsely trigger overflow abort");
        assert_eq!(watermark(&conn, "ovf_iso", "scope_destructive").0, i64::MAX);
        assert_eq!(watermark(&conn, "ovf_iso", "scope_destructive").2, 6);
        assert_eq!(watermark(&conn, "ovf_iso", "node:iso").0, 2);
        assert_eq!(watermark(&conn, "ovf_iso", "node:iso").2, i64::MAX);
    }

    #[test]
    fn step41_sql_passes_migration_lint_and_schema_41_manifest_invariants() {
        use std::collections::BTreeSet;

        use super::{
            MigrationTier, TableExportClass, PATH_A_TABLE_MANIFEST, PATH_A_VECTOR_TABLES_SQL,
            STEP_41_ID, STEP_41_METADATA, STEP_41_RUST_TAG, STEP_41_SQL,
        };

        assert_eq!(STEP_41_ID, "S41-PATH-A-VECTOR");
        assert_eq!(STEP_41_RUST_TAG, "engine-s41-v1");
        assert_eq!(STEP_41_METADATA.from_version, 40);
        assert_eq!(STEP_41_METADATA.to_version, 41);
        assert_eq!(STEP_41_METADATA.id, STEP_41_ID);
        assert_eq!(STEP_41_METADATA.tier, MigrationTier::TierB);
        assert_eq!(STEP_41_METADATA.sql, STEP_41_SQL);
        assert_eq!(STEP_41_METADATA.rust_apply_version_tag, STEP_41_RUST_TAG);
        const {
            assert!(!STEP_41_METADATA.needs_projection_rebuild);
        }
        assert!(STEP_41_SQL.contains(PATH_A_VECTOR_TABLES_SQL));
        assert_eq!(
            STEP_41_METADATA.step_checksum_sha256,
            compute_step_checksum_sha256(
                STEP_41_METADATA.id,
                STEP_41_METADATA.sql,
                STEP_41_METADATA.rust_apply_version_tag,
            ),
            "STEP_41_METADATA checksum must match canonical SHA-256"
        );

        check_migration_accretion("step_41", STEP_41_SQL).unwrap();
        check_migration_logical_id_pin("step_41", STEP_41_SQL).unwrap();
        assert!(
            !super::schema::migrations::sql_has_unallowlisted_insert_select(STEP_41_SQL),
            "STEP_41_SQL must not contain unallowlisted INSERT...SELECT"
        );

        // Manifest invariants: 5 OptInVector tables replaced vector_default (40 tables total).
        assert_eq!(PATH_A_TABLE_MANIFEST.len(), 5);
        assert_eq!(TABLE_MANIFEST.len(), 40);
        let existing: BTreeSet<&str> = TABLE_MANIFEST.iter().map(|e| e.name).collect();
        assert!(!existing.contains("vector_default"));
        let mut seen_new = BTreeSet::new();
        for entry in PATH_A_TABLE_MANIFEST {
            assert!(
                seen_new.insert(entry.name),
                "duplicate PATH_A_TABLE_MANIFEST entry {}",
                entry.name
            );
            assert!(
                existing.contains(entry.name),
                "PATH_A_TABLE_MANIFEST entry missing from TABLE_MANIFEST: {}",
                entry.name
            );
            assert!(!entry.is_canonical);
            assert_eq!(entry.export_class, TableExportClass::OptInVector);
            assert_eq!(entry.row_owned_cursor_column, None);
            assert_eq!(entry.visibility_trigger_prefix, None);
            assert_eq!(entry.visibility_trigger_min_version, None);
            assert_eq!(entry.visibility_trigger_class, None);
            assert!(!entry.has_non_projection_write_cursor);
            assert!(entry.guard_canonical_custom_triggers);
            assert!(entry.guard_projection_custom_triggers);
            assert!(!entry.physical_erasure_metadata);
        }

        // Live SQLite execution of STEP_41_SQL on top of Schema 40.
        let conn = Connection::open_in_memory().unwrap();
        migrate_with_steps(&conn, &MIGRATIONS[..40]).unwrap();
        conn.execute_batch(STEP_41_SQL).expect("STEP_41_SQL must apply cleanly atop Schema 40");

        let fk_errors: i64 = conn
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query_map([], |_| Ok(()))
            .unwrap()
            .count() as i64;
        assert_eq!(fk_errors, 0, "PRAGMA foreign_key_check must pass after STEP_41_SQL");

        for entry in PATH_A_TABLE_MANIFEST {
            let exists: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [entry.name],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "expected table {} after STEP_41_SQL", entry.name);
        }
        for idx in [
            "_fathomdb_vector_chunks_filter_idx",
            "_fathomdb_vector_chunks_st_idx",
            "_fathomdb_vector_chunks_open_idx",
        ] {
            let exists: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='index' AND name=?1",
                    [idx],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "expected index {idx} after STEP_41_SQL");
        }

        // Verify additive _fathomdb_embedder_profiles defaults.
        conn.execute(
            "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension) \
             VALUES ('default', 'test-emb', 'rev-1', 384)",
            [],
        )
        .unwrap();
        let (chunk_rows, quant_mode, model_blob): (i64, String, Option<Vec<u8>>) = conn
            .query_row(
                "SELECT chunk_rows, quant_mode, model_blob FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(chunk_rows, 256);
        assert_eq!(quant_mode, "bin1_f32");
        assert_eq!(model_blob, None);

        // Verify neither _fathomdb_vector_row_loc nor _fathomdb_vector_f32 has a UNIQUE(write_cursor) constraint.
        for tbl in ["_fathomdb_vector_row_loc", "_fathomdb_vector_f32"] {
            let sql: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
                    [tbl],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(
                !sql.to_ascii_lowercase().contains("write_cursor"),
                "{tbl} must key purely by vector rowid with no UNIQUE(write_cursor): {sql}"
            );
        }
    }
}
