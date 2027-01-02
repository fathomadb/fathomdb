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

Release **0.8.40** is prepared for publication (newest published release:
`0.8.39`). It advances store format additively to Schema **42** (Path A
packed-BLOB Rust SIMD vector storage with active-head chunk zone maps and
covering active edge indexes, zero `sqlite-vec` in SDK builds), keeps the
governed SDK surface at **`66` operations (`110` allowlist members, `50` shared
error classes)**, and adds default-on unchanged-body vector reuse + opt-in
`VectorRetentionMode::ActiveOnly` with lifted-cap chunk compaction
(`ADR #116`), bounded iterative Rust BFS + depth-1 covering-index streaming +
streaming provenance integrity + watermarked `Engine::status()` (`ADR #117`),
and single-transaction `ActivateStagedSourceV1` atomic parent-chunk cutover +
tuned grouped-evidence budgets (`ADR #118`) — building on `0.8.39` low-latency
observability (`Engine::metrics_snapshot`, `read::catalog`, `F3` predicates,
`1F` graph pagination) and `0.8.38` cross-process `Engine::open_readonly` /
`WalReplicationMode`. Public contracts may change between micro releases.

## Install

```bash
cargo add fathomdb-sdk@=0.8.40
```

To enable the pinned default embedder, add `--features default-embedder` to
that command. Model use can download weights; the example below requires no
model feature. See the
[Rust install guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/install/rust.md).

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
[maintenance guide](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/operations/erasure.md),
the [SDK reference](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/reference/rust-sdk.md),
and the [Configuration and Behavior Reference](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/reference/config.md#configuration-and-behavior-reference)
for hybrid search, graph operations, Day-2 `backup` / `compact`, opt-in
`OpenOptions::with_migrate`, `VectorRetentionMode`, `ActivateStagedSourceV1`,
and option defaults.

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
loss still requires process restart. See [model lifetime](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/embedder.md#release-module-models).

## Not in this crate

Custom embedder injection, the operator/recovery/export-import seam
(`fathomdb doctor`, `fathomdb recover`, `fathomdb export` / `import`, and
offline `fathomdb migrate` / `--restore` in `fathomdb-cli`), raw SQL, and test
hooks are not reachable here. Governed `Engine::backup`, `Engine::compact`,
and opt-in `OpenOptions::with_migrate` *are* included in `fathomdb-sdk`.
The lower-level `fathomdb` crate remains available as the engine facade.
