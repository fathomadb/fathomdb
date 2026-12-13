---
title: Slice 30 bounded Candle study results
status: RECORDED
target_release: 0.8.37
date: 2026-12-13
---

# Completed bounded study; defaults unchanged

Seq-428's single fixed four-configuration, three-store study completed with exit0
in1300.52seconds at$0, inside the3600-second ceiling. All12fresh1k stores and
all12fixed1k background cohorts reached readiness; no configurations, samples or
10k retries were added. The [receipt](campaign-receipt.json) binds frozen source
`33b2b1b964bcdb0839d65dc0029585a604bca7f1`, the qualified .36 CPU runtime,
models/tokenizer, old-store source and prospective classification authority.

| Setting | Median useful items/s | Three-trial range, items/s | Idle M02 / M03 p95, ms | Maximum observed process RSS, bytes |
| --- | --- | --- | --- | --- |
| C0 | 30.03 | 29.82–30.20 | 52.90 / 81.03 | 389,992,448 |
| C1 | 117.76 | 115.24–118.04 | 54.15 / 81.55 | 514,297,856 |
| C2 | 111.29 | 109.90–113.51 | 52.95 / 80.65 | 507,301,888 |
| C3 | 120.76 | 120.75–121.60 | 52.58 / 80.23 | 415,186,944 |

C0=batchoff/scheduler2/pool5; C1=batchon/2/5; C2=batchon/1/5; C3=batchon/2/2.
Median treatment/control throughput ratios were3.92x,3.71x and4.02x. These are
repeatable point estimates on short synthetic1k input, with only three fresh
stores/configuration. They exceed the20% target on this fixture; they do not
establish arbitrary-document speed, long-body behavior, a population effect
bound, the10k/300s checkpoint or an int8 result. Tokenizer/forward/queue/SQL stage
timings remain unmeasured; no causal stage attribution is made.

## Correctness and numeric receipts

- Each completed fresh population has1000canonical eligible documents. Direct
  matched-row stored-f32 and centering-mean bytes equal the original .36 store:
  max uncenteredL2=0, zero binary sign flips across all12stores. Every process
  also passed uncached old-store reopen after clearing only its private clone's
  cached verdict; the45stored reference rows and original source stayed intact.
  Actual internal probe-forward counts remain unobservable.
- All14,400SDK calls passed10unique eligible-hit IDs, finite scores and the
  known literal expected-ID check; M03 supplied finite CE scores on all returned
  hits. There are4,800timed and9,600warmup calls, retained without sample removal.
  [Output parity](output-parity.json) confirms all80mode/cell/query groups have
  identical result digests across configurations and repetitions. These are
  mechanical checks; ranking and answer quality remain unverified.
- Measured aggregate store/raw sizes were150,536,336/89,301,234bytes, under their
  separate2GiB limits. RSS values above are observations, not approved ceilings.
  Memory ceiling remains null. Direct per-configuration measurement sidecars in
  `study/C0` through `study/C3` validate against the committed prospective plan;
  no fake standard-run record/index or quality claim was manufactured.

## Why no default promotion

All idle upper-p95 values fit the approved narrow71.2/111.5ms control ceilings.
C2 andC3 also pass both idle paired1.02ratio guards. C1's idle M02/M03 intervals
are inconclusive against that margin, so C1 does not pass the idle promotion gate.
These current matched controls do not tighten the approved caps or establish a
general consumer SLO.

The predeclared fixed backlog drains during the timed sequence in every setting.
Active-before-and-after samples are C0:M02=180/300,M03=240/300;
C1:0/300,59/300; C2:0/300,60/300; C3:0/300,0/300.
No setting passes the sustained-contention eligibility gate. Mixed M03 p95 is
114.53ms forC0,180.78ms forC1,136.36ms forC2 and81.75ms forC3.
The retained C1/C2 mixed ratios exceed1.02, showing a burst-latency concern on
this fixed workload. They are not valid matched sustained-backlog estimates;
likewise C3's after-drain improvement does not prove contention safety. Do not
filter away these calls, replenish work post hoc or rerun until a guard passes.

Descriptive inspection of retained warmups found a C3 mixed M03 call of1283.17ms
with pending1000→872; its maximum timed call was94.63ms with pending0→0.
This explains why favorable after-drain p95 cannot establish interactive burst
safety. Warmups are not reclassified or added to the predeclared p95 population.

A reviewed scratch/RSS bound is also unavailable. Therefore every configuration's
`default_promotion` isfalse. Production defaults and identity remain unchanged;
no code optimization or extra tuning grid is justified by this bounded study.
The measured batching opportunity is retained for a future explicitly designed
contention/memory experiment, not an automatic release/default-on commitment.

## Verification and disposition

The runner's [RED-first verification](verification.json) and
[independent code review](runner-review.md) preceded measurement. [Independent final evidence review](evidence-review.md) approves the recorded
study and unchanged-default disposition; its [reductions](independent-audit.json)
reproduce all12stores,14,400calls and statistics. Release state records the
completed measurement and the separately verified Linux CPU integration below.
Before integrated rebuilding, the [measured installed control was retained](control-runtime-retention.json)
with all30files rehashed (25,869,652bytes). This preserves the qualified native
and installed metadata, not the missing historical wheel archive. The integrated Linux CPU full verifier passed on
`e485ed07105a5497dfbdd07ff5ff278ca0f18312` (68suites pass,2skip,0excluded);
see [qualification](verification.json). The all-feature/platform limitation stays
open for Slice70; this does not establish cross-platform or release readiness.
