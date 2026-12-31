---
title: Wire Format & On-Disk Layout
date: 2026-12-30
target_release: 0.8.40
desc: On-disk Schema 42 Path A file layout, TABLE_MANIFEST, migrate boundary, frozen-read 0x53 0x39 trailers, and V1 wire token/envelope grammars
blast_radius: dev/design/fathomdb-data-plane-architecture-v2.md; dev/design/engine.md; dev/design/migrations.md; dev/design/rust-vec-path-a-design.md
status: locked
---

# Wire Format & On-Disk Layout

FathomDB has no standalone IPC protocol; the public wire surface consists of the
on-disk SQLite file set, `PRAGMA user_version`, and the cross-SDK V1 JSON/token
envelopes. Layout and admission owners: [`engine.md`](../design/engine.md),
[`migrations.md`](../design/migrations.md), and
[`rust-vec-path-a-design.md`](../design/rust-vec-path-a-design.md).

## 1. File set & Schema `42` compatibility boundary

On-disk files: `<db>.sqlite`, `<db>.sqlite-wal`, `<db>.sqlite.lock`,
`<db>.sqlite.rlock` (persistent shared-reader lock sidecar, `ADR-0.8.38 #108`),
and optional `<db>.sqlite-journal`. No secondary version manifest exists.

- **Sentinel:** SQLite `PRAGMA user_version` (`fathomdb_schema::SCHEMA_VERSION = 42`).
- **Fresh open:** Missing or zero-length path with `create_if_missing = true`
  bootstraps directly to Schema `42` with `PRAGMA auto_vacuum = INCREMENTAL`
  and records a `mode = 'bootstrap'` row in `_fathomdb_schema_migrations`.
- **Existing open:** Non-empty databases open by default **only** at effective
  committed `user_version == 42`; `<= 41`, `>= 43`, and non-empty version `0`
  fail closed with `IncompatibleSchemaVersion` before mutation. Any rogue
  `vector_default` / `vector_default_*` table in a Schema `42` store is refused
  fail-closed at open before WAL/DB mutation.
- **Standing upgrade:** `fathomdb migrate` ([`cli.md`](cli.md)) upgrades
  quiescent committed Schema `37..=41` stores offline to Schema `42`
  (`S42-SCALE-RETENTION`, with CLI-only `legacy-vec0-migrate` for `< 41` hops)
  in a single verified pre-chain backup. Under [`ADR-0.8.36 #105`](../adr/ADR-0.8.36-path-a-vector-storage.md)
  (`H2`), SDK `OpenOptions` / `Engine.open(..., migrate=true, migrate_backup_dir=...)`
  refuses `< 41` legacy `vec0` stores fail-closed (directing callers to
  `fathomdb migrate`), upgrades Schema `41 -> 42` in-process, and acts as a
  clean no-op on Schema `42`.

## 2. Schema `42` (`S42-SCALE-RETENTION`) & `TABLE_MANIFEST`

`fathomdb_schema::TABLE_MANIFEST` is the single declarative registry of **`40`
tables** (`36` regular including the `5` Path A packed-vector tables + `4` FTS5
virtual, classified by `TableExportClass`), paired with `FTS5_SHADOW_SUFFIXES`
and `BUILTIN_NON_VISIBILITY_TRIGGERS` (plus legacy `VEC0_NAMED_SHADOW_SUFFIXES`
/ `VEC0_NUMBERED_SHADOW_PREFIXES` retained solely for pre-`41` migration and
rogue-table guards):

- **Scope-leading composite keys (`ADR-0.8.32 #100`):** Canonical
  (`canonical_nodes`, `canonical_edges`, `canonical_property_values`),
  provenance (`canonical_node_provenance`, `source_locators`), dependency &
  closure (`source_dependencies`, `dependency_closures`), actuation
  (`actuation_receipts`, `actuation_receipt_refs`), erasure
  (`_fathomdb_erasure_requests`, `_fathomdb_erasure_pending_closures`,
  `_fathomdb_erasure_pending_redactions`), and projection (`projection_mapping`,
  `_fathomdb_projection_pending`) tables key on `(scope, ...)`, defaulting
  single-scope stores to `scope = ""`.
- **Path A packed-BLOB vector storage & spans (`ADR-0.8.36 #105`, amended `ADR-0.8.40 #116`):** Replaces
  `vec0` `vector_default` with `5` normal SQLite `OptInVector` tables:
  `_fathomdb_vector_chunks` (256-row default chunks configured via
  `_fathomdb_embedder_profiles.chunk_rows`, keyed by `(scope, kind, source_type)`,
  packed `rowids_blob`, 1-bit `bin_blob`, `active_mask`, `active_head_count`
  zone map + partial index `_fathomdb_vector_chunks_active_head_idx WHERE active_head_count > 0`,
  lifecycle/validity/status columns), `_fathomdb_vector_chunk_sq8` (opt-in sibling SQ8 codes),
  `_fathomdb_vector_chunk_attrs` (unbounded dynamic `Filterable` attributes),
  `_fathomdb_vector_row_loc`, and `_fathomdb_vector_f32` (uncentered `f32`
  payloads). `_fathomdb_embedder_profiles` adds `chunk_rows`, `quant_mode`
  (`'bin1_f32'` default | `'bin1_sq8_f32'`), `model_blob`, and Schema `42`
  `vector_retention TEXT NOT NULL DEFAULT 'all_revisions' CHECK(vector_retention IN ('all_revisions', 'active_only'))`
  (folded into `declaration_digest()` for `schema_version >= 42`).
  `_fathomdb_vector_spans` records per-vector UTF-8 head coverage (`NULL` =
  unknown); `_fathomdb_vector_kinds` holds opt-in custom node vector-kind
  enrollment.
- **Schema `42` high-scale edge indexes (`ADR-0.8.40 #117`):** Replaces
  active edge indexes with 4-column covering partial indexes
  `canonical_edges_scope_{from,to}_active_idx(scope, from_id/to_id, kind, to_id/from_id) WHERE superseded_at IS NULL`,
  adds three partial body-bearing edge indexes:
  `canonical_edges_scope_cursor_body_idx(scope, write_cursor) WHERE body IS NOT NULL`,
  `canonical_edges_scope_tinvalid_body_idx(scope, t_invalid) WHERE body IS NOT NULL AND t_invalid IS NOT NULL`,
  and `canonical_edges_write_cursor_body_idx(write_cursor) WHERE body IS NOT NULL`,
  and drops redundant non-partial `canonical_edges_scope_{from,to}_id_idx`
  (`-26.4 MiB` net vs. Schema `41`).
- **Typed inline properties & operational store:** Nullable `properties` columns
  store sorted-key flat primitive JSON (`Str | Int(i64) | finite Float | Bool`;
  `-0.0 -> 0.0`, `NULL` when omitted/empty) indexed in `WITHOUT ROWID`
  `canonical_property_values(entity_class, write_cursor, attr_name, value_type, text_val, num_val, bool_val)`
  with 3 partial typed indexes. `operational_collections` seeds
  `projection_failures`; `operational_mutations` and `operational_state` carry
  `scope`.
- **Projection & generation tables:** `_fathomdb_projection_registry` keys on
  `PRIMARY KEY(entity_class, name)`; projection generation IDs follow grammar
  `pgen1:<32-lower-hex>`.
- **Visibility state & 60 triggers (`ADR-0.8.32 #103`):**
  `_fathomdb_read_visibility_state` holds `coalescing`, `generation`,
  `state_nonce`, `global_struct_gen`, and `global_struct_nonce` (64 lower hex).
  `_fathomdb_scope_visibility_watermarks` (`PRIMARY KEY(scope, partition_kind) WITHOUT ROWID`)
  tracks per-partition monotonic watermarks across `node:<kind>`, `node_all`,
  `edge:<kind>`, `edge_any`, `vector_ready:<kind>`, `vector_ready_all`,
  `op_log:<collection>`, `op_state`, `scope_destructive`, and `scope_dependency`.
  All `60` visibility triggers across `20` tables (`8` scope-bearing, `5`
  row-owned, `7` global metadata) remain active for uncoalesced (`coalescing = 0`)
  writes.
- **Erasure & provider metadata:** Persisted physical-erasure policy (`Autonomous`
  | `ExplicitMaintenance`) and RootDebt journal are distinct from queued
  `_fathomdb_erasure_requests` ([`explicit-maintenance-erasure/production-design.md`](../design/explicit-maintenance-erasure/production-design.md)).
  Built-in provider admission pins BGE/Mean or explicit `None` with persisted
  TC-68 verification markers ([`contracts/open-config.md`](contracts/open-config.md)).

## 3. V1 JSON wire conventions & envelopes

Across cross-SDK V1 JSON objects (`schemaVersion: 1`, except root
`GraphExpandResultV1` which carries `schemaVersion: 2` under `ADR-0.8.39 #113`
Option A while requests and all nested sub-objects remain `schemaVersion: 1`):

- Field names are `camelCase`, enum values are `lower_snake_case`, and new `u64`
  values (`maxWorkUnits`, `workUnits`, `writeCursor`, `asOfWriteCursor`,
  projection cursors/counts) serialize as canonical unsigned base-10 decimal
  strings (no leading zeros). Signed `i64` values (`asOfEpochMs`, inline `Int`
  properties outside `±(2^53 - 1)`) stay exact 64-bit integers (`bigint` in TS).
- Requests are recursively closed (unknown keys fail closed); responses ignore
  additive fields while rejecting unknown closed enums/unions.
- Typed error envelopes carry closed `reason` and non-disclosing RFC 6901
  `fieldPath`: `FDB_FROZEN_READ`, `FDB_PROJECTION_GENERATION`, `FDB_PAGE`,
  `FDB_EVIDENCE`, `FDB_DEPENDENCY_TRACE`, `FDB_GRAPH_EXPANSION`,
  `FDB_EMBEDDER_REQUIRED`, `FDB_SCOPE_VIOLATION`, and
  `FDB_DATA_PLANE_INTEGRITY`.
- Shared error taxonomy carries **`50` shared error classes** (`1` base + `49`
  concrete leaf classes; [`contracts/errors.md`](contracts/errors.md)).

## 4. Token grammars & partitioned frozen-read trailers

| Token / Object | Bound & wire grammar | Authenticated binding |
| --- | --- | --- |
| `FrozenReadContextV1` | `<= 1,024 B` (`492 B` unscoped / `556 B` scoped on Schema `39+`, including Schema `41`; `468 B` headroom preserved); opaque DB-local HMAC token with trailing 34 B `[0x53, 0x39]` `SurfaceTags` (`op_state_tag`, `node_all_tag`, `projection_readiness_tag`, `edge_kind_tag`) | DB ID, SHA-256 of canonicalized `ScopePolicy` (`fathomdb-scope-policy-v1\x00`), `effectiveValidAt`, `ReadContextV1.eligibility` (`0x50 0x01` simple `Compare` or `0x50 0x02` `F3` `In`/`And`/`Or` digest input), `SERVING_DOMAIN_V4` universal digest (`global_struct`, `current_generation`, `scope_destructive`, plus Schema `>= 41` raw `_fathomdb_embedder_profiles` `'default'` state hash), partitioned node/dependency watermarks |
| `PageV1.nextCursor` | `<= 2,048 B` opaque cursor (`FDB_PAGE`) | DB ID, operation, selector, frozen-context digest, limit, ordering version, last `writeCursor` |
| Ranked evidence (`fdbev1.`) | `<= 2,048 B` content-free HMAC token (`FDB_EVIDENCE`); optional `+65 B` raw (`+130` hex chars, worst-case `1,006 B <= 2,048 B`) trailing `0x51 \|\| request_commitment[32] \|\| profile_mean_commitment[32]` when `query_vector` is `Some` (`0` extra bytes when `None`) | DB ID, frozen `context_digest`, artifact revision, provenance, projection origin, retrieval contribution, plus optional `query_vector` request & profile/mean commitments |
| Graph evidence (`fdbgev1.`) | Exact `704` chars: `fdbgev1.` + `696` lower hex (`nonce[16] \|\| ciphertext[300] \|\| mac[32]`); `payload[7]` = `0` (current) or `1` (`as_of`) | DB ID, frozen context, target + terminal-edge revisions, canonical `edgePredicates`/`targetPredicates` (tag `1` for `Compare`-only, tag `4` for `F3` `In`/`And`/`Or`), prefix-free `as_of` tags (`2u8 + u64` / `3u8 + i64`), optional prefix-free `cursor` tag (`5u8 + encode_string(cursor)` emitted iff `request.cursor.is_some()`) |
| Graph pagination cursor (`fdbgc1.`) | `<= 2,048 B` (`fdbgc1.<nonce_hex>.<ciphertext_hex>.<mac_hex>`, 4 dot-separated lower-hex segments; HMAC-SHA256-CTR stream `fathomdb.graph-cursor.stream.v1\0` + Encrypt-then-MAC `fathomdb.graph-cursor.v1\0`; `FDB_PAGE` / `FDB_FROZEN_READ`) | DB ID, operation (`graph.neighbors` vs. `graph.expand`), `ScopePolicy` SHA-256 digest, ordering version (`1`), `page_limit`, canonical request digest (with `cursor = None`), `effective_valid_at`, snapshot binding (`Frozen` token digest or scope-partitioned `Current` watermarks), and deterministic keyset position (using `scope_idx` without leaking scope strings) |

- **Partitioned additive stability (`ADR-0.8.32 #103`):** Disjoint-`kind`
  additive writes, `AppendOnlyLog`/`LatestState` writes (against canonical/search/
  evidence/graph surfaces), disjoint-scope mutations, and disjoint `(scope, kind)`
  projection commits preserve frozen contexts; same-partition writes, destructive
  or dependency mutations in `scope`, global structural changes, and uncoalesced
  SQL fail closed. FTS5 `bm25()` raw scores reflect live corpus statistics while
  eligibility, membership, order keys, and evidence bytes stay strictly frozen.
- **Evidence resolution & `resolve_evidence_many`:** `EvidenceResolveManyRequestV1`
  accepts `1..=50` refs and returns per-slot `{ status: "resolved", resolved }`
  or `{ status: "refused", reason, fieldPath: "/evidenceRefs/{i}" }`, preserving
  order and duplicates; drifted post-decode `Edge`/`GraphArm` slots refuse
  per-slot while unaffected node-only slots resolve. Artifact-scoped
  `propertyPredicates` clear on source authorization (`traceDependency` stays
  symmetric); `GraphArm` `SearchHit.sourceId` reports the traversed edge while
  `ResolvedEvidenceV1.sourceId` resolves the returned node's canonical source.
- **Explanation & hints wire:** `Explanation.correlationId` is non-empty on
  every explained search; `PerHitExplain` carries `structural`, optional
  `vectorCosine` (`[-1.0, 1.0]` when `vectorRank != null`, else `null`),
  `graphSeedSource` (`fused_top_k | edge_fts | entity_fts | null`), and
  `graphHopDepth`. `EvidenceSearchRequestV1.hints` (default `false`) enables
  closed-enum `SearchResult.hints` with zero record content.
- **Streaming logical export container (`fathomdb.logical-export/v2`, `0.8.34` Slice 30):**
  Flat directory or strict POSIX USTAR `.tar` archive (`manifest.json` first, `<= 1 MiB`,
  `#[serde(deny_unknown_fields)]`, 155-byte USTAR `prefix` zeroed/rejected, regular-file
  typeflags `'0'`/`'\0'` only, strict octal sizes `<= 8 GiB - 1`, verified 512-byte zero
  padding and 1024-byte EOF with zero trailing bytes). Declares SHA-256, `byte_len`, and
  `row_count` for all 12 `DurableAuthority` NDJSON files, `non_canonical_terminal_cursors.ndjson`,
  and mandatory `dependency_closures.ndjson`, plus opt-in `--include-audit` (`actuation_receipts.ndjson`,
  `actuation_receipt_source_refs.ndjson`) and opt-in `--include-vectors` (packed little-endian
  uncentered `vectors.f32.bin`, `vector_rows.ndjson`, `vector_spans.ndjson`, and content-free
  `embed_probe.ndjson`; strictly omits `embedding_bin` and `mean_vec`). In `0.8.40`,
  `ManifestEmbedderIdentityV2` carries `vector_retention` (default `"all_revisions"`,
  allowlisted `"all_revisions" | "active_only"`) for lossless `ActiveOnly` export/import round-trip.

## Stateless evidence helper transport (0.8.37 candidate)

The two private JSON bridges carry only the source identity/body/locator fields
used by `pack_evidence` and `map_ce_winner_to_evidence`; unrelated resolved
properties/dependencies are not serialized. Unknown fields and invalid numeric
representations refuse. Source coordinates use canonical unsigned decimal u64
strings, preserving zero; bounded counts/rendered byte coordinates use JSON
integers. Input and output source-map semantics are owned by
[graph-evidence](contracts/graph-evidence.md#stateless-exact-evidence-packaging-0837-candidate).
No stored schema, frozen authority token, evidence reference grammar or MCP
wire operation changes.

## Bounded grouping private transport and witness omission (0.8.37 candidate)

Private PyO3/NAPI search routes append optional closed `collapse_json`
(`<= 32 KiB` pre-serde, `#[serde(deny_unknown_fields)]`, `collapse_by` +
optional `max_per_group` `1..=100`) and return optional `grouping_json` when
grouping is active. Absence preserves existing wire payloads unchanged. Shared
`16 MiB` pre-copy phase admission covers retained Rust owners, native/host
copies, and JSON staging across PyO3, NAPI, and owned-stdio MCP (`F = I + P + 34`,
`3F + 3*min(F, 2 MiB)`).

No Schema `42` table count (`40`), `FrozenReadContextV1` token size (`492 B`
unscoped / `556 B` scoped), `fdbev1.` grammar (`<= 2,048 B`), or governed
engine verb count (`66` live ops / `110` allowlist members) changes in `0.8.40`.
PyO3/NAPI `grouped_output.rs` tunes property-map slot reservation to `512 B`/key
while `EvidenceRefV1` retains `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048`. The private 32-byte `GroupingDiagnostics` sequence
witness is strictly Rust-internal (`#[serde(skip)]`) and never appears on any
native, Python, TypeScript, or MCP wire surface.

## Precomputed query-vector commitments & `fdbev1.` `0x51` trailer (0.8.37)

- **Canonical digests:**
  - `vector_digest` = `SHA-256("fathomdb.query_vector.v1\0" || len_prefixed(profile, embedder_name, embedder_revision, u32_be(dimension), representation_wire, canonical_f32_le_bytes))` with `-0.0_f32` canonicalized to `+0.0_f32`.
  - `profile_mean_digest` = `SHA-256("fathomdb.query_profile_mean.v1\0" || 0x01 || len_prefixed(profile, name, revision, u32_be(dimension), u32_be(chunk_rows), quant_mode, optional_mean_vec_bytes))`.
- **`SERVING_DOMAIN_V4` (Schema `>= 41`):** Appends a 32-byte SHA-256 hash
  (`fathomdb.serving_profile_state.v1\0`) over the raw `'default'` row of
  `_fathomdb_embedder_profiles` (or an explicit domain-tagged absent sentinel
  if no `'default'` row exists). `FrozenReadContextV1` wire size stays `492 B`
  unscoped / `556 B` scoped; Schema `31`/`32` normative fixtures are untouched.
- **`fdbev1.` optional trailing `0x51` binding:** Omitted (`0` bytes) when
  `query_vector` is `None`. When `Some`, appends HMAC-covered `0x51` (`'Q'`) +
  `HMAC-SHA256(key, "fathomdb.evidence.query_vector_request.v1\0" || vector_digest)` +
  `HMAC-SHA256(key, "fathomdb.evidence.profile_mean.v1\0" || profile_mean_digest)`
  (`+65 B` raw = `+130` hex chars; worst-case `1,006 B <= 2,048 B`). Any
  unrecognized trailing tag, truncated tail, or extra trailing byte fails closed
  with `EvidenceUnavailable`. Grouped `MintWitness` streams `0x00` or
  `0x01 || request_commitment || profile_mean_commitment` into
  `fathomdb.grouped.evidence-sequence.v1\0`.

## Low-latency observability & zero-echo `WriteValidationError` delta (0.8.39)

[`ADR-0.8.39 #110`](../adr/ADR-0.8.39-low-latency-observability-and-error-ergonomics.md)
makes **zero** on-disk schema, `TABLE_MANIFEST` (`40` tables), `SCHEMA_VERSION = 41`,
frozen-read token, or evidence-reference grammar changes:

- **`WriteValidationError` payload:** Replaces the message-less unit payload
  with static-only `{ field, reason }` (`field: string | null`, `reason: string`
  lower-snake token; zero caller data echoed) on Rust, PyO3, and NAPI envelopes.
- **Pull-first `MetricsSnapshot` & 7-field `CounterSnapshot`:** `CounterSnapshot`
  restores `errors_by_code` / `errorsByCode` across all three SDKs (omitting
  zero-count codes). `MetricsSnapshot` carries fixed 24-bucket power-of-2
  microsecond `HistogramSnapshot` arrays (`[0, 32) µs` through `>= 134.2 s`),
  `D01`-redacted storage/projection/erasure gauges, and cached model/GPU/`tegra-pool`
  gauges.
- **Opt-in `QueryTrace` fields:** `QueryTrace` adds optional `timings_ms` /
  `timingsMs` and `graph_frontier` / `graphFrontier` strictly when explained,
  profiled, or sampled.

## `F3` predicate framing (`0x50 0x02` & `fdbgev1.` tag `4`) and `read.catalog` (0.8.39)

[`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
and [`ADR-0.8.39 #112`](../adr/ADR-0.8.39-governed-read-catalog.md) (`seq-456`)
make **zero** on-disk schema, `TABLE_MANIFEST` (`40` tables), `SCHEMA_VERSION = 41`,
or token-size changes:

- **Encode-only `FrozenReadContextV1` `0x50 0x02` context framing:**
  - Empty `property_predicates` emits nothing; `Compare`-only lists emit the
    existing **`[0x50, 0x01]`** bytes unchanged (historical context digests
    remain byte-stable).
  - Any `In`, `And`, or `Or` node emits **`[0x50, 0x02]`** followed by
    `u32_le(dedup_sorted_nodes.len())` and lexicographically sorted,
    deduplicated canonical node encodings (`encode_predicate_node_v2`) using
    1-byte node tags `0x01..=0x04` first:
    - `0x01` (`Compare`): `0x01 || encode_string(key) || op_byte(1..=6) || encode_scalar_v2(value)`
    - `0x02` (`In`): `0x02 || encode_string(key) || val_tag(1..=4) || encode_u32(dedup_sorted.len()) || payloads...`
    - `0x03` (`And`): `0x03 || encode_u32(dedup_sorted_children.len()) || children...`
    - `0x04` (`Or`): `0x04 || encode_u32(dedup_sorted_children.len()) || children...`
    - Scalar tags: `1` = String (`u32 len || utf8`), `2` = Int (`i64 LE`),
      `3` = Float (normalized `f64` bits LE, `-0.0 -> 0.0`), `4` = Bool
      (`0u8 | 1u8`).
  - Raw encoded context stays bounded by `CONTEXT_MAX_BYTES = 64 KiB` and feeds
    the fixed 32-byte `binding.context_digest`; serialized `FrozenReadContextV1`
    stays `492 B` unscoped / `556 B` scoped (`468 B` headroom under `1,024 B`).
    Zero decoder shim exists.
- **`fdbgev1.` tag `4` canonical bytes:** `Compare`-only `edgePredicates` /
  `targetPredicates` retain tag **`1`** unchanged; any `In`/`And`/`Or` emits tag
  **`4`** (disjoint from `1`/`2`/`3`) with canonically sorted/deduplicated
  `encode_predicate_node_v2` lists for both fields. Wire token length stays
  exact **`704`** chars.
- **Graph expand JSON predicate grammar:** Closed discriminator objects:
  `Compare` (`{"key", "op": "eq"|"ne"|"lt"|"lte"|"gt"|"gte", "value"}`),
  `In` (`{"key", "op": "in", "values": [scalar, ...]}`),
  `And` (`{"op": "and", "predicates": [...]}`), and
  `Or` (`{"op": "or", "predicates": [...]}`). Unknown/mixed keys and bound
  violations fail closed with nested RFC 6901 `fieldPath`s.
- **Governed `read.catalog`:** Pure read-only SQLite snapshot over existing
  Schema `41` tables; adds no on-disk file, table, or wire token format.
