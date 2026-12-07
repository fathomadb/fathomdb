---
title: FathomDB 0.8.36 Prework Slice 4 — Architecture Review & Code Alignment
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 4 — Architecture Review & Code Alignment (`0.8.36`)

Read-only architecture synthesis of Slices `0–3`, `/mnt/data/worktrees/experiment-rust-vec` Path A artifacts, and live code boundaries in `/mnt/data/worktrees/fathomdb-0.8.36` (`dev/0.8.36`). Resolves cross-crate, schema, migration, surface, and doc-drift seams ahead of Slice 9 triage and HITL Gates 1–2.

## 1. Architectural Seam Analysis (Slices `0–3` Synthesis)

### 1.1 Crate & Module Boundaries (`fathomdb-vector-simd`)

`dev/tools/module-boundary-gate` (`config.rs`) admits only `test`, `debug_assertions`, `unix`/`linux`, `windows`, and Cargo features, so placing `#[cfg(target_arch)]` inside `fathomdb-engine` fails the boundary gate. Crates.io also forbids `publish = true` (`fathomdb-engine`) depending on `publish = false`. Keep `fathomdb-vector-simd` (`publish = true`, pure Rust, zero external dependencies) as the 14th workspace member isolating `unsafe` AVX2/NEON intrinsics; add `fathomdb-vector-simd` to `fathomdb-engine/Cargo.toml` (`module-boundary-gate` reads admitted external crates via `manifest_crate_names`), register any new `fathomdb-engine` Path A storage module alongside `vector_storage` in `dev/tools/module-boundary-policy.txt`, and retire `fathomdb-vector-proto` (depends on `sqlite-vec`) cleanly rather than promoting it to `src/rust/crates/`.

### 1.2 Schema `41` Manifest, Metadata Unification & Physical Erasure

`scope.md` / `phase2-path-a-plan.md` cite `6` new tables including `_fathomdb_vector_meta`, whereas `rust-vec-path-a-design.md` specifies unifying `_proto_vec_meta` with `_fathomdb_embedder_profiles` and `ADR-0.8.36` omits `_fathomdb_vector_meta`. Unifying into `_fathomdb_embedder_profiles` via additive `ALTER TABLE` defaults (`chunk_rows`, `quant_mode`, `model_blob`) prevents split-brain `profile`/`mean_vec` authority, inherits existing `GlobalStruct` `"ep"` visibility triggers, and preserves `projection_generation.rs`'s declaration SHA-256 (`profile, name, revision, dimension`) and `bootstrap_is_fresh`. Retiring `vector_default` and adding `_fathomdb_vector_{chunks,chunk_attrs,chunk_sq8,row_loc,f32}` yields `40` `TABLE_MANIFEST` tables (`36` regular + `4` FTS5 virtual; `0` `vec0`), all classified `TableExportClass::OptInVector`. Set `row_owned_cursor_column: None` on those `5` tables so `ROW_OWNED_PROJECTIONS` (`projection_registry.rs`) never issues `DELETE WHERE write_cursor = ?1` against chunk-packed rows; route erasure, rebuild truncation, and `physical_erasure::validate_zero` through `delete_vector_record_rows` slot-zeroing and `_fathomdb_vector_row_loc`/`_fathomdb_vector_f32` probes under `PRAGMA secure_delete = ON`, track all `5` tables in `bootstrap_is_fresh` and `validate_schema_invariants`, and include `-- MIGRATION-ACCRETION-EXEMPTION:` in `STEP_41_SQL` (because `apply_41_pre_stamp` drops `vector_default` after copying).

### 1.3 Legacy `sqlite-vec` `< 41` Migration Seam (`H2`)

Empirical SQLite checks confirm `SELECT`, `DELETE`, and `DROP TABLE` on `vector_default` all fail with `no such module: vec0` when `sqlite-vec` is unloaded, and `apply_39_pre_stamp` (`38 -> 39`) also calls `reconcile_vector_attr_columns` (`CREATE VIRTUAL TABLE ... USING vec0` + `vec_bit`). Raw shadow-table decoding plus `PRAGMA writable_schema = ON` breaks `secure_delete`, `38 -> 39` chaining, and schema hygiene; `H2=B` (`logical-export/v2`-only cutover) breaks `SM-REQ-04` in-place `37..=40 -> 41` `fathomdb migrate`. Feature-gating `sqlite-vec = "=0.1.9"` behind `legacy-vec0-migrate` in `fathomdb-engine` enabled **only** by `fathomdb-cli` (and migration test targets) removes C `sqlite-vec` from `fathomdb`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, and `fathomdb-inspector` while keeping `37..=40 -> 41` `fathomdb migrate` lossless. Document an explicit `ADR-0.8.34 #104` carve-out so SDK `Engine.open(..., migrate=True)` rejects `< 41` `vec0` stores when built without `legacy-vec0-migrate` (directing to `fathomdb migrate`) while retaining `41+ -> N` SDK migration.

### 1.4 API / CLI Compatibility & `fathomdb-inspector` Guard

`ADR-0.6.0-no-shims-policy` forbids multi-release deprecation shims ("change is announced + removed in the same release"). Replace CLI `recover --rebuild-vec0`, `operator`-gated `Engine::rebuild_vec0`, and `RebuildKind::Vec0` with `--rebuild-vectors` / `Engine::rebuild_vectors` / `RebuildKind::Vectors`; replace `CorruptionLocator::Vec0ShadowRow` (on public `fathomdb::CorruptionLocator` without `#[non_exhaustive]`) with `TableRow`; update `OpenReport.query_backend` (currently `"fathomdb-query + sqlite-vec"`); and document removals in `CHANGELOG.md` `### Removed` (`AC-050c`, updating `governed_surface.rs`, `_no_rebuild_vec0` doctests, `test-seam-inventory.json`, `cli.md`, `rust.md`, `recovery.md`, `dev/acceptance.md`). Cut `src/inspector/src/{admission,model,vector}.rs` over to Path A (`manifest_columns`, `_fathomdb_vector_*`, pure-Rust L2) and drop `sqlite-vec` / `sqlite3_vec_init` from `src/inspector`.

### 1.5 Code-to-Architecture Drift (`dev/design/` vs. `src/`)

`dev/design/migrations.md` still claims Schema `39` and "no automatic migration on `Engine::open`" (diverging from Schema `40` and opt-in SDK migration in `dev/design/schema-management/design.md` + `ADR-0.8.34 #104`); `dev/design/schema-management/design.md` still labels `HEAD` Schema `39` and restricts vector-backend swaps to Tier C (`0.8.36` runs Tier B in-place `40 -> 41`); `dev/design/vector.md` (`locked`), `engine.md`, `retrieval.md`, `projections.md`, and `fathomdb-data-plane-architecture-v2.md` still document `vec0`, `64`-row chunks, and `MAX_VEC0_NODE_PROPERTY_SLOTS = 8`; `dev/design/errors.md` ties `VectorError` to `sqlite-vec` and owns `Vec0ShadowRow`; `dev/design/recovery-0.8.25.md` (`42`-line addendum) folds cleanly into `recovery.md`.

## 2. Architecture CRUD Allocation (`Slices 10–70`)

| Slice | Operation | Architectural Scope & Primary Gates |
| --- | --- | --- |
| `10` | Update | Reconcile `migrations.md` / `ROADMAP.md` (`0.8.34`–`0.8.35`); land Slice 2 cruft removals; provision `.venv` wheel + `src/ts`. |
| `20` | Update | Consolidate `83` standalone engine tests (`scripts/lib/test_targets.py`, `.config/nextest.toml`); evaluate `TC-74` switch. |
| `30` | Create / Update | Ratify `ADR-0.8.36`; promote `fathomdb-vector-simd` (`publish = true`), wire `fathomdb-engine/Cargo.toml` + `module-boundary-policy.txt`; port `PackedVectorStore` (`_fathomdb_vector_chunk_sq8`); retire `fathomdb-vector-proto`. |
| `40` | Update | Bump `SCHEMA_VERSION = 41` (`40` tables); unify `_fathomdb_embedder_profiles`; add `OptInVector` tables + `STEP_41_SQL` (`-- MIGRATION-ACCRETION-EXEMPTION:`); feature-gate `legacy-vec0-migrate` in `fathomdb-cli` only; update `apply_41_pre_stamp`, `export_manifest`, `bootstrap_is_fresh`, `embedder = None`, `logical-export/v2`. |
| `50` | Update / Supersede | Cut over write, search (`score_preselected_rowids`, `edge_fact`), `erase_row_projections`, `physical_erasure::validate_zero`, `compact_dead_chunks`, DPI cursor, `fathomdb-inspector`, `--rebuild-vectors`, `CorruptionLocator`; supersede `vector.md` + fold `recovery-0.8.25.md` into `recovery.md`. |
| `60` | Update / Delete | Integrate harvested V&V + HDF5 gates (`ubuntu-24.04-arm` NEON); sync `dev/design/*`, `dev/interfaces/*`, `test_sqlite_dependency_contract.sh`, `cli_wheel_migrate_smoke.py`, and `docs/`. |
| `70` | Lock / Verify | Document `AC-050c` `CHANGELOG.md` `### Removed`; lock `RELEASE_SCHEMAS["0.8.36"] = 41`; `0.0.0-reserve` + OIDC bind `fathomdb-vector-simd`; pass `agent-verify.sh`, `check-low-core-concurrency.sh`, cross-OS CI. |

## 3. HITL Recommendations (`Gate 1` / `Gate 2`)

- **`H1` (Default `quant_mode`):** Recommend **Option A (`Bin1F32`)** — preserves current storage footprint while meeting `Recall@10` gates (`_fathomdb_vector_chunk_sq8` stays opt-in).
- **`H2` (Packaging & `< 41` Migration):** Recommend **Option A with `legacy-vec0-migrate` scoped strictly to `fathomdb-cli`** — publishes `fathomdb-vector-simd`, retires `fathomdb-vector-proto`, strips C `sqlite-vec` from `fathomdb`/`fathomdb-sdk`/`fathomdb-py`/`fathomdb-napi`/`fathomdb-mcp`/`fathomdb-inspector`, keeps `37..=40 -> 41` `fathomdb migrate` lossless, and amends `ADR-0.8.34 #104` to direct `< 41` SDK `migrate=True` upgrades to `fathomdb migrate`.
- **`H3` (Schema `41` & Pre-KNN Attrs):** Approve **`SCHEMA_VERSION = 41` (`40` tables, unified `_fathomdb_embedder_profiles`)** and scope `_fathomdb_vector_chunk_attrs` strictly to explicitly opt-in `Filterable` properties.
- **Compatibility (`--rebuild-vec0` / `Vec0ShadowRow`):** Replace `--rebuild-vec0` / `Engine::rebuild_vec0` with `--rebuild-vectors` / `rebuild_vectors` and remove `CorruptionLocator::Vec0ShadowRow` (`TableRow` replacement) in `0.8.36` with `CHANGELOG.md` `### Removed` per `ADR-0.6.0-no-shims-policy`.

## 4. Proposals for Slice 9 Triage

- **S4-P1 — Promote `fathomdb-vector-simd` (`publish = true`) & retire `fathomdb-vector-proto` (`Slices 30, 70`):** Isolates `#[cfg(target_arch)]` and `unsafe` intrinsics outside `fathomdb-engine`, adds manifest dep + release publish tier before `t5-engine`. **Understood:** H | **Risk:** M | **Effort:** M | **Recommendation:** `include`.
- **S4-P2 — Unify `_fathomdb_vector_meta` into `_fathomdb_embedder_profiles` at Schema `41` (`Slice 40`):** Reconciles `5`- vs `6`-table drift (`40` total `TABLE_MANIFEST` tables), preserves `"ep"` triggers and declaration digest, adds `-- MIGRATION-ACCRETION-EXEMPTION:` to `STEP_41_SQL`. **Understood:** H | **Risk:** H | **Effort:** M | **Recommendation:** `include`.
- **S4-P3 — Preserve `ROW_OWNED_PROJECTIONS` invariants & wire Path A physical erasure (`Slices 40–50`):** Sets `row_owned_cursor_column: None` on all `5` new `OptInVector` tables; routes erasure, rebuild truncation, `bootstrap_is_fresh`, and `physical_erasure::validate_zero` through slot-zeroing and `_fathomdb_vector_row_loc`/`_fathomdb_vector_f32` probes. **Understood:** H | **Risk:** H | **Effort:** M | **Recommendation:** `include`.
- **S4-P4 — Feature-gate `sqlite-vec` behind `legacy-vec0-migrate` in `fathomdb-cli` only (`Slice 40`):** Ships C-`sqlite-vec`-free SDKs, wheels, MCP, and Inspector while preserving lossless `< 41` `fathomdb migrate` (`ADR-0.8.34 #104` carve-out documented). **Understood:** H | **Risk:** H | **Effort:** M | **Recommendation:** `include`.
- **S4-P5 — Rename `--rebuild-vec0` -> `--rebuild-vectors` & remove `CorruptionLocator::Vec0ShadowRow` (`Slices 50, 70`):** Enforces `ADR-0.6.0-no-shims-policy` and `AC-050c`, updating `OpenReport.query_backend`, doctests, surface pins, and `cli.md`/`rust.md`/`acceptance.md`. **Understood:** H | **Risk:** M | **Effort:** S–M | **Recommendation:** `include`.
- **S4-P6 — Cut `fathomdb-inspector` over to Path A & drop `sqlite-vec` (`Slice 50`):** Updates `manifest_columns`, vector probes, and pure-Rust L2 in `src/inspector/src/{admission,model,vector}.rs` for Schema `41`. **Understood:** H | **Risk:** M | **Effort:** M | **Recommendation:** `include`.
- **S4-P7 — Reconcile drifted `dev/design/` authorities (`Slices 10, 40, 50`):** Aligns `migrations.md`, `schema-management/design.md` (Tier B `40 -> 41`), `errors.md`, supersedes `vector.md`, and folds `recovery-0.8.25.md` into `recovery.md`. **Understood:** H | **Risk:** L | **Effort:** M | **Recommendation:** `include`.
- **S4-P8 — Reject raw shadow-table / `PRAGMA writable_schema` `< 41` `vec0` drop (`Slice 40`):** Mutating `sqlite_master` and decoding undocumented `vec0` BLOBs compromises SQLite integrity, breaks `38 -> 39`, and weakens `PRAGMA secure_delete = ON`. **Understood:** H | **Risk:** H | **Effort:** L | **Recommendation:** `reject`.
- **S4-P9 — Postpone Path B partitioned IVF-Flat & `open_readonly` / Litestream wiring (`Beyond 0.8.36`):** Preserves `dev/plans/0.8.36/scope.md` non-goals (`open_readonly` in `0.8.37`, `Path B` post-1.0). **Understood:** H | **Risk:** L | **Effort:** L | **Recommendation:** `postpone`.
