---
title: FathomDB 0.8.35 Slice 10 Plan — Prework Execution & Benchmark Runner Upgrade
status: DRAFT
target_release: 0.8.35
slice: 10
date: 2026-12-05
---

# Slice 10 Plan — Prework Execution & Benchmark Runner Upgrade (`0.8.35`)

## 1. Goal & Scope

Execute all Slice 10 prework triage items (`S0-P1..P3`, `S1-P2..P3`, `S2-P1..P5`, `S3-P1..P2`, `S3-P4`, `S4-P1..P2`, `S5-P1`, `S6-P1..P3`, `S7-P1..P4`) and upgrade FathomDB's configurable, repeatable benchmarking toolchain (`R35-01`, `R35-02`) on `dev/0.8.35` without altering any engine/SDK product behavior.

## 2. Non-Goals

- No engine, schema (`40`), or public SDK API changes.
- No corpus-specific competitive adapter or Track 1–3 oracle implementations (Slice 20) and no priced LLM benchmark runs (Slices 30/40).
- No `docs/benchmarks/` authoring, full chart rendering, or `PUBLIC_DOCS` `0.8.35` flip (Slice 50).

## 3. Workstreams

### WS-1: Environment, CI Unblock & Hygiene Guardrails

1. **Worktree provisioning (`S0-P1`):** Run `bash scripts/setup-python-owned.sh --provision`, `npm ci` at worktree root, and `cd src/ts && npm ci`.
2. **Immediate `agent-lint.sh` unblock (`S7-P1`):** Keep `"public_docs_target_release"` **omitted** from `dev/plans/release-state-0.8.35.json` during Slices 10–45 so `scripts/check-public-doc-truth.py` validates against published `0.8.34` docs until Slice 50.
3. **Artifact hygiene & raw trace root (`S0-P2`, `S7-P3`):**
   - Designate `/mnt/data/fathomdb-bench-traces/` (outside git) as the canonical out-of-repo raw benchmark trace root (override via `FATHOMDB_BENCH_TRACE_ROOT`).
   - Extend `scripts/check-dev-hygiene.sh` with advisory checks for banned raw trace suffixes (`.sqlite*`, `.log`, `.profdata`, oversized `.jsonl`/`.csv`) and nested `target/` dirs under `experiments/` and `docs/benchmarks/`. Do **not** `.gitignore` `experiments/runs/*` (tracked `experiments/runs/<run_id>/{record.json,measurement-classification.v2.json}` are required by `measurement_classification validate-tree`).
4. **Cruft & sediment cleanup (`S2-P2`, `S2-P3`, `S2-P4`, `S2-P5`, `S6-P3`):**
   - Prune `experiments/attempts/` (`46` `.tar.gz`/scratch files, `4.9 MiB`), leaving an external-archive pointer in `experiments/attempts/README.md`.
   - Delete truly unreferenced one-off configs (`experiments/configs/comp-03/recency-verdict.{v3,v4a,v4b,v4c}.json`). Leave `extract_01_replay_harness.py`, `comp02_inputs.py`, `a0-envelope.v2.proposed.json`, `v1`/`v2` classifier policy files, and SHA-256-pinned `experiments/configs/scale-01/slice95-release-fidelity-postrun.md` untouched.
   - Mark legacy `0.8.27` configs/examples deprecated (preserving JSON schema validity for existing tests) and add `sdk.experiment.v2` / `competitive.experiment.v3` example manifests under `experiments/configs/{sdk,competitive}/`.
   - Resolve `dev/performance-benchmarking/gauntlet-v1.2/results/` anomaly (document as frozen `0.8.26` exception or relocate with `performance-digest-allowlist.json` & `gitleaks-current.toml` update).

### WS-2: Benchmark Governance & Legacy Track Reconciliation

1. **Reconcile `dev/performance-benchmarking/` (`S2-P1`, `S3-P1`, `S6-P1`, `S6-P2`):**
   - Update `TRACK-RUNNER-STATUS.md` (past `2026-10-13` to `dev/0.8.35`), `PROGRAM.md`, `FATHOMDB-BOUNDARY.md`, and `tracks/comp-01-nfcorpus-fts.md` to mark pre-`0.8.35` tracks historical/superseded and register `0.8.35` Tracks 1–4 while preserving all 20 track IDs enforced by `scripts/check-track-runner.sh`.
   - Update `competitive-testing-requirements.md` for `sdk.experiment.v2`, `competitive.experiment.v3`, 60-op SDK parity (Rust/Python/TS), 9-tool governed `fathomdb-mcp` driver (`AC32-MCP-SAFETY-09`), expanded metrics, `HITL-01..03`, and `0.8.34` published / `0.8.35` release-mode candidate package attestation.
2. **Test plan & `experiments/` README (`S3-P2`, `S6-P3`):** Add Slice 10 `R35-01`/`R35-02` runner CI smoke rows to `dev/test-plan.md`; update `experiments/README.md` (remove hardcoded `0.8.29` lock path and `eval/*/config.py` ref).
3. **Competitor dependency isolation & Rust lockfile audit (`S1-P2`, `S1-P3`):**
   - Add isolated `experiments/pyproject.toml` + lockfile (omitting `[tool.pytest.ini_options]`, preserving `src/python/pyproject.toml` `dependencies = []`), and register `experiments/` as `eval-only` in `scripts/sbom-survey/tiers.toml`.
   - Align `experiments/sdk_drivers/rust/Cargo.toml` `sha2` to `"0.11"` and update `.github/workflows/security-audit.yml` (`paths:` + `cargo audit --file` for `experiments/{comp_drivers/surrealdb,sdk_drivers/rust}/Cargo.lock` + `pip-audit` for `experiments/`).

### WS-3: `sdk.experiment.v2`, 4 Drivers (incl. MCP) & Cross-Platform Telemetry (`R35-01`, `R35-02`)

1. **Fix live `sdk_registry.py` drift & upgrade `sdk_benchmark.py` (`S4-P1`):**
   - Reconcile `experiments/sdk_registry.py` (`58 -> 60` governed ops, adding `engine.backup` and `engine.compact`) and update `tests/experiments/test_sdk_registry.py`.
   - Implement `sdk.experiment.v2` schema with dataset/package SHA-256 attestations, warmup vs. timed repetitions, hardware/device profile (`cpu`, `cuda`, `orin`), and paired-cell rules; lift `_load_arm()` `device != "cpu"` hard-lock.
   - Promote `open`, strict/bulk `write`/`actuate`, `graph.expand`, `freeze_read_context` + `resolve_evidence*`, `erase_source`/`purge`, and scoped multi-caller queries into measured operations for Rust/Python/TS SDK drivers.
   - Add **4th read+write `fathomdb-mcp` driver** covering the 9 governed MCP tools (`actuate`, `put_latest_state`, and 7 read tools) and explicitly marking non-MCP ops (`erase_source`, `purge`, `backup`, `compact`, bulk non-strict writes per `AC32-MCP-SAFETY-09`) unsupported.
   - Implement **cross-platform peak RSS** (Linux `/proc/self/status`, macOS `getrusage`/`mach_task_basic_info`, Windows `GetProcessMemoryInfo`) across all 4 drivers.
   - Add metric schema slots + **paired bootstrap 95% CI** estimator (leaving Track 1–3 corpus-specific evaluators to Slice 20 adapters).

### WS-4: `competitive.experiment.v3` & Scoreboard Renderers (`R35-01`, `R35-02`)

1. **Upgrade `experiments/competitive_runner.py`, `experiments/competitive_run.py`, & `experiments/scorecard.py` (`S0-P3`, `S4-P2`, `S6-P3`):**
   - Implement `competitive.experiment.v3` supporting multi-file track inputs, package/wheel SHA-256 attestations, `$0` dry-run validation, per-run LLM cost accounting (`<= $50` cap, Gemini Hydrogen), checkpointed resume, paired bootstrap 95% CIs, and `measurement-classification.v2.json` emission.
   - Fix `COMPETITIVE-SCOREBOARDS.md` and `SCOREBOARD.md` renderers (fixture-tested in Slice 10; full `docs/benchmarks/` chart rendering deferred to Slice 50) and forbid `/tmp` or deleted `dev/` paths in new receipts.

### WS-5: CI & `agent-test.sh` Wiring (`S5-P1`, `S7-P2`, `S7-P4`)

1. Wire `test_sdk_benchmark.py` (fixing the Node `v25.` skip for Node `v26.x`), `test_competitive_runner.py`, `test_sdk_python_driver.py`, `test_sdk_typescript_driver.py`, `test_mcp_agent_loop.py`, `test_sdk_registry.py`, `test_sdk_scoreboard.py`, and `cargo test --manifest-path experiments/sdk_drivers/rust/Cargo.toml` into `scripts/agent-test.sh`.
2. Add `benchmark_harness` filter (`experiments/**`, `tests/experiments/**`) to `.github/workflows/ci.yml` + `test_ci_proportional_routing.py` lockstep, scoping cross-OS RSS/repeatability smoke to Linux + target Windows/macOS jobs where Python/Node are provisioned.
3. Group `fast` suites into one contiguous longest-first block before `heavy` in `scripts/agent-test.sh` (preserving `check-agent-test-tier-totality.sh`) and clean up `test_slice30_g_feature_boundary.py` `/tmp` tempdirs.

## 4. TDD & Verification Plan

- **RED → GREEN:** Write failing tests first for `sdk.experiment.v2` / `competitive.experiment.v3` schema validation, 2-root identical-treatment-hash repeatability, 60-op SDK vs. 9-tool MCP driver parity, cross-platform RSS extraction, `$0` dry-run + `$50` budget guard, and paired bootstrap 95% CI calculation.
- **Verification commands:**
  - `./scripts/agent-lint.sh` (incl. `check-release-state-views.sh`, `check-public-doc-truth.py`, `check-track-runner.sh`, `measurement_classification validate-tree`)
  - `bash scripts/check-board-currency.sh --tip HEAD`
  - `./scripts/agent-test.sh` (or targeted `pytest tests/experiments/` + `cargo test --manifest-path experiments/sdk_drivers/rust/Cargo.toml` during iteration, then full gate)
