---
title: FathomDB 0.8.38 HITL Gate 1 Rulings & Technical Spike Mandates
status: ACTIVE
target_release: 0.8.38
date: 2026-12-18
---

# FathomDB `0.8.38` HITL Gate 1 Rulings (`seq-447`)

Recorded on `2026-12-18` following the independent `pro` adversarial plan review (`APPROVE` after `FIX-1`, [`review-gate-1.md`](review-gate-1.md)).

## 1. Rulings Summary

| Decision ID | Disposition | Ruling Summary |
| --- | --- | --- |
| `G1-LOCK-PROTOCOL` | **`OPEN_SPIKE_REQUIRED`** | Do **not** lock dual-lockfile (`<db>.lock` writer + never-unlinked `<db>.rlock` shared reader / exclusive bootstrap & offline ops) yet. Execute **Spike A**: internet research on real-world prior art and caveats across Linux/macOS/Windows, followed by a real-process technical spike + adversarial test, and report findings to the owner before locking `G1-LOCK-PROTOCOL` and Slice `20`. |
| `G1-API-AND-ERROR` | **`RULED`** (`seq-447`) | **Approved:** Explicit `Engine::open_readonly` / `openReadonly` constructor across Rust, Rust SDK, Python, and TypeScript (pre-signing `scripts/governed-surface-pin.json` `63 -> 64` ops, `105 -> 107` allowlist, plus Slice `40` `WalReplicationMode`), new `EngineError::ReadOnly` leaf across the 7-layer error taxonomy (`49 -> 50`), and `fathomdb-mcp` `SC-11` fail-closed forbidding `telemetry_dir` whenever any configured/roots/hosted store is read-only. |
| `G1-LITESTREAM-GDPR` | **`OPEN_SPIKE_REQUIRED`** | Do **not** lock Option 1 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` ON) vs. Option 2 (`NO_CKPT_ON_CLOSE` OFF) yet. Execute **Spike B**: high-level technical spike + research testing whether both Option 1 and Option 2 work under bundled SQLite `3.54.1` (`rusqlite 0.41.1`) and simulated Litestream (attached & paused/restarting) + GDPR `ExplicitMaintenance`, and report comparative working behavior and risks to the owner before locking `G1-LITESTREAM-GDPR` and Slice `40`. |
| `G1-SCHEMA-AND-CATALOG` | **`RULED`** (`seq-447`) | **Approved:** Keep `SCHEMA_VERSION = 41` unchanged (zero DDL/migration) and postpone Multi-device Need 1 `read.catalog()` to `0.8.39` alongside `F3` property filters. |
| `G1-LADDER-APPROVAL` | **`RULED`** (`seq-447`) | **Approved:** 7-slice ladder (`10, 20, 30, 40, 50, 55, 60`) with `Full` ceremony and 2-slice rotation; commit Gate 1 state + ledger rulings (`seq-447`) and run Spikes A and B before locking the two open ADRs. |

## 2. Mandated Pre-Lock Technical Spikes

### Spike A — Cross-OS Dual-Lockfile Research, Prototype & Adversarial Test (`G1-LOCK-PROTOCOL`)

- **Deliverable:** `dev/plans/0.8.38/research/spike-a-lock-protocol.md` (executed on isolated spike worktree `/mnt/data/worktrees/fathomdb-0.8.38-spikes`, zero product changes on `dev/0.8.38`).
- **Scope:**
  1. Internet research on real-world dual-lockfile vs. single-lockfile vs. SQLite-WAL-only designs across Linux, macOS, and Windows (BSD `flock`, POSIX `fcntl`/`F_OFD_SETLK`, Windows `LockFileEx` mandatory locking & `FILE_SHARE_DELETE`, never-unlinked lockfiles, NFS/SMB/CIFS failure modes, and lessons from SQLite, LMDB, RocksDB, Cargo, PostgreSQL, DuckDB).
  2. Real multi-process technical spike + adversarial harness testing:
     - 1 writer (`<db>.lock` exclusive) + `N` concurrent `open_readonly` readers (`<db>.rlock` shared) + 2nd writer refusal (`DatabaseLocked` + holder PID).
     - Exclusive offline maintenance (`<db>.lock` -> `<db>.rlock` canonical order) blocked by EITHER active writer OR active reader, deadlock-free under contention.
     - Fresh-DB bootstrap & `migrate` holding `<db>.rlock` exclusively until WAL + Schema `41` init completes, then releasing `<db>.rlock`.
     - Adversarial probes: split-inode unlink race proof (why never-unlinking `.rlock` is load-bearing), `SIGKILL` crash recovery of writer/reader, `O_CLOEXEC` child-inheritance check, `O_NOFOLLOW` symlink rejection on `.lock` and `.rlock`, read-only directory (`chmod 0555`) with clean DB vs. active writer vs. non-empty `-wal` vs. `0`-byte `-wal`, and `create_if_missing=false` zero-footprint proof.

### Spike B — Stage 1 Litestream `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` Option 1 vs. Option 2 (`G1-LITESTREAM-GDPR`)

- **Deliverable:** `dev/plans/0.8.38/research/spike-b-litestream-close-ckpt.md` (executed on isolated spike worktree `/mnt/data/worktrees/fathomdb-0.8.38-spikes`, zero product changes on `dev/0.8.38`).
- **Scope:**
  1. Internet research on Litestream (`v0.3`–`v0.5`) official SQLite close/checkpoint recommendations, LTX/WAL recovery behavior when the application closes and SQLite runs last-handle checkpoint/truncation while Litestream is attached vs. temporarily stopped/restarting, and `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` caveats.
  2. Empirical tests against real bundled SQLite `3.54.1` (`rusqlite 0.41.1`) comparing **Option 1 (`NO_CKPT_ON_CLOSE = true`)** vs. **Option 2 (`NO_CKPT_ON_CLOSE = false`)** across 5 scenarios:
     - Writer `close()` while external Litestream reader holds `BEGIN DEFERRED` WAL snapshot.
     - Writer `close()` while external Litestream reader is temporarily stopped/restarting (unreplicated WAL frames present!).
     - Subsequent `Engine::open()` / `open_readonly()` / `doctor data-plane-integrity` behavior after clean close under Option 1 vs. Option 2 (does residual `-wal` under Option 1 trigger `InspectionNotQuiescent` or WAL recovery?).
     - GDPR `ExplicitMaintenance` (`begin_erasure_maintenance()` + `PRAGMA wal_checkpoint(TRUNCATE)`) while external reader is pinned vs. paused, verifying raw-byte canary erasure under both options.
     - `Engine::compact` (`PASSIVE`) + `Engine::backup` (`VACUUM INTO`) under `wal_autocheckpoint = 0` on both writer and projection connections.
