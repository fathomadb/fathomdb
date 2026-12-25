//! Slice 53 (`ADR #115`) Empirical 5-Caveat Qualification Harness (`$0.00` offline).
//!
//! Subcommands (each runs in its own fresh OS process for clean `VmHWM` and env state):
//!   gate13 <db_path> <num_rows> <short10k|representative10k|mixed|--corpus-file <path> [--expected-sha256 <hex>]> <timeout_ms> [--finish-for-equiv <max_ms>]
//!   gate2  <db_path> <bg_rows> <n_queries> <think_ms> <doc_rows> <short10k|mixed|representative10k|--corpus-file <path> [--expected-sha256 <hex>]>
//!   exact_10k_equiv [--require-mean-vec-byte-eq] <base_db> <cand_db>
//!   seed_cli_consumer <db_path>

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use fathomdb_embedder::resolve_cpu_rayon_threads;
use fathomdb_engine::{
    EmbedderChoice, Engine, EngineConfig, InitialState, PreparedWrite, ProjectionRole,
    ProjectionSpec, ProjectionVector, PropertyEntityClass, PropertyValue, SearchFilter, SourceId,
    SyncMode,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const CANONICAL_SCALE_10K_SHA256: &str =
    "ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e";

const SUBJECTS: &[&str] = &[
    "compiler",
    "database",
    "scheduler",
    "allocator",
    "router",
    "planner",
    "encoder",
    "index",
    "kernel",
    "cache",
    "worker",
    "parser",
    "snapshot",
    "manifest",
    "replica",
    "gateway",
];
const VERBS: &[&str] = &[
    "validates",
    "indexes",
    "schedules",
    "compacts",
    "batches",
    "streams",
    "protects",
    "traces",
    "merges",
    "encodes",
    "routes",
    "checks",
    "commits",
    "scans",
    "filters",
    "stores",
];
const OBJECTS: &[&str] = &[
    "segment", "journal", "query", "vector", "ledger", "record", "bucket", "window", "token",
    "cursor", "packet", "table", "graph", "branch", "block", "batch",
];
const ADJECTIVES: &[&str] = &[
    "local", "durable", "bounded", "packed", "exact", "atomic", "frozen", "active", "compact",
    "stable", "strict", "sorted", "queued", "finite", "merged", "linear",
];

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn short_sentence(idx: usize, seed: u64) -> String {
    let mut s = seed ^ ((idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let a = ADJECTIVES[(xorshift64(&mut s) as usize) % ADJECTIVES.len()];
    let sub = SUBJECTS[(xorshift64(&mut s) as usize) % SUBJECTS.len()];
    let v = VERBS[(xorshift64(&mut s) as usize) % VERBS.len()];
    let b = ADJECTIVES[(xorshift64(&mut s) as usize) % ADJECTIVES.len()];
    let obj = OBJECTS[(xorshift64(&mut s) as usize) % OBJECTS.len()];
    match idx % 5 {
        0 => format!("{a} {sub} {v} {b} {obj} #{idx}"),
        1 => format!("{sub} {v} the {b} {obj} in shard {idx}"),
        2 => format!("note {idx}: {a} {sub} {v} {obj} data"),
        3 => format!("{a} {sub} {v} {b} {obj} state cleanly ({idx})"),
        _ => format!("{sub} {v} {a} {obj} entry {idx} verified"),
    }
}

fn mixed_doc(idx: usize, seed: u64) -> String {
    let mut s = seed ^ ((idx as u64).wrapping_mul(0xD1B5_4A32_D192_ED03));
    let r = xorshift64(&mut s) % 100;
    let target_sentences = if r < 60 {
        1
    } else if r < 85 {
        4
    } else if r < 95 {
        14
    } else {
        45
    };
    let mut out = String::new();
    for j in 0..target_sentences {
        if j > 0 {
            out.push(' ');
        }
        out.push_str(&short_sentence(idx * 97 + j, seed));
        out.push('.');
    }
    out
}

enum CorpusSpec {
    Named(String),
    File { path: PathBuf, expected_sha256: Option<String> },
}

struct LoadedCorpus {
    label: String,
    provenance: String,
    file_sha256: Option<String>,
    bodies: Vec<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn load_corpus(spec: &CorpusSpec, count: usize, seed: u64) -> LoadedCorpus {
    match spec {
        CorpusSpec::Named(name) => {
            let provenance = match name.as_str() {
                "representative10k" => "representative_synthetic",
                "short10k" => "synthetic_short10k",
                "mixed" => "synthetic_mixed",
                other => other,
            };
            let bodies: Vec<String> = (0..count)
                .map(|i| match name.as_str() {
                    "mixed" | "representative10k" => mixed_doc(i, seed),
                    _ => short_sentence(i, seed),
                })
                .collect();
            LoadedCorpus {
                label: name.clone(),
                provenance: provenance.to_string(),
                file_sha256: None,
                bodies,
            }
        }
        CorpusSpec::File { path, expected_sha256 } => {
            let raw = fs::read(path).unwrap_or_else(|e| {
                panic!("failed to read corpus file {}: {e}", path.display());
            });
            let actual_sha = sha256_hex(&raw);
            if let Some(expected) = expected_sha256 {
                assert_eq!(
                    actual_sha,
                    expected.to_ascii_lowercase(),
                    "corpus SHA-256 mismatch for {}: actual={actual_sha} expected={expected}",
                    path.display()
                );
            }
            let parsed: Value = serde_json::from_slice(&raw).expect("parse corpus JSON");
            let mut extracted = Vec::new();
            let items = parsed
                .as_array()
                .or_else(|| parsed.get("documents").and_then(Value::as_array))
                .or_else(|| parsed.get("rows").and_then(Value::as_array))
                .or_else(|| parsed.get("records").and_then(Value::as_array))
                .expect("corpus JSON must be an array or contain documents/rows/records array");
            for item in items.iter().take(count) {
                let text = item
                    .as_str()
                    .or_else(|| item.get("body").and_then(Value::as_str))
                    .or_else(|| item.get("text").and_then(Value::as_str))
                    .or_else(|| item.get("content").and_then(Value::as_str))
                    .expect("corpus item must have string body/text/content");
                extracted.push(text.to_string());
            }
            assert!(
                extracted.len() >= count,
                "corpus file {} has only {} items, needed {count}",
                path.display(),
                extracted.len()
            );
            let provenance = if actual_sha == CANONICAL_SCALE_10K_SHA256 {
                "scale-10k.json".to_string()
            } else {
                "external_corpus_file".to_string()
            };
            LoadedCorpus {
                label: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "corpus_file".to_string()),
                provenance,
                file_sha256: Some(actual_sha),
                bodies: extracted,
            }
        }
    }
}

fn make_writes_from_bodies(kind: &str, bodies: &[String]) -> Vec<PreparedWrite> {
    let source_id = SourceId::new("slice53:qual").expect("source id");
    bodies
        .iter()
        .enumerate()
        .map(|(i, body)| PreparedWrite::Node {
            kind: kind.to_string(),
            body: body.clone(),
            source_id: source_id.clone(),
            logical_id: Some(format!("{kind}-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect()
}

fn dense_spec_all_kinds() -> ProjectionSpec {
    ProjectionSpec {
        name: "dense".to_string(),
        roles: [ProjectionRole::Searchable].into_iter().collect(),
        fts: None,
        vector: Some(ProjectionVector {
            embedder: None,
            dense_readiness: None,
            kinds: Some(vec!["doc".to_string(), "background".to_string()]),
        }),
        source: None,
        entity_class: PropertyEntityClass::Node,
    }
}

fn engine_config_from_env() -> EngineConfig {
    let mut cfg = EngineConfig::default();
    if let Ok(v) = std::env::var("S53_SCHED_THREADS") {
        cfg.scheduler_runtime_threads = Some(v.parse().expect("S53_SCHED_THREADS"));
    }
    if let Ok(v) = std::env::var("S53_POOL_SIZE") {
        cfg.embedder_pool_size = Some(v.parse().expect("S53_POOL_SIZE"));
    }
    cfg
}

fn read_proc_status_line(key: &str) -> Option<String> {
    let txt = fs::read_to_string("/proc/self/status").ok()?;
    txt.lines().find_map(|line| line.strip_prefix(key).map(|rest| rest.trim().to_string()))
}

fn read_proc_status_u64(key: &str) -> Option<u64> {
    read_proc_status_line(key)?.split_whitespace().next()?.parse::<u64>().ok()
}

fn read_proc_thread_name_counts() -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    if let Ok(entries) = fs::read_dir("/proc/self/task") {
        for entry in entries.flatten() {
            let comm_path = entry.path().join("comm");
            if let Ok(name) = fs::read_to_string(comm_path) {
                *counts.entry(name.trim().to_string()).or_default() += 1;
            }
        }
    }
    counts
}

fn read_loadavg() -> String {
    fs::read_to_string("/proc/loadavg")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

fn cpu_time_s() -> (f64, f64) {
    #[cfg(unix)]
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) == 0 {
            let u = usage.ru_utime.tv_sec as f64 + usage.ru_utime.tv_usec as f64 * 1e-6;
            let sys = usage.ru_stime.tv_sec as f64 + usage.ru_stime.tv_usec as f64 * 1e-6;
            return (u, sys);
        }
    }
    (0.0, 0.0)
}

fn resolved_rayon_threads() -> usize {
    let available = thread::available_parallelism().map(usize::from).unwrap_or(1);
    resolve_cpu_rayon_threads(std::env::var("RAYON_NUM_THREADS").ok().as_deref(), available)
}

fn env_snapshot() -> Value {
    let keys = [
        "FATHOMDB_EMBED_DEVICE",
        "FATHOMDB_CPU_PACING",
        "FATHOMDB_PROJECTION_BATCH",
        "FATHOMDB_PROJECTION_MAX_BATCH",
        "FATHOMDB_PROJECTION_TOKEN_BUDGET",
        "FATHOMDB_PROJECTION_YIELD",
        "FATHOMDB_PROJECTION_YIELD_MAX_MS",
        "FATHOMDB_EMBED_PRIORITY",
        "FATHOMDB_PROJECTION_MAX_ACTIVE",
        "FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG",
        "RAYON_NUM_THREADS",
        "CANDLE_NUM_THREADS",
        "S53_SCHED_THREADS",
        "S53_POOL_SIZE",
    ];
    let mut map = BTreeMap::new();
    for k in keys {
        map.insert(k.to_string(), std::env::var(k).ok());
    }
    json!(map)
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn summarize_ms(vals: &[f64]) -> Value {
    if vals.is_empty() {
        return json!({"n": 0});
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    json!({
        "n": s.len(),
        "min_ms": s[0],
        "p50_ms": percentile_sorted(&s, 0.50),
        "p95_ms": percentile_sorted(&s, 0.95),
        "p99_ms": percentile_sorted(&s, 0.99),
        "max_ms": s[s.len() - 1],
        "mean_ms": mean,
    })
}

fn clean_sqlite_files(db_path: &Path) {
    let _ = fs::remove_file(db_path);
    for suffix in ["-wal", "-shm", ".lock", ".rlock"] {
        let mut s = db_path.as_os_str().to_os_string();
        s.push(suffix);
        let _ = fs::remove_file(PathBuf::from(s));
    }
}

fn query_up_to_date_count(db_path: &Path) -> u64 {
    let conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open readonly sqlite for up_to_date count");
    conn.query_row(
        "SELECT COUNT(*) FROM _fathomdb_projection_terminal WHERE state = 'up_to_date'",
        [],
        |row| row.get::<_, u64>(0),
    )
    .unwrap_or(0)
}

fn query_vector_f32_count(db_path: &Path) -> u64 {
    let conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open readonly sqlite for vector_f32 count");
    conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_f32", [], |row| row.get::<_, u64>(0))
        .unwrap_or(0)
}

fn fixed_20_queries() -> Vec<String> {
    (0..20)
        .map(|i| {
            format!(
                "{} {} {}",
                ADJECTIVES[i % ADJECTIVES.len()],
                SUBJECTS[i % SUBJECTS.len()],
                OBJECTS[i % OBJECTS.len()]
            )
        })
        .collect()
}

fn cmd_gate13(
    db_path: PathBuf,
    num_rows: usize,
    corpus_spec: CorpusSpec,
    timeout_ms: u64,
    finish_for_equiv_ms: Option<u64>,
) {
    clean_sqlite_files(&db_path);
    let load_start = read_loadavg();
    let cpu_affinity =
        read_proc_status_line("Cpus_allowed_list:").unwrap_or_else(|| "unknown".into());
    let rayon_threads = resolved_rayon_threads();
    let corpus = load_corpus(&corpus_spec, num_rows, 0x0839_5301);
    let writes = make_writes_from_bodies("doc", &corpus.bodies);
    let total_body_bytes: usize = corpus.bodies.iter().map(String::len).sum();

    let cfg = engine_config_from_env();
    let opened = Engine::open_with_choice_and_config(&db_path, EmbedderChoice::Default, cfg)
        .expect("open engine");
    opened.engine.configure_projections(&[dense_spec_all_kinds()], &[]).expect("configure");

    let mut peak_threads = read_proc_status_u64("Threads:").unwrap_or(0);
    let mut peak_thread_names = read_proc_thread_name_counts();
    let mut sample_threads = || {
        let cur = read_proc_status_u64("Threads:").unwrap_or(0);
        if cur > peak_threads {
            peak_threads = cur;
            peak_thread_names = read_proc_thread_name_counts();
        }
    };
    let (u0, s0) = cpu_time_s();
    let t0 = Instant::now();
    let mut write_elapsed = 0.0_f64;
    for chunk in writes.chunks(1000) {
        let tw = Instant::now();
        opened.engine.write(chunk).expect("write chunk");
        write_elapsed += tw.elapsed().as_secs_f64();
        sample_threads();
    }

    let budget_deadline = t0 + Duration::from_millis(timeout_ms);
    let max_deadline =
        t0 + Duration::from_millis(finish_for_equiv_ms.unwrap_or(timeout_ms).max(timeout_ms));
    let mut completed_at_budget: Option<usize> = None;
    let mut pending_at_budget: Option<u64> = None;
    let mut ready_within_budget = false;

    loop {
        sample_threads();
        let readiness = opened.engine.read_embedding_readiness().expect("readiness");
        let now = Instant::now();
        if readiness.pending_count == 0 {
            if now <= budget_deadline && completed_at_budget.is_none() {
                ready_within_budget = true;
                completed_at_budget = Some(num_rows);
                pending_at_budget = Some(0);
            }
            break;
        }
        if now >= budget_deadline && completed_at_budget.is_none() {
            pending_at_budget = Some(readiness.pending_count);
            completed_at_budget = Some(num_rows.saturating_sub(readiness.pending_count as usize));
        }
        if now >= max_deadline {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let drain_res = opened.engine.drain(5_000);
    sample_threads();
    let total_s = t0.elapsed().as_secs_f64();
    let (u1, s1) = cpu_time_s();
    let readiness = opened.engine.read_embedding_readiness().expect("readiness");
    let vm_hwm_kb = read_proc_status_u64("VmHWM:");
    let vm_rss_kb = read_proc_status_u64("VmRSS:");
    let load_end = read_loadavg();
    let completed = num_rows.saturating_sub(readiness.pending_count as usize);
    let fully_ready = drain_res.is_ok() && readiness.pending_count == 0;
    if fully_ready && completed_at_budget.is_none() {
        ready_within_budget = total_s * 1000.0 <= timeout_ms as f64;
        completed_at_budget = Some(num_rows);
        pending_at_budget = Some(0);
    }

    opened.engine.close().expect("close engine");
    let up_to_date_count = query_up_to_date_count(&db_path);
    let vector_f32_count = query_vector_f32_count(&db_path);
    let db_bytes = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "command": "gate13",
            "corpus": corpus.label,
            "corpus_provenance": corpus.provenance,
            "corpus_sha256": corpus.file_sha256,
            "num_rows": num_rows,
            "total_body_bytes": total_body_bytes,
            "mean_body_bytes": total_body_bytes as f64 / num_rows as f64,
            "timeout_ms": timeout_ms,
            "ready_within_budget": ready_within_budget,
            "completed_at_budget": completed_at_budget,
            "pending_at_budget": pending_at_budget,
            "drain_ok": drain_res.is_ok(),
            "drain_err": drain_res.err().map(|e| format!("{e:?}")),
            "fully_ready": fully_ready,
            "pending_count": readiness.pending_count,
            "completed_rows": completed,
            "up_to_date_count": up_to_date_count,
            "vector_f32_count": vector_f32_count,
            "readiness_state": readiness.state.as_str(),
            "write_ack_s": write_elapsed,
            "elapsed_s": total_s,
            "useful_items_per_s": if fully_ready { Some(num_rows as f64 / total_s) } else { None },
            "observed_completed_items_per_s": completed as f64 / total_s,
            "cpu_user_s": u1 - u0,
            "cpu_sys_s": s1 - s0,
            "cpu_total_s": (u1 - u0) + (s1 - s0),
            "cpu_affinity": cpu_affinity,
            "rayon_threads_resolved": rayon_threads,
            "peak_threads": peak_threads,
            "peak_thread_names": peak_thread_names,
            "vm_hwm_kb": vm_hwm_kb,
            "vm_hwm_mib": vm_hwm_kb.map(|k| k as f64 / 1024.0),
            "vm_rss_kb": vm_rss_kb,
            "db_bytes": db_bytes,
            "load_start": load_start,
            "load_end": load_end,
            "env": env_snapshot(),
        }))
        .unwrap()
    );
}

fn run_sync_full_write_subcell(base_path: &Path) -> Value {
    let mut s = base_path.as_os_str().to_os_string();
    s.push(".syncfull.sqlite");
    let sf_path = PathBuf::from(s);
    clean_sqlite_files(&sf_path);

    let mut cfg = engine_config_from_env();
    cfg.sync_mode = Some(SyncMode::Full);
    let opened = Engine::open_with_choice_and_config(&sf_path, EmbedderChoice::Default, cfg)
        .expect("open SyncMode::Full sub-cell");
    opened.engine.configure_projections(&[dense_spec_all_kinds()], &[]).expect("configure");
    let bg_bodies: Vec<String> = (0..400).map(|i| short_sentence(i, 0x0839_5F01)).collect();
    opened.engine.write(&make_writes_from_bodies("background", &bg_bodies)).expect("write bg");
    thread::sleep(Duration::from_millis(80));

    let engine = Arc::new(opened.engine);
    let mut write_ms = Vec::with_capacity(10);
    let mut active_during_writes = 0usize;
    for i in 0..10 {
        let pb = engine.read_embedding_readiness().expect("pb").pending_count;
        let w = make_writes_from_bodies("fg_write", &[format!("sync full fg write {i}")]);
        let t0 = Instant::now();
        engine.write(&w).expect("concurrent SyncMode::Full write");
        write_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        let pa = engine.read_embedding_readiness().expect("pa").pending_count;
        if pb > 0 && pa > 0 {
            active_during_writes += 1;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let engine = Arc::try_unwrap(engine).expect("sole owner");
    engine.close().expect("close SyncMode::Full sub-cell");
    clean_sqlite_files(&sf_path);
    json!({
        "sync_mode": "Full",
        "n_writes": write_ms.len(),
        "active_both_count": active_during_writes,
        "latency": summarize_ms(&write_ms),
    })
}

fn cmd_gate2(
    db_path: PathBuf,
    bg_rows: usize,
    n_queries: usize,
    think_ms: u64,
    doc_rows: usize,
    corpus_spec: CorpusSpec,
) {
    clean_sqlite_files(&db_path);
    let load_start = read_loadavg();
    let cpu_affinity =
        read_proc_status_line("Cpus_allowed_list:").unwrap_or_else(|| "unknown".into());
    let rayon_threads = resolved_rayon_threads();

    let cfg = engine_config_from_env();
    let opened = Engine::open_with_choice_and_config(&db_path, EmbedderChoice::Default, cfg)
        .expect("open engine");
    opened.engine.configure_projections(&[dense_spec_all_kinds()], &[]).expect("configure");

    // Seed indexed foreground corpus (`kind = "doc"`) and drain cleanly.
    let doc_bodies: Vec<String> = (0..doc_rows).map(|i| short_sentence(i, 0x0839_D0C1)).collect();
    opened.engine.write(&make_writes_from_bodies("doc", &doc_bodies)).expect("seed docs");
    opened.engine.drain(120_000).expect("drain docs");

    let queries = fixed_20_queries();
    let mut filter = SearchFilter::default();
    filter.kind = Some("doc".to_string());

    for q in queries.iter().take(2) {
        let r = opened
            .engine
            .search_filtered_with_limit(q, Some(filter.clone()), 10)
            .expect("warmup search");
        assert!(!r.results.is_empty());
    }

    let mut idle_ms = Vec::with_capacity(queries.len());
    for q in &queries {
        let t0 = Instant::now();
        let r = opened
            .engine
            .search_filtered_with_limit(q, Some(filter.clone()), 10)
            .expect("idle search");
        idle_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        assert!(r.soft_fallback.is_none(), "idle search degraded: {:?}", r.soft_fallback);
    }

    let bg_corpus = load_corpus(&corpus_spec, bg_rows, 0x0839_B601);
    let bg_writes = make_writes_from_bodies("background", &bg_corpus.bodies);
    let up_to_date_before_bg = query_up_to_date_count(&db_path);
    let bg_t0 = Instant::now();
    for chunk in bg_writes.chunks(1000) {
        opened.engine.write(chunk).expect("write bg chunk");
    }
    thread::sleep(Duration::from_millis(150));
    let pending_at_query_start =
        opened.engine.read_embedding_readiness().expect("readiness").pending_count;
    let up_to_date_at_query_start = query_up_to_date_count(&db_path);

    let mut peak_threads = read_proc_status_u64("Threads:").unwrap_or(0);
    let mut peak_thread_names = read_proc_thread_name_counts();
    let mut mixed_ms = Vec::with_capacity(n_queries);
    let mut active_both = 0usize;
    let mut degraded_count = 0usize;
    let mut spikes_ge_300ms = 0usize;
    let mut notable = Vec::new();
    let burst_t0 = Instant::now();
    for i in 0..n_queries {
        let q = &queries[i % queries.len()];
        let pb = opened.engine.read_embedding_readiness().expect("pb").pending_count;
        let t0 = Instant::now();
        let r = opened
            .engine
            .search_filtered_with_limit(q, Some(filter.clone()), 10)
            .expect("mixed search");
        let dt = t0.elapsed().as_secs_f64() * 1000.0;
        let pa = opened.engine.read_embedding_readiness().expect("pa").pending_count;
        let cur_threads = read_proc_status_u64("Threads:").unwrap_or(0);
        if cur_threads > peak_threads {
            peak_threads = cur_threads;
            peak_thread_names = read_proc_thread_name_counts();
        }
        if pb > 0 && pa > 0 {
            active_both += 1;
        }
        if r.soft_fallback.is_some() {
            degraded_count += 1;
        }
        if dt >= 300.0 {
            spikes_ge_300ms += 1;
        }
        mixed_ms.push(dt);
        if i < 5 || i + 5 >= n_queries || dt >= 100.0 {
            notable.push(json!({"i": i, "ms": dt, "pb": pb, "pa": pa, "hits": r.results.len()}));
        }
        if think_ms > 0 {
            thread::sleep(Duration::from_millis(think_ms));
        }
    }
    let burst_window_s = burst_t0.elapsed().as_secs_f64();
    let query_window_s = bg_t0.elapsed().as_secs_f64();
    let pending_at_query_end =
        opened.engine.read_embedding_readiness().expect("readiness").pending_count;
    let up_to_date_at_query_end = query_up_to_date_count(&db_path);
    let bg_completed_during_burst =
        up_to_date_at_query_end.saturating_sub(up_to_date_at_query_start);
    let bg_completed_from_pending = pending_at_query_start.saturating_sub(pending_at_query_end);
    let vm_hwm_kb = read_proc_status_u64("VmHWM:");
    let load_end = read_loadavg();
    opened.engine.close().expect("close engine");

    let sync_full_subcell = run_sync_full_write_subcell(&db_path);
    clean_sqlite_files(&db_path);

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "command": "gate2",
            "corpus": bg_corpus.label,
            "corpus_provenance": bg_corpus.provenance,
            "corpus_sha256": bg_corpus.file_sha256,
            "doc_rows": doc_rows,
            "bg_rows": bg_rows,
            "n_queries": n_queries,
            "think_ms": think_ms,
            "up_to_date_before_bg": up_to_date_before_bg,
            "up_to_date_at_query_start": up_to_date_at_query_start,
            "up_to_date_at_query_end": up_to_date_at_query_end,
            "pending_at_query_start": pending_at_query_start,
            "pending_at_query_end": pending_at_query_end,
            "bg_completed_during_burst": bg_completed_during_burst,
            "bg_completed_from_pending": bg_completed_from_pending,
            "burst_window_s": burst_window_s,
            "query_window_s": query_window_s,
            "bg_items_per_s_during_burst": bg_completed_during_burst as f64 / burst_window_s.max(1e-9),
            "active_both_count": active_both,
            "sustained_contention": active_both == n_queries,
            "degraded_count": degraded_count,
            "spikes_ge_300ms": spikes_ge_300ms,
            "idle": summarize_ms(&idle_ms),
            "mixed": summarize_ms(&mixed_ms),
            "sync_full_write_subcell": sync_full_subcell,
            "notable_samples": notable,
            "cpu_affinity": cpu_affinity,
            "rayon_threads_resolved": rayon_threads,
            "peak_threads": peak_threads,
            "peak_thread_names": peak_thread_names,
            "vm_hwm_kb": vm_hwm_kb,
            "vm_hwm_mib": vm_hwm_kb.map(|k| k as f64 / 1024.0),
            "load_start": load_start,
            "load_end": load_end,
            "env": env_snapshot(),
        }))
        .unwrap()
    );
}

fn decode_f32_le(blob: &[u8]) -> Vec<f32> {
    assert_eq!(blob.len() % 4, 0, "f32 blob length must be multiple of 4");
    blob.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

type VectorRowsAndMean = (Vec<(i64, Vec<f32>)>, Option<Vec<u8>>);

fn load_vectors_and_mean(db_path: &Path) -> VectorRowsAndMean {
    let conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("open {} readonly: {e}", db_path.display()));
    let mut stmt = conn
        .prepare("SELECT rowid, embedding FROM _fathomdb_vector_f32 ORDER BY rowid ASC")
        .expect("prepare _fathomdb_vector_f32");
    let rows: Vec<(i64, Vec<f32>)> = stmt
        .query_map([], |row| {
            let rowid: i64 = row.get(0)?;
            let blob: Vec<u8> = row.get(1)?;
            Ok((rowid, decode_f32_le(&blob)))
        })
        .expect("query vectors")
        .map(Result::unwrap)
        .collect();
    let mean_vec: Option<Vec<u8>> = conn
        .query_row(
            "SELECT mean_vec FROM _fathomdb_embedder_profiles WHERE mean_vec IS NOT NULL LIMIT 1",
            [],
            |row| row.get(0),
        )
        .ok();
    (rows, mean_vec)
}

fn top10_ids_for_queries(db_path: &Path, queries: &[String]) -> Vec<Vec<u64>> {
    let opened = Engine::open_readonly_with_choice_and_config(
        db_path,
        EmbedderChoice::Default,
        EngineConfig::default(),
    )
    .unwrap_or_else(|e| panic!("open_readonly {}: {e:?}", db_path.display()));
    let mut filter = SearchFilter::default();
    filter.kind = Some("doc".to_string());
    let mut out = Vec::with_capacity(queries.len());
    for q in queries {
        let r = opened
            .engine
            .search_filtered_with_limit(q, Some(filter.clone()), 10)
            .expect("readonly equiv search");
        assert!(r.soft_fallback.is_none(), "equiv search degraded: {:?}", r.soft_fallback);
        out.push(r.results.iter().map(|hit| hit.write_cursor).collect());
    }
    opened.engine.close().expect("close readonly equiv engine");
    out
}

fn cmd_exact_10k_equiv(base_db: PathBuf, cand_db: PathBuf, require_mean_vec_byte_eq: bool) {
    // Open Engine handles BEFORE raw rusqlite connections so FathomDB's one-time
    // SQLite runtime configuration runs prior to sqlite3_initialize().
    let queries = fixed_20_queries();
    let base_ranks = top10_ids_for_queries(&base_db, &queries);
    let cand_ranks = top10_ids_for_queries(&cand_db, &queries);
    let rank_changes: u64 =
        base_ranks.iter().zip(cand_ranks.iter()).filter(|(a, b)| a != b).count() as u64;

    let (base_vecs, base_mean_blob) = load_vectors_and_mean(&base_db);
    let (cand_vecs, cand_mean_blob) = load_vectors_and_mean(&cand_db);
    assert!(
        !base_vecs.is_empty(),
        "base_db {} has zero rows in _fathomdb_vector_f32",
        base_db.display()
    );
    assert_eq!(
        base_vecs.len(),
        cand_vecs.len(),
        "row count mismatch: base={} cand={}",
        base_vecs.len(),
        cand_vecs.len()
    );

    let mean_vec_byte_eq = base_mean_blob == cand_mean_blob;
    // Evaluate centered sign flips against ONE shared reference mean_vec read from base_db.
    let shared_ref_mean: Option<Vec<f32>> = base_mean_blob.as_deref().map(decode_f32_le);

    let mut rows_l2_gt_0 = 0u64;
    let mut rows_to_bits_mismatch = 0u64;
    let mut non_finite_count = 0u64;
    let mut max_l2 = 0.0_f64;
    let mut max_abs = 0.0_f32;
    let mut uncentered_flips = 0u64;
    let mut centered_flips = 0u64;
    let mut first_mismatch_rowid: Option<i64> = None;

    for ((b_id, bv), (c_id, cv)) in base_vecs.iter().zip(cand_vecs.iter()) {
        assert_eq!(b_id, c_id, "rowid alignment mismatch: base={b_id} cand={c_id}");
        assert_eq!(bv.len(), cv.len(), "dimension mismatch at rowid={b_id}");
        let mut sq_sum = 0.0_f64;
        let mut row_bits_diff = false;
        for (dim, (&x, &y)) in bv.iter().zip(cv.iter()).enumerate() {
            if !x.is_finite() || !y.is_finite() {
                non_finite_count += 1;
                row_bits_diff = true;
                continue;
            }
            if x.to_bits() != y.to_bits() {
                row_bits_diff = true;
            }
            let d = f64::from(x) - f64::from(y);
            sq_sum += d * d;
            let a = (x - y).abs();
            if a > max_abs {
                max_abs = a;
            }
            if (x > 0.0) != (y > 0.0) {
                uncentered_flips += 1;
            }
            if let Some(mv) = &shared_ref_mean {
                let m = mv[dim];
                if ((x - m) > 0.0) != ((y - m) > 0.0) {
                    centered_flips += 1;
                }
            }
        }
        let l2 = sq_sum.sqrt();
        if l2 > 0.0 {
            rows_l2_gt_0 += 1;
            if first_mismatch_rowid.is_none() {
                first_mismatch_rowid = Some(*b_id);
            }
        }
        if l2 > max_l2 {
            max_l2 = l2;
        }
        if row_bits_diff {
            rows_to_bits_mismatch += 1;
            if first_mismatch_rowid.is_none() {
                first_mismatch_rowid = Some(*b_id);
            }
        }
    }

    let dim = base_vecs[0].1.len();
    let total_elements = (base_vecs.len() * dim) as u64;
    let passed = shared_ref_mean.is_some()
        && non_finite_count == 0
        && rows_l2_gt_0 == 0
        && rows_to_bits_mismatch == 0
        && max_l2 == 0.0
        && uncentered_flips == 0
        && centered_flips == 0
        && rank_changes == 0
        && (!require_mean_vec_byte_eq || mean_vec_byte_eq);

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "command": "exact_10k_equiv",
            "base_db": base_db.display().to_string(),
            "cand_db": cand_db.display().to_string(),
            "n_rows": base_vecs.len(),
            "dimension": dim,
            "total_elements": total_elements,
            "non_finite_count": non_finite_count,
            "rows_l2_gt_0": rows_l2_gt_0,
            "rows_to_bits_mismatch": rows_to_bits_mismatch,
            "max_l2": max_l2,
            "max_abs": max_abs,
            "uncentered_flips": uncentered_flips,
            "centered_flips": centered_flips,
            "shared_ref_mean_present": shared_ref_mean.is_some(),
            "mean_vec_byte_eq": mean_vec_byte_eq,
            "require_mean_vec_byte_eq": require_mean_vec_byte_eq,
            "n_queries": queries.len(),
            "rank_changes": rank_changes,
            "first_mismatch_rowid": first_mismatch_rowid,
            "passed": passed,
        }))
        .unwrap()
    );
    if !passed {
        std::process::exit(2);
    }
}

/// Seed a real `0.8.39` store with `read.catalog()` kinds, `F3` typed properties,
/// a `> 50`-neighbor graph hub, and real CPU-paced BGE vectors for downstream CLI checks.
fn cmd_seed_cli_consumer(db_path: PathBuf) {
    clean_sqlite_files(&db_path);
    std::env::set_var("FATHOMDB_EMBED_DEVICE", "cpu");
    let opened = Engine::open_with_choice_and_config(
        &db_path,
        EmbedderChoice::Default,
        EngineConfig::default(),
    )
    .expect("open seed_cli_consumer engine");
    opened
        .engine
        .configure_projections(
            &[ProjectionSpec {
                name: "dense".to_string(),
                roles: [ProjectionRole::Searchable].into_iter().collect(),
                fts: None,
                vector: Some(ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["doc".to_string(), "hub".to_string()]),
                }),
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .expect("configure projections");

    let source = SourceId::new("slice53:consumer").expect("source id");
    let mut writes = Vec::new();
    writes.push(PreparedWrite::Node {
        kind: "hub".to_string(),
        body: "central architecture hub node for slice 53 downstream consumer verification"
            .to_string(),
        source_id: source.clone(),
        logical_id: Some("hub-root".to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(BTreeMap::from([
            ("tier".to_string(), PropertyValue::String("gold".to_string())),
            ("priority".to_string(), PropertyValue::Int(1)),
        ])),
    });
    for i in 0..60 {
        let tier = if i % 3 == 0 {
            "gold"
        } else if i % 3 == 1 {
            "silver"
        } else {
            "bronze"
        };
        writes.push(PreparedWrite::Node {
            kind: "doc".to_string(),
            body: format!(
                "downstream consumer document {i} discussing SQLite WAL isolation and vector pacing"
            ),
            source_id: source.clone(),
            logical_id: Some(format!("doc-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([
                ("tier".to_string(), PropertyValue::String(tier.to_string())),
                ("rank".to_string(), PropertyValue::Int(i as i64)),
            ])),
        });
    }
    opened.engine.write(&writes).expect("write nodes");
    let edge_writes: Vec<PreparedWrite> = (0..60)
        .map(|i| PreparedWrite::Edge {
            kind: "references".to_string(),
            from: "hub-root".to_string(),
            to: format!("doc-{i}"),
            source_id: source.clone(),
            logical_id: Some(format!("hub-edge-{i}")),
            body: None,
            confidence: Some(0.9),
            t_valid: None,
            t_invalid: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: Some(BTreeMap::from([("slot".to_string(), PropertyValue::Int(i as i64))])),
        })
        .collect();
    opened.engine.write(&edge_writes).expect("write 60 edges");
    opened.engine.drain(120_000).expect("drain seeded store");
    assert_eq!(opened.engine.read_embedding_readiness().expect("readiness").pending_count, 0);
    opened.engine.close().expect("close seeded store");
    println!(
        "{}",
        json!({
            "seeded": db_path.display().to_string(),
            "hub_id": "hub-root",
            "docs": 60,
            "edges": 60,
        })
    );
}

fn parse_corpus_args(args: &[String], start: usize) -> (CorpusSpec, usize) {
    if args.get(start).map(String::as_str) == Some("--corpus-file") {
        let path = PathBuf::from(&args[start + 1]);
        let mut next = start + 2;
        let mut expected_sha = None;
        if args.get(next).map(String::as_str) == Some("--expected-sha256") {
            expected_sha = Some(args[next + 1].clone());
            next += 2;
        }
        (CorpusSpec::File { path, expected_sha256: expected_sha }, next)
    } else {
        (CorpusSpec::Named(args[start].clone()), start + 1)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.len() >= 2,
        "usage: slice53_cpu_pacing_qual <gate13|gate2|exact_10k_equiv|seed_cli_consumer> ..."
    );
    match args[1].as_str() {
        "gate13" => {
            let db_path = PathBuf::from(&args[2]);
            let num_rows: usize = args[3].parse().expect("num_rows");
            let (corpus_spec, next) = parse_corpus_args(&args, 4);
            let timeout_ms: u64 = args[next].parse().expect("timeout_ms");
            let mut finish_for_equiv_ms = None;
            if args.get(next + 1).map(String::as_str) == Some("--finish-for-equiv") {
                finish_for_equiv_ms = Some(args[next + 2].parse().expect("finish_for_equiv_ms"));
            }
            cmd_gate13(db_path, num_rows, corpus_spec, timeout_ms, finish_for_equiv_ms);
        }
        "gate2" => {
            let db_path = PathBuf::from(&args[2]);
            let bg_rows: usize = args[3].parse().expect("bg_rows");
            let n_queries: usize = args[4].parse().expect("n_queries");
            let think_ms: u64 = args[5].parse().expect("think_ms");
            let doc_rows: usize = args[6].parse().expect("doc_rows");
            let (corpus_spec, _) = parse_corpus_args(&args, 7);
            cmd_gate2(db_path, bg_rows, n_queries, think_ms, doc_rows, corpus_spec);
        }
        "exact_10k_equiv" => {
            let mut idx = 2;
            let mut require_mean = false;
            if args.get(idx).map(String::as_str) == Some("--require-mean-vec-byte-eq") {
                require_mean = true;
                idx += 1;
            }
            let base_db = PathBuf::from(&args[idx]);
            let cand_db = PathBuf::from(&args[idx + 1]);
            cmd_exact_10k_equiv(base_db, cand_db, require_mean);
        }
        "seed_cli_consumer" => {
            let db_path = PathBuf::from(&args[2]);
            cmd_seed_cli_consumer(db_path);
        }
        other => panic!("unknown subcommand: {other}"),
    }
}
