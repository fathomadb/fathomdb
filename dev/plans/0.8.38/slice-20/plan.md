---
title: FathomDB 0.8.38 Slice 20 — Cross-Process Engine::open_readonly & Dual-Lockfile Core Plan
status: DRAFT
target_release: 0.8.38
date: 2026-12-18
---

# Slice 20 Plan — `OPEN-READONLY-CORE`

**Profile:** `Full` (governed by [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`plan.md`](../plan.md), locked Gate 1 rulings [`seq-447`, `seq-448`](../prework/gate-1-rulings.md), and [`spike-a-lock-protocol.md`](../research/spike-a-lock-protocol.md)).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s20` (branch `feat/0.8.38-s20` cut from `dev/0.8.38`).
**Sole State Writer:** Coordinator owns `release-state-0.8.38.json`, `STATUS-0.8.38.md`, and `steward-ledger.jsonl`; Slice `20` worker never edits those files.

## 1. Scoped Requirements & Acceptance Criteria

1. **`S20-AC-1` (Cross-OS Dual-Lockfile Protocol, Non-Clobbering `-shm` & Complete Offline Exclusion Matrix):**
   - Implement the dual-lockfile protocol with **zero new external crates in `Cargo.lock`** (`Rust 1.95` stdlib `File::try_lock()` / `File::try_lock_shared()`, `open_regular_file_nofollow` with `O_NOFOLLOW | O_CLOEXEC` on Unix and `FILE_FLAG_OPEN_REPARSE_POINT` + `FILE_ATTRIBUTE_REPARSE_POINT` check on Windows):
     - `<db>.lock`: exclusive writer lock retaining ASCII decimal writer PID diagnostics on Unix (best-effort) and writer-vs-writer `EngineOpenError::DatabaseLocked { holder_pid }` behavior (`AC-024a`/`AC-024b`).
     - `<db>.rlock`: 0-byte persistent shared reader / exclusive bootstrap & offline-maintenance lockfile. Read-only openers acquire `try_lock_shared()` on an `O_RDONLY`-compatible handle once created (zero truncation or writes).
     - **Never unlink `<db>.rlock`:** Neither writers, `open_readonly` readers, nor offline maintenance operations ever unlink `<db>.rlock` on close or error (eliminating Spike A `A4` split-inode races).
     - **Windows `.lock` cleanup safety (`PendingDatabaseLock::cleanup_inner`):** On Windows when `create_new == true`, open `<db>.lock` with `DELETE` (`0x0001_0000`) access via `OpenOptionsExt::access_mode` (`GENERIC_READ | GENERIC_WRITE | DELETE`). In `cleanup_inner`, unlink *while still holding the exclusive lock* using `SetFileInformationByHandle(FileDispositionInfoEx)` with `FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS` (enabling `Win32_Foundation` feature on already-locked `windows-sys 0.61.2` if needed for handle/status constants), falling back to `std::fs::remove_file`-while-locked if POSIX-delete is unsupported by the underlying FS, and handling transient `PermissionDenied` delete-pending on `create_new` cleanly. Preserve `!lock_path(&path).exists()` when `create_if_missing = false` fails (`ep07_deleted_under_admission_lock_returns_database_not_found_without_artifacts`) and `tests/compatibility.rs`.
     - **Shared `ExclusiveMaintenanceLock` guard (canonical order `<db>.lock -> <db>.rlock`):** Factor a single type enforcing canonical lock ordering (`<db>.lock` exclusive first, `<db>.rlock` exclusive second; zero lock upgrades `LOCK_SH -> LOCK_EX`; never unlinking `.rlock`) and wire it into **every** offline exclusive / sidecar-mutating call site:
       1. `migration_runner.rs`: `run_migration_chain_with_policy_and_verifier` (`migrate_to_current` / `37_to_38` / `38_to_39`) and migration test helpers.
       2. `migration_runner.rs`: `restore_migration_backup`.
       3. `migration_runner.rs`: `plan_migration_chain` (previously acquired `.lock` only and ran `ShmSnapshot::restore()`!).
       4. `operator/data_plane.rs`: `open_recovery_connection` (shared by both `recover_truncate_wal` and `recover_complete_erasures`).
       5. `open.rs`: `open_for_operator_recovery` (backing `open_for_recovery`, offline `doctor check-integrity`, and `recover --rebuild-vectors` / `--rebuild-projections`).
       6. `day2_ops.rs`: `compact_offline`.
       7. `operator/data_plane.rs`: `inspect_data_plane_integrity` for **both** `request.unbounded == true` AND `request.unbounded == false` (eliminating the raw `.lock`-only `try_lock()` bypass).
       8. `logical_export_v2.rs`: `acquire_export_lock` writable arms (eliminating the unlocked `std::fs::remove_file(&lock_file_path)` race!) and aligning `ReadOnlyShared` RO-dir fallback with Spike A `A6` (`!shm && wal_len == 0`).
       9. `logical_export_v2.rs`: `import_logical_archive_v2`.
   - **Fresh-DB bootstrap & live `migrate: true` continuous `.rlock` guard + non-clobbering `-shm` (`P0-1`, Spike A `A3`):**
     - Compute `fresh_database` *before* `admit_current_database_with_create` / SQLite open.
     - Whenever `fresh_database || will_migrate` holds (including `Engine::open_with_choice_config_create_and_migrate(..., migrate: true)` across BOTH `run_sdk_opt_in_migration_locked` AND `open_with_choice_config_and_create_pre_locked`, threading the held `.rlock` guard through `DatabaseOpenPlan` with **zero unlock/relock gap**, and updating direct `Engine::open_locked` callers), hold `<db>.rlock` exclusively until `DELETE -> WAL` transition + schema + policy + profile + visibility bootstrap complete, then release `<db>.rlock` while retaining `<db>.lock`.
     - **CRITICAL (`P0-1`):** On non-fresh, non-migrating writer `Engine::open` (where `.rlock` is **not** held exclusively because live `open_readonly` readers are permitted), **never run `ShmSnapshot::capture()` / `ShmSnapshot::restore()`** (`set_len(0)` / `remove_file()` on `<db>-shm`). Harden `read_effective_schema_version` and `erasure_maintenance::validate_policy_before_open` to open via `read_only_sqlite_uri` (or `immutable_uri` when safe) + `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX` + `PRAGMA query_only = ON` without ever truncating or unlinking `<db>-shm` underneath active readers!
   - **Collision barriers & `AC-002` allowlist:** Add `<db>.rlock` to `Engine::backup` (`day2_ops.rs`) `live_paths` collision barrier and `ac_002_db_parent_allowlist` (`tests/lifecycle_observability.rs`).
   - **`create_if_missing=false` zero footprint & `0555` RO-dir `immutable=1` fallback (Spike A `A5`/`A6`):**
     - `open_readonly` stats `<db>` *before* opening or creating `<db>.rlock`, failing `DatabaseNotFound` with zero sidecar files created when `<db>` is absent.
     - Trigger RO-dir `immutable=1` fallback when opening/creating `<db>.rlock` returns `EACCES` or `EROFS` (covering both SQLite `SQLITE_READONLY_DIRECTORY (1544)` and `0`-byte `-wal` `SQLITE_CANTOPEN (14)`), strictly gated on **all three** preconditions:
       1. If `<db>.lock` exists, an `O_RDONLY` `try_lock_shared()` probe on `<db>.lock` succeeds uncontended.
       2. `<db>-shm` is absent.
       3. `<db>-wal` is absent or has length `0` bytes (never allow `immutable=1` when `wal_len > 0`).
     - Fail closed (`DatabaseLocked` / `Io`) if any precondition fails.
   - **Network-FS detection (`tracing::warn!`):** Add direct dependency `tracing = "0.1"` to `fathomdb-engine/Cargo.toml` (already locked in both root `Cargo.lock` and `experiments/sdk_drivers/rust/Cargo.lock` -> **zero new crates added to either lockfile**; refresh both lockfiles offline so `--locked` checks stay green!). Detect remote/network filesystems on open (Unix `libc::statfs` for NFS/SMB/CIFS/FUSE on Linux and `f_fstypename` on macOS; Windows `GetDriveTypeW(DRIVE_REMOTE)` + UNC prefix) and emit a structured `tracing::warn!` without writing probe files or polluting CLI `--json` stdout. Scope `fathomdb-engine/Cargo.toml` dev-dep `libc = "0.2"` cleanly under `[target.'cfg(unix)'.dev-dependencies]`.
2. **`S20-AC-2` (Dedicated Mutation-Free `Engine::open_readonly` Core, Managed RO Connections, Write Guard & RO `VACUUM INTO`):**
   - Implement a **dedicated** `Engine::open_readonly_inner` path (sharing only pure read-only validators like `canonical_database_path`, `probe_database_header`, `probe_open_integrity`, `probe_wal_sidecar`, `reject_legacy_shape`, `validate_dependency_generation_on_open`, `frozen_read::validate_on_open`, `dependency_closure::validate_closure_state_on_open`, `physical_erasure::validate_state`, and `erasure_maintenance::read_policy` — never threading mutable boot logic from `open_with_migrations`) and expose `Engine::open_readonly` (plus internal config/choice helpers for Slice `30`) and `Engine::is_readonly(&self) -> bool` on `fathomdb_engine::Engine` (not yet on `fathomdb` facade or `governed-surface-pin.json` — Slice `30` owns governed surface wiring).
   - Bypass `ShmSnapshot::capture/restore`, skip ALL boot-time SQLite writes, enforce `CurrentOnly` (`SCHEMA_VERSION = 41`) schema admission, and spawn **zero** `ProjectionRuntime` (via a zero-thread `ProjectionRuntime::readonly_inert()` constructor) and **zero** `PhysicalMaintenance` worker threads.
   - Add an audited read-only managed-connection helper (`open_managed_readonly_connection` in `connection_runtime.rs`, keeping `open_managed_connection` untouched so `scripts/tests/slice65_managed_connection_owners.py` literal check stays intact!) that opens via `read_only_sqlite_uri` or `immutable_uri` with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX` + `PRAGMA query_only = ON` and registers in `ManagedConnectionRegistry` under `#[cfg(any(test, feature = "test-hooks"))]`. Update `scripts/tests/slice65_managed_connection_owners.py` (`EXPECTED_RAW_OPENS` / `EXPECTED_CALLS`) in lockstep for both `open_managed_readonly_connection` and hardened `erasure_maintenance::validate_policy_before_open`.
   - Open primary `self.connection` and all `READER_POOL_SIZE` `ReaderWorkerPool` connections via `open_managed_readonly_connection` (propagating `immutable=1` into `ReaderWorkerPool` when opened via gated RO-dir fallback). Reuse `Engine::lock: Mutex<Option<File>>` to hold the acquired `.rlock` handle (`None` in gated `immutable=1` RO-dir mode) and register every new `struct Engine` field (e.g. `is_readonly`) in `dev/tools/module-boundary-policy.txt`.
   - Enforce centralized `self.require_writable()?` returning `Err(EngineError::ReadOnly)` at the entry of **every** mutating `Engine` method before touching SQLite, explicitly including: `write*`, `actuate`, `transition`, `purge`, `erase*`, `excise_source`, `excise_collection_record`, `configure_projections`, `ingest*`, `consolidate*`, `recompute_mean`, `compact`, `truncate_wal`, `rebuild_projections`, `rebuild_vectors`, `register_source_dependency`, `enable_telemetry`, `record_feedback`, `set_profiling`, `set_slow_threshold_ms`, `begin_erasure_maintenance`, `queue_physical_erasure`, and queue/withdraw/reattach/complete mutations, with `PRAGMA query_only = ON` as defense-in-depth.
   - Unify `Engine::safe_export` (`operator.rs`) onto `reader_pool.vacuum_into` (reusing existing `QueryOnlyRestoreGuard` toggling `query_only = OFF` during `VACUUM INTO` and restoring `ON` on drop, per Spike A `P4`) so **both** `Engine::backup` and `Engine::safe_export` succeed on `open_readonly` handles (both `mode=ro` with live concurrent writer and gated `0555` `immutable=1` -> writable output dir).
   - Define `Engine::drain` on `open_readonly` as a bounded no-op returning `Ok(())` after `ensure_open()?` (never failing with `EmbedderRequired`), and `Engine::close` as shutting down `reader_pool`, dropping read-only `self.connection`, and releasing `.rlock` without touching `.lock` or issuing WAL checkpoints.
3. **`S20-AC-3` (Cross-Process Cache Coherence on `open_readonly`):**
   - Fix the `ProjectionGenerationStatusCache::observe_reader_startup` stale-read hole (`P1-5`): on `open_readonly` handles, skip `observe_reader_startup` seeding from `Primary` (have each reader worker invoke `observe_connection` / Case B directly against SQLite `PRAGMA main.data_version` and live state) so non-visibility-triggered commits from an external writer (e.g. `_fathomdb_projection_terminal` or `operational_mutations`) never produce stale status entries.
   - Verify and regression-test cross-process visibility for `freeze_read_context` / `_fathomdb_read_visibility_state`, `stored_head_coverage`, `mutation_projection_status_cache`, `pending_erasures`, and `status()` after external writer commits.
4. **`S20-AC-4` (`EngineError::ReadOnly` 7-Layer Taxonomy Parity `49 -> 50`, Compile-Clean Workspace):**
   - Add `EngineError::ReadOnly` (owner-ruled `seq-447` `G1-API-AND-ERROR`) cleanly across all 7 error layers and contract docs with **zero catch-all fallbacks**:
     - `fathomdb-engine/src/errors.rs` (`EngineError::ReadOnly`, `Display`, `stable_code()` returning `"ReadOnlyError"`).
     - `fathomdb-sdk/src/error.rs` (`ErrorKind::ReadOnly` + explicit `engine_kind` arm before `_ => ErrorKind::Engine`) + `fathomdb-sdk/tests/surface.rs` (`SHARED_ERROR_CLASSES` `49 -> 50` + test proving `ErrorKind::ReadOnly`, never `ErrorKind::Engine`).
     - `fathomdb-py/src/{errors,lib}.rs` + `src/python/fathomdb/{errors.py,__init__.py,_fathomdb.pyi}` + `src/python/tests/{python_surface_additions.json,test_errors.py,test_native_stub_surface.py,test_slice130_package_boundary.py}` (including `fathomdb.ReadOnlyError` & `fathomdb.errors.ReadOnlyError` entries and stub delta / `native_stub_sha256` updates).
     - `fathomdb-napi/src/errors.rs` (`CODE_READ_ONLY = "FDB_READ_ONLY"`) + `src/ts/src/errors.ts` + `src/ts/tests/errors.test.ts` (`ReadOnlyError`; `src/ts/src/index.ts` already re-exports `* from "./errors.js"`).
     - `fathomdb-cli/src/cli/output.rs` (`engine_error_code` returning `"ReadOnlyError"`) + `fathomdb-cli/src/lib.rs` (`engine_error_to_outcome` explicit arm before `_ => CliOutcome::Unrecoverable`, with unit test).
     - `fathomdb-mcp/src/error.rs` (explicit `ErrorKind::ReadOnly` arm before `_ => Self::internal()`, with unit test proving non-`Internal` mapping).
     - `dev/interfaces/contracts/errors.md` updated in the same slice (`AGENTS.md` §1).
   - Keep `scripts/governed-surface-pin.json` unchanged in Slice `20` (confirm `check-sdk-surface-parity.py` & `check-governed-surface-pin.sh` pass cleanly).
5. **`S20-AC-5` (TDD Multi-Process Lock Matrix, Cross-OS CI Wiring & 2-Core Stress — `P5-01`, `P5-02`, `P7-03`):**
   - Add real multi-process Rust integration test target `src/rust/crates/fathomdb-engine/tests/slice20_open_readonly_locking.rs` declared in `fathomdb-engine/Cargo.toml` with **`required-features = ["operator"]`** (NOT `test-hooks`, so `windows-wal-attribution` compiles `fathomdb-engine --features operator` once with zero extra build time!) using real OS child processes (`std::process::Command::new(std::env::current_exe())`) covering:
     - 1 writer + `N` concurrent `open_readonly` child processes observing live WAL commits; 2nd writer refused `<= 1s` with `DatabaseLocked { holder_pid }`.
     - Live `open_readonly` child holding `-shm` while a writer calls `Engine::open` on both matching-schema and mismatched-schema DBs (`P0-1` regression: zero `-shm` truncation/unlink!).
     - All `9` offline exclusive ops (`migrate`, `restore_migration_backup`, `plan_migration_chain`, `recover_truncate_wal`, `recover_complete_erasures`, `open_for_recovery`/offline `check-integrity`, `compact_offline`, `inspect_data_plane_integrity` bounded & unbounded, writable `export_logical_archive_v2`, `import_logical_archive_v2`) refused with `DatabaseLocked` under active writer OR active `open_readonly` reader; multi-process contention hammer with `0` deadlocks and `0` exclusivity violations.
     - Fresh-DB bootstrap & `migrate: true` race protection (racing `open_readonly` never observes `user_version = 0` or `journal_mode = delete`).
     - `AC-024b` SHA-256 byte-identity across `[main, -wal, -shm]` on refused writable opens, refused `open_readonly` opens, and admitted `0555` RO-dir `immutable=1` opens, plus `main` / existing `-wal` immutability on admitted `mode=ro` in writable dirs.
     - Exhaustive `require_writable()` test covering every listed mutating `Engine` method on an `open_readonly` handle (`Err(EngineError::ReadOnly)`), plus `drain() == Ok(())`, `backup()` under BOTH `mode=ro` + live writer AND `0555` `immutable=1` -> writable output dir, and `safe_export()` under `open_readonly`.
     - RO-dir (`chmod 0555` on Unix): clean DB (`Ok`), `0`-byte `-wal` without `-shm` (`Ok`), non-empty `-wal` (fail closed), active writer holding `.lock` (fail closed `DatabaseLocked`).
     - `create_if_missing = false` zero-footprint (`0` files created on missing DB), `O_NOFOLLOW`/reparse-point symlink refusal on `.lock` and `.rlock`, `SIGKILL` crash recovery, and cross-process cache coherence (`freeze_read_context`, `ProjectionGenerationStatusCache` after external non-visibility commit, `StoredHeadCoverage`, `status()`).
   - In `src/rust/crates/fathomdb-engine/tests/durability_open_path.rs`, rewrite the sibling lock-release probe (`assert_lock_released_and_no_engine_residue` / `_lock_acquire_probe_entry`) to use portable stdlib `File::try_lock()` so lock-release verification runs on Linux, macOS, and Windows, while keeping Linux-only `/proc/self/fd` & `/proc/self/task` assertions behind `#[cfg(target_os = "linux")]` (`P1-4`).
   - Wire `slice20_open_readonly_locking` into:
     - `.github/workflows/ci.yml`: run `cargo test --locked -p fathomdb-engine --features operator --test slice20_open_readonly_locking` inside `windows-wal-attribution` (reusing its single `--features operator` build, preserving all existing stdout/erasure assertions per `P7-04`) and add a targeted macOS/Windows `cargo test` step in `native-artifact-runtime-validation` (passing `actionlint`, `test_windows_wal_attribution_ci_job.sh`, `test_native_artifact_runtime_validation.sh`, and `test_ci_proportional_routing.py`).
     - `scripts/check-low-core-concurrency.sh` default targets (`taskset -c 0,1` 2-core stress).
     - `.config/nextest.toml` (`serial-contended` override for `binary(slice20_open_readonly_locking)`).

## 2. Blast Radius & Explicit Non-Goals

- **Rust crates:** `fathomdb-engine` (`Cargo.toml` adding already-locked `tracing = "0.1"` + scoped unix dev-dep `libc` + `windows-sys` `Win32_Foundation` if needed, `open.rs`, `connection_runtime.rs`, `reader_pool.rs`, `projection_runtime.rs`, `projection_generation.rs`, `erasure_maintenance.rs`, `day2_ops.rs`, `operator.rs`, `operator/data_plane.rs`, `migration_runner.rs`, `logical_export_v2.rs`, `runtime_lifecycle.rs`, `errors.rs`, `lib.rs`, mutating method guards), plus 7-layer `ReadOnly` error leaf wiring in `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-cli`, `fathomdb-mcp`; lockfile edge sync in `Cargo.lock` and `experiments/sdk_drivers/rust/Cargo.lock`.
- **Bindings & contracts:** `src/python/fathomdb/{errors.py,__init__.py,_fathomdb.pyi}`, `src/python/tests/{python_surface_additions.json,test_errors.py,test_native_stub_surface.py,test_slice130_package_boundary.py}`, `src/ts/src/errors.ts`, `src/ts/tests/errors.test.ts`, `dev/interfaces/contracts/errors.md`.
- **Policy / CI / Concurrency gates:** `dev/tools/module-boundary-policy.txt`, `scripts/tests/slice65_managed_connection_owners.py`, `.github/workflows/ci.yml`, `scripts/check-low-core-concurrency.sh`, `.config/nextest.toml`.
- **Explicit Non-Goals (deferred to Slices `30`–`60`):**
  - Do NOT expose `open_readonly` / `openReadonly` on `fathomdb` facade, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi`, CLI `doctor`, or `fathomdb-mcp` yet (Slice `30`).
  - Do NOT edit `scripts/governed-surface-pin.json` (Slices `30`/`40`).
  - Do NOT add `WalReplicationMode` or post-`drain()` WAL checkpoints yet (Slices `40`/`50`).
  - Do NOT bump version `0.8.37 -> 0.8.38` or edit public `docs/` version pins (Slice `60`).
  - Zero retrieval, ranking, embedder, reranker, or CUDA `13.0` scope (`seq-445`).

## 3. Verification Gate (Slice 20)

- TDD RED -> GREEN on `cargo test --locked --offline -p fathomdb-engine --features operator --test slice20_open_readonly_locking`
- `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test durability_open_path`
- `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test lifecycle_observability`
- `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test compatibility`
- `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice40_day2_ops`
- `cargo test --locked --offline -p fathomdb-sdk --test surface`
- `cargo test --locked --offline -p fathomdb-cli --lib` & `cargo test --locked --offline -p fathomdb-mcp --lib error`
- `cargo metadata --manifest-path experiments/sdk_drivers/rust/Cargo.toml --locked --offline --no-deps`
- `bash scripts/check-low-core-concurrency.sh --iterations 2 --target slice20_open_readonly_locking`
- `bash scripts/tests/test_check_low_core_concurrency.sh`
- `bash scripts/tests/test_nextest_config_selectors.sh`
- `bash scripts/tests/test_windows_wal_attribution_ci_job.sh` (includes `slice65_managed_connection_owners.py`)
- `bash scripts/tests/test_native_artifact_runtime_validation.sh`
- `python3 scripts/tests/test_ci_proportional_routing.py` & `python3 scripts/check-test-target-coverage.py`
- `python3 scripts/check-sdk-surface-parity.py` & `bash scripts/check-governed-surface-pin.sh`
- `python3 scripts/check-dependency-policy.py`
- `bash scripts/agent-lint.sh`
- `bash scripts/agent-typecheck.sh`
- Python & TS error-taxonomy tests (`test_errors.py`, `test_native_stub_surface.py`, `test_slice130_package_boundary.py`, `errors.test.ts` if TS installed)
