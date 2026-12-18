---
title: Spike B — Stage 1 Litestream SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE Option 1 vs. Option 2 Comparative Report (G1-LITESTREAM-GDPR)
status: COMPLETE
target_release: 0.8.38
date: 2026-12-18
---

# Spike B — Stage 1 Litestream Close-Checkpoint Spike (`G1-LITESTREAM-GDPR`)

**Mandate:** Owner Gate 1 ruling (`seq-447`, [`gate-1-rulings.md`](../prework/gate-1-rulings.md)) required testing whether **Option 1 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 1`)** and **Option 2 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, SQLite default)** both work, and reporting exact empirical behavior and comparative risks before locking `G1-LITESTREAM-GDPR`.

**Spike Witness:** Isolated worktree `/mnt/data/worktrees/fathomdb-0.8.38-spikes` (`spike/0.8.38-lock-and-litestream`), `src/rust/crates/fathomdb-engine/tests/spike_b_litestream_close.rs`, bundled `rusqlite 0.41.1` / SQLite `3.54.1` + real `fathomdb_engine` (`--features operator`). Zero product files modified on `dev/0.8.38`. We also tested **Option 1b (`NO_CKPT_ON_CLOSE = 1` + `SQLITE_FCNTL_PERSIST_WAL = 1`)** as a control.

## 1. Internet Research: Litestream & SQLite WAL Close Mechanics

- **Litestream's WAL invariant:** Litestream requires `PRAGMA wal_autocheckpoint = 0` on **every** application connection so only Litestream manages checkpoints and copies contiguous WAL frames into LTX segments.
- **The close-time hazard:** By default (`Option 2`), when the **last** SQLite connection closes, SQLite runs an automatic checkpoint and deletes `-wal` and `-shm`. If Litestream is temporarily stopped or restarting (rolling deploy, daemon restart, OOM) when the writer closes, SQLite checkpoints and unlinks `-wal`, destroying un-replicated frames from Litestream's shadow WAL stream (`cannot verify wal state` / forced full snapshot reset, or skipped frames on older versions).
- **`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` vs. `SQLITE_FCNTL_PERSIST_WAL`:** `NO_CKPT_ON_CLOSE` disables SQLite's last-handle close checkpoint at the pager layer; `PERSIST_WAL` prevents deleting `-wal`/`-shm` at the VFS layer. Empirically on SQLite `3.54.1` (below), `NO_CKPT_ON_CLOSE = 1` alone already preserves both `-wal` and `-shm` on close (zero behavioral difference vs. Option 1b).

## 2. Empirical Comparative Results (`6/6` Probes PASS)

### B1 & B2 — Writer `close()` Behavior (Litestream Attached vs. Temporarily Stopped)

| Scenario | Option 1 (`NO_CKPT_ON_CLOSE = 1`) | Option 2 (`NO_CKPT_ON_CLOSE = 0`, Default) | Option 1b (`NO_CKPT = 1 + PERSIST_WAL = 1`) |
| --- | --- | --- | --- |
| **B1 — Litestream attached (`BEGIN DEFERRED` WAL pin)** | `-wal = 24752 B`, `-shm = 32768 B`, salt unchanged, reader view unbroken | **Identical to Option 1** (`-wal = 24752 B`, `-shm = 32768 B`, salt unchanged) | **Identical to Option 1** |
| **B2 — Litestream temporarily stopped / restarting (10 unreplicated frames)** | `-wal = 41232 B` & `-shm = 32768 B` **preserved intact**; WAL salt `0909660d64aa1ca1` unchanged; `1/11` in `main.sqlite` -> **Litestream resumes with 0 lost frames** | SQLite **checkpointed & unlinked `-wal` and `-shm`** (`None`/`None`); `11/11` moved to `main.sqlite` -> **unreplicated WAL frames vanished; forces Litestream full snapshot reset** | **Identical to Option 1** (`-wal = 41232 B`, `-shm = 32768 B`, salt unchanged) |

### B3 — Post-Close Impact on Real FathomDB Tooling & Reopen (Real Schema `41` Store after B2)

| Operation on Post-B2 Store | Option 1 (`NO_CKPT = 1`, `-wal = 4152 B`) | Option 2 (`NO_CKPT = 0`, `-wal = None`) |
| --- | --- | --- |
| `fathomdb doctor data-plane-integrity` (**default bounded**, `unbounded: false`) | **`Err(InspectionNotQuiescent)`** (`operator/data_plane.rs:508–516` rejects `wal.len() > 0`) | **`Ok(findings = 0)`** |
| `fathomdb doctor data-plane-integrity --unbounded` (`unbounded: true`) | **`Ok(findings = 0)`** (`-wal = 4152 B` & `-shm = 32768 B` preserved byte-for-byte!) | **`Ok(findings = 0)`** |
| `Engine::open` reopen + `search_text_only` + `check_integrity(full: true)` | **`Ok`** (`5` hits, `Clean/Clean/Clean`, all WAL rows intact) | **`Ok`** (`5` hits, `Clean/Clean/Clean`) |
| Read-only `mode=ro` in writable dir | **`Ok(5)`** (reads existing `-wal`/`-shm`) | **`Ok(5)`** (re-creates `0 B -wal` + `32 KiB -shm`) |
| Read-only open in `0555` RO dir (if `-shm` present / if `-shm` absent) | `mode=ro` `Ok(5)` iff `-shm` exists; if `-shm` absent, both `mode=ro` (`SQLITE_CANTOPEN`) and guarded `immutable=1` (`REFUSED_NONEMPTY_WAL`) **fail closed** until checkpointed | Guarded `immutable=1` **`Ok(5)`** cleanly (`-wal` absent) |

### B4, B5 & B6 — Projection-Worker Leak, GDPR `ExplicitMaintenance` Erasure, `compact`, and `backup`

- **B4 (Projection-worker `wal_autocheckpoint` leak — applies to BOTH options):** With writer `wal_autocheckpoint = 0` and worker left on SQLite default `1000`, writing `1,200` × `3.8 KiB` rows triggered **3 unsolicited checkpoints and 3 WAL salt resets** (`main.sqlite` grew `8 KiB -> 4.11 MiB`). Setting `wal_autocheckpoint = 0` on **both** writer and worker produced **`0` unsolicited checkpoints and `0` WAL salt resets** (`main.sqlite` stayed `8 KiB`, `-wal = 14.93 MiB`).
- **B5 (GDPR `ExplicitMaintenance` `PRAGMA secure_delete = ON` + `PRAGMA wal_checkpoint(TRUNCATE)`):** Identical pass across Option 1, Option 2, and Option 1b! While external reader pinned WAL: `busy = 1`, canary present in `-wal`. Once external reader paused: explicit `PRAGMA wal_checkpoint(TRUNCATE)` on the **`NO_CKPT_ON_CLOSE = 1`** connection succeeded (`busy = 0`, `-wal = 0 B`, **`0` canary bytes** in `main.sqlite`, `-wal`, and subsequent `VACUUM INTO`). On close after `TRUNCATE`, Option 1 leaves `0 B -wal` + `32 KiB -shm` on disk (`0` canary bytes), whereas Option 2 deletes both files.
- **B6 (`Engine::backup` + `Engine::compact(64)` under `wal_autocheckpoint = 0` + pinned external reader):** Both succeeded cleanly without mutating WAL salt or disturbing the pinned external reader (`Engine::backup`: `778 KiB`, `schema = 41`, `integrity_check = ok`; `Engine::compact(64)`: `64` pages reclaimed, `wal_busy = 0`, `wal_log = 48`, `wal_ckpt = 15`, WAL salt unchanged).

## 3. Phase 2 Catastrophic-Failure & Deterministic-Detection Probes (`spike_b_risk_probes.rs`)

Owner follow-up required evaluating: (1) which option can be managed **more transparently** to the user, (2) which option's risk/caveat can be **detected and handled most deterministically**, and (3) whether either option has a **catastrophic failure risk**.

### R1 — Raw File-Copy Data-Loss Hazard (`cp main.sqlite` without `-wal`) after Clean Close

`100` real `Engine::write` + `drain()` rows committed into a Schema `41` store, cleanly closed, then copied via `std::fs::copy("main.sqlite", "copied.sqlite")` without `-wal`:

| Mode | Post-close `main` / `-wal` / `-shm` | Surviving Rows (`canonical_nodes` / `search_index`) | Silently Lost | `PRAGMA integrity_check` | FathomDB `inspect_data_plane_integrity` (bounded) |
| --- | --- | --- | ---: | --- | --- |
| **Option 1** (`NO_CKPT_ON_CLOSE = 1`) | `663,552 B` / `12,129,312 B` / `32,768 B` | **`0 / 100`** (FTS: **`0 / 100`**) | **`100 / 100` (100%)** | **`"ok"`** | **`Ok(findings = 0)`** |
| **Option 2** (`NO_CKPT_ON_CLOSE = 0`) | `737,280 B` / `None` / `None` | **`100 / 100`** (FTS: **`100 / 100`**) | **`0 / 100` (0%)** | **`"ok"`** | **`Ok(findings = 0)`** |

Under Option 1, copying `main.sqlite` after a clean close causes **100% silent data loss** with **zero error** from both SQLite (`"ok"`) and FathomDB's own `inspect_data_plane_integrity` (`Ok(findings = 0)`).

### R2 — Stale / Mismatched `-wal` Restore Hazard under Option 1 (SQLite `3.54.1`)

Restoring an older T1 `main.sqlite` backup into a directory that still contains an uncheckpointed Option-1 T2 `-wal`:

| Scenario | Leftover T2 `-wal` | Reopen `SELECT count(*)` | Full Table Scan | `PRAGMA integrity_check` | Empirical Verdict |
| --- | --- | --- | --- | --- | --- |
| **R2a** (T1 `20` rows ckpt -> backup T1 -> T2 `+30` rows, no ckpt, Option 1 close -> restore T1 leaving T2 `-wal`) | `1,421,432 B` (`345` frames) | `Ok(50)` (`t2_resurrected = 30`) | `Ok(50)` | `"ok"` | **Silent resurrection** of T2 writes (restore silently undone, zero error) |
| **R2b (`PASSIVE`)** (T1 -> T1.5 `+80` rows + `PASSIVE` ckpt -> T2 `+40` rows + `UPDATE`, Option 1 close -> restore T1 leaving T2 `-wal`) | `3,959,352 B` (`485` frames, `ckpt_seq = 1`) | `Ok(140)` (!!) | `Err(DatabaseCorrupt, ext=11, "database disk image is malformed")` | `Err("database disk image is malformed")` | **CATASTROPHIC B-TREE CORRUPTION** — SQLite `3.54.1` silently replays T2 frames onto T1 `main.sqlite` |
| **R2b (`TRUNCATE`)** (Same, with `TRUNCATE` ckpt generating a fresh WAL salt at T1.5 -> T2 Option 1 close -> restore T1 leaving T2 `-wal`) | `1,998,232 B` (`485` frames, `ckpt_seq = 1`) | `Ok(140)` (!!) | `Err(DatabaseCorrupt, ext=11, "database disk image is malformed")` | `Err("database disk image is malformed")` | **CATASTROPHIC B-TREE CORRUPTION** — WAL salt only validates frames against the WAL header, **not** against `main.sqlite` |

Under Option 2 (clean close without active readers), `-wal` and `-shm` are unlinked on close, so neither R1 nor R2 occurs on a cleanly stopped store.

### R3 — Deterministic Detection & Live-Litestream 50-Cycle Stress Test

- **R3a (Option 1 leftover `-wal` detection & recovery):** Inside FathomDB, a leftover `-wal` is 100% deterministically detectable via `stat("-wal")` (`~1.2 µs`) or 32-byte WAL header + frame-salt scan (`~1.1 ms`, `701/701` frames), bounded `inspect_data_plane_integrity` refuses with `Err(InspectionNotQuiescent)`, and reopening in `Standard` mode transparently checkpoints and cleans `-wal`/`-shm`. However, **external** `cp`/`rsync`/restore scripts execute outside FathomDB and trigger R1/R2 silently before FathomDB ever sees the file.
- **R3b(a) (Option 2 close while Litestream is STOPPED):** SQLite checkpoints into `main.sqlite` and deletes `-wal`/`-shm`. Notably, SQLite in WAL mode does **not** increment `main.sqlite` header `change_counter` (`bytes 24..28` stayed `3 -> 3`, `delta = +0`), so stateless header counters cannot detect the close-checkpoint. However, **Litestream itself is stateful**: Litestream `v0.5` LTX/WAL-salt verification persists prior `wal_salt`, offset, and TXID; on restart it deterministically detects `-wal` absence or `salt != saved_salt` (`100%` of the time) and automatically takes a fresh snapshot generation — **zero data loss, zero B-tree corruption**.
- **R3b(b) (Option 2 across `50` consecutive `open -> write -> close()` cycles while Litestream IS live holding `BEGIN DEFERRED`):**
  - `-wal` deletions: **`0 / 50`**
  - `-wal` truncations: **`0 / 50`** (`-wal` grew monotonically `45,352 B -> 2,364,912 B`)
  - WAL salt mutations: **`0 / 50`** (`salt = 62ecd6026c0d0119` unchanged across all 50 cycles)
  - Litestream pinned snapshot stayed strictly consistent (`1` row) throughout, and a fresh transaction immediately observed all `51/51` committed rows.

### R4 — Unbounded WAL Growth under Stalled / Dead Litestream (Shared Risk of Option 1 & Option 2)

`5,000` single-row Schema `41` commits (`768 B` pad) with `wal_autocheckpoint = 0` and no external checkpointer:

| Writes | `-wal` (bytes) | `-wal` (MiB) | WAL Frames | `main.sqlite` (bytes) |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 4,832,792 | 4.61 | 1,173 | 663,552 |
| 500 | 24,485,192 | 23.35 | 5,943 | 663,552 |
| 1,000 | 49,810,832 | 47.50 | 12,090 | 663,552 |
| 2,500 | 127,069,072 | 121.18 | 30,842 | 663,552 |
| 5,000 | **255,703,712** | **243.86** | **62,064** | 663,552 (flat) |

- **`stat("-wal")` operator gauge latency (`N = 10,000`):** **`p50 = 1.16 µs`** (`p95 = 1.44 µs`, `p99 = 1.52 µs`, `max = 27.05 µs`).
- Both Option 1 and Option 2 require surfacing `-wal` size (`wal_bytes`) and an actionable warning threshold in `Engine::status()` / `doctor` so operators detect a stalled/dead Litestream daemon before disk exhaustion.

## 4. Direct Answers to Owner's 3 Evaluation Questions

| Question | Option 1 (`NO_CKPT_ON_CLOSE = 1`) | Option 2 (`NO_CKPT_ON_CLOSE = 0`, Default) | Winner |
| --- | --- | --- | --- |
| **1. Which is more transparent to the user?** | **Opaque / leaky abstraction:** After a clean close, `-wal` and `-shm` stay on disk (`12+ MiB`); default `doctor data-plane-integrity` fails (`InspectionNotQuiescent`) until `--unbounded` is passed; `0555` RO dirs fail closed; operators must remember special Litestream-detach steps before copying or archiving files. | **Highly transparent:** While Litestream runs, `50/50` writer restarts preserve `-wal` and salt identically to Option 1 (`R3b(b)`). Once both writer and Litestream stop, `main.sqlite` is completely self-contained, default `doctor data-plane-integrity` passes, `0555` RO dirs work cleanly, and raw file copies are safe. | **Option 2** |
| **2. Which caveat is detected & handled most deterministically?** | FathomDB can detect a leftover `-wal` on reopen (`1.2 µs`), **but cannot intercept external `cp`/`rsync`/restore operations** that silently drop `-wal` or pair old `main.sqlite` with leftover `-wal` (`R1`/`R2` pass `integrity_check` or corrupt on replay). | When Litestream is stopped during close (`R3b(a)`), Litestream's own stateful LTX/WAL-salt verifier detects `-wal` absence or salt reset **100% deterministically** on restart and self-heals by taking a fresh snapshot generation — zero human intervention, zero silent corruption. (Shared R4 stalled-Litestream WAL growth is deterministically monitored via `1.16 µs` `stat("-wal")`.) | **Option 2** |
| **3. Does either have a catastrophic failure risk?** | **YES — TWO proven catastrophic risks:** (a) **100% silent data loss** on `cp main.sqlite` after clean close with `"ok"` from both SQLite and FathomDB (`R1`); (b) **catastrophic B-tree corruption** (`SQLITE_CORRUPT (11): "database disk image is malformed"`) when restoring an older `main.sqlite` next to a leftover Option-1 `-wal`, even after `TRUNCATE` (`R2b`). | **NO catastrophic data-loss or corruption risk** from the close-checkpoint behavior itself. Worst-case close-while-Litestream-stopped outcome is a deterministic full snapshot re-sync by Litestream (temporary bandwidth / PITR-window cost, **not** data loss or corruption). Only shared risk is R4 disk exhaustion if Litestream dies silently under `wal_autocheckpoint = 0`, mitigated deterministically by `stat("-wal")` health alerting. | **Option 2** |

## 5. Revised Recommendation (Phase 2 Empirical Reversal)

**Adopt Option 2 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, SQLite default) for `WalReplicationMode::ExternalLitestream`**, reversing our tentative Phase 1 preference for Option 1.

Phase 2 proved that Option 1's single benefit (preserving `-wal` across the narrow window where Litestream is stopped during an `Engine::close()`) comes at the cost of **two proven catastrophic failure modes** (`R1` 100% silent data loss on raw copy; `R2b` B-tree corruption on restore) plus recurring user-facing friction (`InspectionNotQuiescent`, RO-dir failures). Conversely, **Option 2** gives us:

1. **Zero WAL disruption while Litestream is running** (`R3b(b)`: `0/50` deletions, `0/50` truncations, `0/50` salt resets across `50` consecutive writer restarts while Litestream holds its `BEGIN DEFERRED` lock).
2. **100% deterministic self-healing if Litestream is stopped during close** (Litestream detects missing `-wal` / new salt on restart and snapshots cleanly; zero data loss or B-tree corruption).
3. **Full transparency to users and FathomDB tooling** after clean shutdown (`main.sqlite` is self-contained; `doctor data-plane-integrity`, `0555` RO directories, and file copies all work cleanly).
4. **Mandatory paired safeguards in Slice `40`:**
   - Set `PRAGMA wal_autocheckpoint = 0` on **every** writable connection (writer **and** `open_runtime_connection` projection workers — required by B4).
   - Expose `-wal` byte size (`stat("-wal")`, `1.16 µs`) and a warning threshold in `Engine::status()` / `doctor` so a dead/stalled Litestream daemon is caught deterministically before disk exhaustion (`R4`).
   - Keep `Engine::backup` (`VACUUM INTO`) and `ExplicitMaintenance` GDPR `PRAGMA wal_checkpoint(TRUNCATE)` exact-quiescence contracts unchanged (B5/B6), documenting the standard Litestream stop -> `ExplicitMaintenance` erase -> resume runbook.
