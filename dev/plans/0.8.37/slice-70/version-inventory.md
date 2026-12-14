---
title: FathomDB 0.8.37 Slice 70 Package & Version Inventory
status: COMPLETE
target_release: 0.8.37
date: 2026-12-14
---

# Slice 70 Part A — Package & Version Inventory (`0.8.37`)

Discovered directly from root `Cargo.toml`, every workspace member manifest, `Cargo.lock`, Python manifests/runtime, TypeScript/npm manifests/lockfile, and release scripts on `llm/0.8.37-s70-part-a` after running `bash scripts/set-version.sh --workspace 0.8.37`.

- **Axis W (workspace lockstep):** `0.8.37`
- **Axis E (`fathomdb-embedder-api` independent semver):** `0.8.0` (unchanged; verified by `scripts/release/verify-embedder-api-no-drift.sh`)
- **Compiled schema version:** `41` (`fathomdb-schema::SCHEMA_VERSION`)
- **Publication truth boundary:** `0.8.37` is an unpublished release candidate; `newest published release: 0.8.36` and `dev/platform-capabilities.json` (`"release": "0.8.36"`) remain unchanged until authorized publication.

## 1. Rust Workspace Members (14 Total: 10 `publish = true`, 4 `publish = false`)

| # | Manifest Path | Package Name | Version Declaration | Effective Version | Axis | Publishable (`crates.io`) | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `src/rust/crates/fathomdb/Cargo.toml` | `fathomdb` | `version.workspace = true` | `0.8.37` | Axis W | `true` | Lower-level Rust engine facade |
| 2 | `src/rust/crates/fathomdb-cli/Cargo.toml` | `fathomdb-cli` | `version.workspace = true` | `0.8.37` | Axis W | `true` | `fathomdb` CLI binary |
| 3 | `src/rust/crates/fathomdb-embedder/Cargo.toml` | `fathomdb-embedder` | `version.workspace = true` | `0.8.37` | Axis W | `true` | Default Candle embedder & reranker |
| 4 | `src/rust/crates/fathomdb-embedder-api/Cargo.toml` | `fathomdb-embedder-api` | `version = "0.8.0"` | `0.8.0` | **Axis E** | `true` | **Exception 1:** independent semver trait contract |
| 5 | `src/rust/crates/fathomdb-engine/Cargo.toml` | `fathomdb-engine` | `version.workspace = true` | `0.8.37` | Axis W | `true` | Core engine & Path A packed-BLOB storage |
| 6 | `src/rust/crates/fathomdb-mcp/Cargo.toml` | `fathomdb-mcp` | `version.workspace = true` | `0.8.37` | Axis W | `true` | MCP server binary & library |
| 7 | `src/rust/crates/fathomdb-query/Cargo.toml` | `fathomdb-query` | `version.workspace = true` | `0.8.37` | Axis W | `true` | Query planner, filter AST, RRF & grouping |
| 8 | `src/rust/crates/fathomdb-schema/Cargo.toml` | `fathomdb-schema` | `version.workspace = true` | `0.8.37` | Axis W | `true` | Canonical Schema `41` manifest & migrations |
| 9 | `src/rust/crates/fathomdb-sdk/Cargo.toml` | `fathomdb-sdk` | `version.workspace = true` | `0.8.37` | Axis W | `true` | Application Rust SDK |
| 10 | `src/rust/crates/fathomdb-vector-simd/Cargo.toml` | `fathomdb-vector-simd` | `version.workspace = true` | `0.8.37` | Axis W | `true` | SIMD binary/SQ8/f32 distance kernels |
| 11 | `src/inspector/Cargo.toml` | `fathomdb-inspector` | `version = "0.3.0"` | `0.3.0` | Private | `false` | **Exception 2:** private Inspector package targeting FathomDB `0.8.37` / Schema `41` |
| 12 | `src/rust/crates/fathomdb-napi/Cargo.toml` | `fathomdb-napi` | `version.workspace = true` | `0.8.37` | Axis W | `false` | Node-API binding crate (shipped via npm platform packages) |
| 13 | `src/rust/crates/fathomdb-py/Cargo.toml` | `fathomdb-py` | `version.workspace = true` | `0.8.37` | Axis W | `false` | PyO3 binding crate (shipped via PyPI `fathomdb` wheel) |
| 14 | `src/rust/crates/fathomdb-tc5-benchmark/Cargo.toml` | `fathomdb-tc5-benchmark` | `version.workspace = true` | `0.8.37` | Axis W | `false` | Internal benchmark crate |

- Root `Cargo.toml` `[workspace.package].version` is `0.8.37`; all 8 Axis-W `[workspace.dependencies]` pins are `0.8.37`; `fathomdb-embedder-api` pin is `0.8.0`.
- `Cargo.lock` aligns all 12 Axis-W workspace crates to `0.8.37`, `fathomdb-embedder-api` to `0.8.0`, and `fathomdb-inspector` to `0.3.0`.
- Standalone `experiments/sdk_drivers/rust/Cargo.lock` aligns all 7 transitive Axis-W local crates to `0.8.37` and `fathomdb-embedder-api` to `0.8.0` (synced in `b23eca398`).
- Excluded workspace directory: `fuzz` (`exclude = ["fuzz"]` in root `Cargo.toml`).

## 2. Python Packages & Runtime Surface (PyPI Lockstep)

| File | Package / Symbol | Version | Lockstep Extras / Notes |
| --- | --- | --- | --- |
| `src/python/pyproject.toml` | `fathomdb` | `0.8.37` | `cli = ["fathomdb-cli==0.8.37"]`, `mcp = ["fathomdb-mcp==0.8.37"]` |
| `src/python/fathomdb/__init__.py` | `__version__` | `0.8.37` | Runtime version checked by `set-version.sh --check-files` |
| `src/python-cli/pyproject.toml` | `fathomdb-cli` | `0.8.37` | Companion CLI binary wheel |
| `src/python-mcp/pyproject.toml` | `fathomdb-mcp` | `0.8.37` | Companion MCP server binary wheel |

## 3. TypeScript & npm Packages (npm Lockstep + Tegra Template)

| File | Package Name | Version | Distribution / Notes |
| --- | --- | --- | --- |
| `src/ts/package.json` | `fathomdb` | `0.8.37` | Thin main npm package (`optionalDependencies` injected at publish time) |
| `src/ts/package-lock.json` | `fathomdb` (top + root `packages[""]`) | `0.8.37` | Synchronized by `set-version.sh` |
| `src/ts/npm/linux-x64-gnu/package.json` | `fathomdb-linux-x64-gnu` | `0.8.37` | Published npm platform binary |
| `src/ts/npm/linux-arm64-gnu/package.json` | `fathomdb-linux-arm64-gnu` | `0.8.37` | Published npm platform binary |
| `src/ts/npm/darwin-x64/package.json` | `fathomdb-darwin-x64` | `0.8.37` | Published npm platform binary |
| `src/ts/npm/darwin-arm64/package.json` | `fathomdb-darwin-arm64` | `0.8.37` | Published npm platform binary |
| `src/ts/npm/win32-x64-msvc/package.json` | `fathomdb-native-win32-x64-msvc` | `0.8.37` | Published npm platform binary |
| `src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` | `fathomdb-linux-arm64-gnu-tegra` | `<OMITTED>` | **Exception 3:** Tegra Pages tarball template |

## 4. Explicit Version Exceptions

1. **`fathomdb-embedder-api` (`src/rust/crates/fathomdb-embedder-api/Cargo.toml`) — stays `0.8.0` (Axis E):**
   - **Reason:** Independent semver trait surface per `dev/design/release.md` (§ Version axes). No trait or API change occurred in `0.8.37`.
   - **Witness:** `bash scripts/release/verify-embedder-api-no-drift.sh` and `bash scripts/set-version.sh --check-files` (`ok: Axis W = 0.8.37; Axis E = 0.8.0`).
2. **`fathomdb-inspector` (`src/inspector/Cargo.toml`) — stays `0.3.0` (`publish = false`):**
   - **Reason:** Private workspace member (`publish = false`) on its own `0.3.0` Inspector archive/display version line. It is not published to crates.io and does not inherit Axis W. Its READMEs and `docs/inspector/**` explicitly separate Inspector version `0.3.0` from the targeted FathomDB engine/schema (`0.8.37`, Schema `41`).
   - **Witness:** `src/inspector/Cargo.toml` (`version = "0.3.0"`, `publish = false`), `src/inspector/{README.md,package/README.md,tools/README.md}`, and `docs/inspector/releases/0.3.0.md` (historical release note preserved).
3. **`src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` (`fathomdb-linux-arm64-gnu-tegra`) — omits `"version"`:**
   - **Reason:** Deliberately omits `"version"` in tracked source (`"//version"` comment in manifest). `scripts/release/build-napi-cuda-tegra.sh` stamps the main `fathomdb` Axis-W version into a staged copy when building the Jetson Orin CUDA tarball for the Tegra Pages route, and the runtime loader refuses mismatched pairs.
   - **Witness:** `src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` (`"//version"` field).

## 5. Intentional Non-`0.8.37` Preservations (Publication Truth & Historical Records)

The following files intentionally retain `0.8.36` (or earlier versions) and were **not** rewritten to `0.8.37`:

- `dev/platform-capabilities.json` (`"release": "0.8.36"`) — tracks the newest published release receipt until `v0.8.37` is actually published.
- `newest published release: 0.8.36` prose across public docs and READMEs — enforced by `scripts/check-public-doc-truth.py` against tracked published release states.
- `scripts/release/tegra-pages-retained.json` (`0.8.36` / `0.8.36+tegra`) — tracks published Tegra Pages artifacts.
- Historical release notes (`docs/release-notes/0.8.31.md` through `docs/release-notes/0.8.36.md`), Inspector release note (`docs/inspector/releases/0.3.0.md`), and historical benchmarks (`docs/benchmarks/index.md` at `0.8.35`).
- Unshipped internal evaluation manifest `experiments/pyproject.toml` (`fathomdb-experiments = "0.8.35"`, private non-published benchmark harness, outside Axis W).
- Historical ADR identifiers and carve-out references (e.g., `ADR-0.8.36` / `H2` / `H3` / `#105`, `ADR-0.8.28`, `ADR-0.8.34`).
