---
title: 0.8.37 architecture alignment audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Slice 4 — scoped architecture alignment

Read-only specialist sources: [retrieval](../research/retrieval-audit.md),
[surfaces](../research/surface-audit.md), [CPU](../research/cpu-audit.md).

## Proposed design

Use one per-query score receipt/cache keyed by full record identity and scoring
policy: actual raw logit, normalized score, measured/fallback status, optional
winning original-byte span. O8 owns this substrate; O1 extends it. Query-level
pool stats precede final-K truncation; cached seed/final passes count once.
Candidate-max and window populations are distinct. Disabled paths retain current
ranking and cost behavior. Never replace stored-vector `scored_bytes` semantics.

The revised [group-aware bounded proposal](../research/group-aware-bounded-grouping.md)
protects diversity at each relevant per-arm/fusion/CE cap. Final output quotas
are distinct from internal child candidate allowances. Grouping requires
candidate collection before lossy truncation, explicit
server budgets, deterministic typed keys and exhaustion. Exact global group
ranking is a separate algorithmic contract; it does not follow from post-filtering.

Package already-authorized evidence through a helper/recipe when possible;
maintain opaque resolver identity and non-disclosing refusals. Do not add engine
synthesis or answer verification. Graph improvements begin with an adapter pilot
and reuse the existing graph arm if engine changes are justified.

Candle tuning preserves the pinned production identity. ORT int8 is a separately
identified, owner-approved profile if promoted; production does not accept
arbitrary caller providers. New no-provider dense queries invalidate the current
reason for skipping numeric probes: define validation/trust explicitly before
coding. A supplied identity string does not attest computation provenance.

## Preconditions and complexity controls

- No schema change is currently necessary for core retrieval work.
- Select Standard. Reassess Full for ORT native distribution, CUDA/ABI changes,
  or security/admission redesign; do not silently carry these under Standard.
- Retain supported provider, old-store numeric probes, read eligibility, frozen
  snapshots, erasure, scope and deterministic traversal regression oracles.
- Scope excludes fixed-window vector overflow, Path B, WAL/replication work,
  calibrated engine abstention and broad observability/filter grammar work.
