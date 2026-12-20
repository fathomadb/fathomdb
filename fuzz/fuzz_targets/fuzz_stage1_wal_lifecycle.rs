#![no_main]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use arbitrary::Unstructured;
use fathomdb_engine::{
    verify_export_file, ActuationBatchV1, ActuationOperationV1, ArtifactRevisionId, CleanupResult,
    EmbedderChoice, Engine, EngineConfig, EngineConfigurationError, EngineError, EngineOpenError,
    ErasureBlocker, ErasurePhase, InitialState, PhysicalErasurePolicy, PhysicalErasureSelector,
    PreparedWrite, ProvenancedNodeV1, QueueResult, ReadView, SourceId, SourceVersionId,
    WalReplicationMode, WriteProvenanceV1, DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
};
use libfuzzer_sys::fuzz_target;
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;

const MAX_OPS: usize = 24;

fn root_dir() -> &'static TempDir {
    static ROOT: OnceLock<TempDir> = OnceLock::new();
    ROOT.get_or_init(|| TempDir::new().expect("tempdir for fuzz_stage1_wal_lifecycle"))
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn read_wal_salt(wal_path: &Path) -> Option<[u8; 8]> {
    let bytes = fs::read(wal_path).ok()?;
    if bytes.len() < 24 {
        return None;
    }
    let mut salt = [0u8; 8];
    salt.copy_from_slice(&bytes[16..24]);
    Some(salt)
}

fn file_contains_bytes(path: &Path, needle: &[u8]) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    bytes.windows(needle.len()).any(|w| w == needle)
}

fn wal_file_len(db: &Path) -> u64 {
    fs::metadata(sidecar(db, "-wal")).map(|m| m.len()).unwrap_or(0)
}

fn make_config(mode: WalReplicationMode, policy: Option<PhysicalErasurePolicy>) -> EngineConfig {
    EngineConfig {
        physical_erasure_policy: policy,
        wal_replication_mode: Some(mode),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    }
}

fn check_sqlite_integrity(db: &Path) {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open sqlite for integrity_check");
    let res: String =
        conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0)).expect("integrity_check");
    assert_eq!(res, "ok", "SQLite integrity_check failed: {res}");
}

fn assert_logical_equivalence(
    engine: &Engine,
    ro_handles: &[Engine],
    live: &BTreeMap<String, (String, String)>,
    erased_logical_ids: &BTreeSet<String>,
) {
    let rv = ReadView::default();
    let writer_rows = engine.read_list("doc", &[], 256, &rv).expect("writer read_list");
    let mut writer_map: BTreeMap<String, String> = BTreeMap::new();
    for row in writer_rows {
        writer_map.insert(row.logical_id, row.body);
    }
    for (lid, (_, expected_body)) in live {
        assert_eq!(
            writer_map.get(lid),
            Some(expected_body),
            "writer missing or mismatched live logical_id={lid}"
        );
    }
    for erased_lid in erased_logical_ids {
        assert!(
            !writer_map.contains_key(erased_lid),
            "erased logical_id={erased_lid} reappeared as active in writer"
        );
    }

    for (idx, ro) in ro_handles.iter().enumerate() {
        let ro_rows = ro.read_list("doc", &[], 256, &rv).expect("ro read_list");
        let mut ro_map: BTreeMap<String, String> = BTreeMap::new();
        for row in ro_rows {
            ro_map.insert(row.logical_id, row.body);
        }
        for (lid, (_, expected_body)) in live {
            assert_eq!(
                ro_map.get(lid),
                Some(expected_body),
                "ro[{idx}] missing or mismatched live logical_id={lid}"
            );
        }
        for erased_lid in erased_logical_ids {
            assert!(
                !ro_map.contains_key(erased_lid),
                "erased logical_id={erased_lid} reappeared as active in ro[{idx}]"
            );
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let mut u = Unstructured::new(data);

    let iter_dir = tempfile::Builder::new()
        .prefix("s56-wal-")
        .tempdir_in(root_dir().path())
        .expect("per-iter tempdir");
    let db = iter_dir.path().join("store.sqlite");

    let initial_mode = if u.arbitrary().unwrap_or(false) {
        WalReplicationMode::ExternalLitestream
    } else {
        WalReplicationMode::Standard
    };
    let initial_policy_choice: u8 = u.int_in_range(0..=2).unwrap_or(0);
    let initial_policy = match initial_policy_choice {
        0 => None,
        1 => Some(PhysicalErasurePolicy::Autonomous),
        _ => Some(PhysicalErasurePolicy::ExplicitMaintenance),
    };

    // Negative fail-closed check for ExternalLitestream on fresh DB without ExplicitMaintenance.
    if initial_mode == WalReplicationMode::ExternalLitestream
        && initial_policy != Some(PhysicalErasurePolicy::ExplicitMaintenance)
    {
        let err = Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            make_config(initial_mode, initial_policy),
        )
        .expect_err("ExternalLitestream without ExplicitMaintenance must fail closed on fresh DB");
        assert!(
            matches!(
                err,
                EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance
                )
            ),
            "unexpected error for fresh ExternalLitestream + {initial_policy:?}: {err:?}"
        );
        assert!(!db.exists(), "rejected fresh open must not create DB file");
        assert!(!sidecar(&db, ".lock").exists(), "rejected fresh open must not create .lock");
        assert!(!sidecar(&db, ".rlock").exists(), "rejected fresh open must not create .rlock");
        return;
    }

    let persisted_policy = initial_policy.unwrap_or(PhysicalErasurePolicy::Autonomous);
    let mut active_mode = initial_mode;
    let mut engine = Arc::new(
        Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            make_config(active_mode, initial_policy),
        )
        .expect("initial open")
        .engine,
    );
    assert_eq!(engine.physical_erasure_policy(), persisted_policy);

    // Oracle state.
    let mut live: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut source_canaries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut completed_canaries: BTreeSet<String> = BTreeSet::new();
    let mut completed_erased_lids: BTreeSet<String> = BTreeSet::new();
    let mut queued_tickets: BTreeMap<String, String> = BTreeMap::new();
    let mut incomplete_explicit_tickets: BTreeSet<String> = BTreeSet::new();
    let mut pending_autonomous_erasure: Option<String> = None;
    let mut ro_handles: Vec<Engine> = Vec::new();
    let mut external_pin: Option<(Connection, Option<[u8; 8]>)> = None;
    let mut did_bulk_write = false;
    let mut op_counter: u64 = 0;
    let mut artifact_counter: u64 = 0;
    let mut key_counter: u64 = 1;

    let num_ops = u.int_in_range(1..=MAX_OPS).unwrap_or(1);

    for _ in 0..num_ops {
        op_counter += 1;
        let op_tag: u8 = u.int_in_range(0..=11).unwrap_or(0);
        match op_tag {
            // 0: OpenReadOnly (up to 2)
            0 => {
                if ro_handles.len() < 2 {
                    let ro_cfg = EngineConfig {
                        wal_replication_mode: Some(active_mode),
                        ..EngineConfig::default()
                    };
                    let ro = Engine::open_readonly_with_config(&db, ro_cfg)
                        .expect("open_readonly alongside writer")
                        .engine;
                    assert!(ro.is_readonly());
                    ro_handles.push(ro);
                }
            }
            // 1: CloseReadOnly
            1 => {
                if let Some(ro) = ro_handles.pop() {
                    ro.close().expect("close ro handle");
                }
            }
            // 2: WriteNode
            2 => {
                let slot = u.int_in_range(0..=5).unwrap_or(0);
                let src_slot = u.int_in_range(0..=3).unwrap_or(0);
                let is_canary = u.arbitrary().unwrap_or(false);
                let lid = format!("lid-{slot}");
                let sid = format!("src-{src_slot}");
                let body = if is_canary {
                    let canary = format!("F56_CANARY_{src_slot}_{op_counter}_XYZZY");
                    source_canaries.entry(sid.clone()).or_default().push(canary.clone());
                    format!("record {canary} payload")
                } else {
                    format!("plain body slot={slot} step={op_counter}")
                };
                match engine.write(&[PreparedWrite::Node {
                    kind: "doc".to_string(),
                    body: body.clone(),
                    source_id: SourceId::new(&sid).expect("source_id"),
                    logical_id: Some(lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                }]) {
                    Ok(_) => {
                        live.insert(lid.clone(), (sid, body));
                        completed_erased_lids.remove(&lid);
                        assert_logical_equivalence(
                            &engine,
                            &ro_handles,
                            &live,
                            &completed_erased_lids,
                        );
                    }
                    Err(EngineError::ErasureIncomplete { stage, .. })
                        if (pending_autonomous_erasure.is_some()
                            || !incomplete_explicit_tickets.is_empty())
                            && stage == "dependency_closure" => {}
                    Err(EngineError::Maintenance(
                        fathomdb_engine::MaintenanceError::QueuedScopeFenced,
                    )) if !queued_tickets.is_empty() => {}
                    Err(other) => panic!("unexpected write error: {other:?}"),
                }
            }
            // 3: ActuateSource
            3 => {
                let slot = u.int_in_range(0..=5).unwrap_or(0);
                let src_slot = u.int_in_range(0..=3).unwrap_or(0);
                let is_canary = u.arbitrary().unwrap_or(false);
                let lid = format!("lid-{slot}");
                let sid = format!("src-{src_slot}");
                let body = if is_canary {
                    let canary = format!("F56_ACT_CANARY_{src_slot}_{op_counter}_QWERTY");
                    source_canaries.entry(sid.clone()).or_default().push(canary.clone());
                    format!("actuated {canary} body")
                } else {
                    format!("actuated plain slot={slot} step={op_counter}")
                };
                let pnode = ProvenancedNodeV1 {
                    kind: "doc".to_string(),
                    body: body.clone(),
                    source_id: SourceId::new(&sid).expect("source_id"),
                    logical_id: Some(lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new(format!("ar-{op_counter}")).expect("ar"),
                        SourceVersionId::new(format!("sv-{op_counter}")).expect("sv"),
                    ),
                };
                let batch = ActuationBatchV1::new(
                    format!("op-{op_counter}"),
                    vec![ActuationOperationV1::PutCanonicalNode(pnode)],
                )
                .expect("actuation batch");
                match engine.actuate(batch) {
                    Ok(_) => {
                        live.insert(lid.clone(), (sid, body));
                        completed_erased_lids.remove(&lid);
                        assert_logical_equivalence(
                            &engine,
                            &ro_handles,
                            &live,
                            &completed_erased_lids,
                        );
                    }
                    Err(EngineError::ErasureIncomplete { stage, .. })
                        if (pending_autonomous_erasure.is_some()
                            || !incomplete_explicit_tickets.is_empty())
                            && stage == "dependency_closure" => {}
                    Err(EngineError::Maintenance(
                        fathomdb_engine::MaintenanceError::QueuedScopeFenced,
                    )) if !queued_tickets.is_empty() => {}
                    Err(other) => panic!("unexpected actuate error: {other:?}"),
                }
            }
            // 4: BulkPageWrite (>1,000 SQLite pages once per iter under ExternalLitestream)
            4 => {
                if !did_bulk_write
                    && active_mode == WalReplicationMode::ExternalLitestream
                    && queued_tickets.is_empty()
                {
                    did_bulk_write = true;
                    let wal_path = sidecar(&db, "-wal");
                    let salt_before = read_wal_salt(&wal_path);
                    let mut salt_active: Option<[u8; 8]> = None;
                    let mut prev_wal: u64 = 0;
                    let big = "B".repeat(16 * 1024);
                    // ~30 batches * 10 rows * 16 KiB ≈ 4.8 MiB (> 1,100 4 KiB WAL frames).
                    for b in 0..30u32 {
                        let batch: Vec<PreparedWrite> = (0..10u32)
                            .map(|r| PreparedWrite::Node {
                                kind: "bulk".to_string(),
                                body: format!("bulk-{b}-{r} {big}"),
                                source_id: SourceId::new("src-bulk").expect("src-bulk"),
                                logical_id: Some(format!("bulk-{b}-{r}")),
                                state: InitialState::Active,
                                reason: None,
                                valid_from: None,
                                valid_until: None,
                                properties: None,
                            })
                            .collect();
                        engine.write(&batch).expect("bulk write");
                        let cur_wal = wal_file_len(&db);
                        if b == 0 {
                            if let (Some(_), Some(sb)) = (&external_pin, salt_before) {
                                assert_eq!(
                                    read_wal_salt(&wal_path),
                                    Some(sb),
                                    "ExternalLitestream WAL salt reset on batch 0 while pinned"
                                );
                            }
                            salt_active = read_wal_salt(&wal_path);
                            prev_wal = cur_wal;
                        } else {
                            assert!(
                                cur_wal >= prev_wal,
                                "ExternalLitestream WAL shrank during bulk writes ({cur_wal} < {prev_wal})"
                            );
                            prev_wal = cur_wal;
                            if let Some(sa) = salt_active {
                                assert_eq!(
                                    read_wal_salt(&wal_path),
                                    Some(sa),
                                    "ExternalLitestream WAL salt reset mid-bulk at batch {b}"
                                );
                            }
                        }
                    }
                    let st = engine.status().expect("status after bulk");
                    assert_eq!(st.wal_bytes, wal_file_len(&db));
                }
            }
            // 5: Drain
            5 => {
                let timeout_ms = match u.int_in_range(0..=2).unwrap_or(1) {
                    0 => 0,
                    1 => 50,
                    _ => 500,
                };
                let _ = engine.drain(timeout_ms);
            }
            // 6: Compact
            6 => {
                let wal_path = sidecar(&db, "-wal");
                let salt_before = read_wal_salt(&wal_path);
                let _ = engine.compact(64);
                if active_mode == WalReplicationMode::ExternalLitestream {
                    if let (Some(_), Some(sb)) = (&external_pin, salt_before) {
                        assert_eq!(
                            read_wal_salt(&wal_path),
                            Some(sb),
                            "ExternalLitestream compact reset WAL salt while pinned"
                        );
                    }
                }
            }
            // 7: Backup / SafeExport + verify_export_file + canary scan
            7 => {
                artifact_counter += 1;
                let use_safe_export = u.arbitrary().unwrap_or(false);
                let out_path = iter_dir.path().join(format!("snap-{artifact_counter}.sqlite"));
                if use_safe_export {
                    let manifest_path = sidecar(&out_path, ".manifest.json");
                    let rep = engine.safe_export(&out_path, &manifest_path).expect("safe_export");
                    let _verified =
                        verify_export_file(&rep.export_path).expect("verify safe_export");
                    let _ = fs::remove_file(&manifest_path);
                } else {
                    let rep = engine.backup(&out_path).expect("backup");
                    let verified = verify_export_file(&rep.path).expect("verify backup");
                    assert_eq!(verified.sha256, rep.sha256);
                }
                for canary in &completed_canaries {
                    assert!(
                        !file_contains_bytes(&out_path, canary.as_bytes()),
                        "completed-erased canary {canary} leaked into snapshot"
                    );
                }
                let _ = fs::remove_file(&out_path);
                let _ = fs::remove_file(sidecar(&out_path, ".sha256"));
            }
            // 8: Status
            8 => {
                let st = engine.status().expect("engine status");
                let actual_wal = wal_file_len(&db);
                assert_eq!(st.wal_bytes, actual_wal, "status.wal_bytes != stat(-wal)");
                assert_eq!(st.wal_replication_mode, active_mode);
                assert_eq!(
                    st.wal_growth_warning,
                    st.wal_bytes >= DEFAULT_WAL_WARNING_THRESHOLD_BYTES
                );
            }
            // 9: Acquire / Release External WAL pin
            9 => {
                if external_pin.is_some() {
                    if let Some((conn, _)) = external_pin.take() {
                        let _ = conn.execute_batch("COMMIT;");
                    }
                } else if db.exists() {
                    if let Ok(conn) = Connection::open_with_flags(
                        &db,
                        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    ) {
                        let _ = conn.pragma_update(None, "query_only", "ON");
                        if conn.execute_batch("BEGIN DEFERRED;").is_ok()
                            && conn
                                .query_row("SELECT 1 FROM sqlite_master LIMIT 1;", [], |r| {
                                    r.get::<_, i64>(0)
                                })
                                .is_ok()
                        {
                            let salt = read_wal_salt(&sidecar(&db, "-wal"));
                            external_pin = Some((conn, salt));
                        }
                    }
                }
            }
            // 10: Policy-accurate erasure
            10 => {
                let src_slot = u.int_in_range(0..=3).unwrap_or(0);
                let sid = format!("src-{src_slot}");
                match persisted_policy {
                    PhysicalErasurePolicy::ExplicitMaintenance => {
                        // Negative policy check: autonomous erase_source must fail closed.
                        let neg = engine.erase_source(&sid);
                        assert!(
                            matches!(neg, Err(EngineError::Maintenance(_))),
                            "erase_source under ExplicitMaintenance must return Maintenance error, got {neg:?}"
                        );

                        let ticket = if let Some(existing) = queued_tickets.get(&sid).cloned() {
                            Some(existing)
                        } else {
                            let key = format!("{key_counter:032x}");
                            key_counter += 1;
                            let mut qm = engine
                                .begin_erasure_maintenance(500)
                                .expect("begin_erasure_maintenance for queue");
                            let qres = qm.queue_physical_erasure(
                                PhysicalErasureSelector::SourceAllAtCut { source_id: sid.clone() },
                                &key,
                            );
                            qm.close().expect("close queue maint");
                            match qres {
                                Ok(QueueResult::Accepted { ticket, .. }) => {
                                    queued_tickets.insert(sid.clone(), ticket.clone());
                                    Some(ticket)
                                }
                                Err(EngineError::Maintenance(
                                    fathomdb_engine::MaintenanceError::ScopeConflict,
                                )) => None,
                                other => panic!("unexpected queue result: {other:?}"),
                            }
                        };

                        let attempt_complete = u.arbitrary().unwrap_or(true);
                        if let Some(ticket) = ticket.filter(|_| attempt_complete) {
                            let mut cm = engine
                                .begin_erasure_maintenance(500)
                                .expect("begin_erasure_maintenance for complete");
                            let res = cm
                                .complete_physical_erasure(&ticket)
                                .expect("complete_physical_erasure");
                            cm.close().expect("close complete maint");
                            match res {
                                CleanupResult::Incomplete { status } => {
                                    assert!(
                                        matches!(
                                            status.blocker,
                                            Some(ErasureBlocker::WalCheckpoint)
                                                | Some(ErasureBlocker::OwnedReaders)
                                        ),
                                        "unexpected blocker: {:?}",
                                        status.blocker
                                    );
                                    incomplete_explicit_tickets.insert(ticket.clone());
                                    // Logical rows may already have been removed; keep oracle consistent.
                                    let removed_lids: Vec<String> = live
                                        .iter()
                                        .filter(|(_, (s, _))| s == &sid)
                                        .map(|(k, _)| k.clone())
                                        .collect();
                                    for lid in removed_lids {
                                        live.remove(&lid);
                                        completed_erased_lids.insert(lid);
                                    }
                                }
                                CleanupResult::Complete { receipt } => {
                                    assert_eq!(receipt.phase, ErasurePhase::Complete);
                                    queued_tickets.remove(&sid);
                                    incomplete_explicit_tickets.remove(&ticket);
                                    let removed_lids: Vec<String> = live
                                        .iter()
                                        .filter(|(_, (s, _))| s == &sid)
                                        .map(|(k, _)| k.clone())
                                        .collect();
                                    for lid in removed_lids {
                                        live.remove(&lid);
                                        completed_erased_lids.insert(lid);
                                    }
                                    if let Some(canaries) = source_canaries.remove(&sid) {
                                        for c in canaries {
                                            completed_canaries.insert(c);
                                        }
                                    }
                                    for c in &completed_canaries {
                                        assert!(
                                            !file_contains_bytes(&db, c.as_bytes()),
                                            "completed canary {c} found in main DB"
                                        );
                                        assert!(
                                            !file_contains_bytes(
                                                &sidecar(&db, "-wal"),
                                                c.as_bytes()
                                            ),
                                            "completed canary {c} found in -wal"
                                        );
                                    }
                                }
                            }
                        }
                    }
                    PhysicalErasurePolicy::Autonomous => {
                        let had_wal = wal_file_len(&db) > 0;
                        let had_rows = live.values().any(|(s, _)| s == &sid);
                        let res = engine.erase_source(&sid);
                        match res {
                            Ok(report) => {
                                assert!(
                                    !(external_pin.is_some() && had_wal && had_rows),
                                    "erase_source unexpectedly succeeded while external WAL pin held non-empty WAL"
                                );
                                if pending_autonomous_erasure.as_deref() == Some(sid.as_str()) {
                                    assert!(report.completed_pending_erasure);
                                    pending_autonomous_erasure = None;
                                }
                                let removed_lids: Vec<String> = live
                                    .iter()
                                    .filter(|(_, (s, _))| s == &sid)
                                    .map(|(k, _)| k.clone())
                                    .collect();
                                for lid in removed_lids {
                                    live.remove(&lid);
                                    completed_erased_lids.insert(lid);
                                }
                                if let Some(canaries) = source_canaries.remove(&sid) {
                                    for c in canaries {
                                        completed_canaries.insert(c);
                                    }
                                }
                                for c in &completed_canaries {
                                    assert!(
                                        !file_contains_bytes(&db, c.as_bytes()),
                                        "autonomous erased canary {c} found in main DB"
                                    );
                                    assert!(
                                        !file_contains_bytes(&sidecar(&db, "-wal"), c.as_bytes()),
                                        "autonomous erased canary {c} found in -wal"
                                    );
                                }
                            }
                            Err(EngineError::ErasureIncomplete { stage, .. }) => {
                                if stage == "physical_admission" {
                                    // Background fathomdb-physical-cleanup worker transiently holds physical_service_gate.
                                } else if let Some(ref owed) = pending_autonomous_erasure {
                                    assert!(
                                        stage == "dependency_closure"
                                            || (owed == &sid && stage == "wal_checkpoint")
                                    );
                                } else {
                                    assert_eq!(stage, "wal_checkpoint");
                                    pending_autonomous_erasure = Some(sid.clone());
                                }
                                let removed_lids: Vec<String> = live
                                    .iter()
                                    .filter(|(_, (s, _))| s == &sid)
                                    .map(|(k, _)| k.clone())
                                    .collect();
                                for lid in removed_lids {
                                    live.remove(&lid);
                                    completed_erased_lids.insert(lid);
                                }
                            }
                            Err(other) => {
                                panic!("unexpected autonomous erase_source error: {other:?}");
                            }
                        }
                    }
                }
            }
            // 11: CloseAndReopen
            _ => {
                // Verify pinned WAL salt before close under ExternalLitestream.
                if active_mode == WalReplicationMode::ExternalLitestream {
                    if let Some((_, Some(sb))) = &external_pin {
                        assert_eq!(
                            read_wal_salt(&sidecar(&db, "-wal")),
                            Some(*sb),
                            "WAL salt changed before close under ExternalLitestream"
                        );
                    }
                }
                while let Some(ro) = ro_handles.pop() {
                    ro.close().expect("close ro before reopen");
                }
                engine.close().expect("close writer before reopen");
                check_sqlite_integrity(&db);

                let next_mode = if u.arbitrary().unwrap_or(false) {
                    WalReplicationMode::ExternalLitestream
                } else {
                    WalReplicationMode::Standard
                };
                let next_policy: Option<PhysicalErasurePolicy> =
                    match u.int_in_range(0..=2).unwrap_or(0) {
                        0 => None,
                        1 => Some(PhysicalErasurePolicy::Autonomous),
                        _ => Some(PhysicalErasurePolicy::ExplicitMaintenance),
                    };

                let reopen_res = Engine::open_with_choice_and_config(
                    &db,
                    EmbedderChoice::None,
                    make_config(next_mode, next_policy),
                );
                let policy_conflict = next_policy.is_some_and(|p| p != persisted_policy);
                let ls_forbidden = next_mode == WalReplicationMode::ExternalLitestream
                    && persisted_policy != PhysicalErasurePolicy::ExplicitMaintenance;

                if ls_forbidden || policy_conflict {
                    assert!(
                        reopen_res.is_err(),
                        "reopen with mode={next_mode:?} policy={next_policy:?} persisted={persisted_policy:?} must fail closed"
                    );
                    // Reopen with valid persisted settings to continue the sequence.
                    engine = Arc::new(
                        Engine::open_with_choice_and_config(
                            &db,
                            EmbedderChoice::None,
                            make_config(active_mode, Some(persisted_policy)),
                        )
                        .expect("reopen with valid persisted settings")
                        .engine,
                    );
                } else {
                    active_mode = next_mode;
                    engine = Arc::new(reopen_res.expect("valid reopen").engine);
                }
                assert_logical_equivalence(&engine, &ro_handles, &live, &completed_erased_lids);
            }
        }
    }

    // Release external pin, close RO handles, close writer, final integrity check.
    if let Some((conn, _)) = external_pin.take() {
        let _ = conn.execute_batch("COMMIT;");
    }
    while let Some(ro) = ro_handles.pop() {
        ro.close().expect("final close ro");
    }
    engine.close().expect("final close writer");
    check_sqlite_integrity(&db);
});
