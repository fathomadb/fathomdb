# Slice 70 Plan — `RELEASE-STATE-DOCS-AND-PUBLISH`

**Goal:** Sync `dev/0.8.36` with `origin/main` (incorporating the published `v0.8.35` receipt `48bd26010`), activate `dev/plans/release-state-0.8.36.json` and `dev/plans/runs/STATUS-0.8.36.md`, bump the workspace version `0.8.35` → `0.8.36` across all crates, bindings, lockfiles, generated-doc templates, and public/package docs (while retaining `dev/platform-capabilities.json` at `"0.8.35"` and `"newest published release: 0.8.35"` until publication), complete Trusted Publisher preflight, pass full cross-OS/Tegra/CUDA qualification, and surface the HITL `main`-merge + `v0.8.36` tag/publish gate.

## Workstreams

1. **WS-1 — Release-State Activation & Workspace Version Bump (`0.8.35` → `0.8.36`):**
   - Run `bash scripts/set-version.sh --workspace 0.8.36`, update root `Cargo.lock` and `experiments/sdk_drivers/rust/Cargo.lock`, and verify `bash scripts/set-version.sh --check-files`.
   - Update `scripts/generate-public-docs.py`, `scripts/tests/test_generated_public_docs.py`, `scripts/check-public-doc-truth.py` (`"0.8.36": 41`), `experiments/prepare_track1_track4_fixtures.py`, and `experiments/sdk_drivers/mcp_driver.py`.
   - Activate `dev/plans/release-state-0.8.36.json` (`"published": null`, `"public_docs_target_release": "0.8.36"`, `"schema_version": 41`, `"publish_gate": { "status": "PENDING_HITL", "publication_authorized": false }`) and `dev/plans/runs/STATUS-0.8.36.md`, update `dev/plans/0.8.36/plan.md` (`status: ACTIVE`), and regenerate views via `bash scripts/check-release-state-views.sh --write`.
2. **WS-2 — `CHANGELOG.md`, `docs/release-notes/0.8.36.md` & Pre-Tag Docs Lockstep:**
   - Promote `## Unreleased` in `CHANGELOG.md` to `## 0.8.36 — 2026-12-09` (stating registry publication remains pending `v0.8.36` tag and retaining every `### Removed` symbol for `AC-050c`).
   - Author `docs/release-notes/0.8.36.md` and wire it into `mkdocs.yml` `nav`.
   - Update target-release (`0.8.36`) and Schema `41` / Path A references across `README.md`, `src/python/README.md`, `src/ts/README.md`, `src/python-cli/README.md`, `src/python-mcp/README.md`, and `docs/**/*.md` (strictly keeping `dev/platform-capabilities.json` at `"0.8.35"` and `"newest published release: 0.8.35"`), then run `python3 scripts/generate-public-docs.py --write`.
   - Rebuild the checkout-owned Python wheel (`bash scripts/setup-python-owned.sh --build`) at `0.8.36`.
3. **WS-3 — Trusted Publisher Preflight, Full Qualification & HITL Publication Gate:**
   - **Crates.io / npm preflight:** Live preflight confirmed `fathomdb-vector-simd` returns `HTTP 404` on `crates.io` and requires a one-time owner `0.0.0-reserve` publish + yank + OIDC Trusted Publisher binding (`fathomadb/fathomdb`, `release.yml`) **before** pushing `v0.8.36`. Verify `promote-npm-latest` and all existing crates.io/PyPI/npm Trusted Publishers remain bound.
   - **Pre-tag gates:** Pass `set-version.sh --check-files`, `release-current.py`, `check-release-state-views.sh`, `check-board-currency.sh`, `check-public-doc-truth.py`, `check-release-contract-truth.py`, `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, `agent-lint-md.sh`, `agent-lint-docs.sh`, `check-dev-hygiene.sh`, `verify-release-gates.sh`, `check-removal-changelog.sh`, full `agent-verify.sh`, `AGENT_LONG=1 scripts/check.sh`, `check-low-core-concurrency.sh`, and `scripts/release/local-dry-run.sh`.
   - **HITL gate & post-tag closeout:** After independent adversarial review (`VERDICT: APPROVE`) and explicit HITL sign-off, merge `dev/0.8.36` → `main`, wait for cross-OS `ci.yml` green on `main`, complete `fathomdb-vector-simd` `0.0.0-reserve` + OIDC binding, push `v0.8.36`, verify live registry installs + GitHub Release + Jetson Tegra Pages, and land the post-tag closeout commit updating `published`, `dev/platform-capabilities.json`, and `"newest published release: 0.8.36"`.

## Acceptance Criteria (`R36-07`)

- All pre-tag version, board, release-state, doc-truth, contract-truth, SDK-parity, governed-surface-pin, Markdown, docs, hygiene, removal-changelog, and release-gate checks exit `0` on `0.8.36`.
- `fathomdb-vector-simd` `HTTP 404` -> `0.0.0-reserve` + yank + OIDC Trusted Publisher precondition is explicitly tracked across `release-state-0.8.36.json`, `STATUS-0.8.36.md`, and this plan.
- No `main` merge or `v0.8.36` tag push occurs without explicit HITL authorization.
