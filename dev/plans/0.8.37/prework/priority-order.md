---
title: 0.8.37 likelihood priorities and dependencies
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Likelihood priorities and dependencies

## Authority and scheduling convention

Owner priority ruling: **seq-418**, `dev/steward/steward-ledger.jsonl`.
Priority seq-418 and core scope seq-419..423 are settled.
[Approved core scope](../scope.md) is selected independently of
the scheduling tier. Selected core membership is not inferred from Tier 1 status.

Forecasts are ranges. Use their midpoint solely as the scheduling estimate,
without changing the original uncertainty: Tier 1 >70%, Tier 2 >45% through
70%, Tier 3 <=45% or unestablished. Exactly 70% is Tier 2; exactly 45% Tier 3.
This midpoint convention is an agent planning assumption, not an owner ruling
or newly measured probability. Ranges spanning thresholds remain provisional.

Use the intended outcome of each work item, not its easier coding probability.
Separately useful capabilities (real scores, exact evidence packaging) have
explicit deliverables; they do not inherit a forecast for downstream answer gains.
Conditional estimates retain their approval prerequisites; unresolved conditions
never count as satisfied. No probability or feature scope was promoted by the
owner's scheduling instruction. Re-tier on new evidence; changes of release
scope still require an explicit owner ruling.

## Tier 1 — first among technically ready work

| Work / event forecast | Range; scheduling midpoint | Prerequisites |
| --- | --- | --- |
| O8 raw-score/cache and truthful pool-stat capability | 90–95%; 92.5% | Owned setup, exact score/population contract; preserves measured/fallback semantics |
| Exact evidence-span package and reversible provenance capability | 85–95%; 90% | Existing evidence resolver; O1 winner-span support for that package variant |
| At least 20% Candle CPU efficiency improvement | 70–85%; 77.5% | Matched .36 CPU baseline, unchanged identity/numeric gates |
| O1 useful late-evidence ranking/span gain at bounded opt-in cost | 65–80%; 72.5% | O8 score receipt, offset-preserving windows, fixed candidate and end-to-end controls |
| O4 bounded grouping capability | Prior 80–90%; 85%, provisional | H2 ruled at seq-419; group-aware collector and unified quota/tie/eligibility contract; new mechanism requires validation |

O1 and Candle cross the 70% boundary in their ranges. Loaded QueryOnly
(70–85% conditional forecast) is an unselected alternative in the revised proposal,
not an active Tier 1 task. A blocked Tier 1 item does not hold up other ready items.

## Tier 2 — after ready Tier 1 work

| Work / event forecast | Range; scheduling midpoint | Prerequisites |
| --- | --- | --- |
| Bounded grouping improves distinct-group coverage | 60–80%; 70% | H2 explicitly changes original global guarantee; group-aware collection before per-arm/CE caps |
| Graph ranking improves held-out recall | 45–65%; 55% | Same-candidate adapter pilot; preserve deterministic traversal |
| Compact spans improve attribution without accuracy/grounding loss | 40–60%; 50% | Tier 1 package, fixed reader/token budget; paid runs separately authorized |
| Raw-score margins improve caller risk/coverage | 50–70%; 60% | O8 scores; no engine-owned abstention verdict |
| 10k dense-ready within unchanged 300s | 50–70%; 60% | CPU baseline/tuning and all pending work complete; >=40/s proposed headroom |
| No-provider precomputed-vector search capability | 45–65%; 55% this release | H4/R2 scope ruled; exact identity/trust/centering/frozen design still required |

Do not use the 75–90% *after-approval* estimate to promote the no-provider route
before its unresolved admission/trust work is accounted for. Bounded grouping
has high coding feasibility but only a 70% midpoint for its coverage goal.

## Tier 3 — remaining research or unresolved formulations

| Work / event forecast | Range; scheduling midpoint | Disposition |
| --- | --- | --- |
| Full CPU stretch bundle: 3–5x, 15–20ms embedding, 30–50+ useful items/s | 35–55%; 45% | No production ORT integration before pilot, identity and packaging gates |
| Close all three historical graph benchmark gaps | 25–45%; 35% | Stretch outcome; not required by basic ranking delivery |
| Robust >=10pp attribution gain across both tracks | 25–40%; 32.5% | Stretch outcome; avoid duplicate experiment if Tier 2 cohort answers it |
| Exact global top-K groups under arbitrary skew | Unestablished under current bounded algorithm | Excluded from .37 by seq-419; bounded alternative is not equivalent |
| Same-identity int8 drop-in preserving strict equivalence | <10% | Rejected formulation; retain identity safety, not an implementation queue |

## Execution order after scope rulings

1. **Prerequisites:** owned tooling, current baseline/labels and required
   contract decisions. Any lower-tier prerequisite needed by approved Tier 1
   work comes forward; only the minimum required prerequisite is promoted.
2. **Tier 1:** O8; Candle profiling/tuning can proceed independently. O1 follows
   O8; O1-aware evidence packaging follows winning-span support. O4 capability is Tier 1; its empirical coverage gain is separately Tier 2.
   Loaded QueryOnly is excluded by seq-419.
3. **Tier 2:** bounded-grouping coverage measurement, adapter-first graph ranking, attribution and
   caller-score evaluation, full 10k readiness, and approved no-provider API.
   Order by shared dependencies and available hardware, then tier.
4. **Tier 3:** stretch investigations use results already gathered; do not
   require independent implementation for a stretch metric alone.
5. Qualification/parity/documentation are dependencies of every shipped item,
   not optional low-priority work. Release preparation follows the selected
   scope; H1 selects core membership separately; selected lower-tier capabilities can
   block closure, while non-blocking stretch outcomes cannot.

This changes planning priority only. It does not authorize implementation,
payments, unapproved contract changes, or public publication.

## Review-driven grouping refinement

[Group-aware selection](../research/group-aware-bounded-grouping.md) is the
revised bounded recommendation. No measured benefit probability increased:
coverage-gain placement stays Tier 2; the separately specified capability uses
its existing provisional delivery forecast in Tier 1. Prepare shared candidate interfaces before
qualifying grouped O1/CE integration when technically required.

## Core versus measured benefit

No-provider query input remains an approved lower-likelihood core capability. O4
capability and O4 measured coverage are distinct forecast events. Probability
controls scheduling of selected work, not whether a lower-value easy alternative
replaces the chosen product outcome. Forecasts remain subjective and unchanged;
there is no new empirical evidence for promotion.
