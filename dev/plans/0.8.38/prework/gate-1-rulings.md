---
title: FathomDB 0.8.38 HITL Gate 1 Rulings & Spike Closure
status: COMPLETE
target_release: 0.8.38
date: 2026-12-18
---

# FathomDB `0.8.38` HITL Gate 1 Rulings (`seq-447`, `seq-448`)

Recorded on `2026-12-18` following the independent `pro` adversarial plan review (`APPROVE` after `FIX-1`, [`review-gate-1.md`](review-gate-1.md)) and Phase 1 + Phase 2 empirical spikes ([`spike-a-lock-protocol.md`](../research/spike-a-lock-protocol.md), [`spike-b-litestream-close-ckpt.md`](../research/spike-b-litestream-close-ckpt.md)). **All five Gate 1 decisions are now RULED; implementation is authorized starting at Slice `10` after post-Prework coordinator session rotation.**

## 1. Rulings Summary

| Decision ID | Disposition | Ruling Summary |
| --- | --- | --- |
| `G1-LOCK-PROTOCOL` | **`RULED`** (`seq-448`) | **Locked:** Cross-OS dual-lockfile protocol (`<db>.lock` exclusive writer + never-unlinked `<db>.rlock` shared reader / exclusive bootstrap & offline maintenance, canonical order `.lock -> .rlock`) with verified A3 fresh-DB/migrate exclusive `.rlock` guard, A4 never-unlink split-inode protection, A6 `0555` RO-dir `immutable=1` fallback (triggered on `.rlock` `EACCES`/`EROFS`, gated on `.lock` `try_lock_shared()` uncontended + `!shm` + `wal_len == 0`), and P4 SQLite `3.54.1` `VACUUM INTO` contract (`SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = OFF` for live `doctor safe-export` / `Engine::backup`, relying on OS/SQLite `O_RDONLY` for source immutability). |
| `G1-API-AND-ERROR` | **`RULED`** (`seq-447`) | **Approved:** Explicit `Engine::open_readonly` / `openReadonly` constructor across Rust, Rust SDK, Python, and TypeScript (pre-signing `scripts/governed-surface-pin.json` `63 -> 64` ops, `105 -> 107` allowlist, plus Slice `40` `WalReplicationMode`), new `EngineError::ReadOnly` leaf across the 7-layer error taxonomy (`49 -> 50`), and `fathomdb-mcp` `SC-11` fail-closed forbidding `telemetry_dir` whenever any configured/roots/hosted store is read-only. |
| `G1-LITESTREAM-GDPR` | **`RULED`** (`seq-448`) | **Locked (Option 2 — Phase 2 empirical reversal):** Use **`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0` (SQLite default)** for opt-in `WalReplicationMode::ExternalLitestream`, paired with `PRAGMA wal_autocheckpoint = 0` on **all** writable connections (writer + `open_runtime_connection` projection workers, per B4), `~1.16 µs` `stat("-wal")` health gauge + warning threshold in `Engine::status()` / `doctor` (R4), and strict `ExplicitMaintenance` GDPR `PRAGMA wal_checkpoint(TRUNCATE)` physical-erasure verification (B5). Option 1 (`NO_CKPT_ON_CLOSE = 1`) was rejected after Phase 2 empirically reproduced two silent catastrophic hazards (`R1` 100% silent data loss on raw `cp main.sqlite`; `R2b` B-tree corruption `SQLITE_CORRUPT (11)` on restoring older `main.sqlite` next to leftover `-wal`). |
| `G1-SCHEMA-AND-CATALOG` | **`RULED`** (`seq-447`) | **Approved:** Keep `SCHEMA_VERSION = 41` unchanged (zero DDL/migration) and postpone Multi-device Need 1 `read.catalog()` to `0.8.39` alongside `F3` property filters. |
| `G1-LADDER-APPROVAL` | **`RULED`** (`seq-447`, `seq-448`) | **Approved:** 7-slice ladder (`10, 20, 30, 40, 50, 55, 60`) with `Full` ceremony and 2-slice rotation (`10+20`, `30+40`, `50+55`, `60`), rotating coordinator session cleanly after Gate 1 closure before Slice `10`. |

## 2. Completed Pre-Lock Technical Spikes

- **Spike A (`G1-LOCK-PROTOCOL`, COMPLETE):** [`spike-a-lock-protocol.md`](../research/spike-a-lock-protocol.md) — `7/7` functional/adversarial probes + `2-core` hammer PASS; `--release` performance verified (`~5.35 µs` `.rlock` + `statfs` p50, `21.35×`–`74.51×` faster open than `Engine::open`, `0` busy/lock errors at `N = 8` full-host and 2-core constrained, `53.33–123.84 ms` live out-of-process `VACUUM INTO`).
- **Spike B (`G1-LITESTREAM-GDPR`, COMPLETE):** [`spike-b-litestream-close-ckpt.md`](../research/spike-b-litestream-close-ckpt.md) — `6/6` Phase 1 probes + `R1`–`R4` Phase 2 risk/transparency probes PASS; proved Option 2 preserves `-wal` and salt across `50/50` consecutive writer restarts while Litestream holds `BEGIN DEFERRED`, self-heals deterministically via Litestream's stateful WAL-salt/LTX verifier when Litestream is stopped during close, and avoids Option 1's proven `R1`/`R2b` catastrophic silent data-loss and B-tree corruption hazards.
