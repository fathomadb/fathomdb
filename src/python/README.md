# FathomDB

Python SDK for **FathomDB** — a local-first, embedded retrieval engine for application and agent
workloads, built on SQLite.

A FathomDB database is a single file on your disk and runs in your process without a server.
Plain open uses no model network access. Explicitly enabling the pinned default embedder may
fetch verified weights on a cold cache, as described below.

## Status: pre-1.0, beta

Release **0.8.40** is prepared for publication (newest published release:
`0.8.39`). The public surface can change between minor
releases, and scale/stability guarantees are staged for 0.9.x and later.

## Install

```bash
pip install fathomdb==0.8.40
```

Requires Python 3.10 or newer. Wheels are `abi3`, so one wheel per platform serves every supported
interpreter, and ship PEP 561 `py.typed` inline typing markers (`0.8.39+`). The package is a PyO3 binding to the FathomDB Rust engine and has no Python
dependencies of its own. The optional `fathomdb[cli]` extra
(`pip install 'fathomdb[cli]==0.8.40'`) installs the lockstep `fathomdb-cli`
binary wheel alongside the SDK, and `fathomdb[mcp]`
(`pip install 'fathomdb[mcp]==0.8.40'`) installs the lockstep `fathomdb-mcp`
stdio MCP server wheel, while keeping the base `fathomdb` wheel free of
console scripts.

## Quick start

```python
from fathomdb import Engine

engine = Engine.open("./app.sqlite")

engine.write([
    {
        "kind": "doc",
        "body": "the quick brown fox",
        # Provenance is MANDATORY on every canonical row: source_id is the
        # axis erase_source() erases on, so a row without one is unerasable.
        "source_id": "import-2026-07",
    }
])

result = engine.search("brown fox")
for hit in result.results:
    print(hit.id, hit.kind)

engine.close()
```

## What is on the surface

- **Engine lifecycle** — `Engine.open` (including `create_if_missing=False` /
  `DatabaseNotFoundError`, opt-in `ScopePolicy` caller isolation defaulting to
  `ScopePolicy.unscoped()`, opt-in `vector_retention` (`"all_revisions"` default
  or `"active_only"` persisted on `_fathomdb_embedder_profiles`, inspected via
  `engine.vector_retention()`), opt-in `wal_replication_mode` (`"standard"` default
  with coordinated post-`drain()` / bulk-ingest WAL checkpoints or
  `"external_litestream"`), and opt-in `migrate=True` + explicit
  `migrate_backup_dir` with no default automatic migration; under `ADR-0.8.36`
  `H2`, upgrading legacy pre-Schema-`41` `vec0` stores to Schema `42` requires
  offline `fathomdb migrate` while SDK `migrate=True` upgrades Schema `41 -> 42`
  in-process and refuses `< 41` fail-closed), cross-process
  `Engine.open_readonly` (mutation-free reader coexistence via shared
  `<db>.rlock` or `0555` `immutable=1`, raising `ReadOnlyError` on writes),
  `engine.close`, context-manager support (`with Engine.open(...) as engine:`),
  `engine.drain`, `engine.status()` (SQLite-lock-free `-wal` health telemetry),
  `engine.metrics_snapshot()` (pull-first counters, 24-bucket
  `HistogramSnapshot` with `percentile_upper_us(p)`, storage/WAL/model gauges,
  and `dropped_events`), `engine.counters()` (with `errors_by_code`),
  `engine.open_report()` (including `reranker_compiled`, `cuda_compiled`, and
  `rerank_available` capability booleans), and a logging-subscriber seam.
- **Writes** — `engine.write(batch)` (plus opt-in
  `engine.write_with_options(batch, WriteOptions.bulk_non_strict())` and
  `ActuationOperationV1.put_latest_state`) of canonical nodes
  (`{"kind", "body", "source_id", "logical_id"?, "state"?, "reason"?, "valid_from"?,
  "valid_until"?, "properties"?}`) and edges (`{"edge": {"kind", "from", "to", "source_id", "properties"?}}`).
- **Search** — `engine.search(query, ...)` fuses FTS5 lexical retrieval with dense vector
  retrieval, with optional cross-encoder reranking (including opt-in `ce_observations` and
  bounded `CeWindowOptions` windows), opt-in group-aware bounded collapsing (`collapse` /
  `CollapseOptions`, `GroupingDiagnostics`), compatible precomputed `QueryVectorInput`
  search (`query_vector`) for provider-free opens, JSON/property filters, an opt-in explain
  sidecar, and opt-in agent search `hints` (`SearchResult.hints`). A
  `soft_fallback` field reports when a branch could not contribute, rather than degrading silently.
- **Frozen reads and evidence** — `engine.freeze_read_context`, `engine.search_frozen`,
  `engine.search_with_evidence`, `engine.resolve_evidence`, bounded batch
  `engine.resolve_evidence_many` (`1..=50` refs with per-slot partial-result outcomes), and
  standalone `pack_evidence` / `map_ce_winner_to_evidence` helpers.
- **Reads** — the `fathomdb.read` module: `read.get`, `read.get_many`,
  `read.list` and `read.canonical_page` (supporting `F3` `PropertyPredicate`
  `in` + bounded `and`/`or` groups), `read.catalog` (bounded,
  snapshot-consistent store catalog; no predicate filter), `read.collection`,
  `read.operational_collections`, `read.operational_collection`,
  `read.mutations`, `read.visibility_state`, `read.projections`,
  `read.crossed_boundary_since`. Each takes a `ReadView` selecting existence
  state and world-time validity where applicable.
- **Graph** — paginated `fathomdb.graph.neighbors` (`GraphNeighborsPageV1` with
  authenticated `fdbgc1.` cursors), `fathomdb.graph.search_expand` for bounded
  BFS expansion from search hits, and `fathomdb.graph.expand` (schema version
  `2`, truthful `complete` + `truncation_reason`, `fdbgc1.` pagination, `F3`
  predicates, and optional historical `as_of_write_cursor` / `as_of_epoch_ms`
  coordinates).
- **Record lifecycle** — `engine.transition`, `engine.purge`, `engine.erase_source`.
- **Projections** — `engine.configure_projections`, declaring which fields are filterable,
  searchable or rankable. The engine owns every derived index; you never maintain one by hand.
- **Day-2 maintenance** — `engine.backup(out_path)` (`BackupReport`,
  SQLite `VACUUM INTO` snapshot on a pooled reader connection without acquiring
  the writer lock + companion `<out_path>.sha256` digest),
  `engine.compact(max_pages=4096)` (`CompactReport` with
  `vector_chunks_compacted`, `PRAGMA incremental_vacuum` on fresh
  `auto_vacuum = INCREMENTAL` stores + passive WAL checkpoint; legacy migrated
  stores retain `auto_vacuum = NONE` with `pages_reclaimed = 0` until rebuilt
  via `fathomdb export` / `import`), and opt-in
  `Engine.open(path, migrate=True, migrate_backup_dir=...)` (upgrading Schema
  `41 -> 42` in-process and refusing `< 41` legacy `vec0` stores fail-closed in
  favor of offline `fathomdb migrate`).
- **Caller scope isolation (Schema 39/40)** — single-scope / single-agent
  default (`ScopePolicy.unscoped()`), with opt-in `ScopePolicy.single` /
  `read_only` / `read_write` for multi-agent or shared stores
  (`ScopeViolationError` on unauthorized writes).
- **Typed errors** — a single-rooted hierarchy under `fathomdb.errors.EngineError`
  (`50` shared error classes) with `category` (`ErrorCategory`), `is_retryable()`,
  static zero-echo `WriteValidationError.{field, reason}`, and typed payload
  attributes, so you branch on `DatabaseLockedError`, `ReadOnlyError`,
  `ScopeViolationError`, `DatabaseNotFoundError`, `MigrationError`
  (`schema_version_before`, `schema_version_current`, `step_id`), or
  `EmbedderNotConfiguredError` instead of parsing message strings.

## Embeddings

Vector search needs vectors. `Engine.open(path, use_default_embedder=True)` opts into the engine's
pinned default embedder; on first use the weights are downloaded and cached under
`~/.cache/fathomdb/embedders/`. The default is `False` — a plain `Engine.open` performs no network
access at all, and vector writes then raise `EmbedderNotConfiguredError` rather than quietly doing
nothing.

## Release cached module models

`from fathomdb import release_models` exposes `release_models()`, which drops
both standalone CLS and cross-encoder caches before success. Call it after
admitted model work finishes. Loading, cache waits, inference or another release
raises `OverloadedError` immediately and clears neither cache. Empty/repeated
release constructs nothing; later healthy calls reload on demand. Engine-owned
Mean providers close separately with their Engine. Terminal CUDA loss still
requires process restart. See [model lifetime and examples](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/embedder.md#release-module-models).

## Erasing data

Every canonical row carries a `source_id`, and that is deliberate: it is what makes the row
erasable. Under the default autonomous policy, `engine.erase_source(source_id)` removes every row written under that provenance together
with its full-text, vector and secondary-index shadows, and finishes the erasure at rest.
`engine.purge(logical_id)` does the same for a single governed record while preserving actuation
receipts for surviving sibling entities that share the same `source_id` bucket.
Both are idempotent, so an interrupted erasure obligation can simply be retried.

A store configured with `physical_erasure_policy="explicit_maintenance"`
requires an exclusive maintenance window for physical erasure; direct
erase/purge outside that window raises `MaintenanceError`. Queueing an erasure
intent does not delete or hide records. Completion is certified by the
maintenance result, while incomplete cleanup retains its durable fences. See
the [maintenance guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/operations/erasure.md)
and the [Configuration and Behavior Reference](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/reference/config.md#configuration-and-behavior-reference).

## Other SDKs

The same engine is available as a Node.js package (`npm install fathomdb`). The Rust
application peer is `fathomdb-sdk` (import `fathomdb_sdk`), targeting
`0.8.40`; use the
[Rust SDK installation guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/install/rust.md).
The [`fathomdb` crate](https://crates.io/crates/fathomdb) remains the
separate lower-level engine facade.

## Building from source

From an owned checkout, select its declared developer tools and create its own `.venv`:

```bash
bash scripts/setup-python-owned.sh --provision
```

The helper installs a locked, noneditable wheel built from this source tree, with the declared
production features and owned interpreter. Its receipt records source, wheel and native-module
identity. Linked worktrees need separate environments; never borrow or repoint another checkout's
binding. The explicit test-hooks gate separately builds its candidate wheel for tests.

## License

MIT. See the `LICENSE` file shipped in this distribution.

Source, issues and full documentation: <https://github.com/fathomadb/fathomdb>
