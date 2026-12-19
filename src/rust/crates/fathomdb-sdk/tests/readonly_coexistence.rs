//! Slice 30 (`S30-AC-1`) — `fathomdb_sdk::Engine::open_readonly` & `is_readonly` tests.

use fathomdb_sdk::{read, Engine, ErrorKind, InitialState, OpenOptions, PreparedWrite, SourceId};
use tempfile::tempdir;

#[test]
fn open_readonly_coexists_with_active_writer_and_refuses_writes() {
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("coexist.fdb");

    let writer = Engine::open(&db, OpenOptions::default()).expect("open writer");
    assert!(!writer.is_readonly());

    writer
        .write(&[PreparedWrite::Node {
            kind: "doc".to_owned(),
            body: "initial committed body".to_owned(),
            source_id: SourceId::new("sdk-ro:test").expect("source_id"),
            logical_id: Some("doc:1".to_owned()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("write initial");

    let reader = Engine::open_readonly(&db, OpenOptions::default()).expect("open_readonly");
    assert!(reader.is_readonly());

    let found = read::get(&reader, "doc:1", None)
        .expect("read::get on readonly")
        .expect("initial node visible");
    assert_eq!(found.body, "initial committed body");

    // External writer commits a second row while reader is open; reader observes it live.
    writer
        .write(&[PreparedWrite::Node {
            kind: "doc".to_owned(),
            body: "second committed body".to_owned(),
            source_id: SourceId::new("sdk-ro:test").expect("source_id"),
            logical_id: Some("doc:2".to_owned()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("write second");

    let second = read::get(&reader, "doc:2", None)
        .expect("read::get second on readonly")
        .expect("second node visible live");
    assert_eq!(second.body, "second committed body");

    // Mutating through the read-only handle fails closed with ErrorKind::ReadOnly.
    let err = reader
        .write(&[PreparedWrite::Node {
            kind: "doc".to_owned(),
            body: "blocked".to_owned(),
            source_id: SourceId::new("sdk-ro:test").expect("source_id"),
            logical_id: Some("doc:3".to_owned()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect_err("write on readonly must fail");
    assert_eq!(err.kind(), ErrorKind::ReadOnly);

    // Explicit with_create_if_missing(false) is accepted on an existing store.
    let reader2 = Engine::open_readonly(&db, OpenOptions::default().with_create_if_missing(false))
        .expect("open_readonly with explicit create_if_missing=false");
    assert!(reader2.is_readonly());

    // PartialEq ignores internal explicit_create_if_missing tracking; setting
    // `create_if_missing = false` after `with_create_if_missing(true)` succeeds.
    assert_eq!(OpenOptions::default(), OpenOptions::default().with_create_if_missing(true));
    let mut overridden = OpenOptions::default().with_create_if_missing(true);
    overridden.create_if_missing = false;
    let reader3 = Engine::open_readonly(&db, overridden)
        .expect("create_if_missing reset to false must succeed on open_readonly");
    assert!(reader3.is_readonly());

    // Builder helpers `with_config` and `with_default_embedder` construct cleanly.
    let built = OpenOptions::default()
        .with_config(fathomdb_sdk::EngineConfig::default())
        .with_default_embedder(false);
    assert_eq!(built, OpenOptions::default());

    reader3.close().expect("close reader3");
    reader2.drain(1_000).expect("ro drain succeeds");
    reader2.close().expect("close reader2");
    reader.drain(1_000).expect("ro drain succeeds");
    reader.close().expect("close reader");
    writer.close().expect("close writer");
}

#[test]
fn open_readonly_rejects_write_or_migrate_options_before_touching_disk() {
    let dir = tempdir().expect("tempdir");
    let missing = dir.path().join("never-created.fdb");
    let backup_dir = dir.path().join("bak");

    let mut opt_migrate = OpenOptions::default();
    opt_migrate.migrate = true;
    let err = Engine::open_readonly(&missing, opt_migrate)
        .expect_err("migrate=true must fail on open_readonly");
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);

    let mut opt_backup = OpenOptions::default();
    opt_backup.migrate_backup_dir = Some(backup_dir.clone());
    let err = Engine::open_readonly(&missing, opt_backup)
        .expect_err("migrate_backup_dir must fail on open_readonly");
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);

    let err = Engine::open_readonly(&missing, OpenOptions::default().with_migrate(&backup_dir))
        .expect_err("with_migrate must fail on open_readonly");
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);

    let err = Engine::open_readonly(&missing, OpenOptions::default().with_create_if_missing(true))
        .expect_err("explicit with_create_if_missing(true) must fail on open_readonly");
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);

    assert!(!missing.exists(), "invalid options must fail before touching disk");
    assert!(
        !dir.path().join("never-created.fdb.rlock").exists(),
        "invalid options must not create .rlock"
    );
}

#[test]
fn open_readonly_missing_path_returns_database_not_found_with_zero_sidecars() {
    let dir = tempdir().expect("tempdir");
    let missing = dir.path().join("absent.fdb");

    let err = Engine::open_readonly(&missing, OpenOptions::default())
        .expect_err("missing path must fail");
    assert_eq!(err.kind(), ErrorKind::DatabaseNotFound);
    assert!(!missing.exists());
    assert!(!dir.path().join("absent.fdb.rlock").exists());
    assert!(!dir.path().join("absent.fdb.lock").exists());
}
