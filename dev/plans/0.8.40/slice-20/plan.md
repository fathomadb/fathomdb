---
title: FathomDB 0.8.40 — Slice 20 Plan (SUPERSEDED-VECTOR-HYGIENE-1H2)
status: APPROVED
target_release: 0.8.40
slice: 20
ceremony_profile: Full
date: 2026-12-31
base_commit: f4aab3601
---

# Slice 20 Plan — `SUPERSEDED-VECTOR-HYGIENE-1H2`

> **Authority:** Master plan [`dev/plans/0.8.40/plan.md`](../plan.md), Gate 1 owner rulings [`dev/plans/0.8.40/prework/gate-1-rulings.md`](../prework/gate-1-rulings.md) (`seq-460`), accepted [`ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md`](../../../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md) (`#116`), and [`spike-s1-superseded-vectors.md`](../research/spike-s1-superseded-vectors.md).
> **Ceremony Profile:** `Full` (Path A vector storage invariants, `PRAGMA secure_delete = ON` slot retirement & compaction, `projection_worker` / `projection_commit` race guard, `projection_rebuild`, `logical-export/v2`, and `doctor` parity).
> **Worktree & Serialization:** Isolated linked worktree `/mnt/data/worktrees/fathomdb-0.8.40-s20` (branch `slice/0.8.40-s20` cut off `dev/0.8.40` after Slice `10` landed at `f4aab3601`). Strictly serialized ahead of Slice `30` (shared engine modules: `projection_rebuild.rs`, `projection_generation.rs`, `data_plane_integrity*.rs`, `check-low-core-concurrency.sh`).

---

## 1. Objectives & Non-Goals

Implement all five pillars of **`ADR #116`** on Schema `42`:

1. **P0 `packed_vector/grouped.rs` bugfixes:** Eliminate `100%` silent recall loss under `>= 100k` superseded churn (`L124`, `L238`) and the exact-`100,000` off-by-one (`L112`, `L200`).
2. **P1 `active_head_count` zone map + partial index (`WHERE active_head_count > 0`):** Maintain exact `active_head_count` across all 5 `packed_vector` mutation paths, verify in `validate_active_mask_popcount`, `validate_raw_chunk`, `verify_single_chunk_on_conn`, and `verify_integrity_chunked`, and switch default active-head scans to `WHERE active_head_count > 0` (seeking `_fathomdb_vector_chunks_active_head_idx` pre- and post-`ANALYZE`).
3. **P3 Default-on unchanged-body vector reuse:** Reuse committed embeddings synchronously on metadata-only node updates (`0` `.embed()` calls, `max_l2 == 0.0`, `1:1 rowid == write_cursor`) guarded by all 5 mandatory edge guards, exact `VisibilityCoalescingGuard` deltas, and `Bin1Sq8F32` SQ8 recomputation.
4. **P2 Explicit opt-in `VectorRetentionMode::ActiveOnly`:** Persist in `_fathomdb_embedder_profiles.vector_retention` (default `'all_revisions'`, in `declaration_digest`), validate mismatch before `claim_cuda_pool` on both writable & `open_readonly` opens, retire superseded vector slots inline under `PRAGMA secure_delete = ON`, maintain a single unified terminalization contract across `vector_storage`, `projection_worker`, and `projection_commit` (`Success` + `Failure`) so `advance_projection_cursor` never stalls, lift the `64`-chunk cap in `day2_ops.rs` (`Engine::compact` & offline `compact_database_at_path`) with livelock-free `max_pages` bounding + `CompactReport.vector_chunks_compacted`, short-circuit `include_superseded = true` to `SoftFallback { branch: Vector }` in `O(1)`, align streaming `projection_rebuild` (nodes + edges), `logical-export/v2`, and `doctor` (`owner_retention_at`, `empty_physical_fast_path`, 4-way completion SQL), and audit every `_fathomdb_embedder_profiles` insert site.
5. **Per-chunk batched `backfill_node_vector_attrs`:** Eliminate per-rowid SQL round-trips in `vector_storage.rs:398-458` while preserving rowid keyset ordering and pruning all-`None` attr rows.

### Scope Boundaries & Holds

- **Engine-core slice:** Full cross-surface exposure (`fathomdb` facade re-export of `VectorRetentionMode`, `fathomdb-sdk` / `fathomdb-py` / `fathomdb-napi` / `fathomdb-cli` / `fathomdb-inspector` DTOs, `governed-surface-pin.json`, `dev/interfaces/` settings->behavior tables, and public `docs/`) lands in Slices `50` and `70`. Keep `fathomdb/tests/governed_surface.rs`, `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, and `cargo doc --no-deps` green in Slice `20` (note: `fathomdb` & `fathomdb-sdk` re-export `EngineConfig` and `CompactReport`, so verify `rustdoc` & parity checks cleanly after adding `EngineConfig.vector_retention` and `CompactReport.vector_chunks_compacted`).
- **Zero schema changes** (Schema remains `42`; `STEP_42_SQL` and `STEP_42_METADATA` are locked in Slice `10`).
- **Zero new crates** (`Cargo.lock` untouched), **`$0.00` paid API spend**, **CUDA `12.6` unchanged**, **zero DB mocking**, **zero physical-erasure architecture changes**.
- **Deferred out of Slice `20`:** `grouped.rs:244` per-row PK lookup floor (~`1.25 s` at `100k` active, and per-ineligible-row `eligibility.lookup` cost); FTS5 superseded-row pruning; `validate_registered_provenance_integrity` watermarking (Slice `30`).

---

## 2. Detailed Engineering Design

### 2.1 P0 `packed_vector/grouped.rs` Fixes

- **Location:** `src/rust/crates/fathomdb-engine/src/packed_vector/grouped.rs` (both preselection branch `L108-161` and chunk-scan branch `L162-261`).
- **Fix 1 (active-only observation budget):** Move `observed += 1` **after** checking `(mask[slot >> 3] >> (slot & 7)) & 1 == 0 || lifecycle[slot] != 0` AND **after** `eligibility.lookup(rowid)?` returns `Some(identity)` in BOTH branches (`L124` and `L238`), so dead/superseded/ineligible slots never consume the `LIMIT = 100_000` observation budget.
- **Fix 2 (exact-`LIMIT` off-by-one):** Replace `while observed < LIMIT` loop-head termination with checking `if observed == LIMIT { complete = false; break; }` **only after confirming another active, eligible slot exists**, BEFORE incrementing `observed += 1`. When the store has exact `100,000` eligible vectors and `0` more eligible rows, `rows.next()` returns `None` and `complete` is `true` (`stop_reason = "domain_end"`).
- **Zone-map switch (`L166`):** Because grouped vector search strictly requires `lifecycle[slot] == 0` (active non-superseded heads only), change `WHERE live_count > 0` at `grouped.rs:166` to `WHERE active_head_count > 0` (seeking `_fathomdb_vector_chunks_active_head_idx`).
- **Existing test updates (`P2-1`):** Update `collapse/tests.rs:2090-2195` (which explicitly encoded the old `// tombstoned slots still charge vector budget!` bug and inserted raw chunks omitting `active_head_count`) to test the fixed contract (tombstoned/superseded slots do NOT exhaust budget; `LIMIT + 1` active eligible heads DO trigger `observation_budget` and stop before corrupt chunk `401`).

### 2.2 P1 `active_head_count` Zone Map & Partial Index (`P1-5`)

- **Standalone test DDL (`packed_vector/mod.rs:27, 1026-1089`):** Keep `fathomdb_schema::PATH_A_VECTOR_TABLES_SQL` immutable (used by `STEP_41_SQL`). In `packed_vector/mod.rs`, add Schema-42 DDL (`ALTER TABLE _fathomdb_vector_chunks ADD COLUMN active_head_count INTEGER NOT NULL DEFAULT 0 CHECK(active_head_count >= 0); CREATE INDEX IF NOT EXISTS _fathomdb_vector_chunks_active_head_idx ON _fathomdb_vector_chunks(scope, kind, source_type) WHERE active_head_count > 0;`) to the standalone test bootstrap (`init_test_schema` + `PATH_A_TABLES_DDL` consumer path) AND include `vector_retention TEXT NOT NULL DEFAULT 'all_revisions' CHECK(vector_retention IN ('all_revisions', 'active_only'))` in `init_test_schema`'s `_fathomdb_embedder_profiles` DDL.
- **Complete chunk struct, loader & validator sync (`packed_vector/mod.rs`):**
  - Carry `active_head_count: usize` in `ChunkRow` AND `RawChunkTuple` (`:902-917`).
  - Load `active_head_count` in `load_chunk_row_with_meta` (`:1164-1211`, called by `grouped.rs:127` & `mod.rs:3143`), `load_chunk_row` (`:1213-1247`), `verify_single_chunk_on_conn` (`:3345`), AND `verify_integrity_chunked` (`:3586-3913`, called by `verify_integrity` `:3317` & `operator.rs:663`).
  - Validate `active_head_count >= 0 && active_head_count <= live_count` in `validate_raw_chunk` (`:1249-1316`).
  - Extend `validate_active_mask_popcount`, `verify_single_chunk_on_conn`, AND `verify_integrity_chunked` (`:3723-3850`) to compute exact `expected_active_heads` (`(active_mask[slot >> 3] >> (slot & 7)) & 1 == 1 && lifecycle_blob[slot] == 0` for `slot in 0..row_count`) alongside `expected_live` and fail closed with `PackedVecError::CorruptChunk` on any mismatch!
- **Maintain `active_head_count` across ALL 5 mutation paths (`packed_vector/mod.rs`):**
  1. **`upsert` & `upsert_batch_with_source_type_on_conn` (`:1570-1828`):** When appending to an open chunk, increment `active_head_count` for each appended item with `lifecycle == 0`; when creating new chunks from slices (`items[idx..].chunks(meta.chunk_rows)`), compute `chunk.iter().filter(|it| it.lifecycle == 0).count()` (never hardcoded `1`).
  2. **`update_eligibility_for_rowid_on_conn` (`:1965`):** Read `old_lc = c.lc_blob[slot]`; if active bit is set, update `active_head_count` (`checked_sub(1)` fail-closed `CorruptChunk` when `old_lc == 0 && new_lc != 0`; `+1` when `old_lc != 0 && new_lc == 0`) and persist in the chunk `UPDATE`.
  3. **`delete_rowid_on_conn` (`:2340`):** If the deleted slot had active bit set AND `c.lc_blob[slot] == 0`, decrement `active_head_count` via `checked_sub(1)` (fail-closed `CorruptChunk` on underflow) before persisting (or dropping chunk at `live_count == 0`).
  4. **`delete_rowids_batch_by_conn` (`:2144`):** For each deleted live slot in the chunk with `c.lc_blob[slot] == 0`, decrement `active_head_count` via `checked_sub(1)` (fail-closed `CorruptChunk` on underflow) before persisting (or dropping chunk at `live_count == 0`).
  5. **`compact_dead_chunks_on_conn` (`:2474`):** When repacking live slots into dense destination chunks, compute exact `active_head_count` (`count` of repacked slots with `lc == 0`) and write it on every repacked chunk.
- **Query switch (`WHERE active_head_count > 0`):**
  - `packed_vector/mod.rs:2814` & `filter.rs:1468`: use `WHERE active_head_count > 0` iff `!include_superseded && !include_inactive` (active heads `lc == 0` only); keep `WHERE live_count > 0` whenever historical or inactive rows are eligible. Update `tests/test_hooks_core/pr_g10_filtered_knn.rs:46` accordingly and audit raw chunk mutators in `op_hooks_suite/{slice80_history,slice55_data_plane_integrity,slice85_scope}.rs`.
  - `packed_vector/grouped.rs:166`: always `WHERE active_head_count > 0`.
  - `tc5_benchmark.rs:337`: switch to `active_head_count > 0` iff benchmark query is active-head-only (otherwise keep `live_count > 0`).
- **Pre- and post-`ANALYZE` EQP assertion:** Verify default active-head chunk scan plans `SEARCH _fathomdb_vector_chunks USING INDEX _fathomdb_vector_chunks_active_head_idx` both pre- and post-`ANALYZE`.
- **Uncontended `500k` mixed-chunk matched pair (`spike-s1` Footnote †):** Run a clean uncontended matched pair (`B0` vs `P1 (idx)` vs `P2`, scratch DBs routed to `/mnt/data/...` and cleaned up afterwards) and record measurements in `slice-20/review.md`.

### 2.3 P3 Default-On Unchanged-Body Vector Reuse (`P1-2`, `P2-2`)

- **Location:** `src/rust/crates/fathomdb-engine/src/write_commit.rs` (`storage_write_shape` `L1407+`, covering `Write`, `WriteBatch`, `ProvenancedNode`, and chained `v1 -> v2 -> v3` updates inside a single batch via `node_active_by_logical_id` `L1524-1531`).
- **All 5 mandatory edge guards (fail-safe fallback to normal async embedding whenever any guard fails):**
  1. **`mean_vec IS NULL` & profile guard:** Load default embedder profile `(name, revision, dimension, mean_vec)`; if profile is absent, skip reuse; if `crate::mean::identity_requires_mean_centering(&identity) && mean_vec.is_none()`, **skip reuse** so `< 256`-row `MeanAccumulator` pinning receives exact fresh embeddings.
  2. **`old.kind == new.kind` + 4-table + single-span commit check:** Require identical canonical `body` bytes, identical `kind`, identical `RowKind` (`Leaf`), AND verify `prior_cursor` has:
     - exact `COUNT(*) == 1` in `_fathomdb_vector_rows` for `write_cursor = prior_cursor` with `rowid == prior_cursor` and `kind == new_kind`,
     - exact single-window span in `_fathomdb_vector_spans` (`vector_rowid == prior_cursor && write_cursor == prior_cursor && window_number == 0 && byte_start == 0 && body_length == new_body.len()` per `vector_spans.rs:6-43`),
     - `_fathomdb_vector_row_loc` joined to `_fathomdb_vector_chunks` with `source_type == expected_source_type` (via `vector_storage::resolve_source_type_on(tx, kind)`), and
     - `_fathomdb_vector_f32.embedding` of exact byte length `dim * 4` with all finite `f32` values.
  3. **Read-before-`P2`-delete ordering:** Read `old_embedding_f32: Vec<f32>` and validate span **BEFORE** calling `vector_storage::refresh_vector_eligibility_for_cursor(tx, prior_cursor)` (which under `ActiveOnly` deletes the superseded row from all 4 tables!).
  4. **Synchronous 4-table + terminal write & `VisibilityCoalescingGuard` deltas (`P1-2`):**
     - Pass decoded `Vec<f32>` into `PackedVectorStore::upsert_batch_with_source_type_on_conn` (ensuring `Bin1Sq8F32` SQ8 bytes in `sq8_blob` with `quant_factors_blob = NULL` are recomputed cleanly, never raw-copied!), insert `_fathomdb_vector_rows(rowid = cursor, write_cursor = cursor, kind = new_kind)` and `_fathomdb_vector_spans(vector_rowid = cursor, write_cursor = cursor, window_number = 0, byte_start = 0, body_length = new_body.len())`, and synchronously write `_fathomdb_projection_terminal(write_cursor = cursor, state = 'up_to_date', owner_kind = 'canonical')`.
     - Coordinate with `pending_terminals` (`write_commit.rs:1364, 1871`) and `project_canonical_node_row` so `batch.len() > 1` neither double-writes the terminal nor dirties `_fathomdb_projection_state` as pending for a reused cursor.
     - **Visibility deltas (`P1-2`):** Because `commit_batch_transaction` arms `VisibilityCoalescingGuard` (`write_commit.rs:1040-1067`, suppressing `_fathomdb_vector_rows` & `_fathomdb_projection_terminal` triggers), whenever `P3` performs a synchronous vector/terminal write (or `P2` retires `_fathomdb_vector_rows` / writes terminal), set `delta_global_struct = true` and call `delta.record_add(scope, format!("vector_ready:{kind}"), cursor)` + `delta.record_add(scope, "vector_ready_all", cursor)`!
  5. **Exact eligibility, validity bounds, `created_at`/`status` & fresh attrs (`P2-2`):**
     - Compute `lifecycle = if matches!(state, InitialState::Active) { 0 } else { 1 }`.
     - Compute `(valid_from_bound, valid_until_bound) = vector_storage::vector_validity_bounds(*valid_from, *valid_until)` (`Some(end) -> end - 1`, `Some(i64::MIN) -> (i64::MAX, i64::MIN)`).
     - Set `status = ""` and `created_at = now_unix` (matching `projection_commit.rs:466-468, 520-521`).
     - Extract fresh `vector_attrs` via `extract_vector_attrs_for_node_with_registry` from the NEW row's `properties`, keeping `_fathomdb_vector_chunk_attrs`, `lifecycle_blob`, and `active_head_count` exact.

### 2.4 P2 Explicit Opt-In `VectorRetentionMode::ActiveOnly` (`P1-1`, `P1-3`, `P1-4`, `P1-6`, `P2-3`, `P2-4`, `P2-5`)

- **Shared helper (`Improvement #1`):** Centralize `vector_retention_mode_on_conn(conn) -> Result<VectorRetentionMode, ...>` and a shared `is_active_only_superseded(...)` predicate used consistently across `vector_storage.rs`, `projection_worker.rs`, `projection_commit.rs`, `projection_generation.rs`, `projection_rebuild.rs`, `data_plane_integrity.rs`, and `search/fusion_stage.rs`.
- **Configuration & exhaustive literal sync (`runtime_configuration.rs`, `P1-6`):**
  - Add `pub enum VectorRetentionMode { AllRevisions, ActiveOnly }` (default `AllRevisions`, `as_str()`, `parse()`).
  - Add `pub vector_retention: Option<VectorRetentionMode>` + `with_vector_retention(mut self, mode: VectorRetentionMode) -> Self` to `EngineConfig`, and `pub fn vector_retention(&self) -> VectorRetentionMode` on `fathomdb_engine::Engine`.
  - Update ALL exhaustive `EngineConfig` literals across the workspace, including production bindings `src/rust/crates/fathomdb-py/src/engine.rs:199` and `src/rust/crates/fathomdb-napi/src/admin.rs:209` as well as `fathomdb-py/src/test_support.rs:90` and `fathomdb-napi/src/test_support.rs:21`.
- **Pre-CUDA-claim open & reopen validation (`open.rs`, `P1-4`):**
  - Fresh store (when inserting `'default'` row into `_fathomdb_embedder_profiles` at `open.rs:4823`): persist `config.vector_retention.unwrap_or(VectorRetentionMode::AllRevisions).as_str()`.
  - Existing store: validate `config.vector_retention` against persisted `_fathomdb_embedder_profiles.vector_retention` **BEFORE** `claim_cuda_pool` / `EmbedDispatcher::new`:
    - Writable open: inside `preflight_current_database_admission_and_policy` (`open.rs:1638-1661`), plus defense-in-depth in `check_embedder_profile` (`:4823`).
    - Read-only open (`open_readonly`): inside the initial read snapshot at `open.rs:3110-3151` BEFORE `claim_cuda_pool(&config)` at `:3157`, plus defense-in-depth in `validate_embedder_profile_readonly` (`:4716-4718`). Treat an absent `'default'` row on `open_readonly` as `'all_revisions'` so `Some(ActiveOnly)` fails closed with a typed configuration mismatch error (`EngineOpenError::EngineConfiguration`).
  - Audit all `_fathomdb_embedder_profiles` insert/upsert sites (`open.rs:4823`, `packed_vector/mod.rs:1081`, `logical_export_v2.rs:4341,4369,4429`, `logical_export.rs:1094,1126`) to guarantee zero runtime clobbering of `'active_only'`.
- **Unified terminalization & inline retirement contract (`P1-1`, `P1-2`):**
  - In `vector_storage::refresh_vector_eligibility_for_cursor(conn, cursor)` (`vector_storage.rs:943-962`): when `ActiveOnly && (lc & 2) != 0` (`superseded_at IS NOT NULL`):
    - Delete vector slots via `PackedVectorStore::delete_rowids_batch_by_conn(conn, &ids)` AND `DELETE FROM _fathomdb_vector_rows WHERE write_cursor = ?1` (trigger cascades `_fathomdb_vector_spans`; `PRAGMA secure_delete = ON` is verified enabled on writer/runtime/offline-compact connections).
    - Verify `projection_physical_tuple_is_empty(conn, cursor)` (failing closed if partial vector residue remains), and if `_fathomdb_projection_terminal` has NO row yet for `cursor`, insert `('up_to_date', 'canonical')` (leaving any existing `'up_to_date'` or `'failed'` terminal intact) and return whether vector/terminal rows changed so `write_commit.rs` (and any sibling caller under `VisibilityCoalescingGuard`, including `record_lifecycle.rs:315,335`, `actuation.rs:2148`, and `consolidation.rs:328,347`) records `delta_global_struct = true` + `vector_ready:{kind}` + `vector_ready_all`!
  - In `projection_worker.rs`: **keep `scheduler_scan_sql()` (`:1245-1277`) bind arity (`[after_cursor, effective_at]`) and `pt.write_cursor IS NULL` scan unchanged** (never filter `AND superseded_at IS NULL`, which would stall `advance_projection_cursor`!). In `next_pending_projection_jobs` (`:1448-1458`), when `ActiveOnly && superseded_at IS NOT NULL && terminal.is_none()`, verify `projection_physical_tuple_is_empty` (failing closed with `projection_tuple_corruption()` on partial residue) and write `('up_to_date', 'canonical')` + `visibility_delta`.
  - In `projection_commit.rs`: handle **BOTH** `ProjectionOutcome::Success` (`:419-429`) **and** `ProjectionOutcome::Failure` (`:583-592`): when `ActiveOnly && superseded_at IS NOT NULL && terminal.is_none()` (supersession raced while embedder was running), verify `projection_physical_tuple_is_empty` (failing closed on partial residue), drop the stale embedding/error, and write `('up_to_date', 'canonical')` + `visibility_delta`!
- **Readiness, `status()`, and `doctor` parity (`P1-3`):**
  - `dense_member_kind_at` (`projection_generation.rs:1483`): return `Ok(None)` for `ActiveOnly && superseded_at IS NOT NULL`.
  - `empty_physical_fast_path` (`projection_generation.rs:1745-1838`): exclude `superseded_at IS NOT NULL` from dense member counts under `ActiveOnly`.
  - `unregistered_node_completion_sql` & `unregistered_edge_completion_sql` (`projection_generation.rs:1570-1692`): classify `ActiveOnly && superseded_at IS NOT NULL` rows **4-way** (do NOT drop them with `WHERE superseded_at IS NULL`, which would hide orphan vectors!):
    - `complete` iff `terminal = 'up_to_date' && sidecar_rowid IS NULL && !has_any_physical`
    - `failed` iff `terminal = 'failed' && sidecar_rowid IS NULL && !has_any_physical`
    - `pending` iff `terminal IS NULL && sidecar_rowid IS NULL && !has_any_physical`
    - `corrupt` otherwise (flags any unpruned/orphan superseded vector!).
  - `owner_retention_at` (`data_plane_integrity.rs:1328-1337` nodes, `:1377-1379` edges): return `OwnerRetention::GovernedPruningResidue` (NOT `LegitimateRetained`) for `ActiveOnly && superseded_at IS NOT NULL` so `doctor data-plane-integrity` catches any unpruned superseded vector as `DenseProjectionOutsideMembership`!
  - `node_is_legitimate_non_vector_terminal_only` (`data_plane_integrity.rs:1606-1670`) AND `edge_is_legitimate_bodyless_terminal_only` (`data_plane_integrity.rs:1563-1603`, exact name!): allow `ActiveOnly && superseded_at IS NOT NULL` while still enforcing `terminal == ('up_to_date', 'canonical') && !has_sidecar && !has_vector && span_count == 0`.
- **Historical search `O(1)` graceful fallback (`P2-3`):**
  - In `search/fusion_stage.rs:475-481`: short-circuit in `O(1)` — when `vector_retention == ActiveOnly && view.view.include_superseded`, set `history_incomplete = true` immediately (returning `Some(SoftFallback { branch: Vector })` cleanly even when 0 superseded rows exist yet, avoiding `historical_dense_incomplete`'s `O(N)` per-row scan). Keep `historical_dense_incomplete` for `include_inactive && !include_superseded`. *(Note: `ReadView::valid_as_of` is world-time only with `superseded_at IS NULL` still enforced.)* Also check `collapse/mod.rs:46` so grouped search under `ActiveOnly && include_superseded` degrades cleanly with `SoftFallback { branch: Vector }`.
- **Lifted-cap chunk compaction & `CompactReport` (`day2_ops.rs`, `P2-4`):**
  - Add `pub vector_chunks_compacted: u64` to `CompactReport` (`day2_ops.rs:70`).
  - In BOTH `Engine::compact(max_pages)` (`:568-580`) and offline `compact_database_at_path(max_pages)` (`:1139-1150`):
    - Snapshot the initial sparse chunk count (`initial_sparse_chunks`) and compute `total_chunk_budget = min(max_pages_derived_cap, initial_sparse_chunks)` (so `compact(1)` stays bounded at `1` chunk, `compact(u32::MAX)` or large `max_pages` repacks all `> 64` sparse chunks, and concurrent churn writers cannot livelock the loop!).
    - Loop in batches of `batch_size = remaining.min(CHUNK_COMPACT_BATCH)` (`CHUNK_COMPACT_BATCH = 64`), releasing and re-acquiring `physical_writer(false)` between batches in `Engine::compact`, stopping early if a batch compacts `0` chunks, and summing the exact count into `CompactReport.vector_chunks_compacted`.
- **Streaming `projection_rebuild` (`projection_rebuild.rs`, `P2-5`):**
  - Add streaming keyset helpers (`4,096`-row batches) for BOTH `canonical_nodes` (keeping existing `canonical_node_rows` compatible with `index_projector.rs:213` and `logical_export.rs:839`) AND `canonical_edges` (replacing `Vec<RebuildEdgeRow>` at `:163-181`).
  - Pass an explicit `skip_vector_and_terminate: bool` flag (set when `ActiveOnly && superseded_at IS NOT NULL`) into `project_canonical_node_row` (`index_projector.rs:479-516`) and `project_canonical_edge_row` (`:579-612`) so under `ActiveOnly`: (a) `include_fts == true` still rebuilds FTS for superseded rows while recording terminal `'up_to_date'` with `0` vector re-enqueues; (b) `include_fts == false` (`VectorOnly` / `rebuild_vectors`) skips superseded FTS & vector work and records terminal `'up_to_date'` directly!

### 2.5 Per-Chunk Batched `backfill_node_vector_attrs` (`vector_storage.rs:398-458`, `P2-6`)

- Keep `WHERE vrl.rowid > ?1 ORDER BY vrl.rowid ASC LIMIT ?2` keyset pagination intact (joining `vrl.chunk_id, vrl.slot` in the `SELECT`), and group each `256`-row batch by `chunk_id` in Rust (never mixing `WHERE vrl.rowid > ?1` with `ORDER BY chunk_id, slot`!).
- Add `PackedVectorStore::update_attrs_for_chunk_batch_on_conn(conn, chunk_id, &[(slot, &attrs)])` that loads `_fathomdb_vector_chunks` + `_fathomdb_vector_chunk_attrs` **once per chunk**, validates `active_mask`/`active_head_count` once, applies all slot updates in memory, **prunes/deletes any `(chunk_id, attr_key)` row whose slots become all `None`** (matching `packed_vector/mod.rs:2075-2080` so `verify_single_chunk_on_conn:3450` and `verify_integrity_chunked:3715` pass), preserves the `!always_write && owned.is_empty()` skip (`:445`), and writes back each touched attr blob once!

---

## 3. Blast Radius & File Ownership

| Module / File | Ownership & Risk Mitigation |
| --- | --- |
| `src/rust/crates/fathomdb-engine/src/packed_vector/{mod,grouped,tests}.rs`, `filter.rs`, `tc5_benchmark.rs` | P0 `grouped.rs` fixes, P1 `active_head_count` across all 5 mutation paths + `RawChunkTuple`/`load_chunk_row*`/`validate_raw_chunk`/`validate_active_mask_popcount`/`verify_single_chunk_on_conn`/`verify_integrity_chunked`/`init_test_schema`, `WHERE active_head_count > 0` switch, per-chunk batched attr updater. |
| `src/rust/crates/fathomdb-engine/src/write_commit.rs`, `vector_storage.rs`, `index_projector.rs` | P3 default-on unchanged-body reuse (5 guards + `VisibilityCoalescingGuard` deltas + `Bin1Sq8F32` + `vector_validity_bounds`), P2 inline retirement & terminalization, `skip_vector_and_terminate` rebuild hook, batched `backfill_node_vector_attrs`. |
| `src/rust/crates/fathomdb-engine/src/{runtime_configuration,open,projection_worker,projection_commit,projection_generation,projection_rebuild,day2_ops,data_plane_integrity,data_plane_integrity/streaming,logical_export_v2,search/vector_arm,search/fusion_stage,collapse/mod,collapse/tests}.rs` | P2 `VectorRetentionMode`, pre-CUDA-claim open/readonly validation, `projection_worker` + `projection_commit` (`Success`/`Failure`) race guard, `owner_retention_at` + `empty_physical_fast_path` + 4-way completion SQL, `O(1)` `SoftFallback`, livelock-free lifted-cap `compact()` + `CompactReport.vector_chunks_compacted`, streaming `projection_rebuild`. |
| `src/rust/crates/fathomdb-py/src/{engine.rs:199,test_support.rs:90}`, `src/rust/crates/fathomdb-napi/src/{admin.rs:209,test_support.rs:21}` | Exhaustive `EngineConfig` struct-literal sync (`vector_retention: None`) so workspace builds cleanly; full Py/TS/CLI/MCP/Inspector surface parity stays in Slice `50`. |
| `src/rust/crates/fathomdb-engine/tests/**`, `scripts/check-low-core-concurrency.sh` | Real-DB TDD test suites, updates to `collapse/tests.rs:2090-2195`, `pr_g10_filtered_knn.rs:46`, `op_hooks_suite/{slice80_history,slice55_data_plane_integrity,slice85_scope}.rs`, stateful model extension (`slice56_stateful_models.rs`), and low-core concurrency coverage. |

---

## 4. Falsifiable Acceptance Criteria & Verification Matrix (TDD RED -> GREEN)

1. **P0 `grouped.rs` Recall & Boundary Proof:**
   - Real-DB test with superseded/tombstoned slots ahead of active heads proves `100%` active recall (`0` silent recall loss) and `complete = true` (`domain_end`) at exact `LIMIT` active vectors (`0` extra rows), while `LIMIT + 1` active eligible heads trigger `observation_budget` cleanly (`collapse/tests.rs:2090-2195` updated).
2. **P1 `active_head_count` & Disabled-Optimization Oracle:**
   - Explicit tests covering all 5 mutation paths (including multi-row slice `upsert_batch_with_source_type_on_conn` and `checked_sub(1)` underflow fail-closed) + mutant-kill corruption tests proving `validate_active_mask_popcount`, `verify_single_chunk_on_conn`, AND `verify_integrity_chunked` (`Engine::check_integrity(full=true)`) fail closed on 1-slot drift.
   - Pre- and post-`ANALYZE` EQP test asserting `SEARCH _fathomdb_vector_chunks USING INDEX _fathomdb_vector_chunks_active_head_idx`.
   - Disabled-optimization differential oracle (`WHERE active_head_count > 0` vs full `WHERE live_count > 0` scan across `vector_only`, `hybrid`, `f3_selective`, `collapse_grouped`): `rank_changes == 0`, `max_score_diff == 0.0`.
3. **P3 Default-On Unchanged-Body Reuse Proof:**
   - Call-counting real-DB test asserting **`0` `.embed()` calls** on metadata-only updates (`properties`, `valid_from`, `valid_until` including half-open `Some(end) -> end - 1` and `Some(i64::MIN)`, `reason`, `state`) with `max_l2 == 0.0`, immediate `Ready` status + `VisibilityCoalescingGuard` generation bump parity, updated filterable attrs/validity, `1:1 rowid == write_cursor`, chained `v1 -> v2 -> v3` batch reuse, and `Bin1Sq8F32` SQ8 recomputation parity.
   - Explicit tests for all 5 edge guards: (a) `< 256`-row `mean_vec IS NULL` mean-centering fallback (and absent default profile fallback), (b) `old.kind != new.kind`, 1-byte body mutation, uncommitted prior vector, or non-zero-offset span falls back to `.embed()`, (c) `P3 + P2 ActiveOnly` read-before-delete succeeds with `0` `.embed()` calls AND retires prior slot, (d) `Pending` vs `Active` `lifecycle` + `active_head_count` accuracy, (e) erasing one revision leaves zero dangling vectors or cross-scope leaks.
4. **P2 `VectorRetentionMode::ActiveOnly` Proof:**
   - Open/reopen tests: default `'all_revisions'`, opt-in `'active_only'` persisted & in `declaration_digest`; reopen with `None` honors persisted; writable AND `open_readonly` mismatch fails closed BEFORE `claim_cuda_pool` (including `open_readonly` on absent `'default'` row with `Some(ActiveOnly)`).
   - Churn + lifted-cap compaction + GDPR canary test: `> 64` sparse chunks -> `Engine::compact(1)` respects tiny `max_pages`, `Engine::compact(u32::MAX)` & offline `compact_database_at_path` compact `> 64` chunks (`CompactReport.vector_chunks_compacted > 64`), shrink `page_count` and file bytes, zero raw-byte GDPR canary under `PRAGMA secure_delete = ON`, and pass `doctor data-plane-integrity` (`0` findings).
   - **DPI negative tamper test:** Manually leaving an unpruned superseded vector row on an `ActiveOnly` store is caught by BOTH `doctor data-plane-integrity` (`DenseProjectionOutsideMembership` via `owner_retention_at`) AND `read_projection_generation_status` (via 4-way completion SQL)!
   - **Supersession-before-drain race test:** Supersede pending rows before drain AND while embedder is in flight (testing BOTH `ProjectionOutcome::Success` and `ProjectionOutcome::Failure` paths!) under `ActiveOnly` -> `0` vector rows inserted, `_fathomdb_projection_terminal = 'up_to_date'`, `advance_projection_cursor` does NOT stall, `status` reaches `Ready`, `doctor` `0` findings.
   - **Crash / fault-injection rollback test:** Fault mid-`compact_dead_chunks` / mid-active-only-prune -> `SAVEPOINT` rolls back cleanly, reopen passes `doctor data-plane-integrity` (`0` findings).
   - **`include_superseded = true` `O(1)` fallback test:** Returns lexical hits with `Some(SoftFallback { branch: Vector })` cleanly on `ActiveOnly` store (both standard search and `CollapseOptions` grouped search, even with 0 superseded rows).
   - **`projection_rebuild` + `logical-export/v2` parity:** `rebuild_projections(include_fts: true)` under `ActiveOnly` rebuilds FTS for superseded rows with `0` vector re-enqueues; `rebuild_vectors` (`include_fts: false`) restores terminal `'up_to_date'` and enqueues only active heads; `logical-export/v2` (`--reuse-vectors` and `!reuse_vectors`) round-trips `ActiveOnly` cleanly with `0` `doctor` findings.
   - **Stateful model extension:** Extend `slice56_stateful_models.rs` with metadata-update -> supersede -> active-only prune -> compact -> export/import -> rebuild -> erase -> reopen.
   - **Uncontended `500k` mixed-chunk receipt:** Clean uncontended `500k` mixed-chunk `B0` vs `P1 (idx)` vs `P2` comparison (using `/mnt/data/...` scratch, cleaned up after measurement, recorded in `slice-20/review.md`).
5. **Per-Chunk Batched `backfill_node_vector_attrs`:**
   - Real-DB parity, all-`None` attr-row pruning (passing `verify_single_chunk_on_conn` & `verify_integrity_chunked`), and SQL-statement-count test proving `O(chunks)` instead of `O(rows)` updates.
6. **Per-Slice Closeout Gates (`0.8.39` retro):**
   - `cargo nextest run` on all modified/new Rust tests + full unfiltered `fathomdb-engine --lib` + `cargo doc --no-deps` + `python3 scripts/check-test-target-coverage.py` + `bash scripts/check-low-core-concurrency.sh` (2-core `taskset -c 0,1`) + `python3 scripts/check-sdk-surface-parity.py` + `bash scripts/check-governed-surface-pin.sh` + `bash scripts/setup-python-owned.sh --provision` + `bash scripts/agent-verify.sh --tier=fast`.
   - `2× pro` independent read-only adversarial code review -> `APPROVE`.
   - Land onto `dev/0.8.40` + update `release-state-0.8.40.json` + `STATUS-0.8.40.md` verified by `check-release-state-views.sh` and `check-board-currency.sh --tip HEAD`.
