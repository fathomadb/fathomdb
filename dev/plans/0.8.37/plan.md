---
title: FathomDB 0.8.37 release plan
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# FathomDB 0.8.37 release plan

**Gate1 and G2-S10/S20/S30/S40A/S40B are approved.** R0-R4 are recorded at
seq-419..423, 20/30 at seq-428, 40A/40B at seq-429, 40B scope amendment at
seq-430, owner pause after Slice 40 at seq-431, 40A replacement full run at
seq-432, 40A landing at seq-433, and session handoff at seq-434. Slices
10/20/30 and Slice 40A (`4874b7ac1` / `f29c2e883`) are complete locally.
Slice 40B is paused at owner handoff (`a663c7765`) with an adversarially
reviewed parallel continuation plan ([Slice 40 plan](slice-40/plan.md),
[plan review](slice-40/40b-execution-plan-review.md)). Later-slice execution
and publication remain held.

## Release parameters and authority

- Branch `dev/0.8.37`, coordinator worktree `/mnt/data/worktrees/fathomdb-0.8.37`.
- All active implementation worktrees (40B continuation tracks and Slice 50+)
  live under `/mnt/data/worktrees/`; legacy `.codex/worktrees/s40b*` checkouts
  stay preserved untouched until verified 40B merge and final cleanup.
- Base `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`, live GitHub main verified
  2026-12-12; published 0.8.36 / Schema 41 remains the product baseline.
- Started on OpenAI Codex; active session handed off to Antigravity/Gemini
  using native specialist subagents and independent read-only reviewers;
  coordinator is the sole writer of release state/boards/ledgers. No wrapper
  orchestrator.
- **Standard**: no required schema/durability changes. Elevate affected scope
  to **Full** before native ORT distribution, CUDA/ABI, or admission/security
  changes. The proposed scope does not authorize conflicting ADR changes.
- Standard audits: Slice 3 contracts, Slice 4 architecture, Slice 5 adequacy,
  combined through three read-only goal specialists. Slice 8 synthesizes
  feasibility. Slices 1/2/6/7 broad sweeps are not commissioned; relevant pin,
  stale-baseline and packaging issues are included in scoped reports.
- [Canonical workflow](../prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md),
  [scope](scope.md), and state `dev/plans/release-state-0.8.37.json` govern.
- Public docs target stays 0.8.36. No version bump, canonical contract rewrite,
  exact governed-pin delta or public tag is part of this planning diff.

## Findings and approved commitments

The original scope mixes features with experimental outcomes. Raw CE scores,
bounded window scoring and exact span mechanics have high delivery likelihood.
Group completeness, cross-dataset recall, answer attribution, int8 speedups and
thin-device trust/admission need explicit gates. Percentages in the feasibility
report are subjective and conditional; no release-date forecast is supported.

O4's unconditional global top-K guarantee cannot follow from current finite
candidate/CE pools. The revised [bounded grouping proposal](research/group-aware-bounded-grouping.md)
addresses duplicate skew by protecting group diversity before candidate and CE
truncation. It supersedes the premature dual-mode release recommendation.
H2 is closed by seq-419; the original global guarantee is replaced by the
approved bounded capability. Historical .35 values
are not a .36 control; some measured gaps may originate in adapters.

## Approved core, checkpoints and execution priority

Scope authority is [Gate 1 ledger index](prework/gate-1-rulings.md), seq-419..423.
Core: O8 actual scores/statistics, O1 bounded windows/winner spans, mechanically
gated evidence packaging, group-aware bounded O4, bounded Candle profiling/tuning
with preserved identity and measured receipts, and compatible no-provider query
input for existing supported stored profiles. Optional CE is separately explicit;
no arbitrary external-model ingestion. Candle >=20% is a target, not a blocker.

Exact grouping, loaded QueryOnly and production ORT are excluded from .37.
Adapter-first graph, attribution claims, 10k/300s and standalone int8 measurement
remain non-blocking checkpoints. No automatic ORT exception follows a CPU target
miss; no future release slot is assigned here.

R3 locks <=3pp held-out false-acceptance increase at a dev-calibrated95%
answerable-recall operating point, with actual held-out recall/uncertainty and
AUROC diagnostic. R4 supplied no extra consumer SLO; derive absolute latency/RSS
ceilings in Slice10 and return them for Gate2 review before treatments.

Core selection, likelihood tiers and claim gates remain separate. Seq-418 orders
technically ready selected work; a lower-likelihood core capability still needs
completion. Forecasts remain subjective, without new performance measurements.

## Draft combined feature ladder and design

The earlier 13-row decomposition is consolidated into seven draft slices.
Core scope is approved; exact contracts and evidence-dependent ceilings remain
for Gate2 review. This Standard combined Phase B/C ladder has no implementation
commission until the relevant plan is approved.

| Slice | Proposed work and priority | Dependencies and RED-first acceptance |
| --- | --- | --- |
| 10 | Required baseline, owned tools, valid labels and fixed pilot manifests | Reviewed Gate 2 plan; measure .36 operation boundaries; freeze hardware/input cells, source/model digests and uncertainty rules |
| 20 | Core T1: O8 score receipt, then O1 bounded windows and exact winning spans | After 10; raw-vs-fallback stats, cache reuse, Unicode/caps, cap-aware latency and no-answer guardrail; select/freeze CE pool before normalization |
| 30 | Core T1 work: Candle profiling/tuning | After 10; independent of 20; strict profile/reopen gates, useful throughput/query-latency metrics and memory; >=20% is non-blocking per seq-420 |
| 40 | Core integration: T1 exact evidence helper plus O4 bounded capability; coverage gain remains T2 | O8/O1 for winner-span variant; group-aware admission before relevant arm/fusion/CE truncation; bounded key/candidate memory, multiple internal children vs output quota; helper exact mapping/budget/eligibility/parity |
| 50 | Core T2: no-provider precomputed query input | Approved R2 boundary; exact profile/admission/centering/frozen design, then supported-vector parity and invalid input tests; no external-model ingestion or loaded QueryOnly assumed; optional CE explicit |
| 60 | Conditional measurement checkpoints: adapter-first graph, attribution/risk curves, 10k/300s, standalone int8 | Graph engine feature only after adapter gap with credible held-out evidence; helper claim vs corrected adapter control; no production ORT or automatic SLO exception; original empirical stretch outcomes non-blocking |
| 70 | Required integrated qualification, SDK/docs lockstep and release preparation | All selected core and accepted changes; parity then full candidate gate/hosted matrix; publication is a separate owner decision |

Prepare shared group-aware candidate interfaces before grouped O1/CE integration
where technically required. Higher-tier independent work can proceed while a
lower-tier contract is unresolved. A slice can contain ordered dependent steps;
its row is not permission to run research without an approved manifest.
Loaded QueryOnly, Exact mode/exhaustive retrieval and production ORT are outside
the approved .37 package per seq-419. Specific
future release placement is not assigned by this proposal.

Serialize shared score/cache/search and release-state edits. Read-only research
and reviews can run in parallel; any concurrent writer gets its own preflighted
worktree under `/mnt/data/worktrees/` with strict non-overlapping crate/file
ownership. Slices 10/20/30 and Slice 40A are complete locally; Slice 40B is in
progress and paused at handoff `a663c7765` pending continuation.

## Draft requirements, design and verification

See [contract drafts](prework/slice-3.md),
[architecture alignment](prework/slice-4.md), and
[traceability/verification](prework/slice-5.md).
These specify needs, response semantics, challenging seams, prerequisite
rulings and RED-first oracles. Use existing real-database/scoring harnesses;
no generated gold, no tests rewritten to fit implementation.

Preserve strict vector compatibility, scope/eligibility, frozen evidence and
traversal contracts. Keep fixed-window vector overflow, engine abstention,
Path B, WAL/replication and broad observability/filtering outside this release.

## Quality roadmap application

Read [quality/testing analysis](../../notes/fathomdb-quality-testing-roadmap.md).
Apply boundary/property tests, independent reference comparisons, replayable
held-out experiments and latency-sensitive optimization tests. Defer global
coverage quotas, new fault frameworks, exhaustive matrices and unrelated
storage/recovery campaigns. New .36 vector/tokenizer/hydration changes require
current baselines and distinguish retrieval from caller-policy effects.

Standard cadence: fast and affected-crate/SDK checks per code slice, full
`agent-verify.sh` and hosted CI on the final candidate; broader qualification
only where an affected Full slice requires it. Planning-only changes use
Markdown and release-state validators; no full-workspace green claim.

## CUDA version review

Read the required [review procedure](../../design/cuda-version-support-review.md)
and accepted policy. [Delegated review](research/cuda-version-adoption.md) and
[raw records](research/data/cuda-version-signals.json) preserve fresh signals,
source URLs, retrieval date and REPORTED/INFERRED/UNMEASURED labels. Collection
is **partial**, not a completed usage/support qualification. Missing monthly
usage/cross-check and platform signals remain explicit prework. A one-release
asset-download share is not fleet adoption. Current release builds remain
CUDA 12.6; the accepted CUDA 13 tier-1-next artifact action needs disposition.

Proposed action: retain current importance ratings, 12.6 floor and immutable
hosts; no policy/artifact change without fuller evidence and owner ratification.
Complete the missing review before finalizing the release plan. GPU was
inaccessible in the current sandbox; no CUDA performance cell is proved.

## Next action and approval boundary

Slices 10/20/30 are complete on the local release branch (`98c733adcb` and
`e485ed071`), and Slice 40A is complete locally (`4874b7ac1` / `f29c2e883`,
replacement full verifier exit 0, worktree removed). Slice 40B is paused at
handoff `a663c7765` (clean core `f713e2abb`, 26 staged uncommitted bindings
paths on `ecb4ce884` with verified binary patch, MCP unstarted; 44m/240m
verification used, 196m remaining including 75m reserved for the single clean
full verifier + focused CE/actual 2-core stress; 45m CPU campaign untouched).
Resume 40B only using the adversarially reviewed parallel continuation plan in
[Slice 40 plan](slice-40/plan.md) and
[continuation plan review](slice-40/40b-execution-plan-review.md) under
`/mnt/data/worktrees/`, then **pause after Slice 40** per `seq-431` (no Slice
50+, R3 quality promotion, or publication).

<!-- BEGIN GENERATED release-state:0.8.37:plan-immediate-next -->
**IMMEDIATE NEXT: Slice 40** (`GROUPING-AND-EVIDENCE`) — Group-aware bounded O4 and mechanically gated evidence helper

**Remaining ladder:** 40 → 50 → 60 → 70. **Owner-directed stop after Slice 40:** Complete approved work through Slice40, then await explicit owner instruction before Slice50 or later. (source: `dev/steward/steward-ledger.jsonl seq-431`).<!-- END GENERATED release-state:0.8.37:plan-immediate-next -->

## Subsequent slice plan locks — seq-427

Standalone proposed plans now exist for [20](slice-20/plan.md), [30](slice-30/plan.md),
[40](slice-40/plan.md), [50](slice-50/plan.md), [60](slice-60/plan.md) and [70](slice-70/plan.md).
20/30 are complete locally under seq-428;40A/40B are approved under seq-429.
50/60/70 await their applicable Gate2 execution approval. The master ladder and technical dependencies remain
unchanged.

- Slice 20 preserves the offset-free head default, adds whole-query pair and
  per-candidate window caps, deterministic exact UTF-8 winners, locks long/no-answer
  inputs before policy selection, and completes Rust/Python/TS/intentional MCP parity.
- Slice 30 timeboxes identity-preserving tuning and default promotion behind
  strict uncached old-store equivalence, bounded RSS and both interactive p95
  controls. B04 post-deadline partial counters are not completed useful throughput.
- Slice 40 separates stateless evidence helper 40A (complete locally at
  `4874b7ac1`, worktree removed) from group-aware bounded 40B (policy/amendment/
  continuation/byte-ledger locked; paused at handoff `a663c7765`; continuation
  governed by [Slice 40 plan](slice-40/plan.md) and
  [40b-execution-plan-review.md](slice-40/40b-execution-plan-review.md)).
- Slice 50 closes supported-profile query validation/frozen digest binding with
  an additive compatibility ADR amendment; Standard ceremony, no new runtime.
- Slice 60 separates adapter controls and four finite checkpoints; standalone
  int8 matches Candle Mean pooling and records AVX2 saturation diagnostics.
- Slice 70 performs two independently reviewed audits: discovered version/surface
  truth before CI, then deep Need/REQ/AC/test, architecture, design-owner, ADR,
  interface and CUDA reconciliation against compiled shipped code and actual tests.
  Preserve independently versioned Axis E0.8.0 and deliberately reconcile private
  Inspector0.3.0; 12 of14 current members inherit Axis W. Use actual MCP/wire
  owners under `dev/interfaces/`, not nonexistent contract filenames.
