---
title: FathomDB 0.8.40 — Slice 40 Review & Closeout Receipt
status: APPROVED
target_release: 0.8.40
slice: 40
date: 2026-12-31
---

# Slice 40 Review & Closeout Receipt (`PARENT-CHUNK-AND-SCORED-TEXT-1E`)

- **Branch / Worktree:** `slice/0.8.40-s40` (`/mnt/data/worktrees/fathomdb-0.8.40-s40`), cut from `dev/0.8.40` @ `d7faaa60a`.
- **Merge SHA on `dev/0.8.40`:** `51ef0046d` (head of `slice/0.8.40-s40` at `5093eb04c`, 7 clean commits including `S40 FIX-1`).
- **Plan Review (`TIER_DEEP` `pro`):** `REQUEST_CHANGES` (Round 1: 6 P1 / 5 P2) -> **`APPROVE`** (Round 2, committed at `d7faaa60a`).
- **Independent `2× pro` Adversarial Code Review:**
  - **Code Reviewer A (`pro`, W40-1/W40-2/W40-4 — Vector-Arm Fallback, Hoisted Validation / Batched Soft-Closure, `TextLedger` & Py/NAPI `grouped_output`):** **`APPROVE`** on Round 1 (`0 P1`, 5 minor non-blocking P2s; A-P2-1 EQP assertion tightened in `5093eb04c`).
  - **Code Reviewer B (`pro`, W40-3 — `ActivateStagedSource` Atomicity, 4-Site Staging Eligibility, `actuation.rs` & `PackedVectorStore` Batching):** Round 1 `REQUEST_CHANGES` (2 blocking P1s: B-P1-1 raw `INSERT OR IGNORE INTO _fathomdb_vector_kinds` missing NOT NULL `profile`, B-P1-2 custom declared `vector.kinds` under `EmbedderChoice::None` bypassing `require_embedded` / enrollment; plus 4 P2s) -> targeted Round 2 re-review on `5093eb04c` (Lever #1) -> **`APPROVE`**.

## Delivered Commits (`d7faaa60a..5093eb04c`)

1. `e7a8e4edb` — `W40-1`: fixed P0 `dependency_closure::vector_arm_requires_fallback` by restricting both `has_incomplete_closures` and deduplicated `src` arms on default active-only reads (`!include_superseded && !include_inactive`) to live eligible derived owners while keeping `include_superseded || include_inactive` unfiltered and fail-closed, with pre- and post-`ANALYZE` EQP index-seek assertions.
2. `5fe0bd088` — `W40-2`: introduced immutable-only `VerifiedPersistedSource` + per-batch `SourceBodyCache` (isolated between `simulate_request` and `actuate_new`, disabled when `!coalesce_visibility`, invalidated on same-batch parent mutation), explicit `canonical_nodes.state` loading at `dependency.rs`, upfront `artifact_class` validation + `4,096`-chunked `json_each` & `EraseTargets::Many` in `apply_soft_effects` (widened to `state IN ('active', 'pending')` for abandoned-staging GC), and `4,096`-chunked `json_each` `soft_proof` across `ROW_OWNED_PROJECTIONS` (`entity_class IN ('node', 'edge')` on `canonical_property_values`).
3. `e26ac49ec` — `W40-3`: implemented `ActuationOperationV1::ActivateStagedSource(ActivateStagedSourceV1)` (Gate 1 Ruling #3 Option B2, `+0` top-level governed ops, zero `_fathomdb_actuation_receipts` rebuild), unified strict `Pending`-only staging eligibility across all 4 lockstep sites (`write_commit.rs`, `dependency.rs`, `dependency_closure.rs`, `projection_generation.rs`), added chunk-batched `PackedVectorStore::update_eligibility_for_rowids_batch_on_conn` + `refresh_vector_eligibility_batch_on_conn` + `refresh_vector_attr_values_batch_on_conn` + `purge_row_projections_for_cursors_in`, re-exported `ActivateStagedSourceV1` from `fathomdb-engine`, `fathomdb-sdk`, and `fathomdb`, wired all `actuation.rs` hooks (drain, boundary cursor + `i64::MAX` `WriteCursorExhausted`, `validate_refusal_shape`, `created_by_request`, parent-only `affected_revision_ids` + `erase_source` redaction, monotonic `MAX` `RESERVED_WRITE_CURSOR_KEY`, watermark invalidation, `require_embedded` + `terminal = 'failed'` guard), restricted `detect_vector_soft_fallback` on default reads to live visible rows (caught by new stateful proptest in `slice56_stateful_models.rs`), and added the full real-DB matrix in `tests/slice40_parent_chunk_cutover.rs`.
4. `7b930eace` — `W40-4`: tuned `collapse/hydrate.rs` `TextLedger` (`properties` `64× -> 10×`, dropped duplicate `reserve_evidence` properties charge, deduplicated `source_body` by `(ar.scope, sl.source_revision_id)`, tuned `ev_metadata` `64× -> 12×`), tuned Py & NAPI `grouped_output.rs:130` (`2,048 B -> 512 B/key` while preserving `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`), updated `"Many small metadata nodes"` + added `100`-hit Pattern 3 rich-metadata admission tests in both crates, and amended `dev/adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md` §3.2 in the same commit.
5. `73a4d8be6`, `596051a82` — resolved clippy pedantic lints and registered `purge_row_projections_for_cursors_in` in `experiments/slice35_virtual_mutation_audit.py`.
6. `5093eb04c` — `S40 FIX-1`: resolved Reviewer B P1-1 (`register_vector_kind` enrollment), B-P1-2 (`declared_custom_vector_kinds_from` parity under `EmbedderChoice::None`), B-P2-1 (`slice56_stateful_models.rs` `staged_drained`/`active_drained` flake fix + `cfg.clone()`), B-P2-2 (direct `SUM(active_head_count)` scale assertion), B-P2-3 (strict canonical `u64` parse of `RESERVED_WRITE_CURSOR_KEY`), B-P2-4 (`deny_unknown_fields` on `ActivateStagedSourceV1`), and A-P2-1 (strict 2 non-`AUTOMATIC` `SEARCH own USING` EQP check).

## Key Measurements (Unoptimized Debug Profile, Real DB)

- **`soft_proof` query count (`200`-chunk closure, `SqlTraceGuard`):** `13` `SELECT COUNT(*)` queries (down from `1,807`; bound `<= 15`).
- **Atomic `ActivateStagedSource` cutover lock wall time (`0 ms` post-cutover visibility lag, `0` v1 leakage, `0` `doctor` findings, `check_integrity(full=true)` Clean, `SUM(active_head_count) == v2_n + 1`):**
  - `200 -> 100` chunks: `73.0 ms`
  - `500 -> 250` chunks: `173.6 ms`
  - `1,500 -> 800` chunks: `489.8 ms`
  - `2,500 -> 1,500` chunks: `831.8 ms`
- **`TextLedger` & Py/NAPI `100`-hit Pattern 3:** `search_with_evidence` collapsed `limit = 100` with `100 KiB` shared parent body admitted at `1,532 B`, `2,556 B`, and `4,092 B` inline properties per chunk (`> 16 MiB` still fails closed); `fathomdb-py` (`55/55`) and `fathomdb-napi` (`58/58`) admit `100`-hit rich-metadata envelopes under `16 MiB` while rejecting `> 16 MiB` pre-converter.

## Verification Gates Passed (Final `5093eb04c`)

- Unfiltered `fathomdb-engine --lib`: `380/380` (default) and `411/411` (full Linux feature union).
- `cargo test --locked --workspace --no-run`: PASS (`Cargo.lock` untouched).
- `fathomdb-engine --features operator,test-hooks`: `2,479/2,479` (on `596051a82`) + `slice40_parent_chunk_cutover` & `slice56_stateful_models` `20/20` (on `5093eb04c`); `fathomdb-py --lib`: `55/55`; `fathomdb-napi --lib`: `58/58`; `fathomdb-sdk`: `126/126`.
- `scripts/check-test-target-coverage.py`: PASS (`267` targets).
- `scripts/check-low-core-concurrency.sh`: PASS (`3×13` on `cpus=0,1`).
- `scripts/check-sdk-surface-parity.py` (`110/66`) & `scripts/check-governed-surface-pin.sh`: PASS.
- `scripts/tests/slice65_managed_connection_owners.py` & `pytest tests/experiments/test_sdk_registry.py` (`4/4`): PASS.
- `scripts/setup-python-owned.sh --provision`, `scripts/agent-lint.sh`, and `scripts/agent-verify.sh --tier=fast` (`56/57` pass, `1` skipped `test-surrealdb-competitive-driver`, `0` fail): ALL PASS.
- **Carry-forward noted for Slice 50 (`fathomdb-mcp`):** `fathomdb-mcp::fetch_expand::expand_past_the_engine_work_bound_is_bound_exceeded` (1/385) has pre-existing Slice 30 drift because depth-1 streaming `graph.expand` (`6dcc7bd26`) now paginates `10,001`-leaf hubs cleanly with `bound: "result_limit"` + `next_cursor` instead of hitting `bound_exceeded`; Slice 50 owns `fathomdb-mcp` and will align that test to depth-2 / work-bound semantics alongside depth-1 streaming coverage.
