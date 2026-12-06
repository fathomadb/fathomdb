//! Slice 45 Item 1: Real `CandleBgeEmbedder` + Tegra CUDA concurrent
//! `Engine::backup()` / `Engine::compact()` while BGE CUDA projection batches
//! are actively draining.
//!
//! Run explicitly on Jetson Orin (`10.83.10.13`):
//! ```text
//! cargo test --locked -p fathomdb-engine --features embed-cuda,operator \
//!   --test slice45_gpu_backup_compact -- --ignored --exact --nocapture
//! ```
#![cfg(all(feature = "embed-cuda", feature = "operator"))]

use std::process::Command;
use std::sync::{Arc, Barrier};
use std::thread;

use fathomdb_embedder::{CudaAllocatorPath, EffectiveEmbedDevice};
use fathomdb_engine::{
    verify_export_file, CheckIntegrityOpts, CudaPoolMode, EmbedderChoice, Engine, EngineConfig,
    InitialState, PreparedWrite, Section, SourceId,
};

const CHILD_ENV: &str = "FATHOMDB_TEST_SLICE45_GPU_BACKUP_COMPACT_CHILD";
const TEST_NAME: &str = "gpu_tegra_bge_concurrent_backup_and_compact";

fn node_write(logical_id: &str, body: &str, source_id: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "note".to_owned(),
        body: body.to_owned(),
        source_id: SourceId::new(source_id).expect("valid source id"),
        logical_id: Some(logical_id.to_owned()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn assert_integrity_clean(engine: &Engine, label: &str) {
    let report = engine
        .check_integrity(CheckIntegrityOpts { full: true })
        .unwrap_or_else(|e| panic!("{label}: check_integrity failed: {e:?}"));
    assert_eq!(
        report.physical,
        Section::Clean,
        "{label}: physical findings: {:?}",
        report.physical
    );
    assert_eq!(report.logical, Section::Clean, "{label}: logical findings: {:?}", report.logical);
    assert_eq!(
        report.semantic,
        Section::Clean,
        "{label}: semantic findings: {:?}",
        report.semantic
    );
}

fn run_child() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("tegra_gpu_backup_compact.sqlite");

    let cfg = EngineConfig { cuda_pool: Some(CudaPoolMode::On), ..EngineConfig::default() };
    let opened = Engine::open_with_choice_and_config(&db_path, EmbedderChoice::Default, cfg)
        .expect("open Engine with real CandleBgeEmbedder on CUDA");

    let resolution =
        opened.report.embedder_device_resolution.clone().expect("embedder device resolution");
    let EffectiveEmbedDevice::Cuda(info) = &resolution.effective_device else {
        panic!("expected EffectiveEmbedDevice::Cuda, got {resolution:?}");
    };
    let allocator =
        info.cuda_allocator.as_ref().expect("expected cuda_allocator report on tegra-pool build");
    assert_eq!(
        allocator.path.map(CudaAllocatorPath::as_str),
        Some("private"),
        "expected tegra-pool status=\"private\", got {allocator:?}"
    );
    println!("slice45-gpu-child: cuda:{} {:?} allocator_path=private", info.ordinal, info.name);

    let engine = Arc::new(opened.engine);

    // 1. Pre-seed deleted/purged rows so `auto_vacuum == 2` and `freelist_before > 0`.
    let mut seed_batch = Vec::with_capacity(240);
    for i in 0..240 {
        let src = if i % 2 == 0 { "src-erase" } else { "src-keep" };
        let body =
            format!("slice45 gpu backup compact preseed row {i:03} padding {}", "x".repeat(512));
        seed_batch.push(node_write(&format!("pre-{i:03}"), &body, src));
    }
    engine.write(&seed_batch).expect("seed write");
    engine.drain(120_000).expect("drain preseed batch");
    engine.erase_source("src-erase").expect("erase preseed source");
    let _ = engine.compact(0).expect("checkpoint WAL before compact");

    {
        let conn = rusqlite::Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open ro conn for pragma check");
        let auto_vacuum: i64 =
            conn.query_row("PRAGMA auto_vacuum", [], |row| row.get(0)).expect("auto_vacuum");
        assert_eq!(auto_vacuum, 2, "expected incremental auto_vacuum == 2");
        let freelist_before: i64 =
            conn.query_row("PRAGMA freelist_count", [], |row| row.get(0)).expect("freelist_count");
        assert!(freelist_before > 0, "expected freelist_before > 0, got {freelist_before}");
        println!("slice45-gpu-child: auto_vacuum={auto_vacuum} freelist_before={freelist_before}");
    }

    // 2. Overlap `Engine::backup()` + `Engine::compact(max_pages)` while BGE CUDA
    //    projection batches are actively draining.
    let backup_path = dir.path().join("gpu_concurrent_backup.sqlite");
    let barrier = Arc::new(Barrier::new(3));

    let w_engine = Arc::clone(&engine);
    let w_barrier = Arc::clone(&barrier);
    let writer = thread::spawn(move || {
        w_barrier.wait();
        for batch_idx in 0..6 {
            let batch: Vec<PreparedWrite> = (0..16)
                .map(|j| {
                    node_write(
                        &format!("live-{batch_idx}-{j}"),
                        &format!(
                            "concurrent gpu projection batch {batch_idx} item {j} semantic text"
                        ),
                        "src-live",
                    )
                })
                .collect();
            w_engine.write(&batch).expect("concurrent live write");
            if batch_idx == 2 {
                w_engine.drain(60_000).expect("intermediate GPU projection drain");
            }
        }
    });

    let b_engine = Arc::clone(&engine);
    let b_barrier = Arc::clone(&barrier);
    let b_path = backup_path.clone();
    let backup_thread = thread::spawn(move || {
        b_barrier.wait();
        b_engine.backup(&b_path).expect("concurrent Engine::backup")
    });

    barrier.wait();
    let compact_report = engine.compact(4096).expect("concurrent Engine::compact");
    let backup_report = backup_thread.join().expect("backup thread join");
    writer.join().expect("writer thread join");

    engine.drain(120_000).expect("final GPU projection drain");

    assert!(
        compact_report.pages_reclaimed > 0,
        "expected pages_reclaimed > 0, got {compact_report:?}"
    );
    assert_integrity_clean(&engine, "primary-after-overlap");

    let verified = verify_export_file(&backup_path).expect("verify_export_file on backup");
    assert_eq!(verified.sha256, backup_report.sha256);

    let backup_opened =
        Engine::open_with_choice(&backup_path, EmbedderChoice::None).expect("open backup db");
    assert_integrity_clean(&backup_opened.engine, "backup-opened");
    backup_opened.engine.close().expect("close backup db");

    let engine = Arc::try_unwrap(engine).expect("only engine owner remains");
    engine.close().expect("close primary db");
}

#[test]
#[ignore = "requires Tegra/CUDA hardware and pre-warmed offline BGE weights; run explicitly on Jetson Orin"]
fn gpu_tegra_bge_concurrent_backup_and_compact() {
    if std::env::var_os(CHILD_ENV).is_some() {
        run_child();
        return;
    }
    let exe = std::env::current_exe().expect("test binary");
    let output = Command::new(exe)
        .args(["--exact", TEST_NAME, "--ignored", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, "1")
        .env("FATHOMDB_EMBED_DEVICE", "cuda:0")
        .env("FATHOMDB_POOL_MODE", "private")
        .output()
        .expect("spawn child process");
    assert!(
        output.status.success(),
        "slice45_gpu_backup_compact child failed: status={:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
