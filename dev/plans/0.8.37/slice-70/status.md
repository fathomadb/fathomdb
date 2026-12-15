---
title: FathomDB 0.8.37 Slice 70 Status & Publication Closure
status: PUBLISHED_COMPLETE
target_release: 0.8.37
date: 2026-12-14
---

# Slice 70 Status — Integrated Qualification, Deep Alignment & Publication Closure

**State:** `PUBLISHED_COMPLETE` (`v0.8.37`, tag commit `55d4ae660ab2b01bc25ddce57783329452d54d8b`, tag object `11ba7c34e009174dcc0d4e887d1264a6ce5716f8`; `release.yml` run `49430160208`, Jetson Tegra run `49434254932`; ledger `seq-443`, `seq-444`).
**Publication:** Authorized (`seq-443`) and live-verified across `crates.io` (`T1–T7`, all 10 crates), PyPI (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), npm (`latest = 0.8.37` + 5 platform packages), GitHub Release `v0.8.37` (`27` assets), `5/5` local live consumer smokes, and Jetson Tegra Pages (`0.8.37+tegra` wheel + Node tarball).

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
- **Policy Disposition (Owner-Ratified `seq-441`):** Retains `ADR-0.8.28` CUDA `12.6` tier-1 shipping floor (`sm_75` x86_64 / `sm_87` Orin) and immutable test hosts (`windchill3` R580 `580.196.07` + `/usr/local/cuda-12.6` `nvcc V12.6.68`) unchanged in `0.8.37`; **CUDA `13.0` dual-artifact decisions & lane scoping deferred to `0.8.39`** ([`0.8.39/scope.md`](../../0.8.39/scope.md), [`dev/ROADMAP.md`](../../../ROADMAP.md)).

## 4. Dedicated Independent Adversarial Alignment Review

- **Reviewer:** `808b6b10` (independent read-only adversarial review of Part A, Part B, 68/68 named test witnesses, and CUDA review closure).
- **Verdict:** Initial `REQUEST_CHANGES` on `093f0aa33` (3 Part B findings: `GroupBySpec` -> `CollapseOptions`, `current-owner-authority.json` `mcp-adapter/requirements.md`, `ce-observations.test.ts` count) -> remediated at `3077a5431` -> **`APPROVE`** (15/15 read-only checks exit `0`).

## 5. Final Candidate Qualification (`914d8739b564a6f1edf06e72615004569fa62a81`, merged `8bd418b76`, `seq-442`)

- **Carbon-Medium Adversarial Code Review & Remediation (`seq-442`):** Independent read-only review (`carbon-reviewer`, `Gemini 4 Carbon (Medium)`) surfaced 4 real findings (`F-01` GraphOrEdge frozen-preflight auth precedence across Rust/SDK/Python/TS; `F-02` `ADR #107` reachable-class `source_type` check + pre-embed filter validation; `F-03` grouped `ce_windows` offline-reranker fail-closed admission; `F-04` Python `pack_evidence` container validation parity). All 4 were fixed via RED->GREEN TDD (`936a1769e`) alongside Slice 50/60 CI & runner wiring (`7cf903ca4`, `914d8739b`) and re-audited **`APPROVE` (`0 P0 / 0 P1 / 0 P2`)**.
- **Full Clean Local Gate (`scripts/agent-verify.sh` on `914d8739b`, clean env stripping `FATHOMDB_*`):** **exit `0`** (`69/70` suites passed, `1` canonical skip `test-surrealdb-competitive-driver`, `0` failed, `0` excluded, `agent-security`: `0` violations/blockers/downgrades, `AC-036`/`037`/`050a`/`050c` clean; receipt `/mnt/data/fathomdb/0.8.37/slice-70-qualification/914d8739b564a6f1edf06e72615004569fa62a81/verifier/{result.json,rawverify.log}`).
- **2-Core Concurrency (`taskset -c 0,1 bash scripts/check-low-core-concurrency.sh` on `914d8739b`):** **exit `0`** (`3x2`, cpus `0,1`; `low-core.log`).
- **Release Dry-Run & Packaging Gates (`914d8739b`):** `bash scripts/release/local-dry-run.sh` (`5/5` GREEN), `scripts/check-pinned-override-rot.py --root .` (exit `0`), `mkdocs build --strict` (`0.70 s`, zero warnings).
- **`AGENT_LONG=1` Long-Running Variants (`b23eca398`, `p1-2-receipt.json`):** **exit `0`** — `ac_021_zero_sqlite_schema_warnings_under_concurrent_reads_and_ddl` (`--features operator`, genuine `60 s` window: `60` add/drop cycles, `60` rebuilds, `sqlite_schema = 0`), `cursor_read_after_write` (`AC-059b`, `4.60 s`), and `durability_soak` (`AC-034a/b`, `24.68 s`).
- **Local Single-RTX-3090 CUDA `12.6.68` (`GPU 0`, `sm_86`, driver `580.196.07`, `--features embed-cuda,rerank-cuda`, `FATHOMDB_EMBED_DEVICE=cuda:0 FATHOMDB_RERANK_DEVICE=cuda:0 FATHOMDB_REQUIRE_LIVE=1`):** **exit `0`** (`81 s`) — `fathomdb-embedder::ce_windows` (`7/7`), `fathomdb-engine::rerank::tests` (`30/30`), `fathomdb-engine::slice50_query_vector::real_default_embedder` (`1/1`). *Honest gap disclosure:* `scripts/test-feature-complete.sh` remains offline-blocked on cached FP32 `model.onnx` digest mismatch (`c92689ec...` != pinned `4346fadab...`) and absent `onnx` wheel; hosted T4 (`release.yml`) and Jetson Orin (`jetson-tegra-cuda-evidence.yml`) CUDA gates run upon authorized tag/workflow dispatch.
- **Slice 40B Bounded CPU Campaign (`b23eca398`, `400/500` timed calls, CPUs `0..3`, `$0`):** **PASS** (`data/0.8.37/slice-40/40b-cpu-campaign.json`: `M02 p95 = 53.68 ms <= 71.2 ms`, `M03 p95 = 83.18 ms <= 111.5 ms`, all 8 cells `invariants_ok: true`, `VmHWM = 287.99 MiB`).
- **Hosted Cross-OS CI on `main`:** Prior `6cbb933b4` passed all 27 active jobs (`CI` `49263286768`, `CodeQL` `49263285301`, `Publish public documentation` fail-closed skip `49263286668`); fresh cross-OS `CI` + `CodeQL` runs on `main` triggered for the `8bd418b76` / `seq-442` remediation merge.

## 6. Held Pre-Publish & Publication Actions (Require Owner Authorization)

*(CUDA `13.0` deferral out of `0.8.37` and placement in `0.8.39` is already owner-ratified under `seq-441`.)*

1. Audit npm Trusted Publisher settings for `fathomdb` (`https://www.npmjs.com/package/fathomdb/access`) and crates.io/PyPI OIDC publishers.
2. Execute `bash scripts/release/configure-tag-cuda-route.sh --pre-tag v0.8.37`, push annotated tag `v0.8.37`, run `configure-tag-cuda-route.sh v0.8.37`, monitor `release.yml`, dispatch `jetson-tegra-cuda-evidence.yml` + `docs-pages.yml` on distinct `RELEASE_SHA` after flipping `pages_publication_authorized: true`, and verify live registry installs + GitHub Release + Docs Pages before declaring `0.8.37` published.
