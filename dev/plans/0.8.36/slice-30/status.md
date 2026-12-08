---
title: FathomDB 0.8.36 Slice 30 Status
status: COMPLETE
target_release: 0.8.36
slice: 30
date: 2026-12-08
---

# Slice 30 Status — `fathomdb-vector-simd` Promotion, `14`-Member Lockstep & Path A Packed Storage Foundation (`0.8.36`)

## Delivered

- **New publishable leaf crate `src/rust/crates/fathomdb-vector-simd/` (`R36-04`, `H2`, `S4-P1`, `S5-P4`):**
  - Pure-Rust, zero non-dev dependency crate (`publish = true`, byte-identical regular package-root `LICENSE`, `README.md`, full public-API docstrings) isolating all `#[cfg(target_arch)]` and `unsafe` AVX2/FMA (`x86_64`) and NEON (`aarch64`) intrinsics outside `fathomdb-engine`.
  - Implemented `quantize_binary_f32`, `quantize_binary_centered_f32`, `quantize_sq8` (asserting all inputs finite), `l2_distance_sq8_blob` (rejecting non-finite queries and corrupt headers cleanly), `hamming_distance_portable`, `hamming_distance`, `l2_squared_f32_portable`, `l2_distance_f32_portable`, `l2_distance_f32`, `l2_distance_f32_le_bytes`, and `cosine_distance_f32_le_bytes`.
  - Added `tests/simd_kernels.rs` (`12` tests including `proptest` across dims `1..=2048` directly comparing AVX2/NEON against `*_portable` and independent `f64` oracles, finite extremes, constant vectors, corrupt SQ8 blobs, and `#[should_panic]` boundary checks).
  - Retired `fathomdb-vector-proto` (not promoted to `dev/0.8.36`).
- **Engine Path A packed-`BLOB` storage foundation `src/rust/crates/fathomdb-engine/src/packed_vector/` (`R36-04`, `H1`, `H3`, `H5` / `S8-P1`, `S5-P5`, `TC-1664aac6`):**
  - Strictly `pub(crate)` internal module (`zero` public API expansion; `scripts/check-governed-surface-pin.sh` unchanged) registered in `dev/tools/module-boundary-policy.txt` (`reported packed_vector`, `reported packed_vector::tests`, `unparsed-macro` fingerprint `913e6c2c4c28af3d`).
  - Targets exact ratified Schema `41` production table/column names (`_fathomdb_embedder_profiles`, `_fathomdb_vector_chunks`, `_fathomdb_vector_chunk_sq8`, `_fathomdb_vector_chunk_attrs`, `_fathomdb_vector_row_loc`, `_fathomdb_vector_f32`; keyed by `vector_rowid` with no `UNIQUE(write_cursor)`), while keeping `fathomdb-schema` at Schema `40` until Slice 40 (`#[cfg(test)] init_test_schema` helper for standalone tests).
  - Implemented `DEFAULT_CHUNK_ROWS = 256`, `QuantMode::Bin1F32` default (zero rows in `_fathomdb_vector_chunk_sq8`), opt-in `QuantMode::Bin1Sq8F32` with chunk-grouped Phase-2 SQ8 rerank (`BitCandidate` carrying `(chunk_id, slot, chunk_row_count)` excluded from `(dist, rowid)` ordering), dynamic `_fathomdb_vector_chunk_attrs` (`> 8` `Filterable` attrs + all 4 sparse-key invariants across the `8 -> 9` mask-byte boundary), `update_attrs_for_rowid`, bounded `compact_dead_chunks(..., max_chunks)`, `&[f32]` internal query seam, `PRAGMA secure_delete = ON` dead-slot zeroing across chunks/SQ8/attrs, and `10_000`-unit resumable `verify_integrity_chunked`.
  - Added inline `packed_vector/tests.rs` (`PA-AC-01`..`PA-AC-09`, `9` tests including `10k` differential oracle vs. `sqlite-vec` `vec0`, GDPR byte canaries, `SQLITE_OPEN_READ_ONLY` MVCC, `VACUUM INTO`, and stateful `proptest`), preserving Slice 20's `90`-binary `fathomdb-engine` integration test target count.
- **Complete `14`-member workspace, lockfile, CI, and release contract lockstep (`S7-P3`, `S7-P4`):**
  - Updated `Cargo.toml`, root `Cargo.lock`, standalone `experiments/sdk_drivers/rust/Cargo.lock`, `AGENTS.md`, `README.md`, `src/rust/crates/fathomdb-engine/README.md`, `src/rust/crates/fathomdb-engine/tests/slice50_fuzz_regressions.rs`, `src/inspector/build.rs`, `dev/design/fathomdb-data-plane-architecture-v2.md` (`13 -> 14` only), and `dev/design/release.md`.
  - Regenerated `docs/generated/contributor-map.md` and `scripts/test-feature-matrix.toml`.
  - Updated `scripts/set-version.sh`, `scripts/tests/test_set_version.sh`, `scripts/tests/test_release_version_surfaces.sh`, `scripts/verify-release-gates.sh`, `scripts/check-license-consistency.sh`, `scripts/release/local-dry-run.sh`, `scripts/release/cargo-publish-if-new.sh`, and `scripts/tests/test_cargo_publish_if_new.sh`.
  - Wired `build-rust` leaf packaging + `publish-rust-t4b-vector-simd` OIDC tier in `.github/workflows/release.yml` and updated `scripts/check-release-contract-truth.py`, `scripts/check-cuda-release-contract.py`, `scripts/tests/test_release_workflow_scope.sh`, and `scripts/tests/test_actionlint_fixture.sh` in lockstep.
  - Wired `cargo test --locked -p fathomdb-vector-simd` into `.github/workflows/ci.yml` `native-artifact-runtime-validation` (`ubuntu-24.04-arm`, `macos-15`, `x86_64`).
- **ADR & Path A design docs promotion:**
  - Promoted accepted `dev/adr/ADR-0.8.36-path-a-vector-storage.md` and registered `#105` in `dev/adr/ADR-0.6.0-decision-index.md` (leaving `ADR-0.6.0-vector-index-location.md` `#13` frontmatter and `dev/design/vector.md` untouched until Slice 50).
  - Promoted `dev/design/rust-vec-path-a-design.md` and `dev/design/rust-vec-path-a-verification-plan.md` (production `_fathomdb_vector_*` names, commit-pinned upstream refs, zero dead links) registered as `"class": "proposal"` (`"future:0.8.36"`) in `dev/design/document-lifecycle.json`.

## Verification

- `cargo test --locked --offline -p fathomdb-vector-simd`: PASS (`12 passed`)
- `cargo test --locked --offline -p fathomdb-engine --lib packed_vector`: PASS (`9 passed`, including `10k` differential oracle vs. `vec0` and `proptest`)
- `cargo package --no-verify --allow-dirty --offline -p fathomdb-vector-simd`: PASS (`8 files, 54.2KiB`)
- `cargo test --locked --offline -p fathomdb-engine --features operator,test-hooks --test slice50_fuzz_regressions`: PASS (`7 passed`)
- `cargo test --locked --offline --manifest-path experiments/sdk_drivers/rust/Cargo.toml`: PASS (`10 passed`)
- `cargo clippy --workspace --all-targets --offline -- -D warnings && cargo fmt --check`: PASS
- `bash scripts/check-module-boundaries.sh`: PASS (`163 modules, 31 governed, 128 reviewed configurations`)
- `bash scripts/check-governed-surface-pin.sh`: PASS
- `bash scripts/check-license-consistency.sh`: PASS (`MIT`, including `fathomdb-vector-simd`)
- `python3 scripts/check-test-target-coverage.py`: PASS (`229 targets; 33 feature-complete only`)
- `bash scripts/tests/test_set_version.sh` & `bash scripts/tests/test_release_version_surfaces.sh`: PASS
- `bash scripts/tests/test_verify_release_gates.sh`: PASS
- `python3 scripts/check-release-contract-truth.py` & `python3 scripts/check-cuda-release-contract.py` & `bash scripts/tests/test_cuda_release_contract.sh`: PASS
- `bash scripts/tests/test_release_workflow_scope.sh`, `test_actionlint_fixture.sh`, `test_cargo_publish_if_new.sh`, `test_nextest_config_selectors.sh` (`226 binaries, 3655 static test paths`): PASS
- `actionlint -config-file .github/actionlint.yaml .github/workflows/ci.yml .github/workflows/release.yml`: PASS
- `python3 scripts/generate-public-docs.py --check`, `python3 scripts/check-public-doc-truth.py`, `bash scripts/agent-lint-md.sh`, `bash scripts/agent-lint.sh`: PASS (zero `check-dev-hygiene` warnings after removing `experiments/sdk_drivers/rust/target`)
