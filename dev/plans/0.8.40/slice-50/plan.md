---
title: FathomDB 0.8.40 — Slice 50 Plan (NON-ENGINE-PARITY)
status: APPROVED
target_release: 0.8.40
slice: 50
date: 2026-12-31
---

# Slice 50 Plan — `NON-ENGINE-PARITY` (`ADRs #116–#118`)

- **Release & profile:** FathomDB `0.8.40` · `Full` ceremony profile · **strictly serialized after Slice `40`** (`dev/0.8.40` base `d228d9556`).
- **Authoritative inputs:** [`dev/plans/0.8.40/plan.md`](../plan.md), [`dev/plans/0.8.40/prework/gate-1-rulings.md`](../prework/gate-1-rulings.md) (`seq-460`, especially **Ruling #2 `G1-040-VECTOR-RETENTION-DEFAULT`** & **Ruling #3 `G1-040-1E-STAGED-CUTOVER`**), [`ADR #116`](../../../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md), [`ADR #117`](../../../adr/ADR-0.8.40-high-scale-graph-readiness-and-ops.md), [`ADR #118`](../../../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md), [`dev/design/cross-cutting-change-checklist.md`](../../../design/cross-cutting-change-checklist.md), and carry-forwards from [`slice-20/review.md`](../slice-20/review.md), [`slice-30/review.md`](../slice-30/review.md), and [`slice-40/review.md`](../slice-40/review.md).
- **Execution isolation:** Dedicated linked worktree `/mnt/data/worktrees/fathomdb-0.8.40-s50` on branch `slice/0.8.40-s50` cut from `dev/0.8.40` (`HEAD`). One writer per checkout; zero edits in `/home/coreyt/projects/fathomdb`.
- **Standing holds & invariants:**
  - **`$0.00` paid API spend**; **CUDA `12.6` unchanged**; **`1G` full MkDocs overhaul postponed to `0.8.41`**.
  - **Zero `fathomdb-engine` production edits** (`src/rust/crates/fathomdb-engine/` stays untouched; all engine primitives already landed in Slices `10–40`).
  - **Zero new crates** (`Cargo.lock` untouched); **zero schema bumps** (`SCHEMA_VERSION = 42`).
  - **`+0` top-level governed SDK verbs (`66` live ops / `110` allowlist members / `50` shared error classes unchanged):** `ActivateStagedSource` is an enum variant on existing `ActuationOperationV1`, `CompactReport.vector_chunks_compacted` is an additive report field, and `Engine::vector_retention` / `Engine.vector_retention` / `Engine.vectorRetention` is a read-only state accessor (classified in `RUST_NON_COMMAND` / `ENGINE_NON_COMMAND` matching `Engine.is_readonly` and `Engine.status` from `0.8.38` Slice `30`). `scripts/governed-surface-pin.json` stays untouched and green.
  - Keep `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, and `dev/platform-capabilities.json` at `0.8.39`.

---

## 1. Requirements, Acceptance Criteria & File Ownership

| Workstream | Gate / ADR Anchor | Owned Files / Surfaces | Target Outcome |
| --- | --- | --- | --- |
| **W50-1** | `ADR #116` §4, `ADR #118` §2, `G1-040-1E-STAGED-CUTOVER` | `src/rust/crates/fathomdb/{src/lib.rs,tests/{reexports,governed_surface}.rs}`, `src/rust/crates/fathomdb-sdk/{src/{lib,options,engine}.rs,tests/**}`, `scripts/check-sdk-surface-parity.py`, `scripts/release/smoke/registry-sdk.rs` | Re-export `VectorRetentionMode` on `fathomdb` (`GOVERNED_SURFACE_ALLOWLIST` `78 -> 79`, keeping `ActivateStagedSourceV1` in `reexports.rs:38`) and `fathomdb-sdk`; add `OpenOptions::with_vector_retention` and `Engine::vector_retention()` (non-command accessor); pin `VectorRetentionMode`, `ActivateStagedSourceV1`, and `CompactReport.vector_chunks_compacted` in surface & real-DB tests and `registry-sdk.rs`. |
| **W50-2** | `ADR #116` §4, `ADR #118` §2, Cross-SDK Parity | `src/rust/crates/fathomdb-py/src/{lib,engine,write,types,test_support}.rs`, `src/python/fathomdb/{config,_sdk_open,engine,types,__init__,_fathomdb.pyi}`, `src/python/tests/{python_surface_additions.json,test_slice58_remediation.py,test_slice90_engine_config.py,test_slice130_package_boundary.py,test_sdk_surface_parity_oracle.py,test_surface.py,test_slice50_0840_parity.py}`, `src/rust/crates/fathomdb-napi/src/{shared,admin,engine,write,types,test_support}.rs`, `src/ts/src/{binding,core,write,index}.ts`, `src/ts/tests/{sdk-surface-parity,surface,slice50-0840-parity}.test.ts`, `scripts/release/smoke/registry-{python.py,node.mjs}` | Full typed Python & TypeScript exposure for `VectorRetentionMode` (`EngineConfig.vector_retention` / `vectorRetention` + `Engine.vector_retention()` / `vectorRetention()`), `ActuationOperationV1` `"activate_staged_source"` variant, and `CompactReport.vector_chunks_compacted` / `vectorChunksCompacted`, with exact binding error semantics, refreshed `.pyi` stub hash, real-DB tests, and smoke parity. |
| **W50-3** | `ADR #118` §2 & §3.3, `ADR #117` §2 (Slice 30 carry-forward), `G1-040-1E-STAGED-CUTOVER` | `src/rust/crates/fathomdb-mcp/src/{actuate,config,edge,grouped,ledger,output,registry,seams,session,shape,tools}.rs`, `src/rust/crates/fathomdb-mcp/tests/{fetch_expand,field_census,actuate,config,search,grouped,*}.rs`, `scripts/release/smoke/mcp-stdio-smoke.py` | (1) Fix Slice 30 `fetch_expand::expand_past_the_engine_work_bound_is_bound_exceeded` drift (`target_kinds: ["no_such_kind"]`) and add depth-1 streaming `10,001`-leaf pagination coverage; (2) expose `activate_staged_source` in `actuate` schema & handler with explicit `/requireEmbedded` refusal remedy; (3) expose opt-in, bounded `properties` readback (`include_properties: bool`, default `false`) on `Hit`, `RecordOut`, and `Target` synced with `CanonicalSearch`, `only_paging`, `field_census.rs`, all 4 compact renderers, `grouped.rs`/`ledger.rs`, `D01` nondisclosure, and `mcp-stdio-smoke.py`; (4) expose `Option<VectorRetentionMode>` in MCP `StoreEntry` / `HostedStorePolicy` / `Resolution` (`SC-03/05/06/10` parity without breaking `ActiveOnly` reopens). |
| **W50-4** | `ADR #116` §4, `ADR #117` §3 | `src/rust/crates/fathomdb-cli/src/cli/{doctor,output}.rs`, `src/rust/crates/fathomdb-cli/tests/**`, `scripts/release/smoke/cli_wheel_migrate_smoke.py` | Surface `vector_chunks_compacted` in `doctor compact` JSON, `vector_retention` in `doctor status` & `doctor dump-profile` JSON, and add CLI integration tests verifying `migrate 41 -> 42`, `doctor compact` chunk reclamation, `doctor status`/`dump-profile` `ActiveOnly`, `doctor check-integrity --full` (`E_CORRUPT_PROVENANCE_INTEGRITY`, `E_CORRUPT_VECTOR_PROJECTION`), and `doctor data-plane-integrity` (`dependency_derived_owner_missing`). |
| **W50-5** | `ADR #116`, `ADR #117`, `ADR #118` | `src/inspector/src/{main,storage,model}.rs`, `src/inspector/assets/{app.js,presentation.mjs}`, `src/inspector/examples/fixture.rs`, `src/inspector/tests/{fixtures/mod.rs,integration/parity_0840.rs,browser/parity-0840.mjs}`, `src/inspector/tools/{local-ci.sh,run-installed.sh}` | Keep Inspector strictly read-only; expose scope-filtered Schema `42` `vector_retention` and `_fathomdb_vector_chunks` telemetry (`total_chunks`, `chunks_with_active_heads`, `live_vectors`, `active_head_vectors`, `non_active_live_vectors`, `dead_slots`) in `catalog_scoped`/`metrics` & UI; add `parity-0840` fixture, Rust integration test (registered in `main.rs`), and Playwright browser test (`parity-0840.mjs`, registered in `local-ci.sh` & `run-installed.sh`). |
| **W50-6** | **Gate 1 Ruling #2 (`G1-040-VECTOR-RETENTION-DEFAULT`)**, Slice 20/40 carry-forwards | `dev/interfaces/README.md`, `dev/interfaces/contracts/{open-config,write-actuate,erasure-maintenance,search-filter,graph-evidence}.md`, `dev/interfaces/{rust,rust-sdk,python,typescript,cli,mcp,mcp-tools,wire}.md` | Update all interface contracts & language deltas to `0.8.40` / Schema `42` (incl. `README.md` `78 -> 79` facade types), and land the **binding consolidated Configuration & Behavior (`settings -> behavior`) Reference Table** in `dev/interfaces/contracts/open-config.md` (linked prominently from `dev/interfaces/README.md`) covering `VectorRetentionMode`, `CpuBatchPacingConfig`, `include_superseded`, `CollapseOptions` (incl. `ADR #107` refusal, `(ar.scope, sl.source_revision_id)` `source_body` dedup, `512 B`/key `grouped_output`, & unchanged `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`), and `ActivateStagedSource` `require_embedded`, keeping every file `<= 51,200 B`. |

---

## 2. Detailed Technical Design & Blast-Radius Audit

### 2.1 W50-1: Rust Facade (`fathomdb`) & Rust SDK (`fathomdb-sdk`)

- **Facade (`src/rust/crates/fathomdb/`):**
  - Re-export `VectorRetentionMode` from `fathomdb_engine` in `src/lib.rs` (alongside `WalReplicationMode`, `SyncMode`, `ActivateStagedSourceV1`).
  - Add `"VectorRetentionMode"` ONLY to `tests/reexports.rs` and `GOVERNED_SURFACE_ALLOWLIST` + `type_name` verification in `tests/governed_surface.rs`, updating the hardcoded allowlist length assertion at `governed_surface.rs:283` from **`78` -> `79`** (matching `WalReplicationMode` at `:143`; `ActivateStagedSourceV1` stays in `reexports.rs:38` and is NOT added to `GOVERNED_SURFACE_ALLOWLIST`, consistent with all other actuation DTOs). Keep `no_recovery_surface.rs` green.
- **Rust SDK (`src/rust/crates/fathomdb-sdk/`):**
  - Re-export `VectorRetentionMode` in `src/lib.rs` (`ActivateStagedSourceV1` and `CompactReport` are already re-exported).
  - Add `pub fn with_vector_retention(mut self, mode: fathomdb_engine::VectorRetentionMode) -> Self` to `OpenOptions` in `src/options.rs` (forwarding to `self.inner.vector_retention = Some(mode)`), and update the stale `"Schema 41"` docstring on `src/options.rs:45` to `"Schema 42"`.
  - Add `pub fn vector_retention(&self) -> fathomdb_engine::VectorRetentionMode { self.core.vector_retention() }` to `Engine` in `src/engine.rs` with full public docstring (documenting persisted store default `AllRevisions` vs. opt-in `ActiveOnly` and `VectorRetentionMismatch` open error).
  - Register `"engine_instance:vector_retention"` in `RUST_NON_COMMAND` (`scripts/check-sdk-surface-parity.py:26-48`) alongside `"engine_instance:is_readonly"` and `"engine_instance:status"`.
  - Update `tests/surface.rs` to assert compile-time visibility of `VectorRetentionMode::{AllRevisions, ActiveOnly}`, `OpenOptions::with_vector_retention`, `Engine::vector_retention`, `ActivateStagedSourceV1`, and `CompactReport.vector_chunks_compacted`.
  - Update `scripts/release/smoke/registry-sdk.rs` to assert `compact.vector_chunks_compacted` and compile-check `VectorRetentionMode` & `ActivateStagedSourceV1` (`bash scripts/check-release-smoke-sdk-compile.sh`).

### 2.2 W50-2: Python & TypeScript SDK Parity

- **Python (`fathomdb-py` + `src/python/fathomdb/`):**
  1. **`VectorRetentionMode`:**
     - `fathomdb-py/src/engine.rs`: allow `"vector_retention"` in the config dict allowlist (`:180-198`), parse `"all_revisions"` -> `VectorRetentionMode::AllRevisions` and `"active_only"` -> `VectorRetentionMode::ActiveOnly`, rejecting any other value with **`PyValueError`** (`ValueError`, matching `optional_engine_config_string` / `_sdk_open.py:83-87` and `test_slice90_engine_config.py:281-286`). Wire into `EngineConfig.vector_retention` (replacing `:212` `vector_retention: None`). Add `fn vector_retention(&self) -> &'static str` as a direct infallible read matching `is_readonly` (`:472-475`, no thread detach needed; maps cleanly to Python `str` matching `_fathomdb.pyi`).
     - `src/python/fathomdb/config.py`: append `vector_retention: Literal["all_revisions", "active_only"] | None = None` **after `wal_replication_mode`** on `EngineConfig` (preserving positional compatibility for all existing fields) with clear docstring.
     - `src/python/fathomdb/_sdk_open.py`: add `"vector_retention"` to `_KWARG_FIELDS` and `_ENGINE_CONFIG_CHOICES` (`("all_revisions", "active_only")`). Do **NOT** add explicit `vector_retention` kwargs to `Engine.open` or `Engine.open_readonly` signatures — both route config fields through `**engine_config: Any` + `_KWARG_FIELDS`, preserving `test_slice130_package_boundary.py:441-449`.
     - `src/python/fathomdb/engine.py`: add `def vector_retention(self) -> Literal["all_revisions", "active_only"]:` on `Engine`.
     - `src/python/fathomdb/_fathomdb.pyi`: add `def vector_retention(self) -> str: ...` on `Engine` and `vector_chunks_compacted: int` on `CompactReport`.
  2. **`ActivateStagedSource`:**
     - `fathomdb-py/src/lib.rs`: import `ActivateStagedSourceV1`.
     - `fathomdb-py/src/write.rs`: add `"activate_staged_source"` match arm after `"put_latest_state"`, validating strict allowed keys `["type", "staged_logical_id", "expected_staged_revision_id", "supersede_logical_id", "expected_superseded_revision_id", "reason", "require_embedded"]` and mapping **ALL** validation errors to **`ActuationError`** via `actuation_input_error` with exact `reason` and JSON-pointer `field_path`:
       - Delegate non-empty `staged_logical_id` and `expected_staged_revision_id` to `ActivateStagedSourceV1::new(...)`.
       - Paired supersede fields: if either `supersede_logical_id` or `expected_superseded_revision_id` is `Some`, require both (emitting `ActuationError` with `reason = "field_missing"` on the missing partner's JSON pointer) and delegate to `.with_supersede(...)`.
       - Optional `reason: str | None` -> `.with_reason(...)`.
       - Optional `require_embedded`: when key is **omitted**, preserve engine default `true`; when key is **present**, strictly require a Python `bool` (rejecting `None` and non-bool `int` like `1`/`0` with `ActuationError`!) and call `.with_require_embedded(v)`.
     - `src/python/fathomdb/types.py` & `__init__.py`: add `ActivateStagedSourceActuationV1` TypedDict (`type: Literal["activate_staged_source"]`, `staged_logical_id: str`, `expected_staged_revision_id: str`, `supersede_logical_id: NotRequired[str | None]`, `expected_superseded_revision_id: NotRequired[str | None]`, `reason: NotRequired[str | None]`, `require_embedded: NotRequired[bool]`), include it in `ActuationOperationV1`, and export in `__all__`.
  3. **`CompactReport.vector_chunks_compacted`:**
     - `fathomdb-py/src/types.rs`: add `#[pyo3(get)] pub(super) vector_chunks_compacted: u64` to `PyCompactReport`.
     - `src/python/fathomdb/types.py`: add `vector_chunks_compacted: int = 0` to `CompactReport` dataclass.
     - `src/python/fathomdb/engine.py`: pass `vector_chunks_compacted=raw.vector_chunks_compacted`.
  4. **Python surface pins & tests:**
     - Update `src/python/tests/test_slice58_remediation.py:40-58` (`field_names[-1] == "vector_retention"` + `wal_replication_mode` still present) and add invalid `vector_retention` cases (`ValueError`) to `src/python/tests/test_slice90_engine_config.py`.
     - Update the `fathomdb.ActuationOperationV1` union assertion in `src/python/tests/test_slice130_package_boundary.py:450-463` AND the `_fathomdb.pyi` stub diff pairs.
     - Add `"vector_retention"` to `ENGINE_NON_COMMAND` (`test_sdk_surface_parity_oracle.py`) and `_ENGINE_NON_COMMAND` (`test_surface.py`).
     - Update `src/python/tests/python_surface_additions.json` (new symbols + recomputed `native_stub_sha256`).
     - Rebuild checkout-owned wheel via `bash scripts/setup-python-owned.sh --provision` (never `pip install -e` or `maturin develop`).

- **TypeScript (`fathomdb-napi` + `src/ts/`):**
  1. **`VectorRetentionMode`:**
     - `fathomdb-napi/src/admin.rs`: add `pub vector_retention: Option<String>` to `EngineConfig` (camelCased to `vectorRetention` by napi-rs), parse `"all_revisions" | "active_only"` -> `VectorRetentionMode`, rejecting unknown values with `CODE_INVALID_ARGUMENT`, and wire into `fathomdb_engine::EngineConfig.vector_retention`. Explicitly update `fathomdb-napi/src/test_support.rs:21-56` (`EngineConfig` struct literal) with `vector_retention`.
     - `fathomdb-napi/src/engine.rs`: add `#[napi] pub fn vector_retention(&self) -> Result<String>` returning `self.inner.vector_retention().as_str().to_owned()`.
     - `src/ts/src/binding.ts`, `core.ts`, `index.ts`: export `export type VectorRetentionMode = "all_revisions" | "active_only"`, add `vectorRetention?: VectorRetentionMode` to `NativeEngineConfig` and `EngineConfig` (and `"vectorRetention"` to `ENGINE_CONFIG_STRINGS` with allowlist check matching `walReplicationMode`), add `vectorRetention(): VectorRetentionMode` on `Engine`.
  2. **`ActivateStagedSource`:**
     - `fathomdb-napi/src/shared.rs`: import `ActivateStagedSourceV1`.
     - `fathomdb-napi/src/write.rs`: add `"activate_staged_source"` match arm validating strict camelCase keys `["type", "stagedLogicalId", "expectedStagedRevisionId", "supersedeLogicalId", "expectedSupersededRevisionId", "reason", "requireEmbedded"]`, mapping **ALL** validation errors to **`ActuationError`** via `actuation_napi_error` with exact `reason` and JSON-pointer `field_path` (delegating to `ActivateStagedSourceV1::new` / `.with_supersede`, emitting `field_missing` for an unpaired supersede partner, and rejecting explicit `null`/non-boolean on `requireEmbedded` while defaulting omitted to `true`).
     - `src/ts/src/write.ts`: add `{ type: "activate_staged_source"; stagedLogicalId: string; expectedStagedRevisionId: string; supersedeLogicalId?: string | null; expectedSupersededRevisionId?: string | null; reason?: string | null; requireEmbedded?: boolean }` to `ActuationOperationV1`.
  3. **`CompactReport.vectorChunksCompacted`:**
     - `fathomdb-napi/src/types.rs`: add `pub vector_chunks_compacted: i64` (using saturating `i64::try_from(r.vector_chunks_compacted).unwrap_or(i64::MAX)`, matching `u64_to_i64` at `types.rs:130`) on `CompactReport` -> camelCase `vectorChunksCompacted` in JS/TS.
     - `src/ts/src/binding.ts`: add `vectorChunksCompacted: number` to `NativeCompactReport` (re-exported as `CompactReport`).
  4. **TS surface pins & tests:**
     - Add `"vectorRetention"` to `ENGINE_NON_COMMAND` in `src/ts/tests/sdk-surface-parity.test.ts` and `src/ts/tests/surface.test.ts`.
     - Update `scripts/release/smoke/registry-python.py` and `scripts/release/smoke/registry-node.mjs` to assert `vector_chunks_compacted` / `vectorChunksCompacted` and `vector_retention` / `vectorRetention`.

### 2.3 W50-3: `fathomdb-mcp` Parity & Slice 30 Test Drift Resolution

1. **Fix Slice 30 `fetch_expand.rs:393-404` drift + add streaming pagination coverage:**
   - Update `expand_past_the_engine_work_bound_is_bound_exceeded` to pass `target_kinds: ["no_such_kind"]` on `hub_with_leaves(10_001)` (confirmed: `target_kinds` is checked at `execution.rs:1525` *after* `work_units += 1` at `:1604`, triggering `GraphExpansionBoundExceeded` at `10,000` work units and satisfying `class == "invalid_request"`, `code == "bound_exceeded"`, `message.contains("10000")`, and `!remedy.contains("edge_kinds")`).
   - Add a dedicated test `expand_depth1_streaming_10001_leaves_paginates_cleanly` verifying that `refs: ["l:hub"], limit: 5` on `hub_with_leaves(10_001)` returns `5` targets, `complete: false`, `bound: "result_limit"`, `truncation_reason: "result_limit"`, a valid `next_cursor`, and that resuming with `cursor: next_cursor` returns the next `5` disjoint targets.
2. **Expose `activate_staged_source` in `actuate` (`src/rust/crates/fathomdb-mcp/src/actuate.rs`):**
   - Add `ActivateStagedSource` variant to `ActuateOpSchema`:

     ```rust
     ActivateStagedSource {
         staged_logical_id: String,
         expected_staged_revision_id: String,
         supersede_logical_id: Option<String>,
         expected_superseded_revision_id: Option<String>,
         reason: Option<String>,
         #[serde(default)]
         #[schemars(with = "bool", default = "bool::default")]
         require_embedded: Option<bool>,
     }
     ```

   - Add `"activate_staged_source" => parse_activate_staged_source(obj)` in `parse_operation`, validating strict allowed keys (`["op", "staged_logical_id", "expected_staged_revision_id", "supersede_logical_id", "expected_superseded_revision_id", "reason", "require_embedded"]`), `FORBIDDEN_OP_KEYS`, `scope` anti-spoof, paired supersede fields, strict boolean for `require_embedded` (rejecting JSON `null`; omitted defaults to `true`), and `ActivateStagedSourceV1` construction.
   - Enhance `map_refusal` (`actuate.rs:323-325`): when `ActuationRefusalReasonV1::LifecycleRefused` carries a `refused_field_path` ending in `/requireEmbedded`, emit a clear drain-first remedy explaining that staged chunks must finish embedding (or set `require_embedded: false`) before activating.
3. **Expose opt-in, bounded `properties` readback on `Hit`, `RecordOut`, and `Target` (`ADR #118` §3.3 / `O9`):**
   - **Input args (`tools.rs`):** Add `include_properties: Option<bool>` (default `false`, rejecting JSON `null` via `deserialize_search_view_flag` + `#[schemars(with = "bool", default = "bool::default")]`) to `SearchArgs`, `FetchArgs`, and `ExpandArgs`.
   - **Continuation & canonical-hash preservation (`session.rs` & `tools.rs`):**
     - Add `#[serde(skip_serializing_if = "is_false")] pub include_properties: bool` to `CanonicalSearch` (`shape.rs:331` derives `Serialize` only, matching `include_superseded` / `include_inactive` at `:342-345`) so existing `include_properties = false` queries produce **byte-identical `canonical_json` hashes** (keeping `tests/hints_baseline.rs` / `hints_off_baseline.jsonl` green!).
     - Follow `include_timings` (`tools.rs:2130-2155`): reject `args.include_properties.is_some()` in `only_paging` when `continuation` is supplied (updating the `only_paging` error message list), and read `canonical.include_properties` on both standard and grouped (`tools.rs:2289`) continuations so every page of a continuation returns consistent property visibility.
   - **Output structs (`output.rs` & `seams.rs:538`):** Add to `Hit`, `RecordOut`, and `Target` (updating `seams.rs:538` and all construction sites in `tools.rs`):

     ```rust
     /// Bounded inline typed properties; present only when `include_properties: true`
     /// and the record carries properties.
     #[serde(skip_serializing_if = "Option::is_none")]
     pub properties: Option<BTreeMap<String, Value>>,
     /// True when `properties` was truncated by per-record MCP bounds.
     #[serde(skip_serializing_if = "Option::is_none")]
     pub properties_cut: Option<bool>,
     ```

   - **Deterministic per-record bounding helper (`shape.rs`):**
     - Convert `PropertyMap` (deterministic `BTreeMap` key order) into `(Option<BTreeMap<String, Value>>, Option<bool>)`:
       - `PropertyValue::Bool(b)` -> `Value::Bool(*b)`
       - `PropertyValue::Int(i)` -> `Value::Number((*i).into())`
       - `PropertyValue::Float(f)` -> `serde_json::Number::from_f64(*f).map(Value::Number)`
       - `PropertyValue::String(s)` -> UTF-8 char-boundary truncated to at most **`MAX_MCP_PROPERTY_STRING_BYTES = 512`** bytes (marking `cut = true` if truncated).
     - Enforce per-record serialized JSON ceiling **`MAX_MCP_PROPERTIES_BYTES = 4_096`** bytes and **`MAX_MCP_PROPERTIES_KEYS = 32`** keys: iterate sorted keys, computing actual JSON serialized byte length (accounting for JSON escaping of control bytes!), keeping each `(k, v)` that fits within the remaining byte/key budget; if any key or string value is dropped/truncated, set `properties_cut = Some(true)` (never emit `properties_cut: false`). **Edge case:** if the very first key alone exceeds `4,096 B` (e.g., heavily JSON-escaped string), return `(None, Some(true))` so truncation is still reported truthfully without exceeding the ceiling! If the record has zero properties or `include_properties == false`, return `(None, None)`.
     - For `fetch`: populate from `NodeRecord.properties` (`refs`) and `ResolvedEvidenceV1.properties` (`evidence_refs`); leave `(None, None)` for `graph_evidence_refs` (`ResolvedGraphEvidenceV1` carries no properties).
   - **Token budget, compact text, grouped memory accounting & `D01` nondisclosure:**
     - **Response `max_tokens` fit:** Include serialized `properties` in response budget measurement across `search`, `grouped` search, `fetch`, and `expand`. Specifically on `fetch`, if `include_properties: true` causes the fixed envelope + properties overhead across many items to exceed `max_tokens` (since `shape::cut_bodies` trims only `body`), document explicitly that `fetch` returns the existing `bad_argument` budget refusal (caller should lower batch size or raise `max_tokens`) and test that boundary cleanly!
     - **All 4 compact text renderers (`tools.rs` `render_search`, `render_fetch`, `render_expand`, and `grouped.rs` `write_search_text_view`):** When `properties` is `Some(map)` (or `properties_cut == Some(true)`), append deterministic `props={...}` and/or `props_cut` cleanly; emit zero extra bytes when `include_properties` is omitted/`false`.
     - **Grouped ledger & DOM bounds (`grouped.rs` & `ledger.rs`):**
       - In `grouped::estimate_dom_nodes` (`grouped.rs:444`), add `1 + 2 * props.len()` when `hit.properties.is_some()`, plus `usize::from(hit.properties_cut == Some(true))`.
       - In `grouped::retained_grouped_page_bytes` (`grouped.rs:890-908`), mirror `ledger::property_map_owned_bytes` (`64 B`/entry + `size_of::<(String, Value)>()` + key/value heap capacity) so the `16 MiB` MCP grouped memory ledger stays strictly conservative.
     - **`D01` scope nondisclosure:** Properties come strictly from already-scope-filtered visible records; out-of-scope or missing records return uniform `not_found` with zero property leakage.
     - **Schema census & smoke:** Update `edge.rs` descriptions, `tests/field_census.rs` (`results[].properties`, `results[].properties_cut`, `items[].record.properties`, `items[].record.properties_cut`, `targets[].properties`, `targets[].properties_cut`), and `scripts/release/smoke/mcp-stdio-smoke.py --with-fixture` (exercise `include_properties: true` on `search`/`fetch`/`expand`).
4. **Optional `vector_retention` in MCP `config.rs` & `registry.rs` (`SC-03/05/06/10` parity without reopen regression):**
   - Keep `vector_retention: Option<VectorRetentionMode>` across **`StoreEntry`**, **`HostedStorePolicy`**, **`Resolution`**, and **`Source::Managed`** (`registry.rs:1059,1135`) — **NEVER** defaulting omitted `vector_retention` to `AllRevisions`!
   - `roots`, read-only stores, and writable stores omitting `vector_retention` all carry `Resolution.vector_retention = None`, so opening any existing `ActiveOnly` store without explicit config succeeds cleanly (`EngineConfig.vector_retention = None` honors persisted mode).
   - Enforce `SC-03` (write-enabled stores only), `SC-05` (rejected on `roots`), `SC-06` (alias conflict check in `config.rs:550` comparing `Option<VectorRetentionMode>`), and `SC-10` (in `validate_hosted_policy`, compare against persisted `engine.vector_retention()`: `if let Some(req) = policy.vector_retention { require req == host_vector_retention }`).
   - In `registry.rs::open_store`, call `config = config.with_vector_retention(mode)` **only** when `allow_writes && let Some(mode) = vector_retention`.

### 2.4 W50-4: `fathomdb-cli` Parity

- **`doctor compact` (`src/rust/crates/fathomdb-cli/src/cli/doctor.rs:240-258`):** Add `"vector_chunks_compacted": report.vector_chunks_compacted` to the JSON output object (additive field, strictly backwards-compatible).
- **`doctor status` (`doctor.rs:284-310`):** Add `"vector_retention": e.vector_retention().as_str()` to the JSON output object (uses existing `run_doctor_verb_readonly`, preserving live-writer coexistence).
- **`doctor dump-profile` (`doctor.rs:140-144`, `output.rs:687-694`):** Pass `e.vector_retention()` into `dump_profile_report_json(&r, e.vector_retention())` and emit `"vector_retention": vector_retention.as_str()` in the JSON payload (zero `fathomdb-engine` edits).
- **CLI smoke & integration tests:**
  - Add real-DB CLI integration tests in `src/rust/crates/fathomdb-cli/tests/` exercising:
    1. `doctor status` & `doctor dump-profile` on `AllRevisions` vs. `ActiveOnly` stores (plus post-`migrate` `golden-0.8.39-schema41.sqlite` -> Schema `42`),
    2. `doctor compact` on a churned `ActiveOnly` store proving `vector_chunks_compacted > 0` and disk reclamation,
    3. `doctor check-integrity --full` catching out-of-band provenance tamper (`E_CORRUPT_PROVENANCE_INTEGRITY`) and tampered `_fathomdb_vector_chunks.active_head_count` (`E_CORRUPT_VECTOR_PROJECTION`),
    4. `doctor data-plane-integrity --check dependency-chain` catching `dependency_derived_owner_missing`.
  - Update `scripts/release/smoke/cli_wheel_migrate_smoke.py` to assert `doctor status` includes `vector_retention` (`"all_revisions"`) and `doctor compact` includes `isinstance(vector_chunks_compacted, int) and vector_chunks_compacted >= 0`.

### 2.5 W50-5: `fathomdb-inspector` Schema `42` Telemetry & `parity-0840` Playwright Suite

- **Strictly read-only posture:** Inspector remains read-only on inspected databases (no `compact` write mutation); instead it surfaces actionable, **scope-isolated** read-only Schema `42` retention and vector-chunk hygiene telemetry.
- **Backend (`src/inspector/src/storage.rs` & `model.rs`):**
  - Read `vector_retention` from `_fathomdb_embedder_profiles WHERE profile = 'default'`, defaulting missing `'default'` row to `"all_revisions"` (matching `vector_storage.rs:1033-1035`).
  - Aggregate `_fathomdb_vector_chunks` with **scope isolation**: when a scope filter `Some(scope)` is active in `catalog_scoped` or `metrics`, filter `WHERE scope = ?1` so no cross-scope chunk or vector counts ever leak; when unscoped, aggregate across the store:

    ```sql
    SELECT
      COUNT(*),
      COALESCE(SUM(CASE WHEN active_head_count > 0 THEN 1 ELSE 0 END), 0),
      COALESCE(SUM(live_count), 0),
      COALESCE(SUM(active_head_count), 0),
      COALESCE(SUM(row_count - live_count), 0)
    FROM _fathomdb_vector_chunks
    [WHERE scope = ?1]
    ```

  - Emit `vector_retention` and `vector_chunks` (`total_chunks`, `chunks_with_active_heads`, `live_vectors`, `active_head_vectors`, `non_active_live_vectors` = `live_vectors.saturating_sub(active_head_vectors)`, `dead_slots`) on the `catalog_scoped` `database` object and `metrics` payload. *(Named `non_active_live_vectors` rather than `superseded_live_vectors` because `live_count` includes `Pending` staged chunks `lc = 1` alongside superseded `lc = 2` and `lc = 3`.)*
- **Frontend (`src/inspector/assets/{app.js,presentation.mjs}`):**
  - Render `vector_retention` badge/row and vector-chunk hygiene metrics (`chunks_with_active_heads / total_chunks`, `active_head_vectors`, `non_active_live_vectors`, `dead_slots`) in the Database Inventory / Telemetry view with stable `data-testid` / text labels for Playwright assertions.
- **Fixtures & Tests (`parity-0840`):**
  - Add `parity-0840` fixture builder in `src/inspector/examples/fixture.rs` + `src/inspector/tests/fixtures/mod.rs`: Schema `42` `ActiveOnly` DB containing superseded churn + compacted chunks (`vector_retention == "active_only"`), a post-`ActivateStagedSource` parent + derived chunks with inline `properties` and retired `v1` parent, a second scope verifying scope isolation of `vector_chunks` counts, and a high-fanout hub (`> 100` active edges) for `graph_serving` pagination.
  - Add `src/inspector/tests/integration/parity_0840.rs` (registered in `src/inspector/src/main.rs` matching `parity_0839_tests` at `:157-159`) verifying Schema `42` admission, scope-isolated `vector_retention` + `vector_chunks` telemetry accuracy, post-`ActivateStagedSource` record + `properties` inspection, and multi-page high-fanout `graph_serving` pagination.
  - Add `src/inspector/tests/browser/parity-0840.mjs` (Playwright UI test following `parity-0839.mjs` harness) and register it in **both** `src/inspector/tools/local-ci.sh:261` and `src/inspector/tools/run-installed.sh:42`.

### 2.6 W50-6: Interface Contracts & Gate 1 Ruling #2 `settings -> behavior` Tables

- **Binding Owner Mandate (`G1-040-VECTOR-RETENTION-DEFAULT`):**
  - Add a prominent, consolidated **"Configuration & Behavior Reference (`settings -> behavior`)"** section in `dev/interfaces/contracts/open-config.md` (linked directly from `dev/interfaces/README.md`) documenting exact setting names across Rust/Python/TS/MCP, defaults, exact behavioral effects, trade-offs, and cross-setting interactions for:
    1. **`VectorRetentionMode`** (`all_revisions` [default] vs. `active_only` — inline slot retirement + `PRAGMA secure_delete = ON` zeroing, `compact()` chunk reclamation + `CompactReport.vector_chunks_compacted`, rebuild/export-v2/doctor parity, `VectorRetentionMismatch` reopen guard, and **`SoftFallback { branch: Vector }` trade-off when `include_superseded = true`**),
    2. **`CpuBatchPacingConfig`** (`ADR #115`, `pub(crate)` internal CPU-only embedder batch pacing, default `enabled = false` / `PART A: DEFERRED`, `FATHOMDB_CPU_PACING=0` kill-switch, zero CUDA impact),
    3. **`include_superseded`** (`ReadView`, default `false` — enables historical revisions; under `ActiveOnly` triggers `SoftFallback { branch: Vector }` on standard search; strictly refused with `CollapseOptions` [`ADR #107`] and `graph.expand`),
    4. **`CollapseOptions`** (`collapse_by`, `max_per_group` `1..=100` default `1` — bounded active-only grouping; explicitly refused with `EngineError::InvalidArgument` when combined with `include_superseded` or `include_inactive` per `ADR #107`; `TextLedger` `10×` properties / `12×` metadata & `source_body` dedup keyed by `(ar.scope, sl.source_revision_id)` + Py/NAPI `512 B`/key property-slot envelope within `16 MiB` cap while preserving `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`),
    5. **`ActivateStagedSource` (`require_embedded`)** (default `true` — fails closed with `LifecycleRefused` at `/operations/{i}/requireEmbedded` if any staged vector-enrolled chunk is unembedded or `failed`, guaranteeing `0 ms` post-cutover vector lag; `false` permits immediate cutover with async post-cutover catch-up; staging invisibility while `Pending`; abandoned-staging GC via `Deleted` transition / `erase_source`).
- **Contract & Language Delta Sync:**
  - `dev/interfaces/README.md`: update `:4,11,28,40` (`0.8.39` -> `0.8.40`, Schema `41` -> `42`, facade allowlist `78` -> `79` types, keeping `:45` at `42`), link the consolidated Configuration & Behavior Reference.
  - `dev/interfaces/contracts/{open-config,write-actuate,erasure-maintenance,search-filter,graph-evidence}.md`: sync Schema `42`, `VectorRetentionMode`, `ActivateStagedSource`, `CompactReport.vector_chunks_compacted`, `ActiveOnly` `SoftFallback`, iterative Rust BFS, `graph.expand` depth-1 streaming pushdown, and `GraphArm` per-arm `LIMIT` determinism note.
  - `dev/interfaces/{rust,rust-sdk,python,typescript,cli,mcp,mcp-tools,wire}.md`: sync all language spellings (including `rust.md` `79` types), CLI JSON fields (`vector_chunks_compacted`, `vector_retention`, `E_CORRUPT_PROVENANCE_INTEGRITY`, `dependency_derived_owner_missing`), MCP `include_properties` / bounded `properties` + `properties_cut` field census, MCP `activate_staged_source`, and MCP `vector_retention` store config.
  - Enforce `<= 51,200 B` (`50 KiB`) per file and valid `status: ACTIVE` YAML frontmatter.

---

## 3. Mandatory TDD & Verification Plan (RED -> GREEN)

Every workstream starts with failing real-DB tests (zero DB mocking, zero test weakening, zero `--no-verify`):

1. **W50-1 Rust SDK:** Failing real-DB tests for `OpenOptions::with_vector_retention(ActiveOnly)` open/reopen/mismatch, `Engine::vector_retention()`, `compact().vector_chunks_compacted > 0`, and `actuate` `ActivateStagedSourceV1` -> GREEN + `scripts/check-release-smoke-sdk-compile.sh`.
2. **W50-2 Python & TS SDKs:** Failing real-DB tests in `src/python/tests/test_slice50_0840_parity.py` and `src/ts/tests/slice50-0840-parity.test.ts` covering `vector_retention` / `vectorRetention` (valid, mismatch, invalid string raising `ValueError` in Python / `CODE_INVALID_ARGUMENT` in TS), `compact` `vector_chunks_compacted` / `vectorChunksCompacted`, `activate_staged_source` (pre-drain refusal, post-drain cutover + supersede, `require_embedded=false`, explicit `None`/`null` on `require_embedded` rejected as `ActuationError`, unknown key / unpaired supersede rejected as `ActuationError` with `field_missing`) -> GREEN. Verify `test_slice58_remediation.py`, `test_slice90_engine_config.py`, `test_slice130_package_boundary.py`, `test_sdk_surface_parity_oracle.py`, `test_surface.py`, `sdk-surface-parity.test.ts`, `surface.test.ts`.
3. **W50-3 `fathomdb-mcp`:**
   - Failing tests for `expand` depth-1 streaming `10,001`-leaf pagination + updated work-bound exhaustion test (`target_kinds: ["no_such_kind"]`),
   - Failing tests for `actuate` `activate_staged_source` (staging + `require_embedded` true refusal with drain-first remedy / post-drain success, `require_embedded: false`, explicit `null` rejected, supersede + replay + invalid/forbidden keys),
   - Failing tests for `include_properties` on `search` (standard + grouped + continuation + `only_paging` rejection + `hints_off_baseline.jsonl` unchanged), `fetch` (`refs` + `evidence_refs` + `graph_evidence_refs` + tight `max_tokens` budget refusal), and `expand` — covering default omission, opt-in return, per-record byte/key truncation (`properties_cut: true`, including first-key-oversize -> `(None, Some(true))`), compact text rendering across all 4 renderers, `D01` scope nondisclosure, and `null` argument rejection,
   - Failing tests for MCP `config.rs` `vector_retention` (`SC-03/05/06/10` + reopening an existing `ActiveOnly` store via read-only/roots/omitted config) -> GREEN across **all `fathomdb-mcp` tests (`385/385+`, `0` failures)** + `tests/field_census.rs` + `mcp-stdio-smoke.py --with-fixture`.
4. **W50-4 `fathomdb-cli`:** Failing CLI tests for `doctor compact` (`vector_chunks_compacted`), `doctor status` & `doctor dump-profile` (`vector_retention`), `doctor check-integrity --full` (`E_CORRUPT_PROVENANCE_INTEGRITY`, `E_CORRUPT_VECTOR_PROJECTION`), and `doctor data-plane-integrity` (`dependency_derived_owner_missing`) -> GREEN + `cli_wheel_migrate_smoke.py`.
5. **W50-5 `fathomdb-inspector`:** Failing Rust integration test `parity_0840.rs` (including cross-scope isolation check for `vector_chunks`) and Playwright browser test `parity-0840.mjs` -> GREEN, plus Inspector local CI & Playwright suite.
6. **W50-6 Interface Contracts & Full Closeout Gate (prior to `2× pro` code review):**
   - `cargo nextest run --locked -p fathomdb-engine --lib` (default AND full Linux feature union)
   - `cargo test --locked --workspace --no-run`
   - `cargo nextest run --locked -p fathomdb -p fathomdb-sdk -p fathomdb-py -p fathomdb-napi -p fathomdb-mcp -p fathomdb-cli -p fathomdb-inspector`
   - `bash scripts/setup-python-owned.sh --provision` + `.venv/bin/python -m pytest src/python/tests/ tests/experiments/test_sdk_registry.py`
   - `cd src/ts && npm run build && npm test`
   - `python3 scripts/check-test-target-coverage.py`
   - `bash scripts/check-low-core-concurrency.sh`
   - `python3 scripts/check-sdk-surface-parity.py` (`110/66`) & `bash scripts/check-governed-surface-pin.sh`
   - `bash scripts/check-release-smoke-sdk-compile.sh`
   - `python3 scripts/tests/slice65_managed_connection_owners.py src/rust/crates/fathomdb-engine/src`
   - `python3 scripts/generate-public-docs.py --check` & `python3 scripts/check-public-doc-truth.py`
   - `./scripts/agent-lint.sh` & `./scripts/agent-verify.sh --tier=fast`
   - Independent **`2× pro`** read-only adversarial code review (Lever #1 targeted `FIX-n` if needed).
