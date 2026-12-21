---
title: FathomDB 0.8.38 Slice 60 — Qualification, Public Docs Sync, and Pre-Publish Hold Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-21
---

# Slice 60 Plan — `QUALIFICATION-DOCS-AND-PREPUBLISH`

## 1. Authority, Baseline & Scope

- **Release & profile:** FathomDB `0.8.38` (Axis W `0.8.38`, Axis E `fathomdb-embedder-api` unchanged at `0.8.0`, `fathomdb-inspector` unchanged at `0.3.0`, Schema `41` unchanged). Ceremony profile: `Full`.
- **Post-Slice-59 code baseline on `dev/0.8.38`:** `c8cbe0ffee6665e572dfb2a30bb1a1d3a780d794` in `/mnt/data/worktrees/fathomdb-0.8.38` (Slices `10`, `20`, `30`, `40`, `50`, `55`, `56`, `57`, `58` [`826e524f6`], `58.5` [`5904daea5`], and `59` [`9f6b6c3ce`] landed and independently approved).
- **Isolated slice worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s60` on branch `feat/0.8.38-s60`, cut from the post-review `dev/0.8.38` tip immediately after this plan is approved and committed, and verified via `bash scripts/preflight.sh --worktree /mnt/data/worktrees/fathomdb-0.8.38-s60 --expect-closed 59 --plan dev/plans/0.8.38/plan.md`. Never edit `/home/coreyt/projects/fathomdb`.
- **Non-negotiable guardrails:**
  - `SCHEMA_VERSION = 41` unchanged (zero DDL/migration).
  - `scripts/governed-surface-pin.json` unchanged (`64` live canonical ops / `107` allowlist / `50` shared error classes / `5` core / `5` `recovery_denylist` / `2` `runtime_controls`).
  - `seq-445` zero retrieval-code scope & `seq-451` `docs/benchmarks/index.md` Track 3 hold notice preserved verbatim.
  - Pre-publication truth boundary: keep `"newest published release: 0.8.37"`, `"Release **0.8.37** is the current published release"`, and `dev/platform-capabilities.json` (`"release": "0.8.37"`) at `0.8.37` until authorized post-tag closeout; NEVER assert `0.8.38` is published; keep `publication_authorized: false`, `pages_publication_authorized: false`, and `published` omitted in `dev/plans/release-state-0.8.38.json`.
  - Zero mocked databases or locks; `$0.00` paid external API spend (`GEMINI_API_KEY` / `GOOGLE_API_KEY` / `OPENAI_API_KEY` unset); zero lingering child processes; zero `v0.8.38` tag push or Pages deployment prior to explicit single-envelope owner authorization.
  - Strict Coordinator edit budget (`AGENTS.md` §7): Coordinator owns only `dev/plans/0.8.38/slice-60/{plan,carbon-review}.md`, `dev/plans/release-state-0.8.38.json`, and `dev/plans/runs/STATUS-0.8.38.md`; all docs/authority/version-bump/script/test edits and qualification runs are delegated to scoped workers in `/mnt/data/worktrees/fathomdb-0.8.38-s60`, strictly serialized (one writer per checkout).

## 2. File Ownership & Blast Radius

| Owner | Scope / Files | Notes |
| --- | --- | --- |
| **Coordinator** (`dev/0.8.38` & serialized single-line flip on `feat/0.8.38-s60`) | `dev/plans/0.8.38/slice-60/{plan,carbon-review}.md`, `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md` | Sets `"public_docs_target_release": "0.8.38"` in `dev/plans/release-state-0.8.38.json` on `feat/0.8.38-s60` once `W60-1`/`W60-2` worker is idle; updates `PREP_COMPLETE_PUBLISH_HELD` and hand-written board summary/row on `dev/0.8.38` after `--no-ff` merge. |
| **Worker (`s60-docs-bump`)** (`feat/0.8.38-s60`) | Internal authority & specs (`dev/design/fathomdb-data-plane-architecture-v2.md`, `dev/design/document-lifecycle.json`, `dev/design/current-owner-authority.json`, `dev/ROADMAP.md`, `dev/plans/README.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, `dev/{acceptance,traceability}.md`, `dev/inspector/**/*.md`), doc scripts (`scripts/check-public-doc-truth.py`, `scripts/generate-public-docs.py`, `scripts/tests/test_generated_public_docs.py`), `CHANGELOG.md`, `mkdocs.yml`, `README.md`, `docs/{index,use-cases,embedder,getting-started/*,install/*,compatibility/*,concepts/*,operations/*,guides/*,reference/*,positions/sdk-parity,inspector/**,generated/*,release-notes/0.8.38}.md`, shipped package/crate/Inspector READMEs (`src/python/README.md`, `src/python-cli/README.md`, `src/python-mcp/README.md`, `src/rust/crates/*/README.md`, `src/ts/README.md`, `src/ts/npm/README.md`, `src/inspector/{README,package/README,tools/README}.md`), and Axis-W version manifests via `scripts/set-version.sh --workspace 0.8.38` (`Cargo.toml`, `Cargo.lock`, `experiments/sdk_drivers/rust/Cargo.lock`, `src/python*/pyproject.toml`, `src/python/fathomdb/__init__.py`, `src/ts/package.json`, `src/ts/package-lock.json`, `src/ts/npm/*/package.json`) | Never edits `dev/plans/release-state-0.8.38.json`, `docs/benchmarks/index.md`, `dev/platform-capabilities.json`, `scripts/governed-surface-pin.json`, `src/rust/crates/fathomdb-embedder-api/Cargo.toml` (`0.8.0`), or `src/inspector/Cargo.toml` (`0.3.0`). |
| **Worker (`s60-qualify`)** (`feat/0.8.38-s60`) | Clean-tree qualification execution (`W60-3`) and durable receipt authoring in `dev/plans/0.8.38/slice-60/status.md` | Runs strictly on committed clean tree; spills caches/logs/fixtures/CUDA targets to `/tmp/fathomdb-s60-*` and cleans up on completion. |
| **Independent Reviewer (`carbon-s60-plan` / `carbon-s60-code`, Gemini Carbon Medium)** | Read-only adversarial review of `slice-60/plan.md` (before worktree cut) and full `feat/0.8.38-s60` diff + `slice-60/status.md` (before merge) | Zero file writes; emits ranked `P0`/`P1`/`P2`/`Nit` findings + remediations until `APPROVE`. |

## 3. Workstreams & Falsifiable Acceptance Criteria

### `W60-1` — Public Docs & Internal Authority Sync

1. **Internal architecture & design lifecycle reconciliation:**
   - Update `dev/design/fathomdb-data-plane-architecture-v2.md`: set `target_release: 0.8.38`, refresh `last_reconciled` with exact source-verified counts (`14` workspace members, Schema `41` Path A live, `40` `TABLE_MANIFEST` tables, `20` vis-trigger tables / `60` triggers, `64` governed ops / `107` allowlist, `50` shared error classes, and **`63` governed `fathomdb` facade types** per `GOVERNED_SURFACE_ALLOWLIST` in `src/rust/crates/fathomdb/tests/governed_surface.rs` and `dev/interfaces/rust.md:34` — `+WalReplicationMode`, `+EngineStatus`), update prose counts (`63 -> 64`, `105 -> 107`, `49 -> 50`, `61 -> 63`), and add a concise `## 0.8.38 data-plane additions` section covering cross-process `Engine::open_readonly` & dual-lockfile coexistence (`ADR #108`), Stage 1 `Engine::backup` + opt-in `WalReplicationMode::ExternalLitestream` reconciled with `ExplicitMaintenance` GDPR erasure (`ADR #109`), coordinated post-`drain()` / bulk-ingest WAL checkpoints (`ADR #109`), `fathomdb-inspector` `0.8.38` read-only/WAL parity, and Slice `58` remediations (`seq-451`).
   - Update `dev/design/document-lifecycle.json`: advance `"release"` to `"current:0.8.38"` for documents modified for `0.8.38` (`dev/design/fathomdb-data-plane-architecture-v2.md`, `dev/design/mcp-adapter/design.md`, `dev/design/mcp-adapter/requirements.md`, `dev/design/explicit-maintenance-erasure/contract.md`, `dev/design/explicit-maintenance-erasure/production-design.md`); leave unmodified documents (e.g., `rust-vec-path-a-design.md` at `current:0.8.37`, `actuation.md` at `current:0.8.32`) accurate.
   - Update `dev/design/current-owner-authority.json`: wire `dev/adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md`, `dev/adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md`, and verified existing implementation witnesses (`src/rust/crates/fathomdb-engine/src/open.rs`, `src/rust/crates/fathomdb-engine/src/status.rs`, `src/rust/crates/fathomdb-engine/src/wal_runtime.rs`, `src/rust/crates/fathomdb-engine/tests/slice20_open_readonly_locking.rs`, `src/rust/crates/fathomdb-engine/tests/slice40_stage1_replication_gdpr.rs`, `src/rust/crates/fathomdb-engine/tests/slice50_coordinated_wal_checkpoints.rs`, plus `src/rust/crates/fathomdb-mcp/tests/readonly.rs` and `src/rust/crates/fathomdb-mcp/tests/probe_3b_readonly_coexistence.rs` for `mcp-adapter/{design,requirements}.md`) into affected current owner profiles (`fathomdb-data-plane-architecture-v2.md`, `engine.md`, `errors.md`, `bindings.md`, `explicit-maintenance-erasure/{contract,production-design}.md`, `mcp-adapter/{design,requirements}.md`), keeping all arrays strictly lexicographically sorted and deduplicated per `scripts/check-design-lifecycle.py:240,266`. Reconcile any remaining `0.8.38` traceability/roadmap/inspector-dev references in `dev/{acceptance,traceability,ROADMAP}.md`, `dev/plans/{README,0.8.20-0.9.0-PROGRAM-SEQUENCING}.md`, and `dev/inspector/**/*.md`. Validate with `python3 scripts/check-design-lifecycle.py`, `python3 scripts/check-architecture-authority.py`, and `python3 scripts/check-traceability-contracts.py`.
2. **Doc-truth & generated-docs scripts:**
   - Add `"0.8.38": 41` to `RELEASE_SCHEMAS` in `scripts/check-public-doc-truth.py:64`.
   - Update `SOURCE_URL` in `scripts/generate-public-docs.py:18` from `release/0.8.37/` to `release/0.8.38/` and update the matching assertion in `scripts/tests/test_generated_public_docs.py:66`.
   - Run `python3 scripts/generate-public-docs.py --write` to regenerate `docs/generated/sdk-operation-map.md` (`64` governed ops incl. `engine.open_readonly`) and `docs/generated/contributor-map.md`, then confirm `python3 scripts/generate-public-docs.py --check` exits `0`.
3. **Changelog, release notes & public docs:**
   - Add `## 0.8.38 — 2026-12-21` to `CHANGELOG.md` explicitly stating that registry publication remains pending (no `v0.8.38` tag or run IDs fabricated), summarizing Added/Changed/Fixed items. Because `0.8.38` removes zero public symbols, omit an empty `### Removed` heading under `## 0.8.38` and keep all historical `### Removed` entries intact (`AC-050c` / `scripts/security/check_removal_changelog.py`).
   - Author `docs/release-notes/0.8.38.md` and register `- 0.8.38: release-notes/0.8.38.md` at the top of `Release Notes:` in `mkdocs.yml`. Explicitly state `0.8.38` is prepared / pending registry publication (keeping `newest published release: 0.8.37`), covering:
     - Cross-process `Engine::open_readonly` / `openReadonly` + dual-lockfile (`<db>.lock` / never-unlinked `<db>.rlock`) coexistence across Linux/macOS/Windows, `0555` RO-dir `immutable=1` fallback, live out-of-process CLI `doctor safe-export` & RO `doctor` verbs, read-only `fathomdb-mcp` (`SC-10`/`SC-11`), and `EngineError::ReadOnly` / `ErrorKind::ReadOnly` (`64` governed ops / `50` shared error classes).
     - Stage 1 single-writer replication: Path B formalized `Engine::backup` (`VACUUM INTO` + `.sha256` + `doctor verify-export`) and Path A opt-in `WalReplicationMode::ExternalLitestream` (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, universal `wal_autocheckpoint = 0` on writer + runtime workers, fail-closed `ExplicitMaintenance` GDPR reconciliation, and `stat("-wal")` health gauge).
     - Coordinated post-`drain()` and outer-loop bulk-ingest WAL checkpoints (`PRAGMA wal_autocheckpoint = 1000`, non-blocking `PASSIVE` + unpinned-only `busy_timeout(0)` `RESTART`), safe under concurrent `open_readonly` readers and `ExternalLitestream`.
     - `fathomdb-inspector` (`0.3.0`, targeting FathomDB `0.8.38` / Schema `41`) full `open_readonly` live-writer & `0555`/snapshot coexistence, zero raw-FD header probe, WAL health telemetry UI, and live backup vs fail-closed export exclusion.
     - Slice `58` adversarial & incoming `0.8.35`–`0.8.37` audit remediations (`seq-451`, including Track 3 benchmark hold).
   - Update all affected public docs (`docs/{index,use-cases,embedder,getting-started/*,install/*,compatibility/*,concepts/*,operations/*,guides/*,reference/*,positions/sdk-parity,inspector/**}.md`), root `README.md`, and every shipped package/crate/Inspector README (`src/python/README.md`, `src/python-cli/README.md`, `src/python-mcp/README.md`, `src/rust/crates/*/README.md`, `src/ts/README.md`, `src/ts/npm/README.md`, `src/inspector/{README,package/README,tools/README}.md`) so:
     - Every `PUBLIC_DOCS` file in `scripts/check-public-doc-truth.py` references target `0.8.38` accurately without claiming `0.8.38` is published.
     - `docs/{operations,compatibility,concepts,guides,reference}/` accurately document `open_readonly`, `ErrorKind::ReadOnly` (`50` error classes), `WalReplicationMode`, coordinated WAL checkpoints, `doctor` live RO verbs vs offline exit `71`, `fathomdb-mcp` `SC-10`/`SC-11`, and `fathomdb-inspector` `0.8.38` parity.
     - `src/python-mcp/README.md` and `src/rust/crates/fathomdb-mcp/README.md` document `SC-01`–`SC-11` and live `open_readonly` coexistence; `src/python-cli/README.md` and `src/rust/crates/fathomdb-cli/README.md` document live `doctor safe-export` and RO `doctor` coexistence; `src/inspector/{README,package/README,tools/README}.md` and `docs/inspector/**` update `"targets FathomDB 0.8.37"` / `"FathomDB 0.8.37 Engine source"` to `0.8.38` (retaining Inspector package version `0.3.0`).
     - Every target install pin & `blob/release/0.8.38/` link matches `0.8.38` while preserving `newest published release: 0.8.37`, `Release **0.8.37** is the current published release`, `dev/platform-capabilities.json` (`0.8.37`), and `docs/benchmarks/index.md` Track 3 hold notice (`seq-451`) verbatim.
4. **Coordinator state-file flip (serialized after worker finishes `W60-1` + `W60-2`):**
   - Coordinator adds `"public_docs_target_release": "0.8.38"` to `dev/plans/release-state-0.8.38.json` on `feat/0.8.38-s60` (keeping `publication_authorized: false`, `pages_publication_authorized: false`, and `published` omitted).

### `W60-2` — Axis-W Version Bump & Pre-CI Version-Pin Audit

1. Run `bash scripts/set-version.sh --workspace 0.8.38`.
2. Run `cargo update --workspace --offline` (only if `Cargo.lock` requires refresh) and verify `bash scripts/set-version.sh --check-files` exits `0`.
3. Explicitly verify the version inventory:
   - Axis W (`0.8.38`): root `Cargo.toml` (`[workspace.package]` + Axis-W `[workspace.dependencies]`), `Cargo.lock`, `experiments/sdk_drivers/rust/Cargo.lock`, `src/python/pyproject.toml` (including `[cli]` and `[mcp]` extras), `src/python-cli/pyproject.toml`, `src/python-mcp/pyproject.toml`, `src/python/fathomdb/__init__.py`, `src/ts/package.json`, `src/ts/package-lock.json`, and all 5 `src/ts/npm/*/package.json`.
   - Intentional exceptions preserved: Axis E `src/rust/crates/fathomdb-embedder-api/Cargo.toml` remains `0.8.0`; `src/inspector/Cargo.toml` remains `0.3.0` (`publish = false`); `src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` omits `version` intentionally.
4. Run all pre-CI doc, pin, contract, and surface validators (after Coordinator sets `"public_docs_target_release": "0.8.38"`):
   - `python3 scripts/release/check-version-pins.py --version 0.8.38 --expected-published 0.8.37` -> exit `0`
   - `git grep -n '0\.8\.37' -- README.md src/ docs/ mkdocs.yml` -> audit every residual occurrence to confirm only intentional `"newest published release: 0.8.37"` / `"Release **0.8.37** is the current published release"` banners, `docs/release-notes/0.8.37.md`, historical notes, or `mkdocs.yml` historical nav entry remain
   - `python3 scripts/check-public-doc-truth.py` -> exit `0`
   - `python3 scripts/check-release-contract-truth.py` -> exit `0`
   - `python3 scripts/check-design-lifecycle.py` -> exit `0`
   - `python3 scripts/check-architecture-authority.py` -> exit `0`
   - `python3 scripts/check-traceability-contracts.py` -> exit `0`
   - `python3 scripts/generate-public-docs.py --check` -> exit `0`
   - `python3 -m unittest scripts/tests/test_generated_public_docs.py scripts/tests/test_check_version_pins.py` -> exit `0`
   - `bash scripts/agent-lint-md.sh` -> exit `0`
   - `bash scripts/agent-lint-docs.sh` -> exit `0`
   - `bash scripts/check-release-state-views.sh` -> exit `0`
   - `python3 scripts/check-sdk-surface-parity.py` -> exit `0` (`64` live ops / `107` allowlist)
   - `bash scripts/check-governed-surface-pin.sh` -> exit `0`
   - `mkdocs build --strict` -> exit `0`
5. Commit `W60-1` + `W60-2` cleanly on `feat/0.8.38-s60` so every qualification gate in `W60-3` executes on a **100% clean committed tree**.

### `W60-3` — Clean-Tree Local Qualification & Tier 3/4 Hardware Checks

Before running gates, provision checkout-owned tools inside `/mnt/data/worktrees/fathomdb-0.8.38-s60`:

- `bash scripts/setup-python-owned.sh --provision` (verifying noneditable `0.8.38` wheel installed into checkout `.venv` and `.cache/agent/python-native.json` receipt valid).
- `npm ci --offline` (or `npm ci` if cache misses) at repo root, and `(cd src/ts && (npm ci --offline || npm ci) && npm run build:native:debug && npm run build:native)`.
- Preserve `$HOME/.local/bin` and `$HOME/.cargo/bin` on `PATH` alongside `$PWD/.venv/bin:$PWD/target/debug`; set `NPM_CONFIG_CACHE=/tmp/fathomdb-s60-npm-cache`; unset `GEMINI_API_KEY`, `GOOGLE_API_KEY`, `OPENAI_API_KEY`, `FATHOMDB_NAPI_PREBUILT_DEBUG`, and `FATHOMDB_SKIP_NETWORK_TESTS`.

Execute and record exact commands, exit codes, and counts in `dev/plans/0.8.38/slice-60/status.md` (written ONLY after all clean-tree gates complete):

1. **Local release dry-run:**
   - `bash scripts/release/local-dry-run.sh` (Steps 1–5: `verify-release-gates.sh`, live `crates.io` `verify-embedder-api-no-drift.sh`, `cargo build --release --workspace`, leaf `cargo package --no-verify`, leaf `cargo publish --dry-run --no-verify`). Note: try sandboxed first; if Step 2 needs crates.io egress, run unconfined single-binary `bash scripts/release/local-dry-run.sh`.
2. **Full workspace gate:**
   - `NPM_CONFIG_CACHE=/tmp/fathomdb-s60-npm-cache PATH="$PWD/.venv/bin:$PWD/target/debug:$HOME/.local/bin:$HOME/.cargo/bin:$PATH" ./scripts/agent-verify.sh` -> exit `0` (rerun strict unconfined ONLY if `AC-036` `strace` hits sandbox `PTRACE_TRACEME`). Account for every skipped suite honestly.
3. **Long-run, release `perf_gates`, `mkdocs --strict`, 2-core stress & Inspector `local-ci.sh`:**
   - `PATH="$PWD/.venv/bin:$PWD/target/debug:$HOME/.local/bin:$HOME/.cargo/bin:$PATH" AGENT_LONG=1 ./scripts/check.sh` (verifying `0` failures across all non-`perf_gates` `AGENT_LONG=1` workspace targets including `AC-021` 60 s window and `AC-059b` ~1,000-iter cursor race; if unoptimized debug `perf_gates` exceeds `--release` wall-clock budgets and exits `101` at `scripts/check.sh:8` as documented in Slice 59, record transparently and verify the release `perf_gates` control + remaining `check.sh` tail steps below).
   - `AGENT_LONG=1 cargo test --release --locked --offline -p fathomdb-engine --features test-hooks --test perf_gates -- --nocapture --test-threads=1` -> exit `0` (`17/17` passed).
   - `python3 -m compileall -q src/python/fathomdb src/python/tests`, `(cd src/ts && npm run typecheck)`, and `mkdocs build --strict` -> all exit `0`.
   - `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` -> exit `0` (`2` iterations × `8` targets on `cpus=0,1`).
   - Clean-tree `fathomdb-inspector` `local-ci.sh`: stage the 6 Inspector fixtures under `/tmp/fathomdb-s60-inspector-fixtures`, set `CARGO_TARGET_DIR=/tmp/fathomdb-s60-inspector-target`, and run `INSPECTOR_FIXTURE_DIR=/tmp/fathomdb-s60-inspector-fixtures CARGO_TARGET_DIR=/tmp/fathomdb-s60-inspector-target bash src/inspector/tools/local-ci.sh --scoped --base HEAD` -> exit `0` (`91/91` installed browser tests PASS; bypass sandbox only if `Xvfb` hits `/tmp/.X11-unix` bind restriction).
4. **Tier 3 & Tier 4 Hardware Qualification (`memex-consumer-test-plan.md` `MTP-G1`–`MTP-G3`):**
   - **Tier 3 (local `windchill3` single-GPU RTX 3090 GPU0, CUDA `12.6`, never altering `/usr/local/cuda` or NVIDIA driver):**
     - Serialize GPU access under `flock /tmp/fathomdb-gpu.lock` with explicit single-GPU environment: `FATHOMDB_REQUIRE_LIVE=1 FATHOMDB_EMBED_DEVICE=cuda:0 FATHOMDB_RERANK_DEVICE=cuda:0 CUDA_DEVICE_ORDER=PCI_BUS_ID CUDA_VISIBLE_DEVICES=GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b CUDA_PATH=/usr/local/cuda-12.6 LIBRARY_PATH=/usr/local/cuda-12.6/targets/x86_64-linux/lib LD_LIBRARY_PATH=/usr/local/cuda-12.6/lib64 CUDA_COMPUTE_CAP=75 CARGO_TARGET_DIR=/tmp/fathomdb-s60-cuda-target`.
     - Run live `x86_64` CUDA Rust tests (non-vacuous via `FATHOMDB_REQUIRE_LIVE=1`):
       - `cargo test --release --locked --offline -p fathomdb-embedder --features embed-cuda,rerank-cuda --test slice31_cuda_library_major -- --nocapture --test-threads=1`
       - `cargo test --release --locked --offline -p fathomdb-embedder --features embed-cuda,rerank-cuda --lib ce_windows -- --nocapture --test-threads=1`
       - `cargo test --release --locked --offline -p fathomdb-engine --features embed-cuda,rerank-cuda,operator --test slice31_cuda_pool_x86 --test slice45_gpu_backup_compact -- --nocapture --test-threads=1`
       - `cargo test --release --locked --offline -p fathomdb-engine --features embed-cuda,rerank-cuda --lib rerank::tests -- --nocapture --test-threads=1`
     - Build a scratch CUDA+CE Python wheel from `src/python` (`(cd src/python && "$OLDPWD/.venv/bin/python" -m maturin build --release --locked --out /tmp/fathomdb-s60-cuda-wheels --features pyo3/extension-module,embed-cuda,rerank-cuda)`) installed into an isolated scratch venv `/tmp/fathomdb-s60-cuda-venv` (never mutating the checkout's canonical `.venv` or working tree!) and execute a real Python `MTP-G1`–`MTP-G3` probe on RTX 3090 GPU0 using the offline model caches (`~/.cache/fathomdb/embedders/` and `~/.cache/fathomdb/reranker/`):
       - `MTP-G1`: device policy (`auto`, `cpu`, `cuda:0`, invalid `cuda:99` / `"bogus"` fail-closed `EmbedDevicePolicyError` / `RerankerDevicePolicyError`), `OpenReport` truth (`cuda_compiled=True`, `reranker_compiled=True`, `rerank_available=True`, `embedder_device_resolution`, `reranker_device_resolution`, `visible_cuda_devices`).
       - `MTP-G2`: idle `release_models()` + clean reload of `fathomdb.rerank()` without breaking an open `Engine`'s embedder, plus concurrent `release_models()` vs active `rerank()` `OverloadedError` check.
       - `MTP-G3`: CPU vs RTX 3090 CUDA hybrid+CE ranking parity (top-K equivalence and score tolerance) on a real FathomDB `0.8.38` database.
   - **Tier 4 (Jetson Orin `10.83.10.13` `+tegra`):**
     - Run read-only `bash scripts/check-tegra-pool-registry-build.sh --resolve-only` (verifying `cudarc-fathomdb 0.21.0` and `candle-*-fathomdb 0.13.0` crates.io resolution with zero upstream leaks).
     - Perform non-mutating read-only reachability check of Jetson Orin runner (`gh api` runner status for `jetson-fathomdb` / non-mutating SSH probe to `10.83.10.13` if reachable). Per `dev/agent-memory/hardware-and-host-notes.md` and `release-and-packaging-traps.md`, do **not** start/mutate stopped runners or trigger `jetson-tegra-cuda-evidence.yml` `publish_to_pages=true` prior to owner authorization; honestly record Jetson Orin availability and defer live `+tegra` wheel build/qualification to the authorized release workflow (`jetson-tegra-cuda-evidence.yml`) when the runner is intentionally stopped at idle.
5. **Hygiene & Receipt:**
   - Clean up `/tmp/fathomdb-s60-*`, verify zero lingering child processes, write `dev/plans/0.8.38/slice-60/status.md`, re-run `bash scripts/agent-lint-md.sh` and `bash scripts/check-release-state-views.sh`, and commit `status.md` on `feat/0.8.38-s60`.

### `W60-4` — Independent Adversarial Code Review, Merge & Release-State Update

1. Spawn independent read-only Gemini Carbon (Medium) reviewer (`carbon-s60-code`) on the complete `dev/0.8.38..feat/0.8.38-s60` diff and `dev/plans/0.8.38/slice-60/status.md`.
2. Remediate all `P0`/`P1` (and agreed `P2`) findings in `/mnt/data/worktrees/fathomdb-0.8.38-s60` via strict re-verification and re-submit until `APPROVE` (bounded by `FIX-n <= 4`). Record full review ledger in `dev/plans/0.8.38/slice-60/carbon-review.md`.
3. Merge `feat/0.8.38-s60` into `dev/0.8.38` using `--no-ff`, prune `/mnt/data/worktrees/fathomdb-0.8.38-s60` and delete local branch `feat/0.8.38-s60` (once clean and merged).
4. Update `dev/plans/release-state-0.8.38.json` (Slice `60` status `"PREP_COMPLETE_PUBLISH_HELD"`, `"sha"`, `"public_docs_target_release": "0.8.38"`, `"publish_gate": { "status": "PREP_COMPLETE_PUBLISH_HELD", "publication_authorized": false, ... }`, `"release_readiness": { "status": "PREP_COMPLETE_PUBLISH_HELD", "publication_authorized": false, "pages_publication_authorized": false }`, keeping `remaining_ladder: [60]`, `next_slice: 60`, and `published` omitted), re-render generated views in `STATUS-0.8.38.md` and `plan.md`, update the hand-written Slice `60` ladder row (`STATUS-0.8.38.md:34`) and hand-written summary prose (`STATUS-0.8.38.md:17`), verify `bash scripts/check-release-state-views.sh`, `bash scripts/check-board-currency.sh --tip HEAD`, `python3 scripts/check-release-contract-truth.py`, `bash scripts/agent-lint-md.sh`, and `python3 scripts/check-public-doc-truth.py` all exit `0`, and commit on `dev/0.8.38`.

### `W60-5` — Pre-Publish Control-Plane Preflight, Hosted CI Qualification & HARD-STOP

All unsandboxed `git`/`gh` commands MUST be single-binary and prefix-matchable (`AGENTS.md` §11, `$release-publish-gate` §3). Never force-push; never hand-craft `PATCH orgs/fathomadb/actions/runner-groups/3`; never run `git fetch --depth=1`.

1. **Read-only Trusted Publisher, Registry & Runner-Group Preflight:**
   - Confirm zero new crates, PyPI packages, or npm packages added in `0.8.38` (`10` crates.io crates, `3` PyPI projects, `6` npm packages + `fathomdb-inspector` GitHub Release tarball).
   - Inspect live registries read-only (`crates.io` `fathomdb` / `fathomdb-sdk` / `fathomdb-mcp`, PyPI `fathomdb` / `fathomdb-cli` / `fathomdb-mcp`, npm `fathomdb` `dist-tags` confirming `latest = 0.8.37` and noting the `promote-npm-latest` OIDC access audit item from `release-and-packaging-traps.md`).
   - Inspect GitHub repo environments (`pypi`, `crates-io`, `npm`, `cuda-unmerged-preflight`) and org runner group `3` (`fathomdb-gpu-release`) read-only via `gh api` (zero mutations).
2. **Hosted 5-Platform `ci.yml` + `security-audit.yml` Qualification on `release/0.8.38`:**
   - Push explicit branch refs `HEAD:refs/heads/dev/0.8.38` and `HEAD:refs/heads/release/0.8.38` (branch pushes per `AGENTS.md` §11; never touching `main`, never opening an ad-hoc PR, and never pushing a `v0.8.38` tag).
   - Dispatch `.github/workflows/ci.yml` on `release/0.8.38` with `-f candidate_sha=<full-40-hex-lowercase-sha>` (`release_qualification=true` full 5-platform matrix across Linux x64/arm64, macOS x64/arm64, Windows x64) and `.github/workflows/security-audit.yml` on `release/0.8.38`.
   - Because GitHub Code Scanning Default Setup (`CodeQL`) triggers only on `push` / `pull_request` to `main` (never on `release/0.8.38` or `workflow_dispatch`), do **not** push to `main` or open an ad-hoc PR pre-hold; explicitly gate `main` `ci.yml` + Default Setup `CodeQL` in the post-authorization envelope before pushing `v0.8.38`. Verify `docs-pages.yml` remains un-deployed (`pages_publication_authorized: false`).
   - Wait for hosted workflows to reach terminal conclusion (respecting <=15 min watchdog/ETA cadence). If any cross-OS CI failure surfaces, remediate via clean TDD + Carbon review and re-qualify.
3. **HARD-STOP AT PRE-PUBLISH GATE:**
   - Update `dev/plans/release-state-0.8.38.json` and `STATUS-0.8.38.md` with exact hosted run IDs and preflight receipts, verify `check-release-state-views.sh` + `check-board-currency.sh --tip HEAD` + `agent-lint-md.sh`, commit cleanly on `dev/0.8.38`, and **STOP BEFORE ANY `v0.8.38` TAG PUSH OR PAGES DEPLOYMENT**.
   - Present the single-envelope HITL release authorization request to the owner per `$release-publish-gate` §3, enumerating the exact post-authorization sequence (merge to `main` + wait for green `main` `ci.yml` + Default Setup `CodeQL` + `docs-pages.yml` skip -> `configure-tag-cuda-route.sh --pre-tag v0.8.38` -> annotated `v0.8.38` tag push -> `configure-tag-cuda-route.sh v0.8.38` + ephemeral GPU runner -> `release.yml` + `jetson-tegra-cuda-evidence.yml` -> live registry/Pages/clean-venv smokes -> post-tag truth flip + `post-release-closeout.sh --apply --prune-merged`).

## 4. Acceptance Criteria Summary

| AC ID | Verification Gate | Required Result |
| --- | --- | --- |
| `AC60-1` | `scripts/set-version.sh --check-files` + `scripts/release/check-version-pins.py --version 0.8.38 --expected-published 0.8.37` + residual `0.8.37` grep audit | Exit `0`; Axis W `0.8.38`, Axis E `0.8.0`, Inspector `0.3.0`; `newest published release: 0.8.37` preserved |
| `AC60-2` | `scripts/check-public-doc-truth.py` + `scripts/check-release-contract-truth.py` + `scripts/check-design-lifecycle.py` + `scripts/check-architecture-authority.py` + `scripts/check-traceability-contracts.py` + `scripts/generate-public-docs.py --check` + `scripts/agent-lint-md.sh` + `scripts/agent-lint-docs.sh` + `mkdocs build --strict` | All exit `0`; `docs/benchmarks/index.md` Track 3 hold intact; `dev/platform-capabilities.json` at `0.8.37` |
| `AC60-3` | `scripts/check-sdk-surface-parity.py` + `scripts/check-governed-surface-pin.sh` | Exit `0`; `64` live ops / `107` allowlist / `50` errors; Schema `41` unchanged |
| `AC60-4` | Clean-tree `scripts/release/local-dry-run.sh` + `./scripts/agent-verify.sh` + `AGENT_LONG=1` (`0` failures across non-`perf_gates` workspace targets incl. `AC-021`/`AC-059b`, exit `0` `17/17` on `--release --test perf_gates`, exit `0` on `compileall`/`tsc`/`mkdocs build --strict`) + `check-low-core-concurrency.sh --iterations 2 --require-taskset` + Inspector `local-ci.sh --scoped --base HEAD` (`91/91`) | Full receipts recorded in `slice-60/status.md`; zero unexplained skips or regressions |
| `AC60-5` | Tier 3 single-GPU RTX 3090 GPU0 (`FATHOMDB_REQUIRE_LIVE=1` Rust CUDA+CE targets + scratch CUDA Python wheel `MTP-G1`–`MTP-G3`) + Tier 4 Jetson Orin read-only probe + `check-tegra-pool-registry-build.sh --resolve-only` | Real GPU receipts recorded; any unavailable hardware recorded honestly |
| `AC60-6` | Independent Gemini Carbon (Medium) plan review + code/verification review + `check-board-currency.sh --tip HEAD` | Both `APPROVE` (`0 P0`, `0 P1`, `0 unresolved P2`) recorded in `slice-60/carbon-review.md`; board currency exit `0` |
| `AC60-7` | Read-only Trusted Publisher / runner-group preflight + hosted 5-platform `ci.yml` (`candidate_sha`) + `security-audit.yml` on `release/0.8.38` + HARD-STOP | Hosted `ci.yml` & `security-audit.yml` green on `release/0.8.38`; `main` `ci.yml` + Default Setup `CodeQL` explicitly gated in post-authorization envelope; `publication_authorized: false`; `pages_publication_authorized: false`; zero `v0.8.38` tag pushed; single-envelope HITL prompt presented |
