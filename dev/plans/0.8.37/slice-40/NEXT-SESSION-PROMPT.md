---
title: Next session — finish Slice 40B, then pause
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Next-session prompt

Resume FathomDB 0.8.37 **only through completion of Slice 40B**, then pause.
Owner seq-434 requested this session stop and handoff. Existing seq-429/430
implementation authority remains; seq-431 requires stopping after Slice40 is
verified, reviewed, merged and its worktrees cleaned up. Do not start Slice50,
60,70 or publication. No additional budget, full-run retry or paid run is granted.
All actors and their commands were stopped at handoff.

## Read first and verify state

Use coordinator `/mnt/data/worktrees/fathomdb-0.8.37`, branch `dev/0.8.37`.
Resolve its actual HEAD with Git; the handoff commit is newer than prior
`d137dc67aec92b89a68b033e5a84d67148b47f64`. Do not edit the user's primary
`/home/coreyt/projects/fathomdb` checkout. Inspect status/branches before writing.

Read AGENTS.md, `dev/agent-memory/README.md` and relevant execution/packaging
memory, the canonical release/slice workflow, current release JSON and board,
then these slice-local files:

- `40b-contract.md`, `40b-surface-lock.md`, ADR107
  (`dev/adr/ADR-0.8.37-group-aware-bounded-grouping.md`).
- `40b-continuation-lock.md`, `40b-binding-byte-ledger.md` and their reviews.
- [Core handoff](40b-core-handoff.md), [bindings handoff](40b-bindings-handoff.md)
  and [trace-counter review](40b-trace-counter-review.md). These contain actual
  scoped receipts, fixture corrections, unresolved proofs and artifact hashes.

Use native specialist delegation and independent read-only review at clean
seams, one writer per checkout. Do not use retired orchestrator wrappers.
Serialize release-state/ledger edits on the coordinator. Never hand-edit JSONL
ledgers or generated state blocks; use ledgerwrite/ledgerwatch and the renderer.

## Already complete: 40A

40A is merged at `4874b7ac1a37812c97b4de4d22153268a429b71f`.
Qualified candidate `5f1f7cf23f8c2e0325147a728f29291b05c8e3de` preserved original
feature `468744b8f0504b4fc75a9e8e01903ea14f238134` ancestry and unchanged product
source. Replacement full verifier exited **0**, 68 PASS/2 canonical SKIP,
0 FAIL/0 excluded, Linux CPU. Worktree was removed after verified merge.
Original attempt1 remains NONPASS with unknown OS exit. No further40A full run
is authorized. Proof is in `40a-full-attempt2.{md,json}`; raw log:
`/mnt/data/fathomdb/0.8.37/slice-40a-qualification/5f1f7cf23f8c2e0325147a728f29291b05c8e3de/verifier-attempt2/rawverify.log`.

Root's owned production Python/Node helpers were refreshed on clean f29c2e883
with tiny no-model smoke receipts; this does not qualify forthcoming40B code.
Node production entry is `dist/index.js`, not stale `dist/src/index.js`.

## Preserved, unfinished 40B

**Core:** `/home/coreyt/.codex/worktrees/s40b/fathomdb`, branch
`llm/0.8.37-s40b`, clean private checkpoint
`f713e2abb907ea79cd6c4b26eee0ad32954958f2`. Dedicated target
`/mnt/data/worktrees/s40b-target`. This is not integration/full qualification.
It includes active CPV grouping, vector/CE paths, physical witness and stronger
same-reader stable evidence-mint proof with targeted tests. Resource exact-cap,
metadata/scratch, lifecycle/race/cancellation and end-to-end proofs remain.

**Bindings:** `/home/coreyt/.codex/worktrees/s40b-bindings/fathomdb`, branch
`llm/0.8.37-s40b-bindings`, HEAD
`ecb4ce8845d77d2783f24a7e07b032e4ec70b35c`. **26 paths staged, uncommitted and
unreviewed; no unstaged edits.** Dedicated target
`/mnt/data/worktrees/s40b-bindings-target`. Preserve/checkpoint safely before
reconciling exact core f713 and latest coordinator ancestry; do not merge dirty
source, reset, clean or delete either unfinished worktree.

Durable binary patch:
`/mnt/data/fathomdb/0.8.37/slice-40b-handoff/2026-12-13/fathomdb-s40b-bindings-paused.patch`.
SHA256 `5e310b4bdfa0a8d8aca8d8bbc7e312b74c3210d73faa9a13856346a43222e250`.
Sibling preservation manifest retains 126 small logs/reports/receipts; Git and
these worktrees preserve source. Installed bindings Python wheel is **stale**
relative to final staged source; NAPI build/runtime qualification is not done.

Bindings remaining: finish shared phase/capacity/output proofs (including
EvidenceRef allocation), repeated native getter caching, TS explicit-null
rejection, real large-body pre-converter checks, GraphArm/expand refusals,
frozen/evidence route parity and exact manual surface/stub registration.
Do not regenerate old golden manifests/digests or weaken legacy tests. Corrected
new real-DB fixture has not been rerun. MCP is **entirely untouched** and no MCP
writer/worktree was commissioned; coordinate that separate seam next session.

## Non-negotiable contracts

- Bounded grouped_v1 only; active default ReadView flags false. At least one
  reachable class must declare a filterable key; other classes yield missing
  singletons. CPV is the sole tagged authority. No historical JSON/body replay,
  private SQLite corpus rewrite, Exact mode or grouped GraphArm.
- VECTOR keeps withheld counts null while exposing truthful domain_complete,
  stop_reason and aggregate source_domains_complete.
- Preserve 40A 63 operations/105 spellings and content pin468 ancestry; approved
  facade DTO additions are55→59. No new governed engine verb.
- Private physical/evidence witness is omitted from serde/Debug/public equality.
  Stronger proof absence must refuse MCP continuation, never fall back to a
  physical-only proof. Preserve normal SDK mint/error/auth behavior.
- MCP fixed100 replay must use the same actual SDK route, original frozen
  authority, full pre/post VisibilityState, physical+stable evidence witness,
  original minted references and existing bounded data. No resolver/body reload,
  guessed-ID join, fresh-quota reset or long-lived WAL snapshot.
- Enforce the shared16MiB phase ledger across native/host/MCP, session1MiB entry,
  16MiB across buckets,256 per bucket, actual serializer/stdio framing and Arc
  lifetimes per the locked byte-ledger design. Counts alone are not allocation proof.
- Trace-counter review recommends explicit grouped known-post-admission-work
  semantics, preserving legacy ungrouped census. It is not implemented; document
  and test it before claiming literal grouped0 truthful. No unbounded census scan.

## Budgets and verification

40B engineering cap64h; stopped actors report conservative4h15 core plus20min
bindings, with coordinator effort tracked separately. Verification cap4 CPU-host
hours: conservative42min used at actor handoff (35 core +5 bindings +2 controller),
plus2min coordinator wrap checks: **44min used,196min remaining**.
**Do not reset accounting.**
Reserve75min for ONE clean full verifier≤45min plus30min focused CE/actual2-core.
Campaign is separately untouched:45wall minutes,≤500 timed requests,CPU,$0,
10GiB temporary data/receipts. Commit prospective input/source/native manifest
before campaign; all setup/warmups/retries count. No borrowing other slice budgets.

Use checkout-owned `.venv`/Node artifacts, canonical Python setup, dedicated
targets, CARGO_PROFILE_DEV_DEBUG=0 and CARGO_BUILD_JOBS=4. Actual provider/CE runs:
FATHOMDB_EMBED_DEVICE=cpu and FATHOMDB_RERANK_DEVICE=cpu. No GPU/model download.
Keep71.2/111.5ms short-control ceilings and paired disabled p95≤2% guard with
uncertainty; no inherited grouped/10k/RSS/quality claim.

Root's owner-pause renderer repair is staged/committed with this handoff,
independently approved,115 scoped fixtures PASS; its full coverage is pending
in the single final40B qualifier. Reconcile the latest exact Root commit before
that qualifier, clean/stage all source, refresh native artifacts with fresh
nonce and owned Python/CLI PATH, then freeze Root during verification.
Launch the entire full-verifier waiter detached with closed pipes, durable PID,
start/finish/raw log/exact waited OS exit. Never use one synchronous45min tool
call. Signal gate process group rather than waiter at timeout; require written
exit and actual host PID/starttick exit proof. Sandbox ESRCH is not exit proof.
No retries, exclusions or waivers inferred.

Finish meaningful RED→GREEN and independent adversarial reviews, qualify exact
clean candidate, merge verified source, preserve receipts, then remove only
merged worktrees. Mark40 complete and50 NOT_STARTED. The execution_hold after40
must render PAUSE once the boundary is reached. **Stop and hand back; no50+.**

## Handoff verification

Independent read-only review APPROVED this handoff with no P0/P1/P2 findings.
Git confirmed core cleanf713, bindings exactly26 staged/no other edits onecb,
preserved patch hash matching, and40A worktree absent. Scoped Markdown/state
validation passed. No new full gate, campaign or feature work ran during wrap.
