---
title: FathomDB 0.8.40 — Slice 30 Review & Closeout Receipt
status: APPROVED
target_release: 0.8.40
slice: 30
date: 2026-12-31
---

# Slice 30 Review & Closeout Receipt (`HIGH-SCALE-GRAPH-AND-OPS-1F`)

- **Branch / Worktree:** `slice/0.8.40-s30` (`/mnt/data/worktrees/fathomdb-0.8.40-s30`), cut from `dev/0.8.40` @ `877c0e761`.
- **Merge SHA on `dev/0.8.40`:** `6dcc7bd26` (head of `slice/0.8.40-s30` at `a26dc0732`, 12 clean commits including `FIX-1`).
- **Plan Review (`TIER_DEEP` `pro`):** `REQUEST_CHANGES` (Round 1: 6 P1 / 6 P2) -> `REQUEST_CHANGES` (Round 2: 1 P1 / 2 P2) -> **`APPROVE`** (Round 3, committed at `877c0e761`).
- **Independent `2× pro` Adversarial Code Review:**
  - **Code Reviewer A (`pro`, Graph Traversal / `graph.expand` / `GraphArm` / EQP):** **`APPROVE`** on Round 1 (`0 P1`, 6 minor P2 advisories; test/docstring P2-1 & P2-5 resolved in `a26dc0732`).
  - **Code Reviewer B (`pro`, Gate 1 Ruling #4 Watermarked `status()` / `doctor` / `check_integrity` / Streaming Ops):** Round 1 `REQUEST_CHANGES` (`0` production watermark/concurrency/integrity defects; 1 blocking test-rigor P1 in `w30_4b_fm12` + P2 advisories) -> targeted Round 2 re-review on `a26dc0732` (Lever #1) -> **`APPROVE`**.

## Delivered Commits (`877c0e761..a26dc0732`)

1. `961949af5` — `W30-1`: bounded iterative Rust BFS in `graph_expand/traversal.rs` replacing multi-hop `WITH RECURSIVE` while preserving exact `ADR #113` `cte_cap = 2500` semantics & pre-/post-`ANALYZE` partial-index seeks.
2. `31a1eb36e` — `W30-2`: Schema-42 covering-index depth-1 streaming keyset pushdown (`execute_depth1_streaming`, true 4-column B-tree seeks, zero `USE TEMP B-TREE FOR ORDER BY`, `prepare_cached`, single-frontier `freq == 1` skip, `slice60_fix{2_runtime,4_rss,5_rss}.rs` alignment + `hub-25000` test).
3. `664b2e07a` — `W30-3`: bounded `search(use_graph_arm = true)` Phase-2 `UNION ALL` with per-arm subquery `LIMIT 64/256`, explicit `INDEXED BY` (2 active / 4 active+superseded arms), and `prepare_cached`.
4. `fde65db6f` — `W30-4a` (landed FIRST per Gate 1 Ruling #4): `pending_edge_projection_from_where` `CROSS JOIN` + `canonical_edges_write_cursor_body_idx`; unconditional streaming `sp = 2` (`_fathomdb_source_links` with `already_covered_by_sp1` dedup) & `sp = 3` (`_fathomdb_artifact_revisions`) in `DataPlaneIntegrityCheckV1::DependencyChain`; streaming `4,096`-row `collect_operator_provenance_integrity_findings` in `Engine::check_integrity(full = true)` (`E_CORRUPT_PROVENANCE_INTEGRITY`, `dev/design/recovery.md#e-corrupt-provenance-integrity`).
5. `c91a8e118` — `W30-4b`: zero-blind-window `ProvenanceVerifiedWatermark` + `TrustedCommitter::{Primary, ProjectionWorker(usize)}` commit chain over `_fathomdb_scope_visibility_watermarks` + `_fathomdb_read_visibility_state` + `PRAGMA main.data_version` + 6 static `USING INTEGER PRIMARY KEY (rowid>?)` incremental SQL strings + ALL 12 mandatory Gate 1 Ruling #4 failure-mode unit tests, happy-path tests, and E2E test.
6. `01d8e4185` — `W30-5`: `4,096`-row streaming `collect_operator_edge_endpoint_findings` with SQL active-endpoint fast-path; `has_source_deps` gate + batched `_fathomdb_projection_terminal` writes on both node & edge loops in `projection_rebuild.rs`; pre-item per-active-slot work-unit cursor accounting (`si = 0 / 1 / idx + 1`) in `data_plane_integrity/streaming.rs`.
7. `c2156e768`, `59a36fc3b`, `32b7c1039`, `6aa74f8be`, `35aa0a95d` — `W30-6`: wired `tests/experiments/test_graph_expand_01.py` into `scripts/agent-test.sh`, added `AGENT_LONG=1`/`FATHOMDB_SCALE_QUAL=1` `100k`/`1M`/`100k` qualification test (`tests/slice30_high_scale_qualification.rs`), expanded `scripts/check-low-core-concurrency.sh` (`slice50_logical_export_and_rebuild`, `slice40_day2_ops`), refreshed `docs/generated/contributor-map.md` sha256, and updated `slice50_drain_scan_bound.rs` index expectation.
8. `a26dc0732` — `S30 FIX-1`: resolved Reviewer B P1 (`w30_4b_fm12` genuine in-tx `commit_hook` + `actuate` rollbacks and `coalescing = 1` Subcase A1 trigger) plus B-P2-1/3/4/6 and A-P2-1/5.

## Empirical `100k` / `1M` / `100k` Scale Qualification Receipt (Unoptimized Debug Build)

- **`hub-500 d2` -> `130k`-edge superhub:** `321.38 ms`, `sql_stmts = 801`, `complete = false`, `truncation_reason = Some(CteCap)` (eliminated `10.1 s` `WITH RECURSIVE` explosion).
- **`hub-25000 d1` pagination (20 pages, 1,000 targets):** `531.82 ms` total (`26.59 ms/page`), exact `work_units = 51/page`, `0` `GraphExpansionBoundExceeded`.
- **Post-write `status()` (`100k`/`1M`/`100k`):** cold full scan `3,341.88 ms` (`full_scans = 1`) vs. post-write watermarked `1,184.66 ms` (`full_scans = 1`, `incr_scans = 1`, **`2.82×` faster** with zero full provenance scan).
- **`Engine::check_integrity(full = true)`:** `28.28 s`, **`VmHWM` delta = `0.06 MiB`**, `Section::Clean`.
- **`Engine::rebuild_projections()`:** `98.11 s` (`rows_rebuilt = 100,002`), **`VmHWM` delta = `128.92 MiB`** (`< 256 MiB`).
- **`doctor data-plane-integrity` (`ProjectionGeneration` 10k-unit step):** exact `checked_count = 10,000`.
- **E2E external trigger-bypassing tamper at `100k`/`1M` scale:** caught by `status()` (`ProjectionGenerationCorrupt`), resumable `doctor DependencyChain` (`sp = 3`, `DependencyDerivedOwnerMissing`), and `check_integrity(full = true)` (`E_CORRUPT_PROVENANCE_INTEGRITY`).

## Verification Gates Passed (Final `a26dc0732`)

- Unfiltered `fathomdb-engine --lib`: `379/379` (default) and `411/411` (full Linux feature union).
- `slice30_high_scale_graph_and_ops`: `26/26`; `op_hooks_suite`: `280/280` (`78/78` `slice55_data_plane_integrity`); full `fathomdb-engine` `nextest`: `2,466/2,466`.
- `scripts/check-test-target-coverage.py`: PASS (`266` targets).
- `scripts/check-low-core-concurrency.sh`: PASS (`3×13` on `cpus=0,1`).
- `scripts/tests/slice65_managed_connection_owners.py`: PASS (zero new SQLite connections); `pytest tests/experiments/test_sdk_registry.py tests/experiments/test_graph_expand_01.py`: `10/10` PASS.
- `scripts/setup-python-owned.sh --build`, `scripts/agent-lint.sh`, and `scripts/agent-verify.sh --tier=fast` (`56/57` pass, `1` skipped `test-surrealdb-competitive-driver`, `0` fail): ALL PASS.
