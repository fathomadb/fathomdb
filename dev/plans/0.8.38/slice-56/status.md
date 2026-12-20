# FathomDB 0.8.38 — Slice 56 Status (`FUZZ-AND-STATEFUL-MODEL-TESTING`)

- **Branch / Worktree:** `feat/0.8.38-s56` (`/mnt/data/worktrees/fathomdb-0.8.38-s56`, base `4841fd6e4`)
- **Spec:** `dev/plans/0.8.38/slice-56/plan.md` (`APPROVED`)
- **State:** Implementation, fuzz campaigns, multi-thousand-case stateful campaigns, TDD defect closure, and all Section 5 governance gates **PASS**. Ready for independent Gemini Carbon Medium code review.

## 1. Standalone `fuzz/` Workspace & libFuzzer ASan Campaigns

All `14` libFuzzer targets (`5` new + `2` expanded + `7` existing) live exclusively in standalone `fuzz/Cargo.toml` (`[workspace]`, `publish = false`, zero `[patch]`/`[replace]`/`git =`). Root `rust-toolchain.toml` (`1.95.0`) and `Cargo.lock` are unchanged. `ac32_fuzz_01` verifies zero fuzz dependencies in all shipping crates and non-empty committed corpora for all `14` targets.

All `7` Slice 56 targets were built and executed under `cargo +nightly-2026-08-21 fuzz run` with `-max_total_time=45 -rss_limit_mb=4096` and `ASAN_OPTIONS=detect_leaks=0` (standard ASan leak-detector suppression for benign static SQLite/Tokio caches while retaining full ASan heap/stack/use-after-free/OOB instrumentation). `fuzz/artifacts/` is clean (`0` crash artifacts).

| Target | Plan ID | Exec Runs | Coverage (`cov`) | Features (`ft`) | Wall Time | Crashes | Committed Corpus (`fuzz/corpus/<target>/`) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| `fuzz_stage1_wal_lifecycle` | `F56-1` | 140 | 12,462 | 32,361 | 58 s | 0 | 6 files (59 B) |
| `fuzz_readonly_admission_sidecars` | `F56-2` | 2,600 | 7,146 | 12,250 | 46 s | 0 | 6 files (46 B) |
| `fuzz_mcp_config_and_roots` | `F56-3` | 1,984 | 8,833 | 16,528 | 46 s | 0 | 6 files (679 B) |
| `fuzz_mcp_jsonrpc` | `F56-3` | 614,892 | 4,730 | 11,571 | 46 s | 0 | 7 files (610 B) |
| `fuzz_mcp_session_lifecycle` | `F56-4` | 325 | 33,099 | 78,275 | 51 s | 0 | 6 files (46 B) |
| `fuzz_cli_doctor_and_config` | `F56-5` | 43,147 | 13,345 | 22,208 | 46 s | 0 | 6 files (111 B) |
| `fuzz_export_and_open_recovery` | `F56-6` | 2,654 | 8,832 | 16,255 | 46 s | 0 | 8 files (306 B) |
| **Total** | **7 targets** | **665,742** | — | — | **339 s** | **0** | **45 seeds (1,857 B)** |

## 2. Multi-Thousand-Case Stateful & Randomized Campaigns

Committed defaults are CI-fast (`<= 60 s` per suite). High-volume Slice 56 campaigns executed **7,950 stateful/randomized cases** across Rust, Python, and TypeScript with `0` failures.

| Suite | Plan ID | Default CI-Fast Run | High-Volume Campaign | High-Volume Duration | Failures |
| --- | --- | --- | --- | ---: | ---: |
| `fathomdb-engine::slice56_stateful_models` (`prop_m56_1_stage1_wal_replication_and_gdpr_oracle`) | `M56-1` | 12 cases (all 3 props + 2 unit tests: `~6 s`) | `PROPTEST_CASES=1000` (1,000 cases) | 279.54 s | 0 |
| `fathomdb-engine::slice56_stateful_models` (`prop_m56_1_consumer_write_actuate_lifecycle_erasure_and_frozen_read`) | `M56-1` | 12 cases | `PROPTEST_CASES=1000` (1,000 cases) | 433.04 s | 0 |
| `fathomdb-engine::slice56_stateful_models` (`prop_m56_1_bitemporal_and_multi_compartment_isolation`) | `M56-1` | 12 cases | `PROPTEST_CASES=1000` (1,000 cases) | 473.14 s | 0 |
| `fathomdb-mcp::slice56_stateful_mcp` | `M56-2` | 16 cases (`2.19 s`) | `PROPTEST_CASES=1000` (1,000 cases) | 150.80 s | 0 |
| `fathomdb-cli::slice56_cli_boundary_fuzz` | `M56-3` | 1,200 parse cases + binary contract (`0.31 s`) | 1,200 randomized CLI parse cases + binary JSON/cursor/check/exit-71 contract | 0.31 s | 0 |
| `src/python/tests/test_slice56_hypothesis_boundaries.py` | `M56-4` | 25 boundary / 8 stateful (`4.55 s`) | `HYPOTHESIS_MAX_EXAMPLES=1000` (250 stateful + 1,000 window + 1,000 mode = 2,250 examples) | 119.13 s | 0 |
| `src/ts/tests/slice56-randomized-boundaries.test.ts` | `M56-4` | 60 cases (`16.04 s`) | `FATHOMDB_S56_TS_CASES=500` (500 cases) | 150.50 s | 0 |
| **Total** | **M56-1..4** | **All `<= 60 s`** | **7,950 cases** | — | **0** |

## 3. Verified Product Defect Found & Fixed (Strict TDD RED -> GREEN)

### Defect #1: Actuation Receipt Reload & GDPR `erase_source` Fail With `EngineError::Storage` After Superseding a Legacy `PreparedWrite::Node`

- **Discovery:** Surfaced by `M56-1` (`prop_m56_1_stage1_wal_replication_and_gdpr_oracle`) when `Engine::write` (`PreparedWrite::Node`) was followed by `Engine::actuate` (`PutCanonicalNode` on the same `logical_id`), then byte-identical `actuate` replay or `Engine::erase_source`.
- **Root Cause:** Legacy `PreparedWrite::Node` / `PreparedWrite::Edge` rows receive an engine-generated synthetic artifact revision ID `_fdb:r:<64-lowercase-hex>` (`src/rust/crates/fathomdb-engine/src/write_commit.rs`). When `Engine::actuate` supersedes that legacy node, it legitimately records that `_fdb:r:<64-hex>` ID in `_fathomdb_actuation_receipts.affected_revision_ids_json` and `_fathomdb_actuation_receipt_source_refs` (`ref_kind = 'artifact_revision_id'`). On subsequent receipt reload (`actuate` replay or `erase_source` receipt redaction), `actuation.rs` validated those IDs with `stored_artifact_revision_id_is_valid`, which rejects the reserved `_fdb:` prefix — causing deterministic `Err(EngineError::Storage)`.
- **TDD RED:** Added deterministic stable regression test `slice56_m56_1_actuate_superseding_legacy_write_preserves_replay_and_erasure` in `src/rust/crates/fathomdb-engine/tests/slice56_stateful_models.rs`; confirmed RED failure (`byte-identical actuate replay must succeed: Storage`, and prior `erase_source => Err(Storage)`).
- **Fix (zero retrieval-code scope):** Added `stored_legacy_artifact_revision_id_is_valid` (exact `_fdb:r:` + 64 lowercase ASCII hex digits) and `receipt_artifact_revision_id_is_valid` in `src/rust/crates/fathomdb-engine/src/actuation.rs`, applied strictly to `affected_revision_ids` and `"artifact_revision_id"` source refs in `load_receipt` / `validate_source_refs`. Caller-owned `"source_revision_id"` and `dependency.rs::stored_artifact_revision_id_is_valid` remain strictly caller-only.
- **TDD GREEN & Regression Verification:**
  - `slice56_m56_1_actuate_superseding_legacy_write_preserves_replay_and_erasure` -> **PASS**
  - `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --lib actuation` -> **7/7 PASS** (`4.99 s`)
  - Post-fix `fuzz_stage1_wal_lifecycle` 45 s ASan campaign -> **PASS** (`140` runs, `0` crashes)
  - Post-fix `prop_m56_1_stage1_wal_replication_and_gdpr_oracle` `PROPTEST_CASES=1000` -> **PASS** (`1,000/1,000`, `279.54 s`)

## 4. Narrow Test Seam & Non-Shipping Isolation

- Added narrow `#[cfg(feature = "test-seams")]` idle-eviction trigger (`Registry::expire_idle_now` in `src/rust/crates/fathomdb-mcp/src/registry.rs`, `Adapter::expire_idle_for_test` in `src/rust/crates/fathomdb-mcp/src/lib.rs`) for `F56-4` / `M56-2` deterministic idle-reap testing.
- Verified clean under `python3 scripts/tests/test_slice140_test_seam_boundary.py` (`OK`) and `fathomdb-mcp::manifest` (`4/4 PASS`, confirming zero `rmcp` references outside `edge.rs`/`main.rs`).
- Verified zero item-level `#[cfg(feature = ...)]` and zero `"skip"`/`"PENDING"` tokens in `slice56_stateful_models.rs`, `slice56_stateful_mcp.rs`, and `slice56_cli_boundary_fuzz.rs`.

## 5. Section 5 Governance & Verification Gate Receipts

All gates executed inside checkout `/mnt/data/worktrees/fathomdb-0.8.38-s56` with checkout-owned `.venv` (noneditable wheel built via `bash scripts/setup-python-owned.sh --build`) and checkout-owned `src/ts/node_modules`:

| Gate Command | Exit Code | Result |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | PASS |
| `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings` | 0 | PASS |
| `cargo clippy --locked --offline -p fathomdb-mcp --all-targets -- -D warnings` | 0 | PASS |
| `cargo clippy --locked --offline -p fathomdb-cli --all-targets -- -D warnings` | 0 | PASS |
| `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice50_fuzz_regressions --test slice56_stateful_models` | 0 | PASS (`7/7` + `5/5`, `ac32_fuzz_01` asserts all `14` targets + corpora) |
| `cargo test --locked --offline -p fathomdb-mcp --test manifest --test slice50_fuzz_regressions --test slice56_stateful_mcp` | 0 | PASS (`4/4` + `2/2` + `1/1`) |
| `cargo test --locked --offline -p fathomdb-cli --test slice56_cli_boundary_fuzz --test operator_cli` | 0 | PASS (`2/2` + `35/35`) |
| `.venv/bin/ruff check src/python/tests/test_slice56_hypothesis_boundaries.py` | 0 | PASS |
| `.venv/bin/pyright src/python/tests/test_slice56_hypothesis_boundaries.py` | 0 | PASS (`0 errors, 0 warnings`) |
| `.venv/bin/python -m pytest -o pythonpath= -v src/python/tests/test_slice56_hypothesis_boundaries.py` | 0 | PASS (`3/3`) |
| `cd src/ts && npm run typecheck && npx tsc -p tsconfig.json && node --test dist/tests/slice56-randomized-boundaries.test.js` | 0 | PASS (`1/1`) |
| `python3 scripts/check-test-target-coverage.py` | 0 | PASS (`251` targets) |
| `bash scripts/tests/test_nextest_config_selectors.sh` | 0 | PASS (`245` binaries, `4033` static test paths) |
| `python3 scripts/tests/test_slice140_test_seam_boundary.py` | 0 | PASS |
| `bash scripts/check-module-boundaries.sh` | 0 | PASS (`193` modules, `33` governed) |
| `python3 scripts/check-sdk-surface-parity.py` | 0 | PASS (`107` signed members / `64` canonical ops) |
| `bash scripts/check-governed-surface-pin.sh` | 0 | PASS |
| `bash scripts/check-release-smoke-sdk-compile.sh` | 0 | PASS |
| `bash scripts/agent-lint-md.sh` | 0 | PASS |
| `bash scripts/check-release-state-views.sh` | 0 | PASS (`21` generated blocks) |

## 6. `FIX-1` Code-Review Remediation Receipts

All `6` findings (`2 P1 / 2 P2 / 2 Nit`) plus the randomized-schedule improvement from `carbon-s56-code`'s review of `75106aa05` were implemented and re-verified:

- **`P1-1` (`slice56_stateful_models.rs`):** Added real `MTP-L1` atomic `invalidate` actuation batch (`PutDerivedEdge(..., t_invalid: Some(...))` closing a semantic `mms_relates` edge between active `mms_entity` nodes + `TransitionLifecycle(adopted_memory, LifecycleState::Deleted, Some("invalidated"))`), verifying `graph_neighbors`/`graph_expand`/`read_get` skip the closed edge and deleted memory, plus both negative refusal guards (`LifecycleRefused` on stale `expected_current_revision_id` and `ReferenceUnavailable` on in-batch endpoint deletion per `slice38_strict_endpoints`). Added real `MTP-L2` `refresh_source` chunk-retirement step superseding `sr-refresh-*` + `2..=4` derived `utf8_bytes` `k-v1-*` chunks with v2 `PutCanonicalNode` + replacement `k-v2-*` chunks, asserting non-empty `closure_operation_ids`, `0` hits for retired `OLDCHUNKTOKEN*` in `search_with_evidence`, verbatim `utf8_bytes` span resolution for `NEWCHUNKTOKEN*`, and `assert_dpi_clean(&db)`.
- **`P1-2` (`slice56_stateful_models.rs`):** Split `MTP-T2` into two separate write batches (`ge-1` in batch 1 -> record `cursor_after_batch_1` -> `3 ms` sleep -> wall-clock `mid_epoch_ms` -> `3 ms` sleep -> `ge-2` in batch 2 -> `post_epoch_ms`), asserting `graph_expand` at `valid_as_of = t2 + 100` with both `.with_as_of_epoch_ms(mid_epoch_ms)` and `.with_as_of_write_cursor(cursor_after_batch_1)` sees only `g-early`, while `.with_as_of_epoch_ms(post_epoch_ms)` sees both `g-early` and `g-late`, plus typed `GraphExpansionError` (`GraphSeedInvalid` / `GraphSeedUnavailable`) on empty/missing seeds. Updated `MTP-T3` to seed all `4` groups (`(a)` persistent `valid_until: None`, `(b)` active future `now + 10_000`, `(c)` within-grace `grace_cut + 100`, `(d)` grace-expired `grace_cut - 100`), asserting `crossed_boundary_since` includes `(d)` and excludes `(a)`, `(b)`, and `(c)`.
- **`P2-1` (`slice56_cli_boundary_fuzz.rs`):** Steps `5` (live writer `.lock`) and `6` (live reader-only `.rlock`, testing `--unbounded --json`) now assert the exact `6`-field `MTP-O1` exit-`71` JSON contract on `doctor data-plane-integrity` (`schemaVersion`, `status == "error"`, `verb == "data-plane-integrity"`, `code == "FDB_DATA_PLANE_INTEGRITY"`, `reason == "inspection_not_quiescent"`, `fieldPath == "/dbPath"`) as well as structured `status`/`verb`/`code` fields on `doctor compact --json`.
- **`P2-2` (`slice56_stateful_mcp.rs` & `fuzz_mcp_session_lifecycle.rs`):** Tracked `selected_store: Option<&str>` on successful `use_store` and randomly omitted `"store"` on matching follow-up tool calls, plus explicit Topology B `use_store("hosted_ro") -> use_store("rw_a")` followed by omitted-`"store"` `search(SECRET_CANARY)` / `fetch("l:secret-b")` asserting `AC32-MCP-SAFETY-04` non-disclosure.
- **`Nit-1` (`slice56_stateful_models.rs`):** Extended `slice56_m56_1_actuate_superseding_legacy_write_preserves_replay_and_erasure` to supersede both a legacy `PreparedWrite::Node` (`PutCanonicalNode`) and a legacy `PreparedWrite::Edge` (`PutDerivedEdge`) in one batch, asserting `2` synthetic `_fdb:r:` IDs, byte-identical replay, and `erase_source` (`nodes_excised >= 2`, `edges_excised >= 2`).
- **`Nit-2` (`fathomdb-mcp/src/lib.rs`):** Documented `# Panics` (requires an active Tokio runtime context) on `Adapter::expire_idle_for_test`.
- **Improvement (`slice56_stateful_models.rs`):** Parameterized Properties `2` and `3` with randomized schedules (`extra_chunks in 2..=4`, `interleave_additive`, `run_refresh_before_correct`, `do_extra_replay`, `extra_noise_nodes in 0..=3`, `query_order_flip`).

| `FIX-1` Verification Command | Exit Code | Result |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | PASS |
| `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings` | 0 | PASS |
| `cargo clippy --locked --offline -p fathomdb-mcp --all-targets -- -D warnings` | 0 | PASS |
| `cargo clippy --locked --offline -p fathomdb-cli --all-targets -- -D warnings` | 0 | PASS |
| `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice50_fuzz_regressions --test slice56_stateful_models` | 0 | PASS (`7/7` + `5/5`, `6.30 s`) |
| `PROPTEST_CASES=200 cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice56_stateful_models -- prop_m56_1_consumer_write_actuate_lifecycle_erasure_and_frozen_read prop_m56_1_bitemporal_and_multi_compartment_isolation` | 0 | PASS (`2/2`, `400` cases, `106.94 s`) |
| `cargo test --locked --offline -p fathomdb-mcp --test manifest --test slice50_fuzz_regressions --test slice56_stateful_mcp` | 0 | PASS (`4/4` + `2/2` + `1/1`, `2.29 s`) |
| `PROPTEST_CASES=200 cargo test --locked --offline -p fathomdb-mcp --test slice56_stateful_mcp` | 0 | PASS (`1/1`, `200` cases, `31.91 s`) |
| `cargo test --locked --offline -p fathomdb-cli --test slice56_cli_boundary_fuzz --test operator_cli` | 0 | PASS (`2/2` + `35/35`, `0.92 s`) |
| `ASAN_OPTIONS=detect_leaks=0 CARGO_NET_OFFLINE=true cargo +nightly-2026-08-21 fuzz run fuzz_mcp_session_lifecycle ... -- -max_total_time=30 -rss_limit_mb=4096` | 0 | PASS (`209` runs in `31 s`, cov `33,431`, ft `78,217`, `0` crashes) |
| `python3 scripts/tests/test_slice140_test_seam_boundary.py` | 0 | PASS |
| `python3 scripts/check-test-target-coverage.py` & `bash scripts/tests/test_nextest_config_selectors.sh` | 0 | PASS |
| `bash scripts/agent-lint-md.sh` & `bash scripts/check-release-state-views.sh` | 0 | PASS |
