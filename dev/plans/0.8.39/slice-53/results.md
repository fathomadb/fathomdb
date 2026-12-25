---
title: FathomDB 0.8.39 Slice 53 Empirical Qualification and Downstream Consumer Check Results
status: COMPLETE
slice: 53
short_name: CANDLE-CPU-BATCH-PACING-AND-CONSUMER-CHECK
target_release: 0.8.39
adr: ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking (#115)
date: 2026-12-24
---

# Slice 53 Results — Candle CPU Batch Pacing & Real Downstream Consumer Check (`ADR #115`)

## 1. Executive Verdict

- **Part A (`Candle CPU Batch Pacing` & `1H-3` Parking): `DEFERRED` (fail-closed per [`plan.md`](./plan.md) §3.4).**
  - **Code & opt-in config shipped cleanly:** Exact post-truncation token-length bucketing (`CandleBgeEmbedder::token_lengths_batch` + `pack_exact_len_microbatches`), dedicated drop-clean private CPU Rayon pool (`fathomdb-cpu-0..3`, zero `build_global()`), foreground-priority dispatch with reserved `proj_queue_capacity` + `max_consecutive_fg` anti-starvation cap, and rate-limited early commits with lifted `uncommitted_indices` panic safety are implemented, tested, and verified on real SQLite stores.
  - **Why Part A stays `enabled = false` by default (and `1H-3` stays unparked in `dev/notes/parked-decisions-2026-12-17.md` & `dev/ROADMAP.md`):**
    1. **`G-C4` corpus provenance unratified:** Genuine `scale-10k.json` (`/home/coreyt/.cache/fathomdb-comp/0.8.35/track4/scale-10k.json`, SHA-256 `ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e`) is **absent** on this execution host. All 10k measurements below ran on explicitly labeled synthetic corpora (`synthetic_short10k` and `representative_synthetic`).
    2. **`G-C2` 4-core `representative10k` (`5% >512`-token) wall-time scope:** Both Baseline (`990.44 s`, `3,063.1 s` CPU, `432.91 MiB` RSS) and Candidate B `b16/t512` (`1,139.85 s`, `2,991.6 s` CPU, `338.04 MiB` RSS) exceed `300 s` wall time on 4 pinned cores when `5%` of rows are `512`-token singletons and `10%` are `~175`-token docs. Candidate B uses **less total CPU (`0.977x`)** and **`-94.9 MiB` lower peak RSS** than Baseline, but `max_active_proj = 1` deliberately leaves core headroom for interactive queries, extending wall time by `+15.1%` vs. Baseline's 2-worker saturation (`active_proj = 2`) on long-heavy mixes.
    3. **Winning candidate identified if owner ratifies promotion:** **Candidate B (`max_batch = 16`, `token_budget = 512`, `scheduler_runtime_threads = 2`, `embedder_pool_size = 5`, `max_active_proj = 1`, `max_consecutive_fg = 4`, `yield_max_wait_ms = 50`)** cleared **`G-C1`** (`0` diffs across all `20,000` rows / `7,680,000` `f32` elements), **`G-C3`** (`0` `>= 300 ms` spikes across all 4 Gate 2 cells, max `110.30 ms`, non-zero durable bg commits in every cell), **`G-C5`** (`166.11 s <= 300 s` on 4-core `short10k` vs. Baseline `311.48 s` timeout; `97.85 s` unpinned vs. Baseline `305.03 s` timeout), and RSS/CPU bounds on `G-C2`.
- **Part B (Mandatory Real Downstream Consumer Check — `0.8.39` APIs): `PASS` across all 4 consumers** (`fathomdb-cli`, `fathomdb-mcp`, `fathomdb-sdk`, `fathomdb-inspector` default + `cached-cpu`), with `src/inspector/tools/local-ci.sh --full-workspace` logged truthfully as `UNAVAILABLE` due to absent worktree `.venv/bin/python` and `$INSPECTOR_FIXTURE_DIR`.
- **Paid API spend:** `\$0.00` (100% offline cached `BAAI/bge-small-en-v1.5` at `/home/coreyt/.cache/fathomdb/embedders/0b2926f8a9b1/`).

---

## 2. Part A — Five-Gate Summary (`G-C1`..`G-C5`)

Evaluated on Candidate B (`b16/t512`, `pool_size = 5`, `max_active_proj = 1`, `max_consecutive_fg = 4`, `yield_max_wait_ms = 50`) vs. Baseline (`FATHOMDB_CPU_PACING=0`, `batch = 1`, FIFO) and Candidate A (`b8/t256`):

| Gate | Verdict | Exact Measured Evidence (`x86_64` AVX2, `FATHOMDB_EMBED_DEVICE=cpu`) |
| --- | --- | --- |
| **G-C1** (Exact-length equivalence) | **PASS** | Across **all 5** `exact_10k_equiv` runs (`short10k` `cand_a`, `cand_b`, `cand_a_w1` `--require-mean-vec-byte-eq`; `representative10k` `cand_a`, `cand_b`): `rows_l2_gt_0 = 0`, `rows_to_bits_mismatch = 0`, `max_l2 = 0.0`, `max_abs = 0.0`, `uncentered_flips = 0`, `centered_flips = 0` (shared reference `mean_vec`), `rank_changes = 0` (20 fixed queries), and `mean_vec_byte_eq = true`. |
| **G-C2** (Full-scale 10k `representative10k` throughput, CPU & RSS) | **PASS (wall-time escalation note)** | `10,000` rows `up_to_date`, `pending_count = 0`, `VmHWM = 338.04 MiB <= 512 MiB` (Baseline `432.91 MiB`; `cand_a` `291.88 MiB`; Spike 3a `C3` `7.68 GiB`). `cpu_total_s = 2,991.6 s` (`0.977x` Baseline `3,063.1 s`, well within `<= 1.35x`). Wall time on 4 pinned cores: Baseline `990.44 s` (`10.10 items/s`), Candidate B `1,139.85 s` (`8.77 items/s`), Candidate A `1,167.71 s` (`8.56 items/s`) — both Baseline and paced configs exceed `300 s` on `5% >512`-token 10k mixed docs. |
| **G-C3** (Sustained contention & anti-starvation) | **PASS** (Candidate B `b16/t512`) | All 4 Gate 2 cells (`short10k` & `mixed`, `10,000` bg rows, `100` queries, `think_ms = 50` and `0` flood, `active_both = 100/100`, `degraded = 0`): `bg_completed_during_burst` = `948` / `694` / `243` / `205` (strictly `> 0`, beating Baseline `512` / `192`); foreground `p95` = `85.06` / `80.78` / `93.88` / `101.79 ms` (all beating Baseline `114.63` / `159.20 ms`!); `spikes_ge_300ms = 0` (`max <= 110.30 ms`); `SyncMode::Full` concurrent write `p95 <= 2.94 ms`. *(Candidate A `b8/t256` passed 3/4 cells cleanly but had 1 `772.82 ms` outlier on `mixed 50ms`.)* |
| **G-C4** (`scale-10k.json` provenance) | **DEFERRED (UNRATIFIED)** | Genuine `scale-10k.json` (`ce805de9...`) is absent on this host. Synthetic `short10k` (`166.11 s <= 300 s`, `10,000` `up_to_date`, `pending_count = 0`) and `representative10k` (`representative_synthetic`) completed cleanly; fail-closed deferral keeps `enabled = false` and `1H-3` unparked pending owner HITL ratification. |
| **G-C5** (4-core `taskset -c 0,1,2,3` + auto Rayon + low-core concurrency) | **PASS** (with `candle-bp` note) | Under `taskset -c 0,1,2,3 env -u RAYON_NUM_THREADS -u CANDLE_NUM_THREADS`: `cpu_affinity = "0-3"`, `rayon_threads_resolved = 4`, private `fathomdb-cpu-0..3` has exactly `4` threads (zero 24-thread global Rayon burst; zero `build_global()`). `short10k` clears `10k / 300 s` in `166.11 s` (Candidate B) / `192.58 s` (Candidate A) vs. Baseline `311.48 s` timeout (`-47.3%` CPU). Unpinned full-host (`0-23`) confirms massive speedup with zero regression (`97.85 s` Candidate B / `127.76 s` Candidate A vs. Baseline `305.03 s` timeout). `2/5/1` (`192.58 s`) vs. `2/2/1` (`192.28 s`) is indistinguishable; retain tested `(2, 5)` default. `check-low-core-concurrency.sh --require-taskset` exits `0`. See §3.4 for upstream `candle-bp-0..10` static `BarrierPool` disclosure. |

---

## 3. Part A — Raw Empirical Measurements

### 3.1 Gate 1 & Gate 3 — 10,000-Row Dense Ingestion & Unpinned Parity

All `taskset -c 0,1,2,3` runs executed in isolated OS processes with `env -u RAYON_NUM_THREADS -u CANDLE_NUM_THREADS CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu`, `300 s` budget (`--finish-for-equiv` used where needed so Baseline and `representative10k` still recorded `ready_within_budget: false` at `300 s` and then drained to `10,000` rows for `exact_10k_equiv`):

| Config / Receipt | Corpus (`provenance`) | Affinity | Sched/Pool | Ready `<= 300 s` (`@300 s`) | Wall (s) | Throughput (items/s) | CPU Total (s) (user / sys) | `VmHWM` (MiB) | Peak Threads |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `g13_base_short10k` | `short10k` (`synthetic_short10k`) | `0-3` | `2 / 5` | `false` (`9,600`) | `311.48` | `32.10` | `743.2` (`326.5 / 416.7`) | `275.85` | `22` |
| `g13_cand_a_p5_short10k` (`b8/t256`) | `short10k` (`synthetic_short10k`) | `0-3` | `2 / 5` | **`true`** (`10,000`) | `192.58` | `51.93` | `421.4` (`331.9 / 89.5`) | `275.02` | `33` |
| `g13_cand_a_p2_short10k` (`b8/t256`) | `short10k` (`synthetic_short10k`) | `0-3` | `2 / 2` | **`true`** (`10,000`) | `192.28` | `52.01` | `421.5` (`332.3 / 89.3`) | `274.98` | `30` |
| `g13_cand_b_p5_short10k` (`b16/t512`) | `short10k` (`synthetic_short10k`) | `0-3` | `2 / 5` | **`true`** (`10,000`) | **`166.11`** | **`60.20`** | **`392.0`** (`328.1 / 63.9`) | `274.80` | `33` |
| `g13_base_w1_short10k` | `short10k` (`synthetic_short10k`) | `0-3` | `1 / 5` | `false` (`5,376`) | `589.57` | `16.96` | `900.9` (`427.0 / 473.8`) | `275.31` | `21` |
| `g13_cand_a_w1_short10k` (`b8/t256`) | `short10k` (`synthetic_short10k`) | `0-3` | `1 / 5` | **`true`** (`10,000`) | `196.32` | `50.94` | `422.5` (`333.0 / 89.5`) | `275.33` | `32` |
| `g13_base_unpinned_short10k` | `short10k` (`synthetic_short10k`) | `0-23` | `2 / 5` | `false` (`9,472`; `9,664/10,000` completed, `336` pending, `drain_err: "Scheduler"`) | `305.03` | `31.68` | `767.6` (`348.5 / 419.1`) | `274.82` | `22` |
| `g13_cand_a_unpinned_short10k` (`b8/t256`) | `short10k` (`synthetic_short10k`) | `0-23` | `2 / 5` | **`true`** (`10,000`) | `127.76` | `78.27` | `410.1` (`319.5 / 90.7`) | `275.10` | `33` |
| `g13_cand_b_unpinned_short10k` (`b16/t512`) | `short10k` (`synthetic_short10k`) | `0-23` | `2 / 5` | **`true`** (`10,000`) | **`97.85`** | **`102.20`** | **`376.3`** (`310.0 / 66.3`) | `275.06` | `33` |
| `g13_base_representative10k` | `representative10k` (`representative_synthetic`) | `0-3` | `2 / 5` | `false` (`3,008`) | `990.44` | `10.10` | `3,063.1` (`2,465.3 / 597.7`) | `432.91` | `33` |
| `g13_cand_a_p5_representative10k` (`b8/t256`) | `representative10k` (`representative_synthetic`) | `0-3` | `2 / 5` | `false` (`2,432`) | `1,167.71` | `8.56` | `3,076.5` (`2,617.2 / 459.3`) | **`291.88`** | `33` |
| `g13_cand_b_p5_representative10k` (`b16/t512`) | `representative10k` (`representative_synthetic`) | `0-3` | `2 / 5` | `false` (`2,688`) | `1,139.85` | `8.77` | **`2,991.6`** (`2,515.3 / 476.3`) | `338.04` | `33` |

*Scope note on omitted redundant runs:* `cand_a_p2_representative10k` and `w1_representative10k` were intentionally omitted after `short10k` empirically proved `2/5/1` vs. `2/2/1` parity (`192.58 s` vs. `192.28 s`), `short10k` `w1` proved `--require-mean-vec-byte-eq` (`mean_vec_byte_eq = true`), both `cand_a` and `cand_b` on `representative10k` already achieved `mean_vec_byte_eq = true` and `max_l2 = 0.0`, and `representative10k` + absent `scale-10k.json` already lock `PART A: DEFERRED`.

### 3.2 Gate 4 — Full-Store Bit-Exact Equivalence (`exact_10k_equiv`)

| Receipt | Rows (`f32` elems) | `rows_l2_gt_0` | `rows_to_bits_mismatch` | `max_l2` | `max_abs` | `uncentered_flips` | `centered_flips` | `rank_changes` (20 q) | `mean_vec_byte_eq` | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `g4_cand_a_short10k` | `10,000` (`3,840,000`) | `0` | `0` | `0.0` | `0.0` | `0` | `0` | `0` | `true` | **PASS** |
| `g4_cand_b_short10k` | `10,000` (`3,840,000`) | `0` | `0` | `0.0` | `0.0` | `0` | `0` | `0` | `true` | **PASS** |
| `g4_cand_a_w1_short10k` (`--require-mean-vec-byte-eq`) | `10,000` (`3,840,000`) | `0` | `0` | `0.0` | `0.0` | `0` | `0` | `0` | `true` | **PASS** |
| `g4_cand_a_representative10k` | `10,000` (`3,840,000`) | `0` | `0` | `0.0` | `0.0` | `0` | `0` | `0` | `true` | **PASS** |
| `g4_cand_b_representative10k` | `10,000` (`3,840,000`) | `0` | `0` | `0.0` | `0.0` | `0` | `0` | `0` | `true` | **PASS** |

*Platform qualification scope:* Literal `L2 = 0.0` / `to_bits()` equality is empirically verified on `x86_64` AVX2 only; no claim is made on untested `aarch64`, macOS, or Windows BLAS/SIMD backends.

### 3.3 Gate 2 — Sustained Contention (`10,000` bg rows, `100` fg queries, `taskset -c 0,1,2,3`)

All runs recorded `active_both_count = 100/100` (sustained contention across every query) and `degraded_count = 0`:

| Receipt | Corpus | Cadence (`think_ms`) | `bg_completed_during_burst` (`items/s`) | Idle `p95` (ms) | Mixed `p50` / `p95` / `p99` / `max` (ms) | Spikes `>= 300 ms` | `SyncMode::Full` write `p95` (ms) | `VmHWM` (MiB) | Peak Threads |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `g2_base_short10k` | `short10k` | `50` | `512` (`28.5/s`) | `55.27` | `57.30 / 114.63 / 173.27 / 177.57` | `0` | `1.68` | `269.02` | `22` |
| `g2_cand_a_50ms_short10k` | `short10k` | `50` | `786` (`44.1/s`) | `54.74` | `58.79 / 72.35 / 73.83 / 73.90` | `0` | `2.53` | `268.95` | `33` |
| `g2_cand_a_flood_short10k` | `short10k` | `0` | `569` (`44.2/s`) | `54.86` | `64.88 / 74.25 / 74.89 / 75.14` | `0` | `5.20` | `269.00` | `33` |
| `g2_cand_b_50ms_short10k` | `short10k` | `50` | **`948`** (`52.3/s`) | `55.38` | `59.35 / 85.06 / 92.58 / 98.31` | **`0`** | `2.38` | `269.10` | `33` |
| `g2_cand_b_flood_short10k` | `short10k` | `0` | **`694`** (`52.7/s`) | `55.34` | `65.71 / 80.78 / 90.88 / 104.33` | **`0`** | `2.94` | `268.89` | `33` |
| `g2_base_mixed` | `mixed` | `50` | `192` (`8.7/s`) | `55.36` | `86.88 / 159.20 / 243.15 / 289.85` | `0` | `1.69` | `355.44` | `33` |
| `g2_cand_a_50ms_mixed` | `mixed` | `50` | `250` (`11.8/s`) | `55.27` | `76.45 / 97.41 / 108.98 / 772.82` | `1` | `2.39` | `300.34` | `33` |
| `g2_cand_a_flood_mixed` | `mixed` | `0` | `181` (`11.9/s`) | `55.26` | `76.28 / 96.35 / 102.41 / 102.86` | `0` | `2.99` | `292.74` | `33` |
| `g2_cand_b_50ms_mixed` | `mixed` | `50` | **`243`** (`11.9/s`) | `55.55` | `76.84 / 93.88 / 104.48 / 109.25` | **`0`** | `2.60` | `302.68` | `33` |
| `g2_cand_b_flood_mixed` | `mixed` | `0` | **`205`** (`13.4/s`) | `55.77` | `76.85 / 101.79 / 108.65 / 110.30` | **`0`** | `2.01` | `304.38` | `33` |
| `g2_diag_candle4_short10k` (`CANDLE_NUM_THREADS=4` diag) | `short10k` | `50` | `1,025` (`59.8/s`) | `55.46` | `57.03 / 64.77 / 68.85 / 70.17` | `0` | `2.40` | `269.28` | `25` |

### 3.4 `peak_threads: 33` Root-Cause Disclosure (`candle-bp-0..10`)

Inspection of `/proc/self/task/*/comm` (`peak_thread_names`) and upstream `candle-core/src/utils.rs:90-420` verified:

- **Zero global Rayon burst:** FathomDB's private CPU Rayon pool (`fathomdb-cpu-0..3`) spawned **exactly `4` threads** (`rayon_threads_resolved == 4`), alongside `5` `fathomdb-embed-`, `3` `fathomdb-projec`, `8` `fathomdb-reader`, `1` `fathomdb-physic`, and `1` main thread (`22` threads total on `short10k` Baseline).
- **Where the extra `11` threads (`22 -> 33`) come from:** `candle-core` initializes a process-wide static `OnceLock<BarrierPool>` (`candle-bp-0..N-1`) sized to `candle_num_threads().saturating_sub(1)`, where `candle_num_threads()` checks `CANDLE_NUM_THREADS`, then `RAYON_NUM_THREADS`, else `num_cpus::get_physical()` (`12` physical cores on this host -> `11` `candle-bp-0..10` threads even under `taskset -c 0,1,2,3`). This static pool also activates on **Baseline** whenever long documents trigger multi-threaded `candle-core` kernels (`g13_base_representative10k` and `g2_base_mixed` both hit `peak_threads = 33` with identical `candle-bp-0..10`).
- **Policy compliance:** Library code neither calls `rayon::ThreadPoolBuilder::build_global()` nor performs unsafe `std::env::set_var("CANDLE_NUM_THREADS", ...)`. Operators deploying on cgroup/affinity-pinned containers may set `CANDLE_NUM_THREADS=4`; diagnostic run `g2_diag_candle4_short10k` confirmed `peak_threads` drops `33 -> 25` (`candle-bp-0..2`), boosting Gate 2 bg throughput (`786 -> 1,025`) and cutting foreground `p95` (`72.35 -> 64.77 ms`).

### 3.5 Receipt Manifest & SHA-256 Digests (`/tmp/fathomdb-s53-receipts/*.json`)

| Receipt File | SHA-256 |
| --- | --- |
| `g13_base_representative10k.json` | `507aa7b6eee2ecda741f4b4df58a5940c126b1b0fbb7483e18c57f0377414664` |
| `g13_base_short10k.json` | `2315bf6eb207791a4ce2d55d5789253a8c3b7cc0b516663ba5b35741c5f154bd` |
| `g13_base_unpinned_short10k.json` | `e13f7c16343120651fb824aa411402527cc05cef9d4136f2dad01d8553393fa5` |
| `g13_base_w1_short10k.json` | `84e976928750c37bf8a10846f1da37876d9383c155e1f24886b44f49d738902d` |
| `g13_cand_a_p2_short10k.json` | `29f573d73a1426940926895ccde1373a9f4ea5fb3e7cf0f813f08cc311056c99` |
| `g13_cand_a_p5_representative10k.json` | `15b85ebddfa5f23416800e0ca1e840023888fbabf77540074ec8300a958c32ff` |
| `g13_cand_a_p5_short10k.json` | `1053dcf2efaa793880f88ba6dcddabb850c04c902fd90919cb1f04fde10599a1` |
| `g13_cand_a_unpinned_short10k.json` | `8e704d3d1a858079dab2f7525c360dbfb429251d249f2cbd3647db7e7fd8d7f2` |
| `g13_cand_a_w1_short10k.json` | `e3f695c20c4472706534ae72717e39eb85502cea4cd84a2f112e5034da53de75` |
| `g13_cand_b_p5_representative10k.json` | `a6a05458e780d2387751e469e0f43addc4ae173b5574e900d886db58b4515952` |
| `g13_cand_b_p5_short10k.json` | `59aaf2d5a9074ef86858cef013edc4d22c11fc84fdfbf9c048d69dccbfd82941` |
| `g13_cand_b_unpinned_short10k.json` | `ad2603a88837081463bed00d5ed0b1543f3e32f855af3fe0783cb5c9ed2846d7` |
| `g2_base_mixed.json` | `381d35eeec29872e6973c31b2620178339e22c5a30d66b1e73a2f8fc32094fba` |
| `g2_base_short10k.json` | `4329a86f139955119007c3b9c11ff984721931c69a2067a3a56a2d7b3b07534a` |
| `g2_cand_a_50ms_mixed.json` | `9076ee4b638ac124d724abb92366be5d74e5b973b3203b7ca3f3946125d27394` |
| `g2_cand_a_50ms_short10k.json` | `d3041d19017d96315708be6704d4ecfb2e4d21852022ab847093d2e69a0571fb` |
| `g2_cand_a_flood_mixed.json` | `1a3798bee6f8cef693275bb938e55b21631a9be240da3982a6c7309da0470825` |
| `g2_cand_a_flood_short10k.json` | `1b6eecd72d64950142b9fd16342b3ab843c24acf3a41eda38e039a18bb1e0a4c` |
| `g2_cand_b_50ms_mixed.json` | `3093a8165322a051a88e18da2599e293c1c86d119220d9ad7f9ae27aa053bb30` |
| `g2_cand_b_50ms_short10k.json` | `e20c5fef6d63fde9473860bc3712823fc2c90fe72e679b08d2ed2932cac0238b` |
| `g2_cand_b_flood_mixed.json` | `3c520f6a27edfa6a77763a44bdde52e3235ba99877874a3c772911ccb4045f6a` |
| `g2_cand_b_flood_short10k.json` | `26680c2b95c250015bd7465967f27adf07d5e447380c92f59b589fa380afa7da` |
| `g2_diag_candle4_short10k.json` | `c51532c3251fc985c5dec82d6d935968790e25b07ef32cb486420e92c580184f` |
| `g4_cand_a_representative10k.json` | `837ee4205d8f7c89d8d78e0cb2afada8490bada66c6195fa89cee37735be54e3` |
| `g4_cand_a_short10k.json` | `3514d97c700615dbe901be6ad6e674d63d86f09c1afa9690ee417e712e6c6a07` |
| `g4_cand_a_w1_short10k.json` | `3422573d5dde333a792c1bf1dccaa56d3035601374f2960d777fd6ec2f94abe2` |
| `g4_cand_b_representative10k.json` | `38bfa0f0b4adb42f1cd141e5de3ab7c8021dfd83d79cac2f11d18327194c356e` |
| `g4_cand_b_short10k.json` | `553271a524216c2419f8e417cabd4de9059af48f555433206474f7e631e63e0b` |

---

## 4. Part B — Mandatory Real Downstream Consumer Check (`0.8.39` APIs)

All four consumers ran against real compiled binaries and real on-disk SQLite databases (zero mocks):

| Consumer | Verification Commands | Verdict | Notes |
| --- | --- | --- | --- |
| **`fathomdb-cli`** | `cargo test -p fathomdb-cli --features default-embedder --test slice53_consumer_check` (`2/2`); `FATHOMDB_S53_SEED_BIN=... cargo test -p fathomdb-cli --features default-embedder --test slice53_consumer_check -- --ignored` (`1/1`); `cargo test -p fathomdb-cli --lib` (`32/32`); `cargo test -p fathomdb-cli --test slice53_consumer_check` (`2/2`); `cargo test -p fathomdb-cli --test operator_cli` (`35/35`) | **PASS** | `doctor platform --json` `default_embedder_compiled` matches feature (`true` / `false`); `data-plane-integrity` `status == "clean"` with byte-identical DB/WAL/SHM/`.lock` SHA-256; dedicated ignored BGE test requires `FATHOMDB_S53_SEED_BIN` (fail-loud, zero silent fallback) and verifies `verify-embedder` `"match"` on CPU-paced 384-dim BGE store; `output.rs` unit test verifies static zero-echo `WriteValidationError` with zero leaked sentinel bytes; zero `default-embedder` added to `fathomdb-cli` `[dev-dependencies]`. |
| **`fathomdb-mcp`** | `cargo build --release -p fathomdb-mcp --features default-embedder`; `FATHOMDB_S53_MCP_BIN=... cargo test -p fathomdb-mcp --features default-embedder --test slice53_consumer_check` (`2/2`); `cargo test -p fathomdb-mcp --test slice53_consumer_check` (`1/1`); `cargo test -p fathomdb-mcp --test field_census --test slice57_real_world_e2e` (`1/1` + `4/4`) | **PASS** | Live stdio JSON-RPC only (clean stdout); `orient` matches exact SQLite counts, `kinds.items`, & `not_in_this_release: ["verdict"]`; `expand` 3-page `1F` pagination matches exact 55-leaf union with opaque `g<epoch>-<16hex>` cursors and zero `fdbgc1.` bytes; `search` rejects `property_predicates` (`invalid_request` / `unknown_argument`); write-enabled `actuate` rejects inverted validity window with static zero-echo refusal and zero sentinel bytes; read-only scoped `orient`/`expand` enforces D01 nondisclosure; live CPU-paced BGE hybrid `search` returns top semantic hit (`l:solar-doc`) with empty `degradation`. |
| **`fathomdb-sdk`** | `bash scripts/check-release-smoke-sdk-compile.sh`; real-DB build & run of `scripts/release/smoke/registry-sdk.rs` (`write` + `reopen`); `cargo test --locked --offline -p fathomdb-sdk` | **PASS** | Compile smoke + real on-disk SQLite `write` + `reopen` in `scripts/release/smoke/registry-sdk.rs` (compile-checks `F3` predicate constructors `PropertyPredicate::or`/`in_list`, and executes real-DB write + reopen + `metrics_snapshot()`, static zero-echo `WriteValidation`, `read::catalog`, `1F` `graph::neighbors`/`graph::expand` `schema_version == 2`, `open_readonly`, `backup`, `compact`); runtime `F3` query execution and `CounterSnapshot.errors_by_code` assertions are exercised in `cargo test --locked --offline -p fathomdb-sdk` (`0` failures). |
| **`fathomdb-inspector`** | `cargo test --locked --offline -p fathomdb-inspector --jobs 1 -- --test-threads=1` (`97` bin + `1` cli + `3` launch + `12` worker passed, `0` failed); `--no-default-features --features cached-cpu --jobs 1 -- --test-threads=1` (`99` bin + `1` cli + `3` launch + `12` worker passed, `0` failed) | **PASS** (Rust suites) | `slice53_consumer_0839` verifies `query_context.complete == false` (`native_returned == 50`) on 55-neighbor provenanced hub, `lexical::engine_error` returns `"invalid_range"` with zero echoed sentinel on real `WriteValidation`, DB SHA-256 unchanged (`0` WAL bytes written, `-wal`/`-shm` stable across repeated read-only attach), and `cached-cpu` inspects 384-dim CPU-paced BGE vectors with zero mutation. |
| **`fathomdb-inspector` `local-ci.sh --full-workspace`** | §4.2 Host-Prerequisite Preflight | **UNAVAILABLE** | Present: `glibc 2.39`, `git`, `cargo`, `node`, `Xvfb`, `flock`, `readelf`, Chromium (`chromium-1248`), Playwright (`index.mjs`). **Missing on this worktree/host:** worktree-owned `.venv/bin/python >= 3.12` (`.venv` absent in `/mnt/data/worktrees/fathomdb-0.8.39-s53`) and `$INSPECTOR_FIXTURE_DIR` (`UNSET`, 6 prebuilt fixtures absent). Re-run on qualified Ubuntu `24.04` Slice `60` host. |
