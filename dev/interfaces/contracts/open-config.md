---
title: Open, Configuration & Runtime Admission Contract
date: 2026-12-31
target_release: 0.8.40
desc: Cross-language Schema 42 open boundary, open_readonly, EngineConfig, VectorRetentionMode, ScopePolicy, SyncMode, embedder/CUDA admission, OpenReport, visibility state, and consolidated Configuration & Behavior Reference
blast_radius: fathomdb-engine; fathomdb-sdk; fathomdb-py; fathomdb-napi; fathomdb-mcp
status: locked
---

# Open, Configuration & Runtime Admission Contract

Cross-language contract for `engine.open`, `engine.open_readonly`, `engine.close`,
`EngineConfig`, `VectorRetentionMode`, `ScopePolicy`, `SyncMode`, built-in
embedder/CUDA admission, `OpenReport`, `release_models`, `read.visibility_state`,
and the consolidated [`settings -> behavior` reference](#7-configuration--behavior-reference-settings---behavior).
Language-specific spellings live in [`rust.md`](../rust.md),
[`rust-sdk.md`](../rust-sdk.md), [`python.md`](../python.md), and
[`typescript.md`](../typescript.md).

## 1. Fresh-database open boundary (Schema 42)

- Missing or zero-length paths bootstrap directly to **Schema `42`** with
  `PRAGMA auto_vacuum = INCREMENTAL` and Path A packed-BLOB vector tables
  (`_fathomdb_vector_{chunks,chunk_sq8,chunk_attrs,row_loc,f32}`) when
  `create_if_missing = true` (default), recording a `mode = 'bootstrap'` row in
  `_fathomdb_schema_migrations`.
- `create_if_missing = false` (`EP-07`, `OpenOptions.with_create_if_missing`)
  checks database existence under the sidecar lock before embedder or CUDA
  initialization and refuses a missing or zero-length path with
  `DatabaseNotFound`, leaving no database file and removing the `.lock` file if
  this call created it (for `open_readonly`, `ADR-0.8.38 #108` stats `<db>`
  before touching `<db>.rlock` so absent paths leave zero sidecar footprint).
- Non-empty databases open by default **only** when effective committed
  `PRAGMA user_version == 42`. Older schemas (`<= 41`), future schemas (`>= 43`),
  or non-empty version-`0` files fail closed with `IncompatibleSchemaVersion`
  before product mutation (cleaning up any newly created `.lock`). Any Schema
  `42` store still containing a rogue legacy `vector_default*` table fails
  closed at open with a storage/corruption error.
- **Opt-in migration (`HITL-1`, [`ADR-0.8.34 #104`](../../adr/ADR-0.8.34-standing-migration-and-day2-maintenance.md), [`ADR-0.8.36 #105`](../../adr/ADR-0.8.36-path-a-vector-storage.md) `H2` carve-out):**
  Callers may opt in on `OpenOptions` / top-level `Engine.open` via
  `migrate = true` + an explicit `migrate_backup_dir` (never on `EngineConfig`;
  fails closed if `migrate_backup_dir` is omitted or collides with the live DB's
  parent directory). Because `sqlite-vec` is strictly CLI-only (`legacy-vec0-migrate`)
  starting in Schema `41`, SDK `migrate = true` opens on pre-`41` (`37..=40`)
  stores fail closed with `IncompatibleSchemaVersion` directing callers to run
  offline `fathomdb migrate --backup-dir <dir> <db>` (without mutating the
  store or creating a backup), while upgrading Schema `41 -> 42` in-process and
  acting as a no-op on already-current Schema `42` stores. Offline CLI
  upgrades run via `fathomdb migrate` ([`cli.md`](../cli.md)). `fathomdb-mcp`
  stays strictly `CurrentOnly`.
- Open validates file header/schema/WAL integrity, acquires `<db>.lock`, verifies
  stored embedder compatibility, and starts readers (`8` dedicated workers) and
  projection workers. See [`engine.md`](../../design/engine.md) and
  [`migrations.md`](../../design/migrations.md).

## 2. `EngineConfig` & runtime knobs

All knobs resolve and validate before filesystem, lock, provider, SQLite, or
worker work. Out-of-range values or derived-capacity overflows fail with
`InvalidArgument` / `EngineOpenError::EngineConfiguration` (distinct from
process-wide SQLite `RuntimeConfiguration`). Exposed `engine.config` is an
immutable snapshot of requested open settings.

| Knob (`snake_case` / `camelCase`) | Accepted range; default | Effect |
| --- | --- | --- |
| `scheduler_runtime_threads` / `schedulerRuntimeThreads` | `1..=64`; `2` | Projection worker & connection count; active+queued rows and scan bounded by `64 * workers`. |
| `embedder_pool_size` / `embedderPoolSize` | `1..=64`; `5` | Provider worker count; waiting queue holds `4 * workers`. Absent without a provider. |
| `embedder_call_timeout_ms` / `embedderCallTimeoutMs` | `1..=u32::MAX`; `30_000` ms | Absolute queue+service deadline per call/batch across inference routes. |
| `provenance_row_cap` / `provenanceRowCap` | `0..=2^53-1`; `1_000_000` | Retained provenance cap after write/actuate commits (`0` disables retention). |
| `slow_threshold_ms` / `slowThresholdMs` | `0..=2^53-1`; `100` ms | Slow-operation/SQLite telemetry threshold (`>` threshold; `0` logs every positive duration). |
| `sync_mode` / `syncMode` | `Normal` \| `Full`; default `Normal` | Per-handle `PRAGMA synchronous = NORMAL` (`1`) or `FULL` (`2`, per-commit WAL `fsync`, [`ADR-0.8.32 #101`](../../adr/ADR-0.8.32-durability-sync-mode-and-power-loss-oracle.md)). Not persisted on disk. |
| `wal_replication_mode` / `walReplicationMode` | `Standard` \| `ExternalLitestream`; default `Standard` | Per-handle WAL checkpoint coordination mode ([`ADR-0.8.38 #109`](../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md)). `Standard` explicitly sets `PRAGMA wal_autocheckpoint = 1000` on the writer and every runtime/projection connection and enables non-blocking coordinated post-`drain()` (`PASSIVE` + unpinned `busy_timeout(0)` `RESTART` above `1,000` frames) and outer-loop bulk-ingest `PASSIVE` checkpoints. `ExternalLitestream` executes `PRAGMA wal_autocheckpoint = 0` on the writer and every runtime/projection connection, suppresses coordinated post-`drain()` and bulk-ingest checkpoints, retains Option 2 SQLite close-checkpoint semantics (`NO_CKPT_ON_CLOSE = 0`, zero `PERSIST_WAL`), keeps `Engine::compact` `PASSIVE`-only, and fails closed (`InvalidArgument` / `ExternalLitestreamRequiresExplicitMaintenance`, zero sidecars created, pre-CUDA and pre-embedder) unless the store is created or persisted with `PhysicalErasurePolicy::ExplicitMaintenance`. Not persisted on disk. |
| `scope_policy` / `scopePolicy` | `Unscoped` \| `Scoped { read, write? }`; default `Unscoped` | Caller scope isolation (`S39-COMPOSITE`, [`ADR-0.8.32 #102`](../../adr/ADR-0.8.32-caller-scope-isolation.md)). |
| `physical_erasure_policy` / `physicalErasurePolicy` | `Autonomous` \| `ExplicitMaintenance`; default `Autonomous` on fresh DB | Persisted in store; omitted honors stored policy on reopen; explicit conflict refuses open. |
| `vector_retention` / `vectorRetention` | `AllRevisions` (`"all_revisions"`) \| `ActiveOnly` (`"active_only"`); default `AllRevisions` on fresh DB | Persisted on `_fathomdb_embedder_profiles` (`profile = 'default'`) and folded into `declaration_digest()` (`schema_version >= 42`, [`ADR-0.8.40 #116`](../../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md)). Omitted honors persisted mode on reopen (including `open_readonly`); explicit conflict refuses open with `EngineOpenError::EngineConfiguration(VectorRetentionMismatch)` (`InvalidArgument` across SDKs). Inspected via non-command state accessor `Engine::vector_retention()` / `engine.vector_retention()` / `engine.vectorRetention()`. See [§7](#7-configuration--behavior-reference-settings---behavior). |
| `query_stop_words` / `queryStopWords` | optional `QueryStopWords` (`{ base: "fathomdb" \| "none", extra, keep }`) | Open-only exact pre-stemming stop-word configuration; effective hash reported in `OpenReport`/traces. |
| `cuda_pool` / `cuda_pool_max_size` / `cuda_pool_release_threshold` | `auto\|on\|off`, `>= 32 MiB`, `0\|max` | Process-wide Tegra CUDA private memory pool settings ([`ADR-0.8.28`](../../adr/ADR-0.8.28-tegra-private-cuda-pool.md)). One configuration holds per process. |

### Caller `ScopePolicy` grammar (`ADR-0.8.32 #100`)

- `ScopePolicy::Unscoped` binds the default single-scope/single-agent store
  (`scope = ""`).
- `ScopePolicy::read_only(read)` / `ScopePolicy::read_write(read, write)` bind
  scoped handles (`1..=MAX_READ_SCOPES` (`32`) unique non-empty tokens, each
  `<= MAX_SCOPE_TOKEN_BYTES` (`128`) UTF-8 bytes, no NUL/ASCII control bytes,
  wildcard `"*"` rejected). For `read_write`, `write` must belong to `read`.
- Attempting a mutation on a read-only scoped handle fails with
  `ScopeViolation` (`ScopeViolationError` / `FDB_SCOPE_VIOLATION`).

## 3. Built-in embedder, CUDA & vector verification admission

- **Production provider posture:** Built-in pinned BGE (`BAAI/bge-small-en-v1.5`,
  384-dim, CLS/Mean) or explicit `None` (`use_default_embedder = false`).
  Arbitrary custom numerical providers are not admitted on production SDKs
  ([`ADR-0.8.28-vector-compatibility-open-policy.md`](../../adr/ADR-0.8.28-vector-compatibility-open-policy.md));
  semantic extractor/consolidator subprocesses are separate.
- **Runtime device policy (0.8.23 Slice 70):** `FATHOMDB_EMBED_DEVICE` (and
  `FATHOMDB_RERANK_DEVICE`) accepts unset/`auto` (automatic CUDA with fallback
  to CPU on unavailable/incompatible evidence), `cpu` (strictly no CUDA calls),
  or forced `cuda:N` (strictly fails open with `EmbedDevicePolicy` /
  `RerankerDevicePolicy`, never silently falling back to CPU).
- **CUDA library check & compute floor:** Driver/cuBLAS/cuRAND major-version
  validation and minimum compute capability (`7.5` x86_64, `8.7` Jetson) run
  before device use; refused libraries fail with typed CUDA/open diagnostics.
- **Vector verification open errors:** Numerical mismatch against stored vectors
  refuses open with `VectorEquivalenceMismatch` (no attached engine). Inability
  to verify fails with `VectorVerification` carrying `probe_ordinal`
  (zero-based), `cause_code`, `cause_message`, `provider_kind`, and optional
  `provider_error`. Persisted TC-68 markers allow cached acceptance across
  restarts (not a fresh process re-check). Explicit subsequent `None`-provider
  open permits text-only access and compatible precomputed-vector dense search
  against existing supported stored profiles (`profile = "default"`,
  `fathomdb-bge-small-en-v1.5`, pinned revision, `dim = 384`;
  [`ADR-0.8.28` Slice 50 amendment](../../adr/ADR-0.8.28-vector-compatibility-open-policy.md#0837-slice-50-additive-amendment--compatible-precomputed-query-input-r2--seq-421))
  without loading/downloading an embedding provider, enrolling profiles,
  completing dense backlogs, or attesting external vector provenance.
- **TC-5 benchmark-only boundary:** Benchmark-only controls are excluded from
  shipped SDKs; `test-hooks` never ships in published wheels or packages.

## 4. `OpenReport`, `visibility_state` & `release_models`

- **`OpenReport`:** Returned alongside `Engine` (and accessible via
  `engine.open_report`). Carries schema version before/after, migration step
  records (fresh bootstrap steps or empty on reopen), embedder warmup timing,
  startup events, stop-word hash, visible CUDA device inventory, and declared
  capability flags (including `capabilities` metadata).
- **`read.visibility_state` (`EP-01`):** Pure read returning current
  `VisibilityState { database_id, generation, nonce, canonical_write_boundary, projection_cursor }`
  from `_fathomdb_read_visibility_state` without scanning canonical tables.
- **`release_models()` (package-level):** Explicitly drops process-cached
  embedder and cross-encoder model weights so host processes can reclaim RAM or
  VRAM when idle; subsequent opens reload models normally.
- **`engine.close()`:** Explicit, idempotent two-phase teardown. On read-write
  handles: cancel queued embed calls -> stop/join projection runtime ->
  drain/join reader pool -> uninstall profile callbacks & release primary
  connection -> release `.lock` -> bounded 30 s drain of embed-only workers. On
  read-only handles (`engine.open_readonly`): drain/join reader pool -> release
  `<db>.rlock` without touching or unlinking `<db>.lock` and without
  checkpointing WAL -> bounded 30 s drain of embed-only workers. Incomplete
  embed-only drain returns `SchedulerError`; a subsequent `close()` succeeds
  once workers exit.

## 5. Cross-process read-only open (`engine.open_readonly`, `0.8.38`)

Decision: [`ADR-0.8.38 #108`](../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md).

- **Coexistence & lock protocol:** `engine.open_readonly` opens an existing
  Schema `42` store for concurrent read-only access alongside an active
  read-write `engine.open` process (and any number of peer `open_readonly`
  processes). It acquires a **shared** OS lock on `<db>.rlock` (never
  `<db>.lock`), verifies `PRAGMA user_version == 42` and embedder
  compatibility, and opens SQLite reader connections with
  `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON`.
- **Fail-closed absent-path & write-option guards:** `open_readonly` never
  creates a database file or runs migrations. Absent or zero-length paths fail
  closed with `DatabaseNotFound` before touching `<db>.rlock` (leaving zero
  sidecar files). Supplying `create_if_missing = true`, `migrate = true`, or
  `migrate_backup_dir` fails closed with `InvalidArgument` (in Python those
  write-only kwargs are excluded from `Engine.open_readonly` and raise
  `TypeError`; in TypeScript `createIfMissing: false` and `migrate: false` are
  accepted as explicit no-ops while `true`, any `migrateBackupDir`, and unknown
  keys reject with `InvalidArgumentError` after `TypeError` checks).
- **Exclusivity with offline operators:** Exclusive offline recovery,
  migration, compaction, integrity, and `recompute-mean` commands acquire
  exclusive `<db>.lock` + `<db>.rlock`, so they fail closed with
  `DatabaseLocked` (`exit 71` in CLI) while any `open_readonly` handle is open,
  and vice versa.
- **Read-only handle invariants:** `engine.is_readonly` / `engine.isReadonly`
  returns `true` (`false` on read-write handles). Every mutation method on a
  read-only handle fails closed before SQLite with `ReadOnly`
  (`ReadOnlyError` / `FDB_READ_ONLY`). Background projection workers are not
  spawned (`drain()` is a bounded no-op), while a configured query embedder
  remains usable for live dense/hybrid/frozen reads. Cross-process visibility
  uses `PRAGMA data_version` to refresh read caches on external commits.

## 6. Stage 1 WAL replication mode & `Engine::status()` health gauge (`0.8.38`)

Decision: [`ADR-0.8.38 #109`](../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md).

- **`WalReplicationMode` (`Standard` | `ExternalLitestream`, default `Standard`):**
  - Per-handle runtime configuration (not persisted on disk).
  - Under `Standard`, FathomDB explicitly executes `PRAGMA wal_autocheckpoint = 1000`
    immediately after `PRAGMA journal_mode = WAL` on the writer connection AND
    on every runtime/projection connection (`ProjectionDispatcher`,
    `ProjectionWorker`, `RuntimeProbe`).
  - **Cross-language `drain(timeout)` coordinated checkpoint contract (Rust /
    `fathomdb-sdk` / Python / TypeScript):** On writable handles in `Standard`
    mode with a positive timeout (`timeout_ms > 0` / `timeout_s > 0` /
    `timeoutMs > 0`), after projection drain succeeds within budget, `drain`
    executes a non-blocking `PRAGMA wal_checkpoint(PASSIVE)` and — if completely
    unpinned (`busy == 0 && checkpointed_frames == log_frames`),
    `log_frames > 1_000`, and remaining drain budget is non-zero — attempts one
    `busy_timeout(0)` `PRAGMA wal_checkpoint(RESTART)` with symmetric
    `busy_timeout` restoration. Checkpointing is skipped with zero SQLite locks
    whenever `timeout == 0` (including Python's default `drain(timeout_s=0)`
    readiness poll), on `open_readonly` handles, or under `ExternalLitestream`.
    Busy or lock contention during the coordinated checkpoint never fails a
    completed `drain()`.
  - Under `ExternalLitestream`, FathomDB executes `PRAGMA wal_autocheckpoint = 0`
    immediately after `PRAGMA journal_mode = WAL` on the writer connection AND
    on every runtime/projection connection (`ProjectionDispatcher`,
    `ProjectionWorker`, and projection commit connections), and suppresses
    coordinated post-`drain()` and bulk-ingest checkpoints, preventing
    unsolicited auto-checkpoints from racing with an external WAL shipper.
  - **Option 2 close-checkpoint semantics (`seq-448`):** FathomDB retains
    SQLite's default close behavior (`NO_CKPT_ON_CLOSE = 0`, zero
    `SQLITE_FCNTL_PERSIST_WAL`). While an external Litestream reader pins `-wal`,
    SQLite skips the close checkpoint so `-wal` and its salt survive writer
    restarts intact; once the external reader stops, `engine.close()` cleanly
    checkpoints and unlinks `-wal`/`-shm` so the main `.sqlite` file is
    self-contained.
  - **Zero-sidecar fail-closed GDPR `ExplicitMaintenance` guard:** Across every
    open entry point (`Engine::open`, `Engine::open_with_choice_config_create_and_migrate`,
    and `Engine::open_readonly`), `ExternalLitestream` refuses fresh databases
    without explicit `PhysicalErasurePolicy::ExplicitMaintenance` AND refuses
    existing persisted `Autonomous` databases (even when
    `physical_erasure_policy` is omitted/`None`) with
    `EngineOpenError::EngineConfiguration(ExternalLitestreamRequiresExplicitMaintenance)`
    (`InvalidArgument` across SDKs) **before** creating `.sqlite`/`.lock`/`.rlock`
    sidecars, claiming the CUDA pool, loading the default embedder, or spawning
    dispatcher threads.
- **Non-command instrumentation `Engine::status()` -> `EngineStatus`:**
  - Measures `<db>-wal` directly via non-SQLite `symlink_metadata` (`lstat`)
    using default threshold `DEFAULT_WAL_WARNING_THRESHOLD_BYTES = 64 MiB`
    (`67_108_864` bytes):
    - `wal_bytes` / `walBytes`: byte length of regular `<db>-wal` (`0` when
      absent).
    - `wal_exists` / `walExists`: `true` when regular `<db>-wal` exists,
      `false` on `NotFound`.
    - `wal_warning_threshold_bytes` / `walWarningThresholdBytes`: effective
      threshold (`64 MiB` on `Engine::status()`).
    - `wal_growth_warning` / `walGrowthWarning`: `wal_bytes >= wal_warning_threshold_bytes`.
    - `wal_replication_mode` / `walReplicationMode`: active handle mode
      (`Standard` | `ExternalLitestream`).
    - `is_readonly` / `isReadonly`: whether this handle was opened read-only.
  - Checks handle liveness (`Err(Closing)` after `close()`) **without** entering
    `maintenance_admission`, so live WAL-growth polling never blocks or fails
    during an active `ErasureMaintenance` window.
  - Fails closed with `Storage` (`StorageError`) whenever `<db>-wal` is a
    non-regular file (symlink, directory, FIFO, or device node).

## 7. Configuration & Behavior Reference (`settings -> behavior`)

Binding cross-surface reference (`G1-040-VECTOR-RETENTION-DEFAULT`, `seq-460`)
mapping behavioral settings to exact defaults, runtime effects, trade-offs, and
cross-setting interactions across Rust, Python, TypeScript, and `fathomdb-mcp`.

| Setting & Surface Spellings | Default | Behavioral Effect | Trade-Offs & Cross-Setting Interactions |
| --- | --- | --- | --- |
| **`VectorRetentionMode`** · Rust `OpenOptions::with_vector_retention` / `EngineConfig.vector_retention` / `Engine::vector_retention()`; Py `EngineConfig.vector_retention` (`"all_revisions" \| "active_only" \| None`) / `engine.vector_retention()`; TS `EngineConfig.vectorRetention` / `engine.vectorRetention()`; MCP optional `stores.<name>.vector_retention` / `HostedStorePolicy.vector_retention` ([`ADR-0.8.40 #116`](../../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md)) | **`AllRevisions`** (`"all_revisions"`) on fresh DB; omitted honors persisted mode on reopen (including `open_readonly` & MCP) | **`AllRevisions`:** retains vectors for superseded revisions alongside active heads (default active scans still skip all-superseded chunks via Schema `42` `active_head_count > 0`). **`ActiveOnly`:** retires superseded vector slots inline on supersession, zeroing dead bytes under `PRAGMA secure_delete = ON`, preventing supersession-before-drain re-insertion, and letting `compact()` repack sparse chunks with lifted cap and `CompactReport.vector_chunks_compacted` (`vectorChunksCompacted`), aligned with `--rebuild-vectors`, `logical-export/v2` (`ManifestEmbedderIdentityV2.vector_retention`), and `doctor` (`status`, `dump-profile`, `compact`). Companion `P3` unchanged-body vector reuse is **default-on** under both modes (`0` `.embed()` calls on metadata-only updates, `max_l2 = 0.0`). | **Persisted & mismatch-guarded:** opening an existing store with a conflicting explicit mode fails closed with `VectorRetentionMismatch` (`InvalidArgument`). **Historical dense trade-off:** requesting `include_superseded = true` on an `ActiveOnly` store returns **`SoftFallback { branch: Vector }`** (degrading cleanly to lexical FTS5 rather than silently returning empty dense hits). MCP never defaults omitted `vector_retention` to `AllRevisions` so existing `ActiveOnly` stores reopen cleanly. |
| **`CpuBatchPacingConfig`** · Rust-internal `pub(crate)` in `fathomdb-engine` (not a public SDK knob); runtime kill-switch `FATHOMDB_CPU_PACING=0` ([`ADR-0.8.39 #115`](../../adr/ADR-0.8.39-candle-cpu-batch-pacing-and-ort-parking.md)) | **`enabled = false`** (`PART A: DEFERRED`; unbatched `batch = 1` CPU dispatch retained until all 5 promotion gates clear) | When enabled, groups queued CPU projection items by exact post-truncation token length (literal `L2 = 0.0`, `0` flips vs. `batch = 1`), enforces `max_active_proj = 1` foreground priority with bounded `max_consecutive_fg` anti-starvation yield cap, and sizes Candle Rayon threads to the usable core envelope. `FATHOMDB_CPU_PACING=0` forces immediate fallback to `batch = 1`. | **CPU-only isolation:** has **zero effect on CUDA execution** (`embed-cuda` / `rerank-cuda`). Does not change stored vector identity, `mean_vec` schema, or SDK/MCP APIs. |
| **`include_superseded`** · Rust `ReadView.include_superseded`; Py `ReadView.include_superseded` / `include_superseded` kwarg; TS `ReadView.includeSuperseded`; MCP `search` & `fetch` `include_superseded` ([`search-filter.md`](search-filter.md)) | **`false`** (active current heads only) | Widens read/search visibility to include superseded historical revisions while keeping mandatory edge expiry, `ScopePolicy`, and dependency-closure barriers intact. | **With `VectorRetentionMode::ActiveOnly`:** standard hybrid search returns **`SoftFallback { branch: Vector }`** (lexical-only fallback). **With `CollapseOptions`:** **strictly refused** (`EngineError::InvalidArgument`) per [`ADR-0.8.37 #107`](../../adr/ADR-0.8.37-group-aware-bounded-grouping.md). **With `graph.expand`:** **strictly refused** (use bitemporal `as_of_write_cursor` / `as_of_epoch_ms` instead). |
| **`CollapseOptions`** · Rust `SearchOptions.collapse` (`collapse_by`, `max_per_group`); Py `collapse: CollapseOptions \| None`; TS `collapse?: CollapseOptions` (`collapseBy`, `maxPerGroup`); MCP `search` `collapse` ([`ADR-0.8.37 #107`](../../adr/ADR-0.8.37-group-aware-bounded-grouping.md), tuned in [`ADR-0.8.40 #118`](../../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md)) | **`None`** (grouping bypassed); when set, `max_per_group` is `1..=100`, default **`1`** | Activates bounded active-only group-aware retrieval (`grouped_v1`) over a filterable property declaration, preserving deterministic per-group quotas across Hamming/SQ8/f32, lexical, fusion, and optional CE stages. In `0.8.40`, `collapse/hydrate.rs` `TextLedger` reserves **`10×` properties / `12×` metadata** with `source_body` deduplication keyed by **`(ar.scope, sl.source_revision_id)`**, and PyO3/NAPI `grouped_output.rs` reserves **`512 B`/key** on property map slots within the shared `16 MiB` phase envelope while preserving `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`. | **Strict refusals (`EngineError::InvalidArgument`):** refused when combined with `include_superseded = true`, `include_inactive = true`, or `use_graph_arm = true`; `graph.search_expand` and `search_expand_frozen` accept `collapse` on `SearchExpandOptions` / as an optional kwarg across Rust, Python, and TypeScript, and actively refuse any non-`None` / non-`undefined` value with `InvalidArgument` (`"grouping with graph expansion is unsupported"`). Superseded/masked vector slots never consume the `100,000` grouped vector observation budget (`0.8.40` P0 fix). |
| **`ActivateStagedSource` (`require_embedded`)** · Rust `ActuationOperationV1::ActivateStagedSource(ActivateStagedSourceV1)` (`.with_require_embedded(bool)`); Py `ActivateStagedSourceActuationV1` (`type: "activate_staged_source"`, `require_embedded?: bool`); TS `{ type: "activate_staged_source", requireEmbedded?: boolean }`; MCP `actuate` op `"activate_staged_source"` ([`ADR-0.8.40 #118`](../../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md)) | **`require_embedded = true`** (omitted defaults to `true`; explicit `null`/`None` rejected as `ActuationError` / `bad_argument`) | Single-transaction `O(1)`-op atomic cutover (`+0` top-level governed ops, parent-only receipt within the `256`-entry per-receipt `affected_revision_ids` bound) promoting a `Pending` parent and unbounded derived `Pending` chunks (`lifecycle_blob 1 -> 0`, `active_head_count` updated) and optionally retiring a prior `v1` parent atomically. While `Pending`, staged parent and chunks are invisible to default active reads/search (`0` live disruption). | **`require_embedded = true` (default):** fails closed with **`LifecycleRefused` at `/operations/{i}/requireEmbedded`** if any staged vector-enrolled chunk is unembedded or `failed`, guaranteeing **`0 ms` post-cutover vector lag**. **`require_embedded = false`:** cuts over immediately with async post-cutover embedding catch-up. **Abandoned staging GC:** transitioning an unactivated `Pending` parent to `Deleted` or calling `erase_source` cleans up `state IN ('active', 'pending')` staged chunks atomically. |
