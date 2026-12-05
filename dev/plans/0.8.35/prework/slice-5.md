---
title: FathomDB 0.8.35 Prework Slice 5 — Testing & Verification Adequacy
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 5 — Testing & Verification Adequacy (`0.8.35`)

## 1. Executive Summary

- **`dev/test-plan.md`** is anchored to `0.6.0` (`AC-001`..`AC-063c`, `AC-G*`) plus a `0.8.34` operational matrix. It has no `0.8.35` (`R35-01..R35-08`) traceability, no `experiments/` runner/driver coverage, and no `fuzz/` target mapping.
- **Benchmark runner & driver tests (`R35-01`, `R35-02`)** exist for `v1` schemas and 5 read-only SDK operations (`test_sdk_benchmark.py`, `test_competitive_runner.py`, `test_sdk_python_driver.py`, `test_sdk_typescript_driver.py`, `experiments/sdk_drivers/rust/tests/protocol.rs`, `test_mcp_agent_loop.py`), **but**:
  1. `scripts/agent-test.sh:537-546` only runs 10 legacy `tests/experiments/test_*.py` files—omitting `test_sdk_benchmark.py`, `test_competitive_runner.py`, `test_sdk_python_driver.py`, `test_sdk_typescript_driver.py`, and `test_mcp_agent_loop.py`.
  2. `experiments/sdk_drivers/rust` is excluded from root `Cargo.toml` workspace `members`, so `cargo test --workspace` never executes `experiments/sdk_drivers/rust/tests/protocol.rs`.
  3. None of the tests cover `sdk.experiment.v2`, `competitive.experiment.v3`, cross-platform RSS (macOS/Windows), write/actuate/filtered/`graph.expand`/`resolve_evidence_many`/erasure/scope ops, or a read+write MCP benchmark driver.
- **`R35-08` (6 approved pre-1.0 verification items)** has **zero direct runtime coverage** across all 6 items today; only partial/adjacent mocks or `v1` analogs exist.

## 2. Requirement-to-Test Traceability Matrix (`R35-01..R35-08`)

| Req | Scope | Existing Coverage | Identified Gaps | Planned Target |
| --- | --- | --- | --- | --- |
| **R35-01** | `sdk.experiment.v2` / `competitive.experiment.v3` repeatability, SHA-256 attestations, cross-OS CI smoke | `tests/experiments/test_sdk_benchmark.py` (28 tests, `v1`), `tests/experiments/test_competitive_runner.py` (11 tests, `v1`), `test_competitive_product.py`, `test_scorecard.py` | Not wired into `scripts/agent-test.sh` or `.github/workflows/ci.yml`; no `v2`/`v3` schema, macOS/Windows RSS, or 2-root identical-treatment-hash smoke | Slice 10 (`scripts/agent-test.sh` + CI smoke) |
| **R35-02** | 4 drivers (Rust, Py, TS, read+write MCP) + full op/metric families | `test_sdk_python_driver.py` (13), `test_sdk_typescript_driver.py` (12), `experiments/sdk_drivers/rust/tests/protocol.rs` (5), `test_mcp_agent_loop.py` (35, QA-only) | Only 5 read-only ops covered; Rust driver excluded from workspace; `test_sdk_*_driver.py` not in `agent-test.sh`; no read+write MCP driver or new citation/abstention/RSS/cost metric tests | Slice 10 |
| **R35-03** | Track 1 (Design-Controls, NFCorpus/BEIR, 10k/50k/100k vs SQLite+FTS5/`sqlite-vec`, LanceDB) | `test_comp01_nfcorpus.py`, `test_comp_fts.py`, `test_scale_02.py`, `test_answer_01.py` | No `LanceDB` adapter/tests; no Design-Controls suite harness or SQLite+FTS5 revision/offset parity test | Slice 20 & 30 |
| **R35-04** | Track 2 (LoCoMo & LongMemEval vs Mem0, Graphiti/Zep, naive RAG) | `test_fathomdb_locomo.py`, `test_mem0_oss.py`, `test_mem0_comparison.py`, `test_locomo_*.py` | No `Graphiti/Zep` or `LongMemEval` adapters/tests; no `$0` dry-run + checkpoint/resume test for Gemini Hydrogen protocol | Slice 20 & 40 |
| **R35-05** | Track 3 (1–3 hop property/`as_of` graph + MuSiQue vs Kùzu, SurrealDB, HippoRAG-2) | `test_graph_retrieval_01.py`, `test_graph_expand_01.py`, `test_graph_evidence_01.py`, `test_temporal_01.py` | No `HippoRAG-2` or `Kùzu` adapters/tests; SurrealDB `comp_drivers/surrealdb` lacks `as_of`/property-predicated parity tests | Slice 20 & 40 |
| **R35-06** | Track 4 (Cross-SDK/MCP & CPU/CUDA/Orin matrix + TC5 fidelity) | `test_tc5_*.py`, `test_slice40_cuda_projection_throughput.py` | No unified cross-SDK+MCP+hardware matrix runner test on pinned `0.8.35` artifacts | Slice 10 & 30 |
| **R35-07** | `docs/benchmarks/` publication & artifact hygiene | `scripts/agent-lint-md.sh`, `scripts/agent-lint-docs.sh`, `scripts/check-dev-hygiene.sh`, `mkdocs build --strict` | No automated receipt-to-table/claim provenance checker for `docs/benchmarks/` | Slice 50 |
| **R35-08 (1)** | `CandleBgeEmbedder` + CUDA/Tegra concurrent `backup()`/`compact()` | `slice40_day2_ops.rs::slice50_probe_6a_*` (uses mock `DeterministicOfflineEmbedder`), `pr9_concurrent_embed.rs` (embed only, no backup/compact) | Zero concurrent `Engine::backup()` / `Engine::compact()` tests with real `CandleBgeEmbedder` on CUDA (RTX 3090) or Tegra (Orin) | Slice 45 |
| **R35-08 (2)** | Loopback/`tmpfs` `ENOSPC` fault injection (`migrate`/`backup`/`export`/`import`) | None (`run-dmflakey-campaign.sh` tests power-loss, not `ENOSPC`) | Complete gap across all 4 day-2 operations | Slice 45 |
| **R35-08 (3)** | `SIGKILL` mid-`fathomdb import` recovery | `durability_soak.rs` (`SIGKILL` on `Engine::open`/write), `export_import_cli.rs` (normal `import` + overwrite `exit 66`) | No mid-stream `SIGKILL` test on `fathomdb import` verifying no partial DB promotion & clean retry | Slice 45 |
| **R35-08 (4)** | Non-`hard_link` (`FAT32`/FUSE) fallback for `promote_file_no_clobber` | None (`day2_ops.rs:466` has zero unit or integration tests) | Complete gap; fallback (`O_CREAT\|O_EXCL` copy + `sync_all`) is untested at runtime | Slice 45 |
| **R35-08 (5)** | `cargo-fuzz` for `logical-export/v2` NDJSON/tar & `DataPlaneIntegrityCursorV1` | `fuzz_export_and_open_recovery.rs` (`v1` + Schema 39 only); `proptest` in `data_plane_integrity_cursor.rs`; `fuzz/` excluded from workspace/CI | No `cargo-fuzz` target for `logical-export/v2` (manifest/NDJSON/tar) or `DataPlaneIntegrityCursorV1`; no bounded CI fuzz smoke | Slice 45 |
| **R35-08 (6)** | Long-running stateful client-app lifecycle soak | `durability_soak.rs` (100-trial crash loop, not a soak); `slice130_soak.py` (Orin/Node memory telemetry) | No multi-session end-to-end soak (`migrate -> embed -> backup -> compact -> MCP -> export/import -> Inspector`) | Slice 45 |

## 3. Proposals for Slice 9 Triage

- **S5-P1 (Slice 10):** Wire `test_sdk_benchmark.py`, `test_competitive_runner.py`, `test_sdk_python_driver.py`, `test_sdk_typescript_driver.py`, and `test_mcp_agent_loop.py` into `scripts/agent-test.sh` (plus `cargo test --manifest-path experiments/sdk_drivers/rust/Cargo.toml`), upgrading them to `sdk.experiment.v2` / `competitive.experiment.v3` and the full `R35-02` operation matrix with cross-OS CI smoke.
- **S5-P2 (Slice 20):** Require unit/`$0` dry-run & checkpoint/resume tests for all new competitive adapters (`LanceDB`, `Graphiti/Zep`, `HippoRAG-2`, `Kùzu`, `SurrealDB` `as_of`, `LongMemEval`, `Design-Controls`) before priced runs.
- **S5-P3 (Slice 45):** Add opt-in (`default-embedder` + CUDA/Tegra) integration test exercising `Engine::backup()` and `Engine::compact()` concurrently with active `CandleBgeEmbedder` drain on RTX 3090 / Jetson Orin.
- **S5-P4 (Slice 45):** Add Linux `tmpfs`/loopback `ENOSPC` fault-injection tests (`migrate`/`backup`/`export`/`import`) and `vfat`/FUSE `hard_link`-fallback runtime test for `promote_file_no_clobber`.
- **S5-P5 (Slice 45):** Add subprocess `SIGKILL` mid-`fathomdb import` recovery test verifying no partial target `.sqlite` promotion and clean retry.
- **S5-P6 (Slice 45):** Add `fuzz_targets/fuzz_logical_export_v2.rs` and `fuzz_targets/fuzz_integrity_cursor_v1.rs` under `fuzz/` and run bounded corpus/regression smoke.
- **S5-P7 (Slice 45):** Build opt-in multi-restart end-to-end stateful client-app lifecycle soak driver (`migrate -> embed -> backup -> compact -> MCP -> export/import -> Inspector`).
- **S5-P8 (Slice 50):** Update `dev/test-plan.md` with `0.8.35` traceability (`R35-01..R35-08`) and enforce receipt-to-claim verification before publishing `docs/benchmarks/`.
