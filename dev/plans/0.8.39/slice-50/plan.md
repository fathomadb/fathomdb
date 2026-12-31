---
title: FathomDB 0.8.39 Slice 50 Plan — 1F Graph Truncation Truthfulness and Bounded Pagination
status: DRAFT
slice: 50
short_name: GRAPH-PAGINATION-1F
target_release: 0.8.39
adrs:
  - ADR-0.8.39-graph-neighbor-pagination-and-truthfulness (#113)
ledger_authority: seq-456
revision: FIX-1
date: 2026-12-23
---

# Slice 50 Plan — `GRAPH-PAGINATION-1F` (`ADR #113`)

> **Status:** `DRAFT (FIX-1)` (planning-only artifact; zero source, test, script, lockfile, or release-state edits made). Reconciled with `TIER_DEEP` adversarial review findings (`7 P1`, `8 P2`, `5 Nit`) and **Option A locked (`RESULT_SCHEMA_VERSION = 2` scoped strictly to root `GraphExpandResultV1` / `ResultWire`)**. Re-verify line anchors against the post-Slice-`40` `dev/0.8.39` commit and pass independent `TIER_DEEP` re-review before starting TDD RED.
>
> **Baseline note:** Live `dev/0.8.39` `HEAD` (`1de0d45ec`, with Slice `10` landed at `5993806ba`) is pre-Slice-`30`/`40` (`64` governed ops / `107` allowlist members / `63` facade types / `50` shared error classes). Per [`slice-30/plan.md`](../slice-30/plan.md) and [`slice-40/plan.md`](../slice-40/plan.md), Slice `50` anchors to the **post-Slice-`40`** baseline: **`66` governed ops / `110` allowlist members / `76` facade types / `50` shared error classes / `SCHEMA_VERSION = 41`**. Line numbers cited below were verified against live `HEAD` (`1de0d45ec`).

---

## 1. Slice Goals, Non-Goals & Ground-Truth Findings

### 1.1 Goals

1. **Truthful `complete` & closed `truncation_reason` on `graph.expand`, `graph.neighbors`, and `search_expand`:** Eliminate hardcoded `complete: true` (`graph_expand/execution.rs:1888`, `_sdk_graph.py:733`, `src/ts/src/graph.ts:569`), remove `GraphCorrupt` rejection of `complete == false` (`graph_expand/codec.rs:1443-1445`, `_sdk_graph.py:510-512`, `src/ts/src/graph.ts:422`), and detect inner `cte_cap = 2500` saturation (`traversal.rs:113,169`) at depths `2..=3` even when `< 50` unique nodes survive deduplication.
2. **Pre-1.0 in-place paginated replacement of `graph.neighbors` (`seq-456` / `ADR #113` §4.1):** Replace bare `Vec<NodeRecord>` (`graph_api.rs:711-717`) with `GraphNeighborsPageV1` (`schema_version`, `nodes`, `complete`, `truncation_reason`, `next_cursor`) accepting optional `limit` (default `50`, max `250`) and `cursor` (`fdbgc1.`), adding **`+0` governed ops** and **`+0` allowlist members**.
3. **Bounded keyset pagination on `graph.expand`:** Add optional `cursor` (`fdbgc1.`) on `GraphExpandRequestV1` and truthful `complete` / `truncation_reason` / `next_cursor` on `GraphExpandResultV1` (`ResultWire`, root `schemaVersion: 2`), preserving fail-closed `GraphExpansionBoundExceeded` on `max_work_units` overflow.
4. **Full `depth = 1` high-fanout pagination (`51`, `100`, `250`, `2600` direct neighbors):** Bypass the recursive CTE `cte_cap = 2500` for `depth = 1` via a direct indexed keyset query so `2600` direct neighbors traverse completely with zero duplicates and zero misses, while preserving `cte_cap = 2500` with a `LIMIT 2501` saturation probe for `depth = 2..=3`.
5. **MCP `expand` pagination parity:** Surface truthful `complete`, closed `truncation_reason`, and session-bound opaque continuation handle (`g<epoch>-<16hex>`) on `fathomdb-mcp` `expand` without exposing raw `fdbgc1.` cursor bytes or scope metadata, pinning both `validity_instant` and `frozen_handle` across pages.
6. **Zero DDL / zero migrations / zero new crates / `$0.00` spend:** `SCHEMA_VERSION = 41` (`40` `TABLE_MANIFEST` tables) stays untouched.

### 1.2 Explicit Non-Goals

- **No Cypher or unrestricted analytical graph queries (`dev/notes/parked-decisions-2026-12-17.md` §5.3, `ADR #113` §4.3):** No openCypher parser, arbitrary pattern matching, aggregations, or traversal depth `> 3`.
- **No sibling verb:** Do **not** add `graph.neighbors_page` or parallel V1/V2 APIs (`seq-456`).
- **No cursor pagination on `graph.search_expand`:** Slice `50` fixes `build_bfs_with_depth_sql` truthfulness (`complete` + `truncation_reason` on `SearchExpandResult`, reflecting **BFS expansion bounds only**, never `search_limit`), leaving `search_expand` single-page bounded.
- **No change to `max_work_units` overflow semantics on `graph.expand`:** Exceeding `max_work_units` (`execution.rs:1507-1512`) stays fail-closed `Err(GraphExpansionBoundExceeded at /maxWorkUnits)` to preserve `slice60_graph_expand.rs:307-320` and `slice38_graph_predicates_and_seeding.rs:1027`.
- **No new shared error classes:** Reuse existing `EngineError::Page(PageError)` (`FDB_PAGE`) for cursor tamper/malformed/oversize/DB/mismatch and `EngineError::FrozenRead(FrozenReadError { reason: StateDrifted, field_path: "/cursor" })` (`FDB_FROZEN_READ`) for mid-pagination snapshot drift (`50` shared error classes unchanged).
- **No changes to `src/conformance/governed-operation-parity.json`, `src/conformance/governed-surface-allowlist.json`, or `scripts/governed-surface-pin.json`** (`+0` ops / `+0` members).
- **No Node LTS or Candle pacing edits:** Those belong to Slices `52` and `53`.

### 1.3 Live-Source Reconciliation & Locked Schema Ruling

1. **`cte_cap = 2500` lives in `traversal.rs`, NOT `graph_expand/execution.rs`:**
   - `graph.expand` (`src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs:1466-1733`) executes iterative Rust BFS via `load_incident_edges(...)` bounded by `max_work_units` (`1..=10_000`) and `result_limit` (`1..=50`); it does **not** run a SQL recursive CTE. `GraphTruncationReasonV1::CteCap` is therefore emitted only by `graph.neighbors` (at `depth = 2..=3`) and `search_expand`.
   - `traversal.rs:106-156` (`build_bfs_sql`, backing `graph.neighbors`) and `traversal.rs:163-219` (`build_bfs_with_depth_sql`, backing `search_expand`) both enforce `GRAPH_NEIGHBORS_HARD_CAP = 50` (`:77`) and `cte_cap = cap * cap = 2500` (`:113,169`).
2. **Duplicate `complete == true` gates exist in Python and TypeScript too:**
   - `src/python/fathomdb/_sdk_graph.py:510-512` refuses `complete is not True` as `graph_corrupt` at `/complete`, and `:733` hardcodes `complete=True`.
   - `src/ts/src/graph.ts:201` types `complete: true;`, `:422` refuses `complete !== true` as `graph_corrupt` at `/complete`, and `:569` hardcodes `complete: true`.
3. **Slice `40` already claims `fdbgev1.` canonical tag `4`:**
   - `encode_graph_evidence_request` (`execution.rs:1938-1996`) currently emits tags `1` (simple predicates), `2` (`as_of_write_cursor`), and `3` (`as_of_epoch_ms`). Per `slice-40/plan.md:252-255`, Slice `40` claims tag **`4`** for `F3` predicates. Slice `50` MUST therefore use tag **`5`** for `request.cursor` (emitted only when `request.cursor.is_some()`).
4. **Wall-clock drift across `graph.neighbors` pages:**
   - If `view.valid_as_of` is `None`, Page 1 resolves `effective_valid_at` to "now". The `fdbgc1.` cursor binds that resolved `effective_valid_at` unconditionally as `i64` BE, while `request_digest` hashes the full `view.valid_as_of: Option<i64>` (`None == None` reuses the pinned instant; `Some(1000) != Some(2000)` fails with `CursorMismatch`).
5. **LOCKED Ruling — Option A (`RESULT_SCHEMA_VERSION = 2`, root result only):**
   - Approved during `TIER_DEEP` plan review (`ADR #113` §2.2 clarification committed alongside Slice `50` docs):
     - Add `pub(crate) const RESULT_SCHEMA_VERSION: u32 = 2;` in `src/rust/crates/fathomdb-engine/src/graph_expand/types.rs` strictly for root `GraphExpandResultV1` / `ResultWire` (`execution.rs:1885`, `codec.rs:1437,1538,1779`, `_sdk_graph.py:451,730`, `src/ts/src/graph.ts:198,370,566`, `dev/fixtures/slice60-graph-expand-conformance-v1.json`, `dev/fixtures/slice60-fix1-canonical-result-v1.json`, `dev/fixtures/slice60-fix2-unicode-v1.json:3`, `slice60_wire.rs:315-318`, `slice60_graph_expand.rs:150`).
     - Keep `SCHEMA_VERSION = 1` (`types.rs:8`) on `GraphExpandRequestV1`, `GraphSeedV1`, `GraphReadContextV1`, `ReadContextV1`, `FrozenReadContextV1`, `GraphExpansionErrorV1`, and all nested result sub-objects (`seeds[]`, `targets[]`, `origin`, `explanation`, `perTarget[]`, `evidence`, `evidence.entries[]`).
     - Add dedicated **root-only** schema validators (`result_schema` in `codec.rs`, `_graph_result_schema` in `_sdk_graph.py`, `graphResultSchema` in `src/ts/src/graph.ts`) asserting `schemaVersion == 2` strictly on root `GraphExpandResultV1`, while leaving existing `response_schema` / `_graph_schema` / `graphSchema` checking `== 1` for nested objects and requests.
     - Document this explicit root-result `schemaVersion: 2` exception at `dev/interfaces/wire.md:101` (no parallel V1/V2 API pairs).

---

## 2. Exact Governed Surface & Pin Verification (`+0` Ops / `+0` Allowlist Members)

| Artifact / Counter | Post-Slice-`40` Baseline | After Slice `50` | Exact Delta & Verification |
| --- | --- | --- | --- |
| `src/conformance/governed-operation-parity.json` live ops | `66` | **`66`** | **`+0`** — `graph.expand` (`:42`) and `graph.neighbors` (`:43`) remain in place; zero bytes edited. |
| `src/conformance/governed-surface-allowlist.json` `allowlist` | `110` | **`110`** | **`+0`** — zero bytes edited (avoids unnecessary raw-byte re-pin). |
| `scripts/governed-surface-pin.json` | `counts.allowlist = 110` | **`counts.allowlist = 110`** | **`+0`** — zero bytes edited; verify clean via `git diff`. |
| `core` / `recovery_denylist` / `runtime_controls` | `5` / `5` / `2` | **`5` / `5` / `2`** | Unchanged (`REQ-054` / `AC-041`). |
| Shared error classes (`ErrorKind::ALL`) | `50` | **`50`** | Unchanged (reuses `EngineError::Page` + `EngineError::FrozenRead`). |
| `scripts/check-sdk-surface-parity.py` `RUST_NON_COMMAND` | `20` entries | **`20` entries** | Unchanged. |
| `src/rust/crates/fathomdb/tests/governed_surface.rs:62,168-249` | `76` types | **`78` types** | **`+2`** net-new re-exports in `fathomdb/src/lib.rs`, `GOVERNED_SURFACE_ALLOWLIST`, and `type_name::<...>()`: `GraphNeighborsPageV1`, `GraphTruncationReasonV1`. |
| `src/rust/crates/fathomdb/tests/slice60_governed_surface.rs` | Pins `GraphExpand*` + `Engine::graph_expand` | Also pins `GraphNeighborsPageV1`, `GraphTruncationReasonV1`, `GraphExpandRequestV1::with_cursor`, and new `Engine::graph_neighbors` signature | Ensures both stay outside `#[cfg(feature = "operator")]`. |
| `src/rust/crates/fathomdb-sdk/tests/surface.rs` | Checks `NeighborsOptions`, `graph::neighbors`, `GraphExpand*` | Type-pins `NeighborsOptions { direction, view, limit, cursor }`, `fn neighbors(&Engine, &str, u32, NeighborsOptions) -> Result<GraphNeighborsPageV1>`, `GraphExpandRequestV1::with_cursor`, `GraphTruncationReasonV1` | Compile-time Rust SDK surface pin. |
| `src/python/tests/test_slice130_package_boundary.py:1221-1243` + `src/python/tests/python_surface_additions.json` | Post-Slice-`40` delta tuple layered over `slice40_s40_catalog_and_f3_deltas` | Append **`slice50_graph_pagination_deltas`** reversing `_fathomdb.pyi` additions (`GraphTruncationReasonV1`, `GraphNeighborsPageV1`, `graph_neighbors(limit, cursor)` signature, `SearchExpandResult.{complete, truncation_reason}`) **AND** update public Python export/attribute/signature deltas (`fathomdb.__init__`, `fathomdb.types`, `fathomdb.graph.neighbors`, `GraphExpandRequestV1.cursor`, `GraphExpandResultV1.{truncation_reason, next_cursor}`, `SearchExpandResult.{complete, truncation_reason}`) | Preserves frozen `native_stub_sha256` and public surface parity. |
| `src/ts/tests/sdk-surface-parity.test.ts:100` | `66/66` | **`66/66`** | Unchanged count; confirm green with built `src/ts/dist/`. |
| `src/python/tests/test_surface.py` & `test_sdk_surface_parity_oracle.py` | Dynamic JSON load | Unchanged logic | Confirm green against newly provisioned `.venv` wheel. |
| `scripts/tests/test_check_governed_surface_pin.sh` & `test_check_sdk_surface_parity.py` | `110` / `66` | **`110` / `66`** | Unchanged; verify exit `0`. |
| `scripts/release/smoke/registry-sdk.rs` | Checks `read::catalog` + `F3` predicates | Add `verify_graph_pagination(&engine)` calling `graph::neighbors` (paginating across `> 50` nodes) and `graph::expand` (asserting `schema_version == 2`, `complete == false`, `truncation_reason == Some(ResultLimit)`, `next_cursor.is_some()` on page 1 and `complete == true` on final page) | Verified via `scripts/check-release-smoke-sdk-compile.sh`. |
| `dev/tools/module-boundary-policy.txt` | Lists `graph_expand::{codec,execution,traversal,types}` (`:94-99`) | Register `governed graph_expand::cursor` | Verified via `scripts/check-module-boundaries.sh` + `test_module_boundary_gate.sh`. |
| Docs & contracts | Pre-Slice-`50` | Update `dev/interfaces/contracts/graph-evidence.md`, `dev/interfaces/wire.md` (add `fdbgc1.` row, `fdbgev1.` tag `5`, and Option A `schemaVersion: 2` root-result exception at `:101`), `dev/interfaces/mcp-tools.md` (`expand` `cursor` / `truncation_reason` / `next_cursor` / `bound` retiring `"unspecified"` at `:165`), `dev/interfaces/{rust,rust-sdk,python,typescript}.md`, `ADR #113` §2.2 note; run `python3 scripts/generate-public-docs.py --write` if needed | Keep every `dev/interfaces/**/*.md` `<= 51,200 B`. |

---

## 3. Shared Authenticated Graph Cursor (`fdbgc1.`, `<= 2,048 B`)

Create `src/rust/crates/fathomdb-engine/src/graph_expand/cursor.rs` (registered as `governed graph_expand::cursor` in `dev/tools/module-boundary-policy.txt`).

### 3.1 Cryptographic Framing & Opaqueness

- **Prefix:** `GRAPH_CURSOR_PREFIX = "fdbgc1"` → `fdbgc1.<nonce_hex>.<ciphertext_hex>.<mac_hex>`.
- **Nonce generation:** Widen `evidence::codec::random_nonce()` (`src/rust/crates/fathomdb-engine/src/evidence/codec.rs:145`) from `pub(super)` to `pub(crate)` and reuse it for `nonce[16]` (zero duplicate CSPRNG code; `graph_expand` already depends on `evidence`).
- **Domain separators:**
  - `GRAPH_CURSOR_MAC_DOMAIN = b"fathomdb.graph-cursor.v1\0"` (`ADR #113` §3.1)
  - `GRAPH_CURSOR_STREAM_DOMAIN = b"fathomdb.graph-cursor.stream.v1\0"`
  - `GRAPH_CURSOR_REQ_DOMAIN = b"fathomdb.graph-cursor-req.v1\0"`
  - `GRAPH_CURSOR_WATERMARK_DOMAIN = b"fathomdb.graph-cursor-wm.v1\0"`
- **Key material:** Reuses `frozen_read::page_cursor_material(connection)` (`(_fathomdb_database_id, _fathomdb_read_context_key)`). Zero new secrets, zero DDL.
- **Stream masking & authentication:** Encrypts canonical payload bytes with HMAC-SHA256 CTR stream (`nonce[16] || block_idx_be[4]`) matching `fdbgev1.` (`fuzz_auth_tokens.rs:78-97`), then computes `mac = HMAC-SHA256(key, GRAPH_CURSOR_MAC_DOMAIN, b"fdbgc1." || nonce || ciphertext)`. Verify with `frozen_read::constant_time_eq` **before** decrypting or decoding. Ensures cursors never expose node IDs, predecessor IDs, or scope strings in plaintext logs.
- **Size cap:** `GRAPH_CURSOR_MAX_BYTES = 2 * 1024` (`2,048 B`, matching `PageV1.nextCursor` at `dev/interfaces/wire.md:123` and `pagination.rs:10`). Because `prefix(7) + dots(2) + nonce_hex(32) + mac_hex(64) = 105` chars, raw payload cap is `(2048 - 105) / 2 = 971 B`. On **mint**, if encoded cursor exceeds `2,048 B` (e.g., pathological `> 750 B` `logical_id`), fail closed with `GraphExpansionErrorV1::new(GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded, "/nextCursor")` — never emit an unresumable cursor. On **decode**, `cursor.len() > 2,048` fails closed with `PageError::new(CursorTooLarge, "/cursor")`.

### 3.2 `D01` Partitioned Snapshot Watermarks (`CurrentWatermarks`)

Add `pub(crate) fn capture_graph_snapshot_watermarks(connection: &Connection, scope: &ScopePredicate, include_query_seed_state: bool) -> Result<GraphSnapshotWatermarks, EngineError>` in `src/rust/crates/fathomdb-engine/src/frozen_read.rs`:

1. **Mandatory coalescing guard:** Call `require_clean_visibility(connection)` (`frozen_read.rs:596-605`, matching `:1040,1044`) first and map its `EngineError::Storage` error explicitly to `EngineError::FrozenRead(FrozenReadError::new(StateDrifted, "/cursor"))` so raw uncoalesced SQL (`coalescing = 1`, i.e., `flag != 0`) fails closed.
2. **Scope-partitioned counters ONLY (never global counters):** Compute `let read_scopes = sorted_read_scopes(scope);` (`frozen_read.rs:1063`, UTF-8/`BINARY` order matching `scope.rs:277`). Derive:
   - `node_rows = load_partition_rows(connection, &read_scopes, "node_all")?`
   - `canonical_write_boundary = node_rows.iter().map(|r| r.max_cursor).max().unwrap_or(0)` (`frozen_read.rs:1067`)
   - `read_visibility_generation = fold_owned_partition_rows("node", &node_rows)` (`frozen_read.rs:1068`)
   - `dependency_generation = compute_partition_tag(connection, &read_scopes, "scope_dependency", "scope_dependency")?` (`frozen_read.rs:1075-1076`)
3. **Partitioned `scope_watermark_tag: [u8; 32]`:** Hash with `GRAPH_CURSOR_WATERMARK_DOMAIN`:
   - `node_all` tag (`fold_owned_partition_rows("node_all", &node_rows)`),
   - `edge_any` tag (`load_partition_rows(connection, &read_scopes, "edge_any")` + `fold_owned_partition_rows`),
   - `scope_dependency` tag (`dependency_generation`),
   - `scope_destructive` tag (existing `scope_destructive` partition tag),
   - **and when `include_query_seed_state == true` (`graph.expand` with `GraphSeedV1::Query`):** `vector_ready_all` partition tag, `serving_digest_v4(connection, &read_scopes, schema_version)?` (`frozen_read.rs:1098`), and `projection_registry_digest(connection)?` (`frozen_read.rs:1097`).
4. **Invariance:** Unrelated-scope mutations never alter `canonical_write_boundary`, `read_visibility_generation`, `dependency_generation`, or `scope_watermark_tag`, preserving `D01` nondisclosure and `ADR-0.8.32 #103` partitioned additive stability. Same-scope node/edge/dependency/destructive writes (or projection/registry drift on `Query`-seeded `graph.expand`) fail closed with `EngineError::FrozenRead(FrozenReadError { reason: StateDrifted, field_path: "/cursor" })`.

### 3.3 Canonical Payload Binding

| Field | Encoding | Purpose |
| --- | --- | --- |
| `cursor_schema_version` | `u32` BE (`1`) | Reject unknown payload versions as `CursorMalformed`. |
| `database_id` | `encode_string` | Reject cross-DB cursors as `PageErrorReason::DatabaseMismatch`. |
| `operation` | `u8` (`1 = graph.expand`, `2 = graph.neighbors`) | Reject cross-operation reuse as `PageErrorReason::CursorMismatch`. |
| `request_digest` | `[u8; 32]` (`GRAPH_CURSOR_REQ_DOMAIN`) | `graph.neighbors`: binds `root_logical_id`, `depth`, `direction`, `view.include_superseded`, `view.include_inactive`, `view.include_out_of_window`, **and full `view.valid_as_of: Option<i64>`** (`0u8` for `None`; `1u8 \|\| i64 BE` for `Some(ts)` — `None == None` reuses pinned `effective_valid_at`, while `Some(1000) != Some(2000)` fails with `CursorMismatch`). `graph.expand`: binds `context_mode` tag (`0 = Current`, `1 = Frozen`), seeds in order, `direction`, sorted `edge_kinds`, sorted `target_kinds`, **both Slice 40-canonicalized `edge_predicates` and `target_predicates`**, `max_depth`, `result_limit`, `max_work_units`, `include_explanation`, `include_evidence`, `as_of_*`, and full `ReadContextV1` bytes (excluding `cursor`). |
| `effective_valid_at` | `i64` BE (unconditional) | Pins Page 1's resolved validity instant (`view.valid_as_of.unwrap_or(now)`) so wall-clock advance between pages never splices validity windows. |
| `snapshot_binding` | Tagged variant (`0 = FrozenTokenDigest([u8; 32])`, `1 = CurrentWatermarks`) | `Frozen`: rejects swapped token as `CursorMismatch`; `validate_snapshot` rejects drift as `FrozenRead(StateDrifted)`. `Current` / `graph.neighbors`: compares live `GraphSnapshotWatermarks` (§3.2) inside Page 2 `tx`; any drift returns `FrozenRead(StateDrifted at "/cursor")`. |
| `scope_digest` | `0x00` (unscoped) or `0x01 \|\| [u8; 32]` (`ScopePredicate::frozen_digest()`) | Fail-closed cross-scope rejection (`CursorAuthenticationFailed`, zero existence disclosure across unauthorized scopes). |
| `ordering_version` | `u32` BE (`1`) | Allows future order changes to fail closed. |
| `page_limit` | `u32` BE | Rejects changing `limit` / `result_limit` mid-pagination as `CursorMismatch`. |
| `keyset` | Operation-tagged | `graph.neighbors`: `(min_depth: u32, last_logical_id: String, last_scope_index: u32)` (index into sorted `scope.read_scopes()`, UTF-8/`BINARY` order per `scope.rs:277`, `4 B`, never leaks scope string). `graph.expand`: `(hop_count: u32, seed_ordinal: u32, predecessor_logical_id: String, terminal_direction: u8, terminal_edge_kind: String, target_logical_id: String, target_scope_index: u32)`. |

### 3.4 Fail-Closed Error Mapping & Nondisclosure

| Failure Condition | Exact Error | `field_path` |
| --- | --- | --- |
| `cursor.is_empty()` or bad prefix, wrong segment count, non-lower-hex, truncated/trailing bytes, non-canonical re-encode, `cursor_schema_version != 1` | `EngineError::Page(CursorMalformed)` | `"/cursor"` |
| `cursor.len() > 2,048` (UTF-8 bytes) | `EngineError::Page(CursorTooLarge)` | `"/cursor"` |
| MAC verification failure (constant-time) or wrong `scope_digest` | `EngineError::Page(CursorAuthenticationFailed)` | `"/cursor"` |
| `payload.database_id != actual_db_id` | `EngineError::Page(DatabaseMismatch)` | `"/cursor"` |
| Wrong `operation`, `request_digest`, `ordering_version`, `page_limit`, `FrozenTokenDigest`, or out-of-range `last_scope_index` | `EngineError::Page(CursorMismatch)` | `"/cursor"` |
| Uncoalesced SQL (`coalescing = 1`, mapped from `require_clean_visibility`), watermark mismatch (`Current` / `graph.neighbors`), or `validate_snapshot` failure (`Frozen`) | `EngineError::FrozenRead(StateDrifted)` | `"/cursor"` (or frozen-read path) |
| Mint-time cursor exceeds `2,048 B` | `EngineError::GraphExpansion(GraphExpansionBoundExceeded)` | `"/nextCursor"` |

> **D01 nondisclosure invariant:** All cursor verification failures happen before emitting any node data and return identical static error envelopes with zero unauthorized scope names, logical IDs, or existence signals.

---

## 4. `graph.expand` Truthfulness & Pagination (`ADR #113`)

### 4.1 Types, Wire & Coherence Rules (Option A Locked)

- **`src/rust/crates/fathomdb-engine/src/graph_expand/types.rs`:**
  - Add `pub(crate) const RESULT_SCHEMA_VERSION: u32 = 2;` (leaving `SCHEMA_VERSION = 1` at `:8` for requests, seeds, contexts, nested objects, and errors).
  - Add closed enum:

    ```rust
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum GraphTruncationReasonV1 {
        /// Page `limit` / `result_limit` stopped output; `next_cursor` is present.
        ResultLimit,
        /// Work-unit ceiling prevented completion; `next_cursor` is `None`.
        WorkLimit,
        /// Inner recursive CTE ceiling (`cte_cap = 2500`) saturated; `next_cursor` is `None`.
        CteCap,
    }
    ```

    with `as_str(self) -> &'static str` returning `"result_limit" | "work_limit" | "cte_cap"`.
  - Add `pub cursor: Option<String>` (default `None`) and `#[must_use] pub fn with_cursor(mut self, cursor: String) -> Self` on `GraphExpandRequestV1` (`:98-206`).
  - Add `pub truncation_reason: Option<GraphTruncationReasonV1>` and `pub next_cursor: Option<String>` on `GraphExpandResultV1` (`:277-286`).
- **`src/rust/crates/fathomdb-engine/src/graph_expand/codec.rs` & `execution.rs:372-475`:**
  - `RequestWire` (`:127-148`): add `#[serde(skip_serializing_if = "Option::is_none")] cursor: Option<&'a str>`.
  - `decode_graph_expand_request_v1` (`:586-606`): add `"cursor"` to `check_closed` allowed keys. **Deterministic `cursor` validation contract (`P2-2`):** reject non-string or JSON `null` in `codec.rs` as `GraphContextInvalid` at `"/cursor"`, and pass any JSON string through to `validate_semantics` (`execution.rs:372-475`) / `cursor::decode`, so **both** direct Rust `Engine::graph_expand` and Py/TS wire calls emit identical `EngineError::Page(CursorTooLarge)` (`len > 2_048`) or `EngineError::Page(CursorMalformed)` (empty string) at `"/cursor"`.
  - `ResultWire` (`:1069-1079`): add `truncation_reason: Option<&'static str>` and `next_cursor: Option<&'a str>` (always serialized as `null` when absent so closed decoders see explicit fields), emitting `schemaVersion: 2`.
  - Add root-only `result_schema(object, "/schemaVersion")` asserting `== 2` (used solely at `decode_graph_expand_result_v1:1538`), keeping `response_schema` at `== 1` for every nested object (`seeds[]`, `targets[]`, `origin`, `explanation`, `perTarget[]`, `evidence`, `entries[]`).
  - **`validate_response_coherence` (`:1436-1529`):** Check `value.schema_version != RESULT_SCHEMA_VERSION` (`2`) at `"/schemaVersion"`. Replace `:1443-1445` (`if !value.complete { Err(GraphCorrupt) }`) with:
    - `complete == true` requires `truncation_reason.is_none()` (else `GraphCorrupt` at `"/truncationReason"`) AND `next_cursor.is_none()` (else `GraphCorrupt` at `"/nextCursor"`).
    - `complete == false` with `truncation_reason == None` → `GraphCorrupt` at `"/truncationReason"`.
    - `complete == false` with `truncation_reason == Some(ResultLimit)` requires `next_cursor` is `Some(c)` with `!c.is_empty() && c.len() <= 2_048` (else `GraphCorrupt` at `"/nextCursor"`).
    - `complete == false` with `truncation_reason == Some(WorkLimit | CteCap)` requires `next_cursor.is_none()` (else `GraphCorrupt` at `"/nextCursor"`).
  - `decode_graph_expand_result_v1` (`:1608-1610`): parse `truncationReason` (`null | "result_limit" | "work_limit" | "cte_cap"`, unknown → `GraphCorrupt` at `"/truncationReason"`) and `nextCursor` (`null | string`, non-string/empty/`> 2,048 B` → `GraphCorrupt` at `"/nextCursor"`).
- **Python & TypeScript codec mirrors:**
  - `src/python/fathomdb/types.py:780-793,880-891`: add `GraphTruncationReasonV1` `Literal`, `cursor: str | None = None` on `GraphExpandRequestV1`, and `truncation_reason: GraphTruncationReasonV1 | None = None` + `next_cursor: str | None = None` on `GraphExpandResultV1`.
  - `src/python/fathomdb/graph.py`: update `_request_wire` (`:256-310`) to omit `cursor` when `None` and emit `"cursor": request.cursor` when set; update `_validate_graph_expand_request` (`:429-468`) to validate `cursor` type/NUL/surrogate (non-`str` raises `GraphExpansionError` via `refuse(...)`) and raise `PageError` directly (or delegate string value checks to Rust `PageError`) for empty string or `len(cursor.encode("utf-8")) > 2_048`, matching §3.4 / §4.1.
  - `src/python/fathomdb/_sdk_graph.py:448-738`: add `_graph_result_schema` checking `== 2` on root (leaving `_graph_schema` checking `== 1` on nested objects); accept `bool` for `complete`; parse/validate `truncation_reason` and `next_cursor`; mirror exact coherence checks; return `GraphExpandResultV1(schema_version=2, ..., complete=complete, truncation_reason=..., next_cursor=...)`.
  - `src/ts/src/graph.ts:197-206,368-575,1057-1091`: add `GraphTruncationReasonV1`, `cursor?: string` on `GraphExpandRequestV1` (encoded in `canonicalGraphRequest`, validated in `validateGraphExpandRequest` using **UTF-8 byte length** via `TextEncoder` / `Buffer.byteLength <= 2_048`), add `graphResultSchema` checking `== 2` on root (leaving `graphSchema` checking `== 1` on nested objects), change `schemaVersion: 1` → `schemaVersion: 2` and `complete: true` → `complete: boolean`, add `truncationReason: GraphTruncationReasonV1 | null` and `nextCursor: string | null`, and mirror exact coherence checks.

### 4.2 Execution Algorithm (`graph_expand/execution.rs`)

1. **Authenticate & validate cursor before traversal:**
   - Inside `read_graph_expand_with_stop_words_in_tx` (`:1279`), after `tx` pins and `frozen_read::validate_snapshot` (`:1306-1320`):
     - If `request.cursor` is `Some(raw)`: authenticate `fdbgc1.` cursor inside `tx`, verify `operation == GraphExpand`, `database_id`, `scope_digest`, `ordering_version == 1`, `page_limit == request.result_limit`, `request_digest` (computed with `cursor = None`, binding both Slice 40-canonicalized predicate lists and `Current`/`Frozen` mode), and `snapshot_binding` (token digest for `Frozen`; `capture_graph_snapshot_watermarks` with `include_query_seed_state = matches!(request.seed, GraphSeedV1::Query { .. })` for `Current`).
     - If `Current` and `cursor.is_some()`, override `effective_valid_at` from cursor into `ReadView.valid_as_of` so Page 2 uses the identical validity instant as Page 1.
     - Note: `max_work_units` overflow at `:1507-1512` continues returning `Err(GraphExpansionBoundExceeded at /maxWorkUnits)`.
2. **Exact `limit + 1` retention, `origin_key_with_scope_lt`, & eviction safety (`P1-6`):**
   - Set `retain_cap = (request.result_limit as usize).saturating_add(1)` (bounded at `<= 51` targets; note `slice60_fix5_rss.rs:65` becomes `candidate_targets <= 2` for `result_limit = 1`).
   - Add `scope_idx: u32` (index into sorted `scope.read_scopes()`, UTF-8/`BINARY` order per `scope.rs:277`) onto `GraphCandidate` (`:545-548`).
   - Update `origin_key_lt` (`:1017-1041`) → `origin_key_with_scope_lt(..., scope_idx, other_origin, other_scope_idx)` and `origin_cmp` → `origin_with_scope_cmp` (comparing `origin_cmp` fields followed by `scope_idx`, handling identical `logical_id` across two authorized scopes cleanly without disclosing scope strings!).
   - Update **BOTH** capacity guards in `execution.rs` — line `:1582` (`if candidates.len() >= retain_cap`) AND line `:1683` (`else if candidates.len() < retain_cap`) — to use `retain_cap`.
   - Maintain `already_emitted: HashSet<(String, String)>` for nodes whose valid winning origin is `<= after_keyset`:
     - At intermediate depth (`depth + 1 < request.max_depth`), **never** skip pushing an eligible intermediate node to `next_frontier` just because its own origin is `<= after_keyset` — it may lead to unemitted depth `2..=3` targets!
     - At terminal depth (`depth + 1 == request.max_depth`), skip `load_node` only if `already_emitted.contains(&next_key)` or `candidates.len() >= retain_cap && !origin_key_with_scope_lt(..., worst)`.
     - After `load_node` + `target_kinds` + `target_predicates` + `!all_seed_ids` succeed:
       - If `after_keyset` is `Some(k)` and `(candidate_origin, scope_idx) <= k`: insert `next_key` into `already_emitted`, remove `next_key` from `candidates`, **and immediately set `worst_candidate_id = None`** (preventing dangling-key panic at `:1612,1699` when the removed key equals `worst_candidate_id`!), then `continue`.
       - Otherwise insert/replace into `candidates` (evicting worst only above `retain_cap = result_limit + 1`).
   - **Never** set `truncated = true` before node/filter/seed/cursor eligibility passes (prevents false `complete = false` when edge #51 points to a filtered-out, deleted, or duplicate node).
3. **Final page slicing & cursor minting:**
   - Sort `selected = candidates.into_values()` by `origin_with_scope_cmp`.
   - `let has_more = selected.len() > request.result_limit as usize;`
   - `selected.truncate(request.result_limit as usize);`
   - If `has_more`: mint `next_cursor` over `selected.last().unwrap()`'s `(origin, scope_idx)` (`complete = false`, `truncation_reason = Some(GraphTruncationReasonV1::ResultLimit)`).
   - Else: `complete = true`, `truncation_reason = None`, `next_cursor = None`.
   - **Evidence sidecar (`execution.rs:1734-1831`):** Compute `encode_graph_evidence_request(request)` appending tag **`5u8` + `encode_string(cursor)`** when `request.cursor.is_some()` (tag `4` belongs to Slice `40` `F3` predicates; omitted when `None` so unpaginated requests stay byte-identical). Add prefix-free tag `5` collision assertions in `graph_expand/mod.rs:155-195` (`P2-8`). Evidence entries remain positionally aligned `0..selected.len()`.
   - **Second snapshot check (`execution.rs:1863-1871`):** Keep post-traversal `validate_snapshot` for `Frozen`; for `Current` when minting a `next_cursor`, capture watermark tuple from the same `tx` before `tx.commit()`. Emit `GraphExpandResultV1 { schema_version: RESULT_SCHEMA_VERSION, ... }` (`2`).

---

## 5. `graph.neighbors` In-Place Replacement & `search_expand` Truthfulness (`ADR #113`)

### 5.1 Constants, DTOs & Cross-Language Signatures

- **Constants (`traversal.rs`):**
  - `pub(crate) const DEFAULT_NEIGHBORS_LIMIT: usize = 50;`
  - `pub(crate) const MAX_NEIGHBORS_LIMIT: usize = 250;` (matches `PAGE_LIMIT_MAX` at `pagination.rs:8`)
  - `const GRAPH_BFS_CTE_CAP: usize = 2500;` (retains existing `50 * 50 = 2500` ceiling at depths `2..=3`)
- **New public DTO (`graph_expand/types.rs`, re-exported from `fathomdb-engine`, `fathomdb`, `fathomdb-sdk`, registered as `PyGraphNeighborsPageV1` in `fathomdb-py/src/lib.rs`):**

  ```rust
  #[derive(Clone, Debug, PartialEq)]
  #[non_exhaustive]
  pub struct GraphNeighborsPageV1 {
      pub schema_version: u32,                                // Always 1
      pub nodes: Vec<NodeRecord>,                             // Ordered (min_depth ASC, logical_id ASC, scope ASC)
      pub complete: bool,                                     // true iff no bound truncated traversal
      pub truncation_reason: Option<GraphTruncationReasonV1>, // None iff complete == true
      pub next_cursor: Option<String>,                        // Some(fdbgc1...) iff truncation_reason == Some(ResultLimit)
  }
  ```

- **Reader-pool error channel (`P2-1`):** Change `ReaderRequest::GraphNeighbors.respond` (`reader_pool.rs:291,565,1053-1071`) and `graph_api.rs:735-741` from `SyncSender<rusqlite::Result<Vec<NodeRecord>>>` to `SyncSender<Result<GraphNeighborsPageV1, EngineError>>` so `EngineError::Page`, `EngineError::FrozenRead(StateDrifted)`, and `EngineError::GraphExpansion(GraphExpansionBoundExceeded)` propagate unaltered and are **never** swallowed into `EngineError::Storage`.
- **Exact method signatures (in-place pre-1.0 replacement):**
  - **Rust engine (`src/rust/crates/fathomdb-engine/src/graph_api.rs:711`):**
    `pub fn graph_neighbors(&self, root_logical_id: &str, depth: u32, direction: TraversalDirection, view: &ReadView, limit: Option<usize>, cursor: Option<&str>) -> Result<GraphNeighborsPageV1, EngineError>`
  - **Rust SDK (`src/rust/crates/fathomdb-sdk/src/options.rs:381`, `src/rust/crates/fathomdb-sdk/src/graph.rs:19`):**
    Add `pub limit: Option<usize>` and `pub cursor: Option<String>` (both default `None`) to `NeighborsOptions`; `pub fn neighbors(engine: &Engine, logical_id: &str, depth: u32, options: NeighborsOptions) -> Result<GraphNeighborsPageV1>`.
  - **Python (`fathomdb-py/src/lib.rs`, `fathomdb-py/src/graph_evidence.rs:73`, `_fathomdb.pyi:998`, `src/python/fathomdb/graph.py:81`):**
    `def neighbors(engine: Engine, logical_id: str, depth: int, direction: TraversalDirection = "both", *, view: ReadView | None = None, limit: int | None = None, cursor: str | None = None) -> GraphNeighborsPageV1` (returns frozen dataclass with `nodes: tuple[NodeRecord, ...]`). Reject `bool`/non-int/`< 1`/`> 250` `limit` with `InvalidArgumentError`; reject empty/`> 2,048` UTF-8 bytes `cursor` fail-closed.
  - **TypeScript (`fathomdb-napi/src/graph_evidence.rs:69`, `src/ts/src/binding.ts:1218`, `src/ts/src/graph.ts:1117`):**
    Keep `view?: ReadView` in positional slot 5 (preserves `slice10-read-view.test.ts:421` positional callers) and append `options?: { limit?: number; cursor?: string }` in slot 6: `async neighbors(engine, logicalId, depth, direction = "both", view?, options?): Promise<GraphNeighborsPageV1>`. Native N-API `graphNeighbors(engine, logicalId, depth, direction, view?, limit?, cursor?)`. Validate `limit` (`Number.isInteger`, `1..=250`) and `cursor` (`string`, non-empty, UTF-8 byte length via `TextEncoder`/`Buffer.byteLength <= 2_048`, no surrogates).
  - **Validation:** `depth == 0 || depth > 3` and `limit == Some(0) || limit > Some(250)` return `EngineError::InvalidArgument`. Pure `DEFERRED` reader tx — zero writer locks, 100% `Engine::open_readonly`-compatible.

### 5.2 SQL Strategy: `depth = 1` Direct Keyset vs `depth = 2..=3` Recursive CTE with Saturation Probe

1. **`depth = 1` (`build_direct_neighbors_sql` — zero `cte_cap = 2500` ceiling):**
   - Single parameterized template covering `Outgoing`, `Incoming`, and `Both` (preserving `R-20-RV` structural single-template guarantee from `traversal.rs:89-99`).
   - Anchor CTE uses `SELECT DISTINCT n.scope, n.logical_id FROM canonical_nodes n WHERE n.logical_id = ?1 AND ({anchor_scope_sql}){anchor_node}` (prevents duplicate-row fanout if duplicate active anchor rows ever exist).
   - Joins `canonical_edges e` (applying `e.scope = a.scope`, `{edge_join}`, `e.superseded_at IS NULL` [intentional parity with `build_bfs_sql` at `traversal.rs:146`], `edge_validity_sql_for_view`) → `canonical_nodes next_n` (applying `next_n.scope = e.scope`, `next_n.logical_id = {target_expr}`, `view.node_sql("next_n", NOW_IDX)`).
   - Filters `next_n.logical_id != ?1` (excludes self-loops).
   - Deduplicates `(scope, logical_id)` and selects latest revision via `ROW_NUMBER() OVER (PARTITION BY scope, logical_id ORDER BY write_cursor DESC) = 1`.
   - Applies optional keyset predicate **after** deduplication: `(logical_id > ?after_id OR (logical_id = ?after_id AND scope > ?after_scope))` (using `last_scope_index` resolved against sorted `scope.read_scopes()`, UTF-8/`BINARY` order per `scope.rs:277`).
   - Orders strictly by `ORDER BY logical_id ASC, scope ASC LIMIT ?limit_plus_1`.
   - **Result:** If `rows.len() > limit`, truncate to `limit`, set `complete = false`, `truncation_reason = Some(ResultLimit)`, and mint `fdbgc1.` cursor with `min_depth = 1`. Otherwise `complete = true`, `truncation_reason = None`, `next_cursor = None`. **`51`, `100`, `250`, and `2600` direct neighbors all paginate completely with zero duplicates and zero misses.**
   - **Index verification (`P2-6`):** Update `explain_graph_neighbors_in_tx` (`traversal.rs:536`) to dispatch by `depth` so `EXPLAIN QUERY PLAN` verifies indexed `canonical_edges` lookup (zero full table scan) for `Outgoing`, `Incoming`, `Both` (`MULTI-INDEX OR` or equivalent), **and** `depth = 2` CTE.
2. **`depth = 2..=3` (`build_bfs_sql` — retains `cte_cap = 2500` + `LIMIT 2501` probe):**
   - Keep `LIMIT 2501` (`cte_cap_probe = GRAPH_BFS_CTE_CAP + 1`) inside the `traversal` recursive CTE. *(SQLite counts the anchor row inside the `LIMIT 2501` cap: `2499` edges + `1` anchor = `2500` rows, not truncated; `2500` edges + `1` anchor = `2501` rows, `CteCap`.)*
   - Add `cte_meta(cte_rows) AS (SELECT COUNT(*) FROM traversal)` and use a `LEFT JOIN` sentinel projection so `cte_rows >= 2501` is detected even when `0` unique non-root nodes survive (`logical_id: Option<String>` handled cleanly when the sentinel row carries `NULL`!).
   - Deduplicate `reached(scope, logical_id, min_depth)` via `GROUP BY scope, logical_id` with `MIN(depth)` and `WHERE tr.logical_id != ?1`, pick winning revision with `ROW_NUMBER() OVER (PARTITION BY n.scope, n.logical_id ORDER BY n.write_cursor DESC) = 1`, apply optional keyset predicate `(min_depth > ?after_depth OR (min_depth = ?after_depth AND (logical_id > ?after_id OR (logical_id = ?after_id AND scope > ?after_scope))))`, and `ORDER BY min_depth ASC, logical_id ASC, scope ASC LIMIT ?limit_plus_1`.
   - **Precedence rule when `cte_rows > 2500`:** Even if `< 50` unique nodes survive deduplication (or `rows.len() <= limit`), **`complete = false`, `truncation_reason = Some(CteCap)`, `next_cursor = None`!**
   - **When `cte_rows <= 2500`:** Exact `2500` CTE rows is **not** truncated; apply `rows.len() > limit` for `ResultLimit` + `next_cursor` vs `complete = true`.
3. **`search_expand` (`build_bfs_with_depth_sql` at `traversal.rs:163-219`, `P1-4`, `P2-5`):**
   - Apply the same `cte_cap + 1` (`2501`) saturation probe (`LEFT JOIN` sentinel handling `logical_id: Option<String>` when `0` non-root nodes survive) and `cap + 1` (`51`) final-SELECT probe inside `build_bfs_with_depth_sql`.
   - Across all search-hit roots: if any root hits `cte_rows > 2500` → `complete = false`, `truncation_reason = Some(CteCap)`; else if any root returns `> 50` expanded nodes → `complete = false`, `truncation_reason = Some(ResultLimit)`; else `complete = true`, `truncation_reason = None`. **Clarification:** `SearchExpandResult.complete` reflects the **BFS expansion bound only** (not `search_limit`).
   - Add `pub complete: bool` and `pub truncation_reason: Option<GraphTruncationReasonV1>` to `#[non_exhaustive] SearchExpandResult` (`traversal.rs:56-68`, plus empty fast path at `search_api.rs:2244-2249` returning `complete: true, truncation_reason: None`).
   - Mirror on Python `PySearchExpandResult` (`fathomdb-py/src/graph_evidence.rs:21`), `types.py`, `graph.py:_to_search_expand_result` (`:199-214`), `_sdk_graph.py:_map_native_search_expand_result` (`:795-804`), N-API `SearchExpandResult` (`fathomdb-napi/src/graph_evidence.rs:24`), `src/ts/src/graph.ts` (`mapNativeGraphSearchExpandResult`), and `src/ts/src/search.ts:1596` (`mapNativeSearchExpandFrozenResult`). Single-page only (no cursor added to `search_expand`).

---

## 6. `fathomdb-mcp` `expand` Parity

1. **`src/rust/crates/fathomdb-mcp/src/session.rs` (`P1-3`, `HANDLES_PER_STORE = 256` at `:28`):**
   - Add `GraphCursorEntry { raw_cursor: String, validity_instant: i64, frozen_handle: Option<String> }` stored in an LRU table bounded by `HANDLES_PER_STORE = 256` per `(store, scope_key)` mirroring `put_frozen_context` / `frozen_context` (`:485,500`) and `put_continuation` (`:324`).
   - Handle format: `shape::handle('g', epoch, &[store, scope_key, raw_fdbgc1])` (`g<epoch>-<16hex>`). Raw `fdbgc1.` cursor bytes **never** leave the MCP server (`ADR #113` §4.2).
2. **`src/rust/crates/fathomdb-mcp/src/tools.rs`:**
   - `ExpandArgs` (`:315-345`): add optional `pub cursor: Option<String>`.
   - When `args.cursor` is `Some(handle)`:
     - Reject combining `cursor` with `as_of` (`bad_argument`).
     - Look up `entry = ctx.session.graph_cursor(&store, &policy.scope_key, handle).ok_or_else(ToolError::not_found)?`.
     - Enforce **`args.frozen_context == entry.frozen_handle`** (reject missing or mismatched `frozen_context` fail-closed with `bad_argument`).
     - Reuse **`entry.validity_instant`** for both response envelope `validity_instant` and `ReadView.valid_as_of` (matching Page 1's pinned instant exactly).
     - Forward `entry.raw_cursor` via `request.with_cursor(...)`.
   - Error mapping: `is_state_drifted(&err)` (`:3051`) already converts `FrozenRead(StateDrifted)` into `conflict/state_drift`; `fathomdb-mcp/src/error.rs:507` already maps `ErrorKind::Page` to `invalid_request/bad_argument` (non-disclosing — zero new arm needed).
   - `ExpandOutput` (`output.rs:852-863`): add `pub truncation_reason: Option<GraphTruncationReasonOut>` (`"result_limit" | "work_limit" | "cte_cap"`, `skip_serializing_if = "Option::is_none"`) and `pub next_cursor: Option<String>` (`skip_serializing_if = "Option::is_none"`, carrying `g<epoch>-<16hex>`).
   - **Unconditional `ExpandOutput` truth table (`P2-3` — replaces `tools.rs:3117-3123`):**

     | Condition | `complete` | `bound` | `truncation_reason` | `next_cursor` |
     | --- | --- | --- | --- | --- |
     | `kept < result.targets.len()` (MCP token budget dropped targets) | **`false`** | `Some("budget")` | `result.truncation_reason.map(Into::into)` (preserves engine reason if also limit-truncated; `None` if engine completed) | **`None`** (never advance past dropped targets!) |
     | `kept == result.targets.len()` and `result.truncation_reason == Some(r)` | `false` | `Some(r.as_str())` | `Some(r)` | `mapped_handle` (`Some(g...)` iff `ResultLimit`, else `None`) |
     | `kept == result.targets.len()` and `result.complete == true` | `true` | `None` | `None` | `None` |

   - `render_expand` (`tools.rs:2890-2935`): emit optional `truncation_reason=<word>` and `next_cursor=<handle>` tokens in the header line.
   - `hints`: leave `hints.rs` unchanged in Slice `50` (`more_results` stays `search`-only per `mcp-tools.md:100`).
3. **MCP contract tests & docs to update:**
   - `src/rust/crates/fathomdb-mcp/tests/field_census.rs:151-161` — add `truncation_reason` and `next_cursor` to `"expand"` leaf census.
   - `src/rust/crates/fathomdb-mcp/src/tools.rs:3764-3765` — update `ExpandOutput` struct literal.
   - `src/rust/crates/fathomdb-mcp/tests/fetch_expand.rs:292` — update `assert_eq!(default["complete"], false)`, `default["truncation_reason"] == "result_limit"`, and `default["next_cursor"].is_string()` on the 20-of-N hub test.
   - `src/rust/crates/fathomdb-mcp/tests/mcp_frozen_evidence.rs` — add multi-page `expand` pagination test (verifying `complete: false`, `truncation_reason: "result_limit"`, `next_cursor` `g...` handle with zero `fdbgc1.` leak, pinned `validity_instant`, `frozen_context` mismatch refusal, cross-scope/tampered handle refusal, terminal `complete: true`, and mid-pagination `conflict/state_drift`).
   - `dev/interfaces/mcp-tools.md:48,83,160-165` — document `cursor`, `truncation_reason`, `next_cursor`, and retire `"unspecified"` from `bound` (`result_limit | work_limit | cte_cap | budget | null`).

---

## 7. Complete Caller & Test Enumeration (`graph_neighbors`, `graph_expand`, `search_expand`)

Every live reference verified by `rg` on `1de0d45ec`:

| Layer | File & Line(s) | Required Update |
| --- | --- | --- |
| `fathomdb-engine` core | `src/rust/crates/fathomdb-engine/src/graph_expand/{types,cursor,codec,execution,traversal,mod}.rs`; `evidence/codec.rs:145` | New DTOs, `RESULT_SCHEMA_VERSION = 2`, `cursor.rs`, `pub(crate) fn random_nonce()`, root-only `result_schema`, `validate_response_coherence`, `origin_key_with_scope_lt`, `retain_cap` (`:1582,:1683`), `worst_candidate_id = None` on removal, `scope_idx` on `GraphCandidate`, `fdbgev1.` tag `5` + `mod.rs:155-195` tests, `depth = 1` keyset SQL (`SELECT DISTINCT` anchor), `cte_cap + 1` probes + `LEFT JOIN` sentinel. |
| `fathomdb-engine` plumbing | `src/rust/crates/fathomdb-engine/src/frozen_read.rs`; `graph_api.rs:384,711-742`; `reader_pool.rs:284,291,560-568,1053-1071`; `search_api.rs:2244-2249`; `lib.rs` | `capture_graph_snapshot_watermarks` (`require_clean_visibility`, scope-partitioned watermarks), `SyncSender<Result<GraphNeighborsPageV1, EngineError>>`, `SearchExpandResult` empty fast path (`complete: true, truncation_reason: None`), re-export `GraphNeighborsPageV1` + `GraphTruncationReasonV1`. |
| `fathomdb-engine` inline tests | `src/rust/crates/fathomdb-engine/src/lib.rs:2489,2659,2766` | Update 3 `wal_attribution` `graph_neighbors` calls to pass `None, None` and assert `.nodes.len() == 1`. |
| `fathomdb-engine` default tests | `tests/default_core/slice10_read_view.rs:199,346,350,379,389,419,426,467`; `slice10_node_validity.rs:212,231,264,269,281,660`; `slice20_caller_scope_isolation.rs:853` | Pass `None, None`; unwrap `.nodes`. |
| `fathomdb-engine` wire/runtime tests | `tests/default_slices/slice60_wire.rs:315-318,327`; `slice60_fix2_wire.rs`; `slice60_fix3_wire.rs`; `tests/test_hooks_projections/slice60_graph_expand.rs:150,178,314,323-346`; `slice60_fix3_projection_states.rs:113`; `tests/slice60_fix5_rss.rs:65`; `tests/slice56_stateful_models.rs:1033,1058,1184,1244,1757`; `tests/slice53_rich_upgrade_paths.rs:2397,2487`; `tests/op_hooks_suite/slice83_routes.rs:156,159`; `tests/test_hooks_core/opp12_existence_axis.rs:218,249`; `slice30_dependency_closure.rs:1153`; `slice20_graph_traversal.rs:102,135,165,183,212,241,273,304,456,504,582` | Update `slice60_wire.rs:315-318` (root `schemaVersion: 2` / reject `1` & `3`), `:327` (valid `!complete` passes; incoherent fails `GraphCorrupt`), `slice60_graph_expand.rs:150` (`schemaVersion: 2` + `truncationReason:null,"nextCursor":null`), `:345` (`complete == false`, `ResultLimit`, `next_cursor.is_some()`), `slice60_fix5_rss.rs:65` (`candidate_targets <= 2`), `slice20_graph_traversal.rs:304` (`EXPLAIN` for `Outgoing`/`Incoming`/`Both`/`depth = 2`), and `.nodes` callers. |
| `fathomdb` facade | `src/rust/crates/fathomdb/src/lib.rs:186-192`; `tests/governed_surface.rs`; `tests/slice60_governed_surface.rs` | Re-export `GraphNeighborsPageV1`, `GraphTruncationReasonV1` (`76 -> 78` facade types). |
| `fathomdb-sdk` | `src/rust/crates/fathomdb-sdk/src/{lib,options,graph}.rs`; `tests/surface.rs`; `tests/behavior.rs:269,271`; `tests/slice30_bulk_write_opt_in.rs:90-92`; `scripts/release/smoke/registry-sdk.rs` | Re-export new DTOs, extend `NeighborsOptions`, update `graph::neighbors`, update `behavior.rs` + `slice30_bulk_write_opt_in.rs` to unwrap `.nodes`, add `verify_graph_pagination` smoke test. |
| `fathomdb-cli` | Zero `graph_neighbors` callers; `tests/slice50_backup_restore_rebuild.rs:456-476` calls `graph_expand` | Recompile & verify green under Option A. |
| `fathomdb-inspector` | Zero `graph_neighbors` callers; `src/inspector/src/graph.rs:929-1098` calls `graph_expand` | Recompile & run `worker` test; `query_context.complete` surfaces truthful `result.complete` (`:1098`). |
| `fathomdb-mcp` | `src/rust/crates/fathomdb-mcp/src/{session,tools,output,error}.rs`; `tests/{field_census,fetch_expand,mcp_frozen_evidence}.rs` | `GraphCursorEntry` LRU (`HANDLES_PER_STORE = 256`), `ExpandArgs.cursor`, `ExpandOutput.{truncation_reason, next_cursor}`, §6 truth table, `fetch_expand.rs:292`, `field_census.rs`, `mcp_frozen_evidence.rs`. |
| Python binding + SDK | `src/rust/crates/fathomdb-py/src/{lib,graph_evidence,engine}.rs`; `src/python/fathomdb/{__init__,types,graph,_sdk_graph,_fathomdb.pyi}` | Register `PyGraphNeighborsPageV1` in `lib.rs`, `PySearchExpandResult` fields, `graph_neighbors(limit, cursor)`, `graph.py` (`_request_wire:256-310`, `_validate_graph_expand_request:429-468`, `_to_search_expand_result:199-214`), `_sdk_graph.py` (`_graph_result_schema`, `_map_native_graph_expand_result:448-738`, `_map_native_search_expand_result:795-804`). |
| Python tests | `test_slice130_package_boundary.py` + `python_surface_additions.json`; `test_functional_graph.py:75,89,104,124,134,150`; `test_slice10_read_view.py:172,420,451,455,498,509`; `test_slice57_consumer_e2e.py:568,1693`; `test_slice60_graph_expand.py:145,286-292,312`; `test_slice60_fix2_graph_expand.py`; `test_slice60_fix3_graph_expand.py:30`; `test_bulk_write_opt_in.py:102`; `test_slice40b_grouping.py:449`; `test_slice65_wal_attribution_installed.py:187`; `test_graph_search_expand_wrapper.py:51-65`; `test_ep03_degradations.py:36-52` | Append `slice50_graph_pagination_deltas` + public export/attribute/signature deltas, unwrap `.nodes`, update `complete` coherence tests and mock objects (`complete`, `truncation_reason`, `schema_version = 2`). |
| TypeScript binding + SDK | `src/rust/crates/fathomdb-napi/src/{graph_evidence,engine}.rs`; `src/ts/src/{binding,graph,search,index}.ts` | `GraphNeighborsPageV1`, `GraphTruncationReasonV1`, `NeighborsOptions` (slot 6), `graphResultSchema`, UTF-8 byte-length `cursor` guard, `SearchExpandResult` fields in `graph.ts` **and** `src/ts/src/search.ts:1596` (`mapNativeSearchExpandFrozenResult`). |
| TypeScript tests | `src/ts/tests/functional-graph.test.ts:57,70,84,101,113,124`; `slice10-read-view.test.ts:170,421,448,453,512,533`; `slice60-graph-expand.test.ts:96,257,295`; `slice60-fix2-graph-expand.test.ts`; `bulk-write-opt-in.test.ts:86`; `ep03-degradations.test.ts:30-41`; `fixtures/consumer-package-root.mjs:14` | Unwrap `.nodes`, update `complete` coherence test (`:257`) & mock object (`ep03-degradations.test.ts`), keep `slice10-read-view.test.ts:421` positional `view`. |
| `experiments/` drivers | `experiments/sdk_drivers/rust/src/{lib.rs:202,v2.rs:1486,1490}`; `experiments/sdk_drivers/python_driver.py:708-712`; `experiments/sdk_drivers/typescript_driver.mjs:743`; `experiments/graph_01_live.py:237,240` | Unwrap `.nodes` so experiment drivers compile and stay green under Option A. |
| Fixtures & `fuzz/` | `dev/fixtures/slice60-graph-expand-conformance-v1.json`; `dev/fixtures/slice60-fix1-canonical-result-v1.json`; `dev/fixtures/slice60-fix2-unicode-v1.json:3`; `fuzz/fuzz_targets/{fuzz_wire_codecs,fuzz_auth_tokens}.rs` | Sync all 3 JSON fixtures to root `schemaVersion: 2`, `truncationReason`, and `nextCursor`; extend `fuzz_auth_tokens.rs` with `fdbgc1.` HMAC-CTR mode. |

---

## 8. TDD RED → GREEN Execution Sequence & Commit Plan

Isolate implementation in a linked worktree `/mnt/data/worktrees/fathomdb-0.8.39-s50` cut from post-Slice-`40` `dev/0.8.39` (one writer per checkout). Obtain independent `TIER_DEEP` re-review of this `FIX-1` plan before Commit 1.

1. **Commit 1 — `test(0.8.39): Slice 50 RED — graph pagination, cte_cap truthfulness, cursor security & codec coherence`:**
   - Commit failing tests FIRST (`AGENTS.md` §5):
     - **Real-DB `graph.neighbors` completeness (`tests/test_hooks_core/slice50_graph_pagination.rs`):** `49`, `50`, `51`, `100`, `150`, `250`, and **`2600` direct neighbors** across `Outgoing`, `Incoming`, and `Both` (`limit = 50` → `52` pages and `limit = 250` → `11` pages on `2600`), verifying exact disjoint union, zero duplicates, zero misses, deterministic `(min_depth, logical_id, scope)` order, intermediate `complete == false / Some(ResultLimit) / Some(cursor)`, and terminal `complete == true / None / None`.
     - **Real-DB `cte_cap = 2500` saturation & sentinel tests:** (a) depth `2` and `3` fanout collapsing `2501+` CTE rows to `< 50` unique nodes (and `0` unique non-root nodes on self-cycle/filtered sink!) asserting `complete == false, truncation_reason == Some(CteCap), next_cursor == None`; (b) exact `2500` CTE rows (`2499` edges + `1` anchor → `complete == true` when `<= limit` unique nodes) vs `2501` CTE rows (`2500` edges + `1` anchor → `CteCap`); (c) `search_expand` hitting `cte_cap` and `cap = 50` asserting `complete == false` + matching `truncation_reason` (and `complete == true` when `search_limit` alone truncates search hits).
     - **`EXPLAIN QUERY PLAN` index checks:** Assert indexed `canonical_edges` lookup (zero full scan) for `Outgoing`, `Incoming`, `Both`, **and** `depth = 2` CTE.
     - **Filters, partitioned stability & `open_readonly`:** `as_of` / superseded / invalidated / `include_out_of_window` / `D01` multi-scope nondisclosure; **disjoint-scope write between pages succeeds** (proving scope-partitioned watermarks, never global counters!); **raw uncoalesced SQL (`coalescing = 1`) returns `FrozenRead(StateDrifted)`**; and `Engine::open_readonly` pagination parity.
     - **Real-DB `graph.expand` pagination:** `49`/`50`/`51`/`150` reachable targets at `result_limit = 20` and `50`, multi-seed depth `2..=3` intermediate-node preservation, eviction test removing `next_key == worst_candidate_id` (zero panic!), filtered-edge #51 NOT causing false `complete = false`, `include_evidence: true` across pages with `fdbgev1.` tag `5` prefix-free tests (`graph_expand/mod.rs:155-195`), and `max_work_units` overflow still returning `GraphExpansionBoundExceeded`.
     - **Cursor tamper & drift fail-closed matrix:** bit-flip payload, bit-flip MAC, wrong prefix, trailing bytes, empty string, `> 2,048 B` oversize (same `PageError` via both direct Rust and wire JSON!), mint-time oversize `logical_id`, cross-DB, cross-op (`expand` ↔ `neighbors`), cross-scope (`tenant:a` ↔ `tenant:b`), changed `limit`, changed `direction`, changed `edge_kinds`, changed `edge_predicates`/`target_predicates`, `view.valid_as_of` `Some(1000)` → `Some(2000)` (`CursorMismatch`), wall-clock advance with `valid_as_of: None` (pinned `effective_valid_at` keeps pages disjoint!), swapped `FrozenReadContextV1` token, and mid-pagination same-scope write returning `FrozenRead(StateDrifted)`.
     - **Codec & `proptest` suites:** Root `schemaVersion: 2` vs nested `schemaVersion: 1` validation; `validate_response_coherence` accepting valid `!complete` and rejecting every incoherent `(complete, truncation_reason, next_cursor)` tuple; `fdbgc1.` round-trip + tamper `proptest`.
2. **Commit 2 — `feat(0.8.39): Slice 50 engine — fdbgc1 cursor, graph.expand & graph.neighbors pagination, cte_cap probes`:**
   - Implement `evidence::codec::random_nonce` (`pub(crate)`), `cursor.rs` (plus `dev/tools/module-boundary-policy.txt`), `frozen_read::capture_graph_snapshot_watermarks`, `types.rs` (`RESULT_SCHEMA_VERSION = 2`), `codec.rs` (root-only `result_schema`, passthrough string cursor), `execution.rs` (`fdbgev1.` tag `5`, `retain_cap`, `origin_key_with_scope_lt`, `worst_candidate_id = None` reset, `already_emitted`), `traversal.rs` (`depth = 1` keyset SQL with `SELECT DISTINCT` anchor, `depth = 2..=3` `LIMIT 2501` probe + `LEFT JOIN` sentinel, `search_expand` probes), `graph_api.rs`, `reader_pool.rs` (`Result<GraphNeighborsPageV1, EngineError>`), `search_api.rs:2244-2249`, and update all Rust engine/facade/SDK/`experiments/sdk_drivers/rust/` callers + `registry-sdk.rs` + all 3 `dev/fixtures/slice60-*.json` fixtures. Verify `governed-operation-parity.json`, `governed-surface-allowlist.json`, and `scripts/governed-surface-pin.json` have zero diff.
3. **Commit 3 — `feat(0.8.39): Slice 50 bindings & MCP — Py/TS/MCP pagination parity, hypothesis & fuzz targets`:**
   - Implement `fathomdb-py` (`lib.rs`, `graph_evidence.rs`, `engine.rs`) + `src/python/fathomdb` (`__init__.py`, `types.py`, `graph.py`, `_sdk_graph.py`, `_fathomdb.pyi`), `fathomdb-napi` + `src/ts` (`binding.ts`, `graph.ts` UTF-8 byte-length guard, `search.ts:1596`, `index.ts`), `fathomdb-mcp` (`GraphCursorEntry` LRU, `ExpandArgs.cursor`, `ExpandOutput`, §6 truth table, `field_census.rs`, `fetch_expand.rs:292`, `mcp_frozen_evidence.rs`), `experiments/` Py/TS drivers, `slice50_graph_pagination_deltas` + public Python surface deltas, mock-object test updates, Python `hypothesis` codec/pagination test, and extend `fuzz/fuzz_targets/{fuzz_wire_codecs,fuzz_auth_tokens}.rs` (adding `fdbgc1.` HMAC-CTR mode). Rebuild checkout-owned `.venv` wheel via `bash scripts/setup-python-owned.sh --provision` (never `pip install -e` or `maturin develop`) and build `src/ts` via `npm run build`.
4. **Commit 4 — `docs(0.8.39): Slice 50 interfaces & ADR #113 clarification`:**
   - Update `dev/interfaces/contracts/graph-evidence.md`, `dev/interfaces/wire.md` (including Option A `schemaVersion: 2` root-result exception at `:101`), `dev/interfaces/mcp-tools.md` (`bound` retiring `"unspecified"` at `:165`), `dev/interfaces/{rust,rust-sdk,python,typescript}.md`, and `ADR #113` §2.2 Option A clarification note. Run `python3 scripts/generate-public-docs.py --write` only if generated docs change.

*(Independent `TIER_DEEP` adversarial code review runs on the diff before merging to `dev/0.8.39`.)*

---

## 9. Verification Commands & Exit Gate

Run from `/mnt/data/worktrees/fathomdb-0.8.39-s50` with checkout-owned `.venv/bin` on `PATH`:

```bash
# 1. Confirm +0 governed-surface pin churn
git diff --exit-code src/conformance/governed-operation-parity.json \
  src/conformance/governed-surface-allowlist.json scripts/governed-surface-pin.json

# 2. Structural, boundary, parity & smoke-compile gates
bash scripts/check-module-boundaries.sh
bash scripts/tests/test_module_boundary_gate.sh
python3 scripts/check-sdk-surface-parity.py
bash scripts/check-governed-surface-pin.sh
bash scripts/check-release-smoke-sdk-compile.sh
python3 scripts/check-test-target-coverage.py
python3 scripts/generate-public-docs.py --check

# 3. Rust compile & targeted nextest (process-per-test catches TooLate races)
cargo check --workspace --all-targets --all-features
cargo nextest run -p fathomdb-engine --features test-hooks \
  slice50_graph_pagination slice20_graph_traversal slice20_graph_evidence \
  slice60_graph_expand slice60_fix5_rss \
  slice60_wire slice60_fix1_wire slice60_fix2_wire slice60_fix3_wire \
  slice38_graph_predicates_and_seeding slice38_historical_graph \
  slice10_read_view slice10_node_validity slice20_caller_scope_isolation
cargo nextest run -p fathomdb-engine --lib graph_expand::graph_evidence_request_tests
cargo nextest run -p fathomdb --test governed_surface --test slice60_governed_surface
cargo nextest run -p fathomdb-sdk --test surface --test behavior --test slice30_bulk_write_opt_in
cargo nextest run -p fathomdb-mcp
cargo nextest run -p fathomdb-cli --test slice50_backup_restore_rebuild
cargo nextest run --manifest-path src/inspector/Cargo.toml --test worker

# 4. Standalone fuzz crate & experiment driver compile checks
cargo check --manifest-path fuzz/Cargo.toml --bins
cargo check --manifest-path experiments/sdk_drivers/rust/Cargo.toml

# 5. Python (checkout-owned wheel) & TypeScript suites
bash scripts/setup-python-owned.sh --provision
.venv/bin/pytest src/python/tests/test_functional_graph.py \
  src/python/tests/test_slice10_read_view.py \
  src/python/tests/test_slice60_graph_expand.py \
  src/python/tests/test_slice60_fix1_graph_expand.py \
  src/python/tests/test_slice60_fix2_graph_expand.py \
  src/python/tests/test_slice60_fix3_graph_expand.py \
  src/python/tests/test_slice57_consumer_e2e.py \
  src/python/tests/test_graph_search_expand_wrapper.py \
  src/python/tests/test_ep03_degradations.py \
  src/python/tests/test_slice130_package_boundary.py \
  src/python/tests/test_surface.py \
  src/python/tests/test_sdk_surface_parity_oracle.py
(cd src/ts && npm run build && npm run typecheck && npm test)

# 6. Markdown gate (0 issues)
./scripts/agent-lint-md.sh
```
