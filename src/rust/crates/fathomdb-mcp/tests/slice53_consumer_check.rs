//! Slice 53 Part B — Real downstream consumer check for `fathomdb-mcp` over live stdio JSON-RPC.
//!
//! Exercises the compiled `fathomdb-mcp` binary (`FATHOMDB_S53_MCP_BIN` if provided,
//! else `CARGO_BIN_EXE_fathomdb-mcp`) against real SQLite stores with zero mocks:
//! 1. `orient` consuming `read.catalog()` (`kinds`, `counts`, exactness flags,
//!    `not_in_this_release: ["verdict"]`).
//! 2. `expand` consuming `1F` pagination (`complete: false`, `truncation_reason: "result_limit"`,
//!    opaque `g<epoch>-<16hex>` cursor, disjoint union to `complete: true`, zero `fdbgc1.` bytes).
//! 3. `search` executing bounded `F3` `property_predicates` (Slice 64, `seq-457`)
//!    with positive + adversarial validation, plus `orient(include_schema=true)`.
//! 4. Write-enabled (`allow_writes: true`) `actuate` triggering real `WriteValidationError`
//!    static zero-echo envelope (`validation.{field, reason}`, `category`, `is_retryable`)
//!    with zero bytes of injected caller sentinel.
//! 5. Read-only (`open_readonly`) + scoped D01 nondisclosure (`orient` + `expand`).
//! 6. Live CPU-paced BGE hybrid `search` (under `default-embedder`) returning semantic hit
//!    with empty `degradations`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{assert_json_rpc_only, initialize_params, wait_with_timeout, Fixture};
use fathomdb_sdk::{
    Engine, InitialState, OpenOptions, PreparedWrite, ProjectionRole, ProjectionSpec,
    PropertyEntityClass, PropertyValue, ScopePolicy, SourceId,
};
use serde_json::{json, Value};

struct StdioBin {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    stdout_lines: Arc<Mutex<Vec<String>>>,
    stderr: Arc<Mutex<String>>,
    next_id: u64,
}

impl StdioBin {
    fn start(config: &Path, extra_envs: &[(&str, &str)]) -> Self {
        let bin = std::env::var("FATHOMDB_S53_MCP_BIN")
            .ok()
            .filter(|p| Path::new(p).is_file())
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_fathomdb-mcp").to_string());
        let mut cmd = Command::new(bin);
        cmd.arg("--config")
            .arg(config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra_envs {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn fathomdb-mcp binary");
        let stdout = child.stdout.take().unwrap();
        let stderr_pipe = child.stderr.take().unwrap();
        let stdin = child.stdin.take();
        let (sender, lines) = mpsc::channel();
        let stdout_lines = Arc::new(Mutex::new(Vec::new()));
        let recorded = stdout_lines.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                recorded.lock().unwrap().push(line.clone());
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let sink = stderr.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr_pipe).lines() {
                let Ok(line) = line else { break };
                let mut guard = sink.lock().unwrap();
                guard.push_str(&line);
                guard.push('\n');
            }
        });
        Self { child, stdin, lines, stdout_lines, stderr, next_id: 1 }
    }

    fn send_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
    }

    fn request_raw(&mut self, method: &str, params: Value) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let line =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        self.send_line(&line);
        loop {
            match self.lines.recv_timeout(Duration::from_secs(90)) {
                Ok(line) => {
                    let message: Value = serde_json::from_str(&line)
                        .unwrap_or_else(|_| panic!("stdout line is not JSON: {line}"));
                    if message["id"] == json!(id) {
                        return line;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    panic!("timeout waiting for {method}; stderr: {}", self.stderr.lock().unwrap())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("server exited during {method}; stderr: {}", self.stderr.lock().unwrap())
                }
            }
        }
    }

    fn initialize(&mut self) {
        let _ = self.request_raw("initialize", initialize_params());
        let notif = json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
            .to_string();
        self.send_line(&notif);
    }

    fn call_raw(&mut self, tool: &str, args: Value) -> (String, Value) {
        let token = format!("s53-p{}", self.next_id);
        let raw = self.request_raw(
            "tools/call",
            json!({"name": tool, "arguments": args, "_meta": {"progressToken": token}}),
        );
        let parsed: Value = serde_json::from_str(&raw).expect("JSON-RPC response");
        let result = parsed
            .get("result")
            .cloned()
            .unwrap_or_else(|| panic!("JSON-RPC protocol error for {tool}: {parsed}"));
        (raw, result)
    }

    fn finish(mut self) -> (std::process::ExitStatus, Vec<String>, String) {
        drop(self.stdin.take());
        let status = wait_with_timeout(&mut self.child, Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(100));
        let lines = self.stdout_lines.lock().unwrap().clone();
        let stderr = self.stderr.lock().unwrap().clone();
        (status, lines, stderr)
    }
}

impl Drop for StdioBin {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn seed_hub_store(path: &Path, scope: &str, neighbor_count: usize) {
    let engine =
        Engine::open(path, OpenOptions::default().with_scope_policy(ScopePolicy::single(scope)))
            .expect("open hub store");
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "tier".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "rank".to_string(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure filterable projections");
    let src = SourceId::new("slice53:mcp").expect("source id");
    let mut writes = Vec::with_capacity(neighbor_count * 2 + 1);
    writes.push(PreparedWrite::Node {
        kind: "hub".to_string(),
        body: "slice 53 MCP hub seed".to_string(),
        source_id: src.clone(),
        logical_id: Some("hub-root".to_string()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(BTreeMap::from([(
            "tier".to_string(),
            PropertyValue::String("gold".to_string()),
        )])),
    });
    for i in 0..neighbor_count {
        let id = format!("leaf-{i:03}");
        writes.push(PreparedWrite::Node {
            kind: "doc".to_string(),
            body: format!("slice 53 MCP leaf {i} discussing deterministic graph pagination"),
            source_id: src.clone(),
            logical_id: Some(id.clone()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(BTreeMap::from([("rank".to_string(), PropertyValue::Int(i as i64))])),
        });
        writes.push(PreparedWrite::Edge {
            kind: "references".to_string(),
            from: "hub-root".to_string(),
            to: id,
            source_id: src.clone(),
            logical_id: Some(format!("edge-{i:03}")),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: Some(0.95),
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        });
    }
    engine.write(&writes).expect("seed hub writes");
    engine.close().expect("close hub store");
}

#[test]
fn s53_mcp_stdio_orient_expand_search_actuate_and_scoped_readonly() {
    let _env_lock = MCP_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fixture = Fixture::new();
    let rw_path = fixture.path("rw.sqlite");
    seed_hub_store(&rw_path, "alpha", 55);

    // Multi-scope store for read-only D01 nondisclosure check.
    let ro_path = fixture.path("scoped_ro.sqlite");
    {
        let a = Engine::open(
            &ro_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant_a")),
        )
        .expect("open tenant_a");
        let src = SourceId::new("slice53:scope-a").expect("src");
        a.write(&[
            PreparedWrite::Node {
                kind: "alpha_kind".to_string(),
                body: "visible alpha hub".to_string(),
                source_id: src.clone(),
                logical_id: Some("alpha-hub".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "alpha_kind".to_string(),
                body: "visible alpha neighbor".to_string(),
                source_id: src.clone(),
                logical_id: Some("alpha-leaf".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "alpha_rel".to_string(),
                from: "alpha-hub".to_string(),
                to: "alpha-leaf".to_string(),
                source_id: src,
                logical_id: Some("alpha-edge".to_string()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write tenant_a");
        a.close().expect("close tenant_a");

        let b = Engine::open(
            &ro_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant_b")),
        )
        .expect("open tenant_b");
        let src_b = SourceId::new("slice53:scope-b").expect("src");
        b.write(&[
            PreparedWrite::Node {
                kind: "secret_beta_kind".to_string(),
                body: "SECRET_TENANT_B_PAYLOAD".to_string(),
                source_id: src_b.clone(),
                logical_id: Some("beta-hub".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "secret_beta_kind".to_string(),
                body: "SECRET_TENANT_B_LEAF".to_string(),
                source_id: src_b.clone(),
                logical_id: Some("beta-leaf".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "secret_beta_edge".to_string(),
                from: "beta-hub".to_string(),
                to: "beta-leaf".to_string(),
                source_id: src_b,
                logical_id: Some("beta-edge".to_string()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write tenant_b");
        b.close().expect("close tenant_b");
    }

    let cfg = fixture.config_file(json!({
        "stores": {
            "rw": {"path": "rw.sqlite", "allow_writes": true, "scope": "alpha"},
            "ro": {"path": "scoped_ro.sqlite", "allow_writes": false, "scope": "tenant_a"}
        },
        "default_store": "rw"
    }));

    let mut proc = StdioBin::start(&cfg, &[]);
    proc.initialize();

    // 1. orient consuming read.catalog() + exact SQLite counts + not_in_this_release
    let (_, orient_res) = proc.call_raw("orient", json!({"store": "rw"}));
    assert_ne!(orient_res["isError"], true, "orient failed: {orient_res}");
    let orient = &orient_res["structuredContent"];
    assert_eq!(orient["not_in_this_release"], json!(["verdict"]));
    assert_eq!(orient["kinds"]["status"], "available");
    assert_eq!(orient["kinds"]["exact"], true);
    let kind_counts: BTreeMap<String, u64> = orient["kinds"]["items"]
        .as_array()
        .expect("rw kinds.items array")
        .iter()
        .map(|row| {
            (
                row["kind"].as_str().expect("kind name").to_string(),
                row["count"].as_u64().expect("kind count"),
            )
        })
        .collect();
    assert_eq!(
        kind_counts,
        BTreeMap::from([("doc".to_string(), 55), ("hub".to_string(), 1)]),
        "rw orient kinds.items must match exact seeded counts: {orient}"
    );
    assert_eq!(orient["counts"]["status"], "available");
    assert_eq!(orient["counts"]["exact"], true);
    assert_eq!(orient["counts"]["nodes"], 56);
    assert_eq!(orient["counts"]["edges"], 55);

    // 2. expand consuming 1F pagination across 55 neighbors (20 + 20 + 15), zero fdbgc1. leaks
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let (raw_p1, res_p1) =
        proc.call_raw("expand", json!({"store": "rw", "refs": ["l:hub-root"], "limit": 20}));
    assert_ne!(res_p1["isError"], true, "expand p1 failed: {res_p1}");
    assert!(!raw_p1.contains("fdbgc1."), "raw fdbgc1. leaked in p1: {raw_p1}");
    let p1 = &res_p1["structuredContent"];
    assert_eq!(p1["complete"], false);
    assert_eq!(p1["truncation_reason"], "result_limit");
    let c1 = p1["next_cursor"].as_str().expect("p1 next_cursor").to_string();
    let epoch = p1["epoch"].as_u64().expect("p1 epoch");
    let prefix = format!("g{epoch}-");
    assert!(
        c1.starts_with(&prefix)
            && c1.len() == prefix.len() + 16
            && c1[prefix.len()..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && !c1.contains("fdbgc1."),
        "opaque g<epoch>-<16hex> handle required: {c1}"
    );
    for t in p1["targets"].as_array().unwrap() {
        assert!(seen.insert(t["ref"].as_str().unwrap().to_string()), "duplicate in p1");
    }
    assert_eq!(seen.len(), 20);

    let (raw_p2, res_p2) = proc.call_raw(
        "expand",
        json!({"store": "rw", "refs": ["l:hub-root"], "limit": 20, "cursor": &c1}),
    );
    assert_ne!(res_p2["isError"], true, "expand p2 failed: {res_p2}");
    assert!(!raw_p2.contains("fdbgc1."), "raw fdbgc1. leaked in p2: {raw_p2}");
    let p2 = &res_p2["structuredContent"];
    assert_eq!(p2["complete"], false);
    assert_eq!(p2["truncation_reason"], "result_limit");
    let c2 = p2["next_cursor"].as_str().expect("p2 next_cursor").to_string();
    assert!(
        c2.starts_with(&prefix)
            && c2.len() == prefix.len() + 16
            && c2[prefix.len()..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && !c2.contains("fdbgc1."),
        "opaque g<epoch>-<16hex> handle required for page 2: {c2}"
    );
    for t in p2["targets"].as_array().unwrap() {
        assert!(seen.insert(t["ref"].as_str().unwrap().to_string()), "duplicate in p2");
    }
    assert_eq!(seen.len(), 40);

    let (raw_p3, res_p3) = proc.call_raw(
        "expand",
        json!({"store": "rw", "refs": ["l:hub-root"], "limit": 20, "cursor": &c2}),
    );
    assert_ne!(res_p3["isError"], true, "expand p3 failed: {res_p3}");
    assert!(!raw_p3.contains("fdbgc1."), "raw fdbgc1. leaked in p3: {raw_p3}");
    let p3 = &res_p3["structuredContent"];
    assert_eq!(p3["complete"], true);
    assert!(p3.get("next_cursor").is_none());
    for t in p3["targets"].as_array().unwrap() {
        assert!(seen.insert(t["ref"].as_str().unwrap().to_string()), "duplicate in p3");
    }
    assert_eq!(seen.len(), 55);
    let expected_leaves: BTreeSet<String> = (0..55).map(|i| format!("l:leaf-{i:03}")).collect();
    assert_eq!(seen, expected_leaves, "union of expand pages must match exact seeded set");

    // 3. Slice 64 (`seq-457`): `orient(include_schema=true)` + bounded `F3` `property_predicates`
    assert!(orient.get("schema").is_none(), "default orient omits schema");
    let (_, orient_schema_res) =
        proc.call_raw("orient", json!({"store": "rw", "include_schema": true}));
    assert_ne!(
        orient_schema_res["isError"], true,
        "orient include_schema failed: {orient_schema_res}"
    );
    let edge_items =
        orient_schema_res["structuredContent"]["schema"]["edge_kinds"]["items"].as_array().unwrap();
    assert_eq!(edge_items.len(), 1);
    assert_eq!(edge_items[0]["kind"], "references");
    assert_eq!(edge_items[0]["count"], 55);

    let (_, pred_ok_res) = proc.call_raw(
        "search",
        json!({
            "store": "rw",
            "query": "pagination",
            "property_predicates": [
                {
                    "op": "or",
                    "predicates": [
                        {"key": "rank", "op": "in", "values": [2, 0]},
                        {"key": "rank", "op": "eq", "value": 4}
                    ]
                }
            ]
        }),
    );
    assert_ne!(pred_ok_res["isError"], true, "valid F3 search failed: {pred_ok_res}");
    let pred_refs: BTreeSet<String> = pred_ok_res["structuredContent"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["ref"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        pred_refs,
        BTreeSet::from(["l:leaf-000".into(), "l:leaf-002".into(), "l:leaf-004".into()]),
        "F3 OR + IN search must return exact matching leaves: {pred_ok_res}"
    );

    const PRED_SENTINEL: &str = "S53_PRED_SECRET_SENTINEL_77312";
    let (raw_pred_bad, pred_bad_res) = proc.call_raw(
        "search",
        json!({
            "store": "rw",
            "query": "pagination",
            "property_predicates": [{"key": PRED_SENTINEL, "op": "in", "values": []}]
        }),
    );
    assert_eq!(pred_bad_res["isError"], true, "empty in list must fail: {pred_bad_res}");
    assert_eq!(pred_bad_res["structuredContent"]["error"]["class"], "invalid_request");
    assert_eq!(pred_bad_res["structuredContent"]["error"]["code"], "bad_argument");
    assert!(!raw_pred_bad.contains(PRED_SENTINEL), "F3 validation must never echo sentinel");

    // 4. Write-enabled actuate triggering real WriteValidationError static zero-echo envelope
    const SENTINEL: &str = "S53_MCP_SECRET_SENTINEL_88421";
    let (raw_wv, wv_res) = proc.call_raw(
        "actuate",
        json!({
            "store": "rw",
            "operation_id": "s53-wv-prop-zero-echo-op",
            "operations": [{
                "op": "put_canonical_node",
                "kind": "doc",
                "body": SENTINEL,
                "source_id": "slice53:mcp",
                "logical_id": format!("bad-prop-{SENTINEL}"),
                "properties": { format!("bad\0{SENTINEL}"): "v" },
                "artifact_revision_id": "rev-s53-wv-prop-1",
                "source_version_id": "sv-s53-wv-prop-1"
            }]
        }),
    );
    assert_eq!(wv_res["isError"], true, "NUL property key must trigger WriteValidation: {wv_res}");
    assert_eq!(wv_res["structuredContent"]["error"]["class"], "invalid_request");
    assert_eq!(wv_res["structuredContent"]["error"]["code"], "bad_argument");
    assert_eq!(wv_res["structuredContent"]["error"]["detail"], "WriteValidationError");
    assert_eq!(wv_res["structuredContent"]["error"]["category"], "caller");
    assert_eq!(wv_res["structuredContent"]["error"]["is_retryable"], false);
    assert_eq!(
        wv_res["structuredContent"]["error"]["validation"],
        json!({"field": "properties", "reason": "invalid_property_key"})
    );
    assert!(
        !raw_wv.contains(SENTINEL),
        "WriteValidationError MCP response must never echo caller sentinel bytes: {raw_wv}"
    );

    let (raw_act, act_res) = proc.call_raw(
        "actuate",
        json!({
            "store": "rw",
            "operation_id": "s53-wv-zero-echo-op",
            "operations": [{
                "op": "put_canonical_node",
                "kind": "doc",
                "body": SENTINEL,
                "source_id": "slice53:mcp",
                "logical_id": format!("bad-{SENTINEL}"),
                "reason": SENTINEL,
                "valid_from": 200,
                "valid_until": 100,
                "artifact_revision_id": "rev-s53-wv-1",
                "source_version_id": "sv-s53-wv-1"
            }]
        }),
    );
    assert_eq!(act_res["isError"], true, "inverted validity window must fail: {act_res}");
    assert_eq!(act_res["structuredContent"]["error"]["class"], "invalid_request");
    assert_eq!(act_res["structuredContent"]["error"]["code"], "bad_argument");
    assert!(
        act_res["structuredContent"]["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("the engine refused the actuation batch atomically"),
        "expected engine-level atomic actuation refusal: {act_res}"
    );
    assert!(
        !raw_act.contains(SENTINEL),
        "actuate refusal MCP response must never echo caller sentinel bytes: {raw_act}"
    );

    // 5. Read-only (open_readonly) + scoped D01 nondisclosure (including include_schema=true)
    let (raw_ro_orient, ro_orient_res) =
        proc.call_raw("orient", json!({"store": "ro", "include_schema": true}));
    assert_ne!(ro_orient_res["isError"], true, "ro orient failed: {ro_orient_res}");
    assert!(!raw_ro_orient.contains("secret_beta_kind"));
    assert!(!raw_ro_orient.contains("secret_beta_edge"));
    assert!(!raw_ro_orient.contains("SECRET_TENANT_B"));
    let ro_orient = &ro_orient_res["structuredContent"];
    assert_eq!(ro_orient["counts"]["nodes"], 2);
    assert_eq!(ro_orient["counts"]["edges"], 1);
    let ro_kinds = ro_orient["kinds"]["items"].as_array().unwrap();
    assert_eq!(ro_kinds.len(), 1);
    assert_eq!(ro_kinds[0]["kind"], "alpha_kind");
    let ro_edge_kinds = ro_orient["schema"]["edge_kinds"]["items"].as_array().unwrap();
    assert_eq!(ro_edge_kinds.len(), 1);
    assert_eq!(ro_edge_kinds[0]["kind"], "alpha_rel");

    let (raw_ro_exp, ro_exp_res) =
        proc.call_raw("expand", json!({"store": "ro", "refs": ["l:alpha-hub"], "limit": 20}));
    assert_ne!(ro_exp_res["isError"], true, "ro expand failed: {ro_exp_res}");
    assert!(!raw_ro_exp.contains("beta-leaf"));
    assert!(!raw_ro_exp.contains("SECRET_TENANT_B"));
    assert_eq!(ro_exp_res["structuredContent"]["targets"].as_array().unwrap().len(), 1);
    assert_eq!(ro_exp_res["structuredContent"]["targets"][0]["ref"], "l:alpha-leaf");

    let (status, lines, stderr) = proc.finish();
    assert!(status.success(), "fathomdb-mcp exited non-zero: {status:?}\nstderr={stderr}");
    assert_json_rpc_only(&lines);
}

static MCP_ENV_LOCK: Mutex<()> = Mutex::new(());

#[cfg(feature = "default-embedder")]
struct EnvRestoreGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

#[cfg(feature = "default-embedder")]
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

#[cfg(feature = "default-embedder")]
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

#[cfg(feature = "default-embedder")]
#[test]
fn s53_mcp_stdio_live_bge_hybrid_search_under_cpu_pacing() {
    use fathomdb_sdk::ProjectionVector;

    let _env_lock = MCP_ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let _env_restore = EnvRestoreGuard::set(&[
        ("FATHOMDB_EMBED_DEVICE", Some("cpu")),
        ("CUDA_VISIBLE_DEVICES", Some("")),
        ("FATHOMDB_CPU_PACING", Some("1")),
    ]);

    let fixture = Fixture::new();
    let db_path = fixture.path("bge_hybrid.sqlite");

    let engine = Engine::open(&db_path, OpenOptions::default().with_default_embedder(true))
        .expect("open default-embedder SDK store");
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "dense".to_string(),
                roles: [ProjectionRole::Searchable].into_iter().collect(),
                fts: None,
                vector: Some(ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["note".to_string()]),
                }),
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .expect("configure dense projection");

    let src = SourceId::new("slice53:mcp-bge").expect("src");
    engine
        .write(&[
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "photovoltaic solar arrays convert sunlight directly into electrical energy"
                    .to_string(),
                source_id: src.clone(),
                logical_id: Some("solar-doc".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "note".to_string(),
                body: "sourdough bread fermentation uses wild yeast and lactic acid bacteria"
                    .to_string(),
                source_id: src,
                logical_id: Some("bread-doc".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
        ])
        .expect("write BGE notes");
    engine.drain(120_000).expect("drain BGE embeddings");
    engine.close().expect("close BGE store");

    let cfg = fixture.config_file(json!({
        "stores": {"bge": {"path": "bge_hybrid.sqlite", "eager": true}},
        "default_store": "bge",
        "use_default_embedder": true,
        "search_mode": "hybrid",
        "call_deadline_ms": 120000
    }));
    let mut proc = StdioBin::start(
        &cfg,
        &[
            ("FATHOMDB_EMBED_DEVICE", "cpu"),
            ("CUDA_VISIBLE_DEVICES", ""),
            ("FATHOMDB_CPU_PACING", "1"),
            ("FATHOMDB_PROJECTION_MAX_BATCH", "8"),
            ("FATHOMDB_PROJECTION_TOKEN_BUDGET", "256"),
        ],
    );
    proc.initialize();

    let (_, orient_res) = proc.call_raw("orient", json!({"store": "bge"}));
    assert_ne!(orient_res["isError"], true, "bge orient failed: {orient_res}");
    assert_eq!(orient_res["structuredContent"]["embedding_readiness"]["usable_embedder"], true);

    // Semantic query sharing zero lexical keywords with "photovoltaic solar arrays..."
    let (_, res) = proc.call_raw(
        "search",
        json!({"store": "bge", "query": "renewable sunshine power generation"}),
    );
    assert_ne!(res["isError"], true, "hybrid search failed: {res}");
    let body = &res["structuredContent"];
    assert_eq!(body["mode"], "hybrid", "expected hybrid search mode: {body}");
    let degradation = body["degradation"].as_array().expect("degradation array");
    assert!(degradation.is_empty(), "expected empty degradation on live BGE hybrid search: {body}");
    let hits = body["results"].as_array().expect("search results");
    assert!(!hits.is_empty(), "expected semantic hit: {body}");
    assert_eq!(hits[0]["ref"], "l:solar-doc", "expected solar-doc as top semantic hit: {body}");

    let (status, lines, stderr) = proc.finish();
    assert!(status.success(), "fathomdb-mcp exited non-zero: {status:?}\nstderr={stderr}");
    assert_json_rpc_only(&lines);
}
