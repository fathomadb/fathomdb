# fathomdb

Node.js SDK for **FathomDB** — a local-first, embedded retrieval engine for application and agent
workloads, built on SQLite.

A FathomDB database is a local file. No server or daemon is required. A default
open uses no embedder and makes no model download; opting into the default
embedder can download its weights. Retrieval runs in your own process.

## Status: pre-1.0, beta

Release **0.8.40** is prepared for publication (newest published release:
`0.8.39`). The 0.8.x line is pre-1.0 beta: the public
surface can change between minor releases, and scale/stability guarantees are
staged for 0.9.x and later.

## Install

```bash
npm install --save-exact fathomdb@0.8.40
```

The package is a thin TypeScript wrapper (ESM, with type declarations) over a native
[napi-rs](https://napi.rs) binding to the FathomDB Rust engine. The compiled binary is **not** in
this package: each host triple ships as its own package (for example
`fathomdb-linux-x64-gnu` or `fathomdb-linux-arm64-gnu`), declared as an optional dependency and
resolved automatically on a matching host. You install `fathomdb` and nothing else. The
`0.8.40` release targets Linux x86_64 and Linux AArch64 glibc, macOS x64 and arm64, and Windows
x64 packages. Linux musl remains without an installable native package.
Generic Linux AArch64 packages are CPU-only. Classic Jetson Orin targets
the matching `0.8.40` Tegra CUDA addon through the GitHub Pages route once
published (newest published release: `0.8.39`); follow
[the Tegra installation guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/install/typescript.md#classic-jetson-orin-with-cuda).
Keep the main/addon versions matched. When no Tegra
addon is installed the loader uses the generic CPU package; mismatched
versions are refused on a confirmed classic Jetson Orin.

The package declares Node.js **24 LTS** (`24.x`) and **26 LTS** (`26.x`)
(`engines.node = ">=24 <25 || >=26 <27"`), verified on Node.js `24.19.0` and
`26.13.1` with unified `npm 11.21.0`. See the
[compatibility matrix](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/compatibility/index.md)
for the release boundary.

## Quick start

```ts
import { Engine } from "fathomdb";

const engine = await Engine.open("./app.sqlite");

await engine.write([
  {
    kind: "doc",
    body: "the quick brown fox",
    // Provenance is MANDATORY on every canonical row: sourceId is the axis
    // eraseSource() erases on, so a row without one can never be erased.
    sourceId: "import-2026-07",
  },
]);

const result = await engine.search("brown fox");
console.log(result.results);

await engine.close();
```

Every write field accepts both the camelCase and the snake_case spelling.

## What is on the surface

- **Engine lifecycle** — `Engine.open` (including
  `{ createIfMissing: false }` / `DatabaseNotFoundError` and opt-in
  `walReplicationMode`: `"standard"` default with coordinated post-`drain()` /
  bulk-ingest WAL checkpoints or `"external_litestream"`), cross-process
  `Engine.openReadonly` (mutation-free reader coexistence via shared
  `<db>.rlock` or `0555` `immutable=1`, rejecting writes with `ReadOnlyError`),
  `engine.close`, `Symbol.asyncDispose`, optional `engine.drain(timeoutMs?)`,
  `engine.status()` (SQLite-lock-free `-wal` health telemetry),
  `engine.metricsSnapshot()` (pull-first counters, 24-bucket `HistogramSnapshot`
  with `histogramPercentileUpperUs(snapshot, p)`, storage/WAL/model gauges, and
  `droppedEvents`), `engine.counters()` (with `errorsByCode`),
  `engine.openReport()` (including `rerankerCompiled`, `cudaCompiled`, and
  `rerankAvailable` capability booleans), and an event-subscriber seam.
- **Writes** — `engine.write(batch)` (plus opt-in
  `engine.writeWithOptions(batch, WriteOptions.bulkNonStrict())` and
  `ActuationOperationV1` `put_latest_state`) of canonical nodes (`{ kind, body,
  sourceId, logicalId?, state?, reason?, validFrom?, validUntil?, properties? }`)
  and edges (`{ edge: { kind, from, to, sourceId, properties? } }`).
- **Search** — `engine.search(query, ...)` fuses FTS5 lexical retrieval with dense vector retrieval,
  with optional cross-encoder reranking (including opt-in `ceObservations` and bounded `CeWindowOptions`
  windows), opt-in group-aware bounded collapsing (`collapse` / `CollapseOptions`, `GroupingDiagnostics`),
  compatible precomputed `QueryVectorInput` search (`queryVector`) for provider-free opens, JSON/property
  filters, an explain sidecar, and opt-in agent search `hints` (`SearchResult.hints`). A `softFallback`
  field tells you when a branch could not contribute rather than silently degrading.
- **Frozen reads and evidence** — `engine.freezeReadContext`, `engine.searchFrozen`,
  `engine.searchWithEvidence`, `engine.resolveEvidence`, bounded batch
  `engine.resolveEvidenceMany` (`1..=50` refs with per-slot partial-result outcomes), and
  standalone `packEvidence` / `mapCeWinnerToEvidence` helpers.
- **Reads** — the `read` namespace: `read.get`, `read.getMany`, `read.list`
  and `read.canonicalPage` (supporting `F3` `PropertyPredicate` `in` + bounded
  `and`/`or` groups), `read.catalog` (bounded, snapshot-consistent store
  catalog; no predicate filter), `read.collection`,
  `read.operationalCollections`, `read.operationalCollection`,
  `read.visibilityState`, `read.crossedBoundarySince`, each taking a `ReadView`
  that selects existence state and world-time validity where applicable.
- **Graph** — paginated `graph.neighbors` (`GraphNeighborsPageV1` with
  authenticated `fdbgc1.` cursors), `graph.searchExpand` for BFS expansion from
  search hits, and `graph.expand` (schema version `2`, truthful `complete` +
  `truncationReason`, `fdbgc1.` pagination, `F3` predicates, and optional
  historical `asOfWriteCursor` / `asOfEpochMs` coordinates).
- **Record lifecycle** — `engine.transition`, `engine.purge`, `engine.eraseSource`.
- **Projections** — `engine.configureProjections`, declaring which fields are filterable,
  searchable or rankable; the engine owns every derived index.
- **Day-2 maintenance & opt-in migration** — `engine.backup(outPath)`
  (`BackupReport`), `engine.compact(maxPages?)` (`CompactReport` with
  `vectorChunksCompacted`), opt-in `vectorRetention` (`"all_revisions"` default
  or `"active_only"`, read back via `engine.vectorRetention()`), and opt-in
  `Engine.open(path, { migrate: true, migrateBackupDir })` (default open remains
  strictly `CurrentOnly` with no default automatic migration; under `ADR-0.8.36`
  `H2`, legacy pre-Schema-`41` `vec0` stores require offline `fathomdb migrate`
  and reject fail-closed with `IncompatibleSchemaVersionError` under SDK
  `migrate: true`, while Schema `41 -> 42` upgrades in-process).
- **Caller scope isolation (Schema 39/40)** — single-scope / single-agent default
  (`ScopePolicy.unscoped()`), with opt-in `ScopePolicy.single` / `readOnly` / `readWrite` for
  multi-agent or shared stores (`ScopeViolationError` / `FDB_SCOPE_VIOLATION` on write refusal).
- **Typed errors** — a leaf-class hierarchy under `FathomDbError` (`50` shared
  error classes) with `category` (`ErrorCategory`), `isRetryable()`, static
  zero-echo `WriteValidationError.{field, reason}`, so you can branch on
  `InvalidFilterError`, `ReadOnlyError`, `ScopeViolationError`,
  `DatabaseNotFoundError`, `MigrationError` (`schemaVersionBefore`,
  `schemaVersionCurrent`, `stepId`), or `IllegalTransitionError` instead of
  matching on message strings.

## Physical erasure

The default autonomous policy performs physical erasure through `eraseSource`
and `purge`. A store configured with
`physicalErasurePolicy: "explicit_maintenance"` requires an exclusive
maintenance window; direct erase/purge outside it raises `MaintenanceError`.
Queued intents leave records logically unchanged until maintenance. Use the
completion result as proof of cleanup; incomplete cleanup retains durable
fences. See the [maintenance guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/operations/erasure.md)
and the [Configuration and Behavior Reference](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/reference/config.md#configuration-and-behavior-reference).

## Embeddings

Vector search needs vectors. `Engine.open(path, { useDefaultEmbedder: true })` opts into the
engine's pinned default embedder; on first use the weights are downloaded and cached under
`~/.cache/fathomdb/embedders/`. The default is `false` — a plain `open` performs no network access
at all, and vector writes then fail with `EmbedderNotConfiguredError` rather than quietly doing
nothing.

## Release cached module models

`import { releaseModels } from "fathomdb"` exposes asynchronous
`await releaseModels()`, which drops both standalone CLS and cross-encoder caches
before completion. Call it after admitted model work finishes. Loading, cache
waits, inference or another release rejects immediately with `OverloadedError`
and clears neither cache. Empty/repeated release constructs nothing; later
healthy calls reload on demand. Engine-owned Mean providers close separately
with their Engine. Terminal CUDA loss still requires process restart. See
[model lifetime and examples](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/embedder.md#release-module-models).

## Other SDKs

The same engine is available as a Python package (`pip install fathomdb`). The Rust
application peer is `fathomdb-sdk` (import `fathomdb_sdk`), targeting
`0.8.40`; use the
[Rust SDK installation guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/install/rust.md).
The [`fathomdb` crate](https://crates.io/crates/fathomdb) remains the
separate lower-level engine facade.

## License

MIT. See the `LICENSE` file shipped in this package.

Source, issues and full documentation: <https://github.com/fathomadb/fathomdb>
