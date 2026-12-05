---
title: FathomDB 0.8.35 Prework Slice 2 — Repo-Wide Cruft Review (Experiments & Benchmarking)
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 2 — Repo-Wide Cruft Review (`0.8.35`)

Read-only audit on `/mnt/data/worktrees/fathomdb-0.8.35` (`dev/0.8.35` off `origin/main` at `7cd49bdbf`), scoped to `experiments/`, `dev/performance-benchmarking/`, and benchmark configs/scripts conflicting with `0.8.35`.

## 1. Baseline Inventory

- **`experiments/` (`17 MiB`):** `108` receipt directories under `experiments/runs/` (`6.0 MiB`), `47` files under `experiments/attempts/` (`4.9 MiB`), `24` config subdirectories + `7` top-level `release-0825-*` files under `experiments/configs/` (`2.6 MiB`), `56` top-level `.py`/`.rs` scripts, `sdk_drivers/`, `adapters/`, `comp_drivers/`, `audits/`, `research/`, and `rust/`.
- **`dev/performance-benchmarking/` (`208 KiB`):** Program docs, Track Runner control, `20` track plans under `tracks/`, and `gauntlet-v1.2/results/`.
- **Active CI/lint bindings:** `agent-lint.sh` runs `measurement_classification validate-tree`; `agent-lint-md.sh` runs `check-track-runner.sh` (requiring all 20 `tracks/*.md`); `agent-test.sh` runs `test-program-experiment-harness`.

## 2. Candidate Table

| Path | Current State | Proposed Action | Rationale |
| :--- | :--- | :--- | :--- |
| `experiments/sdk_benchmark.py`, `sdk_answer.py`, `sdk_registry.py`, `sdk_scoreboard.py`, `sdk_drivers/{python_driver.py,typescript_driver.mjs,rust/}` | Active `sdk.experiment.v1` / `sdk.driver.v1` framework | **keep** (upgrade in Slice 10) | Canonical base for `sdk.experiment.v2`, 4th read+write `fathomdb-mcp` driver, cross-platform RSS, and Track 4 (`R35-01`, `R35-02`). |
| `experiments/competitive_runner.py`, `competitive_product.py`, `competitive_run.py`, `scorecard.py`, `adapters/fathomdb_fts.py`, `comp_drivers/surrealdb/` | Active `competitive.experiment.v1`/`.v2` coordinator + SurrealDB 3.3.0 driver + FTS adapter | **keep** (upgrade in Slice 10/20) | Canonical base for `competitive.experiment.v3` (`R35-01`), Track 1–3 adapters (Slice 20). |
| `experiments/_lib.py`, `fathomdb_test_setup.py`, `measurement_classification.py`, `measurement-classification-policy.v3.json`, `index.jsonl`, `INDEX.md`, `SCOREBOARD.md`, `runs/` | Active experiment ledger, setup gate, and immutable classified receipts | **keep** | Required by `scripts/agent-lint.sh` (`measurement_classification validate-tree`). |
| `experiments/{fathomdb_locomo,mem0_oss,mem0_comparison,fathomdb_oss_facade}.py`, `configs/mem0-oss/` | Active `MEMORY-01` / LoCoMo harnesses & configs | **keep** | Enforced by `scripts/check-track-runner.sh` and `scripts/agent-test.sh`. |
| `experiments/attempts/` (`4.9 MiB`, `46` data/tarball files + `README.md`) | `35` `.tar.gz` COMP-01/02/03 attempt dumps + `11` `*.scratch-record.*.json` files; `0` refs in `tests/`, `scripts/`, `runs/` | **archive** / **delete** | Repo-bloat sediment (`29%` of `experiments/`); raw payloads belong outside git. |
| `experiments/comp02_inputs.py`, `experiments/extract_01_replay_harness.py` | Legacy one-off helpers with `0` inbound refs | **delete** | Unreferenced legacy helpers (`comp02_report.py` is imported by `comp_record.py` -> keep with legacy). |
| `experiments/{comp01_nfcorpus,comp02b_latency,comp_fts,comp_record,baseline_check,comp03_*}.py` (`11` files) | `0.8.27` pre-`competitive.experiment.v3` side-plan scripts | **deprecate-in-place** | Superseded for `0.8.35` by `competitive.experiment.v3` + `experiments/adapters/`; keep intact so `tests/experiments/test_comp*.py` stay valid. |
| `experiments/{answer_01,corpus_*,extract_01,global_01*,graph_*,locomo_*,mcp_agent_loop,reason_01*,release_0825_slice71*,scale_02*,slice35_virtual_mutation_audit,tc5_*,temporal_01*,trace_projection}.py` | Historical `0.8.23`–`0.8.31` track/slice harnesses | **keep** (legacy-frozen) | Executed by `agent-test.sh` or Rust/Python unit tests. |
| `experiments/measurement-classification-policy.{v1,v2}.json`, `experiments/measurement-classification-global-01.v1.json` | Superseded `v1`/`v2` classifier policy & manifest (`56 KiB`) | **archive** / **delete** | Superseded by `v3` / `global-01.v2` (confirm `test_measurement_classification.py` doesn't load `v1`/`v2`). |
| `experiments/configs/competitive/*`, `experiments/configs/sdk/*` | Hardcode `v1` schemas and `"0.8.27"` | **deprecate-in-place** → supersede with `v2`/`v3` examples | Directly conflicts with `0.8.35` `sdk.experiment.v2` & `competitive.experiment.v3`. |
| `experiments/configs/comp-01/*.v1.json`, `comp-02/*.{v1,v2}.json`, `baselines/slice-40-baseline.v1.json` | Pin `"0.8.27"` + dangling `2026-10-15-comp-*` `result_note` paths | **deprecate-in-place** | Retain as historical `0.8.27` provenance for `test_comp_fts.py` with explicit deprecated note. |
| `experiments/configs/comp-03/recency-verdict.{v3,v4a,v4b,v4c}.json`, `experiments/configs/scale-02/a0-envelope.v2.proposed.json` | Unreferenced ad-hoc verdict dumps & stale `pending_hitl` proposal | **delete** | Zero references in `tests/`, `scripts/`, `runs/`, or classifier policy. |
| `dev/performance-benchmarking/{TRACK-RUNNER-STATUS.md,PROGRAM.md,competitive-testing-requirements.md}` | Stale `2026-10-13` / `0.8.27` docs | **reconcile in Slice 10** | Required by `check-track-runner.sh`; update for `0.8.35` without breaking the 20 track IDs. |
| `dev/performance-benchmarking/gauntlet-v1.2/results/graph-retrieval-01-historical-300-0.8.26.record.json` | Single `0.8.26` receipt under `dev/performance-benchmarking/` | **archive** / **relocate** (or document exception) | Allowlisted in `performance-digest-allowlist.json` & `gitleaks-current.toml`; update both if moved. |

## 3. Proposals for Slice 9 Triage

- **S2-P1 (Slice 10):** Reconcile `TRACK-RUNNER-STATUS.md`, `PROGRAM.md`, `tracks/comp-01-nfcorpus-fts.md`, and `competitive-testing-requirements.md` for `0.8.35` while preserving all 20 track IDs required by `scripts/check-track-runner.sh`.
- **S2-P2 (Slice 10):** Prune `experiments/attempts/*.tar.gz` and `*.scratch-record.*.json` (`46` files, `4.9 MiB`) leaving an external-archive pointer in `experiments/attempts/README.md`.
- **S2-P3 (Slice 10):** Delete unreferenced one-off configs/scripts (`extract_01_replay_harness.py`, `comp02_inputs.py`, `comp-03/recency-verdict.{v3,v4a,v4b,v4c}.json`, `scale-02/a0-envelope.v2.proposed.json`, and `v1`/`v2` classifier policies if unused by tests).
- **S2-P4 (Slice 10):** Clearly label legacy `0.8.27` `comp-*` / `sdk` / `competitive` examples as deprecated historical artifacts and add `sdk.experiment.v2` / `competitive.experiment.v3` example manifests.
- **S2-P5 (Slice 10):** Resolve `dev/performance-benchmarking/gauntlet-v1.2/results/` anomaly (relocate or explicitly document as frozen `0.8.26` exception).
