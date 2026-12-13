---
title: 0.8.37 Gate 1 amendment analysis and residual decisions
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Gate 1 amendments — analysis and remaining answers

**Decision status update:** R0-R4 were explicitly answered at seq-419..423.
See [ruling index](gate-1-rulings.md); residual questions below are retained
as historical analysis and are closed, not an active queue.

## Status and authority

The owner supplied suggested H1-H5 rulings for review, not an explicit instruction
to ratify them. Only the priority policy at seq-418 is ruled. Keep H1-H5 unruled;
no implementation, native-runtime distribution, payments or publication follows
from this analysis. An independent source/acceptance audit supports the findings.

## Amendments to adopt in the proposed plan

- Separate **selected core capabilities**, **scheduling priority**, and
  **experimental claim gates**. Tier probability is neither product value nor a
  release-scope filter. Core O4 capability can use its 80–90% delivery forecast
  while its 60–80% coverage-gain forecast stays separate. No-provider vector
  input can be selected core at its current lower likelihood. Do not substitute
  easier loaded QueryOnly merely to fill Tier 1. Do not invent higher forecasts.
- Proposed core: O8 real scores/stats, O1 bounded windows and exact winner span,
  mechanically correct evidence packaging, group-aware bounded O4, Candle
  profiling/tuning and the chosen no-provider query-vector route. Actual >=20%
  Candle effect is unresolved as a hard blocker versus target (R1 below).
- O4 selection must protect diversity before relevant vector/FTS/fusion/CE caps,
  with bounded global memory/key budgets, candidate quotas distinct from output
  max_per_group, truthful telemetry and preserved eligibility. No Exact enum or
  exhaustive executor is recommended for .37. Extensible options must not promise
  arbitrary future fields work through existing strict wire/SDK validators.
- Candle first; standalone ORT/int8 measurements and ADR evidence only in .37.
  Production integration/packaging is outside the proposed release. A Candle SLO
  miss triggers a new scope/ADR decision, never automatic permission to ship ORT.
  `.39`/`.9` is candidate future placement with PR-15, not an approved slot.
- H4 selects no-provider precomputed query input over an already compatible
  stored dense profile, subject to R2. No loaded QueryOnly. Validate dimension,
  finite values, norm/centering, stored-profile compatibility and frozen request
  binding. Preserve strict old-store rules and avoid false numeric verification
  or enrollment/cache mutation when the provider is absent. Identity claims are
  compatibility metadata, not authentication of model execution or query meaning.
- Evidence helper shipping is gated by exact source/revision/span recovery,
  UTF-8, total rendering budget including headers/separators, eligibility and
  SDK parity. A bijection applies to emitted labels and their mapping entries;
  duplicate source spans/refs can be valid and must not be rejected merely for
  sharing a source. Attribution effects are a separate claim experiment.
- Correct/evaluate adapter evidence use as a separate control. Compare the
  helper treatment against that corrected control, with fixed retrieved results,
  reader, prompt/token budget and query split. Do not attribute an adapter-only
  improvement to the engine helper or conflate citation syntax with support.
- Graph remains adapter-first. Test same-candidate interleaving and existing
  GraphArm options before proposing a new engine ranking feature. Only a clear
  residual gap with held-out paired evidence can justify engine work. Treat
  early +3pp as diagnostic; freeze a development-selected policy and use a
  preregistered uncertainty/sample plan for a final claim.
- `10k <=300s`, >=40 useful items/s, the full 3–5x bundle, all-dataset graph gap
  closure and large attribution gains are non-blocking checkpoints under the
  proposed package. Preserve the 300s deadline and truthful full readiness.

## Technical qualifications to the review

**Candle 20% is empirical.** H1's deterministic-core framing conflicts with H5's
hard >=20% gate. A bounded tuning task can be completed without that effect.
If a hard effect is required, fix hardware, token-length workload, exact metric
and regression budgets before execution. Single-query latency and useful ingest
throughput are different goals; success on either is not silently success on both.

**H4 is narrower than external-model ingestion.** The current None-provider probe
skip is justified by absence of dense query/write service. A new query route
must replace that assumption explicitly, but cannot run model equivalence probes
without a provider. Validate what can be verified, disclose what cannot, and
require a profile-compatible caller contract. Accepting query vectors does not
provide a governed route to create arbitrary external-model stored indexes.

**No-answer metrics need direction and units.** A maximum over additional windows
is nondecreasing for a fixed candidate and can make irrelevant text score higher.
Correlated windows mean neither a strict score increase nor worse AUROC is
mathematically inevitable. Evaluate by actual cap/length bucket. AUROC decrease
of 0.03 and false-acceptance increase of 3 percentage points at a specified recall
are different tests. Do not describe them as one interchangeable loss budget.

Recommended primary: an application-side answerable-recall operating point
(provisionally 95%), with held-out false acceptance increasing by at most 3pp.
Set the deployment threshold on a separate development/calibration split, freeze
it before held-out evaluation, and report achieved recall and paired uncertainty.
Use AUROC/risk-coverage curves as diagnostics. The engine supplies scores, not an
abstention verdict. Underpowered evidence is inconclusive, not a passed guardrail.

**Cap-aware ratios are proposals, not cost laws.** Suggested long-body p95 bounds
are <=2x for a 2-window cap and <=3x for 4 windows; short-body one-window and
feature-disabled cells should target <=2% regression, with statistically resolvable
paired measurements. Batching, actual window count, tokenization and other query
costs determine the observed ratio. Define per-hardware/input absolute ceilings
and memory budgets before final plan approval; raw CE forward cost is not whole
query p95. R3/R4 capture owner operating tolerance/SLO needs.

**More questions alone is not proof.** On 50 binary outcomes each question is
2pp; fractional per-query Recall@10 can have smaller increments. Neither larger N
nor a chosen +3pp delta establishes significance by itself. Use paired per-query
uncertainty and a preregistered effect/precision decision rule, not arbitrary sample
inflation or repeated tuning against held-out data.

**Existing adapter behavior is evidence, not a proven causal defect.** Seeds-first
concatenation and discarded resolved spans are observed facts. Their contribution
to benchmark gaps remains to be isolated. The ORT U8S8 issue is a prospective
quantization/ISA risk, not an observed bug in the current FP32 ONNX backend.

## Remaining owner answers

These refine the existing H1/H4/H5 choices; they are not five new blockers.

### R0 — Ratify the amended package

1. **Recommended:** adopt the amended H1-H4 direction and corrected H5 procedure,
   subject to the explicit answers below and final reviewed Gate 2 manifests.
2. Revise named scope items before proceeding.

Needed before commissioning the Slice 10 implementation plan. Priority seq-418
is already settled; do not ask to re-ratify it. Exact APIs and governed-pin deltas
remain concrete Gate 2 work, not blanket permission here.

### R1 — Is the 20% Candle effect a release blocker?

1. **Recommended:** require bounded profiling/tuning, preserved identity and
   measured receipts; >=20% is a target, with misses explicitly reported. This
   prevents a research effect from stalling otherwise complete capabilities.
2. Require >=20% on a nominated hardware/workload/metric before shipping. This
   preserves a numeric commitment but may delay .37 or need another owner scope
   decision if tuning fails. Nominate query latency, ingest-to-ready throughput,
   or both; avoid post-hoc best-metric selection.

Blocks release acceptance-policy finalization, not baseline/pilot design. A hard
consumer SLO would favor option 2; no universal hardware promise is supported.

### R2 — Does H4 only need compatible query input?

1. **Recommended .37 scope:** externally computed query vectors for stores using
   an existing supported compatible profile. No embedding-model weights/downloads
   are required; an optional cross-encoder reranker is separately explicit and
   can load its own weights. Fully model-free clients keep reranking disabled.
   Callers accept responsibility for the vector's generation.
2. Also require arbitrary external model profiles and/or externally embedded
   ingestion. This is a larger admission/write/recovery contract requiring a
   separate design and new feasibility assessment.

Blocks exact thin-device contract/surface. Dimension equality alone does not
establish model compatibility. Answering this replaces vague external-embedder
requirements with a testable product boundary.

### R3 — Choose the no-answer operating guardrail

1. **Recommended starting proposal:** <=3pp false-acceptance increase at a 95%
   answerable-recall calibration target; AUROC diagnostic. Freeze threshold on
   development data; report held-out achieved recall and uncertainty.
2. Use another recall/risk tolerance or require an additional AUROC floor.

Blocks final H5 metric acceptance, not implementation scaffolding. No new
engine abstention policy is introduced. Exact samples/precision and minimum
quality effects are reviewed in the pilot manifest before data is consumed.

### R4 — Any hard consumer latency, memory or ingest SLO?

If one exists, supply the operation, hardware/device, workload and threshold.
Otherwise use nominated benchmark profiles and the provisional cap-aware relative
budgets; fix their absolute ceilings from baseline evidence in the reviewed
manifest before final plan approval. No hard SLO is assumed from silence.

## Checks and remaining non-HITL work

No new product code or tests; no model/performance execution. Existing Markdown
tooling remains missing in this worktree and CUDA adoption collection remains
partial. Those are agent setup/research actions before the appropriate later
gate, not reasons to ask the owner to inspect CI, packages or repo state.
Do not request paid evaluation permission until a concrete cohort/model/cap is
prepared. No production-ORT future release slot is assigned by this proposal.
