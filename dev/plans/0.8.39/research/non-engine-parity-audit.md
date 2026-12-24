---
title: "FathomDB 0.8.39 — Non-Engine Parity Audit (Slices 60-74)"
status: COMPLETE
release: 0.8.39
ledger_authority: seq-457
date: 2026-12-23
---

# Non-Engine Parity Audit — FathomDB `0.8.39` (`seq-457`, Slices `60–74`)

**Target inspected (read-only):** `/mnt/data/worktrees/fathomdb-0.8.39` (`dev/0.8.39`, `HEAD f6a8ecad6`, post-Slice `30` `dfa54ea1c`).
**Key headline:** **Zero** governed-surface pin updates are required across all of Slices `60–74` (`governed-operation-parity.json` = `66`, `governed-surface-allowlist.json` = `110`, `scripts/governed-surface-pin.json` = `110`, `core` = `5`, `recovery_denylist` = `5`, `runtime_controls` = `2`, `ErrorKind::ALL` = `50` remain unchanged after Slices `30`–`50`).

---

## 1. Component-by-Component Gap Matrix

### A. `fathomdb-inspector` (`src/inspector/`)

| Feature / Surface | Already Covered by Slices `30–53` | Remaining Gap (Exact Anchors) | Pin / Contract / ADR Impact |
| --- | --- | --- | --- |
| `read.catalog()` (`ADR #112`) | None; Inspector uses its own `catalog_scoped` (`src/inspector/src/storage.rs:979-1200+`) | Deliberate difference: Inspector needs `scopes` map and `--no-show-inactive`/`--show-erased`/`--show-payloads` policy flags omitted by SDK `read.catalog()`. Verify `storage.rs:1026,1334` (`erasure_pending_redaction` vs `excise_source_audit`/`excise_record_audit`) against `tests/integration/{disclosure,scope}.rs` and document distinction explicitly. | `+0` pin |
| `metrics_snapshot()` (`ADR #110`) | None | **GAP:** No `"metrics"` op in `src/inspector/src/server.rs:467-470`, no `Request::Metrics` in `src/inspector/src/worker.rs:22-127`, no UI telemetry panel in `src/inspector/assets/app.js`. | `+0` pin; `build.rs` digest auto-updates |
| `QueryTrace.timings_ms` & `graph_frontier` (`ADR #110`) | None | **GAP:** `src/inspector/src/vector.rs:133` (`serving()` `query_context`) omits `trace.timings_ms` and `trace.graph_frontier`. | `+0` pin |
| `WriteValidation { field, reason }` (`ADR #110`) | Slice `30` updated `src/inspector/src/lexical.rs:190` to `EngineError::WriteValidation { .. } => "invalid_range"` | **Minor GAP:** Drops static `(field, reason)` context (zero echo). Can optionally surface static `field`/`reason` detail. | `+0` pin |
| `F3` `PropertyPredicate` (`in`, bounded `and`/`or`, `ADR #111`) | Slice `53` only reads a DB seeded with `F3` attrs | **GAP:** `LexicalFilter` (`lexical.rs:154-161`) only supports equality `attributes`; `serving()` (`vector.rs:118-122`) hardcodes `SearchFilter::default()`; `graph_serving_as_of()` (`graph.rs:961-985`) exposes zero `edge_predicates` / `target_predicates`. | `+0` pin |
| `1F` graph pagination (`ADR #113`) | Slice `50` makes `query_context.complete` (`graph.rs:1098`) truthfully `false` | **GAP:** `Request::GraphServing` (`worker.rs:62-71`) and `graph_serving_as_of` (`graph.rs:920-1103`) hardcode `result_limit: 50`, `max_work_units: 1000`, accept no `cursor`, and omit `truncation_reason` and `next_cursor`. | `+0` pin |
| CI browser coverage | `ci.yml:1293,1329` runs `inspector-browser-smoke` | **GAP:** Extend `inspector-browser-smoke` with browser tests for graph pagination, `F3` predicates, `metrics` op, and `timings_ms`. | `+0` pin |

### B. `fathomdb-mcp` (`src/rust/crates/fathomdb-mcp/`) & `src/python-mcp/`

| Feature / Surface | Already Covered by Slices `30–53` | Remaining Gap (Exact Anchors) | Pin / Contract / ADR Impact |
| --- | --- | --- | --- |
| `read.catalog()` (`ADR #112`) | Slice `40` adopts `read::catalog` in `orient` (`tools.rs:675-833`, `output.rs:335-348`), populating `kinds`/`counts` and shrinking `not_in_this_release` to `["verdict"]` | Compact `orient` design already ships in Slice `40`. Do not add an 8th read tool (`7`/`9` tool count is locked across `field_census.rs`, `protocol.rs`, `lifecycle.rs`, `slice57_real_world_e2e.rs`, `mcp_write_safety.rs`, `mcp-stdio-smoke.py`). | `+0` pin |
| `F3` `PropertyPredicate` (`ADR #111` §4.4) | `slice-40/plan.md` & `ADR #111:71` initially rejected `property_predicates` as `unknown_argument` | **MAJOR GAP (`seq-457` LOCKED):** Amend `ADR #111` §4.4 to expose bounded closed `F3` predicates on `SearchArgs.property_predicates` (`tools.rs:206-269`, wired into `CanonicalSearch`, `search_filter()`, `ledger::canonical_search_owned_bytes()`, continuation hash) and `ExpandArgs.{edge_predicates, target_predicates}` (`tools.rs:315-345`, `3037-3048`), with fail-closed `collapse` ceiling handling (`16,384 B` / `49,152 B`). | Amend `ADR #111` §4.4; update `dev/interfaces/mcp-tools.md`; `+0` pin |
| `1F` graph pagination (`ADR #113`) | Covered in Slice `50` (`GraphCursorEntry` LRU, `ExpandArgs.cursor`, `ExpandOutput.{truncation_reason, next_cursor}`) | Covered in Slice `50`. | `+0` pin |
| `QueryTrace.timings_ms` & `graph_frontier` (`ADR #110`) | None | **GAP:** `TraceOut` (`output.rs:411-425`), `trace_out()` (`tools.rs:909-926`), and `grouped.rs:1157` omit opt-in `timings_ms` and `graph_frontier` (`skip_serializing_if = "Option::is_none"` -> `0 B` when `explain` off). | `+0` pin; update `field_census.rs` & `mcp-tools.md` |
| `Error::category()` / `is_retryable()` / static `WriteValidation` (`ADR #110`) | `error.rs:504` maps `WriteValidation` to generic `bad_argument` | **GAP:** `ToolError::from_sdk()` (`error.rs:500-544`) does not surface static `WriteValidation` `(field, reason)` (or `category`/`is_retryable`). Guard `hints_off_baseline.jsonl` & `field_census.rs:56-58`. | `+0` pin; update `field_census.rs`, `mcp.md`, `mcp-tools.md` |
| Lockstep wheel (`src/python-mcp/`) | Thin maturin bin wrapper (`features = ["default-embedder"]`) | Inherits `fathomdb-mcp` automatically; keep version at `0.8.38` until Slice `80`. | `+0` pin |

### C. SDKs & Bindings (`fathomdb`, `fathomdb-sdk`, `fathomdb-py`/`src/python`, `fathomdb-napi`/`src/ts`)

Slices `30`, `40`, and `50` already deliver 1:1 Rust/Python/TypeScript coverage for `metrics_snapshot`, `status`, `errors_by_code`, `QueryTrace.timings_ms`, `GraphFrontierStats`, `ErrorCategory`/`is_retryable`, static zero-echo `WriteValidationError`, `py.typed`, Python context manager, TS `Symbol.asyncDispose` + `drain()`, `read.catalog()`, `F3` predicates, and `1F` graph pagination.

Remaining micro-gaps:

1. **`HistogramSnapshot.percentile_upper_us(p)` missing in Python & TS** (present in Rust `telemetry.rs:89`; pure-language helper over the 24 `buckets` with zero `_fathomdb.pyi` churn).
2. **Single-source `EngineError::category_label()` / `is_retryable()` in `fathomdb-engine/src/errors.rs`** so `fathomdb-sdk` and `fathomdb-cli` share one classification table without duplicating the 41-variant match or adding a `fathomdb-sdk` dependency to `fathomdb-cli`.
3. **Slice `30` non-blocking test tightenings (`slice-30/status.md:45-46`):** TS drop-on-full determinism (`src/ts/tests/slice30-observability.test.ts:403-422`) and Python `done = threading.Event()` (`src/python/tests/test_slice30_observability.py:193`).

### D. `fathomdb-cli` (`src/rust/crates/fathomdb-cli/`) & `src/python-cli/`

| Feature / Surface | Already Covered by Slices `30–53` | Remaining Gap (Exact Anchors) | Pin / Contract / ADR Impact |
| --- | --- | --- | --- |
| `doctor catalog [--json] <db_path>` | None (`21` doctor verbs in `args.rs:176-251`) | **GAP (`seq-457` approved):** Add `DoctorCommand::Catalog(SimpleDoctorArgs)` via `Engine::open_readonly` -> `e.read_catalog()` (`verb: "catalog"`, `D01`-clean, exit `0 / 70 / 71`). Update `lib.rs:11` (`21 -> 23`) & `dev/interfaces/cli.md` (`9 -> 11` live RO verbs). | Amend `ADR-0.6.0-cli-scope.md`; update `dev/interfaces/cli.md`; `+0` pin |
| `doctor metrics [--json] <db_path>` | None (`doctor status` stays strictly SQLite-lock-free) | **GAP (`seq-457` approved):** Add `DoctorCommand::Metrics(SimpleDoctorArgs)` via `Engine::open_readonly` -> `e.metrics_snapshot()` (`verb: "metrics"`, exit `0 / 70 / 71`). Explicitly document cold-open in-process counter semantics vs live storage/freelist/lag/erasure/device gauges. | Amend `ADR-0.6.0-cli-scope.md`; update `dev/interfaces/cli.md`; `+0` pin |
| Structured error ergonomics (`category`, `is_retryable`, static `field`/`reason`) | `output.rs:295` maps `WriteValidation` to `"WriteValidationError"` | **GAP (`seq-457` approved):** `emit_engine_error_with_outcome` (`output.rs:150-163`) and `engine_open_error_json` (`output.rs:211-277`) lack additive `category`, `is_retryable`, and static `WriteValidation` `field`/`reason` keys. Preserve legacy `"code"` strings (`"FDB_DEPENDENCY_TRACE"`, `"FDB_DATA_PLANE_INTEGRITY"`) and exit classes `0/64/65/66/70/71`. | Update `dev/interfaces/cli.md`; `+0` pin |
| Lockstep wheel (`src/python-cli/`) | Thin maturin bin wrapper (no `default-embedder`) | Inherits `fathomdb-cli` automatically; keep version at `0.8.38` until Slice `80`. | `+0` pin |

### E. Other Non-Engine Components

- **`scripts/release/smoke/`:** `registry-python.py`, `registry-node.mjs`, `installed-graph-evidence.mts`, `mcp-stdio-smoke.py`, and `smoke-crates-cli.sh` all lag `registry-sdk.rs` on `0.8.39` features.
- **`dev/design/cross-cutting-change-checklist.md`:** Stale pre-`0.8.38` counts at lines `:84,86,93,102-104,109-110,112,137,139`.
- **`fathomdb-tc5-benchmark/` & `experiments/`:** No parity gap beyond Slices `50`/`52`.

---

## 2. Recommended Slice Split Inside `60–74` (`4` Disjoint Slices, `+0` Pin Updates)

| Slice | Short Name | Dependencies | Scope | Explicit Non-Goals | Effort / Risk |
| --- | --- | --- | --- | --- | --- |
| **`60`** | `CLI-INSPECTION-AND-ERROR-ERGONOMICS` | `30`, `40`, `52`, `53` | Single-source `EngineError::category_label()` / `is_retryable()` in `fathomdb-engine/src/errors.rs`, `fathomdb doctor catalog [--json]` & `fathomdb doctor metrics [--json]` (`open_readonly`), additive structured JSON error keys (`category`, `is_retryable`, static `field`/`reason`), `ADR-0.6.0-cli-scope.md` & `cli.md` updates, `smoke-crates-cli.sh` & `smoke-gh-release-cli.sh` coverage. | No `search`/`get`/`list` CLI query verbs; no legacy `"FDB_*"` code renames; no `0.8.39` version bump; `+0` pin. | Small–Medium / Low |
| **`64`** | `MCP-F3-PREDICATES-AND-PARITY` | `30`, `40`, `50`, `53` | Amend `ADR #111` §4.4; expose bounded `F3` predicates on `SearchArgs.property_predicates` & `ExpandArgs.{edge_predicates, target_predicates}` (validation, `ledger.rs:290` byte accounting, continuation hash, fail-closed `collapse` ceiling); opt-in `TraceOut.{timings_ms, graph_frontier}` (`0 B` when `explain` off); static zero-echo `WriteValidation` `(field, reason)` in `ToolError::from_sdk()`; update `field_census.rs`, `slice90_*`, `slice53_consumer_check.rs`, `mcp-tools.md`; add `--with-fixture` mode to `mcp-stdio-smoke.py`. | No 8th read tool (`7`/`9` invariant locked); no raw `fdbgc1.` token leaks; no `metrics_snapshot` MCP tool; `+0` pin. | Medium–Large / Medium |
| **`68`** | `INSPECTOR-0839-PARITY` | `30`, `40`, `50`, `53` | Graph `cursor`/`truncation_reason`/`next_cursor` + "Load next page" UI & `edge_predicates`/`target_predicates`; Lexical & Serving `F3` `property_predicates` + `query_context.{timings_ms, graph_frontier}`; read-only `"metrics"` op calling `metrics_snapshot()` + UI telemetry panel (preserving `deny_dense_writes()`, Landlock, zero-CDN CSP, `D01` scope switching); static `(field, reason)` note in `lexical.rs`; browser tests wired into `ci.yml` `inspector-browser-smoke`; document `catalog_scoped` vs SDK `read.catalog()` audit-collection posture. | No write/mutation controls; no replacing `catalog_scoped`; no CSP/Landlock relaxation; no `0.8.39` README banner flip; `+0` pin. | Medium–Large / Medium |
| **`72`** | `SDK-MICRO-PARITY-SMOKE-AND-CHECKLIST` | `60`, `64`, `68` | Pure-language `HistogramSnapshot.percentile_upper_us(p)` in Python & TS (matching Rust `telemetry.rs:89`, zero `_fathomdb.pyi` churn); bring `registry-python.py`, `registry-node.mjs`, `installed-graph-evidence.mts` to `0.8.39` parity with `registry-sdk.rs`; land the 2 non-blocking Slice `30` test tightenings (`slice-30/status.md:45-46`); update stale counts in `dev/design/cross-cutting-change-checklist.md`. | No new governed ops or error classes; no `0.8.39` version bump or public doc flip; `+0` pin. | Small / Low |

---

## 3. Key Traps & Invariants Verified

1. **`REQ-054`/`AC-041` & `ADR-0.6.0-cli-scope`:** Place `catalog` and `metrics` strictly under `fathomdb doctor` using `Engine::open_readonly` (operator diagnostics, not Option B application query verbs).
2. **Cold-open `doctor metrics`:** Explicitly distinguish live on-disk/runtime gauges (`wal_bytes`, `page_count`, `freelist_count`, `projection_lag_rows`, `owed_physical_erasures_count`, device states) from per-process counters/histograms (zeroed on CLI cold open); keep `doctor status` SQLite-lock-free.
3. **MCP invariants:** Preserve `7`/`9` tool counts, `field_census.rs`, `hints_off_baseline.jsonl`, `canonical_search_owned_bytes` (`1 MiB` / `16 MiB` caps), fail-closed `collapse` ceilings (`16,384 B` / `49,152 B`), and `D01` nondisclosure.
4. **Inspector invariants:** Preserve `deny_dense_writes()`, Linux Landlock confinement, strict zero-CDN CSP (`http.rs:123`), closed `server.rs:467` op allowlist, and worker-side opaque pagination handles (no raw `fdbgc1.` strings in DOM/logs).
5. **`dev/interfaces/*.md` `51,200 B` cap & publication hold:** All interface docs have wide headroom (`15–25 KiB`); keep version pins at `0.8.38` until Slice `80`.
