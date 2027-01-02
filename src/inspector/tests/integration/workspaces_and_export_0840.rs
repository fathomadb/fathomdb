use crate::{
    fixtures,
    policy::Policy,
    session::Session,
    storage::{
        filtered_export::{
            FilteredExportRequest, FilteredExportSource, FOOTER_RESERVE, MAX_BODY_PREVIEW_BYTES,
        },
        workspace::{WORKSPACE_FORMAT, WORKSPACE_VERSION},
        Class, Filter, Reader, RESPONSE,
    },
    worker::{dispatch, dispatch_result},
};
use fathomdb_engine::{
    EmbedderChoice, Engine, EngineConfig, LifecycleState, PhysicalErasurePolicy,
    PhysicalErasureSelector, QueueResult,
};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn find_node_handle(reader: &mut Reader, logical_id: &str) -> String {
    let page = dispatch(
        reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"identity": logical_id}}),
    )
    .expect("page node");
    page["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["logical_id"] == logical_id && item["superseded_at"].is_null())
        .or_else(|| {
            page["items"].as_array().unwrap().iter().find(|item| item["logical_id"] == logical_id)
        })
        .expect("matching node")
        .get("handle")
        .and_then(Value::as_str)
        .expect("handle")
        .to_string()
}

#[test]
fn is40_01_workspace_save_derives_metadata_server_side_and_rejects_bad_handles() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    fixtures::add_related(&path);

    // Add a node with >4096-byte logical_id to verify over-cap ID omission (never truncation!),
    // plus an append-only operational log entry so we cover Class::Log bookmarks too.
    let long_lid = "L".repeat(4200);
    {
        let opened = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();
        opened
            .engine
            .write(&[
                fixtures::node(&long_lid, "body for over-cap logical_id"),
                fathomdb_engine::PreparedWrite::AdminSchema {
                    name: "events".into(),
                    kind: "append_only_log".into(),
                    schema_json: r#"{"type":"object"}"#.into(),
                    retention_json: "{}".into(),
                },
            ])
            .unwrap();
        opened
            .engine
            .write(&[fathomdb_engine::PreparedWrite::OpStore {
                collection: "events".into(),
                record_key: "evt-1".into(),
                schema_id: None,
                body: r#"{"ok":true}"#.into(),
            }])
            .unwrap();
        opened.engine.close().unwrap();
    }
    // Also set an over-cap (>256-byte) revision_id on that row directly in _fathomdb_artifact_revisions.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let wc: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id=?1",
                [&long_lid],
                |r| r.get(0),
            )
            .unwrap();
        let long_rev = "R".repeat(300);
        conn.execute(
            "UPDATE _fathomdb_artifact_revisions SET revision_id=?1 WHERE artifact_class='node' AND write_cursor=?2",
            rusqlite::params![&long_rev, wc],
        )
        .unwrap();
    }

    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let derived_h = find_node_handle(&mut reader, "derived");
    let long_page = dispatch(
        &mut reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 10, "filter": {"identity": long_lid}}),
    )
    .expect("page long_lid");
    let long_h = long_page["items"][0]["handle"].as_str().expect("long_lid handle").to_string();

    // Obtain a Log handle and an Attribute handle.
    let log_page = dispatch(
        &mut reader,
        json!({"op": "page", "class": "log", "after": "0", "limit": 10, "filter": {}}),
    )
    .expect("log page");
    let log_h = log_page["items"][0]["handle"].as_str().unwrap().to_string();

    let assoc = dispatch(&mut reader, json!({"op": "associations", "handle": derived_h}))
        .expect("associations");
    let attr_h = assoc["attributes"][0]["handle"].as_str().unwrap().to_string();

    let out_dir = tempfile::tempdir().unwrap();
    let ws_path = out_dir.path().join("investigation.json");

    // 1. Attribute handle must be rejected with unsupported_constraint.
    let attr_err = dispatch(
        &mut reader,
        json!({
            "op": "workspace_save",
            "destination": out_dir.path().join("attr.json").to_string_lossy(),
            "saved_queries": [],
            "bookmarks": [{"id": "b-attr", "label": "Attr", "handle": attr_h}],
        }),
    )
    .unwrap_err();
    assert_eq!(attr_err, "unsupported_constraint");
    assert!(!out_dir.path().join("attr.json").exists());

    // 2. Unknown / expired handle must be rejected with reference_expired.
    let exp_err = dispatch(
        &mut reader,
        json!({
            "op": "workspace_save",
            "destination": out_dir.path().join("exp.json").to_string_lossy(),
            "saved_queries": [],
            "bookmarks": [{"id": "b-exp", "label": "Expired", "handle": "0000000000000000"}],
        }),
    )
    .unwrap_err();
    assert_eq!(exp_err, "reference_expired");

    // 3. Valid workspace_save with live handles derives all metadata server-side and writes 0o600 JSON.
    let saved = dispatch(
        &mut reader,
        json!({
            "op": "workspace_save",
            "destination": ws_path.to_string_lossy(),
            "saved_queries": [
                {
                    "id": "q-nodes",
                    "label": "Active nodes",
                    "op": "page",
                    "request": {"op": "page", "class": "node", "after": "0", "limit": 25, "filter": {"state": "active"}}
                }
            ],
            "bookmarks": [
                {"id": "b-derived", "label": "Derived node", "handle": derived_h},
                {"id": "b-long", "label": "Over-cap IDs", "handle": long_h},
                {"id": "b-log", "label": "Mutation log", "handle": log_h},
            ],
        }),
    )
    .expect("workspace_save");
    assert_eq!(saved["status"], "complete");
    assert_eq!(saved["format"], WORKSPACE_FORMAT);
    assert_eq!(saved["version"], WORKSPACE_VERSION);
    assert_eq!(saved["saved_queries_count"], 1);
    assert_eq!(saved["bookmarks_count"], 3);

    let mode = std::fs::metadata(&ws_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "workspace file must be created with 0o600");

    let file_json: Value = serde_json::from_slice(&std::fs::read(&ws_path).unwrap()).unwrap();
    assert_eq!(file_json["format"], WORKSPACE_FORMAT);
    assert_eq!(file_json["version"], WORKSPACE_VERSION);
    assert_eq!(file_json["database_id"], reader.session.database_id);
    assert_eq!(file_json["schema_version"], fathomdb_schema::SCHEMA_VERSION);

    let bms = file_json["bookmarks"].as_array().unwrap();
    assert_eq!(bms[0]["class"], "node");
    assert_eq!(bms[0]["expected_logical_id"], "derived");
    assert_eq!(bms[0]["expected_revision_id"], "derived-r1");
    assert_eq!(bms[0]["expected_state"], "active");
    assert_eq!(bms[0]["expected_superseded"], false);
    assert!(bms[0]["entry_id"].is_null());

    // Over-cap logical_id (>4096 B) and revision_id (>256 B) must be omitted (null), never truncated.
    assert!(bms[1]["expected_logical_id"].is_null());
    assert!(bms[1]["expected_revision_id"].is_null());
    assert_eq!(bms[1]["expected_state"], "active");

    // Log bookmark has entry_id and no canonical expectations.
    assert_eq!(bms[2]["class"], "log");
    assert!(bms[2]["entry_id"].as_str().unwrap().parse::<i64>().unwrap() > 0);
    assert!(bms[2]["expected_logical_id"].is_null());
    assert!(bms[2]["expected_revision_id"].is_null());
    assert!(bms[2]["expected_state"].is_null());
    assert!(bms[2]["expected_superseded"].is_null());

    // 4. Existing file cannot be overwritten; symlinks & traversal paths refused.
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "workspace_save",
                "destination": ws_path.to_string_lossy(),
                "saved_queries": [],
                "bookmarks": [],
            }),
        )
        .unwrap_err(),
        "destination_unavailable"
    );
    let sym = out_dir.path().join("link.json");
    std::os::unix::fs::symlink(out_dir.path().join("target.json"), &sym).unwrap();
    assert_eq!(
        dispatch(
            &mut reader,
            json!({
                "op": "workspace_save",
                "destination": sym.to_string_lossy(),
                "saved_queries": [],
                "bookmarks": [],
            }),
        )
        .unwrap_err(),
        "invalid_destination"
    );
    for bad in [
        format!("{}/", out_dir.path().display()),
        format!("{}/../escape.json", out_dir.path().display()),
        path.to_string_lossy().to_string(),
        format!("{}-wal", path.display()),
    ] {
        assert_eq!(
            dispatch(
                &mut reader,
                json!({
                    "op": "workspace_save",
                    "destination": bad,
                    "saved_queries": [],
                    "bookmarks": [],
                }),
            )
            .unwrap_err(),
            "invalid_destination",
            "expected invalid_destination for {bad}"
        );
    }

    // 5. Unpermitted row (under --no-show-inactive after live deletion) refuses workspace_save.
    let mut no_inactive = Reader::new(
        Session::attach(
            &path,
            Policy { no_show_inactive: true, show_erased: false, show_payloads: false },
        )
        .unwrap(),
    );
    let h_active = find_node_handle(&mut no_inactive, "alpha");
    {
        let opened = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();
        opened.engine.transition("alpha", LifecycleState::Deleted, None).unwrap();
        opened.engine.close().unwrap();
    }
    let refused = dispatch(
        &mut no_inactive,
        json!({
            "op": "workspace_save",
            "destination": out_dir.path().join("refused.json").to_string_lossy(),
            "saved_queries": [],
            "bookmarks": [{"id": "b-del", "label": "Deleted alpha", "handle": h_active}],
        }),
    )
    .unwrap_err();
    assert_eq!(refused, "refused");
    assert!(!out_dir.path().join("refused.json").exists());
}

#[test]
fn is40_01_workspace_validate_schema_db_mismatch_and_saved_query_validators() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::database(dir.path());
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let db_id = reader.session.database_id.clone();

    let base = || {
        json!({
            "format": WORKSPACE_FORMAT,
            "version": WORKSPACE_VERSION,
            "database_id": db_id,
            "schema_version": fathomdb_schema::SCHEMA_VERSION,
            "saved_at_epoch_ms": "1735689600000",
            "saved_policy": {"no_show_inactive": false, "show_erased": false, "show_payloads": false},
            "saved_queries": [],
            "bookmarks": [],
        })
    };

    // Format and version must be checked BEFORE schema_version -> invalid_workspace!
    let mut bad_fmt = base();
    bad_fmt["format"] = json!("wrong-format");
    bad_fmt["schema_version"] = json!(999);
    assert_eq!(
        dispatch_result(&mut reader, json!({"op": "workspace_validate", "workspace": bad_fmt}))
            .unwrap_err()
            .error,
        "invalid_workspace"
    );

    let mut bad_ver = base();
    bad_ver["version"] = json!(2);
    bad_ver["schema_version"] = json!(999);
    assert_eq!(
        dispatch_result(&mut reader, json!({"op": "workspace_validate", "workspace": bad_ver}))
            .unwrap_err()
            .error,
        "invalid_workspace"
    );

    // Wrong schema_version with valid format/version -> unsupported_schema with observed_schema.
    let mut bad_schema = base();
    bad_schema["schema_version"] = json!(99);
    let schema_err =
        dispatch_result(&mut reader, json!({"op": "workspace_validate", "workspace": bad_schema}))
            .unwrap_err();
    assert_eq!(schema_err.error, "unsupported_schema");
    assert_eq!(schema_err.observed_schema, Some(99));

    // Wrong database_id -> database_mismatch.
    let mut bad_db = base();
    bad_db["database_id"] = json!("other-database-id");
    assert_eq!(
        dispatch_result(&mut reader, json!({"op": "workspace_validate", "workspace": bad_db}))
            .unwrap_err()
            .error,
        "database_mismatch"
    );

    // All 6 allowlisted saved_query ops pass when well-formed.
    let mut all_valid = base();
    all_valid["saved_queries"] = json!([
        {"id": "q1", "label": "Nodes", "op": "page", "request": {"op": "page", "class": "node", "after": "0", "limit": 20, "filter": {"state": "active"}}},
        {"id": "q2", "label": "Lexical", "op": "lexical", "request": {"op": "lexical", "route": "body", "query": "hello", "property": null, "limit": 10}},
        {"id": "q3", "label": "Serving", "op": "serving", "request": {"op": "serving", "query": "hello", "limit": 10}},
        {"id": "q4", "label": "Dist", "op": "distributions", "request": {"op": "distributions", "class": "node", "max_rows": 500}},
        {"id": "q5", "label": "FTS", "op": "lexical_stored_history", "request": {"op": "lexical_stored_history", "table": "search_index", "after": "0", "limit": 25}},
        {"id": "q6", "label": "Receipts", "op": "actuation_receipts", "request": {"op": "actuation_receipts", "limit": 50, "outcome": "committed"}}
    ]);
    let ok = dispatch(&mut reader, json!({"op": "workspace_validate", "workspace": all_valid}))
        .expect("valid workspace with all 6 ops");
    assert_eq!(ok["status"], "complete");
    assert_eq!(ok["summary"]["saved_queries"], 6);

    // Invalid saved queries must be rejected with invalid_workspace.
    let bad_queries = vec![
        // Non-allowlisted op
        json!({"id": "b1", "label": "Backup", "op": "database_backup", "request": {"op": "database_backup", "destination": "/tmp/x"}}),
        // Mismatched op
        json!({"id": "b2", "label": "Mismatch", "op": "page", "request": {"op": "distributions", "class": "node"}}),
        // actuation_receipts with session-local after cursor
        json!({"id": "b3", "label": "Cursor", "op": "actuation_receipts", "request": {"op": "actuation_receipts", "after": "r0123456789abcdef0123456789abcdef"}}),
        // Extra unknown field inside request
        json!({"id": "b4", "label": "Unknown", "op": "page", "request": {"op": "page", "class": "node", "after": "0", "limit": 10, "filter": {}, "extra": 1}}),
        // Negative page after
        json!({"id": "b5", "label": "NegAfter", "op": "page", "request": {"op": "page", "class": "node", "after": "-1", "limit": 10, "filter": {}}}),
        // bm25f + collapse
        json!({"id": "b6", "label": "Bm25fCollapse", "op": "lexical", "request": {"op": "lexical", "route": "bm25f", "query": "hi", "property": null, "limit": 10, "collapse": {"collapse_by": "source_id", "max_per_group": 1}}}),
        // non-canonical distributions
        json!({"id": "b7", "label": "LogDist", "op": "distributions", "request": {"op": "distributions", "class": "log"}}),
        // invalid FTS table
        json!({"id": "b8", "label": "BadTable", "op": "lexical_stored_history", "request": {"op": "lexical_stored_history", "table": "canonical_nodes"}}),
    ];
    for bq in bad_queries {
        let mut ws = base();
        ws["saved_queries"] = json!([bq]);
        assert_eq!(
            dispatch(&mut reader, json!({"op": "workspace_validate", "workspace": ws}))
                .unwrap_err(),
            "invalid_workspace",
            "expected invalid_workspace for query {bq}"
        );
    }

    // Oversized workspace (>512 KiB) -> budget_exhausted.
    let mut huge = base();
    huge["saved_queries"] = json!([
        {"id": "q-huge", "label": "x".repeat(600_000), "op": "page", "request": {"op": "page", "class": "node", "after": "0", "limit": 10, "filter": {}}}
    ]);
    assert_eq!(
        dispatch(&mut reader, json!({"op": "workspace_validate", "workspace": huge})).unwrap_err(),
        "budget_exhausted"
    );
}

#[test]
fn is40_01_workspace_validate_drift_and_oracle_free_d01_and_100_bookmarks_budget() {
    fathomdb_engine::configure_runtime(fathomdb_engine::RuntimeSqliteMode::Diagnostics).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("drift-d01.sqlite");
    {
        let cfg = EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
            ..EngineConfig::default()
        };
        let engine = Arc::new(
            Engine::open_with_choice_and_config(&db_path, EmbedderChoice::None, cfg)
                .unwrap()
                .engine,
        );
        let erased_node = fixtures::node_with(
            "document",
            Some("n-erased"),
            "will be queued for erasure",
            "src:erase",
            fathomdb_engine::InitialState::Active,
            None,
            None,
            None,
        );
        let mut ops = vec![
            fixtures::node("n-valid", "stays valid"),
            fixtures::node("n-state-drift", "will transition deleted"),
            fixtures::node("n-superseded", "v1 body"),
            erased_node,
        ];
        for i in 0..100 {
            ops.push(fixtures::node(&format!("bulk-{i:03}"), "compact bookmark payload"));
        }
        engine.write(&ops).unwrap();
        engine.close().unwrap();
    }

    // Save workspace BEFORE live mutations.
    let out_dir = tempfile::tempdir().unwrap();
    let ws_path = out_dir.path().join("before.json");
    {
        let mut reader = Reader::new(Session::attach(&db_path, Policy::default()).unwrap());
        let h_valid = find_node_handle(&mut reader, "n-valid");
        let h_state = find_node_handle(&mut reader, "n-state-drift");
        let h_sup = find_node_handle(&mut reader, "n-superseded");
        let h_erased = find_node_handle(&mut reader, "n-erased");

        dispatch(
            &mut reader,
            json!({
                "op": "workspace_save",
                "destination": ws_path.to_string_lossy(),
                "saved_queries": [],
                "bookmarks": [
                    {"id": "b-valid", "label": "Valid", "handle": h_valid},
                    {"id": "b-state", "label": "StateDrift", "handle": h_state},
                    {"id": "b-sup", "label": "Superseded", "handle": h_sup},
                    {"id": "b-erased", "label": "Erased", "handle": h_erased},
                ],
            }),
        )
        .expect("save initial workspace");
    }

    // Perform live mutations:
    // 1. Transition n-state-drift -> Deleted
    // 2. Supersede n-superseded (write v2)
    // 3. Queue physical erasure on n-erased cursor
    {
        let cfg = EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
            ..EngineConfig::default()
        };
        let engine = Arc::new(
            Engine::open_with_choice_and_config(&db_path, EmbedderChoice::None, cfg)
                .unwrap()
                .engine,
        );
        engine.transition("n-state-drift", LifecycleState::Deleted, None).unwrap();
        engine.write(&[fixtures::node("n-superseded", "v2 body")]).unwrap();
        let mut maint = engine.begin_erasure_maintenance(1000).unwrap();
        match maint
            .queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src:erase".into() },
                "0123456789abcdef0123456789abcdef",
            )
            .unwrap()
        {
            QueueResult::Accepted { .. } => {}
            other => panic!("expected Accepted, got {other:?}"),
        }
        maint.close().unwrap();
        drop(maint);
        engine.close().unwrap();
    }

    let mut ws: Value = serde_json::from_slice(&std::fs::read(&ws_path).unwrap()).unwrap();
    // Append a missing bookmark to test oracle-freedom against deleted/erased bookmarks.
    ws["bookmarks"].as_array_mut().unwrap().push(json!({
        "id": "b-missing",
        "label": "Missing",
        "class": "node",
        "write_cursor": "99999999",
        "entry_id": null,
        "scope": "",
        "expected_revision_id": null,
        "expected_logical_id": "does-not-exist",
        "expected_state": "active",
        "expected_superseded": false,
    }));

    // Restore under default policy (inactive visible, erased withheld):
    let mut default_reader = Reader::new(Session::attach(&db_path, Policy::default()).unwrap());
    let restored_default =
        dispatch(&mut default_reader, json!({"op": "workspace_validate", "workspace": ws.clone()}))
            .expect("validate default");
    let bms_def = restored_default["bookmarks"].as_array().unwrap();
    assert_eq!(bms_def[0]["status"], "valid");
    assert!(bms_def[0]["handle"].as_str().is_some());
    assert_eq!(bms_def[1]["status"], "changed");
    assert_eq!(bms_def[1]["changes"], json!(["state_changed"]));
    assert_eq!(bms_def[2]["status"], "changed");
    assert_eq!(bms_def[2]["changes"], json!(["superseded_changed"]));
    // Erased & Missing must be identically withheld_or_missing!
    for idx in [3, 4] {
        assert_eq!(bms_def[idx]["status"], "withheld_or_missing");
        assert!(bms_def[idx]["handle"].is_null());
        assert!(bms_def[idx]["record"].is_null());
        assert_eq!(bms_def[idx]["changes"], json!([]));
    }

    // Restore under --no-show-inactive: b-state, b-sup, b-erased, b-missing MUST ALL produce uniform withheld_or_missing!
    let mut restricted_reader = Reader::new(
        Session::attach(
            &db_path,
            Policy { no_show_inactive: true, show_erased: false, show_payloads: false },
        )
        .unwrap(),
    );
    let restored_restricted =
        dispatch(&mut restricted_reader, json!({"op": "workspace_validate", "workspace": ws}))
            .expect("validate restricted");
    assert_eq!(restored_restricted["policy_differs"], true);
    let bms_res = restored_restricted["bookmarks"].as_array().unwrap();
    assert_eq!(bms_res[0]["status"], "valid");
    let projection = |bm: &Value| {
        json!({
            "status": bm["status"],
            "changes": bm["changes"],
            "handle": bm["handle"],
            "record": bm["record"],
        })
    };
    let expected_withheld =
        json!({"status": "withheld_or_missing", "changes": [], "handle": null, "record": null});
    for (idx, bm) in bms_res.iter().enumerate().take(5).skip(1) {
        assert_eq!(
            projection(bm),
            expected_withheld,
            "oracle-freedom violated on bookmark index {idx}: {bm}"
        );
    }

    // Test NULL logical_id column via COALESCE SQL equality -> cleanly reports "changed" (not error).
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute("UPDATE canonical_nodes SET logical_id = NULL WHERE logical_id='n-valid'", [])
            .unwrap();
    }
    let mut null_ws: Value = serde_json::from_slice(&std::fs::read(&ws_path).unwrap()).unwrap();
    null_ws["bookmarks"] = json!([null_ws["bookmarks"][0].clone()]);
    let null_res =
        dispatch(&mut default_reader, json!({"op": "workspace_validate", "workspace": null_ws}))
            .expect("NULL logical_id must evaluate cleanly to changed");
    assert_eq!(null_res["bookmarks"][0]["status"], "changed");
    assert_eq!(null_res["bookmarks"][0]["changes"], json!(["logical_id_changed"]));

    // 100 bookmarks + 64 saved queries must stay comfortably under RESPONSE (2 MiB).
    let mut bulk_reader = Reader::new(Session::attach(&db_path, Policy::default()).unwrap());
    let mut bulk_handles = Vec::new();
    let page = dispatch(
        &mut bulk_reader,
        json!({"op": "page", "class": "node", "after": "0", "limit": 150, "filter": {}}),
    )
    .unwrap();
    for item in page["items"].as_array().unwrap() {
        if item["logical_id"].as_str().is_some_and(|s| s.starts_with("bulk-")) {
            bulk_handles.push(item["handle"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(bulk_handles.len(), 100);
    let bulk_queries: Vec<Value> = (0..64)
        .map(|i| {
            json!({
                "id": format!("q-{i:02}"),
                "label": format!("Saved query {i}"),
                "op": "page",
                "request": {"op": "page", "class": "node", "after": "0", "limit": 50, "filter": {"kind": "note"}}
            })
        })
        .collect();
    let bulk_bms: Vec<Value> = bulk_handles
        .iter()
        .enumerate()
        .map(|(i, h)| json!({"id": format!("b-{i:03}"), "label": format!("Bulk {i}"), "handle": h}))
        .collect();
    let bulk_ws_path = out_dir.path().join("bulk-100.json");
    dispatch(
        &mut bulk_reader,
        json!({
            "op": "workspace_save",
            "destination": bulk_ws_path.to_string_lossy(),
            "saved_queries": bulk_queries,
            "bookmarks": bulk_bms,
        }),
    )
    .expect("save 100 bookmarks + 64 queries");
    let bulk_ws: Value = serde_json::from_slice(&std::fs::read(&bulk_ws_path).unwrap()).unwrap();
    let bulk_validated =
        dispatch(&mut bulk_reader, json!({"op": "workspace_validate", "workspace": bulk_ws}))
            .expect("validate 100 bookmarks + 64 queries under 2 MiB");
    let envelope_bytes = serde_json::to_vec(&bulk_validated).unwrap().len();
    assert!(
        envelope_bytes < RESPONSE,
        "100 bookmarks + 64 queries must fit under 2 MiB: {envelope_bytes}"
    );
    assert_eq!(bulk_validated["summary"]["valid"], 100);
    assert_eq!(bulk_validated["summary"]["saved_queries"], 64);
}

#[test]
fn is40_02_filtered_export_browse_handles_csv_neutralization_and_d01() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = fixtures::diagnostics_deep_0840(dir.path());

    // Add formula injection rows, a 2 MiB body row, and a non-UTF-8 blob row directly.
    {
        let opened = Engine::open_with_choice(&db_path, EmbedderChoice::None).unwrap();
        let big_body = "A".repeat(2 * 1024 * 1024);
        opened
            .engine
            .write(&[
                fixtures::node("=1+1", " =cmd|' /C calc'!A0"),
                fixtures::node("formula-nl", "\n=HYPERLINK(\"http://evil\")"),
                fixtures::node("formula-tab", "\t+2+3\0nul-tail"),
                fixtures::node("big-body", &big_body),
                fixtures::node("non-utf8-node", "placeholder"),
            ])
            .unwrap();
        opened.engine.close().unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE canonical_nodes SET body = X'FFFE8081' WHERE logical_id = 'non-utf8-node'",
            [],
        )
        .unwrap();
    }

    let out_dir = tempfile::tempdir().unwrap();
    let mut reader = Reader::new(Session::attach(&db_path, Policy::default()).unwrap());

    // 1. Browse mode with property_predicates in NDJSON.
    let ndjson_path = out_dir.path().join("browse-pred.ndjson");
    let nd_resp = dispatch(
        &mut reader,
        json!({
            "op": "filtered_export",
            "destination": ndjson_path.to_string_lossy(),
            "format": "ndjson",
            "source": {
                "mode": "browse",
                "class": "node",
                "filter": {
                    "state": "active",
                    "property_predicates": [{"key": "priority", "op": "gte", "value": 5}]
                }
            },
            "include_body_preview": true,
            "max_rows": 100
        }),
    )
    .expect("ndjson browse export");
    assert_eq!(nd_resp["status"], "complete");
    let exported_count = nd_resp["rows_exported"].as_u64().unwrap() as usize;
    assert!(exported_count >= 1);
    let nd_text = std::fs::read_to_string(&ndjson_path).unwrap();
    let lines: Vec<&str> = nd_text.lines().collect();
    assert_eq!(lines.len(), exported_count + 1);
    for line in &lines[..exported_count] {
        let row: Value = serde_json::from_str(line).expect("valid ndjson row");
        assert_eq!(row["class"], "node");
        assert_eq!(row["state"], "active");
    }
    let footer: Value = serde_json::from_str(lines.last().unwrap()).expect("valid ndjson footer");
    assert_eq!(footer["_export_footer"]["status"], "complete");
    assert_eq!(footer["_export_footer"]["rows_exported"], exported_count);

    // 2. Browse mode CSV with formula neutralization, NUL replacement, 4096 B cap, and non-UTF-8 handling.
    let csv_path = out_dir.path().join("formulas.csv");
    let csv_resp = dispatch(
        &mut reader,
        json!({
            "op": "filtered_export",
            "destination": csv_path.to_string_lossy(),
            "format": "csv",
            "source": {"mode": "browse", "class": "node", "filter": {}},
            "include_body_preview": true,
            "max_rows": 1000
        }),
    )
    .expect("csv browse export");
    assert_eq!(csv_resp["status"], "complete");
    assert_eq!(csv_resp["csv_formula_neutralized"], true);
    let csv_raw = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv_raw.contains("\r\n"), "CSV must use RFC 4180 CRLF");
    assert!(!csv_raw.contains('\0'), "CSV must replace NUL bytes with U+FFFD");
    assert!(csv_raw.contains("'=1+1"), "leading '=' must be neutralized");
    assert!(csv_raw.contains("' =cmd"), "leading-space formula must be neutralized");
    assert!(csv_raw.contains("'\n=HYPERLINK"), "leading-newline formula must be neutralized");
    assert!(
        csv_raw.contains("'\t+2+3\u{FFFD}nul-tail"),
        "leading-tab formula and NUL must be handled"
    );

    // 3. JSON mode on big-body + non-utf8-node via Handles mode (with deduplication!).
    let h_big = find_node_handle(&mut reader, "big-body");
    let h_non_utf8 = find_node_handle(&mut reader, "non-utf8-node");
    let json_path = out_dir.path().join("handles.json");
    let json_resp = dispatch(
        &mut reader,
        json!({
            "op": "filtered_export",
            "destination": json_path.to_string_lossy(),
            "format": "json",
            "source": {
                "mode": "handles",
                "handles": [h_big, h_non_utf8, h_big]
            },
            "include_body_preview": true
        }),
    )
    .expect("json handles export");
    assert_eq!(json_resp["status"], "complete");
    assert_eq!(json_resp["rows_exported"], 2, "duplicate handle must be deduplicated");
    let parsed_json: Value = serde_json::from_slice(&std::fs::read(&json_path).unwrap()).unwrap();
    assert_eq!(parsed_json["format"], "fathomdb-inspector-filtered-export-v1");
    let items = parsed_json["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["logical_id"], "big-body");
    assert_eq!(items[0]["body_bytes"], 2 * 1024 * 1024);
    assert_eq!(items[0]["body_preview"].as_str().unwrap().len(), MAX_BODY_PREVIEW_BYTES);
    assert_eq!(items[0]["body_preview_state"], "ok");
    assert_eq!(items[0]["body_truncated"], true);
    assert_eq!(items[1]["logical_id"], "non-utf8-node");
    assert!(items[1]["body_preview"].is_null());
    assert_eq!(items[1]["body_preview_state"], "non_utf8");
    assert_eq!(parsed_json["summary"]["status"], "complete");

    // 4. Handles mode per-handle fresh ReadConnection catches mid-session deletion under --no-show-inactive!
    let d01_dir = tempfile::tempdir().unwrap();
    let d01_db = fixtures::database(d01_dir.path());
    {
        let opened = Engine::open_with_choice(&d01_db, EmbedderChoice::None).unwrap();
        opened
            .engine
            .write(&[
                fixtures::node("stay-active", "active body"),
                fixtures::node("will-delete", "deleted body"),
            ])
            .unwrap();
        opened.engine.close().unwrap();
    }
    let mut no_inactive = Reader::new(
        Session::attach(
            &d01_db,
            Policy { no_show_inactive: true, show_erased: false, show_payloads: false },
        )
        .unwrap(),
    );
    let h_live = find_node_handle(&mut no_inactive, "stay-active");
    let h_will_delete = find_node_handle(&mut no_inactive, "will-delete");
    {
        let opened = Engine::open_with_choice(&d01_db, EmbedderChoice::None).unwrap();
        opened.engine.transition("will-delete", LifecycleState::Deleted, None).unwrap();
        opened.engine.close().unwrap();
    }
    let d01_path = out_dir.path().join("handles-d01.json");
    let d01_resp = dispatch(
        &mut no_inactive,
        json!({
            "op": "filtered_export",
            "destination": d01_path.to_string_lossy(),
            "format": "json",
            "source": {"mode": "handles", "handles": [h_live, h_will_delete]},
            "include_body_preview": false
        }),
    )
    .expect("d01 handles export");
    assert_eq!(d01_resp["status"], "complete");
    assert_eq!(d01_resp["rows_exported"], 1);
    assert_eq!(d01_resp["withheld_rows"], 1);
    let d01_json: Value = serde_json::from_slice(&std::fs::read(&d01_path).unwrap()).unwrap();
    assert_eq!(d01_json["items"].as_array().unwrap().len(), 1);
    assert_eq!(d01_json["items"][0]["logical_id"], "stay-active");
    assert_eq!(d01_json["items"][0]["body_preview_state"], "omitted");

    // 5. 0 visible rows produces valid empty files across all 3 formats with status="complete".
    for (fmt, name) in [("ndjson", "empty.ndjson"), ("json", "empty.json"), ("csv", "empty.csv")] {
        let p = out_dir.path().join(name);
        let r = dispatch(
            &mut reader,
            json!({
                "op": "filtered_export",
                "destination": p.to_string_lossy(),
                "format": fmt,
                "source": {"mode": "browse", "class": "node", "filter": {"kind": "no-such-kind-xyz"}},
            }),
        )
        .expect("0-row export must succeed");
        assert_eq!(r["status"], "complete");
        assert_eq!(r["rows_exported"], 0);
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.is_empty(), "0-row {fmt} export must write valid framing/header");
        match fmt {
            "ndjson" => {
                let v: Value = serde_json::from_str(raw.trim()).unwrap();
                assert_eq!(v["_export_footer"]["rows_exported"], 0);
            }
            "json" => {
                let v: Value = serde_json::from_str(&raw).unwrap();
                assert_eq!(v["items"].as_array().unwrap().len(), 0);
                assert_eq!(v["summary"]["rows_exported"], 0);
            }
            "csv" => {
                assert!(raw.starts_with("class,scope,write_cursor,"));
                assert!(raw.ends_with("\r\n"));
            }
            _ => unreachable!(),
        }
    }

    // 6. Attribute handle in Handles mode -> unsupported_constraint; unknown -> reference_expired.
    let linked_dir = tempfile::tempdir().unwrap();
    let linked_db = fixtures::database(linked_dir.path());
    fixtures::add_related(&linked_db);
    let mut linked_reader = Reader::new(Session::attach(&linked_db, Policy::default()).unwrap());
    let derived_h = find_node_handle(&mut linked_reader, "derived");
    let assoc =
        dispatch(&mut linked_reader, json!({"op": "associations", "handle": derived_h})).unwrap();
    let attr_h = assoc["attributes"][0]["handle"].as_str().unwrap().to_string();
    assert_eq!(
        dispatch(
            &mut linked_reader,
            json!({
                "op": "filtered_export",
                "destination": out_dir.path().join("attr-export.json").to_string_lossy(),
                "format": "json",
                "source": {"mode": "handles", "handles": [attr_h]},
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );
    assert_eq!(
        dispatch(
            &mut linked_reader,
            json!({
                "op": "filtered_export",
                "destination": out_dir.path().join("exp-export.json").to_string_lossy(),
                "format": "json",
                "source": {"mode": "handles", "handles": ["deadbeef"]},
            }),
        )
        .unwrap_err(),
        "reference_expired"
    );
}

#[test]
fn is40_02_filtered_export_footer_reserve_byte_cap_cancel_and_write_failure() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = fixtures::database(dir.path());
    {
        let opened = Engine::open_with_choice(&db_path, EmbedderChoice::None).unwrap();
        let ops: Vec<_> = (0..30)
            .map(|i| fixtures::node(&format!("cap-node-{i:02}"), &"X".repeat(200)))
            .collect();
        opened.engine.write(&ops).unwrap();
        opened.engine.close().unwrap();
    }
    let out_dir = tempfile::tempdir().unwrap();
    let mut reader = Reader::new(Session::attach(&db_path, Policy::default()).unwrap());

    // 1. Tight byte cap with FOOTER_RESERVE=4096 produces syntactically valid truncated JSON and NDJSON <= max_bytes.
    for fmt in ["json", "ndjson"] {
        let prepared = reader
            .prepare_filtered_export(FilteredExportRequest {
                destination: out_dir.path().join(format!("cap.{fmt}")).to_string_lossy().into(),
                format: fmt.into(),
                source: FilteredExportSource::Browse {
                    class: Class::Node,
                    filter: Box::new(Filter::default()),
                    after: None,
                },
                include_body_preview: true,
                max_rows: Some(100),
            })
            .unwrap();
        let tight_cap = FOOTER_RESERVE + 1800;
        let mut buf = Vec::new();
        let res = reader
            .filtered_export_to_writer(&prepared, &mut buf, tight_cap, FOOTER_RESERVE, || false)
            .unwrap();
        assert_eq!(res["status"], "partial");
        assert_eq!(res["truncated"], true);
        assert_eq!(res["truncation_reason"], "export_byte_cap");
        assert!(buf.len() <= tight_cap, "output {} exceeded cap {tight_cap}", buf.len());
        assert!(res["rows_exported"].as_u64().unwrap() >= 1);
        let text = String::from_utf8(buf).unwrap();
        if fmt == "json" {
            let parsed: Value =
                serde_json::from_str(&text).expect("truncated json must parse cleanly");
            assert_eq!(parsed["summary"]["truncation_reason"], "export_byte_cap");
        } else {
            let lines: Vec<&str> = text.lines().collect();
            let footer: Value = serde_json::from_str(lines.last().unwrap())
                .expect("truncated ndjson must have valid footer");
            assert_eq!(footer["_export_footer"]["truncation_reason"], "export_byte_cap");
        }
    }

    // 2. Mid-stream cancel stops fail-closed with status="cancelled" and NO closing footer.
    let prepared_cancel = reader
        .prepare_filtered_export(FilteredExportRequest {
            destination: out_dir.path().join("cancel.ndjson").to_string_lossy().into(),
            format: "ndjson".into(),
            source: FilteredExportSource::Browse {
                class: Class::Node,
                filter: Box::new(Filter::default()),
                after: None,
            },
            include_body_preview: false,
            max_rows: Some(100),
        })
        .unwrap();
    let mut calls = 0usize;
    let mut cancel_buf = Vec::new();
    let cancel_res = reader
        .filtered_export_to_writer(
            &prepared_cancel,
            &mut cancel_buf,
            1024 * 1024,
            FOOTER_RESERVE,
            || {
                calls += 1;
                calls > 3
            },
        )
        .unwrap();
    assert_eq!(cancel_res["status"], "cancelled");
    assert_eq!(cancel_res["error"], "cancelled");
    assert!(!String::from_utf8_lossy(&cancel_buf).contains("_export_footer"));

    // 3. Mid-stream write error fails closed with status="partial" (NEVER "complete").
    struct FailAfter {
        remaining: usize,
        written: Vec<u8>,
    }
    impl Write for FailAfter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.remaining == 0 {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "simulated failure"));
            }
            let n = buf.len().min(self.remaining);
            self.written.extend_from_slice(&buf[..n]);
            self.remaining -= n;
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut failing = FailAfter { remaining: 600, written: Vec::new() };
    let fail_res = reader
        .filtered_export_to_writer(
            &prepared_cancel,
            &mut failing,
            1024 * 1024,
            FOOTER_RESERVE,
            || false,
        )
        .unwrap();
    assert_eq!(fail_res["status"], "partial");
    assert_eq!(fail_res["error"], "export_failed");
    assert!(!String::from_utf8_lossy(&failing.written).contains("_export_footer"));
}

fn parse_rfc4180_csv(raw: &str) -> Vec<Vec<String>> {
    let bytes = raw.as_bytes();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let mut field = String::new();
        if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'"' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                        field.push('"');
                        i += 2;
                    } else {
                        i += 1;
                        break;
                    }
                } else {
                    let ch = raw[i..].chars().next().unwrap();
                    field.push(ch);
                    i += ch.len_utf8();
                }
            }
        } else {
            while i < bytes.len() && bytes[i] != b',' && bytes[i] != b'\r' && bytes[i] != b'\n' {
                let ch = raw[i..].chars().next().unwrap();
                field.push(ch);
                i += ch.len_utf8();
            }
        }
        row.push(field);
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'\r' && bytes[i + 1] == b'\n' {
            i += 2;
            rows.push(std::mem::take(&mut row));
        } else {
            panic!("expected RFC 4180 CRLF row terminator at byte {i}");
        }
    }
    assert!(row.is_empty(), "trailing partial CSV row");
    rows
}

#[test]
fn is40_fix1_csv_crlf_formula_roundtrip_save_receipts_after_and_telemetry_withheld() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = fixtures::database(dir.path());
    fixtures::add_erasure_cases(&db_path);
    {
        let opened = Engine::open_with_choice(&db_path, EmbedderChoice::None).unwrap();
        opened
            .engine
            .write(&[
                fixtures::node("csv-crlf-formula", "\r\n+1"),
                fixtures::node("csv-quoted-comma", "hello, \"quoted\" world"),
            ])
            .unwrap();
        opened.engine.close().unwrap();
    }

    let out_dir = tempfile::tempdir().unwrap();
    let mut reader = Reader::new(Session::attach(&db_path, Policy::default()).unwrap());

    // 1. RFC 4180 CSV round-trip parse verifying `\r\n+1` neutralization and quoted/comma escaping.
    let csv_path = out_dir.path().join("rfc4180-roundtrip.csv");
    let csv_res = dispatch(
        &mut reader,
        json!({
            "op": "filtered_export",
            "destination": csv_path.to_string_lossy(),
            "format": "csv",
            "source": {"mode": "browse", "class": "node", "filter": {}},
            "include_body_preview": true,
        }),
    )
    .expect("csv export");
    assert_eq!(csv_res["status"], "complete");
    assert_eq!(csv_res["csv_formula_neutralized"], true);
    let parsed_rows = parse_rfc4180_csv(&std::fs::read_to_string(&csv_path).unwrap());
    assert_eq!(parsed_rows[0].len(), 18, "CSV header must have 18 columns");
    let crlf_row = parsed_rows
        .iter()
        .skip(1)
        .find(|r| r[9] == "csv-crlf-formula")
        .expect("csv-crlf-formula row");
    assert_eq!(crlf_row.len(), 18);
    assert_eq!(crlf_row[17], "'\r\n+1", "leading CRLF + formula must be neutralized");
    let comma_row = parsed_rows
        .iter()
        .skip(1)
        .find(|r| r[9] == "csv-quoted-comma")
        .expect("csv-quoted-comma row");
    assert_eq!(comma_row.len(), 18);
    assert_eq!(comma_row[17], "hello, \"quoted\" world");

    // 2. workspace_save must reject actuation_receipts saved query carrying a session-local `after` cursor.
    let bad_save = dispatch(
        &mut reader,
        json!({
            "op": "workspace_save",
            "destination": out_dir.path().join("bad-receipt-after.json").to_string_lossy(),
            "saved_queries": [{
                "id": "q-bad-cursor",
                "label": "Receipts with cursor",
                "op": "actuation_receipts",
                "request": {
                    "op": "actuation_receipts",
                    "after": "r0123456789abcdef0123456789abcdef",
                    "limit": 50
                }
            }],
            "bookmarks": []
        }),
    )
    .unwrap_err();
    assert_eq!(bad_save, "invalid_workspace");
    assert!(!out_dir.path().join("bad-receipt-after.json").exists());

    // 3. Telemetry row (erasure_pending_redaction in operational_mutations) restores as uniform
    //    `withheld_or_missing` under default policy (show_payloads=false).
    let (tele_entry_id, tele_cursor, tele_scope): (i64, i64, String) = {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.query_row(
            "SELECT id, write_cursor, scope FROM operational_mutations WHERE collection_name='erasure_pending_redaction' LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("telemetry mutation row in erasure fixture")
    };
    let tele_ws = json!({
        "format": WORKSPACE_FORMAT,
        "version": WORKSPACE_VERSION,
        "database_id": reader.session.database_id,
        "schema_version": fathomdb_schema::SCHEMA_VERSION,
        "saved_at_epoch_ms": "1735689600000",
        "saved_policy": {"no_show_inactive": false, "show_erased": false, "show_payloads": true},
        "saved_queries": [],
        "bookmarks": [
            {
                "id": "b-tele",
                "label": "Telemetry mutation",
                "class": "log",
                "write_cursor": tele_cursor.to_string(),
                "entry_id": tele_entry_id.to_string(),
                "scope": tele_scope,
                "expected_revision_id": null,
                "expected_logical_id": null,
                "expected_state": null,
                "expected_superseded": null
            },
            {
                "id": "b-missing-log",
                "label": "Missing mutation",
                "class": "log",
                "write_cursor": "99999999",
                "entry_id": "99999999",
                "scope": "",
                "expected_revision_id": null,
                "expected_logical_id": null,
                "expected_state": null,
                "expected_superseded": null
            }
        ]
    });
    let tele_res = dispatch(&mut reader, json!({"op": "workspace_validate", "workspace": tele_ws}))
        .expect("validate telemetry workspace");
    let bms = tele_res["bookmarks"].as_array().unwrap();
    for idx in [0, 1] {
        assert_eq!(bms[idx]["status"], "withheld_or_missing");
        assert!(bms[idx]["handle"].is_null());
        assert!(bms[idx]["record"].is_null());
        assert_eq!(bms[idx]["changes"], json!([]));
    }

    // 4. Pre-preamble cancel leaves 0 bytes written so supervisor unlinks cleanly.
    let prepared_json = reader
        .prepare_filtered_export(FilteredExportRequest {
            destination: out_dir.path().join("pre-cancel.json").to_string_lossy().into(),
            format: "json".into(),
            source: FilteredExportSource::Browse {
                class: Class::Node,
                filter: Box::new(Filter::default()),
                after: None,
            },
            include_body_preview: false,
            max_rows: Some(10),
        })
        .unwrap();
    let mut pre_buf = Vec::new();
    let mut pre_calls = 0usize;
    let pre_res = reader
        .filtered_export_to_writer(
            &prepared_json,
            &mut pre_buf,
            1024 * 1024,
            FOOTER_RESERVE,
            || {
                pre_calls += 1;
                pre_calls >= 2
            },
        )
        .unwrap();
    assert_eq!(pre_res["status"], "cancelled");
    assert_eq!(pre_buf.len(), 0, "pre-preamble cancel must write 0 bytes");
}
