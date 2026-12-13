---
title: Slice 10 partial baseline evidence review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Independent Slice 10 partial evidence review

Verdict: APPROVE FOR PARTIAL GATE 2 CAP PROPOSAL ONLY. No approval of treatment execution, release readiness, quality claims or global latency/memory ceilings. Review is read-only; no additional measurement, model call or test run.

## Checked evidence

- Raw B01 result `/tmp/fathomdb-037-s10-run-b01/b01-python/result.json` independently rehashed to `3cb48490a910054f0c2a78fc3b4b717f3b68d0ed2c04b848d1c28c237cc50f51`.
- B01 is `sdk.result.v1`, complete, Python `engine.search_text_only` v1, fixture sdk-1k, limit10. Oracle status is verified; source_provenance correctly remains unverified in runner output rather than being rewritten.
- Exactly100 timed rows with20 distinct query IDs, five occurrences each. Five repetition resource records exist. Expected declared warmups are200 calls total (2/query/repetition across20queries and5repetitions), separate from100timed calls.
- Independent nearest-rank calculation from raw nanoseconds yields p95 `2.941122 ms`, agreeing with runner and offline receipt. Runner p50 is `0.151987 ms`; its ci95 mean fields are not p95 bounds and were not used.
- Offline receipt `data/0.8.37/slice-10/b01-p95.json` hashes to `836acbd575d45d25effb3a3e78513de1b77ee5a3e69e84522ef13402afe41d79`, contains seed83710,10000 whole-query resamples,20queries,5repetitions, one-sided estimated upper p95 `3.595326 ms`, lower `0.249732 ms`. NumPy version2.5.5 is recorded. Receipt binds the correct raw result and current helper SHA `1f6138b21e171148fa23b385d033509186e1822115d7f24894821c779d82a497`.
- Code inspection confirms the helper retains all repetitions per sampled query block, and computes nearest-rank point/statistic and .05/.95 one-sided bootstrap quantiles. This is separate from existing mean CI fields.
- Five observed repetition process peaks:50589696,50634752,50618368,50577408,50601984 bytes. Maximum `50634752 bytes` is correct. It describes lexical driver processes, not ingest/build/model-weight RSS or a population confidence bound.
- Resolved actual B01 config digest `d89aaa310748c03e7e2e220f3983d5fbb59a148c99d6edc41095de859c3291ef`; fixture binding is the previously verified genuine sdk-1k digest `07251e0b461caebb081c4a1314d3e5d7cce0246958bed7855f8d7fcf6929bf10`.
- Host lock SHA `01828f5c656e6cf07703890ebc6bd0a4e048d1f446055c8ffc695b7e4d5ad83d` selects CPU0,1,2,3, distinct physical cores on NUMA0. Host is explicitly shared, observed load_before8.26/8.38/5.07, allowed CPUs0..23, and roughly34GiB available RAM. Active swap and other host work are disclosed, not erased by affinity.
- Source-equivalence receipt reports product code/manifest/lock comparison against v0.8.36 exit0, benchmark changes disclosed, noCUDA features. Source provenance supplemental receipts bind wheel/native build/CLI/arm/runner and host; do not imply registry-installed provenance. At the time of this review full verification remains in progress, not a passed gate.

## Exact proposal that evidence supports

Only `engine.search_text_only`, sdk-1k, limit10, same fixture/view, Python CPU build/host profile, feature-disabled path:

`ceil_to_0.1ms(1.02 * 3.595326 ms) = 3.7 ms`.

The arithmetic is independently checked. Describe3.7ms as a proposed baseline-anchored absolute p95 ceiling for this exact lexical workload and load profile, pending owner review. Do not call it a demonstrated2% regression bound: its reference is an estimated upper baseline, not the baseline point. The future relative rule still requires separately approved paired candidate/control inference with ratio upper<=1.02. No such candidate run has occurred or is authorized by this evidence.

Memory: report observed lexical peak50634752B; `design_scratch_bytes` and absolute RSS ceiling remain null. No default zero-scratch assumption. No hybrid/CE/window memory inference follows from this lexical observation.

## Missing evidence and limitations remain explicit

1. B02/B03 retain approved limit10 but are blocked by existing single-ID exact-oracle incompatibility. No regenerated gold, weaker membership/prefix oracle or silently substituted limit1 can remedy this evidence. Their latency and memory caps remain blocked/null.
2. No long-document/window cap is established, and no short-head CE cap can be inferred from lexical B01. Quality assets/no-answer guardrail evidence remain absent. Mechanical helper tests and CE forwarding proof do not fill these gaps.
3. Only20 synthetic independent query blocks and fixed five repeats were observed.10000 bootstrap draws do not increase empirical sample size. The tail is broad relative to median, and a query-cluster percentile bootstrap is an estimate, not a guaranteed calibrated confidence bound for arbitrary workloads, shared-host scheduler noise or temporal/common-load correlation. No statistical power claim is supported.
4. Full verification and a standalone10k ingest are concurrently active on this shared host. Affinity of B01 does not reserve its cores against unpinned other work, SMT siblings or system pressure. The proposed cap is conditional on the declared current-load floor; future unloaded/different-load results must not be compared as equivalent. No agent should rerun until noise looks favorable or silently replace this fixed-budget sample.
5. The one genuine10k attempt is still writing in its latest inspected receipt. It has not established write acknowledgment, dense readiness, ingest throughput, completed runtime or peak RSS. No success/failure completion verdict is inferred from partial state.
6. Before durable handback, include the actual B01 resolved-config hash above in the provenance bundle, rather than only the earlier all-cell resolved-sdk hash. Include the final validation/checkpoint states and their real exits; until then those gates remain in progress.

## Authorization check

Release state records initial setup/tooling/baseline authorization at seq-424. `gate2.feature_treatment_execution_authorized` remains false; publish authorization false. `baseline-lock.ceiling_review_approved` and `feature_treatments_authorized` remain false. Gate2 cap approval is still pending, and this independent review cannot change it. Attribution, graph, CPU improvement, no-answer and10k/300s success claims have not been earned by B01.

There are no remaining P1/P2 findings in this narrowly bounded partial-cap proposal provided those limitations, missing-cell statuses and permission holds remain in its durable handback. Broader treatment permission would require separate review and evidence.
