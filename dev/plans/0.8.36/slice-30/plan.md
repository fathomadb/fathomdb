---
title: FathomDB 0.8.36 Slice 30 Plan — fathomdb-vector-simd Promotion, 14-Member Lockstep & Path A Packed Storage Foundation
status: APPROVED
target_release: 0.8.36
slice: 30
date: 2026-12-08
---

# Slice 30 Plan — `fathomdb-vector-simd` Promotion, `14`-Member Lockstep & Path A Packed Storage Foundation (`0.8.36`)

## 1. Slice Prep — Goals, Non-Goals & Prerequisites

- **Goals (`R36-04`, `H1`, `H2`, `H3` table naming, `H5` / `S8-P1`, `S4-P1`, `S5-P4`, `S5-P5`, `S7-P3`, `S7-P4`, `TC-1664aac6`):**
  1. **Promote `src/rust/crates/fathomdb-vector-simd/` (`publish = true`, pure Rust, zero non-dev dependencies):**
     - Isolate all `#[cfg(target_arch)]` and `unsafe` AVX2/FMA (`x86_64`) and NEON (`aarch64`) intrinsics inside `fathomdb-vector-simd` so `fathomdb-engine`'s `module-boundary-gate` stays strictly architecture-neutral (`16/16` boundary rules intact).
     - Require `quantize_sq8` to reject non-finite inputs (`assert!(vec.iter().all(|v| v.is_finite()))`) so `NaN`/`±Inf` values never launder silently into valid-header SQ8 blobs, and require `l2_distance_sq8_blob` to reject non-finite queries (`None`).
     - Ship byte-identical regular package-root `LICENSE` (`MIT`), `README.md`, complete public-API docstrings (`AGENTS.md` § 6), and an in-crate integration test + `proptest` suite (`tests/simd_kernels.rs`) directly verifying AVX2/NEON against `*_portable` AND independent `f64` reference oracles across dimensions `1..=2048` (closing `S5-P4`'s `pa_ac_01b` AVX2-vs-AVX2 blind spot and adding SQ8/cosine `f64` oracle coverage).
     - Retire `fathomdb-vector-proto` (`H2`): do **not** add `fathomdb-vector-proto` to `dev/0.8.36`.
  2. **Implement Path A packed-`BLOB` storage primitives inside `fathomdb-engine` (`src/rust/crates/fathomdb-engine/src/packed_vector/`):**
     - Keep `packed_vector` strictly `pub(crate)` (zero public API expansion; zero `governed_surface` drift) and register `reported packed_vector` + `reported packed_vector::tests` in `dev/tools/module-boundary-policy.txt`.
     - Target the **exact ratified Schema `41` production table and column names (`H3`)** right from Slice 30 (using a `#[cfg(test)] init_test_schema` helper in standalone test connections without modifying `fathomdb-schema` Schema `40` until Slice 40) so Slices 40–50 plug straight in with zero table-name rewrite:
       - `_fathomdb_embedder_profiles` (`profile`, `name`, `revision`, `dimension`, `mean_vec`, `chunk_rows DEFAULT 256`, `quant_mode DEFAULT 'bin1_f32'`, `model_blob`) — unified profile/metadata authority (no `_proto_vec_meta` table).
       - `_fathomdb_vector_chunks` (packed `rowids_blob`, `bin_blob`, `active_mask`, `lifecycle_blob`, `valid_from_blob`, `valid_until_blob`, `created_at_blob`, `statuses_blob`, nullable `quant_factors_blob`, tight zone maps `min_valid_from`/`max_valid_until`/`min_created_at`/`max_created_at`, `DEFAULT_CHUNK_ROWS = 256` per `H5`).
       - **`_fathomdb_vector_chunk_sq8(chunk_id INTEGER PRIMARY KEY, sq8_blob BLOB NOT NULL)`** (`TC-1664aac6`, `H1`): populated **only** when `quant_mode == QuantMode::Bin1Sq8F32` (default `QuantMode::Bin1F32` leaves `_fathomdb_vector_chunk_sq8` completely empty, enforced by `verify_integrity_chunked`); fixed-stride `[row_count * (8 + dim)]` packed chunk BLOBs scanned by carrying `(chunk_id, slot, chunk_row_count)` on `BitCandidate` (excluded from `Ord`/`Eq`, which remain strictly `(dist, rowid)` for compaction-invariant deterministic tie-breaking) and grouping Phase-1 candidates by `chunk_id` (one B-tree read per touched chunk instead of per-candidate probes, validating `sq8_blob.len() == chunk_row_count * (8 + dim)` before slicing), with dead-slot zeroing under `PRAGMA secure_delete = ON`, compaction repacking, uncentered preservation across `set_mean_and_requantize` (which rewrites only `_fathomdb_vector_chunks.bin_blob`), and integrity verification.
       - **`_fathomdb_vector_chunk_attrs(chunk_id INTEGER NOT NULL, attr_key TEXT NOT NULL, values_blob BLOB NOT NULL, PRIMARY KEY (chunk_id, attr_key))`** (`H3`, `S5-P5`): packed `[presence_mask: row_count.div_ceil(8) bytes] + row_count * [u16 LE len, utf8 bytes]` supporting **`> 8` opt-in `Filterable` attributes** without altering `_fathomdb_vector_chunks` DDL, with four mandatory sparse-key invariants:
         1. *Late-appearing `attr_key`:* Introducing a new `attr_key` into an existing chunk `C` of `N > 0` rows (via tail-append or `update_attrs_for_rowid`) backfills all prior `N` slots as absent (`presence_mask` bit `0`, `u16 len = 0`) before writing the present slot(s).
         2. *Omitted existing `attr_key` on tail-append:* Tail-appending `M` rows to chunk `C` loads all existing `(C, attr_key)` rows and extends every untouched key with `M` absent slots, re-packing `presence_mask` whenever `(N + M).div_ceil(8) > N.div_ceil(8)` (including the `8 -> 9` mask-byte boundary).
         3. *Absent vs. empty string `""`:* Pre-KNN `attr_equals: ("k", "")` matches strictly `presence_mask` bit `== 1 && len == 0` and never matches absent/deleted slots (`bit == 0`); `verify_integrity_chunked` fails closed if any `bit == 0` slot has `len != 0`, if any dead slot has `bit != 0` or `len != 0`, or if any trailing padding bit in `presence_mask` (`>= row_count`) is non-zero.
         4. *Input validation:* Duplicate `attr_key` within a single item, empty `attr_key`, or `value.len() > u16::MAX` fails closed with `PackedVecError::InvalidInput` before mutating SQLite.
       - `_fathomdb_vector_row_loc(rowid INTEGER PRIMARY KEY, chunk_id, slot, created_at, status)` and `_fathomdb_vector_f32(rowid INTEGER PRIMARY KEY, embedding BLOB NOT NULL)` (no `sq8` column on `_fathomdb_vector_f32`; keyed strictly by `vector_rowid` with **no `UNIQUE(write_cursor)`** to preserve forward compatibility).
     - Preserve the **`&[f32]` internal query seam (`H5` / `S8-P1`)** reading metadata directly from `_fathomdb_embedder_profiles` without requiring a live `EmbedDispatcher`, plus **bounded incremental compaction** (`compact_dead_chunks(..., max_chunks: Option<usize>)`) and **bounded resumable integrity** (`verify_integrity_chunked(..., max_work_units <= 10_000)` starting at `i64::MIN`).
     - Port the full `PA-AC-01`..`PA-AC-07` acceptance suite + new `_fathomdb_vector_chunk_sq8` + `> 8` `_fathomdb_vector_chunk_attrs` (including all 4 sparse-key invariants) + differential `vec0` oracle + GDPR `secure_delete` canary + `SQLITE_OPEN_READ_ONLY` MVCC + `VACUUM INTO` + `proptest` round-trip tests into `packed_vector::tests` (inline unit test module — zero new standalone integration test binaries, preserving Slice 20's `90`-binary engine count!).
  3. **Execute complete `14`-member workspace, CI, and release contract lockstep (`S7-P3`, `S7-P4`):**
     - Update every hardcoded crate list, lockfile (root `Cargo.lock` AND standalone `experiments/sdk_drivers/rust/Cargo.lock`), Axis-W version surface, leaf-crate list, release workflow tier (`publish-rust-t4b-vector-simd` before `publish-rust-t5-engine`), `scripts/check-cuda-release-contract.py` (`PUBLISHING_JOBS`), `scripts/check-release-contract-truth.py` (`RELEASE_JOB_NEEDS` + `RECOVERY_ALLOWED_JOBS`), `scripts/tests/test_release_workflow_scope.sh` (explicit ordered tier tuple), `scripts/tests/test_actionlint_fixture.sh`, `ci.yml` `native-artifact-runtime-validation` (`cargo test --locked -p fathomdb-vector-simd` on `ubuntu-24.04-arm`, `macos-15`, and `x86_64`), `slice50_fuzz_regressions.rs` `shipping_crates`, `src/inspector/build.rs`, `AGENTS.md`, `README.md`, `docs/generated/contributor-map.md`, `scripts/test-feature-matrix.toml`, `dev/design/fathomdb-data-plane-architecture-v2.md` (crate count `13 -> 14` only), and `dev/design/release.md` in lockstep.
  4. **Ratify & promote Path A ADR and design docs (`S4-P1`, `S4-P7`):**
     - Promote `dev/adr/ADR-0.8.36-path-a-vector-storage.md` (`status: accepted`, ratified by HITL Gate 1 `H1`–`H5` on `2026-12-07`) and register `#105` in `dev/adr/ADR-0.6.0-decision-index.md` (keeping `ADR-0.6.0-vector-index-location.md` `#13` frontmatter at `status: accepted` until Slice 50 supersedes `dev/design/vector.md`).
     - Promote `dev/design/rust-vec-path-a-design.md` and `dev/design/rust-vec-path-a-verification-plan.md` updated to production `_fathomdb_embedder_profiles` / `_fathomdb_vector_*` naming (replacing the dead `../references/vector-tests/README.md` link with commit-pinned upstream references `sqlite-vec` `04d28bd2` / SQLite `vec1` `18fddd4c` and removing residual `_proto_vec_*` mentions), registered as `"class": "proposal"` in `dev/design/document-lifecycle.json` until Slice 50 cuts over and supersedes `dev/design/vector.md`.
- **Non-Goals (explicitly deferred to Slices 40–70):**
  - Do **not** bump `SCHEMA_VERSION` from `40` to `41`, alter `TABLE_MANIFEST` / `STEP_41_SQL`, or wire `PackedVectorStore` into live `Engine` write/search/erasure paths (Slices 40–50).
  - Do **not** feature-gate `sqlite-vec` behind `legacy-vec0-migrate` or modify `test_sqlite_dependency_contract.sh` (Slice 40).
  - Do **not** rename `--rebuild-vec0` / `CorruptionLocator::Vec0ShadowRow` (Slice 50).
  - Do **not** supersede `dev/design/vector.md` or alter `ADR-0.6.0-vector-index-location.md` frontmatter yet (Slice 50).
  - Do **not** claim Schema `41` is active in `dev/design/fathomdb-data-plane-architecture-v2.md` (update workspace crate count `13 -> 14` only).
  - Do **not** bump crate versions from `0.8.35` to `0.8.36` or create `release-state-0.8.36.json` / `STATUS-0.8.36.md` (Slice 70, after `v0.8.35` receipt lands on `origin/main`).
  - Do **not** execute crates.io `0.0.0-reserve` / OIDC binding yet (Slice 70 pre-tag HITL gate).
- **Prerequisites:** Phase 1 complete on `dev/0.8.36` (Slice 10 `a0ffea7d1`, Slice 20 `d8cdba101`, `carbon-med` remediation `db8bec726`).

## 2. Requirements & Acceptance Criteria

- **Requirement:** `R36-04` (Path A packed-`BLOB` storage primitives + published zero-dep AVX2/NEON/portable `fathomdb-vector-simd` + `14`-member workspace/release/CI lockstep + sibling `_fathomdb_vector_chunk_sq8` + dynamic `_fathomdb_vector_chunk_attrs`).
- **Acceptance criteria:**
  1. `cargo test --locked -p fathomdb-vector-simd` passes all unit, `#[should_panic]`, and `proptest` cases verifying:
     - `hamming_distance` == `hamming_distance_portable` across dims `0..=2048` (including non-multiple-of-8/16/32 tails).
     - `l2_distance_f32` and `l2_distance_f32_le_bytes` match **`l2_distance_f32_portable`** and an independent `f64` oracle across dims `0..=2048` and finite extreme inputs (`±1e20`).
     - `quantize_sq8` panics on `NaN`/`±Inf` inputs (`#[should_panic]`), and `quantize_sq8` + `l2_distance_sq8_blob` match an independent `f64` oracle across dims `1..=2048`, constant vectors, `±2e38` finite extremes, and reject non-finite/negative-scale/bad-length blobs and non-finite queries (`None`).
     - `cosine_distance_f32_le_bytes` matches an `f64` oracle, returns `None` on zero-norm and non-finite inputs, and clamps to `[0.0, 2.0]`.
  2. `cargo test --locked -p fathomdb-engine --lib packed_vector` passes all Path A storage tests:
     - Differential oracle vs. `sqlite-vec` `vec0` across `10k` synthetic rows (`mean_vec` centering, `scopes`, `kind`, `status`, `lifecycle` `0..=3`, `include_out_of_window` with strict `edge_fact` expiry, `created_after`, `k = 0`).
     - Sibling `_fathomdb_vector_chunk_sq8` (`TC-1664aac6`, `H1`): empty under default `Bin1F32` (and `verify_integrity_chunked` rejects stray SQ8 rows under `Bin1F32`); populated on tail-append & new chunks under `Bin1Sq8F32`; chunk-grouped SQ8 Phase-2 rerank (via `(chunk_id, slot, chunk_row_count)` on `BitCandidate`) validates `sq8_blob.len() == chunk_row_count * (8 + dim)` and matches per-row SQ8 rerank deterministically; `set_mean_and_requantize` rewrites `bin_blob` only and keeps SQ8 uncentered; `delete_rowid` zeros dead SQ8 slots + `PRAGMA secure_delete = ON` byte canary passes; `compact_dead_chunks` repacks SQ8 blobs and removes retired chunk SQ8 rows; `verify_integrity_chunked` catches missing/extra/corrupt/unzeroed chunk SQ8 rows.
     - Dynamic `_fathomdb_vector_chunk_attrs` (`H3`, `S5-P5`): supports **`12` concurrent `Filterable` attributes (`> 8`)**, pre-KNN equality filtering (including multi-attr conjunctions), late-appearing `attr_key` backfill on both tail-append and `update_attrs_for_rowid`, omitted existing `attr_key` extension across the `8 -> 9` mask-byte boundary, strict `""` (present empty) vs. absent/deleted distinction, fail-closed rejection (`PackedVecError::InvalidInput`) of duplicate `attr_key` / empty `attr_key` / `value.len() > 65535`, `delete_rowid` PII zeroing + `PRAGMA secure_delete = ON` byte canary, `compact_dead_chunks` carry-over & empty-attr pruning, and `verify_integrity_chunked` detection of orphan/truncated/non-zeroed/bad-mask/non-UTF8/absent-non-zero-len attr blobs.
     - Fail-closed corruption (`row_count` bounds, `active_mask` trailing bits, widened zone maps, non-zeroed dead slots, orphan `row_loc`/`f32`, `chunk_id <= 0`), fail-closed non-finite input rejection (`PackedVecError::NonFiniteInput`), resumable `verify_integrity_chunked` (`<= 10_000` units), bounded `compact_dead_chunks(..., Some(max_chunks))`, `SQLITE_OPEN_READ_ONLY` MVCC snapshot isolation, `VACUUM INTO`, and `proptest` stateful round-trip invariants.
  3. Complete `14`-member workspace & release contract lockstep passes every gate:
     - `scripts/check-module-boundaries.sh`
     - `scripts/check-license-consistency.sh` (verifies `fathomdb-vector-simd` ships byte-identical `LICENSE` via `cargo package --list`)
     - `cargo package --no-verify -p fathomdb-vector-simd`
     - `cargo test --locked --manifest-path experiments/sdk_drivers/rust/Cargo.toml`
     - `python3 scripts/check-test-target-coverage.py`
     - `python3 scripts/generate-public-docs.py --check` & `python3 scripts/check-public-doc-truth.py`
     - `bash scripts/tests/test_set_version.sh` & `bash scripts/tests/test_release_version_surfaces.sh`
     - `bash scripts/verify-release-gates.sh`
     - `python3 scripts/check-release-contract-truth.py`
     - `python3 scripts/check-cuda-release-contract.py` & `bash scripts/tests/test_cuda_release_contract.sh`
     - `bash scripts/tests/test_release_workflow_scope.sh` & `bash scripts/tests/test_actionlint_fixture.sh` & `bash scripts/tests/test_cargo_publish_if_new.sh`
     - `actionlint -config-file .github/actionlint.yaml .github/workflows/ci.yml .github/workflows/release.yml`
     - `bash scripts/agent-lint-md.sh` (including `check-design-lifecycle.py`, `check-agents-md-paths.py`, `lychee`)
     - `bash scripts/agent-lint.sh` & `cargo test --locked -p fathomdb-engine --test slice50_fuzz_regressions` & `scripts/tests/test_nextest_config_selectors.sh`

## 3. Exact File-by-File Implementation Plan

### 3.1 New Publishable Leaf Crate (`src/rust/crates/fathomdb-vector-simd/`)

- `src/rust/crates/fathomdb-vector-simd/Cargo.toml`: `publish = true` (explicit or omitted default), `version/edition/license/repository/rust-version.workspace = true`, `readme = "README.md"`, zero `[dependencies]`, `proptest = "1"` under `[dev-dependencies]`.
- `src/rust/crates/fathomdb-vector-simd/LICENSE`: regular byte-identical copy of repo-root `LICENSE`.
- `src/rust/crates/fathomdb-vector-simd/README.md`: concise crate contract and usage overview.
- `src/rust/crates/fathomdb-vector-simd/src/lib.rs`:
  - `quantize_binary_f32`, `quantize_binary_centered_f32`, `quantize_sq8` (asserting all inputs finite), `l2_distance_sq8_blob` (rejecting non-finite queries and corrupt headers cleanly with `None`), `hamming_distance_portable`, `hamming_distance`, `l2_squared_f32_portable`, `l2_distance_f32_portable` (with `f64` overflow fallback), `l2_distance_f32`, `l2_distance_f32_le_bytes`, `cosine_distance_f32_le_bytes`.
  - Complete rustdoc contracts on every `pub fn`.
- `src/rust/crates/fathomdb-vector-simd/tests/simd_kernels.rs`: unit, `#[should_panic]` (including `quantize_sq8` `NaN`/`±Inf` and length mismatches), and `proptest` suites covering AVX2/NEON vs. portable, SQ8/cosine `f64` oracles, dims `0..=2048`, tails, and extremes.

### 3.2 Engine Path A Packed Storage Module (`src/rust/crates/fathomdb-engine/`)

- `src/rust/crates/fathomdb-engine/Cargo.toml`: add `fathomdb-vector-simd.workspace = true` under `[dependencies]`.
- `src/rust/crates/fathomdb-engine/src/lib.rs`: declare `#[allow(dead_code)] mod packed_vector;` (strictly internal until Slices 40–50 wire callers; zero `pub` items).
- `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs` + `src/rust/crates/fathomdb-engine/src/packed_vector/tests.rs`:
  - `pub(crate) const DEFAULT_CHUNK_ROWS: usize = 256;`
  - `pub(crate) const MAX_INTEGRITY_WORK_UNITS: usize = 10_000;`
  - `pub(crate) const PATH_A_TABLES_DDL: &str` (creating `_fathomdb_vector_{chunks,chunk_attrs,chunk_sq8,row_loc,f32}` + both chunk indexes).
  - `#[cfg(test)] pub(crate) fn init_test_schema(conn, dim, chunk_rows, quant_mode)`: test-only bootstrap helper creating `_fathomdb_embedder_profiles` with Schema-41 columns (`profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode, model_blob`) + `PATH_A_TABLES_DDL` in standalone test connections without modifying `fathomdb-schema` (`SCHEMA_VERSION = 40`).
  - `pub(crate) enum QuantMode { Bin1F32, Bin1Sq8F32 }` (`Default` = `Bin1F32`).
  - `pub(crate) enum PackedVecError { InvalidDimension, InvalidInput, NonFiniteInput, DimensionMismatch, DuplicateRowId, NotFound, CorruptMeta, CorruptChunk, CorruptEmbedding, Sqlite }` (typed fail-closed errors; no panics on corrupt SQLite data).
  - `pub(crate) struct BitCandidate { pub dist: u32, pub rowid: i64, pub chunk_id: i64, pub slot: usize, pub chunk_row_count: usize }` with custom `Eq`/`PartialEq`/`Ord`/`PartialOrd` comparing **strictly `(dist, rowid)`** so Phase-1 tie-breaking is deterministic and independent of compaction chunk layout while Phase-2 SQ8 rerank groups by `chunk_id` with zero extra `_fathomdb_vector_row_loc` lookups and checks `sq8_blob.len() == chunk_row_count * (8 + dim)` before slicing.
  - `pub(crate) struct PackedVecItem<'a>` (includes `attrs: &'a [(&'a str, &'a str)]`).
  - `pub(crate) struct PackedSearchFilter<'a>` (includes `attr_equals: &'a [(&'a str, &'a str)]`, `scopes`, `kind`, `source_type`, `status`, `edge_now`, `include_out_of_window`, `include_inactive`, `include_superseded`, `created_after`).
  - `pub(crate) struct PackedVectorStore` methods:
    - `load_meta(conn)` (reads `dimension, chunk_rows, quant_mode, mean_vec` from `_fathomdb_embedder_profiles WHERE profile = 'default'`).
    - `get_point_metadata(tx, rowid)`
    - `set_mean_and_requantize(tx, mean)` (updates `mean_vec` and rewrites `_fathomdb_vector_chunks.bin_blob` only; leaves `_fathomdb_vector_chunk_sq8` uncentered).
    - `upsert_batch_with_source_type(tx, scope, kind, source_type, items)` (validates finite vectors, lifecycle `0..=3`, status `<= u16::MAX`, unique `rowid`, unique non-empty `attr_key` with value `<= u16::MAX`; handles tail-append + new chunks across `chunks`, optional `chunk_sq8`, `chunk_attrs` [including late-key backfill + omitted-key extension across mask-byte boundaries], `row_loc`, `f32`).
    - `update_eligibility_for_rowid(tx, rowid, lifecycle, valid_from, valid_until)`
    - `update_attrs_for_rowid(tx, rowid, attrs)` (validates unique non-empty `attr_key` and value `<= u16::MAX`; updates existing keys, backfills late-appearing keys across prior `row_count` slots, and clears omitted keys for that slot, pruning attr rows with zero remaining present slots).
    - `delete_rowid(tx, rowid)` (zeros slots in `chunks`, `chunk_sq8`, and `chunk_attrs`; drops chunk + sibling `chunk_sq8`/`chunk_attrs` rows when `new_live == 0`).
    - `compact_dead_chunks(tx, min_dead_num, min_dead_den, max_chunks: Option<usize>)` (repacks live slots across `chunks`, `chunk_sq8`, and `chunk_attrs`; drops empty attr rows on repacked chunks; bounded by `max_chunks`).
    - `search_filtered_with_explain(tx, filter, query_f32: &[f32], top_k_bit, final_limit, explain_cosine)` (pre-KNN metadata + `_fathomdb_vector_chunk_attrs` filtering distinguishing present `""` from absent + SIMD Hamming + chunk-grouped `_fathomdb_vector_chunk_sq8` rerank under `Bin1Sq8F32` + exact `f32` L2/cosine).
    - `score_preselected_rowids(tx, rowids, query_f32: &[f32], final_limit, explain_cosine)`
    - `verify_integrity(tx)` & `verify_integrity_chunked(tx, after_chunk_id, max_work_units)` (validates all 5 tables + bijection + tight zone maps + dead-slot zeroing across `chunks`, `chunk_sq8` [0 rows under `Bin1F32`; exact chunk bijection + bit-exact SQ8 under `Bin1Sq8F32`], and `chunk_attrs` [no orphans, zero trailing mask bits, `bit == 0 => len == 0`, valid UTF-8, dead slots cleared]).
  - `#[cfg(test)] mod tests;` in `src/rust/crates/fathomdb-engine/src/packed_vector/tests.rs` (full `PA-AC-01`..`PA-AC-07`, `_fathomdb_vector_chunk_sq8`, `> 8` `_fathomdb_vector_chunk_attrs` + all 4 sparse-key invariants, bounded compaction, GDPR `secure_delete` canaries, `proptest` stateful round-trip).
- `dev/tools/module-boundary-policy.txt`: add `reported packed_vector`, `reported packed_vector::tests`, and `unparsed-macro packed_vector::tests <module> proptest <hash>` (verified by `scripts/check-module-boundaries.sh`).

### 3.3 Complete `14`-Member Workspace, CI & Release Lockstep

1. `Cargo.toml`, root `Cargo.lock`, AND standalone `experiments/sdk_drivers/rust/Cargo.lock`: add `"src/rust/crates/fathomdb-vector-simd"` to `[workspace].members`, add `fathomdb-vector-simd = { path = "src/rust/crates/fathomdb-vector-simd", version = "0.8.35" }` to `[workspace.dependencies]`, and refresh both lockfiles cleanly.
2. `AGENTS.md`: update `13 crates: 12 under src/rust/crates/` -> `14 crates: 13 under src/rust/crates/` (including `fathomdb-vector-simd`) and add `fathomdb-vector-simd` to the `proptest` dev-dep list.
3. `README.md`: update `13 Rust workspace members` -> `14 Rust workspace members`.
4. `docs/generated/contributor-map.md`: regenerate via `python3 scripts/generate-public-docs.py --write`.
5. `scripts/test-feature-matrix.toml`: regenerate via `python3 scripts/lib/test_targets.py --write-matrix` (adds `fathomdb-vector-simd` `features = []` entry for `tests/simd_kernels.rs`).
6. `scripts/set-version.sh`, `scripts/tests/test_set_version.sh` (both Axis-W arrays at lines `253` and `530`), `scripts/tests/test_release_version_surfaces.sh`: add `fathomdb-vector-simd` to Axis-W `Cargo.lock` and `[workspace.dependencies]` lists.
7. `scripts/verify-release-gates.sh` (`PUBLISHABLE_CRATES`) & `scripts/check-license-consistency.sh` (header comment publishable crate count).
8. `.github/workflows/release.yml`:
   - In `build-rust` (updating comment `three leaf crates` -> `four leaf crates`), add `cargo package --no-verify -p fathomdb-vector-simd`.
   - Add `publish-rust-t4b-vector-simd` (`needs: publish-rust-t4-embedder`, OIDC `crates-io-auth-action`, `cargo-publish-if-new.sh`, `wait-for-crate-version.sh`, matching `t4`/`t5` recovery-allowed `if:` condition), and update `publish-rust-t5-engine` to depend on `publish-rust-t4b-vector-simd`.
9. Release contract gates in lockstep:
   - `scripts/check-release-contract-truth.py`: add `"publish-rust-t4b-vector-simd"` to `RELEASE_JOB_NEEDS` (updating `publish-rust-t5-engine`) AND to `RECOVERY_ALLOWED_JOBS`.
   - `scripts/check-cuda-release-contract.py`: add `"publish-rust-t4b-vector-simd"` to `PUBLISHING_JOBS`.
   - `scripts/tests/test_release_workflow_scope.sh`: replace numeric `enumerate(..., start=1)` at lines `194-196` with an explicit ordered tuple including `"publish-rust-t4b-vector-simd"`.
   - `scripts/tests/test_actionlint_fixture.sh`: add `'t4b-vector-simd:fathomdb-vector-simd'` and `publish-rust-t4b-vector-simd` to both loops.
10. `scripts/release/local-dry-run.sh` (`LEAVES` + header comments `three` -> `four`), `scripts/release/cargo-publish-if-new.sh` (comments), `scripts/tests/test_cargo_publish_if_new.sh` (`leaf_crate` loop): add `fathomdb-vector-simd`.
11. `.github/workflows/ci.yml`: add `cargo test --locked -p fathomdb-vector-simd` in `native-artifact-runtime-validation` (`Execute target-native Rust SDK and build CLI`, exercising `ubuntu-24.04-arm`, `macos-15`, and `x86_64`).
12. `src/rust/crates/fathomdb-engine/tests/slice50_fuzz_regressions.rs`: add `"fathomdb-vector-simd"` to `shipping_crates`.
13. `src/inspector/build.rs`: add `"../rust/crates/fathomdb-vector-simd/src"` to watched sibling crate dirs.
14. `src/rust/crates/fathomdb-engine/README.md`: add `fathomdb-vector-simd` to `Related crates`.
15. `dev/design/fathomdb-data-plane-architecture-v2.md` (workspace crate count `13 -> 14` only; do not claim Schema `41` is active yet) & `dev/design/release.md` (Axis W list + publish tier table `T4b`).

### 3.4 ADR & Design Docs Promotion

- `dev/adr/ADR-0.8.36-path-a-vector-storage.md` (`status: accepted`, HITL Gate 1 `2026-12-07` `H1`–`H5`).
- `dev/adr/ADR-0.6.0-decision-index.md`: add row `#105` for `ADR-0.8.36-path-a-vector-storage.md` (amends `#11b`; supersedes `#3` and `vec0` placement in `#13` at `0.8.36` Phase 2; leave `ADR-0.6.0-vector-index-location.md` `#13` frontmatter at `status: accepted` until Slice 50 supersedes `dev/design/vector.md`).
- `dev/design/rust-vec-path-a-design.md` & `dev/design/rust-vec-path-a-verification-plan.md`: promoted with production `_fathomdb_embedder_profiles` / `_fathomdb_vector_*` schema naming (replacing the dead `../references/vector-tests/README.md` link with commit-pinned upstream references `sqlite-vec` `04d28bd2` and SQLite `vec1` `18fddd4c`, and updating line `35` from `_proto_vec_*` to `_fathomdb_vector_*`), registered as `"class": "proposal"` in `dev/design/document-lifecycle.json` (leaving `dev/design/vector.md` as `"maintained"` until Slice 50).

## 4. TDD Execution Order (RED → GREEN → Refactor)

1. **Scaffold crate & RED SIMD tests:** Create `fathomdb-vector-simd` skeleton with stubbed kernels and write `tests/simd_kernels.rs` first (including `quantize_sq8` non-finite `#[should_panic]`, portable-vs-SIMD L2/Hamming, SQ8/cosine `f64` oracles); verify RED (`cargo test -p fathomdb-vector-simd` fails).
2. **GREEN SIMD kernels:** Implement AVX2/FMA, NEON, and portable kernels in `fathomdb-vector-simd/src/lib.rs`; verify GREEN (`cargo test --locked -p fathomdb-vector-simd`).
3. **RED `packed_vector` tests:** Scaffold `packed_vector` types/signatures in `fathomdb-engine` and write `packed_vector/tests.rs` (including sibling `_fathomdb_vector_chunk_sq8`, `> 8` `_fathomdb_vector_chunk_attrs` + all 4 sparse-key invariants across the `8 -> 9` mask-byte boundary, bounded `compact_dead_chunks`, GDPR `secure_delete` canaries, differential oracle vs. `vec0`, and `proptest`); verify RED.
4. **GREEN `packed_vector` implementation:** Implement `PackedVectorStore` across `_fathomdb_embedder_profiles` + all 5 `_fathomdb_vector_*` tables; verify GREEN (`cargo test --locked -p fathomdb-engine --lib packed_vector`).
5. **Lockstep & Docs:** Apply all `14`-member workspace, lockfile (`Cargo.lock` + `experiments/sdk_drivers/rust/Cargo.lock`), CI, release workflow, ADR, and design-doc updates; regenerate `docs/generated/contributor-map.md` and `scripts/test-feature-matrix.toml`; update `dev/tools/module-boundary-policy.txt`.
6. **Full Verification & Adversarial Diff Review:** Run all gates in § 2, obtain independent read-only adversarial diff review (`VERDICT: APPROVE`), record `dev/plans/0.8.36/slice-30/status.md`, and commit cleanly on `dev/0.8.36`.
