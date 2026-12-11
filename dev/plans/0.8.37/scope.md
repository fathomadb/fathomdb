---
title: FathomDB 0.8.37 release scope — retrieval quality, attribution & CPU embedding acceleration
status: PROPOSED
target_release: 0.8.37
date: 2026-12-10
---

# FathomDB `0.8.37` Release Scope

## Theme

Retrieval quality, answer-attribution ergonomics, and CPU neural embedding
acceleration building directly on `0.8.36` Schema `41` Path A (`&[f32]` seam
and dynamic `_fathomdb_vector_chunk_attrs`): delivers the long-document,
multi-hop, multi-session, attribution, and CPU embedding throughput
improvements verified from `0.8.35` benchmarks and downstream evaluations while
keeping SQLite lock/WAL/replication changes isolated in `0.8.38`.

## Proposed Scope

1. **Long-document, multi-hop & multi-session retrieval recall (`O1`, `O4`, `0.8.35` finding #5):**
   - **Priority 1 (`O1` — Opt-in bounded Best-Window CE + winning UTF-8 byte span):**
     Score up to a caller-capped number of 512-token windows per rerank
     candidate, take the max CE score, and return the winning window's UTF-8
     byte span wired into `EP-17` snippet anchoring. Strictly opt-in with
     explicit window/pair caps and matched CPU + GPU latency gates. Replaces
     engine-owned fixed-window overflow chunking (closed `2026-12-08`,
     `TC-2a9f89fa`).
   - **Priority 2 (`O4` — General property-based group collapsing in `search`):**
     Add native `collapse_by` / `max_per_group` over any declared `filterable`
     property inside the search/rerank stage (carrying the group's max score
     and winning child) so multi-granularity indexes (`chunks -> document`,
     `facts -> turn`, `messages -> thread`) guarantee top-`K` distinct groups
     without caller over-fetch multipliers or hard-coded parent/child schemas.
   - **Multi-hop & multi-session graph recall (`musique`, `locomo`, `longmemeval-oracle`):**
     Address `0.8.35`'s `musique` `R@10 = 0.62` (vs. `0.70–0.72` for Kuzu /
     SurrealDB / HippoRAG-2 despite `0.99` `Complete Support@10`), `locomo`
     `multi-hop = 0.2333`, and `longmemeval-oracle` `multi-session = 0.4444`:
     score and interleave `graph.expand` hop targets with seed relevance
     (instead of ordering all seeds ahead of all expanded targets) and
     evaluate `direction = "both"` / multi-hop associative reranking.
2. **Answer attribution, evidence-span ergonomics & CE score observability (`0.8.35` finding #6 + `O8`):**
   - Improve compact ID-tagged evidence-span packaging (`resolve_evidence_many`
     and `EP-17` snippet windows, composing cleanly with `O1`'s winning CE
     window byte span) to lift Track 1/2 answer attribution (`0.20–0.40` in
     `0.8.35`) without weakening citation provenance.
   - **CE score observability (`O8`):** Expose raw un-sigmoided CE logits and
     rerank-pool score summary statistics (e.g., top-1/top-k margin and pool
     min/max/median logits) in opt-in `Explanation` (`QueryTrace`) on the same
     CE rerank path so callers can implement margin-based abstention without
     re-running CE or coupling abstention thresholds into the engine.
3. **CPU neural embedding acceleration & thin-device query seam (`0.8.35` finding #4):**
   - Address `0.8.35`'s `~64 ms` CPU query latency, `7–10 items/s` CPU ingest
     throughput, and `300s` CPU `10k` `drain()` timeout (`SchedulerError`):
     - Profile and tune Candle CPU threading and projection-worker `drain()`
       batch sizes.
     - Evaluate and qualify an int8-quantized ONNX Runtime (`ort`) / quantized
       BGE-small CPU profile targeting `3–5×` faster CPU query embedding
       (`~15–20 ms`) and `30–50+ items/s` CPU ingest.
     - Expose opt-in `EmbedderMode::QueryOnly` / identity-checked precomputed
       `query_vector` search over `0.8.36`'s internal `&[f32]` Path A seam for
       `embedder = None` thin-device deployments.

## Non-Goals

- **No engine-owned fixed-window overflow chunking (`O3` / `T1` closed `2026-12-08`):**
  Callers own structure-aware document splitting; `_fathomdb_vector_spans`
  remains single-window (`window_number = 0`) for stored-head coverage
  telemetry.
- **No engine-owned calibrated abstention verdicts:** Abstention thresholds
  remain application-owned (informed by `O8` raw logits/margins).
- **No multi-process locking, Stage 1 replication, or WAL checkpointer redesign:**
  Placed together in `0.8.38` ([0.8.38/scope.md](../0.8.38/scope.md)).
- **No full `PR-14` observability/SDK polish suite or `F3` filter grammar (`in` /
  bounded OR groups):** Placed in `0.8.39` ([0.8.39/scope.md](../0.8.39/scope.md)).
- **No Path B partitioned IVF-Flat index or Stage 2 multi-writer logical delta
  sync (`PR-21` + `PR-19`):** Remain in post-1.0 backlog.
