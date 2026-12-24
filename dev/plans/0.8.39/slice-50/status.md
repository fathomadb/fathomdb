---
title: "FathomDB 0.8.39 — Slice 50 Status (GRAPH-PAGINATION-1F)"
status: LANDED
slice: 50
release: 0.8.39
branch: dev/0.8.39
landed_sha: 8cdfd90b7
date: 2026-12-24
---

# Slice 50 Status — `GRAPH-PAGINATION-1F` (`ADR #113`)

## Summary

Slice `50` landed linearly onto `dev/0.8.39` (`7b6b109a8..8cdfd90b7`, `3` commits) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`). Zero governed-surface pin churn (`+0` ops / `+0` allowlist members; `66` live ops / `110` allowlist / `110` pin / `50` error classes / `SCHEMA_VERSION = 41` / `Cargo.lock` all untouched).

### Landed Commits (`7b6b109a8..8cdfd90b7`)

1. `4e313e1bc` — `Stage 1` (Rust Core, Facade, SDK, Smoke, Fixtures & Rust Driver):
   - Authenticated `fdbgc1.<nonce_hex>.<ciphertext_hex>.<mac_hex>` HMAC-SHA256 CTR cursor codec (`graph_expand/cursor.rs`, `governed graph_expand::cursor`, `<= 2,048 B` on mint & decode, CSPRNG `evidence::codec::random_nonce()`, constant-time MAC check before decryption, `proptest` suite) and strictly scope-partitioned `D01` `capture_graph_snapshot_watermarks` (`frozen_read.rs`).
   - Option A (`RESULT_SCHEMA_VERSION = 2` scoped strictly to root `GraphExpandResultV1` / `ResultWire`; `SCHEMA_VERSION = 1` retained on requests and all nested sub-objects), `GraphTruncationReasonV1` (`ResultLimit | WorkLimit | CteCap`), `GraphNeighborsPageV1`, `fdbgev1.` tag `5` for `request.cursor`, `retain_cap = result_limit + 1`, `already_emitted` tracking, and fail-closed `GraphExpansionBoundExceeded` on `max_work_units`.
   - `depth = 1` direct indexed keyset SQL (`build_direct_neighbors_sql`, verified complete across `2600` direct neighbors with zero duplicates/misses across `Outgoing`/`Incoming`/`Both`), `depth = 2..=3` `LIMIT 2501` `CteCap` sentinel probe + `search_expand` BFS truthfulness, facade (`76 -> 78` types), `fathomdb-sdk`, `registry-sdk.rs` (`verify_graph_pagination`), `experiments/sdk_drivers/rust`, and all 3 `dev/fixtures/slice60-*.json` fixtures.
2. `df5a8fdb4` — `Stage 2` (Python, TypeScript, MCP `expand`, `experiments/`, `fuzz/` & Interface/ADR Docs):
   - `fathomdb-mcp`: per-`(store, scope_key)` `GraphCursorEntry` LRU (`HANDLES_PER_STORE = 256`), opaque `g<epoch>-<16hex>` handles (raw `fdbgc1.` bytes never leave MCP), `as_of` + `cursor` refusal, `frozen_context` parity & pinned `validity_instant`, deferred `put_graph_cursor` when budget drops targets, §6 truth table retiring `"unspecified"`, `field_census.rs`, `fetch_expand.rs`, and `mcp_frozen_evidence.rs` tests.
   - Python (`fathomdb-py`, `src/python/`): `PyGraphNeighborsPageV1`, `PySearchExpandResult.{complete, truncation_reason}`, root-only `_graph_result_schema == 2`, `bool`-rejecting `limit` (`1..=250`), UTF-8 byte-length `cursor` guard (`<= 2,048 B`), `slice50_graph_pagination_deltas` preserving frozen `native_stub_sha256`, `test_slice50_graph_pagination.py` (real-DB + `hypothesis`), and all updated graph/expand tests.
   - TypeScript (`fathomdb-napi` zero `pub async fn` / `IN_SUBSCRIBER` re-entry guard, `src/ts/`): `GraphNeighborsPageV1`, `NeighborsOptions` (slot 6 preserving positional `view`), root-only `graphResultSchema === 2`, `TextEncoder` UTF-8 byte-length `cursor` guard, `SearchExpandResult.{complete, truncationReason}` in `graph.ts` & `search.ts:1596`, and `slice50-graph-pagination.test.ts`.
   - Updated `experiments/` Py/TS drivers, `fuzz/fuzz_targets/{fuzz_wire_codecs,fuzz_auth_tokens}.rs`, `ADR #113`, and all `dev/interfaces/` docs (all strictly `<= 51,200 B`).
3. `8cdfd90b7` — `FIX-1`: Aligned `fuzz_auth_tokens.rs` mode `5` MAC domain (`fathomdb.graph-cursor.v1\0`) & 4-segment framing, synced `wire.md:128`, `ADR #113:39`, and `rust.md:34` (`78` types), guarded lone UTF-16 surrogates on `next_cursor` in `_sdk_graph.py:534`, separated `coalescing != 0` from SQLite errors in `frozen_read.rs`, made `scope_index_for` fail-closed in `execution.rs:1598`, and tightened `cursor.rs` `proptest`, MCP LRU/frozen evidence, Python `include_evidence=True`, and TS `Frozen` + nested `schemaVersion: 2` tests.

## Verification Receipts (`8cdfd90b7`)

- **Zero-Pin-Churn:** `git diff --exit-code src/conformance/governed-operation-parity.json src/conformance/governed-surface-allowlist.json scripts/governed-surface-pin.json Cargo.lock` — exit `0`.
- **Rust:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --offline --manifest-path fuzz/Cargo.toml --bins`, `cargo check --manifest-path experiments/sdk_drivers/rust/Cargo.toml`, `slice50_graph_pagination` + `graph_expand` lib tests + `fathomdb` (`9 passed`) + `fathomdb-sdk` + `fathomdb-cli` (`2 passed`) + `fathomdb-inspector --test worker` (`12 passed`) + `fathomdb-mcp` (`365 passed`) + `fathomdb-py --lib` (`54 passed`) + `fathomdb-napi --lib` (`57 passed`) — all exit `0`.
- **Python (live checkout-owned `.venv` wheel rebuilt via `scripts/setup-python-owned.sh`):** Full 15-suite live pass (`103 passed in 13.77s` on `df5a8fdb4`) + `FIX-1` live pass (`58 passed in 4.57s` on `8cdfd90b7`); `ruff` & `pyright` `0` errors.
- **TypeScript (live compiled `.node` addon):** `npm --prefix src/ts run build && typecheck` exit `0`; `50 passed, 0 failed` (`df5a8fdb4`) + `5/5` (`8cdfd90b7` `slice50-graph-pagination.test.js`).
- **Governance & Repo Gates:** `check-governed-surface-pin.sh` (`110`), `check-sdk-surface-parity.py` (`66/66`, `41/41` tests), `check-module-boundaries.sh` (`198` modules, `35` governed), `check-release-smoke-sdk-compile.sh`, `check-test-target-coverage.py` (`257`), `generate-public-docs.py --check`, `agent-lint-md.sh`, `check-dev-hygiene.sh` — all exit `0`.
