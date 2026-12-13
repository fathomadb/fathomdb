---
title: Slice 10 partial latency and memory ceiling review
status: PARTIALLY_APPROVED
target_release: 0.8.37
date: 2026-12-12
---

# Evidence-derived ceiling review

Initial Slice10 scope is approved at seq-424. This addendum reports that bounded
execution; it does not ask for the same approval again. No feature treatment,
quality claim or public publication has been authorized.

| Cell | Measured evidence | Proposed absolute ceiling | Review limitation |
| --- | --- | --- | --- |
| B01 lexical, 1k, limit10 | p95 2.941122ms; one-sided bootstrap upper3.595326ms; 20query blocks,5repetitions | 3.7ms at1.02times upper | Exact lexical workload only; shared host and concurrent verification |
| B01 memory | Observed process peak50,634,752bytes | Pending | Design scratch bound absent; observed maximum is no population upper bound |
| B02/B03 hybrid and CE, limit10 | Blocked by pinned one-ID exact operation oracles | Pending | No oracle regeneration, prefix waiver or silent limit1 substitution |
| Short/long O1 windows | Fixed long-body performance/token-length input lock unavailable | Pending | No extrapolation from lexical controls |
| B04 10k readiness | 300s deadline missed; post-deadline:10,000canonical,7,168vector cursors,2,832pending,0failed | No full-ready claim | Single nonblocking checkpoint; no second drain/attempt |
| B04 memory | Reported RUSAGE_SELF high-water mark316,063,744bytes | Pending | Includes CPU model/setup/ingest and post-timing validation; no feature scratch bound |

The3.7ms arithmetic is `ceil_to_0.1ms(1.02 * 3.595326ms)`. It is an absolute
candidate budget anchored to an upper baseline estimate. It does not demonstrate
that a future treatment regresses by less than2%; the separate paired relative
gate still applies. Repeating a query five times does not create five independent
queries. Mean confidence fields in the original runner remain mean fields.

[Receipts](../slice-10/receipts.json), [baseline lock](manifests/baseline-lock.json),
[independent evidence review](../slice-10/evidence-review.md),
[checkpoint review](../slice-10/checkpoint-review.md) and
[oracle audit](../slice-10/oracle-readiness-audit.md) preserve the evidence and gaps.
The readiness script's mixed-projection predicate would misclassify a hypothetical
fully ready store; actual pending work and embedding status independently prove
this checkpoint was not met. Its outcome is not reversed or rerun.

## Ruling and remaining inputs

G2-CAPS is closed at seq-425: the lexical-only3.7ms ceiling is provisional;
broader ceilings are deferred. Feature treatments remain held. The missing prerequisites
are an independent exact oracle for the approved hybrid/CE limit10 controls,
fixed long-body performance inputs, independent no-answer quality inputs, and bounded feature scratch-allocation
designs. An alternative measurement contract would require an explicit amendment;
it cannot be silently substituted for the existing exact-oracle protocol.

Memory limits remain null rather than converting a measured peak into a promise.
The10k miss is nonblocking under R0/R1 and does not justify changing300seconds,
production ORT scope or any other settled Gate1 ruling.

Preparation of the separately labelled [mechanical performance proposal](mechanical-hybrid-ce-protocol.md)
is authorized at seq-425. Its proposed hybrid/CE contract uses a fixed eligible corpus/profile/read view,
expected result count, unique eligible IDs and finite CE scores, with ranking
quality explicitly unverified. Preserve the current exact-oracle suite. Implementation/execution
requires a reviewed protocol amendment and a new bounded campaign budget;
it is not implemented, executed or implied by the current receipts.

Latency inputs and quality labels are distinct: a long-body performance control
needs fixed source/model/token-length provenance, not answerability labels.
Independent held-out labels remain necessary for R3 and quality claims. Neither
requirement is silently substituted for the other.
