# Slice 25 Plan — `SDK-DRIVER-PARITY`

**Goal:** Extend `experiments/sdk_benchmark.py` and all four benchmark drivers (`python_driver.py`, `typescript_driver.mjs`, `experiments/sdk_drivers/rust`, `mcp_driver.py`) from the 5-op `sdk.fixture.v1` / `sdk.driver.v1` baseline to full 20-op parity (`sdk.fixture.v2` / `sdk.driver.v2`) with `BT-R13` per-op isolated state for mutating ops and outside-timer `FrozenReadContextV1` / `fdbev1.` / `fdbgev1.` token setup, unblocking Slice 30 Track 4.

## Scope (20 Measured Ops in `sdk_registry._MEASURE`)

- **Existing 5 baseline ops (preserved with `v1` compatibility):**
  - `engine.search_text_only`, `engine.search_projected_text`, `engine.search`, `read.get`, `graph.neighbors`
- **6 Mutating & Lifecycle ops:**
  - `engine.open`, `engine.write`, `engine.write_with_options`, `engine.actuate`, `engine.erase_source`, `engine.purge`
- **7 Frozen-Context & Evidence ops:**
  - `engine.freeze_read_context`, `engine.search_frozen`, `engine.search_expand_frozen`, `engine.search_with_evidence`, `engine.resolve_evidence`, `engine.resolve_evidence_many`, `engine.resolve_graph_evidence`
- **2 Graph Expand ops:**
  - `graph.expand`, `graph.search_expand`

## Workstreams

1. **WS-1 — `sdk.fixture.v2` & `sdk_benchmark.py` / `sdk_registry.py` (`BT-R13` Isolation + Receipt Oracles):**
   - Support `sdk.fixture.v2` (`scope_policy`, `corpus` with `kind`/`source_id`/`properties`/`valid_from`/`valid_until`/`deleted`, `PreparedWrite::Edge`-aligned `edges`, `ProjectionSpec`-aligned `projections`, structured `op_payload`, neutral `u64`/`i64` JSON encoding, and `"oracle_mode": "ids" | "receipt"`).
   - Implement `PRAGMA wal_checkpoint(TRUNCATE)` + `-wal`/`-shm` verification before cloning per-sample `query_database_paths` and per-iteration `warmup_database_paths: dict[str, list[str]]` for mutating ops and `engine.open`, plus fresh-subprocess-per-sample for cold `engine.open`.
   - Update `load_plan()`, `_aggregate()`, `_write_retrieval_evidence()`, and `sdk_registry.py` for receipt canonicalization and `sdk.driver.v2` while keeping `op_payload`/DB paths out of `_safe_arguments()` (`BT-R05`) and preserving `sdk.fixture.v1`/`sdk.driver.v1`.
2. **WS-2 — Python Driver (`experiments/sdk_drivers/python_driver.py`):**
   - Support both `sdk.driver.v1` and `sdk.driver.v2`, implement all 20 ops, and mint `FrozenReadContextV1` / `fdbev1.` / `fdbgev1.` tokens outside the timer on the repetition DB.
3. **WS-3 — TypeScript Driver (`experiments/sdk_drivers/typescript_driver.mjs`):**
   - Support both `sdk.driver.v1` and `sdk.driver.v2`, implement all 20 ops (matching TS `camelCase` structs and canonical decimal-string `u64` fields), and mint frozen/evidence tokens outside the timer.
4. **WS-4 — Rust Driver (`experiments/sdk_drivers/rust/`):**
   - Support both `sdk.driver.v1` and `sdk.driver.v2`, implement all 20 ops, and mint frozen/evidence tokens outside the timer.
5. **WS-5 — MCP Driver (`experiments/sdk_drivers/mcp_driver.py`), Integration Tests & Docs:**
   - Support `sdk.driver.v2` on `mcp_driver.py`, keep `AC32-MCP-SAFETY-09` & SDK-only ops (`engine.open`, `engine.freeze_read_context`, `engine.search_projected_text`, `graph.search_expand`, `engine.search_expand_frozen`) explicitly in `MCP_UNSUPPORTED_OPERATIONS` without substituting multi-tool sequences (`BT-R12`).
   - Support `engine.actuate` with aligned `ScopePolicy` (`"scope": "bench"`), flat MCP `ActuateOpSchema` translation, unique `valid_caller_identity` `operation_id`s (`AC32-MCP-SAFETY-02`), and per-isolated-DB `fathomdb-mcp` subprocesses (`max_open_stores == 1`), plus hybrid `search_mode` / `use_default_embedder`, strict `ExpandArgs` validation, session-local `search(freeze=true)` / `expand(include_evidence_refs=true)` setup, canonical `FetchOutput` normalization, and timeout/error parity.
   - Wire new Slice 25 tests into `scripts/agent-test.sh` and update `docs/generated/contributor-map.md` via `python3 scripts/generate-public-docs.py --write`.

## Acceptance Criteria

1. `sdk_benchmark.py` runs `sdk.fixture.v1` (unchanged) and `sdk.fixture.v2` (`sdk.driver.v2`) end-to-end.
2. Mutating ops (`write`, `write_with_options`, `actuate`, `erase_source`, `purge`) never share mutated DB state across timed samples (`BT-R13`), verified by an automated cross-sample isolation test.
3. `python_driver.py`, `typescript_driver.mjs`, and `experiments/sdk_drivers/rust` each report all 20 ops in `capabilities` and pass real-DB tests across all op families (including frozen-context & evidence ops).
4. `mcp_driver.py` passes `sdk.driver.v2` tests for all supported MCP ops (including `actuate` and session-local frozen/evidence flows) and rejects unsupported ops cleanly.
5. `scripts/agent-lint.sh`, `scripts/agent-typecheck.sh`, `cargo test` (`experiments/sdk_drivers/rust`), and `pytest` (`tests/experiments/`) pass, and Carbon adversarial review returns `VERDICT: APPROVE`.
