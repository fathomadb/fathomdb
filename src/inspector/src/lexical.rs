use super::*;

impl Reader {
    pub(crate) fn indexed(
        &mut self,
        handle: &str,
        key: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<Value, &'static str> {
        if limit == 0 || limit > 65536 || (key.is_none() && (offset != 0 || limit > 4096)) {
            return Err("invalid_range");
        }
        let locator = self
            .attributes
            .get(handle)
            .map(|a| a.origin.clone())
            .or_else(|| self.handles.get(handle).cloned())
            .ok_or("reference_expired")?;
        if !locator.class.canonical() {
            return Err("unsupported_constraint");
        }
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (record, classification) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        let origin_handle = if self.attributes.contains_key(handle) {
            self.mint(locator.clone())
        } else {
            handle.to_string()
        };
        let origin =
            json!({"handle":origin_handle,"record":record,"scope":"later_exact_stored_cursor"});
        let mut definitions = vec![];
        let table =
            if locator.class == Class::Node { "search_index" } else { "search_index_edges" };
        let mut rows = c
            .prepare(&format!(
                "SELECT rowid FROM {table} WHERE write_cursor=?1 ORDER BY rowid LIMIT 201"
            ))
            .map_err(|_| "storage")?;
        for row in
            rows.query_map([locator.cursor], |r| r.get::<_, i64>(0)).map_err(|_| "storage")?
        {
            definitions.push((
                "body".to_string(),
                table,
                "body",
                "c0",
                row.map_err(|_| "storage")?,
                None,
            ));
        }
        if locator.class == Class::Node {
            let mut rows = c.prepare("SELECT rowid FROM search_index_v2 WHERE write_cursor=?1 ORDER BY rowid LIMIT 201").map_err(|_|"storage")?;
            for row in
                rows.query_map([locator.cursor], |r| r.get::<_, i64>(0)).map_err(|_| "storage")?
            {
                let rowid = row.map_err(|_| "storage")?;
                for (name, column) in [("kind", "c0"), ("body", "c1"), ("status", "c2")] {
                    definitions.push((
                        format!("bm25f:{name}"),
                        "search_index_v2",
                        name,
                        column,
                        rowid,
                        None,
                    ));
                }
            }
            let mut rows=c.prepare("SELECT rowid,CASE WHEN octet_length(attr_name)<=4096 THEN attr_name END FROM property_search_index WHERE write_cursor=?1 ORDER BY rowid LIMIT 201").map_err(|_|"storage")?;
            for row in rows
                .query_map([locator.cursor], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .map_err(|_| "storage")?
            {
                let (rowid, name) = row.map_err(|_| "storage")?;
                let name = name.ok_or("budget_exhausted")?;
                let configured:Option<String>=c.query_row("SELECT CASE WHEN octet_length(fts_tokenizer)<=4096 THEN fts_tokenizer END FROM _fathomdb_projection_registry WHERE name=?1 AND entity_class='node'",[&name],|r|r.get(0)).optional().map_err(|_|"storage")?.flatten();
                definitions.push((
                    format!("property:{name}"),
                    "property_search_index",
                    "attr_value",
                    "c0",
                    rowid,
                    configured,
                ));
            }
        }
        let total = definitions.len();
        let mut items = vec![];
        let mut bytes = 16384;
        let mut partial = false;
        for (name, table, field, column, rowid, configured) in definitions {
            if key.is_some_and(|key| key != name) {
                continue;
            }
            if items.len() == 200 {
                partial = true;
                break;
            }
            let ddl: Option<String> = c
                .query_row(
                    "SELECT substr(sql,1,8192) FROM sqlite_schema WHERE name=?1",
                    [table],
                    |r| r.get(0),
                )
                .map_err(|_| "storage")?;
            let shadow = format!("{table}_content");
            let value = crate::window::Column::open(&c, &shadow, column, rowid)?;
            let length = value.len();
            let window = value.read(offset, limit)?;
            let (text, n) = utf8_prefix(window.as_deref().unwrap_or_default(), limit)?;
            if n == 0 && length.is_some_and(|n| offset < n) {
                return Err("invalid_utf8_boundary");
            }
            let next = if offset + n < length.unwrap_or(0) {
                Some((offset + n).to_string())
            } else {
                None
            };
            let item = json!({"key":name,"index":table,"field":field,"text":text,"offset":offset.to_string(),"total_bytes":length.map(|n|n.to_string()),"continuation":next,"complete":offset==0&&next.is_none(),"state":if length.is_none(){"null"}else if length==Some(0){"empty"}else{"value"},"configured_tokenizer":configured,"effective_ddl":ddl,"effective_tokenizer":if ddl.as_deref().is_some_and(|v|v.contains("porter unicode61 remove_diacritics 2")){"porter unicode61 remove_diacritics 2"}else{"unknown; inspect actual DDL"},"tokenizer_source":"actual_selected_fts_ddl","origin":origin,"evidence":"stored_index_read; not query match evidence"});
            let size = serde_json::to_vec(&item).map_err(|_| "storage")?.len() + 1;
            if bytes + size > RESPONSE {
                partial = true;
                break;
            }
            bytes += size;
            items.push(item);
        }
        if key.is_some() && items.is_empty() {
            return Err("unavailable");
        }
        Self::lexical_bounded(
            json!({"status":if partial{"partial"}else{"complete"},"items":items,"context":Self::finished(context),"scope":{"representation_count_observed":total,"materialization":if total==0{"not_observed"}else{"present"},"retrieval_eligibility":"not_evaluated","origin":origin,"policy":self.session.policy,"limit":limit,"response_byte_cap":RESPONSE,"item_cap":200,"reason":if partial{Some("shared_item_or_byte_cap")}else{None}}}),
        )
    }
}

use fathomdb_engine::{
    CollapseOptions, EngineError, ReadView, SearchFilter, SnippetOptions, SoftFallbackBranch,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Route {
    Body,
    Property,
    Bm25f,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LexicalFilter {
    pub(crate) kind: Option<String>,
    pub(crate) source_type: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) created_after: Option<String>,
    #[serde(default)]
    pub(crate) attributes: Vec<(String, String)>,
    #[serde(default)]
    pub(crate) property_predicates: Vec<super::predicates::PredicateWire>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LexicalView {
    #[serde(default)]
    pub(crate) include_superseded: bool,
    #[serde(default)]
    pub(crate) include_inactive: bool,
    #[serde(default)]
    pub(crate) include_out_of_window: bool,
    pub(crate) valid_as_of: Option<String>,
}
fn default_collapse_max_per_group() -> u32 {
    1
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CollapseWire {
    pub(crate) collapse_by: String,
    #[serde(default = "default_collapse_max_per_group")]
    pub(crate) max_per_group: u32,
}
impl CollapseWire {
    pub(crate) fn parse(&self) -> Result<CollapseOptions, &'static str> {
        CollapseOptions::new(&self.collapse_by)
            .and_then(|opts| opts.with_max_per_group(self.max_per_group))
            .map_err(engine_error)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Query {
    pub(crate) route: Route,
    pub(crate) query: String,
    pub(crate) property: Option<String>,
    #[serde(default)]
    pub(crate) filter: LexicalFilter,
    #[serde(default)]
    pub(crate) view: LexicalView,
    #[serde(default)]
    pub(crate) scope: Option<String>,
    pub(crate) limit: usize,
}
#[allow(dead_code)]
pub(crate) fn engine_error(error: EngineError) -> &'static str {
    match error {
        EngineError::InvalidFilter { .. } => "unsupported_constraint",
        EngineError::InvalidArgument { .. } | EngineError::WriteValidation { .. } => {
            "invalid_range"
        }
        _ => "storage",
    }
}
pub(crate) fn engine_failure(error: EngineError) -> crate::failure::Failure {
    match error {
        EngineError::InvalidFilter { .. } => {
            crate::failure::Failure::read("unsupported_constraint")
        }
        EngineError::WriteValidation { field, reason } => {
            crate::failure::Failure::write_validation(field, reason)
        }
        EngineError::InvalidArgument { .. } => crate::failure::Failure::read("invalid_range"),
        _ => crate::failure::Failure::read("storage"),
    }
}
// Matches `CONTEXT_MAX_ATTRIBUTES` in `fathomdb-engine/src/frozen_read.rs` under Path A.
const MAX_FILTER_ATTRIBUTES: usize = 64;

pub(crate) fn validate_filter_and_view(
    raw_filter: &LexicalFilter,
    raw_view: &LexicalView,
) -> Result<(Option<SearchFilter>, ReadView), &'static str> {
    let bounded = |v: &str| !v.is_empty() && v.len() <= 4096;
    if raw_filter.attributes.len() > MAX_FILTER_ATTRIBUTES
        || [
            raw_filter.kind.as_deref(),
            raw_filter.source_type.as_deref(),
            raw_filter.status.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|v| !bounded(v))
        || raw_filter.attributes.iter().any(|(a, b)| !bounded(a) || !bounded(b))
    {
        return Err("invalid_range");
    }
    let integer = |v: &Option<String>| {
        v.as_ref().map(|v| v.parse::<i64>().map_err(|_| "invalid_range")).transpose()
    };
    let property_predicates = super::predicates::parse_predicates(&raw_filter.property_predicates)?;
    let mut filter = SearchFilter::default();
    filter.kind = raw_filter.kind.clone();
    filter.source_type = raw_filter.source_type.clone();
    filter.status = raw_filter.status.clone();
    filter.created_after = integer(&raw_filter.created_after)?;
    filter.attributes = raw_filter.attributes.clone();
    filter.property_predicates = property_predicates;
    let unfiltered = filter.kind.is_none()
        && filter.source_type.is_none()
        && filter.status.is_none()
        && filter.created_after.is_none()
        && filter.attributes.is_empty()
        && filter.property_predicates.is_empty();
    let view = ReadView {
        include_superseded: raw_view.include_superseded,
        include_inactive: raw_view.include_inactive,
        include_out_of_window: raw_view.include_out_of_window,
        valid_as_of: integer(&raw_view.valid_as_of)?,
    };
    Ok((if unfiltered { None } else { Some(filter) }, view))
}

impl Query {
    pub(crate) fn inputs(&self) -> Result<(Option<SearchFilter>, ReadView), &'static str> {
        let bounded = |v: &str| !v.is_empty() && v.len() <= 4096;
        if !bounded(&self.query)
            || self.query.trim().is_empty()
            || !(1..=100).contains(&self.limit)
            || self.property.as_deref().is_some_and(|v| !bounded(v))
        {
            return Err("invalid_range");
        }
        if (self.route == Route::Property) != self.property.is_some() {
            return Err("unsupported_constraint");
        }
        validate_filter_and_view(&self.filter, &self.view)
    }
}
impl Reader {
    pub(super) fn lexical_origins(
        &mut self,
        c: &crate::session::ReadConnection,
        class: Class,
        cursor: i64,
        scope: Option<&str>,
        remaining: &mut usize,
    ) -> Result<Vec<Value>, &'static str> {
        let mut statement = c
            .prepare(&format!(
                "SELECT rowid,scope FROM {} WHERE write_cursor=?1 AND (?2 IS NULL OR scope=?2) LIMIT 3",
                class.table()
            ))
            .map_err(|_| "storage")?;
        let mut origins = vec![];
        for row in statement
            .query_map(params![cursor, scope], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|_| "storage")?
        {
            let (rowid, row_scope) = row.map_err(|_| "storage")?;
            let revision_rowid = c
                .query_row(
                    "SELECT rowid FROM _fathomdb_artifact_revisions WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                    params![row_scope, class.label(), cursor],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "storage")?;
            let locator = Locator { class, rowid, cursor, revision_rowid };
            let (record, policy) = Self::summary_fields_budget(
                c,
                &locator,
                class.fields(),
                Some(self.session.policy),
                remaining,
            )?;
            if !self.session.policy.permits(policy) {
                return Err("refused");
            }
            let handle = self.mint(locator);
            origins.push(json!({"handle":handle,"record":record}));
        }
        Ok(origins)
    }
    #[allow(dead_code)]
    pub(crate) fn lexical(&mut self, query: Query) -> Result<Value, &'static str> {
        self.lexical_result(query).map_err(|f| f.error)
    }
    #[allow(dead_code)]
    pub(crate) fn lexical_result(
        &mut self,
        query: Query,
    ) -> Result<Value, crate::failure::Failure> {
        self.lexical_result_with_collapse(query, None)
    }
    pub(crate) fn lexical_result_with_collapse(
        &mut self,
        mut query: Query,
        collapse: Option<CollapseWire>,
    ) -> Result<Value, crate::failure::Failure> {
        let (filter, view) = query.inputs().map_err(crate::failure::Failure::read)?;
        if let Some(ref f) = filter {
            query.filter.property_predicates = super::predicates::to_wire(&f.property_predicates);
        }
        if query.route == Route::Bm25f {
            if collapse.is_some() {
                return Err(crate::failure::Failure::read("unsupported_constraint"));
            }
            return self.lexical_bm25f(&query, filter, view);
        }
        let parsed_collapse = collapse
            .as_ref()
            .map(CollapseWire::parse)
            .transpose()
            .map_err(crate::failure::Failure::read)?;
        if parsed_collapse.is_some() && (view.include_superseded || view.include_inactive) {
            return Err(crate::failure::Failure::read("invalid_range"));
        }
        let target_scope = query.scope.as_deref().unwrap_or("");
        let admission = self.lexical_admission(&query).map_err(crate::failure::Failure::read)?;
        self.switch_engine_scope(target_scope)?;
        let started = crate::session::epoch_ms();
        let mut options = SnippetOptions::default();
        options.max_bytes = 512;
        options.highlights = true;
        let result = match query.route {
            Route::Body => self
                .session
                .engine()
                .map_err(crate::failure::Failure::read)?
                .search_text_only_filtered_with_snippets(
                    &query.query,
                    filter,
                    &view,
                    query.limit,
                    Some(&options),
                    parsed_collapse.as_ref(),
                ),
            Route::Property => {
                self.session
                    .engine()
                    .map_err(crate::failure::Failure::read)?
                    .search_projected_text_with_limit(
                        &query.query,
                        query.property.as_deref().ok_or_else(|| {
                            crate::failure::Failure::read("unsupported_constraint")
                        })?,
                        filter,
                        &view,
                        query.limit,
                        parsed_collapse.as_ref(),
                    )
            }
            Route::Bm25f => unreachable!(),
        }
        .map_err(engine_failure)?;
        let ended = crate::session::epoch_ms();
        let native_count = result.results.len();
        let c = self.session.connection().map_err(crate::failure::Failure::read)?;
        let context = self.context(&c).map_err(crate::failure::Failure::read)?;
        let metadata = Self::lexical_metadata(&c, &query).map_err(crate::failure::Failure::read)?;
        let query_context = json!({"route":query.route,"engine_scope":self.session.engine_scope,"read_started_epoch_ms":started.to_string(),"read_ended_epoch_ms":ended.to_string(),"projection_cursor":result.projection_cursor.to_string(),"grouping":result.grouping,"snapshot":"engine_query_reader_only; no authenticated snapshot token","later_checks":"context is a separate policy/origin read"});
        let mut items = vec![];
        let mut withheld = 0;
        let mut partial = false;
        let mut bytes = 16384;
        let mut remaining = 100000;
        for (rank, hit) in result.results.into_iter().enumerate() {
            let (class, branch) = match hit.branch {
                SoftFallbackBranch::Text => (Class::Node, "text"),
                SoftFallbackBranch::TextEdge => (Class::Edge, "text_edge"),
                _ => return Err(crate::failure::Failure::read("unsupported_value_encoding")),
            };
            let cursor = i64::try_from(hit.write_cursor)
                .map_err(|_| crate::failure::Failure::read("unsupported_value_encoding"))?;
            let origins =
                match self.lexical_origins(&c, class, cursor, Some(target_scope), &mut remaining) {
                    Ok(origins) => origins,
                    Err("refused" | "unavailable" | "reference_expired") => {
                        withheld += 1;
                        continue;
                    }
                    Err(error) => return Err(crate::failure::Failure::read(error)),
                };
            if origins.is_empty() {
                withheld += 1;
                continue;
            }
            if !hit.score.is_finite() {
                return Err(crate::failure::Failure::read("unsupported_value_encoding"));
            }
            let (text, n) =
                utf8_prefix(hit.body.as_bytes(), 4096).map_err(crate::failure::Failure::read)?;
            let snippet=result.snippets.as_ref().and_then(|v|v.get(rank)).map(|v|json!({"state":"available","text":v.text,"anchor":v.anchor.as_str(),"windows":v.windows,"spans":v.spans,"highlights":v.highlights,"cut":v.cut,"scope":"engine_query_reader","byte_ranges":"half_open_utf8","point_query_budget":20})).unwrap_or_else(||json!({"state":"unavailable","reason":"native_route_has_no_snippet_output"}));
            let identity_complete = hit.id.value.len() <= 4096;
            let item = json!({"rank":(rank+1).to_string(),"score":hit.score.to_string(),"class":class,"native_id":{"space":hit.id.space.as_str(),"value":if identity_complete{Some(hit.id.value)}else{None},"complete":identity_complete},"write_cursor":hit.write_cursor.to_string(),"representative_branch":branch,"kind":if hit.kind.len()<=4096{Some(hit.kind)}else{None},"source_id":hit.source_id.filter(|v|v.len()<=4096),"payload":{"text":text,"total_bytes":hit.body.len().to_string(),"complete":n==hit.body.len(),"scope":"engine_query_reader"},"snippet":snippet,"origin":{"state":if origins.len()==1{"exact"}else{"choices"},"targets":origins,"scope":"later_policy_and_exact_cursor_read","all_equal_body_contributors":"record_keyed_not_merged"}});
            let size = serde_json::to_vec(&item)
                .map_err(|_| crate::failure::Failure::read("storage"))?
                .len()
                + 1;
            if bytes + size > RESPONSE {
                partial = true;
                break;
            }
            bytes += size;
            items.push(item);
        }
        let mut request_echo =
            serde_json::to_value(&query).map_err(|_| crate::failure::Failure::read("storage"))?;
        request_echo["collapse"] = json!(collapse);
        Self::lexical_bounded(
            json!({"status":if partial{"partial"}else{"complete"},"items":items,"request":request_echo,"admission":admission,"metadata":metadata,"query_context":query_context,"context":Self::finished(context),"scope":{"score_family":if query.route==Route::Body{"rrf"}else{"negated_sqlite_bm25"},"score_direction":"higher_better","native_returned":native_count,"returned":items.len(),"withheld":withheld,"rank_gaps":"original_native_ranks_preserved","absence":"not_proven_by_bounded_or_policy_filtered_results","limit":query.limit,"native_limit":query.limit,"policy":self.session.policy,"response_byte_cap":RESPONSE,"partial":partial}}),
        )
        .map_err(crate::failure::Failure::read)
    }
}

impl Reader {
    fn lexical_bm25f(
        &mut self,
        query: &Query,
        filter: Option<SearchFilter>,
        view: ReadView,
    ) -> Result<Value, crate::failure::Failure> {
        if filter.is_some() || view != ReadView::default() {
            return Err(crate::failure::Failure::read("unsupported_constraint"));
        }
        let target_scope = query.scope.as_deref().unwrap_or("");
        let admission = self.lexical_admission(query).map_err(crate::failure::Failure::read)?;
        self.switch_engine_scope(target_scope)?;
        let started = crate::session::epoch_ms();
        let ranked = self
            .session
            .engine()
            .map_err(crate::failure::Failure::read)?
            .bm25f_search(&query.query, &fathomdb_engine::Bm25fQueryPlan::default())
            .map_err(engine_failure)?;
        let ended = crate::session::epoch_ms();
        let native_count = ranked.len();
        let c = self.session.connection().map_err(crate::failure::Failure::read)?;
        let context = self.context(&c).map_err(crate::failure::Failure::read)?;
        let metadata = Self::lexical_metadata(&c, query).map_err(crate::failure::Failure::read)?;
        let mut items = vec![];
        let mut bytes = 16384;
        let mut withheld = 0;
        let mut partial = false;
        let mut remaining = 100000;
        for (rank, (cursor, score)) in ranked.into_iter().take(query.limit).enumerate() {
            if !score.is_finite() {
                return Err(crate::failure::Failure::read("unsupported_value_encoding"));
            }
            let cursor = i64::try_from(cursor)
                .map_err(|_| crate::failure::Failure::read("unsupported_value_encoding"))?;
            let origins = match self.lexical_origins(
                &c,
                Class::Node,
                cursor,
                Some(target_scope),
                &mut remaining,
            ) {
                Ok(origins) => origins,
                Err("refused" | "unavailable" | "reference_expired") => {
                    withheld += 1;
                    continue;
                }
                Err(error) => return Err(crate::failure::Failure::read(error)),
            };
            if origins.is_empty() {
                withheld += 1;
                continue;
            }
            let rowid: i64 = c
                .query_row(
                    "SELECT rowid FROM canonical_nodes WHERE scope=?1 AND write_cursor=?2",
                    params![target_scope, cursor],
                    |r| r.get(0),
                )
                .map_err(|_| crate::failure::Failure::read("unavailable"))?;
            let value = crate::window::Column::open(&c, "canonical_nodes", "body", rowid)
                .map_err(crate::failure::Failure::read)?;
            let body = value.read(0, 4096).map_err(crate::failure::Failure::read)?;
            let (text, n) = utf8_prefix(body.as_deref().unwrap_or_default(), 4096)
                .map_err(crate::failure::Failure::read)?;
            let item = json!({"rank":(rank+1).to_string(),"score":score.to_string(),"class":"node","write_cursor":cursor.to_string(),"native_id":null,"representative_branch":"native_bm25f_substrate","payload":{"text":text,"total_bytes":value.len().map(|n|n.to_string()),"complete":Some(n)==value.len(),"scope":"later_exact_cursor_hydration"},"snippet":{"state":"unavailable","reason":"native_route_has_no_snippet_output"},"origin":{"state":if origins.len()==1{"exact"}else{"choices"},"targets":origins,"scope":"later_policy_and_exact_cursor_read","all_equal_body_contributors":"not_inferred"}});
            let size = serde_json::to_vec(&item)
                .map_err(|_| crate::failure::Failure::read("storage"))?
                .len()
                + 1;
            if bytes + size > RESPONSE {
                partial = true;
                break;
            }
            bytes += size;
            items.push(item);
        }
        let mut request_echo =
            serde_json::to_value(query).map_err(|_| crate::failure::Failure::read("storage"))?;
        request_echo["collapse"] = Value::Null;
        Self::lexical_bounded(
            json!({"status":if partial{"partial"}else{"complete"},"items":items,"request":request_echo,"admission":admission,"metadata":metadata,"query_context":{"route":"bm25f","engine_scope":self.session.engine_scope,"read_started_epoch_ms":started.to_string(),"read_ended_epoch_ms":ended.to_string(),"snapshot":"native_bm25f_no_snapshot_carrier","original_payload":"not_supplied","projection_cursor":null,"grouping":null},"context":Self::finished(context),"scope":{"score_family":"native_bm25f","score_direction":"higher_better","native_returned":native_count,"returned":items.len(),"withheld":withheld,"rank_gaps":"original_native_ranks_preserved","limit":query.limit,"native_limit":null,"output_limit":"inspector_truncation_after_native_ranking","own_node_validity":"not_filtered_by_native_bm25f","eligibility":"native_active_current_and_dependency_source_eligibility","query_interpretation":"native_tokenizer_OR_terms","weights":{"kind":1,"body":1,"status":1},"b":"0.75","k1":"1.2","policy":self.session.policy,"response_byte_cap":RESPONSE,"partial":partial,"absence":"not_proven_by_bounded_or_policy_filtered_results"}}),
        )
        .map_err(crate::failure::Failure::read)
    }
}

impl Reader {
    pub(super) fn lexical_admission(&mut self, query: &Query) -> Result<Value, &'static str> {
        use crate::admission::{decode_sql_aggregate_u64, map_admission_query_err};
        const ROW_CAP: u64 = 100_000;
        const BYTE_CAP: u64 = 64 * 1024 * 1024;
        const VALUE_CAP: u64 = 16 * 1024 * 1024;
        const OVERSIZED_ROW_THRESHOLD: u64 = 65_536;
        // Matches `SEARCH_RERANK_LIMIT = 10` in the Engine's text-only RRF route.
        const SEARCH_RERANK_LIMIT: usize = 10;

        let c = self.session.admission_connection()?;
        let context = self.context(&c)?;

        let query_three = |sql: &str| -> Result<(u64, u64, u64), &'static str> {
            c.query_row(sql, [], |row| {
                Ok((|| -> Result<_, &'static str> {
                    Ok((
                        decode_sql_aggregate_u64(row, 0)?,
                        decode_sql_aggregate_u64(row, 1)?,
                        decode_sql_aggregate_u64(row, 2)?,
                    ))
                })())
            })
            .map_err(map_admission_query_err)?
        };
        let query_five = |sql: &str| -> Result<(u64, u64, u64, u64, u64), &'static str> {
            c.query_row(sql, [], |row| {
                Ok((|| -> Result<_, &'static str> {
                    Ok((
                        decode_sql_aggregate_u64(row, 0)?,
                        decode_sql_aggregate_u64(row, 1)?,
                        decode_sql_aggregate_u64(row, 2)?,
                        decode_sql_aggregate_u64(row, 3)?,
                        decode_sql_aggregate_u64(row, 4)?,
                    ))
                })())
            })
            .map_err(map_admission_query_err)?
        };
        let fts_three_col_five_sql = |table: &str| {
            format!(
                "SELECT COUNT(*), \
                        COALESCE(SUM(row_bytes), 0), \
                        COALESCE(MAX(row_bytes), 0), \
                        COALESCE(SUM(CASE WHEN row_bytes > {OVERSIZED_ROW_THRESHOLD} THEN row_bytes ELSE 0 END), 0), \
                        COALESCE(MAX(max_col), 0) \
                 FROM ( \
                     SELECT (v0 + v1 + v2 + 512) AS row_bytes, \
                            MAX(v0, v1, v2) AS max_col \
                     FROM ( \
                         SELECT COALESCE(octet_length(c0),0) AS v0, \
                                COALESCE(octet_length(c1),0) AS v1, \
                                COALESCE(octet_length(c2),0) AS v2 \
                         FROM {table} \
                     ) \
                 )"
            )
        };

        // 1. canonical_nodes (single pass)
        let (node_rows, node_bytes, node_max_row, node_oversized, node_max_val) = query_five(
            &format!(
                "SELECT COUNT(*), \
                        COALESCE(SUM(row_bytes), 0), \
                        COALESCE(MAX(row_bytes), 0), \
                        COALESCE(SUM(CASE WHEN row_bytes > {OVERSIZED_ROW_THRESHOLD} THEN row_bytes ELSE 0 END), 0), \
                        COALESCE(MAX(max_col), 0) \
                 FROM ( \
                     SELECT (b + p + k + l + s + 512) AS row_bytes, \
                            MAX(b, p, k, l, s) AS max_col \
                     FROM ( \
                         SELECT COALESCE(octet_length(body),0) AS b, \
                                COALESCE(octet_length(properties),0) AS p, \
                                COALESCE(octet_length(kind),0) AS k, \
                                COALESCE(octet_length(logical_id),0) AS l, \
                                COALESCE(octet_length(source_id),0) AS s \
                         FROM canonical_nodes \
                     ) \
                 )"
            ),
        )?;

        // 2. canonical_edges (single pass — folds body IS NOT NULL full-row edge-FTS mass and
        //    checks every column of all edges including bodyless properties against VALUE_CAP)
        let (edge_rows, edge_fts_canonical_bytes, edge_max_val) = query_three(
            "SELECT COUNT(*), \
                    COALESCE(SUM(CASE WHEN has_body THEN (b + p + k + l + s + 512) ELSE 0 END), 0), \
                    COALESCE(MAX(MAX(b, p, k, l, s)), 0) \
             FROM ( \
                 SELECT (body IS NOT NULL) AS has_body, \
                        COALESCE(octet_length(body),0) AS b, \
                        COALESCE(octet_length(properties),0) AS p, \
                        COALESCE(octet_length(kind),0) AS k, \
                        COALESCE(octet_length(logical_id),0) AS l, \
                        COALESCE(octet_length(source_id),0) AS s \
                 FROM canonical_edges \
             )",
        )?;

        // 3. search_index_content (c0, c1, c2)
        let (fts_rows, fts_bytes, fts_max_row, fts_oversized, fts_max_val) =
            query_five(&fts_three_col_five_sql("search_index_content"))?;

        // 4. search_index_edges_content (c0, c1, c2)
        let (edge_fts_rows, edge_fts_shadow_bytes, edge_fts_max_val) = query_three(
            "SELECT COUNT(*), \
                    COALESCE(SUM(v0 + v1 + v2 + 512), 0), \
                    COALESCE(MAX(MAX(v0, v1, v2)), 0) \
             FROM ( \
                 SELECT COALESCE(octet_length(c0),0) AS v0, \
                        COALESCE(octet_length(c1),0) AS v1, \
                        COALESCE(octet_length(c2),0) AS v2 \
                 FROM search_index_edges_content \
             )",
        )?;

        // 5. search_index_v2_content (c0, c1, c2, c3)
        let (v2_rows, v2_bytes, v2_max_val) = query_three(
            "SELECT COUNT(*), \
                    COALESCE(SUM(v0 + v1 + v2 + v3 + 512), 0), \
                    COALESCE(MAX(MAX(v0, v1, v2, v3)), 0) \
             FROM ( \
                 SELECT COALESCE(octet_length(c0),0) AS v0, \
                        COALESCE(octet_length(c1),0) AS v1, \
                        COALESCE(octet_length(c2),0) AS v2, \
                        COALESCE(octet_length(c3),0) AS v3 \
                 FROM search_index_v2_content \
             )",
        )?;

        // 6. property_search_index_content (c0, c1, c2)
        let (prop_fts_rows, prop_fts_bytes, prop_fts_max_row, prop_fts_oversized, prop_fts_max_val) =
            query_five(&fts_three_col_five_sql("property_search_index_content"))?;

        // Per-value cap across all 6 tables (including bodyless edge properties and FTS UNINDEXED cols).
        let max_val = node_max_val
            .max(edge_max_val)
            .max(fts_max_val)
            .max(edge_fts_max_val)
            .max(v2_max_val)
            .max(prop_fts_max_val);
        if max_val > VALUE_CAP {
            return Err("budget_exhausted");
        }

        let (charged_rows, charged_bytes) = if query.route == Route::Bm25f {
            if v2_bytes > BYTE_CAP {
                return Err("budget_exhausted");
            }
            (v2_rows, v2_bytes)
        } else if query.route == Route::Property
            && (query.view.include_inactive || query.view.include_superseded)
        {
            let (alias_count, alias_name_bytes) = c
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(COALESCE(octet_length(name), 0)), 0) \
                     FROM _fathomdb_projection_registry WHERE fts_tokenizer IS NOT NULL",
                    [],
                    |row| {
                        Ok((|| -> Result<_, &'static str> {
                            Ok((
                                decode_sql_aggregate_u64(row, 0)?,
                                decode_sql_aggregate_u64(row, 1)?,
                            ))
                        })())
                    },
                )
                .map_err(map_admission_query_err)??;
            if alias_count >= ROW_CAP {
                return Err("budget_exhausted");
            }
            let multiplier = alias_count.checked_add(1).ok_or("budget_exhausted")?;
            let relaxed_rows = prop_fts_rows
                .checked_add(node_rows.checked_mul(multiplier).ok_or("budget_exhausted")?)
                .ok_or("budget_exhausted")?;
            let relaxed_bytes = prop_fts_bytes
                .checked_add(node_bytes.checked_mul(multiplier).ok_or("budget_exhausted")?)
                .and_then(|b| {
                    node_rows.checked_mul(alias_name_bytes).and_then(|n| b.checked_add(n))
                })
                .ok_or("budget_exhausted")?;
            if relaxed_rows >= ROW_CAP || relaxed_bytes > BYTE_CAP {
                return Err("budget_exhausted");
            }
            (relaxed_rows, relaxed_bytes)
        } else {
            if edge_fts_shadow_bytes > BYTE_CAP || edge_fts_canonical_bytes > BYTE_CAP {
                return Err("budget_exhausted");
            }
            // If search_index_edges is non-empty, also bound tampered rows pointing at bodyless
            // canonical_edges carrying large properties (zero cost on bodyless-edge stores).
            let joined_edge_bytes = if edge_fts_rows > 0 {
                c.query_row(
                    "SELECT COALESCE(SUM(\
                         COALESCE(octet_length(ce.body),0) \
                         + COALESCE(octet_length(ce.properties),0) \
                         + COALESCE(octet_length(ce.kind),0) \
                         + COALESCE(octet_length(ce.logical_id),0) \
                         + COALESCE(octet_length(ce.source_id),0) \
                         + 512\
                     ), 0) \
                     FROM search_index_edges sei \
                     JOIN canonical_edges ce ON ce.write_cursor = sei.write_cursor",
                    [],
                    |row| Ok(decode_sql_aggregate_u64(row, 0)),
                )
                .map_err(map_admission_query_err)??
            } else {
                0
            };
            let edge_fts_bytes = edge_fts_canonical_bytes
                .max(joined_edge_bytes)
                .checked_add(edge_fts_shadow_bytes)
                .ok_or("budget_exhausted")?;
            if edge_fts_bytes > BYTE_CAP {
                return Err("budget_exhausted");
            }
            let non_edge_relevant_bytes = node_bytes
                .checked_add(fts_bytes)
                .and_then(|v| v.checked_add(prop_fts_bytes))
                .ok_or("budget_exhausted")?;
            let non_edge_oversized = node_oversized
                .checked_add(fts_oversized)
                .and_then(|v| v.checked_add(prop_fts_oversized))
                .ok_or("budget_exhausted")?;
            if non_edge_oversized > BYTE_CAP {
                return Err("budget_exhausted");
            }
            let non_edge_max_row = node_max_row.max(fts_max_row).max(prop_fts_max_row);
            let effective_limit = if query.route == Route::Body {
                query.limit.max(SEARCH_RERANK_LIMIT)
            } else {
                query.limit
            };
            let limit = u64::try_from(effective_limit).map_err(|_| "budget_exhausted")?;
            let non_edge_hydration = non_edge_max_row
                .checked_mul(limit)
                .ok_or("budget_exhausted")?
                .min(non_edge_relevant_bytes);
            let charged_bytes = non_edge_hydration
                .max(non_edge_oversized)
                .checked_add(edge_fts_bytes)
                .ok_or("budget_exhausted")?;
            if charged_bytes > BYTE_CAP {
                return Err("budget_exhausted");
            }
            let total_rows = node_rows
                .checked_add(edge_rows)
                .and_then(|v| v.checked_add(fts_rows))
                .and_then(|v| v.checked_add(edge_fts_rows))
                .and_then(|v| v.checked_add(v2_rows))
                .and_then(|v| v.checked_add(prop_fts_rows))
                .ok_or("budget_exhausted")?;
            (total_rows, charged_bytes)
        };

        Ok(
            json!({"context":Self::finished(context),"scope":"before_native_call; separate_read","strategy":"conservative_stored_text_and_relaxed_property_scratch","charged_rows":charged_rows,"charged_bytes":charged_bytes.to_string(),"row_cap":ROW_CAP,"byte_cap":BYTE_CAP,"per_value_byte_cap":VALUE_CAP,"whole_payload_preload":false}),
        )
    }
}

impl Reader {
    fn lexical_metadata(
        c: &crate::session::ReadConnection,
        query: &Query,
    ) -> Result<Value, &'static str> {
        let definitions = match query.route {
            Route::Body => {
                vec![("search_index", vec!["body"]), ("search_index_edges", vec!["body"])]
            }
            Route::Property => vec![("property_search_index", vec!["attr_value"])],
            Route::Bm25f => vec![("search_index_v2", vec!["kind", "body", "status"])],
        };
        let mut indexes = vec![];
        for (table, fields) in definitions {
            let ddl: Option<String> = c
                .query_row(
                    "SELECT substr(sql,1,8192) FROM sqlite_schema WHERE name=?1",
                    [table],
                    |r| r.get(0),
                )
                .map_err(|_| "storage")?;
            indexes.push(json!({"index":table,"fields":fields,"effective_ddl":ddl,"effective_tokenizer":if ddl.as_deref().is_some_and(|v|v.contains("porter unicode61 remove_diacritics 2")){"porter unicode61 remove_diacritics 2"}else{"unknown; inspect actual DDL"}}));
        }
        let declaration = if let Some(name) = query.property.as_deref() {
            c.query_row("SELECT CASE WHEN octet_length(fts_tokenizer)<=4096 THEN fts_tokenizer END,CASE WHEN octet_length(source)<=8192 THEN source END,octet_length(source) FROM _fathomdb_projection_registry WHERE name=?1 AND entity_class='node'",[name],|r|Ok(json!({"name":name,"configured_tokenizer":r.get::<_,Option<String>>(0)?,"source_path_json":r.get::<_,Option<String>>(1)?,"source_path_bytes":r.get::<_,Option<i64>>(2)?.map(|n|n.to_string())}))).optional().map_err(|_|"storage")?
        } else {
            None
        };
        Ok(
            json!({"scope":"later_index_metadata_read; not native_query_snapshot","indexes":indexes,"declaration":declaration,"query_interpretation":if query.route==Route::Bm25f{"native_tokenizer_OR_terms"}else{"native_plain_text_compiler"},"match_evidence":if query.route==Route::Body{"actual_engine_snippet_sidecar"}else{"no_native_span_output"}}),
        )
    }
}

impl Reader {
    pub(crate) fn lexical_stored_history(
        &mut self,
        table: &str,
        query: Option<&str>,
        scope: Option<&str>,
        lifecycle: Option<&str>,
        after: i64,
        limit: Option<usize>,
    ) -> Result<Value, &'static str> {
        use rusqlite::types::ValueRef;
        const MAX_EXAMINED: usize = 100_000;
        const MATCH_WINDOW_BYTES: usize = 4096;
        const PREVIEW_BYTES: usize = 512;

        let limit = limit.unwrap_or(25);
        if after < 0 || !(1..=100).contains(&limit) {
            return Err("invalid_range");
        }
        if let Some(q) = query {
            if q.len() > 4096 {
                return Err("invalid_range");
            }
        }
        if let Some(s) = scope {
            if !crate::session::valid_engine_scope(s) {
                return Err("invalid_range");
            }
        }
        let lifecycle = lifecycle.unwrap_or("all");
        if !matches!(lifecycle, "all" | "active_only" | "superseded_only" | "inactive_only") {
            return Err("invalid_range");
        }

        let (class, shadow_table, text_col, kind_col, status_col, attr_col, cursor_col) =
            match table {
                "search_index" => {
                    (Class::Node, "search_index_content", "c0", Some("c1"), None, None, "c2")
                }
                "search_index_edges" => {
                    (Class::Edge, "search_index_edges_content", "c0", Some("c1"), None, None, "c2")
                }
                "search_index_v2" => (
                    Class::Node,
                    "search_index_v2_content",
                    "c1",
                    Some("c0"),
                    Some("c2"),
                    None,
                    "c3",
                ),
                "property_search_index" => (
                    Class::Node,
                    "property_search_index_content",
                    "c0",
                    None,
                    None,
                    Some("c1"),
                    "c2",
                ),
                _ => return Err("invalid_range"),
            };

        let query_lower = query.filter(|q| !q.is_empty()).map(str::to_lowercase);
        let deadline = std::time::Instant::now() + WORK_TIME;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let policy = self.session.policy;

        let kind_expr = kind_col
            .map(|col| format!("CASE WHEN octet_length({col})<=4096 THEN CAST({col} AS TEXT) END"))
            .unwrap_or_else(|| "NULL".to_string());
        let status_expr = status_col
            .map(|col| format!("CASE WHEN octet_length({col})<=4096 THEN CAST({col} AS TEXT) END"))
            .unwrap_or_else(|| "NULL".to_string());
        let attr_expr = attr_col
            .map(|col| format!("CASE WHEN octet_length({col})<=4096 THEN CAST({col} AS TEXT) END"))
            .unwrap_or_else(|| "NULL".to_string());

        let sql = format!(
            "SELECT id, {cursor_col}, {kind_expr}, {status_expr}, {attr_expr} \
             FROM {shadow_table} WHERE id > ?1 ORDER BY id LIMIT 100001"
        );
        let map_sql_err = |err: rusqlite::Error| {
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
                "budget_exhausted"
            } else {
                "storage"
            }
        };
        let mut stmt = c.prepare(&sql).map_err(map_sql_err)?;
        let mut rows = stmt.query([after]).map_err(map_sql_err)?;

        let mut items = Vec::new();
        let mut examined = 0usize;
        let mut withheld = 0usize;
        let mut ownerless = 0usize;
        let mut bytes = 16384usize;
        let mut partial = false;
        let mut time_capped = false;
        let mut last_id = after;

        while let Some(row) = rows.next().map_err(map_sql_err)? {
            if std::time::Instant::now() >= deadline {
                partial = true;
                time_capped = true;
                break;
            }
            if examined >= MAX_EXAMINED {
                partial = true;
                break;
            }
            examined += 1;

            let id: i64 = row.get(0).map_err(map_sql_err)?;
            let write_cursor_opt: Option<i64> = match row.get_ref(1).map_err(map_sql_err)? {
                ValueRef::Integer(n) if n > 0 => Some(n),
                _ => None,
            };
            let meta_kind: Option<String> = row.get(2).map_err(map_sql_err)?;
            let meta_status: Option<String> = row.get(3).map_err(map_sql_err)?;
            let meta_attr: Option<String> = row.get(4).map_err(map_sql_err)?;

            // Resolve canonical owners (if cursor valid). `LIMIT 6` detects > 5 owner overflow fail-closed.
            let mut owners: Vec<(Locator, String, bool, Classification)> = Vec::new();
            let mut all_owners_permitted = true;
            if let Some(wc) = write_cursor_opt {
                let mut ostmt = c
                    .prepare_cached(&format!(
                        "SELECT rowid, scope, superseded_at IS NOT NULL \
                         FROM {} WHERE write_cursor=?1 LIMIT 6",
                        class.table()
                    ))
                    .map_err(map_sql_err)?;
                let mut orows = ostmt.query([wc]).map_err(map_sql_err)?;
                while let Some(orow) = orows.next().map_err(map_sql_err)? {
                    if owners.len() >= 5 {
                        all_owners_permitted = false;
                        break;
                    }
                    let rowid: i64 = orow.get(0).map_err(map_sql_err)?;
                    let owner_scope: String = orow.get(1).map_err(map_sql_err)?;
                    let is_superseded: bool = orow.get(2).map_err(map_sql_err)?;
                    let revision_rowid: Option<i64> = c
                        .prepare_cached(
                            "SELECT rowid FROM _fathomdb_artifact_revisions \
                             WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                        )
                        .map_err(map_sql_err)?
                        .query_row(params![&owner_scope, class.label(), wc], |r| r.get(0))
                        .optional()
                        .map_err(map_sql_err)?;
                    let loc = Locator { class, rowid, cursor: wc, revision_rowid };
                    let (_, cls) = Self::summary_fields(&c, &loc, &["kind", "scope"])?;
                    if !policy.permits(cls) {
                        all_owners_permitted = false;
                    }
                    owners.push((loc, owner_scope, is_superseded, cls));
                }
            }

            // Ownerless or invalid write_cursor -> fail closed as `owner_missing_redacted`.
            if write_cursor_opt.is_none() || owners.is_empty() {
                ownerless += 1;
                if !policy.show_erased {
                    withheld += 1;
                    last_id = id;
                    continue;
                }
                // Never run query matching or expose metadata on ownerless rows.
                if query_lower.is_some() || scope.is_some() || lifecycle != "all" {
                    last_id = id;
                    continue;
                }
                if items.len() == limit {
                    partial = true;
                    break;
                }
                let item = json!({
                    "shadow_id": id.to_string(),
                    "table": table,
                    "write_cursor": write_cursor_opt.map(|v| v.to_string()),
                    "lifecycle_state": "owner_missing_redacted",
                    "kind": Value::Null,
                    "status": Value::Null,
                    "attr_name": Value::Null,
                    "preview": Value::Null,
                    "preview_bytes": 0,
                    "total_text_bytes": Value::Null,
                    "preview_truncated": false,
                    "redacted_by_policy": true,
                    "origin": {"state": "missing", "targets": []},
                });
                let size = serde_json::to_vec(&item).map_err(|_| "storage")?.len() + 100;
                if bytes + size > RESPONSE - 16384 {
                    if items.is_empty() {
                        return Err("budget_exhausted");
                    }
                    partial = true;
                    break;
                }
                bytes += size;
                last_id = id;
                items.push(item);
                continue;
            }

            // Multi-owner D-01: withhold if ANY owner is unpermitted (skipping query match!).
            if !all_owners_permitted {
                withheld += 1;
                last_id = id;
                continue;
            }

            if let Some(wanted_scope) = scope {
                if !owners.iter().any(|(_, s, _, _)| s == wanted_scope) {
                    last_id = id;
                    continue;
                }
            }

            let lifecycle_state = if owners.iter().all(|(_, _, sup, _)| *sup) {
                "superseded"
            } else if owners.iter().any(|(_, _, sup, cls)| !*sup && !cls.inactive) {
                "active"
            } else {
                "inactive_other"
            };

            let lifecycle_ok = match lifecycle {
                "all" => true,
                "active_only" => lifecycle_state == "active",
                "superseded_only" => lifecycle_state == "superseded",
                "inactive_only" => lifecycle_state != "active",
                _ => false,
            };
            if !lifecycle_ok {
                last_id = id;
                continue;
            }

            // Bounded `crate::window::Column` read (`<= 4096 B` match window, `<= 512 B` preview).
            let col = crate::window::Column::open(&c, shadow_table, text_col, id)?;
            let total_text_bytes = col.len();
            let window_raw = col.read(0, MATCH_WINDOW_BYTES)?;
            let (window_text, _window_n) =
                utf8_prefix(window_raw.as_deref().unwrap_or_default(), MATCH_WINDOW_BYTES)?;

            if let Some(ref q_low) = query_lower {
                if !window_text.to_lowercase().contains(q_low) {
                    last_id = id;
                    continue;
                }
            }

            if items.len() == limit {
                partial = true;
                break;
            }

            let (preview_text, preview_n) = utf8_prefix(window_text.as_bytes(), PREVIEW_BYTES)?;
            let preview_truncated = total_text_bytes.is_some_and(|t| t > preview_n);

            // Estimate size before minting handles.
            let mut target_records = Vec::with_capacity(owners.len());
            for (loc, _, _, _) in &owners {
                let (rec, cls) = Self::summary(&c, loc, policy)?;
                if !policy.permits(cls) {
                    return Err("refused");
                }
                target_records.push((loc.clone(), rec));
            }
            let placeholder_targets: Vec<Value> = target_records
                .iter()
                .map(|(_, rec)| json!({"handle": "0".repeat(64), "record": rec}))
                .collect();
            let mut item = json!({
                "shadow_id": id.to_string(),
                "table": table,
                "write_cursor": write_cursor_opt.map(|v| v.to_string()),
                "lifecycle_state": lifecycle_state,
                "kind": meta_kind,
                "status": meta_status,
                "attr_name": meta_attr,
                "preview": preview_text,
                "preview_bytes": preview_n,
                "total_text_bytes": total_text_bytes.map(|n| n.to_string()),
                "preview_truncated": preview_truncated,
                "redacted_by_policy": false,
                "origin": {
                    "state": if target_records.len() == 1 { "exact" } else { "choices" },
                    "targets": placeholder_targets
                },
            });
            let size = serde_json::to_vec(&item).map_err(|_| "storage")?.len() + 100;
            if bytes + size > RESPONSE - 16384 {
                if items.is_empty() {
                    return Err("budget_exhausted");
                }
                partial = true;
                break;
            }
            let mut real_targets = Vec::with_capacity(target_records.len());
            for (loc, rec) in target_records {
                real_targets.push(json!({"handle": self.mint(loc), "record": rec}));
            }
            item["origin"]["targets"] = json!(real_targets);
            bytes += size;
            last_id = id;
            items.push(item);
        }

        let continuation = if partial { Some(last_id.to_string()) } else { None };
        let mut response = json!({
            "status": if partial { "partial" } else { "complete" },
            "items": items,
            "request": {
                "table": table,
                "query": query,
                "scope": scope,
                "lifecycle": lifecycle,
                "after": after.to_string(),
                "limit": limit,
            },
            "context": Self::finished(context),
            "scope": {
                "evidence": "stored_fts_shadow_scan; not active serving query",
                "match_scope": "first_4096_bytes",
                "preview_byte_cap": PREVIEW_BYTES,
                "examined": examined,
                "examined_cap": MAX_EXAMINED,
                "withheld": withheld,
                "ownerless": ownerless,
                "returned": items.len(),
                "continuation": continuation,
                "partial": partial,
                "reason": if time_capped { Some("operation_work_deadline") } else if partial { Some("page_or_work_or_byte_cap") } else { None },
                "policy": self.session.policy,
                "response_byte_cap": RESPONSE,
            }
        });
        loop {
            if serde_json::to_vec(&response).map_err(|_| "storage")?.len() <= RESPONSE {
                return Ok(response);
            }
            let arr = response["items"].as_array_mut().ok_or("budget_exhausted")?;
            if arr.pop().is_none() {
                return Err("budget_exhausted");
            }
            let returned = arr.len();
            let next_cont = match arr.last().and_then(|v| v["shadow_id"].as_str()) {
                Some(s) => s.to_string(),
                None => return Err("budget_exhausted"),
            };
            response["status"] = json!("partial");
            response["scope"]["partial"] = json!(true);
            response["scope"]["returned"] = json!(returned);
            response["scope"]["continuation"] = json!(next_cont);
            response["scope"]["reason"] = json!("serialized_response_byte_cap");
        }
    }

    pub(super) fn lexical_bounded(mut response: Value) -> Result<Value, &'static str> {
        loop {
            if serde_json::to_vec(&response).map_err(|_| "storage")?.len() <= RESPONSE {
                return Ok(response);
            }
            let items = response["items"].as_array_mut().ok_or("budget_exhausted")?;
            if items.pop().is_none() {
                return Err("budget_exhausted");
            }
            let returned = items.len();
            response["status"] = json!("partial");
            response["scope"]["partial"] = json!(true);
            response["scope"]["returned"] = json!(returned);
            response["scope"]["reason"] = json!("serialized_response_byte_cap");
        }
    }
}
