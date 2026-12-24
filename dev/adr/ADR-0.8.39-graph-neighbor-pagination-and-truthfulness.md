---
title: ADR-0.8.39-graph-neighbor-pagination-and-truthfulness
date: 2026-12-23
target_release: 0.8.39
desc: Fixes 1F 50-neighbor silent truncation (hardcoded complete=true, inner cte_cap=2500 truncation blindness, validate_response_coherence GraphCorrupt rejection, bare Vec<NodeRecord> graph.neighbors), defines bounded authenticated keyset cursor pagination with deterministic tie-breaking and ScopePolicy nondisclosure across graph.expand and in-place pre-1.0 paginated graph.neighbors (+0 extra governed ops), MCP expand parity, and explicit Cypher exclusion.
blast_radius: src/rust/crates/fathomdb-engine/src/graph_expand/{codec,execution,traversal,types}.rs; src/rust/crates/fathomdb-engine/src/graph_api.rs; src/rust/crates/{fathomdb-sdk,fathomdb-py,fathomdb-napi,fathomdb-mcp}/**; src/python/**; src/ts/**; dev/interfaces/{rust,rust-sdk,python,typescript,wire,mcp,mcp-tools}.md
status: accepted
---

# ADR-0.8.39 — `1F` graph neighbor pagination and truncation truthfulness

**Status:** accepted (HITL Gate 1 `seq-456`, 2026-12-23; Slice `50`). Amends [`ADR-0.8.0-graph-model-and-edge-addressing.md`](ADR-0.8.0-graph-model-and-edge-addressing.md) (`#81`), [`ADR-0.8.31-historical-graph-and-fused-seeding.md`](ADR-0.8.31-historical-graph-and-fused-seeding.md) (`#75`), and [`ADR-0.8.25-frozen-pagination-and-operational-state.md`](ADR-0.8.25-frozen-pagination-and-operational-state.md) (`#47`). Preserves the pre-`1.0` exclusion of Cypher and unrestricted analytical graph queries ([`dev/notes/parked-decisions-2026-12-17.md`](../notes/parked-decisions-2026-12-17.md) §5.3).

## Context

High-fanout retrieval graphs routinely exceed 50 reachable neighbors. Auditing `HEAD` (`f5edfd548`) verified four interlocking truthfulness and pagination defects:

1. `src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs:1888` **hardcodes `complete: true`** on every `GraphExpandResultV1` regardless of whether `result_limit` (`1..=50` at `execution.rs:459`), `max_work_units`, or the inner recursive CTE cap truncated traversal.
2. `src/rust/crates/fathomdb-engine/src/graph_expand/traversal.rs:77,113,169` enforces `GRAPH_NEIGHBORS_HARD_CAP = 50` and an inner recursive CTE limit `cte_cap = cap * cap = 2500` (`traversal.rs:148`). At depths `2..=3`, hitting `cte_cap = 2500` silently drops frontier paths even when **fewer than 50 unique nodes** survive the outer `GROUP BY` / `DISTINCT` projection.
3. `src/rust/crates/fathomdb-engine/src/graph_expand/codec.rs:1443-1445` inside `validate_response_coherence` **rejects `!value.complete` as `GraphCorrupt` at `/complete`**, making any truthful truncated response fail codec validation.
4. `src/rust/crates/fathomdb-engine/src/graph_api.rs:711-717` returns a bare `Result<Vec<NodeRecord>, EngineError>` with no `complete` boolean, no truncation reason, and no continuation cursor.

## Decision

### 1. Truthful Truncation Signaling & Inner `cte_cap` Accounting

1. **Remove hardcoded `complete: true` (`execution.rs:1888`):** Compute `complete` truthfully on both `graph.expand` and `graph.neighbors`. `complete` is `true` **if and only if** no result limit, no work-unit bound (`max_work_units`), and no inner CTE traversal limit (`cte_cap = 2500`) pruned any candidate or frontier row.
2. **Detect inner `cte_cap = 2500` saturation:** Use a `cte_cap + 1` probe (or explicit SQL/row-count saturation marker) inside `build_bfs_sql` and `build_bfs_with_depth_sql` (`traversal.rs:106-195`). Whenever depth `2..=3` exploration reaches `cte_cap`, **`complete` MUST be `false`** with the corresponding closed truncation reason **even when `< 50` unique nodes survive deduplication**.
3. **Closed truncation reason:** Return a closed machine-readable truncation reason enum (e.g., `None` / `ResultLimit`, `WorkLimit`, `CteCap`, distinct from `GraphCorrupt`) so callers can distinguish bounded page continuation (`ResultLimit`) from hard search-budget ceilings (`WorkLimit`, `CteCap`).

### 2. Wire & Codec Contract Amendment (Pre-1.0 In-Place)

1. **Amend `validate_response_coherence` (`codec.rs:1443-1445`):** Permit `value.complete == false` when accompanied by a valid closed truncation reason (and require `next_cursor` strictly when continuation is supported by that bound and `complete == false` under `ResultLimit`). Reject incoherent combinations (for example `complete == true` with a non-null `next_cursor` or non-empty truncation reason) as `GraphCorrupt`.
2. **Bump `graph_expand` wire contract in place (`ADR #9`, `ADR #53`):** Update `GraphExpandResultV1` (`src/rust/crates/fathomdb-engine/src/graph_expand/types.rs`) and `ResultWire` (`codec.rs`) in place (no parallel V1/V2 API pairs pre-`1.0`) to carry `complete`, closed `truncation_reason`, and optional `next_cursor`.
   - **Option A implementation clarification (`0.8.39` Slice `50`):** `RESULT_SCHEMA_VERSION = 2` is scoped strictly to the root `GraphExpandResultV1` / `ResultWire` envelope (`"schemaVersion": 2`), while `GraphExpandRequestV1` and all nested result sub-objects (`seeds[]`, `targets[]`, `origin`, `explanation`, `perTarget[]`, `evidence`, `entries[]`) remain at `SCHEMA_VERSION = 1`. This preserves wire-compatibility on request inputs and nested sub-objects while preventing pre-Slice-`50` decoders from misinterpreting paginated `complete: false` responses.

### 3. Bounded Authenticated Keyset Cursor Pagination

1. **Opaque HMAC-CTR keyset cursor (`fdbgc1.`):** Encrypt and authenticate keyset payloads using the `fdbgev1.` HMAC-SHA256-CTR + Encrypt-then-MAC construction (`fathomdb.graph-cursor.stream.v1\0` / `fathomdb.graph-cursor.v1\0`, 4 dot-separated segments `fdbgc1.<nonce_hex>.<ciphertext_hex>.<mac_hex>`) so scope indices, logical IDs, and watermarks are never plaintext-recoverable on the wire while maintaining `<= 2,048 B` bounds. Bind every cursor to:
   - `database_id`,
   - operation (`graph.expand` vs. `graph.neighbors`),
   - canonical request digest (roots/seeds, `depth`, `direction`, filters, `ReadView` / `as_of`),
   - `FrozenReadContextV1` digest (or snapshot watermark boundary for drift detection),
   - `ScopePolicy` digest (enforcing fail-closed cross-scope rejection),
   - page `limit` and ordering-version tag,
   - deterministic keyset tuple of the last emitted row.
2. **Deterministic tie-breaking:** Order paginated output strictly by deterministic total order (e.g., `(min_depth ASC, logical_id ASC)` for `graph.neighbors`; deterministic `(seed_ordinal, hop_count, logical_id, ...)` order for `graph.expand`), guaranteeing disjoint union across consecutive pages with zero duplicate or skipped nodes under an unchanged snapshot.
3. **Drift, tamper & nondisclosure:** Detect mid-pagination snapshot drift (returning typed frozen-read drift error, never silently splicing mismatched snapshots). Reject tampered, malformed, cross-operation, cross-DB, or cross-scope cursors fail-closed without disclosing whether target nodes exist in unauthorized scopes. Enforce `<= 2,048 B` cursor cap matching `PageV1.nextCursor` (`dev/interfaces/wire.md:122`).

### 4. In-Place `graph.neighbors` Replacement & MCP `expand` Parity (`+0` Governed Ops)

1. **In-place pre-1.0 replacement (`seq-456`):** Update existing `graph.neighbors` in place to accept optional pagination parameters (`limit`, `cursor`) and return a structured paginated result (`nodes`, `complete`, `truncation_reason`, `next_cursor`) rather than bare `Vec<NodeRecord>` (`graph_api.rs:711-717`). Do **not** add a sibling verb — total governed surface remains **`66` ops / `110` allowlist members** (`+0` extra governed ops).
2. **MCP `expand` parity:** Update `fathomdb-mcp` `expand` (`dev/interfaces/mcp-tools.md:83`) to surface truthful `complete`, closed `truncation_reason`, and optional `next_cursor` continuation without exposing internal cursor payloads or leaking scope metadata.
3. **Explicit non-goal — Cypher excluded:** Cypher parsing, arbitrary pattern matching, aggregations, and unbounded reachability (`> depth 3`) remain **formally excluded** per `dev/notes/parked-decisions-2026-12-17.md` §5.3.

## Verification

- Real-DB boundary tests at **`49`, `50`, `51`, and `150` direct neighbors** across `Outgoing`, `Incoming`, and `Both` verifying exact `complete` flag, disjoint union across pages, zero duplicates/skips, and exact terminal page `complete = true` / `next_cursor = None`.
- Real-DB depth `2..=3` saturation test triggering inner **`cte_cap = 2500`** while returning `< 50` unique nodes, proving `complete == false` and closed `CteCap` reason.
- `as_of`, superseded, invalidated, and multi-scope filter tests; mid-pagination drift detection; tampered and cross-scope cursor refusal.
- Codec coherence tests verifying `!complete` with valid reason passes while incoherent states fail `GraphCorrupt`.
- Rust, `fathomdb-sdk`, Python, TypeScript, CLI, and MCP `expand` pagination smoke tests.

## Consequences

- Callers no longer suffer silent truncation past 50 neighbors or blind inner-CTE cutoff at depths `2..=3`.
- FathomDB preserves bounded interactive graph latency and keeps Cypher/analytical queries outside pre-`1.0` scope.
