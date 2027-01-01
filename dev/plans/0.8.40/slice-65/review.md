---
title: FathomDB 0.8.40 — Slice 65 Review & Closeout Receipt
status: APPROVED
target_release: 0.8.40
slice: 65
date: 2026-12-31
---

# Slice 65 Review & Closeout Receipt (`ALMOST-ESCAPE-HUNT-AND-SCALE-QUAL`)

- **Branch / Worktree:** `slice/0.8.40-s65` (`/mnt/data/worktrees/fathomdb-0.8.40-s65`), cut from `dev/0.8.40` @ `5da65847d`.
- **Merge SHA on `dev/0.8.40`:** `0580a61c8` (head of `slice/0.8.40-s65` at `3ff92a2a5`, 7 clean commits including `S65 FIX-1`).
- **Plan Review (`TIER_DEEP` `pro`):** `REQUEST_CHANGES` (Round 1: 4 `P1` / 6 `P2` / 4 `Nit`) -> **`APPROVE`** (Round 2, committed at `5da65847d`).
- **Independent `2× pro` Adversarial Code Review:**
  - **Code Reviewer A (`pro`, Engine Fixes, `CAR-1`, Hunt Probes & Scale Soaks):** Round 1 `REQUEST_CHANGES` (`0 P1`, `4 P2`, `5 Nit`) -> Round 2 on `3ff92a2a5` -> **`APPROVE`**.
  - **Code Reviewer B (`pro`, `fuzz/`, 2-Core Matrix, `dm-flakey` & Hard Holds):** Round 1 `REQUEST_CHANGES` (`2 P1`, `4 P2`, `3 Nit`) -> Round 2 on `3ff92a2a5` -> **`APPROVE`**.

## Delivered Commits (`5da65847d..3ff92a2a5`)

1. `fa30a9c56` — `CAR-1`: replaced unsynchronized 300ms background sleep thread in `slice90_post_probe_real_error_tests.rs` with deterministic main-thread `ReleaseGuard` explicitly calling `tx.send(())` on `release()` and `Drop`.
2. `7697ea16f` — **Discovered Defect #1 (TDD RED -> GREEN):** capped `slice71_search_statement_trace` at `4,096` with `AtomicUsize` fast-path + zero-alloc `starts_with_ascii_ci` in `search/fts_fast_path.rs`, cutting `1.1M`-row `rebuild_projections()` `VmHWM` delta `104.7×` (`+658.80 MiB -> +6.29 MiB`) and wall time `70.23s -> 44.12s`.
3. `97840517e` — `W65-1` & `W65-2`: added `src/rust/crates/fathomdb-engine/tests/slice65_almost_escape_hunt.rs` (`required-features = ["operator", "test-hooks"]`, zero item-level `#[cfg]`, covering `P65-1..P65-5` + `AGENT_LONG=1` `1M`-superseded `384`-d `ActiveOnly` GDPR soak & `1,500`-chunk cutover soak) and `src/rust/crates/fathomdb-cli/tests/slice65_almost_escape_cli.rs` (`golden-0.8.35-schema40.sqlite` real CLI `migrate --backup-dir` `40 -> 41 -> 42`).
4. `3dee07129` — `W65-3`: upgraded 4 `fuzz/` targets (`fuzz_wire_codecs`, `fuzz_export_and_open_recovery`, `fuzz_property_predicates`, `fuzz_mcp_jsonrpc`) for `0.8.40` seams (`SCHEMA_VERSION` 42, `ActivateStagedSource`, `ActiveOnly`, `include_properties`), committed 8 compact seeds (`<= 795 B`), and added deterministic `0.8.40` regressions in engine & MCP `slice50_fuzz_regressions.rs` (root `Cargo.lock` untouched).
5. `6c82587ca` — `W65-4`: expanded `scripts/check-low-core-concurrency.sh` (`13 -> 17` targets: `slice30_high_scale_graph_and_ops`, `slice40_parent_chunk_cutover`, `fathomdb-sdk:slice50_0840_parity`, `slice65_almost_escape_hunt`) and added `Scenario::ActiveOnlyCompact` (`full_active_only_compact_poweroff`, `full_active_only_compact_drop_writes`) + `OpKind::Compact` to `fathomdb-dmflakey-harness.rs` & `scripts/run-dmflakey-campaign.sh` (`16 -> 18` cases).
6. `c55a03401` — **Discovered Defect #2 (TDD RED -> GREEN):** fixed 2-core preemption race (`w30_4b_e2e_reliability_and_watermarked_status_avoids_full_scan` failing `8/10` on `cpus=0,1`) by adding bounded `25ms` `try_lock()` retry on `verify_no_external_commit_since` and dropping `connection_guard` in `write.rs` before `notify_new_work()`, restoring `10/10` on 2 cores and `3 × 17` (`51/51`) `check-low-core-concurrency.sh`.
7. `179fce889` — resolved clippy `manual_is_multiple_of` in `slice65_almost_escape_hunt.rs`.
8. `3ff92a2a5` — `S65 FIX-1`: resolved all Reviewer A `P2`s & Reviewer B `P1`/`P2`s (`retry_on_contention: false` non-sleeping `try_lock()` in write-locked `prepare_trusted_commit` while keeping 25ms retry on unlocked `status()` reads + barrier-synchronized `Primary`/`ProjectionWorker(0)` unit test; `p65_2` Part C `chunk_rows = 8` non-vacuous dead-chunk assertion; `VmRSS` delta + `>= 391` + SQL superseded count in `W65-2 #2`; pre-replay per-doc non-torn `SIGKILL` assertion in `p65_4(b.2)`; non-empty RO & collapsed torn assertions; real SHA-256 + `RegisterSourceDependency` in `fuzz_property_predicates` Mode 4; full Schema 42 column list in `fuzz_export_and_open_recovery` + `slice50_fuzz_regressions.rs` asserting `("null", "bin1_f32")`; `.expect()` + DPI in variant 10; genuinely structured `0.8.40` seeds; `test_check_low_core_concurrency.sh` coverage for all 4 new targets; cleaned `fuzz/artifacts/`).

## Evidence Separation (`$almost-escape-hunt` §3.2)

### PASS (Verified Real-Artifact Results)

- **Defects found & fixed (`2` + `CAR-1`):** `fa30a9c56` (`CAR-1` `416/416` CUDA `--lib`), `7697ea16f` (`+658.80 MiB -> +6.29 MiB` RSS leak), `c55a03401` + `3ff92a2a5` (2-core watermark `try_lock` contention fix; `5/5` post-`FIX-1` consecutive 2-core runs).
- **`W65-2 #1` `100k`/`1M`/`100k` `--release` (`slice30_high_scale_qualification`):** `hub-500 d2` `127.37 ms` (`sql_stmts=793`, `CteCap`); `hub-25000 d1` `12.45 ms/page` (`work_units=51`); watermarked `status()` `1,102.53 -> 411.78 ms` (`2.68×` speedup, `full_scans=1, incr_scans=1`); `check_integrity(full=true)` `Clean` (`VmHWM delta=0.00 MiB`); E2E external tamper caught by `status()`, `doctor`, and `check_integrity(full=true)`.
- **`W65-2 #2` `100k`-Active / `1M`-Superseded `384`-d `Bin1F32` `ActiveOnly` GDPR Soak (`--release`):** `compact(u32::MAX)` `3.82s`, `vector_chunks_compacted=391`, `pages 405,409 -> 217,023` (`46.47%` reclaimed), `VmHWM delta=0.00 MiB`; `1.1M`-row `rebuild_projections()` `44.12s`, `VmHWM delta=6.29 MiB`; streaming `4 MiB` canary scan after `PRAGMA wal_checkpoint(TRUNCATE)` proved **`0` raw `f32` vector canary bytes** & **`0` `_fathomdb_vector_chunk_attrs` canary bytes** (positive control `78,984` vec hits / `391` attr hits); `logical-export/v2` + restore preserved `ActiveOnly`, exact active search parity, `SUM(active_head_count) == 100,000`, `0` DPI findings, `check_integrity(full=true)` `Clean`.
- **`W65-2 #3` `1,500`-Chunk `ActivateStagedSource` Cutover Soak (`--release`, re-verified post-`FIX-1`):** `5` shrink/grow cycles + rollback + `erase_source` in `16.93s`, `520` concurrent `open_readonly` reads (`0` torn, `0` empty, `0` false `SoftFallback`), `fd 6 -> 6 (+0)`, `threads 2 -> 2 (+0)`.
- **Bounded `libFuzzer` (`nightly-2026-08-21`, offline, `30s` each, `0` crashes / `0` OOMs):** `fuzz_export_and_open_recovery` (`1,116` runs post-`FIX-1`), `fuzz_wire_codecs` (`21,869` runs), `fuzz_property_predicates` (`5,364` runs post-`FIX-1` with real Mode 4 cutovers), `fuzz_mcp_jsonrpc` (`100,589` runs).
- **Expanded 2-Core Concurrency (`taskset -c 0,1`):** `scripts/check-low-core-concurrency.sh` `3 × 17` (`51/51`) PASS; `scripts/tests/test_check_low_core_concurrency.sh` PASS.
- **Live RTX 3090 GPU0 CUDA `12.6` Suite (`FATHOMDB_REQUIRE_LIVE=1`):** `slice31_cuda_library_major` (`6/6`), `candle_reranker::tests` (`6/6`), `ce_windows::tests` (`7/7`), `slice31_cuda_pool_x86` (`1/1`), `slice40_catalog_and_f3_predicates` (`10/10`), `slice40_parent_chunk_cutover` (`13/13`), `op_hooks_suite slice20_superseded_vector_hygiene` (`13/13`), and full Linux CUDA feature union `fathomdb-engine --lib` (**`416/416`**) ALL PASS.
- **`dm-flakey` Harness & Self-Test:** `fathomdb-dmflakey-harness` unit tests (`14/14`), `--release` build, and `bash scripts/run-dmflakey-campaign.sh --self-test` (`cases=18`) ALL PASS.
- **Closeout Gates (at `3ff92a2a5`):** `fathomdb-engine --lib` default `381/381`; `cargo test --locked --workspace --no-run`; `slice65_almost_escape_hunt` + `slice50_fuzz_regressions` (engine & MCP) + `slice65_almost_escape_cli`; `check-test-target-coverage.py` (`272` targets); `check-sdk-surface-parity.py` (`110/66`); `check-governed-surface-pin.sh`; `slice65_managed_connection_owners.py`; `test_sdk_registry.py` (`4/4`); `agent-lint.sh`; `agent-verify.sh --tier=fast` (`56/57` pass, `1` skipped `test-surrealdb-competitive-driver`, `0` fail): ALL PASS. Zero diff on root `Cargo.lock`, `scripts/governed-surface-pin.json`, `dev/platform-capabilities.json`, and zero leftover `.scale-scratch-*` or `fuzz/{target,artifacts,Cargo.lock}` directories.

### UNAVAILABLE / NOT RUN (Explicitly Separated — Never Conflated with PASS)

1. **QEMU/KVM `dm-flakey` Live Guest VM Execution:** Base cloud image `noble-server-cloudimg-amd64.img` is not staged locally under `/mnt/data` (downloading external cloud images requires owner network authorization per `AGENTS.md` §11). Harness compilation, unit tests (`14/14`), and `--self-test` (`cases=18`) passed; compensated locally by `P65-4(b)` real cross-process `SIGKILL` mid-`compact_offline` `ActiveOnly` WAL recovery probe (`PASS`).
2. **Tegra-Only GPU Test (`slice45_gpu_backup_compact --ignored --exact gpu_tegra_bge_concurrent_backup_and_compact`):** Strictly Tegra-gated (`expected cuda_allocator report on tegra-pool build`, `scripts/test-skip-allowlist.toml:71`); runs on Jetson Orin Tegra workflow in Slice `70` / publish pipeline.
3. **Local Windows VM & Hosted 5-Platform `ci.yml`:** Scheduled for Slice `70` (`DOCS-QUALIFICATION-AND-PREPUBLISH`).
