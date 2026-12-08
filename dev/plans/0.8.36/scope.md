---
title: FathomDB 0.8.36 release scope — repo cleanup, Rust test consolidation, targeted fixes & Path A Rust vector storage
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# FathomDB `0.8.36` Release Scope

## Theme

Public release (`Full` ceremony profile, Schema `40 -> 41`) executed in two
ordered phases on `dev/0.8.36`:

1. **Phase 1 — Repo cleanup, Rust test-binary consolidation & targeted fixes:**
   Consolidate remaining standalone `src/rust/crates/fathomdb-engine/tests/*.rs`
   integration-test binaries (`83` standalone vs. `14` grouped crates on the
   `dev/0.8.35` base) into thematic grouped crates under `cargo-nextest`
   per-test OS process isolation, land any targeted repo cleanup/rearrange and
   public fixes needed for `0.8.36`, and retire the `TC-74` local `--serial`
   fallback and advisory `rust-workspace-race-report` CI job once `>= 5`
   consecutive green sharded `nextest` CI runs accumulate on `main`.
2. **Phase 2 — Path A Rust vector storage & SIMD kernel (Schema `40 -> 41`):**
   Replace `sqlite-vec`/`vec0` with FathomDB-owned normal SQLite packed-`BLOB`
   tables and a Rust AVX2/NEON SIMD exact-scan kernel (`fathomdb-vector-simd`),
   delivering the measured `~10×` scan speedup (`~4.0M` rows at `< 100 ms` p50),
   removing `vec0`'s 8-slot metadata limit via dynamic chunk attributes, and
   preserving full day-2 and `0.8.37` multi-process/replication compatibility.

Executing Phase 1 before Phase 2 cuts engine test-binary compile/link latency
before Path A's heavy schema, migration, and storage-engine slices begin.

## Phase 1 Scope — Repo Cleanup, Test Consolidation & Targeted Fixes

1. **Consolidating eligible standalone `fathomdb-engine/tests/*.rs` binaries:**
   - Inventory all `83` standalone engine integration tests on the `0.8.35` base
     and migrate all pure, unpinned, process-isolation-safe binaries into
     thematic grouped crates (`83 -> 75` standalone, `14 -> 15` grouped, net
     `-7` linked engine binaries), preserving strict `check_grouped_test_isolation`
     in `scripts/lib/test_targets.py` while `--serial` and single-process
     `cargo test --test <group>` remain supported, repairing dead
     `.config/nextest.toml` `serial-contended` selectors, and maintaining exact
     `#[test]` bijection (`scripts/check-test-target-coverage.py`).
2. **Repo cleanup / rearrange, targeted fixes & `0.8.35` benchmark follow-ups:**
   - Execute owner-approved repo cleanup/rearrange and security-audit fixes
     (`Slice 10`).
   - **MCP `p99` tail / eager-open fix (`0.8.35` benchmark finding #3):**
     Fix `experiments/sdk_drivers/mcp_driver.py` to set `"eager": true` and
     complete store readiness/warmup before timed query loops (mirroring
     Rust/Python/TS drivers opening `Engine` before timing), and add a
     `fathomdb-mcp` regression test verifying that once an `eager: true` store
     reaches `Ready`, the first `search` call does not pay store-open latency.
   - **Track 1 benchmark harness fidelity (`0.8.35` benchmark finding #6):**
     Fix `normalize_gold` in `experiments/adapters/sqlite_fts5.py` to parse
     BEIR `{doc_id: grade}` `qrels` dicts (unblocking true BEIR NFCorpus
     nDCG@10), and add fair 384-d vector parity / timing separation in
     Track 1 (`lancedb_track1.py`, `sqlite_vec_stack.py`, `fathomdb_track1.py`)
     so `0.8.36` Path A vs. `0.8.35` `vec0` vs. LanceDB comparisons are
     apples-to-apples.
3. **Conditional `TC-74` `--serial` fallback & `rust-workspace-race-report` retirement:**
   - Track the `>= 5` consecutive green sharded `nextest` CI runs bar on `main`
     (`2 / 5` prior to `0.8.35` merge on `5e9eb7359`; re-verify live streak in
     Slice 20). Switch local `scripts/agent-test.sh` `test-rust` default from
     `--serial` to `--nextest` (retaining `--serial` as an explicit diagnostic
     flag) and retire `rust-workspace-race-report` once the `5`-run `main` bar
     and `TC-29` / `TC-72` / concurrent-drop isolation checks are met (or defer
     only the final CI job removal to the first qualifying post-bar commit).

## Phase 2 Scope — Path A Rust Vector Storage & SIMD Kernel

1. **Normal SQLite packed-`BLOB` vector tables (`TableExportClass::OptInVector`, Schema `40 -> 41`, `40` `TABLE_MANIFEST` tables):**
   - Replace `sqlite-vec`/`vec0` virtual tables with `5` normal SQLite tables
     (`row_owned_cursor_column: None`): `_fathomdb_vector_chunks`, dynamic
     `_fathomdb_vector_chunk_attrs` (explicitly opt-in `Filterable` pre-KNN
     `attr_<hex>` properties replacing `vec0`'s 8-slot limit), sibling
     `_fathomdb_vector_chunk_sq8` (avoiding per-row `_fathomdb_vector_f32.sq8`
     B-tree lookups and WAL overflow rewrites on in-place lifecycle/validity
     updates), `_fathomdb_vector_row_loc`, and `_fathomdb_vector_f32`.
   - Unify vector metadata (`chunk_rows = 256` default, `quant_mode`,
     `model_blob`) into `_fathomdb_embedder_profiles` via additive
     `ALTER TABLE` (`H3`), and preserve `_fathomdb_vector_rows` and
     `_fathomdb_vector_spans`.
2. **SIMD kernel & quantization modes (`fathomdb-vector-simd`):**
   - Publish pure-Rust, zero-dependency `fathomdb-vector-simd` (`H2`, x86_64
     AVX2/FMA, aarch64 NEON, and portable fallback).
   - Default to `Bin1F32` (`H1`), with optional `Bin1Sq8F32` (zero recall loss
     vs. `Bin1F32` verified on `nytimes-256-angular` 290k and
     `yahoo-minilm-384-normalized` 677k) and `RaBitQ` slots reserved in
     `model_blob` / `quant_factors_blob`.
   - Keep the internal Path A vector query path accepting `&[f32]` + reading
     metadata without requiring a live `EmbedDispatcher` (`S8-P1`).
3. **Atomic migration, day-2 operations, API cleanup & `0.8.37` compatibility:**
   - Atomic `BEGIN IMMEDIATE` Schema `40 -> 41` migration in `fathomdb migrate`
     (executing `DELETE FROM vector_default` before `DROP TABLE vector_default`
     for `PRAGMA secure_delete = ON` compliance). Feature-gate
     `sqlite-vec = "=0.1.9"` behind `legacy-vec0-migrate` enabled **only** on
     `fathomdb-cli` (and migration tests) so SDKs, Python wheels, N-API, MCP,
     and Inspector ship zero C `sqlite-vec`, with a documented `ADR-0.8.34 #104`
     carve-out directing `< 41` SDK `migrate=True` opens to `fathomdb migrate`
     (`H2`).
   - Replace `--rebuild-vec0` / `Engine::rebuild_vec0` / `RebuildKind::Vec0` ->
     `--rebuild-vectors` / `Engine::rebuild_vectors` / `RebuildKind::Vectors`
     and `CorruptionLocator::Vec0ShadowRow` -> `TableRow` with `CHANGELOG.md`
     `### Removed` entries (`H4`, `ADR-0.6.0-no-shims-policy`).
   - Full `logical-export/v2` interoperability: export reads uncentered
     `_fathomdb_vector_f32.embedding`, and `--reuse-vectors` import packs chunks
     / `bin1` / `sq8` locally (`0.8.34`/`0.8.35` `vec0` ↔ `0.8.36` Path A).
   - Clean `embedder = None` thin-replica opening, `PRAGMA secure_delete = ON`
     slot zeroing, `VACUUM INTO` hot backup, bounded incremental
     `compact_dead_chunks` compatible with `ExplicitMaintenance` and active
     Litestream read transactions, and `10_000`-unit resumable
     `doctor data-plane-integrity`.
4. **Public release qualification (`v0.8.36`):**
   - Full cross-OS CI (`Linux`, `macOS`, `Windows`), low-core concurrency
     stress, `dm-flakey`/crash-recovery migration checks, `10k` DB+WAL storage
     footprint verification against `0.8.35`'s `179.79 MiB` Track 1 / `30.92 MiB`
     Track 4 baselines (`0.8.35` benchmark finding #2), Tegra/CUDA hardware
     qualification, docs lockstep, and HITL-gated multi-registry publication.

## Non-Goals

- **No `Engine::open_readonly`, Stage 1 Litestream replication, or deeper
  post-`drain()` WAL auto-checkpoint policy changes:** stay in `0.8.37`
  ([0.8.37/scope.md](../0.8.37/scope.md)).
- **No CPU embedder backend swaps (`ort` / int8 BGE), multi-hop `graph.expand`
  ranking changes, `O1` Best-Window CE, `O4` `collapse_by` group collapsing,
  `F3` `PropertyPredicate` `in`/OR groups, `O8` raw CE logits, or
  answer-attribution snippet rewrites:** stay in `0.8.38`
  ([0.8.38/scope.md](../0.8.38/scope.md)) so `0.8.36` Phase 2 preserves exact
  retrieval parity against `0.8.34`/`0.8.35`.
- **No Path B partitioned IVF-Flat index:** deferred to post-1.0 backlog until
  single-partition workloads exceed Path A's `~2–4M` envelope.
- **No engine-owned fixed-window overflow chunking beyond 512 tokens:** closed
  `2026-12-08` (`TC-2a9f89fa`); callers own structure-aware chunking,
  `_fathomdb_vector_spans` remains single-window (`window_number = 0`), and
  engine-side long-document gain is slotted as opt-in bounded Best-Window CE in
  `0.8.38`.
- **No weakening of durability, WAL, physical erasure, frozen-read, or
  low-core concurrency guarantees.**
