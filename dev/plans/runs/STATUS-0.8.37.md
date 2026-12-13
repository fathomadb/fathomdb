# FathomDB 0.8.37 release status

Gate1seq-419..423; initial Slice10seq-424; extensionseq-425; final mechanical
campaign/closureseq-426; subsequent planning requirementsseq-427.

## Current state

<!-- BEGIN GENERATED release-state:0.8.37:status-current-state -->**Next is Slice 20 (SCORES-AND-WINDOWS), IN_PROGRESS.** Completed on local `dev/0.8.37` per release state: 10 (`98c733adcb1becb82454ef86f5e098131c1e8f5f`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.37:status-current-state -->

## Current authority

- Slice10 closed locally at `98c733adc`; no origin/main landing claim.
  [One final handback](../0.8.37/gate-2/slice-10-final-handback.md) includes actual
  receipts and concrete [20](../0.8.37/slice-20/plan.md)/[30](../0.8.37/slice-30/plan.md) contracts.
- M02/M03 complete:600calls,600target checks, no exact-ranking claim; proposed
  approved narrow ceilings71.2/111.5ms at seq-428. Lexical3.7ms remains provisional; memory caps null.
- New runner scoped42tests/Ruff/Pyright/Markdown/state pass; broad17baseline
  experiment failures reproduce on unchangedHEAD. Product full pass remains
  clean606a99e61 (68suites passed,2skipped); no full rerun under seq-426.
- G2-S20 and G2-S30 are approved at seq-428, including narrow71.2/111.5ms
  control caps and scoped budgets. Both implementations are active. Long/no-answer inputs are20pilot
  setup, not an extension of10. No further Slice10 measurements or10k retry.
- Candle study completed12/12fresh stores and14,400calls in21m40.52s/$0.
  [Results](../0.8.37/slice-30/results.md) retain3.71–4.02x median short1k
  throughput point estimates; defaults unchanged because memory/contention
  promotion gates are unproved. [Independent evidence review](../0.8.37/slice-30/evidence-review.md) approves the recorded study; integrated qualification remains pending.
- Slice20 O8/O1 and in-slice SDK parity are integrated at `29d03190e` after
  independent source approval. Clean integrated native qualification is pending.
  The all-feature attempt is host-blocked by Apple-only objc2 and missingnvcc. [Input lock](../0.8.37/slice-20/input-lock.md)
  preceded window-policy selection; no quality or default-promotion claim.
- Standalone [40](../0.8.37/slice-40/plan.md), [50](../0.8.37/slice-50/plan.md),
  [60](../0.8.37/slice-60/plan.md), [70](../0.8.37/slice-70/plan.md) incorporate
  seq-427; deep version/engineering alignment is explicit in70. Publication held.

## Next action

<!-- BEGIN GENERATED release-state:0.8.37:status-next-action -->**Continue Slice 20 (SCORES-AND-WINDOWS)** — O8 score receipt then bounded O1 windows/winner spans. **Remaining ladder:** 20 → 30 → 40 → 50 → 60 → 70.<!-- END GENERATED release-state:0.8.37:status-next-action -->

Proceed under seq-428 with O8-first/O1 and bounded Candle work. Serialize CPU
measurements and retain separate writer checkouts; later-slice/publication holds remain.

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Baseline, owned setup and evidence-derived acceptance manifests | COMPLETE_ON_RELEASE_BRANCH `98c733adcb1becb82454ef86f5e098131c1e8f5f` |
| 20 | O8 score receipt then bounded O1 windows/winner spans | IN_PROGRESS; seq-428 |
| 30 | Bounded profiling/tuning and identity-preserving receipts;20%target | IN_PROGRESS; measurement complete, evidence/integrated qualification pending |
| 40 | Independent40A evidence helper then40B group-aware bounded O4 | NOT_STARTED |
| 50 | Compatible no-provider query-vector input | NOT_STARTED |
| 60 | Four bounded nonblocking measurement checkpoints | NOT_STARTED |
| 70 | Integrated qualification and two-part deep alignment audit | NOT_STARTED |
