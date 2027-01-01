use super::*;

fn components(bytes: &[u8], dimension: usize) -> Result<Vec<f32>, &'static str> {
    if dimension == 0 || dimension > CHUNK / 4 || bytes.len() != dimension * 4 {
        return Err("unsupported_value_encoding");
    }
    bytes
        .chunks_exact(4)
        .map(|b| {
            let value = f32::from_le_bytes(b.try_into().unwrap());
            if value.is_finite() {
                Ok(value)
            } else {
                Err("unsupported_value_encoding")
            }
        })
        .collect()
}
impl Reader {
    pub(crate) fn vectors(&mut self, handle: &str) -> Result<Value, &'static str> {
        let locator = self
            .attributes
            .get(handle)
            .map(|v| v.origin.clone())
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
        let origin = json!({"handle":origin_handle,"record":record});
        let mut statement=c.prepare("SELECT r.rowid,r.kind,p.profile,p.name,p.revision,p.dimension,s.window_number,s.byte_start,s.byte_end,s.body_length FROM _fathomdb_vector_rows r LEFT JOIN _fathomdb_vector_kinds k ON k.kind=r.kind LEFT JOIN _fathomdb_embedder_profiles p ON p.profile=k.profile LEFT JOIN _fathomdb_vector_spans s ON s.vector_rowid=r.rowid AND s.write_cursor=r.write_cursor WHERE r.write_cursor=?1 ORDER BY r.rowid LIMIT 201").map_err(|_|"storage")?;
        let mut rows = statement.query([locator.cursor]).map_err(|_| "storage")?;
        let mut items = vec![];
        let mut partial = false;
        while let Some(row) = rows.next().map_err(|_| "storage")? {
            if items.len() == 200 {
                partial = true;
                break;
            }
            let rowid: i64 = row.get(0).map_err(|_| "storage")?;
            let dimension: Option<usize> = row.get(5).map_err(|_| "storage")?;
            let blob: Option<Vec<u8>> = c
                .query_row(
                    "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid=?1",
                    [rowid],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|_| "storage")?;
            let values = match (&blob, dimension) {
                (Some(blob), Some(dimension)) => Some(components(blob, dimension)?),
                _ => None,
            };
            let window: Option<i64> = row.get(6).map_err(|_| "storage")?;
            let start: Option<i64> = row.get(7).map_err(|_| "storage")?;
            let end: Option<i64> = row.get(8).map_err(|_| "storage")?;
            let length: Option<i64> = row.get(9).map_err(|_| "storage")?;
            let window_text = if let Some(end) = end {
                if end < 0 || length.is_none_or(|length| end > length) {
                    return Err("unsupported_value_encoding");
                }
                let content = crate::window::Column::open(
                    &c,
                    locator.class.table(),
                    locator.class.body(),
                    locator.rowid,
                )?;
                let bytes = content.read(0, (end as usize).min(4096))?;
                let (text, n) = utf8_prefix(bytes.as_deref().unwrap_or_default(), 4096)?;
                json!({"text":text,"text_bytes":n,"text_complete":n==end as usize})
            } else {
                json!({"text":null,"text_bytes":0,"text_complete":false})
            };
            let item = json!({"vector_rowid":rowid.to_string(),"source_cursor":locator.cursor.to_string(),"kind":row.get::<_,String>(1).map_err(|_|"storage")?,"profile":row.get::<_,Option<String>>(2).map_err(|_|"storage")?,"producer":{"name":row.get::<_,Option<String>>(3).map_err(|_|"storage")?,"revision":row.get::<_,Option<String>>(4).map_err(|_|"storage")?,"dimension":dimension,"source":"stored_embedder_profile"},"representation":"stored_uncentered_f32","values":values,"window":{"number":window,"byte_start":start.map(|v|v.to_string()),"byte_end":end.map(|v|v.to_string()),"body_length":length.map(|v|v.to_string()),"coverage":if end.is_some(){"recorded"}else{"unknown"},"text":window_text["text"],"text_bytes":window_text["text_bytes"],"text_complete":window_text["text_complete"]},"materialization":if blob.is_some(){"present"}else{"missing"},"origin":{"state":"exact","targets":[origin]},"retrieval_eligibility":"not_evaluated"});
            items.push(item);
        }
        let vector_retention = Self::read_vector_retention(&c)?;
        let materialization_note: Option<&'static str> = if items.is_empty()
            && vector_retention == "active_only"
        {
            let terminal_up_to_date: bool = c
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1 AND state='up_to_date')",
                    [locator.cursor],
                    |r| r.get(0),
                )
                .map_err(|_| "storage")?;
            let row_eligible: bool = if terminal_up_to_date {
                match locator.class {
                    Class::Node => c
                        .query_row(
                            "SELECT EXISTS(\
                                SELECT 1 FROM canonical_nodes n \
                                WHERE n.rowid=?1 \
                                  AND n.write_cursor=?2 \
                                  AND n.superseded_at IS NOT NULL \
                                  AND n.body IS NOT NULL \
                                  AND trim(n.body, char(9, 10, 11, 12, 13, 32)) != '' \
                                  AND n.state='active' \
                                  AND n.row_kind!='graph' \
                                  AND EXISTS(SELECT 1 FROM _fathomdb_vector_kinds vk WHERE vk.kind=n.kind)\
                            )",
                            params![locator.rowid, locator.cursor],
                            |r| r.get(0),
                        )
                        .map_err(|_| "storage")?,
                    Class::Edge => c
                        .query_row(
                            "SELECT EXISTS(\
                                SELECT 1 FROM canonical_edges e \
                                WHERE e.rowid=?1 \
                                  AND e.write_cursor=?2 \
                                  AND e.superseded_at IS NOT NULL \
                                  AND e.body IS NOT NULL \
                                  AND trim(e.body, char(9, 10, 11, 12, 13, 32)) != '' \
                                  AND EXISTS(SELECT 1 FROM _fathomdb_vector_kinds vk WHERE vk.kind='edge_fact')\
                            )",
                            params![locator.rowid, locator.cursor],
                            |r| r.get(0),
                        )
                        .map_err(|_| "storage")?,
                    _ => false,
                }
            } else {
                false
            };
            if row_eligible {
                Some("absent_under_active_only_retention_policy")
            } else {
                None
            }
        } else {
            None
        };
        Self::lexical_bounded(
            json!({"status":if partial{"partial"}else{"complete"},"items":items,"context":Self::finished(context),"scope":{"origin":origin,"materialization":if items.is_empty(){"not_observed"}else{"observed"},"vector_retention":vector_retention,"materialization_note":materialization_note,"retrieval_eligibility":"not_evaluated","representation":"stored_uncentered_f32","policy":self.session.policy,"item_cap":200,"runtime":{"dense_query":if self.session.cached_cpu{"available"}else{"unavailable"},"device":if self.session.cached_cpu{Some("cpu")}else{None},"reason":if self.session.cached_cpu{"production_default_sealed_cache_cpu"}else{"no_qualified_cached_runtime"},"scope":"current_readonly_engine_session"},"response_byte_cap":RESPONSE}}),
        )
    }
}

fn default_graph_seed() -> String {
    "graph_fts".to_string()
}
fn default_graph_seed_k() -> usize {
    fathomdb_engine::DEFAULT_GRAPH_SEED_K
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GraphArmWire {
    #[serde(default = "default_graph_seed")]
    pub(crate) graph_seed: String,
    #[serde(default = "default_graph_seed_k")]
    pub(crate) graph_seed_k: usize,
    #[serde(default)]
    pub(crate) graph_edge_kinds: Vec<String>,
    #[serde(default)]
    pub(crate) graph_edge_predicates: Vec<super::predicates::PredicateWire>,
}

impl GraphArmWire {
    pub(crate) fn parse(
        &self,
    ) -> Result<(fathomdb_engine::GraphArmOptions, Value), crate::failure::Failure> {
        let seed = fathomdb_engine::GraphSeedMode::from_str_opt(&self.graph_seed)
            .ok_or_else(|| crate::failure::Failure::read("invalid_range"))?;
        if !(1..=fathomdb_engine::MAX_GRAPH_SEED_K).contains(&self.graph_seed_k) {
            return Err(crate::failure::Failure::read("invalid_range"));
        }
        if self.graph_edge_kinds.len() > 256
            || self
                .graph_edge_kinds
                .iter()
                .any(|k| k.is_empty() || k.len() > 4096 || k.contains(['\0', '\x1e']))
        {
            return Err(crate::failure::Failure::read("unsupported_constraint"));
        }
        if self.graph_edge_predicates.len() > fathomdb_engine::MAX_GRAPH_EDGE_PREDICATES {
            return Err(crate::failure::Failure::read("unsupported_constraint"));
        }
        let parsed_preds = super::predicates::parse_predicates(&self.graph_edge_predicates)
            .map_err(crate::failure::Failure::read)?;
        let pred_wire = super::predicates::to_wire(&parsed_preds);
        let mut opts = fathomdb_engine::GraphArmOptions::default();
        opts.graph_seed = seed;
        opts.graph_seed_k = self.graph_seed_k;
        opts.graph_edge_kinds = self.graph_edge_kinds.clone();
        opts.graph_edge_predicates = parsed_preds;
        opts.validate().map_err(|e| map_serving_error(e, "storage"))?;
        let echo = json!({
            "graph_seed": seed.as_str(),
            "graph_seed_k": self.graph_seed_k,
            "graph_edge_kinds": self.graph_edge_kinds,
            "graph_edge_predicates": pred_wire,
        });
        Ok((opts, echo))
    }
}

pub(crate) struct ServingOptions<'a> {
    pub(crate) query: &'a str,
    pub(crate) limit: usize,
    pub(crate) scope: Option<&'a str>,
    pub(crate) property_predicates: &'a [super::predicates::PredicateWire],
    pub(crate) use_graph_arm: bool,
    pub(crate) filter: super::lexical::LexicalFilter,
    pub(crate) view: super::lexical::LexicalView,
    pub(crate) collapse: Option<super::lexical::CollapseWire>,
    pub(crate) graph_options: Option<GraphArmWire>,
    pub(crate) include_snippets: bool,
    pub(crate) include_hints: bool,
}

fn map_serving_error(
    error: fathomdb_engine::EngineError,
    fallback: &'static str,
) -> crate::failure::Failure {
    match error {
        fathomdb_engine::EngineError::InvalidFilter { .. } => {
            crate::failure::Failure::read("unsupported_constraint")
        }
        fathomdb_engine::EngineError::WriteValidation { field, reason } => {
            crate::failure::Failure::write_validation(field, reason)
        }
        fathomdb_engine::EngineError::InvalidArgument { .. } => {
            crate::failure::Failure::read("invalid_range")
        }
        _ => crate::failure::Failure::read(fallback),
    }
}

impl Reader {
    #[allow(dead_code)]
    pub(crate) fn serving(
        &mut self,
        query: &str,
        limit: usize,
        scope: Option<&str>,
    ) -> Result<Value, &'static str> {
        self.serving_result(ServingOptions {
            query,
            limit,
            scope,
            property_predicates: &[],
            use_graph_arm: false,
            filter: super::lexical::LexicalFilter::default(),
            view: super::lexical::LexicalView::default(),
            collapse: None,
            graph_options: None,
            include_snippets: false,
            include_hints: false,
        })
        .map_err(|f| f.error)
    }
    pub(crate) fn serving_result(
        &mut self,
        opts: ServingOptions<'_>,
    ) -> Result<Value, crate::failure::Failure> {
        let ServingOptions {
            query,
            limit,
            scope,
            property_predicates,
            use_graph_arm,
            mut filter,
            view,
            collapse,
            graph_options,
            include_snippets,
            include_hints,
        } = opts;
        if query.trim().is_empty() || query.len() > 4096 || !(1..=100).contains(&limit) {
            return Err(crate::failure::Failure::read("invalid_range"));
        }
        if !property_predicates.is_empty() && !filter.property_predicates.is_empty() {
            return Err(crate::failure::Failure::read("unsupported_constraint"));
        }
        if !property_predicates.is_empty() {
            filter.property_predicates = property_predicates.to_vec();
        }
        let (parsed_filter_opt, parsed_view) =
            super::lexical::validate_filter_and_view(&filter, &view)
                .map_err(crate::failure::Failure::read)?;
        let search_filter = parsed_filter_opt.unwrap_or_default();
        filter.property_predicates = super::predicates::to_wire(&search_filter.property_predicates);
        let parsed_collapse = collapse
            .as_ref()
            .map(super::lexical::CollapseWire::parse)
            .transpose()
            .map_err(crate::failure::Failure::read)?;
        if parsed_collapse.is_some()
            && (use_graph_arm || parsed_view.include_superseded || parsed_view.include_inactive)
        {
            return Err(crate::failure::Failure::read("invalid_range"));
        }
        let (parsed_graph_options, graph_options_echo) = match graph_options {
            Some(ref wire) => {
                let (parsed, echo) = wire.parse()?;
                (parsed, echo)
            }
            None => (fathomdb_engine::GraphArmOptions::default(), Value::Null),
        };
        if !self.session.cached_cpu {
            return Err(crate::failure::Failure::read("model_unavailable"));
        }
        let target_scope = scope.unwrap_or("");
        let admission = self
            .lexical_admission(&super::lexical::Query {
                route: super::lexical::Route::Body,
                query: query.into(),
                property: None,
                filter: filter.clone(),
                view: view.clone(),
                scope: scope.map(str::to_string),
                limit,
            })
            .map_err(crate::failure::Failure::read)?;
        self.switch_engine_scope(target_scope)?;
        let request = fathomdb_engine::ReadContextV1::new(parsed_view, search_filter)
            .map_err(|e| map_serving_error(e, "storage"))?;
        let frozen = self
            .session
            .engine()
            .map_err(crate::failure::Failure::read)?
            .freeze_read_context(&request)
            .map_err(|e| map_serving_error(e, "storage"))?;
        let snippet_opts = if include_snippets {
            let mut s = fathomdb_engine::SnippetOptions::default();
            s.max_bytes = 512;
            s.highlights = true;
            Some(s)
        } else {
            None
        };
        let ce_options = fathomdb_engine::CeSearchOptions::default();
        let started = crate::session::epoch_ms();
        let result = self
            .session
            .engine()
            .map_err(crate::failure::Failure::read)?
            .search_frozen_with_ce_options(
                query,
                &frozen,
                0,
                use_graph_arm,
                0.3,
                0,
                true,
                limit,
                snippet_opts.as_ref(),
                &parsed_graph_options,
                include_hints,
                &ce_options,
                parsed_collapse.as_ref(),
            )
            .map_err(|e| map_serving_error(e, "native_query_refused"))?;
        let ended = crate::session::epoch_ms();
        let explanation = result
            .explanation
            .as_ref()
            .ok_or_else(|| crate::failure::Failure::read("native_evidence_unavailable"))?;
        if explanation.per_hit.len() != result.results.len() {
            return Err(crate::failure::Failure::read("native_evidence_unavailable"));
        }
        if include_snippets
            && result.snippets.as_ref().is_some_and(|s| s.len() != result.results.len())
        {
            return Err(crate::failure::Failure::read("native_evidence_unavailable"));
        }
        let trace = &explanation.trace;
        let graph_frontier = trace.graph_frontier.map(|g| {
            json!({
                "seeds_considered": g.seeds_considered,
                "seeds_resolved": g.seeds_resolved,
                "frontier_nonempty": g.frontier_nonempty,
                "graph_candidates_emitted": g.graph_candidates_emitted,
                "bound_reached": g.bound_reached,
            })
        });
        let soft_fallback =
            result.soft_fallback.map(|sf| json!({"branch": format!("{:?}", sf.branch)}));
        let hints_json = result.hints.as_ref().map(|hs| {
            hs.iter()
                .map(|h| {
                    json!({
                        "action": h.action.as_str(),
                        "reason": h.reason.as_str(),
                        "mode": h.mode.map(|m| m.as_str()),
                        "arm": h.arm.map(|a| a.as_str()),
                        "cause": h.cause.map(|c| c.as_str()),
                        "limit": h.limit,
                    })
                })
                .collect::<Vec<_>>()
        });
        let query_context = json!({"route":"engine_frozen_hybrid","engine_scope":self.session.engine_scope,"read_started_epoch_ms":started.to_string(),"read_ended_epoch_ms":ended.to_string(),"snapshot":"native_frozen_search","projection_cursor":result.projection_cursor.to_string(),"frozen_token":frozen.token,"effective_valid_at":frozen.effective_valid_at.to_string(),"correlation_id":explanation.correlation_id,"vector_hits":trace.vector_hits,"text_hits":trace.text_hits,"graph_hits":trace.graph_hits,"embedder_id":trace.embedder_id,"ce_active":trace.ce_active,"alpha":trace.alpha,"pool_n":trace.pool_n,"rerank_depth":trace.rerank_depth,"graph_requested":trace.use_graph_arm,"stop_words_sha256":trace.stop_words_sha256,"timings_ms":trace.timings_ms,"graph_frontier":graph_frontier,"grouping":result.grouping,"soft_fallback":soft_fallback,"hints":hints_json,"runtime":"production_default_sealed_cache_cpu","degradations":result.degradations.iter().map(|v|json!({"arm":format!("{:?}",v.arm),"reason":v.reason.as_str()})).collect::<Vec<_>>()});
        let c = self.session.connection().map_err(crate::failure::Failure::read)?;
        let context = self.context(&c).map_err(crate::failure::Failure::read)?;
        let quant_mode: Option<String> = c
            .query_row(
                "SELECT quant_mode FROM _fathomdb_embedder_profiles WHERE profile='default'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| crate::failure::Failure::read("storage"))?;
        let binary_shortlist = match quant_mode.as_deref() {
            Some("bin1_f32") => "mean_centered_sign_when_pinned; not_stored_L2",
            Some("bin1_sq8_f32") => "mean_centered_sign_when_pinned_then_sq8_rerank; not_stored_L2",
            _ => "unknown_quant_mode; not_stored_L2",
        };
        let mut remaining = 100000;
        let mut items = vec![];
        let mut withheld = 0;
        for (rank, (hit, evidence)) in result.results.iter().zip(&explanation.per_hit).enumerate() {
            let class = match hit.branch {
                fathomdb_engine::SoftFallbackBranch::TextEdge => Class::Edge,
                _ => Class::Node,
            };
            let cursor = i64::try_from(hit.write_cursor)
                .map_err(|_| crate::failure::Failure::read("unsupported_value_encoding"))?;
            let origins =
                match self.lexical_origins(&c, class, cursor, Some(target_scope), &mut remaining) {
                    Ok(v) if !v.is_empty() => v,
                    Ok(_) | Err("refused" | "unavailable" | "reference_expired") => {
                        withheld += 1;
                        continue;
                    }
                    Err(e) => return Err(crate::failure::Failure::read(e)),
                };
            if !hit.score.is_finite()
                || !evidence.fused_score.is_finite()
                || !evidence.blended.is_finite()
            {
                return Err(crate::failure::Failure::read("unsupported_value_encoding"));
            }
            let (text, n) =
                utf8_prefix(hit.body.as_bytes(), 4096).map_err(crate::failure::Failure::read)?;
            let mut item = json!({"rank":(rank+1).to_string(),"score":hit.score.to_string(),"class":class,"native_id":{"space":hit.id.space.as_str(),"value":if hit.id.value.len()<=4096{Some(&hit.id.value)}else{None}},"write_cursor":hit.write_cursor.to_string(),"representative_branch":format!("{:?}",hit.branch),"payload":{"text":text,"total_bytes":hit.body.len().to_string(),"complete":n==hit.body.len(),"scope":"native_frozen_search"},"evidence":{"vector_rank":evidence.vector_rank,"text_rank":evidence.text_rank,"graph_rank":evidence.graph_rank,"rank_base":0,"fused_score":evidence.fused_score.to_string(),"blended_score":evidence.blended.to_string(),"ce_score":evidence.ce_score,"structural":{"inclusion_state":format!("{:?}",evidence.structural.inclusion_state),"projection_origin":format!("{:?}",evidence.structural.projection_origin),"dependency_state":format!("{:?}",evidence.structural.dependency_state),"lifecycle_state":format!("{:?}",evidence.structural.lifecycle_state),"degradation_codes":evidence.structural.degradation_codes.iter().map(|v|format!("{v:?}")).collect::<Vec<_>>() }},"origin":{"state":if origins.len()==1{"exact"}else{"choices"},"targets":origins,"scope":"separate_later_policy_exact_cursor_read"}});
            if include_snippets {
                let snippet = result
                    .snippets
                    .as_ref()
                    .and_then(|v| v.get(rank))
                    .map(|v| {
                        json!({
                            "state": "available",
                            "text": v.text,
                            "anchor": v.anchor.as_str(),
                            "windows": v.windows,
                            "spans": v.spans,
                            "highlights": v.highlights,
                            "cut": v.cut,
                            "scope": "engine_query_reader",
                            "byte_ranges": "half_open_utf8",
                            "point_query_budget": 20,
                        })
                    })
                    .unwrap_or_else(|| {
                        json!({"state": "unavailable", "reason": "native_route_has_no_snippet_output"})
                    });
                item["snippet"] = snippet;
            }
            items.push(item);
        }
        let mut filter_map = serde_json::Map::new();
        if let Some(ref v) = filter.kind {
            filter_map.insert("kind".into(), json!(v));
        }
        if let Some(ref v) = filter.source_type {
            filter_map.insert("source_type".into(), json!(v));
        }
        if let Some(ref v) = filter.status {
            filter_map.insert("status".into(), json!(v));
        }
        if let Some(ref v) = filter.created_after {
            filter_map.insert("created_after".into(), json!(v));
        }
        if !filter.attributes.is_empty() {
            filter_map.insert("attributes".into(), json!(filter.attributes));
        }
        if !filter.property_predicates.is_empty() {
            filter_map.insert("property_predicates".into(), json!(filter.property_predicates));
        }
        let filter_echo =
            if filter_map.is_empty() { Value::Null } else { Value::Object(filter_map) };
        Self::lexical_bounded(
            json!({"status":"complete","items":items,"request":{"query":query,"limit":limit,"scope":scope,"view":view,"filter":filter_echo,"collapse":collapse,"use_graph_arm":use_graph_arm,"graph_options":graph_options_echo,"include_snippets":include_snippets,"include_hints":include_hints},"admission":admission,"query_context":query_context,"context":Self::finished(context),"scope":{"score_family":"engine_rrf","score_direction":"higher_better","dense_stage_distances":"not_exposed","quant_mode":quant_mode,"binary_shortlist":binary_shortlist,"native_returned":result.results.len(),"returned":items.len(),"withheld":withheld,"rank_gaps":"original_native_ranks_preserved","policy":self.session.policy,"response_byte_cap":RESPONSE}}),
        )
        .map_err(crate::failure::Failure::read)
    }
}

struct Neighbor {
    distance: f64,
    rowid: i64,
    cursor: i64,
    origins: Vec<Locator>,
}
impl PartialEq for Neighbor {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}
impl Eq for Neighbor {}
impl PartialOrd for Neighbor {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Neighbor {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.distance.total_cmp(&other.distance).then(self.rowid.cmp(&other.rowid))
    }
}
fn blob(c: &rusqlite::Connection, rowid: i64) -> Result<Option<(Vec<u8>, String)>, &'static str> {
    c.query_row(
        "SELECT CASE WHEN octet_length(f.embedding)<=262144 THEN f.embedding END, ch.source_type \
         FROM _fathomdb_vector_f32 f \
         JOIN _fathomdb_vector_row_loc loc ON loc.rowid = f.rowid \
         JOIN _fathomdb_vector_chunks ch ON ch.chunk_id = loc.chunk_id \
         WHERE f.rowid = ?1",
        [rowid],
        |r| Ok((r.get::<_, Option<Vec<u8>>>(0)?, r.get::<_, String>(1)?)),
    )
    .optional()
    .map_err(|_| "storage")?
    .map(|(v, s)| v.map(|v| (v, s)).ok_or("unsupported_value_encoding"))
    .transpose()
}

fn l2_distance_f32_le(a: &[u8], b: &[u8]) -> Result<f64, &'static str> {
    if a.len() != b.len() || !a.len().is_multiple_of(4) {
        return Err("unsupported_value_encoding");
    }
    let mut sum = 0.0_f32;
    for (ca, cb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let va = f32::from_le_bytes(ca.try_into().unwrap());
        let vb = f32::from_le_bytes(cb.try_into().unwrap());
        let diff = va - vb;
        sum += diff * diff;
    }
    let distance = f64::from(sum.sqrt());
    if !distance.is_finite() || distance < 0.0 {
        return Err("unsupported_value_encoding");
    }
    Ok(distance)
}

fn hamming_distance_bytes(a: &[u8], b: &[u8]) -> u32 {
    a.iter().zip(b.iter()).map(|(&x, &y)| (x ^ y).count_ones()).sum()
}

/// Exact mirror of `fathomdb_vector_simd::l2_distance_sq8_blob` without adding a crate dep.
fn l2_distance_sq8_blob(sq8_blob: &[u8], query: &[f32]) -> Option<f32> {
    if sq8_blob.len() != 8 + query.len() {
        return None;
    }
    let min_v = f32::from_le_bytes(sq8_blob[0..4].try_into().ok()?);
    let scale = f32::from_le_bytes(sq8_blob[4..8].try_into().ok()?);
    if !min_v.is_finite() || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    if !query.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let codes = &sq8_blob[8..];
    let len = query.len();
    let mut i = 0usize;
    while i + 4 <= len {
        let d0 = (min_v + (codes[i] as f32) * scale) - query[i];
        let d1 = (min_v + (codes[i + 1] as f32) * scale) - query[i + 1];
        let d2 = (min_v + (codes[i + 2] as f32) * scale) - query[i + 2];
        let d3 = (min_v + (codes[i + 3] as f32) * scale) - query[i + 3];
        acc0 += d0 * d0;
        acc1 += d1 * d1;
        acc2 += d2 * d2;
        acc3 += d3 * d3;
        i += 4;
    }
    let mut acc = (acc0 + acc1) + (acc2 + acc3);
    while i < len {
        let d = (min_v + (codes[i] as f32) * scale) - query[i];
        acc += d * d;
        i += 1;
    }
    if acc.is_finite() {
        Some(acc.sqrt())
    } else {
        let mut acc64 = 0.0f64;
        for (&q, &b) in codes.iter().zip(query.iter()) {
            let d = ((min_v as f64) + (q as f64) * (scale as f64)) - (b as f64);
            acc64 += d * d;
        }
        let res = acc64.sqrt() as f32;
        res.is_finite().then_some(res)
    }
}

fn validate_chunk_layout(
    row_count: usize,
    chunk_rows: usize,
    dim: usize,
    rowids_blob: &[u8],
    bin_blob: &[u8],
    active_mask: &[u8],
) -> Result<(), &'static str> {
    if row_count == 0 || row_count > chunk_rows {
        return Err("unsupported_value_encoding");
    }
    let bin_bytes = dim.div_ceil(8);
    let mask_bytes = row_count.div_ceil(8);
    if rowids_blob.len() != row_count.saturating_mul(8)
        || bin_blob.len() != row_count.saturating_mul(bin_bytes)
        || active_mask.len() != mask_bytes
    {
        return Err("unsupported_value_encoding");
    }
    if !row_count.is_multiple_of(8) {
        let tail_mask = !((1u8 << (row_count % 8)) - 1);
        if active_mask[mask_bytes - 1] & tail_mask != 0 {
            return Err("unsupported_value_encoding");
        }
    }
    if !dim.is_multiple_of(8) {
        let bin_tail_mask = !((1u8 << (dim % 8)) - 1);
        for slot in 0..row_count {
            if (active_mask[slot / 8] & (1u8 << (slot % 8))) != 0
                && (bin_blob[slot * bin_bytes + bin_bytes - 1] & bin_tail_mask) != 0
            {
                return Err("unsupported_value_encoding");
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
struct StageCandidate {
    rowid: i64,
    cursor: i64,
    hamming: u32,
    sq8_l2: Option<f64>,
    exact_l2: f64,
    origins: Vec<Locator>,
}

struct BinaryKey(StageCandidate);
impl PartialEq for BinaryKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.hamming == other.0.hamming && self.0.rowid == other.0.rowid
    }
}
impl Eq for BinaryKey {}
impl PartialOrd for BinaryKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for BinaryKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.hamming.cmp(&other.0.hamming).then(self.0.rowid.cmp(&other.0.rowid))
    }
}

struct ExactKey(StageCandidate);
impl PartialEq for ExactKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.exact_l2.to_bits() == other.0.exact_l2.to_bits() && self.0.rowid == other.0.rowid
    }
}
impl Eq for ExactKey {}
impl PartialOrd for ExactKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ExactKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.exact_l2.total_cmp(&other.0.exact_l2).then(self.0.rowid.cmp(&other.0.rowid))
    }
}

fn center_vec(v: &mut [f64]) {
    if v.is_empty() {
        return;
    }
    let mean = v.iter().sum::<f64>() / (v.len() as f64);
    for x in v.iter_mut() {
        *x -= mean;
    }
}

fn dot_f64(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

fn norm_f64(v: &[f64]) -> f64 {
    dot_f64(v, v).sqrt()
}

fn canonicalize_sign(v: &mut [f64]) {
    let mut best_idx = 0usize;
    let mut best_abs = -1.0_f64;
    for (i, &val) in v.iter().enumerate() {
        let a = val.abs();
        if a > best_abs {
            best_abs = a;
            best_idx = i;
        }
    }
    if best_abs > 0.0 && v[best_idx] < 0.0 {
        for x in v.iter_mut() {
            *x = -*x;
        }
    }
}

type Pca2dOutput = (Vec<(f64, f64)>, [f64; 2]);

fn gram_pca_2d(embeddings: &[Vec<f32>]) -> Result<Pca2dOutput, &'static str> {
    let n = embeddings.len();
    if n < 2 {
        return Err("fewer_than_two_vectors");
    }
    let dim = embeddings[0].len();
    if dim == 0 || embeddings.iter().any(|e| e.len() != dim) {
        return Err("dimension_mismatch");
    }
    let mut mean = vec![0.0_f64; dim];
    for e in embeddings {
        for (d, &val) in e.iter().enumerate() {
            mean[d] += f64::from(val);
        }
    }
    for m in &mut mean {
        *m /= n as f64;
    }
    let mut gram = vec![0.0_f64; n * n];
    for i in 0..n {
        for j in i..n {
            let mut sum = 0.0_f64;
            let ei = &embeddings[i];
            let ej = &embeddings[j];
            for d in 0..dim {
                sum += (f64::from(ei[d]) - mean[d]) * (f64::from(ej[d]) - mean[d]);
            }
            gram[i * n + j] = sum;
            gram[j * n + i] = sum;
        }
    }
    let trace: f64 = (0..n).map(|i| gram[i * n + i]).sum();
    if !trace.is_finite() || trace <= 1e-12 {
        return Err("zero_variance");
    }
    let matvec_on = |mat: &[f64], v: &[f64]| -> Vec<f64> {
        let mut out = vec![0.0_f64; n];
        for i in 0..n {
            let row = &mat[i * n..(i + 1) * n];
            out[i] = dot_f64(row, v);
        }
        out
    };
    let best_col_init = |mat: &[f64], ortho: Option<&[f64]>| -> Vec<f64> {
        let mut best_k = 0usize;
        let mut best_diag = -1.0_f64;
        for k in 0..n {
            if mat[k * n + k] > best_diag {
                best_diag = mat[k * n + k];
                best_k = k;
            }
        }
        let mut col: Vec<f64> = (0..n).map(|i| mat[i * n + best_k]).collect();
        center_vec(&mut col);
        if let Some(u) = ortho {
            let proj = dot_f64(&col, u);
            for (x, &uv) in col.iter_mut().zip(u.iter()) {
                *x -= proj * uv;
            }
        }
        col
    };

    // PC1: non-constant deterministic init; fall back to maximal-diagonal column of G if orthogonal to range(G).
    let mut v1: Vec<f64> = (0..n).map(|i| (i as f64) + 1.0).collect();
    center_vec(&mut v1);
    let init_norm = norm_f64(&v1);
    if init_norm > 1e-15 {
        for x in &mut v1 {
            *x /= init_norm;
        }
    }
    if norm_f64(&matvec_on(&gram, &v1)) <= 1e-12 * trace {
        v1 = best_col_init(&gram, None);
        let cn = norm_f64(&v1);
        if !cn.is_finite() || cn <= 1e-15 {
            return Err("zero_variance");
        }
        for x in &mut v1 {
            *x /= cn;
        }
    }
    for _ in 0..50 {
        let mut w = matvec_on(&gram, &v1);
        center_vec(&mut w);
        let nrm = norm_f64(&w);
        if !nrm.is_finite() || nrm <= 1e-12 * trace {
            break;
        }
        for (dst, src) in v1.iter_mut().zip(w.iter()) {
            *dst = src / nrm;
        }
    }
    let gv1 = matvec_on(&gram, &v1);
    let mut lambda1 = dot_f64(&v1, &gv1);
    if !lambda1.is_finite() || lambda1 <= 1e-12 * trace {
        lambda1 = 0.0;
        v1.fill(0.0);
    } else {
        canonicalize_sign(&mut v1);
    }

    // Hotelling deflation: G2 = G - lambda1 * v1 * v1^T (eliminates rank-1 noise amplification).
    let mut gram2 = gram.clone();
    if lambda1 > 0.0 {
        for i in 0..n {
            for j in 0..n {
                gram2[i * n + j] -= lambda1 * v1[i] * v1[j];
            }
        }
    }
    let trace2: f64 = (0..n).map(|i| gram2[i * n + i].max(0.0)).sum();

    let mut v2 = vec![0.0_f64; n];
    let mut lambda2 = 0.0_f64;
    if trace2.is_finite() && trace2 > 1e-12 * trace {
        v2 = (0..n)
            .map(|i| {
                let alt = if i % 2 == 0 { 1.0 } else { -1.0 };
                let centered_i = (i as f64) - ((n as f64 - 1.0) * 0.5);
                alt + 0.1 * centered_i * centered_i
            })
            .collect();
        center_vec(&mut v2);
        if lambda1 > 0.0 {
            let proj = dot_f64(&v2, &v1);
            for (x, &u) in v2.iter_mut().zip(v1.iter()) {
                *x -= proj * u;
            }
        }
        let n2 = norm_f64(&v2);
        if n2 > 1e-12 {
            for x in &mut v2 {
                *x /= n2;
            }
        }
        if n2 <= 1e-12 || norm_f64(&matvec_on(&gram2, &v2)) <= 1e-12 * trace {
            v2 = best_col_init(&gram2, if lambda1 > 0.0 { Some(&v1) } else { None });
            let cn = norm_f64(&v2);
            if cn.is_finite() && cn > 1e-15 {
                for x in &mut v2 {
                    *x /= cn;
                }
            } else {
                v2.fill(0.0);
            }
        }
        if norm_f64(&v2) > 0.5 {
            for _ in 0..50 {
                let mut w = matvec_on(&gram2, &v2);
                center_vec(&mut w);
                if lambda1 > 0.0 {
                    let proj = dot_f64(&w, &v1);
                    for (x, &u) in w.iter_mut().zip(v1.iter()) {
                        *x -= proj * u;
                    }
                }
                let nrm = norm_f64(&w);
                if !nrm.is_finite() || nrm <= 1e-12 * trace {
                    v2.fill(0.0);
                    break;
                }
                for (dst, src) in v2.iter_mut().zip(w.iter()) {
                    *dst = src / nrm;
                }
            }
            let gv2 = matvec_on(&gram2, &v2);
            let l2 = dot_f64(&v2, &gv2);
            if l2.is_finite() && l2 > 1e-12 * trace {
                lambda2 = l2;
                canonicalize_sign(&mut v2);
            } else {
                lambda2 = 0.0;
                v2.fill(0.0);
            }
        }
    }

    let s1 = lambda1.max(0.0).sqrt();
    let s2 = lambda2.max(0.0).sqrt();
    let mut coords = Vec::with_capacity(n);
    for i in 0..n {
        let x = s1 * v1[i];
        let y = s2 * v2[i];
        if !x.is_finite() || !y.is_finite() {
            return Err("non_finite_projection");
        }
        coords.push((if x == 0.0 { 0.0 } else { x }, if y == 0.0 { 0.0 } else { y }));
    }
    let ev1 = (lambda1 / trace).clamp(0.0, 1.0);
    let ev2 = (lambda2 / trace).clamp(0.0, 1.0);
    Ok((coords, [ev1, ev2]))
}
impl Reader {
    pub(crate) fn neighborhood(
        &mut self,
        handle: &str,
        rowid: i64,
        after: i64,
        limit: usize,
    ) -> Result<Value, &'static str> {
        if rowid <= 0 || after < 0 || !(1..=100).contains(&limit) {
            return Err("invalid_range");
        }
        let locator = self
            .attributes
            .get(handle)
            .map(|v| v.origin.clone())
            .or_else(|| self.handles.get(handle).cloned())
            .ok_or("reference_expired")?;
        if !locator.class.canonical() {
            return Err("unsupported_constraint");
        }
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (seed_record, classification) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        let seed_scope = seed_record["scope"].as_str().unwrap_or("").to_string();
        let profile:Option<(String,usize)>=c.query_row("SELECT CASE WHEN octet_length(p.profile)<=4096 THEN p.profile END,p.dimension FROM _fathomdb_vector_rows r JOIN _fathomdb_vector_kinds k ON k.kind=r.kind JOIN _fathomdb_embedder_profiles p ON p.profile=k.profile WHERE r.rowid=?1 AND r.write_cursor=?2",params![rowid,locator.cursor],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(|_|"storage")?;
        let (profile, dimension) = profile.ok_or("reference_expired")?;
        let (seed, source_type) = blob(&c, rowid)?.ok_or("unavailable")?;
        components(&seed, dimension)?;
        let mut statement=c.prepare("SELECT r.rowid,r.write_cursor,k.profile FROM _fathomdb_vector_rows r LEFT JOIN _fathomdb_vector_kinds k ON k.kind=r.kind WHERE r.rowid>?1 ORDER BY r.rowid LIMIT 100000").map_err(|_|"storage")?;
        let mut rows = statement.query([after]).map_err(|_| "storage")?;
        let started = std::time::Instant::now();
        let mut heap = std::collections::BinaryHeap::<Neighbor>::new();
        let (
            mut examined,
            mut visible,
            mut eligible,
            mut source_rows,
            mut representations,
            mut work,
        ) = (0, 0, 0, 0, 0, 0);
        let mut partial = false;
        let mut last = after;
        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            examined += 1;
            work += 1;
            if work >= 100000 || started.elapsed() >= WORK_TIME {
                partial = true;
                break;
            }
            let candidate: i64 = row.get(0).map_err(|_| "storage")?;
            let cursor: i64 = row.get(1).map_err(|_| "storage")?;
            let candidate_profile: Option<String> = row.get(2).map_err(|_| "storage")?;
            if candidate_profile.as_deref() != Some(&profile) {
                last = candidate;
                continue;
            }
            if work >= 99999 {
                partial = true;
                break;
            }
            let Some((vector, source_type)) = blob(&c, candidate)? else {
                last = candidate;
                continue;
            };
            representations += 1;
            work += 1;
            let class = if source_type == "edge_fact" { Class::Edge } else { Class::Node };
            let mut origins = vec![];
            let mut owners = c
                .prepare(&format!(
                    "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2 LIMIT 3",
                    class.table()
                ))
                .map_err(|_| "storage")?;
            let mut owners = owners.query(params![seed_scope, cursor]).map_err(|_| "storage")?;
            let mut permitted = true;
            while let Some(owner) = owners.next().map_err(|_| "storage")? {
                if work >= 100000 {
                    partial = true;
                    permitted = false;
                    break;
                }
                work += 1;
                source_rows += 1;
                let owner_row: i64 = owner.get(0).map_err(|_| "storage")?;
                let revision_rowid = c
                    .query_row(
                        "SELECT rowid FROM _fathomdb_artifact_revisions WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                        params![seed_scope, class.label(), cursor],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|_| "storage")?;
                let origin = Locator { class, rowid: owner_row, cursor, revision_rowid };
                let (_, classification) =
                    Self::summary_fields(&c, &origin, &["kind", "logical_id", "source_id"])?;
                if !self.session.policy.permits(classification) {
                    permitted = false;
                    break;
                }
                origins.push(origin);
            }
            if partial {
                break;
            }
            last = candidate;
            if !permitted || origins.is_empty() {
                continue;
            }
            visible += 1;
            components(&vector, dimension)?;
            let distance = l2_distance_f32_le(&seed, &vector)?;
            eligible += 1;
            let item = Neighbor { distance, rowid: candidate, cursor, origins };
            if heap.len() < limit {
                heap.push(item);
            } else if heap.peek().is_some_and(|worst| item < *worst) {
                heap.pop();
                heap.push(item);
            }
            if examined == 100000 {
                partial = true;
                break;
            }
        }
        let mut items = vec![];
        for (rank, item) in heap.into_sorted_vec().into_iter().enumerate() {
            let mut origins = vec![];
            for locator in item.origins {
                let (record, classification) = Self::summary(&c, &locator, self.session.policy)?;
                if !self.session.policy.permits(classification) {
                    return Err("refused");
                }
                origins.push(json!({"handle":self.mint(locator),"record":record}));
            }
            items.push(json!({"rank":(rank+1).to_string(),"distance":item.distance.to_string(),"vector_rowid":item.rowid.to_string(),"source_cursor":item.cursor.to_string(),"profile":profile,"origin":{"state":if origins.len()==1{"exact"}else{"choices"},"targets":origins}}));
        }
        Self::lexical_bounded(
            json!({"status":if partial{"partial"}else{"complete"},"items":items,"request":{"handle":handle,"vector_rowid":rowid.to_string(),"after":after.to_string(),"limit":limit},"seed":{"vector_rowid":rowid.to_string(),"source_cursor":locator.cursor.to_string(),"profile":profile,"source_type":source_type,"dimension":dimension,"origin":{"handle":handle,"record":seed_record}},"context":Self::finished(context),"scope":{"metric":"uncentered_f32_euclidean_l2","direction":"lower_nearer","numeric":"f32_accumulation_sqrt","serving_eligibility":"not_evaluated","population":"compatible_profile_policy_visible_stored_vectors_in_compared_rowid_window","source_types":"all","kinds":"all","examined":examined,"source_rows_examined":source_rows,"representation_reads":representations,"work":work,"work_cap":100000,"visible":visible,"eligible_compared":eligible,"returned":items.len(),"rowid_after":after.to_string(),"rowid_end":last.to_string(),"continuation":if partial{Some(last.to_string())}else{None},"partial":partial,"nearest_scope":"compared_population_only","policy":self.session.policy,"response_byte_cap":RESPONSE,"deadline_millis":WORK_TIME.as_millis()}}),
        )
    }

    pub(crate) fn vector_stage_compare(
        &mut self,
        handle: &str,
        rowid: i64,
        limit: Option<usize>,
        shortlist_k: Option<usize>,
        include_projection: bool,
    ) -> Result<Value, &'static str> {
        let limit = limit.unwrap_or(10);
        let shortlist_k = shortlist_k.unwrap_or(50);
        if rowid <= 0 || !(1..=50).contains(&limit) || !(1..=200).contains(&shortlist_k) {
            return Err("invalid_range");
        }
        let locator = self
            .attributes
            .get(handle)
            .map(|v| v.origin.clone())
            .or_else(|| self.handles.get(handle).cloned())
            .ok_or("reference_expired")?;
        if !locator.class.canonical() {
            return Err("unsupported_constraint");
        }
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let (seed_record, classification) = Self::summary(&c, &locator, self.session.policy)?;
        if !self.session.policy.permits(classification) {
            return Err("refused");
        }
        let seed_scope = seed_record["scope"].as_str().unwrap_or("").to_string();

        // Resolve profile metadata (`quant_mode`, `chunk_rows`, `mean_vec IS NOT NULL`) + seed chunk slot.
        let seed_meta: Option<(String, usize, String, usize, bool, i64, i64)> = c
            .query_row(
                "SELECT CASE WHEN octet_length(p.profile)<=4096 THEN p.profile END, \
                        p.dimension, \
                        p.quant_mode, \
                        p.chunk_rows, \
                        p.mean_vec IS NOT NULL, \
                        loc.chunk_id, \
                        loc.slot \
                 FROM _fathomdb_vector_rows r \
                 JOIN _fathomdb_vector_kinds k ON k.kind=r.kind \
                 JOIN _fathomdb_embedder_profiles p ON p.profile=k.profile \
                 JOIN _fathomdb_vector_row_loc loc ON loc.rowid=r.rowid \
                 WHERE r.rowid=?1 AND r.write_cursor=?2",
                params![rowid, locator.cursor],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| "storage")?;
        let (
            profile,
            dimension,
            quant_mode,
            chunk_rows,
            has_mean_vec,
            seed_chunk_id,
            seed_slot_i64,
        ) = seed_meta.ok_or("reference_expired")?;
        if profile.is_empty()
            || dimension == 0
            || dimension > CHUNK / 4
            || chunk_rows == 0
            || chunk_rows > 65_536
            || seed_slot_i64 < 0
        {
            return Err("unsupported_value_encoding");
        }
        let seed_slot = seed_slot_i64 as usize;
        let bin_bytes = dimension.div_ceil(8);
        let sq8_stride = 8usize.checked_add(dimension).ok_or("unsupported_value_encoding")?;
        let max_rowids_len = (chunk_rows as i64).saturating_mul(8);
        let max_bin_len = (chunk_rows as i64).saturating_mul(bin_bytes as i64);
        let max_mask_len = (chunk_rows.div_ceil(8)) as i64;
        let max_sq8_len = (chunk_rows as i64).saturating_mul(sq8_stride as i64);

        let (seed_f32_blob, seed_source_type) = blob(&c, rowid)?.ok_or("unavailable")?;
        let seed_f32 = components(&seed_f32_blob, dimension)?;

        // Load seed binary code from its chunk and validate layout.
        type SeedChunkRow = (i64, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>);
        let seed_chunk_row: Option<SeedChunkRow> = c
            .query_row(
                "SELECT row_count, \
                        CASE WHEN octet_length(rowids_blob)<=?2 THEN rowids_blob END, \
                        CASE WHEN octet_length(bin_blob)<=?3 THEN bin_blob END, \
                        CASE WHEN octet_length(active_mask)<=?4 THEN active_mask END \
                 FROM _fathomdb_vector_chunks WHERE chunk_id=?1",
                params![seed_chunk_id, max_rowids_len, max_bin_len, max_mask_len],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|_| "storage")?;
        let (seed_rc, seed_rowids, seed_bins, seed_mask) = seed_chunk_row.ok_or("unavailable")?;
        if seed_rc <= 0 {
            return Err("unsupported_value_encoding");
        }
        let seed_rc = seed_rc as usize;
        let (Some(seed_rowids), Some(seed_bins), Some(seed_mask)) =
            (seed_rowids, seed_bins, seed_mask)
        else {
            return Err("unsupported_value_encoding");
        };
        validate_chunk_layout(
            seed_rc,
            chunk_rows,
            dimension,
            &seed_rowids,
            &seed_bins,
            &seed_mask,
        )?;
        if seed_slot >= seed_rc || (seed_mask[seed_slot / 8] & (1u8 << (seed_slot % 8))) == 0 {
            return Err("unsupported_value_encoding");
        }
        let slot_rowid =
            i64::from_le_bytes(seed_rowids[seed_slot * 8..(seed_slot + 1) * 8].try_into().unwrap());
        if slot_rowid != rowid {
            return Err("unsupported_value_encoding");
        }
        let seed_bin = seed_bins[seed_slot * bin_bytes..(seed_slot + 1) * bin_bytes].to_vec();

        // Resolve exact compatible kinds for `profile` from `_fathomdb_vector_kinds`.
        let mut compatible_kinds = std::collections::BTreeSet::<String>::new();
        {
            let mut kstmt = c
                .prepare(
                    "SELECT CASE WHEN octet_length(kind)<=4096 THEN kind END \
                     FROM _fathomdb_vector_kinds WHERE profile=?1",
                )
                .map_err(|_| "storage")?;
            let krows = kstmt
                .query_map([&profile], |r| r.get::<_, Option<String>>(0))
                .map_err(|_| "storage")?;
            for krow in krows {
                if let Some(k) = krow.map_err(|_| "storage")? {
                    compatible_kinds.insert(k);
                }
            }
        }

        // Scan `_fathomdb_vector_chunks WHERE scope = ?1` filtered to compatible kinds IN SQL
        // so incompatible chunks never pull chunk BLOBs into RAM.
        let edge_fact_compat: i64 = i64::from(compatible_kinds.contains("edge_fact"));
        let started = std::time::Instant::now();
        let mut chunk_stmt = c
            .prepare(
                "SELECT ch.chunk_id, ch.kind, ch.source_type, ch.row_count, \
                        CASE WHEN octet_length(ch.rowids_blob)<=?2 THEN ch.rowids_blob END, \
                        CASE WHEN octet_length(ch.bin_blob)<=?3 THEN ch.bin_blob END, \
                        CASE WHEN octet_length(ch.active_mask)<=?4 THEN ch.active_mask END, \
                        sq.chunk_id IS NOT NULL, \
                        CASE WHEN sq.sq8_blob IS NULL OR octet_length(sq.sq8_blob)<=?5 THEN sq.sq8_blob END \
                 FROM _fathomdb_vector_chunks ch \
                 LEFT JOIN _fathomdb_vector_chunk_sq8 sq ON sq.chunk_id = ch.chunk_id \
                 WHERE ch.scope = ?1 \
                   AND ((ch.source_type = 'edge_fact' AND ?6 = 1) \
                        OR (ch.source_type != 'edge_fact' \
                            AND EXISTS(SELECT 1 FROM _fathomdb_vector_kinds vk \
                                       WHERE vk.profile = ?7 AND vk.kind = ch.kind))) \
                 ORDER BY ch.chunk_id",
            )
            .map_err(|_| "storage")?;
        let mut chunk_rows_iter = chunk_stmt
            .query(params![
                seed_scope,
                max_rowids_len,
                max_bin_len,
                max_mask_len,
                max_sq8_len,
                edge_fact_compat,
                profile
            ])
            .map_err(|_| "storage")?;

        let mut binary_heap = std::collections::BinaryHeap::<BinaryKey>::new();
        let mut exact_heap = std::collections::BinaryHeap::<ExactKey>::new();
        let mut work = 0usize;
        let mut chunks_scanned = 0usize;
        let mut slots_examined = 0usize;
        let mut visible = 0usize;
        let mut sq8_present_chunks = 0usize;
        let mut partial = false;

        'chunks: while let Some(ch_row) = chunk_rows_iter.next().map_err(|_| "budget_exhausted")? {
            if work >= 100_000 || started.elapsed() >= WORK_TIME {
                partial = true;
                break;
            }
            work += 1;
            let _chunk_id: i64 = ch_row.get(0).map_err(|_| "storage")?;
            let ch_kind: String = ch_row.get(1).map_err(|_| "storage")?;
            let ch_source_type: String = ch_row.get(2).map_err(|_| "storage")?;
            let is_compat = if ch_source_type == "edge_fact" {
                compatible_kinds.contains("edge_fact")
            } else {
                compatible_kinds.contains(&ch_kind)
            };
            if !is_compat {
                continue;
            }
            chunks_scanned += 1;
            let rc_i64: i64 = ch_row.get(3).map_err(|_| "storage")?;
            if rc_i64 <= 0 {
                return Err("unsupported_value_encoding");
            }
            let rc = rc_i64 as usize;
            let rowids_blob: Option<Vec<u8>> = ch_row.get(4).map_err(|_| "storage")?;
            let bin_blob: Option<Vec<u8>> = ch_row.get(5).map_err(|_| "storage")?;
            let active_mask: Option<Vec<u8>> = ch_row.get(6).map_err(|_| "storage")?;
            let has_sq8_row: bool = ch_row.get(7).map_err(|_| "storage")?;
            let sq8_blob: Option<Vec<u8>> = ch_row.get(8).map_err(|_| "storage")?;

            let (Some(rowids_blob), Some(bin_blob), Some(active_mask)) =
                (rowids_blob, bin_blob, active_mask)
            else {
                return Err("unsupported_value_encoding");
            };
            validate_chunk_layout(
                rc,
                chunk_rows,
                dimension,
                &rowids_blob,
                &bin_blob,
                &active_mask,
            )?;

            let sq8_slice: Option<&[u8]> = if has_sq8_row {
                let Some(ref sq) = sq8_blob else {
                    return Err("unsupported_value_encoding");
                };
                if sq.len() != rc.saturating_mul(sq8_stride) {
                    return Err("unsupported_value_encoding");
                }
                sq8_present_chunks += 1;
                Some(sq.as_slice())
            } else {
                None
            };

            let class = if ch_source_type == "edge_fact" { Class::Edge } else { Class::Node };

            for slot in 0..rc {
                if (active_mask[slot / 8] & (1u8 << (slot % 8))) == 0 {
                    continue;
                }
                if work >= 100_000 || started.elapsed() >= WORK_TIME {
                    partial = true;
                    break 'chunks;
                }
                work += 1;
                slots_examined += 1;

                let cand_rowid =
                    i64::from_le_bytes(rowids_blob[slot * 8..(slot + 1) * 8].try_into().unwrap());
                let cand_cursor: Option<i64> = c
                    .prepare_cached("SELECT write_cursor FROM _fathomdb_vector_rows WHERE rowid=?1")
                    .map_err(|_| "storage")?
                    .query_row([cand_rowid], |r| r.get(0))
                    .optional()
                    .map_err(|_| "storage")?;
                let Some(cand_cursor) = cand_cursor else {
                    continue;
                };

                // Enforce D-01 across ALL canonical owners BEFORE ranking!
                let mut origins = Vec::new();
                let mut owner_stmt = c
                    .prepare_cached(&format!(
                        "SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2 LIMIT 3",
                        class.table()
                    ))
                    .map_err(|_| "storage")?;
                let mut owner_rows =
                    owner_stmt.query(params![&seed_scope, cand_cursor]).map_err(|_| "storage")?;
                let mut permitted = true;
                while let Some(owner_row) = owner_rows.next().map_err(|_| "storage")? {
                    if work >= 100_000 || started.elapsed() >= WORK_TIME {
                        partial = true;
                        permitted = false;
                        break;
                    }
                    work += 1;
                    let owner_rowid: i64 = owner_row.get(0).map_err(|_| "storage")?;
                    let revision_rowid: Option<i64> = c
                        .prepare_cached(
                            "SELECT rowid FROM _fathomdb_artifact_revisions \
                             WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                        )
                        .map_err(|_| "storage")?
                        .query_row(params![&seed_scope, class.label(), cand_cursor], |r| r.get(0))
                        .optional()
                        .map_err(|_| "storage")?;
                    let origin =
                        Locator { class, rowid: owner_rowid, cursor: cand_cursor, revision_rowid };
                    let (_, cls) =
                        Self::summary_fields(&c, &origin, &["kind", "logical_id", "source_id"])?;
                    if !self.session.policy.permits(cls) {
                        permitted = false;
                        break;
                    }
                    origins.push(origin);
                }
                if partial {
                    break 'chunks;
                }
                if !permitted || origins.is_empty() {
                    continue;
                }

                let cand_f32_blob: Option<Vec<u8>> = c
                    .prepare_cached(
                        "SELECT CASE WHEN octet_length(embedding)<=262144 THEN embedding END \
                         FROM _fathomdb_vector_f32 WHERE rowid=?1",
                    )
                    .map_err(|_| "storage")?
                    .query_row([cand_rowid], |r| r.get(0))
                    .optional()
                    .map_err(|_| "storage")?
                    .flatten();
                let Some(cand_f32_blob) = cand_f32_blob else {
                    continue;
                };
                components(&cand_f32_blob, dimension)?;
                let exact_l2 = l2_distance_f32_le(&seed_f32_blob, &cand_f32_blob)?;
                let cand_bin = &bin_blob[slot * bin_bytes..(slot + 1) * bin_bytes];
                let hamming = hamming_distance_bytes(&seed_bin, cand_bin);
                let sq8_l2 = if let Some(sq) = sq8_slice {
                    let slot_sq8 = &sq[slot * sq8_stride..(slot + 1) * sq8_stride];
                    let d = l2_distance_sq8_blob(slot_sq8, &seed_f32)
                        .ok_or("unsupported_value_encoding")?;
                    Some(f64::from(d))
                } else {
                    None
                };

                visible += 1;
                let cand = StageCandidate {
                    rowid: cand_rowid,
                    cursor: cand_cursor,
                    hamming,
                    sq8_l2,
                    exact_l2,
                    origins,
                };

                let bk = BinaryKey(cand.clone());
                if binary_heap.len() < shortlist_k {
                    binary_heap.push(bk);
                } else if binary_heap.peek().is_some_and(|w| bk < *w) {
                    binary_heap.pop();
                    binary_heap.push(bk);
                }

                let ek = ExactKey(cand);
                if exact_heap.len() < limit {
                    exact_heap.push(ek);
                } else if exact_heap.peek().is_some_and(|w| ek < *w) {
                    exact_heap.pop();
                    exact_heap.push(ek);
                }
            }
        }
        drop(chunk_rows_iter);
        drop(chunk_stmt);

        let binary_sorted: Vec<StageCandidate> =
            binary_heap.into_sorted_vec().into_iter().map(|b| b.0).collect();
        let exact_sorted: Vec<StageCandidate> =
            exact_heap.into_sorted_vec().into_iter().map(|e| e.0).collect();

        let binary_rank_map: HashMap<i64, usize> =
            binary_sorted.iter().enumerate().map(|(i, s)| (s.rowid, i + 1)).collect();
        let exact_rank_map: HashMap<i64, usize> =
            exact_sorted.iter().enumerate().map(|(i, s)| (s.rowid, i + 1)).collect();

        type MintedOrigins = Result<(Value, Option<(String, Value)>), &'static str>;
        let mut minted_cache: HashMap<(u8, i64), (String, Value)> = HashMap::new();
        let mut mint_origins = |origins: &[Locator]| -> MintedOrigins {
            let mut targets = Vec::with_capacity(origins.len());
            let mut first_target = None;
            for loc in origins {
                let class_tag = match loc.class {
                    Class::Node => 1,
                    Class::Edge => 2,
                    Class::Current => 3,
                    Class::Log => 4,
                };
                let key = (class_tag, loc.rowid);
                let (h, rec) = if let Some(cached) = minted_cache.get(&key) {
                    cached.clone()
                } else {
                    let (rec, cls) = Self::summary(&c, loc, self.session.policy)?;
                    if !self.session.policy.permits(cls) {
                        return Err("refused");
                    }
                    let h = self.mint(loc.clone());
                    minted_cache.insert(key, (h.clone(), rec.clone()));
                    (h, rec)
                };
                if first_target.is_none() {
                    first_target = Some((h.clone(), rec.clone()));
                }
                targets.push(json!({"handle": h, "record": rec}));
            }
            let origin_json = json!({
                "state": if targets.len() == 1 { "exact" } else { "choices" },
                "targets": targets
            });
            Ok((origin_json, first_target))
        };

        type PointMetaEntry = (String, f64, u32, Option<f64>, String, Value);
        let mut exact_in_shortlist = 0usize;
        let mut exact_json = Vec::with_capacity(exact_sorted.len());
        let mut point_meta: HashMap<i64, PointMetaEntry> = HashMap::new();

        for (idx, item) in exact_sorted.iter().enumerate() {
            let exact_rank = idx + 1;
            let bin_rank = binary_rank_map.get(&item.rowid).copied();
            if bin_rank.is_some() {
                exact_in_shortlist += 1;
            }
            let (origin_json, first_target) = mint_origins(&item.origins)?;
            if let Some((h, rec)) = first_target {
                let role = if item.rowid == rowid {
                    "seed"
                } else if bin_rank.is_some() {
                    "both"
                } else {
                    "exact_only"
                };
                point_meta.insert(
                    item.rowid,
                    (role.to_string(), item.exact_l2, item.hamming, item.sq8_l2, h, rec),
                );
            }
            exact_json.push(json!({
                "exact_rank": exact_rank,
                "binary_rank": bin_rank,
                "in_shortlist": bin_rank.is_some(),
                "vector_rowid": item.rowid.to_string(),
                "source_cursor": item.cursor.to_string(),
                "hamming_distance": item.hamming,
                "sq8_l2_distance": item.sq8_l2,
                "exact_l2_distance": item.exact_l2,
                "origin": origin_json,
            }));
        }

        let mut shortlist_json = Vec::with_capacity(binary_sorted.len());
        for (idx, item) in binary_sorted.iter().enumerate() {
            let bin_rank = idx + 1;
            let exact_rank = exact_rank_map.get(&item.rowid).copied();
            let (origin_json, first_target) = mint_origins(&item.origins)?;
            if let std::collections::hash_map::Entry::Vacant(e) = point_meta.entry(item.rowid) {
                if let Some((h, rec)) = first_target {
                    let role = if item.rowid == rowid { "seed" } else { "shortlist_only" };
                    e.insert((role.to_string(), item.exact_l2, item.hamming, item.sq8_l2, h, rec));
                }
            }
            shortlist_json.push(json!({
                "binary_rank": bin_rank,
                "exact_rank": exact_rank,
                "in_exact_top": exact_rank.is_some(),
                "vector_rowid": item.rowid.to_string(),
                "source_cursor": item.cursor.to_string(),
                "hamming_distance": item.hamming,
                "sq8_l2_distance": item.sq8_l2,
                "exact_l2_distance": item.exact_l2,
                "origin": origin_json,
            }));
        }

        // Optional deterministic 2D Gram-PCA projection (capped at N <= 64).
        let projection_json = if include_projection {
            let mut ordered_ids: Vec<i64> = Vec::new();
            let mut seen_ids = std::collections::BTreeSet::<i64>::new();
            if seen_ids.insert(rowid) {
                ordered_ids.push(rowid);
            }
            for item in &exact_sorted {
                if ordered_ids.len() >= 64 {
                    break;
                }
                if seen_ids.insert(item.rowid) {
                    ordered_ids.push(item.rowid);
                }
            }
            for item in &binary_sorted {
                if ordered_ids.len() >= 64 {
                    break;
                }
                if seen_ids.insert(item.rowid) {
                    ordered_ids.push(item.rowid);
                }
            }
            let mut embs: Vec<Vec<f32>> = Vec::with_capacity(ordered_ids.len());
            let mut valid_ids: Vec<i64> = Vec::with_capacity(ordered_ids.len());
            for id in ordered_ids {
                if id == rowid {
                    embs.push(seed_f32.clone());
                    valid_ids.push(id);
                } else if let Some(b) = c
                    .prepare_cached(
                        "SELECT CASE WHEN octet_length(embedding)<=262144 THEN embedding END \
                         FROM _fathomdb_vector_f32 WHERE rowid=?1",
                    )
                    .map_err(|_| "storage")?
                    .query_row([id], |r| r.get::<_, Option<Vec<u8>>>(0))
                    .optional()
                    .map_err(|_| "storage")?
                    .flatten()
                {
                    embs.push(components(&b, dimension)?);
                    valid_ids.push(id);
                }
            }
            match gram_pca_2d(&embs) {
                Ok((coords, ev_ratio)) => {
                    let mut pts = Vec::with_capacity(valid_ids.len());
                    for (id, (x, y)) in valid_ids.into_iter().zip(coords) {
                        if id == rowid {
                            pts.push(json!({
                                "vector_rowid": id.to_string(),
                                "role": "seed",
                                "x": x,
                                "y": y,
                                "exact_l2_distance": 0.0,
                                "hamming_distance": 0,
                                "handle": handle,
                                "record": seed_record,
                            }));
                        } else if let Some((role, ex, ham, sq8, h, rec)) = point_meta.get(&id) {
                            pts.push(json!({
                                "vector_rowid": id.to_string(),
                                "role": role,
                                "x": x,
                                "y": y,
                                "exact_l2_distance": ex,
                                "hamming_distance": ham,
                                "sq8_l2_distance": sq8,
                                "handle": h,
                                "record": rec,
                            }));
                        }
                    }
                    json!({
                        "available": true,
                        "reason": Value::Null,
                        "method": "centered_gram_pca_f64",
                        "point_count": pts.len(),
                        "point_cap": 64,
                        "explained_variance_ratio": ev_ratio,
                        "warning": "2D linear projection — not exact distance, not stored edges",
                        "points": pts,
                    })
                }
                Err(reason) => json!({
                    "available": false,
                    "reason": reason,
                    "method": "centered_gram_pca_f64",
                    "point_count": valid_ids.len(),
                    "point_cap": 64,
                    "explained_variance_ratio": Value::Null,
                    "warning": "2D linear projection — not exact distance, not stored edges",
                    "points": [],
                }),
            }
        } else {
            Value::Null
        };

        let recall_at_limit = if exact_sorted.is_empty() {
            1.0
        } else {
            exact_in_shortlist as f64 / exact_sorted.len() as f64
        };
        let binary_encoding = if has_mean_vec { "mean_centered_sign" } else { "uncentered_sign" };
        let compatible_kinds_list: Vec<String> = compatible_kinds.into_iter().collect();

        Self::lexical_bounded(json!({
            "status": if partial { "partial" } else { "complete" },
            "seed": {
                "vector_rowid": rowid.to_string(),
                "source_cursor": locator.cursor.to_string(),
                "profile": profile,
                "source_type": seed_source_type,
                "dimension": dimension,
                "origin": {"handle": handle, "record": seed_record},
            },
            "binary_shortlist": shortlist_json,
            "exact_neighbors": exact_json,
            "overlap": {
                "exact_top_count": exact_sorted.len(),
                "shortlist_count": binary_sorted.len(),
                "exact_in_shortlist": exact_in_shortlist,
                "recall_at_limit": recall_at_limit,
            },
            "projection": projection_json,
            "request": {
                "handle": handle,
                "vector_rowid": rowid.to_string(),
                "limit": limit,
                "shortlist_k": shortlist_k,
                "include_projection": include_projection,
            },
            "context": Self::finished(context),
            "scope": {
                "engine_scope": seed_scope,
                "profile": profile,
                "compatible_kinds": compatible_kinds_list,
                "quant_mode": quant_mode,
                "binary_encoding": binary_encoding,
                "sq8_encoding": "uncentered_sq8_l2",
                "sq8_present": sq8_present_chunks > 0,
                "chunks_scanned": chunks_scanned,
                "slots_examined": slots_examined,
                "visible_compared": visible,
                "work": work,
                "work_cap": 100_000,
                "partial": partial,
                "policy": self.session.policy,
                "response_byte_cap": RESPONSE,
            }
        }))
    }
}
