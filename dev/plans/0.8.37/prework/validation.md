---
title: 0.8.37 planning validation receipts
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Planning validation receipts

This records the planning diff only. No source/test/executable-script edits,
product tests, performance pilots, model runs or public publication. Root Markdown
tooling was subsequently provisioned; the current receipt below supersedes the
earlier missing-tool and pending-Gate-1 observations. Earlier sections retain
their historical context.

| Check | Observed result |
| --- | --- |
| Independent adversarial review | APPROVE, no P1/P2; [review](review-gate-1.md) |
| `bash scripts/check-release-state-views.sh` | Exit 0: 18 generated blocks across 16 states match |
| `bash scripts/lint-plans-status.sh` | Exit 0 |
| `bash scripts/lint-plan-anchors.sh --quiet` | Exit 0; this existing gate covers ACTIVE top-level plans, not a structural lint of all new files |
| `python3 scripts/release-current.py` | Exit 0; selects 0.8.37 state/board |
| `bash scripts/preflight.sh --worktree /mnt/data/worktrees/fathomdb-0.8.37` | Exit 0; baseline dev/0.8.37 at fork SHA, source clean |
| New release-directory local Markdown link existence check | No broken local links observed |
| `git diff --cached --check` | Exit 0 |
| `bash scripts/agent-lint-md.sh` | Exit 1: owned `node_modules/.bin/markdownlint-cli2` absent; later legs not reached |

The Markdown gate is **not passed**. Prework did not install developer tools or
borrow another checkout's mutable install. Provision exact owned tooling in the
approved setup slice, then run the unchanged gate. The missing tool is an
execution limitation, not a reason to bypass validation or report a green gate.

The full per-release CUDA usage review is also incomplete: see
[partial review](../research/cuda-version-adoption.md). Finish missing data and
artifact-action disposition before finalizing the release plan. GPU access was
not established in the current executor; no compatibility/performance cell is
certified by research or prior-release receipts.

Planning files are staged on `dev/0.8.37`, not committed or merged. Canonical
Phase B commit follows owner rulings and the reviewed executable plan; this
package stops at Gate 1. The main checkout's pre-existing changes are untouched.

## Priority amendment receipts

Owner ordering is recorded through ledgerwrite at seq-418. Ledgerwatch full
JSONL validation passed. Independent [priority review](review-priority-amendment.md)
returned APPROVE, no P1/P2. Release-state views, plans-status, plan-anchor and
new-directory local-link checks passed; staged whitespace check passed. Full
Markdown validation remains blocked by the previously recorded missing owned
tool. No implementation, paid run or optional feature scope was authorized.

## Dual grouping analysis

Read-only source inspection and independent algorithm audit support the
[proposal](../research/dual-grouping-analysis.md). Independent
[review](review-dual-grouping.md) returned APPROVE, no P1/P2. No default,
implementation or changed release scope was inferred as an owner ruling.
No performance/model experiment ran; earlier likelihood ranges are unchanged.

## Group-aware bounded recommendation revision

Independent source audit and [proposal review](review-group-aware-proposal.md)
returned APPROVE with no P1/P2. The dual-mode release recommendation is
superseded by [group-aware bounded selection](../research/group-aware-bounded-grouping.md).
H2 remains unruled; probabilities and priority ruling seq-418 are unchanged.
No measured latency/memory or global exactness claim is introduced.
Release-state views and staged whitespace checks pass. Full Markdown tooling
remains unavailable as previously recorded.

## Gate 1 amendment analysis

Independent [audit](../research/gate-1-amendment-audit.md) and
[synthesis review](review-gate-1-amendments.md) support the
[amended proposal](gate-1-amendment-analysis.md). Review returned APPROVE for
analysis only, no P1/P2. Seven draft slices consolidate the previous 13 rows.
H1-H5 remain unruled, with R0-R4 residual ratification/metric/profile/SLO answers.
State views, plans-status, plan-anchors, new-directory local-link existence and
staged whitespace checks pass. Full Markdown tooling and partial CUDA review
retain their previously stated limitations. No new performance evidence.

## Gate 1 closeout and reviewed Gate 2 package

Owner rulings are recorded through ledgerwrite at seq-419..423. H1-H5 are closed
in the single-writer release state; only G2-S10 remains pending. The complete
[reviewed package](../gate-2/README.md) prepares Slice 10, without authorizing
baseline execution, product feature work or publication.

Independent [Gate 2 / Slice 10 review](../gate-2/independent-review.md) returned
APPROVE after one FIX cycle, with no remaining P1/P2. The two resolved findings
were missing benchmark CE forwarding and missing p95 uncertainty tooling; both
are explicit RED-first prerequisites in the proposed Slice 10 plan, not changes
already implemented or verified.

Current scoped checks returned exit 0:

- Full `bash scripts/agent-lint-md.sh`, with checkout-owned locked Markdown
  tooling and actual Node 26.13.1 (supersedes the missing-tool result above).
- `bash scripts/check-release-state-views.sh`: 18 blocks across 16 state files.
- `bash scripts/check-design-refs.sh --release 0.8.37`: 9 ladder entries, no gaps
  among declared tokens; no claim that this checks undeclared requirement IDs.
- `bash scripts/check-staged-ledger-sidecars.sh` and ledgerwatch validation.
- Planning JSON parsing/authorization assertions, new-directory local-link
  existence and staged whitespace checks.

Input inspection rehashed the recorded local corpus, SDK fixture and model files
without inference. Real SDK fixtures contain 20 queries each; repeats do not
create independent queries. Quality hold-out assets, source-wheel/native build
and absolute caps remain pending. No product venv, benchmark or model load ran.
CUDA usage review remains partial as stated above, and must receive a final
release-planning disposition; this CPU-only package certifies no GPU cell.

Planning is prepared on the isolated release branch for the canonical reviewed
planning commit. Main-checkout user changes remain untouched. Scoped validation
is not a full-workspace source/test verification claim.
