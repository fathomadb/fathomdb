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
| 40A | Surface review approved; core Rust/SDK and scoped Python/TS RED→GREEN; code-review FIX1 approved; clean feature468744b8f in final native setup in isolated llm/0.8.37-s40a | No remaining review findings; full verification before landing; independently shippable |
| 40B | Paused at clean private WIP e65b81471 for owner seq-430 targeted scope amendment | Amended ADR/contract passed independent review; resume narrowed RED→GREEN after amendment commit |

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

40B writer checkout: `/home/coreyt/.codex/worktrees/s40b/fathomdb`, branch
`llm/0.8.37-s40b`, cut from policy lock `483b64c891`. Exact core/SDK and
language-native receipts will be attached to each clean reviewed candidate;
current inner-loop passes do not close either part. A first dirty40A native
hash is an observation only because new files were initially untracked; final
qualification requires a staged/clean source-bound rebuild and fresh nonce.

Owner seq-430: finish/verify/land40A independently as-is; then remove its
writer checkout after preserving receipts.40B pauses for the three targeted
ADR/contract amendments: at-least-one declaration, public truthful vector
exhaustion, active-only CPV authority with historical grouped refusal. Remove
the40B checkout once it is merged. Future50+ placement preference is recorded
in the ruling; no new50+ checkout is commissioned by it. Budgets unchanged.

[Independent amendment review](40b-amendment-review.md) approves seq-430 scope.
40A clean feature `468744b8f` is not merged or full-verified yet; qualify it
first, preserve receipts outside its checkout, then land as-is and remove it.
