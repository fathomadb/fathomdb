//! Slice 50 real-DB integration tests: compatible precomputed query vectors
//! without an embedding provider (`EmbedderChoice::None`), fail-closed boundary
//! validation, zero-mutation & backlog truthfulness, and frozen/evidence binding.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, RwLock};

use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity};
use fathomdb_engine::{
    set_slice41_sql_trace_enabled_for_test, take_slice41_sql_trace_for_test, ArtifactRevisionId,
    CeSearchOptions, CollapseOptions, DegradationReason, EmbedderChoice, EmbeddingReadinessState,
    Engine, EngineConfig, EngineError, EvidenceErrorReasonV1, EvidenceResolveManyItemV1,
    EvidenceResolveManyRequestV1, EvidenceResolveRequestV1, EvidenceSearchRequestV1,
    FrozenReadErrorReason, GraphArmOptions, InitialState, LifecycleState, PreparedWrite,
    ProjectionRole, ProjectionSpec, ProjectionVector, PropertyEntityClass, PropertyMap,
    PropertyValue, ProvenancedNodeV1, QueryVectorInput, QueryVectorRepresentation, ReadContextV1,
    ReadView, ScopePolicy, SearchFilter, SourceId, SourceVersionId, TestEmbedderChoice,
    WriteProvenanceV1,
};

static SQL_TRACE_GATE: RwLock<()> = RwLock::new(());
use rusqlite::Connection;
use sha2::{Digest, Sha256};

const DEFAULT_NAME: &str = "fathomdb-bge-small-en-v1.5";
const DEFAULT_REVISION: &str = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
const DEFAULT_DIM: u32 = 384;

/// Deterministic 384-d unit-normalized embedder carrying the default supported
/// profile identity so real-DB tests can exercise both `<256` uncentered and
/// `>=256` mean-pinned stores without requiring cached ONNX/Candle weights.
struct DeterministicDefaultCohortEmbedder;

impl DeterministicDefaultCohortEmbedder {
    fn embed_text_vec(text: &str) -> Vec<f32> {
        let mut out = vec![0.0_f32; DEFAULT_DIM as usize];
        // Build a smooth, anisotropic 384-d vector (so mean-centering is non-trivial)
        // seeded deterministically from tokens and the whole string.
        let mut base = Sha256::new();
        base.update(b"s50-det-v1\0");
        base.update(text.as_bytes());
        let seed: [u8; 32] = base.finalize().into();
        for (i, slot) in out.iter_mut().enumerate() {
            let b = seed[i % 32];
            let s = ((b as f64) / 255.0) * 0.4 + 0.1;
            *slot = s as f32;
        }
        for token in text.split_whitespace() {
            let h: [u8; 32] = Sha256::digest(token.as_bytes()).into();
            for j in 0..8 {
                let idx = (u16::from_le_bytes([h[j * 2], h[j * 2 + 1]]) as usize) % out.len();
                let delta = if (h[16 + j] & 1) == 0 { 1.5_f32 } else { -0.75_f32 };
                out[idx] += delta;
            }
        }
        let norm = out.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>().sqrt();
        for x in &mut out {
            *x = (f64::from(*x) / norm) as f32;
        }
        out
    }
}

impl Embedder for DeterministicDefaultCohortEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity {
            name: DEFAULT_NAME.to_string(),
            revision: DEFAULT_REVISION.to_string(),
            dimension: DEFAULT_DIM,
        }
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedderError> {
        Ok(Self::embed_text_vec(text))
    }
}

fn default_query_vector(values: Vec<f32>) -> QueryVectorInput {
    QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM, values)
}

fn unit_vec_384() -> Vec<f32> {
    let mut v = vec![0.0_f32; DEFAULT_DIM as usize];
    v[0] = 1.0;
    v
}

fn configure_group_projection(engine: &Engine) {
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "topic".to_string(),
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
                ProjectionSpec {
                    name: "body_vec".to_string(),
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: None,
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["note".to_string()]),
                    }),
                    source: None,
                    entity_class: PropertyEntityClass::Node,
                },
            ],
            &[],
        )
        .unwrap();
}

fn populate_provenanced_corpus(path: &Path, count: usize, quant_mode: &str) -> Vec<f32> {
    let engine = Engine::open_with_test_choice_for_test(
        path,
        TestEmbedderChoice::Caller(Arc::new(DeterministicDefaultCohortEmbedder)),
    )
    .unwrap()
    .engine;
    configure_group_projection(&engine);

    if quant_mode != "bin1_f32" {
        engine
            .execute_for_test(&format!(
                "UPDATE _fathomdb_embedder_profiles SET quant_mode = '{quant_mode}' WHERE profile = 'default'"
            ))
            .unwrap();
    }

    let mut writes = Vec::with_capacity(count);
    for i in 0..count {
        let topic = format!("group-{}", i % 7);
        let mut props = PropertyMap::new();
        props.insert("topic".to_string(), PropertyValue::String(topic));
        let body = if i % 11 == 0 {
            format!("obsidian glacier compass beacon entry {i} river navigation")
        } else if i % 5 == 0 {
            format!("alpine ridge lantern signal entry {i} compass map")
        } else {
            format!("cedar meadow journal archive entry {i} weather note")
        };
        writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "note".to_string(),
            body,
            logical_id: Some(format!("doc-{i}")),
            source_id: SourceId::new(format!("src-{}", i % 13)).unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: Some(props),
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new(format!("rev-doc-{i}-v1")).unwrap(),
                SourceVersionId::new(format!("sv-{i}")).unwrap(),
            ),
        }));
    }
    for chunk in writes.chunks(64) {
        engine.write(chunk).unwrap();
    }
    // Add one superseded version and one soft-deleted node to test ReadView exclusions.
    engine
        .write(&[PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "note".to_string(),
            body: "obsidian glacier compass beacon superseded replacement".to_string(),
            logical_id: Some("doc-0".to_string()),
            source_id: SourceId::new("src-0").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(100),
            valid_until: Some(4_000_000_000),
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev-doc-0-v2").unwrap(),
                SourceVersionId::new("sv-0-v2").unwrap(),
            ),
        })])
        .unwrap();
    engine.transition("doc-11", LifecycleState::Deleted, Some("cleanup".to_string())).unwrap();
    engine.erase_source("src-2").unwrap();
    engine.drain(60_000).unwrap();

    let query = "obsidian glacier compass";
    let captured = engine.embed_text(query).unwrap();
    engine.close().unwrap();
    captured
}

fn assert_results_equal(
    label: &str,
    left: &fathomdb_engine::SearchResult,
    right: &fathomdb_engine::SearchResult,
) {
    assert_eq!(left.results.len(), right.results.len(), "{label}: result count mismatch");
    assert_eq!(left.soft_fallback, right.soft_fallback, "{label}: soft_fallback mismatch");
    for (idx, (a, b)) in left.results.iter().zip(&right.results).enumerate() {
        assert_eq!(a.id, b.id, "{label}[{idx}]: id mismatch");
        assert_eq!(a.write_cursor, b.write_cursor, "{label}[{idx}]: write_cursor mismatch");
        assert_eq!(a.branch, b.branch, "{label}[{idx}]: branch mismatch");
        assert_eq!(
            a.score.to_bits(),
            b.score.to_bits(),
            "{label}[{idx}]: score bit mismatch ({} vs {})",
            a.score,
            b.score
        );
    }
}

#[test]
fn provider_capture_reopen_none_equality_uncentered_and_mean_pinned_both_quant_modes() {
    let _shared = SQL_TRACE_GATE.read().unwrap_or_else(|e| e.into_inner());
    let query = "obsidian glacier compass";
    let collapse = CollapseOptions::new("topic").unwrap().with_max_per_group(2).unwrap();
    let ce_default = CeSearchOptions::default();
    let graph_default = GraphArmOptions::default();
    let fixed_view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };

    for (count, expect_mean_pinned, quant_mode) in [
        (32_usize, false, "bin1_f32"),
        (32_usize, false, "bin1_sq8_f32"),
        (300_usize, true, "bin1_f32"),
        (300_usize, true, "bin1_sq8_f32"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("eq-{count}-{quant_mode}.sqlite"));
        let captured = populate_provenanced_corpus(&path, count, quant_mode);

        // Verify mean_vec pin state matches expectation.
        {
            let conn = Connection::open(&path).unwrap();
            let mean_present: bool = conn
                .query_row(
                    "SELECT mean_vec IS NOT NULL FROM _fathomdb_embedder_profiles WHERE profile='default'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                mean_present, expect_mean_pinned,
                "count={count} quant={quant_mode}: unexpected mean_vec pin state"
            );
        }

        // Baseline run with live provider attached.
        let baseline_engine = Engine::open_with_test_choice_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::new(DeterministicDefaultCohortEmbedder)),
        )
        .unwrap()
        .engine;
        let baseline_ord = baseline_engine
            .search_reranked_view_with_ce_options(
                query,
                None,
                0,
                false,
                0.3,
                0,
                true,
                &fixed_view,
                10,
                None,
                &graph_default,
                true,
                &ce_default,
                None,
            )
            .unwrap();
        let baseline_grouped = baseline_engine
            .search_reranked_view_with_ce_options(
                query,
                None,
                0,
                false,
                0.3,
                0,
                true,
                &fixed_view,
                10,
                None,
                &graph_default,
                true,
                &ce_default,
                Some(&collapse),
            )
            .unwrap();
        let baseline_ctx = baseline_engine
            .freeze_read_context(&ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap())
            .unwrap();
        let baseline_frozen = baseline_engine
            .search_frozen_with_ce_options(
                query,
                &baseline_ctx,
                0,
                false,
                0.3,
                0,
                true,
                10,
                None,
                &graph_default,
                true,
                &ce_default,
                None,
            )
            .unwrap();
        let baseline_ev = baseline_engine
            .search_with_evidence(
                &EvidenceSearchRequestV1::new(query.to_string(), baseline_ctx.clone())
                    .with_explain(true)
                    .with_hints(true)
                    .with_limit(10),
            )
            .unwrap();
        baseline_engine.close().unwrap();

        // Reopen with EmbedderChoice::None and supply the captured vector.
        let none_engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
        let qv = default_query_vector(captured.clone());

        let none_ord = none_engine
            .search_reranked_view_with_query_vector(
                query,
                None,
                0,
                false,
                0.3,
                0,
                true,
                &fixed_view,
                10,
                None,
                &graph_default,
                true,
                &ce_default,
                None,
                Some(&qv),
            )
            .unwrap();
        assert!(none_ord.degradations.is_empty(), "must emit zero EmbedderAbsent degradations");
        assert!(!none_ord.results.is_empty());
        assert!(
            none_ord.explanation.as_ref().unwrap().per_hit.iter().any(|p| p.vector_rank.is_some()),
            "count={count} quant={quant_mode}: vector arm must contribute non-vacuously"
        );
        assert_results_equal(&format!("ord-{count}-{quant_mode}"), &baseline_ord, &none_ord);
        let exp = none_ord.explanation.as_ref().unwrap();
        assert_eq!(
            exp.trace.embedder_id,
            format!("{DEFAULT_NAME}@{DEFAULT_REVISION} (dim={DEFAULT_DIM})")
        );
        // Verify deleted/erased/superseded exclusions hold identically.
        for hit in &none_ord.results {
            assert_ne!(hit.source_id.as_deref(), Some("src-2"));
            assert_ne!(hit.id.value, "doc-11");
        }

        let none_grouped = none_engine
            .search_reranked_view_with_query_vector(
                query,
                None,
                0,
                false,
                0.3,
                0,
                true,
                &fixed_view,
                10,
                None,
                &graph_default,
                true,
                &ce_default,
                Some(&collapse),
                Some(&qv),
            )
            .unwrap();
        assert!(none_grouped.degradations.is_empty());
        assert_results_equal(
            &format!("grouped-{count}-{quant_mode}"),
            &baseline_grouped,
            &none_grouped,
        );

        // Generic FrozenReadContextV1 minted on None engine works for frozen & evidence.
        let none_ctx = none_engine
            .freeze_read_context(&ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap())
            .unwrap();
        assert_eq!(none_ctx.token.len(), 492, "unscoped FrozenReadContextV1 wire size unchanged");

        let none_frozen = none_engine
            .search_frozen_with_query_vector(
                query,
                &none_ctx,
                0,
                false,
                0.3,
                0,
                true,
                10,
                None,
                &graph_default,
                true,
                &ce_default,
                None,
                Some(&qv),
            )
            .unwrap();
        assert!(none_frozen.degradations.is_empty());
        assert_results_equal(
            &format!("frozen-{count}-{quant_mode}"),
            &baseline_frozen,
            &none_frozen,
        );

        let none_ev = none_engine
            .search_with_evidence(
                &EvidenceSearchRequestV1::new(query.to_string(), none_ctx.clone())
                    .with_explain(true)
                    .with_hints(true)
                    .with_limit(10)
                    .with_query_vector(qv.clone()),
            )
            .unwrap();
        assert!(none_ev.search_result.degradations.is_empty());
        assert_results_equal(
            &format!("evidence-{count}-{quant_mode}"),
            &baseline_ev.search_result,
            &none_ev.search_result,
        );
        // Evidence resolves cleanly under the matching frozen context.
        for entry in &none_ev.evidence {
            let resolved = none_engine
                .resolve_evidence(&EvidenceResolveRequestV1 {
                    schema_version: 1,
                    evidence_ref: entry.evidence_ref.clone(),
                    context: none_ctx.clone(),
                })
                .unwrap();
            assert_eq!(resolved.artifact_revision_id, entry.artifact_revision_id);
        }

        // Ordinary search without query_vector on the SAME None handle still reports EmbedderAbsent.
        let plain_none = none_engine.search(query).unwrap();
        assert!(
            plain_none.degradations.iter().any(|d| d.reason == DegradationReason::EmbedderAbsent),
            "ordinary None search without query_vector must still report EmbedderAbsent"
        );

        none_engine.close().unwrap();
    }
}

#[cfg(feature = "slice30-observer")]
#[test]
fn slice30_observer_records_not_run_precomputed_query_vector_without_dispatch() {
    let _shared = SQL_TRACE_GATE.read().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("observer.sqlite");
    let captured = populate_provenanced_corpus(&path, 16, "bin1_f32");

    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    let qv = default_query_vector(captured);
    let view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };

    let guard = engine.begin_slice30_observation(256).unwrap();
    let _res = guard
        .with_operation(1, || {
            engine.search_reranked_view_with_query_vector(
                "obsidian glacier compass",
                None,
                0,
                false,
                0.3,
                0,
                false,
                &view,
                5,
                None,
                &GraphArmOptions::default(),
                false,
                &CeSearchOptions::default(),
                None,
                Some(&qv),
            )
        })
        .unwrap();
    let batch = guard.take();
    let dispatch_records: Vec<_> =
        batch.records.iter().filter(|r| r.phase == "query_embedding_dispatch_wall").collect();
    assert_eq!(dispatch_records.len(), 1, "expected exactly one reconciled observer record");
    assert_eq!(dispatch_records[0].status, "not_run");
    assert_eq!(
        dispatch_records[0].facts.get("reason").and_then(|v| v.as_str()),
        Some("precomputed_query_vector")
    );

    let frozen = engine
        .freeze_read_context(&ReadContextV1::new(view, SearchFilter::default()).unwrap())
        .unwrap();
    let _fres = guard
        .with_operation(2, || {
            engine.search_frozen_with_query_vector(
                "obsidian glacier compass",
                &frozen,
                0,
                false,
                0.3,
                0,
                false,
                5,
                None,
                &GraphArmOptions::default(),
                false,
                &CeSearchOptions::default(),
                None,
                Some(&qv),
            )
        })
        .unwrap();
    let frozen_batch = guard.take();
    let frozen_dispatch: Vec<_> = frozen_batch
        .records
        .iter()
        .filter(|r| r.phase == "query_embedding_dispatch_wall")
        .collect();
    assert_eq!(frozen_dispatch.len(), 1, "expected single reconciled observer record on frozen");
    assert_eq!(frozen_dispatch[0].status, "not_run");
    assert_eq!(
        frozen_dispatch[0].facts.get("reason").and_then(|v| v.as_str()),
        Some("precomputed_query_vector")
    );
    engine.close().unwrap();
}

#[test]
fn fail_closed_validation_refusals_perform_zero_vector_scans() {
    let _exclusive = SQL_TRACE_GATE.write().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("refusals.sqlite");
    let captured = populate_provenanced_corpus(&path, 16, "bin1_f32");

    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    let view = ReadView::default();
    let ce = CeSearchOptions::default();
    let graph = GraphArmOptions::default();

    let assert_zero_vector_scan = |sqls: &[String], label: &str| {
        for sql in sqls {
            assert!(
                !sql.contains("_fathomdb_vector_chunks")
                    && !sql.contains("_fathomdb_vector_chunk_sq8")
                    && !sql.contains("_fathomdb_vector_f32")
                    && !sql.contains("_fathomdb_vector_chunk_attrs"),
                "{label}: refusal must not scan vector tables, saw SQL: {sql}"
            );
        }
    };

    // Empty query with invalid query_vector -> WriteValidation.
    let bad_qv = default_query_vector(vec![0.0_f32; 384]);
    set_slice41_sql_trace_enabled_for_test(true);
    let _ = take_slice41_sql_trace_for_test();
    let err = engine
        .search_reranked_view_with_query_vector(
            "   ",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &view,
            5,
            None,
            &graph,
            false,
            &ce,
            None,
            Some(&bad_qv),
        )
        .unwrap_err();
    let trace = take_slice41_sql_trace_for_test();
    set_slice41_sql_trace_enabled_for_test(false);
    assert!(
        matches!(err, EngineError::WriteValidation { .. }),
        "expected WriteValidation, got {err:?}"
    );
    assert_zero_vector_scan(&trace, "empty query");

    let mut nan_v = unit_vec_384();
    nan_v[3] = f32::NAN;
    let mut inf_v = unit_vec_384();
    inf_v[3] = f32::INFINITY;
    let mut drift_v = unit_vec_384();
    drift_v[0] = 1.0005_f32;

    let invalid_cases: Vec<(&str, QueryVectorInput)> = vec![
        ("zero_norm", default_query_vector(vec![0.0_f32; 384])),
        ("nan", default_query_vector(nan_v)),
        ("inf", default_query_vector(inf_v)),
        ("norm_outside_tol", default_query_vector(drift_v)),
        ("short_len", default_query_vector(vec![1.0_f32; 16])),
        ("wrong_dim", QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, 768, captured.clone())),
        ("wrong_profile", default_query_vector(captured.clone()).with_profile("custom")),
        (
            "wrong_name",
            QueryVectorInput::new("other-model", DEFAULT_REVISION, DEFAULT_DIM, captured.clone()),
        ),
        (
            "wrong_rev",
            QueryVectorInput::new(DEFAULT_NAME, "deadbeef", DEFAULT_DIM, captured.clone()),
        ),
    ];

    for (label, input) in invalid_cases {
        set_slice41_sql_trace_enabled_for_test(true);
        let _ = take_slice41_sql_trace_for_test();
        let err = engine
            .search_reranked_view_with_query_vector(
                "obsidian",
                None,
                0,
                false,
                0.3,
                0,
                false,
                &view,
                5,
                None,
                &graph,
                false,
                &ce,
                None,
                Some(&input),
            )
            .unwrap_err();
        let trace = take_slice41_sql_trace_for_test();
        set_slice41_sql_trace_enabled_for_test(false);
        assert!(
            matches!(err, EngineError::InvalidArgument { .. }),
            "{label}: expected InvalidArgument, got {err:?}"
        );
        assert_zero_vector_scan(&trace, label);
    }

    engine.close().unwrap();

    // Unsupported historical cohort -> InvalidArgument before any vector scan even with matching label.
    struct LegacyHistoricalEmbedder;
    impl Embedder for LegacyHistoricalEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity {
                name: "legacy-embedder-v0".to_string(),
                revision: "rev-legacy".to_string(),
                dimension: DEFAULT_DIM,
            }
        }
        fn embed(&self, text: &str) -> Result<Vec<f32>, EmbedderError> {
            Ok(DeterministicDefaultCohortEmbedder::embed_text_vec(text))
        }
    }
    let hist_path = dir.path().join("historical-cohort.sqlite");
    {
        let e = Engine::open_with_test_choice_for_test(
            &hist_path,
            TestEmbedderChoice::Caller(Arc::new(LegacyHistoricalEmbedder)),
        )
        .unwrap()
        .engine;
        configure_group_projection(&e);
        e.write(&[PreparedWrite::Node {
            kind: "note".to_string(),
            body: "obsidian historical vector note".to_string(),
            source_id: SourceId::new("src-hist").unwrap(),
            logical_id: Some("hist-1".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();
        e.drain(30_000).unwrap();
        e.close().unwrap();
    }
    let hist_engine = Engine::open_with_choice(&hist_path, EmbedderChoice::None).unwrap().engine;
    let hist_qv =
        QueryVectorInput::new("legacy-embedder-v0", "rev-legacy", DEFAULT_DIM, captured.clone());
    set_slice41_sql_trace_enabled_for_test(true);
    let _ = take_slice41_sql_trace_for_test();
    let err = hist_engine
        .search_reranked_view_with_query_vector(
            "obsidian",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &view,
            5,
            None,
            &graph,
            false,
            &ce,
            None,
            Some(&hist_qv),
        )
        .unwrap_err();
    let trace = take_slice41_sql_trace_for_test();
    set_slice41_sql_trace_enabled_for_test(false);
    assert!(
        matches!(err, EngineError::InvalidArgument { .. }),
        "historical cohort must fail with InvalidArgument, got {err:?}"
    );
    assert_zero_vector_scan(&trace, "historical cohort");
    hist_engine.close().unwrap();
}

#[test]
fn corrupt_profile_mean_and_null_mean_above_threshold_return_storage_before_scan() {
    let _exclusive = SQL_TRACE_GATE.write().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corrupt-mean.sqlite");
    let captured = populate_provenanced_corpus(&path, 300, "bin1_f32");
    let qv = default_query_vector(captured);
    let view = ReadView::default();
    let ce = CeSearchOptions::default();
    let graph = GraphArmOptions::default();

    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;

    let assert_storage_no_scan = |engine: &Engine, label: &str| {
        set_slice41_sql_trace_enabled_for_test(true);
        let _ = take_slice41_sql_trace_for_test();
        let err = engine
            .search_reranked_view_with_query_vector(
                "obsidian",
                None,
                0,
                false,
                0.3,
                0,
                false,
                &view,
                5,
                None,
                &graph,
                false,
                &ce,
                None,
                Some(&qv),
            )
            .unwrap_err();
        let trace = take_slice41_sql_trace_for_test();
        set_slice41_sql_trace_enabled_for_test(false);
        assert!(matches!(err, EngineError::Storage), "{label}: expected Storage, got {err:?}");
        for sql in &trace {
            assert!(
                !sql.contains("_fathomdb_vector_chunks") && !sql.contains("_fathomdb_vector_f32"),
                "{label}: must fail before scanning vector tables, saw {sql}"
            );
        }
    };

    // 1. >= 256 rows with mean_vec IS NULL -> Storage.
    engine
        .execute_for_test(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = NULL WHERE profile = 'default'",
        )
        .unwrap();
    assert_storage_no_scan(&engine, "null mean at >= 256 rows");

    // 2. Corrupt mean_vec length -> Storage.
    engine
        .execute_for_test(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = X'01020304' WHERE profile = 'default'",
        )
        .unwrap();
    assert_storage_no_scan(&engine, "bad mean_vec length");

    // 3. Non-BLOB mean_vec -> Storage.
    engine
        .execute_for_test(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = 'not-a-blob' WHERE profile = 'default'",
        )
        .unwrap();
    assert_storage_no_scan(&engine, "non-blob mean_vec");

    // 4. Non-finite f32 inside mean_vec -> Storage.
    {
        let mut bad_mean = vec![0u8; DEFAULT_DIM as usize * 4];
        bad_mean[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        let hex: String = bad_mean.iter().map(|b| format!("{b:02x}")).collect();
        engine
            .execute_for_test(&format!(
                "UPDATE _fathomdb_embedder_profiles SET mean_vec = X'{hex}' WHERE profile = 'default'"
            ))
            .unwrap();
    }
    assert_storage_no_scan(&engine, "NaN mean_vec");

    // 5. Unknown quant_mode -> Storage.
    engine
        .execute_for_test(
            "UPDATE _fathomdb_embedder_profiles SET quant_mode = 'bogus_v9' WHERE profile = 'default'",
        )
        .unwrap();
    assert_storage_no_scan(&engine, "unknown quant_mode");

    // 6. Missing 'default' profile row -> Storage.
    engine
        .execute_for_test("DELETE FROM _fathomdb_embedder_profiles WHERE profile = 'default'")
        .unwrap();
    assert_storage_no_scan(&engine, "missing default profile row");

    engine.close().unwrap();
}

#[test]
fn zero_durable_mutation_and_preexisting_blocked_backlog_truthfulness() {
    let _shared = SQL_TRACE_GATE.read().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no-mutate-backlog.sqlite");
    let captured = populate_provenanced_corpus(&path, 20, "bin1_f32");

    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    // Create a pending dense backlog while opened with None.
    engine
        .write(&[PreparedWrite::Node {
            kind: "note".to_string(),
            body: "unembedded backlog entry obsidian glacier".to_string(),
            source_id: SourceId::new("src-backlog").unwrap(),
            logical_id: Some("doc-backlog".to_string()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .unwrap();

    let readiness_before = engine.read_embedding_readiness().unwrap();
    assert_eq!(readiness_before.state, EmbeddingReadinessState::Blocked);
    assert!(readiness_before.pending_count >= 1);

    let snapshot_state = |p: &Path| -> (i64, i64, String, Vec<u8>) {
        let conn = Connection::open(p).unwrap();
        let vis_gen: i64 = conn
            .query_row(
                "SELECT generation FROM _fathomdb_read_visibility_state WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let node_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM canonical_nodes", [], |r| r.get(0)).unwrap();
        let profile_meta: String = conn
            .query_row(
                "SELECT profile || '|' || name || '|' || revision || '|' || dimension || '|' || chunk_rows || '|' || quant_mode FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mean_blob: Vec<u8> = conn
            .query_row(
                "SELECT COALESCE(mean_vec, X'') FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        (vis_gen, node_count, profile_meta, mean_blob)
    };

    let before = snapshot_state(&path);
    let qv = default_query_vector(captured);

    // Run both successful and refused queries.
    let res = engine
        .search_reranked_view_with_query_vector(
            "obsidian glacier",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            10,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            None,
            Some(&qv),
        )
        .unwrap();
    assert!(!res.results.is_empty());

    let bad = default_query_vector(vec![0.0_f32; 384]);
    let _ = engine
        .search_reranked_view_with_query_vector(
            "obsidian glacier",
            None,
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            10,
            None,
            &GraphArmOptions::default(),
            false,
            &CeSearchOptions::default(),
            None,
            Some(&bad),
        )
        .unwrap_err();

    let after = snapshot_state(&path);
    assert_eq!(before, after, "precomputed query must cause zero durable mutation");

    let readiness_after = engine.read_embedding_readiness().unwrap();
    assert_eq!(readiness_after.state, EmbeddingReadinessState::Blocked);
    assert_eq!(readiness_after.pending_count, readiness_before.pending_count);
    engine.close().unwrap();
}

#[test]
fn frozen_reuse_trigger_bypass_tampering_evidence_binding_and_precedence() {
    let _shared = SQL_TRACE_GATE.read().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frozen-evidence-security.sqlite");
    let captured_a = populate_provenanced_corpus(&path, 270, "bin1_f32");
    let mut captured_b = captured_a.clone();
    // Single-bit flip in f32 component 0 (maintaining norm within 1e-4).
    captured_b[0] = f32::from_bits(captured_b[0].to_bits() ^ 1);

    let engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    let fixed_view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let read_ctx = ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap();
    let frozen = engine.freeze_read_context(&read_ctx).unwrap();
    assert_eq!(frozen.token.len(), 492);

    let qv_a = default_query_vector(captured_a.clone());
    let qv_b = default_query_vector(captured_b.clone());
    let ce = CeSearchOptions::default();
    let graph = GraphArmOptions::default();

    // Generic FrozenReadContextV1 reusable across ordinary & multiple distinct query_vectors.
    let _f0 = engine
        .search_frozen_with_query_vector(
            "obsidian", &frozen, 0, false, 0.3, 0, false, 5, None, &graph, false, &ce, None, None,
        )
        .unwrap();
    let _fa = engine
        .search_frozen_with_query_vector(
            "obsidian",
            &frozen,
            0,
            false,
            0.3,
            0,
            false,
            5,
            None,
            &graph,
            false,
            &ce,
            None,
            Some(&qv_a),
        )
        .unwrap();
    let _fb = engine
        .search_frozen_with_query_vector(
            "obsidian",
            &frozen,
            0,
            false,
            0.3,
            0,
            false,
            5,
            None,
            &graph,
            false,
            &ce,
            None,
            Some(&qv_b),
        )
        .unwrap();

    // Evidence tokens: ordinary vs qv_a vs qv_b (single-bit flip changes token & grouped witness!).
    let collapse = CollapseOptions::new("topic").unwrap().with_max_per_group(1).unwrap();
    let ev_plain = engine
        .search_with_evidence(
            &EvidenceSearchRequestV1::new("obsidian".into(), frozen.clone()).with_limit(5),
        )
        .unwrap();
    let mut req_a = EvidenceSearchRequestV1::new("obsidian".into(), frozen.clone())
        .with_limit(5)
        .with_query_vector(qv_a.clone());
    req_a.collapse = Some(collapse.clone());
    let ev_a = engine.search_with_evidence(&req_a).unwrap();

    let mut req_b = EvidenceSearchRequestV1::new("obsidian".into(), frozen.clone())
        .with_limit(5)
        .with_query_vector(qv_b.clone());
    req_b.collapse = Some(collapse);
    let ev_b = engine.search_with_evidence(&req_b).unwrap();

    assert!(!ev_plain.evidence.is_empty());
    assert!(!ev_a.evidence.is_empty());
    assert!(!ev_b.evidence.is_empty());
    assert!(ev_a.evidence[0].evidence_ref.as_str().len() <= 2048);
    // Single-bit vector flip changes token commitment and grouped sequence witness!
    assert_ne!(ev_a.evidence[0].evidence_ref, ev_b.evidence[0].evidence_ref);
    assert!(
        !ev_a
            .search_result
            .grouping
            .as_ref()
            .unwrap()
            .same_grouped_sequence(ev_b.search_result.grouping.as_ref().unwrap()),
        "single-bit query_vector flip must produce distinct grouped evidence sequence witness"
    );

    // Error precedence on forged frozen context:
    // search_frozen -> FrozenRead BEFORE invalid query_vector / empty query / bad limit.
    let mut forged = frozen.clone();
    forged.token.replace_range(forged.token.len() - 4.., "0000");
    let invalid_qv = default_query_vector(vec![0.0_f32; 384]);
    let frozen_err = engine
        .search_frozen_with_query_vector(
            "",
            &forged,
            0,
            false,
            0.3,
            0,
            false,
            0,
            None,
            &graph,
            false,
            &ce,
            None,
            Some(&invalid_qv),
        )
        .unwrap_err();
    assert!(
        matches!(frozen_err, EngineError::FrozenRead(_)),
        "search_frozen forged context must return FrozenRead first, got {frozen_err:?}"
    );

    // search_with_evidence: schema_version != 1 FIRST.
    let mut bad_ver = EvidenceSearchRequestV1::new("".into(), forged.clone())
        .with_limit(0)
        .with_query_vector(invalid_qv.clone());
    bad_ver.schema_version = 99;
    let ver_err = engine.search_with_evidence(&bad_ver).unwrap_err();
    assert!(
        matches!(
            ver_err,
            EngineError::Evidence(ref e)
                if e.reason == EvidenceErrorReasonV1::UnsupportedSchemaVersion
                    && e.field_path == "/schemaVersion"
        ),
        "expected UnsupportedSchemaVersion first, got {ver_err:?}"
    );

    // search_with_evidence: forged context -> Evidence(EvidenceUnavailable) BEFORE limit/query/query_vector.
    let forged_ev_req = EvidenceSearchRequestV1::new("".into(), forged)
        .with_limit(0)
        .with_query_vector(invalid_qv.clone());
    let forged_ev_err = engine.search_with_evidence(&forged_ev_req).unwrap_err();
    assert!(
        matches!(
            forged_ev_err,
            EngineError::Evidence(ref e) if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ),
        "search_with_evidence forged context must return EvidenceUnavailable first, got {forged_ev_err:?}"
    );

    // Raw-SQL trigger-bypass mutation of mean_vec (preserving global_struct_gen/nonce & triggers!):
    {
        let conn = Connection::open(&path).unwrap();
        let trigger_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='trigger' AND name='_fathomdb_read_visibility_ep_au'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mut mean_blob: Vec<u8> = conn
            .query_row(
                "SELECT mean_vec FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // Flip one finite float value in mean_vec.
        let v0 = f32::from_le_bytes(mean_blob[0..4].try_into().unwrap());
        mean_blob[0..4].copy_from_slice(&(v0 + 0.01_f32).to_le_bytes());

        conn.execute_batch("DROP TRIGGER _fathomdb_read_visibility_ep_au").unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = ?1 WHERE profile = 'default'",
            [mean_blob],
        )
        .unwrap();
        conn.execute_batch(&trigger_sql).unwrap();
    }

    // Old frozen context MUST detect raw-SQL trigger-bypass mean_vec tamper -> StateDrifted on search_frozen
    // (even when paired with invalid query_vector!).
    let drift_frozen_err = engine
        .search_frozen_with_query_vector(
            "",
            &frozen,
            0,
            false,
            0.3,
            0,
            false,
            0,
            None,
            &graph,
            false,
            &ce,
            None,
            Some(&invalid_qv),
        )
        .unwrap_err();
    assert!(
        matches!(
            drift_frozen_err,
            EngineError::FrozenRead(ref e) if e.reason == FrozenReadErrorReason::StateDrifted
        ),
        "raw-SQL trigger-bypass mean_vec tamper must fail search_frozen with StateDrifted, got {drift_frozen_err:?}"
    );

    // Old frozen context on search_with_evidence MUST fail with EvidenceUnavailable BEFORE invalid query_vector!
    let drift_ev_err = engine
        .search_with_evidence(
            &EvidenceSearchRequestV1::new("".into(), frozen.clone())
                .with_limit(0)
                .with_query_vector(invalid_qv),
        )
        .unwrap_err();
    assert!(
        matches!(
            drift_ev_err,
            EngineError::Evidence(ref e) if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ),
        "raw-SQL trigger-bypass mean_vec tamper must fail search_with_evidence with EvidenceUnavailable, got {drift_ev_err:?}"
    );

    // Mint a NEW frozen context with the SAME ReadContextV1 (same valid_as_of) after mean_vec tamper.
    // Ordinary evidence ref (no query_vector) still resolves; query_vector evidence ref MUST refuse
    // with EvidenceUnavailable (and resolve_evidence_many isolates per-slot refusal!).
    let fresh_frozen = engine.freeze_read_context(&read_ctx).unwrap();
    let single_refused = engine
        .resolve_evidence(&EvidenceResolveRequestV1 {
            schema_version: 1,
            evidence_ref: ev_a.evidence[0].evidence_ref.clone(),
            context: fresh_frozen.clone(),
        })
        .unwrap_err();
    assert!(
        matches!(
            single_refused,
            EngineError::Evidence(ref e) if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
        ),
        "stale profile_mean_commitment must refuse resolve_evidence with EvidenceUnavailable, got {single_refused:?}"
    );

    let many = engine
        .resolve_evidence_many(&EvidenceResolveManyRequestV1 {
            schema_version: 1,
            evidence_refs: vec![
                ev_plain.evidence[0].evidence_ref.clone(),
                ev_a.evidence[0].evidence_ref.clone(),
            ],
            context: fresh_frozen,
        })
        .unwrap();
    assert_eq!(many.len(), 2);
    assert!(
        matches!(many[0], EvidenceResolveManyItemV1::Resolved(_)),
        "ordinary evidence slot must still resolve"
    );
    assert!(
        matches!(
            many[1],
            EvidenceResolveManyItemV1::Refused(ref e)
                if e.reason == EvidenceErrorReasonV1::EvidenceUnavailable
                    && e.field_path == "/evidenceRefs/1"
        ),
        "query_vector slot with drifted mean_vec must refuse per-slot, got {:?}",
        many[1]
    );

    engine.close().unwrap();

    // Scoped FrozenReadContextV1 wire size stays 556 B.
    let scoped_dir = tempfile::tempdir().unwrap();
    let scoped_path = scoped_dir.path().join("scoped-size.sqlite");
    let scoped_engine = Engine::open_with_choice_and_config(
        &scoped_path,
        EmbedderChoice::None,
        EngineConfig::default()
            .with_scope_policy(ScopePolicy::read_write(["tenant-a"], "tenant-a")),
    )
    .unwrap()
    .engine;
    let scoped_frozen = scoped_engine
        .freeze_read_context(&ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap())
        .unwrap();
    assert_eq!(scoped_frozen.token.len(), 556, "scoped FrozenReadContextV1 wire size unchanged");
    scoped_engine.close().unwrap();
}

#[test]
fn representation_type_and_builders_work_cleanly() {
    let qv = QueryVectorInput::new(DEFAULT_NAME, DEFAULT_REVISION, DEFAULT_DIM, unit_vec_384())
        .with_profile("default")
        .with_representation(QueryVectorRepresentation::UncenteredNormalizedF32);
    assert_eq!(qv.profile, "default");
    assert_eq!(qv.representation.as_str(), "uncentered_normalized_f32");
    assert_eq!(
        QueryVectorRepresentation::from_str_opt("uncentered_normalized_f32"),
        Some(QueryVectorRepresentation::UncenteredNormalizedF32)
    );
}

#[cfg(feature = "default-embedder")]
#[test]
fn real_default_embedder_capture_matches_reopen_none_search_frozen_and_evidence() {
    let _shared = SQL_TRACE_GATE.read().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("real-bge-equality.sqlite");
    let query = "quantum entanglement photon measurement";
    let fixed_view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };

    let engine = Engine::open_with_choice(&path, EmbedderChoice::Default).unwrap().engine;
    configure_group_projection(&engine);
    let docs = [
        ("n1", "quantum entanglement between correlated photon pairs in optical interferometry"),
        ("n2", "sourdough bread fermentation schedule with wild yeast starter"),
        ("n3", "bell inequality violation measured using entangled photons and polarizers"),
        ("n4", "database write-ahead logging checkpoint durability and fsync semantics"),
    ];
    let writes: Vec<PreparedWrite> = docs
        .iter()
        .enumerate()
        .map(|(i, (id, body))| {
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "note".into(),
                body: (*body).into(),
                logical_id: Some((*id).into()),
                source_id: SourceId::new(format!("src-{i}")).unwrap(),
                state: InitialState::Active,
                reason: None,
                valid_from: Some(100),
                valid_until: Some(4_000_000_000),
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(format!("rev-{id}")).unwrap(),
                    SourceVersionId::new(format!("sv-{i}")).unwrap(),
                ),
            })
        })
        .collect();
    engine.write(&writes).unwrap();
    engine.drain(60_000).unwrap();

    let captured = engine.embed_text(query).unwrap();
    let ce = CeSearchOptions::default();
    let graph = GraphArmOptions::default();
    let base_ord = engine
        .search_reranked_view_with_ce_options(
            query,
            None,
            0,
            false,
            0.3,
            0,
            true,
            &fixed_view,
            10,
            None,
            &graph,
            true,
            &ce,
            None,
        )
        .unwrap();
    let base_ctx = engine
        .freeze_read_context(&ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap())
        .unwrap();
    let base_ev = engine
        .search_with_evidence(
            &EvidenceSearchRequestV1::new(query.into(), base_ctx).with_explain(true).with_limit(10),
        )
        .unwrap();
    engine.close().unwrap();

    let none_engine = Engine::open_with_choice(&path, EmbedderChoice::None).unwrap().engine;
    let qv = default_query_vector(captured);
    let none_ord = none_engine
        .search_reranked_view_with_query_vector(
            query,
            None,
            0,
            false,
            0.3,
            0,
            true,
            &fixed_view,
            10,
            None,
            &graph,
            true,
            &ce,
            None,
            Some(&qv),
        )
        .unwrap();
    assert!(none_ord.degradations.is_empty());
    assert!(
        none_ord.explanation.as_ref().unwrap().per_hit.iter().any(|p| p.vector_rank.is_some()),
        "dense vector arm must execute non-vacuously under EmbedderChoice::None"
    );
    assert_results_equal("real-bge-ord", &base_ord, &none_ord);

    let none_ctx = none_engine
        .freeze_read_context(&ReadContextV1::new(fixed_view, SearchFilter::default()).unwrap())
        .unwrap();
    let none_ev = none_engine
        .search_with_evidence(
            &EvidenceSearchRequestV1::new(query.into(), none_ctx)
                .with_explain(true)
                .with_limit(10)
                .with_query_vector(qv),
        )
        .unwrap();
    assert!(none_ev.search_result.degradations.is_empty());
    assert_results_equal("real-bge-ev", &base_ev.search_result, &none_ev.search_result);
    none_engine.close().unwrap();
}
