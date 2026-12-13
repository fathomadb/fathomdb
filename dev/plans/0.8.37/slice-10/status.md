---
title: Slice 10 bounded execution handoff
status: ACTIVE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 bounded execution handoff

Initial scope is approved at seq-424. Owned CPU setup and both test-first
benchmark prerequisites are implemented and independently reviewed. The bounded
measurements are recorded; full verification now passes on the named clean
candidate. Slice 10 remains open for deferred broader ceilings and the proposed
mechanical protocol. No product feature or publication was performed.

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

The original90-minute aggregate verification budget ended with exit124 on
`f45fd003f`. Under seq-425, one clean full run passed on
`606a99e616cd7349c952afabdc145d826eeeafb6` in1,832.33seconds (30m32s):
68/70suites passed,2skipped,0excluded, exit0. The candidate and tracked state
remained unchanged throughout. Its fresh native receipt validated against the
actual candidate and module. See [extension receipt](verification-extension-receipt.json).
This pass applies to that exact candidate; subsequent receipt-only metadata is
scoped-validated. Earlier focused results and timeout remain in the history.

Earlier metadata/native-provenance failures were fixed without changing test
oracles or weakening checks. The data-plane classification now binds exact source
and immutable output hashes; its retrospective status and dirty measured source
are disclosed. The completed extension supplies the clean-candidate full verification result.

See [receipts](receipts.json), [partial ceiling review](../gate-2/ceilings-review.md)
and [verification budget decision](../gate-2/verification-budget-review.md).
G2-CAPS and G2-VERIFY-BUDGET are closed at seq-425. The lexical-only3.7ms ceiling
is provisional, broader ceilings are deferred, and the one clean verifier run
completed within its45-minute extension. Preparation of the [mechanical hybrid/CE proposal](../gate-2/mechanical-hybrid-ce-protocol.md)
and the one20-minuteCPU/$0 implementation/campaign are approved at seq-426.
Feature treatments and publication remain held.
