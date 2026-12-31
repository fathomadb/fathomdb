---
title: "FathomDB 0.8.40 — Release Scope"
status: DRAFT
release: 0.8.40
baseline_release: 0.8.39
baseline_sha: 3dea3dff9c77840e91dc97a5d4a832ff6a90d01c
date: 2026-12-29
---

# FathomDB `0.8.40` Release Scope

## Theme

**High-Scale Graph & Superseded-Vector Retention Hygiene (`1F` / `1H-2`) and Parent/Chunk Lifecycle & Scored-Text Separation (`1E`)** — empirically driven by four `$0.00` offline pre-ADR spikes (`S1`–`S4`) before locking ADRs and any additive Schema `41 → 42` step.

## Owner-Ratified Boundaries (`2026-12-29`)

1. **In Scope — Workstream A (`1F` / `1H-2`):**
   - High-churn superseded-vector benchmark & retention hygiene: fix `packed_vector/grouped.rs:238` `100,000` superseded-slot observation-budget bug; evaluate & implement chunk-level `active_head_count` zone map, opt-in active-only vector retention with real chunk reclamation (`compact_dead_chunks` / bounded cleanup) and full `projection_rebuild` / `logical-export/v2` / `doctor` / `secure_delete` parity, unchanged-body vector reuse (copy `f32` + span without BGE re-embed while preserving `1:1 rowid == write_cursor`), and batched `backfill_node_vector_attrs`.
   - `100k`-node / `1M`-bodyless-edge / `100k`-active-vector qualification & scale hardening: partial `canonical_edges WHERE body IS NOT NULL` indexes, `UNION`/`INDEXED BY` for `graph_neighbors` (`depth 2..3`) and `search_expand`, bounded `graph_arm` with `graph_edge_predicates`, paginated hub traversal & cursor pushdown in `graph_expand`, eliminate `vector_spans::validate(None)` O(N) full scan from `physical_completion` cache misses, streaming `projection_rebuild.rs` and `collect_operator_edge_endpoint_findings`, and accurate `row_count` chunk work-unit accounting in `data_plane_integrity/streaming.rs`.
2. **In Scope — Workstream B (`1E`):**
   - Execute the 3-question `1E` empirical research spike (`S3` & `S4`) covering: (Q1 / `O9`) inline Schema `41` `properties` scored-text separation + MCP `Hit`/`RecordOut`/`Target` readback gap + `collapse/hydrate.rs` `64×` `TextLedger` accounting; (Q2 / `O5`+`O7`) `200–1,500`-chunk parent supersession/shrink/forget, P0 fix for `dependency_closure::vector_arm_requires_fallback` permanent scope-wide vector disablement + `admit_soft_closure` hash cache & batched `soft_proof`, and Option B1 (raised cap) vs. Option B2 (staged `pending` parent activation) atomicity comparison; (Q3) Pattern 3 vs. Pattern 5 stand-off byte-span vs. `O1` Best-Window CE crossover across `1k–20k` tokens.
   - Implement the Gate-1-approved `1E` Pattern 3 completions and non-engine parity (CLI / MCP / Rust / Python / TypeScript / Inspector).
3. **Schema Policy:**
   - Open to **one clean additive Schema `41 → 42` migration** (with full `fathomdb migrate` `0.8.30+ -> 42` and `logical-export/v2` parity, zero `INSERT…SELECT` data migrations per `AGENTS.md` §10) if Spikes `S1`–`S3` confirm material value; locked at HITL Gate 1.
4. **Explicit Non-Goals (Out of Scope for `0.8.40`):**
   - **Public OSS / MkDocs overhaul (`1G`, rolled-forward `0.8.33` scope):** Postponed to `0.8.41` by owner ruling (`2026-12-29`).
   - **CUDA `13.0` upgrade / dual-artifact lanes (`3c`):** Keep CUDA `12.6` (`V12.6.68`, `ADR-0.8.28`) unchanged in `0.8.40`; deferred pending `windchill3` Quadro K620 display-card swap.
   - **Cypher / unrestricted analytical graph query engine (`1F` analytical half):** Rejected/excluded.
   - **Formally parked workstreams (`parked-decisions-2026-12-17.md`):** `1H-1` Browser WASM/OPFS, `1H-2` Path B IVF-Flat/ANN (`> 2–4M` vectors), `1H-3` production `int8` ORT, `1H-4` LLM KV caches, `1C` multiple named semantic projections (`0.9.1` checkpoint), `1D` auto-graph.
   - **`$0.00` paid API spend:** Zero paid LLM/benchmark runs unless explicitly authorized.
   - **Publication hold:** Keep `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release: 0.8.39"`, and `dev/platform-capabilities.json` at `0.8.39` until explicit owner single-envelope authorization.
