---
title: Parent/Chunk Lifecycle & Scored-Text Separation — Comparative Database Survey & 0.8.37 Research Brief (1E)
status: ACTIVE
date: 2026-12-17
baseline_release: 0.8.37
baseline_commit: 75ed419c6
---

# Parent/Chunk Lifecycle & Scored-Text Separation — Research Brief (`1E`)

Owner-ratified pre-`0.9.0` research brief (`2026-12-17`, Product Owner alignment `1E`) evaluating how peer databases handle parent/document-to-chunk relationships and scored-text vs. metadata separation, establishing a six-point FathomDB alignment rubric, and specifying the bounded three-question empirical spike against FathomDB `0.8.37`.

---

## 1. Five Industry Database Patterns

| Pattern | Representative Databases | Storage & Retrieval Mechanics | Primary Strength | Primary Trade-off |
| --- | --- | --- | --- | --- |
| **1. Engine-owned auto-chunking fields** | Elasticsearch `semantic_text` (8.15+), OpenSearch chunking ingest processors | Caller writes one parent record; engine splits overflow text internally into hidden sub-passages, embeds all windows, and returns parent + matched span. | Zero caller chunking code. | Blind to content-type structure (Markdown headers, AST symbols, transcript `mm:ss` timestamps); multiplies vector scan rows automatically. |
| **2. In-row multi-vector / nested arrays (`1:N`)** | Elasticsearch `nested` (block-join), Vespa multi-vector tensors, LanceDB `List<FixedSizeList<f32>>`, Qdrant multivectors | Single record stores an array of passage objects or `N × D` vectors scored via `MaxSim`; structured metadata fields remain outside embedded text. | Single-row lifecycle atomicity; fast block-join collapse in segment/columnar engines. | Modifying one section rewrites all `N` embeddings; breaks fixed `1:1` row-cursor vector slabs in SQLite/B-tree layouts. |
| **3. Normalized parent + derived child rows (`FK CASCADE` + `GROUP BY`)** | PostgreSQL + `pgvector` (`ON DELETE CASCADE` + `DISTINCT ON`), Qdrant / Weaviate (`parent_id` payload + `group_by`) | Parent holds canonical source; child rows store scored passage text in a dedicated body column, non-scored metadata in typed columns/payload, and `parent_id` for cascade cleanup and query collapse. | Clean per-passage revisioning, exact span identity, `1:1` vector row layout, strict scored-text vs. metadata separation. | Duplicates passage bytes (`~2–3×` storage unless deduplicated); requires atomic multi-row batch writes on updates/supersession. |
| **4. Runtime parent-child join / `HAS_CHUNK` graph edges** | Elasticsearch `join` field, Neo4j / Memgraph / Kuzu (`(:Doc)-[:HAS_CHUNK]->(:Chunk)`) | Independent nodes joined dynamically at query time or traversed via `HAS_CHUNK` / `NEXT_CHUNK` edges. | Rich structural neighborhood navigation. | High query-time join overhead compared to flat indexed `parent_id` property collapse. |
| **5. Stand-off byte-span rows over immutable parent blobs** | SQLite external-content FTS5, stand-off corpus stores, Lance blob + offset tables | Parent stores canonical bytes **once**; child passage rows store only `(parent_revision, start_byte, end_byte)` + metadata; FTS, embedder, and snippets slice parent bytes. | **`1×` text storage** (eliminates `3×` chunk duplication), single-target GDPR byte zeroing, exact byte-span provenance by construction. | Higher engine complexity: projections, FTS triggers, and hydration must dereference immutable parent byte slices safely. |

---

## 2. Six-Point FathomDB Alignment Rubric

Grounded in [`fathomdb-data-plane-architecture-v2.md`](../design/fathomdb-data-plane-architecture-v2.md) (Durable Artifact Classes 1–3 and Core Invariants #1–#8), any candidate parent/chunk or scored-text mechanism is **aligned** with FathomDB only if it passes all six checks:

1. **Mechanisms-only boundary (`1A`):** Callers retain ownership of domain parsing and semantic chunk boundaries (Markdown sections, code ASTs, transcript turns); engine-owned fixed-window splitting remains closed (`2026-12-08`, `TC-2a9f89fa`, `p = 0.006`).
2. **Revision & exact UTF-8 byte-span evidence (Invariants #1 & #2):** Every retrievable hit binds deterministically to an immutable source revision, exact UTF-8 byte range, and content hash under frozen reads ([`evidence_pack.rs`](../../src/rust/crates/fathomdb-engine/src/evidence_pack.rs)).
3. **Transactional dependency & GDPR `secure_delete` erasure (Invariants #3–#5):** Superseding or physically erasing a source leaves zero active or searchable orphan passages without caller race conditions ([`dependency_closure.rs`](../../src/rust/crates/fathomdb-engine/src/dependency_closure.rs), [`physical_erasure.rs`](../../src/rust/crates/fathomdb-engine/src/physical_erasure.rs)).
4. **Path A SIMD `1:1` `write_cursor` geometry:** Preserves Schema `41` Path A contiguous 256-row bit/`f32` slabs and `_fathomdb_vector_chunk_attrs` pre-KNN bitmasks without variable-length inner loops ([`rust-vec-path-a-design.md`](../design/rust-vec-path-a-design.md)).
5. **Bounded storage & CPU ingest amplification:** Moderate documents stay `1×` via `0.8.37` opt-in Best-Window CE ([`ADR-0.8.37-bounded-ce-observations-windows.md`](../adr/ADR-0.8.37-bounded-ce-observations-windows.md)), while chunked long documents avoid polluting the 512-token scoring window with caller metadata.
6. **Governed surface & migration discipline:** Composes over existing `Engine::actuate`, inline `properties`, and `0.8.37` `CollapseOptions` ([`ADR-0.8.37-group-aware-bounded-grouping.md`](../adr/ADR-0.8.37-group-aware-bounded-grouping.md)) before introducing new schema tables.

**Rubric synthesis:** FathomDB already implements the core of **Pattern 3** (Class 1 Canonical Source + Class 2 Derived Passage with `source_dependency` + Schema 41 inline `properties` + `0.8.37` `CollapseOptions`), making surgical completion of Pattern 3 the natural first candidate (`Option 2`), while **Pattern 5** (stand-off byte-offset passages) is the highest-alignment `1.x` storage optimization if `3×` chunk-text duplication proves costly.

---

## 3. Ratified Three-Question Research Spike (`0.8.37` Baseline)

Execute and record answers to these three empirical questions before proposing any `0.9.0` parent/chunk engine feature:

1. **Question 1 — Scored-Text vs. Metadata Separation (`O9` via Inline `properties`):**
   - *Test:* Migrate caller chunk metadata (`parent_id`, byte offsets, canonical URL, section breadcrumb) out of `body` and into Schema 41 inline typed `properties` (which are stored in `canonical_property_values` / `_fathomdb_vector_chunk_attrs` outside `body` BGE embedding, CE scoring, and body FTS unless explicitly enrolled in `property_search_index`).
   - *Decision criterion:* Determine whether inline `properties` + `pack_evidence` completely eliminate ~120-token metadata dilution and false URL lexical hits with zero engine changes, or whether a dedicated non-scored citation/header display field is still warranted.
2. **Question 2 — Batch Atomicity & Stale-Child Retirement (`O5` + `O7` vs. `Engine::actuate` `128`-Op Cap):**
   - *Test:* Evaluate writing, re-saving (superseding), and forgetting multi-hundred-chunk documents (`200–1,500` chunks) on `0.8.37`, specifically testing the friction caused by `Engine::actuate`'s current `1–128` operation cap ([`actuation.rs`](../../src/rust/crates/fathomdb-engine/src/actuation.rs)) and retiring stale child `logical_id`s when a re-saved document produces fewer chunks than its prior revision.
   - *Decision criterion:* Determine whether raising `Engine::actuate`'s batch cap (with corresponding `_fathomdb_actuation_receipts` `CHECK` + `data-plane-integrity` bounds updates) and/or adding one atomic parent-scoped child-replacement/retirement primitive closes `O5` and `O7` without new parent/child schema tables.
3. **Question 3 — Pattern 3 vs. Pattern 5 Storage & Latency Crossover on `0.8.37`:**
   - *Test:* Compare on a matched long-document corpus (`1k–8k+` tokens): (a) `1×` single-node storage with `0.8.37` `O1` Best-Window CE (`win_2`/`win_4`), (b) Pattern 3 caller-chunked derived nodes with metadata in `properties` + `0.8.37` `CollapseOptions`, and (c) calculated Pattern 5 stand-off `(parent_revision, start_byte, end_byte)` byte savings and hydration cost.
   - *Decision criterion:* Quantify the exact document-length and corpus-size crossover where Pattern 3 chunking beats `O1` Best-Window CE enough to justify `~3×` body bytes, and whether Pattern 5 stand-off spans merit a post-`1.0` storage track.
