---
title: FathomDB 0.8.36 Slice 20 Plan — Engine Test Consolidation & nextest Repair
status: APPROVED
target_release: 0.8.36
slice: 20
date: 2026-12-07
---

# Slice 20 Plan — Engine Test Consolidation & `nextest` Repair (`0.8.36`)

## 1. Slice Prep — Goals, Non-Goals & Prerequisites

- **Goals (`R36-01`, `R36-03`):**
  1. Consolidate all **8** empirically verified pure, unpinned,
     process-isolation-safe standalone integration-test binaries under
     `src/rust/crates/fathomdb-engine/tests/*.rs` into thematic grouped crates
     (`4` into existing groups + `4 -> 1` into new `slice30_d_suite`), reducing
     standalone engine binaries from **`83 -> 75`** (grouped crates `14 -> 15`,
     total engine integration binaries `97 -> 90`, total workspace test targets
     `235 -> 228`, `36 -> 33` feature-complete-only, net **`-7`** linked
     binaries), while preserving exact `#[test]` bijection (`3,296` workspace
     nextest tests before == `3,296` after; plus exact
     `slice30-observer,test-hooks` bijection) and green
     `scripts/check-test-target-coverage.py` under default parallel
     `cargo test --test <group>`, `--serial`, and `cargo nextest`.
  2. Repair the **3** dead `serial-contended` selectors in `.config/nextest.toml`
     (`S5-P3`: replace zero-match `test(low_core)`, `test(tc29)`, `test(tc72)`
     with 5 verified live selectors matching `37` default-run tests + `8`
     `#[ignore]` tests) and add a permanent fast-tier contract test
     `scripts/tests/test_nextest_config_selectors.sh` (wired into
     `scripts/agent-test.sh`) preventing dead `binary(...)` or `test(...)`
     selectors from returning.
  3. Record the live `TC-74` CI streak on `main` (`gh run list --repo
     fathomadb/fathomdb --branch main --workflow ci.yml --limit 8` measured
     **`0 / 5`** consecutive green runs on `2026-12-07`: latest push in progress,
     prior `0.8.35` push failed). Per `dev/design/release.md` (`>= 5` consecutive
     green bar), **hold** the atomic 6-file `TC-74` `--nextest` default flip /
     `rust-workspace-race-report` retirement until `main` achieves `5 / 5`.
  4. Update `src/rust/crates/fathomdb-engine/tests/README.md`,
     `docs/contributing/index.md`, `dev/plans/0.8.36/scope.md`, and regenerated
     `docs/generated/contributor-map.md` (`S6-P3`).
- **Non-Goals & Empirically Verified Standalone Exclusions:**
  - Do **not** weaken `check_grouped_test_isolation` in
    `scripts/lib/test_targets.py` (`set_var`, `remove_var`, `configure_runtime`,
    `set_current_dir`) while `--serial` and `cargo test --test <group>` run in
    one OS process.
  - **Bucket (b) `configure_runtime(Performance)` audit (`14` files):** Direct
    source inspection of all `14` unpinned `Performance`-only files confirmed:
    - **`10` files** open a raw `rusqlite::Connection::open(...)` before
      `Engine::open(...)` / migration / recovery inside a single test or helper
      (`compatibility`, `pr_g1_tokenizer_recall`, `provenance_mandatory`,
      `slice20_migrate_38_to_39`, `slice40_day2_ops`,
      `slice40_projection_generation`, `slice50_migrate_37_to_38`,
      `slice75_schema26_upgrade`, `slice95_visibility_coalescing`,
      `truncate_wal`), so removing `configure_runtime(Performance)` causes
      deterministic `RuntimeConfigurationError::TooLate` under both
      `cargo nextest` and `--serial`.
    - **`4` files** mix raw-SQL `Connection::open(...)` tests with `Engine::open`
      tests in the same binary (`pr_g0_identity`, `pr_g3_read_collection`,
      `pr_g8_dangling_edges`, `tc57_governed_write_race`), so removing
      `configure_runtime(Performance)` causes order-dependent
      `RuntimeConfigurationError::TooLate` under single-process `--serial` /
      `cargo test` whenever a raw-SQL test runs before an `Engine::open` test.
    - All `14` therefore remain standalone while `--serial` and
      `check_grouped_test_isolation` remain intact.
  - **Process-wide invariant targets kept standalone (`5` files):** Direct audit
    confirmed these 5 files use file-local mutexes to guard process-wide OS/test
    state and would race sibling modules under default parallel
    `cargo test --test <group>`:
    - `slice90_runtime_matrix.rs` (scans process-wide `/proc/self/task` for
      `fathomdb-{embed,projec,reader}` thread counts)
    - `slice50_logical_export_and_rebuild.rs` (asserts process-wide
      `/proc/self/fd` and `/proc/self/task` deltas)
    - `slice15b_search_validity_recall.rs` (asserts process-wide
      `clock_reads_for_test()` delta)
    - `snippet_search.rs` & `snippet_cost_receipt.rs` (share process-wide
      `take_slice71_search_statement_trace_for_test()` buffer)
  - **Script-/experiment-pinned & crate-root targets kept standalone:**
    - `slice40_status_performance.rs` (pinned by `experiments/scale_02_slice40.py`
      for source SHA-256 verification, `--test slice40_status_performance` build,
      and unfiltered `--ignored` execution)
    - `slice90_embed_dispatch.rs` (uses crate-root `#[path = "../src/..."]` with
      `crate::callback` imports)
    - `reader_pool.rs`, `perf_gates.rs`, `eu5b_lockflip.rs`,
      `slice40_status_cache.rs`, `slice41_frozen_read_stability.rs`,
      `tc76_vec0_long_metadata_delete.rs`, all **20** Bucket (d) external/process
      harnesses (including `slice30_d_overlap.rs`), and all **5** Bucket (a)
      governance/security targets.
  - Zero production engine/schema/SDK logic changes; zero edits to
    `dev/plans/release-state-0.8.35.json` or `STATUS-0.8.35.md`.
- **Prerequisites:** Slice 10 closed on `dev/0.8.36` (`a0ffea7d1`).

## 2. Requirements & Acceptance Criteria

- **Requirements:** `R36-01` (exact `#[test]` bijection + `-7` linked engine
  integration test binaries with every remaining standalone binary justified by
  a verified isolation or external-pin invariant) and `R36-03` (repaired
  `.config/nextest.toml` + fast-tier anti-regression gate + bar-gated `TC-74`
  status).
- **Acceptance criteria:**
  1. Exact `#[test]` bijection:
     - `cargo nextest list --workspace --message-format oneline` count after ==
       `3,296` (baseline before Slice 20).
     - `cargo test --locked -p fathomdb-engine --no-default-features --features slice30-observer,test-hooks --test slice30_d_suite -- --list`
       test count equals the exact sum of pre-consolidation
       `slice30_d_{commit,observer,seed,state}`.
  2. `python3 scripts/check-test-target-coverage.py` exits `0` reporting **`228`
     targets** (`33` feature-complete only; zero matrix drift, zero isolation
     violations).
  3. Every `.config/nextest.toml` override selector **individually** matches
     `>= 1` live workspace test via
     `cargo nextest list --workspace -E <selector>`, and
     `scripts/tests/test_nextest_config_selectors.sh` passes (including its
     negative self-test rejecting dead selectors `low_core`, `tc29`, `tc72`;
     wired into `scripts/agent-test.sh` `fast` tier with green tier-totality).
  4. All 4 affected grouped crates pass under **default parallel**
     `cargo test --test <group>`, **serial** `cargo test --jobs 1 -- --test-threads=1`,
     and `cargo nextest run` (`op_hooks_suite`, `test_hooks_core`,
     `test_hooks_search_eval`, and release `slice30_d_suite` under
     `--no-default-features --features slice30-observer,test-hooks`), plus full
     `CARGO_PROFILE_DEV_DEBUG=0 bash scripts/test-rust-workspace.sh --nextest`
     passes with `0` flakes.
  5. `scripts/tests/test_slice140_test_seam_boundary.py`,
     `scripts/agent-lint-shell.sh`, `scripts/agent-lint-md.sh`,
     `scripts/agent-lint-docs.sh`,
     `python3 scripts/generate-public-docs.py --check`, `mkdocs build --strict`,
     and `scripts/check-agent-test-tier-totality.sh` all exit `0`.

## 3. Workstreams

### WS-1: Pure Unpinned Standard-Feature Consolidation (`4` files -> existing groups, `-4` binaries)

1. **`tests/op_hooks_suite/` (`required-features = ["operator", "test-hooks"]`, `+2` modules):**
   - Move `tests/slice135_persistent_provider.rs` ->
     `tests/op_hooks_suite/slice135_persistent_provider.rs`; remove inner
     `#![cfg(debug_assertions)]` and register
     `#[cfg(debug_assertions)] mod slice135_persistent_provider;` in
     `tests/op_hooks_suite/main.rs` (preserving release-mode exclusion).
   - Move `tests/slice50_refusal_baseline.rs` ->
     `tests/op_hooks_suite/slice50_refusal_baseline.rs` (remove redundant inner
     `#![cfg(all(feature = "test-hooks", feature = "operator"))]`, already
     required by `op_hooks_suite`).
2. **`tests/test_hooks_core/` (`required-features = ["test-hooks"]`, `+1` module):**
   - Move `tests/slice20_graph_evidence.rs` ->
     `tests/test_hooks_core/slice20_graph_evidence.rs`.
3. **`tests/test_hooks_search_eval/` (`required-features = ["test-hooks"]`, `+1` module):**
   - Move `tests/tc68_probe_fingerprint_cache.rs` ->
     `tests/test_hooks_search_eval/tc68_probe_fingerprint_cache.rs` (and update
     the doc comment in `tests/test_hooks_search_eval/vector_equivalence_probe.rs:227`
     if needed).
4. **Manifest & inventory lockstep:**
   - Remove the 3 obsolete standalone `[[test]]` stanzas from
     `src/rust/crates/fathomdb-engine/Cargo.toml` (`slice135_persistent_provider`,
     `slice20_graph_evidence`, `tc68_probe_fingerprint_cache`;
     `slice50_refusal_baseline` was auto-discovered).
   - Update moved caller paths for those 3 targets in
     `scripts/tests/fixtures/test-seam-inventory.json`.

### WS-2: `slice30_d_*` Consolidation (`4 -> 1`, `-3` binaries) & Bucket (b) Audit Record

1. Create `src/rust/crates/fathomdb-engine/tests/slice30_d_suite/main.rs`
   registering `mod slice30_d_commit;`, `mod slice30_d_observer;`,
   `mod slice30_d_seed;`, and `mod slice30_d_state;`.
2. Move `tests/slice30_d_{commit,observer,seed,state}.rs` into
   `tests/slice30_d_suite/`; update the two relative `#[path = "..."]` attributes
   in `slice30_d_seed.rs` from `../examples/slice30_d_measure/` to
   `../../examples/slice30_d_measure/`. Keep `tests/slice30_d_overlap.rs`
   standalone.
3. Replace the 4 standalone `[[test]]` stanzas in
   `src/rust/crates/fathomdb-engine/Cargo.toml` with one `slice30_d_suite`
   stanza (`required-features = ["slice30-observer", "test-hooks"]`).
4. Update `scripts/agent-test.sh` lines `554–556` to invoke
   `--test slice30_d_suite --test slice30_d_overlap`, and regenerate
   `docs/generated/contributor-map.md`
   (`python3 scripts/generate-public-docs.py --write`).
5. Record the exact Bucket (b) (`10` per-test pre-engine `Connection::open` +
   `4` mixed-binary `--serial` ordering) and process-wide invariant (`5` files)
   standalone criteria in `src/rust/crates/fathomdb-engine/tests/README.md` and
   `dev/plans/0.8.36/slice-20/status.md`.

### WS-3: `.config/nextest.toml` Repair, Contract Test, `TC-74` Disposition & Docs (`S5-P3`, `S6-P3`, `S7-P6`)

1. **Contract test first (RED):** Add executable
   `scripts/tests/test_nextest_config_selectors.sh` validating `.config/nextest.toml`:
   - Parses all `binary(<name>)` and `test(<needle>)` selectors across every
     `[[profile.*.overrides]]` filter expression.
   - Resolves every `binary(<name>)` against all workspace test targets via
     `scripts/lib/test_targets.py` (covering cross-crate targets such as
     `fathomdb-mcp::hints_overhead`).
   - Synthesizes static Nextest test paths (`<module_path>::<fn_name>`) across
     all workspace crates (`src/` inline `#[cfg(test)] mod` trees, `tests/*.rs`,
     and `tests/<group>/<mod>.rs` `#[test]` / `#[tokio::test]` / `proptest!`
     items, stripping comments) and asserts every `test(<needle>)` matches
     `>= 1` synthesized test path (correctly matching
     `physical_maintenance::tests::`, `slice82_telemetry`,
     `slice83_availability`, `slice38_w12_`, etc.).
   - Includes a negative self-test against a temp fixture proving dead needles
     (`test(low_core)`, `test(tc29)`, `test(tc72)`) and nonexistent binaries
     fail closed.
   - Register it in `scripts/agent-test.sh` (`fast` tier
     `test-ci-workflow-contracts`).
2. **Repair `.config/nextest.toml` (GREEN):** Replace
   `test(low_core) | test(tc29) | test(tc72)` in the `serial-contended`
   override with:
   `binary(lifecycle_observability) | test(t_s34_dump_mutations_lock_held_exits_71) | test(undeclared_after_concurrent_drop_) | test(tc90_) | test(tc91_)`.
   Preserve all 4 live `binary(...)` overrides (`slice100_interruption`,
   `hints_overhead`, `perf_gates`, `erasure_completeness`) which all remain
   standalone.
3. **`TC-74` disposition:** Hold the 6-file `--nextest` default flip /
   `rust-workspace-race-report` retirement because `main` is at `0 / 5`
   consecutive green CI runs (`< 5` bar); record this status in
   `dev/plans/0.8.36/slice-20/status.md`.
4. **Docs (`S6-P3`):**
   - Update `src/rust/crates/fathomdb-engine/tests/README.md` with updated
     counts (`90` engine binaries: `75` standalone + `15` grouped crates,
     including `slice30_d_suite`), the raw-`Connection::open`-first
     `configure_runtime` split, and the process-wide invariant rule
     (`/proc/self/{fd,task}`, `clock_reads_for_test`,
     `take_slice71_search_statement_trace_for_test`).
   - Add a concise pointer in `docs/contributing/index.md` under
     `## Change a behavior` linking via full repository URL
     (`https://github.com/fathomadb/fathomdb/blob/main/src/rust/crates/fathomdb-engine/tests/README.md`,
     matching lines `11–13`) to the engine grouped-vs-standalone test layout.

## 4. TDD & Proportional Verification Plan

- **RED → GREEN:**
  1. Write `scripts/tests/test_nextest_config_selectors.sh` and run it against
     the unmodified `.config/nextest.toml` — confirm RED on `test(low_core)`,
     `test(tc29)`, and `test(tc72)`.
  2. Record pre-consolidation counts: `3,296` workspace nextest tests, `235`
     workspace test targets, and exact pre-consolidation
     `slice30_d_{commit,observer,seed,state}` test count.
  3. Implement WS-1, WS-2, and WS-3.
- **Verification commands:**
  - `bash scripts/tests/test_nextest_config_selectors.sh`
  - Individual `cargo nextest list --workspace -E <selector> --message-format oneline`
    on every selector in `.config/nextest.toml` (all `>= 1`)
  - Exact `#[test]` bijection check (`3,296 == 3,296` workspace nextest tests;
    exact `slice30_d_suite` release test count match)
  - `python3 scripts/check-test-target-coverage.py` (`228` targets, `33`
    feature-complete-only, `0` isolation violations)
  - `cargo clippy -p fathomdb-engine --tests --features operator,test-hooks -- -D warnings`
  - `cargo clippy -p fathomdb-engine --tests --no-default-features --features slice30-observer,test-hooks -- -D warnings`
  - Both default parallel AND serial (`--jobs 1 -- --test-threads=1`) execution
    of all 4 affected grouped crates (`op_hooks_suite`, `test_hooks_core`,
    `test_hooks_search_eval`, and release `slice30_d_suite`)
  - Full `CARGO_PROFILE_DEV_DEBUG=0 bash scripts/test-rust-workspace.sh --nextest`
  - `python3 scripts/tests/test_slice140_test_seam_boundary.py`
  - `bash scripts/check-agent-test-tier-totality.sh`
  - `python3 scripts/generate-public-docs.py --check`
  - `bash scripts/agent-lint-shell.sh`, `./scripts/agent-lint-md.sh`,
    `./scripts/agent-lint-docs.sh`, and `mkdocs build --strict`
- **Review gate:** Independent read-only `ROLE_REVIEWER` (`Model: "pro"`)
  adversarial plan review (now) and adversarial diff review (before closing
  Slice 20), both returning `VERDICT: APPROVE`.
