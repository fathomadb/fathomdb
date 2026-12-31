//! Per-connection session: the default store and, per `(store, scope_key)`,
//! the last 256 continuations, response ids, frozen read contexts, and last
//! observed visibility state (interface §5, `AC32-MCP-SAFETY-04`). Handles are
//! short server-side keys, not encoded state, so a forged or cross-scope handle
//! simply misses (MR-041.5).
//!
//! Grouped continuations additionally enforce a `1 MiB` per-entry limit and a
//! `16 MiB` aggregate session-wide byte limit across all `(store, scope_key)`
//! buckets, with lifetime-aware `Arc` drop accounting (`ADR-0.8.37` §9).

use std::collections::{BTreeMap, VecDeque};
use std::mem::size_of;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use fathomdb_sdk::{FrozenReadContextV1, GroupingDiagnostics, VisibilityStateV1};

use crate::config::SearchMode;
use crate::ledger::{
    canonical_search_owned_bytes, grouping_diag_owned_bytes, opt_string_cap_bytes,
    visibility_owned_bytes, DIGEST_SCRATCH_BYTES, MAX_GROUPED_ENTRY_BYTES,
    MAX_GROUPED_SESSION_BYTES,
};
use crate::output::DriftLabel;
use crate::shape::CanonicalSearch;

/// Handles kept per `(store, scope_key)` and kind; the least recently used is dropped.
pub(crate) const HANDLES_PER_STORE: usize = 256;

/// Shared immutable state of one fixed-100 grouped search continuation chain.
///
/// Never caches record bodies, snippets, properties, or explanations — only
/// snapshot/witness/material commitments and original immutable engine-minted
/// evidence refs for evidence routes.
#[derive(Debug)]
pub(crate) struct GroupedState {
    pub(crate) visibility: VisibilityStateV1,
    pub(crate) grouping: GroupingDiagnostics,
    pub(crate) material: [u8; 32],
    pub(crate) canonical_explain: bool,
    pub(crate) query_vector_sha256: Option<[u8; 32]>,
    pub(crate) frozen_handle: Option<String>,
    pub(crate) frozen_token_digest: Option<[u8; 32]>,
    pub(crate) original_evidence_refs: Option<Vec<String>>,
    pub(crate) evidence_authority_digest: Option<[u8; 32]>,
    pub(crate) total_hits: usize,
}

impl GroupedState {
    /// Measure actual owned capacities, struct sizes (including private witness
    /// `Option<[u8; 32]>` alignment), digests, authority strings, and digest scratch.
    #[must_use]
    pub(crate) fn owned_bytes(&self) -> usize {
        let mut bytes = size_of::<GroupedStateLease>()
            .saturating_add(visibility_owned_bytes(&self.visibility))
            .saturating_add(grouping_diag_owned_bytes(&self.grouping))
            .saturating_add(opt_string_cap_bytes(&self.frozen_handle))
            .saturating_add(DIGEST_SCRATCH_BYTES);
        if let Some(refs) = &self.original_evidence_refs {
            bytes = bytes.saturating_add(refs.capacity().saturating_mul(size_of::<String>()));
            for token in refs {
                bytes = bytes.saturating_add(token.capacity());
            }
        }
        bytes
    }
}

/// Lifetime-aware lease over one shared `GroupedState` allocation.
///
/// Evicting a handle from the session tables drops only that table's `Arc`
/// clone; `charged_bytes` stays accounted in `ledger` until the LAST `Arc`
/// (including any in-flight continuation handler) actually drops.
#[derive(Debug)]
pub(crate) struct GroupedStateLease {
    pub(crate) state: GroupedState,
    charged_bytes: usize,
    ledger: Arc<AtomicUsize>,
}

impl GroupedStateLease {
    #[must_use]
    pub(crate) fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }
}

impl Drop for GroupedStateLease {
    fn drop(&mut self) {
        self.ledger.fetch_sub(self.charged_bytes, Ordering::AcqRel);
    }
}

/// The state a continuation re-runs.
#[derive(Clone, Debug)]
pub(crate) struct Continuation {
    pub(crate) epoch: u64,
    pub(crate) args: CanonicalSearch,
    pub(crate) offset: usize,
    pub(crate) validity_instant: i64,
    /// Shared grouped fixed-100 proof/authority state when `args.collapse.is_some()`.
    pub(crate) grouped: Option<Arc<GroupedStateLease>>,
}

/// Error returned when a grouped continuation entry cannot fit session bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GroupedBudgetError {
    EntryTooLarge,
    SessionFull,
}

/// One frozen read context minted or reused in this session.
///
/// `FrozenReadContextV1` tokens are durable across store close/reopen, so this
/// cache entry holds only the authenticated token without a global epoch or
/// `VisibilityStateV1` pre-gate (`ADR-0.8.32 #103`).
#[derive(Clone, Debug)]
pub(crate) struct FrozenEntry {
    pub(crate) context: FrozenReadContextV1,
}

/// One graph expansion pagination cursor minted in this session (`ADR-0.8.39 #113`).
///
/// Raw `fdbgc1.` engine tokens never leave the MCP server; callers receive an
/// opaque `g<epoch>-<16hex>` handle scoped to `(store, scope_key)`. Like
/// [`FrozenEntry`], `fdbgc1.` cursors carry DB-local HMAC authentication and
/// watermark/frozen-token validation that survive idle store close/reopen, so
/// this cache entry intentionally omits a global epoch pre-gate and delegates
/// drift detection to the engine.
#[derive(Clone, Debug)]
pub(crate) struct GraphCursorEntry {
    pub(crate) raw_cursor: String,
    pub(crate) validity_instant: i64,
    pub(crate) frozen_handle: Option<String>,
    pub(crate) edge_predicates_sha256: [u8; 32],
    pub(crate) target_predicates_sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ResponseCursor {
    Unique(u64),
    Ambiguous,
}

impl ResponseCursor {
    fn include(&mut self, cursor: u64) {
        if matches!(self, Self::Unique(existing) if *existing != cursor) {
            *self = Self::Ambiguous;
        }
    }

    pub(crate) fn cursor(self) -> Option<u64> {
        match self {
            Self::Unique(cursor) => Some(cursor),
            Self::Ambiguous => None,
        }
    }
}

pub(crate) fn fold_response_refs(
    entries: impl IntoIterator<Item = (String, u64)>,
) -> BTreeMap<String, ResponseCursor> {
    let mut refs = BTreeMap::new();
    for (reference, cursor) in entries {
        refs.entry(reference)
            .and_modify(|value: &mut ResponseCursor| value.include(cursor))
            .or_insert(ResponseCursor::Unique(cursor));
    }
    refs
}

/// What feedback needs to credit a response (MR-024).
#[derive(Clone, Debug)]
pub(crate) struct ResponseContext {
    pub(crate) epoch: u64,
    pub(crate) mode: SearchMode,
    /// The telemetry query id of a captured hybrid search.
    pub(crate) query_id: Option<String>,
    /// One cursor or absorbing ambiguity per returned reference, never last-wins.
    pub(crate) refs: BTreeMap<String, ResponseCursor>,
}

struct Lru<V> {
    entries: VecDeque<(String, V)>,
}

impl<V: Clone> Lru<V> {
    fn new() -> Self {
        Self { entries: VecDeque::new() }
    }

    fn insert(&mut self, key: String, value: V) {
        self.entries.retain(|(existing, _)| *existing != key);
        self.entries.push_back((key, value));
        while self.entries.len() > HANDLES_PER_STORE {
            self.entries.pop_front();
        }
    }

    fn get(&mut self, key: &str) -> Option<V> {
        let index = self.entries.iter().position(|(existing, _)| existing == key)?;
        let entry = self.entries.remove(index)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    fn peek(&self, key: &str) -> Option<V> {
        self.entries.iter().find(|(existing, _)| existing == key).map(|(_, value)| value.clone())
    }

    fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|(existing, _)| existing == key)
    }
}

struct ContinuationSlot {
    key: String,
    value: Continuation,
    /// Non-zero only for grouped continuation entries; tracks per-handle owned bytes.
    grouped_handle_bytes: usize,
    /// Monotonic global access sequence for cross-bucket grouped LRU eviction.
    last_used_seq: u64,
}

fn continuation_handle_bytes(key: &String, args: &CanonicalSearch) -> usize {
    continuation_handle_bytes_for_len(key.capacity(), canonical_search_owned_bytes(args))
}

/// Exact per-handle grouped continuation slot bytes for a handle of `key_cap`
/// capacity and a `CanonicalSearch` of `canonical_bytes` owned bytes.
#[must_use]
pub(crate) fn continuation_handle_bytes_for_len(key_cap: usize, canonical_bytes: usize) -> usize {
    size_of::<ContinuationSlot>().saturating_add(key_cap).saturating_add(canonical_bytes)
}

struct Tables {
    continuations: VecDeque<ContinuationSlot>,
    responses: Lru<ResponseContext>,
    frozen_contexts: Lru<FrozenEntry>,
    graph_cursors: Lru<GraphCursorEntry>,
    last_state: Option<VisibilityStateV1>,
}

impl Tables {
    fn new() -> Self {
        Self {
            continuations: VecDeque::new(),
            responses: Lru::new(),
            frozen_contexts: Lru::new(),
            graph_cursors: Lru::new(),
            last_state: None,
        }
    }
}

/// Where a response id was found.
pub(crate) enum ResponseLookup {
    Found(ResponseContext),
    OtherStore,
    Missing,
}

type TableKey = (String, String);

struct SessionTables {
    buckets: BTreeMap<TableKey, Tables>,
    /// Aggregate per-handle owned bytes of all grouped continuation entries
    /// currently stored in `buckets`.
    grouped_handle_bytes: usize,
    /// Monotonic counter for session-wide LRU ordering across all buckets.
    next_seq: u64,
}

impl SessionTables {
    fn new() -> Self {
        Self { buckets: BTreeMap::new(), grouped_handle_bytes: 0, next_seq: 1 }
    }

    fn bump_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        seq
    }

    fn remove_slot(&mut self, key: &TableKey, idx: usize) {
        if let Some(bucket) = self.buckets.get_mut(key) {
            if let Some(slot) = bucket.continuations.remove(idx) {
                self.grouped_handle_bytes =
                    self.grouped_handle_bytes.saturating_sub(slot.grouped_handle_bytes);
                drop(slot);
            }
        }
    }

    fn evict_oldest_grouped(&mut self) -> bool {
        let mut oldest: Option<(TableKey, usize, u64)> = None;
        for (bucket_key, tables) in &self.buckets {
            for (idx, slot) in tables.continuations.iter().enumerate() {
                if slot.value.grouped.is_some()
                    && oldest.as_ref().is_none_or(|(_, _, seq)| slot.last_used_seq < *seq)
                {
                    oldest = Some((bucket_key.clone(), idx, slot.last_used_seq));
                }
            }
        }
        if let Some((bucket_key, idx, _)) = oldest {
            self.remove_slot(&bucket_key, idx);
            true
        } else {
            false
        }
    }
}

pub(crate) struct Session {
    default_store: Mutex<Option<String>>,
    tables: Mutex<SessionTables>,
    /// Aggregate bytes of ALL live `GroupedStateLease` allocations (whether still
    /// referenced by a bucket OR held only by an in-flight request after eviction).
    shared_grouped_bytes: Arc<AtomicUsize>,
}

impl Session {
    pub(crate) fn new(default_store: Option<String>) -> Self {
        Self {
            default_store: Mutex::new(default_store),
            tables: Mutex::new(SessionTables::new()),
            shared_grouped_bytes: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn tables(&self) -> MutexGuard<'_, SessionTables> {
        self.tables.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub(crate) fn default_store(&self) -> Option<String> {
        self.default_store.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
    }

    pub(crate) fn set_default_store(&self, store: &str) {
        *self.default_store.lock().unwrap_or_else(|poison| poison.into_inner()) =
            Some(store.to_string());
    }

    /// Store an ungrouped continuation (preserves existing per-bucket 256 LRU).
    pub(crate) fn put_continuation(
        &self,
        store: &str,
        scope_key: &str,
        handle: String,
        value: Continuation,
    ) {
        debug_assert!(value.grouped.is_none(), "use put_grouped_continuation for grouped state");
        let mut tables = self.tables();
        let seq = tables.bump_seq();
        let bucket_key = (store.to_string(), scope_key.to_string());
        if let Some(pos) = tables
            .buckets
            .get(&bucket_key)
            .and_then(|b| b.continuations.iter().position(|s| s.key == handle))
        {
            tables.remove_slot(&bucket_key, pos);
        }
        while tables
            .buckets
            .get(&bucket_key)
            .is_some_and(|b| b.continuations.len() >= HANDLES_PER_STORE)
        {
            tables.remove_slot(&bucket_key, 0);
        }
        tables.buckets.entry(bucket_key).or_insert_with(Tables::new).continuations.push_back(
            ContinuationSlot { key: handle, value, grouped_handle_bytes: 0, last_used_seq: seq },
        );
    }

    /// Admit a grouped continuation under the `1 MiB` per-entry and `16 MiB`
    /// session-wide cross-bucket byte caps, preserving the per-bucket `256`
    /// handle ceiling and lifetime-aware `Arc` drop accounting.
    ///
    /// Pass `existing_lease = Some(arc)` when chaining a subsequent page of an
    /// already-admitted grouped search so the shared `GroupedState` allocation
    /// is charged once across the chain; pass `new_state = Some(state)` for an
    /// initial grouped search.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn put_grouped_continuation(
        &self,
        store: &str,
        scope_key: &str,
        handle: String,
        epoch: u64,
        args: CanonicalSearch,
        offset: usize,
        validity_instant: i64,
        existing_lease: Option<Arc<GroupedStateLease>>,
        new_state: Option<GroupedState>,
    ) -> Result<Arc<GroupedStateLease>, GroupedBudgetError> {
        let handle_bytes = continuation_handle_bytes(&handle, &args);
        let (shared_bytes, is_new_lease) = match (&existing_lease, &new_state) {
            (Some(lease), None) => (lease.charged_bytes(), false),
            (None, Some(state)) => (state.owned_bytes(), true),
            _ => unreachable!("exactly one of existing_lease or new_state must be provided"),
        };

        // 1. Per-entry 1 MiB cap refuses cleanly BEFORE mutating or evicting anything.
        let Some(entry_total) = handle_bytes.checked_add(shared_bytes) else {
            return Err(GroupedBudgetError::EntryTooLarge);
        };
        if entry_total > MAX_GROUPED_ENTRY_BYTES {
            return Err(GroupedBudgetError::EntryTooLarge);
        }

        let added_shared = if is_new_lease { shared_bytes } else { 0 };
        let mut tables = self.tables();
        let bucket_key = (store.to_string(), scope_key.to_string());

        // 2. Replace existing handle with identical key in this bucket first.
        if let Some(pos) = tables
            .buckets
            .get(&bucket_key)
            .and_then(|b| b.continuations.iter().position(|s| s.key == handle))
        {
            tables.remove_slot(&bucket_key, pos);
        }

        // 3. Enforce per-(store, scope_key) 256-handle ceiling.
        while tables
            .buckets
            .get(&bucket_key)
            .is_some_and(|b| b.continuations.len() >= HANDLES_PER_STORE)
        {
            tables.remove_slot(&bucket_key, 0);
        }

        // 4. Evict globally least-recently-used grouped handles across ALL buckets
        //    until session-wide grouped bytes fit (eviction drops only the bucket's
        //    Arc; any in-flight Arc retains its charge in `shared_grouped_bytes`).
        loop {
            let current_shared = self.shared_grouped_bytes.load(Ordering::Acquire);
            let projected = tables
                .grouped_handle_bytes
                .checked_add(current_shared)
                .and_then(|v| v.checked_add(handle_bytes))
                .and_then(|v| v.checked_add(added_shared));
            if projected.is_some_and(|total| total <= MAX_GROUPED_SESSION_BYTES) {
                break;
            }
            if !tables.evict_oldest_grouped() {
                return Err(GroupedBudgetError::SessionFull);
            }
        }

        // 5. Commit lease and handle atomically under the session lock.
        let lease = match (existing_lease, new_state) {
            (Some(lease), None) => lease,
            (None, Some(state)) => {
                self.shared_grouped_bytes.fetch_add(shared_bytes, Ordering::AcqRel);
                Arc::new(GroupedStateLease {
                    state,
                    charged_bytes: shared_bytes,
                    ledger: Arc::clone(&self.shared_grouped_bytes),
                })
            }
            _ => unreachable!(),
        };
        let seq = tables.bump_seq();
        tables.grouped_handle_bytes = tables.grouped_handle_bytes.saturating_add(handle_bytes);
        tables.buckets.entry(bucket_key).or_insert_with(Tables::new).continuations.push_back(
            ContinuationSlot {
                key: handle,
                value: Continuation {
                    epoch,
                    args,
                    offset,
                    validity_instant,
                    grouped: Some(Arc::clone(&lease)),
                },
                grouped_handle_bytes: handle_bytes,
                last_used_seq: seq,
            },
        );
        Ok(lease)
    }

    pub(crate) fn continuation(
        &self,
        store: &str,
        scope_key: &str,
        handle: &str,
    ) -> Option<Continuation> {
        let mut tables = self.tables();
        let seq = tables.bump_seq();
        let bucket = tables.buckets.get_mut(&(store.to_string(), scope_key.to_string()))?;
        let index = bucket.continuations.iter().position(|slot| slot.key == handle)?;
        let mut slot = bucket.continuations.remove(index)?;
        slot.last_used_seq = seq;
        let value = slot.value.clone();
        bucket.continuations.push_back(slot);
        Some(value)
    }

    #[cfg(test)]
    pub(crate) fn grouped_bytes_live(&self) -> usize {
        let tables = self.tables();
        tables.grouped_handle_bytes + self.shared_grouped_bytes.load(Ordering::Acquire)
    }

    pub(crate) fn put_frozen_context(
        &self,
        store: &str,
        scope_key: &str,
        handle: String,
        entry: FrozenEntry,
    ) {
        self.tables()
            .buckets
            .entry((store.to_string(), scope_key.to_string()))
            .or_insert_with(Tables::new)
            .frozen_contexts
            .insert(handle, entry);
    }

    pub(crate) fn frozen_context(
        &self,
        store: &str,
        scope_key: &str,
        handle: &str,
    ) -> Option<FrozenEntry> {
        self.tables()
            .buckets
            .get_mut(&(store.to_string(), scope_key.to_string()))?
            .frozen_contexts
            .get(handle)
    }

    pub(crate) fn put_graph_cursor(
        &self,
        store: &str,
        scope_key: &str,
        handle: String,
        entry: GraphCursorEntry,
    ) {
        self.tables()
            .buckets
            .entry((store.to_string(), scope_key.to_string()))
            .or_insert_with(Tables::new)
            .graph_cursors
            .insert(handle, entry);
    }

    pub(crate) fn peek_graph_cursor(
        &self,
        store: &str,
        scope_key: &str,
        handle: &str,
    ) -> Option<GraphCursorEntry> {
        self.tables()
            .buckets
            .get(&(store.to_string(), scope_key.to_string()))?
            .graph_cursors
            .peek(handle)
    }

    pub(crate) fn graph_cursor(
        &self,
        store: &str,
        scope_key: &str,
        handle: &str,
    ) -> Option<GraphCursorEntry> {
        self.tables()
            .buckets
            .get_mut(&(store.to_string(), scope_key.to_string()))?
            .graph_cursors
            .get(handle)
    }

    pub(crate) fn put_response(
        &self,
        store: &str,
        scope_key: &str,
        handle: String,
        value: ResponseContext,
    ) {
        self.tables()
            .buckets
            .entry((store.to_string(), scope_key.to_string()))
            .or_insert_with(Tables::new)
            .responses
            .insert(handle, value);
    }

    pub(crate) fn response(&self, store: &str, scope_key: &str, handle: &str) -> ResponseLookup {
        let mut tables = self.tables();
        if let Some(found) = tables
            .buckets
            .get_mut(&(store.to_string(), scope_key.to_string()))
            .and_then(|tables| tables.responses.get(handle))
        {
            return ResponseLookup::Found(found);
        }
        // Only check other stores within the SAME scope_key so cross-scope
        // response handles never disclose existence (`AC32-MCP-SAFETY-04`).
        if tables
            .buckets
            .iter()
            .any(|((_, sk), tables)| sk == scope_key && tables.responses.contains(handle))
        {
            ResponseLookup::OtherStore
        } else {
            ResponseLookup::Missing
        }
    }

    /// Record the latest visibility snapshot for `(store, scope_key)` and
    /// classify drift relative to the previous observation in this session.
    pub(crate) fn observe_state(
        &self,
        store: &str,
        scope_key: &str,
        current: &VisibilityStateV1,
    ) -> DriftLabel {
        let mut tables = self.tables();
        let entry = tables
            .buckets
            .entry((store.to_string(), scope_key.to_string()))
            .or_insert_with(Tables::new);
        let drift = match &entry.last_state {
            None => DriftLabel::Unchanged,
            Some(prev) => classify_drift(prev, current),
        };
        entry.last_state = Some(current.clone());
        drift
    }
}

pub(crate) fn classify_drift(prev: &VisibilityStateV1, current: &VisibilityStateV1) -> DriftLabel {
    if prev.database_id == current.database_id
        && prev.generation == current.generation
        && prev.nonce == current.nonce
        && prev.canonical_write_boundary == current.canonical_write_boundary
        && prev.projection_cursor == current.projection_cursor
    {
        return DriftLabel::Unchanged;
    }
    if prev.database_id != current.database_id
        || prev.canonical_write_boundary != current.canonical_write_boundary
    {
        return DriftLabel::Canonical;
    }
    if prev.projection_cursor != current.projection_cursor {
        return DriftLabel::Index;
    }
    DriftLabel::Canonical
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::CanonicalCollapse;
    use fathomdb_sdk::{
        Engine, InitialState, OpenOptions, PreparedWrite, ProjectionRole, ProjectionSpec,
        PropertyEntityClass, SearchOptions, SourceId,
    };

    fn real_vis_and_grouping() -> (VisibilityStateV1, GroupingDiagnostics) {
        let dir = tempfile::TempDir::new().unwrap();
        let engine = Engine::open(dir.path().join("sess.sqlite"), OpenOptions::default()).unwrap();
        engine
            .configure_projections(
                &[ProjectionSpec {
                    name: "doc_id".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: [ProjectionRole::Filterable].into(),
                    fts: None,
                    vector: None,
                    source: None,
                }],
                &[],
            )
            .unwrap();
        engine
            .write(&[PreparedWrite::Node {
                kind: "note".into(),
                body: "session river test".into(),
                source_id: SourceId::new("s:1").unwrap(),
                logical_id: Some("n:1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            }])
            .unwrap();
        let vis = fathomdb_sdk::read::visibility_state(&engine).unwrap();
        let mut opts = SearchOptions::default();
        opts.collapse = Some(fathomdb_sdk::CollapseOptions::new("doc_id").unwrap());
        let res = engine.search("river", opts).unwrap();
        engine.close().unwrap();
        (vis, res.grouping.unwrap())
    }

    fn canonical_grouped(tag: &str) -> CanonicalSearch {
        CanonicalSearch {
            query: format!("river {tag}"),
            mode: "text",
            kind: None,
            source_type: None,
            status: None,
            created_after: None,
            attributes: Vec::new(),
            as_of: Some(0),
            include_superseded: false,
            include_inactive: false,
            limit: 10,
            explain: false,
            collapse: Some(CanonicalCollapse { collapse_by: "doc_id".into(), max_per_group: 1 }),
            query_vector: None,
            property_predicates: Vec::new(),
            include_properties: false,
        }
    }

    fn make_state(
        vis: &VisibilityStateV1,
        grouping: &GroupingDiagnostics,
        payload_bytes: usize,
    ) -> GroupedState {
        let refs = if payload_bytes == 0 { None } else { Some(vec!["x".repeat(payload_bytes)]) };
        GroupedState {
            visibility: vis.clone(),
            grouping: grouping.clone(),
            material: [7u8; 32],
            canonical_explain: false,
            query_vector_sha256: None,
            frozen_handle: Some("f1-0000000000000000".into()),
            frozen_token_digest: Some([3u8; 32]),
            original_evidence_refs: refs,
            evidence_authority_digest: Some([5u8; 32]),
            total_hits: 1,
        }
    }

    #[test]
    fn repeated_same_cursor_stays_unique_and_distinct_cursors_stay_ambiguous() {
        let unique = fold_response_refs([("same".into(), 7), ("same".into(), 7)]);
        assert_eq!(unique["same"], ResponseCursor::Unique(7));
        let mixed = fold_response_refs([
            ("same".into(), 7),
            ("other".into(), 9),
            ("same".into(), 8),
            ("same".into(), 7),
        ]);
        assert_eq!(mixed.len(), 2);
        assert_eq!(mixed["same"], ResponseCursor::Ambiguous);
        assert_eq!(mixed["same"].cursor(), None);
        assert_eq!(mixed["other"].cursor(), Some(9));
    }

    #[test]
    fn grouped_session_enforces_1mib_entry_cap_16mib_cross_bucket_lru_and_arc_lifetime() {
        let (vis, grouping) = real_vis_and_grouping();
        let session = Session::new(None);

        // 1. Oversized single entry (> 1 MiB) refuses cleanly without disturbing existing entries.
        let lease_keep = session
            .put_grouped_continuation(
                "store_a",
                "scope_1",
                "c1-keep".into(),
                1,
                canonical_grouped("keep"),
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, 64 * 1024)),
            )
            .unwrap();
        let before = session.grouped_bytes_live();
        let err = session
            .put_grouped_continuation(
                "store_a",
                "scope_1",
                "c1-too-big".into(),
                1,
                canonical_grouped("big"),
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, MAX_GROUPED_ENTRY_BYTES)),
            )
            .unwrap_err();
        assert_eq!(err, GroupedBudgetError::EntryTooLarge);
        assert_eq!(session.grouped_bytes_live(), before);
        assert!(session.continuation("store_a", "scope_1", "c1-keep").is_some());

        // 2. Chaining a second page on the SAME lease charges shared_bytes only ONCE.
        let lease_chain = session
            .put_grouped_continuation(
                "store_a",
                "scope_1",
                "c1-keep-page2".into(),
                1,
                canonical_grouped("keep"),
                2,
                0,
                Some(Arc::clone(&lease_keep)),
                None,
            )
            .unwrap();
        assert!(Arc::ptr_eq(&lease_keep, &lease_chain));
        let delta_chain = session.grouped_bytes_live() - before;
        assert!(
            delta_chain < 4096,
            "chained handle should charge only handle metadata, got {delta_chain}"
        );
        drop(lease_keep);
        drop(lease_chain);

        // 3. Cross-bucket 16 MiB LRU eviction across multiple (store, scope) buckets.
        // Insert 19 entries of ~950 KiB each (~18.05 MiB total) across two buckets => oldest
        // entries across both buckets must be evicted so aggregate bytes stay <= 16 MiB!
        let session2 = Session::new(None);
        for i in 0..19_usize {
            let (st, sc) = if i % 2 == 0 { ("s1", "a") } else { ("s2", "b") };
            session2
                .put_grouped_continuation(
                    st,
                    sc,
                    format!("c1-{i:04}"),
                    1,
                    canonical_grouped(&format!("{i}")),
                    1,
                    0,
                    None,
                    Some(make_state(&vis, &grouping, 950 * 1024)),
                )
                .expect("eviction should make room across buckets");
            assert!(
                session2.grouped_bytes_live() <= MAX_GROUPED_SESSION_BYTES,
                "live bytes must never exceed 16 MiB"
            );
        }
        // Oldest entries (0 in s1/a and 1 in s2/b) must have been evicted; newest (18) stays!
        assert!(session2.continuation("s1", "a", "c1-0000").is_none());
        assert!(session2.continuation("s2", "b", "c1-0001").is_none());
        assert!(session2.continuation("s1", "a", "c1-0018").is_some());

        // 4. Lifetime-aware Arc drop accounting: holding in-flight Arcs across eviction prevents
        //    bytes from being freed until the Arcs actually drop!
        let session3 = Session::new(None);
        let mut held_arcs = Vec::new();
        for i in 0..16_usize {
            let lease = session3
                .put_grouped_continuation(
                    "s1",
                    "a",
                    format!("c1-held-{i:02}"),
                    1,
                    canonical_grouped(&format!("held-{i}")),
                    1,
                    0,
                    None,
                    Some(make_state(&vis, &grouping, 980 * 1024)),
                )
                .unwrap();
            held_arcs.push(lease);
        }
        // All ~15.7 MiB are pinned by in-flight `held_arcs`! Trying to admit another 980 KiB
        // evicts handles from tables, CANNOT free the pinned Arc bytes, and MUST refuse SessionFull!
        let full_err = session3
            .put_grouped_continuation(
                "s2",
                "b",
                "c1-over".into(),
                1,
                canonical_grouped("over"),
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, 980 * 1024)),
            )
            .unwrap_err();
        assert_eq!(full_err, GroupedBudgetError::SessionFull);
        assert!(session3.grouped_bytes_live() > 15 * 1024 * 1024);

        // Once in-flight Arcs drop, the bytes are atomically released to 0 and admission succeeds!
        drop(held_arcs);
        assert_eq!(session3.grouped_bytes_live(), 0);
        session3
            .put_grouped_continuation(
                "s2",
                "b",
                "c1-after-drop".into(),
                1,
                canonical_grouped("after"),
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, 980 * 1024)),
            )
            .expect("admission succeeds after in-flight Arcs drop");

        // 5. Existing 256-handle per-(store, scope) bucket ceiling is preserved.
        let session4 = Session::new(None);
        for i in 0..260_usize {
            session4
                .put_grouped_continuation(
                    "s1",
                    "a",
                    format!("c1-b-{i:04}"),
                    1,
                    canonical_grouped(&format!("b-{i}")),
                    1,
                    0,
                    None,
                    Some(make_state(&vis, &grouping, 0)),
                )
                .unwrap();
        }
        assert!(session4.continuation("s1", "a", "c1-b-0000").is_none());
        assert!(session4.continuation("s1", "a", "c1-b-0003").is_none());
        assert!(session4.continuation("s1", "a", "c1-b-0004").is_some());
        assert!(session4.continuation("s1", "a", "c1-b-0259").is_some());
    }

    #[test]
    fn grouped_state_binds_query_vector_sha256_and_charges_canonical_vector_bytes() {
        use crate::shape::{
            CanonicalQueryVector, DEFAULT_EMBEDDER_DIMENSION, DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
        };

        let (vis, grouping) = real_vis_and_grouping();
        let mut values = vec![0.0_f64; DEFAULT_EMBEDDER_DIMENSION as usize];
        values[0] = 1.0;
        let qv = CanonicalQueryVector::validate(
            None,
            DEFAULT_EMBEDDER_NAME,
            DEFAULT_EMBEDDER_REVISION,
            DEFAULT_EMBEDDER_DIMENSION,
            None,
            &values,
        )
        .unwrap();
        let expected_digest = qv.vector_digest;

        let plain_session = Session::new(None);
        plain_session
            .put_grouped_continuation(
                "s1",
                "a",
                "c1-plain".into(),
                1,
                canonical_grouped("qv"),
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, 0)),
            )
            .unwrap();
        let plain_bytes = plain_session.grouped_bytes_live();

        let mut args_with_qv = canonical_grouped("qv");
        args_with_qv.query_vector = Some(qv);
        let mut state_with_qv = make_state(&vis, &grouping, 0);
        state_with_qv.query_vector_sha256 = Some(expected_digest);

        let qv_session = Session::new(None);
        qv_session
            .put_grouped_continuation(
                "s1",
                "a",
                "c1-plain".into(),
                1,
                args_with_qv,
                1,
                0,
                None,
                Some(state_with_qv),
            )
            .unwrap();
        let qv_bytes = qv_session.grouped_bytes_live();
        assert!(
            qv_bytes >= plain_bytes + (DEFAULT_EMBEDDER_DIMENSION as usize) * 4,
            "session ledger must charge CanonicalQueryVector buffer: plain={plain_bytes}, qv={qv_bytes}"
        );

        let stored = qv_session.continuation("s1", "a", "c1-plain").unwrap();
        let lease = stored.grouped.unwrap();
        assert_eq!(lease.state.query_vector_sha256, Some(expected_digest));
        assert_eq!(
            stored.args.query_vector.as_ref().map(|v| v.vector_digest),
            lease.state.query_vector_sha256
        );
    }

    #[test]
    fn graph_cursor_lru_evicts_oldest_beyond_handles_per_store_and_isolates_scopes() {
        let session = Session::new(None);
        for i in 0..HANDLES_PER_STORE {
            session.put_graph_cursor(
                "s1",
                "alpha",
                format!("g1-{i:016x}"),
                GraphCursorEntry {
                    raw_cursor: format!("fdbgc1.raw-{i}"),
                    validity_instant: 1_000 + i as i64,
                    frozen_handle: None,
                    edge_predicates_sha256: [i as u8; 32],
                    target_predicates_sha256: [(i as u8).wrapping_add(1); 32],
                },
            );
        }
        // Peek entry 1 without promoting its recency, then touch entry 0 to refresh its LRU
        // recency before inserting entry HANDLES_PER_STORE; entry 1 (still LRU despite peek)
        // must be evicted while entry 0 stays resident.
        let peeked = session
            .peek_graph_cursor("s1", "alpha", &format!("g1-{:016x}", 1))
            .expect("entry 1 must exist before overflow");
        assert_eq!(peeked.raw_cursor, "fdbgc1.raw-1");
        let refreshed = session
            .graph_cursor("s1", "alpha", &format!("g1-{:016x}", 0))
            .expect("entry 0 must exist before overflow");
        assert_eq!(refreshed.raw_cursor, "fdbgc1.raw-0");
        assert_eq!(refreshed.edge_predicates_sha256, [0u8; 32]);
        assert_eq!(refreshed.target_predicates_sha256, [1u8; 32]);

        session.put_graph_cursor(
            "s1",
            "alpha",
            format!("g1-{HANDLES_PER_STORE:016x}"),
            GraphCursorEntry {
                raw_cursor: format!("fdbgc1.raw-{HANDLES_PER_STORE}"),
                validity_instant: 1_000 + HANDLES_PER_STORE as i64,
                frozen_handle: None,
                edge_predicates_sha256: [0xaa; 32],
                target_predicates_sha256: [0xbb; 32],
            },
        );
        assert!(
            session.graph_cursor("s1", "alpha", &format!("g1-{:016x}", 0)).is_some(),
            "refreshed entry 0 must stay resident after LRU overflow"
        );
        assert!(
            session.graph_cursor("s1", "alpha", &format!("g1-{:016x}", 1)).is_none(),
            "unreferenced entry 1 must be evicted past HANDLES_PER_STORE={HANDLES_PER_STORE}"
        );
        let newest = session
            .graph_cursor("s1", "alpha", &format!("g1-{:016x}", HANDLES_PER_STORE))
            .expect("newest graph cursor must be retained");
        assert_eq!(newest.raw_cursor, format!("fdbgc1.raw-{HANDLES_PER_STORE}"));
        assert_eq!(newest.edge_predicates_sha256, [0xaa; 32]);
        assert_eq!(newest.target_predicates_sha256, [0xbb; 32]);
        assert!(
            session.graph_cursor("s1", "beta", &format!("g1-{:016x}", HANDLES_PER_STORE)).is_none(),
            "graph cursor lookup must be isolated per (store, scope_key)"
        );
    }

    #[test]
    fn grouped_continuation_refuses_entry_above_1mib_from_nested_predicates_without_evicting() {
        use crate::predicates::{validate_property_predicate_list, PropertyPredicateArg};

        let (vis, grouping) = real_vis_and_grouping();
        let session = Session::new(None);
        // Seed one valid entry that must NOT be evicted when an oversized predicate entry fails.
        session
            .put_grouped_continuation(
                "s1",
                "alpha",
                "c1-keep".into(),
                1,
                canonical_grouped("keep"),
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, 1024)),
            )
            .expect("seed entry fits");
        let before_bytes = session.grouped_bytes_live();

        // Build nested predicates whose owned heap bytes exceed 1 MiB (`MAX_GROUPED_ENTRY_BYTES`).
        let mut oversized = canonical_grouped("oversized");
        let big_str = "p".repeat(600_000);
        let raw: Vec<PropertyPredicateArg> = serde_json::from_value(serde_json::json!([
            {
                "op": "or",
                "predicates": [
                    {"key": "a", "op": "eq", "value": big_str},
                    {"key": "b", "op": "eq", "value": "q".repeat(600_000)}
                ]
            }
        ]))
        .unwrap();
        oversized.property_predicates = validate_property_predicate_list(&raw).unwrap();

        let err = session
            .put_grouped_continuation(
                "s1",
                "alpha",
                "c1-too-big".into(),
                1,
                oversized,
                1,
                0,
                None,
                Some(make_state(&vis, &grouping, 0)),
            )
            .unwrap_err();
        assert_eq!(err, GroupedBudgetError::EntryTooLarge);
        assert_eq!(
            session.grouped_bytes_live(),
            before_bytes,
            "oversized refusal must not alter live grouped byte accounting"
        );
        assert!(
            session.continuation("s1", "alpha", "c1-keep").is_some(),
            "existing resident continuation must not be evicted on per-entry cap refusal"
        );
    }
}
