---
title: FathomDB 0.8.39 Slice 30 Plan — Low-Latency Observability, Error Ergonomics, and SDK Polish
status: DRAFT
slice: 30
short_name: LOW-LATENCY-OBSERVABILITY-SDK-POLISH
target_release: 0.8.39
adr: ADR-0.8.39-low-latency-observability-and-error-ergonomics (#110)
ledger_authority: seq-456
revision: FIX-2
date: 2026-12-23
---

# Slice 30 Plan — `LOW-LATENCY-OBSERVABILITY-SDK-POLISH` (`PR-14` / `Item 8`, `ADR #110`)

> **Status:** `DRAFT (FIX-2)` (Phase C planning-only artifact; zero source, test, or release-state edits made). Reconcile against the post-Slice-`20` `dev/0.8.39` commit and pass independent `TIER_DEEP` re-review before starting TDD RED.

---

## 1. Slice Prep — Goals, Non-Goals & Exact Governed Surface Delta (`seq-456`)

### 1.1 Goals

1. **Eliminate hot-path lock/allocation violations:** Replace `Mutex<BTreeMap<String, u64>>` at `src/rust/crates/fathomdb-engine/src/lifecycle.rs:265` with fixed-discriminant `[AtomicU64; N]` arrays (`Ordering::Relaxed`) covering `errors_by_code` and all new always-on counters; materialize string keys strictly on snapshot pull.
2. **Ship zero-dependency bounded histograms:** Add fixed 24-bucket `[AtomicU64; 24]` power-of-2 microsecond histograms (`216 B` total per metric: `192 B` for 24 buckets + `24 B` for `count`/`sum_us`/`max_us`, `Ordering::Relaxed`) covering sub-50 µs through >134 s.
3. **Ship zero-new-crate `tracing` instrumentation:** Reuse `tracing = "0.1"` already declared in `src/rust/crates/fathomdb-engine/Cargo.toml:27`. Choose default-on spans vs. an opt-in Cargo feature (`tracing-spans`) strictly by paired interleaved `--release` `AC-072`, `AC-076`, and `SCALE-02` measurements including an isolated `B-spans-only` cell (§6.3).
4. **Ship pull-first governed `metrics_snapshot()` while keeping `Engine::status()` SQLite-lock-free:**
   - `Engine::status()` (`src/rust/crates/fathomdb-engine/src/status.rs:54-73`) remains strictly non-SQLite (`lstat("-wal")` only; never enters `maintenance_admission` or acquires SQLite locks).
   - `Engine::metrics_snapshot()` / `metricsSnapshot()` composes `EngineStatus` fields via `self.status()?` (zero duplication) with `Relaxed` counters, 24-bucket histograms, on-demand SQLite `PRAGMA` gauges via `ReaderRequest::MetricsSnapshot` reusing `day2_ops::read_page_stats(conn)` (`src/rust/crates/fathomdb-engine/src/day2_ops.rs:258`), projection lag/queue gauges, model/GPU/`tegra-pool` gauges, and owed erasure/governance gauges — enforcing `self.ensure_open()?` maintenance admission and `D01` `ScopePolicy` nondisclosure redaction (§4.4).
5. **Restore `errors_by_code` 3-SDK parity:** Bring Python (`fathomdb-py/src/engine.rs:1459-1469`, `fathomdb-py/src/types.rs:413-420`) and TypeScript (`fathomdb-napi/src/types.rs:4-11`, `fathomdb-napi/src/engine.rs:1274-1287`) `CounterSnapshot` bindings from 6 fields to Rust's 7-field `CounterSnapshot` (`src/rust/crates/fathomdb-engine/src/telemetry.rs:11-19`).
6. **Populate opt-in `QueryTrace.timings_ms` and expose `GraphFrontierStats`:** Populate strictly when `explain = true`, profiling is enabled, or deterministic sampling triggers — zero new `Instant::now()` calls on ordinary `explain = false` queries.
7. **Guarantee non-blocking bounded push channels:** Add Rust `BoundedChannelSubscriber` (`mpsc::sync_channel::<SubscriberMessage>(4096)` + `try_send` drop-on-full + `maintenance_admission::Callback::enter()`), preserve Python `logging_subscriber.rs` (`sync_channel(4096)` + `IN_LOGGER`), and add synchronous TS `subscriber::reject_reentry()?` — all incrementing the single engine-wide `dropped_events` atomic counter (§4.6).
8. **Ship programmatic error classification & static-only zero-echo `WriteValidationError`:**
   - Add `Error::is_retryable()` and `Error::category()` returning closed enum `ErrorCategory` (`Transient`, `Caller`, `Capacity`, `Fatal`) across Rust (`fathomdb-sdk`), Python, and TypeScript (`50` shared error classes unchanged), with deterministic instance-level refinement for `FrozenRead`, `Maintenance`, and `ErasureIncomplete` (§4.7).
   - Replace unit variant `EngineError::WriteValidation` (`src/rust/crates/fathomdb-engine/src/errors.rs:445,697,775`) with static-only zero-echo payload `{ field: Option<&'static str>, reason: &'static str }`, and enforce static `(field, reason)` + zero caller-value echo on **every** binding-layer `WriteValidationError` raise (§4.8).
9. **Ship SDK resource-management polish:**
   - PEP 561 `src/python/fathomdb/py.typed` marker verified present inside the installed package and built `.whl` archive.
   - Python `Engine.__enter__` / `__exit__` matching `ErasureMaintenance` (`src/python/fathomdb/engine.py:846-850`) with idempotent sequential `close()` and fail-closed in-callback `close()`.
   - TypeScript `Engine[Symbol.asyncDispose]()`.
   - TypeScript `drain(timeoutMs?: number)` defaulting omitted/`undefined` to `0` (and rejecting `null`/non-integer/out-of-range numbers to match `compact()` at `src/ts/src/core.ts:883-893`), fixing Spike `3b`'s `NumberExpected` error.

### 1.2 Explicit Non-Goals

- **Zero schema/DDL changes:** `SCHEMA_VERSION = 41` (`40` `TABLE_MANIFEST` tables) stays untouched.
- **Zero new Cargo dependencies:** Do **not** add `hdrhistogram`, `metrics`, `opentelemetry`, Prometheus, HTTP, or any exporter crate (`AC-036` no-listen and `AC-037` no-egress preserved).
- **No exporter implementation in default builds:** Any future OTel/Prometheus bridge belongs behind an opt-in Cargo feature or host-side adapter outside this slice.
- **No changes to `AC-004a` 7-key Rust `CounterSnapshot` contract** (`queries`, `writes`, `write_rows`, `errors_by_code`, `admin_ops`, `cache_hit`, `cache_miss`).
- **No changes to `read.catalog()` (`ADR #112`), `F3` predicates (`ADR #111`), `1F` graph pagination (`ADR #113`), Node LTS window (`ADR #114`), or Candle CPU pacing (`ADR #115`)** — those belong to Slices `40`–`53`.
- **No removal of `EngineError::InvalidArgument` TC-33 edge-epoch exception** (`reject_unrenderable_edge_epoch` in `src/rust/crates/fathomdb-engine/src/temporal.rs:606-631` stays `InvalidArgument { msg }` with offending field/value).
- **No widening of `core`, `runtime_controls`, or `recovery_denylist`**, and no new shared error classes (`50` unchanged).
- **No removal of `CeObservations` (`O8`, landed in `0.8.37` Slice `20`).**
- **No paid API spend (`$0.00`).**

### 1.3 Exact Governed Surface Delta (Pre-Signed at Gate 1 `seq-456`)

| Artifact / Counter | Before (`dev/0.8.39` base) | After Slice `30` | Delta & Notes |
| --- | --- | --- | --- |
| `src/conformance/governed-operation-parity.json` live ops | `64` | **`65`** | `+1`: `engine.metrics_snapshot` (`signed_members: ["metrics_snapshot", "metricsSnapshot"]`, locator `engine_instance`, `rust`/`python`: `metrics_snapshot`, `typescript`: `metricsSnapshot`) |
| `src/conformance/governed-surface-allowlist.json` `allowlist` | `107` | **`109`** | `+2`: `"metrics_snapshot"`, `"metricsSnapshot"`; add `"_slice30_observability_signature"` recording `seq-456` / `ADR #110` |
| `scripts/governed-surface-pin.json` | `counts.allowlist = 107` | **`counts.allowlist = 109`** | Updated in **Commit 1b** (strict two-commit sequence — see below) |
| `core` / `recovery_denylist` / `runtime_controls` | `5` / `5` / `2` | **`5` / `5` / `2`** | Unchanged (`REQ-054` / `AC-041` intact). |
| `scripts/check-sdk-surface-parity.py` `RUST_NON_COMMAND` | 20 entries | Unchanged | Do **not** add `engine_instance:metrics_snapshot` — it IS a governed op. Do **not** add `dropped_events_counter` to `fathomdb-sdk` — it lives only on `fathomdb-engine::Engine` (`#[doc(hidden)]`). |
| Shared error classes (`ErrorKind::ALL`) | `50` | **`50`** | Unchanged (`ErrorCategory` lives in `fathomdb-sdk`, Python `fathomdb.errors`, and TS `errors.ts`; it is a classifier enum, not a new error class). |
| `src/rust/crates/fathomdb/tests/governed_surface.rs:245-249` facade type count | `63` | **`68`** | `+5` exact net-new re-exports from `fathomdb-engine`: `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`, `GraphFrontierStats`, `ModelDeviceState` (`fathomdb` depends only on `fathomdb-engine`, not `fathomdb-sdk`; `ErrorCategory` stays on `fathomdb-sdk`). |
| `scripts/release/smoke/registry-sdk.rs` | Checks `engine.status()?` | Adds `engine.metrics_snapshot()?` compile + runtime smoke assertions | Proves published `fathomdb-sdk` surface exposes `metrics_snapshot()`, `status()`, `Error::category()`, `Error::is_retryable()`, and `WriteValidation { field, reason }`. |
| `src/ts/tests/sdk-surface-parity.test.ts:100` | `64/64` | **`65/65`** | Exact regex update matching live parity count. |
| `scripts/tests/test_check_governed_surface_pin.sh:11,148,159,175-284` | `107` | **`109`** | Update Arm 0 count assertion + header/inline comments. |
| `src/python/tests/test_slice130_package_boundary.py:1221-1243` + `src/python/tests/python_surface_additions.json:6026` | `native_stub_sha256` pinned pre-Slice-30 | Appends `slice30_observability_deltas` tuple | Matches the exact `slice40_s40_status_deltas` pattern (`:1220-1240`) so `native_stub_sha256` stays unchanged against the frozen baseline. |
| `dev/interfaces/README.md:11-12` | `64` ops / `107` members | **`65` ops / `109` members** | Lockstep index count update. |

> **Mandatory two-commit pin sequence (`scripts/check-governed-surface-pin.sh:53-56`):**
>
> 1. **Commit 1a:** Update `src/conformance/governed-surface-allowlist.json` (`107 -> 109`), `src/conformance/governed-operation-parity.json` (`64 -> 65`), and interface/design docs (`dev/interfaces/README.md:11-12`, `dev/design/{errors,lifecycle,bindings}.md`, `dev/interfaces/{rust,rust-sdk,python,typescript,wire}.md`, `dev/interfaces/contracts/errors.md`). Do **not** touch `scripts/governed-surface-pin.json` in Commit 1a.
> 2. **Commit 1b:** Capture Commit 1a's full SHA (`git rev-parse HEAD`), recompute `git_blob_sha1` (`git rev-parse <sha>:src/conformance/governed-surface-allowlist.json`) and `sha256` (`sha256sum src/conformance/governed-surface-allowlist.json`), and update `scripts/governed-surface-pin.json` (`pinned_at_commit`, `pinned_at_commit_short`, `git_blob_sha1`, `sha256`, `counts.allowlist = 109`, `allowlist`, `ac`, `covers`, and `_comment` recording prior `99a10ed7a017b92df6ffc4d280a7ccb37e2907af` / `7d9667bd4f7cb1df8b8ef6a4ec530ff782a606b5599a50f8f7915791ce7627ef`).

---

## 2. Draft Needs, Requirements & Acceptance Criteria (Local to Slice `30`)

| ID | Requirement / Acceptance Criterion | Verification Oracle |
| --- | --- | --- |
| `S30-AC-01` | `Counters` contains zero `Mutex` / `BTreeMap` / heap allocation on any `record_*` path; `errors_by_code` uses `[AtomicU64; ErrorCodeSlot::COUNT]` (`41` arms, `#[cfg(feature = "operator")]` slot reserved unconditionally so indices never shift) with `Ordering::Relaxed`. | Source check + concurrent multi-thread stress test + `ac_004a`/`ac_004b`/`ac_004c` green + `zero_alloc` check. |
| `S30-AC-02` | Fixed 24-bucket `[AtomicU64; 24]` power-of-2 microsecond histograms (`Ordering::Relaxed`, `fetch_add(1, Ordering::Relaxed)`) record `write_commit_us`, `writer_lock_wait_us`, `embed_dispatch_wait_us`, and `reader_pool_wait_us` with saturating boundary placement (`0..=23`). | `proptest` on bucket mapping, monotonicity, saturation at `u64::MAX`, and pull non-perturbation. |
| `S30-AC-03` | All new always-on counters (`degradations_by_reason`, `soft_fallback_count`, `rerank_fallback_count`, `frozen_read_state_drifted_count`, `projection_commit_failures`, `overloaded_rejections`, `wal_checkpoint_busy_count`, `reader_pool_busy_count`, `release_models_calls`, `release_models_busy_rejections`, `cuda_pool_exhausted_count`, `cuda_context_lost_count`, `erasure_incomplete_by_stage`, `actuation_idempotent_replay_count`, `dropped_events`, `incremental_vacuum_pages_reclaimed`) use `Relaxed` atomics and match real injected events without double-counting. | Real-DB tests triggering each condition (embedder absent/timeout/overloaded, soft/rerank fallback, state drift, forced projection commit failure, overloaded queue, busy WAL checkpoint, reader busy, model release, CUDA error path unit, erasure incomplete by stage, idempotent actuation replay at `actuation.rs:2227,2257`, drop-on-full, `Engine::compact()` vacuum). |
| `S30-AC-04` | `Engine::status()` never acquires SQLite locks, never enters `maintenance_admission`, and succeeds promptly (`< 250 ms`) during an active `ErasureMaintenance` window and while the writer connection mutex is held (retaining symlink/FIFO/dir and `Closing` refusals). | Real-DB test holding active `ErasureMaintenance` and separately holding the writer lock while calling `engine.status()`. |
| `S30-AC-05` | Governed `engine.metrics_snapshot()` / `engine.metricsSnapshot()` calls `self.ensure_open()?` (returns `MaintenanceBusy` during exclusive `ErasureMaintenance`), reuses `self.status()?`, dispatches `ReaderRequest::MetricsSnapshot` on a deferred RO tx reusing `day2_ops::read_page_stats(conn)` (works on `Engine::open_readonly`), enforces `D01` `ScopePolicy` nondisclosure redaction (scoped callers receive `storage_gauges_available: false` and `None` on cross-scope DB gauges), and returns identical structure across Rust, Python, and TypeScript. | Real-DB parity tests (Rust, Python, TS) incl. `open_readonly`, freelist fragmentation after delete, scoped vs. unscoped caller redaction, active `ErasureMaintenance` returning `MaintenanceBusy`, and `AC-004c`-style non-perturbation check. |
| `S30-AC-06` | `CounterSnapshot` exposes all 7 fields including `errors_by_code` (`dict[str, int]` / `Record<string, number>`) across Rust, Python, and TypeScript, omitting zero-count codes. | Rust/Py/TS tests issuing a real `WriteValidationError` and asserting `errors_by_code["WriteValidationError"] == 1`. |
| `S30-AC-07` | `QueryTrace.timings_ms` and `QueryTrace.graph_frontier` (`GraphFrontierStats`) are populated strictly when `explain = true` (or profiling enabled / deterministic sampling fires). Ordinary `explain = false` queries allocate zero trace/timing objects and execute **zero new `Instant::now()` calls** in `src/search/` and `src/search.rs`. | Real-DB explain parity tests (Rust/Py/TS) incl. `use_graph_arm = true`; structural `rg` check proving zero unconditional `Instant::now()` in `src/search/` and `src/search.rs`; `timings_ms is None` / absent when not explained. |
| `S30-AC-08` | Non-blocking push channels: Rust `BoundedChannelSubscriber`, Python `logging_subscriber`, and TS `subscriber` never block engine threads on slow/full sinks (`try_send` drop-on-full), satisfy `delivered + dropped_events == sent`, and refuse re-entrant `Engine` calls synchronously before spawning async work without deadlocking. | Saturated-queue + slow-callback + re-entry deadlock-free tests in Rust, Python, and TS. |
| `S30-AC-09` | `Error::is_retryable()` and `Error::category()` (`Transient` / `Caller` / `Capacity` / `Fatal`) agree across all `50` shared error classes PLUS instance-level refinements (`FrozenRead`, `Maintenance`, `ErasureIncomplete`) in Rust (`fathomdb-sdk`), Python (`fathomdb.errors`), and TypeScript (`src/ts/src/errors.ts`). | Exhaustive 50-class + reason/stage refinement conformance matrix tests in Rust, Python, and TypeScript. |
| `S30-AC-10` | `EngineError::WriteValidation { field: Option<&'static str>, reason: &'static str }` replaces the unit variant everywhere, AND every binding-layer `WriteValidationError` raise (`fathomdb-py`, `fathomdb-napi`, `src/ts`) carries deterministic static `(field, reason)` with **zero** caller-value echo (including removing `{x}` in `fathomdb-napi/src/errors.rs:138`). TC-33 `reject_unrenderable_edge_epoch` stays `InvalidArgument`. | Real-DB tests sending sentinel strings (`"SENTINEL_SECRET_VALUE_99"`) and negative IDs across Rust/Py/TS write & FFI paths asserting static `(field, reason)` and zero bytes of sentinel. |
| `S30-AC-11` | `fathomdb/py.typed` ships inside the built wheel and installed `.venv` package; Python `Engine.__enter__` / `__exit__` handles normal exit, exception propagation, idempotent double-`close()`, and fail-closed in-callback `close()`; TypeScript `Engine[Symbol.asyncDispose]()` closes cleanly via `await using`; TypeScript `engine.drain()` and `engine.drain(undefined)` default to `0` ms while rejecting `null`/negative/non-integer/out-of-range values. | Installed `importlib.resources` + `.whl` zipfile inspection; Linux-guarded `/proc/self/fd` & thread leak loops (100 iterations, Python & TS); `await using` + `drain()` / `drain(undefined)` / `drain(null)` / `drain(-1)` tests. |
| `S30-AC-12` | Zero new Cargo dependencies (`git diff Cargo.toml Cargo.lock` clean relative to post-Slice-`20` baseline). `tracing = "0.1"` gating (default-on vs. `tracing-spans` feature) passes paired interleaved `--release` `AC-072`, `AC-076`, and `SCALE-02` benchmarks including isolated `B-spans-only` cell (§6.3). | `git diff Cargo.toml Cargo.lock` + committed raw receipt paths/checksums in `slice-30/status.md`. |
| `S30-AC-13` | All cross-cutting gates exit `0`: `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, `check-release-smoke-sdk-compile.sh`, `check-module-boundaries.sh`, `check-test-target-coverage.py`, `cargo check --workspace --all-targets --all-features`, `cargo nextest run` on modified crates (incl. `fathomdb-inspector`), `pytest`, `npm run typecheck && npm test`, `agent-lint-md.sh`. | Raw exit codes and output logs in `slice-30/status.md`. |

---

## 3. Exact File Ownership & Blast Radius

### 3.1 `fathomdb-embedder` (read-only cached state accessors only — zero CUDA calls on pull)

- `src/rust/crates/fathomdb-embedder/src/module_models.rs` — add `release_models_calls` / `release_models_busy_rejections` relaxed atomics + lock-free `model_runtime_snapshot()` returning active device (`Cpu` | `Cuda(u32)` | `Unloaded`) for **`cls` and `reranker`** (NOT `mean`, which is tracked directly on `Engine`), plus `models_loaded` bitmap bits for `cls`/`reranker`.
- `src/rust/crates/fathomdb-embedder/src/gpu_pool_diagnostic.rs` (and `lib.rs` re-export) — expose cached `AtomicU64` pair updated **only** when the Tegra pool allocates/updates (`tegra_pool_bytes() -> Option<(u64, u64)>` returning `None` whenever non-Tegra, `tegra-pool` feature is off, or not yet sampled — **never** invoking CUDA driver APIs on pull).

### 3.2 `fathomdb-engine` & `fathomdb-inspector`

- `src/rust/crates/fathomdb-engine/src/errors.rs` — replace `EngineError::WriteValidation` (`:445,697,775`) with `WriteValidation { field: Option<&'static str>, reason: &'static str }`, update `Display` & `stable_code()`, add `pub(crate) fn error_code_slot(&self) -> ErrorCodeSlot` and `pub const fn write_validation(field: Option<&'static str>, reason: &'static str) -> Self`.
- `src/rust/crates/fathomdb-engine/src/lifecycle.rs` — replace `errors_by_code: Mutex<BTreeMap<String, u64>>` (`:265`) with fixed `[AtomicU64; ErrorCodeSlot::Count as usize]`, add lock-free `[AtomicU64; 4]` `degradations_by_reason` and all new always-on counters, add `subscriber_count: AtomicUsize` in `SubscriberRegistry` (`attach` `:139` and `attach_persistent` `:147` increment before returning; `detach` `:154` decrements after `retain` removes a matching entry), and add `BoundedChannelSubscriber` (`mpsc::sync_channel::<SubscriberMessage>(4096)` + `try_send` drop-on-full + `maintenance_admission::Callback::enter()`).
- `src/rust/crates/fathomdb-engine/src/lib.rs` — change `Engine.counters` (`:657`) from `lifecycle::Counters` to `Arc<lifecycle::Counters>` (shared with `ProjectionRuntimeShared`), store `mean_device: ModelDeviceState` captured from open-time `report.embedder_device_resolution` (`open.rs:2468` RW; `open.rs:3161,3345,3360` RO; `Unloaded` when no embedder), expose `#[doc(hidden)] pub fn dropped_events_counter(&self) -> Arc<AtomicU64>` (engine-only, NOT on `fathomdb-sdk`), and re-export `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`, `GraphFrontierStats`, and `ModelDeviceState`.
- `src/rust/crates/fathomdb-engine/src/telemetry.rs` — add `LatencyHistogram`, `HistogramSnapshot`, `ModelDeviceState`, `MetricsSnapshot`, `Engine::metrics_snapshot(&self) -> Result<MetricsSnapshot, EngineError>`, centralized `record_erasure_incomplete(stage: &str)` helper (called from the single error-exit site or constructors without double-counting), and bounded `tracing` spans (gated by §6.3 `B-spans-only` result).
- `src/rust/crates/fathomdb-engine/src/status.rs` — **preserve strictly SQLite-lock-free contract (`:54-73`)**; reuse `self.status()?` inside `metrics_snapshot()`.
- `src/rust/crates/fathomdb-engine/src/reader_pool.rs` — add `ReaderRequest::MetricsSnapshot` (`enum ReaderRequest` at `:206`) running a deferred RO transaction that reuses `day2_ops::read_page_stats(conn)` (`day2_ops.rs:258`), `PRAGMA page_size`, `projection_cursor` / `write_cursor`, and bounded `owed_physical_erasures_count`; increment `reader_pool_busy_count` on `TrySendError::Full` / timeout saturation; record `reader_pool_wait` histogram.
- `src/rust/crates/fathomdb-engine/src/search_types.rs` — add `pub struct QueryTimings`, add `pub timings_ms: Option<QueryTimings>` and `pub graph_frontier: Option<GraphFrontierStats>` to `#[non_exhaustive] QueryTrace` (`:482-525`).
- `src/rust/crates/fathomdb-engine/src/search/` (`fusion_stage.rs:376,625,1283`, `vector_arm.rs`, `fts_fast_path.rs`, `graph_arm.rs:189,739`) & `src/rust/crates/fathomdb-engine/src/search_api.rs:245,436,500,981,1160,1882,1943,2027,2051,2119,2150` — plumb opt-in `StageClock`, populate `QueryTrace.timings_ms` and `QueryTrace.graph_frontier` when `explain && use_graph_arm`, update all `WriteValidation` constructions, pass `err.error_code_slot()` at `:2150`, and record `degradations_by_reason` / `soft_fallback_count` / `rerank_fallback_count` / `frozen_read_state_drifted_count` / `overloaded_rejections`.
- `src/rust/crates/fathomdb-engine/src/search.rs:420` — update `SearchReaderError::WriteValidation { field: Option<&'static str>, reason: &'static str }`.
- **All remaining production `EngineError::WriteValidation` sites & comments:**
  - `src/rust/crates/fathomdb-engine/src/write_validation.rs:23,125,129,163,175,184,188,193,198,230,236,267` (plus remove stale "UNIT variant" comment at `:150-157`)
  - `src/rust/crates/fathomdb-engine/src/write.rs:266,323,339,532` (reuse `started` at `:323` for `write_commit` histogram; update stale comment at `:144`)
  - `src/rust/crates/fathomdb-engine/src/write_commit.rs:1747,1988`
  - `src/rust/crates/fathomdb-engine/src/properties.rs:222,251,255,258,280` (plus inline tests at `:576,973`)
  - `src/rust/crates/fathomdb-engine/src/projection_registry.rs:873,952,2016,2100,2105,2114` (plus remove stale "UNIT variant" comment at `:2091`)
  - `src/rust/crates/fathomdb-engine/src/dependency_trace.rs:1602,1609`
  - `src/rust/crates/fathomdb-engine/src/erasure.rs:1533,2620` (and wire `ErasureIncomplete` accounting across `:274,963,1445,1556,1778` via centralized helper — see below)
  - `src/rust/crates/fathomdb-engine/src/erasure_queue.rs:165`
  - `src/rust/crates/fathomdb-engine/src/identity.rs:251`
  - `src/rust/crates/fathomdb-engine/src/provenance.rs:263`
  - `src/rust/crates/fathomdb-engine/src/rerank.rs:271` & `src/rust/crates/fathomdb-engine/src/rerank/observed.rs:472`
  - `src/rust/crates/fathomdb-engine/src/actuation.rs:1968,1986,2227,2232,2257,2259,2295` (increment `actuation_idempotent_replay_count` at **both** `:2227` `Ok(Some(receipt))` **and** `:2257` `Ok(ActuationAttempt::Replay(receipt))`; reuse `admitted_started` at `:2259` for `write_commit` histogram; pass `err.error_code_slot()` at `:2232,2295`)
  - `src/rust/crates/fathomdb-engine/src/temporal.rs:601,679` (update stale "message-less unit variant" doc comments; keep TC-33 `InvalidArgument` untouched)
  - `src/inspector/src/lexical.rs:190` (`EngineError::WriteValidation { .. } => "invalid_range"`)
- **All remaining counter callsites:**
  - `src/rust/crates/fathomdb-engine/src/embed_dispatch/core.rs:486-492` — reuse `now = Instant::now()` at `:486` for `embed_dispatch_wait` histogram; increment `overloaded_rejections` on `Saturated` / `QueuedExpired`; expose `queued` / `active` via `DispatchAccounting::snapshot()`.
  - `src/rust/crates/fathomdb-engine/src/projection_worker.rs:550,739` & `src/rust/crates/fathomdb-engine/src/projection_runtime.rs` — pass `Arc<Counters>` into `ProjectionRuntimeShared`; increment `projection_commit_failures` (`Relaxed`) and expose live `projection_queue_depth`.
  - `src/rust/crates/fathomdb-engine/src/wal_runtime.rs:871,921,954,1156,1211,1269` — increment `wal_checkpoint_busy_count` whenever `busy != 0` (zero extra SQLite calls).
  - `src/rust/crates/fathomdb-engine/src/day2_ops.rs:601` — increment `incremental_vacuum_pages_reclaimed` after `Engine::compact()` loop completes (line `:1162` is inside offline `compact_offline` which has no `Engine` instance — do **not** touch `:1162`).
  - `ErasureIncomplete` real production sites (centralize increment in `record_erasure_incomplete(stage)` or inside `erasure_incomplete_by_stage` without double-counting!): `physical_maintenance.rs:213` (NOT `:350`, which is inside `#[test]`), `telemetry.rs:399`, `erasure.rs:274,963,1445,1556,1778`, `physical_erasure/admission.rs:8,15`, `physical_reader_admission.rs:32`, `dependency_closure.rs:1098`. Note: record at the Engine error-return boundary or once at construction — never both!
  - `CudaPoolExhausted` / `CudaContextLost`: increment counters once at `EngineError` mapping/return boundaries in `fathomdb-engine`.
- Keep all code in existing modules (`lifecycle.rs` + `telemetry.rs`) so `dev/tools/module-boundary-policy.txt` needs zero churn.

### 3.3 Rust Facade & SDK (`fathomdb`, `fathomdb-sdk`, `fathomdb-cli`, `fathomdb-mcp`)

- `src/rust/crates/fathomdb-sdk/src/error.rs` — add `pub enum ErrorCategory { Transient, Caller, Capacity, Fatal }`, `ErrorKind::category(self)`, `ErrorKind::is_retryable(self)`, `Error::category(&self) -> ErrorCategory` (with instance-level refinement per §4.7), `Error::is_retryable(&self) -> bool`, and update `engine_kind` at `:288` to `EngineError::WriteValidation { .. }`.
- `src/rust/crates/fathomdb-sdk/src/engine.rs` — add `pub fn metrics_snapshot(&self) -> Result<MetricsSnapshot>`.
- `src/rust/crates/fathomdb-sdk/src/lib.rs` — re-export `ErrorCategory`, `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`, `GraphFrontierStats`, `ModelDeviceState`.
- `src/rust/crates/fathomdb/src/lib.rs` — re-export the exact **5** engine DTOs (`MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`, `GraphFrontierStats`, `ModelDeviceState`; `63 -> 68`).
- `src/rust/crates/fathomdb-cli/src/cli/output.rs:295` — deterministic update: keep machine code `"WriteValidationError"` and append static `(field, reason)` to CLI human error message when printing (zero user data echoed).
- `src/rust/crates/fathomdb-mcp/src/error.rs:504` — verify `ErrorKind::WriteValidation` stays compatible (no new error class).

### 3.4 Python Binding & SDK (`fathomdb-py`, `src/python/fathomdb/`)

- `src/rust/crates/fathomdb-py/src/errors.rs:143` — map `RustEngineError::WriteValidation { field, reason }` to static message + `.field: str | None` and `.reason: str` attributes.
- **Direct PyO3 `WriteValidationError::new_err(...)` raises (enforce static `.field`/`.reason` helper `write_validation_py_err(field, reason, msg)` so `.field`/`.reason` are never missing and never echo caller data):** `fathomdb-py/src/{write,embedding,ffi,maintenance,projection,types,engine}.rs`.
- `src/rust/crates/fathomdb-py/src/types.rs:407-420` — add `errors_by_code: BTreeMap<String, u64>` to `PyCounterSnapshot`; add `PyMetricsSnapshot`, `PyHistogramSnapshot`, `PyQueryTimings`, `PyGraphFrontierStats`.
- `src/rust/crates/fathomdb-py/src/graph_evidence.rs:446-464` — add `timings_ms: Option<PyQueryTimings>` and `graph_frontier: Option<PyGraphFrontierStats>` to `PyQueryTrace`.
- `src/rust/crates/fathomdb-py/src/engine.rs:1459-1469` — populate `errors_by_code` in `counters()`; add `metrics_snapshot(&self, py: Python<'_>) -> PyResult<PyMetricsSnapshot>`; pass `self.inner.dropped_events_counter()` into `logging_subscriber`.
- `src/rust/crates/fathomdb-py/src/logging_subscriber.rs` — increment engine-wide `dropped_events_counter` (`fetch_add(1, Ordering::Relaxed)`) on `TrySendError::Full` while preserving `sync_channel(4096)` and `IN_LOGGER` re-entry refusal.
- `src/rust/crates/fathomdb-py/src/lib.rs:256,260` — register new `#[pyclass]` types.
- `src/python/fathomdb/py.typed` — **CREATE** empty 0-byte PEP 561 marker file.
- `src/python/fathomdb/errors.py` — add `ErrorCategory(str, Enum)`, `category` property & `is_retryable()` method on `EngineError` + leaf overrides + instance-level refinements per §4.7; update `_install_typed_init(WriteValidationError, ("field", "reason"))` with default `field=None, reason="invalid_write"`.
- `src/python/fathomdb/types.py:1367,2007` — add `errors_by_code: dict[str, int] = field(default_factory=dict)` to `CounterSnapshot`; add `HistogramSnapshot`, `MetricsSnapshot`, `QueryTimings`, `GraphFrontierStats`; add `timings_ms: QueryTimings | None = None` and `graph_frontier: GraphFrontierStats | None = None` to `QueryTrace`.
- `src/python/fathomdb/_sdk_search.py:576-584,644-659` — map `timings_ms` and `graph_frontier` using `getattr(trace, "timings_ms", None)` and `getattr(trace, "graph_frontier", None)` so older mock traces in `test_slice55_wrapper_compat.py:170-184` keep passing unchanged.
- `src/python/fathomdb/_sdk_instrumentation.py:44-65` — pass `errors_by_code=dict(snap.errors_by_code)` in `counters()`; add `metrics_snapshot(self)`.
- `src/python/fathomdb/engine.py:294,750-820` — remove stale `"message-less"` docstring at `:294`; add `metrics_snapshot(self) -> MetricsSnapshot`, `__enter__(self) -> "Engine"` (py310-compatible forward ref, NOT `typing.Self`), and `__exit__(self, *_args: Any) -> None` calling `self.close()`.
- `src/python/fathomdb/__init__.py` & `src/python/fathomdb/_fathomdb.pyi` — export new types, `ErrorCategory`, `metrics_snapshot`, `CounterSnapshot.errors_by_code`, `Engine.__enter__`/`__exit__`, `QueryTrace.timings_ms`/`graph_frontier`.

### 3.5 TypeScript Binding & SDK (`fathomdb-napi`, `src/ts/`)

- `src/rust/crates/fathomdb-napi/src/errors.rs:125,138,213` — remove caller-value `{x}` echo in `checked_ids_napi` (`:138`); emit static message + `payload: { "field": field, "reason": reason }` on `RustEngineError::WriteValidation`, `validate_ffi_string_napi` (`:125`), and `checked_ids_napi` (`:138`).
- `src/rust/crates/fathomdb-napi/src/types.rs:4-11` — add `pub errors_by_code: HashMap<String, i64>` (fallback `serde_json::Value` ONLY if `napi 2.18.4` codegen rejects `HashMap<String, i64>`); use `Vec<i64>` (length `24`) for histogram `buckets` in `HistogramSnapshot`; add `MetricsSnapshot`, `QueryTimings`, `GraphFrontierStats`.
- `src/rust/crates/fathomdb-napi/src/graph_evidence.rs:378-396` — add `timings_ms: Option<QueryTimings>` and `graph_frontier: Option<GraphFrontierStats>` to `QueryTrace`.
- `src/rust/crates/fathomdb-napi/src/engine.rs:1090,1274` — change `drain(&self, timeout_ms: Option<u32>)` (`timeout_ms.unwrap_or(0)`); populate `errors_by_code` in `counters()`; add `pub async fn metrics_snapshot(&self) -> Result<MetricsSnapshot>`; call `subscriber::reject_reentry()?` **synchronously** at `#[napi]` entry before `spawn` (async methods) AND at the start of sync methods; pass `self.inner.dropped_events_counter()` into `subscriber::Attachment::new`.
- `src/rust/crates/fathomdb-napi/src/subscriber.rs` — add `IN_SUBSCRIBER` TLS guard set around `call_listener`, `pub(crate) fn reject_reentry() -> Result<()>`, and increment engine-wide `dropped_events_counter` on drop-on-full (keeping `CAPACITY = 4096`, `droppedRecordsTotal`, and unit tests `:488,495` intact).
- `src/ts/tsconfig.json` — add `"lib": ["ES2022", "ESNext.Disposable"]` for `Symbol.asyncDispose` type support under `typescript@^6.0.3` with zero Node-26-only runtime emission.
- `src/ts/src/errors.ts:13-37,710` — add `export type ErrorCategory = "transient" | "caller" | "capacity" | "fatal";`, `readonly category: ErrorCategory` and `isRetryable(): boolean` on `FathomDbError` + leaf overrides + instance refinements (§4.7); update `WriteValidationError` with `readonly field: string | null = null` and `readonly reason: string = "invalid_write"` (constructor accepts optional `{ field?, reason? }` payload so host throws always carry deterministic static defaults).
- **Host-constructed TS `WriteValidationError` sites:** update `src/ts/src/properties.ts:38,78,84,87`, `src/ts/src/validation.ts:23,27,31,35`, and `src/ts/src/maintenance.ts:51,64` to pass static `{ field, reason }` with zero caller-value echo.
- `src/ts/src/open.ts:505` — add `errorsByCode: Record<string, number>` to `CounterSnapshot`; add `HistogramSnapshot`, `MetricsSnapshot`.
- `src/ts/src/search.ts:896,1156,1220` — add `timingsMs?: QueryTimings` and `graphFrontier?: GraphFrontierStats` to `QueryTrace` interface (`:896`) and pass-through/validation in `mapExplanation` (`:1156,1220`).
- `src/ts/src/binding.ts:359,803,1078,1080` — update `NativeCounterSnapshot`, `NativeQueryTrace`, `drain(timeoutMs?: number): Promise<void>`, and add `metricsSnapshot(): Promise<NativeMetricsSnapshot>`.
- `src/ts/src/instrumentation.ts:45` — add `metricsSnapshot(nativeEngine)`.
- `src/ts/src/core.ts:611,821,923` — update stale `"fixed message \"write validation error\" and data: null"` docstring at `:611`; update `async drain(timeoutMs?: number): Promise<void>` matching `compact(maxPages?: number)` (`:883-893`: reject `null` and non-number/non-integer/out-of-`0..=0xffff_ffff` with `TypeError`/`RangeError`, pass `undefined` cleanly); add `async metricsSnapshot(): Promise<MetricsSnapshot>`; add `async [Symbol.asyncDispose](): Promise<void> { await this.close(); }`.
- `src/ts/src/index.ts` — export `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`, `GraphFrontierStats`, `ErrorCategory`.

### 3.6 Conformance, Governance & Interface Docs

- `src/conformance/governed-operation-parity.json` (`64 -> 65`)
- `src/conformance/governed-surface-allowlist.json` (`107 -> 109`)
- `scripts/governed-surface-pin.json` (Commit 1b; `counts.allowlist: 107 -> 109`, `pinned_at_commit` = Commit 1a SHA)
- `scripts/release/smoke/registry-sdk.rs`
- `dev/interfaces/README.md:11-12` (`64 -> 65` / `107 -> 109`)
- `dev/design/{errors,lifecycle,bindings}.md`
- `dev/interfaces/{rust,rust-sdk,python,typescript,wire}.md` and `dev/interfaces/contracts/errors.md` (each `<= 51,200 B`)
- `src/python/README.md` & `src/ts/README.md`

### 3.7 Complete Existing Test File Inventory (Lockstep Amended-Contract Updates)
>
> Every file below is locked to an old contract explicitly amended by `ADR #110` / `seq-456` — update only the exact amended assertions, never weaken unrelated checks:

- **Engine unit/integration tests (`24` files verified via `rg -l WriteValidation`):**
  1. `src/rust/crates/fathomdb-engine/tests/default_core/bulk_write_opt_in.rs`
  2. `src/rust/crates/fathomdb-engine/tests/default_core/error_taxonomy.rs` (lines `:25,189,292-297,354-357`; keep TC-33 `InvalidArgument` check intact!)
  3. `src/rust/crates/fathomdb-engine/tests/default_core/slice15b_node_validity_write.rs`
  4. `src/rust/crates/fathomdb-engine/tests/default_core/slice20_caller_scope_isolation.rs`
  5. `src/rust/crates/fathomdb-engine/tests/default_core/source_id_writes.rs`
  6. `src/rust/crates/fathomdb-engine/tests/default_slices/slice38_op_collections.rs`
  7. `src/rust/crates/fathomdb-engine/tests/default_slices/slice38_strict_endpoints.rs`
  8. `src/rust/crates/fathomdb-engine/tests/default_slices/slice45_nested_source_projections.rs`
  9. `src/rust/crates/fathomdb-engine/tests/lifecycle_observability.rs`
  10. `src/rust/crates/fathomdb-engine/tests/op_hooks_suite/slice38_properties_and_indexes.rs`
  11. `src/rust/crates/fathomdb-engine/tests/op_hooks_suite/slice38_vector_kinds.rs`
  12. `src/rust/crates/fathomdb-engine/tests/pr_g8_dangling_edges.rs`
  13. `src/rust/crates/fathomdb-engine/tests/slice15d_projection_registry.rs`
  14. `src/rust/crates/fathomdb-engine/tests/slice50_fuzz_regressions.rs`
  15. `src/rust/crates/fathomdb-engine/tests/slice50_query_vector.rs`
  16. `src/rust/crates/fathomdb-engine/tests/slice60_batch_erase_sources.rs`
  17. `src/rust/crates/fathomdb-engine/tests/test_hooks_core/provider_admission.rs`
  18. `src/rust/crates/fathomdb-engine/tests/test_hooks_core/slice20_graph_traversal.rs`
  19. `src/rust/crates/fathomdb-engine/tests/test_hooks_core/slice23_spec_validation_reject.rs`
  20. `src/rust/crates/fathomdb-engine/tests/test_hooks_core/slice30_cuda_error_kinds.rs`
  21. `src/rust/crates/fathomdb-engine/tests/test_hooks_debug/slice21c_vector_role_gate.rs`
  22. `src/rust/crates/fathomdb-engine/tests/test_hooks_projections/tc71_fix1_inert_enrolment_reconcile.rs`
  23. `src/rust/crates/fathomdb-engine/tests/test_hooks_search_eval/f9_importance_ranking.rs`
  24. `src/rust/crates/fathomdb-engine/tests/test_hooks_search_eval/write_boundary_atomicity.rs`
- **Inspector, Facade, SDK & Script Tests:**
  - `src/inspector/tests/integration/vector.rs:591`
  - `src/rust/crates/fathomdb-engine/src/properties.rs:576,973` & `src/rust/crates/fathomdb-engine/src/write_commit.rs:2381`
  - `src/rust/crates/fathomdb/tests/governed_surface.rs:245-249` (`63 -> 68`)
  - `src/rust/crates/fathomdb-sdk/tests/surface.rs` (add signature pins for `Engine::metrics_snapshot`, `Error::category`, `Error::is_retryable`, and the 6 new SDK DTOs/enums)
  - `scripts/tests/test_check_governed_surface_pin.sh:11,148,159,175-284` (`107 -> 109`)
- **Python Tests:**
  - `src/python/tests/test_surface.py:383-404` (`CounterSnapshot` 7 fields incl. `errors_by_code`)
  - `src/python/tests/test_slice130_package_boundary.py:1221-1243` + `src/python/tests/python_surface_additions.json:6026`
  - `src/python/tests/test_exp_obs_explain_parity.py:85-100` & `src/python/tests/test_slice55_wrapper_compat.py:13-14,170-184`
- **TypeScript Tests:**
  - `src/ts/tests/sdk-surface-parity.test.ts:100` (`64/64 -> 65/65`)
  - `src/ts/tests/exp-obs-explain.test.ts:93-108`

---

## 4. Detailed Technical Design

### 4.1 Lock-Free Fixed-Discriminant Counters (`lifecycle.rs`)

```rust
#[repr(usize)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ErrorCodeSlot {
    Maintenance = 0,
    Storage,
    Projection,
    Vector,
    Embedder,
    EmbedderNotConfigured,
    RerankerDevicePolicy,
    CudaPoolExhausted,
    CudaContextLost,
    CudaPrivateBuildRefused,
    EmbedderRequired,
    KindNotVectorIndexed,
    EmbedderDimensionMismatch,
    Scheduler,
    OpStore,
    WriteValidation,
    SchemaValidation,
    Provenance,
    Dependency,
    DependencyClosure,
    Actuation,
    FrozenRead,
    Page,
    ProjectionGeneration,
    Evidence,
    DependencyTrace,
    GraphExpansion,
    // Reserved unconditionally so indices remain invariant across `operator` builds.
    DataPlaneIntegrity,
    Overloaded,
    Closing,
    Extractor,
    Consolidator,
    InvalidFilter,
    InvalidArgument,
    VectorEquivalenceMismatch,
    IllegalTransition,
    NotLifecycleAddressable,
    ErasureIncomplete,
    ProjectionDestructive,
    ScopeViolation,
    ReadOnly,
    Count,
}
```

- **Ownership:** `Engine.counters` is `Arc<lifecycle::Counters>`, shared with `ProjectionRuntimeShared`. Narrow `#[doc(hidden)] pub fn dropped_events_counter(&self) -> Arc<AtomicU64>` lives solely on `fathomdb-engine::Engine` (not `fathomdb-sdk`), keeping `check-sdk-surface-parity.py` clean.
- **Count verified at `HEAD`:** Exactly **`41`** arms in `EngineError::stable_code` (`src/rust/crates/fathomdb-engine/src/errors.rs:760-801`). Unit test asserts `err.stable_code() == ErrorCodeSlot::NAMES[err.error_code_slot() as usize]` across every variant.
- **Hot-path write:** `self.errors_by_code[slot as usize].fetch_add(1, Ordering::Relaxed)` — zero mutexes, zero heap allocations, zero string hashing. All four callers (`write.rs:339`, `search_api.rs:2150`, `actuation.rs:2232,2295`) already hold `&EngineError`.
- **Snapshot pull:** Load `Relaxed` for `0..ErrorCodeSlot::Count`, insert into `BTreeMap<String, u64>` only when `count > 0` (preserves `ac_004a_counter_snapshot_key_set`).
- **Additional always-on `Relaxed` atomics inside `Counters`:**
  - `degradations_by_reason: [AtomicU64; 4]` (`embedder_absent`, `embedder_timeout`, `embedder_overloaded`, `vector_eligibility_degraded`)
  - `soft_fallback_count`, `rerank_fallback_count`, `frozen_read_state_drifted_count`, `projection_commit_failures`, `overloaded_rejections`, `wal_checkpoint_busy_count`, `reader_pool_busy_count`, `cuda_pool_exhausted_count`, `cuda_context_lost_count`, `actuation_idempotent_replay_count`, `dropped_events: Arc<AtomicU64>`, `incremental_vacuum_pages_reclaimed`
  - `erasure_incomplete_by_stage: [AtomicU64; 3]` (`wal_checkpoint`, `telemetry_redaction`, `physical_admission`), incremented once at a centralized helper (never double-counted).
  - Process-global `release_models_calls` and `release_models_busy_rejections` live as `static AtomicU64` in `fathomdb-embedder::module_models`.

### 4.2 Fixed 24-Bucket `[AtomicU64; 24]` Power-of-2 Microsecond Histograms (`telemetry.rs`)

- **Boundaries:** Bucket `0`: `[0, 32) µs`; bucket `i` (`1..=22`): `[32 << (i - 1), 32 << i) µs`; bucket `23`: `>= 134.2 s` overflow catch-all.
- **Branchless index:**

  ```rust
  pub(crate) fn bucket_index_us(us: u64) -> usize {
      if us < 32 { 0 } else { (64 - (us >> 5).leading_zeros() as usize).min(23) }
  }
  ```

- **Struct (`216 B` total per metric: `192 B` buckets + `24 B` summary atomics):**

  ```rust
  pub(crate) struct LatencyHistogram {
      buckets: [AtomicU64; 24],
      count: AtomicU64,
      sum_us: AtomicU64, // fetch_add(us, Ordering::Relaxed) — u64 wraps after >584k CPU-years
      max_us: AtomicU64, // fetch_max(us, Ordering::Relaxed)
  }
  ```

- **Recorded histograms:** `write_commit` (reuses `started` at `write.rs:323` and `admitted_started` at `actuation.rs:2259`), `writer_lock_wait`, `embed_dispatch_wait` (reuses `now = Instant::now()` at `embed_dispatch/core.rs:486`), `reader_pool_wait`.
- **Snapshot DTO (`HistogramSnapshot`):** `{ count: u64, sum_us: u64, max_us: u64, buckets: [u64; 24] }` (Python `list[int]` len `24`; TS `Vec<i64>` -> `number[]` len `24`), plus pure `percentile_upper_us(p: f64)` helper.

### 4.3 `tracing = "0.1"` Instrumentation & Gating Rule

- Reuse `tracing = "0.1"` (`src/rust/crates/fathomdb-engine/Cargo.toml:27`); keep existing `wal_runtime.rs:1029-1065` `tracing::debug!` untouched.
- Instrument outer lifecycle boundaries only (`fathomdb::write`, `fathomdb::search`, `fathomdb::projection`, `fathomdb::wal_checkpoint`, `fathomdb::erasure`) — zero per-hit/per-row spans and zero query text / body / `logical_id` / `source_id` fields.
- **Gating rule:** Decided strictly by the isolated `B-spans-only` cell in §6.3: keep default-on only if unsubscribed `B-spans-only` vs. `A-off` is within the declared noise floor AND subscribed `B-on` vs. `A-off` stays `< 2%` p99; otherwise gate new spans behind `#[cfg(feature = "tracing-spans")]`.

### 4.4 Pull-First `Engine::metrics_snapshot()` & SQLite-Lock-Free `Engine::status()`

- **`Engine::status()` (`status.rs:59-73`)** remains strictly non-SQLite (`lstat("-wal")` only; never enters `maintenance_admission` or acquires SQLite locks). It is the guaranteed liveness probe during `ErasureMaintenance`.
- **`Engine::metrics_snapshot(&self) -> Result<MetricsSnapshot, EngineError>`** (locked semantics, zero open checkpoints):
  1. Call `self.ensure_open()?` — fails closed with `Closing` when closed and with `MaintenanceBusy` during an exclusive `ErasureMaintenance` window.
  2. Call `let status = self.status()?;` (reuses `stat_wal_sidecar` verbatim — zero duplication).
  3. **Scoped vs. Unscoped `D01` nondisclosure (`dev/interfaces/contracts/errors.md:87-89`):**
     - **Unscoped caller (`self.scope_policy().is_unscoped()`, `scope.rs:414-415`):** Dispatch `ReaderRequest::MetricsSnapshot` (`reader_pool.rs:206`) on a deferred RO transaction (works on `Engine::open_readonly`, never acquires writer lock) reusing `day2_ops::read_page_stats(conn)` (`day2_ops.rs:258`), `PRAGMA page_size`, `projection_cursor` / `write_cursor` (`projection_lag_rows = write_cursor.saturating_sub(projection_cursor)`), and bounded `owed_physical_erasures_count`; set `storage_gauges_available = true`.
     - **Scoped/restricted caller (`!is_unscoped()`):** Do **not** expose cross-scope global DB metadata. Set `storage_gauges_available = false` and `db_bytes = None`, `page_count = None`, `freelist_count = None`, `page_size = None`, `fragmentation_ratio = None`, `projection_lag_rows = None`, `owed_physical_erasures_count = None` (still returning `status`, `counters`, engine-level histograms, and non-disclosing runtime metadata).
  4. Non-SQLite fields (always populated, zero CUDA calls on pull):
     - `status: EngineStatus`, `counters: CounterSnapshot` (7 fields incl. `errors_by_code`).
     - Extended always-on counters listed in §4.1 (`release_models_calls` / `release_models_busy_rejections` from `fathomdb-embedder::module_models`).
     - 4 `HistogramSnapshot` fields (`write_commit`, `writer_lock_wait`, `embed_dispatch_wait`, `reader_pool_wait`).
     - `projection_queue_depth`, `embed_dispatch_queue_depth`, `embed_dispatch_active` (from `DispatchAccounting::snapshot()`).
     - `mean_device: ModelDeviceState` (from `Engine.mean_device`, initialized from open-time `report.embedder_device_resolution` (`open.rs:2468` RW; `open.rs:3161,3345,3360` RO)), `cls_device: ModelDeviceState` & `reranker_device: ModelDeviceState` (from `module_models::model_runtime_snapshot()`), `models_loaded_bitmap: u8` (`bit 0 = mean`, `bit 1 = cls`, `bit 2 = reranker`).
     - `tegra_pool_used_bytes: Option<u64>`, `tegra_pool_reserved_bytes: Option<u64>` (cached atomics written only when Tegra pool allocates/updates; `None` when non-Tegra, feature off, or not sampled).
  5. Strictly non-perturbing (`AC-004c`): pulling a snapshot never increments any counter or histogram.

### 4.5 Opt-In `QueryTrace.timings_ms` & `GraphFrontierStats`

- `src/search/` and `src/search.rs` have **0** `Instant::now()` calls today; `search_api.rs:2119` and `write.rs:323` already call `Instant::now()` for `AC-008` `detect_slow`.
- Slice `30` adds **zero** new `Instant::now()` calls on `explain = false`. `StageClock { active: bool }` (`active = explain || profiling_enabled || sample_hit`) gates all per-stage marks (`embed_wait_ms`, `embed_compute_ms`, `fts_node_ms`, `fts_edge_ms`, `vec_phase1_bit_ms`, `vec_phase2_f32_ms`, `graph_arm_ms`, `fusion_ms`, `rerank_ms`, `snapshot_wait_ms`, `total_tx_ms`).
- `SubscriberRegistry` gains `subscriber_count: AtomicUsize` (incremented in `attach` and `attach_persistent` before returning; decremented in `detach` after `retain`), allowing `search_api.rs:2119` to skip its outer `Instant::now()` when `subscriber_count == 0 && !profiling_enabled` while preserving `AC-008` whenever a subscriber is attached.
- `QueryTrace` adds `pub timings_ms: Option<QueryTimings>` and `pub graph_frontier: Option<GraphFrontierStats>` (`Some(stats)` when `explain && use_graph_arm`, reusing `search/graph_arm.rs:739`).

### 4.6 Non-Blocking Bounded Push Channels (`ADR #58`, `#89` Preserved)

- **Rust (`lifecycle.rs`):** `BoundedChannelSubscriber` wraps `mpsc::sync_channel::<SubscriberMessage>(4096)` (`try_send` drop-on-full incrementing local `dropped` and shared `Counters::dropped_events` via `fetch_add(1, Ordering::Relaxed)`), with `maintenance_admission::Callback::enter()` preventing re-entrant maintenance deadlocks.
- **Python (`fathomdb-py/src/logging_subscriber.rs`):** Keeps existing `sync_channel(4096)` + `IN_LOGGER` TLS `reject_reentry()`, plus increments `engine.dropped_events_counter()` on `TrySendError::Full`.
- **TypeScript (`fathomdb-napi/src/subscriber.rs`):** Adds `IN_SUBSCRIBER` TLS guard + `pub(crate) fn reject_reentry() -> Result<()>`, invoked **synchronously** at `#[napi]` entry before `spawn` (async methods) AND at the start of sync methods, and increments `engine.dropped_events_counter()` on drop-on-full (`CAPACITY = 4096`, `droppedRecordsTotal`, and unit tests `:488,495` preserved).

### 4.7 `Error::category()` & `Error::is_retryable()` (Locked — Zero Open Checkpoints)

- Rust (`fathomdb-sdk/src/error.rs`): `pub enum ErrorCategory { Transient, Caller, Capacity, Fatal }`
- Python (`fathomdb/errors.py`): `class ErrorCategory(str, Enum): TRANSIENT = "transient"; CALLER = "caller"; CAPACITY = "capacity"; FATAL = "fatal"`
- TypeScript (`src/ts/src/errors.ts`): `export type ErrorCategory = "transient" | "caller" | "capacity" | "fatal";`
- `is_retryable()` iff `category` is `Transient` or `Capacity`.

**Class-level `ErrorKind::category()` defaults (all `50` classes in `fathomdb-sdk/src/error.rs:424-475`: `2 + 3 + 29 + 16 = 50`):**

| Category | `is_retryable()` | Shared `ErrorKind` Classes |
| --- | --- | --- |
| **`Capacity`** (2) | `true` | `Overloaded`, `CudaPoolExhausted` |
| **`Transient`** (3) | `true` | `DatabaseLocked`, `ErasureIncomplete` (default; refined below), `Scheduler` |
| **`Caller`** (29) | `false` | `RuntimeConfiguration`, `KindNotVectorIndexed`, `EmbedDevicePolicy`, `RerankerDevicePolicy`, `EmbedderNotConfigured`, `EmbedderRequired`, `OpStore`, `WriteValidation`, `SchemaValidation`, `Provenance`, `Dependency`, `DependencyClosure`, `Actuation`, `DatabaseNotFound`, `EmbedderIdentityMismatch`, `EmbedderDimensionMismatch`, `InvalidFilter`, `FrozenRead` (refined below), `Evidence`, `Page`, `DependencyTrace`, `GraphExpansion`, `InvalidArgument`, `IllegalTransition`, `NotLifecycleAddressable`, `Maintenance` (refined below), `ProjectionDestructive`, `ScopeViolation`, `ReadOnly` |
| **`Fatal`** (16) | `false` | `Engine` (also covers `#[cfg(feature = "operator")] EngineError::DataPlaneIntegrity`), `Storage` (fail-closed — `EngineError::Storage` drops the SQLite extended code per `lifecycle.rs:398-402`), `Projection`, `ProjectionGeneration`, `Vector`, `Embedder` (note: `RuntimeEmbedderError::Timeout` currently collapses into `EmbedderError` and therefore classifies as `Fatal` until separated in a future ADR), `Closing`, `Corruption`, `IncompatibleSchemaVersion`, `Migration`, `Extractor`, `Consolidator`, `VectorEquivalenceMismatch`, `VectorVerification`, `CudaContextLost`, `CudaPrivateBuildRefused` |

**Locked instance-level `Error::category()` / `is_retryable()` refinements (identical across Rust, Python, and TS):**

- **`FrozenRead`:** `reason == "state_drifted"` (`FrozenReadErrorReason::StateDrifted`) -> `Transient` (`retryable = true`); all other reasons or absent reason -> `Caller` (`retryable = false`).
- **`Maintenance`:** `reason == "maintenance_busy"` (`MaintenanceError::MaintenanceBusy`) -> `Transient` (`retryable = true`); `reason == "capacity"` (`MaintenanceError::Capacity`) -> `Capacity` (`retryable = true`); all other reasons or absent reason -> `Caller` (`retryable = false`).
- **`ErasureIncomplete`:** `stage == "wal_checkpoint"` or `stage == "telemetry_redaction"` -> `Transient` (`retryable = true`); `stage == "physical_admission"` -> `Caller` (`retryable = false`); unknown/absent stage -> fail-closed `Caller` (`retryable = false`).

### 4.8 Static-Only Zero-Echo `WriteValidationError` (Complete Site Matrix)

```rust
EngineError::WriteValidation {
    field: Option<&'static str>,
    reason: &'static str,
}
```

- **Zero caller data echoed:** Both `field` and `reason` are `&'static str` literals; `Display` renders `"write validation error: {field}: {reason}"` (when `Some`) or `"write validation error: {reason}"` (when `None`).
- **Complete production `(field, reason)` map:**

| Source Site(s) | `field` | `reason` |
| --- | --- | --- |
| `write_validation.rs:23` | `Some("admin_schema.kind")` | `"kind_mismatch"` |
| `write_validation.rs:125` | `Some("kind")` / `Some("body")` (split check) | `"empty_or_whitespace"` |
| `write_validation.rs:129,188` & `properties.rs:222,251,255,258,280` | `Some("properties")` | `"invalid_property_map"` / `"invalid_property_key"` / `"invalid_property_value"` |
| `write_validation.rs:163` | `Some("valid_from")` | `"inverted_validity_window"` |
| `write_validation.rs:175,198` | `Some("logical_id")` | `"empty"` / `"contains_record_separator"` |
| `write_validation.rs:184` | `Some("kind")` / `Some("from")` / `Some("to")` (split check) | `"empty_or_whitespace"` |
| `write_validation.rs:193` | `Some("from")` / `Some("to")` | `"contains_record_separator"` |
| `write_validation.rs:230` | `Some("admin_schema.kind")` | `"kind_mismatch"` |
| `write_validation.rs:236` | `Some("collection")` / `Some("record_key")` | `"empty_or_whitespace"` |
| `write_validation.rs:267` | `Some("collection")` / `Some("record_key")` | `"invalid_latest_state_actuation"` |
| `write_commit.rs:1747,1988` | `Some("edges")` | `"dangling_endpoint"` |
| `write.rs:266` / `write.rs:532` | `Some("batch")` / `Some("source_id")` | `"invalid_write_option"` / `"invalid_source_id"` |
| `identity.rs:251` | `Some("source_id")` | `"invalid_source_id"` |
| `provenance.rs:263` | `Some("provenance")` | `"invalid_provenance"` |
| `projection_registry.rs:873,952,2016,2100,2105,2114` | `Some("projections")` | `"invalid_projection_spec"` / `"edge_role_unsupported"` |
| `dependency_trace.rs:1602,1609` | `Some("cursor")` | `"invalid_cursor"` |
| `erasure.rs:1533,2620` & `erasure_queue.rs:165` | `Some("source_id")` / `Some("selector")` | `"invalid_erasure_selector"` |
| `search_api.rs:245,436,500,981,1160,1882,1943,2027,2051` & `search/fusion_stage.rs:376` | `Some("query")` | `"empty_or_whitespace"` |
| `rerank.rs:271` & `rerank/observed.rs:472` | `Some("passages")` / `Some("ce_output")` | `"invalid_output"` |
| `fathomdb-napi/src/errors.rs:125,138` | `None` / `Some("ids")` | `"invalid_ffi_string"` / `"negative_id"` (zero `{x}` echo!) |
| `fathomdb-py/src/{write,embedding,ffi,maintenance,projection,types,engine}.rs` | Static field name or `None` | Static constraint token (via `write_validation_py_err`) |
| `src/ts/src/{properties,validation,maintenance}.ts` | Static field name or `null` | Static constraint token (zero caller echo) |

### 4.9 SDK Resource-Management Polish (Locked)

1. **`src/python/fathomdb/py.typed`:** Empty 0-byte PEP 561 marker packaged by maturin (`src/python/pyproject.toml:59-64`).
2. **Python `Engine.__enter__` / `__exit__`:** Forward ref `"Engine"` (py310 compatible). Sequential double-`close()` is already idempotent (`Ok(())`); in-callback `close()` fails closed and must **not** be swallowed by `__exit__`. Add dedicated tests for normal exit, exception propagation, manual double-`close()`, and in-callback `close()` refusal.
3. **TypeScript `Engine[Symbol.asyncDispose]()`:** Requires `"lib": ["ES2022", "ESNext.Disposable"]` in `src/ts/tsconfig.json`; delegates to `await this.close()`.
4. **TypeScript `drain(timeoutMs?: number)`:** Matches `compact(maxPages?: number)` (`src/ts/src/core.ts:883-893`): omitted/`undefined` forwards `undefined` -> Rust `Option<u32>::None` -> `0` ms; `null`, non-number, non-integer, negative, or `> 0xffff_ffff` throws `TypeError` / `RangeError`.

---

## 5. Prerequisites Discovered During Planning

1. **Slice `10` & `20` land first:** Rebase/reconcile onto post-Slice-`20` `dev/0.8.39` before TDD RED.
2. **Existing `Instant::now()` (`search_api.rs:2119`, `write.rs:323`):** Zero new clock reads on `explain = false` inside `src/search/` and `src/search.rs`; gate `search_api.rs:2119` on `subscriber_count.load(Relaxed) > 0 || profiling_enabled.load(Relaxed)` preserving `AC-008`.
3. **TypeScript `tsconfig.json` `lib` gap:** Add `"lib": ["ES2022", "ESNext.Disposable"]` so `Symbol.asyncDispose` typechecks cleanly under `typescript@^6.0.3`.
4. **Python 3.10 target (`pyproject.toml:19,124`):** Use `"Engine"` string forward ref, not `typing.Self`.
5. **Pre-existing `WriteValidation` tests (`25` Rust test files + `properties.rs`/`write_commit.rs`):** Full inventory locked in §3.7.

---

## 6. TDD RED -> GREEN Test & Matched Latency Regression Gate Plan

### 6.1 TDD Commit Order (Strict Two-Commit Pin Sequence)

1. **Commit 1a — Governed Surface & Docs:** Update `governed-operation-parity.json` (`64 -> 65`), `governed-surface-allowlist.json` (`107 -> 109`), `dev/interfaces/README.md:11-12`, `dev/design/{errors,lifecycle,bindings}.md`, and `dev/interfaces/*`.
2. **Commit 1b — Governed Surface Pin:** Recompute `pinned_at_commit` (= Commit 1a full SHA), `git_blob_sha1`, and `sha256`; update `scripts/governed-surface-pin.json` (`counts.allowlist = 109`) and `scripts/tests/test_check_governed_surface_pin.sh:11,148,159,175-284`.
3. **Commit 2 — Engine Lock-Free Counters, Histograms, `tracing`, `metrics_snapshot()` (RED -> GREEN):** `lifecycle_observability.rs`, `proptest` on `LatencyHistogram`, `status()` lock-free during `ErasureMaintenance` + held writer lock, `metrics_snapshot()` `D01` redaction + `open_readonly` + `MaintenanceBusy`, `BoundedChannelSubscriber` drop-on-full (`delivered + dropped_events == sent`) + re-entry deadlock refusal, all real counter triggers (incl. `actuation.rs:2227,2257`, `day2_ops.rs:601`, `projection_worker.rs:550,739`, `erasure_incomplete_by_stage`), `fathomdb-embedder` cached `tegra_pool` & `cls`/`reranker` accessors.
4. **Commit 3 — `QueryTrace.timings_ms`, `GraphFrontierStats`, `WriteValidationError`, `ErrorCategory` (RED -> GREEN):** All `24` engine test files + `src/inspector/tests/integration/vector.rs:591`, `fathomdb-sdk/tests/error_classification.rs` (`50` classes + `FrozenRead`/`Maintenance`/`ErasureIncomplete` refinements), `fathomdb-sdk/tests/surface.rs`, `fathomdb/tests/governed_surface.rs` (`63 -> 68`), `exp_obs_explain.rs`.
5. **Commit 4 — Python & TypeScript Bindings, `errors_by_code` Parity & SDK Polish (RED -> GREEN):** Python (`test_surface.py`, `test_slice130_package_boundary.py`, `python_surface_additions.json`, `test_exp_obs_explain_parity.py`, `test_slice55_wrapper_compat.py`, `test_slice30_observability.py`, `py.typed`), TypeScript (`sdk-surface-parity.test.ts`, `exp-obs-explain.test.ts`, `slice30-observability.test.ts`, `Symbol.asyncDispose`, `drain()`/`drain(undefined)`/`drain(null)`/`drain(-1)`, sync `reject_reentry()`), and `scripts/release/smoke/registry-sdk.rs`.

### 6.2 Leak, Lock-Free & Zero-Clock Verification Matrix

- **FD / thread / channel leak checks (Linux-guarded):** On `sys.platform == "linux"` (Python) / `process.platform === "linux"` (TS), open/write/search/subscribe/close `Engine` across `100` iterations using `with Engine.open(...)` / `await using engine = await Engine.open(...)`; assert `/proc/self/fd` delta `<= 0` and thread count delta `== 0`.
- **SQLite-lock-free `Engine::status()` check:** Acquire active `ErasureMaintenance` (and separately hold writer mutex via test hook), call `engine.status()` with `< 250 ms` deadline, assert `Ok(EngineStatus)` with exact `wal_bytes`.
- **Subscriber saturation & synchronous re-entry refusal:** Fill the `4,096`-slot channel with a blocked consumer, send `10,000` events, verify bounded latency and exact **`delivered + dropped_events == sent`** (after draining the consumer). Verify re-entrant `engine.search()` / `engine.metrics_snapshot()` inside Python `logging.Handler`, TS callback, and Rust `BoundedChannelSubscriber` refuses immediately without deadlock.
- **Zero-clock off-path check:** `rg -n 'Instant::now\(' src/rust/crates/fathomdb-engine/src/search/ src/rust/crates/fathomdb-engine/src/search.rs` returns `0` matches; explain-off queries return `explanation is None` (zero `timings_ms` / `graph_frontier` allocated).
- **Installed & built-wheel `py.typed` proof:** After `bash scripts/setup-python-owned.sh --provision`, run the runnable check below (using the receipt JSON emitted by `setup-python-owned.sh` to verify both the installed package and the exact `.whl` zip):

  ```bash
  .venv/bin/python -c "import importlib.resources as r; assert r.files('fathomdb').joinpath('py.typed').is_file()"
  .venv/bin/python -c "import json, zipfile; w = json.load(open('.cache/agent/python-native.json'))['wheel']; assert 'fathomdb/py.typed' in zipfile.ZipFile(w).namelist()"
  ```

### 6.3 Executable Interleaved `--release` Latency Regression Gate (`AC-072`, `AC-076`, `SCALE-02`)

Follow `dev/agent-memory/execution-and-review-traps.md` (paired interleaved runs on committed clean SHAs — zero paid API spend; `SCALE-02` uses local embedder):

1. **Isolated binaries built with identical `--release` flags (separate `CARGO_TARGET_DIR`):**
   - `A-off`: committed post-Slice-`20` `dev/0.8.39` baseline.
   - `B-spans-only`: Slice `30` candidate with default-on `tracing` spans active vs. `--features tracing-spans` disabled (isolating span overhead from counters/sampling!).
   - `B-on`: Slice `30` candidate with counters + `tracing` subscriber attached + deterministic sampling active.
2. **Exact benchmark invocations:**
   - **`AC-076` (10k text-only query latency; `tests/perf_gates.rs:280,289,672`):**
     `AGENT_LONG=1 AC012_CORPUS_N=10000 cargo test --release -p fathomdb-engine --test perf_gates --features test-hooks ac_012_text_query_latency_on_fts5_path -- --exact --nocapture`
     *(Without `AGENT_LONG=1`, `perf_gates.rs:673-675` returns early; `ac012_corpus_n()` at `perf_gates.rs:334-336` reads `AC012_CORPUS_N`, defaulting to `100_000` when unset.)*
   - **`AC-072` (10k hybrid search latency; 10-arg clean-worktree prebuilt binary runner `scripts/perf-experiments/run-slice80-ac072-cell.sh`):**
     `bash scripts/perf-experiments/run-slice80-ac072-cell.sh <WORKTREE> <BINARY> <RAW_LOG> <SOURCE_SHA> <BINARY_SHA256> <INPUT_SHA256> acceptance 10000 <RUNNER_SHA256> <SCANNER_SHA256>` (writing `<RAW_LOG>` outside the repo).
   - **`SCALE-02` (5 serial independent reps per `experiments/scale_02.py:321`, zero paid spend):**
     `.venv/bin/python -m experiments.scale_02 run-point <CONFIG> <POINT> <OUTPUT_ROOT> --record-base-dir <BASE_DIR>` (writing `<OUTPUT_ROOT>` outside the repo; `<CONFIG>` must carry `"approval": {"state": "approved", "approved_by": "...", "approved_at": "..."}` per `experiments/scale_02.py:200-212,1531`).
3. **Interleaved schedule & quantitative thresholds:**
   - Run `A-off, B-spans-only, B-spans-only, A-off` (minimum `3` pairs for `AC-076`/`AC-072`, `5` serial reps for `SCALE-02`), then `A-off, B-on, B-on, A-off`.
   - **Declared noise floor:** `max(0.5 ms, 2 * MAD(A-off))` bounded by `<= 1.0%` relative delta across paired `A-off` repeats.
   - **`B-spans-only` vs `A-off` (off-path gate):** paired median p50/p99 regression **`<= 0%` above declared noise floor (`max(0.5 ms, 2 * MAD(A-off))` and `<= 1.0%`)**. If exceeded, move new spans behind `#[cfg(feature = "tracing-spans")]` and re-run the paired matrix.
   - **`B-on` vs `A-off` (on-path gate):** paired median **`p99 < +2.0%`** overhead ceiling on interactive queries.

### 6.4 Per-Slice Verification Commands

```bash
# Governed surface & module boundaries
python3 scripts/check-sdk-surface-parity.py
bash scripts/check-governed-surface-pin.sh
bash scripts/check-release-smoke-sdk-compile.sh
bash scripts/check-module-boundaries.sh
python3 scripts/check-test-target-coverage.py
bash scripts/tests/test_check_governed_surface_pin.sh

# Rust compile & isolated tests (incl. inspector)
cargo check --workspace --all-targets --all-features
cargo nextest run -p fathomdb-engine -p fathomdb-sdk -p fathomdb -p fathomdb-cli -p fathomdb-py -p fathomdb-napi -p fathomdb-inspector
bash scripts/check-low-core-concurrency.sh

# Python (owned wheel, never editable/borrowed venv)
bash scripts/setup-python-owned.sh --provision
.venv/bin/python -c "import importlib.resources as r; assert r.files('fathomdb').joinpath('py.typed').is_file()"
.venv/bin/pytest src/python/tests/test_surface.py src/python/tests/test_slice130_package_boundary.py src/python/tests/test_exp_obs_explain_parity.py src/python/tests/test_slice55_wrapper_compat.py src/python/tests/test_slice30_observability.py

# TypeScript
cd src/ts && npm run build:debug && npm run typecheck && npm test

# Scoped Markdown & interface checks
bash scripts/agent-lint-md.sh
```

> **Note:** Check `git diff Cargo.toml Cargo.lock` explicitly to prove zero new crates were added. Record raw exit codes, receipt/benchmark paths + checksums (stored outside the repo), and the independent `TIER_DEEP` adversarial diff review verdict in `dev/plans/0.8.39/slice-30/status.md` before closing Slice `30`.
