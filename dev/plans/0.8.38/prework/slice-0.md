---
title: Slice 0 — Environment, Infrastructure & Release Scaffold (FathomDB 0.8.38)
status: DRAFT
release: 0.8.38
date: 2026-12-17
---

# Slice 0 — Environment, Infrastructure & Release Scaffold (`0.8.38`)

## 1. Release Parameters & Baseline Verification

- **Target release:** FathomDB `0.8.38`
- **Ceremony profile:** `Full` (WAL checkpointing, cross-process locking, GDPR physical erasure interaction, multi-platform OS lock semantics)
- **Coordinator rotation:** Every 2 execution slices (`ROTATE_AFTER: 2`)
- **Development branch:** `dev/0.8.38` cut from `origin/main`
- **Baseline commit:** `d2b4a6f9278dff87dff26b3de4a806c85bf7b91e` (`seq-445` + `seq-446` verified on `origin/main`)
- **Development worktree:** `/mnt/data/worktrees/fathomdb-0.8.38` (clean working tree)
- **Preflight check:** `bash scripts/preflight.sh` passed (`hard_fails: []`)
- **Prior published release:** `v0.8.37` (`seq-444`, Schema `41`)

## 2. Scope Lock (`seq-445`) & Non-Goals

- **In scope:**
  1. Cross-process read-only coexistence (`PR-08`): `Engine::open_readonly` / shared reader lock across Linux, macOS, and Windows (preserving symlink/reparse-point `.lock` safety and adding NFS/network-FS warning), unlocking live out-of-process CLI `fathomdb doctor safe-export` and concurrent `fathomdb-mcp` read-only sessions alongside one active writer.
  2. Stage 1 single-writer replication (`PR-03` Phase B): formalize `Engine::backup` (`VACUUM INTO`) live snapshot workflows and design/implement an opt-in Litestream-compatible WAL & checkpoint mode explicitly reconciling `PRAGMA wal_checkpoint(TRUNCATE)` with `PRAGMA secure_delete = ON` GDPR physical erasure guarantees.
  3. Coordinated post-`drain()` / bulk-ingest WAL checkpoint bounds: eliminate `~6x` uncheckpointed `-wal` footprint growth (`179.79 MiB` vs. `30.92 MiB` on `10k` fixtures) via a coordinated checkpoint policy (`PASSIVE` / `RESTART` / `ExplicitMaintenance`) safe under active `open_readonly` and Stage 1 Litestream long-lived read transactions.
  4. Slice 0/9 triage candidate: evaluate whether Multi-device Need 1 `read.catalog()` rides in `0.8.38` or remains in `0.8.39`.
- **Hard non-goals:** Zero retrieval/ranking/embedder/reranker/CPU batch-pacing scope; no `PR-14` observability/SDK polish, `F3` `in`/OR filters, `1F` 50-neighbor graph pagination, or `PR-10` Node 24/26 / prebuilt CLI (`0.8.39`); no CUDA `13.0` changes (retain `ADR-0.8.28` CUDA `12.6` floor unchanged per `dev/design/cuda-13-jetson-and-host-transition.md`); no Path B IVF-Flat/ANN, Stage 2 multi-writer sync, or any item parked in `dev/notes/parked-decisions-2026-12-17.md`.

## 3. Environment & Infrastructure Audit (Read-Only)

| Category | Observed State | Decision / Action Needed in Slice 10+ |
| --- | --- | --- |
| **Disk headroom** | `/mnt/data/worktrees`: `419G` free (`55%` used); root SSD `/tmp`: `47G` free (`95%` used) | Keep all release/slice worktrees and Cargo target caches on `/mnt/data/worktrees/` (never root SSD). |
| **Rust toolchain** | `rustc 1.95.0`, `cargo 1.95.0` (matches `rust-toolchain.toml`) | Ready; no upgrade needed. |
| **Python runtime** | System `Python 3.12.3`; worktree `.venv` not yet provisioned | Provision checkout-owned `.venv` via `bash scripts/setup-python-owned.sh --provision` in execution worktrees (never share `.venv` or run editable installs). |
| **Node / TS / MD tooling** | `node v26.8.2`, `npm 12.0.2`, `lychee` installed; worktree `node_modules` not yet installed | Run `npm ci` at worktree root for `markdownlint-cli2` and `cd src/ts && npm install` in TS-touching slice worktrees. |
| **OS diagnostics & tools** | `strace` (`/usr/bin/strace`) installed for `AC-036`; `litestream` binary and `sqlite3` CLI not installed on `PATH` | Stage 1 Litestream-mode tests must simulate a real long-lived external SQLite WAL read transaction (using real bundled `rusqlite` / external child process holding `BEGIN DEFERRED` + `SELECT`), plus document external `litestream` CLI handoff. |
| **Cross-OS targets** | Local host is Linux `x86_64`; macOS (`arm64`/`x64`) and Windows (`x64`) lock/reparse-point semantics require hosted cross-OS `ci.yml` verification | Gate cross-OS lock tests (`flock` / `LockFileEx`, symlink/reparse-point, NFS/UNC warnings) on hosted 5-platform `ci.yml` before tagging. |
| **GPU / CUDA infrastructure** | `windchill3` CUDA `12.6` (`2x RTX 3090` + `Quadro K620`, R580) and pinned Jetson Orin (`10.83.10.13`, JetPack 6 / CUDA `12.6`) unchanged | Retain `ADR-0.8.28` CUDA `12.6` floor unchanged; defer CUDA `13.0` work to January 2027 (`dev/design/cuda-13-jetson-and-host-transition.md`). |
| **Registry / Trusted Publishers** | Existing crates/PyPI/npm packages already published through `v0.8.37` (`seq-444`); no new packages planned in `0.8.38` | Confirm `npm` `promote-npm-latest` OIDC posture and run `scripts/release/check-version-pins.py` before pre-tag push to `main`. |
