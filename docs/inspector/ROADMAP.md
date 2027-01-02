# Inspector ROADMAP

## Current release line (Inspector 0.4.0 / FathomDB 0.8.40 / Schema 42 Path A)

Inspector 0.4.0 targets FathomDB 0.8.40 (Schema `42`, Path A packed-BLOB
vector storage with zero `sqlite-vec` linkage, `Engine::open_readonly`
live-writer and `0555`/snapshot coexistence, `1F` graph pagination with opaque
`g<32-hex>` handles, Lexical/Serving `F3` predicates & `timings_ms`/
`graph_frontier`, and read-only `"metrics"` Telemetry view under
Landlock/seccomp confinement) and delivers:

- **Scale-safe SQL admission & Schema `42` `ActiveOnly` export parity (IS-10):**
  Single-pass SQL aggregate `lexical_admission` and `graph_admission` supporting
  `100k`-node / `1M`-bodyless-edge Schema `42` stores without bogus `100k`-row
  refusals while preserving `16 MiB` `VALUE_CAP` and `64 MiB` `BYTE_CAP`
  memory guards, `vector_retention` manifest round-trip in `database_export`
  (`fathomdb.logical-export/v2`), and all four `0.8.40` Playwright suites
  (`parity-0840.mjs`, `retrieval-lifecycle-0840.mjs`,
  `diagnostics-deep-0840.mjs`, and `workspaces-export-0840.mjs`) in hosted
  `inspector-browser-smoke` CI.
- **`0.8.40` retrieval parity & staged lifecycle inspection (IS-20):**
  `CollapseOptions` grouped search + `GroupingDiagnostics` on `lexical` and
  `serving`, full `ReadView` / `SearchFilter` / `GraphArmOptions` /
  `SnippetOptions` / `hints` / `SoftFallback` on `serving`, strict
  `ActiveOnly` vector attribution in `vectors()`, Browse lifecycle `state`
  filtering, read-only **Actuation Receipts** (`op: "actuation_receipts"`,
  opaque `r<32-hex>` pagination, full `D-01` redaction matrix), and paginated
  derived children in `associations` and `investigate`.
- **Read-only integrity diagnostics, data distributions, vector stage compare & stored FTS history (IS-30):**
  Read-only `integrity-check` feature split (`D-IS-03`, zero `operator`
  recovery symbols in binary), **Health & Anomalies** (`integrity_check` +
  resumable `data_plane_integrity`), bounded **Data Summaries & Property
  Distributions** (`distributions`) + Browse `property_predicates`, **Vector
  Stage Compare** (Binary Hamming / optional SQ8 / exact f32 L2) + optional
  zero-CDN 2D Gram-matrix PCA inline SVG projection, and **Stored FTS History**
  (`lexical_stored_history`).
- **In-session history, portable DB-bound workspaces & bounded filtered export (IS-40):**
  Memory-only session query history, saved queries, and bookmarks; explicit
  local Save/Load **Investigation Workspaces** (`fathomdb-inspector-workspace-v1`)
  bound to `database_id` and Schema `42` with live `D-01` / revision
  re-validation; and supervisor-brokered **Filtered Subset & Handle Export**
  (JSON / NDJSON / formula-neutralized CSV) with per-row `D-01` re-evaluation
  and fail-closed partial/cancel handling.
- **Carried foundation from `0.2.x`–`0.3.0`:**
  Strict `40`-table `TABLE_MANIFEST` Path A admission (refusing Schema `41` and
  older cleanly), active-`scope` Inventory switcher and per-view scope filters
  subordinate to `D-01`, outside-`body` node/edge `properties`, current and
  historical `as_of` directed graph exploration, whole-database **Backup DB**
  and **Export Archive (v2)**, two-observation A/B comparison, `--scoped`
  default `local-ci.sh`, `D4 = B` native Ubuntu 24.04 (`glibc 2.39`) Chromium +
  bundled SQLite qualification, and `.github/workflows/release.yml`
  `build-inspector` GitHub Release delivery
  (`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz` + `.tar.gz.sha256`).

The owner removed the unperformed five-person study, with no human-validation
claim.

Attachment is local and mutation-free via `Engine::open_readonly`: Inspector
coexists live alongside one active FathomDB writer (including a nonempty `-wal`)
via shared `<db>.rlock`, or opens clean lockfile-free snapshots and `0555`
read-only directories via gated `immutable=1`, starting zero background writer,
projection, or cleanup workers. Live `database_backup` is supported alongside
an active writer while `database_export` and exclusive offline maintenance fail
closed when `.lock` is held; raw external SQLite writers bypassing
`.lock`/`.rlock` must still stay stopped; and live views observe separate
committed snapshots rather than one frozen forensic image across the whole
session. The disclosure policy and exact flags are adopted in
[operating boundaries](operations/index.md#observations-and-disclosure). The
selected installed pairing is `D4 = B` Ubuntu 24.04 / glibc 2.39 userland with
kernel `7.0.0-43-generic` (Landlock ABI 8) and Chromium `156.0.8078.4` (bundled
SQLite, zero GTK4/WebKitGTK or Docker). The native binary requires at most
GLIBC 2.39 (Ubuntu 22.04 / glibc 2.35 is not supported). Inspector versions are
independent of FathomDB database release numbering.

Inspector `0.4.0` explicitly excludes Cross-Encoder reranking (`D-IS-02`,
requiring a separate sealed cache-only loader in `fathomdb-embedder`),
multiple vector windows per source revision (`RM-12`), in-place
editing/admin/repair (`restore`, `compact`, `migrate`, `recover`), remote or
multi-user servers, additional host platforms (`INSP-B10`), session-wide frozen
forensic snapshot pinning across live writers, historical-schema readers
(`RM-04`), GPU acceleration, tutorials, model training, and plugin frameworks.

## Later candidates — no assigned release dates

| Group | Candidate capabilities |
| --- | --- |
| Cross-Encoder reranking | Optional cache-only Cross-Encoder reranker (`D-IS-02`) after a separately scoped `fathomdb-embedder` slice delivers a sealed cache-only reranker loader with zero network egress. |
| Distribution & platforms | Additional OS package channels (macOS, Windows, aarch64), signed public binaries, or an Inspector-only crates.io source package beyond the `build-inspector` Linux x86_64 GitHub Release tarball (`INSP-B10`). |
| Vector source windows | Multiple emitted windows from one source revision (`RM-12`), only after a separately scoped producer/admission contract and ordinary-write positive are supported and exact spans/origins and bounded retrieval/inspection are independently qualified; no assigned release date. |
| Compatibility | Older-schema read adapters (`< 42`, `RM-04`) and historical-file qualification. |
| Availability | Session-wide frozen forensic snapshot pinning across an active live writer (beyond per-request committed snapshots under live `Engine::open_readonly` coexistence and clean lockfile-free / `0555` `immutable=1` inspection). |
| Implementation consolidation | Further snippet/shared-session reuse (`RM-07`) where the carried reuse assessment demonstrates value. |

These candidates are preserved, not promised. They enter a future release only
with defined scope and acceptance. In particular, an optional 2D PCA vector
projection never replaces the metric-faithful neighborhood or stage comparison.

The owner clarified on 2026-10-31 that retained-erasure display/export applies
**only if legitimate readable content exists**. Physical deletion remains
correct and unchanged. Autonomous physical deletion leaves no readable target.
Existing ExplicitMaintenance databases may retain a queued exact target scope;
`--show-erased` permits that content and narrow export while other gates still
apply. Inspector honors the stored policy and does not queue requests, activate
maintenance, retain content, delay erasure or reconstruct erased bytes.
Positive Engine end-to-end export is required only for a qualified supported
Engine that legitimately exposes this state; other native-view positives remain
required. That retained-erasure rule remains distinct from whole-database
**Backup DB**, **Export Archive (v2)**, **Investigation Workspaces**, and
**Filtered Export**.
