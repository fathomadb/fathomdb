---
title: FathomDB 0.8.36 Slice 10 Plan — Prework Execution, Repo Cleanup, Security Hygiene & 0.8.35 Benchmark Fixes
status: APPROVED
target_release: 0.8.36
slice: 10
date: 2026-12-07
---

# Slice 10 Plan — Prework Execution, Repo Cleanup, Security Hygiene & `0.8.35` Benchmark Fixes (`0.8.36`)

## 1. Goal & Scope

Execute all owner-ratified Phase 1 Slice 10 prework triage items from
[slice-9-triage.md](../prework/slice-9-triage.md) (`S0-P1`, `S1-P3`, `S1-P4`,
`S1-P5`, `S2-P1`, `S2-P2`, `S2-P3`, `S3-P1`, `S6-P1`, `S6-P2`, Slice 10 parts
of `S4-P7`) plus the two owner-approved `0.8.35` benchmark follow-ups (#3
`fathomdb-mcp` eager-open/`p99` tail fix and #6 Track 1 `normalize_gold` `qrels`
and 384-d vector-parity metadata) on `dev/0.8.36` (rebased onto `origin/main`
`5e9eb7359`), establishing a clean, provisioned, lint-green baseline before
Slice 20 test consolidation and Phase 2 Path A (`Slices 30–70`).

## 2. Non-Goals

- No engine test-binary consolidation or `.config/nextest.toml` changes (Slice 20).
- No Path A vector code, `fathomdb-vector-simd` promotion, Schema `41` edits,
  or `sqlite-vec` changes (Slices 30–50).
- No edits to `dev/plans/release-state-0.8.35.json`, `dev/plans/runs/STATUS-0.8.35.md`,
  or `dev/plans/0.8.35/prework/slice-8.md` while `v0.8.35`'s publication
  receipt is still pending on `origin/main` (defer `release-state-0.8.36.json`
  activation and `0.8.35/prework/slice-8.md` pruning until `v0.8.35` receipt
  lands on `origin/main`).
- No `Cargo.toml` workspace version bump (`0.8.35 -> 0.8.36`) until post-`v0.8.35`
  activation / Slice 70.
- No CPU embedder backend swaps (`ort`/int8 BGE) or multi-hop ranking changes
  (deferred to `0.8.38`, [0.8.38/scope.md](../../0.8.38/scope.md)).

## 3. Workstreams

### WS-1: Full Owned Worktree Provisioning (`S0-P1`)

1. Run `bash scripts/setup-python-owned.sh --provision` in
   `/mnt/data/worktrees/fathomdb-0.8.36` to build and install the checkout-owned
   non-editable native `fathomdb` wheel and write `.cache/agent/python-native.json`.
2. Run `cd src/ts && npm ci` to provision checkout-owned TypeScript test/typecheck
   dependencies (never symlink or share `node_modules` or `.venv`).
3. Verify `bash scripts/setup-python-owned.sh --check-ownership` passes cleanly.

### WS-2: Security Audit & Dependency Hygiene (`S1-P3`, `S1-P4`, `S1-P5`)

1. **Isolate eval-only `surrealdb` audit (`S1-P3`):**
   - In `.github/workflows/security-audit.yml`, move
     `cargo audit --file experiments/comp_drivers/surrealdb/Cargo.lock` out of
     the blocking `rust-supply-chain` job into a dedicated advisory job
     (`rust-audit-experiments`, `continue-on-error: true`), mirroring
     `pip-audit-experiments`, so non-shipped competitor CVEs do not mask root
     workspace advisories on `main`.
   - Refresh yanked `pin-project-lite 0.2.17` in
     `experiments/sdk_drivers/rust/Cargo.lock` (`cargo update -p pin-project-lite`).
2. **Close secondary `security-audit.yml` blind spots (`S1-P5`):**
   - Add `dev/tools/module-boundary-gate/Cargo.lock` to the blocking
     `rust-supply-chain` audit, add `src/python-cli/pyproject.toml` and
     `src/python-mcp/pyproject.toml` checks to `pip-audit` (verifying zero
     runtime deps), and audit `dev/tools/mermaid/package-lock.json` in a
     dedicated **advisory** job (`npm-audit-dev-tools`, `continue-on-error: true`,
     mirroring `rust-audit-experiments`, so non-shipped `puppeteer`/`mermaid-cli`
     transitives never cause false-red blocking runs on `main`), updating
     `paths:` triggers accordingly.
   - Validate `.github/workflows/security-audit.yml` with `actionlint` (never
     `yaml.safe_load`), add `scripts/tests/test_security_audit_workflow.sh`,
     and **wire it into `scripts/agent-test.sh` (`fast` tier)** so
     `scripts/check-agent-test-tier-totality.sh` passes.
3. **Align `fathomdb-mcp` `sha2` (`S1-P4`):**
   - Bump `sha2` in `src/rust/crates/fathomdb-mcp/Cargo.toml` from `"0.10"` to
     `"0.11"` (matching all other workspace crates), update `Cargo.lock` via
     `cargo update -p fathomdb-mcp`, and verify `cargo test -p fathomdb-mcp`.

### WS-3: Dead Script, Hook & Historical Prework Cleanup (`S2-P1`, `S2-P2`, `S2-P3`)

1. **Retire legacy Steward/Orchestrator `.claude/` hooks, agents & obsolete `0.8.26` script (`S2-P1`):**
   - Delete `.claude/agents/{orchestrator,sealed-orchestrator,steward,implementer}.md`
     (preserving `.claude/commands/decisions.md`),
     `.claude/hooks/{seat-path-guard,sealed-worktree-guard}.sh`,
     `scripts/tests/test_seat_path_guard.sh`,
     `scripts/tests/test_sealed_worktree_guard.sh`,
     `scripts/slice90-node-installed-qualification.sh`, and its paired TypeScript
     tests `src/ts/tests/slice90-installed-guard.test.ts` and
     `src/ts/tests/slice90-installed-qualification.mjs` in lockstep (preventing
     `verify-ts` / `npm test` breakage).
   - Update `AGENTS.md` (remove the `.claude/agents/` path citation so
     `scripts/check-agents-md-paths.py` passes once `.claude/agents/` has zero
     tracked files), `dev/plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md`
     (remove `.claude/agents/` enumeration reference), and `.gitignore` (prune
     un-ignore entries/comments for the deleted `.claude/agents/` and
     `.claude/hooks/` paths).
   - Unwire `test_seat_path_guard.sh` and `test_sealed_worktree_guard.sh` from
     `scripts/agent-test.sh` and remove `scripts/tests/test_seat_path_guard.sh`
     from `scripts/shell-early-consumer-ratchet.txt` and
     `scripts/shellcheck-sc2312-ratchet.txt`.
   - Audit `scripts/tests/test_check_transcript_hygiene.sh` and
     `scripts/lib/agent-state-paths.sh` comments/fixtures to confirm zero broken
     path references after deleting `test_seat_path_guard.sh`.
2. **Prune unreferenced `0.8.34` prework files (`S2-P2`):**
   - Delete `dev/plans/0.8.34/prework/slice-{0..8}.md` and
     `dev/plans/prompts/0.8.34-start-prompt.md` (`0` references in
     `release-state-0.8.34.json` `design_refs`; verify with
     `scripts/check-design-refs.sh`).
   - Keep `dev/plans/0.8.34/{prework/slice-9-triage.md,slice-*/}` intact and
     leave `dev/plans/0.8.35/prework/slice-8.md` untouched until `v0.8.35`
     publication closes.
3. **Supersede stale worktree consolidation design docs (`S2-P3`):**
   - Update `dev/design/worktree-branch-{consolidation,consolidator}.md` to
     `status: SUPERSEDED` (`superseded_by: dev/tools/worktree-consolidation.md`),
     update `dev/design/document-lifecycle.json` (`"class": "superseded"`,
     `"owner": "dev/tools/worktree-consolidation.md"`,
     `"successor": "dev/tools/worktree-consolidation.md"`), and update the
     back-pointer in `dev/tools/worktree-consolidation.md` in the same commit
     so supersession is acyclic and `scripts/check-design-lifecycle.py` and
     `scripts/lint-design-status.sh` pass cleanly.

### WS-4: Stale Doc Repairs & Minimal Standard OSS Root Files (`S3-P1`, `S4-P7`, `S6-P1`, `S6-P2`)

1. **Reconcile stale governance & design baselines (`S3-P1`, `S4-P7`, `S6-P1`):**
   *(Note: broken `docs/{index,getting-started/index,compatibility/index}.md`
   `0.8.35` release-notes/status links were already resolved on `origin/main`
   commit `20afb2db6` before rebase.)*
   - Reconcile stale baseline statements in `dev/ROADMAP.md` (`Latest published
     public release: 0.8.34`), `dev/README.md` (Schema `40`), `dev/test-plan.md`
     (Phase 1/2 `0.8.36` entries), `dev/design/migrations.md` (advance baseline
     from `0.8.32`/Schema `39` to `0.8.34`/Schema `40` + opt-in SDK migration),
     and `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md`
     (note Path A scheduled in `0.8.36` Phase 2 while `T1` chunking hold remains
     active).
2. **Add minimal standard OSS root files (`S6-P2`):**
   - Add root `CONTRIBUTING.md` (linking to `docs/contributing/index.md` and
     `AGENTS.md`), `SECURITY.md` (vulnerability reporting & supported versions),
     `CODE_OF_CONDUCT.md` (Contributor Covenant), and minimal
     `.github/ISSUE_TEMPLATE/{bug_report,feature_request}.md` (each carrying an
     H1 after YAML frontmatter to satisfy `markdownlint` `MD041`) +
     `.github/PULL_REQUEST_TEMPLATE.md`.

### WS-5: `0.8.35` Benchmark Follow-Ups (#3 MCP `p99` Eager-Open & #6 Track 1 `normalize_gold` / Vector Parity)

1. **MCP `p99` eager-open / tail fix (`0.8.35` finding #3):**
   - Update `experiments/sdk_drivers/mcp_driver.py`:
     - Set `"eager": True` in `_store_config(...)` so `fathomdb-mcp` begins
       opening the store at launch.
     - In `_run_mcp_stdio_session(...)` (not `_open_mcp_process`, preserving
       `_run_actuate_isolated_sessions` `len(calls) == 2`), poll untimed
       `tools/call` `name="list_stores"` (`arguments={}`) until
       `structuredContent["stores"]` reports `"readiness": "ready"` (failing
       fast on `"failed"` or `timeout_ms`) before starting the timed query loop,
       so query #1 does not pay cold `Engine::open` + CUDA/Candle model-load
       latency inside the timed window (aligning with `rust`, `python`, and
       `typescript` drivers which open `Engine` prior to timing).
   - Add a `fathomdb-mcp` unit/integration test in `src/rust/crates/fathomdb-mcp/`
     verifying that an `eager: true` managed store opens at `Adapter::new(...)`
     startup, reaches `Ready`, and serves the first `search` call without
     re-opening the store.
   - Update `tests/experiments/test_sdk_benchmark_v2.py` (exact `_store_config`
     assertions) and `tests/experiments/test_slice25_mcp_driver.py` (update
     fake stdio servers in `test_session_local_frozen_evidence_and_fetch_receipt_normalization`
     and `test_timeout_and_typed_is_error_mapping` to answer `list_stores` with
     `readiness: "ready"`, and assert `"eager": True` + untimed `list_stores`
     readiness before timed samples).
2. **Track 1 `normalize_gold` `qrels` fix & fair 384-d vector-parity metadata (`0.8.35` finding #6):**
   - In `experiments/adapters/sqlite_fts5.py`, fix `normalize_gold(raw)` so
     BEIR `{doc_id: grade}` `qrels` dicts (carrying none of the structured gold
     keys and only numeric non-bool grade values) populate `relevant_ids`,
     `cited_ids`, `relevance` (filtering `grade > 0`), and
     `abstain = (len(relevant_ids) == 0)`. Keep `sqlite_fts5.deterministic_embedding`
     default `dim=64` untouched.
   - In `experiments/adapters/lancedb_track1.py` and
     `experiments/adapters/sqlite_vec_stack.py`, raise the adapter default
     `embed_dim` from `64` to `384` (matching BGE-small-en-v1.5 when
     precomputed `embedding` is omitted), and record `embed_mode`
     (`"precomputed"` vs. `"deterministic_hash"`) and `embed_dim` strictly in
     `summary.json` via `sqlite_fts5.evaluate_track1_run(..., extra_summary=...)`
     (never in `result["observed"]` or `observed["settings"]`, preserving
     `competitive_run.validate_result` exact-key validation). In
     `experiments/adapters/fathomdb_track1.py`, record `embed_mode`
     (`"default_bge"` when `embedder == "default"` else `"none"`) and
     `embed_dim` (`384` when `embedder == "default"` else `None`) in
     `extra_summary` (`summary.json`).
   - Add RED → GREEN tests in `tests/experiments/test_slice20_track1.py`
     covering `{doc_id: grade}` `qrels` normalization (positive grades, zero
     grades, empty dict abstention, structured dict non-regression) and
     `summary.json` `embed_dim` / `embed_mode` parity fields.

## 4. TDD & Proportional Verification Plan

- **RED → GREEN:**
  - Write failing tests first for:
    1. `scripts/tests/test_security_audit_workflow.sh` (verifying `surrealdb`
       in advisory `rust-audit-experiments`, `mermaid` in advisory
       `npm-audit-dev-tools`, `module-boundary-gate` in blocking
       `rust-supply-chain`, and `python-{cli,mcp}` in `pip-audit`).
    2. `tests/experiments/test_slice20_track1.py` (BEIR `{doc_id: grade}`
       `normalize_gold` `qrels` test — fails today with `relevant_ids == []`
       and `abstain == True` — plus `summary.json` `embed_dim` / `embed_mode`
       assertions).
    3. `tests/experiments/test_sdk_benchmark_v2.py` and
       `tests/experiments/test_slice25_mcp_driver.py` (`"eager": True` +
       untimed `list_stores` readiness polling before timed samples) and a
       `fathomdb-mcp` eager-open test.
  - Before editing `fathomdb-mcp/Cargo.toml`, confirm `sha2 0.10` disappears
    from `fathomdb-mcp` via `cargo tree -p fathomdb-mcp -i sha2`.
- **Verification commands:**
  - `bash scripts/setup-python-owned.sh --check-ownership`
  - `actionlint -config-file .github/actionlint.yaml .github/workflows/security-audit.yml`
  - `bash scripts/agent-lint-shell.sh`
  - `./scripts/agent-lint-md.sh`
  - `python3 scripts/check-public-doc-truth.py`
  - `bash scripts/check-design-refs.sh`
  - `python3 scripts/check-design-lifecycle.py`
  - `bash scripts/check-dev-hygiene.sh`
  - `cargo clippy -p fathomdb-mcp --all-targets -- -D warnings && cargo test -p fathomdb-mcp`
  - `.venv/bin/ruff check experiments tests/experiments`
  - `.venv/bin/python -m pytest -q tests/experiments/test_slice20_track1.py tests/experiments/test_slice25_mcp_driver.py tests/experiments/test_sdk_benchmark_v2.py`
  - `cd src/ts && npm test` (confirming `slice90` TS removal is clean)
  - `./scripts/agent-test.sh --tier=fast`
- **Review gate:** Independent read-only `ROLE_REVIEWER` (`Model: "pro"`)
  adversarial diff review returning `VERDICT: APPROVE` before closing Slice 10.
