---
title: Graph Traversal, Frozen Reads & Evidence Contract
date: 2026-12-09
target_release: 0.8.36
desc: Cross-language contract for graph.{expand,neighbors,search_expand}, historical as_of graphs, freeze_read_context, partitioned additive stability, and ranked/graph evidence resolution
blast_radius: fathomdb-engine; fathomdb-sdk; fathomdb-py; fathomdb-napi; fathomdb-mcp
status: locked
---

# Graph Traversal, Frozen Reads & Evidence Contract

Cross-language contract for `graph.{expand,neighbors,search_expand}`,
`engine.freeze_read_context`, `engine.search_frozen`,
`engine.search_expand_frozen`, `engine.search_with_evidence`,
`engine.resolve_evidence`, `engine.resolve_evidence_many`,
`engine.resolve_graph_evidence`, and `engine.trace_dependency`. Design & ADR
authority: [`retrieval.md`](../../design/retrieval.md),
[`ADR-0.8.26-exact-graph-artifact-evidence.md`](../../adr/ADR-0.8.26-exact-graph-artifact-evidence.md),
and [`ADR-0.8.32 #103`](../../adr/ADR-0.8.32-frozen-read-additive-stability-and-evidence-eligibility.md).

## 1. Bounded graph traversal (`graph.*`)

- **`graph.neighbors(logical_id, depth, direction?, view?)`:** Bounded neighbor
  traversal (`depth` `1..=3`, default `direction = "both"`, engine-enforced hard
  cap of **`50`** results) respecting `ReadView` and `ScopePolicy`. Callers
  needing larger bounded fan-out should use `graph.expand` (`result_limit` with
  `max_work_units <= 10,000`) or indexed property reads via `read.canonical_page`
  / `read.list`.
- **`graph.search_expand(query, options)`:** Ranked search (`search_limit`
  default `10`, valid `1..=100`) followed by bounded neighbor expansion (per-root
  graph-neighbor hard cap `50`).
- **`graph.expand(GraphExpandRequestV1)`:** Deterministic single-page traversal
  accepting closed query or explicit `l:` seeds, `direction` (`out | in | both`),
  `edge_kinds`, `target_kinds`, `max_depth` (`0..=3`), `result_limit`,
  `max_work_units` (`<= 10,000`), current or frozen context, and optional:
  - **Traversal predicates (0.8.31 Slice 30):** `edge_predicates` and
    `target_predicates` (each `<= 32` scalar inline-property predicates; invalid
    entries fail with `FDB_GRAPH_EXPANSION`).
  - **Opt-in fused seeding:** Query-seeded expansion and search `GraphArm` track
    seed provenance (`fused_top_k | edge_fts | entity_fts`) and `graph_hop_depth`.
  - **Historical bitemporal reconstruction (0.8.31 Slice 40):** Mutually
    exclusive knowledge-time bounds `as_of_write_cursor` (`u64`) or
    `as_of_epoch_ms` (`i64`) reconstructing historical graph edges/nodes.
    Supplying both fails with `FDB_GRAPH_EXPANSION` (`graph_context_invalid`).
    `include_superseded: true` / `include_inactive: true` remain refused on
    `graph.expand`.
  - **Exact graph artifact evidence:** `include_evidence: true` requires a
    frozen context (and refuses `include_out_of_window: true`), emitting opaque
    `fdbgev1.` references (`704` chars) resolved via `resolve_graph_evidence`.

## 2. Frozen read contexts & partitioned additive stability (`ADR-0.8.32 #103`)

- **`engine.freeze_read_context(ReadContextV1) -> FrozenReadContextV1`:** Mints
  an opaque, HMAC-authenticated, database-local token (`<= 1 KiB`; Schema `39+`
  / Schema `41` tokens are `492 B` unscoped / `556 B` scoped with trailing
  `0x53 0x39` `SurfaceTags`). Binds database ID, canonicalized `ScopePolicy`
  SHA-256 digest, effective `valid_as_of`, `ReadContextV1.eligibility`, global
  structural epoch, and partitioned visibility watermarks. Not a held SQLite
  transaction or lease; every operation opens a fresh reader transaction and
  revalidates.
- **Selective `ReadSurface` validation (Schema `39+` / Schema `41`):**
  - **Preserved (no drift):** Disjoint-`kind` additive writes/actuations,
    `AppendOnlyLog` (`operational_mutations`) appends, `LatestState` upserts
    (against canonical/search/evidence/graph surfaces), writes/transitions/
    purges/erasures in disjoint caller scopes, and background `projection_worker`
    commits for disjoint `(scope, kind)`.
  - **Fail-closed (`FDB_FROZEN_READ` / `FDB_EVIDENCE`):** Same-`(scope, kind)`
    writes, matching-`kind` edge writes, same-scope edge writes on graph
    surfaces, destructive or dependency/closure mutations in `scope`, global
    structural updates (`mean_vec`, projection registry/generation changes), and
    raw uncoalesced (`coalescing = 0`) SQL.
  - **FTS5 BM25 corpus statistics (`ADR #103` §1.7):** Eligibility, membership,
    order keys, and canonical evidence bytes stay strictly frozen; raw FTS5
    `bm25()` scores reflect live shared FTS5 corpus statistics.
- **`search_frozen` & `search_expand_frozen`:** Validate `FrozenReadContextV1`
  first (`search_expand_frozen` routes through `GraphOrEdge` when
  `expand_depth.is_some()`).

## 3. Ranked & graph evidence resolution

- **`engine.search_with_evidence(EvidenceSearchRequestV1)`:** Requires a
  `FrozenReadContextV1`; returns `SearchResult` plus positional opaque
  `fdbev1.` evidence references (`<= 2 KiB`, content-free, HMAC-authenticated).
  When `include_explanation = false`, lightweight evidence capture skips
  structural explain hydration and Path A cosine-distance calculation while
  producing bit-identical evidence tokens.
- **`engine.resolve_evidence` & `engine.resolve_evidence_many` (`1..=50` refs):**
  Resolve opaque references under the authenticated frozen envelope to
  `ResolvedEvidenceV1` (exact provenance, bytes, UTF-8 byte locator, SHA-256,
  lifecycle, projection origin, retrieval contribution, optional direct
  dependency). `resolve_evidence_many` preserves input order and duplicate
  arity; invalid, unauthorized, erased, superseded, or post-decode drifted
  `Edge`/`GraphArm` slots return per-slot `refused` (`evidence_unavailable`) so
  unaffected node-only slots still resolve.
- **Artifact-scoped `property_predicates` (`ADR-0.8.32 #103` §2.1):** Cleared on
  source authorization filters alongside `kind` and `source_type` across
  `search_with_evidence`, `resolve_evidence`, `resolve_evidence_many`,
  `graph.expand(include_evidence=true)`, and `resolve_graph_evidence`, while
  `attributes`, `created_after`, `status`, `ReadView`, dependency closures, and
  `ScopePolicy` remain strictly source-enforced.
- **`GraphArm` provenance (`ADR-0.8.32 #103` §2.2):** `SearchHit.source_id`
  preserves the traversed edge's legacy `source_id`, while
  `ResolvedEvidenceV1.source_id` resolves the returned node artifact's own
  canonical provenance source.
- **`engine.trace_dependency(DependencyTraceRequestV1)`:** Preserves symmetric
  endpoint visibility (`ADR-0.8.25 #49`): both root and counterpart endpoints
  must satisfy full `context.eligibility` including `property_predicates`.

## CE scoring controls under frozen authority (0.8.37)

`FrozenSearchOptions` and `EvidenceSearchRequestV1` explicitly carry the same
`ce_observations` and closed `ce_windows` controls as ordinary search. The
actual immutable per-query policy reaches the shared scoring kernel and cache;
these options cannot alter authenticated eligibility, scope, validity or
snapshot validation. The native consumer authenticates before CE work. Dynamic
frozen-search wrappers retain their existing preflight authentication precedence;
evidence wrappers retain their existing argument-validation order.
No scoring-policy authority token or new governed operation is introduced.
Receipt/winner identities describe only eligible returned records and exact
scored bodies. See [CE contract](search-filter.md#6-opt-in-ce-observations-and-sampled-windows-0837).

## Stateless exact evidence packaging (0.8.37 candidate)

`pack_evidence(inputs, options)` / `packEvidence(inputs, options)` renders
caller-supplied successful `ResolvedEvidenceV1` values without an engine handle.
Each `EvidencePackInput` pairs its original opaque reference with resolved data
and an optional canonical-source `SourceLocator` selection contained in the
resolved locator. Resolve under the desired authority first: structural checks
cannot authenticate fabricated data or detect subsequent erasure/revocation.
Refused resolver slots retain nondisclosing refusal and must not become content.

`EvidencePackOptions.budget_bytes` (`budgetBytes`) is required in `1..=65536`.
The cap covers the entire rendered UTF-8 string: each whole selected source span
is framed as `[eN]\n`, blocks join with `\n\n`, and no trailing separator is
added. Labels use original one-based input positions, so omissions leave gaps.
Selection order and duplicate arity survive. Oversized spans produce positional
`budget_exceeded` entries; empty spans produce `empty_span`; later fitting slots
are still considered. No clipping, normalization, rewriting or source escaping
occurs. Empty input returns empty text and a zero byte count.

`EvidencePack` returns `text`, `bytes_used` and `entries`. Emitted entries carry
`input_index`, generated label, original ref, artifact/source/version/revision
identities, full canonical-source SHA-256, canonical-source start/end bytes and
rendered-excerpt start/end bytes. Omitted entries carry only status/index.
All ranges are half-open UTF-8 bytes. Machine metadata is separate from rendered
text; callers embedding it in prompts must count those bytes too. Source text
containing fake labels has no mapping authority: use structured entries.

Fixed per-call admission is 50 raw slots, 8MiB aggregate canonical bodies,
8MiB combined supplied evidence/CE-body text, 256KiB ref/identity metadata,
512KiB serialized source-map metadata and 128MiB private serialized transport.
Duplicates count toward admission. Bounded iteration and decoded-size checks
precede extra cloning/hash work. Properties/dependencies/explanations are not
copied into the helper wire. These bounds make no process-RSS or constant-runtime
promise. Invalid budget, oversized input or source hash/locator/text/selection
inconsistency refuses the whole call as `InvalidArgument`, even if that item
would be omitted for rendering. Existing `pack_context` keeps its scalar budget
and separate framing contract.

`map_ce_winner_to_evidence(hit, observation, sidecar, resolved)` /
`mapCeWinnerToEvidence(...)` returns `CeEvidenceMapping`: `mapped` with canonical
source coordinates, or `unmappable` with `winner_unavailable`,
`identity_mismatch`, `body_hash_mismatch`, `body_mismatch` or
`invalid_winner_span`. It checks measured status, finite scores, positional/public
record identity, sidecar/resolved artifact revision and exact hit-body SHA-256.
The hit body must equal resolved evidence text byte-for-byte; only then can CE
body offsets compose with the source locator. Derived summaries/facts may be
unmappable. No substring heuristic or silent whole-source substitution occurs.
CE `record_version` remains opaque, separate from artifact revision identity.
Malformed/oversized inputs refuse `InvalidArgument`; neither helper grants new
authority. No model is loaded or called.

Rust source coordinates are `u64`; new Python output coordinates are `int`;
TypeScript and private JSON use canonical decimal strings. Existing Python
`SourceLocator` input offsets also use decimal strings, requiring explicit
conversion from new mapping outputs. Rust/Python use snake_case and TypeScript
camelCase. MCP intentionally adds no tool or mode: fetch omits the locator and
may shorten bodies, so its records are unsuitable as exact helper input.

## Bounded grouping under frozen and evidence authority (0.8.37 candidate)

`FrozenSearchOptions` and `EvidenceSearchRequestV1` accept optional `collapse`
(`CollapseOptions`: `collapse_by`, `max_per_group` `1..=100`, default `1`) under
the active-only `grouped_v1` policy (`ADR-0.8.37`). Active `FrozenReadContextV1`
contexts remain reusable across different grouping options; `collapse` belongs
to the individual search request, not the eligibility token. Grouped requests
with `include_superseded = true` or `include_inactive = true`, or combined with
`use_graph_arm = true`, `graph.search_expand`, or `search_expand_frozen`, refuse
`InvalidArgument` (preserving `FrozenReadContextV1` authentication precedence on
frozen wrappers).

Grouped `search_with_evidence` reuses same-reader phased `EvidenceNode` and
edge `EvidenceGraph` checks to enrich the private engine-only sequence witness
(`GroupingDiagnostics::same_grouped_sequence`, omitted from wire/serde/Debug).
If stronger witness proof is unavailable (e.g., partition drift), the witness is
cleared to `None` rather than falling back to a physical-only proof, preserving
ordinary SDK mint/error behavior while failing closed in grouped MCP replay.
`EvidenceRefV1` retains its `<= 2,048 B` grammar and guarantees internal buffer
capacity `<= 2,048 B` without adding any public helper.

## Precomputed query vectors under frozen and evidence authority (0.8.37)

- **Generic `FrozenReadContextV1` reuse & trigger-bypass protection:**
  `FrozenReadContextV1` stays query-independent (`492 B` unscoped / `556 B`
  scoped) and reusable across ordinary and distinct `query_vector` searches. On
  Schema `>= 41`, `SERVING_DOMAIN_V4` hashes raw snapshot
  `_fathomdb_embedder_profiles` (`profile = 'default'`) state bytes (failing
  closed to `StateUnavailable` on malformed column types), so both managed and
  raw-SQL trigger-bypass mutations of `mean_vec`, `chunk_rows`, `quant_mode`,
  or profile identity invalidate tokens (`FrozenRead(StateDrifted)` on
  `search_frozen`, `Evidence(EvidenceUnavailable)` on `search_with_evidence`).
- **Explicit error precedence:**
  - `search_frozen` authenticates and validates `FrozenReadContextV1` FIRST
    (before `query_vector`, `query` text, and option guards) -> `FrozenRead`.
  - `search_with_evidence` checks `schema_version != 1 -> Evidence(UnsupportedSchemaVersion)`
    FIRST, then authenticates and validates the frozen context mapped to
    `Evidence(EvidenceUnavailable)` BEFORE `query_vector`, `query` text, and
    option guards.
- **`EvidenceRefV1` (`fdbev1.`) & `MintWitness` binding:** When
  `EvidenceSearchRequestV1.query_vector` is `None`, tokens are byte-identical
  (`0` extra bytes). When `Some`, each token appends HMAC-covered trailing
  `0x51 || request_commitment[32] || profile_mean_commitment[32]` (`+65 B` raw,
  worst-case `1,006 B <= 2,048 B`), and grouped `MintWitness::begin` streams
  `0x00` / `0x01 || request_commitment || profile_mean_commitment`.
  `resolve_evidence` and `resolve_evidence_many` validate stored profile/mean
  state (cached once per `resolve_many_raw` transaction) and verify
  `profile_mean_commitment` in constant time, refusing only affected slots with
  `EvidenceUnavailable` on mismatch or corruption.
