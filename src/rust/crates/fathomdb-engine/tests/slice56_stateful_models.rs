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

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    export_logical_archive_v2, import_logical_archive_v2, inspect_data_plane_integrity,
    verify_export_file, ActivateStagedSourceV1, ActuationBatchV1, ActuationErrorReason,
    ActuationOperationV1, ActuationOutcomeV1, ActuationRefusalReasonV1, ArtifactRevisionId,
    CanonicalHash, CleanupResult, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1,
    EmbedderChoice, Engine, EngineConfig, EngineError, ErasureBlocker, ErasurePhase,
    EvidenceResolveManyRequestV1, EvidenceSearchRequestV1, GraphExpandRequestV1,
    GraphExpansionErrorReasonV1, GraphReadContextV1, GraphSeedV1, IdSpace, InitialState,
    LatestStateActuationV1, LifecycleActuationV1, LifecycleState, LogicalExportV2Options,
    LogicalImportV2Options, PageRequestV1, PhysicalErasurePolicy, PhysicalErasureSelector,
    PreparedWrite, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyComparisonOp,
    PropertyEntityClass, PropertyMap, PropertyPredicate, PropertyValue, ProvenancedEdgeV1,
    ProvenancedNodeV1, QueueResult, ReadContextV1, ReadView, ScopePolicy, SearchFilter,
    SoftFallbackBranch, SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, TestEmbedderChoice, TraversalDirection, VectorRetentionMode,
    WalReplicationMode, WriteProvenanceV1, DEFAULT_WAL_WARNING_THRESHOLD_BYTES,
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

fn run_consumer_contract_model(
    seed_tag: u32,
    t0: i64,
    span: i64,
    extra_chunks: usize,
    interleave_additive: bool,
    run_refresh_before_correct: bool,
    do_extra_replay: bool,
) {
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
                PropertyPredicate::Compare {
                    key: "mms_state".to_string(),
                    op: PropertyComparisonOp::Ne,
                    value: PropertyValue::String("transient".to_string()),
                },
                PropertyPredicate::Compare {
                    key: "mms_sender".to_string(),
                    op: PropertyComparisonOp::Eq,
                    value: PropertyValue::String(sentinel_sender.clone()),
                },
                PropertyPredicate::Compare {
                    key: "mms_when".to_string(),
                    op: PropertyComparisonOp::Gte,
                    value: PropertyValue::Int(t0),
                },
                PropertyPredicate::Compare {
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
            None,
            None,
        )
        .expect("neighbors before t_invalid")
        .nodes;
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
            None,
            None,
        )
        .expect("neighbors after t_invalid")
        .nodes;
    assert!(after_inv.is_empty(), "invalidated edge must not appear at valid_as_of > t_invalid");

    // MTP-L1: Real `invalidate` actuation batch prepending `PutDerivedEdge(..., t_invalid: Some(...))`
    // before `TransitionLifecycle(adopted_memory, Deleted, Some("invalidated"))` in one atomic batch,
    // plus negative checks for stale `expected_current_revision_id` (`LifecycleRefused`) and
    // deleting an edge's own endpoint in-batch (`ReferenceUnavailable`).
    {
        let inv_src = SourceId::new(format!("inv-src-{seed_tag}")).expect("inv src");
        let inv_ent_a_src = SourceId::new(format!("inv-ent-a-src-{seed_tag}")).expect("inv ent a");
        let inv_ent_b_src = SourceId::new(format!("inv-ent-b-src-{seed_tag}")).expect("inv ent b");
        let inv_sv = SourceVersionId::new(format!("inv-sv-{seed_tag}")).expect("inv sv");
        let inv_ent_a_sv =
            SourceVersionId::new(format!("inv-ent-a-sv-{seed_tag}")).expect("inv ent a sv");
        let inv_ent_b_sv =
            SourceVersionId::new(format!("inv-ent-b-sv-{seed_tag}")).expect("inv ent b sv");
        let inv_sr_rev = ArtifactRevisionId::new(format!("inv-sr-rev-{seed_tag}")).expect("inv sr");
        let inv_mem_lid = format!("inv-mem-{seed_tag}");
        let inv_mem_rev =
            ArtifactRevisionId::new(format!("inv-mem-rev-{seed_tag}")).expect("inv mem rev");
        let inv_ent_a_lid = format!("inv-ent-a-{seed_tag}");
        let inv_ent_a_rev =
            ArtifactRevisionId::new(format!("inv-ent-a-rev-{seed_tag}")).expect("inv ent a rev");
        let inv_ent_b_lid = format!("inv-ent-b-{seed_tag}");
        let inv_ent_b_rev =
            ArtifactRevisionId::new(format!("inv-ent-b-rev-{seed_tag}")).expect("inv ent b rev");
        let inv_edge_lid = format!("inv-edge-{seed_tag}");
        let inv_edge_rev =
            ArtifactRevisionId::new(format!("inv-edge-rev-{seed_tag}")).expect("inv edge rev");
        let inv_edge_closed_rev =
            ArtifactRevisionId::new(format!("inv-edge-closed-{seed_tag}")).expect("closed rev");
        let inv_sr_body = format!("invalidate source body {seed_tag}");
        let inv_sr_hash =
            CanonicalHash::sha256(sha256_hex(inv_sr_body.as_bytes())).expect("inv hash");

        let seed_inv = ActuationBatchV1::new(
            format!("op-inv-seed-{seed_tag}"),
            vec![
                ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "memory_source".to_string(),
                    body: inv_sr_body.clone(),
                    source_id: inv_src.clone(),
                    logical_id: Some(format!("inv-sr-{seed_tag}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(inv_sr_rev.clone(), inv_sv.clone()),
                }),
                ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "mms_entity".to_string(),
                    body: "EntityAlpha".to_string(),
                    source_id: inv_ent_a_src,
                    logical_id: Some(inv_ent_a_lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(inv_ent_a_rev, inv_ent_a_sv),
                }),
                ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                    kind: "mms_entity".to_string(),
                    body: "EntityBeta".to_string(),
                    source_id: inv_ent_b_src,
                    logical_id: Some(inv_ent_b_lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(inv_ent_b_rev.clone(), inv_ent_b_sv),
                }),
                ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                    kind: "adopted_memory".to_string(),
                    body: "EntityAlpha collaborates with EntityBeta".to_string(),
                    source_id: inv_src.clone(),
                    logical_id: Some(inv_mem_lid.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        inv_mem_rev.clone(),
                        inv_sv.clone(),
                        SourceRevisionId::new(inv_sr_rev.as_str()).expect("srev"),
                        SourceLocator::whole_body(),
                        inv_sr_hash.clone(),
                    ),
                }),
                ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                    kind: "mms_relates".to_string(),
                    from: inv_ent_a_lid.clone(),
                    to: inv_ent_b_lid.clone(),
                    source_id: inv_src.clone(),
                    logical_id: Some(inv_edge_lid.clone()),
                    body: None,
                    t_valid: Some(t0),
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        inv_edge_rev,
                        inv_sv.clone(),
                        SourceRevisionId::new(inv_sr_rev.as_str()).expect("srev"),
                        SourceLocator::whole_body(),
                        inv_sr_hash.clone(),
                    ),
                }),
            ],
        )
        .expect("seed inv batch");
        let r_seed = engine.actuate(seed_inv).expect("seed inv actuate");
        assert_eq!(r_seed.outcome, ActuationOutcomeV1::Committed, "seed inv refused: {r_seed:?}");
        assert_eq!(
            engine
                .graph_neighbors(
                    &inv_ent_a_lid,
                    1,
                    TraversalDirection::Outgoing,
                    &ReadView { valid_as_of: Some(t0 + 5), ..ReadView::default() },
                    None,
                    None,
                )
                .expect("inv neighbors before")
                .nodes
                .len(),
            1
        );

        let inv_batch = ActuationBatchV1::new(
            format!("op-invalidate-{seed_tag}"),
            vec![
                ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                    kind: "mms_relates".to_string(),
                    from: inv_ent_a_lid.clone(),
                    to: inv_ent_b_lid.clone(),
                    source_id: inv_src.clone(),
                    logical_id: Some(inv_edge_lid.clone()),
                    body: None,
                    t_valid: Some(t0),
                    t_invalid: Some(t0 + 1),
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        inv_edge_closed_rev,
                        inv_sv.clone(),
                        SourceRevisionId::new(inv_sr_rev.as_str()).expect("srev"),
                        SourceLocator::whole_body(),
                        inv_sr_hash.clone(),
                    ),
                }),
                ActuationOperationV1::TransitionLifecycle(
                    LifecycleActuationV1::new(
                        inv_mem_lid.clone(),
                        inv_mem_rev.clone(),
                        LifecycleState::Deleted,
                        Some("invalidated".to_string()),
                    )
                    .expect("lc inv"),
                ),
            ],
        )
        .expect("inv batch");
        let r_inv = engine.actuate(inv_batch.clone()).expect("invalidate actuation");
        assert_eq!(r_inv.outcome, ActuationOutcomeV1::Committed, "inv batch refused: {r_inv:?}");
        if do_extra_replay {
            let r_inv_replay = engine.actuate(inv_batch).expect("invalidate replay");
            assert_eq!(r_inv_replay, r_inv);
        }

        // Subsequent graph_neighbors, graph_expand, and read_get skip the closed edge and deleted memory.
        assert!(engine
            .read_get(&inv_mem_lid, &ReadView::default())
            .expect("deleted mem read_get")
            .is_none());
        assert!(engine
            .graph_neighbors(
                &inv_ent_a_lid,
                1,
                TraversalDirection::Outgoing,
                &ReadView { valid_as_of: Some(t0 + 5), ..ReadView::default() },
                None,
                None,
            )
            .expect("inv neighbors after")
            .nodes
            .is_empty());
        let inv_expand = engine
            .graph_expand(&GraphExpandRequestV1::new(
                GraphSeedV1::Explicit {
                    schema_version: 1,
                    logical_ids: vec![IdSpace::logical(inv_ent_a_lid.clone())],
                },
                TraversalDirection::Outgoing,
                GraphReadContextV1::Current {
                    schema_version: 1,
                    context: ReadContextV1::new(
                        ReadView { valid_as_of: Some(t0 + 5), ..ReadView::default() },
                        SearchFilter::default(),
                    )
                    .expect("inv expand ctx"),
                },
                1,
                10,
                500,
            ))
            .expect("inv graph_expand after");
        assert!(
            inv_expand.targets.is_empty(),
            "graph_expand must skip closed semantic edge after invalidate"
        );

        // Negative guard A: re-transitioning with stale expected_current_revision_id refuses with LifecycleRefused.
        let stale_lc = ActuationBatchV1::new(
            format!("op-stale-lc-{seed_tag}"),
            vec![ActuationOperationV1::TransitionLifecycle(
                LifecycleActuationV1::new(
                    inv_mem_lid,
                    inv_mem_rev,
                    LifecycleState::Deleted,
                    Some("duplicate".to_string()),
                )
                .expect("stale lc"),
            )],
        )
        .expect("stale lc batch");
        let stale_receipt = engine.actuate(stale_lc).expect("stale transition receipt");
        assert_eq!(stale_receipt.outcome, ActuationOutcomeV1::Refused);
        assert!(
            stale_receipt.reason_codes.contains(&ActuationRefusalReasonV1::LifecycleRefused),
            "expected LifecycleRefused on stale expected_current_revision_id, got {stale_receipt:?}"
        );

        // Negative guard B: deleting an edge's own endpoint in the same actuation batch refuses with ReferenceUnavailable.
        let bad_ep_batch = ActuationBatchV1::new(
            format!("op-bad-ep-inv-{seed_tag}"),
            vec![
                ActuationOperationV1::PutDerivedEdge(ProvenancedEdgeV1 {
                    kind: "mms_relates".to_string(),
                    from: inv_ent_a_lid,
                    to: inv_ent_b_lid.clone(),
                    source_id: inv_src,
                    logical_id: Some(inv_edge_lid),
                    body: None,
                    t_valid: Some(t0),
                    t_invalid: Some(t0 + 2),
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new(format!("inv-edge-bad-{seed_tag}")).expect("bad"),
                        inv_sv,
                        SourceRevisionId::new(inv_sr_rev.as_str()).expect("srev"),
                        SourceLocator::whole_body(),
                        inv_sr_hash,
                    ),
                }),
                ActuationOperationV1::TransitionLifecycle(
                    LifecycleActuationV1::new(
                        inv_ent_b_lid,
                        inv_ent_b_rev,
                        LifecycleState::Deleted,
                        Some("dangling endpoint".to_string()),
                    )
                    .expect("bad ep lc"),
                ),
            ],
        )
        .expect("bad ep batch");
        let bad_ep_receipt = engine.actuate(bad_ep_batch).expect("bad ep receipt");
        assert_eq!(bad_ep_receipt.outcome, ActuationOutcomeV1::Refused);
        assert!(
            bad_ep_receipt.reason_codes.contains(&ActuationRefusalReasonV1::ReferenceUnavailable),
            "expected ReferenceUnavailable when deleting edge endpoint in-batch: {bad_ep_receipt:?}"
        );
    }

    // Helper closure for MTP-L2 `refresh_source` chunk retirement (runs before or after `correct` per schedule).
    let run_refresh_source_step = |eng: &Engine| {
        let refresh_src = SourceId::new(format!("refresh-src-{seed_tag}")).expect("ref src");
        let sr_ref_lid = format!("sr-refresh-{seed_tag}");
        let n_chunks = extra_chunks.clamp(2, 4);

        let mut v1_body = String::new();
        let mut v1_spans: Vec<(u64, u64, String)> = Vec::new();
        for i in 0..n_chunks {
            if i > 0 {
                v1_body.push_str(" | ");
            }
            let start = v1_body.len() as u64;
            let seg = format!("OLDCHUNKTOKEN{seed_tag}X{i} legacy segment");
            v1_body.push_str(&seg);
            let end = v1_body.len() as u64;
            v1_spans.push((start, end, seg));
        }
        let v1_hash = CanonicalHash::sha256(sha256_hex(v1_body.as_bytes())).expect("v1 hash");
        let sr_v1_rev = ArtifactRevisionId::new(format!("sr-ref-v1-{seed_tag}")).expect("v1 rev");
        let sv_v1 = SourceVersionId::new(format!("sv-ref-v1-{seed_tag}")).expect("sv v1");
        let mut v1_ops = vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            kind: "memory_source".to_string(),
            body: v1_body,
            source_id: refresh_src.clone(),
            logical_id: Some(sr_ref_lid.clone()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(sr_v1_rev.clone(), sv_v1.clone()),
        })];
        for (i, (start, end, seg)) in v1_spans.iter().enumerate() {
            let k_rev =
                ArtifactRevisionId::new(format!("k-v1-rev-{seed_tag}-{i}")).expect("k v1 rev");
            v1_ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                kind: "memory_chunk".to_string(),
                body: seg.clone(),
                source_id: refresh_src.clone(),
                logical_id: Some(format!("k-v1-{seed_tag}-{i}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    k_rev.clone(),
                    sv_v1.clone(),
                    SourceRevisionId::new(sr_v1_rev.as_str()).expect("srev"),
                    SourceLocator::utf8_bytes(*start, *end),
                    v1_hash.clone(),
                ),
            }));
            v1_ops.push(ActuationOperationV1::RegisterSourceDependency(
                SourceDependencyRegistrationV1::new(
                    format!("dep-ref-v1-{seed_tag}-{i}"),
                    sr_v1_rev.as_str(),
                    k_rev.as_str(),
                )
                .expect("dep v1"),
            ));
        }
        let r_v1 = eng
            .actuate(ActuationBatchV1::new(format!("op-ref-v1-{seed_tag}"), v1_ops).expect("v1"))
            .expect("refresh v1 actuate");
        assert_eq!(r_v1.outcome, ActuationOutcomeV1::Committed);

        let rc_chunks =
            ReadContextV1::new(ReadView::default(), search_filter("memory_chunk", vec![]))
                .expect("rc chunks");
        let f_v1 = eng.freeze_read_context(&rc_chunks).expect("freeze v1 chunks");
        let old_before = eng
            .search_with_evidence(&EvidenceSearchRequestV1::new(
                format!("OLDCHUNKTOKEN{seed_tag}X0"),
                f_v1,
            ))
            .expect("search old before refresh");
        assert_eq!(old_before.evidence.len(), 1);

        // Supersede sr-refresh-* with v2 canonical revision + replacement k-v2-* chunks.
        let mut v2_body = String::new();
        let mut v2_spans: Vec<(u64, u64, String)> = Vec::new();
        for i in 0..n_chunks {
            if i > 0 {
                v2_body.push_str(" | ");
            }
            let start = v2_body.len() as u64;
            let seg = format!("NEWCHUNKTOKEN{seed_tag}X{i} refreshed segment");
            v2_body.push_str(&seg);
            let end = v2_body.len() as u64;
            v2_spans.push((start, end, seg));
        }
        let v2_hash = CanonicalHash::sha256(sha256_hex(v2_body.as_bytes())).expect("v2 hash");
        let sr_v2_rev = ArtifactRevisionId::new(format!("sr-ref-v2-{seed_tag}")).expect("v2 rev");
        let sv_v2 = SourceVersionId::new(format!("sv-ref-v2-{seed_tag}")).expect("sv v2");
        let mut v2_ops = vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            kind: "memory_source".to_string(),
            body: v2_body.clone(),
            source_id: refresh_src.clone(),
            logical_id: Some(sr_ref_lid),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(sr_v2_rev.clone(), sv_v2.clone()),
        })];
        for (i, (start, end, seg)) in v2_spans.iter().enumerate() {
            let k_rev =
                ArtifactRevisionId::new(format!("k-v2-rev-{seed_tag}-{i}")).expect("k v2 rev");
            v2_ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                kind: "memory_chunk".to_string(),
                body: seg.clone(),
                source_id: refresh_src.clone(),
                logical_id: Some(format!("k-v2-{seed_tag}-{i}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    k_rev.clone(),
                    sv_v2.clone(),
                    SourceRevisionId::new(sr_v2_rev.as_str()).expect("srev2"),
                    SourceLocator::utf8_bytes(*start, *end),
                    v2_hash.clone(),
                ),
            }));
            v2_ops.push(ActuationOperationV1::RegisterSourceDependency(
                SourceDependencyRegistrationV1::new(
                    format!("dep-ref-v2-{seed_tag}-{i}"),
                    sr_v2_rev.as_str(),
                    k_rev.as_str(),
                )
                .expect("dep v2"),
            ));
        }
        let r_v2 = eng
            .actuate(ActuationBatchV1::new(format!("op-ref-v2-{seed_tag}"), v2_ops).expect("v2"))
            .expect("refresh v2 actuate");
        assert!(
            matches!(
                r_v2.outcome,
                ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending
            ),
            "unexpected refresh v2 outcome: {r_v2:?}"
        );
        assert!(
            !r_v2.closure_operation_ids.is_empty(),
            "MTP-L2 refresh_source must trigger dependency closure for superseded v1 chunks"
        );
        if r_v2.outcome == ActuationOutcomeV1::CommittedClosurePending {
            eng.drain(2_000).expect("drain refresh dependency closure");
        }

        let f_v2 = eng.freeze_read_context(&rc_chunks).expect("freeze v2 chunks");
        let old_after = eng
            .search_with_evidence(&EvidenceSearchRequestV1::new(
                format!("OLDCHUNKTOKEN{seed_tag}X0"),
                f_v2.clone(),
            ))
            .expect("search old after refresh");
        assert!(
            old_after.evidence.is_empty(),
            "MTP-L2 violation: superseded OLDCHUNKTOKEN survived in search_with_evidence"
        );
        let new_after = eng
            .search_with_evidence(&EvidenceSearchRequestV1::new(
                format!("NEWCHUNKTOKEN{seed_tag}X0"),
                f_v2.clone(),
            ))
            .expect("search new after refresh");
        assert_eq!(new_after.evidence.len(), 1);
        let resolved_new = eng
            .resolve_evidence_many(&EvidenceResolveManyRequestV1 {
                schema_version: 1,
                evidence_refs: vec![new_after.evidence[0].evidence_ref.clone()],
                context: f_v2,
            })
            .expect("resolve refreshed chunk evidence");
        assert_eq!(resolved_new.len(), 1);
        match &resolved_new[0] {
            fathomdb_engine::EvidenceResolveManyItemV1::Resolved(item) => {
                let (s0, e0, ref seg0) = v2_spans[0];
                assert_eq!(item.evidence_text, *seg0);
                assert_eq!(
                    &item.canonical_source_body.as_bytes()[(s0 as usize)..(e0 as usize)],
                    seg0.as_bytes()
                );
            }
            other => panic!("expected Resolved refreshed chunk evidence, got {other:?}"),
        }
    };

    if run_refresh_before_correct {
        run_refresh_source_step(&engine);
    }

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
    let additive_count = if interleave_additive { 2 } else { 1 };
    for a_idx in 0..additive_count {
        engine
            .write(&[PreparedWrite::Node {
                kind: "ConversationTurn".to_string(),
                body: format!("unrelated turn {a_idx}"),
                source_id: SourceId::new(format!("turn-{seed_tag}-{a_idx}")).expect("turn"),
                logical_id: Some(format!("turn-{seed_tag}-{a_idx}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .expect("additive unrelated write");
    }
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

    if !run_refresh_before_correct {
        run_refresh_source_step(&engine);
    }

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
        .graph_neighbors(
            &ent_lid,
            1,
            TraversalDirection::Incoming,
            &ReadView::default(),
            None,
            None
        )
        .expect("entity incoming")
        .nodes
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
    extra_noise_nodes: usize,
    query_order_flip: bool,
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
                vec![PropertyPredicate::Compare {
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
                    PropertyPredicate::Compare {
                        key: "mms_fact_group".to_string(),
                        op: PropertyComparisonOp::Eq,
                        value: PropertyValue::String(fg),
                    },
                    PropertyPredicate::Compare {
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

        // MTP-T2: Bitemporal graph.expand with genuine transaction-time (`as_of_epoch_ms` AND
        // `as_of_write_cursor`) separation between batch 1 (`ge-1`) and batch 2 (`ge-2`), plus
        // typed `GraphExpansionError` on invalid / missing seeds.
        let now_epoch_ms = || -> i64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("wall clock")
                .as_millis() as i64
        };
        let batch1_receipt = engine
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
                    t_invalid: None,
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                },
            ])
            .expect("seed bitemporal graph batch 1");
        let cursor_after_batch_1 = batch1_receipt.cursor;
        std::thread::sleep(std::time::Duration::from_millis(3));
        let mid_epoch_ms = now_epoch_ms();
        std::thread::sleep(std::time::Duration::from_millis(3));

        for noise_idx in 0..extra_noise_nodes {
            engine
                .write(&[PreparedWrite::Node {
                    kind: "noise_note".to_string(),
                    body: format!("noise-{seed_tag}-{noise_idx}"),
                    source_id: SourceId::new(format!("noise-src-{noise_idx}")).expect("ns"),
                    logical_id: Some(format!("noise-{seed_tag}-{noise_idx}")),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                }])
                .expect("write noise node");
        }

        engine
            .write(&[PreparedWrite::Edge {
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
            }])
            .expect("seed bitemporal graph batch 2");
        let post_epoch_ms = now_epoch_ms() + 1_000;

        let make_t2_req = || {
            GraphExpandRequestV1::new(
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
                    .expect("t2 ctx"),
                },
                1,
                10,
                500,
            )
        };

        let check_mid_epoch = || {
            let res = engine
                .graph_expand(&make_t2_req().with_as_of_epoch_ms(mid_epoch_ms))
                .expect("mid_epoch_ms expand");
            assert_eq!(
                res.targets.len(),
                1,
                "as_of_epoch_ms(mid) must exclude batch-2 ge-2 even at valid_as_of=t2+100"
            );
            assert_eq!(res.targets[0].logical_id, "g-early");
        };
        let check_mid_cursor = || {
            let res = engine
                .graph_expand(&make_t2_req().with_as_of_write_cursor(cursor_after_batch_1))
                .expect("as_of_write_cursor expand");
            assert_eq!(
                res.targets.len(),
                1,
                "as_of_write_cursor(batch1) must exclude batch-2 ge-2 even at valid_as_of=t2+100"
            );
            assert_eq!(res.targets[0].logical_id, "g-early");
        };
        let check_post_epoch = || {
            let res = engine
                .graph_expand(&make_t2_req().with_as_of_epoch_ms(post_epoch_ms))
                .expect("post_epoch_ms expand");
            let target_ids: BTreeSet<String> =
                res.targets.iter().map(|t| t.logical_id.clone()).collect();
            assert!(target_ids.contains("g-early"), "post_epoch_ms missing g-early");
            assert!(target_ids.contains("g-late"), "post_epoch_ms missing g-late");
        };

        if query_order_flip {
            check_post_epoch();
            check_mid_cursor();
            check_mid_epoch();
        } else {
            check_mid_epoch();
            check_mid_cursor();
            check_post_epoch();
        }

        // Typed GraphExpansionError on invalid (empty) and missing seed.
        let empty_seed_err = engine
            .graph_expand(&GraphExpandRequestV1::new(
                GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![] },
                TraversalDirection::Outgoing,
                GraphReadContextV1::Current {
                    schema_version: 1,
                    context: ReadContextV1::new(ReadView::default(), SearchFilter::default())
                        .expect("err ctx"),
                },
                1,
                10,
                500,
            ))
            .expect_err("empty seed must return GraphExpansionError");
        assert!(matches!(
            empty_seed_err,
            EngineError::GraphExpansion(ref e)
                if e.reason == GraphExpansionErrorReasonV1::GraphSeedInvalid
        ));
        let missing_seed_err = engine
            .graph_expand(&GraphExpandRequestV1::new(
                GraphSeedV1::Explicit {
                    schema_version: 1,
                    logical_ids: vec![IdSpace::logical(format!("missing-seed-{seed_tag}"))],
                },
                TraversalDirection::Outgoing,
                GraphReadContextV1::Current {
                    schema_version: 1,
                    context: ReadContextV1::new(ReadView::default(), SearchFilter::default())
                        .expect("missing ctx"),
                },
                1,
                10,
                500,
            ))
            .expect_err("missing seed must return GraphExpansionError");
        assert!(matches!(
            missing_seed_err,
            EngineError::GraphExpansion(ref e)
                if e.reason == GraphExpansionErrorReasonV1::GraphSeedUnavailable
        ));

        // MTP-T3: crossed_boundary_since grace-window 4-group precision:
        // (a) persistent valid_until: None -> EXCLUDED
        // (b) active future transient valid_until: Some(now + 10_000) -> EXCLUDED
        // (c) within-grace expired transient valid_until: Some(grace_cut + 100) -> EXCLUDED
        // (d) grace-expired transient valid_until: Some(grace_cut - 100) -> INCLUDED
        let now_t3 = t3;
        let grace_cut = t3 - 500;
        let lid_a = format!("t3-persist-{seed_tag}");
        let lid_b = format!("t3-future-{seed_tag}");
        let lid_c = format!("t3-in-grace-{seed_tag}");
        let lid_d = format!("t3-grace-expired-{seed_tag}");
        engine
            .write(&[
                PreparedWrite::Node {
                    kind: "transient_memory".to_string(),
                    body: "group a persistent".to_string(),
                    source_id: SourceId::new("t3-src").expect("t3s"),
                    logical_id: Some(lid_a.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(t1),
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "transient_memory".to_string(),
                    body: "group b active future".to_string(),
                    source_id: SourceId::new("t3-src").expect("t3s"),
                    logical_id: Some(lid_b.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(t1),
                    valid_until: Some(now_t3 + 10_000),
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "transient_memory".to_string(),
                    body: "group c within grace".to_string(),
                    source_id: SourceId::new("t3-src").expect("t3s"),
                    logical_id: Some(lid_c.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(t1),
                    valid_until: Some(grace_cut + 100),
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "transient_memory".to_string(),
                    body: "group d grace expired".to_string(),
                    source_id: SourceId::new("t3-src").expect("t3s"),
                    logical_id: Some(lid_d.clone()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(t1),
                    valid_until: Some(grace_cut - 100),
                    properties: None,
                },
            ])
            .expect("seed MTP-T3 4 groups");

        let crossings = engine
            .crossed_boundary_since(
                t1,
                &ReadView { valid_as_of: Some(grace_cut), ..ReadView::default() },
            )
            .expect("crossed_boundary_since");
        let crossed_ids: BTreeSet<String> =
            crossings.iter().map(|c| c.node.logical_id.clone()).collect();
        assert!(
            crossed_ids.contains(&lid_d),
            "MTP-T3: expected group (d) grace-expired {lid_d} in crossings"
        );
        assert!(
            crossed_ids.contains(&format!("tr-exp-{seed_tag}")),
            "MTP-T3: expected earlier grace-expired transient in crossings"
        );
        assert!(
            !crossed_ids.contains(&lid_a),
            "MTP-T3: persistent group (a) {lid_a} must be excluded from crossings"
        );
        assert!(
            !crossed_ids.contains(&lid_b),
            "MTP-T3: active future group (b) {lid_b} must be excluded from crossings"
        );
        assert!(
            !crossed_ids.contains(&lid_c),
            "MTP-T3: within-grace group (c) {lid_c} must be excluded from crossings"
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

            let eng_pred = PropertyPredicate::Compare {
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
/// superseding both a legacy `PreparedWrite::Node` and a legacy `PreparedWrite::Edge` (whose
/// synthetic `_fdb:r:<64-hex>` revision IDs are recorded in
/// `_fathomdb_actuation_receipts.affected_revision_ids_json` and
/// `_fathomdb_actuation_receipt_source_refs`) via `Engine::actuate` (`PutCanonicalNode` +
/// `PutDerivedEdge`) must preserve both byte-identical `actuate` replay and subsequent
/// `erase_source`.
#[test]
fn slice56_m56_1_actuate_superseding_legacy_write_preserves_replay_and_erasure() {
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("legacy_actuate_erase.sqlite");
    let engine = Engine::open_with_choice(&db, EmbedderChoice::None).expect("open").engine;

    engine
        .write(&[
            PreparedWrite::Node {
                kind: "doc".to_string(),
                body: "legacy body".to_string(),
                source_id: SourceId::new("src-0").expect("sid"),
                logical_id: Some("n-3".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Node {
                kind: "doc".to_string(),
                body: "legacy target".to_string(),
                source_id: SourceId::new("src-keep").expect("keep sid"),
                logical_id: Some("n-target".to_string()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "links".to_string(),
                from: "n-3".to_string(),
                to: "n-target".to_string(),
                source_id: SourceId::new("src-0").expect("sid"),
                logical_id: Some("e-legacy".to_string()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            },
        ])
        .expect("write legacy node + edge");

    let node_body = "actuated plain";
    let node_hash = CanonicalHash::sha256(sha256_hex(node_body.as_bytes())).expect("hash");
    let make_batch = || {
        let pnode = ProvenancedNodeV1 {
            kind: "doc".to_string(),
            body: node_body.to_string(),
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
        let pedge = ProvenancedEdgeV1 {
            kind: "links".to_string(),
            from: "n-3".to_string(),
            to: "n-target".to_string(),
            source_id: SourceId::new("src-0").expect("sid"),
            logical_id: Some("e-legacy".to_string()),
            body: None,
            t_valid: None,
            t_invalid: None,
            confidence: None,
            extractor_model_id: None,
            temporal_fallback: None,
            properties: None,
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new("ar-edge-1").expect("ar-edge"),
                SourceVersionId::new("sv-1").expect("sv"),
                SourceRevisionId::new("ar-1").expect("srev"),
                SourceLocator::whole_body(),
                node_hash.clone(),
            ),
        };
        ActuationBatchV1::new(
            "m56-op-1",
            vec![
                ActuationOperationV1::PutCanonicalNode(pnode),
                ActuationOperationV1::PutDerivedEdge(pedge),
            ],
        )
        .expect("batch")
    };

    let first = engine.actuate(make_batch()).expect("actuate superseding legacy node + edge");
    assert_eq!(first.affected_revision_ids.len(), 4);
    let legacy_count =
        first.affected_revision_ids.iter().filter(|id| id.starts_with("_fdb:r:")).count();
    assert_eq!(
        legacy_count, 2,
        "superseding both legacy node and legacy edge must record 2 synthetic _fdb:r: IDs"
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
    assert!(erased.edges_excised >= 2);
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
        extra_chunks in 2usize..=4,
        interleave_additive in any::<bool>(),
        run_refresh_before_correct in any::<bool>(),
        do_extra_replay in any::<bool>(),
    ) {
        run_consumer_contract_model(
            seed_tag,
            t0,
            span,
            extra_chunks,
            interleave_additive,
            run_refresh_before_correct,
            do_extra_replay,
        );
    }

    #[test]
    fn prop_m56_1_bitemporal_and_multi_compartment_isolation(
        seed_tag in 1u32..100_000,
        t_base in 1_600_000_000i64..1_800_000_000,
        erased_comp_idx in 0usize..4,
        use_scope_policy in any::<bool>(),
        extra_noise_nodes in 0usize..=3,
        query_order_flip in any::<bool>(),
    ) {
        run_bitemporal_and_compartment_model(
            seed_tag,
            t_base,
            erased_comp_idx,
            use_scope_policy,
            extra_noise_nodes,
            query_order_flip,
        );
    }

    #[test]
    fn prop_s20_superseded_vector_hygiene_stateful_model(
        active_only in any::<bool>(),
        ops in prop::collection::vec(arb_s20_hygiene_op(), 10..=18),
    ) {
        run_s20_hygiene_stateful_model(active_only, ops);
    }

    #[test]
    fn prop_s40_staged_parent_chunk_cutover_stateful_model(
        active_only in any::<bool>(),
        ops in prop::collection::vec(arb_s40_staged_op(), 10..=18),
    ) {
        run_s40_staged_cutover_stateful_model(active_only, ops);
    }
}

#[derive(Clone, Debug)]
struct S20ModelEmbedder {
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl S20ModelEmbedder {
    fn new() -> Self {
        Self { calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)) }
    }
    fn call_count(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn reset_calls(&self) {
        self.calls.store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Embedder for S20ModelEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("s20-model-embedder", "rev-1", 8)
    }
    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut h: u64 = 0xcbf29ce484222325;
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
        let mut out = vec![0.0_f32; 8];
        for (i, slot) in out.iter_mut().enumerate() {
            h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
            h = h.wrapping_mul(0x100000001b3);
            *slot = (((h >> 40) as f32) / ((1u32 << 24) as f32)) * 2.0 - 1.0;
        }
        let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for v in &mut out {
                *v /= norm;
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Debug)]
enum S20HygieneOp {
    WriteNewBody { slot: u8, body_rev: u8, src: u8, pending: bool },
    MetadataOnlyUpdate { slot: u8, tag_rev: u8, pending: bool },
    Drain,
    Compact { max_pages: u32 },
    Rebuild { include_fts: bool },
    EraseSource { src: u8 },
    Reopen,
    SearchCheck,
}

fn arb_s20_hygiene_op() -> impl Strategy<Value = S20HygieneOp> {
    prop_oneof![
        4 => (0u8..6, 0u8..8, 0u8..3, any::<bool>()).prop_map(|(slot, body_rev, src, pending)| {
            S20HygieneOp::WriteNewBody { slot, body_rev, src, pending }
        }),
        4 => (0u8..6, 0u8..8, any::<bool>()).prop_map(|(slot, tag_rev, pending)| {
            S20HygieneOp::MetadataOnlyUpdate { slot, tag_rev, pending }
        }),
        3 => Just(S20HygieneOp::Drain),
        2 => prop_oneof![Just(1u32), Just(64u32), Just(u32::MAX)]
            .prop_map(|max_pages| S20HygieneOp::Compact { max_pages }),
        1 => any::<bool>().prop_map(|include_fts| S20HygieneOp::Rebuild { include_fts }),
        1 => (0u8..3).prop_map(|src| S20HygieneOp::EraseSource { src }),
        1 => Just(S20HygieneOp::Reopen),
        2 => Just(S20HygieneOp::SearchCheck),
    ]
}

fn run_s20_hygiene_stateful_model(active_only: bool, ops: Vec<S20HygieneOp>) {
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("s20_model.sqlite");
    let mode = if active_only {
        VectorRetentionMode::ActiveOnly
    } else {
        VectorRetentionMode::AllRevisions
    };
    let det = Arc::new(S20ModelEmbedder::new());
    let emb: Arc<dyn Embedder> = det.clone();
    let cfg = EngineConfig::default().with_vector_retention(mode);

    let open_engine = |c: EngineConfig| {
        Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::clone(&emb)),
            c,
        )
        .expect("open s20 model engine")
        .engine
    };

    let mut engine = open_engine(cfg.clone());
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "tag".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "body".into(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    source: None,
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure_projections");

    // Track per-slot current head: (body, src_id, is_drained_vector).
    let mut heads: BTreeMap<u8, (String, String, bool)> = BTreeMap::new();

    for op in ops {
        match op {
            S20HygieneOp::WriteNewBody { slot, body_rev, src, pending } => {
                let lid = format!("doc-{slot}");
                let body = format!("s20 model body slot_{slot} rev_{body_rev}");
                let sid = format!("src:{src}");
                let prior_same_body_drained = heads
                    .get(&slot)
                    .is_some_and(|(prev_body, _, drained)| prev_body == &body && *drained);
                let all_drained = heads.values().all(|(_, _, d)| *d);
                det.reset_calls();
                let res = engine
                    .write(&[PreparedWrite::Node {
                        kind: "doc".to_string(),
                        body: body.clone(),
                        source_id: SourceId::new(&sid).unwrap(),
                        logical_id: Some(lid),
                        state: if pending { InitialState::Pending } else { InitialState::Active },
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: None,
                    }])
                    .expect("write new body");
                if prior_same_body_drained {
                    if all_drained {
                        assert_eq!(det.call_count(), 0, "P3 reuse must use 0 embeds");
                    }
                    let conn = Connection::open(&db).expect("check reused terminal");
                    let term: Option<String> = conn
                        .query_row(
                            "SELECT state FROM _fathomdb_projection_terminal WHERE write_cursor = ?1",
                            [res.cursor as i64],
                            |r| r.get(0),
                        )
                        .ok();
                    assert_eq!(
                        term.as_deref(),
                        Some("up_to_date"),
                        "P3 reused write must be synchronously terminal at commit"
                    );
                }
                heads.insert(slot, (body, sid, prior_same_body_drained));
            }
            S20HygieneOp::MetadataOnlyUpdate { slot, tag_rev, pending } => {
                if let Some((body, sid, was_drained)) = heads.get(&slot).cloned() {
                    let lid = format!("doc-{slot}");
                    let mut props = PropertyMap::new();
                    props.insert("tag".to_string(), PropertyValue::String(format!("t-{tag_rev}")));
                    let all_drained = heads.values().all(|(_, _, d)| *d);
                    det.reset_calls();
                    let res = engine
                        .write(&[PreparedWrite::Node {
                            kind: "doc".to_string(),
                            body: body.clone(),
                            source_id: SourceId::new(&sid).unwrap(),
                            logical_id: Some(lid),
                            state: if pending {
                                InitialState::Pending
                            } else {
                                InitialState::Active
                            },
                            reason: Some(format!("meta-{tag_rev}")),
                            valid_from: None,
                            valid_until: None,
                            properties: Some(props),
                        }])
                        .expect("metadata-only update");
                    if was_drained {
                        if all_drained {
                            assert_eq!(
                                det.call_count(),
                                0,
                                "P3 metadata-only update on drained head must invoke 0 embeds"
                            );
                        }
                        let conn = Connection::open(&db).expect("check reused terminal");
                        let term: Option<String> = conn
                            .query_row(
                                "SELECT state FROM _fathomdb_projection_terminal WHERE write_cursor = ?1",
                                [res.cursor as i64],
                                |r| r.get(0),
                            )
                            .ok();
                        assert_eq!(
                            term.as_deref(),
                            Some("up_to_date"),
                            "P3 metadata-only update must be synchronously terminal at commit"
                        );
                    }
                    heads.insert(slot, (body, sid, was_drained));
                }
            }
            S20HygieneOp::Drain => {
                engine.drain(15_000).expect("drain");
                for (_, (_, _, drained)) in heads.iter_mut() {
                    *drained = true;
                }
            }
            S20HygieneOp::Compact { max_pages } => {
                let _ = engine.compact(max_pages).expect("compact");
            }
            S20HygieneOp::Rebuild { include_fts } => {
                if include_fts {
                    engine.rebuild_projections().expect("rebuild_projections");
                } else {
                    engine.rebuild_vectors().expect("rebuild_vectors");
                }
                for (_, (_, _, drained)) in heads.iter_mut() {
                    *drained = false;
                }
            }
            S20HygieneOp::EraseSource { src } => {
                let sid = format!("src:{src}");
                let _ = engine.erase_source(&sid).expect("erase_source");
                heads.retain(|_, (_, s, _)| s != &sid);
            }
            S20HygieneOp::Reopen => {
                engine.close().expect("close before reopen");
                engine = open_engine(EngineConfig::default());
                assert_eq!(engine.vector_retention(), mode);
            }
            S20HygieneOp::SearchCheck => {
                let _ = engine.search("s20 model body").expect("active search");
                let hist = engine
                    .search_view(
                        "s20 model body",
                        &ReadView { include_superseded: true, ..ReadView::default() },
                    )
                    .expect("historical search");
                if active_only {
                    assert!(
                        hist.soft_fallback.iter().any(|sf| sf.branch == SoftFallbackBranch::Vector),
                        "ActiveOnly include_superseded must report Vector SoftFallback"
                    );
                }
            }
        }
    }

    engine.drain(15_000).expect("final drain");
    let st = engine.read_projection_generation_status().expect("final status");
    assert_eq!(st.pending_count, 0);
    assert_eq!(st.failed_count, 0);
    let _ = engine.compact(u32::MAX).expect("final compact");
    engine.close().expect("final close");

    // Invariant 1: 0 DPI findings.
    let dpi = inspect_data_plane_integrity(
        &db,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .expect("dpi");
    assert!(dpi.findings.is_empty(), "S20 stateful model DPI findings: {:?}", dpi.findings);

    // Invariant 2: ActiveOnly has zero superseded vectors; active_head_count matches exact SQL active heads.
    {
        let conn = Connection::open(&db).expect("open sqlite");
        let sum_active_heads: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(active_head_count), 0) FROM _fathomdb_vector_chunks",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let expected_active_heads: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM canonical_nodes \
                 WHERE superseded_at IS NULL AND state = 'active'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sum_active_heads, expected_active_heads, "active_head_count zone-map drift");
        if active_only {
            let live_vec_rows: i64 = conn
                .query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0))
                .unwrap();
            let non_superseded_nodes: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM canonical_nodes WHERE superseded_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                live_vec_rows, non_superseded_nodes,
                "ActiveOnly must retain vectors strictly for non-superseded heads"
            );
        }
    }

    // Invariant 3: logical-export/v2 preserves vector_retention and passes DPI cleanly.
    let archive = dir.path().join("model_v2.tar.zst");
    let imported = dir.path().join("model_imported.sqlite");
    export_logical_archive_v2(
        &db,
        &archive,
        LogicalExportV2Options { include_vectors: true, ..LogicalExportV2Options::default() },
    )
    .expect("export v2");
    import_logical_archive_v2(
        &archive,
        &imported,
        LogicalImportV2Options { reuse_vectors: true, ..LogicalImportV2Options::default() },
    )
    .expect("import v2");
    let imported_eng = Engine::open_with_test_choice_and_config_for_test(
        &imported,
        TestEmbedderChoice::Caller(Arc::clone(&emb)),
        EngineConfig::default(),
    )
    .expect("open imported")
    .engine;
    assert_eq!(imported_eng.vector_retention(), mode);
    imported_eng.close().expect("close imported");
    let dpi_imp = inspect_data_plane_integrity(
        &imported,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .expect("dpi imported");
    assert!(dpi_imp.findings.is_empty(), "imported DPI findings: {:?}", dpi_imp.findings);
}

#[derive(Clone, Debug)]
enum S40StagedOp {
    StageNewVersion { doc_idx: u8, chunk_count: u8 },
    Drain,
    ActivateCutover { doc_idx: u8, require_embedded: bool },
    AbandonStaged { doc_idx: u8 },
    SearchCheck,
    Reopen,
}

fn arb_s40_staged_op() -> impl Strategy<Value = S40StagedOp> {
    prop_oneof![
        4 => (0u8..3, 0u8..=5).prop_map(|(doc_idx, chunk_count)| {
            S40StagedOp::StageNewVersion { doc_idx, chunk_count }
        }),
        3 => Just(S40StagedOp::Drain),
        4 => (0u8..3, any::<bool>()).prop_map(|(doc_idx, require_embedded)| {
            S40StagedOp::ActivateCutover { doc_idx, require_embedded }
        }),
        2 => (0u8..3).prop_map(|doc_idx| S40StagedOp::AbandonStaged { doc_idx }),
        2 => Just(S40StagedOp::SearchCheck),
        1 => Just(S40StagedOp::Reopen),
    ]
}

fn run_s40_staged_cutover_stateful_model(active_only: bool, ops: Vec<S40StagedOp>) {
    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("s40_staged_model.sqlite");
    let mode = if active_only {
        VectorRetentionMode::ActiveOnly
    } else {
        VectorRetentionMode::AllRevisions
    };
    let det = Arc::new(S20ModelEmbedder::new());
    let emb: Arc<dyn Embedder> = det.clone();
    let cfg = EngineConfig::default().with_vector_retention(mode);

    let open_engine = |c: EngineConfig| {
        Engine::open_with_test_choice_and_config_for_test(
            &db,
            TestEmbedderChoice::Caller(Arc::clone(&emb)),
            c,
        )
        .expect("open s40 model engine")
        .engine
    };

    let mut engine = open_engine(cfg.clone());
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "parent_id".into(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "body".into(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    source: None,
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into(), "chunk".into()]),
                    }),
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .expect("configure_projections");

    #[derive(Clone)]
    struct VersionSlot {
        lid: String,
        rev: String,
        chunk_tokens: Vec<String>,
    }

    let mut live: [Option<VersionSlot>; 3] = [None, None, None];
    let mut staged: [Option<VersionSlot>; 3] = [None, None, None];
    let mut staged_drained: [bool; 3] = [false, false, false];
    let mut active_drained = true;
    let mut retired_tokens: BTreeSet<String> = BTreeSet::new();
    let mut seq = 0u64;

    for op in ops {
        match op {
            S40StagedOp::StageNewVersion { doc_idx, chunk_count } => {
                let d = usize::from(doc_idx);
                if staged[d].is_some() {
                    continue;
                }
                seq += 1;
                let lid = format!("s40-doc-{d}-v{seq}");
                let rev = format!("s40-rev-{d}-v{seq}");
                let ver = format!("s40-ver-{d}-v{seq}");
                let src = format!("src:s40:{d}");
                let p_body = format!("s40 parent body doc{d} gen{seq}");
                let mut p_props = PropertyMap::new();
                p_props.insert("parent_id".into(), PropertyValue::String(lid.clone()));

                let mut batch_ops =
                    vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                        kind: "doc".into(),
                        body: p_body.clone(),
                        source_id: SourceId::new(&src).unwrap(),
                        logical_id: Some(lid.clone()),
                        state: InitialState::Pending,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: Some(p_props),
                        provenance: WriteProvenanceV1::canonical(
                            ArtifactRevisionId::new(&rev).unwrap(),
                            SourceVersionId::new(&ver).unwrap(),
                        ),
                    })];
                let p_hash = sha256_hex(p_body.as_bytes());
                let mut tokens = Vec::new();
                for c in 0..usize::from(chunk_count) {
                    let tok = format!("s40tok_d{d}_v{seq}_c{c}");
                    let c_lid = format!("{lid}-c{c}");
                    let c_rev = format!("{rev}-c{c}");
                    let mut c_props = PropertyMap::new();
                    c_props.insert("parent_id".into(), PropertyValue::String(lid.clone()));
                    batch_ops.push(ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                        kind: "chunk".into(),
                        body: format!("staged passage {tok} commonneedle"),
                        source_id: SourceId::new(&src).unwrap(),
                        logical_id: Some(c_lid),
                        state: InitialState::Pending,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: Some(c_props),
                        provenance: WriteProvenanceV1::derived(
                            ArtifactRevisionId::new(&c_rev).unwrap(),
                            SourceVersionId::new(&ver).unwrap(),
                            SourceRevisionId::new(&rev).unwrap(),
                            SourceLocator::whole_body(),
                            CanonicalHash::sha256(&p_hash).unwrap(),
                        ),
                    }));
                    batch_ops.push(ActuationOperationV1::RegisterSourceDependency(
                        SourceDependencyRegistrationV1::new(format!("dep-{c_rev}"), &rev, &c_rev)
                            .unwrap(),
                    ));
                    tokens.push(tok);
                }
                let rec = engine
                    .actuate(ActuationBatchV1::new(format!("s40-stage-{seq}"), batch_ops).unwrap())
                    .expect("stage actuate");
                assert_eq!(rec.outcome, ActuationOutcomeV1::Committed);
                staged[d] = Some(VersionSlot { lid, rev, chunk_tokens: tokens });
                staged_drained[d] = false;
            }
            S40StagedOp::Drain => {
                engine.drain(15_000).expect("drain");
                staged_drained = [true, true, true];
                active_drained = true;
            }
            S40StagedOp::ActivateCutover { doc_idx, require_embedded } => {
                let d = usize::from(doc_idx);
                let Some(st) = staged[d].clone() else {
                    continue;
                };
                seq += 1;
                let mut act = ActivateStagedSourceV1::new(&st.lid, &st.rev)
                    .unwrap()
                    .with_require_embedded(require_embedded);
                if let Some(prev) = live[d].as_ref() {
                    act = act.with_supersede(&prev.lid, &prev.rev).unwrap();
                }
                let rec = engine
                    .actuate(
                        ActuationBatchV1::new(
                            format!("s40-cutover-{seq}"),
                            vec![ActuationOperationV1::ActivateStagedSource(act)],
                        )
                        .unwrap(),
                    )
                    .expect("activate actuate");
                if require_embedded
                    && !staged_drained[d]
                    && rec.outcome == ActuationOutcomeV1::Refused
                {
                    assert_eq!(rec.reason_codes, vec![ActuationRefusalReasonV1::LifecycleRefused]);
                    assert_eq!(rec.refused_operation_index, Some(0));
                    assert_eq!(
                        rec.refused_field_path.as_deref(),
                        Some("/operations/0/requireEmbedded")
                    );
                    continue;
                }
                assert!(
                    matches!(
                        rec.outcome,
                        ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending
                    ),
                    "unexpected cutover outcome: {rec:?}"
                );
                if !require_embedded && !staged_drained[d] {
                    active_drained = false;
                }
                if let Some(prev) = live[d].take() {
                    retired_tokens.extend(prev.chunk_tokens);
                }
                live[d] = staged[d].take();
                staged_drained[d] = false;
            }
            S40StagedOp::AbandonStaged { doc_idx } => {
                let d = usize::from(doc_idx);
                let Some(st) = staged[d].take() else {
                    continue;
                };
                engine
                    .transition(&st.lid, LifecycleState::Deleted, Some("abandoned".into()))
                    .expect("abandon transition");
                retired_tokens.extend(st.chunk_tokens);
                staged_drained[d] = false;
            }
            S40StagedOp::SearchCheck => {
                let res = engine.search("commonneedle").expect("search");
                if active_drained {
                    assert!(
                        res.soft_fallback.is_none(),
                        "S40 stateful model P0 invariant: drained default search must never fall back on vector arm: {:?}",
                        res.soft_fallback
                    );
                }
                for hit in &res.results {
                    for ret in &retired_tokens {
                        assert!(
                            !hit.body.contains(ret),
                            "retired token {ret} leaked into default search"
                        );
                    }
                    for st in staged.iter().flatten() {
                        for tok in &st.chunk_tokens {
                            assert!(
                                !hit.body.contains(tok),
                                "staged Pending token {tok} leaked into default search"
                            );
                        }
                    }
                }
            }
            S40StagedOp::Reopen => {
                engine.close().expect("close for reopen");
                engine = open_engine(cfg.clone());
            }
        }
    }

    engine.drain(15_000).expect("final drain");
    let st = engine.read_projection_generation_status().expect("final status");
    assert_eq!(st.pending_count, 0);
    assert_eq!(st.failed_count, 0);
    engine.close().expect("final close");

    let dpi = inspect_data_plane_integrity(
        &db,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .expect("dpi");
    assert!(dpi.findings.is_empty(), "S40 staged stateful model DPI findings: {:?}", dpi.findings);

    let conn = Connection::open(&db).expect("open sqlite");
    let sum_active_heads: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(active_head_count), 0) FROM _fathomdb_vector_chunks",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let expected_active_heads: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM canonical_nodes \
             WHERE superseded_at IS NULL AND state = 'active'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(sum_active_heads, expected_active_heads, "S40 active_head_count zone-map drift");
}
