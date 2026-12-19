---
title: ADR-0.8.38-wal-checkpoint-and-stage1-replication
date: 2026-12-18
target_release: 0.8.38
desc: Stage 1 single-writer replication (Path B Engine::backup/VACUUM INTO + .sha256 + verify-export; Path A opt-in WalReplicationMode::ExternalLitestream under Option 2 NO_CKPT_ON_CLOSE=0, universal wal_autocheckpoint=0 across writer and runtime workers, fail-closed ExplicitMaintenance GDPR enforcement, and 1.16 us stat(-wal) health gauge) plus Slice 50 coordinated post-drain and bulk-ingest WAL checkpoint bounds.
blast_radius: src/rust/crates/fathomdb-engine/src/{open,connection_runtime,runtime_configuration,erasure_maintenance,day2_ops,drain,status,lib}.rs; src/rust/crates/{fathomdb,fathomdb-sdk,fathomdb-cli,fathomdb-mcp,fathomdb-py,fathomdb-napi}/**; src/python/**; src/ts/**; dev/adr/ADR-0.6.0-durability-fsync-policy.md; dev/adr/ADR-0.8.28-explicit-erasure-maintenance.md; dev/adr/ADR-0.8.32-durability-sync-mode-and-power-loss-oracle.md; dev/interfaces/**
status: accepted
---

# ADR-0.8.38 — Coordinated WAL checkpoints and Stage 1 single-writer replication

**Status:** accepted (HITL Gate 1 ruling `seq-448`, 2026-12-18; empirical verification in [`spike-b-litestream-close-ckpt.md`](../plans/0.8.38/research/spike-b-litestream-close-ckpt.md)). Amends [`ADR-0.6.0-durability-fsync-policy.md`](ADR-0.6.0-durability-fsync-policy.md) (`#7b`), [`ADR-0.8.28-explicit-erasure-maintenance.md`](ADR-0.8.28-explicit-erasure-maintenance.md) (`#69`), and [`ADR-0.8.32-durability-sync-mode-and-power-loss-oracle.md`](ADR-0.8.32-durability-sync-mode-and-power-loss-oracle.md) (`#101`) with explicit WAL checkpoint coordination and opt-in Stage 1 single-writer replication rules.

## Context

Two operational gaps surfaced across `0.8.35`–`0.8.37`:

1. **Stage 1 single-writer replication vs. GDPR physical erasure (`PR-03` Phase B):** Operators need both portable verified snapshots (`Engine::backup` / `VACUUM INTO`) and optional continuous WAL shipping via Litestream without breaking FathomDB's `PRAGMA secure_delete = ON` and `PhysicalErasurePolicy::ExplicitMaintenance` (`ADR #69`) physical-erasure guarantees or introducing silent data loss on close.
2. **Unbounded post-ingest `-wal` growth (`0.8.35` Finding #2):** Bulk-ingest + `drain()` workloads left uncheckpointed `-wal` files up to `~6×` larger than the main DB (`179.79 MiB` vs. `30.92 MiB` in `0.8.35`; `16.20 MiB` residual `-wal` in `0.8.36` Path A `10k`) because `PRAGMA wal_autocheckpoint` was not explicitly coordinated on writer/runtime connections and `Engine::drain()` did not issue a bounded non-blocking checkpoint.

During Gate 1, Spike B (`6/6` Phase 1 probes + `R1`–`R4` Phase 2 risk/transparency probes on bundled SQLite `3.54.1`) compared **Option 1 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 1`)** against **Option 2 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, SQLite default)** for opt-in Litestream mode. Phase 2 empirically proved two silent catastrophic hazards under Option 1:

- **Spike B `R1` (100% silent data loss on raw copy):** After a clean close under Option 1 (`main.sqlite = 663,552 B`, `-wal = 12,129,312 B`), copying `main.sqlite` alone lost **`100 / 100` rows (100%)** while both `PRAGMA integrity_check` (`"ok"`) and FathomDB bounded `inspect_data_plane_integrity` (`Ok(findings = 0)`) reported zero errors.
- **Spike B `R2b` (catastrophic B-tree corruption on restore):** Restoring an older T1 `main.sqlite` next to a leftover Option-1 T2 `-wal` caused SQLite `3.54.1` to replay T2 frames onto T1 and corrupt the B-tree (`SQLITE_CORRUPT (11): "database disk image is malformed"`), even when T1.5 had performed a `TRUNCATE` checkpoint with a fresh WAL salt.

Conversely, Option 2 preserved `-wal` and WAL salt identically across **`50 / 50` consecutive `open -> write -> close()` cycles** while Litestream held its `BEGIN DEFERRED` WAL reader pin (`R3b(b)`), self-healed `100%` deterministically via Litestream's stateful LTX/WAL-salt verifier when Litestream was stopped during close (`R3b(a)`), and kept cleanly closed stores completely self-contained (`0%` raw-copy loss, zero `R2b` corruption, clean default `doctor data-plane-integrity` and `0555` RO-dir opens). Owner ruling `seq-448` locked **Option 2**.

## Decision

### 1. Stage 1 Single-Writer Replication (`G1-LITESTREAM-GDPR`)

FathomDB `0.8.38` formalizes two complementary Stage 1 single-writer replication paths (multi-writer logical delta sync remains out of scope):

#### Path B — Verified Snapshot Replication (`Engine::backup` / `VACUUM INTO`)

- `Engine::backup` and `fathomdb doctor safe-export` produce self-contained, single-file `VACUUM INTO` snapshots accompanied by a streaming `.sha256` sidecar and verified offline by `fathomdb doctor verify-export`.
- **Explicit `Queued`-erasure visibility contract:** Snapshots taken while `PhysicalErasurePolicy::ExplicitMaintenance` erasures remain in `Queued` (unexecuted) state still contain those logical rows until `begin_erasure_maintenance()` completes. Once `begin_erasure_maintenance()` finishes (including `PRAGMA secure_delete = ON` + `PRAGMA wal_checkpoint(TRUNCATE)`), subsequent `Engine::backup` / `VACUUM INTO` snapshots contain `0` canary bytes (verified in Spike B `B5`).

#### Path A — Opt-In External Litestream Mode (`WalReplicationMode::ExternalLitestream`)

Add `WalReplicationMode::{Standard, ExternalLitestream}` (default `Standard`) to `EngineConfig` across Rust, `fathomdb-sdk`, Python, TypeScript, `GOVERNED_SURFACE_ALLOWLIST`, and `fathomdb-mcp` (`SC-10` parity). When `WalReplicationMode::ExternalLitestream` is selected:

1. **Option 2 close-checkpoint policy (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, SQLite default):**
   - Do **not** set `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 1` or `SQLITE_FCNTL_PERSIST_WAL = 1`.
   - While Litestream is active and holding its `BEGIN DEFERRED` read lock, SQLite natively skips close-time WAL truncation/deletion (`50/50` cycles verified in Spike B `R3b(b)`). If Litestream is stopped during `Engine::close()`, SQLite checkpoints cleanly into `main.sqlite` and unlinks `-wal`/`-shm`; when Litestream restarts, its stateful WAL-salt/LTX verifier deterministically initiates a fresh snapshot generation without data loss or B-tree corruption.
2. **Universal `PRAGMA wal_autocheckpoint = 0` on ALL writable connections (Spike B `B4`):**
   - Apply `PRAGMA wal_autocheckpoint = 0` on **both** the primary writer connection (`open.rs`) **and** every projection/runtime worker connection (`open_runtime_connection` in `connection_runtime.rs`). Spike B `B4` proved that leaving runtime workers at SQLite's default `1000` triggered `3` unsolicited checkpoints and `3` WAL salt resets within `1,200` writes.
   - Suppress all post-`drain()` and bulk-ingest `RESTART`/`TRUNCATE` checkpoints whenever `WalReplicationMode::ExternalLitestream` is active.
3. **Fail-closed GDPR `ExplicitMaintenance` enforcement:**
   - On **fresh** databases, `ExternalLitestream` requires `physical_erasure_policy == Some(PhysicalErasurePolicy::ExplicitMaintenance)` and rejects `None` or `Autonomous` before touching disk.
   - On **existing** databases opened with `physical_erasure_policy: None`, hardened `validate_policy_before_open` reads the persisted policy read-only and fails closed if the persisted policy is `Autonomous`.
4. **Deterministic WAL-growth health gauge (`~1.16 µs`, Spike B `R4`):**
   - Because `wal_autocheckpoint = 0` allows unbounded `-wal` growth if an external Litestream daemon stalls or dies (`243.86 MiB` after `5,000` writes in `R4`), `Engine::status()` and `fathomdb doctor` MUST surface current `-wal` byte size via `stat("-wal")` (`p50 = 1.16 µs`) alongside a warning threshold so operators detect stalled replication before disk exhaustion.
5. **`Engine::compact` & GDPR maintenance handoff (Spike B `B5`/`B6`):**
   - Under `ExternalLitestream`, `Engine::compact` remains permitted as bounded `PRAGMA incremental_vacuum(N)` + non-blocking `PRAGMA wal_checkpoint(PASSIVE)` only (never `RESTART` or `TRUNCATE`), preserving WAL salt and pinned external readers.
   - GDPR physical erasure follows the verified maintenance handoff: pause Litestream (so no external `BEGIN DEFERRED` pins WAL; otherwise fail closed with `ErasureIncomplete { stage: "wal_checkpoint" }`) -> run `begin_erasure_maintenance()` + `PRAGMA wal_checkpoint(TRUNCATE)` (`0` canary bytes across `main.sqlite`, `-wal`, and subsequent `Engine::backup`) -> resume Litestream with a fresh snapshot and prune pre-erasure remote LTX segments.

### 2. Coordinated Post-`drain()` & Bulk-Ingest WAL Checkpoint Bounds (Slice `50`)

In `WalReplicationMode::Standard`:

1. **Explicit `PRAGMA wal_autocheckpoint = 1000`:** Set `PRAGMA wal_autocheckpoint = 1000` explicitly on writer and runtime connections (honoring `ADR #7b` non-zero, bounded checkpointing) vs. `0` in `ExternalLitestream`.
2. **Coordinated post-`drain()` checkpoint:** At the end of `Engine::drain()` when the handle is writable, mode is `Standard`, and remaining drain budget `timeout_ms > 0`:
   - Execute non-blocking `PRAGMA wal_checkpoint(PASSIVE)` via direct `query_row` preserving `(busy, log, checkpointed)` counters and emitting structured `tracing`/metrics.
   - If `log` frames exceed the configured threshold and remaining timeout budget permits, attempt an **unpinned-only** `PRAGMA wal_checkpoint(RESTART)` with `busy_timeout = 0` (symmetrically saving and restoring `busy_timeout`), immediately yielding if any concurrent `open_readonly` reader pins the WAL. Skip checkpointing entirely when `timeout_ms == 0`.
3. **Outer-loop bulk-ingest checkpoint:** At the outer batch loop of `ingest_with_extractor` / `consolidate_with_provider` (never mid-transaction and **never inside `Engine::write()`**), run non-blocking `PRAGMA wal_checkpoint(PASSIVE)` when WAL frames exceed threshold so sustained bulk ingests keep steady-state `-wal` bounded without regressing single-write latency or `wal_attribution` / `windows-wal-attribution` CI invariants.

## Consequences

- **Zero catastrophic Option 1 close hazards:** Cleanly closed stores remain self-contained single files; raw file copies and `doctor data-plane-integrity` never suffer Option 1's silent `R1` loss or `R2b` B-tree corruption.
- **Bounded `-wal` footprint in `Standard` mode:** Closes `0.8.35` Finding #2 (`~6×` uncheckpointed `-wal` bloat) while preserving `AC-018` (`<= 2 s` drain), `AC-017` (`<= 5 s` freshness), and zero blocking of concurrent `open_readonly` readers.
- **Explicit operator visibility:** `stat("-wal")` health reporting makes stalled external Litestream daemons deterministically observable before disk exhaustion.
