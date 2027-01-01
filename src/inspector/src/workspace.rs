use super::*;
use crate::failure::Failure;
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;

pub(crate) const WORKSPACE_FORMAT: &str = "fathomdb-inspector-workspace-v1";
pub(crate) const WORKSPACE_VERSION: u32 = 1;
pub(crate) const MAX_WORKSPACE_BYTES: usize = 512 * 1024;
pub(crate) const MAX_SAVED_QUERIES: usize = 64;
pub(crate) const MAX_BOOKMARKS: usize = 100;
pub(crate) const MAX_QUERY_REQUEST_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SavedQueryV1 {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) op: String,
    pub(crate) request: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BookmarkV1 {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) class: Class,
    pub(crate) write_cursor: String,
    #[serde(default)]
    pub(crate) entry_id: Option<String>,
    pub(crate) scope: String,
    #[serde(default)]
    pub(crate) expected_revision_id: Option<String>,
    #[serde(default)]
    pub(crate) expected_logical_id: Option<String>,
    #[serde(default)]
    pub(crate) expected_state: Option<String>,
    #[serde(default)]
    pub(crate) expected_superseded: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkspaceFileV1 {
    pub(crate) format: String,
    pub(crate) version: u32,
    pub(crate) database_id: String,
    pub(crate) schema_version: u32,
    pub(crate) saved_at_epoch_ms: String,
    pub(crate) saved_policy: crate::policy::Policy,
    pub(crate) saved_queries: Vec<SavedQueryV1>,
    pub(crate) bookmarks: Vec<BookmarkV1>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BookmarkSaveInput {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) handle: String,
}

pub(crate) struct PreparedWorkspaceSave {
    pub(crate) destination: PathBuf,
    pub(crate) parent_device: u64,
    pub(crate) parent_inode: u64,
    pub(crate) bytes: Vec<u8>,
    pub(crate) saved_queries_count: usize,
    pub(crate) bookmarks_count: usize,
    pub(crate) saved_at_epoch_ms: String,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum SavedQueryRequest {
    Page {
        class: Class,
        after: String,
        limit: usize,
        #[serde(default)]
        filter: Filter,
    },
    Lexical {
        route: super::lexical::Route,
        query: String,
        property: Option<String>,
        #[serde(default)]
        filter: super::lexical::LexicalFilter,
        #[serde(default)]
        view: super::lexical::LexicalView,
        #[serde(default)]
        scope: Option<String>,
        limit: usize,
        #[serde(default)]
        collapse: Option<super::lexical::CollapseWire>,
    },
    Serving {
        query: String,
        limit: usize,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        property_predicates: Vec<super::predicates::PredicateWire>,
        #[serde(default)]
        use_graph_arm: bool,
        #[serde(default)]
        filter: super::lexical::LexicalFilter,
        #[serde(default)]
        view: super::lexical::LexicalView,
        #[serde(default)]
        collapse: Option<super::lexical::CollapseWire>,
        #[serde(default)]
        graph_options: Option<super::vector::GraphArmWire>,
        #[allow(dead_code)]
        #[serde(default)]
        include_snippets: bool,
        #[allow(dead_code)]
        #[serde(default)]
        include_hints: bool,
    },
    Distributions {
        class: Class,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        property_key: Option<String>,
        #[serde(default)]
        max_rows: Option<usize>,
    },
    LexicalStoredHistory {
        table: String,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        lifecycle: Option<String>,
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    ActuationReceipts {
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        outcome: Option<String>,
    },
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.chars().any(char::is_control)
}

fn valid_label(label: &str) -> bool {
    !label.is_empty() && label.len() <= 256 && !label.chars().any(char::is_control)
}

fn compact_columns(class: Class) -> &'static [&'static str] {
    match class {
        Class::Node => {
            &["kind", "logical_id", "source_id", "scope", "row_kind", "state", "superseded_at"]
        }
        Class::Edge => {
            &["kind", "logical_id", "source_id", "scope", "from_id", "to_id", "superseded_at"]
        }
        Class::Current | Class::Log => &["collection_name", "record_key", "scope"],
    }
}

pub(crate) fn validate_saved_queries(queries: &[SavedQueryV1]) -> Result<(), &'static str> {
    if queries.len() > MAX_SAVED_QUERIES {
        return Err("invalid_workspace");
    }
    let mut ids = HashSet::with_capacity(queries.len());
    for q in queries {
        if !valid_id(&q.id) || !ids.insert(q.id.as_str()) || !valid_label(&q.label) {
            return Err("invalid_workspace");
        }
        if !matches!(
            q.op.as_str(),
            "page"
                | "lexical"
                | "serving"
                | "distributions"
                | "lexical_stored_history"
                | "actuation_receipts"
        ) {
            return Err("invalid_workspace");
        }
        let req_bytes = serde_json::to_vec(&q.request).map_err(|_| "invalid_workspace")?;
        if req_bytes.len() > MAX_QUERY_REQUEST_BYTES {
            return Err("invalid_workspace");
        }
        if q.request.get("op").and_then(Value::as_str) != Some(q.op.as_str()) {
            return Err("invalid_workspace");
        }
        let parsed: SavedQueryRequest =
            serde_json::from_value(q.request.clone()).map_err(|_| "invalid_workspace")?;
        validate_saved_query_request(parsed)?;
    }
    Ok(())
}

fn validate_saved_query_request(req: SavedQueryRequest) -> Result<(), &'static str> {
    match req {
        SavedQueryRequest::Page { class, after, limit, filter } => {
            let after_i64: i64 = after.parse().map_err(|_| "invalid_workspace")?;
            if after_i64 < 0 || !(1..=200).contains(&limit) {
                return Err("invalid_workspace");
            }
            Reader::validate_browse_filter_shape(class, &filter)
                .map_err(|_| "invalid_workspace")?;
        }
        SavedQueryRequest::Lexical {
            route,
            query,
            property,
            filter,
            view,
            scope,
            limit,
            collapse,
        } => {
            if let Some(ref s) = scope {
                if !crate::session::valid_engine_scope(s) {
                    return Err("invalid_workspace");
                }
            }
            let lq = super::lexical::Query { route, query, property, filter, view, scope, limit };
            let (_, parsed_view) = lq.inputs().map_err(|_| "invalid_workspace")?;
            if route == super::lexical::Route::Bm25f && collapse.is_some() {
                return Err("invalid_workspace");
            }
            if let Some(ref cw) = collapse {
                cw.parse().map_err(|_| "invalid_workspace")?;
                if parsed_view.include_superseded || parsed_view.include_inactive {
                    return Err("invalid_workspace");
                }
            }
        }
        SavedQueryRequest::Serving {
            query,
            limit,
            scope,
            property_predicates,
            use_graph_arm,
            mut filter,
            view,
            collapse,
            graph_options,
            include_snippets: _,
            include_hints: _,
        } => {
            if query.trim().is_empty() || query.len() > 4096 || !(1..=100).contains(&limit) {
                return Err("invalid_workspace");
            }
            if let Some(ref s) = scope {
                if !crate::session::valid_engine_scope(s) {
                    return Err("invalid_workspace");
                }
            }
            if !property_predicates.is_empty() && !filter.property_predicates.is_empty() {
                return Err("invalid_workspace");
            }
            if !property_predicates.is_empty() {
                filter.property_predicates = property_predicates;
            }
            let (_, parsed_view) = super::lexical::validate_filter_and_view(&filter, &view)
                .map_err(|_| "invalid_workspace")?;
            if let Some(ref cw) = collapse {
                cw.parse().map_err(|_| "invalid_workspace")?;
                if use_graph_arm || parsed_view.include_superseded || parsed_view.include_inactive {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref gw) = graph_options {
                gw.parse().map_err(|_| "invalid_workspace")?;
            }
        }
        SavedQueryRequest::Distributions { class, scope, kind, property_key, max_rows } => {
            if !class.canonical() {
                return Err("invalid_workspace");
            }
            let rows = max_rows.unwrap_or(10_000);
            if !(1..=100_000).contains(&rows) {
                return Err("invalid_workspace");
            }
            if let Some(ref s) = scope {
                if !crate::session::valid_engine_scope(s) {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref k) = kind {
                if k.is_empty() || k.len() > 65536 {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref pk) = property_key {
                if !super::predicates::is_valid_key(pk) {
                    return Err("invalid_workspace");
                }
            }
        }
        SavedQueryRequest::LexicalStoredHistory {
            table,
            query,
            scope,
            lifecycle,
            after,
            limit,
        } => {
            if !matches!(
                table.as_str(),
                "search_index" | "search_index_edges" | "search_index_v2" | "property_search_index"
            ) {
                return Err("invalid_workspace");
            }
            let after_i64: i64 = match after {
                Some(ref s) => s.parse().map_err(|_| "invalid_workspace")?,
                None => 0,
            };
            let lim = limit.unwrap_or(25);
            if after_i64 < 0 || !(1..=100).contains(&lim) {
                return Err("invalid_workspace");
            }
            if let Some(ref q) = query {
                if q.len() > 4096 {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref s) = scope {
                if !crate::session::valid_engine_scope(s) {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref lc) = lifecycle {
                if !matches!(
                    lc.as_str(),
                    "all" | "active_only" | "superseded_only" | "inactive_only"
                ) {
                    return Err("invalid_workspace");
                }
            }
        }
        SavedQueryRequest::ActuationReceipts { after, limit, scope, outcome } => {
            // Session-local r<32-hex> cursors are never portable across workspace restores.
            if after.is_some() {
                return Err("invalid_workspace");
            }
            let lim = limit.unwrap_or(50);
            if !(1..=200).contains(&lim) {
                return Err("invalid_workspace");
            }
            if let Some(ref s) = scope {
                if !crate::session::valid_engine_scope(s) {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref o) = outcome {
                if !matches!(
                    o.as_str(),
                    "committed" | "committed_closure_pending" | "refused" | "erased"
                ) {
                    return Err("invalid_workspace");
                }
            }
        }
    }
    Ok(())
}

fn validate_bookmarks_schema(bookmarks: &[BookmarkV1]) -> Result<(), &'static str> {
    if bookmarks.len() > MAX_BOOKMARKS {
        return Err("invalid_workspace");
    }
    let mut ids = HashSet::with_capacity(bookmarks.len());
    for b in bookmarks {
        if !valid_id(&b.id) || !ids.insert(b.id.as_str()) || !valid_label(&b.label) {
            return Err("invalid_workspace");
        }
        let cursor: i64 = b.write_cursor.parse().map_err(|_| "invalid_workspace")?;
        if cursor <= 0 {
            return Err("invalid_workspace");
        }
        match b.class {
            Class::Log => {
                let entry_raw = b.entry_id.as_deref().ok_or("invalid_workspace")?;
                let entry: i64 = entry_raw.parse().map_err(|_| "invalid_workspace")?;
                if entry <= 0 {
                    return Err("invalid_workspace");
                }
            }
            _ => {
                if b.entry_id.is_some() {
                    return Err("invalid_workspace");
                }
            }
        }
        if !crate::session::valid_engine_scope(&b.scope) {
            return Err("invalid_workspace");
        }
        if !b.class.canonical() {
            if b.expected_revision_id.is_some()
                || b.expected_logical_id.is_some()
                || b.expected_state.is_some()
                || b.expected_superseded.is_some()
            {
                return Err("invalid_workspace");
            }
        } else {
            if let Some(ref rev) = b.expected_revision_id {
                if rev.is_empty() || rev.len() > 256 || rev.contains('\0') {
                    return Err("invalid_workspace");
                }
            }
            if let Some(ref lid) = b.expected_logical_id {
                if lid.len() > 4096 || lid.contains('\0') {
                    return Err("invalid_workspace");
                }
            }
            if b.class == Class::Node {
                if let Some(ref st) = b.expected_state {
                    if !matches!(st.as_str(), "active" | "pending" | "deleted") {
                        return Err("invalid_workspace");
                    }
                }
            } else if b.expected_state.is_some() {
                return Err("invalid_workspace");
            }
        }
    }
    Ok(())
}

impl Reader {
    pub(crate) fn prepare_workspace_save(
        &mut self,
        destination: &str,
        saved_queries: Vec<SavedQueryV1>,
        bookmarks: Vec<BookmarkSaveInput>,
    ) -> Result<PreparedWorkspaceSave, &'static str> {
        let (canon_dest, parent_device, parent_inode) =
            self.validate_path_exclusions(destination)?;
        Self::check_nonexistent_path(std::path::Path::new(destination))?;
        Self::check_nonexistent_path(&canon_dest)?;

        validate_saved_queries(&saved_queries)?;
        if bookmarks.len() > MAX_BOOKMARKS {
            return Err("invalid_workspace");
        }
        let mut seen_ids = HashSet::with_capacity(bookmarks.len());
        for b in &bookmarks {
            if !valid_id(&b.id) || !seen_ids.insert(b.id.as_str()) || !valid_label(&b.label) {
                return Err("invalid_workspace");
            }
        }

        let c = self.session.connection()?;
        let mut derived_bookmarks = Vec::with_capacity(bookmarks.len());
        for b in bookmarks {
            if self.attributes.contains_key(&b.handle) {
                return Err("unsupported_constraint");
            }
            let locator = self.handles.get(&b.handle).cloned().ok_or("reference_expired")?;
            let (_, classification) =
                match Self::summary_fields(&c, &locator, compact_columns(locator.class)) {
                    Ok(pair) => pair,
                    Err("unavailable" | "reference_expired") => return Err("reference_expired"),
                    Err("unknown_classification") => return Err("refused"),
                    Err(other) => return Err(other),
                };
            if !self.session.policy.permits(classification) {
                return Err("refused");
            }
            let row_scope: String = c
                .query_row(
                    &format!(
                        "SELECT scope FROM {} WHERE rowid=?1 AND write_cursor=?2",
                        locator.class.table()
                    ),
                    params![locator.rowid, locator.cursor],
                    |r| r.get(0),
                )
                .map_err(|_| "storage")?;
            if !crate::session::valid_engine_scope(&row_scope) {
                return Err("storage");
            }
            let (expected_revision_id, expected_logical_id, expected_state, expected_superseded) =
                if locator.class.canonical() {
                    let rev: Option<String> = c
                        .query_row(
                            "SELECT CASE WHEN octet_length(revision_id)<=256 THEN revision_id END \
                             FROM _fathomdb_artifact_revisions \
                             WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                            params![&row_scope, locator.class.label(), locator.cursor],
                            |r| r.get::<_, Option<String>>(0),
                        )
                        .optional()
                        .map_err(|_| "storage")?
                        .flatten()
                        .filter(|s: &String| !s.is_empty() && !s.contains('\0'));
                    let lid: Option<String> = c
                        .query_row(
                            &format!(
                                "SELECT CASE WHEN octet_length(logical_id)<=4096 THEN logical_id END \
                                 FROM {} WHERE rowid=?1 AND write_cursor=?2",
                                locator.class.table()
                            ),
                            params![locator.rowid, locator.cursor],
                            |r| r.get::<_, Option<String>>(0),
                        )
                        .optional()
                        .map_err(|_| "storage")?
                        .flatten()
                        .filter(|s: &String| !s.contains('\0'));
                    let superseded: bool = c
                        .query_row(
                            &format!(
                                "SELECT superseded_at IS NOT NULL FROM {} WHERE rowid=?1 AND write_cursor=?2",
                                locator.class.table()
                            ),
                            params![locator.rowid, locator.cursor],
                            |r| r.get(0),
                        )
                        .map_err(|_| "storage")?;
                    let state = if locator.class == Class::Node {
                        let st: String = c
                            .query_row(
                                "SELECT state FROM canonical_nodes WHERE rowid=?1 AND write_cursor=?2",
                                params![locator.rowid, locator.cursor],
                                |r| r.get(0),
                            )
                            .map_err(|_| "storage")?;
                        if matches!(st.as_str(), "active" | "pending" | "deleted") {
                            Some(st)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    (rev, lid, state, Some(superseded))
                } else {
                    (None, None, None, None)
                };

            derived_bookmarks.push(BookmarkV1 {
                id: b.id,
                label: b.label,
                class: locator.class,
                write_cursor: locator.cursor.to_string(),
                entry_id: if locator.class == Class::Log {
                    Some(locator.rowid.to_string())
                } else {
                    None
                },
                scope: row_scope,
                expected_revision_id,
                expected_logical_id,
                expected_state,
                expected_superseded,
            });
        }

        let saved_at_epoch_ms = crate::session::epoch_ms().to_string();
        let saved_queries_count = saved_queries.len();
        let bookmarks_count = derived_bookmarks.len();
        let workspace = WorkspaceFileV1 {
            format: WORKSPACE_FORMAT.to_string(),
            version: WORKSPACE_VERSION,
            database_id: self.session.database_id.clone(),
            schema_version: fathomdb_schema::SCHEMA_VERSION,
            saved_at_epoch_ms: saved_at_epoch_ms.clone(),
            saved_policy: self.session.policy,
            saved_queries,
            bookmarks: derived_bookmarks,
        };
        let mut bytes = serde_json::to_vec_pretty(&workspace).map_err(|_| "storage")?;
        if bytes.len() > MAX_WORKSPACE_BYTES {
            bytes = serde_json::to_vec(&workspace).map_err(|_| "storage")?;
        }
        if bytes.len() > MAX_WORKSPACE_BYTES {
            return Err("budget_exhausted");
        }
        Ok(PreparedWorkspaceSave {
            destination: canon_dest,
            parent_device,
            parent_inode,
            bytes,
            saved_queries_count,
            bookmarks_count,
            saved_at_epoch_ms,
        })
    }

    pub(crate) fn workspace_save_to_sink(
        &self,
        prepared: PreparedWorkspaceSave,
        mut sink: std::fs::File,
    ) -> Result<Value, &'static str> {
        sink.write_all(&prepared.bytes).map_err(|_| "export_failed")?;
        sink.sync_all().map_err(|_| "export_failed")?;
        Ok(json!({
            "status": "complete",
            "path": prepared.destination,
            "format": WORKSPACE_FORMAT,
            "version": WORKSPACE_VERSION,
            "database_id": self.session.database_id,
            "schema_version": fathomdb_schema::SCHEMA_VERSION,
            "bytes_written": prepared.bytes.len().to_string(),
            "saved_queries_count": prepared.saved_queries_count,
            "bookmarks_count": prepared.bookmarks_count,
            "saved_at_epoch_ms": prepared.saved_at_epoch_ms,
        }))
    }

    #[cfg(test)]
    pub(crate) fn workspace_save_direct(
        &mut self,
        destination: &str,
        saved_queries: Vec<SavedQueryV1>,
        bookmarks: Vec<BookmarkSaveInput>,
    ) -> Result<Value, &'static str> {
        use std::os::unix::fs::OpenOptionsExt;
        let prepared = self.prepare_workspace_save(destination, saved_queries, bookmarks)?;
        let sink = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&prepared.destination)
            .map_err(|_| "destination_unavailable")?;
        self.workspace_save_to_sink(prepared, sink)
    }

    pub(crate) fn prepare_workspace_load(&self, path: &str) -> Result<Value, &'static str> {
        let safe = self.check_destination_safe_for_read(path)?;
        Ok(json!({
            "status": "complete",
            "path": safe.path,
            "parent_device": safe.parent_device.to_string(),
            "parent_inode": safe.parent_inode.to_string(),
            "db_identities": safe
                .db_identities
                .into_iter()
                .map(|(d, i)| json!([d.to_string(), i.to_string()]))
                .collect::<Vec<_>>(),
        }))
    }

    pub(crate) fn workspace_validate(&mut self, raw: Value) -> Result<Value, Failure> {
        let serialized_len =
            serde_json::to_vec(&raw).map_err(|_| Failure::read("invalid_workspace"))?.len();
        if serialized_len > MAX_WORKSPACE_BYTES {
            return Err(Failure::read("budget_exhausted"));
        }
        let obj = raw.as_object().ok_or_else(|| Failure::read("invalid_workspace"))?;
        // Check format and version BEFORE schema_version so non-workspace files fail with invalid_workspace.
        if obj.get("format").and_then(Value::as_str) != Some(WORKSPACE_FORMAT) {
            return Err(Failure::read("invalid_workspace"));
        }
        if obj.get("version").and_then(Value::as_u64) != Some(WORKSPACE_VERSION as u64) {
            return Err(Failure::read("invalid_workspace"));
        }
        let observed_schema_u64 = obj
            .get("schema_version")
            .and_then(Value::as_u64)
            .ok_or_else(|| Failure::read("invalid_workspace"))?;
        let observed_schema =
            u32::try_from(observed_schema_u64).map_err(|_| Failure::read("invalid_workspace"))?;
        if observed_schema != fathomdb_schema::SCHEMA_VERSION {
            return Err(Failure::schema(observed_schema));
        }

        let workspace: WorkspaceFileV1 =
            serde_json::from_value(raw).map_err(|_| Failure::read("invalid_workspace"))?;
        if workspace.database_id.is_empty() || workspace.database_id.len() > 256 {
            return Err(Failure::read("invalid_workspace"));
        }
        if workspace.database_id != self.session.database_id {
            return Err(Failure::read("database_mismatch"));
        }
        if workspace.saved_at_epoch_ms.is_empty()
            || workspace.saved_at_epoch_ms.len() > 32
            || !workspace.saved_at_epoch_ms.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Failure::read("invalid_workspace"));
        }
        validate_saved_queries(&workspace.saved_queries).map_err(Failure::read)?;
        validate_bookmarks_schema(&workspace.bookmarks).map_err(Failure::read)?;

        let deadline = std::time::Instant::now() + WORK_TIME;
        let c = self.session.connection().map_err(Failure::read)?;
        let context = self.context(&c).map_err(Failure::read)?;
        let policy = self.session.policy;

        let mut restored_bookmarks = Vec::with_capacity(workspace.bookmarks.len());
        let mut valid_count = 0usize;
        let mut changed_count = 0usize;
        let mut withheld_or_missing_count = 0usize;

        for b in workspace.bookmarks {
            if std::time::Instant::now() >= deadline {
                return Err(Failure::read("budget_exhausted"));
            }
            let write_cursor: i64 =
                b.write_cursor.parse().map_err(|_| Failure::read("invalid_workspace"))?;
            let rowids: Vec<i64> = match b.class {
                Class::Log => {
                    let entry_id: i64 = b
                        .entry_id
                        .as_deref()
                        .ok_or_else(|| Failure::read("invalid_workspace"))?
                        .parse()
                        .map_err(|_| Failure::read("invalid_workspace"))?;
                    let mut stmt = c
                        .prepare_cached(
                            "SELECT rowid FROM operational_mutations \
                             WHERE id=?1 AND scope=?2 AND write_cursor=?3 LIMIT 2",
                        )
                        .map_err(|_| Failure::read("storage"))?;
                    let rows = stmt
                        .query_map(params![entry_id, &b.scope, write_cursor], |r| {
                            r.get::<_, i64>(0)
                        })
                        .map_err(|_| Failure::read("storage"))?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(|_| Failure::read("storage"))?
                }
                Class::Node | Class::Edge | Class::Current => {
                    let mut stmt = c
                        .prepare_cached(&format!(
                            "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2 LIMIT 2",
                            b.class.table()
                        ))
                        .map_err(|_| Failure::read("storage"))?;
                    let rows = stmt
                        .query_map(params![&b.scope, write_cursor], |r| r.get::<_, i64>(0))
                        .map_err(|_| Failure::read("storage"))?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(|_| Failure::read("storage"))?
                }
            };

            let make_withheld = |b: &BookmarkV1| {
                json!({
                    "id": b.id,
                    "label": b.label,
                    "class": b.class,
                    "scope": b.scope,
                    "write_cursor": b.write_cursor,
                    "entry_id": b.entry_id,
                    "expected_revision_id": b.expected_revision_id,
                    "expected_logical_id": b.expected_logical_id,
                    "expected_state": b.expected_state,
                    "expected_superseded": b.expected_superseded,
                    "status": "withheld_or_missing",
                    "changes": [],
                    "handle": Value::Null,
                    "record": Value::Null,
                })
            };

            if rowids.len() != 1 {
                withheld_or_missing_count += 1;
                restored_bookmarks.push(make_withheld(&b));
                continue;
            }
            let rowid = rowids[0];
            let revision_rowid = if b.class.canonical() {
                let mut rev_stmt = c
                    .prepare_cached(
                        "SELECT rowid FROM _fathomdb_artifact_revisions \
                         WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3 LIMIT 2",
                    )
                    .map_err(|_| Failure::read("storage"))?;
                let rev_rowids: Vec<i64> = rev_stmt
                    .query_map(params![&b.scope, b.class.label(), write_cursor], |r| {
                        r.get::<_, i64>(0)
                    })
                    .map_err(|_| Failure::read("storage"))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| Failure::read("storage"))?;
                if rev_rowids.len() > 1 {
                    withheld_or_missing_count += 1;
                    restored_bookmarks.push(make_withheld(&b));
                    continue;
                }
                rev_rowids.first().copied()
            } else {
                None
            };
            let locator = Locator { class: b.class, rowid, cursor: write_cursor, revision_rowid };
            let (record, classification) =
                match Self::summary_fields(&c, &locator, compact_columns(b.class)) {
                    Ok(pair) => pair,
                    Err("unavailable" | "reference_expired" | "unknown_classification") => {
                        withheld_or_missing_count += 1;
                        restored_bookmarks.push(make_withheld(&b));
                        continue;
                    }
                    Err(other) => return Err(Failure::read(other)),
                };
            if !policy.permits(classification) {
                withheld_or_missing_count += 1;
                restored_bookmarks.push(make_withheld(&b));
                continue;
            }

            let mut changes: Vec<&'static str> = Vec::new();
            if b.class.canonical() {
                if let Some(ref exp_rev) = b.expected_revision_id {
                    let rev_match: bool = c
                        .query_row(
                            "SELECT COALESCE(\
                                (SELECT COALESCE(octet_length(revision_id) = octet_length(?4) AND revision_id = ?4, 0) \
                                 FROM _fathomdb_artifact_revisions \
                                 WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3), \
                                0\
                            )",
                            params![&b.scope, b.class.label(), write_cursor, exp_rev],
                            |r| r.get(0),
                        )
                        .map_err(|_| Failure::read("storage"))?;
                    if !rev_match {
                        changes.push("revision_id_changed");
                    }
                }
                if let Some(ref exp_lid) = b.expected_logical_id {
                    let lid_match: bool = c
                        .query_row(
                            &format!(
                                "SELECT COALESCE(octet_length(logical_id) = octet_length(?2) AND logical_id = ?2, 0) \
                                 FROM {} WHERE rowid=?1",
                                b.class.table()
                            ),
                            params![rowid, exp_lid],
                            |r| r.get(0),
                        )
                        .map_err(|_| Failure::read("storage"))?;
                    if !lid_match {
                        changes.push("logical_id_changed");
                    }
                }
                if b.class == Class::Node {
                    if let Some(ref exp_state) = b.expected_state {
                        let st_match: bool = c
                            .query_row(
                                "SELECT COALESCE(octet_length(state) = octet_length(?2) AND state = ?2, 0) \
                                 FROM canonical_nodes WHERE rowid=?1",
                                params![rowid, exp_state],
                                |r| r.get(0),
                            )
                            .map_err(|_| Failure::read("storage"))?;
                        if !st_match {
                            changes.push("state_changed");
                        }
                    }
                }
                if let Some(exp_sup) = b.expected_superseded {
                    let actual_sup: bool = c
                        .query_row(
                            &format!(
                                "SELECT superseded_at IS NOT NULL FROM {} WHERE rowid=?1",
                                b.class.table()
                            ),
                            params![rowid],
                            |r| r.get(0),
                        )
                        .map_err(|_| Failure::read("storage"))?;
                    if actual_sup != exp_sup {
                        changes.push("superseded_changed");
                    }
                }
            }

            let status = if changes.is_empty() {
                valid_count += 1;
                "valid"
            } else {
                changed_count += 1;
                "changed"
            };
            let handle = self.mint(locator);
            restored_bookmarks.push(json!({
                "id": b.id,
                "label": b.label,
                "class": b.class,
                "scope": b.scope,
                "write_cursor": b.write_cursor,
                "entry_id": b.entry_id,
                "expected_revision_id": b.expected_revision_id,
                "expected_logical_id": b.expected_logical_id,
                "expected_state": b.expected_state,
                "expected_superseded": b.expected_superseded,
                "status": status,
                "changes": changes,
                "handle": handle,
                "record": record,
            }));
        }

        let response = json!({
            "status": "complete",
            "format": workspace.format,
            "version": workspace.version,
            "database_id": workspace.database_id,
            "schema_version": workspace.schema_version,
            "saved_at_epoch_ms": workspace.saved_at_epoch_ms,
            "saved_policy": workspace.saved_policy,
            "active_policy": policy,
            "policy_differs": workspace.saved_policy != policy,
            "saved_queries": workspace.saved_queries,
            "bookmarks": restored_bookmarks,
            "summary": {
                "saved_queries": workspace.saved_queries.len(),
                "bookmarks_total": valid_count + changed_count + withheld_or_missing_count,
                "valid": valid_count,
                "changed": changed_count,
                "withheld_or_missing": withheld_or_missing_count,
            },
            "context": Self::finished(context),
            "scope": {
                "policy": policy,
                "active_policy_governs": true,
                "response_byte_cap": RESPONSE,
            },
        });
        if serde_json::to_vec(&response).map_err(|_| Failure::read("storage"))?.len() > RESPONSE {
            return Err(Failure::read("budget_exhausted"));
        }
        Ok(response)
    }
}
