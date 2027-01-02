use super::*;
use rusqlite::types::ValueRef;
use std::collections::BTreeMap;

const MAX_DIST_ROWS: usize = 100_000;
const DEFAULT_DIST_ROWS: usize = 10_000;
const MAX_FACET_BUCKETS: usize = 64;
const MAX_PROP_ROWS: usize = 200_000;
const MAX_PROP_KEYS: usize = 256;
const MAX_DISTINCT_STRINGS_PER_KEY: usize = 1_024;
const MAX_PERCENTILE_SAMPLES: usize = 10_000;
const TOP_STRINGS_LIMIT: usize = 10;

fn map_dist_sql_err(err: rusqlite::Error) -> &'static str {
    if err.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
        "budget_exhausted"
    } else {
        "storage"
    }
}

fn format_facet(counts: &BTreeMap<String, u64>) -> Value {
    let mut entries: Vec<(&String, u64)> = counts.iter().map(|(k, &v)| (k, v)).collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let mut buckets = Vec::with_capacity(entries.len().min(MAX_FACET_BUCKETS));
    let mut other_count = 0_u64;
    for (idx, (key, count)) in entries.into_iter().enumerate() {
        if idx < MAX_FACET_BUCKETS {
            buckets.push(json!({"key": key, "count": count}));
        } else {
            other_count = other_count.saturating_add(count);
        }
    }
    json!({
        "buckets": buckets,
        "other_count": other_count,
        "bucket_cap": MAX_FACET_BUCKETS
    })
}

fn percentile_u64(sorted: &[u64], pct: f64) -> Option<u64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = (((sorted.len() - 1) as f64) * pct).round() as usize;
    sorted.get(idx.min(sorted.len() - 1)).copied()
}

fn percentile_f64(sorted: &[f64], pct: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let idx = (((sorted.len() - 1) as f64) * pct).round() as usize;
    sorted.get(idx.min(sorted.len() - 1)).copied()
}

struct PropertyStats {
    present_count: u64,
    string_count: u64,
    integer_count: u64,
    float_count: u64,
    boolean_count: u64,
    bool_true: u64,
    bool_false: u64,
    // (value_prefix, truncated) -> count
    string_counts: BTreeMap<(String, bool), u64>,
    distinct_capped: bool,
    numeric_count: u64,
    all_integers: bool,
    min_i64: Option<i64>,
    max_i64: Option<i64>,
    precision_lossy: bool,
    min_f64: Option<f64>,
    max_f64: Option<f64>,
    numeric_samples: Vec<f64>,
}

impl Default for PropertyStats {
    fn default() -> Self {
        Self {
            present_count: 0,
            string_count: 0,
            integer_count: 0,
            float_count: 0,
            boolean_count: 0,
            bool_true: 0,
            bool_false: 0,
            string_counts: BTreeMap::new(),
            distinct_capped: false,
            numeric_count: 0,
            all_integers: true,
            min_i64: None,
            max_i64: None,
            precision_lossy: false,
            min_f64: None,
            max_f64: None,
            numeric_samples: Vec::new(),
        }
    }
}

impl PropertyStats {
    fn record_string(&mut self, value: String, truncated: bool) {
        self.string_count += 1;
        let key = (value, truncated);
        if let Some(slot) = self.string_counts.get_mut(&key) {
            *slot += 1;
        } else if self.string_counts.len() < MAX_DISTINCT_STRINGS_PER_KEY {
            self.string_counts.insert(key, 1);
        } else {
            self.distinct_capped = true;
        }
    }

    fn record_int(&mut self, i: i64) {
        self.integer_count += 1;
        self.numeric_count += 1;
        if i.unsigned_abs() > (1_u64 << 53) {
            self.precision_lossy = true;
        }
        self.min_i64 = Some(self.min_i64.map_or(i, |cur| cur.min(i)));
        self.max_i64 = Some(self.max_i64.map_or(i, |cur| cur.max(i)));
        let f = normalize_zero(i as f64);
        self.record_numeric_f64(f);
    }

    fn record_float(&mut self, f: f64) {
        self.float_count += 1;
        self.all_integers = false;
        if !f.is_finite() {
            return;
        }
        self.numeric_count += 1;
        let norm = normalize_zero(f);
        self.record_numeric_f64(norm);
    }

    fn record_numeric_f64(&mut self, f: f64) {
        self.min_f64 = Some(match self.min_f64 {
            Some(cur) if cur.total_cmp(&f).is_le() => cur,
            _ => f,
        });
        self.max_f64 = Some(match self.max_f64 {
            Some(cur) if cur.total_cmp(&f).is_ge() => cur,
            _ => f,
        });
        if self.numeric_samples.len() < MAX_PERCENTILE_SAMPLES {
            self.numeric_samples.push(f);
        }
    }

    fn record_bool(&mut self, b: bool) {
        self.boolean_count += 1;
        if b {
            self.bool_true += 1;
        } else {
            self.bool_false += 1;
        }
    }

    fn into_json(mut self, key: &str, visible_rows: u64, properties_partial: bool) -> Value {
        let missing_count: Option<u64> = if properties_partial {
            None
        } else {
            Some(visible_rows.saturating_sub(self.present_count))
        };
        let coverage_ratio: Option<f64> = if properties_partial || visible_rows == 0 {
            None
        } else {
            Some(self.present_count as f64 / visible_rows as f64)
        };

        let mut string_entries: Vec<((String, bool), u64)> =
            self.string_counts.into_iter().collect();
        string_entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0 .0.cmp(&b.0 .0)));
        let top_strings: Vec<Value> = string_entries
            .into_iter()
            .take(TOP_STRINGS_LIMIT)
            .map(|((val, truncated), count)| {
                json!({"value": val, "count": count, "truncated": truncated})
            })
            .collect();

        let numeric = if self.numeric_count > 0 {
            self.numeric_samples.sort_by(f64::total_cmp);
            let p50 = percentile_f64(&self.numeric_samples, 0.5);
            let p50_sampled = self.numeric_count > MAX_PERCENTILE_SAMPLES as u64;
            let exact_int = self.all_integers && self.integer_count > 0 && self.float_count == 0;
            json!({
                "count": self.numeric_count,
                "min": self.min_f64,
                "p50": p50,
                "max": self.max_f64,
                "min_i64": if exact_int { self.min_i64.map(|v| v.to_string()) } else { None },
                "max_i64": if exact_int { self.max_i64.map(|v| v.to_string()) } else { None },
                "precision_lossy": self.precision_lossy,
                "p50_sampled": p50_sampled,
            })
        } else {
            Value::Null
        };

        let boolean = if self.boolean_count > 0 {
            json!({"true_count": self.bool_true, "false_count": self.bool_false})
        } else {
            Value::Null
        };

        json!({
            "key": key,
            "present_count": self.present_count,
            "missing_count": missing_count,
            "coverage_ratio": coverage_ratio,
            "type_counts": {
                "string": self.string_count,
                "integer": self.integer_count,
                "float": self.float_count,
                "boolean": self.boolean_count,
            },
            "top_strings": top_strings,
            "top_strings_mode": if self.distinct_capped { "first_1024_distinct_values" } else { "exact_top_10" },
            "distinct_capped": self.distinct_capped,
            "numeric": numeric,
            "boolean": boolean,
        })
    }
}

fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

impl Reader {
    pub(crate) fn distributions(
        &mut self,
        class: Class,
        scope: Option<&str>,
        kind: Option<&str>,
        property_key: Option<&str>,
        max_rows: Option<usize>,
    ) -> Result<Value, &'static str> {
        if !class.canonical() {
            return Err("unsupported_constraint");
        }
        let max_rows = max_rows.unwrap_or(DEFAULT_DIST_ROWS);
        if !(1..=MAX_DIST_ROWS).contains(&max_rows) {
            return Err("invalid_range");
        }
        if let Some(s) = scope {
            if !crate::session::valid_engine_scope(s) {
                return Err("invalid_range");
            }
        }
        if let Some(k) = kind {
            if k.is_empty() || k.len() > 65536 {
                return Err("invalid_range");
            }
        }
        if let Some(pk) = property_key {
            if !crate::storage::predicates::is_valid_key(pk) {
                return Err("invalid_range");
            }
        }

        let deadline = std::time::Instant::now() + WORK_TIME;
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let policy = self.session.policy;

        let (sql, sql_params): (String, Vec<rusqlite::types::Value>) = match (class, scope, kind) {
            (Class::Node, Some(s), Some(k)) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        state, \
                        CASE WHEN octet_length(row_kind)<=4096 THEN row_kind END, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_nodes \
                 WHERE scope=?1 AND kind=?2 \
                 ORDER BY write_cursor LIMIT ?3"
                    .to_string(),
                vec![
                    rusqlite::types::Value::Text(s.to_string()),
                    rusqlite::types::Value::Text(k.to_string()),
                    rusqlite::types::Value::Integer((max_rows + 1) as i64),
                ],
            ),
            (Class::Node, Some(s), None) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        state, \
                        CASE WHEN octet_length(row_kind)<=4096 THEN row_kind END, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_nodes \
                 INDEXED BY canonical_nodes_scope_cursor_idx \
                 WHERE scope=?1 \
                 ORDER BY write_cursor LIMIT ?2"
                    .to_string(),
                vec![
                    rusqlite::types::Value::Text(s.to_string()),
                    rusqlite::types::Value::Integer((max_rows + 1) as i64),
                ],
            ),
            (Class::Node, None, Some(k)) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        state, \
                        CASE WHEN octet_length(row_kind)<=4096 THEN row_kind END, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_nodes \
                 WHERE kind=?1 \
                 ORDER BY write_cursor LIMIT ?2"
                    .to_string(),
                vec![
                    rusqlite::types::Value::Text(k.to_string()),
                    rusqlite::types::Value::Integer((max_rows + 1) as i64),
                ],
            ),
            (Class::Node, None, None) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        state, \
                        CASE WHEN octet_length(row_kind)<=4096 THEN row_kind END, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_nodes \
                 ORDER BY write_cursor LIMIT ?1"
                    .to_string(),
                vec![rusqlite::types::Value::Integer((max_rows + 1) as i64)],
            ),
            (Class::Edge, Some(s), Some(k)) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        NULL, \
                        NULL, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_edges \
                 WHERE scope=?1 AND kind=?2 \
                 ORDER BY write_cursor LIMIT ?3"
                    .to_string(),
                vec![
                    rusqlite::types::Value::Text(s.to_string()),
                    rusqlite::types::Value::Text(k.to_string()),
                    rusqlite::types::Value::Integer((max_rows + 1) as i64),
                ],
            ),
            (Class::Edge, Some(s), None) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        NULL, \
                        NULL, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_edges \
                 INDEXED BY canonical_edges_scope_cursor_idx \
                 WHERE scope=?1 \
                 ORDER BY write_cursor LIMIT ?2"
                    .to_string(),
                vec![
                    rusqlite::types::Value::Text(s.to_string()),
                    rusqlite::types::Value::Integer((max_rows + 1) as i64),
                ],
            ),
            (Class::Edge, None, Some(k)) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        NULL, \
                        NULL, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_edges \
                 WHERE kind=?1 \
                 ORDER BY write_cursor LIMIT ?2"
                    .to_string(),
                vec![
                    rusqlite::types::Value::Text(k.to_string()),
                    rusqlite::types::Value::Integer((max_rows + 1) as i64),
                ],
            ),
            (Class::Edge, None, None) => (
                "SELECT rowid, write_cursor, scope, \
                        CASE WHEN octet_length(kind)<=4096 THEN kind END, \
                        NULL, \
                        NULL, \
                        superseded_at IS NOT NULL, \
                        COALESCE(octet_length(body), 0) \
                 FROM canonical_edges \
                 ORDER BY write_cursor LIMIT ?1"
                    .to_string(),
                vec![rusqlite::types::Value::Integer((max_rows + 1) as i64)],
            ),
            _ => return Err("unsupported_constraint"),
        };

        let mut stmt = c.prepare(&sql).map_err(map_dist_sql_err)?;
        let mut rows =
            stmt.query(rusqlite::params_from_iter(sql_params.iter())).map_err(map_dist_sql_err)?;

        let mut examined_rows = 0_u64;
        let mut visible_rows = 0_u64;
        let mut withheld_rows = 0_u64;
        let mut rows_capped = false;
        let mut time_capped = false;

        let mut by_kind: BTreeMap<String, u64> = BTreeMap::new();
        let mut oversized_kind_count = 0_u64;
        let mut by_scope: BTreeMap<String, u64> = BTreeMap::new();
        let mut by_state: BTreeMap<String, u64> = BTreeMap::new();
        let mut by_role: BTreeMap<String, u64> = BTreeMap::new();
        let mut lifecycle_current_active = 0_u64;
        let mut lifecycle_superseded = 0_u64;
        let mut lifecycle_inactive_other = 0_u64;

        let mut body_non_empty = 0_u64;
        let mut body_empty = 0_u64;
        let mut body_min: Option<u64> = None;
        let mut body_max: Option<u64> = None;
        let mut body_samples: Vec<u64> = Vec::new();

        let mut visible_cursors: Vec<i64> = Vec::new();

        let summary_cols: &[&str] = &["kind", "scope"];

        while let Some(row) = rows.next().map_err(map_dist_sql_err)? {
            if std::time::Instant::now() >= deadline {
                time_capped = true;
                break;
            }
            if examined_rows as usize >= max_rows {
                rows_capped = true;
                break;
            }
            examined_rows += 1;

            let rowid: i64 = row.get(0).map_err(map_dist_sql_err)?;
            let cursor: i64 = row.get(1).map_err(map_dist_sql_err)?;
            let row_scope: String = row.get(2).map_err(map_dist_sql_err)?;
            let row_kind_str: Option<String> = row.get(3).map_err(map_dist_sql_err)?;
            let row_state: Option<String> = row.get(4).map_err(map_dist_sql_err)?;
            let row_role: Option<String> = row.get(5).map_err(map_dist_sql_err)?;
            let is_superseded: bool = row.get(6).map_err(map_dist_sql_err)?;
            let body_bytes_raw: i64 = row.get(7).map_err(map_dist_sql_err)?;

            let revision_rowid: Option<i64> = c
                .query_row(
                    "SELECT rowid FROM _fathomdb_artifact_revisions \
                     WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                    params![row_scope, class.label(), cursor],
                    |r| r.get(0),
                )
                .optional()
                .map_err(map_dist_sql_err)?;
            let locator = Locator { class, rowid, cursor, revision_rowid };
            let (_, classification) = Self::summary_fields(&c, &locator, summary_cols)?;
            if !policy.permits(classification) {
                withheld_rows += 1;
                continue;
            }

            visible_rows += 1;
            visible_cursors.push(cursor);

            if let Some(kind_bucket) = row_kind_str {
                *by_kind.entry(kind_bucket).or_insert(0) += 1;
            } else {
                oversized_kind_count += 1;
            }
            *by_scope.entry(row_scope).or_insert(0) += 1;
            if class == Class::Node {
                *by_state.entry(row_state.unwrap_or_else(|| "<null>".to_string())).or_insert(0) +=
                    1;
                *by_role.entry(row_role.unwrap_or_else(|| "<null>".to_string())).or_insert(0) += 1;
            }

            if is_superseded {
                lifecycle_superseded += 1;
            } else if classification.inactive {
                lifecycle_inactive_other += 1;
            } else {
                lifecycle_current_active += 1;
            }

            let body_bytes = body_bytes_raw.max(0) as u64;
            if body_bytes == 0 {
                body_empty += 1;
            } else {
                body_non_empty += 1;
                body_min = Some(body_min.map_or(body_bytes, |m| m.min(body_bytes)));
                body_max = Some(body_max.map_or(body_bytes, |m| m.max(body_bytes)));
                if body_samples.len() < MAX_PERCENTILE_SAMPLES {
                    body_samples.push(body_bytes);
                }
            }
        }
        drop(rows);
        drop(stmt);

        // Scan `canonical_property_values` (`WITHOUT ROWID` — strictly bounded SQL, never `blob_open`).
        let mut prop_stats: BTreeMap<String, PropertyStats> = BTreeMap::new();
        let mut keys_capped = false;
        let mut properties_partial = false;
        let mut prop_rows_scanned = 0_u64;
        let mut rows_with_properties_scanned = 0_u64;
        let entity_class_str = class.label();

        let prop_sql = if property_key.is_some() {
            "SELECT CASE WHEN octet_length(attr_name)<=4096 THEN attr_name END, \
                    value_type, \
                    octet_length(text_val), \
                    substr(CAST(text_val AS BLOB), 1, 128), \
                    num_val, \
                    bool_val \
             FROM canonical_property_values \
             WHERE entity_class=?1 AND write_cursor=?2 AND attr_name=?3"
        } else {
            "SELECT CASE WHEN octet_length(attr_name)<=4096 THEN attr_name END, \
                    value_type, \
                    octet_length(text_val), \
                    substr(CAST(text_val AS BLOB), 1, 128), \
                    num_val, \
                    bool_val \
             FROM canonical_property_values \
             WHERE entity_class=?1 AND write_cursor=?2"
        };

        let mut prop_stmt = c.prepare(prop_sql).map_err(map_dist_sql_err)?;
        for &cursor in &visible_cursors {
            if std::time::Instant::now() >= deadline {
                time_capped = true;
                properties_partial = true;
                break;
            }
            if prop_rows_scanned as usize >= MAX_PROP_ROWS {
                properties_partial = true;
                break;
            }
            let mut prows = if let Some(pk) = property_key {
                prop_stmt.query(params![entity_class_str, cursor, pk]).map_err(map_dist_sql_err)?
            } else {
                prop_stmt.query(params![entity_class_str, cursor]).map_err(map_dist_sql_err)?
            };
            let mut row_interrupted = false;
            while let Some(prow) = prows.next().map_err(map_dist_sql_err)? {
                if std::time::Instant::now() >= deadline {
                    time_capped = true;
                    properties_partial = true;
                    row_interrupted = true;
                    break;
                }
                if prop_rows_scanned as usize >= MAX_PROP_ROWS {
                    properties_partial = true;
                    row_interrupted = true;
                    break;
                }
                prop_rows_scanned += 1;

                let attr_name: Option<String> = prow.get(0).map_err(map_dist_sql_err)?;
                let Some(attr_name) = attr_name else {
                    continue;
                };
                if !prop_stats.contains_key(&attr_name) && prop_stats.len() >= MAX_PROP_KEYS {
                    keys_capped = true;
                    continue;
                }
                let entry = prop_stats.entry(attr_name).or_default();
                entry.present_count += 1;

                let value_type: String = prow.get(1).map_err(map_dist_sql_err)?;
                match value_type.as_str() {
                    "string" => {
                        let total_len: i64 =
                            prow.get::<_, Option<i64>>(2).map_err(map_dist_sql_err)?.unwrap_or(0);
                        let prefix_blob: Vec<u8> = prow
                            .get::<_, Option<Vec<u8>>>(3)
                            .map_err(map_dist_sql_err)?
                            .unwrap_or_default();
                        let (text, decoded_n) = utf8_prefix(&prefix_blob, 128)?;
                        let truncated = total_len.max(0) as usize > decoded_n;
                        entry.record_string(text, truncated);
                    }
                    "integer" => {
                        if let ValueRef::Integer(i) = prow.get_ref(4).map_err(map_dist_sql_err)? {
                            entry.record_int(i);
                        }
                    }
                    "float" => match prow.get_ref(4).map_err(map_dist_sql_err)? {
                        ValueRef::Real(f) => entry.record_float(f),
                        ValueRef::Integer(i) => entry.record_float(i as f64),
                        _ => {}
                    },
                    "boolean" => {
                        if let Some(b) = prow.get::<_, Option<i64>>(5).map_err(map_dist_sql_err)? {
                            entry.record_bool(b != 0);
                        }
                    }
                    _ => {}
                }
            }
            if row_interrupted {
                break;
            }
            rows_with_properties_scanned += 1;
        }
        drop(prop_stmt);

        body_samples.sort_unstable();
        let body_p50 = percentile_u64(&body_samples, 0.5);
        let body_p95 = percentile_u64(&body_samples, 0.95);
        let percentiles_sampled = body_non_empty > MAX_PERCENTILE_SAMPLES as u64;

        let properties_json: Vec<Value> = prop_stats
            .into_iter()
            .map(|(k, stats)| stats.into_json(&k, visible_rows, properties_partial))
            .collect();

        let partial = rows_capped || time_capped || properties_partial;
        let coverage = if rows_capped || time_capped { "sampled_prefix" } else { "exhaustive" };

        Self::lexical_bounded(json!({
            "status": if partial { "partial" } else { "complete" },
            "facets": {
                "by_kind": format_facet(&by_kind),
                "by_scope": format_facet(&by_scope),
                "by_state": if class == Class::Node { format_facet(&by_state) } else { Value::Null },
                "by_role": if class == Class::Node { format_facet(&by_role) } else { Value::Null },
                "by_lifecycle": {
                    "current_active": lifecycle_current_active,
                    "superseded": lifecycle_superseded,
                    "inactive_other": lifecycle_inactive_other,
                }
            },
            "body_bytes_summary": {
                "non_empty_count": body_non_empty,
                "empty_count": body_empty,
                "min": body_min,
                "p50": body_p50,
                "p95": body_p95,
                "max": body_max,
                "percentiles_sampled": percentiles_sampled,
            },
            "properties": properties_json,
            "request": {
                "class": class,
                "scope": scope,
                "kind": kind,
                "property_key": property_key,
                "max_rows": max_rows,
            },
            "context": Self::finished(context),
            "scope": {
                "property_source": "projected_filterable_canonical_property_values_only",
                "coverage": coverage,
                "examined_rows": examined_rows,
                "visible_rows": visible_rows,
                "withheld_rows": withheld_rows,
                "oversized_kind_count": oversized_kind_count,
                "rows_with_properties_scanned": rows_with_properties_scanned,
                "property_rows_scanned": prop_rows_scanned,
                "property_row_cap": MAX_PROP_ROWS,
                "property_key_cap": MAX_PROP_KEYS,
                "keys_capped": keys_capped,
                "properties_partial": properties_partial,
                "rows_capped": rows_capped,
                "time_capped": time_capped,
                "policy": self.session.policy,
                "response_byte_cap": RESPONSE,
            }
        }))
    }
}
