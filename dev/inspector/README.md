---
title: Inspector engineering documentation
date: 2026-12-14
product: FathomDB Inspector
target_release: 0.3.0
desc: Entry map and ownership for the Inspector product through FathomDB 0.8.37 / Schema 41
status: ACTIVE
---

# Inspector engineering documentation

Inspector is a FathomDB-native, local browser GUI for canonical records,
FTS/BM25, vectors, and graphs. Documentation and operation support user
understanding; the tool presents facts and coordinated controls.

## Layout and current work

| Path | Purpose |
| --- | --- |
| [needs.md](needs.md) | User outcomes and research |
| [requirements.md](requirements.md) | INS requirements and carried Need/Should scope |
| [acceptance.md](acceptance.md) | Stable criteria, fixtures, and action signals |
| [design/high-level-design.md](design/high-level-design.md) | Current architecture, contracts and historical capability inventory |
| [ROADMAP.md](ROADMAP.md) | Product roadmap and work outside current release scope |
| [BACKLOG.md](BACKLOG.md) | Canonical Inspector worklist, survey examples and unscheduled opportunities |
| [Public documentation](../../docs/inspector/index.md) | Product-facing concepts, views, limits, and roadmap |
| [Source home](../../src/inspector/README.md) | Inspector application source boundary |

This mirrors FathomDB's engineering conventions: needs, requirements,
acceptance, subsystem design, and roadmap. Public usage prose belongs under
`docs/inspector/`; application code belongs under `src/inspector/`. Earlier
`0.1.0`, `0.2.0`, and `0.2.1` slice plans, research notes, and reviews are
retained in Git history.

Inspector versions are independent of database release numbering. Inspector
`0.3.0` targets FathomDB `0.8.37` (compiled Schema `41`, unchanged from `0.8.36`; `40`-table
`TABLE_MANIFEST`-backed Path A vector admission without `sqlite-vec`, refusing
Schema `40` and older) on native Ubuntu 24.04 (`glibc 2.39`, `D4 = B`) with
Chromium and bundled SQLite. It carries forward outside-`body` node/edge
`properties` inspection, active-`scope` switching subordinate to `D-01`
nondisclosure, historical `as_of` graph exploration, whole-database hot backup
(`VACUUM INTO`) and `fathomdb.logical-export/v2` archive export, hosted
`inspector-browser-smoke` CI coverage in `.github/workflows/ci.yml`, and
automated GitHub Release delivery via `.github/workflows/release.yml`
(`build-inspector`) alongside local sealing, verification, and atomic promotion
to gitignored `dist/inspector/0.3.0/` via `src/inspector/tools/local-release.py`.
The five-person UX study remains removed by owner decision
(`INS-020-LOCAL-RELEASE`). Public registry publication and broader host
platforms remain future work. See
[release instructions](../../src/inspector/tools/README.md#local-release-readiness).

Engine startup is permitted when required for the adopted scope. The
[attachment/effect contract](requirements.md#engine-startup-allowance-2026-10-29)
distinguishes Inspector inspection operations from normal Engine lifecycle and
worker effects; immutable byte preservation is not the baseline guarantee.
