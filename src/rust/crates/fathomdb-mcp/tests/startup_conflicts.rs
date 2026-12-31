//! Fail-fast startup conflict matrix (`SC-01`..`SC-10`, ADR-0.8.32 #99).
//!
//! Every rule is verified identically across:
//! - `fathomdb-mcp --config <path.json> --check-config` (exit 2, empty stdout,
//!   structured JSON error on stderr, zero `.sqlite`/`.lock` files created),
//! - `Config::from_json_str` / `Config::load` / `Config::validate`,
//! - `Adapter::new`, and
//! - `Adapter::register_engine` / `Adapter::register_engine_with_policy`.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use fathomdb_mcp::config::{Config, StoreEntry};
use fathomdb_mcp::{Adapter, AdapterError, HostedStorePolicy};
use fathomdb_sdk::{Engine, OpenOptions, ScopePolicy};
use serde_json::{json, Value};

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fathomdb-mcp"))
}

/// Assert that `config_json` fails identically in `Config::from_json_str`,
/// `Config::load`, and `--check-config` (exit 2, empty stdout, JSON stderr,
/// zero `.sqlite`/`.lock` created).
fn assert_startup_conflict(dir: &Path, config_json: &Value, expected_tokens: &[&str]) {
    let text = config_json.to_string();
    let parsed = Config::from_json_str(&text, dir);
    let parse_err = parsed
        .expect_err(&format!("expected Config::from_json_str conflict for {text}"))
        .to_string();

    let cfg_path = dir.join("conflict.json");
    fs::write(&cfg_path, &text).unwrap();
    let loaded = Config::load(&cfg_path);
    let load_err =
        loaded.expect_err(&format!("expected Config::load conflict for {text}")).to_string();
    assert_eq!(parse_err, load_err, "Config::load and from_json_str must match");

    let before_files: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();

    let output = binary().arg("--config").arg(&cfg_path).arg("--check-config").output().unwrap();
    assert_eq!(output.status.code(), Some(2), "--check-config must exit 2 for {text}");
    assert!(output.stdout.is_empty(), "stdout must stay empty on --check-config error");
    let report: Value = serde_json::from_slice(&output.stderr).unwrap_or_else(|e| {
        panic!("stderr must be valid JSON: {e}; raw={:?}", String::from_utf8_lossy(&output.stderr))
    });
    assert_eq!(report["valid"], false);
    let cli_err = report["error"].as_str().expect("error string").to_string();
    assert_eq!(cli_err, parse_err, "--check-config error must match Config::from_json_str");

    for token in expected_tokens {
        assert!(parse_err.contains(token), "error {parse_err:?} must name {token:?} for {text}");
    }

    let after_files: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for file in &after_files {
        if !before_files.contains(file) {
            assert!(
                !file.ends_with(".sqlite") && !file.ends_with(".lock"),
                "--check-config must never create db/lock files; created {file}"
            );
        }
    }
}

#[test]
fn sc01_allow_writes_requires_non_empty_bound_scope() {
    let dir = tempfile::tempdir().unwrap();
    // Omitted scope
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "allow_writes": true}}}),
        &["scope"],
    );
    // Explicit null scope
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "allow_writes": true, "scope": null}}}),
        &["scope"],
    );
    // Empty string scope
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "allow_writes": true, "scope": ""}}}),
        &["scope"],
    );
    // Top-level allow_writes: true without any writable store
    assert_startup_conflict(
        dir.path(),
        &json!({"allow_writes": true, "stores": {"a": {"path": "a.sqlite"}}}),
        &["allow_writes"],
    );
}

#[test]
fn sc02_allow_writes_conflicts_with_read_only_scope_grant() {
    let dir = tempfile::tempdir().unwrap();
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {
                    "path": "a.sqlite",
                    "allow_writes": true,
                    "scope": {"read": ["alpha"]}
                }
            }
        }),
        &["scope"],
    );
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {
                    "path": "a.sqlite",
                    "allow_writes": true,
                    "scope": {"read": ["alpha"], "write": null}
                }
            }
        }),
        &["scope"],
    );
}

#[test]
fn sc03_read_only_store_rejects_write_grants_allowed_kinds_and_create_true() {
    let dir = tempfile::tempdir().unwrap();
    // create: true on read-only store
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "create": true}}}),
        &["create"],
    );
    // write grant in scope on read-only store
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {
                    "path": "a.sqlite",
                    "allow_writes": false,
                    "scope": {"read": ["alpha"], "write": "alpha"}
                }
            }
        }),
        &["scope"],
    );
    // allowed_kinds on read-only store
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {
                    "path": "a.sqlite",
                    "allowed_kinds": ["note"]
                }
            }
        }),
        &["allowed_kinds"],
    );
    // allowed_node_kinds / allowed_edge_kinds / allowed_collections on read-only store
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "allowed_node_kinds": ["note"]}}}),
        &["allowed_node_kinds"],
    );
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "allowed_edge_kinds": ["rel"]}}}),
        &["allowed_edge_kinds"],
    );
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "allowed_collections": ["ckpt"]}}}),
        &["allowed_collections"],
    );
}

#[test]
fn sc04_legacy_write_key_is_rejected_naming_offending_keys() {
    let dir = tempfile::tempdir().unwrap();
    assert_startup_conflict(dir.path(), &json!({"write": true}), &["write"]);
    assert_startup_conflict(dir.path(), &json!({"write": false}), &["write"]);
    assert_startup_conflict(
        dir.path(),
        &json!({"write": false, "allow_writes": false}),
        &["write", "allow_writes"],
    );
    assert_startup_conflict(
        dir.path(),
        &json!({"stores": {"a": {"path": "a.sqlite", "write": true}}}),
        &["write"],
    );
}

#[test]
fn sc05_roots_auto_discovery_rejects_write_enablement() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    assert_startup_conflict(
        dir.path(),
        &json!({"allow_writes": true, "roots": [{"path": "root"}]}),
        &["roots"],
    );
    assert_startup_conflict(
        dir.path(),
        &json!({"roots": [{"path": "root", "allow_writes": true}]}),
        &["roots"],
    );
}

#[test]
fn sc06_duplicate_canonical_path_aliases_are_rejected_for_writes_or_incompatible_policy() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("shared.sqlite");
    fs::write(&db, b"").unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&db, sub.join("alias.sqlite")).unwrap();

    // Two writable aliases to same existing canonical file (via .. traversal)
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {"path": "shared.sqlite", "allow_writes": true, "scope": "alpha"},
                "b": {"path": "sub/../shared.sqlite", "allow_writes": true, "scope": "alpha"}
            }
        }),
        &["stores"],
    );

    // One writable, one read-only alias to same canonical file (cross-scope/write bypass)
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {"path": "shared.sqlite", "allow_writes": true, "scope": "alpha"},
                "b": {"path": "sub/../shared.sqlite", "allow_writes": false, "scope": "beta"}
            }
        }),
        &["stores"],
    );

    // Not-yet-created `create: true` targets resolving via parent canonicalization
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {"path": "new.sqlite", "allow_writes": true, "scope": "alpha", "create": true},
                "b": {"path": "sub/../new.sqlite", "allow_writes": true, "scope": "alpha", "create": true}
            }
        }),
        &["stores"],
    );

    // Two read-only aliases with incompatible scope policies (via symlink on unix)
    #[cfg(unix)]
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {"path": "shared.sqlite", "scope": "alpha"},
                "b": {"path": "sub/alias.sqlite", "scope": "beta"}
            }
        }),
        &["stores"],
    );

    // Two read-only aliases with incompatible eager settings
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {"path": "shared.sqlite", "eager": true},
                "b": {"path": "sub/../shared.sqlite", "eager": false}
            }
        }),
        &["stores"],
    );
}

#[test]
fn sc07_multiple_eager_stores_conflict_with_max_open_stores_1() {
    let dir = tempfile::tempdir().unwrap();
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {"path": "a.sqlite", "eager": true},
                "b": {"path": "b.sqlite", "eager": true}
            }
        }),
        &["eager"],
    );
}

#[test]
fn sc08_malformed_or_contradictory_scope_policy_grammar_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        // Wildcard on string shorthand
        json!({"stores": {"a": {"path": "a.sqlite", "scope": "*"}}}),
        // Wildcard on write
        json!({"stores": {"a": {"path": "a.sqlite", "allow_writes": true, "scope": {"read": ["*"], "write": "*"}}}}),
        // Empty read list
        json!({"stores": {"a": {"path": "a.sqlite", "scope": {"read": []}}}}),
        // Duplicate read tokens
        json!({"stores": {"a": {"path": "a.sqlite", "scope": {"read": ["alpha", "alpha"]}}}}),
        // Write scope not in read scopes
        json!({"stores": {"a": {"path": "a.sqlite", "allow_writes": true, "scope": {"read": ["alpha"], "write": "beta"}}}}),
        // Control character / NUL
        json!({"stores": {"a": {"path": "a.sqlite", "scope": "bad\u{0000}scope"}}}),
        json!({"stores": {"a": {"path": "a.sqlite", "scope": "bad\x1escope"}}}),
        // Leading/trailing whitespace
        json!({"stores": {"a": {"path": "a.sqlite", "scope": " alpha "}}}),
        // Overlong token (> 128 bytes)
        json!({"stores": {"a": {"path": "a.sqlite", "scope": "x".repeat(129)}}}),
        // Unknown key inside structured scope
        json!({"stores": {"a": {"path": "a.sqlite", "scope": {"read": ["alpha"], "deny": ["beta"]}}}}),
    ];
    for case in &cases {
        assert_startup_conflict(dir.path(), case, &["scope"]);
    }
}

#[test]
fn sc09_cross_field_invariants_fail_fast() {
    let dir = tempfile::tempdir().unwrap();
    assert_startup_conflict(dir.path(), &json!({"default_store": "missing"}), &["default_store"]);
    assert_startup_conflict(
        dir.path(),
        &json!({"search_mode": "hybrid", "use_default_embedder": false}),
        &["search_mode"],
    );
    assert_startup_conflict(
        dir.path(),
        &json!({"call_deadline_ms": 2000, "run_limit_ms": 1999}),
        &["run_limit_ms"],
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sc10_embedded_register_engine_rejects_policy_conflicts_leaving_engine_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let db_ro = dir.path().join("ro.sqlite");
    let db_rw = dir.path().join("rw.sqlite");
    let db_unscoped = dir.path().join("unscoped.sqlite");

    let eng_ro = Arc::new(
        Engine::open(
            &db_ro,
            OpenOptions::default().with_scope_policy(ScopePolicy::read_only(["alpha"])),
        )
        .unwrap(),
    );
    let eng_rw = Arc::new(
        Engine::open(
            &db_rw,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap(),
    );
    let eng_unscoped = Arc::new(Engine::open(&db_unscoped, OpenOptions::default()).unwrap());

    let telemetry = dir.path().join("telemetry");
    let mut cfg = Config { telemetry_dir: Some(telemetry.clone()), ..Config::default() };
    cfg.stores.insert(
        "configured".to_string(),
        StoreEntry {
            path: dir.path().join("configured.sqlite"),
            create: false,
            eager: false,
            allow_writes: true,
            scope: Some(ScopePolicy::single("alpha")),
            sync_mode: None,
            wal_replication_mode: None,
            vector_retention: None,
            allowed_kinds: None,
            allowed_node_kinds: None,
            allowed_edge_kinds: None,
            allowed_collections: None,
        },
    );
    let adapter = Adapter::new(cfg).unwrap();

    // Colliding with configured filesystem stores[name] -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "configured",
            eng_unscoped.clone(),
            HostedStorePolicy::default(),
        )
        .unwrap_err();
    assert!(matches!(err, AdapterError::PolicyConflict(_)), "expected PolicyConflict, got {err:?}");

    // Read-only host engine registered with allow_writes: true -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "bad_ro_rw",
            eng_ro.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(matches!(err, AdapterError::PolicyConflict(_)), "got {err:?}");

    // Host engine bound to "alpha", policy asks for "beta" -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "bad_scope",
            eng_rw.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("beta")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(matches!(err, AdapterError::PolicyConflict(_)), "got {err:?}");

    // Unscoped host engine registered with allow_writes: true -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "bad_unscoped",
            eng_unscoped.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(matches!(err, AdapterError::PolicyConflict(_)), "got {err:?}");

    // Verify rejected registrations left engines completely untouched (no telemetry created)
    assert!(!telemetry.exists(), "rejected registrations must not touch hosted engines");

    // Matching write policy succeeds!
    adapter
        .register_engine_with_policy(
            "ok_rw",
            eng_rw.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                allowed_kinds: Some(vec!["note".to_string()]),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap();

    adapter.shutdown().await;
    eng_ro.close().unwrap();
    eng_rw.close().unwrap();
    eng_unscoped.close().unwrap();
}

#[test]
fn valid_read_only_and_read_write_scoped_configs_parse_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::from_json_str(
        &json!({
            "stores": {
                "ro_unscoped": {"path": "ro1.sqlite"},
                "ro_scoped": {"path": "ro2.sqlite", "scope": "alpha"},
                "rw_short": {
                    "path": "rw1.sqlite",
                    "allow_writes": true,
                    "scope": "alpha",
                    "create": true,
                    "allowed_kinds": ["note", "rel"],
                    "allowed_collections": ["checkpoints"]
                },
                "rw_struct": {
                    "path": "rw2.sqlite",
                    "allow_writes": true,
                    "scope": {"read": ["alpha", "shared"], "write": "alpha"},
                    "allowed_node_kinds": ["note"],
                    "allowed_edge_kinds": ["links"]
                }
            }
        })
        .to_string(),
        dir.path(),
    )
    .unwrap();
    assert!(!cfg.stores["ro_unscoped"].allow_writes);
    assert_eq!(cfg.stores["ro_unscoped"].scope, None);
    assert_eq!(cfg.stores["ro_scoped"].scope, Some(ScopePolicy::read_only(["alpha"])));
    assert!(cfg.stores["rw_short"].allow_writes);
    assert_eq!(cfg.stores["rw_short"].scope, Some(ScopePolicy::read_write(["alpha"], "alpha")));
    assert_eq!(
        cfg.stores["rw_struct"].scope,
        Some(ScopePolicy::read_write(["alpha", "shared"], "alpha"))
    );
}

#[test]
fn sync_mode_startup_conflicts_sc03_sc05_sc06_and_invalid_values() {
    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("root");
    fs::create_dir(&root_dir).unwrap();

    // Invalid string or wrong type fails fast at config parse
    for bad in [json!("off"), json!("FULL"), json!(2), json!(true), json!(null)] {
        assert_startup_conflict(
            dir.path(),
            &json!({
                "stores": {
                    "rw": {
                        "path": "rw.sqlite",
                        "allow_writes": true,
                        "scope": "alpha",
                        "sync_mode": bad
                    }
                }
            }),
            &["sync_mode"],
        );
    }

    // SC-03: explicit sync_mode (both "normal" and "full") on allow_writes: false fails fast
    for mode in ["normal", "full"] {
        assert_startup_conflict(
            dir.path(),
            &json!({
                "stores": {
                    "ro": {
                        "path": "ro.sqlite",
                        "allow_writes": false,
                        "sync_mode": mode
                    }
                }
            }),
            &["sync_mode"],
        );
    }

    // SC-05: sync_mode placed on roots entry fails fast
    assert_startup_conflict(
        dir.path(),
        &json!({
            "roots": [{"path": root_dir.to_string_lossy(), "sync_mode": "full"}]
        }),
        &["sync_mode"],
    );

    // SC-06: canonical aliases with conflicting sync_mode fail fast
    let db = dir.path().join("shared.sqlite");
    fs::write(&db, b"").unwrap();
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "a": {
                    "path": "shared.sqlite",
                    "allow_writes": true,
                    "scope": "alpha",
                    "sync_mode": "normal"
                },
                "b": {
                    "path": "./shared.sqlite",
                    "allow_writes": true,
                    "scope": "alpha",
                    "sync_mode": "full"
                }
            }
        }),
        &["stores"],
    );

    // Valid write-enabled stores accept "normal" and "full"
    let ok_cfg = Config::from_json_str(
        &json!({
            "stores": {
                "rw_normal": {
                    "path": "rw_normal.sqlite",
                    "allow_writes": true,
                    "scope": "alpha",
                    "sync_mode": "normal"
                },
                "rw_full": {
                    "path": "rw_full.sqlite",
                    "allow_writes": true,
                    "scope": "alpha",
                    "sync_mode": "full"
                }
            }
        })
        .to_string(),
        dir.path(),
    )
    .unwrap();
    assert_eq!(ok_cfg.stores["rw_normal"].sync_mode, Some(fathomdb_sdk::SyncMode::Normal));
    assert_eq!(ok_cfg.stores["rw_full"].sync_mode, Some(fathomdb_sdk::SyncMode::Full));
    assert_eq!(ok_cfg.resolve("rw_normal").unwrap().sync_mode, fathomdb_sdk::SyncMode::Normal);
    assert_eq!(ok_cfg.resolve("rw_full").unwrap().sync_mode, fathomdb_sdk::SyncMode::Full);
}

#[tokio::test(flavor = "multi_thread")]
async fn sc10_hosted_store_policy_validates_sync_mode_against_host_engine() {
    use fathomdb_sdk::SyncMode;

    let dir = tempfile::tempdir().unwrap();
    let db_normal = dir.path().join("host-normal.sqlite");
    let db_full = dir.path().join("host-full.sqlite");

    let eng_normal = Arc::new(
        Engine::open(
            &db_normal,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap(),
    );
    let eng_full = Arc::new(
        Engine::open(
            &db_full,
            OpenOptions::default()
                .with_scope_policy(ScopePolicy::single("alpha"))
                .with_sync_mode(SyncMode::Full),
        )
        .unwrap(),
    );

    let adapter = Adapter::new(Config::default()).unwrap();

    // Host engine opened with Normal, hosted policy asks for Full -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "mismatch_full",
            eng_normal.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                sync_mode: SyncMode::Full,
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(err, AdapterError::PolicyConflict(ref msg) if msg.contains("sync_mode")),
        "got {err:?}"
    );

    // Host engine opened with Full, hosted policy defaults to Normal -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "mismatch_normal",
            eng_full.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(err, AdapterError::PolicyConflict(ref msg) if msg.contains("sync_mode")),
        "got {err:?}"
    );

    // Read-only hosted policy with non-default SyncMode::Full -> PolicyConflict
    let err = adapter
        .register_engine_with_policy(
            "ro_full",
            eng_full.clone(),
            HostedStorePolicy {
                allow_writes: false,
                sync_mode: SyncMode::Full,
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(err, AdapterError::PolicyConflict(ref msg) if msg.contains("sync_mode")),
        "got {err:?}"
    );

    // Matching write-enabled SyncMode::Full succeeds!
    adapter
        .register_engine_with_policy(
            "ok_full",
            eng_full.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                sync_mode: SyncMode::Full,
                ..HostedStorePolicy::default()
            },
        )
        .unwrap();

    adapter.shutdown().await;
    eng_normal.close().unwrap();
    eng_full.close().unwrap();
}

#[test]
fn sc05_per_store_allow_writes_with_roots_fails_fast() {
    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("roots");
    fs::create_dir(&root_dir).unwrap();
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "rw": {
                    "path": "rw.sqlite",
                    "allow_writes": true,
                    "scope": "alpha"
                }
            },
            "roots": [{"path": "roots"}]
        }),
        &["roots"],
    );
}

#[test]
fn nit1_roots_rejects_coordination_and_wal_sidecar_suffixes() {
    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("roots");
    fs::create_dir(&root_dir).unwrap();
    for bad_suffix in
        [".lock", ".rlock", ".sqlite.rlock", ".sqlite-wal", "-wal", "-shm", "-journal"]
    {
        assert_startup_conflict(
            dir.path(),
            &json!({
                "roots": [{"path": "roots", "suffix": bad_suffix}]
            }),
            &["suffix"],
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sc10_rejects_open_readonly_host_engine_with_allow_writes_true() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ro-host.sqlite");
    {
        let init = Engine::open(
            &db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap();
        init.close().unwrap();
    }
    let ro_engine = Arc::new(
        Engine::open_readonly(
            &db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap(),
    );
    assert!(ro_engine.is_readonly());

    let adapter = Adapter::new(Config::default()).unwrap();
    let err = adapter
        .register_engine_with_policy(
            "bad_ro_engine",
            ro_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(err, AdapterError::PolicyConflict(_)),
        "expected SC-10 PolicyConflict, got {err:?}"
    );

    // Read-only hosted policy on open_readonly engine succeeds when telemetry_dir is None.
    adapter
        .register_engine_with_policy(
            "ok_ro_engine",
            ro_engine.clone(),
            HostedStorePolicy {
                allow_writes: false,
                scope: Some(ScopePolicy::read_only(["alpha"])),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap();

    adapter.shutdown().await;
    ro_engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sc05_hosted_allow_writes_rejected_when_roots_configured() {
    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("roots");
    fs::create_dir(&root_dir).unwrap();
    let db = dir.path().join("hosted_rw.sqlite");
    let engine = Arc::new(
        Engine::open(&db, OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")))
            .unwrap(),
    );

    let cfg = Config::from_json_str(
        &json!({
            "roots": [{"path": "roots"}]
        })
        .to_string(),
        dir.path(),
    )
    .unwrap();
    let adapter = Adapter::new(cfg).unwrap();

    let err = adapter
        .register_engine_with_policy(
            "rw_hosted",
            engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(err, AdapterError::PolicyConflict(ref msg) if msg.contains("SC-05")),
        "expected SC-05 PolicyConflict for writable hosted engine with roots, got: {err:?}"
    );

    // Host engine remains open and usable; read-only hosted registration still works.
    adapter
        .register_engine_with_policy(
            "ro_hosted",
            engine.clone(),
            HostedStorePolicy {
                allow_writes: false,
                scope: Some(ScopePolicy::read_only(["alpha"])),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap();

    adapter.shutdown().await;
    engine.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn sc11_telemetry_dir_forbids_any_readonly_configured_roots_or_hosted_store() {
    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("roots");
    fs::create_dir(&root_dir).unwrap();

    // 1. Configured read-only store + telemetry_dir -> InvalidConfig (SC-11)
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {"ro": {"path": "ro.sqlite"}},
            "telemetry_dir": "telemetry"
        }),
        &["telemetry_dir", "SC-11"],
    );

    // 2. Mixed writable + read-only stores + telemetry_dir -> InvalidConfig (SC-11)
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "rw": {"path": "rw.sqlite", "allow_writes": true, "scope": "alpha"},
                "ro": {"path": "ro.sqlite"}
            },
            "telemetry_dir": "telemetry"
        }),
        &["telemetry_dir", "SC-11"],
    );

    // 3. roots + telemetry_dir -> InvalidConfig (SC-11)
    assert_startup_conflict(
        dir.path(),
        &json!({
            "roots": [{"path": "roots"}],
            "telemetry_dir": "telemetry"
        }),
        &["telemetry_dir", "SC-11"],
    );

    // 4. Empty stores/roots + telemetry_dir succeeds in host-only mode, but
    //    registering any RO policy OR open_readonly engine fails with PolicyConflict (SC-11)
    //    without creating telemetry files.
    let telemetry = dir.path().join("telemetry");
    let cfg = Config { telemetry_dir: Some(telemetry.clone()), ..Config::default() };
    let adapter = Adapter::new(cfg).unwrap();

    let db = dir.path().join("host.sqlite");
    let rw_eng = Arc::new(
        Engine::open(&db, OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")))
            .unwrap(),
    );
    let ro_eng = Arc::new(
        Engine::open_readonly(
            &db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("alpha")),
        )
        .unwrap(),
    );

    let err_default_ro = adapter.register_engine("ro_default", rw_eng.clone()).unwrap_err();
    assert!(
        matches!(err_default_ro, AdapterError::PolicyConflict(_)),
        "register_engine (allow_writes=false) with telemetry_dir must fail SC-11: {err_default_ro:?}"
    );
    let err_ro_engine = adapter
        .register_engine_with_policy(
            "ro_handle",
            ro_eng.clone(),
            HostedStorePolicy {
                allow_writes: false,
                scope: Some(ScopePolicy::read_only(["alpha"])),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(err_ro_engine, AdapterError::PolicyConflict(_)),
        "open_readonly engine with telemetry_dir must fail SC-11: {err_ro_engine:?}"
    );
    assert!(!telemetry.exists(), "SC-11 rejections must not touch engines or create telemetry");

    // Writable scoped engine with allow_writes: true succeeds under telemetry_dir!
    adapter
        .register_engine_with_policy(
            "ok_rw",
            rw_eng.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap();

    adapter.shutdown().await;
    ro_eng.close().unwrap();
    rw_eng.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn s40_wal_replication_mode_sc03_sc05_sc06_sc09_and_sc10_matrix() {
    use fathomdb_sdk::{EngineConfig, PhysicalErasurePolicy, WalReplicationMode};

    let dir = tempfile::tempdir().unwrap();
    let root_dir = dir.path().join("roots");
    fs::create_dir(&root_dir).unwrap();

    // SC-03: wal_replication_mode on allow_writes: false store rejected.
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "ro": {"path": "ro.sqlite", "wal_replication_mode": "external_litestream"}
            }
        }),
        &["wal_replication_mode", "allow_writes"],
    );

    // SC-05: wal_replication_mode on roots entry rejected.
    assert_startup_conflict(
        dir.path(),
        &json!({
            "roots": [{"path": "roots", "wal_replication_mode": "standard"}]
        }),
        &["roots[0].wal_replication_mode"],
    );

    // SC-09: allow_writes + create + external_litestream rejected.
    assert_startup_conflict(
        dir.path(),
        &json!({
            "stores": {
                "ls": {
                    "path": "ls.sqlite",
                    "allow_writes": true,
                    "create": true,
                    "scope": "alpha",
                    "wal_replication_mode": "external_litestream"
                }
            }
        }),
        &["wal_replication_mode", "create"],
    );

    // SC-06: hand-built duplicate alias differing in wal_replication_mode rejected.
    let mut alias_cfg = Config::default();
    let shared_path = dir.path().join("shared.sqlite");
    alias_cfg.stores.insert(
        "a".into(),
        StoreEntry {
            path: shared_path.clone(),
            create: false,
            eager: false,
            allow_writes: false,
            scope: None,
            sync_mode: None,
            wal_replication_mode: None,
            vector_retention: None,
            allowed_kinds: None,
            allowed_node_kinds: None,
            allowed_edge_kinds: None,
            allowed_collections: None,
        },
    );
    alias_cfg.stores.insert(
        "b".into(),
        StoreEntry {
            path: shared_path,
            create: false,
            eager: false,
            allow_writes: false,
            scope: None,
            sync_mode: None,
            wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
            vector_retention: None,
            allowed_kinds: None,
            allowed_node_kinds: None,
            allowed_edge_kinds: None,
            allowed_collections: None,
        },
    );
    assert!(alias_cfg.validate().is_err());

    // SC-10 hosted parity:
    // Create an ExternalLitestream + ExplicitMaintenance scoped writer engine.
    let db = dir.path().join("hosted-ls.sqlite");
    let mut open_cfg = EngineConfig::default()
        .with_scope_policy(ScopePolicy::single("alpha"))
        .with_wal_replication_mode(WalReplicationMode::ExternalLitestream);
    open_cfg.physical_erasure_policy = Some(PhysicalErasurePolicy::ExplicitMaintenance);
    let ls_engine = Arc::new(
        Engine::open(&db, OpenOptions::default().with_config(open_cfg))
            .expect("open ExternalLitestream hosted engine"),
    );

    let adapter = Adapter::new(Config::default()).unwrap();

    // (a) allow_writes: false + wal_replication_mode: None (including Adapter::register_engine)
    //     MUST admit an ExternalLitestream hosted engine cleanly (MR-004 RO preservation)!
    adapter
        .register_engine("ro_default", ls_engine.clone())
        .expect("RO register_engine must admit ExternalLitestream");

    // (b) allow_writes: false + explicit Some(wal_replication_mode) -> SC-03 PolicyConflict.
    let err_ro_explicit = adapter
        .register_engine_with_policy(
            "ro_explicit",
            ls_engine.clone(),
            HostedStorePolicy::default()
                .with_wal_replication_mode(WalReplicationMode::ExternalLitestream),
        )
        .unwrap_err();
    assert!(matches!(err_ro_explicit, AdapterError::PolicyConflict(_)), "{err_ro_explicit:?}");

    // (c) allow_writes: true + omitted (defaults Standard) vs ExternalLitestream host -> SC-10 PolicyConflict.
    let err_rw_mismatch = adapter
        .register_engine_with_policy(
            "rw_mismatch",
            ls_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            },
        )
        .unwrap_err();
    assert!(matches!(err_rw_mismatch, AdapterError::PolicyConflict(_)), "{err_rw_mismatch:?}");

    // (d) allow_writes: true + matching with_wal_replication_mode(ExternalLitestream) -> succeeds!
    adapter
        .register_engine_with_policy(
            "rw_match",
            ls_engine.clone(),
            HostedStorePolicy {
                allow_writes: true,
                scope: Some(ScopePolicy::single("alpha")),
                ..HostedStorePolicy::default()
            }
            .with_wal_replication_mode(WalReplicationMode::ExternalLitestream),
        )
        .expect("matching writable ExternalLitestream hosted policy must succeed");

    adapter.shutdown().await;
    ls_engine.close().unwrap();
}

#[cfg(unix)]
#[test]
fn s58_p1_4_symlink_parent_traversal_and_dangling_leaf_alias_rejected() {
    use fathomdb_mcp::config::Root;
    use fathomdb_sdk::{InitialState, PreparedWrite, SourceId};
    use std::os::unix::fs::symlink;

    let make_entry = |path: std::path::PathBuf,
                      allow_writes: bool,
                      create: bool,
                      scope: Option<ScopePolicy>| StoreEntry {
        path,
        create,
        eager: false,
        allow_writes,
        scope,
        sync_mode: None,
        wal_replication_mode: None,
        vector_retention: None,
        allowed_kinds: None,
        allowed_node_kinds: None,
        allowed_edge_kinds: None,
        allowed_collections: None,
    };

    let dir = tempfile::tempdir().unwrap();
    let real_sub = dir.path().join("real").join("sub");
    fs::create_dir_all(&real_sub).unwrap();
    let scoped_db = real_sub.join("scoped.sqlite");
    {
        let engine = Engine::open(&scoped_db, OpenOptions::default()).unwrap();
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".to_string(),
                body: "default secret body".to_string(),
                source_id: SourceId::new("seed").unwrap(),
                logical_id: Some("secret:default".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine.close().unwrap();
        let engine_a = Engine::open(
            &scoped_db,
            OpenOptions::default().with_scope_policy(ScopePolicy::single("tenant-a")),
        )
        .unwrap();
        engine_a
            .write(&[PreparedWrite::Node {
                kind: "note".to_string(),
                body: "tenant-a visible body".to_string(),
                source_id: SourceId::new("seed").unwrap(),
                logical_id: Some("doc:a".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        engine_a.close().unwrap();
    }

    let link = dir.path().join("link");
    symlink(&real_sub, &link).unwrap();

    // Case A: `<tmp>/link/../sub/scoped.sqlite` resolves via OS symlink traversal to
    // `<tmp>/real/sub/scoped.sqlite`. Pairing it as an explicit scoped store alongside a
    // `roots` directory containing `<tmp>/real/sub` MUST fail `SC-06` and suppress `"scoped"`.
    let mut cfg = Config::default();
    cfg.stores.insert(
        "tenant".to_string(),
        make_entry(
            link.join("..").join("sub").join("scoped.sqlite"),
            false,
            false,
            Some(ScopePolicy::read_only(["tenant-a"])),
        ),
    );
    cfg.roots.push(Root { path: real_sub.clone(), suffix: ".sqlite".to_string() });
    let err = cfg.validate().expect_err(
        "P1-4: symlink/.. traversal alias against root-discovered store must fail SC-06",
    );
    assert!(
        err.to_string().contains("same database file"),
        "expected SC-06 same-database-file error, got: {err}"
    );
    assert!(
        cfg.resolve("scoped").is_err(),
        "P1-4: conflicting root candidate must be suppressed by resolve()"
    );
    assert!(
        !cfg.addressable_names().contains(&"scoped".to_string()),
        "P1-4: conflicting root candidate must be suppressed by addressable_names()"
    );

    // Case B: Dangling leaf symlink `dangling.sqlite -> real/sub/future.sqlite` under `create: true`.
    let future_db = real_sub.join("future.sqlite");
    let dangling = dir.path().join("dangling.sqlite");
    symlink(&future_db, &dangling).unwrap();
    let mut cfg_dangling = Config::default();
    cfg_dangling.stores.insert(
        "a".to_string(),
        make_entry(dangling, true, true, Some(ScopePolicy::single("alpha"))),
    );
    cfg_dangling.stores.insert(
        "b".to_string(),
        make_entry(future_db.clone(), true, true, Some(ScopePolicy::single("alpha"))),
    );
    assert!(
        cfg_dangling.validate().is_err(),
        "P1-4: dangling leaf symlink alias under create: true must fail SC-06"
    );

    // Case C: Non-existent intermediate `missing/..` tail folding.
    let mut cfg_missing_tail = Config::default();
    cfg_missing_tail.stores.insert(
        "a".to_string(),
        make_entry(
            link.join("missing").join("..").join("future.sqlite"),
            true,
            true,
            Some(ScopePolicy::single("alpha")),
        ),
    );
    cfg_missing_tail.stores.insert(
        "b".to_string(),
        make_entry(future_db, true, true, Some(ScopePolicy::single("alpha"))),
    );
    assert!(
        cfg_missing_tail.validate().is_err(),
        "P1-4: symlink + missing/.. tail alias under create: true must fail SC-06"
    );

    // Case D: Symlink loop (`ELOOP`) must fail closed rather than bypassing SC-06.
    let loop_a = dir.path().join("loop_a.sqlite");
    let loop_b = dir.path().join("loop_b.sqlite");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();
    let mut cfg_loop = Config::default();
    cfg_loop.stores.insert("loopy".to_string(), make_entry(loop_a, false, false, None));
    assert!(
        cfg_loop.validate().is_err(),
        "P1-4: symlink loop (ELOOP) must fail closed in Config::validate()"
    );

    // Case E: Bare relative path vs absolute `<cwd>/<name>` must canonicalize identically.
    let cwd = std::env::current_dir().unwrap();
    let rel_name = "s58-relative-alias-nonexistent.sqlite";
    let mut cfg_rel = Config::default();
    cfg_rel.stores.insert(
        "a".to_string(),
        make_entry(
            std::path::PathBuf::from(rel_name),
            true,
            true,
            Some(ScopePolicy::single("alpha")),
        ),
    );
    cfg_rel.stores.insert(
        "b".to_string(),
        make_entry(cwd.join(rel_name), true, true, Some(ScopePolicy::single("alpha"))),
    );
    assert!(
        cfg_rel.validate().is_err(),
        "P1-4: bare relative filename vs absolute cwd path must fail SC-06"
    );
}

#[test]
fn s58_p2_4_programmatic_config_validate_rejects_invalid_root_suffixes() {
    use fathomdb_mcp::config::{Config, Root};
    use fathomdb_mcp::Adapter;

    let dir = tempfile::tempdir().unwrap();
    let invalid_suffixes = [
        "",
        "../.lock",
        "sub/x.sqlite",
        "sub\\x.sqlite",
        "a..b.sqlite",
        ".lock",
        ".rlock",
        "-wal",
        "-shm",
        "-journal",
    ];
    for suffix in invalid_suffixes {
        let mut cfg = Config::default();
        cfg.roots.push(Root { path: dir.path().to_path_buf(), suffix: suffix.to_string() });
        assert!(
            cfg.validate().is_err(),
            "P2-04: Config::validate() must reject invalid root suffix {suffix:?}"
        );
        assert!(
            Adapter::new(cfg).is_err(),
            "P2-04: Adapter::new() must reject invalid root suffix {suffix:?}"
        );
    }
}
