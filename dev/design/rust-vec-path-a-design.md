---
title: Path A Vector Layer — Packed SQLite BLOB + Rust SIMD Engine Design
status: ACTIVE
date: 2026-12-30
target_release: 0.8.39
blast_radius: fathomdb-vector-simd; fathomdb-schema; fathomdb-engine; fathomdb-cli; fathomdb-inspector; REQ-011, REQ-025c, REQ-028b, REQ-028c, REQ-040, REQ-044, REQ-051 (superseded by ADR #105), SM-REQ-02, SM-REQ-03, SM-REQ-07, SM-REQ-11, SM-REQ-12, D2-REQ-01, D2-REQ-02, D2-REQ-03, INS-04, INS-08.4, INS-09.3
---

# Path A Vector Layer — Architecture & Storage Design

## 0. Governance & Requirement Traceability

| Governance Authority | Traced IDs | Path A Contract Coverage |
| --- | --- | --- |
| Core Requirements & ACs (`dev/requirements.md`, `dev/acceptance.md`) | `REQ-011`, `REQ-025c`, `REQ-028b/c`, `REQ-040`, `REQ-044`, `REQ-051` (superseded by `#105`), `AC-027c/d`, `AC-035b`, `AC-050c`, `AC-055`, `AC-058`, `AC-072`, `AC-075`, `AC-080` | Same-file SQLite WAL ACID vector storage, exact 1-bit + `f32`/opt-in `SQ8` scan via `fathomdb-vector-simd`, GDPR `secure_delete` slot zeroing, `--rebuild-vectors` + `CorruptionLocator::TableRow`, and `recall@10 >= 0.90` on real BGE. |
| Schema & Day-2 (`dev/design/schema-management/requirements-and-acceptance.md`) | `SM-REQ-02`, `SM-REQ-03`, `SM-REQ-07`, `SM-REQ-11`, `SM-REQ-12`, `D2-REQ-01`, `D2-REQ-02`, `D2-REQ-03` | Tier B atomic `40 -> 41` migration (`S41-PATH-A-VECTOR`), CLI-only `legacy-vec0-migrate` `< 41` SDK carve-out, `logical-export/v2` `--reuse-vectors` portability, `VACUUM INTO`, bounded `compact_dead_chunks`, and `10_000`-unit resumable DPI. |
| Inspector (`dev/inspector/{needs,requirements,acceptance}.md`) | `V01-N04`, `V01-N06`, `INS-04`, `INS-08.4`, `INS-09.3` | Schema `41` `TABLE_MANIFEST` (`40` tables) admission without `sqlite-vec`, inspecting stored vector representations, mean-centering state, and bounded similarity neighborhoods over Path A tables. |
| Accepted ADRs | `ADR-0.8.36` (`#105`), `ADR-0.8.34` (`#104`), `ADR-0.6.0` `#8`, `#9`, `#11`, `#11b` | Ratified HITL Gate 1 rulings `H1`–`H5` (`Bin1F32` default, sibling `_fathomdb_vector_chunk_sq8`, CLI-only `legacy-vec0-migrate`, `SCHEMA_VERSION = 41`, no-shims `--rebuild-vectors`). |

## 1. Motivation & Invariants

Experiment E1 (`10k`–`2M`, 384-d) demonstrated that `sqlite-vec` (`vec0`) virtual-table per-row overhead accounts for `~90%` of phase-1 query latency (`503.6 ms` p50 @ 2M vs. `50.1 ms` p50 @ 2M for packed-BLOB Rust AVX2 SIMD; `< 100 ms` p50 crossover shifts from `~387k` to `~4.0M` rows).

Path A replaces the `vec0` virtual table with **normal SQLite tables + packed `BLOB` chunks** scanned by `fathomdb-vector-simd` (`x86_64` AVX2/FMA + `aarch64` NEON + portable fallback) inside the caller's `rusqlite::Transaction` ([ADR-0.8.36-path-a-vector-storage.md](../adr/ADR-0.8.36-path-a-vector-storage.md)). It preserves all FathomDB invariants:

1. **Single-file WAL ACID & `SAVEPOINT` Atomicity:** All vector chunks, metadata, and `f32` payloads live in the primary SQLite database file; every multi-table write/delete uses nested `SAVEPOINT` atomicity and `INSERT ... RETURNING`.
2. **MVCC Snapshot & `FrozenReadContextV1`:** Reads execute inside the caller's `BEGIN DEFERRED` transaction, requiring zero external snapshot/freshness handshake.
3. **Read-Only SQLite & Stage 1 Replication Readiness:** Normal SQLite B-trees require no virtual-table shadow-table special handling under `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` or Stage 1 WAL shipping (shipped in `0.8.38`, `ADR #108`/`#109`), and keep `logical-export/v2` uncentered `f32` portability + clean `EmbedderChoice::None` opening intact.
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
- `model_blob BLOB` (nullable reserved field for future RaBitQ rotation/WHT parameters; MUST be `NULL` under `bin1_f32` and `bin1_sq8_f32` — fail-closed otherwise)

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
  - `quant_factors_blob BLOB` — nullable reserved column (`[f32; 2]` per slot = `row_count * 8` bytes) for future RaBitQ norm/dot correction factors; MUST be `NULL` under `bin1_f32` and `bin1_sq8_f32` (fail-closed otherwise)
- Indexes (canonical names single-sourced in `fathomdb_schema::PATH_A_VECTOR_TABLES_SQL`):
  - `_fathomdb_vector_chunks_filter_idx` on `_fathomdb_vector_chunks(scope, kind, live_count)`
  - `_fathomdb_vector_chunks_st_idx` on `_fathomdb_vector_chunks(source_type, scope, live_count)`
  - `_fathomdb_vector_chunks_open_idx` on `_fathomdb_vector_chunks(scope, kind, source_type, row_count)` (covering index for `O(1)` open-chunk tail-append lookup without temp B-tree or BLOB reads)

### 2.3 `_fathomdb_vector_chunk_sq8` (Opt-In Sibling Chunk-Packed SQ8, `TC-1664aac6`)

- `chunk_id INTEGER PRIMARY KEY`, `sq8_blob BLOB NOT NULL`
- Populated **only** when `quant_mode == 'bin1_sq8_f32'` (`H1`; default `'bin1_f32'` leaves this table strictly empty).
- Fixed-stride layout: `[u8; row_count * (8 + dim)]`, where each live slot holds `[min_f32_le (4B), scale_f32_le (4B), q0..q_{dim-1} (u8)]` (uncentered `f64`-scaled SQ8) and every dead slot is all-zero (`0u8`).
- Phase-2 SQ8 rerank carries `(chunk_id, slot, chunk_row_count)` on Phase-1 `BitCandidate`s (excluded from `(dist, rowid)` ordering) and groups candidates by `chunk_id`, performing one SQLite B-tree read per touched chunk rather than per-candidate lookups.

### 2.4 `_fathomdb_vector_chunk_attrs` (Opt-In Pre-KNN `Filterable` Properties, `> 8` Supported)

- `chunk_id INTEGER NOT NULL`, `attr_key TEXT NOT NULL`, `values_blob BLOB NOT NULL`, `PRIMARY KEY (chunk_id, attr_key)`
- Layout: `[presence_mask: row_count.div_ceil(8) bytes] + row_count * [u32 LE len, utf8 bytes]`.
- Sparse-key invariants & FathomDB typed-value encoding contract:
  1. Late-appearing `attr_key` on tail-append or `update_attrs_for_rowid` backfills all prior slots as absent (`bit = 0`, `len = 0`).
  2. Omitted existing `attr_key` on tail-append extends with absent slots, resizing `presence_mask` across `8`-slot byte boundaries.
  3. At the low-level `PackedVectorStore` UTF-8 container codec layer, a present empty payload (`bit = 1, len = 0`) is strictly distinct from absent/deleted (`bit = 0, len = 0`), and trailing padding bits in `presence_mask` MUST be `0`.
  4. **FathomDB Engine typed-tag contract (shared identically across `apply_41_pre_stamp`, Slice 50 `index_projector`, and `filter.rs`):** FathomDB stores `encode_vector_property_attr`-tagged UTF-8 strings in `_fathomdb_vector_chunk_attrs` so `String` and `Bool` domains never collide: `PropertyValue::String(s)` encodes as `"\u{1}" + s` (thus present empty `PropertyValue::String("")` stores `"\u{1}"` with `bit = 1, len = 1`, byte `0x01`, and even `String("\u{2}b:0")` starts with `0x01`), `PropertyValue::Bool(false)` encodes as `"\u{2}b:0"`, `PropertyValue::Bool(true)` encodes as `"\u{2}b:1"`, and absent/`Int`/`Float`/`None`/`edge_fact` omits the slot (`bit = 0, len = 0`). Because these encoded domains are strictly disjoint, default-view `Bool` `Ne(b)` lowers exactly to `Eq(!b)` (`"\u{2}b:0"` / `"\u{2}b:1"`) and `String` `Ne(s)` lowers to prefix-guarded `NeWithPrefix` (`bit = 1 && starts_with(0x01) && bytes != "\u{1}" + s`) directly in Path A without schema or data migration, while `Int`/`Float` predicates and `String` ranges remain on indexed `canonical_property_values`.
  5. Duplicate `attr_key`, empty `attr_key`, or `value.len() > u32::MAX` fails closed before mutating SQLite; dead slots are cleared and keys with zero surviving present slots are pruned on update/delete/compaction.

### 2.5 `_fathomdb_vector_row_loc` & `_fathomdb_vector_f32`

- `_fathomdb_vector_row_loc`: `rowid INTEGER PRIMARY KEY, chunk_id INTEGER NOT NULL, slot INTEGER NOT NULL, created_at INTEGER NOT NULL, status TEXT NOT NULL DEFAULT ''`
- `_fathomdb_vector_f32`: `rowid INTEGER PRIMARY KEY, embedding BLOB NOT NULL` (`dim * 4` little-endian uncentered `f32` bytes; no `sq8` column).
- **Exact join key (`0.8.37` N:1 forward compatibility):** `_fathomdb_vector_row_loc.rowid` and `_fathomdb_vector_f32.rowid` join `1:1` against **`_fathomdb_vector_rows.rowid`** (and `_fathomdb_vector_spans.vector_rowid`); `_fathomdb_vector_rows` has columns `(rowid, kind, write_cursor)` — never `r.vector_rowid` — and neither `_fathomdb_vector_row_loc` nor `_fathomdb_vector_f32` carries a `UNIQUE(write_cursor)` constraint.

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
- **Pre-KNN Eligibility:** Evaluates `active_mask`, 2-bit `lifecycle`, `status`, temporal bounds (strictly enforced for `kind == "edge_fact"` even when `include_out_of_window == true`), `created_after`, and `_fathomdb_vector_chunk_attrs` equality (`Eq`) and prefix-guarded inequality (`String`/`Bool` `Ne`, grouping multi-predicate keys and rejecting contradictions before scanning) before Hamming insertion into the `top_k_bit` heap (deterministic `(dist, rowid)` tie-breaking).
- **Relational Preselection + Two-Stage SIMD Pruning (`score_preselected_rowids_filtered`):** Non-pushable vector predicates (ranges, numeric `Eq`/`Ne`, or relaxed `ReadView` inline evaluation) preselect candidate `write_cursor`s via same-key-grouped `canonical_property_values` / `canonical_attributes` `INNER JOIN` chains ordered by selectivity ahead of `CROSS JOIN canonical_nodes cn` (with `view.existence_sql` and core metadata pushed), then resolve `_fathomdb_vector_row_loc` in fixed-width cached batches (`256`/`64`/`16`/`4`/`1`), validate every preselected slot fail-closed via a single cached chunk load, and share the exact `finalize_bit_candidates` 1-bit Hamming (+ optional chunk-grouped SQ8 under `Bin1Sq8F32`) + sorted-`rowid` exact-`f32` L2 pipeline with `search_filtered_with_explain` (evicting zero survivors when `surviving <= top_k_bit.max(final_limit)` under `Bin1F32`).
- **Bounded Integrity (`verify_integrity_chunked`):** Starts from `i64::MIN` when `after_chunk_id` is `None` (`<= 10_000` work units/call) and verifies all 5 tables, exact BLOB lengths, tight zone maps, zeroed dead slots, zero trailing mask bits, `row_loc`/`f32`/`chunk_sq8` bijections, orphan attr absence, and bit-exact `bin_blob`/`sq8_blob` parity.
- **Migration (`37..=40 -> 41`, `H2`):** `sqlite-vec` is feature-gated behind `legacy-vec0-migrate` on `fathomdb-cli` (and migration tests) only; atomic `BEGIN IMMEDIATE` migration packs `vector_default` into Path A tables, verifies integrity, and runs `DELETE FROM vector_default` before `DROP TABLE vector_default`.

### 4.1 Inspector Path A Cutover (`INS-04`, `INS-08.4`, `INS-09.3`, `V01-N04`, Slice 50)

- `fathomdb-inspector` drops `sqlite-vec` linkage/auto-extension and admits `SCHEMA_VERSION = 41` using `fathomdb_schema::TABLE_MANIFEST` (`40` tables, retiring `vector_default` and validating the `5` Path A `OptInVector` tables plus `_fathomdb_embedder_profiles.(chunk_rows, quant_mode, model_blob)` in `src/inspector/src/admission.rs`).
- Vector representation inspection and bounded similarity-neighborhood views read profile/centering/quant-mode metadata from `_fathomdb_embedder_profiles` and resolve exact row associations across `_fathomdb_vector_rows.rowid` ↔ `_fathomdb_vector_row_loc.rowid` ↔ `_fathomdb_vector_chunks` / `_fathomdb_vector_f32` without opening any virtual table.

### 4.2 `fathomdb.logical-export/v2` Vector Round-Trip (`SM-REQ-11`, `SM-AC-12`, `SM-AC-13`, Slice 50)

- **`fathomdb export --include-vectors`:** Streams uncentered `f32` payloads (`vectors.f32.bin`) and `_fathomdb_vector_spans` by joining `_fathomdb_vector_rows.rowid` → `_fathomdb_vector_row_loc.rowid` → `_fathomdb_vector_f32.embedding` (never exporting derived `bin_blob`, `sq8_blob`, or `mean_vec`), preserving full archive compatibility between `0.8.34`/`0.8.35` (`vec0`) and `0.8.36` (Path A).
- **`fathomdb import --reuse-vectors`:** Validates `EmbedderIdentity` and 45-probe `_fathomdb_embed_probe` equivalence, pins `mean_vec` iff `identity_requires_mean_centering && vector_count >= 256`, and packs imported uncentered `f32` vectors directly into Path A tables via `PackedVectorStore::upsert_batch_with_source_type_on_conn` (deriving `bin_blob`, optional sibling `sq8_blob`, and `encode_vector_property_attr`-tagged `_fathomdb_vector_chunk_attrs`) without re-embedding.

### 4.3 `--rebuild-vectors` & `CorruptionLocator::TableRow` Recovery/Integrity (`REQ-028b/c`, `AC-027c/d`, `AC-050c`, `AC-080`, `D2-REQ-03`, Slice 50)

- Per `H4` and `ADR-0.6.0-no-shims-policy`, Slice 50 replaces `--rebuild-vec0` / `Engine::rebuild_vec0` / `RebuildKind::Vec0` with `--rebuild-vectors` / `Engine::rebuild_vectors` / `RebuildKind::Vectors` and removes `CorruptionLocator::Vec0ShadowRow` in favor of `CorruptionLocator::TableRow { table, rowid }` (recorded under `CHANGELOG.md` `### Removed`).
- `--rebuild-vectors` clears all `5` Path A `_fathomdb_vector_*` tables alongside `_fathomdb_vector_rows` and `_fathomdb_vector_spans` under `PRAGMA secure_delete = ON`, resets projection watermarks, and re-projects deterministically from `canonical_nodes`/`canonical_edges`.
- `doctor data-plane-integrity` (`10_000`-unit resumable `--resume` and `--unbounded` modes) drives `PackedVectorStore::verify_integrity_chunked` and reports any corrupt chunk/row/attr/SQ8/f32 artifact using `CorruptionLocator::TableRow { table, rowid }`.

### 4.4 `0.8.37` Grouped Path A & Provider-Free Precomputed Queries (Slices 40B & 50)

- **Group-aware Path A scanning (`packed_vector/grouped.rs`, Slice 40B, `ADR #107`):** Grouped vector search streams active-only `canonical_property_values` group keys into bounded group collectors before top-k truncation across both `Bin1F32` and `Bin1Sq8F32` (full and preselected paths), reporting truthful `domain_complete` and `stop_reason` while keeping internal eligible/Hamming scan counts withheld (`null`).
- **Provider-free precomputed query input (`query_vector.rs`, Slice 50, `ADR #67` amendment):** Reuses the `S8-P1` `&[f32]` seam when an existing supported default-profile store (`profile = "default"`, `fathomdb-bge-small-en-v1.5`, pinned revision, `384`-d `uncentered_normalized_f32`) is opened with `EmbedderChoice::None`. Path A retains canonicalized uncentered `f32` (`-0.0 -> +0.0`) for SQ8/`f32` L2 scoring and subtracts stored `mean_vec` only for 1-bit Hamming quantization when pinned (`>= 256` rows), failing closed with `Storage` if `_fathomdb_embedder_profiles` is corrupt or `mean_vec IS NULL` at `>= 256` rows.
