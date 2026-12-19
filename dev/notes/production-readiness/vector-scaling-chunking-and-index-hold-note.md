---
title: Vector Scaling, Chunked Embedding, and Vector Index — Session Hold Note
status: SUPERSEDED
date: 2026-11-29
scope: Items 5, 6, and 7 from 2026-11-29 owner review (resolved in 0.8.36/0.8.37; Path B parked post-1.0)
---

# Vector Scaling, Chunked Embedding, and Vector Index — Hold Note

> **Superseded (`2026-12-18`, `0.8.38` Slice `10`):** All three hold items below are resolved or formally placed: Item 5 (`sqlite-vec` scale ceiling) & Item 7 (Path A Rust vector storage) shipped in `v0.8.36` Phase 2 ([`ADR-0.8.36 #105`](../../adr/ADR-0.8.36-path-a-vector-storage.md), clearing `HG-8`), Item 6 (fixed-window overflow chunking) closed `2026-12-08` in favor of caller-owned chunking + `v0.8.37` `O1` Best-Window CE / `O4` `CollapseOptions` (`ADR #106`, `#107`), and Path B IVF-Flat / ANN is parked post-`1.0` in [`dev/ROADMAP.md`](../../ROADMAP.md) and [`parked-decisions-2026-12-17.md`](../parked-decisions-2026-12-17.md). Preserved for historical reference only.

**Purpose:** Durable record of three vector-subsystem workstreams explicitly placed on hold during the 2026-11-29 architecture pass so they are not lost and can be revisited next in this session.

---

## 1. Vector Scale Testing & `< 100 ms` Crossover Forecast (Item 5)

- **Owner Direction:** Test vector index performance at **10k, 100k, 250k, and 500k** records (sizing the fixture cleanly so we do not exhaust local disk as happened on earlier 1M attempts), and use those four measured points to fit the empirical latency curve and forecast the exact record count `N` where FathomDB loses `< 100 ms` p50/p99 retrieval latency.
- **Measurement Plan When Resumed:**
  - Verify available disk on `/mnt/data` / scratch path before generating fixtures; checkpoint WAL between ingest batches so peak disk stays bounded (~1.5–3.5 GB at 500k for 384-d `f32` + `bit[384]` + compact canonical body).
  - Measure warm and cold **vector-only** and **hybrid** p50/p95/p99 latency, RSS, and DB byte size at `N in {10_000, 100_000, 250_000, 500_000}` (reusing/extending existing `slice60_vec0_scale` / benchmark harness).
  - Fit `latency(N) = a + b * N` and report the exact `< 100 ms` crossover for both p50 and p99, paired with **Experiment E1** overhead attribution (archived at `2b750478b^:dev/design/1-2M-chunk-scaling-DECISION-BRIEF.md`) to separate `sqlite-vec` per-row virtual-table overhead from raw Hamming popcount cost.

---

## 2. Chunked Embedding — CLOSED (`2026-12-08`, `TC-2a9f89fa`)

- **Disposition (`2026-12-08`):** **Fixed-window overflow chunking in FathomDB is closed.** A discriminating long-document `T1` evaluation (documents of `1k–8k+` tokens, gold evidence strictly past token `512`, paraphrased low-lexical-overlap queries) proved that caller-owned structure-aware chunking significantly outperforms fixed-window overflow chunking (`p = 0.006`) because section headers, transcript timestamps, and document boundaries are content-type-specific. Meanwhile, bounded **Best-Window CE** recovers most of the ranking and abstention gain at `1×` records and `1×` vector storage without multiplying the linear vector scan.
- **Engine outcome:**
  - `_fathomdb_vector_spans` remains single-window (`window_number = 0`) for stored-head coverage telemetry (`Format 35+`).
  - Callers own structure-aware splitting; FathomDB delivers opt-in bounded **Best-Window CE + winning UTF-8 byte span** wired to `EP-17` and general `filterable`-property **`collapse_by` / `max_per_group`** in [`0.8.37/scope.md`](../../plans/0.8.37/scope.md).
  - Standing ledger todo `TC-2a9f89fa-5302-44b7-a14e-97b9d9cbde90` is closed.

---

## 3. Vector Index Strategy — SQLite Ecosystem vs. FathomDB-Owned (Item 7)

- **Current Assessment Recorded for Revisit:**
  - **Upstream SQLite (C core):** Will not provide a native ANN vector index.
  - **`sqlite-vec` (`0.1.9`):** Zero-dependency pure-C flat SIMD scan; carries sole-maintainer risk (`ADR-0.6.0-sqlite-vec-acceptance.md`) and is unlikely to deliver crash-safe, filter-aware, WAL-transactional ANN on FathomDB's timeline.
  - **Third-party C++ extensions (`vectorlite`/`sqlite-vss`):** Heavy external C++ deps (`hnswlib`/FAISS) that break FathomDB's single-file WAL ACID + `secure_delete` GDPR erasure + pre-KNN filter invariants.
  - **Turso (`libSQL`/`tursodb` DiskANN):** Would require replacing upstream SQLite (`libsqlite3-sys` 3.54.1) with Turso's fork/rewrite.
- **Decision to Revisit After Item 5 Measurements & E1:**
  - **2026-12-07 Update (`0.8.36` Phase 2 ratification):** Owner ratified **Path A**
    (FathomDB-owned Rust vector storage & packed SIMD kernel via published
    `fathomdb-vector-simd`, Schema `40 -> 41`, retiring `sqlite-vec` from
    default runtime builds behind CLI-only `legacy-vec0-migrate`) for delivery
    in **`0.8.36` Phase 2 (`Slices 30–70`)** — see
    [0.8.36 scope](../../plans/0.8.36/scope.md) and
    [0.8.36 plan](../../plans/0.8.36/plan.md). **Item 6 (Tripwire `T1`
    overflow-chunking hold) is CLOSED (`2026-12-08`)** in favor of caller-owned
    structure-aware chunking plus opt-in bounded Best-Window CE in `0.8.37`.
  - Long-term (`> 2M` vectors, post-`0.8.36` when scale evidence demands it):
    engine-owned IVF-over-partition-keys or DiskANN stored inside SQLite pages.
