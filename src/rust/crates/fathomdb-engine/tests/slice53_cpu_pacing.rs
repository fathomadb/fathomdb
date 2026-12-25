//! Slice 53 (`ADR #115`) black-box real-DB + real cached BGE integration tests:
//! - Paced CPU ingest with exact-token-length bucketing (real SQLite + cached BGE)
//! - `FATHOMDB_CPU_PACING=0` runtime kill-switch parity
//! - Concurrent `Engine::write` (`SyncMode::Full`) during active background projection
//! - Drop-clean private Rayon CPU pool teardown (`Threads:` bound-polled on Linux)

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fathomdb_engine::{
    EmbedderChoice, Engine, EngineConfig, InitialState, PreparedWrite, ProjectionRole,
    ProjectionSpec, ProjectionVector, PropertyEntityClass, SearchFilter, SourceId, SyncMode,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvRestoreGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

impl EnvRestoreGuard {
    fn set(pairs: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(pairs.len());
        for &(k, v) in pairs {
            saved.push((k, std::env::var(k).ok()));
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
        Self { saved }
    }
}

impl Drop for EnvRestoreGuard {
    fn drop(&mut self) {
        for (k, prev) in self.saved.iter().rev() {
            match prev {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn fathomdb_cpu_thread_count() -> usize {
    let Ok(entries) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("comm"))
                .map(|name| name.trim().starts_with("fathomdb-cpu-"))
                .unwrap_or(false)
        })
        .count()
}

fn dense_spec(kind: &str) -> ProjectionSpec {
    ProjectionSpec {
        name: "dense".to_string(),
        roles: [ProjectionRole::Searchable].into_iter().collect(),
        fts: None,
        vector: Some(ProjectionVector {
            embedder: None,
            dense_readiness: None,
            kinds: Some(vec![kind.to_string()]),
        }),
        source: None,
        entity_class: PropertyEntityClass::Node,
    }
}

fn make_writes(kind: &str, bodies: &[String]) -> Vec<PreparedWrite> {
    let source = SourceId::new("slice53:blackbox").expect("source id");
    bodies
        .iter()
        .enumerate()
        .map(|(i, body)| PreparedWrite::Node {
            kind: kind.to_string(),
            body: body.clone(),
            source_id: source.clone(),
            logical_id: Some(format!("{kind}-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect()
}

fn load_stored_vectors(db_path: &std::path::Path) -> Vec<(u64, Vec<u8>)> {
    let conn = rusqlite::Connection::open(db_path).expect("open sqlite");
    let mut stmt = conn
        .prepare("SELECT rowid, embedding FROM _fathomdb_vector_f32 ORDER BY rowid ASC")
        .expect("prepare vector query");
    stmt.query_map([], |row| Ok((row.get::<_, u64>(0)?, row.get::<_, Vec<u8>>(1)?)))
        .expect("query vectors")
        .map(Result::unwrap)
        .collect()
}

#[cfg(target_os = "linux")]
fn current_thread_count() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
    status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .expect("parse Threads:")
}

#[test]
fn paced_cpu_ingest_matches_kill_switch_bit_for_bit_and_tears_down_cleanly() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    std::env::set_var("FATHOMDB_EMBED_DEVICE", "cpu");

    let dir = tempfile::tempdir().expect("tempdir");
    // Mix of repeated exact-length groups + unique lengths to exercise both
    // multi-row exact-length micro-batches and singletons.
    let bodies: Vec<String> = vec![
        "local database validates exact vector".to_string(),
        "stable kernel indexes compact ledger".to_string(),
        "atomic router schedules bounded batch".to_string(),
        "strict worker merges sorted bucket".to_string(),
        "local database validates exact vector in shard alpha".to_string(),
        "stable kernel indexes compact ledger in shard bravo".to_string(),
        "unique length document describing SQLite WAL durability with concurrent readers"
            .to_string(),
        "short note".to_string(),
    ];

    // 1. Kill-switch off (legacy FIFO batch=1)
    let base_db = dir.path().join("base.sqlite");
    std::env::set_var("FATHOMDB_CPU_PACING", "0");
    {
        let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
        let opened = Engine::open_with_choice_and_config(&base_db, EmbedderChoice::Default, cfg)
            .expect("open base engine");
        opened.engine.configure_projections(&[dense_spec("doc")], &[]).expect("configure");
        opened.engine.write(&make_writes("doc", &bodies)).expect("write base");
        opened.engine.drain(120_000).expect("drain base");
        let readiness = opened.engine.read_embedding_readiness().expect("readiness");
        assert_eq!(readiness.pending_count, 0);
        opened.engine.close().expect("close base");
    }

    // 2. Paced CPU mode on (exact-token-length micro-batching + foreground yield)
    let paced_db = dir.path().join("paced.sqlite");
    #[cfg(target_os = "linux")]
    let threads_before = current_thread_count();
    std::env::set_var("FATHOMDB_CPU_PACING", "1");
    std::env::set_var("FATHOMDB_PROJECTION_MAX_BATCH", "8");
    std::env::set_var("FATHOMDB_PROJECTION_TOKEN_BUDGET", "256");
    std::env::set_var("FATHOMDB_PROJECTION_MAX_ACTIVE", "1");
    std::env::set_var("FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG", "4");
    std::env::set_var("FATHOMDB_PROJECTION_YIELD_MAX_MS", "50");
    {
        let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
        let opened = Engine::open_with_choice_and_config(&paced_db, EmbedderChoice::Default, cfg)
            .expect("open paced engine");
        opened.engine.configure_projections(&[dense_spec("doc")], &[]).expect("configure");
        opened.engine.write(&make_writes("doc", &bodies)).expect("write paced");
        opened.engine.drain(120_000).expect("drain paced");
        let readiness = opened.engine.read_embedding_readiness().expect("readiness");
        assert_eq!(readiness.pending_count, 0);

        let mut filter = SearchFilter::default();
        filter.kind = Some("doc".to_string());
        let hits = opened
            .engine
            .search_filtered_with_limit("exact vector storage", Some(filter), 5)
            .expect("search paced");
        assert!(!hits.results.is_empty());
        assert!(hits.soft_fallback.is_none());

        opened.engine.close().expect("close paced");
    }
    std::env::remove_var("FATHOMDB_CPU_PACING");

    // Bound-poll Linux thread count after Engine::close() to confirm zero leaked CPU pool threads.
    #[cfg(target_os = "linux")]
    {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut observed = current_thread_count();
        while observed > threads_before && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
            observed = current_thread_count();
        }
        assert!(
            observed <= threads_before,
            "Engine::close must tear down private CPU Rayon pool threads cleanly (before={threads_before}, after={observed})"
        );
    }

    // Compare stored raw f32 embedding blobs byte-for-byte across all rows.
    let base_vecs = load_stored_vectors(&base_db);
    let paced_vecs = load_stored_vectors(&paced_db);
    assert_eq!(base_vecs.len(), bodies.len());
    assert_eq!(
        base_vecs, paced_vecs,
        "exact-length paced vectors must be byte-identical to batch=1"
    );
}

#[test]
fn concurrent_sync_full_writes_succeed_during_active_paced_projection() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    std::env::set_var("FATHOMDB_EMBED_DEVICE", "cpu");
    std::env::set_var("FATHOMDB_CPU_PACING", "1");

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("concurrent-full-sync.sqlite");
    let cfg = EngineConfig {
        sync_mode: Some(SyncMode::Full),
        scheduler_runtime_threads: Some(2),
        ..EngineConfig::default()
    };
    let opened = Engine::open_with_choice_and_config(&db_path, EmbedderChoice::Default, cfg)
        .expect("open SyncMode::Full engine");
    opened.engine.configure_projections(&[dense_spec("bg")], &[]).expect("configure");

    // Seed a small foreground `doc` corpus and drain it first so filtered foreground searches
    // stay degradation-free while `bg` projects concurrently.
    let doc_bodies: Vec<String> = (0..8)
        .map(|i| format!("indexed document {i} about paced projection sync durability"))
        .collect();
    opened.engine.write(&make_writes("doc", &doc_bodies)).expect("write docs");
    opened.engine.drain(120_000).expect("drain docs");

    // Seed background backlog so projection workers are actively running.
    let bg_bodies: Vec<String> = (0..40)
        .map(|i| format!("background document {i} testing paced projection under full sync"))
        .collect();
    opened.engine.write(&make_writes("bg", &bg_bodies)).expect("write bg backlog");

    // Concurrent foreground writes (`SyncMode::Full`) + foreground hybrid search while projection runs.
    let engine = Arc::new(opened.engine);
    let writer_engine = Arc::clone(&engine);
    let writer = thread::spawn(move || {
        for i in 0..10 {
            let w = make_writes("fg", &[format!("foreground full sync write {i}")]);
            writer_engine.write(&w).expect("concurrent SyncMode::Full write must succeed");
        }
    });
    let mut doc_filter = SearchFilter::default();
    doc_filter.kind = Some("doc".to_string());
    for _ in 0..5 {
        let r = engine
            .search_filtered_with_limit("paced projection sync", Some(doc_filter.clone()), 5)
            .expect("concurrent search");
        assert!(r.soft_fallback.is_none());
    }
    writer.join().expect("writer thread join");

    engine.drain(120_000).expect("drain after concurrent writes");
    assert_eq!(engine.read_embedding_readiness().expect("readiness").pending_count, 0);
    let engine = Arc::try_unwrap(engine).expect("sole engine owner");
    engine.close().expect("close engine");
    std::env::remove_var("FATHOMDB_CPU_PACING");
}

#[test]
fn engine_close_tears_down_cpu_pool_while_handle_retained() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().expect("tempdir");

    for (label, pacing_env) in [("default_off", None), ("paced_on", Some("1"))] {
        let _restore = EnvRestoreGuard::set(&[
            ("FATHOMDB_EMBED_DEVICE", Some("cpu")),
            ("CUDA_VISIBLE_DEVICES", Some("")),
            ("FATHOMDB_CPU_PACING", pacing_env),
        ]);

        #[cfg(target_os = "linux")]
        let (threads_before, cpu_threads_before) = {
            // Wait briefly for any prior test's OS threads to exit cleanly.
            let settle = Instant::now() + Duration::from_secs(2);
            while fathomdb_cpu_thread_count() > 0 && Instant::now() < settle {
                thread::sleep(Duration::from_millis(20));
            }
            (current_thread_count(), fathomdb_cpu_thread_count())
        };

        let db_path = dir.path().join(format!("close_retained_{label}.sqlite"));
        let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
        let opened = Engine::open_with_choice_and_config(&db_path, EmbedderChoice::Default, cfg)
            .unwrap_or_else(|e| panic!("open {label} engine: {e:?}"));
        opened.engine.configure_projections(&[dense_spec("doc")], &[]).expect("configure");
        opened
            .engine
            .write(&make_writes(
                "doc",
                &[
                    "retained handle close regression alpha".to_string(),
                    "retained handle close regression bravo".to_string(),
                ],
            ))
            .expect("write");
        opened.engine.drain(120_000).expect("drain");

        #[cfg(target_os = "linux")]
        assert!(
            fathomdb_cpu_thread_count() >= 1,
            "{label}: expected private fathomdb-cpu-* threads while engine open"
        );

        // Close the engine while keeping `opened` ALIVE on the stack!
        opened.engine.close().expect("close engine");

        #[cfg(target_os = "linux")]
        {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut observed_threads = current_thread_count();
            let mut observed_cpu_threads = fathomdb_cpu_thread_count();
            while (observed_cpu_threads > 0 || observed_threads > threads_before)
                && Instant::now() < deadline
            {
                thread::sleep(Duration::from_millis(20));
                observed_threads = current_thread_count();
                observed_cpu_threads = fathomdb_cpu_thread_count();
            }
            assert_eq!(
                observed_cpu_threads, 0,
                "{label}: Engine::close(&self) must drop CandleBgeEmbedder & fathomdb-cpu-* threads BEFORE drop(opened) (before={cpu_threads_before}, after={observed_cpu_threads})"
            );
            assert!(
                observed_threads <= threads_before,
                "{label}: total Threads: must return to baseline after Engine::close(&self) before drop(opened) (before={threads_before}, after={observed_threads})"
            );
        }

        // Drop `opened` only AFTER asserting close-time thread teardown above.
        drop(opened);
    }
}
