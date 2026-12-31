use crate::fusion::RankedHit;
use std::sync::Arc;

use crate::dependency_closure;
use crate::errors::EngineError;
use crate::filter::{validate_filter_attributes_on_snapshot, SearchFilter, SnapshotFilterError};
use crate::frozen_read::{self, FrozenReadError};
use crate::pagination::{PageError, PageErrorReason};
use crate::read::NodeRecord;
use crate::reader_transaction::begin_attributed_reader_tx;
use crate::scope::ScopePredicate;
use crate::search_types::{ArmDegradation, SearchHit, SoftFallbackBranch};
#[cfg(feature = "tc5-benchmark")]
use crate::tc5_benchmark;
use crate::temporal::{edge_validity_sql_for_view, BoundaryCrossing, FrozenView, ReadView};
use crate::wal_attribution::WalAttributionCollector;
use rusqlite::{Connection, OptionalExtension};

use super::cursor::{
    mint_cursor, neighbors_request_digest, scope_index_for, verify_cursor, ExpectedSnapshotBinding,
    GraphCursorKeyset, GraphCursorOp, GraphNeighborsKeyset, GraphSnapshotBinding,
};
use super::types::{
    GraphNeighborsPageV1, GraphTruncationReasonV1, TraversalDirection, SCHEMA_VERSION,
};

pub(crate) enum SearchExpandHandlerError {
    Sqlite(rusqlite::Error),
    FrozenRead(FrozenReadError),
    InvalidFilter(String),
}

impl From<rusqlite::Error> for SearchExpandHandlerError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<SnapshotFilterError> for SearchExpandHandlerError {
    fn from(error: SnapshotFilterError) -> Self {
        match error {
            SnapshotFilterError::Sqlite(error) => Self::Sqlite(error),
            SnapshotFilterError::InvalidFilter(reason) => Self::InvalidFilter(reason),
        }
    }
}

/// Slice 20 (G6) — result of [`Engine::search_expand`]: initial search hits
/// plus nodes reached by bounded BFS expansion that are not already in the
/// search hit set.
///
/// Another crate cannot build it with a struct expression:
///
/// ```compile_fail,E0639
/// let _ = fathomdb_engine::SearchExpandResult {
///     search_hits: Vec::new(),
///     expanded: Vec::new(),
///     all_logical_ids: Vec::new(),
///     degradations: Vec::new(),
///     complete: true,
///     truncation_reason: None,
/// };
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SearchExpandResult {
    /// Original RRF-scored search results (G1+G9 hybrid).
    pub search_hits: Vec<SearchHit>,
    /// Nodes reached by graph traversal but NOT already in `search_hits`.
    /// Each entry is `(node, hop_count)` where `hop_count` is the BFS depth
    /// from the nearest search hit that reached this node.
    pub expanded: Vec<(NodeRecord, u32)>,
    /// Deduplicated union of all logical_ids (search hits first, then expanded).
    pub all_logical_ids: Vec<String>,
    /// Requested search arms that did not run; same contract as
    /// [`SearchResult::degradations`](crate::SearchResult::degradations).
    pub degradations: Vec<ArmDegradation>,
    /// `true` iff no BFS expansion bound (`cte_cap = 2500` or per-root cap `50`) truncated traversal.
    /// Reflects BFS expansion bounds only, never `search_limit`.
    pub complete: bool,
    /// Closed BFS truncation reason; `None` iff `complete == true`.
    pub truncation_reason: Option<GraphTruncationReasonV1>,
}

// ---------------------------------------------------------------------------
// Slice 20 (G5/G6) / Slice 50 (1F) — BFS & direct-keyset graph-traversal helpers
// ---------------------------------------------------------------------------

/// Default page limit for `graph_neighbors`.
pub(crate) const DEFAULT_NEIGHBORS_LIMIT: usize = 50;

/// Maximum page limit for `graph_neighbors` (matches `PAGE_LIMIT_MAX`).
pub(crate) const MAX_NEIGHBORS_LIMIT: usize = 250;

/// Per-root cap on expanded nodes returned by `search_expand`.
const GRAPH_NEIGHBORS_HARD_CAP: usize = 50;

/// Inner recursive CTE row ceiling for multi-hop (`depth = 2..=3`) BFS traversal.
const GRAPH_BFS_CTE_CAP: usize = 2500;

/// Build the direct (`depth = 1`) indexed keyset SQL for `graph_neighbors`.
///
/// Bypasses the recursive CTE `cte_cap = 2500` ceiling so high-fanout hubs
/// (e.g. `2600+` direct neighbors) paginate completely without duplicates or misses.
///
/// Parameters (positional):
///   `?1` — root `logical_id`
///   `?2` — depth (`1`, retained for uniform positional indexing with `build_bfs_sql`)
///   `?3` — R-20-NV node-validity instant (`:now` seam)
///   `?4` — edge validity instant
///   `?5+` — scope values, optional `(after_id, after_scope)`, and `limit_plus_1`.
fn build_direct_neighbors_sql(
    direction: TraversalDirection,
    view: &ReadView,
    scope: &ScopePredicate,
    after: Option<(&str, &str)>,
    limit_plus_1: usize,
    binds: &mut Vec<rusqlite::types::Value>,
) -> String {
    const NOW_IDX: usize = 3;
    const EDGE_NOW_IDX: usize = 4;

    let anchor_node = view.node_sql("n", NOW_IDX);
    let next_node = view.node_sql("next_n", NOW_IDX);
    let edge_valid = edge_validity_sql_for_view("e", EDGE_NOW_IDX, view);
    let mut anchor_scope_sql = String::new();
    scope.append_sql_values("n.scope", &mut anchor_scope_sql, binds);

    let keyset_indices = after.map(|(after_id, after_scope)| {
        binds.push(rusqlite::types::Value::Text(after_id.to_string()));
        let after_id_idx = binds.len();
        binds.push(rusqlite::types::Value::Text(after_scope.to_string()));
        let after_scope_idx = binds.len();
        (after_id_idx, after_scope_idx)
    });

    let edge_keyset = |target_col: &str| {
        match keyset_indices {
        Some((after_id_idx, after_scope_idx)) => format!(
            " AND ({target_col} > ?{after_id_idx} OR ({target_col} = ?{after_id_idx} AND e.scope > ?{after_scope_idx}))"
        ),
        None => String::new(),
    }
    };

    // Split `Both` into an explicit `UNION` of outgoing and incoming index seeks
    // rather than `(e.from_id = a.logical_id OR e.to_id = a.logical_id)` with a
    // `CASE WHEN` join key, which causes SQLite to fall back to an O(N^2) nested
    // loop when paginated with a keyset cursor.
    //
    // `CROSS JOIN` + `INDEXED BY` locks both join order (`anchor -> e` and
    // `direct_edges -> next_n`) and the active partial edge indexes (`e.superseded_at IS NULL`
    // is hardcoded on every arm) so SQLite cannot flip to a scan or the wrong edge index
    // under cursor predicates or post-`ANALYZE` statistics.
    let direct_edges_sql = match direction {
        TraversalDirection::Outgoing => {
            let ks = edge_keyset("e.to_id");
            format!(
                "SELECT DISTINCT e.scope, e.to_id AS target_id
    FROM anchor a
    CROSS JOIN canonical_edges e INDEXED BY canonical_edges_scope_from_active_idx
      ON e.scope = a.scope AND e.from_id = a.logical_id
    WHERE e.superseded_at IS NULL{edge_valid}
      AND e.to_id != ?1{ks}"
            )
        }
        TraversalDirection::Incoming => {
            let ks = edge_keyset("e.from_id");
            format!(
                "SELECT DISTINCT e.scope, e.from_id AS target_id
    FROM anchor a
    CROSS JOIN canonical_edges e INDEXED BY canonical_edges_scope_to_active_idx
      ON e.scope = a.scope AND e.to_id = a.logical_id
    WHERE e.superseded_at IS NULL{edge_valid}
      AND e.from_id != ?1{ks}"
            )
        }
        TraversalDirection::Both => {
            let ks_out = edge_keyset("e.to_id");
            let ks_in = edge_keyset("e.from_id");
            format!(
                "SELECT e.scope, e.to_id AS target_id
    FROM anchor a
    CROSS JOIN canonical_edges e INDEXED BY canonical_edges_scope_from_active_idx
      ON e.scope = a.scope AND e.from_id = a.logical_id
    WHERE e.superseded_at IS NULL{edge_valid}
      AND e.to_id != ?1{ks_out}
    UNION
    SELECT e.scope, e.from_id AS target_id
    FROM anchor a
    CROSS JOIN canonical_edges e INDEXED BY canonical_edges_scope_to_active_idx
      ON e.scope = a.scope AND e.to_id = a.logical_id
    WHERE e.superseded_at IS NULL{edge_valid}
      AND e.from_id != ?1{ks_in}"
            )
        }
    };

    binds.push(rusqlite::types::Value::Integer(limit_plus_1 as i64));
    let limit_idx = binds.len();

    format!(
        "WITH
  anchor(scope, logical_id) AS (
    SELECT DISTINCT n.scope, n.logical_id
    FROM canonical_nodes n
    WHERE n.logical_id = ?1 AND ({anchor_scope_sql}){anchor_node}
  ),
  direct_edges(scope, target_id) AS (
    {direct_edges_sql}
  ),
  direct_hits AS (
    SELECT next_n.scope, next_n.logical_id, next_n.kind, next_n.body, next_n.write_cursor, next_n.properties,
      ROW_NUMBER() OVER (PARTITION BY next_n.scope, next_n.logical_id ORDER BY next_n.write_cursor DESC) AS rev_rank
    FROM direct_edges de
    CROSS JOIN canonical_nodes next_n ON next_n.scope = de.scope AND next_n.logical_id = de.target_id{next_node}
  )
SELECT logical_id, kind, body, write_cursor, properties, scope
FROM direct_hits
WHERE rev_rank = 1
ORDER BY logical_id ASC, scope ASC
LIMIT ?{limit_idx}"
    )
}

/// Build the multi-hop (`depth = 2..=3`) BFS CTE SQL for `graph_neighbors`,
/// with `LIMIT 2501` (`cte_cap + 1`) saturation probe and `LEFT JOIN` sentinel.
fn build_bfs_sql(
    direction: TraversalDirection,
    view: &ReadView,
    scope: &ScopePredicate,
    after: Option<(u32, &str, &str)>,
    limit_plus_1: usize,
    binds: &mut Vec<rusqlite::types::Value>,
) -> String {
    let cte_cap_probe = GRAPH_BFS_CTE_CAP + 1;

    const NOW_IDX: usize = 3;
    const EDGE_NOW_IDX: usize = 4;

    let (edge_where, target_expr) = match direction {
        TraversalDirection::Outgoing => (
            "e.scope = t.scope AND e.from_id = t.logical_id AND e.superseded_at IS NULL",
            "e.to_id",
        ),
        TraversalDirection::Incoming => (
            "e.scope = t.scope AND e.to_id = t.logical_id AND e.superseded_at IS NULL",
            "e.from_id",
        ),
        TraversalDirection::Both => (
            "((e.scope = t.scope AND e.from_id = t.logical_id AND e.superseded_at IS NULL) \
              OR (e.scope = t.scope AND e.to_id = t.logical_id AND e.superseded_at IS NULL))",
            "CASE WHEN e.from_id = t.logical_id THEN e.to_id ELSE e.from_id END",
        ),
    };

    let anchor_node = view.node_sql("n", NOW_IDX);
    let next_node = view.node_sql("next_n", NOW_IDX);
    let projection_node = view.node_sql("n", NOW_IDX);
    let edge_valid = edge_validity_sql_for_view("e", EDGE_NOW_IDX, view);
    let mut anchor_scope_sql = String::new();
    scope.append_sql_values("n.scope", &mut anchor_scope_sql, binds);

    let keyset_sql = if let Some((after_depth, after_id, after_scope)) = after {
        binds.push(rusqlite::types::Value::Integer(i64::from(after_depth)));
        let d_idx = binds.len();
        binds.push(rusqlite::types::Value::Text(after_id.to_string()));
        let id_idx = binds.len();
        binds.push(rusqlite::types::Value::Text(after_scope.to_string()));
        let s_idx = binds.len();
        format!(
            " AND (min_depth > ?{d_idx} OR (min_depth = ?{d_idx} AND (logical_id > ?{id_idx} OR (logical_id = ?{id_idx} AND scope > ?{s_idx}))))"
        )
    } else {
        String::new()
    };

    binds.push(rusqlite::types::Value::Integer(limit_plus_1 as i64));
    let limit_idx = binds.len();

    format!(
        "WITH RECURSIVE
  traversal(scope, logical_id, depth, visited) AS (
    SELECT DISTINCT n.scope, n.logical_id, 0, char(30) || hex(n.scope) || char(31) || n.logical_id || char(30)
    FROM canonical_nodes n
    WHERE n.logical_id = ?1 AND ({anchor_scope_sql}){anchor_node}
    UNION ALL
    SELECT t.scope, {target_expr}, t.depth + 1, t.visited || hex(t.scope) || char(31) || {target_expr} || char(30)
    FROM traversal t
    CROSS JOIN canonical_edges e
    WHERE t.depth < ?2
      AND {edge_where}{edge_valid}
      AND EXISTS (
        SELECT 1 FROM canonical_nodes next_n
        WHERE next_n.scope = e.scope AND next_n.logical_id = {target_expr}{next_node}
      )
      AND instr(t.visited, char(30) || hex(t.scope) || char(31) || {target_expr} || char(30)) = 0
    LIMIT {cte_cap_probe}
  ),
  cte_meta(cte_rows) AS (
    SELECT COUNT(*) FROM traversal
  ),
  reached(scope, logical_id, min_depth) AS (
    SELECT scope, logical_id, MIN(depth)
    FROM traversal
    WHERE logical_id != ?1
    GROUP BY scope, logical_id
  ),
  ranked AS (
    SELECT n.logical_id, n.kind, n.body, n.write_cursor, n.properties, n.scope, r.min_depth,
      ROW_NUMBER() OVER (PARTITION BY n.scope, n.logical_id ORDER BY n.write_cursor DESC) AS rev_rank
    FROM reached r
    JOIN canonical_nodes n ON n.scope = r.scope AND n.logical_id = r.logical_id
    WHERE 1=1{projection_node}
  ),
  paged AS (
    SELECT logical_id, kind, body, write_cursor, properties, scope, min_depth
    FROM ranked
    WHERE rev_rank = 1{keyset_sql}
    ORDER BY min_depth ASC, logical_id ASC, scope ASC
    LIMIT ?{limit_idx}
  )
SELECT m.cte_rows, p.logical_id, p.kind, p.body, p.write_cursor, p.properties, p.scope, p.min_depth
FROM cte_meta m
LEFT JOIN paged p ON 1=1
ORDER BY p.min_depth ASC, p.logical_id ASC, p.scope ASC"
    )
}

/// Build the BFS CTE SQL for `search_expand` with `cte_cap + 1` and `cap + 1`
/// saturation probes and a `LEFT JOIN` sentinel so `cte_rows > 2500` is detected
/// even when `0` unique non-root nodes survive.
///
/// Returns 8 columns: cte_rows, logical_id (nullable), kind, body, write_cursor,
/// min_depth, properties, scope.
fn build_bfs_with_depth_sql(
    connection: &Connection,
    view: FrozenView,
    filter: Option<&SearchFilter>,
) -> rusqlite::Result<(String, Vec<rusqlite::types::Value>)> {
    let cap_probe = GRAPH_NEIGHBORS_HARD_CAP + 1;
    let cte_cap_probe = GRAPH_BFS_CTE_CAP + 1;
    let anchor_node = view.node_sql("n", 3);
    let next_node = view.node_sql("next_n", 3);
    let projection_node = view.node_sql("n", 3);
    let edge_valid = edge_validity_sql_for_view("e", 3, &view.view);
    let edge_where = if view.view.include_superseded {
        "((e.scope=t.scope AND e.from_id=t.logical_id AND e.superseded_at IS NULL) \
          OR (e.scope=t.scope AND e.from_id=t.logical_id AND e.superseded_at IS NOT NULL) \
          OR (e.scope=t.scope AND e.to_id=t.logical_id AND e.superseded_at IS NULL) \
          OR (e.scope=t.scope AND e.to_id=t.logical_id AND e.superseded_at IS NOT NULL))"
    } else {
        "((e.scope=t.scope AND e.from_id=t.logical_id AND e.superseded_at IS NULL) \
          OR (e.scope=t.scope AND e.to_id=t.logical_id AND e.superseded_at IS NULL))"
    };
    let mut params = vec![rusqlite::types::Value::Null; 4];
    let anchor_eligibility = crate::filter::append_node_eligibility_sql_view(
        connection,
        filter,
        "n",
        &mut params,
        &view.view,
    )?;
    let next_eligibility = crate::filter::append_node_eligibility_sql_view(
        connection,
        filter,
        "next_n",
        &mut params,
        &view.view,
    )?;
    let projection_eligibility = crate::filter::append_node_eligibility_sql_view(
        connection,
        filter,
        "n",
        &mut params,
        &view.view,
    )?;
    let sql = format!(
        "WITH RECURSIVE traversal(scope,logical_id,depth,visited) AS (
      SELECT DISTINCT n.scope,n.logical_id,0,char(30)||hex(n.scope)||char(31)||n.logical_id||char(30)
      FROM canonical_nodes n WHERE n.scope=?4 AND n.logical_id=?1 AND ?3 IS NOT NULL{anchor_node}{anchor_eligibility}
      UNION ALL
      SELECT t.scope,CASE WHEN e.from_id=t.logical_id THEN e.to_id ELSE e.from_id END,t.depth+1,
        t.visited || hex(t.scope) || char(31) || CASE WHEN e.from_id=t.logical_id THEN e.to_id ELSE e.from_id END || char(30)
      FROM traversal t CROSS JOIN canonical_edges e
      WHERE t.depth<?2 AND {edge_where}{edge_valid}
        AND EXISTS(SELECT 1 FROM canonical_nodes next_n
          WHERE next_n.scope=e.scope AND next_n.logical_id=CASE WHEN e.from_id=t.logical_id THEN e.to_id ELSE e.from_id END
          {next_node}{next_eligibility})
        AND instr(t.visited,char(30)||hex(t.scope)||char(31)||CASE WHEN e.from_id=t.logical_id THEN e.to_id ELSE e.from_id END||char(30))=0
      LIMIT {cte_cap_probe}
    ),
    cte_meta(cte_rows) AS (SELECT COUNT(*) FROM traversal),
    reached AS (SELECT scope,logical_id,MIN(depth) AS min_depth FROM traversal GROUP BY scope,logical_id),
    candidates AS (
      SELECT n.logical_id,n.kind,n.body,n.write_cursor,r.min_depth,n.properties,n.scope,
        ROW_NUMBER() OVER(PARTITION BY n.scope,n.logical_id ORDER BY n.write_cursor DESC) AS revision_rank
      FROM reached r JOIN canonical_nodes n ON n.scope=r.scope AND n.logical_id=r.logical_id
      WHERE r.logical_id!=?1{projection_node}{projection_eligibility}
    ),
    paged AS (
      SELECT logical_id,kind,body,write_cursor,min_depth,properties,scope
      FROM candidates WHERE revision_rank=1
      ORDER BY min_depth,logical_id,scope LIMIT {cap_probe}
    )
    SELECT m.cte_rows,p.logical_id,p.kind,p.body,p.write_cursor,p.min_depth,p.properties,p.scope
    FROM cte_meta m LEFT JOIN paged p ON 1=1
    ORDER BY p.min_depth,p.logical_id,p.scope"
    );
    Ok((sql, params))
}

/// 0.8.20 Slice 10b (R-20-NV) — the validity-boundary hook, on the DEFERRED
/// reader transaction.
///
/// Reports nodes whose `valid_from` and/or `valid_until` falls in the half-open
/// interval `(since, upper]`. Both bounds are BOUND parameters (`?1`, `?2`) —
/// the node-validity path never inlines `datetime('now')`.
///
/// The view's EXISTENCE conjunct applies (default: current + active rows only);
/// its VALIDITY conjunct deliberately does not, because the question is "did
/// this window cross a boundary", not "is this row valid now".
pub(crate) fn crossed_boundary_since_in_tx(
    reader: &mut Connection,
    since: i64,
    view: &ReadView,
    scope: &crate::scope::ScopePredicate,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> rusqlite::Result<Vec<BoundaryCrossing>> {
    // `now_param()` is None exactly when the view relaxes validity, which here
    // means "no upper bound on the interval".
    let upper = view.now_param().unwrap_or(i64::MAX);
    let mut binds =
        vec![rusqlite::types::Value::Integer(since), rusqlite::types::Value::Integer(upper)];
    let mut scope_sql = String::new();
    scope.append_sql_values("canonical_nodes.scope", &mut scope_sql, &mut binds);
    let existence = view.existence_sql("canonical_nodes");
    let eligibility = dependency_closure::read_eligibility_sql(
        "canonical_nodes",
        view.include_superseded,
        view.include_inactive,
        view.include_out_of_window,
        2,
    );
    let sql = format!(
        "SELECT logical_id, kind, body, write_cursor, valid_from, valid_until, properties \
         FROM canonical_nodes \
         WHERE {scope_sql}{existence}{eligibility} \
           AND logical_id IS NOT NULL \
           AND ( (valid_from IS NOT NULL AND valid_from > ?1 AND valid_from <= ?2) \
              OR (valid_until IS NOT NULL AND valid_until > ?1 AND valid_until <= ?2) ) \
         ORDER BY write_cursor"
    );
    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)?;
    let mut statement = tx.prepare(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(binds.iter()), |row| {
        let valid_from: Option<i64> = row.get(4)?;
        let valid_until: Option<i64> = row.get(5)?;
        Ok(BoundaryCrossing {
            node: NodeRecord {
                logical_id: row.get(0)?,
                kind: row.get(1)?,
                body: row.get(2)?,
                write_cursor: row.get::<_, i64>(3)? as u64,
                properties: crate::properties::decode_properties_row_col(row, 6)?,
            },
            became_valid_at: valid_from.filter(|t| *t > since && *t <= upper),
            became_invalid_at: valid_until.filter(|t| *t > since && *t <= upper),
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Slice 20 (G5) / Slice 50 (1F) — execute paginated `graph_neighbors` on the DEFERRED
/// reader transaction. Called inside the reader worker loop.
#[allow(clippy::too_many_arguments)]
pub(crate) fn graph_neighbors_in_tx(
    reader: &mut Connection,
    root_logical_id: &str,
    depth: u32,
    direction: TraversalDirection,
    view: &ReadView,
    limit: Option<usize>,
    cursor: Option<&str>,
    scope: &ScopePredicate,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> Result<GraphNeighborsPageV1, EngineError> {
    #[cfg(feature = "tc5-benchmark")]
    tc5_benchmark::record_graph_route();
    let effective_limit = limit.unwrap_or(DEFAULT_NEIGHBORS_LIMIT);
    if effective_limit == 0 || effective_limit > MAX_NEIGHBORS_LIMIT {
        return Err(EngineError::InvalidArgument {
            msg: format!(
                "neighbors limit {effective_limit} is out of range; must be between 1 and {MAX_NEIGHBORS_LIMIT}"
            ),
        });
    }
    let page_limit_u32 = u32::try_from(effective_limit).map_err(|_| EngineError::Storage)?;
    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)
        .map_err(|_| EngineError::Storage)?;
    let request_digest = neighbors_request_digest(root_logical_id, depth, direction, view);

    let (after_keyset, effective_view) = if let Some(raw_cursor) = cursor {
        let verified = verify_cursor(
            &tx,
            raw_cursor,
            GraphCursorOp::GraphNeighbors,
            request_digest,
            scope,
            page_limit_u32,
            ExpectedSnapshotBinding::Current { include_query_seed_state: false },
        )?;
        let GraphCursorKeyset::Neighbors(keyset) = verified.keyset else {
            return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
        };
        if keyset.min_depth == 0
            || keyset.min_depth > depth
            || (depth == 1 && keyset.min_depth != 1)
        {
            return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
        }
        let mut pinned = *view;
        pinned.valid_as_of = Some(verified.effective_valid_at);
        (Some(keyset), pinned)
    } else {
        (None, *view)
    };

    let frozen = effective_view.freeze();
    let mut binds: Vec<rusqlite::types::Value> = vec![
        rusqlite::types::Value::Text(root_logical_id.to_string()),
        rusqlite::types::Value::Integer(i64::from(depth)),
        rusqlite::types::Value::Integer(frozen.now_param().unwrap_or_default()),
        rusqlite::types::Value::Integer(frozen.edge_now()),
    ];
    let limit_plus_1 = effective_limit.saturating_add(1);

    let (mut rows_with_meta, observed_cte_rows): (Vec<(NodeRecord, String, u32)>, usize) = if depth
        == 1
    {
        let after_ref = after_keyset.as_ref().map(|k| {
            let s = scope.read_scopes()[k.last_scope_index as usize].as_str();
            (k.last_logical_id.as_str(), s)
        });
        let sql = build_direct_neighbors_sql(
            direction,
            &effective_view,
            scope,
            after_ref,
            limit_plus_1,
            &mut binds,
        );
        let mut statement = tx.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let mapped = statement
            .query_map(rusqlite::params_from_iter(binds.iter()), |row| {
                let node = NodeRecord {
                    logical_id: row.get(0)?,
                    kind: row.get(1)?,
                    body: row.get(2)?,
                    write_cursor: row.get::<_, i64>(3)? as u64,
                    properties: crate::properties::decode_properties_row_col(row, 4)?,
                };
                let row_scope: String = row.get(5)?;
                Ok((node, row_scope, 1u32))
            })
            .map_err(|_| EngineError::Storage)?;
        let mut out = Vec::new();
        for row in mapped {
            out.push(row.map_err(|_| EngineError::Storage)?);
        }
        (out, 0)
    } else {
        let after_ref = after_keyset.as_ref().map(|k| {
            let s = scope.read_scopes()[k.last_scope_index as usize].as_str();
            (k.min_depth, k.last_logical_id.as_str(), s)
        });
        let sql =
            build_bfs_sql(direction, &effective_view, scope, after_ref, limit_plus_1, &mut binds);
        let mut statement = tx.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let mapped = statement
            .query_map(rusqlite::params_from_iter(binds.iter()), |row| {
                let cte_rows = row.get::<_, i64>(0)?.max(0) as usize;
                let logical_id: Option<String> = row.get(1)?;
                if let Some(logical_id) = logical_id {
                    let node = NodeRecord {
                        logical_id,
                        kind: row.get(2)?,
                        body: row.get(3)?,
                        write_cursor: row.get::<_, i64>(4)? as u64,
                        properties: crate::properties::decode_properties_row_col(row, 5)?,
                    };
                    let row_scope: String = row.get(6)?;
                    let min_depth = u32::try_from(row.get::<_, i64>(7)?).unwrap_or(1);
                    Ok((cte_rows, Some((node, row_scope, min_depth))))
                } else {
                    Ok((cte_rows, None))
                }
            })
            .map_err(|_| EngineError::Storage)?;
        let mut out = Vec::new();
        let mut cte_rows = 0usize;
        for row in mapped {
            let (observed, item) = row.map_err(|_| EngineError::Storage)?;
            cte_rows = observed;
            if let Some(entry) = item {
                out.push(entry);
            }
        }
        (out, cte_rows)
    };

    let (complete, truncation_reason, next_cursor) = if observed_cte_rows > GRAPH_BFS_CTE_CAP {
        rows_with_meta.truncate(effective_limit);
        (false, Some(GraphTruncationReasonV1::CteCap), None)
    } else if rows_with_meta.len() > effective_limit {
        rows_with_meta.truncate(effective_limit);
        let (last_node, last_scope, last_min_depth) =
            rows_with_meta.last().expect("effective_limit >= 1");
        let last_scope_index = scope_index_for(scope, last_scope).ok_or(EngineError::Storage)?;
        let watermarks = frozen_read::capture_graph_snapshot_watermarks(&tx, scope, false)?;
        let token = mint_cursor(
            &tx,
            GraphCursorOp::GraphNeighbors,
            request_digest,
            frozen.edge_now(),
            GraphSnapshotBinding::CurrentWatermarks(watermarks),
            scope,
            page_limit_u32,
            GraphCursorKeyset::Neighbors(GraphNeighborsKeyset {
                min_depth: *last_min_depth,
                last_logical_id: last_node.logical_id.clone(),
                last_scope_index,
            }),
        )?;
        (false, Some(GraphTruncationReasonV1::ResultLimit), Some(token))
    } else {
        (true, None, None)
    };

    tx.commit().map_err(|_| EngineError::Storage)?;
    let nodes = rows_with_meta.into_iter().map(|(node, _, _)| node).collect();
    Ok(GraphNeighborsPageV1 {
        schema_version: SCHEMA_VERSION,
        nodes,
        complete,
        truncation_reason,
        next_cursor,
    })
}

/// Slice 20 (G6) — resolve search hit `write_cursor`s to `logical_id`s, run
/// BFS for each root, and merge into a [`SearchExpandResult`]. Called inside
/// the reader worker loop on the DEFERRED reader transaction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn search_expand_in_tx(
    reader: &mut Connection,
    search_hits: &[SearchHit],
    depth: u32,
    view: ReadView,
    filter: Option<&SearchFilter>,
    scope: &ScopePredicate,
    frozen_binding: Option<&frozen_read::FrozenReadBinding>,
    frozen_context: Option<&frozen_read::ReadContextV1>,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> Result<SearchExpandResult, SearchExpandHandlerError> {
    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)?;
    if let Some(expected) = frozen_binding {
        let fallback_context;
        let ctx = match frozen_context {
            Some(ctx) => ctx,
            None => {
                fallback_context = frozen_read::ReadContextV1 {
                    schema_version: frozen_read::FROZEN_READ_SCHEMA_VERSION,
                    view,
                    eligibility: filter.cloned().unwrap_or_default(),
                };
                &fallback_context
            }
        };
        frozen_read::validate_snapshot(
            &tx,
            ctx,
            expected,
            scope,
            frozen_read::ReadSurface::GraphOrEdge,
        )
        .map_err(SearchExpandHandlerError::FrozenRead)?;
    }
    if let Some(filter) = filter {
        validate_filter_attributes_on_snapshot(&tx, filter)?;
    }
    let result = search_expand_on_snapshot(&tx, search_hits, depth, view.freeze(), filter, scope)?;
    tx.commit()?;
    Ok(result)
}

/// Resolve and expand search hits on an already-pinned reader snapshot.
pub(crate) fn search_expand_on_snapshot<H: RankedHit>(
    tx: &Connection,
    search_hits: &[H],
    depth: u32,
    frozen: FrozenView,
    filter: Option<&SearchFilter>,
    scope: &ScopePredicate,
) -> Result<SearchExpandResult, SearchExpandHandlerError> {
    let mut hit_logical_ids: Vec<Option<(String, String)>> = Vec::with_capacity(search_hits.len());
    {
        let node_predicate = frozen.node_sql("canonical_nodes", 2);
        let mut node_prefix_params = vec![rusqlite::types::Value::Integer(0)];
        if let Some(now) = frozen.now_param() {
            node_prefix_params.push(rusqlite::types::Value::Integer(now));
        }
        let mut node_scope_sql = String::new();
        scope.append_sql_values(
            "canonical_nodes.scope",
            &mut node_scope_sql,
            &mut node_prefix_params,
        );
        let mut node_stmt = tx.prepare(&format!(
            "SELECT logical_id, scope FROM canonical_nodes
             WHERE write_cursor = ?1 AND ({node_scope_sql}){node_predicate}
             LIMIT 1"
        ))?;
        let edge_existence = frozen.view.edge_existence_sql("canonical_edges");
        let edge_predicate = edge_validity_sql_for_view("canonical_edges", 2, &frozen.view);
        let mut edge_prefix_params = vec![
            rusqlite::types::Value::Integer(0),
            rusqlite::types::Value::Integer(frozen.edge_now()),
        ];
        let mut edge_scope_sql = String::new();
        scope.append_sql_values(
            "canonical_edges.scope",
            &mut edge_scope_sql,
            &mut edge_prefix_params,
        );
        let mut edge_stmt = tx.prepare(&format!(
            "SELECT 1 FROM canonical_edges
             WHERE write_cursor = ?1 AND ({edge_scope_sql}){edge_existence}{edge_predicate}
             LIMIT 1"
        ))?;
        for hit in search_hits {
            let hit = hit.hit();
            if hit.branch == SoftFallbackBranch::TextEdge {
                let cursor_i64 = hit.write_cursor as i64;
                edge_prefix_params[0] = rusqlite::types::Value::Integer(cursor_i64);
                let active: Option<i32> = edge_stmt
                    .query_row(rusqlite::params_from_iter(edge_prefix_params.iter()), |row| {
                        row.get(0)
                    })
                    .optional()?;
                if active.is_some() {
                    hit_logical_ids.push(Some((String::new(), String::new())));
                } else {
                    hit_logical_ids.push(None);
                }
            } else {
                let cursor_i64 = hit.write_cursor as i64;
                node_prefix_params[0] = rusqlite::types::Value::Integer(cursor_i64);
                let resolved = node_stmt
                    .query_row(rusqlite::params_from_iter(node_prefix_params.iter()), |row| {
                        Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?))
                    })
                    .optional()?;
                match resolved {
                    None => hit_logical_ids.push(None),
                    Some((None, _)) => hit_logical_ids.push(Some((String::new(), String::new()))),
                    Some((Some(lid), row_scope)) => hit_logical_ids.push(Some((row_scope, lid))),
                }
            }
        }
    }

    let hit_id_set: std::collections::HashSet<(String, String)> =
        hit_logical_ids.iter().flatten().filter(|(_, lid)| !lid.is_empty()).cloned().collect();

    let (bfs_sql, bfs_parameter_template) = build_bfs_with_depth_sql(tx, frozen, filter)?;
    let depth_i64 = depth as i64;
    let mut nearest_hop: std::collections::HashMap<(String, String), (NodeRecord, u32)> =
        std::collections::HashMap::new();

    let mut any_cte_cap = false;
    let mut any_result_limit = false;

    if depth > 0 {
        let mut bfs_stmt = tx.prepare(&bfs_sql)?;
        let edge_now = frozen.edge_now();
        for (root_scope, root_id) in
            hit_logical_ids.iter().flatten().filter(|(_, lid)| !lid.is_empty())
        {
            let mut binds = bfs_parameter_template.clone();
            binds[0] = rusqlite::types::Value::Text(root_id.clone());
            binds[1] = rusqlite::types::Value::Integer(depth_i64);
            binds[2] = rusqlite::types::Value::Integer(edge_now);
            binds[3] = rusqlite::types::Value::Text(root_scope.clone());
            let neighbor_rows =
                bfs_stmt.query_map(rusqlite::params_from_iter(binds.iter()), |row| {
                    let cte_rows = row.get::<_, i64>(0)?.max(0) as usize;
                    let logical_id: Option<String> = row.get(1)?;
                    if let Some(logical_id) = logical_id {
                        let node = NodeRecord {
                            logical_id,
                            kind: row.get(2)?,
                            body: row.get(3)?,
                            write_cursor: row.get::<_, i64>(4)? as u64,
                            properties: crate::properties::decode_properties_row_col(row, 6)?,
                        };
                        let min_depth: i64 = row.get(5)?;
                        let row_scope: String = row.get(7)?;
                        Ok((cte_rows, Some((row_scope, node, min_depth as u32))))
                    } else {
                        Ok((cte_rows, None))
                    }
                })?;
            let mut root_cte_rows = 0usize;
            let mut root_nodes = Vec::new();
            for row_result in neighbor_rows {
                let (observed_cte, item) = row_result?;
                root_cte_rows = observed_cte;
                if let Some(entry) = item {
                    root_nodes.push(entry);
                }
            }
            if root_cte_rows > GRAPH_BFS_CTE_CAP {
                any_cte_cap = true;
            }
            if root_nodes.len() > GRAPH_NEIGHBORS_HARD_CAP {
                any_result_limit = true;
                root_nodes.truncate(GRAPH_NEIGHBORS_HARD_CAP);
            }
            for (row_scope, node, hop_count) in root_nodes {
                let key = (row_scope, node.logical_id.clone());
                if hit_id_set.contains(&key) {
                    continue;
                }
                nearest_hop
                    .entry(key)
                    .and_modify(|(_, prev_hop)| {
                        if hop_count < *prev_hop {
                            *prev_hop = hop_count;
                        }
                    })
                    .or_insert((node, hop_count));
            }
        }
    }

    let (complete, truncation_reason) = if any_cte_cap {
        (false, Some(GraphTruncationReasonV1::CteCap))
    } else if any_result_limit {
        (false, Some(GraphTruncationReasonV1::ResultLimit))
    } else {
        (true, None)
    };

    let mut expanded: Vec<(NodeRecord, u32)> = nearest_hop.into_values().collect();
    expanded.sort_by(|(a, _), (b, _)| {
        a.logical_id.cmp(&b.logical_id).then_with(|| a.write_cursor.cmp(&b.write_cursor))
    });

    let resolved_hits: Vec<SearchHit> = search_hits
        .iter()
        .zip(hit_logical_ids.iter())
        .filter_map(|(hit, lid)| lid.as_ref().map(|_| hit.hit().clone()))
        .collect();

    let mut all_logical_ids: Vec<String> = hit_logical_ids
        .into_iter()
        .flatten()
        .filter_map(|(_, lid)| (!lid.is_empty()).then_some(lid))
        .collect();
    for (node, _) in &expanded {
        if !all_logical_ids.contains(&node.logical_id) {
            all_logical_ids.push(node.logical_id.clone());
        }
    }

    Ok(SearchExpandResult {
        search_hits: resolved_hits,
        expanded,
        all_logical_ids,
        degradations: Vec::new(),
        complete,
        truncation_reason,
    })
}

/// Slice 20 / Slice 50 test seam — run `EXPLAIN QUERY PLAN` on the `graph_neighbors`
/// SQL for the given depth (`depth == 1` direct keyset vs `depth > 1` BFS CTE)
/// and return the plan `detail` column (column index 3) for each row.
#[cfg(any(test, feature = "test-hooks"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn explain_graph_neighbors_in_tx(
    reader: &mut Connection,
    root_logical_id: &str,
    depth: u32,
    direction: TraversalDirection,
    after: Option<(u32, &str, &str)>,
    scope: &ScopePredicate,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> rusqlite::Result<Vec<String>> {
    // The EXPLAIN index-usage gate measures the DEFAULT (strict) read path.
    let view = ReadView::default();
    let frozen = view.freeze();
    let now = frozen.now_param().expect("the strict view always binds a validity instant");
    let mut binds = vec![
        rusqlite::types::Value::Text(root_logical_id.to_string()),
        rusqlite::types::Value::Integer(depth as i64),
        rusqlite::types::Value::Integer(now),
        rusqlite::types::Value::Integer(frozen.edge_now()),
    ];
    let sql = if depth <= 1 {
        build_direct_neighbors_sql(
            direction,
            &view,
            scope,
            after.map(|(_, id, s)| (id, s)),
            DEFAULT_NEIGHBORS_LIMIT + 1,
            &mut binds,
        )
    } else {
        build_bfs_sql(direction, &view, scope, after, DEFAULT_NEIGHBORS_LIMIT + 1, &mut binds)
    };
    let explain_sql = format!("EXPLAIN QUERY PLAN {sql}");
    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)?;
    let mut statement = tx.prepare(&explain_sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(binds.iter()), |row| row.get::<_, String>(3))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Slice 10 (`A-P2-4`) test seam — run `EXPLAIN QUERY PLAN` on the production
/// `build_bfs_with_depth_sql` query (`search_expand` BFS CTE) with either
/// `include_superseded = false` or `include_superseded = true`.
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn explain_bfs_with_depth_query(
    connection: &Connection,
    root_logical_id: &str,
    depth: u32,
    scope: &str,
    include_superseded: bool,
) -> rusqlite::Result<Vec<String>> {
    let view = ReadView { include_superseded, ..ReadView::default() };
    let frozen = view.freeze();
    let now = frozen.now_param().unwrap_or(1_750_000_000);
    let (sql, mut params) = build_bfs_with_depth_sql(connection, frozen, None)?;
    params[0] = rusqlite::types::Value::Text(root_logical_id.to_string());
    params[1] = rusqlite::types::Value::Integer(i64::from(depth));
    params[2] = rusqlite::types::Value::Integer(now);
    params[3] = rusqlite::types::Value::Text(scope.to_string());
    let explain_sql = format!("EXPLAIN QUERY PLAN {sql}");
    let mut statement = connection.prepare(&explain_sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(params.iter()), |row| row.get::<_, String>(3))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}
