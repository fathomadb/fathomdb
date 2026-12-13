---
title: Independent bounded Candle study runner review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# C30 FIX1 independent final code review

Verdict: APPROVE the reviewed runner and pure regression tests for the already approved bounded campaign, conditional on the prospective plan/source bindings being frozen in the clean commit before timing. No remaining P1/P2 finding identified. This approves the code reviewed, not numerical results or default promotion.

The initial findings remain recorded in `/tmp/fathomdb-037-c30-code-review.md`.

## FIX1 resolutions independently confirmed

1. The actual worker now constructs every public `ProjectionSpec` through `projection_options`. It passes `vector_kinds=["background"]` only on the vector declaration and leaves non-vector declarations at None. Thus the custom background cohort is explicitly enrolled through the existing supported API; the doc-kind query filter remains intact. The regression constructs real public ProjectionSpec values without opening a database or model.
2. `_summarize` decides complete, successful three-repetition C0 availability before paired analyses or throughput comparisons. A blocked/missing control now preserves complete candidate absolute analyses, records control_available=false, leaves paired_ratio and median_gain_vs_c0 null, and prevents guards/promotions from passing. It does not use partial-control throughput.
3. Absolute guard_pass now requires analyzer status `estimated`. A degenerate C0 result with status inconclusive no longer passes merely because its numeric upper bound is under the cap. Existing ratio.status checks remain fail closed.

## Evidence

- Inspected `/tmp/fathomdb-037-c30-review-red.log`: the three newly staged regressions failed for the original missing helper, incomplete-control fixed-sample exception, and false pass on an inconclusive absolute analysis. These are actual failures, not inferred RED claims.
- Parent green receipt `/tmp/fathomdb-037-c30-review-green.log`:78 affected tests passed.
- Independent rerun using the checkout-owned interpreter, with pytest cache provider disabled: `tests/experiments/test_candle_cpu_study.py` —16 passed in0.36s, exit0. No engine, native forward, model load, database operation or benchmark was invoked by this review.

## Unchanged limits

The reviewed fixed workload remains four configurations, three fresh stores each, 14400 maximum scheduled searches for a complete study, a3600-second outer campaign and300-second first-write readiness limits. All post-drain busy calls remain in the samples and make the contention guard inconclusive. Strict-positive sign/L2 checks, the old-store private-clone uncached reopen, qualified .36 CPU installation/model preflight, per-process VmHWM, aggregate2GiB stores and2GiB raw accounting remain intact. Null reviewed memory/scratch bound holds default promotion regardless of speed. The batch switch remains declared only inside the worker after the ambient preflight; no shared SDK validator relaxation, production/Rust/SDK change, retry/10k expansion, identity/model change or ranking-exactness claim was added.

The prospective plan must bind the final runner bytes and fixed inputs before timing, and all attempted/failed cells must remain in the campaign handback. No additional campaign authorization or approval of a future numerical claim is implied.
