# FathomDB Public Docs

FathomDB is a local-first retrieval and graph-oriented data system
designed for application and agent workloads. This site is the public
documentation source for users, operators, and SDK consumers.

> **Release 0.8.38 target, pre-1.0 beta.**
> The surface may change between micro releases. Release **0.8.37** is the
> current published release (newest published release: `0.8.37`) across
> crates.io (including `fathomdb-vector-simd` and `fathomdb-mcp`), PyPI
> (`fathomdb`, `fathomdb-cli`, and `fathomdb-mcp`), npm, GitHub Releases (with
> 5-target `fathomdb-mcp` archives and FathomDB Inspector `0.3.0`), and
> first-party GitHub Pages (`0.8.37+tegra` wheel and Node addon). Release
> `0.8.38` is prepared on `release/0.8.38` (publication pending), retains
> Schema **41** (pure-Rust SIMD Path A packed-BLOB vector engine), and adds
> cross-process `Engine::open_readonly` / `openReadonly` with dual-lockfile
> (`<db>.lock` + `<db>.rlock`) coexistence (`64` governed SDK operations, `50`
> shared error classes including `ReadOnly`), live out-of-process CLI
> `doctor safe-export` and read-only `fathomdb-mcp` (`SC-10`/`SC-11`), Stage 1
> single-writer replication (`Engine::backup` snapshots and opt-in
> `WalReplicationMode::ExternalLitestream` reconciled with `ExplicitMaintenance`
> GDPR erasure), coordinated post-`drain()` and bulk-ingest WAL checkpoints,
> and `fathomdb-inspector` `0.8.38` parity alongside audited cross-platform
> [benchmarks](benchmarks/index.md). See [Install](install/python.md) and the
> [CHANGELOG](https://github.com/fathomadb/fathomdb/blob/release/0.8.38/CHANGELOG.md).

Native Python and Node artifacts cover Linux x86_64/glibc, Linux
AArch64/glibc, macOS x64/arm64, and Windows x64. See the
[compatibility matrix](compatibility/index.md) for CPU/CUDA and Jetson routes.

## Start here

- [Getting Started](getting-started/index.md) — pick your SDK + land
  on the [quickstart](getting-started/quickstart.md).
- [Install — Python](install/python.md) /
  [TypeScript](install/typescript.md) /
  [Rust](install/rust.md).
- [Quickstart](getting-started/quickstart.md) — install, open, write,
  search, counters, close, exit.

## Reference

- [Reference — overview](reference/index.md)
- [Rust SDK](reference/rust-sdk.md) — Rust application SDK
- [Rust API](reference/rust-api.md) — lower-level facade
- [Python API](reference/python-api.md)
- [TypeScript API](reference/typescript-api.md)
- [CLI](reference/cli.md)
- [MCP Server](reference/mcp.md) — stdio server config, startup guards, and tool surface
- [SDK Operation Map](generated/sdk-operation-map.md) — cross-language governed operation index
- [Errors](reference/errors.md)
- [Config](reference/config.md)

## Background

- [Concepts](concepts/index.md) — engine lifecycle, five-verb surface,
  canonical rows + projections, embedder model, recovery surface.
- [Compatibility](compatibility/index.md) — supported platforms,
  toolchains, two-axis versioning, performance posture.
- [Positions](positions/index.md) — consumer-relevant technical
  positions (SDK parity, recovery surface, tokenizer policy,
  embedder identity).
- [0.8.38 release notes](release-notes/0.8.38.md),
  [0.8.37 release notes](release-notes/0.8.37.md),
  [0.8.36 release notes](release-notes/0.8.36.md),
  [0.8.35 release notes](release-notes/0.8.35.md),
  [0.8.34 release notes](release-notes/0.8.34.md),
  [0.8.32 release notes](release-notes/0.8.32.md),
  [0.8.31 release notes](release-notes/0.8.31.md), and earlier
  [0.8.30 release notes](release-notes/0.8.30.md).
- [Benchmarks](benchmarks/index.md) — audited Tracks 1–4 and TC5 results.
- [Release changelog](https://github.com/fathomadb/fathomdb/blob/release/0.8.38/CHANGELOG.md) — 0.8.38 changes (publication pending).
  Earlier detailed changes are recorded in the repo
  [CHANGELOG](https://github.com/fathomadb/fathomdb/blob/main/CHANGELOG.md).

## Guides and operations

- [Guides](guides/index.md) — hybrid search + filtering, structured
  search hits, retrieve-by-id, [frozen evidence](guides/frozen-evidence.md),
  graph expansion, and the [MCP server guide](guides/mcp-server.md).
- [Operations](operations/index.md) — including
  [erasure](operations/erasure.md): what `erase_source` / `purge`
  guarantee and what they do not, and
  [immutable integrity inspection](operations/integrity-inspection.md).

## Inspector

[FathomDB Inspector](inspector/index.md) is a local browser GUI for canonical
records, FTS/BM25, vectors, and graphs. See its [roadmap](inspector/ROADMAP.md)
for scope and future candidates.
