---
title: FathomDB 0.8.35 Slice 20 Design — Competitive Adapter Architecture & Runner v3
status: DRAFT
target_release: 0.8.35
slice: 20
date: 2026-12-05
---

# Slice 20 Design — Competitive Adapter Architecture & Runner v3 (`0.8.35`)

## 1. Runner `v3` Fixes (`competitive_runner.py`, `competitive_product.py`, `competitive_run.py`)

1. **`budget` & `--checkpoint-root` Forwarding:**
   - `competitive_runner._worker()` passes an optional `context` dict (via `inspect.signature(module.run)` 4th kwarg or `FATHOMDB_ADAPTER_CONTEXT` JSON) containing `budget` (`dry_run`, `cap_usd`, `reader_judge_model`) and `checkpoint_root` (passed via `--checkpoint-root <dir>`, excluded from `config_sha256`, `execution-config.json`, and `output_root` uniqueness checks so interrupted runs resume in a fresh `output_root`).
2. **Path-Free `v3` Receipts (`BT-R05`):**
   - Standardize `competitive.experiment.v3` on `"output": {"schema_version": "competitive.result.v2"}` (updating `competitive_runner.load_plan()`, `experiment-v3.example.json`, and `test_competitive_runner_v3.py`).
   - Route `EXPERIMENT_V3_SCHEMA` through `competitive_product.run_experiment()`, extending `safe_projection()` and `_validate_safe_config()` to accept `budget` and Track 1–3 `inputs` (`revisions`, `evidence_spans`, `sessions`, `edges`), while porting `dry_run_budget_violation`, `validate_llm_budget`, and `validate_safe_receipt_path` so path-free `v2`/`v3` receipts emit without `legacy_path_bearing` / `context_only` downgrades.
3. **Expanded Metrics & `_PROPORTIONS` Exclusion (`competitive_run.py`):**
   - Add `ci95_low_ms`, `ci95_high_ms` to `_METRICS["latency_capacity"]`, and `p50_ms`, `p95_ms`, `answer_ms`, `judge_ms` to `_METRICS["answer"]`.
   - Exclude `p50_ms`, `p95_ms`, `answer_ms`, and `judge_ms` from `_PROPORTIONS` (alongside `cost_usd`, `tokens_per_verified_answer`, `tool_calls_per_verified_answer`) so latency values `> 1.0` ms do not fail `validate_result()`.

## 2. Conflict-Free Competitor Dependencies (`experiments/pyproject.toml`)

Split `[project.optional-dependencies]` into conflict-free per-track groups (never mixed into `src/python`):

- `llm`: `google-genai>=1.0,<2` (for `gemini-hydrogen` `ReaderJudgeClient`).
- `track1`: `lancedb>=0.20,<1`, `pyarrow>=18,<21`, `sqlite-vec>=0.1.6,<1`.
- `track2-mem0`: `mem0ai>=0.1.90,<1`.
- `track2-graphiti`: `graphiti-core[falkordblite,google-genai]>=0.11,<1` (`tenacity>=9.0.0`, `pydantic>=2.11.5`).
- `track3-kuzu`: `kuzu>=0.11.3,<1` (prebuilt Python 3.12 wheels; fallback to `ladybug` only with HITL approval if `kuzu` wheels fail).
- `track3-hipporag`: `hipporag>=2.0,<3` (installed in its own isolated venv `/mnt/data/fathomdb-hipporag-venv` due to `tenacity==8.5.0`/`pydantic==2.10.4` conflict with `graphiti-core`). `hipporag2_track3.py` bridges to `/mnt/data/fathomdb-hipporag-venv/bin/python` (or `FATHOMDB_HIPPORAG_PYTHON`) via subprocess without writing host paths into safe `settings`.

## 3. Shared Adapter Substrate (`experiments/adapters/_common.py`)

1. **`peak_rss_mib()`:** Cross-platform peak RSS (Linux `/proc/self/status`, macOS `getrusage` bytes, Windows `GetProcessMemoryInfo`), replacing Linux-only `ru_maxrss / 1024` in `fathomdb_fts.py`.
2. **`CheckpointStore(checkpoint_root)`:** Fsynced JSONL per-item progress store; skips completed `item_id`s on resume and preserves cumulative `cost_usd` / token / tool-call totals.
3. **`ReaderJudgeClient(budget)`:** Enforces `gemini-hydrogen` and `cap_usd <= 50.0`; returns deterministic `$0` synthetic responses when `dry_run=True`.
4. **FathomDB Setup (`experiments/AGENTS.md`):** `fathomdb_track{1,2,3}.py` create fresh DBs via `experiments.fathomdb_test_setup.prepare_test_database(...)`, persisting `doctor` evidence in `artifact_root` and keeping `fathomdb_bin` out of safe `settings`.

## 4. SurrealDB Driver (`experiments/comp_drivers/surrealdb/`)

- Extend `src/main.rs` with typed JSON `vars` (numbers, booleans, strings, datetimes), batch ingest, `graph-traverse` command, and cross-platform peak RSS.
- **Temporal `as_of` semantics:** Support world-time validity (`valid_from`/`valid_until` predicates on `RELATE` edges/nodes, portable across `rocksdb:` and `surrealkv:`) AND transaction-time `VERSION` (`surrealkv` with versioning enabled), documented distinctly in receipts.
- **Binary resolution:** `surrealdb_track3.py` resolves `${CARGO_TARGET_DIR:-$PWD/target}/release/comp-surrealdb-driver` (never `experiments/comp_drivers/surrealdb/target/`).

## 5. Scoped `mcp_driver.py` & `sdk_benchmark.py` Fixes

- Fix `mcp_driver.py`: map `engine.resolve_graph_evidence` to `"fetch"` (with `frozen_context` + `graph_evidence_refs`), keep `_mcp_tool_args(tool, query, arguments, *, operation_id=None)` 3-positional-arg compatible, and enforce `tools.rs` mutual-exclusion rules (`fetch_evidence` omits `refs`/`as_of` when `evidence_refs`/`graph_evidence_refs` are set; `expand` omits `as_of` with `frozen_context`; `search` omits `freeze` with `frozen_context`).
- Fix `sdk_benchmark.py:_aggregate()`: enforce `len(ids) <= limit` on pure search ops (`engine.search_text_only`, `engine.search_projected_text`, `engine.search`, `engine.search_frozen`, `engine.search_with_evidence`), excluding `graph.search_expand` / `engine.search_expand_frozen` whose `all_logical_ids` include up to 50 expanded neighbors.
- Defer `sdk.fixture.v2` / `sdk.driver.v2` / `BT-R13` mutating & opaque-token overhaul to **Slice 25 (`SDK-DRIVER-V2-PARITY`)**.
