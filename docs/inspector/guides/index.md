# Inspection views

Inspector 0.4.0 implements these views for FathomDB 0.8.40 (Schema 42 Path A).
They coordinate exact record identity and separately observed context; physical
representations may contain copied content. Installed technical checks cover
the selected `D4 = B` Ubuntu 24.04 pairing; the unperformed five-person study
remains removed by owner decision.

| View | What it presents | Typical operation |
| --- | --- | --- |
| Structure and contents | FathomDB nodes, edges, kinds/roles, active-`scope` switcher (subordinate to `D-01`), lifecycle `state` filter (`active`/`pending`/`deleted` for nodes), Engine-parity `property_predicates` filter, operational collections, projections (with `entity_class` / `vector_kinds`), and scoped counts. | Select an active scope, filter by lifecycle state or `Filterable` property predicates, and browse an index-backed bounded page or export the filtered subset. |
| Record detail | Readable plain-text or JSON `body`, expandable outside-`body` `properties` tree and exact copy (preserving 64-bit integer lexemes outside `2^53`), record `scope`, attributes, exact identity/revision, recorded metadata, paginated derived children, and **Bookmark record** action (nodes, edges, current, log). | Open complete `body` or `properties`, copy exact values, bookmark a record into the current session, or follow a verified relationship within the record's scope. |
| FTS/BM25 & Stored FTS History | Indexed content and origins, scope selector, node-eligible declared property choices, bounded `F3` `property_predicates`, `CollapseOptions` grouped search + `GroupingDiagnostics`, actual request route, ranked matches, available lexical evidence, and **Stored FTS History** (`lexical_stored_history`) across active, superseded, and inactive FTS shadow rows in all four Schema 42 FTS tables. | Run a scoped or grouped lexical request, inspect stored FTS shadow entries under `D-01`, navigate to origins, or export visible result handles. |
| Vectors & Stage Compare | Profile/dimension/representation facts, custom enrolled vector kinds, `ActiveOnly` vector retention attribution (`absent_under_active_only_retention_policy`), serving scope selector, full `ReadView` / `SearchFilter` / `GraphArmOptions` / `CollapseOptions` / `SnippetOptions` / `hints` / live `SoftFallback`, `timings_ms`/`graph_frontier` trace diagnostics, scope-isolated L2 neighborhood, and **Vector Stage Compare** (Binary Hamming shortlist, optional SQ8 L2, exact f32 L2, plus optional zero-CDN 2D PCA inline SVG projection). | Inspect measured distances, compare shortlist vs. exact rankings, inspect stage timings and soft fallbacks, open an origin, or export visible result handles. |
| Graph | Directed nodes/edges within the seed's scope, kinds, selectable detail (including inline node/edge `properties` when permitted), `F3` `edge_predicates`/`target_predicates`, `1F` opaque `g<32-hex>` cursor pagination ("Load next page") with truthful `truncation_reason`, current or historical `as_of` snapshot selector (`as_of_write_cursor` or `as_of_epoch_ms`), and bounded expansion/collapse. | Expand and page through a current or historical `as_of` neighborhood (stored or native) and inspect an edge's own content and properties. |
| Actuation Receipts | Read-only `_fathomdb_actuation_receipts` and source references (`op: "actuation_receipts"`), keyset-paginated via opaque `r<32-hex>` cursors under the full `D-01` redaction matrix (erased tombstones, queued/in-flight erasures, active physical erasure/FTS sanitation, and `<= 1024` ref screening). | Audit committed, closure-pending, or refused staged-source activations and follow clickable handles to affected revisions. |
| Health & Anomalies | Read-only `integrity_check` (bounded `physical`, `logical`, and `semantic` sections) and resumable `data_plane_integrity` (`i<32-hex>` cursors, `SnapshotDrifted` handling) compiled via the read-only `integrity-check` feature split with zero `operator` recovery symbols, whole-DB scoped redaction, and finding-level `D-01` redaction. | Run bounded integrity scans without mutating the store, resume paginated data-plane scans, and follow permitted finding targets. |
| Distributions | Bounded `D-01`-filtered Data Summaries & Property Distributions (`op: "distributions"`): top-64 facets (`by_kind`, `by_scope`, `by_state`, `by_role`, `by_lifecycle`), `body_bytes_summary` percentiles, and `WITHOUT ROWID`-safe `canonical_property_values` coverage, type counts, top strings, and numeric min/p50/max labeled `exhaustive` vs. `sampled_prefix`. | Inspect corpus shape, field coverage, and numeric/string distributions on permitted rows without raw SQL `GROUP BY` leakage. |
| Telemetry | Read-only `"metrics"` snapshot (`metrics_snapshot()` under Landlock/seccomp `deny_dense_writes()`), server-side 24-bucket histogram quantiles, WAL health, and `D01` scoped redaction of SQLite gauges. | Inspect live latency histograms, counters, and WAL health without mutating the store. |
| Associations and results | Verified scope-qualified record-to-representation links (including node and edge `canonical_property_values` and keyset-paginated `recorded_derived` / `registered_dependency_to_dependents`) and retained request observations. | Page through `> 200` derived chunks or pin two bounded observations (including distinct `as_of` graph snapshots and grouped searches) for side-by-side comparison. |
| Workspaces & Filtered Export | Memory-only in-session query history (`<= 50`), saved queries (`<= 64`), and bookmarks (`<= 100`) with zero `localStorage`/`IndexedDB`; explicit local Save/Load **Investigation Workspaces** (`fathomdb-inspector-workspace-v1`) bound to `database_id` and Schema `42` with live `D-01` / revision re-validation; and bounded **Filtered Subset & Handle Export** (JSON / NDJSON / formula-neutralized CSV) from Browse, Lexical, Vector, and Stored FTS views. | Save and restore DB-bound investigations across sessions without silent substitution, re-run saved queries, and export `D-01`-re-evaluated subsets atomically (`0o600`, no overwrite). |
| Database actions | Whole-database **Backup DB** (`VACUUM INTO` + `.sha256` sidecar) and **Export Archive (v2)** (`fathomdb.logical-export/v2` `dir` or `.tar`, optional vectors, `vector_retention` manifest field, `--show-erased`-gated audit). | Enter a non-existing absolute destination path, run backup or logical export, and verify the returned SHA-256 / manifest summary without losing the active inspection session. |

The directed SVG graph has a synchronized relationship list for exact values
and keyboard selection, expansion and collapse. The Graph view also offers a
`Snapshot` selector (`Current`, `At write cursor`, or `At commit time (ms)`)
shared across stored-adjacency and native engine traversal; inputs are
validated locally before dispatch so typos do not evict cached observations,
and `Back` navigation and comparison pins preserve the exact `as_of` request
context. Local zoom, fit, scrolling and selection controls keep large bounded
neighborhoods navigable. Partial results retain explicit expansion owners;
collapsing a branch preserves independently expanded branches. Graph layout
distance is not vector similarity or relationship strength. Vector Stage
Compare uses labeled measured Hamming, SQ8, and f32 L2 distances; the optional
2D Gram-matrix PCA inline SVG is explicitly labeled as a 2D linear display
transformation rather than exact distance or stored edges.

Browse and detail use bounded stored title/name previews (falling back to
permitted `properties` when `body` is plain text) beside exact identity.
A missing display field, an oversized uninspected body and an exhausted preview
budget have different fallback labels. All user and database strings across
`body`, `properties`, `scope`, receipts, distributions, workspaces, and graph
labels render purely via DOM `.textContent` (inert against HTML/SVG/script
payloads). Named-property text inputs offer actual eligible node declarations;
invalid input appears beside the request. Result summaries retain the original
method, request and scope (including `collapse` / `grouping` and `ReadView`
context), with later policy/origin checks labeled by their own source and time.
Recognized timestamps show UTC alongside the exact epoch; unknown values remain
unknown. Full raw evidence and exact copy remain available in locally contained
regions.

Comparison membership counts typed native result entries. A separate verified
canonical-correspondence section identifies uniquely established shared exact
record revisions. Different native entries keep their own ranks/scores even
when that section links them to the same origin. Zero typed intersection does
not establish zero shared origins; ambiguous or unknown origins are not joined.

## Example investigation

Start with a readable record. Follow its verified text/vector associations (and
paginated derived children or actuation receipts), inspect readiness, run a
supported retrieval or grouped-search operation, compare binary shortlist vs.
exact f32 vector stages, inspect graph participation, and check bounded
distributions or read-only health diagnostics. Returning to the earlier view
preserves selection and request context. A missing association remains
unknown/unavailable, never guessed. Comparison keeps distinct revisions and
ambiguous origins visible; capped/policy-filtered, unsupported and unknown
cases do not become absent rank zero or a proven cause. Pinning does not rerun
a request; saving an Investigation Workspace records structural locators and
re-validates every bookmark live on restore.

The UI exposes filters, limits, sampling, incomplete work and unknown facts.
It does not manufacture a cause for an absent result or infer an origin from
similar text. Apply [session disclosure rules](../operations/index.md#observations-and-disclosure)
to every view, link, copy, diagnostic, workspace, backup, and export.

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
