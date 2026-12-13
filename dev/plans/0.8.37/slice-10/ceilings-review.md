---
title: Slice 10 final partial ceilings review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Final independent partial ceilings package review

Verdict: APPROVE FOR OWNER REVIEW OF PARTIAL PROPOSAL ONLY. No remaining P1/P2 findings. This approves accurate presentation, not the owner ceiling ruling, feature treatments, performance/quality claims, publication or a full-workspace green result.

Read-only review covered:

- `dev/plans/0.8.37/gate-2/ceilings-review.md`
- `dev/plans/0.8.37/gate-2/manifests/baseline-lock.json`
- `dev/plans/0.8.37/slice-10/receipts.json`

The3.7ms candidate is correctly limited to B01 Python engine.search_text_only, genuine1k fixture, limit10, same CPU/shared-load venue and feature-disabled path. Raw p95=2.941122ms and bootstrap upper=3.595326ms agree with independently reviewed evidence; ceil-to-0.1(1.02*upper)=3.7ms. It explicitly does not demonstrate a2% relative regression bound; the future paired relative gate remains separate.

Memory ceilings and short-head/hybrid/CE/window ceilings remain null/blocked. B01 observedRSS50634752B and B04 observedRSS316063744B are reported as process observations, not confidence/design upper limits. Missing scratch bounds, independent top10 hybrid/CE oracle and curated long-body/no-answer assets remain visible. One-ID oracle mismatch is not repaired by regenerated gold, prefix acceptance or hidden limit1 substitution.

Final10k checkpoint reports10000committed/canonical rows,7168observed vector identities,2832pending,failed0, processing/embedding at the post-deadline observation. The mixed-projection readiness predicate defect is explicitly disclosed and does not hide or overturn the actual incomplete result: pending>0 and dense embedding independently establish it. No successful10k throughput or repeated attempt is claimed. Small precision recommendation: in the table describe the counts as post-deadline observations after the300.000127s timed return, rather than implying all counters/SQL reads were sampled at exactly that instant; counts are obtained sequentially after timing. This does not affect the verdict.

The current supplemental provenance hash matches baseline-lock, embedded provenance equals the actual data provenance file, and the current installed native artifact hashes to the exact arm/baseline-lock value b335989ee258dae926064a48ce3b6ad819ecfe45a3161aa5c3729bc7eba5de13. Actual executed B01 config hash is included, resolving the earlier bundle omission. Source-bound provenance remains separate from runner source_provenance=unverified.

Receipts honestly record full verification RUNNING and six pre-existing direct-driver typecheck diagnostics rather than a full-green claim. Any eventual full-gate result must be appended with its actual exit and scope before landing claims; this review makes no prediction about it. Shared-host concurrent verification and fixed20query-block uncertainty limits remain disclosed.

G2-CAPS remains open. ceiling_review_approved and feature_treatments_authorized are false in both durable baseline-lock and receipts. Recommendation is retaining the lexical-only3.7ms candidate reference while deferring general cap ratification; it does not reopen initial Slice10 approval or settled Gate1 decisions. No additional measurements, model calls or test runs were performed during this review.

## Supplemental review — explicit optional protocol and RSS observer

Reviewed the added optional mechanical hybrid/CE performance-contract paragraph and B04 RSS observer clarification. Verdict unchanged: APPROVE, no P1/P2 findings. Fixed eligible corpus/profile/read view, expected result count, unique eligible IDs and finite CE scores are coherent mechanical checks; existing Python SearchHit.ce_score is available for in-pool CE observations, distinct from future O8 raw logits. This proposed check does not certify ranking quality or global top-K correctness. The paragraph explicitly preserves the current exact-oracle suite, requires a separately reviewed amendment/new bounded campaign budget, and implies no implemented or executed run. It therefore proposes a concrete potential escape from the oracle mismatch without silently weakening existing measurements.

B04 now accurately says reported RUSAGE_SELF high-water mark and records the exact Linux resource.getrusage(RUSAGE_SELF).ru_maxrss*1024 observer; absence of a separate procfs VmHWM observation is explicit. Absolute memory caps remain null. The corrected B04 table describes counts as post-deadline rather than exactly simultaneous with the timed return. Actual7168vector/2832pending incomplete evidence and predicate limitation remain intact. Full gate is still honestly RUNNING in the inspected receipt; later actual results remain root's separate recording responsibility. No tests, models, new measurements or checkout edits were performed in this supplemental review.
