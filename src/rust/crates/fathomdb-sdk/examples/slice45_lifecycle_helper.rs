//! Slice 45 Item 6: Minimal `fathomdb-sdk` lifecycle soak helper.
//!
//! Usage:
//!   `slice45_lifecycle_helper <db_path> <backup_path> <iteration>`
//!
//! Opens `<db_path>` with `use_default_embedder: false` (deterministic lexical
//! mode without downloading weights), writes a node batch, runs a search,
//! compacts, backs up to `<backup_path>`, and closes cleanly.

use std::path::PathBuf;

use fathomdb_sdk::{Engine, InitialState, OpenOptions, PreparedWrite, SearchOptions, SourceId};

fn main() -> fathomdb_sdk::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let db_path = PathBuf::from(args.next().expect("missing <db_path>"));
    let backup_path = PathBuf::from(args.next().expect("missing <backup_path>"));
    let iteration: u64 = args
        .next()
        .expect("missing <iteration>")
        .to_string_lossy()
        .parse()
        .expect("iteration must be u64");

    let opts = OpenOptions { use_default_embedder: false, ..OpenOptions::default() };
    let engine = Engine::open(&db_path, opts)?;
    let source = SourceId::new("slice45-lifecycle-soak").expect("valid source id");
    let writes: Vec<PreparedWrite> = (0..16)
        .map(|i| PreparedWrite::Node {
            kind: "note".to_string(),
            body: format!("slice45 lifecycle soak iteration {iteration} item {i} alpha river"),
            source_id: source.clone(),
            logical_id: Some(format!("soak-iter-{iteration}-node-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect();
    engine.write(&writes)?;

    let hits = engine.search("alpha", SearchOptions::default())?;
    assert!(!hits.results.is_empty(), "expected search hits after write");

    let _compact = engine.compact(16)?;
    let backup = engine.backup(&backup_path)?;
    assert!(backup.bytes > 0, "backup bytes must be > 0");

    engine.close()?;
    Ok(())
}
