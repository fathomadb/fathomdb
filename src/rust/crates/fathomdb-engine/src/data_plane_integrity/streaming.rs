//! Byte-bounded, streaming, resumable implementations of all 5 data-plane
//! integrity checks (`PR-04`).
//!
//! Every scan streams 1 row at a time (`LIMIT 1` via `prepare_cached`) so
//! memory stays strictly `O(1)` (`VmHWM <= 16 MiB` even on multi-100 MiB
//! stores with large bodies) and every check can pause/resume at any row
//! boundary without dropping or double-counting work units or findings.

#![allow(clippy::type_complexity)]

use super::*;
use crate::data_plane_integrity_cursor::{
    checks_bitmask, compute_snapshot_fingerprint, decode_and_verify_cursor, encode_cursor,
    load_cursor_auth_material, CursorPosition, DataPlaneIntegrityCursorV1, StepAbort, StepBudget,
};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

const OWNER_CACHE_MAX_ENTRIES: usize = 16;
const OWNER_CACHE_MAX_BYTES: usize = 2 * 1024 * 1024;
const OWNER_CACHE_MAX_SINGLE_ENTRY: usize = 512 * 1024;

fn estimate_property_map_bytes(props: Option<&crate::PropertyMap>) -> usize {
    let Some(map) = props else {
        return 0;
    };
    map.iter()
        .map(|(k, v)| {
            let val_bytes = match v {
                crate::PropertyValue::String(s) => s.len(),
                crate::PropertyValue::Int(_)
                | crate::PropertyValue::Float(_)
                | crate::PropertyValue::Bool(_) => 16,
            };
            k.len().saturating_add(val_bytes).saturating_add(32)
        })
        .sum()
}

struct CachedNodeOwner {
    cursor: i64,
    active_eligible: bool,
    body: String,
    properties: Option<crate::PropertyMap>,
    bytes: usize,
}

struct CachedEdgeOwner {
    cursor: i64,
    active_eligible: bool,
    properties: Option<crate::PropertyMap>,
    bytes: usize,
}

/// Strictly bounded-RAM FIFO cache of recently inspected canonical owners.
/// Eliminates redundant `canonical_nodes` / `canonical_edges` reads and JSON
/// property decodes when adjacent physical rows share the same `write_cursor`
/// (e.g. `canonical_property_values`, `canonical_attributes`, `property_search_index`).
#[derive(Default)]
struct CanonicalOwnerCache {
    nodes: VecDeque<CachedNodeOwner>,
    node_bytes: usize,
    edges: VecDeque<CachedEdgeOwner>,
    edge_bytes: usize,
}

impl CanonicalOwnerCache {
    fn get_or_load_node(
        &mut self,
        connection: &Connection,
        cursor: i64,
        effective_at_epoch_s: i64,
        has_source_deps: bool,
    ) -> Result<Option<(bool, String, Option<crate::PropertyMap>)>, EngineError> {
        if let Some(entry) = self.nodes.iter().find(|e| e.cursor == cursor) {
            return Ok(Some((entry.active_eligible, entry.body.clone(), entry.properties.clone())));
        }
        let Ok(cursor_u64) = u64::try_from(cursor) else {
            return Ok(None);
        };
        let eligible = !has_source_deps
            || crate::dependency_closure::projection_owner_is_eligible_at(
                connection,
                cursor_u64,
                effective_at_epoch_s,
            )?;
        if !eligible {
            self.insert_node(CachedNodeOwner {
                cursor,
                active_eligible: false,
                body: String::new(),
                properties: None,
                bytes: 0,
            });
            return Ok(Some((false, String::new(), None)));
        }
        let row: Option<(String, Option<crate::PropertyMap>, String, Option<i64>)> = connection
            .prepare_cached(
                "SELECT CASE WHEN state='active' AND superseded_at IS NULL THEN body ELSE '' END, \
                        CASE WHEN state='active' AND superseded_at IS NULL THEN properties ELSE NULL END, \
                        state, superseded_at \
                 FROM canonical_nodes WHERE write_cursor=?1",
            )
            .map_err(|_| EngineError::Storage)?
            .query_row([cursor], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    crate::properties::decode_properties_row_col(r, 1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((body, props, state, sup)) = row else {
            self.insert_node(CachedNodeOwner {
                cursor,
                active_eligible: false,
                body: String::new(),
                properties: None,
                bytes: 0,
            });
            return Ok(Some((false, String::new(), None)));
        };
        let active_eligible = state == "active" && sup.is_none();
        if !active_eligible {
            self.insert_node(CachedNodeOwner {
                cursor,
                active_eligible: false,
                body: String::new(),
                properties: None,
                bytes: 0,
            });
            return Ok(Some((false, String::new(), None)));
        }
        let entry_bytes = body.len().saturating_add(estimate_property_map_bytes(props.as_ref()));
        if entry_bytes <= OWNER_CACHE_MAX_SINGLE_ENTRY {
            self.insert_node(CachedNodeOwner {
                cursor,
                active_eligible: true,
                body: body.clone(),
                properties: props.clone(),
                bytes: entry_bytes,
            });
        }
        Ok(Some((true, body, props)))
    }

    fn insert_node(&mut self, entry: CachedNodeOwner) {
        self.node_bytes = self.node_bytes.saturating_add(entry.bytes);
        self.nodes.push_back(entry);
        while self.nodes.len() > OWNER_CACHE_MAX_ENTRIES
            || (self.node_bytes > OWNER_CACHE_MAX_BYTES && self.nodes.len() > 1)
        {
            if let Some(evicted) = self.nodes.pop_front() {
                self.node_bytes = self.node_bytes.saturating_sub(evicted.bytes);
            }
        }
    }

    fn get_or_load_edge(
        &mut self,
        connection: &Connection,
        cursor: i64,
        effective_at_epoch_s: i64,
        has_source_deps: bool,
    ) -> Result<Option<(bool, Option<crate::PropertyMap>)>, EngineError> {
        if let Some(entry) = self.edges.iter().find(|e| e.cursor == cursor) {
            return Ok(Some((entry.active_eligible, entry.properties.clone())));
        }
        let Ok(cursor_u64) = u64::try_from(cursor) else {
            return Ok(None);
        };
        let eligible = !has_source_deps
            || crate::dependency_closure::projection_owner_is_eligible_at(
                connection,
                cursor_u64,
                effective_at_epoch_s,
            )?;
        if !eligible {
            self.insert_edge(CachedEdgeOwner {
                cursor,
                active_eligible: false,
                properties: None,
                bytes: 0,
            });
            return Ok(Some((false, None)));
        }
        let row: Option<(Option<i64>, Option<crate::PropertyMap>)> = connection
            .prepare_cached(
                "SELECT superseded_at, CASE WHEN superseded_at IS NULL THEN properties ELSE NULL END \
                 FROM canonical_edges WHERE write_cursor=?1",
            )
            .map_err(|_| EngineError::Storage)?
            .query_row([cursor], |r| {
                Ok((r.get::<_, Option<i64>>(0)?, crate::properties::decode_properties_row_col(r, 1)?))
            })
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((sup, props)) = row else {
            self.insert_edge(CachedEdgeOwner {
                cursor,
                active_eligible: false,
                properties: None,
                bytes: 0,
            });
            return Ok(Some((false, None)));
        };
        let active_eligible = sup.is_none();
        let active_props = if active_eligible { props } else { None };
        let entry_bytes = estimate_property_map_bytes(active_props.as_ref());
        if !active_eligible || entry_bytes <= OWNER_CACHE_MAX_SINGLE_ENTRY {
            self.insert_edge(CachedEdgeOwner {
                cursor,
                active_eligible,
                properties: active_props.clone(),
                bytes: entry_bytes,
            });
        }
        Ok(Some((active_eligible, active_props)))
    }

    fn insert_edge(&mut self, entry: CachedEdgeOwner) {
        self.edge_bytes = self.edge_bytes.saturating_add(entry.bytes);
        self.edges.push_back(entry);
        while self.edges.len() > OWNER_CACHE_MAX_ENTRIES
            || (self.edge_bytes > OWNER_CACHE_MAX_BYTES && self.edges.len() > 1)
        {
            if let Some(evicted) = self.edges.pop_front() {
                self.edge_bytes = self.edge_bytes.saturating_sub(evicted.bytes);
            }
        }
    }
}

/// Fast-path body retention check for nodes using covering index
/// `canonical_nodes_write_cursor_idx` when `has_source_deps` is already known.
fn node_body_retention_fast(
    connection: &Connection,
    cursor: i64,
    effective_at_epoch_s: i64,
    has_source_deps: bool,
) -> Result<OwnerRetention, EngineError> {
    let exists: bool = connection
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1)")
        .map_err(|_| EngineError::Storage)?
        .query_row([cursor], |r| r.get(0))
        .map_err(|_| EngineError::Storage)?;
    if !exists {
        return Ok(OwnerRetention::CanonicalOwnerMissing);
    }
    if has_source_deps {
        let cursor_u64 = u64::try_from(cursor).map_err(|_| EngineError::Storage)?;
        if !crate::dependency_closure::projection_owner_is_eligible_at(
            connection,
            cursor_u64,
            effective_at_epoch_s,
        )? {
            return Ok(OwnerRetention::GovernedPruningResidue);
        }
    }
    Ok(OwnerRetention::RequiredMembership)
}

/// Bounded-RAM single-pass streaming reader for `search_index` / `search_index_v2`
/// (`ORDER BY rowid`) used in `--unbounded` canonical-to-physical body checks.
struct BodyFtsStream<'conn> {
    rows: rusqlite::Rows<'conn>,
    peeked: Option<(Option<i64>, Option<i64>, Option<String>, Option<String>)>,
    eof: bool,
}

impl<'conn> BodyFtsStream<'conn> {
    fn new(stmt: &'conn mut rusqlite::Statement<'_>) -> Result<Self, EngineError> {
        let rows = stmt.query([]).map_err(|_| EngineError::Storage)?;
        Ok(Self { rows, peeked: None, eof: false })
    }

    fn peek(
        &mut self,
    ) -> Result<Option<&(Option<i64>, Option<i64>, Option<String>, Option<String>)>, EngineError>
    {
        if self.peeked.is_none() && !self.eof {
            match self.rows.next().map_err(|_| EngineError::Storage)? {
                Some(row) => {
                    self.peeked = Some((
                        integer_value(row, 0),
                        integer_value(row, 1),
                        text_value(row, 2),
                        text_value(row, 3),
                    ));
                }
                None => self.eof = true,
            }
        }
        Ok(self.peeked.as_ref())
    }

    fn take_rows_for_cursor(
        &mut self,
        connection: &Connection,
        table_name: &str,
        cursor: i64,
    ) -> Result<Vec<(Option<String>, Option<String>)>, EngineError> {
        let mut results = Vec::new();
        let mut matched = false;
        loop {
            let action = match self.peek()? {
                Some((Some(_), Some(wc), _, _)) if !matched && *wc < cursor => 1,
                Some((Some(_), Some(wc), _, _)) if *wc == cursor => 2,
                _ => 0,
            };
            match action {
                1 => {
                    self.peeked = None;
                }
                2 => {
                    let (_, _, body, kind) = self.peeked.take().unwrap();
                    matched = true;
                    results.push((body, kind));
                    if results.len() == 2 {
                        break;
                    }
                }
                _ => break,
            }
        }
        if matched {
            return Ok(results);
        }
        if self.eof && self.peeked.is_none() {
            return Ok(Vec::new());
        }
        let fallback_sql =
            format!("SELECT body, kind FROM {table_name} WHERE write_cursor = ?1 LIMIT 2");
        let mut stmt =
            connection.prepare_cached(&fallback_sql).map_err(|_| EngineError::Storage)?;
        let rows = stmt
            .query_map([cursor], |r| Ok((text_value(r, 0), text_value(r, 1))))
            .map_err(|_| EngineError::Storage)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| EngineError::Storage)?;
        Ok(rows)
    }
}

/// Bounded-RAM single-pass streaming reader for one `attr_name` slice of
/// `property_search_index` (`WHERE attr_name=?1 ORDER BY rowid`) used in
/// `--unbounded` single-pass `sp = 11` attribute verification.
///
/// One stream per `wants_property_fts()` attribute preserves `O(1)` RAM per
/// attribute while matching `find_property_fts_rows` 1-to-1 across interleaved,
/// backfilled, and per-attribute-adjacent duplicate rows.
struct PropFtsAttrStream<'conn> {
    attr_name: String,
    rows: rusqlite::Rows<'conn>,
    peeked: Option<(Option<i64>, Option<i64>, Option<String>)>,
    eof: bool,
}

impl<'conn> PropFtsAttrStream<'conn> {
    fn new(stmt: &'conn mut rusqlite::Statement<'_>, attr_name: &str) -> Result<Self, EngineError> {
        let rows = stmt.query([attr_name]).map_err(|_| EngineError::Storage)?;
        Ok(Self { attr_name: attr_name.to_string(), rows, peeked: None, eof: false })
    }

    fn peek(&mut self) -> Result<Option<&(Option<i64>, Option<i64>, Option<String>)>, EngineError> {
        if self.peeked.is_none() && !self.eof {
            match self.rows.next().map_err(|_| EngineError::Storage)? {
                Some(row) => {
                    self.peeked =
                        Some((integer_value(row, 0), integer_value(row, 1), text_value(row, 2)));
                }
                None => self.eof = true,
            }
        }
        Ok(self.peeked.as_ref())
    }

    fn take_rows_for_cursor(
        &mut self,
        connection: &Connection,
        cursor: i64,
    ) -> Result<Vec<Option<String>>, EngineError> {
        let mut results = Vec::new();
        let mut matched = false;
        loop {
            let action = match self.peek()? {
                Some((Some(_), Some(wc), _)) if !matched && *wc < cursor => 1,
                Some((Some(_), Some(wc), _)) if *wc == cursor => 2,
                _ => 0,
            };
            match action {
                1 => {
                    self.peeked = None;
                }
                2 => {
                    let (_, _, val_opt) = self.peeked.take().unwrap();
                    matched = true;
                    results.push(val_opt);
                    if results.len() == 2 {
                        break;
                    }
                }
                _ => break,
            }
        }
        if matched {
            return Ok(results);
        }
        if self.eof && self.peeked.is_none() {
            return Ok(Vec::new());
        }
        let mut stmt = connection
            .prepare_cached(
                "SELECT attr_value FROM property_search_index \
                 WHERE write_cursor=?1 AND attr_name=?2 LIMIT 2",
            )
            .map_err(|_| EngineError::Storage)?;
        let rows = stmt
            .query_map(rusqlite::params![cursor, self.attr_name.as_str()], |r| Ok(text_value(r, 0)))
            .map_err(|_| EngineError::Storage)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| EngineError::Storage)?;
        Ok(rows)
    }
}

struct Sp11HeapEntry {
    key: (usize, i64, u8),
    item: DataPlaneIntegrityFindingV1,
}

impl PartialEq for Sp11HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Sp11HeapEntry {}

impl PartialOrd for Sp11HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Sp11HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

/// Bounded finding collector for single-pass `--unbounded` `sp = 11` that preserves
/// exact canonical `(prop_idx, cursor, check_order)` finding order and truncation
/// semantics while using `O(max_findings)` RAM and `O(log max_findings)` overflow
/// insertion.
struct Sp11FindingCollector {
    cap: usize,
    heap: BinaryHeap<Sp11HeapEntry>,
    truncated: bool,
}

impl Sp11FindingCollector {
    fn new(cap: usize) -> Self {
        Self { cap, heap: BinaryHeap::new(), truncated: false }
    }

    fn push(&mut self, key: (usize, i64, u8), item: DataPlaneIntegrityFindingV1) {
        if self.cap == 0 {
            self.truncated = true;
            return;
        }
        if self.heap.len() < self.cap {
            self.heap.push(Sp11HeapEntry { key, item });
            return;
        }
        self.truncated = true;
        if let Some(top) = self.heap.peek() {
            if key < top.key {
                self.heap.pop();
                self.heap.push(Sp11HeapEntry { key, item });
            }
        }
    }

    fn is_saturated(&self) -> bool {
        self.truncated && (self.cap == 0 || self.heap.peek().is_some_and(|top| top.key.0 == 0))
    }

    fn flush_into(
        self,
        findings: &mut Vec<DataPlaneIntegrityFindingV1>,
        max_findings: u32,
    ) -> Result<(), StepAbort> {
        for entry in self.heap.into_sorted_vec() {
            push_step_finding(findings, entry.item, max_findings)?;
        }
        if self.truncated {
            return Err(StepAbort::Error(
                DataPlaneIntegrityErrorV1::new(
                    DataPlaneIntegrityErrorReasonV1::IntegrityBoundExceeded,
                    "/maxFindings",
                )
                .into(),
            ));
        }
        Ok(())
    }
}

fn push_step_finding(
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
    item: DataPlaneIntegrityFindingV1,
    max_findings: u32,
) -> Result<(), StepAbort> {
    push_finding(findings, item, max_findings).map_err(StepAbort::Error)
}

fn load_registry_snapshot(
    connection: &Connection,
) -> Result<BTreeMap<(crate::PropertyEntityClass, String), crate::StoredProjection>, EngineError> {
    let mut stmt = connection
        .prepare(
            "SELECT entity_class, name FROM _fathomdb_projection_registry \
             ORDER BY entity_class, name",
        )
        .map_err(|_| EngineError::Storage)?;
    let keys = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|_| EngineError::Storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| EngineError::Storage)?;
    let mut snapshot = BTreeMap::new();
    for (ec_raw, name) in keys {
        let ec = crate::PropertyEntityClass::parse(&ec_raw).ok_or(EngineError::Storage)?;
        let stored = crate::load_projection_registry_row(connection, ec, &name)
            .map_err(|_| EngineError::Storage)?
            .ok_or(EngineError::Storage)?;
        snapshot.insert((ec, name), stored);
    }
    Ok(snapshot)
}

fn run_dependency_chain(
    connection: &Connection,
    ci: u32,
    resume_pos: Option<&CursorPosition>,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<u32, StepAbort> {
    super::dependency_findings_resumable(connection, ci, resume_pos, max_findings, budget, findings)
}

fn find_body_fts_rows(
    connection: &Connection,
    table_name: &str,
    cursor: i64,
    hint_rowid: &mut i64,
    hint_started: &mut bool,
) -> Result<Vec<(Option<String>, Option<String>)>, EngineError> {
    let next_ge_sql = format!(
        "SELECT rowid, write_cursor, body, kind FROM {table_name} \
         WHERE rowid >= ?1 ORDER BY rowid LIMIT 1"
    );
    let next_gt_sql = format!(
        "SELECT rowid, write_cursor, body, kind FROM {table_name} \
         WHERE rowid > ?1 ORDER BY rowid LIMIT 1"
    );
    // Advance monotonic O(N) hint pointer while physical write_cursor < cursor.
    loop {
        let sql = if *hint_started { &next_gt_sql } else { &next_ge_sql };
        let row: Option<(Option<i64>, Option<i64>, Option<String>, Option<String>)> = connection
            .prepare_cached(sql)
            .map_err(|_| EngineError::Storage)?
            .query_row([*hint_rowid], |r| {
                Ok((integer_value(r, 0), integer_value(r, 1), text_value(r, 2), text_value(r, 3)))
            })
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((Some(rid), p_wc, p_body, p_kind)) = row else {
            break;
        };
        match p_wc {
            Some(wc) if wc < cursor => {
                *hint_rowid = rid;
                *hint_started = true;
                continue;
            }
            Some(wc) if wc == cursor => {
                *hint_rowid = rid;
                *hint_started = true;
                // Check if the immediately following row also has the same write_cursor (duplicate).
                let mut results = vec![(p_body, p_kind)];
                let dup: Option<(Option<i64>, Option<i64>, Option<String>, Option<String>)> =
                    connection
                        .prepare_cached(&next_gt_sql)
                        .map_err(|_| EngineError::Storage)?
                        .query_row([*hint_rowid], |r| {
                            Ok((
                                integer_value(r, 0),
                                integer_value(r, 1),
                                text_value(r, 2),
                                text_value(r, 3),
                            ))
                        })
                        .optional()
                        .map_err(|_| EngineError::Storage)?;
                if let Some((Some(rid2), Some(wc2), b2, k2)) = dup {
                    if wc2 == cursor {
                        *hint_rowid = rid2;
                        results.push((b2, k2));
                    }
                }
                return Ok(results);
            }
            _ => {
                // Physical pointer is ahead (or malformed): fall back to exact lookup
                // only for this rare missing/out-of-order row.
                break;
            }
        }
    }
    let fallback_sql =
        format!("SELECT body, kind FROM {table_name} WHERE write_cursor = ?1 LIMIT 2");
    let mut stmt = connection.prepare_cached(&fallback_sql).map_err(|_| EngineError::Storage)?;
    let rows = stmt
        .query_map([cursor], |r| Ok((text_value(r, 0), text_value(r, 1))))
        .map_err(|_| EngineError::Storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| EngineError::Storage)?;
    Ok(rows)
}

fn dense_authority_enabled(connection: &Connection) -> Result<bool, EngineError> {
    connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_registry WHERE vector_declared != 0) \
             OR EXISTS(SELECT 1 FROM _fathomdb_vector_kinds)",
        )
        .map_err(|_| EngineError::Storage)?
        .query_row([], |r| r.get::<_, bool>(0))
        .map_err(|_| EngineError::Storage)
}

fn find_property_fts_rows(
    connection: &Connection,
    cursor: i64,
    attr_name: &str,
    hint_rowid: &mut i64,
    hint_started: &mut bool,
    eof_from_start: &mut bool,
    started_at_beginning: bool,
) -> Result<Vec<Option<String>>, EngineError> {
    const NEXT_GE_SQL: &str = "SELECT rowid, write_cursor, attr_name, attr_value \
                               FROM property_search_index \
                               WHERE rowid >= ?1 ORDER BY rowid LIMIT 1";
    const NEXT_GT_SQL: &str = "SELECT rowid, write_cursor, attr_name, attr_value \
                               FROM property_search_index \
                               WHERE rowid > ?1 ORDER BY rowid LIMIT 1";
    if *eof_from_start {
        return Ok(Vec::new());
    }
    // Advance monotonic O(N) hint pointer across `property_search_index`,
    // skipping rows belonging to other `attr_name`s so both interleaved
    // (`(wc, attr)`) and per-projection backfilled (`(attr, wc)`) tables stay
    // strictly O(N) without falling back to full FTS5 table scans.
    let mut results = Vec::new();
    let mut matched_cursor = false;
    loop {
        let sql = if *hint_started { NEXT_GT_SQL } else { NEXT_GE_SQL };
        let row: Option<(Option<i64>, Option<i64>, Option<String>, Option<String>)> = connection
            .prepare_cached(sql)
            .map_err(|_| EngineError::Storage)?
            .query_row([*hint_rowid], |r| {
                Ok((integer_value(r, 0), integer_value(r, 1), text_value(r, 2), text_value(r, 3)))
            })
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((Some(rid), p_wc, p_attr, p_val)) = row else {
            if started_at_beginning && !matched_cursor && results.is_empty() {
                // Reached EOF from the start of `property_search_index` without
                // ever advancing past a greater cursor for `attr_name`.
                *eof_from_start = true;
            }
            break;
        };
        if p_attr.as_deref() != Some(attr_name) {
            *hint_rowid = rid;
            *hint_started = true;
            continue;
        }
        match p_wc {
            Some(wc) if !matched_cursor && wc < cursor => {
                *hint_rowid = rid;
                *hint_started = true;
                continue;
            }
            Some(wc) if wc == cursor => {
                *hint_rowid = rid;
                *hint_started = true;
                matched_cursor = true;
                results.push(p_val);
                if results.len() == 2 {
                    break;
                }
                continue;
            }
            _ => {
                break;
            }
        }
    }
    if matched_cursor && !results.is_empty() {
        return Ok(results);
    }
    if *eof_from_start {
        return Ok(Vec::new());
    }
    let mut stmt = connection
        .prepare_cached(
            "SELECT attr_value FROM property_search_index \
             WHERE write_cursor=?1 AND attr_name=?2 LIMIT 2",
        )
        .map_err(|_| EngineError::Storage)?;
    let rows = stmt
        .query_map(rusqlite::params![cursor, attr_name], |r| Ok(text_value(r, 0)))
        .map_err(|_| EngineError::Storage)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| EngineError::Storage)?;
    Ok(rows)
}

#[allow(clippy::too_many_arguments)]
fn check_body_fts_canonical_to_physical(
    connection: &Connection,
    ci: u32,
    sp: u32,
    table_name: &str,
    missing_code: DataPlaneIntegrityFindingCodeV1,
    effective_at_epoch_s: i64,
    start_cursor: i64,
    start_hint_rowid: i64,
    start_hint_started: bool,
    check_dense: bool,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    if budget.unbounded && start_cursor == 0 && !start_hint_started {
        return check_body_fts_canonical_to_physical_unbounded(
            connection,
            table_name,
            missing_code,
            effective_at_epoch_s,
            check_dense,
            max_findings,
            budget,
            findings,
        );
    }
    let mut after_cursor = start_cursor;
    let mut hint_rowid = start_hint_rowid;
    let mut hint_started = start_hint_started;
    loop {
        let next_row: Option<(Option<i64>, Option<String>, Option<String>, Option<String>)> =
            connection
                .prepare_cached(NODE_BODY_OWNER_QUERY)
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![after_cursor, 1_i64], |row| {
                    Ok((
                        integer_value(row, 0),
                        text_value(row, 1),
                        text_value(row, 2),
                        text_value(row, 3),
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?;
        let Some((cursor_opt, revision, body, kind)) = next_row else {
            break;
        };
        budget.take(CursorPosition {
            ci,
            sp,
            li: after_cursor,
            li2: hint_rowid,
            si: u32::from(hint_started),
            ..CursorPosition::default()
        })?;
        let Some(cursor) = cursor_opt else {
            let item = finding(
                DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                DataPlaneIntegritySeverityV1::Error,
            );
            push_step_finding(findings, item, max_findings)?;
            break;
        };
        after_cursor = cursor;

        if owner_retention_at(
            connection,
            "node",
            cursor,
            effective_at_epoch_s,
            RetentionPurpose::Body,
        )? == OwnerRetention::RequiredMembership
        {
            let phys = find_body_fts_rows(
                connection,
                table_name,
                cursor,
                &mut hint_rowid,
                &mut hint_started,
            )?;
            if phys.is_empty() {
                let mut item = finding(missing_code, DataPlaneIntegritySeverityV1::Critical);
                item.write_cursor = u64::try_from(cursor).ok();
                item.artifact_revision_ids = revision.iter().cloned().collect();
                push_step_finding(findings, item, max_findings)?;
            } else if phys.len() != 1
                || phys[0].0.as_ref() != body.as_ref()
                || phys[0].1.as_ref() != kind.as_ref()
                || body.is_none()
                || kind.is_none()
            {
                let mut item = finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                );
                item.write_cursor = u64::try_from(cursor).ok();
                item.artifact_revision_ids = revision.iter().cloned().collect();
                push_step_finding(findings, item, max_findings)?;
            }
        }

        if check_dense {
            if let Ok(cursor_u64) = u64::try_from(cursor) {
                if owner_retention_at(
                    connection,
                    "node",
                    cursor,
                    effective_at_epoch_s,
                    RetentionPurpose::Dense { required: true },
                )? == OwnerRetention::RequiredMembership
                    && crate::projection_generation::dense_member_kind_at(
                        connection,
                        cursor_u64,
                        effective_at_epoch_s,
                    )?
                    .is_some()
                    && crate::projection_generation::physical_member_completion_at(
                        connection,
                        cursor_u64,
                        effective_at_epoch_s,
                        crate::ProjectionRuntimeStateV1::Absent,
                    )
                    .is_err()
                {
                    let (terminal, sidecar, physical, span): (bool, bool, bool, bool) = connection
                        .prepare_cached(
                            "SELECT \
                               EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1),\
                               EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor=?1),\
                               EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc l JOIN _fathomdb_vector_f32 f ON f.rowid=l.rowid WHERE l.rowid=?1),\
                               EXISTS(SELECT 1 FROM _fathomdb_vector_spans WHERE vector_rowid=?1 OR write_cursor=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                        })
                        .map_err(|_| EngineError::Storage)?;
                    let present = u8::from(terminal)
                        + u8::from(sidecar)
                        + u8::from(physical)
                        + u8::from(span);
                    let mut item = finding(
                        if (1..4).contains(&present) {
                            DataPlaneIntegrityFindingCodeV1::DenseProjectionPartial
                        } else {
                            DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                        },
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.write_cursor = Some(cursor_u64);
                    item.artifact_revision_ids = revision.into_iter().collect();
                    push_step_finding(findings, item, max_findings)?;
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn check_body_fts_canonical_to_physical_unbounded(
    connection: &Connection,
    table_name: &str,
    missing_code: DataPlaneIntegrityFindingCodeV1,
    effective_at_epoch_s: i64,
    check_dense: bool,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    let has_source_deps = source_dependencies_present(connection)?;
    let fts_sql =
        format!("SELECT rowid, write_cursor, body, kind FROM {table_name} ORDER BY rowid");
    let mut fts_stmt = connection.prepare(&fts_sql).map_err(|_| EngineError::Storage)?;
    let mut fts_stream = BodyFtsStream::new(&mut fts_stmt)?;

    let mut owner_stmt = connection
        .prepare(
            "SELECT n.write_cursor,r.revision_id,n.body,n.kind FROM canonical_nodes n \
             INDEXED BY canonical_nodes_write_cursor_idx \
             LEFT JOIN _fathomdb_artifact_revisions r \
               ON r.scope=n.scope AND r.artifact_class='node' AND r.write_cursor=n.write_cursor \
             WHERE n.write_cursor>0 ORDER BY n.write_cursor",
        )
        .map_err(|_| EngineError::Storage)?;
    let mut owner_rows = owner_stmt.query([]).map_err(|_| EngineError::Storage)?;
    while let Some(row) = owner_rows.next().map_err(|_| EngineError::Storage)? {
        let cursor_opt = integer_value(row, 0);
        let revision = text_value(row, 1);
        let body = text_value(row, 2);
        let kind = text_value(row, 3);
        budget.checked = budget.checked.saturating_add(1);
        let Some(cursor) = cursor_opt else {
            let item = finding(
                DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                DataPlaneIntegritySeverityV1::Error,
            );
            push_step_finding(findings, item, max_findings)?;
            break;
        };
        let body_required = if !has_source_deps {
            true
        } else {
            node_body_retention_fast(connection, cursor, effective_at_epoch_s, true)?
                == OwnerRetention::RequiredMembership
        };
        if body_required {
            let phys = fts_stream.take_rows_for_cursor(connection, table_name, cursor)?;
            if phys.is_empty() {
                let mut item = finding(missing_code, DataPlaneIntegritySeverityV1::Critical);
                item.write_cursor = u64::try_from(cursor).ok();
                item.artifact_revision_ids = revision.iter().cloned().collect();
                push_step_finding(findings, item, max_findings)?;
            } else if phys.len() != 1
                || phys[0].0.as_ref() != body.as_ref()
                || phys[0].1.as_ref() != kind.as_ref()
                || body.is_none()
                || kind.is_none()
            {
                let mut item = finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                );
                item.write_cursor = u64::try_from(cursor).ok();
                item.artifact_revision_ids = revision.iter().cloned().collect();
                push_step_finding(findings, item, max_findings)?;
            }
        }
        if check_dense {
            if let Ok(cursor_u64) = u64::try_from(cursor) {
                if owner_retention_at(
                    connection,
                    "node",
                    cursor,
                    effective_at_epoch_s,
                    RetentionPurpose::Dense { required: true },
                )? == OwnerRetention::RequiredMembership
                    && crate::projection_generation::dense_member_kind_at(
                        connection,
                        cursor_u64,
                        effective_at_epoch_s,
                    )?
                    .is_some()
                    && crate::projection_generation::physical_member_completion_at(
                        connection,
                        cursor_u64,
                        effective_at_epoch_s,
                        crate::ProjectionRuntimeStateV1::Absent,
                    )
                    .is_err()
                {
                    let (terminal, sidecar, physical, span): (bool, bool, bool, bool) = connection
                        .prepare_cached(
                            "SELECT \
                               EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1),\
                               EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor=?1),\
                               EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc l JOIN _fathomdb_vector_f32 f ON f.rowid=l.rowid WHERE l.rowid=?1),\
                               EXISTS(SELECT 1 FROM _fathomdb_vector_spans WHERE vector_rowid=?1 OR write_cursor=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                        })
                        .map_err(|_| EngineError::Storage)?;
                    let present = u8::from(terminal)
                        + u8::from(sidecar)
                        + u8::from(physical)
                        + u8::from(span);
                    let mut item = finding(
                        if (1..4).contains(&present) {
                            DataPlaneIntegrityFindingCodeV1::DenseProjectionPartial
                        } else {
                            DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                        },
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.write_cursor = Some(cursor_u64);
                    item.artifact_revision_ids = revision.into_iter().collect();
                    push_step_finding(findings, item, max_findings)?;
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn check_body_fts_physical_to_canonical(
    connection: &Connection,
    ci: u32,
    sp: u32,
    table_name: &str,
    entity_class: &'static str,
    effective_at_epoch_s: i64,
    start_rowid: i64,
    start_has_rowid: bool,
    start_max_cursor: Option<i64>,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    if budget.unbounded && !start_has_rowid {
        let has_source_deps = source_dependencies_present(connection)?;
        let scan_sql =
            format!("SELECT rowid, write_cursor, body, kind FROM {table_name} ORDER BY rowid");
        let dup_check_sql = format!(
            "SELECT EXISTS(SELECT 1 FROM {table_name} WHERE write_cursor = ?1 AND rowid < ?2)"
        );
        let mut stmt = connection.prepare(&scan_sql).map_err(|_| EngineError::Storage)?;
        let mut rows = stmt.query([]).map_err(|_| EngineError::Storage)?;
        let mut max_cursor: Option<i64> = None;
        let mut prev_cursor: Option<i64> = None;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            let rowid_opt = integer_value(row, 0);
            let cursor_opt = integer_value(row, 1);
            let body = text_value(row, 2);
            let kind = text_value(row, 3);
            budget.checked = budget.checked.saturating_add(1);
            let Some(rowid) = rowid_opt else {
                let item = finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                );
                push_step_finding(findings, item, max_findings)?;
                break;
            };
            let Some(cursor) = cursor_opt.filter(|c| *c >= 0) else {
                let item = finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                );
                push_step_finding(findings, item, max_findings)?;
                continue;
            };
            let retention = if entity_class == "node" {
                node_body_retention_fast(connection, cursor, effective_at_epoch_s, has_source_deps)?
            } else {
                owner_retention_at(
                    connection,
                    entity_class,
                    cursor,
                    effective_at_epoch_s,
                    RetentionPurpose::Body,
                )?
            };
            let out_of_order = max_cursor.is_some_and(|m| cursor <= m);
            let is_adjacent_dup = prev_cursor == Some(cursor);
            max_cursor = Some(max_cursor.map_or(cursor, |m| m.max(cursor)));
            prev_cursor = Some(cursor);
            if retention == OwnerRetention::RequiredMembership {
                if out_of_order && !is_adjacent_dup {
                    let has_earlier_dup: bool = connection
                        .prepare_cached(&dup_check_sql)
                        .map_err(|_| EngineError::Storage)?
                        .query_row(rusqlite::params![cursor, rowid], |r| r.get::<_, bool>(0))
                        .map_err(|_| EngineError::Storage)?;
                    if has_earlier_dup {
                        let mut item = finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        );
                        item.write_cursor = u64::try_from(cursor).ok();
                        push_step_finding(findings, item, max_findings)?;
                    }
                }
                continue;
            }
            if let Some(item) = body_residue_finding(
                connection,
                entity_class,
                cursor,
                body.as_deref(),
                kind.as_deref(),
                effective_at_epoch_s,
            )? {
                push_step_finding(findings, item, max_findings)?;
            }
        }
        return Ok(());
    }
    let mut after_rowid = start_rowid;
    let mut has_rowid = start_has_rowid;
    let mut max_cursor: Option<i64> = start_max_cursor;
    let mut prev_cursor: Option<i64> = if has_rowid {
        connection
            .prepare_cached(&format!("SELECT write_cursor FROM {table_name} WHERE rowid = ?1"))
            .map_err(|_| EngineError::Storage)?
            .query_row([after_rowid], |row| Ok(integer_value(row, 0)))
            .optional()
            .map_err(|_| EngineError::Storage)?
            .flatten()
    } else {
        None
    };
    let scan_ge_sql = format!(
        "SELECT rowid, write_cursor, body, kind FROM {table_name} \
         WHERE rowid >= ?1 ORDER BY rowid LIMIT 1"
    );
    let scan_gt_sql = format!(
        "SELECT rowid, write_cursor, body, kind FROM {table_name} \
         WHERE rowid > ?1 ORDER BY rowid LIMIT 1"
    );
    let dup_check_sql =
        format!("SELECT EXISTS(SELECT 1 FROM {table_name} WHERE write_cursor = ?1 AND rowid < ?2)");
    loop {
        let scan_sql = if has_rowid { &scan_gt_sql } else { &scan_ge_sql };
        let next_row: Option<(Option<i64>, Option<i64>, Option<String>, Option<String>)> =
            connection
                .prepare_cached(scan_sql)
                .map_err(|_| EngineError::Storage)?
                .query_row([after_rowid], |row| {
                    Ok((
                        integer_value(row, 0),
                        integer_value(row, 1),
                        text_value(row, 2),
                        text_value(row, 3),
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?;
        let Some((rowid_opt, cursor_opt, body, kind)) = next_row else {
            break;
        };
        budget.take(CursorPosition {
            ci,
            sp,
            li: after_rowid,
            li2: max_cursor.unwrap_or(FIRST_SQLITE_ROWID),
            si: u32::from(has_rowid),
            ..CursorPosition::default()
        })?;
        let Some(rowid) = rowid_opt else {
            let item = finding(
                DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                DataPlaneIntegritySeverityV1::Error,
            );
            push_step_finding(findings, item, max_findings)?;
            break;
        };
        after_rowid = rowid;
        has_rowid = true;
        let Some(cursor) = cursor_opt.filter(|c| *c >= 0) else {
            let item = finding(
                DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                DataPlaneIntegritySeverityV1::Error,
            );
            push_step_finding(findings, item, max_findings)?;
            continue;
        };

        let retention = owner_retention_at(
            connection,
            entity_class,
            cursor,
            effective_at_epoch_s,
            RetentionPurpose::Body,
        )?;
        let out_of_order = max_cursor.is_some_and(|m| cursor <= m);
        let is_adjacent_dup = prev_cursor == Some(cursor);
        max_cursor = Some(max_cursor.map_or(cursor, |m| m.max(cursor)));
        prev_cursor = Some(cursor);
        if retention == OwnerRetention::RequiredMembership {
            // Phase 1 (`find_body_fts_rows`) already verified body/kind equality and
            // adjacent duplicate rows. Report ONLY non-adjacent out-of-order duplicates
            // here so adjacent duplicates are never double-reported (2x).
            if out_of_order && !is_adjacent_dup {
                let has_earlier_dup: bool = connection
                    .prepare_cached(&dup_check_sql)
                    .map_err(|_| EngineError::Storage)?
                    .query_row(rusqlite::params![cursor, rowid], |r| r.get::<_, bool>(0))
                    .map_err(|_| EngineError::Storage)?;
                if has_earlier_dup {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.write_cursor = u64::try_from(cursor).ok();
                    push_step_finding(findings, item, max_findings)?;
                }
            }
            continue;
        }
        if let Some(item) = body_residue_finding(
            connection,
            entity_class,
            cursor,
            body.as_deref(),
            kind.as_deref(),
            effective_at_epoch_s,
        )? {
            push_step_finding(findings, item, max_findings)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn check_dense_physical_table(
    connection: &Connection,
    ci: u32,
    sp: u32,
    table_idx: u32,
    effective_at_epoch_s: i64,
    start_rowid: i64,
    start_has_rowid: bool,
    for_generation_check: bool,
    generation_id: Option<&str>,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    let mut after_rowid = start_rowid;
    let mut has_rowid = start_has_rowid;
    let (scan_ge_sql, scan_gt_sql) = match table_idx {
        0 => (
            "SELECT rowid, write_cursor FROM _fathomdb_projection_terminal WHERE rowid >= ?1 ORDER BY rowid LIMIT 1",
            "SELECT rowid, write_cursor FROM _fathomdb_projection_terminal WHERE rowid > ?1 ORDER BY rowid LIMIT 1",
        ),
        1 => (
            "SELECT rowid, write_cursor FROM _fathomdb_vector_rows WHERE rowid >= ?1 ORDER BY rowid LIMIT 1",
            "SELECT rowid, write_cursor FROM _fathomdb_vector_rows WHERE rowid > ?1 ORDER BY rowid LIMIT 1",
        ),
        2 => (
            "SELECT vector_rowid, write_cursor FROM _fathomdb_vector_spans WHERE vector_rowid >= ?1 ORDER BY vector_rowid LIMIT 1",
            "SELECT vector_rowid, write_cursor FROM _fathomdb_vector_spans WHERE vector_rowid > ?1 ORDER BY vector_rowid LIMIT 1",
        ),
        3 => (
            "SELECT rowid, rowid FROM _fathomdb_vector_row_loc WHERE rowid >= ?1 ORDER BY rowid LIMIT 1",
            "SELECT rowid, rowid FROM _fathomdb_vector_row_loc WHERE rowid > ?1 ORDER BY rowid LIMIT 1",
        ),
        _ => (
            "SELECT rowid, rowid FROM _fathomdb_vector_f32 WHERE rowid >= ?1 ORDER BY rowid LIMIT 1",
            "SELECT rowid, rowid FROM _fathomdb_vector_f32 WHERE rowid > ?1 ORDER BY rowid LIMIT 1",
        ),
    };

    loop {
        let scan_sql = if has_rowid { scan_gt_sql } else { scan_ge_sql };
        let next_row: Option<(Option<i64>, Option<i64>)> = connection
            .prepare_cached(scan_sql)
            .map_err(|_| EngineError::Storage)?
            .query_row([after_rowid], |row| Ok((integer_value(row, 0), integer_value(row, 1))))
            .optional()
            .map_err(|_| EngineError::Storage)?;
        let Some((rowid_opt, cursor_opt)) = next_row else {
            break;
        };
        budget.take(CursorPosition {
            ci,
            sp,
            li: after_rowid,
            si: u32::from(has_rowid),
            ..CursorPosition::default()
        })?;
        let Some(rowid) = rowid_opt else {
            let mut item = finding(
                if for_generation_check {
                    DataPlaneIntegrityFindingCodeV1::ProjectionMemberCorrupt
                } else {
                    DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                },
                DataPlaneIntegritySeverityV1::Error,
            );
            if let Some(gen_id) = generation_id {
                item.projection_generation_id = Some(gen_id.to_string());
            }
            push_step_finding(findings, item, max_findings)?;
            break;
        };
        after_rowid = rowid;
        has_rowid = true;
        let Some(cursor) =
            cursor_opt.filter(|c| *c >= 0 && rowid >= 0 && (table_idx >= 2 || rowid == *c))
        else {
            let mut item = finding(
                if for_generation_check {
                    DataPlaneIntegrityFindingCodeV1::ProjectionMemberCorrupt
                } else {
                    DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                },
                DataPlaneIntegritySeverityV1::Error,
            );
            if let Some(gen_id) = generation_id {
                item.projection_generation_id = Some(gen_id.to_string());
            }
            push_step_finding(findings, item, max_findings)?;
            continue;
        };

        // Deduplicate across the 4 dense tables without any BTreeSet in RAM:
        // process each cursor only in the FIRST table where it appears.
        let seen_earlier = match table_idx {
            0 => false,
            1 => connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([cursor], |r| r.get::<_, bool>(0))
                .map_err(|_| EngineError::Storage)?,
            2 => connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1) \
                     OR EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor=?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([cursor], |r| r.get::<_, bool>(0))
                .map_err(|_| EngineError::Storage)?,
            3 => connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1) \
                     OR EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor=?1) \
                     OR EXISTS(SELECT 1 FROM _fathomdb_vector_spans WHERE write_cursor=?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([cursor], |r| r.get::<_, bool>(0))
                .map_err(|_| EngineError::Storage)?,
            _ => connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1) \
                     OR EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor=?1) \
                     OR EXISTS(SELECT 1 FROM _fathomdb_vector_spans WHERE write_cursor=?1) \
                     OR EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc WHERE rowid=?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([cursor], |r| r.get::<_, bool>(0))
                .map_err(|_| EngineError::Storage)?,
        };
        if seen_earlier {
            continue;
        }
        // Within `_fathomdb_vector_spans`, multiple spans can share a `write_cursor`:
        // only evaluate on the lowest `vector_rowid` for that `write_cursor`.
        if table_idx == 2 {
            let earlier_span: bool = connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_spans \
                     WHERE write_cursor=?1 AND vector_rowid<?2)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![cursor, rowid], |r| r.get(0))
                .map_err(|_| EngineError::Storage)?;
            if earlier_span {
                continue;
            }
        }

        let cursor_u64 = u64::try_from(cursor).map_err(|_| EngineError::Storage)?;
        let expected = crate::projection_generation::dense_member_kind_at(
            connection,
            cursor_u64,
            effective_at_epoch_s,
        )?;

        if for_generation_check {
            if expected.is_none() {
                let (node_exists, edge_exists): (bool, bool) = connection
                    .prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1), \
                         EXISTS(SELECT 1 FROM canonical_edges WHERE write_cursor=?1)",
                    )
                    .map_err(|_| EngineError::Storage)?
                    .query_row([cursor], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(|_| EngineError::Storage)?;
                let artifact_class = if node_exists {
                    Some("node")
                } else if edge_exists {
                    Some("edge")
                } else {
                    None
                };
                if artifact_class == Some("edge")
                    && edge_is_legitimate_bodyless_terminal_only(
                        connection,
                        cursor,
                        effective_at_epoch_s,
                    )?
                {
                    continue;
                }
                if artifact_class == Some("node")
                    && node_is_legitimate_non_vector_terminal_only(
                        connection,
                        cursor,
                        effective_at_epoch_s,
                    )?
                {
                    continue;
                }
                if artifact_class.is_none()
                    && non_canonical_is_legitimate_terminal_only(connection, cursor)?
                {
                    continue;
                }
                let retention = if let Some(class) = artifact_class {
                    owner_retention_at(
                        connection,
                        class,
                        cursor,
                        effective_at_epoch_s,
                        RetentionPurpose::Dense { required: false },
                    )?
                } else {
                    OwnerRetention::CanonicalOwnerMissing
                };
                let expected_kind = if artifact_class == Some("edge") {
                    Some("edge_fact".to_string())
                } else if artifact_class == Some("node") {
                    connection
                        .prepare_cached("SELECT kind FROM canonical_nodes WHERE write_cursor=?1")
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |row| Ok(text_value(row, 0)))
                        .map_err(|_| EngineError::Storage)?
                } else {
                    None
                };
                let accepted_retained = retention == OwnerRetention::LegitimateRetained
                    && expected_kind
                        .as_deref()
                        .map(|k| dense_physical_shape(connection, cursor, k))
                        .transpose()?
                        .is_some_and(|shape| shape.complete || shape.terminal_only);
                if accepted_retained {
                    continue;
                }
            }
            let member_valid = expected.is_some()
                && crate::projection_generation::physical_member_completion_at(
                    connection,
                    cursor_u64,
                    effective_at_epoch_s,
                    crate::ProjectionRuntimeStateV1::Absent,
                )
                .is_ok();
            if !member_valid {
                let revision = revision_for_cursor(connection, cursor)?;
                let mut item = finding(
                    DataPlaneIntegrityFindingCodeV1::ProjectionMemberCorrupt,
                    DataPlaneIntegritySeverityV1::Error,
                );
                item.projection_generation_id = generation_id.map(ToOwned::to_owned);
                item.artifact_revision_ids = revision.into_iter().collect();
                item.write_cursor = Some(cursor_u64);
                push_step_finding(findings, item, max_findings)?;
            }
        } else if expected.is_none() {
            let (node_exists, edge_exists): (bool, bool) = connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1), \
                     EXISTS(SELECT 1 FROM canonical_edges WHERE write_cursor=?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([cursor], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|_| EngineError::Storage)?;
            let artifact_class = if node_exists {
                Some("node")
            } else if edge_exists {
                Some("edge")
            } else {
                None
            };
            let expected_kind = if artifact_class == Some("edge") {
                "edge_fact".to_string()
            } else if artifact_class == Some("node") {
                connection
                    .prepare_cached("SELECT kind FROM canonical_nodes WHERE write_cursor=?1")
                    .map_err(|_| EngineError::Storage)?
                    .query_row([cursor], |row| Ok(text_value(row, 0)))
                    .map_err(|_| EngineError::Storage)?
                    .unwrap_or_default()
            } else {
                String::new()
            };
            if artifact_class == Some("edge")
                && edge_is_legitimate_bodyless_terminal_only(
                    connection,
                    cursor,
                    effective_at_epoch_s,
                )?
            {
                continue;
            }
            if artifact_class == Some("node")
                && node_is_legitimate_non_vector_terminal_only(
                    connection,
                    cursor,
                    effective_at_epoch_s,
                )?
            {
                continue;
            }
            if artifact_class.is_none()
                && non_canonical_is_legitimate_terminal_only(connection, cursor)?
            {
                continue;
            }
            let retention = if let Some(class) = artifact_class {
                owner_retention_at(
                    connection,
                    class,
                    cursor,
                    effective_at_epoch_s,
                    RetentionPurpose::Dense { required: false },
                )?
            } else {
                OwnerRetention::CanonicalOwnerMissing
            };
            let shape = matches!(
                retention,
                OwnerRetention::RequiredMembership | OwnerRetention::LegitimateRetained
            )
            .then(|| dense_physical_shape(connection, cursor, &expected_kind))
            .transpose()?;
            if retention == OwnerRetention::LegitimateRetained
                && shape.as_ref().is_some_and(|s| s.complete || s.terminal_only)
            {
                continue;
            }
            let mut item = finding(
                match retention {
                    OwnerRetention::CanonicalOwnerMissing => {
                        DataPlaneIntegrityFindingCodeV1::DenseProjectionOwnerMissing
                    }
                    OwnerRetention::GovernedPruningResidue => {
                        DataPlaneIntegrityFindingCodeV1::DenseProjectionOutsideMembership
                    }
                    OwnerRetention::RequiredMembership | OwnerRetention::LegitimateRetained => {
                        if shape.as_ref().is_some_and(|s| (1..4).contains(&s.present_count)) {
                            DataPlaneIntegrityFindingCodeV1::DenseProjectionPartial
                        } else {
                            DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                        }
                    }
                },
                match retention {
                    OwnerRetention::CanonicalOwnerMissing
                    | OwnerRetention::GovernedPruningResidue => {
                        DataPlaneIntegritySeverityV1::Critical
                    }
                    OwnerRetention::RequiredMembership | OwnerRetention::LegitimateRetained => {
                        DataPlaneIntegritySeverityV1::Error
                    }
                },
            );
            item.write_cursor = Some(cursor_u64);
            if let Some(class) = artifact_class {
                let revision = revision_for_owner(connection, class, cursor)?;
                item.artifact_revision_ids = revision.into_iter().collect();
            }
            push_step_finding(findings, item, max_findings)?;
        }
    }
    Ok(())
}

fn run_active_searchable_orphans(
    connection: &Connection,
    ci: u32,
    resume_pos: Option<&CursorPosition>,
    effective_at_epoch_s: i64,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<u32, StepAbort> {
    let start = budget.checked;
    let start_sp = resume_pos.map_or(0, |p| p.sp);
    let resume_li = |sp: u32, default: i64| -> i64 {
        if resume_pos.is_some_and(|p| p.sp == sp) {
            resume_pos.unwrap().li
        } else {
            default
        }
    };

    let mut registry_snapshot = BTreeMap::new();
    if start_sp == 0 {
        let mut stmt = connection
            .prepare(
                "SELECT entity_class, name FROM _fathomdb_projection_registry \
                 ORDER BY entity_class, name",
            )
            .map_err(|_| EngineError::Storage)?;
        let keys = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|_| EngineError::Storage)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| EngineError::Storage)?;
        drop(stmt);
        let start_idx = resume_pos.map_or(0usize, |p| p.si as usize);
        for (idx, (ec_raw, name)) in keys.into_iter().enumerate() {
            if idx >= start_idx {
                budget.take(CursorPosition {
                    ci,
                    sp: 0,
                    si: idx as u32,
                    ..CursorPosition::default()
                })?;
            }
            let ec = crate::PropertyEntityClass::parse(&ec_raw).ok_or(EngineError::Storage)?;
            let stored = crate::load_projection_registry_row(connection, ec, &name)
                .map_err(|_| EngineError::Storage)?
                .ok_or(EngineError::Storage)?;
            registry_snapshot.insert((ec, name), stored);
        }
    } else {
        registry_snapshot = load_registry_snapshot(connection)?;
    }

    let dense_enabled = dense_authority_enabled(connection)?;

    // sp = 1: canonical_nodes -> search_index + dense membership
    if start_sp <= 1 {
        let h_rid = if resume_pos.is_some_and(|p| p.sp == 1) {
            resume_pos.unwrap().li2
        } else {
            FIRST_SQLITE_ROWID
        };
        let h_started = resume_pos.is_some_and(|p| p.sp == 1 && p.si > 0);
        check_body_fts_canonical_to_physical(
            connection,
            ci,
            1,
            "search_index",
            DataPlaneIntegrityFindingCodeV1::NodeBodyFtsMissing,
            effective_at_epoch_s,
            resume_li(1, 0),
            h_rid,
            h_started,
            dense_enabled,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 2: search_index physical -> canonical
    if start_sp <= 2 {
        let resumed_max = resume_pos
            .filter(|p| p.sp == 2 && p.si > 0 && p.li2 != FIRST_SQLITE_ROWID)
            .map(|p| p.li2);
        check_body_fts_physical_to_canonical(
            connection,
            ci,
            2,
            "search_index",
            "node",
            effective_at_epoch_s,
            resume_li(2, FIRST_SQLITE_ROWID),
            resume_pos.is_some_and(|p| p.sp == 2 && p.si > 0),
            resumed_max,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 3: canonical_nodes -> search_index_v2
    if start_sp <= 3 {
        let h_rid = if resume_pos.is_some_and(|p| p.sp == 3) {
            resume_pos.unwrap().li2
        } else {
            FIRST_SQLITE_ROWID
        };
        let h_started = resume_pos.is_some_and(|p| p.sp == 3 && p.si > 0);
        check_body_fts_canonical_to_physical(
            connection,
            ci,
            3,
            "search_index_v2",
            DataPlaneIntegrityFindingCodeV1::NodeBodyFtsV2Missing,
            effective_at_epoch_s,
            resume_li(3, 0),
            h_rid,
            h_started,
            false,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 4: search_index_v2 physical -> canonical
    if start_sp <= 4 {
        let resumed_max = resume_pos
            .filter(|p| p.sp == 4 && p.si > 0 && p.li2 != FIRST_SQLITE_ROWID)
            .map(|p| p.li2);
        check_body_fts_physical_to_canonical(
            connection,
            ci,
            4,
            "search_index_v2",
            "node",
            effective_at_epoch_s,
            resume_li(4, FIRST_SQLITE_ROWID),
            resume_pos.is_some_and(|p| p.sp == 4 && p.si > 0),
            resumed_max,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 5: canonical_edges -> search_index_edges + dense edge membership
    if start_sp <= 5 {
        let mut after_cursor = resume_li(5, 0);
        let mut hint_rowid = if resume_pos.is_some_and(|p| p.sp == 5) {
            resume_pos.unwrap().li2
        } else {
            FIRST_SQLITE_ROWID
        };
        let mut hint_started = resume_pos.is_some_and(|p| p.sp == 5 && p.si > 0);
        loop {
            let next_row: Option<(
                Option<i64>,
                Option<String>,
                Option<String>,
                Option<String>,
                NullableValue<i64>,
                NullableValue<i64>,
            )> = connection
                .prepare_cached(EDGE_BODY_OWNER_QUERY)
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![after_cursor, 1_i64], |row| {
                    Ok((
                        integer_value(row, 0),
                        text_value(row, 1),
                        text_value(row, 2),
                        text_value(row, 3),
                        nullable_integer_value(row, 4),
                        nullable_integer_value(row, 5),
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let Some((cursor_opt, revision, body, kind, _superseded, _t_invalid)) = next_row else {
                break;
            };
            budget.take(CursorPosition {
                ci,
                sp: 5,
                li: after_cursor,
                li2: hint_rowid,
                si: u32::from(hint_started),
                ..CursorPosition::default()
            })?;
            let Some(cursor) = cursor_opt else {
                let item = finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                );
                push_step_finding(findings, item, max_findings)?;
                break;
            };
            after_cursor = cursor;

            if owner_retention_at(
                connection,
                "edge",
                cursor,
                effective_at_epoch_s,
                RetentionPurpose::Body,
            )? == OwnerRetention::RequiredMembership
            {
                let phys = find_body_fts_rows(
                    connection,
                    "search_index_edges",
                    cursor,
                    &mut hint_rowid,
                    &mut hint_started,
                )?;
                if phys.is_empty() {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::EdgeBodyFtsMissing,
                        DataPlaneIntegritySeverityV1::Critical,
                    );
                    item.write_cursor = u64::try_from(cursor).ok();
                    item.artifact_revision_ids = revision.iter().cloned().collect();
                    push_step_finding(findings, item, max_findings)?;
                } else if phys.len() != 1
                    || phys[0].0.as_ref() != body.as_ref()
                    || phys[0].1.as_ref() != kind.as_ref()
                    || kind.is_none()
                {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.write_cursor = u64::try_from(cursor).ok();
                    item.artifact_revision_ids = revision.iter().cloned().collect();
                    push_step_finding(findings, item, max_findings)?;
                }
            }

            if dense_enabled {
                if let Ok(cursor_u64) = u64::try_from(cursor) {
                    if owner_retention_at(
                        connection,
                        "edge",
                        cursor,
                        effective_at_epoch_s,
                        RetentionPurpose::Dense { required: true },
                    )? == OwnerRetention::RequiredMembership
                        && crate::projection_generation::dense_member_kind_at(
                            connection,
                            cursor_u64,
                            effective_at_epoch_s,
                        )?
                        .is_some()
                        && crate::projection_generation::physical_member_completion_at(
                            connection,
                            cursor_u64,
                            effective_at_epoch_s,
                            crate::ProjectionRuntimeStateV1::Absent,
                        )
                        .is_err()
                    {
                        let (terminal, sidecar, physical, span): (bool, bool, bool, bool) =
                            connection
                                .prepare_cached(
                                    "SELECT \
                                       EXISTS(SELECT 1 FROM _fathomdb_projection_terminal WHERE write_cursor=?1),\
                                       EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE write_cursor=?1),\
                                       EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc l JOIN _fathomdb_vector_f32 f ON f.rowid=l.rowid WHERE l.rowid=?1),\
                                       EXISTS(SELECT 1 FROM _fathomdb_vector_spans WHERE vector_rowid=?1 OR write_cursor=?1)",
                                )
                                .map_err(|_| EngineError::Storage)?
                                .query_row([cursor], |row| {
                                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                                })
                                .map_err(|_| EngineError::Storage)?;
                        let present = u8::from(terminal)
                            + u8::from(sidecar)
                            + u8::from(physical)
                            + u8::from(span);
                        let mut item = finding(
                            if (1..4).contains(&present) {
                                DataPlaneIntegrityFindingCodeV1::DenseProjectionPartial
                            } else {
                                DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                            },
                            DataPlaneIntegritySeverityV1::Error,
                        );
                        item.write_cursor = Some(cursor_u64);
                        item.artifact_revision_ids = revision.into_iter().collect();
                        push_step_finding(findings, item, max_findings)?;
                    }
                }
            }
        }
    }

    // sp = 6: search_index_edges physical -> canonical
    if start_sp <= 6 {
        let resumed_max = resume_pos
            .filter(|p| p.sp == 6 && p.si > 0 && p.li2 != FIRST_SQLITE_ROWID)
            .map(|p| p.li2);
        check_body_fts_physical_to_canonical(
            connection,
            ci,
            6,
            "search_index_edges",
            "edge",
            effective_at_epoch_s,
            resume_li(6, FIRST_SQLITE_ROWID),
            resume_pos.is_some_and(|p| p.sp == 6 && p.si > 0),
            resumed_max,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 7..=10: physical dense tables -> canonical
    for table_idx in 0..4u32 {
        let sp = 7 + table_idx;
        if start_sp <= sp {
            check_dense_physical_table(
                connection,
                ci,
                sp,
                table_idx,
                effective_at_epoch_s,
                resume_li(sp, FIRST_SQLITE_ROWID),
                resume_pos.is_some_and(|p| p.sp == sp && p.si > 0),
                false,
                None,
                max_findings,
                budget,
                findings,
            )?;
        }
    }

    // sp = 11: canonical_nodes -> canonical_attributes + property_search_index + canonical_property_values
    // Iterates in (declaration_order, cursor_order) via `(si = prop_idx, li = after_cursor)`.
    let node_projs: Vec<(&String, &crate::StoredProjection)> = registry_snapshot
        .iter()
        .filter(|((ec, _), stored)| {
            *ec == crate::PropertyEntityClass::Node
                && (stored.wants_eav()
                    || stored.wants_property_fts()
                    || stored.wants_property_value())
        })
        .map(|((_, name), stored)| (name, stored))
        .collect();

    if start_sp <= 11 && !node_projs.is_empty() {
        if budget.unbounded && resume_pos.is_none() {
            check_node_attributes_unbounded(
                connection,
                &node_projs,
                effective_at_epoch_s,
                max_findings,
                budget,
                findings,
            )?;
        } else {
            let has_source_deps = source_dependencies_present(connection)?;
            let start_prop_idx = if resume_pos.is_some_and(|p| p.sp == 11) {
                resume_pos.unwrap().si as usize
            } else {
                0
            };
            for (prop_idx, (name, stored)) in node_projs.iter().enumerate().skip(start_prop_idx) {
                let resumed_this_prop =
                    resume_pos.is_some_and(|p| p.sp == 11 && p.si as usize == prop_idx);
                let mut after_cursor = if resumed_this_prop { resume_pos.unwrap().li } else { 0 };
                let mut prop_fts_hint_rowid =
                    if resumed_this_prop { resume_pos.unwrap().li2 } else { FIRST_SQLITE_ROWID };
                let mut prop_fts_hint_started = prop_fts_hint_rowid > FIRST_SQLITE_ROWID;
                let mut prop_fts_eof_from_start = false;
                let prop_fts_started_at_beginning = !resumed_this_prop && !prop_fts_hint_started;
                loop {
                    let next_row: Option<(
                        i64,
                        Option<String>,
                        String,
                        Option<crate::PropertyMap>,
                        String,
                        Option<i64>,
                    )> = connection
                        .prepare_cached(ATTRIBUTE_OWNER_QUERY)
                        .map_err(|_| EngineError::Storage)?
                        .query_row(rusqlite::params![after_cursor, 1_i64], |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, Option<String>>(1)?,
                                row.get::<_, String>(2)?,
                                crate::properties::decode_properties_row_col(row, 3)?,
                                row.get::<_, String>(4)?,
                                row.get::<_, Option<i64>>(5)?,
                            ))
                        })
                        .optional()
                        .map_err(|_| EngineError::Storage)?;
                    let Some((cursor, revision, body, properties, state, superseded_at)) = next_row
                    else {
                        break;
                    };
                    budget.take(CursorPosition {
                        ci,
                        sp: 11,
                        li: after_cursor,
                        li2: prop_fts_hint_rowid,
                        si: prop_idx as u32,
                        ..CursorPosition::default()
                    })?;
                    after_cursor = cursor;
                    if state != "active" || superseded_at.is_some() {
                        continue;
                    }
                    let cursor_u64 = u64::try_from(cursor).map_err(|_| EngineError::Storage)?;
                    if has_source_deps
                        && !crate::dependency_closure::projection_owner_is_eligible_at(
                            connection,
                            cursor_u64,
                            effective_at_epoch_s,
                        )?
                    {
                        continue;
                    }
                    let expected_scalar = if stored.wants_eav() || stored.wants_property_fts() {
                        crate::extract_scalar_attribute_with_properties(
                            connection,
                            &body,
                            properties.as_ref(),
                            name,
                            stored,
                        )
                        .map_err(|_| EngineError::Storage)?
                    } else {
                        None
                    };
                    if stored.wants_eav() {
                        if let Some(expected_val) = expected_scalar.as_ref() {
                            let mut stmt = connection
                                .prepare_cached(
                                    "SELECT attr_value FROM canonical_attributes \
                                     WHERE write_cursor=?1 AND attr_name=?2",
                                )
                                .map_err(|_| EngineError::Storage)?;
                            let actuals = stmt
                                .query_map(rusqlite::params![cursor, name.as_str()], |r| {
                                    Ok(text_value(r, 0))
                                })
                                .map_err(|_| EngineError::Storage)?
                                .collect::<rusqlite::Result<Vec<_>>>()
                                .map_err(|_| EngineError::Storage)?;
                            if actuals.is_empty() {
                                let mut item = finding(
                                    DataPlaneIntegrityFindingCodeV1::CanonicalAttributeMissing,
                                    DataPlaneIntegritySeverityV1::Critical,
                                );
                                item.write_cursor = Some(cursor_u64);
                                item.artifact_revision_ids = revision.iter().cloned().collect();
                                push_step_finding(findings, item, max_findings)?;
                            } else if actuals.len() != 1
                                || actuals[0].as_deref() != Some(expected_val.as_str())
                            {
                                let mut item = finding(
                                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                                    DataPlaneIntegritySeverityV1::Error,
                                );
                                item.write_cursor = Some(cursor_u64);
                                item.artifact_revision_ids = revision.iter().cloned().collect();
                                push_step_finding(findings, item, max_findings)?;
                            }
                        }
                    }
                    if stored.wants_property_fts() {
                        if let Some(expected_val) = expected_scalar.as_ref() {
                            let actuals = find_property_fts_rows(
                                connection,
                                cursor,
                                name.as_str(),
                                &mut prop_fts_hint_rowid,
                                &mut prop_fts_hint_started,
                                &mut prop_fts_eof_from_start,
                                prop_fts_started_at_beginning,
                            )?;
                            if actuals.is_empty() {
                                let mut item = finding(
                                    DataPlaneIntegrityFindingCodeV1::PropertyFtsMissing,
                                    DataPlaneIntegritySeverityV1::Critical,
                                );
                                item.write_cursor = Some(cursor_u64);
                                item.artifact_revision_ids = revision.iter().cloned().collect();
                                push_step_finding(findings, item, max_findings)?;
                            } else if actuals.len() != 1
                                || actuals[0].as_deref() != Some(expected_val.as_str())
                            {
                                let mut item = finding(
                                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                                    DataPlaneIntegritySeverityV1::Error,
                                );
                                item.write_cursor = Some(cursor_u64);
                                item.artifact_revision_ids = revision.iter().cloned().collect();
                                push_step_finding(findings, item, max_findings)?;
                            }
                        }
                    }
                    if stored.wants_property_value() {
                        if let Some(expected_pv) =
                            crate::projection_registry::extract_typed_node_property(
                                connection,
                                &body,
                                properties.as_ref(),
                                name,
                                stored,
                            )
                            .map_err(|_| EngineError::Storage)?
                        {
                            let phys: Option<(
                                Option<String>,
                                Option<String>,
                                rusqlite::types::Value,
                                Option<i64>,
                            )> = connection
                                .prepare_cached(
                                    "SELECT value_type, text_val, num_val, bool_val \
                                     FROM canonical_property_values \
                                     WHERE entity_class='node' AND write_cursor=?1 AND attr_name=?2",
                                )
                                .map_err(|_| EngineError::Storage)?
                                .query_row(rusqlite::params![cursor, name.as_str()], |row| {
                                    Ok((
                                        text_value(row, 0),
                                        text_value(row, 1),
                                        row.get::<_, rusqlite::types::Value>(2)?,
                                        integer_value(row, 3),
                                    ))
                                })
                                .optional()
                                .map_err(|_| EngineError::Storage)?;
                            match phys {
                                None => {
                                    let mut item = finding(
                                        DataPlaneIntegrityFindingCodeV1::CanonicalAttributeMissing,
                                        DataPlaneIntegritySeverityV1::Critical,
                                    );
                                    item.write_cursor = Some(cursor_u64);
                                    item.artifact_revision_ids = revision.iter().cloned().collect();
                                    push_step_finding(findings, item, max_findings)?;
                                }
                                Some((vt, tv, nv, bv)) => {
                                    let matched = property_value_row_matches(
                                        &expected_pv,
                                        vt.as_deref(),
                                        tv.as_deref(),
                                        &nv,
                                        bv,
                                    );
                                    if !matched {
                                        let mut item = finding(
                                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                                            DataPlaneIntegritySeverityV1::Error,
                                        );
                                        item.write_cursor = Some(cursor_u64);
                                        item.artifact_revision_ids =
                                            revision.iter().cloned().collect();
                                        push_step_finding(findings, item, max_findings)?;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // sp = 12: canonical_edges -> canonical_property_values
    let edge_projs: Vec<(&String, &crate::StoredProjection)> = registry_snapshot
        .iter()
        .filter(|((ec, _), stored)| {
            *ec == crate::PropertyEntityClass::Edge && stored.wants_property_value()
        })
        .map(|((_, name), stored)| (name, stored))
        .collect();

    if start_sp <= 12 && !edge_projs.is_empty() {
        let mut after_cursor = resume_li(12, 0);
        loop {
            let next_row: Option<(
                i64,
                Option<String>,
                Option<i64>,
                Option<i64>,
                Option<crate::PropertyMap>,
            )> = connection
                .prepare_cached(EDGE_BODY_OWNER_QUERY)
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![after_cursor, 1_i64], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        crate::properties::decode_properties_row_col(row, 6)?,
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let Some((cursor, revision, superseded_at, _t_invalid, properties)) = next_row else {
                break;
            };
            budget.take(CursorPosition {
                ci,
                sp: 12,
                li: after_cursor,
                ..CursorPosition::default()
            })?;
            after_cursor = cursor;
            if superseded_at.is_some() {
                continue;
            }
            let cursor_u64 = u64::try_from(cursor).map_err(|_| EngineError::Storage)?;
            if !crate::dependency_closure::projection_owner_is_eligible_at(
                connection,
                cursor_u64,
                effective_at_epoch_s,
            )? {
                continue;
            }
            for (name, _stored) in &edge_projs {
                if let Some(expected_pv) = properties.as_ref().and_then(|m| m.get(name.as_str())) {
                    let phys: Option<(
                        Option<String>,
                        Option<String>,
                        rusqlite::types::Value,
                        Option<i64>,
                    )> = connection
                        .prepare_cached(
                            "SELECT value_type, text_val, num_val, bool_val \
                                 FROM canonical_property_values \
                                 WHERE entity_class='edge' AND write_cursor=?1 AND attr_name=?2",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row(rusqlite::params![cursor, name.as_str()], |row| {
                            Ok((
                                text_value(row, 0),
                                text_value(row, 1),
                                row.get::<_, rusqlite::types::Value>(2)?,
                                integer_value(row, 3),
                            ))
                        })
                        .optional()
                        .map_err(|_| EngineError::Storage)?;
                    match phys {
                        None => {
                            let mut item = finding(
                                DataPlaneIntegrityFindingCodeV1::CanonicalAttributeMissing,
                                DataPlaneIntegritySeverityV1::Critical,
                            );
                            item.write_cursor = Some(cursor_u64);
                            item.artifact_revision_ids = revision.iter().cloned().collect();
                            push_step_finding(findings, item, max_findings)?;
                        }
                        Some((vt, tv, nv, bv)) => {
                            if !property_value_row_matches(
                                expected_pv,
                                vt.as_deref(),
                                tv.as_deref(),
                                &nv,
                                bv,
                            ) {
                                let mut item = finding(
                                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                                    DataPlaneIntegritySeverityV1::Error,
                                );
                                item.write_cursor = Some(cursor_u64);
                                item.artifact_revision_ids = revision.iter().cloned().collect();
                                push_step_finding(findings, item, max_findings)?;
                            }
                        }
                    }
                }
            }
        }
    }

    // sp = 13: canonical_attributes physical -> canonical orphan scan
    if start_sp <= 13 {
        scan_attribute_physical_orphans(
            connection,
            ci,
            13,
            "canonical_attributes",
            &registry_snapshot,
            effective_at_epoch_s,
            resume_li(13, FIRST_SQLITE_ROWID),
            resume_pos.is_some_and(|p| p.sp == 13 && p.si > 0),
            None,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 14: property_search_index physical -> canonical orphan scan
    if start_sp <= 14 {
        let resumed_max = resume_pos
            .filter(|p| p.sp == 14 && p.si > 0 && p.li2 != FIRST_SQLITE_ROWID)
            .map(|p| p.li2);
        scan_attribute_physical_orphans(
            connection,
            ci,
            14,
            "property_search_index",
            &registry_snapshot,
            effective_at_epoch_s,
            resume_li(14, FIRST_SQLITE_ROWID),
            resume_pos.is_some_and(|p| p.sp == 14 && p.si > 0),
            resumed_max,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 15: canonical_property_values (WITHOUT ROWID) physical -> canonical orphan scan
    if start_sp <= 15 {
        let has_source_deps = source_dependencies_present(connection)?;
        let mut owner_cache = CanonicalOwnerCache::default();
        if budget.unbounded && !resume_pos.is_some_and(|p| p.sp == 15 && p.si > 0) {
            let mut stmt = connection
                .prepare(
                    "SELECT entity_class, write_cursor, attr_name \
                     FROM canonical_property_values \
                     ORDER BY entity_class, write_cursor, attr_name",
                )
                .map_err(|_| EngineError::Storage)?;
            let mut rows = stmt.query([]).map_err(|_| EngineError::Storage)?;
            while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
                let ec_opt = text_value(row, 0);
                let wc_opt = integer_value(row, 1);
                let an_opt = text_value(row, 2);
                budget.checked = budget.checked.saturating_add(1);
                let Some(raw_wc) = wc_opt else {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    break;
                };
                let Some(ec) = ec_opt.as_deref().and_then(crate::PropertyEntityClass::parse) else {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    continue;
                };
                if raw_wc < 0 {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    continue;
                }
                let cursor = raw_wc;
                let Some(attr_name) = an_opt else {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    continue;
                };
                let owner_expected = match registry_snapshot.get(&(ec, attr_name.clone())) {
                    Some(stored) if stored.wants_property_value() => {
                        canonical_owner_expects_property_value_cached(
                            connection,
                            &mut owner_cache,
                            ec,
                            cursor,
                            &attr_name,
                            stored,
                            effective_at_epoch_s,
                            has_source_deps,
                        )?
                    }
                    _ => false,
                };
                if owner_expected {
                    continue;
                }
                let owner_exists: bool = match ec {
                    crate::PropertyEntityClass::Node => connection
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |r| r.get(0))
                        .map_err(|_| EngineError::Storage)?,
                    crate::PropertyEntityClass::Edge => connection
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM canonical_edges WHERE write_cursor=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |r| r.get(0))
                        .map_err(|_| EngineError::Storage)?,
                };
                let mut item = finding(
                    if owner_exists {
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionOutsideMembership
                    } else {
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionOwnerMissing
                    },
                    DataPlaneIntegritySeverityV1::Critical,
                );
                item.write_cursor = u64::try_from(cursor).ok();
                if owner_exists {
                    let revision = revision_for_owner(connection, ec.as_str(), cursor)?;
                    item.artifact_revision_ids = revision.into_iter().collect();
                }
                push_step_finding(findings, item, max_findings)?;
            }
        } else {
            let mut last_ec = if resume_pos.is_some_and(|p| p.sp == 15) {
                resume_pos.unwrap().ls1.clone()
            } else {
                String::new()
            };
            let mut last_wc = resume_li(15, i64::MIN);
            let mut last_an = if resume_pos.is_some_and(|p| p.sp == 15) {
                resume_pos.unwrap().ls2.clone()
            } else {
                String::new()
            };
            let mut has_key = resume_pos.is_some_and(|p| p.sp == 15 && p.si > 0);

            loop {
                let next_row: Option<(Option<String>, Option<i64>, Option<String>)> = if !has_key {
                    connection
                        .prepare_cached(
                            "SELECT entity_class, write_cursor, attr_name \
                             FROM canonical_property_values \
                             ORDER BY entity_class, write_cursor, attr_name LIMIT 1",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([], |row| {
                            Ok((text_value(row, 0), integer_value(row, 1), text_value(row, 2)))
                        })
                        .optional()
                        .map_err(|_| EngineError::Storage)?
                } else {
                    connection
                        .prepare_cached(CPV_KEYSET_NEXT_SQL)
                        .map_err(|_| EngineError::Storage)?
                        .query_row(rusqlite::params![&last_ec, last_wc, &last_an], |row| {
                            Ok((text_value(row, 0), integer_value(row, 1), text_value(row, 2)))
                        })
                        .optional()
                        .map_err(|_| EngineError::Storage)?
                };
                let Some((ec_opt, wc_opt, an_opt)) = next_row else {
                    break;
                };
                budget.take(CursorPosition {
                    ci,
                    sp: 15,
                    li: last_wc,
                    li2: 0,
                    ls1: last_ec.clone(),
                    ls2: last_an.clone(),
                    si: u32::from(has_key),
                })?;
                let Some(raw_wc) = wc_opt else {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    break;
                };
                last_ec = ec_opt.clone().unwrap_or_default();
                last_wc = raw_wc;
                last_an = an_opt.clone().unwrap_or_default();
                has_key = true;

                let Some(ec) = ec_opt.as_deref().and_then(crate::PropertyEntityClass::parse) else {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    continue;
                };
                if raw_wc < 0 {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    continue;
                }
                let cursor = raw_wc;
                let Some(attr_name) = an_opt else {
                    push_step_finding(
                        findings,
                        finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        ),
                        max_findings,
                    )?;
                    continue;
                };

                let owner_expected = match registry_snapshot.get(&(ec, attr_name.clone())) {
                    Some(stored) if stored.wants_property_value() => {
                        canonical_owner_expects_property_value_cached(
                            connection,
                            &mut owner_cache,
                            ec,
                            cursor,
                            &attr_name,
                            stored,
                            effective_at_epoch_s,
                            has_source_deps,
                        )?
                    }
                    _ => false,
                };
                if owner_expected {
                    continue;
                }
                let owner_exists: bool = match ec {
                    crate::PropertyEntityClass::Node => connection
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |r| r.get(0))
                        .map_err(|_| EngineError::Storage)?,
                    crate::PropertyEntityClass::Edge => connection
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM canonical_edges WHERE write_cursor=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([cursor], |r| r.get(0))
                        .map_err(|_| EngineError::Storage)?,
                };
                let mut item = finding(
                    if owner_exists {
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionOutsideMembership
                    } else {
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionOwnerMissing
                    },
                    DataPlaneIntegritySeverityV1::Critical,
                );
                item.write_cursor = u64::try_from(cursor).ok();
                if owner_exists {
                    let revision = revision_for_owner(connection, ec.as_str(), cursor)?;
                    item.artifact_revision_ids = revision.into_iter().collect();
                }
                push_step_finding(findings, item, max_findings)?;
            }
        }
    }

    // sp = 16: incremental rowid-keyset scan over `_fathomdb_vector_f32` (catches orphan f32 rows in O(budget))
    if start_sp <= 16 {
        check_dense_physical_table(
            connection,
            ci,
            16,
            4,
            effective_at_epoch_s,
            resume_li(16, FIRST_SQLITE_ROWID),
            resume_pos.is_some_and(|p| p.sp == 16 && p.si > 0),
            false,
            None,
            max_findings,
            budget,
            findings,
        )?;
    }

    // sp = 17..=19: incremental keyset scans over Path A `_fathomdb_vector_chunks`,
    // `_fathomdb_vector_chunk_sq8`, and `_fathomdb_vector_chunk_attrs` (catches active
    // orphan chunk slots, dead-slot GDPR residue, corrupt blobs/zone maps, and orphan siblings).
    check_path_a_chunks_and_siblings(
        connection,
        ci,
        17,
        start_sp,
        resume_pos,
        false,
        None,
        max_findings,
        budget,
        findings,
    )?;

    Ok(budget.checked.saturating_sub(start))
}

#[allow(clippy::too_many_arguments)]
fn check_path_a_chunks_and_siblings(
    connection: &Connection,
    ci: u32,
    base_sp: u32,
    start_sp: u32,
    resume_pos: Option<&CursorPosition>,
    for_generation_check: bool,
    generation_id: Option<&str>,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    let resume_li = |sp: u32, default: i64| -> i64 {
        if resume_pos.is_some_and(|p| p.sp == sp) {
            resume_pos.map_or(default, |p| p.li)
        } else {
            default
        }
    };
    let corrupt_code = if for_generation_check {
        DataPlaneIntegrityFindingCodeV1::ProjectionMemberCorrupt
    } else {
        DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
    };
    let orphan_code = if for_generation_check {
        DataPlaneIntegrityFindingCodeV1::ProjectionMemberCorrupt
    } else {
        DataPlaneIntegrityFindingCodeV1::DenseProjectionOwnerMissing
    };

    // Sub-pass A (base_sp): validate default profile metadata (even on 0-chunk stores)
    // and keyset scan over `_fathomdb_vector_chunks`.
    let sp_chunks = base_sp;
    let sp_attrs = base_sp + 2;
    let registry_snapshot =
        if start_sp <= sp_attrs { Some(load_registry_snapshot(connection)?) } else { None };
    let desired_node_filterables: BTreeSet<&str> = registry_snapshot
        .as_ref()
        .map(|reg| {
            reg.iter()
                .filter(|((ec, _), stored)| {
                    *ec == crate::PropertyEntityClass::Node
                        && stored.roles.contains(&crate::ProjectionRole::Filterable)
                })
                .map(|((_, name), _)| name.as_str())
                .collect()
        })
        .unwrap_or_default();
    if start_sp <= sp_chunks {
        let mut after_id = resume_li(sp_chunks, FIRST_SQLITE_ROWID);
        let mut has_id = resume_pos.is_some_and(|p| p.sp == sp_chunks && p.si > 0);
        if !has_id {
            let has_default_profile: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_embedder_profiles WHERE profile = 'default')",
                    [],
                    |row| row.get(0),
                )
                .map_err(|_| EngineError::Storage)?;
            if has_default_profile
                && crate::packed_vector::PackedVectorStore::load_meta(connection).is_err()
            {
                let mut item = finding(corrupt_code, DataPlaneIntegritySeverityV1::Critical);
                if let Some(gen_id) = generation_id {
                    item.projection_generation_id = Some(gen_id.to_string());
                }
                push_step_finding(findings, item, max_findings)?;
            }
        }
        loop {
            let sql = if has_id {
                "SELECT chunk_id FROM _fathomdb_vector_chunks WHERE chunk_id > ?1 ORDER BY chunk_id ASC LIMIT 1"
            } else {
                "SELECT chunk_id FROM _fathomdb_vector_chunks WHERE chunk_id >= ?1 ORDER BY chunk_id ASC LIMIT 1"
            };
            let next_id: Option<i64> = connection
                .prepare_cached(sql)
                .map_err(|_| EngineError::Storage)?
                .query_row([after_id], |row| row.get(0))
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let Some(chunk_id) = next_id else {
                break;
            };
            budget.take(CursorPosition {
                ci,
                sp: sp_chunks,
                li: after_id,
                si: u32::from(has_id),
                ..CursorPosition::default()
            })?;
            after_id = chunk_id;
            has_id = true;

            match crate::packed_vector::PackedVectorStore::verify_single_chunk_on_conn(
                connection, chunk_id,
            ) {
                Ok(verified) => {
                    let mut sidecar_stmt = connection
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE rowid = ?1)",
                        )
                        .map_err(|_| EngineError::Storage)?;
                    for &(_, slot_rowid) in &verified.active_slots {
                        let has_sidecar: bool = sidecar_stmt
                            .query_row([slot_rowid], |r| r.get(0))
                            .map_err(|_| EngineError::Storage)?;
                        if !has_sidecar {
                            let mut item =
                                finding(orphan_code, DataPlaneIntegritySeverityV1::Critical);
                            item.write_cursor = u64::try_from(slot_rowid).ok();
                            if let Some(gen_id) = generation_id {
                                item.projection_generation_id = Some(gen_id.to_string());
                            }
                            push_step_finding(findings, item, max_findings)?;
                        }
                    }
                    // Finding 5: verify `_fathomdb_vector_chunk_attrs` completeness & value
                    // parity for node chunks against declared `Node + Filterable` projections.
                    if verified.source_type != "edge_fact" {
                        let has_unregistered = verified
                            .chunk_attrs
                            .keys()
                            .any(|k| !desired_node_filterables.contains(k.as_str()));
                        if has_unregistered {
                            let mut item =
                                finding(corrupt_code, DataPlaneIntegritySeverityV1::Critical);
                            if let Some(gen_id) = generation_id {
                                item.projection_generation_id = Some(gen_id.to_string());
                            }
                            push_step_finding(findings, item, max_findings)?;
                        }
                        if !desired_node_filterables.is_empty() {
                            if let Some(registry) = registry_snapshot.as_ref() {
                                let mut node_stmt = connection
                                    .prepare_cached(
                                        "SELECT vr.write_cursor, cn.body, cn.properties \
                                         FROM _fathomdb_vector_rows vr \
                                         JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor \
                                         WHERE vr.rowid = ?1",
                                    )
                                    .map_err(|_| EngineError::Storage)?;
                                for &(slot, slot_rowid) in &verified.active_slots {
                                    let node_row: Option<(
                                        i64,
                                        String,
                                        Option<crate::PropertyMap>,
                                    )> = node_stmt
                                        .query_row([slot_rowid], |r| {
                                            Ok((
                                                r.get::<_, i64>(0)?,
                                                r.get::<_, String>(1)?,
                                                crate::properties::decode_properties_row_col(r, 2)?,
                                            ))
                                        })
                                        .optional()
                                        .map_err(|_| EngineError::Storage)?;
                                    let Some((owner_write_cursor, body, props)) = node_row else {
                                        continue;
                                    };
                                    let expected = crate::projection_registry::extract_vector_attrs_for_node_with_registry(
                                        registry,
                                        &body,
                                        props.as_ref(),
                                    );
                                    let mut mismatch = false;
                                    for (k, expected_val) in &expected {
                                        let actual = verified
                                            .chunk_attrs
                                            .get(k)
                                            .and_then(|slots| slots.get(slot))
                                            .and_then(|opt| opt.as_deref());
                                        if actual != Some(expected_val.as_str()) {
                                            mismatch = true;
                                            break;
                                        }
                                    }
                                    if !mismatch {
                                        for (k, slots) in &verified.chunk_attrs {
                                            if let Some(actual) =
                                                slots.get(slot).and_then(|opt| opt.as_deref())
                                            {
                                                if !expected
                                                    .iter()
                                                    .any(|(ek, ev)| ek == k && ev == actual)
                                                {
                                                    mismatch = true;
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                    if mismatch {
                                        let mut item = finding(
                                            corrupt_code,
                                            DataPlaneIntegritySeverityV1::Critical,
                                        );
                                        item.write_cursor = u64::try_from(owner_write_cursor).ok();
                                        if let Some(gen_id) = generation_id {
                                            item.projection_generation_id =
                                                Some(gen_id.to_string());
                                        }
                                        push_step_finding(findings, item, max_findings)?;
                                    }
                                }
                            }
                        }
                    } else if !verified.chunk_attrs.is_empty() {
                        let mut item =
                            finding(corrupt_code, DataPlaneIntegritySeverityV1::Critical);
                        if let Some(gen_id) = generation_id {
                            item.projection_generation_id = Some(gen_id.to_string());
                        }
                        push_step_finding(findings, item, max_findings)?;
                    }
                }
                Err(_) => {
                    let mut item = finding(corrupt_code, DataPlaneIntegritySeverityV1::Critical);
                    if let Some(gen_id) = generation_id {
                        item.projection_generation_id = Some(gen_id.to_string());
                    }
                    push_step_finding(findings, item, max_findings)?;
                }
            }
        }
    }

    // Sub-pass B (base_sp + 1): keyset scan over `_fathomdb_vector_chunk_sq8`.
    let sp_sq8 = base_sp + 1;
    if start_sp <= sp_sq8 {
        let mut after_id = resume_li(sp_sq8, FIRST_SQLITE_ROWID);
        let mut has_id = resume_pos.is_some_and(|p| p.sp == sp_sq8 && p.si > 0);
        let sq8_mode_allowed: bool = connection
            .query_row(
                "SELECT quant_mode FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| EngineError::Storage)?
            .is_some_and(|m| m == "bin1_sq8_f32");
        loop {
            let sql = if has_id {
                "SELECT chunk_id FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id > ?1 ORDER BY chunk_id ASC LIMIT 1"
            } else {
                "SELECT chunk_id FROM _fathomdb_vector_chunk_sq8 WHERE chunk_id >= ?1 ORDER BY chunk_id ASC LIMIT 1"
            };
            let next_id: Option<i64> = connection
                .prepare_cached(sql)
                .map_err(|_| EngineError::Storage)?
                .query_row([after_id], |row| row.get(0))
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let Some(chunk_id) = next_id else {
                break;
            };
            budget.take(CursorPosition {
                ci,
                sp: sp_sq8,
                li: after_id,
                si: u32::from(has_id),
                ..CursorPosition::default()
            })?;
            after_id = chunk_id;
            has_id = true;

            let parent_exists: bool = connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_chunks WHERE chunk_id = ?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([chunk_id], |r| r.get(0))
                .map_err(|_| EngineError::Storage)?;
            if !sq8_mode_allowed || !parent_exists {
                let mut item = finding(corrupt_code, DataPlaneIntegritySeverityV1::Critical);
                if let Some(gen_id) = generation_id {
                    item.projection_generation_id = Some(gen_id.to_string());
                }
                push_step_finding(findings, item, max_findings)?;
            }
        }
    }

    // Sub-pass C (base_sp + 2): keyset scan over `_fathomdb_vector_chunk_attrs`.
    if start_sp <= sp_attrs {
        let mut after_rowid = resume_li(sp_attrs, FIRST_SQLITE_ROWID);
        let mut has_rowid = resume_pos.is_some_and(|p| p.sp == sp_attrs && p.si > 0);
        loop {
            let sql = if has_rowid {
                "SELECT rowid, chunk_id FROM _fathomdb_vector_chunk_attrs WHERE rowid > ?1 ORDER BY rowid ASC LIMIT 1"
            } else {
                "SELECT rowid, chunk_id FROM _fathomdb_vector_chunk_attrs WHERE rowid >= ?1 ORDER BY rowid ASC LIMIT 1"
            };
            let next_row: Option<(i64, i64)> = connection
                .prepare_cached(sql)
                .map_err(|_| EngineError::Storage)?
                .query_row([after_rowid], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let Some((attr_rowid, chunk_id)) = next_row else {
                break;
            };
            budget.take(CursorPosition {
                ci,
                sp: sp_attrs,
                li: after_rowid,
                si: u32::from(has_rowid),
                ..CursorPosition::default()
            })?;
            after_rowid = attr_rowid;
            has_rowid = true;

            let parent_exists: bool = connection
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_chunks WHERE chunk_id = ?1)",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([chunk_id], |r| r.get(0))
                .map_err(|_| EngineError::Storage)?;
            if !parent_exists {
                let mut item = finding(corrupt_code, DataPlaneIntegritySeverityV1::Critical);
                if let Some(gen_id) = generation_id {
                    item.projection_generation_id = Some(gen_id.to_string());
                }
                push_step_finding(findings, item, max_findings)?;
            }
        }
    }

    Ok(())
}

/// Single-pass `--unbounded` implementation of `sp = 11` (`canonical_nodes` ->
/// `canonical_attributes`, `property_search_index`, `canonical_property_values`).
///
/// Streams `canonical_nodes` once (`O(1)` RAM — one row in memory at a time),
/// decodes each node's `properties` once, loads all EAV / typed-property rows for
/// that `write_cursor` in 1 PK query each, co-iterates `property_search_index`
/// linearly (falling back to per-attribute `find_property_fts_rows` for
/// backfilled/out-of-order layouts), and flushes findings in exact canonical
/// `(prop_idx, write_cursor, check_order)` order.
#[allow(clippy::too_many_arguments)]
fn check_node_attributes_unbounded(
    connection: &Connection,
    node_projs: &[(&String, &crate::StoredProjection)],
    effective_at_epoch_s: i64,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    let has_source_deps = source_dependencies_present(connection)?;
    let any_eav = node_projs.iter().any(|(_, s)| s.wants_eav());
    let any_prop_val = node_projs.iter().any(|(_, s)| s.wants_property_value());

    // One streaming `property_search_index` cursor per `wants_property_fts()` attribute
    // (O(1) RAM per attribute) so interleaved, backfilled, and per-attribute-adjacent
    // duplicate rows behave identically to `find_property_fts_rows` in bounded `--resume`.
    let mut prop_fts_stmts: Vec<Option<rusqlite::Statement<'_>>> =
        Vec::with_capacity(node_projs.len());
    for (_, stored) in node_projs {
        if stored.wants_property_fts() {
            prop_fts_stmts.push(Some(
                connection
                    .prepare(
                        "SELECT rowid, write_cursor, attr_value \
                         FROM property_search_index \
                         WHERE attr_name=?1 ORDER BY rowid",
                    )
                    .map_err(|_| EngineError::Storage)?,
            ));
        } else {
            prop_fts_stmts.push(None);
        }
    }
    let mut prop_fts_streams: Vec<Option<PropFtsAttrStream<'_>>> =
        Vec::with_capacity(node_projs.len());
    for ((name, _), stmt_opt) in node_projs.iter().zip(prop_fts_stmts.iter_mut()) {
        match stmt_opt.as_mut() {
            Some(stmt) => prop_fts_streams.push(Some(PropFtsAttrStream::new(stmt, name.as_str())?)),
            None => prop_fts_streams.push(None),
        }
    }

    let remaining_cap = (max_findings as usize).saturating_sub(findings.len());
    let mut collector = Sp11FindingCollector::new(remaining_cap);

    let mut owner_stmt = connection
        .prepare(
            "SELECT n.write_cursor,r.revision_id,\
                    CASE WHEN n.state='active' AND n.superseded_at IS NULL THEN n.body ELSE '' END,\
                    CASE WHEN n.state='active' AND n.superseded_at IS NULL THEN n.properties ELSE NULL END,\
                    n.state,n.superseded_at \
             FROM canonical_nodes n \
             INDEXED BY canonical_nodes_write_cursor_idx \
             LEFT JOIN _fathomdb_artifact_revisions r \
               ON r.scope=n.scope AND r.artifact_class='node' AND r.write_cursor=n.write_cursor \
             WHERE n.write_cursor>0 ORDER BY n.write_cursor",
        )
        .map_err(|_| EngineError::Storage)?;
    let mut owner_rows = owner_stmt.query([]).map_err(|_| EngineError::Storage)?;
    let proj_count = u32::try_from(node_projs.len()).unwrap_or(u32::MAX);

    while !collector.is_saturated() {
        let Some(row) = owner_rows.next().map_err(|_| EngineError::Storage)? else {
            break;
        };
        let cursor: i64 = row.get(0).map_err(|_| EngineError::Storage)?;
        let revision: Option<String> = row.get(1).map_err(|_| EngineError::Storage)?;
        let body: String = row.get(2).map_err(|_| EngineError::Storage)?;
        let properties = crate::properties::decode_properties_row_col(row, 3)
            .map_err(|_| EngineError::Storage)?;
        let state: String = row.get(4).map_err(|_| EngineError::Storage)?;
        let superseded_at: Option<i64> = row.get(5).map_err(|_| EngineError::Storage)?;

        budget.checked = budget.checked.saturating_add(proj_count);
        if state != "active" || superseded_at.is_some() {
            continue;
        }
        let cursor_u64 = u64::try_from(cursor).map_err(|_| EngineError::Storage)?;
        if has_source_deps
            && !crate::dependency_closure::projection_owner_is_eligible_at(
                connection,
                cursor_u64,
                effective_at_epoch_s,
            )?
        {
            continue;
        }

        // Batch-load all EAV rows for this single node via 1 PK query.
        let eav_map: BTreeMap<String, Vec<Option<String>>> = if any_eav {
            let mut stmt = connection
                .prepare_cached(
                    "SELECT attr_name, attr_value FROM canonical_attributes WHERE write_cursor=?1",
                )
                .map_err(|_| EngineError::Storage)?;
            let mut rows = stmt.query([cursor]).map_err(|_| EngineError::Storage)?;
            let mut map: BTreeMap<String, Vec<Option<String>>> = BTreeMap::new();
            while let Some(r) = rows.next().map_err(|_| EngineError::Storage)? {
                if let Some(attr) = text_value(r, 0) {
                    map.entry(attr).or_default().push(text_value(r, 1));
                }
            }
            map
        } else {
            BTreeMap::new()
        };

        // Batch-load all typed property rows for this single node via 1 clustered-PK query.
        let pv_map: BTreeMap<
            String,
            (Option<String>, Option<String>, rusqlite::types::Value, Option<i64>),
        > = if any_prop_val {
            let mut stmt = connection
                .prepare_cached(
                    "SELECT attr_name, value_type, text_val, num_val, bool_val \
                     FROM canonical_property_values \
                     WHERE entity_class='node' AND write_cursor=?1",
                )
                .map_err(|_| EngineError::Storage)?;
            let mut rows = stmt.query([cursor]).map_err(|_| EngineError::Storage)?;
            let mut map = BTreeMap::new();
            while let Some(r) = rows.next().map_err(|_| EngineError::Storage)? {
                if let Some(attr) = text_value(r, 0) {
                    let vt = text_value(r, 1);
                    let tv = text_value(r, 2);
                    let nv: rusqlite::types::Value = r.get(3).map_err(|_| EngineError::Storage)?;
                    let bv = integer_value(r, 4);
                    map.insert(attr, (vt, tv, nv, bv));
                }
            }
            map
        } else {
            BTreeMap::new()
        };

        for (prop_idx, (name, stored)) in node_projs.iter().enumerate() {
            let expected_scalar = if stored.wants_eav() || stored.wants_property_fts() {
                crate::extract_scalar_attribute_with_properties(
                    connection,
                    &body,
                    properties.as_ref(),
                    name,
                    stored,
                )
                .map_err(|_| EngineError::Storage)?
            } else {
                None
            };
            if stored.wants_eav() {
                if let Some(expected_val) = expected_scalar.as_ref() {
                    let actuals = eav_map.get(name.as_str());
                    if actuals.is_none_or(Vec::is_empty) {
                        let mut item = finding(
                            DataPlaneIntegrityFindingCodeV1::CanonicalAttributeMissing,
                            DataPlaneIntegritySeverityV1::Critical,
                        );
                        item.write_cursor = Some(cursor_u64);
                        item.artifact_revision_ids = revision.iter().cloned().collect();
                        collector.push((prop_idx, cursor, 0), item);
                    } else if let Some(vals) = actuals {
                        if vals.len() != 1 || vals[0].as_deref() != Some(expected_val.as_str()) {
                            let mut item = finding(
                                DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                                DataPlaneIntegritySeverityV1::Error,
                            );
                            item.write_cursor = Some(cursor_u64);
                            item.artifact_revision_ids = revision.iter().cloned().collect();
                            collector.push((prop_idx, cursor, 0), item);
                        }
                    }
                }
            }
            if collector.is_saturated() {
                break;
            }
            if stored.wants_property_fts() {
                if let Some(expected_val) = expected_scalar.as_ref() {
                    let actuals = prop_fts_streams[prop_idx]
                        .as_mut()
                        .expect("wants_property_fts stream initialized")
                        .take_rows_for_cursor(connection, cursor)?;
                    if actuals.is_empty() {
                        let mut item = finding(
                            DataPlaneIntegrityFindingCodeV1::PropertyFtsMissing,
                            DataPlaneIntegritySeverityV1::Critical,
                        );
                        item.write_cursor = Some(cursor_u64);
                        item.artifact_revision_ids = revision.iter().cloned().collect();
                        collector.push((prop_idx, cursor, 1), item);
                    } else if actuals.len() != 1
                        || actuals[0].as_deref() != Some(expected_val.as_str())
                    {
                        let mut item = finding(
                            DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                            DataPlaneIntegritySeverityV1::Error,
                        );
                        item.write_cursor = Some(cursor_u64);
                        item.artifact_revision_ids = revision.iter().cloned().collect();
                        collector.push((prop_idx, cursor, 1), item);
                    }
                }
            }
            if collector.is_saturated() {
                break;
            }
            if stored.wants_property_value() {
                if let Some(expected_pv) = crate::projection_registry::extract_typed_node_property(
                    connection,
                    &body,
                    properties.as_ref(),
                    name,
                    stored,
                )
                .map_err(|_| EngineError::Storage)?
                {
                    match pv_map.get(name.as_str()) {
                        None => {
                            let mut item = finding(
                                DataPlaneIntegrityFindingCodeV1::CanonicalAttributeMissing,
                                DataPlaneIntegritySeverityV1::Critical,
                            );
                            item.write_cursor = Some(cursor_u64);
                            item.artifact_revision_ids = revision.iter().cloned().collect();
                            collector.push((prop_idx, cursor, 2), item);
                        }
                        Some((vt, tv, nv, bv)) => {
                            if !property_value_row_matches(
                                &expected_pv,
                                vt.as_deref(),
                                tv.as_deref(),
                                nv,
                                *bv,
                            ) {
                                let mut item = finding(
                                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                                    DataPlaneIntegritySeverityV1::Error,
                                );
                                item.write_cursor = Some(cursor_u64);
                                item.artifact_revision_ids = revision.iter().cloned().collect();
                                collector.push((prop_idx, cursor, 2), item);
                            }
                        }
                    }
                }
            }
            if collector.is_saturated() {
                break;
            }
        }
    }

    collector.flush_into(findings, max_findings)
}

#[allow(clippy::too_many_arguments)]
fn canonical_owner_expects_property_value_cached(
    connection: &Connection,
    cache: &mut CanonicalOwnerCache,
    ec: crate::PropertyEntityClass,
    cursor: i64,
    attr_name: &str,
    stored: &crate::StoredProjection,
    effective_at_epoch_s: i64,
    has_source_deps: bool,
) -> Result<bool, EngineError> {
    match ec {
        crate::PropertyEntityClass::Node => {
            let Some((active_eligible, body, props)) = cache.get_or_load_node(
                connection,
                cursor,
                effective_at_epoch_s,
                has_source_deps,
            )?
            else {
                return Ok(false);
            };
            if !active_eligible {
                return Ok(false);
            }
            Ok(crate::projection_registry::extract_typed_node_property(
                connection,
                &body,
                props.as_ref(),
                attr_name,
                stored,
            )
            .map_err(|_| EngineError::Storage)?
            .is_some())
        }
        crate::PropertyEntityClass::Edge => {
            let Some((active_eligible, props)) = cache.get_or_load_edge(
                connection,
                cursor,
                effective_at_epoch_s,
                has_source_deps,
            )?
            else {
                return Ok(false);
            };
            if !active_eligible {
                return Ok(false);
            }
            Ok(props.as_ref().and_then(|m| m.get(attr_name)).is_some())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_attribute_physical_orphans(
    connection: &Connection,
    ci: u32,
    sp: u32,
    table_name: &str,
    registry_snapshot: &BTreeMap<(crate::PropertyEntityClass, String), crate::StoredProjection>,
    effective_at_epoch_s: i64,
    start_rowid: i64,
    start_has_rowid: bool,
    start_max_cursor: Option<i64>,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(), StepAbort> {
    let mut after_rowid = start_rowid;
    let mut has_rowid = start_has_rowid;
    let mut max_cursor: Option<i64> = start_max_cursor;
    let scan_ge_sql = format!(
        "SELECT rowid, write_cursor, attr_name FROM {table_name} \
         WHERE rowid >= ?1 ORDER BY rowid LIMIT 1"
    );
    let scan_gt_sql = format!(
        "SELECT rowid, write_cursor, attr_name FROM {table_name} \
         WHERE rowid > ?1 ORDER BY rowid LIMIT 1"
    );
    let is_fts = table_name == "property_search_index";
    let has_source_deps = source_dependencies_present(connection)?;
    let resumed_mid_table = is_fts && start_has_rowid;
    let mut owner_cache = CanonicalOwnerCache::default();
    // Per-`attr_name` monotonic cursor tracker `(max_cursor, last_cursor)` so
    // per-projection backfilled `property_search_index` tables (where `attr_b`
    // is appended after `attr_a` with lower `write_cursor`s) stay O(N) instead
    // of falling back to an O(N^2) FTS5 scan on every row.
    let mut per_attr_order: BTreeMap<String, (Option<i64>, Option<i64>)> = BTreeMap::new();
    let mut unbounded_stmt = if budget.unbounded && !start_has_rowid {
        let sql = format!("SELECT rowid, write_cursor, attr_name FROM {table_name} ORDER BY rowid");
        Some(connection.prepare(&sql).map_err(|_| EngineError::Storage)?)
    } else {
        None
    };
    let mut unbounded_rows = match unbounded_stmt.as_mut() {
        Some(stmt) => Some(stmt.query([]).map_err(|_| EngineError::Storage)?),
        None => None,
    };
    loop {
        let next_row: Option<(Option<i64>, Option<i64>, Option<String>)> =
            if let Some(rows) = unbounded_rows.as_mut() {
                rows.next()
                    .map_err(|_| EngineError::Storage)?
                    .map(|row| (integer_value(row, 0), integer_value(row, 1), text_value(row, 2)))
            } else {
                let scan_sql = if has_rowid { &scan_gt_sql } else { &scan_ge_sql };
                connection
                    .prepare_cached(scan_sql)
                    .map_err(|_| EngineError::Storage)?
                    .query_row([after_rowid], |row| {
                        Ok((integer_value(row, 0), integer_value(row, 1), text_value(row, 2)))
                    })
                    .optional()
                    .map_err(|_| EngineError::Storage)?
            };
        let Some((rowid_opt, cursor_opt, name_opt)) = next_row else {
            break;
        };
        if unbounded_rows.is_some() {
            budget.checked = budget.checked.saturating_add(1);
        } else {
            budget.take(CursorPosition {
                ci,
                sp,
                li: after_rowid,
                li2: max_cursor.unwrap_or(FIRST_SQLITE_ROWID),
                si: u32::from(has_rowid),
                ..CursorPosition::default()
            })?;
        }
        let Some(rowid) = rowid_opt else {
            push_step_finding(
                findings,
                finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                ),
                max_findings,
            )?;
            break;
        };
        after_rowid = rowid;
        has_rowid = true;
        let (Some(cursor), Some(attr_name)) = (cursor_opt.filter(|c| *c >= 0), name_opt) else {
            push_step_finding(
                findings,
                finding(
                    DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                    DataPlaneIntegritySeverityV1::Error,
                ),
                max_findings,
            )?;
            continue;
        };

        let expected = match registry_snapshot
            .get(&(crate::PropertyEntityClass::Node, attr_name.clone()))
        {
            Some(stored)
                if (is_fts && stored.wants_property_fts()) || (!is_fts && stored.wants_eav()) =>
            {
                match owner_cache.get_or_load_node(
                    connection,
                    cursor,
                    effective_at_epoch_s,
                    has_source_deps,
                )? {
                    Some((true, body, props)) => crate::extract_scalar_attribute_with_properties(
                        connection,
                        &body,
                        props.as_ref(),
                        &attr_name,
                        stored,
                    )
                    .map_err(|_| EngineError::Storage)?
                    .is_some(),
                    _ => false,
                }
            }
            _ => false,
        };
        let (out_of_order, is_adjacent_same_cursor) = if is_fts {
            max_cursor = Some(max_cursor.map_or(cursor, |m| m.max(cursor)));
            let entry = if let Some(existing) = per_attr_order.get_mut(&attr_name) {
                existing
            } else {
                // On a resumed page, initialize this `attr_name`'s exact prior
                // `(MAX(write_cursor), last_valid_write_cursor)` over valid
                // nonnegative integer cursors at most once per `attr_name` so
                // resumed pages match `--unbounded` even across interleaved
                // multi-attribute duplicates or earlier corrupt TEXT/BLOB rows.
                let (prior_max, prior_prev) = if resumed_mid_table {
                    connection
                        .prepare_cached(
                            "SELECT \
                               MAX(write_cursor), \
                               (SELECT write_cursor FROM property_search_index \
                                WHERE attr_name=?1 AND rowid < ?2 \
                                  AND typeof(write_cursor)='integer' AND write_cursor >= 0 \
                                ORDER BY rowid DESC LIMIT 1) \
                             FROM property_search_index \
                             WHERE attr_name=?1 AND rowid < ?2 \
                               AND typeof(write_cursor)='integer' AND write_cursor >= 0",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row(rusqlite::params![&attr_name, rowid], |r| {
                            Ok((integer_value(r, 0), integer_value(r, 1)))
                        })
                        .map_err(|_| EngineError::Storage)?
                } else {
                    (None, None)
                };
                per_attr_order.entry(attr_name.clone()).or_insert((prior_max, prior_prev))
            };
            let ooo = entry.0.is_some_and(|m| cursor <= m);
            let adj = entry.1 == Some(cursor);
            entry.0 = Some(entry.0.map_or(cursor, |m| m.max(cursor)));
            entry.1 = Some(cursor);
            (ooo, adj)
        } else {
            (false, false)
        };
        if expected {
            // Active canonical owner expects `(cursor, attr_name)`. Adjacent
            // duplicates were already checked in `sp = 11`; check non-adjacent
            // out-of-order `property_search_index` duplicates here (zero cost on
            // ordered clean stores).
            if out_of_order && !is_adjacent_same_cursor {
                let has_earlier_dup: bool = connection
                    .prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM property_search_index \
                         WHERE write_cursor=?1 AND attr_name=?2 AND rowid < ?3)",
                    )
                    .map_err(|_| EngineError::Storage)?
                    .query_row(rusqlite::params![cursor, &attr_name, rowid], |r| r.get(0))
                    .map_err(|_| EngineError::Storage)?;
                if has_earlier_dup {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.write_cursor = u64::try_from(cursor).ok();
                    let revision = revision_for_owner(connection, "node", cursor)?;
                    item.artifact_revision_ids = revision.into_iter().collect();
                    push_step_finding(findings, item, max_findings)?;
                }
            }
            continue;
        }
        let owner_exists: bool = connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE write_cursor=?1)")
            .map_err(|_| EngineError::Storage)?
            .query_row([cursor], |r| r.get(0))
            .map_err(|_| EngineError::Storage)?;
        let mut item = finding(
            if owner_exists {
                DataPlaneIntegrityFindingCodeV1::SearchProjectionOutsideMembership
            } else {
                DataPlaneIntegrityFindingCodeV1::SearchProjectionOwnerMissing
            },
            DataPlaneIntegritySeverityV1::Critical,
        );
        item.write_cursor = u64::try_from(cursor).ok();
        if owner_exists {
            let revision = revision_for_owner(connection, "node", cursor)?;
            item.artifact_revision_ids = revision.into_iter().collect();
        }
        push_step_finding(findings, item, max_findings)?;
    }
    Ok(())
}

fn run_projection_generation(
    connection: &Connection,
    ci: u32,
    resume_pos: Option<&CursorPosition>,
    effective_at_epoch_s: i64,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<(u32, String), StepAbort> {
    let start = budget.checked;
    let start_sp = resume_pos.map_or(0, |p| p.sp);
    let resume_li = |sp: u32, default: i64| -> i64 {
        if resume_pos.is_some_and(|p| p.sp == sp) {
            resume_pos.unwrap().li
        } else {
            default
        }
    };

    let current_record = connection
        .query_row(CURRENT_GENERATION_QUERY, rusqlite::params![0_i64, 2_i64], |row| {
            Ok((
                text_value(row, 0),
                integer_value(row, 1),
                text_value(row, 2),
                nullable_integer_value(row, 3),
                integer_value(row, 4),
                text_value(row, 5),
            ))
        })
        .optional()
        .map_err(|_| EngineError::Storage)?;
    let current = current_record.as_ref().and_then(|record| record.0.clone());
    let mut valid =
        current_record.as_ref().is_some_and(|(id, schema, role, retired, transition, digest)| {
            id.as_deref().is_some_and(valid_generation_id)
                && *schema == Some(1)
                && role.as_deref() == Some("serving")
                && *retired == NullableValue::Null
                && transition.is_some_and(|value| value >= 0)
                && digest.as_ref().is_some_and(|digest| {
                    digest.len() == 64
                        && digest
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                })
        });
    if valid {
        valid = crate::projection_generation::current_generation_id(connection).is_ok();
    }

    if start_sp == 0 {
        let resume_si = resume_pos.filter(|p| p.sp == 0).map_or(0, |p| p.si);
        if resume_si == 0 {
            budget.take(CursorPosition { ci, sp: 0, si: 0, ..CursorPosition::default() })?;
        }
        if current_record.is_some() && resume_si <= 1 {
            budget.take(CursorPosition { ci, sp: 0, si: 1, ..CursorPosition::default() })?;
        }
        if !valid {
            let mut item = finding(
                DataPlaneIntegrityFindingCodeV1::ProjectionGenerationCorrupt,
                DataPlaneIntegritySeverityV1::Critical,
            );
            item.projection_generation_id = current.clone().filter(|id| valid_generation_id(id));
            push_step_finding(findings, item, max_findings)?;
            return Ok((budget.checked.saturating_sub(start), current.unwrap_or_default()));
        }
    }

    if valid {
        let gen_id = current.as_deref().unwrap_or("");
        for table_idx in 0..5u32 {
            let sp = 1 + table_idx;
            if start_sp <= sp {
                check_dense_physical_table(
                    connection,
                    ci,
                    sp,
                    table_idx,
                    effective_at_epoch_s,
                    resume_li(sp, FIRST_SQLITE_ROWID),
                    resume_pos.is_some_and(|p| p.sp == sp && p.si > 0),
                    true,
                    Some(gen_id),
                    max_findings,
                    budget,
                    findings,
                )?;
            }
        }
        // sp = 6..=8: bounded keyset verification of Path A chunks & sibling tables.
        check_path_a_chunks_and_siblings(
            connection,
            ci,
            6,
            start_sp,
            resume_pos,
            true,
            Some(gen_id),
            max_findings,
            budget,
            findings,
        )?;
    }
    Ok((budget.checked.saturating_sub(start), current.unwrap_or_default()))
}

fn canonical_owner_row_exists(
    connection: &Connection,
    scope: &str,
    artifact_class: &str,
    cursor_i64: i64,
) -> Result<bool, EngineError> {
    let canonical_sql = match artifact_class {
        "node" => "SELECT EXISTS(SELECT 1 FROM canonical_nodes WHERE scope=?1 AND write_cursor=?2)",
        "edge" => "SELECT EXISTS(SELECT 1 FROM canonical_edges WHERE scope=?1 AND write_cursor=?2)",
        _ => unreachable!("artifact_class validated above"),
    };
    connection
        .prepare_cached(canonical_sql)
        .map_err(|_| EngineError::Storage)?
        .query_row(rusqlite::params![scope, cursor_i64], |row| row.get::<_, bool>(0))
        .map_err(|_| EngineError::Storage)
}

fn run_mutation_readiness(
    connection: &Connection,
    ci: u32,
    resume_pos: Option<&CursorPosition>,
    effective_at_epoch_s: i64,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<u32, StepAbort> {
    let start = budget.checked;
    let mut after_rowid = resume_pos.map_or(FIRST_SQLITE_ROWID, |p| p.li);
    let mut has_rowid = resume_pos.is_some_and(|p| p.sp >= 1);
    let mut resume_si = resume_pos.map_or(0u32, |p| p.si);

    let receipt_gt_query = RECEIPT_GUARD_QUERY.replace("WHERE rowid>=?1", "WHERE rowid>?1");
    let current_gen_id: Option<String> =
        crate::projection_generation::current_generation(connection)
            .ok()
            .map(|generation| generation.id.as_str().to_owned());

    loop {
        let sql = if !has_rowid || resume_si > 0 { RECEIPT_GUARD_QUERY } else { &receipt_gt_query };
        let next_row: Option<(i64, bool, bool, bool, bool, bool, bool, bool, Option<i64>)> =
            connection
                .prepare_cached(sql)
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![after_rowid, 1_i64], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, bool>(4)?,
                        row.get::<_, bool>(5)?,
                        row.get::<_, bool>(6)?,
                        row.get::<_, bool>(7)?,
                        row.get::<_, Option<i64>>(8)?,
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?;
        let Some((
            rowid,
            operation_id_ok,
            schema_ok,
            count_ok,
            outcome_ok,
            boundary_ok,
            json_ok,
            gen_ok,
            _pending_count,
        )) = next_row
        else {
            break;
        };

        if resume_si == 0 {
            budget.take(CursorPosition {
                ci,
                sp: u32::from(has_rowid),
                li: after_rowid,
                si: 0,
                ..CursorPosition::default()
            })?;
        }
        after_rowid = rowid;
        has_rowid = true;

        if !(operation_id_ok
            && schema_ok
            && count_ok
            && outcome_ok
            && boundary_ok
            && json_ok
            && gen_ok)
        {
            resume_si = 0;
            let mut item = finding(
                DataPlaneIntegrityFindingCodeV1::MutationReceiptCorrupt,
                DataPlaneIntegritySeverityV1::Error,
            );
            if operation_id_ok {
                item.operation_id = connection
                    .prepare_cached(
                        "SELECT operation_id FROM _fathomdb_actuation_receipts WHERE rowid=?1",
                    )
                    .map_err(|_| EngineError::Storage)?
                    .query_row([rowid], |row| row.get(0))
                    .optional()
                    .map_err(|_| EngineError::Storage)?;
            }
            push_step_finding(findings, item, max_findings)?;
            continue;
        }

        let (operation_id, operations_count, outcome, boundary, json, generation, receipt_scope): (
            String,
            Option<i64>,
            String,
            Option<i64>,
            String,
            Option<String>,
            String,
        ) = connection
            .prepare_cached(
                "SELECT operation_id,operations_count,outcome,resulting_write_boundary,\
                        pending_projection_write_cursors_json,projection_generation_id,scope \
                 FROM _fathomdb_actuation_receipts WHERE rowid=?1",
            )
            .map_err(|_| EngineError::Storage)?
            .query_row([rowid], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .map_err(|_| EngineError::Storage)?;

        let values: Vec<String> = match serde_json::from_str(&json) {
            Ok(v) => v,
            Err(_) => {
                resume_si = 0;
                let mut item = finding(
                    DataPlaneIntegrityFindingCodeV1::MutationReceiptCorrupt,
                    DataPlaneIntegritySeverityV1::Error,
                );
                item.operation_id = Some(operation_id);
                push_step_finding(findings, item, max_findings)?;
                continue;
            }
        };

        let cursors = values.iter().map(|value| canonical_u64(value)).collect::<Option<Vec<_>>>();
        let coherent = operations_count.is_some_and(|value| (1..=128).contains(&value))
            || (outcome == "erased" && operations_count.is_none());
        let coherent = coherent
            && cursors.as_ref().is_some_and(|items| {
                items.windows(2).all(|pair| pair[0] < pair[1])
                    && items.iter().all(|cursor| *cursor > 0)
                    && operations_count.is_none_or(|count| items.len() <= count as usize)
            })
            && if matches!(outcome.as_str(), "refused" | "erased") {
                values.is_empty() && boundary.is_none() && generation.is_none()
            } else {
                boundary.is_some_and(|value| {
                    value >= 0
                        && cursors.as_ref().and_then(|items| items.last()).is_none_or(|cursor| {
                            u64::try_from(value).ok().is_some_and(|v| v >= *cursor)
                        })
                })
            };
        let pending_bounds =
            cursors.as_ref().and_then(|items| Some((*items.first()?, *items.last()?)));
        let (generation_coherent, generation_cleanly_retired): (bool, bool) =
            match (pending_bounds, generation.as_deref()) {
                (None, None) => (true, false),
                (None, Some(_)) => (false, false),
                (Some((_, max_pending)), None) => (
                    connection
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_generations \
                             WHERE origin='legacy_unverified' AND transition_boundary>=?1)",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row(
                            [i64::try_from(max_pending).map_err(|_| EngineError::Storage)?],
                            |row| row.get(0),
                        )
                        .map_err(|_| EngineError::Storage)?,
                    false,
                ),
                (Some((min_pending, max_pending)), Some(generation_id))
                    if valid_generation_id(generation_id) =>
                {
                    let row_info: Option<(
                        Option<String>,
                        Option<String>,
                        Option<i64>,
                        Option<i64>,
                    )> = connection
                        .prepare_cached(
                            "SELECT role,origin,transition_boundary,retired_boundary \
                                 FROM _fathomdb_projection_generations \
                                 WHERE generation_id=?1",
                        )
                        .map_err(|_| EngineError::Storage)?
                        .query_row([generation_id], |row| {
                            Ok((
                                super::text_value(row, 0),
                                super::text_value(row, 1),
                                super::integer_value(row, 2),
                                super::integer_value(row, 3),
                            ))
                        })
                        .optional()
                        .map_err(|_| EngineError::Storage)?;
                    match row_info {
                        Some((role, origin, transition_boundary, retired_boundary)) => {
                            let cleanly_retired = role.as_deref() == Some("retired")
                                && transition_boundary.is_some_and(|tb| {
                                    u64::try_from(tb).ok().is_some_and(|tb| {
                                        origin.as_deref() == Some("rebuild") || min_pending > tb
                                    })
                                })
                                && retired_boundary.is_some_and(|rb| {
                                    u64::try_from(rb).ok().is_some_and(|rb| rb >= max_pending)
                                });
                            (true, cleanly_retired)
                        }
                        None => (false, false),
                    }
                }
                (Some(_), Some(_)) => (false, false),
            };
        if !(coherent && generation_coherent) {
            resume_si = 0;
            let mut item = finding(
                DataPlaneIntegrityFindingCodeV1::MutationReceiptCorrupt,
                DataPlaneIntegritySeverityV1::Error,
            );
            item.operation_id = Some(operation_id);
            push_step_finding(findings, item, max_findings)?;
            continue;
        }

        let start_idx = resume_si.saturating_sub(1) as usize;
        resume_si = 0;
        for (idx, cursor) in cursors.unwrap_or_default().into_iter().enumerate().skip(start_idx) {
            budget.take(CursorPosition {
                ci,
                sp: 1,
                li: rowid,
                si: (idx + 1) as u32,
                ..CursorPosition::default()
            })?;
            let cursor_i64 = i64::try_from(cursor).map_err(|_| EngineError::Storage)?;
            let owner_class: Option<Option<String>> = connection
                .prepare_cached(
                    "SELECT artifact_class FROM _fathomdb_artifact_revisions \
                     WHERE scope=?1 AND write_cursor=?2",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![&receipt_scope, cursor_i64], |row| {
                    Ok(super::text_value(row, 0))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let Some(Some(artifact_class)) =
                owner_class.filter(|class| matches!(class.as_deref(), Some("node" | "edge")))
            else {
                let mut item = finding(
                    DataPlaneIntegrityFindingCodeV1::MutationReceiptCorrupt,
                    DataPlaneIntegritySeverityV1::Error,
                );
                item.operation_id = Some(operation_id.clone());
                item.projection_generation_id = generation.clone();
                item.write_cursor = Some(cursor);
                push_step_finding(findings, item, max_findings)?;
                continue;
            };
            // Valid historical pre-generation (`legacy_unverified`) and cleanly retired prior
            // generation receipts (`role='retired'` with `origin='rebuild'` or
            // `min_pending > transition_boundary`, plus `retired_boundary >= max_pending`) are
            // expected after `configure_projections(...)`; skip dense point-completion against
            // superseded generations once structural coherence, current-generation authority,
            // canonical revision ownership, and canonical owner row existence have been verified.
            let Some(generation_id) = generation.as_deref() else {
                if current_gen_id.is_none() {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::MutationReadinessCorrupt,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.operation_id = Some(operation_id.clone());
                    item.write_cursor = Some(cursor);
                    push_step_finding(findings, item, max_findings)?;
                } else if !canonical_owner_row_exists(
                    connection,
                    &receipt_scope,
                    &artifact_class,
                    cursor_i64,
                )? {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::MutationReadinessUnavailable,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.operation_id = Some(operation_id.clone());
                    item.write_cursor = Some(cursor);
                    push_step_finding(findings, item, max_findings)?;
                }
                continue;
            };
            if generation_cleanly_retired
                && current_gen_id.as_deref().is_some_and(|curr| curr != generation_id)
            {
                if !canonical_owner_row_exists(
                    connection,
                    &receipt_scope,
                    &artifact_class,
                    cursor_i64,
                )? {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::MutationReadinessUnavailable,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.operation_id = Some(operation_id.clone());
                    item.projection_generation_id = generation.clone();
                    item.write_cursor = Some(cursor);
                    push_step_finding(findings, item, max_findings)?;
                }
                continue;
            }
            let expected_generation = crate::ProjectionGenerationId::new(generation_id.to_owned())
                .map_err(|_| EngineError::Storage)?;
            match crate::projection_generation::receipt_point_completion_at(
                connection,
                &receipt_scope,
                &operation_id,
                cursor,
                &expected_generation,
                effective_at_epoch_s,
                crate::ProjectionRuntimeStateV1::Absent,
            ) {
                Err(EngineError::ProjectionGeneration(error))
                    if error.reason
                        == crate::ProjectionGenerationErrorReason::ProjectionGenerationUnavailable =>
                {
                    // Under the active generation, `receipt_point_completion_at` returns
                    // `ProjectionGenerationUnavailable` when `dense_member_kind_at` returns
                    // `None` (e.g. a superseded, deleted, expired, or non-vector-committable
                    // canonical row). That is normal lifecycle progression when the matching
                    // class canonical owner row still exists; flag only when the canonical row
                    // is missing or the receipt does not belong to the active serving
                    // generation.
                    let canonical_row_exists =
                        current_gen_id.as_deref() == Some(generation_id)
                            && canonical_owner_row_exists(
                                connection,
                                &receipt_scope,
                                &artifact_class,
                                cursor_i64,
                            )?;
                    if !canonical_row_exists {
                        let mut item = finding(
                            DataPlaneIntegrityFindingCodeV1::MutationReadinessUnavailable,
                            DataPlaneIntegritySeverityV1::Error,
                        );
                        item.operation_id = Some(operation_id.clone());
                        item.projection_generation_id = generation.clone();
                        item.write_cursor = Some(cursor);
                        push_step_finding(findings, item, max_findings)?;
                    }
                }
                Err(EngineError::ProjectionGeneration(error))
                    if error.reason
                        == crate::ProjectionGenerationErrorReason::ProjectionGenerationCorrupt =>
                {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::MutationReadinessCorrupt,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.operation_id = Some(operation_id.clone());
                    item.projection_generation_id = generation.clone();
                    item.write_cursor = Some(cursor);
                    push_step_finding(findings, item, max_findings)?;
                }
                Err(EngineError::ProjectionGeneration(_)) => {
                    let mut item = finding(
                        DataPlaneIntegrityFindingCodeV1::MutationReceiptCorrupt,
                        DataPlaneIntegritySeverityV1::Error,
                    );
                    item.operation_id = Some(operation_id.clone());
                    item.projection_generation_id = generation.clone();
                    item.write_cursor = Some(cursor);
                    push_step_finding(findings, item, max_findings)?;
                }
                Err(_) => {
                    return Err(StepAbort::Error(
                        DataPlaneIntegrityErrorV1::new(
                            DataPlaneIntegrityErrorReasonV1::IntegrityCorrupt,
                            "",
                        )
                        .into(),
                    ));
                }
                Ok(_) => {}
            }
        }
    }
    Ok(budget.checked.saturating_sub(start))
}

fn run_edge_endpoint_integrity(
    connection: &Connection,
    ci: u32,
    resume_pos: Option<&CursorPosition>,
    max_findings: u32,
    budget: &mut StepBudget,
    findings: &mut Vec<DataPlaneIntegrityFindingV1>,
) -> Result<u32, StepAbort> {
    let start = budget.checked;
    let mut after_cursor = resume_pos.map_or(0_i64, |p| p.li);
    let mut resume_si = resume_pos.map_or(0u32, |p| p.si);
    let mut resume_scope =
        resume_pos.and_then(|p| if p.li2 > 0 { Some(p.ls1.clone()) } else { None });

    loop {
        let next_row: Option<(i64, String, String, String, Option<i64>)> = if resume_si > 0 {
            connection
                .prepare_cached(
                    "SELECT write_cursor, scope, from_id, to_id, superseded_at \
                     FROM canonical_edges WHERE write_cursor >= ?1 ORDER BY write_cursor LIMIT 1",
                )
                .map_err(|_| EngineError::Storage)?
                .query_row([after_cursor], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?
        } else {
            connection
                .prepare_cached(EDGE_ENDPOINT_OWNER_QUERY)
                .map_err(|_| EngineError::Storage)?
                .query_row(rusqlite::params![after_cursor, 1_i64], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                })
                .optional()
                .map_err(|_| EngineError::Storage)?
        };
        let Some((cursor, edge_scope, from_id, to_id, superseded_at)) = next_row else {
            break;
        };
        if resume_si == 0 {
            budget.take(CursorPosition {
                ci,
                sp: 0,
                li: after_cursor,
                si: 0,
                ..CursorPosition::default()
            })?;
        }
        after_cursor = cursor;

        if superseded_at.is_some() {
            resume_si = 0;
            resume_scope = None;
            continue;
        }
        let edge_cursor = u64::try_from(cursor).map_err(|_| EngineError::Storage)?;
        let start_ep = resume_si.saturating_sub(1) as usize;
        resume_si = 0;
        for (ep_idx, endpoint) in
            [from_id.as_str(), to_id.as_str()].into_iter().enumerate().skip(start_ep)
        {
            if active_node_exists_in_scope(connection, &edge_scope, endpoint)? {
                resume_scope = None;
                continue;
            }
            // Keyset-stream distinct active scopes in O(1) RAM using the
            // leading-`scope` index via `next_active_node_scope` +
            // `active_node_exists_in_scope`, persisting `ls1 = prev_scope`
            // across `--resume` boundaries.
            let mut cross_scope = false;
            let mut prev_scope = resume_scope.take();
            if other_active_node_scope_exists(connection, &edge_scope)
                .map_err(|_| EngineError::Storage)?
            {
                while let Some(other_scope) =
                    next_active_node_scope(connection, prev_scope.as_deref())
                        .map_err(|_| EngineError::Storage)?
                {
                    if other_scope == edge_scope {
                        prev_scope = Some(other_scope);
                        continue;
                    }
                    budget.take(CursorPosition {
                        ci,
                        sp: 0,
                        li: cursor,
                        li2: i64::from(prev_scope.is_some()),
                        si: (ep_idx + 1) as u32,
                        ls1: prev_scope.clone().unwrap_or_default(),
                        ..CursorPosition::default()
                    })?;
                    if active_node_exists_in_scope(connection, &other_scope, endpoint)? {
                        cross_scope = true;
                        break;
                    }
                    prev_scope = Some(other_scope);
                }
            }
            let (code, severity) = if cross_scope {
                (
                    DataPlaneIntegrityFindingCodeV1::CrossScopeEdgeEndpoint,
                    DataPlaneIntegritySeverityV1::Critical,
                )
            } else {
                (
                    DataPlaneIntegrityFindingCodeV1::DanglingEdgeEndpoint,
                    DataPlaneIntegritySeverityV1::Error,
                )
            };
            let mut item = finding(code, severity);
            item.write_cursor = Some(edge_cursor);
            push_step_finding(findings, item, max_findings)?;
        }
    }
    Ok(budget.checked.saturating_sub(start))
}

pub(super) fn execute_streaming(
    connection: &mut Connection,
    mut request: DataPlaneIntegrityRequestV1,
) -> Result<DataPlaneIntegrityResultV1, EngineError> {
    validate_request(&request)?;
    request.checks.sort_unstable();
    let transaction = connection.transaction().map_err(|_| EngineError::Storage)?;

    let observed_write_boundary = load_next_cursor(&transaction);
    let dependency_generation = integrity_dependency_generation(&transaction)?.unwrap_or(0);
    let mut projection_generation_id = transaction
        .query_row(
            "SELECT generation_id FROM _fathomdb_projection_generation_current WHERE singleton=1",
            [],
            |row| Ok(text_value(row, 0).filter(|value| valid_generation_id(value))),
        )
        .optional()
        .map_err(|_| EngineError::Storage)?
        .flatten()
        .unwrap_or_default();

    let (db_id, read_context_key) = load_cursor_auth_material(&transaction)?;
    let mask = checks_bitmask(&request.checks);
    let fp = compute_snapshot_fingerprint(
        &transaction,
        observed_write_boundary,
        dependency_generation,
        &projection_generation_id,
    )?;

    let resumed = match request.resume_cursor.as_deref() {
        Some(token) => Some(decode_and_verify_cursor(token, &read_context_key, &db_id, mask, &fp)?),
        None => None,
    };

    let effective_at_epoch_s = resumed.as_ref().map_or_else(current_epoch_seconds, |c| c.eff);
    let start_ci = resumed.as_ref().map_or(0u32, |c| c.pos.ci);

    let mut budget = StepBudget::new(request.max_work_units, request.unbounded);
    let mut check_counts = Vec::with_capacity(request.checks.len());
    let mut findings = Vec::new();
    let mut exhausted_pos: Option<CursorPosition> = None;
    let mut findings_truncated = false;

    for (idx, check) in request.checks.iter().copied().enumerate() {
        let ci = idx as u32;
        if ci < start_ci {
            check_counts.push(DataPlaneIntegrityCheckCountV1 {
                schema_version: SCHEMA_VERSION,
                check,
                checked_count: 0,
                finding_count: 0,
            });
            continue;
        }
        let check_resume = resumed.as_ref().filter(|c| c.pos.ci == ci).map(|c| &c.pos);
        let finding_start = findings.len();
        let checked_start = budget.checked;
        let step_res = match check {
            DataPlaneIntegrityCheckV1::DependencyChain => run_dependency_chain(
                &transaction,
                ci,
                check_resume,
                request.max_findings,
                &mut budget,
                &mut findings,
            ),
            DataPlaneIntegrityCheckV1::ActiveSearchableOrphans => run_active_searchable_orphans(
                &transaction,
                ci,
                check_resume,
                effective_at_epoch_s,
                request.max_findings,
                &mut budget,
                &mut findings,
            ),
            DataPlaneIntegrityCheckV1::ProjectionGeneration => {
                match run_projection_generation(
                    &transaction,
                    ci,
                    check_resume,
                    effective_at_epoch_s,
                    request.max_findings,
                    &mut budget,
                    &mut findings,
                ) {
                    Ok((count, observed)) => {
                        projection_generation_id = observed;
                        Ok(count)
                    }
                    Err(abort) => Err(abort),
                }
            }
            DataPlaneIntegrityCheckV1::MutationReadiness => run_mutation_readiness(
                &transaction,
                ci,
                check_resume,
                effective_at_epoch_s,
                request.max_findings,
                &mut budget,
                &mut findings,
            ),
            DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity => run_edge_endpoint_integrity(
                &transaction,
                ci,
                check_resume,
                request.max_findings,
                &mut budget,
                &mut findings,
            ),
        };

        match step_res {
            Ok(count) => {
                check_counts.push(DataPlaneIntegrityCheckCountV1 {
                    schema_version: SCHEMA_VERSION,
                    check,
                    checked_count: count,
                    finding_count: u32::try_from(findings.len() - finding_start)
                        .map_err(|_| bound_error())?,
                });
            }
            Err(StepAbort::BudgetExhausted(pos)) => {
                check_counts.push(DataPlaneIntegrityCheckCountV1 {
                    schema_version: SCHEMA_VERSION,
                    check,
                    checked_count: budget.checked.saturating_sub(checked_start),
                    finding_count: u32::try_from(findings.len() - finding_start)
                        .map_err(|_| bound_error())?,
                });
                exhausted_pos = Some(pos);
                break;
            }
            Err(StepAbort::Error(EngineError::DataPlaneIntegrity(ref e)))
                if request.unbounded
                    && e.reason == DataPlaneIntegrityErrorReasonV1::IntegrityBoundExceeded
                    && e.field_path == "/maxFindings" =>
            {
                check_counts.push(DataPlaneIntegrityCheckCountV1 {
                    schema_version: SCHEMA_VERSION,
                    check,
                    checked_count: budget.checked.saturating_sub(checked_start),
                    finding_count: u32::try_from(findings.len() - finding_start)
                        .map_err(|_| bound_error())?,
                });
                findings_truncated = true;
                break;
            }
            Err(StepAbort::Error(err)) => return Err(err),
        }
    }

    let (complete, next_cursor) = match exhausted_pos {
        Some(pos) => {
            let token = encode_cursor(
                &DataPlaneIntegrityCursorV1 {
                    v: 1,
                    db: db_id,
                    checks: mask,
                    eff: effective_at_epoch_s,
                    fp,
                    pos,
                },
                &read_context_key,
            )?;
            (false, Some(token))
        }
        None if findings_truncated => (false, None),
        None => (true, None),
    };

    transaction.commit().map_err(|_| EngineError::Storage)?;
    Ok(DataPlaneIntegrityResultV1 {
        schema_version: SCHEMA_VERSION,
        read_boundary: DataPlaneIntegrityBoundaryV1 {
            schema_version: SCHEMA_VERSION,
            effective_at_epoch_s,
            observed_write_boundary,
            dependency_generation,
            projection_generation_id,
        },
        check_counts,
        checked_count: budget.checked,
        findings,
        complete,
        next_cursor,
    })
}

/// Composite row-value keyset query for `canonical_property_values` (`WITHOUT ROWID`,
/// `PRIMARY KEY(entity_class, write_cursor, attr_name)` — all three columns `NOT NULL`).
/// Row-value syntax compiles to an `O(log N)` primary-key B-tree seek instead of
/// `MULTI-INDEX OR` + `USE TEMP B-TREE FOR ORDER BY`.
const CPV_KEYSET_NEXT_SQL: &str = "\
SELECT entity_class, write_cursor, attr_name \
FROM canonical_property_values \
WHERE (entity_class, write_cursor, attr_name) > (?1, ?2, ?3) \
ORDER BY entity_class, write_cursor, attr_name LIMIT 1";

#[cfg(test)]
#[test]
fn cpv_keyset_next_query_uses_primary_key_seek_without_temp_btree() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("cpv-plan.sqlite");
    let engine = crate::Engine::open(&db_path).unwrap().engine;
    engine.close().unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let explain_sql = format!("EXPLAIN QUERY PLAN {CPV_KEYSET_NEXT_SQL}");
    let mut stmt = conn.prepare(&explain_sql).unwrap();
    let details: Vec<String> = stmt
        .query_map(rusqlite::params!["node", 1_i64, "region"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let joined = details.join(" | ");
    assert!(
        joined.contains("SEARCH canonical_property_values USING PRIMARY KEY"),
        "expected PRIMARY KEY seek, got: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE") && !joined.contains("MULTI-INDEX OR"),
        "unexpected O(N^2) temp B-tree or MULTI-INDEX OR plan: {joined}"
    );
}

#[cfg(test)]
#[test]
fn backfilled_multi_projection_property_fts_streaming_and_resume_match_and_catch_duplicates() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
        DataPlaneIntegrityRequestV1, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, PropertyValue, SourceId,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("backfill-prop-fts.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    let searchable = |name: &str| ProjectionSpec {
        name: name.into(),
        roles: std::collections::BTreeSet::from([ProjectionRole::Searchable]),
        source: None,
        fts: Some(crate::ProjectionFts::default()),
        vector: None,
        entity_class: PropertyEntityClass::Node,
    };
    engine.configure_projections(&[searchable("attr_a")], &[]).unwrap();

    let mut writes = Vec::new();
    for i in 0..40_u32 {
        let mut props = std::collections::BTreeMap::new();
        props.insert("attr_a".into(), PropertyValue::String(format!("alpha-{i}")));
        props.insert("attr_b".into(), PropertyValue::String(format!("beta-{i}")));
        writes.push(PreparedWrite::Node {
            kind: "note".into(),
            body: format!("plain prose body {i} without json braces"),
            source_id: SourceId::new("src-backfill").unwrap(),
            logical_id: Some(format!("node-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();

    // Register `attr_b` AFTER ingest so `property_search_index` backfills
    // `attr_b` rows at higher rowids than `attr_a` (non-globally-monotonic
    // `write_cursor` order across `attr_name`s).
    engine.configure_projections(&[searchable("attr_a"), searchable("attr_b")], &[]).unwrap();
    engine.close().unwrap();

    // Confirm precondition: `property_search_index` actually has 80 rows with
    // all backfilled `attr_b` rows at strictly higher rowids than `attr_a`.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let total: i64 =
            conn.query_row("SELECT COUNT(*) FROM property_search_index", [], |r| r.get(0)).unwrap();
        let max_a: i64 = conn
            .query_row(
                "SELECT MAX(rowid) FROM property_search_index WHERE attr_name = 'attr_a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let min_b: i64 = conn
            .query_row(
                "SELECT MIN(rowid) FROM property_search_index WHERE attr_name = 'attr_b'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(total, 80);
        assert!(
            min_b > max_a,
            "expected backfilled attr_b after attr_a: min_b={min_b} max_a={max_a}"
        );
    }

    let run_paged = |path: &std::path::Path| {
        let mut cursor: Option<String> = None;
        let mut findings = Vec::new();
        let mut pages = 0usize;
        loop {
            let mut req = DataPlaneIntegrityRequestV1::new(
                vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
                15,
                100,
            )
            .unwrap();
            if let Some(token) = cursor.take() {
                req = req.with_resume_cursor(token);
            }
            let res = inspect_data_plane_integrity(path, req).unwrap();
            findings.extend(res.findings);
            pages += 1;
            if res.complete {
                assert!(res.next_cursor.is_none());
                break;
            }
            cursor = res.next_cursor;
            assert!(cursor.is_some());
        }
        assert!(pages >= 4, "expected multi-page resume across backfilled FTS, got {pages}");
        findings
    };

    let unb_req = || {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            10_000,
            100,
        )
        .unwrap();
        req.unbounded = true;
        req
    };

    let unb_clean = inspect_data_plane_integrity(&db_path, unb_req()).unwrap();
    assert!(unb_clean.complete && unb_clean.findings.is_empty(), "{unb_clean:?}");
    assert!(run_paged(&db_path).is_empty());

    // Inject a non-adjacent out-of-order duplicate for `attr_b` at the tail of
    // `property_search_index` (separated by many rows across resume boundaries)
    // and verify both `--unbounded` and `--resume` detect the exact same finding.
    let dup_cursor: i64 = {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let wc: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(attr_name, attr_value, write_cursor) VALUES ('attr_b', 'beta-3', ?1)",
            [wc],
        )
        .unwrap();
        wc
    };

    let unb_dup = inspect_data_plane_integrity(&db_path, unb_req()).unwrap();
    let paged_dup = run_paged(&db_path);
    assert_eq!(unb_dup.findings, paged_dup);
    assert!(
        unb_dup.findings.iter().any(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(dup_cursor as u64)
        }),
        "expected non-adjacent duplicate finding for cursor {dup_cursor}, got {:?}",
        unb_dup.findings
    );

    // Also test BOTH resume-boundary hazards in one store:
    // (a) an earlier corrupt TEXT `write_cursor` row for `attr_b` (must not
    //     mask `prior_max` under SQLite's INTEGER < TEXT ordering), and
    // (b) an interleaved multi-attribute duplicate `(wc, attr_a), (wc, attr_b),
    //     (wc, attr_a)` split across a `--max-work 1` resume boundary.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let wc_interleaved: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-39'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // Earlier corrupt TEXT `write_cursor` before the resumed tail.
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1000, 'attr_b', 'corrupt-text', 'not-an-integer')",
            [],
        )
        .unwrap();
        // Interleaved duplicate for `attr_a` separated by an `attr_b` row.
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1001, 'attr_a', 'alpha-39', ?1)",
            [wc_interleaved],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1002, 'attr_b', 'beta-39', ?1)",
            [wc_interleaved],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1003, 'attr_a', 'alpha-39', ?1)",
            [wc_interleaved],
        )
        .unwrap();
        // Trailing non-adjacent duplicate for `attr_b` AFTER corrupt TEXT row 1000
        // proving `prior_max` is not erased by SQLite's INTEGER < TEXT ordering.
        conn.execute(
            "INSERT INTO property_search_index(rowid, attr_name, attr_value, write_cursor) \
             VALUES (1004, 'attr_b', 'beta-3', ?1)",
            [dup_cursor],
        )
        .unwrap();
    }

    let unb_edge = inspect_data_plane_integrity(&db_path, unb_req()).unwrap();
    // Use `max_work_units = 1` to deterministically force resume boundaries
    // between every single row (`1000`, `1001`, `1002`, `1003`, `1004`).
    let mut cursor: Option<String> = None;
    let mut paged_edge = Vec::new();
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            1,
            100,
        )
        .unwrap();
        if let Some(token) = cursor.take() {
            req = req.with_resume_cursor(token);
        }
        let res = inspect_data_plane_integrity(&db_path, req).unwrap();
        paged_edge.extend(res.findings);
        if res.complete {
            break;
        }
        cursor = res.next_cursor;
    }
    assert_eq!(
        unb_edge.findings, paged_edge,
        "unbounded vs resumed findings diverged on edge cases"
    );
}

#[cfg(test)]
#[test]
fn dep_keyset_next_query_uses_primary_key_seek_without_temp_btree() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("dep-plan.sqlite");
    let engine = crate::Engine::open(&db_path).unwrap().engine;
    engine.close().unwrap();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let explain_sql = format!("EXPLAIN QUERY PLAN {}", super::DEP_KEYSET_NEXT_SQL);
    let mut stmt = conn.prepare(&explain_sql).unwrap();
    let details: Vec<String> = stmt
        .query_map(rusqlite::params!["default", "dep-1", 1_i64], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let joined = details.join(" | ");
    assert!(
        joined.contains("SEARCH _fathomdb_source_dependencies USING INDEX"),
        "expected indexed seek on _fathomdb_source_dependencies, got: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE") && !joined.contains("SCAN _fathomdb_source_dependencies"),
        "unexpected O(N^2) temp B-tree or table scan plan: {joined}"
    );
}

#[cfg(test)]
#[test]
fn path_a_missing_vector_chunk_attrs_row_is_detected_by_dpi() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1,
        Engine, InitialState, PreparedWrite, ProjectionRole, ProjectionSpec, PropertyEntityClass,
        PropertyValue, SourceId,
    };
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity};
    use std::sync::Arc;

    struct ConstEmbedder;
    impl Embedder for ConstEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("const-test-emb", "1", 8)
        }
        fn embed(&self, _text: &str) -> Result<Vec<f32>, EmbedderError> {
            Ok(vec![0.35355338; 8])
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("chunk-attrs-missing.sqlite");
    {
        let opened =
            Engine::open_with_embedder_for_test(&db_path, Arc::new(ConstEmbedder)).unwrap();
        let engine = opened.engine;
        engine.configure_vector_kind_for_test("doc").unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "topic".into(),
                    roles: std::collections::BTreeSet::from([ProjectionRole::Filterable]),
                    source: None,
                    fts: None,
                    vector: None,
                    entity_class: PropertyEntityClass::Node,
                }],
                &[],
            )
            .unwrap();
        let mut props = std::collections::BTreeMap::new();
        props.insert("topic".into(), PropertyValue::String("alpha".into()));
        engine
            .write(&[PreparedWrite::Node {
                kind: "doc".into(),
                body: "path a chunk attr detection test".into(),
                source_id: SourceId::new("src-attrs").unwrap(),
                logical_id: Some("note:1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            }])
            .unwrap();
        engine.drain(30_000).unwrap();
        engine.close().unwrap();
    }

    // Confirm clean before corruption and verify `_fathomdb_vector_chunk_attrs` is populated.
    let clean = inspect_data_plane_integrity(
        &db_path,
        DataPlaneIntegrityRequestV1::new_unbounded(None, 100).unwrap(),
    )
    .unwrap();
    assert!(
        clean.findings.is_empty(),
        "expected clean store before deletion: {:?}",
        clean.findings
    );

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let deleted = conn.execute("DELETE FROM _fathomdb_vector_chunk_attrs", []).unwrap();
        assert!(deleted >= 1, "precondition: expected >= 1 _fathomdb_vector_chunk_attrs row");
    }

    // Both ActiveSearchableOrphans and ProjectionGeneration must catch the missing attr row.
    for check in [
        DataPlaneIntegrityCheckV1::ActiveSearchableOrphans,
        DataPlaneIntegrityCheckV1::ProjectionGeneration,
    ] {
        let res = inspect_data_plane_integrity(
            &db_path,
            DataPlaneIntegrityRequestV1::new_unbounded(Some(vec![check]), 100).unwrap(),
        )
        .unwrap();
        assert!(
            !res.findings.is_empty(),
            "expected finding for deleted _fathomdb_vector_chunk_attrs in {check:?}"
        );
    }

    // Also verify `vr.rowid != vr.write_cursor`: remap vector rowid to an offset
    // distinct from canonical `write_cursor` and verify the finding still fires
    // and attributes the canonical `owner_write_cursor` (not the vector rowid).
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let (old_rowid, owner_wc): (i64, i64) = conn
            .query_row("SELECT rowid, write_cursor FROM _fathomdb_vector_rows LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let shifted_rowid = old_rowid + 500;
        let rowids_blob: Vec<u8> = conn
            .query_row("SELECT rowids_blob FROM _fathomdb_vector_chunks LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let mut patched = rowids_blob;
        patched[0..8].copy_from_slice(&shifted_rowid.to_le_bytes());
        conn.execute("UPDATE _fathomdb_vector_chunks SET rowids_blob = ?1", [&patched]).unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_row_loc SET rowid = ?1 WHERE rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_f32 SET rowid = ?1 WHERE rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_rows SET rowid = ?1 WHERE rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        conn.execute(
            "UPDATE _fathomdb_vector_spans SET vector_rowid = ?1 WHERE vector_rowid = ?2",
            rusqlite::params![shifted_rowid, old_rowid],
        )
        .unwrap();
        drop(conn);

        let res = inspect_data_plane_integrity(
            &db_path,
            DataPlaneIntegrityRequestV1::new_unbounded(
                Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
                100,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(
            res.findings.iter().any(|f| {
                f.code == crate::DataPlaneIntegrityFindingCodeV1::DenseProjectionIdentityMismatch
                    && f.write_cursor == Some(owner_wc as u64)
            }),
            "expected DenseProjectionIdentityMismatch attributed to owner_wc={owner_wc} (not shifted_rowid={shifted_rowid}), got: {:?}",
            res.findings
        );
    }
}

#[cfg(test)]
#[test]
fn unbounded_dpi_truncates_findings_cleanly_instead_of_discarding_with_error() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityRequestV1,
        Engine,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("unbounded-findings-trunc.sqlite");
    {
        let engine = Engine::open(&db_path).unwrap().engine;
        engine.close().unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        for i in 1..=12_i64 {
            conn.execute(
                "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES (?1, 'orphan', 'note', ?2)",
                rusqlite::params![1000 + i, 9000 + i],
            )
            .unwrap();
        }
    }

    let req = DataPlaneIntegrityRequestV1::new_unbounded(
        Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
        5,
    )
    .unwrap();
    let res = inspect_data_plane_integrity(&db_path, req)
        .expect("unbounded DPI must return truncated findings instead of IntegrityBoundExceeded");
    assert_eq!(res.findings.len(), 5);
    assert!(!res.complete);
    assert!(res.next_cursor.is_none());

    // Also verify --unbounded accepts >100 max_findings (up to 10_000).
    let req_large = DataPlaneIntegrityRequestV1::new_unbounded(
        Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
        250,
    )
    .unwrap();
    let res_large = inspect_data_plane_integrity(&db_path, req_large).unwrap();
    assert_eq!(res_large.findings.len(), 12);
    assert!(res_large.complete);
}

#[cfg(test)]
#[test]
fn unbounded_and_resume_match_on_interleaved_prop_fts_and_non_adjacent_body_fts_duplicates() {
    use crate::{
        inspect_data_plane_integrity, DataPlaneIntegrityCheckV1, DataPlaneIntegrityFindingCodeV1,
        DataPlaneIntegrityRequestV1, Engine, InitialState, PreparedWrite, ProjectionRole,
        ProjectionSpec, PropertyEntityClass, PropertyValue, SourceId,
    };

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("interleaved-and-non-adjacent-dups.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    let searchable = |name: &str| ProjectionSpec {
        name: name.into(),
        roles: std::collections::BTreeSet::from([ProjectionRole::Searchable]),
        source: None,
        fts: Some(crate::ProjectionFts::default()),
        vector: None,
        entity_class: PropertyEntityClass::Node,
    };
    engine.configure_projections(&[searchable("attr_a"), searchable("attr_b")], &[]).unwrap();

    let mut writes = Vec::new();
    for i in 1..=2_u32 {
        let mut props = std::collections::BTreeMap::new();
        props.insert("attr_a".into(), PropertyValue::String(format!("alpha-{i}")));
        props.insert("attr_b".into(), PropertyValue::String(format!("beta-{i}")));
        writes.push(PreparedWrite::Node {
            kind: "note".into(),
            body: format!("body-{i}"),
            source_id: SourceId::new("src-interleave").unwrap(),
            logical_id: Some(format!("node-{i}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    engine.write(&writes).unwrap();
    engine.close().unwrap();

    let (wc1, wc2): (i64, i64) = {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let w1: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let w2: i64 = conn
            .query_row(
                "SELECT write_cursor FROM canonical_nodes WHERE logical_id = 'node-2'",
                [],
                |r| r.get(0),
            )
            .unwrap();

        // Case 1: Interleaved 5-row `property_search_index` duplicate where
        // `(wc1, attr_b, TAMPERED-DUP)` sits AFTER `(wc2, attr_a)` so a single
        // global stream would miss it while `sp = 14` treats it as per-attr adjacent.
        conn.execute("DELETE FROM property_search_index", []).unwrap();
        conn.execute(
            "INSERT INTO property_search_index(rowid, write_cursor, attr_name, attr_value) VALUES \
             (1, ?1, 'attr_a', 'alpha-1'), \
             (2, ?1, 'attr_b', 'beta-1'), \
             (3, ?2, 'attr_a', 'alpha-2'), \
             (4, ?1, 'attr_b', 'TAMPERED-DUP'), \
             (5, ?2, 'attr_b', 'beta-2')",
            rusqlite::params![w1, w2],
        )
        .unwrap();

        // Case 2: Non-adjacent out-of-order `search_index` duplicate
        // `[(wc2), (wc1), (wc2)]` must be reported ONCE (not twice) in both modes.
        conn.execute("DELETE FROM search_index", []).unwrap();
        conn.execute(
            "INSERT INTO search_index(rowid, body, kind, write_cursor) VALUES \
             (1, 'body-2', 'note', ?2), \
             (2, 'body-1', 'note', ?1), \
             (3, 'body-2', 'note', ?2)",
            rusqlite::params![w1, w2],
        )
        .unwrap();
        (w1, w2)
    };

    let unb = inspect_data_plane_integrity(
        &db_path,
        DataPlaneIntegrityRequestV1::new_unbounded(
            Some(vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans]),
            100,
        )
        .unwrap(),
    )
    .unwrap();
    assert!(unb.complete);

    let mut cursor: Option<String> = None;
    let mut paged = Vec::new();
    loop {
        let mut req = DataPlaneIntegrityRequestV1::new(
            vec![DataPlaneIntegrityCheckV1::ActiveSearchableOrphans],
            2,
            100,
        )
        .unwrap();
        if let Some(tok) = cursor.take() {
            req = req.with_resume_cursor(tok);
        }
        let res = inspect_data_plane_integrity(&db_path, req).unwrap();
        paged.extend(res.findings);
        if res.complete {
            break;
        }
        cursor = res.next_cursor;
    }

    assert_eq!(unb.findings, paged, "unbounded and resumed findings must match 1-to-1");
    let wc1_mismatches = unb
        .findings
        .iter()
        .filter(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(wc1 as u64)
        })
        .count();
    let wc2_mismatches = unb
        .findings
        .iter()
        .filter(|f| {
            f.code == DataPlaneIntegrityFindingCodeV1::SearchProjectionIdentityMismatch
                && f.write_cursor == Some(wc2 as u64)
        })
        .count();
    assert_eq!(
        wc1_mismatches, 1,
        "interleaved TAMPERED-DUP for wc1 must emit exactly 1 SearchProjectionIdentityMismatch: {:?}",
        unb.findings
    );
    assert_eq!(
        wc2_mismatches, 1,
        "non-adjacent search_index duplicate for wc2 must emit exactly 1 finding (no double-report): {:?}",
        unb.findings
    );
}

#[cfg(test)]
#[test]
fn duplicate_fts_runs_retain_only_the_two_members_needed_for_classification() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("duplicate-runs.sqlite");
    crate::Engine::open(&path).unwrap().engine.close().unwrap();
    let conn = Connection::open(path).unwrap();
    for cursor in [7, 7, 7, 7, 8] {
        conn.execute(
            "INSERT INTO search_index(write_cursor,body,kind) VALUES (?1,'body','doc')",
            [cursor],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO property_search_index(write_cursor,attr_name,attr_value) VALUES (?1,'tag','blue')",
            [cursor],
        )
        .unwrap();
    }

    let mut body_stmt = conn
        .prepare("SELECT rowid,write_cursor,body,kind FROM search_index ORDER BY rowid")
        .unwrap();
    let mut body = BodyFtsStream::new(&mut body_stmt).unwrap();
    let mut prop_stmt = conn
        .prepare("SELECT rowid,write_cursor,attr_value FROM property_search_index WHERE attr_name=?1 ORDER BY rowid")
        .unwrap();
    let mut prop = PropFtsAttrStream::new(&mut prop_stmt, "tag").unwrap();
    let (mut body_hint, mut body_started) = (0, false);
    let (mut prop_hint, mut prop_started, mut prop_eof) = (0, false, false);
    for (cursor, expected) in [(7, 2), (8, 1), (9, 0)] {
        let lengths = [
            body.take_rows_for_cursor(&conn, "search_index", cursor).unwrap().len(),
            prop.take_rows_for_cursor(&conn, cursor).unwrap().len(),
            find_body_fts_rows(&conn, "search_index", cursor, &mut body_hint, &mut body_started)
                .unwrap()
                .len(),
            find_property_fts_rows(
                &conn,
                cursor,
                "tag",
                &mut prop_hint,
                &mut prop_started,
                &mut prop_eof,
                true,
            )
            .unwrap()
            .len(),
        ];
        assert_eq!(lengths, [expected; 4], "cursor {cursor}");
    }
}
