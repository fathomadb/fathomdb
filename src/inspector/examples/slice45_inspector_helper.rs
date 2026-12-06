//! Slice 45 Item 6: `fathomdb-inspector` lifecycle soak helper.
//!
//! Uses `OwnedWorker::spawn` and `crate::process::BUILD` so `INSPECTOR_BUILD`,
//! inherited fd `3`, sibling `work`/`view` directories, and the 6-var
//! `env_clear()` contract are satisfied natively.
//!
//! Usage:
//!   `slice45_inspector_helper <inspector_exe> <db_path>`

#![allow(dead_code)]

#[cfg(target_os = "linux")]
#[path = "../src/admission.rs"]
mod admission;
#[cfg(target_os = "linux")]
#[path = "../src/export.rs"]
mod export;
#[cfg(target_os = "linux")]
#[path = "../src/failure.rs"]
mod failure;
#[cfg(target_os = "linux")]
#[path = "../src/policy.rs"]
mod policy;
#[cfg(target_os = "linux")]
#[path = "../src/process.rs"]
mod process;
#[cfg(target_os = "linux")]
#[path = "../src/session.rs"]
mod session;
#[cfg(target_os = "linux")]
#[path = "../src/storage.rs"]
mod storage;
#[cfg(target_os = "linux")]
#[path = "../src/tree.rs"]
mod tree;
#[cfg(target_os = "linux")]
#[path = "../src/window.rs"]
mod window;
#[cfg(target_os = "linux")]
#[path = "../src/worker.rs"]
mod worker;

#[cfg(target_os = "linux")]
fn main() {
    let mut args = std::env::args_os().skip(1);
    let exe = std::path::PathBuf::from(args.next().expect("missing <inspector_exe>"));
    let db_path = std::path::PathBuf::from(args.next().expect("missing <db_path>"));
    let scratch = tempfile::tempdir().expect("create inspector scratch tempdir");
    let scratch_canon = scratch.path().canonicalize().expect("canonicalize scratch");

    let initial = serde_json::json!({
        "path": db_path.to_string_lossy(),
        "policy": policy::Policy::default(),
    });
    let mut owned = process::OwnedWorker::spawn(&exe, &scratch_canon, initial)
        .expect("OwnedWorker::spawn must succeed");
    let _build = process::BUILD;
    let catalog = owned
        .call_with_cancel(serde_json::json!({ "op": "catalog" }), || false)
        .expect("inspector catalog request must succeed");
    assert_eq!(
        catalog.get("status").and_then(|v| v.as_str()),
        Some("complete"),
        "unexpected inspector catalog response: {catalog}"
    );
    owned.close().expect("OwnedWorker::close must succeed");
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("unsupported_platform: fathomdb-inspector is Linux-only");
    std::process::exit(1);
}
