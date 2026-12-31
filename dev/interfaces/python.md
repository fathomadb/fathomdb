---
title: Python SDK Interface (fathomdb)
date: 2026-12-31
target_release: 0.8.40
desc: Public contract of the Python fathomdb package and its Python-specific deltas over shared capability contracts for 0.8.40
blast_radius: src/rust/crates/fathomdb-py/**; src/python/fathomdb/**; src/python/tests/**
status: locked
---

# Python SDK Interface (`fathomdb`)

Authoritative contract for the Python `fathomdb` package (`src/python/fathomdb`
and the PyO3 native extension `fathomdb._fathomdb` from `src/rust/crates/fathomdb-py`)
covering all **`66` live governed operations**
([`docs/generated/sdk-operation-map.md`](../../docs/generated/sdk-operation-map.md)).

Shared operation semantics, defaults, validation rules, and error categories are
owned by [`dev/interfaces/contracts/`](README.md):
[open-config](contracts/open-config.md) ·
[write-actuate](contracts/write-actuate.md) ·
[projections](contracts/projections.md) ·
[search-filter](contracts/search-filter.md) ·
[graph-evidence](contracts/graph-evidence.md) ·
[erasure-maintenance](contracts/erasure-maintenance.md) ·
[errors](contracts/errors.md).

## 1. Packaging, default embedder & build-boundary posture

- **Built-in embedder compiled in:** Released Python wheels (`fathomdb`) are
  compiled with `default-embedder`; ordinary release CPU wheels do not enable
  `default-reranker`. CE requires an existing CE-capable compiled profile. Thus
  `Engine.open(path, use_default_embedder=True)` works out of the box without
  rebuilding; `use_default_embedder=False` (default) opens provider-free for
  lexical/graph/operational workloads.
- **No `test-hooks` in shipped wheels:** Dev-only `test-hooks` never ship in
  published `fathomdb` wheels and do not exist in consumer installations.
- **CLI & MCP optional extras:** Standalone binary wheels `fathomdb-cli` and
  `fathomdb-mcp` ship in lockstep; base `fathomdb` exposes optional extras
  `fathomdb[cli]` and `fathomdb[mcp]` while keeping zero `[project.scripts]` on
  base `fathomdb` (`AC-041`).
- **PEP 561 typing & surface parity pins:** `src/python/fathomdb/py.typed`
  ships inside both built `.whl` archives and installed packages. Public types
  are declared in `src/python/fathomdb/_fathomdb.pyi` (SHA-256 pinned in
  `src/python/tests/python_surface_additions.json`), enforced alongside
  `test_slice130_package_boundary.py`, `test_sdk_surface_parity_oracle.py`,
  `test_surface.py`, and `scripts/check-sdk-surface-parity.py`.

## 2. Python runtime & typing conventions

- **Synchronous blocking API & GIL release:** Methods are synchronous and
  release the Python GIL during Rust/SQLite/embedder/reranker work so
  multi-threaded Python callers make concurrent progress against the 8-worker
  reader pool.
- **Context manager & close:** `Engine` supports `with Engine.open(...) as db:`
  (`__enter__(self) -> "Engine"` and `__exit__` calling idempotent `close()`
  without swallowing exceptions or in-callback `close()` refusals).
  `Engine.path` exposes the opened database path string.
- **Data shapes:** Options and requests accept `TypedDict` / `@dataclass` or
  plain dicts matching `snake_case` field names; results return frozen
  `@dataclass` / typed objects or immutable tuples. Keyword-only `limit: int = 10`
  and `search_limit: int = 10` enforce `1..=100` (raising `ValueError` /
  `TypeError` or `InvalidArgumentError` on invalid bounds, never silently
  clamping).
- **Integer & cursor precision:** Python `int` has arbitrary precision; `u64`
  cursors and `i64` inline property integers cross natively as Python `int`
  (while JSON V1 wire objects carry canonical unsigned-decimal strings per
  [`wire.md`](wire.md)).
- **Open & CUDA diagnostics:**
  - `OpenReport` exposes `` `visible_cuda_devices: tuple[CudaVisibleDevice, ...]` ``
    (immutable tuple of process-visible CUDA devices).
  - Forced CUDA is an open error, never a CPU report.
  - `Engine.open(path, *, use_default_embedder=False, create_if_missing=True, migrate=False, migrate_backup_dir=None, config=None, ...)`
    accepts either an `EngineConfig` (with `scope_policy`, `sync_mode`,
    `wal_replication_mode: Literal["standard", "external_litestream"] | None = None`,
    `vector_retention: Literal["all_revisions", "active_only"] | None = None`
    [appended after `wal_replication_mode`; unknown strings raise `ValueError`;
    explicit open mismatch raises `InvalidArgumentError`],
    `physical_erasure_policy`, `query_stop_words`, pool/executor settings) or
    per-knob keyword arguments; passing conflicting values fails before open.
  - `Engine.open_readonly(path, *, use_default_embedder=False, config=None, **engine_config)` (`0.8.38`):
    opens an existing Schema `42` store read-only under a shared `<db>.rlock`
    ([`contracts/open-config.md`](contracts/open-config.md#5-cross-process-read-only-open-engineopen_readonly-0838)).
    Write-only kwargs (`create_if_missing`, `migrate`, `migrate_backup_dir`)
    are intentionally excluded and raise `TypeError`; `engine.is_readonly`
    exposes a `bool` property (`True` on read-only handles, `False` on
    read-write handles); `engine.vector_retention() -> Literal["all_revisions", "active_only"]`
    returns the store's persisted retention mode; mutation methods raise `ReadOnlyError`.
- **Namespaces & non-command members:**
  - `engine.read.*`, `engine.graph.*`, `engine.admin.configure(...)` expose the
    canonical `snake_case` governed operations. `CompactReport` includes
    `vector_chunks_compacted: int = 0`; `ActuationOperationV1` includes
    `ActivateStagedSourceActuationV1` (`type: Literal["activate_staged_source"]`,
    strict `bool` for optional `require_embedded` rejecting `None`/`int` with
    `ActuationError`, paired supersede keys emitting `field_missing`, strict
    allowed-key check). Under `collapse`, `fathomdb-py` `grouped_output.rs`
    reserves `512 B`/key on property map slots within the shared `16 MiB` phase
    envelope while keeping `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`.
  - Non-command helpers: `is_readonly`, `vector_retention()`, `status() -> EngineStatus`
    (frozen `@dataclass` returning `wal_bytes`, `wal_exists`,
    `wal_warning_threshold_bytes`, `wal_growth_warning`,
    `wal_replication_mode`, `is_readonly`; non-SQLite `lstat("-wal")` gauge that
    succeeds during active `ErasureMaintenance` and raises `ClosingError` after
    `close()`), `drain(timeout_s=...)` (seconds float in Python, vs.
    `timeout_ms` in Rust SDK/TS), `enable_telemetry`, `last_telemetry_query_id`,
    `record_feedback`, `counters`, `set_profiling`, `set_slow_threshold_ms`,
    `attach_logging_handler` (binding-owned delivery worker detached before
    native close; see [`bindings.md`](../design/bindings.md)).
  - Package-level helpers: `rerank`, `pack_context`, `encode_round_body`,
    `decode_round_body`, `context_item_from_hit`, `pack_evidence`,
    `map_ce_winner_to_evidence`, `release_models`.

## 3. Python error hierarchy (`50` shared classes + panic)

- Rooted at `EngineError(Exception)` in `src/python/fathomdb/errors.py`. All
  **`50` shared error classes** (`1` base `EngineError` + `49` concrete leaf
  subclasses, including `ReadOnlyError`, matching [`contracts/errors.md`](contracts/errors.md) and
  [`dev/design/errors.md`](../design/errors.md)) live in `fathomdb.errors`;
  package root `src/python/fathomdb/__init__.py` re-exports the `errors`
  submodule plus nine top-level error classes (`DatabaseNotFoundError`,
  `DependencyTraceError`, `EvidenceError`, `FrozenReadError`,
  `GraphExpansionError`, `MaintenanceError`, `PageError`, `ReadOnlyError`,
  `ScopeViolationError`).
- Typed attributes use `snake_case` (for example `CorruptionError.detail`,
  `EmbedderRequiredError.documentation_url`, `ScopeViolationError` /
  `FDB_SCOPE_VIOLATION`, `FrozenReadError.reason` / `field_path`,
  `VectorVerificationError.probe_ordinal` / `cause_code` / `provider_kind` /
  `provider_error`).
- Host type/value errors before FFI may raise `TypeError` or `ValueError`;
  embedded NUL bytes (`\0`) in caller strings (except `source_id`) raise
  `WriteValidationError`. Unexpected Rust FFI panics surface as PyO3
  `PanicException`.

## 4. Non-presence

- No `recover`, `restore`, `repair`, `fix`, or `rebuild` symbols anywhere in
  `fathomdb` (`recovery_denylist`).
- No raw SQL execution, no custom Python numerical embedder callback injection,
  no automatic schema migration on default `Engine.open` (opt-in only via
  `migrate=True` + explicit `migrate_backup_dir`, § 2), and no `test-hooks` symbols.

## CE observation/window delta (0.8.37)

Python ordinary/frozen search keywords and `EvidenceSearchRequestV1` gain `ce_observations=False`, `ce_windows: CeWindowOptions | None=None`. Frozen dataclasses expose typed CE receipts; absent sidecar is None. Bool-as-int is refused for integer window bounds.

The shared [CE contract](contracts/search-filter.md#6-opt-in-ce-observations-and-sampled-windows-0837) owns bounds, statuses, exact bytes, phase statistics, error semantics and qualification limits.

### CE compiled-profile availability

Ordinary release CPU wheels supply `pyo3/extension-module,default-embedder`.
If `OpenReport.reranker_compiled` is false, explicit CE observations/windows
return `model_unavailable`, no raw score/winner and zero inference work.
Development `pyproject.toml` defaults and Slice 20 qualification may explicitly
enable `default-reranker`; their source/features/digests are distinct from
shipping CPU wheels. CUDA reranking has its own profile. Runtime
`rerank_available` additionally reports cached local model readiness; options
cannot turn a feature-off artifact into a CE executor.

## Exact evidence helper delta (0.8.37 candidate)

`pack_evidence(inputs: Iterable[EvidencePackInput], options: EvidencePackOptions)`
and `map_ce_winner_to_evidence(hit, observation, sidecar, resolved)` are
synchronous standalone helpers. Five frozen dataclasses mirror the shared
`EvidencePackInput`, `EvidencePackOptions`, `EvidencePack`, `EvidencePackEntry`
and `CeEvidenceMapping` values. Emitted output byte coordinates are Python ints;
existing `SourceLocator` input dictionaries require canonical decimal strings.
Iteration stops at the51st raw slot before materializing an unbounded iterable.
The wrappers preflight bounded strings before wire copies; lone surrogates,
boolean/fractional counts and invalid decimal locators refuse
`InvalidArgumentError`. See [shared contract](contracts/graph-evidence.md#stateless-exact-evidence-packaging-0837-candidate).
Private native JSON bridges do not add an engine method or model call.

## Bounded grouping delta (0.8.37 Slice 40B)

- **Exported frozen dataclasses (`fathomdb.__all__` / `fathomdb.types`):**
  `CollapseOptions(collapse_by: str, max_per_group: int = 1)`,
  `GroupingDiagnostics`, `GroupingSourceDiagnostics`, and
  `GroupingStageDiagnostics`. No governed operation or public budget knob is
  added (`63` live canonical operations preserved).
- **Supported & refused routes:** Optional `collapse: CollapseOptions | None = None`
  is accepted on `Engine.search`, `Engine.search_frozen`,
  `Engine.search_text_only`, `Engine.search_projected_text`, and
  `EvidenceSearchRequestV1` (`Engine.search_with_evidence`). Successful grouped
  queries populate `SearchResult.grouping`; ungrouped queries keep `None`.
  Combining `collapse` with `use_graph_arm=True`, `graph.search_expand`,
  `Engine.search_expand_frozen`, `ReadView(include_superseded=True)`, or
  `ReadView(include_inactive=True)` refuses with `InvalidArgumentError`
  (preserving frozen-token authentication precedence and leaving active frozen
  contexts reusable). Standalone `graph.expand` / `graph.neighbors` preserve
  closed argument lists, and lexical routes preserve CE refusals.
- **Validation & shared 16 MiB bridge envelope:** `collapse_by` must be
  non-empty valid UTF-8 (`<= 4096` bytes, no NUL or `0x1E` RS); `max_per_group`
  must be an integer in `1..=100` (booleans, floats, and `None` refuse). The
  private JSON transport enforces a `32 KiB` pre-serde cap and a shared `16 MiB`
  pre-copy bridge phase admission check before native cloning or JSON encoding.
- **`QueryTrace.dropped_edge_hits` route qualification:** Preserves its `int`
  (`u32`) carrier. Without `collapse`, it keeps the legacy counterfactual census
  of edge-FTS candidates excluded only by a node-scoped attribute predicate. On
  successful grouped queries (`grouping.policy_id == "grouped_v1"`), it counts
  edge-FTS candidates delivered to the grouped collector and then rejected by a
  node-scoped attribute predicate: because `grouped_v1` enforces eligibility in
  SQL before delivery and has no post-admission rejection stage, its exact
  known-work count is `0` (not a counterfactual census, not an estimate of
  SQL-filtered edges, and not group/quota/cap pruning).

## Precomputed query vector delta (0.8.37 Slice 50)

- **Exported types (`fathomdb.__all__` / `fathomdb.types`):**
  `QueryVectorRepresentation = Literal["uncentered_normalized_f32"]` and frozen
  `@dataclass(frozen=True, slots=True) QueryVectorInput(embedder_name: str,
  embedder_revision: str, dimension: int, values: tuple[float, ...], profile:
  str = "default", representation: QueryVectorRepresentation =
  "uncentered_normalized_f32")`. No governed operation is added (`63` live
  canonical operations preserved).
- **Supported & excluded routes:** Optional `query_vector: QueryVectorInput |
  None = None` is accepted on `Engine.search`, `Engine.search_frozen`, and
  `EvidenceSearchRequestV1` (`Engine.search_with_evidence`), composing cleanly
  with `collapse` and provider-free opens (`use_default_embedder=False`). It is
  intentionally excluded from `Engine.search_text_only`,
  `Engine.search_projected_text`, `graph.search_expand`, and
  `Engine.search_expand_frozen`.
- **Fail-closed validation & numerical contract:** Only the supported default
  stored cohort (`profile="default"`, `"fathomdb-bge-small-en-v1.5"`,
  `"5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"`, `dimension=384`) is admitted.
  The wrapper and private `64 KiB` JSON bridge reject non-`QueryVectorInput`
  values, unknown fields, booleans, non-sequence `values`, `NaN`/`±Inf`,
  `float -> f32` overflow, zero norm, and `float64` L2 norm outside
  `1.0 ± 1e-4` with `InvalidArgumentError`. `-0.0` is canonicalized to `+0.0`;
  FathomDB never silently renormalizes or subtracts `mean_vec` at the input
  boundary. Empty `query` text still raises `WriteValidationError`; corrupt
  stored `_fathomdb_embedder_profiles` metadata raises `StorageError`.
- **Error precedence & authentication:** `Engine.search_frozen` authenticates
  and validates `FrozenReadContextV1` (`FrozenReadError`) BEFORE validating
  options or `query_vector`. `Engine.search_with_evidence` checks
  `schema_version != 1` (`EvidenceError`, reason `"unsupported_schema_version"`)
  and authenticates/validates `context` (mapping non-`ClosingError` failures to
  `EvidenceError`, reason `"evidence_unavailable"`) BEFORE validating options or
  `query_vector`. Raw-SQL mutations of `_fathomdb_embedder_profiles` invalidate
  prior frozen contexts and `EvidenceRefV1` tokens.
- **Compatibility metadata, not provenance:** Profile identity fields select and
  check compatibility with the stored profile; they do not cryptographically
  prove how an external vector was computed, and provider-free queries never
  mutate stored profiles or projection backlog state.

## Low-latency observability, error ergonomics & SDK polish delta (0.8.39)

[`ADR-0.8.39 #110`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md)
(`seq-456`) advances the shared live governed operation census (`64 -> 65`) with
`Engine.metrics_snapshot() -> MetricsSnapshot` and keeps the `50` shared error
classes unchanged:

- **Pull-first observability & 7-field `CounterSnapshot` parity:**
  `Engine.counters()` returns all `7` fields including
  `errors_by_code: dict[str, int]` (omitting zero-count codes), matching Rust
  and TypeScript. `Engine.status()` stays SQLite-lock-free (`lstat("-wal")`
  only); `Engine.metrics_snapshot()` composes `status()` with lock-free
  counters, 24-bucket `HistogramSnapshot` distributions (`buckets: tuple[int, ...]`
  on the frozen `fathomdb.types.HistogramSnapshot` wrapper vs `list[int]` on the
  raw `_fathomdb.HistogramSnapshot` native binding, length `24`) with pure-Python
  method `HistogramSnapshot.percentile_upper_us(p: float) -> int | None`
  (`p` in `0.0..=1.0`, returning `None` on empty/malformed histograms or
  `bool`/out-of-range/non-finite `p`, and `max(max_us, 134_217_728)` on overflow
  bucket `23`), `D01`-redacted storage/projection/erasure gauges, and cached
  model/GPU/`tegra-pool` gauges.
- **Opt-in `QueryTrace.timings_ms` & `graph_frontier`:** `QueryTrace` exposes
  `timings_ms: QueryTimings | None` and `graph_frontier: GraphFrontierStats | None`
  strictly when explained/profiled/sampled (preserving wrapper compatibility
  with older mock traces).
- **Bounded push delivery:** `attach_logging_handler` keeps `sync_channel(4096)`
  - `IN_LOGGER` re-entry refusal while incrementing the engine-wide
  `dropped_events` atomic counter on `TrySendError::Full`.
- **Programmatic error classification & static zero-echo `WriteValidationError`:**
  `fathomdb.errors` and `fathomdb` export `ErrorCategory(str, Enum)`
  (`TRANSIENT`, `CALLER`, `CAPACITY`, `FATAL`); `EngineError.category` and
  `EngineError.is_retryable()` implement the locked `50`-class defaults plus
  `FrozenReadError`, `MaintenanceError`, and `ErasureIncompleteError`
  instance refinements ([`contracts/errors.md`](contracts/errors.md#3-programmatic-error-classification--zero-echo-writevalidationerror-0839-adr-110)).
  Every native and PyO3 `WriteValidationError` carries static `.field: str | None`
  and `.reason: str` with zero caller-value echo.
- **SDK polish:** Ships 0-byte PEP 561 `fathomdb/py.typed` inside built wheels
  and installed packages, plus `Engine.__enter__` / `__exit__` matching
  `ErasureMaintenance` with Python 3.10 forward-reference typing (`"Engine"`).

## Governed `read.catalog()` & `F3` `PropertyPredicate` delta (0.8.39)

[`ADR-0.8.39 #112`](../adr/ADR-0.8.39-governed-read-catalog.md) and
[`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
(`seq-456`) advance the shared live governed operation census (`65 -> 66`) while
keeping the `50` shared error classes unchanged:

- **Single-spelling `read.catalog(engine: Engine) -> CatalogV1`:** Synchronous,
  GIL-releasing governed store-introspection read executing on one `DEFERRED`
  reader transaction (`open_readonly`-compatible;
  [`contracts/search-filter.md`](contracts/search-filter.md#10-governed-readcatalog-store-introspection-0839)).
  Exports frozen dataclasses `CatalogV1`, `CatalogBoundsV1`,
  `CatalogKindCountV1`, `CatalogPropertyKeyV1`, `CatalogCollectionEntryV1`,
  `CatalogProjectionEntryV1`, `CatalogEmbedderSummaryV1`, and
  `CatalogNamespaceCountsV1` from `fathomdb` and `fathomdb.types` (`.pyi` stub
  additions tracked via `slice40_s40_catalog_and_f3_deltas` in
  `src/python/tests/python_surface_additions.json`).
- **`F3` `PropertyPredicate` dataclasses (`0` new verbs):** Retains existing
  `PropertyPredicate(key, op, value)` for scalar comparisons and adds frozen
  dataclasses `PropertyInPredicate(key, values, op="in")`,
  `PropertyAndGroup(predicates, op="and")`, `PropertyOrGroup(predicates, op="or")`,
  plus union alias `PropertyPredicateExpr` re-exported from `fathomdb` and
  `fathomdb.types`. Accepted across `SearchFilter`, `fathomdb.filter.Property`,
  `read.list`, `read.canonical_page`, and `graph.expand`; homogeneity validation
  explicitly guards `isinstance(v, bool)` so `bool` cannot masquerade as `int`
  inside `in` lists ([`contracts/search-filter.md`](contracts/search-filter.md#9-f3-expanded-propertypredicate-in--bounded-andor-0839)).

## Graph neighbor pagination & truncation truthfulness delta (0.8.39)

[`ADR-0.8.39 #113`](../adr/ADR-0.8.39-graph-neighbor-pagination-and-truthfulness.md)
(`seq-456`) updates `graph.neighbors`, `graph.expand`, and `SearchExpandResult`
in place (`+0` governed operations; `66` shared ops unchanged) and exports
`GraphNeighborsPageV1` and `GraphTruncationReasonV1` from `fathomdb` and
`fathomdb.types` (tracked via `slice50_graph_pagination_deltas` in
`src/python/tests/test_slice130_package_boundary.py` and
`src/python/tests/python_surface_additions.json`):

- **`graph.neighbors(engine, logical_id, depth, direction="both", *, view=None, limit=None, cursor=None) -> GraphNeighborsPageV1`:**
  Returns frozen dataclass `GraphNeighborsPageV1(nodes: tuple[NodeRecord, ...], complete: bool, truncation_reason: GraphTruncationReasonV1 | None = None, next_cursor: str | None = None, schema_version: int = 1)`
  while releasing the GIL in `fathomdb-py`. Rejects `bool`/non-int/`< 1`/`> 250`
  `limit` with `InvalidArgumentError`, empty/non-str `cursor` with
  `PageError(cursor_malformed)`, and `len(cursor.encode("utf-8")) > 2_048` with
  `PageError(cursor_too_large)` ([`contracts/graph-evidence.md`](contracts/graph-evidence.md)).
- **`graph.expand` & `SearchExpandResult`:** `GraphExpandRequestV1` adds
  optional `cursor: str | None = None`; `GraphExpandResultV1` validates root
  `schemaVersion == 2` (nested sub-objects remain `1`) and surfaces truthful
  `complete`, `truncation_reason`, and `next_cursor`; `SearchExpandResult` adds
  `complete: bool = True` and `truncation_reason: GraphTruncationReasonV1 | None = None`
  across both `graph.search_expand` and `Engine.search_expand_frozen`.
