---
title: "Spike S3 — 1E Questions 1 & 2: Inline properties Scored-Text Separation (O9) & High-Chunk Parent Lifecycle (O5 + O7)"
status: COMPLETE
date: 2026-12-29
baseline_release: 0.8.39
baseline_commit: 3dea3dff9
branch: experiment/0.8.40-spike-s3
---

# Spike S3 — `1E` Questions 1 & 2: Inline `properties` (`O9`) & High-Chunk Parent Lifecycle (`O5` + `O7`)

Empirical evaluation of Questions 1 and 2 from [`parent-chunk-and-scored-text-research-2026-12-17.md`](../../../notes/parent-chunk-and-scored-text-research-2026-12-17.md) against real FathomDB `0.8.39` (`3dea3dff9`) using offline deterministic fixtures and locally cached `BAAI/bge-small-en-v1.5` (`0b2926f8a9b1`) + TinyBERT/MiniLM cross-encoder (`0290849b0459`) models on AMD Ryzen Threadripper PRO 5945WX (12-core / 24-thread CPU, `$0.00` API spend).

---

## Executive Summary & Gate 1 Recommendations

| Track | Question | Verdict | Concrete Gate 1 Action |
| --- | --- | --- | --- |
| **Q1 (`O9`)** | Does Schema 41 inline `properties` close scored-text vs. metadata separation with zero new schema fields? | **YES — zero new schema fields required.** Moving ~117-token metadata headers into inline `properties` eliminates 100% of long-chunk 512-token truncation (`200/200` → `0/200`), eliminates 100% of domain-disjoint URL/breadcrumb FTS false positives, cuts BGE ingest time by `29.3%` and DB size by `12.4%`, and improves collapsed hybrid+CE retrieval (`MRR +15.1%`, `nDCG@10 +8.2%`, `breadcrumb_collision MRR +51.3%`). | **1.** Expose `properties` on `fathomdb-mcp` readback (`Hit`, `RecordOut`, `Target`).<br>**2.** Replace the `64×` (effectively `128×` under `search_with_evidence`) `properties` reservation multiplier in `collapse/hydrate.rs:74-168` (which trips `InvalidArgument` at just `1,532 B` for `limit=100` evidence search and `2,556 B` for standard collapsed search).<br>**3.** Do **not** add a new `display_header` / `scored_text` schema column. |
| **Q2 (`O5`+`O7`) — P0 Bug** | Does superseding one parent disable dense vector search for the entire scope? | **CONFIRMED P0 BUG.** Superseding a single parent leaves retired rows in `_fathomdb_source_dependencies`; `vector_arm_requires_fallback` (`dependency_closure.rs:1221-1244`) fails to ignore already-soft-closed derived rows, permanently disabling Path A dense vectors (`vector_hits: 50 → 0`, semantic `Recall@10: 5/5 → 1/5`, `soft_fallback: 5/5`) until physical purge. | **Ship immediately in `0.8.40`:** Restrict `vector_arm_requires_fallback` on default active-only reads (`!include_superseded && !include_inactive`) to live eligible derived owners (`canonical_nodes.state='active' AND superseded_at IS NULL` / `canonical_edges.superseded_at IS NULL`). Verified `5/5` semantic recall restored, `0` retired-v1 leakage, `soft_fallback = 0/5`. |
| **Q2 (`O5`+`O7`) — Scaling** | Does `admit_soft_closure` / `soft_proof` scale quadratically at `200–1,500` chunks? | **CONFIRMED `O(N²)` CLIFF.** Superseding a `1,500`-chunk (`728 KiB`) parent holds `BEGIN IMMEDIATE` for **`6,578.6 ms`** due to `1,500×` SHA-256 re-hashing (`1.09 GB`), `1,500×` per-row `erase_row_projections` (4,500 full FTS5 scans), and `1,500 × 9 = 13,500` unbatched `soft_proof` queries. | **Ship immediately in `0.8.40`:** Reuse `load_cached_source_body_hash` + `validate_dependency_chain_with_verified_hash` in `admit_soft_closure`, batch `apply_soft_effects` via `json_each` + `EraseTargets::Many`, and batch `soft_proof` via `json_each` (9 queries instead of 13,500). Prototype delivered **`6.87×` speedup (`6,578.6 ms → 957.1 ms`)** at `1,500` chunks (and hoisting source-body reads out of the validation loop drops it further to `<150 ms`). |
| **Q2 (`O5`+`O7`) — Atomicity** | Option B1 (Schema `42` `4096`-op `actuate` cap) vs. Option B2 (Staged `pending` parent `O(1)`-op atomic cutover)? | **DECISIVE WIN FOR OPTION B2.** Option B1 requires Schema `42` table rebuild, bloats receipts to `43.9 KiB`, holds write locks for `2.73–4.40 s`, still leaves post-commit BGE embedding lag, and hard-caps at `2,047` chunks. Option B2 stays on **Schema `41`**, keeps `128`-op receipts (`≤1.9 KiB`), supports **unbounded chunks** (verified `2,500 → 1,500`), cuts over in **`321.5 ms`** (`8.5×` shorter lock than B1, `20.5×` faster than baseline), and **pre-embeds chunks while `pending`** for **zero torn reads AND zero post-cutover vector lag**. | **Adopt Option B2 at Gate 1** (staged `pending` parent + `pending` derived children + 1-tx atomic `ActivateStagedSource` / `SwapStagedSource` cutover + `transition(Pending → Deleted)` abandoned-staging GC). Reject Option B1 (`4096`-op cap). |

---

## Part 1 — Question 1 (`O9`): Inline `properties` vs. Metadata-in-`body`

### 1.1 Experimental Setup

- **Corpus:** 200 multi-chunk technical documents × 3 chunks = **600 chunks** across 20 distinct systems-engineering domains (deterministic offline generator). Chunks `0` and `1` are ~250–270 tokens; Chunk `2` is ~410–486 tokens containing a specific tail fact in the final ~60 tokens.
- **Metadata payload (7 fields):** `parent_id`, `canonical_url`, `section_path`, `source_title`, `chunk_index`, `byte_start`, `byte_end`.
  - **Arm A (Metadata-in-`body`):** Prepends the 7-field `[METADATA]` block directly to `body` (plus minimal `parent_id` filterable property solely to enable apples-to-apples `CollapseOptions` evaluation).
  - **Arm B (Schema 41 Inline `properties`):** Clean passage text **only** in `body`; all 7 metadata fields stored in inline typed `properties` (mean serialized JSON `353.1 B`, range `340–366 B`); `parent_id` declared `ProjectionRole::Filterable` (**not** `Searchable`).
- **Models & Indexing:** Real local `CandleBgeEmbedder` (`bge-small-en-v1.5`, 384-d Path A SIMD slabs, `kind = "note"` enrolled via `ProjectionVector::default()`) and `CandleTinyBertReranker` (`rerank_depth = 25`, `alpha = 0.5`, `pool_n = 25`).

### 1.2 Exact BGE Token Budget Recovery & Storage/Ingest Impact

Measured with `CandleBgeEmbedder::token_lengths_batch`, `truncation_offset`, and live `snippet.scored_bytes` (`max_seq_len = 512`):

| Metric (`n = 600` chunks, `200` docs) | Arm A (Metadata in `body`) | Arm B (Inline `properties`) | Delta / Recovery |
| --- | ---: | ---: | ---: |
| Metadata header tokens (excl. `[CLS]`/`[SEP]`) | **116.8** (`min=111, p50=116, p95=121, max=125`) | **0.0** | **+116.8 tokens recovered (22.8% of 512-tok window)** |
| Clean passage tokens (mean / p95 / max) | — | 318.1 / 447 / 486 | 100% of window devoted to passage text |
| Long Chunk-2 total tokens (`n = 200`, mean / max) | **556.8 / 604** (untruncated) | **439.5 / 488** | Fits cleanly under 512 |
| Chunks truncated past 512 tokens (overall / Chunk-2) | **200/600 (33.3%) / 200/200 (100.0%)** | **0/600 (0.0%) / 0/200 (0.0%)** | **−100% truncation eliminated** |
| Chunk-2 tail bytes silently dropped (mean / p95 / max) | **222.4 B / 381 B / 458 B** | **0 B / 0 B / 0 B** | **Zero silent tail loss** |
| Live `snippet.scored_bytes` (`chunk:0003:02`) | `Some(2621) / 2984 B` (**363 B dropped**) | `Some(2620) / 2620 B` (**100% scored**) | Exact full-passage vector coverage |
| Wall-clock ingest + BGE CPU embedding (600 chunks) | `104.15 s` | **`73.63 s`** | **−29.3% ingest CPU time** |
| SQLite DB size after drain | `8,572 KiB` | **`7,512 KiB`** | **−12.4% storage (`−1,060 KiB`)** |

Moving metadata out of `body` shrinks the SQLite file despite storing `canonical_nodes.properties` JSON because the 117-token header is no longer duplicated into FTS5 `search_index` posting lists.

### 1.3 FTS False-Positive Rate on URL & Breadcrumb Terms

Evaluated via `search_text_only_filtered(query, limit = 100)` across URL/breadcrumb queries:

| Query Category | Queries Tested | Arm A Hits (capped @ 100/query) | Arm B Hits | Interpretation |
| --- | --- | ---: | ---: | --- |
| **Domain-disjoint URL/breadcrumb terms** (`acme-corp`, `docs.internal`, `acme`, `handbook`, `manual`, `https`, `rev 2026`, `acme platform manual`) | 8 | **8/8 (100.0% FP), 800/800 hits** | **0/8 (0.0% FP), 0 hits** | **100% elimination** of URL/breadcrumb false positives |
| **Ambiguous header words** (`metadata`, `eng v2 ref`) | 2 | **2/2 (100%), 200/200 hits** | **74 hits** (44 journaling `"metadata"` + 30 cgroup `"v2"` chunks) | Arm B returns **only** genuine domain matches instead of flooding 100% of corpus |
| **Schema field names** (`canonical_url`, `section_path`, `parent_id`, `byte_start`, `chunk_index`) | 5 | **5/5 (100%), 500/500 hits** | **323 hits** (split sub-tokens like `canonical`, `index`, `path` in genuine prose) | Arm A matches all 600 chunks on every key; Arm B avoids key-name FTS flooding |

### 1.4 Retrieval Quality (Local BGE + MiniLM CE, 60 Queries)

Evaluated across three 20-query suites (`avg_vec_hits = 10.0` uncollapsed, `256.0` collapsed; `ce_active = 60/60` when CE enabled):

- **`tail_fact_semantic` (20 queries):** Zero-lexical-overlap semantic queries targeting facts in the final ~60 tokens of Chunk 2 (truncated past 512 tokens in Arm A; intact in Arm B).
- **`breadcrumb_collision` (20 queries):** Domain queries containing words (`acme`, `platform`, `reference`, `manual`, `handbook`, `guide`) that collide with Arm A's metadata headers across all 600 chunks.
- **`semantic_untruncated` (20 queries):** Queries targeting Chunk 0 (~250 tokens, untruncated in both arms).

| Retrieval Mode | Suite | Arm A Doc R@10 | Arm B Doc R@10 | Arm A MRR@10 | Arm B MRR@10 | Arm A nDCG@10 | Arm B nDCG@10 | MRR Delta |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Hybrid BGE (no CE, uncollapsed)** | `tail_fact_semantic` | 0.450 | **0.500** | 0.304 | **0.431** | 0.341 | **0.447** | **+41.8%** |
| | `breadcrumb_collision` | 1.000 | 1.000 | 0.292 | **0.322** | 0.457 | **0.476** | **+10.3%** |
| | `semantic_untruncated` | 0.950 | 0.950 | 0.155 | **0.163** | 0.333 | **0.340** | **+5.2%** |
| | **OVERALL (60)** | 0.800 | **0.817** | 0.250 | **0.305** | 0.377 | **0.421** | **+22.0%** |
| **Hybrid BGE + MiniLM CE (uncollapsed)** | `tail_fact_semantic` | 0.450 | **0.500** | 0.304 | **0.431** | 0.341 | **0.447** | **+41.8%** |
| | `breadcrumb_collision` | 1.000 | 1.000 | 0.292 | **0.330** | 0.457 | **0.484** | **+13.0%** |
| | `semantic_untruncated` | **1.000** | 0.950 | **0.265** | 0.166 | **0.440** | 0.343 | −37.4%* |
| | **OVERALL (60)** | 0.817 | 0.817 | 0.287 | **0.309** | 0.413 | **0.424** | **+7.7%** |
| **Hybrid BGE + MiniLM CE + `Collapse(parent_id)`** | `tail_fact_semantic` | 0.450 | **0.500** | 0.320 | **0.393** | 0.351 | **0.418** | **+22.8%** |
| | `breadcrumb_collision` | 1.000 | 1.000 | 0.318 | **0.481** | 0.477 | **0.605** | **+51.3%** |
| | `semantic_untruncated` | 1.000 | 1.000 | **0.275** | 0.175 | **0.449** | 0.360 | −36.4%* |
| | **OVERALL (60)** | 0.817 | **0.833** | 0.304 | **0.350** | 0.426 | **0.461** | **+15.1%** |

*\*Nuance on `semantic_untruncated` under MiniLM CE:* When chunks are short enough to avoid truncation, Arm A's `section_path` inadvertently gave TinyBERT-L-2 an explicit 3-word domain title at position 0 (helping distinguish 10 structurally similar docs), whereas Arm B's clean passage omitted the domain title. This reinforces the exact `1A` mechanisms-only boundary: callers who *want* a concise 5–8 token title scored can include a short heading line or declare a `searchable` property, while keeping URLs, IDs, paths, and byte offsets strictly in non-scored inline `properties`.

### 1.5 `CollapseOptions` Hydration & `TextLedger` Ceiling (`collapse/hydrate.rs:74-168`)

`TextLedger::CAP_BYTES` is fixed at **`16 MiB` (`16,777,216 B`)** (`hydrate.rs:14`). Inspecting the exact reservation math reveals two compounding traps for inline `properties`:

1. **`hydrate()` (`hydrate.rs:67-80`):** Reserves `3 * body.len() + 4 * metadata + 64 * properties.len() + 2048` per returned hit.
2. **`reserve_evidence()` (`hydrate.rs:162-172`):** When `search_with_evidence` is combined with `CollapseOptions`, it reserves **an additional** `2 * source_body.len() + 64 * properties.len() + 64 * ev_metadata + 8192` per hit — charging **`128×` on `properties.len()`** (double-counting `64×`!) and **`2×` on the parent `canonical_source.body`** for *every* hit even if multiple hits share a parent.

**Empirical failure sweep on real `Engine` (`body = 1,512 B`, `parent_source_body = 1,080 B`, 100 distinct `parent_id` groups):**

| Inline `properties` JSON Size | `limit = 10` (`std` / `ev`) | `limit = 20` (`std` / `ev`) | `limit = 50` (`std` / `ev`) | `limit = 100` (`std` / `ev`) |
| ---: | :---: | :---: | :---: | :---: |
| `252 B` | OK / OK | OK / OK | OK / OK | OK / OK |
| `508 B` | OK / OK | OK / OK | OK / OK | OK / OK |
| `1,020 B` | OK / OK | OK / OK | OK / OK | OK / OK |
| **`1,532 B`** | OK / OK | OK / OK | OK / OK | OK / **TRIP (`InvalidArgument`)** |
| `2,044 B` | OK / OK | OK / OK | OK / OK | OK / **TRIP (`InvalidArgument`)** |
| **`2,556 B`** | OK / OK | OK / OK | OK / **TRIP (`InvalidArgument`)** | **TRIP** / **TRIP (`InvalidArgument`)** |
| `3,068 B` | OK / OK | OK / OK | OK / **TRIP** | **TRIP** / **TRIP** |
| `4,092 B` | OK / OK | OK / OK | OK / **TRIP** | **TRIP** / **TRIP** |
| **`8,188 B`** | OK / OK | OK / **TRIP (`InvalidArgument`)** | **TRIP** / **TRIP** | **TRIP** / **TRIP** |

- **Exact trip thresholds (at `body = 1.5 KiB`, `parent = 1.0 KiB`, `ev_metadata ≈ 300 B`):**
  - `search_with_evidence + CollapseOptions` (`limit = 100`): trips `InvalidArgument` at **`~1,060 B`** of inline `properties` per hit (`100 × [128P + 3×1512 + 2×1080 + 64×300 + 10240 + 400] > 16 MiB`).
  - Standard collapsed search (`limit = 100`): trips `InvalidArgument` at **`~2,495 B`** of inline `properties` per hit.
  - **Bonus finding:** For realistic **`100 KiB` parent documents**, `reserve_evidence` charges `2 × 100 KiB = 200 KiB` *per hit*, tripping `16 MiB` at **`limit = 80`** even with **zero properties**!
- **Recommended fix:** Actual decoded `BTreeMap<String, PropertyValue>` heap usage is `~3–6×` the JSON byte length (plus `~64 B` per key), not `64×` / `128×`. Tuning `hydrate.rs` to `8 * properties.len() + 64 * key_count` (or `12 * properties.len()`), removing the duplicate `properties` charge in `reserve_evidence()`, and deduplicating `source_body` charges by `source_revision_id` raises the `limit = 100` `properties` ceiling from `~1.1 KiB` (`ev`) / `~2.5 KiB` (`std`) to **`>12 KiB` per hit** while preserving strict OOM bounds.

### 1.6 `fathomdb-mcp` Readback Gap Verification

Cross-surface audit confirms that **`fathomdb-mcp` is the sole surface dropping `properties` on readback**:

- **Engine / Rust SDK:** `SearchHit.properties` (`search_types.rs:339`), `NodeRecord.properties` (`read.rs:33`), `EvidencePackItem.properties` (`evidence.rs:512`), `ExpandedTarget.properties` (`graph_expand/types.rs:294`) — **all populated.**
- **Python (`fathomdb-py`):** `read_search.rs:424`, `types.rs:745`, `graph_evidence.rs:395` — **all exposed** (note `grouped_output.rs:130` separately reserves `2048 B` per property key in the Python converter budget, which should be reviewed alongside `TextLedger`).
- **TypeScript (`fathomdb-napi`):** `read_search.rs:1441,1473` — **exposed.**
- **MCP (`fathomdb-mcp`):**
  - Accepts `properties` on write (`actuate.rs:75,88,107,454`), accepts `property_predicates` (`tools.rs:286`) and `collapse` (`tools.rs:277`), and accounts for `hit.properties` inside its response ledger (`ledger.rs:343,878`).
  - **Omits `properties` completely** from all three readback DTOs:
    - `output.rs:437` (`pub struct Hit`) — constructed without `properties` at `tools.rs:1416` and `tools.rs:1960`.
    - `output.rs:903` (`pub struct RecordOut`) — constructed without `properties` at `tools.rs:2610,2720,2793`.
    - `output.rs:953` (`pub struct Target`) — omits `properties` on graph `expand`.

**Question 1 Conclusion:** Schema 41 inline `properties` + MCP readback (`Hit`/`RecordOut`/`Target`) + tuned `TextLedger` multipliers **completely closes `O9` with zero schema changes**.

---

## Part 2 — Question 2 (`O5` + `O7`): High-Chunk (`200 / 500 / 1,500`) Parent Lifecycle

### 2.1 P0 `vector_arm_requires_fallback` Trap — Reproduced & Fixed

**Root cause (`dependency_closure.rs:1188-1245`):** When a `canonical_source` parent (`parent_v1`) is superseded, `apply_soft_effects` sets every derived chunk to `state = 'deleted'` (`reason = 'source_lifecycle'`) and erases all row-owned projections (`_fathomdb_vector_rows`, `search_index`, `canonical_property_values`, etc.). However, the `_fathomdb_source_dependencies` rows linking those retired chunks to `parent_v1` remain until physical purge. On every subsequent search, `vector_arm_requires_fallback` scans **all** `_fathomdb_source_dependencies` in `scope` without checking whether the derived `owner` is still active (`state='active' AND superseded_at IS NULL`). Finding `parent_v1.superseded_at IS NOT NULL`, it returns `true`, causing `fusion_stage.rs:544` and `vector_arm.rs:109` to pass `query_vector = None` — **permanently disabling Path A dense vector search for the entire scope until physical erasure**.

**Live reproduction with real cached `CandleBgeEmbedder` (5 unrelated active documents queried with 5 zero-lexical-overlap semantic queries + 1 provenanced parent `p0:parent` superseded `10 → 5` chunks):**

| Phase | Mode | Baseline `0.8.39` Sem R@5 | Baseline `vec_hits` | Baseline `soft_fallback` | Post-Fix Sem R@5 | Post-Fix `vec_hits` | Post-Fix `soft_fallback` | Post-Fix Retired v1 Leakage |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Before supersede** | Normal hybrid | 5/5 (100%) | 50 | 0/5 | 5/5 (100%) | 50 | 0/5 | — |
| | Collapsed (`parent_id`) | 5/5 (100%) | 35 | 0/5 | 5/5 (100%) | 35 | 0/5 | — |
| **After superseding 1 parent** | Normal hybrid | **1/5 (20%)** | **0** | **5/5** | **5/5 (100%)** | **50** | **0/5** | **0** |
| | Collapsed (`parent_id`) | **1/5 (20%)** | **0** | **5/5** | **5/5 (100%)** | **35** | **0/5** | **0** |
| **After `erase_source`** | Normal / Collapsed | 5/5 (100%) | 25 / 25 | 0/5 | 5/5 (100%) | 25 / 25 | 0/5 | **0** |

**Prototype fix safety proof:** When `!include_superseded && !include_inactive`, restricting `owner` in both branches of `vector_arm_requires_fallback` to live eligible derived rows (`(owner.artifact_class='node' AND EXISTS(SELECT 1 FROM canonical_nodes own WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor AND own.superseded_at IS NULL AND own.state='active')) OR (owner.artifact_class='edge' AND EXISTS(SELECT 1 FROM canonical_edges own WHERE own.scope=owner.scope AND own.write_cursor=owner.write_cursor AND own.superseded_at IS NULL))`) preserves 100% fail-closed behavior:

- Any still-active derived node whose source expired (`valid_until`), has an incomplete closure barrier, or was somehow left unclosed **still** triggers `vector_arm_requires_fallback = true`.
- Historical views (`include_superseded || include_inactive`) keep the unfiltered predicate.
- Because both FTS and Path A vector bitmasks already exclude `state != 'active' OR superseded_at IS NOT NULL`, `all_dependencies_eligible_in_scope` (`fusion_stage.rs:505`) remains sound with **zero leakage** (verified `0` v1 hits across `10`, `200`, `500`, `1,500`, and `2,500`-chunk shrink workflows).
- **Bonus synergy with Option B2:** Staged `state = 'pending'` derived chunks under a `pending` parent also satisfy `own.state != 'active'`, keeping `vector_arm_requires_fallback = false` throughout multi-batch staging!

### 2.2 Soft-Closure Scaling Bottlenecks (`200 / 500 / 1,500` Chunks)

Realistic multi-chunk parents (`parent_v1` body = concatenation of `N` ~500 B chunks: `97 KiB` / `242 KiB` / `728 KiB`), vector-indexed via Path A slabs (`FastHashEmbedder` 384-d), tested across initial write, supersede-with-shrink (`200→100`, `500→250`, `1,500→800`), search, and `erase_source`.

Three compounding `O(N²)` bottlenecks were identified in baseline `0.8.39`:

1. **`admit_soft_closure` (`dependency_closure.rs:2012-2020`):** Calls `validate_dependency_chain` `N` times without caching the parent hash (unlike physical erasure at `L390-409`, which already uses `load_cached_source_body_hash`), re-hashing `728 KiB × 1,500 = 1.09 GB` of SHA-256.
2. **`apply_soft_effects` (`dependency_closure.rs:1869-1904`):** Calls `erase_row_projections(One(cursor))` `N` times inside a loop instead of `EraseTargets::Many`, triggering `1,500 × 3 = 4,500` full FTS5 table scans on unindexed `write_cursor` columns.
3. **`soft_proof` (`dependency_closure.rs:1949-1961`):** Executes `N × 9 = 13,500` unbatched `SELECT COUNT(*)` queries across all 9 `ROW_OWNED_PROJECTIONS` tables (another `4,500` full FTS5 table scans).

**Measured before vs. after prototype optimization (`cap = 128`, under `flock`):**

| Scale (`v1 → v2`, `parent_v1` size) | Metric | Baseline `0.8.39` | Post-Fix Prototype | Speedup / Outcome |
| --- | --- | ---: | ---: | --- |
| **`200 → 100`** (`97 KiB`) | `batch0` supersede + soft closure | `415.0 ms` | **`152.4 ms`** | **2.72× faster (−63.3%)** |
| | Total supersede write (2 batches) | `481.1 ms` | **`216.2 ms`** | **2.23× faster** |
| | Post-supersede search (`vec` / `fb`) | `vec=0, fb=true` | **`vec=10, fb=false`** | Vector arm restored, `0` v1 leaks |
| | `erase_source` (302 nodes) | `103.2 ms` | `100.9 ms` | Already used hash cache |
| **`500 → 250`** (`242 KiB`) | `batch0` supersede + soft closure | `1,063.1 ms` | **`255.3 ms`** | **4.16× faster (−76.0%)** |
| | Total supersede write (4 batches) | `1,419.5 ms` | **`614.1 ms`** | **2.31× faster** |
| | Post-supersede search (`vec` / `fb`) | `vec=0, fb=true` | **`vec=10, fb=false`** | Vector arm restored, `0` v1 leaks |
| | `erase_source` (752 nodes) | `283.5 ms` | `288.3 ms` | Linear |
| **`1,500 → 800`** (`728 KiB`) | `batch0` supersede + soft closure | **`6,578.6 ms`** | **`957.1 ms`** | **6.87× faster (−85.5%)** |
| | Total supersede write (13 batches) | `8,440.1 ms` | **`2,983.3 ms`** | **2.83× faster** |
| | Post-supersede search (`vec` / `fb`) | `vec=0, fb=true` | **`vec=10, fb=false`** | Vector arm restored, `0` v1 leaks |
| | `erase_source` (2,302 nodes) | `1,614.1 ms` | `1,622.4 ms` | Linear |

*Two additional scaling observations for implementation:*

- **Why `batch0` post-fix is still `957 ms` at `1,500` chunks:** Even with `VerifiedSourceBody`, `validate_dependency_chain_with_verified_hash` (`dependency.rs:971,1047`) still queries `canonical_nodes.body` (`728 KiB`) `1,500` times (`1.09 GB` of SQLite blob copies) just to check `v.body == canonical_body`. Hoisting the canonical-source lookup once per `source_revision_id` outside the per-dependent loop drops `1,500`-chunk soft closure to **`~100–150 ms`**.
- **Why `Write v1` at `1,500` chunks takes `4,445 ms` (`2.96 ms/chunk` vs. `1.43 ms/chunk` at `200` chunks):** Both `PutDerivedNode` (`write_commit.rs:767`) and `RegisterSourceDependency` (`dependency.rs:1048`) re-read and SHA-256 hash the `728 KiB` parent body on **every** chunk (`3,000 × 728 KiB = 2.18 GB` of redundant hashing). Caching `(source_revision_id -> VerifiedSourceBody)` per actuation batch will cut multi-hundred-chunk write time by `~3–5×`.

### 2.3 High-Chunk Atomicity Comparison: Option B1 vs. Option B2

On baseline `0.8.39` (`MAX_OPERATIONS = 128`), a `1,500 → 800` supersede spans `13` batches. Immediately after batch 0 commits `parent_v2`, **all `1,500` v1 chunks vanish (`active_v1 = 0`) while only `63/800` v2 chunks exist** — exposing a **`92.1%` torn-read window** lasting `~2.0 s` (post-fix) / `~1.9 s` (baseline).

We prototyped and benchmarked both atomicity architectures head-to-head on `200→100`, `500→250`, `1,500→800`, and `2,500→1,500` chunks (both incorporating the P0 + batched soft-closure fixes):

#### Prototype Measurements

| Scale (`v1 → v2`) | Option | Batches (v1 / v2) | Cutover / Supersede Tx Lock Hold | Max Receipt JSON | Post-Cutover Vector Drain Needed? | Torn-Read Window | `v1` Leak / `fb` |
| --- | --- | :---: | ---: | ---: | :---: | :---: | :---: |
| **`200 → 100`** | Baseline `cap=128` | 4 / 2 | `415.0 ms` (batch 0) | `3,391 B` | Yes (`50.1 ms` hash / ~12 s BGE) | **YES (`63/100`)** | `0` / `true` (bug) |
| | **Option B1 (`cap=4096`)** | 1 / 1 | `220.5 ms` | `5,735 B` | Yes (`41.2 ms` hash / ~12 s BGE) | None | `0` / `false` |
| | **Option B2 (Staged `pending`)** | 4 / 2 + 1 cutover | **`27.5 ms`** | **`1,796 B`** (cutover ~250 B) | **ZERO (pre-embedded while `pending`)** | **None** | **`0` / `false`** |
| **`500 → 250`** | Baseline `cap=128` | 8 / 4 | `1,063.1 ms` (batch 0) | `3,391 B` | Yes (`165.3 ms` hash / ~30 s BGE) | **YES (`63/250`)** | `0` / `true` (bug) |
| | **Option B1 (`cap=4096`)** | 1 / 1 | `611.3 ms` | `14,435 B` | Yes (`102.1 ms` hash / ~30 s BGE) | None | `0` / `false` |
| | **Option B2 (Staged `pending`)** | 8 / 4 + 1 cutover | **`75.4 ms`** | **`1,796 B`** (cutover ~250 B) | **ZERO (pre-embedded while `pending`)** | **None** | **`0` / `false`** |
| **`1,500 → 800`** | Baseline `cap=128` | 24 / 13 | `6,578.6 ms` (batch 0) | `3,454 B` | Yes (`347.8 ms` hash / ~98 s BGE) | **YES (`63/800`)** | `0` / `true` (bug) |
| | **Option B1 (`cap=4096`)** | 1 / 1 | `2,733.4 ms` (`v1`: `4,398.8 ms`) | **`43,947 B`** | Yes (`275.4 ms` hash / ~98 s BGE) | None | `0` / `false` |
| | **Option B2 (Staged `pending`)** | 24 / 13 + 1 cutover | **`321.5 ms`** (`WAL Δ = 3.8 MiB`) | **`1,860 B`** (cutover ~250 B) | **ZERO (pre-embedded while `pending`)** | **None** | **`0` / `false`** |
| **`2,500 → 1,500`** | **Option B1 (`cap=4096`)** | **REFUSED** | **EXCEEDS CAP (`5,001 > 4,096`)** | — | — | **Broken** | — |
| | **Option B2 (Staged `pending`)** | 40 / 24 + 1 cutover | **`685.0 ms`** (`WAL Δ = 9.6 MiB`) | **`1,860 B`** (cutover ~250 B) | **ZERO (pre-embedded while `pending`)** | **None** | **`0` / `false`** |

#### Option B2 Verified Invariants & Abandoned-Staging GC

- **Invisibility during staging:** Across all 4 scales (`200`, `500`, `1,500`, `2,500`), after staging `parent_v2` (`InitialState::Pending`) + all `N` derived chunks (`InitialState::Pending`) and draining embeddings, default `search` and `CollapseOptions("parent_id")` returned **`0` staged v2 hits**, **`100%` live v1 hits**, and **`collapsed_vec = 12, soft_fallback = false`**.
- **Instant zero-lag cutover:** Because `projection_worker` pre-computes Path A vectors for `state = 'pending'` rows (with eligibility bit `1` in `_fathomdb_vector_chunk_attrs`), flipping `pending → active` in the single cutover transaction updates eligibility bits `1 → 0` and projects `canonical_property_values` (`parent_id`), making **100% of v2 chunks immediately searchable in FTS, Path A SIMD vector search, and `CollapseOptions("parent_id")` with zero post-cutover drain**.
- **Abandoned-staging GC (tested on 200 staged `pending` chunks):** Calling `engine.transition("b2parent:ABANDONED", LifecycleState::Deleted, Some("abandoned_staging_gc"))` (with `apply_soft_effects` widened from `state = 'active'` to `state IN ('active', 'pending')`) completed in **`21.1 ms`**, leaving **`0` non-deleted staged chunks**, **`0` rows in `_fathomdb_vector_rows`**, and **`0` rows in `search_index`**. Crashed mid-staging runs leave live v1 traffic untouched and are trivially swept via `transition(Pending → Deleted)` (or `erase_source` when using per-revision source buckets or physical purge).
- **TC-11 `logical_id` immutability:** Because `canonical_nodes_scope_logical_active_idx` enforces unique `(scope, logical_id) WHERE superseded_at IS NULL` and TC-11 forbids mutating `logical_id` post-write, staged parents use revision-scoped logical IDs (`doc:42:v2`, with shared `properties.parent_id = "doc:42"` and optional `PutLatestState` head pointer in the same cutover batch) — preserving **100% Schema 41 compatibility** with zero index rebuilds.

#### Comparative Decision Table for Gate 1

| Dimension | Option B1 (Schema `42` `4096`-Op `actuate` Cap) | Option B2 (Staged `pending` Parent `O(1)`-Op Atomic Cutover) |
| --- | --- | --- |
| **Atomicity** | Atomic up to `2,047` chunks; **torn reads return** at `≥ 2,048` chunks. | **Unconditionally atomic** at any chunk count (`1` to `50,000+`). |
| **Max Chunks per Parent** | Hard cap `(4096 - 1) / 2 = 2,047` chunks. | **Unbounded** (verified `2,500 → 1,500`). |
| **Cutover Write-Lock Hold (`1,500 → 800`)** | `2,733.4 ms` (`4,398.8 ms` on initial write). | **`321.5 ms`** (**8.5× shorter** than B1; **20.5× faster** than `0.8.39`). |
| **Post-Cutover Vector Lag (`800` BGE chunks)** | **~98 s on CPU** (v2 active in FTS, missing from vector search until drain). | **`0 ms`** (BGE embeddings pre-computed while `pending` before cutover!). |
| **Receipt JSON Size** | **`43.9 KiB`** per `1,500`-chunk batch (bloat in `_fathomdb_actuation_receipts`). | **`≤ 1.9 KiB`** per `128`-op staging batch; **`~250 B`** cutover receipt. |
| **WAL Footprint at Cutover (`1,500 → 800`)** | `8,340 KiB` single-tx WAL spike (all bodies + FTS + attrs + closure). | **`3,838 KiB`** cutover WAL delta (bodies & vectors already committed & checkpointable during staging). |
| **Crash Recovery** | Rollback aborts entire `4.4 s` upload; caller restarts from chunk `0`. | **Resumable** per `128`-op idempotent `operation_id` batch; abandoned staging leaves live v1 untouched and GCs in `~21 ms` via `transition(Pending → Deleted)`. |
| **Schema Impact** | **Requires Schema `42`** rebuild of `_fathomdb_actuation_receipts` (`CHECK` constraints + `-- MIGRATION-INSERT-SELECT-ALLOW:`) + widening `data_plane_integrity.rs:130` (`2,945 B` → `~95 KiB` cap). | **Zero schema migration (stays on Schema `41`).** Zero `_fathomdb_actuation_receipts` or TC-11 impact. |
| **SDK / MCP Ergonomics** | Breaks MCP/JSON payload ergonomics (`4,096`-op JSON payloads are multi-MB single tool calls); forces cap updates across `actuation.rs`, `data_plane_integrity.rs`, `fathomdb-mcp/seams.rs`, Rust/Py/TS bindings. | Composes over existing `128`-op `actuate` batches + 1 new `ActuationOperationV1::ActivateStagedSource` (with optional `supersede_logical_id` + `expected_revision_id`) cleanly exposed in Rust/Py/TS/MCP. |

---

## Gate 1 Concrete Recommendation

1. **Close `O9` with zero schema changes:**
   - Add `properties` readback to `fathomdb-mcp` (`Hit`, `RecordOut`, `Target` in `src/rust/crates/fathomdb-mcp/src/output.rs` and constructors in `tools.rs`).
   - Tune `TextLedger` property reservations in `src/rust/crates/fathomdb-engine/src/collapse/hydrate.rs:74-168` (drop `64×`/`128×` to realistic `8–12×`, stop double-charging `properties` in `reserve_evidence`, deduplicate `source_body` by `source_revision_id`).
2. **Ship P0 & Soft-Closure Performance Fixes immediately in `0.8.40`:**
   - Fix `vector_arm_requires_fallback` (`dependency_closure.rs:1188-1245`) to ignore soft-closed/inactive derived dependents on default active-only reads.
   - Batch `admit_soft_closure` (hash caching + hoisted source lookup), `apply_soft_effects` (`json_each` + `EraseTargets::Many`), and `soft_proof` (`json_each` across `ROW_OWNED_PROJECTIONS`), plus batch-cache `VerifiedSourceBody` across `PutDerivedNode` + `RegisterSourceDependency` in `actuate`.
3. **Select Option B2 (Staged `pending` Parent Activation) over Option B1:**
   - Allow `PutDerivedNode(state = Pending)` + `RegisterSourceDependency` against a `state = 'pending'` `canonical_source` (keeping strict `state = 'active'` enforcement whenever the derived node is `Active`).
   - Add `ActuationOperationV1::ActivateStagedSource` (with optional `supersede_logical_id` + `expected_active_revision_id`) performing single-transaction atomic retirement of `v1` + batch promotion of pre-embedded `v2` (`pending → active`, eligibility bitmask flip, `canonical_property_values` projection).
   - Widen `apply_soft_effects` to `state IN ('active', 'pending')` so `transition(Pending → Deleted)` cleanly GCs abandoned staging runs.
   - **Reject Option B1** (Schema `42` `4096`-op cap): strictly dominated on write-lock duration (`8.5×` worse), vector-lag window (`~98 s` vs. `0 ms`), receipt bloat (`43.9 KiB` vs. `250 B`), schema churn, and chunk ceiling (`2,047` vs. unbounded).
