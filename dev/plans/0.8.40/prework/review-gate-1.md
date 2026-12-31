---
title: FathomDB 0.8.40 Gate 1 adversarial plan review
status: APPROVED
target_release: 0.8.40
date: 2026-12-29
reviewer_role: 0.8.40 TIER_DEEP Adversarial Plan Reviewer (pro, read-only)
reviewer_conversation: 0829da16-5066-4b9f-8c58-0a7f9874045e
---

# FathomDB `0.8.40` — Independent `TIER_DEEP` Adversarial Plan Review (`Gate 1`)

- **Reviewed artifacts:** [`dev/plans/0.8.40/plan.md`](../plan.md), [`dev/plans/0.8.40/scope.md`](../scope.md), [`dev/plans/0.8.40/prework/slice-9-triage.md`](slice-9-triage.md), [`dev/plans/0.8.40/research/spike-s1-superseded-vectors.md`](../research/spike-s1-superseded-vectors.md), [`dev/plans/0.8.40/research/spike-s2-100k-1m-scale-profile.md`](../research/spike-s2-100k-1m-scale-profile.md), [`dev/plans/0.8.40/research/spike-s3-1e-properties-and-chunk-lifecycle.md`](../research/spike-s3-1e-properties-and-chunk-lifecycle.md), [`dev/plans/0.8.40/research/spike-s4-1e-pattern3-vs-pattern5-crossover.md`](../research/spike-s4-1e-pattern3-vs-pattern5-crossover.md), and live `HEAD` (`3dea3dff9c77840e91dc97a5d4a832ff6a90d01c`) Rust engine source files.
- **Final verdict:** **`APPROVE`** (after `FIX-1`; `0 P1`, `0 P2`, `4` non-blocking implementation cautions carried forward to Slices `10` and `40`).

## Round History

| Round | Verdict | Findings Summary | Disposition |
| --- | --- | --- | --- |
| **Round 1** | `REQUEST_CHANGES` | `5 P1`, `7 P2`, `6 Nits` | Fixed in `FIX-1` on [`plan.md`](../plan.md). |
| **Round 2** | **`APPROVE`** | `0 P1`, `0 P2`, `4` non-blocking implementation cautions | Cleared for HITL Gate 1 owner review. |

## Round 1 Findings Resolved in `FIX-1`

### P1 Findings (All 5 Resolved)

1. **`P1-1` (`status` provenance watermark & missing `doctor` coverage):** `validate_registered_provenance_integrity` (`readiness.rs:2858`) was NOT invoked in `doctor` or `check_integrity`, and `~340–390 ms` (not `< 250 ms`) is the honest post-watermark `status` latency floor.
   - **Resolution in `plan.md`:** Slice `30` (`W30-4`) now adds streaming `registered_provenance_integrity` to `doctor` and `check_integrity(full=true)` FIRST before gating hot-path `status` on `_fathomdb_scope_visibility_watermarks`, updates the `status` target honestly to `~340–390 ms` (non-blocking vs. baseline `1,136 ms`), and makes this an explicit Gate 1 ruling (`G1-040-STATUS-PROVENANCE-WATERMARK`).
2. **`P1-2` (Dropping `canonical_edges_scope_{from,to}_id_idx` regresses `erasure.rs` & breaks 3 index-name tests):** `erasure.rs:1074` and `erasure.rs:1309` filter by `(scope, from_id/to_id)` without `lifecycle = 'active'`, so dropping the old indexes would force full-table `SCAN canonical_edges` on erasure, plus 3 tests assert those exact index names (`migrations.rs`, `step39_scope_schema.rs`, `admission.rs`).
   - **Resolution in `plan.md`:** Slice `10` (`W10-3`) explicitly requires rewriting `erasure.rs:1074` and `erasure.rs:1309` (covering active + non-active edge lifecycles via index seeks) and updating the 3 index-name assertions in the same commit that drops the redundant indexes, verified by `EXPLAIN QUERY PLAN` non-scan tests.
3. **`P1-3` (Schema `41 -> 42` migration backfill, accretion guard, `declaration_digest`, export round-trip, & worker race):** Identified 5 load-bearing migration/lifecycle mechanics: `apply_42_pre_stamp` backfill for `active_head_count`, `-- MIGRATION-ACCRETION-EXEMPTION` for `agent-lint-migrations.sh`, `rehash_serving_declaration_for_schema_42` post-stamp digest sync, `logical_export_v2` `vector_retention` round-trip, and `projection_worker` supersession-before-drain race guard.
   - **Resolution in `plan.md`:** All 5 mechanics are explicitly specified across Slice `10` (`W10-3`) and Slice `20` (`W20-1`–`W20-3`), with golden Schema `41 -> 42` migration round-trip tests.
4. **`P1-4` (Shared-file conflict between Slices `20` and `30`):** Slices `20` and `30` both touch `projection_rebuild.rs`, `projection_generation.rs`, `data_plane_integrity*.rs`, and `check-low-core-concurrency.sh`, so concurrent execution would cause semantic merge hazards.
   - **Resolution in `plan.md`:** Enforced strict serialization (`10 -> 20 -> 30 -> 40 -> 50 -> 65 -> 70`) across all shared engine modules.
5. **`P1-5` (`ActivateStagedSource` Option B2 specification gaps):** Required exact canonical op naming, parent-only receipt semantics, revision-scoped chunk `logical_id`, `require_embedded` guard, parent-before-child ordering + `active_head_count` updates, `write_commit.rs:783` `Pending`-only relaxation, and `apply_soft_effects` `IN ('active','pending')` semantics.
   - **Resolution in `plan.md`:** Slice `40` (`W40-3`, `W40-4`) now specifies all 7 invariants explicitly, plus `ADR-0.8.40-1e-staged-parent-chunk-cutover.md` in Slice `10`.

### P2 Findings & Nits (All Resolved)

- Resolved all `7 P2` findings (including `P3` `MeanAccumulator` `< 256`-row guard, `old.kind == new.kind` + 4-table commit guard, read-before-`P2`-delete ordering, synchronous `_fathomdb_projection_terminal = 'up_to_date'` write, `S1` `500k` mixed uncontended re-measurement, `S2` `grouped.rs:244` floor scoping, `S3` `fathomdb-napi`/`fathomdb-py` `grouped_output.rs:130` parity, and `S2-P01` untracked primary-checkout files flagged as owner-side host cleanup) and Nits `2–6`.

## Non-Blocking Implementation Cautions Carried Forward (Round 2 `APPROVE`)

Implementers and slice reviewers MUST enforce these four cautions during execution:

1. **Slice `10` (`W10-3` — atomic `declaration_digest` bump):** Adding `vector_retention` to `declaration_digest()` MUST land in the exact same commit (`W10-3`) as `apply_42_post_stamp`'s `rehash_serving_declaration_for_schema_42` so no intermediate commit produces digest mismatches on migrated Schema `41 -> 42` databases.
2. **Slice `10` (`W10-3` — SQLite `DELETE` syntax at `erasure.rs:1309`):** SQLite does not support `DELETE ... UNION ALL` directly. Use a 4-arm `EXISTS(... UNION ALL ...)` query at `erasure.rs:1074` and 4 targeted `DELETE` statements inside the existing transaction at `erasure.rs:1309`, covering all lifecycles via index seeks (`EXPLAIN QUERY PLAN` verified).
3. **Slice `40` (`W40-1` — N-API test coverage):** When updating `fathomdb-napi/src/grouped_output.rs:130` (`2,048 B`/key alignment), also review and update `src/rust/crates/fathomdb-napi/src/grouped_output_tests.rs:312`.
4. **Cosmetic hygiene (fixed pre-Gate 1):** Updated `dev/plans/0.8.40/research/spike-s3-1e-properties-and-chunk-lifecycle.md` frontmatter from `status: ACTIVE` to `status: COMPLETE`.
