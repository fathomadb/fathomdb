---
title: FathomDB 0.8.38 Slice 50 — Coordinated WAL Checkpoints Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-20
---

# Slice 50 Plan — `COORDINATED-WAL-CHECKPOINTS`

**Profile:** `Full` (governed by [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), [`plan.md`](../plan.md), [`slice-20/carbon-review.md`](../slice-20/carbon-review.md) Slice 50 lookahead, and [`prework/slice-5.md`](../prework/slice-5.md) `P5-06`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s50` (branch `feat/0.8.38-s50` cut from `dev/0.8.38` after Slice 50 plan approval).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `50` worker never edits those files.

## 1. Scoped Requirements & Acceptance Criteria (`R38-WAL-BOUNDS` / `AC38-WAL-BOUNDS`)

1. **`S50-AC-1` (Explicit `PRAGMA wal_autocheckpoint` Across All Writable Connections):**
   - Define `pub(crate) const STANDARD_WAL_AUTOCHECKPOINT_PAGES: i64 = 1_000;` and `WalReplicationMode::wal_autocheckpoint_pages(self) -> i64` (`Standard => 1_000`, `ExternalLitestream => 0`) in `src/rust/crates/fathomdb-engine/src/runtime_configuration.rs`.
   - Unconditionally apply `connection.pragma_update(None, "wal_autocheckpoint", wal_replication_mode.wal_autocheckpoint_pages())` immediately after `PRAGMA journal_mode = WAL` on:
     - the primary writer connection (`open.rs:3422-3430`), AND
     - every runtime/projection connection (`open_runtime_connection` in `connection_runtime.rs:252-254`, covering `ProjectionDispatcher`, `ProjectionWorker`, and `RuntimeProbe`).
   - Do **not** change `open_runtime_connection`'s signature or call count (`scripts/tests/slice65_managed_connection_owners.py` `EXPECTED_CALLS` and `CLASSIFIED_CALL` remain exact) and do **not** touch `apply_perf_experiment_writer_pragmas` ordering.
   - Verify via `ConnectionPragmaWitness` (`FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST`) that `wal_autocheckpoint == 1000` on `writer`, `projection_dispatcher`, and `projection_worker` in `Standard` mode, and `== 0` in `ExternalLitestream` mode.

2. **`S50-AC-2` (Coordinated Post-`drain()` WAL Checkpoint — Safe Under `open_readonly`, `ExternalLitestream`, `EmbedderChoice::None`, `maintenance_admission`, and `wal_attribution`):**
   - Factor `Engine::drain(&self, timeout_ms: u64)` in `src/rust/crates/fathomdb-engine/src/runtime_lifecycle.rs`:
     - **Quiescence safety (`P1-1`):** Keep `let _operation = self.ensure_open()?;` at the top of public `Engine::drain` so `maintenance_admission::Operation` remains held across **both** `drain_projections_only` and `coordinate_post_drain_wal_checkpoint` (preventing concurrent `close()` or `begin_erasure_maintenance()` from entering quiescence/teardown while the post-drain checkpoint holds `self.connection` or mutates `busy_timeout`).
     - Extract `pub(crate) fn drain_projections_only(&self, timeout_ms: u64) -> Result<(), EngineError>` (which keeps its own `let _operation = self.ensure_open()?;` for direct internal callers — safe via same-thread nested `OPERATIONS` re-entry in `maintenance_admission.rs:48-49`), `if self.is_readonly { return Ok(()); }`, and the existing projection readiness / `wait_for_workers_idle` / `wait_for_idle` wait (preserving `EmbedderRequired` and `Scheduler` error semantics identically).
     - Route internal pre-mutation / pre-erasure projection barriers — `drain_for_non_embedding_mutation` (`runtime_lifecycle.rs:119`), `freeze_projection_for_erasure` (`erasure.rs:689-718`), and `run_rebuild` (`projection_rebuild.rs:72`) — through `self.drain_projections_only(...)` so internal callers about to open a write transaction or run erasure's own `wal_checkpoint(TRUNCATE)` never perform redundant checkpoints or perturb pre-erasure `-wal` state / `projection_drain` metrics.
     - Public `Engine::drain(&self, timeout_ms: u64)` holds `_operation`, short-circuits `if self.is_readonly { return Ok(()); }`, captures `let started = Instant::now();`, executes `self.drain_projections_only(timeout_ms)?;`, and invokes `self.coordinate_post_drain_wal_checkpoint(timeout_ms, started);` on **every** successful writable return path — explicitly covering the early-return `self.runtime_embedder.is_none() && readiness.pending_count == 0` branch flagged in [`slice-20/carbon-review.md`](../slice-20/carbon-review.md).
   - Implement `Engine::coordinate_post_drain_wal_checkpoint(&self, timeout_ms: u64, started: Instant)` in `src/rust/crates/fathomdb-engine/src/wal_runtime.rs` (placed strictly **after** line `892` so `binding_connection_inventory_for_test` remains immediately adjacent to `checkpoint_at_rest_for_test`, with zero `"Connection::open("` substrings anywhere in non-test code or comments per `scripts/tests/windows_wal_attribution_ci_job.py:997,1919-1925`):
     - **Fast-path skips (zero SQLite locks):** Immediately return if `self.closed.load(Ordering::SeqCst)`, `self.is_readonly`, `self.resolved_config.wal_replication_mode != WalReplicationMode::Standard`, `timeout_ms == 0`, or `Duration::from_millis(timeout_ms).saturating_sub(started.elapsed()).is_zero()`.
     - **Non-blocking writer mutex:** Use `self.connection.try_lock()` (never blocking `drain(timeout_ms)` if a concurrent writer thread holds `self.connection`). If `WouldBlock`, `Poisoned`, or `None`, emit `tracing::debug!(target: "fathomdb::wal_checkpoint", ...)` and return without failing `drain()`.
     - **Shared `PASSIVE` helper (`P2-1` + blast-radius improvement):** Share one `pub(crate) fn run_wal_checkpoint_passive_raw(conn: &Connection) -> Result<(u32, u32, u32), EngineError>` helper (used by both `wal_runtime.rs` and `day2_ops.rs:254`) that runs `PRAGMA wal_checkpoint(PASSIVE)` inside `connection_runtime::internal_debt_probe(|| ...)`, decodes `(i64, i64, i64)` clamping negative values (`(0, -1, -1)` when no WAL is attached under `rusqlite/fallible_uint`) via `.max(0) as u32`, and treats `SqliteFailure(DatabaseBusy | DatabaseLocked)` as non-fatal busy `(1, 0, 0)` in coordinated callers (while `day2_ops.rs` preserves its `EngineError::Storage` mapping on hard SQLite failures).
     - **Step 1 (`PASSIVE`):** Run `PASSIVE`, record `last_backfilled_wal_bytes` / reset `dirty_bytes_since_backfill` whenever `busy == 0 && checkpointed_frames == log_frames` (full backfill observed), emit structured `tracing::debug!(target: "fathomdb::wal_checkpoint", trigger = "post_drain", mode = "passive", busy, log_frames, checkpointed_frames, elapsed_us)`, and increment internal atomic diagnostic counters (`CoordinatedWalCheckpointMetrics`).
     - **Step 2 (Unpinned-only `busy_timeout(0)` `RESTART` escalation):** Define `pub(crate) const POST_DRAIN_WAL_RESTART_THRESHOLD_FRAMES: u32 = STANDARD_WAL_AUTOCHECKPOINT_PAGES as u32;` (`1_000` frames). Escalate to `PRAGMA wal_checkpoint(RESTART)` **only when ALL of the following hold**:
       1. `busy == 0`,
       2. `checkpointed_frames == log_frames` (zero **pre-tail** frames pinned; note a reader pinned at the WAL tail `aReadMark[1..4] == mxFrame` while `nBackfill < mxFrame` still allows 100% `PASSIVE` backfill and is handled safely by `busy_timeout(0)` `RESTART` below),
       3. `log_frames > POST_DRAIN_WAL_RESTART_THRESHOLD_FRAMES`, AND
       4. `!Duration::from_millis(timeout_ms).saturating_sub(started.elapsed()).is_zero()`.
     - **Symmetric `busy_timeout` save/restore via RAII guard:** Read current `PRAGMA busy_timeout` (`previous: i64`) inside `internal_debt_probe`, set `conn.busy_timeout(Duration::ZERO)`, and hold an RAII `BusyTimeoutRestoreGuard<'a>` whose `Drop` unconditionally restores `conn.busy_timeout(Duration::from_millis(u64::try_from(previous.max(0)).unwrap_or(0)))` inside `internal_debt_probe` (even on `busy != 0`, `DatabaseBusy`/`DatabaseLocked`, error, or unwind). Execute `PRAGMA wal_checkpoint(RESTART)` inside `internal_debt_probe` decoding `(i64, i64, i64)` with `.max(0) as u32`, mapping `SqliteFailure(DatabaseBusy | DatabaseLocked)` cleanly to `busy = 1` (swallowing busy cleanly without failing `drain()`), updating `last_backfilled_wal_bytes` / resetting `dirty_bytes_since_backfill` on clean `RESTART` (`busy == 0`), and emitting structured `tracing::debug!(target: "fathomdb::wal_checkpoint", trigger = "post_drain", mode = "restart", busy, log_frames, checkpointed_frames, elapsed_us)`.
     - **Hard safety & isolation invariants:**
       - Never touch `self.wal_attribution` (`checkpoint_begin`, `checkpoint_event`, `set`), guaranteeing zero pollution of erasure-only `wal_attribution` counters and preserving every Slice 65 / `windows-wal-attribution` assertion (`P7-04`).
       - Wrap every housekeeping `PRAGMA` (`PASSIVE`, `busy_timeout`, `RESTART`) in `internal_debt_probe` so host lifecycle subscribers (`AC-005a/b`, `AC-008`) receive zero spurious `ProfileRecord` or `SlowStatement` callbacks.
       - Never fail a completed `drain()` when a checkpoint returns `busy != 0`, `SQLITE_BUSY`/`SQLITE_LOCKED`, or `try_lock` contention; never mutate `CounterSnapshot` (`AC-004a`-locked to 7 fields).

3. **`S50-AC-3` (Outer-Loop Bulk-Ingest `PASSIVE` Checkpoint — High-Water-Safe & Never Inside `Engine::write()`):**
   - **SQLite WAL physics threshold & post-high-water storm guard (`P1-2`):**
     - Define `pub(crate) const BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES: u64 = 32 + (STANDARD_WAL_AUTOCHECKPOINT_PAGES as u64) * (4_096 + 24);` (`4_120_032` bytes = exact size of `1,000` 4 KiB WAL frames + 32-byte header, avoiding the `4,120,032 B < 4,194,304 B` dead zone).
     - Because neither `PASSIVE` nor `RESTART` shrinks `<db>-wal`'s `st_size` on disk (SQLite reuses frame `1` at offset `32` after full backfill while `st_size` remains at the prior high-water mark), track two lightweight `AtomicU64` watermarks inside `CoordinatedWalCheckpointMetrics`:
       - `last_backfilled_wal_bytes: AtomicU64` — recorded from `stat_wal_sidecar(&self.path)` whenever `PASSIVE` or `RESTART` observes full backfill (`busy == 0 && checkpointed_frames == log_frames`), and reset to `0` in `wal_checkpoint_truncate_once` when `busy == 0` (since `TRUNCATE` resets `st_size` to `0`).
       - `dirty_bytes_since_backfill: AtomicU64` — incremented by `coordinate_bulk_ingest_wal_checkpoint(estimated_batch_bytes: u64)` for each outer-loop batch/axis that actually mutated the store (estimated conservatively from serialized/written batch payload + per-row frame overhead, e.g., `rows * 512 + payload_bytes`), and reset to `0` whenever `PASSIVE` or `RESTART` observes full backfill (`busy == 0 && checkpointed_frames == log_frames`) or `TRUNCATE` succeeds.
     - Fire outer-loop `PASSIVE` **only** when:
       1. `!self.closed.load(Ordering::SeqCst)`, `!self.is_readonly`, and `self.resolved_config.wal_replication_mode == WalReplicationMode::Standard`,
       2. Lock-free `status::stat_wal_sidecar(&self.path)` (`pub(crate)`, `~1.16 µs`) returns `Ok((wal_bytes, true))` with `wal_bytes >= BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES`, AND
       3. `wal_bytes > last_backfilled_wal_bytes || dirty_bytes >= BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES` (preventing post-high-water per-batch `fsync(main.sqlite)` storms on small batches once `-wal` has already been backfilled!).
     - When triggered, acquire `self.connection.try_lock()` (non-blocking), execute `run_wal_checkpoint_passive_raw`, emit `tracing::debug!(target: "fathomdb::wal_checkpoint", trigger = "bulk_ingest", mode = "passive", wal_bytes_before = wal_bytes, busy, log_frames, checkpointed_frames, elapsed_us)`, update `last_backfilled_wal_bytes` / `dirty_bytes_since_backfill` on full backfill, and increment `bulk_ingest_passive_runs`. Never run `RESTART` or `TRUNCATE` mid-ingest, never touch `wal_attribution`, and never fail the batch on busy.
   - Invoke `self.coordinate_bulk_ingest_wal_checkpoint(batch_bytes)` strictly at the outer batch loop **after** commit and writer-mutex release:
     - `ingest.rs` (`run_extract_session`): at the end of each `documents.chunks(max_docs)` iteration only when `new_nodes` or `edge_batch` actually committed writes.
     - `consolidation.rs` (`run_consolidate_session`): at the end of each `axes` iteration only when `receipt.edges_invalidated` or `receipt.edges_superseded` advanced on that axis (skipping `"keep"`-only zero-mutation axes).
   - **Never** invoke coordinated WAL checkpointing mid-transaction or inside `Engine::write()`.
   - Store `coordinated_wal_checkpoints: CoordinatedWalCheckpointMetrics` on `Engine` (registered in `dev/tools/module-boundary-policy.txt` as `field coordinated_wal_checkpoints wal_runtime`, plus `reported wal_runtime::tests` if unit tests are added in `wal_runtime.rs`). Expose `#[cfg(any(test, feature = "test-hooks"))] #[doc(hidden)] pub fn coordinated_wal_checkpoint_stats_for_test(&self) -> CoordinatedWalCheckpointStats` on `Engine`, re-export `#[cfg(any(test, feature = "test-hooks"))] #[doc(hidden)] pub use wal_runtime::CoordinatedWalCheckpointStats;` from `fathomdb-engine/src/lib.rs`, and register `fathomdb_engine::Engine::coordinated_wal_checkpoint_stats_for_test` in `scripts/tests/fixtures/test-seam-inventory.json` (zero change to public SDK surface, `scripts/governed-surface-pin.json`, or `scripts/release/smoke/python-test-hooks-v1.json`).

4. **`S50-AC-4` (TDD RED -> GREEN Integration Suite, Cross-OS Portability, 2-Core Concurrency & CI Wiring):**
   - Add integration test target `src/rust/crates/fathomdb-engine/tests/slice50_coordinated_wal_checkpoints.rs` declared in `fathomdb-engine/Cargo.toml` with `required-features = ["operator", "test-hooks"]` (zero item-level `#[cfg(feature = ...)]` inside the test file).
   - **Cross-OS Python harness helper (`P1-3`):** Implement a `resolve_python_cmd()` helper inside the test file probing `["python", "python3"]` on `cfg!(windows)` (`["python3", "python"]` on Unix) via `Command::new(bin).args(["-c", "import sys"]).status()` and spawning provider scripts with `"-u"` (unbuffered stdio) so Tests 6 & 7 pass reliably on `windows-latest`, macOS, and Linux without hitting the Windows Store `python3.exe` alias stub.
   - **7 falsifiable real-DB / real-process integration tests:**
     1. **`s50_explicit_wal_autocheckpoint_standard_and_litestream`:** Verifies `ConnectionPragmaWitness` records `wal_autocheckpoint == 1000` on `writer`, `projection_dispatcher`, and `projection_worker` in `Standard` mode, and `== 0` in `ExternalLitestream` mode.
     2. **`s50_post_drain_early_return_no_embedder_zero_wal_attribution_pollution`:** Opens `EmbedderChoice::None` (`Standard`), writes rows (`< 1,000` pages), verifies non-vacuous SQLite oracle (copying `main.sqlite` alone and opening `?immutable=1` lacks the new rows before `drain()`), calls `drain(5_000)` hitting the `runtime_embedder.is_none() && pending_count == 0` early-return branch, and asserts: (a) raw `main.sqlite` copy now contains `100%` of committed rows, (b) `post_drain_passive_runs == 1`, (c) `wal_attribution_checkpoint_records_for_test().is_empty()`, and (d) subsequent writes + `drain(0)` skip checkpointing (`post_drain_passive_runs` unchanged and new rows stay uncheckpointed in `-wal` only).
     3. **`s50_post_drain_restart_escalation_and_busy_timeout_symmetry` (`P2-1` 3-step handover):** Observes writer `PRAGMA busy_timeout` (default `5_000 ms`, or sets a distinct non-zero value e.g. `2_500 ms` via a small `#[cfg(any(test, feature = "test-hooks"))]` helper):
        - Step A: Early reader `R1` pins WAL at an early frame (`BEGIN DEFERRED` + `SELECT`) while writer commits `> 1,200` WAL frames (`> POST_DRAIN_WAL_RESTART_THRESHOLD_FRAMES`). `drain(5_000)` runs `PASSIVE` (`checkpointed_frames < log_frames`), skips `RESTART` (`post_drain_restart_runs == 0`), does not block, and leaves `busy_timeout` unchanged.
        - Step B: While `R1` still holds `nBackfill < mxFrame`, an `open_readonly` reader `R2` starts a `BEGIN DEFERRED` + `SELECT` pinning the WAL tail (`aReadMark[1..4] == mxFrame`). Release `R1`. Now `drain(5_000)` runs `PASSIVE` (backfilling `100%`, `checkpointed_frames == log_frames > 1_000`) -> escalates to `busy_timeout(0)` `RESTART` -> collides with `R2`'s `WAL_READ_LOCK(1..4)`, yields `busy == 1` in `<< 500 ms` (`post_drain_restart_runs == 1`, `post_drain_restart_busy_runs == 1`), does not fail `drain()`, and restores `busy_timeout` symmetrically!
        - Step C: Release `R2`. Call `drain(5_000)` -> completes unpinned `RESTART` (`post_drain_restart_runs == 2`, `post_drain_restart_busy_runs == 1`), restores `busy_timeout` symmetrically, `main.sqlite` copy contains `100%` of rows, and subsequent writes restart at frame `1` cleanly.
     4. **`s50_bulk_ingest_1k_10k_steady_state_wal_bounds_within_ac018` (`P2-2` debug-safe timeouts):**
        - Runs `100`-vector `AC-018` latency check with `drain(5_000)` asserting `elapsed <= 2 s`.
        - Runs real `10k` bulk ingest (`4 × 2,500`-row waves in `250`–`500`-row `write()` chunks with `0`-sleep `DeterministicEmbedder` (`384`-d) and `drain(30_000)` per wave so debug builds on `taskset -c 0,1` / `windows-latest` / `macos-15-intel` never exhaust drain budget), asserting: (a) immediately after each wave's `drain`, an `?immutable=1` copy of `main.sqlite` alone contains `100%` of committed canonical + vector rows (`0` uncheckpointed frames, closing `0.8.36`'s `16.20 MiB` uncheckpointed post-drain gap), and (b) across Waves 2–4, steady-state `-wal` byte size remains strictly bounded (does not ratchet linearly with total ingested rows, stays well below `64 MiB` warning threshold and well below `6×` main DB).
     5. **`s50_concurrent_open_readonly_child_and_drain_nonblocking`:** Spawns a real child process using `Engine::open_readonly` (continuous queries + pinned read snapshot) alongside writer bulk ingest + `drain(5_000)`, asserting `drain()` never blocks or fails, `open_readonly` observes live committed writes, and post-unpin `drain()` checkpoints cleanly.
     6. **`s50_external_litestream_suppresses_post_drain_and_bulk_ingest_checkpoints` (`P2-2` unpinned-first proof):** Under `WalReplicationMode::ExternalLitestream` + `ExplicitMaintenance`:
        - Phase A (**unpinned** — proving suppression is genuine rather than masked by an external reader): run `> 4 MiB` multi-batch `ingest_with_extractor` + `consolidate_with_provider` + `drain(5_000)`, asserting `post_drain_passive_runs == 0`, `post_drain_restart_runs == 0`, `bulk_ingest_passive_runs == 0`, `0` WAL salt resets, and `0` post-seed rows leaked into an `?immutable=1` copy of `main.sqlite` alone.
        - Phase B (**pinned**): attach a real child-process `BEGIN DEFERRED` external WAL reader across `drain(5_000)` + `close()`, asserting WAL salt and `-wal` preservation.
     7. **`s50_outer_loop_ingest_and_consolidate_passive_never_in_write` (`P1-2` + `P1-3`):**
        - First confirms direct `Engine::write()` batches produce `0` coordinated checkpoints (`post_drain_passive_runs == 0 && bulk_ingest_passive_runs == 0`).
        - Exercises real multi-batch `ingest_with_extractor` and `consolidate_with_provider` (via `resolve_python_cmd()` `-u` provider script): holds a transient reader while crossing `BULK_INGEST_WAL_CHECKPOINT_THRESHOLD_BYTES` (`4,120,032` B), releases reader before final batch(es) -> asserts `bulk_ingest_passive_runs >= 1`, `post_drain_restart_runs == 0`, and full backfill into `main.sqlite`; then runs multiple small subsequent batches + `"keep"`-only consolidation axes while `-wal` remains `>= 4,120,032` B and asserts `bulk_ingest_passive_runs` does **not** increment on every small/no-op batch (proving the post-high-water `fsync` storm guard!).
   - **Concurrency & cross-OS CI wiring (`P2-3`):**
     - Add `slice50_coordinated_wal_checkpoints` to `scripts/check-low-core-concurrency.sh` default `targets=(...)` and update `scripts/tests/test_check_low_core_concurrency.sh` Arm 2 in lockstep.
     - Add `binary(slice50_coordinated_wal_checkpoints)` to `.config/nextest.toml` `serial-contended` override.
     - Wire `--test slice50_coordinated_wal_checkpoints` into `.github/workflows/ci.yml` Windows (`windows-wal-attribution`, line `2038`) and macOS (`native-artifact-runtime-validation`, line `2349`), and fix the latent `--features operator` -> `--features "operator test-hooks"` mismatch on those two lines (which already invoke `--test slice40_day2_ops`, whose `Cargo.toml` requires `["operator", "test-hooks"]`).

5. **`S50-AC-5` (Lockstep Internal Design & Interface Docs):**
   - Update in the same slice:
     - `dev/design/engine.md` (document explicit `PRAGMA wal_autocheckpoint = 1000` vs `0` in `ExternalLitestream`, coordinated post-`drain()` `PASSIVE` + unpinned `busy_timeout(0)` `RESTART`, outer-loop bulk-ingest `PASSIVE` with post-high-water storm guard, bump `target_release: 0.8.38` & `date`),
     - `dev/interfaces/contracts/open-config.md` (document `Standard` explicit `wal_autocheckpoint = 1000` + cross-language `drain(timeout)` coordinated checkpoint contract across Rust/SDK/Python/TypeScript, explicitly noting `timeout == 0` — including Python's default `drain(timeout_s=0)` readiness poll — `open_readonly`, and `ExternalLitestream` skip checkpointing per `Nit-1`),
     - `dev/interfaces/rust.md` (document `Engine::drain` coordinated non-blocking checkpoint, `timeout_ms == 0` skip, and `ExternalLitestream` suppression),
     - `dev/design/perf-gates.md` (document `AC38-WAL-BOUNDS` coordinated WAL checkpoint steady-state footprint gate alongside `AC-017`/`AC-018`).
   - Keep `public_docs_target_release` omitted from `release-state-0.8.38.json`, keep `scripts/governed-surface-pin.json` unchanged (`107`/`64`), and keep `python3 scripts/check-public-doc-truth.py` green.

## 2. Blast Radius & Explicit Non-Goals

- **Rust crate (`fathomdb-engine` only):** `src/{runtime_configuration,open,connection_runtime,runtime_lifecycle,wal_runtime,day2_ops,status,ingest,consolidation,erasure,projection_rebuild,lib}.rs`, `Cargo.toml`, new `tests/slice50_coordinated_wal_checkpoints.rs`.
- **Policy, scripts & CI:** `dev/tools/module-boundary-policy.txt`, `scripts/tests/fixtures/test-seam-inventory.json`, `scripts/check-low-core-concurrency.sh`, `scripts/tests/test_check_low_core_concurrency.sh`, `.config/nextest.toml`, `.github/workflows/ci.yml`.
- **Docs:** `dev/design/{engine,perf-gates}.md`, `dev/interfaces/contracts/open-config.md`, `dev/interfaces/rust.md`.
- **Explicit Non-Goals:**
  - Zero public SDK/Python/TS/CLI/MCP API surface changes (`scripts/governed-surface-pin.json`, `CounterSnapshot`, and `python-test-hooks-v1.json` stay untouched).
  - Never add `PRAGMA journal_size_limit`, never run `PRAGMA wal_checkpoint(TRUNCATE)` in `drain()` or bulk ingest, and never run checkpoints inside `Engine::write()`.
  - Zero retrieval, ranking, embedder, reranker, or CUDA `13.0` scope (`seq-445`).
  - Do not flip `public_docs_target_release` or `0.8.37` public docs (Slice `60`).

## 3. Verification Gate (Slice 50)

- TDD RED -> GREEN on:
  - `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice50_coordinated_wal_checkpoints`
  - `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice20_open_readonly_locking --test durability_open_path --test slice40_day2_ops --test slice40_stage1_replication_gdpr --test perf_gates`
  - `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --lib wal_attribution_`
- 2-core constrained concurrency stress:
  - `bash scripts/check-low-core-concurrency.sh --target slice50_coordinated_wal_checkpoints --iterations 3`
- Policy, CI, and doc guards:
  - `bash scripts/check-module-boundaries.sh`
  - `python3 scripts/tests/slice65_managed_connection_owners.py`
  - `python3 scripts/tests/test_slice140_test_seam_boundary.py`
  - `bash scripts/tests/test_check_low_core_concurrency.sh`
  - `python3 scripts/check-test-target-coverage.py`
  - `bash scripts/tests/test_windows_wal_attribution_ci_job.sh`
  - `bash scripts/tests/test_native_artifact_runtime_validation.sh`
  - `bash scripts/tests/test_nextest_config_selectors.sh`
  - `bash scripts/tests/test_verify_ci_timeout_budget.sh`
  - `python3 scripts/tests/test_ci_proportional_routing.py`
  - `python3 scripts/check-sdk-surface-parity.py`
  - `bash scripts/check-governed-surface-pin.sh`
  - `python3 scripts/check-public-doc-truth.py`
  - `bash scripts/agent-lint-md.sh`
  - `cargo clippy --locked --offline -p fathomdb-engine --all-targets -- -D warnings`
  - `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings`
  - `actionlint`
