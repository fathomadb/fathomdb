---
title: Independent subsequent slice plan review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Independent final review — future 0.8.37 slice plans (FIX-1)

Date: 2026-12-13. Read-only targeted re-review in
`/mnt/data/worktrees/fathomdb-0.8.37` of the corrections to Slice 20/50 and
master/Gate 2 index currency, following the full Slice 20–70 review.

**APPROVE — proposed future slice plans. No remaining P1/P2 findings.**

This verdict supersedes the REQUEST_CHANGES disposition in
`/tmp/fathomdb-037-future-plans-review.md`. It is independent plan/design review,
not owner Gate 2 implementation approval or evidence a feature already passes.

## Resolved findings

- **P2-1, S50:** acceptance and RED tests now reject invalid declared input
  representation/normalization metadata and verifiable structural/profile/mean
  bindings. The text expressly states that centered-and-renormalized vectors
  can pass every structural/norm check, and actual uncentered/model-generation
  provenance remains caller responsibility. It does not promise a general
  wrong-centering detector. Existing f32/binary centering semantics remain intact.
- **P2-2, S20:** deterministic pair admission is now all-or-refuse. Graph-off
  execution forms a fixed CE pool and reserves all unique sampled pairs before
  any forward. Graph seed/final routes reserve conservative per-phase candidate
  upper bounds times max_windows before seed scoring; routes without sound
  bounds refuse O1 until reviewed. Unknown future cache reuse cannot fund
  admission; actual repeated pairs are charged/scored once. Reserved bounds,
  attempted/measured work, phase populations and cache hits are separate.
- **Master/index:** seq-426 is now recorded as approval only of the scoped
  mechanical runner and final bounded campaign; feature plans remain proposed.
  Seq-427 future-plan requirements are indexed without implementation authority.

The previously reviewed strengths remain: offset-free head default; real raw-
score/fallback/pool semantics; strict uncached .36 identity checks and both
M02/M03 p95 guards; independently closable stateless 40A and bounded 40B;
supported-profile no-provider queries and authenticated binding; four finite
non-blocking checkpoints; deep version/Need/REQ/AC/test/catalog/interface/CUDA
alignment with independent review and final candidate qualification.

Independent `git diff --check` passed during this re-review. No repository edits,
models, performance measurements, tests or hardware qualification were performed.
Exact interface/pin diffs and numeric manifest approvals still follow each
plan's explicit review/authorization boundaries.
