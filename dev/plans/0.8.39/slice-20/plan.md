---
title: Slice 20 Plan — Cross-Release Remediation (FathomDB 0.8.39)
status: APPROVED
target_release: 0.8.39
slice: 20
date: 2026-12-23
baseline_commit: 4a57cd737
---

# Slice 20 Plan — `CROSS-RELEASE-REMEDIATION` (`0.8.39`)

> **Planning basis:** Every finding, file path, line number, symbol, and host dependency below was independently inspected against live `dev/0.8.39` HEAD `4a57cd737` (one commit ahead of `origin/main` `f5edfd548`). Revision `FIX-1` resolves all `3 P1`, `7 P2`, and `5 Nit` findings from the independent `TIER_DEEP` plan review. No source, test, release-state, or public doc files were modified during planning.
> **Dependency gate:** Slice `10` (`BASELINE-SECURITY-CI-AND-HYGIENE`) lands on `dev/0.8.39` before Slice `20` executes so lockfiles, `security-audit.yml`, `check-test-target-coverage.py` wiring in `scripts/agent-lint.sh`, and `test_slice58_benchmark_integrity.py` wiring in `scripts/agent-test.sh` are already active.

---

## 1. Slice Prep — Goals, Non-Goals & Strict Execution Order

### Goals

1. Close all **8 actionable items** from [`remediation-backlog-0.8.35-0.8.38.md`](../remediation-backlog-0.8.35-0.8.38.md) (`EXT-P2-03`, `EXT-P1-03`, `EXT-P2-06`, `EXT-P2-02`, `FOLLOWUP-02`, `FOLLOWUP-03`, `FOLLOWUP-01`, `EXT-P1-02`) with independent confirmation at HEAD, strict TDD `RED → GREEN` regression proof, sibling-path audits, and independent `TIER_DEEP` adversarial review of every diff.
2. Eliminate **self-referential test gaps**: prove pre-allocation refusal via a Rust `#[global_allocator]` spy (`EXT-P2-06`), prove real `Vec::capacity()` + key/BTreeMap overhead bounds independently of the pool's own counter (`EXT-P2-02`), and prove real multi-chunk rollback via the production batch-delete caller (`EXT-P2-03`).
3. Enforce a single crash-safe, cross-OS, idempotent, pre-dispatch spending authority covering **every** billable stage across `ReaderJudgeClient` and adapter-internal LLM/reranker/embedder calls (`EXT-P1-03`) — plus a single mechanical campaign-level `$25.00 USD` cap wrapper — before spending a dollar of the Gate 1 authorization.
4. Execute the Gate 1 (`seq-456`, `G1-PAID-BENCHMARK-SPEND`) **`<= $25.00 USD`** replacement benchmark campaign (`EXT-P1-02` Track 3 + `FOLLOWUP-01` Track 1/2) **only after** Waves `20A` and `20B` merge with independent `TIER_DEEP` `APPROVE`, retaining durable per-query rankings and spend ledgers; fall back honestly to `PENDING_AUTHORIZED_BENCHMARK_EXECUTION` / `BLOCKED_EXTERNAL_DEPENDENCY` if any external key, corpus, runtime venv, or driver binary is absent on the execution host.
5. Deliver the filled **8-row Consolidated Closeout Matrix** using only the backlog's explicit disposition tokens.

### Non-Goals

- Zero `SCHEMA_VERSION` changes (`SCHEMA_VERSION = 41` unchanged; zero DDL, zero data migrations).
- Zero `0.8.39` feature work (`PR-14`, `read.catalog()`, `F3`, `1F`, `PR-10`, Spike `3a` belong to Slices `30`–`53`).
- Zero silent repair of corrupt packed-vector metadata during normal deletion (`EXT-P2-03`).
- Zero edits to public reference docs (`docs/reference/*`, `docs/concepts/index.md`, `docs/operations/index.md`, `S6-01`/`S6-02`), which stay aligned with `public_docs_target_release = "0.8.38"` until Slice `60`. Only `docs/benchmarks/index.md` (and a minimal qualification phrase in `docs/index.md` if needed to avoid contradicting `benchmarks/index.md`) is updated in Slice `20`.
- Zero unapproved spend above `$25.00 USD` (`seq-456`); Waves `20A` and `20B` maintain **`$0.00`** paid API spend.
- Zero changes to publication holds (`publication_authorized: false`, `pages_publication_authorized: false`).
- Zero edits to `/home/coreyt/projects/fathomdb` directly; all writers operate in isolated linked worktrees under `/mnt/data/worktrees/`.

### Strict Execution Order & Parallelizable Wave Decomposition

Required backlog dependency order:

`EXT-P2-03` → `EXT-P1-03` → `EXT-P2-06` → `EXT-P2-02` → `FOLLOWUP-02` → `FOLLOWUP-03` → `FOLLOWUP-01` → `EXT-P1-02`

Because the Rust engine items (`EXT-P2-03`, `EXT-P2-06`, `EXT-P2-02`) and the experiments/docs items (`EXT-P1-03`, `FOLLOWUP-02`, `FOLLOWUP-03`, `FOLLOWUP-01`, `EXT-P1-02` code/tests) have **completely disjoint file ownership**, Slice `20` decomposes cleanly into three waves (respecting `AGENTS.md` §7: **one writer per checkout**):

| Wave | Worktree & Spend | Ordered Commits | Gate to Proceed |
| --- | --- | --- | --- |
| **Wave 20A** *(Rust Engine Integrity & Memory Bounds)* | `/mnt/data/worktrees/fathomdb-0.8.39-s20-rust` (`$0.00`) | **20A-1:** `EXT-P2-03` → **20A-2:** `EXT-P2-06` → **20A-3:** `EXT-P2-02` | Targeted `cargo nextest run`, `check-test-target-coverage.py`, `cargo clippy`, independent `TIER_DEEP` diff review (`APPROVE`) |
| **Wave 20B** *(Experiments Instrumentation, Receipt/Scope/Metric Fixes & Doc Qualification)* | `/mnt/data/worktrees/fathomdb-0.8.39-s20-exp` (`$0.00`) | **20B-1:** `EXT-P1-03` → **20B-2:** `FOLLOWUP-02` → **20B-3:** `FOLLOWUP-03` → **20B-4:** `FOLLOWUP-01` (code + receipt metadata + `docs/benchmarks/index.md` qualification) → **20B-5:** `EXT-P1-02` (8-case metric matrix + per-query `rankings.jsonl` writer + campaign budget wrapper; hold notice preserved) | Pure-unit `pytest`, `test_agent_test_tiers.sh`, owned-wheel build + native `pytest` (`test_slice25_ws1.py`, `test_slice20_track3_native.py`, `test_slice60_checkpoints.py`), `agent-lint-docs.sh`, `check-public-doc-truth.py`, independent `TIER_DEEP` diff review (`APPROVE`) |
| **Wave 20C** *(Gated Replacement Benchmark Campaign)* | Merged `dev/0.8.39` (**`<= $25.00 USD` hard cap**, `seq-456`) | **20C-0:** Read-only host dependency probe → **20C-1:** `$0.00` Track 3 (`fathomdb`, `kuzu`, `surrealdb`) → **20C-2:** `FOLLOWUP-01` Track 1 `dc-live-smoke` + Track 2 (`fathomdb`, `naive-rag`, available `mem0`/`graphiti`) → **20C-3:** `EXT-P1-02` Track 3 `hipporag2-v3` (only if pre-step worst-case feasibility check, remaining cap & venv permit) → **20C-4:** Update `docs/benchmarks/index.md` (incl. cumulative spend ledger at `:174`, and `docs/index.md:23,70` link wording) strictly from verified receipts | **HARD GATE:** Both Wave `20A` AND Wave `20B` merged on `dev/0.8.39` with `APPROVE` review verdicts before any paid call; mechanical campaign-level `SharedBudgetAuthority` wrapper enforced; independent `TIER_DEEP` review of final receipts + doc diffs |

> If executed serially in one checkout instead of parallel worktrees, execute in exact backlog order (`20A-1` → `20B-1` → `20A-2` → `20A-3` → `20B-2` → `20B-3` → `20B-4` → `20B-5` → `20C`).

### Draft Requirements & Acceptance Criteria (Local to Slice `20`)

- **REQ-S20-01 (`EXT-P2-03`):** Every packed-vector mutator validating a loaded chunk enforces `active_mask_popcount(0..row_count) == live_count` before any destructive write (building on `validate_chunk_blobs:551-560`'s existing trailing-padding-bit guard); multi-chunk batch deletions validate all target chunks (and defer `unlocated` deletions) before mutating any table, rolling back atomically via savepoint and preserving unrelated chunk/loc/f32/SQ8/attr rows.
- **REQ-S20-02 (`EXT-P1-03`):** All billable stages (answer, judge, adapter-internal LLM, reranker, and remote embedder calls, including Gemini `thoughts_token_count` billed conservatively at the output rate) reserve conservative worst-case prompt+completion cost under one shared cross-OS (`fcntl.flock` / `msvcrt.locking`, fail-closed on unsupported OS) durable `CheckpointStore`-backed `SharedBudgetAuthority` before dispatch; missing `usage_metadata` never falls back to `len//4`; dangling pre-dispatch reservations stay charged on crash/resume; `CheckpointStore.totals()` never double-counts ledger-owned items; repeated resume never double-counts or resets spend; dry-run conflicts (`client.dry_run and not hipporag_dry_run`) and unwrappable/unpriced/unknown-embedder providers fail closed; all 9 adapters handle `(BudgetExceededError, UnboundedSpendingError)` with blocked summaries.
- **REQ-S20-03 (`EXT-P2-06`):** FTS5 `highlight()` results are inspected via borrowed `row.get_ref(0)` byte slice, length-checked against `TextLedger` **before** UTF-8 copying or owned allocation, and parsed directly from the borrowed `&str` with zero owned `marked: String` allocation; span `Vec` growth is checked by clamped `next_cap.min(cap_elems)` + `reserve_exact` (exact boundary succeeds, 1-byte-over fails) plus outer `Vec<Vec<(u32, u32)>>` capacity.
- **REQ-S20-04 (`EXT-P2-02`):** `MigrationPartitionBufferPool` charges actual `Vec::capacity()` (including projected doubling delta checked before `push()` without self-evicting the target partition) for row buffers, vectors, attrs, `String` capacities, single-copy `Arc<PartitionKey>` keys, and exact `BTreeMap` + `BTreeSet` entry overhead; starts low-occupancy partitions at `Vec::with_capacity(1)`; flushes single rows exceeding `max_bytes` directly so retained `peak_bytes <= max_bytes`; evicts in `O(log P)` time with `(bytes DESC, key ASC)` tie-breaking; preserves deterministic migration output and row bijection.
- **REQ-S20-05 (`FOLLOWUP-02`):** `sdk_benchmark.py` (and `sdk_scoreboard.py:145-162`) derive effective `cache_state`, `warmup_per_query`, `per_query_open`, and `cache_scope` (`process_init_only` vs uncontrolled OS page cache) directly from the actual execution path — including the `requested="steady_after_declared_warmup", effective_warmup_per_query=0, is_cold_open=False` branch — retain `requested_sampling` separately when overridden, and reject contradictory plan combinations at validation time.
- **REQ-S20-06 (`FOLLOWUP-03`):** Every Track 3 adapter (`fathomdb`, `kuzu`, `surrealdb` + `comp-surrealdb-driver`, `hipporag2`) and `slice60_checkpoints.py` reports structured `ScopeObservation` in `summary.json`, `checkpoints.jsonl`, and `rankings.jsonl` capturing raw pre-filter counts, foreign/unknown/unmappable/ambiguous-body counts, and explicit mode (`native_scope_constrained` | `adapter_post_filtered` | `driver_post_filtered` | `unavailable`), keeping `result["metrics"]` strictly closed-key finite numeric (`competitive_run.validate_result:308-321`) and failing closed (`status="blocked"`, `reason="scope_observation_unavailable"`) when raw observations are unavailable.
- **REQ-S20-07 (`FOLLOWUP-01`):** Historical Track 1/2 Grounded and Attribution scores (and narrative claims at `docs/benchmarks/index.md:98`) produced by pre-`0.8.38` evidence-blind judges are explicitly withdrawn/qualified in `docs/benchmarks/index.md` while keeping valid operational metrics; Track 4 extractive `groundedness` is labeled extractive; all future judge receipts record `judge_methodology` (`evidence_and_citations_v2_live` | `evidence_and_citations_v2_dry_run` | `legacy_no_evidence_v1`), `evidence_supplied`, `cited_ids_supplied`, `dry_run_heuristic`, and uniformly computed `evidence_item_count`.
- **REQ-S20-08 (`EXT-P1-02`):** All 4 Track 3 adapters pass the full 8-case IR metric matrix and cross-adapter identical-ranking parity, document empty-relevance/unanswerable semantics explicitly, persist closed-schema SHA-256-linked per-query `rankings.jsonl` plus per-input `inputs_sha256`, `product_version` / `fathomdb_version`, and `max_returned_candidates` in `summary.json`, and keep historical `0.8.35` Track 3 IR figures withdrawn until validated replacement receipts land.

### Prerequisites Discovered During Planning

1. **Slice `10` landing:** `scripts/agent-test.sh` registers pure-unit `experiments/tests/test_slice58_benchmark_integrity.py` in `experiment_track_runner_command` (`scripts/agent-test.sh:464-492`) and `scripts/agent-lint.sh` runs `scripts/check-test-target-coverage.py`. Any new real-DB Python test file (`experiments/tests/test_slice20_track3_native.py`) belongs in `experiment_native_runner_command` (`scripts/agent-test.sh:499-510`) so `scripts/tests/test_agent_test_tiers.sh:275-313` remains green (no top-level `import fathomdb` in fast tier).
2. **Checkout `.venv` absent in current worktree:** `/mnt/data/worktrees/fathomdb-0.8.39/.venv` does not exist yet (system `/usr/bin/python3` lacks `google.genai`, `tiktoken`, `kuzu`, `hipporag`, `mem0`, `graphiti_core`, `fathomdb`). Provision checkout-owned `.venv` via `bash scripts/setup-python-owned.sh --provision` inside the Wave `20B` worktree before running native Python tests (`test_slice25_ws1.py`, `test_slice20_track3_native.py`, `test_slice60_checkpoints.py`) (`AGENTS.md` §3).
3. **External benchmark host assets not mounted/visible inside sandbox:**
   - Inside this sandbox, `/mnt/data/` mounts only `worktrees/`. `fathomdb-0.8.35-bench` does **not** exist under `/mnt/data/worktrees/`.
   - `/home/coreyt/projects/fathomdb/data/corpus-data` is a symlink to `/mnt/data/fathomdb/corpus-data` (not mounted here).
   - `DEFAULT_TRACK23_PYTHON` (`/mnt/data/fathomdb-track23-venv/bin/python`) and `DEFAULT_HIPPORAG_PYTHON` (`/mnt/data/fathomdb-hipporag-venv/bin/python`) are not visible here.
   - `~/.cache/fathomdb-comp/` does **not** exist (only `~/.cache/fathomdb/{embedders,onnxruntime,reranker}` and `~/.cache/graphiti/` exist).
   - `comp-surrealdb-driver` is not pre-built in `target/release` (`surreal` CLI is also unset); driver tests in `scripts/agent-test.sh:532-534` are opt-in behind `SURREALDB_DRIVER_TESTS=1`.
   - `GEMINI_API_KEY` and `GOOGLE_API_KEY` are unset in this session.
   - Therefore Wave `20C-0` MUST perform a host-level read-only probe before attempting any live campaign or deciding `BLOCKED_EXTERNAL_DEPENDENCY`.
4. **Existing test compatibility guards (`FOLLOWUP-02`):**
   - `tests/experiments/test_slice25_ws1.py:301,313` asserts `loaded["sampling"]["cache_state"] == "cold"`.
   - `experiments/sdk_scoreboard.py:145-148` strictly requires `execution["sampling"] == {**plan["sampling"], "timeout_ms": 30000}`, and `tests/experiments/test_sdk_scoreboard.py:87-94` constructs `warmup_per_query: 0` with `cache_state: "steady_after_declared_warmup"` (`tests/experiments/test_sdk_benchmark.py:72` also uses `"steady_after_declared_warmup"`). Wave `20B-2` owns `experiments/sdk_scoreboard.py` alongside `experiments/sdk_benchmark.py` so both stay consistent!
   - `experiments/tests/test_slice58_benchmark_integrity.py:610-672` invokes `sdk_benchmark._cell(...)` directly with `cache_state="steady_after_declared_warmup"`, `warmup_per_query=3`, `use_default_embedder=True`.
5. **Existing test compatibility guard (`EXT-P2-03`):** `src/rust/crates/fathomdb-engine/src/packed_vector/tests.rs:2257-2309` (`s58_ext_p2_04_compact_streams_and_stops_at_max_chunks_limit`) injects `live_count = 0` on chunk 2 and expects `compact_dead_chunks(..., Some(1))` to stop before reading chunk 2, then fail closed on the next call. Validating popcount after `load_chunk_row` inside `compact_dead_chunks_on_conn` (`mod.rs:2490`) preserves that exact contract.
6. **Closed result-schema guard (`FOLLOWUP-03`):** `experiments/competitive_run.py:308-321` (`validate_result`) strictly rejects `None` values, booleans, non-finite floats, and unknown keys inside `result["metrics"]`. Never place `scope_isolation_violations = None` or `scope_observation_complete` inside `result["metrics"]`.

---

## 2. File Ownership & Blast Radius

| Wave / Item | Owned Files (Verified at HEAD `4a57cd737`) | Blast Radius & Contract Guards |
| --- | --- | --- |
| **20A-1 · `EXT-P2-03`** | `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs` (`:551-560` existing padding check, `:1198-1265`, `:1406`, `:1489`, `:1563`, `:1842-1874`, `:1912`, `:1976`, `:2066-2243`, `:2245-2350`, `:2490-2558`), `src/rust/crates/fathomdb-engine/src/packed_vector/tests.rs` (`:2209-2309` + new batch/mutator/rollback tests) | Callers verified: `vector_storage.rs:1125-1160` (`delete_vector_record_rows_batch`) ← `projection_registry.rs:432-439` (erasure batch path). No public API or schema changes. |
| **20A-2 · `EXT-P2-06`** | `src/rust/crates/fathomdb-engine/src/snippet_query.rs` (`:73-230`), `src/rust/crates/fathomdb-engine/src/search/fusion_stage.rs` (`:647-683` checked multiplication), `src/rust/crates/fathomdb-engine/src/unit_tests/snippet_query_tests.rs` (`:13-93` + all new unit tests — **no** inline `#[cfg(test)]` in `snippet_query.rs`), **new** `src/rust/crates/fathomdb-engine/tests/ext_p2_06_prealloc.rs` (isolated `#[global_allocator]` spy matching `slice50_lightweight_hydration.rs:13-59`, auto-discovered via `autotests = true`) | Read-check `collapse/hydrate.rs:10-38,67-80` & `collapse/mod.rs:177` (`bound_error()`). Run `python3 scripts/check-test-target-coverage.py`. |
| **20A-3 · `EXT-P2-02`** | `src/rust/crates/fathomdb-engine/src/migration_runner.rs` (`:466-623`, `:848-890`, `:4588-4645` + new pool & `legacy-vec0-migrate` tests) | Default build + `--features legacy-vec0-migrate` both compile and pass (`migration_runner.rs:461,466-580,768-777`). Zero schema or migration behavior change for healthy DBs. |
| **20B-1 · `EXT-P1-03`** | `experiments/adapters/_common.py` (`:98-318`, `:320-363`, `:445-797`), `experiments/adapters/graphiti_track2.py` (`:112-316`, `:330-560`), `experiments/adapters/mem0_track2.py` (`:147-225`, `:238-516`), `experiments/adapters/hipporag2_track3.py` (`:42-263`, `:450-733`), `experiments/adapters/fathomdb_track2.py` (`:50-65`, `:195-248`), `experiments/adapters/naive_rag_track2.py` (`:327-335`, `:402-455`), `experiments/adapters/fathomdb_track3.py` (`:266-281`, `:478-515`), `experiments/adapters/kuzu_track3.py` (`:445-490`), `experiments/adapters/surrealdb_track3.py` (`:244-260`, `:340-382`), `experiments/adapters/sqlite_fts5.py` (`:478-503`, `:584-625`), `experiments/competitive_runner.py` (`:29-51`, `:108-119`, `:429-443` audit), `experiments/tests/test_slice58_benchmark_integrity.py` (`:203-314`, `:805-882` + new tests) | Must preserve zero top-level `import fathomdb` in `test_slice58_benchmark_integrity.py` and `dry_run=True` default. Keep `experiments/AGENTS.md` schema compatibility (`experiments.record.v1`, `experiments.index-row.v1`). |
| **20B-2 · `FOLLOWUP-02`** | `experiments/sdk_benchmark.py` (`:503-536`, `:1299-1324`, `:1817-1820`, `:1896-1934`, `:1968-2057`, `:2166-2195`, `:2248-2286`), `experiments/sdk_scoreboard.py` (`:145-162` accept `requested_sampling` + derived effective `sampling`), `experiments/tests/test_slice58_benchmark_integrity.py` (`:552-673` + new tests) | Verify compatibility with `tests/experiments/test_sdk_benchmark.py:72,177`, `tests/experiments/test_sdk_scoreboard.py:87-94`, `tests/experiments/test_slice25_ws1.py:217-366,549,589`. |
| **20B-3 · `FOLLOWUP-03`** | `experiments/adapters/_common.py` (`:945-973`), `experiments/adapters/hipporag2_track3.py` (`:156-188`, `:209-248`, `:546-576`, `:661-682`), `experiments/adapters/kuzu_track3.py` (`:374-443`, `:503-528`), `experiments/adapters/surrealdb_track3.py` (`:304-338`, `:398-423`), `experiments/comp_drivers/surrealdb/src/main.rs` (`:343-351`, `:363-520`), `experiments/adapters/fathomdb_track3.py` (`:447-464`, `:531-556`), `experiments/slice60_checkpoints.py` (`:95-101`, `:361-386`), `experiments/tests/test_slice58_benchmark_integrity.py` (`:679-766` + pure-unit per-adapter tests), **new** `experiments/tests/test_slice20_track3_native.py` (real-DB `fathomdb` Track 3 test), `scripts/agent-test.sh` (`:499-510` register `test_slice20_track3_native.py` ONLY in `experiment_native_runner_command`) | Must pass `bash scripts/tests/test_agent_test_tiers.sh` and preserve closed finite-numeric `result["metrics"]` (`competitive_run.validate_result:308-321`). Do not touch root workspace `Cargo.lock` when working on `comp-surrealdb-driver`. |
| **20B-4 · `FOLLOWUP-01`** | `experiments/adapters/_common.py` (`:671-787` judge receipt fields), `experiments/adapters/{fathomdb_track2,naive_rag_track2,graphiti_track2,mem0_track2,sqlite_fts5,fathomdb_track3,kuzu_track3,surrealdb_track3,hipporag2_track3}.py` (persist `judge_methodology`), `docs/benchmarks/index.md` (`:21-34`, `:62-100`, `:138`, `:174`), `experiments/tests/test_slice58_benchmark_integrity.py` (`:367-473` + new tests) | Run `bash scripts/agent-lint-docs.sh` and `python3 scripts/check-public-doc-truth.py` after editing `docs/`. Keep `test_ext_p1_02_docs_benchmarks_track3_hold_notice_present` green. |
| **20B-5 · `EXT-P1-02` *(code/tests/wrapper)*** | `experiments/adapters/_common.py` (`:799-869` docstrings/empty-rel semantics + `recompute_track3_metrics_from_rankings`), `experiments/adapters/{fathomdb,kuzu,surrealdb,hipporag2}_track3.py` (closed-schema SHA-256-linked `rankings.jsonl` + `inputs_sha256` + `product_version`/`fathomdb_version` + `max_returned_candidates` + `all_queries`/`answerable_only` + `adapter_capabilities`), **new** `experiments/run_s20_campaign.py` (mechanical `$25.00 USD` campaign budget wrapper consuming `SharedBudgetAuthority`), `experiments/tests/test_slice58_benchmark_integrity.py` (`:104-196` + 8-case suite + cross-adapter parity + wrapper cap tests), `experiments/tests/test_slice20_track3_native.py` (real-DB ranking + `rankings.jsonl` proof) | Preserve `docs/benchmarks/index.md:104-126` hold notice until Wave `20C` produces verified replacement receipts. |
| **20C · Campaign & Docs** | External artifacts under `/mnt/data/fathomdb/runs/0.8.39-s20/` (never raw corpora in git per `experiments/AGENTS.md`), `docs/benchmarks/index.md` (incl. `:98` narrative & `:174` cumulative spend ledger; plus `docs/index.md:23,70` qualification phrase if updated) | Strictly gated on Wave `20A` + `20B` `APPROVE` and mechanical `<= $25.00 USD` wrapper (`seq-456`). |

---

## 3. Exact Design & Independent Confirmation at HEAD (`4a57cd737`)

### 3.1 `EXT-P2-03` — Batch Packed-Vector Deletion & Sibling Mutator Audit (`CONFIRMED`)

- **Confirmed root cause at HEAD:**
  - `delete_rowids_batch_by_conn` (`packed_vector/mod.rs:2121-2152`) calls `validate_row_loc_slot` (`:1842-1874`) per target slot, immediately executes `DELETE FROM _fathomdb_vector_row_loc` and `DELETE FROM _fathomdb_vector_f32` (`:2129-2139`), computes `new_live = c.live_count.saturating_sub(slots.len())` (`:2141`), and deletes the chunk + SQ8 + attrs tables when `new_live == 0` (`:2142-2152`) without validating `active_mask` popcount == `c.live_count`.
  - Also `unlocated` rowid deletions (`:2112-2120`) currently execute **before** validating any chunk in `by_chunk`.
  - Singleton batch calls `delete_rowid_by_conn` (`:2073-2075`), and `vector_storage.rs:1125-1160` delegates `cursors.len() == 1` to `delete_vector_record_rows` (`:1132-1134`) and `>= 2` to `delete_rowids_batch_by_conn` (`:1158`). Production caller: `projection_registry.rs:438`.
- **Complete sibling mutator audit (all `load_chunk_row` callers across `src/rust/crates/fathomdb-engine/src/`):**
  1. `delete_rowids_batch_by_conn` (`mod.rs:2122`) — **DESTRUCTIVE, missing popcount check.**
  2. `delete_rowid_on_conn` (`mod.rs:2264-2287`) — has inline popcount check (plus redundant single-bit check at `:2267-2272` after `validate_row_loc_slot`); refactor to shared helper.
  3. `upsert_batch_with_source_type_on_conn` (`mod.rs:1489`, chunk append at `:1563,1632`) — **MUTATOR, increments `c.live_count += 1` without validating popcount == `c.live_count`.**
  4. `compact_dead_chunks_on_conn` (`mod.rs:2490-2557`) — **DESTRUCTIVE, deletes source chunk at `:2548-2556` without validating popcount == `c.live_count` on loaded chunk.** (Preserve early-stop behavior at `:2433-2446` tested by `s58_ext_p2_04`.)
  5. `update_eligibility_for_rowid_on_conn` (`mod.rs:1912`) — mutator (recomputes zone maps from `active_mask`; validate via shared helper).
  6. `update_attrs_for_rowid_on_conn` (`mod.rs:1976`) — mutator (rewrites attrs; validate via shared helper).
  7. `requantize_bins_inner` (`mod.rs:1406`) — mutator (rewrites `bin_blob` over active slots; validate via shared helper).
  8. Read paths `load_chunk_row_with_meta` (`:3061`, `grouped.rs:127`) and `get_bin_blob` (`:3173`) — untouched (keep read paths fast; `verify_chunk_slots` at `:3491` keeps its own exhaustive check and error message).
- **Exact design:**
  - Add a single centralized helper:

    ```rust
    fn validate_active_mask_popcount(
        chunk_id: i64,
        c: &ChunkRow,
        op: &str,
    ) -> Result<usize, PackedVecError>
    ```

    Note that `validate_chunk_blobs` (`mod.rs:551-560`) already rejects non-zero trailing padding bits beyond `row_count`. `validate_active_mask_popcount` counts active bits across `0..c.row_count` (or `active_mask.iter().map(|b| b.count_ones() as usize).sum()` after `validate_chunk_blobs`) and verifies `active_popcount == c.live_count`, returning `CorruptChunk` naming popcount, `live_count`, and `op`, without mutating or repairing metadata.
  - In `delete_rowids_batch_by_conn`, run a **phase-1 pre-validation loop** over ALL `(chunk_id, entries)` in `by_chunk` (`load_chunk_row` → `validate_row_loc_slot` for every entry → `validate_active_mask_popcount` → `checked_sub(slots.len())` refusing `CorruptChunk` on underflow) **before** executing **any** `DELETE` — including moving the `unlocated` `_fathomdb_vector_f32` delete loop (`:2112-2120`) **after** phase-1 validation! Keep `SAVEPOINT fathomdb_packed_delete_batch` for atomic rollback if any later write fails.
  - Note: severity reassessment — requires pre-existing inconsistent `live_count` metadata (no spontaneous healthy-DB drift demonstrated), so keep **P2** unless implementation uncovers a healthy-path bug causing drift.
  - Call `validate_active_mask_popcount` right after `load_chunk_row` in `delete_rowid_on_conn` (removing redundant `:2267-2272`), `upsert_batch_with_source_type_on_conn` (`:1563`), `compact_dead_chunks_on_conn` (`:2490`), `update_eligibility_for_rowid_on_conn` (`:1912`), `update_attrs_for_rowid_on_conn` (`:1976`), and `requantize_bins_inner` (`:1406`).

### 3.2 `EXT-P1-03` — Shared Cumulative Spending Authority & Conservative Token Bound (`CONFIRMED`)

- **Confirmed root causes at HEAD:**
  - **Gap A (`_common.py:330-338, 542-549, 625-627, 756-758`):** `_estimate_tokens(text)` uses `(len(text) + 3) // 4`, which underestimates punctuation-heavy, JSON, code, CJK, and multi-byte UTF-8 prompts; `usage_metadata` absence falls back to that same underestimate (`:545`); `thoughts_token_count` (Gemini thinking tokens) is omitted; pre-dispatch `_check_budget` does not durably reserve cost before calling the provider.
  - **Gap B (split accounting + post-hoc checks + resume loss + subprocess gaps):**
    - `CheckpointStore.totals()` (`_common.py:295-303`) adds `self._items` costs for any `item_id` not appearing in `self._spend_entries`, creating a double-counting trap when spend entries use `op_id` or stage-level `item_id=None` / differing item keys!
    - `graphiti_track2.py:112-177, 231-281, 418-449, 538-544`: upfront batch runs ALL `pending_queries` before the answer/judge loop; post-hoc wrapper without pre-dispatch check or `max_output_tokens`; `GeminiEmbedder` (`:231-233`) is unmetered; `internal_tokens` is never persisted to `CheckpointStore`; `client.answer()` / `client.judge()` ignore `internal_usage`; `ingest_marker` (`:226,254`) resets internal spend to `0.0` on resume.
    - `mem0_track2.py:81-87, 147-215, 275-286, 350-366, 381-385, 404, 487-493`: post-hoc wrapper without pre-dispatch check or `max_output_tokens`; non-HuggingFace Gemini embedder (`:81-87`) is unmetered; `memory.search()` (`:404`) has no post-search authority sync before `client.answer()` (`:421`); `internal_usage` is never persisted to `CheckpointStore` and resets on resume past `ingest_marker`.
    - `hipporag2_track3.py:124-200, 465-508, 512-545, 583-598, 693-697`: allows `client.dry_run=True` with `hipporag_dry_run=False` (`:465-469`)! `subprocess.run` (`:482-504`) has **no `timeout=`**! `_BRIDGE_SCRIPT` runs without pre-dispatch reservation, `max_tokens` cap, or embedder allowlist/metering; `internal_cost_usd` is never persisted to `CheckpointStore` or seen by `client.answer()`/`client.judge()`; `:693-697` merges `internal_cost_usd` without checking `> client.cap_usd`; `:198-200` `max(post_cache_p, pre_cache_p + live_p)` risks double-counting cached tokens across resumes and loses tokens on crash.
    - Missing blocked-summary handlers: `fathomdb_track3.py`, `kuzu_track3.py`, `surrealdb_track3.py`, and `sqlite_fts5.py` do **not** catch `BudgetExceededError` / `UnboundedSpendingError` to persist a blocked summary cleanly (unlike `fathomdb_track2.py:212`, `naive_rag_track2.py:419`, `mem0_track2.py:436`, `graphiti_track2.py:432,487`, `hipporag2_track3.py:598`).
- **Exact design (`SharedBudgetAuthority` in `experiments/adapters/_common.py`):**
  1. **New exception `UnboundedSpendingError(RuntimeError)`** exported from `_common.py` alongside `BudgetExceededError`.
  2. **Conservative prompt-token upper bound (`estimate_prompt_tokens_upper_bound`) & thinking tokens:**
     - If a free exact counter hook (e.g., unit-test hook or explicitly opted-in `count_tokens` callback) is supplied, return `math.ceil(exact * 1.05) + 64`.
     - Default deterministic local bound (zero network cost, zero external tokenizer dep): `len(text.encode("utf-8")) + framing_overhead_tokens` (`256` tokens base overhead; for structured `messages`/`contents` lists, serialize every part including tool/schema JSON and add `128` per message).
     - Pricing table: `_INPUT_USD_PER_1M = 2.50`, `_OUTPUT_USD_PER_1M = 10.00` for pinned `gemini-hydrogen` / `gemini-4-hydrogen`; **fail closed** with `UnboundedSpendingError` on unknown models. Add conservative per-token embedding pricing (`gemini-embedding-001`, `models/text-embedding-004`).
     - **Gemini thinking tokens:** Extract `thoughts_token_count` (or `reasoning_tokens`) from `usage_metadata` whenever present and add it conservatively to `completion_tokens` (billed at the **output** rate `$_OUTPUT_USD_PER_1M`, never dropped!).
     - When provider `usage_metadata` omits prompt or completion counts, reconcile at the **reserved upper bound** (never `len//4`).
  3. **Cross-OS durable two-phase spend ledger (`checkpoints.spend.ndjson` with `op_id` deduplication):**
     - Implement `_acquire_ledger_lock(lock_path)` using **POSIX `fcntl.flock`** on Unix and **`msvcrt.locking`** on Windows (fail closed with `RuntimeError("unsupported OS for spend ledger locking")` if neither module exists — zero silently unlocked writes!).
     - Phase 1 (pre-dispatch, fsynced under lock): `{"op_id": ..., "state": "reserved", "stage": ..., "item_id": ..., "reserved_usd": ..., "max_prompt_tokens": ..., "max_output_tokens": ..., "model": ..., "cost_usd": reserved_usd}`. Refused with `BudgetExceededError` **before dispatch** iff `active_total_usd + worst_case_usd > cap_usd` (or in `dry_run=True` iff `worst_case_usd > 0.0`).
     - Phase 2 (post-dispatch, fsynced under lock): `{"op_id": ..., "state": "reconciled", "stage": ..., "item_id": ..., "cost_usd": actual_usd, "prompt_tokens": p, "completion_tokens": c, "thoughts_tokens": t, "total_tokens": p+c+t, "model": ...}`.
     - Definite pre-HTTP failure with zero provider contact writes `"state": "aborted_not_sent", "cost_usd": 0.0`. Post-dispatch crashes/timeouts leave `"reserved"` dangling so resume **fails closed** holding the full ceiling!
     - **`CheckpointStore.spend_totals()` & `CheckpointStore.totals()` fix (closes double-count trap!):**
       - `spend_totals()` reduces entries by `op_id` (latest terminal state wins; `"reserved"` keeps full ceiling; legacy entries without `op_id` are summed verbatim).
       - Once `self._spend_entries` is non-empty (i.e., `spend_ledger_path` owns billing for this run), `CheckpointStore.totals()` computes cost/token totals **exclusively** from `spend_totals()` and **never** adds `self._items` costs on top! Only legacy unattributed checkpoints with zero spend-ledger entries fall back to summing `self._items`. (Keep `completed` and `tool_calls` from `self._items`.)
     - Expose `store.reload_spend_ledger()` so parent processes pick up subprocess writes immediately.
  4. **Adapter integration (every billable stage shares ONE `SharedBudgetAuthority`):**
     - `ReaderJudgeClient` delegates `_check_budget`, `answer()`, `judge()` to `SharedBudgetAuthority` (backward-compatible constructor).
     - `graphiti_track2.py`:
       - Move per-query retrieval (`await graphiti.search(...)` / single-query helper reusing the open driver) **inside** the per-query loop so retrieval for query `k` cannot burn budget past query `k`'s `answer()`/`judge()` admission (no upfront batch draining the entire cap!).
       - Wrap `llm_client` (`aio.models.generate_content`, `models.generate_content`, `generate_response`), `cross_encoder`, AND `embedder` **pre-dispatch** to inject `max_output_tokens`, reserve conservatively, and reconcile post-call.
       - Remove separate `internal_usage` arithmetic (`:449,538-544`); derive `totals` and `internal_usage` breakdown strictly from `store.spend_totals()` filtered by `stage`.
     - `mem0_track2.py`: same pre-dispatch wrapping on `memory.llm` and remote `memory.embedder` (`!= "huggingface"`). Sync/verify `authority` before `client.answer()` and `client.judge()`; remove post-hoc `:488-493` merge; derive `totals` + `internal_usage` strictly from `store.spend_totals()`.
     - `hipporag2_track3.py`:
       - **Fail closed** with `ValueError("dry_run_budget_violation: ...")` if `client.dry_run and not hipporag_dry_run` (`:465-469`), and pass `client_dry_run` alongside `hipporag_dry_run` into `_BRIDGE_SCRIPT`.
       - Add explicit `timeout=int(settings.get("bridge_timeout_s", 1800))` to `subprocess.run` (`:482-504`), catching `subprocess.TimeoutExpired` to reload the spend ledger and return a blocked summary (leaving any in-flight `"reserved"` entry charged!).
       - Inside stdlib-only `_BRIDGE_SCRIPT`:
         - Use an explicit **local embedder allowlist** (e.g., `LOCAL_EMBED_MODEL_ALLOWLIST = {"facebook/contriever", "BAAI/bge-small-en-v1.5", "BAAI/bge-base-en-v1.5"}`). If `not dry_run` and `embed_model` is not in the local allowlist and not wrapped by a priced pre-dispatch hook, **fail closed** with `unbounded_provider_spend` **before** calling `hippo.index()`.
         - Append/fsync Phase 1 `"reserved"` (cross-OS `fcntl`/`msvcrt` locked against `spend_lock_path`) and Phase 2 `"reconciled"` entries into `spend_ledger_path` for every `chat.completions.create` call (injecting `max_tokens`), charging `thoughts_token_count` / `reasoning_tokens` if present.
         - Delete the broken `max(post_cache_p, pre_cache_p + live_p)` double-counter (`:124,198-200`).
       - Parent calls `store.reload_spend_ledger()` in a `finally:` block immediately after worker exit before invoking `client.answer()` / `client.judge()`.
     - **Blocked-summary handlers on ALL 9 adapters:** Add `except (_common.BudgetExceededError, _common.UnboundedSpendingError) as exc:` returning `status="blocked"`, `reason="budget_exceeded" | "unbounded_provider_spend"` with fsynced `summary.json` carrying `store.totals()` across `fathomdb_track2`, `naive_rag_track2`, `graphiti_track2`, `mem0_track2`, `sqlite_fts5` (note: `sqlite_fts5.py:485-502` already attaches `CheckpointStore` when `scoreboard == "answer"`!), `fathomdb_track3`, `kuzu_track3`, `surrealdb_track3`, and `hipporag2_track3`.

### 3.3 `EXT-P2-06` — Borrowed Pre-Allocation FTS5 `highlight()` Check (`CONFIRMED`)

- **Confirmed root causes at HEAD:**
  - `snippet_query.rs:154-160`: `row.get(0)` deserializes SQLite FTS5 `highlight()` into an owned Rust `Option<String>` **before** calling `ledger.check_transient(base)` at `:166`.
  - `snippet_query.rs:210-217`: `parse_marked_bounded` bounds logical `spans.len() + 1` rather than actual `Vec::capacity()` (Rust doubling can allocate nearly **2×** the checked bytes).
  - `snippet_query.rs:118-130`: `live_spans_bytes` counts `spans.len()`/`ts.len()` instead of `capacity()`, and omits `term_spans: Vec<Vec<(u32, u32)>>` outer vector capacity.
  - `search/fusion_stage.rs:649`: `grouped.hits.len() * (...)` should use `checked_mul`/`checked_add` before `FtsRows::with_capacity`.
- **Exact design:**
  - Inside `match_spans` (`snippet_query.rs:138-181`), eliminate the owned `marked: String` allocation completely:
    1. Inside `stmt.query_row(..., |row| { ... })`, call `let value = row.get_ref(0)?;`.
    2. Match `rusqlite::types::ValueRef::Null => return Ok(Ok(None))`, `ValueRef::Text(bytes) => { ... }`, else return `Err(InvalidColumnType)`.
    3. **Before** UTF-8 copying or span parsing, compute `marked_len = bytes.len()`. If `ledger` is `Some(l)`, call `l.check_transient(held_transient_bytes.saturating_add(marked_len))?` — failing immediately with `SnippetQueryError::Bound(bound_error())` (content-free `InvalidArgument`, `collapse/mod.rs:177`).
    4. Validate UTF-8 in place with zero copy via `std::str::from_utf8(bytes)`.
    5. Compute `max_spans_bytes = TextLedger::CAP_BYTES.saturating_sub(l.used()).saturating_sub(held_transient_bytes.saturating_add(marked_len))` and invoke `parse_marked_bounded(body, marked_str, open, close, Some(max_spans_bytes))` directly on the borrowed `&str`.
    6. **Exact-boundary clamped `Vec` growth in `parse_marked_bounded`:** Compute `cap_elems = max_spans_bytes / size_of::<(u32, u32)>()`. Before any `spans.push(...)` where `spans.len() == spans.capacity()`:
       - If `spans.len() >= cap_elems`, return `Err(bound_error())`.
       - Compute `next_cap = spans.capacity().max(2).saturating_mul(2).min(cap_elems)`.
       - Call `spans.reserve_exact(next_cap - spans.len())` (Wait: verify `Vec::reserve_exact` allocates `next_cap` or slightly more? Check `spans.capacity() * size_of::<(u32, u32)>() <= max_spans_bytes` right after — `reserve_exact` guarantees at least `next_cap`, and stdlib `RawVec` rounds exact requests without doubling on `reserve_exact` in Rust; asserting capacity check in the unit test catches exact-boundary cases like `cap_elems = 5, len == 4` where unclamped doubling to `8` would falsely reject!).
    7. In `snippets_for_hits` (`:118-130`), track `spans.capacity() * size_of::<(u32, u32)>()`, each `ts.capacity() * size_of::<(u32, u32)>()`, AND `term_spans.capacity() * size_of::<Vec<(u32, u32)>>()` (checking before `Vec::with_capacity(terms.len())` as well!).
    8. Keep `collapse/hydrate.rs:10-38,67-80` unchanged; `snippets_for_hits` checks against the exact same `TextLedger` (`fusion_stage.rs:666`).
- **Pre-allocation proof strategy (matching repo convention!):**
  - Keep all pure unit tests in `src/rust/crates/fathomdb-engine/src/unit_tests/snippet_query_tests.rs` (**no** inline `#[cfg(test)]` in `snippet_query.rs`).
  - Add isolated integration test binary `src/rust/crates/fathomdb-engine/tests/ext_p2_06_prealloc.rs` (auto-discovered via `autotests = true`) using the repo's exact **`AtomicBool` + `AtomicUsize`** `#[global_allocator]` meter pattern from `tests/slice50_lightweight_hydration.rs:13-59`, run with `--test-threads=1` (no `thread_local!` inside `#[global_allocator]`, avoiding re-entrancy panics!).
  - Measure extra allocation delta inside real `Engine::search` (with `collapse` + `snippet`, `4 MiB` repeated `"fox "` body → `~10 MiB` FTS5 highlight expansion) comparing `highlights=true` vs `highlights=false` (or scoping `allocated(...)` strictly around the search phase above the `4 MiB` hydrated body):
    - **RED:** `row.get::<_, String>(0)` allocates **`>= 10 MiB` extra** (`>= 14 MiB` total search allocation) before returning `InvalidArgument`.
    - **GREEN:** `row.get_ref(0)` rejects with `InvalidArgument` with **extra highlight delta `< 64 KiB`** (`< 4.5 MiB` total search allocation, never touching the `10 MiB` marked string on the Rust heap!). *(Note: also verify `unit_tests/snippet_query_tests.rs` tests the exact `5 MiB` `"fox "` → `12.5 MiB` counterexample directly against `snippets_for_hits`.)*

### 3.4 `EXT-P2-02` — `MigrationPartitionBufferPool` Capacity & Key Accounting (`CONFIRMED`)

- **Confirmed root causes at HEAD:**
  - `migration_runner.rs:482-498`: `OwnedMigratedRow::estimated_bytes()` counts `.len()` only, omitting `Vec::capacity()` and `String::capacity()`.
  - `migration_runner.rs:552`: `Vec::with_capacity(self.flush_cap.min(64))` eagerly allocates 64 `OwnedMigratedRow` slots per newly seen partition (~6.9 KiB/partition on 64-bit platforms → ~68 MiB for 10,000 single-row 384-dim partitions).
  - `migration_runner.rs:502,540,551`: `BTreeMap<(String, String, String), (Vec<OwnedMigratedRow>, usize)>` excludes owned key `String` capacities and BTree node/entry overhead.
  - `migration_runner.rs:536-541`: eviction does an `O(P)` linear `.iter().max_by(...)` scan on every pressure flush (`O(N·P)` at 10,000 single-row partitions!).
- **Exact design & documented memory envelope:**
  - Store `type PartitionKey = (String, String, String);` wrapped in **`Arc<PartitionKey>`** (single allocation per active partition), shared by:
    - `buffers: BTreeMap<Arc<PartitionKey>, PartitionEntry>`
    - `evict_order: BTreeSet<(usize, std::cmp::Reverse<Arc<PartitionKey>>)>`
    - Calling `evict_order.pop_last()` (or `.last().cloned()`) yields **largest `charged_bytes` first, breaking ties by `key ASC`** (`(bytes DESC, key ASC)` — matching the existing `max_by` tie-break at `:539`!) in **`O(log P)`** time with zero duplicate key strings!
  - **Covered envelope (`<= max_bytes`, default `MAX_MIGRATION_BUFFER_BYTES = 64 MiB`):**
    1. `row_reserved_bytes(row)`:

       ```text
       row.vector.capacity() * size_of::<f32>()
       + row.status.capacity()
       + row.attrs.capacity() * size_of::<(String, String)>()
       + sum(k.capacity() + v.capacity() for (k, v) in &row.attrs)
       ```

       *(Inline `OwnedMigratedRow` struct bytes are charged via `entry.rows.capacity() * size_of::<OwnedMigratedRow>()` so nothing is double-counted.)*
    2. `partition_key_bytes(key)`:

       ```text
       size_of::<PartitionKey>() + key.0.capacity() + key.1.capacity() + key.2.capacity() + 16 /* ArcInner header */
       ```

    3. `BTREE_ENTRY_OVERHEAD_BYTES` (unified with `Arc<PartitionKey>`):

       ```text
       size_of::<(Arc<PartitionKey>, PartitionEntry)>()
       + size_of::<(usize, std::cmp::Reverse<Arc<PartitionKey>>)>()
       + 64 /* conservative BTreeMap + BTreeSet node slack per partition */
       ```

  - **Projected `Vec` capacity doubling delta before `push()` (no self-eviction!):**
    - For a new partition: start with `Vec::with_capacity(1)` (1 slot instead of 64; cuts 10k single-row partition row-array reserve from `~68 MiB` to `~1.1 MiB`!).
    - For an existing partition with `len == cap`: compute the projected capacity delta `projected_delta = (cap.max(1).saturating_mul(2) - cap) * size_of::<OwnedMigratedRow>()` (plus `row_reserved_bytes`), i.e., `total_needed = row_reserved_bytes + projected_delta`!
    - Evict from `evict_order` while `self.total_bytes + total_needed > self.max_bytes`, **explicitly guarding against evicting `key` itself** (if `key` is the only remaining partition or the largest partition to evict: flush `key` directly, insert `row` into a fresh `Vec::with_capacity(1)` entry — or flush `row` immediately if `new_entry_bytes(row, key) > self.max_bytes` — never leaving a dangling target reference or re-creating a capacity hole!).
    - After `entry.rows.push(row)`, recompute `entry.charged_bytes` from **actual** `entry.rows.capacity()` and update `evict_order` and `total_bytes`.
  - **Single-row `>= max_bytes` & `peak_bytes` semantics:**
    - Document explicitly on `MigrationPartitionBufferPool::peak_bytes` that `peak_bytes` tracks **retained pool bytes** (not transient single-row flush RSS).
    - If a single row + its fresh `Vec::with_capacity(1)` + `Arc<PartitionKey>` + `BTREE_ENTRY_OVERHEAD_BYTES` exceeds `self.max_bytes`, flush all existing partitions first, then flush that single row directly via `flush_fn` without inserting into `self.buffers`, preserving migration correctness and `peak_bytes <= self.max_bytes`.
  - **Excluded / transient allocations (documented):** SQLite page cache, `flush_migrated_partition_buffer`'s transient `attr_slices`/`items` (`:591-608`), and `PackedVectorStore` chunk staging buffers sit outside `MigrationPartitionBufferPool::total_bytes`.

### 3.5 `FOLLOWUP-02` — Effective vs Requested `cache_state` Receipts (`CONFIRMED`)

- **Confirmed root cause at HEAD:** `experiments/sdk_benchmark.py:1897-1904` computes `is_cold_open` and forces `effective_warmup_per_query = 0` with fresh per-query subprocesses (`:1972-1991`), yet `:1921,1932` pass planned `plan["sampling"]["cache_state"]` and `:2248-2256` writes `resolved_sampling = {**plan["sampling"], "warmup_per_query": effective_warmup_per_query, "timeout_ms": 30000}`. Additionally, `experiments/sdk_scoreboard.py:145-148` strictly requires `execution["sampling"] == {**plan["sampling"], "timeout_ms": 30000}` and `tests/experiments/test_sdk_scoreboard.py:87-94` passes `warmup_per_query=0` with `cache_state="steady_after_declared_warmup"`.
- **Exact design:**
  - Add pure helper `_derive_effective_sampling(plan_sampling, case, *, is_cold_open, per_query_open, effective_warmup_per_query) -> dict[str, Any]` (shared by `sdk_benchmark.py` and `sdk_scoreboard.py`!):
    - `cache_state`:
      1. `is_cold_open == True` → `"process_cold_open"` (`cache_scope="process_init_only"`, `isolation_mode="fresh_subprocess_per_query"`, `os_page_cache_dropped=False`).
      2. `requested == "first_pass_after_populated_reopen"` (`effective_warmup_per_query == 0`) → `"first_pass_after_populated_reopen"` (`cache_scope="reopened_populated_db"`, `os_page_cache_dropped=False`).
      3. `requested == "cold"` (`effective_warmup_per_query == 0`) → `"cold"` (backward compat with `tests/experiments/test_slice25_ws1.py:301,313`, paired with `cache_scope="process_init_only"`, `os_page_cache_dropped=False`).
      4. `requested == "steady_after_declared_warmup"` and `effective_warmup_per_query == 0` and `not is_cold_open` → **`"zero_warmup_shared_process"`** (or `"zero_warmup_per_query_open"` if `per_query_open == True`; `cache_scope="no_warmup"`, `os_page_cache_dropped=False`), preserving `requested_sampling`! *(Fixes the exact gap where `test_sdk_scoreboard.py:87-94` and `test_sdk_benchmark.py:72` pass `warmup_per_query=0` with `steady_after_declared_warmup`!)*
      5. `requested == "steady_after_declared_warmup"` and `effective_warmup_per_query > 0` and `not is_cold_open` → `"steady_after_declared_warmup"` (`cache_scope="declared_warmup"`, `os_page_cache_dropped=False`).
      6. `requested == "warm"` and `not is_cold_open` → `"warm"` (`cache_scope="declared_warmup" if effective_warmup_per_query > 0 else "no_warmup"`, `os_page_cache_dropped=False`).
    - Also emit `warmup_per_query`, `per_query_open`, `isolation_mode`, `cache_scope`, `os_page_cache_dropped: False`, `timeout_ms: 30000`.
  - **Plan validation (`sdk_benchmark.py:524-535`):** Allow `"process_cold_open"` and `"zero_warmup_shared_process"` / `"zero_warmup_per_query_open"` alongside the existing 4 enum values; keep rejecting `cold` / `first_pass_after_populated_reopen` / `process_cold_open` / `zero_warmup_*` when `warmup_per_query > 0`; reject `engine.open` + `use_default_embedder=True` paired with `cache_state="steady_after_declared_warmup"` and `warmup_per_query > 0` inside `_validate_plan` (while direct `_cell()` callers coerce and preserve `requested_sampling` vs effective `sampling`, keeping `test_ext_p2_11` green with updated assertions!).
  - **`sdk_benchmark.py` (`_persist_cell`, `:2248-2286`) & `sdk_scoreboard.py` (`:145-162`):**
    - Persist **both** `requested_sampling: dict(plan["sampling"])` and `sampling: effective_sampling` in `safe_config` and `execution-config.json` (plus `result.json`), asserting internal consistency between `sampling["cache_state"]`, `sampling["warmup_per_query"]`, and `work_counts["warmup_queries"]`.
    - Update `sdk_scoreboard.py:145-162` to tolerate `execution.get("requested_sampling")` (when present, assert `== plan["sampling"]`) and validate `execution["sampling"]` against `_derive_effective_sampling(...)` (keeping strict drift rejection on any mismatch while staying compatible with `test_sdk_scoreboard.py:87-94`!).

### 3.6 `FOLLOWUP-03` — Cross-Adapter Raw Scope Observation (`CONFIRMED` + 2 Live-Code Findings)

- **Exact Track 3 candidate-lifecycle audit at HEAD:**
  1. **`fathomdb_track3.py:448-463`** & **`slice60_checkpoints.py:362-381`:** `native_scope_constrained` — `fathomdb.graph.expand` / `search_expand_frozen` enforces scope natively. Capture **pre-dedup** raw IDs (`[*expanded.seeds, *expanded.targets]` logical IDs in `fathomdb_track3.py`) **before** `order_graph_candidates` deduplicates, and run `count_raw_scope_violations` on that pre-dedup raw sequence!
  2. **`hipporag2_track3.py:157-188, 567-575`:** **`adapter_post_filtered` (GAP CONFIRMED)** — `_BRIDGE_SCRIPT` silently drops unmappable passages (`:182`), collides duplicate passage bodies across different scopes (`body_to_ids` at `:157-159`), silently skips foreign-scope IDs (`:183-184`), and returns only `r_ids[:top_k]` (`:187`). Dry-run (`:230-232`) also drops foreign nodes inside traversal.
  3. **`kuzu_track3.py:374-443`:** **`adapter_post_filtered` (NEW LIVE-CODE FINDING)** — `select_bm25_seeds` (`:376`) pre-filters seeds by scope before traversal, Cypher (`:404-418`) has **no** `b.scope` predicate, and Python (`:385-386`, `:426-427`) post-filters seeds and neighbors **before** `count_raw_scope_violations(visited, ...)` (`:442`). Disclose `select_bm25_seeds` pre-filtering explicitly in `adapter_capabilities`!
  4. **`surrealdb_track3.py:304-338` + `experiments/comp_drivers/surrealdb/src/main.rs:343-351, 424-426, 502-504`:** **`driver_post_filtered` (NEW LIVE-CODE FINDING)** — SurrealQL queries lack `WHERE scope = $scope`; the Rust driver filters via `matches_scope` (`:424,502`), AND `matches_scope` (`main.rs:347-350`) silently maps a **missing `scope` property** to `"default"` (`None => expected == "default"`), potentially admitting scopeless records into tenant `"default"`! Fix/disclose explicitly (prefer returning `missing_scope_defaulted_count` or failing missing-scope records out of non-`None` scopes — disclose exact behavior in `adapter_capabilities` and `docs/benchmarks/index.md`!). Also disclose `select_bm25_seeds` (`surrealdb_track3.py:307`) pre-filtering in `adapter_capabilities`.
- **Schema-safe design (`competitive_run.validate_result:308-321` compliant!):**
  - Add `summarize_scope_observation(...) -> dict[str, Any]` in `_common.py` returning:
    `{mode: "native_scope_constrained" | "adapter_post_filtered" | "driver_post_filtered" | "unavailable", raw_candidate_count: int | None, final_candidate_count: int, raw_scope_violations: int | None, post_filter_dropped_foreign_count: int | None, unknown_candidate_count: int | None, unmappable_passage_count: int | None, ambiguous_body_matches: int | None, missing_scope_defaulted_count: int | None, scope_observation_complete: bool}`.
  - Persist full per-query `scope_observation` inside `checkpoints.jsonl` and `rankings.jsonl`, and aggregated `scope_observation` summary (incl. `mode`, `scope_observation_complete`, `raw_scope_violations_total: int | None`) inside `summary.json`.
  - **CRITICAL (`competitive_run.validate_result:308-321`):** Keep `result["metrics"]` **strictly closed-key and finite numeric** (do **NOT** emit `scope_isolation_violations = None` or unknown key `scope_observation_complete` inside `result["metrics"]`!). If **any** query in the cell has `raw_scope_violations is None` (e.g., older un-rebuilt `comp-surrealdb-driver` or worker omitting raw fields), fail the adapter cell closed with **`status="blocked"`, `reason="scope_observation_unavailable"`** (persisting the detailed `scope_observation` inside `summary.json` so nothing is coerced to `0`!).
  - When building `comp-surrealdb-driver`, always pass `--locked --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"` (and note `scripts/agent-test.sh:532-534` gates its test behind `SURREALDB_DRIVER_TESTS=1`).

### 3.7 `FOLLOWUP-01` — Historical Grounding & Attribution Qualification (`CONFIRMED`)

- **Audit of every published Grounded / Attribution claim in `docs/benchmarks/index.md`:**
  - Lines `23-28`: Track 1 `design-controls-5class` (`$0` extractive dry-run `Grounded=1.00`, `Attribution=1.00`) → mark `legacy-unqualified`.
  - Line `32`: Track 1 `track1-dc-live-smoke` (`gemini-4-hydrogen`, `5q`, `grounded_rate=0.6`, `attribution_rate=0.2`, `$0.0124775`) → qualify/withdraw pending Wave `20C` rerun.
  - Lines `68-77`: Track 2 Full Runs (`locomo` `120q`, `longmemeval-oracle` `50q`, `longmemeval-s` `12q`, `longmemeval-s-pilot` `3q`) → qualify/withdraw `Grounded` and `Attribution` columns; retain valid operational & non-grounding metrics.
  - Lines `85-94`: Track 2 1:1 Subsets (`subset-locomo` `20q`, `subset-lme-oracle` `12q`) & Live Smokes (`smoke-live-mem0-v3` `4q`, `smoke-live-graphiti-v3` `4q`) → same qualification callout.
  - Line `98`: **Narrative claim** (`Proves FathomDB outperforms naive-rag... and outperforms both naive-rag and mem0...`) → explicitly clarify that historical `Grounded`/`Attribution` sub-claims in those runs are unqualified under pre-`0.8.38` judging (pending Wave `20C` replacement).
  - Line `138`: Track 4 `track4-retrieval-answer` (`$0` extractive, `groundedness=1.0`) → verify against `experiments/sdk_answer.py` and label `(extractive check, not LLM judge)`.
  - Line `174`: **Cumulative LLM spend ledger (`$11.7322`)** → retain historical `0.8.35` spend as immutable historical record and add a separate `0.8.39` Slice `20` line item in Wave `20C-4` (never overwrite or merge silently!).
  - `docs/index.md:23,70`: links to `benchmarks/index.md`; adjust wording minimally in Wave `20C-4` if needed to reflect qualifications.
- **Runtime receipt metadata (`_common.py:671-787` + all 9 `answer`-capable adapters):**
  - Compute `ev_items = _extract_evidence_items(evidence) if evidence is not None else []` **uniformly across both `dry_run=True` and `dry_run=False` branches** (so `evidence_item_count = len(ev_items)` is always populated, including abstention and live calls!).
  - Emit distinct methodology tags:
    - `"evidence_and_citations_v2_live"` when `not self.dry_run and evidence is not None and cited_ids is not None`
    - `"evidence_and_citations_v2_dry_run"` when `self.dry_run and evidence is not None and cited_ids is not None`
    - `"legacy_no_evidence_v1"` otherwise (when either `evidence` or `cited_ids` is `None`).
  - Also emit `"evidence_supplied": evidence is not None`, `"cited_ids_supplied": cited_ids is not None`, `"dry_run_heuristic": self.dry_run`, and `"evidence_item_count": len(ev_items)`.
  - Persist `judge_methodology` (and flags) in per-item checkpoint payload and top-level `summary.json` across all 9 adapters.

### 3.8 `EXT-P1-02` — Track 3 IR Formula Audit, Closed `rankings.jsonl` Schema & Replacement (`CONFIRMED`)

- **Confirmed at HEAD:** All 4 Track 3 adapters call canonical `recall_at_k`, `ndcg_at_k`, `reciprocal_rank`, and `complete_support_at_k` (`_common.py:799-868`). `docs/benchmarks/index.md:104-126` carries the active hold notice.
- **Closed `rankings.jsonl` row schema & `summary.json` provenance (Wave `20B-5`):**
  - Each Track 3 adapter writes sibling `rankings.jsonl` (one canonical JSON object per query, UTF-8 LF, sorted by `query_id`):

    ```json
    {
      "schema_version": "competitive.track3-ranking.v1",
      "query_id": "string",
      "scope": "string|null",
      "gold_abstain": false,
      "expected_ids": ["string"],
      "gold_path": ["string"],
      "raw_candidate_ids": ["string"],
      "retrieved_ids": ["string"],
      "cited_ids": ["string"],
      "cutoff_k": 10,
      "candidate_count_raw": 0,
      "candidate_count_final": 0,
      "scope_observation": { "...": "ScopeObservation dict" },
      "latency_ms": 0.0,
      "metrics": {
        "recall_at_5": 0.0,
        "recall_at_10": 0.0,
        "ndcg_at_10": 0.0,
        "mrr": 0.0,
        "complete_support_at_10": 0.0,
        "complete_recall": 0.0,
        "exact_citation": 0.0,
        "path_exact": 0.0
      }
    }
    ```

  - `summary.json` across all 4 Track 3 adapters records:
    - `per_query_rankings`: `{"path": str(rankings_path), "sha256": sha256(rankings_path), "rows": len(per_item)}`
    - `config_sha256`: `_lib.config_sha256(definition)`
    - `inputs_sha256`: `{key: _sha(path) for key, path in sorted(inputs.items()) if Path(path).is_file()}`
    - `product_version` (and `fathomdb_version` on `fathomdb_track3.py`, matching `kuzu_version`/`surrealdb_version`/`hipporag_version`!)
    - `cutoff_k`: `10`
    - `max_returned_candidates`: `max((len(item["retrieved_ids"]) for item in per_item), default=0)`
    - `adapter_capabilities`: `{candidate_generation, seed_selection, seed_scope_prefilter, traversal_cap, ranking_cutoff, scope_observation_mode, missing_scope_behavior}`
    - `macro_metrics`: `{"all_queries": {...}, "answerable_only": {...}}` (explicitly separating empty-relevance abstention asymmetry where `Recall@10`/`nDCG@10`/`CS@10` return `1.0` on empty retrieval while `MRR` returns `0.0`!)
  - Add standalone verifier `_common.recompute_track3_metrics_from_rankings(rankings_path) -> dict[str, Any]` validating schema + recomputing every metric from `rankings.jsonl` alone.
  - Preserve `docs/benchmarks/index.md:104-126` hold notice intact throughout Wave `20B`.

---

## 4. TDD `RED → GREEN` Regression Plan

| Finding | Test File(s) & Tier | Required Regression Cases Covered (1:1 Backlog Trace) |
| --- | --- | --- |
| **`EXT-P2-03`** | `packed_vector/tests.rs` (real in-memory SQLite + real `delete_vector_record_rows_batch` caller) | (1) Counterexample: 3 active, `live_count = 2`, batch-delete 2 → `CorruptChunk`; (2) Underreported & overreported `live_count`; (3) Multi-chunk batch where chunk 2 is inconsistent → atomic rollback leaving chunk 1 intact, **plus** mixed `unlocated` + corrupt-chunk rollback test verifying `unlocated` `_fathomdb_vector_f32` row is preserved!; (4) Duplicate rowids & duplicate cursors; (5) Healthy partial-chunk deletion; (6) Healthy complete-chunk deletion; (7) Batch delete with unrelated surviving vector; (8) Verify failed delete preserves chunk, row_loc, f32, SQ8, and attr rows **plus** sibling mutator checks (`upsert_batch_with_source_type_on_conn` append, `compact_dead_chunks`, `update_eligibility`, `update_attrs`, `requantize_bins`). |
| **`EXT-P1-03`** | `experiments/tests/test_slice58_benchmark_integrity.py` (fast pure-unit, `$0.00` fake provider + subprocess fixture) | (1) Token-dense prompt (JSON/punctuation/CJK) exceeding `len//4` → refused before dispatch; missing `usage_metadata` charged at upper bound; Gemini `thoughts_token_count` billed at output rate; (2) Internal retrieval (`graphiti`/`mem0`/`hipporag2`) consuming full cap before `answer()` (including `graphiti` per-query retrieval loop!); (3) Internal retrieval leaving insufficient balance for `answer()` worst-case cost; (4) `answer()` succeeds then `judge()` blocked; (5) Interrupted internal op (dangling `"reserved"` entry) + `subprocess.TimeoutExpired` followed by resume; (6) Repeated resume without double-counting or resetting spend (incl. `CheckpointStore.totals()` ledger-owned rule & `hipporag2` cached index!); (7) Zero-cost `dry_run=True` + `client.dry_run and not hipporag_dry_run` refusal; (8) Equivalent accounting + blocked-summary handling across ALL 9 adapters, plus unknown remote embedder / unpriced model fail-closed test and lock-helper test (POSIX `flock` + mocked `msvcrt.locking`). |
| **`EXT-P2-06`** | `unit_tests/snippet_query_tests.rs` (real SQLite FTS5) + **new** `tests/ext_p2_06_prealloc.rs` (isolated `AtomicBool`/`AtomicUsize` `#[global_allocator]` spy, `--test-threads=1`) | (1) Repeated high-density matched terms (`"fox "` 5 MiB unit test & 4 MiB `Engine::search` test); (2) Body fits hydration budget but fails after marker expansion; (3) Multiple grouped hits sharing one `TextLedger`; (4) Multi-term refinement with previously retained spans + `Vec<Vec<(u32, u32)>>` capacity; (5) Exact budget boundary (`cap_elems = 5, len = 4` succeeds with clamped `reserve_exact`!) & 1-byte-over-budget; (6) Multibyte Unicode byte offsets; (7) Non-vacuous proof via `AtomicBool`/`AtomicUsize` allocator meter scoped to search/highlight (`< 64 KiB` extra delta / `< 4.5 MiB` total vs `>= 14 MiB` total in RED). |
| **`EXT-P2-02`** | `migration_runner.rs` `#[cfg(test)]` (default & `--features legacy-vec0-migrate`, real SQLite DBs) | (1) **10,000 distinct 384-dim partitions, 1 row each**; (2) Interleaved low-occupancy partitions; (3) Mix of large and small partitions; (4) Large `status` strings & attr values; (5) Single row approaching and exceeding `max_bytes` (retained `peak_bytes <= max_bytes`); (6) Repeated pressure-driven eviction (`O(log P)` & `(bytes DESC, key ASC)` tie-break, no target self-eviction on Vec doubling!); (7) Independent audit helper summing real `Vec::capacity()` + `String::capacity()` + `Arc<PartitionKey>` + `BTreeMap`/`BTreeSet` overhead; (8) Real Schema `40 → 41` migration (`legacy-vec0-migrate`) row parity, vector equality, attribute preservation, and `PackedVectorStore::verify_integrity` after eviction. |
| **`FOLLOWUP-02`** | `experiments/tests/test_slice58_benchmark_integrity.py` (pure-unit) + `tests/experiments/test_{sdk_benchmark,sdk_scoreboard,slice25_ws1}.py` | (1) `engine.open` + `use_default_embedder=True` + requested warm sampling (`validate_plan` rejection + `_cell` coercion); (2) Explicit cold-open (`cache_scope="process_init_only"`, `os_page_cache_dropped=False`); (3) `first_pass_after_populated_reopen`; (4) Genuine steady-state with warmups; (5) `requested="steady_after_declared_warmup", effective_warmup_per_query=0, is_cold_open=False` → `"zero_warmup_shared_process"` / `"zero_warmup_per_query_open"`; (6) Receipt round-trip validation in both `sdk_benchmark.py` and `sdk_scoreboard.py`. |
| **`FOLLOWUP-03`** | `experiments/tests/test_slice58_benchmark_integrity.py` (pure-unit, all 4 adapters + `slice60_checkpoints`) + **new** `experiments/tests/test_slice20_track3_native.py` (real-DB `fathomdb` Track 3) | (1) Raw candidates: 1 valid + 1 foreign + 1 unknown (pre-dedup in `fathomdb_track3.py`!); (2) Unmappable HippoRAG passage; (3) Duplicate passage bodies across different scopes; (4) Foreign candidates dropped by adapter/driver post-filter (`kuzu`, `hipporag2`, `surrealdb` driver + missing-scope `"default"` test); (5) Native scope-constrained traversal (`fathomdb`, `slice60_checkpoints`); (6) Older driver/worker omitting raw observations → `status="blocked"`, `reason="scope_observation_unavailable"`, `summary.json` `raw_scope_violations=None` (never `0`!), and valid closed-key `result["metrics"]` (`competitive_run.validate_result`); (7) Raw vs final candidate count comparison; (8) Actual candidate-processing path executed per adapter. |
| **`FOLLOWUP-01`** | `experiments/tests/test_slice58_benchmark_integrity.py` (pure-unit) | Identical answers with different evidence; correct vs unrelated citations; missing citations; unknown citation IDs; factually correct answer unsupported by evidence; abstention (`evidence_item_count` populated uniformly!); `judge_methodology` (`evidence_and_citations_v2_live` vs `evidence_and_citations_v2_dry_run` vs `legacy_no_evidence_v1`) across all 9 adapters; doc check confirming `docs/benchmarks/index.md` carries Track 1/2 qualification notices (incl. `:98` narrative & `:174` ledger) and Track 4 extractive label. |
| **`EXT-P1-02`** | `experiments/tests/test_slice58_benchmark_integrity.py` (pure-unit) + `experiments/tests/test_slice20_track3_native.py` (real-DB `fathomdb`) | (1) Rank 2 hit; (2) Rank 11 hit; (3) Partial multi-doc support; (4) All required docs within cutoff; (5) Duplicate retrieved doc IDs; (6) Empty relevance sets & abstention (`all_queries` vs `answerable_only`); (7) Identical input rankings produce identical metrics across all 4 Track 3 adapters + closed-schema `rankings.jsonl` round-trip via `recompute_track3_metrics_from_rankings` + `inputs_sha256`/`product_version`/`max_returned_candidates`; (8) Complete support beyond rank 10 returns `0.0` for `complete_support_at_10`; plus `run_s20_campaign.py` unit test proving hard refusal above `$25.00 USD`. |

### Proportional Verification Commands

- **Wave 20A (Rust Engine):**
  - `cargo nextest run --locked -p fathomdb-engine --lib packed_vector::tests`
  - `cargo nextest run --locked -p fathomdb-engine --lib unit_tests::snippet_query_tests`
  - `cargo nextest run --locked -p fathomdb-engine --test ext_p2_06_prealloc --test-threads=1`
  - `cargo nextest run --locked -p fathomdb-engine --lib migration_runner::tests`
  - `cargo nextest run --locked -p fathomdb-engine --features legacy-vec0-migrate --lib migration_runner::tests`
  - `python3 scripts/check-test-target-coverage.py`
  - `cargo clippy --locked -p fathomdb-engine --all-targets -- -D warnings`
  - `cargo clippy --locked -p fathomdb-engine --features legacy-vec0-migrate --lib --tests -- -D warnings`
  - `cargo fmt --check`
- **Wave 20B (Experiments + SurrealDB Driver + Docs — ordered so wheel-dependent tests run AFTER provisioning!):**
  1. Pure-unit Python tests (no native wheel needed):
     `PYTHONPATH=. .venv/bin/python -m pytest -q experiments/tests/test_slice58_benchmark_integrity.py tests/experiments/test_sdk_benchmark.py tests/experiments/test_sdk_scoreboard.py`
  2. Tier totality & lint checks:
     `bash scripts/tests/test_agent_test_tiers.sh`
     `.venv/bin/ruff check experiments/ tests/experiments/`
  3. Provision checkout-owned wheel (`bash scripts/setup-python-owned.sh --provision`), then run native Python tests:
     `PYTHONPATH=. .venv/bin/python -m pytest -q tests/experiments/test_slice25_ws1.py experiments/tests/test_slice20_track3_native.py experiments/tests/test_slice60_checkpoints.py`
  4. Optional SurrealDB driver build/test (`SURREALDB_DRIVER_TESTS=1` per `scripts/agent-test.sh:532-534`, locked & respecting `CARGO_TARGET_DIR`):
     `cargo build --locked --release --manifest-path experiments/comp_drivers/surrealdb/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"`
     `cargo test --locked --manifest-path experiments/comp_drivers/surrealdb/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"`
  5. Docs & Markdown gates:
     `bash scripts/agent-lint-docs.sh`
     `python3 scripts/check-public-doc-truth.py`
     `bash scripts/agent-lint-md.sh`

---

## 5. Wave 20C — Gated Replacement Benchmark Campaign Protocol (`<= $25.00 USD`, `seq-456`)

> **Hard authorization gate:** Do **NOT** execute a single paid API call until **both** Wave `20A` and Wave `20B` are merged onto `dev/0.8.39`, `git status` is clean, and independent `TIER_DEEP` adversarial review verdicts are `APPROVE`.

### 5.1 Mechanical `$25.00 USD` Enforcement Wrapper (`experiments/run_s20_campaign.py`)

Do **not** rely on manual arithmetic or prose-coordinated `remaining_usd`. Wave `20B-5` lands `experiments/run_s20_campaign.py` (tested with `$0.00` fake cells in Wave `20B`), which:

1. Owns a single campaign-level ledger `/mnt/data/fathomdb/runs/0.8.39-s20/campaign.spend.ndjson` (cross-OS locked via `_common._acquire_ledger_lock`) backed by `SharedBudgetAuthority` with immutable `CAMPAIGN_HARD_CAP_USD = 25.00` (hard-refusing any CLI arg or cell config requesting `cap_usd > 25.00` or total `> 25.00`).
2. Before dispatching any cell `C`:
   - Reloads every previously created cell's `checkpoints.spend.ndjson` and reconciles by `op_id` into `campaign.spend.ndjson`.
   - Computes `remaining_usd = max(0.0, 25.00 - campaign_spent_usd)` mechanically.
   - Clamps `effective_cap_usd = min(step_cap_usd, remaining_usd)` and injects `budget.cap_usd = effective_cap_usd` directly into the subprocess adapter context.
   - For **cold `hipporag2-v3`** (Step 6), runs a **pre-step worst-case feasibility check** (`estimated_index_and_retrieve_upper_bound_usd <= effective_cap_usd`); if false, refuses dispatch cleanly and records `PENDING_AUTHORIZED_BENCHMARK_EXECUTION` without starting a doomed partial index.
3. Explicitly binds the exact Python interpreter per cell:
   - Steps 1–2 (`fathomdb`, `kuzu` if in track23 venv, `surrealdb`), Step 3 (`fathomdb_track1`), Step 4 (`fathomdb_track2`, `naive_rag_track2`): checkout-owned **`.venv/bin/python`** (or **`/mnt/data/fathomdb-track23-venv/bin/python`** for `kuzu`, passed explicitly via `--kuzu-python`).
   - Step 5 (`mem0_track2`, `graphiti_track2`): **`/mnt/data/fathomdb-track23-venv/bin/python`**.
   - Step 6 (`hipporag2_track3`): checkout-owned **`.venv/bin/python`** invoking **`FATHOMDB_HIPPORAG_PYTHON=/mnt/data/fathomdb-hipporag-venv/bin/python`**.
4. Writes `/mnt/data/fathomdb/runs/0.8.39-s20/campaign-ledger.json` summarizing exact per-cell reconciled spend, dangling reservations, and cumulative total (`<= $25.00`).

### 5.2 Pre-Flight Host Probe (`$0.00`, Read-Only)

Run on the execution host (never print secret values):

1. Check external raw corpora under `/mnt/data/fathomdb/corpus-data` (`locomo10.json`, `longmemeval-cleaned/longmemeval_oracle.json`, `longmemeval-cleaned/longmemeval_s_cleaned.json`, `musique_dev.jsonl`) and any Track 1 `design-controls-5class` / Track 3 `graph_1to3_hop_temporal` fixtures.
2. Check competitor runtimes: `/mnt/data/fathomdb-track23-venv/bin/python` (`kuzu`, `mem0`, `graphiti_core`, `google.genai`), `/mnt/data/fathomdb-hipporag-venv/bin/python` (`hipporag`), and `${CARGO_TARGET_DIR:-$PWD/target}/release/comp-surrealdb-driver` (build with `cargo build --locked --release --manifest-path experiments/comp_drivers/surrealdb/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-$PWD/target}"` if absent and crates available).
3. Check `GEMINI_API_KEY` / `GOOGLE_API_KEY` presence (boolean only).
4. Check external storage for preserved historical Track 1/2 `checkpoints.jsonl` containing `(evidence, cited_ids)` to decide rejudge vs clean replacement run.
5. Verify owned checkout `.venv` wheel matches clean committed `dev/0.8.39` HEAD (`.cache/agent/python-native.json`, `dirty: false`).

### 5.3 Budget Allocation (`$25.00 USD` Hard Cap)

Anchored to historical `docs/benchmarks/index.md` spend (`$11.7322` total in `0.8.35`):

| Order | Campaign Step | Interpreter | Queries / Adapters | Historical Ref Spend | Step Hard Cap (`USD`) |
| ---: | --- | --- | --- | ---: | ---: |
| 1 | `track3-graph-temporal` (`EXT-P1-02`, retrieval) | `.venv/bin/python` (`track23-venv` for `kuzu`) | `24q` × `fathomdb`, `kuzu`, `surrealdb-rocksdb`, `surrealdb-surrealkv` | `$0.00` | **`$0.00`** |
| 2 | `track3-musique` non-LLM (`EXT-P1-02`, retrieval) | `.venv/bin/python` (`track23-venv` for `kuzu`) | `100q` × `fathomdb`, `kuzu`, `surrealdb-rocksdb`, `surrealdb-surrealkv` | `$0.00` | **`$0.00`** |
| 3 | `FOLLOWUP-01` Track 1 `dc-live-smoke` (`evidence_and_citations_v2_live`) | `.venv/bin/python` | `5q` `gemini-4-hydrogen` | `$0.0125` | **`$0.25`** |
| 4 | `FOLLOWUP-01` Track 2 `fathomdb` vs `naive-rag` (`locomo` `120q`, `lme-oracle` `50q`, `lme-s` `12q`, `lme-s-pilot` `3q`, `subset-locomo` `20q`, `subset-lme-oracle` `12q`) | `.venv/bin/python` | `434` total Qs (larger judge prompt w/ evidence blocks → est. `$3.50–$5.50`) | `$1.77` | **`$7.50`** |
| 5 | `FOLLOWUP-01` Track 2 `mem0` (`4q` smoke; optional subsets if healthy) + `graphiti` (`4q` smoke) | `fathomdb-track23-venv/bin/python` | `8q`–`40q` (internal LLM + embedder under `SharedBudgetAuthority`) | `$0.09`–`$0.17` | **`$1.50`** |
| 6 | `EXT-P1-02` `track3-musique` `hipporag2-v3` (retrieval) | `.venv/bin/python` → `FATHOMDB_HIPPORAG_PYTHON` | `100q` (`hippo.index` + `hippo.retrieve` under shared `checkpoints.spend.ndjson`) | `$9.14` | **`min($13.50, $25.00 - spent)`** |
| — | Unallocated Safety Contingency | — | Never allocated unless owner amends `seq-456` | — | **`$2.25`** |
| **Total** | | | | **`$11.73`** | **`$25.00`** |

### 5.4 Execution Sequence & Durable Retention Path

- **Retention root (external to git per `experiments/AGENTS.md`):** `/mnt/data/fathomdb/runs/0.8.39-s20/<cell-id>/`
  - Each cell retains: `summary.json`, `rankings.jsonl` (Track 3 — SHA-256 linked in `summary.json`), `checkpoints.jsonl`, `checkpoints.meta.json`, `checkpoints.spend.ndjson`, `doctor.json`, `execution-config.json`.
- **Sequence:**
  1. Prepare fixtures into `/mnt/data/fathomdb/runs/0.8.39-s20/fixtures/` using `experiments/prepare_track2_track3_fixtures.py`.
  2. Invoke `.venv/bin/python experiments/run_s20_campaign.py --phase free` (Steps 1–2, `dry_run: true`, `cap_usd: 0.0`). Verify `recompute_track3_metrics_from_rankings(rankings.jsonl)` matches `summary.json` and `result.json` to `1e-12` for every cell.
  3. Invoke `.venv/bin/python experiments/run_s20_campaign.py --phase paid-track12 --max-total-usd 25.0` (Steps 3–5, printing conservative pre-step bounds and mechanically updating `campaign.spend.ndjson` after each cell).
  4. Invoke `.venv/bin/python experiments/run_s20_campaign.py --phase paid-hipporag2 --max-total-usd 25.0` (Step 6, executing pre-step worst-case feasibility check before spawning `_BRIDGE_SCRIPT`).
  5. Update `docs/benchmarks/index.md` (including `:98` narrative claims and appending the `0.8.39` Slice `20` spend row at `:174` while preserving historical `$11.7322` immutable) and minimal qualification links in `docs/index.md:23,70`, strictly from verified receipts; preserve hold notices for every unreplaced cell; run `bash scripts/agent-lint-docs.sh` and `python3 scripts/check-public-doc-truth.py`.

### 5.5 Honest Fallback Matrix

| Pre-Flight / Runtime Gap | Required Action | Disposition Token |
| --- | --- | --- |
| `GEMINI_API_KEY` / `GOOGLE_API_KEY` unset | Run `$0.00` Steps 1–2 only; leave paid Track 1/2/HippoRAG2 cells untouched with hold notices intact | `BLOCKED_EXTERNAL_DEPENDENCY` (or `PENDING_AUTHORIZED_BENCHMARK_EXECUTION` if key awaits operator injection) |
| `/mnt/data/fathomdb/corpus-data` raw files absent | Do not synthesize substitute datasets as replacements for `musique`/`locomo`/`longmemeval`; record exact missing file path & SHA requirement | `BLOCKED_EXTERNAL_DEPENDENCY` |
| `fathomdb-track23-venv` or `fathomdb-hipporag-venv` absent | Run all available adapters (`fathomdb`, `naive-rag`, `surrealdb` if built); mark unavailable competitor rows explicitly without fabricating parity | `BLOCKED_EXTERNAL_DEPENDENCY` |
| `comp-surrealdb-driver` cannot build offline | Emit `BLOCKED_EXTERNAL_DEPENDENCY` for SurrealDB rows; do not silently substitute an un-rebuilt driver | `BLOCKED_EXTERNAL_DEPENDENCY` |
| Pre-step worst-case bound exceeds `remaining_usd` for HippoRAG2 | Wrapper refuses dispatch; record exact `spent_usd`, `remaining_usd`, and estimated bound; keep HippoRAG2 `musique` row held | `PENDING_AUTHORIZED_BENCHMARK_EXECUTION` |
| Any cell hits `scope_observation_unavailable`, `unbounded_provider_spend`, or `BudgetExceededError` | Halt affected cell (or campaign on budget exhaustion), persist `checkpoints.spend.ndjson` + blocked receipt, report exact reconciled spend | `PARTIALLY_REMEDIATED` / `BLOCKED_EXTERNAL_DEPENDENCY` |

---

## 6. Consolidated 8-Row Closeout Matrix Template

Populate strictly from executed git commits, test logs, independent `TIER_DEEP` review verdicts, and verified external receipt SHAs when Slice `20` closes. Allowed dispositions: `REMEDIATED`, `PARTIALLY_REMEDIATED`, `ALREADY_REMEDIATED`, `DISPROVED_WITH_EVIDENCE`, `BLOCKED_EXTERNAL_DEPENDENCY`, `PENDING_AUTHORIZED_BENCHMARK_EXECUTION`, `OPEN`.

| Finding | Confirmed at HEAD | Root cause | RED evidence | GREEN evidence | Commit SHA | Independent review | Final disposition |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `EXT-P1-03` | `YES` (`4a57cd737`) | `(len+3)//4` underestimate, missing `thoughts_token_count`, `CheckpointStore.totals()` double-count trap, split internal/client spend, `hipporag2` dry-run mismatch + missing timeout/embedder allowlist (`_common.py`, `graphiti_track2.py`, `mem0_track2.py`, `hipporag2_track3.py`) | | | | | |
| `EXT-P2-03` | `YES` (`4a57cd737`) | Batch delete (plus `unlocated` ordering) & sibling mutators (`upsert_batch_with_source_type_on_conn`, `compact_dead_chunks`, `update_eligibility`, `update_attrs`, `requantize_bins`) skip `active_mask` popcount == `live_count` validation (`packed_vector/mod.rs`) | | | | | |
| `EXT-P2-02` | `YES` (`4a57cd737`) | `MigrationPartitionBufferPool` omits `Vec`/`String`/key/BTreeMap capacity, eagerly reserves 64 slots, scans `O(P)` on eviction (`migration_runner.rs`) | | | | | |
| `EXT-P2-06` | `YES` (`4a57cd737`) | `match_spans` calls `row.get::<_, String>(0)` before `TextLedger::check_transient` & bounds `spans.len()` not `capacity()` (`snippet_query.rs`) | | | | | |
| `EXT-P1-02` | `YES` (`4a57cd737`, code fixed; measurements pending) | Historical `0.8.35` Track 3 IR scores lack raw per-query rankings; `summary.json` omits closed-schema `rankings.jsonl` link & provenance | | | | | |
| `FOLLOWUP-01` | `YES` (`4a57cd737`) | Historical Track 1/2 `Grounded`/`Attribution` rows & `:98` narrative in `docs/benchmarks/index.md` lack pre-`0.8.38` qualification; judge receipts omit `judge_methodology` | | | | | |
| `FOLLOWUP-02` | `YES` (`4a57cd737`) | `sdk_benchmark.py:2248-2256` copies planned `cache_state` while forcing `warmup_per_query = 0` & fresh subprocesses (`sdk_scoreboard.py:145-148` enforces equality) | | | | | |
| `FOLLOWUP-03` | `YES` (`4a57cd737`) | `hipporag2_track3.py`, `kuzu_track3.py` (Python filter + `select_bm25_seeds`), and `comp_drivers/surrealdb/src/main.rs` (Rust driver filter + missing-scope `"default"`) drop foreign/unmappable candidates before outer scope counter | | | | | |
