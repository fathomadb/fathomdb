---
title: FathomDB 0.8.38 Slice 10 — Baseline ADRs, Traceability & Release Hygiene Plan
status: DRAFT
target_release: 0.8.38
date: 2026-12-18
---

# Slice 10 Plan — `BASELINE-ADRS-AND-HYGIENE`

**Profile:** `Full` (scoped per [`plan.md`](../plan.md) & locked Gate 1 rulings [`seq-447`, `seq-448`](../prework/gate-1-rulings.md)).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s10` (branch `feat/0.8.38-s10` cut from `dev/0.8.38` at `28d4556d7`).
**Sole State Writer:** Coordinator owns `release-state-0.8.38.json`, `STATUS-0.8.38.md`, and `steward-ledger.jsonl`; Slice `10` worker never edits those files.

## 1. Scoped Requirements & Acceptance Criteria

1. **`S10-AC-1` (Authoritative `0.8.38` ADRs & Decision Index):**
   - Author `dev/adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md` (Decision `#108`) encoding locked `seq-447` + `seq-448` contracts (`G1-LOCK-PROTOCOL`, `G1-API-AND-ERROR`, Spike A `A1`–`A6` & `P1`–`P4`):
     - Dual-lockfile protocol (`<db>.lock` exclusive writer + never-unlinked `<db>.rlock` shared reader / exclusive bootstrap & offline maintenance, canonical order `.lock -> .rlock`).
     - Writer holds `.rlock` exclusively during `fresh_database || will_migrate` (including `migrate: true`), then releases `.rlock` while retaining `.lock`.
     - Full offline exclusive exclusion matrix (`migrate`, `recover`, `compact_offline`, `data-plane-integrity`, `complete-erasures`, writable `export_logical_archive_v2`, `import_logical_archive_v2`, `restore_migration_backup`, offline `check-integrity`).
     - `open_readonly` stats `<db>` before touching `.rlock` (`create_if_missing=false` zero footprint), never unlinks `.rlock`, enforces `O_NOFOLLOW|O_CLOEXEC` / `FILE_FLAG_OPEN_REPARSE_POINT`, emits `tracing::warn!` on NFS/SMB/CIFS/FUSE/remote/UNC, and gates `0555` RO-dir `immutable=1` fallback on `.rlock` `EACCES`/`EROFS` + uncontended read-only `.lock` `try_lock_shared()` + `!shm` + `wal_len == 0` (covering both `SQLITE_READONLY_DIRECTORY (1544)` and `0`-byte `-wal` `SQLITE_CANTOPEN (14)`).
     - Mutation-free `open_readonly` primary `self.connection` (`SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NO_MUTEX` + `PRAGMA query_only = ON`) + centralized `require_writable()?` (`EngineError::ReadOnly`, 7-layer `49 -> 50`) + `VACUUM INTO` export path on `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = OFF` (Spike A `P4`) + RO `drain()` bounded no-op + cross-process cache coherence + MCP `SC-10`/`SC-11` (`telemetry_dir` forbidden whenever any configured/roots/hosted store is RO).
   - Author `dev/adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md` (Decision `#109`) encoding locked `seq-448` contracts (`G1-LITESTREAM-GDPR`, Spike B `B1`–`B6` & `R1`–`R4`, plus Slice `50` coordinated WAL checkpoints):
     - Stage 1 Path B (`Engine::backup` / `VACUUM INTO` + `.sha256` + `doctor verify-export`; explicit `Queued`-erasure visibility) and Path A (opt-in `WalReplicationMode::ExternalLitestream`).
     - Option 2 close policy (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, SQLite default — explicitly citing Spike B `R1` 100% silent copy loss and `R2b` B-tree corruption under Option 1 vs. `50/50` live-Litestream restart preservation under Option 2).
     - `PRAGMA wal_autocheckpoint = 0` on **all** writable connections (writer + `open_runtime_connection` projection workers, Spike B `B4`), fail-closed `PhysicalErasurePolicy::ExplicitMaintenance` enforcement on fresh & existing DBs, `~1.16 µs` `stat("-wal")` health gauge + warning threshold in `Engine::status()` / `doctor` (`R4`), `Engine::compact` kept `PASSIVE`-only, and tested GDPR maintenance handoff.
     - Coordinated post-`drain()` & outer-loop bulk-ingest WAL checkpoint bounds (`PRAGMA wal_autocheckpoint = 1000` default in `Standard`, `PASSIVE` + unpinned-only `busy_timeout(0)` `RESTART` within remaining `drain()` timeout budget, never inside `Engine::write()`).
   - Index `#108` and `#109` in `dev/adr/ADR-0.6.0-decision-index.md` (updating the header numbering-range sentence to append `0.8.38 ADRs assigned #108–#109`) and add non-destructive `Amended by` pointers to `ADR-0.6.0-database-lock-mechanism-reader-pool-revision.md`, `ADR-0.6.0-database-lock-mechanism.md`, `ADR-0.6.0-durability-fsync-policy.md`, `ADR-0.8.28-explicit-erasure-maintenance.md`, and `ADR-0.8.32-durability-sync-mode-and-power-loss-oracle.md`.
2. **`S10-AC-2` (Post-`0.8.37` Baseline Reconciliation & Additive `0.8.38` Traceability):**
   - Update stale `0.8.36` baseline citations to published `v0.8.37` (`55d4ae660` / `2026-12-14`) across `dev/needs.md`, `dev/requirements.md`, `dev/acceptance.md`, `dev/traceability.md`, `dev/ROADMAP.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, and `dev/design/fathomdb-data-plane-architecture-v2.md`.
   - Fix stale AC rows in `dev/acceptance.md` (`AC-040a` doctor verb count, `AC-074`/`AC-079`, and `AC-024a/b` Current applicability distinguishing writer-vs-writer exclusion from concurrent `open_readonly` admission while keeping `AC-024b` byte-identity).
   - Append additive `0.8.38` subsections (`N38-RO`/`N38-REP`/`N38-WAL`, `R38-*`, `AC38-*`, and `0.8.38` traceability table) WITHOUT introducing synthetic `NEED-*` tokens (`scripts/check-traceability-contracts.py` exit `0`). Do not delete or renumber locked `0.6.0` IDs.
3. **`S10-AC-3` (Recovery Anchor Fold, Complete Runtime/Test/Doc Anchor Update & Lifecycle Hygiene — `P2-1`, `S2-P3`):**
   - Fold `dev/design/recovery-0.8.25.md` (`## Projection generation`) into `dev/design/recovery.md#projection-generation`.
   - Write a failing RED unit test in `fathomdb-engine` validating that every `RecoveryHint.doc_anchor` emitted by **both** `errors.rs` (`map_open_sqlite_error`) **and** `open.rs` (`projection_generation::bootstrap`) points to `design/recovery.md#<slug>` and resolves to an existing heading slug in `dev/design/recovery.md` (no reference to `recovery-0.8.25.md`).
   - Update **both** runtime sites (`src/rust/crates/fathomdb-engine/src/errors.rs` `OpenStage::ProjectionGeneration` arm AND `src/rust/crates/fathomdb-engine/src/open.rs` `projection_generation::bootstrap` error map) from `"design/recovery-0.8.25.md#projection-generation"` to `"design/recovery.md#projection-generation"`.
   - Explicitly authorized spec-level anchor test update: update the expected anchor literal in `src/rust/crates/fathomdb-engine/tests/durability_open_path.rs` (`EXPECTED_PROJECTION_GENERATION` / `slice40_projection_generation_corruption_shape`) to `"design/recovery.md#projection-generation"` so the integration suite validates the consolidated anchor.
   - Update all `5` maintained doc references (`dev/design/errors.md`, `dev/design/recovery.md`, `dev/design/engine.md`, `dev/interfaces/contracts/projections.md`, `dev/interfaces/README.md`) to reference `dev/design/recovery.md#projection-generation`.
   - Execute exact `check-design-lifecycle.py`-compliant supersession of `dev/design/recovery-0.8.25.md`:
     - Set YAML front matter `status: SUPERSEDED` + supersession banner pointing to `dev/design/recovery.md#projection-generation` in `dev/design/recovery-0.8.25.md`.
     - In `dev/design/document-lifecycle.json`, set `"class": "superseded"`, `"owner": "dev/design/recovery.md"`, and `"successor": "dev/design/recovery.md"` on `dev/design/recovery-0.8.25.md`.
     - In `dev/design/current-owner-authority.json`, **delete** the `dev/design/recovery-0.8.25.md` profile entry (and merge any unique witness paths such as `rebuild_projections.rs` into `dev/design/recovery.md`'s sorted `implementation_witness` array) and update `dev/design/README.md`.
   - For worktree consolidation docs (`S2-P3b`): update `scripts/worktree-consolidator.py` header docstring to cite `dev/tools/worktree-consolidation.md`; **KEEP** `dev/design/worktree-branch-consolidation.md` and `dev/design/worktree-branch-consolidator.md` in place as `"class": "superseded"` records (they are already properly classified in `document-lifecycle.json` and cited by `dev/tools/worktree-consolidation.md`), avoiding unnecessary catalog churn.
4. **`S10-AC-4` (Version-Pin, Lockfile, SBOM & Smoke Script Hardening — `P7-01`, `P7-02`, `S1-P3a`):**
   - `P7-01` (`scripts/set-version.sh`, `scripts/release/local-dry-run.sh`, `scripts/verify-release-gates.sh`):
     - Refactor `set_cargo_lock_axis_w_versions`, `read_cargo_lock_package_version`, and `_cargo_lock_package_version_line` in `scripts/set-version.sh` to accept `(lockfile, expected_crate_list)` so root `Cargo.lock` validates all `12` Axis-W workspace crates while `experiments/sdk_drivers/rust/Cargo.lock` syncs and verifies its exact `6` Axis-W crates (`fathomdb-embedder`, `fathomdb-engine`, `fathomdb-query`, `fathomdb-schema`, `fathomdb-sdk`, `fathomdb-vector-simd`) without disturbing Axis-E `fathomdb-embedder-api` (`0.8.0`) or `fathomdb-sdk-benchmark-driver` (`0.1.0`).
     - Update `scripts/tests/test_set_version.sh` and `scripts/tests/test_verify_release_gates.sh` throwaway fixtures to copy/snapshot/restore `experiments/sdk_drivers/rust/Cargo.lock` and assert `--workspace` updates + `--check-files` drift detection on it.
     - Wire `python3 "$ROOT/scripts/release/check-version-pins.py" --version "$WS_VERSION"` into `scripts/release/local-dry-run.sh` (using workspace version) and `scripts/verify-release-gates.sh` (guarded by an explicit `RELEASE_GATES_SKIP_VERSION_PINS=1` test seam matching `RELEASE_GATES_SKIP_GIT_REACH` so existing synthetic-version fixture tests in `test_verify_release_gates.sh` stay green, plus dedicated positive and negative `check-version-pins.py` tests using a minimal git fixture inside `test_verify_release_gates.sh`).
   - `P7-02` (`scripts/release/smoke/*`):
     - Use a unified retry budget (default `12` attempts × `15s` delay = `165s` max wait, overridable via script env vars) with strict integer validation (`attempts >= 1`, `delay >= 0`) in both Bash and PowerShell.
     - In `smoke-pypi-wheel.{sh,ps1}` and `smoke-pypi-mcp.{sh,ps1}`: raise default retry window and add `--no-cache-dir` (placed compatibly or with lockstep `test_smoke_scripts.sh` updates).
     - In `smoke-npm-package.{sh,ps1}`: wrap `npm install` in bounded transient-error retry (`ETARGET`, `E404`, `No matching version found for`), keeping `Write-Error ... -ErrorAction Continue` under `$ErrorActionPreference = 'Stop'` and **never printing raw `npm-install.log`** (always routing error output through `node "$consumer" inspect` so `NPM_TOKEN` / `Authorization: Bearer` redaction stays intact).
     - In `smoke-crates-sdk.sh`, `smoke-crates-cli.sh`, and `smoke-crates-mcp.sh`: add bounded transient retry matching Cargo partial-index propagation errors (`no matching package named`, `failed to select a version for the requirement`, `404`), cleaning any partial `Cargo.lock` before retrying `cargo generate-lockfile` in `smoke-crates-sdk.sh`.
     - Update `scripts/tests/test_smoke_scripts.sh` assertions in lockstep and add `PATH`-shim behavioral retry + token-redaction tests.
   - `S1-P3a`: Add an exact-path rule for `experiments/configs/release-0825-slice71b-probe.Cargo.lock` (`action = "exclude"`, `reason = "fixture"`, noting historical `0.8.25` probe lockfile) in `scripts/sbom-survey/tiers.toml` and verify `scripts/sbom-survey/tests/test_tiering.py`.
5. **`S10-AC-5` (Online Security Audit Triage — `S1-P2`):**
   - Author `dev/plans/0.8.38/slice-10/security-audit-triage.md` recording live GitHub `security-audit.yml` run `49453254497` (`2026-12-15`) and Dependabot open alerts:
     - Shipped Python `pip-audit`: `PASS`; shipped npm (`root & src/ts`): `PASS`; shipped Dependabot alerts: `0` (open alerts are non-shipped `dev/tools/mermaid`, `experiments/comp_drivers/surrealdb`, `python/uv.lock`).
     - Note that `Run cargo deny check` exited `1`, which caused `Run cargo audit` (root, `module-boundary-gate`, `sdk_drivers/rust`) to be skipped; also record the `3` non-shipped `continue-on-error: true` failures (`rust-audit-experiments`, `pip-audit-experiments`, `npm-audit-dev-tools`) and recommend adding `if: always()` to `Run cargo audit` in a follow-up CI hardening check.
     - Accurate Rust advisory classification:
       - `RUSTSEC-2026-0592` (`url 2.5.8`, patched `>= 2.5.9`): **shipped normal runtime transitive dependency** of `fathomdb-engine` via `jsonschema 0.18.3` AND optional (`default-embedder`) runtime dependency of `fathomdb-embedder` via `ureq 2.12.1` (plus dev-dep `httpmock 0.8.3`). **Action:** keep `deny.toml` `RUSTSEC-2024-0436` (`paste 1.0.15`, actively present via `gemm 0.19.0 -> candle-core-fathomdb 0.13.0`) intact; track `cargo update -p url` (`>= 2.5.9`) explicitly for online execution (Slice `10` if network allows, otherwise hard gate before Slice `60` `security-audit.yml` qualification).
       - `RUSTSEC-2026-0457` (`rmcp < 3.7.0`, OAuth SSRF), `RUSTSEC-2026-0461` (`rmcp < 3.6.0`, Streamable HTTP server tool cache), `RUSTSEC-2026-0462` (`rmcp < 3.9.0`, Streamable HTTP client body buffering): all reside in uncompiled `auth` / `transport-streamable-http-*` features (`fathomdb-mcp` compiles only `["server", "macros", "transport-io"]` and dev `["client", "transport-async-rw"]`). Retain `rmcp = "=3.5.1"` per `S1-P7` in Slice `10` and document the explicit pre-Slice-`60` choice (`deny.toml` uncompiled-feature ignores vs. owner-approved `rmcp >= 3.9.0` bump).
6. **`S10-AC-6` (Bounded Tracked Sediment & Stale Doc Cleanup — `S2-P2`, `S2-P4`, `S6-01`, `S6-02`):**
   - `S2-P2` (scripted reference guard overriding `prework/slice-2.md` misclassifications): Before deleting ANY candidate file under `dev/plans/0.8.{35,36,37}/`, run a scripted reference scan across ALL tracked files (`dev/plans/release-state-*.json`, `dev/plans/runs/STATUS-*.md`, `dev/plans/**/*.md`, `dev/interfaces/**`, `dev/adr/**`, `dev/ROADMAP.md`, `scripts/**`). Explicitly **PROTECT** `dev/plans/0.8.37/slice-40/40a-full-attempt1.json`, `40a-full-attempt2.json`, `owner-pause-review.md`, `owner-pause-receipt.json`, `40b-continuation-lock.md`, `slice-70/cuda-review-closure.md`, and `dev/plans/0.8.36/slice-55/qualification/*` (referenced by `0.8.36/slice-55/status.md` via shell var `q=...`), deleting ONLY verified zero-reference intermediate prework/scratch dumps.
   - `S2-P4` & `S6-01`: Refresh stale root `ROADMAP.md` (align with `0.8.37` shipped / `0.8.38` scope, remove shipped Path A/`sqlite-vec` deferred items) and add supersession/refresh notes to `dev/notes/ac013-ac019-canonical-scale-policy.md`, `dev/notes/production-readiness/PATH-TO-PRODUCTION-CHECKLIST.md`, `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md`, and `dev/notes/agent-storage-sdk/03-fathomdb-agent-storage-proposal.md`.
   - `S6-02`: Fix already-stale SDK/interface-index/contributor claims (`docs/reference/python-api.md` `close()`/`drain()`, `docs/reference/typescript-api.md` `close()`/`drain()`, `docs/reference/rust-sdk.md` & `docs/reference/rust-api.md` `create_if_missing=false` wording verified against `open.rs` & `dev/interfaces/contracts/open-config.md`, `docs/contributing/index.md` obsolete `sqlite-vec` LSan note, `dev/interfaces/README.md` `rust.md` type/function counts). Keep all `0.8.37` version pins and `"newest published release: 0.8.37"` unchanged (`agent-lint-docs.sh` and `check-public-doc-truth.py` exit `0`).

## 2. Blast Radius & Explicit Non-Goals

- **Rust code & test blast radius:** Two `RecoveryHint.doc_anchor` string literals (`fathomdb-engine/src/errors.rs` and `fathomdb-engine/src/open.rs`), 1 new unit test in `fathomdb-engine` validating all `RecoveryHint.doc_anchor` slugs against `dev/design/recovery.md`, and 1 spec-level expected-anchor update in `fathomdb-engine/tests/durability_open_path.rs`. Zero schema, wire, SDK API, or lock behavior changes.
- **Scripts blast radius:** `scripts/set-version.sh`, `scripts/release/local-dry-run.sh`, `scripts/verify-release-gates.sh`, `scripts/release/smoke/smoke-{pypi-wheel,pypi-mcp,npm-package}.{sh,ps1}`, `scripts/release/smoke/smoke-crates-{sdk,cli,mcp}.sh`, `scripts/sbom-survey/tiers.toml`, `scripts/worktree-consolidator.py`, plus unit tests in `scripts/tests/`.
- **Docs/Design/ADR/Plans blast radius:** Listed in `S10-AC-1`..`S10-AC-6` above.
- **Explicit Non-Goals:**
  - Never touch `/home/coreyt/projects/fathomdb` (skip `S2-P1` untracked primary-checkout drafts per `TC-RUBRIC-5`).
  - Never bump workspace version `0.8.37 -> 0.8.38` or flip `"newest published release: 0.8.37"` (Slice `60`).
  - Never touch `scripts/governed-surface-pin.json` (Slices `30`/`40`).
  - Never remove `RUSTSEC-2024-0436` from `deny.toml` / `.cargo/audit.toml`.
  - Never alter immutable historical receipts (`S2-P7`: `CHANGELOG.md`, `docs/release-notes/*`, `docs/benchmarks/index.md`, `dev/perf-history/*`, ledgers, historical `release-state-*.json` / `STATUS-*.md`).
  - Zero retrieval, ranking, embedder, reranker, or CUDA `13.0` scope (`seq-445`).

## 3. Verification Gate (Slice 10)

- `cargo test -p fathomdb-engine --lib errors` (RED before `errors.rs` + `open.rs` anchor update -> GREEN after)
- `cargo test -p fathomdb-engine --test durability_open_path`
- `bash scripts/tests/test_set_version.sh`
- `bash scripts/tests/test_verify_release_gates.sh`
- `bash scripts/tests/test_smoke_scripts.sh`
- `.venv/bin/pytest scripts/tests/test_worktree_consolidator.py` (using checkout-owned `.venv`, never bare `python3`)
- `.venv/bin/pytest scripts/sbom-survey/tests/test_tiering.py`
- `python3 scripts/check-traceability-contracts.py`
- `python3 scripts/check-design-lifecycle.py`
- `python3 scripts/check-architecture-authority.py`
- `python3 scripts/check-public-doc-truth.py`
- `python3 scripts/release/check-version-pins.py`
- `bash scripts/check-release-state-views.sh`
- `bash scripts/agent-lint-md.sh`
- `bash scripts/agent-lint-docs.sh`
- `bash scripts/agent-lint.sh` (includes `shellcheck`, `actionlint`, `clippy`, `rustfmt`, `module-boundaries`, `md`)
