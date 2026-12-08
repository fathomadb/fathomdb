---
title: ADR-0.8.36-path-a-vector-storage
date: 2026-12-07
target_release: 0.8.36
desc: Accepted successor to sqlite-vec vec0 replacing virtual-table scan with FathomDB-owned packed SQLite BLOB chunks and Rust SIMD exact scan (Path A), with Path B IVF-Flat deferred post-1.0.
status: accepted
---

# ADR-0.8.36 — Path A Vector Storage & Rust SIMD Exact Scan

**Status:** accepted (ratified via `0.8.36` HITL Gate 1 rulings `H1`–`H5`, `2026-12-07`; amends `ADR-0.6.0-crate-topology` `#11b` by adding publishable leaf crate `fathomdb-vector-simd`; supersedes `ADR-0.6.0-sqlite-vec-acceptance` `#3` and the `vec0` virtual-table placement in `ADR-0.6.0-vector-index-location` `#13` upon `0.8.36` Phase 2 cutover, leaving `dev/design/vector.md` active for `<= 0.8.35`).

## Context

Experiment E1 (`10k`–`2M`, 384-d) showed `sqlite-vec` (`vec0`) virtual-table per-row cursor/metadata overhead accounts for `~90%` of phase-1 query latency (`503.6 ms` p50 @ 2M vs. `50.1 ms` p50 @ 2M for packed-BLOB Rust AVX2 SIMD; `< 100 ms` p50 crossover shifts from `~387k` to `~4.0M` rows).

## Decision (Ratified for `0.8.36` Phase 2)

1. **Path A (Primary, `H3`):** Replace `vec0` (`vector_default`) with `5` normal SQLite tables (`_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_attrs`, `_fathomdb_vector_chunk_sq8`, `_fathomdb_vector_row_loc`, `_fathomdb_vector_f32`; all `TableExportClass::OptInVector`, `row_owned_cursor_column: None`, **`40` `TABLE_MANIFEST` tables total** at `SCHEMA_VERSION = 41`) plus additive `ALTER TABLE _fathomdb_embedder_profiles` (`chunk_rows = 256`, `quant_mode`, `model_blob`), scanned by publishable zero-dependency crate `fathomdb-vector-simd` (`x86_64` AVX2/FMA + `aarch64` NEON + portable fallback) inside the caller's `rusqlite::Transaction` (`&[f32]` seam without requiring a live `EmbedDispatcher`, `H5`).
2. **Optional Accuracy Upgrade (`H1`):** Default `QuantMode::Bin1F32` (`_fathomdb_vector_chunk_sq8` stays empty unless opted in); support opt-in `1-bit -> int8 (SQ8) -> f32` cascade rerank (`QuantMode::Bin1Sq8F32`, packing SQ8 codes into sibling chunk-keyed table `_fathomdb_vector_chunk_sq8` per `TC-1664aac6`) and reserve `model_blob` / `quant_factors_blob` for future **RaBitQ** quantization.
3. **Zero Legacy `vec0` Runtime Dependency (`H2` / `H4`):** Publish `fathomdb-vector-simd`, retire `fathomdb-vector-proto`, and feature-gate `sqlite-vec = "=0.1.9"` behind `legacy-vec0-migrate` enabled **only** on `fathomdb-cli` (and migration tests) for `37..=40 -> 41` CLI `fathomdb migrate` (zero `sqlite-vec` in `fathomdb`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, or `fathomdb-inspector`, with `ADR-0.8.34 #104` carve-out directing `< 41` SDK `migrate=True` opens to `fathomdb migrate`). Replace `--rebuild-vec0` / `Engine::rebuild_vec0` / `RebuildKind::Vec0` with `--rebuild-vectors` / `Engine::rebuild_vectors` / `RebuildKind::Vectors` and `CorruptionLocator::Vec0ShadowRow` with `TableRow` (`CHANGELOG.md` `### Removed`, `AC-050c`).
4. **Path B (Post-1.0 Backlog, as needed):** Partition packed chunks by coarse centroid (`centroid_id`) for **IVF-Flat over SQLite BLOBs (Partitioned Path A)** reusing the same SIMD kernel.
5. **Invariants Preserved:** Single-file WAL ACID, `PRAGMA secure_delete = ON` GDPR zeroing, `VACUUM INTO`, `Engine::open_readonly` (`0.8.37`) & Stage 1 replication readiness, `FrozenReadContextV1` MVCC snapshots, `logical-export/v2` uncentered `f32` portability, clean `embedder = None` thin-replica opening, `_fathomdb_embedder_profiles` mean-centering, `_fathomdb_vector_rows` / `_fathomdb_vector_spans` provenance mapping (keyed by `vector_rowid` with no `UNIQUE(write_cursor)` on `_fathomdb_vector_row_loc`/`_fathomdb_vector_f32`), and `10_000`-unit resumable `doctor data-plane-integrity`.
