# Memex → FathomDB Consumer Test Plan

**Audience:** FathomDB Engine, SDK, CLI, and Release Qualification Team  
**Authoring Basis:** Codebase & architecture audit of Memex `0.6.5` (pinned `fathomdb[cli]==0.8.36`, Schema `41`, `APP_LAYOUT_VERSION=2`, `MMS_LAYOUT_VERSION=3`, Item Layout `2`), historical Memex→FathomDB qualification findings (`0.8.26`–`0.8.36`), and ratified Memex `0.6.6`–`0.6.7+` plans (`ADR-0.6.6-01`, `ADR-0.6.6-02`, `dev/plans/plan-0.6.6.md`).  
**Date:** 2026-12-20

---

## 1. Executive Summary & Purpose

Memex is a local-first personal AI partner that uses **one embedded FathomDB `Engine`** as its **sole persistent store**—there is no side SQLite database, no external vector DB, and no separate graph store. Every personal fact, saved web page, email, meeting transcript, derived chunk, entity link, commitment, reminder, and conversation turn is written canonically into FathomDB and queried across **FTS, dense vector, cross-encoder (CE) reranking, 1-hop/2-hop graph traversal, typed property filters, and keyed operational reads**.

Because Memex treats FathomDB as its single source of truth for **grounding, privacy isolation, and physical erasure**, silent failures are unacceptable:

- A stale or mis-filtered hit leaks untrusted or cross-compartment content into an LLM turn.
- A broken `utf8_bytes` evidence span or mismatched SHA-256 invalidates verbatim citations.
- A silently dropped vector/CE/graph arm or uncalibrated score causes false abstention or hallucinatory recall.
- An incomplete `erase_source` / `erase_sources` call violates the owner's right to forget—or, worse, permanently bricks future writes and erasures.

This test plan specifies **what FathomDB must verify before shipping a release to Memex**, split into:

- **The 95% Core Workload (§3):** High-frequency daily writes (`Engine.actuate` + `Engine.write`) and multi-modal reads (`freeze_read_context`, `search_with_evidence`, `resolve_evidence_many`, `graph.neighbors`/`graph.expand`, `resolve_graph_evidence`, `canonical_page`, `get_many`, `operational_state`, `fathomdb.rerank`) under concurrent read/write contention.
- **The 5% "Different" Workload (§4):** Lifecycle corrections and refresh-in-place, physical erasure cascades and 1,000-source batch retirements, bi-temporal/historical views and expiry sweeps, GPU/CUDA fault recovery and model release, offline CLI integrity/migration/recovery, and crash durability.
- **Historical Regression Watchlist (§5):** Every concrete bug, contract mismatch, and scaling cliff Memex actually hit across FathomDB `0.8.26`–`0.8.36`, mapped directly to test IDs.
- **Upcoming `0.6.6 → 0.6.7+` Workloads (§6):** Forward-looking coverage for Memory Compartments, Cross-Corpus Synthesis (including FathomDB `0.8.37` `CollapseOptions`, `ce_windows`, and `pack_evidence`), Multi-Client Hub snapshot/fence concurrency, and multi-source consolidation.

> [!IMPORTANT]
> **Testing Philosophy Alignment:** Consistent with FathomDB's quality roadmap (`dev/notes/fathomdb-quality-testing-roadmap.md`), all tests in this plan target **real databases** (never mocked storage), bind to **public Python SDK + CLI contracts**, assert **exact post-state & reopen invariants** (not just `exit 0` or `PRAGMA integrity_check`), and pair correctness with **realistic single-user scale envelopes**.

---

## 2. How Memex Uses FathomDB

### 2.1 Runtime & Two-Plane Architecture

Memex runs one long-lived local daemon (`memex service`) where `ProductRuntime` (`src/memex/product_runtime.py`) is the **sole `Engine.open` / `Engine.close` owner**. Two logical storage planes share one `memory.db` handle:

```mermaid
flowchart TD
    Daemon["Memex Daemon (CLI / TUI / HTTP / MCP / Telegram / Remote Clients)"] --> Runtime["ProductRuntime (Sole Engine.open Owner + SharedWriteGate)"]
    Runtime --> MMS["Plane 1: MMS & Saved Items (Layout v3 / Item Layout 2)"]
    Runtime --> App["Plane 2: Application State (13 Typed Ports, Layout v2)"]

    MMS -->|"Engine.actuate (<=128 ops), plain-text bodies + typed properties"| Engine["Single Embedded FathomDB Engine (memory.db, Schema 41)"]
    MMS -->|"search_with_evidence + resolve_evidence_many + graph.expand"| Engine
    MMS -->|"erase_source / erase_sources (autonomous policy)"| Engine

    App -->|"Engine.write (JSON nodes, edges, 4 latest_state op_store collections)"| Engine
    App -->|"get / get_many / canonical_page / list / search(explain=True)"| Engine
    App -->|"transition('deleted') + purge() / erase_source"| Engine

    CLI["Offline Operator (fathomdb CLI 0.8.36)"] -.->|"doctor data-plane-integrity / check-integrity / migrate / recover"| Engine
```

### 2.2 Exact Data Shapes & Modality Enrollment

| Storage Plane | Write API | Body Encoding | Metadata Storage | Indexed Modalities | Erasure Mechanism |
| --- | --- | --- | --- | --- | --- |
| **MMS Persistent & Transient Memories** (`adopted_memory`, `transient_memory`) | `Engine.actuate` (`put_canonical_node`, `put_derived_node`, `register_source_dependency`) | **Plain text** (Envelope v2 — zero JSON wrapper in scored text) | Inline typed `properties` (`mms_envelope=2`, `mms_state`, `mms_basis`, `mms_granularity`, `mms_fact_group`, `mms_event_ts_*`, `mms_session_id`, etc.) + native `valid_from`/`valid_until` | **FTS + Dense Vector** (`mms_memory_vectors` via `vector_kinds`) + **CE Rerank** + **Graph** + **Filterable Property Projections** | `erase_source(source_id)` + orphan `mms_entity` GC |
| **MMS Saved Items & Derived Chunks** (`sr-*`, `dl-*`, `k-*`, `it-*`) | `Engine.actuate` (chunks in batches of `<=60` = `<=120` ops) | `sr-*`: raw text `<=2 MiB`; `dl-*`: `{title}\n\n{text}`; `k-*`: `{header}\n{chunk <=400 bge tokens}` with `utf8_bytes` locator; `it-*`: `{"schema_version":1}` card | **12 filterable projections** (`mms_item`, `mms_part`, `mms_item_kind`, `mms_when`, `mms_event_at`, `mms_source_at`, `mms_saved_at`, `mms_sender`, `mms_msg_id`, `mms_from_item`, `mms_url_key`, `mms_layout`) | `dl-*` & `k-*`: **FTS + Vector + CE + Property Filter**; `it-*`: **Property-filtered `canonical_page` only** (zero body read) | Single `erase_source(item_id)` cascades `sr-*`, `dl-*`, all `k-*`, and `it-*`; `refresh_source` retires old chunks via dependency closure |
| **MMS Semantic Graph** (`mms_entity`, `mms_mentions`, `mms_related`, `mms_supports`, `mms_refutes`) | `Engine.actuate` (`put_canonical_node`, `put_derived_edge`, `register_source_dependency`) | `mms_entity`: display name; **all edges are body-less (`body=None`)** | Entity: `mms_entity_type`, `mms_entity_role` (`speaker`/`entity`), `mms_normalized`; Edge: `mms_basis`, `mms_relation`, `t_valid`/`t_invalid` | **Graph traversal only** (`mms_entity` explicitly excluded from `vector_kinds`; edges indexed by 2 filterable edge projections `mms_basis`, `mms_relation`) | Cascade via source erase + orphan `entsrc-*` `erase_source` after `graph.neighbors(..., "incoming") == []` |
| **MMS Candidates, Quarantine & Index Ledgers** (`memory_candidate`, `MemexSourceIndex`, `MemexTransientIndex`, `MemexFetchQuarantine`, etc.) | `Engine.actuate` (`Engine.write` for `MemexEraseOperation` / `MemexErasedOperation` / `MemexChunkRetirement`) | JSON | None (index payloads in JSON) | **Keyed / Paged reads only** (`get`, `get_many`, `canonical_page`); **never vector-enrolled, never returned by memory search** | `erase_source` / provisional marker compensation |
| **Application State — 13 Ports** (`ConversationTurn`, `WMCommitment`, `WMEntity`, `Meeting*`, `SchedulerTask`, `Notification`, `WMEvent` NER journal, `AppHumanModel`, etc.) | `Engine.write` (`node`, `edge`, `op_store`) | JSON | Nested JSON attributes (`core:*` projections on `goal`/`task`/`commitment`) + edge `t_invalid` | Keyed (`get`/`get_many`), `canonical_page`, `list`, `ConversationTurn` FTS (`search`), `WMCommitment` native provenance (`search(explain=True)`), `graph.expand`/`neighbors`, 4 `latest_state` operational collections | `erase_source` (per-session, per-commitment, per-person NER, per-meeting, purge-root families) + `transition("deleted") + purge()` for single-record retirement |

### 2.3 Real-World Scale, Concurrency & Platform Envelope

Derived from Memex's production owner-store qualification (`dev/fathomdb/0.8.36-release-qualification.md`, `0.8.32-long-doc-chunking-evidence.md`, `0.8.31-search-and-guard-view-scaling.md`):

- **Store size:** `500–710 MiB` today for active single-owner stores (~835 saved items, ~5,000+ derived chunks, ~1.67M–3.46M data-plane integrity units), growing toward **10,000–100,000 canonical rows** and **2+ GiB** over multi-year personal use.
- **Document lengths:** Short facts (`50–300 B`), conversation turns (`100 B–4 KiB`), emails (`1–50 KiB`), web pages & 60–90 min meeting transcripts (`50 KiB–2 MiB`, chunked into `10–300+` derived chunks per item).
- **Concurrency:** `1` writer serialized in Memex (`SharedWriteGate`) + `1–8` concurrent **ungated** reader threads (`concurrent_frozen_query` / `concurrent_bounded_read`) executing simultaneously alongside background ingestion (Gmail poll, link fetch, NER extraction, scheduled tasks).
- **Engine configuration:** `admin.configure_runtime(sqlite_mode="performance")`, `physical_erasure_policy="autonomous"`, `sync_mode="normal"` (default) or `"full"` (`MEMEX_SYNC_MODE=full`), `use_default_embedder=True` (with fail-open fallback to `False`).
- **Supported platforms:**
  1. **Linux `x86_64`** — CPU-only (`bge-small-en-v1.5` CPU, no CE on generic wheel unless CE-compiled) AND **CUDA** (RTX 3090, CUDA embed + CUDA CE, `pool_n=40`, `rerank_depth=20`).
  2. **NVIDIA Jetson Orin (`aarch64` / L4T)** — `0.8.36+tegra` (CUDA embed + CUDA CE + 3 GiB private Tegra pool, early `cuInit`).
- **Observed healthy baseline latencies (RTX 3090, 576 MiB populated store, `0.8.36`):** Warm retrieval without CE `p50=174 ms / p95=373 ms`; with CE `p50=187 ms / p95=422 ms`; 5,011-source batch erase in `25.4–28.3 s`.

---

## 3. The 95% Core Workload Test Suite (Main Daily Save / Query / Retrieve)

These tests cover the operations Memex executes on virtually every user turn, save, email/transcript ingest, and dossier/briefing render. **Any failure here directly breaks daily personal-agent operation.**

### 3.1 Core Write Paths (`MTP-W1` – `MTP-W5`)

#### `MTP-W1` — Governed Memory Actuation, Idempotent Replay & Source Dependency Integrity

*Memex path:* `memory_runtime.py` (`_apply_mutation_locked`), `memory_mutation.py` (`put_canonical_node`, `put_derived_node`, `register_source_dependency`).

- **`MTP-W1.1` Atomic capture→propose→adopt actuation:** Execute `Engine.actuate` with `put_canonical_node` (`memory_source`) + `put_derived_node` (`adopted_memory`, plain-text body, Envelope v2 inline `properties`) + `register_source_dependency` (`whole_body` locator, SHA-256) in one batch. Assert all records visible on reopen, `dependency_for_derived` and `trace_dependency("to_source" | "to_dependents")` succeed, and `read_dependency_closure` matches.
- **`MTP-W1.2` Exact deterministic replay & conflict refusal:** Re-submit the byte-identical `operation_id` + payload → must return identical receipt with zero duplicate rows. Re-submit the same `operation_id` with any altered body, property, or locator → must raise `ActuationError(reason="operation_id_conflict")` and leave prior state untouched.
- **`MTP-W1.3` Selective vector enrollment (`vector_kinds`):** Declare `ProjectionSpec(name="mms_memory_vectors", roles={"searchable"}, fts=False, vector=True, entity_class="node", vector_kinds=[adopted_kind, transient_kind])`. Write `memory_source`, `memory_candidate`, `adopted_memory`, `mms_entity`, `MemexItem`, and application-plane `ConversationTurn`/`WMEntity` nodes. Drain and assert `read.embedding_readiness` and `read.projection_status` enroll **only** `adopted_memory` and `transient_memory` (zero embeddings created for sources, candidates, entities, cards, or app-plane nodes).
- **`MTP-W1.4` Outside-`body` typed properties do not pollute FTS or vectors:** Write `adopted_memory` with plain-text body `"Alice prefers dark roast coffee"` and rich inline `properties` containing sentinel tokens (e.g. `mms_url="https://sentinel-token-xyz.example"`, `mms_sender="sentinel@example.com"`, `mms_state="adopted"`). Assert FTS and vector queries for `"sentinel-token-xyz"` return **0 hits**, while `SearchFilter(property_predicates=[PropertyPredicate("mms_sender", "eq", "sentinel@example.com")])` matches accurately.

#### `MTP-W2` — Saved-Item Layout 2 & Multi-Batch Long-Document Chunking

*Memex path:* `saved_items.py`, `chunking.py`, `_admission/repo_items.py`, `item_chunks.py`.

- **`MTP-W2.1` Single-source item bundle + 60-chunk actuation batches:** Admit a `1.8 MiB` canonical `memory_source` (`sr-*`) + derived searchable item (`dl-*`, `mms_part="item"`) + `MemexItem` property-only card (`it-*`) + `180` derived chunks (`k-*`, `mms_part="chunk"`) written across 3 actuations of `60` chunks (`120` ops each, testing right up to the `128`-op actuation ceiling) under the **same `source_id`**. Each chunk carries a strict sub-span `utf8_bytes(start_inclusive, end_exclusive)` locator and whole-body SHA-256.
- **`MTP-W2.2` Partial-span dependency & evidence verification:** Verify `trace_dependency` (both directions), `dependency_for_derived`, and `resolve_evidence_many` succeed on every `utf8_bytes` chunk—including multi-byte UTF-8 characters (CJK, emoji, smart quotes) at span boundaries—and that slicing `canonical_source_body.encode("utf-8")[start:end]` equals the chunk's expected source slice.
- **`MTP-W2.3` 2 MiB ceiling & oversize guard:** Verify canonical sources right at `2 MiB` (`2,097,152 B`) + full 20-key `properties` dict actuate cleanly, index cleanly, and later **erase cleanly** (no admission-envelope mismatch between write cap and physical-erasure `largest_row` cap).
- **`MTP-W2.4` 12 filterable item projections exact-match & range indexing:** Populate all 12 item projections (`mms_item`, `mms_part`, `mms_item_kind`, `mms_when`, `mms_event_at`, `mms_source_at`, `mms_saved_at`, `mms_sender`, `mms_msg_id`, `mms_from_item`, `mms_url_key`, `mms_layout`) across mixed emails, web pages, YouTube transcripts, and notes; verify `eq`, `ne`, `gte`, `lt` predicates on integer timestamps and strings return exact subsets without full-body deserialization.

#### `MTP-W3` — Semantic Graph Authoring (Per-Entity Buckets & Body-less Typed Edges)

*Memex path:* `memory_mutation.py`, `memory_runtime.py` (`ADR-0.6.2-07`, `-08`, `-15`).

- **`MTP-W3.1` Same-actuation endpoint + body-less edge integrity:** Write `adopted_memory` + `mms_entity` (in its own `entsrc-*` bucket) + `put_derived_edge` (`mms_mentions`, `body=None`, `properties={"mms_basis": "inferred", "mms_relation": "mentions", "mms_edge_version": 1}`) + `register_source_dependency` in one actuation. Assert strict endpoint integrity succeeds and `mms_basis`/`mms_relation` edge projections are queryable immediately after commit.
- **`MTP-W3.2` Strict dangling-endpoint refusal:** Attempt `Engine.write` or `Engine.actuate` with an edge whose `from` or `to` logical ID does not exist (or was deleted/purged). Assert fail-closed refusal (and `dangling_edge_endpoints == 0` invariant).
- **`MTP-W3.3` Mixed `mms_basis` edges (`user_stated` vs `inferred`) + bi-temporal fields:** Write `mms_related`, `mms_supports`, and `mms_refutes` edges with `t_valid` set and both `user_stated` and `inferred` `mms_basis` properties. Verify edge projection filtering separates `user_stated` from `inferred` cleanly.

#### `MTP-W4` — Transient Memory Admission with Native Validity Windows

*Memex path:* `memory_admission.py` (`capture_transient`), `memory_runtime.py`.

- **`MTP-W4.1` Half-open `[valid_from, valid_until)` window semantics:** Actuate a derived node with `mms_state="transient"`, `mms_tier="transient"`, `valid_from = T0`, `valid_until = T0 + 60`. Assert:
  - Visible at `valid_as_of = T0` (inclusive lower bound).
  - Visible at `valid_as_of = T0 + 59`.
  - **Hidden** at `valid_as_of = T0 + 60` (exclusive upper bound) on default/live `search_with_evidence` and `read.get`.
  - Still addressable via `_GUARD_VIEW = ReadView(include_superseded=True, include_inactive=True, include_out_of_window=True)` during the grace window.

#### `MTP-W5` — High-Frequency Application-Plane Writes (`Engine.write`)

*Memex path:* `application_state/{conversation,goal_plan,meeting,entity_directory,audit,reminder,schedule,profile_settings,intake}.py`.

- **`MTP-W5.1` Mixed-item atomic `Engine.write` batches:** Write atomic batches combining `{"node": ...}`, `{"edge": ...}`, and `{"op_store": ...}` across different `source_id`s (e.g. reminder creation writing `ReminderRequestIndex`, `SchedulerTask`, `WMEntity`, and `for_goal` edge in one batch). Assert `len(row_cursors) == len(batch)`, all-or-nothing atomicity on validation error, and zero cross-source bleed on later `erase_source`.
- **`MTP-W5.2` `latest_state` operational collections & tombstone semantics:** Upsert, point-read (`read.operational_state`), and paginate (`read.operational_state_page`, `page_size=250`) across the 4 registered `latest_state` collections (`user_settings`, `tool_usage_stats`, `auto_ingest_sources`, `connector_health`); verify `read.operational_collections()` reports exact kinds and never conflates them with canonical nodes.
- **`MTP-W5.3` Single-target edge invalidation via `t_invalid` (`CR3-04`):** Rewrite an existing `child_of`, `blocked_by`, or `FOR_GOAL` edge with the same `logical_id` and `t_invalid = now` while both endpoint nodes remain active. Assert native `graph.expand` / `graph.neighbors` under default `ReadView()` skips the invalidated edge immediately.

---

### 3.2 Core Multi-Modal Read & Retrieval Paths (`MTP-R1` – `MTP-R7`)

#### `MTP-R1` — Hybrid Retrieval (FTS + Dense Vector + Native RRF + CE Rerank) & Evidence Binding

*Memex path:* `memory_runtime.py` (`_retrieve_compiled`), `memory_retrieval.py`.

- **`MTP-R1.1` End-to-end frozen hybrid+CE search + batch evidence resolution:** On a populated store containing persistent facts, delegated items, multi-chunk docs, transient notes, candidates, and app-plane records:
  1. Call `freeze_read_context(ReadContextV1(eligibility=SearchFilter(kind=adopted_kind, property_predicates=[PropertyPredicate("mms_state", "ne", "transient")])))`.
  2. Call `search_with_evidence(EvidenceSearchRequestV1(query=..., context=frozen, include_explanation=True, limit=..., rerank_depth=20, pool_n=40))`.
  3. Resolve all hits via `resolve_evidence_many` in chunks of `<=50`.
  - **Assertions:**
    - Every hit has `kind == adopted_kind` and `mms_state != "transient"` (eligibility strictly enforced **before** ranking & truncation).
    - Zero candidates, sources, entities, or app-plane rows ever appear.
    - Every `evidence_ref` resolves with `status == "resolved"`, matching `canonical_source_hash`, exact `utf8_bytes` / `whole_body` locator slice, and matching `properties`.
    - Both lexical-only queries (exact IDs, rare names) and semantic-paraphrase queries (zero lexical overlap) retrieve the gold record in top-K.
    - Passing `rerank_depth=20, pool_n=40` actually invokes CE reranking when `OpenReport.rerank_available=True` (and `pool_n=0` skips CE).
- **`MTP-R1.2` Record-version identity preservation (no body-text dedup):** Store two distinct `adopted_memory` records with **byte-identical bodies** under different `logical_id`s / `source_id`s. Assert `search_with_evidence` returns **both** distinct record versions with separate `evidence_ref`s and provenance.
- **`MTP-R1.3` Long-document chunk recall & over-fetch (`limit <= 100`):** Insert a `1.5 MiB` transcript (~200 chunks) where the target fact appears only at byte offset `1.2 MiB` (well past the 512-token embedder/CE truncation boundary of the parent `dl-*` node). Query for that fact with `limit=30`, `pool_n=40`, `rerank_depth=20`. Assert the exact chunk `k-*` ranks in top-5 and resolves its exact `utf8_bytes` span back to the `1.5 MiB` `sr-*` body.
- **`MTP-R1.4` Dual-signal score fidelity (abstention & confidence):** Verify `SearchHit` / explanation reliably exposes per-arm ranks (`text`, `vector`, `graph_arm`), raw cosine similarity, and CE score on both high-relevance queries and zero-relevance distractor queries so Memex's dual-floor abstention (`cosine >= 0.65`, `ce >= 0.50`) cleanly separates answerable vs. unanswerable queries.

#### `MTP-R2` — Multi-Modal Graph Retrieval (Path A 1-Hop Arm & Path B 2-Hop Entity Bridge)

*Memex path:* `memory_runtime.py` (`_retrieve_compiled`, `_expand_entity_bridge`).

- **`MTP-R2.1` Path A (`use_graph_arm=True`, `graph_seed="fused_top_k"`):** With body-less `mms_related` / `mms_supports` / `mms_refutes` edges linking Seed Memory A (high vector/FTS match) to Target Memory B (zero direct lexical/vector overlap with query), execute `search_with_evidence(..., use_graph_arm=True, graph_seed="fused_top_k", graph_seed_k=5, graph_edge_kinds=(K_REL, K_SUP, K_REF), graph_edge_predicates=(PropertyPredicate("mms_basis", "eq", "user_stated"),))`.
  - **Assertions:**
    - Target B is retrieved via `branch == representative_arm == "graph_arm"` with `graph_hop_depth == 1` and `seed_source == "fused_top_k"`.
    - An `inferred`-basis edge is **excluded** when `graph_edge_predicates` requires `mms_basis == "user_stated"`.
    - An application-plane edge (e.g., `for_goal`, `MEETING_ENTITY_LINK`) is **never** traversed.
    - `ResolvedEvidenceV1.source_id` accurately reflects Target B's source (distinct from edge `source_id`, verifying the `0.8.31` distinction).
- **`MTP-R2.2` Path B (2-hop `adopted_memory -> mms_entity -> adopted_memory` bridge):**
  1. Freeze `fctx_ranked` (with `SearchFilter`) and `fctx_graph = ReadContextV1()` **back-to-back**; assert `fctx_ranked.effective_valid_at == fctx_graph.effective_valid_at` in quiescent state.
  2. Call `graph.neighbors(seed_id, 1, "outgoing")` to collect `mms_entity` nodes, then `graph.neighbors(ent_id, 1, "incoming")` to compute hub degree (skipping high-degree hubs `>25` and `mms_entity_role == "speaker"`).
  3. Call `graph.expand` with `GraphExplicitSeedV1` (up to 25 seeds), `FrozenGraphReadContextV1(context=fctx_graph)`, `direction="incoming"|"both"`, `edge_kinds`, `target_kinds=(adopted_kind,)`, `target_predicates=(PropertyPredicate("mms_state", "eq", "adopted"),)`, `max_depth=1`, `result_limit=15`, `max_work_units="500"`, `include_explanation=True`, `include_evidence=True`.
  4. Resolve **both** `target_evidence_ref` and `terminal_edge_evidence_ref` via `resolve_graph_evidence`.
  5. Rescore candidates with standalone `fathomdb.rerank(query, passages, rerank_depth=...)`.
  - **Assertions:** Zero ineligible targets (e.g., `transient`, `candidate`, `deleted`, or foreign-scope nodes) returned; `graph_expansion_bound_exceeded` degrades cleanly without corrupting ranked hits; `target_evidence_ref` and `terminal_edge_evidence_ref` both resolve cleanly under `fctx_graph`.
- **`MTP-R2.3` Strict `property_predicates` on `ReadContextV1.eligibility` + evidence compatibility:** Verify that combining `SearchFilter(kind=adopted_kind, property_predicates=[PropertyPredicate("mms_state", "ne", "transient"), PropertyPredicate("mms_when", "gte", T1), PropertyPredicate("mms_when", "lt", T2)])` inside `ReadContextV1.eligibility` works cleanly with `search_with_evidence` + `resolve_evidence_many` (and never regresses to `0.8.31` `fathomdb#269` `EvidenceError(evidence_unavailable)`).

#### `MTP-R3` — Date-Windowed Queries, Card Pagination & Pushed-Down Property Filters

*Memex path:* `memory_runtime.py` (`_retrieve_date_range`, `ListingZone.page`), `item_views.py`.

- **`MTP-R3.1` Date-range search pushdown (`mms_when`, `mms_source_at`):** Populate 500 saved items across 12 months. Execute `search_with_evidence` with `PropertyPredicate("mms_when", "gte", start_ts)` and `PropertyPredicate("mms_when", "lt", end_ts)`. Assert half-open `[start_ts, end_ts)` accuracy (exact boundary timestamps included at `start_ts`, excluded at `end_ts`), zero post-filter truncation loss.
- **`MTP-R3.2` `MemexItem` card pagination (`canonical_page`) with date predicates:** Freeze `ReadContextV1(eligibility=SearchFilter(kind=item_card_kind, property_predicates=[...]))`, iterate `read.canonical_page` across multiple pages (`page_size=50..128`) using continuation cursors. Assert complete, deterministic, duplicate-free traversal and verify continuation token binding to original `page_size` (raising `PageError` rather than silently corrupting if mismatched).
- **`MTP-R3.3` Reconstructable `FrozenReadContextV1` continuation across pages:** Verify Memex's exact pagination pattern: reconstructing `FrozenReadContextV1(frozen_valid_at, replace(ctx, view=ReadView(valid_as_of=frozen_valid_at)), frozen_token)` succeeds when no drift occurred and raises typed `FrozenReadError(reason="state_drifted")` when a write invalidated the snapshot.

#### `MTP-R4` — Concurrent Off-Gate Readers vs. Active Writers (Additive Stability & Drift Contract)

*Memex path:* `mutation_coordinator.py` (`concurrent_frozen_query`), `memory_runtime.py` (`_retrieve_compiled`, `ListingZone.page`).

- **`MTP-R4.1` 8 concurrent reader threads + continuous app-plane & MMS writer thread:** Run 8 Python threads executing `freeze_read_context` → `search_with_evidence` → `resolve_evidence_many` and `canonical_page` concurrently while a writer thread commits `ConversationTurn` writes (`Engine.write`) and new `adopted_memory` actuations (`Engine.actuate`).
  - **Assertions:**
    - Python GIL is released during Rust/SQLite/embedder/CE work (true parallel progress, no deadlocks, no SQLite `BUSY` crashes).
    - **Additive stability (`ADR-0.8.32 #103`):** Unrelated application-plane writes (`ConversationTurn`, `op_store`) and additive MMS inserts do **not** cause high-rate spurious `FrozenReadError` / `EvidenceError(evidence_unavailable)` invalidations on open frozen contexts (regression guard against `0.8.31` `fathomdb#267`'s 21% failure rate!).
    - When a destructive write (`correct`, `invalidate`, `erase_source`) *does* occur mid-read, FathomDB fails closed with typed `FrozenReadError` or `EvidenceError(reason="evidence_unavailable")`—never silently mixing pre-erase and post-erase revisions in one snapshot.
- **`MTP-R4.2` Concurrent write between `freeze_read_context` and first `canonical_page`:** Reproduce the `0.8.36` Gmail acceptance race: freeze a `MemexItem` context, immediately commit an `Engine.write` or `Engine.actuate` on another thread, then fetch page 1. Assert either clean snapshot-consistent page 1 or typed `FrozenReadError(reason="state_drifted")` (never partial/duplicated rows).

#### `MTP-R5` — Application-Plane Structured Reads & Native Provenance Verification

*Memex path:* `application_state/{_engine,_common,conversation,goal_plan,reminder,meeting,audit}.py`.

- **`MTP-R5.1` `WMCommitment` native provenance verification (`search(..., explain=True)`):** Write `WMCommitment` nodes under per-commitment `source_id = memex:partner-commitment:<sha256>`. Run `engine.search(query, filter=SearchFilter(kind="WMCommitment"), limit=32, explain=True)`. Assert `hit.source_id` and `explanation.id` match the active canonical write cursor and native `source_id`—detecting tampered/spoofed JSON payload fields.
- **`MTP-R5.2` `ConversationTurn` FTS + live-scan intersection:** Write 150 `ConversationTurn` nodes, retire/erase 30 of them, and search with escalating limits up to `100`. Assert erased turns never appear in FTS results and headroom escalation behaves monotonically within `1..=100`.
- **`MTP-R5.3` Batched keyed reads (`read.get_many` up to 256 IDs):** Verify `read.get_many` preserves exact ordering/presence mapping for missing, active, inactive, and superseded IDs under default `ReadView()` vs `_GUARD_VIEW` (and does not trigger O(N) full-table scans per ID).
- **`MTP-R5.4` Bounded active scans & dual-view `meeting_link_census`:** Populate 600+ `MeetingEntityLink` rows (mix of active, inactive, superseded), run 16 pages × 128 via `canonical_page` under both `ReadView()` and `_MERGE_ROOT_VIEW = ReadView(include_inactive=True, include_superseded=True, include_out_of_window=True)`. Assert exact counts and zero pagination leaks.
- **`MTP-R5.5` Reminder & audit graph checks:** Verify `graph.expand(..., CurrentGraphReadContextV1, max_depth=1, result_limit=2, max_work_units="4")` for `for_goal` edges and `graph.neighbors(id, 1)` for `WMAction`/`WMObservation` audit links.

#### `MTP-R6` — Truthful Degradation Vocabulary & Snippets

*Memex path:* `memory_retrieval.py` (closed allowlists at lines 68–98, 1169–1210), `memory_runtime.py` (`snippet_for`).

- **`MTP-R6.1` Closed degradation & `soft_fallback` contract:** Exercise every degraded state Memex parses (`use_default_embedder=False`, embedder timeout/overload, vector backfill in progress `projection_deferred`/`projection_blocked`, CE-uncompiled/unavailable, `graph_bound_reached`, historical `include_superseded=True` vector fallback).
  - **Assertions:**
    - `soft_fallback.branch` is strictly in `{"vector", "text_edge", "graph_arm"}` (never `"text"` or an unrequested arm).
    - `degradations[]` pairs stay strictly inside Memex's closed `(arm, reason)` contract (`reason ∈ {"embedder_absent", "embedder_timeout", "embedder_overloaded"}`).
    - `per_hit.structural.inclusion_state == "included"` always has `degradation_codes == ()`; `"degraded"` always has non-empty known codes.
    - **Contract stability guard:** Any new degradation/soft-fallback enum value added by FathomDB is treated as a **breaking API change** because Memex fails closed (`invalid_result`) on unknown codes.
- **`MTP-R6.2` `fathomdb.snippet_for` UTF-8 boundary safety:** Call `snippet_for(body, match_spans, SnippetOptions(max_bytes=N, max_windows=1))` on multi-byte UTF-8 text (CJK, emoji, combining marks) with tight `max_bytes`. Assert valid UTF-8 output strictly `<= max_bytes`.

#### `MTP-R7` — Query Scaling & Non-Linear Cliff Guard (1k / 10k / 100k Rows)

*Memex path:* Regression guard for `0.8.31` `fathomdb#266` & `fathomdb#267`.

- **`MTP-R7.1` Zero-linear-scan scaling on `search_with_evidence`:** Measure `search_with_evidence` latency (both with vector projection declared + `use_default_embedder=False`, and with `use_default_embedder=True`, and on 0-hit queries) at **1,000**, **10,000**, and **50,000** canonical nodes (populated with mixed MMS + app-plane rows). Assert query latency grows sub-linearly (no O(N) `canonical_nodes` scan from uncached `projection_generation::status_in_snapshot` or FTS zero-hit scans; 10k-row CPU `search_with_evidence` must not regress into >200 ms cliffs).
- **`MTP-R7.2` `_GUARD_VIEW` point-read scaling:** Measure `read.get(id, view=_GUARD_VIEW)` and `read.get_many(ids, view=_GUARD_VIEW)` at 10k and 50k rows with 20% superseded revisions. Assert indexed lookup performance (no full-table scan regression).

---

## 4. The 5% "Different" Workload Test Suite (Lifecycle, Erasure, Bi-Temporal, Faults, Migration & Ops)

These operations happen less frequently than everyday saves and searches, yet **historically caused >80% of Memex's P0/P1 production incidents with FathomDB**.

### 4.1 Lifecycle Corrections, Invalidations & Refresh-in-Place (`MTP-L1` – `MTP-L2`)

- **`MTP-L1` Owner `correct` & `invalidate` actuations:**
  - Execute `remember` (`capture → propose → adopt`) → `correct` (one actuation: `transition_lifecycle(old_rev, "deleted", reason="corrected")` + new canonical source revision + replacement `adopted_memory` + dependency) → reopen.
  - Assert old revision is excluded from default live `search_with_evidence`, new revision is searchable across FTS + vector + CE, `affected_revision_ids` reports at most 1 auto-superseded suffix per derived replacement (`MEMEX-060-FATHOM-NOTE-005`), and attempting to re-adopt or re-transition a stale `expected_current_revision_id` fails closed.
  - Execute `invalidate` with open semantic edges: prepend `put_derived_edge(..., t_invalid=now)` **before** `transition_lifecycle(endpoint, "deleted", reason="invalidated")` in the same actuation. Assert both edge closure and endpoint deletion commit atomically and subsequent graph traversal skips the edge.
- **`MTP-L2` Saved-item `refresh_source` & automatic chunk retirement:**
  - Save a 1 MiB web page with 80 derived `k-*` chunks (`mms_layout=2`). Refresh the same `source_id` with modified text generating 65 new chunks.
  - Assert old chunks are retired via dependency closure, zero stale chunks appear in `search_with_evidence`, `MemexItem` card updates cleanly, and `doctor data-plane-integrity --unbounded` reports `0` findings (specifically `active_searchable_orphans == 0` and `dependency_chain == 0`).

### 4.2 Hard Physical Erasure, Cascades, Batch Retirement & Recovery (`MTP-E1` – `MTP-E4`)

- **`MTP-E1` Full-closure `erase_source` across every Memex purge root:**
  - Test `erase_source(source_id)` under `physical_erasure_policy="autonomous"` on:
    1. **`remember → correct → forget`** (regression for `0.8.26` `F27-01` `StorageError` after supersede!).
    2. **Multi-chunk saved item** (`sr-*` + `dl-*` + 150 `k-*` chunks + `it-*` card + derived `mms_mentions` edges).
    3. **Conversation session** (`memex:conversation:<digest>` spanning `ConversationSession`, `ConversationTurn`s, `PostTurnJob`, `TaskRunInput`, `WMAction`/`WMObservation`, `WMPromptControl`).
    4. **Individual `WMCommitment`**, **per-person NER bucket** (`memex:ner:<sha256>`), and **meeting transcripts** (`memex:meeting-transcript:<hmac>`).
  - **Post-reopen assertions:** Zero hits in FTS, vector, CE, `graph.expand`, `graph.neighbors`, `read.get(view=_GUARD_VIEW)`, and raw file inspection (no erased plaintext retained in active pages/WAL after checkpoint); replaying the erased `operation_id` raises `ActuationError(reason="operation_id_erased")`; repeating `erase_source` is idempotent (`0` counts); `doctor data-plane-integrity --unbounded` and `doctor check-integrity` report `clean`.
- **`MTP-E2` Orphan `mms_entity` (`entsrc-*`) GC & `actuate → purge → actuate` safety:**
  - Link two `adopted_memory` nodes (A and B) to shared `mms_entity` E (`entsrc-E`), and only A to `mms_entity` F (`entsrc-F`). Erase A's source:
    - Assert `graph.neighbors(E, 1, "incoming")` is non-empty (E retained); `graph.neighbors(F, 1, "incoming") == []` → `erase_source(entsrc-F)` succeeds.
    - Re-admit a new memory later that recreates `entsrc-F` with the same deterministic `logical_id` and `source_id` via `Engine.actuate` → must succeed cleanly (regression guard for `0.8.31` `fathomdb#268`!).
  - Separately test application-plane `transition(lid, "deleted", reason="retired") + purge(lid)` (including `IllegalTransitionError` handling when already purged/pending) followed by re-writing or erasing sibling records.
- **`MTP-E3` Bulk `erase_sources` (1,000-source batches) & large-metadata admission envelope:**
  - Populate a store with **5,000+ distinct legacy chunk sources** (plus actuation receipts, source links, and artifact revisions exceeding **80–120 MiB** of internal metadata tables — reproducing the exact `0.8.32` 64 MiB `physical_erasure_metadata` Catch-22!).
  - Retire all 5,000+ sources via `Engine.erase_sources` in batches of 1,000 while keeping 800+ live saved items intact.
  - **Assertions:**
    - Erasures succeed without hitting static metadata-size bricking.
    - If an artificially huge batch exceeds `physical_admission`, FathomDB raises typed `ErasureIncompleteError(stage="physical_admission")` (allowing Memex's binary-split retry) and leaves store state intact.
    - After reopen: 100% of surviving item SHA-256 bodies match verbatim, 0 retired sources remain, and `doctor data-plane-integrity --unbounded` reports `0` findings.
- **`MTP-E4` Interrupted & contended erasure (`wal_checkpoint` / `telemetry_redaction` / crash recovery):**
  - Inject reader contention or fault at `wal_checkpoint` / `telemetry_redaction` stages during `erase_source` / `erase_sources`.
  - **Assertions:**
    - Raises typed `ErasureIncompleteError` with exact `stage` attribute (never opaque `StorageError`).
    - Retrying `erase_source(same_id)` after readers quiesce (or after `close()` + reopen) succeeds and returns `EraseReport.completed_pending_erasure == True`.
    - Does **not** sticky-brick subsequent unrelated writes after completion.

### 4.3 Bi-Temporal Queries, Historical Graph & Expiry Sweep (`MTP-T1` – `MTP-T3`)

- **`MTP-T1` Point-in-time `as_of` & `what_changed` lineage:**
  - Create fact v1 at `T1`, supersede with fact v2 at `T2` (`mms_fact_group="fg-1"`), supersede with fact v3 at `T3`.
  - Query with `ReadView(valid_as_of=T1 + 1, include_superseded=True)` and `SearchFilter(kind=adopted_kind, property_predicates=[PropertyPredicate("mms_state", "eq", "adopted")])` → returns **v1** cleanly (and tolerates expected vector soft-fallback on superseded revisions).
  - Query `what_changed` with `ReadView(include_superseded=True, include_out_of_window=True)` + `search_frozen` on `mms_fact_group` → returns full ordered revision chain v1 → v2 → v3.
  - **Critical invariant (`S4-F11`):** An expired transient memory (`valid_until < now`) must **never** resurrect in an `as_of` historical view scoped to `mms_state == "adopted"`.
- **`MTP-T2` Bitemporal `graph.expand(as_of_write_cursor=..., as_of_epoch_ms=...)`:**
  - Build a graph where edge E1 is valid `[T1, T2)`, invalidated at `T2`, and edge E2 is valid `[T2, ∞)`.
  - Run `graph.expand` with `as_of_epoch_ms = T1 + 1000` → traverses E1 only. Run with `as_of_epoch_ms = T2 + 1000` → traverses E2 only. Run with invalid/missing seed → raises typed `GraphExpansionError(reason="graph_seed_unavailable" | "graph_seed_invalid")`.
- **`MTP-T3` Daily `transient_expiry_sweep` (`read.crossed_boundary_since`):**
  - Populate: (a) active persistent `adopted_memory` (no `valid_until`), (b) active transient (`valid_until = now + 10d`), (c) recently expired transient within 7-day grace (`valid_until = now - 2d`), (d) grace-expired transient (`valid_until = now - 8d`).
  - Call `read.crossed_boundary_since(0, view=ReadView(valid_as_of=now - 7d))`.
  - **Assertions:** Returns **only** group (d). Groups (a), (b), and (c) are untouched; erasing group (d)'s sources leaves groups (a)–(c) intact and searchable.

### 4.4 GPU/CUDA Fault Resilience, Device Policy, Cold Cache & Platform Parity (`MTP-G1` – `MTP-G3`)

- **`MTP-G1` Device policy, `OpenReport` truth & cold-cache offline fallback:**
  - Set `FATHOMDB_EMBED_DEVICE` / `FATHOMDB_RERANK_DEVICE` to `auto`, `cpu`, `cuda:0`, and invalid values (`cuda:99`, `"bogus"`): invalid forced CUDA or malformed policy raises `EmbedDevicePolicyError` / `RerankerDevicePolicyError` (never silently falls back to CPU with a false GPU report).
  - Verify `OpenReport` accurately populates `schema_version_after`, `migration_steps`, `query_backend`, `cuda_compiled`, `reranker_compiled`, `rerank_available`, `embedder_mean_vec_pinned`, `default_embedder.{name,revision,dimension}`, `embedder_device_resolution`, `reranker_device_resolution`, and `visible_cuda_devices`.
  - Simulate offline cold cache / corrupted model hash: `Engine.open(..., use_default_embedder=True)` raises `EmbedderError` / `VectorVerificationError` / `VectorEquivalenceMismatchError`; Memex immediately falls back to `Engine.open(..., use_default_embedder=False)`, writes & erases memories (`drain()` raises `EmbedderRequiredError` which Memex tolerates), and on a later online reopen with `use_default_embedder=True` + additive `configure_projections(vector=True)` + `drain()`, backfills all pending vectors until `read.embedding_readiness().pending_count == 0` and `read.projection_status().vector_coverage` transitions truthfully (never faking 0% or 100% when `unavailable(cache_cold | state_changed)`).
- **`MTP-G2` Runtime CUDA context loss & `release_models()` concurrency:**
  - Inject `CudaContextLostError` / `CudaPoolExhaustedError` / `CudaPrivateBuildRefusedError` during `search_with_evidence` or `fathomdb.rerank`: must **raise** the typed `Cuda*Error` (never silently degrade), allow clean `engine.close()` + reopen with `use_default_embedder=False`, and allow an immediate FTS-only retry in the same process without crashing.
  - Invoke `fathomdb.release_models()` concurrently with active `fathomdb.rerank`: must fail immediately (non-waiting) with `OverloadedError`; when idle, must release standalone CE/CLS caches cleanly without breaking the open `Engine`'s Mean embedder, and subsequent `fathomdb.rerank` must reload cleanly.
- **`MTP-G3` Cross-platform parity (Linux `x86_64` CPU vs CUDA vs Jetson `+tegra`):**
  - Verify exact vector/FTS/CE ranking consistency (within float tolerance) between Linux `x86_64` CPU, Linux `x86_64` CUDA, and Jetson Orin `aarch64` (`+tegra`).
  - On Jetson `+tegra`: verify `import fathomdb` early `cuInit` + 3 GiB private pool under `spawn` workers and `FATHOMDB_CUDA_EARLY_INIT=off` opt-out; verify `fathomdb-cli` wheel runs cleanly on `aarch64`.

### 4.5 Offline CLI Operations, Schema Migrations & Durability (`MTP-O1` – `MTP-O3`)

- **`MTP-O1` `fathomdb doctor` JSON schemas, bounded vs `--unbounded` DPI, and quiescent lock exit `71`:**
  - Verify `fathomdb --version` prints exact `fathomdb <X.Y.Z>`.
  - Run `fathomdb doctor data-plane-integrity --json <db>` against a **live open** engine → must exit **`71`** with exact JSON `{code: "FDB_DATA_PLANE_INTEGRITY", fieldPath: "/dbPath", reason: "inspection_not_quiescent", schemaVersion: "fathomdb.doctor.data-plane-integrity.v1", status: "error", verb: "data-plane-integrity"}` (Memex parses these exact keys!).
  - Against a closed populated store (>10,000 units): verify default bounded run returns valid first page with `complete: false` + non-empty `nextCursor`; verify `--unbounded --json` completes all 5 checks (`dependency_chain`, `active_searchable_orphans`, `projection_generation`, `mutation_readiness`, `edge_endpoint_integrity`) with `complete: true` and `findings: []`; verify `--check dependency_chain --check mutation_readiness` scoped profile.
  - Run `fathomdb doctor check-integrity --json <db>` on a cold backup copy and document/verify `.lock` sidecar behavior (no mutation of DB pages).
- **`MTP-O2` Schema migration (`fathomdb migrate`) & no pending-erasure Catch-22:**
  - Migrate genuine populated stores from prior supported schemas (Schema `38 → 41`, `39 → 41`, and future `41 → N`) via `fathomdb migrate --backup-dir <dir> --json <db>`.
  - Verify `status == "ok"` + `to_version == N`, idempotent repeat returns `E_MIGRATE_ALREADY_CURRENT`, and injected failure restores backup byte-for-byte.
  - **Catch-22 guard (`0.8.32` incident):** Test migrating an older-schema store that has a pending/dirty erasure closure (`retained-terms` / `wal_checkpoint`): either migrate handles it cleanly or the current CLI provides a working recovery path without refusing the older schema version!
  - Verify `fathomdb recover --accept-data-loss --complete-erasures <db>` clears stuck dirty erasure closures and restores `check-integrity` exit `0` with **100% SHA-256 preservation** of all surviving canonical bodies.
- **`MTP-O3` Crash durability, checkpoint-reopen & `SyncMode::{Normal, Full}`:**
  - Exercise Memex's exact `open_fresh` sequence (`Engine.open(create_if_missing=True)` → `close()` → `fsync` → `reopen(create_if_missing=False)` → `bootstrap` → `close()` → `fsync` → `reopen`).
  - Under both `SyncMode::Normal` and `SyncMode::Full`, kill the process mid-actuation, mid-chunk-batch, and mid-`erase_source`: reopen must either cleanly roll back uncommitted ops or preserve every acknowledged write (zero lost acknowledged writes under `SyncMode::Full`), recover stale `.lock`/WAL sidecars, and pass `doctor check-integrity` + `doctor data-plane-integrity --unbounded`.

---

## 5. Historical Regression Watchlist (Real Memex → FathomDB Incidents)

Every row below is a **real defect or surprise Memex hit in production or qualification** across `0.8.26`–`0.8.36`. Keeping these permanently in FathomDB's consumer suite prevents regressions across refactors:

| Incident (Version) | What Broke for Memex | Locked By Test ID(s) |
| --- | --- | --- |
| `erase_source` fails with `StorageError` after `remember → correct → forget` (`0.8.26`, `F27-01`) | Corrected personal memories could not be forgotten | `MTP-E1`, `MTP-L1` |
| `trace_dependency` fails on `utf8_bytes` partial spans (`0.8.29`, `fathomdb#264`) | Hashed slice instead of whole-body SHA-256; blocked chunked docs | `MTP-W2.2` |
| Graph arm seeded only from edge-body FTS & leaked cross-plane edges (`0.8.29`) | Body-less edges couldn't seed; app-plane nodes risked leaking into MMS | `MTP-W3.1`, `MTP-R2.1` |
| `actuate → transition("deleted") + purge → actuate` raises `StorageError` on shared bucket (`0.8.31`, `fathomdb#268`) | Re-creating purged entities corrupted actuation lineage | `MTP-E2` |
| `SearchFilter.property_predicates` on `ReadContextV1.eligibility` breaks evidence (`0.8.31`, `fathomdb#269`) | Raised `EvidenceError(evidence_unavailable)` on declared filterable projections | `MTP-R2.3`, `MTP-R3.1` |
| `search_with_evidence` O(N) `canonical_nodes` scan when any vector projection exists (`0.8.31`, `fathomdb#266`) | `213 ms` @ 10k / `3,340 ms` @ 100k even with `use_default_embedder=False` | `MTP-R7.1` |
| O(N) `_GUARD_VIEW` lookups + 21% frozen-read drift under unrelated app writes (`0.8.31`, `fathomdb#267`) | Full-table scans on `include_superseded=True`; unrelated writes broke frozen reads | `MTP-R4.1`, `MTP-R7.2` |
| Long-document 512-token truncation & metadata-in-body pollution (`0.8.32`, `O1`–`O9`) | T1 evidence-hit `0.022` unchunked vs `0.465` chunked; metadata diluted embeddings | `MTP-W1.4`, `MTP-W2.1`, `MTP-R1.3` |
| `fathomdb migrate` `E_MIGRATE_PENDING_ERASURE` Catch-22 on Schema `38 → 39` (`0.8.32`) | New CLI refused to run `recover` on old schema while `migrate` demanded `recover` | `MTP-O2` |
| Hard-coded `64 MiB` `physical_erasure_metadata` ceiling bricked ALL erasures (`0.8.32`, P0) | Real 504 MiB owner store hit 81.26 MiB internal metadata, permanently blocking `erase_source`/`purge` | `MTP-E3`, `MTP-W2.3` |
| Concurrent write between `freeze_read_context` and page 1 `canonical_page` (`0.8.36`) | Gmail acceptance hit state drift between freeze and first card page | `MTP-R4.2`, `MTP-R3.3` |
| Bounded 10k-unit default `data-plane-integrity` + pre-existing `retained-terms` dirty closure (`0.8.36`) | Required `--unbounded` for full 3.5M-unit proof and `recover --complete-erasures` for dirty closure | `MTP-O1`, `MTP-O2` |

---

## 6. Upcoming `0.6.6 → 0.6.7+` Workload Test Suite (`MTP-F1` – `MTP-F4`)

Memex `0.6.6` (ratified `plan-0.6.6.md`) and `0.6.7+` introduce four major new FathomDB stress profiles. FathomDB should qualify these proactively so upcoming Memex releases adopt them without friction:

### `MTP-F1` — Memory Compartments & Zero-Leakage Scoped Cascade Erasure (`0.6.6` Phase 2)

Memex will isolate compartments (`private/hr`, `board`, `engineering`, `customer:<name>`) across retrieval, delegates, MCP (`memex serve`), and remote clients, with one-command cascade purge.

- **Test `MTP-F1.1` Multi-modal compartment isolation:** Populate memories, saved items, derived chunks, and commitments across 4 compartments. Query from an `engineering`-only context (testing both `ScopePolicy` and `PropertyPredicate` compartment filters) across FTS, dense vector, CE reranking, `canonical_page`, and **1-hop/2-hop graph traversal**. Assert **0** `private/hr` or `board` hits leak—**even when a shared `mms_entity` hub (e.g., a person named "Alex") is mentioned in both `engineering` and `private/hr`!**
- **Test `MTP-F1.2` Compartment cascade purge:** Erase an entire compartment (sources + chunks + derived memories + linked commitments + orphaned entities) via `erase_sources`. Assert zero surviving hits across all modalities and zero collateral damage to other compartments sharing entity names.

### `MTP-F2` — Cross-Corpus Synthesis & FathomDB `0.8.37` Grouping/Evidence Primitives (`0.6.6` Phase 2)

Memex will synthesize 6-month 1:1 rollups, board prep, and customer-discovery summaries across **50–500+ saved transcripts, emails, and web pages** with verbatim citations.

- **Test `MTP-F2.1` High-fanout bounded grouping (`CollapseOptions`, `0.8.37`):** Populate 100 multi-chunk transcripts (~5,000 chunks total). Run `search_with_evidence` with `CollapseOptions(collapse_by="mms_item", max_per_group=1..3)` + `limit=50..100` + date-window `PropertyPredicate`s. Assert grouping prevents 1 massive transcript from monopolizing the top-K pool, enforces eligibility before collapse, and leaves zero post-admission dropped edge hits (`dropped_edge_hits == 0`).
- **Test `MTP-F2.2` CE window sampling & stateless exact evidence packaging (`0.8.37`):** Exercise `ce_observations=True`, `ce_windows=CeWindowOptions(...)`, `map_ce_winner_to_evidence`, and `pack_evidence` on 50 long documents; verify emitted UTF-8 byte coordinates match canonical source slices identically and fail closed on out-of-range inputs.

### `MTP-F3` — Multi-Client Hub Concurrency, Snapshots & Erasure Read Fences (`0.6.6` Phase 1)

One canonical hub (`windchill3`) will serve simultaneous Remote TUI, Jetson recording uploads (`tus` → STT → transcript ingest), Web SPA (*Today's Briefings*, *Person Dossiers*, *Open Commitments*), and future Rabbit R1 clients (`ADR-0.6.6-02`).

- **Test `MTP-F3.1` Multi-client snapshot barrier + `visibility_state` monotonicity:** Under continuous concurrent reads from 8 simulated remote clients (calling `visibility_state`, `canonical_page` across multiple kinds, and `search_with_evidence`) plus concurrent Jetson transcript ingestion and outbox writes: assert `visibility_state.canonical_write_boundary` and `generation` advance monotonically with zero regression across reopens, and snapshots never tear across an in-flight erasure fence.
- **Test `MTP-F3.2` High-churn durable operation/outbox bookkeeping:** Simulate rapid `Engine.write` outbox appends, acks, and erasure-coupled payload purges without bloating WAL or starving concurrent search readers.

### `MTP-F4` — Long-Horizon Memory Lifecycle & Bulk Import (`0.6.6` Track 0 / `0.6.7+`)

- **Test `MTP-F4.1` Bulk folder transcript import (`memex ingest <dir>`):** Ingest 100 `.md`/`.txt`/`.vtt` transcripts (total ~50 MiB, ~3,000 chunks) back-to-back via `Engine.actuate` with `use_default_embedder=True`, verifying bounded memory/FD/WAL footprint, steady `drain()` convergence, and clean `data-plane-integrity --unbounded`.
- **Test `MTP-F4.2` Multi-source episodic→semantic consolidation (forward contract check):** Verify how derived semantic nodes referencing multiple canonical sources behave under partial erasure (forgetting 1 of N contributing sources must cleanly surface dependency closure / invalidation without corrupting remaining sources).

---

## 7. Recommended Execution Tiers & Release Acceptance Gates

To keep routine CI fast while guaranteeing real-world Memex readiness before any FathomDB `v*` tag:

| Tier | Cadence | Hardware / Build | Test Families Included | Hard Pass / Release Criteria |
| --- | --- | --- | --- | --- |
| **Tier 1 — Fast Consumer Contract (CPU)** | Every PR touching SDK/engine/query/erasure | Linux `x86_64`, CPU-only (`use_default_embedder=True` + `False` variants) | `MTP-W1..W5`, `MTP-R1..R6` (small fixtures), `MTP-L1..L2`, `MTP-E1..E2`, `MTP-T1..T3`, `MTP-G1` (offline/policy), `MTP-O1` | 100% pass; zero leaked FDs/locks; zero unknown degradation codes; `data-plane-integrity --unbounded` = `0` findings on every post-test DB |
| **Tier 2 — Concurrency, Fault Injection & Scale (CPU)** | Pre-release candidate & before any `v*` tag | Linux `x86_64`, CPU-only | `MTP-R4` (8-reader soak), `MTP-R7` (1k/10k/50k scaling), `MTP-E3` (5,000-source batch erase + >80 MiB metadata), `MTP-E4` (fault-injected `wal_checkpoint`/`telemetry_redaction`), `MTP-O2` (38/39/41 migration + Catch-22), `MTP-O3` (`SyncMode::Normal/Full` crash/power-loss) | Zero O(N) latency cliffs; zero deadlocks; 100% surviving SHA-256 preservation; `0` lost acknowledged writes on `SyncMode::Full`; `completed_pending_erasure == True` recovery verified |
| **Tier 3 — Single-GPU CUDA + CE & Populated Store Qualification** | Consolidated single-GPU window before `v*` tag | Linux `x86_64` + 1× RTX 3090 (CUDA embed + CUDA CE) | `MTP-R1.1/.3/.4`, `MTP-R2.1/.2`, `MTP-G2` (`Cuda*Error` + `release_models`), `MTP-F2` (50+ doc synthesis), plus paired warm-latency run on anonymized/disposable 500+ MiB populated store | Warm hybrid+CE p50 `<= 250 ms`, p95 `<= 500 ms` on 500+ MiB store; zero unexpected degradations; CPU↔CUDA parity holds; `Cuda*Error` triggers clean degraded reopen without crash |
| **Tier 4 — Jetson Orin (`+tegra`) Qualification** | Before publishing `+tegra` wheel | Jetson Orin `aarch64` / L4T (`+tegra` + `fathomdb-cli`) | `MTP-G3`, `MTP-R1.1`, `MTP-R2.1`, `MTP-E1`, `MTP-O1` | Exact wheel + CLI identity; 3 GiB Tegra pool & `FATHOMDB_CUDA_EARLY_INIT=off` verified; ranking parity with Linux `x86_64` CUDA |
| **Tier 5 — Forward Compatibility (`0.6.6+`)** | When landing `0.8.37+` features (`CollapseOptions`, `ScopePolicy`, `ce_windows`, `pack_evidence`) | Linux `x86_64` (CPU + GPU) | `MTP-F1..F4` | Zero cross-compartment graph/hub leakage; `CollapseOptions` eligibility-before-grouping verified; `visibility_state` monotonicity verified |

---

### Summary Checklist for FathomDB Release Sign-Off (Memex Perspective)

Before cutting a FathomDB release intended for Memex adoption, confirm all five statements hold:

1. **Multi-modal canonical fidelity (95%):** Every plain-text `adopted_memory` and `utf8_bytes` chunk written via `actuate` is consistently searchable across FTS, dense vector (`vector_kinds`), CE reranking (`pool_n` + `rerank_depth`), and 1-hop/2-hop graph traversal with exact `resolve_evidence_many` / `resolve_graph_evidence` grounding and zero metadata-property pollution.
2. **Eligibility & isolation first (95% + 0.6.6):** `SearchFilter` kind + `property_predicates`, `graph_edge_kinds`/`graph_edge_predicates`, `target_predicates`, and `ReadView` validity windows are enforced **before** ranking/truncation and never leak candidates, expired transients, app-plane records, or foreign compartments—even across shared entity hubs.
3. **Closed-contract honesty (95%):** `OpenReport`, `SearchResult.degradations`, `soft_fallback`, `projection_status`, `embedding_readiness`, and `doctor --json` schemas strictly preserve their documented vocabularies and exit codes (including exit `71` quiescent check) so Memex's fail-closed validators never break silently.
4. **Unbreakable erasure & migration (5%):** `erase_source` (including after `correct` and on shared-entity orphan GC), `erase_sources` (1,000-source batches on stores with >80 MiB internal metadata), `transition + purge`, `migrate`, and `recover --complete-erasures` complete cleanly without bricking future writes or losing a single surviving byte.
5. **No hidden scaling or concurrency cliffs (95% + 5%):** Concurrent ungated readers make progress alongside writers without spurious snapshot invalidations from unrelated writes, and neither `search_with_evidence` nor `_GUARD_VIEW` lookups degrade linearly with total store size.
