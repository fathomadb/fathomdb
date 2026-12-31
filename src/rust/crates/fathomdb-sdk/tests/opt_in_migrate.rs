//! `HITL-1` + `0.8.36 H2` opt-in SDK `OpenOptions` migration tests (`fathomdb-sdk`).
//!
//! Starting in Schema `41` (`0.8.36`), the default SDK crates do not link `sqlite-vec`
//! (`legacy-vec0-migrate` is CLI-only). Therefore:
//! - Default `OpenOptions` stays strictly `CurrentOnly` fail-closed.
//! - `migrate = true` on a `< 41` (`37..=40`) `vec0` store fails closed with
//!   `IncompatibleSchemaVersion` directing the caller to offline `fathomdb migrate`,
//!   without mutating the database or writing backups.
//! - `migrate = true` on an already-current Schema-`41` store is a clean no-op
//!   (`schema_version_before == 41`, `schema_version_after == 41`, 0 steps).

use std::path::{Path, PathBuf};

use fathomdb_sdk::{Engine, ErrorKind, OpenOptions};
use tempfile::TempDir;

fn golden_schema_37_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.30-schema37.sqlite")
}

fn golden_schema_39_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.32-schema39.sqlite")
}

fn golden_schema_40_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.35-schema40.sqlite")
}

#[test]
fn sdk_open_default_refuses_legacy_schema_and_opt_in_requires_explicit_backup_dir() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("golden40.sqlite");
    std::fs::copy(golden_schema_40_path(), &db).unwrap();

    // 1. Default OpenOptions stays strictly CurrentOnly fail-closed.
    let err = Engine::open(&db, OpenOptions::default()).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::IncompatibleSchemaVersion);

    // 2. migrate=true without migrate_backup_dir fails closed (never creates hidden dirs).
    let mut bad_opts = OpenOptions::default();
    bad_opts.migrate = true;
    bad_opts.migrate_backup_dir = None;
    let err = Engine::open(&db, bad_opts).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Storage);
}

#[test]
fn sdk_open_opt_in_migrate_refuses_legacy_vec0_stores_and_is_noop_on_schema_41() {
    let dir = TempDir::new().unwrap();
    let backup_dir = dir.path().join("backups");

    // 1. Under H2, SDK opt-in migrate refuses Schema 37/39/40 legacy vec0 stores
    //    without mutating the DB or writing backups, directing callers to `fathomdb migrate`.
    for (label, fixture) in [
        ("v37", golden_schema_37_path()),
        ("v39", golden_schema_39_path()),
        ("v40", golden_schema_40_path()),
    ] {
        let db = dir.path().join(format!("{label}.sqlite"));
        std::fs::copy(&fixture, &db).unwrap();
        let before = std::fs::read(&db).unwrap();
        let err = Engine::open(&db, OpenOptions::default().with_migrate(&backup_dir)).unwrap_err();
        assert_eq!(
            err.kind(),
            ErrorKind::IncompatibleSchemaVersion,
            "{label} must fail closed with IncompatibleSchemaVersion: {err}"
        );
        assert!(
            err.to_string().contains("fathomdb migrate"),
            "{label} refusal must direct operator to `fathomdb migrate`: {err}"
        );
        assert_eq!(std::fs::read(&db).unwrap(), before, "{label} DB must not be mutated");
        assert!(!backup_dir.exists(), "{label} refusal must not write backup files");
    }

    // 2. Golden Schema-41 DB with migrate=true upgrades cleanly 41 -> 42 via SDK opt-in!
    let golden41 = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.39-schema41.sqlite");
    let db41_upgrade = dir.path().join("upgrade41.sqlite");
    std::fs::copy(&golden41, &db41_upgrade).unwrap();
    let backup_dir_41 = dir.path().join("backups_41");
    let upgraded = Engine::open(&db41_upgrade, OpenOptions::default().with_migrate(&backup_dir_41))
        .expect("opt-in migrate on Schema 41 must upgrade cleanly to Schema 42");
    assert_eq!(upgraded.open_report().schema_version_before, 41);
    assert_eq!(upgraded.open_report().schema_version_after, 42);
    assert_eq!(upgraded.open_report().migration_steps.len(), 1);
    assert_eq!(upgraded.open_report().migration_steps[0].step_id, 42);
    upgraded.close().unwrap();
    assert!(backup_dir_41.exists(), "41 -> 42 opt-in migrate must write a verified backup");

    // 3. Already-current Schema-42 DB with migrate=true succeeds as a clean no-op.
    let db42 = dir.path().join("current42.sqlite");
    let created = Engine::open(&db42, OpenOptions::default()).unwrap();
    assert_eq!(created.open_report().schema_version_before, 0);
    assert_eq!(created.open_report().schema_version_after, 42);
    created.close().unwrap();

    let reopened = Engine::open(&db42, OpenOptions::default().with_migrate(&backup_dir))
        .expect("opt-in migrate on already-current Schema 42 must succeed");
    assert_eq!(reopened.open_report().schema_version_before, 42);
    assert_eq!(reopened.open_report().schema_version_after, 42);
    assert!(reopened.open_report().migration_steps.is_empty());
    reopened.close().unwrap();
    assert!(!backup_dir.exists(), "already-current Schema 42 open must not write a backup");
}

#[test]
fn sdk_open_opt_in_migrate_negative_guards_fail_closed_without_mutation() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("schema41_neg.sqlite");
    {
        let mut init_opts = OpenOptions::default();
        init_opts.config.physical_erasure_policy =
            Some(fathomdb_sdk::PhysicalErasurePolicy::ExplicitMaintenance);
        let init = Engine::open(&db, init_opts).unwrap();
        init.close().unwrap();
    }
    let bytes_before = std::fs::read(&db).unwrap();

    // 1. Empty migrate_backup_dir fails closed.
    let err = Engine::open(&db, OpenOptions::default().with_migrate("")).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Storage);

    // 2. migrate_backup_dir == db.parent() fails closed on existing DB AND on fresh DB.
    let err = Engine::open(&db, OpenOptions::default().with_migrate(dir.path())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Storage);
    let fresh_db = dir.path().join("fresh_collision.sqlite");
    let err = Engine::open(&fresh_db, OpenOptions::default().with_migrate(dir.path())).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Storage);
    assert!(!fresh_db.exists(), "collision refusal must not create fresh DB");

    // 3. PhysicalErasurePolicy mismatch refuses BEFORE mutating DB or writing backups.
    let backup_dir = dir.path().join("policy_backups");
    let mut mismatch_opts = OpenOptions::default().with_migrate(&backup_dir);
    mismatch_opts.config.physical_erasure_policy =
        Some(fathomdb_sdk::PhysicalErasurePolicy::Autonomous);
    let err = Engine::open(&db, mismatch_opts).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);
    assert_eq!(std::fs::read(&db).unwrap(), bytes_before, "policy refusal must not mutate DB");
    assert!(!backup_dir.exists(), "policy refusal must not write backup");

    // 4. Future Schema 43 fails closed with IncompatibleSchemaVersion.
    let future_db = dir.path().join("future43.sqlite");
    let conn = rusqlite::Connection::open(&future_db).unwrap();
    conn.execute_batch("CREATE TABLE t(x); PRAGMA user_version = 43;").unwrap();
    drop(conn);
    let err =
        Engine::open(&future_db, OpenOptions::default().with_migrate(&backup_dir)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::IncompatibleSchemaVersion);

    // 5. DatabaseLocked propagates on already-open Schema 41 DB.
    let live_db = dir.path().join("live41.sqlite");
    let live = Engine::open(&live_db, OpenOptions::default()).unwrap();
    let err = Engine::open(&live_db, OpenOptions::default().with_migrate(&backup_dir)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::DatabaseLocked);
    live.close().unwrap();

    // 6. EP-07: create_if_missing = false + migrate = true refuses missing DB with
    //    DatabaseNotFound without creating files or backups.
    let missing_db = dir.path().join("does_not_exist.sqlite");
    let mut no_create_opts = OpenOptions::default().with_migrate(&backup_dir);
    no_create_opts.create_if_missing = false;
    let err = Engine::open(&missing_db, no_create_opts).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::DatabaseNotFound);
    assert!(!missing_db.exists());

    // 7. Bare relative filename ("bare.sqlite") with backup_dir "." fails closed (parent collision).
    let err = Engine::open("bare_collision_test.sqlite", OpenOptions::default().with_migrate("."))
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Storage);

    // 8. M5: guard::path rejects embedded NUL in migrate_backup_dir with WriteValidation
    //    both when migrate=false and when migrate=true.
    let mut bad_opts = OpenOptions::default();
    bad_opts.migrate_backup_dir = Some(std::path::PathBuf::from("bad\0backup"));
    let err = Engine::open(dir.path().join("guard_check.sqlite"), bad_opts).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::WriteValidation);

    let err = Engine::open(
        dir.path().join("guard_nul_migrate.sqlite"),
        OpenOptions::default().with_migrate("bad\0dir"),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::WriteValidation);
}
