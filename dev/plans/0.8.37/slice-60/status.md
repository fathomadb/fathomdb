---
title: FathomDB 0.8.37 Slice 60 Status & Empirical Checkpoint Receipts
status: COMPLETE_ON_RELEASE_BRANCH
target_release: 0.8.37
date: 2026-12-14
---

# Slice 60 Status — Four Bounded Empirical Checkpoints

**Authority:** `dev/steward/steward-ledger.jsonl` (`seq-419`, `seq-420`, `seq-422`), `dev/plans/0.8.37/slice-60/plan.md`, and `dev/plans/0.8.37/gate-2/manifests/acceptance.json`. All four checkpoints are non-blocking; zero product code (`src/rust/`, `src/python/fathomdb/`, `src/ts/`) was edited, total external spend was `$0.00`, and zero network downloads were performed.

## 1. Source Binding & Execution Envelope

- **Branch / base SHA:** `llm/0.8.37-s60-eval` off `2ef501ee5f913fb88c75ab0fedf1f96b4d30d776` (`source_delta_sha256` at wheel build: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`).
- **Checkout-owned native wheel (`.cache/agent/python-native.json`):** `wheel_sha256` `a434476c025cedcc0df2fecb4dda8335d1ed4a831662468bbdf7c0ea244d7802`, `_fathomdb.abi3.so` `sha256` `45a8f654fa08ce12e3f8c9562ba8bc7719752f8e1f7e8c2d5897022454ccf80d`, features `pyo3/extension-module,default-embedder,default-reranker`, ABI `cpython-312-x86_64-linux-gnu`.
- **Host / affinity:** `AMD Ryzen Threadripper PRO 5945WX 12-Cores` (non-VNNI AVX2: `avx`, `avx2`, `fma`; no `avx_vnni` or `avx512_vnni`), pinned to CPU cores `[0, 1, 2, 3]` with `CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu`.
- **Prospective manifests locked prior to measurement:**
  - `dev/plans/0.8.37/slice-60/60a-manifest.json`
  - `dev/plans/0.8.37/slice-60/60b-manifest.json`
  - `dev/plans/0.8.37/slice-60/60c-manifest.json`
  - `dev/plans/0.8.37/slice-60/60d-manifest.json`

## 2. Disposition Summary

| Checkpoint | Requirement | Disposition | Primary Evidence Receipt | Wall / CPU / Spend |
| --- | --- | --- | --- | --- |
| **60A** Adapter-first graph | `R37-GRAPH-CONTROL` | **`INCONCLUSIVE`** (no engine ranking pipeline opened) | `data/0.8.37/slice-60/60a-results.json` | `7.72s` wall / `7.59s` CPU / `$0.00` |
| **60B-1** Span attribution & packaging | `R37-ATTRIBUTION-CONTROL` | Packaging controls **`PASS`**; Answer-quality cell **`UNAVAILABLE`** | `data/0.8.37/slice-60/60b1-packaging.json` | `6.73s` wall / `6.75s` CPU / `$0.00` |
| **60B-2** R3 risk/coverage policy | `R37-RISK-CURVE` | Primary `win_4` **`INCONCLUSIVE`** (diagnostic `win_2` `PASS`; no engine abstention verdict) | `data/0.8.37/slice-60/60b2-risk-curve.json` | `327.43s` wall / `783.28s` CPU / `$0.00` |
| **60C** Single 10k / 300s readiness | `R37-READY-CHECKPOINT` | **`UNMET`** (7,808 / 10,000 vector cursors at 300.00s; `useful_items_per_second: null`) | `data/0.8.37/slice-60/readiness-10k.json` | `300.00s` wall / `679.86s` CPU / `$0.00` |
| **60D** Standalone int8 ORT pilot | `R37-INT8-COMPARAND` | **`UNAVAILABLE`** (offline ADR/go-no-go packet) | `data/0.8.37/slice-60/60d-unavailable-receipt.json` | `<1s` wall / `$0.00` |

## 3. Detailed Checkpoint Results

### 60A — Adapter-First Graph (`R37-GRAPH-CONTROL`) -> `INCONCLUSIVE`

- **Command & exit:** `CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu FATHOMDB_BIN=$PWD/target/release/fathomdb PYTHONPATH=$PWD taskset -c 0,1,2,3 .venv/bin/python -m experiments.slice60_checkpoints 60a --work-dir /mnt/data/fathomdb/0.8.37/slice-60/60a-run2 --output data/0.8.37/slice-60/60a-results.json` -> **exit `0`**.
- **Control vs treatment:** Immutable `"concat"` control (`(*expanded.seeds, *expanded.targets)`) vs opt-in adapter-only `"interleave"` mode (`order_graph_candidates` in `experiments/adapters/fathomdb_track3.py`) reordering only the exact same collected candidate IDs under identical `GraphExpandRequestV1` calls (`same_candidate_violations: 0`, `scope_violations: 0`, zero gold access, unmodified `GraphExpandResultV1`).
- **`musique_100` (`1997` nodes, `24130` edges, `100` queries: `50` answerable / `50` abstain, `embedder=default`, mean `9.99` seeds + `9.89` targets = `19.88` candidates, mean `2201.77` work units, ingest `1.29s`, p50 `53.75 ms`, p95 `80.58 ms`):**
  - **Candidate oracle recall (order-independent):** answerable fractional **`99.50%`**, answerable complete support **`98.00%`** (all 100: `99.75%` / `99.00%`). The existing engine traversal already collects nearly all required support.
  - **Answerable Recall@10 (`n=50`):** concat **`57.17%`** -> interleave **`69.67%`**, paired delta **`+12.50 pp`** (10,000-draw bootstrap 95% CI `[+1.83 pp, +22.83 pp]`, **26** treatment wins, **11** control wins, 13 ties).
  - **Answerable Complete Support@10 (`n=50`):** concat **`24.00%`** -> interleave **`36.00%`**, paired delta **`+12.00 pp`** (95% CI `[-6.00 pp, +30.00 pp]`, **13** treatment wins, **7** control wins, 30 ties).
  - **All-100 queries:** Recall@10 `78.58% -> 84.83%` (`+6.25 pp`, 95% CI `[+0.75 pp, +11.58 pp]`); Complete Support@10 `62.00% -> 68.00%` (`+6.00 pp`, 95% CI `[-3.00 pp, +15.00 pp]`).
- **`graph_1to3_hop_temporal` (`30` nodes, `24` edges, `24` queries: `18` answerable / `6` abstain, explicit seeds, `embedder=none`, p50 `0.82 ms`, p95 `3.91 ms`):**
  - Oracle recall `100.0%`, Recall@10 `100.0% -> 100.0%` (`delta 0.00 pp`), Complete Support@10 `100.0% -> 100.0%` (`delta 0.00 pp`), `0` discordant cases, `0` scope violations.
- **Peak RSS:** `329.72 MiB`.
- **Closure rationale:** Adapter-only interleaving recovers `+12.50 pp` fractional Recall@10 (`+12.00 pp` Complete Support@10) on answerable `musique_100` without touching engine traversal or ranking, showing that adapter concatenation caused the top-10 loss. Because `n=50` answerable Complete Support@10 CI crosses zero (`[-6.00 pp, +30.00 pp]`) and Recall@10 CI lower bound (`+1.83 pp`) sits below `+3 pp`, 60A closes honestly as **`INCONCLUSIVE`** for broad superiority claims and opens **no** engine graph-ranking slice.

### 60B-1 — Span Attribution & Packaging Controls (`R37-ATTRIBUTION-CONTROL`) -> Packaging `PASS` / Answer Quality `UNAVAILABLE`

- **Command & exit:** `CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu FATHOMDB_BIN=$PWD/target/release/fathomdb PYTHONPATH=$PWD taskset -c 0,1,2,3 .venv/bin/python -m experiments.slice60_checkpoints 60b1 --work-dir /mnt/data/fathomdb/0.8.37/slice-60/60b1-run4 --output data/0.8.37/slice-60/60b1-packaging.json` -> **exit `0`**.
- **Dataset:** `nfcorpus` (`3633` docs, `323` queries, CPU FTS mode, peak RSS `125.71 MiB`).
- **Cell 1 — Unchanged old adapter baseline (`experiments/adapters/fathomdb_track1.py`):** Discards resolved spans; `elapsed 4.01s`, `recall_at_5 = 0.1237`, `recall_at_10 = 0.1552`, `ndcg_at_10 = 0.3266`, `mrr = 0.5303`, `scope_isolation_violations = 0`.
- **Cell 2 — Span-preserving control (`preserve_resolved_evidence_spans`):** Ingest `0.98s`, `308/323` queries with hits, **`2,680` retained resolved spans**, **`323/323` exact UTF-8 byte-span verified**, `0` foreign/stale violations; rendered bytes mean `13,346.7 B`, p95 `19,038 B`, max `27,287 B`; query p50 `4.92 ms`, p95 `6.56 ms`.
- **Cell 3 — Slice 40A `fathomdb.pack_evidence` treatment (`budget_bytes = 8192`):** Over identical frozen-context resolved items, emitted **`1,440`** spans and omitted **`1,240`** oversized spans (`0` empty spans), **`323/323` bijective labels**, **`323/323` exact rendered-slice UTF-8 equality**, `0` foreign/stale violations; rendered bytes mean `6,691.9 B`, p95 `8,140 B`, max `8,191 B <= 8,192 B`; query+pack p50 `5.35 ms`, p95 `7.00 ms`.
- **Cell 4 — Answer-quality claim cell (`+5 pp` attribution, `<= 2 pp` accuracy/grounding loss):** Closed **`UNAVAILABLE`** under `$0` ceiling (`google-genai` absent from `.venv`, no paid `ReaderJudgeClient` authorization, no fixed `0.8.37` answer outputs).

### 60B-2 — R3 Risk/Coverage Policy (`R37-RISK-CURVE`) -> Primary `win_4` `INCONCLUSIVE` (Diagnostic `win_2` `PASS`)

- **Command & exit:** `CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu PYTHONPATH=$PWD taskset -c 0,1,2,3 .venv/bin/python data/0.8.37/slice-60/r3_risk_curve.py --work-dir /mnt/data/fathomdb/0.8.37/slice-60/60b2-full --output data/0.8.37/slice-60/60b2-risk-curve.json --probe-n 5 --max-projected-wall-s 1500 --window-caps 4 2` -> **exit `0`**.
- **Dataset & timing:** Locked QASPER (`dev/plans/0.8.37/slice-20/input-lock.json`, `EACH_QUALITY_CASE_OWN_SOURCE_PAPER_ONLY`): `375` dev families (`250` pos / `125` neg; `371/375` FTS+CE measured, `4` no-hit non-acceptances) and `700` held-out families (`500` pos / `200` neg; `691/700` measured, `9` no-hit non-acceptances). Five-family probe took `1.74s` wall (projected `374.3s <= 1500s`); full run took `113.48s` dev + `212.21s` held-out (`325.69s` wall, `779.33s` CPU = `0.216 CPU-hr`), peak RSS `572.04 MiB`.
- **Primary predeclared policy `win_4` (`CeWindowOptions(max_windows=4, max_total_pairs=4)` vs `head_only` control):**
  - Dev-only 95%-recall calibration (frozen before held-out; `250/250` pos scoreable): `head_only` threshold `-10.4205` (`95.2%` dev recall, `238/250`), `win_4` threshold `-9.6999` (`95.2%` dev recall, `238/250`).
  - Held-out recall (`n=500` pos): `head_only` **`94.4%`** vs `win_4` **`95.4%`**.
  - Held-out FAR (`n=200` neg): `head_only` **`89.5%`** vs `win_4` **`90.5%`**, observed `delta_FAR = +1.00 pp` (`k01 = 8`, `k10 = 6`, `k11 = 173`, `k00 = 13`).
  - Conservative exact Clopper-Pearson bounds: `lower_delta = -4.67 pp`, **`upper_delta = +6.62 pp`** (`> 3.00 pp` margin) -> **`INCONCLUSIVE`**.
  - Diagnostic AUROC (scoreable subset): dev `0.5028 -> 0.5156` (`98.93%` scoreable); held-out `0.5695 -> 0.5879` (`98.71%` scoreable).
- **Secondary diagnostic policy `win_2` (`CeWindowOptions(max_windows=2, max_total_pairs=2)`, diagnostic only per `acceptance.json`):**
  - Dev threshold `-9.9830` (`95.2%` dev recall). Held-out recall `94.4% -> 94.6%`. Held-out FAR `89.5% -> 87.0%`, `delta_FAR = -2.50 pp` (`k01 = 1`, `k10 = 6`, `k11 = 173`, `k00 = 20`), Clopper-Pearson `lower_delta = -6.40 pp`, **`upper_delta = +1.65 pp <= 3.00 pp`** -> diagnostic **`PASS`**. Held-out AUROC `0.5695 -> 0.5721`.
- **Governance boundary:** `engine_abstention_verdict: false`. Dataset-specific caller thresholds are not converted into engine abstention behavior, and diagnostic `win_2` does not override the predeclared primary `win_4` (`INCONCLUSIVE`) verdict.

### 60C — Single 10k / 300s Readiness Checkpoint (`R37-READY-CHECKPOINT`) -> `UNMET`

- **Command & exit:** `CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu PYTHONPATH=$PWD taskset -c 0,1,2,3 .venv/bin/python data/0.8.37/slice-60/readiness_once_60c.py --db-dir /mnt/data/fathomdb/0.8.37/slice-60/60c --receipt-copy data/0.8.37/slice-60/readiness-10k.json` -> **exit `0`**.
- **Result (single attempt, unchanged `300s` deadline, timer started before `engine.write`):**
  - `write_ack_seconds`: `1.215s` (`committed_rows: 10,000`), `drain_budget_seconds`: `298.785s`.
  - `first_write_to_observed_readiness_seconds`: `300.001s` (`SchedulerError` at deadline).
  - Observed state after deadline: `canonical_rows_observed_after_timing: 10,000`, `distinct_vector_write_cursors_observed: 7,808` (vs Slice 10 B04's `7,168`), `pending_count: "2192"` (vs B04's `"2832"`), `failed_count: "0"`, nonvector `bucket` projection `not_declared` (accepted as non-failure), vector `dense` projection `embedding`.
  - `dense_ready: false`, **`useful_items_per_second: null`** (partial drain rate is never reported as completed useful throughput), peak RSS `1,788.6 MiB` (`1,875,443,712 B`), DB size `30.12 MiB`, CPU `679.86s`, host load `10.57 9.19 7.21`.
- **Preserved baseline:** Slice 10 B04 receipt (`readiness-10k.json` in `fathomdb-0.8.37`) was untouched. Under `seq-419/420`, this miss does not block `0.8.37`, authorize ORT shipping, or extend the `300s` deadline.

### 60D — Standalone int8 ORT Pilot (`R37-INT8-COMPARAND`) -> `UNAVAILABLE`

- **Command & exit:** `CUDA_VISIBLE_DEVICES="" FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu PYTHONPATH=$PWD taskset -c 0,1,2,3 .venv/bin/python -m experiments.slice60_checkpoints 60d --output data/0.8.37/slice-60/60d-unavailable-receipt.json` -> **exit `0`**.
- **Verified offline blockers (`network_downloads_attempted: false`, `$0.00`):**
  1. Host CPU (`AMD Ryzen Threadripper PRO 5945WX`) is **non-VNNI AVX2** (`avx2`/`fma` present, `avx_vnni` and `avx512_vnni` absent), so any U8S8 quantization requires a reduced-range or U8U8 saturation control.
  2. **Zero** int8 `.onnx` models exist in local caches.
  3. Cached FP32 `model.onnx` (`/home/coreyt/.cache/fathomdb/embedders/onnx/bge-small-en-v1.5/model.onnx`, `133,111,201 B`) has SHA-256 `c92689ecdefc35c3b533f68449cf1a50e7a1301736d8031372b0fa70e862c5a5` != pinned `dev/tools/onnx/export-requirements.txt` digest `4346fadab58746974cd43c20e3dca57ca69be69a3b8d5e69ea35185c5189feda`.
  4. Checkout `.venv` lacks `onnx` (`1.23.2`) and `onnxruntime` (`1.26.0`) Python wheels offline (while `libonnxruntime.so.1.26.0` is cached at `50775d39...`).
  5. `src/rust/crates/fathomdb-embedder/src/ort_bge.rs` defaults to `OrtPooling::Cls` (not Candle's attention-mask `Mean` pooling) and hardcodes single-item `[1, len]` shapes.
- **ADR / go-no-go recommendation:** `NO_GO_FOR_0_8_37_PRODUCTION_INTEGRATION` (detailed rationale and unblock checklist recorded in `data/0.8.37/slice-60/60d-unavailable-receipt.json`).

## 4. Verification Exits

- `PYTHONPATH=$PWD .venv/bin/python -m pytest experiments/tests/test_slice60_checkpoints.py -v`: **exit `0`** (`7 passed`).
- `PYTHONPATH=$PWD .venv/bin/python -m pytest tests/experiments/test_slice20_track1.py tests/experiments/test_slice20_track3.py -q`: **exit `0`** (`10 passed, 6 skipped` — external optional adapters skipped).
- `.venv/bin/ruff check experiments data/0.8.37/slice-60`: **exit `0`**.
- `.venv/bin/pyright --pythonpath .venv/bin/python experiments/slice60_checkpoints.py experiments/tests/test_slice60_checkpoints.py data/0.8.37/slice-60/`: **exit `0`** (`0 errors, 0 warnings`).
- `./scripts/agent-lint-md.sh`: **exit `0`**.
