---
title: ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking
date: 2026-12-23
target_release: 0.8.39
desc: Slice 53 design backed by Spike 3a (GO_WITH_TWO_REFINEMENTS, seq-456): exact-token-length bucketing (literal L2=0.0 / 0 flips), foreground priority (max_active_proj=1), between-batch yielding with bounded max_consecutive_fg anti-starvation cap, explicit Rayon thread sizing, all 5 promotion gates required before default promotion, and gated permanent 1H-3 post-1.5 int8 ORT parking.
blast_radius: src/rust/crates/fathomdb-engine/src/embed_dispatch/core.rs; src/rust/crates/fathomdb-engine/src/projection_worker.rs; dev/notes/parked-decisions-2026-12-17.md
status: accepted
---

# ADR-0.8.39 — Candle CPU micro-batch pacing and gated `1H-3` `int8` ORT parking

**Status:** accepted as **gated design authority** (HITL Gate 1 `seq-456`, 2026-12-23; Slice `53`). Backed by empirical **Spike `3a`** ([`spike-3a-candle-cpu-batching.md`](../plans/0.8.39/research/spike-3a-candle-cpu-batching.md), verdict `GO_WITH_TWO_REFINEMENTS`). Default promotion — and permanent post-`1.5` parking of `1H-3` `int8` ONNX Runtime (`ort`) in [`dev/notes/parked-decisions-2026-12-17.md`](../notes/parked-decisions-2026-12-17.md) — is **strictly gated** on clearing all five promotion gates below in Slice `53`.

## Context

Unbatched `batch=1` CPU dense projection missed the `0.8.37` `10k / 300s` readiness checkpoint (`7,808 / 10,000` vectors under `taskset -c 0,1,2,3` with `RAYON_NUM_THREADS` unset), while unpaced `C3` `batch=64` FIFO batching caused catastrophic foreground head-of-line blocking (`360.43 ms` p95 on `short10k`; `23,242.77 ms` p95 / `30,002.34 ms` max and `7.68 GiB` RSS on `mixed`).

Spike `3a` measured pure-Rust Candle CPU token-budgeted micro-batching (`b8/t256` and `b16/t512`) with foreground priority, `max_active_proj = 1`, and between-micro-batch yielding:

- **`short10k` (`10,000` synthetic rows, `47.65 B` mean, `RAYON_NUM_THREADS=4`, unpinned):** `98.22 s` (`101.81 items/s`, `269.09 MiB` `VmHWM`, `-37.2%` CPU vs. baseline `105.43 s`), Gate 2 mixed p95 **`18.94 ms`** (vs. `C3`'s `360.43 ms` and Baseline's `19.62 ms`).
- **`mixed` (`500` rows, `240.9 B` mean, 5% `>512`-token):** `17.35 s` (`28.83 items/s`, `267.91 MiB` `VmHWM` vs. `C3`'s `7,861.49 MiB`), Gate 2 mixed p95 **`17.98 ms`** (vs. `C3`'s `23,242.77 ms`).
- **Equivalence isolation:** Same-length unpadded batches (`B = 2, 4, 8, 16, 32`) achieved literal **`max_l2 = 0.0` / `0` flips**, whereas right-padded byte-sorted batches introduced `1–2 ULP` accumulation diffs (`max_l2 = 7.87e-7–1.02e-6`, `1–2` uncentered flips at `~1e-8` across 3.84M bits, `0` centered flips).

Five empirical caveats remain open from Spike `3a` and **must** be closed before changing defaults.

## Decision

### 1. Slice `53` Pacing & Equivalence Architecture

1. **Exact-token-length bucketing (zero padding tokens):**
   - Replace Spike `3a`'s approximate byte-length sorting with **exact token-length bucketing**: group queued projection items into a micro-batch **only** when their post-truncation token lengths `L` are identical (zero right-padding, zero attention-mask padding accumulation).
   - Singleton token lengths dispatch via `embed()` (`B = 1`).
   - Guarantees literal **`L2 = 0.0`** (`to_bits()` equality), **`0` uncentered sign flips**, **`0` centered sign flips** (evaluated against a single shared reference `mean_vec`), and **`0` rank changes** relative to `batch = 1` across all `10,000` stored SQLite rows on empirically verified `x86_64` AVX2. Byte-identical `mean_vec` (`mean_vec_byte_eq == true`) holds strictly on single-worker `write_cursor`-ordered runs (`scheduler_runtime_threads = 1`); on multi-worker runs (`scheduler_runtime_threads >= 2`), `mean_vec_byte_eq` is reported as informational because concurrent worker commit completion order permutes non-associative floating-point summation in `MeanAccumulator`.
2. **Foreground priority queue & `max_active_proj = 1`:**
   - Partition dispatch queues into `waiting_fg` (`One`/`Batch`) and `waiting_proj` (`ProjectionOne`/`ProjectionBatch`); workers always drain foreground work first.
   - Cap concurrent background projection forward passes at **`max_active_proj = 1`**, reserving the remaining worker slot for instant foreground pickup and preventing competing GEMMs from thrashing Rayon threads.
3. **Between-micro-batch yielding with bounded `max_consecutive_fg` anti-starvation cap:**
   - Projection workers check shutdown and wait for foreground idle between micro-batches.
   - Enforce an explicit bounded **`max_consecutive_fg`** anti-starvation ceiling (or bounded yield duty-cycle) so a continuous foreground query burst cannot starve background projection commits indefinitely.
4. **Explicit Rayon thread sizing:**
   - Size Candle's Rayon thread count explicitly to the process's usable core envelope rather than defaulting to spawning 24 threads on a 4-core affinity or shared host.
5. **Recommended starting parameters:** `max_batch = 8` (or `16`), `token_budget = 256` (or `512`), `scheduler_runtime_threads = 2`, `embedder_pool_size = 2`, `max_active_proj = 1`, exact-token-length bucketing, foreground priority, and bounded `max_consecutive_fg` yield ceiling.

### 2. Five Mandatory Slice `53` Promotion Gates (Closing Spike `3a` Caveats)

Default promotion in Slice `53` is **blocked** until all five gates pass end-to-end on real SQLite stores:

| # | Spike `3a` Caveat | Required Slice `53` Promotion Gate |
| --- | --- | --- |
| **1** | End-to-end `short10k` used byte-length padding (`1,204` rows `L2 > 0`, `max_l2 = 7.87e-7`, `1` uncentered flip); literal `L2 = 0.0` was measured only on 5 isolated `gate4` shapes (`B = 2..32`). | End-to-end exact-token-length-bucketed run verifies literal **`L2 = 0.0`** (`to_bits()` equality), **`0` uncentered flips**, **`0` centered flips** (against one shared reference `mean_vec`), and **`0` rank changes** across **all `10,000` stored SQLite rows** (on empirically verified `x86_64` AVX2), plus byte-identical `mean_vec` on single-worker `write_cursor`-ordered runs (`scheduler_runtime_threads = 1`; multi-worker `mean_vec_byte_eq` informational due to non-associative commit-order summation). |
| **2** | `mixed` Gate 1/3 ran only `500` rows (`28.83 items/s` vs. baseline `37.05`, extrapolating to `~347 s` at 10k). | Measure full-scale `mixed` throughput and peak RSS (`VmHWM`) with exact-token-length bucketing and document bounded worst-case behavior vs. `batch = 1` and `C3`. |
| **3** | `mixed` Gate 2 committed `0` background rows during the `2.27 s` continuous foreground query burst before adding an anti-starvation cap. | Sustained continuous-burst `mixed` Gate 2 run proves **non-zero durable background projection commits** under the bounded `max_consecutive_fg` cap while preserving interactive foreground p95 without HoL spikes. |
| **4** | `short10k` is synthetic (`47.65 B` mean), not `scale-10k.json`, and Gate 2 ran `4,000` background rows. | Run `10k / 300s` dense readiness + sustained-contention Gate 2 against `scale-10k.json` (or ratified representative corpus) with `10,000` rows `up_to_date` and `pending_count = 0`. |
| **5** | Spike `3a` ran unpinned (`RAYON_NUM_THREADS=4` on 24 logical CPUs), not `taskset -c 0,1,2,3`. | Run **`taskset -c 0,1,2,3`** 4-core-pinned end-to-end proof with explicit Rayon sizing clearing `10k / 300s`, foreground p95, and bounded `VmHWM` RSS (plus `scripts/check-low-core-concurrency.sh`). |

If any gate fails, Slice `53` retains the previous default (or ships strictly opt-in behind configuration) and escalates the failing measurement instead of promoting blindly.

### 3. Permanent `1H-3` Post-`1.5` `int8` ORT Parking

- `int8` ONNX Runtime (`ort`) remains **strictly internal/evaluation-only** (`ADR-0.8.16 #98` historical; production admission closed by `ADR-0.8.28 #67`).
- **Only after** Slice `53` passes all five promotion gates above, formally update `dev/notes/parked-decisions-2026-12-17.md` §3 (`1H-3`) to record **permanent post-`1.5` parking** of cross-platform `int8` ORT distribution — eliminating C++ `libonnxruntime` dynamic-linking, glibc, licensing, and VNNI/non-VNNI saturation risk across all 5 Tier-1 platforms without breaking existing-store vector profile identity.

## Consequences

- Pure-Rust Candle gains bounded latency, low RSS, and bit-exact equivalence once exact-token-length bucketing, explicit Rayon sizing, and `max_consecutive_fg` clear Slice `53`.
- No existing-store re-embedding or embedder profile identity churn is required.
- Production `int8` ORT distribution stays permanently parked post-`1.5` once Slice `53` clears all five gates.
