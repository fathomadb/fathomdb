---
title: FathomDB 0.8.35 Prework Slice 4 — Architecture Review & Code Alignment
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 4 — Architecture Review & Code Alignment (`0.8.35`)

Read-only audit of `/mnt/data/worktrees/fathomdb-0.8.35` against `R35-01`, `R35-02`, `R35-03`–`R35-06`, and `R35-08`.

## 1. SDK Benchmark Runner & Drivers (`experiments/sdk_benchmark.py`, `sdk_drivers/`, `sdk_registry.py`)

| Component | Current State on `dev/0.8.35` | Gap vs. `0.8.35` (`R35-01` / `R35-02`) |
| --- | --- | --- |
| **Schemas** | `sdk.experiment.v1`, `sdk.result.v1`, `sdk.driver.v1`, `sdk.arm.v1`, `sdk.fixture.v1` | Needs `sdk.experiment.v2` with dataset/package SHA-256 attestations, warmup vs. timed reps, hardware/device profile, and paired-cell comparability rules. |
| **Device Gate** | `_load_arm()` (`sdk_benchmark.py:586`) hard-rejects `arm["device"] != "cpu"`. | Blocks Track 4 `cuda` (RTX 3090) and `orin` (Jetson Orin) arms. |
| **Drivers** | 3 drivers: `python_driver.py`, `typescript_driver.mjs`, `rust/src/lib.rs` (plus `build_against.py`). | Missing 4th driver for read+write `fathomdb-mcp` (and `mcp` binding check in `sdk_registry.py` / `sdk_benchmark.py`). |
| **Measured Operations** | `sdk_registry.py` `_MEASURE` only includes 5 ops: `engine.search_text_only`, `engine.search_projected_text`, `engine.search`, `read.get`, `graph.neighbors`. `typescript_driver.mjs:178` hardcodes `engine.search` rerank/explain args off. | `graph.expand`, `graph.search_expand`, `engine.search_frozen`, `engine.search_expand_frozen`, `engine.search_with_evidence`, `engine.resolve_evidence*`, `rerank`, `engine.embed` are in `_EXCLUDED`. `open`, `write`/`actuate` (strict vs. bulk), `erase_source`/`purge`, and scoped multi-caller queries are in `_SETUP` (untimed). |
| **Cross-Platform RSS** | All 3 drivers only read `/proc/self/status` (`VmHWM:`). | Linux-only; macOS and Windows return `None` / omit `resources.driver_peak_rss_bytes`. Needs macOS and Windows peak RSS attribution. |
| **Metrics & CIs** | `_aggregate()` computes `p50_ms`, `p95_ms`, `p99_ms`, `queries_per_s`, `recall_at_10`, `mrr`, `ndcg_at_10`, `negative_abstention`. | No paired bootstrap 95% CIs; missing `complete_evidence_recall`, `exact_citation_accuracy`, `abstention_*`, `historical_path_exact_match`, `scope_isolation_violations`, `ingest_to_ready_ms`, `tokens_per_verified_answer`, `tool_calls_per_verified_answer`, and Markdown table/chart generation. |

## 2. Competitive Runner, Adapters & Drivers (`experiments/competitive_runner.py`, `adapters/`, `comp_drivers/`)

| Component | Current State on `dev/0.8.35` | Gap vs. `0.8.35` (`R35-01` / `R35-03`–`R35-05`) |
| --- | --- | --- |
| **Runner & Schemas** | `competitive_runner.py` supports `competitive.experiment.v1` and `v2` (`competitive_product.py`), `competitive.adapter.v1`. `load_plan()` requires `inputs` = `{corpus, queries, gold?}` and `.py` adapter files. | Needs `competitive.experiment.v3`: multi-file/track-specific inputs, package/wheel SHA-256 attestations, `$0` dry-run validation, LLM cost accounting (`<= $50` cap, Gemini Hydrogen pinning), checkpointed resume, paired bootstrap 95% CIs, and expanded `_METRICS` in `competitive_run.py`. |
| **`experiments/adapters/`** | Only `fathomdb_fts.py` exists — hardcoded to CPU FTS latency, using `resource.getrusage(RUSAGE_SELF).ru_maxrss / 1024` (Linux KiB assumption). | Needs Track 1–3 adapters for FathomDB and competitors with cross-platform RSS. |
| **`experiments/comp_drivers/`** | Only `surrealdb` (`comp-surrealdb-driver` Rust binary, SurrealDB 3.3 embedded RocksDB). | Needs drivers/adapters for **SQLite+FTS5**, **SQLite+FTS5+`sqlite-vec`**, **LanceDB**, **Mem0 (OSS)**, **Graphiti/Zep**, **Kùzu**, and **HippoRAG-2**. |

## 3. Pre-1.0 Verification Hardening (`fuzz/` and `src/rust/` for `R35-08`)

1. **`CandleBgeEmbedder` + CUDA/Tegra concurrent `Engine::backup()` / `Engine::compact()`:** No test runs `backup()`/`compact()` concurrently under active GPU `CandleBgeEmbedder` draining on RTX 3090 / Jetson Orin.
2. **Real loopback/`tmpfs` `ENOSPC` fault injection (`migrate`, `backup`, `export`, `import` — `PR-09`):** No `ENOSPC` fault-injection tests exist in `src/rust/crates/`.
3. **`SIGKILL` mid-`fathomdb import` recovery:** Existing `SIGKILL` harnesses do not target `fathomdb import` CLI mid-stream crash + non-promotion + clean retry.
4. **Non-`hard_link` (`FAT32`/FUSE) fallback for `promote_file_no_clobber`:** `day2_ops.rs:466` has an `Unsupported | PermissionDenied` fallback (`O_CREAT|O_EXCL` copy + `sync_all`) with zero runtime test coverage.
5. **`cargo-fuzz` targets for `logical-export/v2` and `DataPlaneIntegrityCursorV1` (`PR-13`):** `fuzz/` only fuzzes `logical-export/v1` and `verify_ustar_archive_bytes`. `DataPlaneIntegrityCursorV1` (`data_plane_integrity_cursor.rs:124`) is `pub(crate)` and needs a `test-hooks`-gated decode helper to fuzz from `fuzz/`.
6. **Long-running stateful client-app lifecycle soak harness:** No single end-to-end soak exercises `migrate -> embed -> backup -> compact -> MCP -> export/import -> Inspector`.

## 4. Proposals for Slice 9 Triage

- **S4-P1 (Slice 10):** Upgrade `experiments/sdk_benchmark.py` and `experiments/sdk_registry.py` to `sdk.experiment.v2`: lift the `device != "cpu"` hard-lock, promote `graph.expand`, `freeze_read_context`, `resolve_evidence*`, `open`, `write`/`actuate`, `erase_source`/`purge`, and scoped queries into `_MEASURE`, add the 4th read+write `fathomdb-mcp` driver, implement cross-platform peak RSS (Linux/macOS/Windows) across all 4 drivers, and add paired bootstrap 95% CIs + expanded metric families.
- **S4-P2 (Slice 10):** Upgrade `experiments/competitive_runner.py` and `experiments/competitive_run.py` to `competitive.experiment.v3`: support multi-dataset track inputs, package/wheel SHA-256 attestations, `$0` dry-run validation, per-run LLM cost accounting (`<= $50` cap, Gemini Hydrogen), checkpoint/resume, paired bootstrap 95% CIs, and `docs/benchmarks/` table/chart generation.
- **S4-P3 (Slice 20):** Implement `competitive.adapter.v1` / `v3` adapters & drivers for all shortlisted competitors (`SQLite+FTS5`, `SQLite+FTS5+sqlite-vec`, `LanceDB`, `Mem0`, `Graphiti/Zep`, `Kùzu`, `SurrealDB`, `HippoRAG-2`) and FathomDB Track 1–3 adapters.
- **S4-P4 (Slice 45):** Implement the 4 OS/hardware verification harnesses under `src/rust/crates/` (`CandleBgeEmbedder` + CUDA/Tegra concurrent `backup()`/`compact()`, size-capped `tmpfs`/loopback `ENOSPC` for `migrate`/`backup`/`export`/`import`, `SIGKILL` mid-`fathomdb import`, and `FAT32`/FUSE non-`hard_link` runtime fallback for `promote_file_no_clobber`).
- **S4-P5 (Slice 45):** Extend `fuzz/` (`PR-13`) with `logical-export/v2` NDJSON/tar parser fuzzing and a `DataPlaneIntegrityCursorV1` fuzz target (via `test-hooks`-gated decode helper in `fathomdb-engine`), plus the end-to-end stateful client-app lifecycle soak.
