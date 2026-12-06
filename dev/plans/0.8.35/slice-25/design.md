# Slice 25 Design — `sdk.fixture.v2`, `sdk.driver.v2`, and `BT-R13` Isolation

## 1. `sdk.fixture.v2` Schema (Aligned to `dev/interfaces/contracts/`)

Backwards-compatible extension of `sdk.fixture.v1` (`sdk.fixture.v1` remains unchanged for all existing tests):

- `schema_version`: `"sdk.fixture.v2"`
- `scope_policy` (optional, default `"unscoped"`): `"unscoped"` or `{"scoped": "<scope_str>"}` (bound at `Engine.open` time per `open-config.md:62-66`; never per-row `scope` on `PreparedWrite::Node` or `PreparedWrite::Edge`). Plans/fixtures that include MCP `engine.actuate` use `scope_policy: {"scoped": "bench"}` across **all** arms (`BT-R06`).
- `corpus`: list of `{id, body, kind?: str = "doc", source_id?: str, properties?: {...}, valid_from?: int, valid_until?: int, deleted?: bool, provenance?: bool | {...}}`.
  - `valid_until < valid_from` is rejected (`write-actuate.md:65`).
  - When `deleted: true`, `_prepare_repetition` calls `engine.transition(id, "deleted")` after ingest so `engine.purge` has pre-deleted targets.
  - When `provenance` is set (or `provenance_mode: true` at top level for evidence-capable fixtures), `_prepare_repetition` ingests via `ProvenancedNode` / `ProvenancedEdge` (`write-actuate.md:47`) with deterministic `artifact_revision_id`, `source_version_id`, `source_revision_id`, `canonical_source_hash`, and `locator` so `_fathomdb_artifact_revisions`, `_fathomdb_source_links`, and `canonical_source` are populated for both SDK and MCP evidence resolution.
- `edges` (optional): list of `{kind: str, from: str, to: str, source_id: str, properties?: {...}, t_valid?: int, t_invalid?: int, provenance?: bool | {...}}` (matching `PreparedWrite::Edge` / `ProvenancedEdge` in `write-actuate.md:46-47`).
- `projections` (optional): list of `{entity_class: "node" | "edge", name: str, roles: list["filterable" | "searchable" | "vector"], source?: list[str], vector_kinds?: list[str]}` (matching `ProjectionSpec` in `projections.md:22-35`; no implicit `"scope"` projection).
- `queries`: list of `{id, text, seed_id?, op_payload?: {...}}` where `id` matches `/^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/` across all 4 drivers, and `op_payload` carries operation-specific inputs (`writes`, `write_options`, `actuation`, `source_id`, `logical_id`, `read_context`, `graph_expand`, `search_with_evidence`, `resolve_refs`, `depth`).
- `gold`: `{query_id: list[str]}` or `{query_id: {"ids": list[str], "receipt": dict[str, Any]}}`.
- `oracle_mode` (optional, default `"ids"`): `"ids"` (corpus ID subset check in `_write_retrieval_evidence`) or `"receipt"` (canonicalized deterministic receipt assertions for mutating ops, `engine.open`, `engine.freeze_read_context`, and `resolve_*` evidence checks).
- **Neutral `u64` / `i64` JSON encoding:** Fixture JSON encodes `u64` fields (`max_work_units`, `expected_write_boundary`, `as_of_write_cursor`, `offset`, `len`) as JSON integers (within `[0, 2^53 - 1]`) or canonical decimal strings (`"^[0-9]+$"`). Each driver converts to its native binding type (`str` in Python/TS for `GraphExpandRequestV1.max_work_units` / `expected_write_boundary`; `u64` in Rust and MCP `ActuateArgs.expected_write_boundary`). `TraceOptions.max_work_units` remains integer `1..=101`, and inline `properties` integers stay within `±(2^53 - 1)`.

## 2. `BT-R13` State & Process Isolation

1. **Explicit WAL checkpoint before DB cloning:** After `engine.close()` in `_prepare_repetition()`, run `PRAGMA wal_checkpoint(TRUNCATE);` via `sqlite3` and assert `-wal`/`-shm` sidecars are empty/absent before hashing `prepared.database_path` and cloning per-sample DB copies.
2. **Per-sample & per-warmup isolated DB copies:** For mutating ops (`engine.write`, `engine.write_with_options`, `engine.actuate`, `engine.erase_source`, `engine.purge`) and `engine.open`:
   - `query_database_paths: dict[str, str]` maps each `query_id` to its own clean cloned DB file.
   - `warmup_database_paths: dict[str, list[str]]` maps each `query_id` to a list of clean cloned DB files (one per warmup iteration) when `warmup_per_query > 0`, preventing warmup-to-warmup mutation leaks. For `cache_state == "cold"`, `warmup_per_query == 0` is enforced (`BT-R13`).
3. **`engine.open` cold vs warm singleton isolation:**
   - When `cache_state == "cold"` (or `use_default_embedder == true` on `engine.open`), `_run_cell_repetition` spawns a **fresh driver subprocess per sample** (1 query per process, `warmup_per_query == 0`), isolating per-sample `request.json`/`response.json` under `rep_root/samples/<query_id>/`, merging `samples`, and taking `max(driver_peak_rss_bytes)` across subprocesses so process-level embedder/reranker singletons are uninitialized.
   - When `cache_state == "warm"`, `per_query_open: true` runs inside `run-repetition` on isolated `query_database_paths[query_id]`, timing `Engine.open(...)` and calling `close()` outside the timer.
4. **Post-timing `engine.purge` verification:** Because `engine.purge` returns `None`/`()`, drivers verify `read.get(logical_id, include_inactive=True) is None` **outside the timer** on the mutated DB copy and emit `{"purged": true, "logical_id": logical_id}` in `sample["receipt"]`.

## 3. `sdk.driver.v2` Protocol, Receipt Canonicalization & Runner Updates

- **Strict `v1` preservation:** Requests with `"schema_version": "sdk.driver.v1"` echo `"sdk.driver.v1"` (including `capabilities`), reject `v2`-only fields (`scope_policy`, `query_database_paths`, `warmup_database_paths`, `per_query_open`, `seed_id`, `op_payload`), and emit `{"query_id", "elapsed_ns", "ids"}` samples. `sdk_benchmark.py` sends `"sdk.driver.v2"` only for `sdk.fixture.v2` or `v2` options, and updates `_invoke_driver()` / `_begin_cell()` to accept `"sdk.driver.v2"` responses when `"sdk.driver.v2"` was requested.
- **`sdk.driver.v2` request & sample shape:**
  - Request adds optional `scope_policy` (`"unscoped"` | `{"scoped": "<scope_str>"}`), `query_database_paths`, `warmup_database_paths`, `per_query_open`, and per-query `seed_id` / `op_payload`. Python/TS/Rust drivers bind `scope_policy` at `Engine.open(...)`; MCP passes `scope` to `_store_config(...)`.
  - Sample emits `{"query_id": str, "elapsed_ns": int, "ids": list[str], "receipt"?: dict[str, Any]}`. In `"receipt"` mode, `sample["ids"]` stays `[]` so `_aggregate` uniqueness checks do not conflict with multi-chunk evidence resolution.
- **Deterministic receipt canonicalization per op (stripping DB-local HMACs/nonces):**
  - `engine.freeze_read_context`: `{"schema_version": 1, "view": ..., "eligibility": ..., "token_prefix": "fdbfr1."}` (strips `token` HMAC).
  - `engine.write` / `engine.write_with_options`: `{"row_count": len(row_cursors), "dangling_edge_endpoints": int, "has_cursor": cursor > 0}` (derived solely from `WriteReceipt` fields; strips DB-local cursors).
  - `engine.actuate`: `{"outcome": str, "affected_revision_count": int}` (strips `operation_id`, `request_sha256`, `projection_generation_id`, `pending_projection_write_cursors`).
  - `engine.erase_source`: `{"nodes_excised": int, "edges_excised": int}`.
  - `engine.purge`: `{"purged": true, "logical_id": str}`.
  - `engine.open`: `{"opened": true}`.
- **Outside-timer `FrozenReadContextV1` / `fdbev1.` / `fdbgev1.` setup:**
  - `search_frozen` / `search_expand_frozen`: mint `FrozenReadContextV1` outside the timer on the repetition DB.
  - `resolve_evidence` / `resolve_evidence_many`: run `search_with_evidence` outside the timer; fail with structured `invalid_fixture` if 0 evidence refs are produced.
  - `resolve_graph_evidence`: run `graph.expand(..., include_evidence=True)` outside the timer; fail with structured `invalid_fixture` if 0 graph evidence refs are produced.
  - Canonical `resolve_*` receipt emits sorted `[(artifact_revision_id, source_id)]` pairs (so MCP `FetchOutput` without `logical_id` matches Python/TS/Rust).
- **Runner, registry & driver parity:**
  - `sdk_benchmark.py`: update `load_plan()` for `v2` op arguments/setups while keeping `op_payload`, `query_database_paths`, and `warmup_database_paths` strictly **outside** `_safe_arguments()` / `record.json` (`BT-R05`); update `_aggregate()` / `_write_retrieval_evidence()` for `oracle_mode == "receipt"` while still emitting `evidence_sha256` on `family == "retrieval"` cases (`sdk_scoreboard.py:340-344`).
  - `sdk_registry.py`: support `sdk.driver.v1` and `sdk.driver.v2` in op metadata (`supported_input_schemas` / `input_schema`).
  - All 4 drivers: align `query.id` regex, `warmup_per_query <= 1000`, `timeout_ms > 0`, `depth in 0..=3` for `expand` / `search_expand*`, and `useDefaultEmbedder` forwarding across all hybrid-capable ops in `typescript_driver.mjs`.

## 4. `mcp_driver.py` Parity (`fathomdb-mcp` & `BT-R12`)

- **Unsupported ops (`BT-R12` / `AC32-MCP-SAFETY-09`):** `MCP_UNSUPPORTED_OPERATIONS` includes `engine.write`, `engine.write_with_options`, `engine.erase_source`, `engine.purge`, `engine.backup`, `engine.compact`, `engine.open`, `engine.freeze_read_context`, `engine.search_projected_text`, `graph.search_expand`, and `engine.search_expand_frozen`.
- **`_store_config()` hybrid & scope:** Preserve 2-arg `_store_config(db_path, tool)` compatibility keyed on MCP `tool` name (`"search"`, `"actuate"`, `"put_latest_state"`, etc.) for `test_sdk_benchmark_v2.py` while accepting optional `*, use_default_embedder: bool = False, scope: str | None = None` to set `"search_mode": "hybrid"` and `"use_default_embedder": true` when requested and `"scope": scope` (default `"bench"` for `"actuate"` or scoped fixtures).
- **`actuate` & per-DB subprocess (`max_open_stores == 1`):** Translate `op_payload["actuation"]` to flat MCP `{"op": ..., ...}` (rejecting nested `"scope"` per `AC32-MCP-SAFETY-04`), synthesize `valid_caller_identity` unique `operation_id` per warmup/timed call (`AC32-MCP-SAFETY-02`), and spawn a fresh `fathomdb-mcp` stdio process per isolated DB path in `query_database_paths` / `warmup_database_paths`.
- **Strict `ExpandArgs` & runtime parity:** Reject unsupported `edge_predicates` / `target_predicates` / `as_of_write_cursor` and `limit > 50` with `blocked / unsupported_operation` (no silent filter dropping per `BT-R12`); enforce `sdk == "mcp"`, non-empty `expected_native_sha256`, `timeout_ms` deadline + child reaping, and typed `error.kind` mapping on `isError`.
