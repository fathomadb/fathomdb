//! Slice 55 (`ALMOST-ESCAPE-HUNT`) adversarial hardening & regression suite.
//!
//! Covers probes `P55-1`, `P55-2`, `P55-3`, `P55-4`, `P55-5`, and `P55-7`
//! strictly against real FathomDB engines, bundled SQLite, and disposable
//! `/tmp` `TempDir` stores. Declared in `Cargo.toml` with
//! `required-features = ["operator", "test-hooks"]` and zero item-level
//! `#[cfg(feature = ...)]` attributes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    inspect_data_plane_integrity, open_exclusive, read_migration_history, verify_export_file,
    ActuationBatchV1, ActuationOperationV1, ActuationOutcomeV1, ArmDegradation, ArtifactRevisionId,
    CleanupResult, DataPlaneIntegrityRequestV1, DegradationReason, EmbedderChoice,
    EmbeddingReadinessState, Engine, EngineConfig, EngineError, EngineOpenError, ErasureBlocker,
    ErasurePhase, EvidenceRefV1, EvidenceResolveManyItemV1, EvidenceResolveManyRequestV1,
    EvidenceSearchRequestV1, ExtractDocument, FrozenReadErrorReason, InitialState,
    LatestStateActuationV1, LifecycleState, PageRequestV1, PhysicalErasurePolicy,
    PhysicalErasureSelector, PreparedWrite, ProjectionRole, ProjectionSpec, ProjectionTarget,
    ProjectionVector, PropertyEntityClass, ProvenancedNodeV1, QueueResult, ReadContextV1, ReadView,
    SearchFilter, SoftFallbackBranch, SourceId, SourceVersionId, StoredHeadCoverageV1, SyncMode,
    TestEmbedderChoice, WalReplicationMode, WriteProvenanceV1, DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const ENV_DB_PATH: &str = "FATHOMDB_S55_DB_PATH";
const ENV_MODE: &str = "FATHOMDB_S55_MODE";
const ENV_SYNC_MODE: &str = "FATHOMDB_S55_SYNC_MODE";
const ENV_TICKET: &str = "FATHOMDB_S55_TICKET";

#[derive(Clone, Debug)]
struct DeterministicEmbedder;

impl Embedder for DeterministicEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("slice55-deterministic", "v1", 8)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut vector = vec![0.0_f32; 8];
        for (idx, byte) in text.bytes().enumerate() {
            vector[idx % 8] += f32::from(byte) / 255.0;
        }
        let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut vector {
                *v /= norm;
            }
        } else {
            vector[0] = 1.0;
        }
        Ok(vector)
    }
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut s = db.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn sha256_file_if_exists(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Some(out)
}

fn file_contains_bytes(path: &Path, needle: &[u8]) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    bytes.windows(needle.len()).any(|w| w == needle)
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

/// Stream-copy `src_db` alone (without `-wal` or `-shm`) so Windows
/// `IoCheckShareAccess` succeeds alongside a live SQLite writer handle.
fn open_main_copy_immutable(src_db: &Path, copy_path: &Path) -> Connection {
    if copy_path.exists() {
        let _ = fs::remove_file(copy_path);
    }
    let mut src = File::open(src_db).expect("open main.sqlite for immutable copy");
    let mut dst = File::create(copy_path).expect("create immutable copy target");
    std::io::copy(&mut src, &mut dst).expect("stream-copy main.sqlite");
    dst.flush().expect("flush immutable copy");
    drop(dst);
    drop(src);
    Connection::open_with_flags(
        immutable_sqlite_uri(copy_path),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI,
    )
    .expect("open immutable main copy")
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

fn typed_node_write(logical_id: &str, kind: &str, body: &str, source_id: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.to_string(),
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

fn edge_write(
    logical_id: &str,
    from_id: &str,
    to_id: &str,
    body: &str,
    source_id: &str,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: "relates_to".to_string(),
        from: from_id.to_string(),
        to: to_id.to_string(),
        source_id: SourceId::new(source_id).expect("valid source_id"),
        logical_id: Some(logical_id.to_string()),
        body: Some(body.to_string()),
        t_valid: None,
        t_invalid: None,
        confidence: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties: None,
    }
}

fn provenanced_node_write(
    logical_id: &str,
    kind: &str,
    rev_id: &str,
    sv_id: &str,
    source_id: &str,
    body: &str,
) -> PreparedWrite {
    PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        logical_id: Some(logical_id.to_string()),
        kind: kind.to_string(),
        body: body.to_string(),
        source_id: SourceId::new(source_id).expect("valid source_id"),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(rev_id).expect("rev_id"),
            SourceVersionId::new(sv_id).expect("sv_id"),
        ),
        properties: None,
    })
}

fn doc_context() -> ReadContextV1 {
    let mut filter = SearchFilter::default();
    filter.kind = Some("Doc".into());
    ReadContextV1::new(ReadView::default(), filter).unwrap()
}

fn default_context() -> ReadContextV1 {
    ReadContextV1::new(ReadView::default(), SearchFilter::default()).unwrap()
}

fn seed_store(db: &Path) {
    let opened = Engine::open_with_choice(db, EmbedderChoice::None).expect("seed open");
    opened
        .engine
        .write(&[node_write("seed-1", "seed payload body", "src-seed")])
        .expect("seed write");
    opened.engine.close().expect("seed close");
}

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

fn write_extract_harness_script(path: &Path) {
    let script = r#"import json
import sys

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    t = msg.get("type")
    if t == "hello":
        print(json.dumps({
            "protocol": "fathomdb.extract.v1",
            "type": "ready",
            "schema_version": 1,
            "provider": "s55-stub",
            "model": "s55-extract-v1",
            "supports": {},
            "max_docs_per_request": 16,
        }), flush=True)
    elif t == "extract":
        req_id = msg.get("request_id", "req")
        entities = []
        edges = []
        for doc in msg.get("documents", []):
            doc_id = doc.get("source_doc_id", "")
            body = doc.get("body", "")
            a_name = f"s55-ent-a-{doc_id}"
            b_name = f"s55-ent-b-{doc_id}"
            entities.append({"name": a_name, "type": "person", "source_doc_id": doc_id})
            entities.append({"name": b_name, "type": "org", "source_doc_id": doc_id})
            edges.append({
                "from_entity": a_name,
                "to_entity": b_name,
                "relation": "linked_to",
                "body": body,
                "t_valid": "2026-01-01T00:00:00Z",
                "confidence": 0.9,
                "source_doc_id": doc_id,
            })
        print(json.dumps({
            "protocol": "fathomdb.extract.v1",
            "type": "result",
            "request_id": req_id,
            "entities": entities,
            "edges": edges,
            "warnings": [],
        }), flush=True)
"#;
    fs::write(path, script).expect("write extract script");
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn inner_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("child present")
    }

    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn wait_success(mut self) {
        if let Some(mut child) = self.0.take() {
            let status = child.wait().expect("wait child");
            assert!(status.success(), "child helper exited unsuccessfully: {status:?}");
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

fn spawn_ignored_helper(
    test_name: &str,
    envs: &[(&str, &str)],
) -> (ChildGuard, BufReader<std::process::ChildStdout>) {
    let exe = std::env::current_exe().expect("current_exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "--ignored", test_name, "--nocapture"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn ignored helper");
    let stdout = child.stdout.take().expect("child stdout");
    (ChildGuard::new(child), BufReader::new(stdout))
}

fn wait_for_line(reader: &mut BufReader<std::process::ChildStdout>, expected: &str) {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("read helper stdout");
        assert!(n > 0, "helper process exited before emitting {expected:?}");
        if line.trim() == expected {
            return;
        }
    }
}

fn send_line(child: &mut ChildGuard, msg: &str) {
    let stdin = child.inner_mut().stdin.as_mut().expect("child stdin");
    writeln!(stdin, "{msg}").expect("write child stdin");
    stdin.flush().expect("flush child stdin");
}

#[cfg(unix)]
struct RestoreDirMode {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl Drop for RestoreDirMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

// ============================================================================
// P55-1: Sidecar symlink / FIFO / directory attacks + case-insensitive backup
// ============================================================================

#[cfg(unix)]
fn create_fifo(path: &Path) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let cpath = CString::new(path.as_os_str().as_bytes()).expect("fifo path cstring");
    let rc = unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) };
    assert_eq!(rc, 0, "mkfifo failed for {}: {}", path.display(), std::io::Error::last_os_error());
}

#[cfg(unix)]
const FIFO_CHILD_TEST: &str = "s55_p1_fifo_child_probe";

#[cfg(unix)]
fn run_fifo_child(mode: &str, db: &Path) -> Result<std::process::ExitStatus, String> {
    let exe = std::env::current_exe().expect("current_exe");
    let mut child = Command::new(exe)
        .arg("--exact")
        .arg(FIFO_CHILD_TEST)
        .arg("--nocapture")
        .env("FATHOMDB_S55_FIFO_MODE", mode)
        .env("FATHOMDB_S55_FIFO_DB", db)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fifo child");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => return Ok(status),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("FIFO child hung > 10s in mode={mode} on {}", db.display()));
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(unix)]
#[test]
fn s55_p1_fifo_child_probe() {
    let Ok(mode) = std::env::var("FATHOMDB_S55_FIFO_MODE") else {
        return;
    };
    let db = PathBuf::from(std::env::var("FATHOMDB_S55_FIFO_DB").expect("FIFO_DB"));
    match mode.as_str() {
        "open" => {
            let _ = Engine::open_with_choice(&db, EmbedderChoice::None)
                .expect_err("open must reject FIFO sidecar");
        }
        "open_readonly" => {
            let _ = Engine::open_readonly(&db).expect_err("open_readonly must reject FIFO");
        }
        "open_exclusive" => {
            let _ = open_exclusive(&db).expect_err("open_exclusive must reject FIFO");
        }
        "read_migration_history" => {
            let _ =
                read_migration_history(&db).expect_err("read_migration_history must reject FIFO");
        }
        other => panic!("unexpected FIFO child mode: {other}"),
    }
}

#[test]
fn s55_p1_sidecar_symlink_fifo_dir_fail_closed() {
    let dir = TempDir::new().unwrap();

    // Directory sidecar attacks on all platforms for [-wal, -shm, -journal, .lock, .rlock]
    for suffix in ["-wal", "-shm", "-journal", ".lock", ".rlock"] {
        let db = dir.path().join(format!("dir-{}.sqlite", suffix.trim_start_matches(['-', '.'])));
        seed_store(&db);
        let main_sha_before = sha256_file_if_exists(&db).unwrap();
        let sc = sidecar(&db, suffix);
        let _ = fs::remove_file(&sc);
        fs::create_dir(&sc).unwrap();

        assert!(
            Engine::open_with_choice(&db, EmbedderChoice::None).is_err(),
            "open must reject directory at {suffix}"
        );
        assert!(open_exclusive(&db).is_err(), "open_exclusive must reject directory at {suffix}");
        if matches!(suffix, "-wal" | "-shm" | "-journal" | ".rlock") {
            assert!(
                Engine::open_readonly(&db).is_err(),
                "open_readonly must reject directory at {suffix}"
            );
            assert!(
                read_migration_history(&db).is_err(),
                "read_migration_history must reject directory at {suffix}"
            );
        }
        assert_eq!(
            sha256_file_if_exists(&db).as_deref(),
            Some(main_sha_before.as_str()),
            "AC-024b main DB bytes mutated on directory {suffix}"
        );
        let _ = fs::remove_dir(&sc);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let victim = dir.path().join("victim.bin");
        let victim_payload = b"SENSITIVE_VICTIM_SENTINEL_BYTES_DO_NOT_CLOBBER_0838";
        fs::write(&victim, victim_payload).unwrap();
        let victim_sha_before = sha256_file_if_exists(&victim).unwrap();

        // status() must also fail closed on non-regular -wal (directory, symlink, FIFO)
        // swapped beneath a live open_readonly engine. POSIX allows unlinking an open
        // -wal beneath an active SQLite reader, whereas Windows NTFS forbids unlinking
        // an open Win32 -wal handle (pre-open directory sidecar rejection on Windows is
        // already verified in the loop above).
        {
            let db = dir.path().join("status-sidecar.sqlite");
            seed_store(&db);
            let ro = Engine::open_readonly(&db).expect("open_readonly for status probe").engine;
            let wal = sidecar(&db, "-wal");
            let _ = fs::remove_file(&wal);
            fs::create_dir(&wal).unwrap();
            assert_eq!(ro.status(), Err(EngineError::Storage), "status() must reject dir -wal");
            fs::remove_dir(&wal).unwrap();
            symlink(&victim, &wal).unwrap();
            assert_eq!(ro.status(), Err(EngineError::Storage), "status() must reject symlink -wal");
            fs::remove_file(&wal).unwrap();
            create_fifo(&wal);
            assert_eq!(ro.status(), Err(EngineError::Storage), "status() must reject FIFO -wal");
            fs::remove_file(&wal).unwrap();
            ro.close().expect("close ro");
        }

        for suffix in ["-wal", "-shm", "-journal", ".lock", ".rlock"] {
            let db =
                dir.path().join(format!("sym-{}.sqlite", suffix.trim_start_matches(['-', '.'])));
            seed_store(&db);
            let main_sha_before = sha256_file_if_exists(&db).unwrap();
            let sc = sidecar(&db, suffix);
            let _ = fs::remove_file(&sc);
            symlink(&victim, &sc).unwrap();

            assert!(
                Engine::open_with_choice(&db, EmbedderChoice::None).is_err(),
                "open must reject symlink at {suffix}"
            );
            assert!(open_exclusive(&db).is_err(), "open_exclusive must reject symlink at {suffix}");
            if matches!(suffix, "-wal" | "-shm" | "-journal" | ".rlock") {
                assert!(
                    Engine::open_readonly(&db).is_err(),
                    "open_readonly must reject symlink at {suffix}"
                );
                assert!(
                    read_migration_history(&db).is_err(),
                    "read_migration_history must reject symlink at {suffix}"
                );
            }
            assert_eq!(
                sha256_file_if_exists(&victim).as_deref(),
                Some(victim_sha_before.as_str()),
                "victim clobbered via symlink at {suffix}"
            );
            assert_eq!(
                sha256_file_if_exists(&db).as_deref(),
                Some(main_sha_before.as_str()),
                "AC-024b main DB bytes mutated on symlink {suffix}"
            );
            let _ = fs::remove_file(&sc);
        }

        // Fresh-DB symlink attack: planted symlink at -wal/-shm/-journal must NOT be followed.
        for suffix in ["-wal", "-shm", "-journal"] {
            let fresh_db = dir
                .path()
                .join(format!("fresh-sym-{}.sqlite", suffix.trim_start_matches(['-', '.'])));
            let empty_victim = dir.path().join(format!("empty-victim-{suffix}.bin"));
            fs::write(&empty_victim, b"").unwrap();
            symlink(&empty_victim, sidecar(&fresh_db, suffix)).unwrap();

            assert!(
                Engine::open_with_choice(&fresh_db, EmbedderChoice::None).is_err(),
                "fresh open must reject symlink at {suffix}"
            );
            assert_eq!(
                fs::read(&empty_victim).unwrap(),
                b"",
                "empty victim clobbered during fresh open via {suffix}"
            );
            let _ = fs::remove_file(sidecar(&fresh_db, suffix));
        }

        // FIFO attacks executed in 2s-timeout child process (proves zero open(2) hang).
        for suffix in [".lock", ".rlock", "-wal", "-shm", "-journal"] {
            let db =
                dir.path().join(format!("fifo-{}.sqlite", suffix.trim_start_matches(['-', '.'])));
            seed_store(&db);
            let main_sha_before = sha256_file_if_exists(&db).unwrap();
            let sc = sidecar(&db, suffix);
            let _ = fs::remove_file(&sc);
            create_fifo(&sc);

            let modes: &[&str] = if suffix == ".lock" {
                &["open", "open_exclusive"]
            } else {
                &["open", "open_readonly", "open_exclusive", "read_migration_history"]
            };
            for mode in modes {
                let status = run_fifo_child(mode, &db)
                    .unwrap_or_else(|e| panic!("FIFO hang on {suffix}: {e}"));
                assert!(
                    status.success(),
                    "FIFO child failed in mode={mode} for {suffix}: {status:?}"
                );
            }
            assert_eq!(
                sha256_file_if_exists(&db).as_deref(),
                Some(main_sha_before.as_str()),
                "AC-024b main DB bytes mutated on FIFO {suffix}"
            );
            let _ = fs::remove_file(&sc);
        }
    }
}

#[test]
fn s55_p1_case_insensitive_sidecar_collision_refused() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("store.sqlite");
    let opened = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open store");
    opened
        .engine
        .write(&[node_write("ci-1", "case insensitive collision test", "src-ci")])
        .expect("write");

    for upper in [
        "STORE.SQLITE",
        "STORE.SQLITE-JOURNAL",
        "STORE.SQLITE-WAL",
        "STORE.SQLITE-SHM",
        "STORE.SQLITE.LOCK",
        "STORE.SQLITE.RLOCK",
    ] {
        let candidate = dir.path().join(upper);
        let err = opened
            .engine
            .backup(&candidate)
            .expect_err(&format!("backup must refuse case-variant live path {upper}"));
        assert!(
            matches!(err, EngineError::Storage),
            "expected Storage for backup({upper}), got {err:?}"
        );
        let manifest = dir.path().join(format!("mf-{upper}.json"));
        let err = opened
            .engine
            .safe_export(&candidate, &manifest)
            .expect_err(&format!("safe_export must refuse case-variant live path {upper}"));
        assert!(
            matches!(err, EngineError::Storage),
            "expected Storage for safe_export({upper}), got {err:?}"
        );
    }

    opened.engine.close().expect("close");
}

// ============================================================================
// P55-2: Cross-OS Child::kill() Crash Recovery & Fresh-DB Bootstrap Race
// ============================================================================

#[test]
#[ignore]
fn _s55_child_crash_writer() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("DB_PATH"));
    let sync_mode = match std::env::var(ENV_SYNC_MODE).expect("SYNC_MODE").as_str() {
        "full" => SyncMode::Full,
        _ => SyncMode::Normal,
    };
    let cfg = EngineConfig {
        sync_mode: Some(sync_mode),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    };
    // Exercise Memex open_fresh sequence: open(create=true) -> close -> reopen(create=false).
    {
        let fresh = Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
            cfg.clone(),
        )
        .expect("child open_fresh create");
        fresh.engine.close().expect("child open_fresh close");
    }
    let reopened = Engine::open_with_choice_config_create_and_migrate(
        &db,
        EmbedderChoice::None,
        cfg.clone(),
        false,
        false,
        None,
    )
    .expect("child reopen create=false");
    reopened.engine.close().expect("child close create=false check");

    let opened = Engine::open_with_test_choice_and_config_for_test(
        &db,
        TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
        cfg,
    )
    .expect("child reopen with embedder");
    let engine = opened.engine;
    for batch_idx in 0..5usize {
        let writes: Vec<PreparedWrite> = (0..12usize)
            .map(|row| {
                let id = format!("crash-{batch_idx}-{row}");
                node_write(&id, &format!("acknowledged payload {batch_idx}:{row}"), "src-crash")
            })
            .collect();
        engine.write(&writes).expect("child write batch");
    }
    engine.drain(10_000).expect("child drain");
    // Leave fresh uncommitted-to-main WAL frames active before abrupt termination.
    let tail_writes: Vec<PreparedWrite> = (0..10usize)
        .map(|row| {
            node_write(&format!("crash-tail-{row}"), &format!("tail wal frame {row}"), "src-tail")
        })
        .collect();
    engine.write(&tail_writes).expect("child tail write");

    println!("READY_TO_KILL");
    let _ = std::io::stdout().flush();
    let mut buf = String::new();
    let _ = std::io::stdin().read_line(&mut buf);
    std::mem::forget(engine);
}

#[test]
fn s55_p2_cross_os_child_kill_recovery_normal_and_full() {
    for (label, sync_mode) in [("normal", SyncMode::Normal), ("full", SyncMode::Full)] {
        let dir = TempDir::new().unwrap();
        let db = dir.path().join(format!("crash-{label}.sqlite"));
        let db_str = db.to_str().expect("utf8 db path");

        let (mut child, mut reader) = spawn_ignored_helper(
            "_s55_child_crash_writer",
            &[(ENV_DB_PATH, db_str), (ENV_SYNC_MODE, label)],
        );
        wait_for_line(&mut reader, "READY_TO_KILL");
        let child_pid = child.inner_mut().id();

        // Abrupt cross-OS termination (SIGKILL on Unix / TerminateProcess on Windows).
        child.kill_and_wait();

        let lock_file = sidecar(&db, ".lock");
        assert!(lock_file.exists(), "{label}: dead-PID .lock should remain after Child::kill");
        assert!(sidecar(&db, "-wal").exists(), "{label}: -wal should exist after Child::kill");
        let lock_sha_before_ro = sha256_file_if_exists(&lock_file).unwrap();

        let mut expected = BTreeMap::new();
        for batch_idx in 0..5usize {
            for row in 0..12usize {
                expected.insert(
                    format!("crash-{batch_idx}-{row}"),
                    sha256_bytes_hex(format!("acknowledged payload {batch_idx}:{row}").as_bytes()),
                );
            }
        }
        for row in 0..10usize {
            expected.insert(
                format!("crash-tail-{row}"),
                sha256_bytes_hex(format!("tail wal frame {row}").as_bytes()),
            );
        }

        // (a) Subsequent open_readonly admits cleanly without mutating .lock and reads all rows.
        let ro = Engine::open_readonly(&db).expect("open_readonly after Child::kill").engine;
        assert_eq!(
            sha256_file_if_exists(&lock_file).as_deref(),
            Some(lock_sha_before_ro.as_str()),
            "{label}: open_readonly must not mutate dead-PID .lock"
        );
        for (id, want_sha) in &expected {
            let got = ro
                .read_get(id, &ReadView::default())
                .expect("ro read_get")
                .unwrap_or_else(|| panic!("{label}: ro missing acknowledged row {id}"));
            assert_eq!(sha256_bytes_hex(got.body.as_bytes()), *want_sha);
        }
        ro.close().expect("close ro");

        // (b) Subsequent writable open recovers 100% of acknowledged rows and updates .lock PID.
        let cfg = EngineConfig {
            sync_mode: Some(sync_mode),
            scheduler_runtime_threads: Some(1),
            ..EngineConfig::default()
        };
        let recovered = Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
            cfg,
        )
        .expect("writable recovery open")
        .engine;

        #[cfg(unix)]
        {
            let lock_text = fs::read_to_string(&lock_file).expect("read .lock text");
            let my_pid = std::process::id().to_string();
            assert!(
                lock_text.contains(&my_pid),
                "{label}: .lock should carry new writer PID {my_pid} (old={child_pid}), got {lock_text:?}"
            );
        }
        let _ = child_pid;

        for (id, want_sha) in &expected {
            let got = recovered
                .read_get(id, &ReadView::default())
                .expect("recovered read_get")
                .unwrap_or_else(|| panic!("{label}: writer recovery missing row {id}"));
            assert_eq!(sha256_bytes_hex(got.body.as_bytes()), *want_sha);
        }
        recovered.drain(10_000).expect("drain recovered");
        recovered.close().expect("close recovered");

        // PRAGMA integrity_check == "ok" and inspect_data_plane_integrity == 0 findings.
        let raw = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let integrity: String = raw.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(integrity, "ok", "{label}: PRAGMA integrity_check failed: {integrity}");
        drop(raw);

        let dpi_req = DataPlaneIntegrityRequestV1::all(10_000, 100).expect("dpi req");
        let dpi = inspect_data_plane_integrity(&db, dpi_req).expect("dpi report");
        assert!(
            dpi.findings.is_empty(),
            "{label}: expected 0 DPI findings, got {:?}",
            dpi.findings
        );
    }
}

#[test]
fn s55_p2_concurrent_fresh_db_bootstrap_vs_ro_openers() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(dir.path().join("bootstrap-race.sqlite"));
    let start = Arc::new(Barrier::new(7));
    let done = Arc::new(AtomicBool::new(false));
    let clean_opens = Arc::new(AtomicUsize::new(0));
    let expected_refusals = Arc::new(AtomicUsize::new(0));

    let mut readers = Vec::new();
    for _ in 0..6 {
        let db = Arc::clone(&db);
        let start = Arc::clone(&start);
        let done = Arc::clone(&done);
        let clean_opens = Arc::clone(&clean_opens);
        let expected_refusals = Arc::clone(&expected_refusals);
        readers.push(thread::spawn(move || {
            start.wait();
            while !done.load(Ordering::Acquire) {
                match Engine::open_readonly(db.as_ref()) {
                    Ok(opened) => {
                        clean_opens.fetch_add(1, Ordering::Relaxed);
                        let _vis = opened
                            .engine
                            .read_visibility_state()
                            .expect("admitted ro read_visibility_state");
                        let _ = opened
                            .engine
                            .read_get("boot-1", &ReadView::default())
                            .expect("admitted ro read_get");
                        opened.engine.close().expect("close ro");
                    }
                    Err(
                        EngineOpenError::DatabaseNotFound { .. }
                        | EngineOpenError::DatabaseLocked { .. },
                    ) => {
                        expected_refusals.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(other) => {
                        panic!("unexpected open_readonly error during fresh bootstrap: {other:?}");
                    }
                }
            }
        }));
    }

    start.wait();
    let writer = Engine::open_with_choice(db.as_ref(), EmbedderChoice::None)
        .expect("fresh bootstrap writer open")
        .engine;
    writer
        .write(&[
            node_write("boot-1", "bootstrap row one", "src-boot"),
            node_write("boot-2", "bootstrap row two", "src-boot"),
        ])
        .expect("bootstrap write");
    thread::sleep(Duration::from_millis(80));
    done.store(true, Ordering::Release);
    for h in readers {
        h.join().expect("reader thread must not panic");
    }

    let ro = Engine::open_readonly(db.as_ref()).expect("post-bootstrap open_readonly").engine;
    assert_eq!(
        ro.read_get("boot-1", &ReadView::default()).unwrap().unwrap().body,
        "bootstrap row one"
    );
    assert_eq!(
        ro.read_get("boot-2", &ReadView::default()).unwrap().unwrap().body,
        "bootstrap row two"
    );
    ro.close().expect("close post-bootstrap ro");
    writer.close().expect("close bootstrap writer");
    assert!(
        clean_opens.load(Ordering::Relaxed) + expected_refusals.load(Ordering::Relaxed) > 0,
        "concurrent ro openers must execute at least one attempt"
    );
}

// ============================================================================
// P55-3: Long-Lived Cross-Process open_readonly Coherence & Policy Split
// ============================================================================

#[test]
#[ignore]
fn _s55_child_ro_coherence() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("DB_PATH"));
    let mode = std::env::var(ENV_MODE).expect("MODE");
    let ro = Engine::open_readonly(&db).expect("child open_readonly").engine;
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();

    if mode == "store_a" {
        let mut last_gen = ro.read_visibility_state().expect("vis0").generation;
        let frozen_before =
            ro.freeze_read_context(&default_context()).expect("freeze before destructive write");
        println!("OPENED_A");
        let _ = std::io::stdout().flush();

        // Phase 1: after writer writes + drains vector projections
        assert_eq!(lines.next().unwrap().unwrap().trim(), "CHECK_V1");
        let vis1 = ro.read_visibility_state().expect("vis1");
        assert!(
            vis1.generation > last_gen,
            "vis must advance monotonically: {last_gen} -> {}",
            vis1.generation
        );
        last_gen = vis1.generation;
        assert_eq!(
            ro.read_get("a-keep", &ReadView::default()).unwrap().unwrap().body,
            "alpha initial body"
        );
        let readiness1 = ro.read_embedding_readiness().expect("readiness1");
        assert_eq!(
            readiness1.state,
            EmbeddingReadinessState::Ready,
            "expected Ready embedding readiness after writer drain: {readiness1:?}"
        );
        assert_eq!(readiness1.pending_count, 0);
        let search_res = ro.search("alpha").expect("search alpha");
        assert!(!search_res.results.is_empty(), "expected search hit for alpha");
        println!("OK_V1");
        let _ = std::io::stdout().flush();

        // Phase 2: after writer supersedes a-keep, transitions a-del to Deleted,
        // configures projections, and erases src-erase.
        assert_eq!(lines.next().unwrap().unwrap().trim(), "CHECK_V2");
        let vis2 = ro.read_visibility_state().expect("vis2");
        assert!(
            vis2.generation > last_gen,
            "vis must advance monotonically: {last_gen} -> {}",
            vis2.generation
        );

        assert_eq!(
            ro.read_get("a-keep", &ReadView::default()).unwrap().unwrap().body,
            "alpha superseded body"
        );
        assert!(
            ro.read_get("a-del", &ReadView::default()).unwrap().is_none(),
            "deleted node must not appear active on long-lived open_readonly"
        );
        assert!(
            ro.read_get("a-erase", &ReadView::default()).unwrap().is_none(),
            "erased node must not appear active on long-lived open_readonly"
        );
        let hits_erased = ro.search("erased_unique_token_p553").expect("search erased");
        assert!(hits_erased.results.is_empty(), "erased token must not match active search");

        let proj_status_before = ro.read_projection_status().expect("read_projection_status");
        assert!(
            proj_status_before.projections.iter().any(|p| p.name == "tag"),
            "long-lived ro must reflect configure_projections: {:?}",
            proj_status_before.projections
        );
        // StoredHeadCoverageV1 transitions Unavailable(StateChanged) -> Available after
        // read_projection_generation_status().
        assert!(
            matches!(proj_status_before.vector_coverage, StoredHeadCoverageV1::Unavailable { .. }),
            "expected Unavailable StoredHeadCoverageV1 before generation-status refresh, got {:?}",
            proj_status_before.vector_coverage
        );
        let _gen_status =
            ro.read_projection_generation_status().expect("read_projection_generation_status");
        let proj_status_after = ro.read_projection_status().expect("read_projection_status after");
        assert!(
            matches!(proj_status_after.vector_coverage, StoredHeadCoverageV1::Available { .. }),
            "expected Available StoredHeadCoverageV1 after read_projection_generation_status, got {:?}",
            proj_status_after.vector_coverage
        );

        // FrozenReadContextV1 captured prior to destructive write/erasure must return StateDrifted.
        let drifted = ro
            .search_frozen("alpha", &frozen_before, 0, false, 0.3, 0, false, 10)
            .expect_err("frozen context from pre-erasure must drift");
        assert!(
            matches!(
                drifted,
                EngineError::FrozenRead(ref e) if e.reason == FrozenReadErrorReason::StateDrifted
            ),
            "expected StateDrifted, got {drifted:?}"
        );
        println!("OK_V2");
        let _ = std::io::stdout().flush();

        assert_eq!(lines.next().unwrap().unwrap().trim(), "CLOSE");
        ro.close().expect("close ro A");
    } else if mode == "store_b" {
        let ticket = std::env::var(ENV_TICKET).expect("TICKET");
        println!("OPENED_B");
        let _ = std::io::stdout().flush();

        assert_eq!(lines.next().unwrap().unwrap().trim(), "CHECK_QUEUED");
        let st_q =
            ro.physical_erasure_status(&ticket).expect("ro status queued").expect("ticket queued");
        assert_eq!(st_q.phase, ErasurePhase::Queued, "expected Queued: {st_q:?}");
        let pend_q = ro.pending_erasures().expect("ro pending queued");
        assert!(!pend_q.is_empty(), "expected non-empty pending_erasures while Queued");
        println!("OK_QUEUED");
        let _ = std::io::stdout().flush();

        assert_eq!(lines.next().unwrap().unwrap().trim(), "CHECK_COMPLETE");
        let st_c = ro
            .physical_erasure_status(&ticket)
            .expect("ro status complete")
            .expect("ticket complete");
        assert_eq!(st_c.phase, ErasurePhase::Complete, "expected Complete: {st_c:?}");
        let pend_c = ro.pending_erasures().expect("ro pending complete");
        assert!(pend_c.is_empty(), "expected empty pending_erasures after Complete: {pend_c:?}");
        println!("OK_COMPLETE");
        let _ = std::io::stdout().flush();

        assert_eq!(lines.next().unwrap().unwrap().trim(), "CLOSE");
        ro.close().expect("close ro B");
    } else {
        panic!("unknown coherence child mode: {mode}");
    }
}

#[test]
fn s55_p3_long_lived_cross_process_ro_coherence_policy_split_and_drift() {
    let dir = TempDir::new().unwrap();

    // --- Store A (Autonomous policy) ---
    {
        let db_a = dir.path().join("store-a-autonomous.sqlite");
        let cfg_a = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
        let writer = Engine::open_with_test_choice_and_config_for_test(
            &db_a,
            TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
            cfg_a,
        )
        .expect("open Store A")
        .engine;
        writer.write(&[node_write("a-seed", "seed row a", "src-a-seed")]).expect("seed a");
        writer.drain(10_000).expect("drain seed a");

        let (mut child, mut reader) = spawn_ignored_helper(
            "_s55_child_ro_coherence",
            &[(ENV_DB_PATH, db_a.to_str().unwrap()), (ENV_MODE, "store_a")],
        );
        wait_for_line(&mut reader, "OPENED_A");

        writer
            .write(&[
                node_write("a-keep", "alpha initial body", "src-a-keep"),
                node_write("a-del", "to be deleted body", "src-a-del"),
                node_write("a-erase", "erased_unique_token_p553 body", "src-a-erase"),
            ])
            .expect("write v1");
        writer.drain(10_000).expect("drain v1");
        send_line(&mut child, "CHECK_V1");
        wait_for_line(&mut reader, "OK_V1");

        writer
            .write(&[node_write("a-keep", "alpha superseded body", "src-a-keep")])
            .expect("supersede a-keep");
        writer
            .transition("a-del", LifecycleState::Deleted, Some("p55-3 delete".to_string()))
            .expect("transition a-del Deleted");
        let spec = ProjectionSpec {
            name: "tag".to_string(),
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
            entity_class: PropertyEntityClass::Node,
        };
        writer.configure_projections(&[spec], &[]).expect("configure_projections");
        writer.erase_source("src-a-erase").expect("erase src-a-erase");
        writer.drain(10_000).expect("drain v2");

        send_line(&mut child, "CHECK_V2");
        wait_for_line(&mut reader, "OK_V2");

        send_line(&mut child, "CLOSE");
        child.wait_success();
        writer.close().expect("close writer A");
    }

    // --- Store B (ExplicitMaintenance policy) ---
    {
        let db_b = dir.path().join("store-b-explicit.sqlite");
        let cfg_b = EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
            scheduler_runtime_threads: Some(1),
            ..EngineConfig::default()
        };
        let writer = Arc::new(
            Engine::open_with_choice_and_config(&db_b, EmbedderChoice::None, cfg_b)
                .expect("open Store B")
                .engine,
        );
        writer
            .write(&[
                node_write("b-keep", "store b survivor", "src-b-keep"),
                node_write("b-erase", "store b canary payload", "src-b-erase"),
            ])
            .expect("write B");
        let ticket = {
            let mut qm = writer.begin_erasure_maintenance(5_000).expect("begin maint for queue B");
            let ticket = match qm
                .queue_physical_erasure(
                    PhysicalErasureSelector::SourceAllAtCut {
                        source_id: "src-b-erase".to_string(),
                    },
                    "00000000000000000000000000000051",
                )
                .expect("queue erasure B")
            {
                QueueResult::Accepted { ticket, .. } => ticket,
                other => panic!("expected Accepted, got {other:?}"),
            };
            qm.close().expect("close queue maint B");
            ticket
        };

        let (mut child, mut reader) = spawn_ignored_helper(
            "_s55_child_ro_coherence",
            &[(ENV_DB_PATH, db_b.to_str().unwrap()), (ENV_MODE, "store_b"), (ENV_TICKET, &ticket)],
        );
        wait_for_line(&mut reader, "OPENED_B");
        send_line(&mut child, "CHECK_QUEUED");
        wait_for_line(&mut reader, "OK_QUEUED");

        let maint = writer.begin_erasure_maintenance(5_000).expect("begin_erasure_maintenance");
        let res = maint.complete_physical_erasure(&ticket).expect("complete_physical_erasure");
        assert!(
            matches!(res, CleanupResult::Complete { .. }),
            "expected immediate unblocked TRUNCATE before RO close, got {res:?}"
        );
        drop(maint);

        send_line(&mut child, "CHECK_COMPLETE");
        wait_for_line(&mut reader, "OK_COMPLETE");

        // Immediate unblocked writer TRUNCATE while long-lived RO handle stays idle-open!
        writer
            .write(&[node_write("b-post", "post-erasure row", "src-b-keep")])
            .expect("write post");
        let ckpt = writer.checkpoint_at_rest_for_test().expect("writer TRUNCATE while RO open");
        assert!(
            ckpt.iter().any(|(busy, _, _)| !busy),
            "expected unblocked writer TRUNCATE while long-lived RO handle stays idle-open: {ckpt:?}"
        );

        send_line(&mut child, "CLOSE");
        child.wait_success();
        Arc::try_unwrap(writer)
            .unwrap_or_else(|_| panic!("writer B still shared"))
            .close()
            .expect("close writer B");
    }
}

// ============================================================================
// P55-4: Fault-Injected backup/safe_export + ExplicitMaintenance GDPR + Pin Retry
// ============================================================================

#[test]
fn s55_p4_backup_and_safe_export_rollback_and_faults() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("fault-store.sqlite");
    let opened = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open fault store");
    let engine = opened.engine;
    engine.write(&[node_write("f-1", "fault test row", "src-f")]).expect("write");

    let out1 = dir.path().join("exp1.sqlite");
    assert_eq!(engine.safe_export(&out1, &out1).unwrap_err(), EngineError::Storage);
    assert_eq!(
        engine.safe_export(&out1, &dir.path().join("exp1.sqlite.part")).unwrap_err(),
        EngineError::Storage
    );
    assert_eq!(
        engine.safe_export(&out1, &dir.path().join("EXP1.SQLITE")).unwrap_err(),
        EngineError::Storage
    );

    let sentinel_bytes = b"DO_NOT_CLOBBER_SENTINEL_P554";
    let sentinel_sha = sha256_bytes_hex(sentinel_bytes);

    let pre_reg = dir.path().join("pre-regular.sqlite");
    fs::write(&pre_reg, sentinel_bytes).unwrap();
    assert_eq!(engine.backup(&pre_reg).unwrap_err(), EngineError::Storage);
    assert_eq!(sha256_file_if_exists(&pre_reg).as_deref(), Some(sentinel_sha.as_str()));

    let pre_zero = dir.path().join("pre-zero.sqlite");
    fs::write(&pre_zero, b"").unwrap();
    assert_eq!(
        engine.safe_export(&pre_zero, &dir.path().join("mf-zero.json")).unwrap_err(),
        EngineError::Storage
    );
    assert_eq!(fs::metadata(&pre_zero).unwrap().len(), 0);

    let out_with_part = dir.path().join("has-part.sqlite");
    let existing_part = sidecar(&out_with_part, ".part");
    fs::write(&existing_part, sentinel_bytes).unwrap();
    assert_eq!(engine.backup(&out_with_part).unwrap_err(), EngineError::Storage);
    assert_eq!(sha256_file_if_exists(&existing_part).as_deref(), Some(sentinel_sha.as_str()));

    let out_with_sha = dir.path().join("has-sha.sqlite");
    let existing_sha = sidecar(&out_with_sha, ".sha256");
    fs::write(&existing_sha, sentinel_bytes).unwrap();
    assert_eq!(engine.backup(&out_with_sha).unwrap_err(), EngineError::Storage);
    assert_eq!(sha256_file_if_exists(&existing_sha).as_deref(), Some(sentinel_sha.as_str()));
    assert!(!out_with_sha.exists());

    for target in [
        db.clone(),
        sidecar(&db, "-wal"),
        sidecar(&db, "-shm"),
        sidecar(&db, "-journal"),
        sidecar(&db, ".lock"),
        sidecar(&db, ".rlock"),
        dir.path().join("FAULT-STORE.SQLITE-JOURNAL"),
        dir.path().join("FAULT-STORE.SQLITE-WAL"),
    ] {
        assert_eq!(engine.backup(&target).unwrap_err(), EngineError::Storage);
        assert_eq!(
            engine.safe_export(&target, &dir.path().join("mf-col.json")).unwrap_err(),
            EngineError::Storage
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let sym_target = dir.path().join("sym-victim.bin");
        fs::write(&sym_target, sentinel_bytes).unwrap();
        let sym_out = dir.path().join("sym-out.sqlite");
        symlink(&sym_target, &sym_out).unwrap();
        assert_eq!(engine.backup(&sym_out).unwrap_err(), EngineError::Storage);
        assert_eq!(sha256_file_if_exists(&sym_target).as_deref(), Some(sentinel_sha.as_str()));

        if unsafe { libc::geteuid() } != 0 {
            let out_dir = dir.path().join("rw-out");
            let ro_mf_dir = dir.path().join("ro-mf");
            fs::create_dir(&out_dir).unwrap();
            fs::create_dir(&ro_mf_dir).unwrap();
            let _guard = RestoreDirMode { path: ro_mf_dir.clone(), mode: 0o755 };
            fs::set_permissions(&ro_mf_dir, fs::Permissions::from_mode(0o555)).unwrap();

            let rollback_out = out_dir.join("rolled-back.sqlite");
            let rollback_mf = ro_mf_dir.join("manifest.json");
            let err = engine
                .safe_export(&rollback_out, &rollback_mf)
                .expect_err("read-only manifest dir must fail and roll back target_out");
            assert_eq!(err, EngineError::Storage);
            assert!(
                !rollback_out.exists(),
                "failed manifest promotion must roll back target_out cleanly"
            );
            let leftover_parts: Vec<_> = fs::read_dir(&out_dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect();
            assert!(
                leftover_parts.is_empty(),
                "failed rollback left orphaned files in out_dir: {leftover_parts:?}"
            );
        }
    }

    engine.close().expect("close fault store");
}

#[test]
fn s55_p4_explicit_maintenance_gdpr_vector_fts5_canary_lifecycle() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("gdpr-vec-fts.sqlite");
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    };
    let engine = Arc::new(
        Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
            cfg,
        )
        .expect("open gdpr store")
        .engine,
    );

    let canary = "CANARY_GDPR_SECRET_TOKEN_SLICE55_9F3A7C1E";
    let survivors: Vec<(String, String)> = (0..6usize)
        .map(|i| (format!("surv-{i}"), format!("survivor stable payload index {i}")))
        .collect();

    let mut writes: Vec<PreparedWrite> = survivors
        .iter()
        .map(|(id, body)| {
            provenanced_node_write(
                id,
                "doc",
                &format!("rev-{id}"),
                &format!("sv-{id}"),
                "src-keep",
                body,
            )
        })
        .collect();
    writes.push(provenanced_node_write(
        "canary-node-1",
        "doc",
        "rev-canary-1",
        "sv-canary-1",
        "src-canary",
        &format!("highly sensitive {canary} body"),
    ));
    writes.push(provenanced_node_write(
        "canary-node-2",
        "doc",
        "rev-canary-2",
        "sv-canary-2",
        "src-canary",
        &format!("secondary linked {canary} body"),
    ));
    writes.push(edge_write(
        "canary-edge-1",
        "canary-node-1",
        "canary-node-2",
        &format!("edge evidence carrying {canary}"),
        "src-canary",
    ));
    engine.write(&writes).expect("seed canary + survivors");
    engine.drain(10_000).expect("drain vector+FTS5 projections");

    let ticket = {
        let mut qm = engine.begin_erasure_maintenance(5_000).expect("begin maint for queue");
        let ticket = match qm
            .queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src-canary".to_string() },
                "00000000000000000000000000000052",
            )
            .expect("queue erasure")
        {
            QueueResult::Accepted { ticket, .. } => ticket,
            other => panic!("expected Accepted, got {other:?}"),
        };
        qm.close().expect("close queue maint");
        ticket
    };
    let pre_backup = dir.path().join("pre-maint-backup.sqlite");
    engine.backup(&pre_backup).expect("pre-maint backup");
    assert!(
        file_contains_bytes(&pre_backup, canary.as_bytes()),
        "positive control failed: pre-maintenance backup while Queued must still contain canary"
    );

    let maint = engine.begin_erasure_maintenance(5_000).expect("begin_erasure_maintenance");
    let cleanup = maint.complete_physical_erasure(&ticket).expect("complete_physical_erasure");
    assert!(matches!(cleanup, CleanupResult::Complete { .. }), "expected Complete: {cleanup:?}");
    drop(maint);

    let post_backup = dir.path().join("post-maint-backup.sqlite");
    engine.backup(&post_backup).expect("post-maint backup");
    let post_export = dir.path().join("post-maint-export.sqlite");
    let post_manifest = sidecar(&post_export, ".manifest.json");
    engine.safe_export(&post_export, &post_manifest).expect("post-maint safe_export");

    for artifact in [&db, &sidecar(&db, "-wal"), &post_backup, &post_export] {
        assert!(
            !file_contains_bytes(artifact, canary.as_bytes()),
            "GDPR canary leaked in {}",
            artifact.display()
        );
    }

    let verified = verify_export_file(&post_export).expect("verify_export_file");
    assert_eq!(verified.integrity, "ok");

    let ro_exp = Engine::open_readonly(&post_export).expect("open_readonly exported").engine;
    for (id, body) in &survivors {
        let got = ro_exp
            .read_get(id, &ReadView::default())
            .expect("read survivor")
            .unwrap_or_else(|| panic!("missing survivor {id} in post-erasure export"));
        assert_eq!(sha256_bytes_hex(got.body.as_bytes()), sha256_bytes_hex(body.as_bytes()));
    }
    assert!(ro_exp.read_get("canary-node-1", &ReadView::default()).unwrap().is_none());
    ro_exp.close().expect("close exported ro");
    Arc::try_unwrap(engine)
        .unwrap_or_else(|_| panic!("gdpr engine still shared"))
        .close()
        .expect("close gdpr engine");
}

#[test]
#[ignore]
fn _s55_child_wal_pin() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("DB_PATH"));
    let conn = Connection::open_with_flags(
        &db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("pin open sqlite ro");
    conn.pragma_update(None, "query_only", "ON").unwrap();
    conn.execute_batch("BEGIN DEFERRED;").unwrap();
    let _c: i64 = conn.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    println!("PINNED");
    let _ = std::io::stdout().flush();

    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    assert_eq!(lines.next().unwrap().unwrap().trim(), "RELEASE");
    conn.execute_batch("COMMIT;").unwrap();
    println!("RELEASED");
    let _ = std::io::stdout().flush();

    assert_eq!(lines.next().unwrap().unwrap().trim(), "REATTACH");
    conn.execute_batch("BEGIN DEFERRED;").unwrap();
    let count_after: i64 =
        conn.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
    assert!(count_after >= 1, "reattached external reader must read live rows");
    conn.execute_batch("COMMIT;").unwrap();
    println!("REATTACHED");
    let _ = std::io::stdout().flush();
    drop(conn);
}

#[test]
fn s55_p4_external_litestream_explicit_pin_retry_reattach() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("litestream-pin.sqlite");
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    };
    let engine = Arc::new(
        Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
            cfg,
        )
        .expect("open litestream+explicit")
        .engine,
    );

    let canary = "LITESTREAM_PINNED_CANARY_SLICE55_8A4D2B01";
    engine
        .write(&[
            provenanced_node_write(
                "ls-keep",
                "doc",
                "rev-lsk",
                "sv-lsk",
                "src-ls-keep",
                "survivor text",
            ),
            provenanced_node_write(
                "ls-canary-1",
                "doc",
                "rev-lsc1",
                "sv-lsc1",
                "src-ls-canary",
                &format!("pinned {canary} node body"),
            ),
            edge_write(
                "ls-edge-1",
                "ls-keep",
                "ls-canary-1",
                &format!("pinned edge {canary}"),
                "src-ls-canary",
            ),
        ])
        .expect("seed litestream store");
    engine.drain(10_000).expect("drain litestream store");

    let wal_path = sidecar(&db, "-wal");
    let salt_before = read_wal_salt(&wal_path).expect("initial WAL salt");

    let (mut pin_child, mut pin_out) =
        spawn_ignored_helper("_s55_child_wal_pin", &[(ENV_DB_PATH, db.to_str().unwrap())]);
    wait_for_line(&mut pin_out, "PINNED");

    let ticket = {
        let mut qm = engine.begin_erasure_maintenance(5_000).expect("begin maint for ls queue");
        let ticket = match qm
            .queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src-ls-canary".to_string() },
                "00000000000000000000000000000053",
            )
            .expect("queue ls erasure")
        {
            QueueResult::Accepted { ticket, .. } => ticket,
            other => panic!("expected Accepted, got {other:?}"),
        };
        qm.close().expect("close ls queue maint");
        ticket
    };

    let maint = engine.begin_erasure_maintenance(5_000).expect("begin maintenance");
    let first = maint.complete_physical_erasure(&ticket).expect("first complete attempt");
    match first {
        CleanupResult::Incomplete { status } => {
            assert_eq!(
                status.blocker,
                Some(ErasureBlocker::WalCheckpoint),
                "expected WalCheckpoint blocker: {status:?}"
            );
        }
        other => panic!("expected Incomplete(WalCheckpoint) while WAL pinned, got {other:?}"),
    }
    assert!(
        file_contains_bytes(&wal_path, canary.as_bytes()),
        "positive pre-retry oracle: -wal must still contain canary while checkpoint blocked"
    );
    assert_eq!(
        read_wal_salt(&wal_path),
        Some(salt_before),
        "blocked TRUNCATE must preserve WAL salt"
    );

    send_line(&mut pin_child, "RELEASE");
    wait_for_line(&mut pin_out, "RELEASED");

    let second = maint.complete_physical_erasure(&ticket).expect("retry complete");
    assert!(matches!(second, CleanupResult::Complete { .. }), "retry must complete: {second:?}");
    drop(maint);

    let post_bk = dir.path().join("ls-post-backup.sqlite");
    engine.backup(&post_bk).expect("post-erasure backup");
    let post_exp = dir.path().join("ls-post-export.sqlite");
    let post_mf = sidecar(&post_exp, ".manifest.json");
    engine.safe_export(&post_exp, &post_mf).expect("post-erasure safe_export");

    for artifact in [&db, &wal_path, &post_bk, &post_exp] {
        assert!(
            !file_contains_bytes(artifact, canary.as_bytes()),
            "canary leaked after retry TRUNCATE in {}",
            artifact.display()
        );
    }

    send_line(&mut pin_child, "REATTACH");
    wait_for_line(&mut pin_out, "REATTACHED");
    pin_child.wait_success();

    engine
        .write(&[node_write("ls-after", "post truncate commit", "src-ls-keep")])
        .expect("post-erasure write");
    let salt_after = read_wal_salt(&wal_path).expect("post-erasure WAL salt");
    assert_ne!(salt_after, salt_before, "post-TRUNCATE commit must mint fresh WAL salt");

    let st = engine.status().expect("engine.status()");
    assert!(st.wal_exists, "status must report wal_exists=true");
    assert!(st.wal_bytes > 0, "status must report wal_bytes > 0");
    assert_eq!(st.wal_growth_warning, st.wal_bytes >= DEFAULT_WAL_WARNING_THRESHOLD_BYTES);
    assert_eq!(st.wal_replication_mode, WalReplicationMode::ExternalLitestream);

    Arc::try_unwrap(engine)
        .unwrap_or_else(|_| panic!("litestream engine still shared"))
        .close()
        .expect("close litestream engine");
}

// ============================================================================
// P55-5: Coordinated WAL Checkpointing Under Pinned Readers & Leak Caps
// ============================================================================

#[cfg(target_os = "linux")]
fn count_proc_dir(dir: &str) -> usize {
    fs::read_dir(dir).map(|rd| rd.count()).unwrap_or(0)
}

#[test]
#[ignore]
fn _s55_child_ro_hammer() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("DB_PATH"));
    let stop = Arc::new(AtomicBool::new(false));
    let stop_reader = Arc::clone(&stop);
    thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        stop_reader.store(true, Ordering::Release);
    });
    println!("HAMMER_READY");
    let _ = std::io::stdout().flush();

    let mut iterations = 0usize;
    while !stop.load(Ordering::Acquire) {
        let ro = Engine::open_readonly(&db).expect("ro hammer open").engine;
        let _ = ro.search("hammer").expect("ro hammer search");
        let _ = ro.read_visibility_state().expect("ro hammer vis");
        thread::sleep(Duration::from_millis(8));
        ro.close().expect("ro hammer close");
        iterations += 1;
    }
    assert!(iterations >= 1, "ro hammer must complete at least 1 cycle");
}

#[test]
fn s55_p5_coordinated_wal_under_pinned_readers_and_leak_caps() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("wal-hammer.sqlite");
    let script = dir.path().join("s55_extract.py");
    write_extract_harness_script(&script);
    let python = resolve_python_cmd();

    #[cfg(target_os = "linux")]
    let (fd_before, task_before) =
        (count_proc_dir("/proc/self/fd"), count_proc_dir("/proc/self/task"));

    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Engine::open_with_test_choice_and_config_for_test(
        &db,
        TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
        cfg,
    )
    .expect("open wal hammer")
    .engine;
    engine.set_wal_attribution_enabled_for_test(true);

    engine
        .write(&[
            node_write("p5-seed", "hammer seed row", "src-p5-keep"),
            node_write("p5-erase-target", "hammer erase row", "src-p5-erase"),
        ])
        .expect("seed hammer");
    engine.drain(5_000).expect("initial drain");

    let (mut c1, mut r1) =
        spawn_ignored_helper("_s55_child_ro_hammer", &[(ENV_DB_PATH, db.to_str().unwrap())]);
    let (mut c2, mut r2) =
        spawn_ignored_helper("_s55_child_ro_hammer", &[(ENV_DB_PATH, db.to_str().unwrap())]);
    wait_for_line(&mut r1, "HAMMER_READY");
    wait_for_line(&mut r2, "HAMMER_READY");

    let mut expected_ids = vec!["p5-seed".to_string()];
    let script_str = script.to_str().expect("utf8 script");
    for wave in 0..4usize {
        let batch: Vec<PreparedWrite> = (0..15usize)
            .map(|i| {
                let id = format!("p5-w{wave}-{i}");
                expected_ids.push(id.clone());
                node_write(&id, &format!("hammer payload wave {wave} row {i}"), "src-p5-keep")
            })
            .collect();
        engine.write(&batch).expect("hammer write");
        engine.drain(5_000).expect("hammer drain");

        let docs = vec![ExtractDocument {
            source_doc_id: format!("p5-ext-{wave}"),
            body: format!("hammer extracted content wave {wave}"),
        }];
        let extractor_cmd = [python.as_str(), "-u", script_str];
        engine.ingest_with_extractor(&extractor_cmd, &docs).expect("hammer ingest_with_extractor");
    }

    let stats_a = engine.coordinated_wal_checkpoint_stats_for_test();
    assert!(
        stats_a.post_drain_passive_runs > 0,
        "Phase A must execute post-drain PASSIVE checkpoints: {stats_a:?}"
    );
    assert!(
        engine.wal_attribution_checkpoint_records_for_test().is_empty(),
        "Phase A non-vacuous oracle: coordinated checkpoints must not pollute wal_attribution"
    );

    // Phase B: Autonomous erase_source (positive control >= 1) + post-TRUNCATE self-heal.
    engine.erase_source("src-p5-erase").expect("autonomous erase_source");
    assert!(
        !engine.wal_attribution_checkpoint_records_for_test().is_empty(),
        "Phase B positive control: autonomous erase_source must record >= 1 wal_attribution entry"
    );
    let post_id = "p5-post-truncate".to_string();
    expected_ids.push(post_id.clone());
    engine
        .write(&[node_write(&post_id, "post truncate self-heal row", "src-p5-keep")])
        .expect("post-truncate write");
    engine.drain(5_000).expect("post-truncate drain");

    send_line(&mut c1, "STOP");
    send_line(&mut c2, "STOP");
    c1.wait_success();
    c2.wait_success();

    engine.drain(5_000).expect("final drain");
    let wal_len = fs::metadata(sidecar(&db, "-wal")).map(|m| m.len()).unwrap_or(0);
    assert!(wal_len < 64 * 1024 * 1024, "WAL exceeded 64 MiB bound: {wal_len}");

    let imm_copy = dir.path().join("p5-immutable-copy.sqlite");
    let imm_conn = open_main_copy_immutable(&db, &imm_copy);
    for id in &expected_ids {
        let present: i64 = imm_conn
            .query_row(
                "SELECT COUNT(*) FROM canonical_nodes WHERE logical_id = ?1 AND state = 'active'",
                [id],
                |r| r.get(0),
            )
            .expect("query immutable main copy");
        assert_eq!(present, 1, "missing committed survivor {id} in main.sqlite after final drain");
    }
    drop(imm_conn);

    engine.close().expect("close wal hammer");

    let lock_f = OpenOptions::new().read(true).write(true).open(sidecar(&db, ".lock")).unwrap();
    lock_f.try_lock().expect(".lock must be cleanly unlocked after close");
    drop(lock_f);
    let rlock_path = sidecar(&db, ".rlock");
    assert_eq!(fs::metadata(&rlock_path).unwrap().len(), 0, ".rlock must stay 0 bytes");
    let rlock_f = OpenOptions::new().read(true).write(true).open(&rlock_path).unwrap();
    rlock_f.try_lock().expect(".rlock must be cleanly unlocked after close");
    drop(rlock_f);
    assert!(!sidecar(&db, "-shm").exists(), "-shm must be unlinked on clean close");
    assert!(!sidecar(&db, "-wal").exists(), "-wal must be unlinked on clean close");

    #[cfg(target_os = "linux")]
    {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fd_after = count_proc_dir("/proc/self/fd");
        let mut task_after = count_proc_dir("/proc/self/task");
        while Instant::now() < deadline
            && (fd_after > fd_before + 4 || task_after > task_before + 2)
        {
            thread::sleep(Duration::from_millis(25));
            fd_after = count_proc_dir("/proc/self/fd");
            task_after = count_proc_dir("/proc/self/task");
        }
        assert!(
            fd_after <= fd_before + 4,
            "FD leak detected: before={fd_before}, after={fd_after}"
        );
        assert!(
            task_after <= task_before + 2,
            "thread leak detected: before={task_before}, after={task_after}"
        );
    }
}

// ============================================================================
// P55-7: Immediate Consumer Regressions (MTP-R4.1/.2, MTP-E1/.2/.4, MTP-R6.1)
// ============================================================================

#[test]
fn s55_p7_mtp_r4_concurrent_off_gate_reader_stability_and_freeze_page1_race() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("mtp-r4.sqlite");
    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Arc::new(
        Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
            cfg,
        )
        .expect("open mtp-r4")
        .engine,
    );

    let seed: Vec<PreparedWrite> = (0..12usize)
        .map(|i| {
            provenanced_node_write(
                &format!("r4-doc-{i}"),
                "Doc",
                &format!("rev-r4-{i}"),
                &format!("sv-r4-{i}"),
                "src-r4-doc",
                &format!("stellar orbital resonance document {i}"),
            )
        })
        .collect();
    engine.write(&seed).expect("seed r4");
    engine.drain(10_000).expect("drain r4");

    let barrier = Arc::new(Barrier::new(9));
    let stop = Arc::new(AtomicBool::new(false));
    let drift_errors = Arc::new(AtomicUsize::new(0));
    let cycles = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for reader_id in 0..8usize {
        let eng = Arc::clone(&engine);
        let b = Arc::clone(&barrier);
        let st = Arc::clone(&stop);
        let drifts = Arc::clone(&drift_errors);
        let cyc = Arc::clone(&cycles);
        handles.push(thread::spawn(move || {
            b.wait();
            let ctx = doc_context();
            while !st.load(Ordering::Relaxed) || cyc.load(Ordering::Relaxed) < 40 {
                let frozen = match eng.freeze_read_context(&ctx) {
                    Ok(f) => f,
                    Err(_) => {
                        drifts.fetch_add(1, Ordering::SeqCst);
                        continue;
                    }
                };
                let mut req = EvidenceSearchRequestV1::new("stellar".to_string(), frozen.clone());
                req.limit = 5;
                match eng.search_with_evidence(&req) {
                    Ok(resp) => {
                        let refs: Vec<EvidenceRefV1> =
                            resp.evidence.iter().take(3).map(|e| e.evidence_ref.clone()).collect();
                        if !refs.is_empty() {
                            let resolve_req = EvidenceResolveManyRequestV1 {
                                schema_version: 1,
                                evidence_refs: refs,
                                context: frozen.clone(),
                            };
                            match eng.resolve_evidence_many(&resolve_req) {
                                Ok(items) => {
                                    assert!(
                                        items.iter().all(|i| matches!(
                                            i,
                                            EvidenceResolveManyItemV1::Resolved(_)
                                        )),
                                        "reader {reader_id} unexpected refused evidence: {items:?}"
                                    );
                                }
                                Err(_) => {
                                    drifts.fetch_add(1, Ordering::SeqCst);
                                }
                            }
                        }
                    }
                    Err(_) => {
                        drifts.fetch_add(1, Ordering::SeqCst);
                    }
                }
                if eng
                    .read_canonical_page(
                        "Doc",
                        &frozen,
                        &PageRequestV1 { schema_version: 1, limit: 5, cursor: None },
                    )
                    .is_err()
                {
                    drifts.fetch_add(1, Ordering::SeqCst);
                }
                cyc.fetch_add(1, Ordering::Relaxed);
                if reader_id % 2 == 0 {
                    thread::yield_now();
                }
            }
        }));
    }

    barrier.wait();
    for step in 0..30usize {
        if step % 2 == 0 {
            let op_batch = ActuationBatchV1::new(
                format!("r4-op-{step}"),
                vec![ActuationOperationV1::PutLatestState(LatestStateActuationV1 {
                    collection: "app_plane".to_string(),
                    record_key: format!("turn-{step}"),
                    payload_json: format!(r#"{{"turn":{step}}}"#),
                })],
            )
            .unwrap();
            engine.actuate(op_batch).expect("actuate LatestState");
        } else {
            engine
                .write(&[typed_node_write(
                    &format!("r4-turn-{step}"),
                    "AppTurn",
                    &format!("unrelated app turn {step}"),
                    "src-r4-app",
                )])
                .expect("write disjoint AppTurn");
        }
        thread::sleep(Duration::from_millis(2));
    }
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().expect("r4 reader joined");
    }
    assert_eq!(
        drift_errors.load(Ordering::SeqCst),
        0,
        "MTP-R4.1: expected 0 spurious StateDrifted errors under unrelated op_store/disjoint writes"
    );

    // MTP-R4.2: freeze_read_context -> page 1 read_canonical_page under additive vs destructive write.
    let ctx = doc_context();
    let frozen_additive = engine.freeze_read_context(&ctx).unwrap();
    engine
        .write(&[typed_node_write("r4-app-add", "AppTurn", "additive disjoint", "src-r4-app")])
        .expect("disjoint additive write");
    let page1 = engine
        .read_canonical_page(
            "Doc",
            &frozen_additive,
            &PageRequestV1 { schema_version: 1, limit: 5, cursor: None },
        )
        .expect("MTP-R4.2 additive write must not drift page 1");
    assert!(!page1.items.is_empty());

    let frozen_destructive = engine.freeze_read_context(&ctx).unwrap();
    engine
        .transition("r4-doc-0", LifecycleState::Deleted, Some("destructive race".to_string()))
        .expect("destructive delete on Doc");
    let err = engine
        .read_canonical_page(
            "Doc",
            &frozen_destructive,
            &PageRequestV1 { schema_version: 1, limit: 5, cursor: None },
        )
        .expect_err("MTP-R4.2 destructive delete on Doc must return StateDrifted");
    assert!(
        matches!(
            err,
            EngineError::FrozenRead(ref e) if e.reason == FrozenReadErrorReason::StateDrifted
        ),
        "expected StateDrifted, got {err:?}"
    );

    Arc::try_unwrap(engine).unwrap_or_else(|_| panic!("engine still shared")).close().unwrap();
}

#[test]
fn s55_p7_mtp_e1_e2_e4_actuate_correct_forget_purge_and_erasure_retry() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("mtp-e124.sqlite");
    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open mtp-e124")
        .engine;

    // MTP-E1 (F27-01): remember -> correct -> forget via actuate + erase_source.
    let remember = ActuationBatchV1::new(
        "e1-remember".to_string(),
        vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            logical_id: Some("e1-mem".to_string()),
            kind: "memory".to_string(),
            body: "initial remembered fact E1_FORGET_TOKEN".to_string(),
            source_id: SourceId::new("src-e1").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-e1-1").unwrap(),
                SourceVersionId::new("sv-e1-1").unwrap(),
            ),
            properties: None,
        })],
    )
    .unwrap();
    assert_eq!(engine.actuate(remember).unwrap().outcome, ActuationOutcomeV1::Committed);

    let correct = ActuationBatchV1::new(
        "e1-correct".to_string(),
        vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            logical_id: Some("e1-mem".to_string()),
            kind: "memory".to_string(),
            body: "corrected fact E1_FORGET_TOKEN".to_string(),
            source_id: SourceId::new("src-e1").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-e1-2").unwrap(),
                SourceVersionId::new("sv-e1-2").unwrap(),
            ),
            properties: None,
        })],
    )
    .unwrap();
    assert_eq!(engine.actuate(correct).unwrap().outcome, ActuationOutcomeV1::Committed);
    assert_eq!(
        engine.read_get("e1-mem", &ReadView::default()).unwrap().unwrap().body,
        "corrected fact E1_FORGET_TOKEN"
    );

    engine.erase_source("src-e1").expect("MTP-E1 forget erase_source");
    assert!(engine.read_get("e1-mem", &ReadView::default()).unwrap().is_none());
    assert!(!file_contains_bytes(&db, b"E1_FORGET_TOKEN"));

    // MTP-E2 (fathomdb#268): actuate -> transition(Deleted) + purge -> re-actuate same logical_id/source_id.
    let e2_first = ActuationBatchV1::new(
        "e2-first".to_string(),
        vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            logical_id: Some("e2-recycle".to_string()),
            kind: "memory".to_string(),
            body: "first incarnation before purge".to_string(),
            source_id: SourceId::new("src-e2").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-e2-1").unwrap(),
                SourceVersionId::new("sv-e2-1").unwrap(),
            ),
            properties: None,
        })],
    )
    .unwrap();
    assert_eq!(engine.actuate(e2_first).unwrap().outcome, ActuationOutcomeV1::Committed);
    engine
        .transition("e2-recycle", LifecycleState::Deleted, Some("prepare purge".to_string()))
        .expect("MTP-E2 transition Deleted");
    engine.purge("e2-recycle").expect("MTP-E2 purge");
    assert!(engine.read_get("e2-recycle", &ReadView::default()).unwrap().is_none());

    let e2_second = ActuationBatchV1::new(
        "e2-second".to_string(),
        vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            logical_id: Some("e2-recycle".to_string()),
            kind: "memory".to_string(),
            body: "second incarnation after purge".to_string(),
            source_id: SourceId::new("src-e2").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-e2-2").unwrap(),
                SourceVersionId::new("sv-e2-2").unwrap(),
            ),
            properties: None,
        })],
    )
    .unwrap();
    assert_eq!(engine.actuate(e2_second).unwrap().outcome, ActuationOutcomeV1::Committed);
    assert_eq!(
        engine.read_get("e2-recycle", &ReadView::default()).unwrap().unwrap().body,
        "second incarnation after purge"
    );

    // MTP-E4: wal_checkpoint-blocked erase_source -> retry returns completed_pending_erasure == true
    // and never sticky-bricks subsequent writes.
    engine
        .write(&[node_write("e4-target", "e4 blocked erasure token", "src-e4")])
        .expect("seed e4");
    let (pin_child, mut pin_out) =
        spawn_ignored_helper("_s55_child_wal_pin", &[(ENV_DB_PATH, db.to_str().unwrap())]);
    wait_for_line(&mut pin_out, "PINNED");

    let blocked = engine
        .erase_source("src-e4")
        .expect_err("MTP-E4 pinned WAL must produce ErasureIncomplete");
    assert!(
        matches!(blocked, EngineError::ErasureIncomplete { .. }),
        "expected ErasureIncomplete, got {blocked:?}"
    );

    // Release the WAL pin inside `erasure_before_primary_lock_hook` (after
    // `erase_source` holds `physical_service_gate`) so background
    // `PhysicalMaintenance` cannot race ahead and occupy or finalize the
    // pending debt before this foreground retry runs.
    let pin_slot = Arc::new(std::sync::Mutex::new(Some((pin_child, pin_out))));
    let hook_slot = Arc::clone(&pin_slot);
    engine.arm_erasure_before_primary_lock_hook_for_test(Box::new(move || {
        if let Some((mut pin_child, mut pin_out)) = hook_slot.lock().unwrap().take() {
            send_line(&mut pin_child, "RELEASE");
            wait_for_line(&mut pin_out, "RELEASED");
            send_line(&mut pin_child, "REATTACH");
            wait_for_line(&mut pin_out, "REATTACHED");
            pin_child.wait_success();
        }
    }));

    let deadline = Instant::now() + Duration::from_secs(5);
    let report = loop {
        match engine.erase_source("src-e4") {
            Ok(report) => break report,
            Err(EngineError::ErasureIncomplete { ref stage, .. })
                if stage == "physical_admission" && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => panic!("MTP-E4 retry must complete: {err:?}"),
        }
    };
    assert!(pin_slot.lock().unwrap().is_none(), "MTP-E4 hook must have released the WAL pin child");
    assert!(
        report.completed_pending_erasure,
        "MTP-E4 retry must report completed_pending_erasure == true: {report:?}"
    );

    engine
        .write(&[node_write("e4-post", "post recovery healthy write", "src-e4-post")])
        .expect("MTP-E4 post-retry write must succeed");
    assert_eq!(
        engine.read_get("e4-post", &ReadView::default()).unwrap().unwrap().body,
        "post recovery healthy write"
    );

    engine.close().expect("close mtp-e124");
}

#[test]
fn s55_p7_mtp_r6_closed_degradation_and_soft_fallback_vocabulary() {
    let allowed_arms: BTreeSet<&str> =
        ["vector", "text", "text_edge", "graph_arm"].into_iter().collect();
    let allowed_reasons: BTreeSet<&str> =
        ["embedder_absent", "embedder_timeout", "embedder_overloaded"].into_iter().collect();

    let arm_wire = |arm: SoftFallbackBranch| -> &'static str {
        match arm {
            SoftFallbackBranch::Vector => "vector",
            SoftFallbackBranch::Text => "text",
            SoftFallbackBranch::TextEdge => "text_edge",
            SoftFallbackBranch::GraphArm => "graph_arm",
        }
    };

    for arm in [
        SoftFallbackBranch::Vector,
        SoftFallbackBranch::Text,
        SoftFallbackBranch::TextEdge,
        SoftFallbackBranch::GraphArm,
    ] {
        assert!(allowed_arms.contains(arm_wire(arm)));
    }
    for reason in [
        DegradationReason::EmbedderAbsent,
        DegradationReason::EmbedderTimeout,
        DegradationReason::EmbedderOverloaded,
    ] {
        assert!(allowed_reasons.contains(reason.as_str()));
    }

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("mtp-r6.sqlite");
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    };
    let writer = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg.clone())
        .expect("open ExternalLitestream no-embedder")
        .engine;
    writer
        .write(&[node_write("r6-1", "quantum degradation vocabulary sentinel", "src-r6")])
        .expect("write r6");

    let writer_res = writer.search("quantum").expect("writer hybrid search");
    assert!(
        writer_res.degradations.contains(&ArmDegradation::new(
            SoftFallbackBranch::Vector,
            DegradationReason::EmbedderAbsent
        )),
        "expected non-vacuous Vector/EmbedderAbsent degradation on writer, got {:?}",
        writer_res.degradations
    );
    for d in &writer_res.degradations {
        assert!(allowed_arms.contains(arm_wire(d.arm)), "unexpected arm: {d:?}");
        assert!(allowed_reasons.contains(d.reason.as_str()), "unexpected reason: {d:?}");
    }

    let ro = Engine::open_readonly_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("open_readonly ExternalLitestream")
        .engine;
    let ro_res = ro.search("quantum").expect("ro hybrid search");
    assert!(
        ro_res.degradations.contains(&ArmDegradation::new(
            SoftFallbackBranch::Vector,
            DegradationReason::EmbedderAbsent
        )),
        "expected non-vacuous Vector/EmbedderAbsent degradation on open_readonly, got {:?}",
        ro_res.degradations
    );
    for d in &ro_res.degradations {
        assert!(allowed_arms.contains(arm_wire(d.arm)), "unexpected arm: {d:?}");
        assert!(allowed_reasons.contains(d.reason.as_str()), "unexpected reason: {d:?}");
    }
    ro.close().expect("close ro");
    writer.close().expect("close writer");
}

/// Carbon FIX-1 `P1-1`: Concurrent writer `configure_projections` (flipping vector
/// & filterable declarations + advancing projection generation) vs concurrent
/// `Engine::open_readonly`, `read_embedding_readiness`, and `read_projections`
/// must never tear snapshots or raise false `E_CORRUPT_PROJECTION_GENERATION`.
#[test]
fn s55_fix1_p1_1_concurrent_configure_projections_vs_ro_open_readiness_and_projections() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(dir.path().join("fix1-p1-1-proj-race.sqlite"));
    let cfg = EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() };
    let writer = Engine::open_with_test_choice_and_config_for_test(
        db.as_ref(),
        TestEmbedderChoice::Caller(Arc::new(DeterministicEmbedder)),
        cfg,
    )
    .expect("open writer")
    .engine;
    writer
        .write(&[
            node_write("p1-1-a", r#"{"tag":"alpha","title":"first doc"}"#, "src-p1-1"),
            node_write("p1-1-b", r#"{"tag":"beta","title":"second doc"}"#, "src-p1-1"),
        ])
        .expect("seed rows");
    writer.drain(10_000).expect("initial drain");

    let stop = Arc::new(AtomicBool::new(false));
    let start = Arc::new(Barrier::new(5));
    let opens_ok = Arc::new(AtomicUsize::new(0));
    let reads_ok = Arc::new(AtomicUsize::new(0));

    // 3 threads hammering fresh `Engine::open_readonly` + `read_embedding_readiness` + `read_projections`.
    let mut handles = Vec::new();
    for _ in 0..3 {
        let db = Arc::clone(&db);
        let stop = Arc::clone(&stop);
        let start = Arc::clone(&start);
        let opens_ok = Arc::clone(&opens_ok);
        let reads_ok = Arc::clone(&reads_ok);
        handles.push(thread::spawn(move || {
            start.wait();
            while !stop.load(Ordering::Acquire) {
                let ro = Engine::open_readonly(db.as_ref())
                    .unwrap_or_else(|err| {
                        panic!(
                            "open_readonly failed under concurrent configure_projections: {err:?}"
                        )
                    })
                    .engine;
                opens_ok.fetch_add(1, Ordering::Relaxed);
                let _ =
                    ro.read_embedding_readiness().expect("read_embedding_readiness must not tear");
                let _ = ro.read_projections().expect("read_projections must not tear");
                reads_ok.fetch_add(1, Ordering::Relaxed);
                ro.close().expect("close ro");
            }
        }));
    }

    // 1 long-lived `open_readonly` handle hammering `read_embedding_readiness` + `read_projections`.
    {
        let db = Arc::clone(&db);
        let stop = Arc::clone(&stop);
        let start = Arc::clone(&start);
        let reads_ok = Arc::clone(&reads_ok);
        handles.push(thread::spawn(move || {
            let ro = Engine::open_readonly(db.as_ref()).expect("long-lived ro").engine;
            start.wait();
            while !stop.load(Ordering::Acquire) {
                let _ = ro
                    .read_embedding_readiness()
                    .expect("long-lived read_embedding_readiness must not tear");
                let _ = ro.read_projections().expect("long-lived read_projections must not tear");
                reads_ok.fetch_add(1, Ordering::Relaxed);
            }
            ro.close().expect("close long-lived ro");
        }));
    }

    start.wait();
    for step in 0..24usize {
        let field = format!("dyn_field_{}", step % 3);
        if step % 2 == 0 {
            let spec = ProjectionSpec {
                name: field,
                roles: BTreeSet::from([ProjectionRole::Filterable, ProjectionRole::Searchable]),
                fts: None,
                vector: Some(ProjectionVector {
                    embedder: None,
                    kinds: None,
                    dense_readiness: None,
                }),
                source: None,
                entity_class: PropertyEntityClass::Node,
            };
            writer.configure_projections(&[spec], &[]).expect("configure add projection");
        } else {
            writer
                .configure_projections(&[], &[ProjectionTarget::node(field)])
                .expect("configure drop projection");
        }
        writer
            .write(&[node_write(
                &format!("p1-1-step-{step}"),
                &format!(r#"{{"tag":"t{step}","dyn_field_0":"v{step}"}}"#),
                "src-p1-1",
            )])
            .expect("concurrent write");
    }
    stop.store(true, Ordering::Release);
    for h in handles {
        h.join().expect("reader thread must not panic");
    }
    assert!(opens_ok.load(Ordering::Relaxed) >= 5, "expected >= 5 concurrent open_readonly runs");
    assert!(reads_ok.load(Ordering::Relaxed) >= 20, "expected >= 20 concurrent metadata reads");
    writer.close().expect("close writer");
}
