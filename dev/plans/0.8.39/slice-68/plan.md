---
title: FathomDB 0.8.39 Slice 68 Plan — Inspector 0.8.39 Parity
status: APPROVED
slice: 68
short_name: INSPECTOR-0839-PARITY
target_release: 0.8.39
adrs:
  - ADR-0.8.39-observability-and-error-ergonomics (#110)
  - ADR-0.8.39-property-predicate-expansion (#111)
  - ADR-0.8.39-catalog-read-introspection (#112)
  - ADR-0.8.39-graph-neighbor-pagination-and-truthfulness (#113)
ledger_authority: seq-457
revision: FIX-1
date: 2026-12-24
---

# Slice 68 Plan — `INSPECTOR-0839-PARITY` (`seq-457`)

> **Status:** `DRAFT` (planning-only artifact; zero source, test, script, lockfile, or release-state edits made).
>
> **Baseline verified (read-only):** `/mnt/data/worktrees/fathomdb-0.8.39` (`dev/0.8.39` @ `d288bb7ad`, post-Slice-`52`). All line anchors below were verified at `d288bb7ad`. Re-run independent adversarial plan review before starting TDD RED.
>
> **Governed-surface impact:** **`+0`** (`governed-operation-parity.json` = `66`, `governed-surface-allowlist.json` = `110`, `scripts/governed-surface-pin.json` = `110`, `ErrorKind::ALL` = `50`, `SCHEMA_VERSION = 41` remain unchanged).

---

## 1. Slice Goals, Non-Goals & Ground-Truth Findings

### 1.1 Goals

1. **1F Graph Pagination + F3 Graph Predicates (`graph.rs`, `worker.rs`, `storage.rs`, `assets/app.js`):**
   - Extend `Request::GraphServing` and `Reader::graph_serving_as_of` to accept an optional opaque worker-side pagination handle (`cursor`), `edge_predicates`, and `target_predicates`.
   - Never expose raw engine `fdbgc1.` cursor tokens in HTTP responses, DOM, clipboard, or logs; store raw tokens solely in a bounded worker-side `GraphCursorEntry` LRU cache tied to `FrozenReadContextV1`, active `engine_scope`, `Policy`, and canonical request fingerprint.
   - Surface `complete`, closed `truncation_reason` (`"result_limit" | "work_limit" | "cte_cap" | null`), and opaque `next_cursor` in `query_context` (plus `request` echo of submitted predicates and `cursor` handle), paired with UI predicate filter controls and a **"Load next page"** button.
   - Preserve `D01` scope isolation: switching scopes clears the cursor cache and rejects stale or cross-scope cursors with zero existence disclosure (`"reference_expired"`).
2. **Lexical & Serving F3 `property_predicates` + `timings_ms` / `graph_frontier` (`lexical.rs`, `vector.rs`, `failure.rs`, `assets/app.js`):**
   - Add bounded `property_predicates` (using the engine's canonical `PropertyPredicateWire` JSON shape) to `LexicalFilter` and `Reader::serving()` (`SearchFilter`).
   - Surface `trace.timings_ms` and `trace.graph_frontier` in `serving()` `query_context` and the Vector/Serving UI.
   - Keep `search_frozen(..., use_graph_arm = false, ...)` as default and add `#[serde(default)] use_graph_arm: bool` to `Request::Serving` (UI checkbox defaulting unchecked) so callers can inspect `graph_frontier: null` when off and non-null `GraphFrontierStats` when enabled.
   - Surface static zero-echo `(field, reason)` validation detail on `EngineError::WriteValidation` in `lexical.rs` via a strictly validated closed optional `validation` sub-object on `Failure` (permitted only when `error == "invalid_range"`), preserving zero echo of caller input.
3. **Read-Only `"metrics"` Op + Telemetry UI Panel (`server.rs`, `worker.rs`, `storage.rs`, `assets/app.js`, `assets/style.css`, `assets/presentation.mjs`):**
   - Add `"metrics"` to the closed `server.rs` op allowlist and `Request::Metrics { scope: Option<String> }` in `worker.rs`, calling `engine.metrics_snapshot()` under existing read-only `Engine::open_readonly`, `model::confine` (Linux Landlock ABI `>= 3` + seccomp `deny_network()`), `model::deny_dense_writes()`, and strict zero-CDN CSP (`http.rs`).
   - Add a read-only **Telemetry** panel in the Inspector UI using existing zero-CDN vanilla JS/CSS (`app.js`, `style.css`, `presentation.mjs`). Explicitly distinguish live on-disk/sidecar gauges (`wal_*`, `db_bytes`, `page_count`, `freelist_count`, `page_size`, `fragmentation_ratio`, `projection_lag_rows`, `owed_physical_erasures_count` when unscoped) from per-engine-handle in-process counters/histograms (reset on attach or scope switch).
4. **Catalog Distinction Verification & Documentation (`storage.rs`, `src/inspector/docs/catalog-vs-sdk.md`):**
   - Verify `storage.rs` (`erasure_pending_redaction` vs `excise_source_audit` / `excise_record_audit`) against `tests/integration/disclosure.rs` and `tests/integration/operational.rs` and `tests/integration/scope.rs`.
   - Document the deliberate distinction between Inspector's `catalog_scoped` and SDK `read.catalog()` in a new file `src/inspector/docs/catalog-vs-sdk.md` (with a concise cross-link doc comment above `catalog_scoped` in `storage.rs`), leaving `src/inspector/README.md` at `0.8.38` until Slice `80`.
5. **Browser & CI Coverage (`tests/integration/`, `tests/browser/`, `examples/fixture.rs`, `.github/workflows/ci.yml`):**
   - Add real-DB Rust integration tests (zero DB mocking) and Playwright browser tests covering graph pagination (**"Load next page"**), `F3` predicates, `"metrics"` op + telemetry panel, `timings_ms` / `graph_frontier`, static zero-echo `WriteValidation`, and `D01` scope-switch cursor rejection.
   - Wire the new browser test file into `.github/workflows/ci.yml` (`inspector-browser-smoke`) and `src/inspector/tools/local-ci.sh` (and verify `ci.yml` model-free build compatibility vs `local-ci.sh` `cached-cpu` installed run).

### 1.2 Explicit Non-Goals

- **No write/mutation controls:** No write, transition, excise, vacuum, checkpoint, or `release_models` endpoints or UI buttons.
- **No replacing `catalog_scoped`:** Do not swap `catalog_scoped` for SDK `read.catalog()`.
- **No security-boundary relaxation:** Do not relax `http.rs` zero-CDN CSP, Linux Landlock confinement, seccomp `deny_network()`, `model::deny_dense_writes()`, or the closed `server.rs` op allowlist.
- **No raw `fdbgc1.` token exposure:** Never serialize, log, display, copy, or accept raw `fdbgc1.` cursor tokens at the HTTP/DOM boundary.
- **No `0.8.39` banner/version flip:** Keep `src/inspector/Cargo.toml` at `0.3.0` and `src/inspector/README.md` targeting `0.8.38` until Slice `80`.
- **No governed-surface pin updates or migrations:** `+0` ops in `governed-operation-parity.json`, `+0` members in `governed-surface-allowlist.json`, `+0` changes to `scripts/governed-surface-pin.json`, zero DDL changes.
- **No DB mocking:** All Rust and browser tests run against real SQLite FathomDB databases.

### 1.3 Verified Ground-Truth Anchors (`d288bb7ad`)

| Component | File & Verified Anchor | Current State / Constraint |
| --- | --- | --- |
| Package & features | `src/inspector/Cargo.toml:3,10-12` | `version = "0.3.0"`; `default = []`; `fixture-control = []`; `cached-cpu = ["fathomdb-engine/default-embedder"]`. |
| Build digest | `src/inspector/build.rs:24-26,70` | Recursively hashes `src` and `assets` into `INSPECTOR_BUILD` automatically. |
| Assets | `src/inspector/assets/{index.html,app.js,style.css,comparison.mjs,presentation.mjs}` | Stylesheet is `style.css` (not `styles.css`). `index.html:1-2` loads `/style.css` and `/app.js`. |
| Docs dir | `src/inspector/docs/` | Does **not** exist yet; create `src/inspector/docs/catalog-vs-sdk.md`. `src/inspector/README.md:14` targets `0.8.38`. |
| Strict CSP | `src/inspector/src/http.rs:123` | `default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'`. |
| Closed op allowlist | `src/inspector/src/server.rs:467-470` | 19 read/maintenance ops; `"metrics"` absent. Unknown ops return `unsupported_operation` (`:477`). |
| Closed worker IPC | `src/inspector/src/worker.rs:20-127,207-293` | `#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)] enum Request`; `GraphServing` (`:62-71`), `Lexical` (`:89-100`), `Serving` (`:107-112`), no `Metrics`. |
| Confinement | `src/inspector/src/worker.rs:331-364`; `src/inspector/src/model.rs:254-305,336-415` | `model::confine` (Landlock ABI `>= 3`, `PR_SET_NO_NEW_PRIVS`, seccomp `deny_network`) and `model::deny_dense_writes()` run on the `cached-cpu` + `model::ready()` path. Model-free opens remain `Engine::open_readonly`. |
| IPC framing & timeouts | `src/inspector/src/process.rs:32-35` | `MAX_FRAME = 2 * 1024 * 1024` (`2 MiB`), `DEFAULT_IPC_TIMEOUT = 30s`, `MAINTENANCE_TIMEOUT = 300s`. |
| Closed failure frame | `src/inspector/src/failure.rs:12-19,21-52,74-165` | `Failure::decode` allows only `["error", "status", "phase", "effects_possible", "supported_schema", "observed_schema"]` and closed `CODES`. `supported_schema`/`observed_schema` allowed only when `error == "unsupported_schema"` (`:159-163`). |
| Session scope switch | `src/inspector/src/session.rs:104-117,193-235` | `ensure_engine_scope` is a no-op if `engine_scope == target_scope && engine.is_some()` (`:194`); otherwise closes and reopens `Engine` with `ScopePolicy::Unscoped` (`""`) or `ScopePolicy::read_only(vec![scope])`. |
| Reader handle cache | `src/inspector/src/storage.rs:219-226,233-242` | `handles` / `attributes` LRU bounded at `4000` (`nonce()` 64-hex); no `graph_cursors` cache yet. |
| `catalog_scoped` | `src/inspector/src/storage.rs:12-20,487-491,744-750,905,979-1369,1025-1026,1333-1334,1363-1364,1923-1930` | Marks all four engine-owned names (`projection_failures`, `erasure_pending_redaction`, `excise_source_audit`, `excise_record_audit`); refuses `erasure_pending_redaction` payloads unless `--show-payloads`; builds `D01`-filtered `scopes` array; embeds `engine.status()`. |
| Graph serving | `src/inspector/src/graph.rs:99-128,188-191,920-1103` | Hardcodes `result_limit: 50`, `max_work_units: 1000`, empty `edge_predicates`/`target_predicates`, no `cursor`, omits `truncation_reason` and `next_cursor`. Note `:188-191` sets `budget.partial = true` on policy refusal too. |
| Lexical | `src/inspector/src/lexical.rs:152-161,187-195,197,200-243,292-374,378-451,455-535` | `LexicalFilter` lacks `property_predicates`; `:190-192` drops static `WriteValidation { field, reason }`; `MAX_FILTER_ATTRIBUTES = 64`. |
| Vector / Serving | `src/inspector/src/vector.rs:95-180` | `:118-122` hardcodes `SearchFilter::default()`; `:128` calls `search_frozen(query, &frozen, 0, false, 0.3, 0, true, limit)`; `:133` omits `trace.timings_ms` and `trace.graph_frontier`; `:178` hardcodes `"filter": null`. |
| Frontend UI | `src/inspector/assets/app.js:257-315,316-361,362-399,507-554,611-664,947-1078,1750-1983,2114-2285,2420-2445` | `shell()` nav (`:642-664`), `render()` view dispatch (`:611-641`), `renderGraph()` native call (`:2190`), `renderLexical()` (`:1777-1915`), `renderVector()` (`:1931-1983`), `renderFrozenGraph()` (`:2433-2445`). |
| Fixtures & CI | `src/inspector/examples/fixture.rs:86-112`; `src/inspector/tools/local-ci.sh:113-115,162,219-220,253-261`; `src/inspector/tools/run-installed.sh:34-42`; `.github/workflows/ci.yml:214-215,1297-1354` | `ci.yml:1333` builds **without** `--features cached-cpu` and runs 4 browser smoke files (`api.mjs`, `ux.mjs`, `scope.mjs`, `backup-export.mjs`). `local-ci.sh:162` `--scoped` rejects changes outside `src/inspector/`, `dev/inspector/`, `docs/inspector/`. |
| Engine APIs | `graph_expand/types.rs:13-32,138-160,210-255,327-359`; `graph_expand/cursor.rs:14,213-245`; `graph_expand/execution.rs:456,1310-1337,1775-1809`; `graph_expand/codec.rs:66-72,153-214`; `properties.rs:11-20,91-171,409-578`; `filter.rs:97-112,495`; `search_types.rs:351-362,479-547`; `search/fusion_stage.rs:374-379,655-656,1358-1359`; `search_api.rs:72-95,335-361`; `telemetry.rs:9,76-132,177-217`; `status.rs:87-186`; `reader_pool.rs:1366-1405`; `catalog.rs:300-312,776,834` | All required `0.8.39` engine APIs are already live at `d288bb7ad`. |
| MCP reference pattern | `src/rust/crates/fathomdb-mcp/src/session.rs:131-135`; `tools.rs:3100-3140,3207-3259,3332-3346` | Worker/server stores raw `fdbgc1.` + `FrozenReadContextV1`; callers receive opaque handles; budget-truncated pages suppress `next_cursor`. |

---

## 2. Exact JSON / IPC Shapes, Helper Module & Security Invariants

### 2.1 Shared F3 Predicate Wire Module (`src/inspector/src/predicates.rs` — new helper or module under `storage.rs`)

Match the engine's canonical `PropertyPredicateWire` format (`fathomdb-engine/src/graph_expand/codec.rs:66-72,153-214`) so Inspector speaks the exact wire vocabulary used across FathomDB:

```json
[
  { "key": "priority", "op": "gte", "value": 3 },
  { "key": "tag", "op": "in", "values": ["alpha", "beta"] },
  {
    "op": "or",
    "predicates": [
      { "key": "flag", "op": "eq", "value": true },
      { "key": "score", "op": "lt", "value": 0.5 }
    ]
  }
]
```

**Bounded parsing & conversion rules (fail closed before engine call):**

- Accept `#[serde(deny_unknown_fields)]` untagged wire enum matching `Compare { key, op, value }`, `In { key, op, values }`, `Group { op, predicates }` where:
  - `Compare.op`: `"eq" | "ne" | "lt" | "lte" | "gt" | "gte"`.
  - `In.op`: `"in"`.
  - `Group.op`: `"and" | "or"`.
- **Exact `i64` precision:** For JSON numbers, parse integer tokens via `as_i64()` first -> `PropertyValue::Int(i)`, else `as_f64()` (must be finite; `-0.0` normalized to `0.0`) -> `PropertyValue::Float(f)`. Reject `u64 > i64::MAX`, `null`, arrays, and objects. Match `PropertyPredicateWire` strictly (no custom dialects), and note in the UI help line that JS `JSON.parse` is limited to `±(2^53 - 1)` while direct `/api` callers preserve full `i64` via Rust `serde_json`.
- **Hard pre-bounds (matching `fathomdb-engine/src/properties.rs:136-146,409-578`):**
  - `MAX_IN_LIST_CARDINALITY = 64`
  - `MAX_PREDICATE_DEPTH = 2` (top-level list = depth `0`)
  - `MAX_GROUP_BRANCHES = 8` / `MAX_OR_BRANCHES = 8`
  - `MAX_TOTAL_PREDICATE_TERMS = 64`
  - `MAX_TOTAL_PREDICATE_BIND_VALUES = 512`
  - Keys: non-empty, `<= 4096` UTF-8 bytes (Inspector-side hardening cap beyond engine's `is_valid_property_key`), no `\0` or `\x1e`.
  - Strings: `<= 4096` UTF-8 bytes (Inspector-side hardening cap beyond engine's `is_valid_property_string`), no `\0` or `\x1e`.
  - Total serialized predicate JSON bytes per list: `<= 65_536` bytes.
  - Non-empty homogeneous `In.values`; no ordering ops (`lt`/`lte`/`gt`/`gte`) on `Bool`.
  - **Local tree validation (`P1-2`):** Because `fathomdb-engine`'s `validate_property_predicate_tree_detailed` (`properties.rs:554`) is `pub(crate)` and not re-exported from `fathomdb-engine/src/lib.rs:460-465`, implement tree validation locally inside `src/inspector/src/predicates.rs` using the public `MAX_*` constants (`MAX_IN_LIST_CARDINALITY`, `MAX_PREDICATE_DEPTH`, `MAX_GROUP_BRANCHES`, `MAX_OR_BRANCHES`, `MAX_TOTAL_PREDICATE_TERMS`, `MAX_TOTAL_PREDICATE_BIND_VALUES`), keeping Slice `68` strictly inside `src/inspector/`.
- Reject malformed or over-bound predicate JSON with `Err("invalid_range")` (zero echo of keys or values); reject unknown/unindexed filterable keys returned by `EngineError::InvalidFilter` with `Err("unsupported_constraint")` (existing `lexical.rs:189` mapping).
- Preserve canonical wire echo in `request` JSON using the validated `PropertyPredicate` list (safe: already parsed and bounded).

### 2.2 `Request::GraphServing` & `Reader::graph_serving_as_of` (1F Pagination + F3 Predicates)

**Worker IPC (`src/inspector/src/worker.rs:62-71`):**

```rust
GraphServing {
    handle: String,
    direction: crate::storage::graph::Direction,
    kind: Option<String>,
    depth: usize,
    #[serde(default)]
    as_of_write_cursor: Option<String>,
    #[serde(default)]
    as_of_epoch_ms: Option<String>,
    #[serde(default)]
    edge_predicates: Vec<crate::storage::predicates::PredicateWire>,
    #[serde(default)]
    target_predicates: Vec<crate::storage::predicates::PredicateWire>,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    result_limit: Option<usize>,
},
```

- `result_limit`: defaults to `50` when `None`; validate `(1..=50).contains(&limit)` (matching `graph_expand/execution.rs:456`), else `Err("invalid_range")`. Having an optional `result_limit` (`1..=50`, default `50`) enables fast deterministic multi-page pagination tests (e.g., `result_limit: 2` on a 5-neighbor fixture) AND full `50`-per-page pagination on high-degree stores without requiring 51+ heavy rows in every browser test.
- `cursor`: optional opaque handle matching `^g[0-9a-f]{32}$` (minted as `format!("g{}", &nonce()[..32])`, `128` bits of CSPRNG entropy from `getrandom`, zero resemblance to `fdbgc1.`). Reject any input starting with `"fdbgc1."` or failing the closed shape check immediately with `Err("reference_expired")` (never echoing input).

**Worker-side cursor cache (`src/inspector/src/storage.rs` on `struct Reader`):**

```rust
pub(crate) struct GraphCursorEntry {
    pub(crate) raw_cursor: String, // strictly worker-private fdbgc1.* token
    pub(crate) frozen: fathomdb_engine::FrozenReadContextV1,
    pub(crate) engine_scope: String,
    pub(crate) policy: Policy,
    pub(crate) request_fingerprint: [u8; 32],
}
```

- Bounded FIFO cache (`MAX_GRAPH_CURSORS = 64`, `VecDeque<String>` + `HashMap<String, GraphCursorEntry>`, matching `handles` FIFO eviction at `storage.rs:243-254`), storing raw tokens solely inside the worker process.
- **`request_fingerprint`** (SHA-256 with domain separator `b"inspector-graph-cursor-v1\0"`):
  - `seed_scope` (length-prefixed)
  - `seed_logical_id` (length-prefixed)
  - `direction` tag (`0 | 1 | 2`)
  - `kind` (`Option<&str>`, length-prefixed)
  - `depth` (`u32` BE)
  - `as_of` mode tag + `Option<u64>` / `Option<i64>`
  - `result_limit` (`u32` BE)
  - `max_work_units` (`u64` BE, currently `1000`)
  - canonical tree-order (length-prefixed) `edge_predicates` bytes and `target_predicates` bytes (order-sensitive, matching engine `expand_request_digest` so reordered predicates fail with `"reference_expired"`)
  - `policy` flags (3 bytes)
- **Strict `D01` scope-switch & validation order in `Reader::graph_serving_as_of`:**
  1. Validate `depth` (`1..=3`), `kind` length (`<= 4096`), `result_limit` (`1..=50`), `edge_predicates`, `target_predicates`, and `cursor` format (rejecting `"fdbgc1."` prefix immediately).
  2. Resolve `seed` handle from `self.handles` and check `seed.class == Class::Node`, `policy.permits(seed_policy)`, `id`, and `seed_scope`.
  3. Compute `request_fingerprint`.
  4. **If `cursor` is `Some(handle)`:** look up `handle` in `self.graph_cursors` **before** touching `ensure_engine_scope`. Require:
     - entry exists (not evicted, not cleared by prior scope switch, not fabricated),
     - `entry.engine_scope == seed_scope`,
     - `entry.engine_scope == self.session.engine_scope`,
     - `entry.policy == self.session.policy`,
     - `entry.request_fingerprint == request_fingerprint`.
     If any check fails, return `Err("reference_expired")` (indistinguishable across missing/foreign/cross-scope/mismatched cursors — zero `D01` existence leak).
  5. **Scope switch & release helpers:** Add `Reader::switch_engine_scope(&mut self, target_scope: &str)`: whenever `self.session.engine_scope != target_scope`, clear `self.graph_cursors.clear()` **before** invoking `self.session.ensure_engine_scope(target_scope)`. Route **all** `ensure_engine_scope` call sites (`graph.rs:952`, `lexical.rs:299`, `lexical.rs:389`, `vector.rs:117`, and `metrics()`) through `switch_engine_scope`, and also call `self.graph_cursors.clear()` inside `Reader::release_engine()` (`storage.rs:2108`) for defense-in-depth across backup/export release cycles.
  6. Use `entry.frozen` on resumed pages; call `freeze_read_context(...)` only on page 1 (`cursor.is_none()`).
  7. Pass `.with_edge_predicates(edge_preds)`, `.with_target_predicates(target_preds)`, and (when resuming) `.with_cursor(entry.raw_cursor)`.
  8. **Error mapping for `graph_expand`:**
     - `GraphSeedUnavailable` when `as_of != AsOf::Current` (existing empty-result branch, `graph.rs:1000-1010`; update `request` to echo actual `result_limit`, `edge_predicates`, `target_predicates`, and `cursor`, and add `"truncation_reason": null, "next_cursor": null` to `query_context`).
     - `GraphEdgePredicatesInvalid | GraphTargetPredicatesInvalid` -> `Err("invalid_range")`.
     - `EngineError::FrozenRead(_) | EngineError::Page(_)` -> `Err("reference_expired")` (mid-pagination drift or engine cursor failure; zero token echo).
     - Other errors -> `Err("native_query_refused")`.
  9. **Separation of `page_truncated` vs `budget.partial` (fixes `graph.rs:188-191` conflation):**
     - Keep `budget.partial = true` on policy withholding (preserves existing `status: "partial"` semantics).
     - Track a dedicated `let mut page_truncated = false;` set **only** when `budget.include(...)` rejects a target, `budget.work == 0`, or `summary_fields_budget` returns `"budget_exhausted" | "unknown_classification"`.
     - Emit `complete: result.complete && !page_truncated` (matching MCP `tools.rs:3243-3246`, so a budget-dropped final page never claims `complete: true` alongside `status: "partial"`).
     - Emit `truncation_reason`: `result.truncation_reason.map(|r| r.as_str())` (`"result_limit" | "work_limit" | "cte_cap" | null`).
     - Mint & cache `next_cursor` **iff** `result.truncation_reason == Some(GraphTruncationReasonV1::ResultLimit)`, `result.next_cursor.is_some()`, and `!page_truncated` (matching MCP `tools.rs:3243-3246` so dropped targets never get skipped).
     - Assert defensively before returning JSON (unit/debug invariant + test assertion) that serialized output never contains `"fdbgc1."`.
  10. **Preserve existing 5-arg `graph_serving_as_of` test callers (`P2-4`):** Keep `pub(crate) fn graph_serving_as_of(...)` as a thin 5-arg wrapper delegating to `graph_serving_with_options(...)` (with empty predicates, `cursor: None`, `result_limit: None`) so the 4 direct call sites in `src/inspector/tests/integration/graph.rs:940,986,1232,1331` stay intact without churn.

**Response deltas in `graph_serving_as_of` (`graph.rs:1005,1098`):**

```json
{
  "request": {
    "result_limit": 50,
    "max_work_units": 1000,
    "edge_predicates": [],
    "target_predicates": [],
    "cursor": null
  },
  "query_context": {
    "complete": false,
    "truncation_reason": "result_limit",
    "next_cursor": "g0123456789abcdef0123456789abcdef"
  }
}
```

### 2.3 `Request::Lexical`, `Request::Serving` & Static Zero-Echo `WriteValidation`

**`LexicalFilter` (`src/inspector/src/lexical.rs:152-161`):**

- Add `#[serde(default)] property_predicates: Vec<crate::storage::predicates::PredicateWire>`.
- In `Query::inputs()` (`lexical.rs:200-243`):
  - Validate and convert `property_predicates` via the shared helper into `filter.property_predicates`.
  - Update `unfiltered` check (`:231-235`) to include `&& filter.property_predicates.is_empty()`.
- In `lexical_bm25f()` (`:384`): existing `if filter.is_some()` automatically rejects `property_predicates` on BM25F with `"unsupported_constraint"`.

**`Request::Serving` (`src/inspector/src/worker.rs:107-112`) & `Reader::serving` (`src/inspector/src/vector.rs:95-180`):**

```rust
Serving {
    query: String,
    limit: usize,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    property_predicates: Vec<crate::storage::predicates::PredicateWire>,
    #[serde(default)]
    use_graph_arm: bool,
},
```

- Validate and convert `property_predicates` via the shared helper before calling `switch_engine_scope`.
- Pass `filter` (with `property_predicates`) into both `lexical_admission(...)` (`vector.rs:108-116`) and `ReadContextV1::new(ReadView::default(), filter)` (`vector.rs:118-122`).
- **Map `InvalidFilter` and `WriteValidation` on `freeze_read_context` as well as `search_frozen` (`P2-1`):** `vector.rs:123` currently maps every `freeze_read_context` error to `"storage"`, which would swallow `EngineError::InvalidFilter` from `frozen_read::mint` (`frozen_read.rs:245-252`). Route both `freeze_read_context` and `search_frozen` through a shared error mapper: `EngineError::InvalidFilter { .. }` -> `Failure::read("unsupported_constraint")`, `EngineError::WriteValidation { field, reason }` -> `Failure::write_validation(field, reason)`, and other errors -> `Failure::read("storage")` (on freeze) / `Failure::read("native_query_refused")` (on search).
- Call `search_frozen(query, &frozen, 0, use_graph_arm, 0.3, 0, true, limit)` (`vector.rs:128`).
- Extend `query_context` (`vector.rs:133`) with:
  - `"timings_ms": trace.timings_ms` (serializes `QueryTimings` fields: `embed_wait_ms`, `embed_compute_ms`, `fts_node_ms`, `fts_edge_ms`, `vec_phase1_bit_ms`, `vec_phase2_f32_ms`, `graph_arm_ms`, `fusion_ms`, `rerank_ms`, `snapshot_wait_ms`, `total_tx_ms`; or `null`).
  - `"graph_frontier": trace.graph_frontier.map(|g| json!({"seeds_considered": g.seeds_considered, "seeds_resolved": g.seeds_resolved, "frontier_nonempty": g.frontier_nonempty, "graph_candidates_emitted": g.graph_candidates_emitted, "bound_reached": g.bound_reached}))` (`null` when `use_graph_arm == false`).
- Update `"request"` (`vector.rs:178`) from `"filter": null` to echo `"filter": if pred_wire.is_empty() { Value::Null } else { json!({ "property_predicates": pred_wire }) }` and `"use_graph_arm": use_graph_arm`.
- **Preserve existing `Reader::serving` direct callers (`P1-1`):** Add `Reader::serving_result(&mut self, query: &str, limit: usize, scope: Option<&str>, property_predicates: &[PredicateWire], use_graph_arm: bool) -> Result<Value, Failure>` (called by `worker.rs:280`) while keeping existing 3-arg `pub(crate) fn serving(...) -> Result<Value, &'static str>` as a thin wrapper for the 3 existing direct callers (`tests/integration/graph.rs:694`, `tests/integration/scope.rs:497,504`).

**Static zero-echo `WriteValidation` in `failure.rs`, `lexical.rs`, `vector.rs`, and `worker.rs` (`P1-1`, `P2-6`):**

- Add `#[derive(Clone, Debug, Serialize)] pub(crate) struct ValidationDetail { pub(crate) field: Option<String>, pub(crate) reason: String }` with strict `is_static_token(s)`: `!s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')`.
- Add `#[serde(skip_serializing_if = "Option::is_none")] pub(crate) validation: Option<ValidationDetail>` to `Failure` (`failure.rs:12-19`), plus `Failure::write_validation(field: Option<&'static str>, reason: &'static str) -> Self` (produces `error: "invalid_range"`, `status: "refused"`, `validation: Some(...)` iff tokens pass `is_static_token`).
- **IPC wire check (`P2-6`):** `Failure::decode` (`failure.rs:74-165`) checks `object.get("validation")` and **rejects explicit `"validation": null`** (consistent with `skip_serializing_if = "Option::is_none"`). When `"validation"` is present, accept it **only** when `code == "invalid_range"`:
  - Require object with keys subset of `{"field", "reason"}` (`reason` required; explicit `"field": null` allowed or omitted).
  - Require `is_static_token` on `reason` and (if `Some`) on `field`, rejecting arbitrary text, spaces, punctuation, uppercase, or `> 64 B` strings (zero echo!).
- **Propagate `Failure` through `worker.rs` (`P1-1`):** Change `fn dispatch(reader: &mut Reader, request: Value) -> Result<Value, Failure>` (`worker.rs:207`) and update `worker.rs:483-486` to `Err(failure) => failure.json()`. Existing `Result<Value, &'static str>` arms convert cleanly via `.map_err(Failure::read)`, while `Request::Lexical` calls `reader.lexical_result(...)` and `Request::Serving` calls `reader.serving_result(...)` directly so `Failure::write_validation(...)` survives IPC intact! Keep `Reader::lexical(...) -> Result<Value, &'static str>` wrapper for existing unit/integration callers.
- In `app.js:362-399` and `app.js:1872`: when `error.details?.validation` is present and matches `/^[a-z0-9_]{1,64}$/`, display:
  `Operation did not complete (invalid_range · ${field ? field + ": " : ""}${reason}); ...` (zero raw server prose or user input echo).

### 2.4 Read-Only `"metrics"` Op (`server.rs`, `worker.rs`, `storage.rs`)

- **`server.rs:467-470`:** add `"metrics"` to the closed read op match arm.
- **`worker.rs:20-127`:** add `Metrics { #[serde(default)] scope: Option<String> }` to `Request` (`deny_unknown_fields`).
- **`worker.rs:207-293`:** dispatch `Request::Metrics { scope } => reader.metrics(scope.as_deref())`.
- **`Reader::metrics(&mut self, scope: Option<&str>) -> Result<Value, &'static str>`:**
  - `let target_scope = scope.unwrap_or("");`
  - Call `self.switch_engine_scope(target_scope)?;` (preserves `engine_scope` when refreshing telemetry inside the active scope; avoids wiping `graph_cursors` unless scope actually changes; validates `target_scope` via `valid_engine_scope`).
  - Call `let snap = self.session.engine()?.metrics_snapshot().map_err(|_| "storage")?;` (strictly RO `Deferred` tx in `reader_pool.rs:1366-1405` + lock-free atomics + `lstat("-wal")`).
  - Record `read_started_epoch_ms` / `read_ended_epoch_ms`, `engine_scope`, and `policy: self.session.policy`.
  - **D01 & disclosure guard:**
    - When `target_scope != ""` (scoped), engine sets `storage_gauges_available: false` and all 7 store-wide SQLite `Option` gauges (`status.rs:101-115`) to `None`.
    - Note `erasure_incomplete_by_stage` is an in-process `BTreeMap<String, u64>` (`telemetry.rs:215`, `status.rs:183`, closed stage keys, zero IDs/bodies/source names), distinct from the 7 `Option` SQLite gauges. Confirm `metrics()` never includes record IDs, source IDs, query strings, or paths.
  - Serialize histogram `percentile_upper_us` helper outputs — `p50_us`, `p95_us`, `p99_us` — directly from `HistogramSnapshot::percentile_upper_us` on the Rust side so JS never has to re-implement bucket math.
  - **JSON response shape (bounded well under `MAX_FRAME = 2 MiB`):**

```json
{
  "status": "complete",
  "scope": {
    "engine_scope": "",
    "storage_gauges_available": true,
    "counter_semantics": "per_engine_handle_in_process; reset_on_attach_or_scope_switch",
    "policy": { "no_show_inactive": false, "show_erased": false, "show_payloads": false }
  },
  "timing": {
    "read_started_epoch_ms": "1735076000000",
    "read_ended_epoch_ms": "1735076000001"
  },
  "engine_status": {
    "wal_bytes": 0,
    "wal_exists": false,
    "wal_warning_threshold_bytes": 67108864,
    "wal_growth_warning": false,
    "is_readonly": true,
    "immutable": false
  },
  "storage_gauges": {
    "db_bytes": 131072,
    "page_count": 32,
    "freelist_count": 0,
    "page_size": 4096,
    "fragmentation_ratio": 0.0,
    "projection_lag_rows": 0,
    "owed_physical_erasures_count": 0,
    "erasure_incomplete_by_stage": {}
  },
  "queues_and_devices": {
    "projection_queue_depth": 0,
    "projection_commit_failures": 0,
    "embed_dispatch_queue_depth": 0,
    "embed_dispatch_active": 0,
    "overloaded_rejections": 0,
    "wal_checkpoint_busy_count": 0,
    "incremental_vacuum_pages_reclaimed": 0,
    "reader_pool_busy_count": 0,
    "dropped_events": 0,
    "mean_device": "unloaded",
    "cls_device": "unloaded",
    "reranker_device": "unloaded",
    "models_loaded_bitmap": 0,
    "release_models_calls": 0,
    "release_models_busy_rejections": 0,
    "tegra_pool_used_bytes": null,
    "tegra_pool_reserved_bytes": null,
    "cuda_pool_exhausted_count": 0,
    "cuda_context_lost_count": 0
  },
  "counters": {
    "queries": 0,
    "writes": 0,
    "write_rows": 0,
    "admin_ops": 0,
    "cache_hit": 0,
    "cache_miss": 0,
    "errors_by_code": {},
    "degradations_by_reason": {},
    "soft_fallback_count": 0,
    "rerank_fallback_count": 0,
    "frozen_read_state_drifted_count": 0,
    "actuation_idempotent_replay_count": 0
  },
  "histograms": {
    "write_commit": { "count": 0, "sum_us": 0, "max_us": 0, "p50_us": null, "p95_us": null, "p99_us": null, "buckets": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0] },
    "writer_lock_wait": { "count": 0, "sum_us": 0, "max_us": 0, "p50_us": null, "p95_us": null, "p99_us": null, "buckets": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0] },
    "embed_dispatch_wait": { "count": 0, "sum_us": 0, "max_us": 0, "p50_us": null, "p95_us": null, "p99_us": null, "buckets": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0] },
    "reader_pool_wait": { "count": 0, "sum_us": 0, "max_us": 0, "p50_us": null, "p95_us": null, "p99_us": null, "buckets": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0] }
  }
}
```

- Enforce `serde_json::to_vec(&value).map_err(|_| "storage")?.len() <= RESPONSE` (and cap `errors_by_code` / `degradations_by_reason` / `erasure_incomplete_by_stage` cleanly if ever unexpectedly large).
- Zero mutations to `http.rs` CSP, `worker.rs` `model::confine` / `deny_dense_writes()`, or `wal_replication_mode` omission.

### 2.5 UI Changes (`src/inspector/assets/{app.js,style.css,presentation.mjs}`)

- **Zero CDN, zero inline scripts/styles, zero `innerHTML`:** use existing `el(...)`, `metadata(...)`, `button(...)`, `exactEvidence(...)` helpers and `style.css` classes.
- **Navigation (`app.js:642-664`):** add **"Telemetry"** button in `shell()` nav calling `openMetrics()` (passes `scope: activeScope` when non-null).
- **Telemetry panel (`renderMetrics()` + `view.kind === "metrics"` in `render()` `:631-640` and `refreshView()` `:316-361`):**
  - Heading: `<h2>Telemetry</h2>`, **"Refresh telemetry"** button, explicit scope selector (when multi-scope) or read-only active scope indicator.
  - Explicit banner note: counters & histograms are **per-engine-handle in-process** (reset on attach/scope switch); storage/WAL/erasure gauges are live on-disk gauges (redacted when scoped per `D01`).
  - Summary cards/definition lists for: Engine Status & WAL, Storage & Projection Gauges (showing `"Redacted (scoped session — D01)"` when `storage_gauges_available === false`), Queues & Model Devices, Counters & Errors/Degradations, and 4 Histogram tables (`count`, `max_us`, `p50_us`, `p95_us`, `p99_us` via `presentation.mjs` formatters — no external charting library!).
  - Collapsible raw JSON `<pre class="metrics-context raw-evidence">`.
  - No write/mutation/release buttons anywhere.
- **Non-destructive inline error handling in `api()` (`app.js:246-251,615-630,1871-1872,2177-2193`, `P1-3`):**
  - Extend `api(request, options)` with an optional `localFailureCodes` / `preserveViewOnFailure` guard so:
    - **`graph_serving` pagination `"reference_expired"`** (`status === "expired"`) does **not** trigger global `invalidate()` (which would wipe `current.data`, `current.native`, `pins`, and hide `graphFeedback` behind `app.js:615-630`); instead, it throws to a local `try/catch` in `renderGraph()` (`app.js:2177-2193`) that sets `current.graphFeedback` to `"Graph cursor expired or invalidated (for example after scope switch or database change). Run native graph traversal again from page 1."`, clears the stale `next_cursor`, and re-renders cleanly.
    - **`lexical` / `serving` `"invalid_range"` / `"unsupported_constraint"`** (`status === "refused"` with `retain = true`) does **not** call global `invalidate()`, keeping previous results intact while rendering `queryFeedback` with static zero-echo `error.details.validation` (`field`/`reason`).
    - Genuine attachment/session failures (`attachment_expired`, `worker_disconnected`, `not_attached`, non-cursor `reference_expired` on handle lookup) continue invoking `invalidate()` as before.
- **Graph UI (`renderGraph()` `app.js:2114-2285`):**
  - Add collapsible/labeled textareas (or inputs) **"Edge predicates (JSON)"** and **"Target predicates (JSON)"** (default empty `""` -> `[]`). Validate JSON locally before sending (`graphFeedback` on syntax/non-array error; server remains authoritative!).
  - Wrap `Run native graph traversal` (`app.js:2177-2193`) in a local `try/catch` routing predicate/validation/expiry failures to `current.graphFeedback`.
  - Pass `edge_predicates` and `target_predicates` in the `graph_serving` request (`app.js:2190`).
  - In the **"Actual frozen graph evidence"** section (`:2272-2285`), display a summary line: `Complete: ${qc.complete} · Truncation: ${qc.truncation_reason ?? "none"} · Work units: ${qc.work_units}` and, when `qc.next_cursor` is non-null, render **"Load next page"** button.
  - **Allowlisted `"Load next page"` payload (`P2-2`):** Because `worker.rs:21` enforces `#[serde(deny_unknown_fields)]`, do **not** replay `data.request` verbatim (it contains `seed_reference`, `seed_kind`, `seed_logical_id`, `max_work_units`, and object-shaped `as_of`). Translate `data.request.as_of` via existing `asOfFromRequest` + `validateAsOfInput` (`app.js:1991-2040`) and build an explicit allowlisted request `{ op: "graph_serving", handle: data.request.seed_reference.handle, direction: data.request.direction, kind: data.request.kind, depth: data.request.depth, as_of_write_cursor, as_of_epoch_ms, edge_predicates: data.request.edge_predicates, target_predicates: data.request.target_predicates, result_limit: data.request.result_limit, cursor: qc.next_cursor }` — preserving original page-1 parameters even if the user edited filter drafts!
  - **Guard `renderGraph` + `openPinned`:** preserve `edge_predicates`/`target_predicates` drafts cleanly on `Back`/pin restore and strip any stale `cursor` when restoring a pinned graph view.
- **Lexical UI (`renderLexical()` `app.js:1777-1915`):**
  - Add optional **"Property predicates (JSON)"** input (disabled when `route === "bm25f"`). Parse as JSON array when non-empty and send under `filter.property_predicates`; reject invalid JSON locally in `queryFeedback` before calling `/api`.
  - Surface static zero-echo `error.details.validation` (`field`/`reason`) inside `queryFeedback` (`app.js:1872`) when present.
- **Vector / Serving UI (`renderVector()` `app.js:1931-1983`):**
  - Add optional **"Property predicates (JSON)"** input and **"Use graph arm"** checkbox (unchecked by default) in the `Native cached CPU serving` form. Disable both when `runtime.dense_query !== "available"`.
  - In `serving-results` (`:1975-1980`), render a compact **"Stage timings (ms)"** `<dl>` / `<pre>` when `data.query_context.timings_ms !== null` and **"Graph frontier"** summary when `data.query_context.graph_frontier !== null` (explicitly showing `"not requested (use_graph_arm: false)"` when `null`).
- **CSP check:** All JS lives in `/app.js` and `/presentation.mjs`; all CSS lives in `/style.css`. Zero inline `<script>`, zero inline `style=`, zero external URLs.

### 2.6 Catalog Distinction Verification & Documentation (`src/inspector/docs/catalog-vs-sdk.md`)

Verified ground truth across `storage.rs`, `catalog.rs`, `disclosure.rs`, `operational.rs`, and `scope.rs`:

| Dimension | Inspector `catalog_scoped` (`src/inspector/src/storage.rs`) | SDK `read.catalog()` (`fathomdb-engine/src/catalog.rs`) |
| --- | --- | --- |
| Scope model | Multi-scope discovery: returns `scopes` array (all policy-visible scopes, filtered by `--no-show-inactive` and `--show-erased` per `D01` — verified in `tests/integration/scope.rs:86-197`) plus optional `scope_filter` narrowing class counts. | Single-caller `ScopePolicy`-bound (`D01` nondisclosing); returns no `scopes` list. |
| Disclosure flags | Honors `--no-show-inactive`, `--show-erased`, and `--show-payloads` CLI launch flags (`policy.rs:5-9`). | Uses `ReadView::default()` only; no Inspector disclosure flags. |
| `erasure_pending_redaction` | Listed in `collections` with `engine_owned: true`; `payload_status: "refused"` unless `--show-payloads` (`storage.rs:1026,1334`); `telemetry = true` (`:487`); excluded from exact identity lookup when `!show_payloads` (`:744-750,905`). Verified across all 8 flag combinations in `tests/integration/disclosure.rs:52-59,71-95,103-177`. | Excluded from `operational_state` and `operational_mutations` scans/counts (`catalog.rs:310-312,776,834`). |
| `excise_source_audit` & `excise_record_audit` | Listed in `collections` with `engine_owned: true`; `payload_status: "available"` even under `Policy::default()` (`!show_payloads`) because they are retention-exempt audit logs verified in `tests/integration/operational.rs:282-324`. | Excluded from `operational_state` and `operational_mutations` scans/counts (`catalog.rs:310-312,776,834`). |
| `projection_failures` | Listed with `engine_owned: true`, `payload_status: "available"` (`storage.rs:15`). | Marked `is_engine_owned_collection` (`catalog.rs:303`), **not** in `is_excluded_sensitive_collection`. |
| WAL / posture | Embeds `engine.status()` (`is_readonly`, `immutable`, `wal_exists`, `wal_bytes`, `wal_warning_threshold_bytes`, `wal_growth_warning`, omitting `wal_replication_mode` — verified in `tests/integration/parity_0838.rs:555-569`). | Exposes `embedder` summary and `namespace_counts`; no `wal_*` posture block. |

Action: create `src/inspector/docs/catalog-vs-sdk.md` with this matrix, add a brief doc comment above `catalog_scoped` in `src/inspector/src/storage.rs` pointing to it, and leave `src/inspector/README.md` at `0.8.38` until Slice `80`. Add a single regression check in `tests/integration/disclosure.rs` (or `operational.rs`) only if a gap is found; during verification of lines cited above, the current distinction is intentional and tested.

---

## 3. TDD RED -> GREEN Commit Sequence

Follow strict failing-test-first discipline on an isolated worktree under `/mnt/data/worktrees/` (off `dev/0.8.39`).

### Commit 1 — RED: Real-DB Rust Integration Tests (plus fixture additions)

- Extend `src/inspector/tests/fixtures/mod.rs` and `src/inspector/examples/fixture.rs` with a `"parity-0839"` fixture seeding:
  - One root node with `6+` outgoing edges (`priority` int, `tag` string, `active` bool) to distinct target nodes with inline `properties` (`tier` string, `score` float, `rank` int) plus a `Filterable` + `Searchable` projection declaration so `graph_serving` pagination (`result_limit: 2`), `edge_predicates`, `target_predicates`, and `lexical` `property_predicates` all execute against real data without mocking.
  - At least two scopes (`"alpha"`, `"beta"`) with overlapping `logical_id`s for `D01` cursor rejection and scoped `metrics` redaction tests.
  - **Mandatory `cached-cpu` serving fixture (`P2-5`):** Add a dedicated `#[cfg(feature = "cached-cpu")]` fixture builder (or `"parity-0839-vector"` mode in `examples/fixture.rs` gated on `cached-cpu`, leaving `tools/vector-fixture.py` and `local-ci.sh:113-115` pre-built fixtures untouched!) that seeds `Filterable` property projections, real cached BGE vectors, and outgoing graph edges so live `serving()` with `property_predicates` + `use_graph_arm` tests execute deterministically without hitting `unsupported_constraint`.
- Add failing Rust integration tests (e.g. `src/inspector/tests/integration/parity_0839.rs`, wired via `mod parity_0839_tests;` in `src/inspector/src/main.rs`):
  1. `graph_serving_paginates_opaque_handles_without_fdbgc1_leak_and_validates_f3_predicates` (verifies `complete: false` -> `truncation_reason: "result_limit"` -> page 2 -> page 3 `complete: true, next_cursor: null`; zero duplicates/misses; asserts `!response.to_string().contains("fdbgc1.")`; rejects raw `"fdbgc1.aa.bb.cc"` input; tests `edge_predicates` & `target_predicates` `in` / `and` / `or` and invalid predicate bounds / depth `> 2` / non-homogeneous `in`).
  2. `graph_serving_cursor_rejected_after_scope_switch_and_parameter_mismatch` (mints page-1 cursor in `"alpha"`, switches via `lexical`/`graph_serving`/`metrics` to `"beta"` or `""`, asserts `"reference_expired"` even when returning to `"alpha"`; also asserts `"reference_expired"` on altered `depth`/`kind`/`edge_predicates`/`result_limit`).
  3. `graph_serving_policy_withheld_row_does_not_stall_pagination_and_byte_cap_suppresses_cursor` (tests `page_truncated` vs `budget.partial` separation).
  4. `graph_serving_work_limit_and_mid_pagination_drift_return_no_cursor_or_expired` (verifies `next_cursor == null` when `truncation_reason != "result_limit"` and `"reference_expired"` on writer commit mid-pagination).
  5. `lexical_property_predicates_filter_and_write_validation_zero_echo_detail` (tests `property_predicates` on `Route::Body` & `Route::Property`, rejection on `Route::Bm25f`, invalid predicate bounds, and `EngineError::WriteValidation { field: Some("query"), reason: "empty_or_whitespace" }` round-tripping through `Failure::decode` with zero echo of a caller sentinel string).
  6. `serving_property_predicates_and_trace_timings_and_graph_frontier` (runs under `cached-cpu` or `#[cfg(feature = "cached-cpu")]` with real DB; verifies `property_predicates` filtering, non-null `timings_ms`, `graph_frontier == null` when `use_graph_arm == false`, and non-null `graph_frontier` when `use_graph_arm == true`).
  7. `metrics_op_under_allowlist_d01_redaction_and_confinement` (verifies `server.rs` allows `"metrics"`, unscoped `storage_gauges_available == true` with real `db_bytes`/`page_count`/`page_size`/`wal_bytes`, scoped `"alpha"` returns `storage_gauges_available == false` with all 7 storage gauges `null`, `0555` immutable dir succeeds, and `worker::model::boundary_tests::confinement_child` / `confinement_ro_dir_child` also call `opened.engine.metrics_snapshot()` cleanly under Landlock + `deny_network` + `deny_dense_writes()`).
  8. `failure_decode_accepts_static_validation_only_on_invalid_range_and_rejects_arbitrary_echo` (unit test guarding `Failure::decode` closed schema).
- Add failing JS unit tests in `src/inspector/tests/unit/ux.mjs` for `presentation.mjs` telemetry/predicate formatters (`formatMetricsCounter`, `parsePredicateDraft`).

### Commit 2 — GREEN: Rust Implementation (`predicates.rs`, `failure.rs`, `storage.rs`, `graph.rs`, `lexical.rs`, `vector.rs`, `worker.rs`, `server.rs`)

1. Add `src/inspector/src/predicates.rs` (shared bounded wire parser + canonical tree-order encoder + local tree validator using public `fathomdb_engine::MAX_*` constants, keeping Slice `68` inside `src/inspector/`).
2. Update `src/inspector/src/failure.rs` with strictly validated optional `validation` field (`invalid_range` only; static snake_case token check; explicit `"validation": null` rejected in `Failure::decode`).
3. Update `src/inspector/src/storage.rs`: add `GraphCursorEntry` bounded FIFO cache (`MAX_GRAPH_CURSORS = 64`), `switch_engine_scope(&mut self, target_scope: &str)`, clear `graph_cursors` in `release_engine()` (`storage.rs:2108`), `Reader::metrics(&mut self, scope: Option<&str>)`, and doc comment linking `src/inspector/docs/catalog-vs-sdk.md`.
4. Update `src/inspector/src/graph.rs`: add `graph_serving_with_options(...)` (keeping 5-arg `graph_serving_as_of` as a thin wrapper for the 4 direct callers in `tests/integration/graph.rs:940,986,1232,1331`), route scope switches through `switch_engine_scope`, separate `page_truncated` from `budget.partial`, emit `complete: result.complete && !page_truncated`, update `GraphSeedUnavailable` `request` + `query_context`, enforce opaque handle minting/validation, zero-`fdbgc1.` invariant, and `truncation_reason` / `next_cursor` output.
5. Update `src/inspector/src/lexical.rs`: add `property_predicates` to `LexicalFilter`, switch via `switch_engine_scope`, and surface static zero-echo `WriteValidation` detail via `Reader::lexical_result` (keeping `lexical` wrapper).
6. Update `src/inspector/src/vector.rs`: add `Reader::serving_result` (keeping 3-arg `serving` wrapper for `tests/integration/graph.rs:694` and `tests/integration/scope.rs:497,504`), support `property_predicates` and `use_graph_arm`, switch via `switch_engine_scope`, map `InvalidFilter`/`WriteValidation` on BOTH `freeze_read_context` and `search_frozen`, surface `trace.timings_ms` and `trace.graph_frontier`, and echo `filter`.
7. Update `src/inspector/src/worker.rs` and `src/inspector/src/server.rs`: change `dispatch` (`worker.rs:207`) to return `Result<Value, Failure>` and update `worker.rs:483-486` (`Err(failure) => failure.json()`), add `"metrics"` to closed allowlist, and extend `Request::{GraphServing, Serving, Metrics}` (`deny_unknown_fields`).
8. Verify `cargo test --locked -p fathomdb-inspector` (default and `--no-default-features --features cached-cpu`) passes.

### Commit 3 — GREEN: UI, Docs & `build.rs` Digest

1. Update `src/inspector/assets/presentation.mjs` (pure telemetry & predicate JSON draft helpers).
2. Update `src/inspector/assets/app.js` and `src/inspector/assets/style.css` (Telemetry panel, Graph F3 predicates + **"Load next page"** + cursor-expiry UX, Lexical F3 predicates + static `validation` display, Serving F3 predicates + `use_graph_arm` + `timings_ms` / `graph_frontier`).
3. Create `src/inspector/docs/catalog-vs-sdk.md` documenting the verified `catalog_scoped` vs SDK `read.catalog()` distinction (`src/inspector/README.md` stays at `0.8.38`).
4. Confirm zero changes to `src/inspector/src/http.rs` CSP and verify `build.rs` updates `INSPECTOR_BUILD` automatically.

### Commit 4 — Browser Tests & CI Wiring

1. Add `src/inspector/tests/browser/parity-0839.mjs` testing (all with zero external network requests, zero `fdbgc1.` in DOM/responses, zero console/page errors):
   - Graph F3 `edge_predicates` & `target_predicates`, `result_limit: 2` **"Load next page"** across pages until `complete: true` and button disappears.
   - `D01` scope-switch cursor rejection via UI/API (mint cursor in `"alpha"`, switch to `"beta"` or call `"metrics"` on `"beta"`, attempt resume -> refused/`reference_expired` and clear UI error).
   - Lexical F3 `property_predicates` filtering (`body` and `property` routes) and BM25F disabled state.
   - `"metrics"` op + **Telemetry** panel (unscoped gauges present, scoped `"alpha"` gauges redacted, refresh works, explicit in-process counter note visible, zero write buttons).
   - Model-free `dense_query === "unavailable"` assertion in `ci.yml` mode (using `target/debug/examples/driver` + `target/debug/fathomdb-inspector` when `INSPECTOR_QUALIFY_BINARY` is unset, mirroring `parity-0838.mjs:129-166`); when `INSPECTOR_QUALIFY_BINARY` is set (installed `cached-cpu` run via `local-ci.sh`), also run live `serving()` against the dedicated `"parity-0839-vector"` fixture (seeded with `Filterable` projections + vectors + outgoing edges) with `property_predicates` + `use_graph_arm`, asserting `timings_ms` and `graph_frontier` render cleanly in the DOM!
2. Wire `src/inspector/tests/browser/parity-0839.mjs` into:
   - `.github/workflows/ci.yml` (`inspector-browser-smoke`, lines `1350-1354`),
   - `src/inspector/tools/local-ci.sh` (lines `255-261`).
   (Check `src/inspector/tools/run-installed.sh:34-42` default list too if invoked standalone.)
3. Confirm `python3 -m unittest discover -s src/inspector/tests/tools -p 'test_*.py'` and `node --test src/inspector/tests/unit/comparison.mjs src/inspector/tests/unit/ux.mjs` pass.

---

## 4. Exact Verification Commands

Run in latency order from `/mnt/data/worktrees/fathomdb-0.8.39`:

```bash
# 1. Lint & workflow validation (covers actionlint for .github/workflows/ci.yml + clippy + rustfmt + md)
bash scripts/agent-lint.sh

# 2. Typecheck
bash scripts/agent-typecheck.sh

# 3. Inspector Rust tests (model-free AND cached-cpu)
cargo test --locked -p fathomdb-inspector --jobs 1 -- --test-threads=1
cargo test --locked -p fathomdb-inspector --no-default-features --features cached-cpu --jobs 1 -- --test-threads=1

# 4. Inspector tooling & JS unit tests
.venv/bin/python -m unittest discover -s src/inspector/tests/tools -p 'test_*.py'
node --test src/inspector/tests/unit/comparison.mjs src/inspector/tests/unit/ux.mjs

# 5. Model-free Playwright browser smoke (matches ci.yml inspector-browser-smoke)
cargo build --locked -p fathomdb-inspector --bins --examples
node --test --test-concurrency=1 \
  src/inspector/tests/browser/api.mjs \
  src/inspector/tests/browser/ux.mjs \
  src/inspector/tests/browser/scope.mjs \
  src/inspector/tests/browser/backup-export.mjs \
  src/inspector/tests/browser/parity-0839.mjs

# 6. Installed Ubuntu 24.04 + cached-cpu + Landlock + Playwright suite
# Note: --scoped rejects .github/workflows/ci.yml; use --full-workspace (or --base <ref> for Inspector-only commit).
bash src/inspector/tools/local-ci.sh --full-workspace

# 7. Governed-surface pin check (must show +0 churn)
bash scripts/check-governed-surface-pin.sh
```

Note on `scripts/agent-lint.sh`: confirm `src/inspector/docs/catalog-vs-sdk.md` and `dev/plans/0.8.39/slice-68/plan.md` pass `scripts/agent-lint-md.sh` cleanly.

---

## 5. Independent Adversarial Review Checklist

Before merging Slice 68, the independent read-only adversarial reviewer must verify:

1. **Zero raw `fdbgc1.` leakage:** Grep `src/inspector/src/`, `src/inspector/assets/`, and test assertions; verify `graph_serving_as_of` never returns, logs, or echoes `fdbgc1.`, and rejects caller-supplied `fdbgc1.` strings immediately before engine invocation.
2. **Cursor binding & `D01` isolation:** Verify `GraphCursorEntry` checks `engine_scope`, `policy`, and full `request_fingerprint` (`seed_scope`, `seed_logical_id`, `direction`, `kind`, `depth`, `as_of`, `result_limit`, `max_work_units`, canonical `edge_predicates`, canonical `target_predicates`, `policy`), and that `switch_engine_scope` clears `graph_cursors` across **all** engine-backed ops (`graph_serving`, `lexical`, `serving`, `metrics`).
3. **No skipped targets on pagination:** Verify `next_cursor` is suppressed whenever `page_truncated == true` or `truncation_reason != Some(ResultLimit)`, while policy-withheld targets (`!policy.permits`) do not falsely stall pagination.
4. **F3 bounds & DoS resistance:** Verify `predicates.rs` rejects depth `> 2`, `> 8` group/`or` branches, `> 64` `in` items, `> 64` leaf terms, `> 512` bind values, `> 65_536` serialized bytes, non-finite floats, `u64 > i64::MAX`, `\0`/`\x1e` in keys/strings, heterogeneous `in`, and ordering ops on `Bool` before calling the engine.
5. **Zero-echo `WriteValidation`:** Verify `Failure::decode` rejects any `validation` field on `error != "invalid_range"`, rejects unknown keys, rejects non-`[a-z0-9_]{1,64}` tokens, and never echoes caller query/filter text.
6. **Confinement, CSP & read-only posture:** Verify `http.rs:123` CSP is unchanged, `model::confine` / `deny_network` / `deny_dense_writes()` are unchanged and pass `boundary_tests` with `metrics_snapshot()`, no write/mutation controls exist, and `wal_replication_mode` remains omitted from `catalog_scoped` / `metrics` UI claims.
7. **Scoped `metrics` `D01` & cold-open note:** Verify `Request::Metrics { scope: Some("alpha") }` returns `storage_gauges_available: false` and `null` for all store-wide SQLite gauges, and UI states clearly that counters/histograms are per-engine-handle in-process.
8. **CI model-free honesty:** Verify `src/inspector/tests/browser/parity-0839.mjs` passes strictly under `ci.yml`'s model-free build (`cargo build --locked -p fathomdb-inspector --bins --examples`) without skipping silently, while exercising live `serving()` `timings_ms` / `graph_frontier` when `INSPECTOR_QUALIFY_BINARY` is present.
9. **Pin & banner locks:** Verify `git diff` leaves `src/conformance/`, `scripts/governed-surface-pin.json`, `src/inspector/Cargo.toml`, and `src/inspector/README.md` (`0.8.38`) untouched.
10. **Catalog distinction:** Verify `src/inspector/docs/catalog-vs-sdk.md` accurately reflects `storage.rs` vs `fathomdb-engine/src/catalog.rs` and `disclosure.rs` / `operational.rs` / `scope.rs`.

---

## 6. Exit Criteria

- All 4 TDD commits landed on isolated worktree off `dev/0.8.39` with passing independent adversarial code review (zero open P0/P1 findings).
- All verification commands in § 4 green (`cargo test` default + `cached-cpu`, `agent-lint.sh`, `agent-typecheck.sh`, tooling & JS unit tests, browser smoke including `parity-0839.mjs`, `local-ci.sh --full-workspace`, and `check-governed-surface-pin.sh`).
- Zero `fdbgc1.` exposure, zero CSP/Landlock/`deny_dense_writes()` regressions, zero DB mocks, `+0` governed-surface pin churn, `src/inspector/README.md` remains at `0.8.38`.
