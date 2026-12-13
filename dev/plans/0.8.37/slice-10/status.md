---
title: Slice 10 bounded execution handoff
status: ACTIVE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 bounded execution handoff

Initial scope is approved at seq-424. Owned CPU setup and both test-first
benchmark prerequisites are implemented and independently reviewed. The bounded
measurements are recorded; Slice 10 remains open for incomplete combined
verification and deferred broader ceilings. No product feature or publication was performed.

- Owned noneditable 0.8.36 CPU wheel/CLI: product source/manifests/lock match the
  published tag, with disclosed Markdown and benchmark-only differences.
- CE option validation/forwarding preserves defaults and fails closed on unsupported
  SDK arms. A real owned-wheel database produced finite CE scores, and depth 0
  retained no CE scores. Codec round-trip properties and independent review pass.
- Offline p95 analysis resamples complete query blocks and preserves paired draws;
  invalid or degenerate evidence stays inconclusive. The new tests are registered
  in the existing verifier. No mean interval was relabelled as p95 uncertainty.
- B01: 20 query blocks,5 repetitions,100 timed calls; exact lexical oracle verified.
  p95=2.941122 ms, one-sided upper=3.595326 ms; candidate lexical-only ceiling 3.7 ms.
  Observed driver process peak RSS = 50,634,752 bytes. Shared-host/verification load
  limits transferability. This is no demonstrated 2% treatment-regression result.
- B02/B03:limit 10 hybrid/CE controls remain blocked by pinned one-ID exact oracles.
  No generated gold, prefix waiver or substituted limit 1 cell was used.
- B04:one genuine 10k attempt missed 300 seconds. Write acknowledged 10,000 rows in
  1.410951s; after the deadline generation remained processing, with 2,832 pending,
  0 failed and ready-through7,168. Post-timing canonical readback counted 10,000;
  SQL counted 7,168 distinct vector write cursors. Reported RUSAGE_SELF high-water
  mark = 316,063,744 bytes. No second drain/attempt or completed-throughput claim.
- The mixed-projection ready predicate would reject a hypothetical ready case;
  actual pending work independently establishes this failed checkpoint. The
  limitation is recorded without reversing or rerunning the outcome.
- General hybrid/CE/window caps and memory scratch bounds remain unavailable.
  Long-body performance input provenance and held-out quality labels are distinct
  requirements. Both measurement-attempt budgets are spent.

The final strict verifier on clean candidate `f45fd003f` reached the original
90-minute aggregate deadline and stopped with exit 124. Lint, typecheck and
security passed; no full-green claim. Focused tests passed 94, with2 skipped and
2 deselected. Explicit real CE proof passed 1. Independent canonical native Python
verification passed 1,890, with37 skipped, and its genuine nonce-bound receipt
validated. Source code is unchanged by this documentation/metadata handoff.

Earlier metadata/native-provenance failures were fixed without changing test
oracles or weakening checks. The data-plane classification now binds exact source
and immutable output hashes; its retrospective status and dirty measured source
are disclosed. Full verification still needs a completed clean-candidate run.

See [receipts](receipts.json), [partial ceiling review](../gate-2/ceilings-review.md)
and [verification budget decision](../gate-2/verification-budget-review.md).
G2-CAPS and G2-VERIFY-BUDGET are closed at seq-425. The lexical-only3.7ms ceiling
is provisional, broader ceilings are deferred, and one clean full verifier run
has a45-minute extension. Preparation of the [mechanical hybrid/CE proposal](../gate-2/mechanical-hybrid-ce-protocol.md)
is authorized; its implementation and measurement budget remain unapproved.
Feature treatments and publication remain held.
