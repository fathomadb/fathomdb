---
title: ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention
date: 2026-12-30
target_release: 0.8.40
desc: Fixes packed_vector/grouped.rs P0 active-observation & 100k bugs, ships default-on P3 unchanged-body vector reuse with 5 mandatory guards, opt-in P2 VectorRetentionMode::ActiveOnly with real storage reclamation/rebuild/export-v2/doctor parity, P1 active_head_count chunk zone map + partial index, batched backfill_node_vector_attrs, and Gate 1 Ruling #2 settings->behavior doc clarity while preserving Path A Bin1F32, physical erasure invariants, and post-1.0 Path B ANN park.
blast_radius: src/rust/crates/fathomdb-schema/**; src/rust/crates/fathomdb-engine/src/{packed_vector,vector_storage,write_commit,projection_worker,projection_generation,projection_rebuild,day2_ops,logical_export_v2,data_plane_integrity,migration_runner}.rs; src/rust/crates/{fathomdb-sdk,fathomdb-py,fathomdb-napi,fathomdb-cli,fathomdb-mcp}/**; dev/design/rust-vec-path-a-design.md; dev/interfaces/**; docs/**
status: accepted
---

# ADR-0.8.40 — Superseded-vector hygiene, unchanged-body reuse, and opt-in `ActiveOnly` retention

**Status:** accepted (HITL Gate 1 `seq-460`, 2026-12-30; Rulings `G1-040-SCHEMA-42` & `G1-040-VECTOR-RETENTION-DEFAULT`; Slices `10`, `20`, `50`, `65`, `70`). Amends [`ADR-0.8.36-path-a-vector-storage.md`](ADR-0.8.36-path-a-vector-storage.md) (`#105`). Preserves Path A `Bin1F32` default, physical GDPR erasure invariants (zero erasure redesign), and the post-`1.0` park of Path B Partitioned IVF-Flat / ANN ([`dev/notes/parked-decisions-2026-12-17.md`](../notes/parked-decisions-2026-12-17.md) §2).

## Context

High-churn workloads (such as workspace code indexing with `100k` active vectors and `1M–2M` superseded revisions) exposed four concrete defects and scaling cliffs in Schema `41` Path A vector storage (verified empirically in [`dev/plans/0.8.40/research/spike-s1-superseded-vectors.md`](../plans/0.8.40/research/spike-s1-superseded-vectors.md)):

1. **P0 grouped observation bug (`packed_vector/grouped.rs:200,234-241`):** `observed += 1` increments on masked/superseded slots (`mask == 0 || lifecycle != 0`) before filtering, letting superseded vectors exhaust the `100,000` observation budget prematurely; line `200` also has an exact-`100k` off-by-one boundary defect.
2. **No chunk-level active-head zone map:** `_fathomdb_vector_chunks` tracks `live_count`, which includes superseded live rows (`lifecycle_blob & 2 != 0`). Default active-only scans (`WHERE live_count > 0`) must read and decode chunks consisting 100% of superseded slots.
3. **No reclamation of superseded vectors or reuse on metadata-only updates:** Every metadata-only update inserts a new vector row and supersedes the old one without reusing the unchanged body's embedding, and `compact_dead_chunks_on_conn` only compacts deleted slots (`row_count - live_count`), leaving superseded slots pinned forever on disk (`day2_ops.rs` also clamps `chunk_cap = 64` and discards the compacted-chunk count from `CompactReport`).
4. **Per-rowid attribute backfill:** `vector_storage.rs::backfill_node_vector_attrs` updates attributes one rowid at a time rather than batching per chunk.

## Decision

### 1. P0 `packed_vector/grouped.rs` Fixes

1. Move the active-mask and lifecycle eligibility check **before** `observed += 1` at `packed_vector/grouped.rs:238` so masked/superseded slots never consume the `100,000` observation budget.
2. Fix the exact-`100,000` boundary off-by-one at `packed_vector/grouped.rs:200`.

### 2. P1 Chunk-Level `active_head_count` Zone Map (Schema `42`)

1. Add `active_head_count INTEGER NOT NULL DEFAULT 0 CHECK(active_head_count >= 0)` to `_fathomdb_vector_chunks` and partial index `_fathomdb_vector_chunks_active_head_idx ON _fathomdb_vector_chunks(scope, kind, source_type) WHERE active_head_count > 0` in Schema `42` (`S42-SCALE-RETENTION`).
2. Backfill `active_head_count` during `41 -> 42` (`apply_42_pre_stamp`, strictly validating `active_mask` length/padding bits and `lifecycle_blob` length/`(lc & !3) == 0` fail-closed) and verify exact popcount equality in `verify_42_post`, `validate_active_mask_popcount`, and `verify_single_chunk_on_conn`.
3. Maintain `active_head_count` atomically across all **5** `packed_vector` mutation paths (insert, update eligibility/lifecycle, delete slot, compact/repack chunk, and staged-source activation) and switch default active-head scans to `WHERE active_head_count > 0` (Slice `20`), verified against a disabled-optimization full-scan differential oracle.

### 3. P3 Default-On Unchanged-Body Vector Reuse (Metadata-Only Updates)

Enable unchanged-body vector reuse **by default** (`36–40×` faster metadata-only updates, `max_l2 = 0.0`, `0` `.embed()` calls) with all **5** mandatory edge guards:

1. **`mean_vec IS NULL` fallback/accumulator guard:** Preserve the `MeanAccumulator` `< 256`-row threshold invariant; if pinning/mean state requires re-quantization or no reusable source vector exists, fall back cleanly to normal embedding.
2. **`old.kind == new.kind` + 4-table commit check:** Reuse only when canonical `kind` and body bytes are identical and all 4 vector ownership/storage tables commit atomically in the write transaction.
3. **Read-before-`P2`-delete ordering:** Under `ActiveOnly`, read the prior revision's stored vector before `P2` inline slot retirement removes the superseded slot.
4. **Synchronous terminal state:** Write `_fathomdb_projection_terminal = 'up_to_date'` synchronously inside the committing transaction so readers and `drain()` observe immediate readiness without redundant worker dispatch.
5. **Preserved `lifecycle` + `active_head_count`:** Maintain exact `1:1` `_fathomdb_vector_row_loc.rowid == _fathomdb_vector_rows.rowid` ownership, refresh `_fathomdb_vector_chunk_attrs`/eligibility/validity windows, and keep `lifecycle_blob` and `active_head_count` exact.

Pair with per-chunk batched `backfill_node_vector_attrs` in `vector_storage.rs`.

### 4. P2 Explicit Opt-In `VectorRetentionMode::{AllRevisions, ActiveOnly}`

1. Persist `vector_retention TEXT NOT NULL DEFAULT 'all_revisions' CHECK(vector_retention IN ('all_revisions', 'active_only'))` on `_fathomdb_embedder_profiles` in Schema `42`, and include `vector_retention` in `declaration_digest()` for `schema_version >= 42` (synchronized atomically in `apply_42_post_stamp` via `rehash_serving_declaration_for_schema_42`).
2. Default remains **`AllRevisions`** (`'all_revisions'`); **`ActiveOnly`** (`'active_only'`) is explicit opt-in via `EngineConfig`.
3. Under `ActiveOnly`:
   - Retire superseded vector slots inline on supersession, zeroing dead bytes under `PRAGMA secure_delete = ON` (preserving all physical GDPR erasure invariants without reopening erasure architecture).
   - Guard `projection_worker.rs:1248-1258` against supersession-before-drain races so an already-superseded revision is never re-inserted into active vector storage after commit.
   - Lift the hardcoded `chunk_cap = 64` ceiling in `compact_dead_chunks_on_conn` (looping/bounded reclamation) and surface the compacted-chunk count in `CompactReport`.
   - Return `SoftFallback { branch: Vector }` cleanly whenever a caller requests `include_superseded = true` on an `ActiveOnly` store (never silently returning empty dense results).
   - Align streaming `projection_rebuild` (`--rebuild-vectors`), `fathomdb.logical-export/v2` (`ManifestEmbedderIdentityV2.vector_retention` round-trip with strict allowlist validation), and `doctor` parity.
   - Audit every `INSERT OR REPLACE INTO _fathomdb_embedder_profiles` call site in Slice `20` so `'active_only'` is never silently clobbered back to `'all_revisions'`.

### 5. Binding Owner Documentation Clarity Mandate (Gate 1 Ruling #2)

Per `G1-040-VECTOR-RETENTION-DEFAULT` (`seq-460`), `VectorRetentionMode` (`all_revisions` vs. `active_only` + `SoftFallback { branch: Vector }` trade-off) MUST be clearly and prominently documented alongside a consolidated **settings -> behavior reference** covering similar behavioral settings (`VectorRetentionMode`, `CpuBatchPacingConfig`, `include_superseded`, `CollapseOptions`, `ActivateStagedSource` `require_embedded`) in Slice `50` (`dev/interfaces/`) and Slice `70` (public `docs/`), without reopening the postponed `1G` MkDocs overhaul.

## Verification

- `fathomdb-schema/tests/step42_migration.rs` and `fathomdb-cli/tests/migrate_cli.rs` (`golden-0.8.39-schema41.sqlite` `active_head_count` backfill + corrupt-blob fail-closed rollback).
- Real-DB `grouped.rs` P0 tests (superseded slots never consume the `100k` budget; exact `100k` boundary).
- Real-DB `P1` 5-path `active_head_count` tests + disabled-optimization differential oracle (`WHERE active_head_count > 0` vs. full active-set scan).
- Real-DB `P2` `ActiveOnly` tests: multi-revision churn + `compact()`/`incremental_vacuum` disk reclamation, zero raw-byte GDPR canary under `secure_delete = ON`, supersession-before-drain race test, `SoftFallback { branch: Vector }` on `include_superseded = true`, `--rebuild-vectors`, `logical-export/v2` round-trip, and `doctor` parity.
- Real-DB `P3` call-counting reuse tests (`0` `.embed()` calls on metadata-only updates; all 5 edge guards exercised).

## Consequences

- Metadata-only updates become `36–40×` faster by default with zero semantic change (`max_l2 = 0.0`).
- High-churn stores eliminate superseded-chunk scan drag (`active_head_count > 0`) and can opt into bounded disk footprint via `VectorRetentionMode::ActiveOnly` while keeping canonical/Git history and GDPR guarantees intact.
- Path A `Bin1F32` remains the sole default vector storage format; Path B ANN remains parked post-`1.0`.
