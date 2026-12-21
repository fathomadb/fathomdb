---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 58
status: IN_PROGRESS
target_release: 0.8.38
date: 2026-12-20
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 58

## 1. Plan Review (`carbon-s58-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-58/plan.md` on `dev/0.8.38` @ `a06954e4e` (plus `ADR-0.8.38 #108`, `ADR-0.8.38 #109`, and owner HITL ruling `seq-451` `SLICE58-INCOMING-AUDIT-SCOPE`)
- **Round 1 Verdict (Groups A & B):** `REQUEST_CHANGES` (`0` P0, `3` P1, `5` P2, `2` Nit)
- **`FIX-1` Verdict (Groups A & B closed `10/10`; Group C added per `seq-451`):** `REQUEST_CHANGES` (`0` P0, `1` P1, `3` P2, `2` Nit — surgical Group C ownership & contract fixes)
- **`FIX-2` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)
- **Key pre-execution catches:**
  1. **`P1-2` unconditional `.lock` retention + lockfile-free `0555` ruling:** Caught that every `0.8.38` store has never-unlinked `<db>.rlock`, so retaining `.lock` only when `.rlock` is absent still left `immutable=1` readers unprotected after `chmod 0555 -> 0755`, and caught the identical defect in `read_migration_history` (`migration_runner.rs:2150-2214`). Locked unconditional shared `.lock` + `.rlock` retention on `Engine` and `read_migration_history`, plus the explicit lockfile-free `0555` ruling (`ADR-0.8.38 #108` §1.6, never raw-FD lock on `<db>`).
  2. **`P1-1` + `P1-3` crate-wide `ShmSnapshot` removal & `SQLITE_FCNTL_FILE_POINTER` probe:** Verified via SQLite `3.54.1` VFS disassembly that `immutable=1` uses `posixIoMethods` (`unixInodeInfo`), caught that `ShmSnapshot::capture` also drops POSIX `fcntl` WAL locks on `<db>-shm` bytes `120..129`, surfaced 5 additional `ShmSnapshot` call sites (`open.rs:616`, `migration_runner.rs:1357`, `day2_ops.rs:1015`, `operator/data_plane.rs:315,574`, `logical_export_v2.rs:1793`), and locked zero-raw-FD `SQLITE_FCNTL_FILE_POINTER` `xRead(0..100)` + `read_committed_wal_user_version` preserving all `AC-024b` byte-identity tests.
  3. **`P2-05` `DatabaseLocked` precedence:** Prevented running `immutable=1` policy preflight before `acquire_rlock_shared` when `<db>.rlock` already exists.
  4. **`P2-01` / `P2-02` / `P1-4` / `P2-07` / `P2-08` precision:** Locked atomic `unchecked_transaction` + `.max(self.next_cursor)` in `dependency_closure.rs`; all 5 multi-query RO `doctor` helpers (`provenance.rs`, `operator.rs`, `migration_runner.rs`); bounded component-wise symlink canonicalization across `Config` & `Registry`; atomic `.sha256` collision & zero-leftover rollback; opt-in `dmflakey-test-hooks` feature preventing TC-5 GPU perf binary contamination; `> 1,000`-frame pinned/unpinned `RESTART` setup and in-op `READY_FOR_CUT` mid-`INFLIGHT` cut points; and 2-core `check-low-core-concurrency.sh` registration.
  5. **Group C (`seq-451`) precision:** Caught `filter_needs_preselection` in `filter.rs` (`EXT-P2-01`), `VECTOR_FUSION_POOL = 10` prefix stability (`EXT-P2-05`), `snippet_query.rs` / `search/fusion_stage.rs` transient highlight ledger (`EXT-P2-06`), all 9 Python frozen-context call sites across `_sdk_search.py` / `_sdk_evidence.py` / `_sdk_graph.py` / `read.py` (`EXT-P2-07`), TS `TypeError` vs `InvalidArgumentError` parity + `test_ts_cache_coverage_split.sh` allowlist (`EXT-P1-01`), and `seen_receipts` threading into `_check_oracle` (`EXT-P2-10`).

## 2. Code & Verification Review

*(Pending Slice 58 implementation and live QEMU/KVM verification in `/mnt/data/worktrees/fathomdb-0.8.38-s58`.)*
