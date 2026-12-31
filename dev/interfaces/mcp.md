---
title: MCP Server Interface (fathomdb-mcp)
date: 2026-12-31
target_release: 0.8.40
desc: Launch contract, JSON config, SC-01..SC-11 startup matrix, read-only coexistence, continuations/frozen_context, error model, and embedded Rust Adapter API for fathomdb-mcp
blast_radius: src/rust/crates/fathomdb-mcp/**; dev/design/mcp-adapter/*.md; docs/reference/mcp.md; docs/guides/mcp-server.md
status: locked
---

# MCP Server Interface (`fathomdb-mcp`)

Authoritative server/runtime contract for `fathomdb-mcp` (`0.8.40`,
[`ADR-0.8.32-mcp-read-write-and-distribution.md`](../adr/ADR-0.8.32-mcp-read-write-and-distribution.md),
[`ADR-0.8.32-caller-scope-isolation.md`](../adr/ADR-0.8.32-caller-scope-isolation.md),
[`ADR-0.8.38-cross-process-readonly-lock-coexistence.md`](../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md),
`0.8.39` ADRs `#110`–`#113` / `seq-457`, and `0.8.40` ADRs `#116`–`#118` / `seq-460`).
Behavioral requirements live in [`dev/design/mcp-adapter/requirements.md`](../design/mcp-adapter/requirements.md)
(`MR-###`, `AC32-MCP-SAFETY-01`–`09`). Common tool arguments, compact text
grammar, field census, hints vocabulary, and per-tool schemas (`7` read + `2`
opt-in write tools) live in [`mcp-tools.md`](mcp-tools.md).

By default `fathomdb-mcp` runs strictly **read-only** (`allow_writes: false`),
opening read-only explicit and `roots` stores via `Engine::open_readonly`
(shared `<db>.rlock` coexisting concurrently with an external read-write
process) and exposing `7` read-only tools (`list_stores`, `use_store`,
`orient`, `search`, `fetch`, `expand`, `feedback`) with bounded exact
frozen-evidence retrieval. Write tools (`actuate`, `put_latest_state`) are
opt-in per store, open via `Engine::open`, require a non-empty writable
`scope`, enforce strict-only atomic writes with idempotent
`(store, scope, operation_id)` replay and CAS `expected_write_boundary`, and
never expose recovery, erasure, migration, bulk writes, or raw SQL.

## 1. Launch

```text
fathomdb-mcp --config <path.json>
fathomdb-mcp --config <path.json> --check-config
```

- Transport is stdio only: `stdout` carries MCP JSON-RPC only; diagnostics go to
  `stderr` (`MR-002`).
- `--check-config` validates the config, prints a JSON report to `stderr`, and
  exits `0` (valid) or `2` (invalid) without opening any store.
- Exit codes: `0` normal shutdown (stdin closed, before or after `initialize`;
  unparsable lines are ignored by transport); `2` invalid config or arguments;
  `1` other startup/handshake protocol failure. Store open failures never exit
  the process (`MR-003.3`).

## 2. Configuration (JSON; `ADR-0.6.0-operator-config-json-only`)

| Key | Type | Default | Rule |
| --- | --- | --- | --- |
| `stores` | object `name -> {path, create?, eager?, allow_writes?, scope?, sync_mode?, wal_replication_mode?, vector_retention?, allowed_kinds?, allowed_node_kinds?, allowed_edge_kinds?, allowed_collections?}` | `{}` | `path` absolute or relative to config file. `create` (default `false`; requires `allow_writes: true`, `SC-03`) passes `OpenOptions.create_if_missing` (`EP-07`), mapping `DatabaseNotFound` to `unavailable/missing_file`. `eager` opens at launch. `allow_writes` (default `false`) requires non-empty writable `scope` (`SC-01`, `SC-02`). `scope` is a string shorthand or `{read: [...], write?: "..."}`. `sync_mode` (`"normal"` \| `"full"`) configures `OpenOptions::with_sync_mode` on write-enabled stores (`SC-03`, `SC-05`, `SC-06`). `wal_replication_mode` (`"standard"` \| `"external_litestream"`, default `"standard"`) configures `OpenOptions::with_wal_replication_mode` on write-enabled stores (`SC-03`, `SC-05`, `SC-06`; `SC-09` forbids pairing `create: true` with `wal_replication_mode: "external_litestream"` because MCP stores do not bootstrap `ExplicitMaintenance` databases). `vector_retention` (`"all_revisions"` \| `"active_only"`, optional; default `None` — **never** defaulted to `AllRevisions` when omitted, so existing `ActiveOnly` stores reopen cleanly across read-only, `roots`, and omitted-config writable entries) configures `OpenOptions::with_vector_retention` on write-enabled stores (`SC-03`, `SC-05`, `SC-06`, `SC-10`). `allowed_*` are write-only allowlists (`SC-03`). |
| `roots` | array of `{path, suffix?}` | `[]` | Existing directory; regular files directly inside ending in `suffix` (default `.sqlite`; rejects path separators `/`, `\`, parent traversal `..`, and coordination/WAL sidecar suffixes `.lock`, `.rlock`, `-wal`, `-shm`, `-journal`, `Nit-1`) matching store-name grammar. Non-recursive, no symlinks, skips sidecar filenames during directory scans, strictly read-only (`SC-05`), opened via `Engine::open_readonly`. Explicit `stores` wins over `roots`; post-startup root files aliasing a configured store with incompatible policy (`SC-06`) are excluded dynamically. |
| `default_store` | string \| null | `null` | Session default when `store` omitted; must be addressable (`SC-09`). |
| `allow_writes` | bool | `false` | Global write posture (`SC-05` forbids pairing `roots` with top-level OR per-store `allow_writes: true`). Legacy key `"write"` rejected (`SC-04`). |
| `idle_timeout_secs` | int `>= 0` | `60` | `0` = never close (`MR-005.4`). |
| `max_open_stores` | int | `1` | Must be `1` (`MR-005.7`; multiple `eager: true` rejected by `SC-07`). |
| `admission_cap` | int `1..=7` | `4` | In-flight calls per store incl. abandoned (`MR-033.2`); FIFO wait until deadline. |
| `queue_limit` | int `>= 1` | `32` | Max waiting callers per store (`busy/admission`, `queue_full` when full). |
| `call_deadline_ms` | int `>= 100` | `10000` | Bounds wait for store open/permit (`busy/admission`, `deadline`). Does not abort started calls. |
| `run_limit_ms` | int `>= call_deadline_ms` | `max(30000, call_deadline_ms)` | Bounds started call (`SC-09` rejects `< call_deadline_ms`); returns `timeout/deadline` and tracks per-store blocking drain fence (`AC32-MCP-SAFETY-06`). Emits 1 s progress notifications when progress token is present. |
| `default_max_tokens` | int `>= 256` | `4000` | Default token budget (`MR-041.3`). |
| `snippet_bytes` | int `40..=2000` | `300` | UTF-8 byte cap for EP-17 snippets (head `min(48, snippet_bytes / 2)`). `snippet_chars` is unknown. |
| `search_mode` | `"text"` \| `"hybrid"` | `"text"` | `"hybrid"` requires `use_default_embedder: true` (`SC-09`). |
| `use_default_embedder` | bool | `false` | Passed to `OpenOptions`. |
| `telemetry_dir` | path \| null | `null` | Enables `<dir>/<store>.<pid>.<epoch>.jsonl` sink per open for `feedback`. Forbidden by `SC-11` when any configured store is read-only (`allow_writes: false`), `roots` is non-empty, or a read-only / `open_readonly` hosted engine is registered. |
| `result_format` | `"text"` \| `"structured"` | `"text"` | Case-sensitive; `"structured"` enables `structuredContent` and `outputSchema`. |
| `hints` | bool | `true` | Default for `hints` sidecar ([`mcp-tools.md`](mcp-tools.md)). |

Store names match `^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$` (not `.` or `..`). Unknown
keys fail closed.

### Startup conflict matrix (`SC-01`–`SC-11`)

Enforced identically by `--check-config`, `Config::{load,from_json_str,validate}`,
`Adapter::new`, and `Adapter::register_engine[_with_policy]`:

- **`SC-01`:** `allow_writes: true` with `scope` null, omitted, or `""`.
- **`SC-02`:** `allow_writes: true` with read-only `scope` (`write` omitted/null).
- **`SC-03`:** `allow_writes: false` with `scope.write`, `allowed_*`, `create: true`, explicit `sync_mode`, explicit `wal_replication_mode`, or explicit `vector_retention`.
- **`SC-04`:** Legacy `"write"` key present.
- **`SC-05`:** `roots` paired with any write enablement — top-level, per-store, or hosted (`Adapter::register_engine_with_policy`) `allow_writes: true`, `write`, `create`, `scope`, `sync_mode`, `wal_replication_mode`, or `vector_retention`.
- **`SC-06`:** Canonical-path/symlink store aliases with incompatible settings (including differing `wal_replication_mode` or `vector_retention`) or either enabling `allow_writes: true`. Enforced at startup across configured `stores` and `roots` AND re-checked dynamically in `Config::resolve()`, `Config::addressable_names()`, and `Registry::ensure_slot()` against newly materialized root files.
- **`SC-07`:** Multiple `eager: true` stores when `max_open_stores == 1`.
- **`SC-08`:** Malformed/contradictory `scope` policy (empty/duplicate tokens, `"*"`, write absent from read, NUL/control bytes, bounds exceeded).
- **`SC-09`:** Non-addressable `default_store`, `search_mode: "hybrid"` without `use_default_embedder: true`, `run_limit_ms < call_deadline_ms`, or a write-enabled store pairing `create: true` with `wal_replication_mode: "external_litestream"`.
- **`SC-10`:** Embedded `Adapter::register_engine[_with_policy]` conflicts with configured `stores[name]`, host `scope_policy`, host `sync_mode`, host `wal_replication_mode` when `policy.allow_writes == true` (writable hosted policies must match the host engine's `wal_replication_mode`, whereas `policy.allow_writes == false` with `policy.wal_replication_mode: None`, including `Adapter::register_engine`, admits an `ExternalLitestream` host engine cleanly because read-only MCP performs zero writes or checkpoints), host persisted `vector_retention` when `policy.vector_retention.is_some()` (omitted `None` admits both `AllRevisions` and `ActiveOnly` host engines cleanly), or `allow_writes: true` against an `Engine::open_readonly` host engine (`engine.is_readonly() == true`) (`AdapterError::PolicyConflict`, engine untouched).
- **`SC-11` (`0.8.38`, `ADR-0.8.38 #108` §4):** `telemetry_dir` is forbidden when any configured store has `allow_writes: false`, when `roots` is non-empty, or when registering a hosted store with `!policy.allow_writes || engine.is_readonly()` (including `Adapter::register_engine`, which requires `telemetry_dir: None`). Fails closed at config validation (`ConfigError`) or hosted registration (`AdapterError::PolicyConflict`, engine untouched). Read-only stores return `feedback` `status: "not_recorded"`, `reason: "telemetry_disabled"` without touching SQLite.

## 3. Continuations, response IDs & `frozen_context`

- Server-side LRU tables retain the last `256` continuations and `256` response
  IDs per `(store, scope_key)` bucket. Unknown, evicted, cross-store, or
  cross-epoch handles fail with `invalid_request/stale_handle` on unscoped
  stores (remedy: "re-run the search") and nondisclosing `not_found/not_found`
  on scoped stores (`AC32-MCP-SAFETY-04`).
- Continuation calls accept **only** `store`, `continuation`, `max_tokens`,
  `hints`, and `highlights` (anything else, including `collapse`,
  `collapse: null`, `query_vector`, `query_vector: null`,
  `property_predicates`, `property_predicates: null`, `include_timings`,
  `include_timings: null`, `include_properties`, or `include_properties: null`
  -> `invalid_request/bad_argument`; `include_properties` is carried forward
  from `CanonicalSearch` across both standard and grouped continuations).
- Standalone read-only continuations are exact within an epoch; embedded
  continuations are best-effort and emit `continuation_exact: false`.
- **Grouped bounded continuations (`ADR-0.8.37` §§8–9):**
  - Initial grouped search and every grouped continuation replay execute the
    **same actual SDK route** (`search_text_only` for ordinary text, `search`
    with graph disabled and unchanged CE behavior for ordinary hybrid, or
    `search_with_evidence` with the original frozen context for frozen/evidence
    requests) at fixed engine row limit `100` with canonical server snippet
    options (`max_bytes = snippet_bytes`, `max_windows = 1`,
    `head_bytes = snippet_head_bytes`, `highlights = true`,
    `max_point_queries = 100`) and frozen `explain` behavior. Caller page
    `highlights`, `hints`, and `max_tokens` are applied only after full-list
    validation.
  - Both initial execution and replay capture complete pre/post
    `VisibilityStateV1` (`schema_version`, `database_id`, `generation`, `nonce`,
    `canonical_write_boundary`, `projection_cursor`) and require exact equality
    (`pre == post == original`).
  - Initial admission requires an engine-minted grouped sequence witness
    (`grouping.same_grouped_sequence(&grouping) == true`), refusing absence
    with `conflict/state_drift` without globally invalidating a valid
    `frozen_context`. Replay requires BOTH `same_grouped_sequence` AND exact
    server-private streaming stable material commitment equality over the whole
    fixed-100 list (all emitted hit fields, body length+bytes, exact score/CE
    `f64` bits, deterministically ordered typed properties, source/revision
    identity, grouping public fields, degradation/fallback, positional CE
    observations, evidence artifact revisions, explanations excluding
    `correlation_id`, and snippets/windows/spans/highlights).
  - For grouped evidence routes, immutable original engine-minted
    `evidence_ref`s are retained and rendered on validated replays while
    freshly randomized refs are discarded (zero full-body resolver calls).
    Missing/evicted original `frozen_context` or replay drift refuses under
    scope-private stale/not-found errors without globally invalidating an
    otherwise valid `frozen_context`. `GroupedState` additionally binds
    `query_vector_sha256` (when `query_vector` was supplied) alongside
    `VisibilityStateV1`, `same_grouped_sequence`, `material`, and frozen/evidence
    digests (which authenticate stored `_fathomdb_embedder_profiles` / `mean_vec`
    state through SDK-only frozen/evidence tokens per `MR-070.2`).
    `continuation_exact: false` is preserved where current MCP truthfulness
    requires it.
  - **Byte bounds:** Grouped search/continuation responses enforce a shared
    `16 MiB` request/output/owned-stdio phase envelope before allocating owned
    output, JSON DOM, or text (`retained_owned + owned_output + 3*F + 3*min(F, 2 MiB) + scratch <= 16 MiB`,
    where `F = I + P + 34` binds borrowed request-ID JSON bytes `I` without
    cloning or echoing the ID into errors, `P` is exact `CallToolResult` JSON
    bytes, and `34` is the pinned `rmcp =3.9.0` stdio framing overhead).
    Grouped continuation state is bounded to `<= 1 MiB` per entry and
    `<= 16 MiB` aggregate across the entire session across all `(store, scope_key)`
    buckets with global LRU eviction and lifetime-aware `Arc` drop accounting
    (eviction never releases bytes while an in-flight handler still owns the
    shared allocation); canonical `query_vector` buffer/string capacities and
    nested `property_predicates` vector/string capacities are charged inside
    `canonical_search_owned_bytes` under these same caps.
- **Graph expansion cursors (`ADR-0.8.39 #113`, `seq-457`):** `expand`
  pagination handles (`g<epoch>-<16hex>`, LRU-bounded at `256` per
  `(store, scope_key)`) retain fixed 32-byte domain-separated SHA-256 digests
  for canonical `edge_predicates` and `target_predicates`
  (`"fathomdb.mcp.graph-cursor-preds.v1\0"`). Resuming a `cursor` with altered
  or swapped predicates fails closed with `invalid_request/bad_argument` before
  store acquisition (with engine `expand_request_digest` verification retained
  as backstop), and raw `fdbgc1.` cursor bytes never leave the server.
- **Frozen contexts (`ADR-0.8.32 #103`):** Drift authority delegates exclusively
  to Schema 42 partitioned watermark validation (surviving idle close/reopen
  epoch bumps and unrelated additive/cross-scope writes). Partitioned drift
  fails closed with `conflict/state_drift` (remedy: re-run `search` with
  `freeze: true`).

## 4. Errors

Tool errors return MCP results with `isError: true` (structured:
`{error: {class, code, message, remedy, candidates?, detail?, category?, is_retryable?, validation?, busy?}}`;
compact: rendered error line). When an error originates from `fathomdb-sdk`
(`from_sdk` or `from_open`), `detail` carries the SDK `ErrorKind` name,
`category` carries the SDK category (`transient | caller | capacity | fatal`),
`is_retryable` carries the SDK retryability flag, and `EngineError::WriteValidation`
additionally attaches static zero-echo `validation: {field?, reason}` (using
`'static` identifiers only; never echoes caller text). Adapter-synthesized
errors omit `detail`, `category`, `is_retryable`, and `validation`. Messages
use fixed templates and never quote raw SDK message text. Protocol faults and
panicking handlers return JSON-RPC errors (`MR-002.2`).

| `class` | Typical `code`s | Source |
| --- | --- | --- |
| `invalid_request` | `unknown_store`, `bad_store_name`, `unknown_argument`, `refs_not_in_response`, `bad_argument`, `unsupported_ref`, `stale_handle`, `wrong_store`, `bound_exceeded`, `writes_disabled`, `kind_not_allowed`, `forbidden_operation`, `scope_violation` | Adapter validation; SDK `InvalidArgument`, `WriteValidation`, `SchemaValidation`, `ScopeViolation`, filter errors; expansion `> 10,000` edges; read-only write refusal; `allowed_*` or operator escape hatch refusal |
| `not_found` | `not_found` | Missing record (`fetch`) or nondisclosing cross-scope reference (`AC32-MCP-SAFETY-04`) |
| `conflict` | `stale_write_boundary`, `operation_id_conflict`, `state_drift`, `lifecycle_conflict` | CAS mismatch (`observed_write_boundary`), differing `operation_id` replay, frozen drift, lifecycle conflict |
| `not_ready` | `opening`, `reopening`, `draining`, `embedder_not_ready`, `vector_disabled` | Open/drain readiness or missing/disabled vector embedder |
| `unavailable` | `open_failed`, `database_locked`, `corrupt`, `migration_refused` (remedy directs operators to offline `fathomdb migrate`), `missing_file` | Store open failure (`MR-003.3`) |
| `timeout` | `deadline`, `cancelled` | Exceeded `run_limit_ms` (abandoned call retains permit until engine returns) or client cancellation |
| `busy` | `admission`, `store_switch` | Permit wait failed (`busy` carries `reason` in `{"queue_full", "deadline", "engine_overloaded"}`, `in_flight`, `queued`, `abandoned`, `stuck`; no `retry_after_ms`) or open store busy |
| `internal` | `internal`, `panic` | Unexpected internal error (never contains record content) |

## 5. Embedded Rust API (`fathomdb-mcp` library)

Public crate items (everything else is crate-private; `seams::Seams` is
`test-seams`-only):

- `Adapter::new(config: config::Config) -> Result<Adapter, AdapterError>`:
  Revalidates `config`, starts idle clock and `eager` opens inside a Tokio
  runtime (`InvalidConfig` / `NoRuntime`). `Clone` shares one registry.
- `Adapter::register_engine(&self, name, Arc<fathomdb_sdk::Engine>)` &
  `Adapter::register_engine_with_policy(&self, name, engine, HostedStorePolicy)`:
  Serves a host-owned engine (`BadStoreName`, `DuplicateStore`, `PolicyConflict`
  on `SC-10` or `SC-11`). `register_engine` registers a read-only default policy
  and therefore requires `config.telemetry_dir` to be `None` (`SC-11`);
  hosts needing telemetry on a writable hosted engine must call
  `register_engine_with_policy` with `allow_writes: true` and a writable
  non-`open_readonly` `Engine`. Adapter never opens/drains/closes hosted
  engines (fixed epoch 1, no idle timeout, excluded from `max_open_stores`,
  `continuation_exact: false`). Because `fathomdb_sdk::Engine` does not expose
  a filesystem path accessor (`MR-070.2`), `SC-06` canonical-path alias checks
  cover configured `stores` and `roots` only; embedded hosts remain responsible
  for not registering two hosted engines or a hosted engine and a configured
  path targeting the same underlying file with conflicting policies.
- `HostedStorePolicy`: `allow_writes`, `scope`, `sync_mode`,
  `wal_replication_mode: Option<WalReplicationMode>`,
  `vector_retention: Option<VectorRetentionMode>`, `allowed_kinds`,
  `allowed_node_kinds`, `allowed_edge_kinds`, `allowed_collections` (`Default` =
  read-only + `SyncMode::Normal` + `wal_replication_mode: None` +
  `vector_retention: None`; builders `with_sync_mode`,
  `with_wal_replication_mode`, and `with_vector_retention`).
- `Adapter::connection(&self) -> edge::FathomServer`: Per-connection rmcp
  `ServerHandler` (`7` or `9` tools; `Clone` shares session).
- `Adapter::shutdown(&self)` (async): Stops admission, enforces blocking drain
  fence (`AC32-MCP-SAFETY-06`), closes adapter-opened stores (leaves hosted
  engines open).
- `AdapterError`: `InvalidConfig`, `NoRuntime`, `BadStoreName`,
  `DuplicateStore`, `PolicyConflict`.
- `config::{Config, ConfigError, StoreEntry, Root, SearchMode, Resolution, NameError}`:
  `from_json_str`, `load`, `validate`, `resolve`, `addressable_names`.

## CE controls (0.8.37 intentional unsupported path)

MCP `search` recognizes `ce_observations` and closed `ce_windows` containing
`max_windows` / `max_total_pairs`. Explicit true observations or any window
request fails with `invalid_request/bad_argument`, directing clients to the
SDK ordinary/frozen/evidence CE routes. MCP has no caller CE depth/pool
admission contract. Omitted/false observations preserve default behavior;
no option is silently ignored and no CE receipt is fabricated. Unknown nested
window keys and null boolean observations are invalid.

## Precomputed `query_vector` (0.8.37 Slice 50)

MCP `search` accepts optional closed `query_vector`
(`{profile?, embedder_name, embedder_revision, dimension, representation?, values}`;
`null` and unknown keys are invalid) targeting an existing supported stored
default embedder profile without requiring a runtime embedder:

- **Mode selection & refusals:** Omitting `mode` when `query_vector` is present
  defaults to `"hybrid"` even when `use_default_embedder: false`. Combining
  `query_vector` with `mode: "text"` or with `continuation` fails closed with
  `invalid_request/bad_argument`. Non-finite numbers, `f64 -> f32` overflow,
  zero or out-of-tolerance L2 norm (`||v||_2` outside `1.0 +/- 1e-4` in `f64`),
  wrong dimension/cohort/profile/representation, or empty `query` fail closed
  with `invalid_request/bad_argument` without echoing raw vector or model bytes.
- **Canonicalization & handles:** `-0.0` is cleared to `+0.0` before computing
  the domain-separated `"fathomdb.query_vector.v1\0"` SHA-256 digest so
  semantically equal vectors produce identical `response_id` and `continuation`
  handles; input vectors are never silently renormalized or mean-centered.
- **Degradations & drift:** When `query_vector` is supplied, MCP suppresses
  only the adapter-synthesized `{arm: "vector", reason: "embedder_unavailable"}`
  degradation while continuing to forward all engine-emitted `soft_fallback`
  and `degradations`. Frozen drift probes retain `FrozenSearchOptions::default()`
  (`query_vector: None`), catching post-mint database and `_fathomdb_embedder_profiles` /
  `mean_vec` drift cleanly via `conflict/state_drift` (or scope-private
  `stale_handle` / `not_found` on grouped continuation replay).
