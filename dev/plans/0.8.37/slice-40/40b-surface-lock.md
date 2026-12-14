---
title: Slice40B exact surface lock
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B surface lock

Authority is G2-S40B seq-429, narrowed by seq-430. [ADR107](../../../adr/ADR-0.8.37-group-aware-bounded-grouping.md)
owns semantics. The reviewed [continuation lock](40b-continuation-lock.md) and
[binding byte ledger](40b-binding-byte-ledger.md) refine implementation before
that seam's RED work. No extra budget or later-slice authorization follows.

| Surface | Exact additive delta |
| --- | --- |
| Rust values | CollapseOptions, GroupingDiagnostics, GroupingSourceDiagnostics, GroupingStageDiagnostics; non-exhaustive; facade value pin55 to59 |
| Rust request options | Optional collapse on SearchOptions, TextSearchOptions, ProjectedTextSearchOptions, FrozenSearchOptions, SearchExpandOptions and applicable EvidenceSearchRequestV1; expand/GraphArm combinations refuse |
| Rust result | SearchResult.grouping optional; present for successful grouped queries, absent otherwise; evidence result carries the same nested search result |
| Passive Rust comparison | Documented doc-hidden GroupingDiagnostics.same_grouped_sequence(&self,other)->bool; engine-only private witness, serde/Debug/public equality omission; decoded None never compares true |
| Python/TypeScript | Four corresponding public values, optional collapse and grouping on supported existing operations; snake_case/camelCase conventions; no witness/comparator output or public budget knobs |
| Private native transport | Optional closed collapse JSON input and grouping JSON output on existing paths; no new native Engine verb or exported carrier class; at most32KiB collapse transport before serde |
| MCP | Closed snake_case collapse options default max_per_group1; stored canonical request, immutable fixed100 list proof before page shaping, existing CE-control refusals retained |
| Frozen context | No new eligibility-token/schema field; grouping belongs to the individual request; active context reuse may change grouping, continuations may not replace it |
| Counts | No new Engine/core/runtime/recovery/package operation or signed spelling; retain40A's63 canonical operations/105 spellings and content-pin ancestry; core5/runtime2/recovery5 unchanged |
| EARP | Collapse request semantics are SEMANTIC; public grouping diagnostics OBSERVABILITY; closed campaign/config grammar remains unchanged |

CollapseOptions exposes only collapse_by and max_per_group (default1, checked
integer1..100). No mode, Exact enum, selector matrix or resource knobs. Unknown
fields and invalid names/quotas refuse. Source/stage/reason strings remain closed
engine-emitted vocabularies, not new exported enum types. Public diagnostic fields
and null/bool rules are exactly ADR107 section8; witness state is never a new wire
field. Ordinary diagnostic equality is not physical sequence/authority equality.

Supported: ordinary vector/hybrid, direct text/property FTS, active frozen and
active evidence variants. Require include_superseded=false and
include_inactive=false before model/scans; valid_as_of world time remains legal.
Grouping plus GraphArm/search_expand refuses InvalidArgument. Declaration requires
one reachable filterable class; other undeclared/non-filterable classes and
ownerless/missing values are physical singleton groups. No historical corpus
rewrite, body-JSON key decoder, stored-schema change or projection regeneration.
Existing ownerless explanation Storage refusal and evidence unavailability are
preserved, never replaced with invented canonical lifecycle/authority.

Limit is returned ROWS1..100; namespace is scope plus physical class plus exact
tagged scalar, excluding kind. Missing keys never merge. CE admission, frozen
normalization, blended-head/raw-tail order, quotas and positional sidecars follow
ADR107. No global exactness/K-group guarantee follows from exhaustion booleans.
All aliases preserve truthful vector completion while withholding raw/eligible
vector scan counts where specified.

Native, host and MCP conversion use pre-copy admission under the shared16MiB
controlled request envelope. Count the actual full serializer shape, owners and
planned copies; no per-layer budget reset. MCP session state remains1MiB per
entry/16MiB across all buckets, with lifetime-aware shared allocation accounting.
The fixed-list witness and original-ref mint validation grant no authorization.

Before runtime, update exact Python declarations/stubs, TypeScript exports and
native signatures without rolling back40A additions. Preserve strict observed
surface/pin tests and absence encodings; actual code review, route/property tests,
resource receipts and the single bounded full gate are still required. Platform,
quality and publication claims remain outside this lock.
