---
title: FathomDB 0.8.39 Slice 64 Plan — MCP F3 Predicates, Opt-In Orient Schema, Trace Diagnostics, and Zero-Echo WriteValidation
status: APPROVED
slice: 64
short_name: MCP-F3-PREDICATES-AND-PARITY
target_release: 0.8.39
adrs:
  - ADR-0.8.39-f3-property-predicate-in-and-bounded-or (#111)
  - ADR-0.8.39-governed-read-catalog (#112)
  - ADR-0.8.39-low-latency-observability-and-error-ergonomics (#110)
  - ADR-0.8.39-graph-neighbor-pagination-and-truthfulness (#113)
ledger_authority: seq-457
revision: FIX-1
date: 2026-12-24
---

# Slice 64 Plan — `MCP-F3-PREDICATES-AND-PARITY` (`seq-457`)

> **Status:** `DRAFT` (planning-only artifact; zero source, test, script, lockfile, or release-state edits made). Anchored to read-only checkout `/mnt/data/worktrees/fathomdb-0.8.39` (`dev/0.8.39` @ `d288bb7ad`, post-Slice-`52`). **Dependency gate:** re-verify line anchors in `src/rust/crates/fathomdb-mcp/tests/slice53_consumer_check.rs` after Slice `53` lands (absent at `d288bb7ad`), and pass independent `TIER_DEEP` adversarial review before starting TDD `RED`.
>
> **Filename note:** `ADR #111` on disk is [`ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md`](../../../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md) (not `f3-expanded-property-predicates.md`); `ADR #112` is [`ADR-0.8.39-governed-read-catalog.md`](../../../adr/ADR-0.8.39-governed-read-catalog.md).

---

## 1. Slice Goals, Non-Goals & Ground-Truth Audit (`d288bb7ad`)

### 1.1 Locked Goals (`seq-457`, `+0` Pin, `7`/`9` Tool Count Locked)

1. **Amend `ADR #111` §4.4 and expose bounded closed `F3` predicates on `search` and `expand`:**
   - Expose `SearchArgs.property_predicates` wired into `CanonicalSearch`, `search_filter()`, `ledger::canonical_search_owned_bytes()`, continuation and `response_id` hashing, and grouped/frozen/evidence `search` routes, preserving fail-closed `collapse` resource ceilings (`16,384 B` SQL/params and `49,152 B` preflight working bound) and `1 MiB` / `16 MiB` grouped continuation bounds.
   - Expose `ExpandArgs.edge_predicates` and `ExpandArgs.target_predicates` wired into `GraphExpandRequestV1::{with_edge_predicates, with_target_predicates}` and bound into `GraphCursorEntry` (in addition to engine `expand_request_digest` verification).
2. **Pareto-optimal `orient(include_schema: bool = false)`:**
   - Default omitted/`false`: **`0 bytes` added** to both structured JSON and compact text `orient` output (zero default context-budget growth, zero `hints_off_baseline.jsonl` impact, zero extra SQLite queries because `orient` already calls `read::catalog(engine)?` at `tools.rs:802`).
   - When `include_schema: true`: surface bounded `edge_kinds` (D01-scoped) and `property_keys` (store-level declared registry metadata, matching existing `orient.projections[]`) with exactness/truncation/time-cap flags preserved, enabling MCP agents to discover valid property keys and edge kinds before issuing `F3` predicates without adding an 8th read tool.
3. **Opt-in `TraceOut.{timings_ms, graph_frontier}` (`MR-043`-safe):**
   - Add `#[serde(skip_serializing_if = "Option::is_none")]` fields `timings_ms` and `graph_frontier` on `TraceOut`, plus opt-in `SearchArgs.include_timings: Option<bool>` (default `false`) so default `explain: false` and default `explain: true` outputs remain **`0 B` changed** and byte-identical to `fixtures/hints_off_baseline.jsonl` (1-indexed line `5`), `tests/determinism.rs`, and `tests/search.rs:323`.
4. **Static zero-echo `WriteValidation { field, reason }` plus `category` / `is_retryable` in `ToolError`:**
   - Surface static `'static` `(field, reason)` on `EngineError::WriteValidation` and `category` / `is_retryable` from `fathomdb_sdk::Error` in `ToolError::from_sdk()` (and `category` / `is_retryable` on ALL return paths of `ToolError::from_open()`, including the early `DatabaseNotFound` branch at `error.rs:473-475`), leaving adapter-synthesized errors untouched so `fixtures/hints_off_baseline.jsonl` 1-indexed line `8` stays byte-identical.
5. **Update contract docs, test suites, and release smoke script:**
   - Update `dev/adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md` §4.4, `dev/interfaces/mcp.md`, `dev/interfaces/mcp-tools.md` (well under the `51,200 B` cap), `tests/field_census.rs`, `tests/slice90_omission.rs`, `tests/slice53_consumer_check.rs` (once Slice `53` lands), add `tests/slice64_f3_and_parity.rs`, fix stale `edge.rs:306` `orient` description, and add `--with-fixture` mode to `scripts/release/smoke/mcp-stdio-smoke.py`.

### 1.2 Explicit Non-Goals

- **No 8th read tool:** `7` read-only / `9` write-enabled tool counts stay locked across `field_census.rs:191,223`, `lifecycle.rs:68`, `schema.rs:77,128`, `slice57_real_world_e2e.rs:320,540`, `mcp_write_safety.rs:93`, `protocol.rs:179,301`, `formats.rs:279`, `fetch_expand.rs:53`, `probe_3b_readonly_coexistence.rs:151`, and `scripts/release/smoke/mcp-stdio-smoke.py:13-21`.
- **No raw `fdbgc1.` cursor token leaks** on stdout, structured payloads, compact text, or error envelopes.
- **No `metrics_snapshot` MCP tool** (`ADR #110` remains SDK/CLI/Inspector-only).
- **No `0.8.39` version bump:** `fathomdb-mcp` and lockstep `src/python-mcp/` remain at `0.8.38` until Slice `80`.
- **No governed-surface pin updates (`+0` pin):** `src/conformance/governed-operation-parity.json` (`66`), `src/conformance/governed-surface-allowlist.json` (`110`), `scripts/governed-surface-pin.json` (`110`), `core` (`5`), `recovery_denylist` (`5`), `runtime_controls` (`2`), and `ErrorKind::ALL` (`50`) remain unchanged.
- **No DDL / migrations / new crates:** `SCHEMA_VERSION = 41` unchanged; `Cargo.lock` unchanged; `tests/manifest.rs` invariants preserved (`fathomdb-sdk` only FathomDB dep, zero `rusqlite`, `rmcp = "=3.9.0"`, `rmcp-macros = "=3.9.0"`, stdio-only, `rmcp` confined to `edge.rs` and `main.rs`).
- **No CE window/observation enablement or `use_graph_arm` exposure on MCP `search`.**
- **No DB mocking (`AGENTS.md` §10):** every integration test hits a real SQLite-backed `fathomdb_sdk::Engine`.

### 1.3 Verified Ground-Truth Anchors & Critical Traps at `d288bb7ad`

| Area | Verified Fact at `d288bb7ad` | Design Consequence |
| --- | --- | --- |
| Canonical `F3` JSON wire grammar | `src/rust/crates/fathomdb-engine/src/graph_expand/codec.rs:66-72,216-309` already defines the closed `PropertyPredicateWire` JSON shape: compare `{key, op, value}`, membership `{key, op: "in", values}`, group `{op: "and"\|"or", predicates}`. | Reuse this exact closed wire shape in MCP (zero divergent dialect). |
| Exact `F3` bounds | `src/rust/crates/fathomdb-engine/src/properties.rs:136-146,216-232,409-550`: `MAX_IN_LIST_CARDINALITY = 64`, `MAX_PREDICATE_DEPTH = 2`, `MAX_OR_BRANCHES = 8`, `MAX_GROUP_BRANCHES = 8`, `MAX_TOTAL_PREDICATE_TERMS = 64`, `MAX_TOTAL_PREDICATE_BIND_VALUES = 512`; no empty key, no `\0` or `\x1e`, finite `f64` (`-0.0 -> +0.0`), homogeneous `in` tags (`Int` vs `Float` distinct), `Bool` rejects `lt/lte/gt/gte`, empty `in`/`and`/`or` rejected. | Enforce the exact same bounds fail-closed in MCP before calling the engine, with static zero-echo error templates. |
| `u64 > i64::MAX` JSON float narrowing | `properties.rs:256-262` checks `n.as_i64()`, else falls back to `n.as_f64()` (which silently rounds integers `> i64::MAX` or `< i64::MIN`). | In MCP predicate parsing, reject JSON integers where `!n.is_f64() && n.as_i64().is_none()` (i.e., `u64 > i64::MAX`) fail-closed as `bad_argument` rather than silently rounding to `f64`. |
| `CanonicalSearch` baseline hash lock | `tests/hints_baseline.rs:113-128` pins exact serialized JSON strings for `CanonicalSearch` without `collapse`, `query_vector`, or `property_predicates` to derive `response_id` and `continuation`. | `CanonicalSearch.property_predicates` MUST carry `#[serde(skip_serializing_if = "Vec::is_empty")]` so empty predicates emit `0 B` and preserve historical handle hashes verbatim. |
| `MR-043` determinism trap on `timings_ms` | `tests/determinism.rs:50-53,69-88`, `tests/hints_baseline.rs:60-63` (`fixtures/hints_off_baseline.jsonl` 1-indexed line `5`), `tests/search.rs:323`, and `dev/interfaces/mcp-tools.md:25` run `explain: true` and forbid run-varying fields. `QueryTrace.timings_ms` is populated by `fusion_stage.rs:655,1358` whenever `explain = true`. | Gate `TraceOut.timings_ms` behind opt-in `SearchArgs.include_timings: Option<bool>` (default `false`); document narrow `MR-043` exemption for `include_timings: true`. Keep `ledger.rs:636` `update_trace` excluding `timings_ms` so grouped continuation replay never drifts. |
| `graph_frontier` on current MCP | `fathomdb-mcp/src/` never enables `use_graph_arm`; `fusion_stage.rs:656,1359` emits `graph_frontier: None` when `!use_graph_arm`. `GraphFrontierStats` (`search_types.rs:351-362`) is pure deterministic counts/bools. | Forwarding `explanation.trace.graph_frontier` with `skip_serializing_if = "Option::is_none"` emits `0 B` on every current baseline test while surfacing `graph_frontier` whenever the engine populates it (verified via unit test + hosted/grouped `SearchOutputView` test). |
| `collapse` `16,384 B` / `49,152 B` ceilings | `fathomdb-engine/src/collapse/sources.rs:170` and `packed_vector/grouped.rs:102,193` reject `sql_params_working_bytes > 16_384`; `collapse/sources.rs:241-284,311` already implements `add_predicate_working_bound` and rejects `upper > 49_152`. Both call `collapse::bound_error()` (`collapse/mod.rs:177-181`), returning `EngineError::InvalidArgument` (`ErrorKind::InvalidArgument` -> `invalid_request/bad_argument`, `detail: "InvalidArgumentError"`). | Charge nested `property_predicates` in `ledger::canonical_search_owned_bytes` (`ledger.rs:290-313`), preflight in `search_grouped` (`tools.rs:1401-1417`), and prove fail-closed behavior at both `16,384 B` and `49,152 B` ceilings with zero mutated session state or evicted `frozen_context`. |
| `GraphCursorEntry` & engine cursor binding | `graph_expand/execution.rs:1322-1330,2067-2077` hashes canonical `edge_predicates` and `target_predicates` into `expand_request_digest`; `graph_expand/cursor.rs:236-242` rejects mismatches with `PageErrorReason::CursorMismatch` (`ErrorKind::Page`). `session.rs:131-135` `GraphCursorEntry` currently stores only `{raw_cursor, validity_instant, frozen_handle}`. | Bind fixed 32-byte `edge_predicates_sha256` and `target_predicates_sha256` on `GraphCursorEntry` and check them in `tools.rs:3045-3062` BEFORE store acquisition, while retaining engine `verify_cursor` as backstop. |
| `orient` `property_keys` scope posture | `fathomdb-engine/src/catalog.rs:691-758,909-917` scopes `edge_kinds` by `ScopePolicy` (`D01`), `ReadView::default()`, `200`-item cap, byte budget, and deadline. `catalog.rs:500-617` reads `property_keys` from `_fathomdb_projection_registry` (store-level declared schema metadata, identical posture to `orient.projections[]`). | Explicitly label `edge_kinds` as D01-scoped and `property_keys` as store-level declared projection keys (never exposing record rows or unauthorized tenant kinds/counts). |
| `hints_off_baseline.jsonl` error row | 1-indexed line `8` (`fetch` item errors) holds only adapter-synthesized `not_found` and `unsupported_ref`, which never pass through `ToolError::from_sdk()` or `ToolError::from_open()`. | Populate `category`, `is_retryable`, and `validation` exclusively inside `from_sdk()` (and `category`/`is_retryable` on all return paths of `from_open()`) with `skip_serializing_if = "Option::is_none"` -> `0 B` delta on `hints_off_baseline.jsonl`. |
| `INSTRUCTIONS_READ_ONLY` byte cap | `edge.rs:36-43,464-468`: `INSTRUCTIONS_READ_ONLY` is `1,125 B` / `1,200 B` cap (`75 B` headroom); `INSTRUCTIONS_READ_WRITE` is `880 B` / `1,200 B` cap (`320 B` headroom). | Keep any instruction tweak strictly within `1,200 B`; put full predicate schema in `inputSchema` and `tool` descriptions (`edge.rs:306,321,351`). |
| Stale `edge.rs:306` description | `edge.rs:306` still reads `"Kind enumeration and counts are reported as unavailable."` despite Slice `40` adopting `read::catalog()`. | Fix `edge.rs:306` alongside `orient.include_schema`. |
| Interface doc size cap | `dev/interfaces/mcp.md` is `20,732 B` (`30,468 B` headroom); `dev/interfaces/mcp-tools.md` is `19,656 B` (`31,544 B` headroom) under the `51,200 B` cap. | Plenty of headroom; keep updates tight and verify `wc -c <= 51200`. |
| `slice53_consumer_check.rs` absence | `src/rust/crates/fathomdb-mcp/tests/slice53_consumer_check.rs` is specified by `dev/plans/0.8.39/slice-53/plan.md:362,424` and does not exist yet at `d288bb7ad`. | Execute Slice `53` first, or verify presence on base branch before flipping its temporary `property_predicates` rejection check to positive + adversarial `F3` assertions. |

---

## 2. Detailed Design & Wire Contracts

### 2.1 Closed `F3` Property Predicate Wire Schema & Validation (`shape.rs`, `tools.rs`, `ledger.rs`)

Add a closed predicate module (either in `shape.rs` or a new pure, `rmcp`-free, I/O-free module `src/rust/crates/fathomdb-mcp/src/predicates.rs` wired from `lib.rs` — recommended so `shape.rs` stays focused and `tests/manifest.rs` stays trivially green).

#### Exact JSON Wire Schema (matches `graph_expand/codec.rs:66-72`)

```json
// 1. Scalar comparison leaf (closed: additionalProperties = false)
{ "key": "tier", "op": "eq" | "ne" | "lt" | "lte" | "gt" | "gte", "value": "gold" | 42 | 3.5 | true }

// 2. Homogeneous scalar membership leaf (closed: additionalProperties = false)
{ "key": "tag", "op": "in", "values": ["a", "b"] }

// 3. Bounded boolean group (closed: additionalProperties = false)
{ "op": "and" | "or", "predicates": [ /* nested leaf or group */ ] }
```

#### Rust Input & Canonical Types

- **Input schema (`PropertyPredicateArg`):**
  - Implement `Deserialize` (rejecting `null`, missing fields, unknown keys, non-string keys, `op` outside closed set, `u64 > i64::MAX`, non-finite numbers, arrays/objects/null as scalar values) and `JsonSchema` (emitting a Draft 2020-12 `oneOf` of the three closed object variants with `additionalProperties: false`, `minItems`/`maxItems` matching `1..=64` on `values` and `1..=8` on `predicates`). Verify compilation via `tests/schema.rs` (`jsonschema::Draft::Draft202012`).
  - Field deserializers on `SearchArgs` (`property_predicates: Option<Vec<PropertyPredicateArg>>`) and `ExpandArgs` (`edge_predicates`, `target_predicates: Option<Vec<PropertyPredicateArg>>`) reject explicit JSON `null` via a helper mirroring `deserialize_collapse_arg` / `deserialize_query_vector_arg` (`tools.rs:377-389`).
  - Explicit empty list `[]`: allowed as a no-op (matching `attributes: {}` in `tests/direct_filters.rs:171`), normalized to empty `Vec` (`skip_serializing_if = "Vec::is_empty"` in `CanonicalSearch`).
- **Canonical validated representation (`CanonicalPropertyValue`, `CanonicalPropertyPredicate`):**
  - `CanonicalPropertyValue`: `String(String) | Int(i64) | FloatBits(u64) | Bool(bool)`.
    - `FloatBits` stores canonical finite `f64` with `-0.0` normalized to `+0.0` (`0.0_f64.to_bits()`), guaranteeing exact `Eq`/`Ord` without NaN hazards.
    - Custom `Serialize` emits JSON `String` / `i64` / `f64` (`serde_json::Number::from_f64`) / `bool` — keeping `Int(1)` (`1`) and `FloatBits(1.0_f64.to_bits())` (`1.0`) JSON-distinct.
    - Explicit discriminant ordering: `String` (`1`, byte order) < `Int` (`2`, numeric) < `FloatBits` (`3`, `total_cmp`) < `Bool` (`4`, `false < true`), matching `properties.rs:386-391,614-620`.
  - `CanonicalPropertyPredicate`:
    - `Compare { key: String, op: CanonicalComparisonOp, value: CanonicalPropertyValue }`
    - `In { key: String, values: Vec<CanonicalPropertyValue> }` (canonicalized: `-0.0 -> +0.0`, sorted canonically, deduplicated — raw count `1..=64` checked **before** dedup!)
    - `And(Vec<CanonicalPropertyPredicate>)` (raw branch count `1..=8` checked before canonical sort+dedup!)
    - `Or(Vec<CanonicalPropertyPredicate>)` (raw branch count `1..=8` checked before canonical sort+dedup!)
  - Validation checks enforced **before** store acquisition (`validate_property_predicate_list`):
    1. Top-level implicit `AND` is depth `0`; first `And`/`Or` is depth `1`; nested `And`/`Or` is depth `2`; depth `>= 3` fails with `bad_argument`.
    2. `values.len()` in `1..=64` (raw); all items in one `in` share exact variant tag (`Int` vs `FloatBits` rejected as heterogeneous).
    3. Group `predicates.len()` in `1..=8` (raw); empty `and`/`or` rejected.
    4. Total leaf (`Compare` + `In`) count `<= 64`; total raw bind values summed across all leaves `<= 512` (checked before dedup).
    5. Key non-empty, no `\0` or `\x1e`, and `key.len() <= 65_536` (defense-in-depth cap stricter than `properties.rs:216-218`; string values remain bounded by `CONTEXT_MAX_BYTES = 64 KiB` on frozen contexts at `frozen_read.rs:23,190` and `collapse` `49,152 B` ceilings); string values contain no `\0` or `\x1e`.
    6. `Bool` rejects `lt`, `lte`, `gt`, `gte`.
    7. Float values must be finite; integers outside `i64::MIN..=i64::MAX` are rejected fail-closed.
    8. Zero caller data echoed in any error message (static template only, matching `CanonicalQueryVector::validate` at `shape.rs:209`).
  - **Canonical serialization & hashing (`P2-3`):**
    - Canonicalize recursively matching `properties.rs:645-700`: encode each node as unwrapped prefix-free tag-led bytes (`encode_predicate_node_v2`: `0x01`/`0x02`/`0x03`/`0x04` + length-prefixed strings inside, with NO outer per-node length prefix), sort+dedup `In.values`, sort+dedup children of `And`, `Or`, and the top-level list directly on those raw node byte buffers (`encoded.sort(); encoded.dedup();`), emitting a `u32` count prefix only for the list.
    - Result: reordered equivalent predicates (e.g. `{"op":"in","values":["b","a"]}` vs `["a","b"]`, `-0.0` vs `+0.0`, reordered sibling `or` branches) produce **identical** `CanonicalSearch` JSON, `response_id`, `continuation`, and `GraphCursorEntry` SHA-256 digests!
    - Distinct trees (e.g. `and([p, q])` vs `or([p, q])`, `Int(1)` vs `Float(1.0)`, `eq` vs `in([v])`, `edge_predicates` vs `target_predicates`) produce **distinct** digests!
  - **Conversion to SDK (`to_sdk_predicates`):** maps 1:1 to `Vec<fathomdb_sdk::PropertyPredicate>` (`PropertyComparisonOp`, `PropertyValue`).

#### Wiring Into `search`, `ledger.rs`, and `collapse` Ceilings

1. **`shape.rs:331-354` (`CanonicalSearch`):** add (`CanonicalSearch` derives `Serialize` only, matching `include_superseded`/`include_inactive`):

   ```rust
   /// Canonicalized closed F3 property predicates; omitted when empty to preserve
   /// historical `hints_off_baseline.jsonl` handle hashes.
   #[serde(skip_serializing_if = "Vec::is_empty")]
   pub property_predicates: Vec<CanonicalPropertyPredicate>,
   ```

2. **`tools.rs:2021-2044` (continuation call allowlist):** add `&& args.property_predicates.is_none()` so passing `property_predicates` (including `null`) with `continuation` fails closed with `invalid_request/bad_argument`.
3. **`tools.rs:944-960` (`search_filter`):** include `|| !canonical.property_predicates.is_empty()` in `any` and assign `filter.property_predicates = to_sdk_predicates(&canonical.property_predicates)`. All six execution paths (`search_grouped` frozen/text/hybrid at `tools.rs:1492,1545,1555` and ungrouped frozen/text/hybrid at `tools.rs:2231,2281,2290`) automatically inherit `F3` predicates through `search_filter(&request)`.
4. **`ledger.rs:290-313` (`canonical_search_owned_bytes`):** add recursive `property_predicate_owned_bytes(pred: &CanonicalPropertyPredicate) -> usize`:
   - `CanonicalSearch.property_predicates.capacity() * size_of::<CanonicalPropertyPredicate>()`
   - For `Compare`: `key.capacity()` + (`s.capacity()` if `CanonicalPropertyValue::String(s)`)
   - For `In`: `key.capacity()` + `values.capacity() * size_of::<CanonicalPropertyValue>()` + sum of `s.capacity()`
   - For `And(children)` / `Or(children)`: `children.capacity() * size_of::<CanonicalPropertyPredicate>()` + recursive sum
   - Use `saturating_add` / `saturating_mul` consistently (no overflow).
   - Effect: both `search_grouped` phase admission (`tools.rs:1401-1417`, `16 MiB` envelope) and `session::put_grouped_continuation` (`session.rs:380-405`, `1 MiB` per entry / `16 MiB` session-wide LRU) accurately charge nested predicate heap capacities **before** allocating output or evicting existing handles.
5. **Fail-closed `collapse` ceiling handling (`16,384 B` / `49,152 B` & `1 MiB` / `16 MiB`, `P1-1`):**
   - `collapse/sources.rs:301-313` enforces `upper <= 49_152 B` (`add_predicate_working_bound` at `:241-284`); `collapse/sources.rs:170` and `packed_vector/grouped.rs:102,193` enforce `sql_params_working_bytes <= 16_384 B`.
   - When exceeded, the engine returns `collapse::bound_error()` (`EngineError::InvalidArgument`, `collapse/mod.rs:177-181`), which `ToolError::from_sdk()` maps to `invalid_request/bad_argument` (`detail: "InvalidArgumentError"`, `category: "caller"`, `is_retryable: false`).
   - Because `search_grouped` defers `put_frozen_context` (`tools.rs:1980-1987`) and `put_grouped_continuation` (`tools.rs:1960-1976`) until after execution and shaping succeed, a ceiling refusal leaves session handles, existing `frozen_context`, and live byte counters completely untouched.
   - Verify **every** ceiling explicitly with exact reachable witnesses in `tests/slice64_f3_and_parity.rs` and unit tests:
     - **Case A (`49,152 B` preflight bound):** `property_predicates` payload crossing `49,152 B` preflight bound (e.g. multiple large `String` values inside `in` under `collapse`) -> fails closed with `bad_argument` (`InvalidArgumentError`).
     - **Case B (`16,384 B` `sql_params_working_bytes` bound with `upper <= 49,152 B`):** `4` `In` predicates × `64` **distinct** `1–2 B` ASCII strings (`256` binds `<= 512`; `size <= 4,676 <= 5,120`, so `upper = 45,600 <= 49,152` passes preflight, while `params` reaches `262–263` `Value`s with `Vec::capacity()` doubling to `512 * 32 = 16,384 B` + `sql.capacity() >= 2 KiB` > `16,384 B` at `collapse/sources.rs:170` / `packed_vector/grouped.rs:102,193`) -> fails closed with `bad_argument` (`InvalidArgumentError`).
     - **Case C1 (`16 MiB` grouped envelope pre-acquire cap at `tools.rs:1409`):** `>= ~8 MiB` `property_predicates` payload (where `retained + planned + scratch > 16 MiB`) fails closed **before** acquiring the store or evicting existing entries.
     - **Case C2 (`1 MiB` per-entry grouped continuation cap at `session.rs:403`):** direct unit test on `session::put_grouped_continuation` with nested `property_predicates` pushing `canonical_search_owned_bytes > 1 MiB` (since `collapse/sources.rs:311` already rejects `property_predicates` > `5,120 B` on live DB `collapse` calls), proving `put_grouped_continuation` refuses without evicting existing entries.
6. **Grouped `search` + `F3` + `frozen_context` / `evidence_ref`:** verify `search_with_evidence` freezes `property_predicates` via `0x50 0x02` (`ADR #111` §2) and grouped continuation replay reuses exact predicates from `entry.args.property_predicates` without mutating handles.

#### Wiring Into `expand` and `GraphCursorEntry`

1. **`tools.rs:317-349` (`ExpandArgs`):** add `edge_predicates: Option<Vec<PropertyPredicateArg>>` and `target_predicates: Option<Vec<PropertyPredicateArg>>` (explicit `null` rejected).
2. **`session.rs:131-135` (`GraphCursorEntry`):** add fixed-size digests:

   ```rust
   #[derive(Clone, Debug)]
   pub(crate) struct GraphCursorEntry {
       pub(crate) raw_cursor: String,
       pub(crate) validity_instant: i64,
       pub(crate) frozen_handle: Option<String>,
       pub(crate) edge_predicates_sha256: [u8; 32],
       pub(crate) target_predicates_sha256: [u8; 32],
   }
   ```

   Domain-separated digest: `SHA-256("fathomdb.mcp.graph-cursor-preds.v1\0" || canonical_predicates_bytes)` (fixed `32 B` each; zero unbounded memory in `graph_cursors` LRU).
3. **`tools.rs:3045-3062` (`expand` cursor check):** compute `(edge_sha256, target_sha256)` after validating predicates. When `cursor` is supplied:
   - Unknown, evicted, or cross-scope handle -> `ToolError::not_found()` (existing nondisclosing behavior).
   - `args.frozen_context != entry.frozen_handle` -> `ToolError::bad_argument(...)` (existing).
   - `edge_sha256 != entry.edge_predicates_sha256 || target_sha256 != entry.target_predicates_sha256` -> fail closed with `ToolError::bad_argument("edge_predicates and target_predicates must match the predicates bound to cursor on expand")` **before** calling `ctx.acquire(...)` or touching the engine.
   - Note: engine `verify_cursor` (`graph_expand/cursor.rs:236-242`) remains the authoritative backstop for `direction`, `max_depth`, `limit`, `edge_kinds`, `target_kinds`, and predicates.
4. **`tools.rs:3124-3138`:** chain `.with_edge_predicates(to_sdk_predicates(&edge_preds)).with_target_predicates(to_sdk_predicates(&target_preds))` onto `GraphExpandRequestV1`.
5. **`tools.rs:3338-3342`:** persist `(edge_sha256, target_sha256)` in `GraphCursorEntry` whenever `output.next_cursor.is_some()`.
6. **Budget-drop invariant (`tools.rs:3243-3246`):** unchanged — if `max_tokens` drops targets, `complete: false`, `bound: "budget"`, `next_cursor: None`.
7. **Zero `fdbgc1.` leaks:** never echo `raw_cursor` in outputs or errors.

### 2.2 Pareto-Optimal `orient(include_schema: bool = false)` (`tools.rs`, `output.rs`, `edge.rs`)

- **`OrientArgs` (`tools.rs:138-146`):** add:

  ```rust
  /// Include bounded `edge_kinds` (D01-scoped) and `property_keys` (store-level
  /// declared projection keys) from `read.catalog()`. Defaults to false (0 bytes
  /// added when omitted). Null is invalid.
  #[serde(default, deserialize_with = "deserialize_search_view_flag")]
  #[schemars(with = "bool", default = "bool::default")]
  pub include_schema: Option<bool>,
  ```

- **`output.rs`:** add:

  ```rust
  #[derive(Clone, Debug, Serialize, JsonSchema)]
  pub struct CatalogPropertyKeyOut {
      pub entity_class: String,
      pub key: String,
      pub name_complete: bool,
      pub declared_filterable: bool,
      pub declared_searchable: bool,
  }

  #[derive(Clone, Debug, Serialize, JsonSchema)]
  pub struct CatalogPropertyKeysOut {
      pub status: CatalogStatusWord,
      pub exact: bool,
      pub time_capped: bool,
      pub items: Vec<CatalogPropertyKeyOut>,
  }

  #[derive(Clone, Debug, Serialize, JsonSchema)]
  pub struct OrientSchemaOut {
      pub edge_kinds: CatalogKindsOut,
      pub property_keys: CatalogPropertyKeysOut,
  }
  ```

  Add to `OrientOutput` (`output.rs:364-378`):

  ```rust
  /// Opt-in schema discovery payload populated only when `include_schema: true`.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub schema: Option<OrientSchemaOut>,
  ```

- **Population (`tools.rs:768-886`):**
  - When `args.include_schema.unwrap_or(false)` is `false`: `schema: None` (`0 B` serialized in both structured JSON and compact text!).
  - When `true`:
    - `edge_kinds_exact = read.catalog.edge_kinds_complete && !read.catalog.time_capped`; populate `CatalogKindsOut` from `read.catalog.edge_kinds` (D01-scoped per `catalog.rs:691-758,909-917`).
    - `property_keys_exact = read.catalog.property_keys_complete && !read.catalog.time_capped`; populate `CatalogPropertyKeysOut` from `read.catalog.property_keys` (store-level declared registry metadata per `catalog.rs:500-617`, matching `orient.projections[]`).
    - Status is `Available` iff `exact`, else `Partial`.
- **Compact rendering (`render_orient`, `tools.rs:757-765`):** only when `let Some(schema) = &output.schema`, append:
  - `\nedge_kinds: <compact JSON>`
  - `\nproperty_keys: <compact JSON>`
- **Stale doc fix:** update `edge.rs:306` (`orient` description) to remove `"Kind enumeration and counts are reported as unavailable."` and document `kinds`, `counts`, and opt-in `include_schema`. Update `edge.rs:86` (`unknown_argument_remedy("orient")`) to `"pass store and optionally include_schema and hints"`.
- **`not_in_this_release`:** remains `["verdict"]`.

### 2.3 Opt-In `TraceOut.{timings_ms, graph_frontier}` (`output.rs`, `tools.rs`, `grouped.rs`)

- **`SearchArgs` (`tools.rs:208-271`):** add:

  ```rust
  /// Include non-deterministic per-stage wall-clock `explanation.trace.timings_ms`
  /// when `explain: true` and `mode: "hybrid"`. Defaults to false (preserves
  /// MR-043 determinism). Null is invalid.
  #[serde(default, deserialize_with = "deserialize_search_view_flag")]
  #[schemars(with = "bool", default = "bool::default")]
  pub include_timings: Option<bool>,
  ```

  - Validation rules:
    - `include_timings` rejected on continuation calls (`tools.rs:2021-2044`).
    - `include_timings: true` with `explain != Some(true)` or `mode == SearchMode::Text` fails closed with `invalid_request/bad_argument` (never silently ignored).
    - `include_timings` is **not** stored in `CanonicalSearch` (zero change to `CanonicalSearch` JSON, `response_id`, `continuation`, or `hints_off_baseline.jsonl`).
- **`output.rs:441-455` (`TraceOut`):** add inline `Copy` structs mirroring `search_types.rs:351-362,479-491`:
  - `QueryTimingsOut`: `embed_wait_ms`, `embed_compute_ms`, `fts_node_ms`, `fts_edge_ms`, `vec_phase1_bit_ms`, `vec_phase2_f32_ms`, `graph_arm_ms`, `fusion_ms`, `rerank_ms`, `snapshot_wait_ms`, `total_tx_ms` (all `f64`).
  - `GraphFrontierStatsOut`: `seeds_considered: u32`, `seeds_resolved: u32`, `frontier_nonempty: bool`, `graph_candidates_emitted: u32`, `bound_reached: bool`.
  - On `TraceOut`:

    ```rust
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timings_ms: Option<QueryTimingsOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph_frontier: Option<GraphFrontierStatsOut>,
    ```

- **`tools.rs:962-979` (`trace_out(explanation: &Explanation, include_timings: bool)`):**
  - `timings_ms: include_timings.then_some(explanation.trace.timings_ms).flatten().map(QueryTimingsOut::from)`
  - `graph_frontier: explanation.trace.graph_frontier.map(GraphFrontierStatsOut::from)`
- **Call sites (`P2-2`):** add explicit `include_timings: bool` parameter to `search_grouped` (`tools.rs:1378`, called from `tools.rs:2166`, because `search_grouped` does not receive `args`) and update both `search_grouped` (`tools.rs:1653`) and `search` (`tools.rs:2362`) to pass `include_timings` (always `false` on continuation calls).
- **`grouped.rs`:** `SearchOutputView` / `ExplanationView` (`grouped.rs:231-262`) borrows `&TraceOut` directly, so structured and compact text views emit `timings_ms` / `graph_frontier` identically when `Some` and omit them (`0 B`) when `None`. `retained_grouped_page_bytes` (`grouped.rs:921-924`) uses `size_of::<TraceOut>()`, automatically covering both inline `Copy` fields.
- **`ledger.rs:636-650` (`update_trace`):** **do not** hash `timings_ms` into `compute_stable_material` (wall-clock variance would break grouped replay). Document this invariant with a one-line comment at `update_trace`.
- **Budget safety:** `timings_ms` is opt-in and runs inside `shape_search_page` / `shape_grouped_page`, so budget trimming still accounts for its exact bytes.

### 2.4 Static Zero-Echo `WriteValidation { field, reason }` + `category` / `is_retryable` (`error.rs`)

- **Struct & fields in `src/rust/crates/fathomdb-mcp/src/error.rs:28-49`:**

  ```rust
  /// Static-only zero-echo payload for SDK `EngineError::WriteValidation`.
  #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
  pub struct WriteValidationDetail {
      /// Static schema/contract field name, when attributed (`Option<&'static str>`).
      #[serde(skip_serializing_if = "Option::is_none")]
      pub field: Option<&'static str>,
      /// Static machine-readable constraint identifier (`&'static str`).
      pub reason: &'static str,
  }
  ```

  Add to `ToolError`:

  ```rust
  /// SDK error category (`transient | caller | capacity | fatal`) when mapped from the SDK.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub category: Option<&'static str>,
  /// Whether retrying the SDK error may succeed (`category` is `transient` or `capacity`).
  #[serde(skip_serializing_if = "Option::is_none")]
  pub is_retryable: Option<bool>,
  /// Static zero-echo field/reason details for `WriteValidationError` only.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub validation: Option<WriteValidationDetail>,
  ```

- **Population rules (`P1-2`, `P2-1`):**
  - `ToolError::new(...)`: initializes `category: None`, `is_retryable: None`, `validation: None` (keeps adapter-synthesized errors including `fixtures/hints_off_baseline.jsonl` 1-indexed line `8` byte-identical).
  - `ToolError::from_sdk()` (`error.rs:500-544`): attaches `detail: Some(kind.name())`, `category: Some(error.category().as_str())`, `is_retryable: Some(error.is_retryable())`, and when `matches!(error, SdkError::Engine(EngineError::WriteValidation { .. }))`, attaches `validation: Some(WriteValidationDetail { field, reason })` using the `'static` references directly (compile-time guarantee of zero caller-data echo).
  - `ToolError::from_open()` (`error.rs:471-497`): attaches `category: Some(error.category().as_str())` and `is_retryable: Some(error.is_retryable())` on **ALL** return paths — including the early `ErrorKind::DatabaseNotFound` branch at `error.rs:473-475` (`category: "caller", is_retryable: false`) as well as `:496` (e.g., `database_locked` -> `category: "transient", is_retryable: true`).
  - `ToolError::render_fields()` (`error.rs:546-599`): append space-prefixed `category=<json_str>`, `is_retryable=<bool>`, and `validation=<compact_json>` when `Some`.
  - **Actuate vs `put_latest_state` (`P1-2`):** `actuate` with `PutCanonicalNode` / `PutDerivedNode` / `PutDerivedEdge` and invalid `properties` hits `validate_property_map(props)?` (`actuation.rs:472,477`) before savepoint/refusal mapping, routing `SdkError::Engine(EngineError::WriteValidation { field, reason })` straight into `ToolError::from_sdk()` (`detail: "WriteValidationError"`, `category: "caller"`, `is_retryable: false`, `validation: { field?, reason }`). By contrast, `put_latest_state` maps validation failures into `ActuationReceiptV1 { outcome: Refused }` -> `map_refusal()` (`actuate.rs:314-329`), which stays zero-echo adapter `bad_argument` with `detail: None, category: None, is_retryable: None, validation: None`.

---

## 3. File-by-File Edit Surface

| File | Exact Change |
| --- | --- |
| `dev/adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md` | Amend §4.4 (line `71`) citing `seq-457` and Slice `64` (closed bounded `F3` predicates exposed on MCP `search` and `expand`, preserving `7`/`9` tool counts and `collapse` ceilings). |
| `src/rust/crates/fathomdb-mcp/src/predicates.rs` *(new, pure, zero `rmcp`)* | `PropertyPredicateArg` (closed `Deserialize` + Draft 2020-12 `JsonSchema`), `CanonicalComparisonOp`, `CanonicalPropertyValue`, `CanonicalPropertyPredicate`, full validation/bounds/canonicalization, `canonical_predicates_sha256`, `to_sdk_predicates`, `property_predicate_owned_bytes`, plus `proptest` round-trip/canonicalization/bound tests. |
| `src/rust/crates/fathomdb-mcp/src/lib.rs` | Register `mod predicates;`. |
| `src/rust/crates/fathomdb-mcp/src/shape.rs` | Add `#[serde(skip_serializing_if = "Vec::is_empty")] pub property_predicates: Vec<CanonicalPropertyPredicate>` to `CanonicalSearch` (`:331-354`). |
| `src/rust/crates/fathomdb-mcp/src/ledger.rs` | Charge nested predicates in `canonical_search_owned_bytes` (`:290-313`); note `timings_ms` exclusion at `update_trace` (`:636-650`); update test literal (`:1306-1321`) + add nested predicate byte-accounting test. |
| `src/rust/crates/fathomdb-mcp/src/session.rs` | Bind `edge_predicates_sha256` and `target_predicates_sha256` on `GraphCursorEntry` (`:131-135`, test at `:977-1024`); update `CanonicalSearch` literal (`:684-699`). |
| `src/rust/crates/fathomdb-mcp/src/output.rs` | Add `CatalogPropertyKeyOut`, `CatalogPropertyKeysOut`, `OrientSchemaOut`, `OrientOutput.schema` (`:364-378`); add `QueryTimingsOut`, `GraphFrontierStatsOut`, `TraceOut.{timings_ms, graph_frontier}` (`:441-455`). |
| `src/rust/crates/fathomdb-mcp/src/error.rs` | Add `WriteValidationDetail`, `ToolError.{category, is_retryable, validation}`, wire `from_sdk()` (`:500-544`), `from_open()` (`:471-497`, incl. early `DatabaseNotFound` branch at `:473-475`), `render_fields()` (`:546-599`), and unit tests (`:698-752`). |
| `src/rust/crates/fathomdb-mcp/src/tools.rs` | Update `OrientArgs` (`:138-146`), `SearchArgs` (`:208-271`), `ExpandArgs` (`:317-349`), `render_orient` (`:688-766`), `orient` (`:768-886`), `search_filter` (`:944-960`), `trace_out` (`:962-979`), `search_grouped` signature + body (`:1378,1401-1417,1653`), `search` (`:2021-2044,2130-2166,2362`), `expand` (`:3045-3062,3124-3138,3338-3342`), and unit test literals (`:3680-3694,3751-3810`, plus `ToolError` literals at `:3869,3879`). |
| `src/rust/crates/fathomdb-mcp/src/grouped.rs` | Update test literals (`:988,1057,1157-1171`) and add `SearchOutputView` vs owned `SearchOutput` byte-equality test with `timings_ms` and `graph_frontier` populated. |
| `src/rust/crates/fathomdb-mcp/src/seams.rs` | Update `CanonicalSearch` literal (`:558`). |
| `src/rust/crates/fathomdb-mcp/src/edge.rs` | Fix stale `orient` description (`:306`), update `orient`/`search`/`expand` descriptions (`:306,321,351`) and `unknown_argument_remedy("orient")` (`:86`; `:87` & `:89` are already generic); keep `INSTRUCTIONS_READ_ONLY <= 1200 B` (`:466`). |
| `src/rust/crates/fathomdb-mcp/tests/field_census.rs` | Add exact leaves for `error.{category,is_retryable,validation.field,validation.reason}`, `orient` `schema.{edge_kinds.*,property_keys.*}`, and `search` `explanation.trace.{timings_ms.*,graph_frontier.*}` (incl. census table text at `:86`). Keep `7`/`9` tool counts (`:191,223`). |
| `src/rust/crates/fathomdb-mcp/tests/slice90_omission.rs` | Flip `search.property_predicates` (`:38-49`) from `unknown_argument` rejection to positive + adversarial `F3` checks; **KEEP** `expand.property_predicates` (`:50-60`) rejecting as `unknown_argument` (`P2-2`), adding separate positive/adversarial checks for `expand.{edge_predicates, target_predicates}`, plus `orient` default `schema` absent & `include_schema: true` present (`:19-35,72-112`). |
| `src/rust/crates/fathomdb-mcp/tests/slice53_consumer_check.rs` | *(Post-Slice-53)* Flip temporary `search.property_predicates` rejection check to positive + adversarial `F3` coverage, verify `orient(include_schema=true)` and `actuate` `WriteValidation` static `(field, reason)` + `category`/`is_retryable`. |
| `src/rust/crates/fathomdb-mcp/tests/slice64_f3_and_parity.rs` *(new)* | Full real-DB differential & adversarial integration suite (see §4). |
| `dev/interfaces/mcp.md` | Update `target_release: 0.8.39` + prose (`:12`, verified safe by `check-public-doc-truth.py` and `check-dev-hygiene.sh`), continuation allowlist (`:98-100`, adding `property_predicates` & `include_timings`), §3 (`property_predicates` ledger charge & `GraphCursorEntry` binding), §4 (`category`, `is_retryable`, `validation.{field,reason}`). Verify `<= 51,200 B`. |
| `dev/interfaces/mcp-tools.md` | Replace lines `240-245` exclusion with active `F3` contract; add `orient(include_schema?)`, `search(include_timings?)` + `MR-043` opt-in exemption, `expand(edge_predicates?, target_predicates?)`, compact grammar lines (`:41` optional `edge_kinds: j`/`property_keys: j`, `:47` & `:51` `[category=q] [is_retryable=<bool>] [validation=j]`), and updated field census table. Verify `<= 51,200 B`. |
| `scripts/release/smoke/mcp-stdio-smoke.py` | Add optional `--with-fixture <sqlite_path>` (and `--store-name`, default `"fixture"`) preserving default zero-fixture behavior; run `orient(include_schema=true)`, `F3` `search` (positive + invalid empty `in`), `search(explain=true, include_timings=true)`, `expand` with predicates + zero `fdbgc1.` leak check, and before/after DB/WAL/SHM SHA-256 invariance. |

---

## 4. TDD `RED -> GREEN` Commit Sequence & Verification Commands

Create an isolated worktree under `/mnt/data/worktrees/fathomdb-0.8.39-s64` off post-Slice-`53` (or post-Slice-`52` if sequenced earlier, noting `slice53_consumer_check.rs` dependency) `dev/0.8.39` (`AGENTS.md` §7; one writer per checkout).

### 4.1 Commit Sequence

1. **Commit 1 (`W64-1`) — `ADR #111` §4.4 amendment + pure `predicates.rs` + `ledger.rs` accounting (RED -> GREEN):**
   - **RED:** `proptest` + unit tests in `predicates.rs` covering:
     - Closed JSON deserialization rejecting `null`, unknown keys, missing keys, `u64 > i64::MAX`, non-finite numbers, arrays/objects as scalars, `Bool` with `lt/lte/gt/gte`, empty `in`/`and`/`or`, heterogeneous `in` (including `[1, 1.0]`), `> 64` `in` items (raw before dedup), `> 8` group branches (raw before dedup), nesting depth `3`, `> 64` total leaves, `> 512` total binds, empty/NUL/`\x1e`/oversized keys, string NUL/`\x1e`, with **zero** caller sentinel echo in error messages.
     - Canonical equivalence: `-0.0` vs `+0.0`, reordered `in` lists, duplicate `in` items, reordered `and`/`or`/top-level siblings yield identical JSON and SHA-256; distinct trees (`and` vs `or`, `Int(1)` vs `Float(1.0)`, `eq` vs `in([v])`) yield distinct hashes.
     - `ledger::canonical_search_owned_bytes` test proving nested `In`, `And`, `Or`, and `String` capacities are fully charged, and `CanonicalSearch` with empty `property_predicates` serializes identically to the pre-Slice-`64` string in `hints_baseline.rs:114,127`.
     - `session.rs` `GraphCursorEntry` binding test verifying distinct `edge_predicates_sha256` / `target_predicates_sha256` stay isolated and `32 B` fixed.
   - **GREEN:** Amend `ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md` §4.4; implement `predicates.rs`, `shape.rs`, `ledger.rs`, and `session.rs` field additions.

2. **Commit 2 (`W64-2`) — `orient(include_schema)`, `TraceOut.{timings_ms, graph_frontier}`, and `ToolError` `WriteValidation`/`category`/`is_retryable` (RED -> GREEN):**
   - **RED:**
     - `error.rs` unit tests for `WriteValidation { field: Some("properties"), reason: "invalid_property_key" }`, `WriteValidation { field: None, reason: "..." }`, `category`/`is_retryable` across `Overloaded` (`"capacity"`, `true`), `DatabaseLocked` via `from_open` (`"transient"`, `true`), `ScopeViolation` (`"caller"`, `false`), `ReadOnly` (`"caller"`, `false`), verifying zero caller sentinel echo and `None` on adapter-synthesized `not_found` / `unsupported_ref`.
     - `grouped.rs` test asserting `SearchOutputView` JSON equals owned `SearchOutput` JSON with `timings_ms: Some(...)` and `graph_frontier: Some(...)`.
     - `tools.rs` compact render tests for `orient(include_schema=false)` (0 B delta) vs `orient(include_schema=true)` (`edge_kinds:` + `property_keys:`) and `TraceOut` with/without `timings_ms` and `graph_frontier`.
   - **GREEN:** Update `output.rs`, `error.rs`, `tools.rs` (`orient`, `trace_out`, `search`, `search_grouped`, `render_orient`), `grouped.rs`, `seams.rs`, `edge.rs` (`:86,87,89,306,321,351`).

3. **Commit 3 (`W64-3`) — Wire `F3` predicates into `search` and `expand`, real-DB differential & adversarial suite (RED -> GREEN):**
   - **RED:** Add `src/rust/crates/fathomdb-mcp/tests/slice64_f3_and_parity.rs` and update `tests/field_census.rs`, `tests/slice90_omission.rs` (and `tests/slice53_consumer_check.rs` when present):
     - **Differential SDK parity:** `search` (`text`, `hybrid`, `collapse`/grouped, `freeze: true` + `evidence_refs`) with `Compare`, `In` (String/Int/Float/Bool), `And`, `Or` (depth `2`), `-0.0` vs `+0.0`, and `Int(1)` vs `Float(1.0)` matches direct `fathomdb_sdk` hits/scores on the identical snapshot.
     - **Continuation & canonical hashing:** paging across `F3` `search` (ungrouped & grouped) preserves exact predicates; passing `property_predicates` (or `null`) with `continuation` fails with `bad_argument`; reordered `in` values yield identical `response_id` and `continuation`.
     - **`collapse` ceilings (`P1-1`):** fail-closed `invalid_request/bad_argument` (`InvalidArgumentError`) on: (A) `49,152 B` preflight working bound, (B) `16,384 B` SQL/params working bound via `4` `In` × `64` distinct `1–2 B` ASCII strings (`upper = 45,600 <= 49,152`), (C1) `>= ~8 MiB` `property_predicates` pre-acquire `16 MiB` envelope refusal (`tools.rs:1409`), and (C2) unit test on `session::put_grouped_continuation` for `> 1 MiB` per-entry cap — asserting zero mutated session handles and preserved existing `frozen_context`.
     - **`expand` `F3` + `1F` pagination + `GraphCursorEntry`:** `edge_predicates` and `target_predicates` (including multi-hop intermediate node passing through when failing terminal `target_predicates`), `include_evidence_refs: true`, page-1 union page-2 completeness with zero `fdbgc1.` leaks, and tampered/swapped `edge_predicates` or `target_predicates` with a valid `cursor` failing closed with `bad_argument` before touching the engine.
     - **`orient(include_schema=false|true)`:** default `0 B` delta (`schema` absent); `include_schema: true` returns exact D01-scoped `edge_kinds` (multi-scope store leaks zero unauthorized edge kinds/counts; `> 200` edge kinds reports `status: "partial"`, `exact: false`) and declared `property_keys` (`declared_filterable`/`declared_searchable`); `include_schema: null` rejected.
     - **`include_timings` & `MR-043`:** `include_timings: true` without `explain: true`, with `mode: "text"`, with `continuation`, or `null` fails with `bad_argument`; `explain: true, include_timings: true` in hybrid mode emits all 11 finite `>= 0.0` `timings_ms` fields; omitted/`false` omits `timings_ms` completely (`0 B`).
     - **`WriteValidation` zero-echo end-to-end (`P1-2`):** write-enabled `actuate` (`PutCanonicalNode` / `PutDerivedNode` / `PutDerivedEdge`) submitting invalid `properties` containing a unique sentinel (e.g. NUL or `\x1e` in key/value) returns `error.code == "bad_argument"`, `detail == "WriteValidationError"`, `category == "caller"`, `is_retryable == false`, static `validation.{field?, reason}`, and zero bytes of the sentinel anywhere in stdout/structured JSON/text/stderr; separately confirm `put_latest_state` receipt refusals remain zero-echo adapter `bad_argument` without `detail`/`validation`.
     - **Schema validation:** Draft 2020-12 `inputSchema` for `search`, `expand`, and `orient` rejects `null`, unknown nested keys, and invalid operators.
   - **GREEN:** Complete `search` and `expand` wiring in `tools.rs`.

4. **Commit 4 (`W64-4`) — Interface docs + `mcp-stdio-smoke.py --with-fixture`:**
   - Update `dev/interfaces/mcp.md` and `dev/interfaces/mcp-tools.md` (verify both `<= 51,200 B`).
   - Add `--with-fixture` mode to `scripts/release/smoke/mcp-stdio-smoke.py` and run it against a real SQLite fixture created by `fathomdb-sdk` (no mock DB) confirming both zero-fixture and `--with-fixture` modes exit `0` with unchanged DB/WAL/SHM SHA-256.

### 4.2 Exact Verification Commands

Run in latency order (pass unaltered compiler/test diagnostics):

```bash
# 1. Static, boundary, manifest, markdown & interface-size gates
./scripts/agent-lint.sh
./scripts/agent-lint-md.sh
python3 scripts/check-test-target-coverage.py
bash scripts/check-governed-surface-pin.sh
python3 scripts/check-sdk-surface-parity.py
wc -c dev/interfaces/mcp.md dev/interfaces/mcp-tools.md  # Both must be <= 51200 B
git diff Cargo.lock  # Must be empty (zero new crates)

# 2. Typecheck & feature-matrix compile
./scripts/agent-typecheck.sh
cargo check --locked --offline -p fathomdb-mcp
cargo check --locked --offline -p fathomdb-mcp --features test-seams
cargo check --locked --offline -p fathomdb-mcp --features default-embedder

# 3. Unit, proptest & real-DB integration tests (note: hints_baseline, determinism, search UNMODIFIED!)
cargo test --locked --offline -p fathomdb-mcp --lib
cargo test --locked --offline -p fathomdb-mcp --features test-seams --lib
cargo test --locked --offline -p fathomdb-mcp --test manifest --test schema --test field_census
cargo test --locked --offline -p fathomdb-mcp --test hints_baseline --test determinism --test search
cargo test --locked --offline -p fathomdb-mcp --test slice90_omission --test slice90_arguments --test slice90_coverage --test slice90_defaults
cargo test --locked --offline -p fathomdb-mcp --test direct_filters --test grouped_search --test fetch_expand
cargo test --locked --offline -p fathomdb-mcp --test lifecycle --test protocol --test mcp_write_safety --test mcp_frozen_evidence --test slice57_real_world_e2e --test formats --test probe_3b_readonly_coexistence
cargo test --locked --offline -p fathomdb-mcp --test slice64_f3_and_parity
# When Slice 53 has landed:
cargo test --locked --offline -p fathomdb-mcp --features default-embedder --test slice53_consumer_check

# 4. Real-binary stdio smoke (both zero-fixture and --with-fixture)
cargo build --locked --offline --release -p fathomdb-mcp
python3 scripts/release/smoke/mcp-stdio-smoke.py \
  --binary target/release/fathomdb-mcp
python3 scripts/release/smoke/mcp-stdio-smoke.py \
  --binary target/release/fathomdb-mcp \
  --with-fixture /path/to/real-s64-fixture.sqlite
```

*(Also run `cargo test --locked --offline -p fathomdb-mcp --features default-embedder --test slice90_scored` when the cached local BGE weights are available.)*

---

## 5. Independent Adversarial Review Checklist (`TIER_DEEP`)

1. **Tool-count & pin lock:** exact `7` read-only / `9` write-enabled tools; `+0` governed-surface pin diff (`66`/`110`/`50`); zero `Cargo.lock` diff; `tests/manifest.rs` untouched and green (`fathomdb-sdk` only, zero `rusqlite`, `rmcp = "=3.9.0"`, stdio-only).
2. **Closed `F3` predicate soundness:** `deny_unknown_fields` on every variant; no `null` acceptance; `u64 > i64::MAX` refused without silent `f64` rounding; `Int(1)` vs `Float(1.0)` stay distinct in `in` homogeneity checks and canonical hashes; `-0.0 -> +0.0`; raw counts checked **before** dedup (`in <= 64`, group `<= 8`, depth `<= 2`, leaves `<= 64`, binds `<= 512`); zero caller text echoed in errors.
3. **Memory & `collapse` ceiling integrity:** `ledger::canonical_search_owned_bytes` charges all nested `Vec` capacities and `String` capacities (no undercount bypass of `1 MiB` / `16 MiB` caps); `49,152 B` preflight and `16,384 B` SQL/params refusals fail closed with zero evicted `frozen_context` or leaked state.
4. **Cursor & handle binding:** `CanonicalSearch.property_predicates` omitted when empty (`hints_off_baseline.jsonl` untouched); continuation rejects `property_predicates` (incl. `null`); `GraphCursorEntry` binds both `edge_predicates_sha256` and `target_predicates_sha256` and rejects mismatches before store acquisition; zero `fdbgc1.` bytes leak on wire.
5. **Default `0 B` & `MR-043` determinism:** `orient` with `include_schema` omitted/`false` emits `0 B` delta; `search` with `explain: false` or `explain: true` (without `include_timings: true`) emits `0 B` delta; `tests/hints_baseline.rs`, `tests/determinism.rs`, and `tests/search.rs` pass **completely unmodified**; `update_trace` never hashes `timings_ms`.
6. **D01 nondisclosure & zero-echo errors:** `orient(include_schema=true)` leaks zero unauthorized tenant `edge_kinds` / counts (and clearly documents store-level `property_keys` posture); `WriteValidationDetail` uses `'static` fields only; `category` / `is_retryable` / `validation` omitted on adapter-synthesized errors; sentinel strings appear nowhere in stdout, JSON, compact text, or stderr.
7. **Doc & smoke caps:** `INSTRUCTIONS_READ_ONLY.len() <= 1200` and `INSTRUCTIONS_READ_WRITE.len() <= 1200`; `mcp.md` and `mcp-tools.md` both `<= 51,200 B`; `mcp-stdio-smoke.py` preserves zero-fixture mode and verifies DB/WAL/SHM SHA-256 invariance under `--with-fixture`.
8. **Rollback:** revert `W64-1`..`W64-4` cleanly (zero DDL, zero persisted format changes, zero version bump).

---

## 6. Exit Criteria (`DONE` Definition)

- `ADR #111` §4.4 amended (`seq-457`); `dev/interfaces/mcp.md` and `dev/interfaces/mcp-tools.md` updated and verified `<= 51,200 B`.
- `W64-1`..`W64-4` pass independent `TIER_DEEP` adversarial review with zero open `P0`/`P1` findings.
- Every verification command in §4.2 exits `0`, including **unmodified** `hints_baseline`, `determinism`, and `search`, green `field_census` (`7`/`9` tools), `slice64_f3_and_parity`, `slice53_consumer_check` (post-Slice-`53`), and `mcp-stdio-smoke.py` (zero-fixture + `--with-fixture`).
- Zero new crates in `Cargo.lock`; `+0` governed-surface pin diff; `SCHEMA_VERSION = 41` unchanged; `fathomdb-mcp` / `python-mcp` remain at `0.8.38`.
- Coordinator updates `dev/plans/release-state-0.8.39.json` and `dev/plans/runs/STATUS-0.8.39.md` from verified git SHAs.
