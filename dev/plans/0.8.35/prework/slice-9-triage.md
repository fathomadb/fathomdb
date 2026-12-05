---
title: FathomDB 0.8.35 Prework Slice 9 — Consolidated Triage
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 9 — Prework Triage (`0.8.35`)

Consolidated proposals from Slices `0–7` in `/mnt/data/worktrees/fathomdb-0.8.35`.

## 1. Scored Proposal Triage Table

| ID | Source Slice | Proposal | Understood (H/M/L) | Risk (H/M/L) | Effort (S/M/L) | Recommendation | Target Slice |
| :--- | :--- | :--- | :---: | :---: | :---: | :--- | :--- |
| **S0-P1** | Slice 0 | Provision worktree `.venv` (`setup-python-owned.sh --provision`), root `node_modules` (`npm ci`), and `src/ts/node_modules` (`npm ci`) | H | L | S | **include** | Slice 10 |
| **S0-P2** | Slice 0 | Define out-of-git raw benchmark trace root and enforce `check-dev-hygiene.sh` | H | L | S | **include** | Slice 10 |
| **S0-P3** | Slice 0 | Enforce `$0` dry-run validation and per-run LLM cost accounting (`<= $50` cap, Gemini Hydrogen) in `competitive.experiment.v3` | H | L | S | **include** | Slice 10 |
| **S1-P1** | Slice 1 | Add `cargo-fuzz` targets for `logical-export/v2` and `DataPlaneIntegrityCursorV1` (via `test-hooks` seam) | H | M | M | **include** | Slice 45 |
| **S1-P2** | Slice 1 | Introduce isolated `experiments/pyproject.toml` + lockfile pinning Track 1–3 Python competitor deps (`lancedb`, `sqlite-vec`, `mem0`, `graphiti`/`zep`, `kuzu`, `hipporag`) separate from shipped wheels | H | L | M | **include** | Slice 10 / 20 |
| **S1-P3** | Slice 1 | Include `experiments/comp_drivers/surrealdb/Cargo.lock` & `sdk_drivers/rust/Cargo.lock` in `cargo audit` and align `sdk_drivers/rust` `sha2` to `"0.11"` | H | L | S | **include** | Slice 10 |
| **S1-P4** | Slice 1 | Decide `fuzz/Cargo.lock` tracking policy (keep gitignored vs. commit for deterministic fuzzing/audit) | H | L | S | **postpone** | Post-`0.8.35` (keep `fuzz/` convention untouched unless Slice 45 needs pinning) |
| **S1-P5** | Slice 1 | Keep `ort = "=2.0.0-rc.10"` and `deny.toml` `unknown-git = "warn"` for `0.8.35` (frozen engine) | H | L | S | **include** (no-op policy) | N/A |
| **S2-P1** | Slice 2 | Reconcile `TRACK-RUNNER-STATUS.md`, `PROGRAM.md`, `tracks/comp-01-nfcorpus-fts.md`, and `competitive-testing-requirements.md` for `0.8.35` (preserving 20 track IDs) | H | L | S | **include** | Slice 10 |
| **S2-P2** | Slice 2 | Prune `experiments/attempts/` `4.9 MiB` sediment (`46` `.tar.gz`/scratch files) | H | L | S | **include** | Slice 10 |
| **S2-P3** | Slice 2 | Delete truly unreferenced one-off configs (`comp-03/recency-verdict.{v3,v4a,v4b,v4c}.json`); keep `extract_01_replay_harness.py`, `comp02_inputs.py`, `a0-envelope.v2.proposed.json`, and `v1`/`v2` classifier policy files (actively referenced by scripts/receipts) | H | L | S | **include** | Slice 10 |
| **S2-P4** | Slice 2 | Mark legacy `0.8.27` configs/examples deprecated and add `sdk.experiment.v2` / `competitive.experiment.v3` examples | H | L | S | **include** | Slice 10 |
| **S2-P5** | Slice 2 | Resolve `dev/performance-benchmarking/gauntlet-v1.2/results/` anomaly (document frozen `0.8.26` exception or relocate with allowlist update) | H | L | S | **include** | Slice 10 |
| **S3-P1** | Slice 3 | Lock `competitive-testing-requirements.md` (`v2`/`v3` schemas, 4th MCP driver, 60-op parity, new metrics, `HITL-01..03`) in Slice 10 | H | L | S | **include** | Slice 10 |
| **S3-P2** | Slice 3 | Update `dev/test-plan.md` incrementally: runner CI smoke rows (Slice 10) + 6 `R35-08` verification rows (Slice 45) | H | L | S | **include** | Slice 10 & 45 |
| **S3-P3** | Slice 3 | Author `docs/benchmarks/` (index + 4 track pages), `docs/release-notes/0.8.35.md`, `mkdocs.yml` nav, and `PUBLIC_DOCS` `0.8.35` updates with `HITL-03` corpus disclosure | H | M | M | **include** | Slice 50 |
| **S3-P4** | Slice 3 | Fix dangling `dev/performance-benchmarking/README.md` ref in `0.8.35/plan.md` and update `RELEASE_SCHEMAS` in `check-public-doc-truth.py` at Slice 50 | H | L | S | **include** | Slice 10 & 50 |
| **S4-P1** | Slice 4 | Upgrade `sdk_benchmark.py` + `sdk_registry.py` to `sdk.experiment.v2`, lift CPU-only lock, add 4th read+write `fathomdb-mcp` driver, cross-OS RSS, and 95% CIs | H | M | L | **include** | Slice 10 |
| **S4-P2** | Slice 4 | Upgrade `competitive_runner.py` + `competitive_run.py` to `competitive.experiment.v3` (multi-dataset inputs, SHA-256 attestations, `$0` dry-run, `$50` Gemini Hydrogen budget, CIs, table/chart gen) | H | M | L | **include** | Slice 10 |
| **S4-P3** | Slice 4 | Build `competitive.adapter.v1`/`v3` adapters & drivers for LanceDB, SQLite+FTS5/`sqlite-vec`, Mem0, Graphiti/Zep, Kùzu, SurrealDB, HippoRAG-2, and FathomDB Track 1–3 | H | M | L | **include** | Slice 20 |
| **S4-P4** | Slice 4 | Implement 4 OS/HW verification harnesses (`CandleBgeEmbedder` + CUDA/Orin concurrent `backup`/`compact`, `ENOSPC`, `SIGKILL` mid-`import`, non-`hard_link` fallback) | H | M | L | **include** | Slice 45 |
| **S4-P5** | Slice 4 | Implement `cargo-fuzz` targets (`logical-export/v2` + `DataPlaneIntegrityCursorV1`) and stateful client-app lifecycle soak | H | M | L | **include** | Slice 45 |
| **S5-P1** | Slice 5 | Wire `test_sdk_benchmark.py`, `test_competitive_runner.py`, `test_sdk_*_driver.py`, `test_mcp_agent_loop.py`, and `sdk_drivers/rust` tests into `agent-test.sh` & CI | H | L | M | **include** | Slice 10 |
| **S5-P2** | Slice 5 | Require `$0` dry-run & checkpoint/resume tests for all Slice 20 competitive adapters | H | L | M | **include** | Slice 20 |
| **S5-P3** | Slice 5 | Opt-in `CandleBgeEmbedder` + CUDA/Tegra concurrent `backup()`/`compact()` test | H | M | M | **include** | Slice 45 |
| **S5-P4** | Slice 5 | Linux `tmpfs`/loopback `ENOSPC` + `vfat`/FUSE `hard_link`-fallback harnesses | H | M | M | **include** | Slice 45 |
| **S5-P5** | Slice 5 | Subprocess `SIGKILL` mid-`fathomdb import` recovery test | H | L | M | **include** | Slice 45 |
| **S5-P6** | Slice 5 | `fuzz_logical_export_v2` + `fuzz_integrity_cursor_v1` targets + bounded corpus smoke | H | M | M | **include** | Slice 45 |
| **S5-P7** | Slice 5 | Opt-in multi-restart stateful client-app lifecycle soak driver | H | M | L | **include** | Slice 45 |
| **S5-P8** | Slice 5 | Receipt-to-claim provenance verification for `docs/benchmarks/` | H | L | S | **include** | Slice 50 |
| **S6-P1** | Slice 6 | Reconcile `TRACK-RUNNER-STATUS.md`, `PROGRAM.md`, `FATHOMDB-BOUNDARY.md`, `comp-01` track (`2026-10-13` -> `dev/0.8.35`) | H | L | S | **include** | Slice 10 |
| **S6-P2** | Slice 6 | Fix dangling `dev/performance-benchmarking/README.md` reference in `0.8.35/plan.md` | H | L | S | **include** | Slice 10 |
| **S6-P3** | Slice 6 | Fix `COMPETITIVE-SCOREBOARDS.md`/`SCOREBOARD.md` renderers and `experiments/README.md` (leave SHA-256-pinned `slice95-release-fidelity-postrun.md` untouched) | H | L | M | **include** | Slice 10 |
| **S6-P4** | Slice 6 | Refresh `docs/embedder.md` & `docs/compatibility/index.md` historical `0.8.30` Orin references with `0.8.35` Track 4 receipts | H | L | S | **include** | Slice 50 |
| **S7-P1** | Slice 7 | **CRITICAL UNBLOCK:** Omit `"public_docs_target_release"` from `release-state-0.8.35.json` during Slices 10–45 so `check-public-doc-truth.py` validates against `0.8.34`; add `"public_docs_target_release": "0.8.35"` in Slice 50 | H | L | S | **include** | Slice 10 & 50 |
| **S7-P2** | Slice 7 | Add `benchmark_harness` filter in `.github/workflows/ci.yml` + `test_ci_proportional_routing.py` lockstep | H | M | M | **include** | Slice 10 |
| **S7-P3** | Slice 7 | Extend `scripts/check-dev-hygiene.sh` to warn on raw trace dumps & nested `target/` dirs under `experiments/` / `docs/benchmarks/` (keep `experiments/runs/` tracked for `measurement_classification`) | H | L | S | **include** | Slice 10 |
| **S7-P4** | Slice 7 | Optimize `agent-test.sh` fast-tier ordering (longest-first + contiguous fast batch) & clean up `test_slice30_g_feature_boundary.py` `/tmp` tempdirs | H | L | S | **include** | Slice 10 |
| **S7-P5** | Slice 7 | Keep `docs/benchmarks/` bare-`mkdocs`-compatible (CommonMark + SVG/PNG); add `cargo check --manifest-path fuzz/Cargo.toml` + `slice50_fuzz_regressions.rs` update; reuse `test-hooks` (avoid `module-boundary-policy.txt` 16/16 limit) | H | M | M | **include** | Slice 45 & 50 |
| **S7-P6** | Slice 7 | Align `release.yml` Node (`26.13.1`)/Python (`3.12`) pins & prune `v0.8.20`/`v0.8.27` legacy branches | M | M | M | **postpone** | Post-`0.8.35` |

## 2. Settled HITL Rulings (`2026-12-05`)

All 4 pre-Slice-0/Slice-9 scope rulings are already recorded in [release-state-0.8.35.json](../../release-state-0.8.35.json) and [plan.md](../plan.md):

- `HITL-01`: LanceDB in Track 1; Graphiti/Zep and HippoRAG-2 both required in Tracks 2/3.
- `HITL-02`: `$50` total priced LLM cap; Gemini Hydrogen pinned as reader/judge.
- `HITL-03`: Held-out Design-Controls corpus not initially committed with FathomDB (disclose in `docs/benchmarks/`).
- `HITL-04`: All 6 pre-1.0 verification hardening items (`R35-08`) included in Slice 45.
