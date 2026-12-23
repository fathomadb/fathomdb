---
title: "FathomDB 0.8.39 — Slice 30 Status (LOW-LATENCY-OBSERVABILITY-SDK-POLISH)"
status: LANDED
slice: 30
release: 0.8.39
branch: dev/0.8.39
landed_sha: dfa54ea1c
date: 2026-12-23
---

# Slice 30 Status — `LOW-LATENCY-OBSERVABILITY-SDK-POLISH` (`PR-14` / `ADR #110`)

## Summary

Slice `30` landed linearly onto `dev/0.8.39` (`6a004f819..dfa54ea1c`, `5` commits) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2` blocking).

### Landed Commits (`6a004f819..dfa54ea1c`)

1. `f89ac0964` — `Commit 1a`: 13 governed-surface contract & interface docs (`64 -> 65` governed ops adding `metrics_snapshot()`, `107 -> 109` allowlist members, regenerated `docs/generated/sdk-operation-map.md`, `dev/tools/module-boundary-policy.txt`).
2. `3b69b7747` — `Commit 1b`: `scripts/governed-surface-pin.json` pinned to `f89ac0964` (`git_blob_sha1=39383040e6b5ab9f7a9e20d27ee809c7dbf6968e`, `sha256=b9b1f17f116ba4f70e247345a6500182116d923269f74a1000a97ba4d0cec10d`) + pin & parity test updates.
3. `286c1655e` — `Commit 2`: Rust Engine, Embedder, Facade, SDK, CLI, Inspector, Smoke & Tests (`telemetry.rs` lock-free counters + 24-bucket `Log2Histogram` + `metrics_snapshot()`, opt-in `StageClock` 11-field `QueryTimings`, `GraphFrontierStats`, `is_retryable()`, zero-echo `WriteValidationError` with static `field`/`reason`, `tracing-spans` spans, cached `tegra_pool_bytes()`).
4. `bd2bb02ff` — `Commit 3`: Python (`fathomdb-py`, `fathomdb`, `py.typed`, context manager, `errors_by_code`, `metrics_snapshot()`, `is_retryable()`) and TypeScript (`fathomdb-napi`, `src/ts/`, `AsyncDisposable` / `Symbol.asyncDispose`, `errorsByCode`, `metricsSnapshot()`, `isRetryable()`).
5. `dfa54ea1c` — `FIX-1`: Remediated all `6 P1` and `12 P2` findings from Double Adversarial Review Round 1:
   - Accurate `owed_physical_erasures_count` across real schema tables (`dependency_closure`, `physical_erasure`, `_fathomdb_erasure_requests`, `operational_mutations`) with error propagation.
   - Eliminated double/triple-counting on `frozen_read_state_drifted_count` and `FrozenReadError`.
   - Gated all `7` `tracing::debug_span!` sites behind default-off Cargo feature `tracing-spans = []` (zero new deps; `Cargo.lock` untouched). Enabling `tracing-spans` by default remains gated on matched `AC-072`/`SCALE-02` benchmarks in a future release.
   - Converted all remaining `68` `fathomdb-napi` `pub async fn` entrypoints to `spawn_napi_future` with synchronous JS-thread `IN_SUBSCRIBER` re-entry rejection (`0` `pub async fn` remaining) and converted all `36` remaining `CODE_WRITE_VALIDATION` sites to static zero-echo `write_validation_napi_err`.
   - Fixed `projection_lag_rows` off-by-1, `EmbedDispatcher` lock-free `OnceLock` metrics sink, `ErasureStageSlot::DependencyClosure`, full 11-field `QueryTimings` accounting (`rerank_ms` subtracted from `fusion_ms`), Python sync re-entry guards, real non-vacuous Python `threading.Event` re-entry test, TS `timingsMs`/`graphFrontier` validation, `_sdk_evidence.py` `field`/`reason`, and `dev/interfaces/python.md` `HistogramSnapshot.buckets` distinction.

## Verification Receipts (`dfa54ea1c`)

- **Rust:** `cargo fmt --all --check`, 4 `cargo clippy` feature matrices (default, `--features tracing-spans`, `--features "operator test-hooks"`, `fathomdb-napi --features test-hooks`), `lifecycle_observability` (`28 passed`), `fathomdb-napi --lib` (`57 passed`), `fathomdb-py --lib` (`54 passed`), `pr_e2_rerank_nonfinite` (`5 passed`), `error_taxonomy` (`15 passed`).
- **Python (live checkout-owned `.venv` wheel rebuilt via `scripts/setup-python-owned.sh`):** `48 passed in 15.38s` (`test_slice30_observability.py`, `test_slice130_package_boundary.py`, `test_surface.py`, `test_slice55_wrapper_compat.py`); `fathomdb/py.typed` verified inside `.whl`; `ruff` & `pyright` `0` errors.
- **TypeScript (live compiled `.node` addon):** `25/25 passed` (`slice30-observability.test.ts` + `sdk-surface-parity.test.ts`).
- **Matched Paired Interleaved `--release` Hot-Path Latency (`AC-012` / `AC-076`, `AGENT_LONG=1`, `n=100,000`, `1,000` samples, 3 interleaved pairs `A1/B1/A2/B2/A3/B3`):**
  - Baseline `dev/0.8.39` (`6a004f819`): Pair 1 `seed_ms=23708, p50=5ms, p99=13ms`; Pair 2 `seed_ms=17140, p50=2ms, p99=7ms`; Pair 3 `seed_ms=19736, p50=4ms, p99=13ms` -> **median `p50=4ms, p99=13ms`**.
  - Slice 30 `FIX-1` (`dfa54ea1c`): Pair 1 `seed_ms=20958, p50=4ms, p99=13ms`; Pair 2 `seed_ms=21322, p50=5ms, p99=13ms`; Pair 3 `seed_ms=20783, p50=4ms, p99=15ms` -> **median `p50=4ms, p99=13ms` (0% p50/p99 regression)**.
  - Pre-`FIX-1` (`bd2bb02ff`, `n=10,000` tier, 3 pairs) also showed **0% regression** (`p50=1ms, p99=4ms` vs `p50=1ms, p99=4ms`).
- **Governance & Repo Gates:** `check-governed-surface-pin.sh`, `check-sdk-surface-parity.py` (`41/41 OK`), `check-module-boundaries.sh` (`195` modules), `check-test-target-coverage.py` (`256` targets), `check-public-doc-truth.py` (`0.8.38`), `agent-lint-md.sh` — all exit `0`.

## Non-Blocking Follow-Up Hardening Candidates (Deferred to Slice 55)

Recorded from Double Adversarial Review `FIX-1` (`APPROVE`):

- Tighten TS drop-on-full test (`src/ts/tests/slice30-observability.test.ts:403-422`) to force synchronous callback saturation so `snap.droppedEvents > 0` is deterministically asserted.
- Add `done = threading.Event()` synchronization before `assert delivered > 0` in `src/python/tests/test_slice30_observability.py:193` to eliminate thread-shutdown race risk.
- Pass `queued_at` into `EmbedDispatcher::start()` to close theoretical `StartedTimeout` `0us` queue-wait read, and add direct real-DB counter trigger tests for rare fault counters (`wal_checkpoint_busy_count`, `reader_pool_busy_count`, `erasure_incomplete_by_stage`, writer-mutex-held `status()` liveness) during Slice 55 stress probing.
