---
title: MCP Tools, Envelope & Field Census (fathomdb-mcp)
date: 2026-12-31
target_release: 0.8.40
desc: Common tool arguments, compact text grammar, serialized field census, hints vocabulary, opt-in bounded properties readback, activate_staged_source, and all 7 read + 2 opt-in write tool schemas for fathomdb-mcp
blast_radius: src/rust/crates/fathomdb-mcp/**; dev/interfaces/mcp.md; docs/reference/mcp.md
status: locked
---

# MCP Tools, Envelope & Field Census (`fathomdb-mcp`)

Tool-level companion to [`mcp.md`](mcp.md) (launch, JSON config,
`SC-01`–`SC-11`, continuations, errors, embedded `Adapter` API).

## 1. Common call arguments & result envelope

- Every tool except `list_stores` takes optional `store` (falls back to
  `use_store` or `default_store`). Every tool takes optional `hints: bool`
  (defaults to config `hints`; excluded from `response_id` / `continuation`
  hashes).
- Every tool success and typed error emits one text content block.
  `result_format: "text"` omits `structuredContent` / `outputSchema`;
  `"structured"` declares `anyOf[<result>, {error}]` and sets text to the exact
  compact JSON of `structuredContent`. Field order is deterministic; maps are
  sorted; `validity_instant` is the sole time-derived field by default
  (`MR-043`), with one narrow opt-in exemption when `search` explicitly passes
  `explain: true` and `include_timings: true` (emits run-varying per-stage
  wall-clock `explanation.trace.timings_ms`; omitted by default).
- Common store-bound envelope fields: `store`, `epoch`, `validity_instant`
  (resolved now if `as_of` omitted; reused across continuations), `state` (live
  `EP-01` `visibility_state`), `degradation` (`[{arm, reason}]`), and `budget`
  (`{max_tokens, used_tokens, cut}`).

### Compact text grammar & token accounting

Quoted metadata (`q`) is a JSON string; `j` is compact JSON; enum words/handles
are bare. Search/expand replace CR/LF with ASCII space; fetch bodies retain
exact UTF-8 bytes.

| Output | Compact representation |
| --- | --- |
| `list_stores` | `stores: N default=<JSON string or null>`, then `q open=<bool> readiness=<word>[ default]` rows + hints. |
| `use_store` | `default store: q`. |
| `orient` | `orient store=q epoch=N validity_instant=N tokens=U/M[ cut]`, projection/readiness rows, `kinds: j`, `counts: j`, optional `edge_kinds: j` and `property_keys: j` (only when `include_schema: true`), `not_in_this_release=j`, `coverage: j`. |
| `search` | `search store=q epoch=N validity_instant=N mode=<word> hits=N completeness=<word> [kind=q] [continuation=c] [continuation_exact=false] response_id=r tokens=U/M[ cut]`. |
| search hit | `q arm=<word> score=<x.xxx> [ce=<x.xxx>] [anchor=<word>] [cut] [kind=q] [src=q] [hl=a-b,…] [scored_bytes=N] [props=j] [props_cut] \| <snippet>` (whole anchor omitted; empty highlights `hl=[]`; `props`/`props_cut` emitted only when `include_properties: true`). |
| explanations | Indented (2 spaces) `explain: j` after hit (per-hit JSON); `explanation: j` once for trace or unavailable status. |
| grouping | `grouping: j` once after hit/explanation lines when `collapse` was requested (omitted when ungrouped; never carries private witness fields). |
| `fetch` | Header (`store/epoch/validity/items/[state=j]/tokens`), then `record q kind=q bytes=N[ cut][ rev=q][ props=j][ props_cut]` + LF + exact `N` UTF-8 bytes + framing LF. |
| `fetch` item error | `error q <class>/<code> message=q remedy=q [candidates=j] [detail=q] [category=q] [is_retryable=<bool>] [validation=j] [busy=j]`. |
| `expand` | Header (`store/epoch/validity_instant/targets/complete/[bound]/[truncation_reason]/[next_cursor]/[frozen_context]/[state]/tokens`) + ordered `q kind=q hop=N edge=q[ cut][ props=j][ props_cut] \| <body>` + degradation + hints. |
| `feedback` | Header (`store/epoch/validity/status/[reason]/tokens`) + degradation. |
| `actuate` / `put_latest_state` | `actuate store=q epoch=N validity_instant=N operation_id=q outcome=<word> [resulting_write_boundary=N] [state=j] tokens=U/M[ cut]`. |
| top-level error | `error <class>/<code> message=q remedy=q [candidates=j] [detail=q] [category=q] [is_retryable=<bool>] [validation=j] [busy=j] [argument=q accepted=j] [refs_not_in_response=j] [refs_omitted=N]`. |

Token fit: compact `used_tokens = ceil(len_utf8(T(u))/4)`; structured fit
`ceil(2*len_utf8(S(u))/4) <= max_tokens` (converges within 4 renders;
`list_stores`/`use_store` unbudgeted). Only `max_tokens`-accepting tools
(`search`, `fetch`, `expand`) enforce `used_tokens <= max_tokens` (refusing
mandatory-metadata overflow with `bad_argument`): search drops trailing whole
hits (never recutting snippets), retrying without hints if hints lose all hits;
fetch cuts UTF-8 prefixes without dropping items (refusing `bad_argument` if
mandatory items cannot fit); expand cuts longest bodies first then drops
trailing targets (`bound = "budget"`). Fixed-receipt and full-orientation tools
without a `max_tokens` argument (`orient`, `feedback`, `actuate`,
`put_latest_state`) report `budget.{max_tokens, used_tokens, cut: false}`
truthfully without failing when `used_tokens > default_max_tokens`.

### Serialized field census (`field_census.rs`)

`src/rust/crates/fathomdb-mcp/tests/field_census.rs` verifies every exact leaf
path below in structured mode (`ref` = serde name of reference fields):

| Group | Exact fields | Compact classification |
| --- | --- | --- |
| Envelope | `store`, `epoch`, `validity_instant`; `state.{status,database_id,generation,nonce,canonical_write_boundary,projection_cursor,drift}`; `degradation[].{arm,reason}`; `budget.{max_tokens,used_tokens,cut}` | Header (`state=j`), degradation lines, tokens/cut |
| Unavailable | optional `verdict`; `not_in_this_release[]` | `verdict` omitted; orient lists `["verdict"]` |
| `orient` catalog | `kinds.{status,exact,time_capped,items[].{kind,name_complete,count,exact}}`; `counts.{status,exact,nodes,edges,operational_state_entries,operational_mutation_entries,nodes_exact,edges_exact,operational_state_exact,operational_mutations_exact}`; opt-in `schema.{edge_kinds.{status,exact,time_capped,items[].{kind,name_complete,count,exact}},property_keys.{status,exact,time_capped,items[].{entity_class,key,name_complete,declared_filterable,declared_searchable}}}` | Compact `kinds: j`, `counts: j`, and opt-in `edge_kinds: j` / `property_keys: j` lines (`status` in `available \| partial`) |
| `list_stores` / `use_store` | `default_store`, `stores[].{name,open,readiness,default}`; `store` | Quoted rows / selected store |
| `orient` projections | `projections[].{entity_class,name,roles[],fts,vector}`; `projection_status.projections[].{entity_class,name,dense_readiness}` | Joined by `(entity_class, name)` |
| `orient` readiness | `embedding_readiness.{state,usable_embedder,pending_count,affected_kinds[]}`; `projection_status.{runtime_embedder_available,runtime_unavailability_reason,vector_unsupported_kinds[]}` | Explicit lines; JSON arrays |
| `orient` coverage | `vector_coverage.{status,population,profile.{key,name,revision,dimension},records,known_records,unknown_records,truncated_known_records,known_body_bytes,unrepresented_known_bytes,unattributed_heads,reason,truncated_known_share.{numerator,denominator},unrepresented_known_byte_share.{numerator,denominator}}` | Compact `coverage: j` line |
| `search` & hits | `mode`, `response_id`, `completeness`, `continuation`, `continuation_exact`, `frozen_context`; `results[].{ref,kind,snippet,snippet_cut,snippet_anchor,scored_bytes,highlights[][],source_id,score,arm,ce_score,evidence_ref,artifact_revision_id,properties,properties_cut}` | Header + ordered hit rows |
| `explanation` | `explanation.trace.{query_chars,k,rerank_depth,pool_n,alpha,use_graph_arm,recency,embedder_id,ce_active,vector_hits,text_hits,graph_hits,dropped_edge_hits}`; opt-in `explanation.trace.timings_ms.{embed_wait_ms,embed_compute_ms,fts_node_ms,fts_edge_ms,vec_phase1_bit_ms,vec_phase2_f32_ms,graph_arm_ms,fusion_ms,rerank_ms,snapshot_wait_ms,total_tx_ms}`; optional `explanation.trace.graph_frontier.{seeds_considered,seeds_resolved,frontier_nonempty,graph_candidates_emitted,bound_reached}`; `explanation.per_hit[].{ref,arm,vector_rank,text_rank,graph_rank,fused_score,ce_score,blended}`; `explanation.{status,reason}` | Compact JSON lines |
| `grouping` | `grouping.{schema_version,policy_id,max_per_group,returned_rows,returned_groups,selection_pruned,source_domains_complete}`; `grouping.sources[].{source,eligible_observations,retained_candidates,resident_groups,domain_complete,stop_reason}`; `grouping.stages[].{stage,considered,retained,resident_groups,pruned}` | Compact `grouping: j` line (present only when `collapse` active; no private witness fields) |
| `fetch` | `items[].{ref,record.{kind,body,body_cut,artifact_revision_id?,source_id?,source_version_id?,source_revision_id?,evidence_text?,canonical_source_hash?,artifact_class?,source_lifecycle_state?,properties?,properties_cut?}}` or `items[].{ref,error}` | Framed UTF-8 body / error row |
| `expand` / `feedback` | `complete`, `bound`, `truncation_reason`, `next_cursor`, `frozen_context`, `targets[].{ref,kind,hop_count,terminal_edge_kind,body,body_cut,artifact_revision_id,graph_evidence_ref,terminal_edge_artifact_revision_id,terminal_edge_evidence_ref,properties,properties_cut}`; `status`, `reason` | Header + target rows / status |
| `actuate` / `put_latest_state` | `operation_id`, `request_sha256`, `outcome`, `affected_revision_ids[]`, `resulting_write_boundary`, `resulting_dependency_generation`, `pending_projection_write_cursors[]` | Compact actuation receipt |
| `Hint` / `Error` | `hints[].{action,reason,refs[],refs_omitted,mode,arm,cause,continuation,max_tokens,store}`; `error.{class,code,message,remedy,candidates[],detail,category,is_retryable,validation.{field,reason},argument,accepted[],refs_not_in_response[],refs_omitted,observed_write_boundary,busy.{reason,in_flight,queued,abandoned,stuck}}` | Fixed-template hint/error lines |

### Hints vocabulary (`ADR-0.8.29-agent-hints-sidecar`, `MR-072`)

Advisory only; never contains record content; at most one hint per reason in
table order (`cut_by_budget` and `more_results` mutually exclusive; `refs`
capped at `50` items `<= 128 B`, overflow counted in `refs_omitted`):

| `reason` | `action` | Fields | Tools | Trigger |
| --- | --- | --- | --- | --- |
| `degraded` | `none` | `arm`, `cause` | `search`, `expand` | First canonical degradation entry |
| `no_results` | `search` | `mode?` | `search` | Zero hits (`mode: "hybrid"` only if text search on usable-embedder store) |
| `snippet_cut` | `fetch` | `refs`, `refs_omitted?` | `search` | Kept hits with `snippet_cut: true` |
| `body_cut` | `fetch` | `refs`, `refs_omitted?`, `max_tokens` | `fetch`, `expand` | Items/targets with `body_cut: true` (`max_tokens >= 256`) |
| `cut_by_budget` | `search` | `continuation`, `max_tokens` | `search` | Hits dropped for budget and continuation exists |
| `more_results` | `search` | `continuation` | `search` | Hit `limit` (`< 100`) and continuation exists |
| `default_store_set` | `search` | `store` | `list_stores` | Session has a default store |

Closed enums: `action` (`fetch | search | none`), `mode` (`text | hybrid`),
`arm` (`vector | text | text_edge | graph_arm | graph`), `cause`
(`soft_fallback | dense_disabled | embedder_unavailable | embedder_overloaded | embedder_absent | embedder_timeout | query_seed_text_fallback | projection_legacy_unverified | projection_processing | projection_blocked | projection_deferred | projection_degraded`).

## 2. Read-only tools (`7` tools, always exposed)

1. **`list_stores(hints?)`:** Returns `default_store` and `stores[]`
   (`{name, open, readiness, default}` sorted by name; never exposes filesystem
   paths). `readiness`: `closed | opening | reopening | ready | draining | failed`.
2. **`use_store(store)`:** Sets session default without forcing open.
3. **`orient(store?, include_schema?, hints?)`:** Returns `projections` and
   `projection_status` keyed by `(entity_class, name)`, `embedding_readiness`,
   top-level `vector_coverage` (`stored_mapped_spans`, exact unreduced rational
   shares or `unavailable` with `cache_cold | state_changed`), live
   `read.catalog()`-backed `kinds` (`status: "available" | "partial"`, `exact`,
   `time_capped`, bounded `items[]` with `kind`, `name_complete`, `count`,
   `exact`) and `counts` (`status: "available" | "partial"`, `exact`, `nodes`,
   `edges`, `operational_state_entries`, `operational_mutation_entries`, plus
   per-table `*_exact` booleans), and `not_in_this_release: ["verdict"]`.
   Optional `include_schema: bool` defaults to `false` (`0 B` added when
   omitted/`false`; `null` rejected as `bad_argument`); when `true`, attaches
   `schema.{edge_kinds, property_keys}` from the same `read.catalog()` call
   (`edge_kinds` is D01-scoped and bounded at `200` items; `property_keys`
   exposes store-level declared registry keys with `entity_class`,
   `declared_filterable`, `declared_searchable`, matching `projections[]`).
4. **`search(...)`:** Args: `query` (required non-empty), `mode`
   (`text | hybrid`; defaults to operator `search_mode`, or `hybrid` when
   `query_vector` is supplied even if `use_default_embedder: false`), `kind`,
   `source_type`, `status`, `created_after`,
   `attributes` (`{k: v}`), optional closed bounded `property_predicates`
   (`F3` list; `null` invalid; rejected on continuation calls; see `F3` section
   below), `as_of`, `include_superseded`, `include_inactive`,
   `limit` (`1..=100`, default `10`), `max_tokens` (`>= 256`), `explain`,
   optional `include_timings: bool` (default `false`; `null`, pairing with
   `explain != true`, `mode: "text"`, or `continuation` fail closed with
   `invalid_request/bad_argument`; when `true` in hybrid `explain: true` mode,
   populates `explanation.trace.timings_ms` and is excluded from
   `CanonicalSearch` / `response_id` / `continuation` hashes), optional
   `include_properties: bool` (default `false`; `null` or passing on
   `continuation` fails closed with `invalid_request/bad_argument`; omitted from
   `CanonicalSearch` when `false` to preserve `hints_off_baseline.jsonl` hashes,
   and carried forward on standard & grouped continuations when `true`; see
   bounded `properties` section below), `highlights`,
   `continuation`, optional closed `collapse`
   (`{collapse_by: string, max_per_group?: int 1..=100 default 1}`; `null`,
   unknown fields, invalid names/quotas, and pairing with
   `include_superseded: true` or `include_inactive: true` fail with
   `invalid_request/bad_argument`), optional closed `query_vector`
   (`{profile?: string default "default", embedder_name: string, embedder_revision: string, dimension: u32, representation?: string default "uncentered_normalized_f32", values: number[]}`;
   `null`, unknown keys, pairing with `mode: "text"` or `continuation`,
   non-finite/`f64 -> f32` overflow values, zero or out-of-tolerance L2 norm
   outside `1.0 +/- 1e-4`, or unsupported cohort/dimension/representation fail
   with `invalid_request/bad_argument` without echoing raw vector/model data;
   `-0.0` canonicalizes to `+0.0` for identical `"fathomdb.query_vector.v1\0"`
   `vector_sha256` and deterministic handles; suppresses only adapter-synthesized
   `{arm: "vector", reason: "embedder_unavailable"}` while forwarding all
   engine-emitted `soft_fallback` and `degradations`), plus frozen-evidence
   `freeze: bool` and `frozen_context: string` (rejected on continuation calls).
   Returns `response_id` (`r<epoch>-<16hex>`), `results[]` (`ref` in `l:`/`h:`/`p:`,
   EP-17 snippet/anchor/cut/highlights, optional `scored_bytes`, optional
   `evidence_ref`), `completeness` (`complete | limit_reached | cut_by_budget | empty | empty_not_ready | partial`),
   `degradation`, optional `continuation` (`c<epoch>-<hash>`), optional
   `frozen_context`, `explanation`, optional `grouping` (present only when
   `collapse` was requested; explicit `null` for withheld vector/Hamming counts;
   never exposes private witness state), and `hints` (zero response-schema
   delta for `query_vector`). Unknown top-level args
   fail with `invalid_request/unknown_argument` (`argument`, sorted
   `accepted[]`). On grouped searches (`grouping.policy_id == "grouped_v1"`),
   `explanation.trace.dropped_edge_hits` counts only edge-FTS candidates
   delivered to the grouped collector and then rejected by a node-scoped
   attribute predicate (exact known-work `0` because grouped SQL applies
   eligibility before delivery; this is distinct from the ungrouped legacy
   counterfactual census and does not imply zero SQL-excluded edges exist).
5. **`fetch(refs, as_of?, include_superseded?, include_inactive?, include_properties?, max_tokens?, frozen_context?, evidence_refs?, graph_evidence_refs?)`:**
   Accepts `1..=50` `l:` refs (non-`l:` -> per-item `unsupported_ref`, missing ->
   `not_found`) and/or frozen `evidence_refs` / `graph_evidence_refs` resolved
   via `resolve_evidence_many` / `resolve_graph_evidence` returning exact UTF-8
   bytes, `artifact_revision_id`, provenance, opt-in bounded `properties` /
   `properties_cut` (populated from `NodeRecord.properties` for `refs` and
   `ResolvedEvidenceV1.properties` for `evidence_refs`; omitted on
   `graph_evidence_refs`), and typed `state_drift` / `erased` / `truncated` /
   `unavailable` outcomes. Because `fetch` trims only `body` to fit
   `max_tokens`, passing `include_properties: true` on a batch whose fixed
   envelope + properties overhead exceeds `max_tokens` fails closed with
   `invalid_request/bad_argument` (lower batch size or raise `max_tokens`).
6. **`expand(refs, direction?, max_depth?, limit?, edge_kinds?, target_kinds?, edge_predicates?, target_predicates?, as_of?, include_properties?, max_tokens?, frozen_context?, cursor?, include_evidence_refs?, hints?)`:**
   `1..=10` `l:` seeds, `direction` (`out | in | both`), `max_depth` (`0..=3`,
   default `1`), `limit` (`1..=50`, default `20`), `max_work_units = 10,000`
   (with `0.8.40` depth-1 streaming pushdown paginating cleanly past `10,001+`
   leaves without hitting the work-unit bound).
   Optional closed bounded `F3` `edge_predicates` and `target_predicates`
   (`null` invalid; top-level `property_predicates` remains rejected as
   `unknown_argument`), plus opt-in `include_properties: bool` (default `false`;
   `null` rejected). Returns `targets[]` (`ref`, `kind`, `hop_count`,
   `terminal_edge_kind`, `body`, `body_cut`, optional `graph_evidence_ref`,
   optional bounded `properties` / `properties_cut`),
   truthful `complete`, `bound`
   (`result_limit | work_limit | cte_cap | budget | null`; retires
   `"unspecified"`), optional `truncation_reason`
   (`result_limit | work_limit | cte_cap`), optional opaque `next_cursor`
   (`g<epoch>-<16hex>`, LRU-bounded at `256` per `(store, scope_key)`, never
   exposing raw `fdbgc1.` cursor bytes), optional `frozen_context`,
   `degradation`, and `hints`. If `max_tokens` drops targets
   (`kept < result.targets.len()`), `complete` is `false`, `bound` is
   `"budget"`, and `next_cursor` is omitted (never advancing past dropped
   targets). Supplying `cursor` pins `validity_instant`, requires matching
   `frozen_context` and matching canonical `edge_predicates` /
   `target_predicates` digests (mismatches fail closed with `bad_argument`
   before store acquisition), forbids `as_of`, and fails closed with
   `conflict/state_drift` on mid-pagination snapshot drift or
   `not_found/not_found` on unknown, evicted, or cross-scope handles.
7. **`feedback(response_id, used, unused?)`:** Records agent relevance labels
   for cached hybrid responses (`recorded` or `not_recorded` with reason
   `response_expired | store_reopened | telemetry_disabled | text_mode`).
   Under `SC-11` (`ADR-0.8.38 #108` §4), `telemetry_dir` is forbidden on
   read-only stores, so `feedback` on read-only stores remains exposed and
   returns `status: "not_recorded"`, `reason: "telemetry_disabled"` without
   writing to SQLite; write-enabled stores with `telemetry_dir` record labels
   normally. Foreign refs fail with `refs_not_in_response` (first `50` occurrences
   `<= 128 B` + `refs_omitted`); cross-store -> `wrong_store`; ambiguous
   multi-cursor refs fail atomically (`bad_argument`, zero labels). Takes an
   admission permit without queueing (`busy/admission`, `deadline`).

## 3. Opt-in governed write tools (`allow_writes: true` profiles only)

Exposed in `tools/list` (`9` tools total) only when at least one store enables
`allow_writes: true` with a writable `scope`; direct invocation against
read-only profiles/stores fails with `invalid_request/writes_disabled` and zero
mutation:

1. **`actuate(store?, operation_id, expected_write_boundary?, decision_policy_id?, operations, hints?)`:**
   Strict-only bounded `ActuationBatchV1` (`1..=128` operations per batch,
   matching the engine `actuate` contract) supporting `PutCanonicalNode`,
   `PutDerivedNode`, `PutDerivedEdge`, `RegisterSourceDependency`,
   `TransitionLifecycle`, `PutLatestState`, and `ActivateStagedSource`
   (`op: "activate_staged_source"`, `0.8.40`, `ADR-0.8.40 #118`: strict allowed
   keys `staged_logical_id`, `expected_staged_revision_id`, paired optional
   `supersede_logical_id` / `expected_superseded_revision_id`, optional `reason`,
   optional strict boolean `require_embedded` defaulting to `true` and rejecting
   JSON `null`; `LifecycleRefused` at `/operations/{i}/requireEmbedded` emits an
   actionable drain-first remedy explaining that staged chunks must finish
   embedding or set `require_embedded: false`). Optional `decision_policy_id`
   attaches a caller policy identifier to the actuation receipt. Enforces
   `allowed_*` metadata, per-canonical-path write serialization
   (`AC32-MCP-SAFETY-01`), idempotent `(store, scope, operation_id)` replay
   (`AC32-MCP-SAFETY-02`), atomic CAS `expected_write_boundary`
   (`AC32-MCP-SAFETY-03`), scope isolation (`AC32-MCP-SAFETY-04`), and atomic
   rollback (`AC32-MCP-SAFETY-05`).
2. **`put_latest_state(store?, operation_id, collection, record_key, payload_json, expected_write_boundary?, decision_policy_id?, hints?)`:**
   Ergonomic `latest_state` checkpoint tool delegating atomically to
   `ActuationBatchV1` (`PutLatestState`) under identical safety, optional
   `decision_policy_id`, and `allowed_collections` guarantees.

Change feeds (`EP-16`) remain deferred. Recovery, erasure, migration, bulk
non-strict writes, and raw SQL remain permanently forbidden
(`AC32-MCP-SAFETY-09`).

## CE controls (0.8.37 intentional unsupported path)

MCP `search` recognizes `ce_observations` and closed `ce_windows` containing
`max_windows` / `max_total_pairs`. Explicit true observations or any window
request fails with `invalid_request/bad_argument`, directing clients to the
SDK ordinary/frozen/evidence CE routes. MCP has no caller CE depth/pool
admission contract. Omitted/false observations preserve default behavior;
no option is silently ignored and no CE receipt is fabricated. Unknown nested
window keys and null boolean observations are invalid.

## Exact-source helper boundary (0.8.37 candidate)

The SDK-only `pack_evidence` / `packEvidence` and CE-source mapper have no MCP
tool or implicit fetch mode. Existing fetch output omits `SourceLocator` and
may shorten both canonical body and evidence text to its envelope, so it cannot
serve as exact helper input. SDK callers resolve evidence under the desired
frozen authority and package locally. MCP refusal/continuation contracts remain
unchanged.

## `F3` bounded property predicates (0.8.39, `seq-457` / Slice 64)

Per [`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md)
§4.4 (amended `seq-457`), `search` (`property_predicates`) and `expand`
(`edge_predicates`, `target_predicates`) accept closed bounded `F3` predicate
arrays matching `fathomdb-engine/src/graph_expand/codec.rs` (`additionalProperties: false`
on every variant; `null` invalid; `[]` normalized as a no-op omitted from
`CanonicalSearch` serialization to preserve `hints_off_baseline.jsonl`):

- **Compare leaf:** `{"key": string, "op": "eq"|"ne"|"lt"|"lte"|"gt"|"gte", "value": string|int|float|bool}` (`Bool` rejects `lt/lte/gt/gte`; `u64 > i64::MAX` and non-finite floats fail closed; note that JSON integers `< i64::MIN` are parsed as `f64` by `serde_json` prior to predicate validation).
- **Membership leaf:** `{"key": string, "op": "in", "values": scalar[]}` (`1..=64` raw items checked before dedup; homogeneous variant tags keeping `Int` distinct from `Float`).
- **Boolean group:** `{"op": "and"|"or", "predicates": predicate[]}` (`1..=8` raw branches checked before dedup; nesting depth `<= 2` with top-level implicit AND at depth `0`).
- **Global bounds & canonicalization:** `<= 64` total leaf terms, `<= 512` raw bind values, non-empty keys `<= 65,536 B` without NUL or `\x1e`, string values without NUL or `\x1e`, `-0.0` canonicalized to `+0.0`, canonical `v2` sibling/value sorting and deduplication for deterministic `response_id`/`continuation`/cursor SHA-256 digests, and zero caller-data echo in error messages. Under `collapse`, engine `16,384 B` SQL/params and `49,152 B` preflight bounds and MCP `1 MiB` / `16 MiB` grouped continuation envelopes remain fail-closed without mutating session handles or evicting `frozen_context`.

## Opt-in bounded `properties` readback (`0.8.40`, `ADR-0.8.40 #118` §3.3)

`search`, `fetch`, and `expand` accept `include_properties: bool` (default
`false`, zero extra output bytes when omitted/`false`; JSON `null` rejected as
`invalid_request/bad_argument`). When `true`, records carrying inline properties
emit deterministic sorted-key `properties` and optional `properties_cut: true`
(never `false`) subject to strict per-record MCP bounds:

- **`MAX_MCP_PROPERTY_STRING_BYTES = 512`:** UTF-8 char-boundary truncation per
  string property value (sets `properties_cut: true`).
- **`MAX_MCP_PROPERTIES_BYTES = 4_096` & `MAX_MCP_PROPERTIES_KEYS = 32`:**
  Measured on actual serialized JSON bytes (accounting for JSON escaping of
  control bytes). If the very first key alone exceeds `4,096 B`, returns
  `properties` omitted with `properties_cut: true` so truncation is reported
  truthfully without exceeding the ceiling.
- **Accounting, rendering & `D01` nondisclosure:** Included in `max_tokens`
  measurement across `search`, grouped search, `fetch`, and `expand`; rendered
  deterministically (`props={...}` / `props_cut`) across all 4 compact text
  renderers (`render_search`, `render_fetch`, `render_expand`, grouped
  `write_search_text_view`); charged in grouped DOM (`1 + 2 * len + cut`) and
  retained-page memory ledgers (`16 MiB` cap); populated strictly from
  scope-filtered visible records (`D01` nondisclosure preserved).
