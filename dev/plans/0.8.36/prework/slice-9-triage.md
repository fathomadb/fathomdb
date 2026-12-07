---
title: FathomDB 0.8.36 Prework Slice 9 — Triage & HITL Gate 1
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 9 — Prework Triage & HITL Gate 1 (`0.8.36`)

Aggregates all proposals from Prework Slices `0–8` (`dev/plans/0.8.36/prework/slice-{0..8}.md`) for owner decision at **HITL Gate 1** before drafting the Slice 10 implementation plan.

## 1. Scored Triage Table (`Slices 0–8`)

| ID | Source Slice | Proposal | Understood (H/M/L) | Risk (H/M/L) | Effort (S/M/L) | Recommendation (`include` / `postpone` / `reject`) |
| --- | --- | --- | :---: | :---: | :---: | --- |
| **S0-P1** | Slice 0 | Provision full checkout-owned native `.venv` wheel (`scripts/setup-python-owned.sh --provision`) and `cd src/ts && npm ci` at the start of Slice 10 | H | L | S | `include` |
| **S0-P2** | Slice 0 | Decide crates.io publication strategy for `fathomdb-vector-simd` (workspace-internal vs. `publish = true` with pre-tag `0.0.0-reserve` + `cargo yank` + OIDC bind) before Phase 2 | H | M | S | `include` (see `H2`) |
| **S0-P3** | Slice 0 | Hold `TC-74` `--serial` default / `rust-workspace-race-report` retirement until `main` hits `>= 5` consecutive green sharded `nextest` runs (`2 / 5` on `2026-12-07`) | H | L | S | `include` |
| **S0-P4** | Slice 0 | Audit `fathomdb` npm Trusted Publisher (`npmjs.com/package/fathomdb/access`) pre-tag so `release.yml` `promote-npm-latest` passes on attempt 1 | H | L | S | `include` |
| **S0-P5** | Slice 0 | Confirm any additional owner-requested repo cleanup/rearrange items or targeted public fixes for Phase 1 (`Slice 10`) | H | L | S | `include` (see `H5`) |
| **S1-P1** | Slice 1 | Feature-gate `sqlite-vec = "=0.1.9"` behind `legacy-vec0-migrate` in `fathomdb-engine` enabled only by `fathomdb-cli` (and migration tests) per `H2` Option A | H | H | S | `include` (see `H2`) |
| **S1-P2** | Slice 1 | Complete `fathomdb-vector-simd` publish plumbing (`LICENSE`, `README.md`, `set-version.sh`, `release.yml` pre-`t5-engine` tier, pre-tag OIDC bind) & retire `fathomdb-vector-proto` from shipped SBOM `tiers.toml` | H | H | M | `include` |
| **S1-P3** | Slice 1 | Move eval-only `experiments/comp_drivers/surrealdb/Cargo.lock` (3 transitive CVEs) to advisory `continue-on-error: true` in `security-audit.yml` & refresh yanked `pin-project-lite 0.2.17` in `experiments/sdk_drivers/rust` | H | L | S | `include` |
| **S1-P4** | Slice 1 | Align `fathomdb-mcp` `sha2` from `"0.10"` to `"0.11"` (matching rest of workspace) | H | L | S | `include` |
| **S1-P5** | Slice 1 | Close secondary `security-audit.yml` blind spots (`dev/tools/module-boundary-gate/Cargo.lock`, `dev/tools/mermaid/package-lock.json`, `src/python-{cli,mcp}/pyproject.toml`) | H | L | S | `include` |
| **S1-P6** | Slice 1 | Defer Rust MSRV `1.95.0 -> 1.100.0` (LLVM `22.1 -> 23.1`), eval-only `ort` `TC-9` bump, and `deny.toml` `unknown-git` tightening | H | M | L | `postpone` |
| **S1-P7** | Slice 1 | Hold `ADR-0.8.28` CUDA `12.6` floor and Slice 60 `cudarc`/`candle` fork pins unchanged (Path A SIMD is CPU-only) | H | H | L | `reject` (no churn) |
| **S2-P1** | Slice 2 | Delete retired `.claude/agents/*.md`, `.claude/hooks/*.sh`, `scripts/tests/test_{seat_path_guard,sealed_worktree_guard}.sh` (unwiring from `agent-test.sh`), and obsolete `scripts/slice90-node-installed-qualification.sh` | H | L | S | `include` |
| **S2-P2** | Slice 2 | Prune unreferenced `dev/plans/0.8.34/prework/slice-{0..8}.md`, `dev/plans/prompts/0.8.34-start-prompt.md`, and `dev/plans/0.8.35/prework/slice-8.md` (post-`0.8.35` rebase for `0.8.35` file) | H | L | S | `include` |
| **S2-P3** | Slice 2 | Mark `dev/design/worktree-branch-{consolidation,consolidator}.md` `superseded` in `document-lifecycle.json` and drop dangling `orchestration.md` link | H | L | S | `include` |
| **S2-P4** | Slice 2 | Execute Phase 2 `sqlite-vec`/`vec0` doc/ADR disposition map across Slices `30–60` (supersede `vec0` ADRs via `ADR-0.8.36`, fold `recovery-0.8.25.md` into `recovery.md`, keep historical release notes/benchmarks untouched) | H | L | M | `include` |
| **S2-P5** | Slice 2 | Retire `scripts/repo-prune/` & `test_md_generators.sh` or compact `0.8.34/slice-*` out of `release-state-0.8.34.json` `design_refs` | M | M | M | `postpone` |
| **S3-P1** | Slice 3 | Update `dev/test-plan.md` / `dev/ROADMAP.md` and fix broken `[0.8.35 release notes]` links pointing to `0.8.34.md` in `docs/{index,getting-started/index,compatibility/index}.md` (`Slice 10`) | H | L | S | `include` |
| **S3-P2** | Slice 3 | Update `dev/design/release.md`, `docs/contributing/index.md`, `AGENTS.md` when `TC-74` `--nextest` switch lands (`Slice 20`, bar-gated) | H | L | S | `include` |
| **S3-P3** | Slice 3 | Ratify `ADR-0.8.36` (`accepted`), promote `rust-vec-path-a-{design,verification-plan}.md`, and update `ADR-0.6.0-decision-index.md`, `document-lifecycle.json`, `current-owner-authority.json`, `README.md`, `AGENTS.md`, `module-boundary-policy.txt`, `contributor-map.md`, `release.md` in the same PR (`Slice 30`) | H | H | M | `include` |
| **S3-P4** | Slice 3 | Update Schema `41` & migration contracts (`fathomdb-schema/README.md`, `wire.md`, `open-config.md`, `cli.md`, `migrations.md`, `schema-management/*`) in the same PR as `TABLE_MANIFEST` (`Slice 40`) | H | H | M | `include` |
| **S3-P5** | Slice 3 | Mark `dev/design/vector.md` `SUPERSEDED` (decrementing `LEGACY_BUDGET` in `scripts/lint-design-status.sh`), update `dev/design/*`, `dev/inspector/*`, `dev/interfaces/*`, and contracts for cutover (`Slice 50`) | H | H | L | `include` |
| **S3-P6** | Slice 3 | Author `docs/release-notes/0.8.36.md`, bump `SOURCE_URL`, update all `16` `PUBLIC_DOCS`, `benchmarks/index.md`, `inspector/**`, and `dev/{needs,requirements,acceptance,design/perf-gates}.md` preserving `0.6.0` IDs (`Slice 60`) | H | M | L | `include` |
| **S3-P7** | Slice 3 | Record `CHANGELOG.md` `### Removed` (`AC-050c`), lock `RELEASE_SCHEMAS["0.8.36"] = 41`, activate `release-state-0.8.36.json` / `STATUS-0.8.36.md`, and pass strict docs/MkDocs gates (`Slice 70`) | H | L | S | `include` |
| **S3-P8** | Slice 3 | Leave `open_readonly`/Litestream docs in `0.8.37` and Path B docs post-1.0 | H | L | M | `postpone` |
| **S4-P1** | Slice 4 | Promote `fathomdb-vector-simd` (`publish = true`, pure Rust, zero deps, isolating `#[cfg(target_arch)]`) & retire `fathomdb-vector-proto` (`Slices 30, 70`) | H | M | M | `include` |
| **S4-P2** | Slice 4 | Unify `_fathomdb_vector_meta` into `_fathomdb_embedder_profiles` via additive `ALTER TABLE` (`40` total `TABLE_MANIFEST` tables: `36` regular + `4` FTS5 + `0` `vec0`) & add `-- MIGRATION-ACCRETION-EXEMPTION:` to `STEP_41_SQL` (`Slice 40`) | H | H | M | `include` (see `H3`) |
| **S4-P3** | Slice 4 | Preserve `ROW_OWNED_PROJECTIONS` invariants (`row_owned_cursor_column: None` on the `5` new `OptInVector` tables) & route erasure/rebuild/`bootstrap_is_fresh`/`validate_zero` through slot-zeroing and `_fathomdb_vector_{row_loc,f32}` probes (`Slices 40–50`) | H | H | M | `include` |
| **S4-P4** | Slice 4 | Feature-gate `sqlite-vec` behind `legacy-vec0-migrate` in `fathomdb-cli` only, with documented `ADR-0.8.34 #104` carve-out directing `< 41` SDK `migrate=True` opens to `fathomdb migrate` (`Slice 40`) | H | H | M | `include` (see `H2`) |
| **S4-P5** | Slice 4 | Replace `--rebuild-vec0` / `Engine::rebuild_vec0` / `RebuildKind::Vec0` -> `--rebuild-vectors` / `rebuild_vectors` / `Vectors`, replace `CorruptionLocator::Vec0ShadowRow` -> `TableRow`, update `OpenReport.query_backend`, and document in `CHANGELOG.md` `### Removed` per `ADR-0.6.0-no-shims-policy` (`Slices 50, 70`) | H | M | M | `include` (see `H4`) |
| **S4-P6** | Slice 4 | Cut `fathomdb-inspector` over to Path A (`manifest_columns`, `_fathomdb_vector_*`, pure-Rust L2) and drop `sqlite-vec` from `src/inspector` (`Slice 50`) | H | M | M | `include` |
| **S4-P7** | Slice 4 | Reconcile drifted `dev/design/` authorities (`migrations.md`, `schema-management/design.md` Tier B `40 -> 41`, `errors.md`, `vector.md`, `recovery-0.8.25.md`) (`Slices 10, 40, 50`) | H | L | M | `include` |
| **S4-P8** | Slice 4 | Reject raw `vec0` shadow-table decoding + `PRAGMA writable_schema = ON` `< 41` drop | H | H | L | `reject` |
| **S4-P9** | Slice 4 | Postpone Path B partitioned IVF-Flat & `open_readonly`/Litestream wiring | H | L | L | `postpone` |
| **S5-P1** | Slice 5 | Wave-1 consolidation of `slice90_embed_dispatch`, 11 unpinned pure standard-feature tests, and `slice30_d_*` (`4 -> 1`) (`-15` engine test binaries, exact `#[test]` bijection, `Slice 20`) | H | L | S | `include` |
| **S5-P2** | Slice 5 | Strip redundant `configure_runtime(Performance)` calls in up to 14 Bucket (b) tests to unlock safe grouping while keeping `check_grouped_test_isolation` intact for `--serial` and keeping all 20 Bucket (d) process harnesses standalone (`Slice 20`) | H | L | M | `include` |
| **S5-P3** | Slice 5 | Fix dead `.config/nextest.toml` `serial-contended` filters (`test(tc29)`, `test(tc72)`, `test(low_core)`) to match real contended tests (`t_s34_dump_mutations_lock_held_exits_71`, `undeclared_after_concurrent_drop_*`, `tc90_*`/`tc91_*`, `lifecycle_observability`) (`Slice 20`) | H | L | S | `include` |
| **S5-P4** | Slice 5 | Add `fathomdb-vector-simd` in-crate unit + `proptest` suites comparing AVX2/NEON L2 & Hamming directly against `*_portable` and SQ8 against `f64` oracle across `1..=2048` dims, run on `ubuntu-24.04-arm` + Jetson Orin (`Slices 30, 70`) | H | L | S | `include` |
| **S5-P5** | Slice 5 | Require dedicated tests for sibling `_fathomdb_vector_chunk_sq8` (`TC-1664aac6`) and dynamic `_fathomdb_vector_chunk_attrs` (`> 8` properties, slot-zeroing `secure_delete` canary, compaction, corruption injection, TOCTOU, latency parity) (`Slices 30–50`) | H | M | M | `include` |
| **S5-P6** | Slice 5 | Add `golden-0.8.35-schema40.sqlite`, `40 -> 41` fault/ENOSPC rollback + `secure_delete` canary, cross-schema `logical-export/v2` (`39/40 <-> 41` `--reuse-vectors`), Path A `dm-flakey`, `10_000`-unit DPI, and 2-core low-core concurrency targets (`Slices 40–60`) | H | M | M | `include` |
| **S5-P7** | Slice 5 | Defer multi-GB HDF5 download sweeps out of per-push CI while keeping offline cached `eval_hdf5_bundle` (including `MEAN_VEC_PIN_THRESHOLD = 256` requantization) + committed subset/harvested/proptest gates (`Slices 40, 60`) | H | L | S | `postpone` (CI download only) |
| **S6-P1** | Slice 6 | Repair broken `0.8.35` release-notes/status links and reconcile stale governance baselines (`dev/ROADMAP.md` `0.8.32` -> `0.8.34`, `dev/README.md`, `dev/plans/README.md`, `dev/design/migrations.md`, `vector-scaling-chunking-and-index-hold-note.md`) (`Slice 10`) | H | L | S | `include` |
| **S6-P2** | Slice 6 | Add minimal standard OSS root files (`CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `.github/ISSUE_TEMPLATE/` + PR template) rolled forward from `0.8.33` (`Slice 10`) | H | L | S | `include` |
| **S6-P3** | Slice 6 | Update `fathomdb-engine/tests/README.md`, `AGENTS.md`, `docs/contributing/index.md` in lockstep with Phase 1 test consolidation (`Slice 20`) | H | L | S | `include` |
| **S6-P4** | Slice 6 | Execute full Phase 2 Tier 2/3 Path A / Schema `41` doc lockstep (`Slice 60`) | H | M | M | `include` |
| **S6-P5** | Slice 6 | Execute final `0.8.36` Tier 1/2 release lockstep (`README`, `CHANGELOG`, `0.8.36.md`, package READMEs, `generate-public-docs.py`, `check-public-doc-truth.py`) (`Slice 70`) | H | L | S | `include` |
| **S6-P6** | Slice 6 | Defer heavy `0.8.33` MkDocs overhaul (theme redesign, `docs/architecture/` suite, CI-executed `docs/recipes/`, `docs/mcp/` split, auto-doc pipeline expansion) beyond `0.8.36` | H | L | L | `postpone` |
| **S7-P1** | Slice 7 | Defer `release-state-0.8.36.json` / `STATUS-0.8.36.md` until post-`0.8.35` rebase (`git rebase --onto origin/main 6fd2bc180 dev/0.8.36`) and omit `public_docs_target_release` until Slice 60/70 | H | L | S | `include` |
| **S7-P2** | Slice 7 | Pre-tag `fathomdb` npm Trusted Publisher audit (`release.yml` `promote-npm-latest` `E403` fix) (`Slice 70`) | H | L | S | `include` |
| **S7-P3** | Slice 7 | Update all Axis-W & `release.yml` hardcoded crate lists + publish tier (`pre-t5-engine`) + contract tests for `fathomdb-vector-simd` (`Slices 30, 70`) | H | M | M | `include` |
| **S7-P4** | Slice 7 | Wire `cargo test --locked -p fathomdb-vector-simd` on `ubuntu-24.04-arm` in `ci.yml` so hosted CI tests `aarch64` NEON (`Slice 30`) | H | L | S | `include` |
| **S7-P5** | Slice 7 | Refactor `test_sqlite_dependency_contract.sh` (`rusqlite 0.41` + `H2` boundary) and update `cli_wheel_migrate_smoke.py` (`41`, synthetic refusal `42`) & `registry-*` smokes (`Slices 40, 60`) | H | M | M | `include` |
| **S7-P6** | Slice 7 | Sync `.config/nextest.toml` `binary(...)` rules during Slice 20 consolidation; atomically flip `agent-test.sh` + drop `rust-workspace-race-report` + preflight `cargo-nextest` only after `main` hits `5 / 5` | H | L | S | `include` |
| **S7-P7** | Slice 7 | Defer broad `ci.yml`/`release.yml` Node pin (`26.13.1` vs `25.9.0`) & `v0.8.20`/`v0.8.27` recovery cleanup | M | M | M | `postpone` |
| **S8-P1** | Slice 8 | Preserve internal Path A `&[f32]` query seam (no live `EmbedDispatcher` required) and `chunk_rows = 256` default + bounded `compact_dead_chunks` (`Slices 30–50`) | H | L | S | `include` |

## 2. HITL Gate 1 Decisions Required (Owner Rulings)

1. **`H1` — Default `quant_mode` for newly initialized / migrated Schema `41` stores:**
   - **Option 1 (Recommended):** Default **`Bin1F32`** (`_fathomdb_vector_chunk_sq8` populated only when `Bin1Sq8F32` is selected; preserves `0.8.34` footprint and already hits `0.9898–0.9996` Recall@10 on `yahoo-minilm-384-normalized`).
   - **Option 2:** Default **`Bin1Sq8F32`** on all embeddings (`+25%` vector table size for sibling SQ8 chunk BLOBs).
2. **`H2` — `fathomdb-vector-simd` publishing & `sqlite-vec` `< 41` migration boundary:**
   - **Option 1 (Recommended):** Publish `fathomdb-vector-simd` (`publish = true`, zero external deps, pre-tag `0.0.0-reserve` + OIDC bind), retire `fathomdb-vector-proto`, and **feature-gate `sqlite-vec = "=0.1.9"` behind `legacy-vec0-migrate` enabled only on `fathomdb-cli`** (and migration tests) — shipping zero C `sqlite-vec` in `fathomdb`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, and `fathomdb-inspector` while keeping `37..=40 -> 41` `fathomdb migrate` lossless (with an `ADR-0.8.34 #104` carve-out directing `< 41` SDK `migrate=True` opens to `fathomdb migrate`).
   - **Option 2:** Drop `sqlite-vec` to `dev-dependencies` only and require `logical-export/v2` for `< 41` cutover (breaks in-place `fathomdb migrate` on `<= 0.8.35` DBs).
3. **`H3` — Schema `41` table layout & pre-KNN attributes:**
   - **Option 1 (Recommended):** Approve `SCHEMA_VERSION = 41` (**`40` `TABLE_MANIFEST` tables**: unify vector metadata into `_fathomdb_embedder_profiles` via additive `ALTER TABLE`, add the `5` `OptInVector` tables `_fathomdb_vector_{chunks,chunk_attrs,chunk_sq8,row_loc,f32}`, retire `vector_default`) and scope `_fathomdb_vector_chunk_attrs` strictly to explicitly opt-in `Filterable` properties (`> 8` supported without DDL change).
   - **Option 2:** Keep a separate 6th `_fathomdb_vector_meta` table alongside `_fathomdb_embedder_profiles` (higher split-brain risk).
4. **`H4` — Pre-1.0 removal of `vec0`-named CLI/API symbols (`ADR-0.6.0-no-shims-policy`):**
   - **Option 1 (Recommended):** Replace `--rebuild-vec0` / `Engine::rebuild_vec0` / `RebuildKind::Vec0` -> `--rebuild-vectors` / `Engine::rebuild_vectors` / `RebuildKind::Vectors` and replace `CorruptionLocator::Vec0ShadowRow` -> `TableRow` in `0.8.36` with explicit `CHANGELOG.md` `### Removed` entries (`AC-050c`, no shims).
   - **Option 2:** Retain `--rebuild-vec0` / `rebuild_vec0` as a one-release deprecated alias (requires an explicit exception to `ADR-0.6.0-no-shims-policy`).
5. **`H5` — Phase 1 (`Slice 10`) scope & extra fixes / root OSS files (`S6-P2`):**
   - **Option 1 (Recommended):** Approve all `include` items above (including `S6-P2` minimal root `CONTRIBUTING.md`/`SECURITY.md`/`CODE_OF_CONDUCT.md`/GitHub templates, `S1-P3` `security-audit.yml` `surrealdb` fix, `S1-P4` `fathomdb-mcp` `sha2` `0.11`, `S2-P1..P3` cruft cleanup, `S6-P1` broken `0.8.35` links, and `S5-P1..P3` `-15` to `-29` engine test consolidation + dead `nextest` filter repair) and let us know any additional targeted bug fixes or repo rearrange items to seed into Slice 10.
   - **Option 2:** Same as Option 1, but postpone `S6-P2` (root OSS files) out of `0.8.36`.
