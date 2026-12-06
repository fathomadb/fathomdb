//! Slice 45 Items 2 & 4: Userspace FUSE `ENOSPC` and non-`hard_link` fallback tests.
//!
//! Driven by `scripts/tests/test_slice45_fuse_enospc_hardlink.py`, which mounts
//! a userspace `/dev/fuse` passthrough filesystem with fault-injected subpaths
//! and sets the target directory env vars before invoking:
//! `cargo test -p fathomdb-engine --features operator --test slice45_hardening_fuse -- --ignored --nocapture`

use std::path::PathBuf;

use fathomdb_engine::{CheckIntegrityOpts, Engine, InitialState, PreparedWrite, Section, SourceId};

fn assert_integrity_ok(engine: &Engine, context: &str) {
    let report = engine.check_integrity(CheckIntegrityOpts { full: true }).expect(context);
    assert!(
        matches!(report.physical, Section::Clean)
            && matches!(report.logical, Section::Clean)
            && matches!(report.semantic, Section::Clean),
        "{context}: expected all integrity sections Clean, got {report:?}"
    );
}

fn env_path(var: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_else(|| {
        panic!("{var} must be set; run via scripts/tests/test_slice45_fuse_enospc_hardlink.py")
    }))
}

fn assert_dir_has_no_backup_artifacts(dir: &std::path::Path) {
    let entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read backup dir")
        .map(|e| e.expect("dir entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries.is_empty(),
        "expected fail-closed cleanup in {}, found leftover artifacts: {entries:?}",
        dir.display()
    );
}

fn ensure_seeded_db(src_db: &std::path::Path) {
    if src_db.exists() {
        return;
    }
    let opened = Engine::open(src_db).expect("open seed db");
    let source = SourceId::new("slice45-fuse-seed").expect("source id");
    let batch: Vec<PreparedWrite> = (0..64)
        .map(|i| PreparedWrite::Node {
            kind: "note".to_string(),
            body: format!(
                "slice45 fuse hardening seed row {i:03} with enough text for fts5 and multi-page backup"
            ),
            source_id: source.clone(),
            logical_id: Some(format!("fuse-seed-{i:03}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect();
    opened.engine.write(&batch).expect("write seed batch");
    opened.engine.close().expect("close seed db");
}

#[test]
#[ignore = "driven by scripts/tests/test_slice45_fuse_enospc_hardlink.py"]
fn fuse_backup_enospc_fails_closed() {
    let src_db = env_path("FATHOMDB_SLICE45_FUSE_SRC_DB");
    ensure_seeded_db(&src_db);
    let dst_dir = env_path("FATHOMDB_SLICE45_FUSE_ENOSPC_DIR");
    let backup_path = dst_dir.join("backup_enospc.sqlite");

    let opened = Engine::open(&src_db).expect("open source db");
    let err = opened
        .engine
        .backup(&backup_path)
        .expect_err("Engine::backup onto ENOSPC FUSE dir must fail closed");
    let _ = err;

    assert_dir_has_no_backup_artifacts(&dst_dir);

    assert_integrity_ok(&opened.engine, "source db check_integrity after ENOSPC backup");
    opened.engine.close().expect("close source db");
}

#[test]
#[ignore = "driven by scripts/tests/test_slice45_fuse_enospc_hardlink.py"]
fn fuse_backup_hardlink_eperm_fallback() {
    let src_db = env_path("FATHOMDB_SLICE45_FUSE_SRC_DB");
    ensure_seeded_db(&src_db);
    let dst_dir = env_path("FATHOMDB_SLICE45_FUSE_EPERM_DIR");
    let backup_path = dst_dir.join("backup_eperm.sqlite");

    let opened = Engine::open(&src_db).expect("open source db");
    let report = opened
        .engine
        .backup(&backup_path)
        .expect("Engine::backup with EPERM hard_link fallback must succeed");
    assert!(backup_path.exists(), "backup file must exist after EPERM fallback");
    assert!(report.bytes > 0, "backup report must record non-zero bytes");
    opened.engine.close().expect("close source db");

    let verify_dir = tempfile::tempdir().expect("tempdir for backup verification");
    let verify_copy = verify_dir.path().join("backup_eperm.sqlite");
    std::fs::copy(&backup_path, &verify_copy).expect("copy backup off FUSE mount");
    let restored = Engine::open(&verify_copy).expect("open EPERM-fallback backup");
    assert_integrity_ok(&restored.engine, "check_integrity on EPERM-fallback backup");
    restored.engine.close().expect("close backup db");
}

#[test]
#[ignore = "driven by scripts/tests/test_slice45_fuse_enospc_hardlink.py"]
fn fuse_backup_hardlink_eopnotsupp_fallback() {
    let src_db = env_path("FATHOMDB_SLICE45_FUSE_SRC_DB");
    ensure_seeded_db(&src_db);
    let dst_dir = env_path("FATHOMDB_SLICE45_FUSE_EOPNOTSUPP_DIR");
    let backup_path = dst_dir.join("backup_eopnotsupp.sqlite");

    let opened = Engine::open(&src_db).expect("open source db");
    let report = opened
        .engine
        .backup(&backup_path)
        .expect("Engine::backup with EOPNOTSUPP hard_link fallback must succeed");
    assert!(backup_path.exists(), "backup file must exist after EOPNOTSUPP fallback");
    assert!(report.bytes > 0, "backup report must record non-zero bytes");
    opened.engine.close().expect("close source db");

    let verify_dir = tempfile::tempdir().expect("tempdir for backup verification");
    let verify_copy = verify_dir.path().join("backup_eopnotsupp.sqlite");
    std::fs::copy(&backup_path, &verify_copy).expect("copy backup off FUSE mount");
    let restored = Engine::open(&verify_copy).expect("open EOPNOTSUPP-fallback backup");
    assert_integrity_ok(&restored.engine, "check_integrity on EOPNOTSUPP-fallback backup");
    restored.engine.close().expect("close backup db");
}
