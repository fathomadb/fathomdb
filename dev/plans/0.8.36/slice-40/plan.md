---
title: FathomDB 0.8.36 Slice 40 Plan — Schema 41 DDL, Atomic 40->41 Migration Engine, Golden Schema-40 Fixture & legacy-vec0-migrate Plumbing
status: APPROVED
target_release: 0.8.36
slice: 40
date: 2026-12-08
---

# Slice 40 Plan — Schema `41` DDL, Atomic `40 -> 41` Migration Engine, Golden Schema-40 Fixture & `legacy-vec0-migrate` Plumbing (`0.8.36`)

## 1. Slice Prep — Goals, Empirically Verified Staging Boundary & Non-Goals

### 1.1 Empirically Verified Slice 40 ↔ Slice 50 Staging Boundary

Read-only workspace audits ahead of Slice 40 uncovered two hard invariants that govern where the final `SCHEMA_VERSION = 40 -> 41` constant flip and `vector_default` removal must land so every commit on `dev/0.8.36` remains **100% GREEN**:

1. **Pending `v0.8.35` public-doc-truth gate (`scripts/check-public-doc-truth.py:261-267`):** `v0.8.35` release run `47935494216` is currently queued (receipt not yet on `origin/main`), so `dev/plans/release-state-0.8.35.json` (`published: null`, `public_docs_target_release: "0.8.35"`, `schema_version: 40`) remains the active release of record. Flipping `pub const SCHEMA_VERSION: u32 = 40` to `41` while `0.8.35` is still pending deterministically fails `check-public-doc-truth.py` (`documentation target state must declare source schema 41`) across `agent-lint-md.sh` and `agent-lint.sh`.
2. **`vec0` runtime coupling across 15+ engine modules + `fathomdb-inspector`:** Removing `vector_default` from `TABLE_MANIFEST` or dropping `sqlite-vec` from default builds before Slice 50 cuts over `open.rs`, `vector_storage.rs`, `index_projector.rs`, `projection_commit.rs`, `projection_generation.rs`, `projection_registry.rs`, `filter.rs`, `search/vector_arm.rs`, `vector_spans.rs`, `dependency_trace.rs`, `mean.rs`, `physical_erasure.rs`, `data_plane_integrity*.rs`, `logical_export*.rs`, `tc5_benchmark.rs`, and `src/inspector/` breaks every fresh `Engine::open` and existing test.

Accordingly, **Slice 40** lands and proves every Schema-`41` DDL, migration, golden-fixture, `legacy-vec0-migrate` feature-plumbing, and `ADR-0.8.34 #104` carve-out deliverable while keeping `SCHEMA_VERSION = 40`, live `vector_default`, and `sqlite-vec` non-optional so **100% of existing Rust, Python, TypeScript, Inspector, and doc/lint gates stay GREEN**. **Slice 50** then executes the atomic engine/inspector cutover, flips `SCHEMA_VERSION = 40 -> 41` (wiring `STEP_41_SQL` + `PATH_A_TABLE_MANIFEST` + `apply_41_pre_stamp` / `verify_41_post` into `MIGRATIONS`, `UPGRADE_STEPS`, `TABLE_MANIFEST`, and `ENGINE_STEPS`), drops `vector_default`, and makes `sqlite-vec` optional behind `legacy-vec0-migrate` (CLI + migration tests only).

### 1.2 Goals (`R36-05`, `H1`, `H2`, `H3`, `S4-P2`, `S4-P3`, `S4-P4`, `S5-P6`)

1. **Freeze `dev/fixtures/golden-0.8.35-schema40.sqlite` (`1.14 MiB`, strictly `<= 1.5 MiB`, cleanly closed with zero `-wal`/`-shm`/`.lock` sidecars):**
   - Generate from the live Schema-40 engine (before any Schema-41 cutover), carrying:
     - Multi-scope `canonical_nodes` (default + non-default scope) & `canonical_edges`, including at least 1 superseded node and at least 1 non-zero `lifecycle` (`1..=3`) row.
     - 1 `phase = 'queued'` + `>= 1` `phase = 'complete'` erasure request with zero `CANARY_ERASED_PII` residue on disk, clean `_fathomdb_fts_sanitation`, `_fathomdb_schema_migrations` (`user_version = 40`), and operational state.
     - Populated `vector_default` + `_fathomdb_vector_rows` (authentic Schema-40 `r.rowid == r.write_cursor` per `vector_spans::validate`, with synthetic N:1 `write_cursor` forward-compatibility tested separately in `migration_runner`) covering: an `edge_fact` vector with validity bounds (`valid_from`, `valid_until`), non-zero `lifecycle` rows (`1` pending + `2` superseded), non-default `scope` (`tenant-alpha`), a pinned `384`-d `mean_vec`, AND declared `Filterable` `attr_<hex>` columns exercising all 4 `encode_property_vec0_metadata` states (`String("alpha")` → `"\u{1}alpha"`, present empty `String("")` → `"\u{1}"`, `Bool(false)` → `"\u{2}b:0"`, `Bool(true)` → `"\u{2}b:1"`, and absent → `""`).
   - Pin its exact SHA-256 and structural invariants in `src/rust/crates/fathomdb-cli/tests/migrate_cli.rs` (`golden_0835_schema40_fixture_invariants`), matching `golden-0.8.32-schema39.sqlite`.
2. **Author & lint single-sourced Schema `41` DDL and Path A manifest entries in `fathomdb-schema`:**
   - Define an internal `macro_rules! path_a_vector_tables_sql` in `fathomdb-schema` so both `pub const PATH_A_VECTOR_TABLES_SQL: &str` and `pub const STEP_41_SQL: &str` share a single zero-duplication source of truth for the `5` `OptInVector` tables (`_fathomdb_vector_{chunks,chunk_sq8,chunk_attrs,row_loc,f32}`) and all three chunk indexes (`_fathomdb_vector_chunks_filter_idx`, `_fathomdb_vector_chunks_st_idx`, `_fathomdb_vector_chunks_open_idx`).
   - `STEP_41_SQL` carries `-- MIGRATION-ACCRETION-EXEMPTION:`, additive `ALTER TABLE _fathomdb_embedder_profiles` adding `chunk_rows INTEGER NOT NULL DEFAULT 256`, `quant_mode TEXT NOT NULL DEFAULT 'bin1_f32'`, and `model_blob BLOB`, followed by `PATH_A_VECTOR_TABLES_SQL`. Also export `pub const STEP_41_ID: &str = "S41-PATH-A-VECTOR"`, `pub const STEP_41_RUST_TAG: &str = "engine-s41-v1"`, and `pub const STEP_41_METADATA: UpgradeStepMetadata`.
   - Reuse `fathomdb_schema::PATH_A_VECTOR_TABLES_SQL` directly in `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs` (eliminating duplicate `PATH_A_TABLES_DDL` string literals; Slice 50 will also splice it into `SCHEMA_SQL`).
   - Add `pub const PATH_A_TABLE_MANIFEST: &[TableManifestEntry]` defining the `5` new `OptInVector` tables with `row_owned_cursor_column: None`, `visibility_trigger_prefix: None`, `guard_canonical_custom_triggers: true`, and `guard_projection_custom_triggers: true` (proving `(TABLE_MANIFEST.len() - 1 + PATH_A_TABLE_MANIFEST.len()) == 40` and zero name collisions).
   - Verify `STEP_41_SQL` directly in `fathomdb-schema` unit tests against `check_migration_sql(41, STEP_41_SQL)`, `check_migration_accretion`, `check_migration_logical_id_pin(41, STEP_41_SQL)`, `sql_has_unallowlisted_insert_select`, and live SQLite execution on top of Schema `40` (including `PRAGMA foreign_key_check` and fresh-row `DEFAULT` column values).
3. **Implement the fail-closed, atomic `BEGIN IMMEDIATE` `40 -> 41` Path A migration engine in `fathomdb-engine` (`migration_runner.rs` + `packed_vector/mod.rs`):**
   - **No `dead_code` warnings under `-Dwarnings`:** annotate staged Slice 40 helpers not yet referenced by `ENGINE_STEPS` with `#[cfg_attr(not(test), allow(dead_code))]` and comment `// Wired into ENGINE_STEPS in Slice 50`.
   - **No `Connection::unchecked_transaction()`:** `Connection::unchecked_transaction()` issues `BEGIN DEFERRED`, which fails inside Stage 5's `BEGIN IMMEDIATE` transaction (`cannot start a transaction within a transaction`). Instead, because `rusqlite::Transaction<'_>: Deref<Target = Connection>`, implement `PackedVectorStore::upsert_batch_with_source_type_on_conn(conn: &Connection, ...)` using explicit SQLite `SAVEPOINT` / `RELEASE SAVEPOINT` / `ROLLBACK TO SAVEPOINT` + `RELEASE SAVEPOINT` (and delegate `upsert_batch_with_source_type(&mut Transaction, ...)` to it).
   - **Pin `_fathomdb_vector_chunk_attrs` value encoding contract for Slice 40 & Slice 50:** `_fathomdb_vector_chunk_attrs` values carry exact `encode_property_vec0_metadata` prefixes (`"\u{1}..."` for `String`, including `"\u{1}"` for present empty `String("")`; `"\u{2}b:0"` / `"\u{2}b:1"` for `Bool`) across both migrated rows and Slice 50's live writes/queries, while empty `""` / `NULL` represents absence (`None`).
   - Implement `pub(crate) fn apply_41_pre_stamp(conn: &Connection) -> Result<(), MigrateError>`:
     - Checks whether `vector_default` exists in `sqlite_master`.
     - If `vector_default` exists (even with `0` rows):
       1. Reads the `'default'` row from `_fathomdb_embedder_profiles`; **fails closed** if missing, if `dimension <= 0`, if `vector_partition_dimension(conn)` returns `None` or disagrees with `dimension`, if `mean_vec` is `Some` with `blob.len() != dim * 4` or non-finite floats, or if `mean_vec.is_some() && !identity_requires_mean_centering(&identity)`.
       2. Discovers all live `attr_<hex>` columns via `vector_storage::actual_vector_attr_columns(conn)` and decodes each via `vector_storage::decode_attr_vec0_column`; **fails closed** on any malformed `attr_*` column name or duplicate decoded attribute name.
       3. Reads all rows from `vector_default` (`rowid, embedding, source_type, kind, created_at, status, lifecycle, valid_from, valid_until, scope [, attr_<hex>...] ORDER BY rowid ASC`) and joins/validates against `_fathomdb_vector_rows` (failing closed if any `vector_default.rowid` is missing from `_fathomdb_vector_rows` or vice versa, so `write_cursor` and `vector_rowid` bijection holds strictly).
       4. Validates every row's `embedding.len() == dim * 4` and finite floats; validates every non-empty `attr_<hex>` value begins with `"\u{1}"` or equals `"\u{2}b:0"` / `"\u{2}b:1"` (failing closed on corrupt/untagged values), mapping `""` / `NULL` to absent (`None`).
       5. Packs rows deterministically grouped by `(scope, kind, source_type)` via `PackedVectorStore::upsert_batch_with_source_type_on_conn` (explicit SQLite `SAVEPOINT`), honoring `_fathomdb_embedder_profiles.mean_vec`, `chunk_rows = 256`, and `quant_mode`.
       6. Calls `PackedVectorStore::verify_integrity(conn)` and asserts `report.live_rows == source_vec0_count` before touching `vector_default`.
       7. Executes `DELETE FROM vector_default;` (zeroing `vec0` shadow pages under `PRAGMA secure_delete = ON`) followed by `DROP TABLE vector_default;`.
     - If `vector_default` does not exist (`embedder = None` thin store): asserts `_fathomdb_vector_rows` has `0` rows (failing closed if orphaned rows exist without `vector_default`), validates any `'default'` profile row if present, and succeeds as a clean `0`-vector no-op.
   - Implement `pub(crate) fn verify_41_post(conn: &Connection) -> Result<(), MigrateError>`:
     - Runs core schema invariants + exact `sqlite_master` table-classification audit against `(TABLE_MANIFEST \ {"vector_default"}) ∪ PATH_A_TABLE_MANIFEST`, verifying:
       - `vector_default` and all `vector_default_*` shadows are absent from `sqlite_master`.
       - All `5` `_fathomdb_vector_*` tables and `_fathomdb_embedder_profiles` Path A columns exist unconditionally (even on `embedder = None` stores), with zero unclassified tables (collapses cleanly to `validate_schema_invariants(conn, 41)` in Slice 50 once `TABLE_MANIFEST` swaps).
     - Runs unconditional `COUNT(*)` + two-way `LEFT JOIN ... WHERE ... IS NULL` anti-joins proving exact `1:1` rowid-set bijection `_fathomdb_vector_rows.rowid <-> _fathomdb_vector_row_loc.rowid <-> _fathomdb_vector_f32.rowid` (including at `0` rows).
     - Calls `PackedVectorStore::verify_integrity(conn)` whenever a `'default'` profile row exists (and when no `'default'` profile row exists, asserts all `5` `_fathomdb_vector_*` tables have `0` rows).
   - Provide `#[cfg(test)] pub(crate) fn run_staged_40_to_41_migration(conn: &mut Connection, fail_after_pack: bool) -> Result<usize, MigrateError>` mirroring Stage 5 & Stage 6 faithfully (`PRAGMA secure_delete = ON`, `PRAGMA foreign_keys = OFF`, `BEGIN IMMEDIATE`, `STEP_41_SQL`, `apply_41_pre_stamp`, optional injected failure, `_fathomdb_schema_migrations` row insert with `step_id = 41` + `ddl_sha256`, `PRAGMA user_version = 41`, `COMMIT`, `PRAGMA foreign_keys = ON`, `PRAGMA foreign_key_check`, `PRAGMA integrity_check`, `verify_41_post`), tested across:
     - Multi-hop chain `golden-0.8.30-schema37.sqlite` upgraded via `MigrationChainRunner` (`37 -> 38 -> 39 -> 40`, exercising `apply_39_pre_stamp`'s `vector_default` recreation) followed by staged `40 -> 41`.
     - All remaining golden fixtures (`golden-0.8.31-schema38.sqlite`, `golden-0.8.32-schema39.sqlite` migrated to `40` first, and `golden-0.8.35-schema40.sqlite` directly): `1:1` vector/metadata/`mean_vec`/decoded `attr_<hex>` parity (including `String("")` vs. absent vs. `Bool(false)`), `PackedVectorStore::verify_integrity`, zero `vector_default*` tables remaining, and `PRAGMA secure_delete = ON` + `wal_checkpoint(TRUNCATE)` + `VACUUM` byte canary proving zero deleted `vec0` canary residue.
     - Multi-`vector_rowid` sharing one `write_cursor` lossless migration (no `UNIQUE(write_cursor)` on `_fathomdb_vector_row_loc` / `_fathomdb_vector_f32`).
     - Injected mid-migration fault (`fail_after_pack = true`): atomic `BEGIN IMMEDIATE` rollback leaves `PRAGMA user_version == 40`, zero partial `_fathomdb_vector_*` tables, and intact `vector_default`.
     - `embedder = None` store (no `vector_default` table): migrates cleanly to `41` with all `5` empty Path A tables verified.
     - Negative fail-closed unit tests for `apply_41_pre_stamp` & `verify_41_post` (missing profile when `vector_default` exists, dimension mismatch, corrupt `attr_<hex>` value without valid `\u{1}`/`\u{2}b:` prefix, and disjoint `vector_rowid` anti-join detection).
4. **Wire `legacy-vec0-migrate` feature plumbing & `ADR-0.8.34 #104` `< 41` SDK `migrate=True` carve-out (`H2`):**
   - Add `legacy-vec0-migrate = []` to `src/rust/crates/fathomdb-engine/Cargo.toml` (keeping `default = []` and `sqlite-vec = "=0.1.9"` non-optional until Slice 50 cutover), `legacy-vec0-migrate = ["fathomdb-engine/legacy-vec0-migrate"]` to `src/rust/crates/fathomdb/Cargo.toml`, and `fathomdb = { workspace = true, features = ["operator", "legacy-vec0-migrate"] }` in `src/rust/crates/fathomdb-cli/Cargo.toml` ONLY (zero forwarding on `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, or `fathomdb-inspector`).
   - **Avoid Cargo `--workspace` feature-unification split-brain & place check in Stage 2:**
     - Introduce `pub(crate) enum MigrateCaller { Cli, SdkOptIn }` and thread it through `run_migration_chain_with_policy_and_verifier_locked` → `run_stage2_readonly_preflights`.
     - Implement `pub(crate) fn check_legacy_vec0_migrate_policy(caller: MigrateCaller, seen: u32, target_version: u32, legacy_vec0_enabled: bool) -> Result<(), MigrateError>` and call it inside `run_stage2_readonly_preflights` **after** `if seen == target_version { return Ok(...); }` and **before** Stage 3–5 backup creation, populating `seen_version: Some(seen)`:
       - `MigrateCaller::SdkOptIn`: **unconditionally** rejects `seen < 41 && target_version >= 41` (independent of Cargo `--workspace` feature unification!), returning `MigrateErrorCode::UnsupportedVersion` with `seen_version: Some(seen)` and CLI upgrade guidance (`fathomdb migrate --backup-dir <dir> <db_path>`).
       - `MigrateCaller::Cli`: allows `seen < 41 && target_version >= 41` **iff** `legacy_vec0_enabled == true`, otherwise returns `MigrateErrorCode::UnsupportedVersion` with `seen_version: Some(seen)` explaining the binary was built without `legacy-vec0-migrate`.
       - Preserves all existing `37..=39 -> 40` SDK `migrate=True` tests in Slice 40 (`target_version == 40`), preserves zero-backup no-op when `seen == target_version`, and activates the `< 41` carve-out automatically the moment Slice 50 flips `SCHEMA_VERSION = 41`.
   - **Preserve CLI upgrade guidance across all 3 SDKs without breaking governed error enums:**
     - Update `EngineOpenError::Display` (`src/rust/crates/fathomdb-engine/src/errors.rs`) for `Self::IncompatibleSchemaVersion { seen, supported }` so when `(37..41).contains(seen) && *supported >= 41` it appends `; use \`fathomdb migrate --backup-dir <dir> <db_path>\` to upgrade pre-41 databases` (leaving existing `seen < 37` and `supported <= 40` formatting 100% unchanged!).
     - Update `src/rust/crates/fathomdb-py/src/errors.rs` (`IncompatibleSchemaVersion`) and `src/rust/crates/fathomdb-napi/src/errors.rs` (`IncompatibleSchemaVersion`) to format via `err.to_string()` (preserving `ErrorKind::IncompatibleSchemaVersion` / `IncompatibleSchemaVersionError` / `CODE_INCOMPATIBLE_SCHEMA_VERSION` and `{ seen, supported }` metadata fields with zero governed-surface break).
   - **Module-boundary policy (`16`-config / `128`-point `u128` cap):** do **not** add a 9th `configuration-case` to `dev/tools/module-boundary-policy.txt`; fold `legacy-vec0-migrate` into line 19's existing migration case:
     `configuration-case migration migration-test-hooks,legacy-vec0-migrate`
     (retains `8 + 8 = 16` configurations = `128 / 128` points).
   - Regenerate `scripts/test-feature-matrix.toml` via `python3 scripts/lib/test_targets.py --write-matrix` and verify `scripts/test-feature-complete.sh --write-matrix` has zero `[[extra]]` drift.
5. **Documentation & ADR lockstep (`H2`, `S4-P4`, `S4-P7`):**
   - Record the `ADR-0.8.34 #104` `< 41` SDK `migrate=True` carve-out addendum in `dev/adr/ADR-0.8.34-standing-migration-and-day2-maintenance.md` and `dev/adr/ADR-0.6.0-decision-index.md` (`#104` amended by `#105`).
   - Reconcile `dev/design/schema-management/design.md` (document Tier B in-place `40 -> 41` Path A migration, `encode_property_vec0_metadata` value contract on `_fathomdb_vector_chunk_attrs`, `legacy-vec0-migrate` CLI-only boundary, and `golden-0.8.35-schema40.sqlite`).
   - Update `dev/plans/0.8.36/plan.md` Slice 40 & Slice 50 notes to record the verified staging handoff.

### 1.3 Non-Goals (Deferred to Slices 50–70)

- Do **not** flip `SCHEMA_VERSION` from `40` to `41` yet (deferred to Slice 50 atomic engine/inspector cutover, synchronized with `v0.8.35` receipt / `check-public-doc-truth.py`).
- Do **not** remove `vector_default` from live `TABLE_MANIFEST` or `open.rs` yet (Slice 50).
- Do **not** make `sqlite-vec` optional or modify `scripts/tests/test_sqlite_dependency_contract.sh` yet (Slice 50).
- Do **not** rename `--rebuild-vec0` / `CorruptionLocator::Vec0ShadowRow` or supersede `dev/design/vector.md` (Slice 50).
- Do **not** touch `dev/plans/release-state-0.8.35.json`, `STATUS-0.8.35.md`, or bump crate versions from `0.8.35` (Slice 70).

## 2. Requirements & Acceptance Criteria

- **Requirement:** `R36-05` (Schema `41` single-sourced DDL & `OptInVector` manifest definitions, `golden-0.8.35-schema40.sqlite`, fail-closed atomic `BEGIN IMMEDIATE` `40 -> 41` `migration_runner` packing + `DELETE`/`DROP` + fault rollback + `secure_delete` canary, `legacy-vec0-migrate` CLI-only feature plumbing, and `ADR-0.8.34 #104` `< 41` SDK carve-out with preserved CLI guidance across Rust/Python/TypeScript).
- **Acceptance criteria:**
  1. `dev/fixtures/golden-0.8.35-schema40.sqlite` exists (`1.14 MiB`, strictly `<= 1.5 MiB`, zero sidecars, zero `CANARY_ERASED_PII` residue), passes `cargo test --locked --offline -p fathomdb-cli --test migrate_cli golden_0835_schema40_fixture_invariants` with pinned SHA-256, exercises `edge_fact` with validity bounds, non-zero `lifecycle` (`1` pending + `2` superseded), non-default `scope` (`tenant-alpha`), pinned `mean_vec`, and all 4 `Filterable` `attr_<hex>` states (`String("alpha")`, `String("")`, `Bool(false)`, `Bool(true)`, absent), and migrates losslessly under `run_staged_40_to_41_migration`.
  2. `cargo test --locked --offline -p fathomdb-schema` passes all existing tests plus new `step41_sql_passes_migration_lint_and_schema_41_manifest_invariants` tests verifying `check_migration_sql(41, STEP_41_SQL)`, `check_migration_accretion`, `check_migration_logical_id_pin(41, STEP_41_SQL)`, `sql_has_unallowlisted_insert_select`, `40`-table combined manifest count (`36 - 1 + 5 == 40`), `row_owned_cursor_column == None` on all 5 `PATH_A_TABLE_MANIFEST` entries, and live SQLite DDL execution on top of Schema `40`.
  3. `cargo test --locked --offline -p fathomdb-engine --lib migration_runner` passes new tests verifying:
     - Multi-hop `37 -> 38 -> 39 -> 40 -> 41` chain on `golden-0.8.30-schema37.sqlite` (via `MigrationChainRunner` + `run_staged_40_to_41_migration`), plus staged `40 -> 41` on `golden-0.8.31-schema38.sqlite`, `golden-0.8.32-schema39.sqlite`, and `golden-0.8.35-schema40.sqlite` with `1:1` vector, metadata, `mean_vec`, and decoded `attr_<hex>` parity (including `String("")` vs. absent vs. `Bool(false)`), `PackedVectorStore::verify_integrity`, exact `1:1` rowid-set anti-join bijection, and zero `vector_default*` tables remaining.
     - Multi-`vector_rowid` sharing one `write_cursor` migrates losslessly (no `UNIQUE(write_cursor)` on `_fathomdb_vector_row_loc`/`_fathomdb_vector_f32`).
     - `PRAGMA secure_delete = ON` + `wal_checkpoint(TRUNCATE)` + `VACUUM` byte canary proves zero legacy `vector_default` canary bytes survive migration.
     - Injected mid-migration fault (`fail_after_pack = true`) rolls back `BEGIN IMMEDIATE` atomically (`user_version == 40`, zero partial `_fathomdb_vector_*` tables, `vector_default` intact).
     - `embedder = None` store (without `vector_default`) migrates cleanly to Schema `41` with all `5` empty Path A tables verified.
     - Fail-closed negative cases: missing `'default'` profile when `vector_default` exists, dimension mismatch, corrupt `attr_<hex>` value without valid `\u{1}`/`\u{2}b:` prefix, and disjoint `vector_rowid` anti-join detection.
     - `check_legacy_vec0_migrate_policy` (`MigrateCaller::SdkOptIn` unconditionally rejects `37..=40 -> 41` even if `legacy_vec0_enabled == true`, allows `41 -> 42`; `MigrateCaller::Cli` rejects `37..=40 -> 41` iff `!legacy_vec0_enabled` and allows iff `legacy_vec0_enabled == true`) AND `EngineOpenError::IncompatibleSchemaVersion` Display includes `fathomdb migrate` guidance for `(37..41, >= 41)` while leaving `(<= 40, 40)` untouched.
  4. All existing workspace gates pass **100% GREEN**:
     - `bash scripts/agent-lint-migrations.sh`
     - `bash scripts/check-module-boundaries.sh`
     - `bash scripts/check-governed-surface-pin.sh`
     - `python3 scripts/check-test-target-coverage.py`
     - `bash scripts/test-feature-complete.sh --check` (or equivalent non-mutating check)
     - `bash scripts/tests/test_sqlite_dependency_contract.sh`
     - `cargo test --locked --offline -p fathomdb-sdk --test opt_in_migrate`
     - `cargo test --locked --offline -p fathomdb-cli --test migrate_cli`
     - `cargo clippy --workspace --all-targets --offline -- -D warnings && cargo fmt --check`
     - `RUSTFLAGS="-Dwarnings" cargo check --release --offline -p fathomdb-engine --lib --tests --features test-hooks,operator`
     - `python3 scripts/check-public-doc-truth.py && bash scripts/agent-lint-md.sh && bash scripts/agent-lint.sh`

## 3. Exact File-by-File Implementation Plan

### 3.1 Golden Schema-40 Fixture

- `dev/fixtures/golden-0.8.35-schema40.sqlite` (generated once using the live Schema-40 `fathomdb-engine`, cleanly closed with `PRAGMA wal_checkpoint(TRUNCATE)` and `VACUUM`, `1.14 MiB` / strictly `<= 1.5 MiB`, zero sidecar files, frozen and verified byte-identical to its pinned SHA-256).
- `src/rust/crates/fathomdb-cli/tests/migrate_cli.rs`: add `GOLDEN_SCHEMA_40_SHA256`, `golden_schema_40_path()`, and `golden_0835_schema40_fixture_invariants`.

### 3.2 `fathomdb-schema` Single-Sourced Schema `41` DDL & Path A Manifest Definitions

- `src/rust/crates/fathomdb-schema/src/schema/migrations.rs`: define `macro_rules! path_a_vector_tables_sql`, `pub const PATH_A_VECTOR_TABLES_SQL: &str`, `pub const STEP_41_ID`, `pub const STEP_41_RUST_TAG`, `pub const STEP_41_SQL` (with `-- MIGRATION-ACCRETION-EXEMPTION:`, additive `_fathomdb_embedder_profiles` columns, and `path_a_vector_tables_sql!()`), and `pub const STEP_41_METADATA: UpgradeStepMetadata`.
- `src/rust/crates/fathomdb-schema/src/schema/manifest.rs`: define `pub const PATH_A_TABLE_MANIFEST: &[TableManifestEntry]` (`5` `OptInVector` entries with `row_owned_cursor_column: None`).
- `src/rust/crates/fathomdb-schema/src/schema/mod.rs`: re-export `PATH_A_VECTOR_TABLES_SQL`, `STEP_41_SQL`, `STEP_41_ID`, `STEP_41_RUST_TAG`, `STEP_41_METADATA`, `PATH_A_TABLE_MANIFEST`.
- `src/rust/crates/fathomdb-schema/src/lib.rs`: add unit tests validating `STEP_41_SQL` against `check_migration_sql(41, STEP_41_SQL)`, `check_migration_accretion`, `check_migration_logical_id_pin(41, STEP_41_SQL)`, `sql_has_unallowlisted_insert_select`, `PATH_A_TABLE_MANIFEST` invariants (`40`-table combined count, zero duplicates, `OptInVector`, `row_owned_cursor_column: None`), and executing `STEP_41_SQL` cleanly on top of a freshly migrated Schema-40 SQLite connection.

### 3.3 `fathomdb-engine` Atomic `40 -> 41` Migration & SDK Carve-Out

- `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs`:
  - Replace duplicated `PATH_A_TABLES_DDL` with `fathomdb_schema::PATH_A_VECTOR_TABLES_SQL`.
  - Add `&Connection`-callable `upsert_batch_with_source_type_on_conn(conn: &Connection, ...)` using explicit SQLite `SAVEPOINT fathomdb_packed_upsert` / `RELEASE SAVEPOINT` / `ROLLBACK TO SAVEPOINT` + `RELEASE SAVEPOINT` (never `Connection::unchecked_transaction()`), with `upsert_batch_with_source_type(&mut Transaction, ...)` delegating directly to it.
- `src/rust/crates/fathomdb-engine/src/migration_runner.rs`:
  - Add `pub(crate) enum MigrateCaller { Cli, SdkOptIn }` and thread it through `run_migration_chain_with_policy_and_verifier_locked` → `run_stage2_readonly_preflights`.
  - Add `pub(crate) fn check_legacy_vec0_migrate_policy(caller: MigrateCaller, seen: u32, target_version: u32, legacy_vec0_enabled: bool) -> Result<(), MigrateError>` and invoke it inside `run_stage2_readonly_preflights` right after `if seen == target_version` with `seen_version: Some(seen)`.
  - Add `#[cfg_attr(not(test), allow(dead_code))]` `pub(crate) fn apply_41_pre_stamp(conn: &Connection) -> Result<(), MigrateError>` and `pub(crate) fn verify_41_post(conn: &Connection) -> Result<(), MigrateError>` with full fail-closed checks and `1:1` rowid-set anti-join bijection + `sqlite_master` audit against `(TABLE_MANIFEST \ {"vector_default"}) ∪ PATH_A_TABLE_MANIFEST`.
  - Add `#[cfg(test)] pub(crate) fn run_staged_40_to_41_migration(...)` mirroring Stage 5 & Stage 6 faithfully and full RED → GREEN unit tests covering all 4 golden fixtures (`37..=40`, including multi-hop `37 -> 38 -> 39 -> 40 -> 41`), multi-`vector_rowid` per `write_cursor`, `PRAGMA secure_delete = ON` byte canary, injected-fault atomic rollback, `embedder = None` empty store, negative fail-closed tests, and `check_legacy_vec0_migrate_policy`.
- `src/rust/crates/fathomdb-engine/src/errors.rs`, `src/rust/crates/fathomdb-py/src/errors.rs`, `src/rust/crates/fathomdb-napi/src/errors.rs`:
  - Append CLI upgrade guidance (`fathomdb migrate --backup-dir <dir> <db_path>`) in `EngineOpenError::Display` when `(37..41).contains(seen) && *supported >= 41`, and forward `err.to_string()` in Python/NAPI `IncompatibleSchemaVersion` mappers.

### 3.4 `legacy-vec0-migrate` Feature Plumbing & Docs Lockstep

- `src/rust/crates/fathomdb-engine/Cargo.toml`: add `legacy-vec0-migrate = []` (keeping `default = []` and `sqlite-vec = "=0.1.9"` non-optional until Slice 50).
- `src/rust/crates/fathomdb/Cargo.toml`: add `legacy-vec0-migrate = ["fathomdb-engine/legacy-vec0-migrate"]`.
- `src/rust/crates/fathomdb-cli/Cargo.toml`: update `fathomdb = { workspace = true, features = ["operator", "legacy-vec0-migrate"] }`.
- `dev/tools/module-boundary-policy.txt`: fold `legacy-vec0-migrate` into line 19's existing migration case: `configuration-case migration migration-test-hooks,legacy-vec0-migrate` (keeping `16 / 16` configurations = `128 / 128` points).
- `scripts/test-feature-matrix.toml`: regenerate via `python3 scripts/lib/test_targets.py --write-matrix` and verify against `scripts/test-feature-complete.sh`.
- `dev/adr/ADR-0.8.34-standing-migration-and-day2-maintenance.md`, `dev/adr/ADR-0.6.0-decision-index.md`, `dev/design/schema-management/design.md`, `dev/plans/0.8.36/plan.md`: record the `ADR-0.8.34 #104` `< 41` SDK carve-out, Tier B `40 -> 41` Path A migration design, `_fathomdb_vector_chunk_attrs` `encode_property_vec0_metadata` value contract, `golden-0.8.35-schema40.sqlite`, and Slice 40 → Slice 50 atomic cutover handoff.

## 4. TDD Execution Order (RED → GREEN → Refactor)

1. **Freeze `golden-0.8.35-schema40.sqlite` & add pinned SHA-256 fixture test (`migrate_cli.rs`).**
2. **RED `fathomdb-schema` tests** (`step41_sql_passes_migration_lint_and_schema_41_manifest_invariants`) → implement `PATH_A_VECTOR_TABLES_SQL`, `STEP_41_SQL`, `STEP_41_METADATA`, and `PATH_A_TABLE_MANIFEST` → **GREEN**.
3. **RED `fathomdb-engine` `migration_runner` & `errors` tests** (multi-hop `37 -> 41`, all 4 golden fixtures `37..=40` → `41`, multi-`vector_rowid`, `secure_delete` byte canary, injected fault rollback, `embedder = None`, negative fail-closed tests, `check_legacy_vec0_migrate_policy` with `MigrateCaller::{Cli,SdkOptIn}`, and `EngineOpenError::IncompatibleSchemaVersion` Display) → implement `upsert_batch_with_source_type_on_conn`, `apply_41_pre_stamp`, `verify_41_post`, `MigrateCaller` + `check_legacy_vec0_migrate_policy`, and Python/NAPI error message forwarding → **GREEN**.
4. **Apply `legacy-vec0-migrate` feature plumbing, `module-boundary-policy.txt` line-19 fold, `test-feature-matrix.toml`, and ADR/design doc updates.**
5. **Run all verification gates (§ 2), obtain `gemini-4-carbon-medium` adversarial diff review (`VERDICT: APPROVE`), write `dev/plans/0.8.36/slice-40/status.md`, and commit cleanly on `dev/0.8.36`.**
