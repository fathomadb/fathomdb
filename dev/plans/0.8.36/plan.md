---
title: FathomDB 0.8.36 release plan (draft)
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# FathomDB `0.8.36` Release Plan (Draft)

> **Status: DRAFT (Phase A Prework — Slice 0 complete on `dev/0.8.36`).**
> Stacked on `dev/0.8.35` fork-point `6fd2bc180` until `0.8.35` merges to
> `origin/main`. Tracked `dev/plans/release-state-0.8.36.json` and
> `dev/plans/runs/STATUS-0.8.36.md` are intentionally deferred until after the
> post-`0.8.35` rebase (`git rebase --onto origin/main 6fd2bc180 dev/0.8.36`)
> so `scripts/release-current.py` never observes two live releases in one
> checkout. Publication of `v0.8.36` always requires separate explicit HITL
> authorization.

## Release Parameters

- **Project:** FathomDB
- **Development branch:** `dev/0.8.36` (stacked on `dev/0.8.35` at `6fd2bc180`;
  rebase target `origin/main` after `0.8.35` lands)
- **Development worktree:** `/mnt/data/worktrees/fathomdb-0.8.36`
- **Durable plan directory:** `dev/plans/0.8.36/`
- **Release kind:** Public release (`v0.8.36` after HITL publication gate)
- **Ceremony profile:** **`Full`** (`Schema / Durability / Security` — Schema
  `40 -> 41` migration, replacement of `sqlite-vec`/`vec0` storage engine,
  multi-platform SIMD kernels, and cross-OS public packaging)
- **Parallel prototype coordination:** Path A ADR (`ADR-0.8.36`), design,
  verification plan, and prototype crates (`fathomdb-vector-simd`,
  `fathomdb-vector-proto`) are staged cleanly on `experiment/rust_vec`
  (`/mnt/data/worktrees/experiment-rust-vec`) for conflict-free integration
  into `dev/0.8.36` Phase 2 after Phase 1 lands.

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
  - No `ADR-0.8.28` policy amendment is proposed in `0.8.36`; refresh adoption
    signals in Prework Slice 1/0 if any upstream toolkit/driver floor changes
    before Slice 9.

## Requirements and Acceptance Signals (Draft)

| ID | Phase | Requirement | Falsifiable acceptance signal |
| --- | --- | --- | --- |
| R36-01 | Phase 1 | Standalone-to-grouped `fathomdb-engine/tests/` consolidation | Eligible standalone tests (starting from `83` standalone / `14` grouped) migrate into thematic grouped crates with exact `#[test]` bijection, green `scripts/check-test-target-coverage.py`, and measured compile/link reduction. |
| R36-02 | Phase 1 | Approved repo cleanup/rearrange & targeted public fixes | Every Slice 9-approved cleanup/rearrange item and targeted defect fix lands with TDD regression tests and clean `scripts/agent-lint.sh` / `scripts/check-dev-hygiene.sh`. |
| R36-03 | Phase 1 | `TC-74` `--serial` default retirement (bar-gated) | Once `>= 5` consecutive green sharded `nextest` CI runs on `main` (currently `2 / 5`) and `TC-29`/`TC-72`/concurrent-drop isolation are verified, switch local `agent-test.sh` default to `--nextest` (keeping `--serial` explicit) and retire `rust-workspace-race-report`. |
| R36-04 | Phase 2 | Path A packed-`BLOB` tables & `fathomdb-vector-simd` kernel | Normal SQLite tables (`_fathomdb_vector_meta`, `_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_attrs`, `_fathomdb_vector_chunk_sq8`, `_fathomdb_vector_row_loc`, `_fathomdb_vector_f32`) + AVX2/NEON/portable SIMD kernels pass exactness, harvested reference tests, and HDF5 recall/latency gates (`Bin1F32` and `Bin1Sq8F32`, reserved `RaBitQ` slots). |
| R36-05 | Phase 2 | Schema `40 -> 41` atomic migration & `sqlite-vec` removal | `fathomdb migrate` upgrades `0.8.30+` / Schema `40` databases atomically inside `BEGIN IMMEDIATE` (with `DELETE FROM vector_default` before `DROP TABLE` for `secure_delete`), removes `sqlite-vec` from shipped binaries/wheels, and rolls back cleanly on injected fault. |
| R36-06 | Phase 2 | Day-2, `logical-export/v2`, thin-replica & `0.8.37` invariants | `logical-export/v2` interoperates cleanly between `0.8.34`/`0.8.35` (`vec0`) and `0.8.36` (Path A) including `--reuse-vectors`; `embedder = None` opens cleanly; `VACUUM INTO`, bounded `compact_dead_chunks`, `secure_delete` slot zeroing, and `10_000`-unit resumable `doctor data-plane-integrity` all pass. |
| R36-07 | Phase 2 | Public `v0.8.36` qualification, docs lockstep & release | Full `agent-verify.sh`, `check-low-core-concurrency.sh`, cross-OS `ci.yml` on `main`, Tegra/CUDA qualification, docs/interface/ADR lockstep, and HITL-gated multi-registry publish + post-publish smoke verification pass. |

## Draft Slice Ladder

| Slice | Phase | Title | Requirements | Depends on | Notes |
| --- | --- | --- | --- | --- | --- |
| 0–9 | Prework | Phase A audits (`Slices 0–7`), triage (`Slice 9`), HITL Gates 1–2, and `Slice 10` plan | All | `0.8.35` fork (`6fd2bc180`) | Read-only audits; no product edits before Slice 9 approval. Captures Phase 2 HITL rulings (`H1`–`H3` from `experiment/rust_vec` `phase2-path-a-plan.md`). |
| 10 | Phase 1 | Prework triage execution, repo cleanup/rearrange & targeted fixes | R36-02 | 0–9 | Executes approved Slice 9 items and provisions full owned native `.venv` wheel + TS deps. |
| 20 | Phase 1 | Standalone-to-grouped `fathomdb-engine/tests/` consolidation & `TC-74` gate check | R36-01, R36-03 | 10 | Cuts engine test link overhead before Path A slices begin; coordinates `test_targets.py` isolation rules with `cargo-nextest`. |
| 30 | Phase 2 | `fathomdb-vector-simd` promotion + sibling `_fathomdb_vector_chunk_sq8` + `vector_storage` | R36-04 | 20 | Integrates `experiment/rust_vec` `ADR-0.8.36`, AVX2/NEON/portable SIMD kernels, and packed-`BLOB` vector storage layer. |
| 40 | Phase 2 | Schema `41` + `TABLE_MANIFEST` + `OptInVector` + atomic `40 -> 41` `migration_runner` removing `vec0` | R36-05 | 30 | Atomic `BEGIN IMMEDIATE` migration (`DELETE` before `DROP` for `secure_delete`) and `sqlite-vec` runtime removal. |
| 50 | Phase 2 | Projector, search arm, dynamic `attr_<hex>` properties, bounded `compact_dead_chunks`, `logical-export/v2`, Inspector & flakey harness | R36-04, R36-06 | 40 | Lifts `vec0`'s 8-slot attr cap, wires `logical-export/v2` (`--reuse-vectors`), `embedder = None`, `VACUUM INTO`, resumable integrity, Inspector, and crash-recovery harness. |
| 60 | Phase 2 | Harvested V&V + HDF5 equivalence + SDK/docs lockstep | R36-04, R36-06, R36-07 | 50 | Harvested `sqlite-vec`/`vec1` + real HDF5 parity/recall verification and full interface/public docs lockstep. |
| 70 | Phase 2 | Cross-platform `Full` qualification, Trusted Publisher preflight & HITL-gated `v0.8.36` publish | R36-07 | 60 + `0.8.35` on `main` | Ensures post-`0.8.35` rebase onto `origin/main` + `release-state-0.8.36.json` / `STATUS-0.8.36.md` activation, bumps versions to `0.8.36`, verifies `fathomdb-vector-simd` crates.io Trusted Publisher + `promote-npm-latest`, runs full cross-OS/Tegra/CUDA qualification, and publishes after explicit HITL sign-off. |
