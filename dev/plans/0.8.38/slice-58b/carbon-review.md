---
title: Independent Adversarial Reviews — FathomDB 0.8.38 Slice 58-b (58.5)
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Independent Adversarial Reviews — Slice 58-b (`58.5`)

## 1. Plan Review (`carbon-s58b-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-58b/plan.md` on `dev/0.8.38` @ `754292ad0` (cross-checked against `src/inspector/**`, `fathomdb-engine/src/{lib,open,status,errors,day2_ops,connection_runtime,logical_export_v2}.rs`, `ADR-0.8.38 #108`, and `ADR-0.8.38 #109`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `4` P1, `6` P2, `3` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `2` non-blocking execution `Nit`s folded into `plan.md` @ `8b9f6c163`)
- **Key pre-execution catches:**
  1. **`P1-1` Two-branch live-WAL & zero-raw-FD preflight (`admission.rs`):** Caught that `admission.rs:140-141` hardcoded `immutable=1` for `validate_layout` (which fails on uncheckpointed live WAL / `ExternalLitestream` DBs) while unconditional `mode=ro` breaks zero-sidecar `preflight_guards.rs` and `0555` RO dirs. Locked sidecar `symlink_metadata` + `.rlock` `try_lock_shared()` / RO-dir `Spike A A6` posture probe before schema/layout, `SQLITE_FCNTL_FILE_POINTER` + `xRead(0..100)`, Branch A (`immutable=1` for quiescent/0555) vs Branch B (32-byte WAL header/checksum + committed Page-1 scan + `readonly(&path, false)` with newly-created `-shm` cleanup on refusal), plus `EngineOpenError::DatabaseLocked => Failure::preflight("locked")`.
  2. **`P1-2` Accurate `immutable: bool` threading & single-pass `Admitted`:** Caught non-existent `engine.is_immutable_fallback`, missed `readonly(..., false)` sites at `session.rs:140, 254` and `model.rs:97`, and the `0755` lockfile-free vs `0555` RO-dir hazard. Locked strict `EACCES`/`EROFS` + `Spike A A6` `immutable: bool` derivation, single-pass `Admitted` -> `Session::attach_admitted`, and `model::ready(&admitted.path, admitted.immutable)`.
  3. **`P1-3` Coexisting-writer `FixtureControl::Transition` & mutating tests:** Caught `worker.rs:179-200` and `tests/integration/{associations,lexical,graph,vector,disclosure}.rs` mutating via `session.engine()`; switched them to short-lived coexisting writable `Engine` handles and added `--features fixture-control` / `--features cached-cpu` gates.
  4. **`P1-4` UI `*_bytes` filter & exact `EngineStatus` / operator symbols:** Caught `app.js:561` stripping `*_bytes` keys from `metadata()`, pinned exact `EngineStatus` fields (`is_readonly`, `immutable`, `wal_exists`, `wal_bytes`, `wal_warning_threshold_bytes`, `wal_growth_warning`), and corrected `fathomdb_engine::compact_offline` and `VerifyExportReport { integrity == "ok", .. }`.
  5. **`P2-1`–`P2-6`:** Retained `&[admitted.path.parent()?, work]` in `model::confine`, removed stale `lock_device`/`lock_inode` from `storage.rs:2113-2114` & `process.rs:375, 386-389`, added `".rlock"` collision guards (`storage.rs:1690, 1977`), aligned `.lock` + non-vacuous `.rlock` checks across Rust and 5 browser lifecycle tests, wired `parity-0838.mjs` into `local-ci.sh` (clean-tree `--scoped --base <engine-fix>` before writing `status.md`), and enumerated all stale copy updates (`main.rs`, `README.md` preserving `0.8.37` pin, `package/README.md`, `server.rs`, `vector.rs`, `app.js`).

## 2. Independent Adversarial Code Review (`neon-s58b-code`, `gemini-4-neon-xhigh`)

- **Reviewed range:** `8b9f6c163..ffec06ae9` (Round 1) -> `ffec06ae9..403c03fa9` (`FIX-1`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `4` P2, `3` Nit; Commit 1 `10a57081b` `bm25f.rs` `APPROVE`-ready)
- **`FIX-1` Verdict (`403c03fa9`):** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `1` deferred `Nit`)
- **Key code-review catches fixed in `403c03fa9`:**
  1. **`P1-1` (`parity-0838.mjs`):** Eliminated 500 ms `check`-poller race after `COMMIT_MORE` by deterministically awaiting/clicking `"Refresh this view"` -> `"Database inventory"` before `"Canonical nodes"`.
  2. **`P1-2` (`admission.rs`, `model.rs`):** Wrapped `validate_layout()` and `model::ready()` in `DEFERRED` `BEGIN` snapshots to prevent torn reads under live active writers.
  3. **`P1-3` (`admission.rs`):** Returned `WalScan::VanishedOrEmpty` when `-wal` is unlinked or truncated to `0` bytes mid-preflight (re-reading `read_header_via_vfs`) while preserving `"initial_sidecar"` refusal on non-zero `< 32`-byte garbage headers.
  4. **`P2-1`–`P2-4` + `Nit-1`/`Nit-2`:** Prevented `model::ready()` from creating `-shm` on quiescent writable DBs before `.rlock` acquisition (`immutable || quiescent`); added `verify_immutable_posture()` failing closed `"attachment_expired"` on `chmod 0555 -> 0755` + writer activity; hoisted/cleaned `launchTmp` + graceful exit + `.rlock` release check in `parity-0838.mjs`; added `impl Drop for ChildWriter` + positive `0555` `model::ready(&ro_snap, true)` coverage; added `256 KiB` `BufReader` for WAL scanning; aligned canonical `.lock -> .rlock` probe / `.rlock -> .lock` drop order.

## 3. Final Code & Verification Review (`carbon-s58b-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `8b9f6c163..4abeac2d7` (`36` files changed, `+2,100 / -226` across commits `10a57081b`, `ffec06ae9`, `403c03fa9`, `4abeac2d7`), merged `--no-ff` onto `dev/0.8.38` at `5904daea5`
- **Round 1 Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `2` non-blocking `Nit`s)
- **Verified Sound via Deep Audit & 19 Independent Live Read-Only Spot-Checks (all exit `0`):**
  - Confirmed `Fts5Tokenizer` (`bm25f.rs`) eliminates `SQLITE_READONLY` on `open_readonly` with zero `seq-445` ranking drift (`s20_bm25f_search_on_open_readonly_matches_writer_and_preserves_0555_dir` `1/1`).
  - Confirmed zero raw `File::open` / `fs::read` on `<db>` or `<db>-shm` across `src/inspector/src/**`, `parity_0838_tests` (`6/6` default + `6/6` `cached-cpu`), `boundary_tests` (`2/2` subprocess parents + `3` confined children), `worker` (`12/12` default + `13/13` `fixture-control`), `unit/*.mjs` (`12/12`), `test_local_ci.py` (`25/25`), and clean-tree `local-ci.sh --scoped --base 10a57081b` (`91/91` installed browser tests incl. `parity-0838.mjs`).
  - Confirmed all governance gates (`check-governed-surface-pin.sh`, `check-sdk-surface-parity.py`, `check-module-boundaries.sh`, `check-test-target-coverage.py`, `test_nextest_config_selectors.sh`, `check-version-pins.py --version 0.8.37 --expected-published 0.8.37` across `70` files, `agent-lint-md.sh`, `check-release-state-views.sh`) exit `0`; Schema `41`, `governed-surface-pin.json` (`64` ops / `107` allowlist / `50` errors), and `.github/workflows/ci.yml` untouched.
- **Non-Blocking Follow-Up `Nit`s Recorded (`2`):**
  - `Nit-1`: `session.rs:301` passes `check_dir_readonly = false` in `connection()` (optional future tightening to `true` alongside `ensure_engine_scope`/`resume_engine`).
  - `Nit-2`: `bm25f.rs:48-49` optional `prepare_cached` for `DELETE`/`INSERT` on the in-memory scratch connection.
