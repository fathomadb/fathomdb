//! Un-gated declarative multi-version schema migration chain runner.
//!
//! Shared by both the offline CLI (`fathomdb migrate`, via `operator::migrate`)
//! and opt-in SDK opens (`Engine.open(..., migrate=True, migrate_backup_dir=...)`,
//! `HITL-1`). Implements the 8-stage execution protocol from
//! `dev/design/schema-management/design.md` and `ADR-0.8.34 #104`.

#![allow(clippy::result_large_err)]

use std::fmt::{Display, Formatter};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fathomdb_schema::{StepMetadata, SCHEMA_VERSION, UPGRADE_STEPS};
use rusqlite::Connection;
use sha2::Digest;

use crate::configure_runtime_for_open;
use crate::dependency_closure;
use crate::erasure;
use crate::erasure_maintenance;
use crate::erasure_queue;
use crate::errors::{
    map_open_sqlite_error, CorruptionDetail, CorruptionKind, CorruptionLocator, EngineOpenError,
    OpenStage, RecoveryHint,
};
use crate::frozen_read;
#[cfg(any(test, feature = "operator", feature = "migration-test-hooks"))]
use crate::open::canonical_database_path;
#[cfg(feature = "operator")]
use crate::open::{
    acquire_rlock_shared, check_ro_dir_immutable_preconditions, is_parent_dir_or_rlock_readonly,
    is_ro_dir_sqlite_open_error, ExclusiveMaintenanceLock, ReadOnlyLockAcquisition,
};
use crate::open::{
    admit_current_database, classify_wal_sidecar, cleanup_newly_created_shm,
    has_no_shm_and_empty_wal, open_regular_file_nofollow, probe_database_header,
    probe_open_integrity, read_committed_wal_user_version, read_only_sqlite_uri,
    read_sqlite_header_user_version, reject_legacy_shape, shm_sidecar_exists, sqlite_uri,
    validate_dependency_generation_on_open, validate_sqlite_sidecars, WalSidecarHeader,
};
use crate::physical_erasure;
use crate::projection_generation;
use crate::projection_registry;

fn register_legacy_vec0_if_enabled() {
    #[cfg(feature = "legacy-vec0-migrate")]
    crate::register_sqlite_vec_extension();
}

#[cfg(any(test, feature = "migration-test-hooks"))]
use std::sync::Mutex;

const FLOOR_SCHEMA_VERSION: u32 = 37;

/// First schema version using Path A packed-BLOB vector storage (`ADR-0.8.36`).
/// Pre-41 databases require the `legacy-vec0-migrate` CLI build (`H2`).
const PATH_A_SCHEMA_VERSION: u32 = 41;

/// Origin of a migration invocation for enforcing the `ADR-0.8.34 #104` /
/// `ADR-0.8.36 #105` `< 41` SDK `migrate = true` carve-out (`H2`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MigrateCaller {
    /// Offline CLI (`fathomdb migrate`), allowed to upgrade `< 41 -> >= 41`
    /// iff built with `legacy-vec0-migrate`.
    #[cfg_attr(not(any(test, feature = "operator")), allow(dead_code))]
    Cli,
    /// In-process SDK opt-in (`OpenOptions { migrate: true }`), unconditionally
    /// prohibited from upgrading `< 41 -> >= 41` regardless of Cargo workspace
    /// feature unification.
    SdkOptIn,
}

/// Enforce the `H2` / `ADR-0.8.34 #104` carve-out in Stage 2 (after
/// `seen == target_version` short-circuit and before Stage 3-5 backup creation).
pub(crate) fn check_legacy_vec0_migrate_policy(
    caller: MigrateCaller,
    seen: u32,
    target_version: u32,
    legacy_vec0_enabled: bool,
) -> Result<(), MigrateError> {
    if target_version >= PATH_A_SCHEMA_VERSION && seen < PATH_A_SCHEMA_VERSION {
        match caller {
            MigrateCaller::SdkOptIn => {
                return Err(MigrateError {
                    code: MigrateErrorCode::UnsupportedVersion,
                    message: format!(
                        "SDK opt-in migrate=true cannot upgrade pre-41 vec0 database (Schema {seen} -> {target_version}); run `fathomdb migrate --backup-dir <dir> <db_path>` using the CLI"
                    ),
                    seen_version: Some(seen),
                    preflight: None,
                    backup_path: None,
                    backup_sha256: None,
                    completed_steps: Vec::new(),
                    failed_step: None,
                });
            }
            MigrateCaller::Cli if !legacy_vec0_enabled => {
                return Err(MigrateError {
                    code: MigrateErrorCode::UnsupportedVersion,
                    message: format!(
                        "cannot upgrade pre-41 vec0 database (Schema {seen} -> {target_version}): binary was built without the `legacy-vec0-migrate` feature"
                    ),
                    seen_version: Some(seen),
                    preflight: None,
                    backup_path: None,
                    backup_sha256: None,
                    completed_steps: Vec::new(),
                    failed_step: None,
                });
            }
            MigrateCaller::Cli => {}
        }
    }
    Ok(())
}

/// Preflight edge-endpoint counts observed before upgrade.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MigratePreflightReport {
    /// Active edges (`superseded_at IS NULL`) whose `from_id` or `to_id` has
    /// zero active (`state = 'active'`) matching-scope rows in `canonical_nodes`.
    pub dangling_edge_endpoints: u64,
    /// Active edges (`superseded_at IS NULL`) whose `from_id` or `to_id` has
    /// active matching-scope rows in `canonical_nodes`, none of which is
    /// currently non-superseded. Admitted when `dangling_edge_endpoints == 0`.
    pub superseded_edge_endpoints: u64,
}

/// Stable machine-readable error code for [`MigrateError`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MigrateErrorCode {
    /// Exclusive product lock is held or WAL checkpoint reported `busy != 0`.
    LockHeld,
    /// Database is already at the target schema version.
    AlreadyCurrent,
    /// Database `PRAGMA user_version` is unsupported for the requested upgrade.
    UnsupportedVersion,
    /// Unfinished physical erasure, active in-progress erasure request, or redaction debt exists.
    PendingErasure,
    /// One or more active edges reference a missing/inactive/cross-scope endpoint.
    DanglingEdges,
    /// Backup directory is invalid, colliding with DB parent, unwritable, or lacks free space.
    BackupDirInvalid,
    /// Source database is missing, empty, corrupt, or has a non-empty rollback journal / bad WAL.
    DatabaseInvalid,
    /// Schema DDL transaction failed and rolled back leaving the prior schema intact.
    RollbackFailedOrDdlAborted,
}

impl MigrateErrorCode {
    /// Canonical uppercase error code string for CLI/JSON diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LockHeld => "E_MIGRATE_LOCK_HELD",
            Self::AlreadyCurrent => "E_MIGRATE_ALREADY_CURRENT",
            Self::UnsupportedVersion => "E_MIGRATE_UNSUPPORTED_VERSION",
            Self::PendingErasure => "E_MIGRATE_PENDING_ERASURE",
            Self::DanglingEdges => "E_MIGRATE_DANGLING_EDGES",
            Self::BackupDirInvalid => "E_MIGRATE_BACKUP_DIR",
            Self::DatabaseInvalid => "E_MIGRATE_DATABASE_INVALID",
            Self::RollbackFailedOrDdlAborted => "E_MIGRATE_DDL_ABORTED",
        }
    }
}

/// One completed transition hop recorded during a migration run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrateStepRecord {
    pub from_version: u32,
    pub to_version: u32,
    pub step_id: String,
    pub step_checksum_sha256: String,
    pub duration_ms: u64,
    pub applied_at_ms: i64,
}

/// Structured refusal returned by [`MigrationChainRunner`] and legacy wrappers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrateError {
    pub code: MigrateErrorCode,
    pub message: String,
    pub seen_version: Option<u32>,
    pub preflight: Option<MigratePreflightReport>,
    pub backup_path: Option<PathBuf>,
    pub backup_sha256: Option<String>,
    pub completed_steps: Vec<MigrateStepRecord>,
    pub failed_step: Option<String>,
}

impl Display for MigrateError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for MigrateError {}

impl MigrateError {
    pub(crate) fn simple(code: MigrateErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            seen_version: None,
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        }
    }
}

/// Read-only step entry emitted by `fathomdb migrate --plan`.
#[cfg(feature = "operator")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigratePlanStep {
    pub from_version: u32,
    pub to_version: u32,
    pub step_id: &'static str,
    pub tier: &'static str,
    pub step_checksum_sha256: &'static str,
    pub needs_projection_rebuild: bool,
}

/// Read-only plan returned by `fathomdb migrate --plan` / `--dry-run`.
#[cfg(feature = "operator")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigratePlanReport {
    pub db_path: PathBuf,
    pub from_version: u32,
    pub to_version: u32,
    pub already_current: bool,
    pub steps: Vec<MigratePlanStep>,
    pub preflight: MigratePreflightReport,
    pub projections_pending: bool,
    pub estimated_backup_bytes: u64,
    pub queued_erasure_requests: u64,
}

/// Options controlling [`run_migration_chain`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MigrateChainOptions {
    pub target_version: u32,
    pub allow_current: bool,
}

impl Default for MigrateChainOptions {
    fn default() -> Self {
        Self { target_version: SCHEMA_VERSION, allow_current: false }
    }
}

/// Core un-gated outcome of [`run_migration_chain`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrateChainOutcome {
    pub already_current: bool,
    pub from_version: u32,
    pub to_version: u32,
    pub db_path: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub backup_sha256_path: Option<PathBuf>,
    pub backup_sha256: Option<String>,
    pub preflight: MigratePreflightReport,
    pub completed_steps: Vec<MigrateStepRecord>,
    pub projections_pending: bool,
    pub queued_erasure_requests: u64,
}

/// Outcome of `fathomdb migrate --restore <backup.sqlite> <db-path>`.
#[cfg(feature = "operator")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RestoreBackupReport {
    pub db_path: PathBuf,
    pub backup_path: PathBuf,
    pub backup_sha256: String,
    pub restored_schema_version: u32,
    pub removed_sidecars: Vec<String>,
}

/// One row from `_fathomdb_schema_migrations` (`fathomdb doctor migration-history`).
#[cfg(feature = "operator")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationHistoryRow {
    pub to_version: u32,
    pub from_version: u32,
    pub step_id: String,
    pub step_checksum_sha256: String,
    pub applied_at_ms: i64,
    pub fathomdb_version: String,
    pub backup_sha256: Option<String>,
    pub duration_ms: u64,
    pub mode: String,
}

/// Per-run mutable context threaded through [`EngineMigrationStep`] callbacks.
pub(crate) struct MigrationContext {
    pub(crate) backup_sha256: String,
    pub(crate) buffered_pre40_rows: Vec<MigrateStepRecord>,
    pub(crate) projections_pending: bool,
}

/// Coalesces read-visibility trigger updates during bulk in-transaction
/// derived backfills (`37 -> 38`), bumping generation & nonces once on finish.
pub(crate) struct MigrationVisibilityCoalesceGuard<'a> {
    conn: &'a Connection,
    active: bool,
}

impl<'a> MigrationVisibilityCoalesceGuard<'a> {
    pub(crate) fn begin(conn: &'a Connection) -> Result<Self, String> {
        conn.execute(
            "UPDATE _fathomdb_read_visibility_state SET coalescing = 1 WHERE singleton = 1",
            [],
        )
        .map_err(|err| format!("failed to arm migration visibility coalescing: {err}"))?;
        Ok(Self { conn, active: true })
    }

    pub(crate) fn finish(mut self) -> Result<(), String> {
        self.active = false;
        let has_global_struct: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_read_visibility_state') WHERE name = 'global_struct_gen')",
                [],
                |row| row.get(0),
            )
            .map_err(|err| format!("failed to inspect visibility state columns: {err}"))?;
        let sql = if has_global_struct {
            "UPDATE _fathomdb_read_visibility_state
             SET coalescing = 0,
                 generation = generation + 1,
                 global_struct_gen = global_struct_gen + 1,
                 state_nonce = lower(hex(randomblob(32))),
                 global_struct_nonce = lower(hex(randomblob(32)))
             WHERE singleton = 1"
        } else {
            "UPDATE _fathomdb_read_visibility_state
             SET coalescing = 0,
                 generation = generation + 1,
                 state_nonce = lower(hex(randomblob(32)))
             WHERE singleton = 1"
        };
        self.conn
            .execute(sql, [])
            .map_err(|err| format!("failed to finish migration visibility coalescing: {err}"))?;
        Ok(())
    }
}

impl Drop for MigrationVisibilityCoalesceGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.conn.execute(
                "UPDATE _fathomdb_read_visibility_state SET coalescing = 0 WHERE singleton = 1",
                [],
            );
        }
    }
}

/// Engine-side binding for one [`fathomdb_schema::StepMetadata`] upgrade edge.
pub(crate) struct EngineMigrationStep {
    pub(crate) meta: &'static StepMetadata,
    pub(crate) chain_preflight: fn(&Connection, u32) -> Result<(), MigrateError>,
    pub(crate) pre_apply_check: fn(&Connection) -> Result<(), MigrateError>,
    pub(crate) apply_pre_stamp: fn(&Connection, &mut MigrationContext) -> Result<(), String>,
    pub(crate) apply_post_stamp: fn(&Connection, &mut MigrationContext) -> Result<(), String>,
    pub(crate) verify_post: fn(&Connection) -> Result<(), String>,
}

fn noop_chain_preflight(_conn: &Connection, _seen: u32) -> Result<(), MigrateError> {
    Ok(())
}

fn noop_pre_apply_check(_conn: &Connection) -> Result<(), MigrateError> {
    Ok(())
}

fn noop_apply(_conn: &Connection, _ctx: &mut MigrationContext) -> Result<(), String> {
    Ok(())
}

fn noop_verify(_conn: &Connection) -> Result<(), String> {
    Ok(())
}

fn apply_38_pre_stamp(conn: &Connection, _ctx: &mut MigrationContext) -> Result<(), String> {
    let guard = MigrationVisibilityCoalesceGuard::begin(conn)?;
    projection_registry::backfill_canonical_property_values_for_schema_38(conn).map_err(|err| {
        format!("failed to backfill canonical_property_values for Schema 38: {err}")
    })?;
    guard.finish()
}

fn apply_38_post_stamp(conn: &Connection, _ctx: &mut MigrationContext) -> Result<(), String> {
    projection_generation::rehash_serving_declaration_for_schema_38(conn)
        .map_err(|err| format!("failed to refresh Schema 38 serving declaration digest: {err}"))
}

fn apply_39_pre_stamp(conn: &Connection, _ctx: &mut MigrationContext) -> Result<(), String> {
    #[cfg(feature = "legacy-vec0-migrate")]
    {
        if let Some(dim) = crate::vector_storage::vector_partition_dimension(conn)
            .map_err(|err| format!("failed to inspect Schema 38 vector_default shape: {err}"))?
        {
            crate::vector_storage::reconcile_legacy_vec0_attr_columns(conn, dim).map_err(
                |err| {
                    format!("failed to upgrade vector_default to 8-column Schema 39 layout: {err}")
                },
            )?;
        }
        Ok(())
    }
    #[cfg(not(feature = "legacy-vec0-migrate"))]
    {
        let vec_exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='vector_default')",
                [],
                |row| row.get(0),
            )
            .map_err(|err| format!("failed to probe vector_default: {err}"))?;
        if vec_exists {
            return Err(
                "refusing Schema 39 migration: vector_default requires the `legacy-vec0-migrate` feature (run `fathomdb migrate`)"
                    .to_string(),
            );
        }
        Ok(())
    }
}

fn verify_40_post(conn: &Connection) -> Result<(), String> {
    let legacy_exists: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='_fathomdb_migrations'",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("failed to verify _fathomdb_migrations removal: {err}"))?;
    if legacy_exists != 0 {
        return Err("_fathomdb_migrations still exists after Schema 40 upgrade".to_string());
    }
    let ledger_rows: i64 = conn
        .query_row("SELECT count(*) FROM _fathomdb_schema_migrations", [], |row| row.get(0))
        .map_err(|err| format!("failed to inspect _fathomdb_schema_migrations: {err}"))?;
    if ledger_rows == 0 {
        return Err("_fathomdb_schema_migrations has zero rows after Schema 40 upgrade".to_string());
    }
    Ok(())
}

/// Validate a non-empty `vec0` `attr_<hex>` value matches the canonical
/// `encode_vector_property_attr` prefix contract (`\u{1}...` for `String`,
/// `\u{2}b:0` / `\u{2}b:1` for `Bool`).
#[cfg(feature = "legacy-vec0-migrate")]
fn is_valid_tagged_vector_attr_value(val: &str) -> bool {
    val.starts_with('\u{1}') || val == "\u{2}b:0" || val == "\u{2}b:1"
}

#[cfg_attr(not(feature = "legacy-vec0-migrate"), allow(dead_code))]
const MAX_MIGRATION_BUFFER_BYTES: usize = 64 * 1024 * 1024;

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
type PartitionKey = (String, String, String);

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
struct OwnedMigratedRow {
    rowid: i64,
    vector: Vec<f32>,
    created_at: i64,
    status: String,
    lifecycle: u8,
    valid_from: i64,
    valid_until: i64,
    attrs: Vec<(String, String)>,
}

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
impl OwnedMigratedRow {
    /// Heap capacity owned by this row's nested allocations (`vector`, `status`,
    /// and `attrs` backing arrays + key/value strings). Inline `OwnedMigratedRow`
    /// struct bytes are charged via `PartitionEntry.rows.capacity()` so nothing
    /// is double-counted.
    fn reserved_payload_bytes(&self) -> usize {
        let attr_str_bytes: usize = self
            .attrs
            .iter()
            .map(|(k, v)| k.capacity().saturating_add(v.capacity()))
            .fold(0usize, usize::saturating_add);
        self.vector
            .capacity()
            .saturating_mul(std::mem::size_of::<f32>())
            .saturating_add(self.status.capacity())
            .saturating_add(
                self.attrs.capacity().saturating_mul(std::mem::size_of::<(String, String)>()),
            )
            .saturating_add(attr_str_bytes)
    }
}

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
struct PartitionEntry {
    rows: Vec<OwnedMigratedRow>,
    rows_payload_bytes: usize,
    charged_bytes: usize,
}

/// Conservative per-partition container overhead across `buffers` (`BTreeMap`)
/// and `evict_order` (`BTreeSet`), including 64 bytes of BTree node slack.
#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
const BTREE_ENTRY_OVERHEAD_BYTES: usize =
    std::mem::size_of::<(std::sync::Arc<PartitionKey>, PartitionEntry)>()
        + std::mem::size_of::<(usize, std::cmp::Reverse<std::sync::Arc<PartitionKey>>)>()
        + 64;

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
fn partition_key_bytes(key: &PartitionKey) -> usize {
    std::mem::size_of::<PartitionKey>()
        .saturating_add(key.0.capacity())
        .saturating_add(key.1.capacity())
        .saturating_add(key.2.capacity())
        .saturating_add(16) // ArcInner strong + weak refcount header
}

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
fn entry_charged_bytes(key: &PartitionKey, rows_cap: usize, rows_payload_bytes: usize) -> usize {
    partition_key_bytes(key)
        .saturating_add(BTREE_ENTRY_OVERHEAD_BYTES)
        .saturating_add(rows_cap.saturating_mul(std::mem::size_of::<OwnedMigratedRow>()))
        .saturating_add(rows_payload_bytes)
}

/// Aggregate-memory-bounded partition staging pool for Schema `40 -> 41` migration.
///
/// ### Documented memory envelope (`total_bytes <= max_bytes`)
/// - **Covered retained allocations:** `Vec::capacity()` of each partition's row
///   buffer (`OwnedMigratedRow` slots), per-row `vector`/`status`/`attrs` capacities
///   (including attr key/value `String` capacities), single-copy `Arc<PartitionKey>`
///   key storage, and `BTREE_ENTRY_OVERHEAD_BYTES` for `buffers` + `evict_order`.
/// - **`peak_bytes` semantics:** Tracks peak **retained** pool bytes across pushes.
///   Single rows whose fresh entry exceeds `max_bytes` are flushed directly after
///   draining buffered partitions so retained `peak_bytes <= max_bytes` holds (not
///   transient single-row flush RSS).
/// - **Excluded / transient allocations:** SQLite page cache,
///   `flush_migrated_partition_buffer`'s transient `attr_slices`/`items`, and
///   `PackedVectorStore` chunk staging buffers sit outside this pool's counter.
#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
struct MigrationPartitionBufferPool {
    buffers: std::collections::BTreeMap<std::sync::Arc<PartitionKey>, PartitionEntry>,
    /// Eviction order: `pop_last()` / `last()` yields `(charged_bytes DESC, key ASC)`
    /// in `O(log P)` time with single-copy `Arc<PartitionKey>` sharing.
    evict_order:
        std::collections::BTreeSet<(usize, std::cmp::Reverse<std::sync::Arc<PartitionKey>>)>,
    total_bytes: usize,
    peak_bytes: usize,
    max_bytes: usize,
    flush_cap: usize,
    eviction_flushes: usize,
}

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
impl MigrationPartitionBufferPool {
    fn new(flush_cap: usize, max_bytes: usize) -> Self {
        Self {
            buffers: std::collections::BTreeMap::new(),
            evict_order: std::collections::BTreeSet::new(),
            total_bytes: 0,
            peak_bytes: 0,
            max_bytes,
            flush_cap: flush_cap.max(1),
            eviction_flushes: 0,
        }
    }

    fn evict_largest<F>(&mut self, flush_fn: &mut F) -> Result<bool, String>
    where
        F: FnMut(&str, &str, &str, &mut Vec<OwnedMigratedRow>) -> Result<(), String>,
    {
        let Some((charged, std::cmp::Reverse(victim_key))) = self.evict_order.pop_last() else {
            return Ok(false);
        };
        if let Some(mut entry) = self.buffers.remove(victim_key.as_ref()) {
            self.total_bytes = self.total_bytes.saturating_sub(charged);
            flush_fn(&victim_key.0, &victim_key.1, &victim_key.2, &mut entry.rows)?;
            self.eviction_flushes += 1;
            return Ok(true);
        }
        Ok(false)
    }

    fn flush_partition<F>(
        &mut self,
        key: &PartitionKey,
        count_as_eviction: bool,
        flush_fn: &mut F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, &str, &str, &mut Vec<OwnedMigratedRow>) -> Result<(), String>,
    {
        if let Some((arc_key, mut entry)) = self.buffers.remove_entry(key) {
            self.evict_order.remove(&(entry.charged_bytes, std::cmp::Reverse(arc_key.clone())));
            self.total_bytes = self.total_bytes.saturating_sub(entry.charged_bytes);
            flush_fn(&arc_key.0, &arc_key.1, &arc_key.2, &mut entry.rows)?;
            if count_as_eviction {
                self.eviction_flushes += 1;
            }
        }
        Ok(())
    }

    fn push<F>(
        &mut self,
        key: PartitionKey,
        row: OwnedMigratedRow,
        mut flush_fn: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, &str, &str, &mut Vec<OwnedMigratedRow>) -> Result<(), String>,
    {
        let row_payload = row.reserved_payload_bytes();
        let fresh_entry_bytes = entry_charged_bytes(&key, 1, row_payload);

        // Single row exceeding max_bytes: drain buffered partitions (preserving
        // prior order for `key`) and flush this row directly without retaining it.
        if fresh_entry_bytes > self.max_bytes {
            while self.evict_largest(&mut flush_fn)? {}
            let mut single = vec![row];
            flush_fn(&key.0, &key.1, &key.2, &mut single)?;
            return Ok(());
        }

        // Existing partition path: project Vec capacity doubling delta before push()
        // and guard explicitly against evicting `key` out from under ourselves.
        if let Some((old_charged, len, cap)) =
            self.buffers.get(&key).map(|e| (e.charged_bytes, e.rows.len(), e.rows.capacity()))
        {
            let target_cap =
                if len == cap { cap.max(1).saturating_mul(2).min(self.flush_cap) } else { cap };
            let projected_cap_delta = target_cap
                .saturating_sub(cap)
                .saturating_mul(std::mem::size_of::<OwnedMigratedRow>());
            let total_needed = row_payload.saturating_add(projected_cap_delta);

            if old_charged.saturating_add(total_needed) > self.max_bytes {
                // `key` + `row` + doubled Vec cannot fit even alone: flush `key` first,
                // then fall through to insert `row` into a fresh Vec::with_capacity(1).
                self.flush_partition(&key, true, &mut flush_fn)?;
            } else {
                let mut target_flushed = false;
                while !self.buffers.is_empty()
                    && self.total_bytes.saturating_add(total_needed) > self.max_bytes
                {
                    let is_self = self
                        .evict_order
                        .last()
                        .is_some_and(|(_, std::cmp::Reverse(vk))| vk.as_ref() == &key);
                    if is_self {
                        self.flush_partition(&key, true, &mut flush_fn)?;
                        target_flushed = true;
                        break;
                    }
                    self.evict_largest(&mut flush_fn)?;
                }

                if !target_flushed {
                    let (arc_key, entry) =
                        self.buffers.remove_entry(&key).expect("existing partition present");
                    self.evict_order.remove(&(old_charged, std::cmp::Reverse(arc_key.clone())));
                    let mut entry = entry;
                    if entry.rows.len() == entry.rows.capacity() {
                        entry.rows.reserve_exact(target_cap - entry.rows.len());
                    }
                    entry.rows.push(row);
                    entry.rows_payload_bytes = entry.rows_payload_bytes.saturating_add(row_payload);
                    let new_charged = entry_charged_bytes(
                        &arc_key,
                        entry.rows.capacity(),
                        entry.rows_payload_bytes,
                    );
                    entry.charged_bytes = new_charged;
                    self.total_bytes =
                        self.total_bytes.saturating_sub(old_charged).saturating_add(new_charged);
                    self.peak_bytes = self.peak_bytes.max(self.total_bytes);
                    let flush_now = entry.rows.len() >= self.flush_cap;
                    if flush_now {
                        self.total_bytes = self.total_bytes.saturating_sub(new_charged);
                        flush_fn(&arc_key.0, &arc_key.1, &arc_key.2, &mut entry.rows)?;
                    } else {
                        self.evict_order.insert((new_charged, std::cmp::Reverse(arc_key.clone())));
                        self.buffers.insert(arc_key, entry);
                    }
                    return Ok(());
                }
            }
        }

        // New partition path (or post-target-flush fallback): evict largest partitions
        // until a fresh Vec::with_capacity(1) entry fits cleanly under max_bytes.
        while !self.buffers.is_empty()
            && self.total_bytes.saturating_add(fresh_entry_bytes) > self.max_bytes
        {
            self.evict_largest(&mut flush_fn)?;
        }

        let arc_key = std::sync::Arc::new(key);
        let mut rows = Vec::with_capacity(1);
        rows.push(row);
        let charged_bytes = entry_charged_bytes(&arc_key, rows.capacity(), row_payload);
        self.total_bytes = self.total_bytes.saturating_add(charged_bytes);
        self.peak_bytes = self.peak_bytes.max(self.total_bytes);
        let flush_now = rows.len() >= self.flush_cap;
        if flush_now {
            self.total_bytes = self.total_bytes.saturating_sub(charged_bytes);
            flush_fn(&arc_key.0, &arc_key.1, &arc_key.2, &mut rows)?;
        } else {
            self.evict_order.insert((charged_bytes, std::cmp::Reverse(arc_key.clone())));
            self.buffers.insert(
                arc_key,
                PartitionEntry { rows, rows_payload_bytes: row_payload, charged_bytes },
            );
        }
        Ok(())
    }

    fn flush_all<F>(mut self, mut flush_fn: F) -> Result<(), String>
    where
        F: FnMut(&str, &str, &str, &mut Vec<OwnedMigratedRow>) -> Result<(), String>,
    {
        for (key, mut entry) in self.buffers {
            self.total_bytes = self.total_bytes.saturating_sub(entry.charged_bytes);
            flush_fn(&key.0, &key.1, &key.2, &mut entry.rows)?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn for_each_buffered_partition<F>(&self, mut f: F)
    where
        F: FnMut(&PartitionKey, &Vec<OwnedMigratedRow>),
    {
        for (key, entry) in &self.buffers {
            f(key.as_ref(), &entry.rows);
        }
    }
}

#[cfg_attr(not(any(test, feature = "legacy-vec0-migrate")), allow(dead_code))]
fn flush_migrated_partition_buffer(
    conn: &Connection,
    scope: &str,
    kind: &str,
    source_type: &str,
    buf: &mut Vec<OwnedMigratedRow>,
) -> Result<(), String> {
    if buf.is_empty() {
        return Ok(());
    }
    let attr_slices: Vec<Vec<(&str, &str)>> = buf
        .iter()
        .map(|r| r.attrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
        .collect();
    let items: Vec<crate::packed_vector::PackedVecItem<'_>> = buf
        .iter()
        .zip(attr_slices.iter())
        .map(|(r, attrs)| crate::packed_vector::PackedVecItem {
            rowid: r.rowid,
            vector: &r.vector,
            lifecycle: r.lifecycle,
            valid_from: r.valid_from,
            valid_until: r.valid_until,
            created_at: r.created_at,
            status: &r.status,
            attrs: attrs.as_slice(),
        })
        .collect();
    crate::packed_vector::PackedVectorStore::upsert_batch_with_source_type_on_conn(
        conn,
        scope,
        kind,
        source_type,
        &items,
    )
    .map_err(|err| {
        format!(
            "failed packing Path A vector batch (scope={scope:?}, kind={kind:?}, source_type={source_type:?}): {err}"
        )
    })?;
    buf.clear();
    Ok(())
}

/// Schema `40 -> 41` pre-stamp engine hook (`S41-PATH-A-VECTOR`, `ADR-0.8.36`).
///
/// Packs all live `vector_default` rows into the five Path A `OptInVector` tables
/// (respecting `_fathomdb_embedder_profiles.mean_vec`, `chunk_rows`, and `quant_mode`),
/// verifies `1:1` integrity before deletion, and then executes `DELETE FROM vector_default`
/// (zeroing shadow pages under `PRAGMA secure_delete = ON`) followed by `DROP TABLE vector_default`.
pub(crate) fn apply_41_pre_stamp_hook(
    conn: &Connection,
    _ctx: &mut MigrationContext,
) -> Result<(), String> {
    apply_41_pre_stamp(conn).map(|_| ())
}

pub(crate) fn apply_41_pre_stamp(conn: &Connection) -> Result<usize, String> {
    use fathomdb_embedder_api::EmbedderIdentity;
    use rusqlite::OptionalExtension as _;

    use crate::packed_vector::QuantMode;

    let vec0_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='vector_default')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("failed to inspect sqlite_master for vector_default: {err}"))?;

    struct DefaultEmbedderProfileRow {
        name: String,
        revision: String,
        dimension: i64,
        mean_vec: Option<Vec<u8>>,
        chunk_rows: i64,
        quant_mode: String,
        model_blob: Option<Vec<u8>>,
    }

    let profile: Option<DefaultEmbedderProfileRow> = conn
        .query_row(
            "SELECT name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob
             FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
            [],
            |row| {
                Ok(DefaultEmbedderProfileRow {
                    name: row.get(0)?,
                    revision: row.get(1)?,
                    dimension: row.get(2)?,
                    mean_vec: row.get(3)?,
                    chunk_rows: row.get(4)?,
                    quant_mode: row.get(5)?,
                    model_blob: row.get(6)?,
                })
            },
        )
        .optional()
        .map_err(|err| format!("failed to query _fathomdb_embedder_profiles: {err}"))?;

    // Validate default embedder profile whenever present (including embedder=None stores
    // that previously initialized a profile row) with the same bounds enforced by
    // `PackedVectorStore::load_meta` and `open::check_embedder_profile`.
    let validated_profile: Option<(usize, usize)> = if let Some(DefaultEmbedderProfileRow {
        ref name,
        ref revision,
        dimension: dim_i64,
        ref mean_vec,
        chunk_rows,
        ref quant_mode,
        ref model_blob,
    }) = profile
    {
        if dim_i64 <= 0 || dim_i64 > crate::packed_vector::MAX_PROFILE_DIMENSION as i64 {
            return Err(format!(
                "invalid _fathomdb_embedder_profiles.dimension={dim_i64} for 'default' profile"
            ));
        }
        if chunk_rows <= 0 || chunk_rows > crate::packed_vector::MAX_CHUNK_ROWS as i64 {
            return Err(format!(
                "invalid _fathomdb_embedder_profiles.chunk_rows={chunk_rows} for 'default' profile"
            ));
        }
        let parsed_mode = QuantMode::parse(quant_mode).map_err(|err| {
            format!("invalid _fathomdb_embedder_profiles.quant_mode {quant_mode:?}: {err}")
        })?;
        match parsed_mode {
            QuantMode::Bin1F32 | QuantMode::Bin1Sq8F32 => {
                if model_blob.is_some() {
                    return Err(format!(
                        "unexpected non-null _fathomdb_embedder_profiles.model_blob under quant_mode={quant_mode:?}"
                    ));
                }
            }
        }
        let dim = usize::try_from(dim_i64).map_err(|_| format!("dimension overflow: {dim_i64}"))?;
        let dim_u32 =
            u32::try_from(dim_i64).map_err(|_| format!("dimension u32 overflow: {dim_i64}"))?;
        let chunk_rows_usize = usize::try_from(chunk_rows)
            .map_err(|_| format!("chunk_rows overflow: {chunk_rows}"))?;
        if let Some(bytes) = mean_vec {
            let identity = EmbedderIdentity::new(name.clone(), revision.clone(), dim_u32);
            if !crate::mean::identity_requires_mean_centering(&identity) {
                return Err(format!(
                    "non-null mean_vec present on non-mean-centering embedder identity '{}@{}'",
                    identity.name, identity.revision
                ));
            }
            let expected_len = dim.saturating_mul(4);
            if bytes.len() != expected_len {
                return Err(format!(
                    "mean_vec blob length {} != expected {} for dimension {dim}",
                    bytes.len(),
                    expected_len
                ));
            }
            for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if !v.is_finite() {
                    return Err(format!("non-finite mean_vec float at index {idx}: {v}"));
                }
            }
        }
        Some((dim, chunk_rows_usize))
    } else {
        None
    };

    let guard = MigrationVisibilityCoalesceGuard::begin(conn)?;

    if !vec0_exists {
        let orphan_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |row| row.get(0))
            .map_err(|err| format!("failed to count _fathomdb_vector_rows: {err}"))?;
        if orphan_rows != 0 {
            return Err(format!(
                "refusing Schema 41 migration: vector_default is absent but _fathomdb_vector_rows has {orphan_rows} row(s)"
            ));
        }
        crate::vector_storage::record_vector_attr_digest(conn).map_err(|err| {
            format!("failed to record Path A vector attr digest during 40->41: {err}")
        })?;
        guard.finish()?;
        return Ok(0);
    }

    #[cfg(not(feature = "legacy-vec0-migrate"))]
    {
        let _ = validated_profile;
        Err(
            "refusing Schema 41 migration: vector_default requires the `legacy-vec0-migrate` feature (run `fathomdb migrate`)"
                .to_string(),
        )
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    {
        use std::collections::BTreeSet;

        use crate::packed_vector::PackedVectorStore;

        let (dim, flush_cap) = validated_profile.ok_or_else(|| {
            "refusing Schema 41 migration: vector_default exists but _fathomdb_embedder_profiles lacks a 'default' row".to_string()
        })?;
        let dim_u32 = u32::try_from(dim).map_err(|_| format!("dimension u32 overflow: {dim}"))?;
        let vec0_dim = crate::vector_storage::vector_partition_dimension(conn)
            .map_err(|err| format!("failed to inspect vector_default dimension: {err}"))?
            .ok_or_else(|| {
                "refusing Schema 41 migration: unable to parse vector_default embedding dimension"
                    .to_string()
            })?;
        if vec0_dim != dim_u32 {
            return Err(format!(
                "refusing Schema 41 migration: vector_default dimension ({vec0_dim}) disagrees with _fathomdb_embedder_profiles.dimension ({dim_u32})"
            ));
        }

        // Fail-closed discovery of all attr_* columns on vector_default (never silently skip malformed attr_* tokens).
        let tokens = crate::vector_storage::vector_partition_column_tokens(conn)
            .map_err(|err| format!("failed to inspect vector_default columns: {err}"))?
            .ok_or_else(|| "vector_default DDL vanished during Schema 41 migration".to_string())?;
        let mut attr_cols: Vec<(String, String)> = Vec::new();
        let mut seen_attr_keys: BTreeSet<String> = BTreeSet::new();
        for token in tokens {
            if token.starts_with("attr_") {
                let logical = crate::vector_storage::decode_attr_vec0_column(&token).ok_or_else(|| {
                    format!(
                        "refusing Schema 41 migration: malformed vector_default attribute column {token:?}"
                    )
                })?;
                if !seen_attr_keys.insert(logical.clone()) {
                    return Err(format!(
                        "refusing Schema 41 migration: duplicate decoded vector_default attribute {logical:?}"
                    ));
                }
                attr_cols.push((token, logical));
            }
        }
        attr_cols.sort_by(|a, b| a.0.cmp(&b.0));

        // O(1)-memory exact rowid bijection verification:
        // Every scanned vector_default rowid must be strictly ascending (proving uniqueness)
        // and present in _fathomdb_vector_rows; post-scan count == expected_count proves set equality.
        let expected_count_i64: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |row| row.get(0))
            .map_err(|err| format!("failed to count _fathomdb_vector_rows: {err}"))?;
        let expected_count = usize::try_from(expected_count_i64)
            .map_err(|_| format!("invalid _fathomdb_vector_rows count: {expected_count_i64}"))?;

        let select_attrs = if attr_cols.is_empty() {
            String::new()
        } else {
            format!(
                ", {}",
                attr_cols
                    .iter()
                    .map(|(col, _)| format!("\"{col}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let select_sql = format!(
            "SELECT rowid, embedding, source_type, kind, created_at, status, lifecycle, valid_from, valid_until, scope{select_attrs}
             FROM vector_default ORDER BY rowid ASC"
        );

        let mut buffer_pool =
            MigrationPartitionBufferPool::new(flush_cap, MAX_MIGRATION_BUFFER_BYTES);
        let mut prev_rowid: Option<i64> = None;
        let mut scanned_count = 0usize;
        {
            let mut exists_stmt = conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE rowid = ?1)",
                )
                .map_err(|err| format!("failed to prepare _fathomdb_vector_rows probe: {err}"))?;
            let mut stmt = conn
                .prepare(&select_sql)
                .map_err(|err| format!("failed to prepare vector_default scan: {err}"))?;
            let mut rows = stmt
                .query([])
                .map_err(|err| format!("failed to query vector_default rows: {err}"))?;
            while let Some(row) = rows
                .next()
                .map_err(|err| format!("failed to iterate vector_default rows: {err}"))?
            {
                let rowid: i64 = row
                    .get(0)
                    .map_err(|err| format!("failed reading vector_default.rowid: {err}"))?;
                if let Some(prev) = prev_rowid {
                    if rowid <= prev {
                        return Err(format!(
                            "refusing Schema 41 migration: duplicate or out-of-order vector_default rowid={rowid} after {prev}"
                        ));
                    }
                }
                prev_rowid = Some(rowid);

                let in_vector_rows: bool =
                    exists_stmt.query_row([rowid], |r| r.get(0)).map_err(|err| {
                        format!("failed probing _fathomdb_vector_rows for rowid={rowid}: {err}")
                    })?;
                if !in_vector_rows {
                    return Err(format!(
                        "refusing Schema 41 migration: vector_default rowid={rowid} missing from _fathomdb_vector_rows"
                    ));
                }
                scanned_count += 1;

                let emb_bytes: Vec<u8> = row.get(1).map_err(|err| {
                    format!("failed reading vector_default.embedding for rowid={rowid}: {err}")
                })?;
                let expected_emb_len = dim.saturating_mul(4);
                if emb_bytes.len() != expected_emb_len {
                    return Err(format!(
                        "refusing Schema 41 migration: rowid={rowid} embedding byte length {} != expected {expected_emb_len}",
                        emb_bytes.len()
                    ));
                }
                let mut vector = Vec::with_capacity(dim);
                for (idx, chunk) in emb_bytes.chunks_exact(4).enumerate() {
                    let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                    if !val.is_finite() {
                        return Err(format!(
                            "refusing Schema 41 migration: non-finite float at rowid={rowid} index={idx}: {val}"
                        ));
                    }
                    vector.push(val);
                }
                let source_type: String = row.get(2).map_err(|err| {
                    format!("failed reading vector_default.source_type for rowid={rowid}: {err}")
                })?;
                let kind: String = row.get(3).map_err(|err| {
                    format!("failed reading vector_default.kind for rowid={rowid}: {err}")
                })?;
                let created_at: i64 = row.get(4).map_err(|err| {
                    format!("failed reading vector_default.created_at for rowid={rowid}: {err}")
                })?;
                let status: String = row.get(5).map_err(|err| {
                    format!("failed reading vector_default.status for rowid={rowid}: {err}")
                })?;
                let lifecycle_i64: i64 = row.get(6).map_err(|err| {
                    format!("failed reading vector_default.lifecycle for rowid={rowid}: {err}")
                })?;
                if !(0..=3).contains(&lifecycle_i64) {
                    return Err(format!(
                        "refusing Schema 41 migration: invalid lifecycle={lifecycle_i64} for rowid={rowid}"
                    ));
                }
                let valid_from: i64 = row.get(7).map_err(|err| {
                    format!("failed reading vector_default.valid_from for rowid={rowid}: {err}")
                })?;
                let valid_until: i64 = row.get(8).map_err(|err| {
                    format!("failed reading vector_default.valid_until for rowid={rowid}: {err}")
                })?;
                let scope: String = row.get(9).map_err(|err| {
                    format!("failed reading vector_default.scope for rowid={rowid}: {err}")
                })?;

                let mut attrs = Vec::new();
                for (idx, (col_name, logical)) in attr_cols.iter().enumerate() {
                    let val: Option<String> = row.get(10 + idx).map_err(|err| {
                        format!("failed reading vector_default.{col_name} for rowid={rowid}: {err}")
                    })?;
                    if let Some(s) = val.filter(|v| !v.is_empty()) {
                        if !is_valid_tagged_vector_attr_value(&s) {
                            return Err(format!(
                                "refusing Schema 41 migration: corrupt untagged value in vector_default.{col_name} (logical {logical:?}) at rowid={rowid}"
                            ));
                        }
                        attrs.push((logical.clone(), s));
                    }
                }

                let key = (scope, kind, source_type);
                buffer_pool.push(
                    key,
                    OwnedMigratedRow {
                        rowid,
                        vector,
                        created_at,
                        status,
                        lifecycle: lifecycle_i64 as u8,
                        valid_from,
                        valid_until,
                        attrs,
                    },
                    |s, k, st, buf| flush_migrated_partition_buffer(conn, s, k, st, buf),
                )?;
            }
        }

        if scanned_count != expected_count {
            return Err(format!(
                "refusing Schema 41 migration: _fathomdb_vector_rows ({expected_count} row(s)) and vector_default ({scanned_count} row(s)) rowid bijection mismatch"
            ));
        }

        buffer_pool
            .flush_all(|s, k, st, buf| flush_migrated_partition_buffer(conn, s, k, st, buf))?;

        // Verify packed integrity & 1:1 row count BEFORE deleting/dropping vector_default.
        let report = PackedVectorStore::verify_integrity(conn)
            .map_err(|err| format!("Path A pre-drop verify_integrity failed: {err}"))?;
        if report.live_rows != scanned_count {
            return Err(format!(
                "Path A pre-drop live_rows mismatch: packed {} != source_vec0 {}",
                report.live_rows, scanned_count
            ));
        }

        // Zero vec0 shadow pages under PRAGMA secure_delete = ON, then drop vector_default.
        conn.execute("DELETE FROM vector_default", [])
            .map_err(|err| format!("failed to zero vector_default rows before drop: {err}"))?;
        conn.execute("DROP TABLE vector_default", [])
            .map_err(|err| format!("failed to drop vector_default virtual table: {err}"))?;

        let desired_attrs = crate::vector_storage::desired_vector_attr_names(conn)
            .map_err(|err| format!("failed to read Filterable projections during 40->41: {err}"))?;
        if desired_attrs.len() > attr_cols.len() {
            // Schema-40 vec0 held at most 8 Filterable attr columns; backfill any 9th+ keys
            // into Path A `_fathomdb_vector_chunk_attrs` and record the durable spec digest.
            crate::vector_storage::reconcile_vector_attr_columns(conn, dim as u32).map_err(
                |err| format!("failed to reconcile Path A vector attrs during 40->41: {err}"),
            )?;
        } else {
            crate::vector_storage::record_vector_attr_digest(conn).map_err(|err| {
                format!("failed to record Path A vector attr digest during 40->41: {err}")
            })?;
        }

        guard.finish()?;
        Ok(scanned_count)
    }
}

/// Staged Schema `40 -> 41` post-commit verifier (`S41-PATH-A-VECTOR`, `ADR-0.8.36`).
///
/// Delegates to [`verify_path_a_post`] with `expected_schema_version = 41`.
pub(crate) fn verify_41_post(conn: &Connection) -> Result<(), String> {
    verify_path_a_post(conn, PATH_A_SCHEMA_VERSION)
}

/// Shared Path A post-commit verifier invoked by both [`verify_41_post`] (for
/// direct `40 -> 41` tests) and [`verify_42_post`] (so chained `37..40 -> 42`
/// upgrades never skip Path A invariants).
///
/// Audits `sqlite_master` against `(TABLE_MANIFEST \ {"vector_default"}) ∪ PATH_A_TABLE_MANIFEST`,
/// proves `vector_default` and all `vector_default_*` shadows are absent, proves unconditional
/// `COUNT(*)` + two-way `LEFT JOIN` anti-join rowid-set bijection across
/// `_fathomdb_vector_rows <-> _fathomdb_vector_row_loc <-> _fathomdb_vector_f32`, and runs
/// `PackedVectorStore::verify_integrity(conn)`.
fn verify_path_a_post(conn: &Connection, expected_schema_version: u32) -> Result<(), String> {
    use std::collections::BTreeSet;

    use crate::packed_vector::PackedVectorStore;

    // 1. Core schema-level invariants (shared with validate_schema_invariants).
    erasure_maintenance::read_policy(conn).map_err(|_| {
        format!(
            "Schema {expected_schema_version} post-verify failed: invalid physical erasure policy"
        )
    })?;
    erasure_queue::validate(conn).map_err(|_| {
        format!("Schema {expected_schema_version} post-verify failed: invalid erasure queue state")
    })?;
    validate_dependency_generation_on_open(conn, expected_schema_version).map_err(|err| {
        format!("Schema {expected_schema_version} post-verify failed: dependency generation invalid: {err}")
    })?;
    frozen_read::validate_on_open(conn, expected_schema_version).map_err(|_| {
        format!(
            "Schema {expected_schema_version} post-verify failed: read visibility state invalid"
        )
    })?;
    dependency_closure::validate_closure_state_on_open(conn, expected_schema_version).map_err(
        |err| {
            format!(
                "Schema {expected_schema_version} post-verify failed: dependency closure state invalid: {err}"
            )
        },
    )?;
    physical_erasure::validate_state(conn).map_err(|_| {
        format!(
            "Schema {expected_schema_version} post-verify failed: physical erasure state invalid"
        )
    })?;

    // 2. Exact sqlite_master table-classification audit against
    // (TABLE_MANIFEST \ {"vector_default"}) ∪ PATH_A_TABLE_MANIFEST.
    let expected_tables: BTreeSet<&str> = fathomdb_schema::TABLE_MANIFEST
        .iter()
        .map(|e| e.name)
        .filter(|name| *name != "vector_default")
        .chain(fathomdb_schema::PATH_A_TABLE_MANIFEST.iter().map(|e| e.name))
        .collect();
    let actual_tables: BTreeSet<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
                 ORDER BY name ASC",
            )
            .map_err(|err| {
                format!(
                    "Schema {expected_schema_version} post-verify sqlite_master query failed: {err}"
                )
            })?;
        let res = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| {
                format!(
                    "Schema {expected_schema_version} post-verify sqlite_master read failed: {err}"
                )
            })?
            .collect::<rusqlite::Result<BTreeSet<_>>>()
            .map_err(|err| {
                format!(
                    "Schema {expected_schema_version} post-verify sqlite_master collect failed: {err}"
                )
            })?;
        res
    };

    for name in &actual_tables {
        if name == "vector_default" || fathomdb_schema::is_vec0_shadow_table(name) {
            return Err(format!(
                "Schema {expected_schema_version} post-verify failed: legacy vec0 table {name:?} remained in sqlite_master"
            ));
        }
        if !expected_tables.contains(name.as_str()) && !fathomdb_schema::is_fts5_shadow_table(name)
        {
            return Err(format!(
                "Schema {expected_schema_version} post-verify failed: unclassified table {name:?} in sqlite_master"
            ));
        }
    }
    for required in &expected_tables {
        if !actual_tables.contains(*required) {
            return Err(format!(
                "Schema {expected_schema_version} post-verify failed: required Schema {expected_schema_version} table {required:?} missing from sqlite_master"
            ));
        }
    }

    // Verify _fathomdb_embedder_profiles Path A columns and built-in triggers exist.
    let profile_cols: BTreeSet<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info('_fathomdb_embedder_profiles')")
            .map_err(|err| {
                format!("failed to inspect _fathomdb_embedder_profiles columns: {err}")
            })?;
        let res = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| format!("failed to read _fathomdb_embedder_profiles columns: {err}"))?
            .collect::<rusqlite::Result<BTreeSet<_>>>()
            .map_err(|err| {
                format!("failed to collect _fathomdb_embedder_profiles columns: {err}")
            })?;
        res
    };
    for col in ["chunk_rows", "quant_mode", "model_blob"] {
        if !profile_cols.contains(col) {
            return Err(format!(
                "Schema {expected_schema_version} post-verify failed: _fathomdb_embedder_profiles missing column {col:?}"
            ));
        }
    }
    for trigger_name in fathomdb_schema::BUILTIN_NON_VISIBILITY_TRIGGERS {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger' AND name=?1)",
                [*trigger_name],
                |row| row.get(0),
            )
            .map_err(|err| format!("failed to inspect trigger {trigger_name}: {err}"))?;
        if !exists {
            return Err(format!(
                "Schema {expected_schema_version} post-verify failed: missing built-in trigger {trigger_name:?}"
            ));
        }
    }

    // 3. Unconditional COUNT(*) + two-way LEFT JOIN anti-join bijection across
    // _fathomdb_vector_rows.rowid <-> _fathomdb_vector_row_loc.rowid <-> _fathomdb_vector_f32.rowid.
    let rows_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM _fathomdb_vector_rows", [], |r| r.get(0))
        .map_err(|err| format!("failed to count _fathomdb_vector_rows: {err}"))?;
    let loc_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM _fathomdb_vector_row_loc", [], |r| r.get(0))
        .map_err(|err| format!("failed to count _fathomdb_vector_row_loc: {err}"))?;
    let f32_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM _fathomdb_vector_f32", [], |r| r.get(0))
        .map_err(|err| format!("failed to count _fathomdb_vector_f32: {err}"))?;
    if rows_count != loc_count || rows_count != f32_count {
        return Err(format!(
            "Schema {expected_schema_version} post-verify row count bijection mismatch: _fathomdb_vector_rows={rows_count}, _fathomdb_vector_row_loc={loc_count}, _fathomdb_vector_f32={f32_count}"
        ));
    }

    let anti_join_checks = [
        (
            "rows missing from row_loc",
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_rows r LEFT JOIN _fathomdb_vector_row_loc l ON l.rowid = r.rowid WHERE l.rowid IS NULL)",
        ),
        (
            "row_loc missing from rows",
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc l LEFT JOIN _fathomdb_vector_rows r ON r.rowid = l.rowid WHERE r.rowid IS NULL)",
        ),
        (
            "rows missing from f32",
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_rows r LEFT JOIN _fathomdb_vector_f32 f ON f.rowid = r.rowid WHERE f.rowid IS NULL)",
        ),
        (
            "f32 missing from rows",
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_f32 f LEFT JOIN _fathomdb_vector_rows r ON r.rowid = f.rowid WHERE r.rowid IS NULL)",
        ),
    ];
    for (label, sql) in anti_join_checks {
        let mismatch: bool = conn.query_row(sql, [], |r| r.get(0)).map_err(|err| {
            format!("Schema {expected_schema_version} bijection anti-join ({label}) failed: {err}")
        })?;
        if mismatch {
            return Err(format!(
                "Schema {expected_schema_version} post-verify rowid bijection mismatch: {label}"
            ));
        }
    }

    // 4. Verify PackedVectorStore integrity when a 'default' embedder profile exists;
    // otherwise (embedder=None without profile) require all 5 Path A tables to be empty.
    let has_default_profile: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_embedder_profiles WHERE profile = 'default')",
            [],
            |r| r.get(0),
        )
        .map_err(|err| format!("failed to check default embedder profile: {err}"))?;
    if has_default_profile {
        let report = PackedVectorStore::verify_integrity(conn).map_err(|err| {
            format!(
                "Schema {expected_schema_version} post-verify PackedVectorStore::verify_integrity failed: {err}"
            )
        })?;
        if report.live_rows != usize::try_from(rows_count).unwrap_or(usize::MAX) {
            return Err(format!(
                "Schema {expected_schema_version} post-verify live_rows mismatch: packed {} != _fathomdb_vector_rows {rows_count}",
                report.live_rows
            ));
        }
    } else {
        if rows_count != 0 {
            return Err(format!(
                "Schema {expected_schema_version} post-verify failed: no 'default' embedder profile but _fathomdb_vector_rows has {rows_count} row(s)"
            ));
        }
        for entry in fathomdb_schema::PATH_A_TABLE_MANIFEST {
            let count: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM \"{}\"", entry.name), [], |r| r.get(0))
                .map_err(|err| format!("failed to count {}: {err}", entry.name))?;
            if count != 0 {
                return Err(format!(
                    "Schema {expected_schema_version} post-verify failed: no 'default' embedder profile but {} has {count} row(s)",
                    entry.name
                ));
            }
        }
    }

    Ok(())
}

/// Strictly validate `_fathomdb_vector_chunks` bitmask and lifecycle blobs
/// (matching `packed_vector/mod.rs` invariants) and compute the exact count of
/// active head slots (`active_bit == 1 && lifecycle == 0`).
pub(crate) fn count_validated_active_head_slots(
    chunk_id: i64,
    row_count: i64,
    live_count: i64,
    active_mask: &[u8],
    lifecycle_blob: &[u8],
) -> Result<i64, String> {
    if row_count < 0 {
        return Err(format!("chunk {chunk_id}: negative row_count {row_count}"));
    }
    if live_count < 0 || live_count > row_count {
        return Err(format!("chunk {chunk_id}: live_count {live_count} outside 0..={row_count}"));
    }
    let row_count_usize = usize::try_from(row_count)
        .map_err(|_| format!("chunk {chunk_id}: row_count {row_count} overflows usize"))?;
    let expected_mask_len = row_count_usize.div_ceil(8);
    if active_mask.len() != expected_mask_len {
        return Err(format!(
            "chunk {chunk_id}: active_mask byte length {} != expected {expected_mask_len} for row_count={row_count_usize}",
            active_mask.len()
        ));
    }
    let rem = row_count_usize & 7;
    if rem != 0 && (active_mask[expected_mask_len - 1] >> rem) != 0 {
        return Err(format!(
            "chunk {chunk_id}: active_mask has non-zero trailing padding bits above slot {row_count_usize}"
        ));
    }
    if lifecycle_blob.len() != row_count_usize {
        return Err(format!(
            "chunk {chunk_id}: lifecycle_blob byte length {} != row_count {row_count_usize}",
            lifecycle_blob.len()
        ));
    }
    let mut observed_live: i64 = 0;
    let mut active_head_count: i64 = 0;
    for (slot, &lc) in lifecycle_blob.iter().enumerate() {
        if (lc & !3) != 0 {
            return Err(format!(
                "chunk {chunk_id}: invalid lifecycle_blob byte {lc:#04x} at slot {slot}"
            ));
        }
        let is_active = ((active_mask[slot >> 3] >> (slot & 7)) & 1) != 0;
        if is_active {
            observed_live += 1;
            if lc == 0 {
                active_head_count += 1;
            }
        }
    }
    if observed_live != live_count {
        return Err(format!(
            "chunk {chunk_id}: active_mask popcount {observed_live} != stored live_count {live_count}"
        ));
    }
    Ok(active_head_count)
}

/// Schema `41 -> 42` pre-stamp engine hook (`S42-SCALE-RETENTION`, `ADR-0.8.40` `#116`, `#117`).
///
/// Validates `active_mask` and `lifecycle_blob` on every `_fathomdb_vector_chunks`
/// row (failing closed on corruption) and backfills exact `active_head_count`.
fn apply_42_pre_stamp(conn: &Connection, _ctx: &mut MigrationContext) -> Result<(), String> {
    struct ChunkBackfillRow {
        chunk_id: i64,
        row_count: i64,
        live_count: i64,
        active_mask: Vec<u8>,
        lifecycle_blob: Vec<u8>,
    }

    let guard = MigrationVisibilityCoalesceGuard::begin(conn)?;
    let chunks: Vec<ChunkBackfillRow> = {
        let mut stmt = conn
            .prepare(
                "SELECT chunk_id, row_count, live_count, active_mask, lifecycle_blob \
                 FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC",
            )
            .map_err(|err| format!("failed to prepare Schema 42 chunk backfill query: {err}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ChunkBackfillRow {
                    chunk_id: row.get::<_, i64>(0)?,
                    row_count: row.get::<_, i64>(1)?,
                    live_count: row.get::<_, i64>(2)?,
                    active_mask: row.get::<_, Vec<u8>>(3)?,
                    lifecycle_blob: row.get::<_, Vec<u8>>(4)?,
                })
            })
            .map_err(|err| format!("failed to query _fathomdb_vector_chunks: {err}"))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|err| format!("failed to collect _fathomdb_vector_chunks: {err}"))?;
        rows
    };

    let mut update_stmt = conn
        .prepare("UPDATE _fathomdb_vector_chunks SET active_head_count = ?1 WHERE chunk_id = ?2")
        .map_err(|err| format!("failed to prepare active_head_count update: {err}"))?;
    for chunk in chunks {
        let active_head_count = count_validated_active_head_slots(
            chunk.chunk_id,
            chunk.row_count,
            chunk.live_count,
            &chunk.active_mask,
            &chunk.lifecycle_blob,
        )
        .map_err(|msg| format!("Schema 42 pre-stamp active_head_count backfill failed: {msg}"))?;
        update_stmt.execute(rusqlite::params![active_head_count, chunk.chunk_id]).map_err(
            |err| {
                format!(
                    "Schema 42 pre-stamp failed updating active_head_count for chunk {}: {err}",
                    chunk.chunk_id
                )
            },
        )?;
    }
    drop(update_stmt);
    guard.finish()
}

/// Schema `41 -> 42` post-stamp engine hook: refreshes the serving projection
/// generation's `declaration_sha256` to include `vector_retention` inside the
/// same migration transaction.
fn apply_42_post_stamp(conn: &Connection, _ctx: &mut MigrationContext) -> Result<(), String> {
    projection_generation::rehash_serving_declaration_for_schema_42(conn)
        .map_err(|err| format!("failed to refresh Schema 42 serving declaration digest: {err}"))
}

/// Schema `41 -> 42` post-commit verifier (`S42-SCALE-RETENTION`).
///
/// Always invokes shared Path A verification ([`verify_path_a_post`]) first so
/// chained `37..40 -> 41 -> 42` upgrades never skip `vec0` drop checks,
/// `sqlite_master` audit, triggers, 4-way vector bijection, or
/// `PackedVectorStore::verify_integrity`, then verifies all Schema 42 columns,
/// backfilled `active_head_count`, partial/covering indexes, dropped redundant
/// indexes, and serving `declaration_sha256`.
pub(crate) fn verify_42_post(conn: &Connection) -> Result<(), String> {
    use rusqlite::OptionalExtension as _;

    // 1. Run full shared Path A post-verify first (P1-3 chained-upgrade safety).
    verify_path_a_post(conn, SCHEMA_VERSION)?;

    // 2. Verify `_fathomdb_embedder_profiles.vector_retention` column & values.
    let has_vr_col: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_embedder_profiles') WHERE name = 'vector_retention')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("Schema 42 post-verify failed checking vector_retention column: {err}"))?;
    if !has_vr_col {
        return Err(
            "Schema 42 post-verify failed: _fathomdb_embedder_profiles missing vector_retention column"
                .to_string(),
        );
    }
    let bad_vr_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_embedder_profiles \
             WHERE vector_retention NOT IN ('all_revisions', 'active_only')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| {
            format!("Schema 42 post-verify failed checking vector_retention values: {err}")
        })?;
    if bad_vr_rows != 0 {
        return Err(format!(
            "Schema 42 post-verify failed: {bad_vr_rows} _fathomdb_embedder_profiles row(s) have invalid vector_retention"
        ));
    }

    // 3. Verify `_fathomdb_vector_chunks.active_head_count` column & exact popcount on every chunk.
    let has_ahc_col: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_vector_chunks') WHERE name = 'active_head_count')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("Schema 42 post-verify failed checking active_head_count column: {err}"))?;
    if !has_ahc_col {
        return Err(
            "Schema 42 post-verify failed: _fathomdb_vector_chunks missing active_head_count column"
                .to_string(),
        );
    }
    {
        let mut stmt = conn
            .prepare(
                "SELECT chunk_id, row_count, live_count, active_head_count, active_mask, lifecycle_blob \
                 FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC",
            )
            .map_err(|err| format!("Schema 42 post-verify failed querying vector chunks: {err}"))?;
        let mut rows = stmt
            .query([])
            .map_err(|err| format!("Schema 42 post-verify failed stepping vector chunks: {err}"))?;
        while let Some(row) = rows
            .next()
            .map_err(|err| format!("Schema 42 post-verify failed reading vector chunk: {err}"))?
        {
            let chunk_id: i64 = row.get(0).map_err(|err| format!("chunk_id read error: {err}"))?;
            let row_count: i64 =
                row.get(1).map_err(|err| format!("row_count read error: {err}"))?;
            let live_count: i64 =
                row.get(2).map_err(|err| format!("live_count read error: {err}"))?;
            let stored_ahc: i64 =
                row.get(3).map_err(|err| format!("active_head_count read error: {err}"))?;
            let active_mask: Vec<u8> =
                row.get(4).map_err(|err| format!("active_mask read error: {err}"))?;
            let lifecycle_blob: Vec<u8> =
                row.get(5).map_err(|err| format!("lifecycle_blob read error: {err}"))?;
            let expected_ahc = count_validated_active_head_slots(
                chunk_id,
                row_count,
                live_count,
                &active_mask,
                &lifecycle_blob,
            )
            .map_err(|msg| format!("Schema 42 post-verify failed: {msg}"))?;
            if stored_ahc != expected_ahc {
                return Err(format!(
                    "Schema 42 post-verify failed: chunk {chunk_id} active_head_count {stored_ahc} != expected {expected_ahc}"
                ));
            }
        }
    }

    // 4. Verify new partial indexes exist with exact WHERE predicates and column orders.
    for (idx_name, expected_cols, expected_where) in [
        (
            "_fathomdb_vector_chunks_active_head_idx",
            &["scope", "kind", "source_type"][..],
            "WHERE active_head_count > 0",
        ),
        (
            "canonical_edges_scope_cursor_body_idx",
            &["scope", "write_cursor"][..],
            "WHERE body IS NOT NULL",
        ),
        (
            "canonical_edges_scope_tinvalid_body_idx",
            &["scope", "t_invalid"][..],
            "WHERE body IS NOT NULL AND t_invalid IS NOT NULL",
        ),
        ("canonical_edges_write_cursor_body_idx", &["write_cursor"][..], "WHERE body IS NOT NULL"),
    ] {
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [idx_name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| format!("Schema 42 post-verify failed inspecting {idx_name}: {err}"))?;
        let Some(sql) = sql else {
            return Err(format!(
                "Schema 42 post-verify failed: missing required index {idx_name:?}"
            ));
        };
        if !sql.contains(expected_where) {
            return Err(format!(
                "Schema 42 post-verify failed: {idx_name:?} SQL {sql:?} missing required predicate {expected_where:?}"
            ));
        }
        let cols: Vec<String> = {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT name FROM pragma_index_info('{idx_name}') ORDER BY seqno ASC"
                ))
                .map_err(|err| {
                    format!(
                        "Schema 42 post-verify failed reading pragma_index_info({idx_name}): {err}"
                    )
                })?;
            let res = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|err| format!("Schema 42 post-verify failed querying index info: {err}"))?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|err| {
                    format!("Schema 42 post-verify failed collecting index info: {err}")
                })?;
            res
        };
        let actual_refs: Vec<&str> = cols.iter().map(String::as_str).collect();
        if actual_refs.as_slice() != expected_cols {
            return Err(format!(
                "Schema 42 post-verify failed: {idx_name:?} columns {actual_refs:?} != expected {expected_cols:?}"
            ));
        }
    }

    // 5. Verify covering 4-column active canonical_edges indexes.
    for (idx_name, expected_cols) in [
        ("canonical_edges_scope_from_active_idx", ["scope", "from_id", "kind", "to_id"]),
        ("canonical_edges_scope_to_active_idx", ["scope", "to_id", "kind", "from_id"]),
    ] {
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                [idx_name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| format!("Schema 42 post-verify failed inspecting {idx_name}: {err}"))?;
        let Some(sql) = sql else {
            return Err(format!(
                "Schema 42 post-verify failed: missing covering index {idx_name:?}"
            ));
        };
        if !sql.contains("superseded_at IS NULL") {
            return Err(format!(
                "Schema 42 post-verify failed: {idx_name:?} must be partial WHERE superseded_at IS NULL"
            ));
        }
        let cols: Vec<String> = {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT name FROM pragma_index_info('{idx_name}') ORDER BY seqno ASC"
                ))
                .map_err(|err| {
                    format!(
                        "Schema 42 post-verify failed reading pragma_index_info({idx_name}): {err}"
                    )
                })?;
            let res = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|err| format!("Schema 42 post-verify failed querying index info: {err}"))?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|err| {
                    format!("Schema 42 post-verify failed collecting index info: {err}")
                })?;
            res
        };
        let expected_vec: Vec<&str> = expected_cols.to_vec();
        let actual_refs: Vec<&str> = cols.iter().map(String::as_str).collect();
        if actual_refs != expected_vec {
            return Err(format!(
                "Schema 42 post-verify failed: {idx_name:?} columns {actual_refs:?} != expected {expected_vec:?}"
            ));
        }
    }

    // 6. Verify redundant non-partial edge indexes are dropped.
    for dropped_idx in ["canonical_edges_scope_from_id_idx", "canonical_edges_scope_to_id_idx"] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
                [dropped_idx],
                |row| row.get(0),
            )
            .map_err(|err| {
                format!("Schema 42 post-verify failed checking dropped index {dropped_idx}: {err}")
            })?;
        if exists {
            return Err(format!(
                "Schema 42 post-verify failed: redundant index {dropped_idx:?} still present"
            ));
        }
    }

    // 7. Verify serving projection generation declaration_sha256 matches Schema 42 digest.
    let serving_digest: Option<String> = conn
        .query_row(
            "SELECT g.declaration_sha256 \
             FROM _fathomdb_projection_generation_current c \
             JOIN _fathomdb_projection_generations g ON g.generation_id = c.generation_id \
             WHERE c.singleton = 1 AND g.role = 'serving'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| {
            format!("Schema 42 post-verify failed querying serving projection generation: {err}")
        })?;
    if let Some(stored) = serving_digest {
        let expected = projection_generation::declaration_digest(conn).map_err(|err| {
            format!("Schema 42 post-verify failed computing Schema 42 declaration_digest: {err}")
        })?;
        if stored != expected {
            return Err(format!(
                "Schema 42 post-verify failed: serving declaration_sha256 {stored} != expected {expected}"
            ));
        }
    }

    Ok(())
}
/// (mirrors production `MigrationChainRunner` Stage 5 & 6 verbatim).
#[cfg(all(test, feature = "legacy-vec0-migrate"))]
pub(crate) fn run_staged_40_to_41_migration(
    conn: &mut Connection,
    fail_after_pack: bool,
) -> Result<usize, MigrateError> {
    conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA foreign_keys = OFF;").map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::RollbackFailedOrDdlAborted,
            format!("failed to configure Stage 5 pragmas: {err}"),
        )
    })?;
    conn.execute_batch("BEGIN IMMEDIATE").map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::RollbackFailedOrDdlAborted,
            format!("failed to start BEGIN IMMEDIATE for Schema 41: {err}"),
        )
    })?;

    let step_res: Result<usize, String> = (|| {
        conn.execute_batch(fathomdb_schema::STEP_41_SQL)
            .map_err(|err| format!("STEP_41_SQL DDL batch failed: {err}"))?;
        let migrated = apply_41_pre_stamp(conn)?;
        if fail_after_pack {
            return Err("injected fault after apply_41_pre_stamp".to_string());
        }
        conn.pragma_update(None, "user_version", PATH_A_SCHEMA_VERSION)
            .map_err(|err| format!("failed to stamp user_version=41: {err}"))?;
        let record = MigrateStepRecord {
            from_version: 40,
            to_version: PATH_A_SCHEMA_VERSION,
            step_id: fathomdb_schema::STEP_41_METADATA.id.to_string(),
            step_checksum_sha256: fathomdb_schema::STEP_41_METADATA
                .step_checksum_sha256
                .to_string(),
            duration_ms: 0,
            applied_at_ms: now_unix_ms(),
        };
        insert_offline_ledger_row(
            conn,
            &record,
            "0000000000000000000000000000000000000000000000000000000000000000",
        )?;
        Ok(migrated)
    })();

    let migrated = match step_res {
        Ok(n) => {
            if let Err(err) = conn.execute_batch("COMMIT") {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(MigrateError::simple(
                    MigrateErrorCode::RollbackFailedOrDdlAborted,
                    format!("Schema 41 COMMIT failed: {err}"),
                ));
            }
            n
        }
        Err(message) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(MigrateError::simple(
                MigrateErrorCode::RollbackFailedOrDdlAborted,
                message,
            ));
        }
    };

    // Stage 6 post-commit checks: PRAGMA foreign_keys = ON, foreign_key_check, integrity_check, verify_41_post.
    conn.execute_batch("PRAGMA foreign_keys = ON;").map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("failed to re-enable foreign_keys after Schema 41: {err}"),
        )
    })?;
    let fk_violations: usize = conn
        .prepare("PRAGMA foreign_key_check")
        .and_then(|mut stmt| Ok(stmt.query_map([], |_| Ok(()))?.count()))
        .map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("post-Schema-41 PRAGMA foreign_key_check failed: {err}"),
            )
        })?;
    if fk_violations != 0 {
        return Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("post-Schema-41 PRAGMA foreign_key_check found {fk_violations} violation(s)"),
        ));
    }
    let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("post-Schema-41 PRAGMA integrity_check failed: {err}"),
        )
    })?;
    if ic != "ok" {
        return Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("post-Schema-41 PRAGMA integrity_check reported: {ic}"),
        ));
    }
    verify_41_post(conn)
        .map_err(|msg| MigrateError::simple(MigrateErrorCode::DatabaseInvalid, msg))?;
    Ok(migrated)
}

#[cfg(all(test, feature = "legacy-vec0-migrate"))]
fn run_migration_chain_for_test(
    db_path: &Path,
    backup_dir: &Path,
    target_version: u32,
) -> Result<MigrateChainOutcome, MigrateError> {
    let canonical_path = canonical_database_path(db_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;
    let mut maint_lock = crate::open::ExclusiveMaintenanceLock::acquire(&canonical_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;
    let res = run_migration_chain_with_policy_and_verifier_locked(
        &canonical_path,
        maint_lock.pending_lock_mut(),
        backup_dir,
        MigrateChainOptions { target_version, allow_current: false },
        MigrateCaller::Cli,
        None,
        crate::WalReplicationMode::Standard,
        |_| Ok(()),
    );
    maint_lock.cleanup_if_created();
    res.map(|(outcome, _)| outcome)
}

/// Ordered engine handlers matching `fathomdb_schema::UPGRADE_STEPS` 1:1.
pub(crate) const ENGINE_STEPS: &[EngineMigrationStep] = &[
    EngineMigrationStep {
        meta: &UPGRADE_STEPS[0],
        chain_preflight: noop_chain_preflight,
        pre_apply_check: noop_pre_apply_check,
        apply_pre_stamp: apply_38_pre_stamp,
        apply_post_stamp: apply_38_post_stamp,
        verify_post: noop_verify,
    },
    EngineMigrationStep {
        meta: &UPGRADE_STEPS[1],
        chain_preflight: noop_chain_preflight,
        pre_apply_check: noop_pre_apply_check,
        apply_pre_stamp: apply_39_pre_stamp,
        apply_post_stamp: noop_apply,
        verify_post: noop_verify,
    },
    EngineMigrationStep {
        meta: &UPGRADE_STEPS[2],
        chain_preflight: noop_chain_preflight,
        pre_apply_check: noop_pre_apply_check,
        apply_pre_stamp: noop_apply,
        apply_post_stamp: noop_apply,
        verify_post: verify_40_post,
    },
    EngineMigrationStep {
        meta: &UPGRADE_STEPS[3],
        chain_preflight: noop_chain_preflight,
        pre_apply_check: noop_pre_apply_check,
        apply_pre_stamp: apply_41_pre_stamp_hook,
        apply_post_stamp: noop_apply,
        verify_post: verify_41_post,
    },
    EngineMigrationStep {
        meta: &UPGRADE_STEPS[4],
        chain_preflight: noop_chain_preflight,
        pre_apply_check: noop_pre_apply_check,
        apply_pre_stamp: apply_42_pre_stamp,
        apply_post_stamp: apply_42_post_stamp,
        verify_post: verify_42_post,
    },
];

// ---------------------------------------------------------------------------
// Test-only per-step fault injection hook
// ---------------------------------------------------------------------------

#[cfg(any(test, feature = "migration-test-hooks"))]
type MigrateFaultHook = Box<dyn FnOnce() -> Result<(), String> + Send>;

#[cfg(any(test, feature = "migration-test-hooks"))]
static MIGRATE_BEFORE_VERSION_STAMP_HOOKS: Mutex<Vec<(PathBuf, u32, MigrateFaultHook)>> =
    Mutex::new(Vec::new());

/// Arm a path- and target-version-scoped fault hook fired inside Stage 5
/// immediately before `PRAGMA user_version = <target_version>`.
#[cfg(any(test, feature = "migration-test-hooks"))]
#[cfg_attr(not(feature = "operator"), allow(dead_code))]
pub fn arm_migrate_before_version_stamp_hook_for_test(
    db_path: impl AsRef<Path>,
    target_version: u32,
    hook: impl FnOnce() -> Result<(), String> + Send + 'static,
) {
    let target = canonical_database_path(db_path.as_ref())
        .unwrap_or_else(|_| db_path.as_ref().to_path_buf());
    let mut hooks = MIGRATE_BEFORE_VERSION_STAMP_HOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    hooks.retain(|(existing, ver, _)| existing != &target || *ver != target_version);
    hooks.push((target, target_version, Box::new(hook)));
}

#[cfg(any(test, feature = "migration-test-hooks"))]
fn fire_migrate_before_version_stamp_hook(
    canonical_path: &Path,
    target_version: u32,
) -> Result<(), String> {
    let hook = {
        let mut hooks = MIGRATE_BEFORE_VERSION_STAMP_HOOKS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        hooks
            .iter()
            .position(|(p, ver, _)| p == canonical_path && *ver == target_version)
            .map(|idx| hooks.remove(idx).2)
    };
    if let Some(hook) = hook {
        hook()?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Read-only migration plan (`fathomdb migrate --plan` / `--dry-run`).
///
/// Acquires the hardened `.lock` without initializing or mutating it, restores
/// `-shm` and removes `.lock` (if created) before returning, and never writes
/// to the database or requires `--backup-dir`.
#[cfg(feature = "operator")]
pub fn plan_migration_chain(db_path: impl AsRef<Path>) -> Result<MigratePlanReport, MigrateError> {
    let target_version = SCHEMA_VERSION;
    let canonical_path = canonical_database_path(db_path.as_ref())
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;
    validate_database_file(&canonical_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;

    let maint_lock = ExclusiveMaintenanceLock::acquire(&canonical_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;

    let result = (|| -> Result<MigratePlanReport, MigrateError> {
        validate_database_file(&canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        validate_sqlite_sidecars(&canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        reject_nonempty_journal(&canonical_path)?;
        configure_runtime_for_open().map_err(|err| {
            map_open_error_for_migrate(EngineOpenError::RuntimeConfiguration(err), target_version)
        })?;
        register_legacy_vec0_if_enabled();

        let shm_existed_before = shm_sidecar_exists(&canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        let preflight_res = run_stage2_readonly_preflights(
            &canonical_path,
            target_version,
            MigrateCaller::Cli,
            None,
            crate::WalReplicationMode::Standard,
        );
        if !shm_existed_before {
            cleanup_newly_created_shm(&canonical_path);
        }
        let stage2 = preflight_res?;

        let estimated_backup_bytes =
            std::fs::metadata(&canonical_path).map(|m| m.len()).unwrap_or(0);
        if stage2.seen_version == target_version {
            return Ok(MigratePlanReport {
                db_path: canonical_path.clone(),
                from_version: stage2.seen_version,
                to_version: target_version,
                already_current: true,
                steps: Vec::new(),
                preflight: stage2.preflight,
                projections_pending: false,
                estimated_backup_bytes,
                queued_erasure_requests: stage2.queued_erasure_requests,
            });
        }

        let chain = resolve_chain(stage2.seen_version, target_version)?;
        let projections_pending = chain.iter().any(|s| s.meta.needs_projection_rebuild);
        let steps = chain
            .iter()
            .map(|s| MigratePlanStep {
                from_version: s.meta.from_version,
                to_version: s.meta.to_version,
                step_id: s.meta.id,
                tier: s.meta.tier.as_str(),
                step_checksum_sha256: s.meta.step_checksum_sha256,
                needs_projection_rebuild: s.meta.needs_projection_rebuild,
            })
            .collect();

        Ok(MigratePlanReport {
            db_path: canonical_path.clone(),
            from_version: stage2.seen_version,
            to_version: target_version,
            already_current: false,
            steps,
            preflight: stage2.preflight,
            projections_pending,
            estimated_backup_bytes,
            queued_erasure_requests: stage2.queued_erasure_requests,
        })
    })();

    maint_lock.cleanup_if_created();
    result
}

/// Run the full 8-stage declarative migration chain against `db_path`,
/// invoking `post_verify` on the open RW connection after Stage 6 passes.
#[cfg(feature = "operator")]
pub(crate) fn run_migration_chain_with_verifier<V, T>(
    db_path: &Path,
    backup_dir: &Path,
    options: MigrateChainOptions,
    post_verify: V,
) -> Result<(MigrateChainOutcome, Option<T>), MigrateError>
where
    V: FnOnce(&Connection) -> Result<T, MigrateError>,
{
    run_migration_chain_with_policy_and_verifier(db_path, backup_dir, options, None, post_verify)
}

#[cfg(feature = "operator")]
fn run_migration_chain_with_policy_and_verifier<V, T>(
    db_path: &Path,
    backup_dir: &Path,
    options: MigrateChainOptions,
    requested_physical_erasure_policy: Option<crate::PhysicalErasurePolicy>,
    post_verify: V,
) -> Result<(MigrateChainOutcome, Option<T>), MigrateError>
where
    V: FnOnce(&Connection) -> Result<T, MigrateError>,
{
    let target_version = options.target_version;
    let canonical_path = canonical_database_path(db_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;
    validate_database_file(&canonical_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;

    // Stage 1: Acquire canonical `.lock -> .rlock` exclusively WITHOUT initializing/mutating `.lock`.
    let mut maint_lock = ExclusiveMaintenanceLock::acquire(&canonical_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;

    let result = run_migration_chain_with_policy_and_verifier_locked(
        &canonical_path,
        maint_lock.pending_lock_mut(),
        backup_dir,
        options,
        MigrateCaller::Cli,
        requested_physical_erasure_policy,
        crate::WalReplicationMode::Standard,
        post_verify,
    );
    match result {
        Ok((outcome, verified)) => {
            if outcome.already_current {
                maint_lock.cleanup_if_created();
            }
            Ok((outcome, verified))
        }
        Err(err) => {
            maint_lock.cleanup_if_created();
            Err(err)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_migration_chain_with_policy_and_verifier_locked<V, T>(
    canonical_path: &Path,
    pending_lock: &mut crate::open::PendingDatabaseLock,
    backup_dir: &Path,
    options: MigrateChainOptions,
    caller: MigrateCaller,
    requested_physical_erasure_policy: Option<crate::PhysicalErasurePolicy>,
    wal_replication_mode: crate::WalReplicationMode,
    post_verify: V,
) -> Result<(MigrateChainOutcome, Option<T>), MigrateError>
where
    V: FnOnce(&Connection) -> Result<T, MigrateError>,
{
    let target_version = options.target_version;

    // Run Stages 1–3 before initializing .lock so any refusal leaves .lock and pre-existing -shm untouched.
    let stage2_res = (|| -> Result<(Stage2Preflight, bool), MigrateError> {
        validate_database_file(canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        validate_sqlite_sidecars(canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        configure_runtime_for_open().map_err(|err| {
            map_open_error_for_migrate(EngineOpenError::RuntimeConfiguration(err), target_version)
        })?;
        register_legacy_vec0_if_enabled();
        recover_hot_journal_under_lock(canonical_path, target_version)?;

        let shm_existed_before = shm_sidecar_exists(canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        match run_stage2_readonly_preflights(
            canonical_path,
            target_version,
            caller,
            requested_physical_erasure_policy,
            wal_replication_mode,
        ) {
            Ok(stage2) => Ok((stage2, shm_existed_before)),
            Err(err) => {
                if !shm_existed_before {
                    cleanup_newly_created_shm(canonical_path);
                }
                Err(err)
            }
        }
    })();

    let (stage2, shm_existed_before) = stage2_res?;

    if stage2.seen_version == target_version {
        if !shm_existed_before {
            cleanup_newly_created_shm(canonical_path);
        }
        if options.allow_current {
            return Ok((
                MigrateChainOutcome {
                    already_current: true,
                    from_version: stage2.seen_version,
                    to_version: target_version,
                    db_path: canonical_path.to_path_buf(),
                    backup_path: None,
                    backup_sha256_path: None,
                    backup_sha256: None,
                    preflight: stage2.preflight,
                    completed_steps: Vec::new(),
                    projections_pending: false,
                    queued_erasure_requests: stage2.queued_erasure_requests,
                },
                None,
            ));
        }
        return Err(MigrateError {
            code: MigrateErrorCode::AlreadyCurrent,
            message: format!("database is already at Schema {}", stage2.seen_version),
            seen_version: Some(stage2.seen_version),
            preflight: Some(stage2.preflight),
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        });
    }

    let chain = match resolve_chain(stage2.seen_version, target_version) {
        Ok(chain) => chain,
        Err(err) => {
            if !shm_existed_before {
                cleanup_newly_created_shm(canonical_path);
            }
            return Err(err);
        }
    };

    // Stage 3: Validate --backup-dir (including parent-dir collision) before mutating DB/lock.
    let canon_backup_dir = match validate_and_prepare_backup_dir(backup_dir, canonical_path) {
        Ok(dir) => dir,
        Err(err) => {
            if !shm_existed_before {
                cleanup_newly_created_shm(canonical_path);
            }
            return Err(err);
        }
    };
    // We are entering the mutating WAL-truncate + free-space + backup phase;
    // keep the exclusive flock via `pending_lock`.

    let connection = open_hardened_rw_connection(canonical_path, target_version)?;
    if let Err(err) = checkpoint_truncate_quiescent(&connection, canonical_path, target_version) {
        drop(connection);
        return Err(err);
    }

    // Post-truncate free-space preflight (hard refusal on insufficient space).
    if let Err(err) = check_post_truncate_free_space(canonical_path, &canon_backup_dir) {
        drop(connection);
        return Err(err);
    }

    pending_lock
        .initialize_in_place()
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;

    // Stage 4: Single atomic streaming pre-chain backup + SHA-256 receipt.
    let (backup_path, backup_sha256_path, backup_sha256) =
        write_verified_backup_atomic(canonical_path, &canon_backup_dir, stage2.seen_version)?;

    // Stage 5: Per-step atomic BEGIN IMMEDIATE execution loop.
    let mut ctx = MigrationContext {
        backup_sha256: backup_sha256.clone(),
        buffered_pre40_rows: Vec::new(),
        projections_pending: false,
    };
    let mut completed_steps: Vec<MigrateStepRecord> = Vec::with_capacity(chain.len());

    for step in chain {
        if let Err(mut err) = (step.pre_apply_check)(&connection) {
            drop(connection);
            err.seen_version = Some(stage2.seen_version);
            err.preflight = Some(stage2.preflight);
            err.backup_path = Some(backup_path);
            err.backup_sha256 = Some(backup_sha256);
            err.completed_steps = completed_steps;
            err.failed_step = Some(step.meta.id.to_string());
            return Err(err);
        }

        let step_started = Instant::now();
        if let Err(err) = connection.execute_batch("BEGIN IMMEDIATE") {
            drop(connection);
            return Err(MigrateError {
                code: MigrateErrorCode::RollbackFailedOrDdlAborted,
                message: format!(
                    "failed to begin Schema {} ({}) migration transaction: {err}",
                    step.meta.to_version, step.meta.id
                ),
                seen_version: Some(stage2.seen_version),
                preflight: Some(stage2.preflight),
                backup_path: Some(backup_path),
                backup_sha256: Some(backup_sha256),
                completed_steps,
                failed_step: Some(step.meta.id.to_string()),
            });
        }

        let step_res: Result<MigrateStepRecord, String> = (|| {
            if !step.meta.sql.is_empty() {
                connection.execute_batch(step.meta.sql).map_err(|err| {
                    format!(
                        "Schema {} ({}) DDL batch failed: {err}",
                        step.meta.to_version, step.meta.id
                    )
                })?;
            }
            (step.apply_pre_stamp)(&connection, &mut ctx)?;
            #[cfg(any(test, feature = "migration-test-hooks"))]
            fire_migrate_before_version_stamp_hook(canonical_path, step.meta.to_version)?;
            connection.pragma_update(None, "user_version", step.meta.to_version).map_err(
                |err| {
                    format!("failed to stamp PRAGMA user_version = {}: {err}", step.meta.to_version)
                },
            )?;
            (step.apply_post_stamp)(&connection, &mut ctx)?;

            let elapsed_ms = u64::try_from(step_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let record = MigrateStepRecord {
                from_version: step.meta.from_version,
                to_version: step.meta.to_version,
                step_id: step.meta.id.to_string(),
                step_checksum_sha256: step.meta.step_checksum_sha256.to_string(),
                duration_ms: elapsed_ms,
                applied_at_ms: now_unix_ms(),
            };
            if step.meta.needs_projection_rebuild {
                ctx.projections_pending = true;
            }
            if step.meta.to_version < 40 {
                persist_pending_pre40_step(&connection, &record, &ctx.backup_sha256)?;
                ctx.buffered_pre40_rows.push(record.clone());
            } else {
                drain_pending_pre40_steps(&connection)?;
                for prior in &ctx.buffered_pre40_rows {
                    insert_offline_ledger_row_if_absent(&connection, prior, &ctx.backup_sha256)?;
                }
                ctx.buffered_pre40_rows.clear();
                insert_offline_ledger_row(&connection, &record, &ctx.backup_sha256)?;
            }
            Ok(record)
        })();

        match step_res {
            Ok(record) => {
                if let Err(err) = connection.execute_batch("COMMIT") {
                    let _ = connection.execute_batch("ROLLBACK");
                    let _ = connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
                    });
                    drop(connection);
                    return Err(MigrateError {
                        code: MigrateErrorCode::RollbackFailedOrDdlAborted,
                        message: format!(
                            "Schema {} ({}) COMMIT failed and was rolled back: {err}",
                            step.meta.to_version, step.meta.id
                        ),
                        seen_version: Some(stage2.seen_version),
                        preflight: Some(stage2.preflight),
                        backup_path: Some(backup_path),
                        backup_sha256: Some(backup_sha256),
                        completed_steps,
                        failed_step: Some(step.meta.id.to_string()),
                    });
                }
                completed_steps.push(record);
            }
            Err(message) => {
                let _ = connection.execute_batch("ROLLBACK");
                let _ = connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
                });
                drop(connection);
                return Err(MigrateError {
                    code: MigrateErrorCode::RollbackFailedOrDdlAborted,
                    message,
                    seen_version: Some(stage2.seen_version),
                    preflight: Some(stage2.preflight),
                    backup_path: Some(backup_path),
                    backup_sha256: Some(backup_sha256),
                    completed_steps,
                    failed_step: Some(step.meta.id.to_string()),
                });
            }
        }
    }

    // Finding 8: when zero erasures are owed and the only residual FTS state is
    // normal-write `phase == "dirty"` (`retained-terms`), sanitize FTS5 cleanly
    // under the exclusive migration lock (post-backup) so upgraded stores land
    // with `phase == "clean"` and pass `doctor check-integrity --full`.
    if physical_erasure::has_dirty_fts_only(&connection).map_err(|_| MigrateError {
        code: MigrateErrorCode::DatabaseInvalid,
        message: "failed to inspect FTS sanitation state after schema upgrade".to_string(),
        seen_version: Some(target_version),
        preflight: Some(stage2.preflight),
        backup_path: Some(backup_path.clone()),
        backup_sha256: Some(backup_sha256.clone()),
        completed_steps: completed_steps.clone(),
        failed_step: None,
    })? {
        physical_erasure::sanitize_dirty_fts_for_migration(&connection).map_err(|_| {
            MigrateError {
                code: MigrateErrorCode::DatabaseInvalid,
                message: "failed to sanitize dirty FTS5 retained terms during migration"
                    .to_string(),
                seen_version: Some(target_version),
                preflight: Some(stage2.preflight),
                backup_path: Some(backup_path.clone()),
                backup_sha256: Some(backup_sha256.clone()),
                completed_steps: completed_steps.clone(),
                failed_step: None,
            }
        })?;
    }

    // Stage 6: Post-chain WAL truncation, PRAGMA foreign_key_check, and schema invariants.
    if let Err(mut err) = checkpoint_truncate_quiescent(&connection, canonical_path, target_version)
    {
        drop(connection);
        err.seen_version = Some(stage2.seen_version);
        err.preflight = Some(stage2.preflight);
        err.backup_path = Some(backup_path);
        err.backup_sha256 = Some(backup_sha256);
        err.completed_steps = completed_steps;
        return Err(err);
    }
    check_foreign_key_violations(
        &connection,
        target_version,
        stage2.preflight,
        &backup_path,
        &backup_sha256,
        &completed_steps,
    )?;
    validate_schema_invariants(&connection, target_version).map_err(|err| MigrateError {
        code: MigrateErrorCode::DatabaseInvalid,
        message: format!("post-upgrade Schema {target_version} invariants failed: {err}"),
        seen_version: Some(target_version),
        preflight: Some(stage2.preflight),
        backup_path: Some(backup_path.clone()),
        backup_sha256: Some(backup_sha256.clone()),
        completed_steps: completed_steps.clone(),
        failed_step: None,
    })?;
    projection_generation::current_generation(&connection).map_err(|err| MigrateError {
        code: MigrateErrorCode::DatabaseInvalid,
        message: format!(
            "post-upgrade Schema {target_version} projection generation validation failed: {err}"
        ),
        seen_version: Some(target_version),
        preflight: Some(stage2.preflight),
        backup_path: Some(backup_path.clone()),
        backup_sha256: Some(backup_sha256.clone()),
        completed_steps: completed_steps.clone(),
        failed_step: None,
    })?;
    if let Some(last_step) = chain.last() {
        (last_step.verify_post)(&connection).map_err(|message| MigrateError {
            code: MigrateErrorCode::DatabaseInvalid,
            message,
            seen_version: Some(target_version),
            preflight: Some(stage2.preflight),
            backup_path: Some(backup_path.clone()),
            backup_sha256: Some(backup_sha256.clone()),
            completed_steps: completed_steps.clone(),
            failed_step: None,
        })?;
    }

    // Stage 7: Caller-supplied integrity verifier on open connection.
    let verified = post_verify(&connection).map_err(|mut err| {
        if err.backup_path.is_none() {
            err.backup_path = Some(backup_path.clone());
        }
        if err.backup_sha256.is_none() {
            err.backup_sha256 = Some(backup_sha256.clone());
        }
        if err.completed_steps.is_empty() {
            err.completed_steps = completed_steps.clone();
        }
        err
    })?;

    drop(connection);

    if target_version == SCHEMA_VERSION {
        admit_current_database(canonical_path).map_err(|err| MigrateError {
            code: MigrateErrorCode::DatabaseInvalid,
            message: format!("post-upgrade Schema {target_version} admission failed: {err}"),
            seen_version: Some(target_version),
            preflight: Some(stage2.preflight),
            backup_path: Some(backup_path.clone()),
            backup_sha256: Some(backup_sha256.clone()),
            completed_steps: completed_steps.clone(),
            failed_step: None,
        })?;
    }

    Ok((
        MigrateChainOutcome {
            already_current: false,
            from_version: stage2.seen_version,
            to_version: target_version,
            db_path: canonical_path.to_path_buf(),
            backup_path: Some(backup_path),
            backup_sha256_path: Some(backup_sha256_path),
            backup_sha256: Some(backup_sha256),
            preflight: stage2.preflight,
            completed_steps,
            projections_pending: ctx.projections_pending,
            queued_erasure_requests: stage2.queued_erasure_requests,
        },
        Some(verified),
    ))
}

/// Un-gated SDK opt-in migration entry point (`HITL-1`).
///
/// Runs the full 8-stage `MigrationChainRunner` to `SCHEMA_VERSION` with
/// `allow_current = true` and `PRAGMA integrity_check` verification while
/// holding the caller's `PendingDatabaseLock` (zero lock gap before `Engine::open`).
pub(crate) fn run_sdk_opt_in_migration_locked(
    canonical_db_path: &Path,
    pending_lock: &mut crate::open::PendingDatabaseLock,
    backup_dir: &Path,
    requested_physical_erasure_policy: Option<crate::PhysicalErasurePolicy>,
    wal_replication_mode: crate::WalReplicationMode,
) -> Result<MigrateChainOutcome, MigrateError> {
    let (outcome, _) = run_migration_chain_with_policy_and_verifier_locked(
        canonical_db_path,
        pending_lock,
        backup_dir,
        MigrateChainOptions { target_version: SCHEMA_VERSION, allow_current: true },
        MigrateCaller::SdkOptIn,
        requested_physical_erasure_policy,
        wal_replication_mode,
        |conn| {
            let mut stmt = conn.prepare("PRAGMA integrity_check").map_err(|err| {
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("post-upgrade PRAGMA integrity_check failed: {err}"),
                )
            })?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|err| {
                    MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        format!("post-upgrade PRAGMA integrity_check failed: {err}"),
                    )
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|err| {
                    MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        format!("post-upgrade PRAGMA integrity_check failed: {err}"),
                    )
                })?;
            if rows.len() != 1 || rows[0] != "ok" {
                return Err(MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("post-upgrade PRAGMA integrity_check reported issues: {rows:?}"),
                ));
            }
            check_no_unfinished_erasures(conn, SCHEMA_VERSION)?;
            Ok(())
        },
    )?;
    Ok(outcome)
}

/// Verified rollback helper (`fathomdb migrate --restore <backup.sqlite> <db-path>`).
///
/// Acquires the hardened `.lock`, verifies `<backup.sqlite>` against its
/// companion `<backup.sqlite>.sha256` receipt, unlinks stale `-wal`/`-shm`/`-journal`
/// sidecars, streams `<backup.sqlite>` into `<db>.restore.part` -> `fsync` ->
/// atomic rename over `<db>`, `fsync`s the parent directory, and validates
/// `PRAGMA integrity_check == "ok"` read-only.
#[cfg(feature = "operator")]
pub fn restore_migration_backup(
    db_path: impl AsRef<Path>,
    backup_sqlite: impl AsRef<Path>,
) -> Result<RestoreBackupReport, MigrateError> {
    let canonical_db = canonical_database_path(db_path.as_ref())
        .map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?;
    let backup_path = backup_sqlite.as_ref().canonicalize().map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("backup file '{}' is not accessible: {err}", backup_sqlite.as_ref().display()),
        )
    })?;
    if !backup_path.is_file() {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("backup path '{}' is not a regular file", backup_path.display()),
        ));
    }
    if backup_path == canonical_db {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            "backup file must not equal the target database path",
        ));
    }

    let mut sha_os = backup_path.as_os_str().to_os_string();
    sha_os.push(".sha256");
    let sha_path = PathBuf::from(sha_os);
    const MAX_SHA256_RECEIPT_BYTES: u64 = 16 * 1024;
    let receipt_text = (|| -> Result<String, MigrateError> {
        let sha_file = open_regular_file_nofollow(&sha_path, false, false).map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!("missing or unreadable SHA-256 receipt '{}': {err}", sha_path.display()),
            )
        })?;
        let mut buf = Vec::new();
        sha_file.take(MAX_SHA256_RECEIPT_BYTES + 1).read_to_end(&mut buf).map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!("failed to read SHA-256 receipt '{}': {err}", sha_path.display()),
            )
        })?;
        if buf.len() as u64 > MAX_SHA256_RECEIPT_BYTES {
            return Err(MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!(
                    "SHA-256 receipt '{}' exceeds {} bytes",
                    sha_path.display(),
                    MAX_SHA256_RECEIPT_BYTES
                ),
            ));
        }
        String::from_utf8(buf).map_err(|_| {
            MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!("SHA-256 receipt '{}' is not valid UTF-8", sha_path.display()),
            )
        })
    })()?;
    let expected_sha = receipt_text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if expected_sha.len() != 64 || !expected_sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("malformed SHA-256 receipt '{}'", sha_path.display()),
        ));
    }
    let actual_sha = sha256_path(&backup_path).map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("failed to hash backup '{}': {err}", backup_path.display()),
        )
    })?;
    if actual_sha != expected_sha {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!(
                "backup SHA-256 mismatch (receipt={expected_sha}, actual={actual_sha}); refusing restore"
            ),
        ));
    }

    let maint_lock = ExclusiveMaintenanceLock::acquire(&canonical_db)
        .map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?;

    let mut part_os = canonical_db.as_os_str().to_os_string();
    part_os.push(".restore.part");
    let part_path = PathBuf::from(part_os);
    let _ = std::fs::remove_file(&part_path);

    let stage_and_verify = (|| -> Result<u32, MigrateError> {
        let copy_res: std::io::Result<()> = (|| {
            let mut src = open_regular_file_nofollow(&backup_path, false, false)?;
            let mut dst = open_regular_file_nofollow(&part_path, true, true)?;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n])?;
            }
            dst.sync_all()?;
            Ok(())
        })();
        if let Err(err) = copy_res {
            return Err(MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("failed to stage restored database '{}': {err}", part_path.display()),
            ));
        }

        configure_runtime_for_open().map_err(|err| {
            map_open_error_for_migrate(EngineOpenError::RuntimeConfiguration(err), SCHEMA_VERSION)
        })?;
        register_legacy_vec0_if_enabled();

        let ro = Connection::open_with_flags(
            immutable_uri(&part_path),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("staged backup failed to open read-only: {err}"),
            )
        })?;
        let integrity: String =
            ro.query_row("PRAGMA integrity_check", [], |row| row.get(0)).map_err(|err| {
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("staged backup integrity_check failed: {err}"),
                )
            })?;
        if integrity != "ok" {
            return Err(MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("staged backup integrity_check reported: {integrity}"),
            ));
        }
        let restored_schema_version: u32 =
            ro.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(|err| {
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("could not read staged backup user_version: {err}"),
                )
            })?;
        if restored_schema_version == 0 {
            return Err(MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                "staged backup has user_version 0 (not a valid FathomDB database)",
            ));
        }
        Ok(restored_schema_version)
    })();

    let restored_schema_version = match stage_and_verify {
        Ok(ver) => ver,
        Err(err) => {
            let _ = std::fs::remove_file(&part_path);
            maint_lock.cleanup_if_created();
            return Err(err);
        }
    };

    let _initialized_lock =
        maint_lock.initialize().map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?;

    // Unlink stale sidecars under `.lock` BEFORE atomically renaming the verified
    // backup over `canonical_db` so a crash after rename can never replay a stale
    // `-wal` or `-journal` against the restored database file.
    let mut removed_sidecars = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = sidecar_path(&canonical_db, suffix);
        if std::fs::symlink_metadata(&sidecar).is_ok() {
            std::fs::remove_file(&sidecar).map_err(|err| {
                let _ = std::fs::remove_file(&part_path);
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("failed to remove stale sidecar '{}': {err}", sidecar.display()),
                )
            })?;
            removed_sidecars.push(suffix.to_string());
        }
    }

    std::fs::rename(&part_path, &canonical_db).map_err(|err| {
        let _ = std::fs::remove_file(&part_path);
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("failed to atomically replace database '{}': {err}", canonical_db.display()),
        )
    })?;

    #[cfg(unix)]
    if let Some(parent) = canonical_db.parent() {
        if let Ok(dir_handle) = File::open(parent) {
            let _ = dir_handle.sync_all();
        }
    }

    Ok(RestoreBackupReport {
        db_path: canonical_db,
        backup_path,
        backup_sha256: actual_sha,
        restored_schema_version,
        removed_sidecars,
    })
}

/// Read-only inspection of `_fathomdb_schema_migrations` (`fathomdb doctor migration-history`).
#[cfg(feature = "operator")]
pub fn read_migration_history(
    db_path: impl AsRef<Path>,
) -> Result<(u32, Vec<MigrationHistoryRow>), MigrateError> {
    let canonical_db = canonical_database_path(db_path.as_ref())
        .map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?;
    validate_database_file(&canonical_db)
        .map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?;
    validate_sqlite_sidecars(&canonical_db)
        .map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?;
    configure_runtime_for_open().map_err(|err| {
        map_open_error_for_migrate(EngineOpenError::RuntimeConfiguration(err), SCHEMA_VERSION)
    })?;
    register_legacy_vec0_if_enabled();

    // Acquire shared `<db>.rlock` (blocking offline exclusive ops, coexisting with live
    // writers) or enter gated `0555` RO-dir `immutable=1` fallback strictly under Spike A `A6`
    // preconditions (retaining BOTH shared `.lock` and `.rlock` across the read — `P1-2`).
    // Declared `_shared_lock_file` first so reverse-order drop releases `.rlock` then `.lock`.
    let (mut _shared_lock_file, _rlock_file, mut immutable) =
        match acquire_rlock_shared(&canonical_db)
            .map_err(|err| map_open_error_for_migrate(err, SCHEMA_VERSION))?
        {
            ReadOnlyLockAcquisition::Shared(file) => (None, Some(file), false),
            ReadOnlyLockAcquisition::ImmutableRoDir { shared_lock } => (shared_lock, None, true),
        };

    let open_immutable = || {
        Connection::open_with_flags(
            immutable_uri(&canonical_db),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
    };
    let ro = if immutable {
        open_immutable().map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("failed to open database read-only for migration-history: {err}"),
            )
        })?
    } else {
        match Connection::open_with_flags(
            read_only_sqlite_uri(&canonical_db),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        ) {
            Ok(conn) => {
                let _ = conn.busy_timeout(std::time::Duration::from_millis(5_000));
                match conn.query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0)) {
                    Ok(_) => conn,
                    Err(err)
                        if is_ro_dir_sqlite_open_error(&err)
                            && is_parent_dir_or_rlock_readonly(&canonical_db) =>
                    {
                        drop(conn);
                        _shared_lock_file = check_ro_dir_immutable_preconditions(&canonical_db)
                            .map_err(|e| map_open_error_for_migrate(e, SCHEMA_VERSION))?;
                        immutable = true;
                        open_immutable().map_err(|e| {
                            MigrateError::simple(
                                MigrateErrorCode::DatabaseInvalid,
                                format!(
                                    "failed to open database read-only for migration-history: {e}"
                                ),
                            )
                        })?
                    }
                    Err(err) => {
                        return Err(MigrateError::simple(
                            MigrateErrorCode::DatabaseInvalid,
                            format!(
                                "failed to probe database read-only for migration-history: {err}"
                            ),
                        ));
                    }
                }
            }
            Err(err)
                if is_ro_dir_sqlite_open_error(&err)
                    && is_parent_dir_or_rlock_readonly(&canonical_db) =>
            {
                _shared_lock_file = check_ro_dir_immutable_preconditions(&canonical_db)
                    .map_err(|e| map_open_error_for_migrate(e, SCHEMA_VERSION))?;
                immutable = true;
                open_immutable().map_err(|e| {
                    MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        format!("failed to open database read-only for migration-history: {e}"),
                    )
                })?
            }
            Err(err) => {
                return Err(MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("failed to open database read-only for migration-history: {err}"),
                ));
            }
        }
    };
    let _ = immutable;
    let _ = ro.pragma_update(None, "query_only", "ON");
    // `P2-02`: Pin a single consistent SQLite read snapshot across `user_version`,
    // `sqlite_master`, and `_fathomdb_schema_migrations`.
    let tx = rusqlite::Transaction::new_unchecked(&ro, rusqlite::TransactionBehavior::Deferred)
        .map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("failed to start read snapshot for migration-history: {err}"),
            )
        })?;
    let uv: u32 = tx.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("failed to read PRAGMA user_version: {err}"),
        )
    })?;
    let has_table: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='_fathomdb_schema_migrations')",
            [],
            |row| row.get(0),
        )
        .map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("failed to inspect sqlite_master: {err}"),
            )
        })?;
    if !has_table {
        let _ = tx.commit();
        return Ok((uv, Vec::new()));
    }
    let rows = {
        let mut stmt = tx
            .prepare(
                "SELECT to_version, from_version, step_id, step_checksum_sha256,
                        applied_at_ms, fathomdb_version, backup_sha256, duration_ms, mode
                 FROM _fathomdb_schema_migrations
                 ORDER BY to_version ASC",
            )
            .map_err(|err| {
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("failed to query _fathomdb_schema_migrations: {err}"),
                )
            })?;
        let collected = stmt
            .query_map([], |row| {
                let duration_i64: i64 = row.get(7)?;
                Ok(MigrationHistoryRow {
                    to_version: row.get(0)?,
                    from_version: row.get(1)?,
                    step_id: row.get(2)?,
                    step_checksum_sha256: row.get(3)?,
                    applied_at_ms: row.get(4)?,
                    fathomdb_version: row.get(5)?,
                    backup_sha256: row.get(6)?,
                    duration_ms: u64::try_from(duration_i64).unwrap_or(0),
                    mode: row.get(8)?,
                })
            })
            .map_err(|err| {
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("failed to read _fathomdb_schema_migrations rows: {err}"),
                )
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|err| {
                MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("failed to decode _fathomdb_schema_migrations rows: {err}"),
                )
            })?;
        collected
    };
    let _ = tx.commit();
    Ok((uv, rows))
}

// ---------------------------------------------------------------------------
// Internal stage helpers
// ---------------------------------------------------------------------------

struct Stage2Preflight {
    seen_version: u32,
    preflight: MigratePreflightReport,
    queued_erasure_requests: u64,
}

fn resolve_chain(
    seen_version: u32,
    target_version: u32,
) -> Result<&'static [EngineMigrationStep], MigrateError> {
    if seen_version < FLOOR_SCHEMA_VERSION || seen_version > target_version {
        return Err(MigrateError {
            code: MigrateErrorCode::UnsupportedVersion,
            message: format!(
                "offline migrate supports Schema {FLOOR_SCHEMA_VERSION}..={target_version}; found user_version {seen_version}"
            ),
            seen_version: Some(seen_version),
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        });
    }
    let start_idx = ENGINE_STEPS
        .iter()
        .position(|s| s.meta.from_version == seen_version)
        .ok_or_else(|| MigrateError {
            code: MigrateErrorCode::UnsupportedVersion,
            message: format!("no migration step starts at Schema {seen_version}"),
            seen_version: Some(seen_version),
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        })?;
    let end_idx = ENGINE_STEPS
        .iter()
        .position(|s| s.meta.to_version == target_version)
        .ok_or_else(|| MigrateError {
            code: MigrateErrorCode::UnsupportedVersion,
            message: format!("no migration step ends at Schema {target_version}"),
            seen_version: Some(seen_version),
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        })?;
    if start_idx > end_idx {
        return Err(MigrateError {
            code: MigrateErrorCode::UnsupportedVersion,
            message: format!(
                "offline migrate is forward-only; cannot migrate Schema {seen_version} -> {target_version}"
            ),
            seen_version: Some(seen_version),
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        });
    }
    Ok(&ENGINE_STEPS[start_idx..=end_idx])
}

fn run_stage2_readonly_preflights(
    canonical_path: &Path,
    target_version: u32,
    caller: MigrateCaller,
    requested_physical_erasure_policy: Option<crate::PhysicalErasurePolicy>,
    wal_replication_mode: crate::WalReplicationMode,
) -> Result<Stage2Preflight, MigrateError> {
    // Refuse malformed or short non-empty WAL sidecar first.
    let wal_header = classify_wal_sidecar(canonical_path)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;
    let malformed_wal = matches!(wal_header, WalSidecarHeader::Malformed { .. });
    let wal_short_nonempty = match std::fs::symlink_metadata(sidecar_path(canonical_path, "-wal")) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() {
                return Err(MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    "database WAL sidecar must be a regular file",
                ));
            }
            metadata.len() > 0 && metadata.len() < 32
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            return Err(MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                "database WAL sidecar is not accessible",
            ));
        }
    };
    if malformed_wal || wal_short_nonempty {
        return Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "malformed WAL sidecar blocks migration; run `fathomdb recover` first",
        ));
    }

    // `P1-1` / `P1-3` / `P2-05`: Use `immutable=1` when `-shm` is absent and `-wal` is
    // absent/0-byte (zero `-shm` creation). Otherwise probe header + committed WAL
    // `user_version` via SQLite's `SQLITE_FCNTL_FILE_POINTER` `xRead(0..100)` first so
    // non-current / `SdkOptIn`-refused WAL stores are rejected BEFORE any `mode=ro` open
    // creates or touches `-shm`.
    let use_immutable = has_no_shm_and_empty_wal(canonical_path);
    if !use_immutable {
        let main_uv = read_sqlite_header_user_version(canonical_path)
            .map_err(|err| map_open_error_for_migrate(err, target_version))?;
        let effective_uv = read_committed_wal_user_version(canonical_path).unwrap_or(main_uv);
        if effective_uv != target_version {
            check_legacy_vec0_migrate_policy(
                caller,
                effective_uv,
                target_version,
                cfg!(feature = "legacy-vec0-migrate"),
            )?;
            let _ = resolve_chain(effective_uv, target_version)?;
        }
    }

    // Read-only snapshot for strict schema admission, erasure debt, and edge preflight.
    let uri = if use_immutable {
        immutable_uri(canonical_path)
    } else {
        read_only_sqlite_uri(canonical_path)
    };
    let ro = Connection::open_with_flags(
        uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(
                error,
                if use_immutable { OpenStage::HeaderProbe } else { OpenStage::WalReplay },
            ),
            target_version,
        )
    })?;
    ro.pragma_update(None, "query_only", "ON").map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(error, OpenStage::SchemaProbe),
            target_version,
        )
    })?;
    probe_database_header(&ro).map_err(|err| map_open_error_for_migrate(err, target_version))?;
    probe_open_integrity(&ro).map_err(|err| map_open_error_for_migrate(err, target_version))?;
    reject_legacy_shape(&ro).map_err(|err| map_open_error_for_migrate(err, target_version))?;

    let seen = ro.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0)).map_err(
        |error| {
            map_open_error_for_migrate(
                map_open_sqlite_error(error, OpenStage::SchemaProbe),
                target_version,
            )
        },
    )?;

    let check_policy = || -> Result<(), MigrateError> {
        if seen >= 36 {
            let needs_policy_check = requested_physical_erasure_policy.is_some()
                || wal_replication_mode == crate::WalReplicationMode::ExternalLitestream;
            if needs_policy_check {
                let effective = erasure_maintenance::read_policy(&ro).map_err(|_| {
                    MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        "physical erasure policy row is missing or corrupt",
                    )
                })?;
                if let Some(requested_policy) = requested_physical_erasure_policy {
                    if requested_policy != effective {
                        return Err(MigrateError::simple(
                            MigrateErrorCode::DatabaseInvalid,
                            "PHYSICAL_ERASURE_POLICY_MISMATCH: requested physical_erasure_policy does not match database policy",
                        ));
                    }
                }
                if wal_replication_mode == crate::WalReplicationMode::ExternalLitestream
                    && effective != crate::PhysicalErasurePolicy::ExplicitMaintenance
                {
                    return Err(MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        "EXTERNAL_LITESTREAM_REQUIRES_EXPLICIT_MAINTENANCE: wal_replication_mode=external_litestream requires persisted physical_erasure_policy=explicit_maintenance",
                    ));
                }
            }
        }
        Ok(())
    };

    if seen == target_version {
        check_policy()?;
        let queued = count_queued_erasure_requests(&ro).unwrap_or(0);
        return Ok(Stage2Preflight {
            seen_version: seen,
            preflight: MigratePreflightReport {
                dangling_edge_endpoints: 0,
                superseded_edge_endpoints: 0,
            },
            queued_erasure_requests: queued,
        });
    }

    check_legacy_vec0_migrate_policy(
        caller,
        seen,
        target_version,
        cfg!(feature = "legacy-vec0-migrate"),
    )?;

    let chain = resolve_chain(seen, target_version)?;

    check_policy()?;

    validate_schema_invariants(&ro, seen)
        .map_err(|err| map_open_error_for_migrate(err, target_version))?;
    projection_generation::current_generation(&ro).map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            format!("pre-upgrade Schema {seen} projection generation validation failed: {err}"),
        )
    })?;

    // Global fail-closed erasure debt check (HITL-3: preserves phase='queued').
    let queued_erasure_requests = check_no_unfinished_erasures(&ro, seen)?;

    // Global edge-endpoint parity preflight (matching Stage 7 collect_operator_edge_endpoint_findings).
    let preflight = count_edge_endpoint_preflight(&ro, seen)?;
    if preflight.dangling_edge_endpoints > 0 {
        return Err(MigrateError {
            code: MigrateErrorCode::DanglingEdges,
            message: format!(
                "refusing upgrade: found {} genuinely dangling active edge endpoint(s) (and {} superseded-only endpoint(s)); resolve dangling edges before migrating to Schema {target_version}",
                preflight.dangling_edge_endpoints, preflight.superseded_edge_endpoints
            ),
            seen_version: Some(seen),
            preflight: Some(preflight),
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        });
    }

    for step in chain {
        (step.chain_preflight)(&ro, seen)?;
    }

    Ok(Stage2Preflight { seen_version: seen, preflight, queued_erasure_requests })
}

fn count_queued_erasure_requests(conn: &Connection) -> rusqlite::Result<u64> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM _fathomdb_erasure_requests WHERE phase = 'queued'",
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(count).unwrap_or(0))
}

fn check_no_unfinished_erasures(conn: &Connection, from_version: u32) -> Result<u64, MigrateError> {
    let pending_closures = dependency_closure::pending_physical_closures(conn).map_err(|_| {
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "could not inspect pending physical dependency closures",
        )
    })?;
    let physical_debt_count = physical_erasure::count_active_physical_debt(conn).map_err(|_| {
        MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "could not inspect physical erasure diagnostics",
        )
    })?;
    // HITL-3: unadmitted `phase = 'queued'` explicit-maintenance requests are
    // preserved intact across migration; only in-progress phases refuse upgrade.
    let active_requests: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_erasure_requests \
             WHERE phase IN ('executing', 'sanitizing', 'finalizing')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                "could not inspect _fathomdb_erasure_requests",
            )
        })?;
    let pending_redactions: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM operational_mutations WHERE collection_name = ?1",
            [erasure::ERASURE_PENDING_REDACTION_COLLECTION],
            |row| row.get(0),
        )
        .map_err(|_| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                "could not inspect telemetry redaction obligations",
            )
        })?;

    if !pending_closures.is_empty()
        || physical_debt_count > 0
        || active_requests > 0
        || pending_redactions > 0
    {
        return Err(MigrateError {
            code: MigrateErrorCode::PendingErasure,
            message: format!(
                "refusing upgrade with unfinished erasure obligations (pending_closures={}, physical_debt={}, active_requests={}, pending_redactions={}); complete activated physical debt using the source release's `fathomdb recover --accept-data-loss --complete-erasures` (this recovery path bypasses `physical_admission` size ceilings, so it succeeds even on stores that previously hit pre-0.8.36 metadata/row caps; unadmitted `phase='queued'` requests are preserved automatically across `migrate`; attach the original telemetry sink on the source Engine for redaction debt) before running `migrate`",
                pending_closures.len(),
                physical_debt_count,
                active_requests,
                pending_redactions
            ),
            seen_version: Some(from_version),
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        });
    }
    Ok(count_queued_erasure_requests(conn).unwrap_or(0))
}

/// Edge-endpoint parity preflight matching Stage 7 `collect_operator_edge_endpoint_findings`:
/// Stage-7-exact edge-endpoint parity: matches `collect_operator_edge_endpoint_findings`
/// (`data_plane_integrity.rs`). Admits either a current active node (`superseded_at IS NULL
/// AND state = 'active'`) OR a genuine historical superseded-only active node (no
/// `superseded_at IS NULL` row and at least one `superseded_at IS NOT NULL AND state = 'active'`
/// row), scoped by `n.scope = ep.scope` for `seen_version >= 38`.
fn count_edge_endpoint_preflight(
    conn: &Connection,
    seen_version: u32,
) -> Result<MigratePreflightReport, MigrateError> {
    let sql = if seen_version >= 38 {
        "SELECT
            COALESCE(SUM(CASE
                WHEN NOT (
                    EXISTS (
                        SELECT 1 FROM canonical_nodes n
                        WHERE n.logical_id = ep.endpoint_id
                          AND n.scope = ep.scope
                          AND n.superseded_at IS NULL
                          AND n.state = 'active'
                    )
                    OR (
                        NOT EXISTS (
                            SELECT 1 FROM canonical_nodes n
                            WHERE n.logical_id = ep.endpoint_id
                              AND n.scope = ep.scope
                              AND n.superseded_at IS NULL
                        )
                        AND EXISTS (
                            SELECT 1 FROM canonical_nodes n
                            WHERE n.logical_id = ep.endpoint_id
                              AND n.scope = ep.scope
                              AND n.superseded_at IS NOT NULL
                              AND n.state = 'active'
                        )
                    )
                ) THEN 1 ELSE 0
            END), 0) AS dangling_count,
            COALESCE(SUM(CASE
                WHEN NOT EXISTS (
                    SELECT 1 FROM canonical_nodes n
                    WHERE n.logical_id = ep.endpoint_id
                      AND n.scope = ep.scope
                      AND n.superseded_at IS NULL
                ) AND EXISTS (
                    SELECT 1 FROM canonical_nodes n
                    WHERE n.logical_id = ep.endpoint_id
                      AND n.scope = ep.scope
                      AND n.superseded_at IS NOT NULL
                      AND n.state = 'active'
                ) THEN 1 ELSE 0
            END), 0) AS superseded_count
         FROM (
            SELECT from_id AS endpoint_id, scope FROM canonical_edges WHERE superseded_at IS NULL
            UNION ALL
            SELECT to_id AS endpoint_id, scope FROM canonical_edges WHERE superseded_at IS NULL
         ) ep"
    } else {
        "SELECT
            COALESCE(SUM(CASE
                WHEN NOT (
                    EXISTS (
                        SELECT 1 FROM canonical_nodes n
                        WHERE n.logical_id = ep.endpoint_id
                          AND n.superseded_at IS NULL
                          AND n.state = 'active'
                    )
                    OR (
                        NOT EXISTS (
                            SELECT 1 FROM canonical_nodes n
                            WHERE n.logical_id = ep.endpoint_id
                              AND n.superseded_at IS NULL
                        )
                        AND EXISTS (
                            SELECT 1 FROM canonical_nodes n
                            WHERE n.logical_id = ep.endpoint_id
                              AND n.superseded_at IS NOT NULL
                              AND n.state = 'active'
                        )
                    )
                ) THEN 1 ELSE 0
            END), 0) AS dangling_count,
            COALESCE(SUM(CASE
                WHEN NOT EXISTS (
                    SELECT 1 FROM canonical_nodes n
                    WHERE n.logical_id = ep.endpoint_id
                      AND n.superseded_at IS NULL
                ) AND EXISTS (
                    SELECT 1 FROM canonical_nodes n
                    WHERE n.logical_id = ep.endpoint_id
                      AND n.superseded_at IS NOT NULL
                      AND n.state = 'active'
                ) THEN 1 ELSE 0
            END), 0) AS superseded_count
         FROM (
            SELECT from_id AS endpoint_id FROM canonical_edges WHERE superseded_at IS NULL
            UNION ALL
            SELECT to_id AS endpoint_id FROM canonical_edges WHERE superseded_at IS NULL
         ) ep"
    };
    let (dangling, superseded): (i64, i64) =
        conn.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?))).map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("failed to run read-only edge endpoint preflight: {err}"),
            )
        })?;
    Ok(MigratePreflightReport {
        dangling_edge_endpoints: u64::try_from(dangling).unwrap_or(0),
        superseded_edge_endpoints: u64::try_from(superseded).unwrap_or(0),
    })
}

fn validate_and_prepare_backup_dir(
    backup_dir_requested: &Path,
    canonical_db: &Path,
) -> Result<PathBuf, MigrateError> {
    if backup_dir_requested.as_os_str().is_empty() {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            "backup directory path must not be empty",
        ));
    }
    if let Ok(meta) = std::fs::metadata(backup_dir_requested) {
        if !meta.is_dir() {
            return Err(MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!(
                    "backup path '{}' exists and is not a directory",
                    backup_dir_requested.display()
                ),
            ));
        }
    } else {
        std::fs::create_dir_all(backup_dir_requested).map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!(
                    "failed to create backup directory '{}': {err}",
                    backup_dir_requested.display()
                ),
            )
        })?;
    }
    let canon_dir = backup_dir_requested.canonicalize().map_err(|err| {
        MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!(
                "backup directory '{}' is not accessible: {err}",
                backup_dir_requested.display()
            ),
        )
    })?;
    if !canon_dir.is_dir() {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("backup path '{}' is not a directory", canon_dir.display()),
        ));
    }
    if canon_dir == canonical_db {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            "backup directory must not equal the live database path",
        ));
    }
    if canonical_db.parent() == Some(canon_dir.as_path()) {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            "backup directory must not equal the live database's parent directory",
        ));
    }
    Ok(canon_dir)
}

fn open_hardened_rw_connection(
    canonical_path: &Path,
    target_version: u32,
) -> Result<Connection, MigrateError> {
    let conn = Connection::open_with_flags(
        sqlite_uri(canonical_path, "mode=rw"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(error, OpenStage::WalReplay),
            target_version,
        )
    })?;
    conn.busy_timeout(Duration::ZERO).map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(error, OpenStage::WalReplay),
            target_version,
        )
    })?;
    conn.pragma_update(None, "secure_delete", "ON").map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(error, OpenStage::WalReplay),
            target_version,
        )
    })?;
    conn.pragma_update(None, "synchronous", "FULL").map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(error, OpenStage::WalReplay),
            target_version,
        )
    })?;
    conn.pragma_update(None, "foreign_keys", "OFF").map_err(|error| {
        map_open_error_for_migrate(
            map_open_sqlite_error(error, OpenStage::WalReplay),
            target_version,
        )
    })?;
    Ok(conn)
}

fn checkpoint_truncate_quiescent(
    conn: &Connection,
    db_path: &Path,
    target_version: u32,
) -> Result<(), MigrateError> {
    let (busy, _log_frames, _checkpointed_frames): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|error| {
            map_open_error_for_migrate(
                map_open_sqlite_error(error, OpenStage::WalReplay),
                target_version,
            )
        })?;
    if busy != 0 {
        return Err(MigrateError::simple(
            MigrateErrorCode::LockHeld,
            format!("WAL checkpoint(TRUNCATE) reported busy={busy}; database is not quiescent"),
        ));
    }
    match std::fs::metadata(sidecar_path(db_path, "-wal")) {
        Ok(meta) if meta.len() > 0 => {
            return Err(MigrateError::simple(
                MigrateErrorCode::LockHeld,
                "WAL sidecar remains non-empty after TRUNCATE checkpoint",
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("could not verify WAL sidecar after checkpoint: {err}"),
            ));
        }
    }
    Ok(())
}

fn check_post_truncate_free_space(
    canonical_db: &Path,
    canon_backup_dir: &Path,
) -> Result<(), MigrateError> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;

        let db_bytes = std::fs::metadata(canonical_db).map(|m| m.len()).unwrap_or(0);
        if db_bytes == 0 {
            return Ok(());
        }
        let db_parent = canonical_db.parent().unwrap_or_else(|| Path::new("."));
        let avail_bytes = |dir: &Path| -> Result<u64, MigrateError> {
            let cstr = CString::new(dir.as_os_str().as_bytes()).map_err(|_| {
                MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!("path contains interior NUL byte: '{}'", dir.display()),
                )
            })?;
            let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::statvfs(cstr.as_ptr(), &mut stat) };
            if rc != 0 {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "failed to query filesystem free space for '{}': {}",
                        dir.display(),
                        std::io::Error::last_os_error()
                    ),
                ));
            }
            Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
        };
        let same_fs = match (std::fs::metadata(db_parent), std::fs::metadata(canon_backup_dir)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev(),
            _ => false,
        };
        if same_fs {
            let required = (db_bytes.saturating_mul(22)) / 10;
            let avail = avail_bytes(canon_backup_dir)?;
            if avail < required {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "insufficient free space on shared filesystem: need >= {required} bytes (2.2x DB size), available {avail} bytes"
                    ),
                ));
            }
        } else {
            let required = (db_bytes.saturating_mul(12)) / 10;
            let backup_avail = avail_bytes(canon_backup_dir)?;
            if backup_avail < required {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "insufficient free space in backup directory: need >= {required} bytes (1.2x DB size), available {backup_avail} bytes"
                    ),
                ));
            }
            let db_avail = avail_bytes(db_parent)?;
            if db_avail < required {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "insufficient free space on database filesystem: need >= {required} bytes (1.2x DB size), available {db_avail} bytes"
                    ),
                ));
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let db_bytes = std::fs::metadata(canonical_db).map(|m| m.len()).unwrap_or(0);
        let db_parent = canonical_db.parent().unwrap_or_else(|| Path::new("."));
        let avail_bytes = |dir: &Path| -> Result<u64, MigrateError> {
            let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let mut free_bytes_available: u64 = 0;
            let ok = unsafe {
                GetDiskFreeSpaceExW(
                    wide.as_ptr(),
                    &mut free_bytes_available,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "failed to query filesystem free space for '{}': {}",
                        dir.display(),
                        std::io::Error::last_os_error()
                    ),
                ));
            }
            Ok(free_bytes_available)
        };
        let same_volume = db_parent.components().next() == canon_backup_dir.components().next();
        if same_volume {
            let required = (db_bytes.saturating_mul(22)) / 10;
            let avail = avail_bytes(canon_backup_dir)?;
            if avail < required {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "insufficient free space on shared volume: need >= {required} bytes (2.2x DB size), available {avail} bytes"
                    ),
                ));
            }
        } else {
            let required = (db_bytes.saturating_mul(12)) / 10;
            let backup_avail = avail_bytes(canon_backup_dir)?;
            if backup_avail < required {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "insufficient free space in backup directory: need >= {required} bytes (1.2x DB size), available {backup_avail} bytes"
                    ),
                ));
            }
            let db_avail = avail_bytes(db_parent)?;
            if db_avail < required {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "insufficient free space on database volume: need >= {required} bytes (1.2x DB size), available {db_avail} bytes"
                    ),
                ));
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (canonical_db, canon_backup_dir);
    }
    Ok(())
}

/// Stage 4: Single atomic streaming 64 KiB backup via `.part` -> `fsync` ->
/// SHA-256 verify -> atomic rename -> `.sha256.part` -> `fsync` -> rename.
fn write_verified_backup_atomic(
    canonical_db: &Path,
    backup_dir: &Path,
    from_version: u32,
) -> Result<(PathBuf, PathBuf, String), MigrateError> {
    let stem = canonical_db
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("database");
    let utc = format_utc_compact(SystemTime::now());
    let pid = std::process::id();

    let (backup_path, part_path, mut part_file) =
        allocate_unique_backup_part(backup_dir, canonical_db, stem, from_version, &utc, pid)?;

    let source_sha_res: std::io::Result<String> = (|| {
        let mut src = File::open(canonical_db)?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            part_file.write_all(&buf[..n])?;
        }
        part_file.sync_all()?;
        Ok(hex_encode(hasher.finalize().as_slice()))
    })();
    drop(part_file);

    let source_sha256 = match source_sha_res {
        Ok(sha) => sha,
        Err(err) => {
            let _ = std::fs::remove_file(&part_path);
            return Err(MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!("failed to write pre-upgrade backup '{}': {err}", part_path.display()),
            ));
        }
    };

    let backup_sha256 = sha256_path(&part_path).map_err(|err| {
        let _ = std::fs::remove_file(&part_path);
        MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("failed to re-read backup for SHA-256 verification: {err}"),
        )
    })?;
    if backup_sha256 != source_sha256 {
        let _ = std::fs::remove_file(&part_path);
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!(
                "backup SHA-256 verification mismatch (source={source_sha256}, backup={backup_sha256})"
            ),
        ));
    }

    std::fs::rename(&part_path, &backup_path).map_err(|err| {
        let _ = std::fs::remove_file(&part_path);
        MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("failed to atomically finalize backup '{}': {err}", backup_path.display()),
        )
    })?;

    let mut sha_os = backup_path.as_os_str().to_os_string();
    sha_os.push(".sha256");
    let backup_sha256_path = PathBuf::from(sha_os);
    let mut sha_part_os = backup_sha256_path.as_os_str().to_os_string();
    sha_part_os.push(".part");
    let sha_part_path = PathBuf::from(sha_part_os);

    let backup_name = backup_path.file_name().and_then(|n| n.to_str()).unwrap_or("backup.sqlite");
    let receipt = format!("{backup_sha256}  {backup_name}\n");
    let write_sha_res: std::io::Result<()> = (|| {
        let mut sha_file = open_regular_file_nofollow(&sha_part_path, true, true)?;
        sha_file.write_all(receipt.as_bytes())?;
        sha_file.sync_all()?;
        drop(sha_file);
        std::fs::rename(&sha_part_path, &backup_sha256_path)?;
        Ok(())
    })();
    if let Err(err) = write_sha_res {
        let _ = std::fs::remove_file(&sha_part_path);
        let _ = std::fs::remove_file(&backup_path);
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!("failed to write SHA-256 receipt '{}': {err}", backup_sha256_path.display()),
        ));
    }

    #[cfg(unix)]
    if let Ok(dir_handle) = File::open(backup_dir) {
        let _ = dir_handle.sync_all();
    }

    Ok((backup_path, backup_sha256_path, backup_sha256))
}

fn allocate_unique_backup_part(
    backup_dir: &Path,
    canonical_db: &Path,
    stem: &str,
    from_version: u32,
    utc: &str,
    pid: u32,
) -> Result<(PathBuf, PathBuf, File), MigrateError> {
    for attempt in 0u32..1_000 {
        let filename = if attempt == 0 {
            format!("{stem}.schema{from_version}.{utc}-{pid}.sqlite")
        } else {
            format!("{stem}.schema{from_version}.{utc}-{pid}-{attempt}.sqlite")
        };
        let final_path = backup_dir.join(&filename);
        if final_path == canonical_db {
            return Err(MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                "computed backup path collides with the live database path",
            ));
        }
        if final_path.exists() {
            continue;
        }
        let mut part_os = final_path.as_os_str().to_os_string();
        part_os.push(".part");
        let part_path = PathBuf::from(part_os);
        match open_regular_file_nofollow(&part_path, true, true) {
            Ok(file) => return Ok((final_path, part_path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "failed to create backup staging file '{}': {err}",
                        part_path.display()
                    ),
                ));
            }
        }
    }
    Err(MigrateError::simple(
        MigrateErrorCode::BackupDirInvalid,
        "could not allocate a unique backup filename in backup directory",
    ))
}

const PENDING_MIGRATION_STEP_KEY_PREFIX: &str = "_fathomdb_pending_migration_step_";

#[derive(serde::Serialize, serde::Deserialize)]
struct PersistedPendingStep {
    from_version: u32,
    to_version: u32,
    step_id: String,
    step_checksum_sha256: String,
    duration_ms: u64,
    applied_at_ms: i64,
    backup_sha256: String,
}

fn persist_pending_pre40_step(
    conn: &Connection,
    record: &MigrateStepRecord,
    backup_sha256: &str,
) -> Result<(), String> {
    let key = format!("{PENDING_MIGRATION_STEP_KEY_PREFIX}{}", record.to_version);
    let payload = serde_json::to_string(&PersistedPendingStep {
        from_version: record.from_version,
        to_version: record.to_version,
        step_id: record.step_id.clone(),
        step_checksum_sha256: record.step_checksum_sha256.clone(),
        duration_ms: record.duration_ms,
        applied_at_ms: record.applied_at_ms,
        backup_sha256: backup_sha256.to_string(),
    })
    .map_err(|err| format!("failed to serialize pending pre-40 step {}: {err}", record.step_id))?;
    conn.execute(
        "INSERT OR REPLACE INTO _fathomdb_open_state(key, value) VALUES (?1, ?2)",
        rusqlite::params![key, payload],
    )
    .map_err(|err| format!("failed to persist pending pre-40 step {}: {err}", record.step_id))?;
    Ok(())
}

fn drain_pending_pre40_steps(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn
        .prepare(
            "SELECT key, value FROM _fathomdb_open_state
             WHERE substr(key, 1, ?1) = ?2
             ORDER BY key ASC",
        )
        .map_err(|err| format!("failed to query pending pre-40 migration steps: {err}"))?;
    let prefix_len = PENDING_MIGRATION_STEP_KEY_PREFIX.len() as i64;
    let rows = stmt
        .query_map(rusqlite::params![prefix_len, PENDING_MIGRATION_STEP_KEY_PREFIX], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|err| format!("failed to iterate pending pre-40 migration steps: {err}"))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|err| format!("failed to read pending pre-40 migration steps: {err}"))?;
    drop(stmt);

    let mut parsed: Vec<PersistedPendingStep> = Vec::with_capacity(rows.len());
    for (key, raw) in rows {
        let step: PersistedPendingStep = serde_json::from_str(&raw).map_err(|err| {
            format!("corrupt pending pre-40 migration step record '{key}': {err}")
        })?;
        parsed.push(step);
    }
    parsed.sort_by_key(|step| step.to_version);
    for step in parsed {
        let record = MigrateStepRecord {
            from_version: step.from_version,
            to_version: step.to_version,
            step_id: step.step_id,
            step_checksum_sha256: step.step_checksum_sha256,
            duration_ms: step.duration_ms,
            applied_at_ms: step.applied_at_ms,
        };
        insert_offline_ledger_row_if_absent(conn, &record, &step.backup_sha256)?;
    }
    conn.execute(
        "DELETE FROM _fathomdb_open_state WHERE substr(key, 1, ?1) = ?2",
        rusqlite::params![prefix_len, PENDING_MIGRATION_STEP_KEY_PREFIX],
    )
    .map_err(|err| format!("failed to clear pending pre-40 migration steps: {err}"))?;
    Ok(())
}

fn insert_offline_ledger_row_if_absent(
    conn: &Connection,
    record: &MigrateStepRecord,
    backup_sha256: &str,
) -> Result<(), String> {
    let duration_i64 = i64::try_from(record.duration_ms).unwrap_or(i64::MAX);
    conn.execute(
        "INSERT OR IGNORE INTO _fathomdb_schema_migrations (
             to_version, from_version, step_id, step_checksum_sha256,
             applied_at_ms, fathomdb_version, backup_sha256, duration_ms, mode
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'offline_migrate')",
        rusqlite::params![
            record.to_version,
            record.from_version,
            record.step_id,
            record.step_checksum_sha256,
            record.applied_at_ms,
            env!("CARGO_PKG_VERSION"),
            backup_sha256,
            duration_i64,
        ],
    )
    .map_err(|err| {
        format!("failed to insert _fathomdb_schema_migrations row for {}: {err}", record.step_id)
    })?;
    Ok(())
}

fn insert_offline_ledger_row(
    conn: &Connection,
    record: &MigrateStepRecord,
    backup_sha256: &str,
) -> Result<(), String> {
    let duration_i64 = i64::try_from(record.duration_ms).unwrap_or(i64::MAX);
    conn.execute(
        "INSERT INTO _fathomdb_schema_migrations (
             to_version, from_version, step_id, step_checksum_sha256,
             applied_at_ms, fathomdb_version, backup_sha256, duration_ms, mode
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'offline_migrate')",
        rusqlite::params![
            record.to_version,
            record.from_version,
            record.step_id,
            record.step_checksum_sha256,
            record.applied_at_ms,
            env!("CARGO_PKG_VERSION"),
            backup_sha256,
            duration_i64,
        ],
    )
    .map_err(|err| {
        format!("failed to insert _fathomdb_schema_migrations row for {}: {err}", record.step_id)
    })?;
    Ok(())
}

fn check_foreign_key_violations(
    conn: &Connection,
    target_version: u32,
    preflight: MigratePreflightReport,
    backup_path: &Path,
    backup_sha256: &str,
    completed_steps: &[MigrateStepRecord],
) -> Result<(), MigrateError> {
    let mut stmt = conn.prepare("PRAGMA foreign_key_check").map_err(|err| MigrateError {
        code: MigrateErrorCode::DatabaseInvalid,
        message: format!("failed to prepare PRAGMA foreign_key_check: {err}"),
        seen_version: Some(target_version),
        preflight: Some(preflight),
        backup_path: Some(backup_path.to_path_buf()),
        backup_sha256: Some(backup_sha256.to_string()),
        completed_steps: completed_steps.to_vec(),
        failed_step: None,
    })?;
    let mut rows = stmt.query([]).map_err(|err| MigrateError {
        code: MigrateErrorCode::DatabaseInvalid,
        message: format!("failed to run PRAGMA foreign_key_check: {err}"),
        seen_version: Some(target_version),
        preflight: Some(preflight),
        backup_path: Some(backup_path.to_path_buf()),
        backup_sha256: Some(backup_sha256.to_string()),
        completed_steps: completed_steps.to_vec(),
        failed_step: None,
    })?;
    if rows
        .next()
        .map_err(|err| {
            MigrateError::simple(
                MigrateErrorCode::DatabaseInvalid,
                format!("foreign_key_check read error: {err}"),
            )
        })?
        .is_some()
    {
        return Err(MigrateError {
            code: MigrateErrorCode::DatabaseInvalid,
            message: format!("PRAGMA foreign_key_check reported violations after Schema {target_version} upgrade"),
            seen_version: Some(target_version),
            preflight: Some(preflight),
            backup_path: Some(backup_path.to_path_buf()),
            backup_sha256: Some(backup_sha256.to_string()),
            completed_steps: completed_steps.to_vec(),
            failed_step: None,
        });
    }
    Ok(())
}

fn validate_database_file(path: &Path) -> Result<(), EngineOpenError> {
    let metadata = std::fs::metadata(path).map_err(|_| EngineOpenError::Io {
        message: "migration requires an existing database file".to_string(),
    })?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(EngineOpenError::Io {
            message: "migration requires a non-empty regular database file".to_string(),
        });
    }
    Ok(())
}

#[cfg(feature = "operator")]
fn reject_nonempty_journal(canonical_path: &Path) -> Result<(), MigrateError> {
    match std::fs::symlink_metadata(sidecar_path(canonical_path, "-journal")) {
        Ok(metadata) if !metadata.file_type().is_file() => Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "database rollback journal must be a regular file",
        )),
        Ok(metadata) if metadata.len() > 0 => Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "non-empty rollback journal blocks offline migration",
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "database rollback journal is not accessible",
        )),
    }
}

/// Under the exclusive `.lock`, validate `-journal` is a regular file (never a
/// symlink or FIFO) and, when a non-empty hot rollback journal is present from
/// an interrupted `journal_mode=DELETE` migration/write, replay it cleanly via
/// SQLite's own rollback recovery before Stage 2 read-only preflights.
fn recover_hot_journal_under_lock(
    canonical_path: &Path,
    target_version: u32,
) -> Result<(), MigrateError> {
    let journal_path = sidecar_path(canonical_path, "-journal");
    match std::fs::symlink_metadata(&journal_path) {
        Ok(metadata) if !metadata.file_type().is_file() => Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "database rollback journal must be a regular file",
        )),
        Ok(metadata) if metadata.len() > 0 => {
            let conn = open_hardened_rw_connection(canonical_path, target_version)?;
            // Trigger SQLite hot-journal rollback recovery on read, and if a
            // zeroed-header or PERSIST-mode journal file remains, let SQLite
            // finalize/delete it via a no-op IMMEDIATE transaction.
            let qc: String =
                conn.query_row("PRAGMA quick_check(1)", [], |row| row.get(0)).map_err(|err| {
                    MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        format!("hot rollback journal recovery failed PRAGMA quick_check: {err}"),
                    )
                })?;
            if qc != "ok" {
                drop(conn);
                return Err(MigrateError::simple(
                    MigrateErrorCode::DatabaseInvalid,
                    format!("hot rollback journal recovery reported PRAGMA quick_check='{qc}'"),
                ));
            }
            if std::fs::symlink_metadata(&journal_path).is_ok_and(|m| m.len() > 0) {
                let _ = conn.execute_batch("BEGIN IMMEDIATE; ROLLBACK;");
            }
            drop(conn);
            if let Ok(post_meta) = std::fs::symlink_metadata(&journal_path) {
                if !post_meta.file_type().is_file() || post_meta.len() > 0 {
                    return Err(MigrateError::simple(
                        MigrateErrorCode::DatabaseInvalid,
                        "non-empty rollback journal remained after recovery",
                    ));
                }
            }
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(MigrateError::simple(
            MigrateErrorCode::DatabaseInvalid,
            "database rollback journal is not accessible",
        )),
    }
}

fn validate_schema_invariants(
    connection: &Connection,
    schema_version: u32,
) -> Result<(), EngineOpenError> {
    if schema_version >= 36 {
        erasure_maintenance::read_policy(connection)
            .map_err(|_| schema_corruption("_fathomdb_open_state"))?;
        erasure_queue::validate(connection)
            .map_err(|_| schema_corruption("_fathomdb_erasure_requests"))?;
    }
    validate_dependency_generation_on_open(connection, schema_version)?;
    frozen_read::validate_on_open(connection, schema_version)
        .map_err(|_| schema_corruption("_fathomdb_read_visibility_state"))?;
    dependency_closure::validate_closure_state_on_open(connection, schema_version)?;
    physical_erasure::validate_state(connection)
        .map_err(|_| schema_corruption("_fathomdb_open_state"))?;
    #[cfg(feature = "legacy-vec0-migrate")]
    if (39..41).contains(&schema_version) {
        let vec_exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='vector_default')",
                [],
                |row| row.get(0),
            )
            .map_err(|_| schema_corruption("vector_default"))?;
        if vec_exists
            && !crate::vector_storage::vector_partition_has_scope_column(connection)
                .map_err(|_| schema_corruption("vector_default"))?
        {
            return Err(schema_corruption("vector_default"));
        }
    }
    if schema_version >= SCHEMA_VERSION {
        // SM-REQ-10 Stage 6: audit sqlite_master against TABLE_MANIFEST (rejects
        // unclassified/stray `_tmp` tables and any legacy `vector_default*` tables)
        // and verify all 40 required tables & built-in non-visibility triggers exist.
        let audited = crate::export_manifest::audit_schema_39_sqlite_master(connection)
            .map_err(|_| schema_corruption("sqlite_master"))?;
        for name in audited.keys() {
            if name == "vector_default" || fathomdb_schema::is_vec0_shadow_table(name) {
                return Err(schema_corruption("vector_default"));
            }
        }
        for entry in fathomdb_schema::TABLE_MANIFEST {
            if !audited.contains_key(entry.name) {
                return Err(schema_corruption(entry.name));
            }
        }
        // Validate Schema 41/42 Path A embedder-profile columns (and fail closed if columns are missing even when empty).
        use rusqlite::OptionalExtension as _;
        if let Some((chunk_rows, quant_mode, vector_retention)) = connection
            .query_row(
                "SELECT chunk_rows, quant_mode, vector_retention FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| schema_corruption("_fathomdb_embedder_profiles"))?
        {
            if chunk_rows <= 0
                || crate::packed_vector::QuantMode::parse(&quant_mode).is_err()
                || !matches!(vector_retention.as_str(), "all_revisions" | "active_only")
            {
                return Err(schema_corruption("_fathomdb_embedder_profiles"));
            }
        }
        let bad_active_head_chunk: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_chunks WHERE active_head_count < 0 OR active_head_count > live_count)",
                [],
                |row| row.get(0),
            )
            .map_err(|_| schema_corruption("_fathomdb_vector_chunks"))?;
        if bad_active_head_chunk {
            return Err(schema_corruption("_fathomdb_vector_chunks"));
        }
        for trigger_name in fathomdb_schema::BUILTIN_NON_VISIBILITY_TRIGGERS {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger' AND name=?1)",
                    [*trigger_name],
                    |row| row.get(0),
                )
                .map_err(|_| schema_corruption("sqlite_master"))?;
            if !exists {
                return Err(schema_corruption("sqlite_master"));
            }
        }
    }
    Ok(())
}

fn schema_corruption(table: &'static str) -> EngineOpenError {
    EngineOpenError::Corruption(CorruptionDetail {
        kind: CorruptionKind::SchemaInconsistent,
        stage: OpenStage::SchemaProbe,
        locator: CorruptionLocator::TableRow { table, rowid: 0 },
        recovery_hint: RecoveryHint {
            code: "E_CORRUPT_SCHEMA",
            doc_anchor: "design/recovery.md#schema-inconsistent",
        },
    })
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut sidecar = path.as_os_str().to_os_string();
    sidecar.push(suffix);
    PathBuf::from(sidecar)
}

fn immutable_uri(path: &Path) -> String {
    sqlite_uri(path, "immutable=1")
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn sha256_path(path: &Path) -> std::io::Result<String> {
    let mut file = open_regular_file_nofollow(path, false, false)?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(hasher.finalize().as_slice()))
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Format a [`SystemTime`] as compact UTC `YYYYMMDDTHHMMSSZ` (Howard Hinnant civil-from-days).
fn format_utc_compact(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

fn map_open_error_for_migrate(err: EngineOpenError, target_version: u32) -> MigrateError {
    match err {
        EngineOpenError::DatabaseLocked { holder_pid } => MigrateError::simple(
            MigrateErrorCode::LockHeld,
            match holder_pid {
                Some(pid) => format!("database lock is held by pid {pid}"),
                None => "database lock is held by another process".to_string(),
            },
        ),
        EngineOpenError::IncompatibleSchemaVersion { seen, .. } if seen == target_version => {
            MigrateError {
                code: MigrateErrorCode::AlreadyCurrent,
                message: format!("database is already at Schema {target_version}"),
                seen_version: Some(seen),
                preflight: None,
                backup_path: None,
                backup_sha256: None,
                completed_steps: Vec::new(),
                failed_step: None,
            }
        }
        EngineOpenError::IncompatibleSchemaVersion { seen, .. } => MigrateError {
            code: MigrateErrorCode::UnsupportedVersion,
            message: format!(
                "offline migrate supports Schema {FLOOR_SCHEMA_VERSION}..={target_version}; found user_version {seen}"
            ),
            seen_version: Some(seen),
            preflight: None,
            backup_path: None,
            backup_sha256: None,
            completed_steps: Vec::new(),
            failed_step: None,
        },
        other => MigrateError::simple(MigrateErrorCode::DatabaseInvalid, other.to_string()),
    }
}

/// Read-only backup-dir validation for SDK opt-in `Engine.open(..., migrate=true)`
/// so invalid backup dirs (existing regular file, DB parent collision) fail closed
/// even on fresh or already-current Schema-40 stores without creating directories.
pub(crate) fn preflight_backup_dir_for_sdk_open(
    db_path: &Path,
    backup_dir: &Path,
) -> Result<(), MigrateError> {
    if backup_dir.as_os_str().is_empty() {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            "migrate=true requires an explicit non-empty migrate_backup_dir",
        ));
    }
    match std::fs::symlink_metadata(backup_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let target_meta = std::fs::metadata(backup_dir).map_err(|_| {
                MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!(
                        "backup path '{}' is a dangling or inaccessible symlink",
                        backup_dir.display()
                    ),
                )
            })?;
            if !target_meta.is_dir() {
                return Err(MigrateError::simple(
                    MigrateErrorCode::BackupDirInvalid,
                    format!("backup path '{}' exists and is not a directory", backup_dir.display()),
                ));
            }
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!("backup path '{}' exists and is not a directory", backup_dir.display()),
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err(MigrateError::simple(
                MigrateErrorCode::BackupDirInvalid,
                format!("backup path '{}' is not accessible", backup_dir.display()),
            ));
        }
    }
    let resolved_db = std::fs::canonicalize(db_path).unwrap_or_else(|_| db_path.to_path_buf());
    let db_parent = resolved_db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canon_db_parent =
        std::fs::canonicalize(db_parent).unwrap_or_else(|_| db_parent.to_path_buf());
    let canon_backup =
        std::fs::canonicalize(backup_dir).unwrap_or_else(|_| backup_dir.to_path_buf());
    if canon_backup == canon_db_parent {
        return Err(MigrateError::simple(
            MigrateErrorCode::BackupDirInvalid,
            format!(
                "migrate_backup_dir '{}' must not equal the database parent directory '{}'",
                canon_backup.display(),
                canon_db_parent.display()
            ),
        ));
    }
    Ok(())
}

/// Map a [`MigrateError`] into an [`EngineOpenError`] for opt-in SDK opens (`HITL-1`).
pub(crate) fn map_migrate_error_to_open_error(err: MigrateError) -> EngineOpenError {
    match err.code {
        MigrateErrorCode::LockHeld => {
            let holder_pid = err
                .message
                .strip_prefix("database lock is held by pid ")
                .and_then(|s| s.parse::<u32>().ok());
            EngineOpenError::DatabaseLocked { holder_pid }
        }
        MigrateErrorCode::UnsupportedVersion => EngineOpenError::IncompatibleSchemaVersion {
            seen: err.seen_version.unwrap_or(0),
            supported: SCHEMA_VERSION,
        },
        MigrateErrorCode::RollbackFailedOrDdlAborted => {
            if let Some(ref step) = err.failed_step {
                let before = err.seen_version.unwrap_or(0);
                let current = err.completed_steps.last().map(|s| s.to_version).unwrap_or(before);
                let step_id = ENGINE_STEPS
                    .iter()
                    .find(|s| s.meta.id == step.as_str())
                    .map(|s| s.meta.to_version)
                    .unwrap_or(current.saturating_add(1));
                EngineOpenError::MigrationError {
                    schema_version_before: before,
                    schema_version_current: current,
                    step_id,
                }
            } else {
                EngineOpenError::Io { message: err.to_string() }
            }
        }
        MigrateErrorCode::DatabaseInvalid
            if err.message.starts_with("PHYSICAL_ERASURE_POLICY_MISMATCH:") =>
        {
            EngineOpenError::EngineConfiguration(
                crate::EngineConfigurationError::PhysicalErasurePolicyMismatch,
            )
        }
        MigrateErrorCode::DatabaseInvalid
            if err.message.starts_with("EXTERNAL_LITESTREAM_REQUIRES_EXPLICIT_MAINTENANCE:") =>
        {
            EngineOpenError::EngineConfiguration(
                crate::EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance,
            )
        }
        MigrateErrorCode::BackupDirInvalid
        | MigrateErrorCode::PendingErasure
        | MigrateErrorCode::DanglingEdges
        | MigrateErrorCode::AlreadyCurrent
        | MigrateErrorCode::DatabaseInvalid => EngineOpenError::Io { message: err.to_string() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_steps_bijection_with_schema_upgrade_steps() {
        assert_eq!(
            ENGINE_STEPS.len(),
            UPGRADE_STEPS.len(),
            "ENGINE_STEPS and fathomdb_schema::UPGRADE_STEPS must be 1:1"
        );
        for (engine_step, schema_step) in ENGINE_STEPS.iter().zip(UPGRADE_STEPS.iter()) {
            assert_eq!(engine_step.meta.from_version, schema_step.from_version);
            assert_eq!(engine_step.meta.to_version, schema_step.to_version);
            assert_eq!(engine_step.meta.id, schema_step.id);
            assert_eq!(engine_step.meta.step_checksum_sha256, schema_step.step_checksum_sha256);
        }
        assert_eq!(
            ENGINE_STEPS.last().expect("non-empty ENGINE_STEPS").meta.to_version,
            SCHEMA_VERSION
        );
    }

    #[test]
    fn legacy_vec0_migrate_policy_and_open_error_display_enforce_h2_carveout() {
        // SDK opt-in ALWAYS rejects < 41 -> >= 41 regardless of Cargo feature unification.
        for from in 37..=40 {
            for feature_on in [false, true] {
                let err =
                    check_legacy_vec0_migrate_policy(MigrateCaller::SdkOptIn, from, 41, feature_on)
                        .expect_err("SDK migrate=true must refuse pre-41 -> 41 unconditionally");
                assert_eq!(err.code, MigrateErrorCode::UnsupportedVersion);
                assert_eq!(err.seen_version, Some(from));
                assert!(
                    err.message.contains("fathomdb migrate"),
                    "expected CLI upgrade guidance in message: {}",
                    err.message
                );
            }
            // SDK opt-in still allows < 40 -> 40 while SCHEMA_VERSION == 40.
            if from < 40 {
                check_legacy_vec0_migrate_policy(MigrateCaller::SdkOptIn, from, 40, false)
                    .expect("SDK migrate=true must still allow pre-40 -> 40");
            }
        }
        // SDK opt-in allows >= 41 -> >= 42 (future Path A -> Path A hops).
        check_legacy_vec0_migrate_policy(MigrateCaller::SdkOptIn, 41, 42, false)
            .expect("SDK migrate=true must allow 41 -> 42 without legacy-vec0-migrate");

        // CLI allows < 41 -> 41 iff legacy_vec0_enabled == true.
        for from in 37..=40 {
            let err = check_legacy_vec0_migrate_policy(MigrateCaller::Cli, from, 41, false)
                .expect_err("CLI without legacy-vec0-migrate must refuse pre-41 -> 41");
            assert_eq!(err.code, MigrateErrorCode::UnsupportedVersion);
            assert_eq!(err.seen_version, Some(from));
            check_legacy_vec0_migrate_policy(MigrateCaller::Cli, from, 41, true)
                .expect("CLI with legacy-vec0-migrate must allow pre-41 -> 41");
        }

        // EngineOpenError::IncompatibleSchemaVersion Display appends CLI guidance only for (37..41, >= 41).
        let msg_pre41 =
            EngineOpenError::IncompatibleSchemaVersion { seen: 40, supported: 41 }.to_string();
        assert!(
            msg_pre41.contains("fathomdb migrate --backup-dir"),
            "expected CLI upgrade guidance in pre-41 open error: {msg_pre41}"
        );
        let msg_v41 =
            EngineOpenError::IncompatibleSchemaVersion { seen: 41, supported: 42 }.to_string();
        assert!(
            msg_v41.contains("migrate = true") && msg_v41.contains("fathomdb migrate --backup-dir"),
            "expected SDK opt-in + CLI upgrade guidance in 41->42 open error: {msg_v41}"
        );
        let msg_v40 =
            EngineOpenError::IncompatibleSchemaVersion { seen: 39, supported: 40 }.to_string();
        assert_eq!(msg_v40, "database schema version 39 is incompatible with supported version 40");
        let msg_old =
            EngineOpenError::IncompatibleSchemaVersion { seen: 36, supported: 41 }.to_string();
        assert_eq!(msg_old, "database schema version 36 is incompatible with supported version 41");
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    use crate::register_sqlite_vec_extension;

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn live_migration_chain_runner_upgrades_golden_37_40_and_41_to_42() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        for (name, start_ver) in [
            ("golden-0.8.30-schema37.sqlite", 37u32),
            ("golden-0.8.35-schema40.sqlite", 40u32),
            ("golden-0.8.39-schema41.sqlite", 41u32),
        ] {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join(name);
            let backup_dir = dir.path().join("backups");
            std::fs::copy(repo_root.join("dev/fixtures").join(name), &db).unwrap();
            let outcome = run_migration_chain_for_test(&db, &backup_dir, SCHEMA_VERSION)
                .unwrap_or_else(|e| panic!("failed {name} {start_ver}->{SCHEMA_VERSION}: {e}"));
            assert_eq!(outcome.from_version, start_ver);
            assert_eq!(outcome.to_version, SCHEMA_VERSION);
            assert!(!outcome.already_current);
            let conn = Connection::open(&db).unwrap();
            verify_42_post(&conn).unwrap();
        }
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn staged_40_to_41_migrates_all_four_golden_fixtures_with_multihop_and_secure_delete() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        register_sqlite_vec_extension();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let fixtures = [
            ("golden-0.8.30-schema37.sqlite", 37u32),
            ("golden-0.8.31-schema38.sqlite", 38u32),
            ("golden-0.8.32-schema39.sqlite", 39u32),
            ("golden-0.8.35-schema40.sqlite", 40u32),
        ];

        for (name, start_ver) in fixtures {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join(name);
            std::fs::copy(repo_root.join("dev/fixtures").join(name), &db).unwrap();

            // Multi-hop 37/38/39 -> 40 via live MigrationChainRunner first.
            if start_ver < 40 {
                let backup_dir = dir.path().join("backups");
                let outcome = run_migration_chain_for_test(&db, &backup_dir, 40)
                    .unwrap_or_else(|e| panic!("failed {name} {start_ver}->40: {e}"));
                assert_eq!(outcome.to_version, 40);
            }

            // Capture complete pre-migration vec0 snapshot before 40 -> 41.
            let mut conn = Connection::open(&db).unwrap();
            let pre_vec_exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='vector_default')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(pre_vec_exists, "{name}: expected vector_default at Schema 40");
            let pre_mean: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT mean_vec FROM _fathomdb_embedder_profiles WHERE profile='default'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let pre_attr_cols = crate::vector_storage::actual_vector_attr_columns(&conn).unwrap();
            let select_attrs = if pre_attr_cols.is_empty() {
                String::new()
            } else {
                format!(
                    ", {}",
                    pre_attr_cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(", ")
                )
            };
            #[allow(clippy::type_complexity)]
            let pre_rows: Vec<(
                i64,
                Vec<u8>,
                String,
                String,
                i64,
                String,
                i64,
                i64,
                i64,
                String,
                Vec<(String, String)>,
            )> = {
                let sql = format!(
                    "SELECT rowid, embedding, source_type, kind, created_at, status, lifecycle, valid_from, valid_until, scope{select_attrs}
                     FROM vector_default ORDER BY rowid ASC"
                );
                let mut stmt = conn.prepare(&sql).unwrap();
                let decoded_names: Vec<String> = pre_attr_cols
                    .iter()
                    .map(|c| crate::vector_storage::decode_attr_vec0_column(c).unwrap())
                    .collect();
                stmt.query_map([], |r| {
                    let mut attrs = Vec::new();
                    for (i, logical) in decoded_names.iter().enumerate() {
                        let val: Option<String> = r.get(10 + i)?;
                        if let Some(s) = val.filter(|v| !v.is_empty()) {
                            attrs.push((logical.clone(), s));
                        }
                    }
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                        r.get(9)?,
                        attrs,
                    ))
                })
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
            };

            let migrated = run_staged_40_to_41_migration(&mut conn, false)
                .unwrap_or_else(|e| panic!("staged 40->41 failed for {name}: {e}"));
            assert_eq!(migrated, pre_rows.len(), "{name}: migrated row count mismatch");

            // Post-migration verification: mean_vec preserved, 1:1 f32 & metadata parity, zero vec0 tables.
            let post_mean: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT mean_vec FROM _fathomdb_embedder_profiles WHERE profile='default'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(post_mean, pre_mean, "{name}: mean_vec altered by 40->41");

            let vec0_left: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'vector_default' OR name LIKE 'vector_default_%'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(vec0_left, 0, "{name}: vector_default or shadow tables remained");

            for (rowid, emb, _st, _kind, created_at, status, _lc, _vf, _vu, _scope, attrs) in
                &pre_rows
            {
                let post_emb: Vec<u8> = conn
                    .query_row(
                        "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1",
                        [rowid],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(&post_emb, emb, "{name}: f32 embedding mismatch for rowid={rowid}");
                let (chunk_id, slot, post_ca, post_st): (i64, i64, i64, String) = conn
                    .query_row(
                        "SELECT chunk_id, slot, created_at, status FROM _fathomdb_vector_row_loc WHERE rowid = ?1",
                        [rowid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .unwrap();
                assert_eq!(post_ca, *created_at);
                assert_eq!(&post_st, status);

                // Verify decoded attrs in _fathomdb_vector_chunk_attrs match exactly.
                for (attr_key, expected_val) in attrs {
                    let stored =
                        crate::packed_vector::PackedVectorStore::read_attr_for_slot_for_test(
                            &conn,
                            chunk_id,
                            attr_key,
                            slot as usize,
                        )
                        .unwrap();
                    assert_eq!(
                        stored.as_deref(),
                        Some(expected_val.as_str()),
                        "{name}: attr {attr_key:?} mismatch at rowid={rowid}"
                    );
                }
            }

            if name == "golden-0.8.35-schema40.sqlite" {
                // Verify all 4 attr states survived migration into _fathomdb_vector_chunk_attrs.
                assert!(
                    pre_rows.iter().any(|r| r.10.iter().any(|(k, v)| k == "tag" && v == "\u{1}")),
                    "expected present empty String(\"\") attr in golden-40"
                );
                assert!(
                    pre_rows
                        .iter()
                        .any(|r| r.10.iter().any(|(k, v)| k == "flag" && v == "\u{2}b:0")),
                    "expected Bool(false) attr in golden-40"
                );
                assert!(
                    pre_rows.iter().any(|r| r.10.iter().all(|(k, _)| k != "tag")),
                    "expected absent tag row in golden-40"
                );
            }
        }

        // Secure-delete canary test: DELETE FROM vector_default + DROP TABLE under PRAGMA secure_delete = ON
        // must zero vec0 shadow pages so only the single live Path A copy exists before VACUUM, and 0 after delete.
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("secure_del.sqlite");
        std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db).unwrap();
        let canary = "VEC0_SHADOW_SECURE_DELETE_CANARY_9917";
        {
            let mut conn = Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA secure_delete = ON; PRAGMA journal_mode = WAL;").unwrap();
            let target_rowid: i64 = conn
                .query_row("SELECT rowid FROM vector_default ORDER BY rowid ASC LIMIT 1", [], |r| {
                    r.get(0)
                })
                .unwrap();
            conn.execute(
                "UPDATE vector_default SET attr_746167 = ?1 WHERE rowid = ?2",
                rusqlite::params![format!("\u{1}{canary}"), target_rowid],
            )
            .unwrap();
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));

            let migrated = run_staged_40_to_41_migration(&mut conn, false).unwrap();
            assert!(migrated >= 7);
            let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
            // Before VACUUM, raw DB bytes must contain AT MOST 1 occurrence (the live Path A chunk attr;
            // zero zombie copies in freed vec0 shadow pages).
            let raw_before_vacuum = std::fs::read(&db).unwrap();
            let occurrences_before =
                raw_before_vacuum.windows(canary.len()).filter(|w| *w == canary.as_bytes()).count();
            assert_eq!(
                occurrences_before, 1,
                "expected exactly 1 live Path A copy (0 zombie vec0 shadow copies) under secure_delete=ON"
            );
            // Delete the migrated row from Path A + VACUUM -> 0 bytes anywhere on disk.
            {
                let mut tx = conn.transaction().unwrap();
                crate::packed_vector::PackedVectorStore::delete_rowid(&mut tx, target_rowid)
                    .unwrap();
                tx.commit().unwrap();
            }
            conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;").unwrap();
        }
        let raw_after = std::fs::read(&db).unwrap();
        assert!(
            !raw_after.windows(canary.len()).any(|w| w == canary.as_bytes()),
            "canary survived after Path A deletion + VACUUM"
        );
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn staged_40_to_41_migrates_multi_vector_rowid_per_write_cursor_losslessly() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        register_sqlite_vec_extension();
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("multi_span.sqlite");
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db).unwrap();

        let mut conn = Connection::open(&db).unwrap();
        let shared_cursor: i64 = conn
            .query_row("SELECT write_cursor FROM _fathomdb_vector_rows LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let emb: Vec<u8> = conn
            .query_row("SELECT embedding FROM vector_default LIMIT 1", [], |r| r.get(0))
            .unwrap();
        // Add a second vector_rowid sharing the exact same write_cursor (forward-compat N:1).
        conn.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES (90001, 'note', ?1)",
            [shared_cursor],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO vector_default(rowid, embedding, embedding_bin, source_type, kind, created_at, status, lifecycle, valid_from, valid_until, scope, attr_666c6167, attr_7072696f72697479, attr_746167)
             VALUES (90001, ?1, vec_quantize_binary(?1), 'note', 'note', 1700000000, '', 0, -9223372036854775808, 9223372036854775807, '', '', '', '\u{1}span-2')",
            [emb.as_slice()],
        )
        .unwrap();

        let migrated = run_staged_40_to_41_migration(&mut conn, false)
            .expect("N:1 write_cursor vectors must migrate losslessly");
        assert!(migrated >= 8);
        let count_for_cursor: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_rows r
                 JOIN _fathomdb_vector_row_loc l ON l.rowid = r.rowid
                 JOIN _fathomdb_vector_f32 f ON f.rowid = r.rowid
                 WHERE r.write_cursor = ?1",
                [shared_cursor],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count_for_cursor, 2, "both vector_rowids for shared write_cursor must survive");
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn staged_40_to_41_injected_fault_rolls_back_atomically() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        register_sqlite_vec_extension();
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("fault_rollback.sqlite");
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db).unwrap();

        let mut conn = Connection::open(&db).unwrap();
        let pre_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM vector_default", [], |r| r.get(0)).unwrap();
        let err = run_staged_40_to_41_migration(&mut conn, true)
            .expect_err("injected fault must fail migration");
        assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);

        let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(uv, 40, "rolled-back migration must keep user_version == 40");
        for tbl in fathomdb_schema::PATH_A_TABLE_MANIFEST {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [tbl.name],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(exists, 0, "rolled-back migration must not leave {}", tbl.name);
        }
        let post_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM vector_default", [], |r| r.get(0)).unwrap();
        assert_eq!(post_count, pre_count, "vector_default must remain intact after rollback");
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn staged_40_to_41_migrates_embedder_none_store_cleanly() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        register_sqlite_vec_extension();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let golden_40 = repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite");

        // Case A: Schema-40 store with empty vector_default + 'default' profile.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("embedder_none_empty_vec0.sqlite");
            std::fs::copy(&golden_40, &db).unwrap();

            let mut conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "DELETE FROM vector_default;
                 DELETE FROM _fathomdb_vector_rows;
                 DELETE FROM _fathomdb_vector_spans;",
            )
            .unwrap();
            let migrated = run_staged_40_to_41_migration(&mut conn, false)
                .expect("embedder=None store with empty vector_default must migrate cleanly to 41");
            assert_eq!(migrated, 0);
            let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(uv, 41);
        }

        // Case B: Thin Schema-40 store with NO vector_default table and NO 'default' embedder profile.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("embedder_none_no_vec0.sqlite");
            std::fs::copy(&golden_40, &db).unwrap();

            let mut conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "DROP TABLE IF EXISTS vector_default;
                 DELETE FROM _fathomdb_vector_rows;
                 DELETE FROM _fathomdb_vector_spans;
                 DELETE FROM _fathomdb_embedder_profiles;",
            )
            .unwrap();
            let vec_exists: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='vector_default')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(!vec_exists);
            let migrated = run_staged_40_to_41_migration(&mut conn, false)
                .expect("thin store without vector_default or profile must migrate cleanly to 41");
            assert_eq!(migrated, 0);
            let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(uv, 41);
        }
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn staged_40_to_41_fail_closed_negative_invariants() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        register_sqlite_vec_extension();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");

        // 1. Missing 'default' profile when vector_default exists -> fail closed.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("missing_profile.sqlite");
            std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db)
                .unwrap();
            let mut conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM _fathomdb_embedder_profiles WHERE profile='default'", [])
                .unwrap();
            let err = run_staged_40_to_41_migration(&mut conn, false)
                .expect_err("missing default profile with vector_default must fail closed");
            assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
        }

        // 2. Dimension mismatch -> fail closed.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("dim_mismatch.sqlite");
            std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db)
                .unwrap();
            let mut conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE _fathomdb_embedder_profiles SET dimension = 128 WHERE profile='default'",
                [],
            )
            .unwrap();
            let err = run_staged_40_to_41_migration(&mut conn, false)
                .expect_err("dimension mismatch must fail closed");
            assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
        }

        // 3. Corrupt attr_<hex> value lacking valid \u{1} or \u{2}b:{0,1} prefix -> fail closed.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("bad_attr_tag.sqlite");
            std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db)
                .unwrap();
            let mut conn = Connection::open(&db).unwrap();
            let rowid: i64 = conn
                .query_row("SELECT rowid FROM vector_default LIMIT 1", [], |r| r.get(0))
                .unwrap();
            conn.execute(
                "UPDATE vector_default SET attr_746167 = 'untagged_corrupt_value' WHERE rowid = ?1",
                [rowid],
            )
            .unwrap();
            let err = run_staged_40_to_41_migration(&mut conn, false)
                .expect_err("untagged non-empty attr_<hex> value must fail closed");
            assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
        }

        // 4. Disjoint vector_rowid set (same COUNT(*), mismatched rowids) -> verify_41_post anti-join fails closed.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("disjoint_rowid.sqlite");
            std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db)
                .unwrap();
            let mut conn = Connection::open(&db).unwrap();
            run_staged_40_to_41_migration(&mut conn, false).unwrap();
            let first_rowid: i64 = conn
                .query_row(
                    "SELECT rowid FROM _fathomdb_vector_rows ORDER BY rowid ASC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            // Shift one rowid in _fathomdb_vector_rows so COUNT(*) stays equal but rowid sets diverge.
            conn.execute(
                "UPDATE _fathomdb_vector_rows SET rowid = 999999 WHERE rowid = ?1",
                [first_rowid],
            )
            .unwrap();
            let err = verify_41_post(&conn)
                .expect_err("verify_41_post must reject disjoint vector_rowid bijection");
            assert!(
                err.contains("bijection") || err.contains("mismatch"),
                "expected bijection error, got: {err}"
            );
        }
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn staged_40_to_41_migrates_multi_chunk_corpus_over_256_rows() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        register_sqlite_vec_extension();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");

        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("multi_chunk_600.sqlite");
        std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db).unwrap();

        let mut conn = Connection::open(&db).unwrap();
        let dim = 16usize;
        conn.execute_batch(
            "DROP TABLE IF EXISTS vector_default;
             DELETE FROM _fathomdb_vector_rows;
             DELETE FROM _fathomdb_vector_spans;
             DELETE FROM _fathomdb_embedder_profiles;
             INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension)
               VALUES ('default', 'test-multi-chunk', 'rev-1', 16);
             CREATE VIRTUAL TABLE vector_default USING vec0(
               embedding float[16],
               source_type text,
               kind text,
               created_at integer,
               status text,
               lifecycle integer,
               valid_from integer,
               valid_until integer,
               scope text,
               attr_746167 text
             );",
        )
        .unwrap();

        let total_rows = 600usize;
        let mut expected_embs: std::collections::BTreeMap<i64, Vec<u8>> =
            std::collections::BTreeMap::new();
        {
            let tx = conn.transaction().unwrap();
            let mut vr_stmt = tx
                .prepare("INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES (?1, ?2, ?3)")
                .unwrap();
            let mut vec_stmt = tx
                .prepare(
                    "INSERT INTO vector_default(
                        rowid, embedding, source_type, kind, created_at, status,
                        lifecycle, valid_from, valid_until, scope, attr_746167
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )
                .unwrap();
            for i in 1..=total_rows {
                let rowid = i as i64;
                // 320 rows in (default, doc, article) -> 2 chunks (256 + 64),
                // 280 rows in (tenant-b, note, article) -> 2 chunks (256 + 24).
                let (scope, kind) =
                    if i <= 320 { ("default", "doc") } else { ("tenant-b", "note") };
                let mut emb = Vec::with_capacity(dim * 4);
                for d in 0..dim {
                    let v = ((i * 31 + d * 17) % 101) as f32 / 100.0 - 0.5;
                    emb.extend_from_slice(&v.to_le_bytes());
                }
                let attr_val = if i % 3 == 0 {
                    ""
                } else if i % 3 == 1 {
                    "\u{1}alpha"
                } else {
                    "\u{2}b:1"
                };
                vr_stmt.execute(rusqlite::params![rowid, kind, rowid]).unwrap();
                vec_stmt
                    .execute(rusqlite::params![
                        rowid,
                        emb.as_slice(),
                        "article",
                        kind,
                        1_700_000_000i64 + rowid,
                        if i % 5 == 0 { "draft" } else { "" },
                        (i % 4) as i64,
                        1_600_000_000i64,
                        1_900_000_000i64,
                        scope,
                        attr_val,
                    ])
                    .unwrap();
                expected_embs.insert(rowid, emb);
            }
            drop(vec_stmt);
            drop(vr_stmt);
            tx.commit().unwrap();
        }

        let migrated = run_staged_40_to_41_migration(&mut conn, false)
            .expect("600-row multi-chunk 40->41 migration must succeed");
        assert_eq!(migrated, total_rows);

        let chunk_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            chunk_count, 4,
            "600 rows across 320 + 280 partitions at chunk_rows=256 must pack into 4 chunks"
        );
        let default_chunks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_chunks WHERE scope='default' AND kind='doc'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(default_chunks, 2);

        let report = crate::packed_vector::PackedVectorStore::verify_integrity(&conn).unwrap();
        assert_eq!(report.live_rows, total_rows);
        assert_eq!(report.chunk_count, 4);

        // Spot-check boundary rowids across chunk boundaries (1, 256, 257, 320, 321, 576, 577, 600).
        for check_id in [1i64, 256, 257, 320, 321, 576, 577, 600] {
            let got: Vec<u8> = conn
                .query_row(
                    "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1",
                    [check_id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(got, expected_embs[&check_id], "embedding mismatch at rowid={check_id}");
        }
    }

    #[test]
    fn s58_ext_p2_02_partition_buffer_pool_bounds_memory_and_preserves_bijection() {
        let _ = crate::configure_runtime(crate::RuntimeSqliteMode::Performance);
        let conn = Connection::open_in_memory().unwrap();
        crate::packed_vector::PackedVectorStore::init_test_schema(
            &conn,
            64,
            256,
            crate::packed_vector::QuantMode::Bin1F32,
        )
        .unwrap();

        // 120 distinct (scope, kind, source_type) partitions with 1 row each (64-dim vector =>
        // ~350+ bytes per row) under a tight 4 KiB aggregate byte cap (flush_cap = 256 so
        // per-partition cap is never hit, forcing aggregate byte-cap eviction flushes!).
        let byte_cap = 4 * 1024;
        let total_rows = 120usize;
        let mut pool = MigrationPartitionBufferPool::new(256, byte_cap);
        for i in 0..total_rows {
            let rowid = (i + 1) as i64;
            let mut vec = vec![0.0f32; 64];
            vec[i % 64] = 1.0;
            pool.push(
                (format!("scope_{}", i % 40), format!("kind_{}", i % 3), "article".to_string()),
                OwnedMigratedRow {
                    rowid,
                    vector: vec,
                    created_at: 1000 + rowid,
                    status: "active".to_string(),
                    lifecycle: 0,
                    valid_from: i64::MIN,
                    valid_until: i64::MAX,
                    attrs: vec![("k".to_string(), format!("\u{1}v{i}"))],
                },
                |s, k, st, buf| flush_migrated_partition_buffer(&conn, s, k, st, buf),
            )
            .unwrap();
        }
        let peak = pool.peak_bytes;
        let evictions = pool.eviction_flushes;
        pool.flush_all(|s, k, st, buf| flush_migrated_partition_buffer(&conn, s, k, st, buf))
            .unwrap();

        assert!(
            peak <= byte_cap,
            "EXT-P2-02: peak aggregate buffered bytes ({peak}) exceeded cap ({byte_cap})"
        );
        assert!(
            evictions > 0,
            "EXT-P2-02: test must trigger aggregate-cap eviction flushes (evictions={evictions})"
        );
        let report = crate::packed_vector::PackedVectorStore::verify_integrity(&conn).unwrap();
        assert_eq!(
            report.live_rows, total_rows,
            "EXT-P2-02: 100% row bijection must be preserved across aggregate-bounded flushes"
        );
    }

    /// Independently sums real heap capacities held by `MigrationPartitionBufferPool`
    /// without trusting `pool.total_bytes`: `Vec::capacity()` for each partition's row
    /// buffer, vector/status/attr capacities per row, and owned partition-key `String`
    /// capacities (excluding BTree node overhead so it is a strict lower bound on real
    /// retained bytes).
    fn s20_independent_retained_capacity_bytes(pool: &MigrationPartitionBufferPool) -> usize {
        let mut bytes = 0usize;
        pool.for_each_buffered_partition(|key, rows| {
            bytes = bytes
                .saturating_add(std::mem::size_of::<(String, String, String)>())
                .saturating_add(key.0.capacity())
                .saturating_add(key.1.capacity())
                .saturating_add(key.2.capacity())
                .saturating_add(
                    rows.capacity().saturating_mul(std::mem::size_of::<OwnedMigratedRow>()),
                );
            for row in rows {
                bytes = bytes
                    .saturating_add(
                        row.vector.capacity().saturating_mul(std::mem::size_of::<f32>()),
                    )
                    .saturating_add(row.status.capacity())
                    .saturating_add(
                        row.attrs
                            .capacity()
                            .saturating_mul(std::mem::size_of::<(String, String)>()),
                    );
                for (k, v) in &row.attrs {
                    bytes = bytes.saturating_add(k.capacity()).saturating_add(v.capacity());
                }
            }
        });
        bytes
    }

    #[test]
    fn s20_ext_p2_02_ten_thousand_single_row_384d_partitions_respect_independent_capacity_cap() {
        // Backlog concrete counterexample: 10,000 distinct partitions x 1 row of 384-dim f32.
        // With eager Vec::with_capacity(64), row arrays alone reserve ~68 MiB > 64 MiB while
        // the old len-only counter thinks it used ~16 MiB and never evicts.
        let mut pool = MigrationPartitionBufferPool::new(256, MAX_MIGRATION_BUFFER_BYTES);
        let mut flushed_rowids = Vec::with_capacity(10_000);
        let mut max_independent = 0usize;

        for i in 0..10_000usize {
            let rowid = (i + 1) as i64;
            let mut vec = vec![0.0f32; 384];
            vec[i % 384] = 1.0;
            pool.push(
                (format!("tenant-{i:05}"), "doc".to_string(), "article".to_string()),
                OwnedMigratedRow {
                    rowid,
                    vector: vec,
                    created_at: rowid,
                    status: "active".to_string(),
                    lifecycle: 0,
                    valid_from: i64::MIN,
                    valid_until: i64::MAX,
                    attrs: vec![("k".to_string(), format!("\u{1}v{i}"))],
                },
                |_s, _k, _st, buf| {
                    flushed_rowids.extend(buf.iter().map(|r| r.rowid));
                    buf.clear();
                    Ok(())
                },
            )
            .unwrap();
            if i % 100 == 99 || i == 9_999 {
                let actual = s20_independent_retained_capacity_bytes(&pool);
                max_independent = max_independent.max(actual);
                assert!(
                    actual <= MAX_MIGRATION_BUFFER_BYTES,
                    "EXT-P2-02: independent retained capacity ({actual} B) exceeded 64 MiB cap at row {i}"
                );
                assert!(
                    pool.total_bytes >= actual,
                    "EXT-P2-02: pool.total_bytes ({}) must not undercount independent capacity ({actual})",
                    pool.total_bytes
                );
            }
        }
        assert!(
            pool.peak_bytes <= MAX_MIGRATION_BUFFER_BYTES,
            "pool.peak_bytes ({}) exceeded 64 MiB",
            pool.peak_bytes
        );
        // With Vec::with_capacity(1) instead of 64, 10,000 single-row 384-dim partitions
        // (~1.9 KiB each including key & BTree overhead) stay well under 32 MiB!
        assert!(
            max_independent < 32 * 1024 * 1024,
            "EXT-P2-02: low-occupancy partitions must not eagerly over-reserve (max_independent={max_independent})"
        );
        pool.flush_all(|_s, _k, _st, buf| {
            flushed_rowids.extend(buf.iter().map(|r| r.rowid));
            buf.clear();
            Ok(())
        })
        .unwrap();
        flushed_rowids.sort_unstable();
        assert_eq!(flushed_rowids.len(), 10_000);
        assert_eq!(flushed_rowids.first().copied(), Some(1));
        assert_eq!(flushed_rowids.last().copied(), Some(10_000));
    }

    #[test]
    fn s20_ext_p2_02_overallocated_capacities_interleaved_mixed_and_tie_break_eviction() {
        // 1. Over-allocated Vec/String capacities (tiny len, large capacity) must be charged!
        let byte_cap = 16 * 1024;
        let mut pool = MigrationPartitionBufferPool::new(64, byte_cap);
        let mut flushed = Vec::new();

        for i in 0..40usize {
            let mut big_status = String::with_capacity(2048);
            big_status.push_str("ok");
            let mut big_attr_val = String::with_capacity(2048);
            big_attr_val.push_str("\u{1}x");
            let mut big_vec = Vec::with_capacity(512);
            big_vec.extend_from_slice(&[1.0f32; 4]);
            pool.push(
                (format!("p{:02}", i % 10), "doc".to_string(), "article".to_string()),
                OwnedMigratedRow {
                    rowid: (i + 1) as i64,
                    vector: big_vec,
                    created_at: i as i64,
                    status: big_status,
                    lifecycle: 0,
                    valid_from: 0,
                    valid_until: i64::MAX,
                    attrs: vec![("tag".to_string(), big_attr_val)],
                },
                |s, _k, _st, buf| {
                    flushed.extend(buf.iter().map(|r| (s.to_string(), r.rowid)));
                    buf.clear();
                    Ok(())
                },
            )
            .unwrap();
            let actual = s20_independent_retained_capacity_bytes(&pool);
            assert!(
                actual <= byte_cap,
                "independent retained capacity ({actual}) exceeded cap ({byte_cap}) at i={i}"
            );
            assert!(
                pool.total_bytes >= actual,
                "pool.total_bytes ({}) must cover actual capacities ({actual}) at i={i}",
                pool.total_bytes
            );
        }
        assert!(pool.eviction_flushes > 0, "over-allocated capacities must trigger eviction");
        assert!(pool.peak_bytes <= byte_cap);
        pool.flush_all(|s, _k, _st, buf| {
            flushed.extend(buf.iter().map(|r| (s.to_string(), r.rowid)));
            buf.clear();
            Ok(())
        })
        .unwrap();
        assert_eq!(flushed.len(), 40);

        // 2. Deterministic (bytes DESC, key ASC) tie-break and mixture of large + small partitions
        //    including growing a large partition past Vec doubling without target self-eviction bugs.
        let cap2 = 4096;
        let mut pool2 = MigrationPartitionBufferPool::new(32, cap2);
        let mut evicted_keys: Vec<String> = Vec::new();
        let mut all_flushed: Vec<(String, i64)> = Vec::new();
        let make_row = |rowid: i64, dims: usize| OwnedMigratedRow {
            rowid,
            vector: vec![0.5f32; dims],
            created_at: rowid,
            status: "a".to_string(),
            lifecycle: 0,
            valid_from: 0,
            valid_until: i64::MAX,
            attrs: Vec::new(),
        };
        // Insert two equal-size partitions "p-b" and "p-a" (same byte sizes, same key lengths).
        pool2
            .push(("p-b".into(), "d".into(), "a".into()), make_row(1, 300), |s, _, _, buf| {
                evicted_keys.push(s.to_string());
                all_flushed.extend(buf.iter().map(|x| (s.to_string(), x.rowid)));
                buf.clear();
                Ok(())
            })
            .unwrap();
        pool2
            .push(("p-a".into(), "d".into(), "a".into()), make_row(2, 300), |s, _, _, buf| {
                evicted_keys.push(s.to_string());
                all_flushed.extend(buf.iter().map(|x| (s.to_string(), x.rowid)));
                buf.clear();
                Ok(())
            })
            .unwrap();
        // Push "p-c" large enough to force exactly 1 eviction between equal-sized "p-a" and "p-b":
        // tie-break (bytes DESC, key ASC) MUST evict "p-a" before "p-b".
        pool2
            .push(("p-c".into(), "d".into(), "a".into()), make_row(3, 300), |s, _, _, buf| {
                evicted_keys.push(s.to_string());
                all_flushed.extend(buf.iter().map(|x| (s.to_string(), x.rowid)));
                buf.clear();
                Ok(())
            })
            .unwrap();
        assert_eq!(
            evicted_keys,
            vec!["p-a".to_string()],
            "equal-byte eviction tie-break must pick lexicographically smallest key (key ASC)"
        );

        // Grow "p-c" repeatedly to force Vec capacity doubling and target-flush fallback.
        for r in 4..=20i64 {
            pool2
                .push(("p-c".into(), "d".into(), "a".into()), make_row(r, 128), |s, _, _, buf| {
                    all_flushed.extend(buf.iter().map(|x| (s.to_string(), x.rowid)));
                    buf.clear();
                    Ok(())
                })
                .unwrap();
            let actual = s20_independent_retained_capacity_bytes(&pool2);
            assert!(
                actual <= cap2,
                "target partition growth exceeded cap2 ({actual} > {cap2}) at row {r}"
            );
            assert!(pool2.peak_bytes <= cap2);
        }
        pool2
            .flush_all(|s, _, _, buf| {
                all_flushed.extend(buf.iter().map(|x| (s.to_string(), x.rowid)));
                buf.clear();
                Ok(())
            })
            .unwrap();
        assert!(
            all_flushed.iter().any(|(k, r)| k == "p-b" && *r == 1),
            "partition \"p-b\" (rowid=1) must be flushed cleanly"
        );
        let mut flushed_rowids: Vec<i64> = all_flushed.iter().map(|(_, r)| *r).collect();
        flushed_rowids.sort_unstable();
        assert_eq!(
            flushed_rowids,
            (1..=20i64).collect::<Vec<_>>(),
            "exact flushed row set (1..=20) with no drops or duplicates must be preserved"
        );
    }

    #[test]
    fn s20_ext_p2_02_single_row_exceeding_max_bytes_flushes_directly_preserving_peak_and_order() {
        let byte_cap = 2048;
        let mut pool = MigrationPartitionBufferPool::new(32, byte_cap);
        let mut flushed_order: Vec<(String, i64)> = Vec::new();

        // Buffer one small row in "s1" first.
        pool.push(
            ("s1".into(), "doc".into(), "article".into()),
            OwnedMigratedRow {
                rowid: 1,
                vector: vec![1.0f32; 16],
                created_at: 1,
                status: "active".into(),
                lifecycle: 0,
                valid_from: 0,
                valid_until: i64::MAX,
                attrs: Vec::new(),
            },
            |s, _, _, buf| {
                flushed_order.extend(buf.iter().map(|r| (s.to_string(), r.rowid)));
                buf.clear();
                Ok(())
            },
        )
        .unwrap();

        // Now push a single row for "s1" whose vector + status alone is > 8 KiB (> 2 KiB cap).
        pool.push(
            ("s1".into(), "doc".into(), "article".into()),
            OwnedMigratedRow {
                rowid: 2,
                vector: vec![2.0f32; 1024], // 4096 bytes > 2048 cap
                created_at: 2,
                status: "x".repeat(4096),
                lifecycle: 0,
                valid_from: 0,
                valid_until: i64::MAX,
                attrs: vec![("k".into(), "\u{1}".to_string() + &"v".repeat(2048))],
            },
            |s, _, _, buf| {
                flushed_order.extend(buf.iter().map(|r| (s.to_string(), r.rowid)));
                buf.clear();
                Ok(())
            },
        )
        .unwrap();

        assert!(
            pool.peak_bytes <= byte_cap,
            "EXT-P2-02: retained peak_bytes ({}) must stay <= max_bytes ({byte_cap}) even on oversized single row",
            pool.peak_bytes
        );
        assert_eq!(pool.total_bytes, 0, "oversized single row must not remain buffered");
        assert_eq!(
            flushed_order,
            vec![("s1".to_string(), 1), ("s1".to_string(), 2)],
            "prior row for same partition must flush before oversized row"
        );
        pool.flush_all(|s, _, _, buf| {
            flushed_order.extend(buf.iter().map(|r| (s.to_string(), r.rowid)));
            buf.clear();
            Ok(())
        })
        .unwrap();
        assert_eq!(flushed_order.len(), 2);
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn s20_ext_p2_02_schema_40_to_41_high_partition_cardinality_parity_and_integrity() {
        let _ = crate::configure_runtime(crate::RuntimeSqliteMode::Performance);
        register_sqlite_vec_extension();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("high_cardinality_400.sqlite");
        std::fs::copy(repo_root.join("dev/fixtures/golden-0.8.35-schema40.sqlite"), &db).unwrap();

        let mut conn = Connection::open(&db).unwrap();
        let dim = 16usize;
        conn.execute_batch(
            "DROP TABLE IF EXISTS vector_default;
             DELETE FROM _fathomdb_vector_rows;
             DELETE FROM _fathomdb_vector_spans;
             DELETE FROM _fathomdb_embedder_profiles;
             INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension)
               VALUES ('default', 'test-high-card', 'rev-1', 16);
             CREATE VIRTUAL TABLE vector_default USING vec0(
               embedding float[16],
               source_type text,
               kind text,
               created_at integer,
               status text,
               lifecycle integer,
               valid_from integer,
               valid_until integer,
               scope text,
               attr_746167 text
             );",
        )
        .unwrap();

        // 400 rows interleaved across 200 distinct (scope, kind) partitions (2 rows each)
        // with varied statuses and filterable attrs.
        let total_rows = 400usize;
        let mut expected_embs = std::collections::BTreeMap::new();
        {
            let tx = conn.transaction().unwrap();
            let mut vr_stmt = tx
                .prepare("INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES (?1, ?2, ?3)")
                .unwrap();
            let mut vec_stmt = tx
                .prepare(
                    "INSERT INTO vector_default(
                        rowid, embedding, source_type, kind, created_at, status,
                        lifecycle, valid_from, valid_until, scope, attr_746167
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )
                .unwrap();
            for i in 1..=total_rows {
                let rowid = i as i64;
                let scope = format!("tenant-{:03}", i % 100);
                let kind = if (i / 100) % 2 == 0 { "doc" } else { "note" };
                let mut emb = Vec::with_capacity(dim * 4);
                for d in 0..dim {
                    let v = ((i * 19 + d * 13) % 97) as f32 / 97.0 - 0.5;
                    emb.extend_from_slice(&v.to_le_bytes());
                }
                let attr_val = if i % 2 == 0 { "\u{1}even" } else { "\u{2}b:1" };
                vr_stmt.execute(rusqlite::params![rowid, kind, rowid]).unwrap();
                vec_stmt
                    .execute(rusqlite::params![
                        rowid,
                        emb.as_slice(),
                        "article",
                        kind,
                        1_700_000_000i64 + rowid,
                        if i % 4 == 0 { "draft" } else { "active" },
                        (i % 4) as i64,
                        1_600_000_000i64,
                        1_900_000_000i64,
                        scope,
                        attr_val,
                    ])
                    .unwrap();
                expected_embs.insert(rowid, emb);
            }
            drop(vec_stmt);
            drop(vr_stmt);
            tx.commit().unwrap();
        }

        let migrated = run_staged_40_to_41_migration(&mut conn, false)
            .expect("high-cardinality 40->41 migration must succeed");
        assert_eq!(migrated, total_rows);

        let report = crate::packed_vector::PackedVectorStore::verify_integrity(&conn).unwrap();
        assert_eq!(report.live_rows, total_rows);

        for check_id in [1i64, 50, 100, 101, 200, 250, 399, 400] {
            let got: Vec<u8> = conn
                .query_row(
                    "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1",
                    [check_id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(got, expected_embs[&check_id], "embedding mismatch at rowid={check_id}");
        }
        // Verify attrs were preserved in _fathomdb_vector_chunk_attrs.
        let attr_chunks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM _fathomdb_vector_chunk_attrs WHERE attr_key = 'tag'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(attr_chunks > 0, "filterable attr 'tag' must be preserved after migration");
    }

    #[test]
    fn slice75_p75_0_ext_p2_02_high_cardinality_2048_partitions_hot_cold_eviction_roundtrip() {
        // P75-0 (EXT-P2-02): Stress MigrationPartitionBufferPool with P = 2,048 partitions under a
        // tight byte cap, interleaving hot & cold partition updates and verifying O(log P) wall
        // time (< 2 s even under taskset -c 0,1), strict peak_bytes <= cap, and 100% byte-exact
        // payload preservation across forced evictions.
        let byte_cap = 256 * 1024; // 256 KiB tight cap forcing many evictions
        let partitions = 2_048usize;
        let total_updates = 6_144usize;
        let mut pool = MigrationPartitionBufferPool::new(128, byte_cap);
        let mut expected: std::collections::HashMap<i64, (String, String, Vec<f32>, String)> =
            std::collections::HashMap::with_capacity(total_updates);
        let mut observed: std::collections::HashMap<i64, (String, String, Vec<f32>, String)> =
            std::collections::HashMap::with_capacity(total_updates);

        let started = std::time::Instant::now();
        for i in 0..total_updates {
            let rowid = (i + 1) as i64;
            // Interleave 2,048 cold partitions with 32 hot partitions receiving frequent updates.
            let p_idx = if i % 3 == 0 { i % 32 } else { i % partitions };
            let scope = format!("s{p_idx}");
            let kind = format!("k{}", p_idx % 8);
            let mut vec = vec![0.0f32; 32];
            vec[i % 32] = (i as f32) * 0.125 + 1.0;
            let attr_val = format!("\u{1}val-{i}");
            expected.insert(rowid, (scope.clone(), kind.clone(), vec.clone(), attr_val.clone()));

            pool.push(
                (scope, kind, "article".to_string()),
                OwnedMigratedRow {
                    rowid,
                    vector: vec,
                    created_at: 1_700_000_000 + rowid,
                    status: "active".to_string(),
                    lifecycle: 0,
                    valid_from: i64::MIN,
                    valid_until: i64::MAX,
                    attrs: vec![("tag".to_string(), attr_val)],
                },
                |s, k, _st, buf| {
                    for row in buf.drain(..) {
                        let attr = row
                            .attrs
                            .into_iter()
                            .find(|(ak, _)| ak == "tag")
                            .map(|(_, av)| av)
                            .unwrap_or_default();
                        let prev = observed
                            .insert(row.rowid, (s.to_string(), k.to_string(), row.vector, attr));
                        assert!(prev.is_none(), "duplicate flush for rowid={}", row.rowid);
                    }
                    Ok(())
                },
            )
            .expect("pool push");
        }
        let peak_bytes = pool.peak_bytes;
        let eviction_flushes = pool.eviction_flushes;
        pool.flush_all(|s, k, _st, buf| {
            for row in buf.drain(..) {
                let attr = row
                    .attrs
                    .into_iter()
                    .find(|(ak, _)| ak == "tag")
                    .map(|(_, av)| av)
                    .unwrap_or_default();
                let prev =
                    observed.insert(row.rowid, (s.to_string(), k.to_string(), row.vector, attr));
                assert!(prev.is_none(), "duplicate final flush for rowid={}", row.rowid);
            }
            Ok(())
        })
        .expect("pool flush_all");
        let elapsed = started.elapsed();

        assert!(
            peak_bytes <= byte_cap,
            "EXT-P2-02: peak buffered bytes ({peak_bytes}) exceeded cap ({byte_cap})",
        );
        assert!(
            eviction_flushes > 0,
            "EXT-P2-02: expected forced eviction flushes under tight cap"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "EXT-P2-02: P={partitions} eviction loop took {:?} (>= 2s quadratic regression?)",
            elapsed
        );
        assert_eq!(observed.len(), expected.len(), "row count mismatch after eviction flushes");
        assert_eq!(observed, expected, "evicted partition payloads did not round-trip identically");
    }

    #[test]
    fn step42_count_validated_active_head_slots_fails_closed_on_corrupt_blobs() {
        // Valid mixed chunk: 5 slots, active_mask = 0b0001_1101 (slots 0,2,3,4 live; slot 1 deleted),
        // lifecycle_blob = [0, 0, 1, 2, 0] => active_head_count = 2 (slots 0 and 4).
        assert_eq!(
            count_validated_active_head_slots(1, 5, 4, &[0b0001_1101], &[0, 0, 1, 2, 0]).unwrap(),
            2
        );
        // Valid all-non-head chunk: 2 slots live, both superseded/deleted => active_head_count = 0.
        assert_eq!(count_validated_active_head_slots(2, 2, 2, &[0b0000_0011], &[1, 2]).unwrap(), 0);
        // Empty chunk: 0 slots => active_head_count = 0.
        assert_eq!(count_validated_active_head_slots(3, 0, 0, &[], &[]).unwrap(), 0);

        // Negative row_count.
        assert!(count_validated_active_head_slots(1, -1, 0, &[], &[]).is_err());
        // live_count > row_count.
        assert!(count_validated_active_head_slots(1, 2, 3, &[0b11], &[0, 0]).is_err());
        // Wrong active_mask length.
        assert!(count_validated_active_head_slots(1, 2, 2, &[0b11, 0], &[0, 0]).is_err());
        // Non-zero trailing padding bit above row_count=2 (bit 2 set in 0b0000_0111).
        let pad_err =
            count_validated_active_head_slots(1, 2, 2, &[0b0000_0111], &[0, 0]).unwrap_err();
        assert!(pad_err.contains("trailing padding"), "{pad_err}");
        // Wrong lifecycle_blob length.
        assert!(count_validated_active_head_slots(1, 2, 2, &[0b11], &[0]).is_err());
        // Invalid lifecycle byte (bit >= 4).
        let lc_err = count_validated_active_head_slots(1, 2, 2, &[0b11], &[0, 4]).unwrap_err();
        assert!(lc_err.contains("invalid lifecycle_blob"), "{lc_err}");
        // active_mask popcount mismatch with live_count.
        assert!(count_validated_active_head_slots(1, 2, 1, &[0b11], &[0, 0]).is_err());
    }

    #[cfg(feature = "legacy-vec0-migrate")]
    #[test]
    fn step42_migration_upgrades_golden_41_and_rolls_back_on_fault_or_corrupt_blob() {
        crate::configure_runtime(crate::RuntimeSqliteMode::Performance).unwrap();
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let golden41 = repo_root.join("dev/fixtures/golden-0.8.39-schema41.sqlite");

        let assert_rolled_back_to_41 = |conn: &Connection, label: &str| {
            let uv: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(uv, 41, "{label}: rolled back 41->42 must remain at user_version 41");
            let has_ahc: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('_fathomdb_vector_chunks') WHERE name='active_head_count')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(!has_ahc, "{label}: rolled back 41->42 must not leave partial DDL columns");
            let has_from_id_idx: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='canonical_edges_scope_from_id_idx')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(
                has_from_id_idx,
                "{label}: rolled back 41->42 must preserve canonical_edges_scope_from_id_idx"
            );
        };

        // 1. Fault-injection rollback on 41 -> 42 leaves DB cleanly at user_version == 41.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("fault41.sqlite");
            let bak = dir.path().join("bak");
            std::fs::copy(&golden41, &db).unwrap();
            arm_migrate_before_version_stamp_hook_for_test(&db, 42, || {
                Err("injected step-42 rollback fault".to_string())
            });
            let err = run_migration_chain_for_test(&db, &bak, 42)
                .expect_err("fault hook must abort 41->42");
            assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
            let conn = Connection::open(&db).unwrap();
            assert_rolled_back_to_41(&conn, "fault-hook");
        }

        // 2. Corrupt active_mask trailing padding bit fails closed and rolls back to 41.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("corrupt_mask41.sqlite");
            let bak = dir.path().join("bak");
            std::fs::copy(&golden41, &db).unwrap();
            {
                let conn = Connection::open(&db).unwrap();
                let (cid, mut mask): (i64, Vec<u8>) = conn
                    .query_row(
                        "SELECT chunk_id, active_mask FROM _fathomdb_vector_chunks WHERE (row_count & 7) != 0 LIMIT 1",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
                *mask.last_mut().unwrap() |= 0x80;
                conn.execute(
                    "UPDATE _fathomdb_vector_chunks SET active_mask = ?1 WHERE chunk_id = ?2",
                    rusqlite::params![mask, cid],
                )
                .unwrap();
            }
            let err = run_migration_chain_for_test(&db, &bak, 42)
                .expect_err("corrupt active_mask padding bits must fail closed");
            assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
            assert!(err.message.contains("trailing padding"), "{}", err.message);
            let conn = Connection::open(&db).unwrap();
            assert_rolled_back_to_41(&conn, "corrupt-mask");
        }

        // 3. Corrupt lifecycle_blob byte fails closed and rolls back to 41.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("corrupt_lc41.sqlite");
            let bak = dir.path().join("bak");
            std::fs::copy(&golden41, &db).unwrap();
            {
                let conn = Connection::open(&db).unwrap();
                let (cid, mut lc): (i64, Vec<u8>) = conn
                    .query_row(
                        "SELECT chunk_id, lifecycle_blob FROM _fathomdb_vector_chunks WHERE row_count > 0 LIMIT 1",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
                lc[0] = 0x04;
                conn.execute(
                    "UPDATE _fathomdb_vector_chunks SET lifecycle_blob = ?1 WHERE chunk_id = ?2",
                    rusqlite::params![lc, cid],
                )
                .unwrap();
            }
            let err = run_migration_chain_for_test(&db, &bak, 42)
                .expect_err("corrupt lifecycle_blob byte must fail closed");
            assert_eq!(err.code, MigrateErrorCode::RollbackFailedOrDdlAborted);
            assert!(err.message.contains("invalid lifecycle_blob"), "{}", err.message);
            let conn = Connection::open(&db).unwrap();
            assert_rolled_back_to_41(&conn, "corrupt-lifecycle");
        }

        // 4. Clean 41 -> 42 upgrade backfills exact active_head_count & refreshes declaration_sha256,
        //    and verify_42_post rejects tampered active_head_count or tampered declaration_sha256.
        {
            let dir = tempfile::TempDir::new().unwrap();
            let db = dir.path().join("clean41.sqlite");
            let bak = dir.path().join("bak");
            std::fs::copy(&golden41, &db).unwrap();
            let outcome = run_migration_chain_for_test(&db, &bak, 42).expect("clean 41->42");
            assert_eq!(outcome.from_version, 41);
            assert_eq!(outcome.to_version, 42);
            let conn = Connection::open(&db).unwrap();
            verify_42_post(&conn).expect("verify_42_post must pass after clean 41->42");

            let mut stmt = conn
                .prepare(
                    "SELECT kind, live_count, active_head_count FROM _fathomdb_vector_chunks ORDER BY chunk_id ASC",
                )
                .unwrap();
            let chunks: Vec<(String, i64, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(
                chunks.iter().any(|(_, lc, ahc)| *ahc > 0 && *ahc < *lc),
                "expected mixed active+superseded chunk in golden 41 fixture: {chunks:?}"
            );
            assert!(
                chunks.iter().any(|(_, lc, ahc)| *ahc == 0 && *lc > 0),
                "expected all-non-head chunk in golden 41 fixture: {chunks:?}"
            );

            // Tamper active_head_count -> verify_42_post must reject.
            conn.execute(
                "UPDATE _fathomdb_vector_chunks SET active_head_count = active_head_count + 1 WHERE chunk_id = 1",
                [],
            )
            .unwrap();
            assert!(
                verify_42_post(&conn).unwrap_err().contains("active_head_count"),
                "verify_42_post must catch active_head_count drift"
            );
            conn.execute(
                "UPDATE _fathomdb_vector_chunks SET active_head_count = active_head_count - 1 WHERE chunk_id = 1",
                [],
            )
            .unwrap();
            verify_42_post(&conn).unwrap();

            // Mutate vector_retention without transitioning serving generation -> verify_42_post must reject stale declaration_sha256.
            conn.execute(
                "UPDATE _fathomdb_embedder_profiles SET vector_retention = 'active_only' WHERE profile = 'default'",
                [],
            )
            .unwrap();
            assert!(
                verify_42_post(&conn).unwrap_err().contains("declaration_sha256"),
                "verify_42_post must catch stale serving declaration_sha256"
            );
        }
    }
}
