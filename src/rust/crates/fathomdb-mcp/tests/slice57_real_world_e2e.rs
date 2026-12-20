//! Slice 57 (`E57-2`) — First-class `fathomdb-mcp` real-world E2E suite.
//!
//! Exercises all three deployment modes against real SQLite stores and the real
//! compiled `fathomdb-mcp` binary (defaulting to `CARGO_BIN_EXE_fathomdb-mcp`,
//! and honoring `FATHOMDB_S57_MCP_BIN` for the release `default-embedder`
//! binary so real-BGE hybrid search + `feedback` recording run over live stdio
//! JSON-RPC):
//! 1. Mode 1: Standalone RO + `roots` over real stdio JSON-RPC in both
//!    `result_format: "text"` and `result_format: "structured"` alongside a
//!    live external `Engine::open` writer.
//! 2. Mode 2: Standalone RW scoped over real stdio JSON-RPC with allowlists,
//!    cross-tenant canary isolation (`AC32-MCP-SAFETY-04`), `telemetry_dir`
//!    epoch sink creation, and `feedback` recording / post-erasure tracking.
//! 3. Mode 3: Embedded hosted `Adapter` (`MR-004`) registering an
//!    `open_readonly` engine, a writable scoped engine, and a live writable
//!    `ExternalLitestream` (`ExplicitMaintenance`) engine hosted read-only
//!    (`SC-10`), plus `continuation_exact: false` handling.
//! 4. `SC-11` stdio startup refusal probe (`telemetry_dir` + `roots` and
//!    `telemetry_dir` + `allow_writes: false`) exiting non-zero without
//!    creating `<db>.rlock`.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    assert_json_rpc_only, assert_output_valid, can_lock_rlock_exclusive, connect, edge,
    initialize_params, node, ok, sourced_node, structured_config, wait_with_timeout, Fixture,
};
use fathomdb_mcp::{Adapter, HostedStorePolicy};
use fathomdb_sdk::{
    ActuationBatchV1, ActuationOperationV1, ArtifactRevisionId, CanonicalHash, Engine,
    EngineConfig, InitialState, OpenOptions, PhysicalErasurePolicy, PreparedWrite, ProjectionFts,
    ProjectionRole, ProjectionSpec, PropertyEntityClass, ProvenancedEdgeV1, ProvenancedNodeV1,
    ScopePolicy, SourceId, SourceLocator, SourceRevisionId, SourceVersionId, WalReplicationMode,
    WriteProvenanceV1,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn canonical_node_op(logical_id: &str, body: &str, rev: &str, sv: &str) -> ActuationOperationV1 {
    ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
        kind: "note".into(),
        body: body.into(),
        source_id: SourceId::new("src:s57-mode1").unwrap(),
        logical_id: Some(logical_id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new(sv).unwrap(),
        ),
    })
}

fn mcp_binary_path() -> (PathBuf, bool) {
    if let Some(custom) = std::env::var_os("FATHOMDB_S57_MCP_BIN").filter(|v| !v.is_empty()) {
        return (PathBuf::from(custom), true);
    }
    (PathBuf::from(env!("CARGO_BIN_EXE_fathomdb-mcp")), false)
}

/// Stdio JSON-RPC client targeting either `CARGO_BIN_EXE_fathomdb-mcp` or the
/// release `FATHOMDB_S57_MCP_BIN` override.
struct StdioMcp {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    stdout_lines: Arc<Mutex<Vec<String>>>,
    stderr: Arc<Mutex<String>>,
    next_id: u64,
    schemas: Value,
}

impl StdioMcp {
    fn start(bin: &Path, config: &Path) -> Self {
        let mut child = Command::new(bin)
            .arg("--config")
            .arg(config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("spawn {}: {e}", bin.display()));
        let stdout = child.stdout.take().expect("stdout pipe");
        let stderr_pipe = child.stderr.take().expect("stderr pipe");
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
                let mut sink = sink.lock().unwrap();
                sink.push_str(&line);
                sink.push('\n');
            }
        });
        Self { child, stdin, lines, stdout_lines, stderr, next_id: 1, schemas: Value::Null }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn initialize(&mut self) -> Value {
        let response = self.request("initialize", initialize_params());
        self.notify("notifications/initialized", json!({}));
        let tools = self.request("tools/list", json!({}));
        self.schemas = tools["result"]["tools"].clone();
        response
    }

    fn tool_names(&self) -> BTreeSet<String> {
        self.schemas
            .as_array()
            .expect("tools array")
            .iter()
            .map(|t| t["name"].as_str().expect("tool name").to_string())
            .collect()
    }

    fn send_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
    }

    fn notify(&mut self, method: &str, params: Value) {
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
        self.send_line(&line);
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let line =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        self.send_line(&line);
        loop {
            match self.lines.recv_timeout(Duration::from_secs(120)) {
                Ok(line) => {
                    let msg: Value = serde_json::from_str(&line)
                        .unwrap_or_else(|_| panic!("stdout line is not JSON: {line}"));
                    if msg["id"] == json!(id) {
                        return msg;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    panic!("timeout waiting for {method}; stderr: {}", self.stderr.lock().unwrap())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("server exited; stderr: {}", self.stderr.lock().unwrap())
                }
            }
        }
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let token = format!("s57p{}", self.next_id);
        let params = json!({"name": tool, "arguments": args, "_meta": {"progressToken": token}});
        let response = self.request("tools/call", params);
        let result =
            response.get("result").cloned().unwrap_or_else(|| panic!("protocol error {response}"));
        if result["isError"] != true {
            if let Some(payload) = result.get("structuredContent") {
                assert_output_valid(tool, payload, &self.schemas);
            }
        }
        result
    }

    fn finish(mut self) -> (std::process::ExitStatus, Vec<String>, String) {
        drop(self.stdin.take());
        let status = wait_with_timeout(&mut self.child, Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(80));
        let lines = self.stdout_lines.lock().unwrap().clone();
        let stderr = self.stderr.lock().unwrap().clone();
        (status, lines, stderr)
    }
}

impl Drop for StdioMcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn configure_body_fts(engine: &Engine) {
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "body_fts".into(),
                roles: BTreeSet::from([ProjectionRole::Searchable]),
                fts: Some(ProjectionFts { tokenizer: None }),
                vector: None,
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .expect("configure body_fts projection");
}

fn rlock_path(db: &Path) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(".rlock");
    PathBuf::from(os)
}

#[test]
fn e57_2_mode1_standalone_ro_and_roots_stdio_text_and_structured() {
    let (bin, has_default_embedder) = mcp_binary_path();
    let fixture = Fixture::new();

    // Primary configured RO store kept open by an external writer throughout.
    let main_db = fixture.path("main.sqlite");
    let writer = Engine::open(&main_db, OpenOptions::default()).expect("open external writer");
    configure_body_fts(&writer);
    let body_1 = "slice57 alpine summit trail report alpha";
    let seed_batch = ActuationBatchV1::new(
        "s57-mode1-seed",
        vec![
            canonical_node_op("doc:1", body_1, "rev-doc-1", "sv-s57-1"),
            canonical_node_op(
                "doc:2",
                "slice57 alpine glacier ridge report beta",
                "rev-doc-2",
                "sv-s57-2",
            ),
            canonical_node_op(
                "doc:3",
                "slice57 alpine valley creek report gamma",
                "rev-doc-3",
                "sv-s57-3",
            ),
            ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "doc:1".into(),
                to: "doc:2".into(),
                source_id: SourceId::new("src:s57-mode1").unwrap(),
                logical_id: Some("edge:doc:1-2".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.95),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-edge-12").unwrap(),
                    SourceVersionId::new("sv-s57-1").unwrap(),
                    SourceRevisionId::new("rev-doc-1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(sha256_hex(body_1)).unwrap(),
                ),
            }),
        ],
    )
    .expect("valid seed batch");
    writer.actuate(seed_batch).expect("seed main store");
    writer.drain(10_000).expect("drain seed");

    // Roots directory with an auto-discovered SQLite store.
    let roots_dir = fixture.path("roots_dir");
    fs::create_dir(&roots_dir).expect("create roots_dir");
    fixture.store(
        "roots_dir/rooted.sqlite",
        vec![node("root:1", "note", "slice57 rooted archive lantern record")],
    );

    for format in ["text", "structured"] {
        let cfg_path = fixture.path(&format!("mode1-{format}.json"));
        let cfg = json!({
            "stores": {
                "main": {"path": "main.sqlite"}
            },
            "roots": [{"path": "roots_dir"}],
            "default_store": "main",
            "result_format": format,
            "search_mode": "text",
            "use_default_embedder": has_default_embedder,
            "idle_timeout_secs": 0
        });
        fs::write(&cfg_path, cfg.to_string()).expect("write mode1 config");

        let mut server = StdioMcp::start(&bin, &cfg_path);
        let init = server.initialize();
        assert!(init["result"].is_object(), "initialize failed: {init}");

        // Exact 7-tool read-only surface (no actuate, no put_latest_state).
        let tools = server.tool_names();
        assert_eq!(tools.len(), 7, "RO profile must expose exact 7 tools: {tools:?}");
        assert!(!tools.contains("actuate"));
        assert!(!tools.contains("put_latest_state"));

        // Direct write refusal on RO store.
        let write_refusal = server.call(
            "actuate",
            json!({
                "store": "main",
                "operation_id": format!("op-ro-refuse-{format}"),
                "operations": [{
                    "op": "put_canonical_node",
                    "kind": "note",
                    "body": "must not write",
                    "source_id": "src:ro",
                    "logical_id": "bad:1",
                    "artifact_revision_id": "rev-bad-1",
                    "source_version_id": "sv-bad-1"
                }]
            }),
        );
        assert_eq!(write_refusal["isError"], true, "RO actuate must fail: {write_refusal}");

        // list_stores -> use_store (rooted) -> orient -> search -> use_store (main)
        let listed = server.call("list_stores", json!({}));
        assert_ne!(listed["isError"], true, "list_stores failed: {listed}");
        let listed_dump = listed.to_string();
        assert!(listed_dump.contains("main") && listed_dump.contains("rooted"), "{listed_dump}");

        let sw_root = server.call("use_store", json!({"store": "rooted"}));
        assert_ne!(sw_root["isError"], true, "use_store(rooted) failed: {sw_root}");
        let root_search = server.call("search", json!({"query": "lantern", "mode": "text"}));
        assert_ne!(root_search["isError"], true, "rooted search failed: {root_search}");
        assert!(root_search.to_string().contains("lantern"), "{root_search}");

        let sw_main = server.call("use_store", json!({"store": "main"}));
        assert_ne!(sw_main["isError"], true, "use_store(main) failed: {sw_main}");
        let oriented = server.call("orient", json!({}));
        assert_ne!(oriented["isError"], true, "orient failed: {oriented}");

        // Live external writer commit while RO MCP is serving.
        let live_token = format!("livecommit_{format}_quartz");
        let live_batch = ActuationBatchV1::new(
            format!("s57-live-{format}"),
            vec![canonical_node_op(
                &format!("doc:live:{format}"),
                &format!("slice57 alpine {live_token} live visibility"),
                &format!("rev-live-{format}"),
                &format!("sv-live-{format}"),
            )],
        )
        .expect("valid live batch");
        writer.actuate(live_batch).expect("external writer live commit");
        writer.drain(10_000).expect("drain external live commit");

        let live_search = server.call("search", json!({"query": live_token, "mode": "text"}));
        assert_ne!(live_search["isError"], true, "live search failed: {live_search}");
        assert!(
            live_search.to_string().contains(&live_token),
            "RO MCP must observe live writer commit: {live_search}"
        );

        // Search + continuation paging + fetch + expand + freeze: true.
        let page1 = server.call(
            "search",
            json!({"query": "slice57 alpine", "mode": "text", "limit": 2, "freeze": true}),
        );
        assert_ne!(page1["isError"], true, "frozen page1 failed: {page1}");
        if format == "structured" {
            let sc = &page1["structuredContent"];
            let frozen_ctx = sc["frozen_context"].as_str().expect("frozen_context present");
            let cont = sc["continuation"].as_str().expect("continuation cursor present");
            let page2 = server.call("search", json!({"continuation": cont}));
            assert_ne!(page2["isError"], true, "frozen continuation page2 failed: {page2}");

            let fetched = server.call("fetch", json!({"refs": ["l:doc:1", "l:doc:2"]}));
            assert_ne!(fetched["isError"], true, "fetch failed: {fetched}");
            assert!(fetched.to_string().contains("summit"), "{fetched}");
            if let Some(ev_ref) = sc["results"][0]["evidence_ref"].as_str() {
                let ev_fetched = server.call(
                    "fetch",
                    json!({"evidence_refs": [ev_ref], "frozen_context": frozen_ctx}),
                );
                assert_ne!(
                    ev_fetched["isError"], true,
                    "frozen evidence fetch failed: {ev_fetched}"
                );
            }

            let expanded = server.call(
                "expand",
                json!({"refs": ["l:doc:1"], "direction": "out", "frozen_context": frozen_ctx}),
            );
            assert_ne!(expanded["isError"], true, "frozen expand failed: {expanded}");
            assert!(expanded.to_string().contains("doc:2"), "{expanded}");
        } else {
            assert!(
                page1.get("structuredContent").is_none(),
                "text format must omit structuredContent: {page1}"
            );
            let fetched = server.call("fetch", json!({"refs": ["l:doc:1"]}));
            assert_ne!(fetched["isError"], true, "text fetch failed: {fetched}");
            let expanded = server.call("expand", json!({"refs": ["l:doc:1"], "direction": "out"}));
            assert_ne!(expanded["isError"], true, "text expand failed: {expanded}");
        }

        // Hybrid mode check: runs real BGE without embedder_absent degradation when
        // FATHOMDB_S57_MCP_BIN is set; explicitly reports embedder_absent/partial degradation
        // when the non-embedder default binary handles a per-call mode="hybrid" request.
        let hybrid = server.call("search", json!({"query": "mountain glacier", "mode": "hybrid"}));
        assert_ne!(hybrid["isError"], true, "hybrid call in format={format}: {hybrid}");
        let hybrid_dump = hybrid.to_string();
        if has_default_embedder {
            assert!(
                !hybrid_dump.contains("embedder_absent") && !hybrid_dump.contains("embedder_unavailable"),
                "release default-embedder hybrid search must not degrade as embedder_absent in format={format}: {hybrid_dump}"
            );
        } else {
            assert!(
                hybrid_dump.contains("embedder_absent") || hybrid_dump.contains("embedder_unavailable"),
                "non-embedder binary must truthfully report embedder_absent degradation on mode=hybrid: {hybrid_dump}"
            );
        }

        let (status, lines, stderr) = server.finish();
        assert!(status.success(), "mode1 server ({format}) exited {status}; stderr={stderr}");
        assert_json_rpc_only(&lines);
    }

    assert!(
        can_lock_rlock_exclusive(&main_db),
        "main.sqlite .rlock must be released after RO MCP exits"
    );
    writer.close().expect("close external writer");
}

#[test]
fn e57_2_mode2_standalone_rw_scoped_allowlists_and_telemetry() {
    let (bin, has_default_embedder) = mcp_binary_path();
    let fixture = Fixture::new();
    let db_path = fixture.path("scoped.sqlite");

    // Seed tenant-b secret canary and tenant-a visible records + latest_state collection.
    {
        let eng_b = Engine::open(
            &db_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-b")),
        )
        .expect("open tenant-b");
        eng_b
            .write(&[sourced_node(
                "sec:b1",
                "note",
                "SECRET_TENANT_B_CANARY confidential merger memo",
                "src:tenant-b",
            )])
            .expect("seed tenant-b canary");
        eng_b.close().expect("close tenant-b");
    }
    {
        let eng_a = Engine::open(
            &db_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-a")),
        )
        .expect("open tenant-a");
        configure_body_fts(&eng_a);
        eng_a
            .write(&[
                PreparedWrite::AdminSchema {
                    name: "run_state".into(),
                    kind: "latest_state".into(),
                    schema_json: r#"{"type":"object","properties":{"phase":{"type":"string"}},"required":["phase"]}"#.into(),
                    retention_json: "{}".into(),
                },
                sourced_node(
                    "pub:a1",
                    "note",
                    "tenant-a watershed hydrology baseline report",
                    "src:tenant-a",
                ),
                sourced_node(
                    "pub:a2",
                    "note",
                    "tenant-a watershed rainfall monitoring ledger",
                    "src:tenant-a",
                ),
            ])
            .expect("seed tenant-a");
        eng_a.drain(10_000).expect("drain tenant-a");
        eng_a.close().expect("close tenant-a");
    }

    let telemetry_dir = fixture.path("telemetry");
    let cfg_path = fixture.path("mode2-rw.json");
    let cfg = json!({
        "stores": {
            "tenant": {
                "path": "scoped.sqlite",
                "allow_writes": true,
                "scope": {"read": ["tenant-a"], "write": "tenant-a"},
                "allowed_node_kinds": ["note"],
                "allowed_collections": ["run_state"]
            }
        },
        "default_store": "tenant",
        "result_format": "structured",
        "search_mode": if has_default_embedder { "hybrid" } else { "text" },
        "use_default_embedder": has_default_embedder,
        "telemetry_dir": "telemetry",
        "idle_timeout_secs": 0
    });
    fs::write(&cfg_path, cfg.to_string()).expect("write mode2 config");

    let mut server = StdioMcp::start(&bin, &cfg_path);
    let server_pid = server.pid();
    let init = server.initialize();
    assert!(init["result"].is_object(), "mode2 initialize failed: {init}");

    // Writable profile exposes 9 tools (including actuate + put_latest_state).
    let tools = server.tool_names();
    assert_eq!(tools.len(), 9, "RW profile must expose 9 tools: {tools:?}");
    assert!(tools.contains("actuate") && tools.contains("put_latest_state"));

    // Allowed actuate succeeds.
    let act_ok = server.call(
        "actuate",
        json!({
            "store": "tenant",
            "operation_id": "op-s57-allowed-1",
            "operations": [{
                "op": "put_canonical_node",
                "kind": "note",
                "body": "tenant-a newly actuated watershed turbine inspection",
                "source_id": "src:tenant-a-erasable",
                "logical_id": "pub:a3",
                "artifact_revision_id": "rev-a3",
                "source_version_id": "sv-a3"
            }]
        }),
    );
    assert_ne!(act_ok["isError"], true, "allowed actuate failed: {act_ok}");

    // Disallowed node kind refused.
    let act_denied = server.call(
        "actuate",
        json!({
            "store": "tenant",
            "operation_id": "op-s57-denied-kind",
            "operations": [{
                "op": "put_canonical_node",
                "kind": "forbidden_kind",
                "body": "should be refused by allowlist",
                "source_id": "src:tenant-a",
                "logical_id": "pub:bad",
                "artifact_revision_id": "rev-bad",
                "source_version_id": "sv-bad"
            }]
        }),
    );
    assert_eq!(act_denied["isError"], true, "disallowed kind must fail: {act_denied}");

    // Allowed put_latest_state succeeds; disallowed collection refused.
    let op_ok = server.call(
        "put_latest_state",
        json!({
            "store": "tenant",
            "operation_id": "op-s57-state-1",
            "collection": "run_state",
            "record_key": "job-1",
            "payload_json": r#"{"phase":"active"}"#
        }),
    );
    assert_ne!(op_ok["isError"], true, "allowed put_latest_state failed: {op_ok}");

    let op_denied = server.call(
        "put_latest_state",
        json!({
            "store": "tenant",
            "operation_id": "op-s57-state-denied",
            "collection": "other_coll",
            "record_key": "job-2",
            "payload_json": r#"{"phase":"blocked"}"#
        }),
    );
    assert_eq!(op_denied["isError"], true, "disallowed collection must fail: {op_denied}");

    // AC32-MCP-SAFETY-04: zero tenant-b canary disclosure across orient/search/fetch/expand.
    let orient = server.call("orient", json!({}));
    let canary_search =
        server.call("search", json!({"query": "SECRET_TENANT_B_CANARY", "mode": "text"}));
    let canary_fetch = server.call("fetch", json!({"refs": ["l:sec:b1"]}));
    let canary_expand = server.call("expand", json!({"refs": ["l:sec:b1"]}));
    for resp in [&orient, &canary_search, &canary_fetch, &canary_expand] {
        assert!(
            !resp.to_string().contains("SECRET_TENANT_B_CANARY"),
            "cross-tenant canary leaked: {resp}"
        );
    }

    // Telemetry sink + feedback contract.
    let search_mode = if has_default_embedder { "hybrid" } else { "text" };
    let search_res = server.call("search", json!({"query": "watershed", "mode": search_mode}));
    assert_ne!(search_res["isError"], true, "watershed search failed: {search_res}");
    let sc = &search_res["structuredContent"];
    let response_id = sc["response_id"].as_str().expect("response_id");
    let first_ref = sc["results"][0]["ref"].as_str().expect("first hit ref");

    let fb = server.call("feedback", json!({"response_id": response_id, "used": [first_ref]}));
    assert_ne!(fb["isError"], true, "feedback call failed: {fb}");
    let fb_sc = &fb["structuredContent"];

    let expected_sink = telemetry_dir.join(format!("tenant.{server_pid}.1.jsonl"));
    assert!(
        expected_sink.is_file(),
        "telemetry epoch sink must exist at {}",
        expected_sink.display()
    );

    if has_default_embedder {
        assert_eq!(fb_sc["status"], "recorded", "hybrid feedback must record: {fb_sc}");
        let raw_sink = fs::read_to_string(&expected_sink).expect("read telemetry sink");
        let records: Vec<Value> =
            raw_sink.lines().map(|l| serde_json::from_str(l).expect("valid jsonl")).collect();
        assert!(
            records.iter().any(|r| r["type"] == "event"),
            "telemetry sink must record query event: {records:?}"
        );
        assert!(
            records.iter().any(|r| r["type"] == "feedback"),
            "telemetry sink must record feedback event: {records:?}"
        );
    } else {
        assert_eq!(fb_sc["status"], "not_recorded", "text feedback must be not_recorded: {fb_sc}");
        assert_eq!(fb_sc["reason"], "text_mode", "text feedback reason must be text_mode: {fb_sc}");
    }

    let (status, lines, stderr) = server.finish();
    assert!(status.success(), "mode2 server exited {status}; stderr={stderr}");
    assert_json_rpc_only(&lines);

    // Post-close erasure check: erase the actuated source and verify telemetry tracking
    // requires reattaching the original sink, then completes redaction cleanly.
    if has_default_embedder {
        let eng = Engine::open(
            &db_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-a")),
        )
        .expect("reopen tenant-a for erasure");
        let incomplete = eng
            .erase_source("src:tenant-a-erasable")
            .expect_err("erase without attached telemetry sink must report telemetry_redaction");
        assert!(
            incomplete.to_string().contains("telemetry_redaction"),
            "unexpected error before sink reattach: {incomplete}"
        );
        eng.enable_telemetry(expected_sink.to_str().expect("utf8 sink path"))
            .expect("reattach original telemetry sink");
        let report = eng
            .erase_source("src:tenant-a-erasable")
            .expect("retry erase after reattaching telemetry sink must succeed");
        assert!(
            report.completed_pending_erasure,
            "retry erase must report completed_pending_erasure=true: {report:?}"
        );
        eng.close().expect("close after erasure");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn e57_2_mode3_embedded_hosted_adapter_ro_rw_and_litestream() {
    let fixture = Fixture::new();

    // 1. open_readonly hosted engine
    let ro_path = fixture.store(
        "hosted_ro.sqlite",
        vec![
            node("hro:1", "note", "hosted readonly cedar forest entry one"),
            node("hro:2", "note", "hosted readonly cedar forest entry two"),
            node("hro:3", "note", "hosted readonly cedar forest entry three"),
            edge("links", "hro:1", "hro:2"),
        ],
    );
    let ro_engine = Arc::new(
        Engine::open_readonly(&ro_path, OpenOptions::default()).expect("open hosted RO engine"),
    );

    // 2. writable scoped hosted engine
    let rw_path = fixture.scoped_store(
        "hosted_rw.sqlite",
        "team-x",
        vec![sourced_node("hrw:1", "note", "hosted writable team-x beacon", "src:x")],
    );
    let rw_engine = Arc::new(
        Engine::open(
            &rw_path,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("team-x")),
        )
        .expect("open hosted RW engine"),
    );

    // 3. live writable ExternalLitestream (ExplicitMaintenance) engine hosted read-only (SC-10)
    let ls_path = fixture.path("hosted_ls.sqlite");
    let mut ls_cfg = EngineConfig::default()
        .with_scope_policy(ScopePolicy::single("team-ls"))
        .with_wal_replication_mode(WalReplicationMode::ExternalLitestream);
    ls_cfg.physical_erasure_policy = Some(PhysicalErasurePolicy::ExplicitMaintenance);
    let ls_engine = Arc::new(
        Engine::open(&ls_path, OpenOptions::default().with_config(ls_cfg))
            .expect("open hosted ExternalLitestream engine"),
    );
    ls_engine
        .write(&[sourced_node(
            "hls:1",
            "note",
            "hosted litestream replicated ledger entry",
            "src:ls",
        )])
        .expect("seed litestream engine");

    let adapter = Adapter::new(structured_config()).expect("create hosted adapter");
    adapter.register_engine("ro_store", ro_engine.clone()).expect("register RO engine");
    adapter
        .register_engine_with_policy(
            "rw_store",
            rw_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("team-x")),
                ..HostedStorePolicy::default()
            },
        )
        .expect("register RW engine");
    adapter
        .register_engine_with_policy(
            "ls_ro_store",
            ls_engine.clone(),
            HostedStorePolicy {
                allow_writes: false,
                wal_replication_mode: None,
                ..HostedStorePolicy::default()
            },
        )
        .expect("SC-10: RO hosting must accept live ExternalLitestream engine");

    let client = connect(&adapter).await;

    // Verify all 3 hosted stores serve queries cleanly.
    let s_ls = ok(&client, "search", json!({"store": "ls_ro_store", "query": "replicated"})).await;
    assert!(s_ls.to_string().contains("hls:1"), "litestream RO hosted search: {s_ls}");

    let s_rw = ok(&client, "search", json!({"store": "rw_store", "query": "beacon"})).await;
    assert!(s_rw.to_string().contains("hrw:1"), "rw hosted search: {s_rw}");

    // Verify continuation_exact: false on hosted search paging.
    let page1 =
        ok(&client, "search", json!({"store": "ro_store", "query": "cedar forest", "limit": 2}))
            .await;
    assert_eq!(
        page1["continuation_exact"], false,
        "hosted search must report continuation_exact=false: {page1}"
    );
    let cont = page1["continuation"].as_str().expect("hosted continuation cursor");
    let page2 = ok(&client, "search", json!({"store": "ro_store", "continuation": cont})).await;
    assert_eq!(
        page2["continuation_exact"], false,
        "hosted page2 must report continuation_exact=false: {page2}"
    );

    let _ = client.cancel().await;
    adapter.shutdown().await;
    ro_engine.close().expect("close ro_engine");
    rw_engine.close().expect("close rw_engine");
    ls_engine.close().expect("close ls_engine");
}

#[test]
fn e57_2_sc11_stdio_startup_refusal_creates_no_rlock() {
    let (bin, _has_default_embedder) = mcp_binary_path();
    let fixture = Fixture::new();

    let ro_db = fixture.store("sc11_ro.sqlite", vec![node("n1", "note", "sc11 test")]);
    let roots_dir = fixture.path("sc11_roots");
    fs::create_dir(&roots_dir).expect("create sc11_roots");
    let rooted_db =
        fixture.store("sc11_roots/rooted.sqlite", vec![node("n2", "note", "sc11 rooted")]);

    let cases = [
        (
            "sc11_telemetry_with_ro_store.json",
            json!({
                "stores": {"ro": {"path": "sc11_ro.sqlite", "allow_writes": false}},
                "telemetry_dir": "telemetry_ro"
            }),
            &ro_db,
        ),
        (
            "sc11_telemetry_with_roots.json",
            json!({
                "roots": [{"path": "sc11_roots"}],
                "telemetry_dir": "telemetry_roots"
            }),
            &rooted_db,
        ),
    ];

    for (cfg_name, cfg_json, db) in cases {
        let cfg_path = fixture.path(cfg_name);
        fs::write(&cfg_path, cfg_json.to_string()).expect("write sc11 config");
        let _ = fs::remove_file(rlock_path(db));

        let output = Command::new(&bin)
            .arg("--config")
            .arg(&cfg_path)
            .stdin(Stdio::null())
            .output()
            .expect("spawn fathomdb-mcp for SC-11 probe");
        assert!(
            !output.status.success(),
            "SC-11 config {cfg_name} must exit non-zero, got {:?}",
            output.status
        );
        assert!(
            !rlock_path(db).exists(),
            "SC-11 refusal for {cfg_name} must NOT create {}",
            rlock_path(db).display()
        );
    }
}
