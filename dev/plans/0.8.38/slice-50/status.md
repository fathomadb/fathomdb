---
title: FathomDB 0.8.38 Slice 50 Status — COORDINATED-WAL-CHECKPOINTS
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Slice 50 Status — `COORDINATED-WAL-CHECKPOINTS`

- **Status:** `LANDED` on `dev/0.8.38` at `405695f97` (`--no-ff` merge of `0e720955e` + Carbon `FIX-1` `24b18f3b6`)
- **Design Review:** `carbon-s50-plan` (`gemini-4-carbon-medium`) — **`APPROVE`** after `FIX-1` (`0/0/0/0`)
- **Code Review:** `carbon-s50-code` (`gemini-4-carbon-medium`) — **`APPROVE`** after `FIX-1` (`0/0/0/0`), see [`carbon-review.md`](carbon-review.md)

## Landed Summary

1. **Explicit `PRAGMA wal_autocheckpoint` Across All Writable Connections (`S50-AC-1`):** Defined `STANDARD_WAL_AUTOCHECKPOINT_PAGES = 1_000` and `WalReplicationMode::wal_autocheckpoint_pages()` (`Standard => 1_000`, `ExternalLitestream => 0`) in `runtime_configuration.rs`, applied unconditionally after `PRAGMA journal_mode = WAL` on writer (`open.rs`) and runtime/projection connections (`open_runtime_connection` in `connection_runtime.rs`) with zero signature/call-count changes.
2. **Coordinated Post-`drain()` WAL Checkpoint (`S50-AC-2`):** Held `let _operation = self.ensure_open()?;` at top of `Engine::drain` across both `drain_projections_only` and `coordinate_post_drain_wal_checkpoint` (including the early-return `EmbedderChoice::None && pending_count == 0` branch), routed internal barriers (`drain_for_non_embedding_mutation`, `freeze_projection_for_erasure`, `run_rebuild`) through `drain_projections_only`, shared `run_wal_checkpoint_passive_raw` with `day2_ops.rs`, and implemented bounded non-blocking `try_lock_writer_bounded` + `PASSIVE` + unpinned-only `busy_timeout(0)` `RESTART` (`> 1_000` frames) with RAII `BusyTimeoutRestoreGuard`, `internal_debt_probe`, `(i64, i64, i64)` clamping, `DatabaseBusy`/`DatabaseLocked` tolerance, structured `tracing::debug!(target: "fathomdb::wal_checkpoint", ...)`, and zero `wal_attribution` touches.
3. **Outer-Loop Bulk-Ingest `PASSIVE` Checkpoint (`S50-AC-3`):** Exposed `status::stat_wal_sidecar` (`pub(crate)`), set `BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES = 4_120_032` (`32 + 1_000 * 4_120`), wired `Arc<CoordinatedWalCheckpointMetrics>` watermarks (`last_backfilled_wal_bytes`, `dirty_bytes_since_backfill`, reset on full backfill and foreground/background `TRUNCATE` in `wal_checkpoint_truncate_once` + `PhysicalMaintenance::start`, with `wal_bytes == last_backfilled` self-heal), and added outer-loop post-commit calls in `ingest.rs` and `consolidation.rs` (only when mutations occurred; never inside `Engine::write()`).
4. **Real-DB / Multi-Process Verification & Cross-OS CI (`S50-AC-4`):** Added `fathomdb-engine/tests/slice50_coordinated_wal_checkpoints.rs` (`7/7` passed, `required-features = ["operator", "test-hooks"]`, zero item-level `#[cfg(feature)]`, Windows-safe streaming `open_main_copy_immutable` and `resolve_python_cmd()`), `wal_runtime::tests::coordinated_wal_checkpoint_stale_watermark_self_heals_and_note_truncated_resets`, wired `slice50_coordinated_wal_checkpoints` into `scripts/check-low-core-concurrency.sh` + `scripts/tests/test_check_low_core_concurrency.sh` Arm 2, `.config/nextest.toml`, and `.github/workflows/ci.yml` Windows & macOS steps (fixing `--features operator` -> `--features "operator test-hooks"`), and updated `dev/tools/module-boundary-policy.txt` + `scripts/tests/fixtures/test-seam-inventory.json`.
5. **Lockstep Internal Docs (`S50-AC-5`):** Updated `dev/design/engine.md`, `dev/design/perf-gates.md`, `dev/interfaces/contracts/open-config.md`, and `dev/interfaces/rust.md` while keeping `0.8.37` public doc truth and `scripts/governed-surface-pin.json` (`107`/`64`) unchanged.

## Verified Gates (All Exit `0`)

- `slice50_coordinated_wal_checkpoints` (`7/7` passed; `AC-018` `100`-vec drain `56`–`59 ms` `<= 2 s`; `10k` `4 × 2,500` waves steady-state `wal_bytes = 5.94`–`6.64 MiB` / `0.15×`–`0.17×` of `39.1 MiB` main DB with `100%` canonical + vector rows flushed into `?immutable=1` raw `main.sqlite` copy after every wave; `0` extra `ProfileRecord` / `SlowStatement` subscriber callbacks)
- `wal_runtime::tests` (`1/1`), `physical_maintenance` (`9/9`), `wal_attribution_` (`17/17`), `slice20_open_readonly_locking` (`14/14`), `durability_open_path` (`14/14`), `slice40_day2_ops` (`9/9`), `slice40_stage1_replication_gdpr` (`8/8`), `perf_gates` (`17/17`)
- `check-low-core-concurrency.sh --target slice50_coordinated_wal_checkpoints` (`3/3` initial + `2/2` `FIX-1` + `1/1` Carbon re-run on `taskset -c 0,1`)
- `check-module-boundaries.sh` (`193` modules / `192` configs), `slice65_managed_connection_owners.py`, `test_slice140_test_seam_boundary.py`, `test_check_low_core_concurrency.sh`, `check-test-target-coverage.py` (`247` targets), `test_windows_wal_attribution_ci_job.sh` (`352/352`), `test_native_artifact_runtime_validation.sh`, `test_nextest_config_selectors.sh`, `test_verify_ci_timeout_budget.sh`, `test_ci_proportional_routing.py`, `check-sdk-surface-parity.py` (`107`/`64`), `check-governed-surface-pin.sh`, `check-public-doc-truth.py`, `agent-lint-md.sh`, `actionlint`, `cargo clippy` (default + `operator test-hooks`), `cargo fmt --check`.
