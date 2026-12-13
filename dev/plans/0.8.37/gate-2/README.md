---
title: 0.8.37 Gate 2 manifest index
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Gate 2 package

Gate 1 is recorded at seq-419 through seq-423. This package prepares the next
approval; it does not execute Slice 10.

- [Review scope](review.md): exact approval boundary and evidence still missing.
- [Independent review](independent-review.md): APPROVE, no remaining P1/P2.
- [Slice 10 executable plan](../slice-10/plan.md).
- [Campaign](manifests/campaign.json): scope, source/host policy and budgets.
- [Inputs](manifests/inputs.json): real file hashes/counts and missing quality assets.
- [Baseline](manifests/baseline.json): declared control cells, sampling and real CLI shape.
- [Acceptance](manifests/acceptance.json): owner-locked rules versus proposed methods.
- [Baseline lock](manifests/baseline-lock.json): deliberately unmeasured evidence/caps.

These JSON files are **planning manifests**, schema tag
`fathomdb.release037.gate2-plan.v1`. They are not inputs accepted by the existing
SDK runner. Slice 10 materializes and validates real `sdk.experiment.v2` and
`sdk.arm.v1` artifacts using the `sdk.driver.v2` protocol before execution; missing artifact/arm hashes block runs.

Read-only planning rehashed corpus payloads, SDK fixture files, BGE and TinyBERT.
No inference, benchmark, source-wheel build or quality experiment has run.
The plan proposes two RED-first benchmark-only prerequisites; neither is
implemented in this planning diff.
Previously used performance fixtures do not establish untouched held-out quality.
