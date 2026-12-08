---
title: Path A Vector Layer — Packed SQLite BLOB + Rust SIMD Engine Design
status: PROPOSED
date: 2026-12-08
target_release: 0.8.36
---

# Path A Vector Layer — Architecture & Storage Design

## 1. Motivation & Invariants

Experiment E1 (`10k`–`2M`, 384-d) demonstrated that `sqlite-vec` (`vec0`) virtual-table per-row overhead accounts for `~90%` of phase-1 query latency (`503.6 ms` p50 @ 2M vs. `50.1 ms` p50 @ 2M for packed-BLOB Rust AVX2 SIMD; `< 100 ms` p50 crossover shifts from `~387k` to `~4.0M` rows).

Path A replaces the `vec0` virtual table with **normal SQLite tables + packed `BLOB` chunks** scanned by `fathomdb-vector-simd` (`x86_64` AVX2/FMA + `aarch64` NEON + portable fallback) inside the caller's `rusqlite::Transaction` ([ADR-0.8.36-path-a-vector-storage.md](../adr/ADR-0.8.36-path-a-vector-storage.md)). It preserves all FathomDB invariants:

1. **Single-file WAL ACID & `SAVEPOINT` Atomicity:** All vector chunks, metadata, and `f32` payloads live in the primary SQLite database file; every multi-table write/delete uses nested `SAVEPOINT` atomicity and `INSERT ... RETURNING`.
2. **MVCC Snapshot & `FrozenReadContextV1`:** Reads execute inside the caller's `BEGIN DEFERRED` transaction, requiring zero external snapshot/freshness handshake.
3. **`Engine::open_readonly` & Stage 1 Replication (`0.8.37`) Readiness:** Normal SQLite B-trees require no virtual-table shadow-table special handling under `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` or WAL shipping, and keep `logical-export/v2` uncentered `f32` portability + clean `embedder = None` opening intact.
4. **GDPR Physical Erasure (`PRAGMA secure_delete = ON`):** Deletions/excisions zero dead slots (including binary codes, `rowid`s, metadata, statuses, sibling SQ8 codes, and dynamic attributes) inside packed chunks, drop empty chunks + sibling rows, and delete `f32` rows inside the erasing transaction; `erasure` finishes with `PRAGMA wal_checkpoint(TRUNCATE)` + `incremental_vacuum` (respecting `ExplicitMaintenance`) so zero pre-image WAL/freelist residue survives on disk.
5. **Fail-Closed Validation:** Corrupted BLOB lengths, out-of-range integer headers (`row_count`, `live_count`, `slot`), `NaN`/`±Inf` inputs, invalid attributes, and dimension mismatches return typed errors (`PackedVecError` / `EngineError`) and never panic or perform out-of-bounds reads in release builds.

---

## 2. Schema Layout (Normal SQLite Tables, Schema `41`)

At `SCHEMA_VERSION = 41` (`40` `TABLE_MANIFEST` tables per `H3`), vector metadata unifies into `_fathomdb_embedder_profiles` via additive `ALTER TABLE` (`chunk_rows = 256`, `quant_mode = 'bin1_f32'`, `model_blob`), alongside **`5` new `OptInVector` tables** (`_fathomdb_vector_{chunks,chunk_attrs,chunk_sq8,row_loc,f32}` with `row_owned_cursor_column: None`), while retaining `_fathomdb_vector_rows` (N:1 `vector_rowid`-to-`write_cursor` ownership) and `_fathomdb_vector_spans` (no `UNIQUE(write_cursor)` on `_fathomdb_vector_row_loc` or `_fathomdb_vector_f32`):

### 2.1 `_fathomdb_embedder_profiles` (Unified Profile & Vector Metadata)

- `profile TEXT PRIMARY KEY` (`'default'`)
- `name TEXT NOT NULL`, `revision TEXT NOT NULL`
- `dimension INTEGER NOT NULL` (`> 0`)
- `mean_vec BLOB` (nullable `[f32 LE; dimension]`; when pinned, Phase-1 binary quantization uses `embedding - mean_vec` and query Phase 1 uses `query - mean_vec`, while Phase-2 `SQ8`/`f32` rerank stays **uncentered**)
- `chunk_rows INTEGER NOT NULL DEFAULT 256` (`> 0`; default `256` per `H5` for low single-row WAL write amplification)
- `quant_mode TEXT NOT NULL DEFAULT 'bin1_f32'` (`'bin1_f32'` default per `H1`, `'bin1_sq8_f32'`, or future `'rabitq_f32'`)
- `model_blob BLOB` (nullable reserved field for future RaBitQ rotation/WHT parameters)

### 2.2 `_fathomdb_vector_chunks` (Packed Phase-1 Scan Units + Zone Maps)

Each row packs up to `chunk_rows` vectors sharing `(scope, kind, source_type)`:

- `chunk_id INTEGER PRIMARY KEY AUTOINCREMENT`
- `scope TEXT NOT NULL`, `kind TEXT NOT NULL`, `source_type TEXT NOT NULL` (`'article'`, `'edge_fact'`, or enrolled `_fathomdb_vector_kinds` source type)
- `row_count INTEGER NOT NULL` (`1..=chunk_rows`), `live_count INTEGER NOT NULL` (`1..=row_count`; zero-live chunks are deleted)
- **Chunk Zone Maps (tight bounds verified against live slots):**
  `min_valid_from INTEGER NOT NULL`, `max_valid_until INTEGER NOT NULL`, `min_created_at INTEGER NOT NULL`, `max_created_at INTEGER NOT NULL`.
- **Packed Column BLOBs (strict exact-length invariants verified via `checked_mul`):**
  - `rowids_blob BLOB` — `[i64 LE; row_count]` (`row_count * 8` bytes)
  - `bin_blob BLOB` — `[u8; row_count * dim.div_ceil(8)]` (1-bit sign-quantized `embedding - mean_vec`)
  - `active_mask BLOB` — bitset (`row_count.div_ceil(8)` bytes; trailing unused bits in final byte MUST be `0`)
  - `lifecycle_blob BLOB` — `[u8; row_count]` (**2-bit bitmask `0..=3`**: `0`=active, `1`=inactive, `2`=superseded, `3`=inactive+superseded)
  - `valid_from_blob BLOB`, `valid_until_blob BLOB`, `created_at_blob BLOB` — `[i64 LE; row_count]` each (normalized closed `[lower, upper]` bounds via `vector_validity_bounds`)
  - `statuses_blob BLOB` — packed `[u16 LE len, utf8 bytes]` per slot (`2 B/slot` for default empty `""`; zeroed on delete)
  - `quant_factors_blob BLOB` — nullable reserved column (`[f32; 2]` per slot = `row_count * 8` bytes) for future RaBitQ norm/dot correction factors
- Indexes: `(scope, kind, live_count)` and `(source_type, scope, live_count)`.

### 2.3 `_fathomdb_vector_chunk_sq8` (Opt-In Sibling Chunk-Packed SQ8, `TC-1664aac6`)

- `chunk_id INTEGER PRIMARY KEY`, `sq8_blob BLOB NOT NULL`
- Populated **only** when `quant_mode == 'bin1_sq8_f32'` (`H1`; default `'bin1_f32'` leaves this table strictly empty).
- Fixed-stride layout: `[u8; row_count * (8 + dim)]`, where each live slot holds `[min_f32_le (4B), scale_f32_le (4B), q0..q_{dim-1} (u8)]` (uncentered `f64`-scaled SQ8) and every dead slot is all-zero (`0u8`).
- Phase-2 SQ8 rerank carries `(chunk_id, slot, chunk_row_count)` on Phase-1 `BitCandidate`s (excluded from `(dist, rowid)` ordering) and groups candidates by `chunk_id`, performing one SQLite B-tree read per touched chunk rather than per-candidate lookups.

### 2.4 `_fathomdb_vector_chunk_attrs` (Opt-In Pre-KNN `Filterable` Properties, `> 8` Supported)

- `chunk_id INTEGER NOT NULL`, `attr_key TEXT NOT NULL`, `values_blob BLOB NOT NULL`, `PRIMARY KEY (chunk_id, attr_key)`
- Layout: `[presence_mask: row_count.div_ceil(8) bytes] + row_count * [u16 LE len, utf8 bytes]`.
- Sparse-key invariants:
  1. Late-appearing `attr_key` on tail-append or `update_attrs_for_rowid` backfills all prior slots as absent (`bit = 0`, `len = 0`).
  2. Omitted existing `attr_key` on tail-append extends with absent slots, resizing `presence_mask` across `8`-slot byte boundaries.
  3. Present empty `""` (`bit = 1, len = 0`) is strictly distinct from absent/deleted (`bit = 0, len = 0`); trailing padding bits in `presence_mask` MUST be `0`.
  4. Duplicate `attr_key`, empty `attr_key`, or `value.len() > u16::MAX` fails closed before mutating SQLite; dead slots are cleared and keys with zero surviving present slots are pruned on update/delete/compaction.

### 2.5 `_fathomdb_vector_row_loc` & `_fathomdb_vector_f32`

- `_fathomdb_vector_row_loc`: `rowid INTEGER PRIMARY KEY, chunk_id INTEGER NOT NULL, slot INTEGER NOT NULL, created_at INTEGER NOT NULL, status TEXT NOT NULL DEFAULT ''`
- `_fathomdb_vector_f32`: `rowid INTEGER PRIMARY KEY, embedding BLOB NOT NULL` (`dim * 4` little-endian uncentered `f32` bytes; no `sq8` column).

---

## 3. Write, Update, Delete, Mean-Pin & Compaction Semantics

1. **Input Validation:** Reject `dim == 0`, `vec.len() != dim`, duplicate `rowid`s within a single batch, invalid `lifecycle` (`> 3`), invalid attributes, or any non-finite component (`NaN`/`±Inf`) before mutating SQLite.
2. **`SAVEPOINT` Atomicity & Tail-Append:** `upsert_batch_with_source_type`, `delete_rowid`, `update_eligibility_for_rowid`, `update_attrs_for_rowid`, `set_mean_and_requantize`, and `compact_dead_chunks` wrap all multi-table mutations in nested SQLite `SAVEPOINT`s and use `INSERT ... RETURNING`.
3. **In-Place Updates:** `update_eligibility_for_rowid` updates lifecycle, temporal bounds, and tight zone maps without rewriting `f32`/`sq8` payloads; `update_attrs_for_rowid` updates `_fathomdb_vector_chunk_attrs` in place.
4. **Mean-Centering Pin & Recompute:** `set_mean_and_requantize` validates stored `_fathomdb_vector_f32.embedding`, updates `_fathomdb_embedder_profiles.mean_vec`, and re-quantizes every live slot's `bin_blob` while keeping `_fathomdb_vector_chunk_sq8` uncentered.
5. **Delete / Erasure (`PRAGMA secure_delete = ON`):** Zeros dead slots across `_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_sq8`, and `_fathomdb_vector_chunk_attrs`, recomputes tight zone maps, deletes `_fathomdb_vector_row_loc` + `_fathomdb_vector_f32`, and drops empty chunk + sibling rows.
6. **Bounded Chunk Compaction (`compact_dead_chunks`):** Re-packs sparse chunks (`dead_slots * den >= row_count * num`, optionally bounded by `max_chunks`) into dense chunks across `chunks`, `chunk_sq8`, and `chunk_attrs`, failing closed if any live slot lacks a matching `_fathomdb_vector_row_loc` row.

---

## 4. Query Path, Bounded Integrity & Migration

- **Internal `&[f32]` Seam (`S8-P1`):** `search_filtered_with_explain` takes `&[f32]` and reads vector metadata from `_fathomdb_embedder_profiles` without requiring a live `EmbedDispatcher`.
- **Pre-KNN Eligibility:** Evaluates `active_mask`, 2-bit `lifecycle`, `status`, temporal bounds (strictly enforced for `kind == "edge_fact"` even when `include_out_of_window == true`), `created_after`, and `_fathomdb_vector_chunk_attrs` equality before Hamming insertion into the `top_k_bit` heap (deterministic `(dist, rowid)` tie-breaking).
- **Bounded Integrity (`verify_integrity_chunked`):** Starts from `i64::MIN` when `after_chunk_id` is `None` (`<= 10_000` work units/call) and verifies all 5 tables, exact BLOB lengths, tight zone maps, zeroed dead slots, zero trailing mask bits, `row_loc`/`f32`/`chunk_sq8` bijections, orphan attr absence, and bit-exact `bin_blob`/`sq8_blob` parity.
- **Migration (`37..=40 -> 41`, `H2`):** `sqlite-vec` is feature-gated behind `legacy-vec0-migrate` on `fathomdb-cli` (and migration tests) only; atomic `BEGIN IMMEDIATE` migration packs `vector_default` into Path A tables, verifies integrity, and runs `DELETE FROM vector_default` before `DROP TABLE vector_default`.
