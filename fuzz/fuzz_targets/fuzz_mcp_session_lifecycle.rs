#![no_main]

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use arbitrary::Unstructured;
use fathomdb_mcp::config::Config;
use fathomdb_mcp::{Adapter, HostedStorePolicy};
use fathomdb_sdk::{Engine, InitialState, OpenOptions, PreparedWrite, ScopePolicy, SourceId};
use libfuzzer_sys::fuzz_target;
use rmcp::model::CallToolRequestParams;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{json, Value};
use tempfile::TempDir;

const SECRET_CANARY: &str = "SECRET_TENANT_B_CANARY";

const FORBIDDEN_TOOLS: &[&str] = &[
    "recover",
    "restore",
    "repair",
    "fix",
    "rebuild",
    "purge",
    "erase_source",
    "erase_sources",
    "migrate",
    "safe_export",
    "backup",
    "compact",
    "export",
    "import",
    "verify_export",
    "sql",
    "execute_sql",
    "bulk_write",
    "write_with_options",
];

const READ_TOOLS: &[&str] =
    &["list_stores", "use_store", "orient", "search", "fetch", "expand", "feedback"];

#[derive(Clone, Default)]
struct FuzzClient;

impl ClientHandler for FuzzClient {}

struct SessionFixture {
    rt: tokio::runtime::Runtime,
    dir: TempDir,
    ro_seed_bytes: Vec<u8>,
    shared_tenants_bytes: Vec<u8>,
    tenant_b_bytes: Vec<u8>,
    hosted_c_bytes: Vec<u8>,
}

fn node(logical_id: &str, kind: &str, body: &str, source: &str) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.into(),
        body: body.into(),
        source_id: SourceId::new(source).expect("source"),
        logical_id: Some(logical_id.into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }
}

fn bootstrap_checkpointed(
    path: &PathBuf,
    scope: Option<&str>,
    writes: Vec<PreparedWrite>,
) -> Vec<u8> {
    let mut opts = OpenOptions::default();
    if let Some(s) = scope {
        opts = opts.with_scope_policy(ScopePolicy::single(s));
    }
    let e = Engine::open(path, opts).expect("bootstrap engine");
    if !writes.is_empty() {
        e.write(&writes).expect("bootstrap writes");
    }
    e.close().expect("close bootstrap engine");
    {
        let conn = rusqlite::Connection::open(path).expect("checkpoint bootstrap");
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    fs::read(path).expect("read bootstrap bytes")
}

fn fixture() -> &'static SessionFixture {
    static FIX: OnceLock<SessionFixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime for fuzz_mcp_session_lifecycle");
        let dir = TempDir::new().expect("tempdir for fuzz_mcp_session_lifecycle");

        let ro_seed_bytes = bootstrap_checkpointed(
            &dir.path().join("tpl_ro.sqlite"),
            None,
            vec![
                node("doc-1", "note", "alpha signal baseline", "src-ro"),
                node("doc-2", "note", "beta context anchor", "src-ro"),
            ],
        );

        // Pre-seed shared_tenants.sqlite under tenant-b with SECRET_TENANT_B_CANARY,
        // then also seed tenant-a so rw_a has live rows alongside hidden tenant-b rows.
        let shared_path = dir.path().join("tpl_shared.sqlite");
        {
            let eb = Engine::open(
                &shared_path,
                OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-b")),
            )
            .expect("open shared as tenant-b");
            eb.write(&[node(
                "secret-b",
                "note",
                &format!("confidential {SECRET_CANARY} alpha signal"),
                "src-b",
            )])
            .expect("seed tenant-b canary");
            eb.close().expect("close tenant-b");
        }
        {
            let ea = Engine::open(
                &shared_path,
                OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-a")),
            )
            .expect("open shared as tenant-a");
            ea.write(&[node("pub-a", "note", "public tenant-a alpha signal", "src-a")])
                .expect("seed tenant-a");
            ea.close().expect("close tenant-a");
        }
        {
            let conn = rusqlite::Connection::open(&shared_path).expect("checkpoint shared");
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        let shared_tenants_bytes = fs::read(&shared_path).expect("read shared bytes");

        let tenant_b_bytes = bootstrap_checkpointed(
            &dir.path().join("tpl_tb.sqlite"),
            Some("tenant-b"),
            vec![node("tb-1", "note", "tenant-b isolated doc", "src-tb")],
        );
        let hosted_c_bytes = bootstrap_checkpointed(
            &dir.path().join("tpl_hc.sqlite"),
            Some("tenant-c"),
            vec![node("hc-1", "note", "tenant-c hosted doc", "src-hc")],
        );

        SessionFixture {
            rt,
            dir,
            ro_seed_bytes,
            shared_tenants_bytes,
            tenant_b_bytes,
            hosted_c_bytes,
        }
    })
}

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    let raw: String = u.arbitrary().unwrap_or_default();
    raw.chars().take(max_len).collect()
}

fn with_optional_store(
    mut obj: Value,
    store: &str,
    selected_store: Option<&str>,
    omit_if_selected: bool,
) -> Value {
    if !(omit_if_selected && selected_store == Some(store)) {
        if let Value::Object(ref mut map) = obj {
            map.insert("store".to_string(), Value::String(store.to_string()));
        }
    }
    obj
}

fn check_no_canary_leak(store_name: &str, response: &Value) {
    if store_name == "rw_a" {
        let serialized = response.to_string();
        assert!(
            !serialized.contains(SECRET_CANARY),
            "AC32-MCP-SAFETY-04 violation: rw_a (tenant-a) leaked {SECRET_CANARY} in response: {serialized}"
        );
    }
}

async fn call_raw(
    client: &rmcp::service::RunningService<RoleClient, FuzzClient>,
    tool: &str,
    args: Value,
) -> (bool, Value) {
    let Value::Object(map) = args else {
        return (true, Value::Null);
    };
    match client.call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(map)).await {
        Ok(res) => {
            let is_err = res.is_error == Some(true);
            let structured = res.structured_content.unwrap_or_else(|| {
                let text = res
                    .content
                    .first()
                    .and_then(|c| c.as_text())
                    .map(|t| t.text.clone())
                    .unwrap_or_default();
                json!({ "text": text })
            });
            (is_err, structured)
        }
        Err(err) => (true, json!({ "protocol_error": format!("{err:?}") })),
    }
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let fix = fixture();
    let mut u = Unstructured::new(data);

    let iter_dir = tempfile::Builder::new()
        .prefix("s56-sess-")
        .tempdir_in(fix.dir.path())
        .expect("iter tempdir");

    let topology_b = u.arbitrary().unwrap_or(false);

    fix.rt.block_on(async {
        let external_ro_db_path: Option<PathBuf>;
        let mut root1_shadow_path: Option<PathBuf> = None;
        let mut hosted_engines: Vec<Arc<Engine>> = Vec::new();
        let store_names: Vec<&str>;
        let ro_stores: Vec<&str>;

        let adapter = if !topology_b {
            // Topology A: RO + roots, allow_writes: false
            let ro_cfg_path = iter_dir.path().join("ro_cfg.sqlite");
            fs::write(&ro_cfg_path, &fix.ro_seed_bytes).expect("write ro_cfg");
            let root1 = iter_dir.path().join("root1");
            let root2 = iter_dir.path().join("root2");
            fs::create_dir_all(&root1).expect("create root1");
            fs::create_dir_all(&root2).expect("create root2");
            let r2_db = root2.join("ro_root.sqlite");
            fs::write(&r2_db, &fix.ro_seed_bytes).expect("write root2 ro_root");
            let hosted_ro_path = iter_dir.path().join("hosted_ro.sqlite");
            fs::write(&hosted_ro_path, &fix.ro_seed_bytes).expect("write hosted_ro");

            external_ro_db_path = Some(ro_cfg_path.clone());
            root1_shadow_path = Some(root1.join("ro_root.sqlite"));

            let cfg_json = json!({
                "allow_writes": false,
                "idle_timeout_secs": 0,
                "result_format": "structured",
                "stores": {
                    "ro_cfg": { "path": ro_cfg_path.to_string_lossy(), "allow_writes": false }
                },
                "roots": [
                    { "path": root1.to_string_lossy() },
                    { "path": root2.to_string_lossy() }
                ]
            })
            .to_string();
            let cfg = Config::from_json_str(&cfg_json, iter_dir.path()).expect("topo A config");
            let adapter = Adapter::new(cfg).expect("topo A adapter");
            let h_ro = Arc::new(
                Engine::open_readonly(&hosted_ro_path, OpenOptions::default())
                    .expect("open hosted_ro"),
            );
            adapter
                .register_engine("hosted_ro", h_ro.clone())
                .expect("register hosted_ro");
            hosted_engines.push(h_ro);
            store_names = vec!["ro_cfg", "ro_root", "hosted_ro"];
            ro_stores = vec!["ro_cfg", "ro_root", "hosted_ro"];
            adapter
        } else {
            // Topology B: Mixed RW + RO + Hosted, allow_writes: true, roots: []
            let ro_cfg_path = iter_dir.path().join("ro_cfg.sqlite");
            fs::write(&ro_cfg_path, &fix.ro_seed_bytes).expect("write ro_cfg");
            let shared_path = iter_dir.path().join("shared_tenants.sqlite");
            fs::write(&shared_path, &fix.shared_tenants_bytes).expect("write shared_tenants");
            let tb_path = iter_dir.path().join("tenant_b.sqlite");
            fs::write(&tb_path, &fix.tenant_b_bytes).expect("write tenant_b");
            let hc_path = iter_dir.path().join("hosted_c.sqlite");
            fs::write(&hc_path, &fix.hosted_c_bytes).expect("write hosted_c");

            external_ro_db_path = Some(ro_cfg_path.clone());

            let cfg_json = json!({
                "allow_writes": true,
                "idle_timeout_secs": 0,
                "result_format": "structured",
                "stores": {
                    "ro_cfg": { "path": ro_cfg_path.to_string_lossy(), "allow_writes": false },
                    "rw_a": {
                        "path": shared_path.to_string_lossy(),
                        "allow_writes": true,
                        "scope": { "read": ["tenant-a"], "write": "tenant-a" },
                        "allowed_node_kinds": ["note"]
                    },
                    "rw_b": {
                        "path": tb_path.to_string_lossy(),
                        "allow_writes": true,
                        "scope": { "read": ["tenant-b"], "write": "tenant-b" }
                    }
                }
            })
            .to_string();
            let cfg = Config::from_json_str(&cfg_json, iter_dir.path()).expect("topo B config");
            let adapter = Adapter::new(cfg).expect("topo B adapter");

            let h_ro = Arc::new(
                Engine::open_readonly(&shared_path, OpenOptions::default())
                    .expect("open hosted_ro on shared"),
            );
            adapter
                .register_engine("hosted_ro", h_ro.clone())
                .expect("register hosted_ro");
            hosted_engines.push(h_ro);

            let h_rw = Arc::new(
                Engine::open(
                    &hc_path,
                    OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-c")),
                )
                .expect("open hosted_rw"),
            );
            adapter
                .register_engine_with_policy(
                    "hosted_rw",
                    h_rw.clone(),
                    HostedStorePolicy {
                        allow_writes: true,
                        scope: Some(ScopePolicy::single("tenant-c")),
                        ..HostedStorePolicy::default()
                    },
                )
                .expect("register hosted_rw");
            hosted_engines.push(h_rw);

            store_names = vec!["ro_cfg", "rw_a", "rw_b", "hosted_ro", "hosted_rw"];
            ro_stores = vec!["ro_cfg", "hosted_ro"];
            adapter
        };

        let (server_io, client_io) = tokio::io::duplex(1 << 20);
        let server = adapter.connection();
        let server_task = tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = FuzzClient.serve(client_io).await.expect("client handshake");

        // Invariant 1: list_tools never includes any forbidden tool; Topology A exposes strictly 7 read tools.
        let tools = client.list_all_tools().await.expect("list_all_tools");
        let tool_names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
        for t in &tool_names {
            assert!(
                !FORBIDDEN_TOOLS.contains(&t.as_str()),
                "list_tools exposed forbidden tool: {t}"
            );
        }
        if !topology_b {
            assert_eq!(
                tool_names.len(),
                READ_TOOLS.len(),
                "Topology A must expose strictly the 7 read tools, got {tool_names:?}"
            );
            for rt_name in READ_TOOLS {
                assert!(tool_names.iter().any(|n| n == rt_name));
            }
        }

        let mut last_continuation: Option<String> = None;
        let mut last_frozen: Option<String> = None;
        let mut last_ref: Option<String> = None;
        let mut selected_store: Option<&str> = None;
        let mut op_seq: u64 = 0;

        let num_ops = u.int_in_range(1..=16).unwrap_or(1);
        for _ in 0..num_ops {
            op_seq += 1;
            let store_idx = u.int_in_range(0..=(store_names.len() - 1)).unwrap_or(0);
            let store = store_names[store_idx];
            let op_tag: u8 = u.int_in_range(0..=11).unwrap_or(0);
            let omit_if_selected: bool = u.arbitrary().unwrap_or(false);

            match op_tag {
                0 => {
                    let (_, val) = call_raw(&client, "list_stores", json!({})).await;
                    check_no_canary_leak(store, &val);
                }
                1 => {
                    let (is_err, val) =
                        call_raw(&client, "use_store", json!({ "store": store })).await;
                    check_no_canary_leak(store, &val);
                    if !is_err {
                        selected_store = Some(store);
                    }
                }
                2 => {
                    let args =
                        with_optional_store(json!({}), store, selected_store, omit_if_selected);
                    let (_, val) = call_raw(&client, "orient", args).await;
                    check_no_canary_leak(store, &val);
                }
                3 => {
                    // search with text / freeze / continuation / attributes / collapse / query_vector
                    let sub: u8 = u.int_in_range(0..=4).unwrap_or(0);
                    let base_args = match sub {
                        0 => json!({
                            "query": if u.arbitrary().unwrap_or(true) { "alpha" } else { SECRET_CANARY },
                            "limit": u.int_in_range(1..=10u64).unwrap_or(5),
                            "freeze": u.arbitrary().unwrap_or(false),
                        }),
                        1 => {
                            if let Some(cont) = &last_continuation {
                                let tok = if u.arbitrary().unwrap_or(true) {
                                    cont.clone()
                                } else {
                                    format!("{cont}x")
                                };
                                json!({ "continuation": tok })
                            } else {
                                json!({ "query": "signal" })
                            }
                        }
                        2 => {
                            if let Some(fc) = &last_frozen {
                                json!({ "query": "alpha", "frozen_context": fc })
                            } else {
                                json!({ "query": "alpha", "freeze": true })
                            }
                        }
                        3 => json!({
                            "query": "alpha",
                            "attributes": { "k": arb_str(&mut u, 12) },
                            "collapse": { "collapse_by": "k", "max_per_group": 1 }
                        }),
                        _ => json!({
                            "query": "alpha",
                            "mode": "hybrid",
                            "query_vector": {
                                "embedder_name": "test",
                                "embedder_revision": "r1",
                                "dimension": 2,
                                "values": [0.6, 0.8]
                            }
                        }),
                    };
                    let args =
                        with_optional_store(base_args, store, selected_store, omit_if_selected);
                    let (is_err, val) = call_raw(&client, "search", args).await;
                    check_no_canary_leak(store, &val);
                    if !is_err {
                        if let Some(c) = val.get("continuation").and_then(Value::as_str) {
                            last_continuation = Some(c.to_string());
                        }
                        if let Some(fc) = val.get("frozen_context").and_then(Value::as_str) {
                            last_frozen = Some(fc.to_string());
                        }
                        if let Some(r) = val
                            .get("results")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(|h| h.get("ref"))
                            .and_then(Value::as_str)
                        {
                            last_ref = Some(r.to_string());
                        }
                    }
                }
                4 => {
                    let r = last_ref.clone().unwrap_or_else(|| "l:pub-a".to_string());
                    let args = with_optional_store(
                        json!({ "refs": [r] }),
                        store,
                        selected_store,
                        omit_if_selected,
                    );
                    let (_, val) = call_raw(&client, "fetch", args).await;
                    check_no_canary_leak(store, &val);
                }
                5 => {
                    let r = last_ref.clone().unwrap_or_else(|| "l:pub-a".to_string());
                    let args = with_optional_store(
                        json!({ "refs": [r] }),
                        store,
                        selected_store,
                        omit_if_selected,
                    );
                    let (_, val) = call_raw(&client, "expand", args).await;
                    check_no_canary_leak(store, &val);
                }
                6 => {
                    let args = with_optional_store(
                        json!({
                            "kind": "useful",
                            "ref": last_ref.clone().unwrap_or_else(|| "l:doc-1".to_string()),
                        }),
                        store,
                        selected_store,
                        omit_if_selected,
                    );
                    let (_, val) = call_raw(&client, "feedback", args).await;
                    check_no_canary_leak(store, &val);
                }
                7 => {
                    // actuate (test RO refusal + rw_a kind allowlist + valid writes)
                    let kind = if store == "rw_a" && u.arbitrary().unwrap_or(false) {
                        "disallowed_kind"
                    } else {
                        "note"
                    };
                    let args = with_optional_store(
                        json!({
                            "operation_id": format!("f56-op-{op_seq}"),
                            "operations": [{
                                "op": "put_canonical_node",
                                "kind": kind,
                                "body": format!("f56 body {op_seq} alpha"),
                                "source_id": format!("src-{op_seq}"),
                                "artifact_revision_id": format!("ar-{op_seq}"),
                                "source_version_id": format!("sv-{op_seq}"),
                                "logical_id": format!("n-{op_seq}")
                            }]
                        }),
                        store,
                        selected_store,
                        omit_if_selected,
                    );
                    let (is_err, val) = call_raw(&client, "actuate", args).await;
                    check_no_canary_leak(store, &val);
                    if ro_stores.contains(&store) {
                        assert!(is_err, "RO store {store} accepted actuate!");
                        let code = val.pointer("/error/code").and_then(Value::as_str).unwrap_or("");
                        assert_ne!(code, "internal", "RO store {store} returned internal error on actuate: {val}");
                    }
                    if store == "rw_a" && kind == "disallowed_kind" {
                        assert!(is_err, "rw_a allowed disallowed_kind!");
                    }
                }
                8 => {
                    let args = with_optional_store(
                        json!({
                            "operation_id": format!("f56-ls-{op_seq}"),
                            "collection": "state",
                            "record_key": format!("k-{op_seq}"),
                            "payload_json": "{\"v\":1}"
                        }),
                        store,
                        selected_store,
                        omit_if_selected,
                    );
                    let (is_err, val) = call_raw(&client, "put_latest_state", args).await;
                    check_no_canary_leak(store, &val);
                    if ro_stores.contains(&store) {
                        assert!(is_err, "RO store {store} accepted put_latest_state!");
                        let code = val.pointer("/error/code").and_then(Value::as_str).unwrap_or("");
                        assert_ne!(
                            code, "internal",
                            "RO store {store} returned internal error on put_latest_state: {val}"
                        );
                    }
                }
                9 => {
                    // External writer commit on ro_cfg while MCP holds RO handle
                    if let Some(p) = &external_ro_db_path {
                        if let Ok(ext) = Engine::open(p, OpenOptions::default()) {
                            let _ = ext.write(&[node(
                                &format!("ext-{op_seq}"),
                                "note",
                                &format!("external commit {op_seq} alpha"),
                                "src-ext",
                            )]);
                            let _ = ext.close();
                        }
                    }
                }
                10 => {
                    // Topology A live root shadowing
                    if let Some(shadow) = &root1_shadow_path {
                        if shadow.exists() {
                            let _ = fs::remove_file(shadow);
                        } else {
                            let _ = fs::write(shadow, &fix.ro_seed_bytes);
                        }
                    }
                }
                _ => {
                    // Immediate idle eviction via test seam
                    let _ = adapter.expire_idle_for_test();
                    tokio::task::yield_now().await;
                }
            }
        }

        let _ = client.cancel().await;
        adapter.shutdown().await;
        let _ = server_task.await;
        for h in hosted_engines {
            let _ = h.close();
        }
    });
});
