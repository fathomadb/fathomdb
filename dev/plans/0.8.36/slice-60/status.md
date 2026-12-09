---
title: FathomDB 0.8.36 Slice 60 Status — Harvested V&V, HDF5 Equivalence, 10k Footprint & Interface/Public Docs Lockstep
status: CLOSED
target_release: 0.8.36
slice: 60
date: 2026-12-09
---

# Slice 60 Status — Harvested V&V, HDF5 Equivalence, `10k` Footprint & Docs Lockstep (`0.8.36`)

## Summary

- **Plan:** [plan.md](plan.md)
- **Branch / Integration Checkout:** `dev/0.8.36` (`/mnt/data/worktrees/fathomdb-0.8.36`; paired with SDK/MCP/smoke remediation commit `4207a34f2`, Inspector compatibility commit `9ebc7c30f`, and rich upgrade-path suite `c032bc88d`; `@reviewer` `VERDICT: APPROVE` at `#70` and `#72`)
- **Host / Toolchain:** `AMD Ryzen Threadripper PRO 5945WX 12-Cores` (`24` threads, `AVX2` + `FMA`, Linux `x86_64`), `rustc 1.95.0 (59807616e 2026-04-14)`

## Deliverables Completed

### 1. Harvested `sqlite-vec` / SQLite `vec1` & Path A V&V Integration Suite

- Added `src/rust/crates/fathomdb-engine/tests/slice60_harvested_vector_vv.rs` (`8` integration `#[test]` functions including a 64-case `proptest` across `1..=1024` dimensions) and registered `slice60_harvested_vector_vv` (`required-features = ["test-hooks"]`) in `src/rust/crates/fathomdb-engine/Cargo.toml` (`scripts/check-test-target-coverage.py` green: `233` targets).
- **Coverage verified against real `fathomdb_engine::Engine` and `fathomdb_vector_simd`:**
  1. `harvested_sqlite_vec_unit_c_simd_portable_and_f64_oracle` & `harvested_simd_matches_portable_and_f64_oracle_proptest`: `test-unit.c` L2/cosine/Hamming/bit-quantization parity, odd dims (`1..=768` + `proptest` `1..=1024`), non-32-byte SIMD tails, zero-norm cosine (`None`), trailing unused bit zeroing, extreme finite `±2e38` `f64` overflow fallback, and malformed/non-finite SQ8 blob rejection.
  2. `harvested_sqlite_vec_legacy_insert_delete_metadata_and_constraints`: `legacy-v0.1.6` 4-d KNN ordering, `test-insert-delete.py` erase/search isolation, `test-metadata.py` exact distance ordering, and `test-knn-distance-constraints.py` `Filterable` property pre-KNN filtering.
  3. `harvested_vec1_flat_round_update_delete_nan_overflow_and_rollback`: `vec1round`, `vec1nan`/`vec1overflow` (finite `3e35 * i` + fail-closed `NaN`/`±Inf` rejection without table mutation), `vec1flat`, `vec1update` (supersession), `vec1delete` (delete-all + exact re-insert parity), and `vec1rollback`.
  4. `harvested_path_a_pre_knn_filtering_over_8_attrs_64kib_scopes_temporal_and_1pct_selectivity`: `10` (`> 8`) dynamic `Filterable` projections in `_fathomdb_vector_chunk_attrs`, `70 KiB` (`> 64 KiB` / `u16::MAX`) attribute value equality, multi-scope isolation, lifecycle (`Pending` + superseded `include_superseded`), validity window (`valid_as_of`), expired `edge_fact` exclusion under `include_out_of_window`, `k = 0` fail-closed `InvalidArgument`, and `1%` selectivity (`3 / 300` needles with worse unfiltered Hamming than all `297` distractors, proving non-starvation behind `TOP_K_BIT_CANDIDATES = 192`).
  5. `harvested_secure_delete_slot_zeroing_and_compact_dead_chunks`: immediate in-place zeroing of dead `bin_blob` slots under `PRAGMA secure_delete = ON`, bounded `compact_dead_chunks` repacking `4` half-dead chunks into `2` dense chunks (`0` dead slots) via `Engine::compact`, and on-disk GDPR canary byte scan proving zero surviving canary float bytes after `wal_checkpoint(TRUNCATE)` + `VACUUM`.
  6. `harvested_bin1_vs_bin1_sq8_equivalence_and_mean_pinning`: `300` anisotropic 64-d vectors (`>= MEAN_VEC_PIN_THRESHOLD = 256`), confirming automatic `mean_vec` pinning on both modes, `0` rows in `_fathomdb_vector_chunk_sq8` under default `Bin1F32` (`H1`), `1:1` sibling rows under `Bin1Sq8F32`, and `>= 0.90` Recall@10 parity vs. exact `f64` oracle.
  7. `harvested_vec1corrupt_vec1intck_adversarial_blob_corruption_fail_closed`: `7` adversarial SQLite BLOB corruptions across all `5` Path A tables (`_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_sq8`, `_fathomdb_vector_chunk_attrs`, `_fathomdb_vector_row_loc`, `_fathomdb_vector_f32`) proving fail-closed `EngineError` (zero panics/UB), `inspect_data_plane_integrity` detection (`--features operator`), and `vec1rebuild` recovery via `Engine::rebuild_vectors` + `drain()` back to `0` DPI findings.

### 2. Cached HDF5 Equivalence Verification (`MEAN_VEC_PIN_THRESHOLD = 256`, Release Mode)

Measured in release mode against read-only `/mnt/data/worktrees/hdf5-cache/bundles/` using production `PackedVectorStore` (`src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs`) and `fathomdb-vector-simd` (`AVX2/FMA`), pinning `mean_vec` from the first `256` normalized training vectors (`500` queries per dataset, `k = 10` vs. exact `/neighbors` ground truth):

| Dataset (`n_train × dim`) | Mode | `top_k_bit` | Recall@10 | p50 (ms) | p95 (ms) | p99 (ms) | QPS | `_chunk_sq8` rows |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `nytimes-256-angular` (`290,000 × 256`, cos max err `3.48e-8`) | `Bin1F32` (default `H1`) | `192` | `0.7900` | `10.91` | `18.04` | `21.01` | `80.0` | `0` |
| `nytimes-256-angular` | `Bin1F32` (default `H1`) | `500` | `0.8408` | `11.68` | `18.87` | `20.55` | `79.8` | `0` |
| `nytimes-256-angular` | `Bin1F32` (default `H1`) | `2000` | `0.9030` | `14.62` | `16.36` | `17.71` | `67.8` | `0` |
| `nytimes-256-angular` | `Bin1Sq8F32` (sibling SQ8) | `192` | `0.7900` | `12.70` | `18.67` | `21.41` | `75.5` | `1,133` |
| `nytimes-256-angular` | `Bin1Sq8F32` (sibling SQ8) | `500` | `0.8408` | `16.80` | `17.95` | `18.76` | `59.3` | `1,133` |
| `nytimes-256-angular` | `Bin1Sq8F32` (sibling SQ8) | `2000` | `0.9030` | `30.68` | `41.04` | `50.66` | `30.8` | `1,133` |
| `yahoo-minilm-384-normalized` (`677,305 × 384`, cos max err `1.63e-7`) | `Bin1F32` (default `H1`) | `192` | `0.9588` | `28.64` | `30.14` | `31.08` | `34.9` | `0` |
| `yahoo-minilm-384-normalized` | `Bin1F32` (default `H1`) | `500` | `0.9890` | `29.32` | `31.40` | `32.63` | `33.8` | `0` |
| `yahoo-minilm-384-normalized` | `Bin1F32` (default `H1`) | `2000` | `0.9984` | `33.96` | `36.47` | `37.33` | `29.1` | `0` |
| `yahoo-minilm-384-normalized` | `Bin1Sq8F32` (sibling SQ8) | `192` | `0.9588` | `32.47` | `33.94` | `34.46` | `30.6` | `2,646` |
| `yahoo-minilm-384-normalized` | `Bin1Sq8F32` (sibling SQ8) | `500` | `0.9890` | `39.56` | `41.31` | `41.59` | `25.2` | `2,646` |
| `yahoo-minilm-384-normalized` | `Bin1Sq8F32` (sibling SQ8) | `2000` | `0.9984` | `63.19` | `66.20` | `68.41` | `15.8` | `2,646` |

- **Ingest wall time:** `nytimes-256-angular` `2.94 s` (`Bin1F32`) / `3.14 s` (`Bin1Sq8F32`); `yahoo-minilm-384-normalized` `8.64 s` (`Bin1F32`) / `10.44 s` (`Bin1Sq8F32`).
- **Equivalence conclusion:** Sibling `_fathomdb_vector_chunk_sq8` (`Bin1Sq8F32`) matches `Bin1F32` Recall@10 identically (`0.0000` delta across all `6` sweeps on both datasets), confirming zero recall regression while validating `H1` (`Bin1F32` default yields lower latency and zero SQ8 storage overhead on warm page cache).

### 3. `10k` Path A DB+WAL Footprint Verification vs. `0.8.35` Baselines

Measured in release mode through real `fathomdb_engine::Engine` (`10,000` Track 1 / Track 4 structured `ProvenancedNodeV1` records, `384`-d unit embeddings, `scope` `Filterable` projection, `mean_vec_pinned = true`, `40` chunks):

| Configuration | Post-`drain()` DB+WAL+SHM (Track 1 equiv.) | Delta vs. `0.8.35` Track 1 (`179.79 MiB`) | Checkpointed steady-state DB (Track 4 equiv.) | Vacuumed DB | Ingest + `drain()` |
| --- | ---: | ---: | ---: | ---: | ---: |
| Path A `Bin1F32` (default `H1`, `0` SQ8 rows) | **`52.88 MiB`** (`36.62` DB + `16.20` WAL + `0.06` SHM) | **`-70.6%` (`3.40×` smaller)** | **`38.17 MiB`** (`0 B` WAL) | `37.43 MiB` | `3.72 s` |
| Path A `Bin1Sq8F32` (opt-in, `40` SQ8 rows) | **`56.62 MiB`** (`40.36` DB + `16.20` WAL + `0.06` SHM) | **`-68.5%` (`3.18×` smaller)** | **`42.04 MiB`** (`0 B` WAL) | `41.25 MiB` | `5.21 s` |

- Eliminating `sqlite-vec` per-row shadow churn reduces uncheckpointed post-`drain()` DB+WAL growth by **`126.91 MiB` (`-70.6%`)** compared to `0.8.35`'s `179.79 MiB` Track 1 baseline, while bounded WAL checkpoint policy remains scheduled for `0.8.37`. Checkpointed steady-state size (`38.17 MiB` vs. `0.8.35`'s `30.92 MiB` non-provenanced Track 4 fixture) reflects full Track 1 `ProvenancedNodeV1` provenance + `3` inline properties (`canonical_property_values`, `canonical_node_provenance`, `source_locators`) plus packed Path A tables.
- **Disposition of comparative Track 1 Path A vs. LanceDB / `vec0` re-run:** Satisfied for Slice 60 pre-release qualification by this `10k` Track 1 `Engine` footprint verification (`52.88 MiB`, `-70.6%`) plus the `290k`/`677k` cached HDF5 Recall@10 and latency measurements above; the full comparative multi-adapter Track 1 scoreboard re-run (LanceDB / `vec0` / SQLite+FTS5) is explicitly deferred to post-`0.8.36` / `0.8.37` WAL checkpointing once published `0.8.36` wheels are installed.

### 4. Interface Contracts, Public Docs, Package READMEs & `CHANGELOG.md` Lockstep

- **Interface contracts (`dev/interfaces/`):** Updated `mcp-tools.md` (`decision_policy_id?` on `actuate` and `put_latest_state`, compact text representation row, and budget enforcement boundary separating `max_tokens`-accepting tools `search`/`fetch`/`expand` from fixed-receipt/orientation tools `orient`/`feedback`/`actuate`/`put_latest_state`), `mcp.md` (`target_release: 0.8.36`, `roots[i].suffix` path-separator/`..` rejection, and `migration_refused` -> `fathomdb migrate` remedy), `contracts/errors.md` (`ADR-0.8.36 #105` `H2` `< 41` SDK `migrate=true -> IncompatibleSchemaVersionError` carve-out + Slice 52 `ErasureIncompleteError { stage: "physical_admission", detail }`), `contracts/projections.md` (Schema `41` Path A `> 8` `Filterable` projections), `contracts/graph-evidence.md` (Schema `39+` / `41`, Path A cosine), and `wire.md` (Schema `39+` / `41`).
- **Public docs, root README & package READMEs (`0.8.35` preserved as newest published release per `check-public-doc-truth.py`):** Removed false `sqlite-vec` bundling claims (`README.md`, `docs/getting-started/index.md`, `docs/concepts/index.md`, `docs/install/{rust,python,typescript}.md`, `docs/compatibility/index.md`), replaced removed `--rebuild-vec0` / stale `vec0` references with `--rebuild-vectors` and Path A `_fathomdb_vector_*` tables (`docs/operations/{index,erasure}.md`, `docs/guides/hybrid-search-filtering.md`, `docs/reference/{errors,cli,rust-api,python-api,typescript-api}.md`), added the TypeScript `stage === "physical_admission"` branch to `docs/reference/errors.md`, documented optional `decision_policy_id` in `docs/reference/mcp.md` and `docs/guides/mcp-server.md`, and aligned the `H2` `< 41` offline `fathomdb migrate` vs. SDK `migrate=True` carve-out across all core docs, reference docs, root `README.md`, and package READMEs (`src/python/README.md`, `src/python-cli/README.md`, `src/python-mcp/README.md`, `src/ts/README.md`, `src/rust/crates/fathomdb/README.md`, `src/rust/crates/fathomdb-sdk/README.md`).
- **`CHANGELOG.md`:** Verified zero stale `vec0` or `search_vector` claims in `## Unreleased` and recorded Slice 60 V&V, HDF5/footprint verification, and docs lockstep.

## Verification Evidence

- `cargo fmt --all -- --check`: PASS
- `cargo clippy --offline -p fathomdb-engine --all-targets -- -D warnings`: PASS
- `cargo clippy --offline -p fathomdb-engine --features "operator,migration-test-hooks,test-hooks,legacy-vec0-migrate" --all-targets -- -D warnings`: PASS
- `cargo test --offline -p fathomdb-engine --test slice60_harvested_vector_vv`: PASS (`8/8`)
- `cargo test --offline -p fathomdb-engine --features operator --test slice60_harvested_vector_vv`: PASS (`8/8`)
- `python3 scripts/check-test-target-coverage.py`: PASS (`233` targets)
- `python3 scripts/check-public-doc-truth.py`: PASS (`documentation target 0.8.35; newest published receipt 0.8.35`)
- `./scripts/agent-lint-docs.sh`: PASS
- `markdownlint-cli2`, `lint-plans-status.sh`, `lint-design-status.sh`, `lint-findings.sh`, `lint-plan-anchors.sh`, `check-release-state-views.sh`, `check-traceability-contracts.py`, `check-architecture-authority.py`, `check-design-lifecycle.py`, `check-agents-md-paths.py`, `lychee --offline --no-progress '**/*.md'`: ALL PASS (`0` errors)
