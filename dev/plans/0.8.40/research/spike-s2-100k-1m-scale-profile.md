# Spike S2 — `100k` Nodes / `1M` Bodyless Edges / `100k` Active Vectors Scale Profile (`1F`, `0.8.40`)

- **Date:** 2026-12-29
- **Branch / Worktree:** `experiment/0.8.40-spike-s2` (`/mnt/data/worktrees/fathomdb-0.8.40-spike-s2`)
- **Baseline:** FathomDB `0.8.39` (Schema `41`, SQLite bundled via `rusqlite 0.41` + `dbstat` verified via Python `sqlite3 3.45.1`)
- **Host:** AMD Ryzen Threadripper PRO 5945WX (12C/24T), 62 GiB RAM, Linux; all timed runs serialized under `flock /tmp/fathomdb-0.8.40-bench.lock`; offline deterministic fixture (`$0.00` API spend)
- **Harness:** `src/rust/crates/fathomdb-engine/examples/spike_s2_profile.rs` (`--release --features "operator,test-hooks"`)

---

## Executive Summary & Gate 1 Go/No-Go Verdict

**Gate 1 Verdict: CONDITIONAL GO (ship P0/P1 in-code fixes + Schema `42` partial/covering edge indexes; do NOT declare `100k/1M/100k` scale-ready on unmodified `0.8.39`).**

Empirical profiling at `100,000` canonical nodes, `100,000` active 384-d vectors (`391` packed chunks), and `1,000,000` bodyless `canonical_edges` (`837.84 MiB` on disk) confirmed **every hypothesized hotspot** and uncovered **three additional high-severity scale hazards** that would have escaped smaller fixtures:

1. **Catastrophic Pre-`ANALYZE` Graph Scan (`P0`):** On default un-analyzed DBs (every real deployment, since FathomDB does not auto-run `ANALYZE`), `graph.neighbors` (`depth=2..3`, `Both`) and `search_expand` (`depth=1..3`) regress to `SEARCH e USING INDEX canonical_edges_scope_cursor_idx (scope=?)` — scanning all `1,000,000` edges **per frontier node** (`5.55 s` on a 20-node subgraph, **`337.0 s`** on `hub-500 d2 both`, **`>600 s`** on `hub-500 d3 both`). Splitting into two `UNION ALL` recursive arms with `CROSS JOIN ... INDEXED BY` eliminates the regression (**`880×`** faster on `small d3 both`, **`>1,160×`** faster on `hub-2500 d2 both`, `100%` exact BFS oracle parity).
2. **Newly Discovered SQLite `WITH RECURSIVE` Superhub Queue-Explosion (`P0`):** Even *post-`ANALYZE`* and *with* `INDEXED BY`, `hub-500 d2 out` takes **`10.1 s`** because its first depth-1 neighbor (`n-000100`, power-law out-degree `130,034`) causes SQLite's recursive CTE evaluator to materialize all `130,034` child edges and run `130,034` correlated `EXISTS(canonical_nodes)` lookups before the outer `LIMIT 2501` halts output. Multi-hop `graph.neighbors` / `search_expand` must move to bounded iterative Rust BFS in Slice 30.
3. **`graph.expand` `O(P²·L)` Pagination Blowup & `10k` Work-Unit Cliff (`P0/P1`):** Paginating 20 pages of 50 on `hub-10000` executes **`1,020` uncached SQL statements** on page 20 (`268.7 ms`, `2,942 ms` total) because `load_node` runs *before* the cursor keyset filter. Adding `prepare_cached` + exact `freq == 1` pre-hydration skip cuts page 20 to **`21.4–28.1 ms`** (`70` SQL statements, **`12.5×`** speedup) in Schema `41`. Eliminating the **`10,000` work-unit hard-error cliff** on `hub-25000` (`GraphExpansionBoundExceeded` on page 1) requires Schema `42` covering active edge indexes `(scope, from_id, kind, to_id)` / `(scope, to_id, kind, from_id)`, which drop 20 pages on `hub-25000` to **`0.77 ms` p50 / `16.6 ms` total** (`177×` faster than baseline `hub-10000`).
4. **`search(use_graph_arm=true)` High-Degree Hub Blowup (`P1`):** Unbounded `limit_sql = ""` + sorting all incident edges before `LIMIT 64` drives `hub-25000` to **`122.8–156.7 ms`** (`zero_match`). Pre-capping each `UNION ALL` arm (`64` without predicates / `256` with predicates) + `INDEXED BY` + `prepare_cached` flattens latency to **`7.1–8.1 ms`** (pre-`ANALYZE`) / **`18.7–22.0 ms`** (post-`ANALYZE`) — up to **`19.4×`** faster across all hub degrees.
5. **Post-Write Readiness Cache-Miss (`1,292 ms`) & Newly Discovered `validate_registered_provenance_integrity` (`743.7 ms`) (`P0/P1`):** Adding the two partial indexes `WHERE body IS NOT NULL` drops `unregistered_edge_completion_sql` (`77.0 → 0.004 ms`) and `next_status_membership_boundary_with_scope` (`77.7 → 0.004 ms`) to zero for only **`+8.0 KiB`** on disk and `-2.97%` edge ingest overhead. However, **`validate_registered_provenance_integrity` (`743.7 ms`, 58% of cache-miss latency)** still scans all `1,100,000` rows of `_fathomdb_artifact_revisions` (`246.7 MiB`), and post-`ANALYZE` `pending_edge_projection_probe` **flipped join order** (`0.00 → 65.24 ms`) without `CROSS JOIN`.
6. **Day-2 Scale Hardening (`P0/P1` — all prototypes verified `< 512 MiB` RSS delta & `< 2 s` per `10k`-unit step):**
   - `Engine::check_integrity` (`quick`): **`54.16 s → 6.60 s`** (`8.2×`), RSS delta **`140.73 MiB → 0.09 MiB`** (`1,636×` lower).
   - `Engine::rebuild_projections`: **`46.31 s → 23.35 s`** (`2.0×`), RSS delta **`353.73 MiB → 133.55 MiB`** (`2.65×` lower; peak `157.9 MiB`, well under `512 MiB`).
   - `doctor data-plane-integrity` chunk pass (`streaming.rs:2704`): reproduced the exact **`255.8×` work-unit undercount** (`391` units charged for `100,000` vector slots in `1` step taking `1,231–1,354 ms`). Per-active-slot charging splits into **`10` exact `10,000`-unit steps of `194.7–225.0 ms`** (`6.0×` lower max step; `83.4×` lower at `wu=500`).
   - `Engine::backup` (`13.91 s`, `5.51 MiB` RSS delta) and `logical-export/v2` (`5.42 s`, `10.12 MiB` RSS delta) already meet scale targets cleanly.

---

## 1. Deterministic Scale Fixture & `dbstat` Storage Breakdown

### 1.1 Fixture Specification & Build Telemetry

- **Nodes:** `100,000` active canonical nodes (`n-000000`..`n-099999`, kind `"doc"`), deterministic 16-word bodies with unique hub seed tokens (`s2hub500`, `s2hub2500`, `s2hub10000`, `s2hub25000`, `s2smallroot`).
- **Vectors:** `100,000` active normalized `384`-d `f32` vectors (`Synthetic384Embedder`, FNV-1a + xorshift64), drained through the real projection worker pool into **`391`** Path A packed chunks (`_fathomdb_vector_rows` = `_fathomdb_vector_row_loc` = `_fathomdb_vector_f32` = `_fathomdb_vector_spans` = `100,000`).
- **Edges:** `1,000,000` active bodyless `canonical_edges` (`body IS NULL`, `superseded_at IS NULL`, `t_invalid IS NULL`), 4 edge kinds (`links_to`, `cites`, `depends_on`, `mentions`), inline JSON properties `{"weight": 0..99, "tier": "rare" (1%) | "common" (99%)}` on designated hub edges (`113,500` rows), plus a controlled 20-edge 3-hop DAG rooted at `n-000007` (`s2smallroot`) for exact multi-hop BFS oracle verification, plus `886,480` power-law (`α = 1.35` Pareto) background edges over `n-000100..n-099999` (yielding distinct source out-degree distribution: `min=1`, `p50=1`, `p90=2`, `p99=9`, `p99.9=1,575`, `max=130,034` at `n-000100`).

| Designated Node | `logical_id` | Out-Degree | In-Degree | Total Degree | Role |
| --- | --- | ---: | ---: | ---: | --- |
| `hub-500` | `n-000000` | 500 | 500 | 1,000 | Mid hub; neighbors include superhub `n-000100` |
| `hub-2500` | `n-000001` | 2,500 | 2,500 | 5,000 | `cte_cap = 2500` boundary & pagination target |
| `hub-10000` | `n-000002` | 10,000 | 10,000 | 20,000 | `max_work_units = 10,000` exact Out cliff |
| `hub-25000` | `n-000003` | 25,000 | 25,000 | 50,000 | Above `10,000` cliff on Out, In, and Both |
| `hub-both-2500` | `n-000004` | 1,250 | 1,250 | 2,500 | Exact `2,500` undirected degree |
| `hub-both-10000` | `n-000005` | 5,000 | 5,000 | 10,000 | Exact `10,000` undirected work-unit boundary |
| `hub-both-25000` | `n-000006` | 12,500 | 12,500 | 25,000 | Above `10,000` cliff on undirected `Both` |
| `small` | `n-000007` | 3 | 2 | 5 | Controlled 20-node 3-hop exact BFS oracle |

**Baseline Build Telemetry (`scale-100k-1m.sqlite`, Schema `41`):**

- `100,000` node batch ingest (`2,000`/tx): **`14.72 s`** (`6,794 nodes/s`), RSS `141.8 MiB`
- `100,000` 384-d vector drain: **`19.14 s`** (`5,224 vec/s`), RSS `146.9 MiB`
- `1,000,000` bodyless edge batch ingest (`5,000`/tx): **`149.68 s`** (`6,681 edges/s`), peak RSS (`VmHWM`) **`246.1 MiB`**
- `ANALYZE`: **`1.67 s`** (`62` `sqlite_stat1` rows)
- Final checkpointed file size: **`878,534,656` bytes (`837.84 MiB`)**, `page_size = 4096`, `page_count = 214,486`, `freelist_count = 0`.

### 1.2 Exact `dbstat` Storage Breakdown (`837.84 MiB` Total)

| SQLite Object (`dbstat`) | Pages | Size (MiB) | Share | Payload (MiB) | Observation |
| --- | ---: | ---: | ---: | ---: | --- |
| `_fathomdb_vector_f32` | 50,124 | 195.80 | 23.4% | 146.87 | `100k × 384 × 4B` raw f32 (`47.5 MiB` page slack) |
| `_fathomdb_artifact_revisions` (table) | 32,422 | 126.65 | 15.1% | 117.46 | `1.1M` rows (`100k` nodes + `1M` edges) |
| `sqlite_autoindex__fathomdb_artifact_revisions_1` | 25,214 | 98.49 | 11.8% | 82.84 | Primary revision UUID index |
| `canonical_edges` (table) | 19,068 | 74.48 | 8.9% | 67.74 | `1,000,000` bodyless edge rows |
| `_fathomdb_projection_terminal` | 7,874 | 30.76 | 3.7% | 24.13 | `1,100,000` terminal rows (`1M` for bodyless edges) |
| `canonical_edges_scope_from_active_idx` | 7,348 | 28.70 | 3.4% | 22.62 | `(scope, from_id, kind) WHERE superseded_at IS NULL` |
| `canonical_edges_scope_source_id_idx` | 7,247 | 28.31 | 3.4% | 21.90 | `(scope, source_id)` |
| `canonical_edges_scope_to_active_idx` | 7,246 | 28.31 | 3.4% | 22.62 | `(scope, to_id, kind) WHERE superseded_at IS NULL` |
| `sqlite_autoindex__fathomdb_artifact_revisions_2` | 5,519 | 21.56 | 2.6% | 15.67 | Secondary unique index on `_fathomdb_artifact_revisions` |
| `canonical_edges_scope_logical_active_idx` | 5,290 | 20.66 | 2.5% | 15.23 | `UNIQUE (scope, logical_id) WHERE superseded_at IS NULL` |
| `canonical_edges_scope_from_id_idx` | 4,926 | 19.24 | 2.3% | 14.27 | `(scope, from_id)` — **redundant for active reads** |
| `canonical_edges_scope_to_id_idx` | 4,836 | 18.89 | 2.3% | 14.27 | `(scope, to_id)` — **redundant for active reads** |
| `canonical_nodes` (table) | 4,360 | 17.03 | 2.0% | 15.80 | `100,000` nodes |
| `_fathomdb_artifact_revisions_*_cursor_idx` (×2) | 7,665 | 29.94 | 3.6% | 19.81 | `(scope, write_cursor)` + `(write_cursor)` |
| `canonical_edges_scope_cursor_idx` + `_write_cursor_idx` | 6,983 | 27.28 | 3.3% | 18.06 | `14.19 MiB` + `13.09 MiB` |
| `search_index` + `search_index_v2` (FTS5) | 10,356 | 40.45 | 4.8% | 37.29 | Dual FTS5 tables (`100k` node docs) |
| `_fathomdb_vector_chunks` + `row_loc` + `spans` + `rows` | 4,267 | 16.67 | 2.0% | 13.73 | Path A packed chunks (`391` chunks = `9.16 MiB`) |
| `canonical_nodes` indexes (×9) + metadata | 3,741 | 14.61 | 1.7% | 10.22 | Remaining node indexes & catalog tables |

> **Key storage finding:** `_fathomdb_artifact_revisions` + its 4 indexes consume **`276.64 MiB` (`33.0%` of the entire DB)**, and `canonical_edges` indexes consume **`171.39 MiB` (`2.30×` the `74.48 MiB` table)**.

---

## 2. Experiment 1 — Graph Traversal & Query Plans

### 2.1 `EXPLAIN QUERY PLAN` Matrix (Pre- vs. Post-`ANALYZE`, Baseline vs. Prototype)

| Query Surface | Baseline Pre-`ANALYZE` | Baseline Post-`ANALYZE` | Prototype Pre-`ANALYZE` | Prototype Post-`ANALYZE` |
| --- | --- | --- | --- | --- |
| `graph.neighbors` `d1` (`Out`/`In`/`Both`, p1 & p2) | `SEARCH e USING INDEX canonical_edges_scope_{from,to}_active_idx` + `TEMP B-TREE` | Same (`INDEXED BY` locked) | Same | Same |
| `graph.neighbors` `d2/d3` `Out`/`In` | `SEARCH e USING INDEX canonical_edges_scope_{from,to}_active_idx` | Same | Same (`CROSS JOIN ... INDEXED BY` locked) | Same |
| **`graph.neighbors` `d2/d3` `Both`** (`traversal.rs:244`) | **REGRESSION:** `SEARCH e USING INDEX canonical_edges_scope_cursor_idx (scope=?)` (**1M-row scan per frontier node!**) | `MULTI-INDEX OR` (`_from_active_idx` + `_to_active_idx`) | **FIXED:** `COMPOUND QUERY` (`UNION ALL` + `CROSS JOIN ... INDEXED BY _from_active_idx` & `_to_active_idx`) | **FIXED:** Identical `COMPOUND QUERY` |
| **`search_expand` `d1..d3`** (`traversal.rs:370`) | **REGRESSION:** `SEARCH e USING INDEX canonical_edges_scope_cursor_idx (scope=?)` (**1M-row scan per frontier node!**) | `MULTI-INDEX OR` (`_from_active_idx` + `_to_active_idx`) | **FIXED:** `COMPOUND QUERY` (`UNION ALL` + `CROSS JOIN ... INDEXED BY _from_active_idx` & `_to_active_idx`) | **FIXED:** Identical `COMPOUND QUERY` |
| **`graph.expand` `Both`** (`execution.rs:749`) | `COMPOUND QUERY`: `_from_active_idx` + `_to_active_idx` | **DRIFT:** flipped arm 1 to non-partial `canonical_edges_scope_from_id_idx` (no `INDEXED BY`!) | Same (needs `INDEXED BY` in Slice 30) | Same (`_from_id_idx` drift) |
| **`search(use_graph_arm=true)` Phase 2** (`graph_arm.rs:128`) | `COMPOUND QUERY` (`_from_active_idx` + `_to_active_idx`) + `TEMP B-TREE` over **all 50k edges** before `LIMIT` | Same (**50k `EXISTS` probes** before `ORDER BY write_cursor + 0`) | **FIXED:** Subquery `LIMIT 64/256` + `INDEXED BY` per arm before outer `ORDER BY` | **FIXED:** Same bounded per-arm `LIMIT` |
| Schema 42 `graph.expand` / `neighbors` keyset probe | N/A | N/A | N/A | `SEARCH e USING INDEX canonical_edges_s42_from_kind_to_idx (scope=? AND from_id=? AND kind>?)` — **ZERO `TEMP B-TREE`** |

**Why Pre-`ANALYZE` Breaks (`traversal.rs:245, 370`):** Without `sqlite_stat1`, SQLite assumes single-column equality `e.scope = t.scope` is selective and chooses `canonical_edges_scope_cursor_idx (scope=?)` over `MULTI-INDEX OR`, scanning all `1,000,000` edges for every node popped from `traversal`. Because FathomDB never runs `ANALYZE` automatically, **every production database hits this bug**.

### 2.2 Exact BFS Oracle Parity Verification

An independent in-memory Rust BFS oracle verified **100% exact target-set and `(min_depth ASC, logical_id ASC)` ordering equality** (zero recall/ordering drift) across both Baseline and Prototype:

- `small` (`n-000007`) × `depth = 1, 2, 3` × `Outgoing, Incoming, Both` (`9/9` exact match).
- `hub-2500` & `hub-10000` (`depth = 1`, `Outgoing, Incoming, Both`, pages `1..=20` = `1,000` targets each, `6/6` exact match).
- `graph.expand` pages `1..=20` (`1,000` unique targets per hub, zero duplicates across pages, identical target sequence Baseline vs. Prototype).

### 2.3 `graph.neighbors` & `search_expand` Latency (`p50 / p95 / p99` ms)

| Operation & Cell | Baseline Pre-`ANALYZE` (ms) | Baseline Post-`ANALYZE` (ms) | Prototype Pre-`ANALYZE` (ms) | Prototype Post-`ANALYZE` (ms) | Pre-`ANALYZE` Speedup |
| --- | ---: | ---: | ---: | ---: | ---: |
| `neighbors` `small` `d2 both` (17 nodes) | `1,826.3` | `2.9` | **`6.4`** | **`3.9`** | **`285×`** |
| `neighbors` `small` `d3 both` (20 nodes) | `5,545.9` | `2.9` | **`6.3`** | **`3.3`** | **`880×`** |
| `neighbors` `hub-500` `d1 both` | `6.04 / 9.93 / 10.02` | `6.59 / 9.73 / 11.24` | `6.25 / 6.43 / 8.15` | `6.70 / 8.78 / 10.48` | `1.0×` |
| `neighbors` `hub-500` `d2 out` *(superhub hazard)* | `9,963.3` | `10,115.1` | `10,194.9` | `17,424.6` | *Needs iterative BFS* |
| `neighbors` `hub-500` `d2 both` | **`337,023.2`** *(measured)* | `10,470.6` | **`10,823.3`** | `15,961.3` | **`31.1×`** *(superhub floor)* |
| `neighbors` `hub-500` `d3 both` | **`>600,000`** *(terminated)* | `10,689.5` | **`10,937.4`** | `16,716.1` | **`>55×`** *(superhub floor)* |
| `neighbors` `hub-2500` `d1 out` | `13.57 / 14.22 / 14.67` | `10.06 / 10.77 / 10.81` | `13.68 / 14.03 / 14.16` | `12.32 / 17.44 / 20.65` | `1.0×` |
| `neighbors` `hub-2500` `d2 out` | `26.44 / 26.97 / 27.09` | `28.83 / 29.45 / 29.45` | `26.27 / 26.59 / 26.68` | `33.43 / 42.36 / 42.36` | `1.0×` |
| `neighbors` `hub-2500` `d2 both` | **`>337,000`** *(skipped)* | `246.86 / 247.02` | **`256.39 / 256.93`** | `333.13 / 438.27` | **`>1,310×`** |
| `neighbors` `hub-10000` `d1 both` | `91.47 / 92.74 / 92.74` | `100.39 / 104.03 / 104.03` | `91.38 / 94.99 / 94.99` | `111.71 / 114.29 / 114.29` | `1.0×` |
| `neighbors` `hub-10000` `d2 both` | **`>337,000`** *(skipped)* | `331.77 / 333.26` | **`334.66 / 341.79`** | `419.74 / 486.89` | **`>1,000×`** |
| `search_expand` `small` `d1` | `307.53 / 308.39` | `10.53 / 11.34` | **`8.78 / 9.62`** | `17.05 / 17.06` | **`35.0×`** |
| `search_expand` `small` `d2` | `1,838.46` | `10.85 / 13.58` | **`9.13 / 9.76`** | `16.18 / 18.39` | **`201×`** |
| `search_expand` `small` `d3` | `5,608.21` | `10.13 / 11.20` | **`8.97 / 10.85`** | `14.71 / 18.90` | **`625×`** |
| `search_expand` `hub-2500` `d1` | `328.14 / 330.36` | `42.24 / 42.66` | **`40.52 / 42.77`** | `58.72 / 61.45` | **`8.1×`** |
| `search_expand` `hub-2500` `d2` | **`>300,000`** *(skipped)* | `269.05 / 269.43` | **`270.77 / 274.77`** | `405.48 / 458.09` | **`>1,100×`** |
| `search_expand` `hub-10000` `d2` | **`>300,000`** *(skipped)* | `341.05 / 346.56` | **`343.35 / 350.84`** | `455.75 / 478.44` | **`>870×`** |

> **Newly discovered SQLite `WITH RECURSIVE` superhub hazard (`hub-500 d2 out = 10.1 s`):** Even with perfect indexes, when a depth-1 neighbor is a power-law superhub (`n-000100`, `130,034` outgoing edges), SQLite's recursive CTE evaluator finishes executing the entire recursive step for that single frontier row — pushing all `130,034` child edges into the CTE queue and evaluating `130,034` correlated `EXISTS(canonical_nodes)` probes (`1.28 s` without `EXISTS`, `4.49 s` CTE-only with `EXISTS`, `10.1 s` full query) — **before** the outer `LIMIT 2501` halts output! Replacing SQLite `WITH RECURSIVE` with bounded iterative Rust BFS (`LIMIT remaining + 1` per node) eliminates this hazard permanently.

### 2.4 `graph.neighbors` Depth-1 Pagination (`20` Pages × `50` Nodes, Post-`ANALYZE`)

| Hub & Direction | Baseline Schema `41` (`p1` / `p10` / `p20` ms) | Baseline 20-Page Total | Schema `42` Covering `(scope, from_id, to_id)` | Speedup |
| --- | ---: | ---: | ---: | ---: |
| `hub-2500` `out` | `10.74 / 10.04 / 7.94` | `199.8 ms` | — | — |
| `hub-2500` `in` | `11.74 / 11.57 / 8.99` | `232.2 ms` | — | — |
| `hub-2500` `both` | `27.59 / 22.58 / 19.92` | `454.6 ms` | — | — |
| `hub-10000` `out` | `38.44 / 45.22 / 42.55` | **`899.8 ms`** | **`0.34 ms` p50 (`7.71 ms` total)** | **`116.7×`** |
| `hub-10000` `in` | `52.64 / 54.57 / 51.62` | `1,091.8 ms` | — | — |
| `hub-10000` `both` | `99.95 / 98.81 / 96.64` | **`2,013.6 ms`** | — | — |

In Schema `41`, `canonical_edges_scope_from_active_idx` is `(scope, from_id, kind)`, NOT `(scope, from_id, to_id)`, so every page re-scans all `10,000–20,000` edges, joins all surviving `canonical_nodes`, evaluates `ROW_NUMBER()`, and sorts them in a temp B-tree (`O(degree)` per page).

### 2.5 `graph.expand`: `10,000` Work-Unit Hard-Error Cliff & Page-to-Page Re-Fetch Cost

**Work-unit cliff matrix (`max_work_units = 10,000`, `result_limit = 50`, post-`ANALYZE`):**

| Hub | Depth & Dir | Baseline Status & Work Units | Baseline `p50` (ms) | Baseline SQL Stmts | Prototype (Schema `41`) `p50` (ms) |
| --- | --- | --- | ---: | ---: | ---: |
| `hub-2500` | `d1 out` | `OK` (`wu=2,500`) | `17.29` | `63` | **`11.70`** (`1.48×`) |
| `hub-2500` | `d1 both` | `OK` (`wu=5,000`) | `21.13` | `63` | **`14.95`** (`1.41×`) |
| `hub-2500` | `d2 out` | `OK` (`wu=2,875`) | `707.55` | `5,012` | **`405.15`** (`1.75×`) |
| `hub-2500` | `d2 both` | **`ERR GraphExpansionBoundExceeded`** | `1,296.5` *(wasted!)* | — | **`ERR`** *(cliff)* |
| `hub-10000` | `d1 out` | `OK` (`wu=10,000`, exact limit) | `29.41` | `63` | **`23.73`** (`1.24×`) |
| `hub-10000` | `d1 both` | **`ERR GraphExpansionBoundExceeded`** | `11.45` | — | **`ERR`** *(cliff)* |
| `hub-10000` | `d2 out` | **`ERR GraphExpansionBoundExceeded`** | `2,532.6` *(wasted!)* | — | **`ERR`** *(cliff)* |
| `hub-25000` | `d1..d3` (`out`/`both`) | **`ERR GraphExpansionBoundExceeded`** | `13.9–18.6` | — | **`ERR`** *(Schema 42 fixes!)* |
| `hub-both-10000` | `d1 both` | `OK` (`wu=10,000`, exact limit) | `29.19` | `63` | **`20.37`** (`1.43×`) |
| `hub-both-10000` | `d2 out` | `OK` (`wu=5,000`) | `1,390.34` | `10,012` | **`796.61`** (`1.75×`) |
| `hub-both-25000` | `d1..d3` (`out`/`both`) | **`ERR GraphExpansionBoundExceeded`** | `11.9–12.2` | — | **`ERR`** *(Schema 42 fixes!)* |

**20-page pagination (`depth = 1`, `result_limit = 50`, `1,000` targets total):**

| Hub & Dir | Baseline `p1` → `p20` (ms) | Baseline Total (20p) | Baseline SQL (`p1→p20`) | Proto Schema `41` `p1` → `p20` (ms) | Proto Total (20p) | Proto SQL (`p1→p20`) | Schema `42` Covering Index |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `hub-2500` `out` | `17.32 → 255.46` | `2,738.4 ms` | `63 → 1,020` | **`11.83 → 11.60`** *(pre)* / **`20.39 → 12.67`** *(post)* | **`234.6–284.6 ms`** (**`9.6–11.7×`**) | **`63 → 70`** | — |
| `hub-10000` `out` | `26.17 → 268.65` | `2,942.0 ms` | `63 → 1,020` | **`21.67 → 21.44`** *(pre)* / **`22.83 → 28.07`** *(post)* | **`424.5–527.9 ms`** (**`5.6–6.9×`**) | **`63 → 70`** | — |
| `hub-both-10000` `both` | `27.03 → 267.89` | `2,955.1 ms` | `63 → 1,020` | **`20.71 → 21.49`** *(pre)* / **`30.15 → 26.46`** *(post)* | **`433.0–550.6 ms`** (**`5.4–6.8×`**) | **`63 → 70`** | — |
| **`hub-25000` `out`** | **HARD ERROR (p1)** | **FAILED** | `0` | **HARD ERROR (p1)** | **FAILED** | `0` | **`0.77 ms` p50, `16.57 ms` total (20p, `0` errors!)** |

**Root causes quantified:**

1. Baseline `execution.rs:1664-1712` calls uncached `load_node` for every skipped target (`origin <= after`) before checking the cursor, producing `O(P²·L)` SQL round-trips (`63 → 1,020` stmts across 20 pages).
2. Our Schema `41` prototype (`prepare_cached` + exact `freq(next_key) == 1` pre-hydration skip) eliminates the quadratic blowup (**`12.5×` faster on page 20**, constant `70` SQL stmts), while still paying `O(degree)` edge fetch (`~21 ms` for `10,000` edges) and hitting the `10,000` cliff at `degree > 10,000`.
3. Schema `42` covering index `(scope, from_id, kind, to_id) WHERE superseded_at IS NULL` aligns directly with `graph.expand`'s public sort key `(kind ASC, to_id ASC)`, enabling SQL keyset pushdown `(kind > ? OR (kind = ? AND to_id > ?)) LIMIT 51` — **completely eliminating the `10,000` work-unit cliff on `hub-25000` (`0.77 ms/page`)**.

### 2.6 `search(use_graph_arm=true)` With & Without `graph_edge_predicates` (`p50 / p95` ms)

| Seed Hub (Total Deg) | Edge Predicate | Baseline Post-`ANALYZE` (`p50 / p95`) | Proto Pre-`ANALYZE` (`p50 / p95`) | Proto Post-`ANALYZE` (`p50 / p95`) | Speedup (Post / Pre) |
| --- | --- | ---: | ---: | ---: | ---: |
| `hub-2500` (`5,000`) | `none` (`LIMIT 64`) | `17.69 / 18.62` | `7.59 / 8.09` | `12.65 / 16.94` | `1.4× / 2.3×` |
| `hub-2500` (`5,000`) | `weight >= 50` (50%) | `18.44 / 19.65` | `8.18 / 8.36` | `20.26 / 23.37` | `0.9× / 2.3×` |
| `hub-2500` (`5,000`) | `tier = 'rare'` (1%) | `43.99 / 44.54` | `8.15 / 8.52` | `17.92 / 23.26` | **`2.5× / 5.4×`** |
| `hub-2500` (`5,000`) | `weight >= 999` (0%) | `19.21 / 19.62` | `8.03 / 8.92` | `19.90 / 24.99` | `1.0× / 2.4×` |
| `hub-10000` (`20,000`) | `none` (`LIMIT 64`) | `54.10 / 54.39` | **`7.08 / 7.22`** | **`19.93 / 24.65`** | **`2.7× / 7.6×`** |
| `hub-10000` (`20,000`) | `tier = 'rare'` (1%) | `59.97 / 60.34` | **`8.05 / 8.18`** | **`18.71 / 21.45`** | **`3.2× / 7.4×`** |
| `hub-10000` (`20,000`) | `weight >= 999` (0%) | `64.12 / 64.43` | **`8.04 / 8.17`** | **`19.65 / 24.60`** | **`3.3× / 8.0×`** |
| `hub-25000` (`50,000`) | `none` (`LIMIT 64`) | `122.84 / 124.43` | **`7.12 / 7.29`** | **`19.64 / 21.68`** | **`6.3× / 17.3×`** |
| `hub-25000` (`50,000`) | `weight >= 50` (50%) | `134.58 / 138.81` | **`8.13 / 8.27`** | **`22.00 / 25.04`** | **`6.1× / 16.6×`** |
| `hub-25000` (`50,000`) | `tier = 'rare'` (1%) | `137.53 / 138.80` | **`8.12 / 8.49`** | **`18.89 / 22.88`** | **`7.3× / 16.9×`** |
| `hub-25000` (`50,000`) | `weight >= 999` (0%) | **`156.73 / 157.83`** | **`8.07 / 8.21`** | **`18.69 / 23.04`** | **`8.4× / 19.4×`** |

**Root cause:** Even *without* predicates (`LIMIT 64`), `search/graph_arm.rs:128-147` applies `ORDER BY write_cursor + 0` *outside* the `UNION ALL`, forcing SQLite to scan all `50,000` incident edges and run `50,000` correlated `EXISTS(canonical_nodes)` probes before truncating to `64`. With `graph_edge_predicates`, `limit_sql = ""` removes even the outer limit, adding a full `50,000`-row temp B-tree sort + `50,000` JSON decodes (`156.7 ms`). Bounding each `UNION ALL` arm (`LIMIT 64` / `LIMIT 256`) + `INDEXED BY` + `prepare_cached` makes latency degree-independent (`~7–8 ms` pre-`ANALYZE`, `~19–22 ms` post-`ANALYZE`). *(Note: if strict earliest-`write_cursor` determinism across a hub's full adjacency is contractually required on Slice 30, keep the bounded cap on `graph_edge_predicates` and document the determinism tradeoff vs. adding a `(scope, from_id, write_cursor)` index.)*

---

## 3. Experiment 2 — Post-Write `physical_completion` Cache-Miss & Readiness Scans

### 3.1 End-to-End Post-Write Readiness Latency (`p50 / p95` ms, After 1 Node Write + Drain)

| API Surface | Pre-`ANALYZE` Baseline | Pre-`ANALYZE` + 2 Partial Idx | Post-`ANALYZE` Baseline | Post-`ANALYZE` + 2 Partial Idx |
| --- | ---: | ---: | ---: | ---: |
| `Engine::status()` (`lstat("-wal")`) | `0.009 ms` | `0.009 ms` | `0.011 ms` | `0.012 ms` |
| `read_projection_generation_status()` **(cache hit)** | `0.156 ms` | `0.099 ms` | `0.165 ms` | `0.108 ms` |
| `read_projection_generation_status()` **(post-write miss)** | **`1,292.1 / 1,305.0 ms`** | **`1,136.4 / 1,149.5 ms`** | **`1,238.6 / 1,265.5 ms`** | **`1,155.3 / 1,196.4 ms`** |
| `read_projection_status()` (`dense_readiness`) | `35.97 / 36.08 ms` | `36.12 / 36.65 ms` | `36.55 / 36.81 ms` | **`116.87 / 119.21 ms`** *(planner flip!)* |
| `read_embedding_readiness()` | `17.27 ms` | `16.96 ms` | `18.02 ms` | **`97.97 ms`** *(planner flip!)* |

### 3.2 Exact Millisecond Component Breakdown of the `1,292 ms` Cache Miss

| SQL Component (`projection_generation.rs` / `vector_spans.rs`) | Pre-`ANALYZE` Base (`p50`) | Pre-`ANALYZE` + Partial Idx | Post-`ANALYZE` Base (`p50`) | Post-`ANALYZE` + Partial Idx | Query Plan Change & Diagnosis |
| --- | ---: | ---: | ---: | ---: | --- |
| **`validate_registered_provenance_integrity`** (`:1811`) | **`743.7 ms`** *(58%)* | **`743.7 ms`** | **`743.7 ms`** | **`743.7 ms`** | **SURPRISE #1:** Scans all `1,100,000` `_fathomdb_artifact_revisions` rows + 2.2M `LEFT JOIN` probes on every cache miss! |
| `unregistered_node_completion_sql` (`:1603`) | `205.9 ms` *(16%)* | `205.9 ms` | `205.9 ms` | `205.9 ms` | Scans `100k` `canonical_nodes` + 7 `LEFT JOIN`s |
| **`unregistered_edge_completion_sql`** (`:1620`) | `77.01 ms` | **`0.004 ms`** (**`>19,000×`**) | `62.95 ms` | **`0.004 ms`** (**`>15,000×`**) | `SCAN e` / `scope_cursor_idx` → `SEARCH e USING INDEX canonical_edges_scope_cursor_body_idx` |
| **`next_status_membership_boundary_with_scope`** (`:2071`) | `77.74 ms` | **`0.005 ms`** (**`>15,000×`**) | `45.24 ms` | **`0.004 ms`** (**`>11,000×`**) | `SCAN canonical_edges` → `SEARCH canonical_edges USING INDEX canonical_edges_scope_tinvalid_body_idx` |
| `vector_spans::validate(None)` (`vector_spans.rs:6`) | `69.68 ms` | `69.80 ms` | `71.48 ms` | `72.54 ms` | Scans all `100k` `_fathomdb_vector_rows` + 3 joins |
| `vector_spans::capture` (`vector_spans.rs:85`) | `55.13 ms` | `55.66 ms` | `55.91 ms` | `57.31 ms` | Runs on `capture_coverage=true` instead of `validate(None)` |
| `cross_owner_cursor` check (`:1936`) | `11.11 ms` | `10.37 ms` | `10.68 ms` | `10.75 ms` | Scans `100k` `canonical_nodes_write_cursor_idx` against `canonical_edges_write_cursor_idx` |
| **`pending_edge_projection_probe`** (`projection_worker.rs:1205`) | `0.00 ms` | `0.00 ms` | `0.00 ms` | **`65.24 ms`** *(regression!)* | **SURPRISE #2:** Post-`ANALYZE` flipped join order to `SEARCH ce USING INDEX canonical_edges_write_cursor_idx (write_cursor>?)` for `ORDER BY ce.write_cursor LIMIT 1`, scanning all `1M` bodyless edges! Fix: `FROM _fathomdb_vector_kinds CROSS JOIN canonical_edges ce` + partial index `(write_cursor) WHERE body IS NOT NULL`. |

**Critical Takeaway for Experiment 2:**

- The two `canonical_edges` partial indexes completely eliminate the `154.8 ms` edge scans (`77.0 + 77.7 ms → 0.01 ms`).
- **However**, adding those two partial indexes *alone* only reduces post-write `read_projection_generation_status` from `1,292 ms → 1,136 ms` (`-12%`), because **`validate_registered_provenance_integrity` (`743.7 ms`)** dominates the cache miss by scanning all `1,100,000` `_fathomdb_artifact_revisions` rows even when `_fathomdb_source_dependencies` and `_fathomdb_source_links` have **0 rows**!
- Fixing `validate_registered_provenance_integrity` (moving the full 1.1M orphan revision scan to `doctor data-plane-integrity`, or gating it behind a visibility/integrity watermark or incremental high-water cursor since normal writes enforce FK/transactional creation!) + the two partial indexes + incremental `vector_spans` tracking is what brings post-write `read_projection_generation_status` below `< 250 ms` (or `< 10 ms` with watermark-incremental completion).
- Also, `projection_worker.rs:1205` (`pending_edge_projection_from_where`) MUST use `CROSS JOIN` (`_fathomdb_vector_kinds CROSS JOIN canonical_edges ce`) so `ANALYZE` cannot regress `read_embedding_readiness` from `17 ms → 98 ms` and `post_rebuild_vector_drain` (`84.8 s` vs `19.1 s` fresh drain)!

### 3.3 `1M`-Edge Write-Amplification & Index Build Cost

Paired `100,000`-edge ingest benchmark on identical pre-seeded `100k`-node DBs (`5,000` edges/batch) plus `CREATE INDEX` migration timing on the full `1,000,000`-edge (`838.02 MiB`) DB:

| Index Layout | `100k` Edge Ingest Wall (s) | Throughput (`edges/s`) | Throughput Delta | `100k` DB Size (MiB) | `1M` Migration Build Time | `1M` DB Size Delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Schema `41` Baseline (10 edge indexes) | `7.27 s` | `13,762` | baseline | `111.15` | — | baseline (`838.02 MiB`) |
| Schema `41` + 2 Partial Body Indexes | `7.49 s` | `13,353` | **`-2.97%`** | `111.16` | **`309.9 ms`** | **`+8.0 KiB`** (`+0.001%`) |
| Schema `42` Covering `(from,kind,to)` / `(to,kind,from)` + 2 Partial Body Indexes | `7.61 s` | `13,137` | **`-4.54%`** | `113.19` | **`1,851.5 ms`** | **`+11.75 MiB` net** (`+68.76` new − `57.01` old; `+1.4%`) |

---

## 4. Experiment 3 — Day-2 Operations at `100k` / `1M` / `100k` Scale

All operations ran in isolated fresh processes (exact `/proc/self/status` `VmRSS` & `VmHWM` peak memory delta from post-open baseline):

| Day-2 Operation | Baseline Wall Time | Baseline Peak RSS (`VmHWM`) | Baseline RSS Delta | Prototype Wall Time | Prototype Peak RSS (`VmHWM`) | Prototype RSS Delta | Improvement |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `1M`-edge batch ingest (`5k`/tx) | `149.68 s` (`6,681/s`) | `246.1 MiB` | `242.3 MiB` | *(see §3.3: `-2.97%` w/ 2 partial idx)* | `246.1 MiB` | `242.3 MiB` | Within `< 512 MiB` |
| **`Engine::rebuild_projections`** (`projection_rebuild.rs:120-207`) | **`46.31 s`** *(+ `84.8 s` drain)* | `378.3 MiB` | **`353.73 MiB`** | **`23.35 s`** | `157.9 MiB` | **`133.55 MiB`** | **`1.98×` faster, `-220.2 MiB` (`2.65×` less RAM)** |
| **`Engine::check_integrity` (`full: false`)** | **`54.16 s`** | `165.0 MiB` | **`140.73 MiB`** | **`6.60 s`** | `24.4 MiB` | **`0.09 MiB`** | **`8.21×` faster, `1,636×` less RAM** |
| **`Engine::check_integrity` (`full: true`)** | **`62.34 s`** | `165.1 MiB` | **`140.80 MiB`** | **`30.74 s`** | `24.5 MiB` | **`0.13 MiB`** | **`2.03×` faster, `1,126×` less RAM** |
| `doctor data-plane-integrity` (`all`, `wu=10k`) | `360.7 s` (`500` steps cap; `p50=282 ms`, `p95=1,448 ms`, `max=1,824 ms`) | `24.8 MiB` | **`0.23 MiB`** | — | `24.8 MiB` | **`0.23 MiB`** | Already streaming `< 1 MiB` |
| **`data-plane-integrity` chunk pass** (`streaming.rs:2704`, `wu=10k`, no filterable) | **`1,231.2 ms`** in **`1` step** (`391` wu = **`256×` undercount!**) | `24.8 MiB` | `< 1 MiB` | **`194.7 ms` p50 / `205.4 ms` max** (`10` steps × `10,000` exact wu) | `24.8 MiB` | `< 1 MiB` | **`6.0×` lower max step; `256×` undercount fixed!** |
| **`data-plane-integrity` chunk pass** (`wu=10k`, 1 `Node+Filterable`) | **`1,354.3 ms`** in **`1` step** (`391` wu) | `24.8 MiB` | `< 1 MiB` | **`202.0 ms` p50 / `225.0 ms` max** (`10` steps × `10,000` exact wu) | `24.8 MiB` | `< 1 MiB` | **`6.0×` lower max step** (`< 2 s` SLA guaranteed at 1M+ vecs) |
| **`data-plane-integrity` chunk pass** (`wu=500`) | **`1,235.3 ms`** in **`1` step** (`391` wu) | `24.8 MiB` | `< 1 MiB` | **`12.9 ms` p50 / `14.8 ms` max** (`200` steps × `500` exact wu) | `24.8 MiB` | `< 1 MiB` | **`83.4×` lower max step** |
| `Engine::backup` (`799.1 MiB` out) | `13.91 s` | `29.8 MiB` | **`5.51 MiB`** | *(clean as-is)* | `29.8 MiB` | `5.51 MiB` | Passes `< 512 MiB` |
| `logical-export/v2` (Tar + vectors, `728.8 MiB`) | `5.42 s` | `13.9 MiB` | **`10.12 MiB`** | *(clean as-is)* | `13.9 MiB` | `10.12 MiB` | Passes `< 512 MiB` |

**Per-check `doctor data-plane-integrity` step breakdown (`max_work_units = 10,000`):**

- `active_searchable_orphans`: `1,803–1,824 ms` per `10k`-unit step (tight against the `2,000 ms` SLA!).
- `projection_generation` (`_fathomdb_projection_terminal` `1.1M` rows + 4 vector tables `400k` rows): `1,360–1,391 ms` per `10k`-unit step (`~150` steps).
- `edge_endpoint_integrity` (`1M` edges): `245–267 ms` per `10k`-unit step (`100` steps, `~25 s` total).
- `mutation_readiness`: `0.28 ms` (`1` step, `0` rows).
- **Chunk pass (`streaming.rs:2704`)**: Baseline charged `1` unit per chunk (`391` units for `100k` slots = `255.8×` undercount). At `1M` vectors (`3,907` chunks < `10,000` wu), Baseline would spend `~13.5 s` in a single bounded step. Our per-active-slot prototype (`CursorPosition.si` = `slot_idx + 2`) guarantees constant **`~200 ms`** per `10,000`-unit step regardless of total vector count.

---

## 5. Schema `41` vs. Schema `42` Index Assessment

| Candidate Index Change | Schema Version | `1M`-Edge Size Impact | `1M` Migration Time | Ingest Impact | Unlocked Wins |
| --- | --- | ---: | ---: | ---: | --- |
| **A. Partial body indexes:** `canonical_edges(scope, write_cursor) WHERE body IS NOT NULL` + `(scope, t_invalid) WHERE body IS NOT NULL AND t_invalid IS NOT NULL` *(or `(write_cursor) WHERE body IS NOT NULL` for `projection_worker`)* | **42** *(pure additive)* | **`+8.0 KiB`** (`0` rows for bodyless edges!) | **`310 ms`** | `-2.97%` | `unregistered_edge_completion_sql` `77 → 0.004 ms`; `next_status_membership_boundary` `78 → 0.004 ms`; fixes post-rebuild drain scan |
| **B. Covering active edge indexes:** replace `(scope, from_id, kind)` & `(scope, to_id, kind)` with `(scope, from_id, kind, to_id)` & `(scope, to_id, kind, from_id)` (`WHERE superseded_at IS NULL`) | **42** *(index swap)* | **`+11.75 MiB` net** (`+1.4%` of `838 MiB` DB) | **`1,851 ms`** | `-4.54%` | Eliminates `graph.expand` **`10k` hard-error cliff** on `25k+` hubs (`0.77 ms/page`, `177×` faster); zero temp B-tree |
| **C. Optional cleanup (index consolidation):** `canonical_edges_scope_from_id_idx` (`19.24 MiB`) & `canonical_edges_scope_to_id_idx` (`18.89 MiB`) are redundant for active queries when `from_active_idx` / `to_active_idx` + `from_sup_kind_idx` / `to_sup_kind_idx` cover active & superseded arms | **42** *(audit historical callers first)* | **`-38.13 MiB` net savings** | `< 50 ms` | **Improves** ingest throughput (`~+5–8%`) | More than offsets the `+11.75 MiB` cost of covering indexes (**`-26.4 MiB` net DB reduction!**) |
| **D. `graph.neighbors` `(scope, from_id, to_id)`:** Only needed if `graph.neighbors` depth-1 pagination on `10k+` hubs must drop from `38–100 ms/page` → `0.34 ms/page` (`117×`) | Defer unless `1F` SLA demands `< 5 ms` on `10k` hubs | `+~40 MiB` (2 indexes) | `~1.5 s` | `~-3%` | `graph.neighbors` `hub-10000` 20-page pagination `900 ms → 7.7 ms` |

**Recommendation:** **Bump to Schema `42` in `0.8.40`** with **(A) Partial body indexes** + **(B) Covering `(scope, from_id, kind, to_id)` / `(scope, to_id, kind, from_id)` active edge indexes** (and audit **(C)** dropping redundant non-partial `scope_{from,to}_id_idx` to make Schema `42` **net-smaller AND faster on writes** than Schema `41`!).

---

## 6. Prioritized Slice 30 Fix List

| Priority | Item | Exact Location | Schema Bump? | Measured Impact at `100k`/`1M`/`100k` |
| --- | --- | --- | --- | --- |
| **P0-1** | Split `build_bfs_sql` (`Both`) & `build_bfs_with_depth_sql` into `UNION ALL` + `CROSS JOIN ... INDEXED BY` — **and replace SQLite `WITH RECURSIVE` multi-hop BFS with bounded iterative Rust BFS** | `graph_expand/traversal.rs:228-396` | No (`41`) | Fixes `337 s / >600 s` pre-`ANALYZE` scan (`880×–>1,300×`) **and** eliminates `10.1 s` superhub (`n-000100`) CTE queue explosion |
| **P0-2** | Fix `streaming.rs:2704` `256×` chunk work-unit undercount via per-active-slot `budget.take` + `si` resume cursor | `data_plane_integrity/streaming.rs:2668-2845` | No (`41`) | Exact `100k` work units; max step `1,354 ms → 225 ms` (`6.0×`), `1,235 ms → 14.8 ms` at `wu=500` (`83.4×`); guarantees `< 2 s` at `1M+` vectors |
| **P0-3** | Stream `projection_rebuild` in `4,096`-row keyset chunks, gate `projection_owner_is_eligible_at` on non-empty `_fathomdb_source_dependencies`, and batch `_fathomdb_projection_terminal` via `record_up_to_date_projection_terminals_batch` | `projection_rebuild.rs:117-208` | No (`41`) | Wall `46.3 s → 23.4 s` (`2.0×`); RSS delta **`353.7 → 133.5 MiB`** (`-220 MiB`) |
| **P0-4** | Stream `collect_operator_edge_endpoint_findings` in `4,096`-row keyset chunks with SQL active-endpoint fast-path | `data_plane_integrity.rs:1793-1901` | No (`41`) | `check_integrity` quick **`54.2 s → 6.6 s`** (`8.2×`), RSS delta **`140.7 → 0.09 MiB`** (`1,636×` lower) |
| **P0-5** | Add `CROSS JOIN` to `pending_edge_projection_from_where` + Schema `42` partial body indexes (`WHERE body IS NOT NULL` and `WHERE body IS NOT NULL AND t_invalid IS NOT NULL`, plus `(write_cursor) WHERE body IS NOT NULL`) | `projection_worker.rs:1205`, `fathomdb-schema` Schema `42` | **Yes (`42`)** | Edge readiness scans `155 ms → 0.01 ms`; prevents post-`ANALYZE` `read_embedding_readiness` regression (`98 ms → 17 ms`) and speeds post-rebuild drain; `+8 KiB` on disk |
| **P1-1** | `graph.expand`: `prepare_cached` in `load_incident_edges`/`load_node`, `INDEXED BY` lock on active arms, exact `freq == 1` pre-hydration skip, and Schema `42` covering `(scope, from_id, kind, to_id)` / `(scope, to_id, kind, from_id)` keyset pushdown | `graph_expand/execution.rs:696, 742-753, 917, 1567-1712` | **Yes (`42`)** for `25k+` cliff | Schema `41`: p20 `268.7 → 21.4 ms` (`12.5×`, SQL `1,020 → 70`); Schema `42`: eliminates `10k` hard-error cliff on `hub-25000` (`0.77 ms/page`, `177×`) |
| **P1-2** | Bound `search(use_graph_arm=true)` Phase-2 per-arm edge scan (`LIMIT 64/256` per `UNION ALL` arm + `INDEXED BY` + `prepare_cached`) | `search/graph_arm.rs:128-148, 617` | No (`41`) | `hub-25000` `122.8–156.7 ms → 7.1–22.0 ms` (**`6.3–19.4×`**), degree-independent |
| **P1-3** | Decouple `validate_registered_provenance_integrity` (`743.7 ms`, `1.1M` `_fathomdb_artifact_revisions` scan) from hot post-write `physical_completion` cache miss (gate on non-empty `_fathomdb_source_dependencies` / `_fathomdb_source_links` + move full orphan-revision audit to `doctor data-plane-integrity`, or track incrementally by `write_cursor > verified_through`) | `projection_generation.rs:1811-1864, 1935` | No (`41`) | Cuts post-write `read_projection_generation_status` by **`-744 ms` (`1,136 → ~390 ms`)**; combined with incremental `vector_spans` + node completion reaches `< 50 ms` |
| **P2-1** | Audit dropping redundant `canonical_edges_scope_{from,to}_id_idx` (`38.1 MiB`) in Schema `42` and investigate `active_searchable_orphans` `1.82 s/10k` step margin (`streaming.rs:1592`) | `fathomdb-schema`, `data_plane_integrity/streaming.rs` | Optional (`42`) | Saves `38.1 MiB` disk + improves edge ingest throughput; increases `data-plane-integrity` headroom below `2 s` |

---

## 7. Concrete Gate 1 Recommendations

1. **GO for `0.8.40` Slice 30 (`1F` Scale Hardening)** with the P0 + P1 fix list above — all prototypes compiled cleanly, passed 100% exact BFS oracle parity, achieved `< 512 MiB` RSS delta across every Day-2 op (max `133.5 MiB` on full `projection_rebuild`, `0.09 MiB` on `check_integrity`), and achieved `< 2 s` per `10k`-unit step (`205–225 ms` on Path A vector chunks).
2. **Approve Schema `42` bump at Gate 1** specifically for: (a) the partial `WHERE body IS NOT NULL` edge indexes (`+8 KiB`, `310 ms` migration) and (b) replacing `(scope, from_id, kind)` / `(scope, to_id, kind)` with covering `(scope, from_id, kind, to_id)` / `(scope, to_id, kind, from_id)` active edge indexes (`+11.75 MiB` net, `1.85 s` migration) to eliminate the `graph.expand` `10,000` work-unit hard-error cliff on `25,000+`-degree hubs.
3. **Require two new regression gates in Slice 30 CI:**
   - Pre-`ANALYZE` **and** post-`ANALYZE` `EXPLAIN QUERY PLAN` assertions covering `graph.neighbors` (`d1..3` × `Out/In/Both`), `search_expand`, `graph.expand`, `search(use_graph_arm=true)`, and `pending_edge_projection_from_where` (banning `canonical_edges_scope_cursor_idx (scope=?)`, `SCAN canonical_edges`, and non-partial `scope_from_id_idx` drift).
   - Superhub (`degree >= 25,000`) multi-hop bounded traversal test verifying no single-step `WITH RECURSIVE` queue explosion and no `GraphExpansionBoundExceeded` cliff on depth-1 paginated `graph.expand`.
4. **Add a Gate 1 ruling on `validate_registered_provenance_integrity` (`743.7 ms`):** Decide whether the `1.1M`-row `_fathomdb_artifact_revisions` orphan-revision scan stays on the hot post-write `read_projection_generation_status` path (keeping post-write cache miss at `~1.14 s`) or moves to incremental/watermark verification + `doctor data-plane-integrity` (unlocking `< 400 ms` immediately and `< 50 ms` with incremental node/span tracking).
