//! Slice 75 (`ALMOST-ESCAPE-HUNT`, FathomDB 0.8.39) — Feature-gated probes
//! requiring `operator`, `test-hooks`, `default-embedder`, and `tracing-spans`:
//! - `P75-1` `tracing-spans` concurrent telemetry & span-emission verification
//! - `P75-5` real `CandleBgeEmbedder` post-`close()` private CPU Rayon pool
//!   teardown while retaining `OpenedEngine` handles alive (both `FATHOMDB_CPU_PACING=0`
//!   and `FATHOMDB_CPU_PACING=1`, plus bit-exact vector equality).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

use fathomdb_engine::{
    EmbedderChoice, Engine, EngineConfig, HistogramSnapshot, InitialState, OpenedEngine,
    PreparedWrite, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyEntityClass,
    SearchFilter, SourceId,
};

/// Serializes all tests in this binary so thread-count assertions and process env overrides
/// cannot race across parallel `cargo test` worker threads.
static FG_THREAD_LOCK: Mutex<()> = Mutex::new(());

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

struct CountingSpanSubscriber {
    next_id: AtomicU64,
    spans_created: Arc<AtomicUsize>,
    spans_entered: Arc<AtomicUsize>,
}

impl tracing::Subscriber for CountingSpanSubscriber {
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        self.spans_created.fetch_add(1, Ordering::Relaxed);
        tracing::span::Id::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, _event: &tracing::Event<'_>) {}

    fn enter(&self, _span: &tracing::span::Id) {
        self.spans_entered.fetch_add(1, Ordering::Relaxed);
    }

    fn exit(&self, _span: &tracing::span::Id) {}
}

fn assert_histogram_invariants(name: &str, h: &HistogramSnapshot) {
    let bucket_sum: u64 = h.buckets.iter().copied().sum();
    assert_eq!(bucket_sum, h.count, "{name}: sum(buckets) != count");
    if let Some(mean) = h.sum_us.checked_div(h.count) {
        assert!(h.max_us >= mean);
        assert!(h.percentile_upper_us(1.0).unwrap() >= h.max_us);
    } else {
        assert_eq!(h.sum_us, 0);
        assert_eq!(h.max_us, 0);
    }
}

#[cfg(target_os = "linux")]
fn fathomdb_cpu_thread_count() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("read /proc/self/task")
        .flatten()
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("comm"))
                .map(|name| name.trim().starts_with("fathomdb-cpu-"))
                .unwrap_or(false)
        })
        .count()
}

#[cfg(target_os = "linux")]
fn non_candle_bp_thread_count() -> usize {
    std::fs::read_dir("/proc/self/task")
        .expect("read /proc/self/task")
        .flatten()
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("comm"))
                .map(|name| !name.trim().starts_with("candle-bp-"))
                .unwrap_or(true)
        })
        .count()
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
    let source = SourceId::new("slice75:fg").expect("source id");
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

#[test]
fn s75_fg_tracing_spans_telemetry_and_metrics_hammer() {
    let _serial = FG_THREAD_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("s75_tracing_spans.sqlite");
    let spans_created = Arc::new(AtomicUsize::new(0));
    let spans_entered = Arc::new(AtomicUsize::new(0));
    let subscriber = CountingSpanSubscriber {
        next_id: AtomicU64::new(1),
        spans_created: Arc::clone(&spans_created),
        spans_entered: Arc::clone(&spans_entered),
    };
    let dispatch = tracing::Dispatch::new(subscriber);

    tracing::dispatcher::with_default(&dispatch, || {
        let engine = Arc::new(
            Engine::open_with_choice(&db, EmbedderChoice::None)
                .expect("open tracing engine")
                .engine,
        );
        engine
            .write(&make_writes("doc", &["tracing span seed document".to_string()]))
            .expect("seed write");

        let mut workers = Vec::new();
        for t in 0..4usize {
            let eng = Arc::clone(&engine);
            let disp = dispatch.clone();
            workers.push(thread::spawn(move || {
                tracing::dispatcher::with_default(&disp, || {
                    for i in 0..15usize {
                        if t == 0 {
                            eng.write(&[PreparedWrite::Node {
                                kind: "doc".into(),
                                body: format!("tracing span write {i}"),
                                source_id: SourceId::new("src:trace").unwrap(),
                                logical_id: Some(format!("tr-{i}")),
                                state: InitialState::Active,
                                reason: None,
                                valid_from: None,
                                valid_until: None,
                                properties: None,
                            }])
                            .expect("concurrent write");
                        } else {
                            let _ = eng.search_text_only("tracing span").expect("search");
                            let _ = eng.read_catalog().expect("catalog");
                            let snap = eng.metrics_snapshot().expect("metrics");
                            assert_histogram_invariants("tracing.write_commit", &snap.write_commit);
                            assert_histogram_invariants(
                                "tracing.reader_pool_wait",
                                &snap.reader_pool_wait,
                            );
                        }
                    }
                });
            }));
        }
        for w in workers {
            w.join().expect("worker join");
        }
        let eng = Arc::try_unwrap(engine).expect("sole owner");
        eng.close().expect("close tracing engine");
    });

    assert!(
        spans_created.load(Ordering::Relaxed) > 0,
        "tracing-spans feature must emit >0 tracing spans during lifecycle operations"
    );
    assert!(
        spans_entered.load(Ordering::Relaxed) > 0,
        "tracing-spans feature must enter >0 tracing spans during lifecycle operations"
    );
}

#[test]
fn s75_fg_real_candle_bge_post_close_teardown_retained_handle() {
    let _serial = FG_THREAD_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().expect("tempdir");

    let bodies: Vec<String> = vec![
        "local database validates exact vector".to_string(),
        "stable kernel indexes compact ledger".to_string(),
        "atomic router schedules bounded batch".to_string(),
        "strict worker merges sorted bucket".to_string(),
        "retained handle teardown verification alpha".to_string(),
        "retained handle teardown verification bravo".to_string(),
    ];

    type StoredModeVectors<'a> = (&'a str, Vec<(u64, Vec<u8>)>);
    // Retain EVERY closed OpenedEngine handle alive until AFTER teardown assertions complete!
    let mut retained: Vec<OpenedEngine> = Vec::new();
    let mut stored_by_mode: Vec<StoredModeVectors<'_>> = Vec::new();

    for (label, pacing_val) in
        [("pacing_off_c1", "0"), ("pacing_on_c1", "1"), ("pacing_on_c2", "1")]
    {
        let _restore = EnvRestoreGuard::set(&[
            ("FATHOMDB_EMBED_DEVICE", Some("cpu")),
            ("CUDA_VISIBLE_DEVICES", Some("")),
            ("FATHOMDB_CPU_PACING", Some(pacing_val)),
        ]);

        #[cfg(target_os = "linux")]
        let (baseline_threads, baseline_non_bp) = {
            let settle = Instant::now() + Duration::from_secs(2);
            while fathomdb_cpu_thread_count() > 0 && Instant::now() < settle {
                thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(
                fathomdb_cpu_thread_count(),
                0,
                "{label}: stale fathomdb-cpu-* threads before cycle start"
            );
            (current_thread_count(), non_candle_bp_thread_count())
        };

        let db_path = dir.path().join(format!("retained_{label}.sqlite"));
        let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
        let opened = Engine::open_with_choice_and_config(&db_path, EmbedderChoice::Default, cfg)
            .unwrap_or_else(|e| panic!("open {label} engine: {e:?}"));
        opened.engine.configure_projections(&[dense_spec("doc")], &[]).expect("configure");
        opened.engine.write(&make_writes("doc", &bodies)).expect("write");

        // Run a foreground search while projection/drain runs, then finish drain.
        let mut filter = SearchFilter::default();
        filter.kind = Some("doc".into());
        let _ = opened.engine.search_filtered_with_limit("exact vector", Some(filter.clone()), 5);
        opened.engine.drain(120_000).expect("drain");

        let hits = opened
            .engine
            .search_filtered_with_limit("exact vector", Some(filter), 5)
            .expect("post-drain search");
        assert!(!hits.results.is_empty());
        assert!(hits.soft_fallback.is_none());

        #[cfg(target_os = "linux")]
        assert!(
            fathomdb_cpu_thread_count() >= 1,
            "{label}: expected live fathomdb-cpu-* threads while open"
        );

        // Close engine WITHOUT dropping `opened`!
        opened.engine.close().expect("close engine");
        retained.push(opened);

        // Assert strictly BEFORE dropping `retained` that zero fathomdb-cpu-* threads remain
        // and all engine-owned OS threads return to <= baseline (proving zero Arc cycle on
        // CandleBgeEmbedder). Note: `candle-core` lazily initializes one process-global
        // `candle-bp-*` Rayon pool on the first batched (batch_size > 1) forward pass, so
        // `pacing_on_c2` additionally verifies total `Threads:` does not grow past `baseline_threads`.
        #[cfg(target_os = "linux")]
        {
            let deadline = Instant::now() + Duration::from_secs(3);
            while (fathomdb_cpu_thread_count() > 0
                || non_candle_bp_thread_count() > baseline_non_bp)
                && Instant::now() < deadline
            {
                thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(
                fathomdb_cpu_thread_count(),
                0,
                "{label}: fathomdb-cpu-* threads leaked while OpenedEngine retained after close()"
            );
            let after_non_bp = non_candle_bp_thread_count();
            assert!(
                after_non_bp <= baseline_non_bp,
                "{label}: engine-owned OS threads leaked after close() with retained handle (before={baseline_non_bp}, after={after_non_bp})"
            );
            if label != "pacing_on_c1" {
                let after_threads = current_thread_count();
                assert!(
                    after_threads <= baseline_threads,
                    "{label}: total OS Threads grew across cycle (before={baseline_threads}, after={after_threads})"
                );
            }
        }

        stored_by_mode.push((label, load_stored_vectors(&db_path)));
    }

    // Confirm bit-exact embedding parity between FATHOMDB_CPU_PACING=0 and FATHOMDB_CPU_PACING=1!
    assert_eq!(stored_by_mode[0].1.len(), bodies.len());
    assert_eq!(
        stored_by_mode[0].1, stored_by_mode[1].1,
        "FATHOMDB_CPU_PACING=1 must match FATHOMDB_CPU_PACING=0 bit-for-bit"
    );
    assert_eq!(
        stored_by_mode[0].1, stored_by_mode[2].1,
        "second FATHOMDB_CPU_PACING=1 cycle must match baseline bit-for-bit"
    );

    // Explicitly retain until here.
    assert_eq!(retained.len(), 3);
    drop(retained);
}
