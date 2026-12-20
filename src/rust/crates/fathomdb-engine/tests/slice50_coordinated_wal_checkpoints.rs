//! Slice 50 (`COORDINATED-WAL-CHECKPOINTS`) — Coordinated WAL checkpointing
//! proofs (`ADR-0.8.38 #109`, `R38-WAL-BOUNDS` / `AC38-WAL-BOUNDS`):
//!
//! 1. Explicit `PRAGMA wal_autocheckpoint = 1000` (`Standard`) vs `0`
//!    (`ExternalLitestream`) on `writer`, `projection_dispatcher`, and
//!    `projection_worker`.
//! 2. Post-`drain()` coordinated `PASSIVE` checkpoint on `EmbedderChoice::None`
//!    early-return path, `drain(0)` skip, and zero `wal_attribution` pollution.
//! 3. 3-step `R1 -> R2` handover proving unpinned-only `busy_timeout(0)`
//!    `RESTART` escalation, immediate busy yield against a tail-pinned reader,
//!    clean post-unpin `RESTART` frame-1 reset, and symmetric `busy_timeout`
//!    save/restore.
//! 4. `100`-vector `AC-018` (`<= 2 s`) and `10k` (`4 × 2,500` waves) steady-state
//!    `-wal` bounds + `?immutable=1` raw `main.sqlite` oracle.
//! 5. Concurrent child-process `Engine::open_readonly` coexistence + non-blocking
//!    `drain()` + post-unpin checkpoint.
//! 6. `ExternalLitestream` unpinned-first suppression across multi-batch
//!    `ingest_with_extractor` + `consolidate_with_provider` + `drain()` followed
//!    by pinned external reader WAL salt preservation across `drain()` + `close()`.
//! 7. Outer-loop `ingest_with_extractor` and `consolidate_with_provider` `PASSIVE`
//!    checkpoints, post-high-water `fsync` storm guard, `"keep"`-only skip, and
//!    zero coordinated checkpoints inside `Engine::write()`.
//!
//! Declared in `Cargo.toml` with `required-features = ["operator", "test-hooks"]`
//! and ZERO item-level `#[cfg(feature = ...)]` attributes.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::lifecycle::{Event, ProfileRecord, SlowStatement, Subscriber};
use fathomdb_engine::{
    ConsolidateAxis, CoordinatedWalCheckpointStats, EmbedderChoice, Engine, EngineConfig,
    ExtractDocument, InitialState, PhysicalErasurePolicy, PreparedWrite, ReadView, SourceId,
    WalReplicationMode, DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
};
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;

const ENV_DB_PATH: &str = "FATHOMDB_S50_DB_PATH";
const ENV_WITNESS_VAR: &str = "FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST";
const BULK_INGEST_THRESHOLD_BYTES: u64 = 32 + 1_000 * (4_096 + 24);

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn immutable_sqlite_uri(path: &Path) -> String {
    let mut uri = String::from("file:");
    for byte in path.as_os_str().as_encoded_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(char::from(*byte));
            }
            byte => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                uri.push('%');
                uri.push(char::from(HEX[usize::from(byte >> 4)]));
                uri.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
        }
    }
    uri.push_str("?immutable=1");
    uri
}

/// Copy `main.sqlite` alone (without `-wal` or `-shm`) into a fresh temp file
/// and open it with `?immutable=1` so SQLite reads ONLY pages already
/// checkpointed into `main.sqlite`.
///
/// Uses streaming `File::open` + `File::create` + `std::io::copy` rather than
/// `fs::copy` so Windows `IoCheckShareAccess` succeeds alongside SQLite's live
/// `GENERIC_WRITE` writer handle (avoiding Win32 `CopyFileExW` sharing violations).
fn open_main_copy_immutable(src_db: &Path, copy_path: &Path) -> Connection {
    if copy_path.exists() {
        let _ = fs::remove_file(copy_path);
    }
    let mut src = fs::File::open(src_db).expect("open main.sqlite for immutable copy");
    let mut dst = fs::File::create(copy_path).expect("create immutable copy target");
    std::io::copy(&mut src, &mut dst).expect("stream-copy main.sqlite alone for immutable oracle");
    dst.flush().expect("flush immutable copy");
    drop(dst);
    drop(src);
    let uri = immutable_sqlite_uri(copy_path);
    Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI,
    )
    .expect("open immutable main.sqlite copy")
}

fn count_main_copy_nodes_like(src_db: &Path, dir: &Path, tag: &str, prefix: &str) -> i64 {
    let copy_path = dir.join(format!("oracle-{tag}.sqlite"));
    let conn = open_main_copy_immutable(src_db, &copy_path);
    let count: i64 = match conn.query_row(
        "SELECT COUNT(*) FROM canonical_nodes WHERE logical_id LIKE ?1",
        [format!("{prefix}%")],
        |row| row.get(0),
    ) {
        Ok(n) => n,
        Err(rusqlite::Error::SqliteFailure(_, Some(ref msg))) if msg.contains("no such table") => 0,
        Err(err) => panic!("query canonical_nodes count on immutable copy: {err:?}"),
    };
    drop(conn);
    let _ = fs::remove_file(&copy_path);
    count
}

fn count_main_copy_canonical_and_vectors(src_db: &Path, dir: &Path, tag: &str) -> (i64, i64) {
    let copy_path = dir.join(format!("oracle-{tag}.sqlite"));
    let conn = open_main_copy_immutable(src_db, &copy_path);
    let nodes: i64 =
        match conn.query_row("SELECT COUNT(*) FROM canonical_nodes WHERE kind = 'doc'", [], |row| {
            row.get(0)
        }) {
            Ok(n) => n,
            Err(rusqlite::Error::SqliteFailure(_, Some(ref msg)))
                if msg.contains("no such table") =>
            {
                0
            }
            Err(err) => panic!("query canonical_nodes doc count: {err:?}"),
        };
    let vectors: i64 =
        match conn.query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |row| row.get(0)) {
            Ok(n) => n,
            Err(rusqlite::Error::SqliteFailure(_, Some(ref msg)))
                if msg.contains("no such table") =>
            {
                0
            }
            Err(err) => panic!("query _fathomdb_vector_rows count: {err:?}"),
        };
    drop(conn);
    let _ = fs::remove_file(&copy_path);
    (nodes, vectors)
}

fn read_wal_salt(wal_path: &Path) -> Option<[u8; 8]> {
    let bytes = fs::read(wal_path).ok()?;
    if bytes.len() < 24 {
        return None;
    }
    let mut salt = [0u8; 8];
    salt.copy_from_slice(&bytes[16..24]);
    Some(salt)
}

fn read_witness_jsonl(path: &Path) -> Vec<serde_json::Value> {
    let raw = fs::read_to_string(path).unwrap_or_default();
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid witness jsonl"))
        .collect()
}

fn node_write(logical_id: &str, body: &str, source_id: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "doc".to_string(),
        body: body.to_string(),
        source_id: SourceId::new(source_id).expect("valid source_id"),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn endpoint_node(logical_id: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: "entity".to_string(),
        body: format!("entity-{logical_id}"),
        source_id: SourceId::new("s50:endpoint").expect("valid source_id"),
        logical_id: Some(logical_id.to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn fact_edge(
    kind: &str,
    from: &str,
    to: &str,
    logical_id: &str,
    body: Option<&str>,
    t_valid: i64,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        source_id: SourceId::new(format!("s50-edge-{logical_id}")).expect("valid source_id"),
        logical_id: Some(logical_id.to_string()),
        body: body.map(str::to_string),
        t_valid: Some(t_valid),
        t_invalid: None,
        confidence: Some(0.9),
        extractor_model_id: Some("s50-stub".to_string()),
        temporal_fallback: None,
        properties: None,
    }
}

/// Cross-OS Python resolver (`P1-3`): probes `["python", "python3"]` on
/// Windows and `["python3", "python"]` on Unix via `-c "import sys"` so
/// Windows Store `python3.exe` alias stubs are never selected.
fn resolve_python_cmd() -> String {
    let candidates: &[&str] =
        if cfg!(windows) { &["python", "python3"] } else { &["python3", "python"] };
    for bin in candidates {
        if let Ok(status) = Command::new(bin)
            .args(["-c", "import sys"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            if status.success() {
                return (*bin).to_string();
            }
        }
    }
    panic!("no working Python interpreter found among {candidates:?}");
}

fn write_extract_harness_script(path: &Path, max_docs_per_request: usize, include_edge_body: bool) {
    let body_expr = if include_edge_body { "body" } else { "None" };
    let name_expr =
        if include_edge_body { r#"f"ent-a-{doc_id}""# } else { r#"f"ent-a-{doc_id}-{body}""# };
    let script = format!(
        r#"import json
import sys

MAX_DOCS = {max_docs_per_request}

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    t = msg.get("type")
    if t == "hello":
        print(json.dumps({{
            "protocol": "fathomdb.extract.v1",
            "type": "ready",
            "schema_version": 1,
            "provider": "s50-stub",
            "model": "s50-extract-v1",
            "supports": {{}},
            "max_docs_per_request": MAX_DOCS,
        }}), flush=True)
    elif t == "extract":
        req_id = msg.get("request_id", "req")
        entities = []
        edges = []
        for doc in msg.get("documents", []):
            doc_id = doc.get("source_doc_id", "")
            body = doc.get("body", "")
            a_name = {name_expr}
            b_name = f"ent-b-{{doc_id}}"
            entities.append({{"name": a_name, "type": "person", "source_doc_id": doc_id}})
            entities.append({{"name": b_name, "type": "org", "source_doc_id": doc_id}})
            edges.append({{
                "from_entity": a_name,
                "to_entity": b_name,
                "relation": "linked_to",
                "body": {body_expr},
                "t_valid": "2025-01-01T00:00:00Z",
                "confidence": 0.9,
                "source_doc_id": doc_id,
            }})
        print(json.dumps({{
            "protocol": "fathomdb.extract.v1",
            "type": "result",
            "request_id": req_id,
            "entities": entities,
            "edges": edges,
            "warnings": [],
        }}), flush=True)
"#
    );
    fs::write(path, script).expect("write extract harness script");
}

fn write_consolidate_harness_script(path: &Path, keep_all: bool) {
    let keep_flag = if keep_all { "True" } else { "False" };
    let script = format!(
        r#"import json
import sys

PROTOCOL = "fathomdb.consolidate.v1"
KEEP_ALL = {keep_flag}

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    t = msg.get("type")
    if t == "hello":
        print(json.dumps({{
            "protocol": PROTOCOL,
            "type": "ready",
            "schema_version": 1,
            "provider": "s50-stub",
            "model": "s50-consolidate-v1",
            "supported_tasks": ["consolidate"],
            "max_docs_per_request": 8,
        }}), flush=True)
    elif t == "consolidate":
        req_id = msg.get("request_id", "req")
        edges = msg.get("cluster", {{}}).get("edges", [])
        verdicts = []
        if KEEP_ALL or len(edges) <= 1:
            for e in edges:
                verdicts.append({{"edge_ref": e["edge_ref"], "verdict": "keep"}})
        else:
            winner_idx = max(range(len(edges)), key=lambda i: (edges[i].get("t_valid") or "", -i))
            winner_tv = edges[winner_idx].get("t_valid") or "2025-01-01T00:00:00Z"
            for i, e in enumerate(edges):
                if i == winner_idx:
                    verdicts.append({{"edge_ref": e["edge_ref"], "verdict": "keep"}})
                else:
                    verdicts.append({{"edge_ref": e["edge_ref"], "verdict": "invalidate", "t_invalid": winner_tv}})
        print(json.dumps({{
            "protocol": PROTOCOL,
            "type": "result",
            "request_id": req_id,
            "verdicts": verdicts,
        }}), flush=True)
"#
    );
    fs::write(path, script).expect("write consolidate harness script");
}

#[derive(Clone, Debug)]
struct DeterministicEmbedder {
    identity: EmbedderIdentity,
    dim: usize,
}

impl DeterministicEmbedder {
    fn new(dim: u32) -> Self {
        Self { identity: EmbedderIdentity::new("s50-deterministic", "v1", dim), dim: dim as usize }
    }
}

impl Embedder for DeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        self.identity.clone()
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut values = vec![0.0_f32; self.dim];
        let bucket =
            text.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize))
                % self.dim;
        values[bucket] = 1.0;
        Ok(Vector::from(values))
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn inner_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("child present")
    }

    fn finish(mut self) {
        if let Some(mut child) = self.0.take() {
            let status = child.wait().expect("wait child");
            assert!(status.success(), "child helper failed: {status:?}");
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read_until_line(reader: &mut BufReader<std::process::ChildStdout>, expected: &str) {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read child stdout");
        assert!(n > 0, "child exited before emitting `{expected}`");
        if line.trim() == expected {
            return;
        }
    }
}

fn open_ro_pin_connection(db: &Path) -> Connection {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open direct RO SQLite connection for WAL pin");
    conn.pragma_update(None, "query_only", "ON").expect("query_only ON");
    conn.execute_batch("BEGIN DEFERRED;").expect("BEGIN DEFERRED");
    let _count: i64 = conn
        .query_row("SELECT COUNT(*) FROM canonical_nodes", [], |row| row.get(0))
        .expect("SELECT to acquire WAL read mark");
    conn
}

// ---------------------------------------------------------------------------
// Ignored child helpers (spawned by Tests 1, 5, and 6)
// ---------------------------------------------------------------------------

#[test]
#[ignore]
fn s50_child_pragma_witness_standard() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S50_DB_PATH"));
    let cfg = EngineConfig { scheduler_runtime_threads: Some(2), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("child open Standard")
        .engine;
    engine
        .write(&[node_write("s50-std-seed", "standard pragma witness seed", "s50-std")])
        .expect("child seed write");
    engine.drain(5_000).expect("child drain");
    engine.close().expect("child close");
}

#[test]
#[ignore]
fn s50_child_pragma_witness_litestream() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S50_DB_PATH"));
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(2),
        ..EngineConfig::default()
    };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("child open ExternalLitestream")
        .engine;
    engine
        .write(&[node_write("s50-ls-seed", "litestream pragma witness seed", "s50-ls")])
        .expect("child seed write");
    engine.drain(5_000).expect("child drain");
    engine.close().expect("child close");
}

#[test]
#[ignore]
fn s50_child_open_readonly_coexistence() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S50_DB_PATH"));
    let ro = Engine::open_readonly(&db).expect("child open_readonly");
    assert!(ro.engine.is_readonly());
    // Hold a pinned WAL snapshot in this child alongside continuous Engine::open_readonly queries.
    let mut pin = Some(open_ro_pin_connection(&db));
    let seed = ro.engine.read_get("seed-0", &ReadView::default()).expect("ro seed get");
    assert!(seed.is_some(), "child open_readonly must observe seed-0");

    println!("READY");
    let _ = std::io::stdout().flush();

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let cmd = line.expect("read command from parent");
        let cmd = cmd.trim();
        if let Some(target_id) = cmd.strip_prefix("CHECK ") {
            // Execute multiple live open_readonly reads to confirm non-blocking live visibility.
            let mut found = false;
            for _ in 0..5 {
                if ro
                    .engine
                    .read_get(target_id, &ReadView::default())
                    .expect("ro live get")
                    .is_some()
                {
                    found = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(found, "open_readonly child did not observe live committed row {target_id}");
            println!("SEEN");
            let _ = std::io::stdout().flush();
        } else if cmd == "UNPIN" {
            if let Some(conn) = pin.take() {
                let _ = conn.execute_batch("COMMIT;");
                drop(conn);
            }
            println!("UNPINNED");
            let _ = std::io::stdout().flush();
        } else if cmd == "EXIT" {
            break;
        }
    }
    if let Some(conn) = pin.take() {
        let _ = conn.execute_batch("COMMIT;");
        drop(conn);
    }
    ro.engine.close().expect("child ro close");
}

#[test]
#[ignore]
fn s50_child_external_wal_pin() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S50_DB_PATH"));
    let conn = open_ro_pin_connection(&db);
    println!("PINNED");
    let _ = std::io::stdout().flush();

    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let _ = conn.execute_batch("COMMIT;");
    drop(conn);
}

// ---------------------------------------------------------------------------
// Test 1: Explicit PRAGMA wal_autocheckpoint across writer + runtime roles
// ---------------------------------------------------------------------------

#[test]
fn s50_explicit_wal_autocheckpoint_standard_and_litestream() {
    let dir = TempDir::new().unwrap();
    let exe = std::env::current_exe().expect("current_exe");

    for (helper, db_name, witness_name, expected_pages) in [
        ("s50_child_pragma_witness_standard", "std.sqlite", "std-witness.jsonl", 1_000_i64),
        ("s50_child_pragma_witness_litestream", "ls.sqlite", "ls-witness.jsonl", 0_i64),
    ] {
        let db = dir.path().join(db_name);
        let witness_path = dir.path().join(witness_name);
        let out = Command::new(&exe)
            .args(["--exact", "--ignored", helper, "--nocapture"])
            .env(ENV_DB_PATH, &db)
            .env(ENV_WITNESS_VAR, &witness_path)
            .output()
            .expect("spawn pragma witness child");
        assert!(
            out.status.success(),
            "{helper} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let witnesses = read_witness_jsonl(&witness_path);
        for role in ["writer", "projection_dispatcher", "projection_worker"] {
            let matching: Vec<_> = witnesses
                .iter()
                .filter(|v| v.get("role").and_then(|r| r.as_str()) == Some(role))
                .collect();
            assert!(
                !matching.is_empty(),
                "{helper}: missing pragma witness for role={role}: {witnesses:?}"
            );
            for entry in matching {
                assert_eq!(
                    entry.get("wal_autocheckpoint").and_then(|v| v.as_i64()),
                    Some(expected_pages),
                    "{helper}: role={role} expected wal_autocheckpoint={expected_pages}, got {entry:?}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Test 2: Post-drain early-return (EmbedderChoice::None), drain(0) skip,
//         and zero wal_attribution pollution
// ---------------------------------------------------------------------------

#[test]
fn s50_post_drain_early_return_no_embedder_zero_wal_attribution_pollution() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("early-return.sqlite");

    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open Standard no-embedder")
        .engine;
    // Arm wal_attribution collector explicitly so the emptiness assertion below
    // is non-vacuous; verified with a positive-control checkpoint at the end.
    engine.set_wal_attribution_enabled_for_test(true);

    // Write < 1,000 pages of rows so SQLite autocheckpoint does NOT fire before drain().
    let batch: Vec<PreparedWrite> = (0..20)
        .map(|i| node_write(&format!("early-{i}"), &format!("payload early row {i}"), "s50-early"))
        .collect();
    engine.write(&batch).expect("write early batch");

    // Non-vacuous SQLite oracle: raw main.sqlite copy BEFORE drain() must lack the new rows.
    let before_count = count_main_copy_nodes_like(&db, dir.path(), "before-drain", "early-");
    assert_eq!(
        before_count, 0,
        "non-vacuous oracle failed: expected 0 early rows in main.sqlite before drain(), got {before_count}"
    );

    // Hit the `runtime_embedder.is_none() && readiness.pending_count == 0` early-return branch.
    engine.drain(5_000).expect("drain(5_000) early-return");

    let after_count = count_main_copy_nodes_like(&db, dir.path(), "after-drain", "early-");
    assert_eq!(
        after_count, 20,
        "post-drain PASSIVE must flush 100% of committed rows into main.sqlite"
    );

    let stats: CoordinatedWalCheckpointStats = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(stats.post_drain_passive_runs, 1, "expected 1 post-drain PASSIVE run: {stats:?}");
    assert_eq!(
        stats.post_drain_restart_runs, 0,
        "small WAL must not escalate to RESTART: {stats:?}"
    );
    assert!(
        engine.wal_attribution_checkpoint_records_for_test().is_empty(),
        "coordinated post-drain checkpoint must not pollute wal_attribution records"
    );

    // Subsequent writes + drain(0) must skip checkpointing completely.
    let skip_batch: Vec<PreparedWrite> = (0..10)
        .map(|i| node_write(&format!("skip-{i}"), &format!("payload skip row {i}"), "s50-skip"))
        .collect();
    engine.write(&skip_batch).expect("write skip batch");
    engine.drain(0).expect("drain(0) readiness poll");

    let stats_after_zero = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_after_zero.post_drain_passive_runs, 1,
        "drain(0) must skip coordinated WAL checkpointing: {stats_after_zero:?}"
    );
    let skip_in_main = count_main_copy_nodes_like(&db, dir.path(), "after-drain0", "skip-");
    assert_eq!(
        skip_in_main, 0,
        "drain(0) must leave new rows uncheckpointed in -wal only, got {skip_in_main} in main.sqlite"
    );

    // Positive control: prove the armed wal_attribution collector actually records
    // >= 1 entry when a tracked checkpoint executes.
    engine.checkpoint_at_rest_for_test().expect("positive-control checkpoint_at_rest_for_test");
    assert!(
        !engine.wal_attribution_checkpoint_records_for_test().is_empty(),
        "non-vacuous positive control failed: armed wal_attribution collector recorded 0 entries"
    );

    engine.close().expect("close");
}

// ---------------------------------------------------------------------------
// Test 3: 3-step R1 -> R2 handover proving unpinned-only busy_timeout(0)
//         RESTART escalation & symmetric busy_timeout save/restore
// ---------------------------------------------------------------------------

#[derive(Default)]
struct CheckpointPragmaSubscriber {
    profile_count: AtomicU64,
    slow_statements: Mutex<Vec<String>>,
}

impl CheckpointPragmaSubscriber {
    fn reset(&self) {
        self.profile_count.store(0, Ordering::SeqCst);
        self.slow_statements.lock().unwrap().clear();
    }

    fn profile_count(&self) -> u64 {
        self.profile_count.load(Ordering::SeqCst)
    }

    fn checkpoint_slow_statements(&self) -> Vec<String> {
        self.slow_statements
            .lock()
            .unwrap()
            .iter()
            .filter(|sql| {
                let lower = sql.to_ascii_lowercase();
                lower.contains("wal_checkpoint") || lower.contains("busy_timeout")
            })
            .cloned()
            .collect()
    }
}

impl Subscriber for CheckpointPragmaSubscriber {
    fn on_event(&self, _event: &Event) {}

    fn on_profile(&self, _record: &ProfileRecord) {
        self.profile_count.fetch_add(1, Ordering::SeqCst);
    }

    fn on_slow_statement(&self, signal: &SlowStatement) {
        self.slow_statements.lock().unwrap().push(signal.statement.clone());
    }
}

#[test]
fn s50_post_drain_restart_escalation_and_busy_timeout_symmetry() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("restart-handover.sqlite");

    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open Standard for RESTART test")
        .engine;

    // Set a distinct non-zero busy_timeout (3,500 ms) so symmetry restoration and
    // busy_timeout(0) non-blocking yield (< 2,000 ms vs >= 3,500 ms) are falsifiable.
    engine
        .execute_for_test("PRAGMA busy_timeout = 3500;")
        .expect("set distinct writer busy_timeout");
    assert_eq!(
        engine.coordinated_wal_checkpoint_stats_for_test().writer_busy_timeout_ms,
        Some(3_500)
    );

    engine.write(&[node_write("seed-0", "seed row", "s50-seed")]).expect("seed write");
    engine.drain(5_000).expect("seed drain");
    let baseline = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(baseline.post_drain_restart_runs, 0);
    assert_eq!(baseline.writer_busy_timeout_ms, Some(3_500));

    // Attach a lifecycle::Subscriber with profiling enabled and slow_threshold_ms = 0
    // to prove internal_debt_probe suppresses all housekeeping checkpoint PRAGMAs
    // (PASSIVE, busy_timeout save/zero/restore, RESTART) from ProfileRecord and SlowStatement.
    let subscriber = Arc::new(CheckpointPragmaSubscriber::default());
    let _subscription = engine.subscribe(subscriber.clone());

    // Step A: Early reader R1 pins WAL at an early frame while writer commits > 1,200 frames.
    let r1 = open_ro_pin_connection(&db);
    let large_body = "r".repeat(24 * 1024);
    let mut total_rows = 0usize;
    for batch_idx in 0..25 {
        let batch: Vec<PreparedWrite> = (0..10)
            .map(|j| {
                total_rows += 1;
                node_write(
                    &format!("bulk-{batch_idx}-{j}"),
                    &format!("bulk-{batch_idx}-{j} {large_body}"),
                    "s50-restart",
                )
            })
            .collect();
        engine.write(&batch).expect("write bulk batch under R1");
    }
    let wal_len_a = fs::metadata(sidecar(&db, "-wal")).expect("wal meta").len();
    assert!(
        wal_len_a > BULK_INGEST_THRESHOLD_BYTES,
        "expected WAL > {BULK_INGEST_THRESHOLD_BYTES} B under R1, got {wal_len_a} B"
    );

    let step_a_start = Instant::now();
    engine.drain(5_000).expect("Step A drain under R1");
    assert!(
        step_a_start.elapsed() < Duration::from_secs(2),
        "Step A drain blocked unexpectedly: {:?}",
        step_a_start.elapsed()
    );
    let stats_a = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_a.post_drain_restart_runs, 0,
        "Step A must skip RESTART while R1 pins early frames: {stats_a:?}"
    );
    assert_eq!(
        stats_a.writer_busy_timeout_ms,
        Some(3_500),
        "Step A must leave writer busy_timeout unchanged"
    );

    // Measure baseline ProfileRecord count emitted by drain(0) (projection readiness check only,
    // zero checkpoint PRAGMAs) under profiling=true and slow_threshold_ms=0.
    engine.set_slow_threshold_ms(0).expect("set slow_threshold_ms=0");
    engine.set_profiling(true).expect("enable profiling");
    subscriber.reset();
    engine.drain(0).expect("baseline drain(0) for internal_debt_probe oracle");
    let baseline_drain_profiles = subscriber.profile_count();
    assert!(
        subscriber.checkpoint_slow_statements().is_empty(),
        "baseline drain(0) unexpectedly emitted checkpoint slow statements"
    );

    // Step B: While R1 still holds nBackfill < mxFrame, start tail reader R2 at mxFrame,
    // then release R1. Now PASSIVE backfills 100% (checkpointed == log > 1,000),
    // escalates to busy_timeout(0) RESTART, collides with R2, yields busy=1 in < 2,000 ms
    // (strictly below the 3,500 ms busy_timeout), does not fail drain(), and symmetrically
    // restores busy_timeout = 3,500 ms!
    let r2 = open_ro_pin_connection(&db);
    r1.execute_batch("COMMIT;").expect("release R1");
    drop(r1);

    subscriber.reset();
    let step_b_start = Instant::now();
    engine.drain(5_000).expect("Step B drain against tail-pinned R2 must succeed");
    let step_b_elapsed = step_b_start.elapsed();
    let step_b_profiles = subscriber.profile_count();
    let step_b_ckpt_slow = subscriber.checkpoint_slow_statements();
    assert_eq!(
        step_b_profiles, baseline_drain_profiles,
        "Step B housekeeping checkpoint PRAGMAs (PASSIVE + busy_timeout + RESTART) must emit 0 extra ProfileRecord callbacks (baseline={baseline_drain_profiles}, observed={step_b_profiles})"
    );
    assert!(
        step_b_ckpt_slow.is_empty(),
        "Step B housekeeping checkpoint PRAGMAs must emit 0 SlowStatement callbacks: {step_b_ckpt_slow:?}"
    );
    assert!(
        step_b_elapsed < Duration::from_millis(2_000),
        "Step B busy_timeout(0) RESTART must yield well below 3,500 ms busy_timeout (< 2,000 ms), took {step_b_elapsed:?}"
    );
    let stats_b = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_b.post_drain_restart_runs, 1,
        "Step B must escalate to RESTART after 100% PASSIVE backfill: {stats_b:?}"
    );
    assert_eq!(
        stats_b.post_drain_restart_busy_runs, 1,
        "Step B RESTART must record busy=1 against tail reader R2: {stats_b:?}"
    );
    assert_eq!(
        stats_b.writer_busy_timeout_ms,
        Some(3_500),
        "Step B must symmetrically restore busy_timeout after busy RESTART"
    );

    // Step C: Release R2 -> drain(5_000) completes unpinned RESTART cleanly, restores
    // busy_timeout, emits 0 extra ProfileRecord / SlowStatement callbacks for housekeeping
    // PRAGMAs, main.sqlite copy contains 100% of rows, and subsequent write restarts at frame 1.
    r2.execute_batch("COMMIT;").expect("release R2");
    drop(r2);

    subscriber.reset();
    engine.drain(5_000).expect("Step C unpinned drain");
    let step_c_profiles = subscriber.profile_count();
    let step_c_ckpt_slow = subscriber.checkpoint_slow_statements();
    engine.set_profiling(false).expect("disable profiling");
    assert_eq!(
        step_c_profiles, baseline_drain_profiles,
        "Step C housekeeping checkpoint PRAGMAs (PASSIVE + busy_timeout + clean RESTART) must emit 0 extra ProfileRecord callbacks (baseline={baseline_drain_profiles}, observed={step_c_profiles})"
    );
    assert!(
        step_c_ckpt_slow.is_empty(),
        "Step C housekeeping checkpoint PRAGMAs must emit 0 SlowStatement callbacks: {step_c_ckpt_slow:?}"
    );
    let stats_c = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_c.post_drain_restart_runs, 2,
        "Step C must complete unpinned RESTART: {stats_c:?}"
    );
    assert_eq!(
        stats_c.post_drain_restart_busy_runs, 1,
        "Step C unpinned RESTART must succeed with busy=0: {stats_c:?}"
    );
    assert_eq!(
        stats_c.writer_busy_timeout_ms,
        Some(3_500),
        "Step C must symmetrically restore busy_timeout after clean RESTART"
    );

    let flushed = count_main_copy_nodes_like(&db, dir.path(), "after-restart", "bulk-");
    assert_eq!(
        flushed as usize, total_rows,
        "main.sqlite copy must contain 100% ({total_rows}) of bulk rows after Step C"
    );

    // Subsequent small write restarts at WAL frame 1 (so next drain sees log_frames << 1,000
    // and does NOT trigger another RESTART).
    engine
        .write(&[node_write("after-restart-0", "post-restart frame-1 probe", "s50-restart")])
        .expect("write after RESTART");
    engine.drain(5_000).expect("drain after frame-1 write");
    let stats_after = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_after.post_drain_restart_runs, 2,
        "after RESTART, subsequent small write must restart at frame 1 and not re-trigger RESTART: {stats_after:?}"
    );
    let post_row = count_main_copy_nodes_like(&db, dir.path(), "after-frame1", "after-restart-");
    assert_eq!(post_row, 1, "post-restart row must flush cleanly into main.sqlite");

    engine.close().expect("close");
}

// ---------------------------------------------------------------------------
// Test 4: 100-vector AC-018 (<= 2 s) + 10k (4 x 2,500) steady-state WAL bounds
// ---------------------------------------------------------------------------

#[test]
fn s50_bulk_ingest_1k_10k_steady_state_wal_bounds_within_ac018() {
    let dir = TempDir::new().unwrap();

    // Part A: 100-vector AC-018 drain latency check (<= 2 s).
    let db_ac018 = dir.path().join("ac018.sqlite");
    let embedder = Arc::new(DeterministicEmbedder::new(384));
    let engine_ac018 = Engine::open_with_embedder_for_test(&db_ac018, embedder.clone())
        .expect("open ac018 engine")
        .engine;
    engine_ac018.configure_vector_kind_for_test("doc").expect("configure doc vector kind");
    let batch_100: Vec<PreparedWrite> = (0..100)
        .map(|i| {
            node_write(
                &format!("ac018-{i}"),
                &format!("ac018 semantic vector doc {i}"),
                "s50-ac018",
            )
        })
        .collect();
    engine_ac018.write(&batch_100).expect("write 100 vectors");
    let ac018_started = Instant::now();
    engine_ac018.drain(5_000).expect("ac018 drain(5_000)");
    let ac018_elapsed = ac018_started.elapsed();
    eprintln!("[s50] ac018_100vec_drain_ms={}", ac018_elapsed.as_millis());
    assert!(
        ac018_elapsed <= Duration::from_secs(2),
        "AC-018 regression: 100-vector drain took {ac018_elapsed:?} (> 2 s)"
    );
    let (ac018_nodes, ac018_vecs) =
        count_main_copy_canonical_and_vectors(&db_ac018, dir.path(), "ac018");
    assert_eq!(ac018_nodes, 100, "all 100 canonical rows must be checkpointed into main.sqlite");
    assert_eq!(ac018_vecs, 100, "all 100 vector rows must be checkpointed into main.sqlite");
    engine_ac018.close().expect("close ac018");

    // Part B: 10k bulk ingest (4 x 2,500-row waves in 500-row write() chunks) with 0-sleep 384-d embedder.
    let db_10k = dir.path().join("bulk-10k.sqlite");
    let engine_10k =
        Engine::open_with_embedder_for_test(&db_10k, embedder).expect("open 10k engine").engine;
    engine_10k.configure_vector_kind_for_test("doc").expect("configure doc vector kind");

    let mut wave_wal_bytes = Vec::with_capacity(4);
    let mut wave_main_bytes = Vec::with_capacity(4);
    let body_pad = "semantic_document_token ".repeat(12);
    for wave in 0..4usize {
        for chunk in 0..5usize {
            let base = wave * 2_500 + chunk * 500;
            let batch: Vec<PreparedWrite> = (0..500usize)
                .map(|j| {
                    let id = base + j;
                    node_write(
                        &format!("bulk10k-{id:05}"),
                        &format!("wave-{wave}-row-{id} {body_pad}"),
                        "s50-10k",
                    )
                })
                .collect();
            engine_10k.write(&batch).expect("write 500-row chunk");
        }
        let drain_t0 = Instant::now();
        engine_10k.drain(30_000).expect("wave drain(30_000)");
        let drain_ms = drain_t0.elapsed().as_millis();

        let expected_rows = ((wave + 1) * 2_500) as i64;
        let (nodes_in_main, vecs_in_main) =
            count_main_copy_canonical_and_vectors(&db_10k, dir.path(), &format!("wave-{wave}"));
        assert_eq!(
            nodes_in_main, expected_rows,
            "wave {wave}: main.sqlite copy must contain 100% ({expected_rows}) canonical rows"
        );
        assert_eq!(
            vecs_in_main, expected_rows,
            "wave {wave}: main.sqlite copy must contain 100% ({expected_rows}) vector rows"
        );

        let st = engine_10k.status().expect("status");
        let main_bytes = fs::metadata(&db_10k).expect("main.sqlite meta").len();
        let ckpt_stats = engine_10k.coordinated_wal_checkpoint_stats_for_test();
        eprintln!(
            "[s50] wave={} rows={} drain_ms={} main_bytes={} wal_bytes={} ratio={:.2}x stats={:?}",
            wave + 1,
            expected_rows,
            drain_ms,
            main_bytes,
            st.wal_bytes,
            st.wal_bytes as f64 / main_bytes.max(1) as f64,
            ckpt_stats,
        );
        wave_wal_bytes.push(st.wal_bytes);
        wave_main_bytes.push(main_bytes);
    }

    // Across Waves 2-4, steady-state -wal stays strictly bounded (well below 64 MiB warning
    // threshold, well below 6x main DB, and does not ratchet linearly with total ingested rows).
    for idx in 1..4 {
        let wal = wave_wal_bytes[idx];
        let main = wave_main_bytes[idx];
        assert!(
            wal < DEFAULT_WAL_WARNING_THRESHOLD_BYTES / 2,
            "wave {} WAL ({wal} B) must stay well below 64 MiB warning threshold",
            idx + 1
        );
        assert!(
            wal < main.saturating_mul(2),
            "wave {} WAL ({wal} B) must stay well below 2x main DB ({main} B, closing 6x bloat)",
            idx + 1
        );
    }
    // Non-linear steady-state bound: Wave 4 WAL must not grow proportionally beyond Wave 2.
    let wave2_wal = wave_wal_bytes[1];
    let wave4_wal = wave_wal_bytes[3];
    assert!(
        wave4_wal <= wave2_wal.saturating_mul(2).max(16 * 1024 * 1024),
        "WAL ratcheted linearly across waves: wave2={wave2_wal} B, wave4={wave4_wal} B, all={wave_wal_bytes:?}"
    );

    engine_10k.close().expect("close 10k");
}

// ---------------------------------------------------------------------------
// Test 5: Concurrent child-process Engine::open_readonly + non-blocking drain
// ---------------------------------------------------------------------------

#[test]
fn s50_concurrent_open_readonly_child_and_drain_nonblocking() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("ro-child.sqlite");

    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open Standard writer")
        .engine;

    let seeds: Vec<PreparedWrite> = (0..10)
        .map(|i| node_write(&format!("seed-{i}"), &format!("seed body {i}"), "s50-seed"))
        .collect();
    engine.write(&seeds).expect("write seeds");
    engine.drain(5_000).expect("drain seeds");

    let exe = std::env::current_exe().expect("current_exe");
    let mut child = Command::new(exe)
        .args(["--exact", "--ignored", "s50_child_open_readonly_coexistence", "--nocapture"])
        .env(ENV_DB_PATH, &db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn open_readonly child");
    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut guard = ChildGuard::new(child);
    read_until_line(&mut reader, "READY");

    // Ingest > 1,200 WAL frames while child pins WAL and runs open_readonly queries.
    let pad = "c".repeat(20 * 1024);
    for b in 0..25 {
        let batch: Vec<PreparedWrite> = (0..10)
            .map(|j| node_write(&format!("live-{b}-{j}"), &format!("live-{b}-{j} {pad}"), "s50-ro"))
            .collect();
        engine.write(&batch).expect("write under RO child");
    }

    let drain_t0 = Instant::now();
    engine.drain(5_000).expect("drain must not fail under concurrent open_readonly child");
    assert!(
        drain_t0.elapsed() < Duration::from_secs(2),
        "drain blocked under pinned open_readonly child: {:?}",
        drain_t0.elapsed()
    );

    // Confirm child's open_readonly handle sees live committed writes immediately.
    {
        let stdin = guard.inner_mut().stdin.as_mut().expect("child stdin");
        writeln!(stdin, "CHECK live-24-9").expect("send CHECK");
        stdin.flush().expect("flush CHECK");
    }
    read_until_line(&mut reader, "SEEN");

    // Unpin child snapshot, then verify post-unpin drain checkpoints 100% cleanly.
    {
        let stdin = guard.inner_mut().stdin.as_mut().expect("child stdin");
        writeln!(stdin, "UNPIN").expect("send UNPIN");
        stdin.flush().expect("flush UNPIN");
    }
    read_until_line(&mut reader, "UNPINNED");

    engine.drain(5_000).expect("post-unpin drain");
    let flushed = count_main_copy_nodes_like(&db, dir.path(), "ro-post-unpin", "live-");
    assert_eq!(flushed, 250, "all 250 committed rows must checkpoint cleanly after child unpins");
    let stats = engine.coordinated_wal_checkpoint_stats_for_test();
    assert!(
        stats.post_drain_restart_runs >= 1,
        "post-unpin drain over >1,000-frame WAL must escalate to clean RESTART: {stats:?}"
    );

    {
        let stdin = guard.inner_mut().stdin.as_mut().expect("child stdin");
        writeln!(stdin, "EXIT").expect("send EXIT");
        stdin.flush().expect("flush EXIT");
    }
    guard.finish();
    engine.close().expect("close writer");
}

// ---------------------------------------------------------------------------
// Test 6: ExternalLitestream unpinned-first suppression + pinned salt/WAL proof
// ---------------------------------------------------------------------------

#[test]
fn s50_external_litestream_suppresses_post_drain_and_bulk_ingest_checkpoints() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("litestream.sqlite");
    let python = resolve_python_cmd();

    let extract_script = dir.path().join("s50_extract_ls.py");
    let consolidate_script = dir.path().join("s50_consolidate_ls.py");
    write_extract_harness_script(&extract_script, 2, false);
    write_consolidate_harness_script(&consolidate_script, false);

    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    };

    // Seed initial DB and close so main.sqlite holds schema + seed-0, then reopen in ExternalLitestream.
    {
        let seed_engine =
            Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg.clone())
                .expect("open seed ExternalLitestream")
                .engine;
        seed_engine
            .write(&[
                endpoint_node("ls-subj"),
                endpoint_node("ls-obj-1"),
                endpoint_node("ls-obj-2"),
                fact_edge("role", "ls-subj", "ls-obj-1", "ls-edge-1", None, 1_600_000_000),
                fact_edge("role", "ls-subj", "ls-obj-2", "ls-edge-2", None, 1_700_000_000),
            ])
            .expect("seed litestream");
        seed_engine.close().expect("close seed litestream");
    }

    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("reopen ExternalLitestream")
        .engine;

    // Initial write creates fresh -wal header so we can record WAL salt before Phase A.
    engine.write(&[node_write("post-seed-init", "init wal header", "s50-ls")]).expect("init write");
    let wal_path = sidecar(&db, "-wal");
    let salt_before = read_wal_salt(&wal_path).expect("WAL salt present after init write");

    // Phase A (UNPINNED — zero external readers): run > 4 MiB multi-batch ingest_with_extractor
    // + consolidate_with_provider + drain(5_000).
    let large_doc = "L".repeat(140 * 1024);
    let docs: Vec<ExtractDocument> = (0..36)
        .map(|i| ExtractDocument {
            source_doc_id: format!("ls-doc-{i:02}"),
            body: format!("ls-doc-{i:02} {large_doc}"),
        })
        .collect();
    let extract_cmd = [python.as_str(), "-u", extract_script.to_str().unwrap()];
    let extract_receipt =
        engine.ingest_with_extractor(&extract_cmd, &docs).expect("ExternalLitestream ingest");
    assert!(extract_receipt.edges_written >= 36);

    let consolidate_cmd = [python.as_str(), "-u", consolidate_script.to_str().unwrap()];
    let cons_receipt = engine
        .consolidate_with_provider(
            &consolidate_cmd,
            &[ConsolidateAxis {
                subject_logical_id: "ls-subj".to_string(),
                relation: "role".to_string(),
            }],
        )
        .expect("ExternalLitestream consolidate");
    assert_eq!(cons_receipt.edges_invalidated, 1);

    engine.drain(5_000).expect("ExternalLitestream unpinned drain");

    let wal_after_phase_a = fs::metadata(&wal_path).expect("wal meta after Phase A").len();
    assert!(
        wal_after_phase_a > BULK_INGEST_THRESHOLD_BYTES,
        "Phase A must exceed 4 MiB threshold to be non-vacuous, got {wal_after_phase_a} B"
    );
    let stats_a = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_a.post_drain_passive_runs, 0,
        "ExternalLitestream must suppress post_drain PASSIVE: {stats_a:?}"
    );
    assert_eq!(
        stats_a.post_drain_restart_runs, 0,
        "ExternalLitestream must suppress post_drain RESTART: {stats_a:?}"
    );
    assert_eq!(
        stats_a.bulk_ingest_passive_runs, 0,
        "ExternalLitestream must suppress bulk_ingest PASSIVE: {stats_a:?}"
    );
    assert_eq!(
        read_wal_salt(&wal_path),
        Some(salt_before),
        "ExternalLitestream Phase A must produce 0 WAL salt resets"
    );
    let leaked_post_seed = count_main_copy_nodes_like(&db, dir.path(), "ls-phase-a", "post-seed-");
    assert_eq!(
        leaked_post_seed, 0,
        "ExternalLitestream unpinned Phase A must leak 0 post-seed rows into main.sqlite"
    );
    let copy_a = dir.path().join("oracle-ls-edges.sqlite");
    let conn_a = open_main_copy_immutable(&db, &copy_a);
    let leaked_extracted: i64 = conn_a
        .query_row(
            "SELECT COUNT(*) FROM canonical_edges WHERE source_id LIKE 'ls-doc-%'",
            [],
            |r| r.get(0),
        )
        .expect("query extracted edges on immutable main.sqlite");
    drop(conn_a);
    let _ = fs::remove_file(&copy_a);
    assert_eq!(
        leaked_extracted, 0,
        "ExternalLitestream unpinned Phase A must leak 0 extracted edges into main.sqlite"
    );

    // Phase B (PINNED): attach real child-process BEGIN DEFERRED external WAL reader across
    // drain(5_000) + close(), asserting WAL salt and -wal preservation.
    let exe = std::env::current_exe().expect("current_exe");
    let mut child = Command::new(exe)
        .args(["--exact", "--ignored", "s50_child_external_wal_pin", "--nocapture"])
        .env(ENV_DB_PATH, &db)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn external WAL pin child");
    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut guard = ChildGuard::new(child);
    read_until_line(&mut reader, "PINNED");

    engine
        .write(&[node_write("post-seed-phase-b", "phase b payload under pin", "s50-ls")])
        .expect("phase B write");
    engine.drain(5_000).expect("phase B drain");
    engine.close().expect("phase B close under pin");

    assert!(
        wal_path.exists(),
        "-wal must be preserved across close() while external reader pins it"
    );
    assert_eq!(
        read_wal_salt(&wal_path),
        Some(salt_before),
        "WAL salt must remain identical across pinned drain() + close()"
    );
    let wal_after_phase_b = fs::metadata(&wal_path).expect("wal meta after close").len();
    assert!(
        wal_after_phase_b >= wal_after_phase_a,
        "-wal must not shrink across pinned close(): before={wal_after_phase_a}, after={wal_after_phase_b}"
    );

    {
        let stdin = guard.inner_mut().stdin.as_mut().expect("child stdin");
        writeln!(stdin, "RELEASE").expect("release child");
        stdin.flush().expect("flush release");
    }
    guard.finish();
}

// ---------------------------------------------------------------------------
// Test 7: Outer-loop ingest & consolidate PASSIVE, storm guard, keep-only skip,
//         and zero checkpoints inside Engine::write()
// ---------------------------------------------------------------------------

#[test]
fn s50_outer_loop_ingest_and_consolidate_passive_never_in_write() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("outer-loop.sqlite");
    let python = resolve_python_cmd();

    let extract_script = dir.path().join("s50_extract_outer.py");
    let cons_keep_script = dir.path().join("s50_cons_keep.py");
    let cons_mutate_script = dir.path().join("s50_cons_mutate.py");
    write_extract_harness_script(&extract_script, 1, true);
    write_consolidate_harness_script(&cons_keep_script, true);
    write_consolidate_harness_script(&cons_mutate_script, false);

    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open Standard outer-loop")
        .engine;

    // 1. Direct Engine::write() batches must NEVER run coordinated checkpoints.
    for i in 0..5 {
        engine
            .write(&[node_write(&format!("direct-{i}"), &"w".repeat(16 * 1024), "s50-direct")])
            .expect("direct write");
    }
    let stats_direct = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_direct.post_drain_passive_runs, 0,
        "Engine::write must not run post_drain PASSIVE"
    );
    assert_eq!(
        stats_direct.bulk_ingest_passive_runs, 0,
        "Engine::write must not run bulk_ingest PASSIVE"
    );
    assert_eq!(stats_direct.post_drain_restart_runs, 0, "Engine::write must not run RESTART");

    // 2. Outer-loop ingest_with_extractor PASSIVE: hold a transient reader while crossing
    //    BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES (4,120,032 B), then release reader before
    //    the next ingest batch so outer-loop PASSIVE achieves full backfill without drain().
    let pin = open_ro_pin_connection(&db);
    let extract_cmd = [python.as_str(), "-u", extract_script.to_str().unwrap()];
    let big_body = "E".repeat(220 * 1024);
    let pin_docs: Vec<ExtractDocument> = (0..22)
        .map(|i| ExtractDocument {
            source_doc_id: format!("ing-pin-{i:02}"),
            body: format!("ing-pin-{i:02} {big_body}"),
        })
        .collect();
    engine.ingest_with_extractor(&extract_cmd, &pin_docs).expect("pinned multi-batch ingest");

    let wal_path = sidecar(&db, "-wal");
    let wal_after_pin = fs::metadata(&wal_path).expect("wal meta").len();
    assert!(
        wal_after_pin >= BULK_INGEST_THRESHOLD_BYTES,
        "expected WAL >= {BULK_INGEST_THRESHOLD_BYTES} B during pinned ingest, got {wal_after_pin} B"
    );

    // Release transient reader before final ingest batch.
    pin.execute_batch("COMMIT;").expect("release pin");
    drop(pin);

    let final_docs = vec![ExtractDocument {
        source_doc_id: "ing-final-00".to_string(),
        body: "final unpinned batch triggering full outer-loop PASSIVE backfill".to_string(),
    }];
    engine.ingest_with_extractor(&extract_cmd, &final_docs).expect("unpinned final ingest");

    let stats_after_ingest = engine.coordinated_wal_checkpoint_stats_for_test();
    assert!(
        stats_after_ingest.bulk_ingest_passive_runs >= 1,
        "outer-loop ingest must run >= 1 PASSIVE checkpoint: {stats_after_ingest:?}"
    );
    assert_eq!(
        stats_after_ingest.post_drain_restart_runs, 0,
        "bulk ingest must never run RESTART: {stats_after_ingest:?}"
    );
    assert_eq!(
        stats_after_ingest.post_drain_passive_runs, 0,
        "ingest_with_extractor must not increment post_drain_passive_runs"
    );
    // Verify full backfill landed in main.sqlite without calling drain()!
    let copy_ing = dir.path().join("oracle-outer-ingest.sqlite");
    let conn_ing = open_main_copy_immutable(&db, &copy_ing);
    let edges_in_main: i64 = conn_ing
        .query_row("SELECT COUNT(*) FROM canonical_edges WHERE source_id LIKE 'ing-%'", [], |r| {
            r.get(0)
        })
        .expect("query ingested edges in main.sqlite");
    drop(conn_ing);
    let _ = fs::remove_file(&copy_ing);
    assert_eq!(
        edges_in_main, 23,
        "outer-loop PASSIVE must backfill 100% of ingested edges into main.sqlite without drain()"
    );

    // 3. Post-high-water fsync storm guard: -wal st_size is still >= 4,120,032 B after PASSIVE.
    //    Multiple small subsequent ingest batches must NOT re-trigger PASSIVE on every batch!
    assert!(
        fs::metadata(&wal_path).expect("wal meta").len() >= BULK_INGEST_THRESHOLD_BYTES,
        "-wal st_size should remain at high-water mark after PASSIVE"
    );
    let runs_before_small = stats_after_ingest.bulk_ingest_passive_runs;
    let small_docs: Vec<ExtractDocument> = (0..6)
        .map(|i| ExtractDocument {
            source_doc_id: format!("ing-small-{i:02}"),
            body: format!("tiny batch {i}"),
        })
        .collect();
    engine.ingest_with_extractor(&extract_cmd, &small_docs).expect("small subsequent ingests");
    let stats_after_small = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_after_small.bulk_ingest_passive_runs, runs_before_small,
        "post-high-water storm guard must suppress PASSIVE on small batches after full backfill: {stats_after_small:?}"
    );

    // 4. Outer-loop consolidate_with_provider:
    //    Seed competing edges, grow WAL slightly past high-water mark under a transient pin,
    //    release pin, then prove:
    //      (a) "keep"-only axes skip coordinate_bulk_ingest_wal_checkpoint completely,
    //      (b) a mutating ("invalidate") axis fires outer-loop PASSIVE and backfills,
    //      (c) a second small mutating axis is suppressed by the post-high-water storm guard.
    engine
        .write(&[
            endpoint_node("cons-keep-s"),
            endpoint_node("cons-keep-o1"),
            endpoint_node("cons-keep-o2"),
            fact_edge(
                "rel_k",
                "cons-keep-s",
                "cons-keep-o1",
                "ck-1",
                Some("keep 1"),
                1_600_000_000,
            ),
            fact_edge(
                "rel_k",
                "cons-keep-s",
                "cons-keep-o2",
                "ck-2",
                Some("keep 2"),
                1_700_000_000,
            ),
            endpoint_node("cons-mut1-s"),
            endpoint_node("cons-mut1-o1"),
            endpoint_node("cons-mut1-o2"),
            fact_edge(
                "rel_m",
                "cons-mut1-s",
                "cons-mut1-o1",
                "cm1-1",
                Some("mut1 old"),
                1_600_000_000,
            ),
            fact_edge(
                "rel_m",
                "cons-mut1-s",
                "cons-mut1-o2",
                "cm1-2",
                Some("mut1 new"),
                1_700_000_000,
            ),
            endpoint_node("cons-mut2-s"),
            endpoint_node("cons-mut2-o1"),
            endpoint_node("cons-mut2-o2"),
            fact_edge(
                "rel_m",
                "cons-mut2-s",
                "cons-mut2-o1",
                "cm2-1",
                Some("mut2 old"),
                1_600_000_000,
            ),
            fact_edge(
                "rel_m",
                "cons-mut2-s",
                "cons-mut2-o2",
                "cm2-2",
                Some("mut2 new"),
                1_700_000_000,
            ),
        ])
        .expect("seed consolidation edges");

    // Grow -wal strictly past last_backfilled_wal_bytes via direct Engine::write() while pinned
    // (remember direct write() never runs coordinated checkpoints!).
    let target_wal = stats_after_small.last_backfilled_wal_bytes.max(BULK_INGEST_THRESHOLD_BYTES);
    let pin2 = open_ro_pin_connection(&db);
    let grow_pad = "G".repeat(32 * 1024);
    let mut grow_idx = 0usize;
    while fs::metadata(&wal_path).expect("wal meta grow").len() <= target_wal {
        let batch: Vec<PreparedWrite> = (0..16)
            .map(|j| {
                grow_idx += 1;
                node_write(&format!("grow-{grow_idx}-{j}"), &grow_pad, "s50-grow")
            })
            .collect();
        engine.write(&batch).expect("grow WAL past high-water mark");
        assert!(grow_idx < 2_000, "WAL failed to grow past {target_wal} B");
    }
    pin2.execute_batch("COMMIT;").expect("release pin2");
    drop(pin2);

    let runs_before_keep =
        engine.coordinated_wal_checkpoint_stats_for_test().bulk_ingest_passive_runs;
    let keep_cmd = [python.as_str(), "-u", cons_keep_script.to_str().unwrap()];
    let keep_receipt = engine
        .consolidate_with_provider(
            &keep_cmd,
            &[ConsolidateAxis {
                subject_logical_id: "cons-keep-s".to_string(),
                relation: "rel_k".to_string(),
            }],
        )
        .expect("keep-only consolidate");
    assert_eq!(keep_receipt.edges_kept, 2);
    assert_eq!(keep_receipt.edges_invalidated, 0);
    assert_eq!(keep_receipt.edges_superseded, 0);
    assert_eq!(
        engine.coordinated_wal_checkpoint_stats_for_test().bulk_ingest_passive_runs,
        runs_before_keep,
        "keep-only consolidation axis must NOT trigger bulk_ingest PASSIVE"
    );

    // Mutating consolidation axis triggers outer-loop PASSIVE once, then storm guard suppresses
    // the second small mutating axis in the same session!
    let mut_cmd = [python.as_str(), "-u", cons_mutate_script.to_str().unwrap()];
    let mut_receipt = engine
        .consolidate_with_provider(
            &mut_cmd,
            &[
                ConsolidateAxis {
                    subject_logical_id: "cons-mut1-s".to_string(),
                    relation: "rel_m".to_string(),
                },
                ConsolidateAxis {
                    subject_logical_id: "cons-mut2-s".to_string(),
                    relation: "rel_m".to_string(),
                },
            ],
        )
        .expect("mutating consolidate");
    assert_eq!(mut_receipt.edges_invalidated, 2);
    let stats_after_cons = engine.coordinated_wal_checkpoint_stats_for_test();
    assert_eq!(
        stats_after_cons.bulk_ingest_passive_runs,
        runs_before_keep + 1,
        "first mutating consolidation axis must trigger PASSIVE once and second small axis must be storm-guarded: {stats_after_cons:?}"
    );
    assert_eq!(stats_after_cons.post_drain_restart_runs, 0);

    engine.close().expect("close outer-loop");
}
