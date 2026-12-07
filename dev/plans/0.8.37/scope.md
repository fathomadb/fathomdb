---
title: FathomDB 0.8.37 release scope — live multi-process operations, Stage 1 replication & bounded WAL checkpointing
status: PROPOSED
target_release: 0.8.37
date: 2026-12-07
---

# FathomDB `0.8.37` Release Scope

## Theme

Live multi-process read-only coexistence, Stage 1 single-writer replication
(built directly on `0.8.36` Schema `41` Path A normal SQLite tables without
`sqlite-vec`/`vec0`), and coordinated WAL checkpoint policy bounding post-ingest
`-wal` growth without starving active replication readers.

## Proposed Scope

1. **Cross-process read-only coexistence (`PR-08`):**
   - Implement `Engine::open_readonly` / shared reader lock semantics so
     out-of-process readers safely coexist with an active single-writer
     `Engine` process.
   - Unlock live out-of-process CLI `fathomdb doctor safe-export` and
     concurrent `fathomdb-mcp` read-only sessions alongside an active writer.
2. **Stage 1 single-writer replication (`PR-03` Phase B):**
   - Formalize `Engine::backup` (`VACUUM INTO`) snapshot workflows and evaluate
     / implement an opt-in Litestream-compatible WAL & checkpoint mode,
     reconciling `PRAGMA wal_checkpoint(TRUNCATE)` with GDPR physical erasure
     ([hot-backup-and-disk-reclamation-decisions.md](../../notes/production-readiness/hot-backup-and-disk-reclamation-decisions.md)).
3. **Coordinated WAL checkpoint & post-`drain()` growth bounds (`0.8.35` benchmark finding #2):**
   - In `0.8.35` Track 1 `scale-latency-10k`, uncheckpointed post-ingest WAL
     contributed to a `179.79 MiB` `fathomdb.sqlite*` footprint vs. `30.92 MiB`
     on a checkpointed `10k` fixture (`~6×` overhead).
   - Design and enforce a coordinated post-`drain()` / bulk-ingest WAL
     checkpoint policy (`PASSIVE` / `RESTART` / opt-in `ExplicitMaintenance`
     boundaries) that bounds steady-state `-wal` size while remaining strictly
     safe under active `open_readonly` and Stage 1 Litestream long-lived read
     transactions.

## Non-Goals

- **No Path B partitioned IVF-Flat index:** remains in post-1.0 backlog.
- **No Stage 2 multi-writer / logical delta sync (`PR-21` + `PR-19`):**
  remains in post-1.0 backlog.
- **No CPU embedder backend swaps (`ort` / int8 BGE) or multi-hop graph ranking
  changes:** placed in `0.8.38` ([0.8.38/scope.md](../0.8.38/scope.md)).
