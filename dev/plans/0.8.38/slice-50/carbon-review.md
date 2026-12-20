---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 50
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 50 (`1eaa4362e..405695f97`)

## 1. Design Review (`carbon-s50-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-50/plan.md` on `dev/0.8.38` @ `5282592bf`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `3` P2, `1` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit), committed at `1eaa4362e`
- **Key catches remediated before coding:** holding outer `let _operation = self.ensure_open()?;` across both `drain_projections_only` and `coordinate_post_drain_wal_checkpoint` + `self.closed` fast-abort (`P1-1`); setting `BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES = 4_120_032` (`32 + 1_000 * 4_120`) + `last_backfilled_wal_bytes` / `dirty_bytes_since_backfill` watermarks and `consolidation.rs` non-zero mutation gating to prevent post-high-water per-batch `fsync` storms (`P1-2`); cross-OS `resolve_python_cmd()` (`["python", "python3"]` on Windows, `["python3", "python"]` on Unix, `-u`) (`P1-3`); `(i64, i64, i64)` negative clamping (`fallible_uint`), `DatabaseBusy`/`DatabaseLocked` tolerance, shared `run_wal_checkpoint_passive_raw`, and Test 3's 3-step `R1`->`R2` handover (`P2-1`); unpinned-first Test 6 suppression proof and debug-safe `drain(30_000)` 10k wave budgets (`P2-2`); `lib.rs` `test-hooks` re-export, `wal_runtime.rs` `> L892` / zero-`"Connection::open("` Slice 65 guards, `test-seam-inventory.json`, `test_check_low_core_concurrency.sh` Arm 2, and cross-language `open-config.md` `drain(timeout)` contract note (`P2-3`, `Nit-1`).

## 2. Code & Verification Review (`carbon-s50-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `1eaa4362e..0e720955e` (Round 1) -> `0e720955e..24b18f3b6` (`FIX-1`), merged `--no-ff` onto `dev/0.8.38` at `405695f97`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `1` P1, `2` P2, `0` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)

### Findings Remediated in `FIX-1` (`24b18f3b6`)

1. **`P1-1` (`tests/slice50_coordinated_wal_checkpoints.rs:85-90`, Windows live-writer `ERROR_SHARING_VIOLATION`):** Replaced `fs::copy` in `open_main_copy_immutable` with streaming `fs::File::open` + `fs::File::create` + `std::io::copy` + `flush()` so Win32 `IoCheckShareAccess` succeeds alongside SQLite's live `GENERIC_WRITE` writer handle.
2. **`P2-1` (`wal_runtime.rs:1238`, `physical_maintenance.rs:58,158,164`, `lib.rs:672`, `open.rs:2690,3324`, `dev/tools/module-boundary-policy.txt:210`):** Wrapped `Engine::coordinated_wal_checkpoints` in `Arc<CoordinatedWalCheckpointMetrics>`, wired `note_truncated()` after both autonomous `checkpoint(c)?` (`TRUNCATE`) sites in `PhysicalMaintenance::start`, tightened `wal_bytes <= last_backfilled` -> `wal_bytes == last_backfilled` so post-truncate shrink self-heals stale watermarks, and added unit test `wal_runtime::tests::coordinated_wal_checkpoint_stale_watermark_self_heals_and_note_truncated_resets`.
3. **`P2-2` & Subscriber Oracle (`tests/slice50_coordinated_wal_checkpoints.rs:660-700,713-726,775-862`):** Raised Test 3 writer `PRAGMA busy_timeout` to `3500` ms, widened Step B ceiling to `< 2,000 ms` (eliminating hosted Windows/macOS `FlushFileBuffers`/`F_FULLFSYNC` flake risk while remaining 100% falsifiable), and attached `CheckpointPragmaSubscriber` (`set_profiling(true)`, `set_slow_threshold_ms(0)`) asserting `0` extra `ProfileRecord` / `SlowStatement` callbacks across busy and clean `PASSIVE` + `busy_timeout` + `RESTART` sequences.

## Carried into Slice `55` Lookahead

- **Pre-existing Slice 40 Windows `fs::copy` hazard:** `src/rust/crates/fathomdb-engine/tests/slice40_stage1_replication_gdpr.rs:1029-1033` runs `fs::copy` on a live writer-opened DB/`-wal` before `drop(pin); drop(writer);` — replace with streaming `File::open` + `io::copy` during Slice `55` hardening before pushing `0.8.38` to `windows-latest`.
