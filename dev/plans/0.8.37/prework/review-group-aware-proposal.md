---
title: 0.8.37 group-aware bounded proposal independent review
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Independent review — group-aware bounded proposal

Date: 2026-12-12. Read-only review of the revised proposal and independent
source audit at `0fee614bf`.

**APPROVE — proposed scope/design analysis only. No P1/P2 findings.**

- The recommendation is explicitly revised from the earlier dual-mode direction,
  without treating the supplied critique as an owner ruling. H2 remains open;
  no default, API, implementation or rescheduling authority is inferred.
- Anti-skew admission before lossy candidate caps is distinguished from grouping
  final hits. The proposal covers direct/preselected vector routes and flags
  lexical, graph, fusion/hydration and CE caps as separate design touchpoints.
- Internal candidate allowance is correctly separate from final max_per_group,
  allowing Hamming/f32/CE winner disagreement without claiming global winners.
- Total retained candidates, keys/bytes, per-group state and stale heap entries
  are bounded explicitly; per-group quotas alone are not described as bounded
  global memory. Constant pass count is not represented as constant latency.
- Record identity and fusion/CE population semantics remain explicit. Different
  child contributions cannot be combined into a fictitious winning-child score;
  CE head/tail scales require a declared final order.
- Snapshot/WAL pinning and cancellation are retained as real constraints;
  avoiding another refill transaction is not claimed to remove held snapshots.
- Telemetry/exhaustion populations and approximate completeness are stated
  honestly. No group count or global f32/CE guarantee is inferred from scanning
  binary-vector slots.
- No product/test/model/performance run is claimed. Existing probabilities and
  Tier 2 grouping placement remain unchanged pending measured evidence.
- Avoiding speculative Exact API work is grounded in present support/maintenance
  cost, while pre-1.0 contract changes remain possible under repository policy.

No repository edits or runtime validation were performed by this review.
