---
title: FathomDB 0.8.36 Slice 10 Status
status: COMPLETE
target_release: 0.8.36
slice: 10
date: 2026-12-07
---

# Slice 10 Status — Prework Execution, Repo Cleanup, Security Hygiene & `0.8.35` Benchmark Fixes (`0.8.36`)

## Delivered

- **WS-1 (Worktree Provisioning, `S0-P1`):** Provisioned checkout-owned `.venv`
  with non-editable native `fathomdb` wheel and `.cache/agent/python-native.json`
  receipt, root `node_modules/`, and `src/ts/node_modules/`.
- **WS-2 (Security Audit & Dependency Hygiene, `S1-P3`, `S1-P4`, `S1-P5`):**
  - Updated `.github/workflows/security-audit.yml`: moved eval-only
    `experiments/comp_drivers/surrealdb/Cargo.lock` out of blocking
    `rust-supply-chain` into advisory `rust-audit-experiments`
    (`continue-on-error: true`); added `dev/tools/module-boundary-gate/Cargo.lock`
    to blocking `rust-supply-chain`; added advisory `npm-audit-dev-tools`
    (`continue-on-error: true`) for `dev/tools/mermaid/package-lock.json`;
    extended blocking `pip-audit` across `src/python`, `src/python-cli`, and
    `src/python-mcp`; updated `on.pull_request.paths`.
  - Added executable `scripts/tests/test_security_audit_workflow.sh` and wired
    it into `scripts/agent-test.sh` (`fast` tier).
  - Updated `pin-project-lite` (`0.2.17 -> 0.2.19`) in
    `experiments/sdk_drivers/rust/Cargo.lock`.
  - Bumped `src/rust/crates/fathomdb-mcp/Cargo.toml` `sha2` from `"0.10"` to
    `"0.11"` and refreshed root `Cargo.lock` (single `sha2 v0.11.0` resolution).
- **WS-3 (Dead Script, Hook & Historical Prework Cleanup, `S2-P1`, `S2-P2`, `S2-P3`):**
  - Deleted retired `.claude/agents/{implementer,orchestrator,sealed-orchestrator,steward}.md`
    (preserving `.claude/commands/decisions.md`),
    `.claude/hooks/{seat-path-guard,sealed-worktree-guard}.sh`,
    `scripts/tests/test_{seat_path_guard,sealed_worktree_guard}.sh`,
    `scripts/slice90-node-installed-qualification.sh`, paired TS tests
    `src/ts/tests/slice90-installed-{guard.test.ts,qualification.mjs}`,
    `dev/plans/0.8.34/prework/slice-{0..8}.md`, and
    `dev/plans/prompts/0.8.34-start-prompt.md` (preserving
    `dev/plans/0.8.34/prework/slice-9-triage.md` and `0.8.35` prework).
  - Updated coupled references in `AGENTS.md`,
    `dev/plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md`, `.gitignore`,
    `scripts/agent-test.sh`, `docs/generated/contributor-map.md`,
    `scripts/shell-early-consumer-ratchet.txt`, and
    `scripts/shellcheck-sc2312-ratchet.txt`.
  - Marked `dev/design/worktree-branch-{consolidation,consolidator}.md` as
    `status: SUPERSEDED` (`superseded_by: dev/tools/worktree-consolidation.md`),
    updated `dev/design/document-lifecycle.json`, and made the back-pointer in
    `dev/tools/worktree-consolidation.md` acyclic.
- **WS-4 (Stale Doc Baselines & Root OSS Files, `S3-P1`, `S4-P7`, `S6-P1`, `S6-P2`):**
  - Reconciled stale baselines in `dev/ROADMAP.md`, `dev/README.md`,
    `dev/test-plan.md`, `dev/design/migrations.md`, and
    `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md`.
  - Added root `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`,
    `.github/ISSUE_TEMPLATE/{bug_report,feature_request}.md`, and
    `.github/PULL_REQUEST_TEMPLATE.md`.
- **WS-5 (`0.8.35` Benchmark Follow-Ups #3 & #6):**
  - `experiments/sdk_drivers/mcp_driver.py`: enabled `"eager": True` in
    `_store_config(...)` and added untimed `list_stores` readiness polling
    (`_wait_for_store_ready`) at the start of `_run_mcp_stdio_session(...)`
    with `timeout_ms` deadline and fail-fast on `"failed"`. Added
    `eager_store_serves_first_search_without_reopen` in
    `src/rust/crates/fathomdb-mcp/tests/lifecycle.rs` and updated
    `tests/experiments/{test_sdk_benchmark_v2,test_slice25_mcp_driver}.py`.
  - `experiments/adapters/sqlite_fts5.py`: fixed `normalize_gold` to handle
    BEIR `{doc_id: grade}` numeric dicts without regressing structured gold
    dicts or `deterministic_embedding(..., dim=64)`.
  - `experiments/adapters/{lancedb_track1,sqlite_vec_stack,fathomdb_track1}.py`:
    raised default adapter `embed_dim` to `384` (`DEFAULT_EMBED_DIM = 384`) and
    recorded `embed_mode` / `embed_dim` in `summary.json` via callable
    `extra_summary` (preserving `competitive_run.validate_result` exact
    `observed` schema), verified by `tests/experiments/test_slice20_track1.py`.

## Verification

- `bash scripts/setup-python-owned.sh --check-ownership`: PASS
- `actionlint -config-file .github/actionlint.yaml .github/workflows/security-audit.yml`: PASS
- `bash scripts/agent-lint-shell.sh`: PASS
- `./scripts/agent-lint-md.sh` & `./scripts/agent-lint-docs.sh`: PASS
- `python3 scripts/generate-public-docs.py --check`: PASS
- `python3 scripts/check-public-doc-truth.py`, `bash scripts/check-design-refs.sh`,
  `python3 scripts/check-design-lifecycle.py`, `bash scripts/check-dev-hygiene.sh`: PASS
- `cargo clippy -p fathomdb-mcp --all-targets -- -D warnings && cargo test -p fathomdb-mcp`: PASS
- `.venv/bin/ruff check experiments tests/experiments`: PASS
- `.venv/bin/python -m pytest -q tests/experiments/test_slice20_track1.py tests/experiments/test_slice25_mcp_driver.py tests/experiments/test_sdk_benchmark_v2.py`: `25 passed, 3 skipped`
- `cd src/ts && npm run typecheck && npm test`: `696 passed, 0 failed, 0 skipped`
- `./scripts/agent-test.sh --tier=fast` (`54/56` passed initially; regenerated
  `docs/generated/contributor-map.md` SHA pin for `scripts/agent-test.sh`, then
  re-verified `test_pages_site.sh` `20/20`, `test_tegra_pages_retention.sh`
  `45/45`, and `npm_config_cache=/tmp/fathomdb-npm-cache bash scripts/tests/test_idempotent_republish.sh` PASS)
- Independent read-only adversarial diff review (`Model: "pro"`): `VERDICT: APPROVE` (`0` findings)
