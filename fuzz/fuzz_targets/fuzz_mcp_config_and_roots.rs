#![no_main]

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use arbitrary::Unstructured;
use fathomdb_mcp::config::Config;
use fathomdb_mcp::{Adapter, HostedStorePolicy};
use fathomdb_sdk::{
    Engine, OpenOptions, PhysicalErasurePolicy, ScopePolicy, SyncMode, WalReplicationMode,
};
use libfuzzer_sys::fuzz_target;
use tempfile::TempDir;

struct McpConfigFixture {
    rt: tokio::runtime::Runtime,
    dir: TempDir,
    ro_db: PathBuf,
    rw_std_db: PathBuf,
    rw_ls_db: PathBuf,
}

fn fixture() -> &'static McpConfigFixture {
    static FIX: OnceLock<McpConfigFixture> = OnceLock::new();
    FIX.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime for fuzz_mcp_config_and_roots");
        let dir = TempDir::new().expect("tempdir for fuzz_mcp_config_and_roots");
        let ro_db = dir.path().join("base_ro.sqlite");
        {
            let e = Engine::open(&ro_db, OpenOptions::default()).expect("create base_ro");
            e.close().expect("close base_ro");
        }
        let rw_std_db = dir.path().join("base_rw_std.sqlite");
        {
            let e = Engine::open(
                &rw_std_db,
                OpenOptions::default().with_scope_policy(ScopePolicy::single("t-a")),
            )
            .expect("create base_rw_std");
            e.close().expect("close base_rw_std");
        }
        let rw_ls_db = dir.path().join("base_rw_ls.sqlite");
        {
            let mut opts = OpenOptions::default()
                .with_scope_policy(ScopePolicy::single("t-ls"))
                .with_wal_replication_mode(WalReplicationMode::ExternalLitestream);
            opts.config.physical_erasure_policy = Some(PhysicalErasurePolicy::ExplicitMaintenance);
            let e = Engine::open(&rw_ls_db, opts).expect("create base_rw_ls");
            e.close().expect("close base_rw_ls");
        }
        McpConfigFixture { rt, dir, ro_db, rw_std_db, rw_ls_db }
    })
}

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    let raw: String = u.arbitrary().unwrap_or_default();
    raw.chars().take(max_len).collect()
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let fix = fixture();
    let mut u = Unstructured::new(data);

    let iter_dir = tempfile::Builder::new()
        .prefix("s56-cfg-")
        .tempdir_in(fix.dir.path())
        .expect("iter tempdir");

    // 0. Always fuzz raw JSON text if UTF-8.
    if let Ok(raw) = std::str::from_utf8(data) {
        let _ = Config::from_json_str(raw, iter_dir.path());
    }

    let mode: u8 = u.int_in_range(0..=2).unwrap_or(0);
    match mode {
        // Mode 0: Structured Config JSON across SC-01..SC-11 + zero-sidecar check on failure.
        0 => {
            let top_allow_writes = u.arbitrary().unwrap_or(false);
            let store_allow_writes = u.arbitrary().unwrap_or(false);
            let create = u.arbitrary().unwrap_or(false);
            let has_telemetry = u.arbitrary().unwrap_or(false);
            let has_roots = u.arbitrary().unwrap_or(false);

            let wal_mode_choice: u8 = u.int_in_range(0..=4).unwrap_or(0);
            let wal_mode_json: Option<serde_json::Value> = match wal_mode_choice {
                0 => None,
                1 => Some(serde_json::json!("standard")),
                2 => Some(serde_json::json!("external_litestream")),
                3 => Some(serde_json::json!(arb_str(&mut u, 24))),
                _ => Some(serde_json::json!(u.arbitrary::<i64>().unwrap_or(7))),
            };

            let sync_mode_json: Option<serde_json::Value> = match u.int_in_range(0..=3).unwrap_or(0)
            {
                0 => None,
                1 => Some(serde_json::json!("normal")),
                2 => Some(serde_json::json!("full")),
                _ => Some(serde_json::json!(arb_str(&mut u, 16))),
            };

            let target_path = iter_dir.path().join("never_created_on_err.sqlite");
            let mut store = serde_json::Map::new();
            store.insert("path".to_string(), serde_json::json!(target_path.to_string_lossy()));
            store.insert("allow_writes".to_string(), serde_json::json!(store_allow_writes));
            store.insert("create".to_string(), serde_json::json!(create));
            if let Some(sm) = sync_mode_json {
                store.insert("sync_mode".to_string(), sm);
            }
            if let Some(wm) = wal_mode_json.clone() {
                store.insert("wal_replication_mode".to_string(), wm);
            }
            if u.arbitrary().unwrap_or(true) {
                store.insert(
                    "scope".to_string(),
                    if store_allow_writes {
                        serde_json::json!({ "read": ["t-a"], "write": "t-a" })
                    } else {
                        serde_json::json!({ "read": ["t-a"] })
                    },
                );
            }
            if u.arbitrary().unwrap_or(false) {
                store.insert("allowed_kinds".to_string(), serde_json::json!(["note"]));
            }
            if u.arbitrary().unwrap_or(false) {
                store.insert("allowed_node_kinds".to_string(), serde_json::json!(["note"]));
            }
            if u.arbitrary().unwrap_or(false) {
                store.insert("allowed_edge_kinds".to_string(), serde_json::json!(["rel"]));
            }
            if u.arbitrary().unwrap_or(false) {
                store.insert("allowed_collections".to_string(), serde_json::json!(["state"]));
            }

            let mut root_obj = serde_json::Map::new();
            root_obj.insert("allow_writes".to_string(), serde_json::json!(top_allow_writes));
            root_obj.insert(
                "stores".to_string(),
                serde_json::json!({ "s1": serde_json::Value::Object(store) }),
            );
            if has_telemetry {
                let telem = iter_dir.path().join("telemetry");
                root_obj.insert(
                    "telemetry_dir".to_string(),
                    serde_json::json!(telem.to_string_lossy()),
                );
            }
            if has_roots {
                let rdir = iter_dir.path().join("root_a");
                let _ = fs::create_dir_all(&rdir);
                root_obj.insert(
                    "roots".to_string(),
                    serde_json::json!([{ "path": rdir.to_string_lossy() }]),
                );
            }
            if u.arbitrary().unwrap_or(false) {
                root_obj.insert(
                    "idle_timeout_secs".to_string(),
                    serde_json::json!(u.int_in_range(0..=30u64).unwrap_or(0)),
                );
                root_obj.insert(
                    "admission_cap".to_string(),
                    serde_json::json!(u.int_in_range(0..=6u64).unwrap_or(2)),
                );
                root_obj.insert(
                    "call_deadline_ms".to_string(),
                    serde_json::json!(u.int_in_range(100..=5000u64).unwrap_or(1000)),
                );
                root_obj.insert(
                    "run_limit_ms".to_string(),
                    serde_json::json!(u.int_in_range(100..=5000u64).unwrap_or(2000)),
                );
            }

            let raw_json = serde_json::Value::Object(root_obj).to_string();
            let parsed = Config::from_json_str(&raw_json, iter_dir.path());

            let effective_writes = store_allow_writes;
            let is_external_ls = wal_mode_choice == 2;
            let has_any_wal_mode = wal_mode_choice != 0;

            // SC-09: create: true + external_litestream MUST fail closed.
            if effective_writes && create && is_external_ls {
                assert!(parsed.is_err(), "SC-09 violation: create+external_litestream accepted");
            }
            // SC-03: wal_replication_mode on RO store MUST fail closed.
            if !effective_writes && has_any_wal_mode {
                assert!(
                    parsed.is_err(),
                    "SC-03 violation: wal_replication_mode accepted on RO store"
                );
            }
            // SC-11: telemetry_dir + (any RO store OR any roots) MUST fail closed.
            if has_telemetry && (!effective_writes || has_roots) {
                assert!(
                    parsed.is_err(),
                    "SC-11 violation: telemetry_dir accepted with RO store or roots"
                );
            }

            if parsed.is_err() {
                assert!(!target_path.exists(), "failed config parse created DB file");
                assert!(
                    !PathBuf::from(format!("{}.lock", target_path.display())).exists(),
                    "failed config parse created .lock"
                );
                assert!(
                    !PathBuf::from(format!("{}.rlock", target_path.display())).exists(),
                    "failed config parse created .rlock"
                );
            }
        }
        // Mode 1: Multi-root directory layouts (shadowing, symlinks, non-regular files, SC-06).
        1 => {
            let r1 = iter_dir.path().join("r1");
            let r2 = iter_dir.path().join("r2");
            let _ = fs::create_dir_all(&r1);
            let _ = fs::create_dir_all(&r2);
            let _ = fs::copy(&fix.ro_db, r2.join("alpha.sqlite"));

            match u.int_in_range(0..=3).unwrap_or(0) {
                0 => {
                    let _ = fs::copy(&fix.ro_db, r1.join("alpha.sqlite"));
                }
                1 => {
                    let _ = fs::create_dir(r1.join("alpha.sqlite"));
                }
                #[cfg(unix)]
                2 => {
                    let _ = std::os::unix::fs::symlink(&fix.ro_db, r1.join("alpha.sqlite"));
                }
                _ => {
                    let _ = fs::write(r1.join("bad name.sqlite"), b"junk");
                }
            }

            let cfg_json = serde_json::json!({
                "idle_timeout_secs": 0,
                "roots": [
                    { "path": r1.to_string_lossy() },
                    { "path": r2.to_string_lossy() }
                ]
            })
            .to_string();
            if let Ok(cfg) = Config::from_json_str(&cfg_json, iter_dir.path()) {
                let _ = cfg.addressable_names();
                let _ = cfg.resolve("alpha");
                let _ = cfg.resolve(&arb_str(&mut u, 24));
            }
        }
        // Mode 2: HostedStorePolicy against real RO and RW engines (SC-03, SC-10, SC-11).
        _ => {
            let with_telemetry = u.arbitrary().unwrap_or(false);
            let engine_kind: u8 = u.int_in_range(0..=2).unwrap_or(0);
            let policy_allow_writes = u.arbitrary().unwrap_or(false);
            let policy_wal_mode: Option<WalReplicationMode> =
                match u.int_in_range(0..=2).unwrap_or(0) {
                    0 => None,
                    1 => Some(WalReplicationMode::Standard),
                    _ => Some(WalReplicationMode::ExternalLitestream),
                };
            let policy_sync_mode: SyncMode =
                if u.arbitrary().unwrap_or(true) { SyncMode::Normal } else { SyncMode::Full };

            let mut cfg_obj = serde_json::json!({
                "idle_timeout_secs": 0,
                "allow_writes": false
            });
            if with_telemetry {
                let telem = iter_dir.path().join("hosted_telem");
                cfg_obj["telemetry_dir"] = serde_json::json!(telem.to_string_lossy());
            }
            let cfg = Config::from_json_str(&cfg_obj.to_string(), iter_dir.path())
                .expect("base adapter config");

            let (engine, is_ro, eng_scope, eng_wal) = match engine_kind {
                0 => {
                    let e = Engine::open_readonly(&fix.ro_db, OpenOptions::default())
                        .expect("open hosted ro");
                    (Arc::new(e), true, ScopePolicy::Unscoped, WalReplicationMode::Standard)
                }
                1 => {
                    let copy = iter_dir.path().join("hosted_rw_std.sqlite");
                    fs::copy(&fix.rw_std_db, &copy).expect("copy rw_std");
                    let sc = ScopePolicy::single("t-a");
                    let e =
                        Engine::open(&copy, OpenOptions::default().with_scope_policy(sc.clone()))
                            .expect("open hosted rw std");
                    (Arc::new(e), false, sc, WalReplicationMode::Standard)
                }
                _ => {
                    let copy = iter_dir.path().join("hosted_rw_ls.sqlite");
                    fs::copy(&fix.rw_ls_db, &copy).expect("copy rw_ls");
                    let sc = ScopePolicy::single("t-ls");
                    let mut opts = OpenOptions::default()
                        .with_scope_policy(sc.clone())
                        .with_wal_replication_mode(WalReplicationMode::ExternalLitestream);
                    opts.config.physical_erasure_policy =
                        Some(PhysicalErasurePolicy::ExplicitMaintenance);
                    let e = Engine::open(&copy, opts).expect("open hosted rw ls");
                    (Arc::new(e), false, sc, WalReplicationMode::ExternalLitestream)
                }
            };

            let scope_choice = if u.arbitrary().unwrap_or(true) {
                Some(eng_scope.clone())
            } else {
                Some(ScopePolicy::single("wrong-tenant"))
            };

            let policy = HostedStorePolicy {
                allow_writes: policy_allow_writes,
                scope: scope_choice.clone(),
                sync_mode: policy_sync_mode,
                wal_replication_mode: policy_wal_mode,
                ..HostedStorePolicy::default()
            };

            fix.rt.block_on(async {
                let adapter = Adapter::new(cfg).expect("adapter new");
                let reg_res =
                    adapter.register_engine_with_policy("hosted_s", engine.clone(), policy);

                // SC-10: RO engine + allow_writes: true MUST fail.
                if is_ro && policy_allow_writes {
                    assert!(reg_res.is_err(), "SC-10: RO engine accepted with allow_writes=true");
                }
                // SC-03: wal_replication_mode on RO hosted store MUST fail.
                if (!policy_allow_writes || is_ro) && policy_wal_mode.is_some() {
                    assert!(
                        reg_res.is_err(),
                        "SC-03: wal_replication_mode accepted on RO hosted store"
                    );
                }
                // SC-11: telemetry_dir + RO hosted store MUST fail.
                if with_telemetry && (!policy_allow_writes || is_ro) {
                    assert!(reg_res.is_err(), "SC-11: telemetry_dir accepted on RO hosted store");
                }
                // Mismatched wal_replication_mode / sync_mode / scope on writable MUST fail.
                if !is_ro && policy_allow_writes {
                    if policy_wal_mode.is_some_and(|w| w != eng_wal) {
                        assert!(
                            reg_res.is_err(),
                            "SC-10: mismatched wal_replication_mode accepted"
                        );
                    }
                    if policy_sync_mode != SyncMode::default() {
                        assert!(reg_res.is_err(), "SC-10: mismatched sync_mode accepted");
                    }
                    if scope_choice.as_ref().is_some_and(|s| s != &eng_scope) {
                        assert!(reg_res.is_err(), "SC-10: mismatched scope accepted");
                    }
                }
                adapter.shutdown().await;
            });
            let _ = engine.close();
        }
    }
});
