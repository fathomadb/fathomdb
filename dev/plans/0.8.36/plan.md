---
title: FathomDB 0.8.36 release plan
status: ACTIVE
target_release: 0.8.36
date: 2026-12-09
---

# FathomDB `0.8.36` Release Plan

> **Status: ACTIVE — `v0.8.35` is published (`48bd26010`, `2026-12-08`) and
> `dev/0.8.36` is synced with `origin/main` (`2387aca4d`).**
> Single source of truth for live state:
> [release-state-0.8.36.json](../release-state-0.8.36.json) and
> [STATUS-0.8.36.md](../runs/STATUS-0.8.36.md). `v0.8.36` was published on
> `2026-12-10` at commit `10d1a1604` (`release.yml` run `48584694383` `55/55`
> green; Jetson Tegra Pages run `48598926608` `7/7` green, `19` artifacts live).

**PUBLISHED COMPLETE (`v0.8.36`, `2026-12-10`, tag commit `10d1a1604`).** All slices (`10`, `20`, `30`, `40`, `50`, `51`, `52`, `55`, `60`, `70`) are landed on `main` and published across crates.io, PyPI, npm (`latest`), GitHub Releases, and Jetson Tegra Pages. **Remaining ladder:** none.

<!-- BEGIN GENERATED release-state:0.8.36:plan-landed-roll-up -->
**LANDED on `origin/main`, in full:** Slices 10 (`a0ffea7d1`) · 20 (`d8cdba101`) · 30 (`586a9a895`) · 40 (`43fba2f93`) · 50 (`86131ca56`) · 51 (`f94d136c1`) · 52 (`e81ff5d6e`) · 55 (`7aaba45f7`) · 60 (`85b995202`) · 70 (`10d1a1604`). SCHEMA is 41; remaining ladder = none.<!-- END GENERATED release-state:0.8.36:plan-landed-roll-up -->

## Release Parameters

- **Project:** FathomDB
- **Development branch:** `dev/0.8.36` (synced with `origin/main` at
  `2387aca4d`)
- **Durable plan directory:** `dev/plans/0.8.36/`
- **Release kind:** Public release (`v0.8.36` after HITL publication gate)
- **Ceremony profile:** **`Full`** (`Schema / Durability / Security` — Schema
  `40 -> 41` migration, replacement of `sqlite-vec`/`vec0` storage engine,
  multi-platform SIMD kernels, and cross-OS public packaging)
- **Parallel prototype integration:** Path A ADR (`ADR-0.8.36`), design,
  verification plan, and `fathomdb-vector-simd` were integrated into
  `dev/0.8.36` in Slices `30–50` (`fathomdb-vector-proto` retired per `H2`).

## Goal

Ship `0.8.36` in two ordered phases:

1. **Phase 1:** Consolidate remaining standalone `fathomdb-engine/tests/*.rs`
   integration-test binaries under `cargo-nextest`, execute approved repo
   cleanup/rearrange and targeted public fixes, and advance `TC-74` `--serial`
   fallback retirement once the `>= 5` consecutive green `main` CI bar is met.
2. **Phase 2:** Replace `sqlite-vec`/`vec0` with **Path A** normal SQLite
   packed-`BLOB` vector tables and FathomDB-owned Rust AVX2/NEON SIMD exact
   scanning (Schema `40 -> 41`), preserving `logical-export/v2`,
   `embedder = None` thin-replica opening, `VACUUM INTO`, bounded
   `compact_dead_chunks`, `secure_delete`, and `10_000`-unit resumable
   integrity across all supported platforms.

## Quality Roadmap and CUDA Review (`AGENTS.md` § 1)

- **Quality testing roadmap**
  ([fathomdb-quality-testing-roadmap.md](../../notes/fathomdb-quality-testing-roadmap.md)):
  - **Applies in `0.8.36`:**
    - *Disabled-optimization / oracle parity:* compare Path A SIMD (`AVX2`,
      `NEON`, portable) and `Bin1F32` / `Bin1Sq8F32` rescore paths against an
      independent exact `f32` brute-force oracle and harvested
      `sqlite-vec`/`vec1` reference test cases.
    - *Anomaly & crash-recovery testing:* verify atomic `BEGIN IMMEDIATE`
      Schema `40 -> 41` migration rollback on injected failure, `DELETE` before
      `DROP` under `PRAGMA secure_delete = ON`, and `logical-export/v2`
      round-trip parity across `vec0` (`0.8.34`/`0.8.35`) and Path A (`0.8.36`).
    - *Boundary-value & property-based tests:* `proptest` round-trips for
      chunk packing, slot zeroing, dynamic `attr_<hex>` filtering,
      `compact_dead_chunks`, and `10_000`-unit resumable integrity cursors.
    - *Resource-leak & low-core concurrency checks:* retain `check-low-core-concurrency.sh`
      and handle/WAL hygiene verification before tagging.
  - **Deferred:** Path B partitioned IVF-Flat ANN qualification (post-1.0
    backlog) and exhaustive SQLite B-tree fuzzing (SQLite-owned).
- **CUDA version review**
  ([cuda-version-support-review.md](../../design/cuda-version-support-review.md),
  [ADR-0.8.28](../../adr/ADR-0.8.28-cuda-version-support-policy.md)):
  - Supported CUDA/Tegra targets remain unchanged from `0.8.34`/`0.8.35`
    (Linux `x86_64` CUDA 12.6 on RTX 3090 + Jetson Orin `aarch64` Tegra L4T
    R36); Path A SIMD runs on CPU (`AVX2/FMA` on `x86_64`, `NEON` on `aarch64`
    including Jetson Orin and Apple Silicon) and does not alter the CUDA
    toolchain floor.
  - No `ADR-0.8.28` policy amendment is proposed in `0.8.36` (confirmed
    unchanged in [slice-1.md](prework/slice-1.md); `S1-P7` rejected toolkit or
    fork churn).

## Requirements and Acceptance Signals

| ID | Phase | Requirement | Falsifiable acceptance signal |
| --- | --- | --- | --- |
| R36-01 | Phase 1 | Standalone-to-grouped `fathomdb-engine/tests/` consolidation | Eligible unpinned standalone tests (starting from `83` standalone / `14` grouped) migrate into thematic grouped crates with exact `#[test]` bijection, green `scripts/check-test-target-coverage.py`, and measured compile/link reduction. |
| R36-02 | Phase 1 | Approved repo cleanup, security hygiene & `0.8.35` benchmark fixes | Every Slice 9-approved cleanup/security item, `fathomdb-mcp` eager-open/`p99` tail fix (`0.8.35` finding #3), and Track 1 `normalize_gold` `qrels` + fair 384-d vector parity (`0.8.35` finding #6) lands with TDD regression tests and clean `scripts/agent-lint.sh` / `scripts/check-dev-hygiene.sh`. |
| R36-03 | Phase 1 | `TC-74` `--serial` default retirement (bar-gated) | Once `>= 5` consecutive green sharded `nextest` CI runs on `main` (`2 / 5` prior to `0.8.35` merge on `5e9eb7359`; re-check live streak in Slice 20) and `TC-29`/`TC-72`/concurrent-drop isolation are verified, switch local `agent-test.sh` default to `--nextest` (keeping `--serial` explicit) and retire `rust-workspace-race-report`. |
| R36-04 | Phase 2 | Path A packed-`BLOB` tables & `fathomdb-vector-simd` kernel | Unified `_fathomdb_embedder_profiles` (`chunk_rows = 256`, `quant_mode`, `model_blob`) + `5` `OptInVector` tables (`_fathomdb_vector_{chunks,chunk_attrs,chunk_sq8,row_loc,f32}`, `40` `TABLE_MANIFEST` tables total) + published zero-dep AVX2/NEON/portable `fathomdb-vector-simd` pass exactness, harvested reference tests, `proptest` portable-vs-SIMD/`f64` checks, and HDF5 recall/latency gates (`Bin1F32` default, optional `Bin1Sq8F32`, reserved `RaBitQ` slots, internal `&[f32]` seam). |
| R36-05 | Phase 2 | Schema `40 -> 41` atomic migration & `sqlite-vec` feature-gating | `fathomdb migrate` upgrades `37..=40` databases atomically inside `BEGIN IMMEDIATE` (with `DELETE FROM vector_default` before `DROP TABLE` for `secure_delete`); `sqlite-vec` is feature-gated behind `legacy-vec0-migrate` on `fathomdb-cli` (and migration tests) only (zero C `sqlite-vec` in SDKs/wheels/MCP/Inspector; documented `ADR-0.8.34 #104` carve-out); rolls back cleanly on injected fault. |
| R36-06 | Phase 2 | Day-2, `logical-export/v2`, thin-replica, API cleanup & `0.8.37` invariants | `logical-export/v2` interoperates cleanly between `0.8.34`/`0.8.35` (`vec0`) and `0.8.36` (Path A) including `--reuse-vectors`; `embedder = None` opens cleanly; `VACUUM INTO`, bounded `compact_dead_chunks`, `secure_delete` slot zeroing, `10_000`-unit resumable `doctor data-plane-integrity`, `fathomdb-inspector` Path A cutover, and `--rebuild-vectors` / `CorruptionLocator::TableRow` removals (`CHANGELOG.md` `### Removed`) all pass. |
| R36-07 | Phase 2 | Public `v0.8.36` qualification, docs lockstep & release | Full `agent-verify.sh`, `check-low-core-concurrency.sh`, cross-OS `ci.yml` (incl. `ubuntu-24.04-arm` NEON), Tegra/CUDA qualification, `fathomdb-vector-simd` + `promote-npm-latest` Trusted Publisher preflight, docs/interface/ADR lockstep, and HITL-gated multi-registry publish + post-publish smoke verification pass. |

## Ratified HITL Gate 1 Rulings (`2026-12-07`, [slice-9-triage.md](prework/slice-9-triage.md))

1. **`H1`:** Default `quant_mode = Bin1F32` (`_fathomdb_vector_chunk_sq8` populated only when `Bin1Sq8F32` is opted in).
2. **`H2`:** Publish `fathomdb-vector-simd` (`publish = true`, pre-tag `0.0.0-reserve` + OIDC bind), retire `fathomdb-vector-proto`, and feature-gate `sqlite-vec = "=0.1.9"` behind `legacy-vec0-migrate` enabled only on `fathomdb-cli` (and migration tests), with `ADR-0.8.34 #104` carve-out directing `< 41` SDK `migrate=True` opens to `fathomdb migrate`.
3. **`H3`:** Approve `SCHEMA_VERSION = 41` (`40` `TABLE_MANIFEST` tables: unified `_fathomdb_embedder_profiles` + `5` `OptInVector` tables with `row_owned_cursor_column: None`, retiring `vector_default`) and scope `_fathomdb_vector_chunk_attrs` strictly to explicitly opt-in `Filterable` properties (`> 8` supported).
4. **`H4`:** Replace `--rebuild-vec0` / `Engine::rebuild_vec0` / `RebuildKind::Vec0` -> `--rebuild-vectors` / `Engine::rebuild_vectors` / `RebuildKind::Vectors` and `CorruptionLocator::Vec0ShadowRow` -> `TableRow` with `CHANGELOG.md` `### Removed` entries (`AC-050c`, `ADR-0.6.0-no-shims-policy`).
5. **`H5`:** Ratify all Slice 9 `include` items (`S0-P1..P5`, `S1-P1..P5`, `S2-P1..P4`, `S3-P1..P7`, `S4-P1..P7`, `S5-P1..P6`, `S6-P1..P5`, `S7-P1..P6`, `S8-P1`) and all `postpone`/`reject` dispositions.

## Feature Slice Ladder (`Slices 10–70`)

| Slice | Phase | Title | Requirements | Depends on | Notes |
| --- | --- | --- | --- | --- | --- |
| 0–9 | Prework | Phase A audits (`Slices 0–8`), triage (`Slice 9`), HITL Gates 1–2, and `Slice 10` plan | All | `origin/main` (`5e9eb7359`) | Audits & HITL Gate 1 ratified (`2026-12-07`); rebased onto `origin/main`; Slice 10 plan updated with `0.8.35` benchmark follow-ups. |
| 10 | Phase 1 | Prework triage execution, repo cleanup, security-audit fix, root OSS files & `0.8.35` benchmark follow-ups | R36-02 | 0–9 | Complete (`a0ffea7d1`): [slice-10/plan.md](slice-10/plan.md), [slice-10/status.md](slice-10/status.md). |
| 20 | Phase 1 | Standalone-to-grouped `fathomdb-engine/tests/` consolidation & `nextest.toml` repair | R36-01, R36-03 | 10 | Complete (`d8cdba101`): [slice-20/plan.md](slice-20/plan.md), [slice-20/status.md](slice-20/status.md) (`TC-74` retirement held at `0 / 5` until `main` hits `5 / 5`). |
| 30 | Phase 2 | `fathomdb-vector-simd` promotion (`publish = true`) + `14`-member workspace lockstep + sibling `_fathomdb_vector_chunk_sq8` + `vector_storage` | R36-04 | 20 | Complete (`586a9a895`): [slice-30/plan.md](slice-30/plan.md), [slice-30/status.md](slice-30/status.md) (`fathomdb-vector-simd`, `packed_vector` with sibling `_fathomdb_vector_chunk_sq8` + `> 8` `_fathomdb_vector_chunk_attrs`, accepted `ADR-0.8.36` `#105`, full `14`-member workspace/lockfile/CI/release lockstep; `fathomdb-vector-proto` retired). |
| 40 | Phase 2 | Schema `41` (`40` tables, unified `_fathomdb_embedder_profiles`) + `OptInVector` + atomic `40 -> 41` `migration_runner` + `legacy-vec0-migrate` CLI gating | R36-05 | 30 | Complete (`43fba2f93`): [slice-40/plan.md](slice-40/plan.md), [slice-40/status.md](slice-40/status.md) (frozen `golden-0.8.35-schema40.sqlite`, single-sourced `PATH_A_VECTOR_TABLES_SQL` + `STEP_41_SQL` + `STEP_41_METADATA` + `PATH_A_TABLE_MANIFEST`, fail-closed atomic `BEGIN IMMEDIATE` `apply_41_pre_stamp` / `verify_41_post` proved across all 4 golden fixtures `37..=40`, `legacy-vec0-migrate` CLI-only plumbing + `MigrateCaller` Stage-2 `< 41` SDK carve-out + `ADR-0.8.34 #104` addendum; keeps `SCHEMA_VERSION = 40` and live `vector_default` until Slice 50 atomic cutover so 100% of workspace gates remain GREEN). |
| 50 | Phase 2 | Atomic `SCHEMA_VERSION = 41` cutover, projector, search arm (`&[f32]` seam), dynamic `attr_<hex>` properties, bounded `compact_dead_chunks`, `logical-export/v2`, Inspector, `--rebuild-vectors` & flakey harness | R36-04, R36-06 | 40 | Complete (`86131ca56`): [slice-50/plan.md](slice-50/plan.md), [slice-50/status.md](slice-50/status.md) (`SCHEMA_VERSION = 41`, `40`-table `TABLE_MANIFEST`, `sqlite-vec` gated behind CLI-only `legacy-vec0-migrate`, `&[f32]` search seam, `> 8` dynamic `Filterable` attrs, bounded `compact_dead_chunks`, `10_000`-unit resumable Path A chunk/sibling DPI, `39..=41` `logical-export/v2` `--reuse-vectors`, Inspector Path A cutover, `--rebuild-vectors` / `CorruptionLocator::TableRow`, atomic `vector.md` -> `rust-vec-path-a-design.md` lifecycle swap, and 3-way `dm-flakey` harness). |
| 51 | Phase 2 | Triage & review of downstream `0.8.32` retrieval/query verification findings & roadmap/ledger disposition | R36-02, R36-06 | 50 | Complete (`f94d136c1`): [slice-51/status.md](slice-51/status.md) (fixed `F1` index-driven `read.canonical_page` + `read.list` on `canonical_property_values_*_idx` with `ORDER BY` parity and `+write_cursor` anti-transitive safeguard; landed `F4` Python + TypeScript `FilterTerm::Property` parity; documented `F2` `1–128` `actuate` and `F4` `50`-result `graph.neighbors` caps; closed `T1` overflow chunking via `TC-2a9f89fa` `seq 390`; recorded `0.8.35` published status and discoverable `0.8.38` / backlog entries `O1`/`F3`/`O4`/`O8`/`F2`/`F4` across `0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, `ROADMAP.md`, `0.8.38/scope.md`, `low-latency-observability.md`, `vector-scaling-chunking-and-index-hold-note.md`, and `todos-and-considerations-ledger.jsonl` `seq 391..395`). |
| 52 | Phase 2 | Physical-erasure admission catch-22 fix (`64 MiB` metadata / `2 MiB` row-size ceilings) & payload-free diagnostics | R36-02, R36-06 | 51 | Complete (`e81ff5d6e`): [slice-52/status.md](slice-52/status.md) (amended `ADR-0.8.28` to retire arbitrary whole-DB `1 GiB` / `100k` / `256 MiB` / `2 MiB` / `1M` / `64 MiB` ceilings and 10-table full scan in `physical_erasure::admission::envelope` while retaining per-operation `MAX_TARGET_CURSORS = 16,384` and `8 MiB` queue budget; added structured payload-free `physical_admission` diagnostics; tracked opt-in CLI actuation-receipt pruning via `TC-5761c17f` `seq 396`). |
| 55 | Phase 2 | [Find-a-bug adversarial tests and stress round](slice-55/plan.md) | R36-01, R36-02, R36-04–07 | 52 and product changes through `989e43d9a` | Complete (`7aaba45f7`): [Executed tests, fixes and stress receipts](slice-55/status.md). |
| 60 | Phase 2 | Harvested V&V + HDF5 equivalence + `10k` DB+WAL footprint check + SDK/docs lockstep | R36-04, R36-06, R36-07 | 50, 51, 52 | Complete (`85b995202`): [slice-60/plan.md](slice-60/plan.md), [slice-60/status.md](slice-60/status.md) (`slice60_harvested_vector_vv` `8/8` pass default + `operator`, cached HDF5 `nytimes-256-angular` + `yahoo-minilm-384-normalized` `Bin1F32` == `Bin1Sq8F32` Recall@10 parity at `MEAN_VEC_PIN_THRESHOLD = 256`, `10k` Path A post-`drain()` DB+WAL `52.88 MiB` vs. `0.8.35` `179.79 MiB` [`-70.6%`], full comparative Track 1 LanceDB/`vec0` multi-adapter scoreboard re-run explicitly deferred to post-`0.8.36` / `0.8.37` WAL checkpointing on published wheels, and full interface/public docs/README lockstep; paired with SDK/MCP/smoke remediation `4207a34f2`, Inspector compatibility `9ebc7c30f`, and rich upgrade-path tests `c032bc88d`). |
| 70 | Phase 2 | Release-state activation, cross-platform `Full` qualification, Trusted Publisher preflight & HITL-gated `v0.8.36` publish | R36-07 | 55, 60 | In progress ([slice-70/plan.md](slice-70/plan.md)): synced onto `origin/main` (`2387aca4d`), activated `release-state-0.8.36.json` + `STATUS-0.8.36.md`, bumped versions to `0.8.36`, preflighted `fathomdb-vector-simd` (`HTTP 404` -> `0.0.0-reserve` + yank + OIDC bind required before tag), completing qualification and HITL sign-off. |
