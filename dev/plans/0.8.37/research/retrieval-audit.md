---
title: 0.8.37 retrieval-audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# 0.8.37 retrieval feasibility audit

Date: 2026-12-12. Baseline: `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`, checkout `/mnt/data/worktrees/fathomdb-0.8.37`. Read-only product-code audit; no benchmark, model, or implementation run was performed.

## Meaning of likelihood

Ranges below are subjective engineering forecasts, not measured confidence intervals or calibrated statistical probabilities. They assume the existing .36 architecture, available developer/hardware time for normal bounded feature slices, no schema change, and preservation of eligibility/scope/evidence and disabled-path behavior. There is no promised release date. Feature delivery and quality improvement are separate events.

| Goal | Concrete success definition | Delivery likelihood | Likelihood of intended measured improvement | Evidence / effort |
| --- | --- | --- | --- | --- |
| O1 bounded Best-Window CE and winning UTF-8 byte span | Opt-in finite per-candidate windows and per-query pair cap; deterministic max-logit winner and valid original-body byte span returned through search/evidence/snippets; disabled path unchanged; CPU/CUDA failure semantics preserved | 80–90% | 65–80% for useful late-evidence span/ranking gains at acceptable *opt-in* cost on a declared held-out long-document workload; below 50% for assuming unchanged head-only latency or general no-answer improvement | Existing batched CE and snippet seams; independent consumer aggregate emulation supports direction, but bounded native CPU results are absent. Medium/large feature: roughly 4–8 engineering days plus measured qualification, tentative not schedule commitment. |
| Relevance-ranked graph expansion | Bounded query-aware ranking of seed and hop candidates, explicit deterministic ties and provenance, no silent change to explicit-seed traversal semantics | 80–90% after contract choice | 45–65% for held-out gain over matched .36 baseline; 25–45% for closing the .35 MuSiQue R@10 gap to .70–.72 *and* materially improving both LoCoMo multi-hop and LME multi-session | Concrete adapter ordering artifact exists, but ranking is not equivalent to reasoning and current .35 comparisons are not a .36 baseline. Medium/large: roughly 4–8 engineering days plus evaluation and API parity if promoted into engine. |

The all-dataset graph outcome is substantially less likely than merely implementing an interleaved ranking option. Do not turn the historical .35 figures into mandatory numerical acceptance criteria without fresh .36 baselines and an agreed minimum effect.

## O1 code grounding

- `src/rust/crates/fathomdb-embedder/src/candle_reranker.rs` fixes pair window at 512 tokens; the same file caps an inference batch at 32. the same file configures tokenizer pair truncation. the same file returns raw logits for one query/passage, and the same file chunks arbitrary passage lists into bounded batches. The natural implementation seam already exists; a new model is unnecessary.
- `candle_reranker.rs` implements .36 prefix optimization. It intentionally preserves head-only behavior and calls `encode_batch_fast`. Pinned tokenizers 0.20.4 upstream Rust `tokenizer/mod.rs` documents that `encode_fast` does not compute offsets. O1 cannot derive truthful byte spans from current fast outputs; prepare offset-preserving passage windows on the opt-in route and retain current cheap route when disabled.
- `src/rust/crates/fathomdb-engine/src/rerank.rs` caches only sigmoid CE scores by `RecordKey` across seed/final passes. O1/O8 need a per-query cached result carrying raw max logit, chosen span, and scoring policy, reused across those passes; do not re-run windows or overwrite with head-only scores.
- `src/rust/crates/fathomdb-engine/src/snippet.rs` already represents half-open original-body byte windows and grapheme-safe snippets. `SnippetV1.scored_bytes` (the same file) explicitly means coverage of the actual stored *head vector*, so a CE window must have a distinct attribution field rather than changing that meaning.
- `src/rust/crates/fathomdb-engine/src/search/fusion_stage.rs` assembles snippets after ranking and attaches vector coverage. It can consume a winner sidecar keyed by full record identity. It must not silently claim that the smaller 300-byte displayed snippet contains the evidence merely because a 512-token scoring window did.

### Evidence strength and limits

Tracked `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md` reports the accepted direction: caller-owned structure-aware chunking, bounded Best-Window CE, no overflow vector multiplication. It does not contain native .36 capped CPU/CUDA receipts.

Untracked external aggregate evidence on an older release was inspected as a
hypothesis source, not a reproducible current baseline. Its apparent gains mix
reranking and caller abstention policy; latency and no-answer tradeoffs remain.
Consumer-specific details and private figures are deliberately omitted here.
No native bounded 0.8.36 CPU/CUDA result was reproduced in this audit.

### Smallest useful falsification experiment

Before broad implementation, freeze an installed .36 baseline and a public/permissioned held-out corpus stratified by evidence position (head / 512–2k / 2–4k / 4–8k+), lexical overlap, Unicode normalization, and no-answer status. Keep first-stage candidate lists fixed in one track to isolate reranking, and run an end-to-end candidate-recall track separately. Compare head-only to fixed caps (e.g. 2/4/8 windows with explicit stride and total pair budget) using the same model, query pool, and caller policy. Include realistic max document sizes, overlong queries, empty/short documents, and ties. Time tokenization/offset creation plus forward plus snippet/evidence extraction, not model forward alone, on CPU and RTX/Orin if those artifacts are claimed.

Proposed go/no-go: (1) hard correctness caps hold and original-body spans are exact; (2) at least one cap improves held-out late-evidence hit rate with paired uncertainty reported and no unacceptable control/no-answer or resource regression under owner-agreed limits; (3) otherwise narrow the opt-in envelope, keep default head behavior, or defer. No-answer calibration remains caller-owned and is not a criterion O1 can guarantee.

## Graph ranking code grounding

There are three distinct surfaces; the scope needs to name which it changes:

1. `GraphExpandRequestV1` in `graph_expand/types.rs` is bounded constrained traversal with query FTS seeds or caller-ordered explicit seeds. `execution.rs` defines deterministic target order by hop, seed ordinal and origin fields. the same file sorts all visited candidates by origin then truncates to `result_limit`. Explicit seeding has no query text to score.
2. `SearchExpandResult` in `graph_expand/traversal.rs` promises search hits first, then expanded logical IDs; the same file alphabetizes expanded nodes and appends them. Changing union order changes documented public contract.
3. Native hybrid search graph arm in `search/fusion_stage.rs` already supports reranked fused seeds, `GraphSeedMode::FusedTopK|Both`, shared CE cache, and graph candidates which enter fusion. Avoid building a redundant fourth ranking pipeline.

The .35 benchmark artifact is narrower than a missing engine ranking capability: `experiments/adapters/fathomdb_track3.py` requests `direction="outgoing"`, `result_limit=top_k`, then unconditionally concatenates `(*expanded.seeds, *expanded.targets)`. That list feeds retrieval metrics. The cheap first experiment is to re-score and interleave the same collected candidates **in the adapter**, with no product change, and compare outgoing/both under the same work and candidate bounds. Do not use gold IDs to order or select candidates. Do not attribute adapter-only improvement to a shipped engine feature.

### Risks and prerequisites

- A ranked combined result requires an explicit query for explicit-seed requests or a separate retrieval option; preserve deterministic traversal/origin evidence contracts and literal-byte compatibility expectations unless deliberately amended.
- Current targets are truncated before a consumer can score them. A post-top-K reranker cannot recover a dropped supporting hop. Experiment separately with a bounded larger candidate pool and report work/latency; avoid an unbounded overfetch promise.
- Seed BM25 scores, target lexical/vector scores, and CE logits are different scales. CE scoring the union is simpler than summing raw values; hop/seed priors require held-out tuning and an inspectable formula.
- `direction="both"` increases reachable distractors/work. Association does not imply answer support, temporal validity, or causality.
- LoCoMo/LME multi-session misses may need extraction/data modeling or candidate generation, not order changes; no evidence establishes a shared root cause across three benchmarks.

### Smallest useful falsification experiment

Freeze current .36 dataset transformations and exact query IDs. Retain candidate IDs, origin, original rank, and score for each query; compute candidate recall separately from Recall@K. Compare original seed-first, query-only union CE ranking, bounded hop/seed priors, and outgoing/both. Tune on a development split, freeze policy, then evaluate held-out MuSiQue and per-class LoCoMo/LME without new LLM spend where existing gold retrieval labels suffice. Answer metrics require separately authorized same-reader/judge runs. Report paired deltas/uncertainty, latency, and work/RSS. Stop if oracle candidate recall is low or no held-out gain survives; fix adapter first if that is sufficient, rather than widening product scope automatically.

## Testing adequacy and architecture proposals (prework 4/5)

Retain existing hard oracles:

- `tests/test_hooks_projections/slice60_graph_expand.rs` literal response bytes, explicit seed order, zero-depth semantics; the same file result-limit selection after full walk; the same file query graph seed intentionally avoids dense embedding; cases also cover budget, direction, inactive/superseded edges, temporal/scope and index plans.
- Existing graph historical tests (`tests/default_slices/slice38_historical_graph.rs`) and `tests/test_hooks_core/slice20_graph_evidence.rs` protect frozen evidence and origin mapping.
- `candle_reranker.rs` and surrounding model tests compare batched/single inference across chunk boundaries. Engine `rerank/tests.rs` and `tests/default_reranker_suite/` cover blend/fallback behavior; `tests/support/slice72_gpu_telemetry.rs` covers device and allocation execution.

Missing acceptance oracles for proposed features: exact byte-span normalization under non-ASCII/tokenizer normalization; query-budget-aware passage length; window and total pair cap enforcement including error fallback; winner tie/order determinism; cache reuse across fused-seed/final rerank; off-path byte-identical results; evidence/source locator mapping; pooled observation count including losing candidates; and held-out quality/resource comparisons that do not regenerate gold.

Architecture/doc CRUD should be drafts until Gate 1: new opt-in search scoring controls and response sidecar in governed contracts; amend match-centred snippet design with CE span semantics distinct from vector coverage; choose graph traversal versus ranked retrieval carrier and update the governing graph interface/ADR only for approved changes. No stored-span overflow support, schema migration, engine abstention verdict, WAL redesign, or consumer-specific parent model is necessary for these goals.

External primary reference checked 2026-12-12: Hugging Face Tokenizers Encoding API documents offsets and overflow/truncation mechanics: [Tokenizers API](https://huggingface.co/docs/tokenizers/python/master/api/reference.html). This supports mechanism availability, not FathomDB quality or performance. The exact pinned Rust source above is the authority for the current fast/no-offset behavior.

## Proposed pilot preregistration (owner review required)

These numbers are candidate practical-effect rules, **not accepted gates** and not results. Freeze them with query IDs, split, cap policy, baseline artifact hash and hardware before measuring any treatment.

- **O1 minimum pilot:** about 120 late-evidence queries (balanced across 512–2k / 2–4k / 4–8k+), 60 head controls and 40 no-answer queries; assess one development split, lock one window cap, then evaluate untouched test queries grouped by source document to prevent leakage. Primary effect: at least +10 percentage points evidence-hit@10 over .36 head-only with fixed first-stage pools; report paired bootstrap interval and discordant counts. Secondary: no more than 2 pp control recall loss. Report no-answer false acceptance separately rather than assuming improved CE maxima preserve it. The product default stays off. Proposed acceptable opt-in envelope: at least one cap completes within 2× head-only p95 on declared hardware and bounded memory, with disabled-path within normal paired noise (propose 5% p95 budget). An underpowered pilot showing direction is a go for a larger preregistered confirmation, not proof of a statistically established general gain. If first-stage candidate oracle recall is below the desired answer-retrieval target, O1 alone cannot reach it.
- **Graph minimum pilot:** use existing 100 MuSiQue queries if still available with exact transformations; split by document/question family, tune only on development cases and preserve a held-out set. Primary candidate effect: +3 pp held-out Recall@10 over the exact .36 adapter baseline with no more than 2 pp Complete Support@10 loss. Track LoCoMo multi-hop/LME multi-session as separate replication cohorts; their .35 30-query/9-query classes are too small to support strong broad forecasts. Expand held-out samples or report exact uncertainty. Require bounded work/candidate limits and report latency against the same baseline. A +3 pp result on 50 held-out questions is only one or two changed answers and should trigger confirmation rather than a release quality claim. Candidate ceiling, ranking gain, and adapter-versus-native effect must remain separately labeled.
- **Effort decomposition:** O1 offset/window/budget spike 1–2 engineer-days; native wiring/caching/SDK parity 2–4; tests and CPU/GPU measurement 1–2 (4–8 total, excludes unavailable CI/hardware waiting). Graph adapter diagnosis and held-out comparison 1–2; if supported, bounded native scoring contract/wiring 2–4; regression/parity/qualification 1–2 (4–8 total). These are engineering effort ranges after requirements settle, not elapsed delivery dates, and the same rerank cache/score sidecar work should be shared with O8 rather than counted twice.
