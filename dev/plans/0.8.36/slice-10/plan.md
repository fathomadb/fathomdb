---
title: FathomDB 0.8.36 Slice 10 Plan — Prework Execution, Repo Cleanup & Security Hygiene
status: DRAFT
target_release: 0.8.36
slice: 10
date: 2026-12-07
---

# Slice 10 Plan — Prework Execution, Repo Cleanup & Security Hygiene (`0.8.36`)

## 1. Goal & Scope

Execute all owner-ratified Phase 1 Slice 10 prework triage items from
[slice-9-triage.md](../prework/slice-9-triage.md) (`S0-P1`, `S1-P3`, `S1-P4`,
`S1-P5`, `S2-P1`, `S2-P2`, `S2-P3`, `S3-P1`, `S6-P1`, `S6-P2`, and Slice 10
parts of `S4-P7`) on `dev/0.8.36` (`/mnt/data/worktrees/fathomdb-0.8.36`),
establishing a clean, provisioned, lint-green baseline before Slice 20 test
consolidation and Phase 2 Path A (`Slices 30–70`).

## 2. Non-Goals

- No engine test-binary consolidation or `.config/nextest.toml` changes (Slice 20).
- No Path A vector code, `fathomdb-vector-simd` promotion, Schema `41` edits,
  or `sqlite-vec` changes (Slices 30–50).
- No edits to `dev/plans/release-state-0.8.35.json`, `dev/plans/runs/STATUS-0.8.35.md`,
  or `dev/plans/0.8.35/prework/slice-8.md` while `dev/0.8.36` remains stacked
  on `dev/0.8.35` (defer pruning `0.8.35/prework/slice-8.md` and creating
  `release-state-0.8.36.json` until after the post-`0.8.35` rebase onto
  `origin/main`).
- No `Cargo.toml` workspace version bump (`0.8.35 -> 0.8.36`) until post-`0.8.35`
  rebase / Slice 70.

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
     leave `dev/plans/0.8.35/prework/slice-8.md` untouched until post-`0.8.35`
     rebase.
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

1. **Repair broken `0.8.35` links & stale governance baselines (`S3-P1`, `S4-P7`, `S6-P1`):**
   - Fix `[0.8.35 release notes]` links pointing to `release-notes/0.8.34.md`
     (preserving `[0.8.34 release notes](release-notes/0.8.34.md)` alongside
     `0.8.35` in `docs/index.md`) and `[0.8.35 release status]` links pointing
     to `STATUS-0.8.34.md` in `docs/index.md`, `docs/getting-started/index.md`,
     and `docs/compatibility/index.md`.
   - Reconcile stale baseline statements in `dev/ROADMAP.md` (`Latest published
     public release: 0.8.34`, `0.8.35` prepared/Slice 50), `dev/README.md`
     (Schema `40`), `dev/plans/README.md` (`0.8.34` shipped), `dev/test-plan.md`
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

## 4. TDD & Proportional Verification Plan

- **RED → GREEN:**
  - Before editing `security-audit.yml`, check existing workflow tests and add
    failing assertions confirming `experiments/comp_drivers/surrealdb/Cargo.lock`
    runs in an advisory job (`continue-on-error: true`), while root
    `Cargo.lock` and `dev/tools/module-boundary-gate/Cargo.lock` stay blocking
    and `dev/tools/mermaid/package-lock.json` is audited.
  - Before editing `fathomdb-mcp/Cargo.toml`, run `cargo test -p fathomdb-mcp`
    and verify zero duplicate first-party `sha2 0.10` dependency on
    `fathomdb-mcp` afterward via `cargo tree -p fathomdb-mcp -i sha2`.
- **Verification commands (proportioned to blast radius; throttle Cargo jobs if
  `0.8.35` is running concurrently on `windchill3`):**
  - `bash scripts/setup-python-owned.sh --check-ownership`
  - `actionlint -config-file .github/actionlint.yaml .github/workflows/security-audit.yml`
  - `bash scripts/agent-lint-shell.sh`
  - `./scripts/agent-lint-md.sh`
  - `python3 scripts/check-public-doc-truth.py`
  - `bash scripts/check-design-refs.sh`
  - `python3 scripts/check-design-lifecycle.py`
  - `bash scripts/check-dev-hygiene.sh`
  - `cargo clippy -p fathomdb-mcp --all-targets -- -D warnings && cargo test -p fathomdb-mcp`
  - `./scripts/agent-test.sh --tier=fast`
  - `mkdocs build --strict` (if installed in `.venv` or via `agent-lint-docs.sh`)
- **Review gate:** Independent read-only `ROLE_REVIEWER` (`Model: "pro"`)
  adversarial diff review returning `VERDICT: APPROVE` before closing Slice 10.
