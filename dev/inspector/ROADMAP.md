---
title: Inspector ROADMAP
date: 2026-12-31
product: FathomDB Inspector
target_release: 0.4.0
desc: Adopted release commitment and explicitly deferred product work through FathomDB 0.8.40 / Schema 42
status: ACTIVE
---

# Inspector ROADMAP

Current delivery (`0.4.0`) targets FathomDB `0.8.40` (Schema `42`, Path A
packed-BLOB vector storage without `sqlite-vec`), building on `0.8.39` /
`0.8.38` / `0.8.36` (Schema `41`), `0.8.34`/`0.8.35` (Schema `40`), `0.8.32`
(Schema `39`, `R32-06`), Inspector `0.3.0` (`R31-08`, Slice 60), `0.2.1`, and
the `0.2.0` ladder, while retaining `D4 = B` native Ubuntu 24.04 (`glibc 2.39`)
Chromium + bundled SQLite qualification (zero Docker, `openbox`, `xdotool`, or
`sudo`), hosted `inspector-browser-smoke` CI coverage, and automated GitHub
Release artifact delivery via `.github/workflows/release.yml`
(`build-inspector`). The five-person UX study remains removed by owner decision
(INS-020-LOCAL-RELEASE).

## 0.4.0 — FathomDB 0.8.40 / Schema 42 parity & backlog expansion (delivered)

- **Scale-safe SQL admission & `ActiveOnly` export parity (`IS-10`):**
  Single-pass SQL aggregate `lexical_admission` and `graph_admission` with a
  dedicated `2_000_000`-tick / 30 s admission connection so `100k`-node /
  `1M`-bodyless-edge Schema `42` stores succeed cleanly while preserving
  `VALUE_CAP` (`16 MiB`), `BYTE_CAP` (`64 MiB`), oversized properties/FTS-shadow
  guards, historical alias expansion, and F06 refusals; `vector_retention`
  forwarded in `database_export` (`logical-export/v2`) with full `ActiveOnly`
  round-trip coverage; `parity-0840.mjs` wired into hosted CI.
- **`0.8.40` retrieval parity & staged lifecycle (`IS-20`):**
  `CollapseOptions` grouped search + `GroupingDiagnostics` on `lexical` and
  `serving`; full `ReadView`, `SearchFilter`, `GraphArmOptions`,
  `SnippetOptions`, `hints`, and live `SoftFallback` on `serving`; strict
  `absent_under_active_only_retention_policy` attribution in `vectors()`;
  Browse lifecycle `state` filter (`active`/`pending`/`deleted` for nodes);
  read-only **Actuation Receipts** (`op: "actuation_receipts"`, opaque
  `r<32-hex>` pagination, full `D-01` redaction matrix incl. active
  `_fathomdb_physical_erasure` / `_fathomdb_fts_sanitation`); and keyset-paginated
  derived children in `associations` and `investigate`.
- **Read-only integrity diagnostics, data distributions, vector stage compare & stored FTS history (`IS-30`):**
  Surgical read-only `integrity-check` feature split out of
  `fathomdb-engine/operator` (`D-IS-03`, zero `operator` recovery symbols in
  binary enforced by `check-no-operator-symbols.sh`); **Health & Anomalies**
  (`integrity_check` + resumable `data_plane_integrity`, `RM-10` / `INSP-B09`);
  bounded `D-01`-filtered **Data Summaries & Property Distributions**
  (`distributions`, `RM-03` / `RM-08` / `INSP-B07`) + Browse Engine-parity
  `property_predicates`; **Vector Stage Compare** (Binary Hamming / optional
  SQ8 / exact f32 L2, `RM-01` / `INSP-B08`) + optional zero-CDN 2D Gram-matrix
  PCA inline SVG (`RM-11`); and **Stored FTS History** (`lexical_stored_history`,
  `RM-02`).
- **Workspaces & bounded filtered export (`IS-40`):**
  Memory-only session query history, saved queries, and bookmarks (zero browser
  storage); explicit local Save/Load **Investigation Workspaces**
  (`fathomdb-inspector-workspace-v1`, DB-bound with live `D-01` / revision
  re-validation, `RM-09` / `INSP-B05`); and supervisor-brokered **Filtered
  Subset & Handle Export** (JSON / NDJSON / formula-neutralized CSV, `RM-09` /
  `INSP-B06`) with per-row `D-01` re-evaluation and fail-closed cancel/partial
  handling.
- **Explicit exclusions (`0.4.0`):** Cross-Encoder reranking (`D-IS-02`),
  multiple vector windows (`RM-12`), older-schema `< 42` adapters (`RM-04`),
  session-wide frozen forensic snapshot pinning across live writers, and
  additional host platforms / write-repair controls (`INSP-B10`).

## 0.8.36 / Schema 41 — Path A `TABLE_MANIFEST` admission, backup/export, active-`scope` UI & CI smoke

- **Schema `41` Path A `TABLE_MANIFEST`-backed admission:** Strict Schema `41`
  admission (`compiled_schema = 41`) driven by the `40`-table
  `fathomdb_schema::TABLE_MANIFEST` (including the five Path A vector tables
  `_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_sq8`,
  `_fathomdb_vector_chunk_attrs`, `_fathomdb_vector_row_loc`, and
  `_fathomdb_vector_f32`, plus `_fathomdb_schema_migrations` and
  `_fathomdb_embedder_profiles.{chunk_rows,quant_mode,model_blob}` validation),
  refusing rogue `vector_default*` tables, invalid `chunk_rows`/`quant_mode`/
  non-`NULL` `model_blob`, and Schema `40` (`0.8.35`) and older cleanly, with
  zero `sqlite-vec` linkage.
- **Whole-database Backup DB & Logical Export `v2` (carried from `0.8.34`):**
  Explicit **Backup DB** (`Engine::backup` `VACUUM INTO` snapshot + `.sha256`
  sidecar and `PRAGMA integrity_check`) and **Export Archive (v2)**
  (`fathomdb.logical-export/v2` directory or `.tar`, optional
  `include_vectors`, `--show-erased`-gated `include_audit`) under non-overwrite,
  symlink, `D-01`, and `HITL-3` queued-erasure guards.
- **Active-`scope` UI subordinate to `D-01` (carried from `0.8.32`):**
  Per-scope `catalog().scopes` discovery strictly filtered by
  `--no-show-inactive` and default erased hiding (hidden-only scopes never
  leak), active-`scope` Inventory switcher and per-view scope controls across
  list, lexical, serving, and graph views (uncluttered on single-scope `""`
  stores), index-backed scoped paging, scope-qualified SQL joins, and
  `Session::ensure_engine_scope` native Engine scope switching.
- **Hosted Playwright CI smoke:** `inspector-browser-smoke` job in
  `.github/workflows/ci.yml` executing tooling, JS unit, and live headless
  Playwright suites (`api.mjs`, `ux.mjs`, `scope.mjs`, `backup-export.mjs`).

## 0.3.0 — FathomDB 0.8.31 / Schema 38 and GitHub Release delivery (completed)

- **Schema `38` admission & reserved `scope`:** Strict Schema `38` admission
  (`compiled_schema = 38`), rejecting Schema `37` (`0.8.30`) cleanly, validating
  Schema `38` `properties`/`scope` columns, `_fathomdb_projection_registry.{entity_class,vector_kinds}`,
  `canonical_property_values`, `_fathomdb_commit_timestamps`, and
  `_fathomdb_vector_kinds`, and exposing reserved `scope` read-only (empty in
  `0.8.31`; multi-tenant scope enforcement belongs to `0.8.32`).
- **Outside-`body` `properties` UI & strict safety:** Expandable typed node/edge
  `properties` inspection and exact copy (preserving 64-bit integers outside
  `2^53`, `-0`, empty strings, and `NULL`), `.textContent`-only XSS safety,
  64 MiB admission parity, and complete 8-flag `D-01` erasure non-disclosure.
- **Historical `as_of` graph exploration:** Mutually exclusive
  `as_of_write_cursor` / `as_of_epoch_ms` in stored-adjacency (`graph`) and
  native (`graph_serving`) traversals (`P4-13` `INDEXED BY` lift via O(log N)
  two-branch `UNION ALL`), preserved across comparison pins and strictly
  subordinate to all 8 `D-01` disclosure flags.
- **Engineering loop & reliability (`P2-13`, `P7-01`, `P7-02`, `P7-04`):**
  `local-ci.sh` defaults to `--scoped` (~5 min Inspector-scoped check with
  fail-closed diff guard and `--base <ref>`) while retaining `--full-workspace`
  and `--installed-only`; bounded timeouts and `/proc` descendant reaping apply
  across shell, Node/Playwright, and Rust `launch.rs` harnesses; `local-release.py`
  stays locked to `D4 = B` Ubuntu 24.04 / `glibc 2.39`.
- **GitHub Release delivery (`P7-06`):** `.github/workflows/release.yml`
  `build-inspector` builds, verifies ELF `GLIBC <= 2.39`, seals, verifies, and
  stages non-colliding `fathomdb-inspector-0.3.0-linux-x86_64.tar.gz` and
  `fathomdb-inspector-0.3.0-linux-x86_64.tar.gz.sha256` assets for attachment
  by `github-release` (gated by `all-builds-passed`).

## 0.2.0 — adopted connected exploration scope

A local browser GUI for FathomDB's canonical records, operational collections,
FTS/BM25, vectors, and interactive graphs. It supports coordinated identity-
preserving navigation, actual retrieval observations, readiness/lifecycle
inspection, and bounded provenance/revision investigation.

The historical port supplied the record
foundation; text/vector/interactive graph and person/comparison are implemented. The [Inspector backlog](BACKLOG.md) owns actionable examples and
follow-ups; this roadmap retains release commitments and promotion authority.

All seven Need actions and four Should actions originally assessed in the
Astra assessment carry into 0.2.0 scope.
Historical Slices 15/16 established the earlier requirements/verification and
architectural baselines. The current proposed ladder allocates prework to 0–8,
human disposition to 9 and only individually approved prework implementation
to conditional 10. Features occupy 20/30/40/50, comparison and coordinated
interactions 60, and final installed/integrated qualification 70. The
legacy allocation remains historical input; the current
master maps every M01–M40 owner, including comparison INS-05.7–05.10/M40. Initial 0.2.0 support required external writers stopped with Engine startup allowed; since `0.8.38`, Inspector uses `Engine::open_readonly` to coexist live alongside one active FathomDB writer (including a nonempty `-wal`) via shared `<db>.rlock` or open clean lockfile-free / `0555` read-only snapshots via gated `immutable=1`, starting zero background writer, projection, or cleanup workers, while keeping inspection-only controls and cached query models.
The owner adopted D-01 defaults and launch overrides on 2026-10-30; see
[the policy](requirements.md#adopted-operator-disclosure-policy--d-01-2026-10-30).
Narrow local export of still-retained erasure-pending content with
`--show-erased` remains in scope, subject to inactive/telemetry gates.

Owner S9-010 narrows 0.2.0 vector qualification to supported single head windows;
the within-source multiple-window positive is deferred.

## Distribution after 0.2.0

`0.2.0` and `0.2.1` shipped as local-only tar/extracted bundles under
gitignored `dist/inspector/`. Starting with `0.3.0` (`R31-08` / `P7-06`) and
carried into `0.4.0`, `.github/workflows/release.yml` runs the `build-inspector`
job on `ubuntu-24.04`, gating `all-builds-passed` and attaching
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz` and
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz.sha256` to the GitHub Release
alongside core FathomDB release artifacts while preserving `local-release.py`
for local candidate sealing, verification, and atomic promotion. Any future
Inspector-only crates.io source package, OS package channel, or additional
host platform beyond `D4 = B` (Ubuntu 24.04 / `glibc 2.39` Linux x86_64)
still requires a separate commission, qualification matrix, and signing policy.

## Beyond v0.1 — candidates, no version or delivery date assigned

This historical heading keeps existing RM links stable. These candidates are
now outside adopted 0.2.0 as well; none has an assigned successor release.
The unpublished 0.1.0 source package is the record-browser baseline, not a
completed full-view release. The [backlog](BACKLOG.md) owns actionable detail.

| ID | Group | Candidate | Promotion condition |
| --- | --- | --- | --- |
| RM-01 | Deeper vector inspection | **DELIVERED 0.4.0** (`IS-30`): Side-by-side Binary Hamming shortlist, optional SQ8 L2, and exact f32 L2 comparison (`op: "vector_stage_compare"`), `D-01`-enforced before ranking. | Closed in Inspector `0.4.0` (`plan-0.4.0.md` § 5). |
| RM-02 | Deeper lexical inspection | **DELIVERED 0.4.0** (`IS-30`): Bounded `D-01`-enforced inspection of active, superseded, and inactive FTS shadow entries across all four Schema `42` FTS tables (`op: "lexical_stored_history"`). | Closed in Inspector `0.4.0` (`plan-0.4.0.md` § 5). |
| RM-03 | Data summaries | **DELIVERED 0.4.0** (`IS-30`): Bounded `D-01`-filtered role/state/lifecycle/kind/scope facet summaries and `body_bytes_summary` percentiles (`op: "distributions"`). | Closed in Inspector `0.4.0` (`plan-0.4.0.md` § 5). |
| RM-04 | Compatibility | **DEFERRED**: Older-schema read adapters (`< 42`) and a historical-file compatibility corpus (`<= 40` used removed `sqlite-vec`). | Explicit supported versions and non-mutating reads are designed. |
| RM-05 | Availability | Delivered in `0.8.38` for FathomDB nonempty `-wal` coexistence via `Engine::open_readonly` + shared `<db>.rlock` (writable directories), and separately for clean lockfile-free / `0555` read-only snapshots via gated `immutable=1` (no `-shm` / nonempty `-wal`). Nonempty rollback `-journal` and raw external SQLite writers bypassing `.lock`/`.rlock` remain refused. | Closed for FathomDB WAL coexistence and clean `immutable=1` snapshots; rollback-journal or non-FathomDB writer support remains out of scope without a separate contract. |
| RM-06 | Availability | Delivered in `0.8.38` for live FathomDB writer coexistence via `Engine::open_readonly` + shared `<db>.rlock` (per-request committed snapshots; live `database_backup` supported, offline `database_export` fails closed when `.lock` is held). Session-wide frozen forensic snapshot pinning across live writers remains deferred. | Any future session-wide forensic snapshot pinning needs a consistency and WAL-growth contract that does not starve writer checkpointing or bypass `.lock`/`.rlock`. |
| RM-07 | Consolidation | Agent-access snippet integration or cross-service session consolidation beyond the carried reuse assessment. | Source-grounded benefit; no forced consolidation or assumed sibling-branch dependency. |
| RM-08 | Exploration depth | **DELIVERED 0.4.0** (`IS-30`): Bounded `WITHOUT ROWID`-safe `canonical_property_values` coverage, type counts, top-K strings, and numeric min/p50/max distributions (`op: "distributions"`) plus Engine-parity Browse `Filter.property_predicates`. | Closed for declared `Filterable` properties in Inspector `0.4.0`; arbitrary ad-hoc SQL remains excluded. |
| RM-09 | Investigation workflow | **DELIVERED 0.4.0** (`IS-40`): In-session query history/saved queries/bookmarks (zero browser storage), explicit local DB-bound `fathomdb-inspector-workspace-v1` Save/Load with live `D-01` & revision re-validation, and supervisor-brokered Filtered Subset & Handle Export (JSON/NDJSON/formula-neutralized CSV). | Closed in Inspector `0.4.0` (`plan-0.4.0.md` § 6). |
| RM-10 | Quality analysis | **DELIVERED 0.4.0** (`IS-30`): Read-only **Health & Anomalies** (`op: "integrity_check"` + resumable `op: "data_plane_integrity"`) via the read-only `integrity-check` feature split (`D-IS-03`, zero `operator` recovery symbols) with whole-DB scoped redaction and finding-level `D-01` redaction; zero automatic repair. | Closed for read-only integrity diagnostics in Inspector `0.4.0` (`plan-0.4.0.md` § 5). |
| RM-11 | Presentation | **DELIVERED 0.4.0** (`IS-30`): Optional deterministic zero-CDN 2D Gram-matrix PCA inline SVG projection inside `vector_stage_compare` (`N <= 64`), explicitly labeled as a 2D linear display transformation rather than exact distance or stored edges. | Closed in Inspector `0.4.0` (`plan-0.4.0.md` § 5). |
| RM-12 | Vector source windows | **DEFERRED**: Multiple emitted vector windows from one source revision (Engine enforces single head window `0`). | A separately scoped producer/admission contract and ordinary-write positive are supported, exact spans/origins and bounded retrieval/inspection are independently qualified; no assigned release date. |

RM-01 through RM-05 and RM-07 preserve the assessed Nice-to-have groups.
The remaining rows preserve earlier expressly deferred Inspector needs.
The carried reuse assessment is required even though broader consolidation is not.

## Scope discipline

This roadmap does not schedule database-engine releases or change accepted
ADRs. A candidate enters a release through an explicit scope update and a
plan with acceptance signals. No dates or successor versions are promised.
Forensic immutable, Engine-free inspection is also a future candidate; it is
not required now that Engine startup is allowed.

Incorrect review assumptions are not backlog: migration-on-open, destructive
recovery as a routine inspection fix, and replacement of required graph/data-
type views with a generic grid remain rejected approaches.

The [public roadmap](../../docs/inspector/ROADMAP.md) summarizes user-facing
outcomes; this document owns internal scope and promotion conditions.

The current plan is Inspector-only. Engine/MCP/schema/SDK/agent-access changes
are not 0.2.0 slice work, even where an optional future consolidation candidate
might require them. Such changes need their own explicit scope decision.

The owner clarified on 2026-10-31 that retained-erasure display/export applies
**only if legitimate readable content exists**. Physical deletion remains
correct and unchanged. Atomic deletion leaves no retained target; legitimate
existing ExplicitMaintenance queues can expose exact retained targets under
the current port contract. Absent
content remains unavailable/not-applicable. The Inspector does not retain
content, delay erasure, add queues or reconstruct erased bytes.
Positive Engine end-to-end export is required only for a qualified supported
Engine that legitimately exposes this state; other native-view positives remain
required. This does not expand general export scope.
