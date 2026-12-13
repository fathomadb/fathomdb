---
title: 0.8.37 group-aware bounded grouping proposal
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# Group-aware bounded grouping for 0.8.37

## Revised recommendation

The supplied review correctly separates algorithmic feasibility from product
scope. Earlier dual-mode analysis remains technically useful, but its release
recommendation committed too early to exact-global behavior without evidence
that group-aware bounded retrieval is insufficient. Supersede that recommendation:
**propose bounded grouping in 0.8.37 with anti-skew candidate selection before
CE; reserve exact-global design for a documented unmet use case.**

This is an agent recommendation revised from review evidence, not an owner H2
ruling. It does not commission implementation, select APIs, alter the original
scope by approval, or authorize moving exact work into a different release.

Do not require grouped search to establish a stronger global ranking guarantee
than the ordinary finite-arm, quantized-shortlist, pool-reranked search contract.
Do not expose an unused Exact mode or a profile matrix in this release merely
to reserve a future capability.

## Mechanism and shared semantics

The Path A scanner already visits eligible binary-vector slots and can access
packed filterable property values in `_fathomdb_vector_chunk_attrs`. Extend its
candidate collector to enforce group diversity **before** the global shortlist
loses all but one parent. Bound the total retained candidate count and group-key
state. Reuse existing eligibility, f32 rescoring, fusion and CE mechanisms.

For an A-heavy corpus with B and C ranked below the first ungrouped candidate
cap, an anti-skew collector can retain B/C while dropping additional A children
within the same scan. This fixes a concrete starvation mechanism; it does not
prove the best K groups under full-precision or cross-encoder scoring.

Apply diversity at each relevant early cap: vector including relational
preselection, node/edge/property FTS where supported, graph candidates, and the
fused CE pool. A vector-only change cannot recover groups already dropped in
another arm. Preserve full record identity through fusion; do not sum scores
from different children and attribute that invented score to one winner.

Select the group-diverse CE pool once, finalize its normalization population,
score it, then choose representatives and truncate output. Avoid repeatedly
changing min/max normalization as additional batches arrive. The unreranked tail
and CE-scored head need an explicit grouped ordering contract; raw numbers on
those two existing scales cannot simply be compared as if calibrated together.

One shared grouping contract covers typed/missing keys, namespace across scopes
and kinds, deterministic ties, group-vs-row limit, eligible best-child semantics
within the examined pool, max_per_group, and evidence/snippet positional mapping.
Eligibility must precede per-group quotas so an ineligible child never consumes
a slot. A group representative remains approximate with respect to records
never scored by later phases.

## Caveats to the supplied review

1. **Constant pass count is not constant-time search.** One pass remains
   proportional to eligible rows, vector dimension, key decoding and heap work.
   No matched latency measurements have run. Budget retained candidates, CE
   pairs/windows, keys/bytes and cancellation as well as scan count.
2. **Per-group caps alone do not bound memory.** A map of m candidates for every
   encountered group grows with total groups. Cap the global collector and keep
   its group bookkeeping and any lazy-heap stale entries bounded too.
3. **Candidate quota is not necessarily final max_per_group.** Returning one
   child does not imply retaining/scoring only one child. The best Hamming child
   can differ from the best f32 or CE child. An internal candidate allowance can
   exceed the returned allowance while respecting the total work budget.
4. **No added refill transaction is plausible; no WAL pinning is not.** Existing
   search already uses a snapshot. Additional collector/key lookup work can
   lengthen it. Preserve snapshot, cancellation and erasure behavior; measure
   latency/RSS/WAL effects rather than promising none.
5. **Public APIs are governed, not literally permanent pre-1.0.** Repository
   policy permits deliberate documented breaking changes without compatibility
   shims. Avoiding speculative modes reduces current maintenance and user
   confusion, even though permanent compatibility is not the actual rule.
6. **Truthful counters need defined populations.** Specify candidate slots read,
   eligible candidates considered, retained rows/groups and CE pairs separately
   where needed. An `exhausted` flag must say which budget/domain was exhausted;
   even a complete binary scan does not establish global f32/CE completeness.
7. **Wire forward compatibility is deliberate, not free.** An extensible Rust
   options struct can support later additions; strict Python/TS/MCP schemas and
   frozen/continuation request bindings still require intentional versioned
   updates. Do not accept a fictitious Exact field today or promise old strict
   decoders accept arbitrary future fields.

## Bounded public proposal

Use one optional collapse/grouping configuration, with a declared filterable key
and max_per_group. There is no need for a one-variant mode enum. Keep implementation
extensible for later strategies without publishing a speculative choice.

State that results are group-aware bounded retrieval with preserved eligibility
and explicit selection-budget information. Do not claim exact global top-K,
exhaustive total group counts, best CE child across all records, or guaranteed
K groups where finite upstream work can still omit eligible groups. Define
whether group count shortfall reflects known domain exhaustion or bounded work
without disclosing inaccessible scope data. Final field names await design.

## Validation before scope confidence changes

- Real-DB adversarial skew: 1/10/1000+ children in A with B/C past old caps;
  require coverage improvement where the tested route actually examines B/C.
- Hamming-vs-f32 and f32-vs-CE winner disagreement; test multiple retained children
  per group separately from final max_per_group.
- Many distinct groups and long keys: bound collector/key/stale-entry memory;
  report p50/p95/RSS and model-pair cost on matched .36 controls.
- Node/edge/property lexical, vector direct/preselected, hybrid/CE, graph where
  claimed; preserve record-based RRF identity, deterministic order and quotas.
- Typed/missing values, scopes, temporal/lifecycle/dependency eligibility,
  frozen/evidence alignment, cancellation and ungrouped no-change behavior.
- Small independent reference oracles verify the bounded policy's stated
  selection/ranking contract; they do not transform it into global exactness.

Existing forecast ranges are unchanged. The stronger anti-skew mechanism is a
better hypothesis, not measured evidence for promoting grouping from Tier 2.
Shared candidate-selection prep may move earlier when needed by grouped O1/CE
integration, consistent with dependency-first ordering at seq-418.

## Scope and planning weight

The 13-row ladder was a provisional decomposition, not 13 approved implementation
slices. Consolidate shared score/window work and grouping/evidence integration
when the approved scope is converted into executable plans. Do not commission
an exhaustive executor, generic mode framework or standalone compatibility matrix
as a prerequisite to this bounded feature.

The rejected dual-mode recommendation remains as superseded analysis for its
exactness caveats. H2 now presents the bounded anti-skew proposal against the
costlier dual-mode alternative; owner priority ruling seq-418 is unchanged.

## Evidence

Source snapshot `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`:
`packed_vector/mod.rs::scan_validated_chunk_filtered`,
`PackedVectorStore::search_filtered_with_explain`,
`PackedVectorStore::score_preselected_rowids_filtered`,
`search/fusion_stage.rs::read_search_in_tx` (transaction and assembly),
`fusion.rs::fuse_records`, and `rerank.rs::blend_ce_norms`.
`dev/interfaces/contracts/search-filter.md` owns current bounded search and
eligibility contracts. `AGENTS.md` and
`dev/adr/ADR-0.6.0-no-shims-policy.md` bound pre-1.0 compatibility assertions.
No product edits, model runs, tests or performance pilots were performed.
