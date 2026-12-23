---
title: Low-Latency Observability Design Note
status: ACTIVE
date: 2026-12-23
target_release: 0.8.39
owner: dev/design/low-latency-observability.md
desc: Architecture, zero-overhead hot-path guardrails, Rust/SQLite instrumentation primitives, and FathomDB-specific high-signal metrics for the 0.8.39 low-latency observability, error ergonomics, and SDK polish release (ADR #110, seq-456).
---

# Low-Latency Observability Design Note

**Status:** `ACTIVE` — promoted for FathomDB `0.8.39` Slice `30` under HITL Gate 1 ruling `seq-456` and [`ADR-0.8.39-low-latency-observability-and-error-ergonomics.md`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md) (`#110`), covering Observability, Error Ergonomics, and SDK Polish (Domains 8 and 9 of the production readiness rubric).

**Relationship to Existing Authority:** Extends the `0.6.0` observability boundaries in `dev/design/lifecycle.md` (response-cycle phases, structured host-routed diagnostics, and pull/opt-in telemetry) without altering locked `REQ-001..REQ-007` or `AC-001..AC-009` contracts. Incorporates the Python non-blocking logger delivery model from `dev/adr/ADR-0.8.27-python-subscriber-delivery.md` and the deferred `QueryTrace` stage timings (`Q3`) noted in `fathomdb-engine/src/search_types.rs`.

---

## 1. Design Goal & Core Constraint

Embedded databases share the host application's process, CPU cache, allocator, and tail-latency budget. Heavyweight telemetry (unconditional `Instant::now()` calls, per-query string formatting, synchronous log callbacks, global mutexes, or mandatory OTel exporters) turns observability into a p99 latency regression.

**Prime Invariant:** Observability in FathomDB MUST be **structurally zero-overhead when disabled** and **strictly bounded when enabled**, verified by matched before/after latency gates (`AC-072`, `AC-076`, `SCALE-02`) before any release candidate is accepted.

---

## 2. Ecosystem Primitives vs. "Plugins"

There is no SQLite "observability plugin" suited for an embedded Rust retrieval engine. The right stack combines native Rust primitives, existing SQLite C hooks, and optional host-integrated exporters:

| Layer | Recommended Primitive | Hot-Path Cost When Off | Role in FathomDB |
| :--- | :--- | :--- | :--- |
| **Always-on counters** | `std::sync::atomic::AtomicU64` (`Ordering::Relaxed`) | ~1 ns (cache-line local) | Core counts (`queries`, `writes`, `errors_by_code`, degradations, fallbacks, rejections, checkpoint busy counts). |
| **Bounded latency histograms** | Lock-free fixed 24-bucket `[AtomicU64; 24]` power-of-2 microsecond array (`ADR #110`) | 0 ns when disabled; ~5–15 ns when sampled/enabled | Compact p50/p95/p99 distributions for write commits, embedder queue wait, and reader pool wait without unbounded memory or extra crates. |
| **Structured spans & logs** | Rust `tracing = "0.1"` (already in `fathomdb-engine/Cargo.toml:27`) with static callsite interest caching | ~1–2 ns branch when no subscriber attached | Optional structured spans inside `fathomdb-engine` / `fathomdb-sdk` / `fathomdb-cli`; host apps bridge to `tracing-opentelemetry` or `tracing-subscriber` out-of-band. |
| **Metrics export bridge** | Optional Cargo feature bridging pull snapshots to `metrics` facade / Prometheus / OTel | 0 bytes / 0 cycles unless feature enabled | Keeps core `fathomdb-engine` free of network/exporter dependencies (`AC-037` zero-egress invariant preserved). |
| **SQLite statement profiling** | `sqlite3_trace_v2` / `Subscriber::on_profile` & `on_slow_statement` (already wired) | 0 ns (callback unregistered until `set_profiling(true)`) | Deep per-statement SQL diagnostics on demand only; never registered by default. |
| **Push event delivery** | Bounded non-blocking `mpsc::sync_channel` (`try_send` drop-on-full + `dropped_events` counter) | 0 ns when no subscriber attached | Extends the 4,096-slot non-blocking adapter proven in `fathomdb-py/src/logging_subscriber.rs` across Rust, Python, and TypeScript so slow sinks can never back-pressure readers or the single writer. |

---

## 3. Six Hot-Path Latency Guardrails

Every observability change in the dedicated release MUST satisfy all six engineering guardrails:

1. **No unconditional clock reads on ordinary queries:** Never invoke `Instant::now()` on the search/read hot path unless `explain = true`, `profiling_enabled.load(Relaxed)` is `true`, or deterministic sampling (`query_seq % sample_rate == 0`) triggers.
2. **Zero hot-path heap allocations or string formatting:** Never construct `String`, `format!(...)`, `Vec`, or `HashMap` entries on normal execution paths. Index counters by fixed enum discriminants (`ErrorKind`, `ArmKind`, `DegradationCode`) backed by fixed-size `[AtomicU64; N]` arrays; materialize maps/names only when a caller pulls a snapshot.
3. **Pull-first snapshot architecture:** Keep `Engine::status()` strictly SQLite-lock-free (`status.rs:54-55`, `lstat("-wal")` only), and compose its fields into governed `Engine::metrics_snapshot()` (plus existing `Engine::counters()`), reading `Relaxed` atomics, 24-bucket histograms, and cheap on-demand SQLite PRAGMAs (`page_count`, `freelist_count`) strictly when the operator polls — costing **0 ns** during application queries and guaranteeing identical structure across Rust, Python, and TypeScript.
4. **Drop-on-full push channels (never block engine threads):** Slow-statement alerts, stress-failure callbacks, and subscriber events MUST use bounded non-blocking queues (`try_send`) with an explicit `dropped_events` counter and re-entry refusal (preventing subscriber callbacks from deadlocking by re-entering the `Engine`).
5. **Compile-time / opt-in exporter isolation:** Zero OTel/Prometheus/HTTP SDK dependencies in default builds; any exporter integration lives behind an opt-in Cargo feature or host-side adapter so FathomDB's no-listen (`AC-036`) and no-egress (`AC-037`) security invariants remain intact.
6. **Matched latency regression gate:** Qualification requires paired before/after benchmarks on `AC-072`, `AC-076`, and `SCALE-02`:
   - Observability **off** (default): **0% measurable p50/p99 regression** (within noise floor).
   - Observability **on** (counters + sampling/subscriber active): **< 2% p99 overhead ceiling** on interactive queries.

---

## 4. Most Meaningful Observability Signals for FathomDB

Metrics are prioritized around FathomDB's actual operational failure modes and latency drivers rather than generic SQL boilerplate:

### 4.1 Hybrid Retrieval Stage Breakdown (Opt-in via `explain = true` or Slow-Query Sample)

Populate the deferred `timings_ms` leaf in `QueryTrace` (`fathomdb-engine/src/search_types.rs`) and surface `GraphFrontierStats` on `Explanation`:

- `embed_wait_ms` & `embed_compute_ms` — separates embedder queue contention from inference time.
- `fts_node_ms` & `fts_edge_ms` — exposes lexical rank-stream vs. full-sort fallback regressions.
- `vec_phase1_bit_ms` & `vec_phase2_f32_ms` — tracks Path A packed-BLOB SIMD linear-scan scaling as corpus grows.
- `graph_arm_ms` / `graph_expand_ms` + `GraphFrontierStats` (seeds, hops reached, edges visited, work units consumed, cap hit).
- `fusion_ms` & `rerank_ms` — isolates RRF and cross-encoder TinyBERT cost.
- **CE score distribution & raw logits (`O8`, landed in `0.8.37` Slice 20 under `ADR #106`; remaining `QueryTrace` stage timings deferred to `0.8.39`):** per-hit raw un-sigmoided CE logits and rerank-pool summary statistics (`CeObservations`) shipped in `0.8.37`; `0.8.39` focuses on the remaining `QueryTrace` stage `timings_ms` and `GraphFrontierStats`.
- `total_tx_ms` & `snapshot_wait_ms` — measures reader-pool handoff and SQLite snapshot duration.

### 4.2 Retrieval Quality & Silent Degradation Counters (Always-On `Relaxed` Atomics)

- `degradations_by_reason` (`EmbedderAbsent`, `EmbedderTimeout`, `EmbedderOverloaded`, `VectorEligibilityDegraded`) — catches silent degradation from hybrid to text-only before users notice recall drops.
- `soft_fallback_count` & `rerank_fallback_count` — tracks fallback frequency in production.
- `frozen_read_state_drifted_count` — quantifies write contention invalidating frozen read/pagination tokens.

### 4.3 Async Projection Lag & Dispatch Backpressure (Always-On Atomics + Pull Gauge)

- `projection_lag_rows` (`write_cursor - projection_cursor`) — direct measure of vector freshness lag.
- `projection_queue_depth` & `projection_commit_failures` — detects projection worker stalls or `SQLITE_BUSY` retries.
- `embed_dispatch_queue_depth`, `embed_dispatch_wait_ms` (bucketed histogram), and `overloaded_rejections` — detects embedder pool saturation.

### 4.4 Storage, WAL & Disk Reclamation Health (On-Demand Pull Gauge)

- `db_bytes`, `wal_bytes`, `page_count`, `freelist_count`, and derived `fragmentation_ratio` — early warning for WAL checkpoint starvation and churn bloat.
- `wal_checkpoint_busy_count` — detects reader pinning blocking checkpoints or erasures.
- `incremental_vacuum_pages_reclaimed` — verifies online compaction effectiveness (`PR-05`).

### 4.5 Write, Concurrency & Error Semantics (Always-On Atomics + SDK Parity)

- `write_commit_ms` (bucketed histogram) & `writer_lock_wait_ms` — surfaces single-writer saturation.
- `reader_pool_busy_count` — detects exhaustion of the 8-worker reader pool.
- **`errors_by_code` full 3-SDK parity:** Restore `errors_by_code` in Python (`fathomdb-py`) and TypeScript (`fathomdb-napi`) `CounterSnapshot` bindings so all three SDKs match Rust.
- **Error ergonomics companion items (bundled in the same D8/D9 release):**
  - Programmatic `Error::is_retryable()` / `Error::category()` (`Transient`, `Caller`, `Capacity`, `Fatal`) across Rust SDK, Python, and TypeScript.
  - Structured field/constraint diagnostics on `WriteValidationError` (replacing the current message-less unit variant while respecting foreign-cause sanitization).

### 4.6 Embedded Model & GPU Lifecycle (State Gauges + Counters)

- Active runtime device per model (`mean`, `cls`, `reranker`: `cpu` | `cuda:N` | `unloaded`).
- `models_loaded` bitmap and `release_models_calls` / `release_models_busy_rejections`.
- `tegra_pool_used_bytes` / `tegra_pool_reserved_bytes`, `cuda_pool_exhausted_count`, and `cuda_context_lost_count` — critical for Jetson Orin and shared-GPU hosts.

### 4.7 Physical Erasure & Governance Hygiene (Counters + Pull Gauge)

- `owed_physical_erasures_count` (closures, root debt, FTS sanitation debt, pending telemetry redactions).
- `erasure_incomplete_count` (broken down by stage: `wal_checkpoint` vs. `telemetry_redaction`).
- `actuation_idempotent_replay_count` — tracks retry/idempotency behavior under caller restarts.

---

## 5. Resolved Design Decisions (`ADR #110`, `seq-456`)

All four pre-planning open questions are resolved by [`ADR-0.8.39-low-latency-observability-and-error-ergonomics.md`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md) (`#110`, HITL Gate 1 `seq-456`, 2026-12-23):

1. **Release placement — Resolved (`0.8.39` Slice `30`):** Ship in FathomDB `0.8.39` Slice `30` (`LOW-LATENCY-OBSERVABILITY-SDK-POLISH`) together with `py.typed`, Python `Engine.__enter__/__exit__`, TypeScript `Symbol.asyncDispose`, and optional TypeScript `drain(timeoutMs?)`, keeping `SCHEMA_VERSION = 41` unchanged. Replace `Mutex<BTreeMap<String, u64>>` (`lifecycle.rs:265`) with lock-free `[AtomicU64; N]` arrays, keep `Engine::status()` strictly SQLite-lock-free (`status.rs:54-55`), and compose `EngineStatus` into governed `metrics_snapshot()` (`+1` op / `+2` allowlist members: `64 -> 65` ops, `107 -> 109` members).
2. **Histogram representation — Resolved (fixed 24-bucket `[AtomicU64; 24]`):** Ship a zero-dependency fixed 24-bucket power-of-2 microsecond `[AtomicU64; 24]` array (`Ordering::Relaxed`) in `fathomdb-engine` (`~192 B` per metric, lock-free, trivially serializable across Rust, Python, and TypeScript). Do not add `hdrhistogram`.
3. **Public `tracing` feature flag — Resolved (zero new crates; benchmark-gated):** Reuse `tracing = "0.1"` already declared in `fathomdb-engine/Cargo.toml:27` (zero new crates; `AC-036`/`AC-037` preserved). Default-on instrumentation vs. an opt-in `tracing-spans` Cargo feature is decided strictly by paired interleaved `--release` `AC-072`/`AC-076`/`SCALE-02` runs (`0%` regression when off; `< 2%` p99 ceiling when on).
4. **`WriteValidationError` wire compatibility — Resolved (static-only zero-echo payload):** Add static-only `field: Option<&'static str>` and `reason: &'static str` fields (zero user-data echo, satisfying `dev/design/errors.md` sanitization and cross-SDK error contracts; amends `ADR #18`).
