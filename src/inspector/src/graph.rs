use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Direction {
    Incoming,
    Outgoing,
    Both,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum AsOf {
    #[default]
    Current,
    WriteCursor(u64),
    EpochMs(i64),
}
impl AsOf {
    pub(crate) fn parse(
        write_cursor: Option<&str>,
        epoch_ms: Option<&str>,
    ) -> Result<Self, &'static str> {
        match (write_cursor, epoch_ms) {
            (None, None) => Ok(Self::Current),
            (Some(_), Some(_)) => Err("invalid_as_of"),
            (Some(raw), None) => {
                if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("invalid_as_of");
                }
                let parsed = raw.parse::<u64>().map_err(|_| "invalid_as_of")?;
                if parsed.to_string() != raw {
                    return Err("invalid_as_of");
                }
                Ok(Self::WriteCursor(parsed))
            }
            (None, Some(raw)) => {
                if raw.is_empty() {
                    return Err("invalid_as_of");
                }
                let parsed = raw.parse::<i64>().map_err(|_| "invalid_as_of")?;
                if parsed.to_string() != raw {
                    return Err("invalid_as_of");
                }
                Ok(Self::EpochMs(parsed))
            }
        }
    }
}
fn as_of_sql_i64(cursor: u64) -> i64 {
    i64::try_from(cursor).unwrap_or(i64::MAX)
}
fn as_of_metadata(as_of: AsOf, resolved: Option<u64>) -> Value {
    match as_of {
        AsOf::Current => json!({
            "mode": "current",
            "requested_as_of_write_cursor": Value::Null,
            "requested_as_of_epoch_ms": Value::Null,
            "resolved_as_of_write_cursor": Value::Null,
        }),
        AsOf::WriteCursor(cursor) => json!({
            "mode": "write_cursor",
            "requested_as_of_write_cursor": cursor.to_string(),
            "requested_as_of_epoch_ms": Value::Null,
            "resolved_as_of_write_cursor": resolved.unwrap_or(cursor).to_string(),
        }),
        AsOf::EpochMs(epoch_ms) => json!({
            "mode": "epoch_ms",
            "requested_as_of_write_cursor": Value::Null,
            "requested_as_of_epoch_ms": epoch_ms.to_string(),
            "resolved_as_of_write_cursor": resolved.unwrap_or(0).to_string(),
        }),
    }
}
fn property_map_json(map: Option<&fathomdb_engine::PropertyMap>) -> Result<Value, &'static str> {
    let Some(map) = map else {
        return Ok(Value::Null);
    };
    let mut object = serde_json::Map::new();
    for (k, v) in map {
        let val = match v {
            fathomdb_engine::PropertyValue::String(s) => {
                let (prefix, _) = utf8_prefix(s.as_bytes(), 4096)?;
                json!(prefix)
            }
            fathomdb_engine::PropertyValue::Int(i) => json!(i.to_string()),
            fathomdb_engine::PropertyValue::Float(f) => {
                if !f.is_finite() {
                    return Err("unsupported_value_encoding");
                }
                json!(f)
            }
            fathomdb_engine::PropertyValue::Bool(b) => json!(b),
        };
        let (key_prefix, _) = utf8_prefix(k.as_bytes(), 4096)?;
        object.insert(key_prefix, val);
    }
    Ok(Value::Object(object))
}
struct Budget {
    work: usize,
    bytes: usize,
    partial: bool,
    incident: usize,
    scanned: usize,
}
impl Budget {
    fn new() -> Self {
        Self { work: 1000, bytes: 16384, partial: false, incident: 0, scanned: 0 }
    }
    fn charge(&mut self) -> bool {
        if self.work == 0 {
            self.partial = true;
            false
        } else {
            self.work -= 1;
            true
        }
    }
    fn include(&mut self, value: &Value, count: usize) -> bool {
        let size = serde_json::to_vec(value).unwrap().len() + 128;
        if count >= 200 || self.bytes + size > RESPONSE - 16384 {
            self.partial = true;
            return false;
        }
        self.bytes += size;
        true
    }
}
fn key(locator: &Locator) -> String {
    format!("{}:{}", locator.class.label(), locator.cursor)
}
impl Reader {
    fn graph_locator(
        c: &crate::session::ReadConnection,
        class: Class,
        scope: &str,
        rowid: i64,
        cursor: i64,
    ) -> Result<Locator, &'static str> {
        let revision_rowid = c
            .query_row(
                "SELECT rowid FROM _fathomdb_artifact_revisions WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                params![scope, class.label(), cursor],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "storage")?;
        Ok(Locator { class, rowid, cursor, revision_rowid })
    }
    fn graph_text(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        field: &str,
    ) -> Result<Option<String>, &'static str> {
        let column = crate::window::Column::open(c, locator.class.table(), field, locator.rowid)?;
        if column.len().is_some_and(|n| n > 65536) {
            return Err("budget_exhausted");
        }
        column
            .read(0, 65536)?
            .map(|v| String::from_utf8(v).map_err(|_| "unsupported_value_encoding"))
            .transpose()
    }
    fn graph_record(
        &mut self,
        c: &crate::session::ReadConnection,
        locator: &Locator,
        budget: &mut Budget,
    ) -> Result<Option<Value>, &'static str> {
        let mut ignored_truncated = false;
        self.graph_record_checked(c, locator, budget, &mut ignored_truncated)
    }
    fn graph_record_checked(
        &mut self,
        c: &crate::session::ReadConnection,
        locator: &Locator,
        budget: &mut Budget,
        page_truncated: &mut bool,
    ) -> Result<Option<Value>, &'static str> {
        if budget.work == 0 {
            budget.partial = true;
            *page_truncated = true;
            return Ok(None);
        }
        let (mut record, classification) = match Self::summary_fields_budget(
            c,
            locator,
            locator.class.fields(),
            Some(self.session.policy),
            &mut budget.work,
        ) {
            Ok(v) => v,
            Err("budget_exhausted" | "unknown_classification") => {
                budget.partial = true;
                *page_truncated = true;
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        if !self.session.policy.permits(classification) {
            budget.partial = true;
            return Ok(None);
        }
        record["key"] = json!(key(locator));
        record["handle"] = json!(self.mint(locator.clone()));
        Ok(Some(record))
    }
    // Current-mode stored adjacency collects all retained revisions for each
    // endpoint across history; one explicit scan bounds work and leaves
    // cardinality unknown when coverage is incomplete.
    fn graph_scan(
        c: &crate::session::ReadConnection,
        class: Class,
        scope: &str,
        identities: &BTreeSet<String>,
        budget: &mut Budget,
    ) -> Result<(Vec<Locator>, bool), &'static str> {
        let deadline = std::time::Instant::now() + WORK_TIME;
        let mut statement = c
            .prepare(&format!(
                "SELECT rowid,write_cursor,octet_length(logical_id),CASE WHEN octet_length(logical_id)<=65536 THEN logical_id END FROM {} WHERE scope=?1 ORDER BY rowid LIMIT 100001",
                class.table()
            ))
            .map_err(|_| "storage")?;
        let mut rows = statement.query([scope]).map_err(|_| "storage")?;
        let mut keys = 0usize;
        let mut targets = vec![];
        let mut complete = true;
        while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
            if budget.scanned == 100000 || std::time::Instant::now() >= deadline {
                complete = false;
                break;
            }
            budget.scanned += 1;
            let size: Option<usize> = row.get(2).map_err(|_| "storage")?;
            keys = keys.saturating_add(size.unwrap_or(0));
            if keys > 16 * 1024 * 1024 || size.is_some_and(|n| n > 65536) {
                complete = false;
                break;
            }
            let id: Option<String> = row.get(3).map_err(|_| "storage")?;
            if id.as_ref().is_some_and(|id| identities.contains(id)) {
                if targets.len() == 200 {
                    complete = false;
                    break;
                }
                targets.push(Self::graph_locator(
                    c,
                    class,
                    scope,
                    row.get(0).map_err(|_| "storage")?,
                    row.get(1).map_err(|_| "storage")?,
                )?);
            }
        }
        budget.partial |= !complete;
        Ok((targets, complete))
    }
    fn resolve_as_of_cursor(
        c: &crate::session::ReadConnection,
        as_of: AsOf,
    ) -> Result<Option<u64>, &'static str> {
        match as_of {
            AsOf::Current => Ok(None),
            AsOf::WriteCursor(cursor) => Ok(Some(cursor)),
            AsOf::EpochMs(epoch_ms) => {
                let resolved = c
                    .query_row(
                        "SELECT write_cursor FROM _fathomdb_commit_timestamps WHERE committed_at_ms <= ?1 ORDER BY committed_at_ms DESC, write_cursor DESC LIMIT 1",
                        [epoch_ms],
                        |row| row.get::<_, i64>(0),
                    )
                    .optional()
                    .map_err(|_| "storage")?
                    .and_then(|v| u64::try_from(v).ok())
                    .unwrap_or(0);
                Ok(Some(resolved))
            }
        }
    }
    fn historical_node_at(
        c: &crate::session::ReadConnection,
        scope: &str,
        logical_id: &str,
        cursor_sql: i64,
    ) -> Result<Option<Locator>, &'static str> {
        let row: Option<(i64, i64)> = c
            .query_row(
                "SELECT rowid,write_cursor FROM canonical_nodes \
                 WHERE scope=?1 AND logical_id=?2 AND superseded_at IS NULL AND write_cursor<=?3 \
                 UNION ALL \
                 SELECT rowid,write_cursor FROM canonical_nodes \
                 WHERE scope=?1 AND logical_id=?2 AND superseded_at IS NOT NULL AND superseded_at>?3 AND write_cursor<=?3 \
                 ORDER BY write_cursor DESC LIMIT 1",
                params![scope, logical_id, cursor_sql],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|_| "storage")?;
        row.map(|(rowid, write_cursor)| {
            Self::graph_locator(c, Class::Node, scope, rowid, write_cursor)
        })
        .transpose()
    }
    fn edge_alive_at(
        c: &crate::session::ReadConnection,
        locator: &Locator,
        cursor_sql: i64,
    ) -> Result<bool, &'static str> {
        if locator.cursor > cursor_sql {
            return Ok(false);
        }
        let sup: Option<i64> = c
            .query_row(
                "SELECT superseded_at FROM canonical_edges WHERE rowid=?1 AND write_cursor=?2",
                params![locator.rowid, locator.cursor],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "storage")?
            .flatten();
        Ok(sup.is_none_or(|s| s > cursor_sql))
    }
    #[allow(dead_code)]
    pub(crate) fn graph(
        &mut self,
        handle: &str,
        direction: Direction,
        kind: Option<String>,
        depth: usize,
        expanded: Vec<String>,
    ) -> Result<Value, &'static str> {
        self.graph_as_of(handle, direction, kind, depth, expanded, AsOf::Current)
    }
    pub(crate) fn graph_as_of(
        &mut self,
        handle: &str,
        direction: Direction,
        kind: Option<String>,
        depth: usize,
        expanded: Vec<String>,
        as_of: AsOf,
    ) -> Result<Value, &'static str> {
        if !(1..=3).contains(&depth)
            || expanded.len() > 100
            || kind.as_ref().is_some_and(|s| s.len() > 65536)
        {
            return Err("invalid_range");
        }
        let root = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        if !root.class.canonical() {
            return Err("unsupported_constraint");
        }
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let resolved_cursor = Self::resolve_as_of_cursor(&c, as_of)?;
        let as_of_meta = as_of_metadata(as_of, resolved_cursor);
        let mut budget = Budget::new();
        let (_, policy) =
            Self::summary_fields_budget(&c, &root, root.class.fields(), None, &mut budget.work)?;
        if !self.session.policy.permits(policy) {
            return Err("refused");
        }
        let scope = Self::graph_text(&c, &root, "scope")?.unwrap_or_default();
        let mut expansions = BTreeSet::new();
        let mut expansion_locations = BTreeMap::new();
        for h in expanded {
            let l = self.handles.get(&h).ok_or("reference_expired")?;
            if l.class != Class::Node {
                return Err("unsupported_constraint");
            }
            let (_, policy) =
                Self::summary_fields_budget(&c, l, l.class.fields(), None, &mut budget.work)?;
            if !self.session.policy.permits(policy) {
                return Err("refused");
            }
            let anchor_scope = Self::graph_text(&c, l, "scope")?.unwrap_or_default();
            if anchor_scope != scope {
                return Err("unsupported_constraint");
            }
            if let Some(id) = Self::graph_text(&c, l, "logical_id")? {
                expansions.insert(id.clone());
                expansion_locations.insert(key(l), (l.clone(), h, id));
            }
        }
        let mut edges: BTreeMap<String, (Value, String, String)> = BTreeMap::new();
        let mut nodes = BTreeMap::new();
        let mut exact_ids = BTreeMap::new();
        let mut identities = BTreeSet::new();
        let mut frontier = VecDeque::new();
        let mut seed_key = key(&root);
        let mut seed_handle = handle.to_string();
        if let Some(cursor) = resolved_cursor {
            let cursor_sql = as_of_sql_i64(cursor);
            if root.class == Class::Node {
                if let Some(id) = Self::graph_text(&c, &root, "logical_id")? {
                    if let Some(hist) = Self::historical_node_at(&c, &scope, &id, cursor_sql)? {
                        if let Some(mut record) = self.graph_record(&c, &hist, &mut budget)? {
                            if hist.rowid == root.rowid && hist.cursor == root.cursor {
                                record["handle"] = json!(handle);
                            } else if let Some(h) = record["handle"].as_str() {
                                seed_handle = h.to_string();
                            }
                            seed_key = key(&hist);
                            budget.include(&record, 0);
                            identities.insert(id.clone());
                            exact_ids.insert(seed_key.clone(), id.clone());
                            frontier.push_back((id, 0));
                            nodes.insert(seed_key.clone(), record);
                        }
                    }
                } else if root.cursor <= cursor_sql {
                    let sup: Option<i64> = c
                        .query_row(
                            "SELECT superseded_at FROM canonical_nodes WHERE rowid=?1 AND write_cursor=?2",
                            params![root.rowid, root.cursor],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(|_| "storage")?
                        .flatten();
                    if sup.is_none_or(|s| s > cursor_sql) {
                        if let Some(mut record) = self.graph_record(&c, &root, &mut budget)? {
                            record["handle"] = json!(handle);
                            budget.include(&record, 0);
                            nodes.insert(key(&root), record);
                        }
                    }
                }
            } else if Self::edge_alive_at(&c, &root, cursor_sql)? {
                if let Some(record) = self.graph_record(&c, &root, &mut budget)? {
                    let from = Self::graph_text(&c, &root, "from_id")?.ok_or("unavailable")?;
                    let to = Self::graph_text(&c, &root, "to_id")?.ok_or("unavailable")?;
                    identities.extend([from.clone(), to.clone()]);
                    frontier.extend([(from.clone(), 0), (to.clone(), 0)]);
                    budget.include(&record, 0);
                    edges.insert(key(&root), (record, from, to));
                }
            }
            for (_, (locator, owner_handle, id)) in expansion_locations {
                let Some(hist) = Self::historical_node_at(&c, &scope, &id, cursor_sql)? else {
                    continue;
                };
                let hk = key(&hist);
                if nodes.contains_key(&hk) {
                    identities.insert(id.clone());
                    frontier.push_back((id, 0));
                    continue;
                }
                let Some(mut record) = self.graph_record(&c, &hist, &mut budget)? else {
                    continue;
                };
                if hist.rowid == locator.rowid && hist.cursor == locator.cursor {
                    record["handle"] = json!(owner_handle);
                }
                if !budget.include(&record, nodes.len() + edges.len()) {
                    return Err("budget_exhausted");
                }
                identities.insert(id.clone());
                frontier.push_back((id.clone(), 0));
                exact_ids.insert(hk.clone(), id);
                nodes.insert(hk, record);
            }
        } else {
            if root.class == Class::Node {
                if let Some(id) = Self::graph_text(&c, &root, "logical_id")? {
                    identities.insert(id.clone());
                    exact_ids.insert(key(&root), id.clone());
                    frontier.push_back((id, 0));
                }
                let mut record = self.graph_record(&c, &root, &mut budget)?.ok_or("refused")?;
                record["handle"] = json!(handle);
                budget.include(&record, 0);
                nodes.insert(key(&root), record);
            } else {
                let record = self.graph_record(&c, &root, &mut budget)?.ok_or("refused")?;
                let from = Self::graph_text(&c, &root, "from_id")?.ok_or("unavailable")?;
                let to = Self::graph_text(&c, &root, "to_id")?.ok_or("unavailable")?;
                identities.extend([from.clone(), to.clone()]);
                frontier.extend([(from.clone(), 0), (to.clone(), 0)]);
                budget.include(&record, 0);
                edges.insert(key(&root), (record, from, to));
            }
            // Explicitly selected expansion anchors consume the same response budget before edges.
            for (k, (locator, owner_handle, id)) in expansion_locations {
                identities.insert(id.clone());
                frontier.push_back((id.clone(), 0));
                if nodes.contains_key(&k) {
                    continue;
                }
                let mut record = self.graph_record(&c, &locator, &mut budget)?.ok_or("refused")?;
                record["handle"] = json!(owner_handle);
                if !budget.include(&record, nodes.len() + edges.len()) {
                    return Err("budget_exhausted");
                }
                exact_ids.insert(k.clone(), id);
                nodes.insert(k, record);
            }
        }
        let deadline = std::time::Instant::now() + WORK_TIME;
        let mut visited = BTreeSet::new();
        while let Some((id, hop)) = frontier.pop_front() {
            if hop >= depth || !expansions.contains(&id) || !visited.insert(id.clone()) {
                continue;
            }
            for column in match direction {
                Direction::Incoming => vec!["to_id"],
                Direction::Outgoing => vec!["from_id"],
                Direction::Both => vec!["from_id", "to_id"],
            } {
                let mut edge_candidates = vec![];
                if let Some(cursor) = resolved_cursor {
                    let cursor_sql = as_of_sql_i64(cursor);
                    let (active_idx, sup_idx) = if column == "from_id" {
                        (
                            "canonical_edges_scope_from_active_idx",
                            "canonical_edges_scope_from_sup_kind_idx",
                        )
                    } else {
                        (
                            "canonical_edges_scope_to_active_idx",
                            "canonical_edges_scope_to_sup_kind_idx",
                        )
                    };
                    let sql = format!(
                        "SELECT rowid,write_cursor FROM canonical_edges INDEXED BY {active_idx} \
                         WHERE scope=?1 AND {column}=?2 AND superseded_at IS NULL AND write_cursor<=?3 \
                         UNION ALL \
                         SELECT rowid,write_cursor FROM canonical_edges INDEXED BY {sup_idx} \
                         WHERE scope=?1 AND {column}=?2 AND superseded_at IS NOT NULL AND superseded_at>?3 AND write_cursor<=?3 \
                         ORDER BY rowid LIMIT ?4"
                    );
                    let mut statement = c.prepare(&sql).map_err(|_| "storage")?;
                    let mut rows = statement
                        .query(params![scope, id, cursor_sql, budget.work])
                        .map_err(|_| "storage")?;
                    while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                        edge_candidates.push((
                            row.get::<_, i64>(0).map_err(|_| "storage")?,
                            row.get::<_, i64>(1).map_err(|_| "storage")?,
                        ));
                    }
                } else {
                    let sql = if self.session.policy.no_show_inactive {
                        let idx = if column == "from_id" {
                            "canonical_edges_scope_from_active_idx"
                        } else {
                            "canonical_edges_scope_to_active_idx"
                        };
                        format!(
                            "SELECT rowid,write_cursor FROM canonical_edges INDEXED BY {idx} \
                             WHERE scope=?1 AND {column}=?2 AND superseded_at IS NULL ORDER BY rowid LIMIT ?3"
                        )
                    } else {
                        let (active_idx, sup_idx) = if column == "from_id" {
                            (
                                "canonical_edges_scope_from_active_idx",
                                "canonical_edges_scope_from_sup_kind_idx",
                            )
                        } else {
                            (
                                "canonical_edges_scope_to_active_idx",
                                "canonical_edges_scope_to_sup_kind_idx",
                            )
                        };
                        format!(
                            "SELECT rowid,write_cursor FROM canonical_edges INDEXED BY {active_idx} \
                             WHERE scope=?1 AND {column}=?2 AND superseded_at IS NULL \
                             UNION ALL \
                             SELECT rowid,write_cursor FROM canonical_edges INDEXED BY {sup_idx} \
                             WHERE scope=?1 AND {column}=?2 AND superseded_at IS NOT NULL \
                             ORDER BY rowid LIMIT ?3"
                        )
                    };
                    let mut statement = c.prepare(&sql).map_err(|_| "storage")?;
                    let mut rows =
                        statement.query(params![scope, id, budget.work]).map_err(|_| "storage")?;
                    while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                        edge_candidates.push((
                            row.get::<_, i64>(0).map_err(|_| "storage")?,
                            row.get::<_, i64>(1).map_err(|_| "storage")?,
                        ));
                    }
                }
                for (rowid, write_cursor) in edge_candidates {
                    if std::time::Instant::now() >= deadline || !budget.charge() {
                        budget.partial = true;
                        break;
                    }
                    budget.incident += 1;
                    let locator =
                        Self::graph_locator(&c, Class::Edge, &scope, rowid, write_cursor)?;
                    if edges.contains_key(&key(&locator)) {
                        continue;
                    }
                    if let Some(filter) = kind.as_deref() {
                        if Self::graph_text(&c, &locator, "kind")?.as_deref() != Some(filter) {
                            continue;
                        }
                    }
                    let Some(record) = self.graph_record(&c, &locator, &mut budget)? else {
                        continue;
                    };
                    let from = Self::graph_text(&c, &locator, "from_id")?.ok_or("unavailable")?;
                    let to = Self::graph_text(&c, &locator, "to_id")?.ok_or("unavailable")?;
                    if !budget.include(&record, nodes.len() + edges.len()) {
                        break;
                    }
                    identities.extend([from.clone(), to.clone()]);
                    if matches!(direction, Direction::Outgoing | Direction::Both) && from == id {
                        frontier.push_back((to.clone(), hop + 1));
                    }
                    if matches!(direction, Direction::Incoming | Direction::Both) && to == id {
                        frontier.push_back((from.clone(), hop + 1));
                    }
                    edges.insert(key(&locator), (record, from, to));
                }
                if budget.work == 0 || nodes.len() + edges.len() >= 200 {
                    budget.partial = true;
                    break;
                }
            }
            if budget.work == 0 || nodes.len() + edges.len() >= 200 {
                budget.partial = true;
                break;
            }
        }
        let mut resolved = true;
        if let Some(cursor) = resolved_cursor {
            let cursor_sql = as_of_sql_i64(cursor);
            for id in &identities {
                if std::time::Instant::now() >= deadline {
                    resolved = false;
                    budget.partial = true;
                    break;
                }
                let Some(locator) = Self::historical_node_at(&c, &scope, id, cursor_sql)? else {
                    continue;
                };
                if nodes.contains_key(&key(&locator)) {
                    continue;
                }
                if let Some(record) = self.graph_record(&c, &locator, &mut budget)? {
                    if !budget.include(&record, nodes.len() + edges.len()) {
                        resolved = false;
                        break;
                    }
                    exact_ids.insert(key(&locator), id.clone());
                    nodes.insert(key(&locator), record);
                } else {
                    resolved = false;
                }
            }
        } else {
            let (candidates, complete) =
                Self::graph_scan(&c, Class::Node, &scope, &identities, &mut budget)?;
            resolved = complete;
            for locator in candidates {
                if nodes.contains_key(&key(&locator)) {
                    continue;
                }
                if let Some(record) = self.graph_record(&c, &locator, &mut budget)? {
                    if !budget.include(&record, nodes.len() + edges.len()) {
                        resolved = false;
                        break;
                    }
                    if let Some(id) = Self::graph_text(&c, &locator, "logical_id")? {
                        exact_ids.insert(key(&locator), id);
                    }
                    nodes.insert(key(&locator), record);
                } else {
                    resolved = false;
                }
            }
        }
        let endpoint_meaning = if resolved_cursor.is_some() {
            "logical_endpoint; resolved_as_of_write_cursor"
        } else {
            "logical_endpoint; observed_retained_candidates_not_historical_membership"
        };
        let mut endpoints = BTreeMap::new();
        for id in identities {
            let targets = exact_ids
                .iter()
                .filter(|(key, exact)| **exact == id && nodes.contains_key(*key))
                .map(|(key, _)| json!(key))
                .collect::<Vec<_>>();
            let resolution = if !resolved {
                "unknown"
            } else {
                match targets.len() {
                    0 => "zero",
                    1 => "one",
                    _ => "many",
                }
            };
            let (preview, _) = utf8_prefix(id.as_bytes(), 4096)?;
            endpoints.insert(id.clone(),json!({"key":format!("endpoint:{}",endpoints.len()),"identity":preview,"identity_complete":id.len()<=4096,"resolution":resolution,"targets":targets,"meaning":endpoint_meaning}));
        }
        let mut output = vec![];
        for (_, (mut edge, from, to)) in edges {
            edge["from"] = endpoints[&from].clone();
            edge["to"] = endpoints[&to].clone();
            output.push(edge);
        }
        let mut result = json!({"status":if budget.partial{"partial"}else{"complete"},"nodes":nodes.into_values().collect::<Vec<_>>(),"edges":output,"seed":{"handle":seed_handle,"key":seed_key},"query_context":{"route":"stored_adjacency","as_of":as_of_meta},"context":Self::finished(context),"scope":{"route":"stored_adjacency","direction":direction,"kind":kind,"depth":depth,"as_of":as_of_meta,"depth_origin":"each_explicit_expansion_anchor","examined_links":budget.incident,"work_units":1000-budget.work,"examined_canonical_rows":budget.scanned,"object_cap":200,"examined_link_cap":1000,"row_cap":100000,"key_byte_cap":16*1024*1024,"response_byte_cap":RESPONSE,"layout":"presentation_only","absence_cause":"undetermined","endpoint_resolution_complete":resolved,"policy":self.session.policy}});
        while serde_json::to_vec(&result).map_err(|_| "storage")?.len() > RESPONSE {
            result["status"] = json!("partial");
            result["scope"]["endpoint_resolution_complete"] = json!(false);
            if let Some(edge) = result["edges"].as_array_mut().and_then(|v| v.pop()) {
                let _ = edge;
            } else {
                return Err("budget_exhausted");
            }
        }
        Ok(result)
    }
}

impl Reader {
    fn revision_locator(
        c: &crate::session::ReadConnection,
        scope: &str,
        revision: &str,
    ) -> Result<Option<Locator>, &'static str> {
        let row: Option<(String, i64, i64)> = c
            .query_row(
                "SELECT artifact_class,write_cursor,rowid FROM _fathomdb_artifact_revisions WHERE scope=?1 AND revision_id=?2",
                params![scope, revision],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|_| "storage")?;
        let Some((class, cursor, revision_rowid)) = row else {
            return Ok(None);
        };
        let class = match class.as_str() {
            "node" => Class::Node,
            "edge" => Class::Edge,
            _ => return Err("storage"),
        };
        let rowid = c
            .query_row(
                &format!("SELECT rowid FROM {} WHERE scope=?1 AND write_cursor=?2", class.table()),
                params![scope, cursor],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "storage")?;
        Ok(rowid.map(|rowid| Locator {
            class,
            rowid,
            cursor,
            revision_rowid: Some(revision_rowid),
        }))
    }
    #[allow(dead_code)]
    pub(crate) fn investigate(&mut self, handle: &str) -> Result<Value, &'static str> {
        self.investigate_with_options(handle, None, None, None)
    }
    pub(crate) fn investigate_with_options(
        &mut self,
        handle: &str,
        section: Option<&str>,
        derived_after: Option<&str>,
        dependents_after: Option<&str>,
    ) -> Result<Value, &'static str> {
        let mode = match section {
            None | Some("all") => "all",
            Some("recorded_derived") => "recorded_derived",
            Some("registered_dependency_to_dependents") => "registered_dependency_to_dependents",
            Some(_) => return Err("invalid_range"),
        };
        if derived_after.is_some() && section != Some("recorded_derived") {
            return Err("invalid_range");
        }
        if dependents_after.is_some() && section != Some("registered_dependency_to_dependents") {
            return Err("invalid_range");
        }
        for after in [derived_after, dependents_after].into_iter().flatten() {
            if after.is_empty() || after.len() > 65536 || after.contains('\0') {
                return Err("invalid_range");
            }
        }
        let root = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        if !root.class.canonical() {
            return Err("unsupported_constraint");
        }
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let mut budget = Budget::new();
        let (mut record, policy) = Self::summary_fields_budget(
            &c,
            &root,
            root.class.fields(),
            Some(self.session.policy),
            &mut budget.work,
        )?;
        if !self.session.policy.permits(policy) {
            return Err("refused");
        }
        record["handle"] = json!(handle);
        if !budget.include(&record, 0) {
            return Err("budget_exhausted");
        }
        let mut revisions = vec![];
        let mut links = vec![];
        let root_scope = Self::graph_text(&c, &root, "scope")?.unwrap_or_default();
        let mut history_complete = false;
        if mode == "all" {
            let id = Self::graph_text(&c, &root, "logical_id")?;
            if let Some(id) = id {
                let (candidates, complete) = Self::graph_scan(
                    &c,
                    root.class,
                    &root_scope,
                    &BTreeSet::from([id]),
                    &mut budget,
                )?;
                history_complete = complete;
                for locator in candidates {
                    if let Some(target) = self.graph_record(&c, &locator, &mut budget)? {
                        if !budget.include(&target, revisions.len() + links.len()) {
                            history_complete = false;
                            break;
                        }
                        revisions.push(target);
                    } else {
                        history_complete = false;
                    }
                }
            }
        }
        let mut derived_continuation: Option<String> = None;
        let mut dependents_continuation: Option<String> = None;
        let mut oversized_reason = false;
        if let Some(revision_rowid) = root.revision_rowid {
            let (revision, scope): (String, String) = c
                .query_row(
                    "SELECT revision_id, scope FROM _fathomdb_artifact_revisions WHERE rowid=?1 AND octet_length(revision_id)<=65536",
                    [revision_rowid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|_| "budget_exhausted")?;
            let all_queries: Vec<(&str, &str, Option<&str>)> = match mode {
                "recorded_derived" => vec![(
                    "recorded_derived",
                    if derived_after.is_some() {
                        "SELECT artifact_revision_id, NULL, NULL, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest FROM _fathomdb_source_links INDEXED BY _fathomdb_source_links_source_derived_idx WHERE scope=?1 AND source_revision_id=?2 AND artifact_revision_id!=source_revision_id AND artifact_revision_id>?3 ORDER BY artifact_revision_id LIMIT ?4"
                    } else {
                        "SELECT artifact_revision_id, NULL, NULL, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest FROM _fathomdb_source_links INDEXED BY _fathomdb_source_links_source_derived_idx WHERE scope=?1 AND source_revision_id=?2 AND artifact_revision_id!=source_revision_id ORDER BY artifact_revision_id LIMIT ?3"
                    },
                    derived_after,
                )],
                "registered_dependency_to_dependents" => vec![(
                    "registered_dependency_to_dependents",
                    if dependents_after.is_some() {
                        "SELECT l.artifact_revision_id, d.dependency_id, d.registered_dependency_generation, l.locator_kind,l.start_byte,l.end_byte,l.hash_algorithm,l.hash_digest FROM _fathomdb_source_links l INDEXED BY _fathomdb_source_links_source_derived_idx JOIN _fathomdb_source_dependencies d ON d.scope=l.scope AND d.derived_revision_id=l.artifact_revision_id WHERE l.scope=?1 AND l.source_revision_id=?2 AND l.artifact_revision_id>?3 ORDER BY l.artifact_revision_id LIMIT ?4"
                    } else {
                        "SELECT l.artifact_revision_id, d.dependency_id, d.registered_dependency_generation, l.locator_kind,l.start_byte,l.end_byte,l.hash_algorithm,l.hash_digest FROM _fathomdb_source_links l INDEXED BY _fathomdb_source_links_source_derived_idx JOIN _fathomdb_source_dependencies d ON d.scope=l.scope AND d.derived_revision_id=l.artifact_revision_id WHERE l.scope=?1 AND l.source_revision_id=?2 ORDER BY l.artifact_revision_id LIMIT ?3"
                    },
                    dependents_after,
                )],
                _ => vec![
                    (
                        "recorded_source",
                        "SELECT source_revision_id, NULL, NULL, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest FROM _fathomdb_source_links WHERE scope=?1 AND artifact_revision_id=?2 AND source_revision_id!=artifact_revision_id LIMIT ?3",
                        None,
                    ),
                    (
                        "recorded_derived",
                        "SELECT artifact_revision_id, NULL, NULL, locator_kind, start_byte, end_byte, hash_algorithm, hash_digest FROM _fathomdb_source_links INDEXED BY _fathomdb_source_links_source_derived_idx WHERE scope=?1 AND source_revision_id=?2 AND artifact_revision_id!=source_revision_id ORDER BY artifact_revision_id LIMIT ?3",
                        None,
                    ),
                    (
                        "registered_dependency_to_source",
                        "SELECT l.source_revision_id, d.dependency_id, d.registered_dependency_generation, l.locator_kind, l.start_byte,l.end_byte,l.hash_algorithm,l.hash_digest FROM _fathomdb_source_dependencies d JOIN _fathomdb_source_links l ON l.scope=d.scope AND l.artifact_revision_id=d.derived_revision_id WHERE d.scope=?1 AND d.derived_revision_id=?2 LIMIT ?3",
                        None,
                    ),
                    (
                        "registered_dependency_to_dependents",
                        "SELECT l.artifact_revision_id, d.dependency_id, d.registered_dependency_generation, l.locator_kind,l.start_byte,l.end_byte,l.hash_algorithm,l.hash_digest FROM _fathomdb_source_links l INDEXED BY _fathomdb_source_links_source_derived_idx JOIN _fathomdb_source_dependencies d ON d.scope=l.scope AND d.derived_revision_id=l.artifact_revision_id WHERE l.scope=?1 AND l.source_revision_id=?2 ORDER BY l.artifact_revision_id LIMIT ?3",
                        None,
                    ),
                ],
            };
            for (kind, sql, after_cursor) in all_queries {
                let is_paginated_section =
                    matches!(kind, "recorded_derived" | "registered_dependency_to_dependents");
                let (columns, from) =
                    sql.strip_prefix("SELECT ").unwrap().split_once(" FROM ").unwrap();
                let columns = columns.split(',').map(str::trim).collect::<Vec<_>>();
                let sql = format!(
                    "SELECT CASE WHEN octet_length({target})<=65536 THEN {target} END,substr({dep},1,4096),{generation},{locator},{start},{end},{algorithm},substr({digest},1,4096),octet_length({dep}) FROM {from}",
                    target = columns[0],
                    dep = columns[1],
                    generation = columns[2],
                    locator = columns[3],
                    start = columns[4],
                    end = columns[5],
                    algorithm = columns[6],
                    digest = columns[7]
                );
                let query_limit = budget.work.max(1);
                let mut statement = c.prepare(&sql).map_err(|_| "storage")?;
                let mut rows = if let Some(after) = after_cursor {
                    statement.query(params![scope, revision, after, query_limit])
                } else {
                    statement.query(params![scope, revision, query_limit])
                }
                .map_err(|_| "storage")?;
                let mut last_processed: Option<String> = None;
                let mut section_truncated = false;
                let mut section_oversized = false;
                let mut rows_seen = 0usize;
                while let Some(row) = rows.next().map_err(|_| "budget_exhausted")? {
                    rows_seen += 1;
                    if revisions.len() + links.len() >= 200 {
                        section_truncated = true;
                        budget.partial = true;
                        break;
                    }
                    if !budget.charge() {
                        section_truncated = true;
                        break;
                    }
                    budget.incident += 1;
                    let target_revision: Option<String> = row.get(0).map_err(|_| "storage")?;
                    if is_paginated_section && target_revision.is_none() {
                        section_oversized = true;
                        oversized_reason = true;
                        section_truncated = true;
                        budget.partial = true;
                        break;
                    }
                    let mut target = None;
                    let mut record_truncated = false;
                    if let Some(rev) = target_revision.as_deref() {
                        if let Some(locator) = Self::revision_locator(&c, &scope, rev)? {
                            target = self.graph_record_checked(
                                &c,
                                &locator,
                                &mut budget,
                                &mut record_truncated,
                            )?;
                        }
                    }
                    if record_truncated {
                        section_truncated = true;
                        budget.partial = true;
                        break;
                    }
                    let metadata = if target.is_some() {
                        json!({"dependency_id":row.get::<_,Option<String>>(1).map_err(|_|"storage")?,"registered_generation":row.get::<_,Option<i64>>(2).map_err(|_|"storage")?.map(|n|n.to_string()),"locator_kind":row.get::<_,String>(3).map_err(|_|"storage")?,"start_byte":row.get::<_,Option<i64>>(4).map_err(|_|"storage")?.map(|n|n.to_string()),"end_byte":row.get::<_,Option<i64>>(5).map_err(|_|"storage")?.map(|n|n.to_string()),"hash_algorithm":row.get::<_,String>(6).map_err(|_|"storage")?,"hash_digest":row.get::<_,String>(7).map_err(|_|"storage")?,"dependency_id_bytes":row.get::<_,Option<usize>>(8).map_err(|_|"storage")?})
                    } else {
                        Value::Null
                    };
                    let link = json!({"kind":kind,"resolution":if target.is_some(){"exact_revision"}else{"unavailable_or_withheld"},"target":target,"metadata":metadata});
                    if !budget.include(&link, revisions.len() + links.len()) {
                        section_truncated = true;
                        break;
                    }
                    links.push(link);
                    if is_paginated_section {
                        last_processed = target_revision;
                    }
                }
                if !section_truncated && rows_seen == query_limit {
                    section_truncated = true;
                    budget.partial = true;
                }
                if section_truncated && !section_oversized {
                    match kind {
                        "recorded_derived" => derived_continuation = last_processed,
                        "registered_dependency_to_dependents" => {
                            dependents_continuation = last_processed
                        }
                        _ => {}
                    }
                }
                if mode == "all" && (budget.work == 0 || revisions.len() + links.len() >= 200) {
                    budget.partial = true;
                    break;
                }
            }
        }
        let reason = if oversized_reason {
            Some("oversized_artifact_revision_id")
        } else if budget.partial {
            Some("item_or_work_or_byte_cap")
        } else {
            None
        };
        Ok(
            json!({"status":if budget.partial{"partial"}else{"complete"},"record":record,"revisions":revisions,"links":links,"context":Self::finished(context),"scope":{"route":"retained_history_recorded_links","section":mode,"history_complete":history_complete,"revision_order":"retained_write_cursor; not_a_proven_causal_successor_chain","examined_links":budget.incident,"work_units":1000-budget.work,"examined_canonical_rows":budget.scanned,"item_cap":200,"work_cap":1000,"derived_continuation":derived_continuation,"dependents_continuation":dependents_continuation,"reason":reason,"retrieval_absence_cause":"undetermined","policy":self.session.policy}}),
        )
    }
}

pub(crate) const GRAPH_ADMISSION_NODES_SQL: &str = "\
    SELECT COUNT(*), \
           COALESCE(SUM(payload_bytes + meta_bytes + 640), 0), \
           COALESCE(MAX(payload_bytes), 0), \
           COALESCE(MAX(source_body_bytes), 0), \
           COALESCE(MAX(meta_bytes), 0) \
    FROM ( \
        SELECT (b + p) AS payload_bytes, \
               (k + l + s) AS meta_bytes, \
               CASE WHEN is_source THEN b ELSE 0 END AS source_body_bytes \
        FROM ( \
            SELECT COALESCE(octet_length(body),0) AS b, \
                   COALESCE(octet_length(properties),0) AS p, \
                   COALESCE(octet_length(kind),0) AS k, \
                   COALESCE(octet_length(logical_id),0) AS l, \
                   COALESCE(octet_length(source_id),0) AS s, \
                   EXISTS(SELECT 1 FROM _fathomdb_artifact_revisions a WHERE a.scope=canonical_nodes.scope AND a.artifact_class='node' AND a.write_cursor=canonical_nodes.write_cursor AND a.artifact_role='canonical_source') AS is_source \
            FROM canonical_nodes \
        ) \
    )";

impl Reader {
    fn graph_admission(&mut self) -> Result<Value, &'static str> {
        use crate::admission::{decode_sql_aggregate_u64, map_admission_query_err};
        const BASE_RESERVE: u64 = 32 * 1024 * 1024;
        const BYTE_CAP: u64 = 64 * 1024 * 1024;

        let c = self.session.admission_connection()?;
        let context = self.context(&c)?;

        let (node_rows, node_bytes, node_max, source_max, node_key_max) = c
            .query_row(GRAPH_ADMISSION_NODES_SQL, [], |row| {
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
            .map_err(map_admission_query_err)??;

        let (edge_rows, edge_bytes, edge_max, edge_key_max) = c
            .query_row(
                "SELECT COUNT(*), \
                        COALESCE(SUM(payload_bytes + meta_bytes + 1024), 0), \
                        COALESCE(MAX(payload_bytes), 0), \
                        COALESCE(MAX(meta_bytes), 0) \
                 FROM ( \
                     SELECT (COALESCE(octet_length(body),0) + COALESCE(octet_length(properties),0)) AS payload_bytes, \
                            (COALESCE(octet_length(kind),0) + COALESCE(octet_length(logical_id),0) + COALESCE(octet_length(source_id),0) + COALESCE(octet_length(from_id),0) + COALESCE(octet_length(to_id),0) + COALESCE(octet_length(extractor_model_id),0)) AS meta_bytes \
                     FROM canonical_edges \
                 )",
                [],
                |row| {
                    Ok((|| -> Result<_, &'static str> {
                        Ok((
                            decode_sql_aggregate_u64(row, 0)?,
                            decode_sql_aggregate_u64(row, 1)?,
                            decode_sql_aggregate_u64(row, 2)?,
                            decode_sql_aggregate_u64(row, 3)?,
                        ))
                    })())
                },
            )
            .map_err(map_admission_query_err)??;

        let (rev_rows, rev_bytes, rev_key_max) = c
            .query_row(
                "SELECT COUNT(*), \
                        COALESCE(SUM(meta_bytes + 512), 0), \
                        COALESCE(MAX(meta_bytes), 0) \
                 FROM ( \
                     SELECT (COALESCE(octet_length(revision_id),0) + COALESCE(octet_length(artifact_class),0) + COALESCE(octet_length(artifact_role),0) + COALESCE(octet_length(completeness),0)) AS meta_bytes \
                     FROM _fathomdb_artifact_revisions \
                 )",
                [],
                |row| {
                    Ok((|| -> Result<_, &'static str> {
                        Ok((
                            decode_sql_aggregate_u64(row, 0)?,
                            decode_sql_aggregate_u64(row, 1)?,
                            decode_sql_aggregate_u64(row, 2)?,
                        ))
                    })())
                },
            )
            .map_err(map_admission_query_err)??;

        let (link_rows, link_bytes, link_key_max) = c
            .query_row(
                "SELECT COUNT(*), \
                        COALESCE(SUM(meta_bytes + 896), 0), \
                        COALESCE(MAX(meta_bytes), 0) \
                 FROM ( \
                     SELECT (COALESCE(octet_length(artifact_revision_id),0) + COALESCE(octet_length(source_id),0) + COALESCE(octet_length(source_version_id),0) + COALESCE(octet_length(source_revision_id),0) + COALESCE(octet_length(locator_kind),0) + COALESCE(octet_length(hash_algorithm),0) + COALESCE(octet_length(hash_digest),0)) AS meta_bytes \
                     FROM _fathomdb_source_links \
                 )",
                [],
                |row| {
                    Ok((|| -> Result<_, &'static str> {
                        Ok((
                            decode_sql_aggregate_u64(row, 0)?,
                            decode_sql_aggregate_u64(row, 1)?,
                            decode_sql_aggregate_u64(row, 2)?,
                        ))
                    })())
                },
            )
            .map_err(map_admission_query_err)??;

        let count = node_rows
            .checked_add(edge_rows)
            .and_then(|v| v.checked_add(rev_rows))
            .and_then(|v| v.checked_add(link_rows))
            .ok_or("budget_exhausted")?;
        let total = node_bytes
            .checked_add(edge_bytes)
            .and_then(|v| v.checked_add(rev_bytes))
            .and_then(|v| v.checked_add(link_bytes))
            .ok_or("budget_exhausted")?;
        let key_max = node_key_max.max(edge_key_max).max(rev_key_max).max(link_key_max);

        let charged = BASE_RESERVE
            .checked_add(node_max.checked_mul(50).ok_or("budget_exhausted")?)
            .and_then(|v| edge_max.checked_mul(50).and_then(|e| v.checked_add(e)))
            .and_then(|v| source_max.checked_mul(100).and_then(|s| v.checked_add(s)))
            .and_then(|v| key_max.checked_mul(1000).and_then(|k| v.checked_add(k)))
            .ok_or("budget_exhausted")?;
        if charged > BYTE_CAP {
            return Err("budget_exhausted");
        }
        Ok(
            json!({"scope":"before_native_call; separate_read","rows":count,"scanned_bytes":total,"charged_bytes":charged,"byte_cap":BYTE_CAP,"source_hydration_multiplicity":100,"target_body_multiplicity":50,"terminal_body_multiplicity":50,"whole_payload_preload":false,"context":Self::finished(context)}),
        )
    }
    #[allow(dead_code)]
    pub(crate) fn graph_serving(
        &mut self,
        handle: &str,
        direction: Direction,
        kind: Option<String>,
        depth: usize,
    ) -> Result<Value, &'static str> {
        self.graph_serving_as_of(handle, direction, kind, depth, AsOf::Current)
    }
    pub(crate) fn graph_serving_as_of(
        &mut self,
        handle: &str,
        direction: Direction,
        kind: Option<String>,
        depth: usize,
        as_of: AsOf,
    ) -> Result<Value, &'static str> {
        self.graph_serving_with_options(handle, direction, kind, depth, as_of, &[], &[], None, None)
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn graph_serving_with_options(
        &mut self,
        handle: &str,
        direction: Direction,
        kind: Option<String>,
        depth: usize,
        as_of: AsOf,
        edge_predicates: &[super::predicates::PredicateWire],
        target_predicates: &[super::predicates::PredicateWire],
        cursor: Option<&str>,
        result_limit: Option<usize>,
    ) -> Result<Value, &'static str> {
        use fathomdb_engine::{
            EngineError, GraphExpandRequestV1, GraphExpansionErrorReasonV1, GraphReadContextV1,
            GraphSeedV1, GraphTruncationReasonV1, ReadContextV1, ReadView, SearchFilter,
            TraversalDirection,
        };
        use sha2::{Digest, Sha256};

        const MAX_WORK_UNITS: u64 = 1000;
        let limit = result_limit.unwrap_or(50);
        if !(1..=3).contains(&depth)
            || !(1..=50).contains(&limit)
            || kind.as_ref().is_some_and(|s| s.len() > 4096)
        {
            return Err("invalid_range");
        }
        let edge_preds = super::predicates::parse_predicates(edge_predicates)?;
        let target_preds = super::predicates::parse_predicates(target_predicates)?;
        let edge_wire = super::predicates::to_wire(&edge_preds);
        let target_wire = super::predicates::to_wire(&target_preds);

        if let Some(c) = cursor {
            let valid_shape = c.len() == 33
                && c.starts_with('g')
                && c[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            if c.starts_with("fdbgc1.") || !valid_shape {
                return Err("reference_expired");
            }
        }

        let seed = self.handles.get(handle).cloned().ok_or("reference_expired")?;
        if seed.class != Class::Node {
            return Err("unsupported_constraint");
        }
        let (id, seed_scope) = {
            let c = self.session.connection()?;
            let mut work = 1000;
            let (_, p) =
                Self::summary_fields_budget(&c, &seed, seed.class.fields(), None, &mut work)?;
            if !self.session.policy.permits(p) {
                return Err("refused");
            }
            let id = Self::graph_text(&c, &seed, "logical_id")?.ok_or("unsupported_constraint")?;
            let seed_scope = Self::graph_text(&c, &seed, "scope")?.unwrap_or_default();
            (id, seed_scope)
        };

        let request_fingerprint: [u8; 32] = {
            let mut h = Sha256::new();
            h.update(b"inspector-graph-cursor-v1\0");
            h.update((seed_scope.len() as u64).to_be_bytes());
            h.update(seed_scope.as_bytes());
            h.update((id.len() as u64).to_be_bytes());
            h.update(id.as_bytes());
            h.update([match direction {
                Direction::Incoming => 0u8,
                Direction::Outgoing => 1u8,
                Direction::Both => 2u8,
            }]);
            match kind.as_deref() {
                None => h.update([0u8]),
                Some(k) => {
                    h.update([1u8]);
                    h.update((k.len() as u64).to_be_bytes());
                    h.update(k.as_bytes());
                }
            }
            h.update((depth as u32).to_be_bytes());
            match as_of {
                AsOf::Current => h.update([0u8]),
                AsOf::WriteCursor(c) => {
                    h.update([1u8]);
                    h.update(c.to_be_bytes());
                }
                AsOf::EpochMs(ms) => {
                    h.update([2u8]);
                    h.update(ms.to_be_bytes());
                }
            }
            h.update((limit as u32).to_be_bytes());
            h.update(MAX_WORK_UNITS.to_be_bytes());
            super::predicates::hash_predicates(&mut h, &edge_preds);
            super::predicates::hash_predicates(&mut h, &target_preds);
            h.update([
                u8::from(self.session.policy.no_show_inactive),
                u8::from(self.session.policy.show_erased),
                u8::from(self.session.policy.show_payloads),
            ]);
            h.finalize().into()
        };

        let resumed = if let Some(cursor_handle) = cursor {
            let entry = self.graph_cursors.get(cursor_handle).ok_or("reference_expired")?;
            if entry.engine_scope != seed_scope
                || entry.engine_scope != self.session.engine_scope
                || entry.policy != self.session.policy
                || entry.request_fingerprint != request_fingerprint
            {
                return Err("reference_expired");
            }
            Some((entry.raw_cursor.clone(), entry.frozen.clone()))
        } else {
            None
        };

        let admission = self.graph_admission()?;
        self.switch_engine_scope(&seed_scope).map_err(|f| f.error)?;
        let (raw_cursor, frozen) = match resumed {
            Some((raw, frozen)) => (Some(raw), frozen),
            None => {
                let frozen = self
                    .session
                    .engine()?
                    .freeze_read_context(
                        &ReadContextV1::new(ReadView::default(), SearchFilter::default())
                            .map_err(|_| "native_query_refused")?,
                    )
                    .map_err(|_| "native_query_refused")?;
                (None, frozen)
            }
        };

        let mut expand_request = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![fathomdb_engine::IdSpace::logical(id.clone())],
            },
            match direction {
                Direction::Incoming => TraversalDirection::Incoming,
                Direction::Outgoing => TraversalDirection::Outgoing,
                Direction::Both => TraversalDirection::Both,
            },
            GraphReadContextV1::Frozen { schema_version: 1, context: frozen.clone() },
            depth as u32,
            limit as u32,
            MAX_WORK_UNITS,
        )
        .with_edge_kinds(kind.clone().into_iter().collect())
        .with_edge_predicates(edge_preds)
        .with_target_predicates(target_preds)
        .with_explanation(true)
        .with_evidence(true);
        if let Some(raw) = raw_cursor {
            expand_request = expand_request.with_cursor(raw);
        }
        expand_request = match as_of {
            AsOf::Current => expand_request,
            AsOf::WriteCursor(cursor) => expand_request.with_as_of_write_cursor(cursor),
            AsOf::EpochMs(epoch_ms) => expand_request.with_as_of_epoch_ms(epoch_ms),
        };
        let started = crate::session::epoch_ms();
        let expand_result = self.session.engine()?.graph_expand(&expand_request);
        let ended = crate::session::epoch_ms();
        let c = self.session.connection()?;
        let context = self.context(&c)?;
        let resolved_cursor = Self::resolve_as_of_cursor(&c, as_of)?;
        let as_of_meta = as_of_metadata(as_of, resolved_cursor);
        let mut budget = Budget::new();
        let (_, seed_policy) =
            Self::summary_fields_budget(&c, &seed, seed.class.fields(), None, &mut budget.work)?;
        if !self.session.policy.permits(seed_policy) {
            return Err("refused");
        }
        let scope = Self::graph_text(&c, &seed, "scope")?.unwrap_or_default();
        let result = match expand_result {
            Ok(result) => result,
            Err(EngineError::GraphExpansion(err))
                if as_of != AsOf::Current
                    && err.reason == GraphExpansionErrorReasonV1::GraphSeedUnavailable =>
            {
                let value = json!({"status":"complete","items":[],"admission":admission,"request":{"seed_kind":"explicit_logical; not_exact_historical_revision","seed_logical_id":id,"seed_reference":{"class":"node","key":key(&seed),"handle":handle},"direction":direction,"kind":kind,"depth":depth,"as_of":as_of_meta,"result_limit":limit,"max_work_units":MAX_WORK_UNITS,"edge_predicates":edge_wire,"target_predicates":target_wire,"cursor":cursor},"query_context":{"route":"engine_frozen_graph_expand","engine_scope":self.session.engine_scope,"snapshot":"native_frozen_graph_expand","as_of":as_of_meta,"read_started_epoch_ms":started.to_string(),"read_ended_epoch_ms":ended.to_string(),"effective_valid_at":frozen.effective_valid_at.to_string(),"frozen_token":frozen.token,"work_units":0,"complete":true,"truncation_reason":Value::Null,"next_cursor":Value::Null,"read_mode":"Frozen","correlation_id":null,"projection_origin":null,"projection_readiness":null,"seed_absent_at_as_of":true},"context":Self::finished(context),"scope":{"route":"actual_serving_graph_evidence","as_of":as_of_meta,"native_returned":0,"returned":0,"withheld":0,"hydration_snapshot":"separate_later_policy_read","absence_cause":"seed_absent_at_as_of","rank":"not_applicable","policy":self.session.policy}});
                let bytes = serde_json::to_vec(&value).map_err(|_| "storage")?;
                if bytes.len() > RESPONSE {
                    return Err("budget_exhausted");
                }
                if bytes.windows(7).any(|w| w == b"fdbgc1.") {
                    return Err("storage");
                }
                return Ok(value);
            }
            Err(EngineError::GraphExpansion(err))
                if matches!(
                    err.reason,
                    GraphExpansionErrorReasonV1::GraphEdgePredicatesInvalid
                        | GraphExpansionErrorReasonV1::GraphTargetPredicatesInvalid
                ) =>
            {
                return Err("invalid_range");
            }
            Err(EngineError::FrozenRead(_) | EngineError::Page(_)) => {
                return Err("reference_expired");
            }
            Err(_) => return Err("native_query_refused"),
        };
        let mut items = vec![];
        let mut withheld = 0;
        let mut page_truncated = false;
        let evidence = result.evidence.as_ref().ok_or("native_evidence_unavailable")?;
        for (index, target) in result.targets.iter().enumerate() {
            let sidecar = evidence
                .entries
                .iter()
                .find(|v| v.target_index == index as u32)
                .ok_or("native_evidence_unavailable")?;
            let mut origins = vec![];
            let mut allowed = true;
            for logical in [&target.origin.seed_logical_id, &target.origin.predecessor_logical_id] {
                let locator = if let Some(cursor) = resolved_cursor {
                    // P4-13: lift INDEXED BY canonical_nodes_scope_logical_active_idx in historical mode.
                    Self::historical_node_at(&c, &scope, logical, as_of_sql_i64(cursor))?
                } else {
                    let row: Option<(i64, i64)> = c
                        .query_row(
                            "SELECT rowid,write_cursor FROM canonical_nodes INDEXED BY canonical_nodes_scope_logical_active_idx WHERE scope=?1 AND logical_id=?2 AND superseded_at IS NULL",
                            params![scope, logical],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()
                        .map_err(|_| "storage")?;
                    row.map(|(rowid, cursor)| {
                        Self::graph_locator(&c, Class::Node, &scope, rowid, cursor)
                    })
                    .transpose()?
                };
                let Some(locator) = locator else {
                    allowed = false;
                    break;
                };
                if let Some(record) =
                    self.graph_record_checked(&c, &locator, &mut budget, &mut page_truncated)?
                {
                    origins.push(record);
                } else {
                    allowed = false;
                    break;
                }
            }
            if !allowed {
                withheld += 1;
                continue;
            }
            let Some(target_locator) =
                Self::revision_locator(&c, &scope, sidecar.target_artifact_revision_id.as_str())?
            else {
                withheld += 1;
                continue;
            };
            let Some(edge_locator) = Self::revision_locator(
                &c,
                &scope,
                sidecar.terminal_edge_artifact_revision_id.as_str(),
            )?
            else {
                withheld += 1;
                continue;
            };
            let Some(target_record) =
                self.graph_record_checked(&c, &target_locator, &mut budget, &mut page_truncated)?
            else {
                withheld += 1;
                continue;
            };
            let Some(edge) =
                self.graph_record_checked(&c, &edge_locator, &mut budget, &mut page_truncated)?
            else {
                withheld += 1;
                continue;
            };
            if target_locator.cursor != i64::try_from(target.write_cursor).map_err(|_| "storage")? {
                return Err("native_evidence_unavailable");
            }
            let explanation = result
                .explanation
                .as_ref()
                .and_then(|e| e.per_target.iter().find(|v| v.target_index == index as u32));
            let (payload_text, payload_bytes) = utf8_prefix(target.body.as_bytes(), 4096)?;
            let target_properties = property_map_json(target.properties.as_ref())?;
            let terminal_edge_properties =
                property_map_json(target.origin.terminal_edge_properties.as_ref())?;
            let item = json!({"payload":{"text":payload_text,"total_bytes":target.body.len().to_string(),"complete":payload_bytes==target.body.len(),"properties":target_properties,"terminal_edge_properties":terminal_edge_properties,"scope":"native_frozen_graph_expand"},"target":target_record,"terminal_edge":edge,"origin_records":origins,"evidence":{"target_revision":sidecar.target_artifact_revision_id.as_str(),"terminal_edge_revision":sidecar.terminal_edge_artifact_revision_id.as_str(),"target_reference":sidecar.target_evidence_ref.as_str(),"edge_reference":sidecar.terminal_edge_evidence_ref.as_str(),"hop_count":target.origin.hop_count,"terminal_direction":format!("{:?}",target.origin.terminal_direction),"lifecycle":explanation.map(|e|format!("{:?}",e.lifecycle_state)),"dependency":explanation.map(|e|format!("{:?}",e.dependency_state)),"scope":"actual_frozen_selected_artifacts"}});
            if !budget.include(&item, items.len() * 4) {
                page_truncated = true;
                break;
            }
            items.push(item);
        }
        let complete = result.complete && !page_truncated;
        let truncation_reason = result.truncation_reason.map(|r| r.as_str());
        let next_cursor = if result.truncation_reason == Some(GraphTruncationReasonV1::ResultLimit)
            && !page_truncated
        {
            result.next_cursor.map(|raw_cursor| {
                self.insert_graph_cursor(GraphCursorEntry {
                    raw_cursor,
                    frozen: frozen.clone(),
                    engine_scope: seed_scope.clone(),
                    policy: self.session.policy,
                    request_fingerprint,
                })
            })
        } else {
            None
        };
        let explanation = result.explanation.as_ref();
        let value = json!({"status":if budget.partial{"partial"}else{"complete"},"items":items,"admission":admission,"request":{"seed_kind":"explicit_logical; not_exact_historical_revision","seed_logical_id":id,"seed_reference":{"class":"node","key":key(&seed),"handle":handle},"direction":direction,"kind":kind,"depth":depth,"as_of":as_of_meta,"result_limit":limit,"max_work_units":MAX_WORK_UNITS,"edge_predicates":edge_wire,"target_predicates":target_wire,"cursor":cursor},"query_context":{"route":"engine_frozen_graph_expand","engine_scope":self.session.engine_scope,"snapshot":"native_frozen_graph_expand","as_of":as_of_meta,"read_started_epoch_ms":started.to_string(),"read_ended_epoch_ms":ended.to_string(),"effective_valid_at":frozen.effective_valid_at.to_string(),"frozen_token":frozen.token,"work_units":result.work_units,"complete":complete,"truncation_reason":truncation_reason,"next_cursor":next_cursor,"read_mode":explanation.map(|e|format!("{:?}",e.read_mode)),"correlation_id":explanation.map(|e|&e.correlation_id),"projection_origin":explanation.map(|e|format!("{:?}",e.projection_origin)),"projection_readiness":explanation.map(|e|format!("{:?}",e.projection_readiness))},"context":Self::finished(context),"scope":{"route":"actual_serving_graph_evidence","as_of":as_of_meta,"native_returned":result.targets.len(),"returned":items.len(),"withheld":withheld,"hydration_snapshot":"separate_later_policy_read","absence_cause":"undetermined","rank":"not_applicable","policy":self.session.policy}});
        let bytes = serde_json::to_vec(&value).map_err(|_| "storage")?;
        if bytes.len() > RESPONSE {
            return Err("budget_exhausted");
        }
        if bytes.windows(7).any(|w| w == b"fdbgc1.") {
            return Err("storage");
        }
        Ok(value)
    }
}

#[cfg(test)]
#[path = "../tests/integration/graph.rs"]
mod tests;
