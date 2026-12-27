---
title: "FathomDB 0.8.39 — Slice 80 Status (QUALIFICATION-DOCS-AND-PREPUBLISH)"
status: PUBLISHED_COMPLETE
slice: 80
release: 0.8.39
branch: dev/0.8.39
qualified_candidate_sha: a60319c795e1987fa8bf50b0d9e92d35e3d0690a
tag_commit: 15f0e9fddfdfa6f36e2a64ac5530cee1f652f847
date: 2026-12-26
---

# Slice 80 Status — `QUALIFICATION-DOCS-AND-PREPUBLISH`

## Summary

- **Branch / Worktree:** `dev/0.8.39` & `release/0.8.39` (`/mnt/data/worktrees/fathomdb-0.8.39`, executed via isolated `/mnt/data/worktrees/fathomdb-0.8.39-s80`)
- **Qualified Candidate SHA:** `a60319c795e1987fa8bf50b0d9e92d35e3d0690a` (`a60319c79`)
- **Commit Stack (`slice/0.8.39-s80`, merged `--no-ff` onto `dev/0.8.39` and pushed to `release/0.8.39`):**
  1. `56fe3c70a` — `chore(release): bump Axis W to 0.8.39 and sync public docs, release notes, and version pins` (`Wave A`, 69 files, `22/22` doc/pin/truth/MkDocs validators exit `0`).
  2. `3b491353a` & `989bf6702` — `FIX-1` & `FIX-2` after tiered adversarial review (`1× pro` + `1× flash`, double `APPROVE`, `0 P1`, `0 P2`, `0 Nit`).
  3. `fdc57b883` — `docs(0.8.39): reconcile STATUS-0.8.39.md hand-written ladder rows with release-state-0.8.39.json`.
  4. `50ebc2f1f` & `96751c878` — `fix(slice-80): fix Both-direction keyset SQL plan and align pre-0.8.39 CI/test harnesses` + `FIX-1` (`CROSS JOIN ... INDEXED BY` SQLite `3.54.1` exact index seeks across all 24 pre/post-`ANALYZE` × depth × direction × cursor combinations, cutting `graph_neighbors_direct_2600` from `>360s` timeout to `3.61s` on 2 cores, plus strict `m_wire` catalog/schema validation; tiered `1× pro` + `1× flash` review **double `APPROVE`**, `0 P1`, `0 P2`).
- **State:** `PUBLISHED_COMPLETE` (`v0.8.39`, `2026-12-26`, tag commit `15f0e9fddfdfa6f36e2a64ac5530cee1f652f847`, tag object `bedfad1e192d656800b559761b23798e519ce91b`; `release.yml` run `51884856121` `60/60` green on first attempt, Jetson Orin Tegra Pages run `52112056465` `7/7` green on first attempt, `5/5` local live multi-registry consumer smokes PASS; ledger `seq-458`, `seq-459`).
- **Publication Receipts:** Authorized (`seq-458`) and live-verified across `crates.io` (`T1`–`T7`, all 10 crates), PyPI (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), npm (`latest = 0.8.39` + 5 platform packages), GitHub Release `v0.8.39` (published `2026-12-26T03:15:55Z`, `37` assets including 5-target prebuilt `fathomdb` CLI archives + `.sha256` checksums, `fathomdb-inspector`, wheels, and MCP binaries), RTX 3090 CUDA build (`build-cuda-linux-x64-gnu`), `10/10` built-in post-publish smokes, `5/5` local live consumer smokes (`smoke-pypi-wheel.sh`, `smoke-pypi-mcp.sh`, `smoke-npm-package.sh`, `smoke-crates-sdk.sh`, `smoke-gh-release-cli.sh`), and Jetson Tegra Pages (`fathomdb-0.8.39+tegra-cp310-abi3-linux_aarch64.whl` SHA-256 `fe2f49a12173c55f4e1a5ca9636f144e9ab6787349c5e55a1ba742b9d957d197`, `fathomdb-linux-arm64-gnu-tegra-0.8.39.tgz` SHA-256 `8790b128c79ada0dc01c986cbfe0cc26e81fd7d51850c84900cf3af62074cade`, `25` retained+added artifacts verified live HTTP 200 and smoked on Jetson Orin).
- **Pre-Publish Hold & Guardrails Verified:**
  - `SCHEMA_VERSION = 41` unchanged; Axis W `0.8.39`; Axis E `fathomdb-embedder-api` unchanged at `0.8.0`; `fathomdb-inspector` version unchanged at `0.3.0` (updated in place for `0.8.39` parity).
  - `scripts/governed-surface-pin.json` intact (`66` live canonical ops / `110` allowlist / `5` core / `5` recovery_denylist / `2` runtime_controls / `50` shared error classes / `78` facade types / `23` CLI doctor verbs / `7`/`9` MCP tools).
  - `publication_authorized: false`, `pages_publication_authorized: false`, `published` omitted, `"newest published release: 0.8.38"`, `dev/platform-capabilities.json` untouched at `0.8.38`, `origin/main` untouched at `f5edfd54879199138d5c419c513d983e0263022e`, **no `v0.8.39` tag pushed**, **no Docs Pages deployment**.
  - `$0.00` paid API spend across Slices `10`–`80` (`GEMINI_API_KEY` / `GOOGLE_API_KEY` / `OPENAI_API_KEY` unset); `ADR #115` Candle CPU batch pacing documented truthfully as fail-closed opt-in (`enabled = false`, `PART A: DEFERRED`, `1H-3` unparked).

---

## 1. Clean-Tree Local, Release Dry-Run & RTX 3090 Qualification Matrix (`PASS`)

| Gate / Step | Exact Command / Candidate | Exit | Observed Result & Notes |
| --- | --- | ---: | --- |
| Axis W & version pins | `bash scripts/set-version.sh --check-files` + `python3 scripts/release/check-version-pins.py --version 0.8.39 --expected-published 0.8.38` | `0` | `Axis W = 0.8.39; Axis E = 0.8.0`; `70 file(s) clean for target=0.8.39 (expected_published=0.8.38)`. |
| Public doc truth & MkDocs | `python3 scripts/check-public-doc-truth.py`, `check-release-contract-truth.py`, `generate-public-docs.py --check`, `agent-lint-md.sh`, `agent-lint-docs.sh`, `mkdocs build --strict` | `0` | `documentation target 0.8.39; newest published receipt 0.8.38`; `mkdocs build --strict` (`0.78s`). |
| Local release dry-run (Steps 1–5) | `bash scripts/release/local-dry-run.sh` on `96751c878` (tree-identical to `a60319c79`) | `0` | **GREEN:** Step 1 `verify-release-gates.sh` (`axis-W=0.8.39`); Step 2 `verify-embedder-api-no-drift.sh` (`matches published @0.8.0`); Step 3 `cargo build --release --workspace` (`38.79s`); Step 4 `cargo package --no-verify` (`4/4` leaves); Step 5 `cargo publish --dry-run --no-verify` (`4/4` leaves). |
| Checkout-owned native provisioning | `bash scripts/setup-python-owned.sh --build` + `src/ts`: `npm run build:native:debug && npm run build:native && npm run build` on `a60319c79` | `0` | Owned `.venv` `fathomdb==0.8.39` wheel (`26s`) + TS N-API debug/release (`59s`); `git status --short` empty. |
| Full workspace gate (`agent-verify.sh`) | `./scripts/agent-verify.sh` on clean `a60319c79` (`39m51s`) | `0` | **GREEN:** `agent-lint` PASS (1 skip: `lint-rust-tegra-pool` on `x86_64`); `agent-typecheck` PASS; `agent-security` PASS (`0 violation(s), 0 blocker(s), 1 downgrade(s)`: `AC-036` PASS sandboxed, `AC-037` environmental userns downgrade / offline catch PASS, `AC-050a/c` PASS `47` removals); **`agent-test.sh`: `68/70` suites passed (`0` failed, `2` skipped, `0` excluded)**. |
| `--release` `perf_gates` (`AGENT_LONG=1`) | `AGENT_LONG=1 cargo test --release --locked -p fathomdb-engine --features test-hooks --test perf_gates -- --nocapture --test-threads=1` (`371s`) | `0` | **`17 passed; 0 failed; 7 ignored`:** `ac_012` (`n=100k p50=2ms p99=5ms`), `ac_013` (`n=10k p50=54ms <= 80ms p99=61ms`), `ac_018` (`drain=77ms <= 2000ms`), `ac_019` (`stress_p99=131ms <= 609ms`), `ac_081` (`seq=255.35ms <= 500ms`, `conc=40.86ms <= 100ms`, `ratio=6.25x`). |
| 2-core constrained concurrency | `bash scripts/check-low-core-concurrency.sh --iterations 3 --require-taskset` (`1078s` pre-fix) + post-fix `slice50_graph_pagination` (`16.27s`, `20/20`) | `0` | **`3 iteration(s), 11 target(s), cpus=0,1` PASS (`0` flakes)**; post-fix `graph_neighbors_direct_2600` (`Outgoing`/`Incoming`/`Both`) completes in `3.61s` on `cpus=0,1`. |
| Live RTX 3090 GPU0 (`CUDA 12.6`) | 5-command `embed-cuda,rerank-cuda` suite under `flock /tmp/fathomdb-gpu.lock` (`GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`, `nvcc 12.6.68`, `244s`) | `0` | **`55 passed; 0 failed; 2 ignored`:** `slice31_cuda_library_major` (`6/6`), `ce_windows` (`7/7`), `slice31_cuda_pool_x86` (`1/1`), `slice45_gpu_backup_compact` (`1/1`), `rerank::tests` (`30/30`), `slice40_catalog_and_f3_predicates` (`10/10`). |
| `fathomdb-inspector` local checks | Default Rust (`120/120`), `cached-cpu` Rust (`123/123`), Python tooling (`25/25`), Node unit (`13/13`), Playwright `parity-0839.mjs` (`1/1` default; `cached-cpu` browser test requires fixture dir) | `0` | All executed suites PASS (hosted CI `inspector-browser-smoke` also PASS on `a60319c79`). |
| Crates.io Tegra pool resolution | `bash scripts/check-tegra-pool-registry-build.sh --resolve-only` | `0` | **PASS:** resolved `cudarc-fathomdb 0.21.0` and `candle-{core,nn,transformers,kernels}-fathomdb 0.13.0` from `crates.io` with zero `[patch]` overrides. |

**Accounted Local Skips (`agent-verify.sh` `2 / 70`):**

- `test-surrealdb-competitive-driver` — optional external SurrealDB competitor runtime not installed on host.
- `test-slice45-fuse-enospc-hardlink` — requires root/FUSE `ENOSPC` harness (exercised and **PASSED** in hosted CI `verify-heavy-slices`).

---

## 2. Hosted 5-Platform CI, Security Audit & Trusted Publisher Preflight (`PASS`)

- **Hosted 5-Platform `ci.yml` (`release/0.8.39` @ `a60319c795e1987fa8bf50b0d9e92d35e3d0690a`):** [Run `51753178660`](https://github.com/fathomadb/fathomdb/actions/runs/51753178660) — **`success` (`28/28` executed jobs GREEN; `markdownlint` canonically skipped on non-PR `workflow_dispatch`)**, including:
  - All 5 native platform runtime validations (`linux-x64-gnu`, `linux-arm64-gnu`, `darwin-x64`, `darwin-arm64`, `win32-x64-msvc`) + `collect-native-artifact-receipts`
  - `verify-ts (24.19.0)` & `verify-ts (26.13.1)` (Node `24 LTS + 26 LTS` lock proven!)
  - `verify-python`, `verify-rust-shard (1–4)`, `verify-rust-build`, `verify-rust-doctests`, `verify-fast`, `verify-heavy-slices` (incl. FUSE), `windows-wal-attribution` (incl. `0.8.22` baseline + `0.8.39` candidate), `inspector-browser-smoke`, `default-embedder-tests`, `rust-workspace-race-report`, `security` (authoritative `AC-037`), `docs`, `governance-tree`, `governance-history`, and `verify`.
- **Hosted `security-audit.yml` (`release/0.8.39` @ `a60319c795e1987fa8bf50b0d9e92d35e3d0690a`, strict `workflow_dispatch`):** [Run `51753200857`](https://github.com/fathomadb/fathomdb/actions/runs/51753200857) — **`success`:**
  - `Rust cargo-deny & cargo-audit`: **PASS** (all 7 deferred `0.8.38` advisories eliminated!)
  - `Python pip-audit (shipped manifests)`: **PASS**
  - `npm audit (root & src/ts)`: **PASS**
  - `npm audit (non-shipped dev/tools/mermaid)`: **PASS**
  - *(Informational `continue-on-error: true` eval-only competitor jobs `Python pip-audit (eval-only experiments/ manifest)` and `Rust cargo-audit (eval-only competitor drivers)` remain non-shipped.)*
- **Trusted Publisher & Infrastructure Preflight:**
  - **Zero new crates, PyPI wheels, or npm packages** introduced in `0.8.39` (prebuilt 5-target `fathomdb` CLI tarballs/zips attach to GitHub Releases only). Existing OIDC / Trusted Publisher bindings remain valid for all published packages (`crates.io` `T1`–`T7`, PyPI `fathomdb`/`fathomdb-cli`/`fathomdb-mcp`, npm `fathomdb` + 5 platform packages).
  - **GitHub Environments verified intact:** `cuda-unmerged-preflight`, `github-pages`, `pypi`.
  - **Runners verified intact:** Repo runner `jetson-fathomdb` (`id: 22`, `status: online`, `busy: false`, `version: 2.338.2`, labels `self-hosted, Linux, ARM64, jetson, aarch64`); org runner group `3` (`fathomdb-gpu-release`, `selected_workflows` currently through `v0.8.38` — ready for `scripts/release/configure-tag-cuda-route.sh` post-authorization).
  - **CodeQL:** GitHub Default Setup (`main` push/PR only) — gated on post-authorization merge to `main` before pushing `v0.8.39` tag.

---

## 3. Explicit `UNAVAILABLE / NOT RUN` Items (Pre-Publish Transparency)

- **Local Windows 11 VM (`gh-runner-wonl-win11`):** Verified `shut off` via `virsh list --all` (not booted locally; full Windows x64 runtime validation and `windows-wal-attribution` **PASSED** on hosted `windows-latest` in Run `51753178660`).
- **Direct Jetson Orin SSH (`10.83.10.13`):** `ubuntu@10.83.10.13` returned `Permission denied` (runner `jetson-fathomdb` verified `online` / `busy: false` via GitHub API; Spike `3b` passed `4/4` on live Jetson Orin for Node `24`/`26` generic + Tegra CUDA; live `0.8.39` Tegra workflow `jetson-tegra-cuda-evidence.yml` remains held until post-tag publication authorization).
- **Local `src/inspector/tools/local-ci.sh` installed-browser stage:** `UNAVAILABLE` inside sandbox (`Xvfb` `/tmp/.X11-unix` bind + unset `INSPECTOR_FIXTURE_DIR`); hosted `inspector-browser-smoke` **PASSED** in Run `51753178660` and local `parity-0839.mjs` + all `243` Rust tests **PASSED**.
- **Publication closeout:** `v0.8.39` tag, `main` integration, `release.yml` (`51884856121`, `60/60` green), and `jetson-tegra-cuda-evidence.yml` (`52112056465`, `7/7` green) are **PUBLISHED_COMPLETE** (`seq-458`, `seq-459`); post-publish truth sync recorded on `postpub/0.8.39`.
