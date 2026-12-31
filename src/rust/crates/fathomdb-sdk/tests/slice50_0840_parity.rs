//! Slice 50 (0.8.40) — real-DB `fathomdb-sdk` parity tests for
//! `VectorRetentionMode`, `OpenOptions::with_vector_retention`,
//! `Engine::vector_retention`, `CompactReport.vector_chunks_compacted`,
//! and `ActivateStagedSourceV1` atomic cutover.

use fathomdb_sdk::{
    read, ActivateStagedSourceV1, ActuationBatchV1, ActuationOperationV1, ActuationOutcomeV1,
    ActuationRefusalReasonV1, ArtifactRevisionId, CanonicalHash, Engine, EngineConfigurationError,
    EngineOpenError, Error, ErrorKind, InitialState, OpenOptions, PreparedWrite, ProjectionRole,
    ProjectionSpec, ProjectionVector, PropertyEntityClass, ProvenancedNodeV1, ReadView,
    SearchOptions, SourceDependencyRegistrationV1, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, VectorRetentionMode, WriteProvenanceV1,
};
use std::collections::BTreeSet;
use tempfile::TempDir;

#[test]
fn vector_retention_open_reopen_and_mismatch_fail_closed() {
    let dir = TempDir::new().unwrap();

    // 1. Fresh default store persists AllRevisions.
    let default_path = dir.path().join("default_retention.sqlite");
    {
        let engine = Engine::open(&default_path, OpenOptions::default()).unwrap();
        assert_eq!(engine.vector_retention(), VectorRetentionMode::AllRevisions);
        engine.close().unwrap();
    }
    {
        let reopened = Engine::open(&default_path, OpenOptions::default()).unwrap();
        assert_eq!(reopened.vector_retention(), VectorRetentionMode::AllRevisions);
        reopened.close().unwrap();
    }
    {
        let err = Engine::open(
            &default_path,
            OpenOptions::default().with_vector_retention(VectorRetentionMode::ActiveOnly),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        assert!(
            matches!(
                err,
                Error::Open(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::VectorRetentionMismatch
                ))
            ),
            "expected VectorRetentionMismatch, got {err:?}"
        );
    }

    // 2. Fresh ActiveOnly store persists ActiveOnly across omitted/matching/RO reopens and rejects AllRevisions.
    let active_only_path = dir.path().join("active_only_retention.sqlite");
    {
        let engine = Engine::open(
            &active_only_path,
            OpenOptions::default().with_vector_retention(VectorRetentionMode::ActiveOnly),
        )
        .unwrap();
        assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);
        engine.close().unwrap();
    }
    {
        // Omitted on reopen honors persisted ActiveOnly.
        let reopened = Engine::open(&active_only_path, OpenOptions::default()).unwrap();
        assert_eq!(reopened.vector_retention(), VectorRetentionMode::ActiveOnly);
        reopened.close().unwrap();
    }
    {
        // Read-only reopen without explicit vector_retention honors persisted ActiveOnly.
        let ro = Engine::open_readonly(&active_only_path, OpenOptions::default()).unwrap();
        assert!(ro.is_readonly());
        assert_eq!(ro.vector_retention(), VectorRetentionMode::ActiveOnly);
        ro.close().unwrap();
    }
    {
        // Explicit matching ActiveOnly succeeds.
        let explicit = Engine::open(
            &active_only_path,
            OpenOptions::default().with_vector_retention(VectorRetentionMode::ActiveOnly),
        )
        .unwrap();
        assert_eq!(explicit.vector_retention(), VectorRetentionMode::ActiveOnly);
        explicit.close().unwrap();
    }
    {
        // Explicit mismatched AllRevisions fails closed.
        let err = Engine::open(
            &active_only_path,
            OpenOptions::default().with_vector_retention(VectorRetentionMode::AllRevisions),
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        assert!(
            matches!(
                err,
                Error::Open(EngineOpenError::EngineConfiguration(
                    EngineConfigurationError::VectorRetentionMismatch
                ))
            ),
            "expected VectorRetentionMismatch, got {err:?}"
        );
    }
}

#[test]
fn compact_reports_vector_chunks_compacted_on_active_only_store() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("compact_chunks.sqlite");
    {
        let engine = Engine::open(
            &path,
            OpenOptions::default().with_vector_retention(VectorRetentionMode::ActiveOnly),
        )
        .unwrap();
        let clean = engine.compact(64).unwrap();
        assert_eq!(clean.vector_chunks_compacted, 0);
        engine.close().unwrap();
    }

    // Populate 1 sparse packed chunk (4 slots, 1 live / 3 dead = 75% dead >= 25%) using the
    // already-persisted Schema 42 default profile so default (no default-embedder feature)
    // builds exercise real chunk compaction end-to-end without disturbing projection generation.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        let dim: usize = conn
            .query_row(
                "SELECT dimension FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap() as usize;
        let bin_bytes: usize = dim.div_ceil(8);
        let row_count: usize = 4;

        let rowids: Vec<u8> =
            [101_i64, 102, 103, 104].into_iter().flat_map(i64::to_le_bytes).collect();
        let bin_blob = vec![0xAA_u8; row_count * bin_bytes];
        // Bit 0 active, bits 1..3 dead => live_count = 1, active_head_count = 1.
        let active_mask = vec![0x01_u8];
        let lifecycle_blob = vec![0_u8; row_count];
        let valid_from_blob: Vec<u8> =
            vec![0_i64; row_count].into_iter().flat_map(i64::to_le_bytes).collect();
        let valid_until_blob: Vec<u8> =
            vec![i64::MAX; row_count].into_iter().flat_map(i64::to_le_bytes).collect();
        let created_at_blob: Vec<u8> =
            [10_i64, 20, 30, 40].into_iter().flat_map(i64::to_le_bytes).collect();
        // statuses_blob: 4 length-prefixed empty strings (u16 LE = 0 each)
        let statuses_blob = vec![0_u8; row_count * 2];

        conn.execute(
            "INSERT INTO _fathomdb_vector_chunks(
                scope, kind, source_type, row_count, live_count, active_head_count,
                min_valid_from, max_valid_until, min_created_at, max_created_at,
                rowids_blob, bin_blob, active_mask,
                lifecycle_blob, valid_from_blob, valid_until_blob, created_at_blob,
                statuses_blob, quant_factors_blob
             ) VALUES (
                '', 'note', 'node', 4, 1, 1,
                0, ?1, 10, 40,
                ?2, ?3, ?4,
                ?5, ?6, ?7, ?8,
                ?9, NULL
             )",
            rusqlite::params![
                i64::MAX,
                rowids,
                bin_blob,
                active_mask,
                lifecycle_blob,
                valid_from_blob,
                valid_until_blob,
                created_at_blob,
                statuses_blob,
            ],
        )
        .unwrap();
        let chunk_id: i64 = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO _fathomdb_vector_row_loc(rowid, chunk_id, slot, created_at, status)
             VALUES (101, ?1, 0, 10, '')",
            rusqlite::params![chunk_id],
        )
        .unwrap();
    }

    let engine = Engine::open(&path, OpenOptions::default()).unwrap();
    assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);
    let report = engine.compact(64).unwrap();
    assert_eq!(
        report.vector_chunks_compacted, 1,
        "compact() must compact the 75%-dead packed vector chunk"
    );
    let second = engine.compact(64).unwrap();
    assert_eq!(second.vector_chunks_compacted, 0);
    engine.close().unwrap();
}

#[test]
fn activate_staged_source_atomic_cutover_and_supersede() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("staged_cutover.sqlite");
    let engine = Engine::open(&path, OpenOptions::default()).unwrap();

    // Enroll `chunk` as vector-indexed so activating an unembedded Pending chunk
    // with require_embedded=true fails closed with LifecycleRefused before relaxing.
    engine
        .configure_projections(
            &[ProjectionSpec {
                name: "chunk_vec".into(),
                roles: BTreeSet::from([ProjectionRole::Searchable]),
                fts: None,
                vector: Some(ProjectionVector {
                    embedder: None,
                    dense_readiness: None,
                    kinds: Some(vec!["chunk".into()]),
                }),
                source: None,
                entity_class: PropertyEntityClass::Node,
            }],
            &[],
        )
        .unwrap();

    // Write v1 Active parent + Active derived chunk and register dependency.
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "parent v1 alpha overview".into(),
                source_id: SourceId::new("src:v1").unwrap(),
                logical_id: Some("doc:v1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:doc:v1").unwrap(),
                    SourceVersionId::new("ver:v1").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "chunk".into(),
                body: "chunk v1 alpha detail".into(),
                source_id: SourceId::new("src:v1").unwrap(),
                logical_id: Some("chunk:v1:0".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev:chunk:v1:0").unwrap(),
                    SourceVersionId::new("ver:v1").unwrap(),
                    SourceRevisionId::new("rev:doc:v1").unwrap(),
                    SourceLocator::whole_body(),
                    // SHA-256("parent v1 alpha overview")
                    CanonicalHash::sha256(
                        "ab6fedb0fc42c8dc15082fd3ad022a5a00dbce3619f16e4c57116db19cee4629",
                    )
                    .unwrap(),
                ),
            }),
        ])
        .unwrap();
    engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("dep:v1:0", "rev:doc:v1", "rev:chunk:v1:0")
                .unwrap(),
        )
        .unwrap();

    // Stage v2 Pending parent + Pending derived chunk and register dependency.
    engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: "parent v2 beta replacement".into(),
                source_id: SourceId::new("src:v2").unwrap(),
                logical_id: Some("doc:v2".into()),
                state: InitialState::Pending,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:doc:v2").unwrap(),
                    SourceVersionId::new("ver:v2").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "chunk".into(),
                body: "chunk v2 beta detail".into(),
                source_id: SourceId::new("src:v2").unwrap(),
                logical_id: Some("chunk:v2:0".into()),
                state: InitialState::Pending,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev:chunk:v2:0").unwrap(),
                    SourceVersionId::new("ver:v2").unwrap(),
                    SourceRevisionId::new("rev:doc:v2").unwrap(),
                    SourceLocator::whole_body(),
                    // SHA-256("parent v2 beta replacement")
                    CanonicalHash::sha256(
                        "d5ebf3212dd7ed90d58afbd99da8bab6ea598411b39749d4bb1bb02af48f9eca",
                    )
                    .unwrap(),
                ),
            }),
        ])
        .unwrap();
    engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("dep:v2:0", "rev:doc:v2", "rev:chunk:v2:0")
                .unwrap(),
        )
        .unwrap();

    // Before cutover: v2 is Pending (invisible to default reads/search).
    assert!(read::get(&engine, "doc:v2", None).unwrap().is_none());
    assert!(read::get(&engine, "chunk:v2:0", None).unwrap().is_none());
    let pre_hits = engine.search("beta", SearchOptions::default()).unwrap();
    assert!(pre_hits.results.is_empty());

    // Default / explicit require_embedded=true refuses unembedded vector-enrolled staged chunk.
    let refused_op = ActivateStagedSourceV1::new("doc:v2", "rev:doc:v2")
        .unwrap()
        .with_supersede("doc:v1", "rev:doc:v1")
        .unwrap()
        .with_reason("sdk-cutover")
        .with_require_embedded(true);
    let refused = engine
        .actuate(
            ActuationBatchV1::new(
                "sdk-cutover-refused-unembedded",
                vec![ActuationOperationV1::ActivateStagedSource(refused_op)],
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(refused.outcome, ActuationOutcomeV1::Refused);
    assert_eq!(refused.refused_operation_index, Some(0));
    assert_eq!(refused.refused_field_path.as_deref(), Some("/operations/0/requireEmbedded"));
    assert!(
        refused.reason_codes.contains(&ActuationRefusalReasonV1::LifecycleRefused),
        "expected LifecycleRefused reason code, got {:?}",
        refused.reason_codes
    );

    // Atomic cutover succeeds when require_embedded=false.
    let op = ActivateStagedSourceV1::new("doc:v2", "rev:doc:v2")
        .unwrap()
        .with_supersede("doc:v1", "rev:doc:v1")
        .unwrap()
        .with_reason("sdk-cutover")
        .with_require_embedded(false);
    let receipt = engine
        .actuate(
            ActuationBatchV1::new(
                "sdk-cutover-op-1",
                vec![ActuationOperationV1::ActivateStagedSource(op)],
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        matches!(
            receipt.outcome,
            ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending
        ),
        "expected committed outcome, got {:?}",
        receipt.outcome
    );
    assert_eq!(receipt.affected_revision_ids, vec!["rev:doc:v2", "rev:doc:v1"]);

    // Post-cutover: v2 parent & chunk are Active; v1 parent is Superseded.
    let v2_parent = read::get(&engine, "doc:v2", None).unwrap().expect("doc:v2 must be Active");
    assert_eq!(v2_parent.body, "parent v2 beta replacement");
    let v2_chunk =
        read::get(&engine, "chunk:v2:0", None).unwrap().expect("chunk:v2:0 must be Active");
    assert_eq!(v2_chunk.body, "chunk v2 beta detail");
    assert!(read::get(&engine, "doc:v1", None).unwrap().is_none());
    let v1_hist = read::get(
        &engine,
        "doc:v1",
        Some(&ReadView { include_superseded: true, ..ReadView::default() }),
    )
    .unwrap()
    .expect("doc:v1 must remain visible under include_superseded");
    assert_eq!(v1_hist.body, "parent v1 alpha overview");

    let post_hits = engine.search("beta", SearchOptions::default()).unwrap();
    assert!(post_hits.results.iter().any(|h| h.body.contains("v2 beta")));
    engine.close().unwrap();
}

#[cfg(feature = "default-embedder")]
#[test]
fn active_only_churn_compact_with_default_embedder() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("active_only_embedder.sqlite");
    let engine = Engine::open(
        &path,
        OpenOptions::default()
            .with_default_embedder(true)
            .with_vector_retention(VectorRetentionMode::ActiveOnly),
    )
    .unwrap();
    assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);

    let initial: Vec<PreparedWrite> = (0..8)
        .map(|i| PreparedWrite::Node {
            kind: "note".into(),
            body: format!("initial active-only vector note number {i} for churn test"),
            source_id: SourceId::new(format!("src:init:{i}")).unwrap(),
            logical_id: Some(format!("note:{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect();
    engine.write(&initial).unwrap();
    engine.drain(30_000).unwrap();

    // Supersede 6 of 8 notes (>= 75% dead slots in the chunk) to trigger vector chunk compaction.
    let updates: Vec<PreparedWrite> = (0..6)
        .map(|i| PreparedWrite::Node {
            kind: "note".into(),
            body: format!("superseded replacement note number {i} fresh payload"),
            source_id: SourceId::new(format!("src:upd:{i}")).unwrap(),
            logical_id: Some(format!("note:{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        })
        .collect();
    engine.write(&updates).unwrap();
    engine.drain(30_000).unwrap();

    let report = engine.compact(64).unwrap();
    assert!(
        report.vector_chunks_compacted > 0,
        "expected vector_chunks_compacted > 0 after ActiveOnly churn, got {}",
        report.vector_chunks_compacted
    );
    engine.close().unwrap();
}
