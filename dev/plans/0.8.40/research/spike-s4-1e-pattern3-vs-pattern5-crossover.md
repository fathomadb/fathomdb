---
title: Spike S4 — 1E Question 3: Pattern 3 vs. Pattern 5 vs. O1 Best-Window CE Crossover
status: COMPLETE
target_release: 0.8.40
date: 2026-12-29
---

# Spike S4 (`1E` Question 3): Pattern 3 vs. Pattern 5 vs. `O1` Best-Window CE Crossover

Empirical evaluation answering Question 3 of [`parent-chunk-and-scored-text-research-2026-12-17.md`](../../../notes/parent-chunk-and-scored-text-research-2026-12-17.md) on FathomDB `0.8.40` (Schema 41 Path A, Candle CPU default embedder `bge-small-en-v1.5` and default cross-encoder `ms-marco-MiniLM-L-6-v2`, `$0.00` paid API spend, fully offline).

## Executive Verdict & Gate 1 Recommendation

**Gate 1 Recommendation: Adopt Pattern 3 (+ surgical `O9` / `O5` / `O7` completion) for `0.8.40`; keep Pattern 5 stand-off byte-span passages parked for `1.x`.**

1. **Pattern 3 (`M2`) beats `O1` Best-Window CE (`M1-win2` / `M1-win4`) at every tested document length (`1k` through `20k` tokens)** on both accuracy and CPU latency:
   - **Latency:** `M2-g1` (`CollapseOptions::new("parent_id")`) runs in **`138–233 ms` p50**, which is **`4.7×–5.6×` faster** than `M1-win4` (`756–970 ms` p50) and **`2.8×–3.8×` faster** than `M1-win2` (`447–650 ms` p50), because Pattern 3 scores 12 single-window chunks (`~380` tokens each) instead of 24–48 sampled windows with offset-bearing untruncated tokenization.
   - **Retrieval & exact evidence hit rate:** Even at `1k` tokens (where `O1` `win_4` has `100%` span coverage), `M2-g1` lifts rank-1 exact UTF-8 evidence hit rate (`Ev@1`) from `56.7% -> 100.0%` (lexical) and `40.0% -> 80.0%` (paraphrased) because `M1`'s 512-token head-only BGE embedding starves non-head needles in the `0.3 CE + 0.7 RRF` blend. At `4k` and `8k` tokens, `O1` (`win_2` and `win_4`) drops to **`0.0%` `Ev@10`** in both the mid-blind-spot and pre-terminal deep-tail zones (`50%` of the corpus), whereas `M2-g1` sustains **`100.0%` lexical `Ev@10` (`96.7–100.0%` `Ev@1`)** and **`90.0–93.3%` paraphrased `Ev@10`**.
   - **Hard refusal cliff & mixed-corpus blast radius:** On normal technical English prose (`~4.78` bytes/WordPiece token), `O1`'s `64 KiB` pre-tokenization byte bound triggers at **`~13,700` tokens** (well before `16,384` tokens), causing **`100%` `InvalidArgument` refusal** at `20k` tokens (`92.7 KiB`). Critically, because `CeQueryContext::validate_admission` rejects the entire query if *any* candidate in `hits[..pool_n]` exceeds `64 KiB`, **a single `20k`-token document entering the CE pool poisons `O1` queries targeting `1k`-token documents** (`InvalidArgument`), whereas `M2-g1` succeeds and returns the `1k` target at rank 1.
2. **Why Pattern 5 (`M3`) does not justify pre-`1.0` prototyping:**
   - Exact `sqlite_dbstat` measurements across `1k`–`20k` reveal that `M2` is **`1.52×–2.68×`** larger than `M1` (`28.12 MiB` vs. `10.51 MiB` at `20k` tokens / `2.72 MiB` raw corpus text), **not primarily because of child `canonical_nodes.body` or vectors**, but because Schema 41 currently stores **`6×` full copies of corpus text**: `2×` in `canonical_nodes` (parent + chunks), `2×` in `search_index_content`, and `2×` in `search_index_v2_content` (`64.8%` of total `M2-20k` bytes), while **all vectors combined** (`_fathomdb_vector_f32` + `_chunks` + `_row_loc` + `_attrs`) account for only **`11.8%`** (`3.31 MiB`).
   - Consequently, **naive Pattern 5 (`M3a`, omitting only child `canonical_nodes.body`) saves just `8.6%–13.4%`** (`28.12 -> 24.36 MiB` at `20k`) while adding `6.4×–7.7×` relative hydration overhead at `20k` tokens (`435–520 us` vs. `67.8 us` for `K=20` rows due to SQLite's ~23-page overflow chain) and substantial FTS/projection complexity.
   - By contrast, **external-content/contentless FTS5 + kind-scoped FTS exclusion of chunked parents (`P3 + extFTS`) captures `47.1%` storage savings at `20k`** (`28.12 -> 14.87 MiB`, cutting `M2/M1` from `2.68×` to `1.41×`) without stand-off byte-span tables. Full Pattern 5 (`M3b`) adds only an incremental `13.4%` (`14.87 -> 11.11 MiB`) and belongs cleanly on the `1.x` storage track.

---

## 1. Experimental Setup & Controlled Methodology

- **Hardware & Isolation:** AMD Ryzen Threadripper PRO 5945WX (12C/24T), Linux x86_64, release build (`--release --features default-embedder,default-reranker`, CPU Candle pacing per [`ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking.md`](../../../adr/ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking.md)), serialized under `flock /tmp/fathomdb-0.8.40-bench.lock`. Local cached models only (`bge-small-en-v1.5`, `ms-marco-MiniLM-L-6-v2`).
- **Deterministic Multi-Section Corpus:** 5 isolated length buckets (`1k`, `2k`, `4k`, `8k`, `20k` BERT WordPiece tokens, exact counts verified against cached `tokenizer.json`) × `30` structured technical engineering documents per bucket (`150` docs total), composed of `~345–395`-token sections with realistic headings and shared domain vocabulary across distractors:
  - `1k`: avg `1,004` tok (`4.8 KiB`, `3` chunks/doc, `90` chunks total)
  - `2k`: avg `2,125` tok (`10.0 KiB`, `6` chunks/doc, `180` chunks total) — crosses `O1`'s `~1,920`-token 4-window blind-spot threshold
  - `4k`: avg `4,042` tok (`18.9 KiB`, `11` chunks/doc, `330` chunks total)
  - `8k`: avg `7,885` tok (`36.8 KiB`, `21` chunks/doc, `630` chunks total)
  - `20k`: avg `19,888` tok (`92.7 KiB`, `52` chunks/doc, `1,560` chunks total) — crosses both `O1`'s `64 KiB` and `16,384`-token hard cliffs
- **Deterministic 3-Zone Needle Placement (identical 30 gold needles across all 5 buckets):**
  - **Head (`0–512` tok, `n=10`):** Section 1 (`doc-00..09`), inside both BGE's 512-token dense window and `O1` Window 0.
  - **Mid-blind-spot (`n=10`):** `doc-10..19`, placed in the inter-window zone (`~450–600` tok at `1k`, `~760–1,500` tok at `2k`, `~1,900–2,300` tok at `4k`, `~3,800–4,200` tok at `8k`, `~4,600–5,000` tok at `20k`).
  - **Deep tail (`n=10`):** Split cleanly to avoid penalizing `O1`'s terminal window unfairly — `5` docs in **pre-terminal deep tail** (`~78–84%` of doc length, `doc-20..24`) and `5` docs in **terminal tail** (`92–99%`, final section, `doc-25..29`, covered by `O1`'s terminal window through `8k`).
- **Two Paired Query Sets (`60` queries/bucket = `300` evaluated queries per mode):**
  - **Lexical (`30`):** Distinct needle keywords + domain identifiers (reliably surfaced by FTS5 into the CE pool).
  - **Paraphrased (`30`):** Low-lexical-overlap natural semantic paraphrases testing head-only 512-token BGE blindness vs. per-chunk dense indexing.
- **Evaluated Retrieval & Storage Architectures (`rerank_depth = 12`, `pool_n = 12`, `alpha = 0.3`, `limit = 10`, `pack_evidence` budget = `8,192` bytes):**
  - **`M1-head`:** `1×` single canonical node (`kind="document"`), default `head_v1` CE (`ce_windows = None`, `12` pairs).
  - **`M1-win2`:** `1×` single canonical node + `O1` `CeWindowOptions { max_windows: 2, max_total_pairs: 24 }`, evidence via `resolve_evidence` + `map_ce_winner_to_evidence` + `pack_evidence`.
  - **`M1-win4`:** `1×` single canonical node + `O1` `CeWindowOptions { max_windows: 4, max_total_pairs: 48 }`, evidence via `resolve_evidence` + `map_ce_winner_to_evidence` + `pack_evidence`.
  - **`M2-g1` / `M2-g2` (Pattern 3):** Canonical parent (`kind="document"`) + derived child chunks (`kind="chunk"`, clean scored `body`, inline `properties = {parent_id, byte_start, byte_end, section}`, `parent_id` declared `Filterable`, vector projection scoped to `kinds: ["chunk"]`, `RegisterSourceDependency` via `Engine::actuate`), queried with `SearchFilter { kind: Some("chunk") }` and `CollapseOptions::new("parent_id").with_max_per_group(1 | 2)`.
  - **`M3` (Pattern 5 Analytical + Micro-Benchmark):** Exact `sqlite_dbstat` byte accounting from checkpointed (`PRAGMA wal_checkpoint(TRUNCATE)`) `M1`/`M2` DBs plus 400-iteration warm-cache hydration micro-benchmarks (`K=10` and `K=20`) comparing direct child `SELECT body` vs. parent-blob full-read + Rust UTF-8 slice vs. SQLite `substr(CAST(body AS BLOB), start+1, len)`.

---

## 2. Crossover Matrix by Document Length & Query Type

Exact UTF-8 evidence hit (`Ev@1` / `Ev@10`) requires that `pack_evidence(budget_bytes = 8192)` emits an `Emitted` span whose canonical `[source_start_byte, source_end_byte)` overlaps `>= 50%` of the gold needle's canonical UTF-8 byte range (and for `M1-win2`/`M1-win4`, that `map_ce_winner_to_evidence` succeeds). Note: `M1-head` has no `winner_span`, so at `>= 2k` (`>= 10.0 KiB`) packing the full body returns `BudgetExceeded` (`Ev@1 = Ev@10 = 0.000`).

### 2.1 Lexical Queries (`n = 30` per bucket)

| Bucket | Mode | Refusal | Recall@10 | nDCG@10 | Ev@1 | Ev@10 | p50 (ms) | p95 (ms) | CE Pairs |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `1k` (`1,004` tok) | `M1-head` | `0.0%` | `1.000` | `0.752` | `0.567` | `1.000` | `221.0` | `332.7` | `11.9` |
| `1k` (`1,004` tok) | `M1-win2` | `0.0%` | `1.000` | `0.792` | `0.567` | `0.967` | `447.9` | `473.2` | `23.9` |
| `1k` (`1,004` tok) | `M1-win4` | `0.0%` | `1.000` | `0.792` | `0.567` | `0.967` | `762.7` | `794.2` | `47.7` |
| `1k` (`1,004` tok) | `M2-g1` | `0.0%` | `1.000` | **`1.000`** | **`1.000`** | **`1.000`** | **`141.9`** | **`181.8`** | `12.0` |
| `1k` (`1,004` tok) | `M2-g2` | `0.0%` | `1.000` | **`1.000`** | **`1.000`** | **`1.000`** | **`137.4`** | **`147.0`** | `12.0` |
| `2k` (`2,125` tok) | `M1-head` | `0.0%` | `1.000` | `0.703` | `0.000` | `0.000` | `207.9` | `221.4` | `12.0` |
| `2k` (`2,125` tok) | `M1-win2` | `0.0%` | `1.000` | `0.747` | `0.467` | `0.633` | `457.0` | `467.5` | `23.9` |
| `2k` (`2,125` tok) | `M1-win4` | `0.0%` | `1.000` | `0.778` | `0.567` | `0.967` | `775.5` | `801.7` | `47.9` |
| `2k` (`2,125` tok) | `M2-g1` | `0.0%` | `1.000` | **`0.981`** | **`0.967`** | **`1.000`** | **`158.6`** | **`178.3`** | `12.0` |
| `2k` (`2,125` tok) | `M2-g2` | `0.0%` | `1.000` | **`0.981`** | **`0.967`** | **`1.000`** | **`151.6`** | **`178.6`** | `12.0` |
| `4k` (`4,042` tok) | `M1-head` | `0.0%` | `1.000` | `0.716` | `0.000` | `0.000` | `210.9` | `227.0` | `12.0` |
| `4k` (`4,042` tok) | `M1-win2` | `0.0%` | `1.000` | `0.739` | `0.400` | `0.500` | `522.0` | `531.9` | `23.9` |
| `4k` (`4,042` tok) | `M1-win4` | `0.0%` | `1.000` | `0.739` | `0.400` | `0.500` | `834.9` | `852.4` | `47.9` |
| `4k` (`4,042` tok) | `M2-g1` | `0.0%` | `1.000` | **`0.988`** | **`0.967`** | **`1.000`** | **`170.9`** | **`179.7`** | `12.0` |
| `4k` (`4,042` tok) | `M2-g2` | `0.0%` | `1.000` | **`0.988`** | **`0.967`** | **`1.000`** | **`165.8`** | **`178.0`** | `12.0` |
| `8k` (`7,885` tok) | `M1-head` | `0.0%` | `1.000` | `0.725` | `0.000` | `0.000` | `211.1` | `225.8` | `12.0` |
| `8k` (`7,885` tok) | `M1-win2` | `0.0%` | `1.000` | `0.745` | `0.400` | `0.500` | `647.9` | `666.8` | `23.9` |
| `8k` (`7,885` tok) | `M1-win4` | `0.0%` | `1.000` | `0.745` | `0.400` | `0.500` | `970.2` | `989.4` | `47.9` |
| `8k` (`7,885` tok) | `M2-g1` | `0.0%` | `1.000` | **`1.000`** | **`1.000`** | **`1.000`** | **`172.0`** | **`201.7`** | `12.0` |
| `8k` (`7,885` tok) | `M2-g2` | `0.0%` | `1.000` | **`1.000`** | **`1.000`** | **`1.000`** | **`163.5`** | **`200.9`** | `12.0` |
| `20k` (`19,888` tok) | `M1-head` | `0.0%` | `1.000` | `0.720` | `0.000` | `0.000` | `209.2` | `220.5` | `12.0` |
| `20k` (`19,888` tok) | `M1-win2` | **`100.0%`** | `0.000` | `0.000` | `0.000` | `0.000` | `64.8`* | `67.6`* | `0.0` |
| `20k` (`19,888` tok) | `M1-win4` | **`100.0%`** | `0.000` | `0.000` | `0.000` | `0.000` | `64.9`* | `70.3`* | `0.0` |
| `20k` (`19,888` tok) | `M2-g1` | `0.0%` | **`1.000`** | **`1.000`** | **`1.000`** | **`1.000`** | **`217.1`** | **`264.0`** | `12.0` |
| `20k` (`19,888` tok) | `M2-g2` | `0.0%` | **`1.000`** | **`1.000`** | **`1.000`** | **`1.000`** | **`198.4`** | **`235.0`** | `12.0` |

Note (*): At `20k`, `M1-win2` and `M1-win4` fail fast with `EngineError::InvalidArgument` after RRF candidate hydration (`~65 ms`), performing `0` CE forward passes.

### 2.2 Paraphrased / Low-Lexical-Overlap Semantic Queries (`n = 30` per bucket)

| Bucket | Mode | Refusal | Recall@10 | nDCG@10 | Ev@1 | Ev@10 | p50 (ms) | p95 (ms) | CE Pairs |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `1k` (`1,004` tok) | `M1-head` | `0.0%` | `1.000` | `0.619` | `0.367` | `1.000` | `221.5` | `319.6` | `12.0` |
| `1k` (`1,004` tok) | `M1-win2` | `0.0%` | `1.000` | `0.634` | `0.367` | `0.967` | `448.5` | `466.0` | `24.0` |
| `1k` (`1,004` tok) | `M1-win4` | `0.0%` | `1.000` | `0.652` | `0.400` | `0.967` | `762.4` | `793.5` | `48.0` |
| `1k` (`1,004` tok) | `M2-g1` | `0.0%` | `1.000` | **`0.889`** | **`0.800`** | **`0.967`** | **`138.1`** | **`169.9`** | `12.0` |
| `2k` (`2,125` tok) | `M1-head` | `0.0%` | `0.967` | `0.600` | `0.000` | `0.000` | `207.8` | `220.2` | `12.0` |
| `2k` (`2,125` tok) | `M1-win2` | `0.0%` | `0.967` | `0.603` | `0.267` | `0.600` | `446.5` | `462.6` | `24.0` |
| `2k` (`2,125` tok) | `M1-win4` | `0.0%` | `0.967` | `0.606` | `0.267` | `0.833` | `755.7` | `790.6` | `48.0` |
| `2k` (`2,125` tok) | `M2-g1` | `0.0%` | **`1.000`** | **`0.868`** | **`0.767`** | **`0.933`** | **`157.7`** | **`176.1`** | `12.0` |
| `4k` (`4,042` tok) | `M1-head` | `0.0%` | `0.967` | `0.569` | `0.000` | `0.000` | `211.5` | `223.1` | `12.0` |
| `4k` (`4,042` tok) | `M1-win2` | `0.0%` | `0.967` | `0.573` | `0.233` | `0.467` | `505.1` | `516.4` | `24.0` |
| `4k` (`4,042` tok) | `M1-win4` | `0.0%` | `0.967` | `0.573` | `0.233` | `0.400` | `807.1` | `836.7` | `48.0` |
| `4k` (`4,042` tok) | `M2-g1` | `0.0%` | `0.967` | **`0.823`** | **`0.667`** | **`0.900`** | **`172.1`** | **`180.8`** | `12.0` |
| `8k` (`7,885` tok) | `M1-head` | `0.0%` | `0.967` | `0.578` | `0.000` | `0.000` | `211.3` | `223.1` | `12.0` |
| `8k` (`7,885` tok) | `M1-win2` | `0.0%` | `0.967` | `0.573` | `0.233` | `0.500` | `650.1` | `664.3` | `24.0` |
| `8k` (`7,885` tok) | `M1-win4` | `0.0%` | `0.967` | `0.572` | `0.233` | `0.467` | `964.2` | `993.5` | `48.0` |
| `8k` (`7,885` tok) | `M2-g1` | `0.0%` | `0.967` | **`0.825`** | **`0.667`** | **`0.933`** | **`193.0`** | **`199.8`** | `12.0` |
| `20k` (`19,888` tok) | `M1-head` | `0.0%` | `0.967` | `0.553` | `0.000` | `0.000` | `210.9` | `216.0` | `12.0` |
| `20k` (`19,888` tok) | `M1-win2` | **`100.0%`** | `0.000` | `0.000` | `0.000` | `0.000` | `64.7`* | `67.7`* | `0.0` |
| `20k` (`19,888` tok) | `M1-win4` | **`100.0%`** | `0.000` | `0.000` | `0.000` | `0.000` | `64.5`* | `67.6`* | `0.0` |
| `20k` (`19,888` tok) | `M2-g1` | `0.0%` | **`1.000`** | **`0.836`** | **`0.633`** | **`1.000`** | **`233.0`** | **`245.9`** | `12.0` |

Note: `M2-g2` (`max_per_group = 2`) matched `M2-g1` on every accuracy metric (`Recall@10`, `nDCG@10`, `Ev@1`, `Ev@10`) across all 5 buckets and query sets, with `p50` within `0–19 ms` (`137.8–216.4 ms`).

### 2.3 Per-Zone Diagnosis (`Head` vs. `Mid-Blind-Spot` vs. `Deep Tail`)

| Bucket | Zone | `M1-win2` Ev@1 / Ev@10 (Lex \| Para) | `M1-win4` Ev@1 / Ev@10 (Lex \| Para) | `M2-g1` Ev@1 / Ev@10 (Lex \| Para) |
| --- | --- | --- | --- | --- |
| `1k` | `head` (`n=10`) | `1.00 / 1.00` \| `0.60 / 0.90` | `1.00 / 1.00` \| `0.70 / 0.90` | `1.00 / 1.00` \| `0.70 / 1.00` |
| `1k` | `mid_blind_spot` (`n=10`) | `0.40 / 0.90` \| `0.30 / 1.00` | `0.40 / 0.90` \| `0.30 / 1.00` | **`1.00 / 1.00` \| `0.80 / 0.90`** |
| `1k` | `deep_tail_pre` (`n=5`) | `0.20 / 1.00` \| `0.20 / 1.00` | `0.20 / 1.00` \| `0.20 / 1.00` | **`1.00 / 1.00` \| `1.00 / 1.00`** |
| `1k` | `deep_tail_term` (`n=5`) | `0.40 / 1.00` \| `0.20 / 1.00` | `0.40 / 1.00` \| `0.20 / 1.00` | **`1.00 / 1.00` \| `0.80 / 1.00`** |
| `2k` | `head` (`n=10`) | `1.00 / 1.00` \| `0.60 / 0.90` | `1.00 / 1.00` \| `0.60 / 0.80` | `1.00 / 1.00` \| `0.70 / 0.90` |
| `2k` | `mid_blind_spot` (`n=10`) | **`0.00 / 0.00` \| `0.00 / 0.00`** | `0.30 / 1.00` \| `0.00 / 0.90` | **`0.90 / 1.00` \| `0.80 / 0.90`** |
| `4k` | `head` (`n=10`) | `1.00 / 1.00` \| `0.60 / 0.90` | `1.00 / 1.00` \| `0.60 / 0.80` | `1.00 / 1.00` \| `0.60 / 0.80` |
| `4k` | `mid_blind_spot` (`n=10`) | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`0.90 / 1.00` \| `0.60 / 0.90`** |
| `4k` | `deep_tail_pre` (`n=5`) | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`1.00 / 1.00` \| `1.00 / 1.00`** |
| `4k` | `deep_tail_term` (`n=5`) | `0.40 / 1.00` \| `0.20 / 1.00` | `0.40 / 1.00` \| `0.20 / 0.80` | **`1.00 / 1.00` \| `0.60 / 1.00`** |
| `8k` | `mid_blind_spot` (`n=10`) | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`1.00 / 1.00` \| `0.70 / 0.90`** |
| `8k` | `deep_tail_pre` (`n=5`) | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`0.00 / 0.00` \| `0.00 / 0.00`** | **`1.00 / 1.00` \| `1.00 / 1.00`** |
| `8k` | `deep_tail_term` (`n=5`) | `0.40 / 1.00` \| `0.20 / 1.00` | `0.40 / 1.00` \| `0.20 / 0.80` | **`1.00 / 1.00` \| `0.60 / 1.00`** |
| `20k` | `all zones` (`n=30`) | **`0.00 / 0.00` (100% refused)** | **`0.00 / 0.00` (100% refused)** | **`1.00 / 1.00` \| `0.63 / 1.00`** |

Key mechanism confirmed by the `head` control row: when gold evidence sits inside `[0, 512)` tokens, `M1-win2`, `M1-win4`, and `M2-g1` tie (`1.00 / 1.00` lexical). The instant gold evidence moves past token 512, `M1` suffers a **double failure**: (1) BGE head-truncation drops dense RRF rank (cutting `Ev@1` from `1.00` to `0.20–0.40` even when `O1`'s terminal window catches the span), and (2) beyond `~1,920` tokens (`~970` for `win_2`), uniform window gaps blind `O1` completely (`0.00` `Ev@10`).

---

## 3. `O1` Hard Refusal Cliff & Mixed-Corpus Blast Radius

Direct single-document probes against `CeWindowOptions { max_windows: 4, max_total_pairs: 20 }` and `max_windows: 2`:

| Probe Document | WordPiece Tokens | UTF-8 Bytes | `O1` (`win_2` & `win_4`) Outcome | Exact Error |
| --- | --- | --- | --- | --- |
| `10k` prose | `10,012` | `46.83 KiB` | PASS | — |
| `13.4k_under64k` prose | `13,058` | `61.01 KiB` | PASS | — |
| `14.1k_over64k` prose | `13,803` | **`64.52 KiB`** | **REFUSED (`InvalidArgument`)** | `CE window query/body byte bound exceeded` |
| `17k_over16384tok` prose | `16,922` | `79.13 KiB` | **REFUSED (`InvalidArgument`)** | `CE window query/body byte bound exceeded` |
| `compact_under64k_over16k` | **`16,699`** | `33.71 KiB` | **REFUSED (`InvalidArgument`)** | `CE window body exceeds 16384 tokens` |

**Mixed-Corpus Blast Radius (`29` × `1k`-token docs + `1` × `20k`-token doc):** Querying for `doc-00` (`1k` tokens, `4.8 KiB`) when the single `20k`-token doc enters the top-15 candidate pool:

- `M1-head`: **PASS** (truncates silently at 512 tokens, no `winner_span`).
- `M1-win4`: **FAIL (`InvalidArgument: CE window query/body byte bound exceeded`)** — one oversized candidate in `hits[..pool_n]` aborts the entire query (`rerank/observed.rs:177`).
- `M2-g1` (Pattern 3): **PASS** — returns `doc-00` chunk at rank 1 with exact UTF-8 byte-span evidence.

---

## 4. Ingest Amplification, Exact `sqlite_dbstat` Breakdown & Pattern 5 (`M3`) Storage Model

### 4.1 Ingest Write & CPU Embedding Drain Times (`30` docs per bucket)

| Bucket | Chunks | `M1` Write / Drain | `M2` Write / Drain | `M2 / M1` Drain Ratio | `M2` `actuate` Batches/Doc (`<=128` ops) | `M1` DB (`MiB`) | `M2` DB (`MiB`) | `M2 / M1` DB Size |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `1k` | `90` | `57.5 ms` / `12.89 s`* | `274.5 ms` / `11.11 s` | `0.86×`* | `1` (`7` ops) | `1.47` | `2.24` | `1.52×` |
| `2k` | `180` | `52.7 ms` / `7.63 s` | `439.0 ms` / `21.65 s` | `2.84×` | `1` (`13` ops) | `2.11` | `3.93` | `1.86×` |
| `4k` | `330` | `74.3 ms` / `8.06 s` | `779.7 ms` / `40.15 s` | `4.98×` | `1` (`23` ops) | `3.06` | `6.65` | `2.17×` |
| `8k` | `630` | `113.1 ms` / `7.96 s` | `1.38 s` / `74.28 s` | `9.33×` | `1` (`43` ops) | `4.78` | `11.79` | `2.46×` |
| `20k` | `1,560` | `201.8 ms` / `7.92 s` | `3.64 s` / `192.42 s` | `24.31×` | `1` (`105` ops)† | `10.53` | `28.16` | `2.68×` |

Notes:

- (`*`) `M1-1k` drain included first-process cold model load (`~5 s`); steady-state CPU BGE drain is `~265 ms/doc` for `M1` (512-tok head) and `~118–123 ms/chunk` for `M2` (`~380`-tok chunks).
- (`†`) Each derived chunk requires `2` actuation ops (`PutDerivedNode` + `RegisterSourceDependency`), so `1 + 2K <= 128` caps single-batch atomic ingest at `K <= 63` chunks (`~24k` tokens); larger documents split across multiple `Engine::actuate` batches (confirming `1E` Question 2's `O5` batch-cap pressure).

### 4.2 Exact `sqlite_dbstat` Per-Table Breakdown (`KiB`, post-`TRUNCATE` checkpoint)

| Bucket | Mode | Total (`KiB`) | `canonical_nodes` | `search_index_content` | `search_index_v2_content` | FTS Postings (`v1+v2`) | Vectors (`f32+chunks+loc+attrs`) | `cpv` | Prov/Deps/Rcpt | Schema+Other | Vector % | `6×` Body Copy % |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `1k` | `M1` | `1,504` | `192` | `152` | `152` | `352` | `76` (`64+4+4+4`) | `16` | `100` | `464` | `5.1%` | `33.0%` (`3×`) |
| `1k` | `M2` | `2,288` | `400` | `340` | `340` | `376` | `204` (`188+8+4+4`) | `16` | `148` | `464` | `8.9%` | `47.2%` |
| `2k` | `M1` | `2,160` | `384` | `336` | `340` | `444` | `76` (`64+4+4+4`) | `16` | `100` | `464` | `3.5%` | `49.1%` (`3×`) |
| `2k` | `M2` | `4,008` | `736` | `668` | `668` | `776` | `392` (`368+16+4+4`) | `32` | `248` | `488` | `9.8%` | `51.7%` |
| `4k` | `M1` | `3,128` | `640` | `604` | `604` | `624` | `76` (`64+4+4+4`) | `16` | `100` | `464` | `2.4%` | `59.1%` (`3×`) |
| `4k` | `M2` | `6,792` | `1,400` | `1,324` | `1,324` | `1,104` | `728` (`676+36+12+4`) | `44` | `356` | `512` | `10.7%` | `59.6%` |
| `8k` | `M1` | `4,888` | `1,152` | `1,116` | `1,116` | `848` | `76` (`64+4+4+4`) | `16` | `100` | `464` | `1.6%` | `69.2%` (`3×`) |
| `8k` | `M2` | `12,044` | `2,640` | `2,400` | `2,400` | `2,004` | `1,368` (`1,272+64+16+16`) | `64` | `596` | `572` | `11.4%` | `61.8%` |
| `20k` | `M1` | `10,764` | `2,840` | `2,804` | `2,804` | `1,660` | `76` (`64+4+4+4`) | `16` | `100` | `464` | `0.7%` | `78.5%` (`3×`) |
| `20k` | `M2` | `28,800` | `6,764` | `5,956` | `5,956` | `4,584` | `3,392` (`3,184+148+32+28`) | `132` | `1,308` | `708` | **`11.8%`** | **`64.8%`** |

### 4.3 Analytical Pattern 5 (`M3`) Storage Savings Decomposition

Using the exact `dbstat` table totals above (accounting for `48 bytes/chunk` stand-off pointer metadata `(parent_cursor, start_byte, end_byte)`):

| Bucket | Raw Text | `M1` DB | `M2` DB (Current P3) | **`M3a`: Stand-Off `canonical_nodes` Body Only** | **`P3 + extFTS`: External-Content FTS5 + No Parent FTS (No Stand-Off)** | **`M3b`: Full Pattern 5 (`M3a` + `extFTS`)** |
| --- | --- | --- | --- | --- | --- | --- |
| `1k` | `144 KiB` | `1,504 KiB` | `2,288 KiB` (`15.9×` raw) | `2,084 KiB` (**`-8.9%`**) | `1,584 KiB` (**`-30.8%`**) | `1,380 KiB` (**`-39.7%`**) |
| `2k` | `300 KiB` | `2,160 KiB` | `4,008 KiB` (`13.3×` raw) | `3,664 KiB` (**`-8.6%`**) | `2,340 KiB` (**`-41.6%`**) | `1,996 KiB` (**`-50.2%`**) |
| `4k` | `567 KiB` | `3,128 KiB` | `6,792 KiB` (`12.0×` raw) | `6,047 KiB` (**`-11.0%`**) | `3,664 KiB` (**`-46.1%`**) | `2,919 KiB` (**`-57.0%`**) |
| `8k` | `1,104 KiB` | `4,888 KiB` | `12,044 KiB` (`10.9×` raw) | `10,586 KiB` (**`-12.1%`**) | `6,396 KiB` (**`-46.9%`**) | `4,938 KiB` (**`-59.0%`**) |
| `20k` | `2,781 KiB` | `10,764 KiB` | `28,800 KiB` (`10.4×` raw) | `24,949 KiB` (**`-13.4%`**) | `15,228 KiB` (**`-47.1%`**) | `11,377 KiB` (**`-60.5%`**) |

**Critical Storage Takeaway:** Schema 41 maintains two full-content FTS5 tables (`search_index` + `search_index_v2`) and indexes both `"document"` parents and `"chunk"` children in both. As a result, **`78%` of the recoverable text bloat in `M2-20k` (`13.25 MiB` of `17.01 MiB`) sits in FTS5 shadow `_content` tables and double-indexed parent FTS postings**, not in child `canonical_nodes.body` (`3.76 MiB`). Stripping child `canonical_nodes.body` alone (`M3a`) buys only **`13.4%`** savings at `20k`, while external-content FTS5 + kind-scoped FTS (`P3 + extFTS`) captures **`47.1%`** with zero stand-off byte-span engine machinery. Meanwhile, `canonical_property_values` (`132 KiB`, `0.46%`) and `_fathomdb_vector_chunk_attrs` (`28 KiB`, `0.10%`) prove that Schema 41 inline `properties` + `Filterable` `parent_id` cost essentially zero storage.

### 4.4 Micro-Benchmark: Direct Child Hydration (`M2`) vs. Stand-Off Parent Byte-Slice (`M3`)

Measured directly on the populated `M2` SQLite databases (warm page cache, `400` iterations after `40` warmup iterations, selecting chunks at the 2/3 depth of `K` distinct parents so SQLite overflow page chains are realistically traversed; all three methods verified byte-identical):

| Bucket | Avg Parent Size | `K` Rows | `M2` Direct Child `p50` / `p95` (`us`) | `M3-full` Parent Read + Rust Slice `p50` / `p95` (`us`) | `M3-substr` SQLite `substr(BLOB)` `p50` / `p95` (`us`) | `M3-substr / M2` | Share of Query `p50` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `1k` | `4.8 KiB` | `10` | `32.9` / `33.6` | `45.8` / `47.1` (`1.39×`) | `44.4` / `45.4` | `1.35×` | `< 0.03%` |
| `1k` | `4.8 KiB` | `20` | `65.5` / `69.6` | `91.9` / `96.8` (`1.40×`) | `89.0` / `93.8` | `1.36×` | `< 0.06%` |
| `2k` | `10.0 KiB` | `10` | `32.7` / `33.8` | `56.6` / `61.8` (`1.73×`) | `52.9` / `57.5` | `1.62×` | `< 0.03%` |
| `2k` | `10.0 KiB` | `20` | `65.2` / `69.2` | `112.0` / `117.5` (`1.72×`) | `106.3` / `112.8` | `1.63×` | `< 0.07%` |
| `4k` | `18.9 KiB` | `10` | `33.3` / `33.9` | `77.6` / `83.7` (`2.33×`) | `69.8` / `74.9` | `2.09×` | `< 0.04%` |
| `4k` | `18.9 KiB` | `20` | `66.9` / `70.9` | `156.3` / `162.8` (`2.33×`) | `140.4` / `147.6` | `2.10×` | `< 0.08%` |
| `8k` | `36.8 KiB` | `10` | `32.6` / `32.8` | `120.9` / `128.2` (`3.71×`) | `105.5` / `110.9` | `3.23×` | `< 0.06%` |
| `8k` | `36.8 KiB` | `20` | `65.5` / `71.2` | `246.3` / `252.7` (`3.76×`) | `214.1` / `220.3` | `3.27×` | `< 0.12%` |
| `20k` | `92.7 KiB` | `10` | `33.5` / `34.3` | `255.9` / `263.2` (`7.64×`) | `215.1` / `222.2` | `6.43×` | `< 0.10%` |
| `20k` | `92.7 KiB` | `20` | `67.8` / `71.8` | `520.4` / `530.1` (`7.67×`) | `435.3` / `442.3` | `6.42×` | `< 0.21%` |

**Hydration Law:** Direct child-body reads (`M2`) stay **`O(1)` flat at `~3.3 us/row`** (`65–68 us` for `K=20`) across all document sizes because `~1.8 KiB` chunks reside inline on single 4 KiB B-tree leaf pages. Stand-off parent slicing (`M3`) scales linearly with parent length (`1.36× -> 6.42×` for `substr`, `1.40× -> 7.67×` for full-read + Rust slice) because SQLite must traverse singly-linked overflow page chains (`~23` pages per `93 KiB` parent). In warm cache, the absolute penalty (`+0.37–0.45 ms` at `20k`, `K=20`) is negligible relative to `~200 ms` CPU CE inference (`< 0.25%`), though on cold disk-bound corpora `20` parent lookups touch up to `~460` random 4 KiB overflow pages vs. `20` leaf pages for `M2`.

---

## 5. Concrete Gate 1 Decision & Sequencing

| Length Regime | Recommended Architecture | Empirical Basis |
| --- | --- | --- |
| **`<= 512` tokens** | `1×` single canonical node (`M1-head`) | Entire body fits in BGE + CE single window; zero chunking overhead. |
| **`512` – `1,920` tokens** (homogeneous, latency-tolerant, lexical-heavy) | `M1` + `O1` (`win_2` up to `~1k`, `win_4` up to `~1.9k`) *optional*; **Pattern 3 (`M2`) preferred whenever rank-1 precision, semantic recall, or `< 200 ms` CPU p50 matters** | At `1k–2k`, `M2-g1` is `4.9×–5.4×` faster than `M1-win4` and `+40–50 pp` higher on `Ev@1` while costing only `1.52×–1.86×` DB bytes. |
| **`> 1,920` tokens** or **any mixed-length corpus containing `> 64 KiB` docs** | **Pattern 3 (`M2`) mandatory** | `O1` `win_4` blind spots drop mid/deep-tail `Ev@10` to `0.0%` by `4k` tokens, hit `100%` `InvalidArgument` refusal above `~13.7k` tokens (`64 KiB`), and poison short-doc queries in mixed corpora. |

### Actionable Scope Split

1. **`0.8.40` (Ship Now — Pattern 3 Completion):**
   - Complete Pattern 3 surgically via `O9` (inline `properties` scored-text separation), `O5` (raising `Engine::actuate`'s `128`-op cap so `> 63`-chunk documents ingest in a single atomic transaction), and `O7` (atomic parent-scoped stale-child retirement).
   - Document `O1`'s exact operational envelope (`<= 1,920` tokens for full `win_4` coverage, hard refusal at `64 KiB` / `~13.7k` prose tokens, and mixed-corpus `InvalidArgument` blast radius) so callers know when to switch to Pattern 3.
2. **`0.9.x` / `1.x` Storage Track (Before Pattern 5):**
   - Prioritize **external-content/contentless FTS5 + kind-scoped FTS opt-out for chunked canonical parents** (`P3 + extFTS`), which captures **`47.1%` DB size reduction** (`2.68× -> 1.41×` of `M1`) without changing the `canonical_nodes` data model or adding stand-off hydration/trigger complexity.
   - Keep **Pattern 5 stand-off byte-span rows** parked for `1.x`, where its incremental `13.4%` (`~3.8 MiB` per `2.7 MiB` raw corpus at `20k`) savings and single-target GDPR erasure simplicity can be weighed against cold-cache overflow-page I/O on multi-GB corpora.
