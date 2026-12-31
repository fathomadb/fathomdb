---
title: FathomDB 0.8.39 Slice 52 Plan — Node 24/26 LTS Window, npm Pin Unification, and 5-Target Prebuilt CLI Binaries
status: DRAFT
slice: 52
short_name: NODE-LTS-AND-PREBUILT-CLI
target_release: 0.8.39
adrs:
  - ADR-0.8.39-node-lts-window-and-cli-release-binaries (#114)
ledger_authority: seq-456
revision: FIX-1
date: 2026-12-23
---

# Slice 52 Plan — `NODE-LTS-AND-PREBUILT-CLI` (`ADR #114`)

> **Status:** `DRAFT (FIX-1)` (planning-only artifact; zero source, test, script, workflow, lockfile, or release-state edits made). Reconciled against independent `TIER_DEEP` adversarial review findings (`5 P1`, `6 P2`, `6 Nit`), with every cited anchor verified against `dev/0.8.39` `HEAD` (`1de0d45ec`). Re-verify line anchors after Slice `50` lands and pass independent `TIER_DEEP` re-review before starting TDD RED.

---

## 1. Slice Goals, Non-Goals & Ground-Truth Findings

### 1.1 Goals

1. **Two-version Node LTS support window (`>=24 <25 || >=26 <27`):** Update `src/ts/package.json:6` (and `src/ts/package-lock.json:12`) from `">=25 <27"` to **`">=24 <25 || >=26 <27"`**, retiring EOL odd-numbered **Node `25`** (`25.9.0`) and excluding **Node `22`** (`EBADENGINE` / `--engine-strict` refusal), backed by Spike `3b` (`4/4 PASS` on live Jetson Orin `10.83.10.13`, [`spike-3b-jetson-node-lts.md`](../research/spike-3b-jetson-node-lts.md)).
2. **Eliminate every active `25.9.0` / `>=25` / `node:25*` pin and test both Node `24 LTS` and Node `26 LTS` in CI:** Migrate every workflow, container contract, test fixture, and active tool/experiment script from `25.9.0` / `node:25*` to the locked Node `26 LTS` patch pin (`26.13.1` / `node:26*`), and convert `ci.yml` `verify-ts` to a 2-row Node matrix covering **both** `24.19.0` (Node `24 LTS`) and `26.13.1` (Node `26 LTS`) with `fail-fast: false` and non-colliding spill-log artifact names.
3. **Reconcile the 3-way `npm` pin skew (`11.21.0` / `11.20.0` / `11.12.1`) to one authoritative pin (`npm@11.21.0`):** Align root `package.json`, `src/ts/package.json`, `scripts/release/cuda-artifact-contract.sh`, `scripts/check-cuda-release-contract.py`, `scripts/release/promote-npm-latest.py`, `scripts/check-release-contract-truth.py`, `.github/workflows/release.yml`, `.github/workflows/promote-npm-release.yml`, `.github/workflows/jetson-tegra-cuda-evidence.yml` (both `tegra-cuda-evidence` and `post-publish-smoke-jetson`), and `scripts/release/Dockerfile.napi-manylinux`.
4. **Ship 5-target prebuilt `fathomdb` CLI binaries + SHA-256 checksums on GitHub Releases (`PR-10` / `ADR #114` §3):** Add a dedicated `build-cli-release` job to `.github/workflows/release.yml` (compiled with `--locked --release -p fathomdb-cli --bin fathomdb --features default-embedder`, inside digest-pinned `manylinux_2_28` containers on both Linux targets for glibc `2.28` parity), plus reusable packaging/smoke scripts (`scripts/release/package-cli-binary.sh` and `scripts/release/smoke/smoke-gh-release-cli.sh`) and a zero-network compile-time `default_embedder_compiled` boolean on `fathomdb doctor platform --json`, wired into `all-builds-passed`, `github-release`, and `promote-npm-release.yml`.
5. **Preserve unaffected channels and publication hold:** Keep `src/python-cli/` and `build-python-cli` flags unchanged, keep all npm package naming rules (`#40`, `#88`, `#42`, `#61`) and `ADR-0.8.28` CUDA `12.6` floor unchanged, and maintain the `0.8.38` publication hold (`check-public-doc-truth.py` exit `0`, zero premature `0.8.39` public claims).

### 1.2 Explicit Non-Goals

- **No `src/python-cli/` or `build-python-cli` build-flag change:** The PyPI lockstep wheel stays built via `maturin build --release --out dist --locked` (without `default-embedder`, preserving CPU parity with `cargo install fathomdb-cli` and existing wheel size). Its binary simply reports `default_embedder_compiled: false` on the additive `fathomdb.doctor.platform.v1` JSON field.
- **No `src/ts/npm/*/` or `src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` `engines` addition:** All six platform packages carry zero `engines.node` field (verified directly); root `src/ts/package.json` remains the sole authority.
- **No new package registries:** Existing crates.io (`fathomdb-cli`), PyPI (`fathomdb-cli`), and GitHub Release binary attachments remain the exact 3 CLI channels (`ADR #114` §3.1).
- **No CUDA `13.0` dual-artifact lanes:** `ADR-0.8.28` CUDA `12.6` floor stays unchanged (`seq-445` `3c`).
- **No `0.8.39` publication-banner flips in `docs/` / `README.md` / `src/ts/README.md`:** Slice `60` owns flipping `public_docs_target_release` to `0.8.39` and updating published-matrix documentation. Note: **`docs/install/cli.md` does not exist** in the repository (only `docs/install/{python,rust,typescript}.md` and `docs/reference/cli.md` exist).
- **No paid API spend (`$0.00`)** and **no schema/DDL/governed-op changes** (`SCHEMA_VERSION = 41`).

### 1.3 Ground-Truth Reconciliation & Pre-RED Prerequisites

1. **Workflow filename correction:** There is **no** `.github/workflows/tegra-release.yml` in the repository. The Tegra release producer workflow is `.github/workflows/jetson-tegra-cuda-evidence.yml` (verified across `.github/workflows/`).
2. **CLI feature mismatch between `build-python-cli` and `ADR #114` §3:**
   - `build-python-cli` (`.github/workflows/release.yml:555`) runs `maturin` with `args: --release --out dist --locked` (**no** `default-embedder`), matching `cargo install fathomdb-cli`.
   - `ADR #114` §3 (`dev/adr/ADR-0.8.39-node-lts-window-and-cli-release-binaries.md:48`) specifies **`--features default-embedder`** (matching `ADR-0.8.32 #99`).
   - Therefore Slice `52` **must not** repackage the `build-python-cli` wheel binary; it adds a dedicated `build-cli-release` job building `--locked --release -p fathomdb-cli --bin fathomdb --features default-embedder --target <triple>`.
3. **Locked archive naming (no `v` prefix):**
   - **Locked convention:** **`fathomdb-<ver>-<target>.{tar.gz,zip}`** + **`fathomdb-<ver>-<target>.{tar.gz,zip}.sha256`**, matching every existing release artifact in the repository:
     - `scripts/release/seal-cuda-cli-archive.sh:22`: `fathomdb-$version-x86_64-unknown-linux-gnu`
     - `.github/workflows/release.yml:708,718,723` (`build-python-mcp`): `fathomdb-mcp-{version}-{target}.{tar.gz,zip}` + `.sha256`
     - `.github/workflows/release.yml:1164-1169` (`build-inspector`): `fathomdb-inspector-${VERSION}-linux-x86_64.tar.gz` + `.sha256`
     - `dev/adr/ADR-0.8.32-mcp-read-write-and-distribution.md:78`: `fathomdb-mcp-<version>-<target>.{tar.gz,zip}` + `.sha256`
4. **Zero-network compile-time `default-embedder` witness (`P1-2`):**
   - Verified directly: `src/rust/crates/fathomdb-embedder/src/loader.rs:479-481` (`load_pinned_default_embedder`) **never reads `HF_HUB_OFFLINE`**, so invoking `fathomdb doctor warm-cache --json` in CI would download ~135 MB from HuggingFace!
   - Also verified: `ADR-0.6.0-tier1-ci-platforms.md:65-66` wrote historical `fathomdb open tmp; fathomdb close` prose, which do not exist in `fathomdb-cli` (`docs/reference/cli.md:3-4`).
   - **Solution:** Add a single compile-time boolean field **`default_embedder_compiled: cfg!(feature = "default-embedder")`** to `DoctorPlatformJson` (`src/rust/crates/fathomdb-cli/src/cli/doctor_gpu.rs:256-274`). Note: `snake_case` `default_embedder_compiled` is used (not `camelCase` `defaultEmbedderCompiled`) to match `DoctorPlatformJson`'s existing fields (`schema_version`, `platform_class`, `tegra_family`, `sbsa_capable`, `l4t_release`, `reason`) and `docs/reference/cli.md:34` ("Field names: serde `snake_case`."). This keeps `smoke-gh-release-cli.sh` 100% offline with zero OS cache-dir assumptions across Linux, macOS, and Windows.
5. **Pre-RED network-fetched pins & local `~/.nvm` facts (never fabricate digests):**
   - **Local `~/.nvm/versions/node/` contents (6 versions):** `v18.20.8`, `v22.22.2`, `v24.19.0`, `v25.9.0`, `v26.8.2`, `v26.13.0`. Upstream `v24.19.0` bundles **`npm 11.17.0`** (this host's `~/.nvm/versions/node/v24.19.0` reports `12.0.2` due to a local global npm upgrade); upstream `v26.13.1` / `v26.13.0` bundles **`npm 11.20.0`**; `v25.9.0` on this host reports `11.19.0`.
   - **Jetson Orin Spike `3b` host:** Pre-installed `v24.15.0` (locally upgraded `npm 12.2.0`) and `v26.10.0`. Before editing CI, confirm `24.19.0` and `26.13.1` are downloadable from `nodejs.org` / GitHub `setup-node` toolcache, and confirm whether `jetson-fathomdb` can fetch `26.13.1` via `actions/setup-node` (or needs it pre-staged in runner toolcache / `~/.nvm`).
   - **Mandatory `npm@11.21.0` `engines.node` check:** Run `npm view npm@11.21.0 engines` before locking `11.21.0` to verify it supports both Node `24.19.0` and Node `26.13.1`.
   - **ARM64 Node tarball SHA-256 (`napi-artifact-contract.sh:21`, `Dockerfile.napi-manylinux:12`):** Fetch the real digest for `node-v26.13.1-linux-arm64.tar.xz` from `https://nodejs.org/dist/v26.13.1/SHASUMS256.txt`.
   - **ARM64 driverless Node Docker digest (`cuda-artifact-contract.sh:159`):** Fetch the real `linux/arm64` manifest digest for `node:26.13.1-trixie-slim` via `docker buildx imagetools inspect` or the Docker Hub manifest API.
   - **Verify `node:26-trixie-slim` glibc floor:** Debian Trixie provides glibc `2.41 >= 2.39` (satisfies the `cuda-napi-host` `2.39` floor checked by `scripts/check-cuda-release-contract.py:807`). Confirm via container `ldd --version` during Slice `52` execution if image base changes.
   - **Audit `src/ts/src/` + post-Slice-`30` `Symbol.asyncDispose` on Node `24 LTS`:** At `HEAD`, `src/ts/src/` and `src/ts/scripts/` only import `node:child_process`, `node:fs`, `node:module`, `node:os`, `node:path`, and `node:url`. Re-audit and run `tsc` + `node --test` under both `24.19.0` and `26.13.x` after Slice `50` lands (`@types/node` `^26.1.0` stays unchanged unless a Node-24 runtime incompatibility appears).
6. **Hardcoded workflow counters & negative fixtures impacted by Slice `52`:**
   - `scripts/tests/test_actionlint_fixture.sh:264,268-276,307,359`: `EXPECTED_CI_SETUP_NODE_COUNT=8`, `EXPECTED_RELEASE_SETUP_NODE_COUNT=15`, `EXPECTED_SETUP_NODE_TOTAL=23`, plus comment `:264` ("The publisher still chooses Node's bundled npm") and PASS message `:307`, and wrong-order re-entry control `:359`!
   - `scripts/tests/test_release_workflow_scope.sh:314,322`: `upload-artifact-retry` count **`17` -> `18`** and failure message `"all 17 release uploads..."` -> `"all 18 release uploads..."`.
   - `scripts/tests/test_runtime_release_alignment.sh:38-41`: `[ "$(grep -c 'NPM_BIN: "npm"' "$release" || true)" -eq 6 ]` stays `6`; update message/comment on `:39,41` from `"Node-bundled npm"` to `"pinned npm@11.21.0"`.
   - `scripts/tests/test_ci_proportional_routing.py:869,884-885`: `"verify-ts": 1 -> 2` (verify `wave1_count <= 16` and `peak_overlap <= 22` still pass; `verify-ts` is a wave-2 job depending on `build-linux-test-artifacts`).
   - `scripts/tests/test_npm_promotion.py:207`: `{"TEST_NPM_VERSION": "11.20.0"}` is a **negative mismatch fixture** proving `promote-npm-latest.py:131` rejects non-`11.21.0` npm — **keep it as `"11.20.0"`!**
   - Benign `npm` skew note (`P2-2`): Non-publish build/preflight jobs (`release.yml:401,794,1203`, `aarch64-release-preflight.yml:44`) run `npm ci` with Node `26.13.1`'s bundled `npm 11.20.0` against `packageManager: "npm@11.21.0"` — this is benign (`npm ci` ignores `packageManager` unless Corepack is enabled, and only publishing/promotion/Tegra contract-asserting jobs require exact `11.21.0`). Record this explicitly so reviewers do not mistake non-publish `npm ci` jobs for drift.

---

## 2. Exhaustive Node & `npm` Pin Inventory (`HEAD` `1de0d45ec`)

### 2.1 Locked Target Versions

| Authority | Before | Target (Slice `52`) | Notes |
| --- | --- | --- | --- |
| `src/ts/package.json` `engines.node` | `">=25 <27"` | **`">=24 <25 \|\| >=26 <27"`** | Excludes Node `22`, retires Node `25`, allows `24 LTS` + `26 LTS` |
| Primary Node LTS pin (`.nvmrc`, CI, release, Tegra, preflight, containers, `surface_comparator.py`) | `26.13.1` (CI/dev) / `25.9.0` (release/Tegra/containers) | **`26.13.1`** | Zero active `25.9.0` pins remain |
| Secondary Node LTS matrix pin (`ci.yml` `verify-ts`) | none | **`24.19.0`** | Paired with `26.13.1` in `verify-ts` matrix (`fail-fast: false`); verify `24.19.0` availability pre-RED |
| Unified `npm` pin (`packageManager`, `promote-npm-latest.py`, `cuda-artifact-contract.sh`, publish/promote/Tegra jobs, `Dockerfile.napi-manylinux`) | `11.20.0` / `11.21.0` / `11.12.1` | **`11.21.0`** | Required by `promote-npm-latest.py:15,131` (OIDC `dist-tag`) and `smoke-tegra-node-package.sh:138-139`; installed explicitly via `npm install --global npm@11.21.0` where Node-bundled npm differs |

### 2.2 Complete File-and-Line Inventory

#### A. GitHub Workflows (`.github/workflows/`)

| File | Lines | Current Content | Planned Change |
| --- | --- | --- | --- |
| `.github/workflows/ci.yml` | `331`, `716`, `874`, `1316`, `1643`, `2140`, `2428` | `node-version: "26.13.1"` (7 jobs: `verify-fast`, `build-linux-test-artifacts`, `verify-python`, `inspector-browser-smoke`, `default-embedder-tests`, `native-artifact-runtime-validation`, `markdownlint`) | **Keep `"26.13.1"`** (primary LTS) |
| `.github/workflows/ci.yml` | `957-996`, `1069` (`verify-ts`) | Single `ubuntu-latest` job, `node-version: "26.13.1"`, spill artifact `fathomdb-agent-spill-logs-ts-${{ github.run_id }}-${{ github.run_attempt }}` | Convert to `strategy.fail-fast: false`, `matrix.node: ["24.19.0", "26.13.1"]`, `node-version: "${{ matrix.node }}"`; keep `cache: npm` + `cache-dependency-path: src/ts/package-lock.json`; change `:1069` artifact name to **`fathomdb-agent-spill-logs-ts-${{ matrix.node }}-${{ github.run_id }}-${{ github.run_attempt }}`** (prevents matrix upload collision; keeps `:1063` directory `fathomdb-agent-spill-logs-ts` matching `test_ci_verify_observability.sh:94`) |
| `.github/workflows/ci.yml` | `2247-2250` | `docker run ... -e NAPI_NODE_VERSION ... grep -F "v$NAPI_NODE_VERSION"` | Unchanged line; picks up `NAPI_NODE_VERSION='26.13.1'` from `napi-artifact-contract.sh` |
| `.github/workflows/ci.yml` | `2370` | `--node '26.13.1'` | **Keep `'26.13.1'`** (primary LTS) |
| `.github/workflows/security-audit.yml` | `80`, `96` | `node-version: "26.13.1"` (`npm-audit`, `npm-audit-dev-tools`) | **Keep `"26.13.1"`** |
| `.github/workflows/release.yml` | `401`, `794`, `1203`, `1645`, `1690`, `1728`, `1758`, `1788`, `1832`, `1915`, `1944`, `1970`, `1990`, `2010`, `2068` | `node-version: "25.9.0"` (all **15** `setup-node` steps) | Change all 15 to **`node-version: "26.13.1"`** |
| `.github/workflows/release.yml` | `1657` | Comment: `# 25.9.0 toolchain supplies npm 11.12.1 for the publisher.` | Update comment to document Node `26.13.1` + explicit `npm@11.21.0` |
| `.github/workflows/release.yml` | `1646`, `1691`, `1729`, `1759`, `1789`, `1833` (`publish-npm-platform-*` ×5 + `publish-npm`) | Uses bundled `npm` | Add `npm install --global npm@11.21.0` step before `npm-publish-if-new.sh` (keeping `NPM_BIN: "npm"`; verify Windows `windows-latest` `publish-npm-platform-win32-x64-msvc` updates toolcache `npm` cleanly and does not hit PATH shadowing) |
| `.github/workflows/release.yml` | `2071` (`promote-npm-latest`) | `run: npm install --global npm@11.21.0` | **Keep** (matches unified pin) |
| `.github/workflows/release.yml` | `401`, `794`, `1203` (non-publish `npm ci` jobs) | Uses bundled `npm 11.20.0` | Intentionally unchanged (benign skew; see §1.3 #6) |
| `.github/workflows/release.yml` | `824-841` (`build-napi` ARM64 manylinux) | Reads `NAPI_NODE_VERSION` from `napi-artifact-contract.sh` | Unchanged lines; picks up `26.13.1` + updated image |
| `.github/workflows/release.yml` | new job `build-cli-release` + `all-builds-passed` (`:1243-1261`) + `github-release` (`:2078-2122`) | Absent | Add 5-target `build-cli-release` job (§3) |
| `.github/workflows/promote-npm-release.yml` | `91`, `136` | `node-version: "25.9.0"` (2 `setup-node` steps) | Change both to **`node-version: "26.13.1"`** |
| `.github/workflows/promote-npm-release.yml` | `139` | `run: npm install --global npm@11.21.0` | **Keep** (matches unified pin) |
| `.github/workflows/promote-npm-release.yml` | `170-200` (`github-release`) | Downloads `mcp-*` (`!= '0.8.30' && != '0.8.31'`) | Add `pattern: cli-release-*` (`merge-multiple: true`, `path: dist`) guarded against all 9 historical releases: **`0.8.30`**, **`0.8.31`**, **`0.8.32`**, **`0.8.33`**, **`0.8.34`**, **`0.8.35`**, **`0.8.36`**, **`0.8.37`**, **`0.8.38`** (explicit `!=` conjuncts matching lines `171,179,187,195`; note `0.8.33` excluded defensively in case of version lookup) |
| `.github/workflows/jetson-tegra-cuda-evidence.yml` | `295-297` (`tegra-cuda-evidence`) | `node-version: "25.9.0"`, no global npm pin | Change to **`node-version: "26.13.1"`** AND add toolcache-local **`npm install --global npm@11.21.0`** step immediately after `:296` (before `:305-312` check) |
| `.github/workflows/jetson-tegra-cuda-evidence.yml` | `306-312` | Checks `v$CUDA_TEGRA_NAPI_NODE_VERSION` & `$CUDA_TEGRA_NAPI_NPM_VERSION` | Unchanged lines; enforces `v26.13.1` and `11.21.0` |
| `.github/workflows/jetson-tegra-cuda-evidence.yml` | `608-612` (`post-publish-smoke-jetson`) | `node-version: "25.9.0"`, no global npm pin | Change to **`node-version: "26.13.1"`** AND add toolcache-local **`npm install --global npm@11.21.0`** step immediately after `:611` (required so `smoke-tegra-node-package.sh:138-139` passes!) |
| `.github/workflows/aarch64-release-preflight.yml` | `44` | `node-version: "25.9.0"` | Change to **`node-version: "26.13.1"`** (non-publish `npm ci` job; benign `11.20.0` skew per §1.3 #6) |

*(Note: `.github/workflows/jetson-tegra-cuda-evidence.yml:480` `--node-version "$CANDIDATE_VERSION"` is the FathomDB package version, **not** a Node.js runtime pin — leave untouched.)*

#### B. Manifests, Lockfiles & Dotfiles

| File | Lines | Current Content | Planned Change |
| --- | --- | --- | --- |
| `.nvmrc` | `1` | `26.13.1` | **Keep `26.13.1`** |
| `package.json` | `3` | `"packageManager": "npm@11.20.0"` | **`"packageManager": "npm@11.21.0"`** |
| `src/ts/package.json` | `4` | `"packageManager": "npm@11.20.0"` | **`"packageManager": "npm@11.21.0"`** |
| `src/ts/package.json` | `6` | `"node": ">=25 <27"` | **`"node": ">=24 <25 \|\| >=26 <27"`** |
| `src/ts/package.json` | `36` | `"@types/node": "^26.1.0"` | **Keep** (verify zero Node-26-only runtime APIs compile/run on Node `24 LTS`) |
| `src/ts/package-lock.json` | `12` | `"node": ">=25 <27"` | **`"node": ">=24 <25 \|\| >=26 <27"`** (via `npm install --package-lock-only --ignore-scripts` in `src/ts`; assert zero transitive dependency churn) |
| `src/ts/npm/*/package.json` (5 files) | all | No `engines` field (verified) | **Untouched** |
| `src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` | all | No `engines` field (verified) | **Untouched** |
| `src/python-cli/pyproject.toml` | all | Lockstep `fathomdb-cli` wheel manifest | **Untouched** |

#### C. CLI Feature Witness (`src/rust/crates/fathomdb-cli/`)

| File | Lines | Current Content | Planned Change |
| --- | --- | --- | --- |
| `src/rust/crates/fathomdb-cli/src/cli/doctor_gpu.rs` | `255-274` | `DoctorPlatformJson` has 6 `snake_case` fields | Add `default_embedder_compiled: bool` populated from `cfg!(feature = "default-embedder")` (additive field on `fathomdb.doctor.platform.v1`) |
| `src/rust/crates/fathomdb-cli/src/lib.rs` | `592-633` | 8 exact-JSON assertions on `platform_diagnostic_output(&report, true)` | Update expected JSON strings to include `default_embedder_compiled` (using `cfg!(feature = "default-embedder")`) |
| `src/rust/crates/fathomdb-cli/tests/slice55_composed_recovery.rs` | `440` | Exact-JSON assertion on `doctor platform --json` | Update expected JSON object to include `"default_embedder_compiled": cfg!(feature = "default-embedder")` |
| `src/rust/crates/fathomdb-cli/tests/operator_cli.rs` | around `:119` | Checks `schema_version == "fathomdb.doctor.platform.v1"` | Add assertion checking `default_embedder_compiled` matches `cfg!(feature = "default-embedder")` |

#### D. Release Scripts, Dockerfiles & Contract Checkers (`scripts/`, `dev/tools/`)

| File | Lines | Current Content | Planned Change |
| --- | --- | --- | --- |
| `scripts/release/napi-artifact-contract.sh` | `20-21` | `NAPI_NODE_VERSION='25.9.0'`, `NAPI_NODE_LINUX_ARM64_SHA256='bf007bf...'` | **`NAPI_NODE_VERSION='26.13.1'`** + fetched real SHA-256 of `node-v26.13.1-linux-arm64.tar.xz` |
| `scripts/release/Dockerfile.napi-manylinux` | `11-12`, `38-40` | `ARG NODE_VERSION=25.9.0`, `ARG NODE_SHA256=bf007bf...`, `chmod -R a+rX "$CARGO_HOME" "$RUSTUP_HOME"` | **`ARG NODE_VERSION=26.13.1`** + matching fetched SHA-256; add `npm install --global npm@11.21.0`, `chmod -R a+rX /opt/fathomdb/node`, and `npm --version \| grep -Fx 11.21.0` in `RUN` layer (note: non-root `--user "$(id -u):$(id -g)"` runs require `/opt/fathomdb/node` to be world-readable/executable after global npm update!) |
| `scripts/release/Dockerfile.cli-manylinux-x86_64` | new | — | Minimal digest-pinned `manylinux_2_28_x86_64` Dockerfile (NO CUDA layer; reuses exact `quay.io/pypa/manylinux_2_28_x86_64@sha256:aba9efd7dec389abd76506219e461014015b1c1cb95f2a36f27946128910dd07`, `gcc-toolset-13` `13.3.1` RPMs, and `rustup-init 1.29.0` x86_64 URL/SHA-256 from `Dockerfile.cuda-manylinux:7-16` for `onig_sys` + `libsqlite3-sys` + Rust `1.95.0`) |
| `scripts/release/provision-cli-manylinux-x86_64.sh` | new | — | Mirrors `scripts/release/provision-napi-manylinux.sh`: builds & `--network none` validates `fathomdb-cli-manylinux:2_28-x86_64` (Rust `1.95.0`, `gcc-toolset-13` `13.3.1`) |
| `scripts/release/cuda-artifact-contract.sh` | `130` | `CUDA_DRIVERLESS_NODE_IMAGE='node:25-trixie-slim'` | **`'node:26-trixie-slim'`** (glibc `2.41 >= 2.39`) |
| `scripts/release/cuda-artifact-contract.sh` | `147-148` | `CUDA_TEGRA_NAPI_NODE_VERSION='25.9.0'`, `CUDA_TEGRA_NAPI_NPM_VERSION='11.12.1'` | **`'26.13.1'`**, **`'11.21.0'`** |
| `scripts/release/cuda-artifact-contract.sh` | `159` | `CUDA_TEGRA_DRIVERLESS_NODE_IMAGE='node:25.9.0-trixie-slim@sha256:aabbe3...'` | **`'node:26.13.1-trixie-slim@sha256:<FETCHED_ARM64_DIGEST>'`** |
| `scripts/check-cuda-release-contract.py` | `70-71`, `807` | `CUDA_TEGRA_NAPI_NODE_VERSION = "25.9.0"`, `CUDA_TEGRA_NAPI_NPM_VERSION = "11.12.1"`, `CUDA_DRIVERLESS_NODE_IMAGE='node:25-trixie-slim'` | **`"26.13.1"`**, **`"11.21.0"`**, **`"export CUDA_DRIVERLESS_NODE_IMAGE='node:26-trixie-slim'"`** |
| `scripts/release/promote-npm-latest.py` | `15`, `131` | `NPM_PIN = "11.21.0"`, exact equality check | **Keep `"11.21.0"`** |
| `scripts/check-release-contract-truth.py` | `687`, after `:583` | Checks `build-python-cli`, `build-python-mcp`, `build-inspector`, and `promote-npm-latest` `npm@11.21.0` | **Keep `:687`**; add `build-cli-release` verification mirroring `build-python-mcp`/`build-inspector` (`5` Tier-1 matrix rows, `permissions:\n      contents: read`, `ref: ${{ env.RELEASE_CHECKOUT_REF }}`, `persist-credentials: false`, `--features default-embedder`, `provision-napi-manylinux.sh`, `provision-cli-manylinux-x86_64.sh`, `package-cli-binary.sh`, `smoke-gh-release-cli.sh`, `uses: ./.github/actions/upload-artifact-retry`, `name: cli-release-${{ matrix.target }}`, `if-no-files-found: error`, `all-builds-passed` gate, `github-release` `pattern: cli-release-*` download); require `npm install --global npm@11.21.0` in all 6 npm publish jobs |
| `scripts/release/package-cli-binary.sh` | new | — | Deterministic 5-target archive + `.sha256` sealer (§3.2) |
| `scripts/release/smoke/smoke-gh-release-cli.sh` | new | — | SHA-256 + safe-extract + glibc + runtime + zero-network `default_embedder_compiled` smoke (§3.3) |
| `dev/tools/surface_comparator.py` | `37` | `PINNED_NODE = "v25.9.0"` | **`PINNED_NODE = "v26.13.1"`** |

*(Note: `scripts/release/build-tegra-pages-index.sh:7,17,25` and `scripts/release/build-pages-site.sh:27,37,83,105` use `--node-version` for the FathomDB Tegra tarball version — **not** Node.js runtime pins. `scripts/release/npm-publish-if-new.sh:24,118,131,154` only mentions `"npx npm@latest"` in comments. Leave both untouched.)*

#### E. Tests (`scripts/tests/`, `src/python/tests/`, `tests/experiments/`, `scripts/agent-test.sh`)

| File | Lines | Current Content | Planned Change |
| --- | --- | --- | --- |
| `scripts/tests/test_actionlint_fixture.sh` | `264`, `268-327`, `359` | Hardcodes `EXPECTED_CI_SETUP_NODE_COUNT=8` (`26.13.1`), `EXPECTED_RELEASE_SETUP_NODE_COUNT=15` (`25.9.0`), `.nvmrc == 26.13.1`, obsolete comment `:264`, PASS msg `:307`, doc checks `:317-324`, wrong-order re-entry `:359` | Update `release.yml` pin `25.9.0` -> `26.13.1` (all `15` steps); update `ci.yml` check to `7` literal `"26.13.1"` + `1` `verify-ts` matrix step with `["24.19.0", "26.13.1"]` (total `8` CI / `15` release = `23`); update `:264` & `:307` wording; verify zero `node-version: "22"` and zero `25.9.0`; assert `src/ts/package.json` `engines.node == ">=24 <25 \|\| >=26 <27"` and `packageManager == "npm@11.21.0"`; replace obsolete `:317-324` `25.9.0` / `!24.19.0` doc checks with publication-hold-safe checks; verify `:359` wrong-order control still exercises and passes the updated constants |
| `scripts/tests/test_native_artifact_runtime_validation.sh` | `215-218` | Already asserts `node-version: "26.13.1"` and `--node '26.13.1'` | **Keep unchanged** (confirm green) |
| `scripts/tests/test_ts_cache_coverage_split.sh` | `109-112` | Already asserts `node-version: "26.13.1"` in `default-embedder-tests` | **Keep unchanged** (confirm green; also run `test_ts_cache_coverage_split_no_rg.sh`) |
| `scripts/tests/test_ci_verify_observability.sh` | `94` | Checks `verify-ts` spill directory `fathomdb-agent-spill-logs-ts` | **Keep unchanged** (confirm green after `:1069` artifact rename) |
| `scripts/tests/test_ci_proportional_routing.py` | `869` | `"verify-ts": 1` | Update to **`"verify-ts": 2`**; confirm `wave1_count <= 16` (`:884`) and `peak_overlap <= 22` (`:885`) pass |
| `scripts/tests/test_runtime_release_alignment.sh` | `29-35`, `38-41` | Asserts `"packageManager": "npm@11.20.0"`; `:38` checks `NPM_BIN: "npm"` count `== 6`; `:39,41` say `"Node-bundled npm"` | Update `:29-35` to **`"npm@11.21.0"`**; keep `:38` count `== 6`; update `:39,41` text to `"pinned npm@11.21.0"` |
| `scripts/tests/test_jetson_tegra_cuda_evidence_ci_job.sh` | `150`, `153`, post-publish block | Asserts `node-version: "25.9.0"` on `tegra-cuda-evidence` only | Change `:150` to **`node-version: "26.13.1"`**; assert `npm install --global npm@11.21.0` runs before `:305` in **`tegra-cuda-evidence`** AND before `:612` (`smoke-tegra-node-package.sh`) in **`post-publish-smoke-jetson`** (also asserting `node-version: "26.13.1"` on `post-publish-smoke-jetson`) |
| `scripts/tests/test_tegra_node_driverless_smoke.sh` | `132-133` | Asserts `CUDA_TEGRA_DRIVERLESS_NODE_IMAGE='node:25.9.0-trixie-slim@sha256:...'` | Update label & literal to **`node:26.13.1-trixie-slim@sha256:<FETCHED_ARM64_DIGEST>'`** |
| `scripts/tests/test_tegra_napi_build_contract.sh` | `89`, `136-138` | Fixture `npm@11.20.0`; passes `v25.9.0 11.12.1`; rejects `v26.13.1` & `11.20.0` | Update fixture to `"npm@11.21.0"`; pass **`v26.13.1 11.21.0 0`**; reject **`v25.9.0 11.21.0 1`** and **`v26.13.1 11.20.0 1`** |
| `scripts/tests/test_cuda_release_contract.sh` | `136`, `638`, `641`, `1360`, `1363` | Fixture `npm@11.20.0`; driverless image mutation tests `'node:25-trixie-slim'` -> `'node:25-bookworm-slim'`; Tegra mutation tests replace `'25.9.0'` and `'11.12.1'` | Update `:136` to `"npm@11.21.0"`, `:638` to `'node:26-trixie-slim'`, `:641` to `'node:26-bookworm-slim'`, `:1360` to replace `'26.13.1'` -> `'24.15.0'`, `:1363` to replace `'11.21.0'` -> `'12.2.0'` |
| `scripts/tests/test_npm_promotion.py` | `42`, `207` | Default `"11.21.0"`; negative mismatch fixture `"11.20.0"` | **Keep both unchanged** |
| `scripts/tests/test_native_artifact_receipts.py` | `73`, `243` | `"--node", "25.9.0"` | Change both to **`"--node", "26.13.1"`** |
| `scripts/tests/test_release_workflow_scope.sh` | `49-94`, `176-180`, `314`, `322` | Checks `build-python-{cli,mcp}` matrices, `all-builds-passed`, `upload-artifact-retry` count `== 17`, msg `"all 17 release uploads..."` | Add `build-cli-release` 5-target matrix assertion & `all-builds-passed` gate; bump **`17` -> `18`** at both `:314` and `:322` |
| `scripts/tests/test_release_contract_truth.sh` | after `:375` | Tests `build-python-cli` & `build-python-mcp` negative fixtures | Add negative fixtures: remove `build-cli-release`, drop `build-cli-release` from `all-builds-passed`, drop `cli-release-*` from `github-release`, drop `default-embedder` / `if-no-files-found: error` / `upload-artifact-retry`, drop `npm@11.21.0` from a publish job |
| `scripts/tests/test_package_cli_binary.sh` | new | — | Unit tests for `package-cli-binary.sh` + `smoke-gh-release-cli.sh` (§4.1) |
| `scripts/agent-test.sh` | fast suite list (verify `test_agent_test_tiers.sh`) | Does not yet run `test_package_cli_binary.sh` | Register `scripts/tests/test_package_cli_binary.sh` in the fast pure-script tier (NOT `experiment_track_runner_command`) and verify `scripts/tests/test_agent_test_tiers.sh` passes |
| `src/python/tests/test_workflow_yaml.py` | `172` | Asserts `default-embedder-tests` `node-version == "26.13.1"` | **Keep unchanged** (confirm green) |
| `tests/experiments/test_sdk_typescript_driver.py` | `27`, `33` | `startswith("v25.") or startswith("v26.")`; reason `"Node >=25 <27 is required"` (registered in `scripts/agent-test.sh:484`!) | Change to **`startswith("v24.") or startswith("v26.")`**; reason **`"Node >=24 <25 \|\| >=26 <27 is required"`** |
| `tests/experiments/test_slice25_typescript_driver.py` | `26`, `32` | `startswith("v25.") or startswith("v26.")`; reason `"Node >=25 <27 is required"` | Change to **`startswith("v24.") or startswith("v26.")`**; reason **`"Node >=24 <25 \|\| >=26 <27 is required"`** |
| `tests/experiments/slice70_qualification/slice50_orin_profile.py` | `330` | Historical `0.8.30` qualification script asserting `== "v25.9.0"` (tied to `0.8.30` `slice50` artifact path `/tmp/fathomdb-0830-slice50-`) | **Explicitly classify as historical `0.8.30` record — leave untouched** (excluded in §4.2 `rg` audit) |

#### F. Internal Design, Interfaces & Public Docs (`dev/`, `docs/`, `README.md`)

| File | Lines | Current Content | Slice `52` Action vs. Slice `60` Hold |
| --- | --- | --- | --- |
| `dev/design/release.md` | `307` | `install npm 11.21.0 on Node 25.9.0` | **Slice `52`:** Change `25.9.0` -> **`26.13.1`**; document `build-cli-release` archives |
| `dev/design/bindings.md` | `367` | `cargo build --release -p fathomdb-cli` | **Slice `52`:** Document 5-target GitHub Release `fathomdb` CLI binaries (`--features default-embedder`, `.tar.gz`/`.zip` + `.sha256`) |
| `dev/interfaces/cli.md` | `186`, after `:375` | `doctor platform` schema `fathomdb.doctor.platform.v1`; PyPI `fathomdb-cli` wheel only | **Slice `52`:** Document additive `default_embedder_compiled: bool` on `fathomdb.doctor.platform.v1` and add subsection documenting 5-target GitHub Release CLI binary archives + SHA-256 contract |
| `dev/interfaces/typescript.md` | Requirements/top | Does not record `>=24 <25 \|\| >=26 <27` | **Slice `52`:** Document `engines.node = ">=24 <25 \|\| >=26 <27"` and unified `npm@11.21.0` |
| `docs/contributing/index.md` | `28` | `Use Node 26.13.1 from .nvmrc, npm 11.20.0 from the root and TypeScript` | **Slice `52`:** Update `11.20.0` -> **`11.21.0`** (repo contributor setup only; does not claim `0.8.39` is published) |
| `docs/compatibility/index.md` | `20-24` | Describes `0.8.38`: `engines.node = ">=25 <27"`, `26.13.1`/`11.20.0`, `25.9.0`/`11.12.1`, `11.21.0` | **Hold for Slice `60`:** Keep `0.8.38` published facts truthful (`newest published release: 0.8.38`) |
| `docs/install/typescript.md` | `16-18` | Describes `0.8.38`: Node `25.x`/`26.x` (`>=25 <27`) | **Hold for Slice `60`:** Keep `0.8.38` published facts truthful |
| `docs/reference/cli.md` | `3` | Describes `0.8.38` CLI (`newest published release: 0.8.38`) | **Hold for Slice `60`:** Add GitHub Release binary download instructions when `0.8.39` publishes |
| `src/ts/README.md` | `38-39` | Describes `0.8.38`: `Node.js 25.x and 26.x`, `25.9.0` producer | **Hold for Slice `60`:** Flips with `0.8.39` README version bump |
| `README.md` | `130` | `and the Node 25/26 contract.` | **Hold for Slice `60`:** Flips with `0.8.39` README version bump |
| `docs/release-notes/0.8.30.md` | `57-59` | Historical `0.8.30` release note | **Never edit** (historical record) |
| `CHANGELOG.md` | `729-730` | Historical `0.8.30` changelog entry | **Never edit** (historical record) |

*(Note: `docs/install/cli.md` does not exist — confirmed via directory listing of `docs/install/`.)*

---

## 3. Prebuilt 5-Target `fathomdb` CLI Binaries + SHA-256 (`PR-10` / `ADR #114` §3)

### 3.1 Target Matrix, Provisioning, Build Flags & glibc Floor

| Platform | Runner | Target Triple | Build & Provisioning Environment | Archive Filename | glibc Floor |
| --- | --- | --- | --- | --- | --- |
| Linux `x86_64` | `ubuntu-latest` | `x86_64-unknown-linux-gnu` | Run `bash scripts/release/provision-cli-manylinux-x86_64.sh` (`Dockerfile.cli-manylinux-x86_64`, `gcc-toolset-13` `13.3.1` + Rust `1.95.0` on pinned `manylinux_2_28_x86_64`), then `docker run` | `fathomdb-<ver>-x86_64-unknown-linux-gnu.tar.gz` | `2.28` |
| Linux `aarch64` | `ubuntu-24.04-arm` | `aarch64-unknown-linux-gnu` | Run **`bash scripts/release/provision-napi-manylinux.sh`** (matching `release.yml:813-815`) before invoking `fathomdb-napi-manylinux:2_28-aarch64` (`napi-artifact-contract.sh:10-19`, Rust `1.95.0`) | `fathomdb-<ver>-aarch64-unknown-linux-gnu.tar.gz` | `2.28` |
| macOS `x86_64` | `macos-15-intel` | `x86_64-apple-darwin` | Host-native `dtolnay/rust-toolchain` `1.95.0` + `Swatinem/rust-cache` | `fathomdb-<ver>-x86_64-apple-darwin.tar.gz` | N/A |
| macOS `aarch64` | `macos-15` | `aarch64-apple-darwin` | Host-native `dtolnay/rust-toolchain` `1.95.0` + `Swatinem/rust-cache` | `fathomdb-<ver>-aarch64-apple-darwin.tar.gz` | N/A |
| Windows `x86_64` | `windows-latest` | `x86_64-pc-windows-msvc` | Host-native `dtolnay/rust-toolchain` `1.95.0` + `Swatinem/rust-cache` + **`actions/setup-python@ece7cb06caefa5fff74198d8649806c4678c61a1` (`python-version: "3.11"`, matching `release.yml:633-635`)** + explicit `shell: bash` on package & smoke steps | `fathomdb-<ver>-x86_64-pc-windows-msvc.zip` | N/A |

- **Exact Cargo command:** `cargo build --locked --release -p fathomdb-cli --bin fathomdb --features default-embedder --target <target>`
  - `fathomdb-cli/Cargo.toml:33,45` already carries `operator`, `legacy-vec0-migrate`, and forwards `default-embedder = ["fathomdb-embedder/default-embedder"]`.
  - Linux container mounts use `--user "$(id -u):$(id -g)"`, `CARGO_HOME=/tmp/fathomdb-cargo`, and `CARGO_TARGET_DIR=/tmp/fathomdb-cargo-target` so host ownership stays clean without `sudo chown`. Note: `Swatinem/rust-cache` caches the workspace `target/` dir rather than `/tmp/fathomdb-cargo-target`, so Linux container rows either rely on cold-build timing or explicitly key a separate `actions/cache` entry on `/tmp/fathomdb-cargo-target` (matching `release.yml` ARM64 manylinux cache pattern) — never point `Swatinem/rust-cache` at an unmounted path.
  - **Artifact upload:** `./.github/actions/upload-artifact-retry` with `name: cli-release-${{ matrix.target }}`, `path: src/rust/crates/fathomdb-cli/release-assets/*` (workspace-relative forward slashes per `release-and-packaging-traps.md:36-38`), `if-no-files-found: error`.
- **No change to `build-python-cli` (`release.yml:514-600`) or `src/python-cli/`.**

### 3.2 Archive Packaging Script (`scripts/release/package-cli-binary.sh`)

- **CLI contract:**
  `package-cli-binary.sh --binary <path> --version <semver> --target <triple> --out-dir <dir>`
- **Validations (fail closed, exit `1`/`2`):**
  1. `--binary` is a regular non-symlink file (`[ -f "$binary" ] && [ ! -L "$binary" ]`, matching `seal-cuda-cli-archive.sh:17`).
  2. `--version` matches `^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$`.
  3. `--target` is strictly one of the 5 Tier-1 triples listed in §3.1.
  4. Rejects existing target archive/checksum files (clean output path invariant).
- **Archive layout & deterministic encoding (Python 3 stdlib across Linux, macOS, and Windows):**
  - Root directory: `fathomdb-<version>-<target>/` (locked no-`v` prefix per §1.3 #3).
  - Members (sorted, deterministic):
    - `fathomdb` (mode `0o755`) on Unix, or `fathomdb.exe` on `x86_64-pc-windows-msvc`
    - `LICENSE` (from verified existing `src/rust/crates/fathomdb-cli/LICENSE`, `1078 B`, byte-identical to repo-root `LICENSE`)
    - `README.md` (from `src/rust/crates/fathomdb-cli/README.md`)
  - Format:
    - Unix (`.tar.gz`): Python `gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0)` wrapping `tarfile.open(fileobj=gz, mode="w", format=tarfile.PAX_FORMAT)` with zeroed `TarInfo` fields (`mtime=0`, `uid=0`, `gid=0`, `uname=""`, `gname=""`, `pax_headers={}`, `mode=0o755` for binary else `0o644`). Guarantees byte-for-byte determinism identically on Linux GNU and macOS BSD runners without relying on BSD `tar` flags!
    - Windows (`.zip`): Python `zipfile.ZipFile(..., compression=ZIP_DEFLATED)` with normalized `ZipInfo` (`date_time=(1980, 1, 1, 0, 0, 0)`, `create_system=3`, `external_attr=0o644 << 16` or `0o755 << 16`, forward-slash `arcname`).
  - Checksum sidecar: `<archive-filename>.sha256` containing exactly one line:
    `<64-lowercase-hex-sha256>  <archive-filename>\n`
    (matching `smoke-gh-release-mcp.sh:56-64` and `build-inspector:1167`).

### 3.3 Release Smoke Script (`scripts/release/smoke/smoke-gh-release-cli.sh`)

- **CLI contract:**
  `smoke-gh-release-cli.sh --archive <path> --sha256 <path> --version <semver>`
- **Cross-platform implementation notes:** Uses **`python3`** (never `jq`, which may be absent on Windows runners) for JSON parsing and SHA-256 verification; strips `\r` (`.replace("\r", "")` / `tr -d '\r'`) from Windows `fathomdb.exe --version` stdout!
- **Checks (runs inside isolated `mktemp -d` cleaned via `trap`, matching `smoke-gh-release-mcp.sh:32-43`):**
  1. Verifies single-line `<64-hex>  <basename>` format and exact SHA-256 digest match before extracting.
  2. Extracts safely in Python: rejects any symlink/hardlink/device member, absolute path, or `..` path traversal escaping `extract_dir`.
  3. Verifies `fathomdb` (or `fathomdb.exe`), `LICENSE`, and `README.md` exist inside the single expected top-level directory `fathomdb-<version>-<target>/`.
  4. On Linux (`uname -s == Linux`), enforces `scripts/check-glibc-floor.sh --floor "$GLIBC_FLOOR"` (`2.28`).
  5. Executes `fathomdb --version` (with `\r` stripped) and asserts exact equality with `fathomdb <version>`.
  6. Executes `fathomdb --help` (exit `0`).
  7. Executes `fathomdb doctor platform --json` (exit `0`), parses JSON via `python3`, and asserts `data["schema_version"] == "fathomdb.doctor.platform.v1"` AND **`data["default_embedder_compiled"] is True`** (zero network, zero cache-dir assumptions across Linux/macOS/Windows!).
  8. Creates a disposable DB in `$WORK/smoke.fdb`, runs `fathomdb doctor check-integrity --json` and `fathomdb doctor data-plane-integrity --json` (asserting `schemaVersion == "fathomdb.doctor.data-plane-integrity.v1"` and `status == "clean"` via `python3`), and compares SHA-256 snapshots of `''`, `.lock`, `-wal`, `-shm`, `-journal` before/after `data-plane-integrity` to confirm zero mutation (mirroring `smoke-crates-cli.sh:83-107`).

### 3.4 `release.yml` & `promote-npm-release.yml` DAG Wiring

- `build-cli-release`:
  - `needs: [verify-release, verify-cuda-trusted-route]`
  - `permissions: contents: read`
  - `ref: ${{ env.RELEASE_CHECKOUT_REF }}` with `persist-credentials: false` (ordinary checkout per `test_release_workflow_scope.sh:118`).
  - Provisions `manylinux_2_28_x86_64` via `provision-cli-manylinux-x86_64.sh`, `manylinux_2_28_aarch64` via `provision-napi-manylinux.sh`, and Python `3.11` on `windows-latest` (matching `release.yml:633-635`).
  - Runs `package-cli-binary.sh` and `smoke-gh-release-cli.sh` (`shell: bash`) on every matrix runner **before** upload, and logs binary byte sizes in `GITHUB_STEP_SUMMARY`.
  - Uploads `cli-release-${{ matrix.target }}` via `./.github/actions/upload-artifact-retry` (`if-no-files-found: error`).
- `all-builds-passed` (`release.yml:1243-1261`):
  - Add `build-cli-release` to `needs` and `&& needs.build-cli-release.result == 'success'` to `if`.
- `github-release` (`release.yml:2078-2122`):
  - Add `actions/download-artifact` step with `pattern: cli-release-*`, `merge-multiple: true`, `path: dist` (before `softprops/action-gh-release`).
- `promote-npm-release.yml` (`:170-200`):
  - Add `pattern: cli-release-*` download step guarded with explicit `!=` exclusions for all 9 historical tags (`0.8.30`, `0.8.31`, `0.8.32`, `0.8.33`, `0.8.34`, `0.8.35`, `0.8.36`, `0.8.37`, `0.8.38`).
- **Dry-run behavior:** On `workflow_dispatch` with `dry_run=true`, `build-cli-release` still runs, seals, smokes, and uploads its 5 archives, while `github-release` stays skipped (`inputs.dry_run != true`).

---

## 4. TDD `RED -> GREEN` Sequence & Commit Plan

### 4.1 Commit Breakdown (3 reviewable commits)

1. **Commit 1 (`W52-1`) — Node `24 LTS + 26 LTS` window, `npm@11.21.0` unification, and contract tests:**
   - **RED:** Update assertions first in `test_actionlint_fixture.sh`, `test_runtime_release_alignment.sh`, `test_jetson_tegra_cuda_evidence_ci_job.sh`, `test_tegra_node_driverless_smoke.sh`, `test_tegra_napi_build_contract.sh`, `test_cuda_release_contract.sh` (`:136,638,641,1360,1363`), `test_ci_proportional_routing.py:869`, `test_native_artifact_receipts.py`, `test_sdk_typescript_driver.py`, `test_slice25_typescript_driver.py`, and `scripts/check-cuda-release-contract.py` (`:70-71,807`). Confirm each fails loudly against current `25.9.0` / `node:25*` / `11.20.0` / `11.12.1` / `>=25 <27`. Run `--engine-strict` install confirming Node `24.19.0` fails `engines.node` before the change.
   - **GREEN:** Fetch and verify real SHA-256 / ARM64 Docker manifest digests plus `npm view npm@11.21.0 engines` (§1.3 #5), then update `package.json`, `src/ts/package.json`, `src/ts/package-lock.json`, all 5 workflow files listed in §2.2.A (excluding `build-cli-release`, including `verify-ts` matrix + `:1069` spill artifact rename + `post-publish-smoke-jetson` `npm@11.21.0`), `napi-artifact-contract.sh`, `Dockerfile.napi-manylinux` (with `chmod -R a+rX /opt/fathomdb/node` and `npm --version`), `cuda-artifact-contract.sh`, `dev/tools/surface_comparator.py`, `dev/design/release.md:307`, `dev/interfaces/typescript.md`, and `docs/contributing/index.md:28`.
2. **Commit 2 (`W52-2`) — `default_embedder_compiled` witness, `package-cli-binary.sh`, `smoke-gh-release-cli.sh`, and unit tests:**
   - **RED:** Update `src/rust/crates/fathomdb-cli/src/lib.rs:592-633`, `tests/slice55_composed_recovery.rs:440`, and `tests/operator_cli.rs` to assert `default_embedder_compiled`; write `scripts/tests/test_package_cli_binary.sh` (registered in `scripts/agent-test.sh` fast script tier) covering all 5 target filenames (`.tar.gz` vs `.zip`), `.sha256` single-line format, determinism (two runs yield identical SHA-256), rejection of symlink/invalid-version/unknown-target/occupied-output, tamper detection, path-traversal/symlink member rejection, `fathomdb --version` mismatch (with `\r\n` CRLF handling), and a **tiny stub binary** inside a synthetic archive returning `{"schema_version":"fathomdb.doctor.platform.v1","default_embedder_compiled":false}` to assert the negative `default_embedder_compiled` rejection without building a second real binary!
   - **GREEN:** Add `default_embedder_compiled: cfg!(feature = "default-embedder")` in `doctor_gpu.rs:255-274`, implement `scripts/release/package-cli-binary.sh` and `scripts/release/smoke/smoke-gh-release-cli.sh`, and pass `test_package_cli_binary.sh` (including a real built `fathomdb` binary smoke with `--features default-embedder`!).
3. **Commit 3 (`W52-3`) — `manylinux_2_28` x86_64 CLI image, `release.yml` `build-cli-release` DAG, `promote-npm-release.yml`, truth checkers & internal docs:**
   - **RED:** Update `scripts/check-release-contract-truth.py`, `scripts/tests/test_release_contract_truth.sh`, and `scripts/tests/test_release_workflow_scope.sh` (`17 -> 18` at `:314` and `:322`, `build-cli-release` 5-target matrix + provisioning + `all-builds-passed` gate + `github-release` download + `npm@11.21.0` in all 6 npm publish jobs). Confirm all fail loudly before workflow edits.
   - **GREEN:** Add `Dockerfile.cli-manylinux-x86_64`, `provision-cli-manylinux-x86_64.sh`, and `build-cli-release`; wire `all-builds-passed`, `github-release`, and `promote-npm-release.yml`; update `dev/interfaces/cli.md` and `dev/design/bindings.md:367`. Keep `docs/` publication hold intact (`0.8.38`).

### 4.2 Required Verification Commands

Run in latency order (passing unaltered diagnostics on failure):

```bash
# 1. Exhaustive zero-pin-skew audit (expect zero hits; excludes historical docs/plans,
#    0.8.38 publication-hold docs, ADR/note history, historical slice50_orin_profile.py,
#    and Rust count literal `>=25` in slice41_frozen_read_stability.rs)
rg -n --hidden \
  --glob '!.git' --glob '!node_modules' --glob '!target' \
  --glob '!dev/plans/**' --glob '!dev/steward/**' --glob '!dev/adr/**' --glob '!dev/notes/**' \
  --glob '!CHANGELOG.md' --glob '!docs/release-notes/**' \
  --glob '!docs/compatibility/index.md' --glob '!docs/install/typescript.md' \
  --glob '!src/ts/README.md' --glob '!README.md' \
  --glob '!tests/experiments/slice70_qualification/slice50_orin_profile.py' \
  --glob '!src/rust/crates/fathomdb-engine/tests/slice41_frozen_read_stability.rs' \
  '25\.9\.0|>=25([^0-9]|$)|node:25|11\.12\.1|11\.20\.0' .

# 2. Static linters & workflow validation
actionlint .github/workflows/*.yml
./scripts/agent-lint-shell.sh
./scripts/agent-lint-md.sh
./scripts/agent-lint-docs.sh
python3 scripts/check-public-doc-truth.py
python3 scripts/check-release-contract-truth.py
python3 scripts/check-cuda-release-contract.py

# 3. Release, Node, Tegra, observability, routing & CLI contract test suites
bash scripts/tests/test_actionlint_fixture.sh
bash scripts/tests/test_release_workflow_scope.sh
bash scripts/tests/test_release_contract_truth.sh
bash scripts/tests/test_runtime_release_alignment.sh
bash scripts/tests/test_native_artifact_runtime_validation.sh
bash scripts/tests/test_ts_cache_coverage_split.sh
bash scripts/tests/test_ts_cache_coverage_split_no_rg.sh
bash scripts/tests/test_ci_verify_observability.sh
bash scripts/tests/test_jetson_tegra_cuda_evidence_ci_job.sh
bash scripts/tests/test_tegra_node_driverless_smoke.sh
bash scripts/tests/test_tegra_napi_build_contract.sh
bash scripts/tests/test_cuda_release_contract.sh
bash scripts/tests/test_linux_aarch64_release_artifacts.sh
bash scripts/tests/test_package_cli_binary.sh
bash scripts/tests/test_agent_test_tiers.sh
python3 scripts/tests/test_ci_proportional_routing.py
python3 -m unittest scripts/tests/test_npm_promotion.py
python3 scripts/tests/test_native_artifact_receipts.py
.venv/bin/pytest src/python/tests/test_workflow_yaml.py \
  tests/experiments/test_sdk_typescript_driver.py \
  tests/experiments/test_slice25_typescript_driver.py

# 4. Node 24 LTS + 26 LTS runtime & --engine-strict checks (local nvm)
#    Prerequisite: stage prebuilt debug `.node` + `index.d.ts` (via `npm run build:native:debug`
#    or copying prebuilt artifacts with FATHOMDB_NAPI_PREBUILT_DEBUG=1) BEFORE `test:prebuilt`!
#    Verify `npm view npm@11.21.0 engines`, then under v24.19.0 and v26.13.x:
#    - npm ci && npm run typecheck && npm run test:prebuilt -> PASS (0 EBADENGINE)
#    - Node v22.22.2 and v25.9.0 with `npm install --engine-strict` -> FAIL (EBADENGINE)

# 5. Rust CLI tests (both default-embedder & default-feature) + Python CLI wheel check
cargo test --locked -p fathomdb-cli --features default-embedder
cargo test --locked -p fathomdb-cli
bash scripts/release/smoke/smoke-cli-wheel-migrate.sh <built-wheel-dir>  # if wheel rebuilt

# 6. Full gate on integrated Slice 52 diff (per AGENTS.md §3 for script/workflow changes)
./scripts/agent-verify.sh
```

*(Verify `jetson-fathomdb` Orin `10.83.10.13` reachability if checking Node `26.13.1` / `24.19.0` toolcache provisioning ahead of Slice `55`/`60`; leave `jetson-fathomdb` stopped afterward per `dev/agent-memory/hardware-and-host-notes.md`.)*

---

## 5. Blast Radius, Risks & Rollback

| Risk | Mitigation |
| --- | --- |
| `26.13.1` or `24.19.0` unavailable on self-hosted `jetson-fathomdb` or `setup-node` toolcache | Check `nodejs.org` + Jetson connectivity in §1.3 #5 before locking; fall back to a mutually available LTS patch if needed (updating all pins in lockstep) |
| `npm@11.21.0` `engines.node` rejects Node `24.19.0`, breaks Windows PATH, or fails non-root Docker execution | Verify `npm view npm@11.21.0 engines` pre-RED; test `npm install --global npm@11.21.0` on Windows `publish-npm-platform-win32-x64-msvc` and `chmod -R a+rX /opt/fathomdb/node` in `Dockerfile.napi-manylinux` |
| `build-cli-release` Linux `x86_64` fails glibc `2.28` floor or lacks `gcc-toolset-13` for `onig_sys`/`libsqlite3-sys` | Build inside dedicated digest-pinned `Dockerfile.cli-manylinux-x86_64` (`gcc-toolset-13` `13.3.1` + Rust `1.95.0`) and verify `scripts/check-glibc-floor.sh --floor 2.28` inside `smoke-gh-release-cli.sh` |
| `build-cli-release` drops `default-embedder` or bloats binaries | Record all 5 binary sizes in `GITHUB_STEP_SUMMARY` and enforce `default_embedder_compiled === true` in `smoke-gh-release-cli.sh` (zero network) |
| `verify-ts` 2-row matrix collides on spill logs or exceeds wave concurrency cap | Suffix `:1069` artifact name with `-${{ matrix.node }}`, bump `test_ci_proportional_routing.py:869` `"verify-ts": 1 -> 2`, and verify `wave1_count <= 16` / `peak_overlap <= 22` |
| `src/ts` uses a Node-26-only API (incl. post-Slice-`30` `Symbol.asyncDispose`) | `ci.yml` `verify-ts` matrix tests **both** Node `24 LTS` and Node `26 LTS` with `fail-fast: false`; run both locally before commit |
| Premature `0.8.39` claim in `docs/` breaks `check-public-doc-truth.py` | Keep `docs/compatibility/index.md`, `docs/install/typescript.md`, `docs/reference/cli.md`, `src/ts/README.md`, `README.md` at `0.8.38` until Slice `60` |
| Rollback | Purely declarative CI/packaging/manifest commits plus one additive `default_embedder_compiled` boolean on `fathomdb.doctor.platform.v1`; revert the 3 commits cleanly with zero schema, data, or registry state impact |
