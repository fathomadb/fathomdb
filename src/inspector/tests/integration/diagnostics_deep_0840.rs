use crate::{fixtures, policy::Policy, session::Session, storage::Reader, worker::dispatch};
use fathomdb_engine::{
    check_integrity_bounded_on_connection, CheckIntegrityOpts, DataPlaneIntegrityErrorReasonV1,
    EmbedderChoice, Engine, EngineConfig, EngineError, PhysicalErasurePolicy,
    PhysicalErasureSelector, QueueResult,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn is_opaque_integrity_cursor(cursor: &str) -> bool {
    cursor.len() == 33
        && cursor.starts_with('i')
        && cursor[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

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
fn is30_01_integrity_check_clean_ro_scoped_corrupt_and_interrupt() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::diagnostics_deep_0840(dir.path());

    // 1. Clean DB inside 0555 read-only directory: zero mutation, both full=false and full=true clean.
    let ro_dir = tempfile::tempdir().unwrap();
    let ro_path = ro_dir.path().join("ro.sqlite");
    std::fs::copy(&path, &ro_path).unwrap();
    let before_bytes = std::fs::read(&ro_path).unwrap();
    std::fs::set_permissions(ro_dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();

    let ro_res = std::panic::catch_unwind(|| {
        let mut reader = Reader::new(Session::attach(&ro_path, Policy::default()).unwrap());
        let quick = dispatch(&mut reader, json!({"op": "integrity_check", "full": false}))
            .expect("quick integrity_check on 0555 dir");
        assert_eq!(quick["status"], "complete");
        assert_eq!(quick["available"], true);
        assert_eq!(quick["physical"]["status"], "clean");
        assert_eq!(quick["logical"]["status"], "clean");
        assert_eq!(quick["semantic"]["status"], "clean");

        let full = dispatch(&mut reader, json!({"op": "integrity_check", "full": true}))
            .expect("full integrity_check on 0555 dir");
        assert_eq!(full["status"], "complete");
        assert_eq!(full["available"], true);
        assert_eq!(full["physical"]["status"], "clean");
        assert_eq!(full["logical"]["status"], "clean");
        assert_eq!(full["semantic"]["status"], "clean");

        // Scoped request refuses whole-DB disclosure cleanly.
        let scoped = dispatch(
            &mut reader,
            json!({"op": "integrity_check", "full": true, "scope": "scope-beta"}),
        )
        .expect("scoped integrity_check");
        assert_eq!(scoped["status"], "complete");
        assert_eq!(scoped["available"], false);
        assert_eq!(scoped["reason"], "whole_database_check_redacted_when_scoped");
        assert_eq!(scoped["scope"]["whole_database_available"], false);
        assert_eq!(scoped["physical"]["findings"].as_array().unwrap().len(), 0);
        assert_eq!(scoped["semantic"]["findings"].as_array().unwrap().len(), 0);
    });
    std::fs::set_permissions(ro_dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    ro_res.unwrap();
    assert_eq!(
        std::fs::read(&ro_path).unwrap(),
        before_bytes,
        "0555 RO integrity_check must never mutate DB"
    );

    // 2. Direct SQLITE_INTERRUPT propagation on `check_integrity_bounded_on_connection`
    {
        let mut conn = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let mut ticks = 0u64;
        conn.progress_handler(
            1,
            Some(move || {
                ticks += 1;
                ticks >= 1
            }),
        )
        .unwrap();
        let err =
            check_integrity_bounded_on_connection(&conn, CheckIntegrityOpts { full: true }, 201)
                .expect_err("1-tick progress_handler must interrupt bounded integrity check");
        match err {
            EngineError::DataPlaneIntegrity(dpi) => {
                assert_eq!(dpi.reason, DataPlaneIntegrityErrorReasonV1::IntegrityBoundExceeded);
            }
            other => panic!("expected IntegrityBoundExceeded on SQLITE_INTERRUPT, got {other:?}"),
        }
    }

    // 3. Tampered `_fathomdb_vector_chunks`, broken provenance (`_fathomdb_source_dependencies`),
    //    `E_DANGLING_EDGE_ENDPOINT`, and `E_CROSS_SCOPE_EDGE_ENDPOINT` + D-01 redaction.
    let corrupt_dir = tempfile::tempdir().unwrap();
    let corrupt_path = corrupt_dir.path().join("corrupt.sqlite");
    std::fs::copy(&path, &corrupt_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&corrupt_path).unwrap();
        // Tamper vector chunk live_count so E_CORRUPT_VECTOR_PROJECTION fires.
        conn.execute(
            "UPDATE _fathomdb_vector_chunks SET live_count = live_count + 1 \
             WHERE chunk_id = (SELECT MIN(chunk_id) FROM _fathomdb_vector_chunks)",
            [],
        )
        .unwrap();
        // Break `_fathomdb_source_dependencies` to trigger E_CORRUPT_PROVENANCE_INTEGRITY.
        conn.execute(
            "UPDATE _fathomdb_source_dependencies SET derived_revision_id = 'rev:missing-target' \
             WHERE dependency_id = 'dep:is30:1'",
            [],
        )
        .unwrap();
        // Create a dangling edge AND a cross-scope edge.
        conn.execute(
            "UPDATE canonical_edges SET to_id = 'node:does-not-exist' WHERE logical_id = 'edge:a1-a2'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE canonical_edges SET to_id = 'doc:scope-beta-1' WHERE logical_id = 'edge:b1-g1'",
            [],
        )
        .unwrap();
    }

    // Default policy (`!show_payloads`, `!show_erased`, `!no_show_inactive`):
    let mut reader_def = Reader::new(Session::attach(&corrupt_path, Policy::default()).unwrap());
    let rep_def = dispatch(&mut reader_def, json!({"op": "integrity_check", "full": true}))
        .expect("corrupt integrity_check default policy");
    assert_eq!(rep_def["available"], true);
    let sem_findings = rep_def["semantic"]["findings"].as_array().unwrap();
    let codes: BTreeSet<&str> = sem_findings.iter().filter_map(|f| f["code"].as_str()).collect();
    assert!(codes.contains("E_CORRUPT_VECTOR_PROJECTION"), "codes={codes:?}");
    assert!(codes.contains("E_CORRUPT_PROVENANCE_INTEGRITY"), "codes={codes:?}");
    assert!(codes.contains("E_DANGLING_EDGE_ENDPOINT"), "codes={codes:?}");
    assert!(codes.contains("E_CROSS_SCOPE_EDGE_ENDPOINT"), "codes={codes:?}");

    // Vector projection detail must be redacted under default policy (`!show_payloads`).
    let vec_finding =
        sem_findings.iter().find(|f| f["code"] == "E_CORRUPT_VECTOR_PROJECTION").unwrap();
    assert_eq!(vec_finding["redacted_by_policy"], true);
    assert!(vec_finding["detail"].as_str().unwrap().contains("detail withheld"));

    // Cross-scope edge endpoint emits scope-safe summary (never foreign-scope details).
    let cross_finding =
        sem_findings.iter().find(|f| f["code"] == "E_CROSS_SCOPE_EDGE_ENDPOINT").unwrap();
    assert_eq!(cross_finding["redacted_by_policy"], false);
    assert_eq!(cross_finding["detail"], "cross-scope edge endpoint anomaly");

    // Provenance dependency points to missing revision -> redacted under default policy (`!show_erased`).
    let prov_finding =
        sem_findings.iter().find(|f| f["code"] == "E_CORRUPT_PROVENANCE_INTEGRITY").unwrap();
    assert_eq!(prov_finding["redacted_by_policy"], true);
    assert_eq!(prov_finding["locator"]["kind"], "redacted_table_row");
    assert!(prov_finding["locator"].get("rowid").is_none());

    // With `--show-payloads` (no active erasure), vector projection raw detail is disclosed.
    let mut reader_payloads = Reader::new(
        Session::attach(&corrupt_path, Policy { show_payloads: true, ..Policy::default() })
            .unwrap(),
    );
    let rep_pay = dispatch(&mut reader_payloads, json!({"op": "integrity_check", "full": true}))
        .expect("corrupt integrity_check show_payloads");
    let vec_pay = rep_pay["semantic"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "E_CORRUPT_VECTOR_PROJECTION")
        .unwrap();
    assert_eq!(vec_pay["redacted_by_policy"], false);
    assert!(vec_pay["detail"].as_str().unwrap().contains("mismatch"));

    // With active erasure in `_fathomdb_open_state`, even `--show-payloads` without `--show-erased` redacts vector detail!
    {
        let conn = rusqlite::Connection::open(&corrupt_path).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES('_fathomdb_physical_erasure', '{\"phase\":\"executing\"}')",
            [],
        )
        .unwrap();
    }
    let rep_erasure =
        dispatch(&mut reader_payloads, json!({"op": "integrity_check", "full": true}))
            .expect("corrupt integrity_check active erasure");
    let vec_er = rep_erasure["semantic"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "E_CORRUPT_VECTOR_PROJECTION")
        .unwrap();
    assert_eq!(vec_er["redacted_by_policy"], true);
}

#[test]
fn is30_02_data_plane_integrity_resumable_drift_bound_and_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::diagnostics_deep_0840(dir.path());

    // 1. Clean DB full pass + scoped redaction.
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let clean = dispatch(&mut reader, json!({"op": "data_plane_integrity"}))
        .expect("clean data_plane_integrity");
    assert_eq!(clean["available"], true);
    assert_eq!(clean["complete"], true);
    assert_eq!(clean["findings"].as_array().unwrap().len(), 0);
    assert!(clean["next_cursor"].is_null());
    assert!(clean["read_boundary"]["projection_generation_id"].is_string());

    let scoped =
        dispatch(&mut reader, json!({"op": "data_plane_integrity", "scope": "scope-beta"}))
            .expect("scoped data_plane_integrity");
    assert_eq!(scoped["available"], false);
    assert_eq!(scoped["reason"], "whole_database_check_redacted_when_scoped");

    // 2. Multi-step bounded pagination (`max_work_units: 1`), cursor validation & scope-switch invalidation.
    let step1 = dispatch(
        &mut reader,
        json!({"op": "data_plane_integrity", "max_work_units": 1, "max_findings": 50}),
    )
    .expect("dpi step 1");
    assert_eq!(step1["complete"], false);
    let cursor1 = step1["next_cursor"].as_str().expect("opaque cursor").to_string();
    assert!(is_opaque_integrity_cursor(&cursor1), "cursor={cursor1}");

    // Mismatched max_work_units -> reference_expired
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "data_plane_integrity", "max_work_units": 2, "max_findings": 50, "cursor": cursor1}),
        )
        .unwrap_err(),
        "reference_expired"
    );
    // Mismatched checks -> reference_expired
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "data_plane_integrity", "checks": ["edge_endpoint_integrity"], "max_work_units": 1, "max_findings": 50, "cursor": cursor1}),
        )
        .unwrap_err(),
        "reference_expired"
    );
    // Malformed cursor -> reference_expired
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "data_plane_integrity", "max_work_units": 1, "max_findings": 50, "cursor": "bad-cursor"}),
        )
        .unwrap_err(),
        "reference_expired"
    );

    // Resume to completion with consistent parameters (max_work_units: 2000 for speed after verifying step1->step2!).
    let step2 = dispatch(
        &mut reader,
        json!({"op": "data_plane_integrity", "max_work_units": 1, "max_findings": 50, "cursor": cursor1}),
    )
    .expect("dpi step 2");
    assert_eq!(step2["available"], true);
    let cursor2 = step2["next_cursor"].as_str().expect("step2 cursor").to_string();

    // Switching engine scope invalidates `integrity_cursors`!
    reader.switch_engine_scope("scope-beta").unwrap();
    reader.switch_engine_scope("").unwrap();
    assert_eq!(
        dispatch(
            &mut reader,
            json!({"op": "data_plane_integrity", "max_work_units": 1, "max_findings": 50, "cursor": cursor2}),
        )
        .unwrap_err(),
        "reference_expired"
    );

    // 3. `SnapshotDrifted` -> `reference_expired` when DB mutates between steps.
    let drift_dir = tempfile::tempdir().unwrap();
    let drift_path = drift_dir.path().join("drift.sqlite");
    std::fs::copy(&path, &drift_path).unwrap();
    let mut drift_reader = Reader::new(Session::attach(&drift_path, Policy::default()).unwrap());
    let d1 = dispatch(
        &mut drift_reader,
        json!({"op": "data_plane_integrity", "max_work_units": 1, "max_findings": 50}),
    )
    .expect("drift step 1");
    let d_cursor = d1["next_cursor"].as_str().unwrap().to_string();
    // Mutate DB through a coexisting writer so snapshot fingerprint advances.
    let writer = Engine::open_with_choice(&drift_path, EmbedderChoice::None).unwrap();
    writer.engine.write(&[fixtures::node("doc:drift-trigger", "mutates snapshot")]).unwrap();
    writer.engine.close().unwrap();
    assert_eq!(
        dispatch(
            &mut drift_reader,
            json!({"op": "data_plane_integrity", "max_work_units": 1, "max_findings": 50, "cursor": d_cursor}),
        )
        .unwrap_err(),
        "reference_expired"
    );

    // 4. Findings, `IntegrityBoundExceeded`, clickable targets, and `DenseProjectionOwnerMissing` fail-closed.
    let bad_dir = tempfile::tempdir().unwrap();
    let bad_path = bad_dir.path().join("bad-dpi.sqlite");
    std::fs::copy(&path, &bad_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&bad_path).unwrap();
        // Two dangling edges so `max_findings: 1` trips `IntegrityBoundExceeded` -> `budget_exhausted`.
        conn.execute(
            "UPDATE canonical_edges SET to_id = 'node:missing-1' WHERE logical_id = 'edge:a1-a2'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE canonical_edges SET to_id = 'node:missing-2' WHERE logical_id = 'edge:b1-g1'",
            [],
        )
        .unwrap();
        // Delete one `_fathomdb_vector_rows` entry while keeping its chunk/loc/f32 so
        // `DenseProjectionOwnerMissing` fires with `slot_rowid` in `write_cursor`!
        let victim_rowid: i64 = conn
            .query_row("SELECT MIN(rowid) FROM _fathomdb_vector_rows", [], |r| r.get(0))
            .unwrap();
        conn.execute("DELETE FROM _fathomdb_vector_rows WHERE rowid = ?1", [victim_rowid]).unwrap();
    }

    let mut bad_reader = Reader::new(Session::attach(&bad_path, Policy::default()).unwrap());
    assert_eq!(
        dispatch(
            &mut bad_reader,
            json!({
                "op": "data_plane_integrity",
                "checks": ["edge_endpoint_integrity"],
                "max_work_units": 2000,
                "max_findings": 1
            }),
        )
        .unwrap_err(),
        "budget_exhausted"
    );

    let edge_dpi = dispatch(
        &mut bad_reader,
        json!({
            "op": "data_plane_integrity",
            "checks": ["edge_endpoint_integrity"],
            "max_work_units": 2000,
            "max_findings": 50
        }),
    )
    .expect("edge_endpoint_integrity findings");
    let edge_findings = edge_dpi["findings"].as_array().unwrap();
    assert_eq!(edge_findings.len(), 2);
    assert_eq!(edge_findings[0]["redacted_by_policy"], false);
    assert_eq!(edge_findings[0]["targets"].as_array().unwrap().len(), 1);
    let target_handle = edge_findings[0]["targets"][0]["handle"].as_str().unwrap();
    let detail = dispatch(&mut bad_reader, json!({"op": "detail", "handle": target_handle}))
        .expect("target handle opens detail");
    assert_eq!(detail["status"], "complete");

    // DenseProjectionOwnerMissing: MUST fail closed (`redacted_by_policy: true`) under default policy (`!show_erased`)
    // and never resolve `slot_rowid` as a canonical target!
    let dense_dpi = dispatch(
        &mut bad_reader,
        json!({
            "op": "data_plane_integrity",
            "checks": ["active_searchable_orphans"],
            "max_work_units": 5000,
            "max_findings": 50
        }),
    )
    .expect("active_searchable_orphans findings");
    let dense_findings = dense_dpi["findings"].as_array().unwrap();
    let owner_missing = dense_findings
        .iter()
        .find(|f| f["code"] == "dense_projection_owner_missing")
        .expect("dense_projection_owner_missing finding");
    assert_eq!(owner_missing["redacted_by_policy"], true);
    assert!(owner_missing["write_cursor"].is_null());
    assert_eq!(owner_missing["targets"].as_array().unwrap().len(), 0);
}

#[test]
fn is30_03_distributions_and_browse_property_predicates() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::diagnostics_deep_0840(dir.path());

    // 1. Default policy: includes active + superseded + deleted nodes (13 total across both scopes).
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let dist_all =
        dispatch(&mut reader, json!({"op": "distributions", "class": "node", "max_rows": 1000}))
            .expect("distributions node default");
    assert_eq!(dist_all["status"], "complete");
    assert_eq!(dist_all["scope"]["coverage"], "exhaustive");
    assert_eq!(
        dist_all["scope"]["property_source"],
        "projected_filterable_canonical_property_values_only"
    );
    assert_eq!(dist_all["scope"]["visible_rows"], 13);
    assert_eq!(dist_all["scope"]["withheld_rows"], 0);
    assert_eq!(dist_all["facets"]["by_lifecycle"]["superseded"], 1);
    assert_eq!(dist_all["facets"]["by_lifecycle"]["inactive_other"], 1);
    assert_eq!(dist_all["facets"]["by_lifecycle"]["current_active"], 11);
    assert_eq!(dist_all["body_bytes_summary"]["non_empty_count"], 13);
    assert_eq!(dist_all["body_bytes_summary"]["empty_count"], 0);
    assert!(dist_all["body_bytes_summary"]["min"].as_u64().unwrap() > 0);
    assert!(dist_all["body_bytes_summary"]["p50"].as_u64().unwrap() > 0);
    assert!(
        dist_all["body_bytes_summary"]["max"].as_u64().unwrap()
            >= dist_all["body_bytes_summary"]["p95"].as_u64().unwrap()
    );

    // Check `priority` numeric stats and exact i64 min/max
    // (`canonical_property_values` projects active non-superseded heads only: 8 rows with priority 1,3,4,5,7,8,9,10; 5 missing out of 13 visible).
    let prio = dist_all["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "priority")
        .expect("priority distribution");
    assert_eq!(prio["present_count"], 8);
    assert_eq!(prio["missing_count"], 5);
    assert_eq!(prio["type_counts"]["integer"], 8);
    assert_eq!(prio["numeric"]["min_i64"], "1");
    assert_eq!(prio["numeric"]["max_i64"], "10");
    assert_eq!(prio["numeric"]["precision_lossy"], false);

    // Check `verified` boolean stats (4 true, 3 false).
    let verified = dist_all["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "verified")
        .expect("verified distribution");
    assert_eq!(verified["boolean"]["true_count"], 4);
    assert_eq!(verified["boolean"]["false_count"], 3);

    // 2. D-01 `--no-show-inactive` excludes superseded v1 AND deleted node from visible counts/facets,
    //    AND a queued erasure on `doc:a1` (priority=10) excludes its projected properties under default `!show_erased`!
    let mut reader_active = Reader::new(
        Session::attach(&path, Policy { no_show_inactive: true, ..Policy::default() }).unwrap(),
    );
    let dist_active = dispatch(
        &mut reader_active,
        json!({"op": "distributions", "class": "node", "max_rows": 1000}),
    )
    .expect("distributions node no_show_inactive");
    assert_eq!(dist_active["scope"]["visible_rows"], 11);
    assert_eq!(dist_active["scope"]["withheld_rows"], 2);
    assert_eq!(dist_active["facets"]["by_lifecycle"]["superseded"], 0);
    assert_eq!(dist_active["facets"]["by_lifecycle"]["inactive_other"], 0);
    let prio_active = dist_active["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "priority")
        .expect("priority active");
    assert_eq!(prio_active["present_count"], 8);
    assert_eq!(prio_active["missing_count"], 3);
    assert_eq!(prio_active["numeric"]["min_i64"], "1");
    assert_eq!(prio_active["numeric"]["max_i64"], "10");

    // Queued physical erasure on a real ExplicitMaintenance DB must withhold the queued node
    // AND its projected `canonical_property_values` under default `!show_erased`!
    {
        use fathomdb_engine::{
            InitialState, PreparedWrite, ProjectionRole, PropertyMap, PropertyValue, SourceId,
        };
        let q_dir = tempfile::tempdir().unwrap();
        let q_path = q_dir.path().join("queued-dist.sqlite");
        let opened = Engine::open_with_choice_and_config(
            &q_path,
            EmbedderChoice::None,
            EngineConfig {
                physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
                ..EngineConfig::default()
            },
        )
        .unwrap();
        opened
            .engine
            .configure_projections(
                &[fixtures::projection_spec(
                    "priority",
                    &[ProjectionRole::Filterable],
                    None,
                    None,
                    None,
                )],
                &[],
            )
            .unwrap();
        let mut p1 = PropertyMap::new();
        p1.insert("priority".into(), PropertyValue::Int(5));
        let mut p2 = PropertyMap::new();
        p2.insert("priority".into(), PropertyValue::Int(99));
        opened
            .engine
            .write(&[
                PreparedWrite::Node {
                    kind: "doc".into(),
                    body: "keep me".into(),
                    source_id: SourceId::new("src:keep").unwrap(),
                    logical_id: Some("doc:keep".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(p1),
                },
                PreparedWrite::Node {
                    kind: "doc".into(),
                    body: "erase me".into(),
                    source_id: SourceId::new("src:erase").unwrap(),
                    logical_id: Some("doc:erase".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(p2),
                },
            ])
            .unwrap();
        opened.engine.drain(30_000).unwrap();
        let eng = Arc::new(opened.engine);
        let maint = eng.begin_erasure_maintenance(1000).unwrap();
        assert!(matches!(
            maint.queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "src:erase".into() },
                "b2c3d4e5f60718293a4b5c6d7e8f90a1",
            ),
            Ok(QueueResult::Accepted { .. })
        ));
        drop(maint);
        Arc::try_unwrap(eng).ok().unwrap().close().unwrap();

        let mut q_reader = Reader::new(Session::attach(&q_path, Policy::default()).unwrap());
        let dist_q = dispatch(
            &mut q_reader,
            json!({"op": "distributions", "class": "node", "max_rows": 1000}),
        )
        .expect("distributions queued erasure");
        assert_eq!(dist_q["scope"]["visible_rows"], 1);
        assert_eq!(dist_q["scope"]["withheld_rows"], 1);
        let prio_q = dist_q["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["key"] == "priority")
            .unwrap();
        assert_eq!(prio_q["present_count"], 1);
        assert_eq!(prio_q["numeric"]["max_i64"], "5");
    }

    // 3. `max_rows` smaller than DB size -> `sampled_prefix` + `partial`.
    let dist_partial =
        dispatch(&mut reader, json!({"op": "distributions", "class": "node", "max_rows": 3}))
            .expect("distributions sampled_prefix");
    assert_eq!(dist_partial["status"], "partial");
    assert_eq!(dist_partial["scope"]["coverage"], "sampled_prefix");
    assert_eq!(dist_partial["scope"]["examined_rows"], 3);

    // 4. Edge distributions + non-canonical refusal + invalid property_key refusal.
    let dist_edge = dispatch(
        &mut reader,
        json!({"op": "distributions", "class": "edge", "property_key": "weight"}),
    )
    .expect("distributions edge");
    assert_eq!(dist_edge["status"], "complete");
    assert!(dist_edge["facets"]["by_state"].is_null());
    assert!(dist_edge["facets"]["by_role"].is_null());
    assert_eq!(dist_edge["properties"].as_array().unwrap().len(), 1);
    assert_eq!(dist_edge["properties"][0]["key"], "weight");
    assert_eq!(dist_edge["properties"][0]["type_counts"]["float"], 2);

    assert_eq!(
        dispatch(&mut reader, json!({"op": "distributions", "class": "current"})).unwrap_err(),
        "unsupported_constraint"
    );
    assert_eq!(
        dispatch(&mut reader, json!({"op": "distributions", "class": "node", "property_key": ""}))
            .unwrap_err(),
        "invalid_range"
    );

    // 5. Browse `Filter.property_predicates`: Compare (incl. cross i64/f64, Ne on missing => false), In, And, Or on Node & Edge.
    // `priority != 10` must NOT match `note:no-prio` (missing key => false) or `doc:prov-src`!
    let ne_page = dispatch(
        &mut reader_active,
        json!({
            "op": "page",
            "class": "node",
            "after": "0",
            "limit": 50,
            "filter": {
                "scope": "",
                "property_predicates": [
                    {"key": "priority", "op": "ne", "value": 10}
                ]
            }
        }),
    )
    .expect("browse priority != 10");
    assert_eq!(
        ne_page["scope"]["property_predicate_meaning"],
        "projected_filterable_canonical_property_values_only"
    );
    let ne_ids: BTreeSet<&str> = ne_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["logical_id"].as_str())
        .collect();
    assert!(!ne_ids.contains("doc:a1")); // priority == 10
    assert!(!ne_ids.contains("note:no-prio")); // missing key => Ne is false!
    assert!(!ne_ids.contains("note:inactive-deleted")); // D-01 withheld!
    assert!(ne_ids.contains("doc:a2")); // priority == 8
    assert!(ne_ids.contains("doc:versioned")); // v2 priority == 9

    // Cross i64/f64 + Or + In composite predicate: `(priority > 7.5 AND category IN ["alpha", "current"]) OR score <= 1.25`
    let comp_page = dispatch(
        &mut reader_active,
        json!({
            "op": "page",
            "class": "node",
            "after": "0",
            "limit": 50,
            "filter": {
                "scope": "",
                "property_predicates": [{
                    "op": "or",
                    "predicates": [
                        {
                            "op": "and",
                            "predicates": [
                                {"key": "priority", "op": "gt", "value": 7.5},
                                {"key": "category", "op": "in", "values": ["alpha", "current"]}
                            ]
                        },
                        {"key": "score", "op": "lte", "value": 1.25}
                    ]
                }]
            }
        }),
    )
    .expect("browse composite predicate");
    let comp_ids: BTreeSet<&str> = comp_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["logical_id"].as_str())
        .collect();
    assert_eq!(comp_ids, BTreeSet::from(["doc:a1", "doc:a2", "doc:g1", "doc:versioned"]));

    // Edge property predicate (`weight >= 0.5`)
    let edge_page = dispatch(
        &mut reader_active,
        json!({
            "op": "page",
            "class": "edge",
            "after": "0",
            "limit": 50,
            "filter": {
                "property_predicates": [{"key": "weight", "op": "gte", "value": 0.5}]
            }
        }),
    )
    .expect("browse edge predicate");
    assert_eq!(edge_page["items"].as_array().unwrap().len(), 1);
    assert_eq!(edge_page["items"][0]["logical_id"], "edge:a1-a2");

    // Non-canonical class refuses property_predicates (`unsupported_constraint`); empty `in` refuses (`invalid_range`).
    assert_eq!(
        dispatch(
            &mut reader_active,
            json!({
                "op": "page",
                "class": "current",
                "after": "0",
                "limit": 10,
                "filter": {"property_predicates": [{"key": "k", "op": "eq", "value": "v"}]}
            }),
        )
        .unwrap_err(),
        "unsupported_constraint"
    );
    assert_eq!(
        dispatch(
            &mut reader_active,
            json!({
                "op": "page",
                "class": "node",
                "after": "0",
                "limit": 10,
                "filter": {"property_predicates": [{"key": "category", "op": "in", "values": []}]}
            }),
        )
        .unwrap_err(),
        "invalid_range"
    );
}

#[test]
fn is30_04_vector_stage_compare_pca_and_lexical_stored_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::diagnostics_deep_0840(dir.path());

    // 1. Vector Stage Compare + deterministic 2D Gram-PCA + D-01 pre-ranking enforcement.
    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    let seed_handle = find_node_handle(&mut reader, "doc:a1");
    let vecs = dispatch(&mut reader, json!({"op": "vectors", "handle": seed_handle}))
        .expect("seed vectors");
    let seed_vrowid = vecs["items"][0]["vector_rowid"].as_str().unwrap().to_string();

    let cmp1 = dispatch(
        &mut reader,
        json!({
            "op": "vector_stage_compare",
            "handle": seed_handle,
            "vector_rowid": seed_vrowid,
            "limit": 5,
            "shortlist_k": 10,
            "include_projection": true
        }),
    )
    .expect("vector_stage_compare 1");
    assert_eq!(cmp1["status"], "complete");
    assert!(cmp1["scope"]["compatible_kinds"].as_array().unwrap().iter().any(|v| v == "doc"));
    assert_eq!(cmp1["scope"]["quant_mode"], "bin1_f32");
    assert!(matches!(
        cmp1["scope"]["binary_encoding"].as_str(),
        Some("mean_centered_sign" | "uncentered_sign")
    ));
    let exact = cmp1["exact_neighbors"].as_array().unwrap();
    let shortlist = cmp1["binary_shortlist"].as_array().unwrap();
    assert_eq!(exact.len(), 5);
    assert!(shortlist.len() >= 5);
    // Verify monotonic ordering of binary shortlist (hamming, rowid) and exact neighbors (exact_l2, rowid).
    for w in shortlist.windows(2) {
        let h0 = w[0]["hamming_distance"].as_u64().unwrap();
        let h1 = w[1]["hamming_distance"].as_u64().unwrap();
        assert!(h0 <= h1);
    }
    for w in exact.windows(2) {
        let d0 = w[0]["exact_l2_distance"].as_f64().unwrap();
        let d1 = w[1]["exact_l2_distance"].as_f64().unwrap();
        assert!(d0 <= d1 + 1e-12);
    }
    // Verify deterministic 2D PCA coordinates across repeated runs.
    let proj1 = &cmp1["projection"];
    assert_eq!(proj1["available"], true);
    assert_eq!(proj1["warning"], "2D linear projection — not exact distance, not stored edges");
    let pts1 = proj1["points"].as_array().unwrap();
    assert!(pts1.len() >= 5);
    for pt in pts1 {
        assert!(pt["x"].as_f64().unwrap().is_finite());
        assert!(pt["y"].as_f64().unwrap().is_finite());
    }
    let cmp2 = dispatch(
        &mut reader,
        json!({
            "op": "vector_stage_compare",
            "handle": seed_handle,
            "vector_rowid": seed_vrowid,
            "limit": 5,
            "shortlist_k": 10,
            "include_projection": true
        }),
    )
    .expect("vector_stage_compare 2");
    assert_eq!(
        cmp1["projection"]["points"].as_array().unwrap().len(),
        cmp2["projection"]["points"].as_array().unwrap().len()
    );
    for (p1, p2) in cmp1["projection"]["points"]
        .as_array()
        .unwrap()
        .iter()
        .zip(cmp2["projection"]["points"].as_array().unwrap().iter())
    {
        assert_eq!(p1["vector_rowid"], p2["vector_rowid"]);
        assert_eq!(p1["x"], p2["x"]);
        assert_eq!(p1["y"], p2["y"]);
    }

    // D-01 pre-ranking enforcement: under `--no-show-inactive`, `note:inactive-deleted` never appears in shortlist or exact_neighbors!
    let mut reader_active = Reader::new(
        Session::attach(&path, Policy { no_show_inactive: true, ..Policy::default() }).unwrap(),
    );
    let active_seed_handle = find_node_handle(&mut reader_active, "doc:a1");
    let cmp_active = dispatch(
        &mut reader_active,
        json!({
            "op": "vector_stage_compare",
            "handle": active_seed_handle,
            "vector_rowid": seed_vrowid,
            "limit": 20,
            "shortlist_k": 50,
            "include_projection": true
        }),
    )
    .expect("vector_stage_compare no_show_inactive");
    for list_key in ["binary_shortlist", "exact_neighbors"] {
        for item in cmp_active[list_key].as_array().unwrap() {
            for target in item["origin"]["targets"].as_array().unwrap() {
                assert_ne!(target["record"]["logical_id"], "note:inactive-deleted");
            }
        }
    }

    // Rank-1 collinear cloud + SQ8 L2 verification on a copied DB:
    let col_dir = tempfile::tempdir().unwrap();
    let col_path = col_dir.path().join("collinear-sq8.sqlite");
    std::fs::copy(&path, &col_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&col_path).unwrap();
        let dim: usize = conn
            .query_row("SELECT dimension FROM _fathomdb_embedder_profiles LIMIT 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        // Rewrite all `_fathomdb_vector_f32` vectors to lie strictly on the x-axis (rank-1 collinear cloud!).
        let rowids: Vec<i64> = conn
            .prepare("SELECT rowid FROM _fathomdb_vector_f32 ORDER BY rowid")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        for (idx, rid) in rowids.iter().enumerate() {
            let mut emb = vec![0.0_f32; dim];
            emb[0] = (idx as f32) + 1.0;
            let bytes: Vec<u8> = emb.iter().flat_map(|v| v.to_le_bytes()).collect();
            conn.execute(
                "UPDATE _fathomdb_vector_f32 SET embedding=?1 WHERE rowid=?2",
                rusqlite::params![bytes, rid],
            )
            .unwrap();
        }
        // Populate valid `_fathomdb_vector_chunk_sq8` rows for every chunk so SQ8 L2 path is exercised!
        let chunks: Vec<(i64, usize)> = conn
            .prepare("SELECT chunk_id, row_count FROM _fathomdb_vector_chunks")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        for (cid, rc) in chunks {
            let mut sq8 = Vec::with_capacity(rc * (8 + dim));
            for slot in 0..rc {
                sq8.extend_from_slice(&0.0_f32.to_le_bytes()); // min_v = 0.0
                sq8.extend_from_slice(&0.05_f32.to_le_bytes()); // scale = 0.05
                let mut codes = vec![0u8; dim];
                codes[0] = ((slot + 1) * 10).min(255) as u8;
                sq8.extend_from_slice(&codes);
            }
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_vector_chunk_sq8(chunk_id, sq8_blob) VALUES(?1, ?2)",
                rusqlite::params![cid, sq8],
            )
            .unwrap();
        }
    }
    let mut col_reader = Reader::new(Session::attach(&col_path, Policy::default()).unwrap());
    let col_seed = find_node_handle(&mut col_reader, "doc:a1");
    let col_vrowid = dispatch(&mut col_reader, json!({"op": "vectors", "handle": col_seed}))
        .unwrap()["items"][0]["vector_rowid"]
        .as_str()
        .unwrap()
        .to_string();
    let col_cmp = dispatch(
        &mut col_reader,
        json!({
            "op": "vector_stage_compare",
            "handle": col_seed,
            "vector_rowid": col_vrowid,
            "limit": 5,
            "shortlist_k": 10,
            "include_projection": true
        }),
    )
    .expect("collinear + sq8 vector_stage_compare");
    assert_eq!(col_cmp["scope"]["sq8_present"], true);
    assert!(col_cmp["exact_neighbors"][0]["sq8_l2_distance"].as_f64().unwrap().is_finite());
    assert_eq!(col_cmp["projection"]["available"], true);
    for pt in col_cmp["projection"]["points"].as_array().unwrap() {
        assert!(pt["x"].as_f64().unwrap().is_finite());
        assert_eq!(pt["y"].as_f64().unwrap(), 0.0, "rank-1 cloud must clamp PC2 to 0.0");
    }

    // 2. Stored FTS History across all 4 FTS tables + lifecycle filters + D-01 + ownerless redaction.
    for table in ["search_index", "search_index_edges", "search_index_v2", "property_search_index"]
    {
        let hist = dispatch(
            &mut reader,
            json!({"op": "lexical_stored_history", "table": table, "limit": 50}),
        )
        .unwrap_or_else(|e| panic!("lexical_stored_history {table} failed: {e}"));
        assert_eq!(hist["status"], "complete");
        assert_eq!(hist["scope"]["match_scope"], "first_4096_bytes");
        assert_eq!(hist["scope"]["evidence"], "stored_fts_shadow_scan; not active serving query");
        assert!(!hist["items"].as_array().unwrap().is_empty(), "{table} should have shadow rows");
    }

    // Superseded-only filter finds `vintage-v1` in `search_index` and `search_index_v2`!
    let sup = dispatch(
        &mut reader,
        json!({
            "op": "lexical_stored_history",
            "table": "search_index_v2",
            "lifecycle": "superseded_only",
            "query": "VINTAGE-V1"
        }),
    )
    .expect("superseded_only search_index_v2");
    assert_eq!(sup["items"].as_array().unwrap().len(), 1);
    assert_eq!(sup["items"][0]["lifecycle_state"], "superseded");
    assert_eq!(sup["items"][0]["status"], "draft");

    // `--no-show-inactive` withholds superseded and deleted rows AND skips query matching on withheld rows!
    let withheld_q = dispatch(
        &mut reader_active,
        json!({
            "op": "lexical_stored_history",
            "table": "search_index",
            "query": "confidential-deleted-sentinel"
        }),
    )
    .expect("withheld query on search_index");
    assert_eq!(withheld_q["items"].as_array().unwrap().len(), 0);
    assert!(withheld_q["scope"]["withheld"].as_u64().unwrap() >= 2);

    // Tampered ownerless FTS shadow row: withheld under default policy, redacted (`preview: null`,
    // `kind: null`, `status: null`, `attr_name: null`) under `--show-erased`, and never matched by `query`!
    let orphan_dir = tempfile::tempdir().unwrap();
    let orphan_path = orphan_dir.path().join("orphan-fts.sqlite");
    std::fs::copy(&path, &orphan_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&orphan_path).unwrap();
        conn.execute(
            "INSERT INTO search_index_v2_content(c0, c1, c2, c3) VALUES('secret-kind', 'orphan-secret-text', 'secret-status', 99999999)",
            [],
        )
        .unwrap();
    }
    let mut orph_def = Reader::new(Session::attach(&orphan_path, Policy::default()).unwrap());
    let orph_def_res = dispatch(
        &mut orph_def,
        json!({"op": "lexical_stored_history", "table": "search_index_v2", "limit": 100}),
    )
    .expect("orphan default");
    assert!(orph_def_res["scope"]["ownerless"].as_u64().unwrap() >= 1);
    assert!(orph_def_res["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| i["lifecycle_state"] != "owner_missing_redacted"));

    let mut orph_erased = Reader::new(
        Session::attach(&orphan_path, Policy { show_erased: true, ..Policy::default() }).unwrap(),
    );
    let orph_er_res = dispatch(
        &mut orph_erased,
        json!({"op": "lexical_stored_history", "table": "search_index_v2", "limit": 100}),
    )
    .expect("orphan show_erased");
    let orphan_item = orph_er_res["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["lifecycle_state"] == "owner_missing_redacted")
        .expect("redacted ownerless row under --show-erased");
    assert!(orphan_item["preview"].is_null());
    assert!(orphan_item["kind"].is_null());
    assert!(orphan_item["status"].is_null());
    assert!(orphan_item["attr_name"].is_null());
    assert_eq!(orphan_item["redacted_by_policy"], true);

    // Ownerless row MUST NOT match a `query` even under `--show-erased`!
    let orph_q = dispatch(
        &mut orph_erased,
        json!({
            "op": "lexical_stored_history",
            "table": "search_index_v2",
            "query": "orphan-secret-text"
        }),
    )
    .expect("orphan query show_erased");
    assert_eq!(orph_q["items"].as_array().unwrap().len(), 0);
}

#[test]
fn is30_05_fix1_regressions_ambiguous_op_id_null_source_link_and_dist_precision() {
    use fathomdb_engine::{
        InitialState, PreparedWrite, ProjectionRole, PropertyMap, PropertyValue, SourceId,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = fixtures::diagnostics_deep_0840(dir.path());

    // (a) Duplicate `operation_id` across two scopes under `--show-erased` MUST fail closed (`redacted_by_policy: true`).
    let dup_dir = tempfile::tempdir().unwrap();
    let dup_path = dup_dir.path().join("dup-op.sqlite");
    std::fs::copy(&path, &dup_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&dup_path).unwrap();
        for sc in ["", "scope-beta"] {
            conn.execute(
                "INSERT INTO _fathomdb_actuation_receipts(\
                    schema_version, scope, operation_id, request_sha256, operations_count, \
                    outcome, refused_operation_index, refused_field_path, reason_codes_json, \
                    affected_revision_ids_json, resulting_write_boundary, resulting_dependency_generation, \
                    pending_projection_write_cursors_json, closure_operation_ids_json, \
                    projection_generation_id\
                 ) VALUES(1, ?1, 'op-dup-is30', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1, 'committed', NULL, NULL, '[]', '[]', 1, NULL, '[\"not-an-int\"]', '[]', NULL)",
                [sc],
            )
            .unwrap();
        }
    }
    let mut dup_reader = Reader::new(
        Session::attach(&dup_path, Policy { show_erased: true, ..Policy::default() }).unwrap(),
    );
    let dpi_dup = dispatch(
        &mut dup_reader,
        json!({
            "op": "data_plane_integrity",
            "checks": ["mutation_readiness"],
            "max_work_units": 2000,
            "max_findings": 50
        }),
    )
    .expect("dpi duplicate operation_id under show_erased");
    let dup_findings = dpi_dup["findings"].as_array().unwrap();
    let corrupt_receipt = dup_findings
        .iter()
        .find(|f| f["code"] == "mutation_receipt_corrupt")
        .expect("mutation_receipt_corrupt finding");
    assert_eq!(
        corrupt_receipt["redacted_by_policy"], true,
        "ambiguous multi-scope operation_id must fail closed even under --show-erased"
    );
    assert!(corrupt_receipt["operation_id"].is_null());

    // (b) Corrupt `NULL` `source_revision_id` in `_fathomdb_source_links` MUST fail closed (`redacted_by_policy: true`).
    let null_dir = tempfile::tempdir().unwrap();
    let null_path = null_dir.path().join("null-link.sqlite");
    std::fs::copy(&path, &null_path).unwrap();
    {
        let conn = rusqlite::Connection::open(&null_path).unwrap();
        conn.execute_batch(
            "PRAGMA writable_schema = ON;\
             UPDATE sqlite_master \
             SET sql = replace(sql, 'source_revision_id TEXT NOT NULL', 'source_revision_id TEXT') \
             WHERE type = 'table' AND name = '_fathomdb_source_links';\
             PRAGMA writable_schema = RESET;",
        )
        .unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&null_path).unwrap();
        conn.execute_batch(
            "PRAGMA ignore_check_constraints = ON;\
             INSERT INTO _fathomdb_source_links(\
                schema_version, artifact_revision_id, source_id, source_version_id, \
                source_revision_id, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest, scope\
             ) VALUES(1, 'rev:is30-null-src-r1', 'fixture:is30:prov', 'ver:is30-src-v1', NULL, 'whole_body', NULL, NULL, 'sha256', 'deadbeef', '');",
        )
        .unwrap();
    }
    let mut null_reader = Reader::new(Session::attach(&null_path, Policy::default()).unwrap());
    let ic_null = dispatch(&mut null_reader, json!({"op": "integrity_check", "full": true}))
        .expect("integrity_check with null source_revision_id");
    let link_finding = ic_null["semantic"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            f["code"] == "E_CORRUPT_PROVENANCE_INTEGRITY"
                && f["locator"]["table"] == "_fathomdb_source_links"
        })
        .expect("_fathomdb_source_links provenance finding");
    assert_eq!(link_finding["redacted_by_policy"], true);
    assert_eq!(link_finding["locator"]["kind"], "redacted_table_row");
    assert!(link_finding["locator"].get("rowid").is_none());

    // (c) `distributions` `precision_lossy` (`i64 > 2^53`) and `-0.0` normalization.
    let num_dir = tempfile::tempdir().unwrap();
    let num_path = num_dir.path().join("dist-num.sqlite");
    let opened = Engine::open_with_choice(&num_path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .configure_projections(
            &[
                fixtures::projection_spec(
                    "big_id",
                    &[ProjectionRole::Filterable],
                    None,
                    None,
                    None,
                ),
                fixtures::projection_spec("temp", &[ProjectionRole::Filterable], None, None, None),
            ],
            &[],
        )
        .unwrap();
    let big_val: i64 = (1_i64 << 53) + 7; // 9007199254740999 > 2^53
    let mut p1 = PropertyMap::new();
    p1.insert("big_id".into(), PropertyValue::Int(big_val));
    p1.insert("temp".into(), PropertyValue::Float(0.0));
    let mut p2 = PropertyMap::new();
    p2.insert("big_id".into(), PropertyValue::Int(42));
    p2.insert("temp".into(), PropertyValue::Float(0.0));
    opened
        .engine
        .write(&[
            PreparedWrite::Node {
                kind: "doc".into(),
                body: "big int row".into(),
                source_id: SourceId::new("src:num").unwrap(),
                logical_id: Some("doc:big".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(p1),
            },
            PreparedWrite::Node {
                kind: "doc".into(),
                body: "small int row".into(),
                source_id: SourceId::new("src:num").unwrap(),
                logical_id: Some("doc:small".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(p2),
            },
        ])
        .unwrap();
    opened.engine.drain(30_000).unwrap();
    opened.engine.close().unwrap();
    // Inject raw IEEE-754 `-0.0` directly into `canonical_property_values` to test normalization.
    {
        let conn = rusqlite::Connection::open(&num_path).unwrap();
        conn.execute(
            "UPDATE canonical_property_values SET num_val = ?1 WHERE attr_name = 'temp'",
            [-0.0_f64],
        )
        .unwrap();
    }
    let mut num_reader = Reader::new(Session::attach(&num_path, Policy::default()).unwrap());
    let dist_num = dispatch(&mut num_reader, json!({"op": "distributions", "class": "node"}))
        .expect("distributions numeric edge cases");
    let big_prop = dist_num["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "big_id")
        .expect("big_id property");
    assert_eq!(big_prop["numeric"]["precision_lossy"], true);
    assert_eq!(big_prop["numeric"]["min_i64"], "42");
    assert_eq!(big_prop["numeric"]["max_i64"], big_val.to_string());

    let temp_prop = dist_num["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == "temp")
        .expect("temp property");
    for field in ["min", "p50", "max"] {
        let v = temp_prop["numeric"][field].as_f64().unwrap();
        assert_eq!(v, 0.0);
        assert!(!v.is_sign_negative(), "distributions must normalize -0.0 to +0.0 for {field}");
    }
}

#[test]
fn is50_fix1_dpi_physical_erasure_and_unknown_sanitation_no_cache_poisoning() {
    use fathomdb_engine::{InitialState, PreparedWrite, SourceId};
    crate::admission::initialize().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dpi-cache-poison.sqlite");
    {
        let opened = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap();
        opened
            .engine
            .write(&[PreparedWrite::Node {
                kind: "doc".into(),
                body: "active node for cache poisoning regression".into(),
                source_id: SourceId::new("src:is50").unwrap(),
                logical_id: Some("doc:is50".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        opened.engine.drain(30_000).unwrap();
        opened.engine.close().unwrap();
    }

    // Insert a committed receipt with `projection_generation_id = NULL` referencing the existing
    // active node cursor so `mutation_readiness` (with no dense projection generation) emits
    // `mutation_readiness_corrupt` carrying BOTH `write_cursor` and `operation_id`, while
    // `_fathomdb_erasure_requests` stays empty.
    let active_cursor: i64;
    let active_rev: String;
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let (c, r): (i64, String) = conn
            .query_row(
                "SELECT n.write_cursor, ar.revision_id \
                 FROM canonical_nodes n \
                 JOIN _fathomdb_artifact_revisions ar \
                   ON ar.scope=n.scope AND ar.artifact_class='node' AND ar.write_cursor=n.write_cursor \
                 WHERE n.scope='' AND n.state='active' AND n.superseded_at IS NULL \
                 LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        active_cursor = c;
        active_rev = r;
        let eq_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_erasure_requests", [], |r| r.get(0))
            .unwrap();
        assert_eq!(eq_count, 0, "fixture must start with empty _fathomdb_erasure_requests");
        let retired_gen = "pgen1:0123456789abcdef0123456789abcdef";
        conn.execute(
            "INSERT INTO _fathomdb_projection_generations(\
                schema_version, generation_id, declaration_sha256, transition_boundary, \
                role, origin, retired_boundary\
             ) VALUES(\
                1, ?1, \
                'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', \
                999, 'retired', 'configuration', 999\
             )",
            [retired_gen],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_actuation_receipts(\
                schema_version, scope, operation_id, request_sha256, operations_count, \
                outcome, refused_operation_index, refused_field_path, reason_codes_json, \
                affected_revision_ids_json, resulting_write_boundary, resulting_dependency_generation, \
                pending_projection_write_cursors_json, closure_operation_ids_json, \
                projection_generation_id\
             ) VALUES(\
                1, '', 'op-is50-cache-test', \
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 1, \
                'committed', NULL, NULL, '[]', ?1, ?2, 1, ?3, '[]', ?4\
             )",
            rusqlite::params![
                format!("[\"{active_rev}\"]"),
                active_cursor,
                format!("[\"{active_cursor}\"]"),
                retired_gen,
            ],
        )
        .unwrap();
    }

    let mut reader = Reader::new(Session::attach(&path, Policy::default()).unwrap());
    // Baseline without active open_state markers: finding is permitted and exposes both fields.
    let baseline = dispatch(
        &mut reader,
        json!({
            "op": "data_plane_integrity",
            "checks": ["mutation_readiness"],
            "max_work_units": 2000,
            "max_findings": 50
        }),
    )
    .expect("baseline dpi");
    let base_f = baseline["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["operation_id"] == "op-is50-cache-test")
        .expect("baseline mutation_readiness finding with operation_id and write_cursor");
    assert_eq!(base_f["redacted_by_policy"], false);
    assert_eq!(base_f["write_cursor"], active_cursor.to_string());

    // Now inject active `_fathomdb_physical_erasure` AND unknown `_fathomdb_fts_sanitation` phase
    // while `_fathomdb_erasure_requests` remains empty: step 2 (write_cursor) and step 4
    // (operation_id) share one cache and MUST redact without cache poisoning!
    for (open_key, open_val) in [
        ("_fathomdb_physical_erasure", r#"{"phase":"executing"}"#),
        ("_fathomdb_fts_sanitation", r#"{"phase":"unknown_future"}"#),
        ("_fathomdb_fts_sanitation", r#"{}"#),
    ] {
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES (?1, ?2)",
                rusqlite::params![open_key, open_val],
            )
            .unwrap();
        }
        let dpi_redacted = dispatch(
            &mut reader,
            json!({
                "op": "data_plane_integrity",
                "checks": ["mutation_readiness"],
                "max_work_units": 2000,
                "max_findings": 50
            }),
        )
        .expect("dpi under active erasure/sanitation");
        let findings = dpi_redacted["findings"].as_array().unwrap();
        assert!(!findings.is_empty(), "expected mutation_readiness finding for {open_key}");
        for f in findings {
            assert_eq!(
                f["redacted_by_policy"], true,
                "finding must be redacted under {open_key}={open_val} with empty erasure_requests"
            );
            assert!(f["write_cursor"].is_null());
            assert!(f["operation_id"].is_null());
        }
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute("DELETE FROM _fathomdb_open_state WHERE key=?1", [open_key]).unwrap();
        }
    }
    reader.session.close().unwrap();
}
