---
title: Final Slice 20 and 30 contract review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Independent final handback/contract supplement review

Date: 2026-12-13. Read-only review of final Slice 10 handback, campaign receipt,
independent evidence review, proposed baseline-lock additions, Slice 20/30 control
reference tables and Slice 30 interactive-contention guard.

**APPROVE — handback and proposed contract additions. No P1/P2 findings.**

## Findings checked

- Campaign receipts consistently record clean candidate
  `a46560ecc28e9927aaecaa54407d594b85320fed`, exit zero, one attempt inside the
  seq-426 1200-second/$0 budget and 110.334-second outer elapsed time. The setup
  and ten query processes are distinguished from the wrapper elapsed interval.
- Proposed caps are arithmetically correct: ceil-to-0.1ms of 1.02 times baseline
  upper p95 gives 71.2ms from 69.714900ms and 111.5ms from 109.233567ms.
- Both tables restrict these references to pinned short-body 1k/limit10/four-core
  controls. They explicitly do not establish paired 2% regression, long-window
  latency, general quality/global ranking or a memory cap. RSS maxima remain
  observations and memory ceilings remain null.
- The handback correctly distinguishes 100 timed plus 200 warmup calls per cell,
  600 mechanical target checks overall, and 3000 returned M03 sigmoid CE values
  including warmups. Unobserved raw forwards, losing candidates and fallback
  statuses are not inferred from returned scores or pool settings.
- The new Slice 30 guard requires idle and fixed same-runtime background-backlog
  workloads for both M02 and M03, with fixed eligible query population/filter,
  expected targets, matched C0 treatment controls and backlog counts. An after-
  drain p95 is not claimed to prove contention safety. If the mixed control is
  unavailable/inconclusive, defaults remain unchanged while the bounded study
  can still close honestly.
- The additional work stays within Slice 30's proposed finite grid/time budget,
  not the spent Slice 10 campaign. Long-body/no-answer locking belongs to Slice
  20 before policy selection and does not reopen Slice 10 measurement.
- Feature contracts remain pending concrete Gate 2 approval. They do not inherit
  seq-426's experiments-only scoped-verification exception. The historical full
  gate and current scoped verification/baseline broad-test failures remain
  distinct; no new full-workspace-green claim is made.
- Slice 40–70 requirements and previous resolved contract corrections remain
  intact. No model/test/performance execution or repository edits were performed
  by this review. Independent decimal reduction and `git diff --check` passed.

A stale baseline-lock measurement_boundary description referring only to B01 was
sent to the writer for metadata cleanup; the separate M02/M03 proposed status
fields and actual numerical interpretation are otherwise explicit.
