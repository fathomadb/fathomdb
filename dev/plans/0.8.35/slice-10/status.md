---
title: FathomDB 0.8.35 Slice 10 Status
status: COMPLETE
target_release: 0.8.35
slice: 10
date: 2026-12-05
---

# Slice 10 Status — Prework Execution & Benchmark Runner Upgrade (`0.8.35`)

## Delivered

- **WS-1 (Provisioning, Hygiene & Cruft):** Provisioned `.venv`, root `node_modules`, and `src/ts/node_modules`; pruned `46` `experiments/attempts/` sediment files (`4.9 MiB`) and `4` unreferenced `recency-verdict.*` dumps; extended `scripts/check-dev-hygiene.sh` to guard `experiments/` and `docs/benchmarks/` against raw trace dumps and nested `target/` dirs.
- **WS-2 (Governance & Reconciliation):** Reconciled `TRACK-RUNNER-STATUS.md`, `PROGRAM.md`, `FATHOMDB-BOUNDARY.md`, `tracks/comp-01-nfcorpus-fts.md`, `competitive-testing-requirements.md`, `dev/ROADMAP.md`, `0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, `dev/test-plan.md`, and `experiments/README.md`; added isolated `experiments/pyproject.toml` + `scripts/sbom-survey/tiers.toml` (`eval-only`); aligned `experiments/sdk_drivers/rust` `sha2 = "0.11"` + `real_database.rs` `properties: None`; extended `.github/workflows/security-audit.yml` (`cargo audit` + `pip-audit` for `experiments/`).
- **WS-3 (`sdk.experiment.v2` & 4 Drivers):** Fixed `experiments/sdk_registry.py` (`58 -> 60` governed ops, promoting `R35-02` ops into `_MEASURE`); upgraded `sdk_benchmark.py` and `sdk_scoreboard.py` for `sdk.experiment.v2`, `cpu`/`cuda`/`orin` devices, 4th `"mcp"` driver, expanded metric families, and `bootstrap_ci95()`; added `experiments/sdk_drivers/mcp_driver.py` (9 governed MCP tools + `AC32-MCP-SAFETY-09` refusals); added cross-platform peak RSS across Python, TypeScript, and Rust drivers; added `experiments/configs/sdk/sdk-v2.example.json`.
- **WS-4 (`competitive.experiment.v3`):** Upgraded `competitive_runner.py` and `competitive_run.py` for `competitive.experiment.v3`, `$50` / `gemini-hydrogen` budget guard, expanded metrics, and safe receipt path validation; added `experiments/configs/competitive/experiment-v3.example.json`.
- **WS-5 (CI & `agent-test.sh`):** Wired all `9` new/missing experiment/driver pytest suites and `test-rust-benchmark-driver` into `scripts/agent-test.sh` (`fast` tier contiguous batch), fixed Node `v26.x` skip in `test_sdk_benchmark.py`, and fixed `/tmp` tempdir cleanup in `test_slice30_g_feature_boundary.py`.

## Verification

- `bash scripts/agent-lint.sh`: PASS
- `bash scripts/agent-typecheck.sh`: PASS
- `test-program-experiment-harness` (19 pytest files): `314 passed, 6 skipped`
- `cargo test --locked --manifest-path experiments/sdk_drivers/rust/Cargo.toml --target-dir /mnt/data/worktrees/fathomdb-0.8.35/target`: `6 passed`
- `sdk_benchmark.load_plan("experiments/configs/sdk/sdk-v2.example.json")` & `competitive_runner.load_plan("experiments/configs/competitive/experiment-v3.example.json")`: PASS
