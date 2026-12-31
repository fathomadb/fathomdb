---
title: "FathomDB 0.8.40 — Prework Slice 0 (Environment, Infrastructure & Release Scaffold)"
status: COMPLETE
release: 0.8.40
slice: 0
date: 2026-12-29
baseline_sha: 3dea3dff9c77840e91dc97a5d4a832ff6a90d01c
---

# Slice 0 — Environment, Infrastructure & Release Scaffold

## 1. Worktree & Branch Scaffold

- **Primary checkout (read-only during dev):** `/home/coreyt/projects/fathomdb` (`main` @ `3dea3dff9c77840e91dc97a5d4a832ff6a90d01c`, aligned with `origin/main`).
- **Release development worktree:** `/mnt/data/worktrees/fathomdb-0.8.40` (branch `dev/0.8.40`, cut from `3dea3dff9c77840e91dc97a5d4a832ff6a90d01c`).
- **Isolated `$0.00` empirical spike worktrees (one writer per checkout):**
  - `/mnt/data/worktrees/fathomdb-0.8.40-spike-s1` (`experiment/0.8.40-spike-s1`) — High-churn superseded vectors (`1H-2`)
  - `/mnt/data/worktrees/fathomdb-0.8.40-spike-s2` (`experiment/0.8.40-spike-s2`) — `100k`/`1M`/`100k` graph & ops scale profile (`1F`)
  - `/mnt/data/worktrees/fathomdb-0.8.40-spike-s3` (`experiment/0.8.40-spike-s3`) — `1E` Q1 (`O9`) + Q2 (`O5`/`O7` high-chunk lifecycle)
  - `/mnt/data/worktrees/fathomdb-0.8.40-spike-s4` (`experiment/0.8.40-spike-s4`) — `1E` Q3 (Pattern 3 vs. Pattern 5 vs. `O1` Best-Window CE crossover)
- **Existing preserved worktree:** `/mnt/data/worktrees/fathomdb-0.8.39-spike-3a` (`74M`, dirty experiment; untouched).

## 2. Preflight & Disk Headroom (`scripts/preflight.sh`)

- **Preflight verdict:** `pass` (`hard_fails: []`).
- **Disk headroom:**
  - `/`: `31 GiB` free (`>= 15 GiB` required)
  - `/tmp`: `98 GiB` free (`>= 15 GiB` required; **warning:** `5,262` stale `/tmp/fathomdb-*` dirs older than 24h — recommended cleanup before heavy qualification)
  - `/mnt/data/worktrees`: `95 GiB` free (ample for 4 parallel `--release` / `CARGO_PROFILE_DEV_DEBUG=0` spike builds)
- **Primary checkout warning:** Untracked `scripts/repo-prune/backups/` (and local notes) in `/home/coreyt/projects/fathomdb`; zero tracked dirtiness.

## 3. Toolchains, Hardware & Runners

| Component | Observed Value | Status / Notes |
| --- | --- | --- |
| **Rust / Cargo** | `rustc 1.95.0 (59807616e 2026-04-14)`, `cargo 1.95.0` | Matches `Cargo.toml` MSRV |
| **Python** | `Python 3.12.3` | `>= 3.11` (`tomllib` present); worktree `.venv` provisioned on demand via `setup-python-owned.sh` |
| **Node / npm** | `v26.8.2` / `npm 12.0.2` | Matches Node `24/26 LTS` window (`0.8.39` lock) |
| **CUDA Toolkit** | `nvcc 12.6, V12.6.68` (`/usr/local/cuda-12.6`) | Frozen unchanged for `0.8.40` per owner ruling (`2026-12-29`) |
| **Local GPUs (`windchill3`)** | GPU 0 & GPU 1: `2× NVIDIA GeForce RTX 3090` (`24 GiB` VRAM, driver `580.196.07`); GPU 2: `Quadro K620` (`sm_50`, display) | Free VRAM `> 23 GiB` on both 3090s; always use `CUDA_VISIBLE_DEVICES=0` + `flock /tmp/fathomdb-gpu.lock` |
| **Local Windows VM** | `virsh` check returned no active domains in sandboxed check | Verify via unconfined `virsh list --all` before final Windows qualification |
| **External Datasets** | `data/corpus-data` symlink absent on host; local BGE & MiniLM caches present under `~/.cache/fathomdb/` | All `S1`–`S4` spikes use deterministic `$0.00` offline synthetic/repo fixtures + local cached models |
| **Self-Hosted Runners** | Checked via GitHub API (see Prework Slice 7 / CI audit) | `jetson-fathomdb` repo runner & org GPU runner group `3` (`fathomdb-gpu-release`) verified green on `v0.8.39` |

## 4. Environment & Infrastructure Decisions Needed

- **None blocking Prework / Spikes `S1`–`S4`.** Optional hygiene: prune the `5,262` stale `/tmp/fathomdb-*` directories (>24h old) before Slice `65`/`70` qualification.
