---
title: Rust Facade Interface (fathomdb)
date: 2026-12-31
target_release: 0.8.40
desc: Public contract of the lower-level fathomdb Rust facade crate (governed allowlist, operator/legacy-vec0-migrate feature gates, and Rust-specific deltas)
blast_radius: src/rust/crates/fathomdb/**; dev/design/bindings.md; dev/design/lifecycle.md; dev/design/retrieval.md
status: locked
---

# Rust Facade Interface (`fathomdb`)

Authoritative contract for the lower-level `fathomdb` Rust facade crate
(`src/rust/crates/fathomdb`). Cross-language operation semantics, request/response
shapes, and error categories are owned by [`dev/interfaces/contracts/`](README.md):

- [Open & config](contracts/open-config.md) ·
  [Write & actuate](contracts/write-actuate.md) ·
  [Projections](contracts/projections.md) ·
  [Search & filter](contracts/search-filter.md) ·
  [Graph & evidence](contracts/graph-evidence.md) ·
  [Erasure & maintenance](contracts/erasure-maintenance.md) ·
  [Errors](contracts/errors.md)

For the high-level application SDK crate (`fathomdb-sdk`, peer of Python and
TypeScript across all `66` governed operations), see [`rust-sdk.md`](rust-sdk.md).

## 1. Governed-surface contract (`AC-074`)

`fathomdb` exposes the curated governed Rust application surface rather than the
Python/TypeScript verb set. Three load-bearing properties hold (enforced by
`src/rust/crates/fathomdb/tests/governed_surface.rs`, `tests/reexports.rs`, and
byte-frozen `tests/no_recovery_surface.rs`):

1. **Positive allowlist (`GOVERNED_SURFACE_ALLOWLIST`, `79` types):** The facade
   re-exports the 79 compile-time-pinned governed types (`Engine`,
   `OpenedEngine`, `OpenReport`, `BackupReport`, `CompactReport`,
   `EngineStatus`, `WalReplicationMode`, `VectorRetentionMode`, `MetricsSnapshot`, `HistogramSnapshot`,
   `QueryTimings`, `GraphFrontierStats`, `ModelDeviceState`, `CatalogV1`,
   `CatalogBoundsV1`, `CatalogKindCountV1`, `CatalogPropertyKeyV1`,
   `CatalogCollectionEntryV1`, `CatalogProjectionEntryV1`,
   `CatalogEmbedderSummaryV1`, `CatalogNamespaceCountsV1`, `WriteReceipt`,
   `SearchResult`, `PreparedWrite`,
   `EngineError`, `EngineOpenError`, `CorruptionDetail`, `CorruptionKind`,
   `CorruptionLocator`, `OpenStage`, `RecoveryHint`, `SoftFallback`,
   `SoftFallbackBranch`, `CounterSnapshot`, `Subscription`, `ReadView`,
   `BoundaryCrossing`, `TraversalDirection`, `NodeRecord`, `SearchExpandResult`,
   `GraphNeighborsPageV1`, `GraphTruncationReasonV1`,
   `SearchFilter`, `Predicate`, `ScalarValue`, `ComparisonOp`,
   `ExtractDocument`, `IngestWithExtractorReceipt`, `Explanation`, `QueryTrace`,
   `PerHitExplain`, `SourceId`, `ExciseReport`, `ProjectionRuntimeStatus`,
   `ProjectionRuntimeStatusEntry`, `ProjectionRuntimeUnavailabilityReason`,
   `ProjectionStatusDenseReadiness`, `ArmDegradation`, `DegradationReason`,
   `SearchHit`, `IdSpace`, `IdSpaceKind`, `SnippetOptions`, `SnippetAnchor`,
   `SnippetV1`, `CeHitObservation`, `CeObservations`, `CePhase`,
   `CePoolSummary`, `CeScoreStatus`, `CeSearchOptions`, `CeWindowOptions`,
   `CeWinnerSpan`, `CollapseOptions`, `GroupingDiagnostics`,
   `GroupingSourceDiagnostics`, `GroupingStageDiagnostics`, `QueryVectorInput`,
   `QueryVectorRepresentation`), alongside explicitly documented additive facade re-exports
   (`EngineConfig`, `OpenOptions`, `SyncMode`, `DEFAULT_WAL_WARNING_THRESHOLD_BYTES`,
   `ScopePolicy`, `WriteOptions`,
   `EndpointValidationMode`, `ProjectionSpec`, `ProjectionRole`,
   `ProjectionDelta`, `DenseReadiness`, `ActivateStagedSourceV1`, and V1 request/response structs).
2. **Recovery-denylist absence (`recovery_denylist`):** No default governed type
   or `Engine` method has a name in `{recover, restore, repair, fix, rebuild}`
   (exact, case-insensitive) and no raw-SQL method is exposed. Enforced at the
   method level by `compile_fail` doctests in `fathomdb/src/lib.rs`
   (`governed_surface_method_absence_proof` and
   `release_surface_raw_sql_absence_proof`).
3. **`operator` feature gate (CLI-only operator seam):** Enabling
   `features = ["operator"]` (used by `fathomdb-cli`) un-gates the operator and
   recovery methods (`rebuild_projections`, `rebuild_vectors`, `excise_source`,
   `excise_collection_record`, `dump_*`, `trace_source_ref`, `truncate_wal`,
   `verify_embedder`, `check_integrity`, `pending_erasures`, `safe_export`,
   `recompute_mean`, `export_logical_archive_v2`, `import_logical_archive_v2`) and the operator-only report types/functions in
   `src/rust/crates/fathomdb/src/lib.rs` (originally 20 report types; currently
   53 types + 15 functions under `#[cfg(feature = "operator")]`, including
   `open_exclusive`, `open_for_recovery`, and
   `DataPlaneIntegrityRequestV1::new_unbounded`). Engine behavior
   is byte-identical with `operator` enabled.

## 2. Rust-specific types, traits & stability

- **`#[non_exhaustive]`:** Public structs and enums such as `OpenReport`,
  `PerHitExplain`, `EngineError`, and `EngineOpenError` carry
  `#[non_exhaustive]` so additive fields/variants do not break downstream
  exhaustiveness checks.
- **Companion embedder trait (`fathomdb-embedder-api`):** Runs on independent
  version **Axis E** (`0.8.0`). Production opens accept built-in BGE/Mean or
  explicit `EmbedderChoice::None` ([`contracts/open-config.md`](contracts/open-config.md));
  `fathomdb-embedder-api` trait signatures remain semver-guarded by
  `scripts/release/verify-embedder-api-no-drift.sh`.
- **Rust open & CUDA diagnostics:**
  - `OpenReport` exposes `` `visible_cuda_devices: Vec<CudaVisibleDevice>` ``
    containing process-visible CUDA UUIDs and `CUDA_VISIBLE_DEVICES`-relative
    ordinals.
  - A forced-CUDA failure remains `EngineOpenError::EmbedDevicePolicy` (never
    silently degrading to CPU or returning a live `Engine`).
  - `EngineOpenError::VectorEquivalenceMismatch` and
    `EngineOpenError::VectorVerification` carry zero-based `probe_ordinal`,
    `cause_code`, `cause_message`, `provider_kind`, and typed CUDA/provider
    payloads; cached TC-68 markers survive restart without certifying
    same-identity backend/driver drift.
  - Tegra private CUDA memory pool (`tegra-pool` with `embed-cuda` or
    `rerank-cuda` on aarch64 Linux) configures once per process via
    `EngineConfig` or `FATHOMDB_POOL_*` env vars; Rust reaches the pool through
    its device probe's `cuInit` (`module_load_init: not_at_load`).
  - CUDA library check (`driver`, `cublas`, `cublasLt`, `curand`, `nvrtc`) and
    compute-capability floor (`7.5` x86_64, `8.7` Jetson) run before device use.

## 3. Instrumentation, private qualification & non-presence

- **Engine-attached instrumentation/control:** `drain(timeout)`,
  `enable_telemetry(sink_path)`, `last_telemetry_query_id()`,
  `record_feedback(...)`, `counters()`, `status()`, `vector_retention()`,
  `metrics_snapshot()`, `set_profiling(bool)`, `set_slow_threshold_ms(u64)`,
  `attach_subscriber(Arc<dyn Subscriber>)`.
- **Facade Cargo features (`src/rust/crates/fathomdb/Cargo.toml`):** `default = []`,
  `operator`, `legacy-vec0-migrate` (CLI-only `sqlite-vec` bridge for pre-`41`
  `fathomdb migrate` upgrades — must **not** be enabled by SDK/application
  callers), `default-embedder`, `embed-cuda`, `tegra-pool`, `default-reranker`,
  `rerank-cuda`. Non-default private qualification/test seams
  (`slice30-observer`, `slice50-measurement`, `cuda-pool-observer`,
  `test-hooks`) live on `fathomdb-engine` / `fathomdb-sdk`, never on `fathomdb`
  default builds or published packages.
- **Stored mapped-head coverage (`0.8.29`):** Computed strictly over retained
  mapped heads in `_fathomdb_vector_spans` / `_fathomdb_vector_rows` using
  `i64::MAX` count bounds, `u128` byte/fraction arithmetic, and commit-only
  conservative cache reuse; `NULL` endpoints remain unknown.
- **Non-presence:** No raw SQL execution on default features, no custom
  numerical embedder admission on production opens, no automatic schema
  migration on `Engine::open`, no `restore` operation, and no global `fusion_mode`
  switch.

## CE observation/window delta (0.8.37)

The facade re-exports the CE control and receipt types. Its existing search entry points expose explicit opt-in observations/windows, sharing the default path and frozen authority contracts.

The shared [CE contract](contracts/search-filter.md#6-opt-in-ce-observations-and-sampled-windows-0837) owns bounds, statuses, exact bytes, phase statistics, error semantics and qualification limits.

## Bounded grouping delta (0.8.37)

The four grouping types join the curated facade allowlist (`55` to `59`),
without a new engine operation. Applicable existing full-arity search methods
accept optional `collapse`; absence preserves their original paths. The shared
[grouping contract](contracts/search-filter.md#7-opt-in-group-aware-bounded-search-0837)
owns active-only admission, finite work, diagnostics, ties and intentional
refusals. `Exact` mode and graph grouping are absent.

`QueryTrace.vector_hits` and `QueryTrace.dropped_edge_hits` keep their existing
`u32` fields and are route-qualified by `SearchResult.grouping`. When `grouping`
is `None`, `dropped_edge_hits` preserves the legacy counterfactual edge-FTS
census, saturation, and decode-error semantics. Under
`grouping.policy_id == "grouped_v1"`, `vector_hits` equals retained vector
candidates and `dropped_edge_hits` counts edge-FTS candidates delivered to the
grouped collector and then rejected by a node-scoped attribute predicate (exact
known-post-admission-work count `0`, never entering the legacy counterfactual
census, never encoding an unknown as zero, and never implying that no
SQL-filtered edges exist).

## Precomputed query vector delta (0.8.37)

`QueryVectorInput` and `QueryVectorRepresentation` join the curated facade
allowlist (`59` to `61`) with zero change to the governed operation census
(`63`), recovery denylist, or error taxonomy (`49`). Existing
`Engine::search_reranked_view_with_ce_options` and
`Engine::search_frozen_with_ce_options` keep their signatures intact;
`Engine::search_reranked_view_with_query_vector`,
`Engine::search_frozen_with_query_vector`, and
`EvidenceSearchRequestV1::{query_vector, with_query_vector}` expose optional
precomputed query vectors. See the shared
[precomputed query vector contract](contracts/search-filter.md#8-compatible-precomputed-query-vector-input-0837)
and [frozen/evidence contract](contracts/graph-evidence.md#precomputed-query-vectors-under-frozen-and-evidence-authority-0837).

## Cross-process read-only coexistence delta (0.8.38)

[`ADR-0.8.38 #108`](../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md)
adds `Engine::open_readonly`, `Engine::open_readonly_with_config`,
`Engine::open_readonly_with_choice_and_config`, `Engine::is_readonly(&self) -> bool`,
and `EngineError::ReadOnly` on the existing curated `Engine` and `EngineError`
facade types (governed SDK operation census advances `63 -> 64`, error taxonomy
advances `49 -> 50`). See
[`contracts/open-config.md`](contracts/open-config.md#5-cross-process-read-only-open-engineopen_readonly-0838)
and [`contracts/errors.md`](contracts/errors.md).

## Stage 1 WAL replication & status gauge delta (0.8.38)

[`ADR-0.8.38 #109`](../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md)
adds `WalReplicationMode` and `EngineStatus` to the curated facade allowlist
(`61 -> 63` types; zero change to the `64` governed SDK operations or `50`-class
error taxonomy), re-exports `DEFAULT_WAL_WARNING_THRESHOLD_BYTES` (`64 MiB`),
extends `EngineConfig` with `wal_replication_mode: Option<WalReplicationMode>`
and `with_wal_replication_mode`, adds
`EngineConfigurationError::ExternalLitestreamRequiresExplicitMaintenance`, and
exposes non-command instrumentation `Engine::status(&self) -> Result<EngineStatus, EngineError>`.
Under `WalReplicationMode::Standard`, `Engine::drain(&self, timeout_ms: u64)`
additionally runs a coordinated non-blocking WAL checkpoint (`PASSIVE`, plus
unpinned-only `busy_timeout(0)` `RESTART` above `1,000` frames with symmetric
`busy_timeout` restoration) within the remaining `timeout_ms` budget; `timeout_ms == 0`,
`open_readonly` handles, and `WalReplicationMode::ExternalLitestream` skip
checkpointing with zero SQLite locks, and checkpoint contention never fails a
completed `drain()`.
See [`contracts/open-config.md`](contracts/open-config.md#6-stage-1-wal-replication-mode--enginestatus-health-gauge-0838)
and [`contracts/erasure-maintenance.md`](contracts/erasure-maintenance.md).

## Low-latency observability & error ergonomics delta (0.8.39)

[`ADR-0.8.39 #110`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md)
(`seq-456`) adds five engine DTOs to the curated facade allowlist (`63 -> 68`
types: `MetricsSnapshot`, `HistogramSnapshot`, `QueryTimings`,
`GraphFrontierStats`, `ModelDeviceState`; `ErrorCategory` lives on
`fathomdb-sdk`), advances the governed SDK operation census (`64 -> 65` ops /
`107 -> 109` allowlist members) with `Engine::metrics_snapshot(&self) -> Result<MetricsSnapshot, EngineError>`,
and keeps the `50`-class error taxonomy and `SCHEMA_VERSION = 41` unchanged:

- **SQLite-lock-free `status()` vs. governed `metrics_snapshot()`:**
  `Engine::status()` remains strictly non-SQLite (`lstat("-wal")` only; never
  enters `maintenance_admission` or acquires SQLite locks). `Engine::metrics_snapshot()`
  enforces `ensure_open()` (returning `MaintenanceBusy` during exclusive
  `ErasureMaintenance`), composes `self.status()?` with lock-free `[AtomicU64; N]`
  counters, fixed 24-bucket power-of-2 microsecond histograms (`write_commit`,
  `writer_lock_wait`, `embed_dispatch_wait`, `reader_pool_wait`), on-demand RO
  SQLite storage/projection/erasure gauges (`D01` `ScopePolicy`-redacted to
  `storage_gauges_available: false` and `None` for scoped callers), and cached
  model/GPU/`tegra-pool` gauges (zero CUDA driver calls on pull).
- **Opt-in explain timings & bounded push channel:** `QueryTrace` adds
  `timings_ms: Option<QueryTimings>` and `graph_frontier: Option<GraphFrontierStats>`
  populated strictly when `explain = true`, profiling is enabled, or sampling
  triggers (zero new `Instant::now()` calls on ordinary `explain = false`
  queries). `BoundedChannelSubscriber` provides non-blocking `sync_channel(4096)`
  `try_send` drop-on-full delivery with engine-wide `dropped_events` accounting
  and re-entry guard.
- **Static-only zero-echo `WriteValidation`:** `EngineError::WriteValidation { field: Option<&'static str>, reason: &'static str }`
  replaces the unit variant while echoing zero caller-supplied values
  ([`contracts/errors.md`](contracts/errors.md#3-programmatic-error-classification--zero-echo-writevalidationerror-0839-adr-110)).

## Governed `read.catalog()` & `F3` `PropertyPredicate` delta (0.8.39)

[`ADR-0.8.39 #112`](../adr/ADR-0.8.39-governed-read-catalog.md) and
[`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
(`seq-456`) advance the curated facade allowlist (`68 -> 76` types) and governed
SDK operation census (`65 -> 66` ops / `109 -> 110` allowlist members) while
keeping the `50`-class error taxonomy, `core`/`runtime_controls`/`recovery_denylist`,
and `SCHEMA_VERSION = 41` unchanged:

- **Governed `Engine::read_catalog(&self) -> Result<CatalogV1, EngineError>`:**
  Re-exports the `8` `#[non_exhaustive]` catalog DTOs (`CatalogV1`,
  `CatalogBoundsV1`, `CatalogKindCountV1`, `CatalogPropertyKeyV1`,
  `CatalogCollectionEntryV1`, `CatalogProjectionEntryV1`,
  `CatalogEmbedderSummaryV1`, `CatalogNamespaceCountsV1`), executing on one
  `DEFERRED` reader snapshot compatible with `Engine::open_readonly` under
  `CatalogBudget` bounds and `D01` `ScopePolicy` nondisclosure
  ([`contracts/search-filter.md`](contracts/search-filter.md#10-governed-readcatalog-store-introspection-0839)).
- **Closed 4-variant `PropertyPredicate` enum (zero compat shims):** Replaces
  the pre-1.0 struct with `PropertyPredicate::{Compare { key, op, value }, In { key, values }, And(Vec<PropertyPredicate>), Or(Vec<PropertyPredicate>)}`
  and constructors `PropertyPredicate::{compare, in_list, and, or}` (adding `0`
  governed verbs; [`contracts/search-filter.md`](contracts/search-filter.md#9-f3-expanded-propertypredicate-in--bounded-andor-0839),
  [`wire.md`](wire.md)).

## Graph neighbor pagination & truncation truthfulness delta (0.8.39)

[`ADR-0.8.39 #113`](../adr/ADR-0.8.39-graph-neighbor-pagination-and-truthfulness.md)
(`seq-456`) advances the curated facade allowlist (`76 -> 78` types with
`GraphNeighborsPageV1` and `GraphTruncationReasonV1`) with `+0` extra governed
operations (`66` ops / `110` allowlist members unchanged) and `SCHEMA_VERSION = 41`
unchanged:

- **In-place `Engine::graph_neighbors(&self, root_logical_id, depth, direction, view, limit: Option<usize>, cursor: Option<&str>) -> Result<GraphNeighborsPageV1, EngineError>`:**
  Accepts `limit` (`1..=250`, default `50`) and opaque `fdbgc1.` `cursor`
  (`<= 2,048 B`), returning `GraphNeighborsPageV1 { schema_version: 1, nodes, complete, truncation_reason, next_cursor }`.
  `depth = 1` bypasses `cte_cap = 2500` via indexed direct keyset SQL;
  `depth = 2..=3` runs a `LIMIT 2501` probe + `LEFT JOIN` sentinel so `cte_cap`
  saturation surfaces `complete = false`, `truncation_reason = Some(CteCap)`,
  and `next_cursor = None`. Reader-pool channel carries `Result<GraphNeighborsPageV1, EngineError>`
  so `Page`, `FrozenRead(StateDrifted)`, and `GraphExpansion` errors propagate unaltered.
- **Paginated `graph_expand` (`Option A` root `RESULT_SCHEMA_VERSION = 2`):**
  `GraphExpandRequestV1` adds optional `cursor` (`with_cursor`); `GraphExpandResultV1`
  emits root `schema_version = 2` (nested sub-objects remain `1`), truthful
  `complete`, `truncation_reason`, and `next_cursor`; `fdbgev1.` binds
  `request.cursor` under tag `5` when present ([`contracts/graph-evidence.md`](contracts/graph-evidence.md),
  [`wire.md`](wire.md)).
- **Truthful `SearchExpandResult`:** Adds `complete: bool` and
  `truncation_reason: Option<GraphTruncationReasonV1>` reflecting BFS expansion
  bounds only (never conflating `search_limit`).
