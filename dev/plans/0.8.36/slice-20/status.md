---
title: FathomDB 0.8.36 Slice 20 Status
status: COMPLETE
target_release: 0.8.36
slice: 20
date: 2026-12-07
---

# Slice 20 Status — Engine Test Consolidation & `nextest` Repair (`0.8.36`)

## Delivered

- **WS-1 (Pure Unpinned Standard-Feature Consolidation, `-4` binaries):**
  - Moved `tests/slice135_persistent_provider.rs` (`#[cfg(debug_assertions)]`
    preserved on `mod`) and `tests/slice50_refusal_baseline.rs` into
    `tests/op_hooks_suite/`.
  - Moved `tests/slice20_graph_evidence.rs` into `tests/test_hooks_core/`.
  - Moved `tests/tc68_probe_fingerprint_cache.rs` into
    `tests/test_hooks_search_eval/`.
  - Removed the 3 obsolete standalone `[[test]]` stanzas from
    `src/rust/crates/fathomdb-engine/Cargo.toml` and updated all 10 moved caller
    paths in `scripts/tests/fixtures/test-seam-inventory.json`.
- **WS-2 (`slice30_d_*` Consolidation, `4 -> 1`, `-3` binaries & Audit Disposition):**
  - Created `tests/slice30_d_suite/main.rs` grouping `slice30_d_commit`,
    `slice30_d_observer`, `slice30_d_seed` (with `../../examples/slice30_d_measure/{provider,seed}.rs`
    `#[path]` updates), and `slice30_d_state`, keeping `slice30_d_overlap.rs`
    standalone.
  - Replaced the 4 standalone `slice30_d_*` stanzas in
    `src/rust/crates/fathomdb-engine/Cargo.toml` with `slice30_d_suite`,
    updated `scripts/agent-test.sh` (`--test slice30_d_suite --test slice30_d_overlap`),
    and regenerated `docs/generated/contributor-map.md`.
  - **Target reduction:** `fathomdb-engine` standalone binaries `83 -> 75`,
    grouped crates `14 -> 15`, total engine integration binaries `97 -> 90`
    (net `-7`), total workspace targets `235 -> 228` (`36 -> 33`
    feature-complete-only).
  - **Empirical standalone audit record:**
    - **Bucket (b) `configure_runtime(Performance)` (`14` files):** `10` files
      open a raw `rusqlite::Connection::open(...)` before `Engine::open(...)`
      within a single test/helper (`compatibility`, `pr_g1_tokenizer_recall`,
      `provenance_mandatory`, `slice20_migrate_38_to_39`, `slice40_day2_ops`,
      `slice40_projection_generation`, `slice50_migrate_37_to_38`,
      `slice75_schema26_upgrade`, `slice95_visibility_coalescing`,
      `truncate_wal`), and `4` files mix raw-SQL `Connection::open(...)` tests
      with `Engine::open` tests in the same binary (`pr_g0_identity`,
      `pr_g3_read_collection`, `pr_g8_dangling_edges`,
      `tc57_governed_write_race`). All `14` remain standalone under unmodified
      `check_grouped_test_isolation`.
    - **Process-wide invariant targets (`5` files):** `slice90_runtime_matrix`,
      `slice50_logical_export_and_rebuild`, `slice15b_search_validity_recall`,
      `snippet_search`, and `snippet_cost_receipt` guard process-wide
      `/proc/self/{fd,task}`, `clock_reads_for_test()`, or
      `take_slice71_search_statement_trace_for_test()` state and remain
      standalone to preserve default-parallel `cargo test --test <group>`
      safety.
    - **Experiment-pinned:** `slice40_status_performance.rs` remains standalone
      (pinned by `experiments/scale_02_slice40.py`).
- **WS-3 (`.config/nextest.toml` Repair, Anti-Regression Gate, `TC-74` Hold & Docs):**
  - Replaced dead `serial-contended` filters (`test(low_core)`, `test(tc29)`,
    `test(tc72)`) in `.config/nextest.toml` with 5 verified live selectors:
    `binary(lifecycle_observability)`,
    `test(t_s34_dump_mutations_lock_held_exits_71)`,
    `test(undeclared_after_concurrent_drop_)`, `test(tc90_)`, and `test(tc91_)`.
  - Added executable `scripts/tests/test_nextest_config_selectors.sh` (with
    negative self-test + cross-crate `binary(...)` and static `<mod>::<fn>`
    `test(...)` verification) and wired it into `scripts/agent-test.sh`
    (`fast` tier `test-ci-workflow-contracts`).
  - **`TC-74` live CI streak (`2026-12-07`):** `gh run list --repo
    fathomadb/fathomdb --branch main --workflow ci.yml --limit 8` reported
    **`0 / 5`** consecutive green runs (latest push in progress; prior `0.8.35`
    push failed). Held the atomic 6-file `TC-74` `--nextest` default flip /
    `rust-workspace-race-report` retirement until `main` achieves `5 / 5`.
  - Updated `src/rust/crates/fathomdb-engine/tests/README.md`,
    `docs/contributing/index.md`, and `dev/plans/0.8.36/scope.md`.

## Verification

- `bash scripts/tests/test_nextest_config_selectors.sh`: PASS (`225` binaries,
  `3634` static test paths; negative self-test rejects dead selectors)
- Individual `cargo nextest list --workspace -E <selector> --message-format oneline`:
  ALL `26 / 26` `.config/nextest.toml` selectors matched `>= 1` live workspace test
- Exact `#[test]` bijection: `3,296 == 3,296` workspace nextest tests; `7 == 7`
  `slice30_d_suite` tests
- `python3 scripts/check-test-target-coverage.py`: PASS (`228` targets; `33`
  feature-complete-only; `0` isolation violations)
- `cargo clippy -p fathomdb-engine --tests --features operator,test-hooks -- -D warnings`
  & `--no-default-features --features slice30-observer,test-hooks -- -D warnings`: PASS
- Default-parallel AND serial (`--jobs 1 -- --test-threads=1`) runs on
  `op_hooks_suite`, `test_hooks_core`, `test_hooks_search_eval`, and release
  `slice30_d_suite`: ALL PASS (`0` failures)
- `CARGO_PROFILE_DEV_DEBUG=0 bash scripts/test-rust-workspace.sh --nextest`:
  PASS (all `3,296` workspace tests + all doc-tests, `0` flakes)
- `python3 scripts/tests/test_slice140_test_seam_boundary.py`: PASS
- `bash scripts/check-agent-test-tier-totality.sh`: PASS (`70` labels, `191/194` reachable)
- `python3 scripts/generate-public-docs.py --check`, `bash scripts/agent-lint-shell.sh`,
  `./scripts/agent-lint-md.sh`, `./scripts/agent-lint-docs.sh`, `mkdocs build --strict`,
  `cargo fmt --check`: ALL PASS
- Independent read-only adversarial plan review (`Model: "pro"`): `VERDICT: APPROVE`
- Independent read-only adversarial diff review (`Model: "pro"`): `VERDICT: APPROVE` (`0` findings)
