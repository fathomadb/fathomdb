---
title: FathomDB 0.8.37 Slice 40 evidence helper and bounded grouping
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40 — independently closable 40A and 40B

## Authority and current state

Gate1seq-419 approves the capabilities. **G2-S40A/G2-S40B are approved at
seq-429**, with all recommended decisions and budgets.40A is independently
shippable.40B must finish the independently reviewed deterministic policy lock
before RED expectations or runtime edits. Slices20/30 closed locally on
`e485ed071`;40 is now IN_PROGRESS. Later slices and publication remain held.

Use the [canonical workflow](../../prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md),
Standard ceremony, direct read-only specialists, one writer per checkout,
RED-first code and independent adversarial review. Two specialist audits informed
the separate contracts; the final combined plan/design diff receives an
independent reviewer before the proposal landed. Product changes now require their source
verification; the planning approval does not waive it.

## Execution contracts

| Part | Deliverable and dependency | Closure |
| --- | --- | --- |
| [40A](40a-contract.md) | Shared stateless Rust/Python/TS exact evidence packer plus verified CE-source mapping; uses existing resolver, CE variant consumes completed20 | Mechanical source-map/budget/refusal/parity correctness; independent of O4 |
| [40B](40b-contract.md) | Group-aware bounded collectors before lexical/vector/fusion/CE cutoffs; consumes completed20 score/pool semantics | All supported route/semantic/resource/SDK/MCP cells, unchanged ungrouped path; no global ranking promise |

The owner approved both independently closable parts. Preserve source/identity/authorization
boundaries; no new schema/native runtime, provenance mutation or governed engine
verb. Exact mode, answer synthesis, graph-ranking redesign, attribution/quality
promotion and publication remain excluded. Nonblocking empirical claims stay60;
full release/hardware/deep engineering alignment stays70.

## Material design corrections from current code

- Existing pack_context budgets characters and excludes framing. 40A adds a
  separate helper with an all-in rendered UTF-8 byte cap and positional maps.
- CE winner offsets identify the scored artifact body, not automatically the
  canonical source. Mapping requires verified byte identity, otherwise unmappable.
- Schema41 packed attributes conflate numeric values with missing values. 40B
  requires authoritative typed snapshot-local lookup without projection rewrites.
- Current preselection/FTS materializations can precede collectors. Grouped paths
  stream thin identities before those allocations and every claimed lossy cap.
- FrozenReadContextV1 binds eligibility/read state, not query/ranking controls.
  Preserve reuse and carry collapse in requests and stored continuations.

## Recorded owner rulings and approved budgets

The [Gate2 handback](../gate-2/slice-40-contracts.md) records the approved
choices and independent execution approvals G2-S40A / G2-S40B. Detailed
resource limits, TDD acceptance, interface/ADR deltas, campaign protocols and
stop rules are in each contract. No approval is inferred from elapsed time.

Engineering forecasts are24–40hours for40A and64hours for40B. New CPU campaigns
are15/45minutes respectively, $0; separate verification allowances are4hours
per part with one clean full source verifier candidate each. No budget is
borrowed from completed10/20/30. There is no new general latency/RSS SLO:
71.2/111.5ms remain only the approved short1k M02/M03 control ceilings.

## Prerequisites and handback discipline

Before RED: record owner-approved semantics/budgets, the exact public/wire/pin
and any ADR delta, prospective input/measurement manifest and source/native
identity. Before closure: actual passing test IDs, bounded receipts, owned
native verification and independent code review; update state through its JSON
single writer and regenerate views. Source work does not inherit Slice10's
experiment-only scoped-verification exception. Unsupported platform gates stay
explicit; local closure is not origin/main landing or publication approval.
