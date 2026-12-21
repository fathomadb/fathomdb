---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 58-b (58.5)
status: IN_PROGRESS
target_release: 0.8.38
date: 2026-12-20
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 58-b (`58.5`)

## 1. Plan Review (`carbon-s58b-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-58b/plan.md` on `dev/0.8.38` @ `754292ad0` (cross-checked against `src/inspector/**`, `fathomdb-engine/src/{lib,open,status,errors,day2_ops,connection_runtime,logical_export_v2}.rs`, `ADR-0.8.38 #108`, and `ADR-0.8.38 #109`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `4` P1, `6` P2, `3` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `2` non-blocking execution `Nit`s folded into `plan.md`)
- **Key pre-execution catches:**
  1. **`P1-1` Two-branch live-WAL & zero-raw-FD preflight (`admission.rs`):** Caught that `admission.rs:140-141` hardcoded `immutable=1` for `validate_layout` (which fails on uncheckpointed live WAL / `ExternalLitestream` DBs) while unconditional `mode=ro` breaks zero-sidecar `preflight_guards.rs` and `0555` RO dirs. Locked sidecar `symlink_metadata` + `.rlock` `try_lock_shared()` / RO-dir `Spike A A6` posture probe before schema/layout, `SQLITE_FCNTL_FILE_POINTER` + `xRead(0..100)`, Branch A (`immutable=1` for quiescent/0555) vs Branch B (32-byte WAL header/checksum + committed Page-1 scan + `readonly(&path, false)` with newly-created `-shm` cleanup on refusal), plus `EngineOpenError::DatabaseLocked => Failure::preflight("locked")`.
  2. **`P1-2` Accurate `immutable: bool` threading & single-pass `Admitted`:** Caught non-existent `engine.is_immutable_fallback`, missed `readonly(..., false)` sites at `session.rs:140, 254` and `model.rs:97`, and the `0755` lockfile-free vs `0555` RO-dir hazard. Locked strict `EACCES`/`EROFS` + `Spike A A6` `immutable: bool` derivation, single-pass `Admitted` -> `Session::attach_admitted`, and `model::ready(&admitted.path, admitted.immutable)`.
  3. **`P1-3` Coexisting-writer `FixtureControl::Transition` & mutating tests:** Caught `worker.rs:179-200` and `tests/integration/{associations,lexical,graph,vector,disclosure}.rs` mutating via `session.engine()`; switched them to short-lived coexisting writable `Engine` handles and added `--features fixture-control` / `--features cached-cpu` gates.
  4. **`P1-4` UI `*_bytes` filter & exact `EngineStatus` / operator symbols:** Caught `app.js:561` stripping `*_bytes` keys from `metadata()`, pinned exact `EngineStatus` fields (`is_readonly`, `immutable`, `wal_exists`, `wal_bytes`, `wal_warning_threshold_bytes`, `wal_growth_warning`), and corrected `fathomdb_engine::compact_offline` and `VerifyExportReport { integrity == "ok", .. }`.
  5. **`P2-1`–`P2-6`:** Retained `&[admitted.path.parent()?, work]` in `model::confine`, removed stale `lock_device`/`lock_inode` from `storage.rs:2113-2114` & `process.rs:375, 386-389`, added `".rlock"` collision guards (`storage.rs:1690, 1977`), aligned `.lock` + non-vacuous `.rlock` checks across Rust and 5 browser lifecycle tests, wired `parity-0838.mjs` into `local-ci.sh` (clean-tree `--scoped --base dev/0.8.38` before writing `status.md`), and enumerated all stale copy updates (`main.rs`, `README.md` preserving `0.8.37` pin, `package/README.md`, `server.rs`, `vector.rs`, `app.js`).

## 2. Code & Verification Review (Pending)

- Pending Slice `58-b` TDD implementation and verification in `/mnt/data/worktrees/fathomdb-0.8.38-s58b`.
