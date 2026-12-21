---
title: FathomDB 0.8.38 Slice 58-b (58.5) — Inspector 0.8.38 Parity Plan
status: DRAFT
target_release: 0.8.38
date: 2026-12-20
---

# Slice 58-b (`58.5`) Plan — `INSPECTOR-0838-PARITY`

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and owner ladder amendment `seq-453` `LADDER-AMEND-038-S58B`).
**Machine Slice ID:** `58.5` (dotted numeric ID required by `scripts/check-release-state-views.sh` and `scripts/check-board-currency.sh`; referred to in human prose as **Slice `58-b`**).
**Candidate Baseline:** `dev/0.8.38` after Slice `58` landing (`826e524f6` / `805c869b8`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s58b` (branch `feat/0.8.38-s58b`, cut from `dev/0.8.38` after independent Gemini Carbon Medium plan review returns `APPROVE`).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `58-b` workers never edit those files.

## 1. Purpose & Parity Gap Analysis

An audit of `src/inspector/` after Slice `58` confirmed `0` commits under `src/inspector/` in `0.8.38`. While Schema `41` layout validation remains compatible, `fathomdb-inspector` lags behind `0.8.38`'s core capabilities in four ways:

1. **Exclusive writer lock instead of `Engine::open_readonly`:** `src/inspector/src/session.rs` (`attach_mode`, `ensure_engine_scope`, `resume_engine`) still opens databases with exclusive `Engine::open_with_choice_and_config` (`mode: "owned_engine"`), and `src/inspector/src/admission.rs` rejects any non-empty `-wal` (`initial_sidecar`) and requires an uncontended writable `<db>.lock` (`missing_lock` / `locked`). As a result, Inspector **cannot** inspect a live database alongside an active writer or MCP/CLI reader, nor inspect a `0555` read-only directory or lockfile-free snapshot.
2. **Raw-FD DB header read in preflight:** `src/inspector/src/admission.rs:127` still opens `<db>` via raw `std::fs::File::open`, violating the Slice `58` `P1-1` rule against closing raw FDs on a SQLite DB inode in a process that may hold SQLite POSIX `fcntl` locks.
3. **Missing `0.8.38` WAL health visibility:** Inspector's overview payload (`storage.rs:1363`) and UI (`assets/app.js`) do not surface `Engine::status()`'s `0.8.38` WAL-growth telemetry (`wal_bytes`, `wal_growth_warning`) or `readonly_engine` attachment status, so operators inspecting a live or Stage 1 `ExternalLitestream`-pinned store cannot see WAL accumulation or stalled-replicator warnings.
4. **Live backup vs. offline export exclusion parity:** `prepare_database_backup` (`storage.rs:2005`) has not been proven live via `Engine::open_readonly` alongside an active writer, and `prepare_database_export` (`storage.rs:2079`, `process.rs:326`) must cleanly handle exclusive `.lock -> .rlock` contention when an external writer or peer reader is active (failing closed and cleanly resuming Inspector's `open_readonly` handle).

### Hard Guardrails

- **Zero engine schema or governed-surface churn:** Schema stays `41`; `scripts/governed-surface-pin.json` (`64` ops / `107` allowlist / `50` shared errors) remains unchanged; `seq-445` / `seq-451` engine retrieval guardrails remain untouched (all changes live inside `src/inspector/` unless a genuine engine read-only defect is discovered and reviewed).
- **Preserve Inspector security & confinement invariants:** Keep `deny_dense_writes()` Landlock/sandbox confinement (`src/inspector/src/model.rs`), worker process isolation (`worker.rs` / `process.rs`), closed failure-code decoding (`failure.rs`), and scope/policy redaction (`policy.rs`) intact and verified.
- **Zero mocked databases or locks (`AGENTS.md` §10):** Every parity test runs against real SQLite stores, real multi-process writers/readers, real OS locks, and real Inspector HTTP/worker/browser sessions.
- **Never touch `/home/coreyt/projects/fathomdb`.**

## 2. File Ownership & Blast Radius

| Workstream | Owned Files (Edit / Create) | Contracts & Gates Affected |
| --- | --- | --- |
| **`I58B-1` Read-only admission & zero raw-FD header probe** | `src/inspector/src/admission.rs`, `src/inspector/src/failure.rs` | `ADR-0.8.38 #108` dual-lockfile `.rlock` coexistence + `0555`/lockfile-free `immutable=1` admission, `P1-1` zero raw-FD DB inode open/close, symlink/reparse rejection, closed `Failure::decode` vocabulary. |
| **`I58B-2` `Engine::open_readonly` session lifecycle & confinement** | `src/inspector/src/session.rs`, `src/inspector/src/model.rs`, `src/inspector/src/worker.rs`, `src/inspector/src/server.rs`, `src/inspector/src/process.rs` | `Engine::open_readonly_with_choice_and_config`, `db_fingerprint` + `database_id` identity validation (without requiring `.lock` inode permanence), `deny_dense_writes()` confinement under `open_readonly`, clean live-writer commit visibility across Inspector reads. |
| **`I58B-3` Live backup, offline export contention, & WAL health telemetry (Backend + UI)** | `src/inspector/src/storage.rs`, `src/inspector/src/vector.rs`, `src/inspector/assets/{app.js,presentation.mjs,index.html,style.css}` | Live `database_backup` (`VACUUM INTO` + `.sha256` on `open_readonly` alongside active writer), fail-closed `database_export` when external writer/reader holds locks + clean session resume, `Engine::status()` `wal_bytes` / `wal_growth_warning` / `mode` surfaced in overview JSON and Inspector UI. |
| **`I58B-4` Parity proof suites (Rust + Browser/UI + Packaging)** | `src/inspector/tests/{integration,contracts,browser,unit}/**`, `src/inspector/tests/integration/parity_0838.rs` (new), `src/inspector/tests/browser/parity-0838.mjs` (new), `src/inspector/src/main.rs` | Multi-process active writer + Inspector coexistence, `0555` RO dir & lockfile-free snapshot inspection, live `ExternalLitestream`-pinned WAL warning UI proof, live backup + `doctor verify-export`, offline exclusive maintenance (`compact_offline`) refusal under active Inspector, and full `src/inspector/tools/local-ci.sh`. |
| **Plan & execution record** | `dev/plans/0.8.38/slice-58b/{plan,carbon-review,status}.md` | Coordinator owns `plan.md` & `carbon-review.md`; worker writes `status.md` in `s58b` worktree. |

## 3. Detailed Remediation & Parity Specifications

### `I58B-1` — Read-Only Preflight & Live WAL Admission (`admission.rs`, `failure.rs`)

1. **Allow live WAL stores & lockfile-free read-only snapshots:**
   - Remove the unconditional rejection of non-empty `-wal` (`initial_sidecar`) when the database is in a writable directory or has an active writer (continue refusing corrupt/non-regular `-wal`/`-journal` sidecars and non-empty `-wal` in a read-only `0555`/`EROFS` directory where `immutable=1` cannot safely replay WAL, matching `ADR-0.8.38 #108` §1.6!).
   - Stop requiring `<db>.lock` to exist or acquiring `LOCK_EX` on `<db>.lock` during preflight (`missing_lock` / `locked` on writer lock). Instead:
     - Let `Engine::open_readonly_with_choice_and_config` enforce the canonical dual-lockfile admission contract (`<db>.rlock` shared lock; `DatabaseLocked` if an offline exclusive op holds `LOCK_EX` on `.rlock`; gated `immutable=1` fallback on `0555` / lockfile-free read-only directories).
     - Map `EngineOpenError::DatabaseLocked` cleanly to Inspector's closed `"locked"` preflight failure (`effects_possible: false`), preserving clear user-facing diagnostics.
2. **Zero raw-FD DB inode open/close (`P1-1` parity):**
   - Replace `File::open(&path)` header reading in `admission.rs:127` with a SQLite-managed `immutable=1` / read-only probe (or delegate schema/encoding validation cleanly through SQLite `Connection` / `Engine::open_readonly` without opening/closing raw FDs on `<db>`), preserving exact `"malformed_header"`, `"unsupported_schema"` (with `supported_schema` + `observed_schema`), and `"unsupported_encoding"` failure semantics.

### `I58B-2` — `Engine::open_readonly` Session Lifecycle & Live Writer Coherence (`session.rs`, `model.rs`, `server.rs`, `worker.rs`, `process.rs`)

1. **Attach and re-scope via `Engine::open_readonly_with_choice_and_config`:**
   - Replace all three `Engine::open_with_choice_and_config` calls in `session.rs` (`attach_mode`, `ensure_engine_scope`, `resume_engine`) with `Engine::open_readonly_with_choice_and_config` (`EmbedderChoice::Default` when `cached_cpu`, else `EmbedderChoice::None`, preserving `ScopePolicy::Unscoped` vs `ScopePolicy::read_only(vec![target_scope])` and bounded runtime timeouts).
   - Remove the stale `lock_fingerprint` requirement (`<db>.lock` may not exist on lockfile-free snapshots/exports, and may legitimately change across external writer restarts!). Retain `db_fingerprint` (`device`, `inode`) + `database_id` + `SCHEMA_VERSION` + `coalescing == 0` checks on `connection()` / `ensure_engine_scope()` / `resume_engine()`.
   - When `Session::attach_mode` opens an `immutable=1` `0555` / lockfile-free DB, ensure `Session::connection()` opens SQLite read-only with matching `immutable = engine.is_immutable_fallback` (or delegates to read-only SQLite consistent with `ADR-0.8.38 #108` §1.6) so inspecting a `0555` directory never fails trying to create `-shm`!
2. **Confinement & mode contract:**
   - Update `model.rs` tests and runtime assertions to prove `Engine::open_readonly_with_choice_and_config` + live `Engine::backup` (`VACUUM INTO`) succeed under `deny_dense_writes()` with zero writes to `<db>`, `<db>-wal`, `<db>-shm`, or `<db>.lock`.
   - Report the accurate attachment mode & read-only coexistence posture in `server.rs`, `storage.rs`, and `vector.rs` (e.g., `"mode": "readonly_engine"` and honest read-only coexistence description — updating existing Inspector contract/browser tests explicitly and cleanly in lockstep rather than leaving stale `"owned_engine"` claims!).

### `I58B-3` — Live Backup, Offline Export Contention, & `0.8.38` WAL Health Surface (`storage.rs`, `process.rs`, `assets/`)

1. **Live `database_backup` under concurrent writes:**
   - Confirm `prepare_database_backup` (`storage.rs:2005`) calls `Engine::backup` on the live `open_readonly` handle (`VACUUM INTO` via `mode=ro` + `PRAGMA query_only = OFF`), producing a valid snapshot + `.sha256` sidecar while an external writer is actively committing, and preserving `queued_erasure_pending` / `policy.no_show_inactive` guards.
2. **Fail-closed `database_export` under active external writer/readers:**
   - `prepare_database_export` (`storage.rs:2079`) releases Inspector's `open_readonly` handle and invokes exclusive `export_logical_archive_v2` (which requires exclusive `.lock -> .rlock`). Ensure that if an external writer or peer reader is active, `database_export` fails closed cleanly with `"locked"` (not a generic unhandled crash), leaves zero partial export artifacts, and **cleanly resumes** Inspector's `open_readonly` session so the user can continue browsing!
3. **Surface `0.8.38` WAL health telemetry in backend & UI:**
   - Read `Engine::status()` in Inspector's overview handler (`storage.rs`) and include bounded, structured `wal` health fields in `database` metadata:
     - `is_readonly: true`
     - `wal_bytes` (exact `u64` / stringified byte count from `Engine::status()`)
     - `wal_growth_warning` (`bool` from `Engine::status()`)
     - `wal_warn_threshold_bytes` (threshold used)
   - Display the live attachment mode (`Read-only (coexists with active writer)` / `Read-only immutable`) and WAL health indicator (highlighting `wal_growth_warning` when a Stage 1 `ExternalLitestream` / stalled replicator pins `-wal` above threshold) in `src/inspector/assets/{index.html,app.js,presentation.mjs,style.css}`.

### `I58B-4` — Comprehensive Parity Demonstration (`TDD RED -> GREEN`)

Write and execute deterministic real-process tests demonstrating every `0.8.38` parity guarantee:

1. **Live active-writer coexistence (`parity_0838.rs`):** Spawn a real child writer holding `<db>.lock` and committing batches (`write`/`actuate`, non-empty `-wal`), attach Inspector concurrently, verify initial rows, commit new rows from the writer, verify Inspector observes the new commits live (overview, records, lexical, graph, detail, frozen context), and run a live `database_backup` while the writer continues writing -> verify backup via `verify_export_file` (`status == "clean"`).
2. **Offline exclusive exclusion (`parity_0838.rs`):** While Inspector is attached, assert `Engine::compact_offline` / offline exclusive maintenance in a child process fails closed with `DatabaseLocked` (proving Inspector holds `.rlock`!).
3. **Fail-closed `database_export` under live writer (`parity_0838.rs`):** While an external writer is active, invoke Inspector's `database_export`, assert clean refusal (`"locked"` / `"export_failed"`), zero partial artifacts, and confirm Inspector's session resumes and continues serving reads cleanly.
4. **Read-only `0555` directory & lockfile-free snapshot (`parity_0838.rs`):** Create a clean `Engine::backup` snapshot (no `.lock`, no `.rlock`) inside a `chmod 0555` directory, attach Inspector, verify overview + record reads succeed with **zero** sidecar files created, and verify a `0555` dir with non-empty `-wal` still fails closed safely!
5. **Stage 1 `ExternalLitestream`-pinned WAL growth warning (`parity_0838.rs` + `parity-0838.mjs`):** Open a store with `ExternalLitestream` + `ExplicitMaintenance` and an external SQLite `BEGIN DEFERRED` reader pinning `-wal` above warning threshold, attach Inspector concurrently, and verify both the JSON overview API and the live Inspector browser UI render `wal_bytes` and the `wal_growth_warning` banner accurately!
6. **Full existing Inspector regression suite:** Update any intentionally changed contract assertions (`owned_engine` -> `readonly_engine`, live `-wal` admission vs `0555` non-empty `-wal` refusal) and pass **100%** of `cargo test --locked --offline -p fathomdb-inspector` + JS unit tests + browser E2E suite (`src/inspector/tools/local-ci.sh`).

## 4. Verification & Independent Re-Review Gate

Slice `58-b` (`58.5`) is complete only when:

1. Independent Gemini Carbon (Medium) plan review of `dev/plans/0.8.38/slice-58b/plan.md` returns `APPROVE`.
2. All `I58B-1` through `I58B-4` changes are implemented via strict **TDD RED -> GREEN** in `/mnt/data/worktrees/fathomdb-0.8.38-s58b`.
3. All Inspector & governance verification gates pass in `/mnt/data/worktrees/fathomdb-0.8.38-s58b`:
   - `cargo fmt --all -- --check`
   - `cargo clippy --locked --offline -p fathomdb-inspector --all-targets -- -D warnings`
   - `cargo test --locked --offline -p fathomdb-inspector` (including all new `parity_0838` multi-process & confinement tests)
   - `node --test src/inspector/tests/unit/*.mjs`
   - `bash src/inspector/tools/local-ci.sh` (or all runnable browser E2E tests including `parity-0838.mjs`, recording exact browser/environment receipts in `status.md`)
   - `bash scripts/check-module-boundaries.sh`, `python3 scripts/check-test-target-coverage.py`, `bash scripts/tests/test_nextest_config_selectors.sh`, `python3 scripts/check-sdk-surface-parity.py`, `bash scripts/check-governed-surface-pin.sh`, `bash scripts/agent-lint-md.sh`, `bash scripts/check-release-state-views.sh`.
4. Independent Gemini Carbon (Medium) adversarial code & verification review returns `APPROVE`, Slice `58-b` merges `--no-ff` onto `dev/0.8.38`, `release-state-0.8.38.json` advances cleanly to **Slice `59` (`POST-REMEDIATION-FULL-TESTING`)**, and `/mnt/data/worktrees/fathomdb-0.8.38-s58b` is pruned (keeping `publication_authorized: false` and `pages_publication_authorized: false`).
