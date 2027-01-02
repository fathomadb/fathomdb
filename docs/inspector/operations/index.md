# Inspector operating boundaries

The local Inspector application opens a FathomDB Engine via
`Engine::open_readonly` (Inspector 0.4.0 targeting FathomDB 0.8.40 / Schema 42
Path A) to inspect one existing Schema 42 database (Schema 41 / `0.8.39` and
older databases refuse cleanly), coexisting live alongside an active writer via
shared `<db>.rlock` or on `0555` read-only directories via `immutable=1`
without starting writer workers or probing raw SQLite FDs. These boundaries
apply to all implemented record, outside-`body` `properties`, active-`scope`
(subordinate to `D-01` nondisclosure so hidden-only scopes never appear in
`catalog().scopes`, counts, or UI selectors), record-keyed lexical, stored FTS
history, vector, stage compare / 2D PCA, current and historical `as_of` graph,
actuation receipts, health & anomalies, distributions, provenance, workspace,
filtered export, and comparison views.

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
(Schema 42). Preflight refuses missing/empty files, active exclusive offline
maintenance locks, unsupported schema, or corrupt/unavailable input without
creating or repairing a database. Live nonempty `-wal` files from a cooperating
FathomDB writer are supported, whereas raw/unclean rollback journals remain
refused.

## Effects, failures and model assets

Inspector provides inspection controls, not editing, actuation, projection
configuration, rebuild, migration or recovery commands. Health & Anomalies
checks (`integrity_check` and `data_plane_integrity`) link strictly against the
read-only `fathomdb-engine/integrity-check` feature split (`D-IS-03`); zero
`operator` recovery/write symbols (`excise_source`, `rebuild_*`,
`recover_truncate_wal`, `truncate_wal`, `truncate_all_row_projections`,
`open_for_recovery`, `open_exclusive`, `safe_export`, `compact_offline`,
`recompute_mean`, `inspect_data_plane_integrity`, `pending_erasures`,
`migrate_to_current`, `dump_*`, `trace_source_ref`) are compiled into the
binary. Advisory CLI commands returned inside engine
integrity reports are labeled as external CLI hints only. Because Inspector
attaches via mutation-free `Engine::open_readonly` with zero background writer,
projection, or cleanup workers, failed attachments do not mutate database files
(shared `<db>.rlock` coordination is acquired in writable directories, while
clean lockfile-free snapshots and `0555` read-only directories use gated
`immutable=1`).

Models must already be compatibly cached. Cross-Encoder reranking (`D-IS-02`)
remains uncompiled (`default-reranker` off) until a sealed cache-only loader is
separately delivered in `fathomdb-embedder`. Initialization at Engine startup
is allowed where needed, but downloading, creating or repairing model caches is
not implicit. Missing/corrupt assets disable dependent dense-serving operations;
independent browsing, lexical, stored vector/stage compare, distributions,
receipts, health checks, workspaces, and exports remain available.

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
owned `open_readonly` Engine through its supported lifecycle, scrubs in-session
query history, saved queries, and bookmarks from JS memory, and expires session
references; a cancelled UI request is not proof native work stopped.

The owner adopted these defaults and exact launch flags on 2026-10-30; they
carry into 0.4.0 across every view, diagnostic, workspace, and export:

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
inline properties, actuation receipts, health findings (including whole-DB
redaction when scoped), distributions, stored FTS history, vector stage
compare, workspace restore, filtered exports, query evidence, copying, and
whole-database exports. Counts state the policy-filtered scope. Flags allow
disclosure, not invented retrieval eligibility, ranks or missing data.

The policy is fixed for the launched session and shown as session state.
Normally accessible unrelated content remains usable when one payload is
refused. A cooperating live FathomDB writer may complete erasure before a
read/export; absent content remains unavailable. An old observation cannot
bypass a newly applicable restriction, and the tool cannot revoke an already
copied/exported file.

Local file-writing controls are strictly supervisor-brokered (`O_CREAT |
O_EXCL | O_NOFOLLOW`, mode `0o600` for workspaces/filtered exports, rejecting
existing targets, symlinks, FIFOs, DB/sidecar hardlinks, `..` traversal, and
model-cache/private-root paths):

- **Narrow retained-erasure export (`export`):** Limited to explicitly
  selected, still-retained erasure-pending content allowed by every gate, with
  bounded local streaming and honest partial/cancelled/failed outcomes.
- **Investigation Workspaces (`workspace_save` / `workspace_load` / `workspace_validate`):**
  Zero browser persistence (`localStorage`/`sessionStorage`/`IndexedDB` are
  never used). Explicit save writes a `<= 512 KiB` `fathomdb-inspector-workspace-v1`
  JSON file containing structural locators and saved query definitions only
  (zero raw body payloads), derived server-side from live session handles and
  bound to exact `database_id` and `schema_version = 42`. Explicit load checks
  FIFO/hardlink/size safety, verifies `format`/`version`/`schema_version`/
  `database_id`, and re-validates every bookmark live under the active session
  policy (`valid`, `changed`, or oracle-free `withheld_or_missing`).
- **Filtered Subset & Handle Export (`filtered_export`):** Streams bounded
  `D-01`-re-evaluated JSON, NDJSON, or RFC 4180 formula-neutralized CSV
  (`<= 32 MiB`, `FOOTER_RESERVE`, `<= 4096 B` optional body preview cap) over
  supervisor `SCM_RIGHTS` FD-passing, re-checking each handle on a fresh
  `ReadConnection`, failing closed on cancel/partial, and unlinking zero-byte
  files on pre-scan refusal.
- **Whole-database Backup DB (`database_backup`) and Export Archive (v2) (`database_export`):**
  `database_backup` runs live alongside an active FathomDB writer, whereas
  `database_export` fails closed when `.lock` is held. Both refuse when
  `--no-show-inactive` is active, refuse existing targets, companion
  staging/sidecar paths, symlinks, and `..` traversal, and enforce `HITL-3`
  non-terminal/queued erasure refusal (`database_export` always refuses
  non-terminal erasures and reports `vector_retention`; `database_backup`
  refuses them unless `--show-erased` is active). Logical export v2 defaults
  `include_audit` to `false` and requires `--show-erased` to enable
  `include_audit: true`.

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
**Backup DB**, **Export Archive (v2)**, **Investigation Workspaces**, and
**Filtered Export** above.

## Troubleshooting

| Outcome | Action |
| --- | --- |
| Exclusive lock held or unclean rollback journal | Live FathomDB writers and nonempty `-wal` files are supported via shared `<db>.rlock`, while exclusive offline maintenance (`compact`, `migrate`, `recover`, `export`, `import`) blocks `open_readonly` and `database_export` fails closed when `.lock` is held. Stop exclusive maintenance or raw external SQLite writers bypassing `.lock`/`.rlock` normally; preserve the database and sidecars and never delete WAL or lock files to force admission. |
| Unsupported schema, layout or encoding | Use a FathomDB 0.8.40 / Schema 42 database. No in-app migration or repair is provided. |
| Chromium not found or no graphical display | Install/use the declared existing Chromium and launch in a graphical session. Browser installation is a separate prerequisite, not an Inspector download. |
| Cached CPU unavailable | Check the exact model revision/hash/profile and Linux Landlock ABI >= 3. Select model-free mode for independent inspection; do not repair or download assets as an implicit inspection action. |
| Workspace database or schema mismatch | Workspace files are strictly bound to one `database_id` and `schema_version = 42`. Open the matching database or re-save a workspace for the current store. |
| Data-plane integrity snapshot drifted or bound exceeded | Restart the bounded data-plane scan after live-writer changes, narrow `checks`, raise `max_findings` (up to `100`), or run `fathomdb doctor data-plane-integrity --unbounded` externally via the CLI. |
| Invalid query/property/limit | Use the declared-property selector and nearby feedback; correct the input and retry explicitly. Previous results retain their own request/context. |
| Refused, expired or evicted observation | Read the stated policy/budget/scope. Refresh starts a new observation; it does not recreate the old snapshot or prove omitted data absent. |
| Busy, cancelled, partial or timed out | Wait for owned work to quiesce or detach/close normally. UI acknowledgement and completed native cleanup are distinct. Keep known partial scope; do not treat it as a complete empty result. |

Attachment state stays visible separately from transient request feedback.
Use title/name previews for discovery and exact identity for selection/copy.
Graph branch controls retain explicit traversal scope; query results show compact
summaries with expandable original request and separately timed evidence.
