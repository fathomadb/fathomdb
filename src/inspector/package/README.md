# FathomDB Inspector 0.4.0 bundle

This bundle contains the Linux x86_64 executable, embedded UI, license, build
description and internal checksums. No Node, Python or development server is
needed to run it. Release builds are delivered as GitHub Release assets
(`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz` and
`fathomdb-inspector-0.4.0-linux-x86_64.tar.gz.sha256` from the `build-inspector`
release job) and can also be sealed, verified, and promoted locally via
`local-release.py`. No human-study validation is claimed.

From the download or local distribution directory:

```sh
sha256sum --check fathomdb-inspector-0.4.0-linux-x86_64.tar.gz.sha256
# (or `sha256sum --check SHA256SUMS` from a local candidate directory)
mkdir inspector-install
tar -xzf fathomdb-inspector-0.4.0-linux-x86_64.tar.gz -C inspector-install
cd inspector-install/fathomdb-inspector-0.4.0-linux-x86_64
sha256sum --check SHA256SUMS
./fathomdb-inspector --help
./fathomdb-inspector --build-description
./fathomdb-inspector /absolute/path/to/existing.sqlite
```

Omit the database path to select it in the local UI. Close the application before
removing only its owned extraction folder/archive; preserve databases and caches.
Inspector attaches via a read-only Engine session (`Engine::open_readonly`)
that coexists live alongside an active writer (acquiring a shared `<db>.rlock`
on writable directories, or gated `immutable=1` on `0555` read-only
directories) and builds against FathomDB 0.8.40 Engine source (compiled
schema `42`, bundled SQLite, `TABLE_MANIFEST`-backed table/column admission,
Path A packed-vector shape validation, and read-only `integrity-check` with
zero `operator` recovery symbols linked). Schema `41` (`0.8.39`) and older or
non-conforming layouts refuse cleanly without mutating the file. Live
**Backup DB** runs alongside active writers, while offline **Export Archive
(v2)** requires exclusive access and refuses cleanly when a writer or peer
reader is active.
Exclusive offline locks, corrupt WALs, non-empty rollback journals, non-empty
WALs in read-only directories, unsupported schema/layout/encoding and corrupt
input refuse. Preserve original files/sidecars; do not delete WAL or lock
files to force admission. There is no migration, recovery or repair control.

## Exact qualified environment

Ubuntu 24.04 / glibc 2.39 Linux x86_64 userland (`D4 = B`, bundled SQLite,
zero GTK4/WebKitGTK or Docker requirements), kernel 7.0.0-43-generic /
Landlock ABI 8, Chromium 156.0.8078.4 in a graphical session. The native
executable requires at most GLIBC 2.39 (Ubuntu 22.04 / glibc 2.35 is not
supported). Cached CPU requires Landlock ABI >= 3. This is not blanket
newer-Linux/browser support. Allow four CPU cores, 8 GiB available RAM and
scratch at least twice the fixture size.

Shipping builds explicitly enable cached CPU and exclude fixture controls and
Cross-Encoder reranking (`D-IS-02`). Native CPU queries need existing
`BAAI/bge-small-en-v1.5` revision `5c38ec7c405ec4b44b94cc5a9bb96e735b38267a`
assets matching the build-description hashes, dimension 384 and Engine identity
`fathomdb-bge-small-en-v1.5`. Inspector downloads/repairs nothing. Select
model-free mode for independent stored/text/diagnostics inspection when CPU
assets are unavailable. No GPU/reranker chooser.

## Operation

Browse records by bounded stored title/name plus exact identity, lifecycle
`state` (`active`/`pending`/`deleted` for nodes), and Engine-parity
`property_predicates`; inspect complete `body` documents (plain text or JSON),
outside-`body` typed node and edge `properties` (expandable tree and exact copy
preserving 64-bit integer lexemes outside `2^53`, `-0`, empty strings, and
`SQL NULL`), active-`scope` switching and scope filters across views
(uncluttered on single-scope `""` stores; strictly subordinate to `D-01`
nondisclosure), metadata, paginated derived children, and read-only **Actuation
Receipts**. Indexed text provides effective property choices, `CollapseOptions`
grouped search, nearby validation, and **Stored FTS History** across all four
Schema 42 FTS tables; original requests and separately timed evidence remain
distinguishable, and body/property lexical results remain record-keyed rather
than merged across equal bodies. Vector views expose `ActiveOnly` retention
attribution, stored vector/L2 neighborhoods, **Vector Stage Compare** (Binary
Hamming shortlist, optional SQ8 L2, exact f32 L2, plus optional zero-CDN 2D
PCA inline SVG), and full hybrid **Serving** (`ReadView`, `SearchFilter`,
`GraphArmOptions`, `CollapseOptions`, `SoftFallback`, snippets, hints).
Directed graph branches support both current and historical `as_of` snapshots
(`as_of_write_cursor` or `as_of_epoch_ms`, mutually exclusive) and `1F` cursor
pagination across stored-adjacency and native engine traversals. Read-only
**Health & Anomalies** (`integrity_check` and resumable `data_plane_integrity`)
and bounded **Data Summaries & Property Distributions** operate strictly under
`D-01` disclosure boundaries. Pin two actual bounded observations for typed
membership and separate exact-origin correspondence without a common score
scale.

Independent flags: `--no-show-inactive` hides otherwise retained history/inactive
records; `--show-erased` permits legitimately retained erasure content and
narrow selected export; `--show-payloads` permits telemetry payloads. Every
applicable gate must permit each read across `body`, `properties`, receipts,
diagnostics, distributions, stored FTS history, workspaces, exports, and graph
views. Physically absent content is unavailable. In-session query history,
saved queries, and bookmarks live strictly in JS memory (zero `localStorage` /
`IndexedDB`). Explicit local **Investigation Workspaces**
(`fathomdb-inspector-workspace-v1`, DB-bound with live `D-01` / revision
re-validation), bounded **Filtered Subset & Handle Export** (JSON / NDJSON /
formula-neutralized CSV), whole-database **Backup DB** (verified SQLite
snapshot + `.sha256` sidecar), and **Export Archive (v2)**
(`fathomdb.logical-export/v2` directory or `.tar` with `vector_retention`,
optional vectors, and `--show-erased`-gated audit) write only to new
user-chosen local paths under strict supervisor-brokered non-overwrite,
symlink, `D-01`, and `HITL-3` queued-erasure guards. No in-place mutation,
repair, or recovery control is included.

Detach releases the owned session and scrubs in-session history/bookmarks.
Cancel expires it and requests termination; UI acknowledgement is separate from
native quiescence. Close the native window normally to release private
profile/bootstrap/worker resources. Read refusal, partial, expired and evicted
scope; explicit Refresh starts a new observation. Preserve
archive/checksums/build description when reporting an issue.
