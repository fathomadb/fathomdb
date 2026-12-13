---
title: 0.8.37 dual grouping analysis independent review
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Independent review — selectable grouping modes

Date: 2026-12-12. Read-only review of the dual-grouping analysis and independent
audit against relevant vector-arm/fusion/rerank source at `0fee614bf`.

**APPROVE — analysis only. No P1/P2 findings.**

- Bounded and exact modes share eligibility, grouping and scorer semantics.
  Exactness is relative to a declared searchable domain, snapshot and ranking
  profile, not semantic answer truth or missing projections.
- The analysis correctly distinguishes K keys found, exact bookkeeping within
  finite candidates, and globally proved group winners. Exact survivor f32
  distances do not overcome Hamming/SQ8 candidate exclusion.
- Actual CE code uses a finite pool and pool-dependent normalization. The text
  requires a fixed global reference policy and does not imply finite-pool CE
  establishes globally strongest CE groups.
- The final top-N-head/tail clarification correctly permits bounded CE under
  an explicitly exact base-ranking profile and flags scalar-score versus appended
  tail total-order semantics as a required contract decision.
- Exact succeeds only after exhaustion or a sound bound proof; work/deadline
  exhaustion yields explicit incomplete/error status. Silent bounded downgrade
  is forbidden. Any deliberately top-N-only CE profile must remain explicit.
- Exact support can be qualified by named profiles, with unsupported combinations
  rejected. This is not presented as all-profile .37 completion.
- Bounded default is a recommendation, not an accepted owner decision. No mode,
  final API, release deadline or implementation authority is inferred.
- Previous bounded likelihood is not reused for dual-mode completion; exact-global
  remains unestablished/tier 3 and shared prerequisites follow dependency-first
  scheduling. No probability promotion or implementation queue is fabricated.

No repository edits, model/hardware runs or performance validation were performed.
