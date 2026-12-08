---
title: FathomDB 0.8.36 Slice 50 Status — Atomic Schema 41 Path A Cutover, Engine/Inspector/CLI/SDK Integration & Design Lifecycle Swap
status: CLOSED
target_release: 0.8.36
slice: 50
date: 2026-12-08
---

# Slice 50 Status — Atomic Schema `41` Path A Cutover (`0.8.36`)

## Summary

- **Plan:** [plan.md](plan.md) (`APPROVED` by `gemini-4-carbon-medium` adversarial plan review on board `#34`).
- **Adversarial Diff Review (`gemini-4-carbon-medium`):** `VERDICT: APPROVE` (board `#38`, after resolving 1 P1 [bounded Path A chunk/sibling DPI verification + `dense_physical_shape` slot/mask/f32 hardening + 2 regression tests], 2 P2s [`dm-flakey` `uv == 40` / post-resume Path A assertions & `operator/data_plane.rs` `vector_default_*` wildcard], and 1 Nit [`wire.md` `256`-row default chunks] from `#36`).
- **Deliverables completed:**
  1. **Verified `v0.8.35` published receipt & public-doc-truth decoupling:**
     - Recorded `v0.8.35` published receipt across `dev/plans/release-state-0.8.35.json`, `dev/plans/runs/STATUS-0.8.35.md`, `README.md`, `docs/compatibility/index.md`, `docs/release-notes/0.8.35.md`, and package READMEs (`scripts/check-release-state-views.sh` + `scripts/check-public-doc-truth.py` GREEN at `SCHEMA_VERSION = 41`).
  2. **Atomic `fathomdb-schema` Schema `41` flip (`H3`):**
     - Bumped `SCHEMA_VERSION = 40 -> 41`, replaced `vector_default` in `TABLE_MANIFEST` with the `5` `OptInVector` Path A tables (`40` tables total = `36` regular + `4` FTS5 virtual), wired `STEP_41_SQL` and `STEP_41_METADATA` into `MIGRATIONS` and `UPGRADE_STEPS`, and removed `sqlite-vec` from `fathomdb-schema/Cargo.toml`.
  3. **`fathomdb-engine` Path A cutover (`H1`–`H4`):**
     - Made `sqlite-vec = { version = "=0.1.9", optional = true }` behind `legacy-vec0-migrate` (zero `sqlite-vec` in default builds of `fathomdb`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, `fathomdb-inspector`, `fathomdb-schema`; enabled only on `fathomdb-cli` and migration/dm-flakey harnesses).
     - Cut over projector, vector storage, search arm (`&[f32]` seam without SQLite BLOB serialization), dynamic `> 8` `Filterable` attributes (`_fathomdb_vector_chunk_attrs`), physical erasure (`PRAGMA secure_delete = ON` slot zeroing), bounded `compact_dead_chunks_on_conn` in `Engine::compact` / `compact_offline`, `10_000`-unit resumable DPI (`table_idx = 3` `_fathomdb_vector_row_loc`, `table_idx = 4` `_fathomdb_vector_f32`), `39..=41` `logical-export/v2` `--reuse-vectors`, and fail-closed `probe_open_integrity` guard rejecting rogue `vector_default*` tables at `user_version == SCHEMA_VERSION` before WAL/DB mutation.
     - Wired Step `41` (`S41-PATH-A-VECTOR`) into live `ENGINE_STEPS` and implemented `H4` (`Engine::rebuild_vectors`, `RebuildKind::Vectors`, removal of `CorruptionLocator::Vec0ShadowRow`, `--rebuild-vectors`).
  4. **`fathomdb-inspector` Path A cutover:**
     - Removed `sqlite-vec` from `src/inspector/Cargo.toml` and `admission.rs`; updated `manifest_columns`, Path A `malformed_vector_shape` guard (rejecting rogue `vector_default*` and invalid `chunk_rows`/`quant_mode`), `model.rs`, and `vector.rs` (3-table Path A join + `f32`-accumulated L2 `sqrt` preserving `f32::MAX` overflow -> `"unsupported_value_encoding"`).
  5. **CLI, SDK, bindings, benchmark, `CHANGELOG.md`, and policy gates:**
     - Updated `fathomdb` (`_no_rebuild_vectors` doctest), `fathomdb-cli` (`--rebuild-vectors`, `migrate_cli` end-to-end `37..=40 -> 41`), `fathomdb-sdk` / Python / TypeScript `H2` opt-in migrate tests, `fathomdb-tc5-benchmark` (`"cpu/fathomdb-vector-simd"`, 3-way `dm-flakey` `uv < 40` / `40` / `41` check), `CHANGELOG.md` `### Removed` (`AC-050c`), `scripts/tests/test_sqlite_dependency_contract.sh`, and `scripts/test-feature-matrix.toml`.
  6. **Interfaces, ADRs, and atomic 6-file design lifecycle swap:**
     - Updated `dev/interfaces/{cli,rust,wire,README}.md`; flipped `ADR-0.6.0-sqlite-vec-acceptance.md` (`#3`) to `SUPERSEDED` while keeping `ADR-0.6.0-vector-index-location.md` (`#13`) `status: accepted` with `#105` amendment note; atomically swapped `dev/design/vector.md` (`SUPERSEDED`) -> `dev/design/rust-vec-path-a-design.md` (`ACTIVE` / `"maintained"`) with `LEGACY_BUDGET=9`.

## Verification Evidence

- **Formatting, Clippy, Doctests & Release Check (all exit `0`):**
  - `cargo fmt --all -- --check`
  - `cargo test --doc --offline -p fathomdb` (`15/15` pass)
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`
  - `RUSTFLAGS=-Dwarnings cargo check --workspace --release --offline`
- **Zero-`sqlite-vec` Dependency Proof:**
  - `cargo tree --offline -p <crate> -e normal`: `0` `sqlite-vec` in `fathomdb`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, `fathomdb-inspector`, `fathomdb-schema`; present only in `fathomdb-cli` via `legacy-vec0-migrate`.
- **Rust, Python & TypeScript Tests (all exit `0`):**
  - `fathomdb-vector-simd`, `fathomdb-schema`, `fathomdb-engine` (`--lib` `235/235` default + `250/250` `operator,legacy-vec0-migrate`, all default/hooks/operator/observer/legacy-migration integration binaries), `fathomdb`, `fathomdb-sdk` (`opt_in_migrate` `3/3`), `fathomdb-cli` (`migrate_cli` `14/14` incl. `40 -> 41` golden E2E), `fathomdb-inspector` (`87/87` + `31` integration tests), `fathomdb-mcp`, `fathomdb-tc5-benchmark` (`dm-flakey` `9/9`).
  - Owned Python wheel (`scripts/setup-python-owned.sh --build`), `test_slice20_opt_in_migrate.py` (`3/3`), `smoke_slice55_installed.py` (`ok`), `ruff check` (`ok`).
  - TypeScript `npm run build:native:debug`, `npm run typecheck`, `slice20-opt-in-migrate.test.js` (`3/3`).
- **Policy, Parity, Removal & Doc Gates (all exit `0`):**
  - `scripts/tests/test_sqlite_dependency_contract.sh`, `scripts/agent-lint-migrations.sh`, `scripts/check-module-boundaries.sh` (`163` modules, `31` governed, `128` configs), `scripts/check-test-target-coverage.py`, `scripts/tests/test_slice140_test_seam_boundary.py`, `scripts/security/check_removal_changelog.py` (`AC-050c OK: 47 removals`), `scripts/check-governed-surface-pin.sh`, `scripts/check-sdk-surface-parity.py`, `scripts/lint-design-status.sh`, `scripts/check-release-state-views.sh`, `scripts/check-public-doc-truth.py`, `scripts/agent-lint-md.sh`, `scripts/agent-lint-docs.sh`.
