---
title: FathomDB 0.8.38 Slice 55 — Almost-Escape Hunt Execution Status
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Slice 55 Status — `ALMOST-ESCAPE-HUNT`

- **Worktree / Branch:** `/mnt/data/worktrees/fathomdb-0.8.38-s55` (`feat/0.8.38-s55`, base `ab23317ae`)
- **Plan:** [`find-a-bug-plan.md`](./find-a-bug-plan.md) (`APPROVED`)
- **Defects Remediated:** `10` total (`6` confirmed pre-plan defects + `4` additional real concurrency/safety defects discovered live during execution)

## 1. FAIL / DEFECT FOUND & FIXED

### Confirmed Plan Defects (`1`–`6`)

1. **Defect 1 (Class C1) — Win32 `CopyFileExW` live-writer `fs::copy` sharing violation**
   - **Root Cause:** `slice20_open_readonly_locking.rs:544` and `slice40_stage1_replication_gdpr.rs:1029-1030` called `fs::copy(...)` on live open SQLite writer handles, triggering Win32 `ERROR_SHARING_VIOLATION`.
   - **Fix:** Replaced with streaming `File::open` + `File::create` + `std::io::copy` + `flush` matching `slice50_coordinated_wal_checkpoints.rs:85-90`. Audited all `0.8.38`-touched Rust files (`origin/main..HEAD`) for live-handle `fs::copy`, bare `"python3"`, and ungated Unix-only symbols (zero additional hazards found).
   - **Regression Verification:** `slice20_open_readonly_locking` (`14/14`), `slice40_stage1_replication_gdpr` (`8/8`).

2. **Defect 2 (Class C1) — Unix FIFO `open(2)` infinite hang in `open_regular_file_nofollow_inner`**
   - **RED Reproducer:** `s55_p1_sidecar_symlink_fifo_dir_fail_closed` (`s55_p1_fifo_child_probe` 2 s-timeout child harness planting `mkfifo` FIFOs at `.lock`, `.rlock`, `-wal`, `-shm`, `-journal`).
   - **Root Cause:** `src/rust/crates/fathomdb-engine/src/open.rs:866` passed `O_NOFOLLOW | O_CLOEXEC` without `O_NONBLOCK`, causing `open(2)` on a writerless FIFO to block forever before reaching `file.metadata()?.file_type().is_file()`.
   - **Fix:** Added `libc::O_NONBLOCK` on Unix in `open_regular_file_nofollow_inner`, verified regular-file metadata, and cleared `O_NONBLOCK` via `libc::fcntl(fd, F_GETFL/F_SETFL)`.
   - **Regression Test:** `slice55_almost_escape_hunt::s55_p1_sidecar_symlink_fifo_dir_fail_closed` (all 5 sidecars across `open`, `open_readonly`, `open_exclusive`, `read_migration_history` fail closed in `< 2 s`).

3. **Defect 3 (Class C1) — Unchecked `[-wal, -shm, -journal]` symlink/FIFO/directory clobber**
   - **RED Reproducer:** `s55_p1_sidecar_symlink_fifo_dir_fail_closed` failed immediately on `open_readonly` accepting a directory at `-shm` (and symlink-following `is_fresh_database_path` omitting `-shm`).
   - **Root Cause:** `open.rs` (`admit_current_database_with_create_and_shm`, `is_fresh_database_path`, `open_with_migrations`, `open_readonly_inner`, `open_locked`), `migration_runner.rs` (`read_migration_history`), and `operator/data_plane.rs` (`open_recovery_connection`) did not validate `[-wal, -shm, -journal]` via `symlink_metadata` before SQLite opened the database.
   - **Fix:** Added `validate_sqlite_sidecars` (validating `["-wal", "-shm", "-journal", ".rlock"]` via `symlink_metadata`, rejecting symlinks, non-regular files, and Windows reparse points) across all entry points, and updated `is_fresh_database_path` to check `["", "-wal", "-shm", "-journal"]` via `symlink_metadata`.
   - **Regression Test:** `slice55_almost_escape_hunt::s55_p1_sidecar_symlink_fifo_dir_fail_closed` (victim SHA-256 unchanged, `AC-024b` main DB byte-identity preserved).

4. **Defect 4 (Class C4) — Vacuous `wal_attribution` oracle in `slice50_coordinated_wal_checkpoints.rs`**
   - **Root Cause:** `s50_post_drain_early_return_no_embedder_zero_wal_attribution_pollution` (`lines 629-632`) asserted `wal_attribution_checkpoint_records_for_test().is_empty()` without enabling the collector via `set_wal_attribution_enabled_for_test(true)`.
   - **Fix:** Armed `engine.set_wal_attribution_enabled_for_test(true)` before `drain(5_000)` and added a positive control (`engine.checkpoint_at_rest_for_test()`) proving `!wal_attribution_checkpoint_records_for_test().is_empty()` when a tracked checkpoint executes.
   - **Regression Test:** `slice50_coordinated_wal_checkpoints::s50_post_drain_early_return_no_embedder_zero_wal_attribution_pollution` (`PASS`).

5. **Defect 5 (Class C1) — Case-sensitive absent-sidecar collision check in `day2_ops.rs`**
   - **RED Reproducer:** `s55_p1_case_insensitive_sidecar_collision_refused` failed RED when `Engine::backup("STORE.SQLITE")` succeeded in the same canonical parent directory as `store.sqlite`.
   - **Root Cause:** `reject_existing_or_live_collisions` (`src/rust/crates/fathomdb-engine/src/day2_ops.rs:195-207`) and `safe_export_staged` (`lines 378-384`) compared candidate paths strictly case-sensitively, allowing uppercase absent-sidecar collisions (`STORE.SQLITE-JOURNAL`, `STORE.SQLITE-WAL`) on case-insensitive APFS/NTFS filesystems.
   - **Fix:** Added `paths_collide_same_parent_case_insensitive` in `day2_ops.rs` and applied it in both `reject_existing_or_live_collisions` and `safe_export_staged` `out`/`manifest` overlap checks.
   - **Regression Test:** `slice55_almost_escape_hunt::s55_p1_case_insensitive_sidecar_collision_refused` (`PASS`).

6. **Defect 6 (Class C5) — `fathomdb-mcp` cached root `Slot` path drift, shadowing & live symlink leak**
   - **RED Reproducer:** Three new tests in `src/rust/crates/fathomdb-mcp/tests/stores.rs` all failed RED:
     - `s55_root_slot_earlier_root_shadows_cached_open_slot_and_sc06_conflict`: served stale `root2/notes.sqlite` after `root1/notes.sqlite` appeared.
     - `s55_root_slot_move_root2_to_root1_retargets_cleanly`: permanently returned `unknown_store` with `"candidates": ["notes"]` after moving `root2/notes.sqlite -> root1/notes.sqlite`.
     - `s55_root_slot_live_symlink_replacement_while_ready_drains_and_fails_closed`: leaked the open `Phase::Ready` engine and `.rlock` indefinitely when `idle_timeout_secs == 0`.
   - **Root Cause:** `Registry::ensure_slot` (`src/rust/crates/fathomdb-mcp/src/registry.rs:604-617`) and `open_store` (`line 1269`) only checked `is_root_path_valid(name, old_path)` on the cached path without re-resolving root precedence or draining replaced `Phase::Ready` slots.
   - **Fix:** Purely inside `fathomdb-mcp/src/registry.rs` (zero SDK surface change; hosted-vs-configured path aliasing remains contract-exempt per `dev/interfaces/mcp.md` `MR-070.2`): re-resolve root-discovered slots via `self.config.resolve(name)` outside the mutex, retarget and drain `Phase::Ready` slots on root move/shadowing, drain and fail closed with `unknown_store` on `SC-06` conflict or live symlink replacement, and re-verify resolved path in `open_store` and `finish_open`.
   - **Regression Tests:** All 3 new tests in `fathomdb-mcp/tests/stores.rs` (`19/19 PASS`).

### Additional Live Defects Discovered & Fixed During Slice 55 Execution (`7`–`10`)

1. **Defect 7 (Class C2) — Naked `self.connection.try_lock()` flake in `coordinated_wal_checkpoint_stats_for_test`**
   - **RED Reproducer:** `slice50_coordinated_wal_checkpoints::s50_post_drain_restart_escalation_and_busy_timeout_symmetry` failed under parallel load with `writer_busy_timeout_ms == None` (expected `Some(3500)`).
   - **Root Cause:** `src/rust/crates/fathomdb-engine/src/wal_runtime.rs:1283` called a single naked `self.connection.try_lock()` instead of `try_lock_writer_bounded`, racing `fathomdb-physical-cleanup`'s 100 ms background poll.
   - **Fix:** Replaced `self.connection.try_lock().ok()` with `self.try_lock_writer_bounded(Duration::from_millis(25))`.
   - **Regression Verification:** `slice50_coordinated_wal_checkpoints` passed across 2-core concurrency iterations (`7/7` x2).

2. **Defect 8 (Class C1) — Writable `Engine::open()` silently accepted symlink/dir/FIFO at `<db>.rlock`**
   - **RED Reproducer:** `s55_p1_sidecar_symlink_fifo_dir_fail_closed` failed when `Engine::open_with_choice` opened an existing DB with a directory planted at `<db>.rlock`.
   - **Root Cause:** On existing Schema 41 stores, `try_lock_existing_rlock_exclusive` converted non-regular `.rlock` errors to `Err(())` (swallowed as busy reader) and `ensure_rlock_exists` ignored `AlreadyExists`.
   - **Fix:** Included `".rlock"` in `validate_sqlite_sidecars` (`open.rs`) so all open entry points reject non-regular `.rlock` fail-closed before `.lock` initialization or SQLite open.
   - **Regression Test:** `slice55_almost_escape_hunt::s55_p1_sidecar_symlink_fifo_dir_fail_closed` (`PASS`).

3. **Defect 9 (P0, Class C2/C4) — `Engine::open_readonly` torn autocommit read falsely raising `E_CORRUPT_ERASURE_POLICY` (`SQLITE_CORRUPT`) during concurrent writer erasure**
   - **RED Reproducer:** `s55_p5_coordinated_wal_under_pinned_readers_and_leak_caps` caught child `_s55_child_ro_hammer` panicking in `Engine::open_readonly` with `Corruption(SchemaInconsistent, sqlite_extended_code: 11, E_CORRUPT_ERASURE_POLICY)` on a healthy store while the parent writer ran `erase_source`.
   - **Root Cause:** `open_readonly_inner` (`open.rs:3040-3084`), `Engine::physical_erasure_status` (`erasure_queue.rs:774-787`), and `Engine::pending_erasures` (`operator.rs:248-276`) executed multi-statement cross-row/cross-table metadata reads (`physical_erasure::root` vs `state`, `erasure_queue::validate_active`, `validate_dependency_generation_on_open`, `validate_closure_state_on_open`) in SQLite autocommit mode. When a live writer atomically cleared `ROOT_KEY` and set `FTS_KEY.phase = "clean"` between two autocommit `SELECT`s, the reader observed a torn snapshot (`root = Some(redacted)` + `state.phase = "clean"`) and falsely reported `E_CORRUPT_ERASURE_POLICY`.
   - **Fix:** Pinned one `BEGIN DEFERRED` read snapshot (`rusqlite::Transaction::new_unchecked(..., Deferred)`) across all multi-statement validations in `open_readonly_inner`, `physical_erasure_status`, and `pending_erasures`.
   - **Regression Verification:** `slice55_almost_escape_hunt` passed `5` consecutive 2-core `taskset -c 0,1` runs (`3x` standalone + `2x` full 7-target concurrency matrix, `0` failures).

4. **Defect 10 (P1, Class C2) — `canonical_database_path` TOCTOU race during concurrent fresh-DB bootstrap**
   - **RED Reproducer:** `s55_p2_concurrent_fresh_db_bootstrap_vs_ro_openers` under 2-core `taskset -c 0,1` caught `open_readonly` returning `EngineOpenError::Io { message: "database path does not resolve to an accessible file" }` instead of `DatabaseNotFound`/`DatabaseLocked`/clean open.
   - **Root Cause:** `canonical_database_path` (`open.rs:739-755`) treated any `Ok(_)` from `std::fs::symlink_metadata(path)` after a `NotFound` from `path.canonicalize()` as a dangling symlink, even when a concurrent writer had just created a brand-new regular file between the two calls.
   - **Fix:** When `symlink_metadata(path)` returns `Ok(meta)` with `!meta.file_type().is_symlink()`, retry `path.canonicalize()` while still failing closed on actual symlinks.
   - **Regression Verification:** `s55_p2_concurrent_fresh_db_bootstrap_vs_ro_openers` passed across all 5 consecutive 2-core `taskset -c 0,1` runs.

## 2. PASS

| Probe / Gate | Command | Result |
| --- | --- | --- |
| `P55-1`–`P55-5`, `P55-7` (`3x` 2-core soak) | `taskset -c 0,1 cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice55_almost_escape_hunt` (`3x`) | `39 passed` (`13/13` x3, `4` child helpers ignored), `0 failed` (`~3.9s` / run) |
| `P55-6` Live CLI probes | `cargo test --locked --offline -p fathomdb-cli --test operator_cli` | `35 passed`, `0 failed` (`0.71s`) |
| `P55-6` MCP `stores` + `startup_conflicts` | `cargo test --locked --offline -p fathomdb-mcp --tests` | `100% PASS` (`stores` `19/19`, `startup_conflicts` `19/19`, `probe_3b` `2/2`, unit `47/47`) |
| `P55-8` 2-core 7-target concurrency matrix | `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` | `PASS` (`2` iterations, `7` targets, `cpus=0,1`, `116/116` active tests passed) |
| `P55-8` CI, nextest & policy checks | `test_check_low_core_concurrency.sh`, `test_slice73_windows_napi_ci.py`, `test_windows_wal_attribution_ci_job.sh` (`352/352`), `test_nextest_config_selectors.sh` (`242` binaries / `4021` paths), `test_verify_ci_timeout_budget.sh`, `test_ci_proportional_routing.py`, `check-test-target-coverage.py` (`248` targets), `actionlint` | `ALL PASS` (`0` errors) |
| `P55-9` Rust workspace & SDK suites | `cargo test --locked --offline -p fathomdb --tests && -p fathomdb-sdk --tests && -p fathomdb-cli --tests && -p fathomdb-mcp --tests` | `694 passed`, `0 failed` across `102` test binaries (`1` ignored) |
| `P55-9` Binding Rust `--lib` unit suites | `cargo test --locked --offline -p fathomdb-py -p fathomdb-napi --lib` | `111 passed` (`fathomdb-napi` `57`, `fathomdb-py` `54`), `0 failed` |
| `P55-9` Surface, boundary, smoke & doc checks | `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, `check-release-smoke-sdk-compile.sh`, `check-module-boundaries.sh`, `check-public-doc-truth.py` | `ALL PASS` |
| Formatting & strict Clippy | `cargo fmt --all -- --check` + `cargo clippy --locked --offline ... -- -D warnings` | `PASS` (`0` warnings) |
| Process hygiene | `ps` child-process check after all runs | `0` lingering child processes |

## 3. UNAVAILABLE / NOT RUN

- **Owned Python wheel (`pytest`) & TypeScript N-API (`npm test` / `test_native_artifact_runtime_validation.sh`) full integration suites in `s55` worktree:** Not run because `/mnt/data/worktrees/fathomdb-0.8.38-s55` is an isolated offline checkout lacking its own `.venv` and `src/ts/node_modules` (`AGENTS.md` §3 forbids borrowing `/home/coreyt/projects/fathomdb/.venv`). Rust binding `--lib` unit suites (`fathomdb-py` `54/54`, `fathomdb-napi` `57/57`), `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, and `check-release-smoke-sdk-compile.sh` all passed locally.
- **Native Windows (`windows-latest` NTFS) and macOS (`macos-15`/`macos-15-intel`) execution:** Unavailable on this Linux host; portability fixes (`P55-1`) and hosted CI wiring (`ci.yml:2038,2265,2349`, `slice73-windows-napi-modules.json`) are in place for Slice `60` hosted 5-platform CI.
- **External `litestream` CLI binary:** Unavailable on host (`command -v litestream` absent); covered locally by real multi-process bundled-SQLite `BEGIN DEFERRED` WAL-pin child processes (`s55_p4_external_litestream_explicit_pin_retry_reattach`).
- **QEMU/KVM `dm-flakey` VM & CUDA/Jetson hosts:** Out of Slice `55` scope per `find-a-bug-plan.md` §3 (scheduled in Slice `57` / Slice `60`).
