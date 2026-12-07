---
title: FathomDB 0.8.36 Prework Slice 0 — Environment, Infrastructure & Release Scaffold
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 0 — Environment, Infrastructure & Release Scaffold (`0.8.36`)

## 1. Branch, Worktree & Stacking State

- **Canonical repo:** `/home/coreyt/projects/fathomdb` (`origin/main` at
  `7cd49bdbf`, `v0.8.34` published `2026-12-04`; primary checkout local `main`
  is `b454b9534` and untouched).
- **Development branch:** `dev/0.8.36`
- **Development worktree:** `/mnt/data/worktrees/fathomdb-0.8.36`
- **Pinned fork-point SHA (`dev/0.8.35` tip):**
  `6fd2bc180` (`docs(0.8.35): author benchmarks, release notes, and pre-tag doc lockstep (WS-2)`).
  After `0.8.35` lands on `origin/main`, replay only `0.8.36` commits via:

  ```bash
  git fetch origin main
  git rebase --onto origin/main 6fd2bc180 dev/0.8.36
  ```

- **Ceremony profile:** **`Full`** (`Schema / Durability / Security`), elevated
  from `Standard` when owner directed (`2026-12-07`) that `0.8.36` be a public
  release carrying **Phase 1** repo cleanup / Rust test consolidation /
  targeted fixes followed by **Phase 2** Path A Rust vector storage & SIMD
  kernel (Schema `40 -> 41`, `sqlite-vec` removal).
- **Release-state deferral rule (`scripts/release-current.py`):**
  `dev/0.8.35` already carries a tracked live `dev/plans/release-state-0.8.35.json`
  and `dev/plans/runs/STATUS-0.8.35.md`. Because `scripts/release-current.py`
  hard-fails when more than one live release exists in a checkout, `dev/0.8.36`
  leaves `0.8.35`'s state/board untouched and defers creating
  `dev/plans/release-state-0.8.36.json` and `dev/plans/runs/STATUS-0.8.36.md`
  (and any generated-view markers) until after the post-`0.8.35` rebase onto
  `origin/main`.
- **Parallel worktree boundaries:**
  - `/mnt/data/worktrees/fathomdb-0.8.35` (`dev/0.8.35`): owned exclusively by
    the `0.8.35` release agent; never mutated from `0.8.36`.
  - `/mnt/data/worktrees/experiment-rust-vec` (`experiment/rust_vec`): owned
    exclusively by the Path A Rust Vector agent for retargeting `ADR-0.8.36`,
    design/verification docs, and cleanly separated prototype commits ready for
    `0.8.36` Phase 2 integration.

## 2. Toolchains & Runtimes Audit

| Component | Verified State in `/mnt/data/worktrees/fathomdb-0.8.36` | Status / Action Needed |
| --- | --- | --- |
| **Rust / Cargo** | `rustc 1.95.0 (59807616e 2026-04-14)`, `cargo 1.95.0`, `cargo-nextest 0.9.152`, `cargo-fuzz 0.13.2` | Matches workspace MSRV (`1.95.0`). Use `CARGO_PROFILE_DEV_DEBUG=0` for large test-consolidation build sweeps. |
| **Python & `.venv`** | Checkout-owned `.venv` provisioned via `scripts/setup-python-owned.sh --tools-only` (`Python 3.12.3`, `ruff 0.15.17`, `pyright 1.1.410`, `pytest 9.2.0`, `pytest-xdist 3.8.0`, `hypothesis 6.170.32`, `maturin 1.16.0`). | Dev/lint tools ready now; run `bash scripts/setup-python-owned.sh --provision` (non-editable wheel build) at the start of Slice 10 (never `pip install -e` / `maturin develop`). |
| **Node / npm / TS** | `node v26.8.2`, `npm 12.0.2`. Checkout-owned root `node_modules/` installed via `npm ci --offline` (`markdownlint-cli2 v0.24.2`). `src/ts/node_modules/` is absent. | Markdown gate ready now; run `cd src/ts && npm ci` in Slice 10 before TypeScript verification. |
| **Lint & Verification CLIs** | `actionlint 1.7.12`, `shellcheck 0.11.0`, `lychee 0.24.2`, `strace 6.8` on `PATH`. | All pinned lint/audit binaries verified on host. |

## 3. Platforms, Hardware & CI Infrastructure Audit

| Target / Infra | Verified State (`2026-12-07`) | Action / Gate |
| --- | --- | --- |
| **Sharded `nextest` CI bar on `main` (`TC-74`)** | `gh run list --branch main --workflow ci.yml --limit 10` shows **2 consecutive green** sharded `nextest` runs (`4748462...` `17m2s`, `4746839...` `18m18s`) after `4746363...` (`X`). | Bar is `>= 5` consecutive green runs on `main` (`2 / 5` today; `0.8.35` landing will move to `3 / 5`). Keep `--serial` default / `rust-workspace-race-report` until `5 / 5` is reached, or coordinate timing at Slice 20. |
| **Engine test-target inventory** | `src/rust/crates/fathomdb-engine/tests/` carries **`83` standalone `*.rs`** targets + **`14` grouped crates** on `6fd2bc180` (`+2` vs. `origin/main` from `0.8.35` Slice 45). | Audit all `83` standalone files and `scripts/lib/test_targets.py` (`check_grouped_test_isolation`) in Slice 5 / Slice 20. |
| **Local Workstation (`windchill3`)** | Linux `x86_64` (AVX2/FMA host for Path A SIMD testing); 2× RTX 3090 + 1× Quadro K620. | Throttle `CARGO_BUILD_JOBS` / `NEXTEST_TEST_THREADS` while any `0.8.35` runs remain active on `windchill3`; never alter host NVIDIA driver or `/usr/local/cuda` (12.6). |
| **Jetson Orin (`10.83.10.13`, `aarch64` NEON + Tegra CUDA)** | Shared with `0.8.35` until `0.8.35` closes (`/home/coreyt/projects/fathomdb-0.8.35` on Orin). | Keep Orin completely untouched until `0.8.35` closes; required in `0.8.36` Phase 2 for `aarch64` NEON SIMD verification and `v0.8.36` Tegra CUDA release evidence. |
| **Cross-OS Public Release Platforms** | Linux (`x64`/`arm64`), macOS (`x64`/`arm64` NEON), Windows (`x64`); crates.io, PyPI (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), npm, GitHub Releases, Docs Pages. | Verify crates.io OIDC Trusted Publishing for any new published crate (e.g., `fathomdb-vector-simd` if published as a workspace crate on crates.io — `0.0.0-reserve` + `cargo yank` + OIDC bind before tagging) and audit the rolled-forward `0.8.32` `promote-npm-latest` OIDC follow-up (`dev/agent-memory/release-and-packaging-traps.md`). |

## 4. Proposals for Slice 9 Triage

- **S0-P1:** Run `bash scripts/setup-python-owned.sh --provision` and `cd src/ts && npm ci` at the start of Slice 10 once implementation opens.
- **S0-P2:** Decide crates.io publication strategy for `fathomdb-vector-simd` (workspace-internal vs. published crate requiring pre-tag `0.0.0-reserve` + OIDC Trusted Publisher binding) before Phase 2 starts.
- **S0-P3:** Track `main` CI sharded `nextest` green streak (`2 / 5` on `2026-12-07`); only retire `rust-workspace-race-report` and flip `agent-test.sh` default to `--nextest` once `>= 5` consecutive green runs on `main` are verified (per `dev/design/release.md`).
- **S0-P4:** Audit the rolled-forward `promote-npm-latest` OIDC access configuration (`npmjs.com/package/fathomdb/access`) before cutting `v0.8.36`.
- **S0-P5:** Confirm whether any additional owner-requested repo cleanup/rearrange items or targeted public bug fixes should be added to Phase 1 (Slice 10) prior to Slice 9 HITL Gate 1.
