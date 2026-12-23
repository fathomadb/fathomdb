---
title: ADR-0.8.39-low-latency-observability-and-error-ergonomics
date: 2026-12-23
target_release: 0.8.39
desc: Lock-free [AtomicU64; N] counters replacing Mutex<BTreeMap>, fixed 24-bucket microsecond histograms, zero-new-crate tracing instrumentation, SQLite-lock-free Engine::status() composed into governed metrics_snapshot() (64 -> 65 ops / 107 -> 109 members), errors_by_code 3-SDK parity, Error::is_retryable()/category(), static-only zero-echo WriteValidationError, QueryTrace.timings_ms + GraphFrontierStats, and SDK polish (py.typed, Python context manager, TS Symbol.asyncDispose + optional drain timeout).
blast_radius: src/rust/crates/fathomdb-engine/src/{lifecycle,status,telemetry,errors,search_types,lib}.rs; src/rust/crates/fathomdb-sdk/src/**; src/rust/crates/fathomdb-py/src/{engine,types}.rs; src/rust/crates/fathomdb-napi/src/**; src/python/fathomdb/**; src/ts/**; src/conformance/**; scripts/governed-surface-pin.json; dev/design/{low-latency-observability,errors,lifecycle,bindings}.md; dev/interfaces/**
status: accepted
---

# ADR-0.8.39 — Low-latency observability, error ergonomics, and SDK polish

**Status:** accepted (HITL Gate 1 `seq-456`, 2026-12-23; Slice `30`). Promotes [`dev/design/low-latency-observability.md`](../design/low-latency-observability.md) from `PROPOSED` to `ACTIVE`, amends [`ADR-0.6.0-error-taxonomy.md`](ADR-0.6.0-error-taxonomy.md) (`#18`) for static-only `WriteValidationError` diagnostics and cross-SDK error classification, and preserves [`ADR-0.8.27-python-subscriber-delivery.md`](ADR-0.8.27-python-subscriber-delivery.md) (`#58`), [`ADR-0.8.27-typescript-subscriber-delivery.md`](ADR-0.8.27-typescript-subscriber-delivery.md) (`#89`), and [`ADR-0.8.38-wal-checkpoint-and-stage1-replication.md`](ADR-0.8.38-wal-checkpoint-and-stage1-replication.md) (`#109`) invariants verbatim.

## Context

`dev/design/low-latency-observability.md` left four open design questions before planning a dedicated observability, error-ergonomics, and SDK-polish release:

1. **Release placement** (`0.8.39` vs. `0.9.0`).
2. **Histogram representation** (fixed power-of-2 atomic buckets vs. `hdrhistogram`).
3. **Public `tracing` feature gating** (default-on vs. opt-in Cargo feature).
4. **`WriteValidationError` wire compatibility** (static-only zero-echo diagnostics vs. unit variant).

Auditing `HEAD` (`f5edfd548`) additionally surfaced four concrete code-to-contract gaps:

- `src/rust/crates/fathomdb-engine/src/lifecycle.rs:265` stores `errors_by_code` behind `Mutex<BTreeMap<String, u64>>`, violating the lock-free, zero-allocation hot-path invariant in `low-latency-observability.md` §§2–3.
- `src/rust/crates/fathomdb-py/src/engine.rs:1459-1469` and `src/rust/crates/fathomdb-napi/src/types.rs:4-11` expose only 6 `CounterSnapshot` fields, omitting `errors_by_code` present in Rust (`src/rust/crates/fathomdb-engine/src/telemetry.rs:11-19`).
- `EngineError::WriteValidation` (`src/rust/crates/fathomdb-engine/src/errors.rs:445,697,775`) is a message-less unit variant, losing actionable constraint diagnostics (`dev/design/errors.md:202-214`).
- SDK ergonomics gaps: `src/python/fathomdb/` lacks `py.typed` and `Engine.__enter__` / `__exit__` (only `ErasureMaintenance` implements them at `src/python/fathomdb/engine.py:846-850`), TypeScript `Engine` lacks `Symbol.asyncDispose`, and Spike `3b` discovered that calling `engine.drain()` without an argument throws `NumberExpected` (`Failed to convert napi value Undefined into rust type u32`).

## Decision

### 1. Resolution of the Four Open Questions

1. **Release placement:** Land in **`0.8.39` Slice `30`** (`LOW-LATENCY-OBSERVABILITY-SDK-POLISH`) alongside `py.typed`, Python `Engine.__enter__/__exit__`, TypeScript `Symbol.asyncDispose`, and optional TypeScript `drain(timeoutMs?)`. `SCHEMA_VERSION = 41` stays unchanged.
2. **Histogram representation:** Ship a **zero-dependency fixed 24-bucket `[AtomicU64; 24]` power-of-2 microsecond bucket array** (`Ordering::Relaxed`) in `fathomdb-engine` covering sub-50 µs through >60 s (`~192 B` per metric, lock-free, trivially serializable across Rust, Python, and TypeScript). Do **not** add `hdrhistogram` or any exporter crate.
3. **`tracing` instrumentation & zero new crates:** Reuse **`tracing = "0.1"`** already declared in `src/rust/crates/fathomdb-engine/Cargo.toml:27` (zero new Cargo dependencies; `AC-036` no-listen and `AC-037` no-egress invariants preserved). Default-on instrumentation vs. opt-in Cargo feature (`tracing-spans`) is governed strictly by matched paired `--release` `AC-072`, `AC-076`, and `SCALE-02` measurements: default-on is permitted only if unsubscribed overhead measures **`0%` regression** (within noise floor) and subscribed overhead stays **`< 2%` p99**.
4. **`WriteValidationError` static-only zero-echo payload:** Replace the unit variant `EngineError::WriteValidation` with a static-only payload carrying `field: Option<&'static str>` and `reason: &'static str` (zero caller/user data echoed, preserving sanitization invariants in `dev/design/errors.md`). Update every exhaustive workspace match, `Display` implementation, wire serializer, and SDK mapping in lockstep.

### 2. Lock-Free Counters, Histograms, and Pull-First `metrics_snapshot()`

1. **Replace `Mutex<BTreeMap<String, u64>>` (`lifecycle.rs:265`):** Back `errors_by_code` and all new always-on counters (`degradations_by_reason`, `soft_fallback_count`, `rerank_fallback_count`, `frozen_read_state_drifted_count`, `projection_commit_failures`, `overloaded_rejections`, `wal_checkpoint_busy_count`, `reader_pool_busy_count`, `release_models_calls`, `release_models_busy_rejections`, `cuda_pool_exhausted_count`, `cuda_context_lost_count`, `erasure_incomplete_count`, `actuation_idempotent_replay_count`, `dropped_events`) with fixed-discriminant `[AtomicU64; N]` arrays updated via `Ordering::Relaxed`. Materialize `BTreeMap<String, u64>` names strictly on snapshot pull; zero hot-path mutexes, heap allocations, or string formatting.
2. **Keep `Engine::status()` strictly SQLite-lock-free (`status.rs:54-55`):** `Engine::status()` retains its exact non-SQLite `lstat("-wal")` contract and never acquires SQLite locks or enters `maintenance_admission`, ensuring health probes never block during `ErasureMaintenance`.
3. **Governed `metrics_snapshot()` (`+1` op / `+2` allowlist members):** Pre-authorized under `seq-456` for Slice `30`, adding `metrics_snapshot` / `metricsSnapshot` across Rust, `fathomdb-sdk`, Python, and TypeScript (advancing `scripts/governed-surface-pin.json` from **`64 -> 65` ops / `107 -> 109` allowlist members**; `core = 5`, `recovery_denylist = 5`, `runtime_controls = 2` unchanged). On caller pull only, `metrics_snapshot()` composes the existing `EngineStatus` fields (do not duplicate `lstat` logic) with `Relaxed` counters, 24-bucket histograms, on-demand SQLite `PRAGMA page_count` / `freelist_count` / derived `fragmentation_ratio` / `db_bytes` gauges, projection lag/queue gauges, active model/GPU/`tegra-pool` gauges, and owed erasure/governance gauges.
4. **Drop-on-full push channels:** Preserve `#58` and `#89` non-blocking bounded `sync_channel` (`try_send` drop-on-full) delivery with explicit `dropped_events` accounting and re-entry deadlock refusal so slow callbacks can never back-pressure readers or the single writer.

### 3. `QueryTrace.timings_ms`, `GraphFrontierStats`, and SDK/Error Ergonomics

1. **Opt-in explain timings:** Populate the deferred `timings_ms` field on `#[non_exhaustive]` `QueryTrace` (`src/rust/crates/fathomdb-engine/src/search_types.rs:482-525`) and expose `GraphFrontierStats` (`search_types.rs:676`) strictly when `explain = true`, profiling enabled, or deterministic sampling fires — zero `Instant::now()` calls on ordinary un-explained queries.
2. **`errors_by_code` 3-SDK parity:** Restore `errors_by_code` in Python (`fathomdb-py/src/engine.rs:1459-1469`, `fathomdb-py/src/types.rs`) and TypeScript (`fathomdb-napi/src/types.rs:4-11`) `CounterSnapshot` bindings so all three SDKs match Rust's 7-field `CounterSnapshot` (`telemetry.rs:11-19`).
3. **Programmatic error classification:** Add `Error::is_retryable()` and `Error::category()` returning a closed enum (`Transient`, `Caller`, `Capacity`, `Fatal`) across Rust, Python, and TypeScript (`50` shared error classes unchanged).
4. **SDK resource-management polish:**
   - Ship PEP 561 `src/python/fathomdb/py.typed` marker.
   - Implement Python `Engine.__enter__` / `__exit__` matching `ErasureMaintenance` (`src/python/fathomdb/engine.py:846-850`).
   - Implement TypeScript `Symbol.asyncDispose` on `Engine`.
   - Make TypeScript `engine.drain(timeoutMs?)` accept an omitted/undefined timeout (matching Rust/Python defaults) instead of throwing `NumberExpected`.

## Verification & Latency Gate

- Paired interleaved `--release` before/after benchmarks on `AC-072`, `AC-076`, and `SCALE-02`:
  - Observability **off** (default): **`0%` measurable p50/p99 regression** (within noise floor).
  - Observability **on** (counters + sampling/subscriber active): **`< 2%` p99 overhead ceiling** on interactive queries.
- Unit checks proving zero `Instant::now()` / zero heap allocations on ordinary off-path queries.
- Preservation test proving `Engine::status()` succeeds without SQLite locks during an active `ErasureMaintenance` window.
- FD, thread, channel, and lock leak checks for Python `Engine.__enter__/__exit__`, TypeScript `Symbol.asyncDispose`, and subscriber drop-on-full / re-entry refusal.
- `scripts/check-sdk-surface-parity.py`, `scripts/check-governed-surface-pin.sh`, and `scripts/check-release-smoke-sdk-compile.sh` exit `0`.

## Consequences

- `dev/design/low-latency-observability.md` is promoted to `ACTIVE` / `maintained` and registered in `dev/design/current-owner-authority.json`.
- Slice `30` lands `65` governed ops / `109` allowlist members; Slice `40` (`ADR #112`) subsequently advances to `66` ops / `110` allowlist members.
- Core `fathomdb-engine` acquires zero new crates and preserves `AC-036` / `AC-037` zero-listen / zero-egress guarantees.
