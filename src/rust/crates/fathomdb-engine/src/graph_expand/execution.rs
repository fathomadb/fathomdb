use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
#[cfg(feature = "test-hooks")]
use std::sync::atomic::Ordering as AtomicOrdering;
#[cfg(feature = "test-hooks")]
use std::sync::atomic::{AtomicBool, AtomicU64};
#[cfg(feature = "test-hooks")]
use std::sync::Mutex;

use crate::errors::EngineError;
use crate::filter::{validate_filter_attributes_on_snapshot, SearchFilter};
use crate::frozen_read;
use crate::identity::IdSpaceKind;
use crate::pagination::{PageError, PageErrorReason};
use crate::projection_generation::{
    self, ProjectionGenerationOriginV1, ProjectionReadinessV1, ProjectionRuntimeStateV1,
};
use crate::projection_registry::{load_projection_registry, ProjectionRole};
use crate::properties::{
    collect_property_predicate_keys, encode_predicate_list_v2, eval_property_predicate,
    is_compare_only, normalize_finite_f64, validate_property_predicate_tree_detailed,
    PropertyComparisonOp, PropertyEntityClass, PropertyPredicate, PropertyValue,
};
use crate::reader_transaction::begin_attributed_reader_tx;
use crate::search_types::StructuralLifecycleStateV1;
use crate::structural_state::{structural_dependency_state, structural_dependency_state_as_of};
use crate::temporal::FrozenView;
use crate::wal_attribution::WalAttributionCollector;
use fathomdb_query::{compile_text_query_with, StopWordSet};
use rusqlite::{Connection, OptionalExtension};

use super::cursor::{
    direction_tag, expand_request_digest, mint_cursor, scope_index_for, verify_cursor,
    ExpectedSnapshotBinding, GraphCursorKeyset, GraphCursorOp, GraphExpandKeyset,
    GraphSnapshotBinding, GRAPH_CURSOR_MAX_BYTES,
};
use super::types::{
    graph_expansion_degradation_codes, GraphExpandRequestV1, GraphExpandResultV1,
    GraphExpansionErrorReasonV1, GraphExpansionErrorV1, GraphExpansionExplanationV1, GraphOriginV1,
    GraphProjectionOriginV1, GraphProjectionReadinessV1, GraphReadContextV1, GraphReadModeV1,
    GraphSeedSourceV1, GraphSeedV1, GraphTargetExplanationV1, GraphTargetV1,
    GraphTruncationReasonV1, ResolvedGraphSeedV1, TraversalDirection, RESULT_SCHEMA_VERSION,
    SCHEMA_VERSION,
};

#[cfg(feature = "test-hooks")]
pub(crate) static GRAPH_EXPAND_RSS_SAMPLE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "test-hooks")]
pub(crate) static GRAPH_EXPAND_SQL_STATEMENTS: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "test-hooks")]
pub(crate) fn count_graph_expand_sql_statement(event: rusqlite::trace::TraceEvent<'_>) {
    if matches!(event, rusqlite::trace::TraceEvent::Stmt(_, _)) {
        GRAPH_EXPAND_SQL_STATEMENTS.fetch_add(1, AtomicOrdering::SeqCst);
    }
}

#[cfg(feature = "test-hooks")]
fn observe_current_rss_peak(test_controls: &GraphExpandReaderControlsForTest) {
    let Some(peak) = test_controls.rss_peak_bytes.as_ref() else { return };
    let observed = crate::telemetry::process_current_rss_bytes();
    let mut current = peak.load(AtomicOrdering::Relaxed);
    while observed > current {
        match peak.compare_exchange_weak(
            current,
            observed,
            AtomicOrdering::Relaxed,
            AtomicOrdering::Relaxed,
        ) {
            Ok(_) => return,
            Err(next) => current = next,
        }
    }
}

#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub(crate) struct GraphExpandRetentionCountersForTest {
    retained_edge_batch_rows: AtomicU64,
    frontier_states: AtomicU64,
    visited_states: AtomicU64,
    candidate_targets: AtomicU64,
}

#[cfg(feature = "test-hooks")]
impl GraphExpandRetentionCountersForTest {
    /// Relaxed loads of `(retained_edge_batch_rows, frontier_states,
    /// visited_states, candidate_targets)`, in that order.
    pub(crate) fn load_relaxed(&self) -> (u64, u64, u64, u64) {
        (
            self.retained_edge_batch_rows.load(AtomicOrdering::Relaxed),
            self.frontier_states.load(AtomicOrdering::Relaxed),
            self.visited_states.load(AtomicOrdering::Relaxed),
            self.candidate_targets.load(AtomicOrdering::Relaxed),
        )
    }
}

#[cfg(feature = "test-hooks")]
fn observe_retained_graph_state(
    test_controls: &GraphExpandReaderControlsForTest,
    retained_edge_batch_rows: usize,
    frontier_states: usize,
    visited_states: usize,
    candidate_targets: usize,
) {
    let Some(counters) = test_controls.retention_counters.as_ref() else { return };
    counters.retained_edge_batch_rows.fetch_max(
        u64::try_from(retained_edge_batch_rows).unwrap_or(u64::MAX),
        AtomicOrdering::Relaxed,
    );
    counters
        .frontier_states
        .fetch_max(u64::try_from(frontier_states).unwrap_or(u64::MAX), AtomicOrdering::Relaxed);
    counters
        .visited_states
        .fetch_max(u64::try_from(visited_states).unwrap_or(u64::MAX), AtomicOrdering::Relaxed);
    counters
        .candidate_targets
        .fetch_max(u64::try_from(candidate_targets).unwrap_or(u64::MAX), AtomicOrdering::Relaxed);
}

#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Eq, PartialEq)]
enum GraphExpandRendezvousPhase {
    BeforePin,
    AfterPin,
}

#[cfg(feature = "test-hooks")]
struct GraphExpandPinRendezvous {
    phase: GraphExpandRendezvousPhase,
    timeout: std::time::Duration,
    entered_send: std::sync::mpsc::SyncSender<()>,
    entered_receive: Mutex<std::sync::mpsc::Receiver<()>>,
    release_send: std::sync::mpsc::SyncSender<()>,
    release_receive: Mutex<std::sync::mpsc::Receiver<()>>,
    released: AtomicBool,
}

/// Owned, request-scoped test rendezvous for graph-expansion transaction seams.
///
/// It is compiled only with `test-hooks`. Each request receives its own handle;
/// the worker and every owner observe one bounded release channel, so a dropped
/// test cannot strand a reader transaction.
#[cfg(feature = "test-hooks")]
#[derive(Clone)]
pub struct GraphExpandRendezvousForTest {
    inner: std::sync::Arc<GraphExpandPinRendezvous>,
}

#[cfg(feature = "test-hooks")]
impl GraphExpandRendezvousForTest {
    fn new(phase: GraphExpandRendezvousPhase, timeout: std::time::Duration) -> Self {
        let (entered_send, entered_receive) = std::sync::mpsc::sync_channel(1);
        let (release_send, release_receive) = std::sync::mpsc::sync_channel(1);
        Self {
            inner: std::sync::Arc::new(GraphExpandPinRendezvous {
                phase,
                timeout,
                entered_send,
                entered_receive: Mutex::new(entered_receive),
                release_send,
                release_receive: Mutex::new(release_receive),
                released: AtomicBool::new(false),
            }),
        }
    }

    /// Pause the owning request immediately before its SQLite transaction pins.
    #[must_use]
    pub fn before_pin(timeout: std::time::Duration) -> Self {
        Self::new(GraphExpandRendezvousPhase::BeforePin, timeout)
    }

    /// Pause the owning request immediately after its SQLite transaction pins.
    #[must_use]
    pub fn after_pin(timeout: std::time::Duration) -> Self {
        Self::new(GraphExpandRendezvousPhase::AfterPin, timeout)
    }

    /// Wait for the owning request to reach its configured transaction seam.
    pub fn wait_until_entered(&self) -> Result<(), String> {
        self.inner
            .entered_receive
            .lock()
            .expect("graph-expand rendezvous entered mutex")
            .recv_timeout(self.inner.timeout)
            .map_err(|error| format!("graph-expand rendezvous did not enter: {error}"))
    }

    /// Idempotently release or disarm the owning request.
    pub fn release(&self) {
        if !self.inner.released.swap(true, AtomicOrdering::SeqCst) {
            let _ = self.inner.release_send.try_send(());
        }
    }

    fn fire(&self, phase: GraphExpandRendezvousPhase) {
        if self.inner.phase != phase || self.inner.released.load(AtomicOrdering::SeqCst) {
            return;
        }
        if self.inner.entered_send.try_send(()).is_err() {
            self.release();
            return;
        }
        let _ = self
            .inner
            .release_receive
            .lock()
            .expect("graph-expand rendezvous release mutex")
            .recv_timeout(self.inner.timeout);
        self.release();
    }
}

#[cfg(feature = "test-hooks")]
impl Drop for GraphExpandRendezvousForTest {
    fn drop(&mut self) {
        self.release();
    }
}

/// Test-only measurement carrier for bounded graph-expansion fixtures.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphExpandMeasurementForTest {
    pub peak_rss_delta_bytes: u64,
}

/// Current process RSS evidence from one isolated graph-expansion fixture arm.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphExpandCurrentRssSampleForTest {
    pub current_rss_delta_bytes: u64,
    pub work_units: u64,
}

/// Live current-RSS peak sampled inside one isolated graph-expansion process.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphExpandIsolatedProcessRssSampleForTest {
    pub process_id: u32,
    pub peak_rss_delta_bytes: u64,
    pub work_units: u64,
    pub retained_edge_batch_rows: u64,
    pub frontier_states: u64,
    pub visited_states: u64,
    pub candidate_targets: u64,
}

/// An owned, request-scoped projection lifecycle observation for real SQLite
/// graph-expansion fixtures.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphExpandProjectionStateForTest {
    origin: GraphProjectionOriginV1,
    readiness: GraphProjectionReadinessV1,
}

/// Source projection status injected before graph-expansion's production mapping.
#[cfg(feature = "test-hooks")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphExpandProjectionGenerationForTest {
    origin: ProjectionGenerationOriginV1,
    readiness: ProjectionReadinessV1,
}

#[cfg(feature = "test-hooks")]
impl GraphExpandProjectionGenerationForTest {
    pub(crate) fn new(
        origin: ProjectionGenerationOriginV1,
        readiness: ProjectionReadinessV1,
    ) -> Self {
        Self { origin, readiness }
    }
}

#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub(crate) struct GraphExpandReaderControlsForTest {
    pub(crate) rendezvous: Option<GraphExpandRendezvousForTest>,
    pub(crate) projection_state: Option<GraphExpandProjectionStateForTest>,
    pub(crate) projection_generation: Option<GraphExpandProjectionGenerationForTest>,
    pub(crate) rss_peak_bytes: Option<std::sync::Arc<AtomicU64>>,
    pub(crate) retention_counters: Option<std::sync::Arc<GraphExpandRetentionCountersForTest>>,
    pub(crate) count_sql_statements: bool,
}

#[cfg(feature = "test-hooks")]
impl GraphExpandProjectionStateForTest {
    #[must_use]
    pub fn fresh_ready() -> Self {
        Self {
            origin: GraphProjectionOriginV1::Fresh,
            readiness: GraphProjectionReadinessV1::Ready,
        }
    }

    #[must_use]
    pub fn projection_legacy_unverified_degraded() -> Self {
        Self {
            origin: GraphProjectionOriginV1::LegacyUnverified,
            readiness: GraphProjectionReadinessV1::Degraded,
        }
    }

    #[must_use]
    pub fn configuration_processing() -> Self {
        Self {
            origin: GraphProjectionOriginV1::Configuration,
            readiness: GraphProjectionReadinessV1::Processing,
        }
    }

    #[must_use]
    pub fn configuration_blocked() -> Self {
        Self {
            origin: GraphProjectionOriginV1::Configuration,
            readiness: GraphProjectionReadinessV1::Blocked,
        }
    }

    #[must_use]
    pub fn rebuild_deferred() -> Self {
        Self {
            origin: GraphProjectionOriginV1::Rebuild,
            readiness: GraphProjectionReadinessV1::Deferred,
        }
    }
}

pub(crate) fn graph_error(
    reason: GraphExpansionErrorReasonV1,
    path: impl Into<String>,
) -> EngineError {
    GraphExpansionErrorV1::new(reason, path).into()
}

fn validate_kind_list(
    values: &[String],
    reason: GraphExpansionErrorReasonV1,
    base: &str,
) -> Result<(), EngineError> {
    if values.len() > 32 {
        return Err(graph_error(reason, base));
    }
    let mut seen = HashSet::new();
    for (index, value) in values.iter().enumerate() {
        if value.trim().is_empty() || !seen.insert(value) {
            return Err(graph_error(reason, format!("{base}/{index}")));
        }
    }
    Ok(())
}

fn validate_predicate_list(
    predicates: &[PropertyPredicate],
    reason: GraphExpansionErrorReasonV1,
    base: &str,
) -> Result<(), EngineError> {
    if let Err(err) = validate_property_predicate_tree_detailed(predicates) {
        return Err(graph_error(reason, format!("{base}{}", err.path_suffix)));
    }
    Ok(())
}

pub(crate) fn validate_semantics(request: &GraphExpandRequestV1) -> Result<(), EngineError> {
    if request.schema_version != SCHEMA_VERSION {
        return Err(graph_error(
            GraphExpansionErrorReasonV1::UnsupportedSchemaVersion,
            "/schemaVersion",
        ));
    }
    match &request.seed {
        GraphSeedV1::Query { schema_version, text, ranked_limit } => {
            if *schema_version != SCHEMA_VERSION {
                return Err(graph_error(
                    GraphExpansionErrorReasonV1::UnsupportedSchemaVersion,
                    "/seed/schemaVersion",
                ));
            }
            if text.trim().is_empty() {
                return Err(graph_error(
                    GraphExpansionErrorReasonV1::GraphSeedInvalid,
                    "/seed/text",
                ));
            }
            if !(1..=25).contains(ranked_limit) {
                return Err(graph_error(
                    GraphExpansionErrorReasonV1::GraphSeedInvalid,
                    "/seed/rankedLimit",
                ));
            }
        }
        GraphSeedV1::Explicit { schema_version, logical_ids } => {
            if *schema_version != SCHEMA_VERSION {
                return Err(graph_error(
                    GraphExpansionErrorReasonV1::UnsupportedSchemaVersion,
                    "/seed/schemaVersion",
                ));
            }
            if logical_ids.is_empty() || logical_ids.len() > 25 {
                return Err(graph_error(
                    GraphExpansionErrorReasonV1::GraphSeedInvalid,
                    "/seed/logicalIds",
                ));
            }
            let mut seen = HashSet::new();
            for (index, id) in logical_ids.iter().enumerate() {
                if id.space != IdSpaceKind::Logical {
                    return Err(graph_error(
                        GraphExpansionErrorReasonV1::GraphSeedInvalid,
                        format!("/seed/logicalIds/{index}/space"),
                    ));
                }
                if id.value.is_empty() || id.value.contains('\u{1e}') {
                    return Err(graph_error(
                        GraphExpansionErrorReasonV1::GraphSeedInvalid,
                        format!("/seed/logicalIds/{index}/value"),
                    ));
                }
                if !seen.insert(&id.value) {
                    return Err(graph_error(
                        GraphExpansionErrorReasonV1::GraphSeedInvalid,
                        format!("/seed/logicalIds/{index}"),
                    ));
                }
            }
        }
    }
    validate_kind_list(
        &request.edge_kinds,
        GraphExpansionErrorReasonV1::GraphEdgeKindsInvalid,
        "/edgeKinds",
    )?;
    validate_kind_list(
        &request.target_kinds,
        GraphExpansionErrorReasonV1::GraphTargetKindsInvalid,
        "/targetKinds",
    )?;
    validate_predicate_list(
        &request.edge_predicates,
        GraphExpansionErrorReasonV1::GraphEdgePredicatesInvalid,
        "/edgePredicates",
    )?;
    validate_predicate_list(
        &request.target_predicates,
        GraphExpansionErrorReasonV1::GraphTargetPredicatesInvalid,
        "/targetPredicates",
    )?;
    if request.max_depth > 3 {
        return Err(graph_error(GraphExpansionErrorReasonV1::GraphDepthInvalid, "/maxDepth"));
    }
    if !(1..=50).contains(&request.result_limit) {
        return Err(graph_error(
            GraphExpansionErrorReasonV1::GraphResultLimitInvalid,
            "/resultLimit",
        ));
    }
    if !(1..=10_000).contains(&request.max_work_units) {
        return Err(graph_error(
            GraphExpansionErrorReasonV1::GraphWorkLimitInvalid,
            "/maxWorkUnits",
        ));
    }
    if request.as_of_write_cursor.is_some() && request.as_of_epoch_ms.is_some() {
        return Err(graph_error(GraphExpansionErrorReasonV1::GraphContextInvalid, "/asOfEpochMs"));
    }
    if let Some(cursor) = request.cursor.as_deref() {
        if cursor.len() > GRAPH_CURSOR_MAX_BYTES {
            return Err(PageError::new(PageErrorReason::CursorTooLarge, "/cursor").into());
        }
        if cursor.is_empty() {
            return Err(PageError::new(PageErrorReason::CursorMalformed, "/cursor").into());
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ResolvedHistoryCursor {
    Current,
    AsOf(u64),
}

pub(crate) fn as_of_sql_i64(cursor: u64) -> i64 {
    i64::try_from(cursor).unwrap_or(i64::MAX)
}

pub(crate) const COMMIT_TIMESTAMP_RESOLVE_SQL: &str = "\
    SELECT write_cursor \
    FROM _fathomdb_commit_timestamps \
    WHERE committed_at_ms <= ?1 \
    ORDER BY committed_at_ms DESC, write_cursor DESC \
    LIMIT 1";

fn resolve_history_cursor(
    tx: &Connection,
    request: &GraphExpandRequestV1,
) -> Result<ResolvedHistoryCursor, EngineError> {
    match (request.as_of_write_cursor, request.as_of_epoch_ms) {
        (None, None) => Ok(ResolvedHistoryCursor::Current),
        (Some(cursor), None) => Ok(ResolvedHistoryCursor::AsOf(cursor)),
        (None, Some(epoch_ms)) => {
            let resolved = tx
                .query_row(COMMIT_TIMESTAMP_RESOLVE_SQL, [epoch_ms], |row| row.get::<_, i64>(0))
                .optional()
                .map_err(|_| EngineError::Storage)?
                .and_then(|c| u64::try_from(c).ok())
                .unwrap_or(0);
            Ok(ResolvedHistoryCursor::AsOf(resolved))
        }
        (Some(_), Some(_)) => {
            Err(graph_error(GraphExpansionErrorReasonV1::GraphContextInvalid, "/asOfEpochMs"))
        }
    }
}

fn has_dependency_or_closure_rows(
    tx: &Connection,
    scope: &crate::scope::ScopePredicate,
) -> Result<bool, EngineError> {
    let mut binds = Vec::new();
    let mut dep_scope_sql = String::new();
    scope.append_sql_values("scope", &mut dep_scope_sql, &mut binds);
    let mut closure_scope_sql = String::new();
    scope.append_sql_values("scope", &mut closure_scope_sql, &mut binds);
    let sql = format!(
        "SELECT EXISTS(SELECT 1 FROM _fathomdb_source_dependencies WHERE ({dep_scope_sql})) \
         OR EXISTS(SELECT 1 FROM _fathomdb_dependency_closures WHERE ({closure_scope_sql}))"
    );
    tx.query_row(&sql, rusqlite::params_from_iter(binds.iter()), |row| row.get(0))
        .map_err(|_| EngineError::Storage)
}

#[derive(Clone)]
struct EdgeRow {
    write_cursor: u64,
    kind: Box<str>,
    terminal_direction: TraversalDirection,
    superseded_at: Option<i64>,
    next_logical_id: Box<str>,
    logical_id: Option<Box<str>>,
    t_invalid: Option<i64>,
    properties: Option<Box<crate::properties::PropertyMap>>,
}

struct GraphCandidate {
    target: GraphTargetV1,
    terminal_edge_cursor: u64,
    scope_idx: u32,
}

struct LoadedNodeRow {
    kind: String,
    body: String,
    write_cursor: u64,
    properties: Option<crate::properties::PropertyMap>,
    scope: String,
}

struct ResolvedSeedInternal {
    public: ResolvedGraphSeedV1,
    scopes: Vec<String>,
}

pub(crate) fn append_cpv_exists_prefilter(
    entity_class: &str,
    cursor_expr: &str,
    cpv_alias: &str,
    pred: &PropertyPredicate,
    params: &mut Vec<rusqlite::types::Value>,
    sql: &mut String,
) {
    let mut counter = 0usize;
    let prefix = format!("{cpv_alias}_");
    sql.push_str(" AND ");
    crate::filter::append_property_expr_cpv_sql(
        entity_class,
        cursor_expr,
        pred,
        0,
        &prefix,
        &mut counter,
        params,
        sql,
    );
}

pub(crate) fn build_historical_load_node_query(
    tx: &Connection,
    logical_id: &str,
    view: FrozenView,
    filter: &SearchFilter,
    scope: &crate::scope::ScopePredicate,
    as_of_cursor: i64,
) -> Result<(String, Vec<rusqlite::types::Value>), EngineError> {
    let mut params = vec![
        rusqlite::types::Value::Text(logical_id.to_string()),
        rusqlite::types::Value::Integer(as_of_cursor),
    ];
    let now_idx = if let Some(now) = view.now_param() {
        params.push(rusqlite::types::Value::Integer(now));
        params.len()
    } else {
        0
    };
    let mut scope_sql = String::new();
    scope.append_sql_values("n.scope", &mut scope_sql, &mut params);
    let eligibility =
        crate::filter::append_node_eligibility_sql_historical(tx, Some(filter), "n", &mut params)
            .map_err(|_| EngineError::Storage)?;
    let validity_sql = view.validity_sql("n", now_idx);
    let dep_eligibility_sql = crate::dependency_closure::read_eligibility_sql_historical_for_cursor(
        "n.write_cursor",
        2,
        now_idx,
        view.view.include_out_of_window,
    );
    let common_where = format!(
        " AND ({scope_sql}) AND n.write_cursor<=?2 AND n.state='active' \
         AND NOT EXISTS(\
           SELECT 1 FROM canonical_nodes cur \
           WHERE cur.scope=n.scope \
             AND cur.logical_id=n.logical_id \
             AND cur.superseded_at IS NULL \
             AND cur.state!='active'\
         ){validity_sql}{dep_eligibility_sql}{eligibility}"
    );
    let sql = format!(
        "SELECT kind,body,write_cursor,properties,scope FROM (\
           SELECT n.kind,n.body,n.write_cursor,n.properties,n.scope FROM canonical_nodes n \
           WHERE n.logical_id=?1 AND n.superseded_at IS NULL{common_where} \
           UNION ALL \
           SELECT n.kind,n.body,n.write_cursor,n.properties,n.scope FROM canonical_nodes n \
           WHERE n.logical_id=?1 AND n.superseded_at IS NOT NULL AND n.superseded_at>?2{common_where}\
         ) \
         ORDER BY write_cursor + 0 DESC LIMIT 1"
    );
    Ok((sql, params))
}

fn load_node(
    tx: &Connection,
    logical_id: &str,
    view: FrozenView,
    filter: &SearchFilter,
    scope: &crate::scope::ScopePredicate,
    pushed_target_predicates: &[&PropertyPredicate],
    history_cursor: ResolvedHistoryCursor,
) -> Result<Option<LoadedNodeRow>, EngineError> {
    let (sql, params) = match history_cursor {
        ResolvedHistoryCursor::Current => {
            let mut params = vec![rusqlite::types::Value::Text(logical_id.to_string())];
            if let Some(now) = view.now_param() {
                params.push(rusqlite::types::Value::Integer(now));
            }
            let mut scope_sql = String::new();
            scope.append_sql_values("n.scope", &mut scope_sql, &mut params);
            let eligibility = crate::filter::append_node_eligibility_sql_view(
                tx,
                Some(filter),
                "n",
                &mut params,
                &view.view,
            )
            .map_err(|_| EngineError::Storage)?;
            let mut target_cpv_sql = String::new();
            for (idx, pred) in pushed_target_predicates.iter().enumerate() {
                append_cpv_exists_prefilter(
                    "node",
                    "n.write_cursor",
                    &format!("cpv_t{idx}"),
                    pred,
                    &mut params,
                    &mut target_cpv_sql,
                );
            }
            let sql = format!(
                "SELECT n.kind,n.body,n.write_cursor,n.properties,n.scope FROM canonical_nodes n WHERE n.logical_id=?1 AND ({scope_sql}){}{}{} ORDER BY n.write_cursor DESC LIMIT 1",
                view.node_sql("n", 2), eligibility, target_cpv_sql
            );
            (sql, params)
        }
        ResolvedHistoryCursor::AsOf(as_of) => build_historical_load_node_query(
            tx,
            logical_id,
            view,
            filter,
            scope,
            as_of_sql_i64(as_of),
        )?,
    };
    let mut statement = tx.prepare_cached(&sql).map_err(|_| EngineError::Storage)?;
    statement
        .query_row(rusqlite::params_from_iter(params.iter()), |row| {
            Ok(LoadedNodeRow {
                kind: row.get(0)?,
                body: row.get(1)?,
                write_cursor: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                properties: crate::properties::decode_properties_row_col(row, 3)?,
                scope: row.get(4)?,
            })
        })
        .optional()
        .map_err(|_| EngineError::Storage)
}

/// Modular edge-visibility boundary for `graph_expand` incident queries.
///
/// `Current` preserves the zero-overhead unpredicated current-time SQL path;
/// `AsOf` emits direct compound `UNION ALL` queries over active and
/// superseded-after-`as_of` index arms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EdgeViewBoundary {
    Current {
        edge_now: i64,
    },
    AsOf {
        edge_now: i64,
        as_of_cursor: i64,
        include_out_of_window: bool,
        check_derived_eligibility: bool,
    },
}

pub(crate) struct GraphExpandIncidentQuery {
    sql: String,
    params: Vec<rusqlite::types::Value>,
}

fn graph_expand_incident_sql(
    direction: TraversalDirection,
    scope_idx: usize,
    as_of_idx: Option<usize>,
    extra_where: &str,
    limit_idx: usize,
) -> String {
    const COLS: &str =
        "canonical_edges.write_cursor,canonical_edges.kind,canonical_edges.from_id,canonical_edges.to_id,canonical_edges.logical_id,canonical_edges.superseded_at,canonical_edges.t_invalid,canonical_edges.properties";
    match (as_of_idx, direction) {
        (None, TraversalDirection::Outgoing) => format!(
            "SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx WHERE canonical_edges.scope=?{scope_idx} AND canonical_edges.from_id=?1 AND canonical_edges.superseded_at IS NULL{extra_where} LIMIT ?{limit_idx}"
        ),
        (None, TraversalDirection::Incoming) => format!(
            "SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx WHERE canonical_edges.scope=?{scope_idx} AND canonical_edges.to_id=?1 AND canonical_edges.superseded_at IS NULL{extra_where} LIMIT ?{limit_idx}"
        ),
        (None, TraversalDirection::Both) => format!(
            "SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx WHERE canonical_edges.scope=?{scope_idx} AND canonical_edges.from_id=?1 AND canonical_edges.superseded_at IS NULL{extra_where} \
             UNION ALL \
             SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx WHERE canonical_edges.scope=?{scope_idx} AND canonical_edges.to_id=?1 AND canonical_edges.from_id!=?1 AND canonical_edges.superseded_at IS NULL{extra_where} \
             LIMIT ?{limit_idx}"
        ),
        (Some(as_of_idx), TraversalDirection::Outgoing) => format!(
            "SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx WHERE canonical_edges.scope=?{scope_idx} AND from_id=?1 AND superseded_at IS NULL{extra_where} \
             UNION ALL \
             SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_from_sup_kind_idx WHERE canonical_edges.scope=?{scope_idx} AND from_id=?1 AND superseded_at IS NOT NULL AND superseded_at>?{as_of_idx}{extra_where} \
             LIMIT ?{limit_idx}"
        ),
        (Some(as_of_idx), TraversalDirection::Incoming) => format!(
            "SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx WHERE canonical_edges.scope=?{scope_idx} AND to_id=?1 AND superseded_at IS NULL{extra_where} \
             UNION ALL \
             SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_to_sup_kind_idx WHERE canonical_edges.scope=?{scope_idx} AND to_id=?1 AND superseded_at IS NOT NULL AND superseded_at>?{as_of_idx}{extra_where} \
             LIMIT ?{limit_idx}"
        ),
        (Some(as_of_idx), TraversalDirection::Both) => format!(
            "SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_from_active_idx WHERE canonical_edges.scope=?{scope_idx} AND from_id=?1 AND superseded_at IS NULL{extra_where} \
             UNION ALL \
             SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_from_sup_kind_idx WHERE canonical_edges.scope=?{scope_idx} AND from_id=?1 AND superseded_at IS NOT NULL AND superseded_at>?{as_of_idx}{extra_where} \
             UNION ALL \
             SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_to_active_idx WHERE canonical_edges.scope=?{scope_idx} AND to_id=?1 AND from_id!=?1 AND superseded_at IS NULL{extra_where} \
             UNION ALL \
             SELECT {COLS} FROM canonical_edges INDEXED BY canonical_edges_scope_to_sup_kind_idx WHERE canonical_edges.scope=?{scope_idx} AND to_id=?1 AND from_id!=?1 AND superseded_at IS NOT NULL AND superseded_at>?{as_of_idx}{extra_where} \
             LIMIT ?{limit_idx}"
        ),
    }
}

fn append_edge_kind_filter(
    edge_kinds: &[String],
    params: &mut Vec<rusqlite::types::Value>,
    extra_where: &mut String,
) {
    use rusqlite::types::Value;
    if edge_kinds.len() == 1 {
        params.push(Value::Text(edge_kinds[0].clone()));
        let kind_idx = params.len();
        extra_where.push_str(&format!(" AND canonical_edges.kind=?{kind_idx}"));
    } else if !edge_kinds.is_empty() {
        extra_where.push_str(" AND canonical_edges.kind IN (");
        for (i, kind) in edge_kinds.iter().enumerate() {
            if i > 0 {
                extra_where.push(',');
            }
            params.push(Value::Text(kind.clone()));
            let kind_idx = params.len();
            extra_where.push_str(&format!("?{kind_idx}"));
        }
        extra_where.push(')');
    }
}

pub(crate) fn graph_expand_incident_query(
    logical_id: &str,
    hop_scope: &str,
    direction: TraversalDirection,
    boundary: EdgeViewBoundary,
    edge_kinds: &[String],
    pushed_edge_predicates: &[&PropertyPredicate],
    limit: u64,
) -> GraphExpandIncidentQuery {
    use rusqlite::types::Value;

    let mut params = vec![Value::Text(logical_id.to_string()), Value::Text(hop_scope.to_string())];
    let scope_idx = 2;
    let mut extra_where = String::new();
    let as_of_idx = match boundary {
        EdgeViewBoundary::Current { edge_now } => {
            params.push(Value::Integer(edge_now));
            let now_idx = params.len();
            append_edge_kind_filter(edge_kinds, &mut params, &mut extra_where);
            extra_where.push_str(&format!(
                " AND (canonical_edges.t_valid IS NULL OR canonical_edges.t_valid<=?{now_idx}) AND (canonical_edges.t_invalid IS NULL OR canonical_edges.t_invalid>?{now_idx})"
            ));
            for (idx, pred) in pushed_edge_predicates.iter().enumerate() {
                append_cpv_exists_prefilter(
                    "edge",
                    "canonical_edges.write_cursor",
                    &format!("cpv_e{idx}"),
                    pred,
                    &mut params,
                    &mut extra_where,
                );
            }
            None
        }
        EdgeViewBoundary::AsOf {
            edge_now,
            as_of_cursor,
            include_out_of_window,
            check_derived_eligibility,
        } => {
            params.push(Value::Integer(edge_now));
            let now_idx = params.len();
            params.push(Value::Integer(as_of_cursor));
            let as_of_idx = params.len();
            extra_where.push_str(&format!(" AND write_cursor<=?{as_of_idx}"));
            append_edge_kind_filter(edge_kinds, &mut params, &mut extra_where);
            extra_where.push_str(&format!(
                " AND (t_valid IS NULL OR t_valid<=?{now_idx}) \
                 AND (t_invalid IS NULL OR t_invalid>?{now_idx}) \
                 AND (temporal_fallback IS NULL OR temporal_fallback=0)"
            ));
            if check_derived_eligibility {
                extra_where.push_str(
                    &crate::dependency_closure::read_eligibility_sql_historical_for_cursor(
                        "canonical_edges.write_cursor",
                        as_of_idx,
                        now_idx,
                        include_out_of_window,
                    ),
                );
            }
            Some(as_of_idx)
        }
    };

    params.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
    let limit_idx = params.len();
    let sql = graph_expand_incident_sql(direction, scope_idx, as_of_idx, &extra_where, limit_idx);
    GraphExpandIncidentQuery { sql, params }
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn explain_sql_with_params(
    connection: &Connection,
    sql: &str,
    params: &[rusqlite::types::Value],
) -> Result<Vec<String>, EngineError> {
    let mut statement = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .map_err(|_| EngineError::Storage)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(params.iter()), |row| row.get(3))
        .map_err(|_| EngineError::Storage)?;
    rows.collect::<rusqlite::Result<Vec<String>>>().map_err(|_| EngineError::Storage)
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn explain_graph_expand_incident_query(
    connection: &Connection,
    query: &GraphExpandIncidentQuery,
) -> Result<Vec<String>, EngineError> {
    explain_sql_with_params(connection, &query.sql, &query.params)
}

#[allow(clippy::too_many_arguments)]
fn load_incident_edges(
    tx: &Connection,
    logical_id: &str,
    hop_scope: &str,
    direction: TraversalDirection,
    boundary: EdgeViewBoundary,
    edge_kinds: &[String],
    pushed_edge_predicates: &[&PropertyPredicate],
    limit: u64,
) -> Result<Vec<EdgeRow>, EngineError> {
    let query = graph_expand_incident_query(
        logical_id,
        hop_scope,
        direction,
        boundary,
        edge_kinds,
        pushed_edge_predicates,
        limit,
    );
    let mut statement = tx.prepare_cached(&query.sql).map_err(|_| EngineError::Storage)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(query.params.iter()), |row| {
            let kind: String = row.get(1)?;
            let from_id: String = row.get(2)?;
            let to_id: String = row.get(3)?;
            let (terminal_direction, next_logical_id) = match direction {
                TraversalDirection::Outgoing => (TraversalDirection::Outgoing, to_id),
                TraversalDirection::Incoming => (TraversalDirection::Incoming, from_id),
                TraversalDirection::Both => {
                    if from_id == logical_id {
                        (TraversalDirection::Outgoing, to_id)
                    } else {
                        (TraversalDirection::Incoming, from_id)
                    }
                }
            };
            Ok(EdgeRow {
                write_cursor: u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                kind: kind.into_boxed_str(),
                terminal_direction,
                superseded_at: row.get(5)?,
                next_logical_id: next_logical_id.into_boxed_str(),
                logical_id: row.get::<_, Option<String>>(4)?.map(String::into_boxed_str),
                t_invalid: row.get(6)?,
                properties: crate::properties::decode_properties_row_col(row, 7)?.map(Box::new),
            })
        })
        .map_err(|_| EngineError::Storage)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| EngineError::Storage)
}

fn direction_and_next(edge: &EdgeRow) -> (TraversalDirection, &str) {
    (edge.terminal_direction, &edge.next_logical_id)
}

fn direction_rank(value: TraversalDirection) -> u8 {
    match value {
        TraversalDirection::Outgoing => 0,
        TraversalDirection::Incoming => 1,
        TraversalDirection::Both => 2,
    }
}

#[allow(clippy::too_many_arguments)]
fn origin_key_with_scope_lt(
    hop_count: u32,
    seed_ordinal: u32,
    predecessor_logical_id: &str,
    terminal_direction: TraversalDirection,
    terminal_edge_kind: &str,
    target_logical_id: &str,
    scope_idx: u32,
    other: &GraphOriginV1,
    other_scope_idx: u32,
) -> bool {
    (
        hop_count,
        seed_ordinal,
        predecessor_logical_id.as_bytes(),
        direction_rank(terminal_direction),
        terminal_edge_kind.as_bytes(),
        target_logical_id.as_bytes(),
        scope_idx,
    ) < (
        other.hop_count,
        other.seed_ordinal,
        other.predecessor_logical_id.as_bytes(),
        direction_rank(other.terminal_direction),
        other.terminal_edge_kind.as_bytes(),
        other.target_logical_id.as_bytes(),
        other_scope_idx,
    )
}

fn origin_with_scope_cmp(left: &GraphCandidate, right: &GraphCandidate) -> Ordering {
    (
        left.target.origin.hop_count,
        left.target.origin.seed_ordinal,
        left.target.origin.predecessor_logical_id.as_bytes(),
        direction_rank(left.target.origin.terminal_direction),
        left.target.origin.terminal_edge_kind.as_bytes(),
        left.target.origin.target_logical_id.as_bytes(),
        left.scope_idx,
    )
        .cmp(&(
            right.target.origin.hop_count,
            right.target.origin.seed_ordinal,
            right.target.origin.predecessor_logical_id.as_bytes(),
            direction_rank(right.target.origin.terminal_direction),
            right.target.origin.terminal_edge_kind.as_bytes(),
            right.target.origin.target_logical_id.as_bytes(),
            right.scope_idx,
        ))
}

fn origin_with_scope_gt_keyset(
    origin: &GraphOriginV1,
    scope_idx: u32,
    keyset: &GraphExpandKeyset,
) -> bool {
    origin_key_with_scope_gt_keyset(
        origin.hop_count,
        origin.seed_ordinal,
        &origin.predecessor_logical_id,
        origin.terminal_direction,
        &origin.terminal_edge_kind,
        &origin.target_logical_id,
        scope_idx,
        keyset,
    )
}

#[allow(clippy::too_many_arguments)]
fn origin_key_with_scope_gt_keyset(
    hop_count: u32,
    seed_ordinal: u32,
    predecessor_logical_id: &str,
    terminal_direction: TraversalDirection,
    terminal_edge_kind: &str,
    target_logical_id: &str,
    scope_idx: u32,
    keyset: &GraphExpandKeyset,
) -> bool {
    (
        hop_count,
        seed_ordinal,
        predecessor_logical_id.as_bytes(),
        direction_rank(terminal_direction),
        terminal_edge_kind.as_bytes(),
        target_logical_id.as_bytes(),
        scope_idx,
    ) > (
        keyset.hop_count,
        keyset.seed_ordinal,
        keyset.predecessor_logical_id.as_bytes(),
        keyset.terminal_direction,
        keyset.terminal_edge_kind.as_bytes(),
        keyset.target_logical_id.as_bytes(),
        keyset.target_scope_index,
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StreamingD1KindBound<'a> {
    /// Unconstrained `kind`: streams in `(kind ASC, target ASC)` covering-index order.
    Any,
    /// Strict lower bound `kind > k`: streams in `(kind ASC, target ASC)` covering-index order.
    Gt(&'a str),
    /// Fixed equality `kind = k` with optional `target > after_target`: streams in `target ASC`
    /// order using a true 4-column B-tree seek with zero temp B-tree.
    Eq { kind: &'a str, after_target: Option<&'a str> },
}

pub(crate) struct StreamingD1ArmQuery {
    pub(crate) sql: String,
    pub(crate) params: Vec<rusqlite::types::Value>,
}

/// Build one Schema-42 covering-index streaming keyset query for `max_depth == 1` + `Current`.
///
/// Every variant locks `INDEXED BY canonical_edges_scope_{from,to}_active_idx` and matches
/// the index's `(scope, from_id/to_id, kind, to_id/from_id)` sort order so SQLite performs a
/// direct B-tree seek with zero `USE TEMP B-TREE FOR ORDER BY`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_streaming_d1_arm_query(
    seed_logical_id: &str,
    hop_scope: &str,
    request_direction: TraversalDirection,
    arm_dir: TraversalDirection,
    kind_bound: StreamingD1KindBound<'_>,
    edge_now: i64,
    pushed_edge_predicates: &[&PropertyPredicate],
) -> StreamingD1ArmQuery {
    use rusqlite::types::Value;

    let (index_name, anchor_col, target_col, self_loop_guard) = match arm_dir {
        TraversalDirection::Outgoing => {
            ("canonical_edges_scope_from_active_idx", "from_id", "to_id", "")
        }
        TraversalDirection::Incoming => (
            "canonical_edges_scope_to_active_idx",
            "to_id",
            "from_id",
            if request_direction == TraversalDirection::Both {
                " AND canonical_edges.from_id!=?1"
            } else {
                ""
            },
        ),
        TraversalDirection::Both => {
            unreachable!("streaming arms expand Outgoing and Incoming separately")
        }
    };

    let mut params = vec![
        Value::Text(seed_logical_id.to_string()),
        Value::Text(hop_scope.to_string()),
        Value::Integer(edge_now),
    ];
    let mut extra_where = String::new();
    let order_by = match kind_bound {
        StreamingD1KindBound::Any => {
            format!("ORDER BY canonical_edges.kind ASC, canonical_edges.{target_col} ASC")
        }
        StreamingD1KindBound::Gt(after_kind) => {
            params.push(Value::Text(after_kind.to_string()));
            let k_idx = params.len();
            extra_where.push_str(&format!(" AND canonical_edges.kind>?{k_idx}"));
            format!("ORDER BY canonical_edges.kind ASC, canonical_edges.{target_col} ASC")
        }
        StreamingD1KindBound::Eq { kind, after_target } => {
            params.push(Value::Text(kind.to_string()));
            let k_idx = params.len();
            extra_where.push_str(&format!(" AND canonical_edges.kind=?{k_idx}"));
            if let Some(after_target) = after_target {
                params.push(Value::Text(after_target.to_string()));
                let t_idx = params.len();
                extra_where.push_str(&format!(" AND canonical_edges.{target_col}>?{t_idx}"));
            }
            format!("ORDER BY canonical_edges.{target_col} ASC")
        }
    };
    extra_where.push_str(
        " AND (canonical_edges.t_valid IS NULL OR canonical_edges.t_valid<=?3) \
          AND (canonical_edges.t_invalid IS NULL OR canonical_edges.t_invalid>?3)",
    );
    for (idx, pred) in pushed_edge_predicates.iter().enumerate() {
        append_cpv_exists_prefilter(
            "edge",
            "canonical_edges.write_cursor",
            &format!("cpv_s{idx}"),
            pred,
            &mut params,
            &mut extra_where,
        );
    }
    let sql = format!(
        "SELECT canonical_edges.write_cursor,canonical_edges.kind,canonical_edges.{target_col},\
                canonical_edges.logical_id,canonical_edges.t_invalid,canonical_edges.properties \
         FROM canonical_edges INDEXED BY {index_name} \
         WHERE canonical_edges.scope=?2 AND canonical_edges.{anchor_col}=?1{self_loop_guard} \
           AND canonical_edges.superseded_at IS NULL{extra_where} \
         {order_by}"
    );
    StreamingD1ArmQuery { sql, params }
}

struct StreamingWinningEdge {
    logical_id: Option<String>,
    write_cursor: u64,
    properties: Option<crate::properties::PropertyMap>,
}

struct StreamingEdgeGroup {
    kind: String,
    target_id: String,
    best_edge: Option<StreamingWinningEdge>,
    probe_rejected: bool,
}

/// Check whether an earlier qualifying edge (in exact public origin order) already reached
/// `target_id` in `hop_scope`. Every raw SQLite row fetched charges `work_units += 1` so
/// `max_work_units` can never be bypassed, and every row is checked against `t_valid`,
/// `t_invalid`, and inline `edge_predicates` so a rejected earlier edge never suppresses
/// `target_id`.
#[allow(clippy::too_many_arguments)]
fn has_earlier_qualifying_edge(
    tx: &Connection,
    request: &GraphExpandRequestV1,
    seeds: &[ResolvedGraphSeedV1],
    seed_entries: &[ResolvedSeedInternal],
    current_seed_index: usize,
    hop_scope: &str,
    current_dir: TraversalDirection,
    current_kind: &str,
    target_id: &str,
    sorted_edge_kinds: &[&str],
    edge_now: i64,
    pushed_edge_predicates: &[&PropertyPredicate],
    work_units: &mut u64,
) -> Result<bool, EngineError> {
    use rusqlite::types::Value;

    let check_arm = |anchor_id: &str,
                     check_dir: TraversalDirection,
                     kind_upper_exclusive: Option<&str>,
                     work_units: &mut u64|
     -> Result<bool, EngineError> {
        let run_probe =
            |sql: &str, params: &[Value], work_units: &mut u64| -> Result<bool, EngineError> {
                let mut stmt = tx.prepare_cached(sql).map_err(|_| EngineError::Storage)?;
                let mut rows = stmt
                    .query(rusqlite::params_from_iter(params.iter()))
                    .map_err(|_| EngineError::Storage)?;
                while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
                    *work_units = work_units.saturating_add(1);
                    if *work_units > request.max_work_units {
                        return Err(graph_error(
                            GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded,
                            "/maxWorkUnits",
                        ));
                    }
                    let t_invalid: Option<i64> = row.get(0).map_err(|_| EngineError::Storage)?;
                    if t_invalid.is_some_and(|inv| inv <= edge_now) {
                        continue;
                    }
                    if !request.edge_predicates.is_empty() {
                        let props = crate::properties::decode_properties_row_col(row, 1)
                            .map_err(|_| EngineError::Storage)?;
                        if !request
                            .edge_predicates
                            .iter()
                            .all(|pred| eval_property_predicate(props.as_ref(), pred))
                        {
                            continue;
                        }
                    }
                    return Ok(true);
                }
                Ok(false)
            };

        if !sorted_edge_kinds.is_empty() {
            // Exact 4-column B-tree point seek per allowed kind.
            let (index_name, anchor_col, target_col) = match check_dir {
                TraversalDirection::Outgoing => {
                    ("canonical_edges_scope_from_active_idx", "from_id", "to_id")
                }
                TraversalDirection::Incoming => {
                    ("canonical_edges_scope_to_active_idx", "to_id", "from_id")
                }
                TraversalDirection::Both => unreachable!(),
            };
            for &k in sorted_edge_kinds {
                if kind_upper_exclusive.is_some_and(|lim| k >= lim) {
                    break;
                }
                let mut params = vec![
                    Value::Text(hop_scope.to_string()),
                    Value::Text(anchor_id.to_string()),
                    Value::Text(k.to_string()),
                    Value::Text(target_id.to_string()),
                    Value::Integer(edge_now),
                ];
                let mut extra_where = String::from(
                    " AND (canonical_edges.t_valid IS NULL OR canonical_edges.t_valid<=?5) \
                      AND (canonical_edges.t_invalid IS NULL OR canonical_edges.t_invalid>?5)",
                );
                for (idx, pred) in pushed_edge_predicates.iter().enumerate() {
                    append_cpv_exists_prefilter(
                        "edge",
                        "canonical_edges.write_cursor",
                        &format!("cpv_p{idx}"),
                        pred,
                        &mut params,
                        &mut extra_where,
                    );
                }
                let sql = format!(
                    "SELECT canonical_edges.t_invalid,canonical_edges.properties \
                     FROM canonical_edges INDEXED BY {index_name} \
                     WHERE canonical_edges.scope=?1 AND canonical_edges.{anchor_col}=?2 \
                       AND canonical_edges.superseded_at IS NULL \
                       AND canonical_edges.kind=?3 AND canonical_edges.{target_col}=?4{extra_where}"
                );
                if run_probe(&sql, &params, work_units)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }

        // Unconstrained edge_kinds: seek from the spoke (`target_id`) side using the reverse
        // covering index so superhubs at `anchor_id` are never scanned.
        let (rev_index, rev_target_col, rev_anchor_col) = match check_dir {
            TraversalDirection::Outgoing => {
                // Edge is (anchor_id -> target_id): seek to_active_idx on (scope, to_id=target_id, [kind<lim], from_id=anchor_id).
                ("canonical_edges_scope_to_active_idx", "to_id", "from_id")
            }
            TraversalDirection::Incoming => {
                // Edge is (target_id -> anchor_id): seek from_active_idx on (scope, from_id=target_id, [kind<lim], to_id=anchor_id).
                ("canonical_edges_scope_from_active_idx", "from_id", "to_id")
            }
            TraversalDirection::Both => unreachable!(),
        };
        let mut params = vec![
            Value::Text(hop_scope.to_string()),
            Value::Text(target_id.to_string()),
            Value::Text(anchor_id.to_string()),
            Value::Integer(edge_now),
        ];
        let mut extra_where = String::new();
        if let Some(lim) = kind_upper_exclusive {
            params.push(Value::Text(lim.to_string()));
            let k_idx = params.len();
            extra_where.push_str(&format!(" AND canonical_edges.kind<?{k_idx}"));
        }
        extra_where.push_str(
            " AND (canonical_edges.t_valid IS NULL OR canonical_edges.t_valid<=?4) \
              AND (canonical_edges.t_invalid IS NULL OR canonical_edges.t_invalid>?4)",
        );
        for (idx, pred) in pushed_edge_predicates.iter().enumerate() {
            append_cpv_exists_prefilter(
                "edge",
                "canonical_edges.write_cursor",
                &format!("cpv_r{idx}"),
                pred,
                &mut params,
                &mut extra_where,
            );
        }
        let sql = format!(
            "SELECT canonical_edges.t_invalid,canonical_edges.properties \
             FROM canonical_edges INDEXED BY {rev_index} \
             WHERE canonical_edges.scope=?1 AND canonical_edges.{rev_target_col}=?2 \
               AND canonical_edges.superseded_at IS NULL \
               AND canonical_edges.{rev_anchor_col}=?3{extra_where}"
        );
        run_probe(&sql, &params, work_units)
    };

    // 1. Earlier seeds in the same hop_scope (all allowed directions & kinds).
    let allowed_dirs: &[TraversalDirection] = match request.direction {
        TraversalDirection::Outgoing => &[TraversalDirection::Outgoing],
        TraversalDirection::Incoming => &[TraversalDirection::Incoming],
        TraversalDirection::Both => &[TraversalDirection::Outgoing, TraversalDirection::Incoming],
    };
    for prev_idx in 0..current_seed_index {
        if seed_entries[prev_idx].scopes[0] != hop_scope {
            continue;
        }
        for &dir in allowed_dirs {
            if check_arm(&seeds[prev_idx].logical_id, dir, None, work_units)? {
                return Ok(true);
            }
        }
    }

    // 2. Current seed's Outgoing arm when currently scanning Incoming under Both.
    if current_dir == TraversalDirection::Incoming && request.direction == TraversalDirection::Both
    {
        if check_arm(
            &seeds[current_seed_index].logical_id,
            TraversalDirection::Outgoing,
            None,
            work_units,
        )? {
            return Ok(true);
        }
    }

    // 3. Current seed + current direction for earlier kinds (`kind < current_kind`).
    let can_have_earlier_kind = sorted_edge_kinds.is_empty()
        || sorted_edge_kinds.first().is_some_and(|&first| first < current_kind);
    if can_have_earlier_kind
        && check_arm(
            &seeds[current_seed_index].logical_id,
            current_dir,
            Some(current_kind),
            work_units,
        )?
    {
        return Ok(true);
    }

    Ok(false)
}

/// Schema-42 covering-index streaming depth-1 execution path (`max_depth == 1`, `Current`,
/// single-scope-per-seed). Streams edges lazily in exact public origin order without
/// materializing high-fanout hubs, stopping immediately on `result_limit + 1` surviving targets.
#[allow(clippy::too_many_arguments)]
fn execute_depth1_streaming(
    tx: &Connection,
    request: &GraphExpandRequestV1,
    context: &frozen_read::ReadContextV1,
    view: FrozenView,
    scope: &crate::scope::ScopePredicate,
    seeds: &[ResolvedGraphSeedV1],
    seed_entries: &[ResolvedSeedInternal],
    all_seed_ids: &HashSet<(String, String)>,
    after_keyset: Option<&GraphExpandKeyset>,
    pushed_edge_predicates: &[&PropertyPredicate],
    pushed_target_predicates: &[&PropertyPredicate],
    #[cfg(feature = "test-hooks")] test_controls: &GraphExpandReaderControlsForTest,
) -> Result<(Vec<GraphCandidate>, u64), EngineError> {
    let result_limit = request.result_limit as usize;
    let retain_cap = result_limit.saturating_add(1);
    let edge_now = view.edge_now();
    let mut work_units = 0_u64;
    let mut selected: Vec<GraphCandidate> = Vec::with_capacity(retain_cap);
    let mut emitted_this_page: HashSet<(String, String)> = HashSet::new();
    let mut rejected_targets: HashSet<(String, String)> = HashSet::new();

    let mut sorted_edge_kinds: Vec<&str> = request.edge_kinds.iter().map(String::as_str).collect();
    sorted_edge_kinds.sort_unstable();
    sorted_edge_kinds.dedup();

    let can_revisit_target = sorted_edge_kinds.len() != 1
        || request.direction == TraversalDirection::Both
        || seeds.len() > 1;
    let need_earlier_dedup = after_keyset.is_some() && can_revisit_target;

    let directions: &[TraversalDirection] = match request.direction {
        TraversalDirection::Outgoing => &[TraversalDirection::Outgoing],
        TraversalDirection::Incoming => &[TraversalDirection::Incoming],
        TraversalDirection::Both => &[TraversalDirection::Outgoing, TraversalDirection::Incoming],
    };

    #[cfg(feature = "test-hooks")]
    observe_retained_graph_state(test_controls, 0, seed_entries.len(), all_seed_ids.len(), 0);

    'outer: for (seed_index, seed_entry) in seed_entries.iter().enumerate() {
        let seed = &seeds[seed_index];
        if let Some(after) = after_keyset {
            if seed.seed_ordinal < after.seed_ordinal {
                continue;
            }
        }
        let hop_scope = &seed_entry.scopes[0];
        let hop_scope_idx = scope_index_for(scope, hop_scope).ok_or(EngineError::Storage)?;
        let hop_scope_predicate = crate::scope::ScopePredicate::single_for_query(hop_scope);

        for &arm_dir in directions {
            let after_on_this_seed =
                after_keyset.filter(|after| after.seed_ordinal == seed.seed_ordinal);
            if let Some(after) = after_on_this_seed {
                if direction_rank(arm_dir) < after.terminal_direction {
                    continue;
                }
            }
            let after_on_this_arm: Option<(&str, &str)> = after_on_this_seed
                .filter(|after| direction_rank(arm_dir) == after.terminal_direction)
                .map(|after| (after.terminal_edge_kind.as_str(), after.target_logical_id.as_str()));

            // Build the exact ordered list of covering-index sub-queries for this (seed, dir).
            let mut sub_bounds: Vec<StreamingD1KindBound<'_>> = Vec::new();
            if sorted_edge_kinds.is_empty() {
                if let Some((after_kind, after_target)) = after_on_this_arm {
                    sub_bounds.push(StreamingD1KindBound::Eq {
                        kind: after_kind,
                        after_target: Some(after_target),
                    });
                    sub_bounds.push(StreamingD1KindBound::Gt(after_kind));
                } else {
                    sub_bounds.push(StreamingD1KindBound::Any);
                }
            } else {
                for &k in &sorted_edge_kinds {
                    if let Some((after_kind, after_target)) = after_on_this_arm {
                        if k < after_kind {
                            continue;
                        }
                        if k == after_kind {
                            sub_bounds.push(StreamingD1KindBound::Eq {
                                kind: k,
                                after_target: Some(after_target),
                            });
                        } else {
                            sub_bounds
                                .push(StreamingD1KindBound::Eq { kind: k, after_target: None });
                        }
                    } else {
                        sub_bounds.push(StreamingD1KindBound::Eq { kind: k, after_target: None });
                    }
                }
            }

            let evaluate_group = |group: &StreamingEdgeGroup,
                                  work_units: &mut u64,
                                  selected: &mut Vec<GraphCandidate>,
                                  emitted_this_page: &mut HashSet<(String, String)>,
                                  rejected_targets: &mut HashSet<(String, String)>|
             -> Result<bool, EngineError> {
                let Some(winning) = group.best_edge.as_ref() else {
                    return Ok(false);
                };
                let next_key = (hop_scope.clone(), group.target_id.clone());
                if all_seed_ids.contains(&next_key)
                    || emitted_this_page.contains(&next_key)
                    || rejected_targets.contains(&next_key)
                {
                    return Ok(false);
                }
                let Some(LoadedNodeRow {
                    kind,
                    body,
                    write_cursor,
                    properties: node_properties,
                    scope: _,
                }) = load_node(
                    tx,
                    &group.target_id,
                    view,
                    &context.eligibility,
                    &hop_scope_predicate,
                    pushed_target_predicates,
                    ResolvedHistoryCursor::Current,
                )?
                else {
                    if can_revisit_target && rejected_targets.len() < 4096 {
                        rejected_targets.insert(next_key);
                    }
                    return Ok(false);
                };
                if (!request.target_kinds.is_empty() && !request.target_kinds.contains(&kind))
                    || (!request.target_predicates.is_empty()
                        && !request
                            .target_predicates
                            .iter()
                            .all(|pred| eval_property_predicate(node_properties.as_ref(), pred)))
                {
                    if can_revisit_target && rejected_targets.len() < 4096 {
                        rejected_targets.insert(next_key);
                    }
                    return Ok(false);
                }
                if need_earlier_dedup
                    && has_earlier_qualifying_edge(
                        tx,
                        request,
                        seeds,
                        seed_entries,
                        seed_index,
                        hop_scope,
                        arm_dir,
                        &group.kind,
                        &group.target_id,
                        &sorted_edge_kinds,
                        edge_now,
                        pushed_edge_predicates,
                        work_units,
                    )?
                {
                    if rejected_targets.len() < 4096 {
                        rejected_targets.insert(next_key);
                    }
                    return Ok(false);
                }
                let origin = GraphOriginV1 {
                    schema_version: 1,
                    seed_logical_id: seed.logical_id.clone(),
                    seed_ordinal: seed.seed_ordinal,
                    predecessor_logical_id: seed.logical_id.clone(),
                    target_logical_id: group.target_id.clone(),
                    hop_count: 1,
                    terminal_edge_kind: group.kind.clone(),
                    terminal_direction: arm_dir,
                    terminal_edge_properties: winning.properties.clone(),
                };
                emitted_this_page.insert(next_key);
                selected.push(GraphCandidate {
                    target: GraphTargetV1 {
                        schema_version: 1,
                        logical_id: group.target_id.clone(),
                        kind,
                        body,
                        write_cursor,
                        properties: node_properties,
                        origin,
                    },
                    terminal_edge_cursor: winning.write_cursor,
                    scope_idx: hop_scope_idx,
                });
                Ok(true)
            };

            for kind_bound in sub_bounds {
                let query = build_streaming_d1_arm_query(
                    &seed.logical_id,
                    hop_scope,
                    request.direction,
                    arm_dir,
                    kind_bound,
                    edge_now,
                    pushed_edge_predicates,
                );
                let mut stmt = tx.prepare_cached(&query.sql).map_err(|_| EngineError::Storage)?;
                let mut rows = stmt
                    .query(rusqlite::params_from_iter(query.params.iter()))
                    .map_err(|_| EngineError::Storage)?;
                let mut pending: Option<StreamingEdgeGroup> = None;

                while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
                    work_units = work_units.saturating_add(1);
                    if work_units > request.max_work_units {
                        return Err(graph_error(
                            GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded,
                            "/maxWorkUnits",
                        ));
                    }
                    let edge_cursor =
                        u64::try_from(row.get::<_, i64>(0).map_err(|_| EngineError::Storage)?)
                            .unwrap_or(0);
                    let kind: String = row.get(1).map_err(|_| EngineError::Storage)?;
                    let target_id: String = row.get(2).map_err(|_| EngineError::Storage)?;
                    let logical_id: Option<String> =
                        row.get(3).map_err(|_| EngineError::Storage)?;
                    let t_invalid: Option<i64> = row.get(4).map_err(|_| EngineError::Storage)?;
                    let properties = crate::properties::decode_properties_row_col(row, 5)
                        .map_err(|_| EngineError::Storage)?;

                    let same_group = pending
                        .as_ref()
                        .is_some_and(|g| g.kind == kind && g.target_id == target_id);
                    if !same_group {
                        if let Some(prev) = pending.take() {
                            if !prev.probe_rejected && prev.best_edge.is_some() {
                                let _ = evaluate_group(
                                    &prev,
                                    &mut work_units,
                                    &mut selected,
                                    &mut emitted_this_page,
                                    &mut rejected_targets,
                                )?;
                                #[cfg(feature = "test-hooks")]
                                observe_retained_graph_state(
                                    test_controls,
                                    1,
                                    seed_entries.len(),
                                    all_seed_ids.len(),
                                    selected.len(),
                                );
                                if selected.len() >= retain_cap {
                                    break 'outer;
                                }
                            }
                        }
                        pending = Some(StreamingEdgeGroup {
                            kind,
                            target_id,
                            best_edge: None,
                            probe_rejected: false,
                        });
                    }

                    let group = pending.as_mut().expect("pending initialized");
                    if group.probe_rejected {
                        continue;
                    }
                    if t_invalid.is_some_and(|inv| inv <= edge_now) {
                        continue;
                    }
                    if !request.edge_predicates.is_empty()
                        && !request
                            .edge_predicates
                            .iter()
                            .all(|pred| eval_property_predicate(properties.as_ref(), pred))
                    {
                        continue;
                    }
                    let candidate_edge =
                        StreamingWinningEdge { logical_id, write_cursor: edge_cursor, properties };
                    let replace = match group.best_edge.as_ref() {
                        None => true,
                        Some(existing) => {
                            (
                                candidate_edge.logical_id.as_deref().unwrap_or("").as_bytes(),
                                candidate_edge.write_cursor,
                            ) < (
                                existing.logical_id.as_deref().unwrap_or("").as_bytes(),
                                existing.write_cursor,
                            )
                        }
                    };
                    if replace {
                        group.best_edge = Some(candidate_edge);
                    }

                    // Once `result_limit` returned targets are finalized, the `(result_limit + 1)`-th
                    // target is only a `has_more` probe (its winning edge is truncated away), so
                    // verify it immediately on its first qualifying edge to stop without reading an
                    // extra row (`work_units == result_limit + 1` exact on unique-edge hubs).
                    if selected.len() == result_limit && group.best_edge.is_some() {
                        let accepted = evaluate_group(
                            group,
                            &mut work_units,
                            &mut selected,
                            &mut emitted_this_page,
                            &mut rejected_targets,
                        )?;
                        #[cfg(feature = "test-hooks")]
                        observe_retained_graph_state(
                            test_controls,
                            1,
                            seed_entries.len(),
                            all_seed_ids.len(),
                            selected.len(),
                        );
                        if accepted && selected.len() >= retain_cap {
                            break 'outer;
                        }
                        group.probe_rejected = true;
                    }
                }

                drop(rows);
                drop(stmt);

                if let Some(prev) = pending.take() {
                    if !prev.probe_rejected && prev.best_edge.is_some() {
                        let _ = evaluate_group(
                            &prev,
                            &mut work_units,
                            &mut selected,
                            &mut emitted_this_page,
                            &mut rejected_targets,
                        )?;
                        #[cfg(feature = "test-hooks")]
                        observe_retained_graph_state(
                            test_controls,
                            1,
                            seed_entries.len(),
                            all_seed_ids.len(),
                            selected.len(),
                        );
                        if selected.len() >= retain_cap {
                            break 'outer;
                        }
                    }
                }
                #[cfg(feature = "test-hooks")]
                observe_current_rss_peak(test_controls);
            }
        }
    }

    #[cfg(feature = "test-hooks")]
    observe_current_rss_peak(test_controls);
    #[cfg(feature = "test-hooks")]
    observe_retained_graph_state(
        test_controls,
        0,
        seed_entries.len(),
        all_seed_ids.len(),
        selected.len(),
    );

    Ok((selected, work_units))
}

fn map_projection_origin(origin: ProjectionGenerationOriginV1) -> GraphProjectionOriginV1 {
    match origin {
        ProjectionGenerationOriginV1::Fresh => GraphProjectionOriginV1::Fresh,
        ProjectionGenerationOriginV1::LegacyUnverified => GraphProjectionOriginV1::LegacyUnverified,
        ProjectionGenerationOriginV1::Configuration => GraphProjectionOriginV1::Configuration,
        ProjectionGenerationOriginV1::Rebuild => GraphProjectionOriginV1::Rebuild,
    }
}

fn map_projection_readiness(readiness: ProjectionReadinessV1) -> GraphProjectionReadinessV1 {
    match readiness {
        ProjectionReadinessV1::Ready => GraphProjectionReadinessV1::Ready,
        ProjectionReadinessV1::Processing => GraphProjectionReadinessV1::Processing,
        ProjectionReadinessV1::Blocked => GraphProjectionReadinessV1::Blocked,
        ProjectionReadinessV1::Degraded => GraphProjectionReadinessV1::Degraded,
    }
}

fn resolve_seeds(
    tx: &Connection,
    request: &GraphExpandRequestV1,
    view: FrozenView,
    filter: &SearchFilter,
    scope: &crate::scope::ScopePredicate,
    stop_words: &StopWordSet,
    history_cursor: ResolvedHistoryCursor,
) -> Result<Vec<ResolvedSeedInternal>, EngineError> {
    match &request.seed {
        GraphSeedV1::Explicit { logical_ids, .. } => logical_ids
            .iter()
            .enumerate()
            .map(|(index, id)| {
                let mut matched_scopes = Vec::new();
                if scope.read_scopes().len() <= 1 {
                    if let Some(loaded) =
                        load_node(tx, &id.value, view, filter, scope, &[], history_cursor)?
                    {
                        matched_scopes.push(loaded.scope);
                    }
                } else {
                    for candidate_scope in scope.read_scopes() {
                        let single =
                            crate::scope::ScopePredicate::single_for_query(candidate_scope);
                        if load_node(tx, &id.value, view, filter, &single, &[], history_cursor)?
                            .is_some()
                        {
                            matched_scopes.push(candidate_scope.clone());
                        }
                    }
                }
                if matched_scopes.is_empty() {
                    return Err(graph_error(
                        GraphExpansionErrorReasonV1::GraphSeedUnavailable,
                        format!("/seed/logicalIds/{index}"),
                    ));
                }
                Ok(ResolvedSeedInternal {
                    public: ResolvedGraphSeedV1 {
                        schema_version: 1,
                        logical_id: id.value.clone(),
                        seed_ordinal: u32::try_from(index).unwrap_or(u32::MAX),
                        query_score: None,
                    },
                    scopes: matched_scopes,
                })
            })
            .collect(),
        GraphSeedV1::Query { text, ranked_limit, .. } => {
            let compiled = compile_text_query_with(text, stop_words);
            let (sql, params) = match history_cursor {
                ResolvedHistoryCursor::Current => {
                    let mut params = vec![rusqlite::types::Value::Text(compiled.match_expression)];
                    if let Some(now) = view.now_param() {
                        params.push(rusqlite::types::Value::Integer(now));
                    }
                    let mut scope_sql = String::new();
                    scope.append_sql_values("cn.scope", &mut scope_sql, &mut params);
                    let eligibility = crate::filter::append_node_eligibility_sql_view(
                        tx,
                        Some(filter),
                        "cn",
                        &mut params,
                        &view.view,
                    )
                    .map_err(|_| EngineError::Storage)?;
                    params.push(rusqlite::types::Value::Integer(i64::from(*ranked_limit)));
                    let limit_index = params.len();
                    let sql = format!(
                        "SELECT cn.logical_id,bm25(search_index),cn.scope FROM search_index JOIN canonical_nodes cn ON cn.write_cursor=search_index.write_cursor WHERE search_index MATCH ?1 AND cn.logical_id IS NOT NULL AND ({scope_sql}){}{}{} ORDER BY bm25(search_index),search_index.write_cursor LIMIT ?{limit_index}",
                        view.node_sql("cn", 2), eligibility, ""
                    );
                    (sql, params)
                }
                ResolvedHistoryCursor::AsOf(as_of) => {
                    let mut params = vec![
                        rusqlite::types::Value::Text(compiled.match_expression),
                        rusqlite::types::Value::Integer(as_of_sql_i64(as_of)),
                    ];
                    let now_idx = if let Some(now) = view.now_param() {
                        params.push(rusqlite::types::Value::Integer(now));
                        params.len()
                    } else {
                        0
                    };
                    let mut scope_sql = String::new();
                    scope.append_sql_values("cn.scope", &mut scope_sql, &mut params);
                    let eligibility = crate::filter::append_node_eligibility_sql_historical(
                        tx,
                        Some(filter),
                        "cn",
                        &mut params,
                    )
                    .map_err(|_| EngineError::Storage)?;
                    params.push(rusqlite::types::Value::Integer(i64::from(*ranked_limit)));
                    let limit_index = params.len();
                    let validity_sql = view.validity_sql("cn", now_idx);
                    let dep_eligibility_sql =
                        crate::dependency_closure::read_eligibility_sql_historical_for_cursor(
                            "cn.write_cursor",
                            2,
                            now_idx,
                            view.view.include_out_of_window,
                        );
                    let sql = format!(
                        "SELECT cn.logical_id,bm25(search_index),cn.scope \
                         FROM search_index \
                         JOIN canonical_nodes cn ON cn.write_cursor=search_index.write_cursor \
                         WHERE search_index MATCH ?1 AND cn.logical_id IS NOT NULL \
                           AND ({scope_sql}) \
                           AND cn.write_cursor<=?2 \
                           AND (cn.superseded_at IS NULL OR cn.superseded_at>?2) \
                           AND cn.state='active' \
                           AND NOT EXISTS(\
                             SELECT 1 FROM canonical_nodes cur \
                             WHERE cur.scope=cn.scope \
                               AND cur.logical_id=cn.logical_id \
                               AND cur.superseded_at IS NULL \
                               AND cur.state!='active'\
                           ){validity_sql}{dep_eligibility_sql}{eligibility} \
                         ORDER BY bm25(search_index),search_index.write_cursor LIMIT ?{limit_index}"
                    );
                    (sql, params)
                }
            };
            let mut statement = tx.prepare(&sql).map_err(|_| {
                graph_error(GraphExpansionErrorReasonV1::GraphProjectionUnavailable, "/projection")
            })?;
            let rows = statement
                .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                    Ok((row.get::<_, String>(0)?, -row.get::<_, f64>(1)?, row.get::<_, String>(2)?))
                })
                .map_err(|_| {
                    graph_error(
                        GraphExpansionErrorReasonV1::GraphProjectionUnavailable,
                        "/projection",
                    )
                })?;
            let mut seen = HashSet::new();
            let mut seeds = Vec::new();
            for row in rows {
                let (logical_id, score, row_scope) = row.map_err(|_| EngineError::Storage)?;
                if seen.insert((row_scope.clone(), logical_id.clone())) {
                    seeds.push(ResolvedSeedInternal {
                        public: ResolvedGraphSeedV1 {
                            schema_version: 1,
                            logical_id,
                            seed_ordinal: u32::try_from(seeds.len()).unwrap_or(u32::MAX),
                            query_score: Some(score),
                        },
                        scopes: vec![row_scope],
                    });
                }
            }
            Ok(seeds)
        }
    }
}

/// [`read_graph_expand_with_stop_words_in_tx`] with the built-in stop list,
/// for in-crate tests that drive the reader transaction directly.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_graph_expand_in_tx(
    reader: &mut Connection,
    request: &GraphExpandRequestV1,
    scope: &crate::scope::ScopePredicate,
    frozen_binding: Option<&frozen_read::FrozenReadBinding>,
    projection_runtime_state: ProjectionRuntimeStateV1,
    evidence_authority: Option<&crate::evidence::GraphEvidenceAuthority>,
    #[cfg(feature = "test-hooks")] test_controls: &GraphExpandReaderControlsForTest,
    attribution: &std::sync::Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> Result<GraphExpandResultV1, EngineError> {
    let local_status_cache = projection_generation::ProjectionGenerationStatusCache::new(
        1,
        false,
        #[cfg(feature = "test-hooks")]
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        #[cfg(feature = "test-hooks")]
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        #[cfg(feature = "test-hooks")]
        std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
    );
    read_graph_expand_with_stop_words_in_tx(
        reader,
        request,
        scope,
        frozen_binding,
        projection_runtime_state,
        evidence_authority,
        #[cfg(feature = "test-hooks")]
        test_controls,
        &StopWordSet::default(),
        &local_status_cache,
        projection_generation::StatusCacheConnectionSlot::ReaderWorker(0),
        attribution,
        worker_idx,
    )
}

// Reader dispatch keeps each snapshot, evidence, attribution, and test seam explicit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_graph_expand_with_stop_words_in_tx(
    reader: &mut Connection,
    request: &GraphExpandRequestV1,
    scope: &crate::scope::ScopePredicate,
    frozen_binding: Option<&frozen_read::FrozenReadBinding>,
    projection_runtime_state: ProjectionRuntimeStateV1,
    evidence_authority: Option<&crate::evidence::GraphEvidenceAuthority>,
    #[cfg(feature = "test-hooks")] test_controls: &GraphExpandReaderControlsForTest,
    stop_words: &StopWordSet,
    status_cache: &projection_generation::ProjectionGenerationStatusCache,
    status_slot: projection_generation::StatusCacheConnectionSlot,
    attribution: &std::sync::Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> Result<GraphExpandResultV1, EngineError> {
    #[cfg(feature = "test-hooks")]
    if let Some(rendezvous) = test_controls.rendezvous.as_ref() {
        rendezvous.fire(GraphExpandRendezvousPhase::BeforePin);
    }
    let observed_epoch = status_cache.snapshot_epoch()?;
    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)
        .map_err(|_| EngineError::Storage)?;
    #[cfg(feature = "test-hooks")]
    observe_current_rss_peak(test_controls);
    let (context, read_mode) = match &request.context {
        GraphReadContextV1::Current { context, .. } => (context, GraphReadModeV1::Current),
        GraphReadContextV1::Frozen { context, .. } => (&context.context, GraphReadModeV1::Frozen),
    };
    if let Some(binding) = frozen_binding {
        frozen_read::validate_snapshot(
            &tx,
            context,
            binding,
            scope,
            frozen_read::ReadSurface::GraphOrEdge,
        )?;
    } else {
        tx.prepare_cached(
            "SELECT generation FROM _fathomdb_read_visibility_state WHERE singleton = 1",
        )
        .and_then(|mut stmt| stmt.query_row([], |row| row.get::<_, i64>(0)))
        .map_err(|_| EngineError::Storage)?;
    }
    #[cfg(feature = "test-hooks")]
    if let Some(rendezvous) = test_controls.rendezvous.as_ref() {
        rendezvous.fire(GraphExpandRendezvousPhase::AfterPin);
    }

    validate_filter_attributes_on_snapshot(&tx, &context.eligibility).map_err(
        |error| match error {
            crate::filter::SnapshotFilterError::InvalidFilter(_) => {
                graph_error(GraphExpansionErrorReasonV1::GraphContextInvalid, "/context")
            }
            crate::filter::SnapshotFilterError::Sqlite(_) => EngineError::Storage,
        },
    )?;
    let include_query_seed_state = matches!(request.seed, GraphSeedV1::Query { .. });
    let request_core_bytes = encode_graph_evidence_request_without_cursor(request);
    let request_digest = expand_request_digest(request, &request_core_bytes);
    let (after_keyset, pinned_effective_valid_at) =
        if let Some(raw_cursor) = request.cursor.as_deref() {
            let expected_snapshot = match &request.context {
                GraphReadContextV1::Frozen { context: frozen, .. } => {
                    ExpectedSnapshotBinding::Frozen(frozen_read::page_context_digest(frozen)?)
                }
                GraphReadContextV1::Current { .. } => {
                    ExpectedSnapshotBinding::Current { include_query_seed_state }
                }
            };
            let verified = verify_cursor(
                &tx,
                raw_cursor,
                GraphCursorOp::GraphExpand,
                request_digest,
                scope,
                request.result_limit,
                expected_snapshot,
            )?;
            let GraphCursorKeyset::Expand(keyset) = verified.keyset else {
                return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
            };
            (Some(keyset), Some(verified.effective_valid_at))
        } else {
            (None, None)
        };
    let view = match (read_mode, pinned_effective_valid_at) {
        (GraphReadModeV1::Current, Some(pinned)) => {
            let mut effective = context.view;
            effective.valid_as_of = Some(pinned);
            effective.freeze()
        }
        _ => context.view.freeze(),
    };
    let history_cursor = resolve_history_cursor(&tx, request)?;
    let seed_entries =
        resolve_seeds(&tx, request, view, &context.eligibility, scope, stop_words, history_cursor)?;
    let seeds: Vec<ResolvedGraphSeedV1> =
        seed_entries.iter().map(|entry| entry.public.clone()).collect();
    let seed_source = match request.seed {
        GraphSeedV1::Query { .. } => GraphSeedSourceV1::Query,
        GraphSeedV1::Explicit { .. } => GraphSeedSourceV1::Explicit,
    };
    let (generation_id, projection_origin, projection_readiness) = if seed_source
        == GraphSeedSourceV1::Query
    {
        let (status, _) = status_cache.get_or_compute(
            &tx,
            status_slot,
            observed_epoch,
            scope,
            projection_runtime_state,
            view.edge_now(),
            false,
        )?;
        {
            let (source_origin, source_readiness) = {
                #[cfg(feature = "test-hooks")]
                if let Some(state) = test_controls.projection_generation {
                    (state.origin, state.readiness)
                } else {
                    (status.origin, status.readiness)
                }
                #[cfg(not(feature = "test-hooks"))]
                (status.origin, status.readiness)
            };
            let (origin, readiness) = {
                #[cfg(feature = "test-hooks")]
                if let Some(state) = test_controls.projection_state {
                    (state.origin, state.readiness)
                } else {
                    (
                        map_projection_origin(source_origin),
                        map_projection_readiness(source_readiness),
                    )
                }
                #[cfg(not(feature = "test-hooks"))]
                (map_projection_origin(source_origin), map_projection_readiness(source_readiness))
            };
            (Some(status.generation_id.as_str().to_string()), origin, readiness)
        }
    } else {
        (None, GraphProjectionOriginV1::NotApplicable, GraphProjectionReadinessV1::NotApplicable)
    };
    let degradation_codes =
        graph_expansion_degradation_codes(seed_source, projection_origin, projection_readiness);

    let (pushed_edge_predicates, pushed_target_predicates): (
        Vec<&PropertyPredicate>,
        Vec<&PropertyPredicate>,
    ) = if matches!(history_cursor, ResolvedHistoryCursor::AsOf(_))
        || (request.edge_predicates.is_empty() && request.target_predicates.is_empty())
    {
        (Vec::new(), Vec::new())
    } else {
        let registry = load_projection_registry(&tx).map_err(|_| EngineError::Storage)?;
        let edge_pushed = request
            .edge_predicates
            .iter()
            .filter(|pred| {
                let mut keys = Vec::new();
                collect_property_predicate_keys(pred, &mut keys);
                !keys.is_empty()
                    && keys.into_iter().all(|key| {
                        registry.get(&(PropertyEntityClass::Edge, key.to_string())).is_some_and(
                            |stored| {
                                stored.roles.contains(&ProjectionRole::Filterable)
                                    && stored.source.is_none()
                            },
                        )
                    })
            })
            .collect();
        let target_pushed = if view.view.include_superseded || view.view.include_inactive {
            Vec::new()
        } else {
            request
                .target_predicates
                .iter()
                .filter(|pred| {
                    let mut keys = Vec::new();
                    collect_property_predicate_keys(pred, &mut keys);
                    !keys.is_empty()
                        && keys.into_iter().all(|key| {
                            registry.get(&(PropertyEntityClass::Node, key.to_string())).is_some_and(
                                |stored| {
                                    stored.roles.contains(&ProjectionRole::Filterable)
                                        && stored.source.is_none()
                                },
                            )
                        })
                })
                .collect()
        };
        (edge_pushed, target_pushed)
    };
    let edge_boundary = match history_cursor {
        ResolvedHistoryCursor::Current => EdgeViewBoundary::Current { edge_now: view.edge_now() },
        ResolvedHistoryCursor::AsOf(as_of) => EdgeViewBoundary::AsOf {
            edge_now: view.edge_now(),
            as_of_cursor: as_of_sql_i64(as_of),
            include_out_of_window: view.view.include_out_of_window,
            check_derived_eligibility: has_dependency_or_closure_rows(&tx, scope)?,
        },
    };

    let all_seed_ids = seed_entries
        .iter()
        .flat_map(|entry| {
            entry
                .scopes
                .iter()
                .map(|seed_scope| (seed_scope.clone(), entry.public.logical_id.clone()))
        })
        .collect::<HashSet<_>>();
    let use_streaming_d1 = request.max_depth == 1
        && matches!(history_cursor, ResolvedHistoryCursor::Current)
        && seed_entries.iter().all(|s| s.scopes.len() == 1);
    let (mut selected, work_units) = if use_streaming_d1 {
        execute_depth1_streaming(
            &tx,
            request,
            context,
            view,
            scope,
            &seeds,
            &seed_entries,
            &all_seed_ids,
            after_keyset.as_ref(),
            &pushed_edge_predicates,
            &pushed_target_predicates,
            #[cfg(feature = "test-hooks")]
            test_controls,
        )?
    } else {
        let retain_cap = (request.result_limit as usize).saturating_add(1);
        let mut work_units = 0_u64;
        let mut candidates: HashMap<(String, String), GraphCandidate> = HashMap::new();
        let mut already_emitted: HashSet<(String, String)> = HashSet::new();
        let mut worst_candidate_id: Option<(String, String)> = None;
        let mut visited_by_seed = seed_entries
            .iter()
            .map(|entry| {
                entry
                    .scopes
                    .iter()
                    .map(|seed_scope| (seed_scope.clone(), entry.public.logical_id.clone()))
                    .collect::<HashSet<_>>()
            })
            .collect::<Vec<_>>();
        let mut frontier = seed_entries
            .iter()
            .enumerate()
            .flat_map(|(index, entry)| {
                entry.scopes.iter().map(move |seed_scope| {
                    (index, seed_scope.clone(), entry.public.logical_id.clone())
                })
            })
            .collect::<Vec<_>>();
        for depth in 0..request.max_depth {
            frontier.sort_by(|left, right| {
                left.0
                    .cmp(&right.0)
                    .then_with(|| left.1.cmp(&right.1))
                    .then_with(|| left.2.as_bytes().cmp(right.2.as_bytes()))
            });
            let current_frontier_len = frontier.len();
            #[cfg(feature = "test-hooks")]
            let current_frontier_states = current_frontier_len;
            let mut next_frontier = Vec::new();
            #[cfg(feature = "test-hooks")]
            observe_retained_graph_state(
                test_controls,
                0,
                current_frontier_states,
                visited_by_seed.iter().map(HashSet::len).sum(),
                candidates.len(),
            );
            for (seed_index, hop_scope, current) in frontier {
                let seed = &seeds[seed_index];
                let remaining = request.max_work_units.saturating_sub(work_units);
                let mut edges = load_incident_edges(
                    &tx,
                    &current,
                    &hop_scope,
                    request.direction,
                    edge_boundary,
                    &request.edge_kinds,
                    &pushed_edge_predicates,
                    remaining.saturating_add(1),
                )?;
                #[cfg(feature = "test-hooks")]
                observe_current_rss_peak(test_controls);
                #[cfg(feature = "test-hooks")]
                observe_retained_graph_state(
                    test_controls,
                    edges.len(),
                    current_frontier_states.saturating_add(next_frontier.len()),
                    visited_by_seed.iter().map(HashSet::len).sum(),
                    candidates.len(),
                );
                if u64::try_from(edges.len()).unwrap_or(u64::MAX) > remaining {
                    return Err(graph_error(
                        GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded,
                        "/maxWorkUnits",
                    ));
                }
                edges.sort_by(|left, right| {
                    let (left_direction, left_next) = direction_and_next(left);
                    let (right_direction, right_next) = direction_and_next(right);
                    (
                        direction_rank(left_direction),
                        left.kind.as_bytes(),
                        left_next.as_bytes(),
                        left.logical_id.as_deref().unwrap_or("").as_bytes(),
                        left.write_cursor,
                    )
                        .cmp(&(
                            direction_rank(right_direction),
                            right.kind.as_bytes(),
                            right_next.as_bytes(),
                            right.logical_id.as_deref().unwrap_or("").as_bytes(),
                            right.write_cursor,
                        ))
                });
                #[cfg(feature = "test-hooks")]
                observe_current_rss_peak(test_controls);
                #[cfg(feature = "test-hooks")]
                observe_retained_graph_state(
                    test_controls,
                    edges.len(),
                    current_frontier_states.saturating_add(next_frontier.len()),
                    visited_by_seed.iter().map(HashSet::len).sum(),
                    candidates.len(),
                );
                let is_terminal_depth = depth + 1 == request.max_depth;
                // Exact single-frontier pre-hydration cursor skip: when only one frontier entry
                // exists at terminal depth and a target appears on exactly one incident edge
                // (`freq == 1`), skipping `origin <= after_keyset` before `load_node` cannot affect
                // any later edge or frontier entry.
                let single_frontier_next_freq: Option<HashMap<String, usize>> =
                    if is_terminal_depth && after_keyset.is_some() && current_frontier_len == 1 {
                        let mut freq: HashMap<String, usize> = HashMap::with_capacity(edges.len());
                        for edge in &edges {
                            *freq.entry(edge.next_logical_id.to_string()).or_insert(0) += 1;
                        }
                        Some(freq)
                    } else {
                        None
                    };
                for edge in edges {
                    work_units += 1;
                    if !request.edge_kinds.is_empty()
                        && !request.edge_kinds.iter().any(|k| k.as_str() == &*edge.kind)
                    {
                        continue;
                    }
                    let edge_visible_at_history = match history_cursor {
                        ResolvedHistoryCursor::Current => edge.superseded_at.is_none(),
                        ResolvedHistoryCursor::AsOf(as_of) => {
                            edge.write_cursor <= as_of
                                && edge.superseded_at.is_none_or(|sup| sup > as_of_sql_i64(as_of))
                        }
                    };
                    if !edge_visible_at_history
                        || edge.t_invalid.is_some_and(|invalid| invalid <= view.edge_now())
                    {
                        continue;
                    }
                    // Always verify inline edge_predicates before visited_by_seed and terminal skip
                    // so rejected edges never poison parallel edges and body-only JSON never leaks.
                    if !request.edge_predicates.is_empty()
                        && !request
                            .edge_predicates
                            .iter()
                            .all(|pred| eval_property_predicate(edge.properties.as_deref(), pred))
                    {
                        continue;
                    }
                    let (terminal_direction, next) = direction_and_next(&edge);
                    let next_key = (hop_scope.clone(), next.to_string());
                    let hop_scope_idx =
                        scope_index_for(scope, &hop_scope).ok_or(EngineError::Storage)?;
                    if depth + 1 < request.max_depth
                        && !visited_by_seed[seed_index].insert(next_key.clone())
                    {
                        continue;
                    }
                    if is_terminal_depth {
                        if all_seed_ids.contains(&next_key) || already_emitted.contains(&next_key) {
                            continue;
                        }
                        if let (Some(after), Some(freq_map)) =
                            (after_keyset.as_ref(), single_frontier_next_freq.as_ref())
                        {
                            if freq_map.get(next).copied().unwrap_or(0) == 1
                                && !origin_key_with_scope_gt_keyset(
                                    depth + 1,
                                    seed.seed_ordinal,
                                    &current,
                                    terminal_direction,
                                    &edge.kind,
                                    next,
                                    hop_scope_idx,
                                    after,
                                )
                            {
                                continue;
                            }
                        }
                        if candidates.len() >= retain_cap {
                            if let Some(existing) = candidates.get(&next_key) {
                                if !origin_key_with_scope_lt(
                                    depth + 1,
                                    seed.seed_ordinal,
                                    &current,
                                    terminal_direction,
                                    &edge.kind,
                                    next,
                                    hop_scope_idx,
                                    &existing.target.origin,
                                    existing.scope_idx,
                                ) {
                                    continue;
                                }
                            } else {
                                let worst_id = worst_candidate_id.get_or_insert_with(|| {
                                    candidates
                                        .iter()
                                        .max_by(|(_, left), (_, right)| {
                                            origin_with_scope_cmp(left, right)
                                        })
                                        .map(|(key, _)| key.clone())
                                        .expect("result limit is validated nonzero")
                                });
                                let worst_cand = &candidates[worst_id];
                                if !origin_key_with_scope_lt(
                                    depth + 1,
                                    seed.seed_ordinal,
                                    &current,
                                    terminal_direction,
                                    &edge.kind,
                                    next,
                                    hop_scope_idx,
                                    &worst_cand.target.origin,
                                    worst_cand.scope_idx,
                                ) {
                                    continue;
                                }
                            }
                        }
                    }
                    // Only push target_predicates into SQL at terminal depth; intermediate nodes
                    // failing target_predicates must still load and extend multi-hop walks.
                    let hop_target_cpv: &[&PropertyPredicate] =
                        if is_terminal_depth { &pushed_target_predicates } else { &[] };
                    let hop_scope_predicate =
                        crate::scope::ScopePredicate::single_for_query(&hop_scope);
                    let Some(LoadedNodeRow {
                        kind,
                        body,
                        write_cursor,
                        properties: node_properties,
                        scope: _,
                    }) = load_node(
                        &tx,
                        next,
                        view,
                        &context.eligibility,
                        &hop_scope_predicate,
                        hop_target_cpv,
                        history_cursor,
                    )?
                    else {
                        continue;
                    };
                    if !is_terminal_depth {
                        next_frontier.push((seed_index, hop_scope.clone(), next.to_string()));
                    }
                    if all_seed_ids.contains(&next_key)
                        || (!request.target_kinds.is_empty()
                            && !request.target_kinds.contains(&kind))
                        || (!request.target_predicates.is_empty()
                            && !request.target_predicates.iter().all(|pred| {
                                eval_property_predicate(node_properties.as_ref(), pred)
                            }))
                    {
                        continue;
                    }
                    let next_owned = next.to_string();
                    let origin = GraphOriginV1 {
                        schema_version: 1,
                        seed_logical_id: seed.logical_id.clone(),
                        seed_ordinal: seed.seed_ordinal,
                        predecessor_logical_id: current.clone(),
                        target_logical_id: next_owned.clone(),
                        hop_count: depth + 1,
                        terminal_edge_kind: edge.kind.into_string(),
                        terminal_direction,
                        terminal_edge_properties: edge.properties.map(|props| *props),
                    };
                    if let Some(after) = after_keyset.as_ref() {
                        if !origin_with_scope_gt_keyset(&origin, hop_scope_idx, after) {
                            already_emitted.insert(next_key.clone());
                            if candidates.remove(&next_key).is_some() {
                                worst_candidate_id = None;
                            }
                            continue;
                        }
                        if already_emitted.contains(&next_key) {
                            continue;
                        }
                    }
                    let target = GraphTargetV1 {
                        schema_version: 1,
                        logical_id: next_owned,
                        kind,
                        body,
                        write_cursor,
                        properties: node_properties,
                        origin,
                    };
                    let candidate = GraphCandidate {
                        target,
                        terminal_edge_cursor: edge.write_cursor,
                        scope_idx: hop_scope_idx,
                    };
                    if let Some(existing) = candidates.get_mut(&next_key) {
                        if origin_with_scope_cmp(&candidate, existing).is_lt() {
                            *existing = candidate;
                            worst_candidate_id = None;
                        }
                    } else if candidates.len() < retain_cap {
                        candidates.insert(next_key, candidate);
                        worst_candidate_id = None;
                    } else {
                        let worst = worst_candidate_id.take().unwrap_or_else(|| {
                            candidates
                                .iter()
                                .max_by(|(_, left), (_, right)| origin_with_scope_cmp(left, right))
                                .map(|(key, _)| key.clone())
                                .expect("result limit is validated nonzero")
                        });
                        if origin_with_scope_cmp(&candidate, &candidates[&worst]).is_lt() {
                            candidates.remove(&worst);
                            candidates.insert(next_key, candidate);
                            worst_candidate_id = None;
                        } else {
                            worst_candidate_id = Some(worst);
                        }
                    }
                    #[cfg(feature = "test-hooks")]
                    observe_retained_graph_state(
                        test_controls,
                        0,
                        current_frontier_states.saturating_add(next_frontier.len()),
                        visited_by_seed.iter().map(HashSet::len).sum(),
                        candidates.len(),
                    );
                }
                #[cfg(feature = "test-hooks")]
                observe_current_rss_peak(test_controls);
            }
            frontier = next_frontier;
            #[cfg(feature = "test-hooks")]
            observe_retained_graph_state(
                test_controls,
                0,
                frontier.len(),
                visited_by_seed.iter().map(HashSet::len).sum(),
                candidates.len(),
            );
        }
        let mut selected = candidates.into_values().collect::<Vec<_>>();
        selected.sort_by(origin_with_scope_cmp);
        (selected, work_units)
    };
    let has_more = selected.len() > request.result_limit as usize;
    selected.truncate(request.result_limit as usize);
    let (complete, truncation_reason, next_cursor) = if has_more {
        let last = selected.last().expect("result limit is validated nonzero");
        let snapshot_binding = match &request.context {
            GraphReadContextV1::Frozen { context: frozen, .. } => {
                GraphSnapshotBinding::FrozenTokenDigest(frozen_read::page_context_digest(frozen)?)
            }
            GraphReadContextV1::Current { .. } => GraphSnapshotBinding::CurrentWatermarks(
                frozen_read::capture_graph_snapshot_watermarks(
                    &tx,
                    scope,
                    include_query_seed_state,
                )?,
            ),
        };
        let cursor = mint_cursor(
            &tx,
            GraphCursorOp::GraphExpand,
            request_digest,
            view.edge_now(),
            snapshot_binding,
            scope,
            request.result_limit,
            GraphCursorKeyset::Expand(GraphExpandKeyset {
                hop_count: last.target.origin.hop_count,
                seed_ordinal: last.target.origin.seed_ordinal,
                predecessor_logical_id: last.target.origin.predecessor_logical_id.clone(),
                terminal_direction: direction_tag(last.target.origin.terminal_direction),
                terminal_edge_kind: last.target.origin.terminal_edge_kind.clone(),
                target_logical_id: last.target.origin.target_logical_id.clone(),
                target_scope_index: last.scope_idx,
            }),
        )?;
        (false, Some(GraphTruncationReasonV1::ResultLimit), Some(cursor))
    } else {
        (true, None, None)
    };
    let evidence = if request.include_evidence {
        let frozen = match &request.context {
            GraphReadContextV1::Frozen { context, .. } => context,
            GraphReadContextV1::Current { .. } => {
                return Err(graph_error(
                    GraphExpansionErrorReasonV1::GraphContextInvalid,
                    "/context",
                ))
            }
        };
        let authority = evidence_authority.ok_or(EngineError::Storage)?;
        let node_cursors = selected.iter().map(|item| item.target.write_cursor).collect::<Vec<_>>();
        let edge_cursors =
            selected.iter().map(|item| item.terminal_edge_cursor).collect::<Vec<_>>();
        if selected.is_empty() {
            Some(crate::evidence::GraphEvidenceSidecarV1 { schema_version: 1, entries: Vec::new() })
        } else {
            let history_as_of = match history_cursor {
                ResolvedHistoryCursor::Current => None,
                ResolvedHistoryCursor::AsOf(cursor) => Some(cursor),
            };
            let preflight = crate::evidence::preflight_graph_evidence(
                &tx,
                frozen,
                history_as_of,
                &node_cursors,
                &edge_cursors,
            )
            .map_err(|error| match error {
                EngineError::Evidence(error)
                    if error.reason
                        == crate::evidence::EvidenceErrorReasonV1::EvidenceUnavailable =>
                {
                    EngineError::Evidence(crate::EvidenceErrorV1::new(
                        crate::evidence::EvidenceErrorReasonV1::EvidenceUnavailable,
                        "/evidence",
                    ))
                }
                other => other,
            })?;
            let canonical_request = encode_graph_evidence_request(request);
            let request_commitment =
                crate::evidence::graph_request_commitment(authority, &canonical_request);
            let mut entries = Vec::with_capacity(selected.len());
            for (index, candidate) in selected.iter().enumerate() {
                let target_material = preflight.nodes.get(index).ok_or(EngineError::Storage)?;
                let edge_material = preflight.edges.get(index).ok_or(EngineError::Storage)?;
                let disclosure = crate::evidence::GraphEvidenceDisclosure {
                    target_index: u32::try_from(index).map_err(|_| EngineError::Storage)?,
                    target_cursor: candidate.target.write_cursor,
                    terminal_edge_cursor: candidate.terminal_edge_cursor,
                    direction: match candidate.target.origin.terminal_direction {
                        TraversalDirection::Outgoing => {
                            crate::evidence::GraphEvidenceDirection::Outgoing
                        }
                        TraversalDirection::Incoming => {
                            crate::evidence::GraphEvidenceDirection::Incoming
                        }
                        TraversalDirection::Both => crate::evidence::GraphEvidenceDirection::Both,
                    },
                    target_logical_id: &candidate.target.logical_id,
                    predecessor_logical_id: &candidate.target.origin.predecessor_logical_id,
                    terminal_edge_kind: &candidate.target.origin.terminal_edge_kind,
                    target_revision_id: target_material.artifact_revision_id(),
                    terminal_edge_revision_id: edge_material.artifact_revision_id(),
                    request_commitment,
                    historical: history_as_of.is_some(),
                };
                let (target_revision, target_reference) =
                    crate::evidence::mint_graph_evidence_reference(
                        authority,
                        frozen,
                        target_material,
                        0,
                        &disclosure,
                    )?;
                let (edge_revision, edge_reference) =
                    crate::evidence::mint_graph_evidence_reference(
                        authority,
                        frozen,
                        edge_material,
                        1,
                        &disclosure,
                    )?;
                entries.push(crate::evidence::GraphEvidenceSidecarEntryV1 {
                    schema_version: 1,
                    target_index: u32::try_from(index).map_err(|_| EngineError::Storage)?,
                    target_artifact_revision_id: target_revision,
                    target_evidence_ref: target_reference,
                    terminal_edge_artifact_revision_id: edge_revision,
                    terminal_edge_evidence_ref: edge_reference,
                });
            }
            Some(crate::evidence::GraphEvidenceSidecarV1 { schema_version: 1, entries })
        }
    } else {
        None
    };
    let targets = selected.into_iter().map(|candidate| candidate.target).collect::<Vec<_>>();
    let per_target = if request.include_explanation {
        targets
            .iter()
            .enumerate()
            .map(|(index, target)| {
                let dependency_state = match history_cursor {
                    ResolvedHistoryCursor::Current => {
                        structural_dependency_state(&tx, target.write_cursor, view.edge_now())
                    }
                    ResolvedHistoryCursor::AsOf(as_of) => structural_dependency_state_as_of(
                        &tx,
                        target.write_cursor,
                        view.edge_now(),
                        as_of,
                        view.view.include_out_of_window,
                    ),
                }
                .map_err(|_| EngineError::Storage)?;
                Ok(GraphTargetExplanationV1 {
                    schema_version: 1,
                    target_index: u32::try_from(index).unwrap_or(u32::MAX),
                    origin: target.origin.clone(),
                    lifecycle_state: StructuralLifecycleStateV1::NodeActive,
                    dependency_state,
                })
            })
            .collect::<Result<Vec<_>, EngineError>>()?
    } else {
        Vec::new()
    };
    if let Some(binding) = frozen_binding {
        frozen_read::validate_snapshot(
            &tx,
            context,
            binding,
            scope,
            frozen_read::ReadSurface::GraphOrEdge,
        )?;
    }
    let explanation = request.include_explanation.then(|| GraphExpansionExplanationV1 {
        schema_version: 1,
        correlation_id: String::new(),
        seed_source,
        read_mode,
        projection_generation_id: generation_id,
        projection_origin,
        projection_readiness,
        degradation_codes: degradation_codes.clone(),
        per_target,
    });
    tx.commit().map_err(|_| EngineError::Storage)?;
    Ok(GraphExpandResultV1 {
        schema_version: RESULT_SCHEMA_VERSION,
        seeds,
        targets,
        complete,
        truncation_reason,
        next_cursor,
        work_units,
        degradation_codes,
        explanation,
        evidence,
    })
}

fn canonical_predicate_bytes(pred: &PropertyPredicate) -> Vec<u8> {
    let PropertyPredicate::Compare { key, op, value } = pred else {
        unreachable!("canonical_predicate_bytes is only used for Compare-only tag-1 encoding")
    };
    let mut out = Vec::new();
    frozen_read::encode_string(&mut out, key);
    out.push(match op {
        PropertyComparisonOp::Eq => 0,
        PropertyComparisonOp::Ne => 1,
        PropertyComparisonOp::Lt => 2,
        PropertyComparisonOp::Lte => 3,
        PropertyComparisonOp::Gt => 4,
        PropertyComparisonOp::Gte => 5,
    });
    match value {
        PropertyValue::String(s) => {
            out.push(0);
            frozen_read::encode_string(&mut out, s);
        }
        PropertyValue::Int(i) => {
            out.push(1);
            out.extend_from_slice(&i.to_be_bytes());
        }
        PropertyValue::Float(f) => {
            out.push(2);
            let norm = normalize_finite_f64(*f).unwrap_or(0.0);
            out.extend_from_slice(&norm.to_bits().to_be_bytes());
        }
        PropertyValue::Bool(b) => {
            out.push(3);
            out.push(u8::from(*b));
        }
    }
    out
}

fn encode_sorted_predicates(bytes: &mut Vec<u8>, predicates: &[PropertyPredicate]) {
    let mut encoded: Vec<Vec<u8>> = predicates.iter().map(canonical_predicate_bytes).collect();
    encoded.sort_unstable();
    frozen_read::encode_u32(bytes, u32::try_from(encoded.len()).unwrap_or(u32::MAX));
    for item in encoded {
        bytes.extend_from_slice(&item);
    }
}

fn encode_graph_evidence_request_without_cursor(value: &GraphExpandRequestV1) -> Vec<u8> {
    let mut bytes = Vec::new();
    frozen_read::encode_u32(&mut bytes, value.schema_version);
    match &value.seed {
        GraphSeedV1::Query { schema_version, text, ranked_limit } => {
            bytes.push(0);
            frozen_read::encode_u32(&mut bytes, *schema_version);
            frozen_read::encode_string(&mut bytes, text);
            frozen_read::encode_u32(&mut bytes, *ranked_limit);
        }
        GraphSeedV1::Explicit { schema_version, logical_ids } => {
            bytes.push(1);
            frozen_read::encode_u32(&mut bytes, *schema_version);
            frozen_read::encode_u32(
                &mut bytes,
                u32::try_from(logical_ids.len()).unwrap_or(u32::MAX),
            );
            for logical_id in logical_ids {
                frozen_read::encode_string(&mut bytes, logical_id.space.as_str());
                frozen_read::encode_string(&mut bytes, &logical_id.value);
            }
        }
    }
    bytes.push(match value.direction {
        TraversalDirection::Outgoing => 0,
        TraversalDirection::Incoming => 1,
        TraversalDirection::Both => 2,
    });
    let mut edge_kinds = value.edge_kinds.iter().map(String::as_str).collect::<Vec<_>>();
    edge_kinds.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    frozen_read::encode_u32(&mut bytes, u32::try_from(edge_kinds.len()).unwrap_or(u32::MAX));
    for kind in edge_kinds {
        frozen_read::encode_string(&mut bytes, kind);
    }
    let mut target_kinds = value.target_kinds.iter().map(String::as_str).collect::<Vec<_>>();
    target_kinds.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    frozen_read::encode_u32(&mut bytes, u32::try_from(target_kinds.len()).unwrap_or(u32::MAX));
    for kind in target_kinds {
        frozen_read::encode_string(&mut bytes, kind);
    }
    frozen_read::encode_u32(&mut bytes, value.max_depth);
    frozen_read::encode_u32(&mut bytes, value.result_limit);
    frozen_read::encode_u64(&mut bytes, value.max_work_units);
    bytes.push(u8::from(value.include_explanation));
    bytes.push(u8::from(value.include_evidence));
    if !value.edge_predicates.is_empty() || !value.target_predicates.is_empty() {
        if is_compare_only(&value.edge_predicates) && is_compare_only(&value.target_predicates) {
            bytes.push(1);
            encode_sorted_predicates(&mut bytes, &value.edge_predicates);
            encode_sorted_predicates(&mut bytes, &value.target_predicates);
        } else {
            bytes.push(4);
            encode_predicate_list_v2(&value.edge_predicates, &mut bytes);
            encode_predicate_list_v2(&value.target_predicates, &mut bytes);
        }
    }
    if let Some(cursor) = value.as_of_write_cursor {
        bytes.push(2);
        frozen_read::encode_u64(&mut bytes, cursor);
    } else if let Some(epoch_ms) = value.as_of_epoch_ms {
        bytes.push(3);
        frozen_read::encode_i64(&mut bytes, epoch_ms);
    }
    bytes
}

pub(super) fn encode_graph_evidence_request(value: &GraphExpandRequestV1) -> Vec<u8> {
    let mut bytes = encode_graph_evidence_request_without_cursor(value);
    if let Some(cursor) = value.cursor.as_deref() {
        bytes.push(5);
        frozen_read::encode_string(&mut bytes, cursor);
    }
    bytes
}

#[cfg(test)]
#[test]
fn encode_graph_evidence_request_preserves_tag_1_for_compare_and_uses_tag_4_for_f3() {
    use crate::identity::IdSpace;

    let mut base_req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("n1")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: crate::ReadContextV1::new(crate::ReadView::default(), SearchFilter::default())
                .unwrap(),
        },
        1,
        10,
        100,
    );
    base_req.edge_kinds = vec!["rel".into()];
    base_req.target_kinds = vec!["doc".into()];
    let base_bytes = encode_graph_evidence_request(&base_req);

    // Compare-only predicates emit tag 1 verbatim.
    let legacy_req = base_req
        .clone()
        .with_edge_predicates(vec![PropertyPredicate::Compare {
            key: "w".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::Int(1),
        }])
        .with_target_predicates(vec![PropertyPredicate::Compare {
            key: "t".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String("ok".into()),
        }]);
    let legacy_bytes = encode_graph_evidence_request(&legacy_req);
    assert!(legacy_bytes.starts_with(&base_bytes));
    assert_eq!(legacy_bytes[base_bytes.len()], 1u8);

    // Any F3 predicate (In / And / Or) switches to tag 4.
    let f3_req = base_req
        .clone()
        .with_edge_predicates(vec![PropertyPredicate::In {
            key: "w".into(),
            values: vec![PropertyValue::Int(1), PropertyValue::Int(2)],
        }])
        .with_target_predicates(vec![PropertyPredicate::Or(vec![PropertyPredicate::Compare {
            key: "t".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String("ok".into()),
        }])]);
    let f3_bytes = encode_graph_evidence_request(&f3_req);
    assert!(f3_bytes.starts_with(&base_bytes));
    assert_eq!(f3_bytes[base_bytes.len()], 4u8);

    // Reordered IN values produce byte-identical tag-4 encoding.
    let f3_reordered = base_req
        .with_edge_predicates(vec![PropertyPredicate::In {
            key: "w".into(),
            values: vec![PropertyValue::Int(2), PropertyValue::Int(1), PropertyValue::Int(2)],
        }])
        .with_target_predicates(vec![PropertyPredicate::Or(vec![PropertyPredicate::Compare {
            key: "t".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String("ok".into()),
        }])]);
    assert_eq!(encode_graph_evidence_request(&f3_reordered), f3_bytes);
}

#[cfg(test)]
#[test]
fn fvp_graph_expand_cpv_exists_prefilter_uses_primary_key_never_secondary_index() {
    let conn = Connection::open_in_memory().expect("open in-memory");
    fathomdb_schema::migrate(&conn).expect("migrate");
    for i in 1..=200i64 {
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor, scope, kind, row_kind, logical_id, body, state)
             VALUES(?1, '', 'note', 'leaf', ?2, ?3, 'active')",
            rusqlite::params![i, format!("gn-{i}"), format!("body {i}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)
             VALUES('node', ?1, 'ts', 'integer', NULL, ?2, NULL)",
            rusqlite::params![i, 1_700_000_000 + i],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)
             VALUES('node', ?1, 'state', 'string', ?2, NULL, NULL)",
            rusqlite::params![i, if i % 20 == 0 { "transient" } else { "active" }],
        )
        .unwrap();
    }

    let preds = [
        PropertyPredicate::Compare {
            key: "ts".into(),
            op: PropertyComparisonOp::Gte,
            value: PropertyValue::Int(1_700_000_001),
        },
        PropertyPredicate::Compare {
            key: "ts".into(),
            op: PropertyComparisonOp::Lte,
            value: PropertyValue::Int(1_700_000_200),
        },
        PropertyPredicate::Compare {
            key: "state".into(),
            op: PropertyComparisonOp::Ne,
            value: PropertyValue::String("transient".into()),
        },
    ];

    for phase in ["before_analyze", "after_analyze"] {
        if phase == "after_analyze" {
            conn.execute_batch("ANALYZE;").unwrap();
        }
        for pred in &preds {
            let mut params = vec![rusqlite::types::Value::Text("gn-1".into())];
            let mut exists_sql = String::new();
            append_cpv_exists_prefilter(
                "node",
                "n.write_cursor",
                "cpv_t0",
                pred,
                &mut params,
                &mut exists_sql,
            );
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT n.write_cursor FROM canonical_nodes n \
                 WHERE n.scope = '' AND n.logical_id = ?1 AND n.superseded_at IS NULL AND n.state = 'active'{exists_sql}"
            );
            let mut stmt = conn.prepare(&sql).unwrap();
            let plan: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(params.iter()), |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            let cpv_line =
                plan.iter().find(|l| l.contains("cpv_t0")).expect("expected cpv_t0 line");
            assert!(
                cpv_line.contains(
                    "USING PRIMARY KEY (entity_class=? AND write_cursor=? AND attr_name=?)"
                ),
                "{phase}/{pred:?}: graph_expand CPV EXISTS must use PRIMARY KEY, got:\n{}",
                plan.join("\n")
            );
        }
    }
}

#[cfg(test)]
#[test]
fn fvp_graph_expand_incident_query_pushed_edge_predicates_drive_from_edges_and_use_cpv_pk() {
    let conn = Connection::open_in_memory().expect("open in-memory");
    fathomdb_schema::migrate(&conn).expect("migrate");
    for i in 1..=200i64 {
        let edge_cursor = 1000 + i;
        conn.execute(
            "INSERT INTO canonical_edges(write_cursor, scope, kind, from_id, to_id, logical_id)
             VALUES(?1, '', 'supports', ?2, ?3, ?4)",
            rusqlite::params![
                edge_cursor,
                format!("n-{}", i % 10),
                format!("n-{}", (i + 1) % 10),
                format!("e-{i}")
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)
             VALUES('edge', ?1, 'weight', 'integer', NULL, ?2, NULL)",
            rusqlite::params![edge_cursor, i],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)
             VALUES('edge', ?1, 'tag', 'string', ?2, NULL, NULL)",
            rusqlite::params![edge_cursor, if i % 20 == 0 { "rare" } else { "common" }],
        )
        .unwrap();
    }

    let edge_preds = [
        PropertyPredicate::Compare {
            key: "tag".into(),
            op: PropertyComparisonOp::Eq,
            value: PropertyValue::String("common".into()),
        },
        PropertyPredicate::Compare {
            key: "tag".into(),
            op: PropertyComparisonOp::Ne,
            value: PropertyValue::String("rare".into()),
        },
        PropertyPredicate::Compare {
            key: "weight".into(),
            op: PropertyComparisonOp::Gte,
            value: PropertyValue::Int(1),
        },
        PropertyPredicate::Compare {
            key: "weight".into(),
            op: PropertyComparisonOp::Lte,
            value: PropertyValue::Int(200),
        },
    ];

    for phase in ["before_analyze", "after_analyze"] {
        if phase == "after_analyze" {
            conn.execute_batch("ANALYZE;").unwrap();
        }
        for direction in
            [TraversalDirection::Outgoing, TraversalDirection::Incoming, TraversalDirection::Both]
        {
            for pred in &edge_preds {
                let query = graph_expand_incident_query(
                    "n-1",
                    "",
                    direction,
                    EdgeViewBoundary::Current { edge_now: 100 },
                    &[],
                    &[pred],
                    50,
                );
                let plan = explain_graph_expand_incident_query(&conn, &query)
                    .expect("explain incident query");
                let has_edge_driver = plan.iter().any(|l| {
                    l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_from_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_from_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING INDEX canonical_edges_scope_to_active_idx",
                    ) || l.contains(
                        "SEARCH canonical_edges USING COVERING INDEX canonical_edges_scope_to_active_idx",
                    )
                });
                assert!(
                    has_edge_driver,
                    "{phase}/{direction:?}/{pred:?}: canonical_edges active index must drive, got:\n{}",
                    plan.join("\n")
                );
                let cpv_lines: Vec<&String> =
                    plan.iter().filter(|l| l.contains("cpv_e0")).collect();
                assert!(
                    !cpv_lines.is_empty(),
                    "{phase}/{direction:?}/{pred:?}: expected cpv_e0 line, got:\n{}",
                    plan.join("\n")
                );
                for line in cpv_lines {
                    assert!(
                        line.contains(
                            "USING PRIMARY KEY (entity_class=? AND write_cursor=? AND attr_name=?)"
                        ),
                        "{phase}/{direction:?}/{pred:?}: cpv_e0 must use PRIMARY KEY, got:\n{}",
                        plan.join("\n")
                    );
                }
                assert!(
                    !plan.iter().any(|l| {
                        l.contains("canonical_property_values_num_idx")
                            || l.contains("canonical_property_values_text_idx")
                            || l.contains("canonical_property_values_bool_idx")
                    }),
                    "{phase}/{direction:?}/{pred:?}: must never touch CPV secondary index, got:\n{}",
                    plan.join("\n")
                );
            }
        }
    }
}
