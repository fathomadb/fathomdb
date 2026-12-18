---
title: Gate 1 Independent Adversarial Plan & Design Review — FathomDB 0.8.38
status: COMPLETE
target_release: 0.8.38
date: 2026-12-17
---

# Gate 1 Independent Adversarial Plan & Design Review (`0.8.38`)

- **Reviewer:** Independent read-only `pro` adversarial reviewer (`e58c3103-d131-42b0-befd-7c3687b2d8ea`)
- **Worktree / Branch:** `/mnt/data/worktrees/fathomdb-0.8.38` on `dev/0.8.38`
- **Baseline Commit:** `d2b4a6f9278dff87dff26b3de4a806c85bf7b91e` (`seq-445` / `seq-446`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`3` P0, `3` P1, `3` P2)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `2` non-blocking nits carried into Slices `10`/`20`/`30`)

## Resolved Findings (`Round 1` -> `FIX-1`)

1. **`P0-1` (`open_readonly` primary `self.connection`, `drain()`, cross-process cache coherence):** Adopted read-only `self.connection` (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX`, `PRAGMA query_only = ON`) alongside `READER_POOL_SIZE` read-only pool connections, centralized `require_writable()?` (`EngineError::ReadOnly`), bounded no-op `drain()`, clean RO `close()`, and SQLite-backed cross-process refresh for `read_visibility_generation`, `explicit_debt`, and `ProjectionGenerationStatusCache` / `StoredHeadCoverage`.
2. **`P0-2` (Dual-lockfile bootstrap/`migrate: true`, never-unlink `.rlock`, complete exclusion matrix, RO-dir `immutable=1` gate, `backup` & `AC-002`):** Writer acquires `<db>.rlock` exclusively on `fresh_database || will_migrate` (including `migrate: true`); expanded exclusive `<db>.lock` -> `<db>.rlock` matrix to include writable `export_logical_archive_v2`, `import_logical_archive_v2`, `restore_migration_backup`, and offline `check-integrity`; `open_readonly` stats `<db>` before touching `.rlock` and never unlinks `.rlock`; RO-dir `immutable=1` gated on read-only `.lock` `try_lock_shared()` + `!shm && !wal`; `.rlock` added to `day2_ops.rs` collision checks and `AC-002` allowlist; Windows `.lock` close-before-unlink fix (`open.rs:553-561`) scheduled in Slice `20`.
3. **`P0-3` (`ExternalLitestream` projection workers, `None`/`Autonomous` refusal, `NO_CKPT_ON_CLOSE`, `compact`/`backup` GDPR semantics):** Thread `wal_autocheckpoint = 0` to both writer and `open_runtime_connection` (`connection_runtime.rs:205-231`); fail closed on `None` or `Autonomous` for fresh and existing DBs; set `DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = true` on writer + projection connections under `ExternalLitestream`; specify `Engine::compact` as `PASSIVE`-only and document `Queued`-erasure visibility in `Engine::backup`.
4. **`P1-1` (`SC-10`/`SC-11` & governed surface deltas):** Enumerated both Slice `30` (`open_readonly` `63 -> 64` ops / `105 -> 107` allowlist, `ErrorKind::ReadOnly` `49 -> 50` 7-layer + `fathomdb-mcp/src/error.rs`) and Slice `40` (`WalReplicationMode` parity); added `SC-10` hosted-RO check and unambiguous global `SC-11` rule (`telemetry_dir` forbidden whenever any configured/roots/hosted store is read-only).
5. **`P1-2` (Slice `50` checkpoint triggers, deadline budget & `wal_attribution`):** Locked exact triggers (end of `Engine::drain()` guarded by remaining `timeout_ms > 0` + outer-loop post-batch `PASSIVE` in `ingest_with_extractor` / `consolidate_with_provider`, never inside `Engine::write()`) with symmetric `busy_timeout` restore and `wal_attribution` / `windows-wal-attribution` protection.
6. **`P1-3` & `P2-1..3`:** Consolidated `Slice 60` + post-tag closeout (including `RELEASE_SCHEMAS` in `scripts/check-public-doc-truth.py:64` and skipping `S2-P1` primary-checkout untracked files per `TC-RUBRIC-5`); moved `check-low-core-concurrency.sh`/`nextest.toml` into Slices `20`/`30`/`50` and macOS/Windows `Engine::backup` CI into Slice `40`; scheduled `errors.rs:851` recovery anchor update before archiving `recovery-0.8.25.md` in Slice `10`; set network-FS warning channel to `tracing::warn!`; included `doctor migration-history` and `check-integrity` clarification in Slice `30`.

## Non-Blocking Nits (Carried into Slices `10`/`20`/`30`)

1. Clarify `0`-byte `-wal` without `-shm` under uncontended `.lock` in RO-dir `immutable=1` fallback (matching `logical_export_v2.rs:1931-1975`).
2. Confirm `is_readonly` / `isReadonly` placement (`*_NON_COMMAND` in `check-sdk-surface-parity.py` vs governed allowlist `107 -> 109`) during Slice `30` design lock.
