---
title: Slice 10 final metadata and CLI review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 final metadata and CLI review

Verdict: APPROVE reviewed metadata/CLI delta. No remaining P1/P2 findings.
This supersedes the initial same-report stale-prose finding and corrects the
previous report's inference about the first focused board-test log. That log
ended with one test failed; its passing tail cases were not an overall pass.

## Release-state repairs

- The added generated-view declarations target the actual master/board paths
  with required plan-immediate-next and status-next-action IDs. The existing
  status-current-state view remains owned by this state file. Generated content
  correctly says continue Slice10 and lists the seven approved remaining slices.
- Prework8/9 moved unchanged into a separate prework array, retaining statuses,
  dependencies and evidence refs. Independently compared against HEAD: exact
  equality with the former first two ladder entries. Active implementation
  ladder and remaining_ladder both equal10,20,30,40,50,60,70; next_slice10 and
  landedempty. Untouched core entries20..70 now use the checker's NOT_STARTED
  status rather than PLANNED, while10 remains IN_PROGRESS. The board's added
  implementation ladder table agrees with all seven JSON statuses and titles.
  Dependencies and scope remain unchanged; no work is falsely assigned a landing
  SHA, and no owner-approved delivery was dropped or resequenced.
- Independently ran check-release-state-views: exit0,20 blocks across16 states.
  Independently ran the unchanged direct scripts/check-board-currency.sh after
  the latest metadata correction: exit0, newly activated initial-release
  exception accepted,0completed slices reconciled and the remaining-ladder claim
  agrees. The first focused board-test log did fail overall, despite passing
  regression cases; no claim that this focused suite passed is made here.
  No script/test was edited to silence either metadata failure. Initial failed
  full-gate results remain failures; root must rerun the unchanged full gate
  within the existing budget before claiming broad verification.

## CLI and integration

- Final digest/fresh-output CLI test invokes actual statistics.main with a
  temporary sdk.result.v1 artifact, checks digest-bound content-free p95 output,
  rejects an existing output, bad digest and blocked source result. Independently
  ran just this test with owned Python and cache disabled: exit0,1passed/19deselected.
- Corrected real CE fixture uses explicit timestamp2000000000 and retains
  nonempty/finite-nonnull CE assertions and nonempty depth0-none assertions.
  Supplied actual CPU log says1passed/29deselected. This is actual proof rather
  than a skipped model integration or a softened validation rule.
- Root refreshed the active board/README claims. They now accurately describe
  owned setup/builds, implemented reviewed prerequisites, real CE proof, partial
  B01 evidence, blocked other caps and unresolved broad verification, rather
  than falsely denying execution. Initial pre-execution snapshots remain in
  historical review records with their original scope.

## Evidence and authority boundaries

- Initial setup/tooling/baseline approval is seq424. Feature treatments and
  public publication remain false; Slice10 stays IN_PROGRESS with no landed
  slice and pending G2-CAPS. This metadata repair grants no new scope.
- B01's3.7ms is only a proposed lexical workload ceiling; not a proven2% relative
  regression or a hybrid/CE/window guarantee. Null memory scratch and other cap
  cells remain explicit. Source, host contention and uncertainty limits survive.
- Actual10k7168/10000 result remains a nonblocking checkpoint not met, with the
  executed predicate defect disclosed and supported independently by pending
  counts/dense embedding/vector observations. No rerun, retrospective script
  rewrite, completed-throughput claim or new oracle is inferred.
- Prior code review's two P2 statistics defects stay resolved. Reports and
  receipts preserve full-verification/quality gaps instead of treating these
  approvals as release readiness or approval of feature experiments.

Review was read-only. No model, inference, build or performance run was started.
Full verification's eventual real exit and final receipt updates remain the
root agent's handback responsibility, not certified here in advance.
