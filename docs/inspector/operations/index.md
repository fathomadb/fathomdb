# Inspector operating boundaries

The local Inspector application opens a FathomDB Engine via
`Engine::open_readonly` (targeting 0.8.38 / Schema 41 Path A) to inspect one
existing Schema 41 database (Schema 40 / `0.8.35` and older databases refuse
cleanly), coexisting live alongside an active writer via shared `<db>.rlock` or
on `0555` read-only directories via `immutable=1` without starting writer
workers or probing raw SQLite FDs. These boundaries
apply to all implemented record, outside-`body` `properties`, active-`scope`
(subordinate to `D-01` nondisclosure so hidden-only scopes never appear in
`catalog().scopes`, counts, or UI selectors), record-keyed lexical, vector,
current and historical `as_of` graph, provenance, and comparison views.

## Before attachment

Inspector attaches mutation-free via `Engine::open_readonly`: it coexists live
alongside one active FathomDB writer (including a nonempty `-wal`) via shared
`<db>.rlock`, or opens clean lockfile-free snapshots and `0555` read-only
directories via gated SQLite `immutable=1`, starting zero background writer,
projection, or physical-cleanup workers. Raw external SQLite writers and tools
that bypass FathomDB's `<db>.lock` / `<db>.rlock` coordination protocol must
still stay stopped. Offline exclusive maintenance verbs (`fathomdb compact`,
`migrate`, `recover`, `export`, `import`) acquire exclusive `.lock -> .rlock`
and fail closed while Inspector is attached (and block Inspector attachment
while running).

The interface identifies Engine-backed `open_readonly` attachment and its
boundaries before open. Because Inspector starts zero background writers,
attachment and detach never mutate database files, bootstrap missing stores, or
alter projection/WAL state on their own; however, when attached alongside a live
FathomDB writer, separate views and requests observe separate committed
snapshots as the writer progresses rather than one frozen forensic image across
the whole session.

The database must already exist and match the build's supported schema
(Schema 41). Preflight refuses missing/empty files, active exclusive offline
maintenance locks, unsupported schema, or corrupt/unavailable input without
creating or repairing a database. Live nonempty `-wal` files from a cooperating
FathomDB writer are supported, whereas raw/unclean rollback journals remain
refused.

## Effects, failures and model assets

Inspector provides inspection controls, not editing, actuation, projection
configuration, rebuild, migration or recovery commands. Startup is not
permission to invoke those actions to make a view work. Because Inspector
attaches via mutation-free `Engine::open_readonly` with zero background writer,
projection, or cleanup workers, failed attachments do not mutate database files
(shared `<db>.rlock` coordination is acquired in writable directories, while
clean lockfile-free snapshots and `0555` read-only directories use gated
`immutable=1`).

Models must already be compatibly cached. Initialization at Engine startup is
allowed where needed, but downloading, creating or repairing model caches is
not implicit. Missing/corrupt assets disable dependent operations; independent
browsing/text remains available where supported.

Preserve files/sidecars on refusal and investigate their owners. Do not delete
sidecars or run a lossy recovery verb as an automatic inspection fix.
Session-wide frozen forensic snapshot pinning across an active live writer
remains outside current scope (live views observe separate committed snapshots).

## Observations and disclosure

A cooperating live FathomDB writer can progress during the session (Inspector
itself starts zero background writer, projection, or cleanup workers). Counts,
readiness and results carry their observed context; separate requests do not
imply one frozen forensic image across the whole session. Earlier result
content/revision is not silently replaced by a later value. Detach closes the
owned `open_readonly` Engine through its supported lifecycle and expires
session references; a cancelled UI request is not proof native work stopped.

The owner adopted these defaults and exact launch flags on 2026-10-30; they
are implemented in the record-browser port and carry into 0.2.0. Each new view
and both pinned observations must apply them. Scope adoption establishes no
new runtime pass; no extra policy confirmation is needed.

| Data | Default | Launch flag |
| --- | --- | --- |
| Normally accessible data | Viewable. | None. |
| Retained history and inactive records | Viewable. | `--no-show-inactive` hides these records. |
| Still-retained content awaiting physical erasure | Content refused. | `--show-erased` permits viewing and explicit local export. |
| Telemetry | Structure and scoped counts, without payloads. | `--show-payloads` also permits payloads. |
| Already physically absent content | Unavailable. | No flag reconstructs it. |

All three flags may be combined. Every applicable gate must permit the read:
`--show-erased` does not bypass `--no-show-inactive` or unlock telemetry
payloads; `--show-payloads` does not unlock erasure-pending content. Restrictions
apply equally to `body` and `properties` detail (including withholding
`properties_bytes` and `typeof(properties)` metadata when unpermitted),
representations, current and historical `as_of` graph targets/edges/origins/
inline properties, query evidence, copying and export. Counts state the
policy-filtered scope. Flags allow disclosure, not invented retrieval
eligibility, ranks or missing data.

The policy is fixed for the launched session and shown as session state.
Normally accessible unrelated content remains usable when one payload is
refused. A cooperating live FathomDB writer may complete erasure before a
read/export; absent content remains unavailable. An old observation cannot
bypass a newly applicable restriction, and the tool cannot revoke an already
copied/exported file. Export is limited to explicitly selected, still-retained
erasure-pending content allowed by every gate, with bounded local output and
honest partial/cancelled/failed outcomes, plus explicit whole-database
**Backup DB** (`database_backup`, supported live alongside an active FathomDB
writer) and **Export Archive (v2)** (`database_export`, which fails closed like
exclusive offline maintenance when `.lock` is held) controls in the Database
inventory view. Whole-database backup and logical export v2 refuse when
`--no-show-inactive` is active, refuse existing targets, companion staging/sidecar
paths, symlinks, and `..` traversal, and enforce `HITL-3` non-terminal/queued
erasure refusal (`database_export` always refuses non-terminal erasures;
`database_backup` refuses them unless `--show-erased` is active). Logical export
v2 defaults `include_audit` to `false` and requires `--show-erased` to enable
`include_audit: true`. Inspector does not add saved investigations, sharing, or
in-place mutation controls (`restore`, `compact`, `migrate`, `recover`).
Session credentials and inspected content stay out of logs and URLs.
Cancellation, limits and incomplete/unknown evidence remain explicit.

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
**Backup DB** (`database_backup`) and **Export Archive (v2)**
(`database_export`) above.

## Troubleshooting

| Outcome | Action |
| --- | --- |
| Exclusive lock held or unclean rollback journal | Live FathomDB writers and nonempty `-wal` files are supported via shared `<db>.rlock`, while exclusive offline maintenance (`compact`, `migrate`, `recover`, `export`, `import`) blocks `open_readonly` and `database_export` fails closed when `.lock` is held. Stop exclusive maintenance or raw external SQLite writers bypassing `.lock`/`.rlock` normally; preserve the database and sidecars and never delete WAL or lock files to force admission. |
| Unsupported schema, layout or encoding | Use the matching qualified producer/database. No in-app migration or repair is provided. |
| Chromium not found or no graphical display | Install/use the declared existing Chromium and launch in a graphical session. Browser installation is a separate prerequisite, not an Inspector download. |
| Cached CPU unavailable | Check the exact model revision/hash/profile and Linux Landlock ABI >=3. Select model-free mode for independent inspection; do not repair or download assets as an implicit inspection action. |
| Invalid query/property/limit | Use the declared-property selector and nearby feedback; correct the input and retry explicitly. Previous results retain their own request/context. |
| Refused, expired or evicted observation | Read the stated policy/budget/scope. Refresh starts a new observation; it does not recreate the old snapshot or prove omitted data absent. |
| Busy, cancelled, partial or timed out | Wait for owned work to quiesce or detach/close normally. UI acknowledgement and completed native cleanup are distinct. Keep known partial scope; do not treat it as a complete empty result. |

Attachment state stays visible separately from transient request feedback.
Use title/name previews for discovery and exact identity for selection/copy.
Graph branch controls retain explicit traversal scope; query results show compact
summaries with expandable original request and separately timed evidence.
