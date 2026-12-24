---
title: "FathomDB 0.8.39 — Slice 52 Status (NODE-LTS-AND-PREBUILT-CLI)"
status: LANDED
slice: 52
release: 0.8.39
branch: dev/0.8.39
landed_sha: 5ee58f9ed
date: 2026-12-24
---

# Slice 52 Status — `NODE-LTS-AND-PREBUILT-CLI` (`PR-10` / `ADR #114`)

## Summary

Slice `52` landed linearly onto `dev/0.8.39` (`aa7bb5cdf..5ee58f9ed`, `5` commits) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`). Zero governed-surface pin churn, zero `Cargo.lock` edits, `src/python-cli/` build flags untouched, and `0.8.38` publication hold intact (`check-public-doc-truth.py` exit `0`).

### Landed Commits (`aa7bb5cdf..5ee58f9ed`)

1. `ef6f3ece9` — `W52-1`: Two-version Node LTS support window (`>=24 <25 || >=26 <27`) in `src/ts/package.json` & `package-lock.json`, `npm@11.21.0` unification across `package.json`, `src/ts/package.json`, all 5 GitHub workflows (`ci.yml` `verify-ts` 2-row matrix `["24.19.0", "26.13.1"]` with non-colliding spill-log artifact, all 15 `release.yml` `setup-node` steps, `promote-npm-release.yml`, `jetson-tegra-cuda-evidence.yml`, `aarch64-release-preflight.yml`), `napi-artifact-contract.sh` (`26.13.1` + verified official SHA-256 `89e1853138db51e8b82d3e98ba9c0d3f2956a28e5e55ea1b7e12d25aae92d5dd`), `Dockerfile.napi-manylinux`, `cuda-artifact-contract.sh` (`node:26-trixie-slim`, multi-arch OCI digest `abe7e5a82b61a8ef67b315b85497c9e65173387ccf2f4a029248184b8e020be5`), `surface_comparator.py`, and all 16 Node/Tegra/CI contract tests.
2. `211ca50dd` — `W52-2`: Added zero-network compile-time `default_embedder_compiled: cfg!(feature = "default-embedder")` (`snake_case`) on `DoctorPlatformJson` (`doctor_gpu.rs`), deterministic 5-target `scripts/release/package-cli-binary.sh` (no-`v` `fathomdb-<ver>-<target>.{tar.gz,zip}` + `.sha256`), offline `scripts/release/smoke/smoke-gh-release-cli.sh`, and `scripts/tests/test_package_cli_binary.sh` (registered in `scripts/agent-test.sh`).
3. `fa7f1d2e1` — `W52-3`: Added pinned `scripts/release/Dockerfile.cli-manylinux-x86_64` (`quay.io/pypa/manylinux_2_28_x86_64@sha256:aba9efd7dec389abd76506219e461014015b1c1cb95f2a36f27946128910dd07`, `gcc-toolset-13`, Rust `1.95.0`, zero CUDA layer) and `provision-cli-manylinux-x86_64.sh`; wired `build-cli-release` 5-target DAG (`--features default-embedder`) into `all-builds-passed`, `github-release`, and `promote-npm-release.yml` (explicitly excluding all 9 historical tags `0.8.30`..`0.8.38`); updated `check-release-contract-truth.py`, `test_release_contract_truth.sh`, `test_release_workflow_scope.sh`, `dev/interfaces/cli.md`, `dev/design/bindings.md`, and `dev/design/release.md`.
4. `3771535ad` — Updated hidden Node `25` guards in `experiments/sdk_drivers/typescript_driver.mjs:947` (`nodeMajor !== 24 && nodeMajor !== 26`) & `tests/experiments/test_sdk_benchmark.py:639` and updated stale bare-list `graph.neighbors` stubs in `test_sdk_typescript_driver.py` & `test_slice25_typescript_driver.py` to `GraphNeighborsPageV1`.
5. `5ee58f9ed` — `FIX-1`: Remediated all `1 P1` and `7 P2` findings from Double Adversarial Review Round 1:
   - Fixed Windows `publish-npm-platform-win32-x64-msvc` `NPM_CONFIG_PREFIX=C:\npm\prefix` PATH shadowing via `npm prefix -g | tr -d '\r' >> "$GITHUB_PATH"` + separate `Verify pinned npm CLI version` step, and added `npm --version` assertions on all 6 npm publish jobs.
   - Forced explicit binary LF (`\n`) `.sha256` output in `package-cli-binary.sh` and rejected `\r` in `smoke-gh-release-cli.sh`.
   - Exported `NAPI_NPM_VERSION='11.21.0'` in `napi-artifact-contract.sh` and passed/validated it in `provision-napi-manylinux.sh`.
   - Removed the Windows-only `if:` on `actions/setup-python 3.11` in `build-cli-release` so all 5 rows get stdlib `tomllib`.
   - Hardened `package-cli-binary.sh` (dangling symlinks, symlink inputs, zip `S_IFREG` `external_attr`, atomic temp-file + `os.replace`) and `smoke-gh-release-cli.sh` (exact 3-file layout, 5 Tier-1 target/ext validation, zip `S_IFMT` guard, duplicate member rejection, `check-integrity` verb check, `".rlock"` snapshot), plus 6 new negative truth-checker fixtures and expanded `test_package_cli_binary.sh` & `fathomdb-cli/src/lib.rs` text-output assertions.

## Verification Receipts (`5ee58f9ed`)

- **Pre-RED Live External Verification:** `npm view npm@11.21.0 engines` -> `{ node: '^20.17.0 || >=22.9.0' }`; `v24.19.0` `HTTP/2 200`; `node-v26.13.1-linux-arm64.tar.xz` SHA-256 & `node:26.13.1-trixie-slim` multi-arch OCI digest fetched live from `nodejs.org` and `docker buildx imagetools inspect`.
- **Zero-Pin-Skew Audit (`plan.md` §4.2):** Only intentional negative fixture `scripts/tests/test_npm_promotion.py:207` (`11.20.0`) matched; `0` unintended hits.
- **Local Node LTS Runtime & `--engine-strict` Verification (`~/.nvm`):**
  - `npm install --engine-strict`: `v24.19.0` PASS, `v26.13.0` PASS, `v22.22.2` FAIL (`EBADENGINE`), `v25.9.0` FAIL (`EBADENGINE`).
  - Live native `.node` suites (`slice30-observability`, `slice40-catalog-and-f3`, `slice50-graph-pagination`, `sdk-surface-parity`, `surface`): **`30/30 PASS` on `v24.19.0`** and **`30/30 PASS` on `v26.13.0`**.
  - `test_workflow_yaml.py` + `test_sdk_typescript_driver.py` + `test_slice25_typescript_driver.py`: **`34 passed, 2 skipped`** under default PATH, `v24.19.0`, and `v26.13.0`.
- **CLI & Workflows:** `actionlint`, `agent-lint-shell.sh`, `agent-lint-md.sh`, `agent-lint-docs.sh`, `check-public-doc-truth.py` (`0.8.38`), `check-release-contract-truth.py`, `check-cuda-release-contract.py`, all 16 contract/packaging/routing/promotion suites, `cargo clippy -p fathomdb-cli` (default & `--features default-embedder`), `cargo test --locked -p fathomdb-cli` (default & `--features default-embedder`) — all exit `0`.

## Non-Blocking Follow-Ups (Tracked for Slice 75 / 80)

- Confirm Windows `publish-npm-platform-win32-x64-msvc` `$GITHUB_PATH` prepend and `build-cli-release` LF `.sha256` on a live `windows-latest` rehearsal / dry-run before tagging.
- Tighten `scripts/check-release-contract-truth.py:634` `cli_dl_match` regex to a single YAML step item and optionally `os.chmod(..., 0o644)` before `os.replace` in `package-cli-binary.sh`.
