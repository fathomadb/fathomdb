---
title: "FathomDB 0.8.39 — Slice 40 Status (READ-CATALOG-AND-F3-PREDICATES)"
status: LANDED
slice: 40
release: 0.8.39
branch: dev/0.8.39
landed_sha: a50e955a4
date: 2026-12-24
---

# Slice 40 Status — `READ-CATALOG-AND-F3-PREDICATES` (`ADR #111` + `ADR #112`)

## Summary

Slice `40` landed onto `dev/0.8.39` (`f6a8ecad6..a50e955a4`, `6` commits merged via `--no-ff` preserving the Commit 1a governed-surface pin SHA `109a84da5`) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`). `SCHEMA_VERSION = 41` remains unchanged (zero DDL/migrations; zero `Cargo.lock` edits).

### Landed Commits (`f6a8ecad6..a50e955a4`)

1. `109a84da5` — `Commit 1a`: Governed surface manifests (`65 -> 66` live ops adding `read.catalog`, `109 -> 110` allowlist members), `dev/interfaces/` contract & language delta docs (all strictly `<= 51,200 B`), and regenerated `docs/generated/sdk-operation-map.md`.
2. `1e9d2254b` — `Commit 1b`: `scripts/governed-surface-pin.json` pinned to `109a84da56f7f33c80d1241501ef1f7d9386f992` (`git_blob_sha1=f6006c6fc24e48f417070edcd091c86b8ef0d3a8`, `sha256=1bfd9cafc0cd56178b7654168249e0f2c34aba501a1f937833493f387568d2b5`) + pin & parity test updates.
3. `2bbe77802` — `Stage 3`: Rust engine `catalog.rs` (`governed catalog`, single `DEFERRED` reader tx, `open_readonly`-compatible, 5 `CatalogBudget` bounds, `D01` nondisclosure, erasure/audit exclusion), `F3` 4-variant `PropertyPredicate` (`Compare`/`In`/`And`/`Or`), encode-only `0x50 0x02` & `fdbgev1.` tag `4`, Path A `PackedAttrOp::InSet` pushdown vs CPV SQL preselection guarding Schema `41` sentinel collision, `collapse/sources.rs` ceilings, `evidence/` clearing, facade (`68 -> 76`), Rust SDK, MCP `orient` (`not_in_this_release == ["verdict"]`), `registry-sdk.rs`, and all 4 `fuzz/` targets.
4. `f99571264` — `Stage 4`: Python (`fathomdb-py`, `src/python/`, `.pyi` + `python_surface_additions.json` preserving frozen `native_stub_sha256`, `PyBool`-before-`PyInt` guard, real-DB + `hypothesis` tests) and TypeScript (`fathomdb-napi` zero `pub async fn` / `u64_to_safe_js_i64`, `src/ts/`, `-0` float-tag & `bigint` precision, `66/66` parity, live tests), plus CSV `parse_projection_roles` fix in `catalog.rs` and 2 pre-existing Slice 30 test assertion fixes (`standalone.rs:202`, `slice50_lightweight_controls.rs:531-536`).
5. `e5b27613b` — Live wheel `pytest` fix: aligned cross-SDK `freeze_read_context` invalid-`F3` errors to `FrozenReadError(context_invalid, "/eligibility/propertyPredicates")` and fixed Python edge test payload.
6. `a50e955a4` — `FIX-1`: Remediated all `1 P1`, `9 P2`, and `4 Nit` findings from Double Adversarial Review Round 1:
   - Added direct `packed_vector/tests.rs` unit tests for `InSet` matching, all contradiction intersections (`InSet x InSet`, `InSet x Eq`, `InSet x NeWithPrefix`, `String`/`Bool` cross-domain), and Schema `41` `""` sentinel rejection, plus real-DB `ConstantUnitEmbedder` Path A vector-arm pushdown vs CPV preselection oracle test.
   - Latched `kinds_budget_full` / `edge_kinds_budget_full` on `ByteBudget` overflow in `catalog.rs` and accounted `scoped_entry_count`/`count_exact`/`roles` in byte probes.
   - Replaced hand-copied SQL with live `Engine::explain_canonical_page_query_for_test` (`read::canonical_page_query(...)`) across `canonical_property_values_{text,num,bool}_idx`.
   - Enforced PyO3 in-loop `MAX_GROUP_BRANCHES` / `MAX_IN_LIST_CARDINALITY` guards (with `itertools.repeat` regression test), Python `types.py` non-sequence/str/bytes/dict + depth guards, closed-dict checks on `{"term": "property", "predicate": ...}`, and `_validate_frozen_trace_context` NUL/RS/closed-key checks.
   - Scoped N-API & TS `InvalidFilter -> FrozenReadError("/eligibility/propertyPredicates")` strictly to `property_predicates` lowering using exact JSON `TypedEnvelope.code` parsing.
   - Added byte-exact `0x50 0x01`/`0x50 0x02` and `fdbgev1.` tag `1`/`4` tests, broadened multi-scope/superseded/inactive/out-of-window differential `proptest` across all 6 query surfaces, added multi-scope MCP `orient` isolation test, and made TS subscriber re-entry assertion non-vacuous.

## Verification Receipts (`a50e955a4`)

- **Rust:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings`, `packed_vector::tests` (`25 passed`), `frozen_read` (`10 passed`), `graph_expand::execution` tag `1`/`4` (`1 passed`), `slice40_catalog_and_f3_predicates --features test-hooks` (`10 passed`), `fathomdb-mcp` `slice90_omission` + `field_census` (`3 passed`), `fathomdb-py --lib` (`54 passed`), `fathomdb-napi --lib` (`57 passed`), `cargo check --offline --manifest-path fuzz/Cargo.toml --bins` — all exit `0`.
- **Python (live checkout-owned `.venv` wheel rebuilt via `scripts/setup-python-owned.sh`):** `60 passed in 11.78s` across 9 test suites (`test_slice40_catalog_and_f3.py`, `test_filter_unification.py`, `test_surface.py`, `test_sdk_surface_parity_oracle.py`, `test_slice130_package_boundary.py`, `test_slice38_graph_predicates.py`, `test_slice30_observability.py`, `test_slice35_frozen_read.py`, `test_slice41_frozen_read_stability.py`); `ruff` & `pyright` `0` errors.
- **TypeScript (live compiled `.node` addon):** `npm --prefix src/ts run build && build:native:debug && typecheck` exit `0`; `28 passed, 0 failed` (`slice40-catalog-and-f3`, `slice38-graph-predicates`, `sdk-surface-parity` `66/66`, `surface`, `slice41-evidence-property-predicates`, `slice45-pagination`).
- **Governance & Repo Gates:** `check-governed-surface-pin.sh` (`110` allowlist), `check-sdk-surface-parity.py` (`110` signed / `66` live, `41/41` tests), `check-module-boundaries.sh` (`196` modules, `34` governed), `check-test-target-coverage.py` (`257` targets), `check-release-smoke-sdk-compile.sh`, `generate-public-docs.py --check`, `agent-lint-md.sh` — all exit `0`.

## Non-Blocking Follow-Ups (Tracked for Slices 64 / 72 / 75)

- Slice `64` (`MCP-F3-PREDICATES-AND-PARITY`, per `seq-457`) will amend `ADR #111` §4.4 to expose bounded `F3` predicates on MCP `search` & `expand` and flip Slice `40`'s MCP rejection test in `slice90_omission.rs`.
- Minor non-blocking Python/N-API hardening candidates from Reviewer B (`schema_version != 1` precedence over invalid predicates on double-fault in Python `freeze_read_context`; slicing materialized `list`/`tuple` inputs before copy in `types.py`; extending `test_hypothesis_f3_python_oracle` beyond `search_text_only` + `read.list`).
