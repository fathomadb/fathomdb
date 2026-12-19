---
title: FathomDB 0.8.38 Slice 30 — SDK, CLI & MCP Read-Only Parity + Probe 3B Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-19
---

# Slice 30 Plan — `SDK-CLI-MCP-READONLY-PARITY`

**Profile:** `Full` (governed by [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`plan.md`](../plan.md), locked Gate 1 rulings [`seq-447`, `seq-448`](../prework/gate-1-rulings.md), and [`slice-20/carbon-review.md`](../slice-20/carbon-review.md)).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s30` (branch `feat/0.8.38-s30` cut from `dev/0.8.38` at `d144fa331`).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `30` worker never edits those files.

## 1. Scoped Requirements & Acceptance Criteria

1. **`S30-AC-1` (Governed `Engine::open_readonly` / `openReadonly` & `is_readonly` / `isReadonly` Parity Across Rust, Rust SDK, Python, and TypeScript + Pre-Signed Surface Pin `63 -> 64` / `105 -> 107`):**
   - **Rust facade (`fathomdb`):** `Engine::open_readonly`, `Engine::open_readonly_with_config`, `Engine::open_readonly_with_choice_and_config`, `Engine::is_readonly`, and `EngineError::ReadOnly` already resolve via `pub use fathomdb_engine::...` (`src/rust/crates/fathomdb/src/lib.rs`). Add explicit resolution/parity assertions in `src/rust/crates/fathomdb/tests/{reexports,governed_surface}.rs`.
   - **Rust SDK (`fathomdb-sdk`):**
     - Expose `Engine::open_readonly<P: AsRef<Path>>(path: P, options: OpenOptions) -> Result<Engine>` and `Engine::is_readonly(&self) -> bool` in `src/rust/crates/fathomdb-sdk/src/engine.rs`.
     - Option validation on `Engine::open_readonly` (strictly **before** touching disk): run `guard::path(path)?`; fail closed with `ErrorKind::InvalidArgument` if `options.migrate` is `true`, `options.migrate_backup_dir.is_some()`, OR the caller explicitly opted into creation via `OpenOptions::with_create_if_missing(true)` (tracked via a private `explicit_create_if_missing: bool` field on `OpenOptions` — default `false`, set to `create_if_missing` inside `with_create_if_missing` — so `OpenOptions::default()` works seamlessly while `.with_create_if_missing(true)` fails closed rather than silently no-oping!). Update `OpenOptions::{create_if_missing, with_create_if_missing}` docstrings (`src/rust/crates/fathomdb-sdk/src/options.rs:24-28, 63-67`) to document that `Engine::open_readonly` never creates files and returns `ErrorKind::DatabaseNotFound` with zero sidecars when absent. Forward `options.use_default_embedder` -> `EmbedderChoice::{Default, None}` and `options.config` to `CoreEngine::open_readonly_with_choice_and_config`.
     - Pin `Engine::open_readonly::<std::path::PathBuf>` and `Engine::is_readonly` fn-pointer signatures in `src/rust/crates/fathomdb-sdk/tests/surface.rs`, add SDK coexistence, invalid-option (`migrate`, `migrate_backup_dir`, `with_create_if_missing(true)`), and write-refusal (`ErrorKind::ReadOnly`) tests, and add a compile-checked `Engine::open_readonly` arm to `scripts/release/smoke/registry-sdk.rs` (verified by `scripts/check-release-smoke-sdk-compile.sh`).
   - **Python (`fathomdb-py` + `src/python/`):**
     - Expose `#[staticmethod] #[pyo3(signature = (path, use_default_embedder = false, config = None))] pub(super) fn open_readonly(...) -> PyResult<Self>` and `#[getter] pub(super) fn is_readonly(&self) -> bool` on `_NativeEngine` (`src/rust/crates/fathomdb-py/src/engine.rs`).
     - Expose `@classmethod def open_readonly(cls, path: str, *, config: EngineConfig | None = None, use_default_embedder: bool = False, **engine_config: Any) -> "Engine"` and `@property def is_readonly(self) -> bool` on `fathomdb.Engine` (`src/python/fathomdb/engine.py`), matching `Engine.open`'s `config` + `**engine_config` exclusivity validation and rejecting unknown kwargs (`create_if_missing`, `migrate`, `migrate_backup_dir` fail with `TypeError`).
     - Update `src/python/fathomdb/_fathomdb.pyi` (adding `open_readonly` and `@property def is_readonly(self) -> bool`), `src/python/tests/python_surface_additions.json` (**4** dual-namespace entries emitted by `comparator.parse_python_wrappers`: `fathomdb.Engine.open_readonly`, `fathomdb.engine.Engine.open_readonly`, `fathomdb.Engine.is_readonly`, and `fathomdb.engine.Engine.is_readonly` with exact AST-formatted default args — **do NOT modify `native_stub_sha256`**), `src/python/tests/test_slice130_package_boundary.py` (exact reversal stripping for the Slice `30` `_fathomdb.pyi` lines, mirroring Slice `20`'s `slice20_readonly_stub`), `src/python/tests/test_sdk_surface_parity_oracle.py` (`ENGINE_NON_COMMAND` adds `"is_readonly"`, static locator checks `name in {"open", "open_readonly"}`), and `src/python/tests/test_surface.py` (`_ENGINE_NON_COMMAND` adds `"is_readonly"`, static name maps `"open_readonly" -> "Engine.open_readonly"`).
     - Add Python `open_readonly` coexistence, write-refusal (`ReadOnlyError`), unknown-kwarg `TypeError`, and missing-path zero-footprint tests under `src/python/tests/` (so `scripts/agent-test.sh --tier=heavy --group=python` and `.github/workflows/ci.yml` `verify-python` execute them per `P7-05`, never `verify-fast`). Rebuild the worktree-owned wheel via `bash scripts/setup-python-owned.sh --provision` before running Python tests.
   - **TypeScript (`fathomdb-napi` + `src/ts/`):**
     - Expose `#[napi(factory)] pub async fn open_readonly(path: String, options: Option<EngineOpenOptions>) -> Result<Engine>` (JS `Engine.openReadonly`) and `#[napi] pub fn is_readonly(&self) -> bool` (JS `NativeEngine.isReadonly()`) in `src/rust/crates/fathomdb-napi/src/engine.rs` and `src/ts/src/binding.ts`.
     - Expose `static async openReadonly(path: string, options: EngineOpenOptions = {}): Promise<Engine>` and `readonly isReadonly: boolean` (initialized from `inner.isReadonly()`, matching `readonly config: EngineConfig` so `sdk-surface-parity.test.ts:61` `typeof value === "function"` treats it as state) on `Engine` in `src/ts/src/core.ts`.
     - Option validation precedence in `Engine.openReadonly`: preserve `TypeError` precedence on non-boolean `createIfMissing`/`migrate` and non-string `migrateBackupDir` (matching `Engine.open` lines `409–420`) **before** throwing `InvalidArgumentError` when `createIfMissing === true`, `migrate === true`, or `typeof migrateBackupDir === "string"` (and defensively reject the same in `fathomdb-napi`).
     - Update `src/ts/tests/sdk-surface-parity.test.ts` (`ENGINE_NON_COMMAND` adds `"isReadonly"`, parity assertion `63/63 -> 64/64`), `src/ts/tests/surface.test.ts` (`ENGINE_NON_COMMAND` adds `"isReadonly"`, static mapper maps `"openReadonly" -> "Engine.openReadonly"`), and add TS `openReadonly` coexistence, option-precedence, and `ReadOnlyError` tests.
   - **Conformance manifests & HITL pre-signed pin (`seq-447`):**
     - Add `"engine.open_readonly"` (`state: "live"`, `signed_members: ["Engine.open_readonly", "Engine.openReadonly"]`, `python: engine_static/open_readonly`, `typescript: engine_static/openReadonly`, `rust: engine_static/open_readonly`) to `src/conformance/governed-operation-parity.json` (`63 -> 64`).
     - Add `"Engine.open_readonly"` and `"Engine.openReadonly"` to `src/conformance/governed-surface-allowlist.json` (`105 -> 107`; `core = 5`, `recovery_denylist = 5`, `runtime_controls = 2` unchanged).
     - Update `scripts/governed-surface-pin.json` (`105 -> 107`, updated `sha256`, `git_blob_sha1`, `pinned_at_commit`, `pinned_at_commit_short`, `REPRODUCE THE PIN FROM GIT` comment block at lines `240–243`, and `seq-447` provenance) using an ancestry-preserving two-commit sequence: commit the updated `governed-surface-allowlist.json` first, record its exact commit SHA & blob SHA1 in `scripts/governed-surface-pin.json` in the next commit, and merge `feat/0.8.38-s30` into `dev/0.8.38` with `--no-ff` so `test_check_governed_surface_pin.sh:410-416` resolves `PIN_COMMIT` verbatim.
     - Update `scripts/check-sdk-surface-parity.py` (`RUST_NON_COMMAND` adds `"engine_instance:is_readonly"`), `scripts/tests/test_check_sdk_surface_parity.py` (`105 -> 107`, `63 -> 64`), and `scripts/tests/test_check_governed_surface_pin.sh` (all hardcoded `105` counts & expected allowlist entries at lines `148, 175-282, 312-399, 450, 460, 477, 563`).
     - Regenerate `docs/generated/sdk-operation-map.md` via `python3 scripts/generate-public-docs.py --write` (retaining `SOURCE_URL` at `0.8.37` per `plan.md:29`).

2. **`S30-AC-2` (CLI `doctor` Read-Only Routing, Live `safe-export` & Candidate Smoke Hygiene):**
   - Add `run_doctor_verb_readonly` and `run_doctor_verb_readonly_with_error_outcome` helpers in `src/rust/crates/fathomdb-cli/src/cli/output.rs` calling `Engine::open_readonly(db_path.to_path_buf())` (zero `create_if_missing`, shared `.rlock`, gated `0555` RO-dir fallback).
   - Route the **8** read-only `doctor` verbs in `src/rust/crates/fathomdb-cli/src/cli/doctor.rs` through `open_readonly`:
     1. `SafeExport` (`doctor safe-export` — already backed by Slice `20` `P1-1`'s `Engine::safe_export_staged` `mode=ro` `query_only=OFF` `VACUUM INTO` + `.part.<hex>` + SHA-256 + `PRAGMA integrity_check` + `promote_file_no_clobber` + `.manifest.json`),
     2. `Trace` (`doctor trace`),
     3. `VerifyEmbedder` (`doctor verify-embedder`),
     4. `DumpSchema` (`doctor dump-schema`),
     5. `DumpRowCounts` (`doctor dump-row-counts`),
     6. `DumpProfile` (`doctor dump-profile`),
     7. `OrphanProvenance` (`doctor orphan-provenance`),
     8. `DumpMutations` (`doctor dump-mutations`).
   - Keep `MigrationHistory` (already `.rlock`-shared from Slice `20` `P2-1`), `VerifyExport` (`immutable=1` snapshot), DB-free GPU/cache verbs, and **all** exclusive offline/mutating verbs (`CheckIntegrity`, `DataPlaneIntegrity`, `Compact`, `RecomputeMean`, plus `migrate`, `recover`, `export`, `import`) strictly on their existing exclusive lock paths (`DatabaseLocked` -> exit `71`).
   - Update `t_s34_dump_mutations_lock_held_exits_71` in `src/rust/crates/fathomdb-cli/tests/operator_cli.rs` (and `.config/nextest.toml:11` selector!) to assert: (a) `doctor dump-mutations` succeeds (exit `0`) alongside an active `Engine::open` writer, and (b) exits `71` (`LOCK_HELD`) when exclusive offline maintenance holds `<db>.rlock`.
   - Add live child-process CLI tests in `operator_cli.rs` proving:
     - `fathomdb doctor safe-export` -> `fathomdb doctor verify-export`, plus `trace`, `verify-embedder`, `dump-schema`, `dump-row-counts`, `dump-profile`, `orphan-provenance`, and `dump-mutations` all succeed alongside an active WAL+vector writer (verifying exported snapshot contains live committed data and passes `verify-export`).
     - Running a read-only `doctor` verb (e.g. `fathomdb doctor dump-schema nonexistent.fdb`) fails closed with `DatabaseNotFound` (exit `70`) without creating `nonexistent.fdb` or `nonexistent.fdb.rlock`.
     - `doctor compact`, `doctor check-integrity`, `doctor data-plane-integrity`, `doctor recompute-mean`, `migrate`, and `recover` continue exiting `71` when either a writer or an `open_readonly` reader is active.
   - Harden `scripts/release/smoke/candidate-cli.py` `snapshot()` so product files (`smoke.fdb`, `-wal`, `-shm`) are asserted byte-identical before and after `doctor data-plane-integrity` while explicitly permitting (and asserting `0`-byte length of) the persistent `<db>.rlock` coordination sidecar, and execute `candidate-cli.py` against the built CLI binary during verification.

3. **`S30-AC-3` (`fathomdb-mcp` Read-Only Coexistence, Dynamic `SC-05`/`SC-06` Hardening, `SC-10`, Fail-Closed `SC-11`, `P2-3`, `Nit-1`, and `MR-024.4`):**
   - **Read-only store opening (`src/rust/crates/fathomdb-mcp/src/registry.rs`):** Pass `allow_writes` from `slot.policy` into `open_store`; when `!allow_writes` (both explicit `allow_writes: false` stores and auto-discovered `roots` stores), call `fathomdb_sdk::Engine::open_readonly(path, options)` instead of `Engine::open(path, options)`. Keep `Engine::open` for `allow_writes: true` stores. Verify idle eviction (`start_drain_locked`) and `Adapter::shutdown()` invoke RO `drain()` (bounded no-op `Ok(())`) and `close()` (releasing `.rlock`) cleanly with zero errors or lock residue.
   - **Dynamic `SC-06` & tightened `SC-05` isolation hardening (`P0-1`, `Nit-1`, `src/rust/crates/fathomdb-mcp/src/{config,registry}.rs`):**
     - Tighten `SC-05` in `Config::validate()` (`config.rs:409`) to `if (self.allow_writes || self.any_writes_enabled()) && !self.roots.is_empty()` so per-store `allow_writes: true` cannot coexist with `roots` (matching `dev/interfaces/mcp.md:78`; split `tests/config.rs:52-55` into separate writable-store and `roots` checks).
     - Enforce `SC-06` canonical-path conflict checking **dynamically** in `Config::resolve()` (`config.rs:583-599`), `Config::addressable_names()` (`config.rs:606-623`), and `Registry::ensure_slot()` so any `roots` candidate created after server startup (e.g., by a concurrent external writer or newly added symlink/hardlink) whose canonical path collides with a differently-named `self.stores` entry carrying `allow_writes: true` or incompatible `scope`/`eager`/`create`/`sync_mode` is omitted from `addressable_names()` and fails closed on `resolve()` / `ensure_slot()` instead of opening unscoped!
     - Reject FathomDB/SQLite coordination/WAL sidecar suffixes (`.lock`, `.rlock`, `-wal`, `-shm`, `-journal`) in `parse_roots` (`config.rs:1158-1173`) and skip `.lock`/`.rlock` sidecars during `roots` directory iteration (`Nit-1`).
     - Add RED regression tests in `tests/startup_conflicts.rs` and `tests/stores.rs` proving: (a) per-store `allow_writes: true` + `roots` fails `SC-05`, (b) post-startup file creation in `roots` cannot alias a scoped `stores` entry as unscoped (`SC-06`), and (c) `.rlock` sidecar suffixes/files in `roots` are rejected/skipped.
   - **`SC-10` hosted read-only guard (`src/rust/crates/fathomdb-mcp/src/config.rs` `validate_hosted_policy`):** Reject registering an `open_readonly` `Engine` (`engine.is_readonly() == true`) with `HostedStorePolicy { allow_writes: true, .. }` (`RegisterError::PolicyConflict` / `AdapterError::PolicyConflict`, engine untouched).
   - **Fail-closed `SC-11` (`config.rs` `Config::validate()` + `registry.rs` `register_hosted_with_policy`):**
     - Whenever `telemetry_dir.is_some()` and **any** configured store has `allow_writes: false` OR `roots` is non-empty, fail closed in `Config::validate()` with a dedicated `SC-11` conflict error (matching `SC-05`'s strict global conflict model so unregistered telemetry sinks cannot bypass GDPR physical erasure).
     - Whenever `telemetry_dir.is_some()` and `register_hosted_with_policy` receives `!policy.allow_writes || engine.is_readonly()`, fail closed with `RegisterError::PolicyConflict` (`SC-11`) without touching `engine`.
     - If `telemetry_dir.is_some()` with empty `stores` and empty `roots` (embedded host-only mode), allow `Config::validate()` and enforce `SC-11` at `register_hosted_with_policy` (admitting only writable hosted engines with `allow_writes: true && !engine.is_readonly()`).
   - **Explicit RED-phase migration of all affected MCP tests (`P1-3` & `P1-4`, obeying `AGENTS.md` §5):**
     - Add `Fixture::scoped_store(file, scope, writes)` and non-unlinking `can_lock_rlock_exclusive(path: &Path) -> bool` helpers in `src/rust/crates/fathomdb-mcp/tests/common/mod.rs`.
     - Migrate the **8** lock/drain tests in `tests/lifecycle.rs` (`lines 36, 170-206, 209-223, 257, 274, 326-348, 392`) and `tests/protocol.rs` (`lines 310-326`):
       - On RO stores, assert shared `.rlock` hold/release via `can_lock_rlock_exclusive(&path)` while asserting `can_open(&path)` is `true` (coexistence!).
       - Test `database_locked` in `lifecycle.rs:170-223` both via exclusive `<db>.rlock` against an `allow_writes: false` store AND via `<db>.lock` against an `allow_writes: true, scope: "alpha"` store.
       - Migrate `a_failed_drain_still_closes_and_releases_the_lock` (`lifecycle.rs:326-348`, `F-44`) to `"allow_writes": true, "scope": "alpha"` (using `can_open`) so `Engine::drain()` genuinely fails with `Err(EmbedderRequired)` rather than becoming a vacuous RO no-op.
     - Migrate all **10** `SC-11` test files (`config.rs`, `feedback.rs`, `formats.rs`, `lifecycle.rs`, `protocol.rs`, `readonly.rs`, `schema.rs`, `search_views.rs`, `startup_conflicts.rs`, `stores.rs`):
       - Seed scoped records via `Fixture::scoped_store` wherever a store switches to `allow_writes: true, scope: "alpha"`.
       - Split `tests/schema.rs` into a 7-tool pure-RO pass (`telemetry_dir: None`, covering `feedback` `not_recorded/telemetry_disabled`) AND a 9-tool writable+telemetry pass (`telemetry_dir: Some`, both `"a"` and `"missing"` scoped writable with `create: false`).
       - Update the 3 `Adapter::register_engine` callers with `telemetry_dir` (`feedback.rs:129`, `stores.rs:222`, `search_views.rs:474`) to open scoped engines (`ScopePolicy::single("alpha")`) and call `register_engine_with_policy(..., HostedStorePolicy::new(true))`, and update `Adapter::register_engine` docstrings (`src/lib.rs:94`, `dev/interfaces/mcp.md` §5) noting `register_engine` requires `telemetry_dir: None`.
     - Add dedicated `SC-10` (RO hosted + `allow_writes: true`) and `SC-11` (configured RO + `telemetry_dir`, `roots` + `telemetry_dir`, hosted RO + `telemetry_dir`, hosted `is_readonly` + `telemetry_dir`) regression tests in `tests/startup_conflicts.rs` and `tests/readonly.rs`.
   - **`P2-3` query-embedder usability vs. projection-worker liveness on `open_readonly` (mandatory):**
     - Update the actively stale docstrings in `src/rust/crates/fathomdb-engine/src/projection_generation.rs:2414-2416, 2519-2524`, `dev/interfaces/contracts/projections.md`, and `dev/design/mcp-adapter/design.md`: on `open_readonly`, `usable_embedder` / `runtime_embedder_available` reflects query-time embedder availability (enabling hybrid `search` without false `embedder_unavailable` degradation when `use_default_embedder: true`), whereas background projection workers are inert (`worker_count == 0`, `ProjectionRuntime::readonly_inert`) and `drain()` is a bounded no-op returning `Ok(())` (pending embeddings are driven only by an external writer process).
     - Add an `open_readonly` `fathomdb-mcp` test proving hybrid/vector-capable read-only `search` and `orient` report accurate `usable_embedder` and durable `pending_count` without spawning projection worker threads or emitting false `embedder_unavailable` degradation.

4. **`S30-AC-4` (**Probe 3B** Sustained Multi-Process Writer + `fathomdb-mcp` Read-Only Soak, 2-Core Stress & Cross-OS CI Wiring):**
   - Add dedicated integration test target `src/rust/crates/fathomdb-mcp/tests/probe_3b_readonly_coexistence.rs` using **`common::Spawned::start(&config_path)`** (real child `fathomdb-mcp` binary over stdio JSON-RPC) plus multi-session `Harness`, exercising:
     1. Sustained active writer (`fathomdb_sdk::Engine::open`) issuing canonical + FTS/projected writes alongside concurrent `fathomdb-mcp` read-only sessions executing `orient`, `search`, `fetch`, and `expand`, observing newly committed external writes live without server restart.
     2. MCP frozen reads (`search` with `freeze: true` -> `frozen_context` across `fetch`/`expand`/continuation while the external writer commits new batches, plus `stale_handle`/`store_reopened` across idle close/reopen).
     3. External writer `close()` (unlinking `<db>.lock` while MCP child holds `<db>.rlock`) followed by external writer reopen (`Engine::open`) while MCP stays open and continues serving queries.
     4. Write-tool exclusion (`actuate`/`put_latest_state` absent from `tools/list`), `ErrorKind::ReadOnly` mapping, and clean idle eviction `drain()` + `close()` and shutdown with zero `.rlock` leaks or `-shm` corruption.
   - Teach `scripts/check-low-core-concurrency.sh` per-target package/feature resolution (mapping `probe_3b_readonly_coexistence` / `fathomdb-mcp:probe_3b_readonly_coexistence` to `-p fathomdb-mcp --test probe_3b_readonly_coexistence` with NO `--features "operator test-hooks"`, while keeping `-p fathomdb-engine --features "operator test-hooks"` for engine targets), add `probe_3b_readonly_coexistence` to default targets, and update `scripts/tests/test_check_low_core_concurrency.sh` to verify `--dry-run` output for both crate families.
   - Add `binary(probe_3b_readonly_coexistence)` to `serial-contended` in `.config/nextest.toml` (and update `t_s34_dump_mutations_lock_held_exits_71` selector if renamed), verifying `scripts/tests/test_nextest_config_selectors.sh`.
   - Wire `cargo test --locked -p fathomdb-mcp --test probe_3b_readonly_coexistence -- --nocapture` into the existing cross-OS lock-matrix steps in `.github/workflows/ci.yml` (`windows-wal-attribution` and macOS `native-artifact-runtime-validation`, per `ADR-0.8.38:90`), keeping job conditions and `test_windows_wal_attribution_ci_job.sh` / `test_native_artifact_runtime_validation.sh` / `test_ci_proportional_routing.py` / `actionlint` green.

5. **`S30-AC-5` (Lockstep Interface & Active Design Docs + Public Doc Truth):**
   - Update in the same slice:
     - `dev/interfaces/README.md` (`64` governed ops, `107` allowlist, `50` error classes),
     - `dev/interfaces/contracts/open-config.md` (`engine.open_readonly` contract, RO `close()` releases `.rlock`),
     - `dev/interfaces/contracts/projections.md` (`P2-3` query embedder vs. inert RO projection worker),
     - `dev/interfaces/{rust,rust-sdk,python,typescript,cli,mcp,mcp-tools}.md` (including `SC-01`–`SC-11`, `Adapter::register_engine` `telemetry_dir: None` rule, and `SC-06` hosted-path-alias boundary in `mcp.md` §5),
     - `dev/design/recovery.md` (read-only vs. exclusive offline `doctor` verb table),
     - `dev/design/mcp-adapter/requirements.md` (`SC-01`–`SC-11`, `MR-004.2` read-only coexistence carve-out, and `MR-024.4` supersession under `ADR-0.8.38` §4) and `dev/design/mcp-adapter/design.md` (`SC-10`/`SC-11`, `P2-3`, test matrix),
     - `docs/generated/sdk-operation-map.md` (`python3 scripts/generate-public-docs.py --write`).
   - Keep `public_docs_target_release` omitted from `release-state-0.8.38.json` and keep `0.8.37` public doc truth intact (`python3 scripts/check-public-doc-truth.py`).

## 2. Blast Radius & Explicit Non-Goals

- **Rust crates:** `fathomdb-engine` (`src/projection_generation.rs` docstrings), `fathomdb` (`tests/{reexports,governed_surface}.rs`), `fathomdb-sdk` (`src/{engine,options}.rs`, `tests/surface.rs`, new RO coexistence tests), `fathomdb-py` (`src/engine.rs`), `fathomdb-napi` (`src/engine.rs`), `fathomdb-cli` (`src/cli/{doctor,output}.rs`, `tests/operator_cli.rs`), `fathomdb-mcp` (`src/{config,registry,lib}.rs`, `tests/common/mod.rs`, 10 existing `SC-11` + lock/drain test files, `tests/startup_conflicts.rs`, `tests/readonly.rs`, new `tests/probe_3b_readonly_coexistence.rs`).
- **Bindings:** `src/python/fathomdb/{engine.py,_fathomdb.pyi}`, `src/python/tests/{python_surface_additions.json,test_slice130_package_boundary.py,test_sdk_surface_parity_oracle.py,test_surface.py}` + new Python `open_readonly` tests; `src/ts/src/{core.ts,binding.ts}`, `src/ts/tests/{sdk-surface-parity.test.ts,surface.test.ts}` + new TS `openReadonly` tests.
- **Conformance, scripts, CI & concurrency:** `src/conformance/{governed-operation-parity,governed-surface-allowlist}.json`, `scripts/governed-surface-pin.json`, `scripts/check-sdk-surface-parity.py`, `scripts/check-low-core-concurrency.sh`, `scripts/release/smoke/{registry-sdk.rs,candidate-cli.py}`, `scripts/tests/{test_check_sdk_surface_parity.py,test_check_governed_surface_pin.sh,test_check_low_core_concurrency.sh,test_nextest_config_selectors.sh,test_windows_wal_attribution_ci_job.sh,test_native_artifact_runtime_validation.sh}`, `.config/nextest.toml`, `.github/workflows/ci.yml`, `docs/generated/sdk-operation-map.md`.
- **Docs:** `dev/interfaces/{README,contracts/open-config,contracts/projections,rust,rust-sdk,python,typescript,cli,mcp,mcp-tools}.md`, `dev/design/recovery.md`, `dev/design/mcp-adapter/{design,requirements}.md`.
- **Explicit Non-Goals (deferred to Slices `40`–`60`):**
  - Do NOT add `WalReplicationMode` or Litestream/GDPR replication changes (Slice `40`).
  - Do NOT add coordinated post-`drain()` / bulk-ingest WAL checkpoints (Slice `50`).
  - Do NOT bump version `0.8.37 -> 0.8.38` or flip `public_docs_target_release` / `SOURCE_URL` in `generate-public-docs.py` (Slice `60`).
  - Zero retrieval, ranking, embedder-model, reranker, or CUDA `13.0` scope (`seq-445`).
  - Do NOT modify standalone `continuation_exact` wire format (`hosted.then_some(false)` remains unchanged; callers needing cross-page snapshot isolation under external writers use `frozen_context`).

## 3. Verification Gate (Slice 30)

- TDD RED -> GREEN on:
  - `cargo test --locked --offline -p fathomdb --tests`
  - `cargo test --locked --offline -p fathomdb-sdk --tests`
  - `cargo test --locked --offline -p fathomdb-cli --tests`
  - `cargo test --locked --offline -p fathomdb-mcp --tests` (including `--test probe_3b_readonly_coexistence`)
- Candidate CLI smoke against built binary:
  - `python3 scripts/release/smoke/candidate-cli.py target/debug/fathomdb 0.8.37`
- Python owned-wheel rebuild (`bash scripts/setup-python-owned.sh --provision`) + `pytest src/python/tests` (`test_sdk_surface_parity_oracle.py`, `test_slice130_package_boundary.py`, `test_surface.py`, `test_native_stub_surface.py`, `test_errors.py`, and new `open_readonly` tests)
- TypeScript native build & tests (`npm --prefix src/ts ci` if needed, `npm --prefix src/ts run build`, `npm --prefix src/ts test` including `sdk-surface-parity.test.ts`, `surface.test.ts`, and new `openReadonly` tests)
- Conformance & pin gates:
  - `python3 scripts/check-sdk-surface-parity.py`
  - `bash scripts/check-governed-surface-pin.sh`
  - `bash scripts/tests/test_check_governed_surface_pin.sh`
  - `python3 -m unittest scripts/tests/test_check_sdk_surface_parity.py`
  - `python3 scripts/generate-public-docs.py --check`
  - `python3 scripts/check-public-doc-truth.py`
- Cross-cutting fast guards (`RELEASE-AND-SLICE-PLANNING-TEMPLATE.md` §2.5):
  - `cargo check --workspace --all-targets --all-features`
  - `bash scripts/check-release-smoke-sdk-compile.sh`
  - `bash scripts/check-module-boundaries.sh`
  - `bash scripts/check-low-core-concurrency.sh --iterations 2 --target probe_3b_readonly_coexistence`
  - `bash scripts/tests/test_check_low_core_concurrency.sh`
  - `bash scripts/tests/test_nextest_config_selectors.sh`
  - `bash scripts/tests/test_windows_wal_attribution_ci_job.sh` & `bash scripts/tests/test_native_artifact_runtime_validation.sh`
  - `bash scripts/tests/test_agent_test_tiers.sh` & `python3 scripts/tests/test_ci_proportional_routing.py`
  - `bash scripts/agent-lint.sh` & `bash scripts/agent-typecheck.sh`
