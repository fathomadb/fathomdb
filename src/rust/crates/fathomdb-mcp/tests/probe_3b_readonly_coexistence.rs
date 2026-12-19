//! **Probe 3B** (`S30-AC-4` / `ADR-0.8.38 #108`): sustained cross-process writer
//! + `fathomdb-mcp` read-only coexistence soak.
//!
//! Exercises the real spawned `fathomdb-mcp` child binary over stdio JSON-RPC
//! (`common::Spawned::start`) AND multi-session in-process `Harness` against a
//! live external `fathomdb_sdk::Engine::open` writer:
//! 1. Sustained active writer issuing canonical + FTS/projected writes while
//!    concurrent RO MCP sessions run `orient`, `search`, `fetch`, and `expand`,
//!    observing newly committed writes live without restarting the MCP server.
//! 2. MCP frozen reads (`search` with `freeze: true` -> `frozen_context` across
//!    `fetch`/`expand`/continuation while external writer commits new batches,
//!    plus `state_drift` / `stale_handle` across external commits and idle reopen).
//! 3. External writer `close()` (unlinking `<db>.lock` while MCP child holds
//!    `<db>.rlock`) followed by external writer reopen (`Engine::open`) while
//!    MCP remains open and continues serving queries.
//! 4. Write-tool exclusion (`actuate`/`put_latest_state` absent from `tools/list`),
//!    `ErrorKind::ReadOnly` mapping on an `open_readonly` handle, and clean idle
//!    eviction `drain()` + `close()` and shutdown with zero `.rlock` leaks or
//!    `-shm` corruption.

mod common;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::{
    assert_json_rpc_only, can_lock_rlock_exclusive, can_open, connect, edge, node,
    wait_for_readiness, Fixture, Harness, Spawned,
};
use fathomdb_sdk::{
    ActuationBatchV1, ActuationOperationV1, ArtifactRevisionId, CanonicalHash, Engine, ErrorKind,
    InitialState, OpenOptions, ProjectionFts, ProjectionRole, ProjectionSpec, PropertyEntityClass,
    ProvenancedEdgeV1, ProvenancedNodeV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, WriteProvenanceV1,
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
        source_id: SourceId::new("src:probe3b").unwrap(),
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

fn seed_with_fts_projection(path: &std::path::Path) -> Engine {
    let writer = Engine::open(path, OpenOptions::default()).expect("open writer");
    writer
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
        .expect("configure FTS projection");
    let body_1 = "probe3b initial river anchor";
    let seed_batch = ActuationBatchV1::new(
        "probe3b-seed",
        vec![
            canonical_node_op("seed:1", body_1, "rev-seed-1", "sv-probe3b-1"),
            canonical_node_op(
                "seed:2",
                "probe3b initial canyon bridge",
                "rev-seed-2",
                "sv-probe3b-2",
            ),
            ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "seed:1".into(),
                to: "seed:2".into(),
                source_id: SourceId::new("src:probe3b").unwrap(),
                logical_id: Some("edge:seed:1-2".into()),
                body: Some("probe3b edge evidence".into()),
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.95),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-edge-1").unwrap(),
                    SourceVersionId::new("sv-probe3b-1").unwrap(),
                    SourceRevisionId::new("rev-seed-1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(sha256_hex(body_1)).unwrap(),
                ),
            }),
        ],
    )
    .expect("valid seed batch");
    let receipt = writer.actuate(seed_batch).expect("actuate seed nodes and edge");
    assert_eq!(
        receipt.outcome,
        fathomdb_sdk::ActuationOutcomeV1::Committed,
        "seed actuation must commit: {receipt:?}"
    );
    writer
}

#[test]
fn probe_3b_spawned_mcp_child_coexists_with_sustained_writer_and_writer_reopen() {
    let fixture = Fixture::new();
    let db = fixture.path("soak.sqlite");
    let writer = seed_with_fts_projection(&db);

    let config_path = fixture.config_file(json!({
        "stores": {"soak": {"path": "soak.sqlite"}},
        "default_store": "soak",
        "idle_timeout_secs": 0
    }));

    // 1. Spawn the REAL `fathomdb-mcp` binary over stdio while the writer holds `<db>.lock`.
    let mut server = Spawned::start(&config_path);
    server.initialize();

    // 4a. Write tools (`actuate`, `put_latest_state`) MUST be absent on RO server.
    let tools_list = server.request("tools/list", json!({}));
    let tool_names: BTreeSet<&str> = tools_list["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|t| t["name"].as_str().expect("tool name"))
        .collect();
    assert!(!tool_names.contains("actuate"), "RO MCP must exclude actuate: {tool_names:?}");
    assert!(
        !tool_names.contains("put_latest_state"),
        "RO MCP must exclude put_latest_state: {tool_names:?}"
    );
    assert_eq!(tool_names.len(), 7, "RO MCP exposes exactly 7 read-only tools");

    // Initial orient/search/fetch/expand succeed alongside the live writer.
    let orient = server.call("orient", json!({}));
    assert_ne!(orient["isError"], true, "orient failed: {orient}");
    assert!(
        !can_lock_rlock_exclusive(&db),
        "spawned RO MCP child must hold shared <db>.rlock while store is open"
    );

    let initial_search = server.call("search", json!({"query": "probe3b initial"}));
    assert_ne!(initial_search["isError"], true, "initial search: {initial_search}");

    let initial_fetch = server.call("fetch", json!({"refs": ["l:seed:1", "l:seed:2"]}));
    assert_ne!(initial_fetch["isError"], true, "initial fetch: {initial_fetch}");

    let initial_expand = server.call("expand", json!({"refs": ["l:seed:1"], "direction": "out"}));
    assert_ne!(initial_expand["isError"], true, "initial expand: {initial_expand}");

    // 2. Sustained writer batches interleaved with live spawned MCP queries:
    //    MCP MUST observe newly committed writes live without server restart.
    for batch in 1..=12_usize {
        let token = format!("batchtoken{batch:03}");
        let id_a = format!("live:{batch}:a");
        let id_b = format!("live:{batch}:b");
        writer
            .write(&[
                node(&id_a, "note", &format!("probe3b {token} primary delta")),
                node(&id_b, "note", &format!("probe3b {token} linked delta")),
                edge("links", &id_a, &id_b),
            ])
            .expect("commit sustained writer batch");

        let found = server.call("search", json!({"query": token}));
        assert_ne!(found["isError"], true, "live search batch {batch}: {found}");
        let results = found["structuredContent"]["results"].as_array().expect("results array");
        assert!(
            results.len() >= 2,
            "spawned MCP child must observe live committed batch {batch}: {found}"
        );

        let fetched = server.call("fetch", json!({"refs": [format!("l:{id_a}")]}));
        assert_ne!(fetched["isError"], true, "live fetch batch {batch}: {fetched}");
        assert!(fetched["structuredContent"]["items"][0]["record"].is_object());

        let expanded =
            server.call("expand", json!({"refs": [format!("l:{id_a}")], "direction": "out"}));
        assert_ne!(expanded["isError"], true, "live expand batch {batch}: {expanded}");
    }

    // 3. Writer close() (unlinking `<db>.lock` while MCP child holds `<db>.rlock`)
    //    followed by external writer reopen (`Engine::open`) while MCP stays open!
    writer.close().expect("close first writer while MCP child stays open");
    drop(writer);
    assert!(
        !can_lock_rlock_exclusive(&db),
        "MCP child still holds shared .rlock across external writer close"
    );

    // MCP keeps serving queries while no writer is open.
    let between = server.call("search", json!({"query": "batchtoken012"}));
    assert_ne!(between["isError"], true, "search between writer restarts: {between}");
    assert!(!between["structuredContent"]["results"].as_array().unwrap().is_empty());

    // Reopen a brand-new writer while MCP child is still open and commit post-reopen data.
    let writer2 = Engine::open(&db, OpenOptions::default())
        .expect("external writer must reopen while RO MCP child holds .rlock");
    writer2
        .write(&[node("post:reopen", "note", "probe3b postwriterreopen committed")])
        .expect("write after writer reopen");

    let after_reopen = server.call("search", json!({"query": "postwriterreopen"}));
    assert_ne!(after_reopen["isError"], true, "search after writer reopen: {after_reopen}");
    assert_eq!(
        after_reopen["structuredContent"]["results"][0]["ref"],
        json!("l:post:reopen"),
        "MCP child must see writes from reopened writer live: {after_reopen}"
    );

    // Verify direct open_readonly handle refuses mutations with ErrorKind::ReadOnly
    // even while both writer2 and spawned MCP child are open.
    let ro_direct = Engine::open_readonly(&db, OpenOptions::default()).expect("third RO reader");
    assert!(ro_direct.is_readonly());
    let ro_err = ro_direct
        .write(&[node("blocked:1", "note", "blocked")])
        .expect_err("open_readonly must refuse writes");
    assert_eq!(ro_err.kind(), ErrorKind::ReadOnly);
    ro_direct.close().expect("close direct RO reader");

    // 4b. Clean MCP child shutdown releases `.rlock` with zero leaks or corruption.
    let (status, lines, stderr) = server.finish();
    assert_eq!(status.code(), Some(0), "spawned MCP child must exit 0; stderr={stderr}");
    assert_json_rpc_only(&lines);

    writer2.close().expect("close writer2");
    assert!(
        can_lock_rlock_exclusive(&db),
        "shared .rlock must be released after spawned MCP child exits"
    );
    assert!(can_open(&db), "database remains healthy and openable after soak");
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_3b_multi_session_frozen_reads_drift_and_idle_reopen_under_live_writer() {
    let fixture = Fixture::new();
    let db = fixture.path("frozen-soak.sqlite");
    let writer = Arc::new(seed_with_fts_projection(&db));

    let harness = Harness::start(fixture.config(json!({
        "stores": {"soak": {"path": "frozen-soak.sqlite"}},
        "default_store": "soak",
        "idle_timeout_secs": 1
    })))
    .await;

    // 1. Concurrent multi-session RO reads alongside a background writer thread.
    let stop = Arc::new(AtomicBool::new(false));
    let committed = Arc::new(AtomicUsize::new(0));
    let writer_bg = Arc::clone(&writer);
    let stop_bg = Arc::clone(&stop);
    let committed_bg = Arc::clone(&committed);
    let writer_task = tokio::task::spawn_blocking(move || {
        let mut idx = 0_usize;
        while !stop_bg.load(Ordering::Relaxed) && idx < 40 {
            idx += 1;
            writer_bg
                .write(&[node(
                    &format!("bg:{idx}"),
                    "note",
                    &format!("probe3b concurrent background wave{idx:03}"),
                )])
                .expect("background writer commit");
            committed_bg.fetch_add(1, Ordering::Release);
            std::thread::sleep(Duration::from_millis(5));
        }
    });

    // Two concurrent MCP client sessions issuing interleaved orient/search/fetch/expand.
    let client2 = connect(&harness.adapter).await;
    let c1_fut = async {
        for _ in 0..10 {
            let s = harness.ok("search", json!({"query": "probe3b", "limit": 5})).await;
            assert!(!s["results"].as_array().unwrap().is_empty());
            harness.ok("orient", json!({})).await;
        }
    };
    let c2_fut = async {
        for _ in 0..10 {
            let f = common::ok(&client2, "fetch", json!({"refs": ["l:seed:1", "l:seed:2"]})).await;
            assert!(f["items"][0]["record"].is_object());
            common::ok(&client2, "expand", json!({"refs": ["l:seed:1"], "direction": "out"})).await;
        }
    };
    tokio::join!(c1_fut, c2_fut);
    stop.store(true, Ordering::Relaxed);
    writer_task.await.expect("writer task joined");
    let total_bg = committed.load(Ordering::Acquire);
    assert!(total_bg >= 1, "background writer must commit at least one batch");
    let _ = client2.cancel().await;

    // 2. Frozen read (`freeze: true`) -> `frozen_context` + `continuation` while
    //    external writer commits a new matching batch!
    let frozen_search = harness
        .ok(
            "search",
            json!({
                "query": "probe3b",
                "limit": 1,
                "freeze": true
            }),
        )
        .await;
    let frozen_handle =
        frozen_search["frozen_context"].as_str().expect("frozen_context handle").to_string();
    let continuation =
        frozen_search["continuation"].as_str().expect("continuation token").to_string();
    let ev_ref = frozen_search["results"][0]["evidence_ref"]
        .as_str()
        .expect("evidence_ref on frozen search")
        .to_string();

    // Before writer mutates matching kind, frozen fetch & expand succeed cleanly.
    let f_ok = harness
        .ok(
            "fetch",
            json!({
                "frozen_context": &frozen_handle,
                "evidence_refs": [&ev_ref]
            }),
        )
        .await;
    assert!(f_ok["items"][0]["record"].is_object());

    let e_ok = harness
        .ok(
            "expand",
            json!({
                "refs": ["l:seed:1"],
                "frozen_context": &frozen_handle
            }),
        )
        .await;
    assert!(
        !e_ok["targets"].as_array().expect("targets array").is_empty(),
        "frozen expand must return linked target: {e_ok}"
    );

    // External writer commits a new node in the frozen slice; frozen expand detects
    // `conflict/state_drift` cleanly via cross-process visibility refresh!
    writer
        .write(&[node("drift:1", "note", "probe3b external mutation triggering drift")])
        .expect("commit drift row");

    let drift_err = harness
        .err(
            "expand",
            json!({
                "refs": ["l:seed:1"],
                "frozen_context": &frozen_handle
            }),
        )
        .await;
    assert_eq!(
        drift_err["class"], "conflict",
        "external commit must trigger state_drift: {drift_err}"
    );
    assert_eq!(drift_err["code"], "state_drift", "{drift_err}");

    // 3. Wait for idle eviction (RO `drain()` no-op + `close()` releasing `.rlock`)
    //    while the external writer STILL stays open!
    assert!(
        wait_for_readiness(&harness.client, "soak", "closed", Duration::from_secs(5)).await,
        "idle RO store must close cleanly while writer remains open"
    );
    assert!(can_lock_rlock_exclusive(&db), "idle RO eviction must release shared .rlock");

    // Replaying pre-eviction continuation after idle close/reopen returns `stale_handle`
    // and reopens cleanly on epoch 2, observing the drift row live!
    let stale_err = harness.err("search", json!({"continuation": continuation})).await;
    assert_eq!(
        stale_err["code"], "stale_handle",
        "continuation across reopen must fail stale_handle: {stale_err}"
    );

    let post_idle: Value = harness.ok("search", json!({"query": "triggering drift"})).await;
    assert_eq!(post_idle["epoch"], 2, "expected epoch 2 after idle reopen: {post_idle}");
    assert_eq!(post_idle["results"][0]["ref"], json!("l:drift:1"));

    // Clean shutdown with zero .rlock leaks while writer closes cleanly.
    harness.shutdown().await;
    assert!(can_lock_rlock_exclusive(&db), "shutdown must release shared .rlock");
    writer.close().expect("close writer");
    assert!(can_open(&db), "store remains clean and openable after multi-session soak");
}
