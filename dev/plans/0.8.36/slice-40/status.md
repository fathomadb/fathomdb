---
title: FathomDB 0.8.36 Slice 40 Status — Schema 41 DDL, Atomic 40->41 Migration Engine, Golden Schema-40 Fixture & legacy-vec0-migrate Plumbing
status: CLOSED
target_release: 0.8.36
slice: 40
date: 2026-12-08
---

# Slice 40 Status — Schema `41` DDL, Atomic `40 -> 41` Migration Engine, Golden Schema-40 Fixture & `legacy-vec0-migrate` Plumbing (`0.8.36`)

## Summary

- **Plan:** [plan.md](plan.md) (`APPROVED` by `gemini-4-carbon-medium` adversarial plan review on board `#16` after resolving 4 P1 blockers and 3 P2 hardening items from `#14`).
- **Deliverables completed:**
  1. **Frozen `dev/fixtures/golden-0.8.35-schema40.sqlite` (`1,196,032` bytes = `1.14 MiB`, `<= 1.5 MiB`, SHA-256 `53e23f16cbb05861519bc27df950898b3e14385a88ff93e2a771196baa5e92a9`):**
     - Generated from the live Schema-40 `fathomdb-engine` with zero `-wal`/`-shm`/`.lock` sidecars, zero `CANARY_ERASED_PII` raw bytes, clean `_fathomdb_fts_sanitation`, `1` `phase = 'queued'` + `1` `phase = 'complete'` erasure request, all 16 core tables populated, pinned `384`-d `mean_vec`, multi-scope (`""`, `"tenant-alpha"`), non-zero `lifecycle` (`1` pending, `2` superseded), `edge_fact` with validity bounds, and all 4 `Filterable` `attr_<hex>` metadata states (`String("alpha")`, present empty `String("")` → `"\u{1}"`, `Bool(false)` → `"\u{2}b:0"`, `Bool(true)` → `"\u{2}b:1"`, absent → `""`).
     - Pinned and verified in `src/rust/crates/fathomdb-cli/tests/migrate_cli.rs` (`golden_0835_schema40_fixture_invariants`).
  2. **Single-sourced Schema `41` DDL & `OptInVector` manifest in `fathomdb-schema`:**
     - Added `macro_rules! path_a_vector_tables_sql`, `PATH_A_VECTOR_TABLES_SQL`, `STEP_41_ID`, `STEP_41_RUST_TAG`, `STEP_41_SQL` (with `-- MIGRATION-ACCRETION-EXEMPTION:` and additive `_fathomdb_embedder_profiles` columns `chunk_rows`, `quant_mode`, `model_blob`), `STEP_41_METADATA` (canonical SHA-256 pinned), `check_migration_sql`, and `PATH_A_TABLE_MANIFEST` (`5` `OptInVector` tables with `row_owned_cursor_column: None`, proving `36 - 1 + 5 == 40`).
     - Reused `fathomdb_schema::PATH_A_VECTOR_TABLES_SQL` directly in `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs` (zero DDL duplication).
     - Verified by `step41_sql_passes_migration_lint_and_schema_41_manifest_invariants` (`fathomdb-schema/src/lib.rs`) and `staged_step41_sql_and_metadata_pass_all_lint_invariants` (`fathomdb-schema/tests/migration_lint.rs`).
  3. **Fail-closed atomic `BEGIN IMMEDIATE` `40 -> 41` migration engine & `SAVEPOINT` upsert:**
     - Refactored `PackedVectorStore::upsert_batch_with_source_type` to delegate to `&Connection`-callable `upsert_batch_with_source_type_on_conn` using explicit SQLite `SAVEPOINT` / `RELEASE` / `ROLLBACK TO` (never `Connection::unchecked_transaction`).
     - Implemented staged `apply_41_pre_stamp` / `apply_41_pre_stamp_hook` and `verify_41_post` in `src/rust/crates/fathomdb-engine/src/migration_runner.rs` (with `#[cfg_attr(not(test), allow(dead_code))]` for Slice 50 wiring into `ENGINE_STEPS`), proving:
       - Multi-hop `37 -> 38 -> 39 -> 40 -> 41` (`golden-0.8.30-schema37.sqlite`) plus staged `40 -> 41` across `golden-0.8.31-schema38.sqlite`, `golden-0.8.32-schema39.sqlite`, and `golden-0.8.35-schema40.sqlite` with `1:1` vector, metadata, `mean_vec`, and decoded `attr_<hex>` parity, `PackedVectorStore::verify_integrity`, exact `1:1` rowid-set anti-join bijection, and `PRAGMA secure_delete = ON` byte canary (`1` live Path A copy / `0` zombie `vec0` copies before `VACUUM`; `0` bytes after deletion).
       - Lossless multi-`vector_rowid` per `write_cursor` migration (`N:1` forward compatibility).
       - Atomic `BEGIN IMMEDIATE` rollback on mid-migration fault (`user_version == 40`, zero partial Path A tables, intact `vector_default`).
       - Clean `embedder = None` migration (both empty `0`-row `vector_default` and thin store with no `vector_default` / no `'default'` profile).
       - Fail-closed negative invariants (missing profile, dimension mismatch, corrupt untagged `attr_<hex>` value, disjoint `vector_rowid` anti-join detection).
  4. **`legacy-vec0-migrate` CLI-only feature plumbing & `ADR-0.8.34 #104` `< 41` SDK carve-out:**
     - Added `legacy-vec0-migrate = []` on `fathomdb-engine`, `legacy-vec0-migrate = ["fathomdb-engine/legacy-vec0-migrate"]` on `fathomdb`, enabled `features = ["operator", "legacy-vec0-migrate"]` on `fathomdb-cli` ONLY, folded `legacy-vec0-migrate` into line 19 of `dev/tools/module-boundary-policy.txt` (`128 / 128` reviewed configurations), and regenerated `scripts/test-feature-matrix.toml`.
     - Threaded `MigrateCaller::{Cli, SdkOptIn}` into `run_stage2_readonly_preflights` (`check_legacy_vec0_migrate_policy`), refusing `SdkOptIn` `< 41 -> >= 41` unconditionally (immune to Cargo `--workspace` feature unification), appending `fathomdb migrate --backup-dir <dir> <db_path>` guidance in `EngineOpenError::IncompatibleSchemaVersion` Display for `(37..41, >= 41)`, and forwarding `err.to_string()` in `fathomdb-py` and `fathomdb-napi`.
     - Reconciled `dev/adr/ADR-0.8.34-standing-migration-and-day2-maintenance.md`, `dev/adr/ADR-0.6.0-decision-index.md`, `dev/design/schema-management/design.md`, and `dev/plans/0.8.36/plan.md`.
- **Handoff to Slice 50:** `SCHEMA_VERSION` stays `40`, `vector_default` stays live, and `sqlite-vec` stays non-optional in Slice 40 so 100% of existing Rust/Python/TypeScript/Inspector/docs gates remain green. Slice 50 flips `SCHEMA_VERSION = 40 -> 41`, swaps `vector_default` out of `TABLE_MANIFEST` for `PATH_A_TABLE_MANIFEST`, wires `STEP_41_METADATA` / `apply_41_pre_stamp_hook` / `verify_41_post` into `MIGRATIONS` / `UPGRADE_STEPS` / `ENGINE_STEPS`, and makes `sqlite-vec` optional behind `legacy-vec0-migrate`.

## Verification Evidence

- **Adversarial Plan Review (`gemini-4-carbon-medium`):** `VERDICT: APPROVE` (board `#16`, after resolving 4 P1 blockers and 3 P2 hardening items from `#14`).
- **Adversarial Diff Review (`gemini-4-carbon-medium`):** `VERDICT: APPROVE` (board `#20`, after resolving 1 P1 rustdoc splice, 2 P2 items [`migrate_cli.rs` Slice-50 `vec0` registration & `with_savepoint` `RELEASE SAVEPOINT` error cleanup], and 1 Nit from `#18`).
- **Tests & Gates (all exit `0`):**
  - `cargo test --locked --offline -p fathomdb-schema` (`6/6` lib + `3/3` `migration_lint` + all schema integration tests)
  - `cargo test --locked --offline -p fathomdb-engine --lib migration_runner` (`7/7` pass: multi-hop `37 -> 38 -> 39 -> 40 -> 41`, all 4 golden fixtures `37..=40 -> 41`, `PRAGMA secure_delete = ON` byte canary, multi-`vector_rowid` per `write_cursor`, injected fault atomic rollback, `embedder = None` both shapes, fail-closed negative invariants, `MigrateCaller` policy & `IncompatibleSchemaVersion` Display)
  - `cargo test --locked --offline -p fathomdb-engine --lib packed_vector` (`9/9` pass with `SAVEPOINT` `upsert_batch_with_source_type_on_conn`)
  - `cargo test --locked --offline -p fathomdb-sdk --test opt_in_migrate` (`4/4` pass)
  - `cargo test --locked --offline -p fathomdb-cli --test migrate_cli` (`13/13` pass including `golden_0835_schema40_fixture_invariants`)
  - `cargo clippy --workspace --all-targets --offline -- -D warnings && cargo fmt --check`
  - `RUSTFLAGS="-Dwarnings" cargo check --release --offline -p fathomdb-engine --lib --tests --features test-hooks,operator`
  - `scripts/agent-lint-migrations.sh`, `scripts/check-module-boundaries.sh` (`163` modules, `31` governed, `128` reviewed configurations), `scripts/check-governed-surface-pin.sh`, `scripts/check-test-target-coverage.py`, `scripts/tests/test_sqlite_dependency_contract.sh`, `scripts/check-public-doc-truth.py`, `scripts/agent-lint-md.sh`, `scripts/agent-lint.sh`, `scripts/check-dev-hygiene.sh`
