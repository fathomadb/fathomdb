---
title: FathomDB 0.8.36 Prework Slice 8 — Cross-Workstream Replication & Thin-Device Alignment
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 8 — Cross-Workstream Replication & Thin-Device Alignment (`0.8.36`)

Optional release-specific prework slot capturing product-generic alignment
inputs from the parallel Path A (`experiment/rust_vec`) and Stage 1 / Stage 2
multi-device replication design workstreams so `0.8.36` Phase 2 keeps `0.8.37`
and thin-device targets frictionless with zero public API scope creep.

## Alignment Constraints

1. **Zero C `sqlite-vec` in default runtime & SDK builds:** Feature-gating
   `sqlite-vec` strictly to offline `< 41` `fathomdb migrate` (`fathomdb-cli`
   `legacy-vec0-migrate`, per Slice 4 § 1.3) keeps `fathomdb-engine`, SDKs,
   wheels, `fathomdb-mcp`, and `fathomdb-inspector` pure-Rust (`fathomdb-vector-simd`
   NEON/AVX2), removing the primary C-extension barrier for `aarch64` /
   thin-device targets.
2. **Internal `&[f32]` query-vector seam for `embedder = None` stores:** Keep
   Path A's internal vector search entry point taking `&[f32]` and reading
   vector metadata (`dim`, `quant_mode`, `mean_vec`) directly from SQLite
   without requiring a live `EmbedDispatcher`. No public API change is added
   in `0.8.36`; this preserves a clean internal seam for future thin-device
   precomputed query-vector search.
3. **Low WAL churn for Stage 1 (`0.8.37`) WAL shipping:** Keep `chunk_rows = 256`
   as the default chunk size alongside sibling `_fathomdb_vector_chunk_sq8`
   (`TC-1664aac6`) and bounded incremental `compact_dead_chunks` so per-commit
   WAL page rewrites stay compact under active Stage 1 replication readers.

## Proposals for Slice 9 Triage

- **S8-P1 — Preserve `&[f32]` internal query seam (no live `EmbedDispatcher` required) & `chunk_rows = 256` default in Slices 30–50:**
  Zero public API scope change; locks in clean `embedder = None` thin-device
  and `0.8.37` Stage 1 WAL-shipping ergonomics.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include`
