use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use fathomdb_sdk::{
    graph, read, ActivateStagedSourceV1, ActuationBatchV1, ActuationOperationV1, Engine,
    EngineError, ErrorCategory, ErrorKind, GraphExpandRequestV1, GraphReadContextV1, GraphSeedV1,
    GraphTruncationReasonV1, IdSpace, InitialState, NeighborsOptions, OpenOptions, PreparedWrite,
    PropertyComparisonOp, PropertyPredicate, PropertyValue, ReadContextV1, ReadView, SearchFilter,
    SourceId, TraversalDirection, VectorRetentionMode, WalReplicationMode,
};

const RECORD_ID: &str = "registry-smoke:record";
const BODY: &str = "registry SDK persisted café";

struct CleanupDir(PathBuf);

impl Drop for CleanupDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn verify_day2_ops(engine: &Engine, store_path: &Path) -> fathomdb_sdk::Result<()> {
    let parent = store_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let scratch = parent.join(format!("day2-smoke-{}", std::process::id()));
    fs::create_dir_all(&scratch).expect("create day2 scratch dir");
    let _cleanup = CleanupDir(scratch.clone());

    let backup_target = scratch.join("snapshot.sqlite");
    let backup = engine.backup(&backup_target)?;
    assert!(backup.path.is_file(), "backup snapshot missing");
    assert_eq!(backup.sha256.len(), 64, "backup sha256 length mismatch");
    assert!(backup.bytes > 0, "backup bytes must be > 0");
    assert_eq!(backup.schema_version, 42, "expected backup schema_version == 42");

    let mut sha_os = OsString::from(backup.path.as_os_str());
    sha_os.push(".sha256");
    let sha_path = PathBuf::from(sha_os);
    assert!(sha_path.is_file(), "backup .sha256 receipt missing");
    let receipt = fs::read_to_string(&sha_path).expect("read backup .sha256 receipt");
    let receipt_digest = receipt.split_whitespace().next().unwrap_or("");
    assert_eq!(receipt_digest, backup.sha256, "backup .sha256 receipt digest mismatch");

    let reopened = Engine::open(&backup.path, OpenOptions::default())?;
    let snap_found = read::get(&reopened, RECORD_ID, None)?.expect("backup record missing");
    assert_eq!(snap_found.body, BODY);
    reopened.close()?;

    let compact = engine.compact(64)?;
    assert_eq!(compact.auto_vacuum_mode, "incremental");
    assert!(compact.page_count_after <= compact.page_count_before);
    let _chunks_compacted: u64 = compact.vector_chunks_compacted;
    Ok(())
}

fn verify_graph_pagination(engine: &Engine, seed_graph: bool) -> fathomdb_sdk::Result<()> {
    const ROOT: &str = "registry-smoke:graph-root";
    const COUNT: usize = 55;
    if seed_graph {
        let src = SourceId::new("smoke:graph-pagination")?;
        let mut writes = Vec::with_capacity(COUNT * 2 + 1);
        writes.push(PreparedWrite::Node {
            kind: "doc".to_owned(),
            body: "graph pagination smoke root".to_owned(),
            source_id: src.clone(),
            logical_id: Some(ROOT.to_owned()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        });
        for i in 0..COUNT {
            let id = format!("registry-smoke:nbr-{i:03}");
            writes.push(PreparedWrite::Node {
                kind: "doc".to_owned(),
                body: format!("graph pagination neighbor {i}"),
                source_id: src.clone(),
                logical_id: Some(id.clone()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            });
            writes.push(PreparedWrite::Edge {
                kind: "rel".to_owned(),
                from: ROOT.to_owned(),
                to: id,
                body: None,
                source_id: src.clone(),
                logical_id: Some(format!("registry-smoke:e-{i:03}")),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            });
        }
        engine.write(&writes)?;
    }

    // 1. Paginate graph::neighbors across > 50 nodes
    let mut nbr_ids = Vec::new();
    let mut cursor: Option<String> = None;
    let mut nbr_pages = 0usize;
    loop {
        let page = graph::neighbors(
            engine,
            ROOT,
            1,
            NeighborsOptions {
                direction: TraversalDirection::Outgoing,
                view: None,
                limit: Some(50),
                cursor: cursor.clone(),
            },
        )?;
        nbr_pages += 1;
        nbr_ids.extend(page.nodes.into_iter().map(|n| n.logical_id));
        if page.complete {
            assert_eq!(page.truncation_reason, None);
            assert_eq!(page.next_cursor, None);
            break;
        }
        assert_eq!(page.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
        cursor = Some(page.next_cursor.expect("graph::neighbors next_cursor"));
    }
    assert_eq!(nbr_pages, 2, "55 neighbors at limit=50 must take 2 pages");
    assert_eq!(nbr_ids.len(), COUNT);

    // 2. Paginate graph::expand asserting Option A schema_version == 2 & truthful truncation
    let mut req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical(ROOT)] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1::new(ReadView::default(), SearchFilter::default())?,
        },
        1,
        50,
        1_000,
    );
    let page1 = graph::expand(engine, &req)?;
    assert_eq!(page1.schema_version, 2, "Option A root schema_version == 2");
    assert!(!page1.complete);
    assert_eq!(page1.truncation_reason, Some(GraphTruncationReasonV1::ResultLimit));
    let next = page1.next_cursor.expect("graph::expand page1 next_cursor");
    req = req.with_cursor(next);
    let page2 = graph::expand(engine, &req)?;
    assert_eq!(page2.schema_version, 2);
    assert!(page2.complete);
    assert_eq!(page2.truncation_reason, None);
    assert_eq!(page2.next_cursor, None);
    assert_eq!(page1.targets.len() + page2.targets.len(), COUNT);
    Ok(())
}

fn verify_migrate_fixture(fixture: &Path, store_path: &Path) -> fathomdb_sdk::Result<()> {
    let parent = store_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let scratch = parent.join(format!("migrate-smoke-{}", std::process::id()));
    let mig_dir = scratch.join("mig-db");
    let bak_dir = scratch.join("mig-backups");
    fs::create_dir_all(&mig_dir).expect("create mig-db dir");
    fs::create_dir_all(&bak_dir).expect("create mig-backups dir");
    let _cleanup = CleanupDir(scratch);

    // 0.8.36 ADR-0.8.36 #105 (H2 carve-out): SDK open with migrate=true must fail closed
    // on legacy < 41 stores without mutating bytes or writing backup receipts.
    let mig_db = mig_dir.join("legacy-fixture.sqlite");
    fs::copy(fixture, &mig_db).expect("copy golden fixture");
    let before = fs::read(&mig_db).expect("read golden fixture bytes");
    let err = Engine::open(&mig_db, OpenOptions::default().with_migrate(&bak_dir))
        .expect_err("SDK migrate=true must refuse pre-41 legacy fixture under H2");
    assert_eq!(
        err.kind(),
        ErrorKind::IncompatibleSchemaVersion,
        "expected IncompatibleSchemaVersion on pre-41 fixture, got: {err}"
    );
    assert_eq!(
        fs::read(&mig_db).expect("read golden fixture bytes after refusal"),
        before,
        "refused legacy fixture must remain byte-identical"
    );
    let has_receipt = fs::read_dir(&bak_dir)
        .expect("read mig-backups dir")
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("sha256"));
    assert!(!has_receipt, "refused legacy fixture must not write .sha256 backup receipts");

    // Current Schema 42 store with migrate=true succeeds cleanly as a no-op.
    let reopened = Engine::open(store_path, OpenOptions::default().with_migrate(&bak_dir))?;
    let report = reopened.open_report();
    assert_eq!(report.schema_version_before, 42);
    assert_eq!(report.schema_version_after, 42);
    reopened.close()?;
    let has_noop_receipt = fs::read_dir(&bak_dir)
        .expect("read mig-backups dir after no-op")
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("sha256"));
    assert!(!has_noop_receipt, "already-current Schema 42 no-op must not write backup receipts");
    Ok(())
}

fn main() -> fathomdb_sdk::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("database path");
    let phase = args.next().expect("write or reopen");
    let migrate_fixture = args
        .next()
        .and_then(|arg| arg.strip_prefix("--migrate-fixture=").map(PathBuf::from));
    assert!(phase == "write" || phase == "reopen", "invalid smoke phase");
    assert!(
        phase != "reopen" || Path::new(&path).is_file(),
        "persisted store is missing"
    );
    let store_path = Path::new(&path);
    let engine = Engine::open(
        store_path,
        OpenOptions::default()
            .with_wal_replication_mode(WalReplicationMode::Standard)
            .with_vector_retention(VectorRetentionMode::AllRevisions),
    )?;
    assert_eq!(engine.vector_retention(), VectorRetentionMode::AllRevisions);
    let _smoke_staged = ActuationOperationV1::ActivateStagedSource(
        ActivateStagedSourceV1::new("smoke-staged", "smoke-staged-rev")
            .map_err(EngineError::Actuation)?
            .with_supersede("smoke-live", "smoke-live-rev")
            .map_err(EngineError::Actuation)?
            .with_require_embedded(true),
    );
    let _smoke_batch = ActuationBatchV1::new("smoke-cutover-check", vec![_smoke_staged])
        .map_err(EngineError::Actuation)?;
    let status = engine.status()?;
    assert_eq!(status.wal_replication_mode, WalReplicationMode::Standard);
    assert!(!status.is_readonly);
    let metrics = engine.metrics_snapshot()?;
    assert_eq!(metrics.status.wal_replication_mode, WalReplicationMode::Standard);
    assert!(metrics.storage_gauges_available);
    assert_eq!(metrics.write_commit.buckets.len(), 24);
    let bad_err = engine
        .write(&[])
        .expect_err("empty write batch must fail with static zero-echo WriteValidation");
    assert_eq!(bad_err.kind(), ErrorKind::WriteValidation);
    assert_eq!(bad_err.category(), ErrorCategory::Caller);
    assert!(!bad_err.is_retryable());
    assert!(matches!(
        bad_err,
        fathomdb_sdk::Error::Engine(EngineError::WriteValidation {
            field: Some("batch"),
            reason: "empty_batch",
        })
    ));
    if phase == "write" {
        engine.write(&[PreparedWrite::Node {
            kind: "doc".to_owned(),
            body: BODY.to_owned(),
            source_id: SourceId::new("smoke:crates-sdk")?,
            logical_id: Some(RECORD_ID.to_owned()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])?;
    }
    let found = read::get(&engine, RECORD_ID, None)?.expect("persisted record is missing");
    assert_eq!(found.body, BODY);
    assert!(read::get(&engine, "registry-smoke:missing", None)?.is_none());
    let cat = read::catalog(&engine)?;
    assert_eq!(cat.schema_version, 1);
    assert_eq!(cat.db_schema_version, 42);
    assert!(cat.exact);
    let _smoke_f3 = PropertyPredicate::or(vec![
        PropertyPredicate::in_list("tag", vec![PropertyValue::String("a".to_owned())]),
        PropertyPredicate::compare("n", PropertyComparisonOp::Eq, PropertyValue::Int(1)),
    ]);
    verify_graph_pagination(&engine, phase == "write")?;
    if phase == "reopen" {
        let ro = Engine::open_readonly(store_path, OpenOptions::default())?;
        assert!(ro.is_readonly(), "open_readonly handle must report is_readonly() == true");
        let ro_found = read::get(&ro, RECORD_ID, None)?.expect("readonly record missing");
        assert_eq!(ro_found.body, BODY);
        let ro_cat = read::catalog(&ro)?;
        assert_eq!(ro_cat.db_schema_version, 42);
        assert_eq!(ro_cat.namespace_counts.nodes, cat.namespace_counts.nodes);
        ro.close()?;
        verify_day2_ops(&engine, store_path)?;
    }
    engine.close()?;
    if let Some(fixture) = migrate_fixture {
        if fixture.is_file() {
            verify_migrate_fixture(&fixture, store_path)?;
        }
    }
    println!("sdk {phase}: pid={} exact body and missing record verified", std::process::id());
    Ok(())
}
