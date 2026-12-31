---
title: Search, Filtering, Read Namespace & Context Contract
date: 2026-12-31
target_release: 0.8.40
desc: Cross-language contract for search, search_text_only, Filter/Predicate (including F3 in and bounded AND/OR), read.* (including read.catalog), ReadView, ActiveOnly SoftFallback, CollapseOptions, limits, snippets, stop words, pack_context, stored-head coverage, and hints
blast_radius: fathomdb-query; fathomdb-engine; fathomdb-sdk; fathomdb-py; fathomdb-napi; fathomdb-mcp
status: locked
---

# Search, Filtering, Read Namespace & Context Contract

Cross-language contract for `engine.search`, `engine.search_text_only`,
`engine.embed`, `read.{get,get_many,list,collection,mutations,canonical_page,operational_state,operational_state_page,operational_collections,operational_collection,crossed_boundary_since,catalog}`,
and stateless helpers (`rerank`, `pack_context`, `encode_round_body`,
`decode_round_body`, `context_item_from_hit`, `snippet_for`, `search_hints`).
Design authority: [`retrieval.md`](../../design/retrieval.md),
[`rust-vec-path-a-design.md`](../../design/rust-vec-path-a-design.md),
[`ADR-0.8.39 #111`](../../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md),
and [`ADR-0.8.39 #112`](../../adr/ADR-0.8.39-governed-read-catalog.md).

## 1. Ranked search & result limits

- **Result cardinality:** Every ranked search (`search`, `search_text_only`,
  `search_projected_text`, and `graph.search_expand.search_limit`) defaults to
  **`10`** and accepts **`1..=100`**. `0`, negative values, and `> 100` fail with
  `InvalidArgument` (never silently clamped).
- **Eligibility-before-truncation:** Lifecycle, `ReadView` valid-time,
  `ScopePolicy`, `SearchFilter` (`kind`, `source_type`, `status`,
  `created_after`, `attributes`, `property_predicates`), and dependency-closure
  eligibility apply **before** candidate caps, deduplication, ranking, and
  truncation.
- **Hybrid `search`:** Fuses lexical (`Text` / `TextEdge`), dense (`Vector` via
  2-phase binary shortlist + exact f32 rerank), and optional `GraphArm` via
  weighted RRF (deterministic vector-first tiebreak + cursor order; no public
  `fusion_mode` knob). Optional bounded cross-encoder reranking (`rerank_depth`,
  `alpha`, `pool_n`), recency, and importance/confidence reweights are
  default-off.
- **Direct `search_text_only`:** Runs pure FTS5 over node and edge bodies (zero
  embedder/vector/CE/graph work). Collects up to 100 post-filter node-body
  candidates plus edge-body candidates; preserves **ordered-prefix stability**
  as `limit` increases for identical selection, query, filter, and explicit
  `valid_as_of`. Row decode failures propagate `StorageError` (never partial
  results).
- **Query compilation & stop words:** Caller text compiles through
  `fathomdb-query` safe grammar (never raw SQL/FTS5). Open-time
  `query_stop_words` match exact tokens before stemming.

## 2. `SearchFilter`, unified `Filter` & `ReadView`

- **`SearchFilter`:** Closed fields `kind`, `source_type`, `status`,
  `created_after` (inclusive epoch seconds against stored projection creation
  time), `attributes: [(ProjectionName, CanonicalText)]` (AND of existential
  equality predicates on `Filterable` node projections; non-empty `attributes`
  excludes edge hits), and `property_predicates` (closed `F3` typed
  inline-property predicates: scalar comparisons `eq | ne | lt | lte | gt | gte`,
  non-empty homogeneous `in` membership, and bounded `and`/`or` groups; §9).
- **Unified `Filter` / `Predicate`:** Closed six-variant grammar (`SourceType`,
  `Kind`, `CreatedAfter`, `Status`, `Json`, `Property(PropertyPredicate)`)
  across Rust, Python (`fathomdb.filter.Property`), and TypeScript
  (`{ term: "property", predicate }`). Lowered via `Filter::to_search_filter()`
  when passed to search (and `from_search_filter` / `searchFilterToFilter` in
  reverse, preserving `property_predicates`); converting a `SearchFilter`
  carrying `attributes` to `Filter` or lowering an unsupported `Json` term
  fails with `InvalidFilter`. Under default active `ReadView`, `read.list` and
  `read.canonical_page` drive selective `property_predicates` (`eq`, `in`, and
  ranges — using `driver_is_eq = false` on `canonical_page` for `in`) directly
  from the `canonical_property_values_{text,num,bool}_idx` covering indexes
  rather than scanning `canonical_nodes`.
- **`ReadView`:** Carries `valid_as_of` (optional epoch seconds; default now),
  `include_superseded` (default `false`), `include_inactive` (default `false`),
  and `include_out_of_window` (default `false`). Independent flags widen only
  their own predicate and never bypass mandatory edge expiry or source-closure
  barriers. Default `ReadView` is strict active/valid/current (and scans Path A
  chunks via Schema `42` `WHERE active_head_count > 0`). On stores persisted
  with `VectorRetentionMode::ActiveOnly`, standard hybrid search with
  `include_superseded = true` returns **`SoftFallback { branch: Vector }`**
  (degrading to lexical search rather than silently returning empty dense hits;
  [`open-config.md` §7](open-config.md#7-configuration--behavior-reference-settings---behavior)).

## 3. `SearchResult`, explanations, degradations & hints

- **`SearchHit`:** Carries `id` (public `IdSpace`: `l:<logical_id>`, `h:<hash>`,
  `p:<n>` — distinct from internal `write_cursor`), `kind`, `body`, `score`,
  `branch` (`SoftFallbackBranch`: `Vector | Text | TextEdge | GraphArm`),
  optional `source_id`, `ce_score`, and `properties`. (Match-centred `SnippetV1`
  output is computed via `snippet_for` / MCP `search` rather than stored as
  fields on SDK `SearchHit`.)
- **Soft fallback & degradations:** `soft_fallback` reports non-essential
  `Vector` or `Text` branch omission. `degradations: Vec<ArmDegradation>`
  reports closed `DegradationReason` values (`embedder_absent`,
  `embedder_timeout`, `embedder_overloaded`).
- **Opt-in `Explanation`:** Finalized once with non-empty `correlation_id`,
  `QueryTrace`, and `PerHitExplain` (including additive `vector_cosine: Option<f64>`
  clamped to `[-1.0, 1.0]` when `vector_rank.is_some()`, `None` otherwise; never
  evaluated when `explain = false`; preserves L2 ordering).
- **Match-centred snippets (`EP-17`):** Opt-in snippet selection (`max_bytes`,
  single window, head prefix, `snippet_anchor` in `whole | match | start`,
  `snippet_cut`, UTF-8 byte `highlights`, optional `scored_bytes`).
- **Search hints (`SearchHints` / `ADR-0.8.29`):** Closed-enum advisory hints
  (`action: search | none`, `reason: degraded | no_results | more_results`,
  optional `mode`, `limit`, `arm`, `cause`), never carrying record content.

## 4. `read.*` namespace & stored-head coverage

- **Point & list reads:** `read.get`, `read.get_many` (zero-schema-change
  `UNION ALL` when `include_superseded = true`), `read.list`,
  `read.crossed_boundary_since`. All enforce `ReadView` and `ScopePolicy`.
- **Operational reads:** `read.collection`, `read.mutations`,
  `read.operational_state`, `read.operational_collections`,
  `read.operational_collection` (introspecting registered collections).
- **Frozen pagination:** `read.canonical_page` and `read.operational_state_page`
  take `PageRequestV1 { schemaVersion: 1, limit, cursor? }` and return
  `PageV1<T>` with opaque HMAC-authenticated cursors (`<= 2 KiB`, `FDB_PAGE`).
- **Store introspection (`0.8.39`):** `read.catalog(engine)` returns a bounded,
  snapshot-consistent, `D01` `ScopePolicy`-nondisclosing `CatalogV1` overview
  on one `DEFERRED` reader transaction (`open_readonly`-compatible; §10).
- **Stored mapped-head coverage (`0.8.29`):** Reports exact stored UTF-8 head
  coverage across mapped vector rows (`records`, `known_records`,
  `unknown_records`, `truncated_known_records`, `known_body_bytes`,
  `unrepresented_known_bytes`, `unattributed_heads`, exact unreduced rational
  shares) using commit-only conservative cache reuse; `NULL` endpoints remain
  unknown.

## 5. Stateless package helpers

- **`rerank(query, passages, options)`:** Standalone cross-encoder reranking
  over caller passages (no SQLite access; same bounded device/policy rules).
- **`pack_context`, `context_item_from_hit`, `encode_round_body`, `decode_round_body`:**
  Stateless SDK context-pack renderer and round-body codec (`full_ids` overrides
  automatic tiers; scalar item budgets exclude rendering overhead; zero model
  calls or stored-body mutation).
- **`engine.embed(text)`:** Direct 384-dim L2-normalized embedding via the
  handle's configured runtime embedder (`Overloaded` on full queue,
  `EmbedderNotConfigured` when no embedder is enabled).

## 6. Opt-in CE observations and sampled windows (0.8.37)

Existing hybrid search, frozen search and evidence search accept
`ce_observations: bool = false` and `ce_windows: CeWindowOptions | None = None`.
TypeScript uses `ceObservations` / `ceWindows`. Window options are closed and
require both `max_windows` (`1..=4`) and `max_total_pairs` (`1..=160`), camelCase
in TypeScript. Windows require positive rerank depth and imply observations.
Direct lexical/projected-text reads do not accept CE controls.

`SearchResult.ce_observations` is absent/None unless requested. The receipt has
`schema_version=1`, `policy_id`, `rerank_enabled`, ordered `per_hit`, phase
`pools`, `unique_pairs_attempted`, `scorer_batch_calls`, `scorer_pair_calls`,
`reserved_pairs` and `complete`. TypeScript uses camelCase. Per-hit fields are
`result_index`, public prefixed `record_id`, `entity_class`, store/snapshot-local
opaque `record_version`, `raw_logit`, `ce_score`, `status` and optional
`winner_span`. Status is `measured | failed_fallback | model_unavailable |
disabled | out_of_pool`. A measured logit zero is distinct from neutral
fallback. Non-measured raw values are null, never fabricated zeroes.

Each full admitted phase pool (`graph_seed | final`) reports `population`,
new-pair `attempted`, fully measured candidate `measured`, candidate `failed`,
`unscored`, `cache_hits`, measured
finite `raw_min` / `raw_max` / `raw_mean` and `complete`, before output limit.
For windows, raw statistics summarize each fully scored candidate's sampled
maximum, not all individual window logits. Graph phase populations are separate;
whole-query work is counted separately.
Counters describe scorer API requests, not provider model-forward counts.
Default head-only scoring, blending, stable ordering and appended raw RRF tail
remain unchanged; head and tail scores have different numeric scales.

Window policy `uniform_original_utf8_v1` samples deterministic original-token
positions, includes head/tail for caps above one, snaps to full word boundaries
and deduplicates identical spans. Exact packed-fit short bodies use one pair
without offset encoding. Bounds are `64KiB` original bytes/candidate, `16,384`
body offset tokens, `4096` query UTF-8 bytes checked before tokenizer cloning/encoding,
`128` query tokens and `512` actual packed tokens including
specials. Re-tokenize each original substring to verify packed fit; never
silently truncate an offered window. Winner is maximum actual sampled logit,
with earliest byte start/end on ties. Winner fields are half-open original
`start_byte` / `end_byte` and `body_sha256`, distinct from vector-head
`SnippetV1.scored_bytes`. The opaque version locator is not a global artifact
revision ID or provenance; record classes have disjoint namespaces.

Freeze the CE pool before scoring and reserve all unique sampled pairs before
non-graph inference. Graph routes reserve conservative bounded phase totals
before seed inference without assuming future cache hits. Exceeding any input
or pair envelope fails as `InvalidArgument`; no successful partial-budget
receipt is returned. Wrong-length/nonfinite scorer output fails as
`WriteValidation`; CUDA policy failures preserve their kinds. Ordinary O1 batch
failure does not retry pairs beyond the reservation and cannot claim a winner.
No-model/disabled outcomes report unscored status, not inference.

This is bounded sampled scoring, with no global exact-ranking, exhaustive-window,
quality-improvement or engine-abstention guarantee. Decision and qualification
boundaries: [ADR-0.8.37](../../adr/ADR-0.8.37-bounded-ce-observations-windows.md).

## 7. Opt-in group-aware bounded search (0.8.37)

Authority: [ADR107](../../adr/ADR-0.8.37-group-aware-bounded-grouping.md).
`collapse` is absent by default; absence bypasses all grouping machinery.
The closed options carry `collapse_by` / `collapseBy` and `max_per_group` /
`maxPerGroup` (`1..=100`, default one). The existing search `limit` counts
returned rows, including when the group quota exceeds one. No `mode` or exact
ranking guarantee is exposed.

Admission requires a filterable declaration on at least one reachable canonical
class. Otherwise `InvalidFilter` occurs before scanning/model work. A reachable
class without that declaration yields missing singletons; it does not borrow
another class's values. Active `canonical_property_values` is the only scalar
authority. Group identity is scope + physical class + tagged scalar, excluding
kind. Strings retain exact UTF-8 bytes; Int and Float remain distinct, Bool is
not Int, exact signed i64 is preserved, and Float signed zero normalizes.
Missing and ownerless rows are separate physical singletons.
Ownerless means no canonical node owns that FTS locator; a conflicting canonical
FTS body/kind is `Storage`, including a losing authorized candidate. Ownerless
ordinary results, snippets and CE observations remain supported. If a final
ownerless hit requires full explain, the whole request retains the existing
`Storage` refusal because no canonical lifecycle exists. Evidence creation for
an ownerless hit retains `EvidenceUnavailable`; no lifecycle/provenance is
borrowed from a node or edge with a colliding cursor.

Only active lifecycle requests (`include_superseded=false` and
`include_inactive=false`) support collapse; widening either flag returns
`InvalidArgument` before retrieval/model work. World-time `valid_as_of` and
active frozen contexts remain supported. Applicable ordinary hybrid, body
lexical, projected-property lexical and frozen/evidence routes share the
contract. GraphArm and `search_expand` with collapse refuse `InvalidArgument`;
there is no historical grouped executor, Exact mode or new governed operation.

Eligibility precedes all lossy quotas. Group-aware Hamming, optional SQ8, f32,
node/edge/property FTS, merged-text, fusion and CE stages retain bounded
alternatives, using internal admission allowance `max(2,max_per_group)`.
Node and edge bodies form one text arm; projected-property FTS is separate.
Arm survivor ranks compact once before unchanged RRF (`k=30`, vector weight one,
text weight three). Diversity layers select capacity; stage scores order the
export. Deterministic stage order and full scope/class/physical-record ties do
not imply input-permutation or layout invariance.

One shared arena owns at most 1024 thin descriptors and 1024 live keys, with
four 256 source reservations, at most 1 MiB owned key capacity, 4096 encoded
bytes/key, 64 KiB new grouped scratch and 16 MiB shared owned text/result/staging
(in `0.8.40`, `collapse/hydrate.rs` `TextLedger` tunes reservation factors to
`10×` properties / `12×` metadata with `source_body` deduplication keyed by
`(ar.scope, sl.source_revision_id)`, and PyO3/NAPI `grouped_output.rs` reserves
`512 B`/key on property map slots while preserving `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`;
[`ADR-0.8.40 #118`](../../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md)).
Exceeding a required key/text/work envelope fails content-free
`InvalidArgument`; results are not silently shortened. Vector enumeration
charges at most 100000 eligible active slots (`0.8.40` P0 fix: masked/superseded
slots never consume the 100000 budget, with exact-100000 boundary); each lexical
source charges at most 100000 eligible rows. Exact-cap termination is
conservatively incomplete without lookahead. SQLite/model/chunk allocations are
excluded from these logical bounds, which are not an RSS or latency guarantee.

Positive-depth CE fixes a diverse population once, refuses effective admission
above 160, preserves original fused scores, and reserves every actual sampled
pair before inference. Existing O1 max 4 windows and max 160 pairs still apply.
No refill follows scoring or final quota shortfall. A blended head sorts by
blend then physical tie; the unreranked tail follows in its original order
without comparing their numeric scales. Wholly unavailable CE restores fused
order. Depth zero bypasses CE admission/permutation/reservation even with an
unused oversized `pool_n`. Companion receipts/snippets/explanations/evidence
remain aligned to final emitted physical positions.

`SearchResult.grouping` reports `policy_id="grouped_v1"`, row/group totals,
executed stages and per-source finite-domain status. `source_domains_complete`
is the Boolean AND of active source completion; it is not a global top-K proof.
Vector completion/stop reason is truthful Boolean/domain-end-or-budget status,
while vector eligible observations and Hamming considered/pruned remain null.
Vector-active `selection_pruned` may be null. Grouped explain
`trace.vector_hits` equals retained vector candidates, never raw/eligible scan
counts. Grouped explain `trace.dropped_edge_hits` keeps its `u32` carrier and is
explicitly route-qualified by `SearchResult.grouping`: without `collapse`, it
preserves the legacy counterfactual census of edge-FTS matches excluded by
node-scoped attribute/property predicates (including existing saturation and
row-decode error propagation); under `grouping.policy_id="grouped_v1"`, it
counts edge-FTS candidates delivered to the grouped collector and then rejected
by a node-scoped attribute predicate (`0`, because `grouped_v1` enforces edge
eligibility in SQL before delivery and never enters the legacy counterfactual
census). Grouped `0` is an exact known-post-admission-work count, not an unknown
encoded as zero, not a count/estimate of SQL-filtered edges, not group/quota/cap
pruning, and not an assertion that no matching/excluded edges exist; grouped
row/query decode failures still propagate as errors. Source `domain_end` means
that source's prescribed finite domain ended, not that approximation losses
elsewhere disappeared.

## Exact source helper separation (0.8.37 candidate)

`pack_evidence` and `map_ce_winner_to_evidence` are standalone package helpers
with [exact source-map contracts](graph-evidence.md#stateless-exact-evidence-packaging-0837-candidate).
They add no Engine method, retrieval control, CE inference or authorization.
`pack_context` retains its Unicode-scalar/item-text budget and excludes framing;
the exact evidence helper separately budgets the complete rendered UTF-8 text.
A mechanically correct package makes no answer-quality or attribution claim.

## 8. Compatible precomputed query vector input (0.8.37)

Authority: [`ADR-0.8.28` Slice 50 amendment](../../adr/ADR-0.8.28-vector-compatibility-open-policy.md#0837-slice-50-additive-amendment--compatible-precomputed-query-input-r2--seq-421).
Ordinary hybrid search (`search`), frozen search (`search_frozen`), and
evidence search (`search_with_evidence`) accept an optional closed
`query_vector` (`queryVector` in TypeScript) carrying:

- `profile` (`"default"`), `embedder_name`, `embedder_revision`, `dimension` (`384`),
- `representation`: closed enum `QueryVectorRepresentation::UncenteredNormalizedF32`
  (wire `"uncentered_normalized_f32"`),
- `values`: 384 finite, uncentered, L2-normalized `f32` components.

Direct lexical routes (`search_text_only`, `search_projected_text`) and
`search_expand` intentionally omit `query_vector`.

- **Validation & fail-closed boundaries:** Unknown fields/representations fail
  closed (`InvalidArgument`). Strings must be non-empty, `<= 4096` bytes, and
  free of `\0`/`\x1e`. `-0.0_f32` canonicalizes to `+0.0_f32`. L2 norm is
  computed in `f64` and must be finite, positive, and within `1.0 ± 1e-4` (no
  silent renormalization or caller-side centering). Non-empty `query` text
  remains required (`WriteValidation`) for lexical FTS5 recall, snippets, and
  optional CE. Before any vector scan, the reader snapshot validates the stored
  `'default'` row in `_fathomdb_embedder_profiles` (missing/malformed metadata,
  bad `mean_vec`, or `NULL` `mean_vec` at `>= 256` vector rows -> `Storage`;
  well-formed unsupported historical cohort or mismatched identity ->
  `InvalidArgument`).
- **Path A split, zero dispatch, zero mutation:** Reuses existing
  `search/vector_arm.rs`, `PackedVectorStore`, and `collapse::query` scanners
  (uncentered `f32` for SQ8/L2/cosine; stored `mean_vec` applied only to 1-bit
  binary quantization when pinned). Bypasses runtime query embedding dispatch
  with zero model loads/downloads, zero `EmbedderAbsent` degradations, and zero
  durable writes. Preexisting dense backlogs remain truthfully `Blocked`.
- **Metadata disclaimer & optional CE:** Profile metadata is compatibility
  metadata, not cryptographic provenance of external computation. Dense-only
  queries (`rerank_depth == 0`) are ML-free; explicit CE (`rerank_depth > 0` /
  `ce_windows`) uses `query` text and may load the reranker without loading an
  embedder.

## 9. `F3` expanded `PropertyPredicate` (`in` + bounded `and`/`or`) (0.8.39)

Authority: [`ADR-0.8.39 #111`](../../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
(`seq-456`, §4.4 amended by `seq-457` / Slice 64). Extends `PropertyPredicate`
with zero DDL (`SCHEMA_VERSION = 41`) and zero new governed operations across
Rust, Python, TypeScript, and `fathomdb-mcp`. In `0.8.39`, `fathomdb-mcp`
`search` exposes bounded `property_predicates` and `expand` exposes bounded
`edge_predicates` and `target_predicates` under the same structural limits,
while `expand.property_predicates` remains rejected with
`invalid_request/unknown_argument`.

- **Closed four-form grammar:**
  - `Compare`: scalar comparison leaf (`eq | ne | lt | lte | gt | gte`; ordering
    ops invalid on `Bool`).
  - `In`: closed non-empty homogeneous scalar membership test (`String | Int |
    Float | Bool`; mixed types and empty lists fail closed).
  - `And` / `Or`: non-empty bounded conjunctive and disjunctive groups over
    nested `PropertyPredicate` expressions.
- **Hard structural bounds (all fail closed; never silently clamped):**
  - `MAX_IN_LIST_CARDINALITY = 64` raw items per `In` node (checked **before**
    deduplication).
  - `MAX_PREDICATE_DEPTH = 2` (top-level implicit AND list = depth `0`; each
    entered `And`/`Or` increments depth by `1`; depth `>= 3` fails closed).
  - `MAX_OR_BRANCHES = MAX_GROUP_BRANCHES = 8` raw branches per `Or` or `And`
    group (checked before deduplication).
  - `MAX_TOTAL_PREDICATE_TERMS = 64` total leaf (`Compare` + `In`) terms across
    one filter expression (unified across `search`, `read.*`,
    `FrozenReadContextV1`, and `graph.expand`).
  - `MAX_TOTAL_PREDICATE_BIND_VALUES = 512` total raw scalar bind values (`1`
    per `Compare`, `values.len()` per `In`) across one filter expression.
  - Existing scalar guards apply to every key/value (non-empty keys, no `\0` or
    `\x1e`, finite floats, `-0.0` normalized to `+0.0`). `In` sets deduplicate
    and sort canonically (`String` UTF-8 bytes, `Int` `i64::cmp`, `Float`
    `f64::total_cmp`, `Bool` `false < true`); sibling nodes in `And`, `Or`, and
    top-level implicit AND deduplicate and sort canonically when encoded into
    `FrozenReadContextV1` (`0x50 0x02`) and `fdbgev1.` tag `4` ([`wire.md`](../wire.md)).
- **Per-surface error mapping:** Query-time filters fail with `InvalidFilter`;
  `FrozenReadContextV1` validates the predicate tree before encoding and maps
  violations to `FrozenReadError(ContextInvalid, "/eligibility/propertyPredicates")`
  (`> 64 KiB` encoded context bytes maps to `"/eligibility"`); `graph.expand`
  maps violations to `GraphExpansionErrorV1` (`GraphEdgePredicatesInvalid` /
  `GraphTargetPredicatesInvalid` / `GraphContextInvalid`) with nested RFC 6901
  `fieldPath`s; `grouped_v1` (`collapse`) retains its `16,384 B` / `49,152 B`
  working ceilings and fails closed with `InvalidArgument` for oversized trees.
- **Path A pushdown vs. SQL preselection & query coverage:** Only `Compare`
  (`Eq | Ne` over `String | Bool`) and homogeneous `String | Bool` `In` push
  down into `_fathomdb_vector_chunk_attrs` (`InSet` with compile-time
  intersection). Any `Int`/`Float` leaf, range op, `And`/`Or` group, or relaxed
  `ReadView` routes through SQLite `canonical_property_values_*` preselection or
  inline JSON evaluation, preventing Schema `41`'s `Int`/`Float`/`missing` `""`
  sentinel collision. All compiled SQL uses `?N` positional binds across
  `search` (ordinary, frozen, evidence, text-only, projected-text), `read.list`,
  `read.canonical_page`, `graph.expand`, and `collapse`. Artifact-scoped
  `property_predicates` (including `In`/`And`/`Or`) clear atomically on source
  re-authorization in ranked and graph evidence resolution.

## 10. Governed `read.catalog()` store introspection (0.8.39)

Authority: [`ADR-0.8.39 #112`](../../adr/ADR-0.8.39-governed-read-catalog.md)
(`seq-456`). Adds single shared governed operation `read.catalog` (`65 -> 66`
live ops / `109 -> 110` allowlist members) taking `engine` alone and evaluating
canonical records under `ReadView::default()` with zero DDL (`SCHEMA_VERSION = 41`).

- **Execution & `open_readonly` compatibility:** Executes on a single `DEFERRED`
  reader transaction through `ReaderWorkerPool` so every section reads one
  consistent WAL snapshot. Acquires zero writer locks, emits zero writes, makes
  zero CUDA calls, and succeeds identically on `Engine::open_readonly` handles.
- **Hard `CatalogBudget` bounds & truthful flags:**
  - `section_item_cap = 200` (`LIMIT 201` probe queries; row `201` sets that
    section's `*_complete = false` and `exact = false`).
  - `row_scan_cap = 100_000` cumulative rows across `canonical_nodes`,
    `canonical_edges`, `operational_state`, and `operational_mutations` via
    bounded row-by-row scans (never unbounded SQL `GROUP BY`).
  - `response_byte_cap = 2_097_152` (`2 MiB`, `reserved_envelope_bytes = 65_536`).
  - `name_preview_bytes = 4_096` UTF-8-boundary-safe prefix truncation (sets
    `name_complete = false`, section `*_complete = false`, `exact = false`).
  - `work_deadline_ms = 25_000` (`25 s`, checked per row; sets
    `time_capped = true`, interrupted section `*_complete = false`,
    `exact = false`).
- **`CatalogV1` payload & `D01` `ScopePolicy` nondisclosure:** Returns `CatalogV1`
  (`schema_version = 1`, `db_schema_version = 42`, `exact`, `time_capped`,
  `collections_complete`, `projections_complete`, `kinds_complete`,
  `edge_kinds_complete`, `property_keys_complete`,
  `operational_groups_complete`, `bounds: CatalogBoundsV1`,
  `kinds: Vec<CatalogKindCountV1>`, `edge_kinds: Vec<CatalogKindCountV1>`,
  `property_keys: Vec<CatalogPropertyKeyV1>`,
  `operational_collections: Vec<CatalogCollectionEntryV1>`,
  `projections: Vec<CatalogProjectionEntryV1>`,
  `embedder: CatalogEmbedderSummaryV1`,
  `namespace_counts: CatalogNamespaceCountsV1`).
  - `canonical_nodes` and `canonical_edges` scans enforce caller `ScopePredicate`,
    `ReadView::default()`, and dependency eligibility; unauthorized, inactive,
    superseded, out-of-window, or dependency-blocked rows contribute zero kinds
    and zero counts.
  - `operational_state` and `operational_mutations` scans enforce caller
    `ScopePredicate` and exclude `erasure_pending_redaction`,
    `excise_source_audit`, and `excise_record_audit` (those entries report
    `payload_available = false`, `scoped_entry_count = None`, `count_exact = true`
    and consume zero `bounds.examined` or namespace counts). No cross-scope
    summary map is exposed.
  - `property_keys`, `projections` (with store-level `dense_readiness` matching
    `read.projection_status()`), and `operational_collections` expose store-level
    declared metadata only; `embedder` exposes runtime availability and `'default'`
    profile metadata (`profile_name`, `profile_revision`, `dimension`,
    `quant_mode`) without filesystem paths, secrets, `model_blob`, or `mean_vec`.
