---
title: FathomDB 0.8.40 — Slice 30 Plan (HIGH-SCALE-GRAPH-AND-OPS-1F)
status: APPROVED
target_release: 0.8.40
slice: 30
date: 2026-12-31
---

# Slice 30 Plan — `HIGH-SCALE-GRAPH-AND-OPS-1F` (`ADR #117`)

- **Release & profile:** FathomDB `0.8.40` · `Full` ceremony profile · **strictly serialized after Slice `20`** (`dev/0.8.40` base `c648c55b3`, Schema `42` already landed in Slice `10`, active-only vector retention + streaming `projection_rebuild` loops already landed in Slice `20`).
- **Authoritative inputs:** [`dev/adr/ADR-0.8.40-high-scale-graph-readiness-and-ops.md`](../../../adr/ADR-0.8.40-high-scale-graph-readiness-and-ops.md) (`#117`), [`dev/plans/0.8.40/plan.md`](../plan.md), [`dev/plans/0.8.40/prework/gate-1-rulings.md`](../prework/gate-1-rulings.md) (`seq-460`, **Ruling #4 `G1-040-STATUS-PROVENANCE-WATERMARK` + Binding Owner Test Rigor Mandate**), [`dev/plans/0.8.40/research/spike-s2-100k-1m-scale-profile.md`](../research/spike-s2-100k-1m-scale-profile.md).
- **Execution isolation:** Dedicated linked worktree `/mnt/data/worktrees/fathomdb-0.8.40-s30` on branch `slice/0.8.40-s30` cut from `dev/0.8.40` (`HEAD`). One writer per checkout; zero edits in `/home/coreyt/projects/fathomdb`.
- **Standing holds:** `$0.00` paid API spend; zero new crates (`Cargo.lock` untouched); zero schema bumps (`SCHEMA_VERSION` remains `42`); zero governed SDK surface/wire-enum changes (`DataPlaneIntegrityCheckV1` and `DataPlaneIntegrityFindingCodeV1` remain wire-stable); keep `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, and `dev/platform-capabilities.json` at `0.8.39`.

---

## 1. Requirements & Acceptance Criteria Mapping

| Workstream | Requirement / Gate Anchor | Target Outcome |
| --- | --- | --- |
| **W30-1** | `ADR #117` §2.1, Spike S2 `P0-1` | Replace multi-hop (`depth = 2..=3`) SQLite `WITH RECURSIVE` in `graph_neighbors` and `search_expand` (`graph_expand/traversal.rs`) with bounded iterative Rust BFS + `prepare_cached` `UNION ALL` + `INDEXED BY` (`canonical_edges_scope_{from,to}_active_idx`, plus `sup_kind_idx` when `include_superseded` in `search_expand`). Eliminates both pre-`ANALYZE` `OR`-join scans (`337 s / >600 s`) and the post-`ANALYZE` `10.1 s` `130k`-superhub CTE queue explosion while preserving exact `ADR #113` `cte_cap = 2500` truthful `complete` / `truncation_reason` / `next_cursor` semantics and `100%` BFS oracle parity. |
| **W30-2** | `ADR #117` §2.2, Spike S2 `P1-1` | Upgrade `graph.expand` (`graph_expand/execution.rs`) with `prepare_cached` on `load_incident_edges` and `load_node`, explicit `INDEXED BY` on active & `AsOf` edge arms, exact single-frontier `freq(next_key) == 1` pre-hydration cursor skip on non-streaming paths, AND Schema-42 covering-index `(scope, from_id, kind, to_id)` / `(scope, to_id, kind, from_id)` streaming keyset pushdown for `max_depth == 1` + `Current` (true 4-column B-tree seeks, eliminating the `10,000` work-unit cliff on `hub-25000`, `0.77 ms`/page, zero duplicate/missing targets across pages, seeds, and parallel edges). |
| **W30-3** | `ADR #117` §2.3, Spike S2 `P1-2` | Bound `search(use_graph_arm = true)` Phase-2 incident edge queries (`search/graph_arm.rs:100-150, 617`) with per-arm `LIMIT 64` (no `graph_edge_predicates`) / `LIMIT 256` (with `graph_edge_predicates`) inside subquery arms + explicit `INDEXED BY` (2 active arms when `!include_superseded`, 4 active+superseded arms when `include_superseded`) + `prepare_cached`, preserving `ADR #117`'s covering-index-order determinism contract. |
| **W30-4** | `ADR #117` §1.2, §3.1–3.2, **Gate 1 Ruling #4**, Spike S2 `P0-5` & `P1-3` | (a) Fix `pending_edge_projection_from_where` (`projection_worker.rs:1205`) using `FROM _fathomdb_vector_kinds CROSS JOIN canonical_edges ce INDEXED BY canonical_edges_write_cursor_body_idx`, eliminating the post-`ANALYZE` `65 ms / 84.8 s` regression; (b) **FIRST** add unconditional streaming/bounded `registered_provenance_integrity` verification to `doctor data-plane-integrity` (`DataPlaneIntegrityCheckV1::DependencyChain` `sp = 2` `_fathomdb_source_links` + `sp = 3` `_fathomdb_artifact_revisions`) AND `Engine::check_integrity(full = true)` (`operator.rs` + `data_plane_integrity.rs`); (c) **ONLY AFTER (b)**, gate hot-path `physical_completion` / `status()` provenance verification on a zero-blind-window cryptographic nonce + `PRAGMA main.data_version` commit-chain watermark over `_fathomdb_scope_visibility_watermarks` + `_fathomdb_read_visibility_state` + `O(delta)` incremental verification on `rowid > verified_max_*_rowid` (`~1,136 ms -> ~340–390 ms` at `100k`/`1M`), with **exhaustive Gate 1 Ruling #4 happy-path + failure-mode unit tests AND E2E reliability + performance tests**. |
| **W30-5** | `ADR #117` §3.3, Spike S2 `P0-2`, `P0-3`, `P0-4` | (a) Stream `collect_operator_edge_endpoint_findings` (`data_plane_integrity.rs:1825`) in `4,096`-row keyset batches (`Option<i64>` cursor covering all signed `write_cursor`s) with a SQL active-endpoint fast-path (`54.16 s -> ~6.6 s`, RSS `140.7 -> < 1 MiB`); (b) optimize `projection_rebuild.rs` by gating `projection_owner_is_eligible_at` on non-empty `_fathomdb_source_dependencies` and batching `_fathomdb_projection_terminal` writes on **both** node and edge loops via `record_up_to_date_projection_terminals_batch`; (c) fix `data_plane_integrity/streaming.rs:2668-2845` (`256×` chunk work-unit undercount) via exact pre-item per-active-slot `budget.take` resume cursor (zero duplicate chunk findings at `idx == 0` and zero skipped empty/corrupt chunks). |
| **W30-6** | Master Plan Slice `30` item (7), `S5-08` | Wire `tests/experiments/test_graph_expand_01.py` into `scripts/agent-test.sh` (`test-program-experiment-harness`, `fast` tier); add an `AGENT_LONG=1` `100k` nodes / `1M` bodyless edges / `100k` active vectors scale qualification test (`[[test]]` in `Cargo.toml` with `required-features = ["operator", "test-hooks"]`, scratch routed to `/mnt/data/...` or `FATHOMDB_SCALE_TMPDIR`, relative/ratio + bound assertions instead of brittle loaded-host wall-clock limits); expand `scripts/check-low-core-concurrency.sh` default targets with `slice50_logical_export_and_rebuild` and `slice40_day2_ops` (`slice50_graph_pagination` is already compiled and run inside `test_hooks_core` at line 84). |

---

## 2. Detailed Technical Design & Blast-Radius Audit

### 2.1 W30-1: Bounded Iterative Rust BFS (`graph_expand/traversal.rs`)

- **Files:** `src/rust/crates/fathomdb-engine/src/graph_expand/traversal.rs`.
- **Problem:** `build_bfs_sql` (`:228-328`) and `build_bfs_with_depth_sql` (`:336-411`) use SQLite `WITH RECURSIVE` with `OR`-joined edge predicates (`:251`, `:348-355`). Pre-`ANALYZE`, SQLite falls back to full `SCAN canonical_edges` (`337 s / >600 s`). Even post-`ANALYZE`, when a depth-1 neighbor is a `130k`-degree superhub, SQLite expands all `130k` child rows + `130k` `EXISTS(canonical_nodes)` probes inside the recursive step before outer `LIMIT 2501` halts (`10.1 s`).
- **Design:**
  1. Keep `build_direct_neighbors_sql` (`depth == 1`, already `UNION` + `CROSS JOIN ... INDEXED BY`) unchanged, using `tx.prepare_cached` where beneficial.
  2. Replace `build_bfs_sql` (`graph_neighbors`, `depth = 2..=3`) and `build_bfs_with_depth_sql` (`search_expand`, `depth >= 1`) execution with a shared bounded iterative Rust BFS engine:
     - **Anchor resolution & immediate cap check:** Query valid anchor `(scope, logical_id)` rows once (`depth = 0`) using the exact existing `anchor_node` + `anchor_eligibility` predicates (using 2-arm `UNION ALL` + `INDEXED BY` `canonical_nodes_scope_logical_{active,sup}_idx` when `include_superseded = true` in `search_expand`). Initialize `traversal_rows = anchors.len()` and immediately check `if traversal_rows > GRAPH_BFS_CTE_CAP` (multi-scope edge case!) before pushing anchors onto `frontier: VecDeque<(String, String, u32, SmallAncestors)>` (`SmallAncestors` holds at most 3 `(scope, logical_id)` entries along the active simple path since `depth <= 3`).
     - **Indexed per-hop edge step query (`prepare_cached`, retaining table alias `e`):**
       - For `graph_neighbors` (always `e.superseded_at IS NULL`):
         - `Outgoing`: `SELECT e.to_id FROM canonical_edges e INDEXED BY canonical_edges_scope_from_active_idx WHERE e.scope = ?1 AND e.from_id = ?2 AND e.superseded_at IS NULL{edge_valid}`
         - `Incoming`: `SELECT e.from_id FROM canonical_edges e INDEXED BY canonical_edges_scope_to_active_idx WHERE e.scope = ?1 AND e.to_id = ?2 AND e.superseded_at IS NULL{edge_valid}`
         - `Both`: `UNION ALL` of the two explicit `INDEXED BY` arms above (self-loops are skipped by simple-path `ancestors.contains(next_id)`, matching `instr(t.visited, ...) = 0`).
       - For `search_expand` (`Both` direction; `include_superseded` can be `false` or `true`):
         - `!include_superseded`: 2-arm `UNION ALL` with `INDEXED BY canonical_edges_scope_from_active_idx` (`e.superseded_at IS NULL`) and `INDEXED BY canonical_edges_scope_to_active_idx` (`e.superseded_at IS NULL`).
         - `include_superseded`: 4-arm `UNION ALL` adding `INDEXED BY canonical_edges_scope_from_sup_kind_idx` (`e.superseded_at IS NOT NULL`) and `INDEXED BY canonical_edges_scope_to_sup_kind_idx` (`e.superseded_at IS NOT NULL`).
       - **Streaming early-halt on superhubs:** Iterate `rows.next()?` directly on the `prepare_cached` statement (never `.collect()` into a `Vec`!). For each edge row yielding `target_id`:
         1. Skip if `ancestors` contains `target_id` (exact simple-path cycle avoidance matching `instr(t.visited, ...) = 0`).
         2. Check node eligibility (`next_node` + `next_eligibility`) via a per-call Rust memo `node_eligible_cache: HashMap<(String, String), bool>` backed by a `prepare_cached` point query on `(scope, logical_id)` — using explicit `INDEXED BY canonical_nodes_scope_logical_active_idx` when `!include_superseded`, and a 2-arm `UNION ALL` with `INDEXED BY canonical_nodes_scope_logical_active_idx` + `canonical_nodes_scope_logical_sup_idx` when `include_superseded` so pre-`ANALYZE` cannot scan `canonical_nodes`.
         3. If eligible: increment `traversal_rows += 1`, update `reached_min_depth` (`min(existing, curr_depth + 1)`), and **if `traversal_rows > GRAPH_BFS_CTE_CAP` (`2500`), break immediately** (setting `observed_cte_rows = traversal_rows` -> `CteCap`, `complete = false`, `next_cursor = None`).
         4. Otherwise, if `curr_depth + 1 < depth`, push `(curr_scope, target_id, curr_depth + 1, next_ancestors)` onto `frontier`.
     - **Post-BFS pagination & hydration (exact parity):**
       - Exclude `logical_id == root_logical_id` (matching existing SQL `WHERE logical_id != ?1` at `traversal.rs:306, 399`).
       - Apply keyset filter `(min_depth, logical_id, scope) > after` (for `graph_neighbors`), sort deterministically by `(min_depth ASC, logical_id ASC, scope ASC)`, and hydrate only the top `limit + 1` (for `graph_neighbors`) or `GRAPH_NEIGHBORS_HARD_CAP + 1` (`51`, for `search_expand`) surviving `(scope, logical_id)` pairs using `prepare_cached` latest-revision lookup (2-arm `UNION ALL` + `INDEXED BY` when `include_superseded = true`, `ORDER BY write_cursor DESC LIMIT 1` with `projection_node` + `projection_eligibility`).
       - **Exact `CteCap` contract preserved:** `1` anchor + `2499` valid non-cycle steps = `2500` (`complete = true`); `1` anchor + `2500` steps = `2501` (`CteCap`, `next_cursor = None`, including `0` unique non-root expanded nodes in `search_expand`); `40`-node clique at `depth = 2` hits `2501` -> `CteCap`; `hub-500 d2` hitting `130k`-edge superhub breaks at `2501` in milliseconds.
  3. Update `explain_graph_neighbors_in_tx` (`:899`) and `explain_bfs_with_depth_query` (`:947`) so they `EXPLAIN QUERY PLAN` the production per-step `UNION ALL` + `INDEXED BY` edge query (keeping table alias `e` so `slice50_graph_pagination.rs:602` `SEARCH e USING` and `slice38_query_plans.rs:1631,1643,1655` `!contains("SCAN e")` remain strictly satisfied pre- and post-`ANALYZE`).

### 2.2 W30-2: `graph.expand` Covering-Index Keyset Pushdown & Caching (`graph_expand/execution.rs`)

- **Files:** `src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs`, plus test updates in `tests/slice60_fix2_runtime.rs`, `tests/slice60_fix4_rss.rs`, `tests/slice60_fix5_rss.rs` (keeping `dev/fixtures/slice60-fix5-rss-v1.json` and `samples[1] == samples[2]` invariant aligned while adding the `ADR #117` `hub-25000` depth-1 streaming tests).
- **Design:**
  1. **`prepare_cached` & `INDEXED BY` everywhere:**
     - Switch `load_node` (`:696`) and `load_incident_edges` (`:917`) from `tx.prepare` to `tx.prepare_cached`.
     - Lock `INDEXED BY canonical_edges_scope_from_active_idx` and `INDEXED BY canonical_edges_scope_to_active_idx` on all active (`superseded_at IS NULL`) arms in `graph_expand_incident_sql` (`:732-777`), and `INDEXED BY canonical_edges_scope_{from,to}_sup_kind_idx` on the `AsOf` `superseded_at IS NOT NULL` arms so neither pre- nor post-`ANALYZE` can drift.
  2. **Exact single-frontier `freq == 1` pre-hydration cursor skip (fallback path: multi-hop / `AsOf` / multi-scope):**
     - In the general frontier loop (`:1567-1759`), when `is_terminal_depth && after_keyset.is_some() && current_frontier_len == 1` (single frontier entry at terminal depth — eliminating any possibility of a second frontier entry re-emitting a skipped `next_key`!): count per-`next_key` occurrence frequency in `edges` before iterating. If `freq(next_key) == 1`, check `origin_with_scope_gt_keyset` **before** calling `load_node` (skipping already-emitted targets with zero SQL hydration!). When `current_frontier_len > 1` or `freq(next_key) > 1`, preserve exact full `load_node` + `already_emitted` tracking so multi-seed/multi-hop pages never emit duplicate targets.
  3. **Schema-42 covering-index streaming keyset pushdown (`max_depth == 1` + `ResolvedHistoryCursor::Current` + single-scope-per-seed):**
     - **Eligibility predicate:** `request.max_depth == 1 && matches!(history_cursor, ResolvedHistoryCursor::Current) && seed_entries.iter().all(|s| s.scopes.len() == 1)`.
     - **Exact public origin order:** `(hop_count=1, seed_ordinal, predecessor_logical_id, direction_rank, terminal_edge_kind, target_logical_id, scope_idx)`.
       - Iterate `seed_entries` in ascending `seed_ordinal` order; if `after_keyset` is present, **skip** any seed with `seed.seed_ordinal < after.seed_ordinal`.
       - For each seed, iterate directions in public order (`Outgoing` then `Incoming` for `Both`); if `after_keyset` is on this exact seed (`seed.seed_ordinal == after.seed_ordinal`) and `after.terminal_direction == Incoming`, **skip** the `Outgoing` arm completely.
       - **Strict cursor-scoping & true 4-column B-tree seeks (empirically verified against SQLite 3.45.1):**
         Apply the SQL `(kind, target_col)` keyset predicate **ONLY** when `after_keyset` is on this exact `(seed_ordinal, terminal_direction)` (never on subsequent seeds or on `Incoming` after an `Outgoing` cursor!). Never emit `kind = ? AND (kind > ? OR (kind = ? AND to_id > ?))` (which drops `to_id > ?` from SQLite's B-tree seek). Instead emit exact true-seek sub-queries over `INDEXED BY canonical_edges_scope_{from,to}_active_idx`:
         - **Case A (`edge_kinds.len() == 1`):** single `prepare_cached` query:
           - With keyset on this `(seed, dir)`: `WHERE scope=?1 AND {from_or_to}=?2 [AND from_id!=?2 if Incoming+Both] AND superseded_at IS NULL AND kind=?k AND {target_col}>?after_target [AND t_valid/t_invalid] [AND pushed_edge_predicates] ORDER BY {target_col} ASC` -> `SEARCH ... (scope=? AND from_id=? AND kind=? AND to_id>?)`, **zero `USE TEMP B-TREE FOR ORDER BY`**.
           - Without keyset on this `(seed, dir)`: same without `{target_col}>?after_target`, `ORDER BY {target_col} ASC`.
         - **Case B (`edge_kinds.len() > 1`):** sort & deduplicate `request.edge_kinds` in Rust ascending lexical order; skip kinds `< after.terminal_edge_kind` (when keyset active on this `(seed, dir)`), run Case A with `{target_col} > ?after_target` for `k == after.terminal_edge_kind`, and Case A without `{target_col}` bound for each `k > after.terminal_edge_kind`. Every sub-query gets a true 4-column seek and zero temp B-tree!
         - **Case C (`edge_kinds.is_empty()`):**
           - With keyset on this `(seed, dir)`: run **2 sequential `prepare_cached` queries**: (1) `kind = ?after_kind AND {target_col} > ?after_target ... ORDER BY {target_col} ASC` (true 4-column seek), then (2) `kind > ?after_kind ... ORDER BY kind ASC, {target_col} ASC` (true 3-column range seek, zero temp B-tree!).
           - Without keyset: `ORDER BY kind ASC, {target_col} ASC` (zero temp B-tree!).
       - **Streaming group-by-`(kind, target_id)`, `all_seed_ids` exclusion & parallel-edge tie-breaking:**
         - Stream rows lazily via `rows.next()?`, incrementing `work_units += 1` for every raw SQLite edge row fetched; if `work_units > request.max_work_units`, return `GraphExpansionBoundExceeded` at `/maxWorkUnits` immediately.
         - Buffer adjacent rows sharing the exact same `(kind, target_id)` group (typically 1 row; handles parallel edges of identical `(kind, target_id)`), checking `t_invalid` and inline `edge_predicates` per row, and selecting the minimum `(edge.logical_id.as_deref().unwrap_or(""), edge.write_cursor)` winning edge — **100% bit-identical to `execution.rs:1546-1547`** (preserving `terminal_edge_cursor = winning_edge.write_cursor` for `include_evidence` parity!).
         - **Mandatory `all_seed_ids` exclusion:** Skip any group whose `next_key = (hop_scope, target_id)` is in `all_seed_ids` (matching `execution.rs:1607, 1679`, excluding all seeds and self-loops) or already in `emitted_this_page` before hydrating or counting toward `result_limit + 1`.
         - Hydrate surviving target via `prepare_cached` `load_node` (checking `target_kinds` and `target_predicates`).
       - **Exact cross-page / multi-kind / multi-direction / multi-seed deduplication (`has_earlier_qualifying_edge`):**
         - Only runs when `after_keyset.is_some()` AND `target_id` passed all edge + node filters AND an earlier qualifying origin `<= after_keyset` could possibly exist (`request.edge_kinds.len() != 1 || request.direction == TraversalDirection::Both || seeds.len() > 1`). (When `edge_kinds.len() == 1 && direction != Both && seeds.len() == 1`, `target_col > after_target` mathematically precludes any earlier origin -> **0 extra SQL queries!**)
         - When needed (bounded to at most `<= result_limit + 1` surviving page targets): inspect candidate earlier arms in exact origin order using `prepare_cached` covering-index point seeks on `(scope, seed_id, kind, target_id)`:
           1. Earlier seeds (`prev_seed_idx < seed_index`, in the same `hop_scope`), checking all allowed directions (`Outgoing`, then `Incoming` if `Both`) and allowed `edge_kinds`,
           2. Current seed's `Outgoing` arm when currently scanning `Incoming` under `TraversalDirection::Both`,
           3. Current seed + current direction for allowed `kind < current_kind` (when `edge_kinds.is_empty()` or multiple `edge_kinds` precede `current_kind`).
           - For every raw SQLite edge row fetched inside `has_earlier_qualifying_edge`: **charge `work_units += 1`** (failing closed with `GraphExpansionBoundExceeded` if `work_units > request.max_work_units`, so `max_work_units` can NEVER be bypassed!), verify `t_valid`/`t_invalid` and inline `edge_predicates` (so a rejected earlier edge NEVER falsely suppresses `target_id`!), and return `true` (already emitted on an earlier page -> skip!) on the first qualifying match.
         - Stop streaming immediately as soon as `selected.len() == result_limit + 1` (proving `has_more = true`), mint cursor from the `result_limit`-th target, and populate `include_evidence` / `include_explanation` identically to the general path.
       - **Test-hooks & existing test alignment:**
         - Invoke `observe_current_rss_peak` and `observe_retained_graph_state` consistently on the streaming path.
         - Update `slice60_fix2_runtime.rs:76` (`both_explain_is_the_exact_production_union_all_statement_and_binds`) for locked `INDEXED BY` SQL; update `slice60_fix2_runtime.rs:102`, `slice60_fix4_rss.rs`, and `slice60_fix5_rss.rs` (keeping `dev/fixtures/slice60-fix5-rss-v1.json` and `samples[1] == samples[2]` exact invariants aligned) so the `10,000` / `10,001` exact-work-unit & isolated-RSS tests trigger a genuine `10,000`-row scan (e.g., via `max_depth = 2` or inline-filtered non-matching `target_kinds`), PLUS add the new `ADR #117` `hub-25000` depth-1 streaming test proving `degree = 25,000, result_limit = 50, max_work_units = 10,000` completes with `work_units == 51` and zero `GraphExpansionBoundExceeded`.

### 2.3 W30-3: Bounded `search(use_graph_arm = true)` (`search/graph_arm.rs`)

- **Files:** `src/rust/crates/fathomdb-engine/src/search/graph_arm.rs`.
- **Design:**
  1. In `build_graph_arm_phase2_query` (`:100-150`):
     - Compute `per_arm_limit = if graph_options.graph_edge_predicates.is_empty() { 64 } else { 256 }` (matching `MAX_NEIGHBORS_PER_HOP = 64` with 4× headroom for unindexed inline `graph_edge_predicates`; per `ADR #117` §2.3, accepts that if >256 non-matching edges precede a matching unindexed-predicate edge in covering-index order on a superhub, the arm stays bounded rather than scanning all 50k edges).
     - Wrap each `UNION ALL` branch in `SELECT * FROM (... LIMIT {per_arm_limit})` preserving table alias `e` (`slice38_query_plans.rs:808-835`) with explicit `INDEXED BY`:
       - When `!view.view.include_superseded`: 2 arms (`canonical_edges_scope_from_active_idx` and `canonical_edges_scope_to_active_idx`, both carrying `e.superseded_at IS NULL`).
       - When `view.view.include_superseded`: 4 arms (`canonical_edges_scope_from_active_idx` + `canonical_edges_scope_from_sup_kind_idx` + `canonical_edges_scope_to_active_idx` + `canonical_edges_scope_to_sup_kind_idx` with explicit `e.superseded_at IS NULL` / `IS NOT NULL`), preventing any `cannot use index` error or fallback `SCAN canonical_edges`.
     - Keep outer `ORDER BY write_cursor + 0` (sorting at most `128`–`1024` rows in microseconds) and drop outer `LIMIT 64` when `!graph_options.graph_edge_predicates.is_empty()` so the Rust loop at `:674` applies `MAX_NEIGHBORS_PER_HOP = 64` strictly AFTER inline predicate verification.
  2. Switch `tx.prepare(&edge_sql)` (`:617`) and `tx.prepare(...)` (`:636`, `body_stmt`) to `tx.prepare_cached(...)`.
  3. Extend `explain_graph_arm_phase2_query_for_test` to cover both `include_superseded = false` and `include_superseded = true`, with and without `edge_kinds` and `graph_edge_predicates`, pre- and post-`ANALYZE`, asserting zero `SCAN canonical_edges` and explicit partial-index seeks (`from_active_idx`, `to_active_idx`, and `sup_kind_idx`).

### 2.4 W30-4: Readiness & Provenance — `pending_edge_projection_probe`, Unconditional `doctor`/`check_integrity(full=true)`, THEN Zero-Blind-Window Watermarked `status()` (Gate 1 Ruling #4)

- **Files:**
  - `src/rust/crates/fathomdb-engine/src/projection_worker.rs` (`:1205`, plus wrapping each worker's existing `Connection` in `Arc<Mutex<Option<Connection>>>` registered with `ProjectionGenerationStatusCache` — zero new SQLite connections!)
  - `src/rust/crates/fathomdb-engine/src/data_plane_integrity.rs` (`dependency_findings_resumable` + new `collect_operator_provenance_integrity_findings`)
  - `src/rust/crates/fathomdb-engine/src/operator.rs` (`check_integrity` `full = true`)
  - `src/rust/crates/fathomdb-engine/src/projection_generation.rs` (`ProjectionGenerationStatusCache` + `ProvenanceVerifiedWatermark` + `physical_completion`)
  - `src/rust/crates/fathomdb-engine/src/write_commit.rs`, `actuation.rs`, `projection_commit.rs`, `erasure.rs`, `projection_rebuild.rs`, `record_lifecycle.rs`, `consolidation.rs`, `lib.rs`, `open.rs`
  - `dev/design/recovery.md` (document `#e-corrupt-provenance-integrity` anchor for `E_CORRUPT_PROVENANCE_INTEGRITY`).

- **Step 1 — Fix `pending_edge_projection_from_where` (`projection_worker.rs:1205`):**
  - `Engine::open` and `Engine::open_readonly` (`open.rs:3124`) both strictly enforce `SCHEMA_VERSION` (`42`), so `canonical_edges_write_cursor_body_idx` is guaranteed present on every opened database.
  - Rewrite `pending_edge_projection_from_where` to:

    ```sql
    FROM _fathomdb_vector_kinds
    CROSS JOIN canonical_edges ce INDEXED BY canonical_edges_write_cursor_body_idx
    LEFT JOIN _fathomdb_projection_terminal pt
      ON pt.write_cursor = ce.write_cursor
    WHERE _fathomdb_vector_kinds.kind = 'edge_fact'
      AND ce.body IS NOT NULL
      {edge_validity_sql("ce", now_idx)}
      AND pt.write_cursor IS NULL
    ```

  - Verify pre- and post-`ANALYZE` EQP across **all** callers (`candidate_page_sql`, `scheduler_scan_sql`, `pending_edge_projection_probe`, `lowest_pending_projection_member_at_or_below`, `pending_projection_members_in_range`): explicit `canonical_edges_write_cursor_body_idx` seek and zero `USE TEMP B-TREE FOR ORDER BY`.

- **Step 2 — Add Unconditional Streaming `registered_provenance_integrity` to `doctor data-plane-integrity` AND `Engine::check_integrity(full = true)` FIRST (Strict Gate 1 Ruling #4 Ordering):**
  1. **`doctor data-plane-integrity` (`DataPlaneIntegrityCheckV1::DependencyChain` in `data_plane_integrity.rs::dependency_findings_resumable`):**
     - **Fix existing `sp = 1` resume guard (`data_plane_integrity.rs:807, 833`):** Tighten `:807` from `p.sp >= 1 && p.si > 0` to `p.sp == 1 && p.si > 0`, and wrap the `_fathomdb_source_dependencies` loop at `:833` in `if start_sp <= 1` so resuming at `sp = 2` or `sp = 3` never feeds a link/revision `rowid` into `_fathomdb_source_dependencies`!
     - **All dynamic SQLite types parsed defensively** via `text_value`/`integer_value`/`valid_caller_identity` (no panics or raw-byte leaks on corrupt dynamic types, matching `slice55_fix6_*`).
     - **`sp = 0` & `sp = 1`:** unchanged (`checked_count == 1` on empty stores preserved!).
     - **NEW `sp = 2` (streaming `_fathomdb_source_links`, covering Arm 2 of `registered_provenance_integrity_sql()`):**
       - Guarded by `if start_sp <= 2`; keyset scan starting at `FIRST_SQLITE_ROWID` (`i64::MIN`) using **`WHERE rowid >= ?1` when `!has_cursor` and `WHERE rowid > ?1` when `has_cursor`** (`ORDER BY rowid LIMIT 1`, `prepare_cached`) so `i64::MIN` is never skipped!
       - `budget.take(CursorPosition { ci, sp: 2, li: last_rowid, si: u32::from(has_cursor), .. })?` per row.
       - Verify `(scope, artifact_revision_id)` and `(scope, source_revision_id)` both exist in `_fathomdb_artifact_revisions` (`prepare_cached` PK seek).
       - **Exact deduplication with `sp = 1` (preserving all 3 existing `slice55` exact-count assertions untouched per `AGENTS.md` §5):** Apply a single `already_covered_by_sp1(scope, missing_rev)` predicate to **both** missing `artifact_revision_id` (handling canonical source self-links where `artifact_revision_id == source_revision_id`) and missing `source_revision_id`:
         `EXISTS(SELECT 1 FROM _fathomdb_source_dependencies d WHERE d.scope = ?1 AND d.derived_revision_id = ?2) OR EXISTS(SELECT 1 FROM _fathomdb_source_dependencies d JOIN _fathomdb_artifact_revisions ar ON ar.scope = d.scope AND ar.revision_id = d.derived_revision_id JOIN _fathomdb_source_links dl ON dl.scope = d.scope AND dl.artifact_revision_id = d.derived_revision_id WHERE d.scope = ?1 AND dl.source_revision_id = ?2)`
         (joining `_fathomdb_artifact_revisions ar` ensures deleting `derived_revision_id` simultaneously never suppresses a broken `source_revision_id`). For every other missing `artifact_revision_id` or `source_revision_id` (or corrupt/NULL link columns), emit existing wire-stable `DataPlaneIntegrityFindingCodeV1::DependencySourceLinkMismatch` (`Critical` severity, populating `artifact_revision_ids` / `source_revision_id`).
     - **NEW `sp = 3` (streaming `_fathomdb_artifact_revisions`, covering Arm 3 of `registered_provenance_integrity_sql()`):**
       - Guarded by `if start_sp <= 3`; keyset scan starting at `FIRST_SQLITE_ROWID` (`i64::MIN`) using `>= ?1` (`!has_cursor`) / `> ?1` (`has_cursor`) (`ORDER BY rowid LIMIT 1`, `prepare_cached`).
       - `budget.take(CursorPosition { ci, sp: 3, li: last_rowid, si: u32::from(has_cursor), .. })?` per row.
       - Verify `artifact_class == "node"` exists in `canonical_nodes(scope, write_cursor)` and `artifact_class == "edge"` exists in `canonical_edges(scope, write_cursor)` (flagging any missing canonical row or unrecognized/corrupt `artifact_class` / `scope` / `write_cursor`).
       - Emit existing wire-stable `DataPlaneIntegrityFindingCodeV1::DependencyDerivedOwnerMissing` (when `artifact_role == "derived_semantic"`) or `DataPlaneIntegrityFindingCodeV1::DependencySourceOwnerMissing` (otherwise), `Critical` severity, populating `write_cursor` and `artifact_revision_ids`.
  2. **`Engine::check_integrity(full = true)` (`operator.rs:605-688` + `data_plane_integrity.rs::collect_operator_provenance_integrity_findings`):**
     - When `full == true`, run streaming `4,096`-row keyset verification (`Option<i64>` cursor, covering full signed `rowid` domain including `i64::MIN`) over all 3 provenance arms (`_fathomdb_source_dependencies` matching all 6 `projection_generation.rs:1924-1943` predicates, `_fathomdb_source_links`, and `_fathomdb_artifact_revisions`), emitting `Finding { code: "E_CORRUPT_PROVENANCE_INTEGRITY", stage: "ProvenanceIntegrity", locator: CorruptionLocator::TableRow { table, rowid }, doc_anchor: "design/recovery.md#e-corrupt-provenance-integrity", detail }` (documenting `#e-corrupt-provenance-integrity` in `dev/design/recovery.md`). Memory stays strictly `O(batch)` (`< 1 MiB`) at `1.1M` rows.

- **Step 3 — Zero-Blind-Window Watermarked `status()` Provenance Verification (`projection_generation.rs`):**
  - **Formal zero-blind-window commit-chain invariant (zero `worker_advanced_since_primary` boolean!):**
    - Every writable `Engine` owns a closed set of writer connections: `Primary` (`self.connection: Arc<Mutex<Option<Connection>>>`) and `ProjectionWorker(0..N)` (wrapping each worker's existing `Connection` in `Arc<Mutex<Option<Connection>>>` registered in `ProjectionGenerationStatusCache` — zero new SQLite connections, zero impact on `slice65_managed_connection_owners.py`, unlocked during BGE inference and while idle!).
    - Inside `ProjectionGenerationStatusCache`:

      ```rust
      #[derive(Clone, Copy, Debug, Eq, PartialEq)]
      enum TrustedCommitter {
          Primary,
          ProjectionWorker(usize),
      }

      struct ProvenanceVerifiedWatermark {
          cache_epoch: u64,
          schema_version: u32,
          trusted_vis_gen: u64,
          trusted_vis_nonce: String,
          /// Complete validated snapshot of all `_fathomdb_scope_visibility_watermarks` rows:
          /// `(scope, partition_kind) -> (add_generation, max_cursor, destructive_generation, state_nonce)`.
          expected_scope_watermarks: BTreeMap<(String, String), (u64, u64, u64, String)>,
          /// Highest verified SQLite rowids (`Option<i64>` so zero/negative rowids are NEVER skipped!).
          verified_max_artifact_rowid: Option<i64>,
          verified_max_link_rowid: Option<i64>,
          verified_max_dep_rowid: Option<i64>,
          /// Exact `(data_version, total_changes)` of `last_committer`, captured *INSIDE*
          /// `BEGIN IMMEDIATE` (before `tx.commit()`) or inside the verified read `tx`!
          /// Empirically verified on SQLite 3.45.1: a connection's own `COMMIT` does NOT
          /// change its own `PRAGMA main.data_version`, whereas ANY subsequent commit by
          /// ANY other connection (including a trigger-bypassing external attacker `C`)
          /// IMMEDIATELY bumps `last_committer`'s `PRAGMA main.data_version`!
          last_committer: TrustedCommitter,
          last_committer_data_version: u64,
          last_committer_total_changes: u64,
      }
      ```

  - **Protocol rules (strict fail-closed, deadlock-free via `try_lock()`):**
    1. **Cold open (`Engine::open` / `Engine::open_readonly`):** `provenance_watermark` starts as `None`. The first `status()` call ALWAYS runs full `validate_registered_provenance_integrity(tx)`. Only after full validation succeeds (and every row in `_fathomdb_scope_visibility_watermarks` passes strict type/non-negative/64-hex `state_nonce` validation) does Step 4 seed `ProvenanceVerifiedWatermark` (with `last_committer = Primary` if computed on `Primary` on a writable handle, or `None` on `open_readonly` where external writers can mutate outside our handle).
    2. **Helper `verify_no_external_commit_since(wm, current_conn_opt)` (used BEFORE mutating inside `BEGIN IMMEDIATE` AND during `status()`):**
       - If `current_conn_opt` IS `wm.last_committer`: check `conn.data_version == wm.last_committer_data_version && conn.total_changes() == wm.last_committer_total_changes` directly (zero extra locking!).
       - Otherwise: **`try_lock()`** the registered `Arc<Mutex<Option<Connection>>>` for `wm.last_committer` (never blocking -> **zero deadlock possible!**). If `try_lock()` returns `WouldBlock`, or `Option` is `None`, or `PRAGMA main.data_version != wm.last_committer_data_version`, or `total_changes() != wm.last_committer_total_changes` -> **RETURN `false` (fail closed!)**.
       - Why this closes ALL 4 `P1-1` attack vectors:
         - External attacker `C` before `Engine::write` -> `last_committer`'s `data_version` bumped -> caught inside `Engine::write`'s `BEGIN IMMEDIATE` -> `wm = None` (tamper can NEVER be laundered!).
         - External attacker `C` before `ProjectionWorker` commit -> `last_committer` (`Primary` or prior worker)'s `data_version` bumped -> caught inside `ProjectionWorker`'s `BEGIN IMMEDIATE` -> `wm = None`!
         - External attacker `C` during `ProjectionWorker`'s `BEGIN IMMEDIATE` -> impossible (SQLite exclusive write lock!).
         - External attacker `C` 1 nanosecond AFTER `ProjectionWorker`'s `tx.commit()` (even before `status_cache.lock()`) -> `ProjectionWorker` recorded `w_dv_in_tx` captured **INSIDE `BEGIN IMMEDIATE`** -> `C` bumped `ProjectionWorker`'s `data_version` -> caught on next `status()` (on `Primary` OR `ReaderWorker`) OR next `Engine::write`!
    3. **Trusted writer commit protocol (`write_commit.rs`, `actuation.rs`, `projection_commit.rs`):**
       - **Pre-mutation (inside `BEGIN IMMEDIATE`, holding SQLite's exclusive write lock):**
         - Check `coalesce_visibility == true` (if custom SQL triggers exist, `write_commit.rs:1080-1102` or `projection_commit.rs:334`, immediately invalidate `wm = None`!).
         - Read `pre_vis = (generation, state_nonce)`, `pre_schema_version`, and `pre_scope_watermarks`, AND run `verify_no_external_commit_since(wm, Some(this_committer))`.
         - If `wm` is `None` OR ANY field mismatches -> set `can_advance = false` and immediately invalidate `wm = None` under mutex!
       - **Strict eligible-op allowlist:**
         - `write_commit::commit_batch`: eligible ONLY when `coalesce_visibility && !delta_destructive` (pure additive node/edge/operational inserts; superseding updates set `delta_destructive = true` -> invalidate `wm = None`!).
         - `actuation::actuate`: eligible ONLY when `coalesce_visibility && !delta_destructive` AND every operation in the batch is in `{PutCanonicalNode, PutDerivedNode, PutDerivedEdge, RegisterSourceDependency, PutLatestState}`. Any batch containing `TransitionLifecycle`, any supersession/soft closure (`delta_destructive`), or any error/refusal/rollback ALWAYS invalidates `wm = None`!
         - `projection_commit`: eligible ONLY when `coalesce_visibility == true` (touches only `_fathomdb_vector_*` and `_fathomdb_projection_terminal`, zero canonical/provenance mutations!).
         - **Always invalidate `wm = None`:** `erasure.rs` (`erase_source`, `purge`), `projection_rebuild.rs`, `record_lifecycle.rs`, `consolidation.rs`, `compact`, `configure_projections`, `drop_projection`, `migrate`, `import`.
       - **Pre-commit capture (inside `BEGIN IMMEDIATE`, right before `tx.commit()`):**
         - Only when `can_advance == true`: capture `post_vis`, `post_schema_version`, `post_scope_watermarks`, **`committer_dv_in_tx = PRAGMA main.data_version`**, and **`post_total_changes = tx.total_changes()`** (note: `tx.commit()` adds 0 to `total_changes` and 0 to `data_version`!).
       - **Post-commit atomic CAS transition (ONLY after `tx.commit()` returns `Ok(())`; on rollback/error, never advance!):**
         - Acquire `status_cache.state.lock()`. Advance `wm` **ONLY** if `wm` is still `Some` AND `wm.cache_epoch == captured_epoch` AND `(wm.trusted_vis_gen, wm.trusted_vis_nonce) == pre_vis` (exact CAS — if another thread invalidated `wm` to `None` or advanced past `pre_vis`, do NOT overwrite; invalidate to `None`!). Update `(trusted_vis_gen, trusted_vis_nonce) = post_vis`, `expected_scope_watermarks = post_scope_watermarks`, `last_committer = this_committer`, `last_committer_data_version = committer_dv_in_tx`, `last_committer_total_changes = post_total_changes`.
    4. **On `status()` cache miss (`physical_completion` on `Primary` OR `ReaderWorker`):**
       - Validate every row of `current_scope_watermarks` (`add_generation >= 0`, `max_cursor >= 0`, `destructive_generation >= 0`, valid 64-hex `state_nonce`; any corrupt row fails closed with `Err(corruption())`!).
       - Check watermark eligibility:
         - `is_writable_handle` (readonly handles always run full scan on cache miss!),
         - `allow_insert` (not a stale pre-epoch snapshot!),
         - `wm.cache_epoch == miss_epoch`, `schema_version == wm.schema_version`,
         - `(vis_gen, vis_nonce) == (wm.trusted_vis_gen, wm.trusted_vis_nonce)`,
         - `current_scope_watermarks == wm.expected_scope_watermarks` (exact map equality: missing, extra, stale, or tampered row fails immediately!),
         - `verify_no_external_commit_since(wm, (slot == Primary).then_some(Primary))` returns **`true`** (verifying `last_committer`'s exact `(data_version, total_changes)` — works identically for BOTH `Primary` AND `ReaderWorker`!).
       - **On watermark HIT -> run exact `O(delta)` incremental provenance verification SQL (all 3 arms verbatim, matching `projection_generation.rs:1923-1966`; ALWAYS using two static SQL strings per arm — `WHERE 1=1` when `None`, direct `WHERE <table>.rowid > ?1` when `Some(r)`, NEVER `(?1 IS NULL OR rowid > ?1)` which defeats SQLite's `INTEGER PRIMARY KEY (rowid>?)` B-tree seek!):**
         - **Incremental Arm 1 (`_fathomdb_source_dependencies`):** when `verified_max_dep_rowid` is `None`, check `WHERE 1=1`; when `Some(r)`, check `WHERE d.rowid > ?1` — with the **exact full join predicates** from `projection_generation.rs:1924-1943` (`derived.revision_id IS NULL OR derived.artifact_role != 'derived_semantic' OR link.artifact_revision_id IS NULL OR source.revision_id IS NULL OR source.artifact_role != 'canonical_source' OR version.source_revision_id IS NULL`).
         - **Incremental Arm 2 (`_fathomdb_source_links`):** `WHERE 1=1` when `verified_max_link_rowid` is `None`, direct `WHERE link.rowid > ?1` when `Some(r)` — with the exact joins from `projection_generation.rs:1945-1951` (`artifact.revision_id IS NULL OR source.revision_id IS NULL`).
         - **Incremental Arm 3 (`_fathomdb_artifact_revisions`):** `WHERE 1=1` when `verified_max_artifact_rowid` is `None`, direct `WHERE artifact.rowid > ?1` when `Some(r)` — with the exact joins from `projection_generation.rs:1953-1964` (`(artifact.artifact_class='node' AND node.write_cursor IS NULL) OR (artifact.artifact_class='edge' AND edge.write_cursor IS NULL)`).
         - Assert `SEARCH ... USING INTEGER PRIMARY KEY (rowid>?)` for all 3 incremental `Some(r)` queries in the Slice 30 pre- and post-`ANALYZE` EQP suite!
         - If incremental query returns `true` (corrupt) -> immediately invalidate `wm = None` and return `Err(corruption())`!
         - If clean -> advance `verified_max_{artifact,link,dep}_rowid` (via `MAX(rowid)` on the tx snapshot, CAS-guarded on `cache_epoch` & `(vis_gen, vis_nonce)`!) and if `slot == Primary`, atomically refresh `last_committer = Primary` with `tx`'s `(data_version, total_changes)` (since `Primary` has now verified `W` had zero external commits and pinned the snapshot!).
       - **On watermark MISS -> run FULL `validate_registered_provenance_integrity(tx)`:**
         - If Step 3 returns `Err(corruption())` -> **ensure `wm = None` stays invalidated** (never re-seed after Subcase A1!).
         - If clean AND `allow_insert && is_writable_handle && slot == Primary` (only `slot == Primary` seeds `ProvenanceVerifiedWatermark`, since `TrustedCommitter` tracks `Primary` and `ProjectionWorker` writer connections) -> re-seed `ProvenanceVerifiedWatermark` at this verified snapshot!
    5. **Test-hook observability (`#[cfg(feature = "test-hooks")]`):**
       - Expose `provenance_full_scan_count` and `provenance_incremental_scan_count` on `Engine` so unit & E2E tests deterministically prove exact fast-path hit vs. fallback full-scan behavior.

### 2.5 W30-5: Streaming Day-2 Ops (`check_integrity`, `projection_rebuild`, `data_plane_integrity/streaming.rs`)

1. **Streaming `collect_operator_edge_endpoint_findings` (`data_plane_integrity.rs:1825-1934`):**
   - Replace `.collect::<Vec<_>>()` (`140.7 MiB` RAM) with `4,096`-row keyset batches using **`last_cursor: Option<i64>`** (`None` on batch 1 without `WHERE write_cursor > ?1` so `write_cursor <= 0` is never skipped, `Some(c)` -> `WHERE e.write_cursor > ?1`, `INDEXED BY canonical_edges_write_cursor_idx ORDER BY e.write_cursor LIMIT 4096` via `prepare_cached`).
   - **SQL active-endpoint fast-path:** Project `EXISTS(active from)` and `EXISTS(active to)` directly inside the `4,096`-row SQL query (empirically verified clean EQP: `SEARCH e USING INDEX canonical_edges_write_cursor_idx` + two `canonical_nodes_scope_logical_active_idx` correlated seeks), skipping Rust-side queries for every healthy edge while keeping exact historical-superseded-only + cross-scope classification, finding order, and `rowid` locators for missing endpoints.
2. **Batched-terminal & gated-eligibility `projection_rebuild.rs` (`:125-235`):**
   - Query `let has_source_deps: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_source_dependencies)", [], |r| r.get(0))...` once before the edge loop, skipping `projection_owner_is_eligible_at` when `!has_source_deps` (exact equivalence verified against `dependency_closure.rs:1107-1131`).
   - Pass `Some(&mut terminal_batch)` (`Vec<(u64, ProjectionTerminalOwnerKind)>`) into **both** `project_canonical_node_row` (`:160`, checking/adding the optional `pending_terminals` parameter if needed, matching `project_canonical_edge_row` at `index_projector.rs:658`) and `project_canonical_edge_row` (`:217`), flushing via `projection_commit::record_up_to_date_projection_terminals_batch(&tx, &terminal_batch)` at the end of each `4,096`-row page!
3. **Pre-item per-active-slot work-unit accounting in `data_plane_integrity/streaming.rs` (`:2668-2845`):**
   - Match existing `streaming.rs:2704-2712` **pre-item** cursor discipline so `budget.take(...)` ALWAYS records the position **prior** to the item being charged:
     - `si == 0`: start of `sp_chunks` (run default-profile check once, query `chunk_id >= after_id`).
     - `si == 1`: resume at next chunk (`chunk_id > after_id`, `start_slot_idx = 0`).
     - `si >= 2`: resume mid-chunk at `chunk_id == after_id`, `start_slot_idx = (si - 1) as usize` (so `si = 2` resumes at `slot_idx = 1` without re-running chunk-level checks or slot `0`!).
   - Inside the chunk loop:
     - When `start_slot_idx == 0`:
       1. Charge slot `0` (or the empty/corrupt chunk itself) with **`prev_pos = CursorPosition { ci, sp: sp_chunks, li: prev_chunk_id, si: u32::from(has_prev), .. }`** via `budget.take(prev_pos)?` **BEFORE** running `verify_single_chunk_on_conn` or emitting chunk-level findings! (So if budget exhausts at `idx == 0`, resuming at `prev_pos` fetches `chunk_id` with `start_slot_idx == 0` and zero duplicated chunk-level findings; empty/corrupt chunks also retry cleanly without skipping!)
       2. Run `verify_single_chunk_on_conn(connection, chunk_id)` and chunk-level checks (unregistered `chunk_attrs` keys).
       3. If `verified.active_slots.is_empty()` or `verify_single_chunk_on_conn` returned `Err`: advance `prev_chunk_id = chunk_id; has_prev = true;` and continue to next chunk!
       4. Otherwise verify slot `0` (`verified.active_slots[0]` — both sidecar check and `Node + Filterable` attr check in the same pass!).
     - For subsequent slots `idx` in `start_slot_idx.max(1)..verified.active_slots.len()`:
       1. Charge slot `idx` with **`CursorPosition { ci, sp: sp_chunks, li: chunk_id, si: (idx as u32) + 1, .. }`** via `budget.take(...)` (so exhausting before slot `1` saves `si = 2` -> resume starts at `start_slot_idx = 2 - 1 = 1`!).
       2. Verify sidecar existence + `Node + Filterable` attr parity for `verified.active_slots[idx]`.
     - After completing all slots in `chunk_id`: advance `prev_chunk_id = chunk_id; has_prev = true; start_slot_idx = 0;`.
   - Audit all existing Path A chunk tests in `tests/op_hooks_suite/slice55_data_plane_integrity.rs`.

### 2.6 W30-6: Test Harness, `AGENT_LONG=1` `100k`/`1M`/`100k` Qualification & Low-Core Concurrency

1. **`scripts/agent-test.sh`:** Add `tests/experiments/test_graph_expand_01.py` to `experiment_track_runner_command` (`test-program-experiment-harness`, `fast` tier).
2. **`AGENT_LONG=1` `100k`/`1M`/`100k` qualification test:**
   - Add `tests/slice30_high_scale_qualification.rs` declared as `[[test]]` in `src/rust/crates/fathomdb-engine/Cargo.toml` with `required-features = ["operator", "test-hooks"]`, gated on `std::env::var_os("AGENT_LONG").is_some() || std::env::var_os("FATHOMDB_SCALE_QUAL").is_some()` (fast no-op skip in default `agent-test.sh`; executed under `AGENT_LONG=1 ./scripts/check.sh` and Slice `65`).
   - Route scratch DBs to `FATHOMDB_SCALE_TMPDIR` or `/mnt/data/worktrees/.scale-scratch-...` (never unchecked `/tmp`) with RAII cleanup.
   - Assert structural, memory, exact-work-unit, tamper-detection, and relative speedup invariants (never brittle single-host wall-clock limits on loaded/shared hosts!):
     - Iterative Rust BFS on `hub-500 d2` hitting `130k`-edge superhub: exact `CteCap` + bounded SQL step count (`O(cte_cap)`, zero superhub scan),
     - `graph.expand` `hub-25000` depth-1 pagination: 20 pages, `0` `GraphExpansionBoundExceeded`, `work_units == 51` per page,
     - `search(use_graph_arm = true)` on `hub-25000` with and without `graph_edge_predicates`: bounded candidate scan, deterministic results,
     - Post-write `status()` watermark hit (`provenance_full_scan_count` unchanged, `provenance_incremental_scan_count` incremented, measurable speedup vs cold full-scan baseline) + E2E tamper catch by `status()`, `doctor DependencyChain`, and `check_integrity(full = true)`,
     - Streaming `check_integrity` (`VmHWM` delta `< 64 MiB`), `projection_rebuild` (`VmHWM` delta `< 256 MiB`), and `doctor data-plane-integrity` chunk pass (`10,000` exact work units per step).
3. **`scripts/check-low-core-concurrency.sh`:** Append `"slice50_logical_export_and_rebuild"` and `"slice40_day2_ops"` to the default `targets` array (`:75-87`). *(Note: `slice50_graph_pagination` is a submodule of `tests/test_hooks_core/main.rs:45`, and `test_hooks_core` is already in `targets` at line 84!)*

---

## 3. Mandatory TDD & Verification Plan (RED -> GREEN)

Every workstream starts with a failing real-DB test (zero DB mocking):

1. **Pre- and post-`ANALYZE` `EXPLAIN QUERY PLAN` non-scan suite** (`tests/slice30_high_scale_graph_and_ops.rs` + `slice38_query_plans.rs`):
   - Assert zero `SCAN canonical_edges` and explicit partial-index seeks (both BEFORE and AFTER `ANALYZE`) for:
     - `graph_neighbors` (`d1..d3` × `Outgoing / Incoming / Both`),
     - `search_expand` (`include_superseded = false` AND `true`, covering both edge and node lookups),
     - `graph.expand` (`Current` streaming covering-index path asserting true 4-column seeks `kind=? AND to_id>?` / `from_id>?` and **zero `USE TEMP B-TREE FOR ORDER BY`**, plus `AsOf` active+superseded arms),
     - `search(use_graph_arm = true)` (`include_superseded = false` AND `true`, with & without `edge_kinds` and `graph_edge_predicates`),
     - `pending_edge_projection_from_where` across all callers (`candidate_page_sql`, `scheduler_scan_sql`, `pending_edge_projection_probe`, `lowest_pending_projection_member_at_or_below`, `pending_projection_members_in_range`), asserting `canonical_edges_write_cursor_body_idx` seek and zero temp B-tree post-`ANALYZE`.
2. **Graph traversal & `graph.expand` correctness + differential oracle tests:**
   - Exact BFS oracle parity (`graph_neighbors` `d2..d3` and `search_expand`) across cycles, parallel edges, multi-scope, filtered nodes, `include_superseded`, and exact `2500` vs `2501` `CteCap` boundary.
   - Superhub (`degree = 25,000`) depth-1 `graph.expand` pagination (20 pages, `result_limit = 50`, `max_work_units = 10,000` -> `0` `GraphExpansionBoundExceeded`, `work_units == 51` on single-kind, exact match to independent sorted oracle across multi-kind, `Both` with self-loops, parallel edges of identical `(kind, target_id)`, `all_seed_ids` exclusion, multi-seed, `include_evidence`, and unindexed `edge_predicates`).
   - Multi-seed / multi-hop fallback pagination test verifying zero duplicate targets across pages (regression guard for `P1-4`).
   - Superhub (`degree >= 5,000` in fast suite, `130k` in `AGENT_LONG=1`) depth-2 `graph_neighbors` & `search_expand` with `SqlTraceGuard` proving `O(cte_cap)` bounded step count.
   - `graph_arm` hub test (`> 300` edges, with & without `graph_edge_predicates`, verifying deterministic output and bounded per-arm scan).
3. **Binding Gate 1 Ruling #4 Watermarked `status()` + `doctor` + `check_integrity(full = true)` Test Matrix (MANDATORY):**
   - **Happy-path unit tests:**
     - Cold open runs full scan (`provenance_full_scan_count == 1`); subsequent pure additive `Engine::write` (nodes & edges) and additive `Engine::actuate` (`PutCanonicalNode`, `PutDerivedNode`, `PutDerivedEdge`, `RegisterSourceDependency`, `PutLatestState`) hit watermark fast path (`provenance_full_scan_count` unchanged, `provenance_incremental_scan_count` increments) and match an uncached fresh `Engine::open`.
     - Background projection worker embedding & committing vectors (`write` + `drain()`) preserves watermark validity on subsequent `Primary` AND `ReaderWorker` `status()` calls (zero full provenance scan on steady-state post-`drain` `status()`!).
   - **Failure-mode unit tests (ALL 12 required by Gate 1 Ruling #4 + `P1-1`):**
     1. *Out-of-band external SQL connection tamper on `canonical_nodes`* (deleting/modifying scope/cursor of a provenanced node) -> `status()` falls back to full scan and returns `Err(ProjectionGenerationCorrupt)`; `doctor DependencyChain` (`sp = 3`) and `check_integrity(full = true)` both detect and report it.
     2. *Out-of-band external SQL connection tamper on `canonical_edges`* -> caught by `status()`, `doctor DependencyChain` (`sp = 3`), and `check_integrity(full = true)`.
     3. *Out-of-band external SQL connection tamper on `_fathomdb_artifact_revisions`, `_fathomdb_source_links` (standalone/orphan link AND dependency link), and `_fathomdb_source_dependencies`* -> caught by `status()`, `doctor DependencyChain` (`sp = 1, 2, 3`), and `check_integrity(full = true)`.
     4. *Same-connection SQL tamper (`execute_for_test` bypassing Engine write API)* -> caught via `total_changes` mismatch -> full scan -> `ProjectionGenerationCorrupt`.
     5. *External trigger-bypassing tamper (`coalescing = 1` -> delete from `_fathomdb_artifact_revisions` -> `coalescing = 0`, or `DROP TRIGGER` + edit + recreate)* -> caught via `data_version` / `schema_version` -> full scan -> `ProjectionGenerationCorrupt`.
     6. *External trigger-bypassing tamper CONCURRENT WITH / IMMEDIATELY AFTER a background `ProjectionWorker` commit* (`P1-1` #1 regression test!) -> caught via `ProjectionWorker` `data_version` commit-chain check -> full scan -> `ProjectionGenerationCorrupt`!
     7. *External trigger-bypassing tamper FOLLOWED BY an additive `Engine::write`* (`P1-1` #2 regression test!) -> caught inside `Engine::write`'s pre-mutation `BEGIN IMMEDIATE` `data_version` check -> watermark invalidated (`None`), NEVER laundered -> next `status()` returns `Err(ProjectionGenerationCorrupt)`!
     8. *External trigger-bypassing tamper OBSERVED ON A `ReaderWorker` (`graph_expand` `GraphSeedV1::Query` / `search_explained`)* (`P1-1` #3 regression test!) -> `ReaderWorker` checks `last_committer` `data_version` -> falls back to full scan -> returns `Err(ProjectionGenerationCorrupt)`!
     9. *Destructive-op / erasure / supersession / custom-trigger invalidation* (`erase_source`, `purge`, `rebuild_projections`, superseding `Engine::write`, `TransitionLifecycle`, custom SQL trigger present) -> invalidates watermark (`provenance_full_scan_count` increments on next `status()`).
     10. *Concurrent-writer / reader-pool generation races* (multi-thread writers + concurrent `status()` / pooled `search_explained()` / `open_readonly` readers) -> zero stale skips, zero deadlocks, zero false corruption, zero missed tamper.
     11. *Stale, missing, or corrupted `_fathomdb_scope_visibility_watermarks` rows* (deleting a watermark row, corrupting `state_nonce` to non-64-hex, negative generation, unexpected extra row) -> fails closed (full scan or `ProjectionGenerationCorrupt`), NEVER silently skips!
     12. *Crash / transaction rollback mid-write* (failing/rolling back a batch before commit, plus confirming `wm` stays `None` when Step 3 returns `Err(corruption())` after Subcase A1) -> watermark does NOT falsely advance; subsequent `status()` stays truthful.
   - **End-to-end reliability & performance tests:**
     - Real-DB E2E test exercising repeated additive writes -> `drain()` -> watermarked `status()` -> `doctor data-plane-integrity` (`DependencyChain` + `all`) -> `check_integrity(full = true)` -> inject real provenance corruption -> prove `status()` fails closed AND `doctor` + `check_integrity(full = true)` report exact findings AND prove watermarked post-write `status()` avoids the full provenance scan (`provenance_full_scan_count` unchanged, measurable latency win vs cold full-scan baseline; full `100k`/`1M` validation in `AGENT_LONG=1` and Slice `65`).
4. **Streaming Day-2 ops tests:**
   - `collect_operator_edge_endpoint_findings`: multi-batch (`> 4,096` edges, plus `write_cursor <= 0` boundary) active + historical superseded-only + cross-scope + dangling endpoint test verifying exact finding parity.
   - `DependencyChain` `sp = 2`/`sp = 3`: full signed `rowid` domain (`i64::MIN`, `-1`, positive), resume at `max_work_units = 1` across `sp = 0 -> 1 -> 2 -> 3`, corrupt dynamic SQLite types, and all existing `slice55_data_plane_integrity` tests 100% green unchanged!
   - `projection_rebuild`: test with both empty and non-empty `_fathomdb_source_dependencies` + `ActiveOnly` / `AllRevisions` batched terminal parity on both node & edge loops + `doctor data-plane-integrity` 0 findings.
   - `data_plane_integrity/streaming.rs` chunk pass: store with `>= 600` vectors (`>= 3` chunks) + `Node + Filterable` attr + empty chunk + corrupt chunk, paused/resumed at `max_work_units = 1, 2, 7, 100, 256, 300`, asserting exact total `checked_count`, **zero duplicated chunk-level findings when pausing at `idx == 0`**, zero skipped empty/corrupt chunks, and exact parity with `--unbounded`.
5. **Full verification gates before code review & landing:**
   - Unfiltered `cargo test -p fathomdb-engine --lib` (default AND `--all-features`)
   - `cargo nextest run` on all modified/affected crates
   - `python3 scripts/check-test-target-coverage.py`
   - `bash scripts/check-low-core-concurrency.sh` (now including `slice50_logical_export_and_rebuild` and `slice40_day2_ops`!)
   - `bash scripts/setup-python-owned.sh --provision` (rebuild checkout `.venv` wheel)
   - `./scripts/agent-lint.sh`
   - `./scripts/agent-verify.sh --tier=fast`
   - `scripts/tests/slice65_managed_connection_owners.py` & `experiments/sdk_registry.py`
   - Independent **`2× pro`** read-only adversarial code review (Reviewer A: Graph Traversal, `graph.expand`, `graph_arm` & EQP; Reviewer B: Gate 1 Ruling #4 Watermarked `status()`, `doctor`/`check_integrity`, Streaming Ops & Races).
