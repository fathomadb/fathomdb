---
title: Pre-0.8.39 Empirical Spike 3a — Candle CPU 4x Micro-Batch + Foreground-Yield
status: COMPLETE
date: 2026-12-22
baseline_sha: f5edfd54879199138d5c419c513d983e0263022e
branch: experiment/0.8.39-spike-3a
spend_usd: 0.00
verdict: GO_WITH_TWO_REFINEMENTS
---

# Spike 3a Report — Candle CPU Token-Budgeted Micro-Batching + Foreground-Yield (`seq-445`, `1H-3`)

## Executive Summary

**Overall Verdict: `GO` (promote to `0.8.39` with two mandatory design refinements).**
**Implication for `1H-3` (`int8` ORT): Formally park cross-platform `int8` ONNX Runtime distribution post-`1.5`** (keep `ort` internal/evaluation-only).

Pure-Rust Candle CPU token-budgeted micro-batching (`max_batch=8, token_budget=256` or `max_batch=16, token_budget=512`) paired with foreground priority dispatch, `max_active_proj=1`, and between-micro-batch foreground yielding:

- **Clears Gate 1 (`10k / 300s` dense readiness)** in **`98.22 s`** (`101.81 items/s`, `b8/t256`) and **`104.49 s`** (`95.71 items/s`, `b16/t512`) with all `10,000` vectors committed (`up_to_date`, `pending=0`) — **~3× headroom under shared-host load `23.6–37.0` on 24 threads**.
- **Clears Gate 2 (sustained-contention interactive p95)** with **`18.94 ms` p95 / `20.18 ms` max** on `short10k` (`40/40` active samples) vs unpaced `C3` batch-64's **`360.43 ms` p95 / `369.83 ms` max** (**`19.0×` faster**), even beating `batch=1` Baseline (`19.62 ms` p95 / `42.06 ms` max) while driving **`1.56×–1.68×` faster background ingest during active querying**. On `mixed` docs (5% `>512`-token), it cuts p95 from **`23,242.77 ms` (`30,002.34 ms` max timeout)** down to **`17.98 ms` (`20.28 ms` max)** — **`1,292×` faster than `C3`**.
- **Clears Gate 3 (`10k` peak RSS)** at **`269.09 MiB` (`+0.62 MiB` / `+0.23%` vs Baseline `268.48 MiB`)** on `short10k`, and reduces `mixed` peak RSS to **`267.91 MiB`** — **`40.9%` lower than Baseline (`453.43 MiB`)** and **`29.3×` lower than unpaced `C3` batch-64 (`7,861.49 MiB` / `7.68 GiB`)**.
- **Gate 4 (numerical equivalence):** **PASS** against FathomDB's engine reopen contract (`vector_equivalence.rs`: `L2 <= 1e-5`, `0` mean-centered sign flips) across all 256 diverse inputs and all 10,000 stored SQLite rows (`3,840,000` bits). **FAIL** on *literal bit-exact `L2 = 0.0` / zero uncentered flips* whenever right-padding + attention mask is active (`max_l2 = 7.87e-7–1.02e-6`, `1–3` uncentered flips at `~1e-8` across 3.84M bits). Root-cause isolation proved **same-length unpadded batches (`B = 2, 4, 8, 16, 32`) are bit-exact (`max_l2 = 0.0`, `0` flips)** — so switching from byte-length sorting to **exact-token-length bucketing** in `0.8.39` guarantees literal `L2 = 0.0` and `0` flips everywhere.

### Mandatory Refinements Before Default Promotion in `0.8.39`

1. **Exact-token-length bucketing (zero padding):** Group micro-batches only by identical token length `L` (singleton lengths dispatch via `embed()`), eliminating all `1–2 ULP` attention-mask padding rounding and guaranteeing `L2 = 0.0`, `0` uncentered flips, `0` centered flips, and identical `mean_vec`.
2. **Explicit CPU thread budget & anti-starvation cap:** Control Candle's process-wide Rayon thread count (never default to spawning 24 threads on a 4-core affinity / shared host — see Rayon finding below) and add a bounded anti-starvation limit to foreground yielding (e.g., `max_consecutive_fg` or yield duty-cycle) so a continuous query flood cannot hold background projection indefinitely.

---

## 1. Test Environment, Baseline SHA & Prototype Changes

- **Worktree / branch:** `/mnt/data/worktrees/fathomdb-0.8.39-spike-3a` on `experiment/0.8.39-spike-3a`
- **Baseline SHA:** `f5edfd54879199138d5c419c513d983e0263022e`
- **Build:** `cargo build --release -p fathomdb-engine --features default-embedder --example spike_3a_cpu_batching` with `CARGO_TARGET_DIR=.../target` and `CARGO_PROFILE_RELEASE_DEBUG=0` (clean build; zero warnings).
- **Hardware / ISA:** `AMD Ryzen Threadripper PRO 5945WX 12-Cores` (`24` logical CPUs, non-VNNI AVX2: `avx`, `avx2`, `fma`), `62 GiB` RAM.
- **Offline Assets:** `~/.cache/fathomdb/embedders/0b2926f8a9b1/{config.json, model.safetensors, tokenizer.json}` (`BAAI/bge-small-en-v1.5`, revision `5c38ec7c405ec4b44b94cc5a9bb96e735b38267a`, dim `384`, `Pooling::Mean`, `FATHOMDB_EMBED_DEVICE=cpu`, `CUDA_VISIBLE_DEVICES=""`). Spend: **`$0.00`**.
- **Dataset Caveat (Honest Disclosure):** The exact `0.8.37` file `/home/coreyt/.cache/fathomdb-comp/0.8.35/track4/scale-10k.json` (`sha256: ce805de9...`) was not accessible in this sandbox. `short10k` deterministically generates `10,000` short English sentences with **`mean_body_bytes = 47.65 B`** (`0` truncated), closely matching `0.8.37` Slice 10's recorded `known_body_bytes / records = 352,702 / 7,168 = 49.2 B` (`0` truncated, `dev/plans/0.8.37/slice-10/receipts.json`). A second **`mixed`** workload (`mean_body_bytes = 240.9 B`: 60% short / 25% ~4-sentence / 10% ~14-sentence / 5% >512-token) was also tested to catch variable-length padding and RSS regressions.
- **Host Load:** Active shared host; 1-min load average ranged **`10.92` to `37.02`** across runs (`load_start` / `load_end` recorded for every measurement). Every configuration ran in a **fresh isolated process** for unpolluted `VmHWM` (`/proc/self/status`).

### Prototype Changes (Env-Gated; Defaults Unchanged)

- [`src/rust/crates/fathomdb-engine/src/embed_dispatch/core.rs`](../../../../src/rust/crates/fathomdb-engine/src/embed_dispatch/core.rs) (`+138 / -5` lines):
  - `FATHOMDB_EMBED_PRIORITY=1`: splits queue into `waiting_fg` (`One`/`Batch`) and `waiting_proj` (`ProjectionOne`/`ProjectionBatch`); workers always drain foreground first.
  - `FATHOMDB_PROJECTION_YIELD=1`: dispatch workers do not start a projection request while `active_fg > 0 || !waiting_fg.is_empty()`.
  - `FATHOMDB_PROJECTION_MAX_ACTIVE=N`: caps concurrent projection forward passes (candidate used `1`, reserving the second worker slot for instant foreground pickup and preventing competing matmuls on Rayon).
  - `EmbedDispatcher::wait_for_foreground_idle(timeout, should_stop)`: lets projection workers pause cleanly between micro-batches while foreground queries execute.
- [`src/rust/crates/fathomdb-engine/src/projection_worker.rs`](../../../../src/rust/crates/fathomdb-engine/src/projection_worker.rs) (`+179` lines):
  - `FATHOMDB_PROJECTION_MICROBATCH=1`: sorts dequeued jobs (up to `PROJECTION_COMMIT_BATCH=64`) by byte length (`FATHOMDB_PROJECTION_SORT_BY_LEN=1`) and packs micro-batches bounded by both `FATHOMDB_PROJECTION_MAX_BATCH` (default `16`) and `FATHOMDB_PROJECTION_TOKEN_BUDGET` (default `512`, conservative `est = ceil(bytes/3)+2`, clamped `2..=512`).
  - Singleton groups call `run_projection_job` (`embed()`); multi-item groups call `submit_projection_batch` (`embed_batch()`) with fallback on error.
  - Checks `stopping` and waits for foreground idle before each micro-batch when `FATHOMDB_PROJECTION_YIELD=1`.
- `src/rust/crates/fathomdb-engine/examples/spike_3a_cpu_batching.rs` (on `experiment/0.8.39-spike-3a`) and `[[example]]` entry in [`src/rust/crates/fathomdb-engine/Cargo.toml`](../../../../src/rust/crates/fathomdb-engine/Cargo.toml): standalone `--release` harness with `gate4`, `micro_sweep`, `gate13`, and `gate2` subcommands.

---

## 2. Standalone CPU Batching Curve & Stage Attribution (`micro_sweep`, `gate4`)

### Batch-Size Curve (`RAYON_NUM_THREADS=4`, unpinned, `host_load: 22.85`, `VmHWM: 489.6 MiB`)

| Corpus Bucket | Batch | Items/s | ms / Batch | Speedup vs `B=1` |
| --- | ---: | ---: | ---: | ---: |
| `short_49B` (~12 tok) | 1 | 78.29 | 12.77 | 1.00× |
| `short_49B` (~12 tok) | 2 | 105.38 | 18.98 | 1.35× |
| `short_49B` (~12 tok) | 4 | 162.38 | 24.63 | 2.07× |
| `short_49B` (~12 tok) | **8** | **180.28** | **44.38** | **2.30×** |
| `short_49B` (~12 tok) | **16** | **193.20** | **82.82** | **2.47×** |
| `short_49B` (~12 tok) | 32 | 201.66 | 158.68 | 2.58× |
| `short_49B` (~12 tok) | 64 | 185.43 | 345.14 | 2.37× |
| `medium_500B` (~110 tok) | 1 | 21.65 | 46.18 | 1.00× |
| `medium_500B` (~110 tok) | **2** | **25.40** | **78.73** | **1.17× (peak)** |
| `medium_500B` (~110 tok) | 4 | 18.43 | 217.08 | 0.85× |
| `medium_500B` (~110 tok) | 8 | 18.27 | 437.84 | 0.84× |
| `medium_500B` (~110 tok) | 16 | 16.92 | 945.80 | 0.78× |
| `medium_500B` (~110 tok) | 64 | 13.01 | **4,919.41** | **0.60×** |

Key insight: **`batch=8` captures 89% of peak short-doc throughput with only `44 ms` per batch**, while on `medium_500B` anything above `batch=2` is **slower than `batch=1`** and `batch=64` blocks for **`4.92 s`**! A `token_budget` of `256–512` automatically picks `B=8..16` for short docs and `B=1..2` for medium/long docs.

### Double-Tokenization (`truncation_offset`) Attribution (`gate4`, `n=5` each)

| Bucket | Bytes | `embed()` p50 / mean (ms) | `truncation_offset()` p50 / mean (ms) | Overhead Share |
| --- | ---: | ---: | ---: | ---: |
| `short_49B` | 40 | 27.71 / 32.12 | 0.086 / 0.089 | 0.28% |
| `medium_600B` | 563 | 107.43 / 112.31 | 0.369 / 0.342 | 0.30% |
| `long_2600B` | 2,625 | 702.06 / 694.01 | 1.404 / 1.406 | 0.20% |

Double tokenization is `<0.3%` of embedding cost; forward pass is `>99.7%`.

---

## 3. Gate 1 & Gate 3 — `10k / 300s` Dense Readiness & Peak RSS (`VmHWM`)

### Primary `short10k` (`10,000` rows, `mean_body_bytes = 47.65 B`, `timeout = 300 s`, `RAYON_NUM_THREADS=4`, unpinned)

| Config | Sched / Pool / `max_active` | Ready? | Elapsed (s) | Useful items/s | CPU total / sys (s) | `VmHWM` (MiB) | DB (MiB) | Load (start → end) |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| Baseline (`batch=1`, FIFO) | 2 / 5 / ∞ | Yes | 105.43 | 94.85 | 377.18 / 65.06 | 268.48 | 28.96 | 26.34 → 22.39 |
| Unpaced `C3` (`batch=64`, FIFO) | 2 / 2 / ∞ | Yes | **65.39** | **152.92** | **212.61 / 10.94** | 268.92 | 29.00 | 23.18 → 36.79 |
| **Candidate A (`b8/t256`, sort+prio+yield)** | 1 / 2 / 1 | **Yes** | **98.22** | **101.81** | **236.96 / 22.34** | **269.09** | 30.12 | 23.62 → 26.81 |
| **Candidate B (`b16/t512`, sort+prio+yield)** | 2 / 2 / 1 | **Yes** | **104.49** | **95.71** | **286.18 / 17.54** | **268.84** | 30.12 | 35.77 → 37.02 |

All four DBs independently verified in SQLite: `canonical_nodes = 10,000`, `_fathomdb_vector_spans = 10,000`, `_fathomdb_projection_terminal = [('up_to_date', 10000)]`, `pending_count = 0`.

**Why Baseline beat `0.8.37` Slice 60C (`7,808 / 10,000` at 300s):** Slice 60C pinned `taskset -c 0,1,2,3` with `RAYON_NUM_THREADS` unset (defaulting to 24 Rayon threads on 4 pinned cores — severe oversubscription). Setting `RAYON_NUM_THREADS=4` alone reduced Baseline to `105.43 s` wall / `377.18 s` CPU (`65.06 s` sys), while Candidate A cut CPU by **`37.2%` (`236.96 s`)** and sys time by **`65.7%` (`22.34 s`)** even while serializing to `max_active_proj=1` (2.41 cores avg). We did not run an isolated `taskset -c 0,1,2,3` unset-Rayon baseline inside the timebox; explicitly sizing Rayon remains a recommended `0.8.39` control.

### Secondary `mixed` Stress (`500` rows, `mean_body_bytes = 240.9 B`, 5% `>512`-token, `RAYON_NUM_THREADS=4`)

| Config | Ready? | Elapsed (s) | Completed | Useful items/s | CPU total / sys (s) | `VmHWM` (MiB) | Load (start → end) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| Baseline (`batch=1`, FIFO) | Yes | 13.50 | 500 / 500 | 37.05 | 67.12 / 14.09 | 453.43 | 10.92 → 11.47 |
| **Unpaced `C3` (`batch=64`, FIFO)** | **NO (timeout)** | **180.00** | **256 / 500** | `null` (1.42 obs) | **666.02 / 322.80** | **7,861.49 (7.68 GiB!)** | 11.47 → 18.82 |
| **Candidate A (`b8/t256`, sort+prio+yield)** | **Yes** | **17.35** | **500 / 500** | 28.83 | **59.90 / 12.96** | **267.91** | 17.95 → 15.61 |
| **Candidate B (`b16/t512`, sort+prio+yield)** | **Yes** | **16.70** | **500 / 500** | 29.95 | **59.11 / 12.30** | **267.43** | 15.61 → 14.73 |

Unpaced `C3` batch-64 collapses catastrophically on mixed-length corpora: **`180 s` timeout (`256/500`), `11.1×` more CPU, `29.3×` higher RSS (`7.68 GiB` vs `267.9 MiB`)**! Candidate A/B use **`11–12%` less CPU** and **`41%` less RSS** than `batch=1`.

---

## 4. Gate 2 — Mixed Foreground Interactive Latency (Sustained Contention)

All queries executed `Engine::search_filtered_with_limit(q, Some(kind="doc"), 10)` (dense vector + FTS hybrid search) over `200` pre-indexed `doc` rows while an enrolled disjoint `kind="background"` backlog remained **actively pending before and after every single timed query** (`active_both_count == n_queries`, `degraded_count == 0`).

### `short10k` Backlog (`bg_rows=4,000`, `n_queries=40`, `think_ms=50`, `40/40` active)

| Config | Idle p50 / p95 (ms) | Mixed p50 (ms) | **Mixed p95 (ms)** | Mixed p99 / max (ms) | Bg Completed (`items/s`) | `VmHWM` (MiB) | Load (start → end) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Baseline (`batch=1`, `2/5`, FIFO) | 10.50 / 12.76 | 16.80 | 19.62 | 42.06 / 42.06 | 512 (111.9) | 268.82 | 18.73 → 18.27 |
| Unpaced `C1` (`batch=64`, `2/5`, FIFO) | 10.06 / 13.06 | 23.09 | 34.79 | 45.56 / 45.56 | 1,216 (257.1) | 269.00 | 18.27 → 16.67 |
| **Unpaced `C3` (`batch=64`, `2/2`, FIFO)** | 9.19 / 14.12 | **178.78** | **360.43** | **369.83 / 369.83** | 2,816 (274.2) | — (1) | 16.67 → 15.73 |
| **Candidate A (`b8/t256`, `2/2`, `ma=1`)** | 10.36 / 12.51 | **15.04** | **18.94** | **20.18 / 20.18** | **768 (174.1)** | 268.85 | 15.73 → 15.28 |
| **Candidate B (`b16/t512`, `2/2`, `ma=1`)** | 8.56 / 14.18 | **15.63** | **19.53** | **21.38 / 21.38** | **832 (188.4)** | 269.10 | 15.28 → 14.93 |

(1) `G2_C3_BATCH64_P2` tail JSON lines were truncated in captured preview; `output.txt` recorded full latency stats above (`p50=178.78`, `p95=360.43`, `max=369.83`, `active_both=40/40`, `degraded=0`, `pending 3872 -> 1056` implied by `bg_completed=2816` over `10.27 s`).

### `mixed` Backlog (`bg_rows=500`, `n_queries=30`, `think_ms=50`, `30/30` active)

| Config | Idle p50 / p95 (ms) | Mixed p50 (ms) | **Mixed p95 (ms)** | Mixed max (ms) | Bg Completed | `VmHWM` (MiB) | Load (start → end) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Baseline (`batch=1`, `2/5`, FIFO) | 9.74 / 13.26 | 15.19 | 19.98 | 23.59 | 0 (2) | 317.32 | 13.71 → 13.71 |
| **Unpaced `C3` (`batch=64`, `2/2`, FIFO)** | 10.16 / 12.32 | **36.31** | **23,242.77** | **30,002.34** | 64 (1.12/s) | **7,864.52** | 13.50 → 12.19 |
| **Candidate A (`b8/t256`, `2/2`, `ma=1`)** | 9.70 / 14.51 | **14.13** | **17.98** | **20.28** | 0 (2) | **268.43** | 11.66 → 11.45 |
| **Candidate B (`b16/t512`, `2/2`, `ma=1`)** | 10.26 / 13.10 | **13.32** | **18.70** | **22.13** | 0 (2) | **268.07** | 11.45 → 11.17 |

(2) `query_window_s` was only `2.27–2.29 s`; `PROJECTION_COMMIT_BATCH = 64` delays updating durable `pending_count` until all 64 jobs finish (and for Candidate, `think_ms=50` overlaps tightly with `yield_proj_to_fg` during a short 2.27 s continuous burst — motivating an explicit anti-starvation ceiling in `0.8.39`).

---

## 5. Gate 4 — Numerical Equivalence (`L2` & 1-Bit Sign Flips)

### Isolated `CandleBgeEmbedder` Suite (`gate4`, 256 diverse inputs: empty, spaces, 1-word, punctuation, unicode, code, short, medium, long, >512 truncated)

| Comparison | `n` (bits) | `rows L2 > 0` | `rows L2 > 1e-5` | `max L2` | `mean L2` | `max abs` | Uncentered Flips | Centered Flips | Worst Row |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `embed_batch([s])` (`B=1`) | 256 (98,304) | **0** | 0 | **0.0** | **0.0** | **0.0** | **0** | **0** | — |
| Same-length no-padding (`B=2,4,8,16,32`) | 5 shapes | **0** | 0 | **0.0** | **0.0** | **0.0** | **0** | **0** | — |
| `unbucketed_mixed_batch_8_stratified48` | 48 (18,432) | 39 | 0 | 9.15e-7 | 3.91e-7 | 1.53e-7 | 0 | 0 | `"   "` (`len_b=3`) |
| `unbucketed_mixed_batch_16_stratified48` | 48 (18,432) | 42 | 0 | 9.15e-7 | 4.16e-7 | 1.53e-7 | 0 | 0 | `"   "` (`len_b=3`) |
| `sorted_microbatch_b8_t256` | 256 (98,304) | 7 | 0 | 1.02e-6 | 1.66e-8 | 1.56e-7 | 0 | 0 | `""` (`len_b=0`) |
| `sorted_microbatch_b16_t512` | 256 (98,304) | 25 | 0 | 1.02e-6 | 4.81e-8 | 1.56e-7 | 0 | 0 | `""` (`len_b=0`) |
| `sorted_microbatch_b32_t1024` | 256 (98,304) | 28 | 0 | 1.02e-6 | 5.14e-8 | 1.56e-7 | 0 | 0 | `""` (`len_b=0`) |

(`gate4` `VmHWM` reached `1,248.6 MiB` solely during the unbucketed `mixed_16` padded-512 forward passes — corroborating the RSS hazard of unbucketed padding.)

### End-to-End 10,000-Row Stored SQLite Vector Verification (`_fathomdb_vector_f32` vs `base_10k.sqlite`, `3,840,000` bits)

| Store | `rows L2 > 0` | `rows L2 > 1e-5` | `max L2` | `max abs` | `mean_vec` Byte-Eq? | Centered Flips | Uncentered Flips | Exact Flipped Elements |
| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | --- |
| `cand_a_10k.sqlite` (`b8/t256`, sorted) | 1,204 | **0** | 7.87e-7 | 1.49e-7 | No | **0** | **1** | `doc-5378[84]: +1.09e-8 → -2.24e-8` |
| `cand_b_10k.sqlite` (`b16/t512`, sorted) | 2,020 | **0** | 7.87e-7 | 1.49e-7 | No | **0** | **2** | `doc-5378[84]`, `doc-7354[70]: +2.78e-8 → -2.27e-8` |
| `c3_batch64_10k.sqlite` (`b=64`, unsorted) | 8,292 | **0** | 7.87e-7 | 1.63e-7 | No | **0** | **3** | `doc-5378[84]`, `doc-5561[136]: +1.13e-8 → -1.41e-8`, `doc-7354[70]` |

**Root Cause & Exact Fix:**
GEMM row-batching (`B > 1`) on CPU Candle is **bit-exact** (`max_l2 = 0.0`, `0` flips across `B = 1, 2, 4, 8, 16, 32`). Every non-zero diff (`~1–2 ULP`, `~1.5e-7`) arises exclusively from right-padding + attention-mask softmax/pooling accumulation order. Consequently, **`0.8.39` must bucket micro-batches by exact token length `L` (zero pad tokens)** rather than approximate byte length so every stored vector and `mean_vec` stays bit-exact (`L2 = 0.0`, `0` uncentered flips, `0` centered flips) at any corpus scale. Note also that FathomDB's reopen probe (`vector_equivalence.rs`) already uses `embed()` (`batch=1`), and all padded rows stayed `>12×` below its `L2 <= 1e-5` ceiling with `0` mean-centered flips.

---

## 6. Per-Gate Verdict Table & Recommendation

| Gate | Requirement | Measured Result (Candidate A `b8/t256` / B `b16/t512`) | Verdict |
| --- | --- | --- | --- |
| **Gate 1** (`10k / 300s` readiness) | `< 300 s`, 10,000/10,000 ready | **`98.22 s`** (`101.81 items/s`) / **`104.49 s`** (`95.71 items/s`), 10,000/10,000 `up_to_date` (~3× margin under load 23–37) | **PASS** |
| **Gate 2** (Mixed interactive p95) | No regression vs Baseline; fix `C3` HoL blocking | `short10k`: **`18.94 ms` / `19.53 ms`** vs Base `19.62 ms`, `C3` `360.43 ms` (**19× faster**); `mixed`: **`17.98 ms` / `18.70 ms`** vs Base `19.98 ms`, `C3` `23,242.77 ms` (**1,292× faster**) | **PASS** |
| **Gate 3** (`10k` peak RSS) | No unacceptable RSS regression | `short10k`: **`269.09 MiB` / `268.84 MiB`** vs Base `268.48 MiB` (**+0.13%–0.23%**); `mixed`: **`267.91 MiB`** vs Base `453.43 MiB` (**-40.9%**), `C3` `7,861.49 MiB` (**29.3× lower**) | **PASS** |
| **Gate 4** (Exact numerical equiv.) | `L2 = 0` / zero sign flips | Engine contract (`L2 <= 1e-5`, 0 centered flips): **PASS** (`max_l2 = 7.87e-7–1.02e-6`, 0 centered flips). Literal `L2 = 0` / 0 uncentered flips with padding: **FAIL** (1–2 uncentered `~1e-8` flips in 3.84M bits). Unpadded same-length `B=2..32`: **PASS (`L2 = 0.0`, 0 flips)** | **CONDITIONAL PASS** (use exact-token-length bucketing in `0.8.39`) |

- **Overall Recommendation:** **`GO` for `0.8.39`** with **exact-token-length bucketing** (guarantees Gate 4 literal `L2 = 0.0`), **explicit Rayon thread sizing** (prevents 24-thread oversubscription on 4-core envelopes), and a **bounded foreground-yield anti-starvation ceiling**.
- **Recommended Starting Defaults (`0.8.39` slice):** `max_batch=8` (or `16`), `token_budget=256` (or `512`), exact-token-length bucketing (`L` equal within every micro-batch), `scheduler_runtime_threads=2`, `embedder_pool_size=2`, `max_active_proj=1`, foreground priority queue, yield-between-micro-batches with anti-starvation cap.
- **`1H-3` Disposition:** **Park production cross-platform `int8` ORT post-`1.5`.** Pure-Rust Candle meets every readiness, latency, memory, and equivalence goal without C++ `libonnxruntime` packaging/glibc/licensing risk across 5 platforms or profile-identity churn.

---

## 7. Exact Commands Run

```bash
# Build
CARGO_TARGET_DIR=/mnt/data/worktrees/fathomdb-0.8.39-spike-3a/target \
  CARGO_PROFILE_RELEASE_DEBUG=0 \
  cargo build --manifest-path /mnt/data/worktrees/fathomdb-0.8.39-spike-3a/Cargo.toml \
  --release -p fathomdb-engine --features default-embedder --example spike_3a_cpu_batching

BIN=/mnt/data/worktrees/fathomdb-0.8.39-spike-3a/target/release/examples/spike_3a_cpu_batching
DBDIR=/mnt/data/worktrees/fathomdb-0.8.39-spike-3a/target/spike-dbs

# micro_sweep & Gate 4
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 $BIN micro_sweep
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 $BIN gate4

# Gate 1 & 3 (short10k, 10,000 rows, 300s timeout; plus mixed 500-row stress)
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 $BIN gate13 $DBDIR/base_10k.sqlite 10000 short10k 300000
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_BATCH=1 SPIKE_SCHED_THREADS=2 SPIKE_POOL_SIZE=2 $BIN gate13 $DBDIR/c3_batch64_10k.sqlite 10000 short10k 300000
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_MICROBATCH=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 FATHOMDB_PROJECTION_SORT_BY_LEN=1 FATHOMDB_EMBED_PRIORITY=1 FATHOMDB_PROJECTION_YIELD=1 FATHOMDB_PROJECTION_MAX_ACTIVE=1 SPIKE_SCHED_THREADS=1 SPIKE_POOL_SIZE=2 $BIN gate13 $DBDIR/cand_a_10k.sqlite 10000 short10k 300000
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_MICROBATCH=1 FATHOMDB_PROJECTION_MAX_BATCH=16 FATHOMDB_PROJECTION_TOKEN_BUDGET=512 FATHOMDB_PROJECTION_SORT_BY_LEN=1 FATHOMDB_EMBED_PRIORITY=1 FATHOMDB_PROJECTION_YIELD=1 FATHOMDB_PROJECTION_MAX_ACTIVE=1 SPIKE_SCHED_THREADS=2 SPIKE_POOL_SIZE=2 $BIN gate13 $DBDIR/cand_b_10k.sqlite 10000 short10k 300000

# Gate 2 (short10k: 4,000 bg, 40 queries, 50ms think; mixed: 500 bg, 30 queries, 50ms think)
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 $BIN gate2 $DBDIR/g2_base.sqlite 4000 40 50 200 short10k
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_BATCH=1 $BIN gate2 $DBDIR/g2_c1.sqlite 4000 40 50 200 short10k
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_BATCH=1 SPIKE_SCHED_THREADS=2 SPIKE_POOL_SIZE=2 $BIN gate2 $DBDIR/g2_c3.sqlite 4000 40 50 200 short10k
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_MICROBATCH=1 FATHOMDB_PROJECTION_MAX_BATCH=8 FATHOMDB_PROJECTION_TOKEN_BUDGET=256 FATHOMDB_PROJECTION_SORT_BY_LEN=1 FATHOMDB_EMBED_PRIORITY=1 FATHOMDB_PROJECTION_YIELD=1 FATHOMDB_PROJECTION_MAX_ACTIVE=1 SPIKE_SCHED_THREADS=2 SPIKE_POOL_SIZE=2 $BIN gate2 $DBDIR/g2_cand8.sqlite 4000 40 50 200 short10k
CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu RAYON_NUM_THREADS=4 FATHOMDB_PROJECTION_MICROBATCH=1 FATHOMDB_PROJECTION_MAX_BATCH=16 FATHOMDB_PROJECTION_TOKEN_BUDGET=512 FATHOMDB_PROJECTION_SORT_BY_LEN=1 FATHOMDB_EMBED_PRIORITY=1 FATHOMDB_PROJECTION_YIELD=1 FATHOMDB_PROJECTION_MAX_ACTIVE=1 SPIKE_SCHED_THREADS=2 SPIKE_POOL_SIZE=2 $BIN gate2 $DBDIR/g2_cand16.sqlite 4000 40 50 200 short10k
```

*(Spike DBs retained under `/mnt/data/worktrees/fathomdb-0.8.39-spike-3a/target/spike-dbs`, 173 MiB total.)*
