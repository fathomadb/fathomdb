# FathomDB 0.8.38 — Slice 58 Status (`PRE-QUAL-REVIEW-REMEDIATION`)

- **Branch / Worktree:** `feat/0.8.38-s58` (`/mnt/data/worktrees/fathomdb-0.8.38-s58`, base `7dcd00e22`)
- **Spec:** [`plan.md`](plan.md) (`APPROVED`, Carbon Medium `FIX-2` `0/0/0/0`), owner HITL ruling `seq-451` (`SLICE58-INCOMING-AUDIT-SCOPE`)
- **State:** All **28 verified findings** (`7 P1` + `21 P2`: Wave 1 `P1-1`–`P1-4` & `P2-01`–`P2-08`, plus Wave 2 `EXT-P1-01`–`EXT-P1-03` & `EXT-P2-01`–`EXT-P2-13`, plus Slice 57 `Nit-1` & `Nit-3`), live `4/4` QEMU/KVM `dm-flakey` mid-`INFLIGHT` + verified `RESTART` checkpoint campaign, 2-core constrained concurrency (`taskset -c 0,1`, 8 targets × 2 iterations), and all Section 4 governance gates **PASS**. Ready for independent Gemini Carbon (Medium) adversarial code & verification review.

## 1. Remediated Findings Matrix (`28 / 28`, Strict TDD RED -> GREEN)

### Group A — Wave 1 `P1` Release Blockers (`4 / 4`)

| ID | Root Cause & Fix Summary | Files | Deterministic Regression Test(s) |
| --- | --- | --- | --- |
| `P1-1` | Eliminated raw `File::open` on `<db>` / `<db>-shm` across `open.rs` & `migration_runner.rs`; implemented `read_sqlite_header_user_version` via `symlink_metadata` + `immutable=1` `rusqlite::Connection` + `SQLITE_FCNTL_FILE_POINTER` (`c"main"`) `xRead(0..100)` + `read_committed_wal_user_version`. | `fathomdb-engine/src/{open,migration_runner}.rs` | `slice58_remediation::s58_p1_1_same_process_writer_admission_preserves_sibling_ro_posix_wal_locks` |
| `P1-2` | Retained `O_RDONLY` `try_lock_shared()` on `<db>.lock` unconditionally whenever `<db>.lock` exists (even when `.rlock` exists) on both `Engine` (released `.rlock` -> `.lock` in `runtime_lifecycle.rs`) and `read_migration_history`; preserved lockfile-free `0555` admission per `ADR-0.8.38 #108` §1.6. | `fathomdb-engine/src/{open,runtime_lifecycle,migration_runner}.rs` | `slice58_remediation::s58_p1_2_immutable_ro_dir_holds_shared_lock_across_chmod_0555_to_0755` |
| `P1-3` | Deleted `ShmSnapshot` (`capture` & `restore`) crate-wide across all 7 sites; `-shm` existence checked via `symlink_metadata` only; pre-existing `-shm` never truncated/rewritten/unlinked on `Ok` or `Err`; `AC-024b` byte-identity preserved. | `fathomdb-engine/src/{open,migration_runner,day2_ops,logical_export_v2,lib}.rs`, `operator/data_plane.rs` | `slice58_remediation::s58_p1_3_zero_shm_destruction_under_active_external_sqlite_reader`, `slice40_fresh_database_cutover` (`13/13`), `slice20_open_readonly_locking` (`14/14`) |
| `P1-4` | Replaced lexical-before-canonical MCP target canonicalizer with relative-path anchoring + bounded component-wise `fs::read_link` (`<= 32` hops, fail-closed `ELOOP`) + deepest-existing-prefix canonicalization shared across `Config` & `Registry`. | `fathomdb-mcp/src/{config,registry}.rs` | `startup_conflicts::s58_p1_4_symlink_parent_traversal_and_dangling_leaf_alias_rejected` |

### Group B — Wave 1 `P2` Findings (`8 / 8`)

| ID | Root Cause & Fix Summary | Files | Deterministic Regression Test(s) |
| --- | --- | --- | --- |
| `P2-01` | Wrapped `read_dependency_closure` in one atomic `Deferred` transaction (`unchecked_transaction` + `tx.commit`) using `self.next_cursor.load(SeqCst).max(load_next_cursor(&tx))`. | `fathomdb-engine/src/dependency_closure.rs` | `slice58_remediation::s58_p2_01_long_lived_ro_reads_new_external_dependency_closure_proof` |
| `P2-02` | Wrapped all 5 multi-query RO `doctor` helpers (`trace_source_ref`, `dump_row_counts`, `dump_schema`, `dump_profile`, `read_migration_history`) in single `Deferred` snapshot transactions. | `fathomdb-engine/src/{provenance,operator,migration_runner}.rs` | `slice58_remediation::s58_p2_02_live_ro_doctor_helpers_pin_single_read_snapshot` |
| `P2-03` | Moved `wal_replication_mode` to tail of Python `EngineConfig` dataclass (after `scope_policy`), restoring `0.8.37` positional compatibility. | `src/python/fathomdb/config.py` | `test_slice58_remediation.py::test_p2_03_engine_config_preserves_0837_positional_compatibility` |
| `P2-04` | Extracted `validate_root_suffix(index, suffix)` and called it from both `parse_roots` and `Config::validate()`. | `fathomdb-mcp/src/config.rs` | `startup_conflicts::s58_p2_4_programmatic_config_validate_rejects_invalid_root_suffixes` |
| `P2-05` | Preserved `.rlock == NotFound` gate before `acquire_rlock_shared`; when `.rlock` exists, acquires shared `.rlock` first (`DatabaseLocked` precedence preserved) then runs `immutable=1` policy preflight when `has_no_shm_and_empty_wal`. | `fathomdb-engine/src/open.rs` | `slice58_remediation::s58_p2_05_external_litestream_zero_sidecar_preflight_and_lock_precedence` |
| `P2-06` | Added post-mutex deadline recheck skipping `PASSIVE` (`deadline_expired`) and lazy `stat_wal_sidecar` inside the `writer_busy` branch only. | `fathomdb-engine/src/wal_runtime.rs` | `wal_runtime::tests::s58_p2_06_post_mutex_deadline_expiry_skips_passive` |
| `P2-07` | Staged, synced, case-insensitive collision-checked, promoted, and atomically rolled back `<target_out>.sha256` alongside `<target_out>` and manifest (preserving zero-leftover invariant). | `fathomdb-engine/src/day2_ops.rs` | `slice58_remediation::s58_p2_07_safe_export_writes_sha256_companion_with_collision_and_rollback`, `slice55_almost_escape_hunt` (`14/14`) |
| `P2-08` | Gated `fathomdb-engine/test-hooks` behind opt-in `dmflakey-test-hooks` feature on `fathomdb-tc5-benchmark`; emitted actual `CKPT_STATS` (`passive_delta`, `restart_delta`) via `coordinated_wal_checkpoint_stats_for_test()` with `> 1,000`-frame pinned/unpinned `RESTART` proof; added pre-armed QMP `stop`+`quit` ack handshake & `--require-inflight-cut` oracle assertions. | `fathomdb-tc5-benchmark/{Cargo.toml,src/bin/fathomdb-dmflakey-harness.rs}`, `scripts/run-dmflakey-campaign.sh` | `fathomdb-dmflakey-harness` (`13/13`), `run-dmflakey-campaign.sh --self-test` (`16` cases), live `4/4` QEMU/KVM campaign below |

### Group C — Wave 2 Incoming `0.8.35–0.8.37` Audit Findings (`seq-451`: `16 / 16`)

| ID | Scope & Fix Summary | Files | Deterministic Regression Test(s) |
| --- | --- | --- | --- |
| `EXT-P1-01` | Added `!Array.isArray(sourceIds)` and `typeof sourceId !== "string"` `TypeError` guards before `validateSourceIdFfiString` in TS `eraseSources`, preventing scalar-string iterable erasure while keeping `eraseSources([""])` `WriteValidationError` parity. | `src/ts/src/write.ts`, `src/ts/tests/slice58-remediation.test.ts` | `slice58-remediation.test.js` (`EXT-P1-01`) + `erase-source.test.js` |
| `EXT-P1-02` | Added canonical `recall_at_k`, `ndcg_at_k`, `reciprocal_rank`, `complete_support_at_k` in `_common.py`, wired all 4 Track 3 adapters, and added an explicit hold/retraction notice on affected `0.8.35` Track 3 claims in `docs/benchmarks/index.md` pending rescoring. | `experiments/adapters/{_common,fathomdb_track3,kuzu_track3,surrealdb_track3,hipporag2_track3}.py`, `docs/benchmarks/index.md` | `test_slice58_benchmark_integrity.py` (`test_ext_p1_02_*`, 3 tests) |
| `EXT-P1-03` | Enforced explicit `max_output_tokens` + worst-case `est_prompt + max_completion` pre-reservation before Gemini dispatch, fsynced append-only per-call spend ledger (`<stem>.spend.ndjson`), and cumulative spend restoration on resume. | `experiments/adapters/_common.py` + Track 1/2/3 adapters | `test_slice58_benchmark_integrity.py` (`test_ext_p1_03_*`, 3 tests) |
| `EXT-P2-01` | Narrow `seq-451`: routed `Bool`/`Int`/finite-`Float`-parseable `filter.attributes` values in `filter_needs_preselection` through `canonical_attributes` relational preselection while keeping pure strings on the packed fast path. | `fathomdb-engine/src/filter.rs` | `filter::s58_ext_p2_01_*`, `slice58_remediation::s58_ext_p2_01_dense_search_matches_typed_int_float_bool_attrs` |
| `EXT-P2-02` | Added `MAX_MIGRATION_BUFFER_BYTES = 64 MiB` + `MigrationPartitionBufferPool` flushing largest partition under pressure in Schema `40 -> 41`. | `fathomdb-engine/src/migration_runner.rs` | `migration_runner::tests::s58_ext_p2_02_partition_buffer_pool_bounds_memory_and_preserves_bijection` |
| `EXT-P2-03` | Verified slot active bit and `active_mask` popcount across `0..c.row_count` matches `c.live_count` before mutating/deleting chunk, failing with `CorruptChunk` transactionally without deleting survivors. | `fathomdb-engine/src/packed_vector/mod.rs` | `packed_vector::tests::s58_ext_p2_03_delete_rejects_inconsistent_live_count_without_deleting_survivor` |
| `EXT-P2-04` | Streamed `_fathomdb_vector_chunks` via `stmt.query([])` and stopped immediately once `selected >= limit`. | `fathomdb-engine/src/packed_vector/mod.rs` | `packed_vector::tests::s58_ext_p2_04_compact_streams_and_stops_at_max_chunks_limit` |
| `EXT-P2-05` | Narrow `seq-451`: separated `top_k_bit` (`candidate_limit`) from `hydration_target = final_limit.max(VECTOR_FUSION_POOL)` so SQ8 prunes `_fathomdb_vector_f32` lookups (`<= 40 << 192` at `limit=5`) while preserving `VECTOR_FUSION_POOL = 10` prefix stability. | `fathomdb-engine/src/{packed_vector/mod,search/vector_arm}.rs` | `search::vector_arm::s58_ext_p2_05_sq8_prunes_f32_lookups_and_preserves_fusion_pool_prefix` |
| `EXT-P2-06` | Narrow `seq-451`: eliminated `stripped` `String` allocation in `parse_marked` (byte-cursor check into `body`) and threaded `TextLedger::check_transient` into `snippets_for_hits`/`match_spans` capping `marked.len() + spans_bytes` at `16 MiB`. | `fathomdb-engine/src/{snippet_query,search/fusion_stage,collapse/hydrate}.rs` | `snippet_query::s58_ext_p2_06_parse_marked_zero_stripped_and_transient_ledger_cap` |
| `EXT-P2-07` | Unified `_to_native_frozen_context` across all 10 frozen-context call sites with `i64`/`u32`/non-`bool` bounds checks, enforcing `ClosingError` precedence first, then governed `EvidenceError`/`FrozenReadError` (never raw `OverflowError`). | `src/python/fathomdb/{read,_sdk_search,_sdk_evidence,_sdk_graph}.py` | `test_slice58_remediation.py` (`test_ext_p2_07_*`, 6 tests) |
| `EXT-P2-08` | Bound `CheckpointStore` to `<stem>.meta.json` run-identity fingerprint (`adapter`, `dataset`, `input_sha256`, `config_sha256`, `model`, `dry_run`), failing closed on mismatch across all 9 adapters. | `experiments/adapters/_common.py` + 9 adapters | `test_slice58_benchmark_integrity.py::test_ext_p2_08_*` |
| `EXT-P2-09` | Threaded `evidence` & `cited_ids` into `ReaderJudgeClient.judge` across all 9 adapters (live prompt + dry-run grounding/attribution evaluation). | `experiments/adapters/_common.py` + 9 adapters | `test_slice58_benchmark_integrity.py::test_ext_p2_09_*` (2 tests) |
| `EXT-P2-10` | Returned `seen_receipts` from `sdk_benchmark._aggregate` -> `_finish_cell` -> `_check_oracle`; required exact observed receipt equality against explicit expected receipt dicts in receipt mode. | `experiments/sdk_benchmark.py` | `test_slice58_benchmark_integrity.py::test_ext_p2_10_*` |
| `EXT-P2-11` | Recorded actual executed `warmup_per_query=0` and `work_counts.warmup_queries=0` for `is_cold_open` (including `use_default_embedder`) in emitted receipts/configs. | `experiments/sdk_benchmark.py` | `test_slice58_benchmark_integrity.py::test_ext_p2_11_*` |
| `EXT-P2-12` | Counted raw foreign-scope and unknown candidate IDs (never defaulting unknown IDs to `q_scope`) before post-filtering across Track 3 adapters and `slice60_checkpoints.py`. | `experiments/adapters/{_common,*_track3}.py`, `experiments/slice60_checkpoints.py` | `test_slice58_benchmark_integrity.py::test_ext_p2_12_*`, `test_slice60_checkpoints.py` (`7/7`) |
| `EXT-P2-13` | Honored explicit `gold["abstain"]` / `expected_abstain` / `expected_abstention` before textual inference in `dry_run` `judge()`. | `experiments/adapters/_common.py` | `test_slice58_benchmark_integrity.py::test_ext_p2_13_*` |

*Optional Slice 57 polish folded cleanly:* `Nit-1` (`src/python/tests/test_slice57_consumer_e2e.py:1693` `direction="both"`), `Nit-3` (`scripts/run-dmflakey-campaign.sh` shortened `p{1,2}q.sock`).

## 2. Live `4/4` QEMU/KVM `dm-flakey` Campaign Receipts (`P2-08` & Mid-`INFLIGHT` Proof)

Receipt: `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm/results/campaign-summary.json` (`generated_at_utc: 2026-12-21T02:14:29.997140+00:00`, `passed_cases: 4/4`, `all_ok: true`, zero host `sudo`):

| Case ID | Scenario | `last_acked` -> `max_inflight` (`matched_prefix`) | `interrupted_inflight_op` | `ckpt_passive` / `ckpt_restart` | Stale Lock | `fsck_rc` | `check-integrity` / DPI `--unbounded` |
| --- | --- | --- | --- | --- | --- | ---: | --- |
| `full_active_commit_poweroff` | `active_commit` | `17 -> 17` (`17`) | — | — | `true` | `0` | `clean` / `0` |
| `full_backup_safe_export_part_poweroff` | `backup_safe_export` | `34 -> 35` (`35`) | `safe_export` | — | `true` | `0` | `clean` / `0` (`2` verified exports) |
| `full_post_drain_ckpt_ro_poweroff` | `post_drain_ckpt_ro` | `21 -> 22` (`22`) | `drain` | `2` / `1` | `true` | `0` | `clean` / `0` |
| `full_litestream_explicit_truncate_poweroff` | `litestream_explicit_truncate` | `2 -> 3` (`2`) | `explicit_complete_erasure` | — | `true` | `0` | `clean` / `0` (`8` survivors, `0` canary) |

## 3. Section 4 Workspace & Governance Verification Gates

| Gate Command | Exit Code | Result |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | `0` | PASS |
| `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" -p fathomdb-mcp -p fathomdb-cli --all-targets -- -D warnings` | `0` | PASS (`0` warnings) |
| `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks legacy-vec0-migrate" --lib -- -D warnings` | `0` | PASS (`0` warnings) |
| `cargo clippy --locked --offline -p fathomdb-tc5-benchmark [--features dmflakey-test-hooks] --all-targets -- -D warnings` | `0` | PASS (both default and feature-enabled) |
| `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks"` (`--lib` `349/349` + `op_hooks_suite` `258` + `slice20`/`slice40`/`slice50`/`slice55`/`slice58_remediation`) | `0` | PASS |
| `cargo test --locked --offline -p fathomdb-mcp --tests` | `0` | PASS (`48` unit + all integration, `startup_conflicts` `21/21`, `stores` `20/20`) |
| `cargo test --locked --offline -p fathomdb-cli` (`operator_cli`, `migrate_cli`, `slice56_cli_boundary_fuzz`, `slice57_migrate_recover_e2e`) | `0` | PASS (`55` passed) |
| `cargo test --locked --offline -p fathomdb-tc5-benchmark --features dmflakey-test-hooks --bin fathomdb-dmflakey-harness` | `0` | PASS (`13/13`) |
| `bash scripts/setup-python-owned.sh --build` + `.venv/bin/ruff check` + `.venv/bin/pyright` | `0` | PASS (`0` errors, `0` warnings) |
| `FATHOMDB_SKIP_NETWORK_TESTS=1 .venv/bin/python -m pytest -o pythonpath=` (`test_slice40`/`50`/`55`/`56`/`57_consumer`/`58`) | `0` | PASS (`64/64`) |
| `PYTHONPATH=. .venv/bin/python -m pytest -v experiments/tests/{test_slice60_checkpoints,test_slice58_benchmark_integrity}.py` | `0` | PASS (`20/20`) |
| `cd src/ts && npm run build:native:debug && npm run typecheck && node --test dist/tests/{slice58-remediation,slice57-e2e-polyglot,erase-source}.test.js` | `0` | PASS (`12/12`) |
| `bash scripts/tests/test_ts_cache_coverage_split.sh` | `0` | PASS |
| `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` + `test_check_low_core_concurrency.sh` | `0` | PASS (`2` iters, `8` targets incl. `slice58_remediation`, `cpus=0,1`) |
| `bash scripts/run-dmflakey-campaign.sh --self-test` + live `4/4` QEMU/KVM campaign | `0` | PASS (`16` self-test cases; `4/4` KVM `all_ok: true`) |
| `python3 scripts/check-sdk-surface-parity.py` + `bash scripts/check-governed-surface-pin.sh` + `bash scripts/check-release-smoke-sdk-compile.sh` | `0` | PASS (`107` members / `64` ops / `50` errors) |
| `python3 scripts/check-test-target-coverage.py` + `bash scripts/tests/test_nextest_config_selectors.sh` + `python3 scripts/tests/test_slice140_test_seam_boundary.py` + `bash scripts/check-module-boundaries.sh` | `0` | PASS (`254` targets, `248` binaries) |
| `bash scripts/agent-lint-md.sh` + `bash scripts/agent-lint-docs.sh` + `python3 scripts/check-public-doc-truth.py` + `bash scripts/check-release-state-views.sh` | `0` | PASS |
