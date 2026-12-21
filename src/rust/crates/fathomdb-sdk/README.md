# fathomdb-sdk

The Rust application SDK for **FathomDB**, a local-first, embedded retrieval
engine for application and agent workloads, built on SQLite.

`fathomdb-sdk` has the same surface as the Python and TypeScript `fathomdb`
packages:

- an `Engine` with the governed engine operations;
- the `read`, `graph`, and `admin` namespaces;
- the standalone `rerank`, `embed_batch_cls`, `release_models`,
  `pack_evidence`, and `map_ce_winner_to_evidence` operations;
- the same option defaults and error categories through `Error` / `ErrorKind`.

If you are writing a Rust application against FathomDB, depend on this crate.

## Status: pre-1.0, beta

Release **0.8.37** is the current published release (`2026-12-14`, tag `v0.8.37`,
commit `55d4ae660`; newest published release: `0.8.37`); **0.8.38** is prepared
on `release/0.8.38` and pending registry publication. It uses store format **41**
(Path A packed-BLOB Rust SIMD vector storage with zero `sqlite-vec` in SDK
builds, `PRAGMA auto_vacuum = INCREMENTAL` on fresh databases, governed batch
`erase_sources`, and indexed property pagination), and adds cross-process
`Engine::open_readonly` with dual-lockfile (`<db>.lock` + `<db>.rlock`)
coexistence (`64` governed operations, `50` shared error classes including
`ErrorKind::ReadOnly`), Stage 1 single-writer replication (`Engine::backup`
snapshots and opt-in `WalReplicationMode::ExternalLitestream` reconciled with
`ExplicitMaintenance` GDPR erasure, plus `Engine::status` `-wal` health
telemetry), and coordinated post-`drain()` / bulk-ingest WAL checkpoints —
building on `0.8.37` CE observations/windows (`ce_observations` /
`CeWindowOptions`), stateless exact evidence helpers (`pack_evidence` /
`map_ce_winner_to_evidence`), group-aware bounded search (`CollapseOptions` /
`GroupingDiagnostics`, `grouped_v1`), and precomputed query-vector search
(`QueryVectorInput`), alongside standing multi-version migration (offline
`fathomdb migrate` is required for pre-`41` `vec0` -> `41` upgrades under
`ADR-0.8.36` `H2`, while opt-in `OpenOptions::with_migrate` refuses `< 41`
fail-closed and handles future `41 -> 42+` upgrades), governed Day-2
maintenance (`Engine::backup` and `Engine::compact`), typed `MigrationError`
attributes (`schema_version_before`, `schema_version_current`, `step_id`),
`.lock`/`.rlock` symlink/reparse hardening, and Schema 39 opt-in `ScopePolicy`
caller isolation (single-scope default), `SyncMode::{Normal, Full}` WAL
durability, `write_with_options`, `read::visibility_state`,
`OpenOptions.create_if_missing`, `ActuationOperationV1::PutLatestState`, and
partitioned frozen-read additive stability (`ADR #103`). Public contracts may
change between micro releases.

## Install

```bash
cargo add fathomdb-sdk@=0.8.38
```

To enable the pinned default embedder, add `--features default-embedder` to
that command. Model use can download weights; the example below requires no
model feature. See the
[Rust install guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.38/docs/install/rust.md).

## Example

Save this complete program as `src/main.rs`, then run `cargo run` in the
application project (`PreparedWrite::Node` accepts optional `properties`):

```rust
use fathomdb_sdk::{read, Engine, InitialState, OpenOptions, PreparedWrite,
    SourceId, TextSearchOptions};

fn main() -> fathomdb_sdk::Result<()> {
    let engine = Engine::open("./app.sqlite", OpenOptions::default())?;
    engine.write(&[PreparedWrite::Node {
        kind: "note".into(),
        body: "the quick brown fox".into(),
        source_id: SourceId::new("demo-source").expect("valid source id"),
        logical_id: Some("note:1".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }])?;

    let note = read::get(&engine, "note:1", None)?;
    let hits = engine.search_text_only("brown fox", TextSearchOptions::default())?;
    println!("note: {note:?}; matches: {}", hits.results.len());
    engine.close()?;
    Ok(())
}
```

`source_id` is mandatory provenance: `erase_source` removes records by that
identity under the default autonomous policy. Stores using explicit-maintenance
policy require the exclusive maintenance API; queued intents do not delete or
hide rows, and only a Complete result certifies cleanup. See the
[maintenance guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.38/docs/operations/erasure.md)
and the [SDK reference](https://github.com/fathomadb/fathomdb/blob/release/0.8.38/docs/reference/rust-sdk.md)
for hybrid search, graph operations, Day-2 `backup` / `compact`, opt-in
`OpenOptions::with_migrate`, and option defaults.

## How it maps to Python and TypeScript

| Python / TypeScript | Rust |
| --- | --- |
| `engine.search(query, rerank_depth=3)` / `engine.search(query, undefined, 3)` | `let mut o = SearchOptions::default(); o.rerank_depth = 3; engine.search(query, o)` |
| `read.get(engine, id)` / `read.get(engine, id)` | `read::get(&engine, id, None)` |
| `except fathomdb.errors.ClosingError` / `instanceof ClosingError` | `err.kind() == ErrorKind::Closing` |
| Promise-returning calls (TypeScript) | Synchronous `Result` |

Optional arguments become option structs whose `Default` equals the
Python/TypeScript defaults. `SearchOptions`, `TextSearchOptions` and
`FrozenSearchOptions` are `#[non_exhaustive]`, so start from `default()` and
assign fields. Every error has an `ErrorKind` named after the
shared error class. The full contract is `dev/interfaces/rust-sdk.md` in the
repository.

## Features

| Feature | Effect |
| --- | --- |
| `default-embedder` | Pinned BGE embedder for `use_default_embedder`, `Engine::embed` and `embed_batch_cls`. Without it, those calls return typed `Embedder` / `EmbedderNotConfigured` errors. |
| `default-reranker` | Cross-encoder reranking. Without it, `rerank` and `rerank_depth` take the identity path. |
| `embed-cuda`, `rerank-cuda`, `embed-metal`, `rerank-metal` | GPU builds of the above. |

No feature is enabled by default.

## Release cached module models

`fathomdb_sdk::release_models() -> Result<()>` releases standalone CLS and
cross-encoder caches before success. Loading, cache waits, inference or another
release returns `ErrorKind::Overloaded` immediately and changes neither cache.
Empty/repeated calls construct nothing; healthy later calls reload on demand.
Engine-owned Mean providers close separately with their Engine. Terminal CUDA
loss still requires process restart. See [model lifetime](https://github.com/fathomadb/fathomdb/blob/release/0.8.38/docs/embedder.md#release-module-models).

## Not in this crate

Custom embedder injection, the operator/recovery/export-import seam
(`fathomdb doctor`, `fathomdb recover`, `fathomdb export` / `import`, and
offline `fathomdb migrate` / `--restore` in `fathomdb-cli`), raw SQL, and test
hooks are not reachable here. Governed `Engine::backup`, `Engine::compact`,
and opt-in `OpenOptions::with_migrate` *are* included in `fathomdb-sdk`.
The lower-level `fathomdb` crate remains available as the engine facade.
