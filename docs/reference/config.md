# Config

## Process-start SQLite mode (0.8.25)

Before any Engine opens, a process may select one of two SQLite runtime modes:

| Mode | Python | TypeScript | Rust |
| ---- | ------ | ---------- | ---- |
| Performance | `admin.configure_runtime(sqlite_mode="performance")` | `admin.configureRuntime({ sqliteMode: "performance" })` | `admin::configure_runtime(RuntimeSqliteMode::Performance)` |
| Diagnostics | `admin.configure_runtime(sqlite_mode="diagnostics")` | `admin.configureRuntime({ sqliteMode: "diagnostics" })` | `admin::configure_runtime(RuntimeSqliteMode::Diagnostics)` |

Performance is the default selected by the first Engine open. It disables
SQLite global memory statistics and heap-limit enforcement for lower shared
runtime overhead. Diagnostics preserves those facilities for measurement and
troubleshooting. The 0.8.25 runtime also performs bounded prepared-statement
reuse internally; there is no caller tuning knob for its cache.

The choice is process-wide and lasts until restart. Repeating the effective
mode succeeds, including after an Engine opens. A conflicting request raises
`RuntimeConfigurationError` with the requested and effective modes. A first
request made after another user of SQLite has initialized the runtime fails
as too late, with an optional SQLite code. In a Rust process that also uses
`rusqlite`, the first SQLite connection of any kind initializes the runtime,
so call `configure_runtime` or open the first Engine before it. This API does not call
`sqlite3_shutdown()` and is not a database permission or file-access boundary.

## Engine configuration

Engine-owned runtime knobs (**0.8.40**; GPU pool settings introduced in 0.8.28). The same knobs are exposed by
every binding in idiomatic spelling (Python snake_case, TS camelCase,
Rust snake_case).

Authoritative spec: [`dev/design/engine.md`](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/dev/design/engine.md) and [`dev/interfaces/contracts/open-config.md`](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/dev/interfaces/contracts/open-config.md);
cross-binding symmetry pinned by `dev/design/bindings.md` § 6.

## Configuration and Behavior Reference

This reference maps FathomDB's core behavioral settings to their exact
defaults, runtime effects, trade-offs, and cross-setting interactions across
Rust (`fathomdb-sdk` / `fathomdb`), Python, TypeScript, and `fathomdb-mcp`.

| Setting & Surface Spellings | Default | Behavioral Effect | Trade-Offs & Cross-Setting Interactions |
| --- | --- | --- | --- |
| **`VectorRetentionMode`** · Rust `OpenOptions::with_vector_retention` / `EngineConfig::with_vector_retention` / `Engine::vector_retention()`; Python `EngineConfig.vector_retention` (`"all_revisions" \| "active_only" \| None`) / `engine.vector_retention()`; TypeScript `EngineConfig.vectorRetention` / `engine.vectorRetention()`; MCP optional `stores.<name>.vector_retention` / `HostedStorePolicy.vector_retention` | **`AllRevisions`** (`"all_revisions"`) on fresh DB; omitted honors persisted mode on reopen (including `open_readonly` and MCP) | **`AllRevisions`:** retains vectors for superseded revisions alongside active heads (default active scans still skip all-superseded chunks via Schema `42` `active_head_count > 0`). **`ActiveOnly`:** retires superseded vector slots inline on supersession, zeroing dead bytes under `PRAGMA secure_delete = ON`, preventing supersession-before-drain re-insertion, and letting `compact()` repack sparse chunks with lifted cap and `CompactReport.vector_chunks_compacted` (`vectorChunksCompacted`), aligned with `--rebuild-vectors`, `logical-export/v2` (`ManifestEmbedderIdentityV2.vector_retention`), and `doctor` (`status`, `dump-profile`, `compact`). Companion `P3` unchanged-body vector reuse is **default-on** under both modes (`0` `.embed()` calls on metadata-only updates, `max_l2 = 0.0`). | **Persisted & fail-closed mismatch guard:** persisted on `_fathomdb_embedder_profiles` and folded into `declaration_digest()`; opening an existing store with a conflicting explicit mode fails closed with `VectorRetentionMismatch` (`InvalidArgument`). **Historical dense trade-off:** requesting `include_superseded = true` on an `ActiveOnly` store returns **`SoftFallback { branch: Vector }`** (degrading cleanly to lexical FTS5 rather than silently returning empty dense hits). **MCP policy:** setting `stores.<name>.vector_retention` requires `allow_writes: true`; omitting it never defaults to `AllRevisions`, so existing `ActiveOnly` stores reopen cleanly. |
| **`CpuBatchPacingConfig`** · Rust-internal `pub(crate)` in `fathomdb-engine` (not a public SDK knob); runtime kill-switch `FATHOMDB_CPU_PACING=0` | **`enabled = false`** (`PART A: DEFERRED`; unbatched `batch = 1` CPU dispatch retained until promotion gates clear) | Independently of `CpuBatchPacingConfig.enabled`, Candle's private CPU Rayon pool unconditionally sizes threads to `available.max(1).clamp(1, 4)` (overridden by `RAYON_NUM_THREADS`). `CpuBatchPacingConfig.enabled` separately gates exact-post-truncation-token-length projection micro-batching (literal `L2 = 0.0`, `0` flips vs. `batch = 1`) and `max_active_proj = 1` foreground priority with anti-starvation yield cap `max_consecutive_fg = 4` (clamped `1..=64`). `FATHOMDB_CPU_PACING=0` forces immediate fallback to `batch = 1`. | **CPU-only isolation:** has **zero effect on CUDA execution** (`embed-cuda` / `rerank-cuda`). Does not change stored vector identity, `mean_vec` schema, or SDK/MCP APIs. |
| **`include_superseded`** · Rust `ReadView.include_superseded`; Python `ReadView(include_superseded=...)` (passed via `view=`); TypeScript `ReadView.includeSuperseded`; MCP `search` & `fetch` `include_superseded` | **`false`** (active current heads only) | Widens read and search visibility to include superseded historical revisions while keeping mandatory edge expiry, `ScopePolicy`, and dependency-closure barriers intact. | **With `VectorRetentionMode::ActiveOnly`:** standard hybrid search returns **`SoftFallback { branch: Vector }`** (lexical-only fallback). **With `CollapseOptions`:** **strictly refused** (`EngineError::InvalidArgument`) per `ADR #107`. **With `graph.expand`:** **strictly refused** with `GraphExpansionErrorV1::GraphContextInvalid` at `/context` (use bitemporal `as_of_write_cursor` / `as_of_epoch_ms` instead). |
| **`CollapseOptions`** · Rust `SearchOptions.collapse` (`collapse_by`, `max_per_group`); Python `collapse: CollapseOptions \| None`; TypeScript `collapse?: CollapseOptions` (`collapseBy`, `maxPerGroup`); MCP `search` `collapse` | **`None`** (grouping bypassed); when set, `max_per_group` is `1..=100`, default **`1`** | Activates bounded active-only group-aware retrieval (`grouped_v1`) over a filterable property declaration, preserving deterministic per-group quotas across Hamming/SQ8/f32, lexical, fusion, and optional CE stages. In `0.8.40`, `collapse/hydrate.rs` `TextLedger` starts with a `4,096 B` initial baseline, charges `properties_json.len() * 10` + `metadata * 4` + `body.len() * 2` (cached) / `* 3` (uncached) + `2048` in `hydrate()`, and charges `2 * source.len()` once per distinct `(ar.scope, sl.source_revision_id)` + `metadata * 12` + `8192` in `reserve_evidence`; PyO3/NAPI `grouped_output.rs` reserves **`512 B`/key** within the shared `16 MiB` envelope while preserving `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`. | **Strict refusals (`EngineError::InvalidArgument`):** refused when combined with `include_superseded = true` (`ADR #107`), `include_inactive = true`, or `use_graph_arm = true`; `graph.search_expand` and `search_expand_frozen` accept `collapse` on `SearchExpandOptions` / as an optional kwarg across Rust, Python, and TypeScript, and actively refuse any non-`None` / non-`undefined` value with `InvalidArgument` (`"grouping with graph expansion is unsupported"`). Superseded and masked vector slots never consume the `100,000` grouped vector observation budget (`0.8.40` `grouped.rs` P0 fix). |
| **`ActivateStagedSource` (`require_embedded`)** · Rust `ActuationOperationV1::ActivateStagedSource(ActivateStagedSourceV1)` (`.with_require_embedded(bool)`); Python `ActivateStagedSourceActuationV1` (`type: "activate_staged_source"`, `require_embedded?: bool`); TypeScript `{ type: "activate_staged_source", requireEmbedded?: boolean }`; MCP `actuate` op `"activate_staged_source"` | **`require_embedded = true`** (omitted defaults to `true`; explicit `None`/`null` rejected as `ActuationError` / `bad_argument`) | Single-transaction `O(1)`-op atomic cutover (`+0` top-level governed ops, parent-only receipt within the `256`-entry per-receipt `affected_revision_ids` bound) promoting a `Pending` parent and unbounded derived `Pending` chunks and optionally retiring a prior `v1` parent atomically. While `Pending`, staged parent and derived chunks are invisible to default active reads and search (`0` live disruption). | **`require_embedded = true` (default):** fails closed with **`LifecycleRefused` at `/operations/{i}/requireEmbedded`** if any staged vector-enrolled chunk is unembedded or `failed`, guaranteeing **`0 ms` post-cutover vector lag**. **`require_embedded = false`:** cuts over immediately with async post-cutover embedding catch-up. **Abandoned staging GC:** transitioning an unactivated `Pending` parent to `Deleted` or calling `erase_source` cleans up `state IN ('active', 'pending')` staged chunks atomically. |

### `VectorRetentionMode` usage across surfaces

Rust (`fathomdb-sdk`):

```rust
use fathomdb_sdk::{Engine, OpenOptions, VectorRetentionMode};

let engine = Engine::open(
    "./mydb.fdb",
    OpenOptions::default().with_vector_retention(VectorRetentionMode::ActiveOnly),
)?;
assert_eq!(engine.vector_retention(), VectorRetentionMode::ActiveOnly);
```

Python:

```python
from fathomdb import Engine, EngineConfig

engine = Engine.open(
    "./mydb.fdb",
    config=EngineConfig(vector_retention="active_only"),
)
assert engine.vector_retention() == "active_only"
```

TypeScript:

```ts
import { Engine } from "fathomdb";

const engine = await Engine.open("./mydb.fdb", {
  engineConfig: { vectorRetention: "active_only" },
});
const mode = engine.vectorRetention(); // "active_only"
```

MCP server (`fathomdb-mcp.json`, requires `allow_writes: true`; omit to preserve a store's persisted mode on reopen):

```json
{
  "stores": {
    "notes": {
      "path": "./mydb.fdb",
      "allow_writes": true,
      "scope": { "read": ["agent-a"], "write": "agent-a" },
      "vector_retention": "active_only"
    }
  }
}
```

### `ActivateStagedSource` atomic cutover usage across surfaces

Stage a `Pending` parent and derived `Pending` chunks, drain projection workers
so vector-enrolled chunks are embedded, then cut over atomically with
`require_embedded = true` (or set `false` for async embedding catch-up):

Rust (`fathomdb-sdk`):

```rust
use fathomdb_sdk::{ActivateStagedSourceV1, ActuationBatchV1, ActuationOperationV1};

let op = ActivateStagedSourceV1::new("doc:v2", "rev:doc:v2")?
    .with_supersede("doc:v1", "rev:doc:v1")?
    .with_require_embedded(true);
let receipt = engine.actuate(ActuationBatchV1::new(
    "cutover-doc-v2",
    vec![ActuationOperationV1::ActivateStagedSource(op)],
)?)?;
```

Python:

```python
receipt = engine.actuate(
    {
        "schema_version": 1,
        "operation_id": "cutover-doc-v2",
        "operations": [
            {
                "type": "activate_staged_source",
                "staged_logical_id": "doc:v2",
                "expected_staged_revision_id": "rev:doc:v2",
                "supersede_logical_id": "doc:v1",
                "expected_superseded_revision_id": "rev:doc:v1",
                "require_embedded": True,
            }
        ],
    }
)
```

TypeScript:

```ts
const receipt = await engine.actuate({
  schemaVersion: 1,
  operationId: "cutover-doc-v2",
  operations: [
    {
      type: "activate_staged_source",
      stagedLogicalId: "doc:v2",
      expectedStagedRevisionId: "rev:doc:v2",
      supersedeLogicalId: "doc:v1",
      expectedSupersededRevisionId: "rev:doc:v1",
      requireEmbedded: true,
    },
  ],
});
```

MCP server (`actuate` tool arguments):

```json
{
  "operation_id": "cutover-doc-v2",
  "operations": [
    {
      "op": "activate_staged_source",
      "staged_logical_id": "doc:v2",
      "expected_staged_revision_id": "rev:doc:v2",
      "supersede_logical_id": "doc:v1",
      "expected_superseded_revision_id": "rev:doc:v1",
      "require_embedded": true
    }
  ]
}
```

## Knob matrix

| Knob | Python | TypeScript | Range | Default | Runtime effect |
| --- | --- | --- | --- | --- | --- |
| Projection workers | `scheduler_runtime_threads` | `schedulerRuntimeThreads` | `1..=64` | `2` | Starts that many projection workers and worker-owned SQLite connections; projection admission is `64 × workers`. |
| Embedder workers | `embedder_pool_size` | `embedderPoolSize` | `1..=64` | `5` | Bounds simultaneous provider calls; the waiting queue holds `4 × workers`. With no provider, no embedder worker or queue starts. |
| Embedder deadline | `embedder_call_timeout_ms` | `embedderCallTimeoutMs` | `1..=4,294,967,295` ms | `30,000` ms | One deadline covers queue wait plus provider service on production embedding paths. |
| Provenance retention | `provenance_row_cap` | `provenanceRowCap` | `0..=2^53-1` rows | `1,000,000` rows | Bounds retained provenance rows; `0` disables retention. |
| Slow event threshold | `slow_threshold_ms` | `slowThresholdMs` | `0..=2^53-1` ms | `100` ms | Governs operation and SQLite-statement slow signals; `0` accepts every positive duration. |
| GPU pool mode (0.8.28) | `cuda_pool` | `cudaPool` | `"auto"`, `"on"`, `"off"` | `FATHOMDB_POOL_MODE`, else `"auto"` | The Jetson private CUDA memory pool ([embedder](../embedder.md#jetson-private-cuda-memory-pool)); `"off"` keeps the earlier allocator. |
| GPU pool cap (0.8.28) | `cuda_pool_max_size` | `cudaPoolMaxSize` | `33,554,432..` bytes | `FATHOMDB_POOL_MAXSIZE`, else 1/20 of device memory (3 GiB on the AGX Orin 64 GB) | The pool's cap; it serves about a third of it on JetPack 6. |
| GPU pool release threshold (0.8.28) | `cuda_pool_release_threshold` | `cudaPoolReleaseThreshold` | `"0"`, `"max"` | `FATHOMDB_POOL_RELEASE_THRESHOLD`, else `"0"` | `"0"`: freed GPU memory returns to the system automatically. `"max"`: it stays reserved while any FathomDB model is open in the process and is returned when the last one closes. |
| Caller scope policy (0.8.32) | `scope_policy` | `scopePolicy` | `ScopePolicy` (`unscoped`, `single`, `read_only`/`readOnly`, `read_write`/`readWrite`) | `ScopePolicy.unscoped()` | Selects single-scope default (`scope = ""`) or opts a multi-agent handle into enforced read visibility and write authority. |
| WAL durability sync mode (0.8.32) | `sync_mode` | `syncMode` | `"normal"`, `"full"` (`SyncMode::{Normal, Full}` in Rust) | `"normal"` | Configures `PRAGMA synchronous` (`NORMAL` default or `FULL` per-commit WAL `fsync`) on both writer and projection/runtime connections. |
| WAL replication mode (0.8.38) | `wal_replication_mode` | `walReplicationMode` | `"standard"`, `"external_litestream"` (`WalReplicationMode::{Standard, ExternalLitestream}` in Rust) | `"standard"` | `"standard"` sets `PRAGMA wal_autocheckpoint = 1000` with coordinated post-`drain()` / bulk-ingest checkpoints; `"external_litestream"` disables autonomous checkpoints (`wal_autocheckpoint = 0`, `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`) and reconciles fail-closed with `ExplicitMaintenance` GDPR erasure (`ADR #109`). |
| Vector retention mode (0.8.40) | `vector_retention` | `vectorRetention` | `"all_revisions"`, `"active_only"` (`VectorRetentionMode::{AllRevisions, ActiveOnly}` in Rust) | `"all_revisions"` on fresh DB; omitted honors persisted mode on reopen | Persisted on `_fathomdb_embedder_profiles` and folded into `declaration_digest()`; `"active_only"` retires superseded vector slots inline under `PRAGMA secure_delete = ON` and lets `compact()` reclaim sparse chunks; explicit conflict on reopen fails closed with `VectorRetentionMismatch` (`InvalidArgument`). See [Configuration and Behavior Reference](#configuration-and-behavior-reference). |
| Opt-in open-time migration (0.8.36+) | `migrate`, `migrate_backup_dir` | `migrate`, `migrateBackupDir` | `bool` + directory path (`OpenOptions::with_migrate` in Rust) | `False` / `None` (`CurrentOnly`) | Standing opt-in open-time migration with a SHA-256-verified backup (`41 -> 42`, standing for future `42+`); under `ADR-0.8.36` `H2`, pre-Schema-`41` `vec0` stores require offline `fathomdb migrate` and are refused fail-closed, and omitting `migrate_backup_dir` fails closed. |

## Single-scope default and `ScopePolicy` (0.8.32, Schema 39)

**By default a FathomDB database is single-scope / single-agent** (one agent per
database, storing `scope = ""` under the default `ScopePolicy.unscoped()` /
`ScopePolicy::Unscoped`). Schema **39** `scope` is the **opt-in** isolation
layer for multi-agent or shared-store deployments — existing single-agent code
needs no changes.

When opening a handle onto a shared multi-agent store, select an explicit policy:

- **Python (`fathomdb.ScopePolicy`):** `ScopePolicy.unscoped()`,
  `ScopePolicy.single(scope)`, `ScopePolicy.read_only(read_scopes)`, or
  `ScopePolicy.read_write(read_scopes, write_scope)`. Pass via
  `EngineConfig(scope_policy=...)` or `Engine.open(path, scope_policy=...)` (not
  both).
- **TypeScript (`ScopePolicy`):** `ScopePolicy.unscoped()`,
  `ScopePolicy.single(scope)`, `ScopePolicy.readOnly(readScopes)`, or
  `ScopePolicy.readWrite(readScopes, writeScope)`. Pass via
  `EngineOpenOptions.engineConfig.scopePolicy` or top-level
  `EngineOpenOptions.scopePolicy` (passing both throws `TypeError`).
- **Rust (`fathomdb_sdk::ScopePolicy` / `fathomdb::ScopePolicy`):**
  `ScopePolicy::Unscoped`, `ScopePolicy::single`, `ScopePolicy::read_only`, or
  `ScopePolicy::read_write`, configured with `EngineConfig::with_scope_policy`
  or `OpenOptions::with_scope_policy`.

Validation before filesystem/SQLite open requires `1..=32` read scopes, non-empty
UTF-8 tokens of at most `128` bytes, no leading or trailing whitespace, no ASCII
control characters (`NUL` or `\x1e`), no wildcard `"*"`, and `write_scope`
contained in `read_scopes`. `scope_policy` is fixed for the lifetime of the open
handle.

### Query compilation and persisted erasure policy

`query_stop_words` / `queryStopWords` is fixed at open and is not persisted.
`QueryStopWords` combines `(base ∪ extra) \ keep`: base is `"fathomdb"` or
`"none"`; extra/keep contain at most 256 lowercase alphanumeric tokens each,
at most 64 characters per token. Keep must belong to the base, and extra must
not. Matching is exact before stemming, without diacritic folding. The effective
list hash is `stop_words_sha256` / `stopWordsSha256` on the open report and traces.

`physical_erasure_policy` / `physicalErasurePolicy` is different: `None`/omitted
honors the stored policy on reopen and defaults a new store to `"autonomous"`.
An explicit `"autonomous"` or `"explicit_maintenance"` request on reopen must
match the persisted policy or open is refused. It cannot be switched at runtime.
See [maintenance](../operations/erasure.md#schedule-an-explicit-maintenance-window)
for queueing, exclusive windows and durable incomplete outcomes.

### WAL durability sync mode (`sync_mode` / `syncMode`, 0.8.32)

`sync_mode` (Python/Rust) / `syncMode` (TypeScript) is fixed per open handle and
is not persisted in the database file; `None` / `undefined` resolves to
`"normal"` (`SyncMode::Normal`). It applies to **both** the primary writer
connection and all background projection-worker/runtime connections:

- **`"normal"` / `SyncMode::Normal` (default, `PRAGMA synchronous = NORMAL`):**
  Guarantees zero database corruption and atomic prefix recovery to the last
  flushed or checkpointed WAL frame on unclean shutdown or power loss.
  Un-checkpointed commits buffered in volatile caches at power loss may roll
  back atomically as a contiguous suffix.
- **`"full"` / `SyncMode::Full` (opt-in, `PRAGMA synchronous = FULL`):**
  Issues per-commit WAL `fsync` (`SQLITE_SYNC_FULL`) for strict zero loss of
  every client-acknowledged commit on a local POSIX filesystem over an
  `fsync`/`FLUSH`/`FUA`-honoring block device, trading higher unbatched
  single-row commit latency (amortized on multi-row batches).
- **Entry points across surfaces:**
  - **Python:** `EngineConfig(sync_mode="normal" | "full")` or
    `Engine.open(path, sync_mode="normal" | "full")`.
  - **TypeScript:** `Engine.open(path, { engineConfig: { syncMode: "normal" | "full" } })`.
  - **Rust:** `OpenOptions::with_sync_mode(SyncMode::{Normal, Full})`
    (`fathomdb-sdk`) or `EngineConfig::with_sync_mode(SyncMode::{Normal, Full})`
    (`fathomdb` / `fathomdb-sdk`).
  - **MCP server (`fathomdb-mcp`):** Per-store `"sync_mode": "normal" | "full"`
    strictly on write-enabled (`allow_writes: true`) stores (`SC-03`, `SC-05`,
    `SC-06`, `SC-10`).
- Invalid string values fail closed before touching any database or `.lock`
  file. See [Operations — concurrency and durability limits](../operations/index.md#concurrency-and-durability-limits)
  for declared storage and non-recoverable fault boundaries.

The three GPU pool settings take effect only on AArch64 Linux CUDA builds;
elsewhere they are validated, read back and held to the rule below, but do
nothing. Explicit module model release does not reset these process-wide
settings; see [model lifetime](../embedder.md#release-module-models). Rust spells them as `EngineConfig` fields of types `CudaPoolMode`,
`u64` and `ReleaseThreshold`.

> **One pool configuration per process.** The GPU pool settings
> (`cuda_pool`, `cuda_pool_max_size`, `cuda_pool_release_threshold`) are
> fixed once per process: by the first `open` that passes any of them,
> or, if none does, by the `FATHOMDB_POOL_*` environment variables (or
> their defaults) at the first GPU use. A later `open` that sets one of
> them to a different value fails with an invalid-argument error naming
> the setting and the value in force. Closing every engine does not reset
> them. Opens that omit them never fail this way. An open that sets any of
> them fixes the configuration on every platform, including machines where
> the pool never engages (x86, discrete GPUs, CPU-only engines). Whether an
> open that omits them fixes the configuration depends on whether it builds
> a GPU device; set the same values on every open, or on none.
>
> In practice: pick one set of values per process, or leave them unset. A
> test suite that runs in one process (for example a single pytest run)
> must not open engines with different pool settings; run such cases in
> separate processes.
>
> A `cuda_pool_max_size` larger than the GPU's memory cannot be checked
> until the pool is created; the pool is then turned off, and the
> allocator report's reason is `invalid_setting`.

`None` (Python) or an omitted TypeScript field selects the listed default.
Python rejects booleans as integer settings; TypeScript requires finite safe
integers. Invalid values fail before database files, locks, workers, or provider
calls are started. Rust owns the effective defaults and final validation;
Python and TypeScript also check malformed or out-of-range input before native
open. The deadline starts before enqueue, covers queue wait and provider
service, and stays fixed for a batch. A full queue or queued expiry reports
`Overloaded` for direct embedding and leaves projection work pending; a
started provider failure or timeout consumes a projection retry. Hybrid search
may fall back to sparse results. Closing cancels pending requests, and a
provider still running after the shared 30-second post-quiescence drain budget
causes `SchedulerError` on explicit close. The requested configuration is frozen at open
and does not change when the slow threshold setter changes the effective value.

## Python — two equivalent forms

Object form:

```python
from fathomdb import Engine, EngineConfig

config = EngineConfig(embedder_pool_size=4, slow_threshold_ms=200)
engine = Engine.open("./mydb.fdb", config=config)
```

Keyword form:

```python
engine = Engine.open(
    "./mydb.fdb",
    embedder_pool_size=4,
    slow_threshold_ms=200,
)
```

The two forms are mutually exclusive within a single `Engine.open`
call. Unknown keyword arguments are rejected with `TypeError`.

## TypeScript

```ts
import { Engine } from "fathomdb";

const engine = await Engine.open("./mydb.fdb", {
  engineConfig: {
    embedderPoolSize: 4,
    slowThresholdMs: 200,
  },
});
```

`engine.config` is a frozen snapshot of the values requested at open. Changing
the object originally passed to `Engine.open` does not change the snapshot, and
the snapshot itself is readonly. It reports the open request rather than live
effective state, so a later `setSlowThresholdMs` call changes profiling behavior
without rewriting `engine.config.slowThresholdMs`.

NAPI uses a separate Tokio `spawn_blocking` handoff for blocking engine calls.
There is no binding handoff-pool sizing option in `EngineOpenOptions`.

## Non-fields

Python executor usage is caller-owned and is not an engine config
field. Path is positional on `Engine.open` and is not a config field. The
process-start SQLite mode above is also intentionally separate from
`EngineConfig` because it applies to the loaded runtime before any connection
exists. Candle CPU batch pacing (`ADR #115`, `0.8.39`) is likewise not an
`EngineConfig` field: it remains a fail-closed opt-in (`enabled = false`
default, `PART A: DEFERRED`, `1H-3` unparked); see
[Default Embedder](../embedder.md#caveats-and-limitations).

## Mutable-at-runtime

Only `slow_threshold_ms` / `slowThresholdMs` is mutable post-open via
`engine.set_slow_threshold_ms` / `engine.setSlowThresholdMs`. All
other runtime knobs are open-time only; both `physical_erasure_policy` and
`vector_retention` are persisted and must agree on reopen when explicitly
supplied. The setter changes the effective threshold, not the requested-open
configuration snapshot.

## See also

- [Python API — Engine.open](python-api.md)
- [TypeScript API — Engine.open](typescript-api.md)
- Authoritative spec: [`dev/design/engine.md`](https://github.com/fathomadb/fathomdb/blob/main/dev/design/engine.md)
