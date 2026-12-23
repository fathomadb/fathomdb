# FathomDB Benchmarks (0.8.35)

This page records the audited competitive, cross-SDK, and hardware-matrix benchmark results for FathomDB `0.8.35` (frozen Schema `40` surface). Every metric below is traced to an audited `execution.json` / `result.json` / `summary.json` receipt.

## Hardware & Test Environment

| Host | CPU / SoC | RAM | GPU / Accelerator | OS / Runtime |
| --- | --- | --- | --- | --- |
| `windchill3` (x86_64) | AMD Ryzen Threadripper PRO 5945WX (12-Core / 24-thread) | 62.6 GiB (`62.643 GiB`) | NVIDIA GeForce RTX 3090 (`GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`, driver `580.196.07`) | Linux x86_64 |
| Jetson Orin (`10.83.10.13`) | NVIDIA Jetson Orin (`aarch64` Tegra) | 64 GiB Unified LPDDR5 (`AGX Orin 64 GB`) | Orin Integrated Ampere GPU | Ubuntu 22.04 / L4T R36 |

- **Clean-commit & binary provenance:** All CPU Track 1 and CPU Track 4 runs were re-executed on clean `0.8.35` commit `2144c419d` (`dirty: false`) with `0.8.35` binaries. RTX 3090, Jetson Orin, and Track 2/3 runs were executed on the frozen pre-bump `0.8.34` surface/binaries (same Schema `40` engine surface prior to the `0.8.35` version bump); additionally, `experiments/sdk_benchmark.py` emits `"source_provenance": "unverified"` on Track 4 `result.json` records because the runner does not yet embed a cryptographic source-build attestation in per-cell result receipts.
- **Standing tripwire `T1` (512-wordpiece cut):** Long-context Track 1 and Track 2 runs embed documents using the default embedder's 512-wordpiece token window; evidence located past the 512-wordpiece boundary is not represented in dense vector embeddings unless chunked or matched via FTS/graph edges.

---

## Track 1 — Embedded Retrieval & Evidence Sufficiency

Executed on `windchill3` (CPU-only, commit `2144c419d`, `dirty: false`) comparing `fathomdb_track1`, `lancedb_track1`, `sqlite_fts5`, and `sqlite_vec_stack`.

### Design-Controls (`design-controls-5class`, `5` queries, `$0` extractive)

> **Qualification Notice (Pre-`0.8.38` Evidence-Blind Judge):** Historical `Grounded` and `Attribution` values in this Track 1 table (`design-controls-5class` `$0` dry-run) and in `track1-dc-live-smoke` below were produced under the pre-`0.8.38` judge prompt (`legacy_no_evidence_v1`), which did not receive retrieved evidence passages or cited document IDs. Those historical `Grounded` and `Attribution` figures are therefore **legacy-unqualified** and withdrawn as grounding/citation verification claims pending replacement runs under `evidence_and_citations_v2_live`. Retrieval IR (`Recall@5`, `Recall@10`, `nDCG@10`, `MRR`, `Exact Citation`), `Accuracy`, `F1`, latency, and RSS remain valid.

| Adapter | Recall@5 | Recall@10 | nDCG@10 | MRR | Exact Citation | Accuracy | F1 | Grounded (legacy-unqualified) | Attribution (legacy-unqualified) | Temporal | p50 (ms) | Peak RSS (MiB) | `config_sha256` / `result_sha256` (ret & ans) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `fathomdb_track1` (hybrid) | `0.80` | `0.80` | `0.80` | `0.80` | `0.60` | `0.80` | `0.3257` | `1.00` (legacy-unqualified) | `1.00` (legacy-unqualified) | `0.80` | `67.18` (ret) / `69.69` (ans) | `301.3` | ret `289a146157a7` / `8aa7d1222bb5`; ans `2e00d82acdf8` / `4d0890c9e5f0` |
| `lancedb_track1` (hybrid) | `0.80` | `0.80` | `0.7262` | `0.70` | `0.40` | `0.80` | `0.3326` | `1.00` (legacy-unqualified) | `1.00` (legacy-unqualified) | `0.80` | `2.43` (ret) / `2.42` (ans) | `187.6` | ret `c10484493321` / `3e1cbbe2767d`; ans `2461744e5ba4` / `d9e5558fa0a7` |
| `sqlite_fts5` | `0.80` | `0.80` | `0.7262` | `0.70` | `0.40` | `0.80` | `0.4344` | `1.00` (legacy-unqualified) | `1.00` (legacy-unqualified) | `0.80` | `0.064` | `22.1` | ret `d76426017de6` / `e5494bd789a0`; ans `84e10ca6eb2d` / `4e0d3bce871b` |
| `sqlite_vec_stack` (hybrid) | `0.80` | `0.80` | `0.7262` | `0.70` | `0.40` | `0.80` | `0.3326` | `1.00` (legacy-unqualified) | `1.00` (legacy-unqualified) | `0.80` | `0.228` (ans) | `35.4` | ret `3f952f9e5860` / `57a6bd2dd1f0`; ans `b8cf07bd8285` / `19dc3a8872dd` |

All adapters recorded `0` scope-isolation violations.

- **Live LLM Smoke (`track1-dc-live-smoke`, `gemini-4-hydrogen`, `5` queries):** `accuracy = 0.8`, `f1 = 0.5575`, `grounded_rate = 0.6` *(legacy-unqualified pre-`0.8.38` judge; withdrawn pending rerun)*, `attribution_rate = 0.2` *(legacy-unqualified pre-`0.8.38` judge; withdrawn pending rerun)*, `temporal_correctness = 0.8`, `cost_usd = $0.0124775` (`965.0` tokens/verified answer, `p50_ms = 65.86`, `p95_ms = 68.43`, `answer_ms = 2139.28`, `judge_ms = 5720.85`; `config_sha256 = 5d151458bfd1`, `result_sha256 = b736b814e675`).
- **`HITL-03` Corpus Availability Disclosure:** `design-controls-5class` is a held-out 7-item, 5-query corpus (`corpus_sha256 = c1b78ece78ca...`, `queries_sha256 = cee9bec3f9c7...`) not committed verbatim with FathomDB for external reproduction.

### NFCorpus Latency (`3633` docs, `323` queries) & Scale Latency (`10k` / `50k` / `100k`, `100` queries)

| Workload | Adapter | Queries | p50 (ms) | p95 (ms) | p99 (ms) | 95% CI (ms) | QPS | Ingest (items/s) | Storage (MiB) | Peak RSS (MiB) | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `nfcorpus-latency` | `fathomdb_track1` | `323` | `63.72` | `74.35` | `80.03` | `64.25–64.98` | `15.47` | `6.91` | `66.82` | `509.5` | `bc59c8a03d79` |
| `nfcorpus-latency` | `lancedb_track1` | `323` | `3.28` | `3.89` | `4.41` | `3.31–3.36` | `299.99` | `21238.94` | `5.55` | `290.5` | `18f034b92b5d` |
| `nfcorpus-latency` | `sqlite_fts5` | `323` | `1.28` | `8.75` | `10.35` | `2.97–3.41` | `313.42` | `30508.84` | `17.84` | `43.3` | `e7973fe8602b` |
| `nfcorpus-latency` | `sqlite_vec_stack` | `323` | `3.43` | `11.97` | `12.91` | `5.32–5.83` | `179.24` | `5240.09` | `19.04` | `58.4` | `c04e7061ec5b` |
| `scale-latency-10k` | `fathomdb_track1` | `100` | `92.97` | `107.33` | `113.83` | `91.76–93.75` | `10.78` | `9.96` | `179.79` | `573.0` | `486ed098abef` |
| `scale-latency-10k` | `lancedb_track1` | `100` | `3.76` | `4.62` | `5.11` | `3.84–3.92` | `257.69` | `19472.65` | `13.37` | `447.1` | `a1007b3f9aee` |
| `scale-latency-10k` | `sqlite_fts5` | `100` | `28.87` | `38.01` | `45.05` | `27.69–29.16` | `35.18` | `25177.86` | `47.47` | `59.9` | `7e1f86ed9d7f` |
| `scale-latency-10k` | `sqlite_vec_stack` | `100` | `36.21` | `46.16` | `52.94` | `35.04–36.60` | `27.92` | `4496.63` | `50.57` | `76.4` | `ae6c842ac958` |
| `scale-latency-50k` | `lancedb_track1` | `100` | `6.82` | `7.89` | `12.14` | `6.89–7.13` | `142.54` | `49794.54` | `64.07` | `1019.6` | `5545cca7bf3f` |
| `scale-latency-50k` | `sqlite_fts5` | `100` | `143.19` | `190.41` | `222.89` | `139.15–146.41` | `7.00` | `20892.95` | `237.80` | `212.6` | `466e272f0831` |
| `scale-latency-50k` | `sqlite_vec_stack` | `100` | `170.59` | `220.28` | `258.86` | `164.20–171.82` | `5.95` | `4342.28` | `253.68` | `224.9` | `c0474e1caa5a` |
| `scale-latency-100k` | `lancedb_track1` | `100` | `10.10` | `11.11` | `14.28` | `10.04–10.60` | `96.88` | `48297.97` | `125.76` | `1565.6` | `90cd7d40cdc5` |
| `scale-latency-100k` | `sqlite_fts5` | `100` | `284.28` | `388.34` | `447.72` | `276.30–290.80` | `3.53` | `19494.54` | `479.44` | `406.3` | `39ef79155456` |
| `scale-latency-100k` | `sqlite_vec_stack` | `100` | `339.92` | `431.49` | `499.92` | `328.69–343.71` | `2.97` | `4262.11` | `511.48` | `418.9` | `790a29923a32` |

**What Track 1 proves and what it does not establish:**

- Proves FathomDB's embedded hybrid retrieval achieves `0.80` nDCG@10 / MRR (`0.60` exact citation) on `design-controls-5class` with `0` scope-isolation violations and bounded CPU RSS (`301–573 MiB` through `10k`).
- Does **not** establish BEIR IR relevance on NFCorpus: `nfcorpus-retrieval` runs are excluded from IR relevance comparisons due to a `normalize_gold` `qrels` dict-key bug (`experiments/adapters/sqlite_fts5.py` expects `relevant_ids`/`required_ids`/`doc_ids` keys rather than `{doc_id: grade}` `qrels` dicts, causing `relevant_ids=[]` / `abstain=True` and scoring `0.0` on vector/hybrid vs `0.0464`/`0.0774` on FTS when queries return 0 hits). Only `nfcorpus-latency` is valid for NFCorpus latency/capacity.
- `fathomdb_track1` `50k`/`100k` CPU dense-ingest cells are not included in Track 1 due to CPU single-node embedding throughput (`9.96 items/s` at `10k`).

---

## Track 2 — Agent Memory vs. Mem0 & Graphiti/Zep

Executed with `gemini-4-hydrogen` as reader/judge (`HITL-02`).

> **Qualification Notice (`0.8.35` Track 2 Grounded & Attribution Scores):** All historical `Grounded` and `Attribution` figures in the Track 2 Full Runs and 1:1 Subsets / Live Smokes tables below were scored by the pre-`0.8.38` evidence-blind judge (`legacy_no_evidence_v1`), which received only the query, candidate answer, and gold reference without retrieved evidence or cited IDs. Those historical `Grounded` and `Attribution` columns are **withdrawn / unqualified** as grounding or citation-support claims pending replacement runs under the evidence-aware judge (`evidence_and_citations_v2_live`). `Accuracy`, `F1`, `Temporal`, latency, and cost observations remain valid historical receipts.

### Full Runs (`fathomdb` vs `naive-rag`)

| Dataset | Queries | Adapter | Accuracy | F1 | Grounded (unqualified\*) | Attribution (unqualified\*) | Temporal | Cost (USD) | p50 (ms) | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `locomo` | `120` | `fathomdb` | `0.6417` | `0.2413` | `0.5917`\* | `0.3417`\* | `0.7667` | `$0.4288` | `8907.0` | `b4adefb152d5` |
| `locomo` | `120` | `naive-rag` | `0.5583` | `0.2035` | `0.5667`\* | `0.3417`\* | `0.6333` | `$0.4144` | `7601.3` | `c196e777d9ab` |
| `longmemeval-oracle` | `50` | `fathomdb` | `0.7800` | `0.2424` | `0.6400`\* | `0.4000`\* | `0.8750` | `$0.4777` | `13827.0` | `6d78ad5f59e3` |
| `longmemeval-oracle` | `50` | `naive-rag` | `0.5400` | `0.1851` | `0.5400`\* | `0.3400`\* | `0.5000` | `$0.2700` | `11612.6` | `b56322f5b9b7` |
| `longmemeval-s` | `12` | `fathomdb` | `0.7500` | `0.2729` | `0.5833`\* | `0.2500`\* | `0.5000` | `$0.1185` | `13788.1` | `24094eeaf2e9` |
| `longmemeval-s` | `12` | `naive-rag` | `0.5833` | `0.1987` | `0.5833`\* | `0.4167`\* | `0.0000` | `$0.0693` | `8677.9` | `c983e67b3004` |
| `longmemeval-s-pilot` | `3` | `fathomdb` | `0.6667` | `0.2826` | `0.6667`\* | `0.6667`\* | `0.6667` | `$0.0348` | `19513.6` | `a1544324f0e2` |
| `longmemeval-s-pilot` | `3` | `naive-rag` | `0.6667` | `0.2836` | `0.6667`\* | `0.6667`\* | `1.0000` | `$0.0193` | `13127.5` | `1703e1826810` |

*\*Historical `0.8.35` Track 2 `Grounded` and `Attribution` receipts shown for provenance traceability only; produced by pre-`0.8.38` evidence-blind judging (`legacy_no_evidence_v1`) and withdrawn pending replacement runs under `evidence_and_citations_v2_live`.*

- **Per-class highlights:**
  - `locomo` (`120q`): FathomDB `adversarial = 0.90` (`30q`), `temporal = 0.7667` (`30q`), `single-hop = 0.6667` (`30q`), `multi-hop = 0.2333` (`30q`) vs `naive-rag` `0.90` / `0.6333` / `0.5333` / `0.1667`.
  - `longmemeval-oracle` (`50q`): FathomDB `single-session-assistant = 1.00` (`8q`), `knowledge-update = 0.8889` (`9q`), `temporal-reasoning = 0.8750` (`8q`), `single-session-user = 0.8750` (`8q`), `single-session-preference = 0.6250` (`8q`), `multi-session = 0.4444` (`9q`) vs `naive-rag` `0.8750` / `0.7778` / `0.5000` / `0.6250` / `0.5000` / `0.0000`.

### 1:1 Subsets (`fathomdb`, `naive-rag`, `mem0`) & Live Smokes (`mem0`, `graphiti`)

| Run | Queries | Adapter | Accuracy | F1 | Grounded (unqualified\*) | Temporal | Cost (USD) | Internal Usage (USD) | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `subset-locomo` | `20` | `fathomdb-v2` | `0.7000` | `0.2369` | `0.7000`\* | `0.8000` | `$0.0701` | — | `b427ab0ebf98` |
| `subset-locomo` | `20` | `naive-rag-v2` | `0.6500` | `0.2619` | `0.7000`\* | `0.6000` | `$0.0668` | — | `b1279060ee92` |
| `subset-locomo` | `20` | `mem0` | `0.5000` | `0.2076` | `0.5000`\* | `0.4000` | `$0.0441` | `$0.0` (unmetered) | `b40a53017e70` |
| `subset-lme-oracle` | `12` | `fathomdb-v2` | `0.8333` | `0.2377` | `0.9167`\* | `1.0000` | `$0.1275` | — | `087dc7ab467c` |
| `subset-lme-oracle` | `12` | `naive-rag-v2` | `0.6667` | `0.2022` | `0.5833`\* | `0.5000` | `$0.0675` | — | `9da51b1747b3` |
| `subset-lme-oracle` | `12` | `mem0` | `0.4167` | `0.1134` | `0.5000`\* | `0.5000` | `$0.0392` | `$0.0` (unmetered) | `6b8a89430cba` |
| `smoke-live-mem0-v3` | `4` | `mem0` | `0.7500` | `0.7500` | `0.7500`\* | `0.0000` | `$0.0307` | `$0.0234` | `92ca4bc1587d` |
| `smoke-live-graphiti-v3` | `4` | `graphiti` | `0.7500` | `0.7500` | `0.7500`\* | `0.0000` | `$0.0580` | `$0.0501` | `b09b88420ad7` |

*\*Historical `0.8.35` Track 2 `Grounded` receipts shown for provenance traceability only; produced by pre-`0.8.38` evidence-blind judging (`legacy_no_evidence_v1`) and withdrawn pending replacement runs under `evidence_and_citations_v2_live`.*

**What Track 2 proves and what it does not establish:**

- Proves FathomDB outperforms `naive-rag` on answer accuracy and temporal correctness on full LoCoMo (`120q`, `+8.3pp` accuracy, `+13.3pp` temporal) and LongMemEval-Oracle (`50q`, `+24.0pp` accuracy, `+37.5pp` temporal), and outperforms both `naive-rag` and `mem0` on answer accuracy and temporal correctness in 1:1 `subset-locomo` (`20q`) and `subset-lme-oracle` (`12q`). Historical `Grounded` and `Attribution` sub-claims in those `0.8.35` runs are **unqualified** under pre-`0.8.38` evidence-blind judging and are excluded from this claim pending evidence-aware replacement runs.
- Does **not** establish full-dataset parity against `mem0` or `graphiti`: `mem0` hit the `3600s` sequential-ingest timeout on `track2-longmemeval-s-pilot-mem0-live` (`blocked` / `adapter_timed_out`), and `graphiti` hit the `7200s` sequential-episode timeout on `subset-locomo-graphiti` (`blocked` / `adapter_timed_out`), restricting `graphiti` comparison to the `4q` `smoke-live-graphiti-v3` run.
- Subject to standing tripwire `T1` (512-wordpiece cut) on long conversational turns.

---

## Track 3 — Property Graph & Multi-Hop vs. Kuzu, SurrealDB, HippoRAG-2

> **Hold / Retraction Notice (`0.8.35` Track 3 IR Metrics):** The `0.8.35` Track 3 `Recall@5`, `Recall@10`, `nDCG@10`, `MRR`, and `Complete Support@10` figures below are **held pending rescoring** under the corrected standard IR formulas (`recall_at_k`, `ndcg_at_k`, `reciprocal_rank`, and `complete_support_at_k` in `experiments/adapters/_common.py`). A pre-qualification audit found that the `0.8.35` Track 3 adapters computed binary complete-set recall for `Recall@5`/`Recall@10`/`nDCG@10`, rank-1-only match for `MRR`, and uncapped candidate-pool recall for `Complete Support@10` (making `Complete Support@10` non-comparable against `HippoRAG-2`'s top-10 cutoff). Because raw per-query `0.8.35` Track 3 ranking logs were not preserved in git, these IR columns cannot be retroactively recomputed from receipts and must not be cited as valid IR comparisons until Track 3 is re-executed.

| Workload | Queries | Adapter | Recall@5 (held) | Recall@10 (held) | nDCG@10 (held) | MRR (held) | Complete Support@10 (held) | Exact Citation | Storage (MiB) | Mean Latency (ms) | Cost (USD) | Violations | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `graph-temporal` | `24` | `fathomdb-v2` | held (`1.00`*) | held (`1.00`*) | held (`1.00`*) | held (`0.00`*) | held (`1.00`*) | `0.25` | `0.742` | `0.95` | `$0.0` | `0` | `c20953b49a30` |
| `graph-temporal` | `24` | `kuzu-v3` | held (`1.00`*) | held (`1.00`*) | held (`1.00`*) | held (`0.00`*) | held (`1.00`*) | `0.25` | `5.418` | `3.03` | `$0.0` | `0` | `8682c3a44d36` |
| `graph-temporal` | `24` | `surrealdb-rocksdb-v2` | held (`1.00`*) | held (`1.00`*) | held (`1.00`*) | held (`0.00`*) | held (`1.00`*) | `0.25` | `0.034` | `0.62` | `$0.0` | `0` | `29475ed9b77b` |
| `graph-temporal` | `24` | `surrealdb-surrealkv-v2` | held (`1.00`*) | held (`1.00`*) | held (`1.00`*) | held (`0.00`*) | held (`1.00`*) | `0.25` | `0.027` | `0.54` | `$0.0` | `0` | `0ce9ba7ad222` |
| `musique` | `100` | `fathomdb-v2` | held (`0.55`*) | held (`0.62`*) | held (`0.62`*) | held (`0.36`*) | held (`0.99`*) | `0.52` | `25.504` | `56.61` | `$0.0` | `0` | `727620f225c4` |
| `musique` | `100` | `kuzu-v3` | held (`0.59`*) | held (`0.70`*) | held (`0.70`*) | held (`0.36`*) | held (`0.99`*) | `0.53` | `9.355` | `20.68` | `$0.0` | `0` | `7c7df256ad57` |
| `musique` | `100` | `surrealdb-rocksdb-v2` | held (`0.58`*) | held (`0.71`*) | held (`0.71`*) | held (`0.36`*) | held (`0.99`*) | `0.53` | `18.961` | `229.28` | `$0.0` | `0` | `f836f5b53f8e` |
| `musique` | `100` | `surrealdb-surrealkv-2020` | held (`0.59`*) | held (`0.70`*) | held (`0.70`*) | held (`0.36`*) | held (`0.99`*) | `0.53` | `20.356` | `256.22` | `$0.0` | `0` | `a5ad1ffcff75` |
| `musique` | `100` | `hipporag2-v3-cached` | held (`0.65`*) | held (`0.72`*) | held (`0.72`*) | held (`0.37`*) | held (`0.72`*) | `0.59` | `100.167` | `108.72` | `$9.1413` | `0` | `6507092f34b6` |

*\*Historical `0.8.35` receipt values shown for provenance traceability only; held/retracted pending rescoring under corrected standard IR formulas.*

**What Track 3 proves and what it does not establish:**

- **IR quality claims held pending rescoring:** Previous `0.8.35` Track 3 `Recall@5`, `Recall@10`, `nDCG@10`, `MRR`, and `Complete Support@10` claims (including `graph-temporal` `R@10 = 1.0` and `musique` `0.99` `Complete Support@10`) are withdrawn pending rescoring under the corrected canonical IR formulas.
- **Operational receipts only:** The `0.8.35` receipts retain valid latency, storage, and LLM-cost observations (`56.61 ms` mean latency and `$0.0` LLM cost for FathomDB vs. `229.28–256.22 ms` for `SurrealDB` and `$9.1413` / `100.167 MiB` for `HippoRAG-2` on `musique`), while retrieval-effectiveness comparisons require re-execution under the fixed Track 3 adapters.

---

## Track 4 & TC5 — Cross-SDK Parity, Hardware Matrix & Vector Stage

### CPU Track 4 (`windchill3`, commit `2144c419d`, `dirty: false`, `0.8.35` binaries)

- **`track4-scale-latency-1k` (`suite_attempt_id = 8ef074af93fc4fc58cef19396f49e0fd`, `4/4 complete`):**
  - Rust: `p50 = 0.195 ms`, `95% CI = [0.966, 1.494] ms`, `p95 = 2.940 ms`, `p99 = 3.108 ms`, `810.14 qps`, `2.02 MiB` DB (`2,121,728` bytes), `26.7 MiB` RSS (`execution_config_sha256 = b9b3e0065123`, `result_sha256 = 89793339ab55`).
  - Python: `p50 = 0.221 ms`, `95% CI = [1.017, 1.556] ms`, `p95 = 3.079 ms`, `p99 = 3.269 ms`, `777.32 qps`, `48.5 MiB` RSS (`execution_config_sha256 = 452b830d8cf8`, `result_sha256 = 2aadd250b3b5`).
  - TypeScript: `p50 = 0.299 ms`, `95% CI = [1.197, 1.849] ms`, `p95 = 3.649 ms`, `p99 = 6.071 ms`, `653.61 qps`, `104.7 MiB` RSS (`execution_config_sha256 = f512a47aa584`, `result_sha256 = 073cecbec710`).
  - MCP: `p50 = 0.370 ms`, `95% CI = [1.292, 3.015] ms`, `p95 = 5.938 ms`, `p99 = 20.218 ms`, `477.95 qps`, `33.2 MiB` RSS (`execution_config_sha256 = fdce1b6ce59f`, `result_sha256 = 4d414ee9faf0`).
- **`track4-retrieval-answer` (`suite_attempt_id = 64de00f0ffc94280b0f8aeabb4b01c4d`, `8/8 complete`):** All 4 drivers (`rust`, `python`, `typescript`, `mcp`) achieved `recall_at_10 = 1.0`, `mrr = 1.0`, `ndcg_at_10 = 1.0`, `answer_accuracy = 1.0`, `answer_f1 = 1.0`, `groundedness = 1.0` (`$0` extractive check, not LLM judge; `experiments/sdk_answer.py` `first_sentence_v1` substring check; `retrieval-search` `execution_config_sha256 / result_sha256`: Rust `f309b8b61a9f / d0f964648864`, Python `8576a8571aba / 9944780b85a7`, TS `56767a08c557 / 48a492c3f59a`, MCP `b544cf553a31 / b70a4a7b2839`).
- **`track4-ops-parity` (`suite_attempt_id = a44575db4e5c47789280980f9af6e302`, `18/20 complete`):** `18/20` complete + `2` expected MCP `unsupported_operation` (`frozen-search-expand-mcp`, `graph-search-expand-mcp`; `suite_config_sha256 = 5822f8a451e2`).
- **`track4-ops-mutating` (`suite_attempt_id = e822b2dab9dc47e7b98d0cdf6c6534a4`, `31/36 complete`):** `31/36` complete + `5` expected MCP `unsupported_operation` (`frozen-context-create-mcp`, `mutating-erase-source-mcp`, `mutating-purge-mcp`, `mutating-write-mcp`, `mutating-write-options-mcp`) per `AC32-MCP-SAFETY-09` (`suite_config_sha256 = 879947ac7d07`).

### Hardware Matrix: RTX 3090 (`10k`, `n=100`, 5 reps) & Jetson Orin (`1k` + `24-doc` smoke)

Executed on pre-bump `0.8.34` binaries (frozen Schema `40` engine surface). Suite attempt IDs: RTX 3090 `results-10k-rep5` (`d2b4a772b28b456d8a1718ed39049832`), Jetson Orin `results-1k` (`ba1195e7c9f34e26904619f434912c48`), Jetson Orin `results-10k` (`0bedbdd828ff4808920a6beabb728642`).

| Host / Suite | SDK | Status | p50 (ms) | 95% CI (ms) | p95 (ms) | p99 (ms) | QPS | DB (MiB) | Peak RSS (MiB) | `execution_config_sha256` / `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| RTX 3090 `results-10k-rep5` | Rust | `complete` | `6.98` | `8.06–8.89` | `11.16` | `12.09` | `117.82` | `30.92` | `405.5` | `d48bd260c5d7` / `36f4aadb72f3` |
| RTX 3090 `results-10k-rep5` | Python | `complete` | `7.10` | `8.19–9.02` | `11.33` | `11.65` | `116.10` | `30.92` | `424.9` | `ca4ea53e76a4` / `1a3814983369` |
| RTX 3090 `results-10k-rep5` | TypeScript | `complete` | `7.06` | `8.28–9.17` | `12.04` | `12.67` | `114.45` | `30.93` | `510.2` | `c2a1066b2552` / `a81e6a046b73` |
| RTX 3090 `results-10k-rep5` | MCP | `complete` | `7.01` | `16.03–86.51` | `15.14` | `784.50` | `21.11` | `30.95` | `403.6` | `d1fa0744c6da` / `2e092333565f` |
| Jetson Orin `results-1k` | Rust | `complete` | `0.53` | `1.71–2.55` | `5.45` | `6.59` | `468.69` | `0.73` | `269.6` | `ae22deefb5e3` / `ffaced9da21f` |
| Jetson Orin `results-1k` | Python | `complete` | `0.64` | `1.85–2.76` | `6.19` | `7.00` | `434.94` | `0.73` | `289.9` | `b2fdf54dd336` / `3f6cd6901c85` |
| Jetson Orin `results-1k` | TypeScript | `complete` | `1.23` | `2.79–4.02` | `8.17` | `10.99` | `293.16` | `0.73` | `318.8` | `edfc02b1e93e` / `a03b375467c0` |
| Jetson Orin `results-1k` | MCP | `complete` | `1.27` | `2.73–5.51` | `11.57` | `32.74` | `248.69` | `0.73` | `32.1` | `648a0a1204ff` / `d7383b61d884` |
| Jetson Orin `results-10k` (`24-doc` smoke) | Rust / Py / TS / MCP | `complete` | `18.08–22.49` | `18.71–239.51` | `30.28–40.97` | `31.48–2277.99` | `7.64–50.88` | `0.82` | `585.9–632.9` | `edb4cdab4252`/`b7baeea40c66` (Rust), `7886c61decc7`/`38d2f1b4ea4c` (Py), `7b7bc2246044`/`467c781f409a` (TS), `b2beeb72f55b`/`a936435dc3f9` (MCP) |

### TC5 Vector Stage (`tc5-rtx3090.json` vs `out-tc5-cpu-v2`)

- **RTX 3090 (`tc5-rtx3090.json`):** `status = measurement_complete`, `algorithm = bit_knn_f32_rerank_v1`, `selected_vector_rows = 10000`, `candidate_k = 192`, `top_k = 10`, `recall_at_top_k = 1.0`, `embedding_device = "cuda:0"` (`GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`), `candidate_execution = "cpu/sqlite-vec"`, `rerank_execution = "cpu/sqlite-vec"`, `candidate_elapsed_ns = 2,247,978` (`2.25 ms`), `rerank_elapsed_ns = 2,595,623` (`2.60 ms`), `ground_truth_elapsed_ns = 33,080,033` (`33.08 ms`).
- **CPU (`out-tc5-cpu-v2`):** `status = device_unavailable`, `error_code = device_preflight_failed` (expected fail-closed behavior when CUDA is absent).

**What Track 4 & TC5 prove and what they do not establish:**

- Proves cross-SDK parity (`Rust`, `Python`, `TypeScript`, and read-only `MCP`) across `1k` CPU, `10k` RTX 3090 (`~114–118 qps` across Rust/Python/TS), `1k` Jetson Orin, and `recall_at_top_k = 1.0` on TC5 `10k` bit-kNN + exact-f32 rerank.
- Does **not** establish CPU `10k`/`50k`/`100k` Track 4 dense-embedder throughput: `out-track4-scale-latency-v3` `50k`/`100k` cells are excluded, and clean CPU `track4-scale-latency-10k` (`suite_attempt_id = 6e3dd2142e7d4e71a033231673cb8077`) hit `status = blocked` (`SchedulerError` after the `300s` `drain()` timeout; `50k`/`100k` scaling is covered by Track 1 `scale-latency`).
- Jetson Orin `orin-track4/results-10k` (`0.82 MiB` / `860,160` bytes) is a `24-doc` smoke fixture and is **not** comparable to the `10k`-document RTX 3090 run (`30.92 MiB` / `32,423,936` bytes).
- `out-tc5-cpu-v2` (`device_unavailable`) is a CUDA preflight check, not a CPU vector-stage latency measurement.

---

## Cumulative LLM Spend Ledger & Reproduction

- **Cumulative LLM spend (`HITL-02`):** `$11.7322` (`~$11.73 <= $50.00` approved cap) across all audited Track 1/2/3 runs: clean Track 1 `dc-live-smoke` (`$0.012478`) + superseded Slice 30 Track 1 `dc-live-smoke` (`$0.012588`) + Track 2 complete runs (`$2.352913` across full, subset, pilot, and smoke runs) + Track 3 `hipporag2-v3-cached` (`$9.141265`) + Track 3 `hipporag2-live-cached` (`$0.212945`).
- **Reproduction:** Benchmark runners, fixture builders, and configs live under `experiments/` (`experiments/competitive_runner.py`, `experiments/competitive_run.py`, `experiments/sdk_benchmark.py`, `experiments/prepare_track1_track4_fixtures.py`, `experiments/prepare_track2_track3_fixtures.py`, `experiments/tc5_gpu_v2.py`, `experiments/sdk_drivers/`, `experiments/configs/`). Run `python3 experiments/competitive_runner.py --help` and `python3 experiments/sdk_benchmark.py --help` after provisioning `.venv` via `bash scripts/setup-python-owned.sh --provision`.
