---
title: FathomDB 0.8.38 release scope — Multi-device Need 1, observability, CPU embedder acceleration & multi-hop retrieval
status: PROPOSED
target_release: 0.8.38
date: 2026-12-07
---

# FathomDB `0.8.38` Release Scope

## Theme

Post-Path-A, post-Stage-1 feature and performance release combining Multi-device
Need 1, low-latency observability (`PR-14`), and the `0.8.35` benchmark-driven
CPU embedding throughput, multi-hop retrieval recall, and answer-attribution
improvements that were deliberately kept out of `0.8.36`'s exact-parity Schema
`40 -> 41` cutover.

## Proposed Scope

1. **Multi-device Need 1 & structured property filtering:**
   - Governed `read.catalog()` and expanded structured `properties` filtering
     on canonical kind schemas building directly on `0.8.36` Path A dynamic
     `_fathomdb_vector_chunk_attrs`.
2. **Low-latency observability, error ergonomics & SDK polish (`PR-14` / `Item 8`):**
   - Opt-in `QueryTrace` stage `timings_ms` + `GraphFrontierStats`,
     zero-overhead-when-disabled `Relaxed` atomics / fixed-bucket histograms /
     `tracing` spans, `errors_by_code` parity in Python/TS,
     `Error::is_retryable()`, structured `WriteValidationError` diagnostics,
     WAL/freelist/model/GPU gauges, and SDK lifecycle ergonomics (`py.typed`,
     Python `Engine` context manager, TypeScript `Symbol.asyncDispose`) per
     [low-latency-observability.md](../../design/low-latency-observability.md).
3. **CPU neural embedding acceleration & thin-device query seam (`0.8.35` benchmark finding #4):**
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
4. **Multi-hop & multi-session retrieval recall (`0.8.35` benchmark finding #5):**
   - Address `0.8.35`'s `musique` `R@10 = 0.62` (vs. `0.70–0.72` for Kuzu /
     SurrealDB / HippoRAG-2 despite `0.99` `Complete Support@10`), `locomo`
     `multi-hop = 0.2333`, and `longmemeval-oracle` `multi-session = 0.4444`:
     - Score and interleave `graph.expand` hop targets with seed relevance
       (instead of ordering all seeds ahead of all expanded targets) and
       evaluate `direction = "both"` / multi-hop associative reranking.
     - Add native parent/group collapsing (`collapse_by` / `max_per_parent`) in
       `EvidenceSearchRequestV1` so multi-granularity indexes guarantee top-`K`
       distinct parents natively.
     - Run a discriminating >512-token evaluation for standing tripwire `T1`
       before promoting evidence-gated chunked embedding.
5. **Answer attribution & evidence-span ergonomics (`0.8.35` benchmark finding #6):**
   - Improve compact ID-tagged evidence-span packaging (`resolve_evidence_many`
     and `EP-17` snippet windows) to lift Track 1/2 answer attribution
     (`0.20–0.40` in `0.8.35`) without weakening citation provenance.
6. **Additional `0.9.0` backlog candidates (`PR-15` embedder/dimension evolution,
   `PR-16` query/filter completeness, `seq-404` Vercel UI SDK research):**
   - Revalidate during `0.8.38` Slice 0 triage; retain any unallocated items in
     [0.9.0/backlog.md](../0.9.0/backlog.md).

## Non-Goals

- **No Path B partitioned IVF-Flat index or Stage 2 multi-writer logical delta
  sync (`PR-21` + `PR-19`):** remain in post-1.0 backlog.
