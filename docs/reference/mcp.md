# MCP Server Reference (`fathomdb-mcp`)

> **Release 0.8.40, pre-1.0 beta.**
> Prepared for publication across crates.io, PyPI (`fathomdb[mcp]`), and
> 5-target GitHub Releases (newest published release: `0.8.39`). `fathomdb-mcp`
> opens stores strictly `CurrentOnly` (Schema `42`, no automatic migration;
> upgrade pre-Schema-`42` stores offline via `fathomdb migrate`), using live
> cross-process `Engine::open_readonly` (`<db>.rlock`) by default for read-only
> stores (`ADR #108`).

Client-facing reference for the `fathomdb-mcp` stdio server and Rust embedding
library. The normative wire specification lives in `dev/interfaces/mcp.md`
(launch, config, conflicts, continuations, errors, Rust `Adapter`) and
`dev/interfaces/mcp-tools.md` (tool envelopes, compact text grammar, and the
7/9-tool surface).

## CLI launch and exit codes

```text
fathomdb-mcp --config <path.json>
fathomdb-mcp --config <path.json> --check-config
```

| Exit code | Meaning |
| --- | --- |
| `0` | Normal shutdown (`stdin` closed before or after `initialize`) or valid `--check-config` |
| `1` | Startup or MCP handshake protocol failure |
| `2` | Invalid CLI arguments or configuration / startup conflict (`SC-01`–`SC-11`) |

`stdout` carries MCP JSON-RPC frames exclusively; all diagnostics go to
`stderr`. `--check-config` writes a single JSON object (`{"valid": ...}`) to
`stderr`, writes nothing to `stdout`, and never opens a database or creates a
`.lock` file.

## Configuration schema (JSON)

Unknown keys and the removed evaluation key `"write"` are rejected fail-closed.

| Key | Type | Default | Description |
| --- | --- | --- | --- |
| `stores` | object `name -> StoreEntry` | `{}` | Explicit named stores (see below). |
| `roots` | array of `{path, suffix?}` | `[]` | Non-recursive directory discovery (default suffix `.sqlite`); strictly read-only (`SC-05`). |
| `default_store` | string or null | `null` | Session default when a tool call omits `store`; must be addressable (`SC-09`). |
| `allow_writes` | bool | `false` | Global write opt-in guard; cannot pair with `roots` (`SC-05`). Per-store writes still require per-store `allow_writes: true` + writable `scope`. |
| `idle_timeout_secs` | integer >= 0 | `60` | Idle close timeout (`0` disables idle close). |
| `max_open_stores` | integer | `1` | Single open store at a time (`1`); multiple `eager: true` stores fail (`SC-07`). |
| `admission_cap` | integer 1..7 | `4` | Max concurrent engine calls per store. |
| `queue_limit` | integer >= 1 | `32` | Max queued calls waiting for an admission permit per store. |
| `call_deadline_ms` | integer >= 100 | `10000` | Max wait for store open and admission permit. |
| `run_limit_ms` | integer >= `call_deadline_ms` | `max(30000, call_deadline_ms)` | Bound on a started call before returning `timeout/deadline` (`SC-09`). |
| `default_max_tokens` | integer >= 256 | `4000` | Default response token budget. |
| `snippet_bytes` | integer 40..2000 | `300` | Match-centred snippet cap in UTF-8 bytes. |
| `search_mode` | `"text"` or `"hybrid"` | `"text"` | Default search mode; `"hybrid"` requires `use_default_embedder: true` (`SC-09`). |
| `use_default_embedder` | bool | `false` | Open stores with the built-in default embedder (requires `default-embedder` feature). |
| `telemetry_dir` | path or null | `null` | Directory for per-open JSONL telemetry sinks and `feedback` recording; forbidden by `SC-11` when any configured store is read-only (`allow_writes: false`), `roots` is non-empty, or a read-only / `open_readonly` hosted engine is registered. |
| `result_format` | `"text"` or `"structured"` | `"text"` | Compact text (default) or JSON-schema-validated `structuredContent`. |
| `hints` | bool | `true` | Include advisory `hints` sidecar unless overridden per call. |

### `StoreEntry` fields

| Field | Type | Default | Rule |
| --- | --- | --- | --- |
| `path` | string | required | Absolute or relative to the config file. |
| `create` | bool | `false` | Passes `OpenOptions.create_if_missing` (`EP-07`); requires `allow_writes: true` (`SC-03`). |
| `eager` | bool | `false` | Open at launch (at most one when `max_open_stores == 1`, `SC-07`). |
| `allow_writes` | bool | `false` | Enables `actuate` and `put_latest_state` for this store; requires writable `scope` (`SC-01`, `SC-02`). |
| `scope` | string or `{read: string[], write?: string}` or null | `null` | Caller `ScopePolicy`. String shorthand `"alpha"` maps to `read_write(["alpha"], "alpha")` when `allow_writes: true` or `read_only(["alpha"])` when `allow_writes: false`. |
| `sync_mode` | `"normal"` or `"full"` | omitted (`"normal"`) | WAL durability sync mode (`OpenOptions::with_sync_mode`, `ADR-0.8.32` `#101`); permitted only on write-enabled stores (`allow_writes: true`, `SC-03`; forbidden on `roots`, `SC-05`; conflicting values across canonical aliases fail under `SC-06`). |
| `wal_replication_mode` | `"standard"` or `"external_litestream"` | omitted (`"standard"`) | Stage 1 WAL replication mode (`ADR #109`); permitted only on write-enabled stores (`allow_writes: true`, `SC-03`; forbidden on `roots`, `SC-05`; `SC-09` forbids pairing `create: true` with `"external_litestream"`; conflicts fail under `SC-06`/`SC-10`). |
| `allowed_kinds` | string[] or null | `null` | Optional write-only allowlist of canonical node and edge kinds (`SC-03`). |
| `allowed_node_kinds` | string[] or null | `null` | Optional write-only allowlist of canonical node kinds (`SC-03`). |
| `allowed_edge_kinds` | string[] or null | `null` | Optional write-only allowlist of canonical edge kinds (`SC-03`). |
| `allowed_collections` | string[] or null | `null` | Optional write-only allowlist of `latest_state` collections (`SC-03`). |

## Fail-fast startup conflict matrix (`SC-01`–`SC-11`)

| Rule | Rejected condition |
| --- | --- |
| `SC-01` | `allow_writes: true` with `scope` null, omitted, or empty `""` |
| `SC-02` | `allow_writes: true` with a read-only `scope` grant (`write` omitted/null) |
| `SC-03` | `allow_writes: false` with `scope.write`, `allowed_*`, `create: true`, explicit `sync_mode`, or explicit `wal_replication_mode` |
| `SC-04` | Legacy evaluation key `"write"` present |
| `SC-05` | `roots` auto-discovery paired with write enablement (`allow_writes`, `write`, `create`, `scope`, `sync_mode`, or `wal_replication_mode`) |
| `SC-06` | Two store names resolving (via canonical path or symlink) to the same database file with incompatible settings (`scope`/`eager`/`create`/`sync_mode`/`wal_replication_mode`), or any duplicate alias where either enables `allow_writes: true` |
| `SC-07` | Multiple `eager: true` stores when `max_open_stores == 1` |
| `SC-08` | Malformed or contradictory `scope` grammar (empty/duplicate tokens, wildcard `"*"`, write scope not in read scopes, control/NUL bytes, bounds exceeded) |
| `SC-09` | Non-addressable `default_store`, `search_mode: "hybrid"` with `use_default_embedder: false`, `run_limit_ms < call_deadline_ms`, or a write-enabled store pairing `create: true` with `wal_replication_mode: "external_litestream"` |
| `SC-10` | Embedded `Adapter::register_engine[_with_policy]` conflicts with configured `stores[name]`, host `engine.config().scope_policy`, host `engine.config().sync_mode.unwrap_or_default()`, host `wal_replication_mode`, or read-only/writable handle mismatch (`AdapterError::PolicyConflict`, leaving the host engine untouched) |
| `SC-11` | `telemetry_dir` configured alongside read-only (`open_readonly`) stores or `roots`, preventing read-only MCP instances from creating telemetry sinks or colliding with a live writer (`ADR #108`) |

## Tool surface

Read-only profiles expose **7 tools**. Write-enabled profiles (at least one
store with `allow_writes: true` + writable `scope`) expose **9 tools**.

| Tool | Profile | Purpose |
| --- | --- | --- |
| `list_stores` | Read + Write | List addressable store names and readiness (never filesystem paths). |
| `use_store` | Read + Write | Set session default store. |
| `orient` | Read + Write | Report projections (keyed by `(entity_class, name)`), projection status, embedding readiness, `vector_coverage`, and bounded `read.catalog()` store kinds/counts (plus opt-in `include_schema: true` for `edge_kinds` / `property_keys`). |
| `search` | Read + Write | Lexical or hybrid search with closed filters, bounded `F3` `property_predicates` (`in`, `and`, `or`), continuations, explanations, opt-in `include_timings: true` (requires `explain: true` and `mode: "hybrid"`; surfaces `timings_ms` and `graph_frontier`), highlights, optional `collapse` bounded grouping (`grouped_v1`), optional `query_vector` provider-free hybrid search, and optional `freeze` / `frozen_context` exact evidence. |
| `fetch` | Read + Write | Logical-ref retrieval (`l:<id>`) or exact frozen-evidence resolution (`frozen_context` + `evidence_refs` / `graph_evidence_refs`). |
| `expand` | Read + Write | Bounded graph expansion with optional `frozen_context`, `include_evidence_refs`, bounded `F3` `edge_predicates`/`target_predicates`, truthful `complete` + closed `truncation_reason`, and opaque `g<epoch>-<16hex>` cursor pagination (never exposing raw `fdbgc1.` bytes). |
| `feedback` | Read + Write | Record agent relevance labels against a cached hybrid `response_id`. |
| `actuate` | Write-enabled only | Atomic strict-only `ActuationBatchV1` (`1–128` operations per batch: `PutCanonicalNode`, `PutDerivedNode`, `PutDerivedEdge`, `RegisterSourceDependency`, `TransitionLifecycle`, `PutLatestState`) with `operation_id` replay, CAS `expected_write_boundary`, and optional `decision_policy_id`. |
| `put_latest_state` | Write-enabled only | Ergonomic atomic `latest_state` checkpoint wrapper over `ActuationBatchV1` (`PutLatestState`) with optional `decision_policy_id`. |

Store-bound responses populate `state` from `read::visibility_state` (`EP-01`):
`database_id`, `generation`, `nonce`, `canonical_write_boundary`, and
`projection_cursor`.

### `0.8.37` `search` controls & intentional boundaries

- **Bounded grouping (`collapse` / `grouped_v1`):** `search` accepts optional
  closed `collapse: { collapse_by: string, max_per_group?: int (1..=100, default 1) }`.
  Grouped responses emit `grouping` (`policy_id = "grouped_v1"`, truthful
  `domain_complete` / `stop_reason` / `source_domains_complete`, explicit `null`
  for withheld internal vector/Hamming scan counts, never exposing private
  witness state) and route-qualify `explanation.trace.dropped_edge_hits` (`0`
  post-admission collector rejections under `grouped_v1`, distinct from the
  ungrouped counterfactual census). Pairing `collapse` with
  `include_superseded: true` or `include_inactive: true`, passing `null`, or
  supplying unknown keys fails closed with `invalid_request/bad_argument`.
- **Precomputed query vectors (`query_vector`):** `search` accepts optional
  closed `query_vector: { profile?: "default", embedder_name, embedder_revision,
  dimension: 384, representation?: "uncentered_normalized_f32", values: number[] }`
  for the default `fathomdb-bge-small-en-v1.5` cohort, defaulting `mode` to
  `"hybrid"` even on `use_default_embedder: false` stores without synthesizing
  an `embedder_unavailable` degradation. Non-finite values, `f64 -> f32`
  overflow, L2 norms outside `1.0 ± 1e-4`, unsupported cohorts, `mode: "text"`,
  and `continuation + query_vector` fail closed with
  `invalid_request/bad_argument` (without echoing raw vectors). `-0.0`
  canonicalizes to `+0.0` for deterministic `"fathomdb.query_vector.v1\0"`
  SHA-256 binding in `CanonicalSearch` and `GroupedState`.
- **CE controls & exact evidence helpers (SDK-only):** Requesting
  `ce_observations: true` or `ce_windows` on MCP `search` fails closed with
  `invalid_request/bad_argument` (directing callers to SDK ordinary, frozen, or
  evidence routes). Stateless `pack_evidence` / `map_ce_winner_to_evidence`
  helpers are intentionally SDK-only and have no MCP tool.

### `0.8.39` `F3` predicates, `orient` catalog, `1F` pagination & observability

- **Bounded `F3` predicates (amended `ADR #111` §4.4, `seq-457`):** `search`
  accepts optional `property_predicates` across all 6 search routes, and
  `expand` accepts optional `edge_predicates` and `target_predicates` (while
  `expand.property_predicates` remains rejected as `unknown_argument`). Inputs
  are parsed via a streaming duplicate-key-rejecting `DeserializeSeed` enforcing
  closed shapes, depth/branch/list caps, and recursive ledger byte accounting.
- **Catalog-backed `orient`:** `orient` adopts governed `read.catalog()` to
  surface bounded caller-scoped node `kinds` and `counts` (clearing `kinds` and
  `counts` from `not_in_this_release`, leaving only `["verdict"]`) and accepts
  opt-in `include_schema: bool = false` for declared `edge_kinds` and
  `property_keys`.
- **`1F` graph pagination on `expand`:** Replaces `"unspecified"` truncation
  with closed `truncation_reason` values and mints per-`(store, scope_key)`
  opaque `g<epoch>-<16hex>` handles backed by a bounded LRU (`256` per store)
  so raw `fdbgc1.` engine cursors never leave the MCP process. Pairing `as_of`
  with `cursor` fails closed.
- **Opt-in timings & zero-echo error metadata:** `search` accepts
  `include_timings: bool = false` to populate `explanation.trace.timings_ms`
  and `explanation.trace.graph_frontier` (`0 B` default delta when omitted).
  Passing `include_timings: true` requires **both** `explain: true` and
  `mode: "hybrid"` (otherwise failing closed with `invalid_request/bad_argument`
  via `ToolError::bad_argument`). On SDK-originated errors, `ToolError`
  flattens static zero-echo metadata JSON keys `detail` (`error.kind().name()`),
  `category`, `is_retryable`, and (for `WriteValidation` only) nested
  `validation: { field?, reason }`.

- **Embedded `0.8.40` additions (`ADR #116`, `ADR #118`):**
  - `actuate` supports `op: "activate_staged_source"` for single-transaction
    atomic parent-chunk cutover (`require_embedded = true` default; rejects
    JSON `null`; emits an actionable drain-first remedy on `LifecycleRefused`
    at `/operations/{i}/requireEmbedded`).
  - `search`, `fetch`, and `expand` accept opt-in bounded
    `include_properties: bool = false` (`512 B`/str, `4,096 B`/record, `32`
    keys, `properties_cut`, `0 B` default delta, `D01` nondisclosure
    preserved).
  - Per-store config and `HostedStorePolicy` accept optional
    `vector_retention: "all_revisions" | "active_only"` (requires
    `allow_writes: true`; omitted `None` preserves existing `ActiveOnly` stores
    on reopen across read-only, `roots`, and writable entries).

## Error classes

Tool errors return MCP `isError: true` using adapter-owned templates only (never
quoting record bodies, secrets, or raw SQL):

| `class` | Representative `code`s |
| --- | --- |
| `invalid_request` | `unknown_store`, `bad_store_name`, `unknown_argument`, `bad_argument`, `unsupported_ref`, `stale_handle`, `wrong_store`, `bound_exceeded`, `refs_not_in_response`, `writes_disabled`, `kind_not_allowed`, `forbidden_operation`, `scope_violation` |
| `not_found` | `not_found` (also used nondisclosingly for cross-scope read/continuation references) |
| `conflict` | `stale_write_boundary` (optional content-free `observed_write_boundary`), `operation_id_conflict`, `state_drift` (Schema 39+ partitioned frozen-context drift, surviving disjoint-kind/cross-scope writes and idle store reopen), `lifecycle_conflict` |
| `not_ready` | `opening`, `reopening`, `draining`, `embedder_not_ready`, `vector_disabled` |
| `unavailable` | `open_failed`, `database_locked`, `corrupt`, `migration_refused`, `missing_file` |
| `timeout` | `deadline`, `cancelled` |
| `busy` | `admission` (`queue_full`, `deadline`, `engine_overloaded`), `store_switch` |
| `internal` | `internal`, `panic` |

## Embedded Rust API (`fathomdb_mcp`)

- `Adapter::new(config: config::Config) -> Result<Adapter, AdapterError>`
- `Adapter::register_engine(&self, name: &str, engine: Arc<fathomdb_sdk::Engine>) -> Result<(), AdapterError>` (read-only default policy)
- `Adapter::register_engine_with_policy(&self, name: &str, engine: Arc<fathomdb_sdk::Engine>, policy: HostedStorePolicy) -> Result<(), AdapterError>` (`HostedStorePolicy` supports `with_sync_mode(SyncMode)` and `with_wal_replication_mode(WalReplicationMode)`, validating against host `engine.config().sync_mode.unwrap_or_default()`, host `wal_replication_mode` when `allow_writes: true`, and `engine.is_readonly()` under `SC-10` and `SC-11`)
- `Adapter::connection(&self) -> edge::FathomServer`
- `Adapter::shutdown(&self)` (enforces the blocking drain fence across active blocking SDK closures before closing adapter-opened stores)

## See also

- [Configuration and Behavior Reference](config.md#configuration-and-behavior-reference)
- [Guide — MCP Server](../guides/mcp-server.md)
- [Reference — Rust SDK](rust-sdk.md)
- [Reference — CLI](cli.md)
- [Reference — Errors](errors.md)
