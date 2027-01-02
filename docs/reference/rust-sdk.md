# Rust SDK

Crate: `fathomdb-sdk` (`0.8.40`; import `fathomdb_sdk`; prepared for publication; newest published release: `0.8.39`). It has the same
surface as the Python
and TypeScript SDKs:

- an `Engine` with the same operations;
- the `read`, `graph`, and `admin` namespaces;
- the standalone `rerank`, `embed_batch_cls`, `release_models`,
  `pack_evidence`, and `map_ce_winner_to_evidence` operations;
- the same option defaults and error categories, represented by one Rust
  `Error` type and its `ErrorKind`.

The repository check that verifies Python and TypeScript membership also
verifies the Rust SDK against the current canonical operation map. See the
[generated SDK index](../generated/sdk-operation-map.md).

## Shape

```rust
use fathomdb_sdk::{read, Engine, InitialState, OpenOptions, PreparedWrite,
    SourceId, TextSearchOptions};

fn main() -> fathomdb_sdk::Result<()> {
    let engine = Engine::open("./app.sqlite", OpenOptions::default())?;
    engine.write(&[PreparedWrite::Node {
        kind: "note".into(),
        body: "the quick brown fox".into(),
        source_id: SourceId::new("demo-source").expect("valid source id"),
        logical_id: Some("note:1".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
    }])?;

    let note = read::get(&engine, "note:1", None)?;
    let hits = engine.search_text_only("brown fox", TextSearchOptions::default())?;
    println!("note: {note:?}; matches: {}", hits.results.len());
    engine.close()?;
    Ok(())
}
```

## Filtered direct body FTS and maintenance

`TextSearchOptions` carries `view`, `limit` and `filter: Option<SearchFilter>`.
`Engine::search_text_only` applies that filter before candidate caps,
deduplication, ranking and limit. The same-filter/same-view prefix rule and
metadata limits are shared with [Python and TypeScript](../guides/hybrid-search-filtering.md).
`SearchFilter.attributes` is node-scoped ordered AND equality; status/time need
stored vector metadata and do not become available merely by opening without a
provider.

`EngineConfig::physical_erasure_policy` selects the persisted policy. The SDK
exposes typed queue/status/withdraw outcomes and an owned `ErasureMaintenance`
window from `begin_erasure_maintenance`; activated cleanup returns typed complete
or incomplete results. See [maintenance semantics](../operations/erasure.md#schedule-an-explicit-maintenance-window).
No completion deadline or immediate-revocation promise is implied.

## Explicit module model release

`fathomdb_sdk::release_models() -> Result<()>` releases the standalone CLS and
cross-encoder caches before success. Empty and repeated calls succeed without
loading models or initializing CUDA. Concurrent loading, cache waits, inference,
or another release returns `ErrorKind::Overloaded` immediately and leaves both
caches unchanged. Healthy subsequent calls can reload. Engine-owned Mean
providers remain attached to their engines. Terminal CUDA loss remains terminal
until process restart. See [the lifecycle guide](../embedder.md#release-module-models).

Downstream exhaustive matches on `RerankerDevicePolicyError` must handle the
new `ModelBusy` variant (`kind() == "overloaded"`, no ordinal). Fallible reranker
paths map it to overload; infallible `rerank_fused` retains unchanged-input
fallback.

## Differences from Python and TypeScript

The Rust SDK differs from the other two only in Rust idiom:

- **Naming.** Names are `snake_case`, as in Python.
- **Calls.** Calls are synchronous and return `Result`. TypeScript returns
  Promises.
- **Optional arguments.** They become option structs (`SearchOptions`,
  `FrozenSearchOptions`, `ListOptions`, `NeighborsOptions`, `RerankOptions`,
  ...). Each struct's `Default` equals the Python/TypeScript defaults. For
  example, `limit` is 10, `alpha` is 0.3, and `pool_n` defaults to
  `rerank_depth`.
- **Errors.** There is one `Error` type. `err.kind()` returns an `ErrorKind`
  named after the shared error class: `ErrorKind::Closing` is `ClosingError`,
  for example. Typed payloads stay available through the wrapped engine
  errors.
- **Divergences.** Where Python and TypeScript differ, Rust follows
  TypeScript:
  - `drain` takes milliseconds.
  - `graph::search_expand` takes a `SearchFilter`.
  - Frozen search defaults `pool_n` to `rerank_depth`.

Custom embedder injection, the recovery seam, raw SQL, and test hooks are not
part of the SDK. The lower-level [`fathomdb` crate](rust-api.md) remains the
engine facade.

## Features

No feature is enabled by default. `default-embedder` matches the shipped
Python wheel and npm package. Without it, `use_default_embedder`,
`Engine::embed`, and `embed_batch_cls` return typed embedder errors.
`default-reranker` enables cross-encoder reranking. The `embed-cuda`,
`rerank-cuda`, `embed-metal`, and `rerank-metal` features select GPU builds.
On AArch64 Linux, `embed-cuda` and `rerank-cuda` also build the Jetson private
CUDA memory pool (they imply `tegra-pool`; naming it is redundant). A Rust
program reaches the pool with no init call of its own, and turns it off with
`EngineConfig { cuda_pool: Some(CudaPoolMode::Off), .. }` on
`OpenOptions::config`. The three GPU pool settings, and the rule that one pool
configuration holds per process, are in
[configuration](config.md#engine-configuration).

## Stored-head reporting

`read::projection_status` includes `StoredHeadCoverageV1`, with exact u64/u128
mapped-head counts/bytes and unreduced known-only fractions, or explicit
cache_cold/state_changed availability without numeric facts. The stored profile
and numeric dimension describe retained mapped heads, not current eligibility
or physical-vector health. Status reads reuse only committed matching captures.
Opt-in `SnippetV1.scored_bytes: Option<u32>` describes this exact returned
record's original contributing stored head extent. `Some(0)` is known zero;
`None` makes no extent claim. Pure `snippet_for` and text-only selection return
`None` without extent reads. No governed operation, ranking change or refresh API
is added.

## Inline properties, custom vector kinds, and operational discovery

- **Inline `properties`:** `PreparedWrite::Node`, `PreparedWrite::Edge`,
  `PreparedWrite::ProvenancedNode`, and `PreparedWrite::ProvenancedEdge` accept
  optional inline JSON `properties`, surfaced on `NodeRecord` and `SearchHit`
  and indexed for declared filterable/searchable projections.
- **Typed `SearchFilter.property_predicates`:** `SearchFilter` accepts
  `property_predicates` (`eq`, `ne`, `lt`, `lte`, `gt`, `gte`) in addition to
  `attributes`. On frozen evidence resolution (`search_with_evidence`,
  `resolve_evidence`, `resolve_evidence_many`, `graph::expand` with
  `include_evidence = true`, and `resolve_graph_evidence`),
  `property_predicates` constrains only the target artifact (cleared on
  canonical source authorization alongside `kind` and `source_type`), whereas
  `attributes`, lifecycle, dependency closures, and `ScopePolicy` remain
  strictly source-enforced; `trace_dependency` retains symmetric endpoint
  visibility over the full `ReadContextV1.eligibility`. On `GraphArm` hits,
  `SearchHit.source_id` carries the traversed edge's `source_id` while
  `ResolvedEvidenceV1.source_id` resolves the returned node artifact's canonical
  provenance source.
- **`ProjectionSpec` targeting and custom vector kinds:** `ProjectionSpec`
  adds `entity_class` (`Node` or `Edge`) and `vector_kinds` (opt-in custom node
  kinds enrolled in `_fathomdb_vector_kinds` alongside the 7 built-in defaults;
  reserved `"edge_fact"` is rejected).
- **Operational collection discovery:** `read::operational_collections(&engine)`
  lists declared operational collections and
  `read::operational_collection(&engine, name)` inspects one collection's
  metadata (conflicting `kind` re-registration returns
  `ErrorKind::WriteValidation`).
- **Content-free visibility state (`EP-01`):** `read::visibility_state(&engine)`
  returns `VisibilityStateV1 { schema_version, database_id, generation, nonce,
  canonical_write_boundary, projection_cursor }` from one deferred reader
  snapshot without acquiring the writer lock.
- **Open without create (`EP-07`):** `OpenOptions::create_if_missing` (default
  `true`; `.with_create_if_missing(false)`) checks database existence under the
  sidecar lock before embedder/CUDA setup and fails missing or zero-length paths
  with `ErrorKind::DatabaseNotFound`, leaving no database file and removing the
  `.lock` file if this call created it.
- **Atomic `PutLatestState` in `ActuationBatchV1`:**
  `ActuationOperationV1::PutLatestState(LatestStateActuationV1)` upserts a
  validated `latest_state` operational checkpoint atomically alongside graph
  actuation operations under the opener-bound caller `scope`.

## Strict endpoint integrity, traversal predicates, and opt-in fused seeding

- **Strict atomic write integrity:** `Engine::write` executes the full batch
  atomically in one transaction even across mixed `source_id` values, verifying
  that every edge (including edges superseded later in the same batch) points
  at active, non-superseded nodes (`state = 'active'`, `superseded_at IS NULL`).
  Violations return `ErrorKind::WriteValidation` with zero rows committed;
  committed batches always report `WriteReceipt.dangling_edge_endpoints == 0`.
  Same-batch forward references and active self-loops succeed. `Engine::actuate`
  applies `1–128` operations atomically per batch (split larger derivations
  across sequential batches) and retains `ActuationOutcomeV1::Refused`
  (`ReferenceUnavailable`). Prior to `0.8.39`, `graph::neighbors` was
  hard-capped at `50` results; in `0.8.39` (`ADR #113`) it returns
  `GraphNeighborsPageV1` with truthful `complete`, `truncation_reason`, and
  bounded `fdbgc1.` cursor pagination.
- **Bounded `graph::expand` predicates and historical reconstruction:**
  Construct `GraphExpandRequestV1` via `GraphExpandRequestV1::new(...)`
  (`#[non_exhaustive]`) and optional fluent builders `.with_edge_predicates(...)`
  / `.with_target_predicates(...)` (at most 32 closed inline `PropertyPredicate`
  entries each, implicit `AND`; invalid predicates return
  `GraphEdgePredicatesInvalid` or `GraphTargetPredicatesInvalid`) plus mutually
  exclusive knowledge-time builders `.with_as_of_write_cursor(u64)` and
  `.with_as_of_epoch_ms(i64)` (specifying both refuses with
  `GraphContextInvalid` at `/asOfEpochMs`). Default traversal enforces
  current-time `[t_valid, t_invalid)` gating via indexed SQL pushdown;
  historical `as_of` mode composes orthogonally with `ReadView.valid_as_of`,
  resolves `as_of_epoch_ms` against `_fathomdb_commit_timestamps_ms_idx`,
  respects current-state `Engine::transition` and physical erasure /
  dependency-closure barriers, and supports frozen historical evidence
  (`artifact_lifecycle.superseded == true`).
- **Opt-in `use_graph_arm` seeding and provenance:** `SearchOptions`,
  `FrozenSearchOptions`, and `EvidenceSearchRequestV1::new(...)` accept
  `graph_seed: GraphSeedMode` (`GraphFts` default, `FusedTopK`, `Both`),
  `graph_seed_k` (`1..=100`, default `10`), `graph_edge_kinds`, and
  `graph_edge_predicates`. `PerHitExplain` exposes
  `graph_seed_source: Option<GraphArmSeedSource>`,
  `graph_hop_depth: Option<u32>`, and `vector_cosine: Option<f64>` (pre-RRF
  cosine similarity in `[-1.0, 1.0]` when `vector_rank.is_some()` on the
  `explain = true` path, `None` otherwise or for zero-norm vectors), and
  `EvidenceGraphOriginV1` exposes
  `seed_source: GraphArmSeedSource`. `TextSearchOptions` does not carry
  graph-arm seeding fields.

## Batch evidence resolution, search hints, and OpenReport capabilities

- **`Engine::resolve_evidence_many(&self, &EvidenceResolveManyRequestV1) -> Result<Vec<EvidenceResolveManyItemV1>>`:**
  Resolves `1..=50` (`EVIDENCE_RESOLVE_MANY_MAX = 50`) evidence references under
  one `FrozenReadContextV1` in a single read snapshot. Rejects
  `schema_version != 1` (`ErrorKind::Evidence`, `UnsupportedSchemaVersion`) and
  raw lengths `0` or `> 50` (`ErrorKind::InvalidArgument`), preserves duplicate
  order and arity, returns per-slot `EvidenceResolveManyItemV1::Resolved` or
  nondisclosing `EvidenceResolveManyItemV1::Refused` (`"/evidenceRefs/{i}"`),
  and collapses whole-context frozen drift into whole-call `EvidenceUnavailable`
  (under Schema 39 partitioned frozen reads, post-decode `Edge`/`GraphArm` slots
  whose edge partition drifted instead fail closed per-slot while unaffected
  node-only slots resolve).
- **Opt-in search hints (`hints: bool`):** `SearchOptions.hints`,
  `FrozenSearchOptions.hints`, and `EvidenceSearchRequestV1::with_hints(bool)`
  default to `false` (`SearchResult.hints == None`). Setting `true` populates
  `SearchResult.hints: Option<Vec<Hint>>` (`Hint`, `HintAction`, `HintReason`,
  `HintMode`, `HintArm`, `HintCause`) without altering hit rankings.
- **`OpenReport` capability booleans:** `OpenReport` exposes
  `reranker_compiled`, `cuda_compiled`, and `rerank_available` with zero
  network I/O and zero GPU allocation during `Engine::open`. Default
  `Engine::open` remains strictly `CurrentOnly` (Schema `42` Path A); under
  `ADR-0.8.36` (`H2`), legacy `37..=40 -> 42` `vec0` upgrades require offline
  `fathomdb migrate`, while `OpenOptions::with_migrate` upgrades committed
  Schema `41 -> 42` in-process, refuses `< 41` stores fail-closed with
  `ErrorKind::IncompatibleSchemaVersion`, and stands for future `42 -> 43+`
  upgrades (restore remains CLI-only).

## Caller scope isolation and `search_expand` view (0.8.32, Schema 39)

- **Single-scope default:** By default a FathomDB database is single-scope /
  single-agent (`ScopePolicy::Unscoped`, storing `scope = ""`). Multi-agent or
  shared-store applications opt into caller isolation at open via
  `OpenOptions::with_scope_policy(...)` or `EngineConfig::with_scope_policy(...)`
  (`engine.config().scope_policy` reflects the open-time policy).
- **Declared WAL durability sync mode (`SyncMode`, 0.8.32):** `fathomdb_sdk`
  re-exports `SyncMode::{Normal, Full}` (`as_pragma()` / `as_str()`), configured
  via `OpenOptions::with_sync_mode(...)` or `EngineConfig::with_sync_mode(...)`
  (`engine.config().sync_mode` retains the open-time request). `None` resolves
  to `SyncMode::Normal` (`PRAGMA synchronous = NORMAL`, checkpoint-bounded
  atomic prefix recovery); opt-in `SyncMode::Full` sets `PRAGMA synchronous =
  FULL` (per-commit WAL `fsync`, strict zero loss of client-acknowledged commits
  on a compliant local POSIX storage stack) on both writer and
  projection/runtime connections. See
  [Operations — concurrency and durability limits](../operations/index.md#concurrency-and-durability-limits).
- **`ScopePolicy` exports:** `ScopePolicy` (`Unscoped`,
  `Scoped { read_scopes, write_scope }`, `single`, `read_only`, `read_write`,
  `is_unscoped`, `read_scopes`, `write_scope`), `ScopePolicyError`,
  `MAX_READ_SCOPES` (`32`), and `MAX_SCOPE_TOKEN_BYTES` (`128`). Invalid
  policies fail before file/lock open with `ErrorKind::InvalidArgument`.
- **`ErrorKind::ScopeViolation` & `ErrorKind::DatabaseNotFound`:** Added to
  `ErrorKind::ALL` (`49` total variants = base `ErrorKind::Engine` + `48` leaf
  classes; `.name() == "ScopeViolationError"` / `"DatabaseNotFoundError"`).
  `ScopeViolation` is returned on read-only handle mutation attempts while
  preserving D-01 nondisclosure on cross-scope endpoint/evidence lookups
  (`WriteValidation` / `ReferenceUnavailable` / `EvidenceUnavailable`);
  `DatabaseNotFound` is returned when `OpenOptions.create_if_missing == false`
  opens a missing or zero-length path.
- **`SearchExpandOptions.view`:** `SearchExpandOptions` gains `pub view:
  Option<ReadView>` and `.with_view(ReadView)`. `graph::search_expand` applies
  `options.view`; `Engine::search_expand_frozen` rejects `options.view.is_some()`
  with `ErrorKind::InvalidArgument` (`FrozenReadContextV1` fixes its view).

## Opt-in bulk write mode (`WriteOptions`, `Engine::write_with_options`, 0.8.32)

- **Strict defaults preserved:** `Engine::write(&self, batch: &[PreparedWrite])`
  and `Engine::actuate` remain strictly endpoint-validated
  (`WriteReceipt.dangling_edge_endpoints == 0` on every commit).
- **Exports:** `EndpointValidationMode::{Strict, BulkNonStrict}` (`Default::default() == Strict`)
  and `#[non_exhaustive] WriteOptions` (`WriteOptions::strict()`,
  `WriteOptions::bulk_non_strict()`, `WriteOptions::with_endpoint_validation(...)`).
- **`Engine::write_with_options(&self, batch: &[PreparedWrite], options: &WriteOptions) -> Result<WriteReceipt>`:**
  Under `WriteOptions::bulk_non_strict()`, out-of-order same-scope edges are
  admitted and `WriteReceipt.dangling_edge_endpoints` reports the exact
  unresolved endpoint count (`0`, `1`, or `2` per surviving active edge written
  in the batch; `0` for node-only batches). Subsequent same-scope batches
  providing the missing nodes resolve graph traversal without rewriting edges.
  Cross-scope active endpoints and read-only handles fail atomically with
  `ErrorKind::ScopeViolation`, and all other batch invariants remain strict.
  After bulk loading, verify graph completeness read-only with
  `fathomdb doctor data-plane-integrity --check edge_endpoint_integrity` or
  `fathomdb doctor check-integrity`.

## Partitioned frozen-read stability, purge lineage, and query scaling (0.8.32)

- **Partitioned frozen-read additive stability (`ADR #103`):** Schema 39
  `FrozenReadContextV1` tokens validate surface-selective partitioned watermarks
  so disjoint-`kind` additive writes/actuations, `append_only_log` appends,
  `latest_state` upserts (against canonical/search/evidence/graph surfaces),
  disjoint-scope writes/lifecycle/erasure, and disjoint-`(scope, kind)`
  background vector commits do not drift unrelated frozen contexts. Same-`(scope,
  kind)` writes, graph-affecting edge writes, destructive mutations in `scope`,
  dependency/closure changes in `scope`, and global structural changes fail
  closed. In `Engine::resolve_evidence_many`, post-decode `Edge`/`GraphArm`
  slots whose edge partition drifted return per-slot
  `EvidenceResolveManyItemV1::Refused` (`EvidenceUnavailable`) while unaffected
  node-only slots still resolve. Because disjoint kinds and scopes share the
  FTS5 `search_index` table, raw FTS5 `bm25()` scores remain live corpus
  statistics and are not frozen across concurrent additive writes.
- **Shared-bucket `Engine::purge` receipt preservation (`WP-41A`):**
  Single-node `Engine::purge(logical_id)` narrows actuation receipt redaction to
  purged entity/revision references so surviving sibling entities sharing the
  same `source_id` bucket keep their idempotent actuation receipts (while
  `Engine::erase_source` and batch `Engine::erase_sources(&[&str])` continue
  redacting the entire matching `source_id` bucket(s)), and maintains monotonic
  cursor floors across post-purge writes.
- **Query scaling (`WP-41B`):** `Engine::search_with_evidence` with
  `include_explanation = false` tracks lightweight `EvidenceContributionV1`
  without incurring `explain = true` cosine/status/`PerHitExplain` overhead.
  `read::get` and `read::get_many` with `ReadView { include_superseded: true, .. }`
  use indexed `SEARCH`-only lookup without scanning `canonical_nodes`.

## Day-2 maintenance and opt-in open-time migration (0.8.36+, Schema 42)

- **Hot backup (`Engine::backup<P: AsRef<Path>>(&self, out_path: P) -> Result<BackupReport>`):**
  Executes SQLite `VACUUM INTO` on a pooled reader connection without acquiring
  the writer mutex (under the open `.lock`), checks `PRAGMA integrity_check ==
  "ok"`, writes a companion `<out_path>.sha256` digest file, refuses existing
  targets/symlinks/live-DB collisions, and returns a top-level typed
  `BackupReport` (`path`, `bytes`, `schema_version`, `sha256`). Restore remains
  CLI-only (`fathomdb doctor verify-export` verifies snapshots read-only).
- **Online incremental compaction (`Engine::compact(&self, max_pages: u32) -> Result<CompactReport>`):**
  Reclaims up to `max_pages` freelist pages in chunked `PRAGMA
  incremental_vacuum` passes on `auto_vacuum = INCREMENTAL` stores (fresh Schema
  `40+` and `fathomdb import --auto-vacuum incremental` defaults), repacks
  sparse `ActiveOnly` vector chunks when applicable (`vector_chunks_compacted`),
  and runs `PRAGMA wal_checkpoint(PASSIVE)`, returning a top-level typed
  `CompactReport` (`auto_vacuum_mode`, `page_count_before`, `page_count_after`,
  `freelist_before`, `freelist_after`, `pages_reclaimed`, `wal_busy`,
  `wal_log`, `wal_checkpointed`, `vector_chunks_compacted`). Legacy Schema
  37–39 stores upgraded in place retain `auto_vacuum = NONE`, so `compact` skips
  vacuum (`auto_vacuum_mode == "none"`, `pages_reclaimed == 0`) while still
  running the passive checkpoint until rebuilt via `fathomdb export` and
  `fathomdb import`.
- **Opt-in open-time migration (`OpenOptions::with_migrate`):**
  Default `Engine::open` remains strictly `CurrentOnly` (Schema `42` Path A in
  `0.8.40`; Schema `41` in `0.8.36`–`0.8.39`; `40` in `0.8.35`). Calling
  `OpenOptions::default().with_migrate(backup_dir)` (or setting `migrate = true`
  and `migrate_backup_dir = Some(dir)`) requires a non-empty backup directory
  distinct from the database parent directory. Under `ADR-0.8.36` (`H2`),
  upgrading legacy pre-Schema-`41` (`37..=40`) `vec0` stores to Schema `42`
  requires offline `fathomdb migrate --backup-dir <dir> <db_path>` (only
  `fathomdb-cli` links `legacy-vec0-migrate`); SDK `OpenOptions::with_migrate`
  upgrades committed Schema `41 -> 42` atomically in-process with a
  SHA-256-verified backup (acting as a clean no-op on Schema `42`) and refuses
  `< 41` stores fail-closed with `ErrorKind::IncompatibleSchemaVersion` while
  preserving `phase='queued'` erasure requests. DDL failures classify as
  `ErrorKind::Migration`, with typed `schema_version_before`,
  `schema_version_current`, and `step_id` fields on
  `Error::Open(EngineOpenError::MigrationError { ... })`. (To enable the
  pinned default embedder on `OpenOptions`, set field `use_default_embedder:
  true` with `..Default::default()`.)

## 0.8.37 retrieval, evidence helpers, bounded grouping, and precomputed query vectors

### Actual CE scores and sampled windows (`Slice 20`)

The `0.8.37` implementation adds opt-in actual raw-score receipts and bounded
sampled-window scoring to ordinary, frozen and evidence-bearing SDK search.
Default head scoring remains unchanged. Enable observations alone to inspect
actual logits without changing the scoring policy; windows imply observations.

```rust,no_run
use fathomdb_sdk::{CeWindowOptions, SearchOptions};
let mut options = SearchOptions::default();
options.rerank_depth = 10;
options.ce_windows = Some(CeWindowOptions { max_windows: 2, max_total_pairs: 20 });
// let result = engine.search("question", options)?;
```

Window bounds are 1–4 windows/candidate, 1–160 pairs/query, 4096 query UTF-8
bytes before tokenization, 128 query tokens, 64KiB original body bytes and
16,384 body tokens. Every offered query/window pair fits 512 packed positions.
Over-budget or invalid input is refused. Winner offsets are original half-open
UTF-8 bytes with exact body SHA-256, distinct from stored-vector snippet head
coverage. Best means the highest measured logit among sampled windows.

Receipts distinguish measured zero, neutral failure, model unavailable, disabled
and out-of-pool status. Full seed/final pool summaries include losing candidates;
query work counters distinguish cache reuse and scorer API calls. Missing scores
are null/None, never fabricated zeroes. Version locators are store/snapshot-local,
not artifact provenance. No global exact-ranking, general answer-quality or
engine-abstention guarantee follows. MCP explicitly refuses these controls and
directs clients to SDK CE routes.

### Stateless exact evidence helpers (`Slice 40A`)

`fathomdb_sdk::pack_evidence(&[EvidencePackInput], &EvidencePackOptions)` and
`fathomdb_sdk::map_ce_winner_to_evidence(&SearchHit, &CeHitObservation, &EvidenceSidecarEntryV1, &ResolvedEvidenceV1)`
are synchronous standalone governed package operations (bringing the shared
governed operation count to `63`), paired with the five shared carriers
`EvidencePackInput`, `EvidencePackOptions`, `EvidencePack`, `EvidencePackEntry`,
and `CeEvidenceMapping`. Callers supply an explicit byte budget; oversized spans
are omitted whole (never truncated mid-span), exact UTF-8 source bytes are
preserved verbatim, and no model calls occur. Intentionally excluded from MCP.

### Group-aware bounded search (`Slice 40B`, `grouped_v1`)

`SearchOptions`, `TextSearchOptions`, `ProjectedTextSearchOptions`,
`FrozenSearchOptions`, and `EvidenceSearchRequestV1` accept additive
`collapse: Option<CollapseOptions>` (default `None`), and the SDK re-exports
`CollapseOptions`, `GroupingDiagnostics`, `GroupingSourceDiagnostics`, and
`GroupingStageDiagnostics`. Build options with `CollapseOptions::new(name)?`
and optional `.with_max_per_group(1..=100)?` (default `1`). Active lifecycle
keys are evaluated authoritatively from `canonical_property_values`;
`SearchResult.grouping` reports `policy_id = "grouped_v1"` and truthful vector
domain completion (`domain_complete`, `stop_reason`, `source_domains_complete`)
while withholding internal vector scan counts (`None`), and
`QueryTrace.dropped_edge_hits` is route-qualified (`0` post-admission collector
rejections under `grouped_v1`). Combining `collapse` with `use_graph_arm`,
`SearchExpandOptions` (`search_expand` / `search_expand_frozen`),
`include_superseded`, or `include_inactive` fails closed with
`ErrorKind::InvalidArgument`.

### Compatible precomputed query vectors (`Slice 50`)

`SearchOptions`, `FrozenSearchOptions`, and `EvidenceSearchRequestV1` accept
additive `query_vector: Option<QueryVectorInput>` (default `None`), and the SDK
re-exports `QueryVectorInput` and `QueryVectorRepresentation`
(`UncenteredNormalizedF32`). Callers on provider-free opens
(`use_default_embedder = false`) can run dense/hybrid search against the
supported default cohort (`profile = "default"`, `"fathomdb-bge-small-en-v1.5"`,
`"5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"`, `dimension = 384`) without loading
an in-process embedding model. Non-finite values, `f64 -> f32` overflow, zero
norm, and L2 norms outside `1.0 ± 1e-4` fail closed with
`ErrorKind::InvalidArgument`; `-0.0` canonicalizes to `+0.0` with no silent
renormalization or boundary `mean_vec` subtraction. `_fathomdb_embedder_profiles`
snapshot state is folded into `FrozenReadContextV1` (`SERVING_DOMAIN_V4` on
Schema `>= 41`) and `EvidenceRefV1`, and context authentication runs before
option/`query_vector` validation. Profile identity fields check compatibility
only (not cryptographic provenance). `TextSearchOptions`,
`ProjectedTextSearchOptions`, and `SearchExpandOptions` intentionally omit
`query_vector`.

## 0.8.38 cross-process read-only coexistence, Stage 1 replication & WAL checkpointing

- **`Engine::open_readonly(path, options)` (`64` governed operations):** Opens
  an existing database mutation-free using never-unlinked shared `<db>.rlock` so
  readers coexist concurrently with a live writer process (`<db>.lock`), falling
  back to SQLite `immutable=1` in `0555` read-only directories. Any mutating,
  admin, or write-side call returns `ErrorKind::ReadOnly` (`50` shared error
  classes).
- **Stage 1 replication & coordinated WAL checkpoints (`ADR #109`):** Re-exports
  `WalReplicationMode` (`Standard` default with `PRAGMA wal_autocheckpoint = 1000`
  and coordinated post-`drain()` / bulk-ingest checkpoints safe under concurrent
  `open_readonly` readers; `ExternalLitestream` opt-in with
  `wal_autocheckpoint = 0`, `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`, fail-closed
  `ExplicitMaintenance` GDPR physical-erasure reconciliation, and `stat("-wal")`
  health telemetry via `Engine::status` / `EngineStatus`).

## 0.8.39 observability, `read::catalog`, `F3` predicates & `1F` graph pagination

- **Governed `Engine::metrics_snapshot()` & error ergonomics (`ADR #110`, `66`
  governed operations / `110` allowlist members):** Adds
  `Engine::metrics_snapshot(&self) -> Result<MetricsSnapshot>` with lock-free
  counters, 24-bucket `HistogramSnapshot` (`percentile_upper_us(p)`), storage/
  WAL/freelist/model gauges, and non-blocking `dropped_events`; opt-in
  `QueryTrace.timings_ms` (`QueryTimings`) and `GraphFrontierStats`;
  `Error::category(&self) -> ErrorCategory` (`Transient | Caller | Capacity |
  Fatal`) and `Error::is_retryable(&self) -> bool`; and static zero-echo
  `WriteValidation` `field`/`reason` diagnostics on
  `Error::Engine(EngineError::WriteValidation { field, reason })`.
- **Governed `read::catalog(&engine)` (`ADR #112`) & `F3` predicates
  (`ADR #111`):** Adds `read::catalog(&engine) -> Result<CatalogV1>` running
  on a single deferred reader transaction compatible with `Engine::open_readonly`
  with five `CatalogBoundsV1` bounds, exactness flags, and `D01` nondisclosure.
  Extends `PropertyPredicate` with `In` (`1..=64` homogeneous scalars), `And`,
  and `Or` (`1..=8` branches) across `search`, `read::canonical_page`,
  `read::list`, and `graph::expand`, using additive `0x50 0x02`
  `FrozenReadContextV1` framing and Path A `InSet` pushdown.
- **`1F` graph pagination (`ADR #113`):** Replaces bare-list `graph::neighbors`
  in place with `GraphNeighborsPageV1` (`schema_version`, `nodes`, `complete`,
  `truncation_reason`, `next_cursor`), adds `GraphTruncationReasonV1`
  (`ResultLimit`, `WorkLimit`, `CteCap`), bumps root `GraphExpandResultV1`
  schema version to `2`, detects `cte_cap = 2500` saturation at depth `2..=3`,
  and adds bounded authenticated `fdbgc1.` (`<= 2,048 B`) pagination across
  `graph::neighbors` and `graph::expand`.

## 0.8.40 vector retention, high-scale graph & `ActivateStagedSource`

- **Superseded-vector hygiene (`ADR #116`):** Exposes `VectorRetentionMode`
  (`AllRevisions` default / `ActiveOnly` opt-in), `OpenOptions::with_vector_retention`,
  `Engine::vector_retention()`, and `CompactReport.vector_chunks_compacted`.
- **Staged parent-chunk atomic cutover (`ADR #118`):** Exposes
  `ActivateStagedSourceV1` (`ActuationOperationV1::ActivateStagedSource`,
  `.with_require_embedded(bool)` defaulting to `true`) for single-transaction
  atomic cutover of `Pending` parents and derived chunks.
- See the [Configuration and Behavior Reference](config.md#configuration-and-behavior-reference)
  for defaults, trade-offs, and cross-setting interactions.
