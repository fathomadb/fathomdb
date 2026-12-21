---
title: FathomDB 0.8.38 Slice 59 — Post-Remediation Full-Surface Testing Plan
status: DRAFT
target_release: 0.8.38
date: 2026-12-20
---

# Slice 59 Plan — `POST-REMEDIATION-FULL-TESTING`

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and owner ladder amendment `seq-452` `LADDER-AMEND-038-S59`).
**Candidate Baseline:** `dev/0.8.38` after Slice `58` landing (`826e524f6` / `2277902e6`; all 28 Wave 1 + Wave 2 findings remediated, 4/4 live KVM mid-`INFLIGHT` + `RESTART` verified).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s59` (branch `feat/0.8.38-s59`, cut from `dev/0.8.38` after independent Gemini Carbon Medium plan review returns `APPROVE`).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `59` workers never edit those files.

## 1. Purpose & Feature-Complete Verification Scope

Slice `58` landed 28 targeted fixes across `59` files spanning `open.rs`, `migration_runner.rs`, `day2_ops.rs`, `packed_vector/mod.rs`, `filter.rs`, `search/vector_arm.rs`, `snippet_query.rs`, `search/fusion_stage.rs`, `collapse/hydrate.rs`, `fathomdb-mcp`, Python SDK (`config.py`, `read.py`, `_sdk_*.py`), TypeScript SDK (`write.ts`), `fathomdb-dmflakey-harness`, and `experiments/`. Slice `59` executes a **dedicated, organized, full-surface testing pass** across every `0.8.38` feature and every workspace crate **before** Slice `60` freezes version pins, syncs public docs, and pushes for 5-platform hosted CI.

### Hard Guardrails

- **Zero unapproved feature churn:** Schema stays `41`; `scripts/governed-surface-pin.json` (`64` ops / `107` allowlist / `50` shared errors) stays unchanged; `seq-445` / `seq-451` scope boundaries remain enforced.
- **Zero mocked databases or locks (`AGENTS.md` §10):** Every test hits real built binaries, real owned Python wheels, real built TypeScript N-API bindings, real SQLite stores, and real OS locks.
- **Zero paid external API calls:** Experiment regression tests run strictly offline / dry-run / stubbed (`$0.00` spend).
- **Strict TDD on any surfaced defect:** If any suite uncovers a real defect, write a failing minimal regression test first (RED -> GREEN), re-verify all affected suites, and submit the diff for independent Gemini Carbon (Medium) review before merging to `dev/0.8.38`.
- **Never touch `/home/coreyt/projects/fathomdb`.**

## 2. Organized Feature-by-Feature Verification Matrix

| Workstream | Features & Surfaces Covered | Exact Commands (Executed in `/mnt/data/worktrees/fathomdb-0.8.38-s59`) | Pass Oracle |
| --- | --- | --- | --- |
| **`T59-1` Full Workspace Gate (`agent-verify`)** | All 14 Rust crates (unit + integration), clippy, rustfmt, migration/module boundaries, Python wheel (`setup-python-owned.sh --provision --build`) + `ruff` + `pyright` + full `src/python/tests/`, TypeScript (`npm ci`, `build:native:debug`, `tsc`, full `src/ts/tests/`), `actionlint`, `lychee`, markdown & docs lint. | `bash scripts/setup-python-owned.sh --provision --build && (cd src/ts && npm ci --offline && npm run build:native:debug) && ./scripts/agent-verify.sh` *(rerun strict unconfined only if `AC-036` `strace` hits sandbox `PTRACE_TRACEME`, per `AGENTS.md` §3)* | Exit `0`, `0` failed tests, `0` clippy/ruff/pyright/tsc errors. |
| **`T59-2` Long-Run & 2-Core Stress (`check.sh` + `taskset`)** | Long-run `AC-021` (60 s window) & `AC-059b` (~1,000-iter cursor race), `mkdocs build --strict`, plus 2-core constrained concurrency across all 8 lock/RO/WAL/MCP targets (`slice41`, `slice40`, `slice20`, `slice50`, `slice55`, `slice58_remediation`, `probe_3b`). | `AGENT_LONG=1 ./scripts/check.sh && bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` | Exit `0`, `2` iterations × `8` targets on `cpus=0,1`, `mkdocs --strict` clean. |
| **`T59-3` Post-Slice-58 Full Slice 57 Real-Binary E2E, MCP & Chaos/Soak Re-Run** | Cross-feature end-to-end verification using freshly rebuilt release `fathomdb` CLI (`default-embedder default-reranker`), release `fathomdb-mcp` (`default-embedder`), owned Python wheel, and TS N-API: Tiers 1/2/5 consumer workloads (`MTP-W1..W5`, `MTP-R1..R7`, `MTP-E1..E4`, `MTP-T1..T3`, `MTP-O1..O3`, `MTP-F1..F4`), standalone RO/RW + hosted MCP stdio, polyglot live stack, Stage 1 Litestream + GDPR runbook, `SIGKILL`/2-core/`0555` chaos, and bounded soak. | Build release `fathomdb` + `fathomdb-mcp`; run `FATHOMDB_S57_FULL=1 FATHOMDB_S57_CLI_BIN=... FATHOMDB_S57_MCP_BIN=... .venv/bin/python -m pytest -o pythonpath= src/python/tests/test_slice57_consumer_e2e.py src/python/tests/test_slice57_polyglot_chaos_soak.py`, `FATHOMDB_S57_MCP_BIN=... cargo test --locked --offline -p fathomdb-mcp --test slice57_real_world_e2e`, `cargo test --locked --offline -p fathomdb-cli --test slice57_migrate_recover_e2e`, and `cd src/ts && node --test dist/tests/slice57-e2e-polyglot.test.js dist/tests/slice58-remediation.test.js`. | `0` failed assertions, `0` non-monotonic RO reads, `0` cross-scope leaks, `0` GDPR canary bytes, `0` unbounded DPI findings, bounded RSS/FD/`-wal`. |
| **`T59-4` Full Experiments & `fathomdb-inspector` Regression Suite** | Every historical + Slice 58 offline experiment test (`tests/experiments/` + `experiments/tests/`) AND `fathomdb-inspector` Rust tests + local CI (`src/inspector/tools/local-ci.sh`, verifying zero Schema `41` / `0.8.38` regressions on Inspector). | `PYTHONPATH=. .venv/bin/python -m pytest -v tests/experiments/ experiments/tests/` and `cargo test --locked --offline -p fathomdb-inspector` (+ `bash src/inspector/tools/local-ci.sh` if headless browser deps available on host; record exact environment). | Exit `0` across all runnable tests (`$0.00` API spend); any environment-gated Inspector browser check reported honestly. |
| **`T59-5` Surface Parity, Seam & Governance Audit** | SDK surface parity, governed surface pin, SDK compile smoke, TS cache coverage split, test target coverage, nextest selector coverage, `dm-flakey` `--self-test`, doc truth, release-state views. | `python3 scripts/check-sdk-surface-parity.py && bash scripts/check-governed-surface-pin.sh && bash scripts/check-release-smoke-sdk-compile.sh && bash scripts/tests/test_ts_cache_coverage_split.sh && python3 scripts/check-test-target-coverage.py && bash scripts/tests/test_nextest_config_selectors.sh && python3 scripts/tests/test_slice140_test_seam_boundary.py && bash scripts/run-dmflakey-campaign.sh --self-test && bash scripts/agent-lint-docs.sh && python3 scripts/check-public-doc-truth.py && bash scripts/agent-lint-md.sh && bash scripts/check-release-state-views.sh` | All exit `0`. |

## 3. File Ownership & Blast Radius

- **Testing-only baseline (zero source edits if green):** Only `dev/plans/0.8.38/slice-59/{plan,carbon-review,status}.md` are created/updated.
- **If any defect surfaces:** Edits are strictly scoped to the verified root cause + deterministic TDD RED -> GREEN regression test(s), preserving Schema `41`, `governed-surface-pin.json`, and `seq-445`/`seq-451` guardrails.
- **Note on `fathomdb-inspector` `0.8.38` parity:** **Slice `58-b` (`58.5`, [`slice-58b/plan.md`](../slice-58b/plan.md), `seq-453`)** lands before Slice `59` to bring `fathomdb-inspector` to full `0.8.38` parity (`Engine::open_readonly` live-writer/WAL/`0555` coexistence, WAL health telemetry, live backup & export contention). Slice `59` (`T59-1` & `T59-4`) re-verifies the full `fathomdb-inspector` suite alongside the rest of the workspace.

## 4. Exit & Independent Re-Review Gate

Slice `59` is complete only when:

1. Independent Gemini Carbon (Medium) plan review of `dev/plans/0.8.38/slice-59/plan.md` returns `APPROVE`.
2. Workstreams `T59-1` through `T59-5` execute with real observed exit codes recorded verbatim in `dev/plans/0.8.38/slice-59/status.md` (with zero skipped/weakened tests and zero lingering child processes).
3. Any defect uncovered during `T59-1`–`T59-5` is fixed via TDD RED -> GREEN, re-verified across all affected workstreams, and approved by independent Gemini Carbon (Medium) adversarial review (`APPROVE`).
4. Slice `59` merges `--no-ff` onto `dev/0.8.38`, `release-state-0.8.38.json` and `STATUS-0.8.38.md` advance cleanly to **Slice `60`**, and `/mnt/data/worktrees/fathomdb-0.8.38-s59` is pruned (keeping `publication_authorized: false` and `pages_publication_authorized: false`).
