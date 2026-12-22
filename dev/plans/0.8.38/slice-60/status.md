# FathomDB 0.8.38 — Slice 60 Status (`QUALIFICATION-DOCS-AND-PREPUBLISH`)

- **Branch / Worktree:** `feat/0.8.38-s60` (`/mnt/data/worktrees/fathomdb-0.8.38-s60`, cut from `dev/0.8.38` @ `32e3524cf`)
- **Qualified Candidate SHA:** `03077bc5c` (`03077bc5c97654bccf9d6347f86d02e330431fab`)
- **Commit Stack on `feat/0.8.38-s60`:**
  - `a8dea1b45` — `chore(release): bump Axis W to 0.8.38 and sync public docs, authority, and version pins` (`W60-1` + `W60-2`)
  - `fd268aa89` — `fix(release): isolate synthetic npm README in verify-release-gates fixture and keep retained 0.8.37+tegra name in runbook`
  - `03077bc5c` — `test(engine): release MTP-E4 WAL pin inside erasure_before_primary_lock_hook to eliminate autonomous cleanup race`
  - `bbd4bc95f` — recorded initial `W60-3` qualification receipts in `dev/plans/0.8.38/slice-60/status.md`
- **Spec:** [`plan.md`](plan.md) (`APPROVED`, Ceremony Profile: `Full`)
- **Hard Guardrails Verified:** `SCHEMA_VERSION = 41` unchanged; `scripts/governed-surface-pin.json` unchanged (`64` live canonical ops / `107` allowlist / `50` shared errors); Axis W `0.8.38`, Axis E `fathomdb-embedder-api` `0.8.0`, `fathomdb-inspector` `0.3.0`; pre-publication truth boundary preserved (`newest published release: 0.8.37`, `dev/platform-capabilities.json` at `0.8.37`, `publication_authorized: false`, `pages_publication_authorized: false`, `published` omitted, zero `v0.8.38` tag pushed, zero Pages deployment); zero mocked databases or locks; `$0.00` external API spend (`GEMINI_API_KEY` / `GOOGLE_API_KEY` / `OPENAI_API_KEY` unset); zero ambient `FATHOMDB_NAPI_PREBUILT_DEBUG` / `FATHOMDB_SKIP_NETWORK_TESTS` overrides during qualification; `/usr/local/cuda` (`12.6`), NVIDIA driver (`580.196.07`), and `jetson-fathomdb` runner untouched; zero lingering child processes; all scratch directories removed.
- **State:** `PUBLISHED_COMPLETE` (`v0.8.38`, `2026-12-22`, tag commit `ecea52b2090882b5fe7fd893110bc7700ed0a536`, tag object `37fe6bc4f00dc59eb539c2f0735d379aca066b0d`; `release.yml` run `51067594498` green on first attempt, Jetson Orin Tegra Pages run `51075630661` `7/7` green, `5/5` local live-registry consumer smokes PASS; ledger `seq-454`, `seq-455`).
- **Publication Receipts:** Authorized (`seq-454`) and live-verified across `crates.io` (`T1`–`T7`, all 10 crates), PyPI (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), npm (`latest = 0.8.38` + 5 platform packages), GitHub Release `v0.8.38` (`27` assets), RTX 3090 CUDA artifact, `fathomdb-inspector` archive, and Jetson Tegra Pages (`fathomdb-0.8.38+tegra-cp310-abi3-linux_aarch64.whl` SHA-256 `c37c8c5e6c1a350e88d9d70c39e2cc5edb170eb5dd67a84a6fa8b98af5f06f98`, `fathomdb-linux-arm64-gnu-tegra-0.8.38.tgz` SHA-256 `8fac65748d235b3203b9ed10b64108d386e45a5dc79acc9c6155dd77c2cec2b2`).

## 1. Pre-Qualification Remediations Surfaced During `W60-3` (`fd268aa89`, `03077bc5c`)

Clean-tree execution of `./scripts/agent-verify.sh` on `a8dea1b45` (`66/68` ran suites passed) and `fd268aa89` (`67/68` ran suites passed) surfaced **3 real defects** that were fixed surgically and committed before the final clean-tree qualification pass on `03077bc5c`:

| # | Commit | Failing Suite | Verified Root Cause | Remediation & Verification |
| --- | --- | --- | --- | --- |
| 1 | `fd268aa89` | `test-release-publish-and-smoke` (`scripts/tests/test_verify_release_gates.sh` test `version-pins(17a)`) | Fixture setup (`cp -R src/ts/npm`) copied `src/ts/npm/README.md` (which accurately carries pre-publish `newest published release: 0.8.37`) without copying `dev/plans/release-state-*.json`, causing `check-version-pins.py` inside the synthetic fixture to default `expected_published = 0.8.38` and fail on `src/ts/npm/README.md:42`. | Removed `$REPO_ROOT/src/ts/npm/README.md` from the synthetic fixture (retaining platform `package.json` manifests) and added test `17c` verifying pre-publish `target != expected_published` with a synthetic `release-state-0.0.1.json`. (`test_verify_release_gates.sh` exit `0`, `17a/17b/17c` PASS.) |
| 2 | `fd268aa89` | `test-tegra-pages-contracts` (`scripts/tests/test_tegra_publication_operator_path.sh`) | `W60-1` removed `0.8.37+tegra` from `docs/operations/tegra-pages-publication.md:7`, failing the dynamic retained-manifest check (`newest_tegra_wheel_version` -> `0.8.37+tegra`). | Restored explicit `0.8.37+tegra` wording ("newest retained wheel `0.8.37+tegra`") without triggering `check-version-pins.py` target install-pin patterns. (`test_tegra_publication_operator_path.sh`, `check-version-pins.py`, `check-public-doc-truth.py`, `agent-lint-docs.sh`, `agent-lint-md.sh`, and `mkdocs build --strict` all exit `0`.) |
| 3 | `03077bc5c` | `test-rust` (`fathomdb-engine` `slice55_almost_escape_hunt::s55_p7_mtp_e1_e2_e4_actuate_correct_forget_purge_and_erasure_retry`) | Under heavy parallel test load, autonomous `fathomdb-physical-cleanup` (100 ms poll loop) woke during `_s55_child_wal_pin` release/reattach and held `engine.physical_service_gate`, causing foreground `engine.erase_source("src-e4")` at line `2105` to receive `ErasureIncomplete { stage: "physical_admission", detail: "the singleton physical cleanup service is already occupied" }`. | Adopted the canonical `slice60_batch_erase_sources.rs` pattern: moved `(pin_child, pin_out)` into `arm_erasure_before_primary_lock_hook_for_test` (releasing after `erase_source` holds `physical_service_gate`), added a bounded 5 s retry loop on `stage == "physical_admission"`, and asserted `pin_slot.is_none()` + `report.completed_pending_erasure == true`. Verified with `cargo fmt --check`, `cargo clippy --all-targets` (default & `operator test-hooks`), `taskset -c 0,1` full `slice55_almost_escape_hunt` (`14/14`), and `test_slice140_test_seam_boundary.py`. |

## 2. Clean-Tree `W60-3` Qualification Matrix (`03077bc5c`)

### Step 0 — Checkout-Owned Provisioning

| Step | Exact Command | Exit Code | Observed Result & Notes |
| --- | --- | --- | --- |
| Python tools & owned `0.8.38` wheel | `bash scripts/setup-python-owned.sh --tools-only` (network for initial `.venv` pip dev tools) + `bash scripts/setup-python-owned.sh --build` (sandboxed on `03077bc5c`) | `0` | Owned `.venv` (CPython `3.12.3`) with `ruff==0.15.17`, `pyright==1.1.410`, `pytest==9.2.0`, `hypothesis==6.177.1`, `maturin==1.16.0`; noneditable wheel `fathomdb-0.8.38-cp310-abi3-manylinux_2_39_x86_64.whl` built (`8.21s`) and installed (`fathomdb.__version__ == 0.8.38`); receipt `.cache/agent/python-native.json` bound to clean `03077bc5c`. |
| Root & TS Node deps + N-API builds | `npm ci --offline` (repo root, pre-populated) + `(cd src/ts && npm ci --offline && npm run build:native:debug && npm run build:native)` | `0` | Root (`88` pkgs) and `src/ts` (`4` pkgs) installed offline; debug and release N-API bindings built cleanly (`1m17s` release); `git status --short` empty. |

### Step 1 — Local Release Dry-Run

| Step | Exact Command | Exit Code | Observed Result & Notes |
| --- | --- | --- | --- |
| Local release dry-run (Steps 1–5) | `bash /mnt/data/worktrees/fathomdb-0.8.38-s60/scripts/release/local-dry-run.sh` (unconfined for Step 2 live `crates.io` query) | `0` | **GREEN:** Step 1/5 `verify-release-gates.sh` (`ok — event=workflow_dispatch, axis-W=0.8.38`); Step 2/5 `verify-embedder-api-no-drift.sh` (`OK — local fathomdb-embedder-api source surface matches published @0.8.0.`); Step 3/5 `cargo build --release --workspace` (`19.74s`); Step 4/5 leaf `cargo package --no-verify` (`4/4` leaves); Step 5/5 leaf `cargo publish --dry-run --no-verify` (`4/4` leaves). |

### Step 2 — Full Workspace Gate (`agent-verify.sh`)

| Step | Exact Command | Exit Code | Observed Result & Notes |
| --- | --- | --- | --- |
| Full workspace gate | `NPM_CONFIG_CACHE=/tmp/fathomdb-s60-npm-cache PATH="$PWD/.venv/bin:$PWD/target/debug:$HOME/.local/bin:$HOME/.cargo/bin:$PATH" ./scripts/agent-verify.sh` (sandboxed, `2566.22s` / `42m46s`) | `0` | `agent-lint` PASS (`skip lint-rust-tegra-pool` on `x86_64`); `agent-typecheck` PASS; `agent-security` PASS (`0 violation(s), 0 blocker(s), 1 downgrade(s)`: `AC-036` PASS sandboxed, `AC-037` live userns environmental downgrade / offline catch PASS, `AC-050a/c` PASS with `47` removals documented); `agent-test.sh`: **`68/70` suites passed (`0` failed, `2` skipped, `0` excluded)**. |

**Accounted Skips in Step 2 (`2 / 70`):**

- `test-surrealdb-competitive-driver` — optional external SurrealDB competitor runtime not installed on host.
- `test-slice45-fuse-enospc-hardlink` — requires root/FUSE `ENOSPC` harness.
- Inside `agent-lint`: `skip lint-rust-tegra-pool: needs aarch64 Linux and a CUDA toolkit at /usr/local/cuda` (host is `x86_64`).

### Step 3 — Long-Run, Release `perf_gates`, `mkdocs --strict`, 2-Core Stress & Inspector `local-ci.sh`

| Step | Exact Command | Exit Code | Observed Result & Notes |
| --- | --- | --- | --- |
| Long-run workspace (`check.sh`, debug) | `PATH="$PWD/.venv/bin:$PWD/target/debug:$HOME/.local/bin:$HOME/.cargo/bin:$PATH" AGENT_LONG=1 ./scripts/check.sh` (`3195.07s`) | `101` (debug `perf_gates` only) | `cargo fmt --check`, `cargo check --workspace`, and every non-`perf_gates` workspace Rust target under `AGENT_LONG=1` (including `AC-021` 60 s window and `AC-059b` ~1,000-iter cursor race) **PASSED (`0` failed)**. Only `-p fathomdb-engine --test perf_gates` failed two `--release` wall-clock latency budgets under unoptimized debug codegen (`15 passed; 2 failed; 8 ignored`): `ac_013_vector_retrieval_latency` (`n=10000 p50=187.28ms > 80ms`, `p99=300ms`) and `ac_081_absolute_read_performance` (`seq=1.081s > 500ms`, `conc=133.23ms > 100ms`, `ratio=8.11x`). |
| Release `perf_gates` control (`AGENT_LONG=1`) | `AGENT_LONG=1 cargo test --release --locked --offline -p fathomdb-engine --features test-hooks --test perf_gates -- --nocapture --test-threads=1` (`392.87s` total; `370.18s` test execution) | `0` | **`17 passed; 0 failed; 7 ignored`** (retired/opt-in `AC-020`/`A.3` diagnostics): `ac_012` (`n=100000 p50=2ms p99=6ms`), `ac_013` (`n=10000 p50=56ms <= 80ms p99=68ms`), `ac_018` (`drain=57ms <= 2000ms`), `ac_019` (`stress_p99=131ms <= 740ms`), `ac_081` (`seq=270.50ms <= 500ms`, `conc=37.73ms <= 100ms`, `ratio=7.17x`). |
| Remaining `check.sh` tail checks | `python3 -m compileall -q src/python/fathomdb src/python/tests && (cd src/ts && npm run typecheck) && PATH="$HOME/.local/bin:$PATH" mkdocs build --strict -d /tmp/fathomdb-s60-mkdocs-site` | `0` | Python bytecode compilation, TS `tsc --noEmit`, and `mkdocs build --strict` (`0.90s`) all exited `0`. |
| 2-core constrained concurrency | `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` (`109.98s`) | `0` | `check-low-core-concurrency: ok (2 iteration(s), 8 target(s), cpus=0,1)` across all 8 engine/MCP targets (`slice41_frozen_read_stability`, `slice40_status_cache`, `slice20_open_readonly_locking`, `slice40_stage1_replication_gdpr`, `slice50_coordinated_wal_checkpoints`, `slice55_almost_escape_hunt`, `slice58_remediation`, `probe_3b_readonly_coexistence`). |
| Inspector fixture staging | `vector-fixture.py` (`vector`, `person`, `study-training`, `study-unseen`, `f06`) + `target/release/examples/fixture .../f06/work scale` + `lexical-deadline-fixture.py` under `/tmp/fathomdb-s60-inspector-fixtures` | `0` | All 6 fixtures (`vector`, `person`, `study-training`, `study-unseen`, `f06` `100k` scale, `lexical-deadline`) staged cleanly sandboxed. |
| Inspector `local-ci.sh` | `INSPECTOR_FIXTURE_DIR=/tmp/fathomdb-s60-inspector-fixtures CARGO_TARGET_DIR=/mnt/data/worktrees/.fathomdb-s60-inspector-target bash src/inspector/tools/local-ci.sh --scoped --base HEAD` (`510.66s` total; `247.96s` installed suite) | `0` | **`local-ci PASS mode=scoped base=HEAD source=03077bc5c97654bccf9d6347f86d02e330431fab`** — **`91/91` installed Chromium/Playwright browser tests PASS** on first unconfined run (including `parity-0838.mjs`). Notes: (1) root SSD `/tmp` had only `8.7G` free so `CARGO_TARGET_DIR` was routed to `/mnt/data/worktrees/.fathomdb-s60-inspector-target` (`334G` free) and removed immediately afterward; (2) sandboxed attempt passed `source`–`extract` and hit expected `Xvfb` `/tmp/.X11-unix` bind restriction on `installed`. |

### Step 4 — Tier 3 & Tier 4 Hardware Qualification

#### Tier 3 — Local `windchill3` Single-GPU RTX 3090 GPU0 (CUDA `12.6`, Driver `580.196.07`)

All GPU runs were serialized under `flock /tmp/fathomdb-gpu.lock` with explicit single-GPU pinning (`FATHOMDB_REQUIRE_LIVE=1 FATHOMDB_EMBED_DEVICE=cuda:0 FATHOMDB_RERANK_DEVICE=cuda:0 CUDA_DEVICE_ORDER=PCI_BUS_ID CUDA_VISIBLE_DEVICES=GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b CUDA_PATH=/usr/local/cuda-12.6 LIBRARY_PATH=/usr/local/cuda-12.6/targets/x86_64-linux/lib LD_LIBRARY_PATH=/usr/local/cuda-12.6/lib64 CUDA_COMPUTE_CAP=75 CARGO_TARGET_DIR=/mnt/data/worktrees/.fathomdb-s60-cuda-target`), executed completely sandboxed without mutating `/usr/local/cuda`, the NVIDIA driver, or the checkout `.venv`.

| Target | Exact Command | Exit Code | Observed Result & Notes |
| --- | --- | --- | --- |
| Rust CUDA 1/4 | `cargo test --release --locked --offline -p fathomdb-embedder --features embed-cuda,rerank-cuda --test slice31_cuda_library_major -- --nocapture --test-threads=1` | `0` | **`6 passed; 0 failed; 1 ignored`** (`1.40s` run, `97.36s` incl. build). |
| Rust CUDA 2/4 | `cargo test --release --locked --offline -p fathomdb-embedder --features embed-cuda,rerank-cuda --lib ce_windows -- --nocapture --test-threads=1` | `0` | **`7 passed; 0 failed; 0 ignored`** (`0.26s` run, `4.84s` total). |
| Rust CUDA 3/4 | `cargo test --release --locked --offline -p fathomdb-engine --features embed-cuda,rerank-cuda,operator --test slice31_cuda_pool_x86 --test slice45_gpu_backup_compact -- --nocapture --test-threads=1` | `0` | `slice31_cuda_pool_x86`: **`1 passed; 0 failed`** (`6.23s`); `slice45_gpu_backup_compact`: **`1 passed; 0 failed`** (`6.35s`) + `1` ignored child helper (`69.42s` total). |
| Rust CUDA 4/4 | `cargo test --release --locked --offline -p fathomdb-engine --features embed-cuda,rerank-cuda --lib rerank::tests -- --nocapture --test-threads=1` | `0` | **`30 passed; 0 failed; 0 ignored`** (`1.36s` run, `44.37s` total). |
| Scratch CUDA+CE Python wheel | `(cd src/python && "$OLDPWD/.venv/bin/python" -m maturin build --release --locked --out /tmp/fathomdb-s60-cuda-wheels --features pyo3/extension-module,embed-cuda,rerank-cuda)` + install into isolated `/tmp/fathomdb-s60-cuda-venv` | `0` | Built `fathomdb-0.8.38-cp310-abi3-manylinux_2_39_x86_64.whl` (`21.6 MB`, `46.14s`) and installed into scratch venv without touching checkout `.venv`. |
| Python `MTP-G1`–`MTP-G3` probe on RTX 3090 GPU0 | `/tmp/fathomdb-s60-cuda-venv/bin/python /tmp/fathomdb-s60-mtp-gpu-probe.py` (`38.33s`, offline caches) | `0` | **`MTP-G1`:** `auto` & `cuda:0` resolved `effective_device.kind == "cuda"` for both embedder and reranker with `cuda_compiled=True`, `reranker_compiled=True`, `rerank_available=True`, `visible_cuda_devices=[(0, "NVIDIA GeForce RTX 3090", "GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b")]`; `cpu` resolved `cpu`/`cpu`; invalid `cuda:99` and `"bogus"` failed closed with `EmbedDevicePolicyError` / `RerankerDevicePolicyError`. **`MTP-G2`:** idle `release_models()` reloaded `fathomdb.rerank()` (`score_delta = 0.0`) without breaking an open `Engine` (`write`/`drain`/`search` returned `["g2-3"]`); concurrent `release_models()` vs active `fathomdb.rerank()` raised `OverloadedError` cleanly (`0` worker errors) followed by clean reload. **`MTP-G3`:** CPU vs RTX 3090 CUDA hybrid+CE (`rerank_depth=10`) across `4` queries on a `20`-document real `0.8.38` DB achieved **`4/4` exact top-5 matches, `4/4` exact top-10 matches, `max_score_delta = 1e-6`**. |

#### Tier 4 — Jetson Orin (`10.83.10.13` `+tegra`) Read-Only Verification

| Check | Exact Command | Exit Code | Observed Result & Notes |
| --- | --- | --- | --- |
| Crates.io Tegra pool resolution | `bash /mnt/data/worktrees/fathomdb-0.8.38-s60/scripts/check-tegra-pool-registry-build.sh --resolve-only` (unconfined for `index.crates.io`) | `0` | **PASS:** resolved `cudarc-fathomdb 0.21.0`, `candle-core-fathomdb 0.13.0`, `candle-nn-fathomdb 0.13.0`, `candle-transformers-fathomdb 0.13.0`, `candle-kernels-fathomdb 0.13.0` from `crates.io` with zero `[patch]` overrides and zero upstream leaks. |
| Self-hosted runner reachability (read-only) | `gh api orgs/fathomadb/actions/runners` + `gh api repos/fathomadb/fathomdb/actions/runners` | `0` | Org runners: `total_count: 0` (ephemeral org GPU runner not started pre-tag). Repo runners: `jetson-fathomdb` (`id: 22`, `os: Linux`, `status: online`, `busy: false`, `version: 2.338.2`, labels `self-hosted, Linux, ARM64, jetson, aarch64`). Per guardrails, runner was not mutated and `jetson-tegra-cuda-evidence.yml` (`publish_to_pages=true`) remains deferred until authorized post-tag release publication. |

## 3. Hygiene & Post-Run Verification

- All temporary caches, Inspector fixtures, scratch CUDA wheels/venvs, and isolated `/mnt/data/worktrees/.fathomdb-s60-*` build targets removed (`ls -d /tmp/fathomdb-s60-* /mnt/data/worktrees/.fathomdb-s60-*` -> `No such file or directory`).
- Process check confirmed zero lingering `fathomdb-inspector`, `fathomdb-mcp`, `Xvfb`, or `chrome-linux64` child processes.
- Checkout `.venv` verified intact (`fathomdb.__version__ == 0.8.38`, `.cache/agent/python-native.json` bound to `03077bc5c`).
- Post-receipt markdown and release-state validators (`bash scripts/agent-lint-md.sh` and `bash scripts/check-release-state-views.sh`) verified exit `0`.
- `03077bc5c` remains the full-gate qualified code/test candidate, `bbd4bc95f` recorded initial `W60-3` receipts, and `FIX-1` is a markdown-only documentation remediation verified with all scoped doc/pin/truth/mkdocs/release-gate validators per `AGENTS.md` §3, ready for `carbon-s60-code` `FIX-1` confirmation.

## 4. `W60-4` Carbon Code Review `FIX-1` Documentation Remediation & Scoped Verification

Markdown-only remediation addressing all `0 P0 / 1 P1 / 2 P2 / 2 Nit` findings from `carbon-s60-code` (zero Rust, Python, TypeScript, script, `release-state-0.8.38.json`, `docs/benchmarks/index.md`, or `dev/platform-capabilities.json` changes):

- **`[P1-1]` `WalReplicationMode::Standard` / `"standard"` / `Standard` canonicalization:** Replaced all non-existent `Local` variant references with `WalReplicationMode::Standard` / `"standard"` / `Standard` across all 18 affected markdown files (`docs/reference/{config,rust-api,rust-sdk,python-api,typescript-api,mcp}.md`, `docs/guides/mcp-server.md`, `docs/concepts/index.md`, `docs/compatibility/index.md`, `docs/operations/index.md`, `docs/release-notes/0.8.38.md`, `CHANGELOG.md`, `dev/design/fathomdb-data-plane-architecture-v2.md`, `src/python/README.md`, `src/ts/README.md`, `src/rust/crates/{fathomdb,fathomdb-engine,fathomdb-mcp}/README.md`).
- **`[P2-1]` `docs/inspector/**` Slice 58-b (`5904daea5`) `Engine::open_readonly` reconciliation:** Reconciled `docs/inspector/operations/index.md`, `docs/inspector/ROADMAP.md`, `docs/inspector/reference/index.md`, and `docs/inspector/releases/0.3.0.md` (retaining Inspector `0.3.0`, targeting FathomDB `0.8.38` / Schema `41` without claiming publication) on mutation-free `Engine::open_readonly` attachment, live writer + nonempty `-wal` coexistence via shared `<db>.rlock`, clean lockfile-free snapshot / `0555` RO directory `immutable=1` support, zero background writer/projection/cleanup workers, live `database_backup` vs. fail-closed `database_export` / offline exclusive maintenance when `.lock` is held, raw external SQLite writer exclusion, and per-request committed snapshots rather than one frozen forensic session image.
- **`[P2-2]` `docs/reference/mcp.md` parity with `dev/interfaces/mcp.md`:** Synced `telemetry_dir` (`SC-11` restriction), `wal_replication_mode` (`"standard"` default + `SC-09`/`SC-10`), `SC-09` (`create: true` + `"external_litestream"` refusal), and `HostedStorePolicy::with_wal_replication_mode(WalReplicationMode)` under `SC-10`.
- **`[Nit-1]` `docs/reference/cli.md` read-only `doctor` list:** Included `` `status` `` in the 9 read-only database `doctor` verbs routed via `Engine::open_readonly` (and separated direct ledger read `migration-history`).
- **`[Nit-2]` `dev/plans/0.8.38/slice-60/status.md`:** Removed pre-commit phrasing and recorded this scoped `FIX-1` verification table.

| Validator | Exact Command | Exit Code | Observed Result |
| --- | --- | --- | --- |
| `WalReplicationMode` residual check | `git grep` for deprecated `Local` WAL replication variant across `CHANGELOG.md README.md docs/ dev/ src/` | `0` | Zero `WalReplicationMode` deprecated-variant matches across the repo (only unrelated Qdrant comparison prose and non-WAL test fixtures). |
| Version file pins | `bash scripts/set-version.sh --check-files` | `0` | `ok: Axis W = 0.8.38; Axis E = 0.8.0` |
| Release version pins | `python3 scripts/release/check-version-pins.py --version 0.8.38 --expected-published 0.8.37` | `0` | `OK check-version-pins: 70 file(s) clean for target=0.8.38 (expected_published=0.8.37)` |
| Public doc truth | `python3 scripts/check-public-doc-truth.py` | `0` | `ok    public-doc-truth: documentation target 0.8.38; newest published receipt 0.8.37` |
| Release contract truth | `python3 scripts/check-release-contract-truth.py` | `0` | `ok    release-contract-truth: 0.8.38 has 5 release-ready native triples` |
| Design lifecycle | `python3 scripts/check-design-lifecycle.py` | `0` | `ok    design-lifecycle: 35 documents` |
| Architecture authority | `python3 scripts/check-architecture-authority.py` | `0` | `ok    architecture-authority: dev/design/fathomdb-data-plane-architecture-v2.md` |
| Traceability contracts | `python3 scripts/check-traceability-contracts.py` | `0` | `ok    traceability-contracts` |
| Generated public docs | `python3 scripts/generate-public-docs.py --check` | `0` | `generated documentation: current` |
| Removal changelog (`AC-050c`) | `bash scripts/security/check-removal-changelog.sh` | `0` | `AC-050c OK: 47 removals all documented.` |
| Markdown lint | `bash scripts/agent-lint-md.sh` | `0` | Pass across all tracked non-`docs/` markdown + plans/design/findings/anchor checks. |
| Public docs lint | `bash scripts/agent-lint-docs.sh` | `0` | Pass across `docs/` markdownlint + lychee link checks. |
| Release-state views | `bash scripts/check-release-state-views.sh` | `0` | `ok    check-release-state-views: 21 generated block(s) across 17 release-state file(s) match their render` |
| MkDocs strict build | `PATH="$HOME/.local/bin:$PATH" mkdocs build --strict -d /tmp/fathomdb-s60-fix1-mkdocs && rm -rf /tmp/fathomdb-s60-fix1-mkdocs` | `0` | `Documentation built in 0.74 seconds` (scratch output deleted). |

## Hosted 5-Platform CI Run `50925929460` Remediation (`61cd35aed`, Merged at `ba7e02fac`)

Hosted 5-platform `ci.yml` Run `50925929460` on `ebc4c2b00` passed all 5 native platform runtime validations (`linux-x64-gnu`, `linux-arm64-gnu`, `darwin-x64`, `darwin-arm64`, `win32-x64-msvc`) and `24/28` jobs, failing only on 4 test-harness checks (zero production defects). Commit `61cd35aed` (`4` test files, `+47/-7` lines; independent Gemini Carbon Medium `APPROVE` `0/0/0/0` + `1` outside-diff nit, merged `--no-ff` onto `dev/0.8.38` at `ba7e02fac`) remediated all 4 checks:

| Gate / Target | Exact Command | Exit Code | Observed Result |
| --- | --- | --- | --- |
| `verify-heavy-slices` FUSE ENOSPC test | `python3 -m py_compile scripts/tests/test_slice45_fuse_enospc_hardlink.py` + `ruff check` | `0` | Allows solely intentionally never-unlinked 0-byte `imported.sqlite.rlock` (`ADR-0.8.38 #108` Spike A `A4`); zero other leftovers. |
| `verify-rust-shard (2)` CLI migration test | `cargo nextest run --locked --offline -p fathomdb-cli --test slice57_migrate_recover_e2e` + `cargo test` | `0` | `3 passed` under both `nextest` and `cargo test` (`RuntimeSqliteMode::Performance` configured before raw `rusqlite::Connection::open`). |
| `verify-rust-shard (2)` Inspector parity | `cargo nextest run --locked --offline -p fathomdb-inspector parity_0838_tests` + `cargo test -- --test-threads=1` | `0` | `6 passed, 2 ignored` under both `nextest` and `cargo test` (`RuntimeSqliteMode::Diagnostics` configured in `scenario_1`–`scenario_6`); full `cargo nextest run --locked --offline -p fathomdb-inspector` exit `0`. |
| `windows-wal-attribution` hot backup test | `cargo nextest run --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice40_day2_ops` + `cargo test` | `0` | `9 passed`; exercises `>= 3` concurrent writes + concurrent erasure interaction during `Engine::backup`, completes `erase_source` post-backup, and verifies post-erasure write + full snapshot integrity/DPI. |
| Workspace fmt, clippy & seam/nextest guards | `cargo fmt --all -- --check`, `cargo clippy --locked --offline -p fathomdb-engine -p fathomdb-cli -p fathomdb-inspector --all-targets -- -D warnings`, `test_slice140_test_seam_boundary.py`, `test_nextest_config_selectors.sh` | `0` | All passed cleanly (`248` binaries, `4078` static test paths). |

## Hosted 5-Platform CI Run `50948267294` Remediation (`93e11dbd6`, Merged at `45ed86e9d`)

Hosted 5-platform `ci.yml` Run `50948267294` on `633635ba0` passed all 4 prior test-harness fixes, all 5 native platform runtime validations + `collect-native-artifact-receipts`, and `25/28` jobs, failing only on 2 remaining test-harness issues (zero production defects). Commit `93e11dbd6` (`2` test files, `+62/-29` lines; independent Gemini Carbon Medium `APPROVE` `0/0/0/0`, merged `--no-ff` onto `dev/0.8.38` at `45ed86e9d`) remediated both:

| Gate / Target | Exact Command | Exit Code | Observed Result |
| --- | --- | --- | --- |
| `windows-wal-attribution` sidecar test | `cargo nextest run --locked --offline -p fathomdb-engine --features "operator test-hooks" --test slice55_almost_escape_hunt` + `cargo test` | `0` | `14 passed, 0 failed, 4 ignored`; gates POSIX live post-open `-wal` unlink/swap under `#[cfg(unix)]` while keeping all 5 pre-open directory sidecar rejections active on Windows (`-D warnings`-clean). |
| `verify-rust-shard (2)` reader page cache | `cargo nextest run --locked --offline -p fathomdb-engine --features "test-hooks" --test slice40_reader_page_cache` (5/5 iterations) + `cargo test` | `0` | `5/5` nextest passes + `3 passed` under `cargo test`; `settle_workers()` (`25ms`) + bounded 5-attempt settled warmup + non-spill assertion eliminate rendezvous `try_send` spill race without weakening cache bounds. |
| Workspace fmt, clippy & seam/nextest guards | `cargo fmt --all -- --check`, `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings`, `test_slice140_test_seam_boundary.py`, `test_nextest_config_selectors.sh` | `0` | All passed cleanly (`248` binaries, `4078` static test paths). |

## Hosted 5-Platform CI Run `50953277938` Pre-Existing Test-Race Remediation (`f9423e3e2`, Merged at `e9b60cebb`)

Hosted 5-platform `ci.yml` Run `50953277938` on `16d726280` passed `windows-wal-attribution`, `verify-rust-shard (1)` & `(2)`, `verify-heavy-slices`, `rust-workspace-race-report`, all 5 native platform runtime validations + `collect-native-artifact-receipts`, and `25/28` jobs, encountering only 2 pre-existing test-timing races on shards 3 & 4 (zero production defects). Commit `f9423e3e2` (`2` test files, `+116/-72` lines; independent Gemini Carbon Medium `APPROVE` `0/0/0/1` pre-existing non-blocking nit, merged `--no-ff` onto `dev/0.8.38` at `e9b60cebb`) remediated both:

| Gate / Target | Exact Command | Exit Code | Observed Result |
| --- | --- | --- | --- |
| `verify-rust-shard (3)` flush-barrier recovery | `cargo nextest run --locked --offline -p fathomdb-engine --features "test-hooks" --test test_hooks_core slice20c_flush_barrier` (3/3) + `cargo test` | `0` | `3/3` nextest passes + `12 passed` under `cargo test`; exact input-text assertions (`SESSION2_BODY == 1`, `SESSION1_BODY == 0`, `calls >= 1`) replace racy `calls - calls_at_open`. |
| `verify-rust-shard (4)` erasure audit boundary | `cargo nextest run --locked --offline -p fathomdb-engine --features "operator test-hooks" --test op_hooks_suite slice38_erasure_and_audit` (3/3) + `check-test-target-coverage.py` + `test_test_targets.py` | `0` | `3/3` nextest passes + `check-test-target-coverage.py` (`254` targets) + `test_test_targets.py` pass; holds WAL pin until `arm_erasure_before_primary_lock_hook_for_test` + 5 s `physical_admission` retry (extra `configure_runtime` call removed to keep grouped `op_hooks_suite` free of process-global mutations). |
| Workspace fmt, clippy & seam/nextest guards | `cargo fmt --all -- --check`, `cargo clippy --locked --offline -p fathomdb-engine --features "operator test-hooks" --all-targets -- -D warnings`, `test_slice140_test_seam_boundary.py`, `test_nextest_config_selectors.sh` | `0` | All passed cleanly (`248` binaries, `4078` static test paths). |

## Hosted 5-Platform CI, Security Audit, and Read-Only Preflight Receipts (Pre-Publish Hold)

- **Hosted 5-Platform `ci.yml` (`release/0.8.38`):** [Run `50967140590`](https://github.com/fathomadb/fathomdb/actions/runs/50967140590) on `bce8568e96954ec13a43c051eec82e0e1d99e20f` — **`success` (`27/27` executed jobs GREEN; `markdownlint` canonically skipped on non-PR dispatch)**, including all 5 native platform runtime validations (`linux-x64-gnu`, `linux-arm64-gnu`, `darwin-x64`, `darwin-arm64`, `win32-x64-msvc`), `collect-native-artifact-receipts`, `windows-wal-attribution`, `verify-fast`, `verify-rust-shard (1–4)`, `verify-rust-doctests`, `verify-heavy-slices`, `verify-python`, `verify-ts`, `verify`, `inspector-browser-smoke`, `default-embedder-tests`, `rust-workspace-race-report`, `security`, `docs`, `governance-tree`, and `governance-history`.
- **Hosted `security-audit.yml` (`release/0.8.38`):** [Run `50925947752`](https://github.com/fathomadb/fathomdb/actions/runs/50925947752) — shipped `npm audit` and shipped `Python pip-audit` **PASSED**; `Rust cargo-deny & cargo-audit` flagged 7 advisories (`RUSTSEC-2026-0592` `url 2.5.8`; `RUSTSEC-2026-0649`/`0650`/`0659` `serde_json 1.0.149`; `RUSTSEC-2026-0457`/`0461`/`0462` uncompiled `rmcp = "=3.5.1"` HTTP/auth features per `slice-10/security-audit-triage.md` §2.2), escalated for explicit owner ruling at the pre-publish HITL gate.
- **CodeQL:** GitHub Default Setup (`main` push/PR only); gated on post-authorization `main` before any `v0.8.38` tag push per approved `slice-60/plan.md` `W60-5.2`/`AC60-7`.
- **Read-Only Publish Preflight:** Zero new crates/wheels/npm packages in `0.8.38`; GitHub environments (`cuda-unmerged-preflight`, `github-pages`, `pypi`) and org GPU runner group `3` (`fathomdb-gpu-release`, `selected_repositories: ["fathomadb/fathomdb"]`) verified intact; `origin/main` at baseline `d2b4a6f92` (zero drift); live registries (crates.io, PyPI, npm) at `0.8.37`; `docs-pages.yml` untriggered; `publication_authorized: false`, `pages_publication_authorized: false`, zero `v0.8.38` tag pushed.
