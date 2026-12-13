---
title: 0.8.37 Gate 1 amendments independent synthesis review
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Independent review — Gate 1 amendment synthesis

Date: 2026-12-12. Read-only review of the proposed synthesis, source/acceptance
audit, and reranker dispatch boundary at base `0fee614bf`.

**APPROVE — amendment analysis only. No P1/P2 findings.**

- Suggested H1-H5 text remains unruled; priority seq-418 stays settled. Core
  selection, execution priority and empirical claim gates are kept separate.
  No probability, deadline, implementation or publication authority is invented.
- The >=20% Candle hard-gate conflict is exposed as an owner acceptance decision;
  profiling completion is not mislabeled as an achieved speed effect. Query and
  ingest metrics are separate, with no post-hoc best-metric substitution.
- H4 is limited to compatible query vectors over an existing supported profile,
  not arbitrary model enrollment/ingestion. Identity metadata is not execution
  authentication, and provider-free operation cannot perform provider probes.
- No-answer calibration stays application-side. False acceptance at a nominated
  recall target and AUROC are not conflated; development thresholds, held-out
  achieved recall and paired uncertainty are explicit. The effect of maximizing
  correlated window scores is not overstated as inevitable AUROC degradation.
- Cap-aware latency budgets and the 2% control budget remain provisional, need
  declared hardware/operation/absolute ceilings and resolvable measurements;
  inconclusive evidence cannot become a pass by repeated sampling.
- Evidence-adapter changes use a corrected control before helper treatment;
  graph adapter ordering remains a possible causal factor, not a proved defect.
  Raw citation syntax and attribution/support are distinguished.
- Production ORT is outside the proposed .37 release; a Candle miss reopens
  scope/ADR decisions instead of silently authorizing a backend. No arbitrary
  future release slot is commissioned.
- Remaining questions concern ratification and product-risk choices. Internal
  test/statistical machinery is left for autonomous concrete manifest drafting.

Minor wording clarification sent to the writer: no-provider query input removes
embedding-model weights, while explicitly optional CE can still require reranker
weights. The final H4 wording should preserve that distinction rather than imply
all-model absence solely from embedder=None. This is a drafting clarification,
not a substantive approval blocker for the proposed scope.

No repository changes, benchmarks, model runs or full validation performed.
