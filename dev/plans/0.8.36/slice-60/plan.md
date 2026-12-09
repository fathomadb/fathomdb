---
title: FathomDB 0.8.36 Slice 60 Plan — Harvested V&V, HDF5 Equivalence, 10k Footprint & Interface/Public Docs Lockstep
status: APPROVED
target_release: 0.8.36
slice: 60
date: 2026-12-09
---

# Slice 60 Plan — Harvested V&V, HDF5 Equivalence, `10k` Footprint & Docs Lockstep (`0.8.36`)

## 1. Goals (`R36-04`, `R36-06`, `R36-07`)

1. **Harvested `sqlite-vec` / SQLite `vec1` & Path A V&V Integration Suite (`fathomdb-engine`):**
   - Port harvested `sqlite-vec` (`test-unit.c`, `legacy-v0.1.6`, `test-insert-delete.py`,
     `test-metadata.py`, `test-knn-distance-constraints.py`, `test-rescore*.py`) and
     SQLite `vec1` (`vec1flat`, `vec1binary`, `vec1nan`, `vec1round`, `vec1delete`,
     `vec1update`, `vec1rollback`, `vec1corrupt`, `vec1intck`, `vec1overflow`,
     `vec1rebuild`) scenarios into
     `src/rust/crates/fathomdb-engine/tests/slice60_harvested_vector_vv.rs` targeting
     real `fathomdb_engine::Engine` and `fathomdb_vector_simd`.
   - Prove SIMD vs. portable vs. exact `f64` oracle parity (including `proptest` across
     `1..=1024` dimensions, odd dims, non-32-byte tails, zero-norm cosine, extreme finite
     values, and `NaN`/`±Inf` fail-closed guards).
   - Prove Path A pre-KNN filtering (`> 8` `Filterable` attributes in
     `_fathomdb_vector_chunk_attrs`, `> 64 KiB` attribute values, multi-scope isolation,
     lifecycle/supersession, validity window, expired `edge_fact`, `k = 0`, and `1%`
     selectivity without `TOP_K_BIT_CANDIDATES` starvation), `PRAGMA secure_delete = ON`
     slot zeroing + bounded `compact_dead_chunks`, `MEAN_VEC_PIN_THRESHOLD = 256` pinning,
     and `Bin1F32` vs. `Bin1Sq8F32` equivalence.
   - Prove fail-closed `EngineError` (zero panics/UB) plus `inspect_data_plane_integrity`
     detection and `Engine::rebuild_vectors` recovery across adversarial BLOB corruptions
     covering all `5` Path A vector tables (`_fathomdb_vector_chunks`,
     `_fathomdb_vector_chunk_sq8`, `_fathomdb_vector_chunk_attrs`,
     `_fathomdb_vector_row_loc`, `_fathomdb_vector_f32`).
   - Register `slice60_harvested_vector_vv` cleanly in `fathomdb-engine/Cargo.toml`
     keeping `scripts/check-test-target-coverage.py` green.
2. **Cached HDF5 Equivalence & `10k` DB+WAL Footprint Verification:**
   - Measure `Bin1F32` (default `H1`) and `Bin1Sq8F32` (sibling
     `_fathomdb_vector_chunk_sq8`) Recall@10 vs. exact `f32` ground truth plus `p50`/`p95`/
     `p99` query latency against cached HDF5 bundles (`nytimes-256-angular` 290k × 256-d
     and `yahoo-minilm-384-normalized` 677k × 384-d) using production
     `PackedVectorStore` + `fathomdb_vector_simd` with `MEAN_VEC_PIN_THRESHOLD = 256`.
   - Measure real `10k`-record Path A `Engine` DB+WAL footprint (384-d embeddings,
     Track 1/Track 4 provenanced record layout) for both post-`drain()` uncheckpointed
     and checkpointed steady-state files vs. `0.8.35`'s `179.79 MiB` Track 1 / `30.92 MiB`
     Track 4 baselines.
3. **Full Interface Contracts, Public Docs, Package READMEs & `CHANGELOG.md` Lockstep:**
   - Update `dev/interfaces/{mcp,mcp-tools,wire}.md` and
     `dev/interfaces/contracts/{errors,projections,graph-evidence}.md` for Schema `41`
     Path A, `ADR-0.8.36 #105` `H2` carve-out, `Slice 52` `physical_admission`,
     `> 8` `Filterable` projections, and `decision_policy_id` / compact text rendering on
     `actuate` / `put_latest_state`.
   - Remove false `sqlite-vec` bundling, removed `--rebuild-vec0`, stale `vec0`, and `H2`
     migration contradictions across `docs/install/{rust,python,typescript}.md`,
     `docs/reference/{errors,cli,rust-api,rust-sdk,python-api,typescript-api,mcp}.md`,
     `docs/operations/erasure.md`, `docs/guides/mcp-server.md`,
     `docs/compatibility/index.md`, and package READMEs while keeping
     `scripts/check-public-doc-truth.py` 100% green (`0.8.35` remains the newest
     published release until Slice 70 bumps versions).
   - Verify `CHANGELOG.md` `## Unreleased` accurately reflects Slice 60 with zero stale
     `vec0` or `search_vector` claims.

## 2. Non-Goals & Explicit Scope Dispositions

- SDK/MCP/smoke script code edits handled in the parallel Slice 60 remediation worktree.
- **Comparative Track 1 multi-adapter scoreboard re-run (Path A vs. LanceDB / `vec0`):**
  For Slice 60 pre-release qualification, Path A storage and recall/latency equivalence are
  satisfied directly by the `10k` Track 1 `Engine` DB+WAL footprint check (`-70.6%` vs.
  `0.8.35`) and the `290k` / `677k` cached HDF5 equivalence measurements. A full
  comparative multi-adapter Track 1 scoreboard re-run against LanceDB and `vec0` is
  explicitly deferred to post-`0.8.36` / `0.8.37` (paired with `0.8.37` bounded WAL
  checkpointing once published `0.8.36` wheels are installed).
- Bumping workspace versions to `0.8.36` or activating `release-state-0.8.36.json`
  (Slice 70).

## 3. Verification Gates

1. `cargo fmt --all -- --check` and `cargo clippy -p fathomdb-engine --all-targets -- -D warnings`
   (default and `--features "operator,migration-test-hooks,test-hooks,legacy-vec0-migrate"`).
2. `cargo test -p fathomdb-engine --test slice60_harvested_vector_vv` (default and
   `--features operator`).
3. `python3 scripts/check-test-target-coverage.py` and
   `python3 scripts/check-public-doc-truth.py`.
4. `./scripts/agent-lint-docs.sh`, `markdownlint-cli2`, all repo doc governance linters
   (`lint-plans-status`, `lint-design-status`, `lint-findings`, `lint-plan-anchors`,
   `check-release-state-views`, `check-traceability-contracts`,
   `check-architecture-authority`, `check-design-lifecycle`, `check-agents-md-paths`),
   and `lychee --offline --no-progress '**/*.md'`.
