---
title: 0.8.37 Gate 2 manifest index
status: ACTIVE
target_release: 0.8.37
date: 2026-12-12
---

# Gate 2 package

Gate 1 is recorded at seq-419 through seq-423. Initial Slice 10 scope is approved at seq-424.
The reviewed manifests at commit `3e7c22db2` are digest-bound in
[approval record](../slice-10/approval.json). Baseline execution is complete; no further Slice10 measurements.
Concrete Slice20/30 feature contracts and narrow control caps are approved at seq-428.
G2-S40A/G2-S40B are approved at seq-429;40A is independently shippable and
40B policy review precedes RED/runtime edits. See the [approved40 contracts](slice-40-contracts.md).

- [Review scope](review.md): exact approval boundary and evidence still missing.
- [Independent review](independent-review.md): APPROVE, no remaining P1/P2.
- [Slice 10 executable plan](../slice-10/plan.md).
- [Campaign](manifests/campaign.json): scope, source/host policy and budgets.
- [Inputs](manifests/inputs.json): real file hashes/counts and missing quality assets.
- [Baseline](manifests/baseline.json): declared control cells, sampling and real CLI shape.
- [Acceptance](manifests/acceptance.json): owner-locked rules versus proposed methods.
- [Baseline lock](manifests/baseline-lock.json): provisional lexical ceiling; broader caps deferred.
- [Mechanical hybrid/CE protocol](mechanical-hybrid-ce-protocol.md): implementation and one20-minuteCPU/$0final campaign approved at seq-426; literal-target sanity and scoped verification required.

These JSON files are **planning manifests**, schema tag
`fathomdb.release037.gate2-plan.v1`. They are not inputs accepted by the existing
SDK runner. Slice 10 materializes and validates real `sdk.experiment.v2` and
`sdk.arm.v1` artifacts using the `sdk.driver.v2` protocol before execution; missing artifact/arm hashes block runs.

Read-only planning rehashed corpus payloads, SDK fixture files, BGE and TinyBERT.
Initial approved execution built the owned CPU wheel/CLI, implemented and
reviewed both RED-first benchmark prerequisites, passed a real CE proof and
measured B01 plus one10k readiness checkpoint. See [execution receipts](../slice-10/receipts.json).
No quality treatment ran in Slice10. Seq-428 approves Slice20/30 implementation and their scoped study budgets.
Previously used performance fixtures do not establish untouched held-out quality.

[Bounded handoff](../slice-10/status.md), [partial ceiling review](ceilings-review.md)
and [approved verification extension](verification-budget-review.md) record
the actual outcome. Original verification timed out; the seq-425extension
subsequently passed the full gate on clean candidate `606a99e61` in30m32s.
See [verification receipt](../slice-10/verification-extension-receipt.json).

Standalone proposed Gate2 contracts: [Slice20](../slice-20/plan.md), [Slice30](../slice-30/plan.md), [Slice40](../slice-40/plan.md), [Slice50](../slice-50/plan.md), [Slice60](../slice-60/plan.md), [Slice70](../slice-70/plan.md). Seq-427 requirements are incorporated; feature execution remains subject to its concrete Gate2 contract.

[Final Slice10 handback](slice-10-final-handback.md) records baseline closure and
the now-approved20/30 contracts. Current execution is [Slice40](../slice-40/status.md).
