# Release, Packaging, and CI Control-Plane Traps

Hard-won rules preventing partial publishes, broken smoke gates, and repo
corruption during FathomDB releases.

## Immutable tag & multi-registry publish hazards

- **Pushing any `v*` tag fires the real multi-registry publish**
  (`.github/workflows/release.yml` → crates.io `T1–T7`, PyPI `fathomdb` and
  `fathomdb-cli`, npm 5 platform packages + main `fathomdb`, GitHub Releases).
  Never push a `v*` tag without explicit HITL publication authorization.
- **Audit all crate/package READMEs and `docs/` for version numbering BEFORE
  pushing to `main` / cross-OS `ci.yml`.** Run
  `python3 scripts/release/check-version-pins.py --version <X.Y.Z> --expected-published <PREV>`
  (which complements `scripts/check-public-doc-truth.py` by scanning every
  `src/rust/crates/*/README.md`, `src/python*/README.md`, `src/ts/{,npm/}README.md`,
  `src/inspector/README.md`, and non-historical `docs/**/*.md` for stale install
  pins and `blob/release/<prev>/` links while retaining
  `newest published release: <prev>` until publication completes;
  `dev/design/release.md` § "Pre-tag procedure").
- **Align primary `main` and prune merged release worktrees at closeout.**
  After post-publish verification lands on `origin/main`, run
  `bash scripts/release/post-release-closeout.sh --apply --prune-merged`
  (dry-run first without `--apply`; defaults to the common primary checkout)
  so fresh sessions never read stale `AGENTS.md` / `dev/agent-memory/` from a
  lagging primary checkout and merged release worktrees do not accumulate
  hundreds of GB on `/mnt/data/worktrees/`.
- **Wait for cross-OS `ci.yml` on `main` before tagging.** Ensure macOS and
  Windows build/runtime checks on the release commit pass before cutting an
  immutable `vX.Y.Z` tag.
- **Check Trusted / Pending Publishers and new-package pre-flight before
  Slice 0 / pre-tag.** PyPI OIDC Trusted Publishing is per PyPI project name
  (Pending Publisher: `fathomadb/fathomdb`, workflow `release.yml`, environment
  `pypi`); crates.io OIDC Trusted Publishing cannot bootstrap a non-existent
  crate — reserve the name once with a `0.0.0-reserve` publish + `cargo yank`
  and bind OIDC to `release.yml` before tagging. Also verify any new cross-OS
  `upload-artifact-retry` glob stages under a workspace-relative forward-slash
  path (never raw `${{ runner.temp }}/...` mixed with Windows backslashes).
- **npm `promote-npm-latest` OIDC note (`0.8.32` -> resolved in `v0.8.38`):** In
  `v0.8.32`, `release.yml`'s `promote-npm-latest` failed with `E403`
  (`46080698565`), while `promote-npm-release.yml` (`46088912921`) promoted
  `fathomdb@0.8.32` to `latest` via OIDC cleanly. Resolved in `v0.8.38`
  (`release.yml` Run `51067594498` completed `53/53` green on the first attempt,
  promoting `fathomdb@0.8.38` to `latest` directly per
  `dev/plans/runs/STATUS-0.8.38.md`).
- **`docs-pages.yml` push vs. explicit dispatch authorization:**
  `.github/workflows/docs-pages.yml` narrows `push: main` paths to Pages/docs
  sources only (`docs/**`, `mkdocs.yml`, `.github/workflows/docs-pages.yml`,
  `scripts/release/*pages*` — never `scripts/agent-*.sh` or package manifests).
  On `push`, `authorize-pages` authorizes deployment **only** when
  `scripts/release-current.py` selects an active release with
  `pages_publication_authorized: true`; between releases it returns
  `authorized=false` (never falling back to a prior published release).
  Post-release doc hotfixes and Tegra artifact withdrawals remain supported via
  explicit `workflow_dispatch`, where the `current_published_state` fallback
  still applies. While an active release holds `pages_publication_authorized:
  true`, follow `dev/design/release.md` § "Nonpublishing qualification while
  Pages is held" if landing nonpublishing commits.
- **No "green CI = done."** After publication, directly verify live registry
  metadata (`crates.io`, `PyPI`, `npm` `dist-tags`), run clean-venv
  registry-installed consumer smokes (`smoke-pypi-wheel.sh`,
  `smoke-pypi-mcp.sh`, `smoke-crates-sdk.sh`, `smoke-crates-mcp.sh`), verify
  GitHub Release assets, and confirm HTTP `200` on live Docs Pages and all
  retained Tegra URLs.

## GitHub API & git control-plane hazards

- **Keep unsandboxed release commands single-binary and prefix-matchable.**
  Avoid chaining unsandboxed `git`, `gh`, `curl`, or release-script calls with
  `&&`, `cd ... &&`, `$(...)`, `$VAR`, pipes, or inline `ENV=val` prefixes —
  those disable prefix-based "Always allow" rules in agent harnesses and force
  the operator to re-approve every release command individually. Prefer direct
  invocations (`git -C <path> ...`, `gh ... --repo fathomadb/fathomdb`,
  `bash scripts/release/configure-tag-cuda-route.sh <tag>`,
  `bash scripts/release/run-ephemeral-gpu-runner.sh <tag>`).
- **Never hand-craft `PATCH orgs/fathomadb/actions/runner-groups/3`.** GitHub
  rejects `selected_repository_ids` in `PATCH` (HTTP 422) and wipes
  `selected_repositories` to `[]`, leaving `build-cuda-linux-x64-gnu` stuck in
  `queued`. Always use `scripts/release/configure-tag-cuda-route.sh <tag>`
  (which restores repositories via `PUT .../repositories`).
- **Never run `git fetch --depth=1` inside a full repo or worktree.** Doing so
  writes `.git/shallow` into the parent git directory and breaks ancestry checks
  such as `scripts/check-runtime-checkpoints.py`.
- **Gate Tegra `publish_to_pages=true` after `ci.yml` + `release.yml` builds
  settle, and never reuse a deployed SHA on GitHub Pages.** Run
  `jetson-tegra-cuda-evidence.yml` with `publish_to_pages=false` if starting
  early; only dispatch `publish_to_pages=true` on the final `RELEASE_SHA`, and
  verify `scripts/release/check-tegra-pages-route.sh <ver> fathomadb/fathomdb <sha>`
  passes so GitHub Pages does not deduplicate `actions/deploy-pages` by
  `pages_build_version` (`GITHUB_SHA`). Keep `main` and `release/<ver>` fixed
  while the Tegra workflow is in flight.
- **Guard `github-release` in `promote-npm-release.yml` with an explicit `if:`.**
  GitHub Actions skips downstream jobs without an explicit `if:` when any
  upstream sibling in the DAG was skipped.

## Python packaging & worktree environments

- **Never run `pip install -e` or `maturin develop` from a worktree**, and
  never share `.venv` across checkouts. Always provision a checkout-owned
  noneditable wheel via `bash scripts/setup-python-owned.sh --provision`.
- **Compile standalone release smoke fixtures before tagging.** Keep
  `scripts/release/smoke/registry-sdk.rs` compile-checked in
  `scripts/agent-typecheck.sh` so Rust SDK struct changes never break
  `post-publish-smoke (crates-sdk)` in production.
