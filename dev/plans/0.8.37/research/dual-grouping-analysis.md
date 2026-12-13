---
title: 0.8.37 client-selectable bounded and exact grouping analysis
status: SUPERSEDED
target_release: 0.8.37
date: 2026-12-12
---

# Client-selectable bounded and exact grouping

**Release recommendation superseded:** see the
[group-aware bounded proposal](group-aware-bounded-grouping.md). Technical
exactness analysis is retained; dual-mode .37 commitment is withdrawn as an
agent recommendation. No owner scope ruling is inferred from the review.

## Proposal under analysis

The owner proposes offering both bounded grouping and exact global grouping,
selecting one default while allowing per-query client overrides. This note
analyzes that direction; no default, final scoring contract, release deadline,
or implementation commission is inferred from the request to analyze it.

Both modes are technically feasible. The hard part is a sound exact-global
ranking execution/termination contract, not exposing an enum in SDK options.
One shared semantic layer with different planning/stopping policies is preferable
to independent grouping implementations. No schema migration is established as
necessary merely by offering two modes.

## One meaning of grouping

Fix an eligible, searchable record universe at a single database/read-view
snapshot. Apply scope, lifecycle, temporal and source-dependency rules first.
For an explicitly defined scoring profile, a group's score is the maximum
eligible child score; its representative is the deterministic winning child.
Return top-K groups, with at most max_per_group children under a separately
specified ordering. Define missing keys, scalar type identity, ties, group vs
row limit, node/edge domains, and evidence/snippet alignment once for both modes.

Exactness is relative to stored searchable representations and that declared
score/profile. It does not mean perfect semantic relevance or that missing or
pending projections were searched. Any such exclusions must be contractual.

## Two stopping policies

- **Bounded:** server-owned candidate/refill and inference budgets; return the
  best groups found, with explicit guarantee/population/exhaustion information.
- **Exact:** succeed only when the globally best groups and winning children
  are established by complete evaluation or a sound upper-bound proof. Finding
  K distinct keys is not that proof unless input is already globally sorted by
  the same final score and the selected child semantics are satisfied.
- An exact request can still have a deadline/work/memory safety limit. If reached
  before proof, return an explicit incomplete/error outcome. Never silently
  return the bounded answer under an exact success label. No automatic downgrade
  without an explicit caller opt-in contract.
- A bounded execution can incidentally establish global exactness by exhausting
  the eligible domain or satisfying a sound proof; label that result accurately.

Candidate-exact grouping after approximate retrieval is a valid weaker contract,
but must not be sold as exact GLOBAL grouping.

## Actual implementation challenges

1. **Quantized vector candidate exclusion.** `search/vector_arm.rs` calls
   `PackedVectorStore::score_preselected_rowids_filtered` or filtered search
   using finite candidate limits. `packed_vector/mod.rs` builds a Hamming
   shortlist, optionally prunes through SQ8, then computes exact f32 L2 for the
   survivors. Exact survivor distances do not establish global L2 group winners.
   Exact mode needs an exhaustive eligible f32 route or a proven safe bound for
   every excluded row/group. An existing direct f32 scorer is a useful seam,
   not already a complete eligible-global grouped executor.
2. **Hybrid ranking.** `fusion.rs::fuse_records` combines positional ranks from
   vector/text/graph arms. Exact group selection must account for missing arm
   contributions and fixed graph domain/seed rules, not just merge larger pools.
3. **Pool-dependent reranking.** `rerank.rs::blend_ce_norms` normalizes RRF over
   the current top pool, blends with CE scores, and appends out-of-pool records.
   Refilling can change normalized scores for previously seen records. Freeze a
   global reference score/normalization population and CE policy before proving
   termination. Do not silently change rankings of existing ungrouped queries.
4. **Unseen CE scores and winning children.** A record with mediocre first-stage
   score can have the strongest CE score in its group or across groups. Scoring
   only the first child per group is not a global best-child proof. Sound bounds
   may prune some unseen work; worst case can require scoring all eligible
   children. Bounded Best-Window adds up to the declared windows per child.
   Exactness under a profile that globally selects a fixed top-N base-ranking
   head, reranks only that head, then retains a declared tail order is a
   different valid contract from global CE ranking over every eligible child.
   It can cap inference at N if base selection and grouped final order are
   exact. The current reranker appends the tail rather than globally re-sorting
   all numeric score values; define a consistent group score/total order rather
   than assuming its floats alone establish that reference ranking.
5. **Snapshots and shared resources.** Group refill/scoring must preserve one
   snapshot (`search/fusion_stage.rs` already opens an attributed read transaction).
   Long exact reads can occupy readers/model dispatch and hold WAL history.
   Cancellation, deadlines, bounded-memory top-group selection and cleanup need
   explicit design; a timeout at the client must not leave unbounded work running.
6. **Surface and integration parity.** `SearchOptions`, evidence search, Rust,
   Python/TypeScript, mirrors and intentionally exposed MCP controls must agree.
   Bind mode/key/scoring parameters into frozen/continuation request identity.
   The default applies only when grouping is requested; current ungrouped search
   behavior need not change.

## Historical release recommendation — superseded

The prior recommendation to commit to both modes in .37 was premature. The
current recommendation is group-aware bounded candidate selection through the
existing pipeline, with no speculative Exact enum or exhaustive executor in
.37. Any future exact-global proposal requires a concrete unmet use case,
explicit scope and its own feasibility evidence. The technical distinctions
above remain useful to prevent false exactness claims.

## Verification and next design decisions

Use small independent exhaustive oracles, arbitrary duplicate skew, absent and
typed keys, all supported filters/scopes/read views, deterministic ties and
max_per_group. Exact results match the full reference ranking; deadline/failure
never reports exact success. Bounded full-domain evaluation matches exact when
both use the same profile and population. Include real-model CE adversaries,
resource/cancellation and frozen/erasure/evidence regression checks.

For a future exact-global proposal, scoring coverage, CE/Best-Window semantics
and failure/resource policy would require design. They are not prerequisites
to the currently recommended bounded anti-skew .37 feature. H2 remains open.

## Sources and limits

Source inspection at `0fee614bf5d1bcd6df61f917656dee2f6a2d5324` plus independent
read-only design audit; no implementation, model run or performance measurement.
Elasticsearch's [collapse documentation](https://www.elastic.co/docs/reference/elasticsearch/rest-apis/collapse-search-results)
and [rescore documentation](https://www.elastic.co/docs/reference/elasticsearch/rest-apis/rescore-search-results)
likewise distinguish collapse from a finite reranking window; these are design
context, not evidence that FathomDB exact-global behavior is implemented.
