---
title: Slice 40B independent pre-RED policy review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

> Historical review of483b64c89. Owner seq-430 supersedes its all-class,
> vector-status-redaction and historical-decoder/corpus requirements.
> Current execution follows the amended ADR107/40B contract and amendment review.

# Slice40B pre-RED normative-policy review

**APPROVE after the single FIX1 — no remaining P0, P1 or P2 findings.**

Independent read-only review of `/tmp/fathomdb-s40b-policy-lock.md`, approved40B
contract and current coordinator source. No runtime/RED edits, builds, tests,
models or repository writes by this reviewer.

Final review includes the actual proposed
`dev/adr/ADR-0.8.37-group-aware-bounded-grouping.md`, pending index107 and
approved graph-boundary correction in the40B contract. The initial findings
below are retained as review history; both are resolved by the normative ADR,
not left as implementation alternatives. No runtime or RED code has changed.

## FIX1 resolution and final scope

- ADR sections2/3 choose borrowed streaming serde and a same-main-snapshot
  streaming private-SQLite historical corpus/membership design. There are no
  grouped-path unbounded Rust eligible/baseline sets, relaxed body Vec, full
  Value/Map or registry clone. Full authorized BM25 statistics are preserved;
  excluded SQLite allocations are transparent, not claimed bounded by Rust caps.
- The chosen decoder guards serde scratch before allocation, preserves exact
  Number parsing, recursion policy, nested object source segments, duplicate
  ancestors and final-map last-wins semantics. Constant-state validation/replay
  handles noncanonical properties without an unlimited seen-key map. Freeform
  invalid/non-object body absence remains distinct from corrupt canonical
  properties Storage; edge authority is inline properties only. Selected keys,
  names/paths and parser buffers have explicit allocations/refusals.
- Section11 supplies one1024-slot fixed arena (at most256bytes per descriptor),
  shared bounded key ownership, move-only16MiB text/staging accounting and a
  concrete simultaneous scratch ledger. Its corrected rows total65536bytes,
  including12288bytes margin. Source/text/fusion/CE ownership, duplicate handles,
  losing-body release and MCP handoff are counted. Ordinary fixed call frames
  and existing SQLite/chunk/model allocations are not falsely represented as
  instrumented variable buffers or process RSS.
- Zero-depth CE explicitly bypasses admission/permutation/reservation and the
  unused pool_n160 cap. Positive-depth one-shot CE and actual-blend fallback
  semantics remain unchanged. No new scoring or RRF constants are introduced.
- Section8 now uniformly redacts vector eligible/traversal status and Hamming
  considered/pruned values. Vector-active aggregate pruning/domain values are
  unknown, and legacy explain/trace/MCP aliases receive the same rule. Exact
  counters/status remain internal. Redaction is not conditional on private EOF
  or budget events. ExampleD correctly labels its false completeness as INTERNAL.
- Exact additive public delta is four facade/SDK structs (55→59), including
  CollapseOptions and three diagnostic carriers.40B adds no operation/core/
  runtime/recovery verb;40A's two independent package operations are not counted
  twice. Current strict wire fields, reusable frozen eligibility, explicit graph
  refusal and absent-collapse bypass remain. Matching registry/stub/pin/EARP
  deltas remain exact additions, with no closed campaign-config admission.

The public redaction, chosen private seams and concrete lifetime accounting
resolve the review's material architecture/privacy findings. They are design
requirements that implementation must prove, not measured code/allocator claims.
Accepted-lock registration may proceed under seq429's existing engineering
checkpoint, then human-derived RED/reference/runtime work within approved scope.
No new owner architectural ruling, benchmark, model, global ranking guarantee,
quality/default promotion or publication authority is inferred.

## Resolved initial P2 — bounded-history/ownership design seams

The survivor rule, metrics and examples define a useful deterministic policy,
but risks1/6/7 still leave hard approved-envelope requirements as alternatives
or future proofs. This is the checkpoint that must choose those seams before
RED expectations or runtime edits.

Required bounded fix (paper design, not implementation code):

- Prescribe a grouped-only streaming historical projected corpus builder.
  `search/projected_text.rs:232-316` currently owns eligible/baseline HashSets
  and a relaxed-row Vec of bodies/PropertyMaps. Replace those grouped-path Rust
  sets with private-SQLite membership/deduplication tables and stream same-main-
  snapshot row borrows into the existing corpus. Preserve the complete authorized
  BM25 corpus/statistics. Explicitly account each new Rust row/scalar/staging
  buffer; keep excluded private-SQLite allocations transparent and do not imply
  a process-RSS bound. No capped corpus that silently changes BM25 semantics.
- Choose the bounded historical scalar extraction and owner-specific rules.
  `projection_registry.rs:1315-1374` supports nested StoredProjection.source
  object segments, properties precedence, scalar tags and serde body-map
  last-duplicate-key semantics. A simple top-level json_each key lookup does
  not implement all of that. `parse_body_json_object` treats invalid/non-object
  freeform bodies as absent body-derived keys; corrupt stored properties instead
  fail through `properties.rs:287-311`. Edge reconstruction at
  `projection_registry.rs:3334-3353` reads inline edge properties, not node-body
  fallback. State the concrete bounded projection/decoder, quoted/nested-key and
  numeric/duplicate handling, and refusal at a scratch/decode bound rather than
  allocating a whole JSON tree or turning corruption into missing. Include
  hand-derived counterexamples before RED.
- Supply a small concrete arena/scratch lifetime ledger: live descriptor slots,
  shared key entries/bytes, stage index arrays, contribution slots, incoming
  key/scalar buffer, hydration/result/presentation copies and MCP handoff. Show
  why simultaneous new transient buffers fit64KiB and owned text fits16MiB;
  an assertion that all arrays fit is not yet that proof. Transfer ownership
  rather than cloning the generic fusion/rerank Vec bodies.
- Explicitly bypass CE admission/permutation/reservation when rerank_depth=0;
  an unused large pool_n must not become a160-candidate CE-budget refusal.
  Preserve the existing invalid windows+zero-depth refusal and the stated
  unavailable-versus-actually-blended fallback branches.

These are private implementation-design closures within approved scope; no new
schema, engine verb, corpus reduction or API expansion is required. An actual
failure to find a compliant seam is a design stop, not permission to weaken
historical/edge support after the lock is marked complete.

## Resolved initial P2 — public vector counter reconstruction

On a vector observation-budget stop, public stop_reason plus the published
100000-slot cap establishes the charged physical-slot count. Public
eligible_observations then reveals the supposedly internal ineligible/tombstoned
count by subtraction. vector_hamming considered or pruned+retained can recreate
the same eligible count even if the source field alone is hidden. Scope-chunk
partitioning avoids cross-scope chunk mixing but does not make this consistent
with the policy's explicit private-counter promise.

Required change: choose a coherent public redacted/unknown counter and traversal
status policy before RED. Exact charged/eligible vector work can remain in
internal receipts. Apply the rule transitively to stage counters, aggregate
flags and aliases so another field cannot reconstruct a prohibited count. Do
not silently label reconstructible counters private. The diagnostic surface is
still proposed, so a smaller truthful surface is preferable to an undocumented
privacy exception.

## Explicit disposition of the eight listed risks

| Risk | Disposition |
| --- | --- |
| 1 historical corpus whole Vec/sets | Resolved: chosen same-snapshot streaming/private-SQLite membership and full-corpus design |
| 2 chunk/slot ordering and route-prefix differences | Resolved by explicit chunk_id/slot order versus rowid preselection order; layout/prefix dependence is disclosed |
| 3 SQLite BM25/sort cost | Correctly remains outside logical row/scratch counters; no hard grouped CPU/RSS/SLO claim |
| 4 mixed node/edge declarations | Resolved by same-snapshot strict declaration packet and eligibility-before-key errors |
| 5 text-arm topology | Resolved: node+edge merge into one text arm; projected property is separate; unchanged RRF weights |
| 6 owned Vec/nonprefix CE adaptation | Resolved: fixed arena/move-only text, concrete lifetime ledger, zero-depth bypass |
| 7 historical typed extraction | Resolved: chosen bounded borrowed serde, guarded scratch, owner/path/type/final-duplicate/corruption rules |
| 8 checkpoint discipline | All design findings resolved; registration/signoff may complete before RED/reference/runtime edits |

The online child-layer admission/eviction examples A-H, stage metric directions,
compact arm ranks, cross-child RRF prohibition, one-shot CE normalization and
head-before-tail output are otherwise coherent. MCP correctly distinguishes the
existing per-(store,scope)256-handle LRU from the new session-wide16MiB grouped
state bound, and fixed-list replay retains scope/epoch/erasure checks. Absent
collapse bypasses new machinery. No Exact/global-best/K-group, quality/default,
later-slice or publication authority follows from this design.
