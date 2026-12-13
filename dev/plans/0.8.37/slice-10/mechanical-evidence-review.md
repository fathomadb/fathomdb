---
title: Independent final mechanical campaign evidence review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Independent M02/M03 final Slice10 evidence review

Verdict: APPROVE MECHANICAL BASELINE EVIDENCE AND NARROW CAP PROPOSALS FOR HANDBACK. No remaining P1/P2 evidence findings. This is not owner approval of feature treatments/general ceilings, exact ranking, quality claims, production readiness or publication. Review only reads artifacts and independently reduces existing numbers; no models, benchmarks, new measurements, test runs or tracked edits.

## Campaign and provenance

The sole seq-426 campaign binds clean candidate a46560ecc28e9927aaecaa54407d594b85320fed, actual owned Python3.12.3/.36 CPU native b335989ee258dae926064a48ce3b6ad819ecfe45a3161aa5c3729bc7eba5de13, qualified installed wrapper/RECORD and historical wheel-origin evidence. Historical archive is explicitly unavailable/not freshly rehashed; installed native/SDK files are verified rather than pretending current archive verification.

Read raw root `/tmp/fathomdb-037-m02-m03-seq426` and master `/tmp/fathomdb-037-mechanical-campaign.json`. Final raw result SHA256 is 5d492b73f16ddeb456943c6c8228c167b5b35dc64836e8bda53facb13ecc2bb4. Result complete, eleven process receipts (one setup+ten query) each exit0, elapsed109.880778984s inside the1200s/$0/one-attempt budget. No retry or10k attempt is present.

Independently rehashed every declared source/input/native/owned metadata/classification binding and all six BGE/TinyBERT cache assets: all match. Plan binds fixture07251e0b461caebb081c4a1314d3e5d7cce0246958bed7855f8d7fcf6929bf10 and runner519b863e714c8a55ba3f44381f2c10c71f22df6751e4e5ed864228d8940ec773; statistics method remains1f6138b21e171148fa23b385d033509186e1822115d7f24894821c779d82a497. No source/data/model provenance drift observed.

Setup reached complete1k readiness in42.748265175s. Source readiness guards require ready/usable generation, pending0/failed0, boundary1000, actual dense declaration ready and available1000-record stored coverage with pinned BGE profile. They correctly allow nonvector not_declared. Setup eligible/generation/declaration/boundary state is equal across all ten query receipts and their before/after guards. This attests unchanged canonical eligibility/read state, not immutable engine instrumentation counters or SQLite file bytes. All processes use CPU0,1,2,3; open reports and native feature guards require CPU BGE/CE availability.

## Independent per-call checks

- Exactly300search calls per cell:100timed+200warmups, five repetitions, all20query IDs once per timed repetition and twice per warmup repetition. Total600search calls; repeat queries do not become independent questions.
- Independently checked every call's10unique logical IDs against the pinned eligible corpus, kind/source identity, finite final scores and expected seed/literal target membership. All600calls pass target membership. Reconstructed materialized-result digests from the retained hits and allowed no-fallback/degradation representation:600digests match. No count/result filtering is needed to obtain completion.
- M02 returned CE scores are all absent. M03 has3000returned non-null finite CE scores in[0,1], observed minimum0.9644988788286184, maximum0.9999363288613625,200distinct values, and no exact0.5neutral value. Timed M03 subset includes1000scored returned hits; the3000total includes warmups. No requested-arm fallback/degradation was accepted by check_result.
- These are existing public sigmoid CE observations, not O8 raw logits or an observable full20-candidate scored pool. The legacy scorer can emit neutral0.5 on ordinary per-pair failure; none occurs among the returned hits here, but losing pool candidates, exact forward/batch counts and detailed fallback statuses remain unobserved. Do not infer20actual forward calls from depth/pool configuration.
- Exactly100timed arrays per cell match the corresponding raw timed-call elapsed_ns values and original query order. Fixed balanced serial order and seed83710 match the committed runner; no extra sampling or repeat-until-pass behavior.

## Numerical reduction and cap proposals

Independent reduction used NumPy inverted_cdf quantiles as a separate nearest-rank reference, retaining each query's five measurements,10000seed83710whole-query draws and one-sided .05/.95 bounds. Results exactly match the existing helper's output:

| Cell | Point p95 ms | Estimated lower/upper p95 ms | ceil0.1(1.02*upper) proposal | Observed query-process peak RSS B |
| --- | --- | --- | --- | --- |
| M02 hybrid CEoff, limit10 |66.406262|64.514720 /69.714900|71.2ms|322281472|
| M03 existing head CE20/pool20, limit10 |99.129646|94.759815 /109.233567|111.5ms|322334720|

RSS observer is Linux procfs VmHWM bytes, distinct from the earlier B04 RUSAGE_SELF observation. Setup-process peak is321417216B. Query-process maxima include preflight hash/import, open/model, warmup/query and validation lifetimes; they are not per-query allocations, design scratch bounds or population confidence limits. Both memory ceilings correctly remain null.

71.2/111.5ms are proposed absolute references only for these exact1k synthetic queries/options/native/CPU/read-view/load conditions under the owner-approved mechanical contract. They do not show <=2% treatment regression: multiplication uses an uncertain baseline upper bound, not its point. Future same-mode candidate/control comparisons retain the separate paired relative rule; M03-versus-M02 is not a same-work regression test. Existing3.7ms reference remains lexical-only. No short/long-window cap or quality effect can be extrapolated from these short1k bodies.

## Limits and closing scope

Ranking_oracle_status remains unverified and quality_claims is empty. The known target appears somewhere among ten hits; no exact top10 relevance/rank oracle is invented and the pre-existing exact-oracle suite is preserved. No semantic-control/end-to-end/no-answer/attribution gain is established. Twenty deterministic synthetic query blocks and estimated bootstrap bounds do not establish broad-population calibration or narrow-regression statistical power.

Host is shared and observed load varies; affinity does not reserve cores or eliminate peer/SMT/system contention. No clean-host or cross-device performance claim follows. Existing10k checkpoint remains incomplete (post-deadline7168vectors/2832pending); this successful1k setup is not a10k retry and does not convert partial progress into completed useful items/s.

This evidence is suitable for closing the final Slice10 mechanical measurements under the explicit experiments-only scoped verification/review authorization, with derived references presented for review. Do not call that a full-workspace green gate; earlier strict-gate failures and later scoped waiver/results stay explicit. Long-body performance/no-answer input locking is deferred to Slice20 pilot setup, not a missing Slice10 measurement requirement. Proposed Slice20/30 feature execution/public interface/treatment/default-promotion contracts still require the concrete handback approval. No broader ceiling, memory cap or feature permission is supplied by this review.

Machine-readable independent reduction: `/tmp/fathomdb-037-mechanical-evidence-summary.json`. Source reduction script uses existing artifact arrays only; no SDK/model invocation occurs.
