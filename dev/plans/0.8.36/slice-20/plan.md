---
title: FathomDB 0.8.36 Slice 20 Plan (Draft) — Engine Test Consolidation & nextest Repair
status: DRAFT
target_release: 0.8.36
slice: 20
date: 2026-12-07
---

# Slice 20 Plan (Draft) — Engine Test Consolidation & `nextest` Repair (`0.8.36`)

## 1. Slice Prep — Goals, Non-Goals & Prerequisites

- **Goals (`R36-01`, `R36-03`):**
  1. Consolidate up to **27** unpinned standalone integration-test binaries
     under `src/rust/crates/fathomdb-engine/tests/*.rs` (`83 -> ~56` standalone)
     into existing thematic grouped crates (plus one grouped `slice30_d` binary
     if `scripts/agent-test.sh` updates cleanly), preserving exact `#[test]`
     bijection and green `scripts/check-test-target-coverage.py`.
  2. Repair dead `serial-contended` filters in `.config/nextest.toml` (`S5-P3`:
     replace zero-match `test(tc29)`, `test(tc72)`, `test(low_core)` with
     verified live selectors) and keep `binary(...)` rules synced with
     consolidated targets (`S7-P6`).
  3. Re-check the `>= 5` consecutive green sharded `nextest` CI bar on `main`
     (currently `2 / 5`; `0.8.35` brings it to `3 / 5`): focus Slice 20 on
     consolidation + `nextest.toml` repair, and hold the atomic 6-file `TC-74`
     `--nextest` / `rust-workspace-race-report` retirement until `main` hits
     `5 / 5` (either later in `0.8.36` or as a small post-`5 / 5` follow-up
     commit per [scope.md](../scope.md)).
- **Non-Goals:**
  - Do **not** weaken `check_grouped_test_isolation` in
    `scripts/lib/test_targets.py` for true process-global mutators (`std::env`,
    `set_current_dir`, mixed-mode `configure_runtime`), because `--serial` and
    `cargo test --test <group>` run tests in a single OS process.
  - Keep `reader_pool.rs` and `perf_gates.rs` standalone (both are pinned by
    `scripts/perf-experiments/*`, `scripts/tests/test_slice80_*`, and
    `.github/workflows/perf-canonical.yml`; `reader_pool.rs` also runs in
    release perf workflows without `debug_assertions`).
  - Keep all **20** Bucket (d) external/process-harness binaries (`current_exe`,
    `SIGKILL`, FUSE, CUDA child, `VmRSS`/`VmHWM`, `cargo tree`) and **5**
    path-pinned governance binaries standalone.
  - Zero production engine/schema/SDK logic changes.
- **Prerequisites:** Slice 10 closed on `dev/0.8.36`.

## 2. Draft Requirements, Acceptance Criteria & Architecture Fit

- **Requirements:** `R36-01` (exact `#[test]` bijection + measured link-time
  reduction) and `R36-03` (bar-gated `TC-74` retirement readiness).
- **Acceptance criteria:**
  1. `#[test]` count before == `#[test]` count after across all workspace
     features (`default`, `test-hooks`, `operator`, `debug_assertions`).
  2. `python3 scripts/check-test-target-coverage.py` exits `0` with zero
     isolation violations.
  3. Every `.config/nextest.toml` `serial-contended` selector **individually**
     matches `>= 1` live workspace test (`cargo nextest list -E <selector>`).
  4. Both `scripts/test-rust-workspace.sh --nextest` and `--serial` pass with
     `0` flakes (using `CARGO_PROFILE_DEV_DEBUG=0` for link sweeps).
  5. `src/rust/crates/fathomdb-engine/tests/README.md`, `AGENTS.md`, and
     `docs/contributing/index.md` reflect the new target counts and rules
     (`S6-P3`).

## 3. Workstreams

1. **WS-1 — Wave-1 Unpinned Pure & `slice30_d_*` Consolidation (`S5-P1`, `-14` binaries):**
   - Refactor and move `slice90_embed_dispatch` into `default_core` /
     `default_slices` (replacing crate-root `#[path = "../src/..."]` /
     `crate::callback` imports with submodule-safe paths, or keeping it
     standalone if crate-root path coupling is invasive).
   - Move `10` unpinned pure standard-feature binaries (`slice135_persistent_provider`,
     converting its inner `#![cfg(debug_assertions)]` to outer
     `#[cfg(debug_assertions)]` on the module inside `op_hooks_suite` since
     `op_hooks_suite` compiles in release too; `slice50_logical_export_and_rebuild`
     and `slice50_refusal_baseline` into `op_hooks_suite`; and `7` `test-hooks`
     files into `test_hooks_*`). Keep `reader_pool.rs` standalone.
   - Group `slice30_d_{commit,observer,seed,state}` (`4 -> 1`) and sync
     `scripts/agent-test.sh` (verify `scripts/tests/fixtures/test-seam-inventory.json`
     for any moved targets).
2. **WS-2 — Redundant `configure_runtime(Performance)` Cleanup (`S5-P2`, up to `-13` binaries):**
   - Audit each of the remaining `13` unpinned `Performance`-only
     `configure_runtime` files in Bucket (b) (keeping `perf_gates.rs`
     standalone) to confirm no raw `rusqlite` call precedes `Engine::open`.
   - Remove redundant `configure_runtime(RuntimeSqliteMode::Performance)` calls
     and migrate verified pure files into thematic grouped crates while keeping
     `check_grouped_test_isolation` strictly enforced.
3. **WS-3 — `.config/nextest.toml` Repair & Bar-Gated `TC-74` Protocol (`S5-P3`, `S7-P6`, `S6-P3`):**
   - Replace dead `serial-contended` filters (`test(tc29)`, `test(tc72)`,
     `test(low_core)`) with verified live nextest expressions (no bare `*`
     globs): `binary(lifecycle_observability)`,
     `test(t_s34_dump_mutations_lock_held_exits_71)`,
     `test(undeclared_after_concurrent_drop_)`, `test(tc90_)`, and
     `test(tc91_)`, plus sync any moved `binary(...)` names.
   - Check live `gh run list --branch main --workflow ci.yml`: **only** if
     `main` has reached `>= 5` consecutive green runs, execute the atomic
     **6-file** `TC-74` retirement (`scripts/agent-test.sh`,
     `.github/workflows/ci.yml`, `scripts/tests/test_ci_rust_workspace_gate.sh`,
     `scripts/tests/test_ci_proportional_routing.py`,
     `scripts/tests/test_agent_test_collect_all.sh`, and
     `scripts/tests/test_ci_long_job_efficiency.sh`, plus `cargo-nextest`
     preflight in `scripts/tests/test_dev_environment_tools.sh`). Otherwise
     record the current streak and defer the flip cleanly to the first
     post-`5 / 5` commit.
   - Update `src/rust/crates/fathomdb-engine/tests/README.md`, `AGENTS.md`, and
     `docs/contributing/index.md`.

## 4. TDD Implementation & Verification Plan

- **RED → GREEN:**
  - Capture exact pre-consolidation `#[test]` inventory (`cargo nextest list`)
    and run `cargo nextest list -E <selector>` individually on each current
    `.config/nextest.toml` filter to prove the 3 dead filters return `0` tests
    before fixing them and asserting `>= 1` match per selector afterward.
  - Migrate tests in small batches, running `python3 scripts/check-test-target-coverage.py`
    and `cargo nextest run -p fathomdb-engine --test <group>` after each batch.
- **Verification:** `check-test-target-coverage.py`, `cargo nextest list`
  bijection proof, individual `cargo nextest list -E <selector>` proof,
  `scripts/test-rust-workspace.sh --nextest`,
  `scripts/test-rust-workspace.sh --serial` (on consolidated groups),
  `./scripts/agent-lint.sh`, and independent read-only `ROLE_REVIEWER`
  adversarial diff review before closing Slice 20.
