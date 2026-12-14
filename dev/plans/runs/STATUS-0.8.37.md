# FathomDB 0.8.37 release status

Gate1seq-419..423; initial Slice10seq-424; extensionseq-425; final mechanical
campaign/closureseq-426; subsequent planning requirementsseq-427.

## Current state

<!-- BEGIN GENERATED release-state:0.8.37:status-current-state -->**Next is Slice 40 (GROUPING-AND-EVIDENCE), IN_PROGRESS.** Completed on local `dev/0.8.37` per release state: 10 (`98c733adcb1becb82454ef86f5e098131c1e8f5f`) · 20 (`e485ed07105a5497dfbdd07ff5ff278ca0f18312`) · 30 (`e485ed07105a5497dfbdd07ff5ff278ca0f18312`) — state-owned, not an `origin/main` claim. **Owner-directed stop after Slice 40:** Complete approved work through Slice40, then await explicit owner instruction before Slice50 or later. (source: `dev/steward/steward-ledger.jsonl seq-431`).<!-- END GENERATED release-state:0.8.37:status-current-state -->

## Current authority

- Gate1seq-419..423 and G2-S20/G2-S30seq-428 are implemented within their scopes.
  Slices10/20/30 are complete locally, with no origin/main or publication claim.
- [Slice20](../0.8.37/slice-20/status.md): O8 raw receipts and bounded O1 original
  UTF-8 winner spans, Rust/Python/TS parity and intentional MCP refusal; default
  head behavior and shipping feature profiles are unchanged.
- Clean `e485ed071` passed the full verifier:68/70suites,2skips,0exclusions,
 29m44.94s; fresh native nonce validated. Actual two-core3×2stress and7tokenizer
  tests pass; CE-enabled Node qualification7/7,0skips. See
  [independent verification](../0.8.37/slice-20/independent-verification-report.md).
- [Slice30](../0.8.37/slice-30/status.md):12fresh stores/14,400calls in21m40.52s/$0;
  short1k median30.03→111.29–120.76items/s. Identity preserved, defaults unchanged;
  sustained-contention and memory promotion guards remain unproved.
- M02/M03 narrow approved control ceilings remain71.2/111.5ms; lexical3.7ms stays
  provisional. Long-window/resource and R3 quality promotion are not claimed.
  All-feature/platform qualification remains open for70; publication stays held.
- Standalone [40](../0.8.37/slice-40/plan.md), [50](../0.8.37/slice-50/plan.md),
  [60](../0.8.37/slice-60/plan.md), [70](../0.8.37/slice-70/plan.md) retain seq-427
  requirements. [40A/40B contracts](../0.8.37/gate-2/slice-40-contracts.md) record approved
  semantics and budgets. G2-S40A/G2-S40B are approved at seq-429;40A surface/RED setup and40B
  pre-RED policy lock are next.

## Next action

<!-- BEGIN GENERATED release-state:0.8.37:status-next-action -->**Continue Slice 40 (GROUPING-AND-EVIDENCE)** — Group-aware bounded O4 and mechanically gated evidence helper. **Remaining ladder:** 40 → 50 → 60 → 70. **Owner-directed stop after Slice 40:** Complete approved work through Slice40, then await explicit owner instruction before Slice50 or later. (source: `dev/steward/steward-ledger.jsonl seq-431`).<!-- END GENERATED release-state:0.8.37:status-next-action -->

Execute the approved [40A/40B Gate2 package](../0.8.37/gate-2/slice-40-contracts.md)
with40A independently closable and40B policy lock before RED/runtime edits.
Later-slice/publication holds remain.

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Baseline, owned setup and evidence-derived acceptance manifests | COMPLETE_ON_RELEASE_BRANCH `98c733adcb1becb82454ef86f5e098131c1e8f5f` |
| 20 | O8 score receipt then bounded O1 windows/winner spans | COMPLETE_ON_RELEASE_BRANCH `e485ed07105a5497dfbdd07ff5ff278ca0f18312` |
| 30 | Bounded profiling/tuning and identity-preserving receipts;20%target | COMPLETE_ON_RELEASE_BRANCH `e485ed07105a5497dfbdd07ff5ff278ca0f18312` |
| 40 | Independent40A evidence helper then40B group-aware bounded O4 | IN_PROGRESS |
| 50 | Compatible no-provider query-vector input | NOT_STARTED |
| 60 | Four bounded nonblocking measurement checkpoints | NOT_STARTED |
| 70 | Integrated qualification and two-part deep alignment audit | NOT_STARTED |
