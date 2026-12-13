---
title: 0.8.37 Gate 1 amendments independent audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Independent audit: proposed 0.8.37 Gate 1 amendments

Date: 2026-12-12. Read-only code/document inspection at `0fee614bf` in
`/mnt/data/worktrees/fathomdb-0.8.37`. No repo writes, tests, model runs or
performance measurements. Pasted recommendations are not recorded HITL rulings.

## Overall

The amendments substantially improve product focus. Recommend accepting the
bounded grouping, no-provider query-vector route, independent evidence helper
correctness, adapter-first diagnostics, and no production ORT in .37 direction.
Keep the existing explicit priority ruling untouched. Separate three fields in
planning: selected product scope/value, implementation likelihood, and likelihood
of an empirical improvement. A probability tier is execution order among selected
ready work, not admission to the release and not evidence a lower-value feature
must be selected. Do not inflate probabilities to repair a scope problem.

## Material ambiguities / corrections

1. **Candle core-gate contradiction.** H1 calls the core deterministic capability
   deliverables including profiling/tuning; H5 calls >=20% efficiency a hard core
   gate. A measured >=20% effect is not deterministic engineering. If it misses,
   the proposed .37 still stalls despite the stated desire not to stall on
   empirical outcomes. The owner must decide whether >=20% is a hard blocker on
   a nominated hardware/workload/metric, or a target with completion of bounded
   profiling/tuning + honest receipts as the capability gate. Recommend the
   latter unless a real consumer SLO requires the numerical improvement.
   In either case 10k/300s should remain a measured non-blocking checkpoint and
   the timeout must not be weakened to manufacture throughput success.

2. **H4 is compatible external computation, not arbitrary embedder support.**
   `EmbedderIdentity` currently carries name/revision/dimension; production
   `EmbedderChoice` is Default/None. `vector_equivalence.rs::run_vector_equivalence_probe`
   returns immediately without an embedder because dense queries currently do
   not execute in that mode. Structural vector validation and a matching profile
   cannot reproduce the 45-text numeric equivalence probe or prove the supplied
   vector was computed by the claimed model. Define the route as trusted caller-
   supplied query vectors compatible with an existing supported stored profile,
   with engine-applied centering and explicit metadata/trust limits. It does not
   establish arbitrary external model ingestion, profile enrollment, mixed model
   vectors or vector writes. Ask whether that narrow route satisfies the actual
   thin-device use case; broader ingestion/model support is a different scope.
   Preserve baseline/cache nonmutation and legacy provider-open probes.

3. **H5 no-answer guardrail mixes different statistics.** An AUROC change is in
   score units (e.g. -0.03, equivalently -3 percentage points on a 0-100 display).
   False-acceptance increases at fixed answerable recall use another denominator
   and operating point; they are not interchangeable gates. Select one primary
   rule, specify the fixed recall (e.g. a proposed 90% or 95%), score formula,
   held-out no-answer population and paired uncertainty before treatment. AUROC
   can be secondary. Increasing the number of windows cannot decrease a per-
   candidate max, so it risks false acceptance, but it also raises positive
   scores; worse AUROC/separation is not mathematically inevitable. Windows are
   correlated. Keep abstention/calibration in the application/experiment, not a
   new engine verdict.

4. **Cap latency proposals are hypotheses, not laws.** Four windows need not cost
   exactly 3-4x due to overlap, batch packing, query token budget, offset prep and
   GPU utilization. Cap-aware long-document cells and short-document controls
   are right, but <=2x at W=2 / <=3x at W=4 and absolute CPU/GPU ceilings need
   matched measurement on a declared operation boundary. A <=2% disabled-path
   budget needs repetitions/load controls and a preregistered uncertainty rule;
   if the benchmark cannot resolve 2%, report inconclusive rather than sample
   until green. Do not attach a new minimum-latency-ratio requirement to all
   supported hardware without baseline evidence.

5. **Adapter facts are confirmed; causality/bug classification is not.**
   `fathomdb_track3.py` concatenates `(*expanded.seeds, *expanded.targets)` and
   `fathomdb_track1.py` keeps only resolved revision/properties. Those are code
   facts. They establish plausible confounds/omitted use of evidence, not by
   themselves a tested correctness defect or proof of the benchmark gap's cause.
   Compare unchanged .36 control -> independently corrected/diagnosed adapter ->
   same adapter plus proposed treatment. Do not attribute the adapter difference
   to the new engine helper. Fix benchmark protocol/labels before new treatments;
   preserve consumed versus held-out status.

6. **Small graph split: sound concern, oversimplified noise claim.** A 3pp effect
   with 50 queries is fragile, but Recall@10 can be fractional per query; its
   variance depends on paired per-query differences. N alone does not establish
   the noise floor or needed sample size. Preregister minimum useful effect and
   a paired uncertainty/power design on an independent split. A larger split
   alone is not proof. The cheap adapter-stage diagnosis remains recommended;
   any engine change needs an identified mechanism and held-out gain.

7. **Forward compatibility is not automatic across languages/wire.** A Rust
   non-exhaustive CollapseOptions supports future additions, but strict JSON,
   Python/TS validation, MCP and continuation/frozen request binding still need
   deliberate versioned contract work. No public Exact placeholder is needed.
   Group-aware shortlist quota must remain distinct from final max_per_group,
   and global candidate/key-byte budgets plus stage-specific exhaustion remain
   required. Do not add vague `exhausted` without defining its population.

8. **ORT scope and roadmap nuance.** Agree standalone quantized pilot only and
   no cross-OS production runtime packaging in .37. U8S8 AVX2 saturation is a
   possible risk of a future quantized artifact, not an observed defect in the
   existing FP32 ORT backend. Candle failure on a hard consumer SLO should reopen
   an owner scope/ADR decision, not automatically authorize production ORT. Keep
   .39/.9 as candidate placement; do not silently commission another release.

## Practical remaining owner answers

- **Ratification:** Are these amended H1-H5 recommendations accepted as owner
  rulings? Until explicitly answered, keep H1-H5 unruled; priority seq-418 is
  already settled and must not be reconfirmed.
- **Candle release blocker:** Is >=20% a hard ship gate, and on which nominated
  workload/metric/hardware, or a non-blocking target after bounded profiling?
  Recommended default: target, unless an actual consumer SLO makes it mandatory.
- **Thin-device boundary:** Does search over an existing supported profile with
  trusted externally computed query vectors meet the need, or is arbitrary
  model/vector ingestion required too? Recommended .37: narrow query-only input
  route; do not promise all external embedding products work from metadata alone.
- **User tolerance for O1:** Accept the proposed cap-aware latency tradeoff and
  which no-answer primary operating rule (recommend false-accept increase <=3pp
  at one fixed answerable recall, AUROC diagnostic)? Need actual hard absolute
  latency SLOs if any; otherwise draft concrete hardware cells after baseline.

Everything else (exact source-map tests, scope/no-network checks, paired CI
method, sample-size calculation, codec details, parser pins and internal quota
implementation) can be drafted autonomously for the reviewed executable plan.
No need to ask the owner to choose statistical machinery or internal types.
