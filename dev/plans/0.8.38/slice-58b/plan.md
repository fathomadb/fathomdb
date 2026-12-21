---
title: FathomDB 0.8.38 Slice 58-b (58.5) — Inspector 0.8.38 Parity Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-20
---

# Slice 58-b (`58.5`) Plan — `INSPECTOR-0838-PARITY`

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and owner ladder amendment `seq-453` `LADDER-AMEND-038-S58B`).
**Machine Slice ID:** `58.5` (dotted numeric ID required by `scripts/check-release-state-views.sh` and `scripts/check-board-currency.sh`; referred to in human prose as **Slice `58-b`**).
**Candidate Baseline:** `dev/0.8.38` after Slice `58` landing (`826e524f6` / `754292ad0`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s58b` (branch `feat/0.8.38-s58b`, cut from `dev/0.8.38` after independent Gemini Carbon Medium plan review returns `APPROVE`).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `58-b` workers never edit those files.

## 1. Purpose & Parity Gap Analysis

An audit of `src/inspector/` after Slice `58` confirmed `0` commits under `src/inspector/` in `0.8.38`. While Schema `41` layout validation remains compatible, `fathomdb-inspector` lags behind `0.8.38`'s core capabilities in four ways:

1. **Exclusive writer lock instead of `Engine::open_readonly`:** `src/inspector/src/session.rs` (`attach_mode`, `ensure_engine_scope`, `resume_engine`) still opens databases with exclusive `Engine::open_with_choice_and_config` (`mode: "owned_engine"`), and `src/inspector/src/admission.rs` rejects any non-empty `-wal` (`initial_sidecar`) and requires an uncontended writable `<db>.lock` (`missing_lock` / `locked`). As a result, Inspector **cannot** inspect a live database alongside an active writer or MCP/CLI reader, nor inspect a `0555` read-only directory or lockfile-free snapshot.
2. **Raw-FD DB header read in preflight:** `src/inspector/src/admission.rs:127` still opens `<db>` via raw `std::fs::File::open`, violating the Slice `58` `P1-1` rule against closing raw FDs on a SQLite DB inode in a process that may hold SQLite POSIX `fcntl` locks.
3. **Missing `0.8.38` WAL health visibility:** Inspector's overview payload (`storage.rs:1363`) and UI (`assets/app.js`) do not surface `Engine::status()`'s `0.8.38` WAL-growth telemetry (`wal_exists`, `wal_bytes`, `wal_warning_threshold_bytes`, `wal_growth_warning`) or `readonly_engine` / `immutable` attachment posture, so operators inspecting a live or Stage 1 `ExternalLitestream`-pinned store cannot see WAL accumulation or stalled-replicator warnings.
4. **Live backup vs. offline export exclusion parity:** `prepare_database_backup` (`storage.rs:2005`) has not been proven live via `Engine::open_readonly` alongside an active writer, and `prepare_database_export` (`storage.rs:2079`, `process.rs:326`) still checks `lock_device`/`lock_inode` (killing sessions on lockfile-free snapshots or after writer restarts) and must cleanly handle exclusive `.lock -> .rlock` contention when an external writer or peer reader is active (failing closed with `"locked"` and cleanly resuming Inspector's `open_readonly` handle).

### Hard Guardrails

- **Zero engine schema or governed-surface churn:** Schema stays `41`; `scripts/governed-surface-pin.json` (`64` ops / `107` allowlist / `50` shared errors) remains unchanged; `fathomdb-engine` public APIs remain untouched; `seq-445` / `seq-451` engine retrieval guardrails remain untouched (all code edits stay strictly inside `src/inspector/`).
- **Preserve Inspector security & confinement invariants:** Keep `deny_dense_writes()` and Landlock/seccomp confinement (`src/inspector/src/model.rs`, retaining `&[admitted.path.parent()?, work]` writable roots so live `.rlock`/`-shm` coexistence works on writable dirs), worker process isolation (`worker.rs` / `process.rs`), closed failure-code decoding (`failure.rs`), and scope/policy redaction (`policy.rs`) intact and verified.
- **Zero mocked databases or locks (`AGENTS.md` §10):** Every parity test runs against real SQLite stores, real multi-process writers/readers, real OS locks, and real Inspector HTTP/worker/browser sessions.
- **Preserve version-pin and CI invariants:** Keep the `0.8.37` version string in `src/inspector/README.md` untouched until Slice `60` `scripts/set-version.sh` so `scripts/release/check-version-pins.py` stays green; keep `.github/workflows/ci.yml` untouched in Slice `58-b` (running `parity-0838.mjs` in local gates, `local-ci.sh`, and Slice `59`).
- **Never touch `/home/coreyt/projects/fathomdb`.**

## 2. File Ownership & Blast Radius

| Workstream | Owned Files (Edit / Create) | Contracts & Gates Affected |
| --- | --- | --- |
| **`I58B-1` Read-only admission & zero raw-FD header probe** | `src/inspector/src/admission.rs`, `src/inspector/src/failure.rs` | `ADR-0.8.38 #108` dual-lockfile `.rlock` coexistence + gated `0555`/`EROFS` `immutable=1` admission, `P1-1` zero raw-FD DB inode open/close via SQLite VFS `SQLITE_FCNTL_FILE_POINTER` + `xRead(0..100)`, two-branch WAL-aware layout probe with zero sidecar creation on refusal, symlink/reparse rejection, closed `Failure::decode` vocabulary. |
| **`I58B-2` `Engine::open_readonly` session lifecycle, confinement & worker/IPC** | `src/inspector/src/session.rs`, `src/inspector/src/model.rs`, `src/inspector/src/worker.rs`, `src/inspector/src/server.rs`, `src/inspector/src/process.rs`, `src/inspector/src/main.rs`, `src/inspector/README.md`, `src/inspector/package/README.md` | `Engine::open_readonly_with_choice_and_config`, `Admitted { path, fingerprint, immutable }` single-pass admission into `Session::attach_admitted`, `self.immutable` threaded through all 3 `session.rs` SQLite opens + `model::ready`, removal of `lock_fingerprint`/`lock_device`/`lock_inode` (keeping `db_fingerprint` + `database_id` + Schema 41 + `coalescing == 0`), `FixtureControl::Transition` via short-lived coexisting writable `Engine`, `deny_dense_writes()` confinement under `open_readonly`, honest `"readonly_engine"` mode and updated `--help` / README coexistence copy. |
| **`I58B-3` Live backup, offline export contention, `.rlock` destination guard & WAL health telemetry (Backend + UI)** | `src/inspector/src/storage.rs`, `src/inspector/src/vector.rs`, `src/inspector/assets/{app.js,presentation.mjs,index.html,style.css}` | Live `database_backup` (`VACUUM INTO` + `.sha256` on `open_readonly` alongside active writer), fail-closed `database_export` returning exact `"locked"` under active external writer/reader + clean session resume, `".rlock"` added to `export_destination` (`storage.rs:1690`) & `validate_maintenance_destination` (`storage.rs:1977`), `Engine::status()` exact fields (`is_readonly`, `immutable`, `wal_exists`, `wal_bytes`, `wal_warning_threshold_bytes`, `wal_growth_warning`) in `catalog().database`, dedicated UI WAL health & posture rendering (bypassing `app.js:561` `*_bytes` filter while preserving `"Attached database"` substring in `#session-status`). |
| **`I58B-4` Parity proof suites & existing regression updates (Rust + Browser/UI + `local-ci.sh`)** | `src/inspector/tests/integration/parity_0838.rs` (new), `src/inspector/tests/browser/parity-0838.mjs` (new), `src/inspector/tests/worker.rs`, `src/inspector/tests/integration/{admission,preflight_guards,session,backup_export,associations,lexical,graph,vector,disclosure}.rs`, `src/inspector/tests/contracts/{http,process}.rs`, `src/inspector/tests/browser/{control,refusal,api,installed,installed-harness,backup-export,parent-death,resources,startup-cancel,ux,response-order,cache,package}.mjs`, `src/inspector/tests/unit/ux.mjs`, `src/inspector/tools/local-ci.sh` | Multi-process active writer + Inspector coexistence, `0555` RO dir & lockfile-free snapshot inspection, live `ExternalLitestream`-pinned `> 64 MiB` WAL warning API + UI proof, live backup + `verify_export_file` (`integrity == "ok"`), offline `fathomdb_engine::compact_offline` refusal under active Inspector, coexisting-writer updates for mutating integration tests, non-vacuous `.rlock` + `.lock` checks in worker/session/browser lifecycle tests, and `parity-0838.mjs` wired into `local-ci.sh`. |
| **Plan & execution record** | `dev/plans/0.8.38/slice-58b/{plan,carbon-review,status}.md` | Coordinator owns `plan.md` & `carbon-review.md`; worker writes `status.md` in `s58b` worktree **after** running clean-tree `local-ci.sh --scoped --base dev/0.8.38`. |

## 3. Detailed Remediation & Parity Specifications

### `I58B-1` — Two-Branch Read-Only Preflight & Zero Raw-FD Header Probe (`admission.rs`, `failure.rs`)

Mirror `fathomdb-engine/src/open.rs:409-604, 1348-1408, 4608-4630` strictly inside `src/inspector/src/admission.rs` with **zero raw `File::open` on `<db>` or `<db>-shm`** (`P1-1` POSIX lock safety):

1. **Path & sidecar hygiene (`symlink_metadata` before lock/SQLite):**
   - Stat `<db>` (preserving symlink DB selection tested in `tests/worker.rs:579` via `metadata` + `canonicalize`), verify regular file (`not_regular`) and non-empty (`empty`), and check `len < 100` -> `"malformed_header"` before touching locks or SQLite.
   - Inspect sibling sidecars (`-wal`, `-shm`, `-journal`, `.lock`, `.rlock`) via `std::fs::symlink_metadata`: reject any symlink, Windows reparse point, or non-regular file (FIFO/dir/socket/device) as `"initial_sidecar"` (for `-wal`/`-shm`/`-journal`) or `"locked"` / `"missing_lock"` (for `.lock`/`.rlock` non-regular/symlink -> refuse cleanly with `effects_possible: false`), and reject any non-empty `-journal` as `"initial_sidecar"`.
2. **Lock & read-only directory posture probe BEFORE schema/layout validation:**
   - Compute `immutable: bool` strictly matching `ADR-0.8.38 #108` §1.6 and `open.rs:4608-4630` (**never** setting `immutable = true` for a lockfile-free DB in a writable `0755` directory!):
     - On Unix, check `libc::access(parent_dir, libc::W_OK)` returning `EACCES`/`EROFS` (creating zero sidecars); on non-Unix, probe `.rlock` write access without unlinking.
     - **If `.rlock` exists:** open it `O_RDONLY | O_NOFOLLOW | O_CLOEXEC` (reparse-point guard on Windows) and `try_lock_shared()` (`WouldBlock` -> `Failure::preflight("locked")`; this also prevents racing fresh writer bootstrap per `Spike A A3`, where the writer holds exclusive `.rlock` while `user_version == 0`).
     - **If parent directory / `.rlock` is read-only (`EACCES`/`EROFS`):** enforce all 3 `Spike A A6` preconditions before setting `immutable = true`:
       1. `-shm` must be absent (else `"initial_sidecar"`),
       2. `-wal` must be absent or `0` bytes (else `"initial_sidecar"`),
       3. if `<db>.lock` exists, open `O_RDONLY | O_NOFOLLOW | O_CLOEXEC` and `try_lock_shared()` (`WouldBlock` -> `"locked"`).
     - **If parent directory is writable:** `immutable = false` (do NOT require `<db>.lock` to exist or acquire `LOCK_EX` on `.lock`; do NOT create `.rlock` during preflight so refused preflights leave zero sidecars).
   - Return `Admitted { path, fingerprint, immutable }`.
3. **Zero raw-FD 100-byte header read (`P1-1` parity):**
   - Replace `File::open(&path)` at `admission.rs:127` with a SQLite `immutable=1` VFS handle (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX`) + `sqlite3_file_control(conn.handle(), c"main".as_ptr(), SQLITE_FCNTL_FILE_POINTER, ...)` + `(*methods).xRead(p_file, buf, 100, 0)`.
   - Verify magic `&header[0..16] == b"SQLite format 3\0"` -> else `"malformed_header"`.
4. **Two-branch schema, encoding & layout validation:**
   - **Branch A (`-shm` absent and `-wal` absent or `0` bytes — covers quiescent stores, snapshots, and all `0555` RO directories):**
     - Check `encoding = u32::from_be_bytes(header[56..60]) == 1` -> else `"unsupported_encoding"`.
     - Check `observed = u32::from_be_bytes(header[60..64]) == SCHEMA_VERSION` (`41`) -> else `Failure::schema(observed)`.
     - Run `validate_layout` on the `immutable=1` connection (zero `-shm`/`.rlock` sidecars created on refusal, preserving `preflight_guards.rs:127-134` byte-identity and zero-sidecar invariants across both `0555` and `0755`).
   - **Branch B (non-empty `-wal` or present `-shm` in a writable directory — covers live active writers & `ExternalLitestream` stores):**
     - If `-wal` exists and is non-empty, validate its 32-byte WAL header magic (`0x377f0682` / `0x377f0683`), format (`3007000`), power-of-two `page_size` (`512..=65536`), and header checksum (`< 32` bytes or bad magic/checksum such as `b"preserve sidecar"` in `tests/integration/admission.rs:22` -> `"initial_sidecar"`).
     - Scan committed `-wal` Page-1 frames (pure read-only open of `-wal`, which carries zero SQLite `fcntl` locks per `open.rs:407`) for effective `encoding` (`page1[56..60]`) and `user_version` (`page1[60..64]`), falling back to `<db>`'s 100-byte header if Page 1 has no committed WAL frame. Check `effective_encoding == 1` (`"unsupported_encoding"`) and `effective_uv == SCHEMA_VERSION` (`Failure::schema(effective_uv)`) **before** opening WAL/SHM SQLite.
     - Record `shm_existed_before`, open WAL-aware `readonly(&path, false)` (`mode=ro`, `immutable = false`), run `validate_layout(&connection)`, and if `validate_layout` returns `Err`, unlink newly created `-shm` when `!shm_existed_before` (mirroring `open.rs:657-673`) so refused preflights leave zero newly created sidecars.

### `I58B-2` — `Engine::open_readonly` Session Lifecycle, Single-Pass Admission & Confinement (`session.rs`, `model.rs`, `worker.rs`, `server.rs`, `process.rs`, `main.rs`)

1. **Single-pass admission & `Engine::open_readonly_with_choice_and_config`:**
   - Add `Session::attach_admitted(admitted: Admitted, policy: Policy, cached_cpu: bool)` so `worker::run_inner` (`worker.rs:318-333`) executes `admit(&path)` once instead of twice, and `Session::attach_mode` delegates `admit(path)?` -> `attach_admitted`.
   - Store `pub(crate) immutable: bool` on `Session` (populated from `admitted.immutable` — zero `fathomdb-engine` API additions required).
   - Replace all three `Engine::open_with_choice_and_config` calls in `session.rs` (`attach_admitted`, `ensure_engine_scope`, `resume_engine`) with `Engine::open_readonly_with_choice_and_config` (preserving `EmbedderChoice::Default`/`None`, `ScopePolicy::Unscoped`/`ScopePolicy::read_only(vec![target_scope])`, and bounded runtime timeouts).
   - In `Session::attach_admitted`, map `Err(EngineOpenError::DatabaseLocked { .. }) => Err(Failure::preflight("locked"))` (not `Failure::startup()`!).
   - Pass `self.immutable` (or `admitted.immutable`) to `readonly(&path, self.immutable)` at **all three** `session.rs` SQLite open sites (`attach_admitted` line ~140, `resume_engine` line ~254, `connection` line ~290) AND route `model::ready(&admitted.path, admitted.immutable)` (`model.rs:96-102`, `worker.rs:328`) through the same `immutable`-aware `readonly(&path, immutable)` helper (`query_only = ON`, `busy_timeout`, progress handler) so `0555` directories never fail or silently disable `cached-cpu` vector serving and quiescent writable DBs do not spuriously create `-shm`.
   - Remove `lock_fingerprint` from `Session` and remove `lock_device`/`lock_inode` from `prepare_database_export` (`storage.rs:2113-2114`) and `OwnedWorker::database_export` (`process.rs:375, 386-389`). Retain `db_fingerprint` (`device`, `inode`) + `database_id` + `SCHEMA_VERSION` + `coalescing == 0` checks across `connection()`, `ensure_engine_scope()`, `resume_engine()`, and `OwnedWorker::database_export`.
2. **Coexisting-writer `FixtureControl::Transition`:**
   - Update `worker.rs:179-200` (`#[cfg(feature = "fixture-control")] FixtureControl::Transition`) to open a short-lived writable `Engine::open_with_choice(&reader.session.path, EmbedderChoice::None)` alongside Inspector's live `open_readonly` session, run `.transition(...)`, and `.close()` it cleanly.
3. **Confinement (`model.rs` & `worker.rs`):**
   - Keep `model::confine(&[admitted.path.parent()?, work], &cache)` (`worker.rs:345`, `model.rs:478`) unchanged so live `.rlock` / `-shm` coexistence works on writable directories while cache writes and all network syscalls stay denied.
   - Update `model.rs` boundary tests to prove `Engine::open_readonly_with_choice_and_config` + live `Engine::backup` (`VACUUM INTO` into `work/`) succeed under Landlock + `deny_dense_writes()`:
     - On writable directories: zero byte mutations to `<db>`, `<db>-wal`, and `<db>.lock` (allowing 0-byte `<db>.rlock` + SQLite `<db>-shm` wal-index).
     - On `0555` RO directories (`immutable=1`): zero sidecars created or mutated in `path.parent()` while `Engine::backup` into `work/` succeeds.
4. **Honest read-only mode & coexistence copy:**
   - Update attachment mode / diagnostics strings across `server.rs:445`, `storage.rs`, `vector.rs:89` (`"current_owned_engine_session"` -> `"current_readonly_engine_session"`), `main.rs:18` (`--help`), `src/inspector/README.md:56-61` (preserving the `0.8.37` version pin string until Slice 60!), `src/inspector/package/README.md:27-36`, and `assets/app.js:122, 369-377, 479` (preserving the `"Attached database"` substring in `#session-status` required by `ux.mjs:39,45` and `backup-export.mjs:114`) to accurately report `"mode": "readonly_engine"` and live-writer coexistence instead of claiming exclusive ownership or instructing operators to stop all writers.

### `I58B-3` — Live Backup, Offline Export Contention, `.rlock` Collision Guard & `0.8.38` WAL Health Surface (`storage.rs`, `process.rs`, `assets/`)

1. **Live `database_backup` under concurrent writes:**
   - Confirm `prepare_database_backup` (`storage.rs:2005`) calls `Engine::backup` on the live `open_readonly` handle (`VACUUM INTO` via `mode=ro` + `PRAGMA query_only = OFF`), producing a valid snapshot + `.sha256` sidecar into the validated destination while an external writer is actively committing, and preserving `queued_erasure_pending` / `policy.no_show_inactive` guards.
2. **Destination `.rlock` collision guard (`storage.rs:1690, 1977`):**
   - Add `".rlock"` to the live-DB sidecar suffix list in both `Reader::export_destination` (`storage.rs:1690`) and `Reader::validate_maintenance_destination` (`storage.rs:1977`), and run live-DB sidecar collision checks before `check_nonexistent_path` so targeting `<db>.rlock` deterministically fails with `"invalid_destination"`.
3. **Fail-closed `database_export` under active external writer/readers:**
   - `prepare_database_export` (`storage.rs:2079`) + `OwnedWorker::database_export` (`process.rs:375-410`) suspends Inspector's `open_readonly` handle (`release_engine`, dropping Inspector's `.rlock` `LOCK_SH`), invokes exclusive `export_logical_archive_v2`, maps `LogicalExportV2ErrorCode::LockHeld` deterministically to `Failure::read("locked")` when an external writer or peer reader holds `.lock`/`.rlock`, leaves zero partial export artifacts, and **cleanly resumes** Inspector's `open_readonly` session via `resume_engine` (without `lock_device`/`lock_inode` false expiry).
4. **Exact `0.8.38` WAL health telemetry in backend JSON & UI:**
   - Read `self.session.engine()?.status()` in Inspector's catalog/overview handler (`storage.rs:1363`) and emit exact, typed fields inside `database` matching `EngineStatus` (`src/rust/crates/fathomdb-engine/src/status.rs:15-28`) — deliberately NOT exposing `status.wal_replication_mode` (which reflects Inspector's own `Standard` config rather than an external writer's mode):
     - `"is_readonly": status.is_readonly` (`bool`, `true`)
     - `"immutable": self.session.immutable` (`bool`)
     - `"wal_exists": status.wal_exists` (`bool`)
     - `"wal_bytes": status.wal_bytes` (`u64`)
     - `"wal_warning_threshold_bytes": status.wal_warning_threshold_bytes` (`u64`)
     - `"wal_growth_warning": status.wal_growth_warning` (`bool`)
   - In `src/inspector/assets/{index.html,app.js,presentation.mjs,style.css}`:
     - Because `metadata(panel, data.database)` at `app.js:561` intentionally skips all keys ending in `"_bytes"`, render a dedicated **Read-Only Posture & WAL Health** section/badge in `renderInventory()` (backed by pure formatters in `presentation.mjs` tested in `tests/unit/ux.mjs`) displaying:
       - Attachment posture: `"Read-only (coexists with active writer)"` when `!immutable`, or `"Read-only immutable"` when `immutable`.
       - WAL size & sidecar state: e.g., `"0 B (no -wal sidecar)"` when `!wal_exists`, `"0 B (-wal present, empty)"` when `wal_exists && wal_bytes === 0`, or formatted size against `wal_warning_threshold_bytes`.
       - Prominent warning banner/status when `wal_growth_warning === true` (e.g., alerting operators to stalled Stage 1 / external Litestream WAL checkpointing).

### `I58B-4` — Comprehensive Parity Proof & Regression Suite (`TDD RED -> GREEN`)

Build Inspector binaries before focused tests (`cargo build --locked --offline -p fathomdb-inspector --bins --examples` so `OwnedWorker::spawn` matches `BUILD`), write failing RED tests first, and verify GREEN across every parity requirement:

1. **Live active-writer coexistence (`src/inspector/tests/integration/parity_0838.rs`, wired via `#[cfg(test)] #[path = "../tests/integration/parity_0838.rs"] #[cfg(target_os = "linux")] mod parity_0838_tests;` in `src/inspector/src/main.rs`):** Spawn a real child writer holding `<db>.lock` and committing batches (`write`/`actuate`, non-empty uncheckpointed `-wal`), attach Inspector concurrently, verify initial rows, step writer via stdin/stdout barrier to commit new rows, verify Inspector observes new commits live (overview, records, lexical, graph, detail, frozen context), and run a live `database_backup` while the writer continues writing -> verify backup via `fathomdb_engine::verify_export_file` asserting `report.integrity == "ok"`, `report.bytes > 0`, and `report.schema_version == SCHEMA_VERSION`.
2. **Offline exclusive exclusion (`parity_0838.rs`):** While Inspector is attached, assert `fathomdb_engine::compact_offline(&path, None)` in a child process fails closed with `DatabaseLocked` (proving Inspector holds shared `.rlock`), and succeeds once Inspector closes.
3. **Fail-closed `database_export` under live writer (`parity_0838.rs`):** While an external writer holds `<db>.lock`, invoke Inspector's `database_export`, assert exact error `"locked"`, zero partial export artifacts, and confirm Inspector's `open_readonly` session resumes and continues serving reads cleanly (and succeeds on lockfile-free snapshots / after writer restarts with new `.lock` inode).
4. **Read-only `0555` directory & lockfile-free snapshot (`parity_0838.rs`):** Create a clean `Engine::backup` snapshot (no `.lock`, no `.rlock`) inside a `chmod 0555` directory, attach Inspector, verify `immutable == true`, overview + record reads + `model::ready` succeed with **zero** sidecar files created in the `0555` dir, and verify a `0555` dir with non-empty `-wal` fails closed safely (`"initial_sidecar"`). Also verify a lockfile-free snapshot in a writable `0755` dir opens with `immutable == false` (acquiring `.rlock`) and survives a subsequent live writer opening alongside it!
5. **Stage 1 `ExternalLitestream`-pinned `> 64 MiB` WAL growth warning (`parity_0838.rs` + `src/inspector/tests/browser/parity-0838.mjs`):** Open a store with `WalReplicationMode::ExternalLitestream` + `PhysicalErasurePolicy::ExplicitMaintenance` and an external SQLite `BEGIN DEFERRED` reader pinning `-wal`, write ~18–20 batches of ~3.5–4 MiB canonical node payloads (`> 64 MiB` `DEFAULT_WAL_WARNING_THRESHOLD_BYTES` in `< 1 s`), attach Inspector concurrently (stepping writer via stdin/stdout barriers in `parity-0838.mjs` so `app.js`'s 500 ms `check` poller does not race UI clicks), and verify both the JSON overview API (`wal_exists: true`, `wal_bytes > 67_108_864`, `wal_growth_warning: true`, `wal_warning_threshold_bytes == 67_108_864`) and the live Inspector browser UI render the WAL size, read-only coexistence posture, and `wal_growth_warning` banner accurately.
6. **Existing Inspector test alignment (zero weakened assertions):**
   - Update `tests/integration/{associations,lexical,graph,vector,disclosure}.rs` to execute setup/interleaved writes via a separate short-lived coexisting writable `Engine` handle (updating `vector.rs:485-500` to `open_readonly_with_choice_and_config` without `lock_fingerprint`).
   - Update `tests/worker.rs:11-52` (preserving exact test name `real_cleared_session_worker_owns_lock_and_preserves_header_under_hostile_parent` invoked by `tools/qualify-startup.mjs:138`) and `tests/integration/session.rs:13-21` to assert `<db>.lock` `try_lock().is_ok()` (writer coexistence!) AND `<db>.rlock` exclusive `try_lock().is_err()` while attached -> `try_lock().is_ok()` after close.
   - Update `tests/browser/{installed,installed-harness,parent-death,resources,startup-cancel}.mjs` to probe nonblocking exclusive `flock` on `${db}.rlock` (when present) alongside `${db}.lock` after detach/cancel/`SIGKILL` so leak checks remain non-vacuous.
   - Update `tests/integration/{admission,backup_export}.rs`, `tests/contracts/{http,process}.rs`, `tests/browser/{refusal,api,backup-export,ux,package}.mjs`, and `tests/unit/ux.mjs` for `"readonly_engine"`, live `-wal` admission vs corrupt/`0555` `-wal` refusal, `.rlock` destination collision, and new WAL health UI formatting.
   - Wire `parity-0838.mjs` into `src/inspector/tools/local-ci.sh:253-260`.

## 4. Verification & Independent Re-Review Gate

Slice `58-b` (`58.5`) is complete only when:

1. Independent Gemini Carbon (Medium) plan review of `dev/plans/0.8.38/slice-58b/plan.md` returns `APPROVE`.
2. All `I58B-1` through `I58B-4` changes are implemented via strict **TDD RED -> GREEN** in `/mnt/data/worktrees/fathomdb-0.8.38-s58b`.
3. All Inspector & governance verification gates pass in `/mnt/data/worktrees/fathomdb-0.8.38-s58b`:
   - `cargo fmt --all -- --check`
   - `cargo clippy --locked --offline -p fathomdb-inspector --all-targets -- -D warnings`
   - `cargo build --locked --offline -p fathomdb-inspector --bins --examples`
   - `cargo test --locked --offline -p fathomdb-inspector` (including `parity_0838` multi-process & confinement tests)
   - `cargo test --locked --offline -p fathomdb-inspector --features fixture-control`
   - `cargo test --locked --offline -p fathomdb-inspector --no-default-features --features cached-cpu` (matching `scripts/test-feature-matrix.toml:188-194` and `src/inspector/tools/local-ci.sh:220`)
   - `node --test src/inspector/tests/unit/*.mjs`
   - `node --test --test-concurrency=1 src/inspector/tests/browser/parity-0838.mjs`
   - Clean-tree `INSPECTOR_FIXTURE_DIR=<staged-fixtures> bash src/inspector/tools/local-ci.sh --scoped --base dev/0.8.38` executed **before** writing `dev/plans/0.8.38/slice-58b/status.md` (with exact browser/environment receipts recorded afterward in `status.md`)
   - `bash scripts/check-module-boundaries.sh`, `python3 scripts/check-test-target-coverage.py`, `bash scripts/tests/test_nextest_config_selectors.sh`, `python3 scripts/check-sdk-surface-parity.py`, `bash scripts/check-governed-surface-pin.sh`, `bash scripts/agent-lint-md.sh`, `bash scripts/check-release-state-views.sh`.
4. Independent Gemini Carbon (Medium) adversarial code & verification review returns `APPROVE`, Slice `58-b` merges `--no-ff` onto `dev/0.8.38`, `release-state-0.8.38.json` advances cleanly to **Slice `59` (`POST-REMEDIATION-FULL-TESTING`)**, and `/mnt/data/worktrees/fathomdb-0.8.38-s58b` is pruned (keeping `publication_authorized: false` and `pages_publication_authorized: false`).
