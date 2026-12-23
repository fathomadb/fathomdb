---
title: FathomDB 0.8.39 Slice 53 Plan — Candle CPU Batch Pacing and Real Downstream Consumer Check
status: DRAFT
slice: 53
short_name: CANDLE-CPU-BATCH-PACING-AND-CONSUMER-CHECK
target_release: 0.8.39
adr: ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking (#115)
ledger_authority: seq-456
revision: FIX-1
date: 2026-12-23
---

# Slice 53 Plan — `CANDLE-CPU-BATCH-PACING-AND-CONSUMER-CHECK` (`ADR #115`)

> **Status:** `DRAFT (FIX-1)` (planning-only artifact; zero source, test, script, lockfile, or release-state edits made). Reconciled with `TIER_DEEP` adversarial review findings (`5 P1`, `6 P2`, `6 Nit`). Anchored to live `dev/0.8.39` `HEAD` (`1de0d45ec`, post-Slice-`10`) and Spike `3a` prototype branch `experiment/0.8.39-spike-3a` (`/mnt/data/worktrees/fathomdb-0.8.39-spike-3a`, base `f5edfd548`). Re-verify line anchors in `embed_dispatch/core.rs`, `projection_worker.rs`, `projection_runtime.rs`, `open.rs`, `fathomdb-cli`, `fathomdb-mcp`, and `src/inspector/` against the post-Slice-`52` `dev/0.8.39` commit (preserving Slice `30` `embed_dispatch_wait` / `overloaded_rejections` / `projection_commit_failures` instrumentation, Slice `40` `read.catalog()` / `F3`, Slice `50` `1F` pagination, and Slice `52` `default_embedder_compiled`) and pass independent `TIER_DEEP` re-review before starting TDD `RED`.

---

## 1. Slice Goals, Non-Goals & Ground-Truth Reconciliation

### 1.1 Goals

1. **Part A — Productionize & Strictly Qualify Spike `3a` Candle CPU Micro-Batch + Foreground-Yield Pacing ([`ADR #115`](../../../adr/ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking.md), [`gate-1-rulings.md`](../prework/gate-1-rulings.md) `seq-456` `G1-SPIKE-3A-AND-3B`):**
   - Replace Spike `3a`'s approximate byte-length sorting with **exact post-truncation token-length bucketing** (zero padding tokens across rows in any micro-batch -> literal **`L2 = 0.0`**, **`to_bits()` equality**, **`0` uncentered flips**, **`0` centered flips** against one shared reference `mean_vec`, and **`0` rank changes** across all `10,000` SQLite rows on empirically verified `x86_64` AVX2; explicit non-claim on untested `aarch64`/macOS/Windows).
   - Harden the foreground-priority queue (`waiting_fg` vs `waiting_proj`, reserved `proj_queue_capacity` preventing foreground saturation from blocking projection admission, `max_active_proj = 1`) with an explicit **`max_consecutive_fg` anti-starvation ceiling** in `embed_dispatch/core.rs` **and** rate-limited contention-aware early commits in `projection_worker.rs` (eliminating `mixed`-corpus background starvation during sustained foreground query bursts).
   - Enforce **explicit Rayon thread-pool sizing** for Candle CPU forward passes via a dedicated, drop-clean `rayon::ThreadPool` (`available_parallelism().clamp(1, 4)` when `RAYON_NUM_THREADS` is unset), preventing 24-thread oversubscription under 4-core `taskset -c 0,1,2,3` affinity and **never** mutating any host process's global Rayon pool.
   - Keep pacing behind a clean typed internal config seam (`CpuBatchPacingConfig`, opt-in during qualification, kill-switch `FATHOMDB_CPU_PACING=0` if promoted) with **fail-closed deferral**: promote to default on `EffectiveEmbedDevice::Cpu` + `CandleBgeEmbedder` **only if all 5 empirical gates pass**; leave `EffectiveEmbedDevice::Cuda(_)` untouched.
   - Conditionally update [`parked-decisions-2026-12-17.md`](../../../notes/parked-decisions-2026-12-17.md) §3 (`1H-3`) and [`dev/ROADMAP.md`](../../../ROADMAP.md) to permanently park cross-platform `int8` ONNX Runtime (`ort`) post-`1.5` **only after** all 5 gates empirically pass (and note `ADR #115` §1.1/§2 `mean_vec_byte_eq` alignment in `W53-4`).
2. **Part B — Mandatory Real Downstream Consumer Check (runs unconditionally, even if Part A is `DEFERRED`):**
   - Exercise every new `0.8.39` surface through real compiled binaries and real SQLite databases across **`fathomdb-cli`**, **`fathomdb-mcp`**, **`fathomdb-sdk`**, and **`fathomdb-inspector`** (`metrics_snapshot()` + `CounterSnapshot.errors_by_code` + `Error::category()/is_retryable()`, static zero-echo `WriteValidation { field, reason }`, `read.catalog()`, `F3` `in`/bounded-OR predicates including MCP exclusion check, `1F` graph pagination + `complete = false` + `GraphCursorEntry`, `default_embedder_compiled`, and Candle CPU pacing).

### 1.2 Explicit Non-Goals

- **Zero DDL / zero migrations / zero Axis E bump:** `SCHEMA_VERSION = 41` (`40` `TABLE_MANIFEST` tables) and `fathomdb-embedder-api` (`Axis E = 0.8.0`) stay **completely unchanged**.
- **Zero governed surface delta:** Do **not** edit `src/conformance/governed-operation-parity.json` (`66` ops), `src/conformance/governed-surface-allowlist.json` (`110` members), `scripts/governed-surface-pin.json`, `EngineConfig` public fields, or `ErrorKind::ALL` (`50` classes).
- **Zero new crates in `Cargo.lock`:** `rayon 1.12.0` is already locked transitively (`Cargo.lock:2816-2824`, pulled by `candle-core` and `tokenizers`). Gating an optional `rayon = "1"` direct dep behind `default-embedder` in `fathomdb-embedder/Cargo.toml` adds zero crates to `default = []` and zero crates to `Cargo.lock`.
- **Zero GPU / CUDA path change & zero `open_readonly` change:** `EffectiveEmbedDevice::Cuda(_)` and `open_readonly_inner` / `ProjectionRuntime::readonly_inert` (`open.rs:3151,3310`) keep `token_lengths_fn = None` and pacing disabled.
- **No silent `embedder_pool_size` default shrink:** Existing `src/rust/crates/fathomdb-engine/src/runtime_configuration.rs:400,537` and `src/rust/crates/fathomdb-engine/tests/slice30_d_suite/slice30_d_state.rs:78` assert `(scheduler_runtime_threads, embedder_pool_size) == (2, 5)`. Keep default `(2, 5)` with `max_active_proj = 1` unless Gate 5's paired `2/5/1` vs `2/2/1` measurement proves `2` is materially required (in which case escalate as a governed-default change rather than silently altering tested defaults).
- **No global Rayon pool mutation:** Do **not** call `rayon::ThreadPoolBuilder::build_global()` anywhere in library code without explicit HITL approval.
- **No `ort` removal or build-flag change:** `fathomdb-embedder`'s `onnx-embedder` feature remains intact strictly as internal/evaluation-only (`ADR-0.8.16 #98`).
- **No `fathomdb-cli` `[dev-dependencies]` bloat:** Do **not** add `default-embedder` to `fathomdb-cli`'s `[dev-dependencies]` (seed real BGE stores via the `fathomdb-engine` helper binary).
- **Zero paid API spend (`$0.00`):** All runs use locally cached `BAAI/bge-small-en-v1.5` weights (`~/.cache/fathomdb/embedders/0b2926f8a9b1/`, `FATHOMDB_EMBED_DEVICE=cpu`, `CUDA_VISIBLE_DEVICES=""`).

### 1.3 Ground-Truth Audit of `HEAD` (`1de0d45ec`) & Spike `3a` Prototype Diff

Verified directly on `/mnt/data/worktrees/fathomdb-0.8.39` and `/mnt/data/worktrees/fathomdb-0.8.39-spike-3a`:

| Area | Verified Fact at `HEAD` / Prototype | Production Design Consequence |
| --- | --- | --- |
| Spike `3a` prototype diff | Only 3 tracked files modified (`fathomdb-engine/Cargo.toml` `+4`, `embed_dispatch/core.rs` `+138/-5`, `projection_worker.rs` `+179`) plus untracked `examples/spike_3a_cpu_batching.rs` (`837` lines) and report. | Small, surgical seam; no rewrite needed. Harden the exact gaps below and do **not** merge raw env-only prototype code blindly. |
| Standalone dispatcher test | `src/rust/crates/fathomdb-engine/tests/slice90_embed_dispatch.rs:15-16` includes `#[path = "../src/embed_dispatch/core.rs"] mod embed_dispatch;` standalone (without `Engine`), and lines `150-158` assert exact FIFO `queued == 4 * size` and `Saturated` on `4 * size + 1`. | Keep `embed_dispatch/core.rs` strictly self-contained (zero `crate::Engine` or `fathomdb_embedder` imports). Reserve `proj_queue_capacity` **only** when `priority_fg == true` so legacy FIFO capacity tests stay byte-identical when `priority_fg == false`. |
| Exact `token_lengths` seam & RW wiring | `fathomdb-embedder-api/src/lib.rs:84-115` (`Axis E = 0.8.0`) warns any trait change breaks external implementors. Real RW chain is `open_default_embedder` (`open.rs:2000`) -> `open_with_migrations` (`open.rs:2251`) -> `EmbedDispatcher::new_with_pacing` (`open.rs:2367`) & `ProjectionRuntime::new` (`open.rs:2599`). `open_readonly_inner` (`open.rs:3151`) uses `ProjectionRuntime::readonly_inert` (`open.rs:3310`). | Add inherent `CandleBgeEmbedder::token_lengths_batch(&self, inputs: &[&str]) -> Result<Vec<usize>, EmbedderError>` (reusing `BgeTokenizer::encode_batch_fast` at `bge_tokenizer.rs:47`) and pass internal `Option<TokenLengthFn>` (`Arc<dyn Fn(&[&str]) -> Result<Vec<usize>, EmbedderError> + Send + Sync>`) strictly through the RW chain for `CandleBgeEmbedder` on `EffectiveEmbedDevice::Cpu`. Keep `token_lengths_fn = None` on `open_readonly_inner` / `readonly_inert`. |
| Double tokenization cost | Spike `3a` (`spike-3a-candle-cpu-batching.md:81-87`) measured `truncation_offset()` at `0.20–0.30%` of forward pass (`0.086 ms` short, `0.369 ms` medium, `1.404 ms` long). | Calling `token_lengths_batch` once per 64-job dequeue window adds `< 0.3%` overhead while leaving `projection_output`'s `truncation_offset` contract untouched. |
| Starvation triple-cause | Prototype had (1) no `max_consecutive_fg` counter in `worker_loop`, (2) shared `queue_capacity` letting a foreground flood reject projection admission with `Saturated`, and (3) `250 ms` `wait_for_foreground_idle` holding all `64` jobs uncommitted until the entire `PROJECTION_COMMIT_BATCH = 64` window finished (`spike-3a-candle-cpu-batching.md:144`). | Fix **all three**: (1) `consecutive_fg >= max_consecutive_fg` fairness override, (2) dedicated reserved `proj_queue_capacity` when `priority_fg == true`, and (3) `yield_max_wait` default `50 ms` + rate-limited contention-triggered early commit in `projection_worker.rs` (with `uncommitted_indices` lifted outside `catch_unwind`). |
| `scale-10k.json` availability | Verified absent on this host (`/home/coreyt/.cache/fathomdb-comp/` does not exist). Canonical SHA-256 recorded in `dev/plans/0.8.37/slice-60/60c-manifest.json:41-43` is `ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e`. | Gate 4 checks the pinned file first; if absent on the execution host, uses a pre-committed representative 10k mixed+short corpus generator **explicitly labeled representative (never misrepresented as `scale-10k.json`)**, with HITL ruling required if exact `scale-10k.json` is demanded before parking `1H-3`. |
| Local BGE cache availability | Verified present: `/home/coreyt/.cache/fathomdb/embedders/0b2926f8a9b1/` (`config.json` `743 B`, `model.safetensors` `133,466,304 B`, `tokenizer.json` `711,396 B`). | Full offline `$0.00` execution verified ready. |
| `fathomdb-cli` feature & `verify-embedder` | `src/rust/crates/fathomdb-cli/Cargo.toml:45` declares `default-embedder = ["fathomdb-embedder/default-embedder"]` (not `fathomdb/default-embedder`), and `doctor verify-embedder` is metadata-only. | Seed the real BGE paced DB via `slice53_cpu_pacing_qual` (not `fathomdb-cli` `[dev-dependencies]`), run CLI `doctor` binaries against it, and test static zero-echo `WriteValidation { field, reason }` formatting inside a `#[cfg(test)]` unit test in `fathomdb-cli/src/cli/output.rs`. |
| `fathomdb-engine` test features | `src/rust/crates/fathomdb-engine/Cargo.toml:316-317` gates `slice30_d_suite` behind `required-features = ["slice30-observer", "test-hooks"]`. | Pass `--features "slice30-observer test-hooks"` when running `slice30_d_suite`. |
| `fathomdb-sdk` smoke script | `scripts/check-release-smoke-sdk-compile.sh:33-35` runs `cargo check` only (compile-only, zero runtime execution). | Add a separate real-DB build-and-run step executing `scripts/release/smoke/registry-sdk.rs` (write + reopen) against a temp SQLite path. |
| `fathomdb-inspector` catalog & CI prereqs | Inspector reads catalog metadata through its own `src/inspector/src/storage.rs` reader (not `Engine::read_catalog()`). `src/inspector/tools/local-ci.sh:151-194,209` defaults to `--scoped`, requires a clean committed tree (`:194`), a fresh non-existent candidate output path (`:209`), `.venv/bin/python >= 3.12`, `glibc 2.39`, Chromium/Playwright, and 6 prebuilt fixtures under `$INSPECTOR_FIXTURE_DIR`. | Run `local-ci.sh --full-workspace` (never `--scoped`) on the clean committed tree with a fresh candidate path; gate real-BGE seeding/inspect tests on `#[cfg(feature = "cached-cpu")]`; report absent host prerequisites truthfully as `UNAVAILABLE`. |
| Slice `30` / `40` / `50` / `52` overlaps | Slice `30` touches `embed_dispatch/core.rs:486-492` (`embed_dispatch_wait`, `overloaded_rejections`), `projection_worker.rs:550,739` (`Arc<Counters>`, `projection_commit_failures`), `src/inspector/src/lexical.rs:190`, and `fathomdb-cli/src/cli/output.rs:295`. | Rebase/reconcile line anchors on post-Slice-`52` `HEAD`; preserve every Slice `30` counter/histogram, verifying `DispatchSnapshot.queued` sums `waiting + waiting_fg + waiting_proj`. |

---

## 2. Part A — Production Design: Candle CPU Micro-Batch & Foreground-Yield Pacing (`ADR #115`)

### 2.1 Configuration & Kill-Switch Seam (`CpuBatchPacingConfig`)

Create a small internal struct in `src/rust/crates/fathomdb-engine/src/embed_dispatch/core.rs` (zero `Engine` imports so `slice90_embed_dispatch.rs` stays standalone):

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CpuDispatchPacing {
    pub(crate) priority_fg: bool,
    pub(crate) yield_proj_to_fg: bool,
    pub(crate) max_active_proj: usize,
    /// Maximum consecutive foreground requests dispatched while at least one
    /// non-expired projection request waits and `active_proj < max_active_proj`.
    pub(crate) max_consecutive_fg: usize,
    /// Reserved admission slots for `waiting_proj` when `priority_fg` is true,
    /// ensuring a foreground queue flood cannot reject projection submissions.
    pub(crate) proj_queue_capacity: usize,
}
```

Add `CpuBatchPacingConfig` in `src/rust/crates/fathomdb-engine/src/projection_runtime.rs` (internal `pub(crate)`, **not** part of public `EngineConfig`):

| Field | Default (Qualification Phase 1) | Default (If All 5 Gates Pass — Phase 2) | Env Override (Bounded / Clamped) |
| --- | --- | --- | --- |
| `enabled` | `false` | `true` **iff** `EffectiveEmbedDevice::Cpu` and `token_lengths_fn.is_some()` | `FATHOMDB_CPU_PACING=0\|1` (`0`/`false`/`off` always forces legacy FIFO `batch=1`) |
| `priority_fg` | `false` (follows `enabled`) | `true` | `FATHOMDB_EMBED_PRIORITY=0\|1` |
| `yield_proj_to_fg` | `false` (follows `enabled`) | `true` | `FATHOMDB_PROJECTION_YIELD=0\|1` |
| `max_active_proj` | `usize::MAX` (follows `enabled`) | `1` | `FATHOMDB_PROJECTION_MAX_ACTIVE` (`>= 1`, clamped `1..=pool_size`) |
| `max_consecutive_fg` | `usize::MAX` (follows `enabled`) | **`4`** (tuned within `2..=8` during Gate 2/3 qualification) | `FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG` (`1..=64`) |
| `proj_queue_capacity` | `0` (follows `enabled`) | `pool_size.saturating_mul(2).max(1)` | internal (derived from `embedder_pool_size`) |
| `max_batch` | `1` (follows `enabled`) | **`8`** (selected from `8` vs `16` after Gates 1–5) | `FATHOMDB_PROJECTION_MAX_BATCH` (`1..=PROJECTION_COMMIT_BATCH`) |
| `token_budget` | `256` | **`256`** (selected from `256` vs `512` after Gates 1–5) | `FATHOMDB_PROJECTION_TOKEN_BUDGET` (`1..=8192`) |
| `yield_max_wait_ms` | `50` | **`50`** | `FATHOMDB_PROJECTION_YIELD_MAX_MS` (`0..=1000`) |
| `rayon_threads` | Unset (pool follows `enabled`) | `min(available_parallelism().max(1), 4)` (also evaluate `2` if `512`-tok singletons spike `G-C3`) | `RAYON_NUM_THREADS` (operator env var **always wins** if valid `>= 1`) |

**Strict compatibility rules:**

- Existing `FATHOMDB_PROJECTION_BATCH=1` (used by `slice90_projection_dispatch.rs`) remains honored whenever `CpuBatchPacingConfig::enabled == false` (including when `FATHOMDB_CPU_PACING=0`).
- Invalid/unparseable env overrides fail safe to defaults (never panic, never allow `0` to divide-by-zero or deadlock `max_active_proj`).
- `EffectiveEmbedDevice::Cuda(_)` **always** sets `CpuBatchPacingConfig::disabled()` (CUDA path unchanged).
- **Exact RW wiring chain:** `open_default_embedder` (`open.rs:2000`) captures `token_lengths_fn` from `CandleBgeEmbedder` **only** when `matches!(device_resolution.effective_device, EffectiveEmbedDevice::Cpu)`, passes it + `CpuBatchPacingConfig` into `open_with_migrations` (`open.rs:2251`), which passes `CpuDispatchPacing` to `EmbedDispatcher::new_with_pacing` (`open.rs:2367`) and `token_lengths_fn` + `CpuBatchPacingConfig` to `ProjectionRuntime::new` (`open.rs:2599`).
- **Read-only & test isolation:** `open_readonly_inner` (`open.rs:3151`) and `ProjectionRuntime::readonly_inert` (`open.rs:3310`) **always** leave `token_lengths_fn = None` and pacing disabled. `open_with_embedder_for_test` and `EmbedderChoice::None` also set `token_lengths_fn = None` and stay disabled unless unit tests explicitly pass pacing via `new_with_pacing`.

### 2.2 Exact-Token-Length Bucketing (Zero Padding -> Literal `L2 = 0.0`, `0` Flips)

1. **`src/rust/crates/fathomdb-embedder/src/candle_bge.rs`:**
   - Add inherent method on `CandleBgeEmbedder` (no change to `fathomdb_embedder_api::Embedder` trait / `Axis E`):

     ```rust
     /// Returns the exact post-truncation token length of each input using the
     /// same tokenizer and truncation policy as `embed()` and `embed_batch()`.
     /// Runs on the embedder's private CPU Rayon pool when configured.
     pub fn token_lengths_batch(&self, inputs: &[&str]) -> Result<Vec<usize>, EmbedderError>
     ```

   - Implementation calls `self.tokenizer.encode_batch_fast(inputs)` inside the private CPU Rayon pool (if present) and returns `encodings.into_iter().map(|e| e.get_ids().len()).collect()`.
   - Add a `#[cfg(feature = "default-embedder")]` check/helper confirming that inside `embed_batch` on CPU, when all inputs share the exact same `len == max_len`, **zero** pad tokens exist (`attn.iter().all(|&m| m == 1)`).
   - **Never silently pad inside the exact-length path:** because `EmbedDispatcher` calls `provider.embed_batch(&inputs)` without changing `Axis E`, keep `embed_batch` general for CUDA/standalone padded calls and add unit tests in `candle_bge.rs` verifying `encode_fast(s).get_ids().len() == encode_batch_fast(&[s]).get_ids().len()` across all edge inputs (empty, whitespace, punctuation, CJK, emoji, code, `>512`-token truncated) AND verifying `embed_batch` over **distinct** strings sharing identical token lengths returns literal `L2 == 0.0` (`to_bits()` byte-equal!) relative to `embed()` on `x86_64` AVX2.
   - **Defensive mismatch guard:** If `token_lengths_batch` returns `Err(_)` or `lengths.len() != jobs.len()`, `projection_worker.rs` falls back cleanly to per-row `run_projection_job` (`embed()`).

2. **`src/rust/crates/fathomdb-engine/src/projection_worker.rs`:**
   - Replace Spike `3a`'s byte-length `estimated_tokens` + `sort_by_key(|&i| body.len())` with `pack_exact_len_microbatches(jobs: &[ProjectionJob], token_lengths: &[usize], max_batch: usize, token_budget: usize) -> Vec<Vec<usize>>`:
     - Group indices into a `BTreeMap<usize, Vec<usize>>` keyed by **exact** `token_lengths[idx]` (ascending token length `L`, preserving FIFO index order within each bucket).
     - For each `(tok_len, idxs)`: compute `cap = (token_budget / tok_len.max(1)).clamp(1, max_batch.max(1))`, and split `idxs.chunks(cap)` into micro-batches.
     - If `tok_len == 512` and `token_budget == 256`, `cap == 1` (singleton -> `run_projection_job` / `embed()`). Every micro-batch with `len >= 2` satisfies: (a) all rows have **identical** `tok_len`, (b) `batch_len <= max_batch`, and (c) `batch_len * tok_len <= token_budget`.
   - **Deterministic uncontended `MeanAccumulator` ordering (`P1-1`):** On uncontended single-transaction commits (all groups accumulated before committing), reorder the finished `Vec<(usize, ProjectionOutcome)>` back by original `jobs` index (`write_cursor` order!) **before** calling `commit_projection_outcomes`, so single-worker runs feed `MeanAccumulator` identically to `batch = 1`.
   - Singleton groups (`group.len() == 1`) call `run_projection_job(shared, &jobs[group[0]])`.
   - Multi-item groups (`group.len() >= 2`) call `submit_projection_batch(bodies)` preserving Spike `3a`'s `d27_observation` owner tagging and `DispatchError` handling (`Saturated`/`QueuedExpired` retry loop, `Closing`/`Cancelled` -> `Deferred`, `Panic` -> `resume_unwind`, other error or mismatched row count -> per-row fallback after permit release).

### 2.3 Foreground-Priority Queue, Reserved Projection Slot, `max_consecutive_fg` & Early Commit

1. **`src/rust/crates/fathomdb-engine/src/embed_dispatch/core.rs`:**
   - Extend `QueueState` with:
     - `waiting_fg: VecDeque<Request>`
     - `waiting_proj: VecDeque<Request>`
     - `active_fg: usize`
     - `active_proj: usize`
     - `consecutive_fg: usize`
   - `QueueState::queued_len(&self)` returns `self.waiting.len() + self.waiting_fg.len() + self.waiting_proj.len()` (preserving Slice `30` `DispatchSnapshot::queued` accuracy).
   - `QueueState::has_fg_pending(&self)` returns `self.active_fg > 0 || !self.waiting_fg.is_empty() || self.waiting.iter().any(|r| r.body.is_foreground())`.
   - **Separate admission capacities (`P1-2`):**
     - When `pacing.priority_fg == false`: legacy single `state.waiting` deque bounded by `state.waiting.len() == shared.queue_capacity` (preserving `slice90_embed_dispatch.rs:154-158` verbatim!).
     - When `pacing.priority_fg == true`: prune expired requests across `waiting`, `waiting_fg`, and `waiting_proj`, then enforce **per-lane** admission caps: foreground (`One`/`Batch`) checks `state.waiting_fg.len() == shared.queue_capacity`; projection (`ProjectionOne`/`ProjectionBatch`) checks `state.waiting_proj.len() == shared.proj_queue_capacity` (reserved slot(s) unreachable by foreground!). Thus a 100%-saturated foreground burst can **never** reject projection admission with `DispatchError::Saturated`.
   - `stop(...)`: drain `waiting`, `waiting_fg`, and `waiting_proj` with `DispatchError::Closing`.
   - `worker_loop(...)` dispatch selection:
     - Always increment/decrement `active_fg` or `active_proj` unconditionally in **both** `priority_fg == true` and `priority_fg == false` branches (`Nit 4`), maintaining `active_fg + active_proj == active.len()` on every lock release and unwind path!
     - When `pacing.priority_fg` is enabled:
       1. Skip expired front items when `request.reply.start()` returns `false` without mutating `consecutive_fg` or `active_*`.
       2. Compute `proj_eligible = state.active_proj < pacing.max_active_proj && !state.waiting_proj.is_empty()`.
       3. **Anti-starvation fairness rule:** If `proj_eligible && state.consecutive_fg >= pacing.max_consecutive_fg`, pop from **`waiting_proj`**, reset `state.consecutive_fg = 0`, increment `state.active_proj` (remaining pool workers continue draining foreground immediately).
       4. Else if `let Some(req) = state.waiting_fg.pop_front()`: if `req.reply.start()` succeeds, increment `state.active_fg`, and if `!state.waiting_proj.is_empty()` increment `state.consecutive_fg = state.consecutive_fg.saturating_add(1)` (else reset `state.consecutive_fg = 0`).
       5. Else if `proj_eligible && (!pacing.yield_proj_to_fg || !state.has_fg_pending())`: pop from `waiting_proj`, reset `state.consecutive_fg = 0`, increment `state.active_proj`.
       6. Else: wait on `shared.changed`.
   - Add `pub(crate) fn has_foreground_pending(&self) -> bool` and `pub(crate) fn wait_for_foreground_idle(&self, timeout: Duration, should_stop: impl Fn() -> bool) -> bool` (`5 ms` poll slice, exits immediately on `should_stop()` or `state.closing`).

2. **`src/rust/crates/fathomdb-engine/src/projection_worker.rs` (rate-limited early commit + panic safety, `P2-2`):**
   - Lift `let mut uncommitted_indices: Vec<usize> = (0..jobs.len()).collect();` **outside** `std::panic::catch_unwind` in `projection_worker_loop` and pass `&mut uncommitted_indices` inside `AssertUnwindSafe(...)` so a panic mid-loop sees the **exact** remaining uncommitted rows!
   - Between micro-batches inside `embed_projection_microbatched(...)`:
     - Check `stopping` -> mark remaining uncommitted indices `Deferred` and return.
     - If `yield_enabled`, call `wait_for_foreground_idle(yield_max_wait, || stopping)` (default `50 ms`, not `250 ms`).
     - **Rate-limited early commit under contention:** Accumulate `(idx, ProjectionOutcome)` into `pending_commit`. Trigger `commit_projection_outcomes(connection, &ordered_outcomes, shared, worker_idx)` **either** on the final group (uncontended: single tx in restored `jobs` index order!) **or** while `shared.embed_dispatch.has_foreground_pending()` is `true` **and** (`pending_commit.len() >= 8` **or** `last_commit_at.elapsed() >= Duration::from_millis(50)`). Never commit every singleton unconditionally under contention.
     - **Atomic tracking & abort-on-error:** Prune committed indices from `uncommitted_indices` **only after** `commit_projection_outcomes(...)` returns `Ok(())`. If an early `commit_projection_outcomes(...)` returns `Err(e)`, **abort immediately** and return `Err(e)` to `projection_worker_loop` (do not continue embedding subsequent groups against a failing commit connection!).
     - **Panic safety:** `commit_projection_panic_failures` writes `ProjectionPanic` **only** for remaining `uncommitted_indices` (never overwriting already-committed `Success` rows!).
     - Verify `slice30_observer` span/cursor behavior under multi-commit contention (`projection_result` records final batch outcome accurately with zero duplicate or dropped cursor notifications).
     - `PROJECTION_COMMIT_BATCH = 64` continues controlling `projection_admission_capacity = scheduler_runtime_threads * 64` (`runtime_configuration.rs:440`).

### 2.4 Explicit Rayon Thread-Pool Sizing Policy (Private Drop-Clean Pool Only)

In `src/rust/crates/fathomdb-embedder/Cargo.toml` and `src/rust/crates/fathomdb-embedder/src/candle_bge.rs`:

1. Add optional `rayon = { version = "1", optional = true }` to `fathomdb-embedder/Cargo.toml` inside `[features] default-embedder = [..., "dep:rayon"]` (zero new crates in `Cargo.lock` — `rayon 1.12.0` is already locked — and zero impact on `default = []`).
2. Add pure helper `pub fn resolve_cpu_rayon_threads(env_override: Option<&str>, available: usize) -> usize`:
   - Parse strictly via `env_override.and_then(|s| s.trim().parse::<usize>().ok()).filter(|&n| n >= 1)` — rejecting `0`, negative, empty, non-numeric, and whitespace-only strings cleanly (operator `RAYON_NUM_THREADS` wins iff valid `>= 1`!).
   - Otherwise return `available.max(1).clamp(1, 4)` (24-thread hosts cap at `4`, 4-core `taskset -c 0,1,2,3` picks `4`, 2-core `taskset -c 0,1` picks `2`).
3. On `EffectiveEmbedDevice::Cpu` inside `CandleBgeEmbedder::new_from_weights_on_device`:
   - Build a private `Option<Arc<rayon::ThreadPool>>` using `rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("fathomdb-cpu-{i}")).build()`.
   - Run `self.model.forward(...)` (in `embed`, `embed_batch`, `embed_dual_for_test`) and `self.tokenizer.encode_batch_fast(...)` (in `token_lengths_batch` and `embed_batch`) inside `pool.install(|| ...)`.
   - On `EffectiveEmbedDevice::Cuda(_)`, set `cpu_pool: None` (zero extra threads on GPU sessions).
   - **Drop-clean lifecycle:** Dropping `CandleBgeEmbedder` on `Engine::close()` drops `cpu_pool` cleanly; bound-poll `/proc/self/status` `Threads:` (up to `2 s`, `20 ms` interval) after `Engine::close()` to assert thread teardown without flaky instant checks.
   - **No global Rayon mutation (`P2-4`):** Do **not** call `rayon::ThreadPoolBuilder::build_global()`. If empirical `/proc/self/status` `Threads:` inspection during `G-C5` shows any transitive kernel (`candle-core` / `gemm` / `tokenizers`) escaping `pool.install` and spawning a 24-thread global Rayon pool under `taskset -c 0,1,2,3`, **fail closed on `G-C5`** and escalate to HITL before considering any global pool change.

---

## 3. Part A — Exact 5-Caveat Empirical Qualification Harness (`$0.00` Spend)

### 3.1 Qualification Binary

Port and harden `spike_3a_cpu_batching.rs` into `src/rust/crates/fathomdb-engine/examples/slice53_cpu_pacing_qual.rs` (registered under `[[example]]` with `required-features = ["default-embedder"]`, keeping `default = []` clean and adding zero release-binary bloat). Rename prototype `SPIKE_*` env vars to **`S53_SCHED_THREADS`** and **`S53_POOL_SIZE`**.

**Enhancements required over Spike `3a`'s prototype harness:**

- **`exact_10k_equiv <base_db> <cand_db>`** subcommand comparing **every single stored vector row** in `_fathomdb_vector_f32` (`10,000 × 384 = 3,840,000` `f32` elements; `3,840,000` 1-bit sign bits in the packed sign-bit column) between `base_10k.sqlite` and `cand_10k.sqlite`:
  - **Per-vector equivalence (all configs):** `rows_l2_gt_0`, `rows_to_bits_mismatch`, `max_l2`, `max_abs`, `uncentered_flips`, `centered_flips` (evaluated against **one shared reference `mean_vec`** read from `base_db`, never comparing each store's own non-associative parallel-summed mean!), and `rank_changes` (top-10 ID-sequence equality across 20 fixed queries on the exact same store).
  - **`mean_vec_byte_eq` (single-worker determinism check only):** Evaluated cleanly on a paired single-worker `S53_SCHED_THREADS=1` run where commits arrive in exact `write_cursor` order; reported separately (informational only on multi-worker `S53_SCHED_THREADS=2` runs where commit completion order permutes non-associative `f32`/`f64` summation in `MeanAccumulator`).
- **`--corpus-file <path> --expected-sha256 <hex>`** flag loading genuine `scale-10k.json` when present (refusing SHA-256 mismatch) or `--corpus representative10k` (deterministic 10k mix matching real-world length buckets + `5%` `>512`-token truncated tail, explicitly tagged `"corpus_provenance": "representative_synthetic"` — never `"scale-10k.json"`).
- Record `/proc/self/status` `VmHWM`, peak `Threads:`, `cpu_affinity` (`Cpus_allowed_list`), `rayon_threads_resolved`, `load_start`/`load_end`, `cpu_user_s`/`cpu_sys_s`, `pending_count`, `up_to_date` count, `bg_completed_during_burst`, `active_both_count`, `degraded_count`, per-query latency percentiles (`p50`, `p95`, `p99`, `max`), and a concurrent `Engine::write` latency sub-cell under `SyncMode::Full` while projection is active (`P2-2`).
- Every configuration runs in a **fresh isolated OS process**, emitting one JSON receipt under `/tmp/fathomdb-s53-receipts/` (summarized with SHA-256 digests in `dev/plans/0.8.39/slice-53/results.md`; raw SQLite DBs stay out of git).

### 3.2 Runnable Qualification Commands

```bash
# 0. Build release harness (offline, zero warnings)
CARGO_TARGET_DIR=/mnt/data/worktrees/fathomdb-0.8.39-s53/target \
  CARGO_PROFILE_RELEASE_DEBUG=0 \
  cargo build --locked --offline --release \
  -p fathomdb-engine --features default-embedder \
  --example slice53_cpu_pacing_qual

BIN=/mnt/data/worktrees/fathomdb-0.8.39-s53/target/release/examples/slice53_cpu_pacing_qual
OUT=/tmp/fathomdb-s53-receipts
mkdir -p "$OUT"

# Check genuine scale-10k.json availability (SHA-256: ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e)
SCALE10K=/home/coreyt/.cache/fathomdb-comp/0.8.35/track4/scale-10k.json

# Gate 1, 3 & 4 (4-core pinned, RAYON_NUM_THREADS UNSET to prove automatic pool sizing!)
# Paired runs: Baseline (pacing off) vs Candidate A (b8/t256) vs Candidate B (b16/t512),
# plus 2/5/1 vs 2/2/1 pool-size comparison and 1/5 single-worker mean_vec_byte_eq check.
for CORPUS in short10k representative10k; do
  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=0 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/base_${CORPUS}.sqlite" 10000 "$CORPUS" 300000 > "$OUT/g13_base_${CORPUS}.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/cand_a_p5_${CORPUS}.sqlite" 10000 "$CORPUS" 300000 > "$OUT/g13_cand_a_p5_${CORPUS}.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=2 \
    "$BIN" gate13 "$OUT/cand_a_p2_${CORPUS}.sqlite" 10000 "$CORPUS" 300000 > "$OUT/g13_cand_a_p2_${CORPUS}.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=16 FATHOMDB_PROJECTION_TOKEN_BUDGET=512 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/cand_b_p5_${CORPUS}.sqlite" 10000 "$CORPUS" 300000 > "$OUT/g13_cand_b_p5_${CORPUS}.json"

  # Single-worker determinism pair for mean_vec_byte_eq (write_cursor order)
  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=0 S53_SCHED_THREADS=1 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/base_w1_${CORPUS}.sqlite" 10000 "$CORPUS" 300000 > "$OUT/g13_base_w1_${CORPUS}.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=1 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/cand_a_w1_${CORPUS}.sqlite" 10000 "$CORPUS" 300000 > "$OUT/g13_cand_a_w1_${CORPUS}.json"

  # Gate 4 (per-vector L2=0.0 / to_bits / shared-mean flips / 20-query rank parity; plus w1 mean_vec_byte_eq)
  "$BIN" exact_10k_equiv "$OUT/base_${CORPUS}.sqlite" "$OUT/cand_a_p5_${CORPUS}.sqlite" > "$OUT/g4_cand_a_${CORPUS}.json"
  "$BIN" exact_10k_equiv "$OUT/base_${CORPUS}.sqlite" "$OUT/cand_b_p5_${CORPUS}.sqlite" > "$OUT/g4_cand_b_${CORPUS}.json"
  "$BIN" exact_10k_equiv --require-mean-vec-byte-eq "$OUT/base_w1_${CORPUS}.sqlite" "$OUT/cand_a_w1_${CORPUS}.sqlite" > "$OUT/g4_cand_a_w1_${CORPUS}.json"
done

# If genuine scale-10k.json exists on execution host, run full pinned-SHA Baseline + Candidate + Equiv + Gate 2 suite:
if [ -f "$SCALE10K" ]; then
  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=0 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/base_scale10k.sqlite" 10000 \
    --corpus-file "$SCALE10K" \
    --expected-sha256 ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e \
    300000 > "$OUT/g13_base_scale10k.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate13 "$OUT/cand_a_scale10k.sqlite" 10000 \
    --corpus-file "$SCALE10K" \
    --expected-sha256 ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e \
    300000 > "$OUT/g13_cand_a_scale10k.json"

  "$BIN" exact_10k_equiv "$OUT/base_scale10k.sqlite" "$OUT/cand_a_scale10k.sqlite" > "$OUT/g4_cand_a_scale10k.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate2 "$OUT/g2_cand_a_scale10k.sqlite" 10000 100 50 200 \
    --corpus-file "$SCALE10K" \
    --expected-sha256 ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e \
    > "$OUT/g2_cand_a_scale10k.json"
fi

# Gate 2 (4-core pinned sustained contention: 10,000 bg rows + 50ms cadence & 0ms flood)
# Also run S53_POOL_SIZE=2 below if 2/2/1 is chosen as the winning pool size.
for CORPUS in short10k mixed; do
  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=0 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate2 "$OUT/g2_base_${CORPUS}.sqlite" 10000 100 50 200 "$CORPUS" > "$OUT/g2_base_${CORPUS}.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate2 "$OUT/g2_cand_a_50ms_${CORPUS}.sqlite" 10000 100 50 200 "$CORPUS" > "$OUT/g2_cand_a_50ms_${CORPUS}.json"

  taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
    FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
    FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
    FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
    "$BIN" gate2 "$OUT/g2_cand_a_flood_${CORPUS}.sqlite" 10000 100 0 200 "$CORPUS" > "$OUT/g2_cand_a_flood_${CORPUS}.json"
done

# Unpinned full-host paired check (Baseline vs Candidate A — ensures Rayon cap=4 does not regress full-host!)
env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
  FATHOMDB_CPU_PACING=0 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
  "$BIN" gate13 "$OUT/base_unpinned_short10k.sqlite" 10000 short10k 300000 > "$OUT/g13_base_unpinned_short10k.json"

env -u RAYON_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu \
  FATHOMDB_CPU_PACING=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 \
  FATHOMDB_PROJECTION_MAX_ACTIVE=1 FATHOMDB_PROJECTION_MAX_CONSECUTIVE_FG=4 \
  FATHOMDB_PROJECTION_YIELD_MAX_MS=50 S53_SCHED_THREADS=2 S53_POOL_SIZE=5 \
  "$BIN" gate13 "$OUT/cand_a_unpinned_short10k.sqlite" 10000 short10k 300000 > "$OUT/g13_cand_a_unpinned_short10k.json"
```

*Note (`P2-5`):* If `512`-token singletons spike foreground `p95` during `mixed` Gate 2 under `rayon_threads = 4`, add a paired `RAYON_NUM_THREADS=2` diagnostic cell to isolate CPU-time contention; if `2/2/1` beats `2/5/1` and is selected, also run the full Gate 2 matrix with `S53_POOL_SIZE=2`.

### 3.3 Exact 5-Caveat Pass/Fail Threshold Table (`ADR #115` §2)

All five gates **must** report `PASS` on the exact winning candidate config (`b8/t256` or `b16/t512`, `pool_size = 5` or `2`):

| Gate | Spike `3a` Caveat Closed | Exact Pass Threshold | Fail-Closed Action on Failure |
| --- | --- | --- | --- |
| **G-C1** | Byte-length padding caused `1,204` rows `L2 > 0` (`max_l2 = 7.87e-7`, `1` uncentered flip). | On empirically verified `x86_64` AVX2 across **all `10,000`** stored SQLite rows (`3,840,000` `f32` elements / `3,840,000` 1-bit sign bits) on both `short10k` and `representative10k` (and `scale-10k.json` if present): `rows_l2_gt_0 == 0`, `rows_to_bits_mismatch == 0`, `max_l2 == 0.0`, `uncentered_flips == 0`, `centered_flips == 0` (against **one shared reference `mean_vec`** from `base_db`), and **`rank_changes == 0`** across 20 fixed queries. Separately, single-worker `S53_SCHED_THREADS=1` paired check confirms `mean_vec_byte_eq == true` (multi-worker `S53_SCHED_THREADS=2` `mean_vec_byte_eq` is informational due to non-associative commit-order summation). | Block default promotion; inspect exact diverging row's `token_lengths_batch` vs `embed_batch` length (or restored commit order for `w1`). |
| **G-C2** | `mixed` Gate 1/3 ran only `500` rows (`28.83 items/s`, extrapolating `~347 s` at 10k). | Full-scale `10,000`-row `representative10k` (mixed lengths + `5%` `>512`-token): `10,000` rows `up_to_date`, `pending_count == 0`, `VmHWM <= 512 MiB` (vs `C3`'s `7.68 GiB`), and measured wall time + throughput documented honestly vs Baseline `batch=1` (`CPU <= 1.35×` Baseline; if wall time on `5% >512`-token `10k` exceeds `300 s`, document exact bound vs Baseline and escalate whether `300 s` applies strictly to `short10k`/`scale-10k` or also `mixed`). | Block default promotion if `VmHWM > 512 MiB` or `CPU > 1.35×` Baseline; escalate `mixed` wall-time ruling if `> 300 s` while beating Baseline. |
| **G-C3** | `mixed` Gate 2 committed `0` bg rows during `2.27 s` continuous query burst. | On **both** `short10k` and `mixed` (`bg_rows = 10,000`, `100` queries, `active_both_count == 100`, `degraded_count == 0`) under **both** `think_ms = 50` and `think_ms = 0` flood (plus concurrent `Engine::write` `SyncMode::Full` latency check): **`bg_completed_during_burst > 0`** (durable SQLite `up_to_date` delta strictly positive), foreground `p95 <= max(1.15 × base_p95, base_p95 + 5 ms)`, and zero `300 ms+` HoL spikes. | Tune `max_consecutive_fg` / `yield_max_wait_ms` (or test `rayon_threads = 2` for `512`-tok singletons) once; if still `0` committed or HoL spikes return, keep default unchanged (`DEFERRED`). |
| **G-C4** | `short10k` was synthetic (`47.65 B` mean), not `scale-10k.json`; Gate 2 ran `4,000` bg rows. | `10,000 / 300 s` dense readiness (`up_to_date == 10,000`, `pending_count == 0`) + `10,000`-row Gate 2 + `exact_10k_equiv` against genuine `scale-10k.json` (`ce805de9...`) if accessible on execution host, **or** ratified `representative10k` clearly disclosed as non-`scale-10k.json` *(HITL confirmation required before permanently parking `1H-3` if genuine `scale-10k.json` remains absent)*. | Record `DEFERRED` for `1H-3` parking if genuine `scale-10k.json` is required by owner and unavailable; do not mislabel synthetic data. |
| **G-C5** | Unpinned (`RAYON_NUM_THREADS=4` on 24 threads), not `taskset -c 0,1,2,3`. | Under **`taskset -c 0,1,2,3`** with `RAYON_NUM_THREADS` **unset**: `cpu_affinity == "0-3"`, `rayon_threads_resolved == 4`, peak process thread count bounded (zero 24-thread global Rayon burst — **fail closed**, no `build_global()` workaround!), `short10k` (and `scale-10k.json` if present) `10,000 / 300 s` **`PASS`** (`up_to_date == 10,000`, `pending_count == 0`), Gate 2 `p95` passes G-C3, `VmHWM <= 512 MiB`, unpinned paired baseline confirms no regression, **and** `bash scripts/check-low-core-concurrency.sh --require-taskset` exits `0`. Compare `2/5/1` vs `2/2/1` to lock `embedder_pool_size` empirically. | Block default promotion; diagnose Rayon oversubscription or pool-contention bottleneck and escalate to HITL. |

### 3.4 Fail-Closed Deferral vs. Conditional `1H-3` Permanent Parking

- **If ANY of `G-C1`..`G-C5` fails (or genuine `scale-10k.json` HITL gate is unratified):**
  - Keep `CpuBatchPacingConfig.enabled = false` by default (`batch = 1`, FIFO unchanged — zero regression shipped!).
  - Do **NOT** permanently park `1H-3` in `parked-decisions-2026-12-17.md` or `dev/ROADMAP.md`.
  - Record `PART A: DEFERRED` with exact JSON receipt paths, SHA-256 checksums, and measured root cause in `dev/plans/0.8.39/slice-53/results.md`, then proceed directly to Part B (mandatory!).
- **ONLY if ALL of `G-C1`..`G-C5` pass empirically (and `G-C4` corpus provenance is ratified):**
  - Flip `CpuBatchPacingConfig` default to `enabled = true` on `EffectiveEmbedDevice::Cpu` + `CandleBgeEmbedder` (keeping `FATHOMDB_CPU_PACING=0` kill-switch and leaving CUDA untouched).
  - Update [`dev/notes/parked-decisions-2026-12-17.md`](../../../notes/parked-decisions-2026-12-17.md) §3 (`1H-3`) to record **"Permanently parked post-`1.5` (closed by `0.8.39` Slice `53` `ADR #115` empirical 5-gate proof; `ort` remains internal/eval-only)"**, citing `slice-53/results.md`.
  - Update [`dev/ROADMAP.md`](../../../ROADMAP.md) lines `87`, `111-116`, and `233-236` to drop the "conditional on `3a`" hedge and link `slice-53/results.md`.

---

## 4. Part B — Mandatory Real Downstream Consumer Check (`0.8.39` APIs)

Runs **unconditionally** in Slice `53` regardless of Part A's pass/defer verdict. Every check hits **real compiled binaries and real SQLite databases** — zero mocks, zero database stubs (`AGENTS.md` §10).

### 4.1 Real-DB & Real-Binary Consumer Coverage Matrix

| Surface | Target Test / Command | Exact `0.8.39` APIs Exercised | Non-Vacuous Oracle |
| --- | --- | --- | --- |
| **`fathomdb-cli`** (`default-embedder` binary + `output.rs` unit test) | (1) New integration test `src/rust/crates/fathomdb-cli/tests/slice53_consumer_check.rs` (invoking `CARGO_BIN_EXE_fathomdb`, built with `--features default-embedder`, **without** adding `default-embedder` to `fathomdb-cli` `[dev-dependencies]`; real BGE paced store pre-seeded via `slice53_cpu_pacing_qual` passed via `FATHOMDB_S53_SEED_BIN`); (2) `#[cfg(test)]` unit test inside `fathomdb-cli/src/cli/output.rs` verifying static zero-echo `WriteValidation { field, reason }` formatting; (3) existing `operator_cli.rs`. | (1) `doctor platform --json` `default_embedder_compiled` (Slice `52`; note `fathomdb-cli/Cargo.toml:45` enables `fathomdb-embedder/default-embedder`, not `fathomdb/default-embedder`); (2) `output.rs:295` `WriteValidation { field, reason }` static rendering (Slice `30`); (3) real `0.8.39` DB (`read.catalog()` store, `F3` properties, `> 50`-neighbor hub, real BGE CPU-paced vectors) checked via `doctor check-integrity --json`, `doctor data-plane-integrity --json`, `doctor dump-row-counts --json`, `doctor verify-embedder --json` (**metadata-only check**), and `doctor dump-profile --json`. | `default_embedder_compiled == true` (`false` in non-embedder build); `data-plane-integrity` `status == "clean"` with unchanged DB/WAL/SHM/lock SHA-256 before vs after (zero mutation); `output.rs` unit test confirms machine code `"WriteValidationError"` + static `(field, reason)` with **zero bytes** of injected sentinel string; `verify-embedder` reports metadata consistency on the paced store. |
| **`fathomdb-mcp`** (`default-embedder` binary over live stdio JSON-RPC) | New real-stdio test `src/rust/crates/fathomdb-mcp/tests/slice53_consumer_check.rs` (reusing `tests/common` harness + `FATHOMDB_S53_MCP_BIN` pointing at `--features default-embedder` release binary) + existing `slice57_real_world_e2e.rs` & `field_census.rs`. | (1) `orient` consuming `read.catalog()` (`kinds`, `counts`, exactness flags, `not_in_this_release: ["verdict"]`, Slice `40`); (2) `expand` consuming `1F` pagination (`complete: false`, `truncation_reason: "result_limit"`, opaque `g<epoch>-<16hex>` `GraphCursorEntry` handle, page-2 disjoint union to `complete: true`, zero leaked `fdbgc1.` bytes, Slice `50`); (3) `search` rejecting `property_predicates` with `invalid_request` / unknown argument (Slice `40` MCP exclusion ruling `seq-456`); (4) **write-enabled (`allow_writes: true`) `write`/`actuate` call** triggering real `WriteValidationError` static zero-echo envelope (plus retryable/category check); (5) live-BGE hybrid `search` under Slice `53` CPU pacing and `orient`/`expand` under `open_readonly` + scoped D01 nondisclosure. | Live stdio framing emits JSON-RPC only (stdout clean); `orient` counts match independent SQLite row counts exactly; `expand` page-1 ∪ page-2 equals exact seeded neighbor set with zero duplicates and zero raw `fdbgc1.` tokens; `property_predicates` rejected cleanly; `write`/`actuate` `WriteValidationError` contains zero bytes of sentinel string; scoped caller sees zero cross-scope kinds/counts/neighbors; live hybrid `search` returns expected semantic hit with `degradations` empty. |
| **`fathomdb-sdk` consumer check** | (1) `scripts/check-release-smoke-sdk-compile.sh` (**compile-only `cargo check`**); (2) **real-DB build-and-run** of `scripts/release/smoke/registry-sdk.rs` (write + reopen against a temp SQLite path) + `cargo test --locked --offline -p fathomdb-sdk`. | `engine.metrics_snapshot()` + `CounterSnapshot.errors_by_code` + `Error::category()`/`is_retryable()` + `WriteValidation { field, reason }` + `read::catalog()` + `F3` `PropertyPredicate::in_list` / `::or` + `graph::neighbors` pagination + `graph::expand` `schema_version == 2` / `complete == false`. | Compiles **and executes** against the real workspace `fathomdb-sdk` crate and a real on-disk SQLite store (write + reopen + read/filter/paginate assertions exit `0`). |
| **`fathomdb-inspector`** (`default` + `cached-cpu`) | (1) New integration test `src/inspector/tests/integration/slice53_consumer_0839.rs` (mounted in `src/inspector/src/main.rs`, mirroring `parity_0838.rs` at `:147-149`), with real-BGE seeding/inspect sub-test gated on `#[cfg(feature = "cached-cpu")]`; (2) `cargo test --locked --offline -p fathomdb-inspector --jobs 1 -- --test-threads=1` and `--no-default-features --features cached-cpu`; (3) `bash src/inspector/tools/local-ci.sh --full-workspace` (clean committed tree + fresh candidate path). | (1) Real-DB open & inspect against a `Schema 41` store created with `0.8.39` features (`F3` typed attrs, `> 50`-neighbor hub, `WriteValidation { field, reason }` mapped in `src/inspector/src/lexical.rs:190`; note Inspector reads catalog via its own `src/inspector/src/storage.rs`, not `Engine::read_catalog()`); (2) `graph.rs:985,1098` calling `engine.graph_expand()` and surfacing truthful `query_context.complete == false` when `> 50` targets exist; (3) `#[cfg(feature = "cached-cpu")]` real-BGE vector inspect on a Slice-`53`-paced DB confirming zero mutation (DB/sidecar SHA-256 unchanged). | `query_context.complete === false` on `> 50`-neighbor hub; `lexical.rs` returns `"invalid_range"` with zero echoed sentinel bytes on `WriteValidation { field, reason }`; DB SHA-256 identical before/after read-only Inspector open; `local-ci.sh --full-workspace` reports `PASS` (or exact missing host prerequisites as `UNAVAILABLE` — never disguised as `PASS`). |

### 4.2 Inspector `local-ci.sh` Host-Prerequisite Preflight

Before running `local-ci.sh --full-workspace`, run read-only prerequisite checks:

- Clean committed tree (`git status --porcelain` empty; `local-ci.sh:194`) and fresh non-existent candidate output directory (`local-ci.sh:209`).
- `getconf GNU_LIBC_VERSION` (`glibc 2.39` required by `local-ci.sh:234`).
- `test -x .venv/bin/python && .venv/bin/python -c 'import sys; assert sys.version_info >= (3, 12)'`.
- `command -v git cargo node Xvfb flock readelf`.
- `test -x "${INSPECTOR_CHROMIUM_DIRECTORY:-$HOME/.cache/ms-playwright/chromium-1248/chrome-linux64}/chrome"`.
- `test -f "${INSPECTOR_NODE_MODULES:-$HOME/.cache/codex-runtimes/codex-primary-runtime/dependencies/node/node_modules}/playwright/index.mjs"`.
- Check `$INSPECTOR_FIXTURE_DIR/{person,vector,f06,study-training,study-unseen,lexical-deadline}/work/fixture.sqlite`.

If any prerequisite is absent on the Slice `53` host, log the exact missing prerequisite as `UNAVAILABLE` in `slice-53/results.md` and still execute the Rust unit/integration + `cached-cpu` + `slice53_consumer_0839` tests (Slice `60` qualification re-runs full `local-ci.sh --full-workspace` on the qualified Ubuntu `24.04` host).

---

## 5. TDD `RED -> GREEN` Commit Sequence & Verification Commands

Create isolated worktree `/mnt/data/worktrees/fathomdb-0.8.39-s53` off post-Slice-`52` `dev/0.8.39` (`AGENTS.md` §7; one writer per checkout).

### 5.1 Commit Sequence

1. **Commit 1 (`W53-1`) — `fathomdb-embedder` Rayon private pool + `token_lengths_batch` (RED -> GREEN):**
   - **RED:** Add unit tests in `src/rust/crates/fathomdb-embedder/src/candle_bge.rs` (feature-gated `default-embedder`):
     - `resolve_cpu_rayon_threads` honoring trimmed `RAYON_NUM_THREADS` override (`>= 1`), rejecting `""`, `"   "`, `"0"`, `"-1"`, `"abc"`, clamping `24 -> 4`, preserving `4 -> 4` and `2 -> 2`, floor `0 -> 1`.
     - `token_lengths_batch` matching `encode_fast` lengths across empty, whitespace, CJK, emoji, code, short, medium, long, and `>512`-token truncated inputs (plus verifying `rayon::current_num_threads()` inside the private pool matches expected count, and bound-polling `/proc/self/status` `Threads:` after drop for zero leaked threads).
     - Same-length `embed_batch` over **distinct** strings sharing identical post-truncation token lengths across short (`L ~ 12–16`, `B = 2, 4, 8, 16`), medium (`L ~ 64`, `B = 2, 4, 8`), and long (`L ~ 128–256`, `B = 2, 4`) shapes producing **byte-identical (`L2 == 0.0`, `to_bits()` equal)** vectors vs `embed()` on `x86_64` AVX2.
   - **GREEN:** Add optional `rayon = { version = "1", optional = true }` to `fathomdb-embedder/Cargo.toml` (`default-embedder` feature only); implement `resolve_cpu_rayon_threads`, `cpu_pool: Option<Arc<rayon::ThreadPool>>`, and `CandleBgeEmbedder::token_lengths_batch`. Verify `git diff Cargo.lock` adds zero new crates.

2. **Commit 2 (`W53-2`) — `embed_dispatch` priority + reserved `proj_queue_capacity` + `max_consecutive_fg` + `projection_worker` exact-length bucketing & early commit (RED -> GREEN):**
   - **RED:** Add deterministic zero-mock tests:
     - In `src/rust/crates/fathomdb-engine/tests/slice90_embed_dispatch.rs` (standalone `core.rs`, keeping lines `150-158` legacy FIFO exact-capacity tests intact when `priority_fg == false`!):
       - Foreground priority drains `waiting_fg` ahead of `waiting_proj`, enforces `max_active_proj == 1`, and preserves `active_fg + active_proj == active.len()` unconditionally in both `priority_fg` modes.
       - **Reserved projection slot under foreground saturation (`P1-2`):** With `waiting_fg` completely filled to `queue_capacity` (new foreground submits return `Saturated`), a projection request is still admitted into reserved `proj_queue_capacity` and dispatched within `<= max_consecutive_fg` foreground dispatches.
       - **Anti-starvation proof:** With `max_consecutive_fg = 3` and continuous foreground flood, queued projection starts after at most `3` consecutive foreground dispatches and resets `consecutive_fg = 0`.
       - Expired front requests skipped without erroneously resetting `consecutive_fg` or leaking `active_proj`; `stop()` drains `waiting`, `waiting_fg`, and `waiting_proj` cleanly with `Closing`; `DispatchSnapshot::queued` equals exact sum across all queues; `wait_for_foreground_idle` wakes on `should_stop()` and timeout.
     - **White-box `#[cfg(test)]` unit/proptest/fault tests inside `projection_worker.rs` and `projection_runtime.rs` (`P1-4`):**
       - `pack_exact_len_microbatches` `proptest`: every output group with `len >= 2` has identical `token_length`, `len <= max_batch`, `len * token_length <= token_budget`, and exact bijection over `0..jobs.len()`; uncontended output reorders back to original `jobs` index order (`P1-1`).
       - `token_length > token_budget` emits singleton group (`embed()`).
       - `token_lengths_fn` returning `Err` or mismatched length falls back cleanly to per-row `embed()`.
       - Rate-limited early commit under contention (`>= 8` items or `>= 50 ms`, never every singleton unconditionally); panic injected on micro-batch 2 sees lifted `uncommitted_indices` outside `catch_unwind` and never overwrites micro-batch 1's committed `Success` rows with `ProjectionPanic`; early-commit `Err` aborts immediately without processing later micro-batches (`P2-2`).
       - `EffectiveEmbedDevice::Cuda(_)` and `FATHOMDB_CPU_PACING=0` keep pacing disabled; `open_readonly_inner` / `readonly_inert` leave `token_lengths_fn = None` (`P2-3`).
       - Preserve all Slice `30` counters (`embed_dispatch_wait`, `overloaded_rejections`, `projection_commit_failures`) and verify `slice30_observer` multi-commit span behavior.
     - **Black-box real-DB integration test `src/rust/crates/fathomdb-engine/tests/slice53_cpu_pacing.rs`** with explicit `[[test]]` entry in `fathomdb-engine/Cargo.toml` (`required-features = ["default-embedder"]`): real Engine + real SQLite + real cached BGE verifying paced CPU ingest, `FATHOMDB_CPU_PACING=0` kill-switch, concurrent `Engine::write` (`SyncMode::Full`) + active projection, and `Threads:` drop-clean close (bound-polled).
   - **GREEN:** Implement `CpuDispatchPacing` + `new_with_pacing` + reserved `proj_queue_capacity` + `has_foreground_pending` + `wait_for_foreground_idle` in `embed_dispatch/core.rs`; `CpuBatchPacingConfig` (default `enabled = false` pending qualification!) in `projection_runtime.rs`; `pack_exact_len_microbatches` + restored uncontended commit order + rate-limited early commit + lifted `uncommitted_indices` panic safety + abort-on-commit-error in `projection_worker.rs`; wire RW chain (`open.rs:2000 -> 2251 -> 2367 & 2599`), keeping `open.rs:3151,3310` `token_lengths_fn = None`.

3. **Commit 3 (`W53-3`) — Qualification harness `slice53_cpu_pacing_qual`, run all 5 empirical gates, record receipts & conditional promotion / `1H-3` parking:**
   - Add `src/rust/crates/fathomdb-engine/examples/slice53_cpu_pacing_qual.rs` + `[[example]]` entry in `fathomdb-engine/Cargo.toml` (`required-features = ["default-embedder"]`).
   - Execute §3.2 commands (`$0.00` spend, offline cached BGE, `taskset -c 0,1,2,3`, `RAYON_NUM_THREADS` unset, fresh process per config, `S53_*` env vars, unpinned paired baseline, `scale-10k.json` full suite if present).
   - Commit `dev/plans/0.8.39/slice-53/results.md` containing raw metrics, corpus provenance, `/proc/self/status` `VmHWM` + peak `Threads:`, affinity proof, SHA-256 of every receipt JSON, and explicit `PASS`/`FAIL` per gate `G-C1`..`G-C5`.
   - **Conditional branch:**
     - **All 5 PASS (and `G-C4` provenance ratified):** Flip Phase-2 default `enabled = true` on `EffectiveEmbedDevice::Cpu` + `CandleBgeEmbedder` (keeping `FATHOMDB_CPU_PACING=0` kill-switch), add a regression test asserting default-on CPU pacing with `env` unset and kill-switch off, and update `parked-decisions-2026-12-17.md` §3 (`1H-3`) + `dev/ROADMAP.md` lines `87,111-116,233-236`. *(If Gate 5 selects `embedder_pool_size = 2`, escalate first; otherwise keep `(2, 5)`.)*
     - **Any gate FAILS:** Leave Phase-1 `enabled = false` default, leave `1H-3` unchanged, mark `PART A: DEFERRED` in `slice-53/results.md`, and escalate findings in the closeout report.

4. **Commit 4 (`W53-4`) — Part B mandatory real downstream consumer checks & `ADR #115` alignment (RED -> GREEN / audit):**
   - Align `ADR #115` §1.1/§2 wording on `mean_vec_byte_eq` (single-worker `write_cursor`-ordered determinism vs multi-worker non-associative summation order, per-vector `to_bits()` / shared-reference-`mean_vec` equivalence across all 10k rows; `P1-1`).
   - Add:
     - `src/rust/crates/fathomdb-cli/tests/slice53_consumer_check.rs` + `#[cfg(test)]` zero-echo `WriteValidation` test inside `src/rust/crates/fathomdb-cli/src/cli/output.rs`
     - `src/rust/crates/fathomdb-mcp/tests/slice53_consumer_check.rs` (including write-enabled `write`/`actuate` `WriteValidationError` check)
     - `src/inspector/tests/integration/slice53_consumer_0839.rs` (wired via `#[path = "../tests/integration/slice53_consumer_0839.rs"] mod slice53_consumer_0839_tests;` in `src/inspector/src/main.rs`, mirroring `parity_0838.rs` at `main.rs:147-149`, with real-BGE seeding/inspect sub-test gated on `#[cfg(feature = "cached-cpu")]`)
   - Run all Part B consumer suites (including real-DB execution of `scripts/release/smoke/registry-sdk.rs` and `local-ci.sh --full-workspace` when prereqs exist); fix any verified downstream integration defect via minimal TDD `RED -> GREEN` (or escalate if blast radius leaves Slice `53`).

### 5.2 Exact Verification Commands

Run in latency order (passing unaltered diagnostics):

```bash
# 1. Static, boundary, lockfile, markdown & doc checks
./scripts/agent-lint.sh
python3 scripts/check-test-target-coverage.py
bash scripts/check-module-boundaries.sh
npx --no-install markdownlint-cli2 dev/plans/0.8.39/slice-53/plan.md dev/plans/0.8.39/slice-53/results.md
./scripts/agent-lint-md.sh
git diff Cargo.lock  # Confirm zero new crates added

# 2. Typecheck & feature-matrix compile (default thin build stays ML-free + Rayon-free)
./scripts/agent-typecheck.sh
cargo check --locked --offline -p fathomdb-embedder -p fathomdb-engine
cargo check --locked --offline -p fathomdb-embedder -p fathomdb-engine --features default-embedder
cargo check --locked --offline -p fathomdb-cli --features default-embedder
cargo check --locked --offline -p fathomdb-mcp --features default-embedder
cargo check --locked --offline -p fathomdb-inspector --no-default-features --features cached-cpu

# 3. Unit, white-box & black-box integration tests via cargo nextest
cargo nextest run --locked --offline -p fathomdb-embedder --features default-embedder
cargo nextest run --locked --offline -p fathomdb-engine --test slice90_embed_dispatch
cargo nextest run --locked --offline -p fathomdb-engine --features test-hooks --lib
cargo nextest run --locked --offline -p fathomdb-engine --features test-hooks --test test_hooks_projections
cargo nextest run --locked --offline -p fathomdb-engine --features default-embedder --test slice53_cpu_pacing
cargo nextest run --locked --offline -p fathomdb-engine --features "slice30-observer test-hooks" --test slice30_d_suite

# 4. 2-core constrained concurrency stress (mandatory before closeout!)
bash scripts/check-low-core-concurrency.sh --require-taskset --target slice90_embed_dispatch
bash scripts/check-low-core-concurrency.sh --require-taskset
taskset -c 0,1 cargo test --locked --offline -p fathomdb-engine --features default-embedder --test slice53_cpu_pacing

# 5. Part B Real Downstream Consumer Checks
# 5a. fathomdb-cli (seeded via fathomdb-engine helper binary; no default-embedder dev-dep on CLI)
FATHOMDB_S53_SEED_BIN=/mnt/data/worktrees/fathomdb-0.8.39-s53/target/release/examples/slice53_cpu_pacing_qual \
  cargo test --locked --offline -p fathomdb-cli --features default-embedder --test slice53_consumer_check
cargo test --locked --offline -p fathomdb-cli --lib
cargo test --locked --offline -p fathomdb-cli --test operator_cli

# 5b. fathomdb-mcp (live stdio JSON-RPC against default-embedder release binary)
cargo build --locked --offline --release -p fathomdb-mcp --features default-embedder
FATHOMDB_S53_MCP_BIN=/mnt/data/worktrees/fathomdb-0.8.39-s53/target/release/fathomdb-mcp \
  cargo test --locked --offline -p fathomdb-mcp --features default-embedder --test slice53_consumer_check
cargo test --locked --offline -p fathomdb-mcp --test field_census --test slice57_real_world_e2e

# 5c. fathomdb-sdk compile check + REAL-DB build-and-run of registry-sdk.rs (write + reopen)
bash scripts/check-release-smoke-sdk-compile.sh
SMOKE_DIR=$(mktemp -d /tmp/fathomdb-s53-sdk-smoke.XXXXXX)
mkdir -p "$SMOKE_DIR/src"
cp scripts/release/smoke/registry-sdk.rs "$SMOKE_DIR/src/main.rs"
cp Cargo.lock "$SMOKE_DIR/Cargo.lock"
cat > "$SMOKE_DIR/Cargo.toml" <<'EOF'
[package]
name = "fathomdb-sdk-s53-real-db-smoke"
version = "0.0.0"
edition = "2021"

[dependencies]
fathomdb-sdk = { path = "/mnt/data/worktrees/fathomdb-0.8.39-s53/src/rust/crates/fathomdb-sdk" }
EOF
cargo run --offline --manifest-path "$SMOKE_DIR/Cargo.toml" --target-dir /mnt/data/worktrees/fathomdb-0.8.39-s53/target -- "$SMOKE_DIR/smoke.fathomdb" write
cargo run --offline --manifest-path "$SMOKE_DIR/Cargo.toml" --target-dir /mnt/data/worktrees/fathomdb-0.8.39-s53/target -- "$SMOKE_DIR/smoke.fathomdb" reopen
rm -rf "$SMOKE_DIR"
cargo test --locked --offline -p fathomdb-sdk

# 5d. fathomdb-inspector (default + cached-cpu + full-workspace local-ci.sh on clean committed tree)
cargo test --locked --offline -p fathomdb-inspector --jobs 1 -- --test-threads=1
cargo test --locked --offline -p fathomdb-inspector --no-default-features --features cached-cpu --jobs 1 -- --test-threads=1
# Only when tree is clean (local-ci.sh:194), candidate path is fresh (:209), and §4.2 prereqs exist:
bash src/inspector/tools/local-ci.sh --full-workspace
```

---

## 6. Independent Adversarial Review Focus & Risks

1. **Review checklist for `TIER_DEEP` diff review:**
   - Zero `Axis E` (`fathomdb-embedder-api`) signature changes; zero governed surface / pin changes (`66` ops / `110` allowlist members intact); zero `default-embedder` dev-dep added to `fathomdb-cli`.
   - `embed_dispatch/core.rs` compiles standalone under `slice90_embed_dispatch.rs` with legacy FIFO capacity unchanged when `priority_fg == false`; reserved `proj_queue_capacity` admits projection even during 100% foreground queue saturation; `consecutive_fg` cannot overflow or wedge; `active_fg + active_proj == active.len()` holds unconditionally in both branches on every lock release and panic unwind path.
   - `uncommitted_indices` lives outside `catch_unwind`; early commit is rate-limited (`>= 8` items or `>= 50 ms`), restores `jobs` index order on uncontended single-tx commits, aborts immediately on `Err`, never double-commits or overwrites committed `Success` rows with `ProjectionPanic`, and leaves `slice30_observer` spans accurate.
   - Private `rayon::ThreadPool` drops cleanly on `Engine::close()` (bound-polled `/proc/self/status` `Threads:`); valid trimmed `RAYON_NUM_THREADS >= 1` always wins; **zero** `build_global()` call in library code.
   - `parked-decisions-2026-12-17.md` (`1H-3`) and `dev/ROADMAP.md` remain untouched unless **all 5** gates (`G-C1`..`G-C5`) empirically `PASS` with honest corpus provenance.
   - `slice53_consumer_check` hits real binaries and real SQLite files — zero mocks, zero echoed sentinel bytes on `WriteValidation`, zero `fdbgc1.` leaks on MCP `expand`, real-DB `registry-sdk.rs` executed (not only `cargo check`), and `UNAVAILABLE` prereqs never disguised as `PASS`.
2. **Rollback:** Revert `W53-1`..`W53-4` cleanly (or set `FATHOMDB_CPU_PACING=0` at runtime with zero rebuild and zero DB re-embedding, because exact-length vectors are byte-identical to `batch = 1` on `x86_64` AVX2!).

---

## 7. Exit Criteria (`DONE` Definition)

- `W53-1` and `W53-2` merged with independent `TIER_DEEP` `APPROVE` and all unit/white-box/proptest/black-box/nextest/2-core concurrency checks exiting `0`.
- `W53-3` empirical `G-C1`..`G-C5` results recorded in `dev/plans/0.8.39/slice-53/results.md` with honest corpus provenance and SHA-256 receipt digests; either all 5 pass and default promotion + `1H-3` parking land cleanly, **or** Part A is cleanly `DEFERRED` with defaults and `1H-3` unchanged.
- `W53-4` `ADR #115` `mean_vec_byte_eq` alignment + Part B real downstream consumer checks (`fathomdb-cli`, `fathomdb-mcp`, real-DB `fathomdb-sdk` smoke, `fathomdb-inspector` + `local-ci.sh` status) pass unconditionally (with any missing host `local-ci.sh` prereqs reported truthfully as `UNAVAILABLE`).
- `0` markdownlint errors across all edited/created `.md` files; zero new crates in `Cargo.lock`; zero schema/DDL/governed-surface drift; `$0.00` paid API spend.
- Coordinator updates `dev/plans/release-state-0.8.39.json` and `dev/plans/runs/STATUS-0.8.39.md` from verified git SHAs. *Rotation checkpoint after `53+55`.*
