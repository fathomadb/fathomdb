//! Schema 41 -> 42 (`S42-SCALE-RETENTION`) migration contract tests (`ADR #116`, `ADR #117`).

use fathomdb_schema::{
    check_migration_accretion, check_migration_logical_id_pin, compute_step_checksum_sha256,
    migrate, migrate_with_steps, MigrationTier, MIGRATIONS, PATH_A_VECTOR_TABLES_SQL,
    SCHEMA_VERSION, STEP_41_ID, STEP_41_METADATA, STEP_41_RUST_TAG, STEP_41_SQL, STEP_42_ID,
    STEP_42_METADATA, STEP_42_RUST_TAG, STEP_42_SQL, TABLE_MANIFEST, UPGRADE_STEPS,
};
use rusqlite::Connection;

#[test]
fn step42_constants_metadata_and_lint_invariants_hold() {
    assert_eq!(SCHEMA_VERSION, 42);
    assert_eq!(TABLE_MANIFEST.len(), 40);
    assert_eq!(MIGRATIONS.len(), 42);
    assert_eq!(MIGRATIONS[41].step_id, 42);
    assert_eq!(MIGRATIONS[41].sql, STEP_42_SQL);

    // STEP_41_* must remain 100% immutable to preserve 37..40 -> 41 -> 42 checksums.
    assert_eq!(STEP_41_ID, "S41-PATH-A-VECTOR");
    assert_eq!(STEP_41_RUST_TAG, "engine-s41-v1");
    assert!(STEP_41_SQL.contains(PATH_A_VECTOR_TABLES_SQL));
    assert_eq!(
        STEP_41_METADATA.step_checksum_sha256,
        "3c0e4717ae77acb6865c5f930fac74d8a28ed43095aa313304e6c63ee8a673d6",
        "STEP_41_METADATA checksum must remain immutable"
    );

    assert_eq!(STEP_42_ID, "S42-SCALE-RETENTION");
    assert_eq!(STEP_42_RUST_TAG, "engine-s42-v1");
    assert_eq!(STEP_42_METADATA.from_version, 41);
    assert_eq!(STEP_42_METADATA.to_version, 42);
    assert_eq!(STEP_42_METADATA.id, STEP_42_ID);
    assert_eq!(STEP_42_METADATA.tier, MigrationTier::TierB);
    assert_eq!(STEP_42_METADATA.sql, STEP_42_SQL);
    assert_eq!(STEP_42_METADATA.rust_apply_version_tag, STEP_42_RUST_TAG);
    const { assert!(!STEP_42_METADATA.needs_projection_rebuild) };
    assert_eq!(
        UPGRADE_STEPS.last().expect("UPGRADE_STEPS non-empty"),
        &STEP_42_METADATA,
        "UPGRADE_STEPS must end at STEP_42_METADATA"
    );
    assert_eq!(
        STEP_42_METADATA.step_checksum_sha256,
        compute_step_checksum_sha256(
            STEP_42_METADATA.id,
            STEP_42_METADATA.sql,
            STEP_42_METADATA.rust_apply_version_tag,
        ),
        "STEP_42_METADATA checksum must match canonical SHA-256"
    );

    check_migration_accretion("step_42", STEP_42_SQL).expect("accretion guard");
    check_migration_logical_id_pin("step_42", STEP_42_SQL).expect("logical_id pin guard");
    assert!(
        !STEP_42_SQL.to_ascii_uppercase().contains("INSERT INTO"),
        "STEP_42_SQL must contain zero INSERT...SELECT data migrations"
    );
    assert!(
        !STEP_42_SQL.to_ascii_uppercase().contains("DROP TABLE"),
        "STEP_42_SQL must contain zero table rebuilds"
    );
}

#[test]
fn step42_applies_additively_atop_schema_41_with_expected_columns_and_indexes() {
    let conn = Connection::open_in_memory().unwrap();
    migrate_with_steps(&conn, &MIGRATIONS[..41]).expect("bootstrap Schema 41");

    // Pre-42 must still have the old non-partial edge indexes.
    for dropped in ["canonical_edges_scope_from_id_idx", "canonical_edges_scope_to_id_idx"] {
        let exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='index' AND name=?1",
                [dropped],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "expected pre-42 index {dropped}");
    }

    // Apply STEP_42_SQL on top of Schema 41.
    conn.execute_batch(STEP_42_SQL).expect("STEP_42_SQL must apply cleanly atop Schema 41");

    // 1. _fathomdb_embedder_profiles.vector_retention default and CHECK constraint.
    conn.execute(
        "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension) \
         VALUES ('default', 'test-emb', 'rev-1', 384)",
        [],
    )
    .unwrap();
    let retention: String = conn
        .query_row(
            "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile='default'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(retention, "all_revisions");

    conn.execute(
        "UPDATE _fathomdb_embedder_profiles SET vector_retention='active_only' WHERE profile='default'",
        [],
    )
    .expect("active_only must be permitted");
    let invalid = conn.execute(
        "UPDATE _fathomdb_embedder_profiles SET vector_retention='invalid_mode' WHERE profile='default'",
        [],
    );
    assert!(invalid.is_err(), "vector_retention CHECK must reject unknown mode");

    // 2. _fathomdb_vector_chunks.active_head_count default and CHECK >= 0.
    let active_head_col_exists: i64 = conn
        .query_row(
            "SELECT count(*) FROM pragma_table_info('_fathomdb_vector_chunks') WHERE name='active_head_count'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(active_head_col_exists, 1);

    conn.execute(
        "INSERT INTO _fathomdb_vector_chunks(\
            scope, kind, source_type, row_count, live_count, \
            min_valid_from, max_valid_until, min_created_at, max_created_at, \
            rowids_blob, bin_blob, active_mask, lifecycle_blob, \
            valid_from_blob, valid_until_blob, created_at_blob, statuses_blob\
         ) VALUES ('', 'note', 'node', 0, 0, 0, 0, 0, 0, X'', X'', X'', X'', X'', X'', X'', X'')",
        [],
    )
    .unwrap();
    let ahc: i64 = conn
        .query_row("SELECT active_head_count FROM _fathomdb_vector_chunks LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(ahc, 0);
    let neg = conn.execute("UPDATE _fathomdb_vector_chunks SET active_head_count = -1", []);
    assert!(neg.is_err(), "active_head_count CHECK must reject negative values");

    // 3. New partial indexes exist.
    for idx in [
        "_fathomdb_vector_chunks_active_head_idx",
        "canonical_edges_scope_cursor_body_idx",
        "canonical_edges_scope_tinvalid_body_idx",
        "canonical_edges_write_cursor_body_idx",
    ] {
        let exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='index' AND name=?1",
                [idx],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "expected Schema 42 index {idx}");
    }

    // 4. Covering 4-column active edge indexes replace old 3-column variants.
    let from_sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='index' AND name='canonical_edges_scope_from_active_idx'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        from_sql.contains("(scope, from_id, kind, to_id)"),
        "expected covering 4-column from_active_idx, got: {from_sql}"
    );
    let to_sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='index' AND name='canonical_edges_scope_to_active_idx'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        to_sql.contains("(scope, to_id, kind, from_id)"),
        "expected covering 4-column to_active_idx, got: {to_sql}"
    );

    // 5. Redundant non-partial edge indexes are dropped.
    for dropped in ["canonical_edges_scope_from_id_idx", "canonical_edges_scope_to_id_idx"] {
        let exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='index' AND name=?1",
                [dropped],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(exists, 0, "redundant index {dropped} must be dropped in Schema 42");
    }

    // 6. Fresh bootstrap reaches SCHEMA_VERSION == 42 cleanly.
    let fresh = Connection::open_in_memory().unwrap();
    let report = migrate(&fresh).unwrap();
    assert_eq!(report.schema_version_after, 42);
}
