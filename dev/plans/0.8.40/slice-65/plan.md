---
title: FathomDB 0.8.40 Slice 65 — Almost-Escape Hunt & Scale Qualification Plan
status: APPROVED
slice: 65
short_name: ALMOST-ESCAPE-HUNT-AND-SCALE-QUAL
target_release: 0.8.40
ceremony_profile: Full
baseline_sha: 3dea3dff9
candidate_head: 892e8f97b
ledger_authority:
  - seq-460
date: 2026-12-31
---

# Slice 65 Plan — `ALMOST-ESCAPE-HUNT-AND-SCALE-QUAL`

- **Release & profile:** FathomDB `0.8.40` · `Full` ceremony profile · **strictly serialized after Slice `50`** (`dev/0.8.40` @ `892e8f97b`, base `origin/main` @ `3dea3dff9`; `54` commits across Prework + Slices `10`, `20`, `30`, `40`, `50`, `382` files changed, `+31,565 / -6,969`).
- **Authoritative inputs:** [`dev/plans/0.8.40/plan.md`](../plan.md), [`dev/plans/0.8.40/prework/gate-1-rulings.md`](../prework/gate-1-rulings.md) (`seq-460`, especially **Ruling #4 `G1-040-STATUS-PROVENANCE-WATERMARK`**), [`ADR #116`](../../../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md), [`ADR #117`](../../../adr/ADR-0.8.40-high-scale-graph-readiness-and-ops.md), [`ADR #118`](../../../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md), [`slice-{10,20,30,40,50}/review.md`](../slice-50/review.md), and `$almost-escape-hunt`.
- **Execution isolation:** Dedicated linked worktree `/mnt/data/worktrees/fathomdb-0.8.40-s65` on branch `slice/0.8.40-s65` cut from `dev/0.8.40` after independent `TIER_DEEP` (`pro`) plan approval. One writer per checkout; zero edits in `/home/coreyt/projects/fathomdb`.
- **Standing holds & host safety:**
  - **`$0.00` paid API spend**; **CUDA `12.6` unchanged** (`nvcc V12.6.68`, zero CUDA `13` work, never alter NVIDIA driver or `/usr/local/cuda`); **`1G` MkDocs overhaul postponed to `0.8.41`**.
  - **Scratch routing & cleanup:** `/tmp` is on a `95%`-used partition (`46 GiB` free), so ALL large (`100k`/`1M`) scale/soak scratch DBs MUST route to `/mnt/data/worktrees/.scale-scratch-s{30,65}-*` (via `FATHOMDB_SCALE_TMPDIR` / RAII `Drop` cleanup, never unchecked `/tmp`). Verify zero leftover `.scale-scratch-s{30,65}-*` dirs and zero lingering stress processes after verification, and keep raw multi-MB fuzz dumps/tarballs out of git.
  - **Fuzz isolation (`ADR #101`):** All `libfuzzer-sys` / `arbitrary` dependencies remain strictly inside standalone `fuzz/` (`exclude = ["fuzz"]` in root `Cargo.toml`, root `Cargo.lock` untouched, never `git add -f fuzz/Cargo.lock`, `ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies` green).
  - **Publication hold:** Keep `publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, and `dev/platform-capabilities.json` at `0.8.39`. Never touch live user data dirs or run host `sudo` / unauthorized external network downloads.
  - **Evidence separation (`$almost-escape-hunt` §3.2):** Strictly separate **`PASS`**, **`FAIL / DEFECT FOUND`**, and **`UNAVAILABLE / NOT RUN`** — never conflate skipped/unavailable targets with `PASS`.

---

## 1. Grounded Defect History Mining (`v0.8.36–v0.8.39` + `0.8.40` Slices `10–50`)

Every commit SHA below was verified directly via `git log` / `git show` in `/mnt/data/worktrees/fathomdb-0.8.40` (`0` post-release regressions after `v0.8.39`).

| Class | Recurring Defect-Injection Family | Verified Historical & `0.8.40` SHAs | Mapped `0.8.40` Candidate Seams |
| --- | --- | --- | --- |
| **D1** | **Pre-/post-`ANALYZE` SQLite query-plan flips & index-seek drift** | `50ebc2f1f`, `96751c878` (`v0.8.39` `Both` keyset `>360s` EQP flip); `32b7c1039`, `5093eb04c`, `a296f35c0` (`0.8.40` S30/S40/S50 EQP & partial-index catches) | `graph_expand/traversal.rs` iterative BFS; `graph_expand/execution.rs` covering-index `execute_depth1_streaming`; `search/graph_arm.rs` `INDEXED BY` 2/4-arm `UNION ALL`; `projection_worker.rs` `pending_edge_projection_probe`; `dependency_closure::vector_arm_requires_fallback`; `_fathomdb_vector_chunks_active_head_idx`. |
| **D2** | **Unbounded scans, `O(N^2)` loops, RSS caps & budget/ledger misaccounting** | `7aaba45f7`, `73c644838`, `16fc44dde`, `cb9f065e9`, `bcffc98fe`, `4cd9a51d4` (`v0.8.36`); `5c3f90e91`, `cdddc17fb` (`v0.8.39`); `35aa0a95d`, `0858038d8`, `a296f35c0` (`0.8.40` S20/S30/S50) | `collapse/hydrate.rs` `TextLedger` + Py/NAPI `grouped_output.rs` (`512 B/key`); `check_integrity(full=true)` `4,096`-row streaming; `projection_rebuild.rs` batched terminals; DPI per-slot chunk cursor; MCP `include_properties` `512 B`/`4,096 B`/`32`-key caps & `BTreeMap` ledger; `ActivateStagedSource` `ACTIVATE_STAGED_BATCH_CHUNK = 4096` `json_each` batching. |
| **D3** | **Schema-upgrade compatibility & profile/metadata clobbering** | `73c644838` (`v0.8.36`), `57bebda6c` (`v0.8.38`), `c8fe59c70` (`v0.8.39`); `9a220ecec`, `9f19beb7f`, `0858038d8`, `5093eb04c` (`0.8.40` S20 `40->41` compat & audited conn; S40 `register_vector_kind` & `EmbedderChoice::None` enrollment) | `golden-0.8.39-schema41.sqlite` `41 -> 42` upgrade (4 Path A chunks); `golden-0.8.35-schema40.sqlite` `40 -> 41 -> 42` CLI multi-hop upgrade (`legacy-vec0-migrate`); `vector_retention = 'active_only'` persistence across `logical-export/v2`, `rebuild_projections`, `compact`, `open_readonly`, and `register_vector_kind`. |
| **D4** | **2-core preemption races, lock ordering, watermark/visibility coalescing & timing flakes** | `f9423e3e2`, `93e11dbd6`, `c7a76fe43`, `57bebda6c` (`v0.8.38`); `c8a3ebffc`, `3246ca3b9` (`v0.8.39`); `6aa74f8be`, `a26dc0732`, `5093eb04c`, `0858038d8` (`0.8.40` S20/S30/S40) | `ProvenanceVerifiedWatermark` under concurrent writers + projection workers + trigger-bypassing external tamper; `ActivateStagedSource` concurrent `open_readonly` / frozen readers during cutover; `ActiveOnly` concurrent write/supersede/compact/RO-open; `P3` vector reuse `VisibilityCoalescingGuard` deltas; carried `slice90_post_probe_real_error_tests` 300ms sleep race (`CAR-1`). |
| **D5** | **Crash/power-loss recovery, WAL flush & sidecar portability** | `2232cb5bc` (`v0.8.36`); `93e11dbd6`, `24b18f3b6`, `c31c9d2a2`, `73cd44132` (`v0.8.38`); `22111e482`, `c8a3ebffc` (`v0.8.39`) | `SIGKILL` / power-loss mid-`compact_offline` under `ActiveOnly` (`secure_delete` + chunk repack + `active_head_count`); `SIGKILL` / rollback mid-`ActivateStagedSource`; `dm-flakey` `P2` active-only compaction scenario; `41 -> 42` rollback-on-fault. |
| **D6** | **Cross-surface parity, input/error precedence, tamper clamping & vacuous oracles** | `4207a34f2` (`v0.8.36`); `f3bb345aa`, `836472cf4`, `936a1769e` (`v0.8.37`); `7b3fe9a3c` (`v0.8.38`); `2c13fd9e1`, `6f027200e` (`v0.8.39`); `48dee7fd0`, `5093eb04c`, `a296f35c0` (`0.8.40` S10/S40/S50) | `ActivateStagedSource` across Rust/Py/TS/MCP (`deny_unknown_fields`, `require_embedded` strict bool); MCP `include_properties` `D01` / continuation / truncation; Inspector `model::ready()` & per-row `MAX(0, ...)` tamper clamp; `fuzz/` zero `0.8.40` coverage gap. |

---

## 2. Carried Deterministic Fix (`CAR-1`)

| ID | Verified Anchor | Defect Description | Required TDD RED -> GREEN Fix |
| --- | --- | --- | --- |
| **`CAR-1`** | `src/rust/crates/fathomdb-engine/src/unit_tests/slice90_post_probe_real_error_tests.rs:36,42-101` | Unsynchronized `std::thread::sleep(300ms)` background `release_thread` (`:60-63`) fires **before** `HeldProvider::embed()` (`:35`) has been blocked for `embedder_call_timeout_ms = 50ms` whenever debug-mode `open` setup (`claim_cuda_pool`, `EmbedDispatcher`, preflight, 5 SQLite opens) takes `> 250ms` under `--features default-embedder,embed-cuda` (observed as `414 passed, 1 failed` in Slice `50` Gate 2). | Replace the racing 300ms sleep thread with deterministic synchronization: wrap `release_tx` on the main test thread in a tiny `ReleaseGuard(Option<Sender<()>>)` whose `release(&mut self)` and `Drop` **explicitly send `let _ = tx.send(());`** (never bare `drop(release_tx)`, which would trigger a `RecvError` panic at `HeldProvider::embed():36` inside `catch_unwind`). Wait for `Engine::open_with_test_choice_and_config_for_test` to return `StartedTimeout` cleanly (`embedder_call_timeout_ms = 50ms` + `set_drain_budget_ms_for_test(40)`), assert `entered_rx.recv_timeout`, `retained_at_return == 1`, `owners_at_return == 0`, and `admission_released`, THEN call `guard.release()` to unblock `HeldProvider` and assert clean worker teardown (`live_workers == 0`). Verify **415/415** (`0` failed) on unfiltered `fathomdb-engine --lib` full Linux feature union with `CUDA_PATH=/usr/local/cuda-12.6`! |

---

## 3. Adversarial Hunt Probes, Scale Soaks & Non-Vacuous Oracles (`W65-1..W65-4`)

### 3.1 `W65-1`: Deterministic Adversarial Hunt Probes (`src/rust/crates/fathomdb-engine/tests/slice65_almost_escape_hunt.rs` + CLI `40 -> 41 -> 42` Probe)

All probes in `slice65_almost_escape_hunt.rs` run against real SQLite stores (zero DB mocking) with `required-features = ["operator", "test-hooks"]` and zero item-level `#[cfg(feature = ...)]` (so `scripts/check-low-core-concurrency.sh` executes every non-`AGENT_LONG` probe on 2 cores with zero silent skips and `scripts/check-test-target-coverage.py` passes cleanly):

1. **`P65-1` — Golden `41 -> 42` Upgrade, CLI Multi-Hop `40 -> 41 -> 42` Upgrade & `ActiveOnly` Profile Preservation (`D3`):**
   - **In-process (`slice65_almost_escape_hunt.rs`):** Upgrade a disposable clone of `dev/fixtures/golden-0.8.39-schema41.sqlite` (`user_version = 41`, `4` Path A `_fathomdb_vector_chunks`, `10` vector rows including `2` superseded + `1` pending) through `41 -> 42`.
   - **Real shipped CLI (`fathomdb-cli/tests/slice50_0840_parity.rs` or new CLI test in `fathomdb-cli/tests/slice65_almost_escape_cli.rs` built with `legacy-vec0-migrate`):** Upgrade a disposable clone of `dev/fixtures/golden-0.8.35-schema40.sqlite` (`user_version = 40`, legacy `vec0` shards, `6` `canonical_nodes`, `7` `_fathomdb_vector_rows` including `1` superseded + `1` pending) via real `fathomdb migrate --backup-dir ...` (`40 -> 41 -> 42`) and verify `doctor status` (`vector_retention == "all_revisions"`), `doctor check-integrity --full`, and `doctor data-plane-integrity --all`.
   - **Non-vacuous Oracle:** Exact `SUM(active_head_count)` equals SQL ground-truth active-head vector count after both upgrades; `declaration_digest` matches post-upgrade reopen with zero mismatch; `doctor data-plane-integrity --all` returns `0` findings; `check_integrity(full=true)` returns `Section::Clean`; calling `configure_projections`, `register_vector_kind`, `rebuild_projections`, `compact`, and `logical-export/v2` round-trip on an `ActiveOnly` store NEVER clobbers `vector_retention = 'active_only'` back to `'all_revisions'`.
2. **`P65-2` — `P1`/`P2`/`P3` Superseded-Vector Differential, Interleaved Churn & Streaming GDPR Canary Probe (`D1`, `D2`, `D4`):**
   - Hammer a real `ActiveOnly` + `AllRevisions` pair (`Bin1F32`) with interleaved metadata-only updates (`P3` reuse), body-changing updates (`P2` inline slot retirement + `PRAGMA secure_delete = ON`), supersession-before-drain races, `compact()` mid-churn, `include_superseded = true` (`SoftFallback { branch: Vector }`), and `CollapseOptions` at boundary chunk counts (`255`/`256`/`257`).
   - Construct GDPR canaries matching `slice20_superseded_vector_hygiene.rs:372-408`: distinct sentinel `f32::to_le_bytes()` vector bytes (in `_fathomdb_vector_f32`) plus UTF-8 attribute canary bytes (in `_fathomdb_vector_chunk_attrs.values_blob`).
   - **Non-vacuous Oracle:** **Pre-supersession positive control** asserts BOTH sentinel byte sequences exist in `.sqlite`/`.sqlite-wal` prior to retirement; after retirement + `compact()` + `PRAGMA wal_checkpoint(TRUNCATE)`, an overlapping fixed-size (`4 MiB`, overlap `canary.len() - 1`) streaming scan over `.sqlite` (and `-wal` if non-empty) proves **`0` occurrences** of both canary sequences; `0` `.embed()` calls on metadata-only updates (`max_l2 == 0.0`); exact `rank_changes == 0` / `max_score_diff == 0.0` against disabled-optimization full-scan oracle; `SUM(active_head_count)` matches ground truth on every chunk; `doctor` `0` findings & `check_integrity(full=true)` `Clean`.
3. **`P65-3` — Gate 1 Ruling #4 Watermarked `status()` Concurrent Contention, Missing/Corrupt Watermarks, External Tamper & Full EQP Oracle (`D1`, `D4`):**
   - Under multi-threaded concurrent writers + projection workers + readers, execute clean commits (proving watermark hit with zero full provenance re-scan), interleaved destructive ops (`transition`/`erase_source`), rolled-back savepoints, missing/corrupted `_fathomdb_scope_visibility_watermarks` rows, AND out-of-band raw SQLite tamper on `canonical_nodes`, `canonical_edges`, and `_fathomdb_artifact_revisions`.
   - **Non-vacuous Oracle:** Positive control confirms `provenance_incremental_scan_count` increments without `provenance_full_scan_count` incrementing on clean engine commits; missing/corrupted watermark rows fail closed cleanly (triggering full provenance re-verification); every external tamper is caught by `status()`, `doctor data-plane-integrity`, and `check_integrity(full=true)` (`E_CORRUPT_PROVENANCE_INTEGRITY`); pre- AND post-`ANALYZE` `EXPLAIN QUERY PLAN` assertions confirm zero `SCAN canonical_edges` across ALL `0.8.40` query paths: `graph_expand/traversal.rs`, `graph_expand/execution.rs` (covering-index depth-1 streaming), `search/graph_arm.rs`, `projection_worker.rs` (`pending_edge_projection_probe` seeking `canonical_edges_write_cursor_body_idx`), `erasure.rs`, and `dependency_closure::vector_arm_requires_fallback`.
4. **`P65-4` — `ActivateStagedSource` Concurrent `open_readonly`, Real `SIGKILL` Crash Recovery & Exact `4,097`-Chunk Boundary Probe (`D2`, `D4`, `D5`, `D6`):**
   - **(a) Concurrent `open_readonly` / frozen readers:** Hammer `search`, `CollapseOptions`, and `read.catalog()` while writer executes staged `Pending` inserts -> `drain()` -> `ActivateStagedSource` cutover (`v1` shrink/grow/replace) and abandoned-staging GC.
   - **(b) Real cross-process `SIGKILL` crash recovery (`compact_offline` under `ActiveOnly` & `ActivateStagedSource`):** Use the repo's deterministic `#[ignore]` child-helper + env-var guard + `tests/support/child_test.rs` `stdio_file` + `ChildGuard` Drop reaping pattern (matching `slice55_almost_escape_hunt.rs:361-371`) with an explicit readiness marker written before `Child::kill()` mid-`compact_offline` (on a high-churn `ActiveOnly` DB) and mid-`ActivateStagedSource`, then reopen.
   - **(c) Exact `4,097`-chunk boundary (`ACTIVATE_STAGED_BATCH_CHUNK = 4096`, `actuation.rs:2512`):** Stage and atomically activate **`4,097`** real derived chunks (crossing the `4,096` `json_each` chunk split for both activation AND subsequent `4,097`-chunk soft-closure retirement; scratch routed to `/mnt/data/worktrees/.scale-scratch-s65-*`).
   - **Non-vacuous Oracle:** Every concurrent `open_readonly` read sees EITHER 100% pure `v1` OR 100% pure `v2` (**`0` torn mixed reads**, **`0` `Pending` leakage**, **`0` false `SoftFallback`**); post-`SIGKILL` reopen yields `PRAGMA integrity_check == "ok"`, `check_integrity(full=true)` `Clean`, `doctor data-plane-integrity --all` `0` findings, `SUM(active_head_count) == actual active vectors`, and clean retry succeeds; `4,097`-chunk cutover & retirement produce exact `SUM(active_head_count)`, `0` orphans, `0` `doctor` findings, and `affected_revision_ids.len() <= 2`.
5. **`P65-5` — Cross-Surface Boundary, `TextLedger`/`grouped_output` & MCP/Inspector Adversarial Probe (`D2`, `D6`):**
   - Verify `ActivateStagedSource` `deny_unknown_fields`, strict `u64` `RESERVED_WRITE_CURSOR_KEY`, `CollapseOptions` `TextLedger` (`10×`/`12×` + `(ar.scope, sl.source_revision_id)` `source_body` dedup vs `> 16 MiB` refusal), MCP `include_properties` adversarial control-char / UTF-8 multi-byte / `4,096 B` first-key oversize / `D01` cross-scope nondisclosure, and Inspector `ActiveOnly` per-row `MAX(0, ...)` tamper clamp & `model::ready()` superseded-terminal debt detection.
   - **Non-vacuous Oracle:** Zero panics, exact typed errors, zero cross-scope leakage, zero `> 16 MiB` bypass.

### 3.2 `W65-2`: `AGENT_LONG=1` / `FATHOMDB_SCALE_QUAL=1` Scale & Soak Qualification (Scratch on `/mnt/data/worktrees/`)

All large DBs route strictly to `/mnt/data/worktrees/.scale-scratch-s{30,65}-*` (via `FATHOMDB_SCALE_TMPDIR` and RAII `Drop` cleanup; verify zero leftover `.scale-scratch-s{30,65}-*` directories after completion):

1. **`100k` nodes / `1M` bodyless edges / `100k` active vectors E2E Qualification (Gate 1 Ruling #4):**
   - Run `AGENT_LONG=1 FATHOMDB_SCALE_QUAL=1 FATHOMDB_SCALE_TMPDIR=/mnt/data/worktrees/.scale-scratch-s65-s30 cargo test --locked --release -p fathomdb-engine --features operator,test-hooks --test slice30_high_scale_qualification -- --nocapture` (`--release` proves real `~340–390 ms` watermarked `status()` speedup alongside E2E tamper detection at `100k`/`1M` scale).
   - **Non-vacuous Oracle:** `hub-500 d2` `CteCap` `< 1s` (`sql_stmts < 3000`); `hub-25000 d1` 20 pages `work_units == 51/page`; watermarked `status()` proves `provenance_full_scan_count` unchanged & `provenance_incremental_scan_count` incremented with clear speedup over cold full scan; `check_integrity(full=true)` `Clean` (`VmHWM < 64 MiB`); `rebuild_projections()` `VmHWM < 256 MiB`; external tamper caught by `status()`, `doctor DependencyChain`, and `check_integrity(full=true)`.
2. **`100k`-Active / `1M`-Superseded `384`-d `Bin1F32` `ActiveOnly` Compaction & GDPR Soak (`slice65_almost_escape_hunt.rs`, `AGENT_LONG=1`, `--release`, ETA ~2–5 min):**
   - Seed `100,000` active + `1,000,000` superseded **`384`-d `Bin1F32`** revisions (matching Spike `S1` parity, with distinct sentinel `f32::to_le_bytes()` vector canary + UTF-8 attribute canary embedded in retired revisions) under `VectorRetentionMode::ActiveOnly` (`compact_offline()` at high churn is exercised separately in `P65-4`'s `SIGKILL` probe; here we exercise online `compact()` + `incremental_vacuum`).
   - Run lifted-cap `compact()`, `PRAGMA wal_checkpoint(TRUNCATE)`, streaming `4 MiB`-buffer canary scan over `.sqlite` (+ `-wal` if non-empty), `logical-export/v2` export + restore into a fresh DB under `/mnt/data/worktrees/.scale-scratch-s65-*`, `rebuild_projections()`, `doctor data-plane-integrity --all`, and `check_integrity(full=true)`.
   - **Non-vacuous Oracle:** Pre-retirement positive control finds both canary byte sequences on disk; post-compaction streaming scan proves **`0` raw GDPR canary occurrences**; `vector_chunks_compacted > 0`; `page_count_after <= page_count_before * 70 / 100` (`>= 30%` reclaimed pages); `SUM(active_head_count) == 100,000`; `VmHWM` delta `< 512 MiB` across `compact()` and `< 256 MiB` across `rebuild_projections()`; `logical-export/v2` preserves `vector_retention == ActiveOnly` and exact active search oracle; `doctor` `0` findings; `check_integrity(full=true)` `Clean`.
3. **`1,500`-Chunk `ActivateStagedSource` Cutover + Crash/Rollback + Concurrent `open_readonly` Soak (`slice65_almost_escape_hunt.rs`, `AGENT_LONG=1`, `--release`):**
   - Stage `1,500` derived chunks (`v1` live) -> `drain()` -> run `ActivateStagedSource(require_embedded = true)` under active concurrent `open_readonly` readers across `5` shrink/grow cutover cycles (`1,500 -> 800 -> 1,500 -> 1,000 -> 1,500`) including injected mid-cutover commit failure + rollback + clean retry + `erase_source` redaction.
   - **Non-vacuous Oracle:** `0` torn reads across all concurrent RO queries, `0 ms` post-cutover vector lag (`100%` v2 visible immediately), `0` v1 leakage, parent-only receipt (`affected_revision_ids.len() == 2`), `SUM(active_head_count)` exact after every cycle, `0` `doctor` findings, `check_integrity(full=true)` `Clean`, and `#[cfg(target_os = "linux")]` before/after `/proc/self/fd` count (`<= +2` transient delta after `close()`) and `/proc/self/status` `Threads:` count (`<= +0` persistent thread delta after `close()`).

### 3.3 `W65-3`: Upgraded `fuzz/` Targets & Bounded `libFuzzer` Runs (`30s` each)

Keep root `Cargo.lock` untouched (never `git add -f fuzz/Cargo.lock`), verify `--offline` fuzz builds first, and keep `ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies` & all `14` target assertions in `slice50_fuzz_regressions.rs` 100% green:

1. **Upgrade 4 existing `fuzz/` targets for `0.8.40` seams:**
   - `fuzz/fuzz_targets/fuzz_wire_codecs.rs`: update Mode 0 (`:118-135,192-197`) to use `fathomdb_schema::SCHEMA_VERSION` (`42`), include `"vector_retention"` in `vectors.embedder`, and include `"non_canonical_terminal_cursors": []` so Mode 0 reaches deep decode paths cleanly; add **`ActuationOperationV1::ActivateStagedSource`** to Mode 1 (`:226-326`).
   - `fuzz/fuzz_targets/fuzz_export_and_open_recovery.rs`: add Mode 3 corruption cases targeting `_fathomdb_embedder_profiles.vector_retention` (invalid strings/NULL) and `_fathomdb_vector_chunks.active_head_count` (out-of-range/mismatch) + opening with `EngineConfig::with_vector_retention(VectorRetentionMode::ActiveOnly)` (and opportunistically refresh stale `template_schema41.sqlite` naming).
   - `fuzz/fuzz_targets/fuzz_property_predicates.rs`: add a **second `OnceLock` fixture** opened with `EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly)` + a tiny deterministic mock `Embedder` so `ActiveOnly`, `P3` unchanged-body vector reuse, and `ActivateStagedSource` property cutover genuinely execute (leaving the original `EmbedderChoice::None` / `AllRevisions` fixture intact).
   - `fuzz/fuzz_targets/fuzz_mcp_jsonrpc.rs`: add `vector_retention` config JSON, `activate_staged_source` in Mode 2 (`actuate`), AND extend Mode 3 with structured `fetch` and `expand` payloads carrying `include_properties` alongside `search`.
2. **Execute bounded `libFuzzer` campaigns (`nightly-2026-08-21` + `cargo-fuzz`, `--offline`, `-max_total_time=30` per target, `rss_limit_mb=4096`):**
   - Run `fuzz_export_and_open_recovery`, `fuzz_wire_codecs`, `fuzz_property_predicates`, and `fuzz_mcp_jsonrpc` (`30s` each = `2 min` total).
   - Commit **minimized** compact seed files (`<= 4 KiB` each, zero multi-MB bloat) under `fuzz/corpus/<target>/`, and encode key boundary / discovered inputs as deterministic stable `#[test]` cases in `src/rust/crates/fathomdb-engine/tests/slice50_fuzz_regressions.rs` (opportunistically refreshing stale `bootstrap_schema39_bytes` naming if touched).

### 3.4 `W65-4`: Expanded 2-Core Concurrency Stress, Live RTX 3090 CUDA `12.6` Suite & Scoped `dm-flakey` Harness

1. **Expanded `scripts/check-low-core-concurrency.sh`:**
   - Append `slice30_high_scale_graph_and_ops`, `slice40_parent_chunk_cutover`, `fathomdb-sdk:slice50_0840_parity`, and `slice65_almost_escape_hunt` to the `targets` array (`scripts/check-low-core-concurrency.sh:75`, `13 -> 17` targets; confirm `fathomdb-sdk:slice50_0840_parity` runs cleanly offline).
   - Execute `bash scripts/check-low-core-concurrency.sh` (`3` iterations × `17` targets pinned to `cpus=0,1`; expected ETA ~12–18 min due to `slice30`/`slice40` breadth).
2. **Live RTX 3090 GPU0 CUDA `12.6` Verification (Zero CUDA `13` Work; every command MUST assert `>= 1 passed` and `0 failed`):**
   - Serialize under `flock /tmp/fathomdb-gpu.lock` with `CUDA_ROOT=/usr/local/cuda CUDA_PATH=/usr/local/cuda CUDA_DEVICE_ORDER=PCI_BUS_ID CUDA_VISIBLE_DEVICES=0 FATHOMDB_REQUIRE_LIVE=1`:
     1. `cargo test --locked --offline -p fathomdb-embedder --features embed-cuda --test slice31_cuda_library_major -- --test-threads=1`
     2. `cargo test --locked --offline -p fathomdb-embedder --features embed-cuda,rerank-cuda --lib candle_reranker::tests -- --test-threads=1` AND `cargo test --locked --offline -p fathomdb-embedder --features embed-cuda,rerank-cuda --lib ce_windows::tests -- --test-threads=1`
     3. `cargo test --locked --offline -p fathomdb-engine --features embed-cuda --test slice31_cuda_pool_x86 -- --nocapture --test-threads=1`
     4. `cargo test --locked --offline -p fathomdb-engine --features embed-cuda,operator --test slice45_gpu_backup_compact -- --ignored --exact gpu_tegra_bge_concurrent_backup_and_compact --nocapture --test-threads=1` *(verify live on RTX 3090; if strictly Tegra-gated at runtime, record honestly under `UNAVAILABLE / NOT RUN` per `scripts/test-skip-allowlist.toml:71` rather than counting `0 passed` as `PASS`!)*
     5. `cargo test --locked --offline -p fathomdb-engine --features default-embedder,embed-cuda,operator,test-hooks --test slice40_catalog_and_f3_predicates -- --test-threads=1`
     6. `cargo test --locked --offline -p fathomdb-engine --features default-embedder,embed-cuda,operator,test-hooks --test slice40_parent_chunk_cutover -- --test-threads=1`
     7. `cargo test --locked --offline -p fathomdb-engine --features default-embedder,embed-cuda,operator,test-hooks --test op_hooks_suite slice20_superseded_vector_hygiene -- --test-threads=1`
     8. Unfiltered `cargo nextest run --locked -p fathomdb-engine --lib --features cuda-pool-observer,default-embedder,default-reranker,embed-cuda,legacy-vec0-migrate,logical-export-v2,migration-test-hooks,operator,rerank-cuda,slice30-observer,slice50-measurement,slice72-test-hooks,tc5-benchmark,tegra-pool,test-hooks,tracing-spans --test-threads=4` (**`415/415`**, proving `CAR-1` fixed with `0` failures!).
3. **Scoped `dm-flakey` `P2` Active-Only Compaction WAL Scenario (`fathomdb-dmflakey-harness.rs` + `run-dmflakey-campaign.sh`):**
   - Add `Scenario::ActiveOnlyCompact` (`full_active_only_compact_poweroff`, `full_active_only_compact_drop_writes`) + `OpKind::Compact` to `src/rust/crates/fathomdb-tc5-benchmark/src/bin/fathomdb-dmflakey-harness.rs` (including usage text at `:3479-3480`) and wire `scripts/run-dmflakey-campaign.sh` (`ALL_CASES` `16 -> 18`, `run_self_test` expected count at `:188`, scenario dispatch & `--unbounded`/`--require-inflight-cut`/`interrupted_inflight_op` branches at `:705-712,780-807,1070-1125`).
   - Verify release build (`cargo build --locked --release -p fathomdb-tc5-benchmark --features dmflakey-test-hooks --bin fathomdb-dmflakey-harness`) and `bash scripts/run-dmflakey-campaign.sh --self-test` (`PASS`).
   - **Honest environment separation:** Because `noble-server-cloudimg-amd64.img` is not staged locally under `/mnt/data` (and downloading external cloud images requires owner network authorization per `AGENTS.md` §11), record the live QEMU guest execution lane explicitly under **`UNAVAILABLE / NOT RUN`** in `slice-65/review.md` (compensated locally by the real `Child::kill()` `SIGKILL` mid-`compact_offline` `ActiveOnly` WAL crash recovery probe in `P65-4`, recorded separately under local Linux `PASS`).

---

## 4. Environment & Target Matrix (Strict Status Separation)

| Target Lane | Host Capability Verified | Planned Execution in Slice `65` | Status Classification |
| --- | --- | --- | --- |
| Local Linux x86_64 (`24` CPU, `62 GiB` RAM, `72 GiB` free on `/mnt/data/worktrees`) | Available | `CAR-1`, `P65-1..P65-5`, CLI `40 -> 41 -> 42` probe, `AGENT_LONG=1` `100k`/`1M`/`100k` + `1M`-superseded `384`-d GDPR + `1,500`-chunk cutover soaks (`/mnt/data` scratch), full workspace tests & fast gate | **RUN** |
| 2-core constrained (`taskset -c 0,1`) | Available | Expanded `scripts/check-low-core-concurrency.sh` (`3 × 17` targets) | **RUN** |
| Bounded `libFuzzer` (`nightly-2026-08-21` + `cargo-fuzz`) | Available | `4` upgraded targets × `30s` (`--offline`, `fuzz_export_and_open_recovery`, `fuzz_wire_codecs`, `fuzz_property_predicates`, `fuzz_mcp_jsonrpc`) + stable `slice50_fuzz_regressions.rs` | **RUN** |
| Live RTX 3090 GPU0 (`CUDA 12.6`, `V12.6.68`) | Available (`18.9 GiB` free) | `9`-command CUDA `12.6` suite (each asserting `>= 1 passed`) + full Linux feature union `--lib` (`415/415`) | **RUN** |
| QEMU/KVM `dm-flakey` guest VM | Host tools present; `noble-server-cloudimg-amd64.img` **not staged** | Harness + script updated, compiled & `--self-test` verified (`PASS`); live guest VM run recorded explicitly as `UNAVAILABLE / NOT RUN` (compensated locally by `SIGKILL` mid-compact probe) | **HARNESS PASS / GUEST UNAVAILABLE** |
| Local Windows VM / Hosted 5-platform `ci.yml` | Deferred to Slice `70` | Executed in Slice `70` (`DOCS-QUALIFICATION-AND-PREPUBLISH`) | **DEFERRED TO SLICE 70** |

---

## 5. Defect Remediation, Verification & Review Gates

- **TDD on any discovered defect:** Any bug surfaced by `P65-1..P65-5`, scale soaks, `libFuzzer`, 2-core concurrency, or CUDA `12.6` MUST get a failing deterministic regression test first (RED), minimal root-cause fix (GREEN), zero weakened oracles, and full re-run of affected suites.
- **Full Closeout Gates before `2× pro` code review:**
  - Unfiltered `fathomdb-engine --lib` (default `380/380` AND full Linux feature union `415/415` with `CUDA_PATH=/usr/local/cuda-12.6`)
  - `cargo test --locked --workspace --no-run` (plus `ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies` and `git diff -- Cargo.lock` empty)
  - `cargo nextest run --locked -p fathomdb-engine --features operator,test-hooks --test slice65_almost_escape_hunt --test slice50_fuzz_regressions` and `cargo nextest run --locked -p fathomdb-cli`
  - `AGENT_LONG=1 FATHOMDB_SCALE_QUAL=1` scale + `384`-d `1M`-superseded GDPR + `1,500`-chunk cutover soaks (`--release`, zero leftover `.scale-scratch-s{30,65}-*` dirs!)
  - `bash scripts/check-low-core-concurrency.sh` (`3 × 17` on `cpus=0,1`)
  - Live RTX 3090 CUDA `12.6` suite (all commands `>= 1 passed`, `0` failed)
  - `bash scripts/run-dmflakey-campaign.sh --self-test`
  - `python3 scripts/check-test-target-coverage.py`
  - `python3 scripts/check-sdk-surface-parity.py` (`110/66`) & `bash scripts/check-governed-surface-pin.sh`
  - `python3 scripts/tests/slice65_managed_connection_owners.py src/rust/crates/fathomdb-engine/src`
  - `.venv/bin/python -m pytest -q tests/experiments/test_sdk_registry.py`
  - `./scripts/agent-lint.sh` & `./scripts/agent-verify.sh --tier=fast`
  - Independent **`2× pro`** read-only adversarial code review (Lever #1 targeted `FIX-n` if needed).
