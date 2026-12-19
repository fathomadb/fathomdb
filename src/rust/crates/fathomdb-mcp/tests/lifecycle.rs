//! Store lifecycle (design §9 order 4): lazy open, readiness before open,
//! open failures and retries, lock conflicts, idle close, one open store at a
//! time, reopen re-applying settings, close after a failed drain (F-44) and a
//! stalled call that must not delay another store (F-42). MR-003, MR-004.2,
//! MR-005.4, MR-005.7, MR-006.1/.2/.4/.6.

mod common;

use std::time::{Duration, Instant};

use common::{
    body_edge, can_lock_rlock_exclusive, can_open, connect, node, readiness, wait_for_readiness,
    Fixture, Harness, RawClient,
};
use fathomdb_sdk::{Engine, OpenOptions};
use serde_json::{json, Value};

fn hold_rlock_exclusive(path: &std::path::Path) -> std::fs::File {
    let mut os = path.as_os_str().to_os_string();
    os.push(".rlock");
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(std::path::PathBuf::from(os))
        .expect("open .rlock");
    file.try_lock().expect("acquire exclusive .rlock");
    file
}

fn two_stores(fixture: &Fixture, extra: Value) -> fathomdb_mcp::config::Config {
    fixture.store("a.sqlite", vec![node("note:a", "note", "alpha river crossing")]);
    fixture.store("b.sqlite", vec![node("note:b", "note", "beta river crossing")]);
    let mut config = json!({"stores": {"a": {"path": "a.sqlite"}, "b": {"path": "b.sqlite"}}});
    for (key, value) in extra.as_object().unwrap() {
        config[key] = value.clone();
    }
    fixture.config(config)
}

#[tokio::test(flavor = "multi_thread")]
async fn stores_open_lazily_on_first_use() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({}))).await;
    assert_eq!(readiness(&harness.client, "a").await, "closed");
    assert!(can_open(&fixture.path("a.sqlite")), "nothing opened before first use");
    let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(found["epoch"], 1);
    assert_eq!(readiness(&harness.client, "a").await, "ready");
    assert!(can_open(&fixture.path("a.sqlite")), "RO adapter coexists with external writer");
    assert!(!can_lock_rlock_exclusive(&fixture.path("a.sqlite")), "RO adapter holds shared .rlock");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn handshake_and_tools_list_do_not_wait_for_a_blocked_open() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"call_deadline_ms": 300}))).await;
    harness.adapter.seams().block_open("a");
    let mut raw = RawClient::connect(&harness.adapter).await;
    let pending = raw.call("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(pending["isError"], true);

    let started = Instant::now();
    let second = connect(&harness.adapter).await;
    let tools = second.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 7);
    assert!(started.elapsed() < Duration::from_secs(1), "MR-003.1: {:?}", started.elapsed());
    let _ = second.cancel().await;
    harness.adapter.seams().release_all();
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_without_a_progress_token_waits_for_the_open_until_its_deadline() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"call_deadline_ms": 600}))).await;
    harness.adapter.seams().block_open("a");
    let mut raw = RawClient::connect(&harness.adapter).await;
    let started = Instant::now();
    let result = raw.call("search", json!({"store": "a", "query": "alpha"})).await;
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(550), "waits for the open: {waited:?}");
    assert!(waited < Duration::from_secs(3), "returns at the deadline: {waited:?}");
    assert_eq!(result["isError"], true);
    let error = &result["structuredContent"]["error"];
    assert_eq!(error["class"], "not_ready", "{result}");
    assert_eq!(error["code"], "opening");
    assert!(result["structuredContent"].get("results").is_none(), "not an empty result");
    let progress: Vec<&Value> = raw
        .notifications
        .iter()
        .filter(|message| message["method"] == "notifications/progress")
        .collect();
    assert!(progress.is_empty(), "no progress without a token: {progress:?}");
    // Store-independent tools still answer.
    let listed = raw.call("list_stores", json!({})).await;
    assert_eq!(listed["structuredContent"]["stores"][0]["readiness"], "opening");
    // With one open store at a time, another store cannot open while `a` is
    // mid-open: it is refused as busy at once, never answered from `a`.
    let started = Instant::now();
    let other = raw.call("search", json!({"store": "b", "query": "beta"})).await;
    assert_eq!(other["structuredContent"]["error"]["class"], "busy", "{other}");
    assert!(started.elapsed() < Duration::from_millis(500));
    harness.adapter.seams().release_open("a");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_without_a_progress_token_succeeds_on_first_use_and_after_an_idle_close() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 1}))).await;
    let mut raw = RawClient::connect(&harness.adapter).await;
    let first = raw.call("search", json!({"store": "a", "query": "alpha"})).await;
    assert_ne!(first["isError"], true, "the first call waits for the open: {first}");
    assert_eq!(first["structuredContent"]["results"][0]["ref"], "l:note:a");
    assert_eq!(first["structuredContent"]["epoch"], 1);
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    let again = raw.call("search", json!({"store": "a", "query": "alpha"})).await;
    assert_ne!(
        again["isError"], true,
        "the first call after a close waits for the reopen: {again}"
    );
    assert_eq!(again["structuredContent"]["epoch"], 2);
    assert!(raw.notifications.iter().all(|message| message["method"] != "notifications/progress"));
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_with_a_progress_token_waits_and_receives_progress_until_the_deadline() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"call_deadline_ms": 1500}))).await;
    harness.adapter.seams().block_open("a");
    let started = Instant::now();
    let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
    let waited = started.elapsed();
    assert_eq!(error["class"], "not_ready");
    assert_eq!(error["code"], "opening");
    assert!(waited >= Duration::from_millis(1400), "waited {waited:?}");
    assert!(waited < Duration::from_secs(4), "waited {waited:?}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let progress = harness.client.service().progress.lock().unwrap().clone();
    assert!(!progress.is_empty(), "progress notifications while waiting (MR-006.4)");
    assert!(progress[0].message.as_deref().unwrap_or_default().contains("opening"));

    // Released within the deadline, the waiting call gets its answer.
    let adapter = harness.adapter.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        adapter.seams().release_open("a");
    });
    let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(found["results"][0]["ref"], "l:note:a");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reopen_reports_reopening_with_progress() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(
        &fixture,
        json!({"call_deadline_ms": 1200, "idle_timeout_secs": 1}),
    ))
    .await;
    harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    harness.adapter.seams().block_open("a");
    harness.client.service().progress.lock().unwrap().clear();
    let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(error["code"], "reopening", "MR-006.4: {error}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let progress = harness.client.service().progress.lock().unwrap().clone();
    assert!(progress.iter().any(|p| p
        .message
        .as_deref()
        .unwrap_or_default()
        .contains("reopening")));
    harness.adapter.seams().release_open("a");
    let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(found["epoch"], 2);
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_store_reports_the_typed_lock_error_and_other_stores_keep_working() {
    // Part A: RO store (`allow_writes: false`) blocked by exclusive `<db>.rlock`
    // (offline maintenance / fresh-DB bootstrap), while another store keeps working.
    {
        let fixture = Fixture::new();
        let config = two_stores(&fixture, json!({}));
        let holder = hold_rlock_exclusive(&fixture.path("a.sqlite"));
        let harness = Harness::start(config).await;

        let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
        assert_eq!(error["class"], "unavailable", "{error}");
        assert_eq!(error["code"], "database_locked");
        assert!(error["message"].as_str().unwrap().contains("\"a\""), "names the store: {error}");
        assert!(!error["remedy"].as_str().unwrap().is_empty());
        assert_eq!(readiness(&harness.client, "a").await, "failed");

        // MR-003.3: other stores are unaffected and the process keeps serving.
        let other = harness.ok("search", json!({"store": "b", "query": "beta"})).await;
        assert_eq!(other["results"][0]["ref"], "l:note:b");

        // A call without a progress token waits for the retry, which fails again
        // while the lock is still held.
        let mut raw = RawClient::connect(&harness.adapter).await;
        let again = raw.call("search", json!({"store": "a", "query": "alpha"})).await;
        assert_eq!(again["structuredContent"]["error"]["code"], "database_locked", "{again}");

        // MR-006.6: once the exclusive .rlock is gone the next call retries and succeeds.
        drop(holder);
        let settle = Instant::now() + Duration::from_secs(10);
        while !matches!(readiness(&harness.client, "a").await.as_str(), "failed" | "ready") {
            assert!(Instant::now() < settle, "the retry never settled");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
        assert_eq!(found["results"][0]["ref"], "l:note:a");
        harness.shutdown().await;
    }

    // Part B: writable scoped store (`allow_writes: true, scope: "alpha"`)
    // blocked by an active writer holding `<db>.lock`.
    {
        let fixture = Fixture::new();
        fixture.scoped_store("a.sqlite", "alpha", vec![node("note:a", "note", "alpha river")]);
        let holder = Engine::open(fixture.path("a.sqlite"), OpenOptions::default()).unwrap();
        let harness = Harness::start(fixture.config(json!({
            "stores": {"a": {"path": "a.sqlite", "allow_writes": true, "scope": "alpha"}}
        })))
        .await;
        let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
        assert_eq!(error["class"], "unavailable", "{error}");
        assert_eq!(error["code"], "database_locked");
        holder.close().unwrap();
        drop(holder);
        let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
        assert_eq!(found["results"][0]["ref"], "l:note:a");
        harness.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_reopen_is_reported_and_retried() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 1}))).await;
    harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    let holder = hold_rlock_exclusive(&fixture.path("a.sqlite"));
    let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(error["code"], "database_locked");
    drop(holder);
    let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(found["results"][0]["ref"], "l:note:a");
    assert_eq!(found["epoch"], 2);
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_store_closes_at_the_timeout_and_releases_its_lock() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 1}))).await;
    harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert!(!can_lock_rlock_exclusive(&fixture.path("a.sqlite")), "shared .rlock held while open");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(readiness(&harness.client, "a").await, "ready", "not before the timeout");
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(4)).await);
    assert!(
        can_lock_rlock_exclusive(&fixture.path("a.sqlite")),
        "MR-005.4: shared .rlock is released on idle close"
    );
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_reset_the_idle_clock() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 2}))).await;
    for _ in 0..6 {
        harness.ok("orient", json!({"store": "a"})).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(readiness(&harness.client, "a").await, "ready");
    }
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_timeout_of_zero_never_closes() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 0}))).await;
    harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(readiness(&harness.client, "a").await, "ready");
    assert!(can_open(&fixture.path("a.sqlite")), "RO adapter coexists with external writer");
    assert!(!can_lock_rlock_exclusive(&fixture.path("a.sqlite")));
    harness.shutdown().await;
    assert!(can_lock_rlock_exclusive(&fixture.path("a.sqlite")), "shutdown drains and closes");
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_stores_closes_the_first_before_opening_the_second() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 0}))).await;
    let first = harness.ok("search", json!({"store": "a", "query": "river"})).await;
    assert_eq!(first["results"][0]["ref"], "l:note:a");
    let second = harness.ok("search", json!({"store": "b", "query": "river"})).await;
    assert_eq!(second["results"][0]["ref"], "l:note:b", "never answered from a");
    assert_eq!(second["results"].as_array().unwrap().len(), 1);
    assert_eq!(readiness(&harness.client, "a").await, "closed");
    assert_eq!(readiness(&harness.client, "b").await, "ready");
    assert!(can_lock_rlock_exclusive(&fixture.path("a.sqlite")), "a is closed while b is open");
    assert!(can_open(&fixture.path("b.sqlite")), "RO b coexists with external writer");
    assert!(!can_lock_rlock_exclusive(&fixture.path("b.sqlite")));
    let back = harness.ok("search", json!({"store": "a", "query": "river"})).await;
    assert_eq!(back["epoch"], 2, "switching back reopens a under a new epoch");
    harness.shutdown().await;
}

fn without_volatile(mut value: Value) -> Value {
    if let Value::Object(object) = &mut value {
        for key in ["epoch", "response_id", "continuation", "validity_instant", "budget"] {
            object.remove(key);
        }
    }
    value
}

#[tokio::test(flavor = "multi_thread")]
async fn reopen_reapplies_settings_and_tools_behave_as_before() {
    let fixture = Fixture::new();
    fixture.scoped_store("a.sqlite", "alpha", vec![node("note:a", "note", "alpha river crossing")]);
    fixture.scoped_store("b.sqlite", "alpha", vec![node("note:b", "note", "beta river crossing")]);
    let telemetry = fixture.path("telemetry");
    let harness = Harness::start(fixture.config(json!({
        "stores": {
            "a": {"path": "a.sqlite", "allow_writes": true, "scope": "alpha"},
            "b": {"path": "b.sqlite", "allow_writes": true, "scope": "alpha"}
        },
        "idle_timeout_secs": 1,
        "telemetry_dir": "telemetry"
    })))
    .await;
    let pinned = 1_900_000_000_i64;
    let search = json!({"store": "a", "query": "alpha", "mode": "hybrid", "as_of": pinned});
    let fetch = json!({"store": "a", "refs": ["l:note:a"], "as_of": pinned});
    let before_search = harness.ok("search", search.clone()).await;
    let before_fetch = harness.ok("fetch", fetch.clone()).await;
    let before_orient = harness.ok("orient", json!({"store": "a"})).await;
    assert_eq!(before_search["epoch"], 1);
    let pid = std::process::id();
    let first_sink = telemetry.join(format!("a.{pid}.1.jsonl"));
    assert!(first_sink.exists(), "telemetry enabled for epoch 1");

    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    let after_search = harness.ok("search", search).await;
    let after_fetch = harness.ok("fetch", fetch).await;
    let after_orient = harness.ok("orient", json!({"store": "a"})).await;
    assert_eq!(after_search["epoch"], 2);
    let second_sink = telemetry.join(format!("a.{pid}.2.jsonl"));
    assert!(second_sink.exists(), "MR-006.2: telemetry re-applied on reopen");
    let events = std::fs::read_to_string(&second_sink).unwrap();
    assert_eq!(events.lines().filter(|line| line.contains("\"type\":\"event\"")).count(), 1);

    assert_eq!(without_volatile(before_search), without_volatile(after_search));
    assert_eq!(without_volatile(before_fetch), without_volatile(after_fetch));
    assert_eq!(without_volatile(before_orient), without_volatile(after_orient));
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_drain_still_closes_and_releases_the_lock() {
    let fixture = Fixture::new();
    // A body-bearing edge leaves vector work pending; without an embedder on a
    // writable store, `drain` genuinely fails with EmbedderRequired (F-44).
    fixture.scoped_store(
        "a.sqlite",
        "alpha",
        vec![
            node("n:1", "note", "alpha"),
            node("n:2", "note", "beta"),
            body_edge("link", "n:1", "n:2", "alpha links to beta"),
        ],
    );
    let config = fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite", "allow_writes": true, "scope": "alpha"}},
        "idle_timeout_secs": 1
    }));
    let harness = Harness::start(config).await;
    harness.ok("orient", json!({"store": "a"})).await;
    assert!(!can_open(&fixture.path("a.sqlite")));
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    assert!(can_open(&fixture.path("a.sqlite")), "F-44: close runs after a failed drain");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_call_does_not_delay_a_call_to_another_store() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(
        &fixture,
        json!({"idle_timeout_secs": 1, "call_deadline_ms": 1000, "run_limit_ms": 1000}),
    ))
    .await;
    harness.ok("orient", json!({"store": "a"})).await;
    harness.adapter.seams().block_calls("a");
    let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(error["class"], "timeout");
    // Idle expiry fires while the abandoned call still runs; `a` is not idle.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(readiness(&harness.client, "a").await, "ready", "in-flight calls keep a store open");
    let started = Instant::now();
    let other = harness.call("search", json!({"store": "b", "query": "beta"})).await;
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_millis(1500),
        "F-42: answered within its deadline: {elapsed:?}"
    );
    let structured = other.structured_content.unwrap();
    assert_eq!(structured["error"]["class"], "busy", "{structured}");

    harness.adapter.seams().release_calls("a");
    assert!(wait_for_readiness(&harness.client, "a", "closed", Duration::from_secs(5)).await);
    let found = harness.ok("search", json!({"store": "b", "query": "beta"})).await;
    assert_eq!(found["results"][0]["ref"], "l:note:b");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn eager_stores_open_at_launch() {
    let fixture = Fixture::new();
    fixture.store("a.sqlite", vec![node("note:a", "note", "alpha")]);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite", "eager": true}},
        "idle_timeout_secs": 0
    })))
    .await;
    assert!(wait_for_readiness(&harness.client, "a", "ready", Duration::from_secs(10)).await);
    assert!(can_open(&fixture.path("a.sqlite")), "RO eager store coexists with external writer");
    assert!(!can_lock_rlock_exclusive(&fixture.path("a.sqlite")), "opened before any call");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn eager_store_serves_first_search_without_reopen() {
    let fixture = Fixture::new();
    fixture.store("a.sqlite", vec![node("note:a", "note", "alpha river crossing")]);
    let harness = Harness::start(fixture.config(json!({
        "stores": {"a": {"path": "a.sqlite", "eager": true}},
        "idle_timeout_secs": 0
    })))
    .await;
    assert!(wait_for_readiness(&harness.client, "a", "ready", Duration::from_secs(10)).await);
    let found = harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(found["results"][0]["ref"], "l:note:a");
    assert_eq!(found["epoch"], 1, "first search uses the eager-opened epoch without reopening");
    assert_eq!(readiness(&harness.client, "a").await, "ready");
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_idle_clock_restarts_when_a_long_call_returns() {
    let fixture = Fixture::new();
    let harness = Harness::start(two_stores(&fixture, json!({"idle_timeout_secs": 2}))).await;
    harness.ok("orient", json!({"store": "a"})).await;
    harness.adapter.seams().block_calls("a");
    let adapter = harness.adapter.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        adapter.seams().release_calls("a");
    });
    // A call longer than the idle timeout.
    harness.ok("search", json!({"store": "a", "query": "alpha"})).await;
    let returned = Instant::now();
    // The idle ticker runs every second, so a store judged idle from the
    // call's start would be drained well inside this window.
    while returned.elapsed() < Duration::from_millis(1500) {
        assert_eq!(
            readiness(&harness.client, "a").await,
            "ready",
            "CR-5: drained {:?} after a call returned",
            returned.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    harness.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_waits_for_a_stuck_call_only_for_the_deadline_plus_a_margin() {
    let fixture = Fixture::new();
    let harness =
        Harness::start(two_stores(&fixture, json!({"call_deadline_ms": 200, "run_limit_ms": 200})))
            .await;
    harness.ok("orient", json!({"store": "a"})).await;
    harness.adapter.seams().block_calls("a");
    let error = harness.err("search", json!({"store": "a", "query": "alpha"})).await;
    assert_eq!(error["class"], "timeout");
    // The abandoned call never returns while the seam holds it, so the drain
    // cannot finish; shutdown must give up after call_deadline_ms + 5 s.
    let started = Instant::now();
    let finished = tokio::time::timeout(Duration::from_secs(15), harness.adapter.shutdown()).await;
    assert!(finished.is_ok(), "CR-8: shutdown still waiting after 15 s");
    let elapsed = started.elapsed();
    assert!(elapsed >= Duration::from_secs(5), "gave up too early: {elapsed:?}");
    assert!(elapsed < Duration::from_secs(8), "bound is deadline + 5 s: {elapsed:?}");
}
