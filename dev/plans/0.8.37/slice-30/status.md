---
title: Slice 30 local completion record
status: COMPLETE
target_release: 0.8.37
date: 2026-12-13
---

# Bounded Candle study completed; defaults unchanged

Seq-428's fixed4settings×3fresh1k stores completed in21m40.52s at$0, with no
extra grid, samples or10k retry. [Results](results.md) and
[independent evidence review](evidence-review.md) preserve the complete outcome.

Median fully-ready throughput was30.03items/s forC0 and111.29–120.76items/s for
batch-enabled settings on this short synthetic1k fixture. All12,000matched
stored vectors and means equal the original .36 bytes (L2=0,zero binary flips),
all12uncached reopen probes pass, and14,400SDK calls pass mechanical checks.
Ranking/answer quality and10k/300s remain unverified by this study.

No production default or model identity changed. Sustained-backlog eligibility
failed as the fixed cohorts drained; mixed C1/C2 CE burst p95 increased and C3's
favorable timed calls occurred after drain. Memory ceiling remains null. These
promotion barriers stay explicit regardless of the throughput point estimates.

The integrated Linux CPU full verifier passed on
`e485ed07105a5497dfbdd07ff5ff278ca0f18312` (68suites pass,2skip,0excluded),
recorded in [qualification](verification.json). This completes the bounded
profiling/tuning deliverable locally, without claiming cross-platform/release
readiness, a general speedup, a production optimization or default-on promotion.
