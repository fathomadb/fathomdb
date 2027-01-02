# FathomDB Inspector

**Inspector 0.4.0 targets FathomDB 0.8.40 (Schema 42 Path A, refusing Schema 41
and older, with `Engine::open_readonly` live-writer and `0555`/snapshot
coexistence, scale-safe SQL admission, `CollapseOptions` grouped search, full
Serving `ReadView`/`SearchFilter`/`GraphArmOptions`/`SoftFallback`, staged
lifecycle & Actuation Receipts, read-only Health & Anomalies, Data Summaries &
Property Distributions, Vector Stage Compare + 2D PCA, Stored FTS History,
portable DB-bound Workspaces, and bounded Filtered Export).**
Record/tree, outside-`body` node/edge `properties`, active-`scope` switching
and per-view scope filters strictly subordinate to `D-01` nondisclosure,
record-keyed lexical (with `F3` `property_predicates` and `CollapseOptions`),
Path A stored-vector/L2 (zero `sqlite-vec` linkage), cache-only CPU hybrid
(with `timings_ms`, `graph_frontier`, `soft_fallback`, snippets, and hints),
current and historical `as_of` directed graph (with `1F` opaque cursor
pagination and `edge_predicates`/`target_predicates`), provenance, retained
history, read-only Telemetry/WAL health (`metrics_snapshot()`), read-only
integrity diagnostics (`integrity-check` without `operator` write/recovery
symbols), distributions, portable workspaces, bounded filtered export, and
two-observation comparison are implemented for FathomDB 0.8.40 (Schema 42,
`40`-table `TABLE_MANIFEST`-backed Path A admission) and qualified natively on
Ubuntu 24.04 (`glibc 2.39`) with Chromium and bundled SQLite (`D4 = B`).
Release archives (`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz` and
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz.sha256`) are built by the
`build-inspector` job in `.github/workflows/release.yml` for GitHub Release
attachment and can also be sealed and verified locally via `local-release.py`.
No human-study validation is claimed.

Inspector is a local browser GUI for FathomDB's records, text indexes,
vectors, and graphs. It connects these views using recorded identities and
origins so you can inspect the same data through its different representations.
A generic SQLite table browser does not cover this purpose.

## Implemented 0.4.0 capabilities

- Browse canonical records (with lifecycle `state` and Engine-parity `property_predicates` filters), outside-`body` node and edge `properties`, active-`scope` switcher and per-view scope filters (uncluttered on single-scope `""` stores; strictly subordinate to `D-01` nondisclosure), attributes, edges, operational collections, and projection declarations (including both node and edge filterable property metadata).
- Read plain-text or JSON `body` documents and expandable structured-value trees for both `body` and `properties`; copy exact values preserving 64-bit integer precision outside `2^53`, `-0`, empty strings, and `SQL NULL`; follow exact record identities, retained revision relationships, paginated derived children, and read-only **Actuation Receipts**.
- Inspect indexed text, lexical requests (including `CollapseOptions` grouped search and `GroupingDiagnostics`), actual FTS/BM25 routes, available match evidence, and active/superseded/inactive **Stored FTS History** rows across all four Schema 42 FTS tables.
- Inspect embeddings, `ActiveOnly` vector retention attribution, readiness, measured similarity/distance, side-by-side **Vector Stage Compare** (Binary Hamming shortlist, optional SQ8 L2, and exact f32 L2) with an optional zero-CDN 2D PCA inline SVG projection, and full hybrid **Serving** (`ReadView`, `SearchFilter`, `GraphArmOptions`, `CollapseOptions`, `SoftFallback`, snippets, and hints).
- Navigate a bounded interactive directed graph across current state or historical `as_of` snapshots (`as_of_write_cursor` or `as_of_epoch_ms`, mutually exclusive) in both stored-adjacency and native engine modes, and inspect nodes, edges, and their content.
- Run read-only **Health & Anomalies** checks (`integrity_check` and resumable `data_plane_integrity` compiled via the read-only `integrity-check` feature split with zero `operator` recovery symbols) and bounded **Data Summaries & Property Distributions** under `D-01` filtering.
- Correlate observations across views without merging equal-content records or inventing missing provenance; pin two bounded observations in session (including distinct `as_of` graph snapshots and grouped searches) and compare identity membership, actual ranks and method-specific values with each original request/read context.
- Use in-session query history, saved queries, bookmarks, explicit local **Investigation Workspaces** (`fathomdb-inspector-workspace-v1`, DB-bound with live `D-01` / revision re-validation and zero browser storage), bounded **Filtered Subset & Handle Export** (JSON / NDJSON / formula-neutralized CSV), and explicit whole-database **Backup DB** (`VACUUM INTO` + `.sha256` sidecar) and **Export Archive (v2)** (`fathomdb.logical-export/v2` directory or `.tar` with `vector_retention` metadata) under strict destination, symlink, `D-01`, and `HITL-3` queued-erasure guards.

Initial support is one existing local database at the selected build's current
schema (Schema 42 for FathomDB 0.8.40; Schema 41 and older refuse cleanly).
Inspector opens databases mutation-free via `Engine::open_readonly` (shared
`<db>.rlock` alongside a live writer, or `immutable=1` in `0555` read-only
directories) with zero raw-FD header probing, live **Backup DB** snapshots,
and fail-closed offline exclusion on **Export Archive (v2)**. Inspector controls
inspect data rather than edit it; Cross-Encoder reranking (`D-IS-02`) remains
excluded until a sealed cache-only reranker loader exists. Query models must
already be cached. Retained history/inactive data is viewable by default;
`--no-show-inactive` hides it (including in historical `as_of` graph queries,
receipts, diagnostics, distributions, workspaces, and filtered exports).
Still-retained erasure-pending content requires `--show-erased`, which also
permits its explicit local export; when withheld, `body`, `properties`,
`properties_bytes`, and `typeof(properties)` are all omitted. Telemetry
structure/counts omit payloads unless `--show-payloads` is supplied. Applicable
restrictions combine; no flag restores physically absent content.
See [disclosure rules](operations/index.md#observations-and-disclosure).

## Documentation

- [Getting started and availability](getting-started/index.md)
- [Concepts and identities](concepts/index.md)
- [Inspection views](guides/index.md)
- [Reference and supported scope](reference/index.md)
- [Operating boundaries](operations/index.md)
- [Contributing](contributing/index.md)
- [0.4.0 release notes and distribution](releases/0.4.0.md)
- [0.3.0 release notes (historical)](releases/0.3.0.md)
- [0.2.1 release notes (historical)](releases/0.2.1.md)
- [0.2.0 release notes (historical)](releases/0.2.0.md)
- [ROADMAP](ROADMAP.md)

Inspector has its own product versions; 0.4.0 is independent of FathomDB's
Engine/SDK version numbering.

The owner clarified on 2026-10-31 that retained-erasure display/export applies
**only if legitimate readable content exists**. Physical deletion remains
correct and unchanged. Autonomous physical deletion leaves no readable target.
Existing ExplicitMaintenance databases may retain a queued exact target scope;
`--show-erased` permits that content and narrow export while other gates still
apply. Inspector honors the stored policy and does not queue requests, activate
maintenance, retain content, delay erasure or reconstruct erased bytes.
Positive Engine end-to-end export is required only for a qualified supported
Engine that legitimately exposes this state; other native-view positives remain
required. Whole-database **Backup DB**, **Export Archive (v2)**, **Investigation
Workspaces**, and **Filtered Export** actions are governed in
[operating boundaries](operations/index.md#observations-and-disclosure).
