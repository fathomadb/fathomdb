---
title: Independent Gate 2 Slice 20 and 30 activation review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Seq-428 Gate 2 activation review

Initial verdict: REQUEST_CHANGES for one P2 active-prose synchronization gap.
Ruling/state/cap activation itself is correct. No new owner approval is requested.

## P2 — Active summaries still call the just-approved decisions open/held

Current slice-10/status.md says G2-S20/G2-S30 are open. Gate2 README retains an
unqualified feature-treatments-held sentence. Final handback/ceilings review
still frame the contracts as awaiting approval or say no feature is authorized,
without a current seq428 disposition banner. Slice20 plan retains stale
needs-approval/proposed-budget phrasing for the approved contract. This can make
workers or /decisions framing re-ask a settled ruling or wrongly halt work.

Refresh current summaries or add explicit seq428 current-scope banners, marking
prior baseline-only language as historical. Distinguish still-concrete interface/
ADR review and input/resource locks from the now-approved20/30 contract/budgets.
Preserve genuine detailed design review; do not use the ruling to waive tests,
fixed input locks, defaults/quality promotion guards or later-slice boundaries.

## Checked and correct

- Ledger seq428 records the owner's exact direction, with both concrete plan
  refs; matching .seq increments427to428. No inferred extra ruling or alteration
  of earlier immutable entries is proposed.
- G2-S20/G2-S30 move unruled→ruled with seq428 authority and executiontrue;
  open set becomesempty. Slice20 and30 are IN_PROGRESS; later40..70 remain
  NOT_STARTED. Slice10 stays correctly locally completed at real receiptSHA.
- Explicit feature_execution_scope=[20,30] exists in state and baseline lock;
  generic authorizationtrue does not silently commission later slices. Public
  publication remainsfalse. Completed Slice10 attempts are not replenished.
- M02approved71.2ms/M03approved111.5ms remain exact short1k/limit10/four-core
  controls with rankingunverified. Memory caps remainnull; no long-window or
  general workload ceiling is invented. Provisional lexical3.7ms is unchanged.
- O8-before-O1, maxwindows4/maxpairs160, long-body/no-answer lock before policy
  selection,120minuteCPU/$0pilot and own matched-resource controls stay bound.
- Candle grid4configs×3repetitions/60minuteCPU/$0 and<=2day bounded tuning retain
  strict identity/equivalence, both idle/contention query guards, nonblocking20%
  target and default-promotion conditions. No int8/ORT/loadedQueryOnly/Exact
  mode or model download/GPU/10k retry is added.
- Writer isolation and serialized measurements remain required. Feature source
  code does not yet change in this ruling diff; the experiment-only scoped
  verification exception is explicitly not extended to native feature work.

Independent plain JSON assertions for these permission/cap/ladder facts pass.
This review used source/diff inspection only; no model, measurement or full test
run. After prose alignment, existing scoped Markdown/state/ledger checks and
reviewed commit are the appropriate next step, then authorized isolated work.

## FIX-1 prose synchronization and final verdict

Final verdict: APPROVE. No remaining P1/P2 findings. Initial finding above is
resolved and retained as review history, not a new gate for owner confirmation.

Independently inspected current corrections: completed Slice10 status now cites
closed G2-S20/G2-S30 at seq428; current Gate2 index names their approved scope;
old handback/ceiling proposals have explicit current-ruling banners and identify
prior text as history. Active Slice20/30 plan headings, envelopes, study budgets
and prospective evidence rules now distinguish the approved contract from still-
required concrete interface/ADR review and input/resource locks. Necessary native
source verification is authorized within implementation scope; no inherited
experiment-only full-gate waiver or duplicate contract approval is introduced.

Independent scoped release-state-view and board-currency checks returned exit0:
20blocks/16states match,1locally completed slice reconciles and remaining ladder
agrees. Only20/30 are active; later scopes/publication remain held. Source/writer
isolation and serialized timing remain explicit. This approves the reviewed
ruling activation commit and authorized isolated work; it does not assert future
feature results, empirical promotion or a new full-workspace pass.
