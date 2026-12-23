---
title: HITL Gate 1 Independent Adversarial Plan Review Receipt (FathomDB 0.8.39)
status: APPROVED
target_release: 0.8.39
date: 2026-12-22
---

# Independent Adversarial Plan Review — Gate 1 (`0.8.39`)

- **Reviewer:** Independent read-only `TIER_DEEP` (`research` / `pro`) subagent (`5396ee6d-a329-46c2-a327-b9aee8c8725c`)
- **Reviewed Baseline:** `/mnt/data/worktrees/fathomdb-0.8.39` · `dev/0.8.39` · `f5edfd54879199138d5c419c513d983e0263022e`
- **Reviewed Files:** `dev/plans/0.8.39/plan.md`, `dev/plans/0.8.39/slice-10/plan.md`, `dev/plans/0.8.39/prework/slice-9-triage.md`, `dev/plans/0.8.39/research/spike-3a-candle-cpu-batching.md`, `dev/plans/0.8.39/research/spike-3b-jetson-node-lts.md`, `dev/plans/0.8.39/research/cuda-version-adoption.md`, `dev/plans/0.8.39/prework/slice-0.md`, cross-checked against `scope.md`, `remediation-backlog-0.8.35-0.8.38.md`, `AGENTS.md`, and live repo contracts.

## Review Rounds

1. **Initial Review (`REQUEST_CHANGES`):** Identified `2 P1`, `7 P2`, and `8 Nit` findings:
   - `P1 #1`: Disclose all 5 Spike `3a` caveats (`short10k` synthetic vs `scale-10k.json`, byte-length padding `1,204` rows `L2 > 0` / `1` uncentered flip vs isolated `gate4` `B=2..32`, `mixed` 500-row `28.83/s` vs `37.05/s`, `0` bg rows during `2.27 s` burst, unpinned `RAYON_NUM_THREADS=4`) and condition Slice `53` default promotion & permanent `1H-3` ORT parking on an end-to-end exact-token-length-bucketed `10k/300s` + `taskset -c 0,1,2,3` + anti-starvation + literal `L2 = 0.0` / `0` flips proof.
   - `P1 #2`: Add all 6 omitted `scripts/preflight.sh` test callers (`test_check_governed_surface_pin.sh`, `test_check_board_currency.sh`, `test_check_c1_conformance.sh`, `test_check_ledgers.sh`, `test_check_transcript_hygiene.sh`, `test_preflight_release_state.py`) to `W10-5` alongside `test_preflight_landing.sh`.
   - `P2 #3–#9`: Corrected `read.catalog` allowlist delta (`64 -> 65` ops / `107 -> 108` members; `metrics_snapshot` -> `66` ops / `110` members; `graph.neighbors` pre-1.0 replacement `+0`); required `workflow_dispatch` for `security-audit.yml` early-green verification (avoiding `pull_request` `continue-on-error`); separated pure-unit fast-tier `test_slice58_benchmark_integrity.py` from Slice `20` real-DB Track 3 native-tier tests (`test_agent_test_tiers.sh`); clarified encode-only additive `FrozenReadContextV1` `0x50 0x02` framing + `468 B` remaining headroom + `evidence/ranked.rs:731-737` + MCP ruling; preserved `Engine::status()` lock-free invariant + `fathomdb-py/src/engine.rs:1459-1469` + `WriteValidation` workspace matches; added `cte_cap = 2500` & `GraphExpandResultV1`/`ResultWire` to `1F`; split Slice `10` into 4 reviewable commits and split Slice `52` into `52` (`PR-10` + `test_native_artifact_runtime_validation.sh` + `test_ts_cache_coverage_split.sh` + 3-way `npm` pin skew) and `53` (conditional Spike `3a` + mandatory CLI/MCP/Inspector consumer check); added `fathomdb-mcp/tests/manifest.rs` feature-guard test under both `rmcp` options.
   - `Nits #10–#17`: Fixed relative paths in `spike-3a-candle-cpu-batching.md`, brace typo in `slice-10/plan.md`, `src/ts/npm/*/package.json` note in `spike-3b-jetson-node-lts.md`, `RELEASE_SCHEMAS` & `S6-01`/`S6-02` Slice `60` placement, and post-Gate-1 `release-state-0.8.39.json` activation invariants.
2. **`FIX-1` Re-Verification (`APPROVE`):** All `P1`, `P2`, and `Nit` items verified resolved on disk. Non-blocking execution notes:
   - Keep governed-surface sequencing consistent if `metrics_snapshot` lands in Slice `30` (`64 -> 65` / `107 -> 109`) before `read.catalog` in Slice `40` (`65 -> 66` / `109 -> 110`).
   - Confirm `ac_013` / `ac_081` in `perf_gates.rs:745,1478` remain skipped when `AGENT_LONG` is unset during `W10-4`.
