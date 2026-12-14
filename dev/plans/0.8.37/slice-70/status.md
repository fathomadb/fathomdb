---
title: FathomDB 0.8.37 Slice 70 Status & Pre-Publish Handback
status: PREP_COMPLETE_PUBLISH_HELD
target_release: 0.8.37
date: 2026-12-14
---

# Slice 70 Status — Integrated Qualification, Deep Alignment & Release Preparation

**State:** `PREP_COMPLETE_PUBLISH_HELD` (`dev/0.8.37` merge `1df233b0b919bd628b686974bc8606c5eb0d81c0` from qualified candidate `llm/0.8.37-s70-rc` @ `b23eca3987d54658c77819cd52aa0d532315e0cc`; ledger `seq-439`).
**Publication & Tag Hold:** `publication_authorized: false`, `pages_publication_authorized: false` (`seq-436`). No `v0.8.37` tag push, no `release.yml` publish, and no Docs Pages deployment have been triggered.

## 1. Part A — Version & Public Surface Inventory

- **Inventory record:** [`version-inventory.md`](version-inventory.md).
- **Axis W (`0.8.37`):** All Axis-W Rust workspace crates, `Cargo.lock`, standalone `experiments/sdk_drivers/rust/Cargo.lock`, Python packages (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), and TypeScript/npm packages (`fathomdb` + 5 native platform packages) bumped via `scripts/set-version.sh --workspace 0.8.37`.
- **3 Explicit Exceptions Preserved & Documented:**
  1. `fathomdb-embedder-api` stays Axis E **`0.8.0`** (trait surface unchanged; `verify-embedder-api-no-drift.sh` OK).
  2. `fathomdb-inspector` (`src/inspector/Cargo.toml`) stays private `publish = false` **`0.3.0`** (READMEs and `docs/inspector/**` updated to target FathomDB `0.8.37`, Schema `41`).
  3. `src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json` intentionally omits `"version"` (stamped dynamically at Tegra build time).
- **Publication Truth Preserved:** `dev/platform-capabilities.json` remains `"release": "0.8.36"`, `"newest published release: 0.8.36"` prose is retained across public docs, and historical release notes/benchmarks/ADRs are untouched.

## 2. Part B — Deep Current Engineering-Document Reconciliation

- **Alignment matrix:** [`alignment-table.md`](alignment-table.md).
- **Verified Live Counts:** `14` Cargo workspace members (`10` `publish = true`, `4` `publish = false`), Schema `41`, `40` `TABLE_MANIFEST` tables (`36` regular + `4` FTS5; `5` Path A `OptInVector`), `20` visibility-trigger tables / `60` triggers, `63` canonical governed ops / `105` allowlist spellings (`5` core / `5` `recovery_denylist` / `2` `runtime_controls`, pin `468744b8f`), `49` shared error classes, `61` Rust facade allowlist types.
- **Reconciled Owners:** `dev/{needs,requirements,acceptance,test-plan,traceability,ROADMAP}.md`, `dev/design/{fathomdb-data-plane-architecture-v2,retrieval,bindings,cross-cutting-change-checklist,rust-vec-path-a-design,engine,embedder,recovery,migrations}.md`, `dev/design/mcp-adapter/{design,requirements}.md`, `dev/design/{document-lifecycle,current-owner-authority}.json`, `dev/adr/ADR-0.6.0-decision-index.md`, `dev/interfaces/**`, `dev/plans/{0.8.20-0.9.0-PROGRAM-SEQUENCING,README}.md`.

## 3. CUDA Version Support Review Closure

- **Closure record:** [`cuda-review-closure.md`](cuda-review-closure.md).
- **Honest Status:** `PARTIAL` (`PARTIAL_READ_ONLY_COLLECTION_NOT_QUALIFICATION`); all `UNMEASURED` items remain transparently labeled.
- **Policy Disposition for Owner Sign-Off:** Retains `ADR-0.8.28` CUDA `12.6` tier-1 shipping floor (`sm_75` x86_64 / `sm_87` Orin) and immutable test hosts (`windchill3` R580 `580.196.07` + `/usr/local/cuda-12.6` `nvcc V12.6.68`) unchanged in `0.8.37`; explicitly surfaces **CUDA `13.0` artifact deferral** to a separately scoped future release for owner ratification.

## 4. Dedicated Independent Adversarial Alignment Review

- **Reviewer:** `808b6b10` (independent read-only adversarial review of Part A, Part B, 68/68 named test witnesses, and CUDA review closure).
- **Verdict:** Initial `REQUEST_CHANGES` on `093f0aa33` (3 Part B findings: `GroupBySpec` -> `CollapseOptions`, `current-owner-authority.json` `mcp-adapter/requirements.md`, `ce-observations.test.ts` count) -> remediated at `3077a5431` -> **`APPROVE`** (15/15 read-only checks exit `0`).

## 5. Final Local Candidate Qualification (`b23eca3987d54658c77819cd52aa0d532315e0cc`)

- `scripts/agent-verify.sh` (clean env stripping `FATHOMDB_*`): **exit `0`** (`69/70` suites passed, `1` canonical skip `test-surrealdb-competitive-driver`, `0` failed, `0` excluded, AC-036/037/050a/050c clean, `2156s`; receipt `/mnt/data/fathomdb/0.8.37/slice-70-qualification/b23eca3987d54658c77819cd52aa0d532315e0cc/verifier/{result.json,rawverify.log}`).
- `taskset -c 0,1 bash scripts/check-low-core-concurrency.sh`: **exit `0`** (`3x2`, cpus `0,1`; `low-core.log`).
- `bash scripts/release/local-dry-run.sh`: **exit `0`** (`verify-release-gates.sh` `v0.8.37`, `verify-embedder-api-no-drift.sh`, release workspace build across all 14 members, `cargo package --no-verify` + `cargo publish --dry-run --no-verify` on all 4 leaves).
- `.venv/bin/python scripts/check-pinned-override-rot.py --root .`: **exit `0`**.
- `mkdocs build --strict`: **exit `0`** (`0.71s`, zero warnings).
- `bash scripts/check-release-smoke-sdk-compile.sh`: **exit `0`**.

## 6. Held Pre-Publish & Publication Actions (Require Owner Authorization)

1. Wait for cross-OS `ci.yml` on `main` to go green.
2. Owner review & ratification of the CUDA `13.0` deferral disposition (`cuda-review-closure.md`).
3. Audit npm Trusted Publisher settings for `fathomdb` (`https://www.npmjs.com/package/fathomdb/access`) and crates.io/PyPI OIDC publishers.
4. Execute `bash scripts/release/configure-tag-cuda-route.sh --pre-tag v0.8.37`, push annotated tag `v0.8.37`, run `configure-tag-cuda-route.sh v0.8.37`, monitor `release.yml`, dispatch `jetson-tegra-cuda-evidence.yml` + `docs-pages.yml` on distinct `RELEASE_SHA`, and verify live registry installs + GitHub Release + Docs Pages before declaring `0.8.37` published.
