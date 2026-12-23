---
title: Slice 0 — Environment, Infrastructure & Release Scaffold (FathomDB 0.8.39)
status: DRAFT
release: 0.8.39
date: 2026-12-22
---

# Slice 0 — Environment, Infrastructure & Release Scaffold (`0.8.39`)

## 1. Release Parameters & Baseline Verification

- **Target release:** FathomDB `0.8.39`
- **Ceremony profile:** `Full` (governed surface additions `read.catalog()`, `FrozenReadContextV1` wire codec & `PropertyPredicate` `F3` extensions, graph pagination contract `1F`, hot-path latency-gated observability `PR-14`, Node 24/26 LTS ABI window + prebuilt CLI binaries `PR-10`, storage/memory integrity remediations `EXT-P2-03`/`EXT-P2-02`/`EXT-P2-06`, and security/CI hardening)
- **Coordinator rotation:** After Prework (`0–9`), then every `2–3` execution slices, then pre-publish gate
- **Development branch:** `dev/0.8.39` cut from `origin/main`
- **Baseline commit:** `f5edfd54879199138d5c419c513d983e0263022e` (`origin/main == main`)
- **Development worktree:** `/mnt/data/worktrees/fathomdb-0.8.39` (clean working tree)
- **Preflight check:** `bash scripts/preflight.sh` passed (`hard_fails: []`; warning only for untracked `scripts/repo-prune/backups/` in primary checkout)
- **Prior published release:** `v0.8.38` (`ecea52b20`, Schema `41`)

## 2. Scope Lock & Hard Non-Goals (`dev/plans/0.8.39/scope.md`)

- **In scope:**
  1. **Slice 10 (`0.8.38` Retrospective Security, CI & Hygiene):** Resolve deferred Rust advisories (`url >= 2.5.9`, `serde_json >= 1.0.157`, `experiments/sdk_drivers/rust` `webpki-roots >= 1.0.10` / `rustix`, and owner-ruled `rmcp = "=3.5.1"` disposition), harden `security-audit.yml` (`if: always()` on `cargo audit`), fix `ci.yml` `--failed` rerun archive naming (`workspace-tests-${{ github.run_id }}` + `overwrite: true`), wire `check-test-target-coverage.py` into `agent-lint.sh`, run `perf_gates` under `--release` in `scripts/check.sh`, and add dual-partition `/` + `/tmp` disk & stale-dir checks to `scripts/preflight.sh`.
  2. **Pre-`0.8.39` Empirical Spikes (`seq-445`):** Spike `3a` (Candle CPU `4×` micro-batch + foreground yield) and Spike `3b` (Jetson Orin Node `24 LTS` + `26 LTS` standalone & Tegra `.node` smoke).
  3. **Cross-Release Remediation Backlog (8 items):** `EXT-P2-03`, `EXT-P1-03`, `EXT-P2-06`, `EXT-P2-02`, `FOLLOWUP-02`, `FOLLOWUP-03`, `FOLLOWUP-01`, and spending-gated `EXT-P1-02`.
  4. **Low-latency observability, error ergonomics & SDK polish (`PR-14` / `Item 8`):** Strictly gated by matched before/after hot-path latency regression tests (`dev/design/low-latency-observability.md`).
  5. **Multi-device Need 1 (`read.catalog()`) & `F3` expanded `PropertyPredicate` (`in` + bounded OR groups):** ADR, `FrozenReadContextV1` wire codec, Path A packed-attr pushdown, SQL compilation across `search`/`read.canonical_page`/`read.list`/`graph.expand`, Rust/Python/TS/MCP parity.
  6. **Graph 50-neighbor truncation truthfulness & pagination (`1F`):** Truthful `complete` signaling and bounded cursor pagination; Cypher/unrestricted analytical graph queries excluded.
  7. **Node `24 LTS + 26 LTS` 2-version window & prebuilt 5-target `fathomdb-cli` GitHub Release binaries (`PR-10`, gated on Spike `3b`).**
  8. **Conditional:** Foreground-aware Candle CPU projection batch pacing (`3a`), included only if all 4 Go/No-Go gates pass.
- **Hard non-goals:** No `0.8.38` lock/WAL/Stage-1 replication rework; no December CUDA `13.0` dual-artifact release lanes (`seq-445` `3c`, deferred to January 2027); no parked items (`1H-1`–`1H-4`, `1C`, `1D` auto-graph, `1F` Cypher per `dev/notes/parked-decisions-2026-12-17.md`); `$0.00` paid API spend unless explicitly authorized by owner.

## 3. Environment & Infrastructure Audit (Read-Only, `2026-12-22`)

| Category | Observed State | Decision / Action Needed in Slice 10+ |
| --- | --- | --- |
| **Disk headroom & `/tmp` hygiene** | `/mnt/data/worktrees` (`/dev/nvme0n1p2`): **`264G` free** (`72%` used of `937G`); root `/` + `/tmp` (`/dev/nvme1n1p1`): **`115G` free** (`88%` used of `937G`); `/tmp` stale `fathomdb-*` dirs (>24 h): `19` (`<= 100`) | Healthy headroom on both partitions. Implement dual-partition check + `/tmp` stale-dir warning in `scripts/preflight.sh` during Slice 10. Keep all worktrees & Cargo targets under `/mnt/data/worktrees/`. |
| **Rust toolchain** | `rustc 1.95.0`, `cargo 1.95.0`, `cargo-nextest 0.9.152`, `cargo-deny 0.22.2`, `cargo-audit 0.22.1`, `lychee` installed | Ready. Use `scripts/test-rust-workspace.sh --nextest` on modified Rust tests before hosted CI. |
| **Python runtime** | System `Python 3.12.3`, `python3.11`, `uv`, `mkdocs` installed; worktree `.venv` not yet provisioned | Provision checkout-owned `.venv` via `bash scripts/setup-python-owned.sh --provision` in execution worktrees (never share `.venv` or use editable installs). |
| **Node / TS / MD tooling** | `node v26.8.2`, `npm 12.0.2`, `actionlint` installed; worktree `node_modules` not yet installed | Run `npm ci` at worktree root and `cd src/ts && npm install` in execution worktrees. Audit Node 24 LTS + 26 LTS matrix in Spike `3b` and `PR-10`. |
| **Local GPU (`windchill3`)** | GPU0: RTX 3090 (`sm_86`, `23,561 / 24,576 MiB` free, driver `580.196.07`); GPU1: RTX 3090 (`sm_86`, `24,106 / 24,576 MiB` free); GPU2: Quadro K620 (`sm_50`, display); `/usr/local/cuda/bin/nvcc` = `V12.6.68` | Retain `ADR-0.8.28` CUDA `12.6` floor unchanged; never mutate host driver or `/usr/local/cuda`. |
| **Local Windows VM (`virsh`)** | `gh-runner-wonl-win11` present on host (`State: shut off`) | Available for pre-CI Windows-sensitive lock/WAL/sidecar verification before dispatching hosted 5-platform `ci.yml`. |
| **Jetson Orin (`10.83.10.13`)** | Reachable via SSH (`ubuntu`, `Linux 5.15.199-tegra aarch64`, `L4T R36.5.2` / JetPack 6 / CUDA `12.6`, `871G` free on `/`; `node` not on non-login `PATH`) | Run Spike `3b` (Node 24 LTS & 26 LTS standalone + Tegra `.node` smoke) in disposable `/tmp` without mutating shipping configs or leaving `jetson-fathomdb` runner active. |
| **Live Security & Dependabot Baseline** | Root `Cargo.lock`: `7` vulnerabilities (`rmcp 3.5.1` ×3, `serde_json 1.0.149` ×3, `url 2.5.8` ×1) + `1` stale ignore (`RUSTSEC-2024-0436` in `deny.toml`) + `1` unmaintained warning (`chrono 0.4.45`); `experiments/sdk_drivers/rust/Cargo.lock`: `5` vulnerabilities (`serde_json` ×3, `url` ×1, `webpki-roots 1.0.7` `RUSTSEC-2026-0381`) + `rustix 1.1.4` unsound warning; `dev/tools/module-boundary-gate/Cargo.lock`: `0`; `src/ts` `npm audit`: `0`; root `package.json`: `4` low (`katex` via `markdownlint-cli2`); `31` open Dependabot alerts (`28` ghost `python/uv.lock`, `1` `dev/tools/onnx/export-requirements.txt` `transformers`, `1` `experiments/comp_drivers/surrealdb/Cargo.lock` `rsa`, `1` `dev/tools/mermaid/package-lock.json` `dompurify`) | Remediate in Slice 10 per Slice 1 audit and HITL Gate 1 ruling on `rmcp`. |
| **Registry / GitHub Actions State** | `v0.8.38` published cleanly (`Release` run `51067...`, `Jetson Tegra` run `51075...`, `CI` on `main` green); `3` open PRs (`#271`, `#270` Dependabot, `#254` old tegra PR). No new crates/PyPI/npm packages planned in `0.8.39` (new prebuilt `fathomdb-cli` binaries attach to GitHub Releases). | Keep `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.38"`, and `dev/platform-capabilities.json` at `0.8.38` until explicit owner authorization. |
