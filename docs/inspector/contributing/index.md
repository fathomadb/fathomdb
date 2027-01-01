# Contributing to Inspector

Inspector is a separate product area in the FathomDB repository:

- `dev/inspector/` contains needs, requirements, acceptance, design, roadmap and backlog documentation.
- `docs/inspector/` contains public product documentation following the existing getting-started, concepts, guides, reference, operations and contributing layout.
- `src/inspector/` is the application source home; it contains the Rust application, embedded browser UI, tests and packaging.

Inspector `0.4.0` targets FathomDB 0.8.40 (Schema `42`, `40`-table
`TABLE_MANIFEST`-backed Path A admission without `sqlite-vec`, refusing Schema
`41` and older), delivering scale-safe SQL admission, `CollapseOptions` grouped
search, full Serving `ReadView`/`SearchFilter`/`GraphArmOptions`/`SoftFallback`,
staged lifecycle & Actuation Receipts, read-only Health & Anomalies (via the
surgical read-only `fathomdb-engine/integrity-check` split with zero `operator`
recovery symbols enforced by `check-no-operator-symbols.sh`), bounded Data
Summaries & Property Distributions, Vector Stage Compare + zero-CDN 2D PCA SVG,
Stored FTS History, portable DB-bound Workspaces (`fathomdb-inspector-workspace-v1`),
and supervisor-brokered Filtered Export alongside all carried `0.3.0`
capabilities (`properties`, `scope`, `as_of` graph, hot backup,
`logical-export/v2`, hosted `inspector-browser-smoke` CI, `--scoped` default
`local-ci.sh`, `D4 = B` Ubuntu 24.04 qualification, and `build-inspector`
GitHub Release delivery). The unperformed five-person study remains removed by
owner decision. Optional future capabilities belong in [ROADMAP](../ROADMAP.md).
Source changes follow the repository's test-first and verification rules. Tests
must exercise real database behavior and actual UI interactions, with
independent identity, lexical, vector and graph facts.

Inspector work keeps schema, SDK, MCP and agent-access code/contracts as
unchanged dependencies and references (only surgical read-only feature splits
like `logical-export-v2` and `integrity-check` in `fathomdb-engine` are
permitted under explicit ADR/decision sign-off, never linking `operator`
recovery symbols into the Inspector binary). Contributions must not create a
second eligibility/ranking implementation or assume an SDK call is
side-effect-free merely because it returns data. Public docs must clearly
separate planned capabilities from tested shipped behavior.

Use explicit `--features cached-cpu` for shipping binary/examples and package
qualification. Bare development/workspace defaults intentionally remain
model-free; never enable Engine defaults globally to satisfy an Inspector test.
Build binary and examples together to preserve their exact build pairing.
Package with `bash src/inspector/tools/package.sh /absolute/new/output`; this
does not publish. Native Ubuntu 24.04 (`glibc 2.39`) qualification (`D4 = B`)
uses an isolated build target directory, final ELF symbol inspection
(`GLIBC <= 2.39`), standalone `check-no-operator-symbols.sh` verification, and
actual installed runtime checks under host `Xvfb`, `/proc` process
discovery/reaping, bounded timeouts, and CDP `Browser.close` (zero Docker,
`openbox`, `xdotool`, or `sudo`). Committed installed probes use production
launch/bootstrap and native window close; Node/Playwright/Python remain
external test tools. No human-study pass is inferred from automation. Follow
the source README for scoped and full source gates.

## Local CI and package/release work

Run from the target checkout with its own `.venv` (Python >= 3.12), cached
locked Rust dependencies, Rust 1.95.0, Node/Playwright, existing Chromium 156,
`Xvfb`, `flock`, `readelf` and `strace`. Python/Node are development tools. No
global installation, Docker container or model fetch is part of verification.
`src/inspector/tools/README.md` gives exact setup and fixture commands,
including closed real stores and their lock sentinels.

```sh
# Default: ~5 min Inspector-scoped check (fails closed if changes cross outside Inspector)
bash src/inspector/tools/local-ci.sh [--base <ref>] [ABSOLUTE_CANDIDATE ABSOLUTE_FIXTURES ABSOLUTE_BUILD_TARGET]

# Full workspace verification (runs scripts/agent-verify.sh)
bash src/inspector/tools/local-ci.sh --full-workspace [ABSOLUTE_CANDIDATE ABSOLUTE_FIXTURES ABSOLUTE_BUILD_TARGET]

# Re-verify an already-sealed candidate after Inspector docs-only changes
bash src/inspector/tools/local-ci.sh --installed-only ABSOLUTE_CANDIDATE ABSOLUTE_FIXTURES ABSOLUTE_BUILD_TARGET
```

Mode flags (`--scoped`, `--full-workspace`, `--installed-only`) are mutually
exclusive (combining two or more exits `2`). The default `--scoped` mode runs
a fail-closed diff guard against `--base <ref>` (or `INSPECTOR_SCOPED_BASE`,
default `origin/main`) allowing only `src/inspector/`, `dev/inspector/`, and
`docs/inspector/`, runs `scripts/agent-lint.sh`, `scripts/agent-typecheck.sh`,
and default + `cached-cpu` `fathomdb-inspector` Rust tests, then executes
standalone symbol-boundary checks, tooling, unit, native Ubuntu 24.04 offline
packaging, clean-source candidate sealing, ELF `GLIBC <= 2.39`, and freshly
extracted installed browser/native tests. A `--scoped` pass is **not** a
full-workspace green claim; run `--full-workspace` whenever changes touch
shared/non-Inspector files (such as `fathomdb-engine`) or when a release gate
requires full verification. `--installed-only` makes no source-gate claim.

Keep source/API boundaries in the canonical design: UI controls dispatch typed
owned requests; workers use qualified Engine or bounded stored reads; local
file sinks (`database_backup`, `database_export`, `workspace_save`,
`workspace_load`, `filtered_export`, and narrow `export`) remain strictly
supervisor-brokered (`SCM_RIGHTS` FD-passing, `O_CREAT | O_EXCL | O_NOFOLLOW`,
FIFO/hardlink rejection). Extend an existing route with real-database and
browser oracles before adding generic frameworks. Preserve build pairing,
disclosure, typed identities and resource limits. Changing the selected
Engine/schema needs separate scope and contracts. The local release protocol
creates a new destination through verified sibling staging and atomic
no-overwrite rename, while `.github/workflows/release.yml` (`build-inspector`)
stages `fathomdb-inspector-0.4.0-linux-x86_64.tar.gz` and
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz.sha256` for GitHub Release
attachment (see [0.4.0 release notes](../releases/0.4.0.md)).
