---
title: FathomDB 0.8.38 Slice 57 — Real-World E2E, Chaos, QEMU/KVM dm-flakey & Soak Plan
status: APPROVED
target_release: 0.8.38
date: 2026-12-20
---

# Slice 57 Plan — `REAL-WORLD-E2E-CHAOS-SOAK`

**Profile:** `Full` (governed by [`plan.md`](../plan.md), [`memex-consumer-test-plan.md`](../memex-consumer-test-plan.md), [`ADR-0.8.38 #108`](../../../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.38 #109`](../../../adr/ADR-0.8.38-wal-checkpoint-and-stage1-replication.md), and [`cross-cutting-change-checklist.md`](../../../design/cross-cutting-change-checklist.md) §7).
**Candidate Baseline:** `dev/0.8.38` @ `2d9393183` (Slices `10`, `20`, `30`, `40`, `50`, `55`, and `56` landed; zero retrieval-code scope per `seq-445`).
**Execution Worktree:** `/mnt/data/worktrees/fathomdb-0.8.38-s57` (branch `feat/0.8.38-s57`, cut from `dev/0.8.38` after independent Gemini Carbon Medium plan approval).
**Sole State Writer:** Coordinator owns `dev/plans/release-state-0.8.38.json`, `dev/plans/runs/STATUS-0.8.38.md`, and `dev/steward/steward-ledger.jsonl`; Slice `57` workers never edit those files.

## 1. Hard Invariants & Scope Guardrails

1. **Black-box real built artifacts (zero mocks):**
   - Exercise the real compiled artifacts from `/mnt/data/worktrees/fathomdb-0.8.38-s57`:
     - Release `fathomdb` CLI (`cargo build --release --locked --offline -p fathomdb-cli --features "default-embedder default-reranker"`)
     - Release `fathomdb-mcp` stdio server (`cargo build --release --locked --offline -p fathomdb-mcp --features default-embedder`)
     - Checkout-owned Python wheel (`bash scripts/setup-python-owned.sh --provision`, compiling `default-embedder` + `default-reranker`; never borrowing `/home/coreyt/projects/fathomdb/.venv`)
     - Checkout-owned TypeScript N-API package (`cd src/ts && npm ci --offline && npm run build:native:debug && npx tsc -p tsconfig.json`)
     - Release `fathomdb-dmflakey-harness` (`cargo build --release --locked --offline -p fathomdb-tc5-benchmark --bin fathomdb-dmflakey-harness`)
     - Real BGE `default-embedder` + TinyBERT `default-reranker` weights verified locally cached under `~/.cache/fathomdb/{embedders,reranker}` (CPU execution; GPU/Jetson Tiers 3–4 remain in Slice `60`).
2. **Hosted CI & `agent-test.sh` contract safety (`P0-1`):**
   - `scripts/agent-test.sh` and hosted `.github/workflows/ci.yml` (`verify-python`, `verify-ts`) run with `FATHOMDB_SKIP_NETWORK_TESTS=1`, no cached BGE/TinyBERT weights, no `fathomdb-mcp` binary staged in `verify-python`, and no compiled `src/ts/dist/` in `verify-python`; additionally `scripts/tests/test_ts_cache_coverage_split.sh` fails if any `.test.ts` outside its hardcoded 9-file list even contains the string `FATHOMDB_SKIP_NETWORK_TESTS`.
   - Therefore:
     - `src/ts/tests/slice57-e2e-polyglot.test.ts` MUST stay strictly provider-free (`useDefaultEmbedder: false` / `searchTextOnly`) and contain **zero** occurrences of the network-skip env-var string anywhere in the file.
     - `src/python/tests/test_slice57_consumer_e2e.py` runs provider-free (`use_default_embedder=False` + precomputed `QueryVectorInput` where applicable) whenever `FATHOMDB_SKIP_NETWORK_TESTS` is set and `FATHOMDB_S57_FULL` is unset, while **hard-requiring (`assert`, zero skips)** real BGE + TinyBERT CE (`use_default_embedder=True`, `OpenReport.rerank_available == True`) whenever `FATHOMDB_S57_FULL=1` (or when `FATHOMDB_SKIP_NETWORK_TESTS` is unset and local caches exist).
     - `src/python/tests/test_slice57_polyglot_chaos_soak.py` runs self-contained in default `agent-test.sh` / `verify-python` mode (Python writer + Python `open_readonly` readers + available `fathomdb` CLI + Stage 1 external SQLite shipper + `SIGKILL` / `0555` checks, running the `fathomdb-mcp` & Node/TS arms only if their artifacts exist), while **hard-requiring (`assert`, never skipping)** all `6+` polyglot processes (`target/release/fathomdb-mcp`, compiled `src/ts/dist/tests/slice57-e2e-polyglot.test.js`, `target/release/fathomdb`) whenever `FATHOMDB_S57_FULL=1` or `FATHOMDB_S57_SOAK_SECS` is set!
3. **Zero retrieval-code scope (`seq-445`):**
   - Do NOT modify retrieval, ranking, embedder, reranker, or CPU batch-pacing code. If any Tier 1/2/5 consumer E2E test uncovers a verified defect strictly inside retrieval/ranking/embedder/reranker code, capture the minimized reproducer and escalate immediately to `@coordinator` for HITL ruling before touching retrieval code.
4. **Strict TDD RED -> GREEN for every verified defect:**
   - Every defect surfaced during E2E, chaos, `dm-flakey`, or soak gets a deterministic failing RED regression test first, minimal root-cause fix, and GREEN re-verification (never weakening oracles).
5. **QEMU/KVM `dm-flakey` containment (`cross-cutting-change-checklist.md` §7):**
   - Keep `fathomdb-dmflakey-harness` confined strictly to `eval-only` `fathomdb-tc5-benchmark` (`publish = false`).
   - Stage VM images, overlays, raw fault disks, and JSON receipts strictly outside git under `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm` (copying ONLY `noble-server-cloudimg-amd64.img` + `SHA256SUMS` from `/mnt/data/worktrees/fathomdb-0.8.32-dmflakey-vm`, never reusing `0.8.32`'s `root-prepared.qcow2`; zero host `sudo`).
6. **CI-safe defaults vs. full Slice 57 campaign execution:**
   - Committed test files keep default runtime CI-safe (`<= 60–90 s` per suite) while supporting full-scale Slice `57` campaign env vars (`FATHOMDB_S57_FULL=1`, `FATHOMDB_S57_SOAK_SECS=600`, `FATHOMDB_S57_SCALE_50K=1`, `FATHOMDB_S57_BULK_50MB=1`) executed during Slice `57` and recorded with full metrics in `dev/plans/0.8.38/slice-57/status.md`.
   - Zero item-level `#[cfg(feature = ...)]` and zero `"skip"`/`"PENDING"` tokens in new Rust integration test files (`scripts/lib/feature_complete.py`).

## 2. File Ownership & Blast Radius

| Surface / Area | Owned Files (Create / Edit) | Blast Radius & Contracts Checked |
| --- | --- | --- |
| **QEMU/KVM `dm-flakey` harness & orchestrator** | `src/rust/crates/fathomdb-tc5-benchmark/src/bin/fathomdb-dmflakey-harness.rs` (3 new poweroff scenarios + dedicated `verify_litestream_explicit_truncate` + fast local `TempDir` unit self-tests), `scripts/run-dmflakey-campaign.sh` (`ALL_CASES` `13 -> 16`, `run_self_test` `13 -> 16`, pre-cut `SCENARIO_COMPLETE` guard in `run_single_cut_case`, `--unbounded` DPI + `verify-export` in `verify_after_reboot`) | `eval-only` crate (`publish = false`); zero host `sudo`; zero impact on shipping crates. |
| **First-class `fathomdb-mcp` real-world E2E (RO/RW/hosted)** | `src/rust/crates/fathomdb-mcp/tests/slice57_real_world_e2e.rs` (new; exercises spawned `CARGO_BIN_EXE_fathomdb-mcp` stdio server AND embedded `Adapter`, plus `FATHOMDB_S57_MCP_BIN` override for release `default-embedder` binary) | Verify `MR-004`, `SC-01`–`SC-11`, `AC32-MCP-SAFETY-04`, `manifest`, `check-test-target-coverage.py`. |
| **CLI migration / recovery / crash E2E** | `src/rust/crates/fathomdb-cli/tests/slice57_migrate_recover_e2e.rs` (new; real `CARGO_BIN_EXE_fathomdb` against `golden-0.8.31-schema38.sqlite`, `golden-0.8.32-schema39.sqlite`, `golden-0.8.35-schema40.sqlite`, `MTP-O1`/`O2`/`O3`) | Zero shipping dep changes; verify `operator_cli`, `migrate_cli`, `check-test-target-coverage.py`. |
| **Consumer E2E (Tiers 1, 2, 5) + Polyglot Stack + Chaos + Soak (Python)** | `src/python/tests/test_slice57_consumer_e2e.py` (new; Tiers 1/2/5 `MTP-W1..W5`, `MTP-R1..R7`, `MTP-L1..L2`, `MTP-E1..E4`, `MTP-T1..T3`, `MTP-F1..F4`), `src/python/tests/test_slice57_polyglot_chaos_soak.py` (new; polyglot live stack + Stage 1 replication/stalled-replicator/GDPR runbook + `SIGKILL`/MCP-contention/`0555` chaos + sustained `600 s` soak) | Uses checkout-owned `.venv` wheel (`default-embedder` + `default-reranker`). Verify `ruff`, `pyright`, `pytest` (both default CI env and `FATHOMDB_S57_FULL=1`). |
| **TypeScript E2E & RO reader worker** | `src/ts/tests/slice57-e2e-polyglot.test.ts` (new; strictly provider-free everyday ingest/query/RO-coexistence/backup/erasure E2E + CLI-invocable RO reader helper mode for polyglot stack & soak) | Uses checkout-owned `src/ts` N-API build (`node:test`). Verify `tsc --noEmit`, `node --test`, and `scripts/tests/test_ts_cache_coverage_split.sh`. |
| **Nextest scheduler config** | `.config/nextest.toml` (unconditionally register `binary(slice57_real_world_e2e) \| binary(slice57_migrate_recover_e2e)` in `serial-contended` per `Nit-2`) | Verify `bash scripts/tests/test_nextest_config_selectors.sh`. |
| **Product defect fixes (if surfaced)** | Scoped strictly to verified root causes in `fathomdb-engine`, `fathomdb-mcp`, `fathomdb-cli`, `fathomdb-sdk`, `fathomdb-py`, `fathomdb-napi` (zero retrieval-code edits per `seq-445`) | Strict RED -> GREEN TDD + deterministic regression tests. |
| **Plan & execution record** | `dev/plans/0.8.38/slice-57/{plan,carbon-review,status}.md` | Coordinator owns `plan.md` & `carbon-review.md`; worker writes `status.md` in `s57` worktree. |

## 3. Detailed Workstreams (`E57-1` – `E57-7`)

### `E57-1` — 95% Everyday Real-World & Consumer Core Workloads (`MTP-W1..W5`, `MTP-R1..R7`, `MTP-L1..L2`, `MTP-E1..E4`, `MTP-T1..T3`, `MTP-O1..O3`)

Executed primarily in `src/python/tests/test_slice57_consumer_e2e.py` (note per `Nit-1`: Python read/graph helpers live on module namespaces `fathomdb.read(engine, ...)` — `get`, `get_many`, `canonical_page` with `PageRequestV1.limit` in `1..=250`, `operational_collections`, `operational_state`, `operational_state_page`, `crossed_boundary_since`, `embedding_readiness`, `projection_status`, `visibility_state` — and `fathomdb.graph(engine, ...)` — `neighbors`, `expand`), paired with `src/ts/tests/slice57-e2e-polyglot.test.ts` and `src/rust/crates/fathomdb-cli/tests/slice57_migrate_recover_e2e.rs`:

1. **Day-1 -> Day-30 Realistic Ingest & Multi-Modal Serving (`MTP-W1..W5`, `MTP-R1..R3`, `MTP-R5..R6`):**
   - Plain-text Envelope v2 `actuate` with `ProjectionSpec(vector_kinds=[adopted_kind, transient_kind])`: verify selective enrollment (`memory_source`, `memory_candidate`, `mms_entity`, `MemexItem`, `ConversationTurn` have `0` embeddings) and zero outside-`body` property leakage into FTS/vectors (`MTP-W1.1..W1.4`).
   - `1.8–2.0 MiB` saved item (`sr-*`, `dl-*`, `it-*`, `180` `k-*` chunks in 3 batches of `60` chunks = `120` ops each, multi-byte UTF-8 CJK/emoji at span boundaries, all `12` filterable item projections) with target fact planted at byte offset `1.2 MiB`: assert exact `k-*` chunk hits top-5 (under real BGE + CE `rerank_depth=20, pool_n=40` when `FATHOMDB_S57_FULL=1`; FTS in provider-free CI mode), `resolve_evidence_many` matches `source_body.encode("utf-8")[start:end]` verbatim, and `2 MiB` exact-ceiling doc actuates, indexes, and erases cleanly (`MTP-W2.1..W2.4`, `MTP-R1.1/.2/.3/.4`).
   - Semantic graph Path A (`use_graph_arm=True`, `graph_seed="fused_top_k"`, `mms_basis == "user_stated"` excluding `inferred` and app-plane edges) and Path B (`adopted_memory -> mms_entity -> adopted_memory` 2-hop via `fathomdb.graph.neighbors` + `fathomdb.graph.expand` + `resolve_graph_evidence` + standalone `fathomdb.rerank` under `FATHOMDB_S57_FULL=1`, plus `ReadContextV1.eligibility` `property_predicates` compatibility `MTP-R2.1/.2/.3`, `MTP-W3.1..W3.3`).
   - Mixed app-plane `Engine.write` (`node` + `edge` + 4 `latest_state` `op_store` collections + `t_invalid` edge closure), `WMCommitment` native provenance (`search(explain=True)`), `ConversationTurn` FTS + retirement, `fathomdb.read.get_many` (up to 256 IDs under `ReadView()` vs `_GUARD_VIEW`), dual-view `fathomdb.read.canonical_page` pagination with `page_size`-bound cursor check, `MTP-W4.1` `[valid_from, valid_until)` windows, `MTP-R6.1` closed degradation / `soft_fallback` vocabulary guard, and `MTP-R6.2` UTF-8 `fathomdb.snippet_for`.
   - Cold/warm/RO restarts, live `Engine.backup` & CLI `doctor safe-export` -> clean-path restore -> identical query serving across Python/TS/Rust, `compact` reclamation, and steady-state `-wal` bounds.
2. **Concurrency, Scaling Cliff & Large-Metadata Erasure (`MTP-R4`, `MTP-R7`, `MTP-E1..E4`, `MTP-L1..L2`, `MTP-T1..T3`):**
   - `MTP-R4.1/.2`: 8 concurrent ungated Python reader threads (`freeze_read_context -> search_with_evidence -> resolve_evidence_many` + `fathomdb.read.canonical_page`) alongside continuous app-plane + MMS writer verifying GIL release, additive stability (zero spurious `StateDrifted` burst), and freeze-to-page-1 race handling.
   - `MTP-R7.1/.2` (`P2-1` CPU-accurate `fathomdb#266` shape; `1k` / `10k` / `50k` canonical nodes under `FATHOMDB_S57_SCALE_50K=1`, CI default `1k`/`5k`): populate a bounded vector-enrolled MMS cohort (`200–500` `adopted_memory` rows) plus `800` / `9.5k` / `49.5k` non-vector-enrolled canonical rows (`ConversationTurn`, `WMEntity`, `memory_source`). Measure warm median `search_with_evidence` with `rerank_depth=0` (`use_default_embedder=False`, `use_default_embedder=True` when `FATHOMDB_S57_FULL=1`, and 0-hit queries) and `_GUARD_VIEW` `fathomdb.read.get`/`get_many` latency — assert `< 200 ms` @ `10k` and sub-linear `50k/1k` growth (zero O(N) `canonical_nodes` scan cliff).
   - `MTP-E3` (run at `5,000` distinct sources + `> 80 MiB` internal metadata tables under `FATHOMDB_S57_FULL=1`, CI default scaled): retire all `5,000` sources via `erase_sources` in batches of `1,000` while retaining `800+` surviving saved items -> assert zero metadata-ceiling bricking, `100%` surviving item SHA-256 verbatim match, `0` retired rows, and `fathomdb doctor data-plane-integrity --unbounded --json` reports `0` findings (`complete: true`).
   - `MTP-L1/.2`, `MTP-E1/.2/.4`, `MTP-T1..T3`: full Python-SDK end-to-end verification of `remember -> correct -> forget`, `refresh_source` chunk retirement, shared-entity orphan GC + `actuate -> purge -> actuate`, `ErasureIncompleteError` retry (`completed_pending_erasure == True`), `as_of` / `S4-F11` expired-transient non-resurrection, bitemporal `fathomdb.graph.expand`, and `fathomdb.read.crossed_boundary_since`.
3. **Real CLI Schema Migration, Dirty-Closure Recovery & Crash Durability (`MTP-O1..O3` in `slice57_migrate_recover_e2e.rs`):**
   - Run real `fathomdb` CLI binary (`--version`, `doctor data-plane-integrity --json` live exit `71` exact 6-field schema, bounded vs `--unbounded --json`, `--check` scoped profile).
   - Migrate real golden fixtures `dev/fixtures/golden-0.8.31-schema38.sqlite` (`38 -> 41`), `golden-0.8.32-schema39.sqlite` (`39 -> 41`), and `golden-0.8.35-schema40.sqlite` (`40 -> 41`) via `fathomdb migrate --backup-dir <dir> --json <db>`: assert `status == "ok"`, `to_version == 41`, idempotent repeat `E_MIGRATE_ALREADY_CURRENT`, `--restore` byte-for-byte restoration, and `doctor data-plane-integrity --unbounded --json` `0` findings.
   - **`MTP-O2` split (`P2-1` exact schema & exit-code contract):**
     - (a) On Schema `38/39/40`, dirty active erasure debt refuses `fathomdb migrate` fail-closed with `E_MIGRATE_PENDING_ERASURE` (exit `70`, zero backup/DB mutation) while unadmitted `phase='queued'` requests survive `39/40 -> 41` migration cleanly (`migration_runner.rs:2615-2629`).
     - (b) On Schema `41`, construct a dirty erasure closure and verify `fathomdb recover --accept-data-loss --complete-erasures --json <db>` clears it with **exit `64` (`RECOVERY_ACCEPTED_LOSS`)** when `closure_ids` is non-empty (`recover.rs:24-28`), idempotent repeat exits **`0`**, `100%` surviving canonical body SHA-256 digests match verbatim, and `doctor check-integrity --full` exits **`0`**.
   - Exercise Memex's `open_fresh` sequence + `SIGKILL` under `SyncMode::Normal` and `SyncMode::Full`.

### `E57-1b` — Forward-Looking Consumer Workloads (Tier 5: `MTP-F1..F4` in `test_slice57_consumer_e2e.py`)

1. **`MTP-F1` (Multi-Compartment Isolation & Cascade Purge):** 4 compartments (`private/hr`, `board`, `engineering`, `customer:acme`) sharing a common `mms_entity` hub (`"Alex"`). Query from `engineering` (both `ScopePolicy` and `PropertyPredicate` compartment filters) across FTS, real-BGE dense vector + real TinyBERT CE reranking (under `FATHOMDB_S57_FULL=1`), `fathomdb.read.canonical_page`, and 1-hop/2-hop graph traversal -> `0` cross-compartment leaks! Then cascade-erase `private/hr` via `erase_sources` -> `0` surviving hits, `100%` preservation of other compartments and shared `"Alex"` entity.
2. **`MTP-F2` (Cross-Corpus Synthesis — `CollapseOptions`, `ce_windows`, `pack_evidence`, honoring `P2-1` `8 MiB` cap):**
   - Populate `50+` multi-chunk transcripts (`~1,500–5,000` chunks under `FATHOMDB_S57_FULL=1`, CI default scaled). Execute `search_with_evidence` with `CollapseOptions(collapse_by="mms_item", max_per_group=2)` + date predicates -> assert no single transcript monopolizes top-K, eligibility precedes collapse, and `dropped_edge_hits == 0`.
   - Exercise `ce_observations=True`, `ce_windows=CeWindowOptions(...)`, `map_ce_winner_to_evidence`, and `pack_evidence` across `50` documents kept `<= 128 KiB` each (`<= 6.4 MiB` total `< 8 MiB` `pack_evidence` aggregate body cap), converting `CeEvidenceMapping` integer offsets to canonical decimal string `SourceLocator` `utf8_bytes` coordinates; verify emitted byte coordinates match canonical source bodies verbatim AND explicitly verify `> 8 MiB`, `> 50` items, and out-of-range spans fail closed with `InvalidArgumentError`.
3. **`MTP-F3` (8-Client Hub Concurrency & Durable Outbox):** 8 concurrent reader threads polling `fathomdb.read.visibility_state`, `fathomdb.read.canonical_page`, and `search_with_evidence` alongside concurrent transcript ingest, high-churn outbox `Engine.write` appends/acks/purges, and in-flight erasure fences -> assert monotonic `visibility_state.canonical_write_boundary` and `generation` across reopens, zero snapshot tearing, and bounded `-wal`.
4. **`MTP-F4` (Bulk `~50 MiB` Transcript Import & Multi-Source Partial Erasure):** Under `FATHOMDB_S57_BULK_50MB=1` (CI default smaller), ingest `100` transcripts totaling `~50 MiB` (`~3,000` chunks) via `Engine.actuate` with real `use_default_embedder=True` -> assert bounded RSS/FD/`-wal`, clean `drain()`, and `0` `data-plane-integrity --unbounded` findings. Separately test a derived semantic node with dependencies on `N >= 2` canonical sources when `1` source is erased via `erase_source`, verifying documented dependency closure / invalidation with zero corruption of surviving sources.

### `E57-2` — First-Class `fathomdb-mcp` Real-World E2E (All 3 Deployment Modes + `SC-11` Startup Probe)

Implemented in `src/rust/crates/fathomdb-mcp/tests/slice57_real_world_e2e.rs` (defaulting to `CARGO_BIN_EXE_fathomdb-mcp`, and during Slice `57` campaign also executed with `FATHOMDB_S57_MCP_BIN=<worktree>/target/release/fathomdb-mcp` built with `--features default-embedder` so real-BGE hybrid search + `feedback` recording run over live stdio JSON-RPC!):

1. **Mode 1 — Standalone RO + `roots` over real stdio JSON-RPC (`P1-1` exact config & binary split):**
   - Spawn `fathomdb-mcp` across two startup configs (`result_format: "text"` and `result_format: "structured"`) with `roots` directory containing `.sqlite` files + a configured RO store.
   - Under default `CARGO_BIN_EXE_fathomdb-mcp`: run `search_mode: "text"` (`use_default_embedder: false`) executing `list_stores` -> `use_store` -> `orient` -> `search` -> continuation paging -> `fetch` -> `expand` -> `freeze: true` alongside a live external writer process committing updates (verifying live visibility, exact `7`-tool read-only surface, clean write refusal, and clean fail-closed refusal on `mode: "hybrid"` without an embedder).
   - Under `FATHOMDB_S57_MCP_BIN` (`--features default-embedder`, warm BGE cache): run `use_default_embedder: true` with both `mode: "text"` and real-BGE `mode: "hybrid"` over stdio in both `"text"` and `"structured"` formats.
2. **Mode 2 — Standalone RW scoped over real stdio JSON-RPC (`P1-1` `feedback` contract):**
   - Spawn `fathomdb-mcp` with `allow_writes: true`, `scope: { read: ["tenant-a"], write: "tenant-a" }` on a DB pre-seeded with `"SECRET_TENANT_B_CANARY"` under `"tenant-b"`, `telemetry_dir`, and `allowed_node_kinds` / `allowed_collections` allowlists.
   - Execute `actuate`, `put_latest_state`, allowlist enforcement, and zero `"SECRET_TENANT_B_CANARY"` disclosure across every response (`AC32-MCP-SAFETY-04`).
   - Verify `telemetry_dir` creates the epoch sink file (`<store>.<pid>.<epoch>.jsonl`): under default non-embedder `CARGO_BIN_EXE_fathomdb-mcp`, verify `feedback` truthfully returns `status: "not_recorded", reason: "text_mode"`; under `FATHOMDB_S57_MCP_BIN` (`default-embedder` + `mode: "hybrid"`), verify `feedback` returns `status: "recorded"` and writes correlated query + feedback JSONL records to `telemetry_dir` that subsequent erasure tracks/redacts cleanly.
3. **Mode 3 — Embedded hosted `Adapter` (`MR-004`):** Register an `open_readonly` engine (`register_engine`), a writable scoped engine (`register_engine_with_policy`), AND a live writable `ExternalLitestream` (`ExplicitMaintenance`) engine hosted read-only (`HostedStorePolicy { allow_writes: false, wal_replication_mode: None, .. }`, proving `SC-10` accepts any host WAL mode under RO hosting), plus verify `continuation_exact: false` handling cleanly.
4. **`SC-11` stdio startup refusal probe:** Spawn `fathomdb-mcp` with `telemetry_dir` paired with `roots` or an `allow_writes: false` store and assert it exits non-zero cleanly without creating `<db>.rlock`.

### `E57-3` — Polyglot Live Stack (`test_slice57_polyglot_chaos_soak.py` + `slice57-e2e-polyglot.test.ts`)

Simultaneously drive **one real database** from `6+` concurrent OS processes (all `6+` processes hard-asserted when `FATHOMDB_S57_FULL=1` or `FATHOMDB_S57_SOAK_SECS` is set; self-contained Python+CLI subset in default CI mode per `P0-1`):

- `1` active Python writer (`write` + `actuate` + `drain` + periodic `erase_source`)
- `2` spawned release `fathomdb-mcp` RO stdio servers executing continuous `orient`/`search`/`fetch`/`expand`/`freeze: true` JSON-RPC loops
- `1` Python `Engine.open_readonly` reader process
- `1` Node.js / TypeScript `Engine.openReadonly` reader process (invoked via compiled `src/ts/dist/tests/slice57-e2e-polyglot.test.js` helper mode)
- Periodic real release `fathomdb` CLI child invocations (`doctor safe-export <OUT> <DB>` -> `doctor verify-export`, `doctor status --json`, `doctor dump-mutations --json`)
- **Oracle:** `0` unhandled errors, `0` `SQLITE_CORRUPT` / `SQLITE_BUSY` crashes, every `safe-export` passes `verify-export` and `data-plane-integrity --unbounded` (`0` findings), and all readers observe live writer commits monotonically.

### `E57-4` — Stage 1 Replication + Stalled Replicator + Full GDPR Erasure Runbook (`P1-2` Exact Threshold & `TypedDict` Contracts)

In `test_slice57_polyglot_chaos_soak.py`:

- Configure a real `ExternalLitestream` + `ExplicitMaintenance` store with a real external child process holding a continuous bundled-SQLite `BEGIN DEFERRED` WAL reader/shipper connection (plus automatic real `litestream` CLI arm if `shutil.which("litestream")` is present; otherwise record `litestream CLI absent on host, covered by real external SQLite BEGIN DEFERRED shipper` honestly in `status.md`).
- **Stalled replicator detection (`P1-2`):** Because `Engine.status()` hardcodes `DEFAULT_WAL_WARNING_THRESHOLD_BYTES = 64 MiB` (`67_108_864` bytes) while only `fathomdb doctor status --json --wal-warn-bytes <N>` accepts a custom threshold:
  - Under `FATHOMDB_S57_FULL=1`, push pinned `-wal` past `64 MiB` (`>= 67,108,864` bytes via padded writes) and assert **both** `Engine.status().wal_growth_warning == True` and `fathomdb doctor status --json --wal-warn-bytes <N>` report exact matching `wal_bytes` and `wal_growth_warning == True`.
  - In fast CI mode (`< 64 MiB`), assert `Engine.status().wal_bytes == cli_json["wal_bytes"]`, `Engine.status().wal_warning_threshold_bytes == 67_108_864`, and CLI `--wal-warn-bytes <N>` reports `status == "warning"` and `wal_growth_warning == True`.
- **Full GDPR handoff runbook (`P1-2` Python `TypedDict` contract):**
  - Queue canary erasure (`maint = engine.begin_erasure_maintenance()`, `q = maint.queue_physical_erasure({"kind": "source_all_at_cut", "source_id": ...}, idempotency_key)` -> `q["outcome"] == "accepted"`), verify `maint.complete_physical_erasure(q["ticket"])` returns `{"outcome": "incomplete", "status": {"blocker": "wal_checkpoint", ...}}` while shipper holds pin (positive canary control in `-wal` + unchanged WAL salt), pause shipper, re-run `maint.complete_physical_erasure(q["ticket"])` -> `{"outcome": "complete", ...}` (`TRUNCATE`), assert **`0` canary bytes** across `[main, -wal, subsequent Engine.backup, CLI doctor safe-export]`, resume shipper cleanly on fresh post-erasure WAL salt, and verify `100%` survivor SHA-256 parity.

### `E57-5` — `SIGKILL` Chaos, MCP Contention, `0555` Mounts & Offline Maintenance (Full-Host + `taskset -c 0,1` 2-Core)

1. **`SIGKILL` chaos (`SyncMode::Normal` and `SyncMode::Full`):** Spawn real writer child processes committing batches / `actuate` / `erase_source` / `safe-export`, abruptly kill via `SIGKILL` mid-flight across repeated rounds, and assert clean recovery: `0` lost acknowledged writes on `SyncMode::Full`, `Engine.open_readonly` and `fathomdb-mcp` reopen cleanly, and `fathomdb doctor check-integrity --full` + `data-plane-integrity --unbounded` pass with `0` findings.
2. **MCP admission-cap, deadline & idle-eviction contention:** Spawn release `fathomdb-mcp` with tight `admission_cap` (`2`), `call_deadline_ms`, and `idle_timeout_secs` (`1`), hammer with concurrent pipelined JSON-RPC requests across multiple stores, verifying clean bounded backpressure / eviction without panics, deadlocks, or leaked `.rlock` FDs.
3. **`0555` read-only mounts & offline maintenance exclusion:** Verify `chmod 0555` clean DB opens via `open_readonly` (`immutable=1`) while non-empty `-wal` fails closed (with RAII `0755` restore), and offline CLI verbs (`compact`, `migrate`, `recover`, `data-plane-integrity`, `check-integrity`) fail closed with exit `71` whenever `.lock` or `.rlock` is held.
4. **2-core constrained run (`taskset -c 0,1`):** Execute both `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset` AND the Slice `57` chaos/MCP-contention tests pinned via `taskset -c 0,1`.

### `E57-6` — 3 New QEMU/KVM `dm-flakey` Block-Layer Power-Loss Cases (`P0-2`, `P2-2`)

Extend `src/rust/crates/fathomdb-tc5-benchmark/src/bin/fathomdb-dmflakey-harness.rs` and `scripts/run-dmflakey-campaign.sh` (`ALL_CASES`: `13 -> 16`, `run_self_test`: `13 -> 16`):

- **Non-vacuous cut-timing discipline (`P0-2` & `P2-2`):** Every new `poweroff` scenario emits `READY_FOR_CUT` **before** entering a sustained `>= 1.5–2.0 s` active loop, and `run_single_cut_case`'s `poweroff` branch in `scripts/run-dmflakey-campaign.sh` enforces `! grep -F "SCENARIO_COMPLETE" "$oracle_log"` before `qmp_hard_poweroff` (matching `run_migrate_cut_case:886-888`) so a completed run can NEVER masquerade as a mid-stream power cut!
- **Updated `verify_after_reboot` (`scripts/run-dmflakey-campaign.sh:613-618`):** Run `fathomdb doctor data-plane-integrity --unbounded --json` for all 3 new scenarios (alongside `migrate_cut`) and run `fathomdb doctor verify-export --json` across all promoted export/backup files in `backup_safe_export`.

1. **`full_backup_safe_export_part_poweroff`** (`scenario=backup_safe_export`, `sync_mode=full`, `fault_mode=poweroff`):
   - Seed a multi-MiB padded store (so each `VACUUM INTO` + fsync + `.part` promote takes `~30–100 ms`), emit `READY_FOR_CUT`, then continuously loop interleaved `ACK`'d writes + `engine.backup(backups/b-NNN.sqlite)` + `engine.safe_export(exports/e-NNN.sqlite, ...)` until QMP `quit` cuts power mid-stream.
   - **Post-reboot oracle:** Live `/mnt/flakey/fathom.db` recovers `100%` of `SyncMode::Full` `ACK`'d rows, passes `doctor check-integrity --full` + `doctor data-plane-integrity --unbounded` (`0` findings), and every promoted `*.sqlite` in `backups/` and `exports/` passes `fathomdb doctor verify-export --json` (`PRAGMA integrity_check == "ok"`, SHA-256 matches) — never leaving a truncated/corrupt promoted target file!
2. **`full_post_drain_ckpt_ro_poweroff`** (`scenario=post_drain_ckpt_ro`, `sync_mode=full`, `fault_mode=poweroff`):
   - Open writable `Engine` + concurrent `Engine::open_readonly` reader (alternating active snapshots and idle releases so both `PASSIVE` and unpinned `RESTART` paths execute), emit `READY_FOR_CUT`, then continuously loop `(padded write/actuate -> RO read check -> engine.drain(5_000))` until QMP `quit` cuts power mid-flight.
   - **Post-reboot oracle:** Zero lost `SyncMode::Full` `ACK`s, stale `.lock`/`.rlock` recover cleanly via both `Engine::open_readonly` and writable `Engine::open`, `check-integrity --full` + `data-plane-integrity --unbounded` (`0` findings).
3. **`full_litestream_explicit_truncate_poweroff`** (`scenario=litestream_explicit_truncate`, `sync_mode=full`, `fault_mode=poweroff`):
   - Open `Arc<Engine>` with `WalReplicationMode::ExternalLitestream` + `PhysicalErasurePolicy::ExplicitMaintenance`, seed survivor rows + `16` distinct padded canary sources (`CANARY_ERASED_PII_<k>`), queue all tickets up front (`queue_physical_erasure`), acquire `begin_erasure_maintenance()`, emit `READY_FOR_CUT`, then loop `INFLIGHT`/`ACK` `complete_physical_erasure(ticket_k)` across the queued tickets (with light `step_delay_ms` / padded WAL) until QMP `quit` cuts power mid-batch/mid-`TRUNCATE`.
   - **Dedicated `verify_litestream_explicit_truncate` branch (`P0-2` — mirroring `verify_migrate_cut`, never invoking `recover_complete_erasures` or `engine.purge`):** Reopen `Arc<Engine>` with `WalReplicationMode::ExternalLitestream` + `PhysicalErasurePolicy::ExplicitMaintenance`; assert `0` canary bytes for every `ACK`'d ticket; complete all remaining queued/in-flight tickets via `begin_erasure_maintenance()` -> `complete_physical_erasure` -> `CleanupResult::Complete`; assert `0` canary bytes across `[main, -wal]` for all `16` canaries; assert `100%` survivor SHA-256 parity; run post-recovery write/erasure probe through `ExplicitMaintenance`; pass `check-integrity --full` + `data-plane-integrity --unbounded` (`0` findings).
4. **Local `TempDir` unit self-tests (`fathomdb-dmflakey-harness.rs`):** Add deterministic local `TempDir` unit tests exercising `backup_safe_export`, `post_drain_ckpt_ro`, and `litestream_explicit_truncate` (both Outcome A unfinished-ticket retry and Outcome B completed-ticket) so `cargo test -p fathomdb-tc5-benchmark --bin fathomdb-dmflakey-harness` verifies every parser and verifier offline without KVM.

**Live QEMU/KVM Execution (`P2-2`):** Stage `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm` by copying ONLY `noble-server-cloudimg-amd64.img` + `SHA256SUMS` from `/mnt/data/worktrees/fathomdb-0.8.32-dmflakey-vm` (never copying `0.8.32`'s `root-prepared.qcow2`), run `bash scripts/run-dmflakey-campaign.sh --self-test` (`16` cases), and execute live KVM over `/dev/kvm`:
`bash scripts/run-dmflakey-campaign.sh --vm-dir /mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm --harness-bin /mnt/data/worktrees/fathomdb-0.8.38-s57/target/release/fathomdb-dmflakey-harness --cli-bin /mnt/data/worktrees/fathomdb-0.8.38-s57/target/release/fathomdb --scenarios full_active_commit_poweroff,full_backup_safe_export_part_poweroff,full_post_drain_ckpt_ro_poweroff,full_litestream_explicit_truncate_poweroff`
Record full `campaign-summary.json` metrics in `status.md`.

### `E57-7` — Sustained Mixed-Load + MCP Stdio Soak (`>= 600 s` / 10 min)

In `test_slice57_polyglot_chaos_soak.py` (default CI-fast `10 s`, executed at `FATHOMDB_S57_FULL=1 FATHOMDB_S57_SOAK_SECS=600` during Slice `57`):

- Continuous multi-process workload: `1` active writer (`write` + `actuate` + `drain` + periodic `erase_source` + periodic `backup`) + `2` spawned release `fathomdb-mcp` stdio servers executing continuous multi-turn queries + Python RO reader + TS RO reader + periodic CLI `doctor safe-export` & `status --json`.
- Sample every `30 s` and assert strict bounds:
  - Process RSS across writer + both `fathomdb-mcp` servers bounded (final-third median `<= 2.0x` post-warmup baseline + `128 MiB` slack).
  - `/proc/<pid>/fd` open FD count bounded (`<= 128` per process, zero steady upward drift).
  - `/proc/<pid>/task` thread count bounded (stable after warmup).
  - `-wal` file size bounded below steady-state ceiling (`< 64 MiB` after post-drain checkpoints).
  - `0` unexplained errors, `0` cross-scope leaks, `0` `SQLITE_CORRUPT`, `0` DPI findings post-soak, and record p50 / p95 / p99 latencies for write, search, MCP stdio search, and `safe-export` in `status.md`.

## 4. Acceptance Criteria & Verification Gate

Slice `57` is ready for Gemini Carbon Medium code review and merge onto `dev/0.8.38` only when all of the following hold:

1. **Plan Review:** Independent Gemini Carbon Medium review of `dev/plans/0.8.38/slice-57/plan.md` returns `APPROVE`.
2. **All 7 Workstreams Executed Against Real Artifacts (`0` Unexplained Failures):**
   - `E57-1` + `E57-1b`: `test_slice57_consumer_e2e.py` passes in BOTH full campaign mode (`FATHOMDB_S57_FULL=1 FATHOMDB_S57_SCALE_50K=1 FATHOMDB_S57_BULK_50MB=1`) AND CI-simulated default mode (`FATHOMDB_SKIP_NETWORK_TESTS=1`) against checkout-owned Python wheel (`default-embedder` + `default-reranker`), `slice57_migrate_recover_e2e` passes against real `fathomdb` CLI binary, and `slice57-e2e-polyglot.test.ts` passes against checkout-owned TS N-API build (and passes `scripts/tests/test_ts_cache_coverage_split.sh`).
   - `E57-2`: `fathomdb-mcp --test slice57_real_world_e2e` passes in BOTH default debug mode (`CARGO_BIN_EXE_fathomdb-mcp`) AND with `FATHOMDB_S57_MCP_BIN=/mnt/data/worktrees/fathomdb-0.8.38-s57/target/release/fathomdb-mcp` (`--features default-embedder` hybrid stdio + `feedback` recording + `SC-11` startup refusal).
   - `E57-3` + `E57-4` + `E57-5` + `E57-7`: `test_slice57_polyglot_chaos_soak.py` passes in full campaign mode (`FATHOMDB_S57_FULL=1 FATHOMDB_S57_SOAK_SECS=600` = 10-minute sustained soak with all `6+` polyglot processes hard-asserted) + CI-simulated default mode (`FATHOMDB_SKIP_NETWORK_TESTS=1`) + `taskset -c 0,1` 2-core chaos run + `bash scripts/check-low-core-concurrency.sh --iterations 2 --require-taskset`.
   - `E57-6`: `cargo test --locked --offline -p fathomdb-tc5-benchmark --bin fathomdb-dmflakey-harness` passes (all local unit self-tests), `bash scripts/run-dmflakey-campaign.sh --self-test` (`16` cases) passes, AND live QEMU/KVM `dm-flakey` campaign passes `4/4` (`full_active_commit_poweroff` + all `3` new `0.8.38` power-loss cases, `all_ok: true`, zero host `sudo`, staged in `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm`).
3. **TDD Defect Closure:** Every verified defect surfaced during Slice `57` is fixed via strict RED -> GREEN TDD with deterministic regression tests (zero retrieval-code scope `seq-445`).
4. **Workspace & Governance Gates:**
   - `cargo fmt --all -- --check`
   - Strict `--all-targets -- -D warnings` Clippy across `fathomdb-tc5-benchmark`, `fathomdb-mcp`, `fathomdb-cli` (and any crate touched by defect fixes)
   - `.venv/bin/ruff check` + `.venv/bin/pyright` on new Python test files
   - `cd src/ts && npm run typecheck` + `node --test dist/tests/slice57-e2e-polyglot.test.js` + `bash scripts/tests/test_ts_cache_coverage_split.sh`
   - `python3 scripts/check-test-target-coverage.py`, `bash scripts/tests/test_nextest_config_selectors.sh`, `bash scripts/check-module-boundaries.sh`, `python3 scripts/check-sdk-surface-parity.py`, `bash scripts/check-governed-surface-pin.sh`, `bash scripts/check-release-smoke-sdk-compile.sh`, `bash scripts/agent-lint-md.sh`, `bash scripts/check-release-state-views.sh`.
   - Clean process hygiene (`0` lingering `fathomdb-mcp` / `qemu-system-x86_64` / reader child processes).
5. **Code Review & Rotation Handoff:** Independent Gemini Carbon Medium code & verification review of `s57` returns `APPROVE`, Slice `57` lands on `dev/0.8.38`, `release-state-0.8.38.json` & `STATUS-0.8.38.md` advance cleanly to **Slice `60`**, temporary `s57` worktree is pruned, and coordinator rotates cleanly before Slice `60`.
