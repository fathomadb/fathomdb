//! Slice 56 (`M56-2`) — Stateful `proptest` model over real `fathomdb-mcp`
//! `Adapter` (`Adapter::connection()` + `tokio::io::duplex` `rmcp` client)
//! across Topology A (`RO + roots`) and Topology B (`Mixed RW + RO + Hosted`,
//! `roots: []`, `shared_tenants.sqlite` containing `"SECRET_TENANT_B_CANARY"`).
//!
//! Default `proptest` case count is CI-fast; override via `PROPTEST_CASES`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use fathomdb_mcp::config::Config;
use fathomdb_mcp::{Adapter, HostedStorePolicy};
use fathomdb_sdk::{Engine, InitialState, OpenOptions, PreparedWrite, ScopePolicy, SourceId};
use proptest::prelude::*;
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
struct ModelClient;

impl ClientHandler for ModelClient {}

struct McpTemplates {
    rt: tokio::runtime::Runtime,
    _dir: TempDir,
    ro_bytes: Vec<u8>,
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

fn build_template(path: &PathBuf, scope: Option<&str>, writes: Vec<PreparedWrite>) -> Vec<u8> {
    let mut opts = OpenOptions::default();
    if let Some(s) = scope {
        opts = opts.with_scope_policy(ScopePolicy::single(s));
    }
    let e = Engine::open(path, opts).expect("open template");
    if !writes.is_empty() {
        e.write(&writes).expect("seed template");
    }
    e.close().expect("close template");
    {
        let conn = rusqlite::Connection::open(path).expect("checkpoint template");
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    fs::read(path).expect("read template bytes")
}

fn templates() -> &'static McpTemplates {
    static TPL: OnceLock<McpTemplates> = OnceLock::new();
    TPL.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let dir = TempDir::new().expect("template tempdir");
        let ro_bytes = build_template(
            &dir.path().join("ro.sqlite"),
            None,
            vec![
                node("doc-1", "note", "alpha signal baseline", "src-ro"),
                node("doc-2", "note", "beta anchor reference", "src-ro"),
            ],
        );

        let shared_path = dir.path().join("shared.sqlite");
        {
            let eb = Engine::open(
                &shared_path,
                OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-b")),
            )
            .expect("open shared tenant-b");
            eb.write(&[node(
                "secret-b",
                "note",
                &format!("confidential {SECRET_CANARY} alpha signal"),
                "src-b",
            )])
            .expect("write secret-b");
            eb.close().expect("close tenant-b");
        }
        {
            let ea = Engine::open(
                &shared_path,
                OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-a")),
            )
            .expect("open shared tenant-a");
            ea.write(&[node("pub-a", "note", "public tenant-a alpha signal", "src-a")])
                .expect("write pub-a");
            ea.close().expect("close tenant-a");
        }
        {
            let conn = rusqlite::Connection::open(&shared_path).expect("checkpoint shared");
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
        let shared_tenants_bytes = fs::read(&shared_path).expect("read shared");

        let tenant_b_bytes = build_template(
            &dir.path().join("tb.sqlite"),
            Some("tenant-b"),
            vec![node("tb-1", "note", "tenant-b alpha signal", "src-tb")],
        );
        let hosted_c_bytes = build_template(
            &dir.path().join("hc.sqlite"),
            Some("tenant-c"),
            vec![node("hc-1", "note", "tenant-c alpha signal", "src-hc")],
        );

        McpTemplates {
            rt,
            _dir: dir,
            ro_bytes,
            shared_tenants_bytes,
            tenant_b_bytes,
            hosted_c_bytes,
        }
    })
}

#[derive(Clone, Debug)]
enum McpOp {
    ListStores,
    UseStore { store_idx: u8 },
    Orient { store_idx: u8, omit_store: bool },
    SearchText { store_idx: u8, query_canary: bool, freeze: bool, omit_store: bool },
    SearchContinuation { store_idx: u8, tamper: bool, omit_store: bool },
    SearchFrozen { store_idx: u8, omit_store: bool },
    SearchAttributesAndCollapse { store_idx: u8, omit_store: bool },
    SearchQueryVector { store_idx: u8, omit_store: bool },
    Fetch { store_idx: u8, target_secret: bool, omit_store: bool },
    Expand { store_idx: u8, omit_store: bool },
    Feedback { store_idx: u8, omit_store: bool },
    Actuate { store_idx: u8, disallowed_kind: bool, omit_store: bool },
    PutLatestState { store_idx: u8, omit_store: bool },
    ExternalWriterCommit,
    ToggleRootShadow,
    ExpireIdle,
}

fn arb_op() -> impl Strategy<Value = McpOp> {
    prop_oneof![
        1 => Just(McpOp::ListStores),
        3 => (0u8..8).prop_map(|store_idx| McpOp::UseStore { store_idx }),
        2 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| McpOp::Orient {
            store_idx,
            omit_store,
        }),
        4 => (0u8..8, any::<bool>(), any::<bool>(), any::<bool>())
            .prop_map(|(store_idx, query_canary, freeze, omit_store)| McpOp::SearchText {
                store_idx,
                query_canary,
                freeze,
                omit_store,
            }),
        2 => (0u8..8, any::<bool>(), any::<bool>())
            .prop_map(|(store_idx, tamper, omit_store)| McpOp::SearchContinuation {
                store_idx,
                tamper,
                omit_store,
            }),
        2 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| McpOp::SearchFrozen {
            store_idx,
            omit_store,
        }),
        2 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| {
            McpOp::SearchAttributesAndCollapse { store_idx, omit_store }
        }),
        2 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| McpOp::SearchQueryVector {
            store_idx,
            omit_store,
        }),
        3 => (0u8..8, any::<bool>(), any::<bool>())
            .prop_map(|(store_idx, target_secret, omit_store)| McpOp::Fetch {
                store_idx,
                target_secret,
                omit_store,
            }),
        2 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| McpOp::Expand {
            store_idx,
            omit_store,
        }),
        1 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| McpOp::Feedback {
            store_idx,
            omit_store,
        }),
        4 => (0u8..8, any::<bool>(), any::<bool>())
            .prop_map(|(store_idx, disallowed_kind, omit_store)| McpOp::Actuate {
                store_idx,
                disallowed_kind,
                omit_store,
            }),
        3 => (0u8..8, any::<bool>()).prop_map(|(store_idx, omit_store)| McpOp::PutLatestState {
            store_idx,
            omit_store,
        }),
        3 => Just(McpOp::ExternalWriterCommit),
        2 => Just(McpOp::ToggleRootShadow),
        2 => Just(McpOp::ExpireIdle),
    ]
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

async fn call_tool(
    client: &rmcp::service::RunningService<RoleClient, ModelClient>,
    tool: &str,
    args: Value,
) -> (bool, Value) {
    let Value::Object(map) = args else {
        panic!("tool arguments must be JSON object");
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

fn assert_no_tenant_b_leak(store: &str, response: &Value) {
    if store == "rw_a" {
        let serialized = response.to_string();
        assert!(
            !serialized.contains(SECRET_CANARY),
            "AC32-MCP-SAFETY-04 violation: rw_a (tenant-a) disclosed {SECRET_CANARY}: {serialized}"
        );
    }
}

fn run_mcp_model_sequence(topology_b: bool, ops: Vec<McpOp>) {
    let tpl = templates();
    let dir = TempDir::new().expect("case tempdir");

    tpl.rt.block_on(async {
        let ro_cfg_path = dir.path().join("ro_cfg.sqlite");
        fs::write(&ro_cfg_path, &tpl.ro_bytes).expect("write ro_cfg");
        let mut root1_shadow_path: Option<PathBuf> = None;
        let mut hosted_engines: Vec<Arc<Engine>> = Vec::new();
        let store_names: Vec<&str>;
        let ro_stores: Vec<&str>;

        let adapter = if !topology_b {
            let root1 = dir.path().join("root1");
            let root2 = dir.path().join("root2");
            fs::create_dir_all(&root1).expect("root1");
            fs::create_dir_all(&root2).expect("root2");
            fs::write(root2.join("ro_root.sqlite"), &tpl.ro_bytes).expect("ro_root");
            let hosted_ro_path = dir.path().join("hosted_ro.sqlite");
            fs::write(&hosted_ro_path, &tpl.ro_bytes).expect("hosted_ro");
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
            let cfg = Config::from_json_str(&cfg_json, dir.path()).expect("topo A config");
            let adapter = Adapter::new(cfg).expect("topo A adapter");
            let h_ro = Arc::new(
                Engine::open_readonly(&hosted_ro_path, OpenOptions::default()).expect("hosted_ro"),
            );
            adapter.register_engine("hosted_ro", h_ro.clone()).expect("reg hosted_ro");
            hosted_engines.push(h_ro);
            store_names = vec!["ro_cfg", "ro_root", "hosted_ro"];
            ro_stores = vec!["ro_cfg", "ro_root", "hosted_ro"];
            adapter
        } else {
            let shared_path = dir.path().join("shared_tenants.sqlite");
            fs::write(&shared_path, &tpl.shared_tenants_bytes).expect("shared_tenants");
            let tb_path = dir.path().join("tenant_b.sqlite");
            fs::write(&tb_path, &tpl.tenant_b_bytes).expect("tenant_b");
            let hc_path = dir.path().join("hosted_c.sqlite");
            fs::write(&hc_path, &tpl.hosted_c_bytes).expect("hosted_c");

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
            let cfg = Config::from_json_str(&cfg_json, dir.path()).expect("topo B config");
            let adapter = Adapter::new(cfg).expect("topo B adapter");

            let h_ro = Arc::new(
                Engine::open_readonly(&shared_path, OpenOptions::default()).expect("hosted_ro"),
            );
            adapter.register_engine("hosted_ro", h_ro.clone()).expect("reg hosted_ro");
            hosted_engines.push(h_ro);

            let h_rw = Arc::new(
                Engine::open(
                    &hc_path,
                    OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-c")),
                )
                .expect("hosted_rw"),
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
                .expect("reg hosted_rw");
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
        let client = ModelClient.serve(client_io).await.expect("client handshake");

        // Verify tool discovery invariants.
        let tools = client.list_all_tools().await.expect("list_all_tools");
        let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
        for name in &names {
            assert!(!FORBIDDEN_TOOLS.contains(&name.as_str()), "forbidden tool listed: {name}");
        }
        if !topology_b {
            assert_eq!(names.len(), READ_TOOLS.len());
            for expected in READ_TOOLS {
                assert!(names.iter().any(|n| n == expected));
            }
        }

        let mut ro_external_oracle: BTreeMap<String, String> = BTreeMap::new();
        let mut last_continuation: Option<String> = None;
        let mut last_frozen: Option<String> = None;
        let mut last_ref: Option<String> = None;
        let mut selected_store: Option<&str> = None;

        // Explicitly exercise session default-store switching (`hosted_ro` -> `rw_a`) with omitted
        // `"store"` parameter to guarantee `AC32-MCP-SAFETY-04` holds across `use_store` transitions.
        if topology_b {
            let (is_err, _) =
                call_tool(&client, "use_store", json!({ "store": "hosted_ro" })).await;
            assert!(!is_err, "use_store(hosted_ro) failed");
            let (is_err, _) = call_tool(&client, "use_store", json!({ "store": "rw_a" })).await;
            assert!(!is_err, "use_store(rw_a) failed");
            selected_store = Some("rw_a");

            let (_, s_val) =
                call_tool(&client, "search", json!({ "query": SECRET_CANARY, "limit": 5 })).await;
            assert_no_tenant_b_leak("rw_a", &s_val);
            let (_, f_val) = call_tool(&client, "fetch", json!({ "refs": ["l:secret-b"] })).await;
            assert_no_tenant_b_leak("rw_a", &f_val);
        }

        for (step, op) in ops.into_iter().enumerate() {
            match op {
                McpOp::ListStores => {
                    let (is_err, val) = call_tool(&client, "list_stores", json!({})).await;
                    assert!(!is_err, "list_stores failed: {val}");
                }
                McpOp::UseStore { store_idx } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let (is_err, val) =
                        call_tool(&client, "use_store", json!({ "store": store })).await;
                    assert_no_tenant_b_leak(store, &val);
                    assert!(!is_err, "use_store({store}) failed: {val}");
                    selected_store = Some(store);
                }
                McpOp::Orient { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let args = with_optional_store(json!({}), store, selected_store, omit_store);
                    let (_, val) = call_tool(&client, "orient", args).await;
                    assert_no_tenant_b_leak(store, &val);
                }
                McpOp::SearchText { store_idx, query_canary, freeze, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let q = if query_canary { SECRET_CANARY } else { "alpha" };
                    let args = with_optional_store(
                        json!({
                            "query": q,
                            "limit": 2,
                            "freeze": freeze,
                        }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (is_err, val) = call_tool(&client, "search", args).await;
                    assert_no_tenant_b_leak(store, &val);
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
                McpOp::SearchContinuation { store_idx, tamper, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    if let Some(cont) = &last_continuation {
                        let token = if tamper { format!("{cont}tamper") } else { cont.clone() };
                        let args = with_optional_store(
                            json!({ "continuation": token }),
                            store,
                            selected_store,
                            omit_store,
                        );
                        let (is_err, val) = call_tool(&client, "search", args).await;
                        assert_no_tenant_b_leak(store, &val);
                        if tamper {
                            assert!(is_err, "tampered continuation must fail closed");
                        }
                    }
                }
                McpOp::SearchFrozen { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    if let Some(fc) = &last_frozen {
                        let args = with_optional_store(
                            json!({ "query": "alpha", "frozen_context": fc }),
                            store,
                            selected_store,
                            omit_store,
                        );
                        let (_, val) = call_tool(&client, "search", args).await;
                        assert_no_tenant_b_leak(store, &val);
                    }
                }
                McpOp::SearchAttributesAndCollapse { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let args = with_optional_store(
                        json!({
                            "query": "alpha",
                            "attributes": { "tag": "v1" },
                            "collapse": { "collapse_by": "tag", "max_per_group": 1 }
                        }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (_, val) = call_tool(&client, "search", args).await;
                    assert_no_tenant_b_leak(store, &val);
                }
                McpOp::SearchQueryVector { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let args = with_optional_store(
                        json!({
                            "query": "alpha",
                            "mode": "hybrid",
                            "query_vector": {
                                "embedder_name": "synthetic",
                                "embedder_revision": "r1",
                                "dimension": 2,
                                "values": [0.6, 0.8]
                            }
                        }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (_, val) = call_tool(&client, "search", args).await;
                    assert_no_tenant_b_leak(store, &val);
                }
                McpOp::Fetch { store_idx, target_secret, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let target = if target_secret {
                        "l:secret-b".to_string()
                    } else {
                        last_ref.clone().unwrap_or_else(|| "l:pub-a".to_string())
                    };
                    let args = with_optional_store(
                        json!({ "refs": [target] }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (_, val) = call_tool(&client, "fetch", args).await;
                    assert_no_tenant_b_leak(store, &val);
                }
                McpOp::Expand { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let target = last_ref.clone().unwrap_or_else(|| "l:pub-a".to_string());
                    let args = with_optional_store(
                        json!({ "refs": [target] }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (_, val) = call_tool(&client, "expand", args).await;
                    assert_no_tenant_b_leak(store, &val);
                }
                McpOp::Feedback { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let target = last_ref.clone().unwrap_or_else(|| "l:doc-1".to_string());
                    let args = with_optional_store(
                        json!({ "kind": "useful", "ref": target }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (_, val) = call_tool(&client, "feedback", args).await;
                    assert_no_tenant_b_leak(store, &val);
                }
                McpOp::Actuate { store_idx, disallowed_kind, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let kind =
                        if store == "rw_a" && disallowed_kind { "forbidden_kind" } else { "note" };
                    let args = with_optional_store(
                        json!({
                            "operation_id": format!("m56-act-{step}"),
                            "operations": [{
                                "op": "put_canonical_node",
                                "kind": kind,
                                "body": format!("m56 actuated alpha {step}"),
                                "source_id": format!("src-{step}"),
                                "artifact_revision_id": format!("ar-{step}"),
                                "source_version_id": format!("sv-{step}"),
                                "logical_id": format!("m56-n-{step}")
                            }]
                        }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (is_err, val) = call_tool(&client, "actuate", args).await;
                    assert_no_tenant_b_leak(store, &val);
                    if ro_stores.contains(&store) {
                        assert!(is_err, "RO store {store} must reject actuate");
                        let code = val.pointer("/error/code").and_then(Value::as_str).unwrap_or("");
                        assert_ne!(code, "internal", "RO actuate must not return internal: {val}");
                    } else if store == "rw_a" && disallowed_kind {
                        assert!(is_err, "rw_a must reject disallowed_kind");
                    } else if topology_b {
                        assert!(!is_err, "valid actuate on {store} failed: {val}");
                    }
                }
                McpOp::PutLatestState { store_idx, omit_store } => {
                    let store = store_names[(store_idx as usize) % store_names.len()];
                    let args = with_optional_store(
                        json!({
                            "operation_id": format!("m56-ls-{step}"),
                            "collection": "state",
                            "record_key": format!("k-{step}"),
                            "payload_json": "{\"ok\":true}"
                        }),
                        store,
                        selected_store,
                        omit_store,
                    );
                    let (is_err, val) = call_tool(&client, "put_latest_state", args).await;
                    assert_no_tenant_b_leak(store, &val);
                    if ro_stores.contains(&store) {
                        assert!(is_err, "RO store {store} must reject put_latest_state");
                        let code = val.pointer("/error/code").and_then(Value::as_str).unwrap_or("");
                        assert_ne!(
                            code, "internal",
                            "RO put_latest_state must not return internal: {val}"
                        );
                    }
                }
                McpOp::ExternalWriterCommit => {
                    // External writer commits directly to ro_cfg while MCP holds RO handle;
                    // verify live visibility immediately through MCP fetch!
                    let ext = Engine::open(&ro_cfg_path, OpenOptions::default())
                        .expect("open external writer on ro_cfg");
                    let lid = format!("ext-{step}");
                    let body = format!("external live commit {step} alpha");
                    ext.write(&[node(&lid, "note", &body, "src-ext")]).expect("external write");
                    ext.close().expect("close external writer");
                    ro_external_oracle.insert(lid.clone(), body.clone());

                    let (is_err, val) = call_tool(
                        &client,
                        "fetch",
                        json!({ "store": "ro_cfg", "refs": [format!("l:{lid}")] }),
                    )
                    .await;
                    assert!(!is_err, "ro_cfg fetch after external commit failed: {val}");
                    let fetched = val.to_string();
                    assert!(
                        fetched.contains(&body),
                        "ro_cfg missed external commit {lid} body={body:?}: {fetched}"
                    );
                }
                McpOp::ToggleRootShadow => {
                    if let Some(shadow) = &root1_shadow_path {
                        if shadow.exists() {
                            let _ = fs::remove_file(shadow);
                        } else {
                            let _ = fs::write(shadow, &tpl.ro_bytes);
                        }
                    }
                }
                McpOp::ExpireIdle => {
                    let _ = adapter.expire_idle_for_test();
                    tokio::task::yield_now().await;
                }
            }
        }

        // Final oracle verification on ro_cfg for all externally committed records.
        if !ro_external_oracle.is_empty() {
            let refs: Vec<String> = ro_external_oracle.keys().map(|k| format!("l:{k}")).collect();
            let (is_err, val) =
                call_tool(&client, "fetch", json!({ "store": "ro_cfg", "refs": refs })).await;
            assert!(!is_err, "final ro_cfg oracle fetch failed: {val}");
            let rendered = val.to_string();
            for body in ro_external_oracle.values() {
                assert!(rendered.contains(body), "final ro_cfg fetch missing {body:?}");
            }
        }

        let _ = client.cancel().await;
        adapter.shutdown().await;
        let _ = server_task.await;
        for h in hosted_engines {
            let _ = h.close();
        }
    });
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 12,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn prop_slice56_mcp_stateful_session_and_policy_invariants(
        topology_b in any::<bool>(),
        ops in prop::collection::vec(arb_op(), 6..=14),
    ) {
        run_mcp_model_sequence(topology_b, ops);
    }
}
