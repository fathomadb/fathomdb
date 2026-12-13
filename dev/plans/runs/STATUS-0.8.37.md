# FathomDB 0.8.37 release planning status

Gate 1 approved at seq-419..423; initial Gate2 Slice 10 scope approved at seq-424.
Owned CPU setup, two test-first benchmark prerequisites and bounded baselines
are authorized. Feature treatments and publication remain held.

## Current state

<!-- BEGIN GENERATED release-state:0.8.37:status-current-state -->**Next is Slice 10 (BASELINE-AND-MANIFESTS), IN_PROGRESS.** Completed on local `dev/0.8.37` per release state: no slices — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.37:status-current-state -->

## Current authority and next action

- [Gate 1 ruling index](../0.8.37/prework/gate-1-rulings.md): H1-H5/R0-R4 closed.
- [Approved core](../0.8.37/scope.md), [master](../0.8.37/plan.md).
- [Slice 10 plan](../0.8.37/slice-10/plan.md), [Gate2 package](../0.8.37/gate-2/README.md).
- Owned Python/Node/TS setup and CPU wheel/CLI builds are complete. The two
  benchmark prerequisites passed independent review and affected tests; real CE
  forwarding passed against the owned wheel. See [receipts](../0.8.37/slice-10/receipts.json).
- B01 lexical baseline is verified; its lexical-only ceiling is provisionally3.7ms at seq-425. Hybrid/CE
  limit 10 controls lack matching pinned oracles, and memory caps lack scratch
  limits. One 10k attempt missed the 300 s deadline; observations afterward found
  7,168 vector cursors, 2,832 pending and 0 failed.
- Full strict verification passed on clean candidate `606a99e61` within the
  seq-425extension:30m32s, exit0,68suites passed,2skipped. Its fresh native
  receipt validated. The original budget timeout remains in history; see
  [extension receipt](../0.8.37/slice-10/verification-extension-receipt.json).
- [Partial caps](../0.8.37/gate-2/ceilings-review.md) and
  [verification extension](../0.8.37/gate-2/verification-budget-review.md) are ruled at seq-425.
  Broader ceilings are deferred. The reviewed [mechanical hybrid/CE proposal](../0.8.37/gate-2/mechanical-hybrid-ce-protocol.md)
  is prepared; implementation and its new campaign budget await review. No new measurement attempt;
  feature treatments and publication remain held.
- Independent [plan review](../0.8.37/gate-2/independent-review.md) returned
  APPROVE with no remaining P1/P2; scoped Markdown and metadata validation pass.
  Public publication remains held; do not re-ask settled Gate 1 choices.


<!-- BEGIN GENERATED release-state:0.8.37:status-next-action -->**Continue Slice 10 (BASELINE-AND-MANIFESTS)** — Baseline, owned setup and evidence-derived acceptance manifests. **Remaining ladder:** 10 → 20 → 30 → 40 → 50 → 60 → 70.<!-- END GENERATED release-state:0.8.37:status-next-action -->

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Baseline, owned setup and evidence-derived acceptance manifests | IN_PROGRESS |
| 20 | O8 score receipt then bounded O1 windows/winner spans | NOT_STARTED |
| 30 | Bounded profiling/tuning and identity-preserving receipts; 20% target | NOT_STARTED |
| 40 | Group-aware bounded O4 and mechanically gated evidence helper | NOT_STARTED |
| 50 | Compatible no-provider query-vector input | NOT_STARTED |
| 60 | Adapter-first graph, claim evaluations, 10k/300s and standalone int8 measurements | NOT_STARTED |
| 70 | Qualify selected core, documentation and prepare separately authorized publication | NOT_STARTED |
