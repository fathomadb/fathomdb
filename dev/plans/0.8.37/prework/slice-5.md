---
title: 0.8.37 verification adequacy audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Slice 5 — scoped verification adequacy

Consulted [quality roadmap](../../../notes/fathomdb-quality-testing-roadmap.md).
Source audit found useful existing batch/cache, graph order/budget, scope/frozen,
snippet and equivalence tests; none establishes the proposed features or numeric
quality/CPU targets. No tests or model/hardware runs were executed this session.

## Draft traceability

| Draft requirement | New acceptance evidence needed | Existing boundary retained |
| --- | --- | --- |
| R37-LONG | Window/pair caps, Unicode original-byte exactness, scorer/cache ties, overlong queries, off-path parity; held-out late evidence | Stored-head span telemetry, model failure and device semantics |
| R37-GROUP | Independent small exhaustive group oracle where completeness asserted, arbitrary skew, typed/missing keys, deterministic winner and truthful exhaustion | Eligibility before grouping, scope/frozen/evidence positional alignment |
| R37-GRAPH | Same-candidate adapter pilot, held-out rank/support/work deltas, explicit traversal vs retrieval | Literal ordered response, seed order, direction/depth, historical evidence |
| R37-EVIDENCE | Label/ref/revision/span round trip, exact UTF-8 extraction, full rendering budget, malicious/duplicate IDs, 0/1/50/51 arity | Frozen/source lifecycle/foreign scope refusal and citation provenance |
| R37-SCORES | Extreme raw logits, real-vs-fallback status, full-pool stats, no extra CE forwards, O1 population, all SDK mirrors | Existing blended ranking and graph cache reuse |
| R37-CPU | Paired current baseline, real useful throughput, 10k full readiness under 300s, p95/RSS, old-store uncached probes | Numeric equivalence and shutdown/deadline behavior |
| R37-THIN | Supported-vector reference parity, invalid/mismatch refusals, mean centering, no queued projection inference | Frozen reads, scope, source eligibility, no-network feature-off behavior |

TDD: stage or commit each failing behavior test before implementation. Real DB
fixtures; property tests for grouping/span/round-trip invariants; no generated
oracles or modified gold to manufacture a pass. Pilot labels and held-out splits
are fixed before treatment selection. Report unsupported/model-absent cells as
unexercised, never passed. Retrieval quality and answer attribution are separate.

## Proportional checks

Planning: Markdown gate, release-state views and release lookup/preflight.
Implementation: fast lint/typecheck and affected crate/SDK tests in latency order,
plus surface parity, exact approved pins and generated docs as needed. Standard
full gate and cross-OS CI run on final candidate; affected Full slices add their
matrix. No code/test/script changes in this planning diff justify a full gate.

## Roadmap application

Apply behavior/boundary/property tests, reference comparisons, replayable seeds,
and latency-sensitive optimization tests. Defer whole-workspace coverage quotas,
new fault frameworks and unrelated storage/recovery sweeps. Fresh .36 profiling
and caller-policy-separated evaluation revise the historical risk assessment.
