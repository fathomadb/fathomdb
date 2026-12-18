---
title: Spike A — Cross-OS Dual-Lockfile Research, Prototype & Adversarial Verification (G1-LOCK-PROTOCOL)
status: COMPLETE
target_release: 0.8.38
date: 2026-12-18
---

# Spike A — Cross-OS Dual-Lockfile Research & Adversarial Test (`G1-LOCK-PROTOCOL`)

**Mandate:** Owner Gate 1 ruling (`seq-447`, [`gate-1-rulings.md`](../prework/gate-1-rulings.md)) required internet research on real-world prior art/caveats plus a real-process technical spike and adversarial test before locking `G1-LOCK-PROTOCOL`.

**Spike Witness:** Isolated worktree `/mnt/data/worktrees/fathomdb-0.8.38-spikes` (`spike/0.8.38-lock-and-litestream`), `src/rust/crates/fathomdb-engine/tests/spike_a_dual_lockfile.rs`, Linux `x86_64`, `rustc 1.95.0`, bundled `rusqlite 0.41.1` / SQLite `3.54.1`. Zero product files modified on `dev/0.8.38`.

## 1. Internet Research: Prior Art & Cross-OS Caveats

1. **Why SQLite, LMDB, RocksDB, and Cargo never unlink lockfiles:** Unlinking a lockfile while another process holds or awaits a lock causes a classic **split-inode race** — an existing holder retains `LOCK_SH`/`LOCK_EX` on the unlinked inode while a newcomer creates and locks a brand-new inode at the same filename, breaking mutual exclusion. Mature embedded databases (SQLite `-shm`, LMDB `data.mdb-lock`, RocksDB `LOCK`, Cargo `.cargo-lock`) treat lockfiles as persistent sidecars and rely on OS kernel lock release upon FD close or process death (`SIGKILL` / crash).
2. **Why DuckDB's model differs from SQLite WAL:** DuckDB enforces *1 writer OR N readers* (mutually exclusive across processes), whereas SQLite WAL natively supports *1 writer + N concurrent readers* across processes. FathomDB's OS lock layer sits above SQLite WAL specifically to: (a) fail fast on a second writer `Engine` (preventing competing `ProjectionRuntime`/`PhysicalMaintenance` workers), and (b) give offline exclusive/sidecar-mutating ops (`migrate`, `recover`, `compact_offline`, `data-plane-integrity`, `complete-erasures`, `export_logical_archive_v2`, `import_logical_archive_v2`, `restore_migration_backup`) deterministic mutual exclusion against **both** writers and `open_readonly` readers.
3. **POSIX (`flock`) vs. macOS/BSD vs. Windows (`LockFileEx`) constraints:**
   - **Unix `flock(2)`:** Whole-file only (`LOCK_EX` conflicts with `LOCK_SH`), so a single `.lock` file cannot simultaneously hold an exclusive writer lock and shared reader locks. Never upgrade `LOCK_SH -> LOCK_EX` in place (racy on macOS/BSD where the kernel drops `LOCK_SH` first). Our dual-lockfile design never upgrades locks; exclusive offline ops acquire `<db>.lock` then `<db>.rlock` in strict canonical order.
   - **Windows `LockFileEx` (Rust `std::fs::File::try_lock` / `try_lock_shared`):** Requires `GENERIC_READ` or `GENERIC_WRITE` on the handle (`.read(true)` is valid for `try_lock_shared()`; never `.append(true)` alone). Locks are mandatory and cover `[0, MAX]`, so reading writer PID from `<db>.lock` returns `None` on Windows (`tests/compatibility.rs:185-193`), and Windows refuses deleting/unlinking an open file handle. Keeping `<db>.rlock` 0-byte, read-only-locked, and **never unlinked** avoids every Windows sharing/truncation/delete conflict. (Note: antivirus/Windows Defender can briefly hold file handles post-crash; bounded retry or fail-closed `DatabaseLocked` handles transient contention.)
   - **Network filesystems (NFSv3/NFSv4, SMB/CIFS):** `flock` over NFSv3 (`lockd`/`statd`) can hang or silently misbehave, and SQLite WAL `-shm` mmap is unsafe across network hosts. Emit `tracing::warn!` via `libc::statfs` (Unix) / `GetDriveTypeW(DRIVE_REMOTE)` + UNC prefix (Windows) and document local-FS-only support.

## 2. Empirical Spike & Adversarial Probe Results (`7/7` + `2-core` PASS)

| Probe | Result | Exact Measured Evidence |
| --- | --- | --- |
| **A1** (1 writer + 4 RO child readers + 2nd writer refusal) | **PASS** | Writer held `<db>.lock` (`writer_pid=533750`); all 4 child readers concurrently held `try_lock_shared()` on `<db>.rlock` (`0 B`, opened `O_RDONLY` once created) and observed live WAL commits (`count=5` -> `count=10`) under `mode=ro` + `PRAGMA query_only=ON`. 2nd writer child failed fast in **`16 µs`** with exact `holder_pid=533750`. |
| **A2** (Offline exclusive `.lock -> .rlock` + 40-iter hammer) | **PASS** | Matrix: writer-only `.lock` -> `BLOCKED_LOCK` (`15–24 µs`); reader-only `.rlock` -> `BLOCKED_RLOCK` (`33 µs`); idle -> `ACQUIRED_BOTH` (`25–30 µs`). Full-host 6-proc × 40-iter hammer: `127 ms`, **`0` deadlocks**, **`0` exclusivity violations** (`MAP_SHARED` atomic verifier). **`taskset -c 0,1` 2-core hammer:** `129 ms`, **`0` deadlocks**, **`0` exclusivity violations**. |
| **A3** (Fresh-DB bootstrap race: WITHOUT vs. WITH exclusive `.rlock`) | **PASS** | **Without exclusive `.rlock`:** racing reader hit partially initialized DB (`user_version=0`, `journal_mode="delete"`, `no such table: canonical_nodes`). **With exclusive `.rlock`** held by writer during `DELETE->WAL` + Schema `41` init then released: racing reader failed fast in **`14 µs`** (`RLOCK_WOULDBLOCK`), then cleanly read `user_version=41`, `journal_mode="wal"`, `canonical_nodes=1`. |
| **A4** (Adversarial split-inode `unlink` race proof) | **PASS** | **Broken unlink-on-close:** Reader 1 held `LOCK_SH` on `ino=57419458`; Reader 2 unlinked `.rlock`; Exclusive opener created & locked `ino=57419460` **while Reader 1 remained alive on `57419458`** (mutual exclusion broken!). **Never-unlink `.rlock`:** Reader 1 held `ino=57419461`; Reader 2 exited without unlinking; Exclusive opener saw `BLOCKED_RLOCK` on `57419461` and acquired `ACQUIRED_BOTH` on identical `ino=57419461` only after Reader 1 exited. |
| **A5** (`SIGKILL`, `O_NOFOLLOW`, `O_CLOEXEC`, `create_if_missing=false`) | **PASS** | `SIGKILL` recovery: kernel released `.lock` in **`193 µs`** and `.rlock` in **`137 µs`** (`0` stale hangs). `O_NOFOLLOW` rejected all 4 valid/dangling symlink cases (`ELOOP = 40`). `O_CLOEXEC` prevented grandchild (`sleep 15`) FD inheritance (positive control without `FD_CLOEXEC` proved lock remained held). `create_if_missing=false` stated `<db>` first -> **`0` files created**. |
| **A6** (`chmod 0555` RO directory matrix for `immutable=1`) | **PASS** | Clean DB (no `-wal`/`-shm`): raw `mode=ro` failed `SQLITE_READONLY_DIRECTORY (1544)`; guarded `immutable=1` succeeded (`0` byte delta). `0`-byte `-wal` + no `-shm`: raw `mode=ro` failed **`SQLITE_CANTOPEN (14)`**; guarded `immutable=1` succeeded (`0` byte delta). Active writer holding `.lock` in `0555` dir: RO `try_lock_shared()` probe on `.lock` detected contention -> **`REFUSED_LOCK_CONTENDED`**. Non-empty `-wal` (`4152 B`, with or without `-shm`): raw `immutable=1` **silently dropped the WAL row** (`Ok(1)` vs `2`), while guarded fallback failed closed (`REFUSED_NONEMPTY_WAL`). |

## 3. Phase 2 Performance Verification (`--release`, `spike_a_perf.rs`)

**Benchmark Environment:** Linux `x86_64` (`windchill3`, 24 logical cores, ext4 `/tmp` `f_type = 0xef53`), `--release`, bundled SQLite `3.54.1` (`rusqlite 0.41.1`), real Schema `41` `fathomdb_engine` stores (`--features operator`, `RuntimeSqliteMode::Performance`, `EmbedderChoice::None`).

### P1 — Lock & `statfs` Micro-Latency (`N = 10,000`)

| Operation | p50 (µs) | p95 (µs) | p99 (µs) | max (µs) | mean (µs) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Writer `.lock` (`O_NOFOLLOW\|O_CLOEXEC` + `try_lock` + write PID + drop) | 56.15 | 74.87 | 90.29 | 2106.50 | 58.04 |
| Reader `.rlock` (`O_RDONLY\|O_NOFOLLOW\|O_CLOEXEC` + `try_lock_shared` + drop, never unlinked) | 3.86 | 5.33 | 5.74 | 40.52 | 4.09 |
| Offline exclusive (`.lock` -> `.rlock` acquire + drop) | 9.56 | 13.63 | 14.44 | 78.24 | 10.06 |
| `libc::statfs` network-FS check on DB dir | 1.49 | 1.91 | 2.12 | 37.04 | 1.55 |
| Fresh-DB bootstrap (create `.rlock` + exclusive `try_lock` + drop) | 14.84 | 21.80 | 26.26 | 402.09 | 16.32 |
| Migrate bootstrap (existing `.rlock` + exclusive `try_lock` + drop) | 4.05 | 5.12 | 5.79 | 152.76 | 4.15 |

Reader `.rlock` + `statfs` adds **`~5.35 µs` p50 (`~0.005 ms`)** total overhead to `open_readonly`.

### P2 — `open_readonly` Startup Latency vs. Full `Engine::open` (`N = 50`, `10,000`-row Schema `41`, `13.00 MiB`)

| Mode | p50 (ms) | p95 (ms) | p99 (ms) | max (ms) | mean (ms) | Speedup vs. `Engine::open+close` (p50) |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `Engine::open_with_choice` (open only) | 9.456 | 13.542 | 17.451 | 17.451 | 10.037 | — |
| `Engine::open_with_choice` + `close` (total) | 10.703 | 15.286 | 20.310 | 20.310 | 11.541 | 1.00× |
| `open_readonly` [1 primary + 8 pool conns] (open only) | 0.418 | 0.507 | 0.720 | 0.720 | 0.433 | — |
| `open_readonly` [1 primary + 8 pool conns] (open + close) | 0.501 | 0.623 | 0.924 | 0.924 | 0.521 | **21.35×** |
| CLI `open_readonly` [1 conn] (open only) | 0.125 | 0.174 | 0.182 | 0.182 | 0.136 | — |
| CLI `open_readonly` [1 conn] (open + close) | 0.144 | 0.199 | 0.214 | 0.214 | 0.156 | **74.51×** |

### P3 — Cross-Process Coexistence Throughput & Tail Latency (`5,000`-row Schema `41`, `8.75 MiB`, `200` Writer Commits + `N` Child RO Processes)

Full-host (24 cores):

| `N_RO` | Writer p50 (ms) | Writer p95 (ms) | Writer p99 (ms) | Writer cmt/s | RO queries | RO q/s | RO p50 (ms) | RO p95 (ms) | RO p99 (ms) | Busy/Lock/Other Errs | WAL bytes (live -> post-close) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| 0 | 0.460 | 1.364 | 4.028 | 1542.6 | 0 | 0.0 | — | — | — | `0 / 0 / 0` | `4,280,712 B -> 0 B` |
| 1 | 0.733 | 2.076 | 4.488 | 1004.2 | 136 | 682.8 | 1.370 | 5.182 | 6.374 | `0 / 0 / 0` | `34,175,432 B -> 0 B` |
| 4 | 0.627 | 1.950 | 3.607 | 1050.9 | 608 | 3194.8 | 1.369 | 4.505 | 5.527 | `0 / 0 / 0` | `34,175,432 B -> 0 B` |
| 8 | 0.901 | 2.379 | 2.924 | 829.3 | 1200 | 4975.8 | 1.405 | 5.312 | 9.463 | `0 / 0 / 0` | `34,175,432 B -> 0 B` |

2-core constrained (`taskset -c 0,1`, 2 cores):

| `N_RO` | Writer p50 (ms) | Writer p95 (ms) | Writer p99 (ms) | Writer cmt/s | RO queries | RO q/s | RO p50 (ms) | RO p95 (ms) | RO p99 (ms) | Busy/Lock/Other Errs | WAL bytes (live -> post-close) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| 0 | 0.441 | 1.024 | 3.870 | 1641.6 | 0 | 0.0 | — | — | — | `0 / 0 / 0` | `4,280,712 B -> 0 B` |
| 1 | 0.593 | 1.725 | 3.055 | 1122.8 | 144 | 808.4 | 1.341 | 5.020 | 5.139 | `0 / 0 / 0` | `34,175,432 B -> 0 B` |
| 4 | 0.548 | 12.162 | 13.612 | 472.7 | 540 | 1276.3 | 2.117 | 11.199 | 18.038 | `0 / 0 / 0` | `34,175,432 B -> 0 B` |
| 8 | 0.564 | 19.480 | 22.453 | 302.0 | 940 | 1419.2 | 2.152 | 21.358 | 28.188 | `0 / 0 / 0` | `34,175,432 B -> 0 B` |

Across all `N in {0, 1, 4, 8}` on both 24-core and 2-core runs: **zero `SQLITE_BUSY`, zero lock errors, zero query errors**, near-linear RO scaling on 24 cores (`683 -> 3,195 -> 4,976 q/s` with flat RO p50 `~1.4 ms`), smooth saturation under 2-core oversubscription, and clean `0 B` post-close WAL checkpointing.

### P4 — Live Out-of-Process `VACUUM INTO` (`doctor safe-export` via `open_readonly`)

**Critical SQLite `3.54.1` Finding:** Executing `VACUUM INTO` on a `SQLITE_OPEN_READ_ONLY` (`mode=ro`) connection with `PRAGMA query_only = ON` **fails** with `SQLITE_READONLY (extended_code=8): "attempt to write a readonly database"`. Executing `VACUUM INTO` on the **same `SQLITE_OPEN_READ_ONLY` (`mode=ro`) connection with `PRAGMA query_only = OFF`** **succeeds**, while writes against the source DB (`DELETE FROM canonical_nodes ...`) remain refused by SQLite/OS `O_RDONLY`. Therefore, `doctor safe-export` / `Engine::backup` on an `open_readonly` handle MUST use a dedicated `mode=ro` connection with `query_only = OFF` (or an RAII guard restoring `query_only = ON`), relying on `SQLITE_OPEN_READ_ONLY` for source immutability.

Measurements (`10,000`-row Schema `41` store + `100` pre-export commits + `300` live commits):

| Metric | `16.82 MiB` store (`256 B` pad) | `44.98 MiB` stress store (`1,050 B` pad) |
| --- | --- | --- |
| Seed DB size / Snapshot size | `16.82 MiB` / `17.03 MiB` | `44.98 MiB` / `45.20 MiB` |
| `VACUUM INTO` duration | **53.33 ms** | **123.84 ms** |
| 64 KiB streaming SHA-256 duration | **10.49 ms** | **28.06 ms** |
| `PRAGMA integrity_check` duration / result | **108.79 ms** / `"ok"` | **213.29 ms** / `"ok"` |
| WAL growth (`pre` -> `peak_during`, `delta`) | `4.13 MiB` -> `15.52 MiB` (`+11.39 MiB`) | `4.08 MiB` -> `43.31 MiB` (`+39.23 MiB`) |
| Writer commit BEFORE / DURING / AFTER p50 (ms) | `0.435` / `0.581` / `0.357` | `0.403` / `0.445` / `0.397` |
| Writer commit BEFORE / DURING / AFTER p99 (ms) | `4.241` / `2.833` / `3.649` | `4.349` / `0.900` / `12.511` |
| Snapshot consistency | `schema=41`, `canonical_nodes=10100`, `search_index=10100`, `fk=0`, `data_plane_integrity(unbounded)=Ok(0)` | `schema=41`, `canonical_nodes=10100`, `search_index=10100`, `fk=0`, `data_plane_integrity(unbounded)=Ok(0)` |

## 4. Concrete Caveats & Recommendation

- **Caveat 1 (`0555` RO-dir error codes):** SQLite returns `SQLITE_READONLY_DIRECTORY (1544)` when `-wal` is absent, but `SQLITE_CANTOPEN (14)` when a `0`-byte `-wal` exists without `-shm`. Trigger RO-dir fallback from `EACCES`/`EROFS` on `.rlock` creation, gated strictly on (a) `.lock` absent or uncontended under `try_lock_shared()`, (b) `-shm` absent, and (c) `-wal` absent or `len == 0` (never allow `immutable=1` when `wal.len() > 0`).
- **Caveat 2 (`VACUUM INTO` requires `query_only = OFF` on a `mode=ro` connection):** Confirmed in P4 on SQLite `3.54.1`; `doctor safe-export` and `Engine::backup` on `open_readonly` handles must run `VACUUM INTO` on a `SQLITE_OPEN_READ_ONLY` connection with `PRAGMA query_only = OFF` (never weakening OS/SQLite `mode=ro` immutability on the source file).
- **Caveat 3 (Windows cross-OS CI verification):** Local spike verified Linux `x86_64`; macOS (`flock`) and Windows (`LockFileEx`, reparse points, `open.rs:553-561` close-before-unlink fix) remain mandatory Slice `20` hosted `ci.yml` gates.
- **Recommendation:** Lock **`G1-LOCK-PROTOCOL`** on the **dual-lockfile protocol (`<db>.lock` writer + never-unlinked `<db>.rlock` shared reader / exclusive bootstrap & offline ops)** with the verified A3/A4/A6/P4 guards above. Performance overhead is negligible (`~5.35 µs` lock/`statfs`, `21×–75×` faster open than `Engine::open`, `0` busy/lock errors under `N=8` full-host and 2-core load, and `53–124 ms` live out-of-process `VACUUM INTO`).
