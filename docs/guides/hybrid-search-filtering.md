# Hybrid search: RRF ranking + metadata filtering

`engine.search` runs **hybrid retrieval** — a vector (semantic) branch and a
text (FTS5) branch — and fuses the two into one ranked list. As of 0.8.0 the
fusion is **Reciprocal Rank Fusion (RRF)**, and `search` accepts an optional
**metadata filter**.

## RRF ranking (a documented behavior-compat event)

Each branch produces its own ranked list. RRF scores every result by the sum of
`w / (30 + rank)` over the branches that surfaced it, where rank is 1-based
within a branch and the weight `w` is 3 for the text branch and 1 for the vector
and graph branches:

```text
score(record) = Σ_branch  w_branch / (30 + rank_branch(record))
```

Each branch credits a stored record version once, at its first original
positional rank. Repeated occurrences do not renumber later candidates.
Canonical node and edge versions and ownerless FTS rows have separate internal
ownership keys; equal bodies or equal public IDs do not collapse distinct
records. Representative fields and provenance follow vector, then text, then
graph input preference. See [stored versions and public IDs](structured-search-hits.md#stored-versions-and-public-ids).

The vector branch always fuses at least its ten nearest surviving rows, so a
search with a limit below 10 ranks as the first results of a limit-10 search,
scores included (with no rerank and no graph arm). Limits of 10 and above are
unchanged.

A record that **both** branches rank highly accumulates two terms, so agreement
pushes it to the top — which is the whole point of hybrid retrieval. RRF fuses
the *ordinal rank* each branch assigns, never the raw `vec_distance_l2` / `bm25()`
scores (those live on different, non-comparable scales). The fused value lands in
`SearchHit.score` (higher = more relevant); results are sorted by it, with a
vector-first tiebreak.

> **Behavior-compat note.** This RRF ordering is the deliberate, documented
> ranking change shipped in 0.8.0. Earlier releases returned a scoreless
> union-dedup (vector hits, then text hits). That ordering is **not** retained —
> there is no compatibility knob. If you pinned exact result ordering from a
> pre-0.8.0 release, re-baseline against RRF.

## Filtering by metadata

Pass a closed `SearchFilter` to constrain results. Every field is optional; an
omitted (or all-empty) filter is the unfiltered path.

| Field                                      | Constrains                                                                   |
| ------------------------------------------ | ---------------------------------------------------------------------------- |
| `source_type`                              | the partition `source_type` (derived from `kind`)                            |
| `kind`                                     | the record `kind`                                                            |
| `created_after`                            | inclusive projection time >= bound (unix seconds)                            |
| `status`                                   | the `status` metadata column (see the caveat below)                          |
| `attributes`                               | ordered AND equality over `filterable` projections                           |
| `property_predicates` / `propertyPredicates` | closed inline `PropertyPredicate` filters (`eq`, `ne`, `lt`, `lte`, `gt`, `gte`, plus `0.8.39` `F3` homogeneous scalar `in` `1..=64` and bounded `and` / `or` groups `1..=8`) over materialized properties |

The filter prunes the vector branch inside the single phase-1 KNN statement and
constrains the text branch by the same metadata. On the optimized node-only
hybrid path, matching node rows pass visibility and eligibility before the
candidate cap and ranking; unrelated ineligible rows do not consume that cap.
This optimization preserves actual record provenance and original fusion ranks.
Other query shapes retain their applicable fallback routes.

> **`status` caveat.** `status` is wired end-to-end against the Path A vector
> `status` column and ships an **empty-string sentinel only** — there is no
> real population source yet. A `status="open"`-style filter therefore prunes
> every row until a later release populates it.

`attributes` is available across the three SDKs for declared `filterable`
projections. It takes ordered `(projection_name, canonical_text)` equality
predicates, ANDs every predicate, and treats projected string `"1"` and number
`1` as the same canonical text. For example, Python uses
`SearchFilter(attributes=(("priority", "1"),))`; TypeScript uses
`{ attributes: [["priority", "1"]] }`.

In frozen evidence resolution (`search_with_evidence`, `resolve_evidence`,
`resolve_evidence_many`, and frozen graph evidence), `property_predicates` /
`propertyPredicates` is artifact-scoped (like `kind` and `source_type`) so
canonical source nodes do not need to duplicate derived-artifact properties,
whereas access-bearing `attributes`, lifecycle, and `ScopePolicy` remain
strictly enforced on both artifacts and canonical sources. See
[Frozen evidence](frozen-evidence.md#evidence-eligibility-and-grapharm-source-identity).

### Python

```python
from fathomdb import Engine, SearchFilter

engine = Engine.open("memory.sqlite")
engine.write([{"kind": "note", "body": "alpha retrieval document",
               "source_id": "guide-hybrid"}])
engine.write([{"kind": "doc", "body": "delta retrieval and ranking notes",
               "source_id": "guide-hybrid"}])
engine.drain(timeout_s=30)

# RRF-ranked, unfiltered.
hits = engine.search("retrieval").results

# Only `note` records.
notes = engine.search("retrieval", SearchFilter(kind="note")).results
```

### TypeScript

```ts
import { Engine } from "fathomdb";

const engine = await Engine.open("memory.sqlite");
await engine.write([
  { kind: "note", body: "alpha retrieval document", sourceId: "guide-hybrid" },
]);
await engine.write([
  { kind: "doc", body: "delta retrieval and ranking notes", sourceId: "guide-hybrid" },
]);
await engine.drain(30_000);

// RRF-ranked, unfiltered.
const hits = (await engine.search("retrieval")).results;

// Only `note` records.
const notes = (await engine.search("retrieval", { kind: "note" })).results;
```

## Direct body FTS with a filter

Direct body FTS uses the same optional `SearchFilter` without embedding, dense
retrieval, CE reranking or graph expansion:

```python
notes = engine.search_text_only("retrieval", filter=SearchFilter(kind="note"))
```

```ts
const notes = await engine.searchTextOnly("retrieval", {
  filter: { kind: "note" },
  limit: 10,
});
```

Rust SDK uses `let mut o = TextSearchOptions::default(); o.filter = Some(filter);` (because `TextSearchOptions` is `#[non_exhaustive]`).
Predicates are applied inside the node/edge body-FTS selection before fixed
candidate caps, deduplication, ranking and final limit. For the same immutable
selection, query, filter and effective validity time, smaller accepted limits
return the ordered prefix of larger ones. This is not a general hybrid-search
prefix guarantee.

Kind and source-type predicates, and available node-scoped declared attributes,
work on provider-free stores. Status/time predicates require existing vector
metadata, even for lexical retrieval. Projected status is `""`; a nonempty value
has no population source. `created_after` / `createdAfter` is the inclusive
projection timestamp, not a creation field in caller JSON. Missing metadata
does not match. A nonempty node-attribute filter excludes edge hits.

Search accepts independent `include_superseded` / `include_inactive` flags
(`includeSuperseded` / `includeInactive` in TypeScript). Validity, dependency and
mandatory edge-expiry restrictions still apply. Historical attributes use the
canonical row for that view; incomplete historical dense coverage uses lexical
fallback. A widened view does not weaken frozen-read authority.

## Group-aware bounded search (`collapse` / `grouped_v1`, 0.8.37)

To cap hits per property group (such as per document or thread) without
post-filtering an exhausted top-K list, pass opt-in `collapse`
(`CollapseOptions(collapse_by="doc_id", max_per_group=2)` in Python,
`{ collapseBy: "doc_id", maxPerGroup: 2 }` in TypeScript,
`CollapseOptions::new("doc_id")?.with_max_per_group(2)?` in Rust;
`max_per_group` is `1..=100`, default `1`). Grouping keys are evaluated from
`canonical_property_values` over active lifecycle rows only.

- Supported routes: `search`, `search_frozen`, `search_text_only`,
  `search_projected_text`, `search_with_evidence`, and MCP `search`.
- Refused fail-closed (`InvalidArgumentError`): combining `collapse` with
  `use_graph_arm`, `search_expand` / `search_expand_frozen`,
  `include_superseded`, or `include_inactive`.
- Grouped responses populate `SearchResult.grouping` (`policy_id = "grouped_v1"`,
  per-source `domain_complete` / `stop_reason`, and aggregate
  `source_domains_complete`; internal vector scan counts stay `null`/`None`)
  and route-qualify `QueryTrace.dropped_edge_hits` (`0` post-admission
  collector rejections under `grouped_v1`).

## Compatible precomputed query vectors (`query_vector`, 0.8.37)

On provider-free opens (`use_default_embedder=False` / `EmbedderChoice::None`),
callers can run dense and hybrid search against compatible default-cohort
stores (`profile="default"`, `"fathomdb-bge-small-en-v1.5"`,
`"5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"`, `dimension=384`,
`representation="uncentered_normalized_f32"`) by passing `query_vector` /
`queryVector` (`QueryVectorInput`) on `search`, `search_frozen`,
`search_with_evidence`, or MCP `search`:

- Input vectors must be finite `384`-d values without `f64 -> f32` overflow and
  with `float64` L2 norm within `1.0 ± 1e-4` (`-0.0` canonicalizes to `+0.0`;
  FathomDB never silently renormalizes or subtracts `mean_vec` at the input
  boundary).
- Composes with `collapse`, leaves stored profiles and projection backlogs
  unmutated, and fails closed on lexical routes (`search_text_only`,
  `search_projected_text`, MCP `mode="text"`), `search_expand*`, and
  non-default cohorts. Profile identity fields check compatibility only (not
  cryptographic provenance).

## Recency reweight (off by default)

A `write_cursor`-derived recency reweight can nudge more-recent records up after
fusion. It is gated behind a dedicated, off-by-default flag and is conservative
(it breaks near-ties, never overriding a clear RRF signal). It is not yet exposed
on the SDK surface.

## See also

- [Configuration and Behavior Reference](../reference/config.md#configuration-and-behavior-reference) — `VectorRetentionMode`, `include_superseded`, `CollapseOptions`, and `ActivateStagedSource` behavioral rules
- [Graph retrieval and bounded expansion](graph-retrieval.md)
- [Working with structured search hits](structured-search-hits.md)
- [Python API](../reference/python-api.md) · [TypeScript API](../reference/typescript-api.md)
