---
title: 0.8.37 goal feasibility and likelihood
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Goal feasibility and likelihood

## Forecast boundary

Audited base: `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`, current 0.8.36
implementation. Three native independent specialist audits inspected source,
contracts, tests and prior results. **No performance pilot or model run was
executed.** Percentages are subjective engineering forecasts, not statistical
confidence intervals, calibrated probabilities, or release-date commitments.
They assume bounded implementation/evaluation time, available target hardware,
and necessary owner rulings. No deadline or staffing level has been agreed.
Do not multiply these correlated estimates into an all-release probability.

The 0.8.35 benchmark is historical motivation. It measures some whole-query
boundaries, not isolated embedding time. 0.8.36 changed vector storage,
tokenization, hydration and property plans; establish a fresh matched control.

Owner ordering is recorded at seq-418; see the [tier schedule](priority-order.md).
The forecast table below remains unchanged by that scheduling decision.

The [amendment analysis](gate-1-amendment-analysis.md) separates capability ship
gates from empirical claim gates and identifies unresolved CPU/profile/risk
choices. Original forecasts and pilot thresholds below remain audit history;
the current proposed acceptance procedure is in the amendment/triage, not an
implicit ratification of these earlier heuristics. No new performance evidence.

## Goal-by-goal forecast

| Goal / exact event forecast | Delivery likelihood | Intended measured benefit | Recommendation |
| --- | --- | --- | --- |
| O1: opt-in bounded Best-Window cross-encoder scoring plus exact original UTF-8 winning span | 80–90% | 65–80% for useful late-evidence ranking/span gains at declared opt-in cost | Include behind window/pair and resource gates |
| O4: native property grouping within a declared candidate budget, truthful exhaustion, no caller over-fetch guess | 80–90% after scope ruling | 60–80% for better group coverage on duplicate-heavy held-out inputs | Narrow scope explicitly; original global guarantee stays unresolved |
| O4 as written: unconditional global top-K groups under arbitrary skew with existing finite arm/CE caps | Not supportable by current algorithm | Not established | Do not promise; exact group-aware retrieval needs separate design/envelope |
| Query-aware interleaving of graph seeds/targets with preserved traversal contract | 80–90% after API choice | 45–65% for held-out ranking gain; 25–45% for closing all three historical benchmark gaps | Adapter-only pilot before engine feature |
| Compact exact ID-tagged evidence-span package with reversible provenance | 85–95% | 40–60% for attribution improvement without accuracy/grounding loss; 25–40% for robust +10pp across both tracks | Include useful mechanics; gate quality claim independently |
| O8: genuine raw CE logits and defined pool statistics without another model pass | 90–95% | 50–70% for improved application risk/coverage tradeoff | Strongest implementation commitment; no universal abstention threshold |
| Candle tuning: at least 20% CPU efficiency improvement on nominated workload with unchanged identity | 70–85% | Same event, not yet measured | Profile batching/threading before introducing backend |
| CPU stretch bundle: 3–5x embedding speedup, 15–20 ms warm embedding, 30–50+ useful items/s | 35–55% | Same event, hardware/input-length dependent | Research-gated; cannot promise across all supported CPUs |
| 10k dense-ready campaign completes within unchanged 300 s deadline | 50–70% | Same event; includes backlog completion | Separate gate: aim >=40 useful items/s; 30/s is insufficient |
| No-provider precomputed-vector search with explicit profile identity/trust contract | 45–65% within this release; 75–90% conditional on approved contract | Capability delivery, not a latency/quality claim | Design-gated candidate |
| Loaded provider QueryOnly mode with projection disabled and honest readiness | 70–85% after contract approval | Capability delivery; distinct from no-provider search | Choose necessity before adding a second mode |
| Int8 drop-in retaining Candle identity and current strict numeric equivalence | <10% | Not a valid basis for mixing vectors | Reject; new profile/identity and explicit rebuild/fresh-store policy required |

## Why confidence differs

- O1 reuses batched TinyBERT scoring, but current fast tokenization has no
  offsets. Exact spans need a distinct opt-in preparation path. Reranking
  cannot recover a document absent from the first-stage candidate pool.
- Existing snippet `scored_bytes` denotes stored vector-head coverage, not CE
  winner coverage. Keep those meanings separate.
- A corpus can put every bounded retrieved child in group A and the first B
  child immediately past the cap. No fixed over-fetch multiplier proves global
  group completeness. A bounded implementation is a deliberate scope change.
- The graph benchmark adapter concatenates seeds before targets. The engine
  already has a graph retrieval arm, while `graph.expand` is deterministic
  traversal. Diagnose the adapter before adding another ranking pipeline.
- Answer context already has ID tags. Track 1 drops resolved evidence spans in
  its adapter. Historical compact-ledger treatment reduced attribution and
  grounding; smaller packaging is not evidence of better answers.
- Raw logits already exist but the shared cache retains sigmoid values. Preserve
  raw values directly; synthetic neutral fallback values are not measurements.
- True Candle batches exist but engine batching is opt-in. Larger batches can
  increase padding, contention, RAM and tails; worker count is not model count.
- Production accepts the pinned built-in provider or None; ORT is evaluation-only
  with different assets/identity and default pooling. Native ORT shipping and
  thin-device dense reads need owner-ratified policy changes.

## Smallest experiments and decision rules

All numeric margins below are **proposals for owner approval**, not accepted
release gates. Pre-register final corpus/query digests, metric definitions,
minimum effects, latency/RSS limits and repetition count before looking at
held-out treatment results. Use a development split to choose one policy, then
one held-out comparison; avoid picking the best result from many test sweeps.
Keep candidate recall, ranking, citation validity and answer attribution separate.

| Pilot | First falsification / proposed success rule | Stop or narrow when |
| --- | --- | --- |
| P0 current baseline (0.5–1 engineer-day) | Reproduce operation boundaries on fixed .36 artifact, CPU/ISA, token-length buckets, corpus, affinity and model digests; separate queue/tokenizer/forward/storage time | Baseline or labels invalid; repair experiment before judging feature |
| P1 O1 (1–2 pilot days; 4–8 total feature days) | Fixed-candidate and end-to-end tracks; head vs caps 2/4/8; exact Unicode spans; proposed +10pp late-evidence hit@10, <=2pp head-control recall loss, <=2x opt-in p95 for one declared cap | No useful cap; candidate recall is actual bottleneck; no-answer harm outside approved margin |
| P2 grouping (1–2 diagnostic days, implementation estimate after contract) | A-heavy groups with B just past caps, small exhaustive test oracle, lexical/vector/hybrid/CE/graph paths; report group coverage and exhaustion | Global guarantee demanded but no affordable completeness algorithm; bounded result misreported complete |
| P3 graph (1–2 pilot days; 4–8 total feature days) | Same candidate union, seeds-first vs query-scored interleaving, outgoing/both with equal work budgets; proposed +3pp held-out R@10 and <=2pp support loss | Oracle candidate recall low, no held-out gain, or adapter fix alone suffices |
| P4 evidence (mechanical first; paid evaluation separately authorized) | Exact source map and total rendered budget; fixed results/reader/judge/token ceiling; proposed +5pp attribution with <=2pp accuracy/grounding loss and paired uncertainty reported | Compression loses grounding; tags already present explain supposed change; cohort consumed |
| P5 O8 (small deterministic fixture before real model) | Extreme logits, failed pair, graph cache reuse, all-pool vs final-K, no extra forwards, disabled ranking unchanged | Synthetic scores enter measured stats; counters double-count cache reuse |
| P6 Candle (1–2 pilot days) | Bounded batch/threads/length grid, paired load controls; proposed >=20% useful throughput or isolated-embedding improvement; preserve strict reopen probes and quality | Only larger timeout or write acknowledgement improves; p95/RSS regress outside margin |
| P7 int8 (1–2 standalone pilot days after asset approval) | Production-matched pooling/truncation, pinned reproducible assets, query/ingest and held-out noninferiority; separate new identity | Strict old-identity probes fail: never loosen them; insufficient speed or native-runtime qualification cost |
| P8 thin-device (1–2 design days, 3–6 later implementation/verification days) | Shared validated request path; supported-provider vectors vs no-provider results, scope/frozen eligibility, mean centering, wrong identity/dimension/NaN/zero norm refusals | Identity metadata mistaken for authentication; no-provider safety assumptions unresolved |

Effort ranges are rough per-goal engineering effort, not additive calendar
promises. Shared score/cache work reduces duplication; evaluation, packaging and
cross-platform work can dominate. Scope all pilots before an implementation
schedule is accepted. Broad all-goal success remains uncertain.

## Evidence

- [Retrieval audit](../research/retrieval-audit.md).
- [Surface and evidence audit](../research/surface-audit.md).
- [CPU and thin-device audit](../research/cpu-audit.md).
- [Historical benchmark](../../../../docs/benchmarks/index.md).
- [Accepted chunking direction](../../../notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md).
