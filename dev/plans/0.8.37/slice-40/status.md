---
title: Slice 40 execution status
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40 execution

Owner authority: `seq-429` approves both contracts, recommended decisions, and
budgets; `seq-435` closes 40B on `dev/0.8.37`; `seq-436` authorizes completing
Slices 50–70 while holding publication.

| Part | Current work | Boundary |
| --- | --- | --- |
| 40A | COMPLETE_ON_RELEASE_BRANCH at `4874b7ac1a`; replacement full exited 0; worktree removed | Independently shipped locally; no further 40A full authorized |
| 40B | COMPLETE_ON_RELEASE_BRANCH at `13b91d98f7` (qualified `f8de835b7`; 4 adversarial reviews APPROVED, full verifier exit 0: 69/70 PASS / 1 canonical SKIP / 0 FAIL / 0 excluded in 37m 26.5s, 2-core 3x2 PASS, CE NAPI 11/11 PASS; bounded CPU campaign PASS on `b23eca398`) | Merged on `dev/0.8.37` and `main` (`seq-435`, `seq-440`); worktree removal deferred per owner no-`rm` rule |

Removed 40A checkout: `/home/coreyt/.codex/worktrees/s40a/fathomdb`. Coordinator
checkout: `/mnt/data/worktrees/fathomdb-0.8.37`. One writer per checkout;
read-only reviewers may share either. Budgets and stop rules are the approved
[40A](40a-contract.md) / [40B](40b-contract.md) contracts. No prior campaign
allowance is reused.

## Bounded 40B CPU Campaign Receipt (`b23eca398`, `seq-440`)

- **Prospective manifest:** [`40b-campaign-manifest.json`](40b-campaign-manifest.json) (`400/500` timed requests, CPUs `0,1,2,3`, `$0`, `CUDA_VISIBLE_DEVICES=""`).
- **Receipt:** [`data/0.8.37/slice-40/40b-cpu-campaign.json`](../../../../data/0.8.37/slice-40/40b-cpu-campaign.json) (`61.08 s` total wall, `invariants_ok: true` across all 8 cells, observed `VmHWM` `287.99 MiB`):
  - `M02_disabled_hybrid_1k`: p50 `52.93 ms`, p95 **`53.68 ms`** (`95% CI [53.45, 53.70]`) — **PASS** (`<= 71.2 ms` ceiling).
  - `M03_disabled_ce_head_1k`: p50 `75.68 ms`, p95 **`83.18 ms`** (`95% CI [80.16, 83.46]`) — **PASS** (`<= 111.5 ms` ceiling).
  - Grouped diagnostics (`collapse_by = "group_id"`, `max_per_group = 2`, 40% top-group skew): `G01` lexical `1k` p95 `5.42 ms`, `G02` hybrid `1k` p95 `72.18 ms`, `G03` CE head `1k` p95 `98.32 ms`, `G04` CE window `1k` (`max_windows = 2`, `max_total_pairs = 40`) p95 `99.90 ms`, `G05` disabled lexical `10k` p95 `4.06 ms` vs `G06` grouped lexical `10k` p95 `30.36 ms`.

The following chronological notes retain earlier states; the current table and
final handoff supersede their present-tense wording.

The [activation review](activation-review.md) approves the recorded authority;
independent code/policy reviews and native verification remain separate.

The [40B policy review](40b-policy-review.md) closes the pre-RED design checkpoint;
[ADR107](../../../adr/ADR-0.8.37-group-aware-bounded-grouping.md) is the single
normative policy. Exact vector eligible/Hamming scan counts remain internal. Per seq-430,
public vector domain_complete and stop_reason, and aggregate
source_domains_complete, report truthful completion; withheld counts stay null.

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

Original40A full qualification at468744b8f completed as
[NONPASS](40a-full-attempt1.md):62passed/6failed/2skipped/0excluded,70registered.
Failures are release-baseline ancestry, governance counts/content provenance,
experiment registry classifications, generated-doc census and CLI PATH setup.
The helper implementation is unchanged. Strict security, full Rust, actual
low-core, heavy engine/SDK, TS and hermetic NAPI passed; Python1905passed,
6CLI-setup failures and37skips. Actual OS exit was not captured after an outer
supervisor143; canonical failure summary is preserved without inventing an exit.
All artifacts are retained outside the writer checkout. Qualification-only
repair and independent scoped checks precede any requested replacement full run;
the original one-candidate limit is not silently extended. During that repair stage, Root's committed
release ref stayed840da50dd while the feature reconciled its ancestry; seq-432
requires a new committed approval baseline before the replacement gate.

Reviewed clean qualification-repaired C2 is `da7b97fc7` (source helpers identical
to C1), with scoped checks green and all original failures retained. The replacement
ruling was pending at C2 handoff; seq-432 below now approves one <=60minute
CPU/$0 full run inside the original4hour ceiling (~120minutes remained at
handoff). Pre-launch guards are in progress; no replacement attempt has
started. C2 has not landed; cleanup awaits its verified merge.

40B private core checkpoint `949b8f80c` has amended active-only/CPV admission,
truthful vector completion and targeted bin/SQ8 full/preselected and initial
group-diverse CE witnesses green. It remains incomplete: evidence/explain/snippet
integration, resource aggregation, native/Python/TS/MCP parity and final review
are open. No40B full gate, campaign or integration has been claimed.

Owner seq-431 requires a pause after both40A and40B complete verification,
independent review, integration into dev/0.8.37 and corresponding worktree
cleanup. Do not start Slice50 or later. This stop boundary adds no budget,
replacement-full-run exception or publication authorization. At seq-431 the40A
replacement ruling was still open; seq-432 below supplies that narrow exception.

Owner seq-432 APPROVES exactly one replacement40A full gate, <=60wall minutes
CPU/$0 inside the existing4hour allowance, with no new campaign or extra budget.
Commit this ruling and pending metadata on dev/0.8.37, merge that exact baseline
into A preserving468744b8f and unchanged src/Cargo trees, then freeze dev until
completion. Verify owned Python/CLI PATH before launch; heavy40B builds/tests
are paused. The complete verifier supervisor must run detached with closed tool
pipes and persist exact PID/start/finish/OS-exit/raw-log receipts outside A.
Require written exit status plus exited PID; stop its process group at60minutes
and report incomplete if needed. A clean green qualifies landing and immediate
worktree removal, then resume40B only to the seq-431 pause boundary.

40A is COMPLETE_ON_RELEASE_BRANCH at merge `4874b7ac1a` (seq-433). Its full
qualified candidate `5f1f7cf23` exited0:68passed,2canonical skips,0failed and
0excluded; the entire landed tree equals that candidate. See the
[replacement qualification](40a-full-attempt2.md) and exact
[receipt](40a-full-attempt2.json). Both host PIDs exited and all483 retained
files passed independent size/hash checks outside the checkout. The40A worktree
was removed immediately after verified merge. Original attempt1 remains NONPASS;
the single replacement allowance is consumed, with no further full run approved.
Linux CPU qualification is not an all-platform or publication claim.

40B remains paused while the release checkout refreshes its owned artifacts,
then resumes its current core work. Reviewed continuation and byte-ledger
refinements must be recorded before their RED tests/runtime. Slice40 remains
IN_PROGRESS until40B closes; seq-431 still requires stopping after both parts
and cleanup, with no Slice50+ work.

The release checkout now loads its own production Python/Node helpers on clean
closure commit f29c2e883; setup receipts and tiny no-model smoke results are
retained outside the checkout, with no further full gate or campaign.40B core
work is explicitly resumed. Its reviewed continuation and binding-ledger design
locks above precede their new RED/runtime work. The owner pause after Slice40
remains binding.

The [integrated40B policy review](40b-policy-integration-review.md) approves
the actual ADR/interface/surface-lock integration. The committed lock is required
before the new continuation/admission seam RED work; proof remains pending.
Private core checkpoint2019a886 includes A without changing authoritative release
state or40A operation/pin artifacts; ordinary core follow-up remains in progress.

The [owner-pause renderer repair](owner-pause-review.md) is independently
reviewed and [scoped-green](owner-pause-receipt.md):115fixture checks pass, with
old absent/inactive behavior unchanged. The generic execution_hold is ARMED
after40, so current40work continues; when the genuinely completed40 boundary
advances to planned50, all3canonical views require explicit owner resumption.
The source repair joins the single40B full qualifier; no extra40A gate ran.

Core private checkpointecb4ce884 has the genuine final physical witness and
serde/Debug/comparator tests green. Stronger evidence-mint proof is still being
implemented. The isolated bindings writer starts at that checkpoint, with new
Python/TypeScript parity REDs and owned setup; no binding/MCP qualification or
integration is claimed. Core and binding writers have separate checkouts/targets.

## Owner session handoff — seq-434

All workers and jobs are stopped.40A remains complete and removed.40B core is
clean atf713e2abb; bindings retain26 staged uncommitted/unreviewed paths on
ecb4ce884. Neither40B integration nor full qualification is claimed. No MCP
implementation was commissioned. See the [next-session prompt](NEXT-SESSION-PROMPT.md),
[core handoff](40b-core-handoff.md) and [bindings handoff](40b-bindings-handoff.md).
The staged binding binary patch and126 small logs/reports are preserved with
hashes under `/mnt/data/fathomdb/0.8.37/slice-40b-handoff/2026-12-13/`.

Conservative40B verification accounting is42minutes before final coordinator
wrap checks, within the original4hours;75minutes remain reserved for one full
gate and focused CE/actual2-core checks. Campaign allowance is untouched.
Root's reviewed owner-pause source repair awaits coverage in the single40B
full qualification, not another40A run. The after40 hold remains ARMED; Slice40
is IN_PROGRESS,50+ NOT_STARTED, publication held. No work continues this session.

## Takeover and adversarial continuation plan review — 2026-12-13

Session handed off on `dev/0.8.37` at `a663c7765`. Owner confirmed all active
worktrees live under `/mnt/data/worktrees/`. An independent read-only
adversarial review of the three-track parallel 40B continuation plan
([40b-execution-plan-review.md](40b-execution-plan-review.md)) returned
`REQUEST_CHANGES` on three P0 blockers (`dev/0.8.37` vs `f713e2abb` base
divergence + `fathomdb-mcp` `SearchExpandOptions` compile break,
`EvidenceRefV1`/`dropped_edge_hits`/`Cargo.lock` pre-wave seam locks, and
missing Python EARP + package-boundary/stub files in Track B) plus P1/P2
adjustments (full Track C MCP scope, `s40b-mcp-target` seeding + explicit
per-track caps inside the `121m` unreserved balance, quiet-host campaign
placement, 6-point pre-full-gate checklist, and two-commit closeout order).

All adjustments are now recorded in [Slice 40 plan](plan.md),
[0.8.37 release plan](../plan.md),
[STATUS-0.8.37.md](../../runs/STATUS-0.8.37.md), and
[release-state-0.8.37.json](../../release-state-0.8.37.json). Verification
accounting remains unchanged (**44m/240m used, 196m remaining, 75m reserved,
121m unreserved**); no code, build, full verifier, or campaign work has started.
Paused awaiting go-ahead to launch Pre-wave Setup and Wave 1.

## Slice 40B completion and closeout — seq-435 / seq-436

- Executed three-track parallel continuation under `/mnt/data/worktrees/`
  (`s40b-core` `5b96dcda1`, `s40b-bindings` `fccc366d1`, `s40b-mcp` `8621a538c`),
  integrated cleanly in `s40b-integ`, and passed all 4 independent read-only
  adversarial reviews (Core, Bindings, MCP after FIX-1, Cross-Seam after
  module-boundary and `search_expand_frozen` auth-precedence fixes).
- Qualified candidate `f8de835b7bcc90f7aabc7193a07f8bbe7763ea12` passed the
  detached full verifier with exact waited OS exit `0` (`69/70` suites passed,
  `1` canonical opt-in skip, `0` failed, `0` excluded, `2246.54s`, AC-036/037/
  050a/050c clean; raw log at
  `/mnt/data/fathomdb/0.8.37/slice-40b-qualification/f8de835b7bcc90f7aabc7193a07f8bbe7763ea12/verifier/rawverify.log`),
  actual 2-core low-core concurrency (`taskset -c 0,1`, 3x2 PASS), and
  CE-enabled NAPI (`default-embedder,default-reranker`, 11/11 PASS,
  `SHA256 3077165ea4d453469de9255160a583bcc0b826b621e60bbe079fd13f2ad2d7f1`).
- Merged to `dev/0.8.37` at `13b91d98f7c36ee90b09624d256d63e030333ff9`
  (`seq-435`). Owner `seq-436` lifts the `seq-431` post-Slice-40 hold and
  authorizes Slices 50/60/70 through pre-publish CI readiness while holding
  actual `v0.8.37` publish/tag for owner review. Worktree directory deletion is
  deferred per owner no-`rm` constraint.
