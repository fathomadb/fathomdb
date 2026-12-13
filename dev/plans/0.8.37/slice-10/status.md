---
title: Slice 10 completed handoff
status: COMPLETE
target_release: 0.8.37
date: 2026-12-13
---

# Slice10 — completed locally

Closed on local `dev/0.8.37` at receipt commit `98c733adcb1becb82454ef86f5e098131c1e8f5f`; this
is not an origin/main or publication claim. Seq-424 initial scope, seq-425
verification extension and seq-426 final mechanical campaign are fulfilled.
No further Slice10 measurement is scheduled. See [one handback](../gate-2/slice-10-final-handback.md).

- Owned .36CPU control, both initial RED-first prerequisites and the final
  mechanical runner are complete with independent review.
- Full verifier passed clean `606a99e61` in30m32s (68passed/2skipped suites).
  Seq-426 scoped verification for the later experiment-only runner:42focused
  tests, Ruff/Pyright, Markdown/state checks and independent review pass; no full
  rerun. Broad experiment17failures reproduce on unchangedHEAD, with1226passes
  and31skips; [baseline audit](mechanical-baseline-test-audit.md).
- Final M02/M03 campaign passed in110.33seconds,11processes,600search calls,
  all600literal targets in10unique eligible hits. M03has3000finite returned CE
  observations; raw forward/fallback/pool status remains unobserved.
- Proposed narrow control ceilings: M02hybrid71.2ms and M03CE20/pool20 111.5ms,
  derived from one-sided upper p95 estimates. Ranking remains unverified.
  Lexical3.7ms remains separately provisional; memory ceilings remain null.
- Original B02/B03 exact-oracle controls remain blocked historical results.
  The single10k attempt missed300seconds;7168vector cursors were observed after
  the deadline, with2832pending and0failed. No completed-throughput claim/retry.
- Installed native/wrapper/model pins remain unchanged. The historical wheel
  archive is absent, and no fresh rehash is claimed; installed files and origin
  metadata validate against the qualified receipt, with no rebuild.

[Final receipt](mechanical-campaign-receipt.json), [evidence review](mechanical-evidence-review.md),
[classification/handoff review](final-handoff-review.md) and [earlier receipts](receipts.json)
preserve source/hash/counter evidence and limitations. Both per-cell unindexed
DATA_PLANE classifications validate directly; claims/comparisons are empty.

G2-S20 and G2-S30 are closed at seq-428; implementation and their scoped budgets are approved. [Slice20](../slice-20/plan.md) locks
long-body/no-answer inputs before window policy selection; [Slice30](../slice-30/plan.md)
locks bounded tuning/default promotion, including both idle and contention p95.
Slice20/30 work may proceed under seq-428. Later-slice and publication approvals remain separate.
