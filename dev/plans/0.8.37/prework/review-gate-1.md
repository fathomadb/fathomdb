---
title: 0.8.37 independent Gate 1 planning review
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Independent adversarial review — 0.8.37 planning

Date: 2026-12-12. Reviewer did not author the plan or feasibility audits.
Base: `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`.
Scope: staged planning diff and working-tree board in
`/mnt/data/worktrees/fathomdb-0.8.37`; final delegated partial CUDA note and raw signal data inspected in the planning diff.

## Verdict

**APPROVE — planning-only Gate 1 package.** No P1/P2 findings.
This is not approval of implementation, exact APIs, numeric release gates,
CUDA review completion, or public publication.

## Evidence checked

- Goal likelihood ranges explicitly distinguish subjective forecasts from
  measurements, feature delivery from empirical benefit, and conditional
  approvals/hardware from calendar commitments. No pilot or model run is
  claimed. The historical .35 numbers are not treated as current .36 controls.
- O4's global-group guarantee is not silently weakened: the counterexample,
  bounded alternative and explicit owner options are all recorded. Exact
  completeness remains unresolved until H2.
- Raw CE logits are present in actual scorer plumbing, discarded by the cache,
  and sometimes replaced by synthetic neutral fallback. The proposed O8 design
  protects measured/fallback and pool-membership semantics.
- Actual production provider admission is Default/None; ORT stays evaluation-
  only. The proposal preserves strict numeric probes and requires policy/Full
  review for new identity/distribution or security changes.
- Current engine projection batching is opt-in; the 30 items/s versus 300s
  arithmetic is correct. The proposal does not infer isolated embedding time
  from historical whole-query latency.
- Actual Track 3 adapter concatenates seeds before expanded targets. Adapter-
  first diagnosis avoids claiming an absent engine capability without evidence.
- Standard ceremony with three scoped audits and a combined draft ladder is
  proportionate for the core scope. Optional native backend/security work is
  explicitly separated and escalated before implementation.
- Gate 1 H1–H5 options are concrete. No code implementation, dependency upgrade,
  exact governed-pin delta, paid evaluation or publication is commissioned.
- All local Markdown links in the proposed release directory resolved in an
  independent path check.

## Limits

No tests, hardware/model performance runs or full Markdown gate were executed
by this reviewer. CUDA collection is explicitly partial and needs an open
planning action; it is not a support qualification. Exact pilot samples,
resource envelopes and statistical decision rules still require the promised
Gate 2 review before execution. Previously reported empty source-citation remnants and malformed benchmark
reference are fixed in the final draft. Independent `git diff --check` passed.
