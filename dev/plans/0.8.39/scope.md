---
title: FathomDB 0.8.39 release scope — low-latency observability, expanded property filtering & pre-0.9.0 SDK polish
status: PROPOSED
target_release: 0.8.39
date: 2026-12-10
---

# FathomDB `0.8.39` Release Scope

## Theme

Dedicated hot-path latency-gated observability, error ergonomics, and SDK
polish (`PR-14` / `Item 8`), expanded structured property filtering (`F3` +
Multi-device Need 1 `read.catalog()`), and pre-`0.9.0` backlog triage.

## Proposed Scope

1. **Low-latency observability, error ergonomics & SDK polish (`PR-14` / `Item 8`):**
   - Opt-in `QueryTrace` stage `timings_ms` + `GraphFrontierStats`,
     zero-overhead-when-disabled `Relaxed` atomics / fixed-bucket histograms /
     `tracing` spans, `errors_by_code` parity in Python/TS,
     `Error::is_retryable()`, structured `WriteValidationError` diagnostics,
     WAL/freelist/model/GPU gauges, and SDK lifecycle ergonomics (`py.typed`,
     Python `Engine` context manager, TypeScript `Symbol.asyncDispose`),
     strictly gated by matched before/after hot-path latency regression tests
     per [low-latency-observability.md](../../design/low-latency-observability.md).
2. **Multi-device Need 1 & expanded structured property filtering (`F3`):**
   - Governed `read.catalog()` (if not pulled into `0.8.38`) and expanded
     structured `properties` filtering on canonical kind schemas building
     directly on `0.8.36` Path A dynamic `_fathomdb_vector_chunk_attrs`.
   - **Priority 1 (`F3` — `PropertyPredicate` `in` operator & bounded OR groups):**
     Extend the closed property-predicate grammar (via ADR amending implicit-AND
     filter rules, `FrozenReadContextV1` wire codec update, Path A packed-attr
     pushdown/preselection, SQL compilation across `search`/`read.canonical_page`/
     `read.list`/`graph.expand`, and Rust/Python/TypeScript/MCP parity) so
     multi-value membership (`in`) and bounded disjunctive date/metadata windows
     execute in a single pass instead of multi-pass client merges.
3. **Additional `0.9.0` backlog triage (`PR-15` embedder/dimension evolution,
   `PR-16` query/filter completeness, `seq-404` Vercel UI SDK research):**
   - Revalidate during `0.8.39` Slice 0 triage; retain any unallocated items in
     [0.9.0/backlog.md](../0.9.0/backlog.md).

## Non-Goals

- **No retrieval quality / CPU embedder backend swaps:** Placed in `0.8.37`
  ([0.8.37/scope.md](../0.8.37/scope.md)).
- **No multi-process locking, Stage 1 replication, or WAL checkpointer work:**
  Placed in `0.8.38` ([0.8.38/scope.md](../0.8.38/scope.md)).
- **No Path B partitioned IVF-Flat index or Stage 2 multi-writer logical delta
  sync (`PR-21` + `PR-19`):** Remain in post-1.0 backlog.
