---
title: FathomDB 0.8.38 Slice 58 — Pre-Qualification Review Remediation Plan
status: DRAFT
target_release: 0.8.38
date: 2026-12-20
---

# Slice 58 Plan — `PRE-QUAL-REVIEW-REMEDIATION`

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and [`cross-cutting-change-checklist.md`](../../../design/cross-cutting-change-checklist.md)).
**Candidate Baseline:** `dev/0.8.38` @ `e58c6741a` (Slices `10`, `20`, `30`, `40`, `50`, `55`, `56`, `57` landed; `54` commits / `349` files over `d2b4a6f92`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s58` (branch `feat/0.8.38-s58`, cut from `dev/0.8.38` after independent Gemini Carbon Medium plan review returns `APPROVE`).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `58` workers never edit those files.

## 1. Purpose, Scope & Incoming-Reviewer Intake

An independent 3-reviewer adversarial audit of `dev/0.8.38` (`d2b4a6f92..e58c6741a`) surfaced **4 `P1` release blockers**, **8 `P2` correctness/compatibility/oracle findings**, and a **QEMU/KVM mid-`INFLIGHT` cut-point evidence gap** on the three new `0.8.38` power-loss scenarios. All 12 findings and the retained KVM `oracle.log` evidence were verified genuine directly against `e58c6741a`.

Slice `58` holds **Slice `60` (`QUALIFICATION-DOCS-AND-PREPUBLISH`)** until:

1. All **4 `P1` blockers** and **8 `P2` findings** below are resolved via strict **TDD RED -> GREEN** with deterministic regression tests.
2. The **3 `0.8.38` QEMU/KVM `dm-flakey` scenarios** are strengthened to prove genuine mid-`INFLIGHT` interruption + verified checkpoint execution (`P2-08`) and re-executed live over `/dev/kvm`.
3. **Incoming reviewer findings intake:** Any additional verified `P1`/`P2` findings raised by the Slice `58` Carbon Medium plan/code reviewers or other incoming independent reviews before Slice `60` are triaged and remediated in-slice under the same TDD RED -> GREEN discipline (and optional non-blocking Slice `57` Carbon `Nit-1..Nit-3` polish may be folded cleanly where already touching those files).

### Hard Guardrails

- **Zero retrieval-code scope (`seq-445`):** Do NOT modify retrieval, ranking, embedder, reranker, or CPU batch-pacing code. If any incoming finding falls inside retrieval code, capture a minimized reproducer and escalate to owner HITL before mutating retrieval code.
- **Zero schema or unapproved governed-surface churn:** Schema stays `41`; governed surface pins (`scripts/governed-surface-pin.json`: `64` governed ops / `107` allowlist / `50` shared error classes) remain unchanged.
- **Zero mocked databases or locks (`AGENTS.md` §10):** Every regression test hits real SQLite databases, real OS locks, real multi-process children, real CLI/MCP binaries, and real KVM block faults.
- **Never touch `/home/coreyt/projects/fathomdb`.** All work lives in `/mnt/data/worktrees/fathomdb-0.8.38` (coordinator) and `/mnt/data/worktrees/fathomdb-0.8.38-s58` (implementer).

## 2. File Ownership & Blast Radius

| Workstream / Findings | Owned Files (Edit / Create) | Contracts & Gates Affected |
| --- | --- | --- |
| **`P1-1`, `P1-2`, `P1-3`, `P2-05` (Open, POSIX lock lifetime, immutable fallback, SHM restoration, Litestream preflight)** | `src/rust/crates/fathomdb-engine/src/open.rs`, `src/rust/crates/fathomdb-engine/src/migration_runner.rs`, `src/rust/crates/fathomdb-engine/src/erasure_maintenance.rs` (if preflight helper touched), `src/rust/crates/fathomdb-engine/tests/slice20_open_readonly_locking.rs`, `src/rust/crates/fathomdb-engine/tests/slice40_stage1_replication_gdpr.rs`, `src/rust/crates/fathomdb-engine/tests/slice58_remediation.rs` (new, `required-features = ["operator", "test-hooks"]`), `src/rust/crates/fathomdb-engine/Cargo.toml` | `ADR-0.8.38 #108`, `ADR-0.8.38 #109`, `AC-024b`, `check-module-boundaries.sh`, `check-test-target-coverage.py`, `check-low-core-concurrency.sh`, `.config/nextest.toml`. |
| **`P2-01` (Dependency closure RO visibility)** | `src/rust/crates/fathomdb-engine/src/dependency_closure.rs`, `src/rust/crates/fathomdb-engine/tests/slice58_remediation.rs` | Cross-process `open_readonly` snapshot coherence (`ADR-0.8.38 #108`). |
| **`P2-06` (Post-drain deadline recheck)** | `src/rust/crates/fathomdb-engine/src/wal_runtime.rs`, `src/rust/crates/fathomdb-engine/tests/slice50_coordinated_wal_checkpoints.rs` | `ADR-0.8.38 #109`, `AC-018` drain deadline bound. |
| **`P2-07` (`safe_export` `.sha256` companion)** | `src/rust/crates/fathomdb-engine/src/day2_ops.rs`, `src/rust/crates/fathomdb-engine/tests/slice55_almost_escape_hunt.rs` / `slice58_remediation.rs`, `src/rust/crates/fathomdb-cli/tests/operator_cli.rs` | `ADR-0.8.38 #109` Path B, `verify_export_file`, rollback & case-insensitive collision safety. |
| **`P2-02` (Live `doctor` snapshot pinning)** | `src/rust/crates/fathomdb-cli/src/cli/doctor.rs` (and engine read helpers `trace_source_ref` / `dump_row_counts` in `fathomdb-engine/src/operator/`), `src/rust/crates/fathomdb-cli/tests/operator_cli.rs` / `slice58_remediation.rs` | `ADR-0.8.38 #108` live read-only diagnostics consistency. |
| **`P1-4`, `P2-04` (MCP canonicalization & root suffix validation)** | `src/rust/crates/fathomdb-mcp/src/config.rs`, `src/rust/crates/fathomdb-mcp/src/registry.rs`, `src/rust/crates/fathomdb-mcp/tests/{startup_conflicts,stores}.rs` | `SC-06`, `SC-01`–`SC-11`, `MR-070.2`, `AC32-MCP-SAFETY-04`. |
| **`P2-03` (Python `EngineConfig` positional compatibility)** | `src/python/fathomdb/config.py`, `src/python/tests/test_slice40_replication_status.py` (or dedicated positional regression test) | Python SDK `0.8.37 -> 0.8.38` positional constructor compatibility, `ruff`, `pyright`, `check-sdk-surface-parity.py`. |
| **`P2-08` + KVM mid-`INFLIGHT` cut-point tightening** | `src/rust/crates/fathomdb-tc5-benchmark/src/bin/fathomdb-dmflakey-harness.rs`, `scripts/run-dmflakey-campaign.sh`, `.config/nextest.toml`, `scripts/check-low-core-concurrency.sh` (if wiring `slice58_remediation`) | `eval-only` `fathomdb-tc5-benchmark` (`publish = false`), outside-git `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm`, zero host `sudo`, `test_nextest_config_selectors.sh`. |
| **Incoming reviewer findings & Slice 57 optional nits** | Scoped strictly to verified non-retrieval root causes (e.g., optional `test_slice57_consumer_e2e.py:1693`, `test_slice57_polyglot_chaos_soak.py:167`, `run-dmflakey-campaign.sh:809`) | Strict RED -> GREEN TDD + zero `seq-445` violation. |
| **Plan & execution record** | `dev/plans/0.8.38/slice-58/{plan,carbon-review,status}.md` | Coordinator owns `plan.md` & `carbon-review.md`; worker writes `status.md` in `s58` worktree. |

## 3. Detailed Remediation Specifications

### Group A — `P1` Release Blockers (`P1-1` – `P1-4`)

#### `P1-1` — Writer Admission Must Never Release Another Same-Process Reader's SQLite POSIX Locks (`open.rs:540-595`)

- **Root Cause:** `read_sqlite_header_user_version(path)` (`open.rs:540`) opens a raw `File` descriptor on the main SQLite DB file via `open_regular_file_nofollow` and drops it at function exit. On Unix/POSIX, closing **any** file descriptor on an inode releases **all** process-wide `fcntl` record locks held on that inode — silently dropping another same-process `open_readonly` engine's SQLite locks while SQLite's internal lock table still assumes they are held, allowing an external writer to checkpoint and unlink `-wal`/`-shm` underneath the active reader.
- **Required Fix:**
  - Eliminate raw `open`/`close` of the main SQLite database file in `read_sqlite_header_user_version` / `read_schema_version_without_shm_restore` (and audit every other raw `File::open` / `fs::read` on the main DB inode inside `open.rs` and `migration_runner.rs` that can run while a same-process SQLite connection may be open!).
  - Route header & schema probing strictly through SQLite-managed connections (`SQLITE_OPEN_READ_ONLY` / `immutable=1` when `-shm` absent and `-wal` absent/empty, or `mode=ro` WAL-aware probe via `rusqlite::Connection`, which shares SQLite's process-wide `unixInodeInfo` lock-tracking table and never drops live sibling locks on close!). Ensure `validate_sqlite_sidecars` / symlink checks use `std::fs::symlink_metadata` (`lstat`, zero `open`/`close` on the DB inode!).
- **TDD RED -> GREEN Regression:** In `slice58_remediation.rs`: open a same-process `Engine::open_readonly` (holding an active read transaction / frozen snapshot), attempt a same-process writer `Engine::open` that fails admission (e.g., against an external writer holding `.lock` OR policy/version refusal), then run repeated external child writer `open -> write -> close` restarts (triggering WAL checkpoints / `-shm` unlink attempts) and assert the original same-process `open_readonly` handle retains its SQLite WAL lock cleanly, experiences zero `SQLITE_IOERR`/`SQLITE_CORRUPT`/missing-WAL failures, and continues reading consistent snapshot state.

#### `P1-2` — `immutable=1` Fallback Must Maintain Lifetime Exclusion (`open.rs:1290-1330, 3008-3032`)

- **Root Cause:** `check_ro_dir_immutable_preconditions` probes `<db>.lock` with `try_lock_shared()` and immediately calls `drop(file)` (`open.rs:1296`), and `open_readonly_inner` sets `rlock_file = None` (`open.rs:3008, 3031`) when entering `immutable=1` fallback. If directory permissions subsequently change (e.g., `0555 -> 0755`) or a writable host mounts the same directory, a writer or offline maintenance operation can acquire `.lock`/`.rlock` and mutate the DB while the `immutable=1` reader remains open and oblivious to WAL changes.
- **Required Fix:**
  - Preserve lifetime exclusion whenever entering `immutable=1`:
    1. Keep any acquired shared `<db>.rlock` handle alive on the `Engine` (never discard `rlock_file = None` if `.rlock` was opened read-only and `try_lock_shared()` succeeded!).
    2. If `<db>.rlock` does not exist (and cannot be created because the directory is `0555`/`EROFS`), retain the shared-locked `<db>.lock` `File` handle (`try_lock_shared()`) for the full lifetime of the `immutable=1` `Engine` (stored on the engine's read-only lock guard so it is released only on `Engine::close()` / `Drop` — blocking both subsequent writers acquiring exclusive `.lock` and offline maintenance acquiring `.lock -> .rlock`!).
    3. If **neither** `<db>.rlock` nor `<db>.lock` exists in a read-only directory (a completely lockfile-free `0555` directory where `chmod 0755` could allow a new `.lock` to be created without contending with any held lock), either verify the exact `ADR-0.8.38 #108` contract for genuinely lockfile-free read-only mounts (documenting / gating cleanly if only lockfile-present RO dirs can hold lock exclusion vs. refusing `immutable=1` when neither `.rlock` nor `.lock` exists — analyze carefully in Slice `58` Carbon plan review!).
- **TDD RED -> GREEN Regression:** Open an `immutable=1` `open_readonly` handle in a `0555` directory (with `.lock` and/or `.rlock` present), `chmod 0755` the directory while the `immutable=1` reader stays open, and assert that both an external child writer `Engine::open` AND offline maintenance (`open_exclusive` / `compact_offline` / `fathomdb doctor data-plane-integrity`) fail closed with `DatabaseLocked` / exit `71` until the `immutable=1` reader closes!

#### `P1-3` — Never Destructively Restore (`truncate`/`rewrite`/`unlink`) `-shm` When External SQLite / Litestream Readers May Be Active (`open.rs:1668-1699`, `migration_runner.rs:1504-1525`)

- **Root Cause:** Holding exclusive `<db>.rlock` excludes FathomDB `open_readonly` readers, **not** external non-FathomDB SQLite readers such as Litestream (which hold SQLite `BEGIN DEFERRED` WAL locks directly on the DB/SHM files without touching `.rlock`). Both `open.rs:1668-1699` and `migration_runner.rs:1504-1525` still capture `ShmSnapshot` and invoke `shm.restore()` (truncating/rewriting or unlinking `-shm`), including on a successful `migrate=true` reopen of an already-current Schema `41` DB (`migration_runner.rs:1524`)! Truncating `-shm` under an active `mmap`'d external SQLite reader causes `SIGBUS` or WAL-index corruption.
- **Required Fix:**
  - Eliminate destructive `ShmSnapshot::restore()` across `open.rs` and `migration_runner.rs` whenever `-shm` already exists (or whenever external SQLite users may remain active — specifically: never overwrite, truncate, or unlink a pre-existing `-shm`!).
  - When `-shm` does **not** exist and `-wal` is absent/empty, use non-creating `immutable=1` probes (creating zero `-shm` in the first place, making `ShmSnapshot` unnecessary!). When `-shm` already exists (e.g., active Litestream reader or uncheckpointed WAL), probe via SQLite `mode=ro` without capturing/restoring `-shm` (never touching `-shm` on either success or refusal, and never calling `shm.restore()` on `stage2.seen_version == target_version`!).
  - Verify `AC-024b` byte-identity tests still pass (no `-shm` creation on absent-`-shm` clean stores, and zero `-shm` truncation/unlink on pre-existing `-shm` stores).
- **TDD RED -> GREEN Regression:** Spawn a persistent external bundled-SQLite child process holding an active `BEGIN DEFERRED` WAL read transaction (mmap'd `-shm`, recording `-shm` inode + initial bytes and running continuous read queries), then execute BOTH successful (`open`, `open(..., migrate: true)` on current Schema `41`, `open_readonly`) AND rejected (policy mismatch, `ExternalLitestream + Autonomous`, invalid config) reopen paths — observing zero `-shm` unlink/inode change, zero truncation, zero `SIGBUS`/errors in the persistent external reader!

#### `P1-4` — MCP Canonical Alias Enforcement Must Match OS / Engine Filesystem Canonicalization (`fathomdb-mcp/src/config.rs:607-628, 1011-1045`)

- **Root Cause:** `canonical_target_path(path)` in `fathomdb-mcp/src/config.rs:1011-1032` calls `lexical_normalize(path)` **before** `fs::canonicalize(...)`. On POSIX/Windows, a path containing `<dir-symlink>/../target.sqlite` resolves `..` relative to the symlink's *target* directory in OS `fs::canonicalize` (and in `fathomdb-engine`), whereas `lexical_normalize` pops `<dir-symlink>` first, producing a completely different path! That breaks `SC-06` and lets dynamic `roots` discovery expose an unscoped alias of a scoped explicit store.
- **Required Fix:**
  - Call `fs::canonicalize(path)` on the **original** (un-collapsed) path first!
  - Only when the leaf file does not yet exist (e.g., `create: true`), walk ancestor prefixes of the original path (handling `..` via OS resolution on the deepest existing prefix, NEVER collapsing `<symlink>/..` lexically before canonicalizing existing symlinks!), matching `fathomdb-engine`'s `canonical_database_path` semantics identically.
  - Enforce canonical alias checks consistently across startup `Config::validate()`, dynamic `roots` discovery (`is_root_candidate_conflicting`), `list_stores` name enumeration, and first admission in `Registry`.
- **TDD RED -> GREEN Regression:** Create `<tmp>/real/sub/scoped.sqlite` (seeded with default-scope and `tenant-a` rows), create directory symlink `<tmp>/link -> <tmp>/real/sub`, configure explicit scoped store at `<tmp>/link/../sub/scoped.sqlite` (or `<tmp>/real/sub/scoped.sqlite` vs `<tmp>/link/../...`) alongside a `roots` directory containing `<tmp>/real/sub`. Assert `Config::validate()` / `resolve()` / `list_stores` / first admission all detect the exact same canonical target and reject or suppress the incompatible unscoped alias (`SC-06`), with zero default-scope data disclosure!

---

### Group B — `P2` Correctness, Compatibility & Qualification Findings (`P2-01` – `P2-08`)

1. **`P2-01` (`dependency_closure.rs:2385` — RO closure visibility boundary):**
   - Replace `self.next_cursor.load(Ordering::SeqCst)` inside `read_dependency_closure_status` (or refresh when `self.is_readonly`) with the persisted boundary read via `load_next_cursor` inside the **same** `BEGIN DEFERRED` read transaction snapshot that reads the closure row.
   - **RED -> GREEN Test:** Open a long-lived `open_readonly` handle before an external writer commits a new actuation + erasure closure proof (`proof_write_boundary > ro_open_cursor`), then call `read_dependency_closure_status` on the existing `open_readonly` handle — must return `Ok(Some(status))`, never `Err(EngineError::Storage)`.
2. **`P2-02` (`fathomdb-cli/src/cli/doctor.rs:119,136` + engine `trace_source_ref` / `dump_row_counts` — single read snapshot):**
   - Pin one `rusqlite::Transaction::new_unchecked(..., TransactionBehavior::Deferred)` + `tx.commit()` inside `Engine::trace_source_ref` and `Engine::dump_row_counts` (and check any sibling read-only doctor helper querying multiple tables) so live `open_readonly` reports never combine node counts/rows from before a commit with edge counts/rows from after it.
   - **RED -> GREEN Test:** Concurrent writer committing atomic `(node + edge)` pairs while a live `open_readonly` reader repeatedly invokes `trace_source_ref` and `dump_row_counts` — assert edge count never exceeds or lags its paired node count across every report!
3. **`P2-03` (`src/python/fathomdb/config.py:116` — Python `EngineConfig` positional compatibility):**
   - Move `wal_replication_mode: Literal["standard", "external_litestream"] | None = None` to the **end** of the `EngineConfig` dataclass fields (after `scope_policy`, preserving 100% positional compatibility with `0.8.37`!).
   - **RED -> GREEN Test:** Assert `EngineConfig(None, "full", 4).embedder_pool_size == 4` and `EngineConfig(None, None, None, 4).scheduler_runtime_threads == 4`, AND `EngineConfig(wal_replication_mode="external_litestream").wal_replication_mode == "external_litestream"`.
4. **`P2-04` (`fathomdb-mcp/src/config.rs:1327` — shared `roots` suffix validation in `Config::validate()`):**
   - Extract `validate_root_suffix(index, suffix)` and call it from **both** `parse_roots` and `Config::validate()` so hand-constructed `Config { roots: vec![Root { suffix: "../.lock", .. }], .. }` structs fail closed identically to JSON configs (rejecting empty string, `/`, `\`, `..`, and `.lock`/`.rlock`/`-wal`/`-shm`/`-journal` sidecar suffixes).
   - **RED -> GREEN Test:** Unit/integration tests constructing programmatic `Config` structs with invalid `Root.suffix` values asserting `Config::validate()` and `Adapter::new()` reject every one.
5. **`P2-05` (`open.rs:2904-2908` — `ExternalLitestream` policy refusal creates zero sidecars when `.rlock` already exists):**
   - Remove the `rlock == NotFound` gate on the non-creating `ExternalLitestream` policy refusal preflight (or perform the `immutable=1` / zero-sidecar preflight whenever `wal_replication_mode == ExternalLitestream` and `has_no_shm_and_empty_wal(&canonical_path)`, regardless of whether `<db>.rlock` already exists from a prior clean close!).
   - **RED -> GREEN Test:** Open & cleanly close an ordinary `Autonomous` store (which leaves 0-byte `<db>.rlock` on disk), confirm `-shm` and `-wal` are absent, attempt `Engine::open_readonly` with `WalReplicationMode::ExternalLitestream`, assert `ExternalLitestreamRequiresExplicitMaintenance` AND assert **`!shm.exists()` and `!wal.exists()`** (zero newly-created SQLite sidecars!).
6. **`P2-06` (`wal_runtime.rs:1122-1137` — post-mutex deadline recheck before `PASSIVE`):**
   - Immediately after acquiring `self.try_lock_writer_bounded(...)` (and before executing `run_wal_checkpoint_passive_raw`), recheck `if Duration::from_millis(timeout_ms).saturating_sub(started.elapsed()).is_zero() { emit_wal_checkpoint_skip_debug("post_drain", "deadline_expired", None); return; }`.
   - **RED -> GREEN Test:** Hold the writer connection mutex until `timeout_ms` elapses (releasing right at/after expiry), assert `coordinate_post_drain_wal_checkpoint` skips `PASSIVE` (`post_drain_passive_runs == 0`).
7. **`P2-07` (`day2_ops.rs:440-475` — `safe_export` `.sha256` companion with collision protection & rollback):**
   - Update `safe_export_staged` to also stage, `sync_all`, and atomically promote `<target_out>.sha256` (matching `Engine::backup` format `{sha256_hex}  {file_name}\n`, checking case-insensitive collisions with `target_out`, `target_manifest`, live DB/sidecars, and pre-existing `<target_out>.sha256`, and rolling back `<target_out>` and `<target_out>.sha256` cleanly if manifest or `.sha256` staging/promotion fails!).
   - **RED -> GREEN Test:** Call `Engine::safe_export` (and CLI `fathomdb doctor safe-export`) with a **custom** `--manifest /other/dir/custom.manifest.json`, then run `verify_export_file(&out)` / `fathomdb doctor verify-export --json <out>` — must succeed (`status == "clean"`); also test pre-existing `<out>.sha256` collision refusal and rollback cleanliness.
8. **`P2-08` + QEMU/KVM Mid-`INFLIGHT` Power-Loss Proof (`fathomdb-dmflakey-harness.rs:749` & `scripts/run-dmflakey-campaign.sh`):**
   - **Actual checkpoint telemetry (`P2-08`):** In `fathomdb-dmflakey-harness.rs` (enable `test-hooks` on `fathomdb-engine` inside `eval-only` `fathomdb-tc5-benchmark/Cargo.toml` — zero shipping impact!), read `engine.coordinated_wal_checkpoint_stats_for_test()` before and after `engine.drain(5_000)` and emit the **actual** executed checkpoint counts/outcome (`passive_delta`, `restart_delta`, `wal_bytes_before`, `wal_bytes_after`), asserting in `verify` that at least one genuine `RESTART` checkpoint (`restart_delta > 0`) AND at least one `PASSIVE` checkpoint (`passive_delta > 0`) actually executed!
   - **Prove genuine mid-`INFLIGHT` interruption (fix the `49/49`, `40/40`, `14/14` oracle gap):**
     - Eliminate dead inter-step `sleep` between `ACK` and the next `INFLIGHT` inside the 3 new `poweroff` loops (or emit `INFLIGHT` immediately, perform sustained active work / padded multi-MiB `backup`/`safe_export`/`drain`/`complete_physical_erasure` so the VM spends >95% of wall time inside the targeted `INFLIGHT` operation rather than sleeping between `ACK`s!).
     - In `scripts/run-dmflakey-campaign.sh` (or `fathomdb-dmflakey-harness verify`), **assert** for all 3 targeted power-loss scenarios that the cut landed genuinely mid-`INFLIGHT` (`highest_inflight_seq > last_acked_seq` AND the interrupted `INFLIGHT` op is one of the targeted operations: `backup`/`safe_export`, `drain`, or `explicit_complete_erasure`!).
     - Re-run the live QEMU/KVM campaign in `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm` across all 4 cases (`full_active_commit_poweroff`, `full_backup_safe_export_part_poweroff`, `full_post_drain_ckpt_ro_poweroff`, `full_litestream_explicit_truncate_poweroff`) and record exact `highest_inflight_seq > last_acked_seq` proof + `restart_delta > 0` proof in `status.md`!

## 4. Verification & Independent Re-Review Gate

Slice `58` is complete only when:

1. Independent Gemini Carbon (Medium) plan review of `dev/plans/0.8.38/slice-58/plan.md` returns `APPROVE`.
2. Every one of the **4 `P1`s**, **8 `P2`s**, and any incoming reviewer findings has a committed deterministic TDD RED -> GREEN regression test.
3. Live QEMU/KVM `dm-flakey` `4/4` passes (`all_ok: true`, zero host `sudo`) with proven `highest_inflight_seq > last_acked_seq` on the targeted operations and verified `RESTART` checkpoint execution (`P2-08`).
4. Full affected workspace & governance gates pass in `/mnt/data/worktrees/fathomdb-0.8.38-s58`:
   - `cargo fmt --all -- --check`
   - Strict `--all-targets -- -D warnings` Clippy across `fathomdb-engine` (`operator test-hooks`), `fathomdb-mcp`, `fathomdb-cli`, `fathomdb-tc5-benchmark`
   - `cargo test --locked --offline` across `fathomdb-engine` (`slice20`, `slice40`, `slice50`, `slice55`, `slice56`, `slice58_remediation`, `op_hooks_suite`), `fathomdb-mcp` (`--tests`), `fathomdb-cli` (`operator_cli`, `migrate_cli`, `slice56_cli_boundary_fuzz`, `slice57_migrate_recover_e2e`), `fathomdb-tc5-benchmark --bin fathomdb-dmflakey-harness`
   - Checkout-owned Python wheel rebuilt (`bash scripts/setup-python-owned.sh --build`) + `ruff` + `pyright` + `pytest` (`test_slice40_replication_status.py`, `test_slice50_evidence.py`, `test_slice56_hypothesis_boundaries.py`, `test_slice57_*.py`, and new `P2-03` positional test)
   - `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset`
   - `python3 scripts/check-test-target-coverage.py`, `bash scripts/tests/test_nextest_config_selectors.sh`, `python3 scripts/tests/test_slice140_test_seam_boundary.py`, `bash scripts/check-module-boundaries.sh`, `python3 scripts/check-sdk-surface-parity.py`, `bash scripts/check-governed-surface-pin.sh`, `bash scripts/check-release-smoke-sdk-compile.sh`, `bash scripts/run-dmflakey-campaign.sh --self-test`, `bash scripts/agent-lint-md.sh`, `bash scripts/check-release-state-views.sh`.
5. Independent Gemini Carbon (Medium) adversarial code & verification review returns `APPROVE` (confirming all 4 `P1`s, all 8 `P2`s, KVM mid-`INFLIGHT` evidence, and zero `seq-445` drift), Slice `58` merges `--no-ff` onto `dev/0.8.38`, `release-state-0.8.38.json` advances cleanly to **Slice `60`**, and `/mnt/data/worktrees/fathomdb-0.8.38-s58` is pruned.
