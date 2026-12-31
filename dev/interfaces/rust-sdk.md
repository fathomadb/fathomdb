---
title: Rust SDK Interface (fathomdb-sdk)
date: 2026-12-31
target_release: 0.8.40
desc: Public contract of fathomdb-sdk and its Rust-specific deltas over shared capability contracts for 0.8.40
blast_radius: src/rust/crates/fathomdb-sdk; src/conformance/governed-operation-parity.json; scripts/check-sdk-surface-parity.py
status: locked
---

# Rust SDK Interface (`fathomdb-sdk`)

Decision: [`ADR-0.8.27-rust-sdk-parity.md`](../adr/ADR-0.8.27-rust-sdk-parity.md).
`fathomdb-sdk` is the Rust peer of the Python ([`python.md`](python.md)) and
TypeScript ([`typescript.md`](typescript.md)) SDKs across all **`66` live
governed operations** ([`docs/generated/sdk-operation-map.md`](../../docs/generated/sdk-operation-map.md),
enforced by `scripts/check-sdk-surface-parity.py` and
`src/rust/crates/fathomdb-sdk/tests/surface.rs`).

Shared operation semantics, defaults, and error taxonomy live in
[`dev/interfaces/contracts/`](README.md):
[open-config](contracts/open-config.md) ·
[write-actuate](contracts/write-actuate.md) ·
[projections](contracts/projections.md) ·
[search-filter](contracts/search-filter.md) ·
[graph-evidence](contracts/graph-evidence.md) ·
[erasure-maintenance](contracts/erasure-maintenance.md) ·
[errors](contracts/errors.md).
The lower-level `fathomdb` facade keeps its separate contract in
[`rust.md`](rust.md).

## 1. Crate boundary & confinement

- Exports `Engine`, `EngineConfig`, `OpenOptions`, `SyncMode`,
  `WalReplicationMode`, `VectorRetentionMode`, `EngineStatus`,
  `DEFAULT_WAL_WARNING_THRESHOLD_BYTES`,
  `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`, `GraphFrontierStats`,
  `ModelDeviceState`, `CatalogV1`, `CatalogBoundsV1`, `CatalogKindCountV1`,
  `CatalogPropertyKeyV1`, `CatalogCollectionEntryV1`,
  `CatalogProjectionEntryV1`, `CatalogEmbedderSummaryV1`,
  `CatalogNamespaceCountsV1`, `ScopePolicy`,
  `ScopePolicyError`, `MAX_READ_SCOPES`, `MAX_SCOPE_TOKEN_BYTES`, option
  structs, `SearchFilterArg`, `Error`, `ErrorKind`, `ErrorCategory`, `Result`, standalone
  helpers (`rerank`, `embed_batch_cls`, `release_models`, `snippet_for`,
  `search_hints`, `pack_context`, `encode_round_body`, `decode_round_body`,
  `context_item_from_hit`, `pack_evidence`, `map_ce_winner_to_evidence`),
  shared DTO re-exports, and the namespace modules
  `read`, `graph`, and `admin`.
- `Engine` owns its core `fathomdb_engine::Engine` privately — no `Deref`, no
  core accessor, no public fields, no trait impls beyond `Drop` and `Debug`, no
  glob or function re-exports from `fathomdb_engine`, and no extra public
  modules.
- Custom numerical embedder injection, operator/recovery seams (`recover`,
  `restore`, `repair`, `fix`, `rebuild`), raw SQL, `test-hooks`, and Rust-only
  search overloads are unreachable.

## 2. Translation rules (deltas vs. Python & TypeScript)

1. **Spelling:** `snake_case`, matching Python (`camelCase` in TypeScript).
2. **Synchronous `Result`:** Every fallible call returns
   `fathomdb_sdk::Result<T>` (`Result<T, fathomdb_sdk::Error>`).
3. **Options structs & `Default`:** Optional keyword parameters map to
   options structs implementing `Clone`, `Debug`, `PartialEq`, and `Default`
   (matching Python/TS defaults; query/mutation option structs carry
   `#[non_exhaustive]`, while `OpenOptions` also provides builder helpers such
   as `with_migrate`). Optional `view`/`context` arguments in
   namespace functions take `Option<&T>`. Core V1 request structs without a
   constructor require explicit field initialization.
4. **Filter union:** `SearchOptions.filter` uses
   `enum SearchFilterArg { Search(SearchFilter), Unified(Filter) }` with `From`
   impls (`Unified` lowers via `Filter::to_search_filter()`, refusing `Json`
   terms with `InvalidFilter`).
5. **Errors (`50` shared classes):** Single `Error` enum + `Error::kind() -> ErrorKind`
   covering all `50` shared error classes (`1` base + `49` leaf, including
   `ErrorKind::ReadOnly`, verified by `SHARED_ERROR_CLASSES: [&str; 50]` in
   `fathomdb-sdk/tests/surface.rs`). Where Python/TS raise host-language
   `TypeError`/`ValueError`/`RangeError`, Rust returns
   `ErrorKind::InvalidArgument`. Panics are not caught.
6. **Validation precedence:** On `search_frozen` and `search_expand_frozen`,
   frozen-context validation runs first (`FrozenRead`), followed by option range
   checks (`limit` `1..=100`, finite `alpha`), then the AC-068a string transport
   NUL guard (applied to all strings Python guards except `source_id` which
   preserves embedded NUL), then `query_vector` validation and core execution.
   On `search_with_evidence`, `schema_version != 1` (`Evidence(UnsupportedSchemaVersion)`)
   runs first, then frozen-context authentication/snapshot validation mapped to
   `Evidence(EvidenceUnavailable)`, before `limit`, text, graph-option, and
   `query_vector` validation. Page functions check strings before core `PageError`.
7. **Python/TS tie-break rule:** Where Python and TypeScript differ,
   `fathomdb-sdk` follows TypeScript: `drain(timeout_ms: u64)` takes
   milliseconds; `graph::search_expand` takes `SearchFilter`;
   `search_expand_frozen` uses `search_limit`; `search_frozen` with no `pool_n`
   uses `rerank_depth`.
8. **Omitted single-SDK helpers:** Python's `Engine.path` and per-knob `open`
   kwargs, and TypeScript's `_native` / `map*` helpers are not reproduced.
9. **Explicit `Engine::compact(max_pages: u32)` parameter:** Unlike Python
   (`max_pages: int = 4096`) and TypeScript (`maxPages?: number`), Rust does
   not have default function arguments, so `Engine::compact` takes an explicit
   `max_pages: u32` parameter.

## 3. Open, namespaces & non-command members

- **`Engine::open(path: impl AsRef<Path>, options: OpenOptions) -> Result<Engine>`:**
  `OpenOptions` is `#[non_exhaustive]` (construct via `OpenOptions::default()`
  plus field updates or fluent builders, never external struct literals).
  `OpenOptions::default()` sets default `EngineConfig` (`scope_policy: ScopePolicy::Unscoped`,
  `sync_mode: None` -> `SyncMode::Normal`), `use_default_embedder: false`, and
  `create_if_missing: true`, `migrate: false`, `migrate_backup_dir: None`.
  Fluent builders: `OpenOptions::{with_config, with_default_embedder, with_scope_policy, with_create_if_missing, with_sync_mode, with_wal_replication_mode, with_vector_retention, with_migrate}`
  and `EngineConfig::{with_scope_policy, with_sync_mode, with_wal_replication_mode, with_vector_retention}`.
- **`Engine::open_readonly(path: impl AsRef<Path>, options: OpenOptions) -> Result<Engine>` (`0.8.38`):**
  Opens an existing Schema `42` store read-only under a shared `<db>.rlock`
  coexisting with an active writer ([`contracts/open-config.md`](contracts/open-config.md#5-cross-process-read-only-open-engineopen_readonly-0838)).
  Fails closed with `ErrorKind::InvalidArgument` before touching disk if
  `options.migrate == true`, `options.migrate_backup_dir.is_some()`, or
  `with_create_if_missing(true)` was explicitly requested (and not subsequently
  cleared to `create_if_missing = false`; `OpenOptions::default()` is accepted
  with no creation, and `PartialEq` compares only the five public fields);
  fails closed with `ErrorKind::DatabaseNotFound` on absent paths with zero
  sidecar files.
- **Namespace modules:**
  - `read::*` (`get`, `get_many`, `list`, `collection`, `mutations`,
    `crossed_boundary_since`, `projections`, `projection_status`,
    `embedding_readiness`, `projection_generation_status`,
    `mutation_projection_status`, `canonical_page`, `operational_state`,
    `operational_state_page`, `operational_collections`,
    `operational_collection`, `visibility_state`, `catalog`).
  - `graph::*` (`expand`, `neighbors`, `search_expand`).
  - `admin::configure`.
- **Shared non-command members (outside the 66-op map):** `open_report`,
  `config`, `is_readonly`, `status`, `vector_retention` (persisted
  `VectorRetentionMode`; classified in `RUST_NON_COMMAND`), `drain(timeout_ms)`, `enable_telemetry`,
  `last_telemetry_query_id`, `record_feedback`, `counters`, `set_profiling`,
  `set_slow_threshold_ms`, `attach_subscriber`. (`metrics_snapshot` and
  `read::catalog` are governed operations in the 66-op map; `ActivateStagedSourceV1`
  is an additive `ActuationOperationV1` variant and `CompactReport.vector_chunks_compacted`
  is an additive report field.)

## 4. Cargo features

| Feature | Effect |
| --- | --- |
| `default` | No built-in embedder or reranker weights compiled (`EmbedderChoice::None` opens succeed; `use_default_embedder: true` fails with `EmbedderNotConfigured`). |
| `default-embedder` | Enables CPU Candle BGE-small-en-v1.5 embedder (`fathomdb-engine/default-embedder`). |
| `default-reranker` | Enables CPU cross-encoder reranker (`fathomdb-engine/default-reranker`). |
| `embed-cuda`, `rerank-cuda` | Enables CUDA execution for embedder / reranker (implies `tegra-pool` on aarch64 Linux). |
| `embed-metal`, `rerank-metal` | Enables Apple Metal execution on macOS. |
| `slice30-observer` *(private, doc-hidden)* | Forwards only `fathomdb-engine/slice30-observer` for `Engine::begin_slice30_observation`; never enables `test-hooks`. |
| `slice50-measurement` *(private)* | Forwards only `fathomdb-engine/slice50-measurement`; adds no public operation or option. |

## CE observation/window delta (0.8.37)

Rust `SearchOptions` / `FrozenSearchOptions` gain `ce_observations: bool` and `ce_windows: Option<CeWindowOptions>`; evidence requests use the same controls. The eight CE receipt/control types are re-exported. Defaults are false/None.

The shared [CE contract](contracts/search-filter.md#6-opt-in-ce-observations-and-sampled-windows-0837) owns bounds, statuses, exact bytes, phase statistics, error semantics and qualification limits.

## Bounded grouping delta (0.8.37)

`SearchOptions`, `TextSearchOptions`, `ProjectedTextSearchOptions` and
`FrozenSearchOptions` gain `collapse: Option<CollapseOptions>`, default `None`.
`EvidenceSearchRequestV1` carries the same option. `SearchExpandOptions` also
carries it so `Some` can fail explicitly with `InvalidArgument`; GraphArm and
`search_expand` cannot silently ignore grouping. No operation is added.

The SDK re-exports `CollapseOptions`, `GroupingDiagnostics`,
`GroupingSourceDiagnostics` and `GroupingStageDiagnostics`. Construct with
`CollapseOptions::new(name)?`, optionally call `with_max_per_group(1..=100)?`.
`SearchResult.grouping` is `None` on ungrouped searches and a finite-domain
receipt on grouped searches. See the shared
[grouping contract](contracts/search-filter.md#7-opt-in-group-aware-bounded-search-0837).
When explain is enabled, `QueryTrace.dropped_edge_hits` keeps its `u32` type and
is route-qualified by `SearchResult.grouping`: ungrouped searches preserve the
legacy counterfactual edge-FTS census and decode-error semantics, whereas
`grouped_v1` reports the exact known-post-admission-work count of edge-FTS
candidates delivered to the grouped collector and then rejected by a node-scoped
attribute predicate (`0`, because edge eligibility runs in SQL before delivery;
distinct from the legacy counterfactual census and never an empty-corpus claim).
Frozen contexts continue to authenticate eligibility; they do not claim exact
ranking or global grouping. Profile/model identity and CE controls are unchanged.

## Exact evidence helper delta (0.8.37 candidate)

The package exports `pack_evidence(&[EvidencePackInput], &EvidencePackOptions)`
and `map_ce_winner_to_evidence(&SearchHit, &CeHitObservation,
&EvidenceSidecarEntryV1, &ResolvedEvidenceV1)`, returning SDK `Result` values.
The five added carriers are `EvidencePackInput`, `EvidencePackOptions`,
`EvidencePack`, `EvidencePackEntry` and `CeEvidenceMapping`; options require an
explicit byte budget and do not implement an inferred prompt-budget default.
See [shared contract](contracts/graph-evidence.md#stateless-exact-evidence-packaging-0837-candidate).
These two governed package operations bring the shared live census to63;
there is no new Engine method or facade-type export. Core typed input uses the
existing `EvidenceRefV1`/`ResolvedEvidenceV1`/`SourceLocator` carriers. Rust source
coordinates remain `u64`; all source bytes, including valid control scalars,
remain unchanged inside the pure renderer.

### Bounded-grouping internal value comparison

Slice40B's GroupingDiagnostics carries engine-only, nonserialized comparison
state. Its documented doc-hidden same_grouped_sequence(&self,other)->bool value
method returns true only for two engine-minted matching witnesses; decoding
loses that state. It does not authenticate callers, requests, eligibility or
global ranking. Debug and ordinary public diagnostic equality omit the private
state. MCP combines this passive comparator with request/frozen/visibility and
complete stable-material proof; it exposes neither bytes nor comparison fields.
No Engine/namespace/package operation, Python/TS method or wire field is added.
See the [locked contract](../plans/0.8.37/slice-40/40b-continuation-lock.md).

## Precomputed query vector delta (0.8.37)

`SearchOptions`, `FrozenSearchOptions`, and `EvidenceSearchRequestV1` gain
additive `query_vector: Option<QueryVectorInput>` (default `None`), and the SDK
re-exports `QueryVectorInput` and `QueryVectorRepresentation` (all constructors
and builders live inside `impl` blocks with zero new free functions or governed
operations). `TextSearchOptions`, `ProjectedTextSearchOptions`, and
`SearchExpandOptions` intentionally omit `query_vector`. See the shared
[precomputed query vector contract](contracts/search-filter.md#8-compatible-precomputed-query-vector-input-0837)
and [frozen/evidence contract](contracts/graph-evidence.md#precomputed-query-vectors-under-frozen-and-evidence-authority-0837).

## Low-latency observability & error ergonomics delta (0.8.39)

[`ADR-0.8.39 #110`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md)
(`seq-456`) advances the shared live governed operation census (`64 -> 65`) with
`Engine::metrics_snapshot(&self) -> Result<MetricsSnapshot>`, re-exports
`ErrorCategory`, `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`,
`GraphFrontierStats`, and `ModelDeviceState`, and keeps the `50` shared error
classes unchanged:

- **Programmatic error classification:** `ErrorKind::category(self) -> ErrorCategory`,
  `ErrorKind::is_retryable(self) -> bool`, `Error::category(&self) -> ErrorCategory`,
  and `Error::is_retryable(&self) -> bool` implement the closed four-variant
  classifier (`Transient`, `Caller`, `Capacity`, `Fatal`) with locked
  instance-level refinements for `FrozenRead`, `Maintenance`, and
  `ErasureIncomplete` ([`contracts/errors.md`](contracts/errors.md#3-programmatic-error-classification--zero-echo-writevalidationerror-0839-adr-110)).
- **Static-only zero-echo `WriteValidation`:** `Error::Engine(EngineError::WriteValidation { field, reason })`
  exposes static field/reason diagnostics with zero caller-value echo.
- **SQLite-lock-free `status()` vs. governed `metrics_snapshot()`:** `Engine::status()`
  remains non-command and SQLite-lock-free (`lstat("-wal")` only);
  `Engine::metrics_snapshot()` composes `status()` with lock-free counters,
  fixed 24-bucket microsecond histograms, `D01`-redacted storage/projection/erasure
  gauges, and cached model/GPU/`tegra-pool` gauges.
- **Opt-in explain timings & `GraphFrontierStats`:** `QueryTrace.timings_ms` and
  `QueryTrace.graph_frontier` populate strictly when explained/profiled/sampled.

## Governed `read.catalog()` & `F3` `PropertyPredicate` delta (0.8.39)

[`ADR-0.8.39 #112`](../adr/ADR-0.8.39-governed-read-catalog.md) and
[`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
(`seq-456`) advance the shared live governed operation census (`65 -> 66`) while
keeping the `50` shared error classes unchanged:

- **Single-spelling `read::catalog(engine: &Engine) -> Result<CatalogV1>`:**
  Re-exports `CatalogV1` and its seven supporting `#[non_exhaustive]` DTOs
  (`CatalogBoundsV1`, `CatalogKindCountV1`, `CatalogPropertyKeyV1`,
  `CatalogCollectionEntryV1`, `CatalogProjectionEntryV1`,
  `CatalogEmbedderSummaryV1`, `CatalogNamespaceCountsV1`), executing on one
  `DEFERRED` reader transaction (`open_readonly`-compatible;
  [`contracts/search-filter.md`](contracts/search-filter.md#10-governed-readcatalog-store-introspection-0839)).
- **`F3` `PropertyPredicate` enum (`0` new verbs):** Re-exports the closed
  four-variant `PropertyPredicate::{Compare, In, And, Or}` enum with
  `PropertyPredicate::{compare, in_list, and, or}` across `SearchFilter`,
  `Filter` (`Predicate::Property`), `read::list`, `read::canonical_page`,
  `graph::expand`, and `collapse` (subject to `grouped_v1` working-byte
  ceilings; [`contracts/search-filter.md`](contracts/search-filter.md#9-f3-expanded-propertypredicate-in--bounded-andor-0839)).

## Graph neighbor pagination & truncation truthfulness delta (0.8.39)

[`ADR-0.8.39 #113`](../adr/ADR-0.8.39-graph-neighbor-pagination-and-truthfulness.md)
(`seq-456`) updates `graph::neighbors`, `graph::expand`, and `SearchExpandResult`
in place (`+0` governed operations; `66` shared ops unchanged) and re-exports
`GraphNeighborsPageV1` and `GraphTruncationReasonV1`:

- **`NeighborsOptions` & `graph::neighbors`:** `NeighborsOptions` adds
  `limit: Option<usize>` (`1..=250`, default `50`) and `cursor: Option<String>`
  (both defaulting to `None`); `graph::neighbors(engine, logical_id, depth, options)`
  returns `Result<GraphNeighborsPageV1>` with truthful `complete`,
  `truncation_reason`, and optional `fdbgc1.` `next_cursor`
  ([`contracts/graph-evidence.md`](contracts/graph-evidence.md)).
- **`graph::expand` & `SearchExpandResult`:** `GraphExpandRequestV1::with_cursor`
  passes opaque `fdbgc1.` continuations; `GraphExpandResultV1` surfaces root
  `schema_version = 2`, truthful `complete`, `truncation_reason`, and
  `next_cursor`; `SearchExpandResult` surfaces `complete` and `truncation_reason`.
