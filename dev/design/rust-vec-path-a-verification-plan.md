---
title: Path A (and Path B) Vector Layer — Acceptance, V&V, and Equivalence Plan
status: PROPOSED
date: 2026-12-08
target_release: 0.8.36
blast_radius: fathomdb-vector-simd; fathomdb-engine; fathomdb-cli; fathomdb-inspector; REQ-011, REQ-025c, REQ-028b, REQ-028c, REQ-040, REQ-044, AC-027c, AC-027d, AC-050c, AC-072, AC-075, AC-080, SM-REQ-02, SM-REQ-07, SM-REQ-11, SM-REQ-12, D2-REQ-01, D2-REQ-02, D2-REQ-03, INS-04, INS-08.4, INS-09.3
---

# Path A Vector Layer — Acceptance, V&V, and Equivalence Plan

This plan defines how FathomDB uses upstream **`sqlite-vec`** (commit `04d28bd2`) and SQLite **`vec1`** (commit `18fddd4c`) reference scenarios as acceptance criteria, verification/validation (V&V) tests, and equivalence oracles when replacing `vec0` with **Path A** (packed SQLite `BLOB` tables + Rust SIMD exact scan, with optional `1-bit -> int8 (SQ8) -> f32` or future `RaBitQ`) and, later as needed, **Path B** (`IVF-Flat` over SQLite `BLOB`s). It traces directly to [rust-vec-path-a-design.md](rust-vec-path-a-design.md) § 0 (`REQ-011`, `REQ-025c`, `REQ-028b/c`, `REQ-040`, `REQ-044`, `AC-027c/d`, `AC-050c`, `AC-072`, `AC-075`, `AC-080`, `SM-REQ-02/07/11/12`, `D2-REQ-01/02/03`, and Inspector `INS-04`/`INS-08.4`/`INS-09.3`).

---

## 1. Reference Mapping: Upstream Suites → FathomDB Verification Layers

| Verification Domain | `sqlite-vec` Reference | SQLite `vec1` Reference | FathomDB Path A Acceptance & Test Target |
| --- | --- | --- | --- |
| **1. Kernel Math & Bit-Packing Equivalence** | `test-unit.c`, `correctness/test-correctness.py` | `vec1flat.test`, `vec1binary.test`, `vec1bqcos.test`, `vec1nan.test`, `vec1round.test` | `fathomdb-vector-simd` unit + `proptest` suites verifying AVX2/NEON vs. portable scalar vs. `f64` oracles (`quantize_binary`, Hamming, SQ8, `f32` L2/cosine) across dims `0..=2048` (non-32-byte tails), `NaN`/`±Inf`, zero-norm vectors, and tie-breaking (`PA-AC-01`). |
| **2. Pre-KNN Filtering & Partitioning** | `test-metadata.py`, `test-partition-keys.py`, `test-knn-distance-constraints.py`, `test-auxiliary.py` | `vec1meta.test`, `vec1meta2.test`, `vec1meta3.test`, `vec1limit.test` | Differential tests (`PA-AC-03`, `PA-AC-08`) running `SearchFilter` workloads (`scopes`, `kind`, `status`, `lifecycle` `0..=3`, `include_out_of_window` + strict `edge_fact` expiry, `created_after`, `k=0`, `> 8` `_fathomdb_vector_chunk_attrs` with sparse-key invariants) against `vec0` and Path A. |
| **3. Mutations, Rollback & Erasure** | `test-insert-delete.py`, `test-rescore-mutations.py` | `vec1delete.test`, `vec1update.test`, `vec1update2.test`, `vec1rollback.test`, `vec1rowid.test` | Transactional CRUD + `active_mask` bit-clear + bounded `compact_dead_chunks` + `VACUUM INTO` + `incremental_vacuum(N)` + `PRAGMA secure_delete = ON` GDPR canary tests (`PA-AC-04`, `PA-AC-07`, `PA-AC-08`) confirming zero ghost hits and zero residual deleted vector/status/SQ8/attr bytes on disk. |
| **4. Corruption & Fault Injection (Fail-Closed)** | `test-loadable.py` (error paths) | `vec1corrupt.test`, `vec1fault1..A.test`, `vec1intck.test`, `vec1intck2.test`, `vec1overflow.test` | Adversarial SQLite BLOB corruption tests across `_fathomdb_vector_{chunks,chunk_sq8,chunk_attrs,row_loc,f32}` + `SQLITE_FULL`/fault rollback tests asserting typed `PackedVecError`/`EngineError` (never panic/UB), plus `10_000`-unit resumable `doctor data-plane-integrity` (`PA-AC-05`). |
| **5. Rebuild, Migration & Legacy Compat** | `test-legacy-compat.py`, `test-rename.py` | `vec1rebuild.test`, `vec1alter.test`, `vec1growth.test` | `0.8.34`/`0.8.35` (`vec0`) → `0.8.36` (Path A) `fathomdb migrate` (CLI `legacy-vec0-migrate`) + `logical-export/v2` (`--reuse-vectors`) + `recover --rebuild-vectors` tests proving lossless cutover and deterministic rebuild from `canonical_nodes`/`canonical_edges`. |
| **6. Accuracy Upgrade (`SQ8` / `RaBitQ`)** | `test-rescore.py`, `test-ivf-quantization.py` | `vec1binary.test`, `vec1binary2.test`, `vec1bqcos.test` | Recall@10 equivalence & latency parity gate on `eu7` / `TC-5` real BGE + cached HDF5 corpora (`>= 0.90` floor; verify sibling `_fathomdb_vector_chunk_sq8` eliminates per-row SQ8 lookup overhead). |
| **7. Future Path B (`IVF-Flat`)** | `test-ivf.py`, `test-ivf-mutations.py`, `test-ivf-rename.py` | `vec1ivf.test`, `vec1train.test`, `vec1bucket.test`, `vec1_algo_test.c` | Post-1.0 backlog: centroid training stability, `nprobe` recall@10 vs. Path A exact scan, delete/insert churn without empty-bucket collapse, and selective-filter fallback to full scan. |

---

## 2. Execution Plan (Staged Gates for `0.8.36` Path A)

1. **Stage A — Differential Oracle Harness (`Slice 30`–`50`):**
   - Run the same corpus (`10k` synthetic + `eu7`/`TC-5` real BGE vectors) against both `vec0` and Path A `PackedVectorStore`, asserting bit-exact binary quantization & Hamming distance (`0` mismatches) and top-K `f32` L2 / cosine equivalence (`|d_rust - d_vec0| <= 1e-4`, identical top-K `rowid` sets up to exact boundary Hamming ties).
2. **Stage B — `vec1`-Style Corruption & Integrity Suite (`Slice 30`–`60`):**
   - Test fail-closed corruption detection directly against `_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_sq8`, `_fathomdb_vector_chunk_attrs`, `_fathomdb_vector_row_loc`, and `_fathomdb_vector_f32` (truncated BLOBs, non-zero trailing mask bits, widened zone maps, non-zeroed dead slots, orphan rows), verifying typed errors and resumable `doctor data-plane-integrity`.
3. **Stage C — Scale & Regression Gate (`Slice 60`, `AC-072` / `AC-075` / `E1`):**
   - Retain `AC-075` (`recall@10 >= 0.90` on real BGE) and `AC-072` (`10k` binding), verify `10k` DB+WAL footprint vs. `0.8.35`, and verify cached HDF5 (`nytimes-256-angular`, `yahoo-minilm-384-normalized`) `Bin1F32` and `Bin1Sq8F32` recall/latency baselines.
