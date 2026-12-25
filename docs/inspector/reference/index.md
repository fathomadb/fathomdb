# Inspector reference and initial scope

**Inspector targets FathomDB 0.8.39 (Schema 41 Path A, refusing Schema 40 and
older, with `Engine::open_readonly` live-writer and `0555`/snapshot coexistence,
`1F` graph pagination, Lexical/Serving `F3` predicates & stage timings, and
read-only `"metrics"` Telemetry view) with GitHub Release archive delivery and local
verification.** The
implemented native views and launch flags below retain their actual
request/read contexts, including outside-`body` node/edge `properties`,
active-`scope` switching and per-view scope filters subordinate to `D-01`
nondisclosure, historical `as_of` graph exploration (`as_of_write_cursor` /
`as_of_epoch_ms`), and record-keyed lexical retrieval (`record_keyed_not_merged`
on body and property routes; `not_inferred` on BM25F). Installed pairing is
technically qualified; no human-study validation is claimed.

| Boundary | Initial scope |
| --- | --- |
| Interface | Browser GUI served by a local application/service on loopback. |
| Database | One existing local database per session, at the build's current supported schema (Schema 41 for FathomDB 0.8.39, validated via the `40`-table `TABLE_MANIFEST`, Path A packed-vector shape checks, and rogue `vector_default*` refusal with zero `sqlite-vec` linkage; Schema 40 and older refuse cleanly). |
| Writes | No Inspector in-place editing, bootstrap, migration, restore, compaction, or repair controls; mutation-free `Engine::open_readonly` admission; explicit non-mutating **Backup DB** (`VACUUM INTO` + `.sha256`, supported live alongside an active writer) and **Export Archive (v2)** (`fathomdb.logical-export/v2` directory or `.tar`, fail-closed when a live writer holds `.lock`) write only to new user-chosen destinations under `D-01` and `HITL-3` guards. |
| Availability | Coexists live alongside one active FathomDB writer (including nonempty `-wal`) via shared `<db>.rlock`, or opens clean lockfile-free snapshots and `0555` read-only directories via gated `immutable=1`, starting zero background writer, projection, or cleanup workers and surfacing WAL health telemetry in API and UI; raw external SQLite writers bypassing `.lock`/`.rlock` must stay stopped, exclusive offline maintenance fails closed when Inspector is attached, and live views observe separate committed snapshots rather than one frozen forensic image across the whole session. |
| Retrieval | Supported real lexical, vector, hybrid, direct-read, and current/historical `as_of` graph operations with their actual contexts. |
| Models | Compatible already-cached query assets only; no implicit download or repair. |
| References | Database/session/class-qualified identities, revision evidence, and explicit unresolved/ambiguous outcomes. |
| Completeness | Counts, pages, samples, traversals and results disclose their scope and limits. |

All assessed correctness corrections and recommended design improvements are
carried forward from 0.2.x into 0.3.0. In particular, system-data labels,
incomplete provenance, class-specific lifecycle, metric/lexical attribution,
outside-`body` `properties` / `scope` safety, historical `as_of` subordination
to `D-01` disclosure, non-destructive refusals, and actual graphical
interaction checks are release work, not optional extras.

The engineering budgets remain binding (including `"properties"` in the 64 MiB
graph/lexical memory admission scans). Installed technical qualification covers
the exact `D4 = B` Ubuntu 24.04 / glibc 2.39, Linux `7.0.0-43-generic` /
Landlock ABI 8 and Chromium `156.0.8078.4` pair with bundled SQLite (zero
GTK4/WebKitGTK or Docker); the native binary requires at most GLIBC 2.39
(Ubuntu 22.04 / glibc 2.35 is not supported). Cached CPU needs Landlock
ABI >= 3. Current development launch commands are in getting started.
Disclosure defaults and the exact `--no-show-inactive`, `--show-erased` and
`--show-payloads` flags are settled in
[operating boundaries](../operations/index.md#observations-and-disclosure).
`.github/workflows/release.yml` (`build-inspector`) stages
`fathomdb-inspector-0.3.0-linux-x86_64.tar.gz` and
`fathomdb-inspector-0.3.0-linux-x86_64.tar.gz.sha256` for GitHub Release
attachment, and `local-release.py promote` remains available for local
`dist/inspector/0.3.0/` staging. No broader support should be inferred from
FathomDB's existing SDK platform matrix.

## Exact producer and model prerequisites

Inspector builds against the workspace FathomDB Engine targeting
`0.8.39` (compiled Schema `41`, dynamically recorded in `candidate.json` and
`build-description.json`, validated from the `40`-table
`fathomdb_schema::TABLE_MANIFEST` including Path A packed-BLOB vector tables
without `sqlite-vec`) and admits Schema `41` databases mutation-free via
`Engine::open_readonly` (coexisting live alongside one active FathomDB writer
with nonempty `-wal` via shared `<db>.rlock`, or opening clean lockfile-free
snapshots and `0555` read-only directories via gated `immutable=1`, with zero
background writer, projection, or cleanup workers; raw external SQLite writers
bypassing `.lock`/`.rlock` must stay stopped, live `database_backup` is
supported while `database_export` and exclusive offline maintenance fail closed
when `.lock` is held, and live views observe separate committed snapshots rather
than one frozen forensic image across the whole session); Schema `40`
(`0.8.35`) and older or missing-layout stores refuse cleanly. Inspector package
version is independent of Engine/SDK versions. Existing retained
legacy/incomplete provenance stays labeled; matching text never supplies an
origin. Multiple vector source windows are not qualified.

Cached CPU uses `BAAI/bge-small-en-v1.5`, revision
`5c38ec7c405ec4b44b94cc5a9bb96e735b38267a`, dimension 384, Engine identity
`fathomdb-bge-small-en-v1.5`. The build description lists required hashes for
`config.json`, `tokenizer.json` and `model.safetensors`. The existing source
cache is read-only to Inspector; the loader receives a sealed private view.
There is no GPU/reranker chooser or model bundle. A successful stored L2 view is
separate from availability of native cached-CPU hybrid retrieval.

`candidate.json` outside the tar identifies the clean packaging source SHA,
workspace engine version, compiled schema (`41`), actual compiled build
description, archive/executable hashes and qualified `D4 = B` support boundary.
This is unsigned local provenance, not a registry signature or proof of
reproducible compilation. Inner `SHA256SUMS` covers bundle files; outer
`SHA256SUMS` (and GitHub Release `.tar.gz.sha256`) covers the tar archive.
