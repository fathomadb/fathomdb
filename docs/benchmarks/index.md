# FathomDB Benchmarks (0.8.35)

This page records the audited competitive, cross-SDK, and hardware-matrix benchmark results for FathomDB `0.8.35` (frozen Schema `40` surface). Every metric below is traced to an audited `execution.json` / `result.json` / `summary.json` receipt.

## Hardware & Test Environment

| Host | CPU / SoC | RAM | GPU / Accelerator | OS / Runtime |
| --- | --- | --- | --- | --- |
| `windchill3` (x86_64) | AMD Ryzen Threadripper PRO 5945WX (12-Core / 24-thread) | 62.6 GiB (`62.643 GiB`) | NVIDIA GeForce RTX 3090 (`GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`, driver `580.196.07`) | Linux x86_64 |
| Jetson Orin (`10.83.10.13`) | NVIDIA Jetson Orin (`aarch64` Tegra) | Unified LPDDR5 | Orin Integrated Ampere GPU | Ubuntu 22.04 / L4T R36 |

- **Clean-commit remediation:** All CPU Track 1 and Track 4 runs were re-executed on clean `0.8.35` commit `2144c419d` (`dirty: false`).
- **Standing tripwire `T1` (512-wordpiece cut):** Long-context Track 1 and Track 2 runs embed documents using the default embedder's 512-wordpiece token window; evidence located past the 512-wordpiece boundary is not represented in dense vector embeddings unless chunked or matched via FTS/graph edges.

---

## Track 1 — Embedded Retrieval & Evidence Sufficiency

Executed on `windchill3` (CPU-only, commit `2144c419d`, `dirty: false`) comparing `fathomdb_track1`, `lancedb_track1`, `sqlite_fts5`, and `sqlite_vec_stack`.

### Design-Controls (`design-controls-5class`, `5` queries, `$0` extractive)

| Adapter | Recall@5 | Recall@10 | nDCG@10 | MRR | Exact Citation | Accuracy | F1 | Grounded | Attribution | Temporal | p50 (ms) | Peak RSS (MiB) | `config_sha256` / `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `fathomdb_track1` (hybrid) | `0.80` | `0.80` | `0.80` | `0.80` | `0.60` | `0.80` | `0.3257` | `1.00` | `1.00` | `0.80` | `67.18` (ret) / `69.69` (ans) | `301.3` | `289a146157a7` / `8aa7d1222bb5` |
| `lancedb_track1` (hybrid) | `0.80` | `0.80` | `0.7262` | `0.70` | `0.40` | `0.80` | `0.3326` | `1.00` | `1.00` | `0.80` | `2.43` (ret) / `2.42` (ans) | `187.6` | `c10484493321` / `3e1cbbe2767d` |
| `sqlite_fts5` | `0.80` | `0.80` | `0.7262` | `0.70` | `0.40` | `0.80` | `0.4344` | `1.00` | `1.00` | `0.80` | `0.064` | `22.1` | `d76426017de6` / `e5494bd789a0` |
| `sqlite_vec_stack` (hybrid) | `0.80` | `0.80` | `0.7262` | `0.70` | `0.40` | `0.80` | `0.3326` | `1.00` | `1.00` | `0.80` | `0.228` (ans) | `35.4` | `3f952f9e5860` / `57a6bd2dd1f0` |

All adapters recorded `0` scope-isolation violations.

- **Live LLM Smoke (`track1-dc-live-smoke`, `gemini-4-hydrogen`, `5` queries):** `accuracy = 0.8`, `f1 = 0.5575`, `grounded_rate = 0.6`, `attribution_rate = 0.2`, `temporal_correctness = 0.8`, `cost_usd = $0.0124775` (`965.0` tokens/verified answer, `p50_ms = 65.86`, `p95_ms = 68.43`, `answer_ms = 2139.28`, `judge_ms = 5720.85`; `config_sha256 = 5d151458bfd1`, `result_sha256 = b736b814e675`).
- **`HITL-03` Corpus Availability Disclosure:** `design-controls-5class` is a held-out 7-item, 5-query corpus (`corpus_sha256 = c1b78ece78ca...`, `queries_sha256 = cee9bec3f9c7...`) not committed verbatim with FathomDB for external reproduction.

### NFCorpus Latency (`3633` docs, `323` queries) & Scale Latency (`10k` / `50k` / `100k`, `100` queries)

| Workload | Adapter | Queries | p50 (ms) | p95 (ms) | p99 (ms) | QPS | Ingest (items/s) | Storage (MiB) | Peak RSS (MiB) | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `nfcorpus-latency` | `fathomdb_track1` | `323` | `63.72` | `74.35` | `80.03` | `15.47` | `6.91` | `66.82` | `509.5` | `bc59c8a03d79` |
| `nfcorpus-latency` | `lancedb_track1` | `323` | `3.28` | `3.89` | `4.41` | `299.99` | `21238.94` | `5.55` | `290.5` | `18f034b92b5d` |
| `nfcorpus-latency` | `sqlite_fts5` | `323` | `1.28` | `8.75` | `10.35` | `313.42` | `30508.84` | `17.84` | `43.3` | `e7973fe8602b` |
| `nfcorpus-latency` | `sqlite_vec_stack` | `323` | `3.43` | `11.97` | `12.91` | `179.24` | `5240.09` | `19.04` | `58.4` | `c04e7061ec5b` |
| `scale-latency-10k` | `fathomdb_track1` | `100` | `92.97` | `107.33` | `113.83` | `10.78` | `9.96` | `179.79` | `573.0` | `486ed098abef` |
| `scale-latency-10k` | `lancedb_track1` | `100` | `3.76` | `4.62` | `5.11` | `257.69` | `19472.65` | `13.37` | `447.1` | `a1007b3f9aee` |
| `scale-latency-10k` | `sqlite_fts5` | `100` | `28.87` | `38.01` | `45.05` | `35.18` | `25177.86` | `47.47` | `59.9` | `7e1f86ed9d7f` |
| `scale-latency-10k` | `sqlite_vec_stack` | `100` | `36.21` | `46.16` | `52.94` | `27.92` | `4496.63` | `50.57` | `76.4` | `ae6c842ac958` |
| `scale-latency-50k` | `lancedb_track1` | `100` | `6.82` | `7.89` | `12.14` | `142.54` | `49794.54` | `64.07` | `1019.6` | `5545cca7bf3f` |
| `scale-latency-50k` | `sqlite_fts5` | `100` | `143.19` | `190.41` | `222.89` | `7.00` | `20892.95` | `237.80` | `212.6` | `466e272f0831` |
| `scale-latency-50k` | `sqlite_vec_stack` | `100` | `170.59` | `220.28` | `258.86` | `5.95` | `4342.28` | `253.68` | `224.9` | `c0474e1caa5a` |
| `scale-latency-100k` | `lancedb_track1` | `100` | `10.10` | `11.11` | `14.28` | `96.88` | `48297.97` | `125.76` | `1565.6` | `90cd7d40cdc5` |
| `scale-latency-100k` | `sqlite_fts5` | `100` | `284.28` | `388.34` | `447.72` | `3.53` | `19494.54` | `479.44` | `406.3` | `39ef79155456` |
| `scale-latency-100k` | `sqlite_vec_stack` | `100` | `339.92` | `431.49` | `499.92` | `2.97` | `4262.11` | `511.48` | `418.9` | `790a29923a32` |

**What Track 1 proves and what it does not establish:**

- Proves FathomDB's embedded hybrid retrieval achieves `0.80` nDCG@10 / MRR (`0.60` exact citation) on `design-controls-5class` with `0` scope-isolation violations and bounded CPU RSS (`301–573 MiB` through `10k`).
- Does **not** establish BEIR IR relevance on NFCorpus: `nfcorpus-retrieval` runs are excluded from IR relevance comparisons due to a `normalize_gold` `qrels` dict-key bug (`experiments/adapters/sqlite_fts5.py` expects `relevant_ids`/`required_ids`/`doc_ids` keys rather than `{doc_id: grade}` `qrels` dicts, causing `relevant_ids=[]` / `abstain=True` and scoring `0.0` on vector/hybrid vs `0.0464`/`0.0774` on FTS when queries return 0 hits). Only `nfcorpus-latency` is valid for NFCorpus latency/capacity.
- `fathomdb_track1` `50k`/`100k` CPU dense-ingest cells are not included in Track 1 due to CPU single-node embedding throughput (`9.96 items/s` at `10k`).

---

## Track 2 — Agent Memory vs. Mem0 & Graphiti/Zep

Executed with `gemini-4-hydrogen` as reader/judge (`HITL-02`).

### Full Runs (`fathomdb` vs `naive-rag`)

| Dataset | Queries | Adapter | Accuracy | F1 | Grounded | Attribution | Temporal | Cost (USD) | p50 (ms) | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `locomo` | `120` | `fathomdb` | `0.6417` | `0.2413` | `0.5917` | `0.3417` | `0.7667` | `$0.4288` | `8907.0` | `b4adefb152d5` |
| `locomo` | `120` | `naive-rag` | `0.5583` | `0.2035` | `0.5667` | `0.3417` | `0.6333` | `$0.4144` | `7601.3` | `c196e777d9ab` |
| `longmemeval-oracle` | `50` | `fathomdb` | `0.7800` | `0.2424` | `0.6400` | `0.4000` | `0.8750` | `$0.4777` | `13827.0` | `6d78ad5f59e3` |
| `longmemeval-oracle` | `50` | `naive-rag` | `0.5400` | `0.1851` | `0.5400` | `0.3400` | `0.5000` | `$0.2700` | `11612.6` | `b56322f5b9b7` |
| `longmemeval-s` | `12` | `fathomdb` | `0.7500` | `0.2729` | `0.5833` | `0.2500` | `0.5000` | `$0.1185` | `13788.1` | `24094eeaf2e9` |
| `longmemeval-s` | `12` | `naive-rag` | `0.5833` | `0.1987` | `0.5833` | `0.4167` | `0.0000` | `$0.0693` | `8677.9` | `c983e67b3004` |
| `longmemeval-s-pilot` | `3` | `fathomdb` | `0.6667` | `0.2826` | `0.6667` | `0.6667` | `0.6667` | `$0.0348` | `19513.6` | `a1544324f0e2` |
| `longmemeval-s-pilot` | `3` | `naive-rag` | `0.6667` | `0.2836` | `0.6667` | `0.6667` | `1.0000` | `$0.0193` | `13127.5` | `1703e1826810` |

- **Per-class highlights:**
  - `locomo` (`120q`): FathomDB `adversarial = 0.90` (`30q`), `temporal = 0.7667` (`30q`), `single-hop = 0.6667` (`30q`), `multi-hop = 0.2333` (`30q`) vs `naive-rag` `0.90` / `0.6333` / `0.5333` / `0.1667`.
  - `longmemeval-oracle` (`50q`): FathomDB `single-session-assistant = 1.00` (`8q`), `knowledge-update = 0.8889` (`9q`), `temporal-reasoning = 0.8750` (`8q`), `single-session-user = 0.8750` (`8q`), `single-session-preference = 0.6250` (`8q`), `multi-session = 0.4444` (`9q`) vs `naive-rag` `0.8750` / `0.7778` / `0.5000` / `0.6250` / `0.5000` / `0.0000`.

### 1:1 Subsets (`fathomdb`, `naive-rag`, `mem0`) & Live Smokes (`mem0`, `graphiti`)

| Run | Queries | Adapter | Accuracy | F1 | Grounded | Temporal | Cost (USD) | Internal Usage (USD) | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `subset-locomo` | `20` | `fathomdb-v2` | `0.7000` | `0.2369` | `0.7000` | `0.8000` | `$0.0701` | — | `b427ab0ebf98` |
| `subset-locomo` | `20` | `naive-rag-v2` | `0.6500` | `0.2619` | `0.7000` | `0.6000` | `$0.0668` | — | `b1279060ee92` |
| `subset-locomo` | `20` | `mem0` | `0.5000` | `0.2076` | `0.5000` | `0.4000` | `$0.0441` | `$0.0` (unmetered) | `b40a53017e70` |
| `subset-lme-oracle` | `12` | `fathomdb-v2` | `0.8333` | `0.2377` | `0.9167` | `1.0000` | `$0.1275` | — | `087dc7ab467c` |
| `subset-lme-oracle` | `12` | `naive-rag-v2` | `0.6667` | `0.2022` | `0.5833` | `0.5000` | `$0.0675` | — | `9da51b1747b3` |
| `subset-lme-oracle` | `12` | `mem0` | `0.4167` | `0.1134` | `0.5000` | `0.5000` | `$0.0392` | `$0.0` (unmetered) | `6b8a89430cba` |
| `smoke-live-mem0-v3` | `4` | `mem0` | `0.7500` | `0.7500` | `0.7500` | `0.0000` | `$0.0307` | `$0.0234` | `92ca4bc1587d` |
| `smoke-live-graphiti-v3` | `4` | `graphiti` | `0.7500` | `0.7500` | `0.7500` | `0.0000` | `$0.0580` | `$0.0501` | `b09b88420ad7` |

**What Track 2 proves and what it does not establish:**

- Proves FathomDB outperforms `naive-rag` on full LoCoMo (`120q`, `+8.3pp` accuracy, `+13.3pp` temporal) and LongMemEval-Oracle (`50q`, `+24.0pp` accuracy, `+37.5pp` temporal), and outperforms both `naive-rag` and `mem0` on 1:1 `subset-locomo` (`20q`) and `subset-lme-oracle` (`12q`).
- Does **not** establish full-dataset parity against `mem0` or `graphiti`: `mem0` hit the `3600s` sequential-ingest timeout on `track2-longmemeval-s-pilot-mem0-live` (`blocked` / `adapter_timed_out`), and `graphiti` hit the `7200s` sequential-episode timeout on `subset-locomo-graphiti` (`blocked` / `adapter_timed_out`), restricting `graphiti` comparison to the `4q` `smoke-live-graphiti-v3` run.
- Subject to standing tripwire `T1` (512-wordpiece cut) on long conversational turns.

---

## Track 3 — Property Graph & Multi-Hop vs. Kuzu, SurrealDB, HippoRAG-2

| Workload | Queries | Adapter | Recall@5 | Recall@10 | nDCG@10 | MRR | Complete Support@10 | Exact Citation | Storage (MiB) | Mean Latency (ms) | Cost (USD) | Violations | `result_sha256` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `graph-temporal` | `24` | `fathomdb-v2` | `1.00` | `1.00` | `1.00` | `0.00` | `1.00` | `0.25` | `0.742` | `0.95` | `$0.0` | `0` | `c20953b49a30` |
| `graph-temporal` | `24` | `kuzu-v3` | `1.00` | `1.00` | `1.00` | `0.00` | `1.00` | `0.25` | `5.418` | `3.03` | `$0.0` | `0` | `8682c3a44d36` |
| `graph-temporal` | `24` | `surrealdb-rocksdb-v2` | `1.00` | `1.00` | `1.00` | `0.00` | `1.00` | `0.25` | `0.034` | `0.62` | `$0.0` | `0` | `29475ed9b77b` |
| `graph-temporal` | `24` | `surrealdb-surrealkv-v2` | `1.00` | `1.00` | `1.00` | `0.00` | `1.00` | `0.25` | `0.027` | `0.54` | `$0.0` | `0` | `0ce9ba7ad222` |
| `musique` | `100` | `fathomdb-v2` | `0.55` | `0.62` | `0.62` | `0.36` | `0.99` | `0.52` | `25.504` | `56.61` | `$0.0` | `0` | `727620f225c4` |
| `musique` | `100` | `kuzu-v3` | `0.59` | `0.70` | `0.70` | `0.36` | `0.99` | `0.53` | `9.355` | `20.68` | `$0.0` | `0` | `7c7df256ad57` |
| `musique` | `100` | `surrealdb-rocksdb-v2` | `0.58` | `0.71` | `0.71` | `0.36` | `0.99` | `0.53` | `18.961` | `229.28` | `$0.0` | `0` | `f836f5b53f8e` |
| `musique` | `100` | `surrealdb-surrealkv-2020` | `0.59` | `0.70` | `0.70` | `0.36` | `0.99` | `0.53` | `20.356` | `256.22` | `$0.0` | `0` | `a5ad1ffcff75` |
| `musique` | `100` | `hipporag2-v3-cached` | `0.65` | `0.72` | `0.72` | `0.37` | `0.72` | `0.59` | `100.167` | `108.72` | `$9.1413` | `0` | `6507092f34b6` |

**What Track 3 proves and what it does not establish:**

- Proves FathomDB matches dedicated graph stores (`Kuzu`, `SurrealDB`) at `R@10 = 1.0` (`0` violations) on `graph-temporal` (`24q`), and achieves `0.99` `complete_support@10` on `musique` (`100q`) at `$0` LLM cost and `56.61 ms` mean latency (`4x` faster than `SurrealDB` on `musique`).
- Does **not** establish higher `R@10` than `Kuzu`/`SurrealDB`/`HippoRAG-2` on `musique` (`0.62` vs `0.70–0.72`), where dedicated graph/PPR open-IE indexing (`HippoRAG-2` at `$9.1413` and `100.167 MiB`) retrieves more `R@10` hops at higher token/storage cost.

---

## Track 4 & TC5 — Cross-SDK Parity, Hardware Matrix & Vector Stage

### CPU Track 4 (`windchill3`, commit `2144c419d`, `dirty: false`)

- **`track4-scale-latency-1k` (`4/4 complete`):**
  - Rust: `p50 = 0.195 ms`, `p95 = 2.940 ms`, `p99 = 3.108 ms`, `810.14 qps`, `2.12 MB` DB, `27.96 MB` RSS.
  - Python: `p50 = 0.221 ms`, `p95 = 3.079 ms`, `p99 = 3.269 ms`, `777.32 qps`, `50.88 MB` RSS.
  - TypeScript: `p50 = 0.299 ms`, `p95 = 3.649 ms`, `p99 = 6.071 ms`, `653.61 qps`, `109.81 MB` RSS.
  - MCP: `p50 = 0.370 ms`, `p95 = 5.938 ms`, `p99 = 20.218 ms`, `477.95 qps`, `34.82 MB` RSS.
- **`track4-retrieval-answer` (`8/8 complete`):** All 4 drivers (`rust`, `python`, `typescript`, `mcp`) achieved `recall_at_10 = 1.0`, `mrr = 1.0`, `ndcg_at_10 = 1.0`, `answer_accuracy = 1.0`, `answer_f1 = 1.0`, `groundedness = 1.0` (`$0` extractive).
- **`track4-ops-parity`:** `18/20` complete + `2` expected MCP `unsupported_operation` (`frozen-search-expand-mcp`, `graph-search-expand-mcp`).
- **`track4-ops-mutating`:** `31/36` complete + `5` expected MCP `unsupported_operation` (`frozen-context-create-mcp`, `mutating-erase-source-mcp`, `mutating-purge-mcp`, `mutating-write-mcp`, `mutating-write-options-mcp`) per `AC32-MCP-SAFETY-09`.

### Hardware Matrix: RTX 3090 (`10k`, `n=100`, 5 reps) & Jetson Orin (`1k` + `24-doc` smoke)

| Host / Suite | SDK | Status | p50 (ms) | p95 (ms) | p99 (ms) | QPS | DB Bytes | Peak RSS (MiB) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| RTX 3090 `results-10k-rep5` | Rust | `complete` | `6.98` | `11.16` | `12.09` | `117.82` | `32,423,936` | `405.5` |
| RTX 3090 `results-10k-rep5` | Python | `complete` | `7.10` | `11.33` | `11.65` | `116.10` | `32,423,936` | `424.9` |
| RTX 3090 `results-10k-rep5` | TypeScript | `complete` | `7.06` | `12.04` | `12.67` | `114.45` | `32,428,032` | `510.2` |
| RTX 3090 `results-10k-rep5` | MCP | `complete` | `7.01` | `15.14` | `784.50` | `21.11` | `32,448,512` | `403.6` |
| Jetson Orin `results-1k` | Rust | `complete` | `0.53` | `5.45` | `6.59` | `468.69` | `765,952` | `269.6` |
| Jetson Orin `results-1k` | Python | `complete` | `0.64` | `6.19` | `7.00` | `434.94` | `765,952` | `289.9` |
| Jetson Orin `results-1k` | TypeScript | `complete` | `1.23` | `8.17` | `10.99` | `293.16` | `765,952` | `318.8` |
| Jetson Orin `results-1k` | MCP | `complete` | `1.27` | `11.57` | `32.74` | `248.69` | `765,952` | `32.1` |
| Jetson Orin `results-10k` (`24-doc` smoke) | Rust / Py / TS / MCP | `complete` | `18.08–22.49` | `30.28–40.97` | `31.48–2277.99` | `7.64–50.88` | `860,160` | `585.9–632.9` |

### TC5 Vector Stage (`tc5-rtx3090.json` vs `out-tc5-cpu-v2`)

- **RTX 3090 (`tc5-rtx3090.json`):** `status = measurement_complete`, `algorithm = bit_knn_f32_rerank_v1`, `selected_vector_rows = 10000`, `candidate_k = 192`, `top_k = 10`, `recall_at_top_k = 1.0`, `embedding_device = "cuda:0"` (`GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`), `candidate_execution = "cpu/sqlite-vec"`, `rerank_execution = "cpu/sqlite-vec"`, `candidate_elapsed_ns = 2,247,978` (`2.25 ms`), `rerank_elapsed_ns = 2,595,623` (`2.60 ms`), `ground_truth_elapsed_ns = 33,080,033` (`33.08 ms`).
- **CPU (`out-tc5-cpu-v2`):** `status = device_unavailable`, `error_code = device_preflight_failed` (expected fail-closed behavior when CUDA is absent).

**What Track 4 & TC5 prove and what they do not establish:**

- Proves cross-SDK parity (`Rust`, `Python`, `TypeScript`, and read-only `MCP`) across `1k` CPU, `10k` RTX 3090 (`~114–118 qps` across Rust/Python/TS), `1k` Jetson Orin, and `recall_at_top_k = 1.0` on TC5 `10k` bit-kNN + exact-f32 rerank.
- Does **not** establish CPU `10k`/`50k`/`100k` Track 4 dense-embedder throughput: `out-track4-scale-latency-v3` `50k`/`100k` cells are excluded, and clean CPU `track4-scale-latency-10k` hit `status = blocked` (`SchedulerError` after the `300s` `drain()` timeout; `50k`/`100k` scaling is covered by Track 1 `scale-latency`).
- Jetson Orin `orin-track4/results-10k` (`database_bytes = 860,160`) is a `24-doc` smoke fixture and is **not** comparable to the `10k`-document RTX 3090 run (`database_bytes = 32,423,936`).
- `out-tc5-cpu-v2` (`device_unavailable`) is a CUDA preflight check, not a CPU vector-stage latency measurement.

---

## Cumulative LLM Spend Ledger & Reproduction

- **Cumulative LLM spend (`HITL-02`):** `~$11.73` total across all audited Track 1/2/3 runs (`<= $50.00` approved cap), consisting of Track 1 `dc-live-smoke` (`$0.0125`), Track 2 live runs (`~$2.37` across full, subset, pilot, and smoke runs), and Track 3 `hipporag2-v3-cached` (`$9.1413`).
- **Reproduction:** Benchmark drivers and configs live under `experiments/` (`experiments/run_track1.py`, `experiments/run_track2.py`, `experiments/run_track3.py`, `experiments/run_track4.py`, `experiments/sdk_drivers/`). Run `python3 experiments/run_track1.py --help` (and corresponding Track 2–4 entrypoints) after provisioning `.venv` via `bash scripts/setup-python-owned.sh --provision`.
