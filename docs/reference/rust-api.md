# Rust API

Crate: `fathomdb` (`0.8.40`; prepared for publication; newest published release: `0.8.39`). The facade re-exports the supported application
surface from `fathomdb-engine`; generated item-level documentation is published
at [`docs.rs/fathomdb`](https://docs.rs/fathomdb/). The locked
[Rust interface](https://github.com/fathomadb/fathomdb/blob/main/dev/interfaces/rust.md)
owns the contract and feature-gating details.

## Surface model

This facade is not namespace-identical to the Python and TypeScript SDKs;
for that surface in Rust, use [`fathomdb-sdk`](rust-sdk.md) (`0.8.40`). Application
operations are inherent `Engine` methods and public carriers are facade
re-exports. The default feature set contains no recovery-named or raw-SQL
method. The `operator` feature enables the diagnostic and recovery seam used by
`fathomdb-cli`.

The established core remains `Engine::open`, `Engine::write`,
`Engine::search`, `Engine::close`, and schema configuration. `PreparedWrite`
is non-exhaustive; downstream matches require a wildcard arm.

## Process-start runtime configuration

Call `fathomdb::admin::configure_runtime(RuntimeSqliteMode)` before the first
Engine opens. `RuntimeSqliteMode` is `Performance` or `Diagnostics`; success
returns `RuntimeConfiguration`. Identical calls are idempotent, while late or
conflicting calls return `RuntimeConfigurationError`. With no explicit call,
the first open selects performance.

## 0.8.25 data-plane additions

| Capability | Engine method or facade entry point | Principal result |
| ---------- | ----------------------------------- | ---------------- |
| Atomic caller-decided batch (`1–128` ops) | `Engine::actuate` | `ActuationReceiptV1` |
| Source-dependency registration | `Engine::register_source_dependency` | `SourceDependencyV1` |
| Dependencies for a source | `Engine::dependencies_for_source` | `DependencyListV1` |
| Dependency for a derived revision | `Engine::dependency_for_derived` | `Option<SourceDependencyV1>` |
| Keyed closure status | `Engine::read_dependency_closure` | `Option<ClosureStatusV1>` |
| Mint frozen authority | `Engine::freeze_read_context` | `FrozenReadContextV1` |
| Frozen retrieval | `Engine::search_frozen` | `SearchResult` |
| Frozen search plus expansion | `Engine::search_expand_frozen` | `SearchExpandResult` |
| Evidence-bearing retrieval | `Engine::search_with_evidence` | `EvidenceSearchResultV1` |
| Exact evidence resolution | `Engine::resolve_evidence` | `ResolvedEvidenceV1` |
| Exact graph artifact evidence | `Engine::resolve_graph_evidence` | `ResolvedGraphEvidenceV1` |
| Dependency trace | `Engine::trace_dependency` | `DependencyTraceResultV1` |
| Canonical pagination | `Engine::read_canonical_page` | `PageV1<NodeRecord>` |
| Operational-state point read | `Engine::read_operational_state` | `Option<OperationalStateRecordV1>` |
| Operational-state pagination | `Engine::read_operational_state_page` | `PageV1<OperationalStateRecordV1>` |
| Projection-generation status | `Engine::read_projection_generation_status` | `ProjectionGenerationStatusV1` |
| Receipt-keyed mutation readiness | `Engine::read_mutation_projection_status` | `MutationProjectionStatusV1` |
| Constrained graph expansion | `Engine::graph_expand` | `GraphExpandResultV1` |

Versioned provenance is carried by `PreparedWrite::ProvenancedNode` and
`PreparedWrite::ProvenancedEdge`, using `WriteProvenanceV1`, immutable revision
IDs, `CanonicalHash`, and exact `SourceLocator` values. The legacy write
variants remain available.

The frozen-read, evidence, trace, page, projection-generation, graph-expansion,
dependency, closure, and actuation families are closed version-1 contracts.
Rust uses `u64` for native counters and boundaries; Python and TypeScript
serialize the corresponding values as canonical decimal strings.

Explained `search_frozen` and `search_with_evidence` results carry finalized,
non-empty correlation identities. See
[Frozen evidence](../guides/frozen-evidence.md) for the canonical evidence flow
and retry rules.

## 0.8.28 retrieval and maintenance

The core facade exposes `search_text_only_filtered_with_view` with an optional
`SearchFilter`; existing unfiltered entries delegate to it. Eligibility is
applied before direct node/edge body-FTS caps, deduplication, ranking and limit.
See [filter semantics](../guides/hybrid-search-filtering.md) for metadata and
historical-view limits. Application SDK users pass `TextSearchOptions.filter`.

`0.8.28–0.8.30` used format 37, `0.8.31` used format 38, `0.8.32` used format
39, `0.8.34`/`0.8.35` used format 40, `0.8.36`–`0.8.39` used format 41 Path A,
and `0.8.40` uses format **42** Path A
(`_fathomdb_schema_migrations` ledger + fresh `PRAGMA auto_vacuum = INCREMENTAL`;
under `ADR-0.8.36` `H2`, `37..=40 -> 42` requires explicit offline
`fathomdb migrate`, while SDK `migrate = true` upgrades committed Schema
`41 -> 42` in-process and refuses `< 41` stores fail-closed with
`IncompatibleSchemaVersion`).
`PhysicalErasurePolicy` is persisted; the typed queue/status/withdraw APIs and
owned `ErasureMaintenance` handle implement the
[explicit-maintenance contract](../operations/erasure.md#schedule-an-explicit-maintenance-window).
Open mismatch/verification failures return no Engine. Production provider choice
is built-in default or none, with no caller-provider injection.

## 0.8.31 properties, operational discovery, endpoint integrity, traversal predicates, and fused seeding

- `PreparedWrite` (`Node`, `Edge`, `ProvenancedNode`, `ProvenancedEdge`)
  accepts optional inline JSON `properties`, materialized alongside `body`
  properties into `canonical_property_values` (returned on `NodeRecord` and
  `SearchHit`).
- `SearchFilter.property_predicates` adds typed inline property predicates
  (`eq`, `ne`, `lt`, `lte`, `gt`, `gte`) alongside `attributes`. In frozen
  evidence flows (`search_with_evidence`, `resolve_evidence`,
  `resolve_evidence_many`, `graph_expand(include_evidence = true)`,
  `resolve_graph_evidence`), `property_predicates` is artifact-scoped (cleared
  on canonical source authorization alongside `kind` and `source_type`) while
  access-bearing `attributes`, lifecycle, dependency closures, and `ScopePolicy`
  remain source-enforced; `trace_dependency` retains symmetric endpoint
  enforcement across the full `ReadContextV1.eligibility`. On `GraphArm` hits,
  `SearchHit.source_id` preserves the traversed edge's `source_id` while
  `ResolvedEvidenceV1.source_id` reports the returned node artifact's canonical
  provenance source.
- `ProjectionSpec` adds `entity_class` (`Node` or `Edge` projection targeting)
  and `vector_kinds` (opt-in custom node kinds enrolled in `_fathomdb_vector_kinds`
  alongside the 7 built-in defaults; reserved `"edge_fact"` is rejected).
- `Engine::read_operational_collections` and
  `Engine::read_operational_collection_info` enumerate and inspect declared
  operational collections (conflicting `kind` re-registration is refused with
  `EngineError::WriteValidation`).
- `Engine::write` validates every edge in the batch (including in-batch
  superseded edges and mixed-`source_id` batches) against active,
  non-superseded endpoint nodes (`state = 'active'`, `superseded_at IS NULL`),
  failing atomically with `EngineError::WriteValidation` on violation and
  reporting `WriteReceipt.dangling_edge_endpoints == 0` on every commit.
  Same-batch forward references and active self-loops commit normally;
  `Engine::actuate` applies `1–128` operations atomically per batch (split
  larger derivations across sequential batches) and retains
  `ActuationOutcomeV1::Refused` (`ReferenceUnavailable`). Prior to `0.8.39`,
  `Engine::graph_neighbors` enforced a silent `50`-result cap; in `0.8.39`
  (`ADR #113`) it returns `GraphNeighborsPageV1` with truthful `complete`,
  `truncation_reason`, and authenticated `fdbgc1.` cursor pagination.
- `GraphExpandRequestV1` is `#[non_exhaustive]` with
  `GraphExpandRequestV1::new(...)` and fluent builders for closed inline
  `edge_predicates` and `target_predicates` (`<= 32` each, implicit `AND`;
  malformed predicates return `GraphExpansionErrorReasonV1::GraphEdgePredicatesInvalid`
  or `GraphTargetPredicatesInvalid`) plus optional mutually exclusive
  knowledge-time bounds `as_of_write_cursor: Option<u64>`
  (`.with_as_of_write_cursor(u64)`) and `as_of_epoch_ms: Option<i64>`
  (`.with_as_of_epoch_ms(i64)`). Setting both bounds or passing JSON `null` on
  wire refuses with `GraphExpansionErrorReasonV1::GraphContextInvalid`
  (`/asOfEpochMs` or `/asOfWriteCursor`). Default current-time expansion pushes
  `superseded_at IS NULL`, `kind`, and bitemporal `[t_valid, t_invalid)` gating
  into indexed SQL (`UNION ALL` for `TraversalDirection::Both`); historical
  `as_of` mode composes orthogonally with `ReadView.valid_as_of`, resolves
  `as_of_epoch_ms` via `_fathomdb_commit_timestamps_ms_idx` (cursor `0` yields
  empty query seeds and `GraphSeedUnavailable` for explicit seeds), evaluates
  declared `Filterable` keys inline on superseded revisions, honors
  current-state `Engine::transition` and erasure/closure-barrier subordination,
  and supports `include_evidence: true` with `Frozen` context
  (`artifact_lifecycle.superseded == true` when later superseded).
- `GraphSeedMode`, `GraphArmSeedSource`, and `GraphArmOptions` configure
  opt-in graph-arm seeding (`GraphFts` default, `FusedTopK`, `Both`),
  `graph_seed_k` (`1..=100`), `graph_edge_kinds`, and `graph_edge_predicates`
  on `Engine::search_reranked_view_with_graph_options`,
  `Engine::search_frozen_with_graph_options`, and `#[non_exhaustive]`
  `EvidenceSearchRequestV1::new(...)`. `PerHitExplain` reports
  `graph_seed_source`, `graph_hop_depth`, and `vector_cosine: Option<f64>`
  (pre-RRF cosine similarity in `[-1.0, 1.0]` on the opt-in `explain = true`
  path whenever `vector_rank.is_some()`, `None` otherwise or for zero-norm
  vectors), and `EvidenceGraphOriginV1`
  reports `seed_source`.
- `Engine::resolve_evidence_many`, `EVIDENCE_RESOLVE_MANY_MAX` (`50`),
  `EvidenceResolveManyRequestV1`, and `EvidenceResolveManyItemV1` resolve
  bounded batches of evidence references in one read snapshot with duplicate
  preservation and per-slot nondisclosing refusals (`"/evidenceRefs/{i}"`).
- `Engine::search_reranked_view_with_hints`, `Engine::search_frozen_with_hints`,
  `EvidenceSearchRequestV1::with_hints(bool)`, and `SearchResult.hints` expose
  opt-in agent search hints (`Hint`, `HintAction`, `HintReason`, `HintMode`,
  `HintArm`, `HintCause`) with zero overhead when `false`.
- `OpenReport` exposes `reranker_compiled`, `cuda_compiled`, and
  `rerank_available` without triggering network I/O or GPU allocation.

## 0.8.32 caller scope isolation and Schema 39

- **Single-scope default:** By default a database is single-scope /
  single-agent (`EngineConfig.scope_policy == ScopePolicy::Unscoped`,
  storing `scope = ""`). Multi-agent or shared stores opt into isolation via
  `ScopePolicy` (`single`, `read_only`, `read_write`) and
  `EngineConfig::with_scope_policy` (`EngineConfig` remains non-`#[non_exhaustive]`).
- **Declared WAL durability sync mode (`SyncMode`, 0.8.32):** `fathomdb`
  re-exports `SyncMode::{Normal, Full}` (`as_pragma()` / `as_str()`), configured
  via `EngineConfig.sync_mode: Option<SyncMode>` or
  `EngineConfig::with_sync_mode(SyncMode)`. `None` resolves to
  `SyncMode::Normal` (`PRAGMA synchronous = NORMAL` — zero corruption and
  checkpoint-bounded atomic prefix recovery); opt-in `SyncMode::Full` configures
  `PRAGMA synchronous = FULL` (per-commit WAL `fsync`, strict zero loss of
  client-acknowledged commits on an `fsync`/`FLUSH`/`FUA`-honoring local POSIX
  storage stack) on both writer and projection/runtime connections.
- **Facade exports & accessor:** `fathomdb` re-exports `ScopePolicy`,
  `ScopePolicyError`, `MAX_READ_SCOPES` (`32`), and `MAX_SCOPE_TOKEN_BYTES`
  (`128`); `Engine::scope_policy(&self) -> &ScopePolicy` inspects the bound
  policy, and `FrozenReadContextV1` binds its SHA-256 digest.
- **Scoped `search_expand`:** `Engine::search_expand` and
  `Engine::search_expand_with_limit` take trailing `view: Option<ReadView>`.
- **Schema 39+ & `EngineError::ScopeViolation`:** `SCHEMA_VERSION = 39` added
  composite `(scope, ...)` keys/indexes, scoped vector metadata (upgraded to
  Path A `_fathomdb_vector_*` packed tables in Schema `41` and extended with
  `active_head_count` / `vector_retention` in Schema `42`), scoped triggers,
  partitioned frozen-read visibility watermarks
  (`_fathomdb_scope_visibility_watermarks` + `global_struct_gen`/`global_struct_nonce`),
  and declarative `fathomdb_schema::TABLE_MANIFEST`. Disjoint-`kind` additive
  writes/actuations, `AppendOnlyLog` appends, `LatestState` upserts (against
  non-`OperationalState` surfaces), disjoint-scope writes/lifecycle/erasure, and
  disjoint-`(scope, kind)` background vector commits produce zero unintended
  drift on `FrozenReadContextV1` (raw FTS5 `bm25()` scores remain corpus-wide
  and are not frozen across disjoint additive writes; in
  `Engine::resolve_evidence_many`, drifted `Edge`/`GraphArm` slots refuse
  per-slot while unaffected node-only slots resolve). Unauthorized writes on
  read-only handles return `EngineError::ScopeViolation`, while cross-scope
  endpoint/evidence lookups preserve D-01 nondisclosure.
- **Opt-in bulk write mode (`EndpointValidationMode`, `WriteOptions`, `Engine::write_with_options`):**
  Default `Engine::write` and `Engine::actuate` remain strictly endpoint-validated
  (`WriteReceipt.dangling_edge_endpoints == 0` on every commit). Re-exported
  `WriteOptions::bulk_non_strict()` (`EndpointValidationMode::BulkNonStrict`)
  with `Engine::write_with_options(&self, batch, options)` admits out-of-order
  same-scope edges and returns exact `WriteReceipt.dangling_edge_endpoints`
  counts (`0`/`1`/`2` per surviving active edge; `0` for node-only batches)
  while still rejecting cross-scope active endpoints and read-only handles
  atomically with `EngineError::ScopeViolation`. Under the `operator` feature,
  `DataPlaneIntegrityCheckV1::EdgeEndpointIntegrity` (`"edge_endpoint_integrity"`)
  and `check_integrity` detect dangling (`dangling_edge_endpoint`) and
  cross-scope (`cross_scope_edge_endpoint`) active edges read-only.
- **Visibility state, `create_if_missing`, and atomic `PutLatestState` (Pin C):**
  `Engine::read_visibility_state` returns `VisibilityStateV1` on one deferred
  reader transaction without acquiring the writer lock (`EP-01`).
  `Engine::open_with_choice_config_and_create` supports
  `create_if_missing: false` (`EP-07`), checking existence under the sidecar
  lock before CUDA/embedder setup, failing missing or zero-length paths with
  `EngineOpenError::DatabaseNotFound`, leaving no SQLite file behind, and
  removing the `.lock` file if this call created it. `ActuationOperationV1::PutLatestState(LatestStateActuationV1)`
  atomically upserts a schema-validated `latest_state` operational checkpoint
  inside `Engine::actuate` under the opener-bound caller `scope`.
- **Shared-bucket `Engine::purge` receipt preservation (`WP-41A`):**
  Single-node `Engine::purge(logical_id)` narrows actuation receipt redaction to
  purged entity/revision references rather than redacting the entire `source_id`
  bucket (preserving idempotent `operation_id` replay for surviving siblings
  sharing `source_id`, while `Engine::erase_source` and batch
  `Engine::erase_sources(&[&str])` continue redacting the whole matching
  `source_id` bucket(s)), and maintains monotonic cursor floors across
  post-purge writes.
- **Query scaling (`WP-41B`):** `Engine::search_with_evidence` with
  `include_explanation = false` captures lightweight `EvidenceContributionV1`
  without triggering `explain = true` cosine/status/`PerHitExplain` overhead,
  and `Engine::read_get` / `Engine::read_get_many` with
  `ReadView { include_superseded: true, .. }` execute an indexed `SEARCH`-only
  SQL lookup without full-table scans.

## 0.8.36+ Day-2 maintenance, Schema 42 migration, and `.lock` hardening

- **Schema 40–42 & opt-in open-time migration (`Engine::open_with_choice_config_create_and_migrate`):**
  Fresh/empty stores bootstrap at the release's current schema (`42` Path A in
  `0.8.40`; `41` in `0.8.36`–`0.8.39`; `40` in `0.8.35`, with
  `_fathomdb_schema_migrations` ledger + `PRAGMA auto_vacuum = INCREMENTAL`).
  Existing Schema 37–39 stores upgraded in place retain `PRAGMA auto_vacuum = NONE`
  until rebuilt via `fathomdb export` / `fathomdb import`. Default opens remain
  strictly `CurrentOnly`. Under `ADR-0.8.36` (`H2`), upgrading legacy
  pre-Schema-`41` (`37..=40`) `vec0` stores to Schema `42` requires offline
  `fathomdb migrate --backup-dir <dir> <db_path>` (only `fathomdb-cli` carries
  `legacy-vec0-migrate`); passing `migrate = true` with `Some(backup_dir)` on
  SDK/facade builds upgrades committed Schema `41 -> 42` atomically with a
  SHA-256-verified backup (acting as a no-op on Schema `42`) and refuses `< 41`
  stores fail-closed with `IncompatibleSchemaVersion` while preserving
  `phase='queued'` erasure requests (returning `EngineOpenError::MigrationError
  { schema_version_before, schema_version_current, step_id }` on DDL failure).
  Opening refuses symlink and reparse-point `.lock` sidecars before lock
  acquisition.
- **Hot backup (`Engine::backup`):** Executes `VACUUM INTO` on a pooled reader
  connection without acquiring the writer mutex (under the open `.lock`),
  verifies `PRAGMA integrity_check == "ok"`, writes a companion
  `<out_path>.sha256` digest file, refuses existing targets/symlinks/live-DB
  collisions, and returns `BackupReport` (`path`, `sha256`, `bytes`,
  `schema_version`). Restore remains CLI-only.
- **Online incremental compaction (`Engine::compact(&self, max_pages: u32) -> Result<CompactReport, EngineError>`):**
  Reclaims up to `max_pages` freelist pages in chunked `PRAGMA
  incremental_vacuum` passes on `auto_vacuum = INCREMENTAL` stores followed by
  `PRAGMA wal_checkpoint(PASSIVE)`, returning `CompactReport` (legacy migrated
  stores with `auto_vacuum = NONE` skip vacuum with `auto_vacuum_mode: "none"`
  and `pages_reclaimed: 0` while still checkpointing WAL passively).

## Errors

Methods return `EngineError` or `EngineOpenError` and preserve the typed
sub-errors re-exported by the facade, including `ProvenanceError`,
`DependencyError`, `DependencyClosureError`, `ActuationError`,
`FrozenReadError`, `ProjectionGenerationError`, `PageError`, `EvidenceErrorV1`,
`DependencyTraceErrorV1`, and `GraphExpansionErrorV1`. Match non-exhaustive
engine errors with a wildcard arm.

## Operator boundary

Enable the `operator` feature only for diagnostics, migration, export/import,
or recovery. It exposes report types and functions used by `fathomdb doctor`,
`fathomdb recover`, `fathomdb export` / `import`, and offline `fathomdb migrate`
(`migrate_37_to_38`, `migrate_38_to_39`, `migrate_to_current`,
`plan_migration_chain`, `read_migration_history`, `restore_migration_backup`,
`export_logical_archive_v2`, `import_logical_archive_v2`, `compact_offline`,
`verify_export_file`, `inspect_data_plane_integrity`, `open_for_recovery`,
`MigrateReport`, `VerifyExportReport`, `LogicalExportV2Report`,
`LogicalImportV2Report`), including the resumable and unbounded
data-plane-integrity path (`DataPlaneIntegrityRequestV1::new_unbounded`). Python and
TypeScript do not expose an SDK equivalent of the doctor or recovery surface
(while `backup`, `compact`, and opt-in open-time migration are governed SDK
operations).

## See also

- [Install — Rust](../install/rust.md)
- [Python API](python-api.md)
- [TypeScript API](typescript-api.md)
- [CLI](cli.md)
- [Errors](errors.md)

## 0.8.37 retrieval, bounded grouping, and precomputed query vectors

### Actual CE scores and sampled windows (`Slice 20`)

The `0.8.37` implementation adds opt-in actual raw-score receipts and bounded
sampled-window scoring to ordinary, frozen and evidence-bearing SDK search.
Default head scoring remains unchanged. Enable observations alone to inspect
actual logits without changing the scoring policy; windows imply observations.

The facade re-exports `CeSearchOptions`, `CeWindowOptions` and the CE receipt
types for its explicit search option entry points.

Window bounds are 1–4 windows/candidate, 1–160 pairs/query, 4096 query UTF-8
bytes before tokenization, 128 query tokens, 64KiB original body bytes and
16,384 body tokens. Every offered query/window pair fits 512 packed positions.
Over-budget or invalid input is refused. Winner offsets are original half-open
UTF-8 bytes with exact body SHA-256, distinct from stored-vector snippet head
coverage. Best means the highest measured logit among sampled windows.

Receipts distinguish measured zero, neutral failure, model unavailable, disabled
and out-of-pool status. Full seed/final pool summaries include losing candidates;
query work counters distinguish cache reuse and scorer API calls. Missing scores
are null/None, never fabricated zeroes. Version locators are store/snapshot-local,
not artifact provenance. No global exact-ranking, general answer-quality or
engine-abstention guarantee follows. MCP explicitly refuses these controls and
directs clients to SDK CE routes.

### Group-aware bounded search (`Slice 40B`, `grouped_v1`)

The facade re-exports `CollapseOptions`, `GroupingDiagnostics`,
`GroupingSourceDiagnostics`, and `GroupingStageDiagnostics` for opt-in bounded
grouping (`collapse_by`, `max_per_group` `1..=100`, default `1`) over active
lifecycle rows keyed authoritatively from `canonical_property_values`. Grouped
results populate `SearchResult.grouping` (`policy_id = "grouped_v1"`, truthful
`domain_complete` / `stop_reason` / `source_domains_complete`, withheld
internal vector scan counts `None`) and route-qualify
`QueryTrace.dropped_edge_hits` (`0` post-admission collector rejections under
`grouped_v1`). Combining `collapse` with `use_graph_arm`, `search_expand*`,
`include_superseded`, or `include_inactive` fails closed with
`InvalidArgument`. Stateless evidence helpers (`pack_evidence`,
`map_ce_winner_to_evidence`) live on the application SDK (`fathomdb-sdk`).

### Compatible precomputed query vectors (`Slice 50`)

The facade re-exports `QueryVectorInput` and `QueryVectorRepresentation`
(`UncenteredNormalizedF32`) for provider-free dense and hybrid search on
`EmbedderChoice::None` opens against compatible default-cohort stores
(`profile = "default"`, `"fathomdb-bge-small-en-v1.5"`, `dimension = 384`).
Non-finite values, `f64 -> f32` overflow, zero norm, and L2 norms outside
`1.0 ± 1e-4` fail closed (`InvalidArgument`), `-0.0` canonicalizes to `+0.0`
without silent renormalization or boundary `mean_vec` subtraction, and
`_fathomdb_embedder_profiles` snapshot state is bound into
`FrozenReadContextV1` (`SERVING_DOMAIN_V4` on Schema `>= 41`) and
`EvidenceRefV1`. Profile identity fields check compatibility only (not
cryptographic provenance); lexical and `search_expand*` routes exclude
`query_vector`.

## 0.8.38 cross-process read-only coexistence, Stage 1 replication & WAL checkpointing

- **`Engine::open_readonly` & `EngineError::ReadOnly`:** Re-exports
  `Engine::open_readonly` (and config/choice variants), `EngineStatus`,
  `WalReplicationMode`, and `DEFAULT_WAL_WARNING_THRESHOLD_BYTES` (`63` governed
  facade types in `GOVERNED_SURFACE_ALLOWLIST`). `open_readonly` acquires shared
  never-unlinked `<db>.rlock` (with `0555` read-only directory `immutable=1`
  fallback) and fails closed with `EngineError::ReadOnly` on every mutating path.
- **Stage 1 replication & coordinated WAL checkpoints (`ADR #109`):** Default
  `WalReplicationMode::Standard` sets explicit `PRAGMA wal_autocheckpoint = 1000`
  and runs coordinated post-`drain()` and bulk-ingest checkpoints without
  blocking concurrent `open_readonly` readers; opt-in
  `WalReplicationMode::ExternalLitestream` disables autonomous checkpoints
  (`wal_autocheckpoint = 0`, `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`), reconciles
  fail-closed with `ExplicitMaintenance` GDPR physical erasure, and surfaces
  lightweight `stat("-wal")` health telemetry via `Engine::status()`.

## 0.8.39 observability, `read_catalog`, `F3` predicates & `1F` graph pagination

- **Low-latency observability & error ergonomics (`ADR #110`):** Re-exports
  `MetricsSnapshot`, `HistogramSnapshot` (24 power-of-2 microsecond buckets with
  `percentile_upper_us(p)`), `ModelDeviceState`, `QueryTimings` (11 opt-in
  stage-timing fields on `QueryTrace.timings_ms`), and `GraphFrontierStats`.
  `Engine::metrics_snapshot(&self)` composes SQLite-lock-free `EngineStatus`
  with on-demand storage/WAL/freelist/model/erasure gauges and non-blocking
  drop-on-full `dropped_events`. `EngineError` and `EngineOpenError` expose
  `category_label(&self) -> &'static str` and `is_retryable(&self) -> bool`,
  and `EngineError::WriteValidation { field, reason }` carries static zero-echo
  diagnostics. Internal `tracing::debug_span!` spans are gated behind the
  default-off `tracing-spans` Cargo feature.
- **Bounded store catalog (`ADR #112`) & `F3` predicates (`ADR #111`):**
  Adds `Engine::read_catalog(&self) -> Result<CatalogV1, EngineError>`
  (re-exporting `CatalogV1`, `CatalogBoundsV1`, `CatalogKindCountV1`,
  `CatalogPropertyKeyV1`, `CatalogCollectionEntryV1`, `CatalogProjectionEntryV1`,
  `CatalogEmbedderSummaryV1`, and `CatalogNamespaceCountsV1`, running on a
  single deferred reader tx compatible with `open_readonly`). Extends
  `PropertyPredicate` with `In { key, values }`, `And(Vec<PropertyPredicate>)`,
  and `Or(Vec<PropertyPredicate>)`, additive encode-only `0x50 0x02`
  `FrozenReadContextV1` framing, and Path A `PackedAttrOp::InSet` pushdown.
- **`1F` graph pagination (`ADR #113`) & opt-in CPU pacing (`ADR #115`):**
  Re-exports `GraphNeighborsPageV1` and `GraphTruncationReasonV1` (`ResultLimit`,
  `WorkLimit`, `CteCap`), bringing the governed facade to `78` exported types.
  Bumps root `GraphExpandResultV1` schema version to `2`, detects `cte_cap = 2500`
  truncation at depth `2..=3`, and adds authenticated `fdbgc1.` (`<= 2,048 B`)
  cursor pagination across `graph_neighbors` and `graph_expand`. Candle CPU
  batch pacing (`ADR #115`) remains fail-closed opt-in (`enabled = false`
  default, `PART A: DEFERRED`, `1H-3` unparked).

## 0.8.40 vector retention & staged parent-chunk cutover

- Re-exports `VectorRetentionMode` (`78 -> 79` facade types) and
  `ActivateStagedSourceV1`, adds `Engine::vector_retention()`, and surfaces
  `CompactReport.vector_chunks_compacted`. See the
  [Configuration and Behavior Reference](config.md#configuration-and-behavior-reference)
  for full defaults and behavioral rules.
