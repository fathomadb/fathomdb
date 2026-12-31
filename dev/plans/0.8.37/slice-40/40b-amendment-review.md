---
title: Slice 40B targeted scope amendment review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B owner amendment review

**APPROVE — no P0, P1 or P2 findings.**

Read-only review of the coordinator's ADR107/index,40B contract, Gate2 handback,
historical-review annotation, status and release-state diff. `ledgerwatch`
independently confirms the three targeted changes and A-first/cleanup directions
in owner seq430. No source/scripts/tests changed in this amendment; this reviewer
ran no builds, models or tests and made no repository edits.

- Declaration now requires a filterable key on at least one canonical class
  reachable by the route. Other classes, including non-filterable declarations,
  produce physical-identity missing singletons without reading undeclared values.
  No reachable filterable declaration remains InvalidFilter. This matches the
  explicit owner change; original all-class requirements are marked superseded.
- Grouping requires both lifecycle-relaxation flags false. Relaxed grouped
  requests refuse InvalidArgument before retrieval/model work; collapse-absent
  historical behavior remains unchanged. The guard is correctly distinguished
  from valid_as_of world-time validity, so active frozen contexts remain usable.
  CPV is the sole typed active authority under the same reader snapshot. Custom
  JSON/replay and historical private-corpus rewrites are removed from40B scope.
- Vector domain_complete and domain_end/observation_budget are truthful public
  traversal status; exact-cap-without-EOF remains conservatively false. Aggregate
  source_domains_complete includes vector and is Boolean. Eligible observations
  and Hamming scan totals remain withheld, and aliases may not restore them.
  The ADR expressly records the owner's choice to disclose stop/completion and
  withdraws the prior blanket traversal-non-inference claim. No global score/K-
  group completeness is claimed.
- The deterministic collector, metric/rank/CE policy, ownership limits, four-value
  surface and MCP state limits remain. The reduced scratch ledger still totals
 65536bytes and explicitly leaves former parser/replay capacity unused rather
  than commissioning extra features or increasing budgets.
- State accurately pauses40B at its preserved private WIP pending this review,
  retains the original lock/review as history, and gives40A independent finish/
  verification/landing priority. Changed new tests may follow the owner's amended
  specification; no permission to weaken ungrouped oracles is inferred. Later
  slices, empirical promotion and publication remain held.

The worktree cleanup instruction applies after each corresponding reviewed work
is merged and its evidence preserved. Recording the future50+ placement
preference does not commission a new checkout or slice. This approval completes
the requested scoped paper review; implementation must now follow the amended
contract and revised RED witnesses within the unchanged budgets. No40B code or
qualification result is approved by this paper-only verdict.
