---
title: FathomDB 0.8.35 Prework Slice 1 — Library & Security Sweep
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 1 — Library & Security Sweep (`0.8.35`)

Read-only audit of `/mnt/data/worktrees/fathomdb-0.8.35`.

## Findings

| Component | Current State | Risk / Pin Rationale |
| --- | --- | --- |
| **Root Rust workspace & fork patches** (`Cargo.toml`, `.cargo/config.toml`, `scripts/pinned-override-rot.json`, `deny.toml`) | Workspace at `0.8.34` (`fathomdb-embedder-api` at `0.8.0`), `rust-version = "1.95"`, `exclude = ["fuzz"]`. `[patch.crates-io]` pins `cudarc-fathomdb = "=0.21.0"` and `candle-{core,nn,transformers,kernels}-fathomdb = "=0.13.0"` via `file:///home/coreyt/projects/fathomdb-forks/...` + `.cargo/config.toml` HTTPS mirrors. | **Medium (governed).** Pins preserve the qualified static-CUDART/PTX cohort (`ADR-0.8.25`), enforced by `scripts/check-pinned-override-rot.py`. `deny.toml` sets `unknown-git = "warn"` and ignores `RUSTSEC-2024-0436` (transitive `paste 1.0.15`, 0 CVEs). |
| **Other exact Rust pins** (`src/rust/crates/*/Cargo.toml`, `src/inspector/Cargo.toml`) | `sqlite-vec = "=0.1.9"`, `ort = "=2.0.0-rc.10"`, `rmcp = "=3.5.1"`, `dunce = "=1.0.5"`, `httpmock = "=0.8.3"`. | **Low (documented).** `ort` is pinned to `rc.10` (`rc.12` had an `ort`/`ort-sys` VitisAI mismatch); `sqlite-vec` and `rmcp` exact pins avoid unreviewed ABI/protocol drift. |
| **Fuzzing workspace** (`fuzz/Cargo.toml`, `fuzz/fuzz_targets/*.rs`, `.gitignore`) | Standalone `fuzz/` (`arbitrary = "1.4.2"`, `libfuzzer-sys = "0.4.13"`, `rusqlite = "0.41"`, etc.). 7 targets exist. `fuzz/Cargo.lock` is gitignored. | **High (coverage gap + lockfile hygiene).** `fuzz_export_and_open_recovery.rs` covers `logical-export/v1`, **not** `logical-export/v2`. `DataPlaneIntegrityCursorV1` is `pub(crate)` in `fathomdb-engine` and has **no** fuzz target or `test-hooks` entry point. Gitignored `fuzz/Cargo.lock` means fuzz dependencies float across runs. |
| **Shipped Python packages** (`src/python*/pyproject.toml`) | All 3 shipped Python packages declare `dependencies = []` (0 shipped PyPI runtime deps). `src/python` extras pin `ruff==0.15.17`, `pyright==1.1.410`, `maturin>=1.9,<2`, `pytest>=8`, `hypothesis>=6`, etc. | **Low.** `security-audit.yml` runs `pip-audit==2.9.0` against `src/python` runtime deps (`[]`). |
| **Experiments: Python competitor & benchmark deps** (`experiments/*.py`, `experiments/adapters/`, `experiments/sdk_drivers/`) | **No** `pyproject.toml`, `requirements.txt`, or `uv.lock` exists under `experiments/`. `experiments/comp_fts.py` lazily imports `lancedb` and `pyarrow` with no version pin; `experiments/mem0_oss.py` shells out to external `memory-benchmarks`. No pins exist yet for `sqlite-vec`, `graphiti`/`zep`, `kuzu`, or `hipporag-2`. | **Medium–High (reproducibility & audit blind spot).** Unpinned/unlisted Python competitor packages bypass `pip-audit` and can drift silently across environments. |
| **Experiments: Standalone Rust drivers** (`experiments/comp_drivers/surrealdb/`, `experiments/sdk_drivers/rust/`) | `comp_drivers/surrealdb` pins `surrealdb = "=3.3.0"`. `sdk_drivers/rust` depends on `sha2 = "0.10"` (workspace/fuzz use `"0.11"`). | **Medium.** Excluded from root `Cargo.toml` and `.github/workflows/security-audit.yml`; `sdk_drivers/rust` carries a duplicated `sha2` major version (`0.10` vs `0.11`). |
| **TypeScript / npm** (`package.json`, `src/ts/package.json`) | Both have committed `package-lock.json` (`lockfileVersion: 3`), `npm_overrides: []` in `pinned-override-rot.json`. | **Low.** Both lockfiles are covered by `npm audit --audit-level=high` in `.github/workflows/security-audit.yml`. |

## Proposals for Slice 9 Triage

- **S1-P1:** Extend `fuzz/fuzz_targets/` with dedicated targets for `logical-export/v2` (`decode_manifest_v2`, `verify_ustar_archive_bytes`, `import_logical_archive_v2`) and `DataPlaneIntegrityCursorV1` (exposing a minimal `#[cfg(feature = "test-hooks")]` fuzz wrapper in `fathomdb-engine`).
- **S1-P2:** Introduce a dedicated, isolated `experiments/pyproject.toml` + `uv.lock` (or `experiments/requirements-competitors.lock.txt`)—strictly separate from `src/python/pyproject.toml` so shipped wheels stay at `dependencies = []`—pinning `lancedb`, `pyarrow`, `sqlite-vec`, `mem0ai`, `graphiti-core`/`zep-python`, `kuzu`, `hipporag` with `pip-audit` coverage.
- **S1-P3:** Include `experiments/comp_drivers/surrealdb/Cargo.lock` and `experiments/sdk_drivers/rust/Cargo.lock` in `cargo audit` (and align `sdk_drivers/rust` `sha2` to `"0.11"`).
- **S1-P4:** Decide `fuzz/Cargo.lock` tracking policy (keep gitignored vs. commit for deterministic offline/CI fuzzing and `cargo-audit` coverage).
- **S1-P5:** Keep `ort = "=2.0.0-rc.10"` and `deny.toml` `unknown-git = "warn"` for `0.8.35` (engine surface is frozen); carry `ort` 2.0 bump to post-`0.8.35` backlog.
