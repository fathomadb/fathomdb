---
title: Slice 10 verification budget decision
status: APPROVED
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

G2-VERIFY-BUDGET is closed at seq-425. One clean full verifier run has a separate
2,700-second wall budget. Commit the reviewed amendment and ruling metadata first,
then freeze tracked files throughout verification so native candidate receipts
remain valid. Record the actual candidate, command, exit and elapsed time.
Measurement attempts remain spent; Gate 1 remains closed. See the
[mechanical protocol proposal](mechanical-hybrid-ce-protocol.md) for preparation
only; implementation and measurements require a reviewed amendment and new budget.
