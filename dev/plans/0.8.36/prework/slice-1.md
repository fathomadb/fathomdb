---
title: FathomDB 0.8.36 Prework Slice 1 — Library & Security Sweep
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 1 — Library & Security Sweep (`0.8.36`)

Read-only audit of `/mnt/data/worktrees/fathomdb-0.8.36` (`dev/0.8.36`) and `/mnt/data/worktrees/experiment-rust-vec` (`0.8.36` Phase 2 Path A inputs). Offline checks run: `scripts/check-pinned-override-rot.sh` (pass) and `cargo audit --no-fetch` against 1,239 cached RustSec advisories.

## Pinned Dependencies, Forks & Toolchains

| Component / Manifest | Current Pin / Source | Rationale (Why Pinned) | Status / `0.8.36` Impact |
| --- | --- | --- | --- |
| **Rust workspace & CUDA/Candle forks** (`Cargo.toml`, `.cargo/config.toml`, `scripts/pinned-override-rot.json`, `experiments/sdk_drivers/rust/Cargo.toml`) | Axis W `0.8.35`, Axis E `fathomdb-embedder-api` `0.8.0`. `[patch.crates-io]` pins `cudarc-fathomdb = "=0.21.0"` (`rev 3509cd6b`) and `candle-{core,nn,transformers,kernels}-fathomdb = "=0.13.0"` (`rev 952edb7d`) via local `file:///` paths + `.cargo/config.toml` GitHub HTTPS mirrors. | Preserves the Slice 60 qualified static-CUDART/PTX cohort (`ADR-0.8.25`); enforced by `scripts/check-pinned-override-rot.py`. | **Clean / hold.** Offline pin-rot gate passes; `deny.toml` retains `unknown-git = "warn"` because `cargo-deny 0.22` `allow-git` cannot match hostless `git+file:///` lock URLs. |
| **Rust exact crate pins** (`fathomdb-engine`, `fathomdb-schema`, `fathomdb-embedder`, `fathomdb-mcp`, `src/inspector`, `experiments/comp_drivers/surrealdb`) | `sqlite-vec = "=0.1.9"`, `ort = "=2.0.0-rc.10"` (`onnx-embedder`), `rmcp = "=3.5.1"`, `dunce = "=1.0.5"` (Windows), `httpmock = "=0.8.3"` (dev), `surrealdb = "=3.3.0"` (eval). | Avoids unreviewed C-ABI/virtual-table (`sqlite-vec`), MCP wire (`rmcp`), Windows path (`dunce`), and test-harness (`httpmock`) drift; `ort` `rc.12` had a VitisAI `ort-sys` mismatch (`TC-9`). | **Action on `sqlite-vec` & `sha2`.** `fathomdb-mcp` still pins `sha2 = "0.10"` while all other workspace crates use `"0.11"` (only other `0.10` user is build-dep `cudaforge`). `sqlite-vec` removal vs. `< 41` migration needs explicit `H2` scoping. |
| **Rust MSRV & CI cache** (`Cargo.toml`, `rust-toolchain.toml`, `.github/workflows/*.yml`) | `rust-version = "1.95"`, toolchain `1.95.0`, `Swatinem/rust-cache` `v2.9.1` (19 workflow sites). | Deferred `1.95.0 -> 1.100.0` (LLVM `22.1 -> 23.1`) in `dev/plans/0.8.33/rolled-forward-public-oss-scope.md` requires `rust-cache >= v2.9.2`, Cargo build-dir v2 fixes in `smoke-source-archive.sh`, 19 `clippy::chunks_exact_to_as_chunks` edits, and Docker/runner lockstep. | **Postpone.** Coupling an MSRV/LLVM jump with Phase 2 Schema `40 -> 41` and new SIMD intrinsics adds avoidable cross-OS risk. |
| **Python packages** (`src/python/pyproject.toml`, `src/python-{cli,mcp}/pyproject.toml`, `experiments/pyproject.toml`) | All 3 shipped packages declare `dependencies = []` and `maturin>=1.9,<2`. `src/python` pins `ruff==0.15.17`, `pyright==1.1.410`. `experiments/pyproject.toml` isolates competitor eval deps (`lancedb`, `pyarrow`, `sqlite-vec`, `mem0ai`, `graphiti-core`, `kuzu`, `hipporag`, `google-genai`, `sentence-transformers`). | `maturin>=1.9,<2` is the measured PEP-639 `license-files` floor; `ruff`/`pyright` exact pins stabilize the clean-clone lint/typecheck gate; `experiments/` keeps eval deps out of shipped wheels. | **Clean.** Zero runtime PyPI deps shipped; `0.8.35` closed the prior `experiments/` manifest gap. |
| **TypeScript / npm** (`src/ts/package.json`, root `package.json`, `dev/tools/mermaid/package-lock.json`) | `src/ts`: zero runtime `dependencies` (platform `.node` `optionalDependencies` injected at publish time), `engines.node: ">=25 <27"`, `packageManager: "npm@11.20.0"`. Root (`private: true`): `markdownlint-cli2: "^0.24.2"`, `npm_overrides: []`. | Thin JS wrapper avoids bundling binaries; root `markdownlint-cli2@0.24.2` resolves `linkify-it@6.1.0` (fixes `GHSA-gfr2-rv44-r23c`) without overrides. | **Clean.** `dev/tools/mermaid/package-lock.json` is currently outside `security-audit.yml` `npm-audit`. |
| **CUDA policy** (`dev/adr/ADR-0.8.28-cuda-version-support-policy.md`, `.github/workflows/release.yml`) | CUDA `12.6` floor (`CUDARC_CUDA_VERSION=12060`), Linux `x86_64` `sm_75` (RTX 3090) + Jetson Orin `aarch64` `sm_87` (L4T R36); `windchill3` stays on R580. | Lowest toolkit shared by JetPack 6 and desktop `12.x` without raising PTX driver floor; R580 required for `windchill3` Quadro K620. | **Unchanged since `0.8.35`.** Path A SIMD is CPU-only (`AVX2/FMA` + `NEON` + portable); no `ADR-0.8.28` amendment needed. |

## Security, SBOM & `0.8.36` Phase 2 Supply-Chain Findings

| Area | Empirical Finding | Risk |
| --- | --- | --- |
| **Root `Cargo.lock` & `deny.toml` / `.cargo/audit.toml`** | `cargo audit --no-fetch` on root `Cargo.lock` (455 crates) and `experiment/rust_vec` `Cargo.lock` (457 crates): **0 vulnerabilities, 0 warnings**. Sole allowlisted advisory is `RUSTSEC-2024-0436` (transitive unmaintained `paste 1.0.15` via `tokenizers`/`candle-core-fathomdb`/`macro_rules_attribute`; 0 CVEs). | **Low.** |
| **`experiments/` Rust lockfiles in `.github/workflows/security-audit.yml`** | `cargo audit --no-fetch` on `experiments/comp_drivers/surrealdb/Cargo.lock` (526 crates, eval-only) fails with **3 vulnerabilities** (`RUSTSEC-2026-0194`, `RUSTSEC-2026-0195` on `quick-xml 0.39.4`, CVSS 7.5; `RUSTSEC-2023-0071` on `rsa 0.9.10`, CVSS 5.9, no fix) + **2 warnings** (`RUSTSEC-2023-0089` `atomic-polyfill`, yanked `pin-project-lite 0.2.17`). `experiments/sdk_drivers/rust/Cargo.lock` warns on yanked `pin-project-lite 0.2.17`. Because `surrealdb` runs inside the blocking `rust-supply-chain` job (unlike advisory `pip-audit-experiments`), weekly `main` audits fail on eval-only competitor CVEs. | **Medium–High (CI noise / false-red on `main`).** |
| **Secondary audit blind spots** | `dev/tools/module-boundary-gate/Cargo.lock` (0 vulns offline), `dev/tools/mermaid/package-lock.json`, `src/python-{cli,mcp}/pyproject.toml`, and gitignored `fuzz/Cargo.lock` are omitted from `.github/workflows/security-audit.yml`. | **Low–Medium.** |
| **New crate `fathomdb-vector-simd`** (`experiment/rust_vec`) | Pure Rust, **0 external dependencies** (uses `std::arch::{x86_64,aarch64}` `unsafe` intrinsics only; no `bytemuck`/C build scripts). Currently `publish = false` with no crate-root `LICENSE` or `README.md`. Promoting to `publish = true` (`H2` Option A) requires: one-time `0.0.0-reserve` crates.io publish + `cargo yank` + OIDC Trusted Publisher binding to `release.yml` pre-tag; byte-identical `LICENSE` + `README.md`; wiring into `[workspace.dependencies]`, `scripts/set-version.sh`, `build-rust` leaf `cargo package --no-verify`, and a crates.io publish tier before `publish-rust-t5-engine`. | **High if missed pre-tag (immutable partial-publish hazard).** |
| **`fathomdb-vector-proto` & `scripts/sbom-survey/tiers.toml`** | `tiers.toml` maps all `src/rust/crates/` to `tier = "shipped"` (overriding only `fathomdb-tc5-benchmark/Cargo.toml` to `eval-only`). Keeping `fathomdb-vector-proto` (`publish = false`, depends on `sqlite-vec`) under `src/rust/crates/` without retiring it or adding an `eval-only` rule will misclassify it as shipped in SBOM surveys. | **Medium.** |
| **`sqlite-vec` removal vs. `< 41` migration tension (`H2`)** | `dev/plans/0.8.36/scope.md` (`R36-05`) calls for removing `sqlite-vec` from shipped binaries/wheels, while `phase2-path-a-plan.md` (`H2` Option A) retains `sqlite-vec` for `< 41` offline migration because SQLite cannot `SELECT`/`DELETE`/`DROP` `vec0` (`vector_default`) inside `fathomdb migrate` without registering the `vec0` extension. Under `H2=A`, gating `sqlite-vec = "=0.1.9"` behind a `legacy-vec0-migrate` feature enabled only by `fathomdb-cli` (and schema/migration tests) removes the C extension (`sqlite-vec` + `cc`) from default `fathomdb-engine`, `fathomdb-py`, `fathomdb-napi`, `fathomdb-mcp`, and `fathomdb-inspector` builds; under `H2=B`, `sqlite-vec` drops to `dev-dependencies` only and `< 41` cutover uses `logical-export/v2`. | **High (spec contradiction until `H2` is ruled).** |

## Proposals for Slice 9 Triage

- **S1-P1 — Resolve `sqlite-vec` feature/removal boundary (`H2` alignment):**
  `fathomdb-engine`, `fathomdb-inspector`, and `fathomdb-schema` (`dev-dependencies`) pin `sqlite-vec = "=0.1.9"`; in-place `40 -> 41` migration of `vector_default` requires the `vec0` module loaded. Feature-gate `legacy-vec0-migrate` on `fathomdb-engine` for `fathomdb-cli` only under `H2=A`, or move to `dev-dependencies` only under `H2=B`.
  **Understood:** H | **Risk:** H | **Effort:** S | **Recommendation:** `include` (Phase 2 Slice 40, gated on HITL `H2`).
- **S1-P2 — Complete `fathomdb-vector-simd` publish plumbing & `tiers.toml` hygiene:**
  Wire `fathomdb-vector-simd` (`LICENSE`, `README.md`, `[workspace.dependencies]`, `set-version.sh`, `release.yml` pre-`t5-engine` tier, pre-tag `0.0.0-reserve` + OIDC bind) and retire/classify `fathomdb-vector-proto` out of shipped `tiers.toml`.
  **Understood:** H | **Risk:** H | **Effort:** M | **Recommendation:** `include` (Phase 2 Slices 30 & 70).
- **S1-P3 — Isolate eval-only `surrealdb` audit in `security-audit.yml` & refresh yanked `pin-project-lite`:**
  Move `experiments/comp_drivers/surrealdb/Cargo.lock` audit to an advisory `continue-on-error: true` job mirroring `pip-audit-experiments`, and run `cargo update -p pin-project-lite` in `experiments/sdk_drivers/rust`.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include` (Phase 1 Slice 10).
- **S1-P4 — Align `fathomdb-mcp` `sha2` from `"0.10"` to `"0.11"`:**
  Update `fathomdb-mcp/Cargo.toml` (sole workspace crate on `sha2 = "0.10"`) to `"0.11"`.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include` (Phase 1 Slice 10).
- **S1-P5 — Close secondary `security-audit.yml` coverage gaps:**
  Add `dev/tools/module-boundary-gate/Cargo.lock`, `dev/tools/mermaid/package-lock.json`, and `src/python-{cli,mcp}/pyproject.toml` to `security-audit.yml`.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include` (Phase 1 Slice 10).
- **S1-P6 — Defer MSRV `1.95.0 -> 1.100.0`, `ort` `TC-9` bump, and `deny.toml` `unknown-git` tightening:**
  Keep toolchain/LLVM and eval-only `ort` upgrades out of `0.8.36` Phase 2 Schema `40 -> 41` and SIMD qualification.
  **Understood:** H | **Risk:** M | **Effort:** L | **Recommendation:** `postpone`.
- **S1-P7 — Reject CUDA `12.6` floor or Slice 60 `cudarc`/`candle` fork churn in `0.8.36`:**
  Hold current `ADR-0.8.28` floor and `cudarc`/`candle` fork pins since Path A SIMD is CPU-only.
  **Understood:** H | **Risk:** H | **Effort:** L | **Recommendation:** `reject`.
