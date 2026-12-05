---
title: FathomDB 0.8.35 Prework Slice 7 — CI/CD & Release-Friction Forensics
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 7 — CI/CD & Release-Friction Forensics (`0.8.35`)

Read-only audit of `scripts/agent-verify.sh`, `scripts/agent-test.sh`, `scripts/agent-lint.sh`, `scripts/check-dev-hygiene.sh`, `scripts/check-public-doc-truth.py`, `.github/workflows/{ci,release,docs-pages}.yml` in `/mnt/data/worktrees/fathomdb-0.8.35`.

## 1. Executive Summary

`0.8.34` Slice 56/60 eliminated the monolithic CI `verify` bottleneck via `cargo-nextest` archive sharding, `pytest-xdist`, `sccache`, `uv`, consolidated governance jobs, and `Swatinem/rust-cache`. For `0.8.35`, seven concrete CI/CD and release-friction gaps remain—headed by an immediate `agent-lint.sh` / `verify-fast` blocker (`public_docs_target_release: "0.8.35"` already set in `release-state-0.8.35.json` before `PUBLIC_DOCS` are bumped), blind spots in `ci.yml` `changes` routing and `check-dev-hygiene.sh` for `experiments/` and `docs/benchmarks/`, local `--serial` / fast-batch scheduling lag, and `fuzz/` + `module-boundary-gate` constraints affecting Slice 45 (`R35-08`).

## 2. Friction Findings Table

| ID | Area | Evidence / Source | Impact on `0.8.35` |
| :--- | :--- | :--- | :--- |
| **F7-01** | **Immediate `public-doc-truth` failure on `dev/0.8.35`** | `release-state-0.8.35.json` sets `"public_docs_target_release": "0.8.35"`, whereas `PUBLIC_DOCS` still target `0.8.34`. `check-public-doc-truth.py` exits `1`; `RELEASE_SCHEMAS` lacks `"0.8.35": 40`; `generate-public-docs.py` hardcodes `release/0.8.34/`. | **Blocks `agent-lint.sh`, `agent-verify.sh`, and CI `verify-fast`** on every commit until Slice 50 unless `public_docs_target_release` is set to `"0.8.34"` until Slice 50. |
| **F7-02** | **`check-dev-hygiene.sh` does not guard `experiments/` or `docs/benchmarks/`** | Scans only `dev/`; `experiments/` already holds `686` tracked files (`17 MiB`) across `110` subdirs in `experiments/runs/`. | Raw `0.8.35` benchmark traces or nested `target/` dirs under `experiments/` / `docs/benchmarks/` emit zero warnings. |
| **F7-03** | **CI `changes` routing & `agent-test.sh` omit `sdk_benchmark` / `competitive_runner` / Rust driver** | `ci.yml` `paths-filter` has no filter for `experiments/**`, `tests/experiments/**`, `docs/benchmarks/**`, or `fuzz/**`; `agent-test.sh` omits `test_sdk_benchmark.py`, `test_competitive_runner.py`, `test_sdk_*_driver.py`, `test_mcp_agent_loop.py`; `experiments/sdk_drivers/rust` is never built/tested in CI. | `R35-01` / `R35-02` runner upgrades lack proportional CI routing and cross-OS smoke. |
| **F7-04** | **Local `agent-verify.sh` / `agent-test.sh` serial bottleneck & fast-tier batch split** | Local `agent-test.sh` mandates `--serial`; slow Rust-compiling fast suites sit at the end of the fast block; `test-program-experiment-harness` & `test-ledgerwatch` sit after heavy serial suites; `test_slice30_g_feature_boundary.py` leaves `/tmp` tempdirs. | Slow local turnaround and suboptimal fast-tier batching. |
| **F7-05** | **`docs/benchmarks/` `mkdocs` & Pages coupling** | `ci.yml` `docs` and `docs-pages.yml` install bare `mkdocs` only (default theme, zero plugins). | `docs/benchmarks/` must use plain CommonMark + static SVG/PNG assets (no extra `mkdocs` plugins). |
| **F7-06** | **`cargo-fuzz` isolation & `module-boundary-gate` `16/16` ceiling for Slice 45** | `fuzz/` is never `cargo check`ed in CI/`agent-typecheck.sh`; `slice50_fuzz_regressions.rs` asserts the 7 existing fuzz target filenames; `module-boundary-policy.txt` is at `16/16` (`128/128` bits); `ubuntu-latest` blocks unprivileged userns via AppArmor. | Slice 45 fuzz targets need `cargo check` + `slice50_fuzz_regressions.rs` update; reuse `test-hooks` rather than adding a feature bit; guard `ENOSPC`/FUSE mount tests on capability. |
| **F7-07** | **Residual `release.yml` toolchain skew & `PR-07` workflow absence** | `release.yml` pins Node `25.9.0` vs `ci.yml` `26.13.1`, Python `3.11` vs `3.12`; `.github/workflows/security-audit.yml` is absent. | Low immediate blocker; hygiene debt. |

## 3. Proposals for Slice 9 Triage

- **S7-P1 (Slice 10 + Slice 50):** Set `"public_docs_target_release": "0.8.34"` in `release-state-0.8.35.json` during Slices 10–45 to unblock `agent-lint.sh` / `verify-fast`; in Slice 50, flip to `"0.8.35"`, add `"0.8.35": 40` to `RELEASE_SCHEMAS` in `scripts/check-public-doc-truth.py`, and update `scripts/generate-public-docs.py`.
- **S7-P2 (Slice 10):** Wire `test_sdk_benchmark.py`, `test_competitive_runner.py`, `test_sdk_python_driver.py`, `test_sdk_typescript_driver.py`, `test_mcp_agent_loop.py`, `test_sdk_registry.py`, and `test_sdk_scoreboard.py` into `scripts/agent-test.sh`; add `benchmark_harness` filter in `ci.yml` `changes` + `cargo test --manifest-path experiments/sdk_drivers/rust/Cargo.toml` + `test_ci_proportional_routing.py` lockstep.
- **S7-P3 (Slice 10):** Extend `scripts/check-dev-hygiene.sh` and `.gitignore` to guard `experiments/` and `docs/benchmarks/` against raw trace dumps and nested `target/` dirs.
- **S7-P4 (Slice 10):** Optimize `agent-test.sh` fast-tier ordering (longest-first + contiguous fast batch), clean up `test_slice30_g_feature_boundary.py` `/tmp` tempdirs, and evaluate `TC-74` `--nextest` transition once 5 green sharded `ci.yml` runs accumulate on `main`.
- **S7-P5 (Slice 45 + Slice 50):** Keep `docs/benchmarks/` compatible with bare `mkdocs` (CommonMark + static SVG/PNG); add non-nightly `cargo check --manifest-path fuzz/Cargo.toml`, update `slice50_fuzz_regressions.rs` for the two new Slice 45 fuzz targets, reuse `test-hooks`, and capability-guard `ENOSPC`/FUSE mount tests.
- **S7-P6 (Postpone):** Align `release.yml` Node/Python pins and prune legacy `v0.8.20`/`v0.8.27` branches (defer unless Node 25 vs. 26 N-API drift hits).
