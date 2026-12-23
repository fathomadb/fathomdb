---
title: ADR-0.8.39-node-lts-window-and-cli-release-binaries
date: 2026-12-23
target_release: 0.8.39
desc: Amends ADR-0.6.0-tier1-ci-platforms (#10b) backed by Spike 3b (4/4 PASS on live Jetson Orin): locks 2-version Node 24 LTS + Node 26 LTS window (>=24 <25 || >=26 <27, retiring EOL Node 25, excluding Node 22), reconciles CI/release/Tegra Node & 3-way npm pins, specifies 5-target prebuilt fathomdb CLI binaries + SHA-256 checksums on GitHub Releases, and preserves ADR-0.8.28 (#63) CUDA 12.6 floor.
blast_radius: src/ts/package.json; .github/workflows/{ci,release,promote-npm-release,jetson-tegra-cuda-evidence,aarch64-release-preflight}.yml; scripts/release/**; scripts/tests/{test_actionlint_fixture,test_native_artifact_runtime_validation,test_ts_cache_coverage_split}.sh; dev/design/release.md; dev/adr/ADR-0.6.0-tier1-ci-platforms.md
status: accepted
---

# ADR-0.8.39 — Node `24 LTS + 26 LTS` window and 5-target prebuilt CLI release binaries

**Status:** accepted (HITL Gate 1 `seq-456`, 2026-12-23; Slice `52`). Backed by empirical **Spike `3b`** ([`spike-3b-jetson-node-lts.md`](../plans/0.8.39/research/spike-3b-jetson-node-lts.md), **`4/4 PASS`** on live Jetson Orin `10.83.10.13`). Amends [`ADR-0.6.0-tier1-ci-platforms.md`](ADR-0.6.0-tier1-ci-platforms.md) (`#10b`, lines 41–42 and 65–66) and coordinates [`ADR-0.8.20-linux-aarch64-native-artifacts.md`](ADR-0.8.20-linux-aarch64-native-artifacts.md) (`#40`), [`ADR-0.8.20-unscoped-npm-platform-packages.md`](ADR-0.8.20-unscoped-npm-platform-packages.md) (`#88`), [`ADR-0.8.22-windows-native-npm-package.md`](ADR-0.8.22-windows-native-npm-package.md) (`#42`), and [`ADR-0.8.27-jetson-tegra-node-addon-distribution.md`](ADR-0.8.27-jetson-tegra-node-addon-distribution.md) (`#61`).

## Context

1. `src/ts/package.json:5-7` currently declares `"engines": { "node": ">=25 <27" }`, pinning an EOL odd-numbered release line (`25.9.0`) across CI, release, and Jetson Tegra workflows while emitting `EBADENGINE` warnings on Node `24 LTS` (`v24.15.0`).
2. Repository workflows and scripts also drifted to three different `npm` pins (`11.21.0` / `11.20.0` / `11.12.1`) and mixed Node `25.9.0` / `26.13.1` pins.
3. [`ADR-0.6.0-tier1-ci-platforms.md`](ADR-0.6.0-tier1-ci-platforms.md) (`#10b:41-42,65-66`) commits to shipping per-target CLI binaries on all five Tier-1 targets at every release, alongside Python wheels and N-API addons. Prebuilt GitHub Release binaries with SHA-256 checksums fulfill that commitment with zero new package registries.
4. Spike `3b` verified `4/4` hardware cells on live Jetson Orin (`L4T R36.5.2`, `GLIBC 2.35`, CUDA `12.6`): both `v24.15.0` and `v26.10.0` (both `napi = 10`, targeting the shared `napi8` ABI) loaded generic CPU (`fathomdb-linux-arm64-gnu@0.8.38`) and Tegra CUDA (`fathomdb-linux-arm64-gnu-tegra-0.8.38.tgz`) `.node` addons cleanly, passed write/read/drain/search/backup/`openReadonly`, verified `tegra-pool` CUDA allocation witnesses, and produced identical cross-encoder scores (`[0.91873706, 0.00000917]`).

## Decision

### 1. 2-Version Node LTS Window (`>=24 <25 || >=26 <27`)

1. Update `src/ts/package.json` `engines.node` from `">=25 <27"` to **`">=24 <25 || >=26 <27"`** over the shared `napi8` ABI:
   - **Supported:** Node **`24 LTS`** and Node **`26 LTS`** (maximum 2-version support matrix).
   - **Retired:** EOL odd-numbered **Node `25`** (remove all `25.9.0` pins).
   - **Excluded:** **Node `22`** (rejected by `engines.node`).
2. Verify `@types/node` (`^26.1.0` in `src/ts/package.json:36`) introduces zero Node-26-only runtime APIs that break on Node `24 LTS`.
3. Note: platform-specific packages under `src/ts/npm/*/` do not declare `engines.node`; the thin root `fathomdb` package remains the single `engines.node` authority.

### 2. Reconcile CI, Release, Tegra Node & `npm` Pins

1. Migrate all `25.9.0` workflow, contract, doc, and test pins to the locked Node `24 LTS` / `26 LTS` patch pins across:
   - `.github/workflows/ci.yml` (test matrix covering **both** Node `24 LTS` and Node `26 LTS`),
   - `.github/workflows/release.yml`,
   - `.github/workflows/promote-npm-release.yml`,
   - `.github/workflows/jetson-tegra-cuda-evidence.yml`,
   - `.github/workflows/aarch64-release-preflight.yml`,
   - `scripts/release/` N-API and CUDA contract scripts (`napi-artifact-contract.sh`, `Dockerfile.napi-manylinux`, `cuda-artifact-contract.sh`),
   - `scripts/tests/test_actionlint_fixture.sh`, `scripts/tests/test_native_artifact_runtime_validation.sh`, `scripts/tests/test_ts_cache_coverage_split.sh`,
   - `dev/design/release.md` (line `307`).
2. Reconcile the 3-way `npm` version pin skew (`11.21.0` / `11.20.0` / `11.12.1`) to one authoritative pinned `npm` version aligned with `src/ts/package.json` `packageManager` and release workflows.
3. Preserve all existing package naming rules (`#40`, `#88`, `#42` `fathomdb-native-win32-x64-msvc`, `#61` exact-version Tegra Pages tarball).

### 3. Five-Target Prebuilt `fathomdb` CLI Release Binaries + SHA-256 Checksums

Attach prebuilt `fathomdb` CLI archives (compiled with `--features default-embedder`, matching `ADR-0.8.32 #99`) plus SHA-256 checksum files to every GitHub Release for all five Tier-1 targets from `#10b`:

| Platform | Rust Target Triple | Archive Format |
| --- | --- | --- |
| Linux `x86_64` (glibc) | `x86_64-unknown-linux-gnu` | `.tar.gz` + `.sha256` |
| Linux `aarch64` (glibc) | `aarch64-unknown-linux-gnu` | `.tar.gz` + `.sha256` |
| macOS `x86_64` | `x86_64-apple-darwin` | `.tar.gz` + `.sha256` |
| macOS `aarch64` | `aarch64-apple-darwin` | `.tar.gz` + `.sha256` |
| Windows `x86_64` (MSVC) | `x86_64-pc-windows-msvc` | `.zip` + `.sha256` |

1. Zero new package registries are introduced (existing crates.io source, PyPI `fathomdb-cli` wheels from `#76`, and GitHub Release binary attachments remain the exact 3 channels).
2. Each CLI artifact passes an execution smoke (`fathomdb --version` and basic DB open/close or verify command) plus SHA-256 verification before release promotion (`#10b:65-66`).

### 4. CUDA Policy Unchanged (`ADR-0.8.28 #63`)

[`ADR-0.8.28-cuda-version-support-policy.md`](ADR-0.8.28-cuda-version-support-policy.md) (`#63`) stays **unchanged** for `0.8.39`: CUDA **`12.6`** remains the sole Tier-1 shipping floor (`x86_64` `sm_75`, Jetson Orin `sm_87`), and CUDA `13.0` dual-artifact evaluation remains deferred to January 2027 (`seq-445` `3c`; `dev/design/cuda-13-jetson-and-host-transition.md` stays `proposal`).

## Verification

- Local and Jetson Orin tests under both Node `24 LTS` and Node `26 LTS`, plus `--engine-strict` rejection checks confirming Node `22` and Node `25` fail `engines.node`.
- `actionlint` plus all release/Node/Tegra contract test scripts pass with zero remaining `25.9.0` pins or `npm` skew.
- SHA-256 verification and execution smoke on all 5 packaged CLI release archives.

## Consequences

- TypeScript SDK users on both active LTS lines (`24 LTS` and `26 LTS`) install with zero `EBADENGINE` warnings while EOL Node `25` is retired cleanly.
- Operators can install verified `fathomdb` CLI binaries directly from GitHub Releases on every Tier-1 platform without Rust or Python toolchains.
