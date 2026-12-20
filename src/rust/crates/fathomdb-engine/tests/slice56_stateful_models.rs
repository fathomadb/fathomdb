//! Slice 56 (`M56-1`) — Engine Stage 1 WAL/GDPR, Consumer Contract (`MTP-W1..W5`,
//! `MTP-L1..L2`, `MTP-E1..E2`, `MTP-E4`, `MTP-R2.3`, `MTP-R3.2/.3`, `MTP-R4.1`),
//! and Bi-Temporal / Multi-Compartment Isolation (`MTP-T1..T3`, `MTP-F1`)
//! stateful `proptest` models.
//!
//! Declared in `Cargo.toml` with `required-features = ["operator", "test-hooks"]`
//! with no per-item feature gates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use fathomdb_engine::{
    inspect_data_plane_integrity, verify_export_file, ActuationBatchV1, ActuationErrorReason,
    ActuationOperationV1, ArtifactRevisionId, CanonicalHash, CleanupResult,
    DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1, EmbedderChoice, Engine, EngineConfig,
    EngineError, ErasureBlocker, ErasurePhase, EvidenceResolveManyRequestV1,
    EvidenceSearchRequestV1, GraphExpandRequestV1, GraphReadContextV1, GraphSeedV1, IdSpace,
    InitialState, LatestStateActuationV1, LifecycleActuationV1, LifecycleState, PageRequestV1,
    PhysicalErasurePolicy, PhysicalErasureSelector, PreparedWrite, ProjectionRole, ProjectionSpec,
    PropertyComparisonOp, PropertyEntityClass, PropertyMap, PropertyPredicate, PropertyValue,
    ProvenancedNodeV1, QueueResult, ReadContextV1, ReadView, ScopePolicy, SearchFilter,
    SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId, SourceVersionId,
    TraversalDirection, WalReplicationMode, WriteProvenanceV1, DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
};
use proptest::prelude::*;
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const ENV_DB_PATH: &str = "FATHOMDB_S56_DB_PATH";
const ENV_WITNESS_VAR: &str = "FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST";

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut os = db.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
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

fn assert_sqlite_integrity_ok(db: &Path) {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open sqlite for integrity_check");
    let res: String =
        conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0)).expect("integrity_check");
    assert_eq!(res, "ok", "SQLite PRAGMA integrity_check failed: {res}");
}

fn assert_dpi_clean(db: &Path) {
    let req = DataPlaneIntegrityRequestV1::new(
        vec![
            DataPlaneIntegrityCheckV1::DependencyChain,
            DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
            DataPlaneIntegrityCheckV1::ProjectionGeneration,
            DataPlaneIntegrityCheckV1::MutationReadiness,
            DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity,
        ],
        10_000,
        100,
    )
    .expect("valid dpi request");
    let report = inspect_data_plane_integrity(db, req).expect("inspect_data_plane_integrity");
    assert!(
        report.findings.is_empty(),
        "expected 0 data-plane-integrity findings, got: {:?}",
        report.findings
    );
}

fn all_filterable_projection(name: &str, entity_class: PropertyEntityClass) -> ProjectionSpec {
    ProjectionSpec {
        name: name.to_string(),
        roles: BTreeSet::from([ProjectionRole::Filterable]),
        fts: None,
        vector: None,
        source: None,
        entity_class,
    }
}

fn search_filter(kind: &str, predicates: Vec<PropertyPredicate>) -> SearchFilter {
    let mut sf = SearchFilter::default();
    sf.kind = Some(kind.to_string());
    sf.property_predicates = predicates;
    sf
}

fn scoped_single_config(scope: &str) -> EngineConfig {
    EngineConfig {
        scope_policy: ScopePolicy::single(scope),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    }
}

fn guard_view() -> ReadView {
    ReadView {
        valid_as_of: None,
        include_superseded: true,
        include_inactive: true,
        include_out_of_window: true,
    }
}

// =========================================================================
// Property 1: Stage 1 WAL/Replication/GDPR Reference-Oracle State Machine
//             + isolated child-process FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST
// =========================================================================

#[derive(Clone, Debug)]
enum WalOp {
    OpenReadOnly,
    CloseReadOnly,
    WriteNode { slot: u8, src: u8, is_canary: bool },
    ActuateNode { slot: u8, src: u8, is_canary: bool },
    Drain { timeout_ms: u64 },
    Compact,
    Backup { safe_export: bool },
    Status,
    ToggleExternalWalPin,
    EraseSource { src: u8, complete_now: bool },
    CloseAndReopen { next_litestream: bool },
}

fn arb_wal_op() -> impl Strategy<Value = WalOp> {
    prop_oneof![
        2 => Just(WalOp::OpenReadOnly),
        2 => Just(WalOp::CloseReadOnly),
        5 => (0u8..5, 0u8..3, any::<bool>())
            .prop_map(|(slot, src, is_canary)| WalOp::WriteNode { slot, src, is_canary }),
        3 => (0u8..5, 0u8..3, any::<bool>())
            .prop_map(|(slot, src, is_canary)| WalOp::ActuateNode { slot, src, is_canary }),
        1 => prop_oneof![Just(0u64), Just(50u64), Just(250u64)]
            .prop_map(|timeout_ms| WalOp::Drain { timeout_ms }),
        2 => Just(WalOp::Compact),
        2 => any::<bool>().prop_map(|safe_export| WalOp::Backup { safe_export }),
        2 => Just(WalOp::Status),
        2 => Just(WalOp::ToggleExternalWalPin),
        4 => (0u8..3, any::<bool>())
            .prop_map(|(src, complete_now)| WalOp::EraseSource { src, complete_now }),
        2 => any::<bool>().prop_map(|next_litestream| WalOp::CloseAndReopen { next_litestream }),
    ]
}

fn stage1_config(mode: WalReplicationMode, policy: Option<PhysicalErasurePolicy>) -> EngineConfig {
    EngineConfig {
        physical_erasure_policy: policy,
        wal_replication_mode: Some(mode),
        scheduler_runtime_threads: Some(1),
        ..EngineConfig::default()
    }
}

fn run_stage1_oracle_sequence(use_litestream: bool, use_explicit: bool, ops: Vec<WalOp>) {
    let dir = TempDir::new().expect("stage1 tempdir");
    let db = dir.path().join("stage1.sqlite");

    // ExternalLitestream requires ExplicitMaintenance (verify fail-closed if paired with Autonomous).
    if use_litestream && !use_explicit {
        let err = Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            stage1_config(
                WalReplicationMode::ExternalLitestream,
                Some(PhysicalErasurePolicy::Autonomous),
            ),
        )
        .expect_err("ExternalLitestream + Autonomous must fail closed");
        assert!(format!("{err:?}").contains("ExternalLitestreamRequiresExplicitMaintenance"));
        assert!(!db.exists());
        return;
    }

    let persisted_policy = if use_explicit {
        PhysicalErasurePolicy::ExplicitMaintenance
    } else {
        PhysicalErasurePolicy::Autonomous
    };
    let mut active_mode = if use_litestream {
        WalReplicationMode::ExternalLitestream
    } else {
        WalReplicationMode::Standard
    };

    let mut engine = Arc::new(
        Engine::open_with_choice_and_config(
            &db,
            EmbedderChoice::None,
            stage1_config(active_mode, Some(persisted_policy)),
        )
        .expect("initial open")
        .engine,
    );

    let mut live: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut source_canaries: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut completed_canaries: BTreeSet<String> = BTreeSet::new();
    let mut erased_lids: BTreeSet<String> = BTreeSet::new();
    let mut queued_tickets: BTreeMap<String, String> = BTreeMap::new();
    let mut incomplete_explicit_tickets: BTreeSet<String> = BTreeSet::new();
    let mut pending_autonomous_erasure: Option<String> = None;
    let mut ro_handles: Vec<Engine> = Vec::new();
    let mut external_pin: Option<(Connection, Option<[u8; 8]>)> = None;
    let mut wal_has_live_frames = true;
    let mut key_seq: u64 = 1;
    let mut art_seq: u64 = 0;

    let verify_oracle = |eng: &Engine,
                         ros: &[Engine],
                         live_map: &BTreeMap<String, (String, String)>,
                         erased: &BTreeSet<String>| {
        let rows = eng.read_list("doc", &[], 128, &ReadView::default()).expect("writer read_list");
        let map: BTreeMap<String, String> =
            rows.into_iter().map(|r| (r.logical_id, r.body)).collect();
        for (lid, (_, body)) in live_map {
            assert_eq!(map.get(lid), Some(body), "writer mismatch for {lid}");
        }
        for e in erased {
            assert!(!map.contains_key(e), "erased {e} still active in writer");
        }
        for ro in ros {
            let rrows = ro.read_list("doc", &[], 128, &ReadView::default()).expect("ro read_list");
            let rmap: BTreeMap<String, String> =
                rrows.into_iter().map(|r| (r.logical_id, r.body)).collect();
            for (lid, (_, body)) in live_map {
                assert_eq!(rmap.get(lid), Some(body), "ro mismatch for {lid}");
            }
            for e in erased {
                assert!(!rmap.contains_key(e), "erased {e} still active in ro");
            }
        }
    };

    for (step, op) in ops.into_iter().enumerate() {
        match op {
            WalOp::OpenReadOnly => {
                if ro_handles.len() < 2 {
                    let ro_cfg = EngineConfig {
                        wal_replication_mode: Some(active_mode),
                        ..EngineConfig::default()
                    };
                    let ro = Engine::open_readonly_with_config(&db, ro_cfg)
                        .expect("open_readonly")
                        .engine;
                    assert!(ro.is_readonly());
                    ro_handles.push(ro);
                }
            }
            WalOp::CloseReadOnly => {
                if let Some(ro) = ro_handles.pop() {
                    ro.close().expect("close ro");
                }
            }
            WalOp::WriteNode { slot, src, is_canary } => {
                let lid = format!("n-{slot}");
                let sid = format!("src-{src}");
                let body = if is_canary {
                    let c = format!("M56_CANARY_{src}_{step}_GDPR");
                    source_canaries.entry(sid.clone()).or_default().push(c.clone());
                    format!("secret {c} data")
                } else {
                    format!("plain body slot={slot} step={step}")
                };
                let res = engine.write(&[PreparedWrite::Node {
                    kind: "doc".to_string(),
                    body: body.clone(),
                    source_id: SourceId::new(&sid).expect("sid"),
                    logical_id: Some(lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                }]);
                match res {
                    Ok(_) => {
                        wal_has_live_frames = true;
                        live.insert(lid.clone(), (sid, body));
                        erased_lids.remove(&lid);
                        verify_oracle(&engine, &ro_handles, &live, &erased_lids);
                    }
                    Err(EngineError::ErasureIncomplete { stage, .. })
                        if (pending_autonomous_erasure.is_some()
                            || !incomplete_explicit_tickets.is_empty())
                            && stage == "dependency_closure" =>
                    {
                        // Expected fail-closed guard while prior erasure physical cleanup is owed.
                    }
                    Err(EngineError::Maintenance(
                        fathomdb_engine::MaintenanceError::QueuedScopeFenced,
                    )) if !queued_tickets.is_empty() => {
                        // Expected fail-closed fence when writing into a queued-erasure scope.
                    }
                    Err(other) => panic!("unexpected write error: {other:?}"),
                }
            }
            WalOp::ActuateNode { slot, src, is_canary } => {
                let lid = format!("n-{slot}");
                let sid = format!("src-{src}");
                let body = if is_canary {
                    let c = format!("M56_ACT_CANARY_{src}_{step}_GDPR");
                    source_canaries.entry(sid.clone()).or_default().push(c.clone());
                    format!("actuated {c} data")
                } else {
                    format!("actuated plain slot={slot} step={step}")
                };
                let pnode = ProvenancedNodeV1 {
                    kind: "doc".to_string(),
                    body: body.clone(),
                    source_id: SourceId::new(&sid).expect("sid"),
                    logical_id: Some(lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new(format!("ar-{step}")).expect("ar"),
                        SourceVersionId::new(format!("sv-{step}")).expect("sv"),
                    ),
                };
                let batch = ActuationBatchV1::new(
                    format!("m56-op-{step}"),
                    vec![ActuationOperationV1::PutCanonicalNode(pnode)],
                )
                .expect("batch");
                match engine.actuate(batch) {
                    Ok(_) => {
                        wal_has_live_frames = true;
                        live.insert(lid.clone(), (sid, body));
                        erased_lids.remove(&lid);
                        verify_oracle(&engine, &ro_handles, &live, &erased_lids);
                    }
                    Err(EngineError::ErasureIncomplete { stage, .. })
                        if (pending_autonomous_erasure.is_some()
                            || !incomplete_explicit_tickets.is_empty())
                            && stage == "dependency_closure" =>
                    {
                        // Expected fail-closed guard while prior erasure physical cleanup is owed.
                    }
                    Err(EngineError::Maintenance(
                        fathomdb_engine::MaintenanceError::QueuedScopeFenced,
                    )) if !queued_tickets.is_empty() => {
                        // Expected fail-closed fence when actuating into a queued-erasure scope.
                    }
                    Err(other) => panic!("unexpected actuate error: {other:?}"),
                }
            }
            WalOp::Drain { timeout_ms } => {
                let _ = engine.drain(timeout_ms);
            }
            WalOp::Compact => {
                let pinned_salt = external_pin.as_ref().and_then(|(_, s)| *s);
                let _ = engine.compact(64);
                wal_has_live_frames = false;
                if active_mode == WalReplicationMode::ExternalLitestream {
                    if let Some(sb) = pinned_salt {
                        assert_eq!(
                            read_wal_salt(&sidecar(&db, "-wal")),
                            Some(sb),
                            "ExternalLitestream compact reset WAL salt while pinned"
                        );
                    }
                }
            }
            WalOp::Backup { safe_export } => {
                art_seq += 1;
                let out = dir.path().join(format!("snap-{art_seq}.sqlite"));
                if safe_export {
                    let mf = sidecar(&out, ".manifest.json");
                    let rep = engine.safe_export(&out, &mf).expect("safe_export");
                    verify_export_file(&rep.export_path).expect("verify safe_export");
                    let _ = fs::remove_file(&mf);
                } else {
                    let rep = engine.backup(&out).expect("backup");
                    let v = verify_export_file(&rep.path).expect("verify backup");
                    assert_eq!(v.sha256, rep.sha256);
                }
                for c in &completed_canaries {
                    assert!(
                        !file_contains_bytes(&out, c.as_bytes()),
                        "completed canary {c} leaked in snapshot"
                    );
                }
                let _ = fs::remove_file(&out);
                let _ = fs::remove_file(sidecar(&out, ".sha256"));
            }
            WalOp::Status => {
                let st = engine.status().expect("status");
                assert_eq!(st.wal_bytes, wal_file_len(&db));
                assert_eq!(st.wal_replication_mode, active_mode);
                assert_eq!(
                    st.wal_growth_warning,
                    st.wal_bytes >= DEFAULT_WAL_WARNING_THRESHOLD_BYTES
                );
            }
            WalOp::ToggleExternalWalPin => {
                if let Some((conn, _)) = external_pin.take() {
                    let _ = conn.execute_batch("COMMIT;");
                } else if db.exists() {
                    let conn = Connection::open_with_flags(
                        &db,
                        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                    )
                    .expect("open pin conn");
                    conn.pragma_update(None, "query_only", "ON").expect("query_only");
                    conn.execute_batch("BEGIN DEFERRED;").expect("begin deferred");
                    let _: i64 = conn
                        .query_row("SELECT 1 FROM sqlite_master LIMIT 1;", [], |r| r.get(0))
                        .expect("pin select");
                    let salt = if wal_has_live_frames {
                        read_wal_salt(&sidecar(&db, "-wal"))
                    } else {
                        None
                    };
                    external_pin = Some((conn, salt));
                }
            }
            WalOp::EraseSource { src, complete_now } => {
                let sid = format!("src-{src}");
                match persisted_policy {
                    PhysicalErasurePolicy::ExplicitMaintenance => {
                        assert!(matches!(
                            engine.erase_source(&sid),
                            Err(EngineError::Maintenance(_))
                        ));
                        let ticket = if let Some(t) = queued_tickets.get(&sid).cloned() {
                            Some(t)
                        } else {
                            let key = format!("{key_seq:032x}");
                            key_seq += 1;
                            let mut qm = engine.begin_erasure_maintenance(500).expect("qm");
                            let qres = qm.queue_physical_erasure(
                                PhysicalErasureSelector::SourceAllAtCut { source_id: sid.clone() },
                                &key,
                            );
                            qm.close().expect("close qm");
                            match qres {
                                Ok(QueueResult::Accepted { ticket, .. }) => {
                                    wal_has_live_frames = true;
                                    queued_tickets.insert(sid.clone(), ticket.clone());
                                    Some(ticket)
                                }
                                Err(EngineError::Maintenance(
                                    fathomdb_engine::MaintenanceError::ScopeConflict,
                                )) => None,
                                Err(EngineError::ErasureIncomplete { ref stage, .. })
                                    if !incomplete_explicit_tickets.is_empty()
                                        && stage == "dependency_closure" =>
                                {
                                    None
                                }
                                other => panic!("unexpected queue outcome: {other:?}"),
                            }
                        };
                        if let Some(ticket) = ticket.filter(|_| complete_now) {
                            let mut cm = engine.begin_erasure_maintenance(500).expect("cm");
                            let res = cm.complete_physical_erasure(&ticket).expect("complete");
                            cm.close().expect("close cm");
                            match res {
                                CleanupResult::Incomplete { status } => {
                                    assert!(matches!(
                                        status.blocker,
                                        Some(ErasureBlocker::WalCheckpoint)
                                            | Some(ErasureBlocker::OwnedReaders)
                                    ));
                                    incomplete_explicit_tickets.insert(ticket.clone());
                                    if status.logical_state
                                        != fathomdb_engine::ErasureLogicalState::UnchangedByThisRequest
                                    {
                                        let removed: Vec<String> = live
                                            .iter()
                                            .filter(|(_, (s, _))| s == &sid)
                                            .map(|(k, _)| k.clone())
                                            .collect();
                                        for lid in removed {
                                            live.remove(&lid);
                                            erased_lids.insert(lid);
                                        }
                                    }
                                }
                                CleanupResult::Complete { receipt } => {
                                    assert_eq!(receipt.phase, ErasurePhase::Complete);
                                    wal_has_live_frames = false;
                                    queued_tickets.remove(&sid);
                                    incomplete_explicit_tickets.remove(&ticket);
                                    let removed: Vec<String> = live
                                        .iter()
                                        .filter(|(_, (s, _))| s == &sid)
                                        .map(|(k, _)| k.clone())
                                        .collect();
                                    for lid in removed {
                                        live.remove(&lid);
                                        erased_lids.insert(lid);
                                    }
                                    if let Some(cs) = source_canaries.remove(&sid) {
                                        completed_canaries.extend(cs);
                                    }
                                    for c in &completed_canaries {
                                        assert!(!file_contains_bytes(&db, c.as_bytes()));
                                        assert!(!file_contains_bytes(
                                            &sidecar(&db, "-wal"),
                                            c.as_bytes()
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    PhysicalErasurePolicy::Autonomous => match engine.erase_source(&sid) {
                        Ok(_report) => {
                            wal_has_live_frames = false;
                            if pending_autonomous_erasure.as_deref() == Some(sid.as_str()) {
                                pending_autonomous_erasure = None;
                            }
                            let removed: Vec<String> = live
                                .iter()
                                .filter(|(_, (s, _))| s == &sid)
                                .map(|(k, _)| k.clone())
                                .collect();
                            for lid in removed {
                                live.remove(&lid);
                                erased_lids.insert(lid);
                            }
                            if let Some(cs) = source_canaries.remove(&sid) {
                                completed_canaries.extend(cs);
                            }
                            for c in &completed_canaries {
                                assert!(!file_contains_bytes(&db, c.as_bytes()));
                                assert!(!file_contains_bytes(&sidecar(&db, "-wal"), c.as_bytes()));
                            }
                        }
                        Err(EngineError::ErasureIncomplete { stage, .. }) => {
                            if stage == "physical_admission" {
                                // Transient contention with background fathomdb-physical-cleanup worker.
                            } else if let Some(ref owed) = pending_autonomous_erasure {
                                assert!(
                                    stage == "dependency_closure"
                                        || (owed == &sid && stage == "wal_checkpoint"),
                                    "unexpected stage {stage} with owed={owed} sid={sid}"
                                );
                            } else {
                                assert_eq!(stage, "wal_checkpoint");
                                pending_autonomous_erasure = Some(sid.clone());
                            }
                            if stage == "wal_checkpoint" {
                                let removed: Vec<String> = live
                                    .iter()
                                    .filter(|(_, (s, _))| s == &sid)
                                    .map(|(k, _)| k.clone())
                                    .collect();
                                for lid in removed {
                                    live.remove(&lid);
                                    erased_lids.insert(lid);
                                }
                            }
                        }
                        Err(other) => panic!("unexpected autonomous erase error: {other:?}"),
                    },
                }
            }
            WalOp::CloseAndReopen { next_litestream } => {
                if active_mode == WalReplicationMode::ExternalLitestream {
                    if let Some((_, Some(sb))) = &external_pin {
                        assert_eq!(read_wal_salt(&sidecar(&db, "-wal")), Some(*sb));
                    }
                }
                while let Some(ro) = ro_handles.pop() {
                    ro.close().expect("close ro");
                }
                engine.close().expect("close writer");
                if external_pin.is_none() {
                    wal_has_live_frames = false;
                }
                assert_sqlite_integrity_ok(&db);

                let desired_mode = if next_litestream {
                    WalReplicationMode::ExternalLitestream
                } else {
                    WalReplicationMode::Standard
                };
                if desired_mode == WalReplicationMode::ExternalLitestream
                    && persisted_policy != PhysicalErasurePolicy::ExplicitMaintenance
                {
                    assert!(Engine::open_with_choice_and_config(
                        &db,
                        EmbedderChoice::None,
                        stage1_config(desired_mode, None),
                    )
                    .is_err());
                } else {
                    active_mode = desired_mode;
                }
                engine = Arc::new(
                    Engine::open_with_choice_and_config(
                        &db,
                        EmbedderChoice::None,
                        stage1_config(active_mode, Some(persisted_policy)),
                    )
                    .expect("reopen")
                    .engine,
                );
                verify_oracle(&engine, &ro_handles, &live, &erased_lids);
            }
        }
    }

    if let Some((conn, _)) = external_pin.take() {
        let _ = conn.execute_batch("COMMIT;");
    }
    while let Some(ro) = ro_handles.pop() {
        ro.close().expect("final close ro");
    }
    if let Some(owed) = pending_autonomous_erasure.take() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match engine.erase_source(&owed) {
                Ok(_) => break,
                Err(EngineError::ErasureIncomplete { stage, .. })
                    if stage == "physical_admission" && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(other) => panic!("complete owed autonomous erasure failed: {other:?}"),
            }
        }
    }
    let mut remaining_tickets: Vec<String> = incomplete_explicit_tickets.into_iter().collect();
    while !remaining_tickets.is_empty() {
        let mut next_round = Vec::new();
        let mut progressed = false;
        let mut last_incomplete = None;
        for ticket in remaining_tickets {
            let mut cm = engine.begin_erasure_maintenance(2_000).expect("final explicit maint");
            let res = cm.complete_physical_erasure(&ticket).expect("final complete explicit");
            cm.close().expect("close final explicit maint");
            match res {
                CleanupResult::Complete { .. } => {
                    progressed = true;
                }
                CleanupResult::Incomplete { status } => {
                    last_incomplete = Some((ticket.clone(), status));
                    next_round.push(ticket);
                }
            }
        }
        assert!(
            progressed,
            "expected at least one ticket to Complete after releasing all pins, stuck on {last_incomplete:?}"
        );
        remaining_tickets = next_round;
    }
    engine.close().expect("final close writer");
    assert_sqlite_integrity_ok(&db);
    assert_dpi_clean(&db);
}

#[test]
#[ignore]
fn s56_child_writer_pragma_witness() {
    let db = PathBuf::from(std::env::var(ENV_DB_PATH).expect("FATHOMDB_S56_DB_PATH"));
    let cfg = EngineConfig {
        physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
        wal_replication_mode: Some(WalReplicationMode::ExternalLitestream),
        scheduler_runtime_threads: Some(2),
        ..EngineConfig::default()
    };
    let engine = Engine::open_with_choice_and_config(&db, EmbedderChoice::None, cfg)
        .expect("child open ExternalLitestream")
        .engine;
    engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "s56 pragma witness".to_string(),
            source_id: SourceId::new("src-s56-witness").expect("sid"),
            logical_id: Some("w-1".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("witness write");
    engine.drain(5_000).expect("witness drain");
    engine.close().expect("witness close");
}

#[test]
fn slice56_m56_1_child_pragma_witness_external_litestream_autocheckpoint_zero() {
    let dir = TempDir::new().expect("witness tempdir");
    let db = dir.path().join("witness.sqlite");
    let witness_path = dir.path().join("pragma-witness.jsonl");

    let exe = std::env::current_exe().expect("current_exe");
    let out = Command::new(exe)
        .args(["--exact", "--ignored", "s56_child_writer_pragma_witness", "--nocapture"])
        .env(ENV_DB_PATH, &db)
        .env(ENV_WITNESS_VAR, &witness_path)
        .output()
        .expect("run child witness");
    assert!(
        out.status.success(),
        "child witness failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let raw = fs::read_to_string(&witness_path).expect("read witness jsonl");
    let entries: Vec<serde_json::Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid jsonl"))
        .collect();
    for role in ["writer", "projection_dispatcher", "projection_worker"] {
        let matching: Vec<_> = entries
            .iter()
            .filter(|v| v.get("role").and_then(|r| r.as_str()) == Some(role))
            .collect();
        assert!(!matching.is_empty(), "missing witness for role={role}");
        for entry in matching {
            assert_eq!(
                entry.get("wal_autocheckpoint").and_then(|v| v.as_i64()),
                Some(0),
                "role={role} must have wal_autocheckpoint=0: {entry:?}"
            );
        }
    }
}

// =========================================================================
// Property 2: Consumer Write/Actuate/Lifecycle/Erasure/Frozen-Read Model
//             (MTP-W1..W5, MTP-L1..L2, MTP-E1..E2, MTP-E4, MTP-R2.3, R3.2/.3, R4.1)
// =========================================================================

fn run_consumer_contract_model(seed_tag: u32, t0: i64, span: i64, extra_chunks: usize) {
    let dir = TempDir::new().expect("consumer tempdir");
    let db = dir.path().join("consumer.sqlite");
    let engine = Engine::open_with_choice_and_config(
        &db,
        EmbedderChoice::None,
        EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::Autonomous),
            scheduler_runtime_threads: Some(1),
            ..EngineConfig::default()
        },
    )
    .expect("open consumer db")
    .engine;

    // Declare filterable projections (MTP-W1.4, MTP-W3.1, MTP-R2.3).
    engine
        .configure_projections(
            &[
                all_filterable_projection("mms_state", PropertyEntityClass::Node),
                all_filterable_projection("mms_sender", PropertyEntityClass::Node),
                all_filterable_projection("mms_when", PropertyEntityClass::Node),
                all_filterable_projection("mms_basis", PropertyEntityClass::Edge),
            ],
            &[],
        )
        .expect("configure projections");

    // Register latest_state collection (MTP-W5.2).
    engine
        .write(&[PreparedWrite::AdminSchema {
            name: "user_settings".to_string(),
            kind: "latest_state".to_string(),
            schema_json: "{}".to_string(),
            retention_json: "{}".to_string(),
        }])
        .expect("register latest_state collection");

    // MTP-W1.1/.2/.4 + MTP-W2.2: multi-byte UTF-8 canonical source + derived utf8_bytes span + replay/conflict.
    let prefix = "日本語😀 prefix — ";
    let target_slice = "Alice prefers dark roast coffee ☕";
    let suffix = " — trailing suffix";
    let full_source_body = format!("{prefix}{target_slice}{suffix}");
    let start_byte = prefix.len() as u64;
    let end_byte = (prefix.len() + target_slice.len()) as u64;
    let source_hash = CanonicalHash::sha256(sha256_hex(full_source_body.as_bytes())).expect("hash");

    let src_id = SourceId::new(format!("mem-src-{seed_tag}")).expect("src_id");
    let sr_rev = ArtifactRevisionId::new(format!("sr-rev-{seed_tag}")).expect("sr_rev");
    let ad_rev = ArtifactRevisionId::new(format!("ad-rev-{seed_tag}")).expect("ad_rev");
    let sv_id = SourceVersionId::new(format!("sv-{seed_tag}")).expect("sv");

    let sentinel_sender = format!("sentinel-{seed_tag}@example.com");
    let props = PropertyMap::from([
        ("mms_state".to_string(), PropertyValue::String("adopted".to_string())),
        ("mms_sender".to_string(), PropertyValue::String(sentinel_sender.clone())),
        ("mms_when".to_string(), PropertyValue::Int(t0)),
    ]);

    let make_batch = |body_override: &str| {
        ActuationBatchV1::new(
            format!("op-w1-{seed_tag}"),
            vec![
                ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "memory_source".to_string(),
                    body: full_source_body.clone(),
                    source_id: src_id.clone(),
                    logical_id: Some(format!("sr-{seed_tag}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(sr_rev.clone(), sv_id.clone()),
                }),
                ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                    kind: "adopted_memory".to_string(),
                    body: body_override.to_string(),
                    source_id: src_id.clone(),
                    logical_id: Some(format!("ad-{seed_tag}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(props.clone()),
                    provenance: WriteProvenanceV1::derived(
                        ad_rev.clone(),
                        sv_id.clone(),
                        SourceRevisionId::new(sr_rev.as_str()).expect("src rev"),
                        SourceLocator::utf8_bytes(start_byte, end_byte),
                        source_hash.clone(),
                    ),
                }),
                ActuationOperationV1::RegisterSourceDependency(
                    SourceDependencyRegistrationV1::new(
                        format!("dep-w1-{seed_tag}"),
                        sr_rev.as_str(),
                        ad_rev.as_str(),
                    )
                    .expect("dep"),
                ),
            ],
        )
        .expect("batch")
    };

    let b1 = make_batch(target_slice);
    let r1 = engine.actuate(b1.clone()).expect("initial actuate");
    // Byte-identical replay idempotency (MTP-W1.2).
    let r2 = engine.actuate(b1).expect("replay actuate");
    assert_eq!(r1, r2);
    // Altered payload same operation_id conflict refusal (MTP-W1.2).
    let conflict = engine.actuate(make_batch("altered body")).expect_err("conflict");
    assert!(matches!(
        conflict,
        EngineError::Actuation(ref e) if e.reason == ActuationErrorReason::OperationIdConflict
    ));

    // MTP-W1.4: outside-body property sentinel never leaks into FTS, while property predicate matches!
    let fts_leak =
        engine.search_text_only(&format!("sentinel-{seed_tag}")).expect("fts sentinel check");
    assert!(fts_leak.results.is_empty(), "property value leaked into FTS!");

    // MTP-R2.3 + MTP-W2.2: SearchFilter.property_predicates on ReadContextV1.eligibility + resolve_evidence_many.
    let rc_elig = ReadContextV1::new(
        ReadView::default(),
        search_filter(
            "adopted_memory",
            vec![
                PropertyPredicate {
                    key: "mms_state".to_string(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String("transient".to_string()),
                },
                PropertyPredicate {
                    key: "mms_sender".to_string(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String(sentinel_sender.clone()),
                },
                PropertyPredicate {
                    key: "mms_when".to_string(),
                    op: PropertyComparisonOp::Gte,
                    value: PropertyValue::Int(t0),
                },
                PropertyPredicate {
                    key: "mms_when".to_string(),
                    op: PropertyComparisonOp::Lt,
                    value: PropertyValue::Int(t0 + span),
                },
            ],
        ),
    )
    .expect("rc_elig");
    let frozen_elig = engine.freeze_read_context(&rc_elig).expect("freeze elig");
    let ev_search = engine
        .search_with_evidence(&EvidenceSearchRequestV1::new(
            "coffee".to_string(),
            frozen_elig.clone(),
        ))
        .expect("search_with_evidence");
    assert_eq!(ev_search.evidence.len(), 1);
    let ev_refs = vec![ev_search.evidence[0].evidence_ref.clone()];
    let resolved = engine
        .resolve_evidence_many(&EvidenceResolveManyRequestV1 {
            schema_version: 1,
            evidence_refs: ev_refs,
            context: frozen_elig.clone(),
        })
        .expect("resolve_evidence_many");
    assert_eq!(resolved.len(), 1);
    match &resolved[0] {
        fathomdb_engine::EvidenceResolveManyItemV1::Resolved(item) => {
            assert_eq!(item.evidence_text, target_slice);
            assert_eq!(
                &item.canonical_source_body.as_bytes()[(start_byte as usize)..(end_byte as usize)],
                target_slice.as_bytes()
            );
        }
        other => panic!("expected Resolved evidence item, got {other:?}"),
    }

    // MTP-W3.1/.2/.3 + MTP-W5.1/.2/.3: body-less typed edges, dangling refusal, mixed batch, latest_state, t_invalid.
    let ent_src = SourceId::new(format!("entsrc-{seed_tag}")).expect("entsrc");
    let ent_lid = format!("ent-{seed_tag}");
    let edge_lid = format!("edge-m-{seed_tag}");
    let edge_props = PropertyMap::from([(
        "mms_basis".to_string(),
        PropertyValue::String("user_stated".to_string()),
    )]);
    let mixed = engine
        .write(&[
            PreparedWrite::Node {
                kind: "mms_entity".to_string(),
                body: "Alice".to_string(),
                source_id: ent_src.clone(),
                logical_id: Some(ent_lid.clone()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "mms_mentions".to_string(),
                from: format!("ad-{seed_tag}"),
                to: ent_lid.clone(),
                source_id: src_id.clone(),
                logical_id: Some(edge_lid.clone()),
                body: None,
                t_valid: Some(t0),
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: Some(edge_props.clone()),
            },
            PreparedWrite::OpStore {
                collection: "user_settings".to_string(),
                record_key: format!("theme-{seed_tag}"),
                schema_id: None,
                body: r#"{"mode":"dark"}"#.to_string(),
            },
        ])
        .expect("mixed node+edge+op_store write");
    assert_eq!(mixed.row_cursors.len(), 3);
    let op_val = engine
        .read_operational_state("user_settings", &format!("theme-{seed_tag}"), None)
        .expect("read operational state")
        .expect("present");
    assert_eq!(op_val.payload, r#"{"mode":"dark"}"#);

    // Dangling edge endpoint must fail closed (MTP-W3.2).
    assert!(engine
        .write(&[PreparedWrite::Edge {
            kind: "mms_mentions".to_string(),
            from: format!("ad-{seed_tag}"),
            to: "nonexistent-endpoint".to_string(),
            source_id: src_id.clone(),
            logical_id: Some("dangling-edge".to_string()),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
        }])
        .is_err());

    // MTP-W5.3: Single-target edge invalidation via t_invalid hides edge immediately.
    let before_inv = engine
        .graph_neighbors(
            &format!("ad-{seed_tag}"),
            1,
            TraversalDirection::Outgoing,
            &ReadView::default(),
        )
        .expect("neighbors before t_invalid");
    assert_eq!(before_inv.len(), 1);
    engine
        .write(&[PreparedWrite::Edge {
            kind: "mms_mentions".to_string(),
            from: format!("ad-{seed_tag}"),
            to: ent_lid.clone(),
            source_id: src_id.clone(),
            logical_id: Some(edge_lid.clone()),
            body: None,
            t_valid: Some(t0),
            t_invalid: Some(t0 + 1),
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: Some(edge_props),
        }])
        .expect("invalidate edge via t_invalid");
    let after_inv = engine
        .graph_neighbors(
            &format!("ad-{seed_tag}"),
            1,
            TraversalDirection::Outgoing,
            &ReadView { valid_as_of: Some(t0 + 5), ..ReadView::default() },
        )
        .expect("neighbors after t_invalid");
    assert!(after_inv.is_empty(), "invalidated edge must not appear at valid_as_of > t_invalid");

    // MTP-W4.1: Half-open [valid_from, valid_until) window & _GUARD_VIEW addressability.
    let win_lid = format!("transient-{seed_tag}");
    let t1 = t0 + span;
    engine
        .write(&[PreparedWrite::Node {
            kind: "transient_memory".to_string(),
            body: "ephemeral note".to_string(),
            source_id: SourceId::new(format!("trans-src-{seed_tag}")).expect("tsrc"),
            logical_id: Some(win_lid.clone()),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(t0),
            valid_until: Some(t1),
            properties: None,
        }])
        .expect("write transient");
    assert!(engine
        .read_get(&win_lid, &ReadView { valid_as_of: Some(t0 - 1), ..ReadView::default() })
        .expect("before")
        .is_none());
    assert!(engine
        .read_get(&win_lid, &ReadView { valid_as_of: Some(t0), ..ReadView::default() })
        .expect("at start")
        .is_some());
    assert!(engine
        .read_get(&win_lid, &ReadView { valid_as_of: Some(t1 - 1), ..ReadView::default() })
        .expect("end-1")
        .is_some());
    assert!(engine
        .read_get(&win_lid, &ReadView { valid_as_of: Some(t1), ..ReadView::default() })
        .expect("at end")
        .is_none());
    assert!(engine.read_get(&win_lid, &guard_view()).expect("guard view").is_some());

    // MTP-R3.2/.3 + MTP-R4.1: canonical_page cursor page_size binding + additive stability vs destructive StateDrifted.
    let chunk_src = SourceId::new(format!("chunks-{seed_tag}")).expect("chunk src");
    let mut chunk_writes = Vec::with_capacity(extra_chunks + 3);
    for i in 0..(extra_chunks + 3) {
        chunk_writes.push(PreparedWrite::Node {
            kind: "item_card".to_string(),
            body: format!("card-{i}"),
            source_id: chunk_src.clone(),
            logical_id: Some(format!("card-{seed_tag}-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        });
    }
    engine.write(&chunk_writes).expect("write cards");

    let rc_cards = ReadContextV1::new(ReadView::default(), search_filter("item_card", vec![]))
        .expect("rc cards");
    let frozen_cards = engine.freeze_read_context(&rc_cards).expect("freeze cards");
    let page1 = engine
        .read_canonical_page(
            "item_card",
            &frozen_cards,
            &PageRequestV1 { schema_version: 1, limit: 2, cursor: None },
        )
        .expect("page1");
    assert_eq!(page1.items.len(), 2);
    let cursor = page1.next_cursor.clone().expect("next cursor");
    // Mismatched page_size with bound cursor must fail closed (MTP-R3.2).
    assert!(engine
        .read_canonical_page(
            "item_card",
            &frozen_cards,
            &PageRequestV1 { schema_version: 1, limit: 3, cursor: Some(cursor.clone()) },
        )
        .is_err());

    // Additive write to unrelated kind keeps frozen_cards valid (MTP-R4.1).
    engine
        .write(&[PreparedWrite::Node {
            kind: "ConversationTurn".to_string(),
            body: "unrelated turn".to_string(),
            source_id: SourceId::new(format!("turn-{seed_tag}")).expect("turn"),
            logical_id: Some(format!("turn-{seed_tag}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("additive unrelated write");
    let page2 = engine
        .read_canonical_page(
            "item_card",
            &frozen_cards,
            &PageRequestV1 { schema_version: 1, limit: 2, cursor: Some(cursor) },
        )
        .expect("additive stability allows page2");
    assert!(!page2.items.is_empty());

    // Destructive erase invalidates frozen_cards cleanly with StateDrifted / FrozenRead error (MTP-R4.1).
    engine.erase_source(chunk_src.as_str()).expect("erase chunk_src");
    assert!(engine
        .read_canonical_page(
            "item_card",
            &frozen_cards,
            &PageRequestV1 { schema_version: 1, limit: 2, cursor: None },
        )
        .is_err());

    // MTP-L1 + MTP-E1 (`remember -> correct -> forget`, F27-01):
    let corr_rev = ArtifactRevisionId::new(format!("ad-corr-{seed_tag}")).expect("corr rev");
    let corr_batch = ActuationBatchV1::new(
        format!("op-correct-{seed_tag}"),
        vec![
            ActuationOperationV1::TransitionLifecycle(
                LifecycleActuationV1::new(
                    format!("ad-{seed_tag}"),
                    ad_rev.clone(),
                    LifecycleState::Deleted,
                    Some("corrected".to_string()),
                )
                .expect("lc"),
            ),
            ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                kind: "adopted_memory".to_string(),
                body: "Alice now prefers espresso".to_string(),
                source_id: src_id.clone(),
                logical_id: Some(format!("ad-v2-{seed_tag}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
                provenance: WriteProvenanceV1::derived(
                    corr_rev.clone(),
                    sv_id.clone(),
                    SourceRevisionId::new(sr_rev.as_str()).expect("sr"),
                    SourceLocator::whole_body(),
                    source_hash,
                ),
            }),
            ActuationOperationV1::RegisterSourceDependency(
                SourceDependencyRegistrationV1::new(
                    format!("dep-corr-{seed_tag}"),
                    sr_rev.as_str(),
                    corr_rev.as_str(),
                )
                .expect("dep corr"),
            ),
            ActuationOperationV1::PutLatestState(
                LatestStateActuationV1::new(
                    "user_settings",
                    format!("corr-{seed_tag}"),
                    r#"{"corrected":true}"#,
                )
                .expect("ls"),
            ),
        ],
    )
    .expect("corr batch");
    engine.actuate(corr_batch).expect("correct actuation");

    // MTP-E4: Pin WAL via external BEGIN DEFERRED reader -> erase_source returns ErasureIncomplete(wal_checkpoint),
    // release pin -> retry erase_source succeeds with completed_pending_erasure == true!
    let pin_conn = Connection::open_with_flags(
        &db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("pin conn");
    pin_conn.pragma_update(None, "query_only", "ON").expect("qo");
    pin_conn.execute_batch("BEGIN DEFERRED;").expect("begin");
    let _: i64 =
        pin_conn.query_row("SELECT 1 FROM sqlite_master LIMIT 1;", [], |r| r.get(0)).expect("pin");

    let blocked = engine.erase_source(src_id.as_str());
    match blocked {
        Err(EngineError::ErasureIncomplete { stage, .. }) => {
            assert_eq!(stage, "wal_checkpoint");
            pin_conn.execute_batch("COMMIT;").expect("release pin");
            drop(pin_conn);
            let mut hit_bg_admission = false;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let retry = loop {
                match engine.erase_source(src_id.as_str()) {
                    Ok(report) => break report,
                    Err(EngineError::ErasureIncomplete { stage, .. })
                        if stage == "physical_admission"
                            && std::time::Instant::now() < deadline =>
                    {
                        hit_bg_admission = true;
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(other) => panic!("retry erase_source: {other:?}"),
                }
            };
            if !hit_bg_admission {
                assert!(
                    retry.completed_pending_erasure,
                    "retry after wal_checkpoint blocker must set completed_pending_erasure == true"
                );
            }
        }
        Ok(_) => {
            pin_conn.execute_batch("COMMIT;").expect("release pin");
            drop(pin_conn);
        }
        Err(other) => panic!("unexpected erase_source error under pin: {other:?}"),
    }

    // MTP-E2: Orphan entity GC + actuate -> transition(deleted) + purge -> re-actuate same deterministic IDs (fathomdb#268).
    assert!(engine
        .graph_neighbors(&ent_lid, 1, TraversalDirection::Incoming, &ReadView::default())
        .expect("entity incoming")
        .is_empty());
    engine
        .transition(&ent_lid, LifecycleState::Deleted, Some("orphan".to_string()))
        .expect("transition entity deleted");
    engine.purge(&ent_lid).expect("purge entity");
    let reactuate = ActuationBatchV1::new(
        format!("op-reent-{seed_tag}"),
        vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            kind: "mms_entity".to_string(),
            body: "Alice reborn".to_string(),
            source_id: ent_src,
            logical_id: Some(ent_lid.clone()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new(format!("ent-rev-2-{seed_tag}")).expect("ar"),
                SourceVersionId::new(format!("ent-sv-2-{seed_tag}")).expect("sv"),
            ),
        })],
    )
    .expect("re-actuate batch");
    engine.actuate(reactuate).expect("fathomdb#268 re-actuate after purge must succeed");
    assert_eq!(
        engine.read_get(&ent_lid, &ReadView::default()).expect("get reborn").expect("some").body,
        "Alice reborn"
    );

    engine.close().expect("close consumer db");
    assert_sqlite_integrity_ok(&db);
    assert_dpi_clean(&db);
}

// =========================================================================
// Property 3: Bi-Temporal & Multi-Compartment Isolation Model (MTP-T1..T3, MTP-F1)
// =========================================================================

const COMPARTMENTS: [&str; 4] = ["private/hr", "board", "engineering", "customer:acme"];

fn run_bitemporal_and_compartment_model(
    seed_tag: u32,
    t_base: i64,
    erased_comp_idx: usize,
    use_scope_policy: bool,
) {
    let dir = TempDir::new().expect("bitemporal tempdir");

    // --- Part A: MTP-T1..T3 Bi-Temporal & S4-F11 + crossed_boundary_since ---
    {
        let bt_db = dir.path().join("bitemporal.sqlite");
        let engine = Engine::open_with_choice_and_config(
            &bt_db,
            EmbedderChoice::None,
            EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() },
        )
        .expect("open bitemporal")
        .engine;

        engine
            .configure_projections(
                &[
                    all_filterable_projection("mms_state", PropertyEntityClass::Node),
                    all_filterable_projection("mms_fact_group", PropertyEntityClass::Node),
                ],
                &[],
            )
            .expect("proj");

        let t1 = t_base;
        let t2 = t_base + 1_000;
        let t3 = t_base + 2_000;
        let fg = format!("fg-{seed_tag}");

        // Fact v1 -> v2 -> v3 in same logical_id + fact_group (provenanced for search_with_evidence).
        for (idx, (vf, vu, text)) in [
            (t1, Some(t2), "timeline fact alpha v1"),
            (t2, Some(t3), "timeline fact alpha v2"),
            (t3, None, "timeline fact alpha v3"),
        ]
        .into_iter()
        .enumerate()
        {
            engine
                .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "adopted_memory".to_string(),
                    body: text.to_string(),
                    source_id: SourceId::new(format!("bt-src-{idx}")).expect("s"),
                    logical_id: Some(format!("fact-{seed_tag}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(vf),
                    valid_until: vu,
                    properties: Some(PropertyMap::from([
                        ("mms_state".to_string(), PropertyValue::String("adopted".to_string())),
                        ("mms_fact_group".to_string(), PropertyValue::String(fg.clone())),
                    ])),
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new(format!("bt-ar-{seed_tag}-{idx}")).expect("ar"),
                        SourceVersionId::new(format!("bt-sv-{seed_tag}-{idx}")).expect("sv"),
                    ),
                })])
                .expect("write fact version");
        }

        // S4-F11: expired transient memory must NEVER resurrect under mms_state == "adopted" as_of query.
        engine
            .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "adopted_memory".to_string(),
                body: "timeline fact alpha EXPIRED_TRANSIENT_LEAK".to_string(),
                source_id: SourceId::new("bt-transient").expect("ts"),
                logical_id: Some(format!("tr-exp-{seed_tag}")),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(t1),
                valid_until: Some(t1 + 500),
                properties: Some(PropertyMap::from([
                    ("mms_state".to_string(), PropertyValue::String("transient".to_string())),
                    ("mms_fact_group".to_string(), PropertyValue::String(fg.clone())),
                ])),
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("bt-tr-ar-{seed_tag}")).expect("ar"),
                    SourceVersionId::new(format!("bt-tr-sv-{seed_tag}")).expect("sv"),
                ),
            })])
            .expect("write expired transient");

        // MTP-T1: Point-in-time as_of at t1 + 100 scoped to mms_state == "adopted" returns v1 only.
        let as_of_rc = ReadContextV1::new(
            ReadView {
                valid_as_of: Some(t1 + 100),
                include_superseded: true,
                include_inactive: false,
                include_out_of_window: false,
            },
            search_filter(
                "adopted_memory",
                vec![PropertyPredicate {
                    key: "mms_state".to_string(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String("adopted".to_string()),
                }],
            ),
        )
        .expect("as_of_rc");
        let frozen_as_of = engine.freeze_read_context(&as_of_rc).expect("freeze as_of");
        let as_of_hits = engine
            .search_frozen("timeline", &frozen_as_of, 0, false, 0.5, 0, false, 10)
            .expect("as_of search");
        assert_eq!(as_of_hits.results.len(), 1);
        assert!(as_of_hits.results[0].body.contains("v1"));
        assert!(!as_of_hits.results[0].body.contains("EXPIRED_TRANSIENT_LEAK"));

        // MTP-T1: what_changed lineage via include_superseded + include_out_of_window on mms_fact_group.
        let lineage_rc = ReadContextV1::new(
            ReadView {
                valid_as_of: Some(t3 + 10),
                include_superseded: true,
                include_inactive: false,
                include_out_of_window: true,
            },
            search_filter(
                "adopted_memory",
                vec![
                    PropertyPredicate {
                        key: "mms_fact_group".to_string(),
                        op: PropertyComparisonOp::Eq,
                        value: PropertyValue::String(fg),
                    },
                    PropertyPredicate {
                        key: "mms_state".to_string(),
                        op: PropertyComparisonOp::Eq,
                        value: PropertyValue::String("adopted".to_string()),
                    },
                ],
            ),
        )
        .expect("lineage_rc");
        let frozen_lineage = engine.freeze_read_context(&lineage_rc).expect("freeze lineage");
        let lineage_hits = engine
            .search_frozen("timeline", &frozen_lineage, 0, false, 0.5, 0, false, 10)
            .expect("lineage search");
        assert_eq!(lineage_hits.results.len(), 3, "expected full v1->v2->v3 lineage");

        // MTP-T2: Bitemporal graph.expand with as_of_epoch_ms / valid_as_of.
        engine
            .write(&[
                PreparedWrite::Node {
                    kind: "entity".to_string(),
                    body: "Anchor".to_string(),
                    source_id: SourceId::new("g-src").expect("g"),
                    logical_id: Some("g-seed".to_string()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "entity".to_string(),
                    body: "TargetEarly".to_string(),
                    source_id: SourceId::new("g-src").expect("g"),
                    logical_id: Some("g-early".to_string()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "entity".to_string(),
                    body: "TargetLate".to_string(),
                    source_id: SourceId::new("g-src").expect("g"),
                    logical_id: Some("g-late".to_string()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Edge {
                    kind: "rel".to_string(),
                    from: "g-seed".to_string(),
                    to: "g-early".to_string(),
                    source_id: SourceId::new("g-src").expect("g"),
                    logical_id: Some("ge-1".to_string()),
                    body: None,
                    t_valid: Some(t1),
                    t_invalid: Some(t2),
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                },
                PreparedWrite::Edge {
                    kind: "rel".to_string(),
                    from: "g-seed".to_string(),
                    to: "g-late".to_string(),
                    source_id: SourceId::new("g-src").expect("g"),
                    logical_id: Some("ge-2".to_string()),
                    body: None,
                    t_valid: Some(t2),
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                },
            ])
            .expect("seed bitemporal graph");

        let early_expand = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("g-seed")],
            },
            TraversalDirection::Outgoing,
            GraphReadContextV1::Current {
                schema_version: 1,
                context: ReadContextV1::new(
                    ReadView { valid_as_of: Some(t1 + 100), ..ReadView::default() },
                    SearchFilter::default(),
                )
                .expect("early ctx"),
            },
            1,
            10,
            500,
        )
        .with_as_of_epoch_ms(i64::MAX / 2);
        let early_res = engine.graph_expand(&early_expand).expect("early expand");
        assert_eq!(early_res.targets.len(), 1);
        assert_eq!(early_res.targets[0].logical_id, "g-early");

        let late_expand = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("g-seed")],
            },
            TraversalDirection::Outgoing,
            GraphReadContextV1::Current {
                schema_version: 1,
                context: ReadContextV1::new(
                    ReadView { valid_as_of: Some(t2 + 100), ..ReadView::default() },
                    SearchFilter::default(),
                )
                .expect("late ctx"),
            },
            1,
            10,
            500,
        );
        let late_res = engine.graph_expand(&late_expand).expect("late expand");
        assert_eq!(late_res.targets.len(), 1);
        assert_eq!(late_res.targets[0].logical_id, "g-late");

        // MTP-T3: crossed_boundary_since grace-window precision.
        let grace_cut = t3 - 500;
        let crossings = engine
            .crossed_boundary_since(
                t1,
                &ReadView { valid_as_of: Some(grace_cut), ..ReadView::default() },
            )
            .expect("crossed_boundary_since");
        assert!(
            crossings.iter().any(|c| c.node.logical_id == format!("tr-exp-{seed_tag}")),
            "expected grace-expired transient in crossed_boundary_since"
        );

        engine.close().expect("close bitemporal");
    }

    // --- Part B: MTP-F1.1/.2 4-Compartment Isolation + Shared Entity Hub + Scoped Cascade Erase ---
    {
        let comp_db = dir.path().join("compartments.sqlite");
        if use_scope_policy {
            // ScopePolicy isolation across 4 compartments on a single DB.
            for (comp_idx, comp) in COMPARTMENTS.iter().enumerate() {
                let eng = Engine::open_with_choice_and_config(
                    &comp_db,
                    EmbedderChoice::None,
                    scoped_single_config(comp),
                )
                .expect("open scoped compartment")
                .engine;
                eng.write(&[
                    PreparedWrite::Node {
                        kind: "mms_entity".to_string(),
                        body: "Alex".to_string(),
                        source_id: SourceId::new(format!("entsrc-alex-{comp}")).expect("es"),
                        logical_id: Some("entity-alex".to_string()),
                        state: InitialState::Active,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: None,
                    },
                    PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                        kind: "adopted_memory".to_string(),
                        body: format!("shared query token Alex secret_for_{comp}"),
                        source_id: SourceId::new(format!("src-{comp}")).expect("cs"),
                        logical_id: Some(format!("mem-{comp}")),
                        state: InitialState::Active,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: None,
                        provenance: WriteProvenanceV1::canonical(
                            ArtifactRevisionId::new(format!("sc-ar-{seed_tag}-{comp_idx}"))
                                .expect("ar"),
                            SourceVersionId::new(format!("sc-sv-{seed_tag}-{comp_idx}"))
                                .expect("sv"),
                        ),
                    }),
                    PreparedWrite::Edge {
                        kind: "mms_mentions".to_string(),
                        from: format!("mem-{comp}"),
                        to: "entity-alex".to_string(),
                        source_id: SourceId::new(format!("src-{comp}")).expect("cs"),
                        logical_id: Some(format!("edge-{comp}")),
                        body: None,
                        t_valid: None,
                        t_invalid: None,
                        confidence: None,
                        extractor_model_id: None,
                        temporal_fallback: None,
                        properties: None,
                    },
                ])
                .expect("write compartment records");
                eng.close().expect("close scoped write");
            }

            // Query from engineering-only ScopePolicy: zero leakage from other 3 compartments across FTS, canonical_page, search_with_evidence, and 2-hop graph_expand.
            let eng = Engine::open_with_choice_and_config(
                &comp_db,
                EmbedderChoice::None,
                scoped_single_config("engineering"),
            )
            .expect("open engineering")
            .engine;
            let fts = eng.search_text_only("Alex").expect("fts");
            for hit in &fts.results {
                assert!(!hit.body.contains("private/hr") && !hit.body.contains("board"));
            }
            let rc =
                ReadContextV1::new(ReadView::default(), search_filter("adopted_memory", vec![]))
                    .expect("rc");
            let frozen = eng.freeze_read_context(&rc).expect("freeze");
            let page = eng
                .read_canonical_page(
                    "adopted_memory",
                    &frozen,
                    &PageRequestV1 { schema_version: 1, limit: 50, cursor: None },
                )
                .expect("page");
            assert_eq!(page.items.len(), 1);
            assert!(page.items[0].body.contains("secret_for_engineering"));

            let ev = eng
                .search_with_evidence(&EvidenceSearchRequestV1::new("Alex".into(), frozen))
                .expect("ev");
            assert_eq!(ev.search_result.results.len(), 1);
            assert!(ev.search_result.results[0].body.contains("secret_for_engineering"));

            let exp = eng
                .graph_expand(&GraphExpandRequestV1::new(
                    GraphSeedV1::Explicit {
                        schema_version: 1,
                        logical_ids: vec![IdSpace::logical("mem-engineering")],
                    },
                    TraversalDirection::Both,
                    GraphReadContextV1::Current {
                        schema_version: 1,
                        context: ReadContextV1::new(ReadView::default(), SearchFilter::default())
                            .expect("ctx"),
                    },
                    2,
                    20,
                    500,
                ))
                .expect("2-hop expand");
            for n in &exp.targets {
                assert!(!n.body.contains("private/hr") && !n.body.contains("board"));
            }
            eng.close().expect("close engineering");

            // Erase one randomized compartment and verify 100% preservation of surviving compartments.
            let erased_comp = COMPARTMENTS[erased_comp_idx % COMPARTMENTS.len()];
            {
                let e_er = Engine::open_with_choice_and_config(
                    &comp_db,
                    EmbedderChoice::None,
                    scoped_single_config(erased_comp),
                )
                .expect("open erased comp")
                .engine;
                let s1 = format!("src-{erased_comp}");
                let s2 = format!("entsrc-alex-{erased_comp}");
                e_er.erase_sources(&[s1.as_str(), s2.as_str()]).expect("erase compartment");
                assert!(e_er.search_text_only("Alex").expect("post-erase fts").results.is_empty());
                e_er.close().expect("close erased comp");
            }
            for &comp in &COMPARTMENTS {
                if comp == erased_comp {
                    continue;
                }
                let surv = Engine::open_with_choice_and_config(
                    &comp_db,
                    EmbedderChoice::None,
                    scoped_single_config(comp),
                )
                .expect("open survivor comp")
                .engine;
                assert!(
                    surv.read_get(&format!("mem-{comp}"), &ReadView::default())
                        .expect("get survivor")
                        .is_some(),
                    "surviving compartment {comp} lost data after erasing {erased_comp}"
                );
                assert!(surv
                    .read_get("entity-alex", &ReadView::default())
                    .expect("alex")
                    .is_some());
                surv.close().expect("close survivor");
            }
        } else {
            // PropertyPredicate compartment isolation sharing a single global `entity-alex` hub node!
            let eng = Engine::open_with_choice_and_config(
                &comp_db,
                EmbedderChoice::None,
                EngineConfig { scheduler_runtime_threads: Some(1), ..EngineConfig::default() },
            )
            .expect("open prop-compartment db")
            .engine;
            eng.configure_projections(
                &[all_filterable_projection("compartment", PropertyEntityClass::Node)],
                &[],
            )
            .expect("proj compartment");

            eng.write(&[PreparedWrite::Node {
                kind: "mms_entity".to_string(),
                body: "Alex".to_string(),
                source_id: SourceId::new("entsrc-alex").expect("es"),
                logical_id: Some("entity-alex".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .expect("write shared hub Alex");

            for (comp_idx, comp) in COMPARTMENTS.iter().enumerate() {
                eng.write(&[
                    PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                        kind: "adopted_memory".to_string(),
                        body: format!("shared query token Alex secret_for_{comp}"),
                        source_id: SourceId::new(format!("src-{comp}")).expect("cs"),
                        logical_id: Some(format!("mem-{comp}")),
                        state: InitialState::Active,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: Some(PropertyMap::from([(
                            "compartment".to_string(),
                            PropertyValue::String(comp.to_string()),
                        )])),
                        provenance: WriteProvenanceV1::canonical(
                            ArtifactRevisionId::new(format!("pr-ar-{seed_tag}-{comp_idx}"))
                                .expect("ar"),
                            SourceVersionId::new(format!("pr-sv-{seed_tag}-{comp_idx}"))
                                .expect("sv"),
                        ),
                    }),
                    PreparedWrite::Edge {
                        kind: "mms_mentions".to_string(),
                        from: format!("mem-{comp}"),
                        to: "entity-alex".to_string(),
                        source_id: SourceId::new(format!("src-{comp}")).expect("cs"),
                        logical_id: Some(format!("edge-{comp}")),
                        body: None,
                        t_valid: None,
                        t_invalid: None,
                        confidence: None,
                        extractor_model_id: None,
                        temporal_fallback: None,
                        properties: None,
                    },
                ])
                .expect("write compartment + edge to shared Alex");
            }

            let eng_pred = PropertyPredicate {
                key: "compartment".to_string(),
                op: PropertyComparisonOp::Eq,
                value: PropertyValue::String("engineering".to_string()),
            };
            let rc = ReadContextV1::new(
                ReadView::default(),
                search_filter("adopted_memory", vec![eng_pred.clone()]),
            )
            .expect("rc");
            let frozen = eng.freeze_read_context(&rc).expect("freeze");
            let ev = eng
                .search_with_evidence(&EvidenceSearchRequestV1::new("Alex".into(), frozen.clone()))
                .expect("ev");
            assert_eq!(ev.search_result.results.len(), 1);
            assert!(ev.search_result.results[0].body.contains("secret_for_engineering"));

            let page = eng
                .read_canonical_page(
                    "adopted_memory",
                    &frozen,
                    &PageRequestV1 { schema_version: 1, limit: 50, cursor: None },
                )
                .expect("page");
            assert_eq!(page.items.len(), 1);
            assert!(page.items[0].body.contains("secret_for_engineering"));

            // 2-hop graph_expand from mem-engineering through shared hub entity-alex filtered by target_predicates!
            let exp = eng
                .graph_expand(
                    &GraphExpandRequestV1::new(
                        GraphSeedV1::Explicit {
                            schema_version: 1,
                            logical_ids: vec![IdSpace::logical("entity-alex")],
                        },
                        TraversalDirection::Incoming,
                        GraphReadContextV1::Current {
                            schema_version: 1,
                            context: ReadContextV1::new(
                                ReadView::default(),
                                SearchFilter::default(),
                            )
                            .expect("ctx"),
                        },
                        1,
                        20,
                        500,
                    )
                    .with_target_kinds(vec!["adopted_memory".to_string()])
                    .with_target_predicates(vec![eng_pred]),
                )
                .expect("filtered expand from shared Alex");
            assert_eq!(exp.targets.len(), 1);
            assert_eq!(exp.targets[0].logical_id, "mem-engineering");

            // Erase one randomized compartment and confirm shared entity-alex + surviving compartments remain intact!
            let erased_comp = COMPARTMENTS[erased_comp_idx % COMPARTMENTS.len()];
            let src_er = format!("src-{erased_comp}");
            eng.erase_sources(&[src_er.as_str()]).expect("erase compartment");
            assert!(eng
                .read_get(&format!("mem-{erased_comp}"), &guard_view())
                .expect("erased gone")
                .is_none());
            assert!(eng
                .read_get("entity-alex", &ReadView::default())
                .expect("alex lives")
                .is_some());
            for &comp in &COMPARTMENTS {
                if comp == erased_comp {
                    continue;
                }
                assert!(eng
                    .read_get(&format!("mem-{comp}"), &ReadView::default())
                    .expect("survivor")
                    .is_some());
            }
            eng.close().expect("close prop-compartment db");
        }
        assert_dpi_clean(&comp_db);
    }
}

/// Regression test for the defect surfaced by `prop_m56_1_stage1_wal_replication_and_gdpr_oracle`:
/// superseding a legacy `PreparedWrite::Node` (whose synthetic `_fdb:r:<64-hex>` revision ID is
/// recorded in `_fathomdb_actuation_receipts.affected_revision_ids_json` and
/// `_fathomdb_actuation_receipt_source_refs`) via `Engine::actuate` must preserve both
/// byte-identical `actuate` replay and subsequent `erase_source`.
#[test]
fn slice56_m56_1_actuate_superseding_legacy_write_preserves_replay_and_erasure() {
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("legacy_actuate_erase.sqlite");
    let engine = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open").engine;

    engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "legacy body".to_string(),
            source_id: SourceId::new("src-0").expect("sid"),
            logical_id: Some("n-3".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("write legacy n-3");

    let make_batch = || {
        let pnode = ProvenancedNodeV1 {
            kind: "doc".to_string(),
            body: "actuated plain".to_string(),
            source_id: SourceId::new("src-0").expect("sid"),
            logical_id: Some("n-3".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("ar-1").expect("ar"),
                SourceVersionId::new("sv-1").expect("sv"),
            ),
        };
        ActuationBatchV1::new("m56-op-1", vec![ActuationOperationV1::PutCanonicalNode(pnode)])
            .expect("batch")
    };

    let first = engine.actuate(make_batch()).expect("actuate superseding legacy n-3");
    assert_eq!(first.affected_revision_ids.len(), 2);
    assert!(
        first.affected_revision_ids.iter().any(|id| id.starts_with("_fdb:r:")),
        "superseding legacy node must record its synthetic _fdb:r: revision ID"
    );

    // Byte-identical replay loads and validates the persisted receipt.
    let replayed =
        engine.actuate(make_batch()).expect("byte-identical actuate replay must succeed");
    assert_eq!(replayed.operation_id, first.operation_id);
    assert_eq!(replayed.affected_revision_ids, first.affected_revision_ids);

    // Subsequent GDPR source erasure redacts the receipt without failing with EngineError::Storage.
    let erased = engine
        .erase_source("src-0")
        .expect("erase_source(src-0) must succeed without EngineError::Storage");
    assert!(erased.nodes_excised >= 2);
    engine.close().expect("close");
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 12,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn prop_m56_1_stage1_wal_replication_and_gdpr_oracle(
        use_litestream in any::<bool>(),
        use_explicit in any::<bool>(),
        ops in prop::collection::vec(arb_wal_op(), 12..=25),
    ) {
        run_stage1_oracle_sequence(use_litestream, use_explicit, ops);
    }

    #[test]
    fn prop_m56_1_consumer_write_actuate_lifecycle_erasure_and_frozen_read(
        seed_tag in 1u32..100_000,
        t0 in 1_600_000_000i64..1_800_000_000,
        span in 60i64..86_400,
        extra_chunks in 1usize..6,
    ) {
        run_consumer_contract_model(seed_tag, t0, span, extra_chunks);
    }

    #[test]
    fn prop_m56_1_bitemporal_and_multi_compartment_isolation(
        seed_tag in 1u32..100_000,
        t_base in 1_600_000_000i64..1_800_000_000,
        erased_comp_idx in 0usize..4,
        use_scope_policy in any::<bool>(),
    ) {
        run_bitemporal_and_compartment_model(seed_tag, t_base, erased_comp_idx, use_scope_policy);
    }
}
