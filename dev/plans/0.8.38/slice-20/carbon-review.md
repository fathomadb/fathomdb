---
title: Gemini Carbon (Medium) Holistic Adversarial Review — FathomDB 0.8.38 (Prework, Slice 10, Slice 20)
status: COMPLETE
target_release: 0.8.38
date: 2026-12-18
---

# Gemini Carbon (Medium) Holistic Adversarial Review (`d2b4a6f92..2448e86a9`)

- **Reviewer:** Independent read-only `gemini-4-carbon-medium` (`carbon-reviewer`)
- **Reviewed range:** `d2b4a6f92..fc399af23` (Round 1) -> `60e569230..6347fc501` (`FIX-1`) -> `6347fc501..73cd44132` (`FIX-2`), landed on `dev/0.8.38` at `2448e86a9`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `3` P2, `2` Nits)
- **`FIX-1` Verdict:** `REQUEST_CHANGES` (`0` P0, `1` P1 `P1-A`, `1` P2 `P2-B`, `0` Nit — all Round 1 items verified clean)
- **`FIX-2` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)

## Findings Remediated in Tight Hardening Pass (`2448e86a9`)

1. **`P1-1` (`operator.rs` `Engine::safe_export`):** Unify `Engine::safe_export` onto `Engine::backup`'s hardened collision/symlink/staging barrier (reject existing/0-byte/symlink `out` and `manifest`, reject collisions against `[live_db, -wal, -shm, -journal, .lock, .rlock]`, stage `VACUUM INTO` into `.part.<hex>`, verify regular file + SHA-256 + `PRAGMA integrity_check`, promote via `promote_file_no_clobber`; removed clobbering `atomic_write_file`).
2. **`P1-2` (`open.rs` `open_readonly_inner`):** Restore pure read-only `projection_generation::current_generation(&connection)` (`OpenStage::ProjectionGeneration` / `E_CORRUPT_PROJECTION_GENERATION`) and mutation-free `run_vector_equivalence_probe_readonly` (when `runtime_embedder.is_some()`, zero writes to `_fathomdb_embed_probe` or `_fathomdb_open_state`).
3. **`P1-3` & `Nit-1` (`open.rs` `read_schema_version_without_shm_restore` & `read_committed_wal_user_version`):** When `!has_no_shm_and_empty_wal(path)`, read `main.sqlite`'s 100-byte header directly via `open_regular_file_nofollow(path, false, false)` (magic + big-endian `user_version` at bytes `60..64`) instead of opening `main.sqlite?immutable=1` and scanning `sqlite_schema` ignoring `-wal`; switch `read_committed_wal_user_version` from `File::open` to `open_regular_file_nofollow`.
4. **`P2-1` (`migration_runner.rs` `read_migration_history`):** Acquire `acquire_rlock_shared(&canonical_db)` (mapping `DatabaseLocked -> MigrateErrorCode::LockHeld`), using `mode=ro` under `Shared(_rlock)` and `immutable=1` strictly under Spike A `A6` preconditions.
5. **`P2-2` (`durability_open_path.rs` & `.github/workflows/ci.yml`):** Add failed-`open_readonly` `.rlock` release + zero FD/thread residue assertions and wire `--test durability_open_path` alongside `--test slice20_open_readonly_locking` on Windows (`windows-wal-attribution`) and macOS (`native-artifact-runtime-validation`).
6. **`P1-A` & `P2-B` (`open.rs` `PendingDatabaseLock` & `acquire_pending_lock_inner`, caught in `FIX-1`):** Execute `lock_file.try_lock()` strictly before constructing `PendingDatabaseLock` (sole constructor site at `acquire_pending_lock_inner`), verify post-`try_lock()` live directory-entry identity on Unix `(dev, ino)` and Windows `GetFileInformationByHandle` (`nNumberOfLinks > 0` + volume/file index) in a bounded 8-attempt retry loop, and omit pre-`CloseHandle` `file.unlock()` on Windows after `FILE_DISPOSITION_FLAG_POSIX_SEMANTICS` so `NtClose` commits unlink and releases lock atomically.
7. **`Nit-2` (`release-state-0.8.38.json`, `plan.md`, `60e569230`):** Refreshed stale pre-Slice-10 prose.

## Carried into Slice `30`–`60` Lookahead

- **`P2-3` (Slice `30`):** Separate query-embedder usability (`usable_embedder` for MCP hybrid search) from background projection-worker liveness on `open_readonly` handles in `dev/interfaces/contracts/projections.md` and `fathomdb-mcp`.
- **Slice `30` (`SC-11` vs. `MR-024.4`):** Amend `MR-024.4` and migrate 10 MCP test files (`readonly.rs`, `feedback.rs`, etc.) that currently pair `telemetry_dir` with `allow_writes: false`; keep CLI `doctor check-integrity` documented as exclusive offline (`open_for_recovery`, exit `71`).
- **Slice `40` (`ExternalLitestream`):** Reject `ExternalLitestream` + `None`/`Autonomous` on fresh DBs inside `ResolvedRuntimeConfiguration::resolve` before touching disk; reject persisted `Autonomous` even when `requested == None`; update `CLASSIFIED_CALL` in `slice65_managed_connection_owners.py` when adding `wal_replication_mode` to `open_runtime_connection`.
- **Slice `50` (Post-`drain()` checkpoints):** Ensure post-`drain()` checkpoint runs on the early-return `EmbedderChoice::None && pending_count == 0` branch in `runtime_lifecycle.rs` without polluting erasure-only `wal_attribution` counters.
- **Slice `60` (Security gate):** Resolve shipped `url 2.5.8` (`RUSTSEC-2026-0592`), owner ruling on uncompiled-feature `rmcp 3.5.1` advisories, and `if: always()` on `Run cargo audit` in `security-audit.yml`.
