//! Governed `read.catalog()` store introspection (`ADR-0.8.39 #112`).
//!
//! Executes on a single `DEFERRED` reader transaction through `ReaderWorkerPool`
//! with zero writer locks, zero writes, `Engine::open_readonly` compatibility,
//! `D01` `ScopePolicy` nondisclosure, and Inspector `CatalogBudget` bounds.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::errors::EngineError;
use crate::projection_generation::derive_dense_readiness;
use crate::projection_registry::{DenseReadiness, ProjectionRole};
use crate::projection_runtime::{
    ProjectionRuntimeUnavailabilityReason, ProjectionStatusDenseReadiness,
};
use crate::properties::PropertyEntityClass;
use crate::reader_transaction::begin_attributed_reader_tx;
use crate::scope::ScopePredicate;
use crate::temporal::{edge_validity_sql_for_view, ReadView};
use crate::wal_attribution::WalAttributionCollector;

/// Per-section item cap for catalog declarations and grouped counts.
pub const CATALOG_SECTION_ITEM_CAP: u32 = 200;
/// Cumulative row-examination cap across canonical and operational tables.
pub const CATALOG_ROW_SCAN_CAP: u64 = 100_000;
/// Maximum serialized response byte budget (`2 MiB`, matching Inspector).
pub const CATALOG_RESPONSE_BYTE_CAP: u64 = 2_097_152;
/// Maximum UTF-8 byte length of previewed names/kinds in catalog responses.
pub const CATALOG_NAME_PREVIEW_BYTES: u32 = 4_096;
/// Wall-clock work deadline per `read.catalog()` call (`25 s`, matching Inspector).
pub const CATALOG_WORK_DEADLINE_MS: u64 = 25_000;
/// Reserved envelope byte allowance matching Inspector's `CatalogBudget::default()`.
const CATALOG_RESERVED_ENVELOPE_BYTES: u64 = 65_536;

#[cfg(any(test, feature = "test-hooks"))]
static TEST_WORK_DEADLINE_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(u64::MAX);
#[cfg(any(test, feature = "test-hooks"))]
static TEST_ROW_SCAN_CAP: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(u64::MAX);
#[cfg(any(test, feature = "test-hooks"))]
static TEST_RESPONSE_BYTE_CAP: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(u64::MAX);

/// RAII guard restoring test-only `read.catalog()` budget overrides on drop.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub struct CatalogTestOverrideGuard {
    target: &'static std::sync::atomic::AtomicU64,
    prev: u64,
}

#[cfg(any(test, feature = "test-hooks"))]
impl Drop for CatalogTestOverrideGuard {
    fn drop(&mut self) {
        self.target.store(self.prev, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Test-only deterministic deadline override for `read.catalog()`.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn set_catalog_work_deadline_ms_for_test(ms: Option<u64>) -> CatalogTestOverrideGuard {
    let val = ms.unwrap_or(u64::MAX);
    let prev = TEST_WORK_DEADLINE_MS.swap(val, std::sync::atomic::Ordering::SeqCst);
    CatalogTestOverrideGuard { target: &TEST_WORK_DEADLINE_MS, prev }
}

/// Test-only row-scan cap override for `read.catalog()`.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn set_catalog_row_scan_cap_for_test(cap: Option<u64>) -> CatalogTestOverrideGuard {
    let val = cap.unwrap_or(u64::MAX);
    let prev = TEST_ROW_SCAN_CAP.swap(val, std::sync::atomic::Ordering::SeqCst);
    CatalogTestOverrideGuard { target: &TEST_ROW_SCAN_CAP, prev }
}

/// Test-only response byte cap override for `read.catalog()`.
#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn set_catalog_response_byte_cap_for_test(cap: Option<u64>) -> CatalogTestOverrideGuard {
    let val = cap.unwrap_or(u64::MAX);
    let prev = TEST_RESPONSE_BYTE_CAP.swap(val, std::sync::atomic::Ordering::SeqCst);
    CatalogTestOverrideGuard { target: &TEST_RESPONSE_BYTE_CAP, prev }
}

fn effective_work_deadline_ms() -> u64 {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let v = TEST_WORK_DEADLINE_MS.load(std::sync::atomic::Ordering::SeqCst);
        if v != u64::MAX {
            return v;
        }
    }
    CATALOG_WORK_DEADLINE_MS
}

fn effective_row_scan_cap() -> u64 {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let v = TEST_ROW_SCAN_CAP.load(std::sync::atomic::Ordering::SeqCst);
        if v != u64::MAX {
            return v;
        }
    }
    CATALOG_ROW_SCAN_CAP
}

fn effective_response_byte_cap() -> u64 {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let v = TEST_RESPONSE_BYTE_CAP.load(std::sync::atomic::Ordering::SeqCst);
        if v != u64::MAX {
            return v;
        }
    }
    CATALOG_RESPONSE_BYTE_CAP
}

/// Hard execution bounds and observed budget usage for a [`CatalogV1`] snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogBoundsV1 {
    /// Per-section item cap (`200`).
    pub section_item_cap: u32,
    /// Cumulative row-scan cap across canonical and operational tables (`100_000`).
    pub row_scan_cap: u64,
    /// Maximum serialized metadata byte cap (`2_097_152`).
    pub response_byte_cap: u64,
    /// Maximum UTF-8 byte preview length for names and kinds (`4_096`).
    pub name_preview_bytes: u32,
    /// Wall-clock deadline in milliseconds (`25_000`).
    pub work_deadline_ms: u64,
    /// Total rows examined across bounded declaration and table scans.
    pub examined: u64,
    /// Cumulative accounted serialized metadata bytes including reserved envelope.
    pub metadata_bytes: u64,
    /// Reserved envelope byte baseline (`65_536`).
    pub reserved_envelope_bytes: u64,
}

/// Bounded per-kind count entry for active canonical nodes or edges.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[non_exhaustive]
pub struct CatalogKindCountV1 {
    /// Kind name (UTF-8 preview truncated at `name_preview_bytes` when oversized).
    pub kind: String,
    /// `true` when `kind` was not truncated.
    pub name_complete: bool,
    /// Number of eligible rows observed for this kind within bounds.
    pub count: u64,
    /// `true` when this count is guaranteed exact for the caller's scope and snapshot.
    pub exact: bool,
}

/// Declared property key entry from `_fathomdb_projection_registry`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogPropertyKeyV1 {
    /// Entity class (`Node` or `Edge`).
    pub entity_class: PropertyEntityClass,
    /// Property key name (UTF-8 preview truncated at `name_preview_bytes` when oversized).
    pub key: String,
    /// `true` when `key` was not truncated.
    pub name_complete: bool,
    /// `true` when declared with [`ProjectionRole::Filterable`].
    pub declared_filterable: bool,
    /// `true` when declared with [`ProjectionRole::Searchable`].
    pub declared_searchable: bool,
}

/// Registered operational collection entry from `operational_collections`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogCollectionEntryV1 {
    /// Collection name (UTF-8 preview truncated at `name_preview_bytes` when oversized).
    pub name: String,
    /// `true` when `name` was not truncated.
    pub name_complete: bool,
    /// Storage mode (`"append_only_log"` or `"latest_state"`).
    pub mode: String,
    /// `true` for engine-owned collections (`projection_failures`, erasure/excise audit collections).
    pub engine_owned: bool,
    /// `false` for sensitive erasure/excise audit collections whose payloads and counts are withheld.
    pub payload_available: bool,
    /// Caller-scoped entry count (`None` when `payload_available == false`).
    pub scoped_entry_count: Option<u64>,
    /// `true` when `scoped_entry_count` is exact (or intentionally withheld for sensitive collections).
    pub count_exact: bool,
}

/// Declared projection entry with store-level dense readiness.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogProjectionEntryV1 {
    /// Entity class (`Node` or `Edge`).
    pub entity_class: PropertyEntityClass,
    /// Projection name (UTF-8 preview truncated at `name_preview_bytes` when oversized).
    pub name: String,
    /// `true` when `name` was not truncated.
    pub name_complete: bool,
    /// Declared roles in deterministic order.
    pub roles: Vec<ProjectionRole>,
    /// `true` when FTS is configured on this projection.
    pub fts: bool,
    /// `true` when dense vector projection is declared.
    pub vector: bool,
    /// Store-level dense readiness matching `read.projection_status()`.
    pub dense_readiness: ProjectionStatusDenseReadiness,
}

/// Content-free embedder runtime and `'default'` profile metadata summary.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogEmbedderSummaryV1 {
    /// `true` when the session has a usable dense runtime embedder.
    pub runtime_available: bool,
    /// Reason when `runtime_available` is `false`.
    pub runtime_unavailability_reason: ProjectionRuntimeUnavailabilityReason,
    /// `true` when a `'default'` row exists in `_fathomdb_embedder_profiles`.
    pub profile_configured: bool,
    /// Embedder name from `_fathomdb_embedder_profiles`, if configured.
    pub profile_name: Option<String>,
    /// Embedder revision from `_fathomdb_embedder_profiles`, if configured.
    pub profile_revision: Option<String>,
    /// Vector dimension from `_fathomdb_embedder_profiles`, if configured.
    pub dimension: Option<u32>,
    /// Quantization mode (`"bin1_f32"` or `"bin1_sq8_f32"`), if configured.
    pub quant_mode: Option<String>,
}

/// Caller-scoped row counts across the four canonical and operational tables.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogNamespaceCountsV1 {
    /// Eligible active canonical nodes observed within the scan budget.
    pub nodes: u64,
    /// Eligible active canonical edges observed within the scan budget.
    pub edges: u64,
    /// Scoped non-sensitive `operational_state` rows observed within the scan budget.
    pub operational_state_entries: u64,
    /// Scoped non-sensitive `operational_mutations` rows observed within the scan budget.
    pub operational_mutation_entries: u64,
    /// `true` when `nodes` reflects the complete snapshot without cap or deadline cutoff.
    pub nodes_exact: bool,
    /// `true` when `edges` reflects the complete snapshot without cap or deadline cutoff.
    pub edges_exact: bool,
    /// `true` when `operational_state_entries` reflects the complete snapshot.
    pub operational_state_exact: bool,
    /// `true` when `operational_mutation_entries` reflects the complete snapshot.
    pub operational_mutations_exact: bool,
}

/// Bounded, snapshot-consistent, scope-isolated store catalog (`read.catalog()`).
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogV1 {
    /// Catalog DTO schema version (always `1`).
    pub schema_version: u32,
    /// SQLite `PRAGMA user_version` (`41`).
    pub db_schema_version: u32,
    /// `true` iff every section and count is complete and `!time_capped`.
    pub exact: bool,
    /// `true` when the wall-clock work deadline interrupted scanning.
    pub time_capped: bool,
    /// `true` when `operational_collections` is complete and untruncated.
    pub collections_complete: bool,
    /// `true` when `projections` is complete and untruncated.
    pub projections_complete: bool,
    /// `true` when `kinds` is complete, exact, and untruncated.
    pub kinds_complete: bool,
    /// `true` when `edge_kinds` is complete, exact, and untruncated.
    pub edge_kinds_complete: bool,
    /// `true` when `property_keys` is complete and untruncated.
    pub property_keys_complete: bool,
    /// `true` when per-collection operational counts are complete.
    pub operational_groups_complete: bool,
    /// Hard bounds and observed usage for this snapshot.
    pub bounds: CatalogBoundsV1,
    /// Active caller-scoped canonical node kinds sorted by `kind` byte order.
    pub kinds: Vec<CatalogKindCountV1>,
    /// Active caller-scoped canonical edge kinds sorted by `kind` byte order.
    pub edge_kinds: Vec<CatalogKindCountV1>,
    /// Store-level declared property keys ordered by `(entity_class, key)`.
    pub property_keys: Vec<CatalogPropertyKeyV1>,
    /// Store-level registered operational collections ordered by `name`.
    pub operational_collections: Vec<CatalogCollectionEntryV1>,
    /// Store-level declared projections ordered by `(entity_class, name)`.
    pub projections: Vec<CatalogProjectionEntryV1>,
    /// Runtime embedder availability and `'default'` profile metadata.
    pub embedder: CatalogEmbedderSummaryV1,
    /// Caller-scoped row counts across canonical and non-sensitive operational tables.
    pub namespace_counts: CatalogNamespaceCountsV1,
}

pub(crate) fn is_engine_owned_collection(name: &str) -> bool {
    matches!(
        name,
        "projection_failures"
            | "erasure_pending_redaction"
            | "excise_source_audit"
            | "excise_record_audit"
    )
}

fn is_excluded_sensitive_collection(name: &str) -> bool {
    matches!(name, "erasure_pending_redaction" | "excise_source_audit" | "excise_record_audit")
}

fn preview_utf8(raw: &str, octet_len: usize, max_bytes: usize) -> (String, bool) {
    if raw.len() <= max_bytes {
        return (raw.to_string(), octet_len == raw.len());
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    (raw[..end].to_string(), false)
}

struct ByteBudget {
    used: u64,
    cap: u64,
}

impl ByteBudget {
    fn new(cap: u64) -> Self {
        let reserved = CATALOG_RESERVED_ENVELOPE_BYTES.min(cap);
        Self { used: reserved, cap }
    }

    fn try_charge(&mut self, value: &impl Serialize) -> Result<bool, EngineError> {
        let bytes = serde_json::to_vec(value).map_err(|_| EngineError::Storage)?.len() as u64 + 2;
        if self.used.saturating_add(bytes) > self.cap {
            return Ok(false);
        }
        self.used += bytes;
        Ok(true)
    }
}

fn parse_projection_roles(raw: &str) -> Vec<ProjectionRole> {
    let mut set = BTreeSet::new();
    for token in raw.split(',') {
        if let Some(role) = ProjectionRole::from_str_opt(token.trim()) {
            set.insert(role);
        }
    }
    set.into_iter().collect()
}

/// Execute `read.catalog()` inside one `DEFERRED` reader transaction.
pub(crate) fn read_catalog_in_tx(
    reader: &mut Connection,
    scope: &ScopePredicate,
    runtime_embedder_available: bool,
    attribution: &Arc<WalAttributionCollector>,
    worker_idx: usize,
) -> Result<CatalogV1, EngineError> {
    let deadline_ms = effective_work_deadline_ms();
    let row_scan_cap = effective_row_scan_cap();
    let response_byte_cap = effective_response_byte_cap();
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    let mut time_capped = false;
    let mut examined: u64 = 0;
    let mut budget = ByteBudget::new(response_byte_cap);
    let max_items = CATALOG_SECTION_ITEM_CAP as usize;
    let preview_cap = CATALOG_NAME_PREVIEW_BYTES as usize;

    let mut collections_complete = true;
    let mut projections_complete = true;
    let mut kinds_complete = true;
    let mut edge_kinds_complete = true;
    let mut property_keys_complete = true;
    let mut operational_groups_complete = true;

    let tx = begin_attributed_reader_tx(reader, attribution, worker_idx)
        .map_err(|_| EngineError::Storage)?;

    let db_schema_version_i64: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|_| EngineError::Storage)?;
    let db_schema_version =
        u32::try_from(db_schema_version_i64).map_err(|_| EngineError::Storage)?;

    // 1. Embedder summary (store-level metadata; never reads blobs/paths/secrets).
    let runtime_unavailability_reason = if runtime_embedder_available {
        ProjectionRuntimeUnavailabilityReason::None
    } else {
        ProjectionRuntimeUnavailabilityReason::NoRuntime
    };
    let profile_row: Option<(String, String, i64, String)> = tx
        .query_row(
            "SELECT name, revision, dimension, quant_mode \
             FROM _fathomdb_embedder_profiles WHERE profile = 'default' LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|_| EngineError::Storage)?;
    let embedder = match profile_row {
        Some((name, revision, dimension, quant_mode)) => CatalogEmbedderSummaryV1 {
            runtime_available: runtime_embedder_available,
            runtime_unavailability_reason,
            profile_configured: true,
            profile_name: Some(name),
            profile_revision: Some(revision),
            dimension: u32::try_from(dimension).ok(),
            quant_mode: Some(quant_mode),
        },
        None => CatalogEmbedderSummaryV1 {
            runtime_available: runtime_embedder_available,
            runtime_unavailability_reason,
            profile_configured: false,
            profile_name: None,
            profile_revision: None,
            dimension: None,
            quant_mode: None,
        },
    };

    // 2. Registered operational collections (store-level metadata).
    let mut operational_collections: Vec<CatalogCollectionEntryV1> = Vec::new();
    if Instant::now() >= deadline {
        time_capped = true;
        collections_complete = false;
    } else {
        let mut stmt = tx
            .prepare(
                "SELECT substr(name, 1, 4096), octet_length(name), kind \
                 FROM operational_collections ORDER BY name LIMIT 201",
            )
            .map_err(|_| EngineError::Storage)?;
        let mut rows = stmt.query([]).map_err(|_| EngineError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            if Instant::now() >= deadline {
                time_capped = true;
                collections_complete = false;
                break;
            }
            if operational_collections.len() >= max_items {
                collections_complete = false;
                break;
            }
            let raw_name: String = row.get(0).map_err(|_| EngineError::Storage)?;
            let octet_len =
                usize::try_from(row.get::<_, i64>(1).map_err(|_| EngineError::Storage)?)
                    .unwrap_or(usize::MAX);
            let mode: String = row.get(2).map_err(|_| EngineError::Storage)?;
            let (name, name_complete) = preview_utf8(&raw_name, octet_len, preview_cap);
            if !name_complete {
                collections_complete = false;
            }
            let engine_owned = name_complete && is_engine_owned_collection(&name);
            let sensitive = name_complete && is_excluded_sensitive_collection(&name);
            let payload_available = !sensitive;
            let probe = serde_json::json!({
                "name": &name,
                "name_complete": name_complete,
                "mode": &mode,
                "engine_owned": engine_owned,
                "payload_available": payload_available,
                "scoped_entry_count": Option::<u64>::None,
                "count_exact": sensitive,
            });
            if !budget.try_charge(&probe)? {
                collections_complete = false;
                break;
            }
            operational_collections.push(CatalogCollectionEntryV1 {
                name,
                name_complete,
                mode,
                engine_owned,
                payload_available,
                scoped_entry_count: None,
                count_exact: sensitive,
            });
        }
    }

    // 3. Declared projections and property keys from `_fathomdb_projection_registry`.
    let mut projections: Vec<CatalogProjectionEntryV1> = Vec::new();
    let mut property_keys: Vec<CatalogPropertyKeyV1> = Vec::new();
    if !time_capped {
        let mut raw_entries: Vec<(
            PropertyEntityClass,
            String,
            bool,
            Vec<ProjectionRole>,
            bool,
            bool,
        )> = Vec::new();
        let mut stmt = tx
            .prepare(
                "SELECT entity_class, substr(name, 1, 4096), octet_length(name), \
                        roles, fts_tokenizer, vector_declared \
                 FROM _fathomdb_projection_registry \
                 ORDER BY entity_class, name LIMIT 201",
            )
            .map_err(|_| EngineError::Storage)?;
        let mut rows = stmt.query([]).map_err(|_| EngineError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            if Instant::now() >= deadline {
                time_capped = true;
                projections_complete = false;
                property_keys_complete = false;
                break;
            }
            if raw_entries.len() >= max_items {
                projections_complete = false;
                property_keys_complete = false;
                break;
            }
            let class_str: String = row.get(0).map_err(|_| EngineError::Storage)?;
            let entity_class =
                PropertyEntityClass::parse(&class_str).ok_or(EngineError::Storage)?;
            let raw_name: String = row.get(1).map_err(|_| EngineError::Storage)?;
            let octet_len =
                usize::try_from(row.get::<_, i64>(2).map_err(|_| EngineError::Storage)?)
                    .unwrap_or(usize::MAX);
            let roles_csv: String = row.get(3).map_err(|_| EngineError::Storage)?;
            let fts_tok: Option<String> = row.get(4).map_err(|_| EngineError::Storage)?;
            let vector_declared: i64 = row.get(5).map_err(|_| EngineError::Storage)?;
            let (name, name_complete) = preview_utf8(&raw_name, octet_len, preview_cap);
            if !name_complete {
                projections_complete = false;
                property_keys_complete = false;
            }
            let roles = parse_projection_roles(&roles_csv);
            let fts = fts_tok.is_some();
            let vector = vector_declared != 0;
            raw_entries.push((entity_class, name, name_complete, roles, fts, vector));
        }

        let any_wants_vector = raw_entries.iter().any(|(_, _, _, roles, _, vector)| {
            *vector && roles.contains(&ProjectionRole::Searchable)
        });
        let effective_dense_readiness = if any_wants_vector {
            match derive_dense_readiness(&tx, runtime_embedder_available)? {
                DenseReadiness::Unavailable => ProjectionStatusDenseReadiness::Unavailable,
                DenseReadiness::Embedding => ProjectionStatusDenseReadiness::Embedding,
                DenseReadiness::Ready => ProjectionStatusDenseReadiness::Ready,
            }
        } else {
            ProjectionStatusDenseReadiness::NotDeclared
        };

        let mut proj_budget_full = false;
        let mut key_budget_full = false;
        for (entity_class, name, name_complete, roles, fts, vector) in raw_entries {
            let wants_vector = vector && roles.contains(&ProjectionRole::Searchable);
            let dense_readiness = if wants_vector {
                effective_dense_readiness
            } else {
                ProjectionStatusDenseReadiness::NotDeclared
            };
            let declared_filterable = roles.contains(&ProjectionRole::Filterable);
            let declared_searchable = roles.contains(&ProjectionRole::Searchable);

            if !proj_budget_full {
                let role_names: Vec<&str> = roles.iter().map(|r| r.as_str()).collect();
                let proj_probe = serde_json::json!({
                    "entity_class": entity_class.as_str(),
                    "name": &name,
                    "name_complete": name_complete,
                    "roles": role_names,
                    "fts": fts,
                    "vector": vector,
                    "dense_readiness": dense_readiness.as_str(),
                });
                if budget.try_charge(&proj_probe)? {
                    projections.push(CatalogProjectionEntryV1 {
                        entity_class,
                        name: name.clone(),
                        name_complete,
                        roles,
                        fts,
                        vector,
                        dense_readiness,
                    });
                } else {
                    proj_budget_full = true;
                    projections_complete = false;
                }
            }

            if !key_budget_full {
                let key_probe = serde_json::json!({
                    "entity_class": entity_class.as_str(),
                    "key": &name,
                    "name_complete": name_complete,
                    "declared_filterable": declared_filterable,
                    "declared_searchable": declared_searchable,
                });
                if budget.try_charge(&key_probe)? {
                    property_keys.push(CatalogPropertyKeyV1 {
                        entity_class,
                        key: name,
                        name_complete,
                        declared_filterable,
                        declared_searchable,
                    });
                } else {
                    key_budget_full = true;
                    property_keys_complete = false;
                }
            }
        }
    } else {
        projections_complete = false;
        property_keys_complete = false;
    }

    // 4. Bounded row-by-row scan of canonical_nodes under ReadView::default() + ScopePolicy.
    let view = ReadView::default();
    let frozen_view = view.freeze();
    let now_epoch = frozen_view.edge_now();

    let mut nodes_count: u64 = 0;
    let mut nodes_exact = !time_capped;
    let mut node_kinds_map: BTreeMap<String, (bool, u64)> = BTreeMap::new();
    let mut kinds_budget_full = false;
    if !time_capped {
        let remaining = row_scan_cap.saturating_sub(examined);
        let limit_plus_one = remaining.saturating_add(1).min(i64::MAX as u64) as i64;
        let mut params: Vec<rusqlite::types::Value> = Vec::new();
        let mut scope_sql = String::new();
        scope.append_sql_values("cn.scope", &mut scope_sql, &mut params);
        let now_idx = params.len() + 1;
        params.push(rusqlite::types::Value::Integer(now_epoch));
        let node_sql = view.node_sql("cn", now_idx);
        let limit_idx = params.len() + 1;
        params.push(rusqlite::types::Value::Integer(limit_plus_one));
        let sql = format!(
            "SELECT substr(cn.kind, 1, 4096), octet_length(cn.kind) \
             FROM canonical_nodes cn \
             WHERE {scope_sql}{node_sql} \
             ORDER BY cn.write_cursor LIMIT ?{limit_idx}"
        );
        let mut stmt = tx.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let mut rows = stmt
            .query(rusqlite::params_from_iter(params.iter()))
            .map_err(|_| EngineError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            if Instant::now() >= deadline {
                time_capped = true;
                nodes_exact = false;
                kinds_complete = false;
                break;
            }
            if examined >= row_scan_cap {
                nodes_exact = false;
                kinds_complete = false;
                break;
            }
            examined += 1;
            nodes_count += 1;
            let raw_kind: String = row.get(0).map_err(|_| EngineError::Storage)?;
            let octet_len =
                usize::try_from(row.get::<_, i64>(1).map_err(|_| EngineError::Storage)?)
                    .unwrap_or(usize::MAX);
            let (kind, name_complete) = preview_utf8(&raw_kind, octet_len, preview_cap);
            if !name_complete {
                kinds_complete = false;
            }
            if let Some((existing_complete, count)) = node_kinds_map.get_mut(&kind) {
                *existing_complete &= name_complete;
                *count += 1;
            } else if !kinds_budget_full && node_kinds_map.len() < max_items {
                let probe =
                    CatalogKindCountV1 { kind: kind.clone(), name_complete, count: 1, exact: true };
                if budget.try_charge(&probe)? {
                    node_kinds_map.insert(kind, (name_complete, 1));
                } else {
                    kinds_budget_full = true;
                    kinds_complete = false;
                }
            } else {
                kinds_complete = false;
            }
        }
    } else {
        kinds_complete = false;
    }

    // 5. Bounded row-by-row scan of canonical_edges under ReadView::default() + ScopePolicy.
    let mut edges_count: u64 = 0;
    let mut edges_exact = !time_capped;
    let mut edge_kinds_map: BTreeMap<String, (bool, u64)> = BTreeMap::new();
    let mut edge_kinds_budget_full = false;
    if !time_capped {
        let remaining = row_scan_cap.saturating_sub(examined);
        let limit_plus_one = remaining.saturating_add(1).min(i64::MAX as u64) as i64;
        let mut params: Vec<rusqlite::types::Value> = Vec::new();
        let mut scope_sql = String::new();
        scope.append_sql_values("ce.scope", &mut scope_sql, &mut params);
        let now_idx = params.len() + 1;
        params.push(rusqlite::types::Value::Integer(now_epoch));
        let edge_existence = view.edge_existence_sql("ce");
        let edge_validity = edge_validity_sql_for_view("ce", now_idx, &view);
        let limit_idx = params.len() + 1;
        params.push(rusqlite::types::Value::Integer(limit_plus_one));
        let sql = format!(
            "SELECT substr(ce.kind, 1, 4096), octet_length(ce.kind) \
             FROM canonical_edges ce \
             WHERE {scope_sql}{edge_existence}{edge_validity} \
             ORDER BY ce.write_cursor LIMIT ?{limit_idx}"
        );
        let mut stmt = tx.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let mut rows = stmt
            .query(rusqlite::params_from_iter(params.iter()))
            .map_err(|_| EngineError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            if Instant::now() >= deadline {
                time_capped = true;
                edges_exact = false;
                edge_kinds_complete = false;
                break;
            }
            if examined >= row_scan_cap {
                edges_exact = false;
                edge_kinds_complete = false;
                break;
            }
            examined += 1;
            edges_count += 1;
            let raw_kind: String = row.get(0).map_err(|_| EngineError::Storage)?;
            let octet_len =
                usize::try_from(row.get::<_, i64>(1).map_err(|_| EngineError::Storage)?)
                    .unwrap_or(usize::MAX);
            let (kind, name_complete) = preview_utf8(&raw_kind, octet_len, preview_cap);
            if !name_complete {
                edge_kinds_complete = false;
            }
            if let Some((existing_complete, count)) = edge_kinds_map.get_mut(&kind) {
                *existing_complete &= name_complete;
                *count += 1;
            } else if !edge_kinds_budget_full && edge_kinds_map.len() < max_items {
                let probe =
                    CatalogKindCountV1 { kind: kind.clone(), name_complete, count: 1, exact: true };
                if budget.try_charge(&probe)? {
                    edge_kinds_map.insert(kind, (name_complete, 1));
                } else {
                    edge_kinds_budget_full = true;
                    edge_kinds_complete = false;
                }
            } else {
                edge_kinds_complete = false;
            }
        }
    } else {
        edge_kinds_complete = false;
    }

    // 6. Bounded row-by-row scan of operational_state (excluding sensitive audit/erasure collections).
    let mut op_state_count: u64 = 0;
    let mut op_state_exact = !time_capped;
    let mut op_state_by_coll: BTreeMap<String, u64> = BTreeMap::new();
    if !time_capped {
        let remaining = row_scan_cap.saturating_sub(examined);
        let limit_plus_one = remaining.saturating_add(1).min(i64::MAX as u64) as i64;
        let mut params: Vec<rusqlite::types::Value> = Vec::new();
        let mut scope_sql = String::new();
        scope.append_sql_values("scope", &mut scope_sql, &mut params);
        let limit_idx = params.len() + 1;
        params.push(rusqlite::types::Value::Integer(limit_plus_one));
        let sql = format!(
            "SELECT substr(collection_name, 1, 4096), octet_length(collection_name) \
             FROM operational_state \
             WHERE {scope_sql} \
               AND collection_name NOT IN ('erasure_pending_redaction', 'excise_source_audit', 'excise_record_audit') \
             ORDER BY write_cursor LIMIT ?{limit_idx}"
        );
        let mut stmt = tx.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let mut rows = stmt
            .query(rusqlite::params_from_iter(params.iter()))
            .map_err(|_| EngineError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            if Instant::now() >= deadline {
                time_capped = true;
                op_state_exact = false;
                operational_groups_complete = false;
                break;
            }
            if examined >= row_scan_cap {
                op_state_exact = false;
                operational_groups_complete = false;
                break;
            }
            examined += 1;
            op_state_count += 1;
            let raw_name: String = row.get(0).map_err(|_| EngineError::Storage)?;
            let octet_len =
                usize::try_from(row.get::<_, i64>(1).map_err(|_| EngineError::Storage)?)
                    .unwrap_or(usize::MAX);
            let (name, name_complete) = preview_utf8(&raw_name, octet_len, preview_cap);
            if !name_complete {
                operational_groups_complete = false;
                continue;
            }
            if let Some(cnt) = op_state_by_coll.get_mut(&name) {
                *cnt += 1;
            } else if op_state_by_coll.len() < max_items {
                op_state_by_coll.insert(name, 1);
            } else {
                operational_groups_complete = false;
            }
        }
    } else {
        operational_groups_complete = false;
    }

    // 7. Bounded row-by-row scan of operational_mutations (excluding sensitive audit/erasure collections).
    let mut op_mut_count: u64 = 0;
    let mut op_mut_exact = !time_capped;
    let mut op_mut_by_coll: BTreeMap<String, u64> = BTreeMap::new();
    if !time_capped {
        let remaining = row_scan_cap.saturating_sub(examined);
        let limit_plus_one = remaining.saturating_add(1).min(i64::MAX as u64) as i64;
        let mut params: Vec<rusqlite::types::Value> = Vec::new();
        let mut scope_sql = String::new();
        scope.append_sql_values("scope", &mut scope_sql, &mut params);
        let limit_idx = params.len() + 1;
        params.push(rusqlite::types::Value::Integer(limit_plus_one));
        let sql = format!(
            "SELECT substr(collection_name, 1, 4096), octet_length(collection_name) \
             FROM operational_mutations \
             WHERE {scope_sql} \
               AND collection_name NOT IN ('erasure_pending_redaction', 'excise_source_audit', 'excise_record_audit') \
             ORDER BY rowid LIMIT ?{limit_idx}"
        );
        let mut stmt = tx.prepare(&sql).map_err(|_| EngineError::Storage)?;
        let mut rows = stmt
            .query(rusqlite::params_from_iter(params.iter()))
            .map_err(|_| EngineError::Storage)?;
        while let Some(row) = rows.next().map_err(|_| EngineError::Storage)? {
            if Instant::now() >= deadline {
                time_capped = true;
                op_mut_exact = false;
                operational_groups_complete = false;
                break;
            }
            if examined >= row_scan_cap {
                op_mut_exact = false;
                operational_groups_complete = false;
                break;
            }
            examined += 1;
            op_mut_count += 1;
            let raw_name: String = row.get(0).map_err(|_| EngineError::Storage)?;
            let octet_len =
                usize::try_from(row.get::<_, i64>(1).map_err(|_| EngineError::Storage)?)
                    .unwrap_or(usize::MAX);
            let (name, name_complete) = preview_utf8(&raw_name, octet_len, preview_cap);
            if !name_complete {
                operational_groups_complete = false;
                continue;
            }
            if let Some(cnt) = op_mut_by_coll.get_mut(&name) {
                *cnt += 1;
            } else if op_mut_by_coll.len() < max_items {
                op_mut_by_coll.insert(name, 1);
            } else {
                operational_groups_complete = false;
            }
        }
    } else {
        operational_groups_complete = false;
    }

    // Attach scoped operational counts to declared collections.
    for entry in &mut operational_collections {
        if !entry.payload_available {
            entry.scoped_entry_count = None;
            entry.count_exact = true;
            continue;
        }
        let (table_exact, map) = if entry.mode == "latest_state" {
            (op_state_exact, &op_state_by_coll)
        } else {
            (op_mut_exact, &op_mut_by_coll)
        };
        if !entry.name_complete {
            entry.scoped_entry_count = None;
            entry.count_exact = false;
        } else if let Some(&cnt) = map.get(&entry.name) {
            entry.scoped_entry_count = Some(cnt);
            entry.count_exact = table_exact && !time_capped;
        } else {
            entry.scoped_entry_count = Some(0);
            entry.count_exact = table_exact && operational_groups_complete && !time_capped;
        }
    }

    let kinds: Vec<CatalogKindCountV1> = node_kinds_map
        .into_iter()
        .map(|(kind, (name_complete, count))| CatalogKindCountV1 {
            kind,
            name_complete,
            count,
            exact: nodes_exact && kinds_complete && name_complete && !time_capped,
        })
        .collect();
    let edge_kinds: Vec<CatalogKindCountV1> = edge_kinds_map
        .into_iter()
        .map(|(kind, (name_complete, count))| CatalogKindCountV1 {
            kind,
            name_complete,
            count,
            exact: edges_exact && edge_kinds_complete && name_complete && !time_capped,
        })
        .collect();

    let namespace_counts = CatalogNamespaceCountsV1 {
        nodes: nodes_count,
        edges: edges_count,
        operational_state_entries: op_state_count,
        operational_mutation_entries: op_mut_count,
        nodes_exact,
        edges_exact,
        operational_state_exact: op_state_exact,
        operational_mutations_exact: op_mut_exact,
    };

    let exact = !time_capped
        && collections_complete
        && projections_complete
        && kinds_complete
        && edge_kinds_complete
        && property_keys_complete
        && operational_groups_complete
        && namespace_counts.nodes_exact
        && namespace_counts.edges_exact
        && namespace_counts.operational_state_exact
        && namespace_counts.operational_mutations_exact;

    let bounds = CatalogBoundsV1 {
        section_item_cap: CATALOG_SECTION_ITEM_CAP,
        row_scan_cap,
        response_byte_cap,
        name_preview_bytes: CATALOG_NAME_PREVIEW_BYTES,
        work_deadline_ms: deadline_ms,
        examined,
        metadata_bytes: budget.used,
        reserved_envelope_bytes: CATALOG_RESERVED_ENVELOPE_BYTES.min(response_byte_cap),
    };

    Ok(CatalogV1 {
        schema_version: 1,
        db_schema_version,
        exact,
        time_capped,
        collections_complete,
        projections_complete,
        kinds_complete,
        edge_kinds_complete,
        property_keys_complete,
        operational_groups_complete,
        bounds,
        kinds,
        edge_kinds,
        property_keys,
        operational_collections,
        projections,
        embedder,
        namespace_counts,
    })
}
