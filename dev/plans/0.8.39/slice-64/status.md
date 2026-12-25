---
title: "FathomDB 0.8.39 — Slice 64 Status (MCP-F3-PREDICATES-AND-PARITY)"
status: LANDED
slice: 64
release: 0.8.39
branch: dev/0.8.39
landed_sha: 6f027200e
date: 2026-12-24
---

# Slice 64 Status — `MCP-F3-PREDICATES-AND-PARITY`

## Summary

Slice `64` landed onto `dev/0.8.39` (`6d4a28243` + `FIX-1` `6f027200e`, merged into `dev/0.8.39`) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`). Zero governed-surface pin churn (`110 / 5 / 5 / 2`, `66` canonical ops), zero `Cargo.lock` edits, unmodified `hints_baseline` & `determinism` & `search` & `manifest` suites green, `SCHEMA_VERSION = 41` unchanged, and `0.8.38` publication hold intact.

### Landed Commits (`slice/0.8.39-s64`)

1. `6d4a28243` — Amended `ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md` §4.4 (`seq-457`), implemented pure `fathomdb-mcp/src/predicates.rs` (Draft 2020-12 `JsonSchema`, closed `PropertyPredicateArg`, `v2` canonical sort/dedup, `"fathomdb.mcp.graph-cursor-preds.v1\0"` SHA-256 commitment, recursive byte accounting), wired bounded `F3` predicates into `search` (`property_predicates` across all 6 routes) and `expand` (`edge_predicates`/`target_predicates`, keeping `expand.property_predicates` rejected as `unknown_argument`, pre-acquire `GraphCursorEntry` digest enforcement), added opt-in `orient(include_schema: bool = false)` and `SearchArgs.include_timings: bool = false` (`TraceOut.{timings_ms, graph_frontier}`, `0 B` default delta preserving `MR-043` / `hints_off_baseline.jsonl`), added boxed zero-echo `SdkErrorMeta` (`detail`, `category`, `is_retryable`, static `WriteValidationDetail`) on `ToolError`, updated `dev/interfaces/{mcp,mcp-tools}.md`, and extended `scripts/release/smoke/mcp-stdio-smoke.py --with-fixture`.
2. `6f027200e` — `FIX-1`: Remediated all `4 P2` findings from Reviewer B plus bundled Reviewer A nits:
   - `[Reviewer B P2 #1]` Added grouped-hybrid and grouped-frozen differential SDK parity + score equality (`<= 1e-9`) across all 6 search routes, plus non-vacuous `record.is_some() && error.is_none()` checks on every `fetch` item in `tests/slice64_f3_and_parity.rs`.
   - `[Reviewer B P2 #2]` Hardened `scripts/release/smoke/mcp-stdio-smoke.py --with-fixture` to fail closed on empty `filterable_keys` or missing `chosen_seed`, verify `expand` target fields & stdout+stderr zero `fdbgc1.` leaks, assert exact DB/WAL read-only digest invariance (with honest `-shm` comment), and added `s64_stdio_smoke_script_with_real_fixture_and_fail_closed_checks`.
   - `[Reviewer B P2 #3]` Replaced intermediate `serde_json::Value` parsing with direct streaming recursive `DeserializeSeed`/`Visitor` in `src/predicates.rs` enforcing nested duplicate-key rejection, `DESERIALIZE_MAX_DEPTH`, and pre-allocation cardinality caps, plus `< i64::MIN` documentation in `predicates.rs` and `dev/interfaces/mcp-tools.md`.
   - `[Reviewer B P2 #4]` Synced `dev/interfaces/contracts/search-filter.md:320-327` with amended `ADR #111` §4.4 (`seq-457`).
   - `[Bundled Nits]` Updated `estimate_dom_nodes` in `grouped.rs` (`+12` `timings_ms`, `+6` `graph_frontier`) and added non-mutating `Lru::peek` / `Session::peek_graph_cursor` so tampered cursors cannot mutate LRU recency.

## Verification Receipts (`6f027200e`)

- `cargo test --locked --offline -p fathomdb-mcp`: **46/46 targets green, `385 passed, 0 failed, 0 ignored`** (incl. unmodified `hints_baseline: 6`, `determinism: 3`, `search: 22`, `manifest: 5`, plus `slice64_f3_and_parity: 9`, `field_census: 1`, `slice90_omission: 2`, `slice53_consumer_check: 1`).
- `cargo test --locked --offline -p fathomdb-mcp --features default-embedder --test slice53_consumer_check`: `2 passed; 0 failed`.
- `python3 scripts/release/smoke/mcp-stdio-smoke.py --binary target/release/fathomdb-mcp` (zero-fixture) AND `--with-fixture` (via `FATHOMDB_S64_SMOKE_BIN` positive + bare-fixture fail-closed test): exit `0`.
- `cargo clippy --locked --offline -p fathomdb-mcp --all-targets -- -D warnings`, `cargo fmt --check -p fathomdb-mcp`, `ruff check scripts/release/smoke/mcp-stdio-smoke.py`, `agent-lint-md.sh`, `check-governed-surface-pin.sh`, `check-sdk-surface-parity.py`, `check-module-boundaries.sh`, `check-test-target-coverage.py`: all exit `0`.
