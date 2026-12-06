# Slice 45 Plan — `VERIFICATION-HARDENING`

**Goal:** Implement and verify all 6 approved pre-1.0 verification hardening harnesses (`R35-08`, `HITL-04`) against the frozen `0.8.34`/`0.8.35` surface without altering production engine/CLI behavior or adding new Cargo feature flags.

## Slice Prep (Goals, Non-Goals & Prerequisites)

- **Non-Goals:** Zero production behavior changes to `Engine::import` (`.import.part` `TargetExists` fail-closed semantics remain frozen), zero new Cargo feature flags, zero fuzz dependencies in workspace crates, zero raw `.sqlite`/`.bin`/`.jsonl`/archive artifacts under `dev/plans/**` (`check-dev-hygiene.sh`).
- **Prerequisites & Host Capabilities:**
  - `windchill3` has `/dev/fuse` + setuid `/usr/bin/fusermount3` (usable unprivileged outside `NoNewPrivs=1` sandboxes; `unshare -Ur -m` is blocked by AppArmor userns restriction, `/dev/loop-control` is `root:disk`).
  - `windchill3` has dated nightly toolchains (`nightly-2026-08-21` etc., no bare `nightly` alias) and `cargo-fuzz 0.13.2`.
  - **Jetson Orin (`10.83.10.13`)** (`Orin (nvgpu), 540.5.0`, `aarch64`, `tegra-pool`, cached offline BGE weights) is the active CUDA venue for Item 1 (`windchill3` RTX 3090 CUDA is excluded pending unscheduled reboot).
  - Locksteps: `scripts/lib/test_targets.py --write-matrix` -> `scripts/test-feature-matrix.toml`, `scripts/test-skip-allowlist.toml`, `scripts/check-agent-test-tier-totality.sh`, `scripts/tests/test_agent_test_tiers.sh`, `fathomdb-engine/tests/slice50_fuzz_regressions.rs`, and `shellcheck` (`scripts/agent-lint-shell.sh`).

## Architecture & Verification Design (`R35-08` — 6 Harnesses)

1. **Item 1 — Real `CandleBgeEmbedder` + Tegra CUDA Concurrent `Engine::backup()` / `Engine::compact()` (`slice45_gpu_backup_compact.rs`):**
   - Standalone `fathomdb-engine/tests/slice45_gpu_backup_compact.rs` with `required-features = ["embed-cuda", "operator"]` (updated in `scripts/test-feature-matrix.toml`), marked `#[ignore = "requires Tegra/CUDA hardware and pre-warmed offline BGE weights; run explicitly on Jetson Orin"]` and registered in `scripts/test-skip-allowlist.toml` (`ignored-by-design`) so `test-feature-complete.sh` stays green.
   - Pre-seeds deleted/purged rows (`auto_vacuum == 2`, `freelist_before > 0`), forces `EffectiveEmbedDevice::Cuda` + `tegra-pool` `status="private"`, and overlaps `Engine::backup()` + `Engine::compact(max_pages)` **while** BGE CUDA projection batches are actively draining, asserting `pages_reclaimed > 0`, `Engine::check_integrity`, and `verify_export_file` / backup open cleanly.
2. **Items 2 & 4 — Unprivileged Userspace `/dev/fuse` Fault-Injection & Non-`hard_link` Harness (`scripts/tests/test_slice45_fuse_enospc_hardlink.py` + `slice45_hardening_fuse`):**
   - Self-contained zero-external-dependency userspace FUSE v7 passthrough daemon in Python `ctypes` speaking `/dev/fuse` over `_FUSE_COMMFD` via `/usr/bin/fusermount3` (no `sudo`, no `fusepy`/`libfuse3-dev`, no `unshare`/`loopback`).
   - **Item 2 (`ENOSPC`):** Tests `fathomdb migrate` (both `statvfs` preflight rejection AND mid-write/DDL `ENOSPC` when `statvfs` reports sufficient space then write fails with `ENOSPC`), `Engine::backup()` (via standalone `fathomdb-engine/tests/slice45_hardening_fuse.rs`), `fathomdb export`, and `fathomdb import` — verifying atomic fail-closed cleanup and zero source DB corruption.
   - **Item 4 (Non-`hard_link` fallback):** Returns `EPERM` and `EOPNOTSUPP` on `FUSE_LINK` while driving real `Engine::backup(&fuse_mount/backup.sqlite)` (`promote_file_no_clobber` in `day2_ops.rs:466`), verifying the copy+rename fallback produces a valid, integrity-clean backup.
   - `slice45_hardening_fuse.rs` uses `required-features = ["operator"]` (updating `scripts/test-feature-matrix.toml` if needed via `scripts/lib/test_targets.py --write-matrix`), marks its test(s) `#[ignore = "driven by scripts/tests/test_slice45_fuse_enospc_hardlink.py"]`, and registers `ignored-by-design` entries in `scripts/test-skip-allowlist.toml`. The Python harness uses an isolated `CARGO_TARGET_DIR` (or prebuilt binary env override) and invokes `cargo test -p fathomdb-engine --features operator --test slice45_hardening_fuse -- --ignored --exact --nocapture`.
   - Gated in `scripts/agent-test.sh` under **`heavy`** (`_AGENT_NEXT_SUITE_GROUP="heavy-slices"`, with `scripts/tests/test_agent_test_tiers.sh` updated) via `run_tier_maybe_suite` checking Linux + `/dev/fuse` + `/usr/bin/fusermount3` + `NoNewPrivs == 0` (runs live on bare-metal `windchill3`).
3. **Item 3 — `SIGKILL` Mid-`fathomdb import` Recovery (`src/rust/crates/fathomdb-cli/tests/slice45_import_sigkill.rs`):**
   - Spawns `fathomdb import` on a multi-thousand-row `logical-export/v2` archive, polls for `<new_db>.import.part` creation/growth, and sends `SIGKILL` via `std::process::Child::kill()` (no `libc` dev-dep, cross-platform).
   - Verifies `<new_db>` is NOT promoted, direct retry on `<same_new_db>` while `.import.part` remains fails closed with `TargetExists` (frozen behavior), and retry to a clean target path (or after removing `.import.part*`) succeeds + passes `fathomdb doctor check-integrity`.
4. **Item 5 — `cargo-fuzz` Targets (`fuzz_logical_export_v2`, `fuzz_integrity_cursor_v1`) & Regressions:**
   - Gate `DataPlaneIntegrityCursorV1` decode/forge helpers behind `#[cfg(all(feature = "operator", feature = "test-hooks"))]` (matching `mod data_plane_integrity_cursor;` in `fathomdb-engine/src/lib.rs:63`), and expose `logical-export/v2` USTAR/NDJSON seams behind `#[cfg(any(test, feature = "test-hooks", feature = "operator"))]`.
   - Add `fuzz_logical_export_v2` (raw USTAR/NDJSON + structured v2 archive modes) and `fuzz_integrity_cursor_v1` (raw token + MAC-valid `fdbdpi1` structured mode) in `fuzz/Cargo.toml` + `fuzz/fuzz_targets/` with seed corpora under `fuzz/corpus/<target>/`, update `fathomdb-engine/tests/slice50_fuzz_regressions.rs:170-183`, and run bounded `RUSTUP_TOOLCHAIN=nightly-2026-08-21 cargo fuzz run ... -- -max_total_time=15` (dynamically selecting installed dated nightly).
   - Wire `fuzz/` `cargo check` into `scripts/agent-typecheck.sh` using an isolated temp manifest/lockfile directory and isolated `CARGO_TARGET_DIR` (so `fuzz/Cargo.lock` and `fuzz/target/` are never created in the checkout) with `--offline` (gracefully skipping outside CI if `libfuzzer-sys`/`arbitrary` are absent from the local Cargo cache).
5. **Item 6 — Stateful Client-App Lifecycle Soak (`scripts/tests/test_slice45_lifecycle_soak.sh`):**
   - Shell harness passing `shellcheck` (`scripts/agent-lint-shell.sh`) using an isolated `CARGO_TARGET_DIR` (or prebuilt binaries) that chains `fathomdb` CLI (`migrate`, `export`, `import`), Rust `fathomdb-sdk` example/helper (`embed`, `Engine::backup`, `compact`), `fathomdb-mcp` stdio JSON-RPC, and a `fathomdb-inspector` example/test helper (invoking `OwnedWorker::spawn` / `crate::process::BUILD` so `INSPECTOR_BUILD`, fd `3`, sibling dirs, and exact 6-var `env_clear()` are satisfied natively) across repeated restarts. Optional Python SDK leg runs only when `fathomdb` is already importable in the active Python environment (never assuming a prebuilt wheel in `verify-heavy-slices`).
   - Supports `--smoke` (bounded ~10s, wired into `scripts/agent-test.sh` `--tier=heavy --group=heavy-slices` + `scripts/tests/test_agent_test_tiers.sh`) and `--soak` (extended qualification run).

## Acceptance Criteria (`R35-08`)

- All 6 `R35-08` harnesses implemented and verified:
  - Item 1 (`slice45_gpu_backup_compact`) passes on **Jetson Orin (`10.83.10.13`)** (`--features embed-cuda,operator -- --ignored --exact --nocapture`).
  - Items 2 & 4 (`test_slice45_fuse_enospc_hardlink.py` + `slice45_hardening_fuse`) pass on bare-metal `windchill3` (`/dev/fuse` + `/usr/bin/fusermount3`, `NoNewPrivs == 0`).
  - Item 3 (`slice45_import_sigkill.rs`) passes in `cargo test -p fathomdb-cli`.
  - Item 5 (`fuzz_logical_export_v2`, `fuzz_integrity_cursor_v1`, `slice50_fuzz_regressions.rs`) passes 15s nightly fuzz runs + isolated offline `fuzz/` `cargo check` + `-Dwarnings` clean under `scripts/agent-typecheck.sh` for all `#[cfg(all(feature = "operator", feature = "test-hooks"))]` seams.
  - Item 6 (`test_slice45_lifecycle_soak.sh --smoke`) passes `shellcheck` and `--tier=heavy --group=heavy-slices`.
- `scripts/agent-lint.sh`, `scripts/agent-typecheck.sh`, `scripts/check-test-target-coverage.py`, `scripts/check-agent-test-tier-totality.sh`, and `scripts/agent-test.sh` pass cleanly.

## TDD & Verification Plan

1. **WS-1 (`SIGKILL`, `cargo-fuzz` seams/targets, `slice45_gpu_backup_compact.rs`, `test-feature-matrix.toml` / `test-skip-allowlist.toml`):** Write failing tests/targets first, implement seams, verify `cargo test`, `cargo check --manifest-path fuzz/Cargo.toml`, `RUSTUP_TOOLCHAIN=nightly-2026-08-21 cargo fuzz run` (15s each), and run `slice45_gpu_backup_compact` on **Jetson Orin (`10.83.10.13`)**.
2. **WS-2 (Userspace `/dev/fuse` `ENOSPC` + `EPERM`/`EOPNOTSUPP` harness, `test_slice45_lifecycle_soak.sh`, `agent-test.sh` / `agent-typecheck.sh` wiring):** Write harness tests, verify bare-metal FUSE `ENOSPC` + `EPERM`/`EOPNOTSUPP` fallback + `--smoke` lifecycle soak + `shellcheck`, update `test_agent_test_tiers.sh`, and run full `scripts/agent-lint.sh`, `scripts/agent-typecheck.sh`, `scripts/check-test-target-coverage.py`, and `scripts/check-agent-test-tier-totality.sh`.
3. **Review Gate:** Carbon adversarial code review (`VERDICT: APPROVE`) before closing Slice 45.
