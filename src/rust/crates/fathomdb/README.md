# fathomdb

The Rust facade crate for **FathomDB** — a local-first, embedded retrieval engine for application
and agent workloads, built on SQLite.

For the application surface shared with the Python and TypeScript SDKs
(`Engine`, `read`, `graph`, `admin`, and the same option defaults and error
categories), use `fathomdb-sdk` (`0.8.40`); follow the [SDK installation route](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/install/rust.md#install-the-application-sdk). This crate remains the lower-level engine facade. It is a thin
re-export of the public surface of [`fathomdb-engine`](https://crates.io/crates/fathomdb-engine), so
you get one dependency and one import path instead of the workspace's internal crate split.

## Status: pre-1.0, beta

Release **0.8.40** is prepared for publication (Schema **42** Path A
packed-BLOB vectors; newest published release: `0.8.39`). The public
surface can change between minor releases, and scale/stability guarantees are
staged for 0.9.x and later. Do not read the release engineering maturity of the
0.8.x publish pipeline as an API stability promise.

## Install

```bash
cargo add fathomdb@=0.8.40
```

## Example

```rust
use fathomdb::{Engine, InitialState, PreparedWrite, SourceId};

fn main() {
    let opened = Engine::open("./app.sqlite").expect("open");
    let engine = opened.engine;

    engine
        .write(&[PreparedWrite::Node {
            kind: "doc".to_string(),
            body: "the quick brown fox".to_string(),
            // Provenance is MANDATORY on every canonical row: `source_id` is the
            // axis `erase_source` erases on, so a row without one is unerasable.
            source_id: SourceId::new("import-2026-07").expect("valid source id"),
            logical_id: None,
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
        }])
        .expect("write");

    let result = engine.search_text_only("brown fox").expect("search");
    println!("{} hit(s)", result.results.len());

    engine.close().expect("close");
}
```

## What the default surface gives you

With default features the crate exposes the *governed application surface*:

- open / close / drain (including cross-process `Engine::open_readonly` via
  shared `<db>.rlock` or `0555` `immutable=1` returning `EngineError::ReadOnly`
  on writes, `create_if_missing: false` returning
  `EngineOpenError::DatabaseNotFound`, opt-in open-time migration via
  `Engine::open_with_choice_config_create_and_migrate` — refusing pre-Schema-`41`
  `vec0` stores fail-closed in favor of offline `fathomdb migrate` under
  `ADR-0.8.36` `H2`, upgrading committed Schema `41 -> 42` in-process, and
  standing for future `42 -> 43+` upgrades with typed
  `EngineOpenError::MigrationError`, opt-in `ScopePolicy` isolation defaulting
  to `ScopePolicy::Unscoped`, `SyncMode::{Normal, Full}`, and
  `WalReplicationMode::{Standard, ExternalLitestream}` with coordinated post-`drain()`
  WAL checkpoints), `Engine::status` (SQLite-lock-free `EngineStatus` `-wal`
  health telemetry), `Engine::metrics_snapshot` (`MetricsSnapshot`, 24-bucket
  `HistogramSnapshot`, storage/WAL/model gauges, `dropped_events`),
  `OpenReport` capability booleans (`reranker_compiled`, `cuda_compiled`,
  `rerank_available`), plus engine counters and a subscriber seam
- `write` of canonical nodes and edges (plus opt-in
  `write_with_options` / `WriteOptions::bulk_non_strict()` and
  `ActuationOperationV1::PutLatestState`), with mandatory `source_id`
  provenance and optional inline JSON `properties`
- hybrid retrieval — `search`, `search_filter`, `search_reranked`, `search_explained`,
  `search_text_only`, `F3` `PropertyPredicate` (`In`, `And`, `Or`), opt-in
  `QueryTrace.timings_ms` / `GraphFrontierStats`, opt-in CE observations and
  bounded original-byte windows (`CeWindowOptions`), opt-in group-aware bounded
  collapsing (`CollapseOptions`, `GroupingDiagnostics`), compatible precomputed
  query-vector input (`QueryVectorInput`, `QueryVectorRepresentation`), opt-in
  agent search `hints`, frozen reads with bounded `resolve_evidence_many`, and
  graph-expanded `search_expand`
- read verbs — `read_get`, `read_get_many`, `read_list`, `read_catalog`
  (`CatalogV1`), `read_collection`, `read_operational_collections`,
  `read_operational_collection_info`, `read_mutations`, `read_visibility_state`,
  paginated `graph_neighbors` (`GraphNeighborsPageV1`) and `graph_expand`
  (schema version `2`, `GraphTruncationReasonV1`, `fdbgc1.` cursors),
  `crossed_boundary_since`
- record lifecycle — `transition`, `purge`, `erase_source`
- Day-2 maintenance — `Engine::backup` (`BackupReport`, `VACUUM INTO` hot
  snapshot on a pooled reader connection + `.sha256` sidecar) and
  `Engine::compact` (`CompactReport`, `PRAGMA incremental_vacuum` + passive WAL
  checkpoint)
- declarative projections — `configure_projections`, `read_projections`

The default build is deliberately free of recovery-named and raw-SQL methods.

## Cargo features

| Feature | Effect |
| --- | --- |
| `operator` | Adds the operator / migration / export-import / recovery seam (`rebuild_*`, `excise_source`, `dump_*`, `trace_source_ref`, `truncate_wal`, `verify_embedder`, `check_integrity`, `safe_export`, `verify_export_file`, `compact_offline`, `export_logical_archive_v2`, `import_logical_archive_v2`, `migrate_to_current`, `plan_migration_chain`, `read_migration_history`, `restore_migration_backup`, `recompute_mean`, `inspect_data_plane_integrity`) and its report types. This is a gate, not a behaviour switch — the engine behaves identically either way. [`fathomdb-cli`](https://crates.io/crates/fathomdb-cli) enables it; applications normally should not. |
| `legacy-vec0-migrate` | CLI-only feature forwarding `fathomdb-engine/legacy-vec0-migrate` so `fathomdb migrate` can read legacy pre-Schema-`41` `vec0` (`sqlite-vec`) stores during `37..=40 -> 41 -> 42` offline upgrades. **Must not** be enabled by SDK/application callers; default `fathomdb`, `fathomdb-sdk`, Python, TypeScript, MCP, and Inspector builds never link `sqlite-vec`. |

The facade forwards `default-embedder`, `embed-cuda`, `default-reranker`, and
`rerank-cuda` to the engine. CUDA builds retain the CPU path; device policy is
selected at runtime. Metal feature selection remains a lower-level
`fathomdb-engine` route.

## Related crates

| Crate | Role |
| --- | --- |
| [`fathomdb-sdk`](https://crates.io/crates/fathomdb-sdk) | The Rust application SDK shared across languages |
| [`fathomdb-engine`](https://crates.io/crates/fathomdb-engine) | The engine core this facade re-exports |
| [`fathomdb-cli`](https://crates.io/crates/fathomdb-cli) | The `fathomdb` operator / diagnostics binary |
| [`fathomdb-embedder-api`](https://crates.io/crates/fathomdb-embedder-api) | The `Embedder` trait contract |

There are also Python (`pip install fathomdb`) and Node.js (`npm install fathomdb`) SDKs over the
same engine.

## License

MIT. See the `LICENSE` file shipped in this crate.

Source, issues and full documentation: <https://github.com/fathomadb/fathomdb>
