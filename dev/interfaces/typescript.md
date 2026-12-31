---
title: TypeScript SDK Interface (fathomdb)
date: 2026-12-31
target_release: 0.8.40
desc: Public contract of the TypeScript/Node fathomdb package and its TypeScript-specific deltas over shared capability contracts for 0.8.40
blast_radius: src/rust/crates/fathomdb-napi/**; src/ts/src/**; src/ts/tests/**
status: locked
---

# TypeScript SDK Interface (`fathomdb`)

Authoritative contract for the TypeScript / Node.js `fathomdb` package
(`src/ts/src/` + napi-rs native addon `src/rust/crates/fathomdb-napi`) covering
all **`66` live governed operations**
([`docs/generated/sdk-operation-map.md`](../../docs/generated/sdk-operation-map.md)).

Shared operation semantics, defaults, validation rules, and error categories are
owned by [`dev/interfaces/contracts/`](README.md):
[open-config](contracts/open-config.md) ·
[write-actuate](contracts/write-actuate.md) ·
[projections](contracts/projections.md) ·
[search-filter](contracts/search-filter.md) ·
[graph-evidence](contracts/graph-evidence.md) ·
[erasure-maintenance](contracts/erasure-maintenance.md) ·
[errors](contracts/errors.md).

## 1. Packaging, default embedder & build-boundary posture

- **Supported Node.js LTS window & npm pin:** `src/ts/package.json` declares
  `engines.node = ">=24 <25 || >=26 <27"` (Node `24 LTS` and Node `26 LTS`,
  retiring odd-numbered EOL Node `25` and excluding Node `22`) and
  `packageManager = "npm@11.21.0"`. Platform-specific optional packages under
  `src/ts/npm/*/` and `src/ts/npm-tegra/linux-arm64-gnu-tegra/` carry no
  `engines.node` field; the thin root `fathomdb` package is the sole runtime
  constraint authority.
- **Built-in embedder compiled in:** Released Node.js platform packages
  (`fathomdb-<platform>`) are compiled with `default-embedder`; the ordinary CPU build does not enable
  `default-reranker`. CE requires a CE-enabled compiled profile (CUDA reranking
  has its own artifact profile), so `Engine.open(path, { useDefaultEmbedder: true })`
  works without rebuilding; `useDefaultEmbedder: false` (default) opens
  provider-free.
- **No `test-hooks` in shipped packages:** Dev-only `test-hooks` never ship in
  published npm tarballs and do not exist in installed packages.
- **Platform package resolution:** Main package `fathomdb` resolves the matching
  optional platform package (`fathomdb-linux-x64-gnu`, `fathomdb-linux-arm64-gnu`,
  `fathomdb-darwin-x64`, `fathomdb-darwin-arm64`, `fathomdb-win32-x64-msvc`);
  unsupported hosts throw `UnsupportedPlatformError`.
- **Parity pins:** `src/ts/tests/sdk-surface-parity.test.ts` (`66/66` governed
  ops, `ENGINE_NON_COMMAND`, `PACKAGE_NON_COMMAND`), `src/ts/tests/surface.test.ts`,
  and `scripts/check-sdk-surface-parity.py` enforce exact contract parity.

## 2. TypeScript runtime & typing conventions

- **Async Promise API:** I/O and engine operations return `Promise<T>`, running
  Rust/SQLite/embedder work off the Node.js event loop via napi-rs async tasks.
- **`camelCase` spelling:** All methods, option keys, and DTO fields use
  `camelCase` (for example `writeWithOptions`, `freezeReadContext`,
  `searchTextOnly`, `searchProjectedText`, `searchWithEvidence`,
  `resolveEvidenceMany`, `resolveGraphEvidence`, `scopePolicy`, `syncMode`,
  `createIfMissing`, `completedPendingErasure`).
- **Immutable config & readonly shapes:** `Engine.open` clones and deeply
  freezes the supplied `EngineConfig` so caller alias mutation cannot alter
  `engine.config`.
- **64-bit integer safety (`bigint` & canonical decimal strings):**
  - Inline typed `properties` integers outside IEEE-754 safe integer range
    (`±(2^53 - 1)`) parse losslessly into `bigint`.
  - V1 wire `u64` fields (`maxWorkUnits`, `workUnits`, `writeCursor`,
    `asOfWriteCursor`) use canonical unsigned base-10 decimal strings;
    `asOfEpochMs` validates `Number.isSafeInteger`.
  - Day-2 maintenance report counters (`BackupReport.bytes`,
    `CompactReport.{pageCountBefore, pageCountAfter, freelistBefore, freelistAfter, pagesReclaimed, vectorChunksCompacted}`)
    and `EngineStatus.{walBytes, walWarningThresholdBytes}` (bridged via
    saturating `u64 -> i64` in napi-rs) are IEEE-754 `number` values (exact up
    to `Number.MAX_SAFE_INTEGER = 2^53 - 1`).
- **Open & CUDA diagnostics:**
  - `OpenReport` exposes `` `visibleCudaDevices: readonly CudaVisibleDevice[]` ``.
  - Forced CUDA is an open rejection, never a CPU report.
  - `Engine.open(path, options?)` accepts `{ useDefaultEmbedder?, createIfMissing?, migrate?, migrateBackupDir?, engineConfig?, scopePolicy? }` (`syncMode: "normal" | "full"`, default `"normal"`; `walReplicationMode?: WalReplicationMode` where `WalReplicationMode = "standard" | "external_litestream"`, default `"standard"`; `vectorRetention?: VectorRetentionMode` where `VectorRetentionMode = "all_revisions" | "active_only"`, default `"all_revisions"` on fresh DB; unknown values throw `TypeError` in the TS facade (native `fathomdb-napi` rejects invalid strings with `CODE_INVALID_ARGUMENT`); explicit open mismatch rejects with `InvalidArgumentError`).
  - `Engine.openReadonly(path, options?)` (`0.8.38`): opens an existing Schema
    `42` store read-only under a shared `<db>.rlock`
    ([`contracts/open-config.md`](contracts/open-config.md#5-cross-process-read-only-open-engineopen_readonly-0838)),
    accepting `{ useDefaultEmbedder?, engineConfig?, scopePolicy?, createIfMissing?: false, migrate?: false }`.
    Non-object / array / `null` `options` or wrong option types (such as
    non-boolean `useDefaultEmbedder`/`createIfMissing`/`migrate` or non-string
    `migrateBackupDir`) reject with `TypeError` BEFORE rejecting unknown keys
    or disallowed write/migration values (`createIfMissing: true`,
    `migrate: true`, or any string `migrateBackupDir`) with
    `InvalidArgumentError` (`createIfMissing: false` and `migrate: false` are
    accepted as explicit no-ops). `engine.isReadonly` is a `readonly boolean`
    property (`true` on read-only handles, `false` on read-write handles);
    `engine.vectorRetention(): VectorRetentionMode` returns the store's
    persisted retention mode; mutation methods reject with `ReadOnlyError`
    (`code = "FDB_READ_ONLY"`).
- **Namespaces & non-command members:**
  - `engine.read.*`, `engine.graph.*`, `engine.admin.configure(...)` expose the
    `camelCase` governed operations. `ActuationOperationV1` includes
    `{ type: "activate_staged_source"; stagedLogicalId: string; expectedStagedRevisionId: string; supersedeLogicalId?: string | null; expectedSupersededRevisionId?: string | null; reason?: string | null; requireEmbedded?: boolean }`
    (strict camelCase keys, rejecting explicit `null`/non-boolean on
    `requireEmbedded` and unpaired supersede fields with `ActuationError`).
    Under `collapse`, `fathomdb-napi` `grouped_output.rs` reserves `512 B`/key
    on property map slots within the shared `16 MiB` phase envelope while
    keeping `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`.
  - Non-command helpers: `isReadonly`, `vectorRetention()`, `status(): Promise<EngineStatus>`
    (non-SQLite `lstat("-wal")` health gauge returning `{ walBytes, walExists,
    walWarningThresholdBytes, walGrowthWarning, walReplicationMode, isReadonly }`
    with IEEE-754 safe `number` byte fields via saturating `u64 -> i64`; succeeds
    during active `ErasureMaintenance` and rejects with `ClosingError` after
    `close()`), `drain(timeoutMs?)`, `enableTelemetry`,
    `lastTelemetryQueryId`, `recordFeedback`, `counters`, `setProfiling`,
    `setSlowThresholdMs`, `attachSubscriber` (plus internal `_native` / `map*`
    helpers excluded from Rust SDK).
  - Package-level helpers: `rerank`, `packContext`, `encodeRoundBody`,
    `decodeRoundBody`, `contextItemFromHit`, `packEvidence`,
    `mapCeWinnerToEvidence`, `releaseModels`, `histogramPercentileUpperUs`.

## 3. TypeScript error hierarchy (`50` shared classes + panic)

- Rooted at `FathomDbError extends Error` in `src/ts/src/errors.ts` and
  re-exported from `src/ts/src/index.ts`.
- Exposes all **`50` shared error classes** (`1` base `FathomDbError` + `49`
  concrete leaf subclasses, including `ReadOnlyError`, matching
  [`contracts/errors.md`](contracts/errors.md) and
  [`dev/design/errors.md`](../design/errors.md)).
- Every instance carries a stable `code: string` (`FDB_*` or `CODE_*`) and
  typed `camelCase` attributes (for example `EmbedderRequiredError.documentationUrl`,
  `ScopeViolationError` / `FDB_SCOPE_VIOLATION`, `FrozenReadError.reason` /
  `fieldPath`, `CorruptionError.detail`).
- Host type/range errors before FFI may reject/throw `TypeError` or
  `RangeError`; embedded NUL (`\0`) or lone UTF-16 surrogates in caller strings
  (except `sourceId`) reject with `WriteValidationError`. Native panics reject
  with `FathomDbPanicError`.

## 4. Non-presence

- No `recover`, `restore`, `repair`, `fix`, or `rebuild` symbols anywhere in
  the exported TypeScript surface (`recovery_denylist`).
- No raw SQL execution, no custom JS numerical embedder callback injection, no
  automatic schema migration on default `Engine.open` (opt-in only via
  `migrate: true` + explicit `migrateBackupDir`, § 2), and no `test-hooks` symbols.

## CE observation/window delta (0.8.37)

TypeScript ordinary/frozen search options and `EvidenceSearchRequestV1` gain `ceObservations?: boolean` and `ceWindows?: CeWindowOptions`. All receipt fields use camelCase and an unrequested sidecar is absent. Closed options refuse unknown window keys.

The shared [CE contract](contracts/search-filter.md#6-opt-in-ce-observations-and-sampled-windows-0837) owns bounds, statuses, exact bytes, phase statistics, error semantics and qualification limits.

### CE compiled-profile availability

The ordinary CPU native build enables `default-embedder` only. If
`OpenReport.rerankerCompiled` is false, requested CE windows return an explicit
`model_unavailable` receipt with no raw score/winner and no inference work;
metadata does not claim CE ran. CE-capable profiles require the existing
`default-reranker`/device feature. Slice 20 qualification also builds a CPU
artifact explicitly with `default-embedder,default-reranker` to prove real winner
mapping; its digest/features are recorded separately and do not expand shipping
CPU flags. Consult runtime `rerankAvailable` before expecting local CE execution.

## Exact evidence helper delta (0.8.37 candidate)

`packEvidence(inputs, options)` and `mapCeWinnerToEvidence(hit, observation,
sidecar, resolved)` are synchronous package functions with the five shared
carrier names. Output entries and CE mappings are closed discriminated unions;
canonical-source coordinates use decimal strings, rendered offsets and bounded
counts use safe numbers. Unknown helper input/options/locator fields, unsafe
counts and unpaired surrogates refuse `InvalidArgumentError` before wire copies.
The helpers use one shared Rust kernel and call no model. See
[shared contract](contracts/graph-evidence.md#stateless-exact-evidence-packaging-0837-candidate).

## Bounded grouping delta (0.8.37 Slice 40B)

- **Exported TypeScript types (`src/ts/src/index.ts`, type-only exports):**
  `CollapseOptions` (`{ collapseBy: string; maxPerGroup?: number }`),
  `GroupingDiagnostics`, `GroupingSourceDiagnostics`, and
  `GroupingStageDiagnostics`. No runtime helper function, governed operation, or
  public budget knob is added (`63` live canonical operations preserved).
- **Supported & refused routes:** Optional `collapse?: CollapseOptions` is
  accepted on `Engine.search`, `Engine.searchFrozen`, `Engine.searchTextOnly`,
  `Engine.searchProjectedText`, and `EvidenceSearchRequestV1`
  (`Engine.searchWithEvidence`). Successful grouped queries populate
  `SearchResult.grouping`; ungrouped queries omit `grouping`. Combining
  `collapse` with `useGraphArm: true`, `graph.searchExpand`,
  `Engine.searchExpandFrozen`, `includeSuperseded: true`, or
  `includeInactive: true` rejects with `InvalidArgumentError` (preserving
  frozen-token authentication precedence and leaving active frozen contexts
  reusable). Standalone `graph.expand` / `graph.neighbors` preserve closed
  argument schemas, and lexical routes preserve CE refusals.
- **Validation & shared 16 MiB bridge envelope:** `collapse` is a closed object
  (unknown keys, arrays, and explicit `null` reject with `InvalidArgumentError`).
  `collapseBy` must be non-empty valid UTF-8 (`<= 4096` bytes, no NUL, `0x1E`
  RS, or lone UTF-16 surrogates); `maxPerGroup` defaults to `1` only when
  omitted (`undefined`) and must be a safe integer in `1..=100` (explicit
  `null`, booleans, floats, and unsafe integers reject). The private JSON
  transport enforces a `32 KiB` pre-serde cap and a shared `16 MiB` pre-copy
  bridge phase admission check before native cloning or JSON encoding.
- **`QueryTrace.droppedEdgeHits` route qualification:** Preserves its `number`
  (`u32`) carrier. Without `collapse`, it keeps the legacy counterfactual census
  of edge-FTS candidates excluded only by a node-scoped attribute predicate. On
  successful grouped queries (`grouping.policyId === "grouped_v1"`), it counts
  edge-FTS candidates delivered to the grouped collector and then rejected by a
  node-scoped attribute predicate: because `grouped_v1` enforces eligibility in
  SQL before delivery and has no post-admission rejection stage, its exact
  known-work count is `0` (not a counterfactual census, not an estimate of
  SQL-filtered edges, and not group/quota/cap pruning).

## Precomputed query vector delta (0.8.37 Slice 50)

- **Exported TypeScript types (`src/ts/src/index.ts`, type-only exports):**
  `QueryVectorRepresentation = "uncentered_normalized_f32"` and
  `QueryVectorInput` (`{ profile?: string; embedderName: string;
  embedderRevision: string; dimension: number; representation?:
  QueryVectorRepresentation; values: readonly number[] }`). No runtime helper
  function or governed operation is added (`63` live canonical operations
  preserved).
- **Supported & refused routes:** Optional `queryVector?: QueryVectorInput` is
  accepted on `SearchOptions` (`Engine.search`), `FrozenSearchOptions`
  (`Engine.searchFrozen`), and `EvidenceSearchRequestV1`
  (`Engine.searchWithEvidence`), composing cleanly with `collapse` and
  provider-free opens (`useDefaultEmbedder: false`). Passing `queryVector` to
  `Engine.searchTextOnly` or `Engine.searchProjectedText` rejects with
  `InvalidArgumentError`.
- **Fail-closed validation & numerical contract:** Only the supported default
  stored cohort (`profile: "default"` when omitted or explicit,
  `"fathomdb-bge-small-en-v1.5"`,
  `"5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"`, `dimension: 384`) is admitted.
  `queryVector` is a closed object (`assertKnownKeys` rejects unknown fields,
  arrays, and explicit `null`); `values` must be a JS `Array` of `384` finite
  numbers without `Math.fround` (`f64 -> f32`) overflow, with positive finite
  `f64` L2 norm within `1.0 ± 1e-4`. `-0` is canonicalized to `+0`; FathomDB
  never silently renormalizes or subtracts `mean_vec` at the input boundary.
  Empty `query` text still rejects with `WriteValidationError`; corrupt stored
  `_fathomdb_embedder_profiles` metadata rejects with `StorageError`.
- **Error precedence & authentication:** `Engine.searchFrozen` authenticates and
  validates `FrozenReadContextV1` (`FrozenReadError`) BEFORE validating options
  or `queryVector`. `Engine.searchWithEvidence` validates closed request keys,
  checks `schemaVersion !== 1` (`EvidenceError`, reason
  `"unsupported_schema_version"`), validates closed context keys, and
  authenticates/validates `context` (mapping non-`ClosingError` failures to
  `EvidenceError`, reason `"evidence_unavailable"`) BEFORE validating `query`,
  options, or `queryVector`. Raw-SQL mutations of `_fathomdb_embedder_profiles`
  invalidate prior frozen contexts and `EvidenceRefV1` tokens.
- **Compatibility metadata, not provenance:** Profile identity fields select and
  check compatibility with the stored profile; they do not cryptographically
  prove how an external vector was computed, and provider-free queries never
  mutate stored profiles or projection backlog state.

## Low-latency observability, error ergonomics & SDK polish delta (0.8.39)

[`ADR-0.8.39 #110`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md)
(`seq-456`) advances the shared live governed operation census (`64 -> 65`) with
`Engine.metricsSnapshot(): Promise<MetricsSnapshot>` and keeps the `50` shared
error classes unchanged:

- **Pull-first observability & 7-field `CounterSnapshot` parity:**
  `Engine.counters()` returns all `7` fields including
  `errorsByCode: Record<string, number>` (omitting zero-count codes), matching
  Rust and Python. `Engine.status()` stays SQLite-lock-free (`lstat("-wal")`
  only); `Engine.metricsSnapshot()` composes `status()` with lock-free
  counters, 24-bucket `HistogramSnapshot` distributions (`buckets: number[]`,
  length `24`) with pure quantile helper
  `histogramPercentileUpperUs(snapshot: HistogramSnapshot, p: number): number | null`
  (`p` in `0.0..=1.0`, returning `null` on empty/malformed histograms or
  out-of-range/non-finite `p`, and `Math.max(snapshot.maxUs, 134_217_728)` on
  overflow bucket `23`), `D01`-redacted storage/projection/erasure gauges, and
  cached model/GPU/`tegra-pool` gauges.
- **Opt-in `QueryTrace.timingsMs` & `graphFrontier`:** `QueryTrace` exposes
  optional `timingsMs?: QueryTimings` and `graphFrontier?: GraphFrontierStats`
  strictly when explained/profiled/sampled.
- **Bounded push delivery & synchronous re-entry refusal:** `attachSubscriber`
  keeps `CAPACITY = 4096` and `droppedRecordsTotal`, increments the engine-wide
  `dropped_events` atomic counter on drop-on-full, and refuses re-entrant
  `Engine` calls synchronously via `IN_SUBSCRIBER` TLS guard before spawning
  async work.
- **Programmatic error classification & static zero-echo `WriteValidationError`:**
  `src/ts/src/errors.ts` and `src/ts/src/index.ts` export
  `type ErrorCategory = "transient" | "caller" | "capacity" | "fatal"`;
  `FathomDbError.category` and `FathomDbError.isRetryable()` implement the
  locked `50`-class defaults plus `FrozenReadError`, `MaintenanceError`, and
  `ErasureIncompleteError` instance refinements
  ([`contracts/errors.md`](contracts/errors.md#3-programmatic-error-classification--zero-echo-writevalidationerror-0839-adr-110)).
  Every native, NAPI, and host TS `WriteValidationError` carries static
  `readonly field: string | null` and `readonly reason: string` with zero
  caller-value echo.
- **SDK resource-management polish:**
  - `Engine[Symbol.asyncDispose](): Promise<void>` delegates to `await this.close()`
    (typed via `"lib": ["ES2022", "ESNext.Disposable"]` in `src/ts/tsconfig.json`).
  - `Engine.drain(timeoutMs?: number): Promise<void>` defaults omitted or
    `undefined` `timeoutMs` to `0` ms while rejecting `null`, non-number,
    non-integer, negative, or `> 0xffff_ffff` values with `TypeError` /
    `RangeError` (matching `compact(maxPages?: number)`).

## Governed `read.catalog()` & `F3` `PropertyPredicate` delta (0.8.39)

[`ADR-0.8.39 #112`](../adr/ADR-0.8.39-governed-read-catalog.md) and
[`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
(`seq-456`) advance the shared live governed operation census (`65 -> 66`) while
keeping the `50` shared error classes unchanged:

- **Single-spelling `read.catalog(engine: Engine): Promise<CatalogV1>`:**
  Executes off the event loop on one `DEFERRED` reader transaction
  (`openReadonly`-compatible;
  [`contracts/search-filter.md`](contracts/search-filter.md#10-governed-readcatalog-store-introspection-0839)).
  Exports `camelCase` DTO interfaces `CatalogV1`, `CatalogBoundsV1`,
  `CatalogKindCountV1`, `CatalogPropertyKeyV1`, `CatalogCollectionEntryV1`,
  `CatalogProjectionEntryV1`, `CatalogEmbedderSummaryV1`, and
  `CatalogNamespaceCountsV1`. Bounded count/cap fields use IEEE-754 safe JS
  `number` values (matching `VisibilityStateV1`, strictly `<= 2_097_152` bytes
  or `100_000` rows, well below `Number.MAX_SAFE_INTEGER`).
- **`F3` `PropertyPredicate` interfaces (`0` new verbs):** Retains existing
  `PropertyPredicate` for scalar comparisons and adds
  `PropertyInPredicate { key: string; op: "in"; values: PropertyValue[] }`,
  `PropertyAndGroup { op: "and"; predicates: PropertyPredicateExpr[] }`,
  `PropertyOrGroup { op: "or"; predicates: PropertyPredicateExpr[] }`, and union
  `PropertyPredicateExpr` across `SearchFilter`, unified `Filter`, `read.list`,
  `read.canonicalPage`, and `graph.expand`
  ([`contracts/search-filter.md`](contracts/search-filter.md#9-f3-expanded-propertypredicate-in--bounded-andor-0839)).
  - **`-0` homogeneity caveat:** Because `encodePropertyScalar` encodes
    `Object.is(value, -0)` as `float` (`0`) whereas safe JS integers (`0`, `1`)
    encode as `int`, mixing `-0` and `0` in one `in` list fails homogeneity as
    mixed `float`/`int`. Callers targeting `Int` pass uniform integers or
    `bigint`; callers targeting `Float` do not mix bare integer literals with
    `-0` or fractional floats (once validated as `Float`, `-0.0` normalizes to
    `+0.0`).

## Graph neighbor pagination & truncation truthfulness delta (0.8.39)

[`ADR-0.8.39 #113`](../adr/ADR-0.8.39-graph-neighbor-pagination-and-truthfulness.md)
(`seq-456`) updates `graph.neighbors`, `graph.expand`, and `SearchExpandResult`
in place (`+0` governed operations; `66` shared ops unchanged) and exports
`GraphTruncationReasonV1`, `GraphNeighborsPageV1`, and `NeighborsOptions` from
the package root:

- **`graph.neighbors(engine, logicalId, depth, direction = "both", view?, options?: NeighborsOptions): Promise<GraphNeighborsPageV1>`:**
  Preserves `view?: ReadView` in positional slot `5` and appends
  `options?: { limit?: number; cursor?: string }` in slot `6`. Rejects
  non-integer/`< 1`/`> 250` `limit` with `InvalidArgumentError`, empty/malformed
  `cursor` with `PageError("cursor_malformed")`, and UTF-8 byte length
  `> 2,048` (measured via `TextEncoder`, not UTF-16 `.length`) with
  `PageError("cursor_too_large")`. Native N-API `graphNeighbors` preserves the
  zero-`pub async fn` `spawn_napi_future` + `reject_reentry` contract
  ([`contracts/graph-evidence.md`](contracts/graph-evidence.md)).
- **`graph.expand` & `SearchExpandResult`:** `GraphExpandRequestV1` adds
  optional `cursor?: string`; `GraphExpandResultV1` validates root
  `schemaVersion === 2` (nested sub-objects remain `1`) and surfaces truthful
  `complete: boolean`, `truncationReason: GraphTruncationReasonV1 | null`, and
  `nextCursor: string | null`; `SearchExpandResult` adds `complete: boolean`
  and `truncationReason: GraphTruncationReasonV1 | null` across both
  `graph.searchExpand` and `Engine.searchExpandFrozen`.
