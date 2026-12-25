---
title: "FathomDB 0.8.39 — Slice 75 Status (ALMOST-ESCAPE-HUNT)"
status: LANDED
slice: 75
release: 0.8.39
branch: dev/0.8.39
landed_sha: c8a3ebffc
date: 2026-12-24
---

# Slice 75 Status — `ALMOST-ESCAPE-HUNT`

## Summary

Slice `75` (`$almost-escape-hunt`) landed onto `dev/0.8.39` (`22111e482` + `FIX-1` `c8a3ebffc`, merged at `8d1e52fbb`) after passing **double independent `pro` `TIER_DEEP` adversarial code review** (`Reviewer B` **`APPROVE`** on Round 1; `Reviewer A` **`APPROVE`** after targeted `FIX-1` re-review per Owner-Authorized Lever #1, `0 P1`, `0 P2`). `SCHEMA_VERSION = 41` unchanged; `$0.00` paid API spend; `0.8.38` publication hold intact.

Full evidence and probe table: [results.md](results.md).

## Outcome Separation (`PASS` / `FAIL / DEFECT FOUND` / `UNAVAILABLE / NOT RUN`)

### `FAIL / DEFECT FOUND` -> Remediated via TDD RED -> GREEN

1. **`DEF-S75-01` (Real Engine Telemetry Omission):** `frozen_read_state_drifted_count` and `errors_by_code` stayed `0` on `FrozenReadErrorReason::StateDrifted` across `9` engine surfaces (`read_canonical_page`/`read_operational_state`/`read_operational_state_page`, `graph_expand`, `graph_neighbors`, `search_with_evidence` preflight, `validate_frozen_read_context_for_binding_surface`, `resolve_evidence`, `resolve_evidence_many_slice`, `resolve_graph_evidence`, `trace_dependency`). Fixed across `read_api.rs`, `graph_api.rs`, `search_api.rs`, and `dependency_trace.rs` with zero double-counting and exact `+1` assertions across all 9 drifted surfaces in `slice75_almost_escape_hunt.rs`.
2. **`DEF-S75-02` (Parallel CUDA Unit-Test Race):** `fathomdb-embedder::candle_bge::tests::cpu_pool_drops_threads_cleanly_on_embedder_drop` flaked under parallel `cargo test --features embed-cuda --lib` due to process-wide `/proc/self/status` `Threads:` polling. Fixed to inspect `/proc/self/task/*/comm` `"fathomdb-cpu-"` worker threads (`172/172 PASS` on live RTX 3090 GPU0).
3. **`CAR-1`..`CAR-5` Carryover Closures:**
   - `CAR-1`: Tightened `scripts/check-release-contract-truth.py` to parse YAML step blocks cleanly (`test_release_contract_truth.sh` `PASS`).
   - `CAR-2`: Added explicit `chmod 0644` in `scripts/release/package-cli-binary.sh` and 5 negative archive fixtures (`test_package_cli_binary.sh` `PASS`).
   - `CAR-3`: Fixed `open.rs` plus 5 `default-embedder` clippy warnings (`-D warnings` clean across feature matrices including non-Linux cfg gating).
   - `CAR-4`: Hardened Python `F3` double-fault, list-copy, and Hypothesis oracle coverage (`test_slice40_catalog_and_f3.py` `PASS`).
   - `CAR-5`: Verified `pyright` `0 errors` and `ruff` clean at `HEAD`.

### `PASS` (Executed & Verified)

- **Adversarial & Feature-Gate Probes (`P75-0`..`P75-6`, `P75-9`):** Real-DB `slice75_almost_escape_hunt` (`8 passed; 0 failed`), `slice75_feature_gates` (`3/3` iterations under `taskset -c 0,1`), `embed_dispatch::core` barrier-gated `max_consecutive_fg = 2` preemption proof, `lifecycle_observability` (`28 passed`), CLI/MCP/Python/TS negative & parity checks, and `check-module-boundaries.sh` (`199 modules, 35 governed`).
- **5 `libFuzzer` Targets (`P75-7`):** `1,143,859` cumulative runs across `fuzz_mcp_jsonrpc` (`744,574`, incl. new mode `4` streaming `DeserializeSeed`), `fuzz_query_filter` (`166,692`), `fuzz_auth_tokens` (`112,005`), `fuzz_wire_codecs` (`66,598`), and `fuzz_property_predicates` (`53,990`) — **`0` crashes, `0` OOMs, `0` timeouts**.
- **2-Core Constrained Concurrency (`P75-8`):** `check-low-core-concurrency.sh --iterations 3 --require-taskset` (11 defaults + `slice75_almost_escape_hunt`) + `slice75_feature_gates` (`3/3`) — all `PASS`.
- **Live RTX 3090 GPU0 (`CUDA 12.6`, `nvcc 12.6.68`):** `slice31_cuda_pool_x86`, `fathomdb-embedder --features embed-cuda --lib` (`172/172`), and `slice40_catalog_and_f3_predicates` (`embed-cuda`) — all `PASS`.

### `UNAVAILABLE / NOT RUN` (Carried Explicitly to Slice `80` Qualification / Out-of-Sandbox Preflight)

- Windows 11 VM (`gh-runner-wonl-win11`, `virsh`) — unreachable inside sandbox; probe outside sandbox in Slice `80`.
- Jetson Orin (`10.83.10.13`, `ssh`) — unreachable inside sandbox; probe outside sandbox in Slice `80`.
- `manylinux_2_28` glibc-2.28 CLI binary build — Docker/container unavailable inside sandbox; exercised in hosted `ci.yml` / release workflow.
- Inspector `parity-0839.mjs` `cached-cpu` subtest — requires `$INSPECTOR_FIXTURE_DIR` fixture (`default` mode passed in Slice `68`).
