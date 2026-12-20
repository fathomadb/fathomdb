//! Addressable stores (design §9 order 4b): per-store answers, listing
//! without paths, no creation without permission, per-store handles, name
//! rejection, roots, and embedded mode with host engines. MR-004.1,
//! MR-005.1/.2/.3/.5/.6.

mod common;

use std::sync::Arc;

use common::{connect, node, Fixture, Harness};
use fathomdb_mcp::Adapter;
use fathomdb_sdk::{Engine, OpenOptions};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn each_store_returns_only_its_own_records() {
    let fixture = Fixture::new();
    for (file, id) in [("a.sqlite", "note:a"), ("b.sqlite", "note:b"), ("c.sqlite", "note:c")] {
        fixture.store(file, vec![node(id, "note", "shared river crossing words")]);
    }
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite"}, "b": {"path": "b.sqlite"}, "c": {"path": "c.sqlite"}}
    })))
    .await;
    for store in ["a", "b", "c"] {
        let found = harness.ok("search", json!({"store": store, "query": "river"})).await;
        assert_eq!(found["store"], store);
        assert_eq!(common::refs(&found), vec![format!("l:note:{store}")], "{found}");
        for other in ["a", "b", "c"].into_iter().filter(|other| *other != store) {
            let fetched = harness
                .ok("fetch", json!({"store": store, "refs": [format!("l:note:{other}")]}))
                .await;
            assert_eq!(fetched["items"][0]["error"]["class"], "not_found");
        }
    }
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_listing_names_every_store_with_its_state_and_no_paths() {
    let fixture = Fixture::new();
    fixture.store("a.sqlite", vec![node("note:a", "note", "alpha")]);
    std::fs::create_dir(fixture.path("root")).unwrap();
    fixture.store("root/r1.sqlite", vec![]);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite"}},
        "roots": [{"path": "root"}],
        "default_store": "a"
    })))
    .await;
    harness.ok("orient", json!({"store": "a"})).await;
    let listed = harness.ok("list_stores", json!({})).await;
    assert_eq!(
        listed["stores"],
        json!([
            {"name": "a", "open": true, "readiness": "ready", "default": true},
            {"name": "r1", "open": false, "readiness": "closed", "default": false}
        ])
    );
    let text = serde_json::to_string(&listed).unwrap();
    let root = fixture.dir.path().to_string_lossy().to_string();
    assert!(!text.contains(&root) && !text.contains(".sqlite"), "no paths: {text}");
    let rooted = harness.ok("orient", json!({"store": "r1"})).await;
    assert_eq!(rooted["store"], "r1");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_created_only_where_the_registry_allows_it() {
    let fixture = Fixture::new();
    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "fixed": {"path": "fixed.sqlite"},
            "growable": {"path": "growable.sqlite", "allow_writes": true, "scope": "alpha", "create": true}
        }
    })))
    .await;
    let error = harness.err("orient", json!({"store": "fixed"})).await;
    assert_eq!(error["class"], "unavailable");
    assert_eq!(error["code"], "missing_file");
    assert!(!fixture.path("fixed.sqlite").exists(), "MR-005.5");
    harness.ok("orient", json!({"store": "growable"})).await;
    assert!(fixture.path("growable.sqlite").exists());
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn names_outside_the_registry_are_rejected_without_touching_files() {
    let fixture = Fixture::new();
    fixture.store("a.sqlite", vec![node("note:a", "note", "alpha")]);
    std::fs::create_dir(fixture.path("root")).unwrap();
    let harness = Harness::start(fixture.config(json!({
        "stores": {"alpha": {"path": "a.sqlite"}},
        "roots": [{"path": "root"}]
    })))
    .await;
    let outside = fixture.path("a.sqlite").to_string_lossy().to_string();
    for name in ["../a", "..", "/etc/passwd", outside.as_str(), "root/a", "a\\b"] {
        let error = harness.err("search", json!({"store": name, "query": "alpha"})).await;
        assert_eq!(error["class"], "invalid_request", "{name}: {error}");
        assert_eq!(error["code"], "bad_store_name", "{name}: {error}");
        assert!(error.get("candidates").is_none());
    }
    let error = harness.err("search", json!({"store": "alpah", "query": "alpha"})).await;
    assert_eq!(error["code"], "unknown_store");
    assert_eq!(error["candidates"], json!(["alpha"]));
    let error = harness.err("use_store", json!({"store": "../a"})).await;
    assert_eq!(error["code"], "bad_store_name");
    let entries: Vec<_> = std::fs::read_dir(fixture.path("root")).unwrap().collect();
    assert!(entries.is_empty(), "MR-005.3: nothing created");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn handles_from_one_store_are_rejected_on_another() {
    let fixture = Fixture::new();
    // Distinct bodies: search deduplicates hits on body.
    let many: Vec<_> = (0..5)
        .map(|i| node(&format!("note:{i}"), "note", &format!("river words number {i}")))
        .collect();
    fixture.store("a.sqlite", many.clone());
    fixture.store("b.sqlite", many);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite"}, "b": {"path": "b.sqlite"}},
        "idle_timeout_secs": 0
    })))
    .await;
    let page = harness.ok("search", json!({"store": "a", "query": "river", "limit": 2})).await;
    let continuation = page["continuation"].as_str().expect("continuation").to_string();
    let response_id = page["response_id"].as_str().unwrap().to_string();
    let error = harness.err("search", json!({"store": "b", "continuation": continuation})).await;
    assert_eq!(error["class"], "invalid_request");
    assert_eq!(error["code"], "stale_handle", "MR-005.6: {error}");
    let error = harness
        .err("feedback", json!({"store": "b", "response_id": response_id, "used": ["l:note:0"]}))
        .await;
    assert_eq!(error["class"], "invalid_request");
    assert_eq!(error["code"], "wrong_store", "MR-024.5: {error}");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn use_store_sets_the_session_default_per_connection() {
    let fixture = Fixture::new();
    fixture.store("a.sqlite", vec![node("note:a", "note", "alpha river")]);
    fixture.store("b.sqlite", vec![node("note:b", "note", "beta river")]);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite"}, "b": {"path": "b.sqlite"}}
    })))
    .await;
    let error = harness.err("search", json!({"query": "river"})).await;
    assert_eq!(error["code"], "bad_argument", "no store and no default: {error}");
    assert_eq!(harness.ok("use_store", json!({"store": "b"})).await, json!({"store": "b"}));
    let found = harness.ok("search", json!({"query": "river"})).await;
    assert_eq!(found["store"], "b");
    let other = connect(&harness.adapter).await;
    let error = common::err(&other, "search", json!({"query": "river"})).await;
    assert_eq!(error["code"], "bad_argument", "the default is per session");
    let _ = other.cancel().await;
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn embedded_mode_serves_host_engines_without_a_second_open() {
    let fixture = Fixture::new();
    fixture.store("one.sqlite", vec![node("note:1", "note", "first host river")]);
    fixture.store("two.sqlite", vec![node("note:2", "note", "second host river")]);
    let one = Arc::new(Engine::open(fixture.path("one.sqlite"), OpenOptions::default()).unwrap());
    let two = Arc::new(Engine::open(fixture.path("two.sqlite"), OpenOptions::default()).unwrap());
    let adapter = Adapter::new(common::structured_config()).unwrap();
    adapter.register_engine("one", one.clone()).unwrap();
    adapter.register_engine("two", two.clone()).unwrap();
    assert!(adapter.register_engine("one", one.clone()).is_err(), "duplicate names refused");
    assert!(adapter.register_engine("../x", one.clone()).is_err(), "bad names refused");
    let client = connect(&adapter).await;
    // A second `Engine::open` of either file in this process would fail with
    // DatabaseLocked, so these answers prove the host engines were used.
    let first = common::ok(&client, "search", json!({"store": "one", "query": "river"})).await;
    assert_eq!(common::refs(&first), vec!["l:note:1"]);
    let second = common::ok(&client, "search", json!({"store": "two", "query": "river"})).await;
    assert_eq!(common::refs(&second), vec!["l:note:2"]);
    assert_eq!(first["epoch"], 1);
    let listed = common::ok(&client, "list_stores", json!({})).await;
    assert_eq!(listed["stores"].as_array().unwrap().len(), 2);
    let _ = client.cancel().await;
    adapter.shutdown().await;
    // The host still owns its engines after the adapter shuts down.
    assert!(one.search_text_only("river", Default::default()).is_ok());
    one.close().unwrap();
    two.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn embedded_continuations_are_marked_inexact() {
    let fixture = Fixture::new();
    let writes: Vec<_> =
        (0..4).map(|i| node(&format!("note:{i}"), "note", &format!("host river {i}"))).collect();
    fixture.store("one.sqlite", writes);
    let one = Arc::new(Engine::open(fixture.path("one.sqlite"), OpenOptions::default()).unwrap());
    let adapter = Adapter::new(common::structured_config()).unwrap();
    adapter.register_engine("one", one.clone()).unwrap();
    let client = connect(&adapter).await;
    let page =
        common::ok(&client, "search", json!({"store": "one", "query": "river", "limit": 2})).await;
    assert!(page["continuation"].is_string());
    // The host may write between pages (interface §5).
    assert_eq!(page["continuation_exact"], false);
    let _ = client.cancel().await;
    adapter.shutdown().await;
    one.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_duplicate_registration_leaves_the_hosts_telemetry_sink_alone() {
    let fixture = Fixture::new();
    fixture.scoped_store(
        "one.sqlite",
        "alpha",
        vec![node("note:1", "note", "alpha river"), node("note:2", "note", "beta river")],
    );
    let one = Arc::new(
        Engine::open(
            fixture.path("one.sqlite"),
            OpenOptions::default().with_scope_policy(fathomdb_sdk::ScopePolicy::single("alpha")),
        )
        .unwrap(),
    );
    let policy = fathomdb_mcp::HostedStorePolicy {
        allow_writes: true,
        scope: Some(fathomdb_sdk::ScopePolicy::single("alpha")),
        ..fathomdb_mcp::HostedStorePolicy::default()
    };
    let adapter = Adapter::new(fixture.config(json!({"telemetry_dir": "telemetry"}))).unwrap();
    adapter.register_engine_with_policy("one", one.clone(), policy.clone()).unwrap();
    let client = connect(&adapter).await;
    let first =
        common::ok(&client, "search", json!({"store": "one", "query": "alpha", "mode": "hybrid"}))
            .await;
    assert!(
        adapter.register_engine_with_policy("one", one.clone(), policy).is_err(),
        "duplicate refused"
    );
    let second =
        common::ok(&client, "search", json!({"store": "one", "query": "beta", "mode": "hybrid"}))
            .await;
    let recorded = common::ok(
        &client,
        "feedback",
        json!({"store": "one", "response_id": first["response_id"], "used": ["l:note:1"]}),
    )
    .await;
    assert_eq!(recorded["status"], "recorded");
    let sink = fixture.path("telemetry").join(format!("one.{}.1.jsonl", std::process::id()));
    let records: Vec<serde_json::Value> = std::fs::read_to_string(&sink)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ids: Vec<&str> = records
        .iter()
        .filter(|record| record["type"] == "event")
        .map(|record| record["query_id"].as_str().unwrap())
        .collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "the rejected call restarted the sink: {ids:?}");
    // The feedback joins the first search's capture event, not the second's.
    let label = records.iter().find(|record| record["type"] == "feedback").unwrap();
    let event = records
        .iter()
        .find(|record| record["type"] == "event" && record["query_id"] == label["query_id"])
        .unwrap();
    assert_eq!(event["result_stable_ids"], json!(common::refs(&first)));
    assert_ne!(common::refs(&first), common::refs(&second));
    let _ = client.cancel().await;
    adapter.shutdown().await;
    one.close().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_refuses_schema_39_store_without_migrating_current_only() {
    let fixture = Fixture::new();
    let golden_v39 = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.32-schema39.sqlite");
    let store_path = fixture.path("legacy39.sqlite");
    std::fs::copy(&golden_v39, &store_path).unwrap();
    let bytes_before = std::fs::read(&store_path).unwrap();

    let harness = Harness::start(fixture.config(json!({
        "stores": {"legacy": {"path": "legacy39.sqlite"}}
    })))
    .await;
    let err = harness.err("search", json!({"store": "legacy", "query": "alpha"})).await;
    assert_eq!(err["class"], "unavailable", "MCP refusal envelope: {err}");
    assert_eq!(err["code"], "migration_refused", "MCP refusal envelope: {err}");
    assert_eq!(err["detail"], "IncompatibleSchemaVersionError", "MCP refusal envelope: {err}");
    harness.shutdown().await;

    assert_eq!(
        std::fs::read(&store_path).unwrap(),
        bytes_before,
        "MCP refusal must leave Schema-39 store byte-identical"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_refuses_schema_40_store_without_migrating_current_only() {
    let fixture = Fixture::new();
    let golden_v40 = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../dev/fixtures/golden-0.8.35-schema40.sqlite");
    let store_path = fixture.path("legacy40.sqlite");
    std::fs::copy(&golden_v40, &store_path).unwrap();
    let bytes_before = std::fs::read(&store_path).unwrap();

    let harness = Harness::start(fixture.config(json!({
        "stores": {"legacy": {"path": "legacy40.sqlite"}}
    })))
    .await;
    let err = harness.err("search", json!({"store": "legacy", "query": "alpha"})).await;
    assert_eq!(err["class"], "unavailable", "MCP refusal envelope: {err}");
    assert_eq!(err["code"], "migration_refused", "MCP refusal envelope: {err}");
    assert_eq!(err["detail"], "IncompatibleSchemaVersionError", "MCP refusal envelope: {err}");
    assert!(
        err["remedy"].as_str().is_some_and(|remedy| remedy.contains("fathomdb migrate")),
        "MCP migration_refused remedy must direct operator to fathomdb migrate: {err}"
    );
    harness.shutdown().await;

    assert_eq!(
        std::fs::read(&store_path).unwrap(),
        bytes_before,
        "MCP refusal must leave Schema-40 store byte-identical"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sc06_post_startup_root_file_colliding_with_scoped_store_is_hidden_and_refused() {
    let fixture = Fixture::new();
    let roots_dir = fixture.path("roots");
    std::fs::create_dir(&roots_dir).unwrap();
    let target = roots_dir.join("alias.sqlite");

    // Start adapter BEFORE `alias.sqlite` exists on disk: explicit store "scoped"
    // points to `roots/alias.sqlite` with `scope: "alpha"`.
    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "scoped": {"path": "roots/alias.sqlite", "scope": "alpha"}
        },
        "roots": [{"path": "roots"}]
    })))
    .await;

    // External process creates `roots/alias.sqlite` after startup!
    fixture.scoped_store(
        "roots/alias.sqlite",
        "alpha",
        vec![node("note:secret", "note", "scoped alpha secret")],
    );
    assert!(target.is_file());

    // Dynamic SC-06: `alias` must NOT appear in `list_stores` and MUST fail closed on resolve/search.
    let listed = harness.ok("list_stores", json!({})).await;
    let names: Vec<&str> =
        listed["stores"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["scoped"], "colliding root alias must be omitted: {names:?}");

    let err = harness.err("search", json!({"store": "alias", "query": "secret"})).await;
    assert_eq!(err["class"], "invalid_request");
    assert_eq!(err["code"], "unknown_store");

    // Explicit scoped store remains usable under its configured scope.
    let found = harness.ok("search", json!({"store": "scoped", "query": "secret"})).await;
    assert_eq!(found["results"][0]["ref"], "l:note:secret");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nit1_roots_directory_skips_rlock_and_lock_sidecar_files() {
    let fixture = Fixture::new();
    let roots_dir = fixture.path("roots");
    std::fs::create_dir(&roots_dir).unwrap();
    fixture.store("roots/alpha.sqlite", vec![node("note:1", "note", "alpha river")]);
    // Create coordination sidecars inside the root directory.
    std::fs::write(roots_dir.join("alpha.sqlite.rlock"), b"").unwrap();
    std::fs::write(roots_dir.join("alpha.sqlite.lock"), b"123\n").unwrap();
    // Even with a custom suffix that could otherwise match a sidecar-like name,
    // sidecar files must never surface as addressable stores.
    let harness = Harness::start(fixture.config(json!({
        "roots": [{"path": "roots"}]
    })))
    .await;
    let listed = harness.ok("list_stores", json!({})).await;
    let names: Vec<&str> =
        listed["stores"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, vec!["alpha"]);
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sc06_multi_root_conflict_shadows_later_root_in_list_and_resolve() {
    let fixture = Fixture::new();
    let root1 = fixture.path("root1");
    let root2 = fixture.path("root2");
    std::fs::create_dir(&root1).unwrap();
    std::fs::create_dir(&root2).unwrap();

    // `root2/foo.sqlite` is a valid non-conflicting store; `root1/foo.sqlite`
    // does not exist yet at startup, while explicit store "scoped" targets it.
    fixture.store("root2/foo.sqlite", vec![node("r2:1", "note", "root2 fallback body")]);

    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "scoped": {"path": "root1/foo.sqlite", "scope": "alpha"}
        },
        "roots": [{"path": "root1"}, {"path": "root2"}]
    })))
    .await;

    // Now materialize `root1/foo.sqlite` so root1 shadows root2 for name "foo"
    // AND conflicts with explicit "scoped" (SC-06).
    fixture.scoped_store("root1/foo.sqlite", "alpha", vec![node("r1:1", "note", "root1 secret")]);

    // Both `list_stores` (addressable_names) AND `resolve` must block "foo" consistently!
    let listed = harness.ok("list_stores", json!({})).await;
    let names: Vec<&str> =
        listed["stores"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        vec!["scoped"],
        "conflicting root1/foo.sqlite must shadow root2/foo.sqlite in list_stores too: {names:?}"
    );

    let err = harness.err("search", json!({"store": "foo", "query": "body"})).await;
    assert_eq!(err["class"], "invalid_request");
    assert_eq!(err["code"], "unknown_store");

    harness.shutdown().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn sc06_idle_closed_root_replaced_with_symlink_fails_closed_on_reopen() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let root_dir = fixture.path("roots");
    std::fs::create_dir(&root_dir).unwrap();
    let root_db = root_dir.join("leaf.sqlite");
    let external_db = fixture.store("external.sqlite", vec![node("ext:1", "note", "outside root")]);
    fixture.store("roots/leaf.sqlite", vec![node("leaf:1", "note", "inside root")]);

    let harness = Harness::start(fixture.config(json!({
        "roots": [{"path": "roots"}],
        "idle_timeout_secs": 1
    })))
    .await;

    // Initial open populates the cached slot in Registry.
    let first = harness.ok("search", json!({"store": "leaf", "query": "inside"})).await;
    assert_eq!(first["results"][0]["ref"], "l:leaf:1");

    // Wait for idle close.
    assert!(
        common::wait_for_readiness(
            &harness.client,
            "leaf",
            "closed",
            std::time::Duration::from_secs(5),
        )
        .await,
        "leaf root store must idle-close"
    );

    // Replace the regular file with a symlink pointing outside the root.
    std::fs::remove_file(&root_db).unwrap();
    symlink(&external_db, &root_db).unwrap();

    // Reopening the cached slot must fail closed (never follow the symlink!).
    let err = harness.err("search", json!({"store": "leaf", "query": "outside"})).await;
    assert_eq!(err["class"], "invalid_request", "symlinked root reopen must fail closed: {err}");
    assert_eq!(err["code"], "unknown_store", "{err}");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn managed_external_litestream_opens_explicit_store_and_refuses_autonomous_store() {
    use fathomdb_sdk::{Engine, EngineConfig, OpenOptions, PhysicalErasurePolicy};

    let fixture = Fixture::new();
    let explicit_db = fixture.path("explicit.sqlite");
    let auto_db = fixture.path("auto.sqlite");

    // Pre-provision one ExplicitMaintenance store and one Autonomous store.
    {
        let cfg = EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
            ..EngineConfig::default()
        };
        let e = Engine::open(&explicit_db, OpenOptions::default().with_config(cfg)).unwrap();
        e.close().unwrap();
    }
    {
        let e = Engine::open(&auto_db, OpenOptions::default()).unwrap();
        e.close().unwrap();
    }

    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "good": {
                "path": "explicit.sqlite",
                "allow_writes": true,
                "scope": "alpha",
                "wal_replication_mode": "external_litestream"
            },
            "bad": {
                "path": "auto.sqlite",
                "allow_writes": true,
                "scope": "alpha",
                "wal_replication_mode": "external_litestream"
            }
        }
    })))
    .await;

    // ExplicitMaintenance store opens cleanly under managed external_litestream.
    let res = harness.ok("search", json!({"store": "good", "query": "anything"})).await;
    assert!(res.get("results").is_some(), "expected search payload on good store: {res}");

    // Autonomous store fails closed on open (ExternalLitestreamRequiresExplicitMaintenance).
    let err = harness.err("search", json!({"store": "bad", "query": "anything"})).await;
    assert_eq!(err["class"], "unavailable", "expected open failure on autonomous store: {err}");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s55_root_slot_earlier_root_shadows_cached_open_slot_and_sc06_conflict() {
    let fixture = Fixture::new();
    std::fs::create_dir(fixture.path("root1")).unwrap();
    std::fs::create_dir(fixture.path("root2")).unwrap();

    // Seed `notes` and `foo` only in root2 initially.
    fixture.store("root2/notes.sqlite", vec![node("r2:notes", "note", "root2 notes body")]);
    fixture.store("root2/foo.sqlite", vec![node("r2:foo", "note", "root2 foo body")]);

    let harness = Harness::start(fixture.config(json!({
        "idle_timeout_secs": 0,
        "stores": {
            "scoped": {"path": "root1/foo.sqlite", "scope": "alpha"}
        },
        "roots": [{"path": "root1"}, {"path": "root2"}]
    })))
    .await;

    // Warm both slots so both are cached in `Phase::Ready` pointing to root2.
    let res_notes = harness.ok("search", json!({"store": "notes", "query": "root2"})).await;
    assert_eq!(res_notes["results"][0]["ref"], "l:r2:notes");
    let res_foo = harness.ok("search", json!({"store": "foo", "query": "root2"})).await;
    assert_eq!(res_foo["results"][0]["ref"], "l:r2:foo");

    // (a) Materialize valid `root1/notes.sqlite` shadowing `root2/notes.sqlite`.
    fixture.store("root1/notes.sqlite", vec![node("r1:notes", "note", "root1 shadowed notes")]);
    let res_shadowed = harness.ok("search", json!({"store": "notes", "query": "shadowed"})).await;
    assert_eq!(
        res_shadowed["results"][0]["ref"], "l:r1:notes",
        "earlier root1/notes.sqlite must supersede cached Phase::Ready root2 slot: {res_shadowed}"
    );

    // (b) Materialize `root1/foo.sqlite` which shadows `root2/foo.sqlite` AND conflicts
    //     with explicit `stores.scoped` (SC-06). Cached root2 slot must fail closed!
    fixture.scoped_store("root1/foo.sqlite", "alpha", vec![node("r1:foo", "note", "secret")]);
    let err = harness.err("search", json!({"store": "foo", "query": "root2"})).await;
    assert_eq!(err["class"], "invalid_request", "SC-06 shadowed cached slot must fail: {err}");
    assert_eq!(err["code"], "unknown_store", "{err}");

    harness.shutdown().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn s55_root_slot_move_root2_to_root1_retargets_cleanly() {
    let fixture = Fixture::new();
    std::fs::create_dir(fixture.path("root1")).unwrap();
    std::fs::create_dir(fixture.path("root2")).unwrap();

    let r2_path =
        fixture.store("root2/notes.sqlite", vec![node("r2:1", "note", "initial root2 content")]);

    let harness = Harness::start(fixture.config(json!({
        "idle_timeout_secs": 0,
        "roots": [{"path": "root1"}, {"path": "root2"}]
    })))
    .await;

    // Warm cached slot at root2/notes.sqlite.
    let before = harness.ok("search", json!({"store": "notes", "query": "initial"})).await;
    assert_eq!(before["results"][0]["ref"], "l:r2:1");

    // Move store to root1/notes.sqlite (new content in root1, remove root2 file).
    fixture.store("root1/notes.sqlite", vec![node("r1:moved", "note", "moved root1 content")]);
    std::fs::remove_file(&r2_path).unwrap();

    // Subsequent call must retarget cached slot from root2 -> root1 cleanly.
    let after = harness.ok("search", json!({"store": "notes", "query": "moved"})).await;
    assert_eq!(
        after["results"][0]["ref"], "l:r1:moved",
        "moving root2/notes.sqlite -> root1/notes.sqlite must retarget cached slot: {after}"
    );

    harness.shutdown().await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn s55_root_slot_live_symlink_replacement_while_ready_drains_and_fails_closed() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let root_dir = fixture.path("roots");
    std::fs::create_dir(&root_dir).unwrap();
    let root_db = root_dir.join("leaf.sqlite");
    let external_db = fixture.store("external.sqlite", vec![node("ext:1", "note", "outside root")]);
    fixture.store("roots/leaf.sqlite", vec![node("leaf:1", "note", "inside root")]);
    fixture.store("roots/other.sqlite", vec![node("other:1", "note", "second valid store")]);

    // max_open_stores = 1 and idle_timeout_secs = 0: if the replaced Phase::Ready
    // slot fails to drain, it stays open forever; verify both fail-closed rejection
    // and that the slot drains cleanly so `other` opens without contention and
    // `leaf`'s handle is closed.
    let harness = Harness::start(fixture.config(json!({
        "roots": [{"path": "roots"}],
        "idle_timeout_secs": 0,
        "max_open_stores": 1
    })))
    .await;

    let first = harness.ok("search", json!({"store": "leaf", "query": "inside"})).await;
    assert_eq!(first["results"][0]["ref"], "l:leaf:1");

    // Atomically replace the open Phase::Ready root file with a symlink outside root.
    let tmp_link = root_dir.join("leaf.tmp-link");
    symlink(&external_db, &tmp_link).unwrap();
    std::fs::rename(&tmp_link, &root_db).unwrap();

    // Must fail closed immediately (never follow symlink or serve stale ready engine).
    let err = harness.err("search", json!({"store": "leaf", "query": "inside"})).await;
    assert_eq!(err["class"], "invalid_request", "live symlink replacement must fail closed: {err}");
    assert_eq!(err["code"], "unknown_store", "{err}");

    // The replaced Phase::Ready slot must drain and close (releasing its `.rlock`
    // and open-store slot even with idle_timeout_secs == 0).
    let rlock_path = fixture.path("roots/leaf.sqlite.rlock");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut exclusive_acquired = false;
    while std::time::Instant::now() < deadline {
        if let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&rlock_path) {
            if file.try_lock().is_ok() {
                exclusive_acquired = true;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(
        exclusive_acquired,
        "replaced Phase::Ready root slot leaked its open engine/.rlock when idle_timeout_secs == 0"
    );

    // Another valid root store opens cleanly under max_open_stores = 1.
    let other = harness.ok("search", json!({"store": "other", "query": "second"})).await;
    assert_eq!(other["results"][0]["ref"], "l:other:1");

    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn s55_fix1_p1_2_mid_open_single_caller_shadow_and_two_caller_move_recover_cleanly() {
    // (a) Single-caller mid-open root shadowing via `Seams::block_open`:
    // Caller 1 starts opening `root2/notes.sqlite`, is held at `before_open`,
    // `root1/notes.sqlite` appears shadowing `root2`, open is released ->
    // `finish_open` updates `slot.source` to `root1/notes.sqlite`, clears
    // `last_error`, and Caller 1 transparently succeeds on `root1/notes.sqlite`.
    {
        let fixture = Fixture::new();
        std::fs::create_dir(fixture.path("root1")).unwrap();
        std::fs::create_dir(fixture.path("root2")).unwrap();
        fixture.store("root2/notes.sqlite", vec![node("r2:old", "note", "old root2 content")]);

        let harness = Harness::start(fixture.config(json!({
            "idle_timeout_secs": 0,
            "roots": [{"path": "root1"}, {"path": "root2"}]
        })))
        .await;

        harness.adapter.seams().block_open("notes");
        let client1 = common::connect(&harness.adapter).await;
        let call1 = tokio::spawn(async move {
            let res =
                common::call(&client1, "search", json!({"store": "notes", "query": "shadowed"}))
                    .await;
            client1.cancel().await.ok();
            res
        });

        assert!(
            common::wait_for_readiness(
                &harness.client,
                "notes",
                "opening",
                std::time::Duration::from_secs(5),
            )
            .await,
            "notes must enter opening phase while held at before_open"
        );

        // Materialize higher-priority root1/notes.sqlite while open is in flight.
        fixture
            .store("root1/notes.sqlite", vec![node("r1:shadow", "note", "shadowed root1 content")]);
        harness.adapter.seams().release_open("notes");

        let res1 = call1.await.expect("call1 task");
        assert_ne!(
            res1.is_error,
            Some(true),
            "single caller must recover cleanly after mid-open shadowing: {res1:?}"
        );
        let body1 = res1.structured_content.expect("structured content");
        assert_eq!(body1["results"][0]["ref"], "l:r1:shadow");

        harness.shutdown().await;
    }

    // (b) Two-caller `Err` mid-open root move recovery via `Seams::block_open`:
    // Caller 1 starts opening `root2/notes.sqlite` (held at `before_open`).
    // While held, `root2/notes.sqlite` moves to `root1/notes.sqlite`, and
    // Caller 2 arrives (`ensure_slot` updates `slot.source` to `root1/notes.sqlite`
    // while `Phase::Opening`). When `before_open` releases, the stale `root2` open
    // returns `Err`; `finish_open` must clear `last_error` so BOTH callers retry
    // on `root1/notes.sqlite` and succeed.
    #[cfg(unix)]
    {
        let fixture = Fixture::new();
        std::fs::create_dir(fixture.path("root1")).unwrap();
        std::fs::create_dir(fixture.path("root2")).unwrap();
        let r2_path =
            fixture.store("root2/notes.sqlite", vec![node("r2:old", "note", "old root2 content")]);

        let harness = Harness::start(fixture.config(json!({
            "idle_timeout_secs": 0,
            "roots": [{"path": "root1"}, {"path": "root2"}]
        })))
        .await;

        harness.adapter.seams().block_open("notes");
        let client1 = common::connect(&harness.adapter).await;
        let call1 = tokio::spawn(async move {
            let res =
                common::call(&client1, "search", json!({"store": "notes", "query": "moved"})).await;
            client1.cancel().await.ok();
            res
        });

        assert!(
            common::wait_for_readiness(
                &harness.client,
                "notes",
                "opening",
                std::time::Duration::from_secs(5),
            )
            .await,
            "notes must enter opening phase"
        );

        // Move store from root2 -> root1 while Caller 1 is blocked at before_open.
        fixture.store("root1/notes.sqlite", vec![node("r1:moved", "note", "moved root1 content")]);
        std::fs::remove_file(&r2_path).unwrap();

        // Caller 2 arrives mid-open, retargets `slot.source` to root1, and waits on Opening.
        let client2 = common::connect(&harness.adapter).await;
        let call2 = tokio::spawn(async move {
            let res =
                common::call(&client2, "search", json!({"store": "notes", "query": "moved"})).await;
            client2.cancel().await.ok();
            res
        });
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        harness.adapter.seams().release_open("notes");

        let (res1, res2) = tokio::join!(call1, call2);
        let res1 = res1.expect("call1 task");
        let res2 = res2.expect("call2 task");
        assert_ne!(res1.is_error, Some(true), "caller 1 must retry on moved root1: {res1:?}");
        assert_ne!(res2.is_error, Some(true), "caller 2 must retry on moved root1: {res2:?}");
        assert_eq!(res1.structured_content.unwrap()["results"][0]["ref"], "l:r1:moved");
        assert_eq!(res2.structured_content.unwrap()["results"][0]["ref"], "l:r1:moved");

        harness.shutdown().await;
    }
}
