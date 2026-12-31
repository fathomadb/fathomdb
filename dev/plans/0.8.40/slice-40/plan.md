---
title: FathomDB 0.8.40 — Slice 40 Plan (PARENT-CHUNK-AND-SCORED-TEXT-1E)
status: APPROVED
target_release: 0.8.40
slice: 40
date: 2026-12-31
---

# Slice 40 Plan — `PARENT-CHUNK-AND-SCORED-TEXT-1E` (`ADR #118`)

- **Release & profile:** FathomDB `0.8.40` · `Full` ceremony profile · **strictly serialized after Slice `30`** (`dev/0.8.40` base `495c8cca7`).
- **Authoritative inputs:** [`dev/adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md`](../../../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md) (`#118`), [`dev/plans/0.8.40/plan.md`](../plan.md), [`dev/plans/0.8.40/prework/gate-1-rulings.md`](../prework/gate-1-rulings.md) (`seq-460`, **Ruling #3 `G1-040-1E-STAGED-CUTOVER`**), [`dev/plans/0.8.40/prework/review-gate-1.md`](../prework/review-gate-1.md) (**Carry-forward Caution #3:** review `fathomdb-napi/src/grouped_output_tests.rs:265-345` alongside `grouped_output.rs:130`), [`dev/plans/0.8.40/research/spike-s3-1e-properties-and-chunk-lifecycle.md`](../research/spike-s3-1e-properties-and-chunk-lifecycle.md), [`dev/plans/0.8.40/research/spike-s4-1e-pattern3-vs-pattern5-crossover.md`](../research/spike-s4-1e-pattern3-vs-pattern5-crossover.md).
- **Execution isolation:** Dedicated linked worktree `/mnt/data/worktrees/fathomdb-0.8.40-s40` on branch `slice/0.8.40-s40` cut from `dev/0.8.40` (`HEAD`). One writer per checkout; zero edits in `/home/coreyt/projects/fathomdb`.
- **Standing holds:** `$0.00` paid API spend; zero new crates (`Cargo.lock` untouched); zero schema bumps (`SCHEMA_VERSION` remains `42`, zero `_fathomdb_actuation_receipts` table rebuild); `+0` top-level governed SDK verbs (`ActivateStagedSource` is a new variant on existing `ActuationOperationV1`, pre-authorized by `G1-040-1E-STAGED-CUTOVER`; full Python/TS/MCP/Inspector exposure lands in Slice `50`); Pattern 5 stand-off byte-span tables stay parked for `1.x`; keep `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, and `dev/platform-capabilities.json` at `0.8.39`.

---

## 1. Requirements & Acceptance Criteria Mapping

| Workstream | Requirement / Gate Anchor | Target Outcome |
| --- | --- | --- |
| **W40-1** | `ADR #118` §1.1, Spike S3 §2.1 | Fix P0 scope-wide dense vector search disabling in `dependency_closure::vector_arm_requires_fallback` (`dependency_closure.rs:1133-1253`): on default active-only reads (`!include_superseded && !include_inactive`), restrict the owner check in both branches to live eligible derived owners (`canonical_nodes` `state = 'active' AND superseded_at IS NULL`, `canonical_edges` `superseded_at IS NULL`). Restores `5/5` semantic recall, `0` false fallback, `0` retired-v1 leakage, while preserving `ADR #45` fail-closed closure semantics and keeping `vector_arm_requires_fallback == false` during multi-batch `Pending` staging. |
| **W40-2** | `ADR #118` §1.2, Spike S3 §2.2 | Eliminate `O(N²)` soft-closure & multi-chunk actuation bottlenecks: (a) cache parent body hash (`load_cached_source_body_hash`) AND hoist invariant canonical-source/version/self-link lookup once per `source_revision_id` outside per-dependent validation in `admit_soft_closure` (`dependency_closure.rs:1997-2065` & `dependency.rs`); (b) batch `apply_soft_effects` (`dependency_closure.rs:1869-1904`) using `4,096`-chunked `json_each` + `EraseTargets::Many` and widen node soft-closure from `state = 'active'` to `state IN ('active', 'pending')` (with matching `soft_proof` & `erase_source` parity for abandoned-staging GC); (c) replace N+1 `soft_proof` (`dependency_closure.rs:1949-1961`) with 9 batched `4,096`-chunked `json_each` queries across `ROW_OWNED_PROJECTIONS`; (d) cache immutable `(source_revision_id -> VerifiedPersistedSource)` per actuation batch across `PutDerivedNode`, `PutDerivedEdge`, and `RegisterSourceDependency` (separate caches for simulation vs. execution, disabled when `!coalesce_visibility`, invalidated on same-batch parent mutation). |
| **W40-3** | `ADR #118` §2, **Gate 1 Ruling #3 (Option B2)**, Spike S3 §2.3 | Ship **`ActuationOperationV1::ActivateStagedSource(ActivateStagedSourceV1)`** (`O(1)`-op atomic cutover, `+0` top-level governed ops, unbounded chunks, zero `_fathomdb_actuation_receipts` rebuild): (a) strict `Pending`-only staging eligibility across `write_commit.rs:783`, `dependency.rs:873,1124`, `dependency_closure.rs:1107-1131` (`projection_owner_is_eligible_at`), and `projection_generation.rs:1980-1989` (`dense_member_kind_at`), keeping `projection_worker` pre-embedding, `doctor data-plane-integrity`, `logical_export`, and `logical_export_v2` in lockstep while keeping `Active` derived nodes, `Deleted` nodes, and all derived edges strictly enforcing `parent.state = 'active'`; (b) `ActivateStagedSourceV1` struct re-exported from `fathomdb-engine`, `fathomdb-sdk`, and `fathomdb`; (c) full `actuation.rs` integration (`drain_for_non_embedding_mutation`, `put_count`/`cursor_available`/`simulate_request` cursor parity, `validate_refusal_shape`, `created_by_request`, parent-only `affected_revision_ids`, `RESERVED_WRITE_CURSOR_KEY`, `erase_source` redaction parity, watermark invalidation); (d) single-tx parent-before-child activation + chunk-batched `PackedVectorStore::update_eligibility_for_rowids_batch_on_conn` (`lifecycle_blob 1 -> 0` & `active_head_count`) + chunk-batched `update_attrs_for_chunk_batch_on_conn` + atomic `v1` soft-closure retirement (`superseded_at = boundary`, `ActiveOnly` vector retirement parity). |
| **W40-4** | `ADR #118` §3.1–3.2 (amended in lockstep per `AGENTS.md` §1), `review-gate-1.md` Caution #3, Spike S3 §1.5 | Tune `src/rust/crates/fathomdb-engine/src/collapse/hydrate.rs` `TextLedger` (`64×`/`128×` -> `10×` properties reservation, drop duplicate `properties` charge in `reserve_evidence()`, deduplicate `source_body` charge by `(scope, source_revision_id)`, tune `ev_metadata` `64× -> 12×`) AND reduce `fathomdb-py/src/grouped_output.rs:130` and `fathomdb-napi/src/grouped_output.rs:130` property-key slot reservation from `2,048 B` -> `512 B` (amending `ADR #118` §3.2 in the same commit per `AGENTS.md` §1 so ADR and code stay 100% consistent, keeping `EVIDENCE_REF_TOKEN_MAX_BYTES = 2,048` intact, and updating the `"Many small metadata nodes"` test at `grouped_output_tests.rs:265-310` in both Py and NAPI while keeping `:312` `evidence_ref` test verified and adding `100`-hit Pattern 3 admission tests). |

---

## 2. Detailed Technical Design & Blast-Radius Audit

### 2.1 W40-1: P0 Fix for `dependency_closure::vector_arm_requires_fallback` (`dependency_closure.rs:1133-1253`)

- **Root cause:** After superseding or soft-deleting a canonical parent, `apply_soft_effects` transitions derived children to `state = 'deleted'` and erases their projections, while `_fathomdb_source_dependencies` rows remain until physical purge. Both SQL branches of `vector_arm_requires_fallback` (`:1188-1219` and `:1221-1244`) check ALL `_fathomdb_source_dependencies` in `scope` without verifying whether the derived `owner` is still active, permanently disabling Path A dense vector search across the entire scope (`vector_hits -> 0`, `SoftFallback { branch: Vector }`).
- **Fix:**
  - When `!include_superseded && !include_inactive` (default active-only reads), append an active-owner predicate on `owner` in **both** the `has_incomplete_closures` branch (`:1196`) and the deduplicated `src` subquery branch (`:1230`):

    ```sql
    AND (
      (owner.artifact_class='node' AND EXISTS(
        SELECT 1 FROM canonical_nodes own
        WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor
          AND own.superseded_at IS NULL AND own.state='active'
      ))
      OR
      (owner.artifact_class='edge' AND EXISTS(
        SELECT 1 FROM canonical_edges own
        WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor
          AND own.superseded_at IS NULL
      ))
    )
    ```

  - When `include_superseded || include_inactive`, keep the unfiltered predicate unchanged so historical/inactive reads remain strictly fail-closed.
  - **Fail-closed safety invariants:**
    - Any still-active derived node whose parent expired (`valid_until`), was tampered/unclosed, or sits behind an incomplete closure barrier STILL triggers `vector_arm_requires_fallback = true`.
    - Staged `Pending` derived chunks under a `Pending` parent satisfy `own.state != 'active'`, so multi-batch staging NEVER triggers scope-wide fallback.
    - Because FTS and Path A vector bitmasks already filter `state != 'active' OR superseded_at IS NOT NULL`, retired `v1` chunks have `0` leakage.
  - Verify pre- & post-`ANALYZE` EQP on `vector_arm_requires_fallback` (confirming `canonical_nodes_write_cursor_idx` / `canonical_edges_write_cursor_idx` seeks, zero full table scans on `canonical_nodes`/`canonical_edges`).

### 2.2 W40-2: Cached Source Hash, Hoisted Validation, Batched `apply_soft_effects` & 9-Query `soft_proof`

- **Files:** `src/rust/crates/fathomdb-engine/src/dependency.rs`, `src/rust/crates/fathomdb-engine/src/dependency_closure.rs`, `src/rust/crates/fathomdb-engine/src/write_commit.rs`, `src/rust/crates/fathomdb-engine/src/actuation.rs`.
- **Design:**
  1. **Hoisted canonical-source validation helper (`dependency.rs`):**
     - Introduce a `VerifiedPersistedSource` struct (loaded ONCE per `(scope, source_revision_id)`) caching ONLY immutable persisted fields: `canonical_source_id`, `canonical_body`, `body_sha256_hex`, `source_version_id`, and validated self-link metadata — **NEVER** caching mutable lifecycle/visibility fields (`state`, `superseded_at`, `valid_from`, `valid_until`, or closure barrier status!).
     - Add `validate_dependency_chain_with_cached_source(connection, scope, source_revision_id, derived_revision_id, mode, cached_source: Option<&VerifiedPersistedSource>)` preserving 100% identical `DependencyValidationMode::Requested` vs. `Persisted` error codes (`DependencyProvenanceMismatch` vs. `EngineError::Storage`), and explicitly loading `canonical_nodes.state` at `dependency.rs:873` when `derived_class == "node"` (needed for `W40-3`'s strict `Pending`-only guard at `:1124`).
     - In `admit_soft_closure` (`dependency_closure.rs:2012-2020`), load `VerifiedPersistedSource` once for `source_revision_id` and reuse it across all `dependents`, eliminating `1.09 GB` of redundant SHA-256 hashing and `1.09 GB` of SQLite blob copies at `1,500` chunks.
  2. **Per-actuation-batch immutable source-body cache (`actuation.rs`, `write_commit.rs`, `dependency.rs`):**
     - Maintain **separate**, freshly initialized `HashMap<(String, String), VerifiedPersistedSource>` caches in `simulate_request` and `actuate_new` (NEVER sharing state across the `fathomdb_actuation_validation` savepoint rollback!), and **disable** the cache completely (`None`) whenever `!coalesce_visibility` (custom SQLite triggers present, preventing any trigger-induced mid-batch body/link mutation from serving stale cache entries!).
     - Invalidate cached entries whenever a same-batch op mutates that `source_revision_id` or its `logical_id` (e.g., supersession, lifecycle transition, `ActivateStagedSource`).
     - Pass `Option<&HashMap<...>>` into `write_commit::apply_batch_in_transaction` (`PutDerivedNode` / `PutDerivedEdge` hash + locator check at `write_commit.rs:762-773`) and `RegisterSourceDependency` (`dependency.rs:1046-1049`).
  3. **Batched `apply_soft_effects` + abandoned-staging GC widening (`dependency_closure.rs:1869-1904`):**
     - Validate ALL `dependent.artifact_class` values (`"node"` or `"edge"`) **before** mutating any rows (preserving `EngineError::Storage` parity with `:1900`).
     - Partition into `node_cursors: Vec<i64>` and `edge_cursors: Vec<i64>`, then execute `4,096`-cursor chunked `json_each` batch updates:
       - Nodes:

         ```sql
         UPDATE canonical_nodes
         SET state='deleted', reason='source_lifecycle'
         WHERE scope=?1
           AND write_cursor IN (SELECT value FROM json_each(?2))
           AND superseded_at IS NULL
           AND state IN ('active', 'pending')
         ```

       - Edges:

         ```sql
         UPDATE canonical_edges
         SET superseded_at=?1
         WHERE scope=?2
           AND write_cursor IN (SELECT value FROM json_each(?3))
           AND superseded_at IS NULL
         ```

     - Call `erase_row_projections(connection, EraseTargets::Many(chunk.to_vec()))` in `4,096`-cursor chunks (1 call for `<= 4,096` chunks instead of `N` calls!), eliminating `4,500` full FTS5 scans and batching `delete_vector_record_rows_batch`.
  4. **Batched 9-query `soft_proof` + `state IN ('active', 'pending')` parity (`dependency_closure.rs:1906-1978`):**
     - Widen `active_nodes` at `:1920` from `AND n.state='active'` to `AND n.state IN ('active', 'pending')` so `soft_proof` proves ZERO surviving active OR pending dependent nodes remain after soft closure.
     - Replace the `N × ROW_OWNED_PROJECTIONS` loop (`:1950-1961`) with `4,096`-cursor chunked `json_each` queries across all 9 `ROW_OWNED_PROJECTIONS` tables (`<= 9` queries for `<= 4,096` chunks, constraining `entity_class IN ('node', 'edge')` on `WITHOUT ROWID` `canonical_property_values` matching `dependency_closure.rs:509-513`).
     - Verify `erase_source` / physical closure handles `Pending` staged parents and `Pending` derived children with zero orphans.

### 2.3 W40-3: Option B2 — `ActuationOperationV1::ActivateStagedSource` (`O(1)`-Op Atomic Cutover)

- **Files:** `src/rust/crates/fathomdb-engine/src/actuation.rs`, `write_commit.rs`, `dependency.rs`, `dependency_closure.rs`, `projection_generation.rs`, `packed_vector/mod.rs`, `vector_storage.rs`, `projection_registry.rs`, `lib.rs` (re-export `ActivateStagedSourceV1`), `src/rust/crates/fathomdb-sdk/src/lib.rs` (re-export `ActivateStagedSourceV1`), `src/rust/crates/fathomdb/src/lib.rs` (re-export `ActivateStagedSourceV1` alongside `LifecycleActuationV1` at `:169, 196`). *(Verified clean: `check-sdk-surface-parity.py` & `check-governed-surface-pin.sh` pass cleanly in Slice 40; no non-test code in `fathomdb-mcp` exhaustively matches `ActuationOperationV1`.)*
- **Design:**
  1. **Unified strict `Pending`-only staging eligibility across write, embedder, DPI, and export (resolving P1-1 & P1-2):**
     - Add `dependency_closure::source_revision_is_strictly_eligible_for_staging(connection, scope, source_revision_id, effective_at)` permitting `n.state IN ('active', 'pending')` while still strictly enforcing `artifact_class = 'node'`, `artifact_role = 'canonical_source'`, `completeness = 'complete'`, `superseded_at IS NULL`, validity window `[valid_from, valid_until)`, and `!active_barrier_for_source`.
     - Wire this staging check in **all 4 lockstep sites** STRICTLY when the derived artifact is a `canonical_nodes` row with `state == 'pending' && superseded_at IS NULL` (keeping `state == 'active'`, `state == 'deleted'`, all derived edges, and `dependency_trace.rs:619` strictly enforcing `parent.state == 'active'`!):
       1. **`write_commit.rs:783`** (`PutDerivedNode` with `InitialState::Pending`),
       2. **`dependency.rs:873, 1124`** (`RegisterSourceDependency` in `Requested` mode when derived row is a `canonical_nodes` row with `state == 'pending' && superseded_at IS NULL`),
       3. **`dependency_closure.rs:1107-1131`** (`projection_owner_is_eligible_at`: load `n.state, n.superseded_at` for node cursors; use `source_revision_is_strictly_eligible_for_staging` ONLY when `artifact_class == "node" && state == "pending" && superseded_at IS NULL`; keep strict `source_revision_is_strictly_eligible` for active/deleted nodes and all edges! This single change keeps `owner_retention_at` at `data_plane_integrity.rs:1507`, `node_body_retention_fast` at `streaming.rs:252`, `node_is_legitimate_non_vector_terminal_only` at `data_plane_integrity.rs:1873`, `logical_export.rs:844`, and `logical_export_v2.rs:4118` 100% consistent — while `CanonicalOwnerCache::get_or_load_node` at `streaming.rs:81-147` continues returning `active_eligible = false` for `Pending` nodes matching active-only attribute projections!),
       4. **`projection_generation.rs:1980-1989`** (`dense_member_kind_at`, defined at `:1912`, called by `projection_worker.rs:1424,1456,1561` and `projection_commit.rs:430,584`): allow `state == "pending"` (with `superseded_at IS NULL` and `projection_owner_is_eligible_at == true`) so background `projection_worker` pre-embeds staged `Pending` derived chunks with `lifecycle = 1` (`vector_storage.rs:943`) and `active_head_count = 0`, writing `_fathomdb_projection_terminal = 'up_to_date'` while keeping them completely invisible to default search! Keep `state == "deleted"` returning `Ok(None)`!
     - Ensure `actuation.rs` `simulate_request` allows staging `PutCanonicalNode(Pending)` + `PutDerivedNode(Pending)` + `RegisterSourceDependency` in the same batch OR across multiple `128`-op batches, while still refusing `PutDerivedNode(Active)` or `PutDerivedEdge` targeting a `Pending` parent.
  2. **Public Engine/SDK Type & `actuation.rs` Contract Integration (resolving P1-3, P1-4, P1-5):**
     - Add `ActivateStagedSourceV1` (`staged_logical_id`, `expected_staged_revision_id`, `supersede_logical_id`, `expected_superseded_revision_id`, `reason`, `require_embedded` default `true`) with validated `new(...)`, `.with_supersede(...)`, `.with_reason(...)`, `.with_require_embedded(...)`, and `ActuationOperationV1::ActivateStagedSource(ActivateStagedSourceV1)` re-exported from `fathomdb-engine`, `fathomdb-sdk`, and `fathomdb`.
     - **`validate_refusal_shape` (`actuation.rs:1121-1123`):** Expand `ActuationRefusalReasonV1::LifecycleRefused` allowed field-path suffixes to include `/requireEmbedded`, `/stagedLogicalId`, `/expectedStagedRevisionId`, `/supersedeLogicalId`, and `/expectedSupersededRevisionId` (preventing `load_receipt` / `redact_actuation_receipts_for_refs` `EngineError::Storage` on refused `ActivateStagedSource` receipts!).
     - **`created_by_request` (`actuation.rs:985-1001`):** Accept `ActuationOperationV1::ActivateStagedSource(op)` when `op.expected_staged_revision_id.as_str() == revision_id` so `load_receipt` admits `parent_v2`'s cursor in `pending_projection_write_cursors` when `require_embedded == false`!
     - **`drain_for_non_embedding_mutation` (`actuation.rs:2326-2332`):** Trigger `self.drain_for_non_embedding_mutation()?` whenever the batch contains `TransitionLifecycle(_)` OR `ActivateStagedSource(_)` so concurrent projection workers never race against cutover, `require_embedded` check, or `v1` retirement!
     - **`put_count` / `cursor_available` / `simulation_cursor_base` (`actuation.rs:2398-2413`) & `simulate_request` (`actuation.rs:1689`):** Count each `ActivateStagedSource` with `supersede_logical_id.is_some()` as consuming `1` boundary cursor (so `base_cursor == i64::MAX` returns typed `WriteCursorExhausted`, never `EngineError::Storage`), and execute `apply_activate_staged_source` with the exact same `next_cursor += 1` inside `simulate_request`'s `fathomdb_actuation_validation` savepoint (touching zero in-memory engine caches during simulation!) so subsequent ops in the same batch see consistent cursors and lifecycle state.
     - **`canonical_request_digest`, `expected_affected_revisions`, `collect_request_refs`, `all_ops_additive_allowlisted`:** Record **ONLY** `[expected_staged_revision_id]` (+ `expected_superseded_revision_id` if `Some`) in `affected_revision_ids` (max 2 entries, `~250 B` receipt, `source_ref_limit(1, 2) = 12` holds all `<= 6` refs cleanly), index both parents in `_fathomdb_actuation_receipt_source_refs` for `erase_source` redaction parity, and keep `ActivateStagedSource` strictly outside `all_ops_additive_allowlisted` (always invalidating `ProvenanceVerifiedWatermark`!).
  3. **Batched Path A eligibility & vector-attr updates (`packed_vector/mod.rs` + `vector_storage.rs`):**
     - Add `PackedVectorStore::update_eligibility_for_rowids_batch_on_conn(conn, entries: &[(i64, u8, i64, i64)]) -> Result<usize, PackedVecError>` (mirroring `delete_rowids_batch_by_conn`): group by `chunk_id`, load each chunk once, validate `validate_active_mask_popcount`, apply all slot updates (`lc_blob[slot]`, `vf_blob`, `vu_blob`, exact `active_head_count` delta with underflow/overflow check), recompute zone maps once, and write ONE `UPDATE _fathomdb_vector_chunks` per chunk (`~6` updates for `1,500` chunks!).
     - Add `vector_storage::refresh_vector_eligibility_batch_on_conn(tx, cursors: &[i64])` and chunk-batched `refresh_vector_attr_values_batch_on_conn` reusing `PackedVectorStore::update_attrs_for_chunk_batch_on_conn` (`packed_vector/mod.rs:2330`).
  4. **Single-transaction `apply_activate_staged_source` (`actuation.rs`):**
     - **Step 1 — Preflight validation (refuses with `LifecycleRefused` at exact field path, rolling back `fathomdb_actuation_domain`):**
       1. Verify `(scope, staged_logical_id)` exists, `superseded_at IS NULL`, `state == Pending`, `artifact_role == "canonical_source"`, `completeness == "complete"`, `revision_id == expected_staged_revision_id`, `!active_barrier_for_source`, and passes `validate_nested_projection_sources_for_body`.
       2. Load `staged_dependents = direct_dependents(&tx, scope, staged_rev)`. When `!staged_dependents.is_empty()`, require `parent_v2` to satisfy the validity window (`valid_from <= now && valid_until > now` at `current_epoch_seconds()`, matching `guard_derived_reactivation` at `dependency_closure.rs:2133`)!
       3. Verify EVERY staged dependent has `artifact_class == "node"`, `superseded_at IS NULL`, and `state == 'pending'`; validate dependency chains once via hoisted `VerifiedPersistedSource` (`W40-2`) and validate `validate_nested_projection_sources_for_body` on every staged child.
       4. **`require_embedded` guard:** When `op.require_embedded == true`, check in 1 batched query whether ANY vector-enrolled row in `[parent_v2_cursor] + staged_child_cursors` lacks `_fathomdb_projection_terminal.state = 'up_to_date'` (explicitly refusing missing terminals AND `state = 'failed'` terminals!) or lacks its `_fathomdb_vector_rows` row. On any unembedded/failed staged row, refuse with `ActuationRefusalReasonV1::LifecycleRefused` at `/operations/{index}/requireEmbedded`!
       5. When `supersede_logical_id` is `Some(sup_lid)`: verify `(scope, sup_lid)` exists, `superseded_at IS NULL`, `state == Active`, `artifact_role == "canonical_source"`, `revision_id == expected_superseded_revision_id`, and `!active_barrier_for_source`.
     - **Step 2 — Atomic mutation order inside `BEGIN IMMEDIATE`:**
       1. **Activate `parent_v2` FIRST** (`state = 'active', reason = NULL`).
       2. **Batch-promote staged children** (`4,096`-chunked `json_each` `UPDATE canonical_nodes SET state = 'active', reason = NULL`).
       3. **Batch-update projections for `parent_v2` + promoted children:**
          - `refresh_vector_eligibility_batch_on_conn` (`lifecycle_blob 1 -> 0` & `active_head_count += 1` per chunk — `0 ms` lag when pre-embedded!),
          - `purge_row_projections_for_cursors_in` (`Attribute`, `PropertyValue`, `PropertyFts` via `EraseTargets::Many`),
          - Project `canonical_attributes`, `canonical_property_values`, `property_search_index` (loading `projection_registry` once!), and chunk-batched `refresh_vector_attr_values_batch_on_conn`,
          - When `require_embedded == false`: check in 1 batched query if any promoted vector-enrolled row lacks `_fathomdb_projection_terminal`; ensure `_fathomdb_vector_kinds` enrollment, set `unstranded = true`, and push ONLY `parent_v2`'s cursor (if `parent_v2` itself is pending projection) into `pending` (respecting `pending.len() <= operations_count` & `MAX_PENDING_CURSORS = 128`).
       4. **Atomically retire `parent_v1` (when `supersede_logical_id` is `Some`):**
          - Advance `boundary = next_cursor.checked_add(1)` (`next_cursor = boundary`), persisting `RESERVED_WRITE_CURSOR_KEY` in `_fathomdb_open_state` as decimal `u64::to_string` (validated strictly by `projection_generation.rs:1133`) using monotonic `MAX(existing, boundary)` semantics (so even the 0-dependent supersede case advances `load_next_cursor` and `authoritative_boundary` cleanly, and `superseded_at > parent_v1.write_cursor` ALWAYS holds!).
          - `UPDATE canonical_nodes SET superseded_at = ?1, reason = COALESCE(?2, reason) WHERE scope = ?3 AND write_cursor = ?4 AND superseded_at IS NULL AND state = 'active'`.
          - Purge `parent_v1`'s `Attribute`/`PropertyValue`/`PropertyFts` rows and update `parent_v1`'s vector slot (`retire_superseded_vector_on_conn` under `ActiveOnly`; `refresh_vector_eligibility_for_cursor` `lifecycle = 2` under `AllRevisions`).
          - Call `dependency_closure::admit_soft_closure(&tx, scope, &sup_rev, ClosureCauseV1::Superseded, boundary, SoftClosureMode::Proving)` (batched `W40-2` soft closure retiring all `v1` children and purging projections, finalized post-commit via `finalize_soft_closure`).
       5. **Visibility & Watermark:** Record all touched `node:{kind}`, `node_all`, `vector_ready:{kind}`, `vector_ready_all`, `scope_dependency`, `edge_any`, `destructive(scope)`, and `global_struct` in `visibility_delta`; invalidate `ProvenanceVerifiedWatermark`.

### 2.4 W40-4: `collapse/hydrate.rs` `TextLedger` Tuning, Py/NAPI `grouped_output.rs` Alignment & `ADR #118` §3.2 Sync (Resolving P1-6)

- **Files:**
  - `src/rust/crates/fathomdb-engine/src/collapse/hydrate.rs` (`:67-81`, `:126-180`)
  - `src/rust/crates/fathomdb-py/src/grouped_output.rs` (`:130`) & `src/rust/crates/fathomdb-py/src/grouped_output_tests.rs` (`:266-310`, `:313`)
  - `src/rust/crates/fathomdb-napi/src/grouped_output.rs` (`:130`) & `src/rust/crates/fathomdb-napi/src/grouped_output_tests.rs` (`:265-309`, `:312`)
  - `dev/adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md` (`#118` §3.2 — updated in the same commit per `AGENTS.md` §1!)
- **Design:**
  1. **`collapse/hydrate.rs::hydrate()` (`:67-81`):** Replace `properties.map_or(0, str::len).checked_mul(64)` with **`properties.map_or(0, str::len).checked_mul(10)`** (inside `ADR #118`'s `8–12×` band; raises `limit = 100` inline `properties` ceiling from `~2.5 KiB` to `>14 KiB` while keeping `TextLedger::CAP_BYTES = 16 MiB` intact).
  2. **`collapse/hydrate.rs::reserve_evidence()` (`:126-180`):**
     - Drop the duplicate `properties * 64` charge (`hydrate()` already charged `properties`).
     - Deduplicate `source_body` (`2 * source.len()`) by `(ar.scope, sl.source_revision_id)` (both columns are already selected at col 3 and col 7; skip deduplication when `source_revision_id` is `NULL`).
     - Tune `ev_metadata` multiplier from `64×` -> `12×`.
  3. **`fathomdb-py/src/grouped_output.rs:130` & `fathomdb-napi/src/grouped_output.rs:130` + `ADR #118` §3.2 lockstep amendment:**
     - Both files currently reserve `2,048 B` per property key (`plan.repeated(properties.len(), 2048)?`), which `spike-s3` flagged as over-reserving relative to actual PyO3/NAPI dict+slot overhead.
     - Reduce both in lockstep from **`2048` -> `512` B/key** (`plan.repeated(properties.len(), 512)?`), keeping `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048` unchanged, and **amend `dev/adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md` §3.2 in the same commit** so the ADR explicitly states `2,048 B -> 512 B`/key (keeping `EVIDENCE_REF_TOKEN_MAX_BYTES = 2,048` verified at `grouped_output_tests.rs:312/313`, and updating the `"Many small metadata nodes"` pre-converter refusal test at `:265-310` in both Py and NAPI so it still genuinely exceeds `16 MiB` and refuses before converter entry, plus adding a `100`-hit Pattern 3 rich-metadata admission test in both crates!).

---

## 3. Mandatory TDD & Verification Plan (RED -> GREEN)

Every workstream starts with failing real-DB tests (zero DB mocking):

1. **W40-1 P0 Regression & Recall Matrix (`tests/slice40_parent_chunk_cutover.rs`):**
   - Reproduce baseline P0 bug -> verify fix restores `5/5` semantic recall, `0` `SoftFallback { branch: Vector }`, `0` retired-v1 leakage across both standard hybrid search AND `CollapseOptions("parent_id")` (deterministic test embedder + offline cached `CandleBgeEmbedder` if available).
   - Verify fail-closed cases still return `vector_arm_requires_fallback = true`: expired `valid_until`, incomplete closure barrier, `include_superseded = true` / `include_inactive = true`.
   - Pre- & post-`ANALYZE` EQP check on `vector_arm_requires_fallback`.
2. **W40-2 Batched Soft-Closure & Cache Equivalence Tests:**
   - Bit-for-bit `ClosureProofV1` & fault-detection parity (corrupt hash, missing self-link, missing version, tampered derived link, unknown `artifact_class`).
   - `SqlTraceGuard` query-count bound on `200`-chunk soft closure (`soft_proof` executes `<= 15` SQL statements).
   - Batch-local `VerifiedPersistedSource` cache invalidation test (mutated parent in same batch AND custom-trigger `!coalesce_visibility` bypass test).
3. **W40-3 `ActivateStagedSource` Comprehensive Real-DB Matrix (`tests/slice40_parent_chunk_cutover.rs`):**
   - **Strict `Pending`-only guard:** `PutDerivedNode(Pending)` + `RegisterSourceDependency` against `Pending` parent succeeds (same-batch AND multi-batch); `PutDerivedNode(Active)` and `PutDerivedEdge` against `Pending` parent MUST refuse (`SourceRevisionIneligible` / `DependencySourceIneligible`).
   - **Invisibility + `doctor` + `logical-export/v2` while staged:** Staged `Pending` parent + `200` `Pending` chunks return `0` default search/read/`CollapseOptions` hits while `v1` stays `100%` live with `soft_fallback == false`; **`doctor data-plane-integrity --all` returns `0` findings after `drain()` while staged** (and before `drain()`, `0` `SearchProjectionOutsideMembership` / `DenseProjectionOutsideMembership` findings — matching unembedded `Active` nodes where `check_body_fts_canonical_to_physical` reports `DenseProjectionIdentityMismatch` prior to `drain()`); `logical-export/v2` round-trip of a mid-staging DB preserves staged FTS + vectors so `ActivateStagedSource` on the restored DB makes `100%` of `v2` chunks searchable!
   - **`require_embedded` guard (refusal, replay, redaction, `failed` terminal, and `false` mode):**
     - Before `drain()` (and when a staged chunk has `terminal = 'failed'`): `ActivateStagedSource { require_embedded: true }` returns refused receipt (`LifecycleRefused` at `/operations/0/requireEmbedded`); **verify idempotent replay of that refused receipt AND `erase_source` redaction of that refused receipt both succeed cleanly (`P1-3`)!**
     - After `drain()`: `ActivateStagedSource { require_embedded: true }` commits atomically with **`0 ms` post-cutover vector lag** (`100%` v2 chunks visible in FTS, Path A SIMD vector search via `WHERE active_head_count > 0`, and `CollapseOptions("parent_id")`; `0` v1 hits).
     - `require_embedded: false` at `200` unembedded chunks: commits cleanly without exceeding `MAX_PENDING_CURSORS = 128`, **idempotent replay & `erase_source` redaction of the committed receipt succeed cleanly (`P1-4`)**, and subsequent `drain()` completes async vector catch-up with `0` `doctor` findings.
   - **Scale & shrink/grow/replace matrix:** `200 -> 100`, `500 -> 250`, `1,500 -> 800`, and **`2,500 -> 1,500`**, plus `0`-dependent supersede (`RESERVED_WRITE_CURSOR_KEY` check) and `parent_v1` written AFTER `parent_v2` (`superseded_at > parent_v1.write_cursor`, `AsOf` visibility): verify parent-only receipt (`affected_revision_ids.len() == 2`, `<= 300 B`), `0` retired-v1 leakage, `0` findings in `doctor data-plane-integrity --all` & `check_integrity(full = true)`, and `ActiveOnly` vs `AllRevisions` parity.
   - **Abandoned-staging GC:** `200` staged `Pending` chunks -> `drain()` -> `engine.transition(staged_logical_id, LifecycleState::Deleted, Some("abandoned_staging_gc"))` -> `0` non-deleted staged chunks, `0` vector rows, `0` FTS rows, `soft_proof` clean, `doctor` `0` findings.
   - **Crash / fault rollback mid-cutover:** `force_actuation_failure_after_operation_for_test` / `force_next_commit_failure_for_test` during cutover -> reopen DB -> `v1` `100%` live, `v2` `Pending`, `0` torn reads, `0` `doctor` findings, clean retry succeeds.
   - **Idempotent replay, `erase_source` redaction, & Slice 30 watermark invalidation:** Exact replay returns stored receipt; `erase_source` on `v1` or `v2` redacts cutover receipt with zero orphans; `ActivateStagedSource` invalidates `ProvenanceVerifiedWatermark` (`provenance_full_scan_count` increments on next `status()`).
   - **Stateful `proptest` extension (`tests/slice56_stateful_models.rs`):** Extend with stage -> drain -> `ActivateStagedSource` / abandoned-staging GC -> search -> `doctor` invariants.
4. **W40-4 `TextLedger` & Binding `grouped_output` Tests:**
   - Engine (`collapse/tests.rs` + `slice40_parent_chunk_cutover.rs`): `limit = 100` collapsed standard AND `search_with_evidence` with `1,532 B`, `2,556 B`, `4,092 B` inline `properties` + `100 KiB` shared parent body all SUCCEED, while a genuinely `> 16 MiB` payload STILL fails closed with `InvalidArgument`.
   - `fathomdb-py` & `fathomdb-napi` (`grouped_output_tests.rs`): verify `100`-hit Pattern 3 rich-metadata admission, genuine `> 16 MiB` pre-converter refusal (`:265-310`), and `evidence_ref` 2,048 B upper-bound test (`:312/313`).
5. **Full verification gates before `2× pro` code review & landing:**
   - Unfiltered `cargo nextest run --locked -p fathomdb-engine --lib` (default AND full Linux feature union)
   - `cargo test --locked --workspace --no-run`
   - `cargo nextest run --locked -p fathomdb-engine --features operator,test-hooks` + `fathomdb-py --lib` + `fathomdb-napi --lib` + `fathomdb-sdk` + `fathomdb-mcp`
   - `python3 scripts/check-test-target-coverage.py`
   - `bash scripts/check-low-core-concurrency.sh`
   - `python3 scripts/check-sdk-surface-parity.py` & `bash scripts/check-governed-surface-pin.sh`
   - `python3 scripts/tests/slice65_managed_connection_owners.py src/rust/crates/fathomdb-engine/src` & `.venv/bin/python -m pytest -q tests/experiments/test_sdk_registry.py`
   - `bash scripts/setup-python-owned.sh --provision`
   - `./scripts/agent-lint.sh`
   - `./scripts/agent-verify.sh --tier=fast`
   - Independent **`2× pro`** read-only adversarial code review.
