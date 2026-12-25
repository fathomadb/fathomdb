#[cfg(feature = "test-hooks")]
use crate::connection_runtime::open_managed_connection;
use crate::dependency_closure;
use crate::errors::EngineError;
#[cfg(feature = "test-hooks")]
use crate::filter::SearchFilter;
use crate::filter::{Filter, Predicate, PREDICATE_PATH_ALLOWLIST};
use crate::frozen_read::{FrozenReadContextV1, FrozenReadError, FrozenReadErrorReason};
use crate::pagination::{self, PageRequestV1, PageV1};
#[cfg(feature = "test-hooks")]
use crate::read::{
    build_read_get_by_id_sql, canonical_page_query, operational_state_page_sql,
    operational_state_point_sql,
};
use crate::read::{
    NodeRecord, OpStoreRow, OperationalStateRecordV1, PageReaderError, VisibilityStateV1,
};
use crate::reader_pool::ReaderRequest;
use crate::temporal::{current_epoch_seconds, ReadView};
#[cfg(feature = "test-hooks")]
use crate::wal_runtime::ManagedConnectionCategory;
#[cfg(any(test, feature = "test-hooks"))]
use crate::write_types::RowKind;
use crate::Engine;
use rusqlite::OptionalExtension;
use std::sync::mpsc::{self, Receiver};

impl Engine {
    /// 0.8.16 Slice 5 / F9 (R-F9-1) — read back the `importance` scalar for the
    /// `canonical_nodes` row identified by `write_cursor`. `None` = SQL `NULL` =
    /// never assigned (graceful-absent). The reciprocal read for
    /// [`Engine::write_node_importance`].
    pub fn node_importance(&self, write_cursor: u64) -> Result<Option<f64>, EngineError> {
        let _operation = self.ensure_open()?;
        let scope = self.scope_predicate();
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        let mut binds = vec![
            rusqlite::types::Value::Integer(
                i64::try_from(write_cursor).map_err(|_| EngineError::Storage)?,
            ),
            rusqlite::types::Value::Integer(current_epoch_seconds()),
        ];
        let eligibility =
            dependency_closure::read_eligibility_sql("canonical_nodes", false, false, false, 2);
        let mut scope_sql = String::new();
        scope.append_sql_values("canonical_nodes.scope", &mut scope_sql, &mut binds);
        connection
            .query_row(
                &format!(
                    "SELECT importance FROM canonical_nodes \
                     WHERE write_cursor = ?1 AND {scope_sql}{eligibility} LIMIT 1"
                ),
                rusqlite::params_from_iter(binds.iter()),
                |r| r.get::<_, Option<f64>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(|_| EngineError::Storage)
    }

    /// Test-only matched-shape canonical query without frozen-token or cursor work.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn read_canonical_page_baseline_for_test(
        &self,
        kind: &str,
        context: &FrozenReadContextV1,
        limit: usize,
    ) -> Result<Vec<NodeRecord>, EngineError> {
        let _operation = self.ensure_open()?;
        let (respond, receive) = mpsc::sync_channel(1);
        self.reader_pool
            .dispatch(ReaderRequest::canonical_page_baseline(
                kind.to_string(),
                context.clone(),
                limit,
                respond,
            ))
            .map_err(|_| EngineError::Closing)?;
        self.receive_page_result(receive)
    }

    /// Slice 30 (G2) — `read.get`: active-only point lookup by `logical_id`.
    /// Delegates to [`Engine::read_get_many`]; returns the single slot. A
    /// missing/superseded id is `None` (a normal absence, not an error). Reads
    /// ride the ReaderWorkerPool DEFERRED-tx path (never the writer lock).
    pub fn read_get(
        &self,
        logical_id: &str,
        view: &ReadView,
    ) -> Result<Option<NodeRecord>, EngineError> {
        let ids = [logical_id.to_string()];
        let rows = self.read_get_many(&ids, view)?;
        Ok(rows.into_iter().next().flatten())
    }

    /// Slice 30 (G2) — `read.get_many`: active-only point lookup over many
    /// `logical_id`s. Returns one slot per requested id in REQUEST ORDER, `None`
    /// where no active row carries that id (partial, never all-or-nothing).
    pub fn read_get_many(
        &self,
        logical_ids: &[String],
        view: &ReadView,
    ) -> Result<Vec<Option<NodeRecord>>, EngineError> {
        let _operation = self.ensure_open()?;
        if logical_ids.is_empty() {
            return Ok(Vec::new());
        }
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request = ReaderRequest::get_by_id(logical_ids.to_vec(), *view, response_tx);
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        match response_rx.recv().map_err(|_| EngineError::Storage)? {
            Ok(rows) => Ok(rows),
            Err(err) => {
                self.emit_sqlite_internal_error(&err);
                Err(EngineError::Storage)
            }
        }
    }

    /// Slice 30 (G3) — `read.collection`: paginated op-store read-back over
    /// `operational_mutations` for `collection`, `ORDER BY id`. `limit` is
    /// MANDATORY (clamped to the ~1M cap); `after_id` is the exclusive cursor.
    /// Reads ride the ReaderWorkerPool DEFERRED-tx path.
    pub fn read_collection(
        &self,
        collection: &str,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<OpStoreRow>, EngineError> {
        self.read_collection_dispatch(collection, after_id, limit)
    }

    /// Slice 30 (G3) — `read.mutations`: the mutation-log-oriented alias surface
    /// over the SAME op-store read-back as [`Engine::read_collection`].
    pub fn read_mutations(
        &self,
        collection: &str,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<OpStoreRow>, EngineError> {
        self.read_collection_dispatch(collection, after_id, limit)
    }

    /// 0.8.31 Slice 20 — list all registered operational collections ordered
    /// deterministically by `name ASC` via the `ReaderWorkerPool`.
    pub fn read_operational_collections(
        &self,
    ) -> Result<Vec<crate::properties::OperationalCollectionInfo>, EngineError> {
        let _operation = self.ensure_open()?;
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request = ReaderRequest::read_operational_collections(response_tx);
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        match response_rx.recv().map_err(|_| EngineError::Storage)? {
            Ok(rows) => Ok(rows),
            Err(err) => {
                self.emit_sqlite_internal_error(&err);
                Err(EngineError::Storage)
            }
        }
    }

    /// 0.8.31 Slice 20 — look up one registered operational collection by
    /// `name` via the `ReaderWorkerPool`. Returns `Ok(None)` when absent.
    pub fn read_operational_collection_info(
        &self,
        name: &str,
    ) -> Result<Option<crate::properties::OperationalCollectionInfo>, EngineError> {
        let _operation = self.ensure_open()?;
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request =
            ReaderRequest::read_operational_collection_info(name.to_string(), response_tx);
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        match response_rx.recv().map_err(|_| EngineError::Storage)? {
            Ok(row) => Ok(row),
            Err(err) => {
                self.emit_sqlite_internal_error(&err);
                Err(EngineError::Storage)
            }
        }
    }

    /// `EP-01` — read the database's content-free visibility state in one
    /// deferred reader transaction without acquiring the writer lock.
    ///
    /// Applies the in-process monotonic `fetch_max` generation-regression guard
    /// (`EngineError::FrozenRead(StateUnavailable)` on regression). Note that
    /// append-only `operational_mutations` writes do not carry a read-visibility
    /// trigger, so `canonical_write_boundary` can advance without advancing
    /// `generation`.
    pub fn read_visibility_state(&self) -> Result<VisibilityStateV1, EngineError> {
        let _operation = self.ensure_open()?;
        // Capture the causal floor strictly before dispatching so the reader
        // transaction's WAL read mark happens-after any commit reflected in
        // `floor_before_tx`, without falsely rejecting valid concurrent snapshots.
        let floor_before_tx =
            self.read_visibility_generation.load(std::sync::atomic::Ordering::Acquire);
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request = ReaderRequest::visibility_state(response_tx);
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        let state = response_rx.recv().map_err(|_| EngineError::Storage)??;
        self.read_visibility_generation
            .fetch_max(state.generation, std::sync::atomic::Ordering::AcqRel);
        if state.generation < floor_before_tx {
            return Err(FrozenReadError {
                reason: FrozenReadErrorReason::StateUnavailable,
                field_path: "/token".to_string(),
            }
            .into());
        }
        Ok(state)
    }

    /// Governed `read.catalog()` (`ADR-0.8.39 #112`) — return a bounded,
    /// snapshot-consistent, `D01` `ScopePolicy`-nondisclosing store catalog on
    /// one `DEFERRED` reader transaction without acquiring the writer lock.
    ///
    /// Evaluates canonical rows under [`ReadView::default()`], enforces
    /// `CatalogBudget` bounds (`200` items/section, `100_000` row scans,
    /// `2 MiB` byte budget, `4_096 B` name preview, `25 s` wall clock), and
    /// succeeds identically on [`Engine::open_readonly`] handles.
    pub fn read_catalog(&self) -> Result<crate::catalog::CatalogV1, EngineError> {
        let _operation = self.ensure_open()?;
        let runtime_embedder_available = self.usable_dense_runtime();
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request = ReaderRequest::catalog(runtime_embedder_available, response_tx);
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        response_rx.recv().map_err(|_| EngineError::Storage)?
    }

    fn read_collection_dispatch(
        &self,
        collection: &str,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<OpStoreRow>, EngineError> {
        let _operation = self.ensure_open()?;
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request =
            ReaderRequest::read_collection(collection.to_string(), after_id, limit, response_tx);
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        match response_rx.recv().map_err(|_| EngineError::Storage)? {
            Ok(rows) => Ok(rows),
            Err(err) => {
                self.emit_sqlite_internal_error(&err);
                Err(EngineError::Storage)
            }
        }
    }

    /// Slice 35 (G4) — `read.list`: list active `canonical_nodes` of a given
    /// `kind`, optionally filtered by a closed [`Predicate`] set, up to `limit`
    /// rows. Returns `Vec<NodeRecord>` (active only; `superseded_at IS NULL`).
    ///
    /// Multiple predicates are combined as AND (D-F5). An empty predicate slice
    /// returns all active nodes of the given kind up to `limit` (unfiltered path).
    /// Compilation target: `json_extract(body, '$.field') <op> ?` with bound
    /// parameters (injection-safe per D-F4). See `dev/adr/ADR-0.8.0-filter-grammar.md`.
    ///
    /// Path validation happens at [`Predicate`] construction time; `read_list`
    /// revalidates as defense-in-depth (enum variants are `pub`, so direct
    /// struct-literal construction could bypass the constructors).
    pub fn read_list(
        &self,
        kind: &str,
        predicates: &[Predicate],
        limit: usize,
        view: &ReadView,
    ) -> Result<Vec<NodeRecord>, EngineError> {
        self.read_list_with_extras(kind, predicates, &[], &[], limit, view)
    }

    fn read_list_with_extras(
        &self,
        kind: &str,
        predicates: &[Predicate],
        source_types: &[String],
        property_predicates: &[crate::properties::PropertyPredicate],
        limit: usize,
        view: &ReadView,
    ) -> Result<Vec<NodeRecord>, EngineError> {
        let _operation = self.ensure_open()?;
        // Defense-in-depth: revalidate paths even if the caller bypassed the
        // validated constructors by constructing enum variants directly.
        for pred in predicates {
            let path = Predicate::path(pred);
            if !PREDICATE_PATH_ALLOWLIST.contains(&path) {
                return Err(EngineError::InvalidFilter {
                    reason: format!("path '{path}' is not in the predicate path allowlist"),
                });
            }
        }
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let request = ReaderRequest::read_list(
            kind.to_string(),
            predicates.to_vec(),
            source_types.to_vec(),
            property_predicates.to_vec(),
            limit,
            *view,
            response_tx,
        );
        if self.reader_pool.dispatch(request).is_err() {
            return Err(EngineError::Closing);
        }
        self.receive_page_result(response_rx)
    }

    /// 0.8.11 Slice 40 (#17) — unified-`Filter` entry point for the
    /// canonical_nodes `read.list` backend. Accepts the **full** [`FilterTerm`]
    /// set (D3): `Json` runs the shipped allowlisted `json_extract` path;
    /// `Status`/`CreatedAfter` lower to allowlisted json-paths; `Kind`/`SourceType`
    /// **constant-fold** against the partition `kind` (a guaranteed-empty fold
    /// returns an empty `Vec` without touching SQL); `Property` filters on
    /// declared `node` + `Filterable` properties via `canonical_property_values`
    /// (or inline `(body, properties)` under relaxed `ReadView`).
    pub fn read_list_filter(
        &self,
        kind: &str,
        filter: &Filter,
        limit: usize,
        view: &ReadView,
    ) -> Result<Vec<NodeRecord>, EngineError> {
        let _operation = self.ensure_open()?;
        match filter.decompose_for_read_list(kind)? {
            None => Ok(Vec::new()),
            Some((preds, source_types, property_predicates)) => self.read_list_with_extras(
                kind,
                &preds,
                &source_types,
                &property_predicates,
                limit,
                view,
            ),
        }
    }

    /// Read one stable keyset page of canonical logical nodes.
    ///
    /// The authenticated frozen context supplies validity and eligibility.
    /// Continuations are database-, selector-, context-, and limit-bound and
    /// refuse after relevant state drift.
    pub fn read_canonical_page(
        &self,
        kind: &str,
        context: &FrozenReadContextV1,
        page: &PageRequestV1,
    ) -> Result<PageV1<NodeRecord>, EngineError> {
        let _operation = self.ensure_open()?;
        pagination::validate_request(page)?;
        let (respond, receive) = mpsc::sync_channel(1);
        self.reader_pool
            .dispatch(ReaderRequest::canonical_page(
                kind.to_string(),
                context.clone(),
                page.clone(),
                respond,
            ))
            .map_err(|_| EngineError::Closing)?;
        self.receive_page_result(receive)
    }

    /// Read the current value of one governed `latest_state` record.
    ///
    /// Supplying a frozen context binds this point read to the same authority
    /// used by a page walk. A context is optional for an ordinary current read.
    pub fn read_operational_state(
        &self,
        collection: &str,
        record_key: &str,
        context: Option<&FrozenReadContextV1>,
    ) -> Result<Option<OperationalStateRecordV1>, EngineError> {
        let _operation = self.ensure_open()?;
        let (respond, receive) = mpsc::sync_channel(1);
        self.reader_pool
            .dispatch(ReaderRequest::operational_state(
                collection.to_string(),
                record_key.to_string(),
                context.cloned(),
                respond,
            ))
            .map_err(|_| EngineError::Closing)?;
        self.receive_page_result(receive)
    }

    /// Read one stable keyset page of a governed `latest_state` collection.
    pub fn read_operational_state_page(
        &self,
        collection: &str,
        context: &FrozenReadContextV1,
        page: &PageRequestV1,
    ) -> Result<PageV1<OperationalStateRecordV1>, EngineError> {
        let _operation = self.ensure_open()?;
        pagination::validate_request(page)?;
        let (respond, receive) = mpsc::sync_channel(1);
        self.reader_pool
            .dispatch(ReaderRequest::operational_state_page(
                collection.to_string(),
                context.clone(),
                page.clone(),
                respond,
            ))
            .map_err(|_| EngineError::Closing)?;
        self.receive_page_result(receive)
    }

    pub(crate) fn receive_page_result<T>(
        &self,
        receive: Receiver<Result<T, PageReaderError>>,
    ) -> Result<T, EngineError> {
        match receive.recv().map_err(|_| EngineError::Storage)? {
            Ok(value) => Ok(value),
            Err(PageReaderError::Engine(error)) => {
                self.counters.record_engine_error(&error);
                Err(error)
            }
            Err(PageReaderError::Sqlite(error)) => {
                self.emit_sqlite_internal_error(&error);
                self.counters.record_engine_error(&EngineError::Storage);
                Err(EngineError::Storage)
            }
        }
    }
}

impl Engine {
    /// EXP-S (0.8.14 Slice 5, D1) — select the active canonical rows carrying a
    /// given `row_kind`, returning their `write_cursor`s in cursor order. Proves
    /// the engine can query/select rows by the structural `row_kind` axis.
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn canonical_rows_with_row_kind_for_test(
        &self,
        row_kind: RowKind,
    ) -> Result<Vec<u64>, EngineError> {
        let _operation = self.ensure_open()?;
        let scope = self.scope_predicate();
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        let mut binds = vec![rusqlite::types::Value::Text(row_kind.as_str().to_string())];
        let mut scope_sql = String::new();
        scope.append_sql_values("scope", &mut scope_sql, &mut binds);
        let mut stmt = connection
            .prepare(&format!(
                "SELECT write_cursor FROM canonical_nodes
                 WHERE {scope_sql} AND row_kind = ?1 AND superseded_at IS NULL
                 ORDER BY write_cursor"
            ))
            .map_err(|_| EngineError::Storage)?;
        let cursors = stmt
            .query_map(rusqlite::params_from_iter(binds.iter()), |row| row.get::<_, u64>(0))
            .map_err(|_| EngineError::Storage)?
            .collect::<rusqlite::Result<Vec<u64>>>()
            .map_err(|_| EngineError::Storage)?;
        Ok(cursors)
    }

    /// Test-only `EXPLAIN QUERY PLAN` output for `read::canonical_page_query` with a caller filter.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn explain_canonical_page_query_for_test(
        &self,
        kind: &str,
        filter: &SearchFilter,
    ) -> Result<Vec<String>, EngineError> {
        let _operation = self.ensure_open()?;
        let scope = self.scope_predicate();
        let connection = open_managed_connection(
            &self.path,
            ManagedConnectionCategory::RuntimeProbe,
            &self.managed_connections,
        )
        .map_err(|_| EngineError::Storage)?;
        let (sql, binds) = canonical_page_query(kind, &ReadView::default(), filter, 0, 10, &scope)
            .map_err(|_| EngineError::Storage)?;
        let mut statement = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .map_err(|_| EngineError::Storage)?;
        let rows = statement
            .query_map(rusqlite::params_from_iter(binds.iter()), |row| row.get::<_, String>(3))
            .map_err(|_| EngineError::Storage)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|_| EngineError::Storage)
    }

    /// Test-only `EXPLAIN QUERY PLAN` output for the three Slice 45 read shapes.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn slice45_page_query_plans_for_test(
        &self,
        kind: &str,
    ) -> Result<Vec<(String, Vec<String>)>, EngineError> {
        let _operation = self.ensure_open()?;
        let scope = self.scope_predicate();
        let connection = open_managed_connection(
            &self.path,
            ManagedConnectionCategory::RuntimeProbe,
            &self.managed_connections,
        )
        .map_err(|_| EngineError::Storage)?;
        let (canonical_sql, canonical_binds) = canonical_page_query(
            kind,
            &ReadView::default(),
            &SearchFilter::default(),
            0,
            100,
            &scope,
        )
        .map_err(|_| EngineError::Storage)?;
        let mut point_binds = vec![
            rusqlite::types::Value::Text("state".to_string()),
            rusqlite::types::Value::Text("key".to_string()),
        ];
        scope.push_values(&mut point_binds);
        let mut page_binds = vec![
            rusqlite::types::Value::Text("state".to_string()),
            rusqlite::types::Value::Integer(0),
            rusqlite::types::Value::Integer(101),
        ];
        scope.push_values(&mut page_binds);
        let plans = [
            ("canonical_page", canonical_sql, canonical_binds),
            ("operational_point", operational_state_point_sql(&scope), point_binds),
            ("operational_page", operational_state_page_sql(&scope), page_binds),
        ];
        plans
            .into_iter()
            .map(|(name, sql, binds)| {
                let mut statement = connection
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                    .map_err(|_| EngineError::Storage)?;
                let details = statement
                    .query_map(rusqlite::params_from_iter(binds.iter()), |row| row.get(3))
                    .map_err(|_| EngineError::Storage)?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(|_| EngineError::Storage)?;
                Ok((name.to_string(), details))
            })
            .collect()
    }

    /// Test-only SQL and `EXPLAIN QUERY PLAN` output for `read_get_by_id_in_tx`.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn read_get_by_id_explain_plan_for_test(
        &self,
        logical_ids: &[String],
        view: ReadView,
    ) -> Result<(String, Vec<String>), EngineError> {
        let _operation = self.ensure_open()?;
        let scope = self.scope_predicate();
        let guard = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = guard.as_ref().ok_or(EngineError::Closing)?;
        let unique: Vec<&String> = {
            let mut seen = std::collections::HashSet::new();
            logical_ids.iter().filter(|id| seen.insert((*id).clone())).collect()
        };
        let has_deps = dependency_closure::has_source_dependencies(connection, &scope)
            .map_err(|_| EngineError::Storage)?;
        let (sql, binds) = build_read_get_by_id_sql(&unique, &view, &scope, has_deps);
        let mut statement = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .map_err(|_| EngineError::Storage)?;
        let details = statement
            .query_map(rusqlite::params_from_iter(binds.iter()), |row| row.get(3))
            .map_err(|_| EngineError::Storage)?
            .collect::<Result<Vec<String>, _>>()
            .map_err(|_| EngineError::Storage)?;
        Ok((sql, details))
    }
}
