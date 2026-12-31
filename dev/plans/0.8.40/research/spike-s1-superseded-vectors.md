# Spike S1 (`1H-2`): High-Churn Superseded-Vector Retention & Zone-Map Benchmark (`0.8.40`)

- **Date:** 2026-12-29
- **Worktree / Branch:** `/mnt/data/worktrees/fathomdb-0.8.40-spike-s1` (`experiment/0.8.40-spike-s1`)
- **Base Commit:** `3dea3dff9c77840e91dc97a5d4a832ff6a90d01c` (post-`0.8.39`, Schema `41` Path A packed-BLOB vectors)
- **Hardware:** AMD Ryzen Threadripper PRO 5945WX (12 cores / 24 threads), 62 GiB RAM, NVMe (`/tmp` on `/dev/nvme1n1p1`), Linux
- **Embedder (for `P3`):** Local cached `CandleBgeEmbedder` (`bge-small-en-v1.5`, 384-d, CPU offline, `\$0.00` spend, zero network calls)
- **Isolation & Methodology:** Release build (`CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 --release --features spike-s1`), all timed benchmark sections serialized under `flock /tmp/fathomdb-0.8.40-bench.lock`, cold queries evict OS page cache via `posix_fadvise(..., POSIX_FADV_DONTNEED)` + fresh `Engine::open_readonly` per query.

---

## Executive Summary & Gate 1 Recommendations

Under high revision churn (`100k` active 384-d vectors with `500k–1M` superseded versions), post-`0.8.39` Path A vector storage retains **every superseded revision's full `f32` embedding (`1,536 B` -> `2,048 B`/row on 4 KiB SQLite pages), binary/SQ8 chunk slots, and chunk-attrs indefinitely**. At `1M` superseded rows (`1.1M` total), superseded vectors inflate the database from **`325.6 MiB` -> `3,332.4 MiB` (`10.2×`, with `70.9%` of the entire DB in vector tables)**, degrade warm `vector_only` `p50` latency **`12.6×` (`6.23 -> 78.82 ms`)**, degrade cold `vector_only` `p50` **`12.7×` (`96.90 -> 1,231.98 ms`)**, push `status` cache-miss to **`13.6 s`**, push `rebuild_vectors` to **`77.6 s`** + **`1.1M` queued re-embeds (`11×` wasted compute)** + **`+734 MiB` RAM spike**, and trigger **100% silent recall loss** in `CollapseOptions` grouped search once `>= 100k` superseded slots sit ahead of active heads (`packed_vector/grouped.rs:238`).

| Proposal | Gate 1 Verdict | Schema Impact | Primary Impact (Verified) | Key Caveat |
| --- | --- | --- | --- | --- |
| **`grouped.rs:238` + `:200` fix** | **GO (P0 Bugfix)** | **Schema 41** (zero DDL change) | Eliminates **100% recall loss** (`0 -> 10` hits) under `>= 100k` churn and fixes exact-`100k` false `observation_budget` off-by-one. Exact oracle parity (`rank_changes=0`, `max_score_diff=0.0`). | Does not reduce chunk scan work or disk bloat on its own. |
| **`P3` (Unchanged-Body Vector Reuse)** | **GO (Default-On in `0.8.40`)** | **Schema 41** (zero DDL change) | **`36.4× – 40.5×`** end-to-end readiness speedup on real local BGE (`53.2 s -> 1.46 s` for 1,000 metadata-only updates; `18.8 -> 683.5 updates/s`), **`max_l2 == 0.0`** (`1,000/1,000` bit-identical), preserves `1:1 rowid == write_cursor`. | Only applies when `old.body == new.body` and `old.kind == new.kind` with a committed vector. |
| **`P2` (Opt-in Active-Only Vector Retention + Chunk Reclamation)** | **GO (Opt-in, Schema 42)** | **Schema 42** (durable retention-mode metadata required) | **Works on BOTH wave AND mixed-chunk churn.** Cuts DB size **`-58.8%` at 500k (`1,830 -> 755 MiB`)**, **`-64.6%` at 1M (`3,332 -> 1,181 MiB`)**, **`-61.5%` on `Bin1Sq8F32` (`2,059 -> 793 MiB`)**; repacks 2,344 mixed chunks to 391 dense chunks in **`648 ms`**; **`10.2×`** warm / **`8.9×`** cold vector speedup at 1M; **`10.8×`** faster `status` cache-miss; **`12.6×`** faster `rebuild_vectors` with **`11×`** less re-embedding. | `include_superseded=true` gracefully falls back to lexical FTS5 (`SoftFallback { branch: Vector }`). Must gate on Schema 42 so `0.8.39` cannot misclassify pruned superseded rows as `ProjectionGenerationCorrupt`. |
| **`P1` (`active_head_count` Zone Map + Partial Index)** | **CONDITIONAL GO (Only if `all_revisions` high-churn wave workloads are a priority alongside Schema 42)** | **Schema 42** (Tier B additive column + partial index) | On 100%-dead wave chunks (`1M`), gives **`8.6×`** warm / **`7.8×`** cold vector speedup (`+0.02 MiB` disk, `0.00 ms` write overhead, exact oracle parity). **HOWEVER: skips `0 / 2,344` chunks on mixed 10–50%-active chunks**, does not reclaim disk (`3.3 GiB` stays `3.3 GiB`), does not fix `status` (`13.6 s`), and does not fix `rebuild_vectors` (`77.6 s`). | **Critical SQLite finding:** `ALTER TABLE ADD COLUMN` places `active_head_count` *after* ~22 KiB of BLOB columns, forcing overflow-page traversal unless paired with partial index `WHERE active_head_count > 0` (`263.3 ms` vs `158.8 ms` cold at 1M). |

---

## 1. Path A Codebase Audit Findings

Auditing `packed_vector/{mod,grouped}.rs`, `write_commit.rs`, `vector_storage.rs`, `projection_rebuild.rs`, `projection_generation.rs`, `day2_ops.rs`, `data_plane_integrity.rs`, `logical_export_v2.rs`, and `fathomdb-schema`:

1. **Supersession retains all vector payloads (`write_commit.rs:1503` -> `vector_storage.rs:943`):** Superseding a node calls `refresh_vector_eligibility_for_cursor` -> `PackedVectorStore::update_eligibility_for_rowid_on_conn`, which flips `lifecycle_blob[slot] = 2` in place while keeping `active_mask[slot] = 1`, `live_count` unchanged, `_fathomdb_vector_f32` intact, `_fathomdb_vector_chunk_attrs` intact, and `_fathomdb_vector_chunk_sq8` intact. Every search scans `WHERE live_count > 0`, reading all superseded chunks from SQLite before skipping `lc & 2 != 0` in Rust (`packed_vector/mod.rs:781-787`).
2. **Two bugs in `packed_vector/grouped.rs` (`CollapseOptions`):**
   - **Bug 1 (`grouped.rs:235-241` — 100% recall loss under churn):** `observed += 1` executes *before* `(mask[slot >> 3] >> (slot & 7)) & 1 == 0 || lifecycle[slot] != 0` and before `eligibility.lookup(rowid)?` (and identically in the preselection branch at `grouped.rs:124`). Once `>= 100,000` superseded slots sit ahead of active heads, `observed` hits `LIMIT = 100_000` without ever visiting an active head, returning **`0` vector candidates**, `domain_complete = false`, `stop_reason = "observation_budget"`.
   - **Bug 2 (`grouped.rs:200` — exact-100k off-by-one even at 0 churn):** `'chunks: while observed < LIMIT` exits after the 100,000th slot without stepping `rows.next()` to observe `None`, falsely reporting `domain_complete = false, stop_reason = "observation_budget"` even when the store has **exact `100,000` active vectors and `0` superseded rows** (confirmed in `Run 1` below).
   - **Secondary performance note (`grouped.rs:244`):** `CollapseOptions` performs an unbatched SQLite point query (`eligibility.lookup(rowid)`) per active slot (`100k` PK seeks per query -> `~1.25 s` warm), explaining why `collapse_grouped` stays `~1.24–1.35 s` even after `P1`/`P2` eliminate superseded chunk scans.
3. **SQLite trailing-column overflow-page hazard for `P1`:** `_fathomdb_vector_chunks` rows average ~`21 KiB` across 9 BLOB columns (`rowids_blob`, `bin_blob`, `active_mask`, `lifecycle_blob`, `valid_{from,until}_blob`, `created_at_blob`, `statuses_blob`). Adding `active_head_count` via `ALTER TABLE ADD COLUMN` appends it *after* all BLOBs in the SQLite B-tree record, forcing overflow-page reads on dead chunks unless a partial index `CREATE INDEX _fathomdb_vector_chunks_active_head_idx ON _fathomdb_vector_chunks(scope, kind, source_type) WHERE active_head_count > 0` bypasses the table leaves completely.
4. **Full-table scans on `canonical_nodes` in `status` & `rebuild_vectors`:**
   - `projection_generation.rs:1564` (`unregistered_node_completion_sql`) scans **every** `canonical_nodes` row (active + superseded) and 7-way `LEFT JOIN`s vector/terminal tables -> `3.09 s` at 500k churn, `13.61 s` at 1M churn.
   - `projection_rebuild.rs:120` (`canonical_node_rows`) buffers **all** `canonical_nodes` bodies into a `Vec<CanonicalNodeRow>` in RAM (`+295 MiB` at 500k, `+734 MiB` at 1M) and re-enqueues every superseded row for vector re-embedding.
5. **P2 downstream coupling map:**
   - `search/vector_arm.rs:43` (`historical_dense_incomplete`): already checks `projection_physical_tuple_is_empty(tx, cursor)` when `include_superseded = true` and degrades cleanly to lexical FTS5 (`SoftFallback { branch: Vector }`) without erroring.
   - `logical_export_v2.rs:2619-2656`: validates 4-way row-count equality across `_fathomdb_vector_{rows,spans,row_loc,f32}` and exports only existing rows. Because `P2` deletes from all 4 tables atomically (via `delete_rowid_by_conn` + `DELETE FROM _fathomdb_vector_rows` which triggers `_fathomdb_vector_spans_mapping_delete`), `logical-export/v2` succeeds natively.
   - `projection_generation.rs:1384,1454,1555` & `data_plane_integrity.rs:1606`: unmodified `0.8.39` classifies a committable superseded node with `terminal = 'up_to_date'` and absent vector tuple as `corrupt` (`ProjectionGenerationCorrupt`). Under `P2`, `dense_member_kind_at`, `unregistered_node_completion_sql`, and `node_is_legitimate_non_vector_terminal_only` must recognize `superseded_at IS NOT NULL` as legitimately vector-pruned when active-only retention is enabled.
   - `day2_ops.rs:572`: `Engine::compact` already wires `PackedVectorStore::compact_dead_chunks_on_conn(conn, 1, 4, Some(chunk_cap))` + `PRAGMA incremental_vacuum` + `wal_checkpoint(PASSIVE)`! Under `B0`, `compact` cannot reclaim superseded slots because `live_count` stays `256`; under `P2`, `compact` immediately repacks fragmented mixed chunks and shrinks the SQLite file.

---

## 2. Storage & `dbstat` Breakdown (`100k` Active 384-d Vectors)

All measurements taken after `PRAGMA wal_checkpoint(TRUNCATE)`. `2M` column is linear extrapolation from `0 / 500k / 1M` (`R² > 0.9999`: each `+500k` superseded `Bin1F32` rows adds `+1,503.4 MiB` total DB, of which `+1,074.4 MiB` is vector tables).

| Table / Group (`MiB`) | `0` Churn (`B0`) | `500k` Wave (`B0`, `Bin1F32`) | `500k` Wave (`P2`, `Bin1F32`) | `500k` Wave (`B0`, `Bin1Sq8F32`) | `500k` Wave (`P2`, `Bin1Sq8F32`) | `1M` Wave (`B0`, `Bin1F32`) | `1M` Wave (`P2`, `Bin1F32`) | `2M` Extrap. (`B0`, `Bin1F32`) | `2M` Extrap. (`P2`, `Bin1F32`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `_fathomdb_vector_f32` | 195.8 | 1,174.8 | **195.8** | 1,174.8 | **195.8** | 2,153.8 | **195.8** | ~4,112 | **~196** |
| `_fathomdb_vector_chunks` | 8.0 | 48.1 | **8.0** | 48.1 | **8.0** | 88.1 | **8.0** | ~168 | **~8** |
| `_fathomdb_vector_chunk_sq8` | 0.0 | 0.0 | 0.0 | 228.9 | **38.2** | 0.0 | 0.0 | 0 | 0 |
| `_fathomdb_vector_chunk_attrs` | 3.1 | 18.4 | **3.1** | 18.4 | **3.1** | 33.6 | **3.1** | ~64 | **~3** |
| `_fathomdb_vector_row_loc` | 1.8 | 11.2 | **1.9** | 11.2 | **1.9** | 20.6 | **1.9** | ~39 | **~2** |
| `_fathomdb_vector_rows` (+idx) | 2.8 | 17.6 | **3.0** | 17.6 | **3.0** | 32.3 | **3.0** | ~62 | **~3** |
| `_fathomdb_vector_spans` (+idx) | 3.0 | 18.8 | **3.2** | 18.8 | **3.2** | 34.5 | **3.2** | ~66 | **~3** |
| **Subtotal: All Vector Tables** | **214.6 (66.0%)** | **1,289.0 (70.5%)** | **215.0 (28.5%)** | **1,517.9 (73.8%)** | **253.1 (32.0%)** | **2,363.4 (71.0%)** | **215.0 (18.2%)** | **~4,512 (71.2%)** | **~215 (10.6%)** |
| `canonical_nodes` (+9 indexes) | 30.6 | 179.2 | 179.2 | 179.2 | 179.2 | 327.6 | 327.6 | ~625 | ~625 |
| `search_index` + `search_index_v2` | 36.5 | 224.5 | 224.5 | 224.5 | 224.5 | 410.4 | 410.4 | ~783 | ~783 |
| `_fathomdb_artifact_revisions` + `_projection_terminal` + attrs/props | 43.5 | 135.3 | 135.3 | 135.3 | 135.3 | 226.9 | 226.9 | ~417 | ~417 |
| **Total File Size (`MiB`)** | **325.6** | **1,830.2** | **754.8 (-58.8%)** | **2,059.4** | **793.0 (-61.5%)** | **3,332.4** | **1,181.3 (-64.6%)** | **~6,337** | **~2,034 (-67.9%)** |

> **Key storage takeaway:** `_fathomdb_vector_f32` alone accounts for **`64.6%`** of total DB size at 1M churn (`71.0%` across all vector tables, `73.8%` under `Bin1Sq8F32`). `P1` saves **`0.0 MiB`** (`+0.02 MiB` for `active_head_count` + partial index). `P2` reclaims **`1,075.4 MiB`** at 500k (`Bin1F32`), **`1,266.3 MiB`** at 500k (`Bin1Sq8F32`), and **`2,151.1 MiB`** at 1M (`-90.9%` of vector storage). Also note that FTS5 (`search_index` + `search_index_v2`, `410.4 MiB` at 1M) becomes the largest remaining churn-growing projection once `P2` lands.

---

## 3. Query, Status & Rebuild Benchmarks (`B0` vs `P1` vs `P2`)

### 3.1 Warm & Cold Latency Across Churn & Chunk Layouts (`100k` Active 384-d Vectors)

Warm: `n = 40` queries (`n = 10` for `collapse_grouped`). Cold: `n = 8` (`n = 3` for `collapse_grouped`) after `POSIX_FADV_DONTNEED` + fresh `Engine::open_readonly`.

| Scenario & Variant | `vector_only` Warm `p50/p95/p99` (ms) | `vector_only` Cold `p50/p95` (ms) | `hybrid` Warm `p50` (ms) | `f3_selective` Warm `p50/p95` (ms) | `f3_selective` Cold `p50` (ms) | `collapse_grouped` Warm `p50` (ms) & Diag | `status` Cache-Miss (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| **`0` Churn (`Bin1F32`) — `B0`** | `6.23 / 10.31 / 13.55` | `96.90 / 98.88` | `119.31` | `6.66 / 7.03` | `119.70` | `1,250.3` (`complete=false`*, `rows=10`) | `516.8` |
| **`0` Churn (`Bin1F32`) — `P1` (idx)** | `5.92 / 8.19 / 9.29` | `103.68 / 106.52` | `121.99` | `6.88 / 7.38` | `127.29` | `1,258.7` (`complete=true`, `rows=10`) | `1,041.9` |
| **`500k` Wave (`Bin1F32`) — `B0`** | `25.11 / 29.57 / 31.38` | `464.64 / 532.89` | `402.32` | `35.34 / 36.08` | `603.08` | `97.6` (**`complete=false`, `rows=0`**) | `3,091.2` |
| **`500k` Wave (`Bin1F32`) — `P1` (no idx)** | `6.66 / 8.64 / 10.87` | `132.24 / 133.46` | — | — | — | — | — |
| **`500k` Wave (`Bin1F32`) — `P1` (idx)** | **`6.26 / 8.16 / 9.58`** | **`105.53 / 106.19`** | `384.36` | **`6.94 / 7.91`** | **`128.38`** | `1,247.2` (**`complete=true`, `rows=10`**) | `6,332.5` |
| **`500k` Wave (`Bin1F32`) — `P2`** | **`5.89 / 7.77 / 7.93`** | `129.56 / 129.93` | `379.41` | **`8.05 / 8.50`** | `154.42` | `1,238.3` (**`complete=true`, `rows=10`**) | **`814.2`** |
| **`500k` Mixed 10–50% (`Bin1F32`) — `B0`** | `27.23 / 31.04 / 31.41` | `473.52 / 490.19` | `405.08` | `35.37 / 36.95` | `622.97` | `463.1` (**`complete=false`**, `rows=10`, 83% missed) | `3,034.8` |
| **`500k` Mixed 10–50% (`Bin1F32`) — `P1` (no idx)** | `27.54` (0/2,344 skipped) | `598.09 / 655.82` | — | — | — | — | — |
| **`500k` Mixed 10–50% (`Bin1F32`) — `P1` (idx)†** | `53.80 / 60.56 / 74.28` | `527.74 / 601.96` | `748.01` | `67.49 / 74.62` | `693.65` | `2,164.8` (**`complete=true`, `rows=10`**) | `9,758.9` |
| **`500k` Mixed 10–50% (`Bin1F32`) — `P2`†** | **`13.48 / 18.83 / 23.25`** | **`190.62 / 215.50`** | `694.21` | **`17.19 / 22.28`** | **`233.04`** | `2,205.2` (**`complete=true`, `rows=10`**) | **`1,637.8`** |
| **`500k` Wave (`Bin1Sq8F32`) — `B0`** | `40.89 / 50.69 / 55.79` | `538.99 / 550.56` | `459.68` | `44.85 / 51.99` | `691.73` | `113.7` (**`complete=false`, `rows=0`**) | `3,820.7` |
| **`500k` Wave (`Bin1Sq8F32`) — `P1` (idx)** | **`11.09 / 15.49 / 20.21`** | **`169.28 / 216.09`** | `421.97` | `22.06 / 23.64` | **`177.91`** | `1,442.6` (**`complete=true`, `rows=10`**) | `7,032.0` |
| **`500k` Wave (`Bin1Sq8F32`) — `P2`** | `12.76 / 17.05 / 20.07` | `382.25 / 449.65` | `446.86` | **`18.34 / 21.58`** | `413.52` | `1,542.8` (**`complete=true`, `rows=10`**) | **`910.6`** |
| **`1M` Wave (`Bin1F32`) — `B0`** | `78.82 / 93.94 / 96.36` | `1,231.98 / 1,626.96` | `845.56` | `89.64 / 113.33` | `1,610.21` | `221.1` (**`complete=false`, `rows=0`**) | `13,612.9` |
| **`1M` Wave (`Bin1F32`) — `P1` (no idx)** | `14.89` | `263.32 / 292.27` | — | — | — | — | — |
| **`1M` Wave (`Bin1F32`) — `P1` (idx)** | **`9.21 / 12.29 / 14.15`** | **`158.75 / 166.96`** | `734.42` | **`11.52 / 18.24`** | **`192.74`** | `1,314.5` (**`complete=true`, `rows=10`**) | `21,217.5` |
| **`1M` Wave (`Bin1F32`) — `P2`** | **`7.71 / 9.78 / 10.74`** | **`137.80 / 143.64`** | `742.43` | **`10.20 / 14.50`** | **`161.53`** | `1,354.4` (**`complete=true`, `rows=10`**) | **`1,258.2`** |

> \* `0`-churn `B0` falsely reported `domain_complete = false, stop_reason = "observation_budget"` because of the `grouped.rs:200` exact-`100,000` off-by-one bug.
> † During the `P1 (idx)` + `P2` half of `Run 3` (`500k` mixed), concurrent un-locked background compilation on the shared host elevated all wall-clock timings by `~1.75×` (compare `collapse_grouped` `2,205 ms` vs `1,238 ms` in `Run 2` on identical 391 dense chunks). Within the same window on mixed chunks, **`P2` outperformed `P1 (idx)` by `3.99×` warm (`53.80 -> 13.48 ms`) and `2.77×` cold (`527.74 -> 190.62 ms`)**, because `P1` skipped `0 / 2,344` chunks whereas `P2` compacted `2,344 -> 391` dense chunks (`0` dead slots).

### 3.2 `EXPLAIN QUERY PLAN` & Partial-Index Verification (`P1`)

- **Without partial index (`ALTER TABLE ADD COLUMN active_head_count` only):**
  `SEARCH _fathomdb_vector_chunks USING INDEX _fathomdb_vector_chunks_open_idx (scope=?)`
  SQLite visits all `4,297` table rows at `1M` churn and traverses ~`21 KiB` of overflow BLOB pages per dead chunk just to read trailing column `active_head_count` -> `263.32 ms` cold (`14.89 ms` warm).
- **With partial index (`CREATE INDEX _fathomdb_vector_chunks_active_head_idx ON _fathomdb_vector_chunks(scope, kind, source_type) WHERE active_head_count > 0`):**
  `SEARCH _fathomdb_vector_chunks USING INDEX _fathomdb_vector_chunks_active_head_idx (scope=?)`
  SQLite jumps straight to only the `391` chunks with `active_head_count > 0` -> `158.75 ms` cold (`-104.6 ms` saved vs no partial index; `9.21 ms` warm).
- **Migration cost (`1M` wave):** backfill `active_head_count` across `4,297` chunks = `789.7 ms`; partial index creation = `5.8 ms`; size delta = `+0.02 MiB`.

### 3.3 `projection_rebuild` (`rebuild_vectors`) Wall Time, Pending Queue & Peak RSS

| Scenario | Variant | Sync `rebuild_vectors` Wall (ms) | Rows Invalidated | Post-Rebuild Pending (Re-Embed Queue) | `VmHWM` Delta (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| `0` Churn (`100k` total) | `B0` | `2,202.2` | `300,000` | `100,000` | `0.0` (461.9 -> 461.9) |
| `500k` Wave (`600k` total) | `B0` | `13,584.3` | `1,800,000` | `600,000` (`6×` work) | **`+295.4`** (464.9 -> 760.2) |
| `500k` Wave (`600k` total) | **`P2`** | **`4,172.5` (`3.26×` faster)** | `800,000` | **`100,000` (`6×` less BGE)** | **`0.0`** (streaming active rows) |
| `1M` Wave (`1.1M` total) | `B0` | `77,636.9` (`77.6 s`) | `3,300,000` | `1,100,000` (`11×` work) | **`+733.7`** (476.1 -> 1,209.8) |
| `1M` Wave (`1.1M` total) | **`P2`** | **`6,161.8` (`12.60×` faster)** | `1,300,000` | **`100,000` (`11×` less BGE)** | **`0.0`** (streaming active rows) |
| `2M` Extrap. (`2.1M` total) | `B0` vs `P2` | `~150 s` vs `~10 s` | `6.3M` vs `2.3M` | `2.1M` vs **`100k` (`21×` less BGE)** | `~+1.5 GiB` vs **`0.0`** |

> Note: At observed CPU BGE throughput (~`18.8 docs/s`), re-embedding `1.1M` rows under `B0` would take **~16.3 hours** on CPU vs **~1.5 hours** for `100k` active heads under `P2` (**~14.8 hours saved**).

### 3.4 `P2` Compaction Cost, Live Supersession Write Overhead & Downstream Verification

- **Bulk pruning & chunk compaction (`P2`):**
  - **`500k` Wave (`Bin1F32`):** slot deletion (`500k` slots, 1,953 chunks auto-dropped at `live_count == 0`) = `3.78 s`; `compact_dead_chunks_on_conn(1, 4, None)` = `0.43 ms` (`0` sparse chunks); `PRAGMA incremental_vacuum` + `wal_checkpoint(TRUNCATE)` reclaiming `1,075 MiB` = `22.77 s`.
  - **`500k` Mixed 10–50% (`Bin1F32`):** slot deletion (`500k` slots across all `2,344` chunks) = `12.83 s`; **`compact_dead_chunks_on_conn(1, 4, None)` repacked all `2,344 -> 391` dense chunks (`0` dead slots!) in only `648.4 ms`**; `incremental_vacuum` + checkpoint reclaiming `1,069 MiB` = `26.17 s`.
  - **`1M` Wave (`Bin1F32`):** slot deletion (`1M` slots) = `19.85 s`; chunk compaction = `16.2 ms` (`1` boundary chunk retired, `391` dense chunks, `0` dead slots); `incremental_vacuum` + checkpoint reclaiming `2,151 MiB` = `130.75 s` (note: online `Engine::compact(max_pages)` bounds this incrementally in 256-page slices without blocking readers!).
- **Live single-row `Engine::write` supersession latency (`500` real updates on a `2,000`-active DB):**
  - `B0`: `p50 = 0.735 ms`, `p95 = 2.562 ms`, `1,001.0 writes/s`
  - `P1` (`active_head_count` inline): `p50 = 0.726 ms`, `p95 = 2.291 ms`, `1,025.4 writes/s` (**zero measurable overhead**)
  - `P2` (slot zeroing + `_fathomdb_vector_{row_loc,f32,rows,spans}` deletion inline): `p50 = 1.131 ms`, `p95 = 4.298 ms`, `720.4 writes/s` (`+0.396 ms/write` incremental cost — eliminates future bulk-prune spikes!)
- **Downstream surface verification under `P2`:**
  1. `include_superseded = true` search: **PASS** — returns `10` lexical hits with `Some(SoftFallback { branch: Vector })`, zero error.
  2. `projection_rebuild` (`rebuild_vectors`): **PASS** — terminates superseded rows without RAM buffering and re-enqueues only `100,000` active heads (`11×` less work at 1M).
  3. `logical-export/v2` (`export_logical_archive_v2(..., include_vectors: true)`): **PASS** — exported clean 18-file archive (`source_schema_version: 41`, verified SHA-256 manifest, 4-way vector table counts all equal `100,000`).
  4. `doctor` (`check_integrity(full: true)` + `check_data_plane_integrity`): **PASS (`0` findings)** under P2-aware `dense_member_kind_at` / `node_is_legitimate_non_vector_terminal_only`. **Critical compatibility finding:** unmodified `0.8.39` `read_projection_generation_status()` fails closed with `ProjectionGenerationCorrupt` when opening a P2 active-only DB because `unregistered_node_completion_sql` treats `terminal = 'up_to_date' AND sidecar IS NULL AND enrolled` as corruption.

---

## 4. Oracle Parity Verification (`B0` Disabled-Optimization Oracle vs `P1` & `P2`)

| Comparison | Query Surface | Queries Compared | `rank_changes` | `max_score_diff` |
| --- | --- | ---: | ---: | ---: |
| `collapse-oracle` (`10k` act + `20k` sup, under budget): `P1` vs `B0` | `collapse_grouped` | `10` | **`0`** | **`0.0`** |
| `collapse-oracle` (`10k` act + `120k` sup, over budget): `B0` vs `P1` | `collapse_grouped` | `10` | `B0`: `0` hits (`observation_budget`) -> `P1`: `10` hits (`domain_end`) | — |
| `0` churn, `500k` wave, `500k` mixed, `500k` `Bin1Sq8F32`, `1M` wave: **`P1` vs `B0`** | `vector_only` | `200` (`5 × 40`) | **`0`** | **`0.0`** |
| `0` churn, `500k` wave, `500k` mixed, `500k` `Bin1Sq8F32`, `1M` wave: **`P1` vs `B0`** | `hybrid` | `200` (`5 × 40`) | **`0`** | **`0.0`** |
| `0` churn, `500k` wave, `500k` mixed, `500k` `Bin1Sq8F32`, `1M` wave: **`P1` vs `B0`** | `f3_selective` | `200` (`5 × 40`) | **`0`** | **`0.0`** |
| `500k` wave, `500k` mixed, `500k` `Bin1Sq8F32`, `1M` wave: **`P2` vs `B0`** | `vector_only` + `hybrid` + `f3_selective` | `480` (`4 × 120`) | **`0`** | **`0.0`** |

Every single active-head ranking and floating-point score across **1,090 compared queries** matched `B0` with **`0` rank changes and `0.0` score diff**.

---

## 5. `P3` Unchanged-Body Vector Reuse Benchmark (Real Local Cached `CandleBgeEmbedder`)

Executed offline on real `CandleBgeEmbedder` (`bge-small-en-v1.5`, 384-d, CPU) over `500` and `1,000` single-row metadata/property-only supersessions (`old.body == new.body`, updating `Filterable` property `status_tag: "draft_v1" -> "reviewed_v2"`), preserving the `1:1 rowid == write_cursor` invariant synchronously inside the write transaction.

| Batch Size | Mode | Write Time (ms) | Drain / Embed Time (ms) | Total E2E Readiness (ms) | E2E Throughput (`updates/s`) | Speedup | Reused / Total | `max_l2` vs BGE | Exact Bit Matches | `rowid == write_cursor` & Integrity |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `500` | Baseline (BGE re-embed) | `683.97` | `30,433.72` | `31,117.69` | `16.07` | `1.00×` | `0 / 500` | — | — | Pass |
| `500` | **`P3` (SQLite vector reuse)** | `763.96` (`+0.16 ms/wr`) | **`3.74`** | **`767.70`** | **`651.30`** | **`40.53×`** | **`500 / 500`** | **`0.0`** | **`500 / 500`** | **Pass (`1:1`)** |
| `1,000` | Baseline (BGE re-embed) | `1,218.59` | `51,964.11` | `53,182.70` | `18.80` | `1.00×` | `0 / 1,000` | — | — | Pass |
| `1,000` | **`P3` (SQLite vector reuse)** | `1,459.29` (`+0.24 ms/wr`) | **`3.74`** | **`1,463.03`** | **`683.51`** | **`36.35×`** | **`1,000 / 1,000`** | **`0.0`** | **`1,000 / 1,000`** | **Pass (`1:1`)** |

**Why `P3` is a slam-dunk:**

- Adds only **`+0.16 – 0.24 ms`** per metadata-only write while eliminating **`~52 ms`** of CPU BGE inference per row (**`36×–40×`** end-to-end speedup), making updated records **immediately vector-searchable and `Ready` inside the write commit**!
- Also composes cleanly with `P2`: read `old_emb` + span from `_fathomdb_vector_f32`/`_spans` *before* `P2` deletes the superseded row, then insert the reused vector at the new `write_cursor` — zero wasted compute AND zero disk bloat!
- Edge cases to preserve in production: require `old.body == new.body`, `old.kind == new.kind`, same default profile/dimension (already store-global), and `prior_cursor` already committed in `_fathomdb_vector_{rows,spans,f32}` (otherwise fall back to normal async embedding). If `mean_vec` is not yet pinned (`< 256` rows), still feed the reused vector into the mean-centering accumulator or skip reuse until `mean_vec IS NOT NULL`.

---

## 6. Schema `41` vs Schema `42` Assessment

| Change | Can Ship Under Schema `41`? | Recommendation | Rationale |
| --- | :---: | --- | --- |
| `grouped.rs:238` + `:200` fix | **Yes** | **Ship immediately (Schema 41 safe)** | Pure query-side bugfix; zero on-disk format change. |
| `P3` unchanged-body vector reuse | **Yes** | **Ship default-on (Schema 41 safe)** | Produces bit-identical Path A rows (`1:1 rowid == write_cursor`); fully readable by `0.8.39`. |
| `P2` opt-in active-only vector retention | **No (unsafe on Schema 41)** | **Gate on Schema 42** | Unmodified `0.8.39` fails closed with `ProjectionGenerationCorrupt` when opening a P2 DB. Schema 42 adds explicit durable `vector_retention TEXT NOT NULL DEFAULT 'all_revisions'` on `_fathomdb_embedder_profiles` (included in `declaration_digest`), so `0.8.39` cleanly refuses on `user_version = 42` instead of reporting false corruption. |
| `P1` `active_head_count` + partial index | **No (DDL change)** | **Optional additive Tier B in Schema 42** | Only worth including in Schema 42 if `vector_retention = 'all_revisions'` must also accelerate wave-churn stores; remember to pair `active_head_count` with partial index `WHERE active_head_count > 0` (or place it ahead of BLOB columns in fresh bootstrap DDL). |

---

## 7. Concrete Gate 1 Go/No-Go Plan

1. **GO — Slice A (`Schema 41`-safe immediate wins):**
   - Fix `packed_vector/grouped.rs` (`observed += 1` moved after `active_mask`/`lifecycle`/`eligibility` checks on both scan and preselection branches, plus exact-`100k` loop-exit fix).
   - Ship `P3` unchanged-body vector reuse in `write_commit.rs` (preserving `1:1 rowid == write_cursor`, guarded on `mean_vec IS NOT NULL` or accumulator parity, falling back cleanly when prior revision is still pending).
2. **GO — Slice B (`Schema 42` opt-in `P2` active-only vector retention):**
   - Add `vector_retention TEXT NOT NULL DEFAULT 'all_revisions' CHECK(vector_retention IN ('all_revisions', 'active_only'))` to `_fathomdb_embedder_profiles` (Schema 42 Tier B) and wire opt-in configuration + `declaration_digest`.
   - Under `'active_only'`: prune superseded vector slots inline in `vector_storage::refresh_vector_eligibility_for_cursor` (reusing `delete_rowid_by_conn` + `_fathomdb_vector_rows` delete), stream active-only rows in `rebuild_vectors`, filter `superseded_at IS NULL` in `projection_generation` & `dense_member_kind_at`, recognize pruned superseded rows in `data_plane_integrity`, and rely on existing `Engine::compact` (`compact_dead_chunks_on_conn` + `incremental_vacuum`) for bounded online chunk reclamation.
   - Bonus follow-up candidate (`0.8.40+` or `0.8.41`): apply the same streaming fix to `projection_rebuild::canonical_node_rows` even under `'all_revisions'` to eliminate the `+734 MiB` RSS spike at `1M` churn, and consider FTS5 superseded-row pruning (`410 MiB` at `1M` churn, `742 ms` warm hybrid `p50`).
3. **CONDITIONAL GO — `P1` (`active_head_count` zone map + partial index):**
   - Only bundle into Schema 42 if operators require fast wave-churn scans while keeping `vector_retention = 'all_revisions'` (`include_superseded = true` dense recall). Do **not** rely on `P1` as a substitute for `P2`, because `P1` yields **0% chunk skipping on mixed-churn workloads** and **0% disk/rebuild/status reclamation**.

---

## 8. Embedded Machine-Readable Summary JSON

```json
{
  "spike": "S1-1H-2",
  "base_commit": "3dea3dff9c77840e91dc97a5d4a832ff6a90d01c",
  "active_vectors": 100000,
  "dim": 384,
  "runs": {
    "0_wave_bin1f32": {
      "b0": {"db_mib": 325.645, "vec_tables_mib": 214.64, "vec_warm_p50_ms": 6.234, "vec_cold_p50_ms": 96.902, "f3_warm_p50_ms": 6.66, "status_miss_ms": 516.778, "rebuild_ms": 2202.205, "collapse_complete": false},
      "p1": {"db_mib": 325.664, "vec_warm_p50_ms": 5.919, "vec_cold_p50_ms": 103.681, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0}
    },
    "500k_wave_bin1f32": {
      "b0": {"db_mib": 1830.207, "vec_tables_mib": 1289.04, "vec_warm_p50_ms": 25.111, "vec_cold_p50_ms": 464.637, "f3_warm_p50_ms": 35.339, "f3_cold_p50_ms": 603.08, "status_miss_ms": 3091.179, "rebuild_ms": 13584.271, "rebuild_pending": 600000, "rebuild_rss_delta_mib": 295.39, "collapse_rows": 0, "collapse_complete": false},
      "p1": {"db_mib": 1830.227, "zero_chunks": 1953, "total_chunks": 2344, "vec_warm_p50_ms": 6.26, "vec_cold_p50_ms": 105.531, "vec_cold_no_idx_p50_ms": 132.243, "f3_warm_p50_ms": 6.942, "f3_cold_p50_ms": 128.382, "collapse_rows": 10, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0},
      "p2": {"db_mib": 754.836, "vec_tables_mib": 214.99, "vec_warm_p50_ms": 5.894, "vec_cold_p50_ms": 129.565, "f3_warm_p50_ms": 8.048, "f3_cold_p50_ms": 154.417, "status_miss_ms": 814.194, "rebuild_ms": 4172.488, "rebuild_pending": 100000, "compact_chunks_ms": 0.429, "collapse_rows": 10, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0}
    },
    "500k_mixed_bin1f32": {
      "b0": {"db_mib": 1830.395, "vec_warm_p50_ms": 27.234, "vec_cold_p50_ms": 473.521, "f3_warm_p50_ms": 35.373, "f3_cold_p50_ms": 622.973, "status_miss_ms": 3034.797, "collapse_complete": false},
      "p1": {"zero_chunks": 0, "total_chunks": 2344, "vec_warm_p50_ms": 53.801, "vec_cold_p50_ms": 527.74, "vec_warm_no_idx_p50_ms": 27.54, "vec_cold_no_idx_p50_ms": 598.092, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0},
      "p2": {"db_mib": 761.184, "chunks_repacked": "2344->391", "compact_chunks_ms": 648.412, "verified_dead": 0, "vec_warm_p50_ms": 13.484, "vec_cold_p50_ms": 190.622, "f3_warm_p50_ms": 17.192, "f3_cold_p50_ms": 233.043, "status_miss_ms": 1637.845, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0}
    },
    "500k_wave_bin1sq8f32": {
      "b0": {"db_mib": 2059.383, "sq8_mib": 228.902, "vec_tables_mib": 1517.94, "vec_warm_p50_ms": 40.89, "vec_cold_p50_ms": 538.988, "collapse_rows": 0},
      "p1": {"vec_warm_p50_ms": 11.086, "vec_cold_p50_ms": 169.282, "collapse_rows": 10, "oracle_rank_changes": 0},
      "p2": {"db_mib": 793.039, "sq8_mib": 38.16, "vec_tables_mib": 253.14, "vec_warm_p50_ms": 12.76, "status_miss_ms": 910.573, "oracle_rank_changes": 0}
    },
    "1m_wave_bin1f32": {
      "b0": {"db_mib": 3332.41, "vec_tables_mib": 2363.42, "vec_warm_p50_ms": 78.819, "vec_cold_p50_ms": 1231.98, "f3_warm_p50_ms": 89.636, "f3_cold_p50_ms": 1610.206, "status_miss_ms": 13612.861, "rebuild_ms": 77636.905, "rebuild_pending": 1100000, "rebuild_rss_delta_mib": 733.68, "collapse_rows": 0, "collapse_complete": false},
      "p1": {"db_mib": 3332.43, "zero_chunks": 3906, "total_chunks": 4297, "backfill_ms": 789.728, "vec_warm_p50_ms": 9.211, "vec_cold_p50_ms": 158.751, "vec_cold_no_idx_p50_ms": 263.317, "f3_warm_p50_ms": 11.522, "f3_cold_p50_ms": 192.738, "collapse_rows": 10, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0},
      "p2": {"db_mib": 1181.336, "vec_tables_mib": 214.97, "vec_warm_p50_ms": 7.707, "vec_cold_p50_ms": 137.804, "f3_warm_p50_ms": 10.199, "f3_cold_p50_ms": 161.535, "status_miss_ms": 1258.186, "rebuild_ms": 6161.81, "rebuild_pending": 100000, "collapse_rows": 10, "collapse_complete": true, "oracle_rank_changes": 0, "oracle_max_score_diff": 0.0}
    },
    "p3_real_bge_500": {"baseline_e2e_ms": 31117.69, "p3_e2e_ms": 767.7, "speedup_x": 40.53, "reused": 500, "max_l2": 0.0, "exact_bit_matches": 500, "rowid_eq_cursor": true},
    "p3_real_bge_1000": {"baseline_e2e_ms": 53182.7, "p3_e2e_ms": 1463.03, "speedup_x": 36.35, "reused": 1000, "max_l2": 0.0, "exact_bit_matches": 1000, "rowid_eq_cursor": true},
    "live_supersession_500_writes_ms": {"b0_p50": 0.735, "p1_p50": 0.726, "p2_p50": 1.131}
  }
}
```
