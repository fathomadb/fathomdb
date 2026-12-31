---
title: FathomDB 0.8.40 — Slice 20 Review & Closeout Receipt
status: LANDED
target_release: 0.8.40
slice: 20
merge_sha: 351807569
date: 2026-12-31
---

# Slice 20 (`SUPERSEDED-VECTOR-HYGIENE-1H2`) — Review & Closeout Receipt

- **Merge commit on `dev/0.8.40`:** `351807569` (`slice/0.8.40-s20` commits `0dac38555`, `ab4043d73`, `ff4965d9b`, `2303c3eea`, `9a220ecec`, `e4182f736`, `9f19beb7f`, `0858038d8` `FIX-1`).
- **Scope delivered (`ADR #116`):** P0 `packed_vector/grouped.rs` recall & exact-`100k` boundary fixes; P1 `active_head_count` zone map + partial index across all 5 mutation paths (with Schema-42 fail-closed `chunks_table_has_active_head_count`, `verify_single_chunk_on_conn`, and `verify_integrity_chunked`); P3 default-on unchanged-body vector reuse with all 5 edge guards + `VisibilityCoalescingGuard` deltas; P2 opt-in `VectorRetentionMode::ActiveOnly` with pre-CUDA-claim validation on writable & `open_readonly`, unified terminalization across `vector_storage`/`projection_worker`/`projection_commit`, lifted-cap `BEGIN IMMEDIATE` compaction + `CompactReport.vector_chunks_compacted`, streaming `projection_rebuild` (with two-phase drain-then-freeze deadlock fix), `O(1)` `SoftFallback { branch: Vector }`, DPI & `logical-export/v2` parity; and per-chunk batched `backfill_node_vector_attrs`.

## Independent Review Ledger (`Full` Profile)

| Stage | Reviewer | Round 1 | Round 2 (`FIX-1`) |
| --- | --- | --- | --- |
| Plan Review | `pro` (`cc565b20`) | `REQUEST_CHANGES` (`6 P1`, `6 P2`) | **`APPROVE`** (`0 P1`, `0 P2`) |
| Code Review A (Vector/P0/P1/P3) | `pro` (`7788f312`) | `REQUEST_CHANGES` (`1 P1`, `5 P2`) | **`APPROVE`** (`0 P1`, `0 P2`) |
| Code Review B (ActiveOnly/Races/DPI/Compact) | `pro` (`1d27e12d`) | `REQUEST_CHANGES` (`1 P1`, `4 P2`) | **`APPROVE`** (`0 P1`, `0 P2`) |

## Uncontended `500k` Mixed-Chunk Matched Pair (`spike-s1` Footnote †)

`100,000` active + `500,000` superseded (`600,000` total, `384`-d `Bin1F32`, `16.7%` active mixed across all `2,344` chunks, `--release`, serialized under `flock /tmp/fathomdb-0.8.40-bench.lock`, warm `n = 30`, cold `n = 5` with `POSIX_FADV_DONTNEED` + fresh `open_readonly`):

| Variant | Chunks | DB Size (`MiB`) | `vector_only` Warm `p50/p95/p99` (ms) | `vector_only` Cold `p50/p95` (ms) | `f3_selective` Warm `p50/p95` (ms) | `f3_selective` Cold `p50` (ms) | `status` Miss (ms) | Oracle Diff vs `B0` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `B0` (full scan) | `2,344` | `1,418.5` | `27.61 / 31.34 / 32.23` | `479.11 / 484.06` | `36.54 / 38.02` | `608.90` | `3,932.3` | baseline |
| `P1 (idx)` | `2,344` | `1,418.5` | `41.74 / 56.89 / 72.13` | `593.50 / 609.39` | `48.58 / 57.67` | `731.90` | `4,387.2` | `0` rank, `0.0` diff |
| **`P2` (`ActiveOnly` + compact)** | **`403`** | **`351.2`** (`-75.2%`) | **`6.06 / 10.78 / 11.10`** (`4.56×` vs `B0`) | **`108.66 / 111.21`** (`4.41×` vs `B0`) | **`6.39 / 6.88`** (`5.72×` vs `B0`) | **`113.03`** (`5.39×` vs `B0`) | **`2,005.2`** (`1.96×`) | **`0` rank, `0.0` diff** |

`compact_offline(u32::MAX)` repacked `2,344 -> 403` chunks (`vector_chunks_compacted = 2,344`, `pages_reclaimed = 10,708`) in `1,627.5 ms`.

## Closeout Notes & Carry-Forwards

1. **ADR-107 grouped `include_superseded` contract:** Confirmed `collapse/mod.rs:46` intentionally preserves ADR-107's `EngineError::InvalidArgument` refusal for `CollapseOptions` + `include_superseded` (standard search uses `O(1)` `SoftFallback { branch: Vector }`). Reflect this explicitly in Slice `50`/`70` settings->behavior documentation.
2. **Holds & verification:** Zero schema changes (`fathomdb-schema/` untouched), zero new crates (`Cargo.lock` untouched), `dev/platform-capabilities.json` unchanged at `0.8.39`; full unfiltered `--lib` (`379/379` default, `403/403` all-features), `--workspace --no-run`, `866/866` nextest, `check-low-core-concurrency.sh` (2-core `3×11`), `cargo doc`, `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, rebuilt `.venv`, and `agent-verify.sh --tier=fast` all passed.
