---
title: Slice 40 execution status
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40 execution

Owner authority: seq-429 approves both contracts, recommended decisions and
budgets. Publication and later-slice execution remain held. No40A/40B product
capability, test pass or campaign result is claimed by activation.

| Part | Current work | Boundary |
| --- | --- | --- |
| 40A | Surface review approved; core Rust/SDK RED→GREEN, Python/TS binding parity underway in isolated llm/0.8.37-s40a | Not yet integrated/full verified; independently shippable |
| 40B | ADR107 independently approved after FIX1, before any40B RED/reference/runtime work | Ready to commission isolated RED-first implementation within seq-429 limits |

40A checkout: `/home/coreyt/.codex/worktrees/s40a/fathomdb`. Coordinator checkout:
`/mnt/data/worktrees/fathomdb-0.8.37`. One writer per checkout; read-only reviewers
may share either. Budgets and stop rules are the approved
[40A](40a-contract.md) / [40B](40b-contract.md) contracts. No prior campaign
allowance is reused. CPU campaigns have not started.

The [activation review](activation-review.md) approves the recorded authority;
independent code/policy reviews and native verification remain separate.

The [40B policy review](40b-policy-review.md) closes the pre-RED design checkpoint;
[ADR107](../../../adr/ADR-0.8.37-group-aware-bounded-grouping.md) is the single
normative policy. Exact vector traversal/eligibility counters remain internal;
public vector and aggregate aliases use uniform unknown/redacted values.
