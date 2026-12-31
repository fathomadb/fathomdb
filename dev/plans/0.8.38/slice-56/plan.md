---
title: FathomDB 0.8.38 Slice 56 — Fuzzing & Stateful Model Testing Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-20
---

# Slice 56 Plan — `FUZZ-AND-STATEFUL-MODEL-TESTING`

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`memex-consumer-test-plan.md`](../memex-consumer-test-plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and [`cross-cutting-change-checklist.md`](../../../design/cross-cutting-change-checklist.md) §7).
**Candidate Baseline:** `dev/0.8.38` @ `77fa872f7` (Slices `10`, `20`, `30`, `40`, `50`, and `55` landed; zero retrieval scope per `seq-445`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s56` (branch `feat/0.8.38-s56`, cut from `dev/0.8.38` after independent Gemini Carbon Medium plan approval).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `56` workers never edit those files.

## 1. Hard Invariants & Scope Guardrails

1. **Standalone `fuzz/` isolation (`ADR #101`, `cross-cutting-change-checklist.md` §7):**
   - All `libfuzzer-sys` and `arbitrary` dependencies live strictly inside `fuzz/Cargo.toml` (`[workspace]`, `publish = false`, zero `[patch]`/`[replace]`/`git =`).
   - Root `Cargo.toml` preserves `exclude = ["fuzz"]`; root `rust-toolchain.toml` remains `1.95.0`; shipping crate dependency trees remain free of fuzz crates (`ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies`).
   - Every confirmed defect gets a failing RED test first, minimal fix, and a deterministic stable `#[test]` regression runnable under stable `cargo test` with zero fuzz linkage.
2. **Zero retrieval-code scope (`seq-445`):**
   - No retrieval, ranking, embedder, reranker, or CPU batch-pacing code changes. If any fuzz or stateful consumer-contract probe uncovers a verified defect strictly inside retrieval/ranking/embedder/reranker code, record the minimized reproducer and escalate to owner HITL before mutating retrieval code.
3. **Zero mocked storage or locks (`AGENTS.md` §10):**
   - Every libFuzzer target, `proptest` state machine, Python `hypothesis` state machine, and TS randomized suite runs against real SQLite databases, real lockfiles, real `fathomdb_mcp::Adapter`, and real CLI parsers/binaries in disposable temp directories.
4. **Zero unrequested public API / schema / surface-pin churn:**
   - Schema remains `41`; governed surface pins (`scripts/governed-surface-pin.json`) remain untouched unless a verified defect requires a pre-authorized contract ruling (escalate to HITL).
5. **Corpus hygiene & deterministic bounds:**
   - Commit only small, minimized, high-signal seeds in `fuzz/corpus/<target>/` (never raw `fuzz/artifacts/`, huge corpus dumps, or `fuzz/target/`).
   - Keep committed default case counts in stable `proptest` / `hypothesis` / TS tests fast for routine CI (`<= 60 s` per target) while executing multi-thousand-case campaigns (`PROPTEST_CASES=1000`+, `HYPOTHESIS_MAX_EXAMPLES=1000`+) during Slice `56` and recording exact counts in `status.md`.

## 2. File Ownership & Blast Radius

| Surface / Area | Owned Files (Create / Edit) | Blast Radius & Contracts Checked |
| --- | --- | --- |
| **Standalone `fuzz/` workspace** | `fuzz/Cargo.toml` (add `clap = { version = "4.5", features = ["derive"] }`, `fathomdb-cli`, `fathomdb-sdk`, `tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync", "time", "io-std"] }`, `rmcp = { version = "=3.5.1", features = ["client", "transport-async-rw"] }`), `fuzz/fuzz_targets/fuzz_stage1_wal_lifecycle.rs` (new), `fuzz/fuzz_targets/fuzz_readonly_admission_sidecars.rs` (new), `fuzz/fuzz_targets/fuzz_mcp_config_and_roots.rs` (new), `fuzz/fuzz_targets/fuzz_mcp_session_lifecycle.rs` (new), `fuzz/fuzz_targets/fuzz_cli_doctor_and_config.rs` (new), `fuzz/fuzz_targets/fuzz_mcp_jsonrpc.rs` (expand), `fuzz/fuzz_targets/fuzz_export_and_open_recovery.rs` (refresh Schema `41` + Mode 1 JSON + `.rlock` + RO probe), `fuzz/corpus/<target>/*` | Isolated dev-tooling workspace (`scripts/sbom-survey/tiers.toml`); zero impact on shipping crates (`ac32_fuzz_01`). |
| **Engine stateful models & regressions** | `src/rust/crates/fathomdb-engine/Cargo.toml` (`[[test]]` entry), `src/rust/crates/fathomdb-engine/tests/slice56_stateful_models.rs` (new), `src/rust/crates/fathomdb-engine/tests/slice50_fuzz_regressions.rs` (extend `ac32_fuzz_01` to all `14` targets + corpora and add any new minimized regressions) | Uses existing `proptest` dev-dep and existing `["operator", "test-hooks"]` matrix row in `scripts/test-feature-matrix.toml`. Verify `check-test-target-coverage.py` and `test_slice140_test_seam_boundary.py`. |
| **MCP stateful models, seam & regressions** | `src/rust/crates/fathomdb-mcp/tests/slice56_stateful_mcp.rs` (new), `src/rust/crates/fathomdb-mcp/tests/slice50_fuzz_regressions.rs` (clean stale `"All 18"` comment to `"All 19"`, add `SC-09`/`SC-11`/`wal_replication_mode` & new regressions), narrow `#[cfg(feature = "test-seams")]` immediate idle-eviction trigger (`Adapter::expire_idle_for_test` / `Registry::expire_idle_now`) in `src/rust/crates/fathomdb-mcp/src/{lib,registry}.rs` (strictly zero `rmcp`, `rusqlite`, or `fathomdb-engine` references) | Uses existing `proptest` dev-dep in `fathomdb-mcp`. Verify `MR-070.2` (`tests/manifest.rs` including `only_the_edge_and_main_name_rmcp`), `field_census.rs`, `SC-01`–`SC-11`, `AC32-MCP-SAFETY-04`. |
| **CLI boundary & parser tests** | `src/rust/crates/fathomdb-cli/tests/slice56_cli_boundary_fuzz.rs` (new) | Uses public `fathomdb_cli::Cli` + `outcome_to_exit_code` + `engine_error_to_outcome` + real `CARGO_BIN_EXE_fathomdb` binary (`operator_cli` conventions). Zero shipping dep changes. |
| **Nextest scheduler config** | `.config/nextest.toml` (add `binary(slice56_stateful_models)` and `binary(slice56_stateful_mcp)` to `serial-contended` only if needed for multi-DB contention; verify selector gate) | Verify `bash scripts/tests/test_nextest_config_selectors.sh`. |
| **Polyglot property / boundary tests** | `src/python/tests/test_slice56_hypothesis_boundaries.py` (new), `src/ts/tests/slice56-randomized-boundaries.test.ts` (new) | Uses existing `hypothesis` (`[dev]`/`[test]` extra) and zero-dep seeded PRNG in TS (`node:test`). Verify `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, `ruff`, `pyright`, `tsc --noEmit`. |
| **Product defect fixes (if surfaced)** | Scoped strictly to verified root causes in `fathomdb-engine`, `fathomdb-mcp`, `fathomdb-cli`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi` (zero retrieval-code edits per `seq-445`) | Each defect follows strict RED -> GREEN TDD with deterministic stable regression test and blast-radius verification. |
| **Plan & execution record** | `dev/plans/0.8.38/slice-56/{plan,carbon-review,status}.md` | Coordinator-owned `plan.md` & `carbon-review.md`; worker writes `status.md` inside `s56` worktree. |

## 3. Fuzzing Targets & Campaigns (`cargo +nightly-2026-08-21 fuzz run`)

All fuzz targets must be panic-free, bound per-iteration resource usage (`max_ops`, bounded payload lengths, clean per-iteration subdirs or sidecar cleanup, single reused Tokio runtime in `OnceLock`), and fail loudly on any invariant violation.

### `F56-1` — `fuzz_stage1_wal_lifecycle` (`fuzz/fuzz_targets/fuzz_stage1_wal_lifecycle.rs`)

- **Structure-aware input:** `Arbitrary` sequence of up to `24` operations on a real database paired with an in-memory reference oracle (`BTreeMap<LogicalId, LiveRecord>`, `BTreeSet<SourceId>` queued vs. completed erased canaries, `ExternalPinState`, `ReplicationMode`, `PhysicalErasurePolicy`):
  - `Open { mode: Standard | ExternalLitestream, policy: Autonomous | ExplicitMaintenance | None }` (verifying `ExternalLitestream` fails closed on `None` / `Autonomous`, both fresh and reopened; note `PhysicalErasurePolicy` is immutable once persisted).
  - `OpenReadOnly` / `CloseReadOnly` (0..=2 concurrent `open_readonly` handles in-process).
  - `WriteNode { slot, source_slot, is_canary }` / `ActuateSource { slot, source_slot, is_canary }` (recording exact unique canary strings for erasure verification; includes an optional bulk-page write step `> 1,000` SQLite pages to exercise `wal_autocheckpoint == 0` behaviorally).
  - `Drain { timeout_ms: 0 | 50 | 500 }`.
  - `Compact` (asserting `PASSIVE`-only behavior under `ExternalLitestream`).
  - `Backup` / `SafeExport` + `verify_export_file`.
  - `Status` (asserting `wal_bytes` / `wal_growth_warning` consistency with actual `-wal` file stat).
  - `AcquireExternalWalPin` / `ReleaseExternalWalPin` (real bundled `rusqlite::Connection` executing `BEGIN DEFERRED; SELECT 1 FROM sqlite_master LIMIT 1;`).
  - **Policy-accurate erasure actions:**
    - Under `ExplicitMaintenance`: `Arc<Engine>::begin_erasure_maintenance()` -> `queue_physical_erasure` (valid 32-char lowercase hex idempotency key) -> `complete_physical_erasure(&ticket)`, expecting `Ok(CleanupResult::Incomplete { status })` (`status.blocker` in `{Some(ErasureBlocker::WalCheckpoint), Some(ErasureBlocker::OwnedReaders)}`) whenever pinned by the external `BEGIN DEFERRED` reader or an active `open_readonly` snapshot, and `Ok(CleanupResult::Complete(_))` once unpinned.
    - Under `Standard + Autonomous`: `engine.erase_source(&source_id)`, expecting `Err(EngineError::ErasureIncomplete { stage: "wal_checkpoint", .. })` while pinned by the external reader, and `Ok(_)` once unpinned.
    - Negative policy check: calling `engine.erase_source` under `ExplicitMaintenance` fails closed with `EngineError::Maintenance` / policy error.
  - `CloseAndReopen { mode, policy }`.
- **Invariants:**
  1. Zero panics, zero `SQLITE_CORRUPT`, `PRAGMA integrity_check == "ok"` on reopen.
  2. Active logical-state equivalence: every live oracle record is readable via both writer and `open_readonly`; zero erased records appear as active.
  3. **Path B `Queued` vs. `Complete` GDPR canary invariant (`ADR-0.8.38 #109`):** Backups taken while a ticket is merely `Queued` are allowed to retain canary bytes; once erasure reaches `Complete` (`TRUNCATE` succeeded), raw-byte scans across `[main, -wal, post-erasure backup, post-erasure safe_export]` must find **`0` canary bytes**.
  4. **Behavioral `wal_autocheckpoint == 0` & WAL salt invariant under `ExternalLitestream`:** Across `> 1,000`-page writes and `Compact`/`Drain`, no unsolicited auto-checkpoint occurs (`Engine::status().wal_bytes` matches `stat("-wal")`, and while the external `BEGIN DEFERRED` pin is held, WAL header salt bytes `16..24` never reset unsolicited). (Direct per-connection `PRAGMA wal_autocheckpoint == 0` inspection via `FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST` is paired in `M56-1`.)

### `F56-2` — `fuzz_readonly_admission_sidecars` (`fuzz/fuzz_targets/fuzz_readonly_admission_sidecars.rs`)

- **Structure-aware input:** Starts from a cached clean Schema `41` template DB (`OnceLock`), copies into a fresh per-iteration subdirectory, and applies `Arbitrary` sidecar/filesystem mutations:
  - Main DB header byte flips / truncation / garbage tail.
  - `-wal` absent, `0`-byte, valid header + truncated/corrupt frames, or random bytes.
  - `-shm` absent, `0`-byte, or mutated bytes; `-journal` absent or mutated bytes.
  - `.lock` absent, empty, stale PID, live self PID, invalid UTF-8, or oversized garbage.
  - `.rlock` absent, `0`-byte, non-empty garbage, symlink (dangling or targeting a sentinel file), directory, or Unix FIFO (`mkfifo`).
  - Sidecar symlinks, directories, and Unix FIFOs (`mkfifo`) across all 5 sidecars (`-wal`, `-shm`, `-journal`, `.lock`, `.rlock`).
  - Directory mode `0555` (`#[cfg(unix)]`, skipped if `geteuid() == 0`, with RAII `0755` restore guard on drop).
- **Invariants:**
  1. Zero panics and zero hangs across `Engine::open_readonly`, `Engine::open_with_choice`, `fathomdb_engine::open_exclusive`, and `read_migration_history`.
  2. **`AC-024b` FIFO-safe byte-identity:** The harness's SHA-256 helper MUST check `fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file())` before calling `File::open` (never opening a FIFO or symlink); every refused or read-only open leaves regular `[main, -wal, -shm]` SHA-256 byte-identical, and any symlink target sentinel file retains exact SHA-256.
  3. Zero sidecar leaks: `open_readonly` on an absent DB never creates `.rlock` or `.lock`; `0555` fallback never admits a DB when `-wal` is non-empty, `-shm` exists, or `.lock` is writer-locked.
  4. Strict error precedence: absent DB -> `DatabaseNotFound`; symlink/FIFO/dir sidecar -> fail-closed `Io`/validation error; corrupt header -> `Corruption`/`Storage` (never falsely reported as `DatabaseNotFound` or silently opened).

### `F56-3` — `fuzz_mcp_config_and_roots` (`fuzz/fuzz_targets/fuzz_mcp_config_and_roots.rs`)

- **Structure-aware input:** Exercises raw JSON + structured `Config` builder + real `TempDir` `roots` filesystem layouts + `HostedStorePolicy` + real `Adapter::new` / `Adapter::register_engine_with_policy` (on a reused `OnceLock` Tokio runtime):
  - All `SC-01`–`SC-11` combinations: top-level & per-store `allow_writes`, `create`, `scope`, `sync_mode`, `wal_replication_mode` (`"standard"`, `"external_litestream"`, invalid strings/types), `telemetry_dir`, `allowed_kinds`, `allowed_node_kinds`, `allowed_edge_kinds`, `allowed_collections`, `result_format`, `search_mode`, `idle_timeout_secs`, `admission_cap`, `call_deadline_ms`, `run_limit_ms`.
  - Multi-root `roots` directories with shadowing files, symlinks, non-regular files, and `SC-06` canonical path aliasing.
  - `HostedStorePolicy` combinations against real `open_readonly` and writable (`Standard` / `ExternalLitestream`, scoped / unscoped) `fathomdb_sdk::Engine` instances.
- **Invariants:**
  1. Zero panics on any malformed or adversarial JSON/filesystem layout.
  2. **`SC-09` fail-closed:** `create: true` combined with `wal_replication_mode: "external_litestream"` (`config.rs:883-888`) **must** fail closed.
  3. **`SC-11` fail-closed:** Whenever `telemetry_dir.is_some()` and *any* configured RO store (`allow_writes: false`), *any* `roots` entry, or *any* hosted RO store is present, `Config::from_json_str` / `Config::validate` / `Adapter::register_engine_with_policy` **must** return `Err`.
  4. **`SC-10` & `SC-03` fail-closed:** Registering an `open_readonly` `Engine` with `HostedStorePolicy { allow_writes: true, .. }` **must** fail; registering a writable `Engine` with mismatched `wal_replication_mode`, `sync_mode`, or `scope` **must** fail; specifying `wal_replication_mode: Some(_)` on any RO configured or RO hosted store **must** fail (`SC-03`).
  5. Failed config parse/validation creates zero `.lock`/`.rlock`/DB files on disk.

### `F56-4` — Expanded `fuzz_mcp_jsonrpc` & Stateful `fuzz_mcp_session_lifecycle`

- **Expand `fuzz/fuzz_targets/fuzz_mcp_jsonrpc.rs`:**
  - Add `0.8.38` config fields (`wal_replication_mode`, `telemetry_dir`, `SC-09` `create: true + external_litestream`, `SC-11` RO + `telemetry_dir` invariant checks), full `19` forbidden tools parity with `fathomdb-mcp/tests/slice50_fuzz_regressions.rs`, and exact `0.8.37+` `SearchArgs` wire fields (`collapse: { collapse_by, max_per_group }`, `attributes`, `query_vector`, `frozen_context`, `freeze`, `continuation`, `ce_observations`, `ce_windows`).
- **New `fuzz/fuzz_targets/fuzz_mcp_session_lifecycle.rs`:**
  - Uses a single reused `OnceLock<tokio::runtime::Runtime>` driving real `Adapter::connection()` over `tokio::io::duplex` + `rmcp` client (preserving `only_the_edge_and_main_name_rmcp` in `fathomdb-mcp/tests/manifest.rs`) and a narrow `#[cfg(feature = "test-seams")]` immediate idle-eviction trigger (`Adapter::expire_idle_for_test` draining idle `Ready` managed slots with zero `1 s` sleep).
  - Split cleanly across **two `SC-05`/`SC-06`-compliant `Adapter` topologies** (selected by fuzzer byte):
    - **Topology A (`RO + roots`, `allow_writes: false`):** `ro_cfg` (configured RO store), `ro_root` (`roots`-discovered RO store with live file shadowing), and `hosted_ro` (`open_readonly` registered via `register_engine`). Verifies 7-tool discovery (`list_tools` excludes write/forbidden tools), `writes_disabled` refusal, dynamic `roots` shadowing, and external-writer commit visibility.
    - **Topology B (`Mixed RW + RO + Hosted`, `allow_writes: true`, `roots: []`):** `ro_cfg` (`allow_writes: false`), `rw_a` (`ScopePolicy::single("tenant-a")`, `allowed_node_kinds: ["note"]` on `shared_tenants.sqlite` which was **pre-seeded under `ScopePolicy::single("tenant-b")` with `"SECRET_TENANT_B_CANARY"`** and closed before `Adapter` opens `rw_a`), `rw_b` (`ScopePolicy::single("tenant-b")` on a separate `tenant_b.sqlite`), `hosted_ro` (`open_readonly` on `shared_tenants.sqlite`), and `hosted_rw` (`ScopePolicy::single("tenant-c")` on `hosted_c.sqlite`).
  - Drives up to `16` `Arbitrary` interleaved tool calls per iteration: `list_stores`, `use_store`, `orient`, `search` (text, `attributes`, `collapse`, `query_vector` hybrid, `freeze: true`, `frozen_context`, `continuation` replay/tamper), `fetch`, `expand`, `feedback`, `actuate`, `put_latest_state`, external writer commits (on `ro_cfg`/`ro_root` via separate writer handle), and `expire_idle_for_test()`.
  - **Invariants:**
    1. Zero panics; `list_tools` never includes any forbidden tool (and Topology A exposes strictly the `7` read tools).
    2. RO stores (`ro_cfg`, `ro_root`, `hosted_ro`) always reject `actuate` and `put_latest_state` with structured read-only / write-disabled errors (never `internal` error code, never mutating DB).
    3. **Real in-DB cross-scope non-disclosure (`AC32-MCP-SAFETY-04`):** Because `"SECRET_TENANT_B_CANARY"` lives inside `shared_tenants.sqlite`, no tool response, error message, hint, or continuation returned to `rw_a` (`"tenant-a"`) may ever contain `"SECRET_TENANT_B_CANARY"`.
    4. Write allowlists (`allowed_node_kinds`) strictly block disallowed kinds.

### `F56-5` — `fuzz_cli_doctor_and_config` (`fuzz/fuzz_targets/fuzz_cli_doctor_and_config.rs`)

- **Setup:** Add `clap = { version = "4.5", features = ["derive"] }` and `fathomdb-cli = { path = "../src/rust/crates/fathomdb-cli" }` strictly inside `fuzz/Cargo.toml`.
- **Structure-aware input (real `fathomdb-cli` grammar):**
  - **Mode 0 (Arbitrary & Grammar-Guided `Cli::try_parse_from`):** Fuzz `clap::Parser::try_parse_from` over arbitrary argv slices and structured subcommand invocations using the real CLI flags: `doctor data-plane-integrity --resume <CURSOR> --max-work <N> --max-findings <N> --check <NAME> --unbounded --json <DB>`, `doctor dump-mutations --after-id <N> --limit <N> --json <DB>`, `doctor compact --max-pages <N> --json <DB>`, `doctor status --wal-warn-bytes <N> --json <DB>`, `doctor safe-export <OUT> --manifest <PATH> --json <DB>`, `export --out <PATH> --json <DB>`, `import --in <PATH> --json <DB>`, `migrate --backup-dir <DIR> --plan --dry-run --allow-current --restore <PATH> --json <DB>`, and `recover --accept-data-loss ...`.
  - **Mode 1 (Silent In-Process DB-Bound Seam Fuzzing — Zero Stdout Spam / Zero GPU/nvidia-smi):** Never invoke GPU/platform verbs (`Gpu`, `RerankerGpu`, `CudaAllocator`, `Platform`) in-process (avoids `claim_pool_config` process-once mutation and `nvidia-smi` `2 s` spawns). Instead, feed fuzzer-parsed `--resume` cursor tokens, `--check` sets, `--max-work`/`--max-findings` bounds, and mutated store paths directly into `fathomdb_engine::inspect_data_plane_integrity(&db_path, request)` (taking `DataPlaneIntegrityRequestV1`), `fathomdb_cli::engine_error_to_outcome`, and `fathomdb_cli::outcome_to_exit_code` (against clean, writer-locked, reader-`.rlock`-held, and corrupt-sidecar stores). (Full `--json` stdout schema validation runs against the real `CARGO_BIN_EXE_fathomdb` binary in `M56-3`.)
- **Invariants:** Zero panics on arbitrary argv, mutated `--resume` cursors, or locked/corrupt stores; `outcome_to_exit_code` stays strictly in `{0, 64, 65, 66, 70, 71}`.

### `F56-6` — Refreshed `fuzz_export_and_open_recovery` + Campaign Execution Budget

- Refresh `fuzz_export_and_open_recovery.rs`:
  - Update template name/comments to Schema `41`.
  - **Fix dead Mode 1 (`fuzz_export_and_open_recovery.rs:90`):** Emit `fathomdb_schema::SCHEMA_VERSION` (`41`) (with an occasional mutated version branch) and include `non_canonical_terminal_cursors: []` in Mode 1's `authority` payload so `decode_logical_export_v1` and `restore_logical_archive_v1` actually execute!
  - Include `.rlock` in `cleanup_sidecars` and add an `Engine::open_readonly` recovery pass verifying zero panics and `AC-024b` byte identity.
- **Real time-boxed `cargo +nightly-2026-08-21 fuzz run` campaigns** (all `7` targets, `-max_total_time=45` to `60` s each, `-rss_limit_mb=4096`):
  - `fuzz_stage1_wal_lifecycle`
  - `fuzz_readonly_admission_sidecars`
  - `fuzz_mcp_config_and_roots`
  - `fuzz_mcp_jsonrpc`
  - `fuzz_mcp_session_lifecycle`
  - `fuzz_cli_doctor_and_config`
  - `fuzz_export_and_open_recovery`
- Record exact exec counts, coverage (`cov`/`ft`), corpus seed counts, crashes (`0` after fixes), and wall durations in `dev/plans/0.8.38/slice-56/status.md`.

## 4. Stateful `proptest`, `hypothesis`, and Randomized Boundary Suites

All suites below run under standard stable `cargo test` / `pytest` / `npm test` with zero fuzz dependencies.

### `M56-1` — Engine Stage 1 WAL/GDPR & Consumer Contract Stateful Models (`src/rust/crates/fathomdb-engine/tests/slice56_stateful_models.rs`)

Registered in `fathomdb-engine/Cargo.toml` with `required-features = ["operator", "test-hooks"]` (zero item-level `#[cfg(feature = ...)]` and zero `"skip"`/`"PENDING"` tokens).

1. **Property 1 — Stage 1 WAL/Replication/GDPR Reference-Oracle State Machine (`proptest`):**
   - Drives randomized 12–25 step command sequences across `Standard` and `ExternalLitestream`, `Autonomous` and `ExplicitMaintenance`, concurrent `open_readonly`, `write`, `actuate`, `drain`, `compact`, `backup`/`safe_export`, external `BEGIN DEFERRED` WAL pins, policy-appropriate erasure (`ExplicitMaintenance` `ErasureMaintenance` vs. `Standard`+`Autonomous` `erase_source`), and `close -> reopen`.
   - Asserts exact survivor-set parity with the reference model, Path B `Queued`-vs-`Complete` canary semantics (`0` canary bytes across `[main, -wal, backup, safe_export]` after `Complete`), behavioral `wal_autocheckpoint == 0` & WAL salt stability while pinned under `ExternalLitestream`, `PRAGMA integrity_check == "ok"`, and `inspect_data_plane_integrity` `0` findings.
   - Paired with an isolated child-process `FATHOMDB_WRITER_PRAGMA_WITNESS_FOR_TEST` check verifying `PRAGMA wal_autocheckpoint == 0` on writer + runtime connections under `ExternalLitestream` (`test_slice140_test_seam_boundary.py` clean).
2. **Property 2 — Consumer Write/Actuate/Lifecycle/Erasure/Frozen-Read Model (`MTP-W1..W5`, `MTP-L1..L2`, `MTP-E1..E2`, `MTP-E4`, `MTP-R2.3`, `MTP-R3.2/.3`, `MTP-R4.1`):**
   - Randomized operation sequences verifying:
     - `MTP-W1.1/.2/.4`: atomic canonical+derived+dependency actuation, byte-identical `operation_id` replay idempotency, altered-payload `operation_id_conflict` refusal without side effects, outside-`body` typed properties never leaking into FTS.
     - `MTP-W2.2`: multi-byte UTF-8 `utf8_bytes` partial-span locators matching `body.as_bytes()[start..end]` verbatim.
     - `MTP-W3.1/.2/.3` & `MTP-W5.1/.2/.3`: body-less typed edges, strict dangling-endpoint refusal (`dangling_edge_endpoints == 0`), mixed atomic `node`+`edge`+`op_store` batches, `latest_state` upsert/read, and `t_invalid` single-target edge invalidation.
     - `MTP-W4.1`: half-open `[valid_from, valid_until)` validity windows (`valid_from` inclusive, `valid_until` exclusive) and `_GUARD_VIEW` addressability.
     - `MTP-R2.3`, `MTP-R3.2/.3`, `MTP-R4.1`: `SearchFilter.property_predicates` on `ReadContextV1.eligibility` + `resolve_evidence_many` (`fathomdb#269`), `canonical_page` `page_size`-bound cursor validation, and additive-write frozen-read stability vs. destructive-write `StateDrifted`.
     - `MTP-L1..L2`: `correct` (delete old + insert replacement + dependency), `invalidate` (edge `t_invalid` + endpoint delete), and `refresh_source` chunk retirement (`0` `data-plane-integrity` findings).
     - `MTP-E1..E2`, `MTP-E4`: `remember -> correct -> forget` (`F27-01`), shared-entity orphan GC + `actuate -> purge -> re-actuate` deterministic `logical_id`/`source_id` reuse (`fathomdb#268`), and `WalCheckpoint`-blocked `erase_source` retry returning `completed_pending_erasure == true`.
3. **Property 3 — Bi-Temporal & Multi-Compartment Isolation Model (`MTP-T1..T3`, `MTP-F1`):**
   - `MTP-T1..T3`: randomized revision timelines verifying `as_of` point-in-time retrieval, `what_changed` lineage, **`S4-F11`** (expired transient never resurrects under `mms_state == "adopted"`), bitemporal `graph.expand(as_of_epoch_ms=...)`, and `crossed_boundary_since` grace-window precision.
   - `MTP-F1.1/.2`: randomized 4-compartment datasets (`private/hr`, `board`, `engineering`, `customer:acme`) sharing common `mms_entity` hub nodes (`"Alex"`). Verifies zero cross-compartment leakage across FTS, `canonical_page`, `search_with_evidence`, and 1-hop/2-hop `graph.expand` (both `ScopePolicy` and `PropertyPredicate` compartment filters), followed by randomized single-compartment `erase_sources` cascade with zero surviving erased rows and 100% preservation of surviving compartments and shared entities still referenced elsewhere.

### `M56-2` — Stateful `fathomdb-mcp` Session & Policy Model (`src/rust/crates/fathomdb-mcp/tests/slice56_stateful_mcp.rs`)

- `proptest` state machine over real `Adapter` (`Adapter::connection()` + `tokio::io::duplex` `rmcp` client) across **Topology A (`RO + roots`)** and **Topology B (`Mixed RW + RO + Hosted`, `roots: []`, `shared_tenants.sqlite` carrying `"SECRET_TENANT_B_CANARY"`)**:
  - Randomized tool call sequences (`list_stores`, `use_store`, `orient`, `search` with `attributes`/`collapse`/`query_vector`/`freeze`/`frozen_context`/`continuation`, `fetch`, `expand`, `feedback`, `actuate`, `put_latest_state`, external writer commits, `expire_idle_for_test()`).
  - Asserts `SC-01..SC-11`, real in-DB `AC32-MCP-SAFETY-04` cross-scope non-disclosure, RO write refusal (never `internal`), allowlist enforcement, continuation validity/drift handling, and oracle-matched reads after external commits.

### `M56-3` — CLI Boundary & Randomized Parsing Suite (`src/rust/crates/fathomdb-cli/tests/slice56_cli_boundary_fuzz.rs`)

- Deterministic randomized & boundary suite covering `Cli::try_parse_from` across all subcommands using the real CLI grammar (`--resume`, `--after-id`, `--max-work`, `--max-findings`, `--max-pages`, `--wal-warn-bytes`, positional `<OUT>` on `doctor safe-export`, `--out`/`--in` on `export`/`import`) PLUS real `CARGO_BIN_EXE_fathomdb` execution verifying strict `--json` stdout parsing, malformed/truncated/tampered `--resume` cursor rejection, invalid `--check` filters, live writer vs. reader-only `.rlock` exit `71` JSON schema (`MTP-O1`), and exit-code class bounds `{0, 64, 65, 66, 70, 71}`.

### `M56-4` — Python `hypothesis` & TypeScript Randomized Boundary Suites

- **`src/python/tests/test_slice56_hypothesis_boundaries.py`:**
  - `hypothesis.stateful.RuleBasedStateMachine` + `@given` boundary tests covering both `(Standard + autonomous -> erase_source succeeds)` and `(ExternalLitestream + explicit_maintenance -> erase_source raises MaintenanceError while begin_erasure_maintenance + queue/complete_physical_erasure succeeds)`, `Engine.open_readonly`, `actuate` replay & conflict, mixed `write`, `[valid_from, valid_until)` windows, `backup`, `status` WAL gauge, and `ReadOnlyError` on mutating calls.
- **`src/ts/tests/slice56-randomized-boundaries.test.ts`:**
  - Zero-dep seeded PRNG (`mulberry32`) stateful + boundary suite running `>= 50` randomized multi-step operation sequences (configurable via `FATHOMDB_S56_TS_CASES`) covering both `(standard + autonomous)` and `(external_litestream + explicit_maintenance)` erasure lifecycles, `Engine.openReadonly`, `actuate` replay/conflict, `write`, `backup`, `status`, and `ReadOnlyError` enforcement.
- **Mandatory worktree provisioning & execution (`P2-3`):** Provision checkout-owned `.venv` (`bash scripts/setup-python-owned.sh --provision`) and checkout-owned `src/ts` (`npm ci` + `npm run build:native:debug`) inside `/mnt/data/worktrees/fathomdb-0.8.38-s56` (never borrowing `/home/coreyt/projects/fathomdb/.venv`) and execute both suites for real.

## 5. Acceptance Criteria & Verification Gate

Slice `56` is ready for Carbon Medium code review and merge onto `dev/0.8.38` only when all of the following hold:

1. **Plan Review:** Independent Gemini Carbon Medium review of `dev/plans/0.8.38/slice-56/plan.md` returns `APPROVE` (remanded `P1`/`P2` fixed within `<= 3` rounds).
2. **Real Fuzz Campaigns Executed:** All `7` libFuzzer targets (`5` new + `fuzz_mcp_jsonrpc` + `fuzz_export_and_open_recovery`) compile cleanly under `nightly-2026-08-21` and run real time-boxed `cargo +nightly-2026-08-21 fuzz run` campaigns (`45–60 s` each) with `0` unresolved crashes/invariant failures; minimized seeds saved in `fuzz/corpus/<target>/`; `fuzz/artifacts/` clean/untracked-free.
3. **Multi-Thousand-Case Stateful Campaigns Executed:**
   - Committed defaults in `slice56_stateful_models`, `slice56_stateful_mcp`, `test_slice56_hypothesis_boundaries.py`, and `slice56-randomized-boundaries.test.ts` remain CI-fast (`<= 60 s` per target).
   - Slice `56` executes a **multi-thousand-case** stateful campaign (`PROPTEST_CASES=1000` across `slice56_stateful_models` + `slice56_stateful_mcp`, `>= 1,000` randomized CLI cases in `slice56_cli_boundary_fuzz`, `HYPOTHESIS_MAX_EXAMPLES=1000` in `test_slice56_hypothesis_boundaries.py`, and `FATHOMDB_S56_TS_CASES=500` in `slice56-randomized-boundaries.test.ts` — `> 3,500` stateful/property cases total) and records exact counts and timings in `status.md`.
4. **TDD Defect Closure:** Every verified defect surfaced by fuzzing or model testing is fixed via strict RED -> GREEN TDD with a deterministic stable `#[test]` regression (zero fuzz linkage; zero retrieval-code scope).
5. **Governance & Workspace Gates:**
   - `cargo test --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice50_fuzz_regressions --test slice56_stateful_models` (`ac32_fuzz_01` passes proving zero fuzz deps in all `12` shipping crates and all `14` fuzz targets + non-empty corpora present)
   - `cargo test --locked --offline -p fathomdb-mcp --test manifest --test slice50_fuzz_regressions --test slice56_stateful_mcp`
   - `cargo test --locked --offline -p fathomdb-cli --test slice56_cli_boundary_fuzz --test operator_cli`
   - Checkout-owned Python `.venv/bin/pytest src/python/tests/test_slice56_hypothesis_boundaries.py` + `ruff` + `pyright`
   - Checkout-owned TS `npm run typecheck` + `node --test dist/tests/slice56-randomized-boundaries.test.js`
   - `cargo fmt --all -- --check` + strict `--all-targets -- -D warnings` Clippy across `fathomdb-engine` (`operator test-hooks`), `fathomdb-mcp`, and `fathomdb-cli`
   - `python3 scripts/check-test-target-coverage.py`, `bash scripts/tests/test_nextest_config_selectors.sh`, `python3 scripts/tests/test_slice140_test_seam_boundary.py`, `bash scripts/check-module-boundaries.sh`, `python3 scripts/check-sdk-surface-parity.py`, `bash scripts/check-governed-surface-pin.sh`, `bash scripts/check-release-smoke-sdk-compile.sh`, `bash scripts/agent-lint-md.sh`, `bash scripts/check-release-state-views.sh`.
6. **Code Review:** Independent Gemini Carbon Medium code & verification review of the complete `s56` diff + test receipts returns `APPROVE` (within `<= 4` `FIX-n` rounds).
