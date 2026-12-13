---
title: Slice 10 execution status
status: ACTIVE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 execution checkpoint

Initial execution scope is approved at seq-424. The requested bounded work has
produced an owned CPU control, two benchmark prerequisites and a partial measured
baseline. Required full verification is still in progress; Slice 10 is not closed.
No product feature, feature treatment, production ORT or publication was performed.

- Owned Python 3.12.3 noneditable .36 wheel and matching CPU CLI built under the
  existing setup flow. Product code/manifests/lock compare equal to the .36 tag;
  Markdown and disclosed benchmark-only changes are separate provenance.
- Staged RED codec/statistics tests before implementation. One FIX cycle added
  RED regressions and corrected degenerate ratio inference and early allocation
  guarding. The finite CE proof uses a real database and cached pinned model;
  its initial invalid timestamp fixture is distinct from implementation RED.
- Independent code, integration, metadata, oracle, checkpoint and partial ceiling
  reviews approved their stated scopes. [Receipts](receipts.json) retain hashes.
- Affected broader tests: 94 passed, 2 skipped, 2 deselected. Explicit real CE proof:
  1 passed. New statistics module direct Pyright passes with the owned interpreter;
  six existing direct-driver/coordinator diagnostics reproduce on HEAD control.
- B01:100 timed calls from20 query blocks; p95=2.941122 ms and upper=3.595326 ms.
  Candidate lexical-only absolute ceiling3.7 ms; observed process RSS 50,634,752bytes.
- B02/B03:approved limit 10 cells blocked by pinned one-ID exact operation oracles.
  No gold regeneration, weakened correctness check or substituted limit1 cell.
- B04:one genuine 10k attempt;10,000 committed in 1.410951 s; total deadline 300 s.
  Immediately after the deadline, generation remained processing with2,832 pending,
  0 failed and ready-through7,168. Canonical readback 10,000 and distinct vector
  cursors 7,168 were counted after timing. Whole-process peak RSS 316,063,744bytes.
  This is a nonblocking miss; no second drain/attempt or complete-throughput claim.
- General hybrid/CE/window caps, memory scratch bounds and independent quality
  labels remain unavailable. Both allowed measurement-attempt budgets are spent.

The first full verification run encountered genuine newly introduced metadata
errors: missing live generated pointers, prework mixed into implementation ladder,
custom PLANNED status and absent board ladder table. The representation was fixed
without changing approved scope, dependencies, scripts or tests. Focused unchanged
release-state and board-currency tests now pass. The full unchanged verification
must finish and be rerun on a clean committed candidate before any broad green claim.
The native Python test-artifact builder correctly refused the initial dirty
checkout; do not fabricate or copy its missing nonce-bound receipt. No skipped gate is green.

[Partial cap review](../gate-2/ceilings-review.md) is ready for owner review.
G2-CAPS remains open; keep the numeric lexical proposal narrow and all other caps
null until their prerequisites are available. Next feature work is not commissioned
by these receipts, and settled Gate 1 decisions are not reopened.

The clean candidate's first retry stopped at the generated-doc digest gate after
the statistics suite was added to the explicit test list. The canonical
public-doc generator refreshed one source-hash comment in the contributor map;
the strict gate remains unchanged. A clean-candidate retry is still pending.
