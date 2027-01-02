# Getting Started

Native Python and Node artifacts cover Linux x86_64/glibc, Linux
AArch64/glibc, macOS x64/arm64, and Windows x64. See the
[compatibility matrix](../compatibility/index.md) for CPU/CUDA and Jetson routes.

## Where to go

- [0.8.40 release notes](../release-notes/0.8.40.md) — release changes,
  compatibility boundaries, and schema migration guidance (prepared for
  publication; newest published release: `0.8.39`).
- [Configuration and Behavior Reference](../reference/config.md#configuration-and-behavior-reference) —
  defaults, trade-offs, and interactions for `VectorRetentionMode`,
  `ActivateStagedSource`, `CollapseOptions`, and `include_superseded`.

- [Quickstart](quickstart.md) — install, open, write, search,
  counters, close, exit. ~5 minutes.
- [Install — Python](../install/python.md)
- [Install — TypeScript / Node.js](../install/typescript.md)
- [Install — Rust](../install/rust.md)

## Release 0.8.40 surface

> **Release 0.8.40 (prepared for publication; newest published release: `0.8.39`), pre-1.0 beta.**
>
> **Single-scope default:** By default a FathomDB database is **single-scope /
> single-agent** (one agent per database, `scope = ""`, using the default
> `ScopePolicy.unscoped()` / `ScopePolicy::Unscoped`). Schema **42** retains
> `scope` (`ScopePolicy`) as the **opt-in** engine-enforced isolation layer for
> multi-agent or shared-store deployments; existing single-agent code needs no
> configuration changes.

The Python, TypeScript, and Rust application SDKs use equivalent idiomatic
names and the same governed operation membership. The separate Rust facade
exposes lower-level inherent methods and re-exported types:

- **Core** — `Engine.open` (with optional `scope_policy` / `scopePolicy` to opt
  into multi-agent scope isolation over the single-scope default and opt-in
  `wal_replication_mode` / `walReplicationMode` for Stage 1 external WAL
  replication), cross-process `Engine.open_readonly` / `Engine.openReadonly`
  (mutation-free reader coexistence via `<db>.rlock`), `write`, `search`,
  `close`, `admin.configure`.
- **Model lifetime** — standalone `release_models` / `releaseModels` releases
  CLS and cross-encoder caches; engine-owned providers close with their engine.
- **Retrieval** — `search` (hybrid FTS5 + vector, RRF-fused, optional
  cross-encoder rerank with opt-in `ce_observations` and bounded `ce_windows`,
  opt-in group-aware bounded `collapse` under `grouped_v1`, compatible
  precomputed `query_vector` for provider-free opens, graph arm, and opt-in
  agent `hints`), `search_text_only`, `rerank`, `embed`.
- **Reads** — `read.get`, `read.get_many`, `read.list`, `read.catalog`
  (bounded, snapshot-consistent, `open_readonly`-compatible store catalog),
  `read.collection`, `read.operational_collections`,
  `read.operational_collection`, `read.mutations`,
  `read.crossed_boundary_since`, `read.projections`, projection-generation and
  mutation readiness, frozen canonical pagination, and operational-state reads
  (with `F3` `PropertyPredicate` `in` + bounded `or`/`and` groups on `search`,
  `read.canonical_page`, `read.list`, and `graph.expand`).
- **Provenance and dependencies** — versioned source provenance, immutable
  source dependencies, keyed dependency-closure status, and bounded dependency
  tracing.
- **Atomic actuation** — bounded caller-decided batches with idempotent terminal
  receipts, including `ActivateStagedSource` (`activate_staged_source`) for
  single-transaction atomic parent-chunk cutovers (`ADR #118`).
- **Frozen retrieval and evidence** — authenticated frozen contexts, frozen
  search, single (`resolve_evidence`) and bounded batch
  (`resolve_evidence_many`, `1..=50` with per-slot outcomes) exact source
  evidence resolution, plus stateless exact evidence helpers (`pack_evidence`
  and `map_ce_winner_to_evidence`).
- **Graph** — paginated `graph.neighbors` (`GraphNeighborsPageV1` with
  authenticated `fdbgc1.` cursors), `graph.search_expand`, and the constrained
  `graph.expand` API (schema version `2`, truthful `complete` +
  `GraphTruncationReasonV1`, and `fdbgc1.` pagination).
- **Lifecycle / erasure** — `transition`, `purge`, `erase_source`,
  `erase_sources`.
- **Projections** — `configure_projections` (declarative registry) +
  `read.projections`.
- **BYO-LLM** — `ingest_with_extractor`, `consolidate_with_provider`.
- Engine-attached instrumentation: `open_report`, `drain`, `counters`,
  `metrics_snapshot` / `metricsSnapshot` (pull-first lock-free counters,
  24-bucket microsecond histograms, storage/WAL/model gauges, and
  `dropped_events`), `set_profiling`, `set_slow_threshold_ms`, host-logger /
  subscriber attach.
- **Day-2 maintenance** — `backup` (`VACUUM INTO` hot backup returning
  `BackupReport`) and `compact` (`PRAGMA incremental_vacuum` returning
  `CompactReport`), plus opt-in open-time migration
  (`Engine.open(..., migrate=True, migrate_backup_dir=...)`).
- Operator CLI: `fathomdb doctor` (`23` verbs: integrity, resumable/unbounded
  data-plane integrity, `status`, `catalog`, `metrics`, `compact`,
  `migration-history`, `verify-export`, safe-export, verify-embedder, trace,
  dumps, `orphan-provenance`), `fathomdb export` /
  `fathomdb import` (`fathomdb.logical-export/v2`),
  `fathomdb recover --accept-data-loss` (truncate-wal, rebuild-vectors,
  rebuild-projections, complete-erasures, excise-source, excise-record), and
  `fathomdb migrate --backup-dir <dir> <db_path>` (offline Schema `37..=41 -> 42`
  upgrades; `37..=40 -> 41` in `0.8.36`–`0.8.39`). The CLI ships via 5-target
  prebuilt GitHub Release binaries, `crates.io` `fathomdb-cli`, and `pip install
  'fathomdb[cli]'` while keeping base `fathomdb` script-free.
- Local-first storage on SQLite (FTS5 + Path A packed-BLOB tables scanned via
  pure-Rust `fathomdb-vector-simd` in Schema **42**, with zero `sqlite-vec` in
  SDK/wheel/npm/MCP builds; `0.8.36`–`0.8.39` used Schema **41**, `0.8.35` used
  Schema **40**, `0.8.32` used **39**). Default opens create a fresh database or
  accept an existing matching-schema database; there is no default automatic
  migration. Under `ADR-0.8.36` (`H2`), upgrading legacy pre-Schema-`41`
  (`37..=40`) `vec0` stores to Schema `42` requires offline
  `fathomdb migrate --backup-dir <dir> <db_path>` (only `fathomdb-cli` links
  `legacy-vec0-migrate`); opt-in SDK `Engine.open(..., migrate=True,
  migrate_backup_dir=...)` upgrades committed Schema `41 -> 42` in-process and
  refuses `< 41` stores fail-closed.
- Two-axis versioning: workspace lockstep across the
  runtime/binding/CLI crates and the independently versioned
  `fathomdb-embedder-api` trait crate.

## Breaking since 0.8.9

- `SearchHit.id` is a typed `IdSpace` (`{space, value}`), no longer an
  integer row cursor. See [structured search hits](../guides/structured-search-hits.md).
- `source_id` is **mandatory** on every canonical node/edge write.
- Search results are ordered by **RRF fusion**, not the old
  union-dedup.
- An unsatisfiable `valid_from >= valid_until` window is refused with
  `WriteValidationError` (message-less), not `InvalidArgumentError`.
- A projection spec carrying `fts`/`vector` without the `searchable`
  role is refused.

The [CHANGELOG](https://github.com/fathomadb/fathomdb/blob/main/CHANGELOG.md)
is the authoritative list.

## Use the right SDK

Choose Python, TypeScript, or `fathomdb-sdk` for the high-level application
surface. Rust users can also consume the lower-level `fathomdb` facade crate. The
`fathomdb-cli` binary provides operator diagnostics and recovery.

## Known limitations

- Published performance evidence is workload- and environment-specific, not a
  general latency SLA; measure on the intended corpus and hardware. See
  [compatibility § performance posture](../compatibility/index.md).
- **Caller-supplied engine embedders** are unsupported before 1.x in every SDK;
  production engine admission selects the pinned built-in default or none.
- **No default automatic upgrades on `Engine.open`.** By default, a non-empty
  database must already have the compiled schema version (**42** Path A in
  `0.8.40`; **41** in `0.8.36`–`0.8.39`; **40** in `0.8.35`; `39` in `0.8.32`);
  upgrade committed Schema `41 -> 42` via opt-in SDK `Engine.open(...,
  migrate=True, migrate_backup_dir=...)` or offline `fathomdb migrate`, and
  upgrade pre-Schema-`41` (`37..=40`) `vec0` stores offline with
  `fathomdb migrate --backup-dir <dir> <db_path>` (SDK `migrate=True` refuses
  `< 41` stores fail-closed under `ADR-0.8.36` `H2`) — see
  [compatibility](../compatibility/index.md) and [CLI reference](../reference/cli.md).
