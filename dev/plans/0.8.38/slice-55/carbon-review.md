---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 55
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 55 (`ab23317ae..7123dcad3`)

## 1. Hunt Plan Review (`carbon-s55-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-55/find-a-bug-plan.md` on `dev/0.8.38` @ `676fdea4e`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `4` P2, `1` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `2` non-blocking execution `Nit`s), committed at `ab23317ae`
- **Key pre-execution catches promoted directly into TDD fixes:** Unix FIFO `open(2)` infinite hang (`open.rs:846-904`), unchecked `[-wal, -shm, -journal]` symlink/FIFO/dir clobber (`open.rs`, `migration_runner.rs`), vacuous `wal_attribution` oracle (`slice50_coordinated_wal_checkpoints.rs:629-632`), case-sensitive absent-sidecar collisions on APFS/NTFS (`day2_ops.rs:195-207`), `fathomdb-mcp` cached root `Slot` path drift (`registry.rs:604-617`), cross-OS `ci.yml` / `slice73-windows-napi-modules.json` / `check-low-core-concurrency.sh` gaps, two-store `Autonomous` + `ExplicitMaintenance` split in `P55-3`, and `MR-070.2` SDK surface boundary guardrails.

## 2. Code & Verification Review (`carbon-s55-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `ab23317ae..c31c9d2a2` (Round 1) -> `c31c9d2a2..57bebda6c` (`FIX-1`), merged `--no-ff` onto `dev/0.8.38` at `7123dcad3`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `2` P1, `1` P2, `2` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)

### Findings Remediated in `FIX-1` (`57bebda6c`)

1. **`P1-1` (`open.rs:3195-3268`, `projection_generation.rs:2545-2551`, `projection_registry.rs:2410-2437`, `slice55_almost_escape_hunt.rs:2202-2317`):** Wrapped the second metadata-validation block in `open_readonly_inner`, `Engine::read_embedding_readiness`, and `Engine::read_projections` in `rusqlite::Transaction::new_unchecked(..., TransactionBehavior::Deferred)` + `tx.commit()` (preserving `DropBehavior::Rollback` on `?`), eliminating torn `E_CORRUPT_PROJECTION_GENERATION` (`SQLITE_CORRUPT`) under concurrent writer `configure_projections`, with regression test `s55_fix1_p1_1_concurrent_configure_projections_vs_ro_open_readiness_and_projections`.
2. **`P1-2` (`fathomdb-mcp/src/registry.rs:1115-1174`, `fathomdb-mcp/tests/stores.rs`):** Updated `Registry::finish_open` to re-resolve root paths once outside `self.inner`, retarget `slot.source` under the mutex on mid-`Phase::Opening` root shadow/move, drain superseded `Ok` handles immediately, and clear `slot.last_error = None` on `Err` when `!shutting_down && source_retargeted` so waiting callers retry on the new path cleanly; covered by `finish_open_ok_arm_retargets_and_drains_when_earlier_root_shadows_mid_open` and `s55_fix1_p1_2_mid_open_single_caller_shadow_and_two_caller_move_recover_cleanly`.
3. **`P2-1` (`migration_runner.rs:1349,1496`, `open.rs:575`):** Wired `validate_sqlite_sidecars` immediately after `validate_database_file` in `plan_migration_chain` and `run_migration_chain_with_policy_and_verifier_locked`, and at the top of `read_schema_version_without_shm_restore`.
4. **`Nit-1` & `Nit-2` (`slice55_almost_escape_hunt.rs:440`, `open.rs:752-755`):** Raised `run_fifo_child` timeout from `2 s` -> `10 s` for `macos-15-intel` CI headroom, and added transient create-then-unlink `NotFound` fallthrough in `canonical_database_path` retry while failing closed on dangling symlinks.
