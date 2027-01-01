# Inspector reference and supported scope

**Inspector 0.4.0 targets FathomDB 0.8.40 (Schema 42 Path A, refusing Schema 41
and older, with `Engine::open_readonly` live-writer and `0555`/snapshot
coexistence, scale-safe SQL admission, `CollapseOptions` grouped search, full
Serving options, staged lifecycle & Actuation Receipts, read-only Health &
Anomalies, Data Summaries & Distributions, Vector Stage Compare + 2D PCA,
Stored FTS History, portable DB-bound Workspaces, and bounded Filtered Export)
with GitHub Release archive delivery and local verification.** The implemented
native views and launch flags below retain their actual request/read contexts,
including outside-`body` node/edge `properties`, active-`scope` switching and
per-view scope filters subordinate to `D-01` nondisclosure, historical `as_of`
graph exploration (`as_of_write_cursor` / `as_of_epoch_ms`), and record-keyed
lexical retrieval (`record_keyed_not_merged` on body and property routes;
`not_inferred` on BM25F). Installed pairing is technically qualified; no
human-study validation is claimed.

| Boundary | Supported 0.4.0 scope |
| --- | --- |
| Interface | Browser GUI served by a local application/service on loopback (zero external CDN requests, zero `localStorage`/`sessionStorage`/`IndexedDB`). |
| Database | One existing local database per session, at the build's current supported schema (Schema 42 for FathomDB 0.8.40, validated via the `40`-table `TABLE_MANIFEST`, Path A packed-vector shape checks, and rogue `vector_default*` refusal with zero `sqlite-vec` linkage; Schema 41 and older refuse cleanly). |
| Writes | No Inspector in-place editing, bootstrap, migration, restore, compaction, or repair controls; zero `operator` recovery symbols linked (`integrity-check` read-only split); mutation-free `Engine::open_readonly` admission; supervisor-brokered non-mutating **Backup DB**, **Export Archive (v2)**, **Investigation Workspaces** (`fathomdb-inspector-workspace-v1`), **Filtered Export** (JSON/NDJSON/CSV), and narrow `--show-erased` export write only to new user-chosen local destinations under `D-01` and `HITL-3` guards. |
| Availability | Coexists live alongside one active FathomDB writer (including nonempty `-wal`) via shared `<db>.rlock`, or opens clean lockfile-free snapshots and `0555` read-only directories via gated `immutable=1`, starting zero background writer, projection, or cleanup workers and surfacing WAL health telemetry in API and UI; raw external SQLite writers bypassing `.lock`/`.rlock` must stay stopped, exclusive offline maintenance fails closed when Inspector is attached, and live views observe separate committed snapshots rather than one frozen forensic image across the whole session. |
| Retrieval | Supported real lexical (incl. `CollapseOptions` + Stored FTS History), vector (incl. Stage Compare + optional 2D PCA), cache-only CPU hybrid (full `ReadView` / `SearchFilter` / `GraphArmOptions` / `CollapseOptions` / `SoftFallback` / snippets / hints; Cross-Encoder `D-IS-02` excluded), direct-read (incl. lifecycle `state` & `property_predicates`), Actuation Receipts, Distributions, Health & Anomalies, and current/historical `as_of` graph operations with their actual contexts. |
| Models | Compatible already-cached query assets only; no implicit download or repair. |
| References | Database/session/class-qualified identities, revision evidence, live workspace re-validation, and explicit unresolved/ambiguous outcomes. |
| Completeness | Counts, pages, samples, distributions, diagnostics, traversals, exports, and results disclose their scope and limits. |

All assessed correctness corrections and recommended design improvements carry
forward from `0.2.x` and `0.3.0` into `0.4.0`. In particular, system-data
labels, incomplete provenance, class-specific lifecycle, metric/lexical
attribution, outside-`body` `properties` / `scope` safety, historical `as_of`
subordination to `D-01` disclosure, non-destructive refusals, and actual
graphical interaction checks are release work, not optional extras.

The engineering budgets remain binding, with single-pass SQL aggregate
`lexical_admission` and `graph_admission` admitting `100k`-node /
`1M`-bodyless-edge Schema `42` stores while enforcing `VALUE_CAP` (`16 MiB`)
and `BYTE_CAP` (`64 MiB`). Installed technical qualification covers the exact
`D4 = B` Ubuntu 24.04 / glibc 2.39, Linux `7.0.0-43-generic` / Landlock ABI 8
and Chromium `156.0.8078.4` pair with bundled SQLite (zero GTK4/WebKitGTK or
Docker); the native binary requires at most GLIBC 2.39 (Ubuntu 22.04 /
glibc 2.35 is not supported). Cached CPU needs Landlock ABI >= 3. Current
development launch commands are in getting started. Disclosure defaults and
the exact `--no-show-inactive`, `--show-erased` and `--show-payloads` flags
are settled in [operating boundaries](../operations/index.md#observations-and-disclosure).
`.github/workflows/release.yml` (`build-inspector`) stages
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz` and
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz.sha256` for GitHub Release
attachment, and `local-release.py promote` remains available for local
`dist/inspector/0.4.0/` staging. No broader support should be inferred from
FathomDB's existing SDK platform matrix.

## Exact producer and model prerequisites

Inspector `0.4.0` builds against the workspace FathomDB Engine targeting
`0.8.40` (compiled Schema `42`, dynamically recorded in `candidate.json` and
`build-description.json`, validated from the `40`-table
`fathomdb_schema::TABLE_MANIFEST` including Path A packed-BLOB vector tables
without `sqlite-vec`, linking read-only `logical-export-v2` and
`integrity-check` without `operator`) and admits Schema `42` databases
mutation-free via `Engine::open_readonly` (coexisting live alongside one active
FathomDB writer with nonempty `-wal` via shared `<db>.rlock`, or opening clean
lockfile-free snapshots and `0555` read-only directories via gated
`immutable=1`, with zero background writer, projection, or cleanup workers; raw
external SQLite writers bypassing `.lock`/`.rlock` must stay stopped, live
`database_backup` is supported while `database_export` and exclusive offline
maintenance fail closed when `.lock` is held, and live views observe separate
committed snapshots rather than one frozen forensic image across the whole
session); Schema `41` (`0.8.39`) and older or missing-layout stores refuse
cleanly. Inspector package version is independent of Engine/SDK versions.
Existing retained legacy/incomplete provenance stays labeled; matching text
never supplies an origin. Multiple vector source windows (`RM-12`) are not
qualified.

Cached CPU uses `BAAI/bge-small-en-v1.5`, revision
`5c38ec7c405ec4b44b94cc5a9bb96e735b38267a`, dimension 384, Engine identity
`fathomdb-bge-small-en-v1.5`. The build description lists required hashes for
`config.json`, `tokenizer.json` and `model.safetensors`. The existing source
cache is read-only to Inspector; the loader receives a sealed private view.
There is no GPU/reranker chooser or model bundle (`default-reranker` stays
uncompiled per `D-IS-02`). A successful stored L2 or Vector Stage Compare view
is separate from availability of native cached-CPU hybrid retrieval.

`candidate.json` outside the tar identifies the clean packaging source SHA,
workspace engine version (recorded dynamically from `[workspace.package].version`
at packaging time; `0.8.40` at release cut), compiled schema (`42`), actual
compiled build description, archive/executable hashes and qualified `D4 = B`
support boundary. This is unsigned local provenance, not a registry signature
or proof of reproducible compilation. Inner `SHA256SUMS` covers bundle files;
outer `SHA256SUMS` (and GitHub Release `.tar.gz.sha256`) covers the tar archive.
