---
title: FathomDB 0.8.35 Prework Slice 0 — Environment, Infrastructure & Release Scaffold
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 0 — Environment, Infrastructure & Release Scaffold (`0.8.35`)

## 1. Branch, Worktree & Preflight Gate

- **Canonical repo:** `/home/coreyt/projects/fathomdb` (`origin/main` at `7cd49bdbfccf03438301b7e764219842e43fd782`, `v0.8.34` published `2026-12-04`)
- **Development branch:** `dev/0.8.35`
- **Development worktree:** `/mnt/data/worktrees/fathomdb-0.8.35` (cut from `origin/main` at `7cd49bdbf`)
- **Ceremony profile:** `Standard` (`Feature / Minor Release` — frozen engine/SDK feature surface, benchmark runner & adapter upgrades, `docs/benchmarks/` publication, and 6 pre-1.0 verification hardening harnesses)
- **Live release state (`python3 scripts/release-current.py`):** `0.8.35` active (`dev/plans/runs/STATUS-0.8.35.md`, `dev/plans/release-state-0.8.35.json`, generated views synced via `scripts/check-release-state-views.sh --write`).
- **Disk headroom:** `/mnt/data/worktrees` has `591G` free (`>= 10G` required).

## 2. Toolchains & Runtimes Audit (Read-Only)

| Component | Current State in `/mnt/data/worktrees/fathomdb-0.8.35` | Decision / Action Needed (Deferred to Slice 10+) |
| :--- | :--- | :--- |
| **Rust / Cargo** | `rustc 1.95.0 (59807616e 2026-04-14)`, `cargo 1.95.0` | Matches `Cargo.toml` MSRV (`1.95.0`). `cargo-fuzz` and `cargo-nextest` are installed on `PATH`. |
| **Python & `.venv`** | System `/usr/bin/python3` (`3.12.3`), `uv` and `maturin` on `PATH`. **Worktree `.venv` is absent.** | Provision checkout-owned non-editable `.venv` via `bash scripts/setup-python-owned.sh --provision` in Slice 10 (never borrow another checkout's `.venv`, never `pip install -e` / `maturin develop`). Install competitive benchmark packages (`lancedb`, `sqlite-vec`, `mem0ai`, `graphiti-core`, `kuzu`, `surrealdb`, etc.) in isolated benchmark venvs or pinned extras per Slice 10/20. |
| **Node / npm / TS** | `node v26.8.2`, `npm 12.0.2`. **Root `node_modules/` and `src/ts/node_modules/` are absent.** | Run `npm ci` at worktree root (for `markdownlint-cli2` + `js-yaml`) and `cd src/ts && npm ci` in Slice 10 for TS benchmark driver. |
| **Lint & Verification CLIs** | `actionlint`, `lychee`, `strace`, `cargo-fuzz`, `cargo-nextest` present on `PATH`. | Ready for Slice 10+ lint, fuzzing (`PR-13`), and verification. |

## 3. Platforms, Hardware & CI Infrastructure Audit

| Target / Infra | Status & Constraints | Action / Gate |
| :--- | :--- | :--- |
| **Local Workstation (`windchill3`)** | Linux `x86_64`; 2x RTX 3090 + 1x Quadro K620. | Routine dev/tests run CPU-only (`CUDA_VISIBLE_DEVICES=""`); Track 1/4 GPU benchmarks and Slice 45 GPU-concurrent backup/compact use single RTX 3090. |
| **Jetson Orin (`aarch64` Tegra)** | Referenced in Track 4 hardware matrix and Slice 45 GPU-concurrent backup/compact. | Verify reachability before Slice 30/45 execution. |
| **Benchmark Raw-Trace Storage** | `scripts/check-dev-hygiene.sh` forbids raw multi-hundred-MB benchmark dumps under `dev/plans/`. | Store raw benchmark traces under `data/` or external/release archives outside git; commit only pinned manifests and generated summary tables/charts in `docs/benchmarks/`. |
| **Priced LLM Budget & Model** | `HITL-02`: **$50** total cap, **Gemini Hydrogen** pinned as reader/judge for Track 1 & Track 2. | Enforce budget tracking and `$0` dry-run validation (Slice 20) before any priced run (Slices 30/40). |

## 4. Proposals for Slice 9 Triage

- **S0-P1:** Provision worktree-owned `.venv` (`scripts/setup-python-owned.sh --provision`), root `node_modules` (`npm ci`), and `src/ts/node_modules` (`cd src/ts && npm ci`) as the first step of Slice 10.
- **S0-P2:** Define an out-of-git raw benchmark trace root and enforce `scripts/check-dev-hygiene.sh` in Slice 10 before any runner execution.
- **S0-P3:** Enforce `$0` dry-run validation and per-run LLM cost accounting (`<= $50` cap, Gemini Hydrogen) in the upgraded `competitive.experiment.v3` runner.
