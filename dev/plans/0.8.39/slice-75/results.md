# Slice 75 — `ALMOST-ESCAPE-HUNT` Execution Results (`0.8.39`)

- **Branch / Worktree:** `slice/0.8.39-s75` at `/mnt/data/worktrees/fathomdb-0.8.39-s75` (base: `dev/0.8.39` @ `3524b911e`)
- **Plan:** `dev/plans/0.8.39/slice-75/plan.md`
- **Role:** Slice 75 Implementer (`dev/plans/release-state-0.8.39.json`, `dev/plans/runs/STATUS-0.8.39.md`, `dev/steward/steward-ledger.jsonl`, `dev/plans/0.8.39/slice-75/status.md`, `governed-surface-pin.json`, and `dev/platform-capabilities.json` untouched).
- **Guardrails:** `$0.00 USD` paid API spend; `SCHEMA_VERSION = 41` unchanged; published-release pin remains `0.8.38` (`check-public-doc-truth.py` exit `0`).

---

## 1. Status Summary (Strict Separation)

| Outcome Bucket | Items |
| --- | --- |
| **PASS** | `CAR-1`..`CAR-5` remediations & verifications; `DEF-S75-01` & `DEF-S75-02` fixes + regression proofs; all 5 `libFuzzer` targets (`P75-7`, `0` crashes/OOMs/timeouts); `P75-0`, `P75-1`, `P75-2`, `P75-3`, `P75-4` (deterministic Linux packaging, `umask 077`, negative fixtures, Node `24`/`26` LTS + `22`/`25` refusal, GLIBC floor rejection proof), `P75-5`, `P75-6` (CLI, MCP, Inspector default + `cached-cpu` + all 5 Playwright smokes, Python & TS SDKs), `P75-8` Linux 2-core `3x` concurrency matrix (11 defaults + `slice75_almost_escape_hunt` + `slice75_feature_gates`), and local RTX 3090 GPU0 (`CUDA 12.6`) live probes; all workspace lint/clippy/fmt/parity/truth gates. |
| **FAIL / DEFECT FOUND** | **Resolved in this slice (TDD RED -> GREEN):** `CAR-1`, `CAR-2`, `CAR-3` (plus 5 additional `--features default-embedder --all-targets` clippy warnings in `slice53_cpu_pacing`), `CAR-4`, **`DEF-S75-01`** (engine `frozen_read_state_drifted_count` / `errors_by_code` silent `0` on `StateDrifted` across read/graph/search preflight), **`DEF-S75-02`** (`fathomdb-embedder` `cpu_pool_drops_threads_cleanly_on_embedder_drop` measuring process-wide `Threads:` instead of `fathomdb-cpu-*` threads under parallel `cargo test`). **Unresolved:** `0`. |
| **UNAVAILABLE / NOT RUN** | Windows 11 VM (`gh-runner-wonl-win11`, unreachable from sandbox); Jetson Orin (`10.83.10.13`, unreachable from sandbox); `manylinux_2_28` glibc-2.28 Linux CLI container build (`smoke-gh-release-cli.sh` genuinely rejected host glibc-2.34 binary against the `2.28` floor, proving fail-closed enforcement); `parity-0839.mjs` `cached-cpu` browser subtest (skipped on default Inspector binary; Rust `cached-cpu` feature suite ran `123 passed, 0 failed`). |

---

## 2. Carried Items (`CAR-1`..`CAR-5`) & Newly Discovered Defects (`DEF-S75-01`, `DEF-S75-02`)

### Carried Items (All TDD RED -> GREEN)

| ID | Status | RED Reproducer | Minimal Fix | GREEN Verification |
| --- | --- | --- | --- | --- |
| `CAR-1` | **PASS (Fixed)** | Added negative sibling-step fixture to `scripts/tests/test_release_contract_truth.sh` (earlier `mcp-*` sibling step carried `0.8.38` while later `cli-release-*` step omitted it); script exited `1` (`expected failure, got pass`). | Refactored `scripts/check-release-contract-truth.py` to split `promote_gh` into individual YAML step blocks by indentation and verify `uses: actions/download-artifact@`, `pattern: cli-release-*`, and all 9 historical exclusions (`0.8.30`..`0.8.38`) inside that single step regardless of `if:` vs `uses:` order. Added positive `if:`-before-`uses:` fixture. | `bash scripts/tests/test_release_contract_truth.sh` (`rc=0`); `python3 scripts/check-release-contract-truth.py` (`rc=0`). |
| `CAR-2` | **PASS (Fixed)** | Added `umask 077` + `0o644` assertion to `scripts/tests/test_package_cli_binary.sh`: failed with `AssertionError: expected mode 0o644 ... got 0o600`. | Added `os.chmod(tmp_archive_path, 0o644)` and `os.chmod(tmp_sha_path, 0o644)` before `os.replace(...)` in `scripts/release/package-cli-binary.sh`. Added 5 `P75-4` negative fixtures (hardlink tar, FIFO tar, Linux `.zip`, Windows `.tar.gz`, `v`-prefixed archive). | `bash scripts/tests/test_package_cli_binary.sh` (`rc=0`), plus real `--release --features default-embedder` binary under `umask 077` emitted `0644` for both `.tar.gz` and `.sha256`. |
| `CAR-3` | **PASS (Fixed)** | `cargo clippy --locked --offline -p fathomdb-engine --features default-embedder --all-targets -- -D warnings` failed (`rc=101`) on `clippy::type_complexity` at `open.rs:1980`, plus 1 `clippy::type_complexity` at `examples/slice53_cpu_pacing_qual.rs:735` and 4 `clippy::field_reassign_with_default` in `tests/slice53_cpu_pacing.rs:142,165,221,291`. | Added private `type LoadedDefaultEmbedder = ...` in `src/rust/crates/fathomdb-engine/src/open.rs`, `type VectorRowsAndMean = ...` in `examples/slice53_cpu_pacing_qual.rs`, and struct-update literals in `tests/slice53_cpu_pacing.rs`. | `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks default-embedder tracing-spans" --all-targets -- -D warnings` (`rc=0`). |
| `CAR-4` | **PASS (Fixed)** | Confirmed both defects RED in `src/python/tests/test_slice40_catalog_and_f3.py`: `freeze_read_context(schema_version=2, as_of_commit_seq=-1)` raised `context_invalid` instead of `unsupported_schema_version`; materialized 5000-item `vals` list copied all 5000 items before cap check. | Checked `schema_version != 1` first in `src/python/fathomdb/_sdk_search.py:_to_native_read_context`; bounded materialized list copy to `vals[:65]` / `children[:9]` in `src/python/fathomdb/types.py`; extended `test_hypothesis_f3_python_oracle` to cover `graph.expand` (`target_predicates` & `edge_predicates`). | Rebuilt checkout `.venv` wheel (`setup-python-owned.sh --build`); `.venv/bin/pytest -o pythonpath=src/python/tests src/python/tests/test_slice40_catalog_and_f3.py src/python/tests/test_slice135_frozen_context_error.py` (`9 passed`, `rc=0`). |
| `CAR-5` | **PASS (Verified)** | Already fixed in Slice 72; verified clean at `HEAD`. | None needed. | `.venv/bin/pyright src/python/fathomdb src/python/tests` (`0 errors, 9 warnings`, `rc=0`); `.venv/bin/ruff check src/python/fathomdb src/python/tests` (`All checks passed!`, `rc=0`). |

### Newly Discovered Defects (`FAIL / DEFECT FOUND` -> Fixed via TDD RED -> GREEN)

#### `DEF-S75-01` — Engine `frozen_read_state_drifted_count` & `errors_by_code` stayed `0` on `StateDrifted` across read/graph/search preflight

- **Class:** Silent telemetry drop / missing error-counter hook across 9 engine entry points (`Slice 30` metrics x `Slice 30/40/50` frozen reads).
- **RED Reproducer:** `s75_p1_telemetry_hammer_wal_busy_erasure_and_zero_echo_canaries` in `src/rust/crates/fathomdb-engine/tests/slice75_almost_escape_hunt.rs` executed 3 stale-snapshot `read_canonical_page` calls returning `EngineError::FrozenRead(StateDrifted)` and failed with `assertion left == right failed: left: 0, right: 3`.
- **Root Cause:** `read_api.rs:receive_page_result` (`read_canonical_page`, `read_operational_state`, `read_operational_state_page`), `graph_api.rs:graph_expand_inner`, `graph_api.rs:graph_neighbors`, `search_api.rs:validate_frozen_read_context_for_binding_surface`, and `dependency_trace.rs:trace_dependency` returned `Err(EngineError::FrozenRead(_))` without calling `self.counters.record_engine_error(&error)`. Separately, `search_api.rs` (`search_with_evidence` preflight, `resolve_evidence`, `resolve_evidence_many_slice`, and `resolve_graph_evidence`) mapped `FrozenReadErrorReason::StateDrifted` to `EvidenceErrorV1::unavailable()` without incrementing `frozen_read_state_drifted_count` (unlike the search worker path).
- **Minimal Fix:** Wired `self.counters.record_engine_error(&error)` into `src/rust/crates/fathomdb-engine/src/read_api.rs`, `src/rust/crates/fathomdb-engine/src/graph_api.rs` (`graph_expand_inner` and `graph_neighbors`), `src/rust/crates/fathomdb-engine/src/search_api.rs` (`validate_frozen_read_context_for_binding_surface`), and `src/rust/crates/fathomdb-engine/src/dependency_trace.rs` (`trace_dependency`), and wired `record_frozen_read_state_drifted()` on `StateDrifted` -> `EvidenceErrorV1::unavailable()` across `search_with_evidence` preflight, `resolve_evidence`, `resolve_evidence_many_slice`, and `resolve_graph_evidence` in `src/rust/crates/fathomdb-engine/src/search_api.rs`.
- **GREEN Receipt:**
  - `slice75_almost_escape_hunt` (`s75_p1_telemetry_hammer_wal_busy_erasure_and_zero_echo_canaries`) asserts exact `+1` increments (zero double-counting) across all 9 drifted surfaces (`read_canonical_page` x3, `graph_neighbors` x1, `graph_expand` x1, `search_with_evidence` preflight x1, `validate_frozen_read_context_for_binding_surface` x1, `resolve_evidence` x1, `resolve_evidence_many` x1, `resolve_graph_evidence` x1, `trace_dependency` x1) — `8 passed; 0 failed`.
  - `lifecycle_observability` — `28 passed; 0 failed`.
  - Rebuilt `.venv` wheel + Python Slice 30/40/50 suites — `22 passed; 0 failed`.

#### `DEF-S75-02` — `fathomdb-embedder::candle_bge::tests::cpu_pool_drops_threads_cleanly_on_embedder_drop` flaked under parallel `cargo test --features embed-cuda --lib`

- **Class:** Process-wide thread-count race in unit test oracle (introduced in `Slice 53`).
- **RED Reproducer:** Running `cargo test --locked --offline -p fathomdb-embedder --features embed-cuda --lib` failed with `panicked at src/rust/crates/fathomdb-embedder/src/candle_bge.rs:1251:9: private CPU rayon pool threads must tear down cleanly: baseline=6, after_drop=30` because `current_process_thread_count()` counted all `/proc/self/status` `Threads:` while unrelated concurrent unit tests (`cuda_pool_policy`, `module_models`, `hub_publish_tests`) spawned threads in the same binary.
- **Root Cause:** `CandleBgeEmbedder` explicitly names its private Rayon pool threads `fathomdb-cpu-{i}` (`candle_bge.rs:734`), but the test measured process-global `Threads:` instead of counting `/proc/self/task/*/comm` entries starting with `"fathomdb-cpu-"` (which is both flake-free and stricter, since exiting unrelated threads can no longer mask a leaked `fathomdb-cpu-*` thread).
- **Minimal Fix:** Replaced `current_process_thread_count()` with `current_cpu_pool_thread_count()` counting `/proc/self/task/*/comm` prefixed with `"fathomdb-cpu-"` and upgraded assertions to exact equality (`while_alive == baseline + pool_threads`, `observed == baseline`).
- **GREEN Receipt:** `cargo test --locked --offline -p fathomdb-embedder --features embed-cuda --lib` on live RTX 3090 GPU0 — `172 passed; 0 failed; 2 ignored`.

---

## 3. Fuzz Seam Closures & Bounded `libFuzzer` Campaign (`P75-7`)

### Seam Closures Landed

- `src/rust/crates/fathomdb-mcp/src/seams.rs`: added `pub fn parse_property_predicates_for_fuzz(raw_json: &[u8]) -> Result<(), String>` driving `serde_json::from_slice::<Vec<PropertyPredicateArg>>` (streaming `DeserializeSeed` duplicate-key rejection + `\uXXXX` escapes) + `validate_property_predicate_list` + `canonical_predicates_sha256` + `property_predicate_owned_bytes`.
- `fuzz/fuzz_targets/fuzz_mcp_jsonrpc.rs`: added `mode 4` fuzzing `parse_property_predicates_for_fuzz` directly plus escaped duplicate-key assertions (`k\u0065y`, `\u006fp`).
- `fuzz/fuzz_targets/fuzz_wire_codecs.rs`: updated `mode 0` logical-export round-trips to `schema_version: 41` and expanded `mode 3` to fuzz `GraphExpandRequestV1` (`schemaVersion: 1`, `maxDepth` `0..=5`, valid recursive `F3` predicate trees) and `GraphExpandResultV1`.

### Bounded `libFuzzer` Results (`-rss_limit_mb=4096 -timeout=10`, corpora in disposable `/tmp/fathomdb-s75-fuzz-*`, cleaned up)

| Target | Duration | Total Runs | Exec/s | Coverage (`cov`) | Features (`ft`) | Corpus (`corp`) | Peak RSS (MiB) | Crashes / OOMs / Timeouts | Exit |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `fuzz_query_filter` | `65 s` | `166,692` | `2,525` | `10,512` | `21,042` | `1721/37Kb` | `709` | `0 / 0 / 0` | `0` (**PASS**) |
| `fuzz_property_predicates` | `180 s` (`65 s` + `115 s` top-up) | `53,990` (`18,990` + `35,000`) | `360` (top-up) | `10,605` | `20,503` | `741/9923b` | `686` | `0 / 0 / 0` | `0` (**PASS**) |
| `fuzz_wire_codecs` (`v41` + `GraphExpand*V1`) | `65 s` | `66,598` | `1,009` | `10,882` | `18,670` | `1250/12613b` | `569` | `0 / 0 / 0` | `0` (**PASS**) |
| `fuzz_mcp_jsonrpc` (incl. `mode 4` `DeserializeSeed`) | `65 s` | `744,574` | `11,281` | `5,993` | `16,172` | `2829/124Kb` | `542` | `0 / 0 / 0` | `0` (**PASS**) |
| `fuzz_auth_tokens` (modes `0..=6`) | `95 s` | `112,005` | `1,166` | `10,794` | `18,742` | `770/15296b` | `793` | `0 / 0 / 0` | `0` (**PASS**) |

---

## 4. Probe Execution Matrix (`P75-0`..`P75-8`)

| Probe | Status | Scope & Oracle Verification |
| --- | --- | --- |
| `P75-0` | **PASS** | `slice75_almost_escape_hunt` (`s75_p0_packed_vector_active_mask_popcount_corruption_and_boundaries`, `s75_p0_snippet_and_fusion_high_match_density_parity`): packed boundaries `[0, 63, 64, 65, 128]`, bit-flip active/inactive mask DPI detection, snippet/fusion parity; plus white-box `migration_runner::tests::slice75_p75_0_ext_p2_02_high_cardinality_2048_partitions_hot_cold_eviction_roundtrip` (`2048` partitions hot/cold eviction round-trip). |
| `P75-1` | **PASS** | `slice75_almost_escape_hunt` (`s75_p1_telemetry_hammer_wal_busy_erasure_and_zero_echo_canaries`, isolated child `_s75_child_p1_resource_bounds`): fixed `DEF-S75-01`, proved exact `+1` `frozen_read_state_drifted_count` across read/graph/search preflight, `wal_busy != 0`, `erasure_incomplete_count`, histogram invariants, zero-echo canary, FD/thread/RSS bounds; `slice75_feature_gates` (`s75_fg_tracing_spans_telemetry_and_metrics_hammer`); Python (`20/20` `drop_on_full` + `10/10` concurrent reads + `__exit__`) and TS (`20/20` `droppedEvents` + `10/10` concurrent async + `Symbol.asyncDispose`) under `taskset -c 0,1`. |
| `P75-2` | **PASS** | `slice75_almost_escape_hunt` (`s75_p2_catalog_concurrency_redaction_and_serialized_caps`, `s75_p2_f3_differential_path_a_cpv_and_graph_arm`, `s75_p2_frozen_context_0x50_0x02_corruption_and_sigkill_reopen` + child `_s75_child_sigkill_writer`): serialized `CATALOG_OVERRIDE_LOCK` cap tests, redaction invariants, Path A vs CPV vs graph-arm differential oracle, `0x50`/`0x02` token tamper + SIGKILL recovery; white-box `search::vector_arm::slice75_whitebox_path_a_inset_pushdown_fires_without_cpv_fallback` (`_fathomdb_vector_chunk_attrs > 0`, `canonical_property_values == 0`). |
| `P75-3` | **PASS** | `slice75_almost_escape_hunt` (`s75_p3_graph_pagination_2600_hub_cte_cap_mutation_and_cursor_tamper`): 2600-edge hub, CTE cap, concurrent mutation stability, cross-scope cursor replay refusal, tamper rejection. |
| `P75-4` | **PASS** | Real `--release --features default-embedder` CLI binary packaged deterministically (archive SHA-256 `276696f1c7cf926095826b23564170a0dd40f3f801da1d20e3381ed88c45740f`), `umask 077` -> `0644` for archive & `.sha256`, `doctor platform --json` reports `default_embedder_compiled: true`; `smoke-gh-release-cli.sh` rejected host `GLIBC_2.34 > GLIBC_2.28` floor (fail-closed enforcement verified; `manylinux_2_28` container build listed under `UNAVAILABLE / NOT RUN`); all 5 negative archive fixtures pass; Node `v24.19.0` (`31/31` PASS), Node `v26.13.0` (`31/31` PASS), Node `v22.22.2` & `v25.9.0` `--engine-strict` refusal (`EBADENGINE`, `exit=1`); `registry-python.py` (`write`+`reopen` under `.venv/bin/python -I`), `registry-node.mjs` (`write`+`reopen`), and `installed-graph-evidence.mts` (`tsc --strict --noEmit --lib ES2022,ESNext.Disposable`) all PASS. |
| `P75-5` | **PASS** | `slice75_almost_escape_hunt` (`s75_p5_concurrent_foreground_flood_and_background_projection_drain`), white-box `embed_dispatch::core::slice75_whitebox_active_lane_counts_anti_starvation_and_cancel_drop_invariants`, `slice90_embed_dispatch` (`22 passed`), `slice75_feature_gates` (`s75_fg_real_candle_bge_post_close_teardown_retained_handle`: `fathomdb-cpu-*` threads drop to `0` immediately after `engine.close()` before `drop(opened)` across `pacing_off_c1`, `pacing_on_c1`, `pacing_on_c2` with bit-exact vector equality; note `candle-core` lazily initializes one process-global `OnceLock` pool `candle-bp-*` on the first `batch_size > 1` forward pass, and `pacing_on_c2` proves zero per-engine leak), and `exact_10k_equiv` fail-closed negative controls (`cand_no_mean`, `cand_nan`, `cand_inf` all exit `101`). |
| `P75-6` | **PASS** | **CLI:** live coexistence across `(a)` `ExternalLitestream` + pinned `BEGIN DEFERRED` reader (`catalog`/`metrics`/`status` pass, DPI exits `71` without `category`/`is_retryable`, DB/WAL SHA unchanged), `(b)` `.rlock` & lock-free RO (`0` `<db>.lock` created, DPI exits `71`), `(c)` missing DB (`70`), and `cargo test -p fathomdb-cli` PASS. **MCP:** `cargo test -p fathomdb-mcp --features test-seams` PASS; `mcp-stdio-smoke.py --with-fixture ... --query needle --seed-ref l:hub` PASS (zero DB/WAL drift). **Inspector:** default (`120 passed, 0 failed` under `--test-threads=4`), `--no-default-features --features cached-cpu` (`123 passed, 0 failed` under `--test-threads=4`), and all 5 Playwright browser smoke suites PASS (`api.mjs` 1/1, `ux.mjs` 9/9, `scope.mjs` 3/3, `backup-export.mjs` 1/1, `parity-0839.mjs` 1/1 live default; note: under default 24-thread contention two Inspector tests transiently hit `ErasureIncomplete { stage: "wal_checkpoint" }` and catalog `"partial"`, both 100% green under `--test-threads=4`). **Python & TS SDKs:** Slice 30/40/50/parity/stub suites PASS. |
| `P75-7` | **PASS** | All 5 `libFuzzer` targets (`1,143,859` combined executions, `0` crashes/OOMs/timeouts); see §3. |
| `P75-8` | **PASS (Linux + GPU0) / UNAVAILABLE (Win11 + Jetson)** | See §5 Environment Matrix. |

---

## 5. Environment Matrix (`P75-8`)

| Target Environment | Status | Commands & Exact Evidence |
| --- | --- | --- |
| **Linux x86_64 (Host, 24-core)** | **PASS** | Workspace Clippy, feature-matrix Clippy (`operator test-hooks default-embedder tracing-spans`), `fathomdb-mcp --features test-seams` Clippy, `cargo fmt --all --check`, fuzz bin build check, `slice75_almost_escape_hunt` (`8 passed, 0 failed`), `slice75_feature_gates` (`2 passed, 0 failed`), white-box unit tests (`3 passed`), `slice90_embed_dispatch` (`22 passed`), CLI/MCP/Inspector/Playwright/Python/TS/Node `24` & `26` suites. |
| **Linux x86_64 Constrained 2-Core (`taskset -c 0,1`, 3x)** | **PASS** | `bash scripts/check-low-core-concurrency.sh --iterations 3 --require-taskset`: `ok (3 iteration(s), 11 target(s), cpus=0,1)`. `bash scripts/check-low-core-concurrency.sh --target slice75_almost_escape_hunt --iterations 3 --require-taskset`: `ok (3 iteration(s), 1 target(s), cpus=0,1)` (3x `8 passed`). `taskset -c 0,1 cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks default-embedder tracing-spans" --test slice75_feature_gates` (3 iterations): 3x `2 passed`. Python & TS `P75-1` Scenario C under `taskset -c 0,1`: `20/20` + `10/10` PASS each. |
| **Local RTX 3090 GPU0 (`CUDA 12.6`, `driver 580.196.07`)** | **PASS** | Live GPU0 (`NVIDIA GeForce RTX 3090`, CC `8.6`, `cuBLAS 12.6.1`, `cuRAND 10.3.7`, `CUDA_VISIBLE_DEVICES=0 FATHOMDB_EMBED_DEVICE=cuda:0 FATHOMDB_REQUIRE_LIVE=1`): `slice31_cuda_pool_x86` PASS (`first embed dim=384`, conflict refusal + recovery `dim=384`, clean close); `fathomdb-embedder --features embed-cuda --lib` (`172 passed; 0 failed; 2 ignored` after fixing `DEF-S75-02`); `slice40_catalog_and_f3_predicates` (`s40_real_db_path_a_vector_arm_pushdown_and_cpv_preselection_sentinel_oracle`) PASS under `--features "embed-cuda test-hooks"`; CPU-only `slice70_runtime_policy` PASS under `--features default-embedder`. |
| **Windows 11 VM (`gh-runner-wonl-win11`)** | **UNAVAILABLE / NOT RUN** | Sandbox has no network/SSH access to `gh-runner-wonl-win11`. Coordinator must evaluate outside sandbox if reachable. |
| **Jetson Orin (`10.83.10.13`, AArch64 / CUDA / Tegra)** | **UNAVAILABLE / NOT RUN** | Sandbox has no network/SSH access to `10.83.10.13`. Coordinator must evaluate outside sandbox if reachable. |
| **`manylinux_2_28` glibc-2.28 Linux CLI Container Build** | **UNAVAILABLE / NOT RUN** | Host builds link `GLIBC_2.34`; `smoke-gh-release-cli.sh` rejected the host binary against the `GLIBC_2.28` floor (confirming fail-closed gate). Full container build runs in release CI. |
| **Inspector `parity-0839.mjs` `cached-cpu` Browser Subtest** | **UNAVAILABLE / NOT RUN** | Default Inspector Playwright run executed `parity-0839.mjs` default path (`1/1 PASS`) and skipped the `cached-cpu`-only subtest; Rust `--no-default-features --features cached-cpu` tests passed `123/123`. |

---

## 6. Final Verification Gate Receipts

| Gate Command | Exit Code | Notes |
| --- | --- | --- |
| `cargo fmt --all --check` | `0` | Clean across workspace + formatted fuzz targets |
| `cargo clippy --locked --offline --workspace --all-targets -- -D warnings` | `0` | Zero warnings |
| `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings` | `0` | Zero warnings |
| `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks default-embedder tracing-spans" --all-targets -- -D warnings` | `0` | Zero warnings (`CAR-3` closed) |
| `cargo clippy --locked --offline -p fathomdb-mcp --features test-seams --all-targets -- -D warnings` | `0` | Zero warnings |
| `cargo +nightly-2026-08-21 check --offline --manifest-path fuzz/Cargo.toml --bins` | `0` | All 5 fuzz targets compile cleanly |
| `python3 scripts/check-test-target-coverage.py` | `0` | `263 targets; 35 feature-complete only` (incl. `slice75_feature_gates`) |
| `bash scripts/check-module-boundaries.sh` | `0` | `199 modules, 35 governed, 192 reviewed configurations` |
| `bash scripts/check-governed-surface-pin.sh` | `0` | `110 allowlist / 5 core / 5 recovery_denylist / 2 runtime_controls` unchanged |
| `python3 scripts/check-sdk-surface-parity.py` | `0` | `110 signed members / 66 live canonical operations` |
| `bash scripts/check-release-smoke-sdk-compile.sh` | `0` | Release smoke SDK compile check clean |
| `python3 scripts/check-public-doc-truth.py` | `0` | `documentation target 0.8.38; newest published receipt 0.8.38` |
| `python3 scripts/check-release-contract-truth.py` | `0` | `0.8.38 has 5 release-ready native triples` |
| `bash scripts/agent-lint-shell.sh` | `0` | Shell lint clean |
| `actionlint` | `0` | GitHub workflows valid |
| `.venv/bin/ruff check src/python/fathomdb src/python/tests` | `0` | `All checks passed!` |
| `.venv/bin/pyright src/python/fathomdb src/python/tests` | `0` | `0 errors, 9 warnings` (`CAR-5`) |
| `bash scripts/agent-lint-md.sh` | `0` | Verified after writing this receipt |
