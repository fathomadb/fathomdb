---
title: FathomDB 0.8.39 Slice 40 Plan — read.catalog() and F3 PropertyPredicate (in + Bounded OR)
status: DRAFT
slice: 40
short_name: READ-CATALOG-AND-F3-PREDICATES
target_release: 0.8.39
adrs:
  - ADR-0.8.39-f3-property-predicate-in-and-bounded-or (#111)
  - ADR-0.8.39-governed-read-catalog (#112)
ledger_authority: seq-456
revision: FIX-1
date: 2026-12-23
---

# Slice 40 Plan — `READ-CATALOG-AND-F3-PREDICATES` (`ADR #111` + `ADR #112`)

> **Status:** `DRAFT (FIX-1)` (planning-only artifact; zero source, test, script, lockfile, or release-state edits made). Reconcile against the post-Slice-`30` `dev/0.8.39` commit and pass independent `TIER_DEEP` re-review before starting TDD RED.
>
> **Baseline note:** Live `dev/0.8.39` `HEAD` (`4a57cd737`, branch cut from `origin/main` `f5edfd548`) is pre-Slice-`30` (`64` governed ops / `107` allowlist members / `63` facade types / `50` shared error classes). Per [`slice-30/plan.md`](../slice-30/plan.md), Slice `30` lands `metrics_snapshot` / `metricsSnapshot` advancing the baseline to **`65` governed ops / `109` allowlist members / `68` facade types**. All Slice `40` deltas below are anchored to that **post-Slice-`30`** baseline. *(Note: `dev/design/cross-cutting-change-checklist.md:86,102,111` still displays pre-`0.8.38` counts `49`/`63`/`105`/`61`; authoritative live counts are in `dev/interfaces/README.md:11-13` and `scripts/governed-surface-pin.json:263-268`, plus `slice-30/plan.md:57-68`.)*

---

## 1. Goals, Explicit Non-Goals & Pre-Authorized Scope (`seq-456`)

### 1.1 Goals

1. **Governed `read.catalog()` (`ADR #112`):** Ship a single bounded, snapshot-consistent, `D01` `ScopePolicy`-nondisclosing, `Engine::open_readonly`-compatible store-introspection read across Rust (`fathomdb-engine`, `fathomdb`, `fathomdb-sdk`), Python (`fathomdb-py`, `src/python/fathomdb`), TypeScript (`fathomdb-napi`, `src/ts`), and `fathomdb-mcp` `orient` — clearing `"kinds"` and `"counts"` from `orient`'s `not_in_this_release` list (leaving only `["verdict"]`).
2. **`F3` expanded `PropertyPredicate` (`ADR #111`):** Extend the closed `PropertyPredicate` filter grammar with:
   - non-empty homogeneous scalar **`in`** membership (`String | Int | Float | Bool`, canonicalized/deduplicated/sorted, max `64` items), and
   - bounded disjunctive **`or`** groups (plus nested **`and`** / **`or`** sub-groups up to depth `2`, max `8` branches per group, max `64` total leaf terms, max `512` total filter bind values),
   with additive encode-only `FrozenReadContextV1` `0x50 0x02` context framing (preserving `0x50 0x01` byte-stability and the `468 B` remaining token headroom), lockstep `fdbgev1.` tag-`4` canonical bytes, artifact-scoped source clearing in `evidence/ranked.rs` and `evidence/graph.rs`, safe Path A packed-attr pushdown vs. SQL preselection guarding Schema `41`'s `Int`/`Float`/`missing` sentinel collision, SQL compilation across `search` / `read.list` / `read.canonical_page` / `graph.expand` / `collapse` (`grouped_v1`, subject to its existing fail-closed working-byte ceiling), full Rust/Python/TS parity, `proptest`/`hypothesis` suites, real-DB differential SQL oracle, and `fuzz/` target extensions.
3. **Zero DDL / zero migrations:** `SCHEMA_VERSION = 41` (`40` `TABLE_MANIFEST` tables, `fathomdb-schema/src/lib.rs:22`) remains untouched.
4. **Zero paid API spend (`$0.00`).**

### 1.2 Explicit Non-Goals

- **No MCP `property_predicates` exposure (`seq-456` / `ADR #111` §4.4):** `fathomdb-mcp` `search` and `expand` intentionally continue rejecting `property_predicates` with `invalid_request/unknown_argument`.
- **No `1F` graph pagination / `ResultWire` changes:** `graph_expand/execution.rs:1888` (`complete: true`), `traversal.rs:77,113,169` (`GRAPH_NEIGHBORS_HARD_CAP = 50`, `cte_cap = 2500`), and `graph_expand/codec.rs:1069-1079,1443-1445` (`ResultWire`, `validate_response_coherence`) belong strictly to Slice `50` (`ADR #113`).
- **No backwards-compatibility decoder shim:** `encode_context` (`frozen_read.rs:1270-1329`) and `encode_graph_evidence_request` (`graph_expand/execution.rs:1938-1996`) are encode-only HMAC inputs (`AGENTS.md` §10).
- **No raw SQL, JSON-path DSL, `*_unchecked` builders, or new Cargo crates.**
- **No changes to `core`, `runtime_controls`, `recovery_denylist`, or shared error classes (`50` unchanged).**
- **No `read.catalog(engine, view)` parameter in `0.8.39`:** `read.catalog` takes `engine` alone (matching `read.visibility_state`, `read.projections`, `read.operational_collections`) and always evaluates canonical counts under `ReadView::default()`.

---

## 2. Exact Governed Surface & Pin Math (`seq-456`)

| Artifact / Counter | Post-Slice-`30` Baseline | After Slice `40` | Exact Delta & Notes |
| --- | --- | --- | --- |
| `src/conformance/governed-operation-parity.json` live ops | `65` | **`66`** | **`+1`**: `{"id":"read.catalog","state":"live","signed_members":["read.catalog"],"python":{"locator":"read","spelling":"catalog"},"typescript":{"locator":"read","spelling":"catalog"},"rust":{"locator":"read","spelling":"catalog"}}` (single shared spelling). `F3` adds `+0`. |
| `src/conformance/governed-surface-allowlist.json` `allowlist` | `109` | **`110`** | **`+1`**: append `"read.catalog"`; add `"_slice40_read_catalog_signature"` citing `seq-456` / `ADR #112` (and noting `ADR #111` `F3` adds `0` verbs). |
| `scripts/governed-surface-pin.json` | `counts.allowlist = 109` | **`counts.allowlist = 110`** | Updated **only in Commit 1b** (strict two-commit sequence below). |
| `core` / `recovery_denylist` / `runtime_controls` | `5` / `5` / `2` | **`5` / `5` / `2`** | Unchanged (`REQ-054` / `AC-041` intact). |
| Shared error classes (`ErrorKind::ALL`) | `50` | **`50`** | Unchanged (`1` base + `49` leaf). |
| `scripts/check-sdk-surface-parity.py` `RUST_NON_COMMAND` | `20` entries | **`20` entries (unchanged)** | Do **not** add `read:catalog` — it IS a governed operation. |
| `src/rust/crates/fathomdb/tests/governed_surface.rs:62,168-243,245-249` | `68` types | **`76` types** | **`+8`** net-new re-exports from `fathomdb-engine` added to both `GOVERNED_SURFACE_ALLOWLIST` (`:62`) **and** `type_name::<...>()` resolve-checks (`:168-243`): `CatalogV1`, `CatalogBoundsV1`, `CatalogKindCountV1`, `CatalogPropertyKeyV1`, `CatalogCollectionEntryV1`, `CatalogProjectionEntryV1`, `CatalogEmbedderSummaryV1`, `CatalogNamespaceCountsV1`. (`PropertyPredicate` is already re-exported at `fathomdb/src/lib.rs:204`.) |
| `src/rust/crates/fathomdb-sdk/tests/surface.rs:455,460` | Checks `read::visibility_state` + `metrics_snapshot` | Adds `let _: fn(&Engine) -> Result<CatalogV1> = read::catalog;` + `F3` constructors (`PropertyPredicate::in_list`, `::or`, `::and`) and updates `:455,460` struct literals | Type-pins exact Rust SDK signatures. |
| `src/ts/tests/sdk-surface-parity.test.ts:100` | `65/65` | **`66/66`** | Update assertion regex to `/ok +sdk-surface-parity: typescript 66\/66 live canonical operations/`. |
| `src/ts/tests/surface.test.ts` | Loads allowlist JSON dynamically | Unchanged logic (verifies `read.catalog` live) | Confirm green with built `src/ts/dist/`. |
| `src/python/tests/test_surface.py` & `test_sdk_surface_parity_oracle.py` | Load allowlist/parity JSONs dynamically | Unchanged logic (verify `read.catalog` live) | Confirm green against newly provisioned wheel. |
| `src/python/tests/test_slice130_package_boundary.py:1221-1243` + `src/python/tests/python_surface_additions.json` | Slice `30`'s `slice30_observability_deltas` layered over `slice40_s40_status_deltas` | Append **`slice40_s40_catalog_and_f3_deltas`** tuple reversing `src/python/fathomdb/_fathomdb.pyi` additions for `read_catalog`, catalog DTOs, and `F3` predicate stub signatures | Keeps frozen `native_stub_sha256` intact without modifying the historical pin. |
| `scripts/tests/test_check_governed_surface_pin.sh:148,159,175-284,314,316,397,405,456,466,470,483,569` | `109` allowlist | **`110` allowlist** | Update Arm 0 output check (`:148`), `expected_allowlist` (`:159,175-284`) appending `"read.catalog"`, `expected_counts["allowlist"] = 110`, shape/message strings (`:314,316,397,405`), Arm 1/2/8 count checks (`:456,466,483,569`), Slice `40` provenance assertions, and add `read.catalog` to the `:470` protected-spelling loop. |
| `scripts/tests/test_check_sdk_surface_parity.py:160-183` | `test_repository_contract_is_valid`: `:170` `109`, `:171` `65` | **`:170` `110`, `:171` `66` + `rows["read.catalog"]` assertion** | Assert exact `read.catalog` parity row mirroring `rows["engine.open_readonly"]` at `:173-183`. |
| `scripts/release/smoke/registry-sdk.rs` | Smoke-tests `read::get` + Slice `30` `metrics_snapshot` | Add `let cat = read::catalog(&engine)?;` + `assert_eq!(cat.db_schema_version, 41);` + smoke `PropertyPredicate::in_list` and `::or` | Proves compiled downstream `fathomdb-sdk` consumer surface via `scripts/check-release-smoke-sdk-compile.sh`. |
| `dev/interfaces/README.md:11-13` | `65` ops / `109` members | **`66` ops / `110` members** | Lockstep index count update. |
| `dev/interfaces/contracts/search-filter.md`, `wire.md`, `mcp-tools.md`, `dev/interfaces/{rust,rust-sdk,python,typescript}.md`, `docs/generated/sdk-operation-map.md` | Pre-Slice-`40` | Document `read.catalog`, `F3` grammar + bounds, `0x50 0x02` + `fdbgev1.` tag `4`, and `orient` `not_in_this_release: ["verdict"]`; regenerate `docs/generated/sdk-operation-map.md` via `python3 scripts/generate-public-docs.py --write` | Update in lockstep (`<= 51,200 B` each for `dev/interfaces/**/*.md`; verified by `--check`). |

> **Mandatory two-commit pin sequence (`scripts/check-governed-surface-pin.sh:52-77`):**
>
> 1. **Commit 1a (surface & docs):** Update `src/conformance/governed-surface-allowlist.json` (`109 -> 110`), `src/conformance/governed-operation-parity.json` (`65 -> 66`), `dev/interfaces/README.md:11-13`, interface/contract docs (`search-filter.md`, `wire.md`, `mcp-tools.md`, `{rust,rust-sdk,python,typescript}.md`), and regenerate `docs/generated/sdk-operation-map.md` via `python3 scripts/generate-public-docs.py --write`. Do **not** edit `scripts/governed-surface-pin.json` in Commit 1a.
> 2. **Commit 1b (HITL pin record):** Capture Commit 1a's full commit SHA (`git rev-parse HEAD`), compute `git_blob_sha1` (`git rev-parse <sha>:src/conformance/governed-surface-allowlist.json`) and `sha256` (`sha256sum src/conformance/governed-surface-allowlist.json`), and update `scripts/governed-surface-pin.json` (`pinned_at_commit`, `pinned_at_commit_short`, `git_blob_sha1`, `sha256`, `counts.allowlist = 110`, `allowlist` appending `"read.catalog"`, `ac`, `covers`, and `_comment` recording the prior post-Slice-`30` `git_blob_sha1` / `sha256`). Update `scripts/tests/test_check_governed_surface_pin.sh` and `scripts/tests/test_check_sdk_surface_parity.py`.

---

## 3. `read.catalog()` Design (`ADR #112`, Zero Ambiguity)

### 3.1 Execution Model & `open_readonly` Guarantee

- **Module:** New `src/rust/crates/fathomdb-engine/src/catalog.rs`, declared as `mod catalog;` in `fathomdb-engine/src/lib.rs` and registered as **`governed catalog`** in `dev/tools/module-boundary-policy.txt` (alongside `governed read` and `governed read_api` at `:139-140`).
- **Engine method & dispatch:** `pub fn read_catalog(&self) -> Result<CatalogV1, EngineError>` in `src/rust/crates/fathomdb-engine/src/read_api.rs` (pattern mirrors `read_visibility_state` at `:198-221`), calling `self.ensure_open()?` and dispatching `ReaderRequest::Catalog` (new variant in `src/rust/crates/fathomdb-engine/src/reader_pool.rs:206`).
- **Single `DEFERRED` reader transaction:** `catalog::read_catalog_in_tx(reader, scope, runtime_embedder_summary, attribution, worker_idx)` opens one `begin_attributed_reader_tx(...)` snapshot so every section (`kinds`, `edge_kinds`, `namespace_counts`, `property_keys`, `operational_collections`, `projections`, `embedder`) reads a single consistent WAL state.
- **Zero writer locks, zero writes, `open_readonly`-compatible:** Never touches `self.connection` mutex, never emits DDL/DML/boot writes, never calls CUDA driver APIs on read, and succeeds identically on `Engine::open_readonly` handles (`ADR-0.8.38 #108`).
- **Caller-scope read model:** Takes `ReadView::default()` (strict active, valid-now, unsuperseded, non-inactive, dependency-eligible). `SCHEMA_VERSION = 41` stays completely unchanged.
- **Single spelling across bindings:**
  - Rust facade (`fathomdb`): `Engine::read_catalog(&self) -> Result<CatalogV1, EngineError>` + 8 DTO re-exports.
  - Rust SDK (`fathomdb-sdk`): `pub fn catalog(engine: &Engine) -> Result<CatalogV1>` in `src/rust/crates/fathomdb-sdk/src/read.rs`.
  - Python (`fathomdb-py` + `src/python/fathomdb/read.py`): `read.catalog(engine: Engine) -> CatalogV1` (via PyO3 `read_catalog` using `call_engine(py, ...)` releasing the GIL).
  - TypeScript (`fathomdb-napi` + `src/ts/src/read.ts`): `read.catalog(engine: Engine): Promise<CatalogV1>` (via N-API `readCatalog` using `call_engine(...)`; every `u64` count/bound field in `CatalogV1` uses JS **`number`**, matching live `VisibilityStateV1` at `src/ts/src/read.ts:137-144` — every catalog count/cap is strictly bounded `<= 2_097_152` bytes or `100_000` rows, well below `Number.MAX_SAFE_INTEGER = 2^53 - 1`, and N-API asserts safe-integer conversion via `f64`/`u32`/`i64` range guard).

### 3.2 Budget Constants & Bounded Row-Scan SQL (Mirrored from `src/inspector/src/storage.rs:9-42,976-1205`)

| Constant | Value | Enforcement & Truthfulness Rule |
| --- | --- | --- |
| `CATALOG_SECTION_ITEM_CAP` | `200` | Every declaration/group query uses `LIMIT 201`; seeing row `201` sets that section's `*_complete = false` and `exact = false` (never returns item `201`). |
| `CATALOG_ROW_SCAN_CAP` | `100_000` | Cumulative row-examination cap across `canonical_nodes`, `canonical_edges`, `operational_state`, and `operational_mutations` (`remaining = 100_000 - examined`). Hitting the cap stops scanning, sets that namespace's `*_exact = false`, `exact = false`, and `kinds_complete`/`edge_kinds_complete`/`operational_groups_complete = false` as applicable. |
| `CATALOG_RESPONSE_BYTE_CAP` | `2_097_152` (`2 MiB`) | Matches `storage.rs:9`. Starts with `reserved_envelope_bytes = 65_536` (`storage.rs:28`); each entry's serialized JSON length `+ 2` must fit without exceeding `2_097_152`. Overflow stops appending that section and sets its `*_complete = false` and `exact = false`. |
| `CATALOG_NAME_PREVIEW_BYTES` | `4_096` | UTF-8-boundary-safe prefix truncation (checking `octet_length(col)` against preview length, matching `storage.rs:1020,1052`). If truncated, set `name_complete = false`, section `*_complete = false`, and `exact = false`. |
| `CATALOG_WORK_TIME` | `25_000 ms` (`25 s`) | Checked per row inside every loop (`Instant::now() >= deadline`, matching `storage.rs:10,1005,1038,1104`). Exceeding sets `time_capped = true`, the interrupted section's `*_complete = false`, and `exact = false`. |

- **Mandatory bounded row-by-row SQL (no unbounded `GROUP BY`):** Mirror `src/inspector/src/storage.rs:1095-1105` — iterate each namespace with `ORDER BY write_cursor LIMIT ?remaining` (`canonical_nodes`, `canonical_edges`, `operational_state`) or `ORDER BY rowid LIMIT ?remaining` (`operational_mutations`), checking `Instant::now() >= deadline` on every row and aggregating `kinds`, `edge_kinds`, and per-collection counts in Rust `BTreeMap`s (bounded to `200` keys + `CatalogBudget`). Unbounded SQL `GROUP BY` / `COUNT(*)` scans that ignore `CATALOG_ROW_SCAN_CAP` or `CATALOG_WORK_TIME` are forbidden.

### 3.3 Exact `CatalogV1` DTO Schema (8 Public Types)

```rust
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CatalogV1 {
    pub schema_version: u32,                // Always 1
    pub db_schema_version: u32,             // PRAGMA user_version (41)
    pub exact: bool,                        // AND of all completeness flags && !time_capped
    pub time_capped: bool,
    pub collections_complete: bool,
    pub projections_complete: bool,
    pub kinds_complete: bool,
    pub edge_kinds_complete: bool,
    pub property_keys_complete: bool,
    pub operational_groups_complete: bool,
    pub bounds: CatalogBoundsV1,
    pub kinds: Vec<CatalogKindCountV1>,                         // Active canonical_nodes by kind
    pub edge_kinds: Vec<CatalogKindCountV1>,                    // Active canonical_edges by kind
    pub property_keys: Vec<CatalogPropertyKeyV1>,               // Declared _fathomdb_projection_registry keys
    pub operational_collections: Vec<CatalogCollectionEntryV1>, // Registered operational_collections
    pub projections: Vec<CatalogProjectionEntryV1>,             // Declared projections + dense readiness
    pub embedder: CatalogEmbedderSummaryV1,                     // Runtime availability + 'default' profile metadata
    pub namespace_counts: CatalogNamespaceCountsV1,             // Caller-scoped counts across 4 tables
}
```

Supporting structs (all `#[derive(Clone, Debug, Eq, PartialEq)]`, `#[non_exhaustive]`):

1. `CatalogBoundsV1`: `section_item_cap: u32`, `row_scan_cap: u64`, `response_byte_cap: u64`, `name_preview_bytes: u32`, `work_deadline_ms: u64`, `examined: u64`, `metadata_bytes: u64`, `reserved_envelope_bytes: u64`.
2. `CatalogKindCountV1`: `kind: String`, `name_complete: bool`, `count: u64`, `exact: bool` (sorted by `kind` byte order; counts strictly rows passing caller `ScopePredicate` + `ReadView::default()` + dependency eligibility).
3. `CatalogPropertyKeyV1`: `entity_class: PropertyEntityClass`, `key: String`, `name_complete: bool`, `declared_filterable: bool`, `declared_searchable: bool` (sourced from `_fathomdb_projection_registry` ordered by `(entity_class, name)`).
4. `CatalogCollectionEntryV1`: `name: String`, `name_complete: bool`, `mode: String` (`"append_only_log" | "latest_state"`), `engine_owned: bool` (exact match to `is_engine_owned_collection` in `src/inspector/src/storage.rs:12-20`: `projection_failures`, `erasure_pending_redaction`, `excise_source_audit`, `excise_record_audit`), `payload_available: bool`, `scoped_entry_count: Option<u64>`, `count_exact: bool`.
5. `CatalogProjectionEntryV1`: `entity_class: PropertyEntityClass`, `name: String`, `name_complete: bool`, `roles: Vec<ProjectionRole>`, `fts: bool`, `vector: bool`, `dense_readiness: ProjectionStatusDenseReadiness`.
6. `CatalogEmbedderSummaryV1`: `runtime_available: bool`, `runtime_unavailability_reason: ProjectionRuntimeUnavailabilityReason`, `profile_configured: bool`, `profile_name: Option<String>`, `profile_revision: Option<String>`, `dimension: Option<u32>`, `quant_mode: Option<String>` (read from `_fathomdb_embedder_profiles WHERE profile = 'default'`; **never** exposes filesystem paths, secrets, `model_blob`, or `mean_vec`).
7. `CatalogNamespaceCountsV1`: `nodes: u64`, `edges: u64`, `operational_state_entries: u64`, `operational_mutation_entries: u64`, `nodes_exact: bool`, `edges_exact: bool`, `operational_state_exact: bool`, `operational_mutations_exact: bool`.

### 3.4 `D01` `ScopePolicy` Nondisclosure Contract

- **`canonical_nodes` (`kinds`, `namespace_counts.nodes`):** Every query filters with `scope.append_sql_values("scope", ...)` + `ReadView::default()` existence/state/validity + `dependency_closure::read_eligibility_sql(...)`. Unauthorized, inactive, superseded, out-of-window, or dependency-blocked rows contribute **zero** kinds, **zero** counts, and **zero** existence signals.
- **`canonical_edges` (`edge_kinds`, `namespace_counts.edges`):** Every query filters with `scope.append_sql_values("scope", ...)` + `ReadView::default().edge_existence_sql(...)` + `edge_validity_sql_for_view(...)` + dependency eligibility.
- **`operational_collections`, `operational_state`, `operational_mutations` & `namespace_counts`:**
  - `operational_collections` has no `scope` column (`migrations.rs:745`) — it exposes store-level declared collection metadata only (matching existing `read.operational_collections()`).
  - **Excluded sensitive engine-owned collections:** In **both** the `operational_state` and `operational_mutations` bounded row-scan queries, filter **`WHERE collection_name NOT IN ('erasure_pending_redaction', 'excise_source_audit', 'excise_record_audit')`** (in addition to `scope.append_sql_values("scope", ...)`). Those three collections MUST NOT increment `namespace_counts.operational_state_entries` / `operational_mutation_entries`, MUST NOT affect `*_exact`, and MUST NOT consume `CATALOG_ROW_SCAN_CAP` (`bounds.examined`). In `operational_collections`, those three entries report `payload_available = false`, `scoped_entry_count = None`, and `count_exact = true`.
  - For `projection_failures` and user collections: set `payload_available = true` and compute `scoped_entry_count` from the same bounded `WHERE <scope_sql>` row scan (`latest_state` -> `operational_state`, `append_only_log` -> `operational_mutations`).
  - No cross-scope summary map (`scopes` map from Inspector) is returned to SDK callers (`ADR #112` §2.4).
- **`_fathomdb_projection_registry` (`property_keys`, `projections`):** Store-level declared schema metadata only (no `scope` column, matching existing `read.projections()`). Never queries `canonical_property_values` unscoped; zero leakage of property values or unauthorized-scope key presence.
- **`dense_readiness` (store-level, matching `read_projection_status()`):** Reuses `projection_generation::derive_dense_readiness(connection, runtime_embedder_available)` (`src/rust/crates/fathomdb-engine/src/projection_generation.rs:2443-2455`, backed by `connection_has_pending_projection_work` at `src/rust/crates/fathomdb-engine/src/projection_worker.rs:1291`) inside the same deferred reader snapshot. This is explicitly a **store-level** runtime readiness indicator (identical to existing `read.projection_status()`, never per-scope record enumeration, never invoking runtime model loads or CUDA calls).

### 3.5 `fathomdb-mcp` `orient` Integration

- `src/rust/crates/fathomdb-mcp/src/tools.rs:675-681` (`struct OrientRead`): Add `catalog: CatalogV1` to `OrientRead`.
- `src/rust/crates/fathomdb-mcp/src/tools.rs:755-833`: Call `let catalog = read::catalog(engine)?;` inside `ctx.run(&store, |engine| ...)`, keeping existing `visibility_state`, `projections`, `projection_status`, and `embedding_readiness` calls (reusing `catalog` for `kinds` and `counts`, keeping `vector_coverage` from `projection_status` unchanged).
- `src/rust/crates/fathomdb-mcp/src/output.rs:335-348`:
  - Add `#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)] #[serde(rename_all = "snake_case")] pub enum CatalogStatusWord { Available, Partial }`.
  - Add `#[derive(Clone, Debug, Serialize, JsonSchema)] pub struct CatalogKindCountOut { pub kind: String, pub name_complete: bool, pub count: u64, pub exact: bool }`.
  - Add `#[derive(Clone, Debug, Serialize, JsonSchema)] pub struct CatalogKindsOut { pub status: CatalogStatusWord, pub exact: bool, pub time_capped: bool, pub items: Vec<CatalogKindCountOut> }`.
  - Add `#[derive(Clone, Debug, Serialize, JsonSchema)] pub struct CatalogCountsOut { pub status: CatalogStatusWord, pub exact: bool, pub nodes: u64, pub edges: u64, pub operational_state_entries: u64, pub operational_mutation_entries: u64, pub nodes_exact: bool, pub edges_exact: bool, pub operational_state_exact: bool, pub operational_mutations_exact: bool }`.
  - Exact completeness mapping:
    - `kinds_exact = catalog.kinds_complete && !catalog.time_capped`; `kinds.status = if kinds_exact { Available } else { Partial }`; `kinds.exact = kinds_exact`; `kinds.time_capped = catalog.time_capped`.
    - `counts_exact = catalog.namespace_counts.nodes_exact && catalog.namespace_counts.edges_exact && catalog.namespace_counts.operational_state_exact && catalog.namespace_counts.operational_mutations_exact && !catalog.time_capped`; `counts.status = if counts_exact { Available } else { Partial }`; `counts.exact = counts_exact`.
  - Replace `pub kinds: Unavailable` and `pub counts: Unavailable` in `OrientOutput` with `CatalogKindsOut` and `CatalogCountsOut`, and shrink `pub not_in_this_release: [&'static str; 3]` -> **`[&'static str; 1]`** with value **`["verdict"]`** (`tools.rs:828`).
- `render_orient` (`tools.rs:683-753`): Emit `kinds: j` and `counts: j` compact JSON lines (preserving `status`/`exact`/`time_capped` and per-namespace `*_exact` flags truthfully) and `not_in_this_release=["verdict"]`.
- Tests & docs to update in lockstep:
  - `src/rust/crates/fathomdb-mcp/tests/field_census.rs:105,197-203` (replace `"kinds.status counts.status"` with exact new leaf paths `kinds.status kinds.exact kinds.time_capped kinds.items[].kind kinds.items[].name_complete kinds.items[].count kinds.items[].exact counts.status counts.exact counts.nodes counts.edges counts.operational_state_entries counts.operational_mutation_entries counts.nodes_exact counts.edges_exact counts.operational_state_exact counts.operational_mutations_exact`; `orient` omitted becomes `vec![]`).
  - `src/rust/crates/fathomdb-mcp/tests/slice90_omission.rs:19` (`json!(["verdict"])`).
  - `src/rust/crates/fathomdb-mcp/tests/mcp_frozen_evidence.rs:410` (`json!(["verdict"])`).
  - `src/rust/crates/fathomdb-mcp/src/tools.rs:3664,3667` unit test expectations.
  - `dev/interfaces/mcp-tools.md:41,74,113-117`.

---

## 4. `F3` Expanded `PropertyPredicate` (`in` + Bounded OR) Design (`ADR #111`, Zero Ambiguity)

### 4.1 Closed Grammar & Language Representations

- **Rust (`src/rust/crates/fathomdb-engine/src/properties.rs:137-144`):**
  Replace the single-variant `pub struct PropertyPredicate { key, op, value }` with a closed 4-variant enum (pre-1.0, zero dual-field drift, zero compat shims — ensures `source_filter.property_predicates.clear()` in `evidence/ranked.rs:737` and `evidence/graph.rs:226,995` automatically clears **all** `in`, `and`, and `or` trees):

  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub enum PropertyPredicate {
      /// Scalar comparison leaf (`eq | ne | lt | lte | gt | gte`).
      Compare {
          key: String,
          op: PropertyComparisonOp,
          value: PropertyValue,
      },
      /// Closed non-empty homogeneous scalar membership test (`in`).
      In {
          key: String,
          values: Vec<PropertyValue>,
      },
      /// Bounded conjunctive sub-group (`and`).
      And(Vec<PropertyPredicate>),
      /// Bounded disjunctive group (`or`).
      Or(Vec<PropertyPredicate>),
  }
  ```

  Provide constructors `PropertyPredicate::compare(key, op, value)`, `PropertyPredicate::in_list(key, values)`, `PropertyPredicate::and(predicates)`, and `PropertyPredicate::or(predicates)`. `PropertyComparisonOp` remains `{ Eq, Ne, Lt, Lte, Gt, Gte }`.
- **Wire JSON (`src/rust/crates/fathomdb-engine/src/graph_expand/codec.rs:67-71,158-212`):**
  Closed object discriminator by key set and `op`:
  - `Compare`: `{"key": string, "op": "eq"|"ne"|"lt"|"lte"|"gt"|"gte", "value": scalar}` (unchanged JSON shape).
  - `In`: `{"key": string, "op": "in", "values": [scalar, ...]}` (closed keys `["key", "op", "values"]`).
  - `And`: `{"op": "and", "predicates": [...]}` (closed keys `["op", "predicates"]`).
  - `Or`: `{"op": "or", "predicates": [...]}` (closed keys `["op", "predicates"]`).
  Reject any extra/unknown key, mixed-key object (e.g., `value` with `op: "in"` or `values` with `op: "eq"`), or unknown `op`, enforcing the exact §4.2 recursive tree bounds with nested RFC 6901 `fieldPath`s (e.g., `/edgePredicates/0/predicates/1/values`).
- **Python (`src/python/fathomdb/types.py:90-95,789-790,1028,1363`):** Keep existing `PropertyPredicate(key, op, value)` dataclass for scalar comparisons (no break to existing Python callers) and add frozen dataclasses `PropertyInPredicate(key, values, op="in")`, `PropertyAndGroup(predicates, op="and")`, `PropertyOrGroup(predicates, op="or")`, exporting union alias `PropertyPredicateExpr`. Re-export from `fathomdb/__init__.py` and update `fathomdb-py/src/types.rs:109-185`, `fathomdb-py/src/engine.rs:975,1017,1045,1111,1125,1139,1186,1200,1213`, `src/python/fathomdb/_sdk_open.py:218,250-262`, `src/python/fathomdb/read.py:320-321`, `src/python/fathomdb/_sdk_search.py:268-269,762-763,912-913,940-941`, and `src/python/fathomdb/filter.py:112,127,137,194` (rejecting `bool` masquerading as `int` inside `in` homogeneity checks via `isinstance(v, bool)` guard!).
- **TypeScript (`src/ts/src/properties.ts:17-60`):** Keep `PropertyPredicate` interface for scalar comparisons and add `PropertyInPredicate { key: string; op: "in"; values: PropertyValue[] }`, `PropertyAndGroup { op: "and"; predicates: PropertyPredicateExpr[] }`, `PropertyOrGroup { op: "or"; predicates: PropertyPredicateExpr[] }`, exporting union `PropertyPredicateExpr`. Update `encodePropertyPredicate` / `decodeNativePropertyPredicates`, `src/rust/crates/fathomdb-napi/src/read_search.rs:35-245`, `src/ts/src/search.ts:801-885`, `src/ts/src/read.ts`, `src/ts/src/evidence.ts`, `src/ts/src/graph.ts`, and `src/ts/src/binding.ts`.
  - **TS `-0` homogeneity caveat (`src/ts/src/properties.ts:53-58`):** `encodePropertyScalar` encodes `Object.is(value, -0)` as **`float` (`0`)**, whereas `0` and `1` (safe JS integers) encode as **`int`**. Therefore, `[-0, 0]` fails homogeneity as mixed `float`/`int`! Callers targeting `Int` MUST pass uniform integer values (`0`, `1`, or `bigint`); callers targeting `Float` must not mix bare JS integer literals with `-0` or fractional floats. (Once validated as `Float`, `-0.0` normalizes to `+0.0` identically across Rust/Python/TS.)

### 4.2 Exact Bounds, Canonicalization & Fail-Closed Error Mapping

| Constant / Rule | Exact Value / Rule | Authority & Refusal Behavior |
| --- | --- | --- |
| `MAX_IN_LIST_CARDINALITY` | **`64`** raw items per `In` node (checked **before** deduplication) | `ADR #111`; fail closed (prevents sort/dedup DoS via duplicate padding) |
| Empty `In` list | `values.is_empty()` forbidden | `ADR #111`; fail closed (never compiles to `FALSE` or `TRUE`) |
| `In` homogeneity | All elements in `values` MUST share exact `PropertyValue` variant (`String`, `Int`, `Float`, or `Bool`) | `ADR #111`; fail closed (mixed `Int`/`Float`, `Int`/`Bool`, etc. rejected) |
| Scalar guards | Key non-empty, no `\0` or `\x1e`; string values no `\0` or `\x1e`; floats finite; `-0.0` normalized to `+0.0`; ordering ops (`lt/lte/gt/gte`) invalid on `Bool` | Existing `properties.rs:324-366`; fail closed |
| `In` canonicalization | Deduplicate equal canonical values (with `-0.0 == +0.0`), sort canonically (`String`: UTF-8 bytes; `Int`: `i64::cmp`; `Float`: `f64::total_cmp`; `Bool`: `false < true`) before encoding digests, `fdbgev1.`, and SQL binds | `ADR #111`; identical logical sets yield identical digests |
| `MAX_PREDICATE_DEPTH` | **`2`** (top-level implicit AND list = depth `0`; `Compare`/`In` do not increase depth; each entered `And`/`Or` group increments depth by `1`; depth `>= 3` fails closed) | `ADR #111`; fail closed |
| Empty `And` / `Or` | `predicates.is_empty()` forbidden | `ADR #111`; fail closed |
| `MAX_OR_BRANCHES` / `MAX_GROUP_BRANCHES` | **`8`** raw branches per `Or` (`ADR #111`) or `And` group (slice-level safety tightening preventing `And` fan-out past `8` inside `Or`; checked before dedup) | `ADR #111` + slice-level tightening; fail closed |
| `MAX_TOTAL_PREDICATE_TERMS` | **`64`** total leaf (`Compare` + `In`) terms across the entire expression tree (matches `CONTEXT_MAX_ATTRIBUTES = 64` at `frozen_read.rs:24,180`). **Decision on `graph_expand/execution.rs:356`:** raise the existing top-level `32` limit to **`64`** so `search`, `read.*`, `FrozenReadContextV1`, and `graph.expand` share one consistent ceiling (still capped by `MAX_PREDICATE_DEPTH = 2` and `MAX_TOTAL_PREDICATE_BIND_VALUES = 512`). | `ADR #111` (unified `64`-term ceiling); fail closed |
| `MAX_TOTAL_PREDICATE_BIND_VALUES` | **`512`** total raw scalar bind values summed across all leaf terms (`1` per `Compare`, `values.len()` per `In`) in one filter expression (bounds `search_expand`'s `3x` repetition in `traversal.rs:176-196` to `<= ~1,750 << 32,766` SQLite `SQLITE_MAX_VARIABLE_NUMBER`) | **Slice-level safety tightening** beyond `ADR #111`; fail closed |
| `CONTEXT_MAX_BYTES` | **`64 KiB`** (`frozen_read.rs:23,187`) | `FrozenReadErrorReason::ContextInvalid` at `"/eligibility"` |
| `TOKEN_MAX_BYTES` | **`1,024 B`** (`frozen_read.rs:22,274`); `556 B` scoped / `492 B` unscoped unchanged (**`468 B` headroom preserved**) | `FrozenReadErrorReason::TokenTooLarge` at `"/token"` |

**Per-surface fail-closed error mapping (preserving existing contracts, zero caller-value echo on `WriteValidation`):**

- **Frozen read context (`frozen_read.rs:167-191`):** Inside `validate_context`, call the **shared recursive tree validator** (`properties::validate_property_predicate_tree(&context.eligibility.property_predicates)`) **before** calling `encode_context(context)`, mapping any failure to `FrozenReadError { reason: FrozenReadErrorReason::ContextInvalid, field_path: "/eligibility/propertyPredicates" }`. (The `bytes.len() > CONTEXT_MAX_BYTES` check at `:187` continues mapping to `"/eligibility"`.)
- **Query-time filter validation (`properties.rs:369-372`, `filter.rs:494-543`, `read.rs:408`, `search/fusion_stage.rs:424`, `search/projected_text.rs:102`, `fathomdb-sdk/src/guard.rs:109`, `fathomdb-py/src/types.rs:109`, `src/ts/src/properties.ts:38`):** returns `EngineError::InvalidFilter { reason }` (static reason string describing the violated bound/rule; never silently clamped).
- **Graph expand (`graph_expand/execution.rs:351-370,446-455`, `graph_expand/codec.rs:158-212`):** returns `EngineError::GraphExpansion(GraphExpansionErrorV1 { reason: GraphEdgePredicatesInvalid | GraphTargetPredicatesInvalid | GraphContextInvalid, field_path })` using RFC 6901 nested paths (e.g., `/edgePredicates/0/predicates/1/values`).
- **Write-path property map / FFI shape checks:** keep Slice `30`'s static zero-echo `EngineError::WriteValidation { field: Option<&'static str>, reason: &'static str }` contract for any write-path property validation, and `InvalidArgument` where SDK/FFI input shape validation rejects malformed non-filter structs (e.g., null container, wrong Python/N-API type outside filter predicates).
- **Grouped search working memory ceiling (`collapse/sources.rs:170,241-277`):** `grouped_v1` enforces fixed fail-closed ceilings (`16,384 B` SQL+params at `:170`, `49,152 B` preflight working bound at `:273`). Update `working_bound` to recurse over `Compare`/`In`/`And`/`Or`, charging `1024 + key.len() + sum(scalar_len_or_32)` per leaf and `256` per group. **Important limit:** Because of those existing `16,384 B` / `49,152 B` ceilings, large `F3` trees (e.g., max `64`-item `in` lists or deep `8`-branch `or` groups approaching `512` binds) **fail closed with `InvalidArgument` (`bound_error()`)** under `grouped_v1`; small `F3` trees that fit within `16,384` / `49,152` execute normally. Slice `40` does NOT raise `collapse`'s memory ceilings.

### 4.3 Additive Encode-Only `FrozenReadContextV1` (`0x50 0x02`) & `fdbgev1.` Framing

1. **`encode_context` (`src/rust/crates/fathomdb-engine/src/frozen_read.rs:1288-1329`):**
   - If `property_predicates` is empty: emit nothing (byte-identical to before).
   - If **every** top-level element is `PropertyPredicate::Compare`: emit existing **`[0x50, 0x01]`** encoding **byte-for-byte unchanged** (`frozen_read.rs:1289-1327`).
   - Otherwise (any `In`, `And`, or `Or` anywhere in the tree): emit **`[0x50, 0x02]`** + `encode_u32(dedup_sorted_nodes.len())` + recursively encoded canonical nodes sorted lexicographically by encoded bytes and **deduplicated** at every level (top-level implicit AND, `And`, and `Or` all deduplicate identical canonical sibling nodes so `[P, P]` hashes identically to `[P]` and `P OR Q` hashes identically to `Q OR P`).
   - Shared helper `pub(crate) fn encode_predicate_node_v2(node: &PropertyPredicate, out: &mut Vec<u8>)` in `properties.rs` reusing existing **`pub(crate)`** helpers `crate::frozen_read::encode_u32` (`frozen_read.rs:1541`) and `crate::frozen_read::encode_string` (`frozen_read.rs:1553`) — emits the 1-byte node tag **`0x01..=0x04` first**:
     - `0x01` (`Compare`): `0x01 || encode_string(key) || op_byte(1..=6) || encode_scalar_v2(value)`
     - `0x02` (`In`): `0x02 || encode_string(key) || val_tag(1..=4) || encode_u32(dedup_sorted.len()) || payloads...`
     - `0x03` (`And`): `0x03 || encode_u32(dedup_sorted_children.len()) || children...`
     - `0x04` (`Or`): `0x04 || encode_u32(dedup_sorted_children.len()) || children...`
     - Scalar tags: `1` = String (`u32 len || utf8`), `2` = Int (`i64 LE`), `3` = Float (`normalized f64 bits LE`, `-0.0 -> 0.0`), `4` = Bool (`0u8 | 1u8`).
   - **Zero token bloat:** `encode_context` feeds `digest(CONTEXT_DOMAIN, &context_bytes)` (`frozen_read.rs:260`) into the fixed 32-byte `binding.context_digest`. The serialized `FrozenReadContextV1` token stays **`492 B` unscoped / `556 B` scoped**, preserving the full **`468 B` remaining headroom** under `TOKEN_MAX_BYTES = 1,024 B`.
2. **`fdbgev1.` canonical bytes (`src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs:1896-1996`):**
   - If both `edge_predicates` and `target_predicates` contain only `Compare`: emit existing tag **`1`** (`execution.rs:1983-1987`) **byte-for-byte unchanged**.
   - If either contains any `In`, `And`, or `Or`: emit tag **`4`** (disjoint from `1` = simple predicates, `2` = `as_of_write_cursor`, `3` = `as_of_epoch_ms`) followed by `encode_sorted_predicates_v2(&mut bytes, &value.edge_predicates)` and `encode_sorted_predicates_v2(&mut bytes, &value.target_predicates)` calling the **same** `properties::encode_predicate_node_v2` helper (also deduplicating and sorting top-level siblings identically to `0x50 0x02`).
   - `fdbgev1.` token length stays exact **`704` chars** (`dev/interfaces/wire.md:124`).
3. **Artifact-scoped source clearing (`evidence/ranked.rs:731-737`, `evidence/graph.rs:226,995`):**
   - Because `SearchFilter.property_predicates: Vec<PropertyPredicate>` remains the single field holding all `Compare`, `In`, `And`, and `Or` trees, `source_filter.property_predicates.clear()` clears the entire predicate tree atomically on source re-authorization while preserving access-bearing attributes, metadata, lifecycle, and `ScopePolicy`. Add explicit regression tests covering `in` and `or` trees on both ranked and graph evidence resolution.

### 4.4 Path A Packed-Attr Pushdown vs. SQL Preselection (Sentinel-Collision Guard)

Schema `41`'s `_fathomdb_vector_chunk_attrs` slot encoding (`src/rust/crates/fathomdb-engine/src/projection_registry.rs:1627-1634`) is:

- `String(s)` -> `"\u{1}" + s` (disjoint `\u{1}` prefix)
- `Bool(true)` -> `"\u{2}b:1"`, `Bool(false)` -> `"\u{2}b:0"` (disjoint `\u{2}` prefix)
- **`Int(_)`, `Float(_)`, and absent/`missing` -> ALL collide at `""`!**

Exact pushdown eligibility & intersection rules (`filter.rs:593-596`, `vector_arm.rs:149-259`, `packed_vector/mod.rs:145-172,580-680`):

1. **Update `is_packed_pushable_property_predicate` (`filter.rs:593-596`):** Returns `true` strictly for:
   - `Compare { op: Eq | Ne, value: String(_) | Bool(_) }`, and
   - `In { values, .. }` where `values` is non-empty homogeneous `String` or `Bool`.
   Returns `false` for all `Int`/`Float`, range ops (`Lt|Lte|Gt|Gte`), and all `And`/`Or` group nodes.
2. **Add `PackedAttrOp::InSet(&'a [&'a str])` (`packed_vector/mod.rs:146-152`) & `OwnedPackedAttr::InSet { key: String, values: Vec<String> }` (`vector_arm.rs:182-185`):**
   - `Compare { op: Eq, value: String(s) | Bool(b) }` -> `PackedAttrOp::Eq(encoded)`
   - `Compare { op: Ne, value: Bool(b) }` -> `PackedAttrOp::Eq(encoded(!b))`
   - `Compare { op: Ne, value: String(s) }` -> `PackedAttrOp::NeWithPrefix { required_prefix: "\u{1}", excluded_value: encoded(s) }` (rejects `""` and `"\u{2}*"`)
   - `In { key, values }` (`String`) -> `PackedAttrOp::InSet(encoded_strings)` (every element starts with `"\u{1}"`, so `Int`/`Float`/`Bool`/`missing` at `""` / `"\u{2}*"` NEVER match!)
   - `In { key, values }` (`Bool`) -> `PackedAttrOp::Eq(encoded)` for singleton `[true]` / `[false]`, or `PackedAttrOp::InSet(&["\u{2}b:0", "\u{2}b:1"])` for `[false, true]` (matches **only** present booleans; rejects `String`, `Int`, `Float`, and `missing`!).
3. **`compile_attr_predicates` (`packed_vector/mod.rs:580-679`) intersection rules for `CompiledKeyAttrMatcher::InSet(Vec<&'a [u8]>)`:**
   - `InSet(a)` × `InSet(b)` -> retain elements in both `a` and `b`; return **`None`** (compile-time contradiction / zero matches) if empty.
   - `InSet(a)` × `Eq(v)` (symmetric) -> `Exact(v)` if `a.contains(&v)`, else **`None`**.
   - `InSet(a)` × `PrefixExcluding { required_prefix, excluded }` (symmetric) -> filter `a` to elements where `x.starts_with(required_prefix) && !excluded.contains(&x)`; return **`None`** if empty, `Exact(x)` if length `1`, else `InSet(filtered)`.
4. **MUST route through SQLite preselection (`build_vector_preselection_sql` -> `PackedVectorStore::score_preselected_rowids_filtered_for_vector_arm` at `vector_arm.rs:171-180`):**
   - **ANY** `Int` or `Float` leaf (`Compare` or `In`), because `Int`/`Float`/`missing` collide at `""` in `_fathomdb_vector_chunk_attrs`.
   - **ANY** range op (`Lt | Lte | Gt | Gte`).
   - **ANY** `Or` or `And` group node in `0.8.39`.
   - **ANY** relaxed `ReadView` (`include_superseded || include_inactive`), which evaluates inline against `properties > body` JSON (`filter.rs:1139-1168,1310-1356`).

### 4.5 SQL Compilation Across All 4 Query Surfaces (+ `collapse` & `graph_arm`)

All compiled SQL strictly uses `?N` positional binds (`ADR-0.8.0` D-F4) and handles `Int`/`Float` cross-numeric comparisons truthfully:

- **Schema `41` precision (`canonical_property_values`, `migrations.rs:32-46`):**
  The table CHECK constraint guarantees `text_val IS NOT NULL` ⇔ `string`, `num_val IS NOT NULL` ⇔ `integer|float`, `bool_val IS NOT NULL` ⇔ `boolean`. `num_val` stores exact SQLite `INTEGER` (`i64`) or `REAL` (`f64`), preserving exact `i64` vs `f64` ordering in SQLite `3.54.1` without `f64` 53-bit truncation on `Int` values (`> 2^53`). For `In`, bind `TEXT` (`text_val IS NOT NULL`), `INTEGER` (`num_val IS NOT NULL`), normalized `REAL` (`-0.0 -> 0.0`, `num_val IS NOT NULL`), or `INTEGER 0/1` (`bool_val IS NOT NULL`).
- **Recursive compiler `append_property_expr_cpv_sql` (active `ReadView`) & `append_property_expr_inline_sql` (relaxed/historical `ReadView`):**
  - Top-level `Compare`-only lists keep the existing `select_cpv_driver_predicate` + `group_cpv_predicates_by_key` fast path (`filter.rs:629-686,802-828,1086-1138`, `read.rs:453-475,669-683`).
  - When a top-level `In` is present and `!relaxed`, `select_cpv_driver_predicate` may drive from `cpv_0` using `cpv_0.entity_class = 'node' AND cpv_0.attr_name = ?k AND cpv_0.<col> IS NOT NULL AND cpv_0.<col> IN (?v1, ..., ?vm)`. **Critical `read.canonical_page` rule (`read.rs:726-753`):** set **`driver_is_eq = false`** for `In` drivers so `canonical_page` emits **`+cpv_0.write_cursor > ?after_idx`** and **`ORDER BY n.write_cursor ASC`**, steering SQLite onto the partial secondary index `canonical_property_values_{text,num,bool}_idx` rather than scanning the clustered PK with a temp B-tree; verify via an `EXPLAIN QUERY PLAN` test!
  - Every `Or` / `And` node compiles as a parenthesized SQL boolean expression over recursive `EXISTS(SELECT 1 FROM canonical_property_values {cpv_alias} WHERE {cpv_alias}.entity_class = 'node' AND {cpv_alias}.write_cursor = +{alias}.write_cursor AND {cpv_alias}.attr_name = ?k AND +{cpv_alias}.<col> IS NOT NULL AND ...)` leaves — **unary `+` ONLY on the outer `{alias}.write_cursor` and inner value columns** (NEVER on `{cpv_alias}.write_cursor`, matching live `filter.rs:896` and `graph_expand/execution.rs:602,614,627` so the clustered `WITHOUT ROWID` `PRIMARY KEY(entity_class, write_cursor, attr_name)` stays an `O(log N)` point lookup!).
  - On inline/relaxed/historical evaluation (`append_inline_property_predicate`, `filter.rs:913-991`), compile `In`, `And`, and `Or` recursively against `properties` JSON first and `body` JSON fallback only when the key is absent from `properties`.
  - **Surface-by-surface coverage:**
    1. **`search` / `search_frozen` / `search_with_evidence` / `search_text_only` / `search_projected_text`:** `filter.rs` (`build_vector_preselection_sql`, `append_node_eligibility_sql_view`, `text_hit_passes_filter_with_inline`, `hit_property_predicates_pass_filter` -> recursive `eval_property_predicate` + `validate_property_predicates_on_snapshot` recursing over every leaf key in `_fathomdb_projection_registry`). Edge hits still fail closed (`AND 0` at `filter.rs:1405,1871`) when any node-scoped `property_predicates` entry is non-empty.
    2. **`read.list` (`src/rust/crates/fathomdb-engine/src/read.rs:442-530`):** Supports `In`/`And`/`Or` via `FilterTerm::Property` + recursive `append_node_eligibility_sql_view` and `cpv_0` driver when single-key `Compare` or `In` qualifies.
    3. **`read.canonical_page` (`src/rust/crates/fathomdb-engine/src/read.rs:659-764`):** Same recursive `append_node_eligibility_sql_view` + `cpv_0` driver (`driver_is_eq = false` for `In`) under `FrozenReadContextV1` (`0x50 0x02`).
    4. **`graph.expand` (`src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs:1388-1423,1562-1569,1619-1655`) & `search_expand` (`traversal.rs:163-196`) & `graph_arm` (`search/graph_arm.rs:220-240,408-417,650-659`):**
       - Recursive `eval_property_predicate` runs inline for every `edge_predicates` and `target_predicates` tree (always preserving `edge_predicates` before `visited_by_seed` and `target_predicates` at terminal depth only!).
       - Recursive CPV prefilter pushdown runs for top-level `Compare`/`In` leaves (and `Or`/`And` trees whose leaf keys are ALL declared `Filterable` with `source.is_none()` when `!AsOf` and `!relaxed`); inline `eval_property_predicate` remains authoritative.
    5. **`collapse` (`grouped_v1`, `src/rust/crates/fathomdb-engine/src/collapse/sources.rs:170,241-277`):** Uses `append_node_eligibility_sql_view` directly; recursive `working_bound` enforces exact accounting and fails closed with `InvalidArgument` (`bound_error()`) for trees exceeding `16,384 B` / `49,152 B` (see §4.2).

### 4.6 `fuzz/` Target Extensions (`ADR #111` + `AGENTS.md` §10 / `cross-cutting-change-checklist.md` §7)

Keep `libfuzzer-sys` / `arbitrary` strictly inside standalone `fuzz/` (`exclude = ["fuzz"]`):

1. **`fuzz/fuzz_targets/fuzz_property_predicates.rs`:** Add `Arbitrary` generation for `In` (empty, mixed-type, duplicates, `-0.0`, `NaN`/`Inf`, `i64::MIN`/`MAX`, lengths `0..=70`), `And`/`Or` groups (empty, depth `0..=4`, branch count `0..=10`, term counts up to `70`, bind totals up to `600`). Assert zero panics, fail-closed validation on every bound violation, and **differential equality** between Path A search / preselection / `read.list` / `read.canonical_page` / `graph.expand` and canonical inline `eval_property_predicate` over the same fixture DB.
2. **`fuzz/fuzz_targets/fuzz_query_filter.rs:10,108,129,218`:** Update `arb_prop_pred` for the `PropertyPredicate` enum and exercise `In`/`And`/`Or` filter lowering + `search_filter` validation.
3. **`fuzz/fuzz_targets/fuzz_wire_codecs.rs`:** Feed arbitrary JSON/bytes into `decode_graph_expand_request_v1` exercising `op: "in"`, `values`, `op: "or"`, `op: "and"`, nested depth `> 2`, unknown keys, mixed `value`/`values`, and verify round-trip stability and deterministic refusal paths.
4. **`fuzz/fuzz_targets/fuzz_auth_tokens.rs`:** Exercise `FrozenReadContextV1` mint/authenticate with `0x50 0x01` vs `0x50 0x02` (`in`/OR predicates), confirming `token.len() <= 1024`, byte-identical `0x50 0x01` for simple predicates, digest divergence when flipping `in` membership or `And`/`Or`, and `fdbgev1.` tag-`4` round-trip/tamper rejection (`704` chars exact).

---

## 5. Exact File Ownership & Blast Radius

- **Engine (`src/rust/crates/fathomdb-engine/`):**
  - *New:* `src/catalog.rs` (registered `governed catalog` in `dev/tools/module-boundary-policy.txt`).
  - *Modified:* `src/lib.rs`, `src/reader_pool.rs`, `src/read_api.rs`, `src/read.rs`, `src/properties.rs`, `src/filter.rs`, `src/frozen_read.rs`, `src/packed_vector/mod.rs`, `src/search/vector_arm.rs`, `src/search/graph_arm.rs`, `src/collapse/sources.rs`, `src/graph_expand/codec.rs`, `src/graph_expand/execution.rs`, `src/graph_expand/traversal.rs` (bind count check), `src/evidence/ranked.rs` & `src/evidence/graph.rs` (verify + test `.clear()`).
  - *Pre-1.0 struct->enum literal updates:* `src/read.rs` inline tests, `src/filter.rs` inline tests, `src/properties.rs` inline tests, `src/graph_expand/mod.rs`, `src/graph_expand/execution.rs:2025-2035,2113-2128`, `src/collapse/tests.rs`, plus all **15** test files under `tests/`:
    - `default_slices/slice38_graph_predicates_and_seeding.rs`
    - `default_slices/slice38_historical_graph.rs`
    - `default_slices/slice40_explain_cosine.rs:320`
    - `default_slices/slice40_reopen_cursor_and_projection_ns.rs`
    - `default_slices/slice41_evidence_property_predicates.rs:259,428,507,637,793`
    - `op_hooks_suite/slice38_properties_and_indexes.rs`
    - `test_hooks_projections/slice40_filter_unification.rs`
    - `slice30_logical_export_v2.rs`
    - `slice38_query_plans.rs`
    - `slice50_fuzz_regressions.rs`
    - `slice50_lightweight_controls.rs`
    - `slice50_logical_export_and_rebuild.rs:465,521`
    - `slice53_rich_upgrade_paths.rs`
    - `slice56_stateful_models.rs`
    - `slice60_harvested_vector_vv.rs`
- **Facade, SDKs & CLI tests:**
  - `src/rust/crates/fathomdb/{src/lib.rs,tests/governed_surface.rs,tests/reexports.rs}` (`governed_surface.rs:62,168-243,245-249`: `68 -> 76`).
  - `src/rust/crates/fathomdb-sdk/{src/lib.rs,src/read.rs,src/guard.rs,tests/surface.rs,tests/behavior.rs}` (`surface.rs:455,460`).
  - `src/rust/crates/fathomdb-cli/tests/slice50_backup_restore_rebuild.rs:23,419,470`.
  - `src/rust/crates/fathomdb-py/src/{lib.rs,read_search.rs,types.rs,engine.rs}` (`engine.rs:975,1017,1045,1111,1125,1139,1186,1200,1213`) + `src/python/fathomdb/{__init__.py,read.py,types.py,filter.py,_sdk_open.py,_sdk_search.py,graph.py,_fathomdb.pyi}`.
  - `src/rust/crates/fathomdb-napi/src/{lib.rs,read_search.rs,shared.rs,types.rs}` + `src/ts/src/{index.ts,read.ts,properties.ts,search.ts,evidence.ts,graph.ts,binding.ts}` (`search.ts:801-885`; no `filter.ts` exists).
- **MCP:**
  - `src/rust/crates/fathomdb-mcp/src/{tools.rs,output.rs}` (`tools.rs:675-681,683-753,755-833,3664,3667`) + `tests/{field_census.rs,slice90_omission.rs,mcp_frozen_evidence.rs}` + new `orient` catalog truncation/scope test + MCP `search`/`expand` rejection test confirming `property_predicates` remains `invalid_request/unknown_argument`.
- **Conformance, Pins, Smoke & Docs:**
  - `src/conformance/{governed-operation-parity.json,governed-surface-allowlist.json}`
  - `scripts/governed-surface-pin.json` (Commit 1b ONLY)
  - `scripts/tests/test_check_governed_surface_pin.sh` (`:148,159,175-284,314,316,397,405,456,466,470,483,569`)
  - `scripts/tests/test_check_sdk_surface_parity.py` (`:170,171` + `rows["read.catalog"]`)
  - `scripts/release/smoke/registry-sdk.rs`
  - `src/ts/tests/sdk-surface-parity.test.ts` (`65/65 -> 66/66`)
  - `src/python/tests/{test_slice130_package_boundary.py,python_surface_additions.json,test_filter_unification.py}`
  - `dev/interfaces/{README.md,wire.md,mcp-tools.md,rust.md,rust-sdk.md,python.md,typescript.md,contracts/search-filter.md}`
  - `docs/generated/sdk-operation-map.md` (regenerated via `python3 scripts/generate-public-docs.py --write`)
- **Standalone Fuzz:**
  - `fuzz/fuzz_targets/{fuzz_property_predicates.rs,fuzz_query_filter.rs,fuzz_wire_codecs.rs,fuzz_auth_tokens.rs}`

---

## 6. TDD RED -> GREEN Commit Plan, Property Tests & Differential SQL Oracle

Execute inside an isolated linked worktree `/mnt/data/worktrees/fathomdb-0.8.39-s40` (one writer per checkout).

1. **Commit 1a — Governed Surface Manifests & Docs (`read.catalog` `65 -> 66`, `109 -> 110`):**
   - Update `src/conformance/governed-operation-parity.json`, `src/conformance/governed-surface-allowlist.json`, `dev/interfaces/README.md`, interface/contract docs (`search-filter.md`, `wire.md`, `mcp-tools.md`, `{rust,rust-sdk,python,typescript}.md`), and regenerate `docs/generated/sdk-operation-map.md` via `python3 scripts/generate-public-docs.py --write`. Do **not** touch `scripts/governed-surface-pin.json`.
2. **Commit 1b — HITL Surface Pin Update (`scripts/governed-surface-pin.json`):**
   - Record Commit 1a's full SHA, `git_blob_sha1`, `sha256`, `counts.allowlist = 110`, `"read.catalog"` member, `ac`/`covers`, and prior post-Slice-`30` hashes in `_comment`. Update `scripts/tests/test_check_governed_surface_pin.sh` and `scripts/tests/test_check_sdk_surface_parity.py`. Verify `bash scripts/check-governed-surface-pin.sh` and `python3 scripts/tests/test_check_sdk_surface_parity.py` exit `0`.
3. **Commit 2 — TDD RED (`read.catalog()` + `F3` + Differential Oracle + Codec/Property Tests):**
   - Commit failing real-DB tests first (never mocking SQLite):
     - **`read.catalog()`:** RW + `Engine::open_readonly` snapshot consistency; `>200` kinds/edge_kinds/collections/projections/property_keys setting `exact = false` and exact per-section `*_complete = false`; row-scan cap (`100_000`) & byte-budget (`2 MiB`) & preview (`4,096 B`) truncation; `time_capped = true` fault test (deterministic deadline injection hook); multi-scope `D01` nondisclosure verifying zero leaks from unauthorized/inactive/erased scopes; **explicit erasure/audit exclusion test** inserting rows into `erasure_pending_redaction`, `excise_source_audit`, and `excise_record_audit` and asserting `payload_available == false`, `scoped_entry_count == None`, **zero** delta in `namespace_counts`, `*_exact`, and `bounds.examined`; zero writes / zero writer-lock blocking while writer mutex is held.
     - **`F3` bounds & framing (`proptest` + `hypothesis`):** `0x50 0x01` byte-identity for simple `Compare` lists vs `0x50 0x02` for `In`/`And`/`Or`; canonical order-independence & dedup equivalence (incl. top-level `[P, P]` == `[P]`, `in [b, a, a]` == `in [a, b]`, `or(a, b)` == `or(b, a)`, `-0.0` == `+0.0`); collision-resistance (distinct `In` vs `Compare`, `And` vs `Or`, `Int(1)` vs `Float(1.0)` vs `Bool(true)` vs `String("1")`); `TOKEN_MAX_BYTES = 1,024 B` (`492 B` / `556 B`, `468 B` headroom); `fdbgev1.` tag `1` vs tag `4` exact `704`-char token + tamper rejection; fail-closed refusal in `validate_context` (returning `ContextInvalid` at `"/eligibility/propertyPredicates"` before encoding), query filters (`InvalidFilter`), and `graph_expand` (`Graph*PredicatesInvalid` with nested RFC 6901 paths) for empty `In`/`And`/`Or`, mixed-type `In`, `65`-item `In` (incl. duplicates), `9`-branch `Or`/`And`, depth `3`, `65` total leaf terms, `513` total bind values, `>64 KiB` context bytes, and `Bool` ordering ops.
     - **Real-DB differential SQL oracle (`proptest` over real SQLite DBs):** Seed a real database with `String` (incl. `""`), `Int` (incl. `0`, `1`, `i64::MIN`, `i64::MAX`, `(1i64 << 53) + 1`), `Float` (incl. `-0.0`, `0.0`, `1.0`, `5.5`, `(1i64 << 53) as f64`), `Bool` (`true`, `false`), and **missing** properties across multiple scopes, active + superseded + inactive + out-of-window rows, and `as_of` historical snapshots. Generate randomized valid `PropertyPredicate` trees (`Compare`, `In`, `And`, `Or` up to depth `2`) and assert **exact set equality** across:
       1. Reference oracle: unindexed inline JSON `eval_property_predicate` over every row in the snapshot (no shared compiled SQL or Path A encoder),
       2. Hybrid `search` (Path A chunk-attr pushdown incl. `InSet` intersection contradictions vs CPV preselection + `score_preselected_rowids_filtered_for_vector_arm`),
       3. `search_text_only` & `search_projected_text`,
       4. `read.list`,
       5. `read.canonical_page` (under `0x50 0x02` frozen context, **plus `EXPLAIN QUERY PLAN`** verifying `driver_is_eq = false` uses `canonical_property_values_{text,num,bool}_idx` rather than PK scan with temp B-tree),
       6. `graph.expand` (`edge_predicates` & `target_predicates`, current & `as_of`),
       7. `collapse` (`grouped_v1`) — exact set equality for small trees inside `16,384 B` / `49,152 B` AND fail-closed `InvalidArgument` refusal for oversized `F3` trees exceeding those ceilings.
       Explicitly include deterministic regression seeds for Schema `41`'s `Int`/`Float`/`missing` -> `""` sentinel collision (`String` `in ["", "1"]` / `ne "x"` and `Bool` `in [true, false]` MUST exclude `Int`, `Float`, and `missing` rows!).
     - **Evidence clearing:** Ranked (`evidence/ranked.rs:737`) and graph (`evidence/graph.rs:226,995`) evidence resolution with `in` and `or` predicates on artifact succeeds while source record lacks those properties (and still refuses when source violates access-bearing attribute/scope/lifecycle).
     - **MCP:** `orient` returns `not_in_this_release == ["verdict"]`, populated `kinds`/`counts` matching exact `read.catalog()` completeness/time-cap flags; MCP `search` & `expand` reject `property_predicates` with `invalid_request/unknown_argument`.
     - **Cross-SDK parity:** Python (`hypothesis` + real-DB + `test_filter_unification.py`) and TS (`node:test` + real-DB, incl. `-0` vs `0` homogeneity guard and `bigint` / `i64` precision + `CatalogV1` `number` safe-integer checks) covering `read.catalog()` and `F3` `in`/`or`/`and` + `0x50 0x02` frozen round-trip.
4. **Commit 3 — GREEN: `fathomdb-engine` (`read.catalog()` + `F3` + `0x50 0x02` + `fdbgev1.` tag `4` + Path A + `module-boundary-policy.txt`):**
   - Implement `catalog.rs`, `properties.rs`, `filter.rs`, `frozen_read.rs`, `packed_vector/mod.rs`, `search/{vector_arm,graph_arm}.rs`, `collapse/sources.rs`, `read.rs`, `read_api.rs`, `reader_pool.rs`, `graph_expand/{codec,execution,traversal}.rs`, update pre-1.0 `PropertyPredicate` literals across all 15 engine integration test files + inline tests, verify `cargo nextest run -p fathomdb-engine`.
5. **Commit 4 — GREEN: `fathomdb`, `fathomdb-sdk`, `fathomdb-cli` tests, `fathomdb-py`/`src/python`, `fathomdb-napi`/`src/ts`, `fathomdb-mcp`, `registry-sdk.rs`, `fuzz/`:**
   - Wire facade (`68 -> 76`, updating `governed_surface.rs:62,168-243,245-249`), Rust SDK (`surface.rs:455,460`), CLI test (`slice50_backup_restore_rebuild.rs`), Python bindings + `.pyi` + `python_surface_additions.json`, N-API + TS bindings + `sdk-surface-parity.test.ts` (`66/66`), MCP `orient` + `field_census.rs`, `scripts/release/smoke/registry-sdk.rs`, and all 4 `fuzz/` targets (compile-check `fuzz/`).
6. **Independent `TIER_DEEP` adversarial code review:** Submit full `Slice 40` diff (`Commit 1a..4`) to independent reviewer before merging to `dev/0.8.39`. (Coordinator rotation checkpoint follows `30+40`.)

---

## 7. Exact Verification Commands (Zero Placeholders)

Run from `/mnt/data/worktrees/fathomdb-0.8.39-s40` (using checkout-owned `.venv` for Python tools):

```bash
# 1. Surface parity, HITL pin, module boundaries, smoke compile, generated docs & markdown
bash scripts/check-governed-surface-pin.sh
bash scripts/tests/test_check_governed_surface_pin.sh
python3 scripts/check-sdk-surface-parity.py
python3 scripts/tests/test_check_sdk_surface_parity.py
bash scripts/check-module-boundaries.sh
bash scripts/tests/test_module_boundary_gate.sh
bash scripts/check-release-smoke-sdk-compile.sh
python3 scripts/check-test-target-coverage.py
python3 scripts/generate-public-docs.py --check
bash scripts/agent-lint-md.sh
bash scripts/check-dev-hygiene.sh

# 2. Rust typecheck, lint & targeted real-DB / proptest / surface suites
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run -p fathomdb-engine -p fathomdb -p fathomdb-sdk -p fathomdb-mcp
cargo nextest run -p fathomdb-engine --features test-hooks
cargo test -p fathomdb --test governed_surface --test reexports --test no_recovery_surface
cargo test -p fathomdb-sdk --test surface --test behavior
cargo test -p fathomdb-cli --test slice50_backup_restore_rebuild
cargo test -p fathomdb-mcp --test field_census --test slice90_omission --test mcp_frozen_evidence

# 3. Standalone fuzz workspace compile check (bounded libFuzzer runs execute in Slice 55)
cargo check --manifest-path fuzz/Cargo.toml --bins

# 4. Python owned-wheel build, boundary/stub-hash & real-DB parity tests
bash scripts/setup-python-owned.sh --provision
.venv/bin/python -m pytest src/python/tests/test_surface.py src/python/tests/test_sdk_surface_parity_oracle.py src/python/tests/test_slice130_package_boundary.py src/python/tests/test_filter_unification.py
.venv/bin/python -m pytest src/python/tests/
.venv/bin/ruff check src/python/
.venv/bin/pyright

# 5. TypeScript build, typecheck, parity & real-DB tests
npm --prefix src/ts run build
npm --prefix src/ts run typecheck
npm --prefix src/ts test
```

> **Rotation & handoff gate:** Do **not** push tags or flip `publication_authorized` / `pages_publication_authorized`. Update `dev/plans/release-state-0.8.39.json` and `dev/plans/runs/STATUS-0.8.39.md` at slice close, verify `bash scripts/check-release-state-views.sh`, and rotate coordinator session after `30+40`.
