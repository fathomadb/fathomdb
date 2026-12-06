---
title: FathomDB 0.8.35 Slice 20 Plan — Competitive Adapters, Runner v3 Fixes & $0 Dry-Run Validation
status: DRAFT
target_release: 0.8.35
slice: 20
date: 2026-12-05
---

# Slice 20 Plan — Competitive Adapters, Runner v3 Fixes & `$0` Dry-Run Validation (`0.8.35`)

## 1. Goals & Non-Goals

### Goals

1. **Fix `competitive.experiment.v3` Runner & Receipt Gaps (`R35-01`):**
   - Forward `budget` (`dry_run`, `cap_usd`, `reader_judge_model`) and `--checkpoint-root` (outside `config_sha256` and `output_root`) to adapters in `competitive_runner.py` `_worker()`.
   - Reconcile `v3` output schema to `competitive.result.v2` (updating `competitive_runner.load_plan()`, `experiment-v3.example.json`, and `test_competitive_runner_v3.py`) and route `EXPERIMENT_V3_SCHEMA` through `competitive_product.py` with `dry_run_budget_violation`, `validate_llm_budget`, and `validate_safe_receipt_path` enforced, emitting path-free receipts (`BT-R05`, no `legacy_path_bearing` / `context_only` downgrade).
   - Add `ci95_low_ms`/`ci95_high_ms` to `competitive_run._METRICS["latency_capacity"]` and `p50_ms`/`p95_ms`/`answer_ms`/`judge_ms` to `_METRICS["answer"]` (excluding all 4 latency keys from `_PROPORTIONS`).
2. **Conflict-Free Competitor Environments (`S1-P2`):**
   - Split `experiments/pyproject.toml` into conflict-free per-track extras (`[llm]`, `[track1]`, `[track2-mem0]`, `[track2-graphiti]` with `graphiti-core[falkordblite,google-genai]`, `[track3-kuzu]` with `kuzu>=0.11.3,<1`, `[track3-hipporag]` isolated in `/mnt/data/fathomdb-hipporag-venv` due to `tenacity==8.5.0`/`pydantic==2.10.4` conflict with `graphiti-core`), and update `.github/workflows/security-audit.yml` + `scripts/sbom-survey/tiers.toml` if a lockfile is added.
3. **Track 1–3 Competitive & FathomDB Adapters (`R35-03`, `R35-04`, `R35-05`):**
   - **Track 1:** `fathomdb_track1.py`, `sqlite_fts5.py`, `sqlite_vec_stack.py`, `lancedb_track1.py`.
   - **Track 2:** `fathomdb_track2.py`, `mem0_track2.py`, `graphiti_track2.py`, `naive_rag_track2.py` (shared `gemini-hydrogen` `ReaderJudgeClient`, external `CheckpointStore`, `$0` dry-run stub mode).
   - **Track 3:** `fathomdb_track3.py`, `kuzu_track3.py`, `surrealdb_track3.py` (extending `experiments/comp_drivers/surrealdb/` with typed `vars`, batch ingest, `graph-traverse`, world-time `valid_from`/`valid_until` + `surrealkv` `VERSION` `as_of` semantics, and workspace-root `target/` binary lookup), `hipporag2_track3.py` (bridging to `/mnt/data/fathomdb-hipporag-venv/bin/python` without leaking paths into safe `settings`).
4. **Scoped SDK/MCP Parity & Scoreboard Renderer (`R35-02`):**
   - Fix `mcp_driver.py` (`engine.resolve_graph_evidence` -> `"fetch"`, forward `mode`/`freeze`/`frozen_context`/`evidence_refs`/`graph_evidence_refs` respecting `tools.rs` mutual-exclusion rules) and enforce `len(ids) <= limit` only on non-expanded search ops in `sdk_benchmark.py:_aggregate()`.
   - Update `competitive_run.render_scoreboards()` for `COMPETITIVE-SCOREBOARDS.md` (keeping `scorecard.py` / `SCOREBOARD.md` legacy `capability_scorecard`-only per `test_scorecard.py`).
   - Replace Linux-only RSS in `fathomdb_fts.py` with `adapters/_common.py:peak_rss_mib()`.
5. **`$0` Dry-Run & Checkpoint/Resume Qualification:**
   - Validate every Track 1–3 adapter end-to-end through `competitive_runner.run_experiment()` on synthetic mini-fixtures with `dry_run: true` (`$0` spent) and interrupted-resume verification.

### Non-Goals (Explicitly Scoped Out of Slice 20)

- **Mutating & opaque-token SDK benchmark protocol (`sdk.fixture.v2` / `sdk.driver.v2` / `BT-R13`):** Defer the 15-op mutating/provenance/frozen-token overhaul (`open`, `write*`, `actuate`, `erase_source`, `purge`, `freeze_read_context`, `resolve_evidence*`) to a dedicated **Slice 25 (`SDK-DRIVER-V2-PARITY`)** added to `release-state-0.8.35.json` and `0.8.35/plan.md` before Slice 30 Track 4.
- No priced LLM runs (`cost_usd > 0`) or full-scale 10k–100k executions (Slices 30/40).
- No `docs/benchmarks/` authoring (Slice 50) or `Tier C` CI.

## 2. Draft Requirements & Acceptance Criteria

- **S20-AC1 (Path-Free `v3` Receipts & `$0` Dry-Run):** Every Track 1–3 adapter passes `competitive_runner.preflight()` and `competitive_runner.run_experiment()` on synthetic fixtures with `dry_run: true` (`cost_usd == 0.0`) and emits path-free `competitive.result.v2` receipts (`comparability_label != "context_only"`).
- **S20-AC2 (Resumable Checkpoints):** Track 2 and Track 3 adapters persist per-item checkpoints under `--checkpoint-root` (outside `output_root` and `config_sha256`) so a fresh `run_experiment()` after interruption resumes without re-executing completed items or double-counting `cost_usd` / tokens.
- **S20-AC3 (`mcp_driver.py` & Search Bounds Fix):** `mcp_driver.py` routes `engine.resolve_graph_evidence` to `fetch` and forwards `mode`/`freeze`/`evidence_refs` per `tools.rs` mutual-exclusion rules; `sdk_benchmark.py:_aggregate()` enforces `len(ids) <= limit` on pure search ops without false-failing `search_expand*`.
- **S20-AC4 (Isolated Competitor Envs, Scoreboards & Hygiene):** Track 1–3 extras resolve without `hipporag` vs `graphiti-core` conflicts; `fathomdb_track{1,2,3}.py` use `prepare_test_database`; `surrealdb` tests compile/pass at workspace `target/`; `COMPETITIVE-SCOREBOARDS.md` renders `v3` receipts; `agent-lint.sh` and `agent-test.sh` pass cleanly in both `verify-fast` CI and provisioned envs.

## 3. Architecture & Design

See [slice-20/design.md](design.md).

## 4. Workstreams

1. **WS-1 (`competitive_runner.py` / `competitive_product.py` v3, `experiments/pyproject.toml`, & `_common.py`):** Fix `budget`/`--checkpoint-root` forwarding, path-free `v2`/`v3` receipt routing (`competitive.result.v2`), `competitive_run._METRICS` & `_PROPORTIONS`, split `experiments/pyproject.toml` extras + `security-audit.yml` + `tiers.toml`, and create `experiments/adapters/_common.py`.
2. **WS-2 (Track 1 Adapters):** `fathomdb_track1.py` (via `prepare_test_database`), `sqlite_fts5.py`, `sqlite_vec_stack.py`, `lancedb_track1.py`.
3. **WS-3 (Track 2 Adapters):** `fathomdb_track2.py` (via `prepare_test_database`), `mem0_track2.py`, `graphiti_track2.py`, `naive_rag_track2.py`.
4. **WS-4 (Track 3 Adapters & SurrealDB Driver):** Extend `experiments/comp_drivers/surrealdb/` (typed `vars`, batch ingest, `graph-traverse`, world-time `valid_from`/`valid_until` + `surrealkv` `VERSION` tests) + `fathomdb_track3.py`, `kuzu_track3.py`, `surrealdb_track3.py`, `hipporag2_track3.py`.
5. **WS-5 (MCP Driver Fix, Scoreboard Renderer, & `agent-test.sh`):** Fix `mcp_driver.py` & `sdk_benchmark.py:_aggregate()`, update `competitive_run.render_scoreboards()`, update `fathomdb_fts.py` RSS, and wire new Slice 20 pytest + `comp_drivers/surrealdb` Cargo tests into `scripts/agent-test.sh`.

## 5. TDD & Verification Plan

- **RED → GREEN (`verify-fast` safe + provisioned full matrix):**
  - **Always-run (`verify-fast` CI & base `.venv`):** `tests/experiments/test_slice20_adapters.py` tests `adapters/_common.py` (`peak_rss_mib`, `CheckpointStore` resume, `ReaderJudgeClient` `$0` dry-run & `$50` cap, scorers), `sqlite_fts5.py` (stdlib `sqlite3` `$0` dry-run via `competitive_runner.run_experiment()`), `v3` path-free `competitive.result.v2` receipts + `dry_run_budget_violation`, and `mcp_driver.py` `tools.rs` arg/routing rules.
  - **Gated integration (`pytest.importorskip` / binary check):** Competitor-package (`lancedb`, `sqlite_vec`, `mem0ai`, `graphiti_core`, `kuzu`, `hipporag`) and real-FathomDB/SurrealDB (`prepare_test_database` / `comp-surrealdb-driver`) `$0` dry-run tests skip cleanly in minimal `verify-fast` CI and execute in full on provisioned environments.
- **Verification commands:**
  - `.venv/bin/ruff check --no-cache experiments tests/experiments`
  - `bash scripts/agent-lint.sh` & `bash scripts/agent-typecheck.sh`
  - `.venv/bin/python -m pytest -q tests/experiments/`
  - `cargo test --locked --manifest-path experiments/comp_drivers/surrealdb/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"`
