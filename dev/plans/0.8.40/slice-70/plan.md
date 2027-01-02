---
title: FathomDB 0.8.40 — Slice 70 Plan (DOCS-QUALIFICATION-AND-PREPUBLISH)
status: APPROVED
target_release: 0.8.40
slice: 70
date: 2027-01-01
---

# Slice 70 Plan — `DOCS-QUALIFICATION-AND-PREPUBLISH`

## 1. Objective & Scope Authority

Prepare, document, and fully qualify the FathomDB `0.8.40` release candidate (Schema **42**, Axis W `0.8.40`, Axis E `fathomdb-embedder-api` unchanged at `0.8.0`, `fathomdb-inspector` unchanged at `0.3.0` updated in place for `0.8.40` / Schema `42` parity unless `inspector/0.8.40-parity` is independently certified ready by conversation `d2f2c66f-623d-4b33-82c1-8d2f285b167b` before candidate freeze) and halt at the **`$release-publish-gate` Pre-Publish Hold** awaiting explicit owner authorization.

- **Ceremony Profile:** `Full` (tiered `1× pro` + `1× flash` code review per `0.8.39` retro Lever #2; `TIER_DEEP` `pro` plan review; Lever #1 targeted `FIX-n` re-review).
- **Base Ref:** `dev/0.8.40` @ `3d5bda2a4` (cut from `origin/main` @ `3dea3dff9`; Slices `10`, `20`, `30`, `40`, `50`, `65` landed).
- **Isolated Slice Worktree & Branch:** `/mnt/data/worktrees/fathomdb-0.8.40-s70` on `slice/0.8.40-s70` (cut from `dev/0.8.40` after plan approval). Never mutate `/home/coreyt/projects/fathomdb`.
- **Coordinator Edit Budget & Serialized State-File Handoff:** Main thread owns `dev/plans/` / state / board / memory docs; all version bumps, docs, READMEs, and test-pin updates are delegated to a scoped subagent in `/mnt/data/worktrees/fathomdb-0.8.40-s70`. To preserve strict single-writer ownership while keeping `scripts/check-public-doc-truth.py` green at every commit, the Coordinator freezes edits to `dev/plans/release-state-0.8.40.json` while `s70` is active and grants a serialized, one-key handoff allowing `W70-3` to add `"public_docs_target_release": "0.8.40"` atomically alongside the `PUBLIC_DOCS` updates; the Coordinator resumes sole ownership on merge (`W70-5`).
- **Non-Goals & Hard Holds (Must Not Violate):**
  - **Publication hold:** `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, `dev/platform-capabilities.json` at `0.8.39`, and `scripts/release/tegra-pages-retained.json` unchanged at `0.8.39`. **HARD-STOP before any push to `main`, any `v0.8.40` tag push, any registry mutation, or any Docs Pages deployment.**
  - **Zero new external crates or packages:** `Cargo.toml` workspace member set is unchanged vs. `origin/main`; `Cargo.lock` and `experiments/sdk_drivers/rust/Cargo.lock` change ONLY Axis-W internal package versions (`0.8.39 -> 0.8.40`).
  - **Governed surface unchanged:** `scripts/governed-surface-pin.json` stays untouched (`66` live ops, `110` allowlist members).
  - **Standing holds:** `$0.00` paid API spend; CUDA `12.6` unchanged (`ADR-0.8.28`); `1G` full MkDocs overhaul postponed to `0.8.41` (do not restructure the MkDocs theme or IA beyond the targeted Configuration & Behavior Reference + `0.8.40` release notes); zero `--no-verify`; no private local storage paths or workstation details in tracked files.
  - **Separate `inspector/0.8.40-parity` branch:** Kept out of `dev/0.8.40` per owner ruling until conversation `d2f2c66f-623d-4b33-82c1-8d2f285b167b` confirms all tests pass and it is ready to merge. Because `inspector/0.8.40-parity` (`e4db3f4fa`, Inspector `0.4.0`) touches `fathomdb-engine`, `.github/workflows/{ci,release}.yml`, `scripts/`, `mkdocs.yml`, and `docs/inspector/`, if certified ready before Slice `70` closes, integrate cleanly onto `dev/0.8.40`, reconcile any `docs/` / `mkdocs.yml` / Inspector `0.4.0` references, and re-run full-workspace qualification (`agent-verify.sh`, `AGENT_LONG=1 check.sh`, `local-dry-run.sh`, `check-low-core-concurrency.sh`, hosted 5-platform `ci.yml`) on the combined commit.

---

## 2. File Ownership & Blast Radius

| Workstream | Owned Files / Surfaces | Invariants & Blast Radius |
| --- | --- | --- |
| **`W70-1` Axis W Bump & Generated Docs** | `Cargo.toml`, `Cargo.lock`, `experiments/sdk_drivers/rust/Cargo.lock`, `src/python/pyproject.toml`, `src/python/fathomdb/__init__.py`, `src/python-cli/pyproject.toml`, `src/python-mcp/pyproject.toml`, `src/ts/package.json`, `src/ts/package-lock.json`, `src/ts/npm/*/package.json`, `docs/generated/{sdk-operation-map,contributor-map}.md`, `scripts/tests/test_generated_public_docs.py`, `scripts/release/smoke/registry-python.py` (docstring) | Axis W = `0.8.40`; Axis E (`fathomdb-embedder-api`) stays `0.8.0`; `fathomdb-inspector` stays `0.3.0`; `scripts/set-version.sh --check-files` exits `0`; zero external crate/dependency edits in lockfiles; checkout-local root `npm ci` + `setup-python-owned.sh --provision` + `src/ts` `npm ci && npm run build`; historical `golden-0.8.39-schema41.sqlite` and ADR citations untouched. |
| **`W70-2` Release Notes & Binding Configuration & Behavior Reference** | `CHANGELOG.md`, `docs/release-notes/0.8.40.md`, `mkdocs.yml`, `docs/reference/config.md` | Satisfies `verify-release-gates.sh` Check 4 (`## 0.8.40`), `AC-050c` (`check-removal-changelog.sh`), and **binding Gate 1 Ruling #2 (`G1-040-VECTOR-RETENTION-DEFAULT`, `seq-460`)** synced with `dev/interfaces/contracts/open-config.md` §7 and engine/MCP source without reopening `1G`. |
| **`W70-3` Public Docs, Shipped READMEs & `public_docs_target_release` Sync** | All `32` files flagged by `check-version-pins.py` (including all `16` `PUBLIC_DOCS` in `check-public-doc-truth.py`), PLUS additional live `0.8.39`/`Schema 41` files not matched by `check-version-pins.py` (`docs/getting-started/quickstart.md`, `docs/guides/frozen-evidence.md`, `docs/operations/postgres-exit-and-combine.md`, `docs/inspector/{concepts,getting-started,guides,index,operations,reference}/index.md`, `src/python-cli/README.md`, `src/python-mcp/README.md`, `docs/operations/tegra-pages-publication.md` full file, `docs/reference/config.md:29`), PLUS serialized one-key `"public_docs_target_release": "0.8.40"` addition to `dev/plans/release-state-0.8.40.json` | `check-version-pins.py --version 0.8.40 --expected-published 0.8.39` exits `0`; `check-public-doc-truth.py` exits `0` with documentation target `0.8.40` (pending, Schema `42`) and newest published receipt `0.8.39`; zero false claims that `0.8.40` or `0.8.40+tegra` is already published (`Run 52112056465` stays attributed to `0.8.39`); `mkdocs build --strict`, `agent-lint-md.sh`, `agent-lint-docs.sh`, `check-glibc-floor-doc-truth.sh` all exit `0`. |
| **`W70-4` Qualification, Hosted CI, Windows VM & Publisher Preflight** | Verification-only (zero product edits unless a real defect is found, which must follow TDD RED -> GREEN + targeted re-review) | Clean-tree `./scripts/agent-verify.sh`, `AGENT_LONG=1 ./scripts/check.sh`, `scripts/release/local-dry-run.sh`, `scripts/check-low-core-concurrency.sh`, explicit `gh workflow run ci.yml --ref release/0.8.40 -f candidate_sha=<40-hex-SHA>` + `security-audit.yml` on `release/0.8.40` (**NOT** `main`, **NOT** a `v*` tag), local Windows VM probe, and Trusted Publisher preflight. |
| **`W70-5` Review, Closeout & Pre-Publish Hold** | `dev/plans/0.8.40/slice-70/review.md`, `dev/plans/release-state-0.8.40.json`, `dev/plans/runs/STATUS-0.8.40.md`, `dev/plans/0.8.40/plan.md` (generated views only) | Coordinator-owned closeout mirroring `0.8.39` `a0228d2ee` (`next_slice: 70`, `remaining_ladder: [70]`, `ladder[70].status: "PREP_COMPLETE_PUBLISH_HELD"`, `release_readiness.status: "QUALIFIED_PREPUBLISH_HELD"`, `publication_authorized: false`, `pages_publication_authorized: false`); `release/0.8.40` remains pinned at the exact `ci.yml`-qualified SHA; `check-release-state-views.sh` + `check-board-currency.sh --tip HEAD` pass; `s70/target` cleaned via `cargo clean`; single-envelope `$release-publish-gate` HITL packet presented. |

---

## 3. Detailed Execution Steps & Falsifiable Acceptance Criteria

### 3.1 `W70-1` — Axis W `0.8.40` Version Bump, Generated Docs & Worktree Tooling

1. Cut `/mnt/data/worktrees/fathomdb-0.8.40-s70` (`slice/0.8.40-s70`) from `dev/0.8.40` after plan approval.
2. Run `bash scripts/set-version.sh --workspace 0.8.40` and verify `bash scripts/set-version.sh --check-files` exits `0` (`ok: Axis W = 0.8.40; Axis E = 0.8.0`).
3. Audit `git diff Cargo.lock experiments/sdk_drivers/rust/Cargo.lock` to verify zero external dependency or `fathomdb-embedder-api` / `fathomdb-inspector` changes.
4. Run `python3 scripts/generate-public-docs.py --write` and verify `python3 scripts/generate-public-docs.py --check` exits `0` (regenerating `docs/generated/sdk-operation-map.md` and `docs/generated/contributor-map.md` with `blob/release/0.8.40/` links and fresh script SHA-256 comments).
5. Update `scripts/tests/test_generated_public_docs.py` (`0.8.39 -> 0.8.40`, synthetic bump `0.8.40 -> 0.8.41`), update `scripts/release/smoke/registry-python.py:319` docstring (`0.8.39 surfaces` -> `0.8.40 surfaces`), and run `python3 -m unittest scripts/tests/test_generated_public_docs.py` plus `bash scripts/tests/test_set_version.sh` to confirm `0` failures. Keep historical `golden-0.8.39-schema41.sqlite` and ADR references untouched.
6. Provision all three checkout-local toolchains inside `/mnt/data/worktrees/fathomdb-0.8.40-s70` (required because `scripts/agent-lint-md.sh` hard-fails under TC-37 without checkout-local `./node_modules/.bin/markdownlint-cli2`, and `agent-verify.sh` preflights checkout-owned `.venv` and TS build):
   - Root Markdown tooling: `npm ci` at `/mnt/data/worktrees/fathomdb-0.8.40-s70`
   - Checkout-owned Python wheel: `bash scripts/setup-python-owned.sh --provision`
   - TypeScript build: `cd src/ts && npm ci && npm run build`

- **AC-70-1:** `scripts/set-version.sh --check-files`, `scripts/generate-public-docs.py --check`, `test_generated_public_docs.py`, `test_set_version.sh`, `./node_modules/.bin/markdownlint-cli2 --version`, and `.venv/bin/python -c 'import fathomdb; assert fathomdb.__version__ == "0.8.40"'` all pass with zero external lockfile drift.

### 3.2 `W70-2` — `CHANGELOG.md`, `docs/release-notes/0.8.40.md`, & Binding Configuration & Behavior Reference

1. **`CHANGELOG.md`:** Add `## 0.8.40 — 2027-01-01` directly below `## Unreleased`, explicitly stating *"Prepared for publication (Schema **42**, Axis W `0.8.40`, Axis E `fathomdb-embedder-api` unchanged at `0.8.0`, `fathomdb-inspector` unchanged at `0.3.0` updated in place for `0.8.40`/Schema 42 parity; registry, GitHub Release, and Tegra Pages publication pending authorization — newest published release: `0.8.39`)."* *(Note: update the release date in the post-publish receipt commit if published on a later date.)* Organize cleanly into `### Added`, `### Changed`, `### Fixed`, and `### Removed` (verifying `bash scripts/security/check-removal-changelog.sh` passes cleanly). Summarize all landed Slices `10–65` truthfully with real measured figures from `slice-{10,20,30,40,50,65}/review.md`.
2. **`docs/release-notes/0.8.40.md` & `mkdocs.yml`:** Author public release notes matching the structure of `docs/release-notes/0.8.39.md`, explicitly marking `0.8.40` as prepared / pending publication (`newest published release: 0.8.39`, Schema `42`, upgrade instructions for Schema `41 -> 42` via opt-in SDK `migrate=True` or `fathomdb migrate`, and pre-`41` via offline `fathomdb migrate`). Add `- 0.8.40: release-notes/0.8.40.md` at the top of `Release Notes:` in `mkdocs.yml` and link it in `docs/index.md`.
3. **Binding Owner Mandate (`G1-040-VECTOR-RETENTION-DEFAULT`, `seq-460`) — Public Configuration & Behavior Reference:**
   - Update `docs/reference/config.md` (`0.8.39 -> 0.8.40` at `:29`, add `vector_retention` / `vectorRetention` row to the Knob Matrix, and add a prominent top-level **`## Configuration & Behavior Reference`** section with slug `#configuration-behavior-reference` verified under Python-Markdown `toc.slugify`), synced in exact technical facts with Slice `50`'s `dev/interfaces/contracts/open-config.md` §7 and engine/MCP source covering all 5 mandated behavioral settings:
     1. **`VectorRetentionMode`** (`AllRevisions` / `"all_revisions"` default vs. `ActiveOnly` / `"active_only"` opt-in; persisted on `_fathomdb_embedder_profiles` and folded into `declaration_digest()`; `VectorRetentionMismatch` / `InvalidArgument` fail-closed guard on conflict; `include_superseded = true` -> **`SoftFallback { branch: Vector }`** trade-off; default-on `P3` unchanged-body vector reuse under both modes; `compact()` lifted cap + `CompactReport.vector_chunks_compacted` + `PRAGMA secure_delete = ON`; `doctor` & `logical-export/v2` parity; MCP optional `stores.<name>.vector_retention` requires `allow_writes: true` per `fathomdb-mcp/src/config.rs:957-959` and preserves existing `ActiveOnly` stores when omitted).
     2. **`CpuBatchPacingConfig`** (`enabled = false` default, `PART A: DEFERRED`, Rust-internal `pub(crate)` in `fathomdb-engine`, `FATHOMDB_CPU_PACING=0` kill-switch, CPU-only with zero CUDA effect).
     3. **`include_superseded`** (`false` default; interaction with `ActiveOnly` -> `SoftFallback { branch: Vector }`; strict `InvalidArgument` refusal with `CollapseOptions` per `ADR #107` and with `graph.expand`).
     4. **`CollapseOptions`** (`None` default, `max_per_group` `1..=100` default `1`; strict `InvalidArgument` refusals with `include_superseded`, `include_inactive`, `use_graph_arm`; `ADR #107` refusal wording; `0.8.40` `collapse/hydrate.rs` `TextLedger` charges `properties.len() * 10` + `metadata * 4` + `body.len() * (2 or 3)` + `2048` in `hydrate()` and `2 * source.len()` once per distinct `(ar.scope, sl.source_revision_id)` + `metadata * 12` (+ `8192`) in `reserve_evidence`; PyO3/NAPI `grouped_output.rs` reserves `512 B/key` within the `16 MiB` envelope while preserving `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`; `grouped.rs` `100k` superseded-slot P0 fix).
     5. **`ActivateStagedSource` (`require_embedded`)** (`require_embedded = true` default vs. `false`; `LifecycleRefused` at `/operations/{i}/requireEmbedded` when any staged vector-enrolled chunk is unembedded or `failed`, guaranteeing `0 ms` post-cutover vector lag vs. async catch-up; `Pending` parent + derived chunks invisible to default active reads/search; parent-only receipt within `256`-entry bound; abandoned-staging GC via `Deleted` or `erase_source`).
   - Add concise cross-language usage examples (Rust, Python, TypeScript, MCP) for `VectorRetentionMode` and `ActivateStagedSource`.
   - **Discoverability links (without reopening `1G`):** Rename the `mkdocs.yml` nav entry `- Config: reference/config.md` to `- Configuration & Behavior: reference/config.md`, and link directly to `reference/config.md#configuration-behavior-reference` from `docs/index.md`, `docs/reference/index.md`, `README.md`, `docs/reference/{python-api,typescript-api,rust-sdk,rust-api,cli,mcp}.md`, and `docs/guides/hybrid-search-filtering.md`.

- **AC-70-2:** `CHANGELOG.md` passes `verify-release-gates.sh` Check 4 and `check-removal-changelog.sh`; `docs/release-notes/0.8.40.md` and `docs/reference/config.md` cover all 5 mandated settings in parity with `dev/interfaces/contracts/open-config.md` §7 and engine/MCP source, and build cleanly under `mkdocs build --strict` with zero broken anchors/links.

### 3.3 `W70-3` — Public Docs, Shipped READMEs & `public_docs_target_release` Sync

1. Under the Coordinator's serialized one-key handoff, atomically add `"public_docs_target_release": "0.8.40"` to `dev/plans/release-state-0.8.40.json` in the exact same commit that updates:
   - All `32` files flagged by `scripts/release/check-version-pins.py --version 0.8.40 --expected-published 0.8.39` (including all `16` `PUBLIC_DOCS` in `scripts/check-public-doc-truth.py`, root `README.md`, shipped crate/PyPI/npm/Inspector READMEs, `docs/compatibility/index.md` with `SCHEMA_VERSION` to **42** and `release/0.8.40/dev/plans/runs/STATUS-0.8.40.md`, `docs/concepts/index.md`, `docs/embedder.md`, `docs/install/{python,typescript,rust}.md`, `docs/operations/{index,integrity-inspection,tegra-pages-publication}.md`, `docs/reference/{index,cli,python-api,typescript-api}.md`, `docs/use-cases.md`, `docs/index.md`).
   - All additional live non-historical files with `0.8.39` / `Schema 41` prose not caught by `check-version-pins.py`:
     - `docs/getting-started/quickstart.md`
     - `docs/guides/{frozen-evidence,hybrid-search-filtering,graph-retrieval,mcp-server}.md`
     - `docs/operations/{erasure,postgres-exit-and-combine,tegra-pages-publication}.md` (every non-historical `0.8.39`/`Schema 41` occurrence)
     - `docs/reference/{rust-sdk,rust-api,mcp,errors,config}.md`
     - `docs/inspector/{index,concepts/index,getting-started/index,guides/index,operations/index,reference/index,contributing/index,ROADMAP}.md`
     - `src/python-cli/README.md`, `src/python-mcp/README.md`, `src/rust/crates/fathomdb-mcp/README.md` (review for `0.8.40` `include_properties` / `activate_staged_source` / `vector_retention` parity), `src/rust/crates/fathomdb-engine/README.md`
2. **Strict Pre-Publish Truthfulness Invariants (matching `0.8.39` `56fe3c70a`):**
   - Every `newest published release:` banner MUST remain `0.8.39`.
   - Zero `PUBLIC_DOCS` may assert that `0.8.40` is already published (`asserts_published_version` in `check-public-doc-truth.py`).
   - **Tegra pre-publish wording (`docs/operations/tegra-pages-publication.md`, `docs/compatibility/index.md`, `docs/install/{python,typescript}.md`):** Update target install pins/tarball names to `0.8.40+tegra` / `fathomdb-linux-arm64-gnu-tegra-0.8.40.tgz` as required by `check-version-pins.py`, while explicitly framing them as *"target `0.8.40` ... once published (newest published release: `0.8.39`)"* and keeping `Run 52112056465` strictly attributed to `0.8.39`.
   - `dev/platform-capabilities.json` and `scripts/release/tegra-pages-retained.json` MUST remain untouched at `0.8.39`.
3. Run and verify all doc & lint gates in `s70`:
   - `python3 scripts/release/check-version-pins.py --version 0.8.40 --expected-published 0.8.39`
   - `python3 scripts/check-public-doc-truth.py`
   - `python3 scripts/generate-public-docs.py --check`
   - `bash scripts/check-glibc-floor-doc-truth.sh`
   - `bash scripts/security/check-removal-changelog.sh`
   - `bash scripts/agent-lint-md.sh`
   - `bash scripts/agent-lint-docs.sh`
   - `mkdocs build --strict`
   - `bash scripts/agent-lint.sh`

- **AC-70-3:** Every validator in Step 3 exits `0` on a clean tree with `0` findings and `0` warnings.

### 3.4 `W70-4` — Parallel Clean-Tree Local Qualification + Hosted 5-Platform CI + Security + Windows VM + Trusted Publisher Preflight

Execute on the clean committed `slice/0.8.40-s70` candidate (with `CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`, routing any large scale scratch DBs to `/mnt/data/worktrees/fathomdb-0.8.40-s70/.qual-scratch` and cleaning up after, and using a `12–15 min` watchdog cadence on long runs):

1. **Pre-CI Local Parity & Release Dry-Run:**
   - `python3 scripts/check-test-target-coverage.py`
   - `python3 scripts/check-sdk-surface-parity.py`
   - `bash scripts/check-governed-surface-pin.sh`
   - `python3 scripts/tests/slice65_managed_connection_owners.py`
   - `bash scripts/check-release-smoke-sdk-compile.sh`
   - `bash scripts/check-low-core-concurrency.sh` (2-core `taskset -c 0,1`, `3 × 17` targets)
   - `bash scripts/release/local-dry-run.sh` (try sandboxed first; if Step 2 `verify-embedder-api-no-drift.sh` is blocked from reaching crates.io in sandbox, run `bash scripts/release/local-dry-run.sh` unsandboxed as a single prefix-matchable command — or verify `bash scripts/release/verify-embedder-api-no-drift.sh` directly unsandboxed alongside the local steps).
2. **Parallel Hosted 5-Platform CI & Security Dispatch (NEVER `main`, NEVER `v*` tag):**
   - Push candidate branch explicitly: `git -C /mnt/data/worktrees/fathomdb-0.8.40-s70 push origin HEAD:refs/heads/release/0.8.40` (single-binary, prefix-matchable).
   - Because `.github/workflows/ci.yml` has NO `push` trigger on `release/*` (only `workflow_dispatch` with lowercase 40-hex `candidate_sha == GITHUB_SHA`), explicitly dispatch both workflows on the exact pushed 40-hex commit SHA:
     - `gh workflow run ci.yml --ref release/0.8.40 --repo fathomadb/fathomdb -f candidate_sha=<40-hex-SHA>`
     - `gh workflow run security-audit.yml --ref release/0.8.40 --repo fathomadb/fathomdb`
3. **Parallel Local Full Qualification (Clean Tree):**
   - Full `./scripts/agent-verify.sh` (run unconfined if AC-036 `strace` hits sandbox `PTRACE_TRACEME`).
   - Full `AGENT_LONG=1 ./scripts/check.sh` (verifying `--release` `perf_gates`, `AC-021`, `AC-059b`, TS typecheck, Python compileall, and `mkdocs build --strict`).
4. **Local Windows VM Verification:**
   - Probe local libvirt domains via single-binary unsandboxed `virsh list --all`. If a local Windows VM is running/reachable, execute Windows lock/WAL/sidecar/Schema-42 verification tests on it; if stopped/unavailable without privileged host intervention, record explicitly under `UNAVAILABLE / NOT RUN` alongside hosted `ci.yml` Windows x64 job evidence (never conflating with PASS).
5. **Trusted Publisher & Live Registry Preflight (Read-Only):**
   - Confirm zero new crates / PyPI projects / npm packages added in `0.8.40` vs. `0.8.39`.
   - Probe live crates.io (all 10 workspace crates), PyPI (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), and npm (`fathomdb` + 5 platform packages) to confirm `0.8.39` is live and `0.8.40` does NOT exist yet.
   - Verify GitHub Actions environments (`pypi`, `crates-io`, `npm`, `cuda-unmerged-preflight`, etc.) and org runner group `3` (`fathomdb-gpu-release`) via read-only `gh api`.

- **AC-70-4:** Local `agent-verify.sh`, `AGENT_LONG=1 check.sh`, `local-dry-run.sh`, `check-low-core-concurrency.sh`, hosted 5-platform `ci.yml`, hosted `security-audit.yml`, and Trusted Publisher preflight are all 100% GREEN on the exact candidate SHA (with explicit PASS vs. UNAVAILABLE separation for local Windows VM / Tegra-only runs).

### 3.5 `W70-5` — Independent Review, Closeout & Pre-Publish Hold

1. Spawn independent tiered **`1× pro` + `1× flash`** reviewers on the full `dev/0.8.40..slice/0.8.40-s70` diff and real qualification receipts (`flash`: version pins, manifests, lockfiles, generated docs, links, formatting; `pro`: Configuration & Behavior Reference accuracy against engine/SDK/MCP code & `open-config.md`, CHANGELOG/release-notes truthfulness, qualification coverage, hard holds). Apply Lever #1 targeted `FIX-n` re-review if needed; if any `FIX-n` commit lands, re-verify affected gates and re-dispatch hosted `ci.yml` on the new SHA pushed to `release/0.8.40`.
2. Merge `slice/0.8.40-s70` (`--no-ff`, message `merge(0.8.40): land Slice 70 (DOCS-QUALIFICATION-AND-PREPUBLISH)`) onto `dev/0.8.40`.
3. Write `dev/plans/0.8.40/slice-70/review.md` recording BOTH the exact `ci.yml`-qualified candidate SHA (on `release/0.8.40`) and the `dev/0.8.40` merge/closeout SHAs.
4. Update `dev/plans/release-state-0.8.40.json` mirroring `0.8.39` Slice `80`'s pre-publish hold (`a0228d2ee`) so all 4 declared generated views stay valid under `scripts/check-release-state-views.sh`:
   - Keep `landed: [10, 20, 30, 40, 50, 65]`, `remaining_ladder: [70]`, `next_slice: 70` (do NOT set `next_slice: null` before publication, as `render_plan_immediate_next`/`render_status_current_state`/`render_status_next_action` require a non-null `next_slice`).
   - Set `ladder[slice=70].status = "PREP_COMPLETE_PUBLISH_HELD"` and record `ladder[slice=70].sha = "<s70-merge-sha>"` and `design_refs` including `dev/plans/0.8.40/slice-70/{plan,review}.md`.
   - Set `publish_gate.status = "READY_FOR_AUTHORIZATION"` and `release_readiness.status = "QUALIFIED_PREPUBLISH_HELD"`, keeping **`publication_authorized: false`** and **`pages_publication_authorized: false`**.
   - Regenerate views via `bash scripts/check-release-state-views.sh --write`, update `STATUS-0.8.40.md` Slice `70` ladder row to `PREP_COMPLETE_PUBLISH_HELD (<s70-merge-sha>)`, and verify `scripts/check-release-state-views.sh`, `scripts/check-board-currency.sh --tip HEAD`, `scripts/check-public-doc-truth.py`, and `scripts/agent-lint-md.sh` all exit `0`.
5. Keep `release/0.8.40` pinned at the exact `ci.yml`-qualified candidate SHA (do not advance `release/0.8.40` to a post-closeout metadata commit without re-dispatching `ci.yml`), push `dev/0.8.40` explicitly (`HEAD:refs/heads/dev/0.8.40`), run `cargo clean` in `/mnt/data/worktrees/fathomdb-0.8.40-s70`, and confirm zero leftover scratch directories.
6. **HARD-STOP:** Present the single-envelope **`$release-publish-gate` HITL Authorization Packet** enumerating the exact post-authorization sequence (merge full `dev/0.8.40` history to `main` -> cross-OS `ci.yml` on `main` -> `v0.8.40` tag + `configure-tag-cuda-route.sh` + ephemeral GPU runner + `release.yml` -> Jetson Orin `jetson-tegra-cuda-evidence.yml` -> live multi-registry smokes -> post-publish truth commit & Docs Pages -> `post-release-closeout.sh --apply --prune-merged`), plus the current status of `inspector/0.8.40-parity`.

---

## 4. Risks & Mitigations

| Risk | Mitigation |
| --- | --- |
| `check-release-state-views.sh` crashes if `next_slice` is set to `null` while next-slice views are still declared | Mirror `0.8.39` `a0228d2ee` (`next_slice: 70`, `remaining_ladder: [70]`, `status: "PREP_COMPLETE_PUBLISH_HELD"`, `release_readiness.status: "QUALIFIED_PREPUBLISH_HELD"`). |
| `ci.yml` does not auto-trigger on `push` to `release/0.8.40` | Explicitly dispatch `gh workflow run ci.yml --ref release/0.8.40 --repo fathomadb/fathomdb -f candidate_sha=<40-hex-SHA>` immediately after push. |
| `agent-lint-md.sh` fails under TC-37 when checkout-local `node_modules` is missing | Run root `npm ci` alongside `setup-python-owned.sh --provision` and `src/ts` `npm ci && npm run build` in `W70-1` Step 6. |
| `check-public-doc-truth.py` fails mid-slice or flags Tegra/pre-publish prose | Apply serialized one-key `"public_docs_target_release": "0.8.40"` atomically in `W70-3`; attribute `Run 52112056465` strictly to `0.8.39` and phrase `0.8.40` / `0.8.40+tegra` as pending publication. |
| Sandbox denies `strace` (`AC-036`), crates.io network (`verify-embedder-api-no-drift.sh`), GitHub API (`gh`), or libvirt socket (`virsh`) | Try sandboxed first; escalate only the single minimal prefix-matchable command (`BypassSandbox: true`) without chaining (`&&`, `$(...)`, `$VAR`, pipes). |
| `inspector/0.8.40-parity` finishes tests mid-Slice-70 | Wait for explicit ready message from conversation `d2f2c66f-623d-4b33-82c1-8d2f285b167b`; if received before closeout, merge cleanly into `dev/0.8.40`, reconcile Inspector `0.4.0` docs/manifests, and re-run full-workspace qualification on the combined commit. |
