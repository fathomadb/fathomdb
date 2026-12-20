---
title: FathomDB 0.8.38 Slice 55 — Pre-Tag Almost-Escape & Stress Hunt Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-20
---

# Slice 55 Plan — `ALMOST-ESCAPE-HUNT` (`$almost-escape-hunt`)

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`memex-consumer-test-plan.md`](../memex-consumer-test-plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and `$almost-escape-hunt`).
**Candidate Baseline:** `dev/0.8.38` @ `676fdea4e` (`origin/main..HEAD`: `40` commits across Slices `10`, `20`, `30`, `40`, `50`; `270+` files changed; zero retrieval scope per `seq-445`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s55` (branch `feat/0.8.38-s55` cut from `dev/0.8.38` after independent Carbon Medium plan approval).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `55` worker never edits those files.

## 1. Grounded Mining: Historical Almost-Escapes (`v0.8.34`–`v0.8.37` & `0.8.38` Slices `20`–`50`)

Mined tail-end pre-tag catches and early post-release regressions from `git log` across `v0.8.34`, `v0.8.35`, `v0.8.36`, `v0.8.37`, `0.8.38` Carbon reviews (`slice-{20,30,40,50}/carbon-review.md`), and [`memex-consumer-test-plan.md`](../memex-consumer-test-plan.md) §5:

| Class | Recurring Defect Injection Family | Grounded Historical SHAs | Confirmed / High-Risk `0.8.38` Candidate Seams (`origin/main..HEAD`) |
| --- | --- | --- | --- |
| **C1** | **Cross-OS file locking, Win32 sharing violations & sidecar/symlink/FIFO semantics** | `1573cd81b` (Windows staged-db fsync), `a1ceea833` (Windows backup path normalization), `2232cb5bc` (Windows raw WAL probe / CI parity), `73cd44132` (`PendingDatabaseLock` live-inode & Windows POSIX unlink), `24b18f3b6` (Win32 `CopyFileExW` `ERROR_SHARING_VIOLATION`) | **Confirmed defects already surfaced:** (1) Win32 `fs::copy` live-handle sharing violations in `slice20_open_readonly_locking.rs:544` & `slice40_stage1_replication_gdpr.rs:1029-1030`; (2) Unix FIFO `open(2)` infinite hang in `open.rs:846-904` (missing `O_NONBLOCK`); (3) unchecked `[-wal, -shm, -journal]` symlink/FIFO/dir clobber in `open.rs:669-678,1589,2790,3373` & `migration_runner.rs:2124-2175`; (4) case-sensitive absent-sidecar collision check in `day2_ops.rs:195-207` on APFS/NTFS. |
| **C2** | **2-core preemption & background-thread races masked on 24-core hosts** | `15d19f573` (`read_visibility_generation` 2-core race), `7e9f7bbff` (`PhysicalMaintenance` race vs foreground erasure retry), `c7a76fe43` (`ShmSnapshot` TOCTOU), `0e720955e` (`fathomdb-physical-cleanup` 100 ms poll vs `drain` `try_lock`) | `open.rs` fresh-DB / `migrate: true` exclusive `.rlock` bootstrap racing `open_readonly`; `wal_runtime.rs` `try_lock_writer_bounded` & post-`drain()` `PASSIVE`/`RESTART`; `physical_maintenance.rs` background `TRUNCATE` resetting `CoordinatedWalCheckpointMetrics`; `probe_3b_readonly_coexistence`; missing `slice40_stage1_replication_gdpr` & `slice55_almost_escape_hunt` in `scripts/check-low-core-concurrency.sh` defaults. |
| **C3** | **Crash (`Child::kill`), interrupt & backup/export/erasure fault recovery** | `02f221d13` (mid-migrate recovery & exit/combine), `60c35aba2` (pre-tag adversarial hardening), `20ed61374` (`incremental_vacuum` drain & DPI seek), `6347fc501` (`safe_export` collision/staging barrier), `b42a7ab17` (RO-dir `DatabaseLocked` & schema/corrupt-header precedence) | Cross-OS writer `Child::kill()` (`SIGKILL`/`TerminateProcess`) under `SyncMode::{Normal, Full}` leaving dead-PID `.lock` + populated `-wal`/`-shm`; `day2_ops.rs` `Engine::backup` / `Engine::safe_export` rollback on manifest/`.sha256` failure, `out == manifest`, `.part` & case-insensitive sidecar collisions; `ExternalLitestream` + `ExplicitMaintenance` `CleanupResult::Incomplete` (`ErasureBlocker::WalCheckpoint`) retry & zero-canary vector+FTS5 guarantee (`MTP-E1/.2/.4`, `MTP-O3`). |
| **C4** | **Cross-process cache invalidation, WAL bounds, vacuous oracles & resource-leak caps** | `7aaba45f7` (`canonical_attributes` RSS cap & oracle harnesses), `4cd9a51d4` (bounded integrity & erasure admission), `e81ff5d6e` (`physical_admission` metadata/row cap), `c7a76fe43` (`ReaderWorker` status cache), `24b18f3b6` (stale `last_backfilled_wal_bytes` watermark) | **Confirmed vacuous oracle:** `slice50_coordinated_wal_checkpoints.rs:629-632` asserts `wal_attribution_checkpoint_records_for_test().is_empty()` without enabling `set_wal_attribution_enabled_for_test(true)`! Cross-process `open_readonly` coherence (`physical_erasure_status`, `pending_erasures`, `read_visibility_state`, `read_projection_status` / `StoredHeadCoverageV1`, `read_embedding_readiness`, `StateDrifted`, `MTP-R4.1/.2`, `MTP-F3.1`); post-`drain()` WAL bounds & FD/lock/thread leak bounds. |
| **C5** | **Consumer-boundary contract parity (CLI, MCP `SC-01..SC-11`, Rust/Python/TS SDKs)** | `a0ede10ae` & `1d50363a6` (cross-driver parity), `55a2060a9` (`VACUUM INTO` schema confinement), `d514ca20d` (heavy python wheel split), `f9c542672` (`open_exclusive`, `SC-05`/`SC-06`, TS `openReadonly` validation) | **Confirmed defects/gaps:** `fathomdb-mcp/src/registry.rs:604-617` cached root `Slot` path drift under multi-root `SC-06` shadowing / move / live symlink replacement & `registry.rs:511` hosted-vs-configured canonical-path aliasing; reader-only `.rlock` CLI exclusion matrix (`MTP-O1` exact `data-plane-integrity` exit `71` JSON contract + all 8 exclusive CLI verbs); closed degradation vocabulary guard (`MTP-R6.1`); cross-OS CI gaps (`ci.yml:2038,2265,2297,2349`, `slice73-windows-napi-modules.json`). |

## 2. Adversarial Probes, Stress Scenarios & Non-Vacuous Oracles

All probes execute strictly against **real built binaries/crates and disposable `/tmp` stores** (zero mocked DBs/locks, zero mutation of live user data directories). New Rust hunt suite: `src/rust/crates/fathomdb-engine/tests/slice55_almost_escape_hunt.rs` (`required-features = ["operator", "test-hooks"]`, zero item-level `#[cfg(feature = ...)]`, emitting zero `"skip"`/`"PENDING"` tokens per `scripts/lib/feature_complete.py:51-55`).

### Probe `P55-1` — Cross-OS Portability Sweep & Confirmed `C1` Product/Test Fixes (`C1`, `C4`)

- **Confirmed defects remediated via TDD first:**
  1. **Win32 `CopyFileExW` live-writer `ERROR_SHARING_VIOLATION` (`slice20_open_readonly_locking.rs:544`, `slice40_stage1_replication_gdpr.rs:1029-1030`):** Replace `fs::copy` on live SQLite writer files with streaming `fs::File::open` + `fs::File::create` + `std::io::copy` + `flush` (matching `slice50_coordinated_wal_checkpoints.rs:85-90`), and audit every remaining `fs::copy(` / `"python3"` / non-`#[cfg(unix)]` call across all `0.8.38`-touched files.
  2. **Unix FIFO `open(2)` infinite hang (`open.rs:846-904`):** In `open_regular_file_nofollow_inner` on Unix, pass `libc::O_NONBLOCK` alongside `O_NOFOLLOW | O_CLOEXEC`, verify `file.metadata()?.file_type().is_file()`, and clear `O_NONBLOCK` via `libc::fcntl(fd, F_GETFL/F_SETFL)` after regular-file verification succeeds so a FIFO at `.lock`/`.rlock`/`-wal`/`-shm` fails closed immediately instead of hanging forever.
  3. **Unchecked `[-wal, -shm, -journal]` symlink/FIFO/dir clobber (`open.rs:669-678,1589,2790,3373`, `migration_runner.rs:2124-2175`):** Validate `[-wal, -shm, -journal]` via `std::fs::symlink_metadata` (rejecting symlinks, directories, FIFOs, and non-regular files) before SQLite opens the database across `open_readonly_inner`, `open_locked` / `is_fresh_database_path` (fixing symlink-following `fs::metadata`), `open_exclusive`, and `read_migration_history`.
  4. **Vacuous `wal_attribution` oracle (`slice50_coordinated_wal_checkpoints.rs:623-632`):** Call `engine.set_wal_attribution_enabled_for_test(true)` before `drain(5_000)` in `s50_post_drain_early_return_no_embedder_zero_wal_attribution_pollution`, assert `wal_attribution_checkpoint_records_for_test().is_empty()` after `drain()`, and run a positive control (`checkpoint_at_rest_for_test()` or `erase_source`) proving the collector records `>= 1` entry when active.
  5. **Case-sensitive absent-sidecar collision gap (`day2_ops.rs:195-207`):** Harden `reject_existing_or_live_collisions` with case-insensitive sidecar filename matching (`to_lowercase()` when `candidate` shares `live_db`'s canonical parent directory) so `STORE.SQLITE-JOURNAL` / `STORE.SQLITE-WAL` cannot overwrite a live store's sidecar on case-insensitive APFS/NTFS.
- **Oracle:** Failing RED test first for each confirmed defect (with FIFO probe executed in a 2 s-timeout child process so RED fails fast rather than hanging!), then GREEN verification across all affected suites.

### Probe `P55-2` — Cross-OS Writer `Child::kill()` Crash Recovery, Symlink/FIFO/Sidecar Attack & Bootstrap Race (`C1`, `C2`, `C3`)

- **Target (`slice55_almost_escape_hunt.rs`):**
  1. **Cross-OS writer `Child::kill()` recovery (`MTP-O3`, runs on Linux, macOS, and Windows):** Exercise both `SyncMode::Normal` and `SyncMode::Full` plus Memex's `open_fresh` sequence (`open(create=true)` -> `close` -> `reopen(create=false)`). Child opens writable `Engine` (with vector projections), commits N acknowledged batches + leaves active WAL frames, signals parent, and is abruptly terminated via `std::process::Child::kill()` (`SIGKILL` on Unix / `TerminateProcess` on Windows, leaving dead-PID `<db>.lock` + populated `-wal`/`-shm` + `.rlock`).
     - **Oracle:** (a) Subsequent `Engine::open_readonly` admits cleanly without mutating `.lock` or corrupting WAL and reads committed pre-kill rows; (b) subsequent writable `Engine::open` recovers `100%` of acknowledged pre-kill rows (`SyncMode::Full` zero acknowledged loss; exact logical-ID & body SHA-256 parity), `PRAGMA integrity_check == "ok"`, `inspect_data_plane_integrity` returns `Ok(0 findings)`, and under `#[cfg(unix)]` `.lock` carries the new writer's PID.
  2. **Symlink / FIFO / directory sidecar attack across `open`, `open_readonly`, `open_exclusive`, `read_migration_history`, and `status()`:** Place symlinks (and under `#[cfg(unix)]` `mkfifo` FIFOs via 2 s-timeout child harness + directories) at `<db>.lock`, `<db>.rlock`, `<db>-wal`, `<db>-shm`, and `<db>-journal`.
     - **Oracle:** Every call fails closed within `< 2 s` (zero kernel `open(2)` FIFO hang), never follows symlinks or clobbers victim targets (victim SHA-256 unchanged), and `[main, -wal, -shm]` SHA-256 digests remain byte-identical (`AC-024b`).
  3. **Concurrent fresh-DB bootstrap vs. N `open_readonly` openers (2-core `taskset -c 0,1`):** Spawn 1 writer creating a brand-new DB while 6 threads/processes hammer `Engine::open_readonly` concurrently.
     - **Oracle:** Zero panics, zero `SQLITE_CORRUPT` / `SQLITE_BUSY` / partial-schema admissions; every `open_readonly` either returns clean `DatabaseNotFound`/`DatabaseLocked` before bootstrap completes OR opens a complete Schema 41 store observing exact committed post-bootstrap rows.

### Probe `P55-3` — Long-Lived Cross-Process `open_readonly` Coherence, Policy Split & Frozen-Read Drift (`C4`)

- **Target (`slice55_almost_escape_hunt.rs`, split cleanly across two stores because `PhysicalErasurePolicy` is immutable per DB per `P2-1`):**
  1. **Store A (`Autonomous` policy) + long-lived child `open_readonly`:** External writer performs writes + vector projection drain, logical supersessions, lifecycle `transition(..., Deleted)`, `configure_projections`, and `erase_source`.
  2. **Store B (`ExplicitMaintenance` policy) + long-lived child `open_readonly`:** External writer queues erasure (`queue_physical_erasure`), runs `begin_erasure_maintenance` -> `complete_physical_erasure`, and runs `wal_checkpoint(TRUNCATE)` immediately after RO queries finish (even *before* RO close!).
- **Oracle (all public APIs, no private `explicit_debt`):** Without reopening either `open_readonly` handle, verify: (a) active `read_get` / `search` reflects exact updated bodies and never returns superseded/deleted/erased rows as active; (b) `read_visibility_state()` advances monotonically (`MTP-F3.1`), `read_projection_status()` reflects `configure_projections` and transitions `StoredHeadCoverageV1::Unavailable(StateChanged)` -> `Available` after `read_projection_generation_status()`, and `read_embedding_readiness()` updates accurately; (c) on Store B, `physical_erasure_status(ticket)` transitions `Queued -> Complete`, `pending_erasures()` drains to empty, and writer `TRUNCATE` succeeds immediately after RO queries finish without waiting for RO `close()`; (d) frozen-read `FrozenReadContextV1` captured prior to external writer destructive commit/erasure deterministically returns `StateDrifted` (never stale/erased rows).

### Probe `P55-4` — Fault-Injected `Engine::backup`, `Engine::safe_export`, Case-Insensitive Sidecars & Vector+FTS5 GDPR Lifecycle (`C1`, `C3`)

- **Target (`slice55_almost_escape_hunt.rs`):**
  1. **`Engine::safe_export` & `Engine::backup` rollback / no-clobber / case-insensitive faults:**
     - `out == manifest`, `manifest == out.part`, pre-existing regular / 0-byte / symlink at `out`, `manifest`, `.part`, `.sha256`, collision with `[live_db, -wal, -shm, -journal, .lock, .rlock]`, AND uppercase absent-sidecar collision (`STORE.SQLITE-JOURNAL`, `STORE.SQLITE-WAL`) in the same canonical parent directory (`P2-2`).
     - Under `#[cfg(unix)]` (when `geteuid() != 0`, with RAII `RestoreDirMode` guard): read-only manifest parent directory (`chmod 0555`) forcing post-`target_out`-promotion manifest staging failure (`day2_ops.rs:459-467` rollback!).
     - **Oracle:** Every fault returns `Err(EngineError::Storage)`, pre-existing sentinel files retain exact SHA-256 bytes, and failed rollback leaves **zero** orphaned `.part.*` files and **zero** half-promoted `target_out` on disk.
  2. **Live concurrent `Engine::backup` + `safe_export` + `ExplicitMaintenance` GDPR vector+FTS5 canary lifecycle:**
     - Seed store with `DeterministicEmbedder` vector projections + FTS5 + edges/provenance + canary & survivor rows; queue `ExplicitMaintenance` erasure; take pre-maintenance `backup` (positive control: canary IS present while `Queued`); run `begin_erasure_maintenance()` -> `maint.complete_physical_erasure(&ticket)` (`TRUNCATE`); take post-maintenance `backup` and `safe_export`.
     - **Oracle:** Raw-byte scan finds **`0` canary bytes** across `[main.sqlite, -wal, post-erasure backup, post-erasure safe_export]` (proving zero packed-vector or FTS5 shadow-table residue!), `verify_export_file` passes (`PRAGMA integrity_check == "ok"`, SHA-256 matches), and `100%` of survivor rows match exact logical-ID & body hashes.
  3. **`ExternalLitestream` + `ExplicitMaintenance` pin/retry/reattach fault cycle (vector+FTS5 + positive pre-retry `-wal` scan):**
     - Seed store with vector projections + FTS5 + edges/provenance + canary; external child `BEGIN DEFERRED` reader pins WAL -> `maint.complete_physical_erasure(&ticket)` returns `Ok(CleanupResult::Incomplete { status })` with `status.blocker == Some(ErasureBlocker::WalCheckpoint)` -> assert **positive pre-retry `-wal` canary presence** AND WAL salt unchanged -> external child releases pin -> retry `maint.complete_physical_erasure(&ticket)` completes `TRUNCATE` -> assert **`0` canary bytes** across `[main, -wal, backup, safe_export]` -> external child re-attaches cleanly -> post-erasure commit creates fresh WAL salt (`!= salt_before`) and `Engine::status()` accurately reports `wal_bytes` / `wal_growth_warning`.

### Probe `P55-5` — Coordinated WAL Checkpointing Under Pinned Readers, Background `PhysicalMaintenance`, `wal_attribution` & 2-Core Hammer (`C2`, `C4`)

- **Target (`slice55_almost_escape_hunt.rs`, also executed under `taskset -c 0,1`):**
  - Phase A (pre-erasure, with `engine.set_wal_attribution_enabled_for_test(true)` explicitly armed!): Writer alternates `write()` batches, `drain(5_000)`, and `ingest_with_extractor` (via cross-OS `resolve_python_cmd()` `-u`) while 2 concurrent child `open_readonly` processes continuously open/query/pin-briefly/close.
    - **Oracle A:** Zero deadlocks, zero `Scheduler`/`Storage` errors on `drain`, `coordinated_wal_checkpoint_stats_for_test().post_drain_passive_runs > 0`, AND **`wal_attribution_checkpoint_records_for_test().is_empty()`** (non-vacuous proof of zero pollution!).
  - Phase B (erasure positive control + background `fathomdb-physical-cleanup` `TRUNCATE`): Run autonomous `erase_source` (proving `wal_attribution_checkpoint_records_for_test().len() >= 1` so collector was genuinely active!), then write more batches + `drain(5_000)` to prove post-`TRUNCATE` watermark self-heal.
  - Phase C (quiescence & leak oracle): After readers exit and final `drain(5_000)`: streaming `?immutable=1` copy of `main.sqlite` contains `100%` of committed survivor rows, `-wal` stays bounded (`< 64 MiB`), and after `Engine::close()`: `File::try_lock()` succeeds cleanly on persisted `<db>.lock` and `0`-byte `<db>.rlock`, `!shm.exists()`, `!wal.exists()`, and under `#[cfg(target_os = "linux")]` `/proc/self/{fd,task}` show zero FD/thread leaks (`P1-1`).

### Probe `P55-6` — Live Real-Binary `fathomdb` CLI (Writer + Reader-Only `.rlock` Matrix) & `fathomdb-mcp` Slot/Alias Hardening (`C5`)

- **Target:**
  1. **Real `fathomdb` CLI binary against live writer AND reader-only `.rlock` stores (`fathomdb-cli/tests/operator_cli.rs` + live binary run):**
     - **Active writer:** Run `doctor safe-export --json`, `doctor verify-export --json`, `doctor status --json`, `doctor dump-row-counts --json`, `doctor dump-mutations --json`, `doctor migration-history --json`, `doctor check-integrity --json` (exit `71`), `doctor compact --json` (exit `71`), and `doctor data-plane-integrity --json` (exit `71` verifying **`MTP-O1`** exact JSON keys `{code: "FDB_DATA_PLANE_INTEGRITY", fieldPath: "/dbPath", reason: "inspection_not_quiescent", schemaVersion: "fathomdb.doctor.data-plane-integrity.v1", status: "error", verb: "data-plane-integrity"}`!). For concurrent `doctor safe-export` alongside an active multi-row batch writer, assert `seed_count <= snapshot_count <= final_count` with **all-or-nothing multi-row transaction batch atomicity** (`snapshot_count % batch_size == 0`) + `verify-export` exit `0` + `doctor data-plane-integrity --unbounded` (`0` findings) on the exported file.
     - **Reader-only `.rlock` held (NO writer open!):** Run all 8 exclusive CLI verbs (`doctor check-integrity`, `doctor compact`, `doctor recompute-mean`, `doctor data-plane-integrity`, `recover --accept-data-loss --excise-source`, `export`, `import`, `migrate`) -> assert **exit `71`**, strict JSON stdout on `--json` verbs, and zero newly-created `<db>.lock` left behind on disk (`P2-3`).
  2. **`fathomdb-mcp` adversarial boundary probes & confirmed `registry.rs` fixes (`P2-3`):**
     - **Audit & fix via TDD:** Fix **(a)** `Registry::ensure_slot` (`fathomdb-mcp/src/registry.rs:604-617` + `Phase::Ready`) root-discovered `Slot` path/target drift when an earlier root shadows `name` (including `SC-06` conflicting alias), moves `root2/notes.sqlite -> root1/notes.sqlite`, or replaces an open root file with a symlink while `idle_timeout_secs == 0`, purely inside `fathomdb-mcp/src/registry.rs`. Record **(b)** hosted-vs-configured canonical-path aliasing (`registry.rs:511`) as contract-exempt per `dev/interfaces/mcp.md:194-198` (`MR-070.2`: `fathomdb_sdk::Engine` intentionally omits `path`; do not widen governed SDK surface).
     - Also exercise `SC-11` (`telemetry_dir` + RO across config/`roots`/`register_hosted_with_policy`), `SC-10` (`ExternalLitestream` writable mismatch vs RO hosted admission), and `probe_3b_readonly_coexistence` under `taskset -c 0,1`.

### Probe `P55-7` — Immediate Consumer Regression & Stability Probes (`MTP-R4.1/.2`, `MTP-E1/.2/.4`, `MTP-R6.1`) (`C3`, `C4`, `C5`)

- **Target (`slice55_almost_escape_hunt.rs`):**
  1. **`MTP-R4.1` & `MTP-R4.2` (Concurrent off-gate reader additive stability & freeze-to-page-1 race):** 8 concurrent reader threads executing `freeze_read_context` -> `search_with_evidence` -> `resolve_evidence_many` + `canonical_page` alongside a writer committing unrelated application-plane / `op_store` writes and additive inserts (verifying `ADR #103` additive stability — zero spurious `StateDrifted` bursts), plus explicit race between `freeze_read_context` and page 1 `canonical_page` under concurrent destructive vs additive writes.
  2. **`MTP-E1`, `MTP-E2`, `MTP-E4` (`remember -> correct -> forget`, `actuate -> purge -> actuate`, `ErasureIncomplete` retry):** Exercise `actuate` -> `correct` -> `erase_source` (`F27-01`), `actuate -> transition("deleted") + purge -> re-actuate` same deterministic `logical_id`/`source_id` (`fathomdb#268`), and `wal_checkpoint`-blocked `erase_source` -> retry returning `completed_pending_erasure == true` without sticky-bricking subsequent writes.
  3. **`MTP-R6.1` (Closed degradation & `soft_fallback` vocabulary guard):** Verify `0.8.38` `open_readonly` and `WalReplicationMode` paths emit degradation / `soft_fallback` codes strictly inside the documented closed vocabulary (`SoftFallbackBranch` wire words `{"vector", "text", "text_edge", "graph_arm"}` and `DegradationReason` `{"embedder_absent", "embedder_timeout", "embedder_overloaded"}`).

### Probe `P55-8` — 2-Core Constrained Full Matrix & Cross-OS CI Wiring (`C2`, `C5`)

- **CI & 2-core script wiring (`P1-3`):**
  - Add `--test slice55_almost_escape_hunt` to `.github/workflows/ci.yml` Windows (`line 2038`) and macOS (`line 2349`) steps, and add `--test readonly_coexistence` to `ci.yml:2265`.
  - Add `slice40_stage1_replication_gdpr` and `slice55_almost_escape_hunt` to `scripts/check-low-core-concurrency.sh:75-81` defaults and `scripts/tests/test_check_low_core_concurrency.sh:40-48` in lockstep.
  - Add `"open-readonly.test.js"` and `"slice40-replication-status.test.js"` to `scripts/release/smoke/slice73-windows-napi-modules.json` and update `scripts/tests/test_slice73_windows_napi_ci.py:21-38` in lockstep.
  - Add `binary(slice55_almost_escape_hunt)` to `.config/nextest.toml` `serial-contended` override.
- **Execution (`taskset -c 0,1`, `--require-taskset`):**
  - Run `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` across all 7 default concurrency targets (`slice41_frozen_read_stability`, `slice40_status_cache`, `slice20_open_readonly_locking`, `probe_3b_readonly_coexistence`, `slice50_coordinated_wal_checkpoints`, `slice40_stage1_replication_gdpr`, `slice55_almost_escape_hunt`).
  - Run `bash scripts/tests/test_check_low_core_concurrency.sh`, `python3 scripts/tests/test_slice73_windows_napi_ci.py`, `bash scripts/tests/test_windows_wal_attribution_ci_job.sh`, `bash scripts/tests/test_native_artifact_runtime_validation.sh`, `bash scripts/tests/test_nextest_config_selectors.sh`, `bash scripts/tests/test_verify_ci_timeout_budget.sh`, `python3 scripts/tests/test_ci_proportional_routing.py`, `python3 scripts/check-test-target-coverage.py`, and `actionlint`.

### Probe `P55-9` — Polyglot SDK, Binding Unit Tests & Offline Parity Verification (`C5`, `P2-4`)

- **Always executed locally:**
  - `cargo test --locked --offline -p fathomdb --tests`
  - `cargo test --locked --offline -p fathomdb-sdk --tests`
  - `cargo test --locked --offline -p fathomdb-cli --tests`
  - `cargo test --locked --offline -p fathomdb-mcp --tests`
  - `cargo test --locked --offline -p fathomdb-py --lib -p fathomdb-napi --lib`
  - `python3 scripts/check-sdk-surface-parity.py`
  - `bash scripts/check-governed-surface-pin.sh`
  - `bash scripts/check-release-smoke-sdk-compile.sh`
  - `bash scripts/check-module-boundaries.sh`
  - `python3 scripts/check-public-doc-truth.py`
- **Owned Python wheel & TS N-API full integration tests:** Execute in the isolated `s55` worktree **only** if an owned checkout `.venv` / `src/ts/node_modules` can be built cleanly offline (never borrowing `/home/coreyt/projects/fathomdb/.venv` per `AGENTS.md` §3); otherwise record explicitly under `UNAVAILABLE / NOT RUN` in `status.md`.

## 3. Environment Matrix & Strict Evidence Separation (`Nit-1`)

| Target Environment | Plan Status in Slice `55` | Probes Covered |
| --- | --- | --- |
| Local Linux x86_64 (24-core, Rust 1.95, bundled SQLite 3.54.1) | **PLANNED** | `P55-1` through `P55-9` (Rust engine, SDK, CLI, MCP, binding `--lib` tests, static cross-OS audit) |
| Constrained 2-core Linux (`taskset -c 0,1`, `--require-taskset`) | **PLANNED** | `P55-2` bootstrap race, `P55-5` WAL/RO hammer, `P55-6` Probe 3B, `P55-8` full 7-target 2-core matrix |
| Python owned-wheel & TS N-API full integration suites in `s55` worktree | **PLANNED IF OFFLINE-PROVISIONABLE, ELSE `UNAVAILABLE / NOT RUN`** | `P55-9` (never borrow another checkout's `.venv`; Rust `--lib` tests and parity/smoke scripts always run) |
| Native Windows (`windows-latest` NTFS) & macOS (`macos-15`/`macos-15-intel`) | **`UNAVAILABLE / NOT RUN` LOCALLY** | Static/code portability fixes in `P55-1` & CI wiring in `P55-8`; live cross-OS execution runs on hosted 5-platform `ci.yml` in Slice `60` |
| External `litestream` CLI binary | **`UNAVAILABLE / NOT RUN` LOCALLY** | Absent on host (`command -v litestream` failed); covered by real multi-process bundled-SQLite `BEGIN DEFERRED` readers |
| QEMU/KVM `dm-flakey` VM & CUDA/Jetson hosts | **OUT OF SLICE 55 SCOPE** | `dm-flakey` & Tier 1/2/5 consumer E2E scheduled in Slice `57` (`seq-449`); Tier 3/4 GPU/Jetson in Slice `60` (`seq-445` zero CUDA changes) |

## 4. Defect Remediation & Hygiene Rules

1. Every confirmed defect (`P55-1` confirmed defects 1–5, `P55-6` confirmed MCP `registry.rs` defects, and any additional bugs discovered during `P55-2`–`P55-9`) is fixed via strict TDD (failing regression test first, minimal fix, targeted + 2-core re-run) and submitted to independent Carbon Medium code review.
2. Record all observed outcomes in `dev/plans/0.8.38/slice-55/status.md` strictly separated into **PASS** (exact commands, counts, timings/sizes), **FAIL / DEFECT FOUND & FIXED** (minimal reproducer, root cause, regression test, fix SHA), and **UNAVAILABLE / NOT RUN**.
3. Zero lingering background processes, zero live user-store mutations, zero multi-MB artifacts committed to git, and zero retrieval-code scope (`seq-445`).
