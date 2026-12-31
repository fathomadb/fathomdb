---
title: ADR-0.8.40-high-scale-graph-readiness-and-ops
date: 2026-12-30
target_release: 0.8.40
desc: Ratifies Schema 42 covering active canonical_edges indexes and partial body-bearing edge indexes, drops redundant non-partial scope_{from,to}_id_idx after rewriting all 5 engine-erasure and Inspector query sites into partial-index seeks, replaces depth 2..3 recursive CTE with bounded iterative Rust BFS preserving cte_cap=2500 truthfulness, bounds GraphArm per-arm LIMIT with explicit determinism note, streams check_integrity/projection_rebuild/DPI work units, and adds doctor registered_provenance_integrity before watermarked status() under Gate 1 Ruling #4 test rigor.
blast_radius: src/rust/crates/fathomdb-schema/**; src/rust/crates/fathomdb-engine/src/{erasure,erasure_queue,graph_expand,search/graph_arm,readiness,status,projection_rebuild,data_plane_integrity}.rs; src/inspector/src/graph.rs; dev/design/{retrieval,recovery,migrations}.md; dev/interfaces/contracts/graph-evidence.md
status: accepted
---

# ADR-0.8.40 — High-scale (`100k`/`1M`/`100k`) graph readiness, index hygiene, and streaming ops

**Status:** accepted (HITL Gate 1 `seq-460`, 2026-12-30; Rulings `G1-040-SCHEMA-42` & `G1-040-STATUS-PROVENANCE-WATERMARK`; Slices `10`, `30`, `65`). Amends [`ADR-0.8.39-graph-neighbor-pagination-and-truthfulness.md`](ADR-0.8.39-graph-neighbor-pagination-and-truthfulness.md) (`#113`) and [`ADR-0.8.36-path-a-vector-storage.md`](ADR-0.8.36-path-a-vector-storage.md) (`#105`). Preserves the pre-`1.0` exclusion of Cypher and analytical graph query engines.

## Context

Empirical profiling at `100k` nodes / `1M` bodyless edges / `100k` active 384-d vectors ([`dev/plans/0.8.40/research/spike-s2-100k-1m-scale-profile.md`](../plans/0.8.40/research/spike-s2-100k-1m-scale-profile.md)) identified six scale bottlenecks on Schema `41`:

1. Depth `2..=3` `WITH RECURSIVE` BFS exploded to `10.1 s` on `130k`-edge superhubs while `graph.expand` hit the `10k` work-unit cliff on `25k+` hubs without covering active edge indexes or keyset pushdown.
2. `canonical_edges_scope_{from,to}_id_idx` consumed `26.4 MiB` redundantly alongside the partial active and superseded edge indexes, yet 5 unfiltered endpoint queries (`erasure.rs:1074,1131,1309`, `erasure_queue.rs:535-556`, `src/inspector/src/graph.rs:555-558`) depended on them.
3. `search(use_graph_arm = true)` dropped `LIMIT 64` when `graph_edge_predicates` were present and lacked `INDEXED BY` / `prepare_cached`.
4. `canonical_edges` lacked partial `WHERE body IS NOT NULL` indexes, forcing scans across `1M` bodyless edges during edge-projection probes.
5. `status()` unconditionally re-ran `validate_registered_provenance_integrity` (`1,136 ms` at `100k`/`1M`), while `doctor data-plane-integrity` and `Engine::check_integrity(full = true)` did not yet run that check.
6. `Engine::check_integrity`, `projection_rebuild.rs`, and `data_plane_integrity/streaming.rs:2704` materialized full edge vectors in RAM or charged 1 work unit per 256-row chunk instead of per active slot.

## Decision

### 1. Covering Active Edge Indexes, Partial Body Indexes & 5-Site Rewrite Before Index Drop (Schema `42`)

1. Replace `canonical_edges_scope_{from,to}_active_idx` with covering 4-column partial indexes in Schema `42`:
   - `canonical_edges_scope_from_active_idx ON canonical_edges(scope, from_id, kind, to_id) WHERE superseded_at IS NULL`
   - `canonical_edges_scope_to_active_idx ON canonical_edges(scope, to_id, kind, from_id) WHERE superseded_at IS NULL`
2. Add three partial `WHERE body IS NOT NULL` indexes (`+8 KiB` on `1M` bodyless edges):
   - `canonical_edges_scope_cursor_body_idx ON canonical_edges(scope, write_cursor) WHERE body IS NOT NULL`
   - `canonical_edges_scope_tinvalid_body_idx ON canonical_edges(scope, t_invalid) WHERE body IS NOT NULL AND t_invalid IS NOT NULL`
   - `canonical_edges_write_cursor_body_idx ON canonical_edges(write_cursor) WHERE body IS NOT NULL`
   Pair with `CROSS JOIN` in `pending_edge_projection_probe` (Slice `30`).
3. **Rewrite all 5 unfiltered `canonical_edges` endpoint sites BEFORE dropping `canonical_edges_scope_{from,to}_id_idx` (`-26.4 MiB` net vs. Schema `41`):**
   - `erasure.rs:1074` (`touching` check): 4-arm `EXISTS(... UNION ALL ...)` with explicit `INDEXED BY` over `canonical_edges_scope_{from,to}_{active,sup_kind}_idx`.
   - `erasure.rs:1131` (`edge_cursors` collection): 4-arm disjoint `UNION ALL` with `INDEXED BY` (`from_id != ?2` on `to_id` arms to avoid duplicate self-loop cursors).
   - `erasure.rs:1309` (`DELETE FROM canonical_edges`): **4 targeted `DELETE` statements** inside the existing transaction (`from_id = ?2 AND superseded_at IS NULL`, `from_id = ?2 AND superseded_at IS NOT NULL`, `to_id = ?2 AND from_id != ?2 AND superseded_at IS NULL`, `to_id = ?2 AND from_id != ?2 AND superseded_at IS NOT NULL`) because SQLite forbids `DELETE ... UNION ALL`.
   - `erasure_queue.rs:535-556` (`DeletedLogicalAllAtCut`): same 4-arm disjoint `UNION ALL` with `INDEXED BY` (`from_id != ?2` on `to_id` arms).
   - `src/inspector/src/graph.rs:555-558` (`no_show_inactive == false && resolved_cursor.is_none()`): 2-arm `UNION ALL` over `active_idx` (`superseded_at IS NULL`) and `sup_idx` (`superseded_at IS NOT NULL`).

### 2. Bounded Iterative Rust BFS, `graph.expand` Pushdown & Bounded `GraphArm`

1. Use `UNION ALL` + `CROSS JOIN ... INDEXED BY` on `graph_neighbors` (`d2..3`) and `search_expand`, replacing the `10.1 s` `WITH RECURSIVE` superhub explosion with bounded iterative Rust BFS while preserving `ADR #113` `cte_cap = 2500` truthful `complete` / `truncation_reason` semantics.
2. Add `graph.expand` keyset pushdown + `prepare_cached` over the covering active edge indexes, eliminating the `10k` work-unit cliff on `25k+` hubs.
3. Bound `search(use_graph_arm = true)` with per-arm `LIMIT 64/256` + `INDEXED BY` + `prepare_cached`.
   - **Determinism contract note:** With per-arm `LIMIT` active on high-fanout hubs, each outgoing/incoming arm selects its bounded candidate prefix in `(scope, from_id/to_id, kind, to_id/from_id)` covering-index order before the outer `ORDER BY write_cursor + 0` merge, rather than scanning all `50k` incident edges to find the global earliest `write_cursor`. Output remains strictly deterministic for a given snapshot while preventing unbounded hub scans.

### 3. Streaming Ops & Watermarked `status()` Provenance Skip (Gate 1 Ruling #4)

1. **Add streaming/bounded `registered_provenance_integrity` to `doctor data-plane-integrity` and `Engine::check_integrity(full = true)` FIRST** so full verification never depends on hot-path `status()`.
2. Only after step 1 is wired, gate hot-path `status()` provenance re-scans on `_fathomdb_scope_visibility_watermarks` (`destructive_generation` + `add_generation` + `state_nonce` + trusted engine-write delta), reducing `100k`/`1M` `status()` latency from `1,136 ms` to `~340–390 ms` while falling back immediately on any watermark mismatch or out-of-band tamper.
3. Convert `Engine::check_integrity` and `projection_rebuild.rs` (`RebuildEdgeRow` + batched terminals) to streaming iteration and update `data_plane_integrity/streaming.rs:2704` to charge per-active-slot work units instead of 1 unit per chunk.
4. **Binding Gate 1 Ruling #4 Test Rigor Matrix (Slice `30` & Slice `65`):**
   - **Unit tests (happy path AND failure modes):** clean cache hit on unchanged watermark; out-of-band SQL tamper on `canonical_nodes`, `canonical_edges`, and `_fathomdb_artifact_revisions`; destructive/erasure invalidation; concurrent writers / generation races; stale, missing, or corrupted watermark rows; transaction rollback/crash mid-write.
   - **End-to-end reliability & performance tests:** watermarked `status()` exercised alongside `doctor data-plane-integrity` and `Engine::check_integrity(full = true)`, proving both zero missed corruption and the `~340–390 ms` latency floor at `100k`/`1M` scale.

## Verification

- Pre- AND post-`ANALYZE` `EXPLAIN QUERY PLAN` non-scan tests asserting zero `SCAN canonical_edges` and explicit partial-index seeks for all 4 engine erasure queries (`erasure.rs:1074,1131,1309`, `erasure_queue.rs:535-556`) plus functional active/superseded/self-loop purge tests.
- Real-DB Inspector regression test covering `src/inspector/src/graph.rs:555-558` (`no_show_inactive = false` + `resolved_cursor = None`).
- Slice `30` & Slice `65` `100k`/`1M`/`100k` qualification suite (iterative BFS, `graph.expand` pushdown, bounded `GraphArm`, streaming integrity/rebuild/DPI, and Gate 1 Ruling #4 watermark unit+E2E tests) plus `taskset -c 0,1` 2-core concurrency checks.

## Consequences

- Eliminates `-26.4 MiB` of redundant edge-index overhead while making `100k`/`1M` graph traversal, erasure, integrity checks, and `status()` interactively fast and memory-bounded.
- Preserves FathomDB's bounded retrieval property-graph boundary with zero Cypher or analytical query bloat.
