---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 60
status: COMPLETE
target_release: 0.8.38
date: 2026-12-21
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 60

## 1. Plan Review (`carbon-s60-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-60/plan.md` on `dev/0.8.38` @ `be9ecef54` (Round 1) -> `324892ff1` (`FIX-1`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `4` P2, `2` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit; execution tip folded cleanly into `APPROVED` plan)
- **Key pre-execution catches (`9 / 9` resolved in `FIX-1`):**
  1. **`P1-1` (Verified `current-owner-authority.json` witnesses):** Replaced non-existent `database_lock.rs` and `slice50_wal_checkpoints.rs` with verified `open.rs`, `status.rs`, `wal_runtime.rs`, `slice20_open_readonly_locking.rs`, `slice40_stage1_replication_gdpr.rs`, `slice50_coordinated_wal_checkpoints.rs`, and `fathomdb-mcp/tests/{readonly,probe_3b_readonly_coexistence}.rs` (lexicographically sorted & deduplicated).
  2. **`P1-2` (Tier 3 RTX 3090 CUDA+CE contract):** Replaced Orin-only `slice31_engine_close_cuda` with live `x86_64` CUDA targets (`slice31_cuda_library_major`, `--lib ce_windows`, `slice31_cuda_pool_x86`, `slice45_gpu_backup_compact`, `--lib rerank::tests`) under `flock /tmp/fathomdb-gpu.lock`, `FATHOMDB_REQUIRE_LIVE=1`, RTX 3090 GPU0 UUID, `/usr/local/cuda-12.6` library paths, `CUDA_COMPUTE_CAP=75`, isolated `CARGO_TARGET_DIR`, and `src/python` `maturin build --features pyo3/extension-module,embed-cuda,rerank-cuda`.
  3. **`P1-3` (Complete shipped README & spec ownership):** Expanded `s60-docs-bump` ownership to `src/python-{cli,mcp}/README.md`, `src/inspector/{README,package/README,tools/README}.md`, `dev/inspector/**/*.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, and `dev/{acceptance,traceability}.md`, with explicit `SC-01`–`SC-11`, `doctor safe-export`, and `0.8.38` Inspector target prose requirements.
  4. **`P2-1`–`P2-4`, `Nit-1`–`Nit-2` & Blast-Radius Improvements:** Cited `GOVERNED_SURFACE_ALLOWLIST` (`61 -> 63` governed facade types), aligned `AC60-4` with `W60-3.3`, locked `W60-5.2`/`AC60-7` CodeQL handling to post-authorization `main`, added hand-written `STATUS-0.8.38.md:17,34` + `check-board-currency.sh --tip HEAD` + `check-release-contract-truth.py`, added `scripts/preflight.sh`, clarified omitting empty `### Removed` under `## 0.8.38`, and added residual `0.8.37` grep audit.

## 2. Code & Verification Review (`carbon-s60-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `32e3524cf..bbd4bc95f` (Round 1) -> `bbd4bc95f..9798e3211` (`FIX-1`; full stack `32e3524cf..9798e3211`, merged `--no-ff` onto `dev/0.8.38` at `ca4322e5c`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `1` P1, `2` P2, `2` Nit; zero code, test, schema, surface-pin, or version-pin issues)
- **`FIX-1` Verdict (`9798e3211`):** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)
- **Key code & documentation review catches resolved in `FIX-1` (`9798e3211`):**
  1. **`P1-1` (`WalReplicationMode::Standard` / `"standard"`):** Replaced erroneous `WalReplicationMode::Local` / `"local"` / `Local` mode with exact `WalReplicationMode::Standard` / `"standard"` / `Standard` across all 18 affected docs, `CHANGELOG.md`, `fathomdb-data-plane-architecture-v2.md`, and shipped READMEs (confirmed zero `WalReplicationMode` residuals repo-wide).
  2. **`P2-1` (`docs/inspector/**` parity reconciliation):** Removed contradictory pre-`0.8.38` "stop all writers" passages across `docs/inspector/{operations/index,ROADMAP,reference/index,releases/0.3.0}.md`, aligning all 4 pages with Slice 58-b (`5904daea5`) `Engine::open_readonly` live-writer & `0555`/snapshot coexistence while keeping Inspector `0.3.0` targeting FathomDB `0.8.38` / Schema `41`.
  3. **`P2-2` (`docs/reference/mcp.md`):** Documented `telemetry_dir` `SC-11`, `wal_replication_mode` `"standard"` + `SC-09`/`SC-10`, `SC-09` `create: true` + `"external_litestream"` refusal, and `HostedStorePolicy::with_wal_replication_mode(WalReplicationMode)`.
  4. **`Nit-1` / `Nit-2`:** Added `status` to the 9 read-only `doctor` verbs list in `docs/reference/cli.md:67-73` and updated `dev/plans/0.8.38/slice-60/status.md` with clean `FIX-1` scoped verification receipts.
- **Verified Sound via Live Read-Only Spot-Checks (all exit `0` on `9798e3211`):**
  - Audited surgical code/test commits `fd268aa89` (`test_verify_release_gates.sh` `17a`–`17c` + `tegra-pages-publication.md` `0.8.37+tegra`) and `03077bc5c` (`slice55_almost_escape_hunt.rs` `erasure_before_primary_lock_hook` race fix).
  - Confirmed `set-version.sh --check-files`, `check-version-pins.py --version 0.8.38 --expected-published 0.8.37` (`70` files), `check-public-doc-truth.py`, `check-release-contract-truth.py`, `check-design-lifecycle.py`, `check-architecture-authority.py`, `check-traceability-contracts.py`, `generate-public-docs.py --check`, `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, `check-removal-changelog.sh`, `agent-lint-md.sh`, `agent-lint-docs.sh`, `check-release-state-views.sh`, and `mkdocs build --strict` all exit `0`.
  - Confirmed all non-negotiable guardrails untouched (`SCHEMA_VERSION = 41`, `scripts/governed-surface-pin.json`, `docs/benchmarks/index.md` Track 3 hold, `dev/platform-capabilities.json` `0.8.37`, `fathomdb-embedder-api` `0.8.0`, `fathomdb-inspector` `0.3.0`, `publication_authorized: false`, `pages_publication_authorized: false`).

## 3. Hosted-CI Test-Harness Fix Review (`carbon-s60-cifix`, `gemini-4-carbon-medium`)

- **Reviewed commit:** `61cd35aed` (`ebc4c2b00..61cd35aed`, merged `--no-ff` onto `dev/0.8.38` at `ba7e02fac`)
- **Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `1` Nit informational outside diff)
- **Scope (`4` test files, `+47/-7` lines, zero production edits):**
  1. `scripts/tests/test_slice45_fuse_enospc_hardlink.py:828-833`: Allows solely the intentionally never-unlinked 0-byte `imported.sqlite.rlock` (`ADR-0.8.38 #108` Spike A `A4`) after `fathomdb import` ENOSPC while preserving strict fail-closed rejection of `imported.sqlite`, `.lock`, `.import.part`, and `-wal`/`-shm`/`-journal`.
  2. `src/rust/crates/fathomdb-cli/tests/slice57_migrate_recover_e2e.rs:212`: Calls `configure_runtime(RuntimeSqliteMode::Performance)` before raw `rusqlite::Connection::open` so `cargo nextest` process-per-test isolation does not trigger `RuntimeConfigurationError::TooLate`.
  3. `src/inspector/tests/integration/parity_0838.rs:189,323,361,418,516,578`: Calls `configure_runtime(RuntimeSqliteMode::Diagnostics)` at the top of `scenario_1`–`scenario_6` before in-process `Engine::open*`, matching all other non-ignored Inspector tests while keeping `#[ignore]` child processes in `Performance` mode (verified full `cargo nextest run --locked --offline -p fathomdb-inspector` exit `0`).
  4. `src/rust/crates/fathomdb-engine/tests/slice40_day2_ops.rs:47,56-73,80-98`: Issues `erase_source("src-conc")` at `idx == 2` after 3 concurrent writes during live `Engine::backup`, breaks cleanly on `ErasureIncomplete` while Windows `VACUUM INTO` pins the WAL, completes `erase_source("src-conc")` post-backup (with bounded 5 s `physical_admission` retry), verifies post-erasure `engine.write(...)` recovery, and retains full snapshot `check_integrity(full: true)` + `inspect_data_plane_integrity` (`0` findings).
- **Informational Nit (outside diff, no action needed):** `src/inspector/tests/integration/backup_export.rs:169` calls `seed_db_with_vectors` without pre-calling `configure_runtime(Diagnostics)` (safe under `nextest` and `--test-threads=1`).

## 4. Hosted-CI Test-Harness Fix Round 2 Review (`carbon-s60-cifix2`, `gemini-4-carbon-medium`)

- **Reviewed commit:** `93e11dbd6` (`633635ba0..93e11dbd6`, merged `--no-ff` onto `dev/0.8.38` at `45ed86e9d`)
- **Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)
- **Scope (`2` test files, `+62/-29` lines, zero production edits):**
  1. `src/rust/crates/fathomdb-engine/tests/slice55_almost_escape_hunt.rs:481-637`: Moves the post-open `-wal` unlink/replacement swap probe (directory/symlink/FIFO beneath an active `open_readonly` handle) and Unix-only `victim*` locals into `#[cfg(unix)]` (NTFS forbids unlinking an open Win32 `-wal` handle), preserving pre-open directory sidecar rejection across all 5 suffixes on Windows (`-D warnings`-clean on Windows and Unix).
  2. `src/rust/crates/fathomdb-engine/tests/slice40_reader_page_cache.rs:31-223`: Adds `settle_workers()` (`25ms`) after `cache_status_per_worker_for_test` / prior passes, a bounded 5-attempt settled warmup precondition loop, and an anti-vacuity non-spill assertion `after_heavy[heavy_reader].cache_miss > after_third[heavy_reader].cache_miss`, eliminating the rendezvous `sync_channel(0)` idle-first `try_send` skip race on 2-vCPU runners without weakening `warm_misses == vec![0; READERS]`, `used <= bound`, or `robbed.is_empty()`.

## 5. Hosted-CI Pre-Existing Test-Race Fix Review (`carbon-s60-cifix3`, `gemini-4-carbon-medium`)

- **Reviewed commit:** `f9423e3e2` (`16d726280..f9423e3e2`, merged `--no-ff` onto `dev/0.8.38` at `e9b60cebb`)
- **Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `1` pre-existing non-blocking Nit)
- **Scope (`2` test files, `+116/-72` lines, zero production edits):**
  1. `src/rust/crates/fathomdb-engine/tests/test_hooks_core/slice20c_flush_barrier.rs:76-119, 1127-1272`: Records embedded input texts in `CountingEmbedder` and replaces the racy `calls - calls_at_open == 1` delta with exact input-text counts (`SESSION2_BODY == 1`, `SESSION1_BODY == 0`, `calls >= 1`), eliminating the `open_with_embedder_for_test`-vs-projection-worker scheduling race.
  2. `src/rust/crates/fathomdb-engine/tests/op_hooks_suite/slice38_erasure_and_audit.rs:1032, 1087-1183`: Keeps the WAL `pin` held until released inside `arm_erasure_before_primary_lock_hook_for_test` with canonical 5 s `stage == "physical_admission"` retry loops (verified zero deadlock/hook-ordering hazards) and pre-configures `RuntimeSqliteMode::Performance` in `native_raw_wal_checkpoint_handles_negative_wal_counts_and_busy_writer`.
