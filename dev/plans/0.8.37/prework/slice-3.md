---
title: 0.8.37 scoped contract and product-document audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Slice 3 — scoped contract audit

This Standard-profile audit uses the [surface audit](../research/surface-audit.md)
and [CPU audit](../research/cpu-audit.md). No canonical requirements or contracts
were edited. Proposed additions remain drafts in those reports and in this plan.

## Draft needs and requirements

- N37-LONG / R37-LONG: callers can request bounded late-document reranking with
  exact original-byte evidence, without multiplying stored vectors.
- N37-GROUP / R37-GROUP: useful group diversity with typed keys and truthful
  candidate-budget/completeness semantics. Original global guarantee unresolved.
- N37-GRAPH / R37-GRAPH: query-aware ranking of reachable supporting evidence,
  with traversal order unchanged unless explicitly opted into a new contract.
- N37-EVIDENCE / R37-EVIDENCE: compact exact citations with reversible authorized
  revision/span mapping and a true whole-rendered-package budget.
- N37-SCORES / R37-SCORES: real raw logits and declared measured pool statistics
  without extra inference or database-owned abstention.
- N37-CPU / R37-CPU: declare hardware, model, operation boundary and useful
  ingest-to-ready; do not treat writes acknowledged as projections ready.
- N37-THIN / R37-THIN: explicit loaded-query-only versus no-provider/vector input
  semantics, preserving profile identity, mean centering, scope and frozen reads.

## Proposed document CRUD by slice

| Draft change | Owning proposed slice | Contract authority |
| --- | --- | --- |
| Define raw score receipt, availability and population; optional window policy/winner | 20 | `dev/interfaces/contracts/search-filter.md`, language deltas, evidence/wire mirrors |
| Define group-aware bounded options and missing/type/tie/limit semantics; no Exact mode in the recommended scope | 40 | Search contract, governed surface manifests and exact owner-authorized pin delta |
| Define exact package labels as presentation, not capability; preserve resolver | 40 | `dev/interfaces/contracts/graph-evidence.md`, SDK helper docs if sufficient |
| Define ranked retrieval carrier vs ordered traversal | 60 conditional | Graph contract and governing ADR if changed |
| Specify new CPU profile/admission and thin-device trust boundaries | 30/50; ORT pilot only in 60 | Open/config and vector-compatibility ADR successor/amendment |

No new governed engine verb, error class, MCP tool or public default is approved.
Contract options and conformance/pin changes require exact owner authorization.
