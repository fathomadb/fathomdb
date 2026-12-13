---
title: Slice 10 verification budget decision
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Verification budget review

The initial approved [campaign](manifests/campaign.json) allocates 5,400 seconds
(90 minutes) for verification. That original wall budget has ended. The final
clean-candidate strict verifier stopped with exit 124; no full-green claim is made.
No source test executables remained running after timeout.

The code candidate is `f45fd003f5555119bb5e09399c6169cbd17ffd52`. Strict lint,
typechecking and security passed before the test deadline. The changed benchmark
suite passed 94 tests (2 skipped,2 deselected); the explicit real CE proof passed.
Independent canonical native Python verification passed 1,890 tests (37 skipped),
and the real producer's nonce-bound candidate/module receipt validated. These
component results do not convert a timed-out combined verifier into a pass.

Earlier failures were corrected with independent review: release-state activation
metadata, clean-candidate native provenance, generated contributor-map digest and
measurement classification. The original immutable benchmark output was preserved;
no oracle, expected test result or gate was weakened. See [receipts](../slice-10/receipts.json).

G2-VERIFY-BUDGET remains pending; the asynchronous question has no owner answer.
Recommendation: allow up to 45 additional minutes for one clean full verifier run.
The alternative is to retain the original cap and leave combined verification
incomplete. This adds no benchmark attempt, model download, feature treatment,
production ORT, hard consumer SLO or publication permission. Measurement attempt
budgets remain spent and Gate 1 rulings remain closed.
