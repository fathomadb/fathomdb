---
title: Inspector engineering documentation
date: 2026-12-31
product: FathomDB Inspector
target_release: 0.4.0
desc: Entry map and ownership for the Inspector product through FathomDB 0.8.40 / Schema 42
status: ACTIVE
---

# Inspector engineering documentation

Inspector is a FathomDB-native, local browser GUI for canonical records,
FTS/BM25, vectors, graphs, actuation receipts, read-only integrity diagnostics,
data distributions, and portable DB-bound workspaces. Documentation and
operation support user understanding; the tool presents facts and coordinated
controls.

## Layout and current work

| Path | Purpose |
| --- | --- |
| [needs.md](needs.md) | User outcomes and research |
| [requirements.md](requirements.md) | INS requirements and carried Need/Should scope |
| [acceptance.md](acceptance.md) | Stable criteria, fixtures, and action signals |
| [plan-0.4.0.md](plan-0.4.0.md) | Approved five-slice `0.4.0` (`0.8.40` parity & backlog expansion) execution plan |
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
`0.4.0` targets FathomDB `0.8.40` (compiled Schema `42`; `40`-table
`TABLE_MANIFEST`-backed Path A vector admission without `sqlite-vec`, refusing
Schema `41` and older) on native Ubuntu 24.04 (`glibc 2.39`, `D4 = B`) with
Chromium and bundled SQLite. It delivers scale-safe SQL admission, `ActiveOnly`
`database_export` (`logical-export/v2`) `vector_retention` parity,
`CollapseOptions` grouped search + full Serving `ReadView`/`SearchFilter`/
`GraphArmOptions`/`SoftFallback`/`Snippets`/`Hints`, staged lifecycle &
read-only Actuation Receipts, paginated derived children, read-only Health &
Anomalies (`integrity-check` feature split with zero `operator` recovery
symbols), bounded Data Summaries & Property Distributions + Browse
`property_predicates`, Vector Stage Compare + zero-CDN 2D PCA inline SVG,
Stored FTS History, memory-only session history/bookmarks + portable DB-bound
Workspaces (`fathomdb-inspector-workspace-v1`), and supervisor-brokered
Filtered Export (JSON/NDJSON/formula-neutralized CSV) alongside all carried
`0.3.0` capabilities and automated GitHub Release delivery via
`.github/workflows/release.yml` (`build-inspector`) and local atomic promotion
to gitignored `dist/inspector/0.4.0/` via `src/inspector/tools/local-release.py`.
Cross-Encoder reranking (`D-IS-02`), multi-window vectors (`RM-12`), older
schemas (`RM-04`), and additional platforms / write-repair controls (`INSP-B10`)
remain explicitly excluded. The five-person UX study remains removed by owner
decision (`INS-020-LOCAL-RELEASE`). See
[release instructions](../../src/inspector/tools/README.md#local-release-readiness).

Attachment is mutation-free via `Engine::open_readonly` (since `0.8.38`); the
historical [attachment/effect contract](requirements.md#engine-startup-allowance-2026-10-29)
retains the lifecycle baseline and effect attribution record.
