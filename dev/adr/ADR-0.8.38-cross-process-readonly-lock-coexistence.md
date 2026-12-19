---
title: ADR-0.8.38-cross-process-readonly-lock-coexistence
date: 2026-12-18
target_release: 0.8.38
desc: Cross-OS dual-lockfile protocol (<db>.lock exclusive writer + never-unlinked <db>.rlock shared reader / exclusive bootstrap and offline maintenance), mutation-free Engine::open_readonly, EngineError::ReadOnly (7-layer 49 -> 50), RO VACUUM INTO export contract, and MCP SC-10/SC-11 fail-closed telemetry guard.
blast_radius: src/rust/crates/fathomdb-engine/src/{database_lock,open,errors,day2_ops,erasure_maintenance,lib}.rs; src/rust/crates/{fathomdb,fathomdb-sdk,fathomdb-cli,fathomdb-mcp,fathomdb-py,fathomdb-napi}/**; src/python/**; src/ts/**; scripts/governed-surface-pin.json; dev/adr/ADR-0.6.0-database-lock-mechanism-reader-pool-revision.md; dev/interfaces/**
status: accepted
---

# ADR-0.8.38 — Cross-process read-only lock coexistence and `Engine::open_readonly`

**Status:** accepted (HITL Gate 1 rulings `seq-447` and `seq-448`, 2026-12-18; empirical verification in [`spike-a-lock-protocol.md`](../plans/0.8.38/research/spike-a-lock-protocol.md)). Amends [`ADR-0.6.0-database-lock-mechanism-reader-pool-revision.md`](ADR-0.6.0-database-lock-mechanism-reader-pool-revision.md) (`#31`, and historical predecessor [`ADR-0.6.0-database-lock-mechanism.md`](ADR-0.6.0-database-lock-mechanism.md), `#30`) for cross-process read-only coexistence while preserving writer-vs-writer single-owner exclusion and `AC-024b` byte-identity verbatim.

## Context

Prior to `0.8.38`, every `Engine::open` acquired an exclusive whole-file lock on `<db>.lock` (`File::try_lock`), refusing any second process — including read-only diagnostic CLI invocations (`fathomdb doctor safe-export`, `doctor trace`, `doctor dump-*`) and read-only `fathomdb-mcp` servers (`allow_writes: false` / `roots`) — whenever a single writer `Engine` was active.

SQLite WAL mode natively supports one writer plus `N` concurrent cross-process readers through the shared-memory `-shm` wal-index, whereas Unix `flock(2)` is whole-file (`LOCK_EX` conflicts with `LOCK_SH`) and cannot simultaneously represent an exclusive writer and concurrent shared readers on a single file. Furthermore, offline maintenance operations (`migrate`, `recover`, `compact_offline`, `data-plane-integrity`, `complete-erasures`, archive export/import, backup restore, offline `check-integrity`) require deterministic mutual exclusion against **both** active writers and active cross-process read-only readers.

Owner Gate 1 rulings (`seq-447`, `seq-448`) and Spike A (`7/7` functional/adversarial probes + `2-core` hammer + `--release` performance benchmarks on bundled SQLite `3.54.1`) locked the dual-lockfile protocol, mutation-free `open_readonly` architecture, governed API/error delta, and MCP `SC-10`/`SC-11` rules below.

## Decision

### 1. Cross-OS Dual-Lockfile Protocol (`G1-LOCK-PROTOCOL`)

Zero new crates are added; locking uses Rust `1.95` stdlib `File::try_lock()` / `File::try_lock_shared()` (`flock(2)` on Unix, `LockFileEx` on Windows) and `open_regular_file_nofollow` (`O_NOFOLLOW | O_CLOEXEC` on Unix; `FILE_FLAG_OPEN_REPARSE_POINT` on Windows).

1. **Two persistent sidecar lockfiles:**
   - `<db>.lock`: exclusive writer lock (`try_lock()`), retaining ASCII decimal writer PID diagnostics on Unix (best-effort) and existing writer-vs-writer `DatabaseLocked { holder_pid }` behavior (`AC-024a`/`AC-024b`).
   - `<db>.rlock`: 0-byte shared reader / exclusive bootstrap & offline-maintenance lockfile. Read-only openers acquire `try_lock_shared()` on an `O_RDONLY`-compatible handle once created (zero truncation or content writes).
   - **Never unlink `<db>.rlock`:** Neither `open_readonly`, writers, nor offline maintenance operations ever unlink `<db>.rlock` on close or error. Spike A `A4` proved that unlinking `.rlock` creates a split-inode race where an existing reader retains `LOCK_SH` on the unlinked inode while an exclusive opener locks a new inode at the same path. OS kernel lock release on FD close or `SIGKILL` (`137–193 µs` measured in `A5`) is the sole release mechanism.
   - **Windows `.lock` cleanup & allowlists:** Fix the Windows close-before-unlink race in `PendingDatabaseLock::cleanup_inner` (`open.rs`), add `<db>.rlock` to `Engine::backup` (`day2_ops.rs`) collision barriers, and add `<db>.rlock` to the `AC-002` allowed sibling-file list.
2. **Canonical lock ordering (`<db>.lock -> <db>.rlock`):**
   - Every operation requiring both locks acquires `<db>.lock` exclusively first, then `<db>.rlock` exclusively second. No lock upgrade (`LOCK_SH -> LOCK_EX`) is ever performed. Spike A `A2` verified `0` deadlocks and `0` exclusivity violations across 6-process × 40-iteration full-host and `taskset -c 0,1` 2-core hammers.
3. **Fresh-DB bootstrap & live `migrate: true` exclusive `.rlock` guard (Spike A `A3`):**
   - During `Engine::open` (and `open_with_choice_config_create_and_migrate(..., migrate: true)`), whenever `fresh_database || will_migrate` holds, the writer acquires `<db>.rlock` exclusively *before* opening SQLite (canonical order `.lock -> .rlock`), completes `DELETE -> WAL` transition plus schema, policy, profile, and visibility bootstrap, and then releases `<db>.rlock` while retaining `<db>.lock`. Racing `open_readonly` callers fail fast (`DatabaseLocked`) instead of observing partially initialized `user_version = 0` or `journal_mode = delete` state.
4. **Complete offline exclusive exclusion matrix:**
   - Offline exclusive and sidecar-mutating operations acquire **both** `<db>.lock` and `<db>.rlock` exclusively in canonical order, failing cleanly with `DatabaseLocked` (CLI exit `71`) if either a writer or any `open_readonly` reader is active:
     - `migrate`
     - `recover`
     - `compact_offline`
     - `data-plane-integrity`
     - `complete-erasures`
     - writable `export_logical_archive_v2`
     - `import_logical_archive_v2`
     - `restore_migration_backup`
     - offline `check-integrity`
5. **`create_if_missing=false` zero-footprint & symlink/reparse/network-FS safety (Spike A `A5`):**
   - `open_readonly` stats `<db>` *before* opening or creating `<db>.rlock`, failing `DatabaseNotFound` with zero sidecar files created when `<db>` does not exist.
   - Both `.lock` and `.rlock` reject symlinks and Windows reparse points (`O_NOFOLLOW | O_CLOEXEC` -> `ELOOP` on Unix; `FILE_FLAG_OPEN_REPARSE_POINT` on Windows) and prevent grandchild FD inheritance.
   - Network filesystems (NFS, SMB/CIFS, FUSE on Unix via `libc::statfs`; remote drives via `GetDriveTypeW(DRIVE_REMOTE)` and UNC prefixes on Windows) emit a structured `tracing::warn!` on open (local-FS-only contract; never writes probe files, never pollutes CLI `--json` stdout, zero `OpenReport` schema churn).
6. **Read-only directory (`chmod 0555` / non-owner `0755`) `immutable=1` fallback (Spike A `A6`):**
   - Triggered when `<db>.rlock` cannot be opened/created because the parent directory returns `EACCES` or `EROFS` (covering both SQLite `SQLITE_READONLY_DIRECTORY (1544)` when `-wal` is absent and `SQLITE_CANTOPEN (14)` when a `0`-byte `-wal` exists without `-shm`).
   - Strictly gated on **all three** preconditions before opening SQLite with `immutable=1`:
     1. If `<db>.lock` exists, an `O_RDONLY` `try_lock_shared()` probe on `<db>.lock` succeeds uncontended (proving no live writer holds `<db>.lock`).
     2. `<db>-shm` is absent.
     3. `<db>-wal` is absent or has length `0` bytes (never allow `immutable=1` when `wal_len > 0`, which Spike A `A6` proved silently drops uncommitted WAL rows).
   - If any precondition fails, `open_readonly` fails closed (`DatabaseLocked` or `Io`).

### 2. Mutation-Free `open_readonly`, Write Guard & `VACUUM INTO` Export Contract

1. **Read-only primary connection & centralized write guard:**
   - `open_readonly` opens `self.connection` with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX` + `PRAGMA query_only = ON` (or `immutable=1` in the gated RO-dir fallback) alongside `READER_POOL_SIZE` read-only pool connections.
   - `Engine` carries `is_readonly: bool` and enforces a centralized `self.require_writable()?` guard returning `Err(EngineError::ReadOnly)` at the entry of **every** mutating method (`write*`, `actuate`, `transition`, `purge`, `erase*`, `configure_projections`, `ingest*`, `consolidate*`, `recompute_mean`, `compact`, `enable_telemetry`, `record_feedback`, `set_profiling`, `set_slow_threshold_ms`, `begin_erasure_maintenance`, and queue/withdraw mutations) before touching SQLite, with `PRAGMA query_only = ON` acting as defense-in-depth.
2. **Zero boot mutations & zero background writers:**
   - `open_readonly` bypasses `ShmSnapshot::capture/restore`, skips all boot-time writes (`check_embedder_profile`, `projection_generation::bootstrap`, `reproject_*`, `prune_*`, `rederive_*`, `reconcile_*`, `recover_mean_vec_pin`, `run_vector_equivalence_probe` cache writes), spawns zero `ProjectionRuntime` or `PhysicalMaintenance` threads, and runs `erasure_maintenance::validate_policy_before_open` using `read_only_sqlite_uri` + `SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX` + `PRAGMA query_only = ON`.
3. **Live out-of-process `VACUUM INTO` (`doctor safe-export` / `Engine::backup`, Spike A `P4`):**
   - Bundled SQLite `3.54.1` rejects `VACUUM INTO` on a connection with `PRAGMA query_only = ON` (`SQLITE_READONLY (8)`), but succeeds on a `SQLITE_OPEN_READ_ONLY` (`mode=ro`) connection with `PRAGMA query_only = OFF` while OS/SQLite `O_RDONLY` continues refusing any mutation to the source database.
   - `Engine::backup` / `Engine::safe_export` on an `open_readonly` handle executes `VACUUM INTO` via a dedicated `SQLITE_OPEN_READ_ONLY` connection with `PRAGMA query_only = OFF` (or an RAII guard restoring `query_only = ON`), preserving source immutability (`53.33–123.84 ms` measured in `P4`).
4. **Read-only `drain()`, `close()`, and cross-process cache coherence:**
   - `Engine::drain()` on `open_readonly` is a bounded no-op returning `Ok(())` (never failing with `EmbedderRequired`) so shared teardown paths (`fathomdb-mcp/src/registry.rs`) close cleanly.
   - `Engine::close()` on `open_readonly` shuts down `reader_pool`, closes read-only `self.connection`, and releases `.rlock` without touching `.lock` or issuing WAL checkpoints.
   - Long-lived `open_readonly` handles refresh `read_visibility_generation` directly from `_fathomdb_read_visibility_state` on `freeze_read_context` / snapshot checks, refresh `explicit_debt`, and validate `ProjectionGenerationStatusCache` / `StoredHeadCoverage` freshness against SQLite (`PRAGMA data_version` / live DB state) so cross-process writer commits become visible accurately.

### 3. Governed API, 7-Layer Error Taxonomy & MCP `SC-10`/`SC-11` (`G1-API-AND-ERROR`)

1. **Governed constructor & error surface (Slice `30`):**
   - Expose explicit `Engine::open_readonly` / `openReadonly` across Rust, Rust SDK (`fathomdb-sdk`), Python (`fathomdb`), and TypeScript (`fathomdb`), advancing `scripts/governed-surface-pin.json` (`63 -> 64` governed operations, `105 -> 107` allowlist entries) together with `Engine::is_readonly()`.
   - Add `EngineError::ReadOnly` / `ErrorKind::ReadOnly` across all 7 error layers (`49 -> 50` shared error classes per `dev/design/cross-cutting-change-checklist.md` §2.3), explicitly mapped in `fathomdb-mcp/src/error.rs` (never `Internal`).
2. **CLI read-only routing (Slice `30`):**
   - Route `fathomdb doctor safe-export` and read-only `doctor` diagnostic verbs (`verify-embedder`, `trace`, `dump-*`, `orphan-provenance`, `migration-history`) through `open_readonly`, while keeping offline exclusive verbs (`compact`, `migrate`, `recover`, `data-plane-integrity`, `complete-erasures`, offline `check-integrity`) on dual exclusive `.lock -> .rlock` (exit `71` when contended).
3. **MCP `SC-10` & `SC-11` fail-closed rules (Slice `30`):**
   - `SC-10`: `validate_hosted_policy` rejects registering an `open_readonly` `Engine` with `HostedStorePolicy { allow_writes: true, .. }`.
   - `SC-11`: Both `Config::validate()` and `register_hosted_with_policy` fail closed whenever `telemetry_dir.is_some()` and **any** configured (`allow_writes: false`), auto-discovered (`roots`), or hosted store is read-only — preventing unregistered telemetry sinks from bypassing GDPR erasure guarantees.

## Consequences

- **Measured overhead (Spike A `--release`):** `.rlock` + `statfs` adds `~5.35 µs` p50; `open_readonly` opens `21.35×` faster (with 8-conn pool) to `74.51×` faster (1-conn CLI) than full `Engine::open`; `0` `SQLITE_BUSY` or lock errors across `N in {0, 1, 4, 8}` concurrent RO child processes on both 24-core and 2-core constrained runs.
- **Schema stability:** `SCHEMA_VERSION = 41` remains unchanged (`G1-SCHEMA-AND-CATALOG`, `seq-447`); zero DDL or migration is required.
- **Cross-OS verification obligation:** Linux, macOS (`flock`), and Windows (`LockFileEx`, reparse points, `PendingDatabaseLock` cleanup) lock-matrix tests are mandatory CI gates in Slice `20` and Slice `30`.
