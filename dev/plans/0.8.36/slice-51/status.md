---
title: FathomDB 0.8.36 Slice 51 Status — Downstream Retrieval/Query Findings, F1/F4 Fixes & Roadmap/Ledger Disposition
status: CLOSED
date: 2026-12-08
slice: 51
target_release: 0.8.36
---

# Slice 51 Status — Downstream Retrieval/Query Findings, `F1`/`F4` Fixes & Roadmap/Ledger Disposition

- **Status:** `CLOSED` (`@reviewer` `gemini-4-carbon-medium` adversarial diff review `VERDICT: APPROVE` at board `#42`)
- **Branch / Worktree:** `dev/0.8.36` (`/mnt/data/worktrees/fathomdb-0.8.36`)

## Landed Changes

1. **`F1` — Index-driven `read.canonical_page` & `read.list` for `property_predicates`:**
   - Added `select_cpv_driver_predicate` (`Eq` string/number > `Eq` bool > range `Lt`/`Lte`/`Gt`/`Gte`; `Ne` excluded) and unary `+{alias}.write_cursor` in `append_cpv_property_predicate` (`src/rust/crates/fathomdb-engine/src/filter.rs`) to defeat SQLite's transitive-inequality rewrite (`write_cursor > ?`) that caused quadratic correlated scans.
   - Refactored `canonical_page_query_on` and extracted `read_list_query_on` (`src/rust/crates/fathomdb-engine/src/read.rs`) to drive selective `property_predicates` under default active `ReadView` from `canonical_property_values cpv_0 CROSS JOIN canonical_nodes`, preserving covering-index `write_cursor ASC` order (zero temp B-tree for `Eq`, explicit `ORDER BY cn.write_cursor ASC` for ranges).
   - Added `EXPLAIN QUERY PLAN` and end-to-end pagination/ordering/relaxed-view tests in `read.rs`.
2. **`F4` (binding parity) — Python & TypeScript `FilterTerm::Property(PropertyPredicate)`:**
   - Python: added `fathomdb.filter.Property`, `Filter.to_search_filter()`, `Filter.to_native_terms()`, `from_search_filter()`, and updated `python_surface_additions.json` + `test_slice130_package_boundary.py` + `test_filter_unification.py`.
   - TypeScript / `fathomdb-napi`: added `{ term: "property", predicate: PropertyPredicate }`, `property_predicate` N-API input, fail-closed `encodePropertyPredicate` validation in `filterToSearchFilter`, and `filter-unification.test.ts`.
3. **`F2` & `F4` cap documentation:**
   - Explicitly documented `actuate`'s `1–128` operation cap and `graph.neighbors`'s `50`-result hard cap across `dev/interfaces/contracts/{write-actuate,graph-evidence,search-filter}.md` and `docs/reference/{rust-api,rust-sdk,mcp,python-api,typescript-api}.md`.
4. **`T1` overflow-chunking closure, `0.8.35` published status & discoverable `0.8.38`/backlog records:**
   - Closed `TC-2a9f89fa-5302-44b7-a14e-97b9d9cbde90` (`seq 390`) and opened discoverable `0.8.38` todos (`O1` `TC-026d7613`, `F3` `TC-bb61b27d`, `O4` `TC-0b707e85`, `O8` `TC-62885398`) plus unassigned `F2/F4` backlog consideration (`TC-fd7896b0`, `seq 391..395`) via `ledgerwrite`.
   - Updated in lockstep: `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, `dev/ROADMAP.md`, `dev/plans/0.8.36/scope.md`, `dev/plans/0.8.38/scope.md`, `dev/design/low-latency-observability.md`, and `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md`.
5. **Slice 50 carry-over fix:**
   - Updated `src/rust/crates/fathomdb-engine/tests/slice50_fuzz_regressions.rs` hardcoded `"schema_version": 40` fixtures to `fathomdb_schema::SCHEMA_VERSION`.
