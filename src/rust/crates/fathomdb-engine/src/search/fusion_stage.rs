use super::fts_fast_path::{
    collect_edge_fts_candidates, collect_node_fts_candidates, count_dropped_edge_hits,
    hydrate_deferred_node_candidates, hydrate_deferred_text_identity, observe_slice30_guard,
    DeferredFusionHit, NodeFtsOutcome,
};
use super::graph_arm::{bfs_graph_arm_candidates, BfsGraphArmOutput};
use super::vector_arm::{
    detect_vector_soft_fallback, execute_vector_arm, historical_dense_incomplete, VectorArmOutput,
};
use super::{
    load_projection_cursor_for_search, FrozenQueryRuntime, SearchOriginCapture, SearchReaderError,
    SearchReaderWork,
};
use crate::dependency_closure;
use crate::errors::EngineError;
use crate::filter::{validate_filter_attributes_on_snapshot, SearchFilter};
use crate::frozen_read::{self, FrozenReadBinding, FrozenReadError, FrozenReadErrorReason};
use crate::fusion::{
    apply_recency_reweight_ranked, apply_recency_reweight_records,
    apply_record_importance_reweight, apply_record_importance_reweight_records,
    build_importance_confidence_maps, build_importance_confidence_maps_records, fuse_records,
    fuse_rrf, fuse_three_arms, FusionHit, FusionOwnership, RecordKey,
};
use crate::graph_expand::{search_expand_on_snapshot, SearchExpandResult};
use crate::projection_generation::{
    self, ProjectionGenerationOriginV1, ProjectionReadinessV1, ProjectionRuntimeStateV1,
};
use crate::query_vector::{validate_snapshot_profile_and_mean, CanonicalQueryVector};
use crate::reader_transaction::begin_attributed_reader_tx;
use crate::rerank::{
    try_rerank_observed, try_rerank_ranked, try_rerank_ranked_with_cache, CeQueryContext,
    CeScoreCache,
};
use crate::search_types::{
    validate_search_result_limit, ArmDegradation, Explanation, GraphArmOptions, GraphArmSeedSource,
    GraphFrontierStats, GraphSeedMode, PerHitExplain, QueryTrace, SearchHit, SoftFallback,
    SoftFallbackBranch, StructuralDegradationCodeV1, StructuralInclusionStateV1,
    StructuralInclusionV1, StructuralLifecycleStateV1, StructuralProjectionOriginV1,
};
use crate::snippet::{SnippetOptions, SnippetV1};
use crate::snippet_query::{snippets_for_hits, FtsRows, SnippetQueryError};
use crate::structural_state::structural_dependency_state;
use crate::temporal::ReadView;
#[cfg(any(test, feature = "test-hooks"))]
use crate::test_hooks::{frozen_after_validation_hook, reader_search_hook};
use crate::vector_spans::scored_extent;
use crate::wal_attribution::WalAttributionCollector;
use fathomdb_query::{compile_text_query_with, CompiledQuery, StopWordSet};
use rusqlite::{Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub(crate) struct NoEvidenceCapture;

// Ordinary search retains a zero-sized capture strategy: evidence state and
// provenance collection are absent unless the explicit evidence operation is used.
const _: () = assert!(std::mem::size_of::<NoEvidenceCapture>() == 0);

impl SearchOriginCapture for NoEvidenceCapture {
    type Output = (
        u64,
        Option<SoftFallback>,
        Vec<SearchHit>,
        GraphFrontierStats,
        Option<Explanation>,
        Option<SearchExpandResult>,
        Vec<ArmDegradation>,
        Option<Vec<SnippetV1>>,
        Option<crate::ce_observation::CeObservations>,
        Option<crate::collapse::GroupingDiagnostics>,
    );

    fn finish(
        self,
        _connection: &Connection,
        _scope: &crate::scope::ScopePredicate,
        cursor: u64,
        soft_fallback: Option<SoftFallback>,
        results: Vec<FusionHit>,
        graph_stats: GraphFrontierStats,
        explanation: Option<Explanation>,
        _contributions: Option<Vec<crate::evidence::EvidenceContributionV1>>,
        expanded: Option<SearchExpandResult>,
        degradations: Vec<ArmDegradation>,
        snippets: Option<Vec<SnippetV1>>,
        ce_observations: Option<crate::ce_observation::CeObservations>,
        grouping: Option<crate::collapse::GroupingDiagnostics>,
    ) -> Result<Self::Output, SearchReaderError> {
        Ok((
            cursor,
            soft_fallback,
            results.into_iter().map(|hit| hit.hit).collect(),
            graph_stats,
            explanation,
            expanded,
            degradations,
            snippets,
            ce_observations,
            grouping,
        ))
    }
}

fn structural_lifecycle_state(
    tx: &Connection,
    hit: &FusionHit,
) -> rusqlite::Result<StructuralLifecycleStateV1> {
    match hit.ownership {
        FusionOwnership::CanonicalEdge => return Ok(StructuralLifecycleStateV1::EdgeValid),
        FusionOwnership::OwnerlessNodeFts { .. } => {
            return Err(rusqlite::Error::QueryReturnedNoRows)
        }
        FusionOwnership::CanonicalNode => {}
    }
    let cursor = i64::try_from(hit.write_cursor).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let state: String = tx
        .prepare_cached("SELECT state FROM canonical_nodes WHERE write_cursor=?1")?
        .query_row([cursor], |row| row.get(0))?;
    match state.as_str() {
        "pending" => Ok(StructuralLifecycleStateV1::NodePending),
        "active" => Ok(StructuralLifecycleStateV1::NodeActive),
        "deleted" => Ok(StructuralLifecycleStateV1::NodeDeleted),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

fn structural_for_hit(
    tx: &Connection,
    h: &FusionHit,
    soft_fallback: &Option<SoftFallback>,
    projection_status: Option<&crate::projection_generation::ProjectionGenerationStatusV1>,
    graph_bound: bool,
    edge_now: i64,
) -> rusqlite::Result<StructuralInclusionV1> {
    let projection_origin = match h.branch {
        SoftFallbackBranch::Vector => StructuralProjectionOriginV1::CurrentDenseGeneration,
        SoftFallbackBranch::GraphArm => StructuralProjectionOriginV1::GraphTraversal,
        SoftFallbackBranch::Text | SoftFallbackBranch::TextEdge => {
            StructuralProjectionOriginV1::SynchronousBodyFts
        }
    };
    let lifecycle_state = structural_lifecycle_state(tx, h)?;
    let mut degradation_codes = match (&soft_fallback, h.branch) {
        (Some(_), SoftFallbackBranch::Text) => {
            vec![StructuralDegradationCodeV1::SoftFallbackText]
        }
        (Some(_), SoftFallbackBranch::TextEdge) => {
            vec![StructuralDegradationCodeV1::SoftFallbackTextEdge]
        }
        _ => Vec::new(),
    };
    if let Some(status) = projection_status {
        let code = if status.origin == ProjectionGenerationOriginV1::LegacyUnverified {
            Some(StructuralDegradationCodeV1::ProjectionLegacyUnverified)
        } else {
            match status.readiness {
                ProjectionReadinessV1::Blocked => {
                    Some(StructuralDegradationCodeV1::ProjectionBlocked)
                }
                _ => None,
            }
        };
        if let Some(code) = code {
            degradation_codes.push(code);
        }
    }
    if graph_bound {
        degradation_codes.push(StructuralDegradationCodeV1::GraphBoundReached);
    }
    degradation_codes.sort_unstable();
    degradation_codes.dedup();
    Ok(StructuralInclusionV1 {
        schema_version: 1,
        inclusion_state: if degradation_codes.is_empty() {
            StructuralInclusionStateV1::Included
        } else {
            StructuralInclusionStateV1::Degraded
        },
        projection_origin,
        dependency_state: structural_dependency_state(tx, h.write_cursor, edge_now)?,
        lifecycle_state,
        degradation_codes,
    })
}

#[cfg(test)]
fn rank_probe_arm(hits: impl IntoIterator<Item = (RecordKey, f64)>) -> Vec<serde_json::Value> {
    hits.into_iter()
        .enumerate()
        .map(|(index, (key, raw))| {
            let identity = match key {
                RecordKey::CanonicalNode(cursor) => serde_json::json!(["node", cursor]),
                RecordKey::CanonicalEdge(cursor) => serde_json::json!(["edge", cursor]),
                RecordKey::OwnerlessNodeFts(rowid) => {
                    serde_json::json!(["ownerless_node_fts", rowid])
                }
            };
            serde_json::json!([index + 1, identity, raw.to_bits()])
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn read_search_work_in_tx<C: SearchOriginCapture>(
    reader: &mut Connection,
    default_scope_cache: &mut crate::scope::DefaultScopeCache,
    work: SearchReaderWork,
    capture: C,
    scope_predicate: &crate::scope::ScopePredicate,
    stop_words: &StopWordSet,
    status_cache: &projection_generation::ProjectionGenerationStatusCache,
    status_slot: projection_generation::StatusCacheConnectionSlot,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> Result<C::Output, SearchReaderError> {
    #[cfg(any(test, feature = "slice30-observer"))]
    let _scope = crate::slice30_observer::enter_token(attribution, work.slice30_owner.clone());
    read_search_in_tx(
        reader,
        default_scope_cache,
        work.compiled.as_ref(),
        work.query_vector.as_deref(),
        work.precomputed_query_vector.as_deref(),
        work.result_limit,
        work.candidate_limit,
        work.direct_text_candidate_limit,
        work.filter.as_deref(),
        work.recency_enabled,
        work.importance_enabled,
        work.vector_stage_only,
        &work.raw_query,
        work.rerank_depth,
        work.use_graph_arm,
        work.alpha,
        work.pool_n,
        work.explain,
        work.projection_runtime_state,
        work.view,
        work.frozen_binding.as_deref(),
        work.frozen_query_runtime.as_deref(),
        work.expand_depth,
        scope_predicate,
        stop_words,
        work.snippet.as_ref(),
        work.graph_options.as_deref(),
        work.ce_options.as_deref(),
        work.collapse.as_ref(),
        status_cache,
        status_slot,
        attribution,
        worker_idx,
        capture,
    )
}

#[allow(clippy::too_many_arguments)]
fn read_search_in_tx<C: SearchOriginCapture>(
    reader: &mut Connection,
    default_scope_cache: &mut crate::scope::DefaultScopeCache,
    compiled: Option<&CompiledQuery>,
    query_vector: Option<&[f32]>,
    precomputed_query_vector: Option<&CanonicalQueryVector>,
    final_limit: usize,
    candidate_limit: usize,
    direct_text_candidate_limit: Option<usize>,
    filter: Option<&SearchFilter>,
    recency_enabled: bool,
    importance_enabled: bool,
    vector_stage_only: bool,
    raw_query: &str,
    rerank_depth: usize,
    use_graph_arm: bool,
    alpha: f64,
    pool_n: usize,
    explain: bool,
    projection_runtime_state: ProjectionRuntimeStateV1,
    view: ReadView,
    frozen_binding: Option<&FrozenReadBinding>,
    frozen_query_runtime: Option<&FrozenQueryRuntime>,
    expand_depth: Option<u32>,
    scope: &crate::scope::ScopePredicate,
    stop_words: &StopWordSet,
    snippet: Option<&SnippetOptions>,
    graph_options: Option<&GraphArmOptions>,
    ce_options: Option<&crate::ce_observation::CeSearchOptions>,
    collapse: Option<&crate::collapse::CollapseOptions>,
    status_cache: &projection_generation::ProjectionGenerationStatusCache,
    status_slot: projection_generation::StatusCacheConnectionSlot,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
    mut capture: C,
) -> Result<C::Output, SearchReaderError> {
    let view = view.freeze();
    let now_param = view.now_param();
    #[cfg(any(test, feature = "test-hooks"))]
    reader_search_hook::fire(attribution);
    #[cfg(any(test, feature = "slice30-observer"))]
    let observation = crate::slice30_observer::span("reader_transaction");
    let observed_epoch = explain
        .then(|| status_cache.snapshot_epoch())
        .transpose()
        .map_err(SearchReaderError::Evidence)?;
    // Snapshot the monotonic visibility floor strictly BEFORE acquiring the SQLite
    // WAL read mark so concurrent readers opening valid older WAL snapshots across
    // advancing generations never trip a false regression, while any true rollback
    // (where a commit observed before `tx` started is no longer visible in `tx`)
    // still fails closed with `StateUnavailable`.
    let floor_before_tx = frozen_query_runtime
        .as_ref()
        .map(|runtime| runtime.observed_generation.load(Ordering::Acquire));
    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)?;
    if let Some(expected) = frozen_binding {
        let runtime = frozen_query_runtime.as_ref().ok_or_else(|| {
            SearchReaderError::FrozenRead(FrozenReadError {
                reason: FrozenReadErrorReason::StateUnavailable,
                field_path: "/token".to_string(),
            })
        })?;
        let surface = if use_graph_arm || expand_depth.is_some() {
            frozen_read::ReadSurface::GraphOrEdge
        } else {
            frozen_read::ReadSurface::SearchNoGraph
        };
        let generation =
            frozen_read::validate_snapshot(&tx, &runtime.context, expected, scope, surface)
                .map_err(SearchReaderError::FrozenRead)?;
        let floor = floor_before_tx.unwrap_or(0);
        runtime.observed_generation.fetch_max(generation, Ordering::AcqRel);
        if generation < floor {
            return Err(SearchReaderError::FrozenRead(FrozenReadError {
                reason: FrozenReadErrorReason::StateUnavailable,
                field_path: "/token".to_string(),
            }));
        }
        #[cfg(any(test, feature = "test-hooks"))]
        frozen_after_validation_hook::fire(attribution);
    }
    let mut degradations = Vec::new();
    let owned_compiled;
    let owned_query_vector;
    let validated_precomputed = if let Some(runtime) = frozen_query_runtime {
        validate_search_result_limit(final_limit)
            .map_err(|error| SearchReaderError::InvalidArgument(error.to_string()))?;
        if expand_depth.is_some_and(|depth| depth > 3) {
            return Err(SearchReaderError::InvalidArgument(format!(
                "traversal depth {} exceeds the SDK ceiling of 3",
                expand_depth.unwrap_or_default()
            )));
        }
        let max_ranking_control = u32::MAX as usize;
        if rerank_depth > max_ranking_control {
            return Err(SearchReaderError::InvalidArgument(format!(
                "rerank_depth {rerank_depth} exceeds the u32 maximum"
            )));
        }
        if pool_n > max_ranking_control {
            return Err(SearchReaderError::InvalidArgument(format!(
                "pool_n {pool_n} exceeds the u32 maximum"
            )));
        }
        if !alpha.is_finite() {
            return Err(SearchReaderError::InvalidArgument(
                "alpha must be a finite number".to_string(),
            ));
        }
        if let Some(opts) = graph_options {
            opts.validate().map_err(|error| match error {
                EngineError::InvalidArgument { msg } => SearchReaderError::InvalidArgument(msg),
                EngineError::InvalidFilter { reason } => SearchReaderError::InvalidFilter(reason),
                other => SearchReaderError::Evidence(other),
            })?;
        }
        if raw_query.trim().is_empty() || raw_query.as_bytes().contains(&0) {
            return Err(SearchReaderError::WriteValidation {
                field: Some("query"),
                reason: "empty_or_whitespace",
            });
        }
        let _ = runtime;
        precomputed_query_vector
            .map(|canonical| {
                validate_snapshot_profile_and_mean(&tx, canonical)
                    .map(|profile| (canonical, profile))
            })
            .transpose()
            .map_err(|err| match err {
                EngineError::InvalidArgument { msg } => SearchReaderError::InvalidArgument(msg),
                other => SearchReaderError::Evidence(other),
            })?
    } else {
        precomputed_query_vector
            .map(|canonical| {
                validate_snapshot_profile_and_mean(&tx, canonical)
                    .map(|profile| (canonical, profile))
            })
            .transpose()
            .map_err(|err| match err {
                EngineError::InvalidArgument { msg } => SearchReaderError::InvalidArgument(msg),
                other => SearchReaderError::Evidence(other),
            })?
    };
    if let Some((canonical, profile)) = validated_precomputed.as_ref() {
        capture.record_query_vector_binding(canonical.vector_hash(), profile.profile_mean_hash);
    }
    let nodes_reachable =
        filter.is_none_or(|filter| filter.source_type.as_deref() != Some("edge_fact"));
    let edges_reachable = filter.is_none_or(|filter| {
        filter.attributes.is_empty()
            && filter.property_predicates.is_empty()
            && filter.source_type.as_deref().is_none_or(|source_type| source_type == "edge_fact")
    });
    let grouping_declarations = collapse
        .map(|options| {
            options.validate_view(&view.view)?;
            crate::collapse::keys::Declarations::load(
                &tx,
                options,
                nodes_reachable,
                edges_reachable,
            )
        })
        .transpose()
        .map_err(SearchReaderError::Evidence)?;
    if let Some(filter) = filter {
        validate_filter_attributes_on_snapshot(&tx, filter)?;
    }
    let stage_clock = crate::search_types::StageClock::new(explain);
    let tx_mark = stage_clock.start();
    let mut timings = crate::search_types::QueryTimings::default();
    let (compiled, query_vector) = if let Some(runtime) = frozen_query_runtime {
        owned_compiled = compile_text_query_with(raw_query, stop_words);
        if let Some((canonical, _)) = validated_precomputed.as_ref() {
            (&owned_compiled, Some(canonical.values()))
        } else {
            let embed_mark = stage_clock.start();
            let (embedded, queue_wait) = crate::embedding::search_query_vector_with_wait(
                &runtime.embed_dispatch,
                raw_query,
                &mut degradations,
            )
            .map_err(SearchReaderError::Evidence)?;
            owned_query_vector = embedded;
            let embed_total_ms = crate::search_types::StageClock::elapsed_ms(embed_mark);
            let embed_wait_ms = queue_wait.as_secs_f64() * 1000.0;
            timings.embed_wait_ms = embed_wait_ms.min(embed_total_ms);
            timings.embed_compute_ms = (embed_total_ms - timings.embed_wait_ms).max(0.0);
            (&owned_compiled, owned_query_vector.as_deref())
        }
    } else {
        (
            compiled.ok_or_else(|| SearchReaderError::Sqlite(rusqlite::Error::InvalidQuery))?,
            validated_precomputed
                .as_ref()
                .map(|(canonical, _)| canonical.values())
                .or(query_vector),
        )
    };
    let validated_embedder_id = validated_precomputed.as_ref().map(|(_, profile)| {
        format!(
            "{}@{} (dim={})",
            profile.identity.name, profile.identity.revision, profile.identity.dimension
        )
    });
    let cursor = load_projection_cursor_for_search(&tx)?;
    #[cfg(test)]
    let rank_probe = crate::slice30_observer::rank_probe_route();
    #[cfg(any(test, feature = "slice30-observer"))]
    if crate::slice30_observer::is_recording() {
        let observation = crate::slice30_observer::span("observer_snapshot_capture");
        let authority = frozen_read::slice30_authority_for_test(&tx);
        observation.snapshot_result(&authority, &view, cursor);
    }
    let has_source_dependencies = dependency_closure::has_source_dependencies(&tx, scope)?;
    let history_incomplete = if (view.view.include_superseded || view.view.include_inactive)
        && direct_text_candidate_limit.is_none()
    {
        if query_vector.is_none() {
            true
        } else if view.view.include_superseded
            && crate::vector_storage::vector_retention_mode_on_conn(&tx)?
                == crate::runtime_configuration::VectorRetentionMode::ActiveOnly
        {
            // O(1) short-circuit under ActiveOnly: superseded vectors are retired inline,
            // so historical dense recall always degrades cleanly to lexical + SoftFallback.
            true
        } else {
            historical_dense_incomplete(&tx, scope, view)?
        }
    } else {
        false
    };
    let vector_eligibility_degraded = observe_slice30_guard(
        "vector_arm_requires_fallback",
        "history_incomplete",
        true,
        history_incomplete,
    ) || observe_slice30_guard(
        "vector_arm_requires_fallback",
        "vector_unavailable",
        false,
        query_vector.is_some(),
    ) && dependency_closure::vector_arm_requires_fallback(
        &tx,
        has_source_dependencies,
        view.view.include_superseded,
        view.view.include_inactive,
        view.view.include_out_of_window,
        view.edge_now(),
        scope,
    )?;
    // When `vector_arm_requires_fallback` already executed on this snapshot for
    // the exact `(scope, view)` tuple and returned `false`, every registered
    // source dependency in `scope` is verified eligible with zero active
    // barriers, so per-row correlated dependency subqueries are provably true.
    let all_dependencies_eligible_in_scope = !has_source_dependencies
        || (!history_incomplete && query_vector.is_some() && !vector_eligibility_degraded);
    let read_dependency_eligibility = |alias: &str, now_idx: usize| {
        if !all_dependencies_eligible_in_scope {
            dependency_closure::read_eligibility_sql(
                alias,
                view.view.include_superseded,
                view.view.include_inactive,
                view.view.include_out_of_window,
                now_idx,
            )
        } else {
            String::new()
        }
    };
    let capture_contributions = capture.requires_contributions();
    let track_contributions = explain || capture_contributions;
    // Per-connection `(data_version, total_changes)`-cached probe reused by both
    // the `vec0` Phase-1 unscoped fast path and FTS deferred identity hydration.
    // Gated behind cheap booleans (`is_unscoped && filter.is_none() && query_vector.is_some()`)
    // and fail-closed on any SQLite error.
    let store_only_default_scope =
        if scope.is_unscoped() && filter.is_none() && query_vector.is_some() {
            default_scope_cache.is_only_default_scope(&tx).unwrap_or(false)
        } else {
            false
        };
    if let (Some(options), Some(declarations)) = (collapse, grouping_declarations.as_ref()) {
        let mut grouped = crate::collapse::query::run(
            &tx,
            &crate::collapse::sources::LexicalInput {
                expression: &compiled.match_expression,
                filter,
                view,
                scope,
                options,
            },
            declarations,
            raw_query,
            if vector_eligibility_degraded { None } else { query_vector },
            final_limit,
            rerank_depth,
            pool_n,
            alpha,
            ce_options,
            recency_enabled,
            importance_enabled,
            track_contributions,
            explain,
        )?;
        let vector_retained = grouped
            .grouping
            .sources
            .iter()
            .find(|source| source.source == "vector")
            .map_or(0, |source| source.retained_candidates);
        let text_retained = grouped
            .grouping
            .stages
            .iter()
            .find(|stage| stage.stage == "text_merge")
            .map_or(0, |stage| stage.retained);
        let has_vector_kinds = if query_vector.is_some() && vector_retained == 0 {
            tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_kinds LIMIT 1)")?
                .query_row([], |row| row.get::<_, bool>(0))?
        } else {
            true
        };
        let soft_fallback = detect_vector_soft_fallback(
            &tx,
            compiled,
            query_vector,
            vector_eligibility_degraded,
            vector_retained > 0,
            has_vector_kinds,
            view.view.include_superseded,
            view.view.include_inactive,
            scope,
        )?;
        let projection_status = observed_epoch
            .map(|epoch| {
                status_cache
                    .get_or_compute(
                        &tx,
                        status_slot,
                        epoch,
                        scope,
                        projection_runtime_state,
                        view.edge_now(),
                        false,
                    )
                    .map(|(status, _)| status)
            })
            .transpose()
            .map_err(SearchReaderError::Evidence)?;
        let explanation = if explain {
            grouped
                .ledger
                .reserve(grouped.hits.len() * (std::mem::size_of::<PerHitExplain>() + 256))
                .map_err(SearchReaderError::Evidence)?;
            let contributions = grouped
                .contributions
                .as_ref()
                .ok_or_else(|| SearchReaderError::Evidence(crate::errors::EngineError::Storage))?;
            let per_hit = grouped
                .hits
                .iter()
                .zip(contributions)
                .zip(&grouped.vector_cosines)
                .map(|((hit, contribution), cosine)| {
                    Ok(PerHitExplain {
                        id: hit.write_cursor,
                        arm: hit.branch,
                        vector_rank: contribution.vector_rank,
                        text_rank: contribution.text_rank,
                        graph_rank: None,
                        fused_score: contribution.fused_score,
                        ce_score: hit.ce_score,
                        blended: hit.score,
                        importance: contribution.importance,
                        confidence: contribution.confidence,
                        graph_seed_source: None,
                        graph_hop_depth: None,
                        vector_cosine: *cosine,
                        structural: structural_for_hit(
                            &tx,
                            hit,
                            &soft_fallback,
                            projection_status.as_ref(),
                            false,
                            view.edge_now(),
                        )?,
                    })
                })
                .collect::<rusqlite::Result<Vec<_>>>()?;
            timings.total_tx_ms = crate::search_types::StageClock::elapsed_ms(tx_mark);
            Some(Explanation {
                trace: QueryTrace {
                    query_chars: raw_query.chars().count() as u32,
                    k: final_limit as u32,
                    rerank_depth: rerank_depth as u32,
                    pool_n: pool_n as u32,
                    alpha,
                    use_graph_arm: false,
                    recency: recency_enabled,
                    embedder_id: validated_embedder_id.clone().unwrap_or_default(),
                    ce_active: per_hit.iter().any(|hit| hit.ce_score.is_some()),
                    vector_hits: vector_retained,
                    text_hits: text_retained,
                    graph_hits: 0,
                    dropped_edge_hits: 0,
                    stop_words_sha256: stop_words.sha256().to_string(),
                    timings_ms: Some(timings),
                    graph_frontier: None,
                },
                per_hit,
                correlation_id: String::new(),
            })
        } else {
            None
        };
        let snippets=snippet.map(|options| {
            // The grouped path has already fixed final physical membership. Only final text owners get FTS point rows.
            let per_hit_snippet_bytes = std::mem::size_of::<SnippetV1>()
                .checked_add(std::mem::size_of::<(RecordKey, (crate::snippet_query::FtsTable, i64))>())
                .and_then(|bytes| bytes.checked_add(256))
                .ok_or_else(|| SearchReaderError::Evidence(crate::collapse::bound_error()))?;
            let snippet_reserve = grouped
                .hits
                .len()
                .checked_mul(per_hit_snippet_bytes)
                .ok_or_else(|| SearchReaderError::Evidence(crate::collapse::bound_error()))?;
            grouped.ledger.reserve(snippet_reserve).map_err(SearchReaderError::Evidence)?;
            let mut rows=FtsRows::with_capacity(grouped.hits.len());
            for hit in &grouped.hits {
                let entry=match hit.ownership {
                    FusionOwnership::CanonicalNode=>tx.query_row("SELECT rowid FROM search_index WHERE write_cursor=?1 AND body IS ?2 AND kind IS ?3 ORDER BY rowid LIMIT 1",rusqlite::params![hit.write_cursor,&hit.body,&hit.kind],|row|row.get::<_,i64>(0)).optional()?.map(|row|(crate::snippet_query::FtsTable::Nodes,row)),
                    FusionOwnership::CanonicalEdge=>tx.query_row("SELECT rowid FROM search_index_edges WHERE write_cursor=?1 ORDER BY rowid LIMIT 1",[hit.write_cursor],|row|row.get::<_,i64>(0)).optional()?.map(|row|(crate::snippet_query::FtsTable::Edges,row)),
                    FusionOwnership::OwnerlessNodeFts{rowid}=>Some((crate::snippet_query::FtsTable::Nodes,rowid)),
                };
                if let Some(entry)=entry {rows.insert(hit.key(),entry);}
            }
            let mut snippets = snippets_for_hits(
                &tx,
                &grouped.hits,
                &rows,
                &compiled.match_expression,
                &compiled.terms,
                options,
                Some(&grouped.ledger),
            )
            .map_err(|err| match err {
                SnippetQueryError::Sqlite(e) => SearchReaderError::Sqlite(e),
                SnippetQueryError::Bound(e) => SearchReaderError::Evidence(e),
            })?;
            for (index, (hit, value)) in grouped.hits.iter().zip(&mut snippets).enumerate() {
                if grouped.vector_membership[index] {
                    value.scored_bytes = scored_extent(&tx, hit.key(), &hit.body)
                        .map_err(SearchReaderError::Evidence)?;
                }
            }
            Ok::<_,SearchReaderError>(snippets)
        }).transpose()?;
        if capture_contributions {
            crate::collapse::hydrate::reserve_evidence(&tx, &grouped.hits, &mut grouped.ledger)
                .map_err(SearchReaderError::Evidence)?;
        }
        let result = capture.finish(
            &tx,
            scope,
            cursor,
            soft_fallback,
            grouped.hits,
            GraphFrontierStats::default(),
            explanation,
            grouped.contributions.filter(|_| capture_contributions),
            None,
            degradations,
            snippets,
            grouped.observations,
            Some(grouped.grouping),
        )?;
        tx.commit()?;
        return Ok(result);
    }
    let VectorArmOutput {
        hits: vector_results,
        cosines: vector_cosines,
        phase1_bit_ms,
        phase2_f32_ms,
    } = execute_vector_arm(
        &tx,
        query_vector,
        vector_eligibility_degraded,
        final_limit,
        candidate_limit,
        filter,
        view,
        now_param,
        scope,
        store_only_default_scope,
        &read_dependency_eligibility,
        explain,
        stage_clock,
    )?;
    timings.vec_phase1_bit_ms = phase1_bit_ms;
    timings.vec_phase2_f32_ms = phase2_f32_ms;
    let exp_vector_cosines = explain.then_some(vector_cosines);
    let original_vector_keys =
        snippet.map(|_| vector_results.iter().map(FusionHit::key).collect::<HashSet<RecordKey>>());
    let vector_rows_visible = !vector_results.is_empty();
    let has_vector_kinds = if query_vector.is_some() && !vector_rows_visible {
        tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_kinds LIMIT 1)")?
            .query_row([], |row| row.get::<_, bool>(0))?
    } else {
        true
    };
    let soft_fallback = detect_vector_soft_fallback(
        &tx,
        compiled,
        query_vector,
        vector_eligibility_degraded,
        vector_rows_visible,
        has_vector_kinds,
        view.view.include_superseded,
        view.view.include_inactive,
        scope,
    )?;
    let mut fts_rows = FtsRows::new();
    let fts_node_mark = stage_clock.start();
    let NodeFtsOutcome {
        candidates: text_candidates,
        deferred_node_candidates,
        deferred_text_identity,
    } = collect_node_fts_candidates(
        &tx,
        compiled,
        query_vector,
        final_limit,
        direct_text_candidate_limit,
        filter,
        recency_enabled,
        importance_enabled,
        vector_stage_only,
        rerank_depth,
        pool_n,
        use_graph_arm,
        track_contributions,
        has_vector_kinds,
        vector_rows_visible,
        view,
        now_param,
        has_source_dependencies,
        &read_dependency_eligibility,
        scope,
        store_only_default_scope,
        snippet,
        &mut fts_rows,
    )?;
    timings.fts_node_ms = crate::search_types::StageClock::elapsed_ms(fts_node_mark);
    let mut text_results: Vec<FusionHit> = text_candidates;
    let fts_edge_mark = stage_clock.start();
    let edge_candidates = collect_edge_fts_candidates(
        &tx,
        compiled,
        view,
        filter,
        &read_dependency_eligibility,
        scope,
        snippet.is_some(),
        &mut fts_rows,
    )?;
    timings.fts_edge_ms = crate::search_types::StageClock::elapsed_ms(fts_edge_mark);
    let dropped_edge_hits = count_dropped_edge_hits(&tx, compiled, view, filter, scope, explain)?;
    text_results.extend(edge_candidates);
    #[cfg(test)]
    if rank_probe.is_some() {
        let vector = rank_probe_arm(vector_results.iter().map(|hit| (hit.key(), hit.score)));
        let text = if let Some(candidates) = &deferred_node_candidates {
            crate::slice30_observer::record_rank_probe(
                "s50_ranking_route",
                serde_json::json!("winner_hydration"),
            );
            rank_probe_arm(
                candidates
                    .iter()
                    .map(|hit| (hit.ownership.record_key(hit.write_cursor), hit.score))
                    .chain(text_results.iter().map(|hit| (hit.key(), hit.score))),
            )
        } else {
            rank_probe_arm(text_results.iter().map(|hit| (hit.key(), hit.score)))
        };
        crate::slice30_observer::record_rank_probe(
            "s50_rank_inputs",
            serde_json::json!({"vector": vector, "text": text}),
        );
    }

    let mut graph_stats = GraphFrontierStats::default();
    let record_rank_map = |hits: &[FusionHit]| -> HashMap<RecordKey, u32> {
        let mut m: HashMap<RecordKey, u32> = HashMap::new();
        for (i, h) in hits.iter().enumerate() {
            m.entry(h.key()).or_insert(i as u32);
        }
        m
    };
    let record_score_map = |hits: &[FusionHit]| -> HashMap<RecordKey, f64> {
        hits.iter().map(|h| (h.key(), h.score)).collect()
    };

    let (exp_vector_ranks, exp_text_ranks, exp_vector_n, exp_text_n) = if track_contributions {
        let (text_ranks, text_n) = if let Some(candidates) = deferred_node_candidates.as_ref() {
            let mut m: HashMap<RecordKey, u32> = HashMap::new();
            let total = candidates.len().saturating_add(text_results.len());
            for (i, key) in candidates
                .iter()
                .map(|h| h.ownership.record_key(h.write_cursor))
                .chain(text_results.iter().map(FusionHit::key))
                .enumerate()
            {
                m.entry(key).or_insert(i as u32);
            }
            (m, total as u32)
        } else {
            (record_rank_map(&text_results), text_results.len() as u32)
        };
        (
            Some(record_rank_map(&vector_results)),
            Some(text_ranks),
            vector_results.len() as u32,
            text_n,
        )
    } else {
        (None, None, 0, 0)
    };
    let mut exp_graph_ranks: Option<HashMap<RecordKey, u32>> = None;
    let mut exp_graph_origins: Option<HashMap<u64, (GraphArmSeedSource, u32)>> = None;
    let mut exp_fused_scores: Option<HashMap<RecordKey, f64>> = None;
    let mut exp_graph_n: u32 = 0;
    let mut exp_importance: Option<HashMap<RecordKey, f64>> = None;
    let mut exp_confidence: Option<HashMap<RecordKey, f64>> = None;
    let mut deferred_graph_edge_confidence: HashMap<u64, f64> = HashMap::new();

    #[cfg(any(test, feature = "slice30-observer"))]
    let mut thin_identity_observed = false;
    let mut ce_context = ce_options
        .filter(|options| options.is_requested())
        .map(|options| -> Result<CeQueryContext, SearchReaderError> {
            if let Some(windows) = &options.windows {
                let seed_phase = use_graph_arm
                    && graph_options.is_some_and(|graph| {
                        matches!(graph.graph_seed, GraphSeedMode::FusedTopK | GraphSeedMode::Both)
                    });
                let reservation = if seed_phase {
                    let total = pool_n
                        .checked_mul(2)
                        .and_then(|count| count.checked_mul(windows.max_windows as usize))
                        .filter(|count| *count <= windows.max_total_pairs as usize)
                        .ok_or_else(|| {
                            SearchReaderError::Evidence(EngineError::InvalidArgument {
                                msg: "CE graph phase reservation exceeds max_total_pairs".into(),
                            })
                        })?;
                    Some(total as u32)
                } else {
                    None
                };
                Ok(CeQueryContext::new_windows(rerank_depth, windows.clone(), reservation))
            } else {
                Ok(CeQueryContext::new(rerank_depth))
            }
        })
        .transpose()?;
    let fusion_and_rerank_mark = stage_clock.start();
    let mut results = {
        #[cfg(any(test, feature = "slice30-observer"))]
        let mut fusion_observation = Some(crate::slice30_observer::span("fusion_final_ranking"));
        let mut results = if vector_stage_only {
            vector_results
        } else if let Some(text) = deferred_node_candidates {
            let text_arm: Vec<DeferredFusionHit> = text
                .into_iter()
                .map(DeferredFusionHit::NodeFts)
                .chain(text_results.into_iter().map(DeferredFusionHit::Hydrated))
                .collect();
            let hydrate_limit = if rerank_depth > 0 {
                final_limit.max(rerank_depth).max(pool_n)
            } else {
                final_limit
            };
            if use_graph_arm {
                let default_graph_options = GraphArmOptions::default();
                let active_graph_options = graph_options.unwrap_or(&default_graph_options);
                let mut ce_cache = CeScoreCache::default();
                let two_arm_fused = fuse_records(
                    vector_results.into_iter().map(DeferredFusionHit::Hydrated).collect(),
                    text_arm,
                    Vec::new(),
                )
                .map_err(SearchReaderError::Evidence)?;
                let fused_seed_owned: Option<Vec<DeferredFusionHit>> = if matches!(
                    active_graph_options.graph_seed,
                    GraphSeedMode::FusedTopK | GraphSeedMode::Both
                ) && rerank_depth > 0
                {
                    let seed_pool = pool_n.min(two_arm_fused.len());
                    let hydrated_pool = hydrate_deferred_node_candidates(
                        &tx,
                        two_arm_fused[..seed_pool].to_vec(),
                        seed_pool,
                    )?;
                    let reranked_pool = rerank_phase(
                        raw_query,
                        hydrated_pool,
                        rerank_depth,
                        alpha,
                        pool_n,
                        crate::ce_observation::CePhase::GraphSeed,
                        Some(&mut ce_cache),
                        ce_context.as_mut(),
                        stage_clock,
                        &mut timings.rerank_ms,
                    )?;
                    Some(
                        reranked_pool
                            .into_iter()
                            .map(DeferredFusionHit::Hydrated)
                            .chain(two_arm_fused[seed_pool..].iter().cloned())
                            .collect(),
                    )
                } else {
                    None
                };
                let fused_seed_ranking: &[DeferredFusionHit] =
                    match (active_graph_options.graph_seed, fused_seed_owned.as_deref()) {
                        (GraphSeedMode::GraphFts, _) => &[],
                        (_, Some(reranked)) => reranked,
                        (_, None) => &two_arm_fused,
                    };
                let graph_mark = stage_clock.start();
                let BfsGraphArmOutput {
                    candidates: graph_candidates,
                    stats,
                    edge_confidence_by_cursor: graph_edge_confidence,
                    graph_origin_by_cursor: graph_origins,
                } = bfs_graph_arm_candidates(
                    &tx,
                    &two_arm_fused,
                    fused_seed_ranking,
                    compiled.match_expression.as_str(),
                    3,
                    50,
                    view,
                    filter,
                    active_graph_options,
                    explain,
                    scope,
                    &read_dependency_eligibility,
                    &mut capture,
                )?;
                timings.graph_arm_ms = crate::search_types::StageClock::elapsed_ms(graph_mark);
                graph_stats = stats;
                if track_contributions {
                    exp_graph_ranks = Some(record_rank_map(&graph_candidates));
                }
                if explain {
                    exp_graph_origins = Some(graph_origins);
                    exp_graph_n = graph_candidates.len() as u32;
                }
                let fused = apply_recency_reweight_records(
                    fuse_records(
                        two_arm_fused,
                        Vec::new(),
                        graph_candidates.into_iter().map(DeferredFusionHit::Hydrated).collect(),
                    )
                    .map_err(SearchReaderError::Evidence)?,
                    recency_enabled,
                );
                let fused = if importance_enabled {
                    let (imp_map, mut conf_map) =
                        build_importance_confidence_maps_records(&tx, &fused)?;
                    for (cursor, conf) in &graph_edge_confidence {
                        conf_map.entry(RecordKey::CanonicalNode(*cursor)).or_insert(*conf);
                    }
                    let fused =
                        apply_record_importance_reweight_records(fused, &imp_map, &conf_map, true);
                    if track_contributions {
                        exp_importance = Some(imp_map);
                        exp_confidence = Some(conf_map);
                    }
                    fused
                } else {
                    if track_contributions {
                        deferred_graph_edge_confidence = graph_edge_confidence;
                    }
                    fused
                };
                #[cfg(any(test, feature = "slice30-observer"))]
                let identity_observation = {
                    if let Some(observation) = fusion_observation.take() {
                        observation.counted_success(fused.len().min(final_limit));
                    }
                    thin_identity_observed = true;
                    crate::slice30_observer::span("deferred_identity_hydration")
                };
                let hydrated = hydrate_deferred_node_candidates(&tx, fused, hydrate_limit)?;
                #[cfg(any(test, feature = "slice30-observer"))]
                identity_observation.success();
                if track_contributions {
                    exp_fused_scores = Some(record_score_map(&hydrated));
                }
                rerank_phase(
                    raw_query,
                    hydrated,
                    rerank_depth,
                    alpha,
                    pool_n,
                    crate::ce_observation::CePhase::Final,
                    Some(&mut ce_cache),
                    ce_context.as_mut(),
                    stage_clock,
                    &mut timings.rerank_ms,
                )?
            } else {
                let fused = apply_recency_reweight_records(
                    fuse_records(
                        vector_results.into_iter().map(DeferredFusionHit::Hydrated).collect(),
                        text_arm,
                        Vec::new(),
                    )
                    .map_err(SearchReaderError::Evidence)?,
                    recency_enabled,
                );
                let fused = if importance_enabled {
                    let (imp_map, conf_map) =
                        build_importance_confidence_maps_records(&tx, &fused)?;
                    let fused =
                        apply_record_importance_reweight_records(fused, &imp_map, &conf_map, true);
                    if track_contributions {
                        exp_importance = Some(imp_map);
                        exp_confidence = Some(conf_map);
                    }
                    fused
                } else {
                    fused
                };
                #[cfg(any(test, feature = "slice30-observer"))]
                let identity_observation = {
                    if let Some(observation) = fusion_observation.take() {
                        observation.counted_success(fused.len().min(final_limit));
                    }
                    thin_identity_observed = true;
                    crate::slice30_observer::span("deferred_identity_hydration")
                };
                let hydrated = hydrate_deferred_node_candidates(&tx, fused, hydrate_limit)?;
                #[cfg(any(test, feature = "slice30-observer"))]
                identity_observation.success();
                if track_contributions {
                    exp_fused_scores = Some(record_score_map(&hydrated));
                }
                rerank_phase(
                    raw_query,
                    hydrated,
                    rerank_depth,
                    alpha,
                    pool_n,
                    crate::ce_observation::CePhase::Final,
                    None,
                    ce_context.as_mut(),
                    stage_clock,
                    &mut timings.rerank_ms,
                )?
            }
        } else if use_graph_arm {
            let default_graph_options = GraphArmOptions::default();
            let active_graph_options = graph_options.unwrap_or(&default_graph_options);
            let mut ce_cache = CeScoreCache::default();
            let two_arm_fused =
                fuse_rrf(vector_results, text_results).map_err(SearchReaderError::Evidence)?;
            let fused_seed_owned = if matches!(
                active_graph_options.graph_seed,
                GraphSeedMode::FusedTopK | GraphSeedMode::Both
            ) && rerank_depth > 0
            {
                Some(rerank_phase(
                    raw_query,
                    two_arm_fused.clone(),
                    rerank_depth,
                    alpha,
                    pool_n,
                    crate::ce_observation::CePhase::GraphSeed,
                    Some(&mut ce_cache),
                    ce_context.as_mut(),
                    stage_clock,
                    &mut timings.rerank_ms,
                )?)
            } else {
                None
            };
            let fused_seed_ranking: &[FusionHit] =
                match (active_graph_options.graph_seed, fused_seed_owned.as_deref()) {
                    (GraphSeedMode::GraphFts, _) => &[],
                    (_, Some(reranked)) => reranked,
                    (_, None) => &two_arm_fused,
                };
            let graph_mark = stage_clock.start();
            let BfsGraphArmOutput {
                candidates: graph_candidates,
                stats,
                edge_confidence_by_cursor: graph_edge_confidence,
                graph_origin_by_cursor: graph_origins,
            } = bfs_graph_arm_candidates(
                &tx,
                &two_arm_fused,
                fused_seed_ranking,
                compiled.match_expression.as_str(),
                3,
                50,
                view,
                filter,
                active_graph_options,
                explain,
                scope,
                &read_dependency_eligibility,
                &mut capture,
            )?;
            timings.graph_arm_ms = crate::search_types::StageClock::elapsed_ms(graph_mark);
            graph_stats = stats;
            if track_contributions {
                exp_graph_ranks = Some(record_rank_map(&graph_candidates));
            }
            if explain {
                exp_graph_origins = Some(graph_origins);
                exp_graph_n = graph_candidates.len() as u32;
            }
            let fused = apply_recency_reweight_ranked(
                fuse_three_arms(two_arm_fused, vec![], graph_candidates)
                    .map_err(SearchReaderError::Evidence)?,
                recency_enabled,
            );
            let fused = if importance_enabled {
                let (imp_map, mut conf_map) = build_importance_confidence_maps(&tx, &fused)?;
                for (cursor, conf) in &graph_edge_confidence {
                    conf_map.entry(RecordKey::CanonicalNode(*cursor)).or_insert(*conf);
                }
                let fused = apply_record_importance_reweight(fused, &imp_map, &conf_map, true);
                if track_contributions {
                    exp_importance = Some(imp_map);
                    exp_confidence = Some(conf_map);
                }
                fused
            } else {
                if track_contributions {
                    deferred_graph_edge_confidence = graph_edge_confidence;
                }
                fused
            };
            if track_contributions {
                exp_fused_scores = Some(record_score_map(&fused));
            }
            rerank_phase(
                raw_query,
                fused,
                rerank_depth,
                alpha,
                pool_n,
                crate::ce_observation::CePhase::Final,
                Some(&mut ce_cache),
                ce_context.as_mut(),
                stage_clock,
                &mut timings.rerank_ms,
            )?
        } else {
            let fused = apply_recency_reweight_ranked(
                fuse_rrf(vector_results, text_results).map_err(SearchReaderError::Evidence)?,
                recency_enabled,
            );
            let fused = if importance_enabled {
                let (imp_map, conf_map) = build_importance_confidence_maps(&tx, &fused)?;
                let fused = apply_record_importance_reweight(fused, &imp_map, &conf_map, true);
                if track_contributions {
                    exp_importance = Some(imp_map);
                    exp_confidence = Some(conf_map);
                }
                fused
            } else {
                fused
            };
            if track_contributions {
                exp_fused_scores = Some(record_score_map(&fused));
            }
            rerank_phase(
                raw_query,
                fused,
                rerank_depth,
                alpha,
                pool_n,
                crate::ce_observation::CePhase::Final,
                None,
                ce_context.as_mut(),
                stage_clock,
                &mut timings.rerank_ms,
            )?
        };

        results.truncate(final_limit);
        #[cfg(any(test, feature = "slice30-observer"))]
        if let Some(observation) = fusion_observation.as_ref() {
            observation.counted_success(results.len());
        }
        results
    };
    timings.fusion_ms = (crate::search_types::StageClock::elapsed_ms(fusion_and_rerank_mark)
        - timings.graph_arm_ms
        - timings.rerank_ms)
        .max(0.0);

    if !importance_enabled && track_contributions && !vector_stage_only {
        let (imp_map, mut conf_map) = build_importance_confidence_maps(&tx, &results)?;
        for (cursor, conf) in &deferred_graph_edge_confidence {
            conf_map.entry(RecordKey::CanonicalNode(*cursor)).or_insert(*conf);
        }
        exp_importance = Some(imp_map);
        exp_confidence = Some(conf_map);
    }

    if deferred_text_identity {
        #[cfg(any(test, feature = "slice30-observer"))]
        let identity_observation = crate::slice30_observer::span("deferred_identity_hydration");
        hydrate_deferred_text_identity(&tx, &mut results, scope)?;
        #[cfg(any(test, feature = "slice30-observer"))]
        identity_observation.success();
    } else {
        #[cfg(any(test, feature = "slice30-observer"))]
        if !thin_identity_observed {
            crate::slice30_observer::not_run("deferred_identity_hydration", "not_deferred");
        }
    }

    let projection_status = observed_epoch
        .map(|epoch| {
            status_cache
                .get_or_compute(
                    &tx,
                    status_slot,
                    epoch,
                    scope,
                    projection_runtime_state,
                    view.edge_now(),
                    false,
                )
                .map(|(status, _)| status)
        })
        .transpose()
        .map_err(SearchReaderError::Evidence)?;

    let explanation = if explain {
        let per_hit: Vec<PerHitExplain> = results
            .iter()
            .map(|h| -> rusqlite::Result<PerHitExplain> {
                let (graph_seed_source, graph_hop_depth) =
                    if h.branch == SoftFallbackBranch::GraphArm {
                        exp_graph_origins
                            .as_ref()
                            .and_then(|m| m.get(&h.write_cursor).copied())
                            .map_or((None, None), |(source, depth)| (Some(source), Some(depth)))
                    } else {
                        (None, None)
                    };
                Ok(PerHitExplain {
                    id: h.write_cursor,
                    arm: h.branch,
                    vector_rank: exp_vector_ranks.as_ref().and_then(|m| m.get(&h.key()).copied()),
                    text_rank: exp_text_ranks.as_ref().and_then(|m| m.get(&h.key()).copied()),
                    graph_rank: exp_graph_ranks.as_ref().and_then(|m| m.get(&h.key()).copied()),
                    fused_score: exp_fused_scores
                        .as_ref()
                        .and_then(|m| m.get(&h.key()).copied())
                        .unwrap_or(h.score),
                    ce_score: h.ce_score,
                    blended: h.score,
                    importance: exp_importance.as_ref().and_then(|m| m.get(&h.key()).copied()),
                    confidence: exp_confidence.as_ref().and_then(|m| m.get(&h.key()).copied()),
                    graph_seed_source,
                    graph_hop_depth,
                    vector_cosine: exp_vector_cosines
                        .as_ref()
                        .and_then(|m| m.get(&h.key()).copied().flatten()),
                    structural: structural_for_hit(
                        &tx,
                        h,
                        &soft_fallback,
                        projection_status.as_ref(),
                        graph_stats.bound_reached,
                        view.edge_now(),
                    )?,
                })
            })
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let ce_active = rerank_depth > 0 && per_hit.iter().any(|p| p.ce_score.is_some());
        timings.total_tx_ms = crate::search_types::StageClock::elapsed_ms(tx_mark);
        Some(Explanation {
            trace: QueryTrace {
                query_chars: raw_query.chars().count() as u32,
                k: final_limit as u32,
                rerank_depth: rerank_depth as u32,
                pool_n: pool_n as u32,
                alpha,
                use_graph_arm,
                recency: recency_enabled,
                embedder_id: validated_embedder_id.unwrap_or_default(),
                ce_active,
                vector_hits: exp_vector_n,
                text_hits: exp_text_n,
                graph_hits: exp_graph_n,
                dropped_edge_hits,
                stop_words_sha256: stop_words.sha256().to_string(),
                timings_ms: Some(timings),
                graph_frontier: use_graph_arm.then_some(graph_stats),
            },
            per_hit,
            correlation_id: String::new(),
        })
    } else {
        None
    };

    let contributions = if capture_contributions {
        let mut out = Vec::with_capacity(results.len());
        for h in &results {
            let fused_score =
                exp_fused_scores.as_ref().and_then(|m| m.get(&h.key()).copied()).unwrap_or(h.score);
            let importance = exp_importance.as_ref().and_then(|m| m.get(&h.key()).copied());
            let confidence = exp_confidence.as_ref().and_then(|m| m.get(&h.key()).copied());
            let values = [Some(fused_score), h.ce_score, Some(h.score), importance, confidence];
            if values.into_iter().flatten().any(|value| !value.is_finite()) {
                return Err(SearchReaderError::Evidence(
                    crate::evidence::EvidenceErrorV1::new(
                        crate::evidence::EvidenceErrorReasonV1::EvidenceCorrupt,
                        "/explanation/perHit",
                    )
                    .into(),
                ));
            }
            out.push(crate::evidence::EvidenceContributionV1 {
                schema_version: 1,
                vector_rank: exp_vector_ranks.as_ref().and_then(|m| m.get(&h.key()).copied()),
                text_rank: exp_text_ranks.as_ref().and_then(|m| m.get(&h.key()).copied()),
                graph_rank: exp_graph_ranks.as_ref().and_then(|m| m.get(&h.key()).copied()),
                fused_score,
                ce_score: h.ce_score,
                blended_score: h.score,
                importance,
                confidence,
            });
        }
        Some(out)
    } else {
        None
    };

    let expanded = expand_depth
        .map(|depth| search_expand_on_snapshot(&tx, &results, depth, view, filter, scope))
        .transpose()?;
    let snippets = snippet
        .map(|options| {
            let mut snippets = snippets_for_hits(
                &tx,
                &results,
                &fts_rows,
                &compiled.match_expression,
                &compiled.terms,
                options,
                None,
            )
            .map_err(|err| match err {
                SnippetQueryError::Sqlite(e) => SearchReaderError::Sqlite(e),
                SnippetQueryError::Bound(e) => SearchReaderError::Evidence(e),
            })?;
            if let Some(keys) = &original_vector_keys {
                for (hit, snippet) in results.iter().zip(&mut snippets) {
                    if keys.contains(&hit.key()) {
                        snippet.scored_bytes = scored_extent(&tx, hit.key(), &hit.body)
                            .map_err(SearchReaderError::Evidence)?;
                    }
                }
            }
            Ok::<_, SearchReaderError>(snippets)
        })
        .transpose()?;
    if explanation.as_ref().is_some_and(|value| value.per_hit.len() != results.len())
        || snippets.as_ref().is_some_and(|value| value.len() != results.len())
    {
        return Err(rusqlite::Error::InvalidQuery.into());
    }
    let ce_observations = ce_context.map(|context| context.finish(&results));
    let output = capture.finish(
        &tx,
        scope,
        cursor,
        soft_fallback,
        results,
        graph_stats,
        explanation,
        contributions,
        expanded,
        degradations,
        snippets,
        ce_observations,
        None,
    )?;
    tx.commit()?;
    #[cfg(all(feature = "slice50-measurement", any(test, feature = "slice30-observer")))]
    crate::slice30_observer::finish_slice50_work();
    #[cfg(any(test, feature = "slice30-observer"))]
    observation.success();
    Ok(output)
}

#[allow(clippy::too_many_arguments)]
fn rerank_phase(
    query: &str,
    hits: Vec<FusionHit>,
    depth: usize,
    alpha: f64,
    pool: usize,
    phase: crate::ce_observation::CePhase,
    cache: Option<&mut CeScoreCache>,
    observations: Option<&mut CeQueryContext>,
    stage_clock: crate::search_types::StageClock,
    rerank_ms: &mut f64,
) -> Result<Vec<FusionHit>, SearchReaderError> {
    let rerank_mark = stage_clock.start();
    let outcome = if let Some(context) = observations {
        try_rerank_observed(query, hits, depth, alpha, pool, phase, context)
            .map_err(SearchReaderError::Evidence)
    } else {
        match cache {
            Some(cache) => try_rerank_ranked_with_cache(query, hits, depth, alpha, pool, cache),
            None => try_rerank_ranked(query, hits, depth, alpha, pool),
        }
        .map_err(SearchReaderError::RerankerDevicePolicy)
    };
    *rerank_ms += crate::search_types::StageClock::elapsed_ms(rerank_mark);
    outcome
}
