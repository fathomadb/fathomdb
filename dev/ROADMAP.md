---
status: ACTIVE
scope: post-0.8.39
updated: 2026-12-30
---

# FathomDB Roadmap

Start here for active release placement, deferred scope, review checkpoints,
and preserved backlog.

The [product hygiene roadmap](hygiene-roadmap.md) tracks cross-release
correctness, quality, performance, and qualification risks separately from this
release schedule. For historical reference on the December 2026 workflow and
prompting audit (reference record only, not an execution playbook to follow),
see the [repo hygiene and prompt collaboration journal](repo-hygiene-and-prompt-collaboration-journal.md)
(active operator prompting guide: [how-to-prompt-this-repo.md](how-to-prompt-this-repo.md)).

This is a roadmap, not implementation authority. Release placement is owned by
[`plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`](plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md).
A release becomes executable only when it has an approved plan, release-state
file, and board. Public publication always requires a distinct explicit HITL
decision.

## Current position

- **Active release lookup:** Run `python3 scripts/release-current.py` for the
  authoritative live release state and board.
- **Latest published public release:** **`0.8.39`** (`v0.8.39`, `15f0e9fdd`,
  `2026-12-26`, Schema `41`, `seq-459`): low-latency observability
  (`engine.metrics_snapshot()`, `CounterSnapshot.errors_by_code`, `ADR #110`),
  `F3` `PropertyPredicate` `in`/`and`/`or` (`ADR #111`), governed
  `read.catalog()` (`ADR #112`), `1F` graph pagination & `cte_cap = 2500`
  truthfulness (`ADR #113`), prebuilt CLI binaries + `Node 24 LTS + Node 26 LTS`
  (`ADR #114`), gated `CpuBatchPacingConfig` (`ADR #115`, `enabled = false`
  default / Slice `53` `PART A: DEFERRED`), and `0.8.39+tegra` Pages delivery
  (`66` governed SDK ops / `110` allowlist members / `50` shared error classes /
  `78` facade types / `23` CLI doctor verbs). See
  [0.8.39 plan](plans/0.8.39/plan.md),
  [state](plans/release-state-0.8.39.json), and
  [board](plans/runs/STATUS-0.8.39.md). Prior releases: **`0.8.38`** (`v0.8.38`,
  `ecea52b20`, `2026-12-22`, Schema `41`, `seq-454`/`seq-455`) delivered
  `Engine::open_readonly` & dual-lockfile coexistence (`ADR #108`), Stage 1
  single-writer replication (`ADR #109`), and coordinated WAL checkpointing;
  **`0.8.37`** (`v0.8.37`, `55d4ae660`, `2026-12-14`, Schema `41`, `seq-444`)
  delivered `O8`/`O1` CE observations/windows (`ADR #106`), `pack_evidence`,
  `O4` bounded grouping (`ADR #107`), and provider-free `QueryVectorInput`;
  **`0.8.36`** (`v0.8.36`, `2026-12-10`, Schema `41`) delivered Path A Rust
  vector storage & SIMD kernel (`fathomdb-vector-simd`).
- **Active `0.8.40` scope (`seq-460`, `2026-12-30`):**
  1. **Workstream A (`1F` / `1H-2`):** `100k`-node / `1M`-bodyless-edge /
     `100k`-active-vector high-scale qualification + superseded-vector retention
     hygiene (`P3` default-on unchanged-body reuse, `P2` opt-in `ActiveOnly`
     retention, `P1` `active_head_count` zone map, covering active edge indexes,
     bounded graph/integrity scans, watermarked `status()`).
  2. **Workstream B (`1E`):** Parent/chunk lifecycle & scored-text separation
     Pattern 3 completion (`ActuationOperationV1::ActivateStagedSource`, `O(1)`
     atomic cutover, `dependency_closure` P0 fix, `TextLedger` tuning, bounded
     MCP `properties` readback).
  3. **Holds:** Single additive Schema `41 -> 42` migration (`S42-SCALE-RETENTION`);
     CUDA `12.6` unchanged; `1G` Public OSS / MkDocs overhaul postponed to
     `0.8.41`; `1D` deferred past `0.8.40`.
- An open todo does not automatically become roadmap scope. Work enters this
  map only when backed by a schedule, draft scope, or explicit backlog record.

## Status vocabulary

| Status | Meaning |
| --- | --- |
| **Reported release blocker** | Defect assigned to a release for reproduction and disposition before publication. |
| **Proposed release scope** | Candidate work assigned to a release for revalidation; not implementation authority. |
| **Review checkpoint** | Decision point to run, defer, or park a preregistered experiment. |
| **Backlog** | Preserved work with no release slot; scheduling requires an HITL decision. |
| **Parked** | Deliberately outside the release path until named evidence or an ADR reopens it. |
| **Requested** | Owner-requested candidate with no release slot yet. |

## Release map

| Release | Status | Theme |
| --- | --- | --- |
| **`0.8.27`–`0.8.32`** | **Published** | Correction-safe erasure (`0.8.27`), Tegra CUDA pool + explicit maintenance (`0.8.28`–`0.8.29`), model release (`0.8.30`), property graph core + offline `37 -> 38` migrate + Inspector `0.3.0` (`0.8.31`), caller `scope` + production `fathomdb-mcp` + bulk writes + `sync_mode` (`0.8.32`, Schema `39`; [plan](plans/0.8.32/plan.md)). |
| **`0.8.33`** | **Complete (internal-only)** | Repository & workstation hygiene, `dev/` detox, `dev/interfaces/` capability contracts, `scripts/` & verify-runtime optimization, Rust test-binary grouping; merged to `main` non-deployed ([closeout](plans/0.8.33/CLOSEOUT.md), [plan](plans/0.8.33/plan.md)). |
| **`0.8.34`** | **Published** | Tier 2 production foundations (`v0.8.34`, `2026-12-04`, Schema `40`): full crash-resilient multi-version `fathomdb migrate` (`0.8.30+`) & streaming `fathomdb export`/`import` ([schema design](design/schema-management/design.md)), resumable 10k-bounded + offline `--unbounded` `doctor data-plane-integrity`, in-process `VACUUM INTO` hot backup & compaction, Inspector backup/export, and CI sharding ([plan](plans/0.8.34/plan.md), [status](plans/runs/STATUS-0.8.34.md)). |
| **`0.8.35`** | **Published (`v0.8.35`)** | Publishable scale/latency benchmarking (`docs/benchmarks/index.md`), runner upgrades, competitive evaluations on frozen `0.8.34` Schema `40` surface, and 6 pre-1.0 verification hardening harnesses ([plan](plans/0.8.35/plan.md), [status](plans/runs/STATUS-0.8.35.md)). |
| **`0.8.36`** | **Published (`v0.8.36`)** | Two-phase release (`2026-12-10`, Schema `40 -> 41`): **Phase 1** repo cleanup, residual `fathomdb-engine/tests/` standalone-to-grouped consolidation, targeted `0.8.35` benchmark & security-audit fixes; **Phase 2** **Path A Rust vector storage & SIMD kernel** replacing `sqlite-vec`/`vec0` with normal SQLite packed-`BLOB` tables + published `fathomdb-vector-simd` (`Bin1F32` default + optional `Bin1Sq8F32`, clearing `HG-8`), indexed `canonical_property_values` driving, Python/TS `FilterTerm::Property` parity, and physical-erasure admission fix ([plan](plans/0.8.36/plan.md), [status](plans/runs/STATUS-0.8.36.md)). |
| **`0.8.37`** | **Published (`v0.8.37`)** | **Retrieval precision, bounded grouping, exact evidence packaging & provider-free queries** (`2026-12-14`, Schema `41` unchanged, `seq-444`): `O8` actual raw CE logits/pool stats & `O1` opt-in bounded Best-Window CE (`ADR #106`, Slice 20); bounded Candle CPU study (Slice 30); stateless exact UTF-8 evidence packaging `pack_evidence` / `map_ce_winner_to_evidence` (Slice 40A); `O4` group-aware bounded grouping `CollapseOptions` (`ADR #107`, Slice 40B); compatible provider-free `QueryVectorInput` under `EmbedderChoice::None` (`ADR #67` Slice 50 amendment); and Slice 60 non-blocking dispositions ([0.8.37 plan](plans/0.8.37/plan.md), [status](plans/runs/STATUS-0.8.37.md)). |
| **`0.8.38`** | **Published (`v0.8.38`)** | **Live multi-process operations, Stage 1 replication & bounded WAL checkpointing** (`2026-12-22`, `ecea52b20`, Schema `41` unchanged, `seq-454`/`seq-455`): cross-process read-only coexistence (`Engine::open_readonly` / dual-lockfile `.lock` + `.rlock`, `ADR #108`) enabling live out-of-process CLI `doctor safe-export`, concurrent `fathomdb-mcp` reads (`SC-10`/`SC-11`), and `fathomdb-inspector` `0.8.38` live-writer/WAL parity, Stage 1 single-writer replication (`Engine::backup` snapshots and opt-in `WalReplicationMode::ExternalLitestream` under Option 2 `NO_CKPT_ON_CLOSE = 0`, `ADR #109`), coordinated post-`drain()` / bulk-ingest WAL checkpointing bounding `-wal` growth, and Slice `58` remediations ([0.8.38 plan](plans/0.8.38/plan.md), [status](plans/runs/STATUS-0.8.38.md)). |
| **`0.8.39`** | **Published (`v0.8.39`)** | **Low-latency observability, expanded property filtering, graph neighbor pagination, Node 24/26 LTS & pre-`0.9.0` SDK polish** (`2026-12-26`, `15f0e9fdd`, Schema `41` unchanged, `seq-459`): `engine.metrics_snapshot()` & error ergonomics (`ADR #110`), `F3` `PropertyPredicate` `in`/`and`/`or` (`ADR #111`), governed `read.catalog()` (`ADR #112`), `1F` `fdbgc1.` graph pagination & `cte_cap = 2500` truthfulness (`ADR #113`), `PR-10` prebuilt `fathomdb-cli` binaries + `Node 24 LTS + Node 26 LTS` (`ADR #114`), and gated `CpuBatchPacingConfig` (`ADR #115`, `enabled = false` / `PART A: DEFERRED`, leaving `1H-3` unparked) ([0.8.39 plan](plans/0.8.39/plan.md), [status](plans/runs/STATUS-0.8.39.md)). |
| **`0.8.40`** | **Active (`dev/0.8.40`, `seq-460`)** | **High-scale qualification (`100k`/`1M`/`100k`), superseded-vector retention hygiene (`1F`/`1H-2`), and `1E` parent/chunk lifecycle & scored-text separation**: single additive Schema `41 -> 42` migration (`S42-SCALE-RETENTION`), `P3` default-on unchanged-body reuse + `P2` opt-in `ActiveOnly` retention + `P1` `active_head_count` zone map, covering active edge indexes + bounded BFS/integrity + watermarked `status()`, and `ActuationOperationV1::ActivateStagedSource` (`O(1)` atomic cutover) + `dependency_closure` P0 fix + bounded MCP `properties` readback. CUDA `12.6` unchanged; `1G` moved to `0.8.41` ([0.8.40 plan](plans/0.8.40/plan.md), [0.8.40 scope](plans/0.8.40/scope.md)). |
| **`0.8.41` / `0.9.0`** | **Proposed / Planning** | **Public OSS readiness, MkDocs overhaul & package-local agent recipes (`1G`, moved from `0.8.40`):** dedicated slot for rolled-forward Public OSS docs, MkDocs overhaul, CI-tested recipes, and MSRV evaluation ([rolled-forward scope](plans/0.8.33/rolled-forward-public-oss-scope.md)) + package-local agent data docs ([agent storage proposal](notes/agent-storage-sdk/03-fathomdb-agent-storage-proposal.md)); **deferred `1D` narrow on-demand `similar_to_record` candidate triage** gated on pilot/consumer pull; and remaining [0.9.0 backlog](plans/0.9.0/backlog.md) (`PR-15`/`PR-16`/`PR-18`, `seq-404`). |
| **January 2027 GPU window** | **Planned research** | **CUDA `12.6` vs. `13.0`, Jetson Orin AGX wipe boundary & post-Quadro `windchill3` qualification (`3c`, `seq-445`)**: execute the 5-step usage, `site-packages` coexistence/ABI, Blackwell PTX, and decoupled JetPack 6 preservation research plan after `windchill3`'s January 2027 Quadro display-card upgrade ([CUDA/Jetson/host design note](design/cuda-13-jetson-and-host-transition.md)). |
| **Post-`0.9.0` / Post-`1.0`** | **Checkpoints & Parked** | **`0.9.1` review checkpoint:** re-evaluate multiple named semantic projections per record (`1C`, parked pre-`1.0`). **Post-`0.9.0` (`1.2.x` candidate):** explore progressive operating-tier resource budgets experimentally (`1B`). **Post-`1.0` / Post-`1.5` backlog & formally parked ([2026-12-17 parking register](notes/parked-decisions-2026-12-17.md)):** Multi-device Need 2 Stage 2 (`PR-21` + `PR-19`), Path B Partitioned IVF-Flat / ANN beyond `~2–4M` vectors (`1H-2`, post-`1.0`; `HG-8` cleared), Browser-native WASM/OPFS (`1H-1`, post-`1.0`), Production cross-platform `int8` ORT shipping (`1H-3`, remains unparked/eval-only after `0.8.39` Slice `53` `3a` landed gated `enabled = false` / `PART A: DEFERRED`), and Engine-stored LLM KV caches / hidden-state infrastructure (`1H-4`, permanently outside pre-`1.0`). |

## Needs discussion before planning

These workstreams require dedicated research or architectural discussion before being committed into an executable release plan (see [Path to Production Checklist](notes/production-readiness/PATH-TO-PRODUCTION-CHECKLIST.md)):

- **Parent/chunk lifecycle & scored-text separation (`1E`, `seq-460` — promoted into `0.8.40` Workstream B):**
  - The 3-question research spike ([parent-chunk-and-scored-text-research-2026-12-17.md](notes/parent-chunk-and-scored-text-research-2026-12-17.md)) completed in `0.8.40` Prework (`spike-s3`, `spike-s4`), ratifying Pattern 3 completion (`ActuationOperationV1::ActivateStagedSource`, `dependency_closure` P0 fix, `TextLedger` tuning, bounded MCP `properties` readback) in `0.8.40` while parking Pattern 5 stand-off byte-span tables for `1.x`.
- **High-scale qualification & superseded-vector retention (`1F` / `1H-2`, `seq-460` — promoted into `0.8.40` Workstream A):**
  - `0.8.40` Prework (`spike-s1`, `spike-s2`) completed empirical measurement at `100k` nodes + `1M` bodyless edges + `100k` active (`+ 1M` superseded) 384-d vectors, ratifying Schema `41 -> 42` (`active_head_count` zone map, covering active edge indexes, partial `body IS NOT NULL` edge indexes, `vector_retention` column), `P3` default-on unchanged-body reuse, `P2` opt-in `ActiveOnly` retention, bounded BFS/integrity, and watermarked `status()` in `0.8.40` while keeping Cypher/analytical graph expansion rejected.
- **January 2027 CUDA `12.6` vs. `13.0`, Jetson Orin AGX & `windchill3` Quadro transition (`3c`, `seq-445`):**
  - Deferred out of December `0.8.39` and `0.8.40` to **January 2027** to align with upgrading `windchill3`'s Maxwell Quadro K620 display card (`sm_50`). All hardware constraints (including the JetPack 6 -> JetPack 7.2 full-system-wipe barrier on Jetson Orin AGX and `x86_64`/Tegra CUDA-major decoupling), 4 candidate packaging options, and the 5-step January experiment plan are recorded in [cuda-13-jetson-and-host-transition.md](design/cuda-13-jetson-and-host-transition.md) (see also [ADR-0.8.28](adr/ADR-0.8.28-cuda-version-support-policy.md) and [0.8.37 CUDA review closure](plans/0.8.37/slice-70/cuda-review-closure.md)).
- **Low-latency observability, error ergonomics & SDK polish (Item 8 — shipped in `0.8.39`, `ADR #110`):**
  - Landed in `v0.8.39` (`15f0e9fdd`) under [low-latency-observability.md](design/low-latency-observability.md).

## Experimental review checkpoints

Promotion from any checkpoint requires requirements, acceptance criteria,
design, TDD, and verification:

- **Candle CPU `4×` micro-batch + foreground-yield (`3a` / `1H-3`, `0.8.39` Slice `53`):**
  landed in `v0.8.39` (`ADR #115`) as opt-in `CpuBatchPacingConfig` with
  `enabled = false` default (`PART A: DEFERRED` after Slice `53` qualification);
  `1H-3` production `int8` ORT remains unparked/eval-only until future Candle
  CPU batching evidence closes the gap
  ([parked-decisions-2026-12-17.md](notes/parked-decisions-2026-12-17.md)).
- **`0.9.1` multiple named semantic projections checkpoint (`1C`, `seq-445`):**
  re-review native multi-projection per record only after derived child records
  plus `0.8.37` `CollapseOptions` establish a measured net retrieval gain over
  single-vector representations under equal resource budgets.
- **Post-`0.9.0` progressive operating-tier resource budgets (`1B`, `seq-445`):**
  explore experimentally after `0.9.0` whether explicit install, RSS, startup,
  and readiness budgets across progressive tiers (*Core*, *Semantic*,
  *Enhanced*, *Accelerated*) are achievable; target **`1.2.x`** if worthy.
- **Candidate selection & associative retrieval:** entity/alias expansion,
  complementary-evidence selection, MMR/diversity beyond accepted `A0`,
  associative PPR/graph diffusion, and automatic profile routing (only after
  at least two manual profiles show valid held-out gain with inspectable
  fallback).
- **SDK `hints` default:** `hints` is default `true` in MCP and opt-in
  (`default = false`, landed in `0.8.31`) in SDKs; revisit only if measured
  caller value justifies changing the SDK default.
- **Concurrent query coalescing:** evaluate single-flight or GPU batching for
  burst query embeddings only when query embedding becomes a measured
  bottleneck.
- **Integrity & release expansion:** full integrity-job orchestration,
  generalized repair planning, and exhaustive scale-by-feature-by-CUDA matrices
  require proof that representative checks miss a material failure.

## Unscheduled product backlog

- **Multi-source dependency semantics:** current profile admits one canonical
  source; multi-source and derived dependency sets (`all_required` /
  `any_surviving`) remain deferred ([architecture v2](design/fathomdb-data-plane-architecture-v2.md)).
- **Governed-surface candidates (unscheduled):** op-store
  `read.state(collection, record_key?)` + current-state scan, touch/last-accessed
  support, `graph.neighbors` label filtering (beyond `0.8.39`'s 50-neighbor
  truncation truthfulness/pagination fix), and raising `engine.actuate`'s
  `1–128` operation cap / bulk-derive API (evaluated in the `1E` research spike;
  requires `_fathomdb_actuation_receipts` `CHECK` constraint migration + DPI
  bounds update). Each requires governed-surface allowlist / ADR review.
- **Caller-selected advanced reads (unscheduled):** manual named profiles,
  specialized time-scoped/changed-fact retrieval, generalized graph/state
  continuation cursors, expanded deterministic exclusion tracing, cross-op
  frozen-snapshot leases, and persisted source-complete evidence replay.
- **Independent evaluation backlog:** `EXP-C` (global-query productization at
  larger corpus cap), `EXP-D` (larger entity-rich eval set, pending HITL spend
  approval), `EXP-E` (fork gate behind `EXP-D`), and fixture-scoped scale
  characterization.
- **Runtime, connection, and read-performance backlog:** maintained in root
  [`ROADMAP.md`](../ROADMAP.md) (SQLite diagnostic-log routing, diagnostics-mode
  heap limits, runtime page-cache provisioning, connection busy timeouts,
  prepared-statement cache sizing, lookaside/page-cache profiling, f32 BLOB
  query-vector transport, Rust binary quantization).
- **Consumer documentation note:** document that opening a stdlib `sqlite3`
  connection to the same file in-process alongside an open FathomDB `Engine` is
  unsafe due to distinct SQLite library copies (separate-process inspection is
  safe).

## Requested (unscheduled)

- **Exhaustive Exact-mode parent/group collapsing (requested `2026-11-29`; bounded mode landed in `0.8.37` Slice 40B):**
  group-aware **bounded** collapsing (`CollapseOptions` / `grouped_v1` over any
  declared `filterable` property, active-only CPV authority, truthful
  `domain_complete` / `stop_reason` / `source_domains_complete`) landed in
  `0.8.37` Slice 40B (`ADR #107`, `H2`/`seq-419`). An unconditional exhaustive
  Exact-mode top-`K` distinct-group guarantee remains explicitly excluded and
  unscheduled pending measured caller need.
- **Tier C CI cadence & runner policy (requested `2026-12-04`, undefined release):**
  introduce a 3-tier GitHub Actions execution cadence via GitHub Merge Queue
  (`merge_group`) plus optional high-core / self-hosted runner routing once
  Tier A and Tier B CI optimizations land in `0.8.34` Slice 56:
  - **PR fast gate (`pull_request`, `< 15m` wall-clock):** governance,
    `verify-fast`, sharded Linux `verify-rust`, `verify-python`, `verify-ts`,
    `security` (`ubuntu-22.04`), and Linux-x64 native build + wheel-size + smoke.
  - **Merge Queue / `main` / release candidate (`merge_group`, `push: main`,
    `workflow_dispatch`):** full 5-platform `native-artifact-runtime-validation`
    (macOS Intel/ARM64, Linux ARM64, Windows), `windows-wal-attribution`, and
    4× `--release` heavy slice suites.
  - **Nightly `schedule` (`cron`):** advisory `rust-workspace-race-report`,
    `AGENT_LONG=1` workspace runs, and multi-iteration low-core concurrency
    sweeps.
  - **Runner routing:** evaluate routing non-fork `main` / Merge Queue heavy
    builds onto the existing self-hosted `windchill3` Linux/Windows runner pool
    (or an 8–16 core GitHub larger runner solely for the `nextest archive`
    builder), keeping untrusted fork PRs strictly on GitHub-hosted runners.
- **Engineering workflow & release-loop automation follow-ups (proposed `2026-12-15`, unscheduled; reference: [repo hygiene & prompt collaboration journal](repo-hygiene-and-prompt-collaboration-journal.md)):**
  - **Align `scripts/agent-lint.sh` Ruff scope with `scripts/hooks/pre-commit`:**
    extend `agent-lint.sh`'s Python Ruff check beyond `src/python` to include
    `scripts/` and `dev/plans/workflows/` so local lint matches pre-commit.
  - **Path-scope `cargo clippy` in `scripts/hooks/pre-push`:** skip full
    14-crate `cargo clippy --workspace --all-targets` when a push range touches
    zero Rust/Cargo files (docs, plans, and shell/Python-only commits).
  - **Antigravity `run_workflow` slice execution pipeline
    (`dev/plans/workflows/slice-pipeline.py`):** encapsulate the repeatable
    `Design -> Independent Review -> TDD Worker -> Independent Diff Review -> Verifier`
    micro-loop in a Python workflow script returning only verified diffs and
    verdicts to the coordinator.
  - **Single-entrypoint post-tag live verification script
    (`scripts/release/verify-published.sh <ver>`):** wrap live crates.io /
    PyPI / npm metadata verification, clean-environment consumer smokes, GitHub
    Release asset verification, and Docs/Tegra Pages HTTP `200` checks into one
    prefix-matchable command.

## Parked work

Deliberately outside the release path unless an explicit architecture or
program-direction decision reopens it (see the full rationales, 3–4 sentence
summaries, and source references in
[`notes/parked-decisions-2026-12-17.md`](notes/parked-decisions-2026-12-17.md)):

- **mechanisms-only boundary (`1A`):** database-owned query decomposition,
  synthesis, consolidation judgment, contradiction/truth resolution, answer
  verification, or abstention;
- **browser-native WebAssembly + OPFS execution (`1H-1`, parked post-`1.0`):**
  pure browser-resident `wasm32` / OPFS runtime without a local native daemon;
- **Path B Partitioned IVF-Flat / ANN vector indexing (`1H-2`, parked post-`1.0`):**
  approximate or partitioned vector indexing beyond Path A's `~2–4M` `< 100 ms`
  exact SIMD envelope (`HG-8` cleared for `250k–1M`; Armada's `2026-12-17`
  census confirmed `10k–20k` active vectors today and `100k` qualification
  headroom under no-op-aware writes, active-only vectors, and workspace-scoped
  stores; [vector hold note](notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md));
- **production cross-platform `int8` ONNX Runtime distribution (`1H-3`, unparked / eval-only after `0.8.39` Slice `53`):**
  shipping native `libonnxruntime` + quantized `int8` models across 5 OS/arch
  targets remains eval-only; `0.8.39` Slice `53` landed `3a` gated
  `enabled = false` (`PART A: DEFERRED`), so `1H-3` is not formally parked;
- **engine-stored LLM KV caches & hidden-state infrastructure (`1H-4`, permanently outside pre-`1.0`):**
  research-only / inference-runtime owned (external caches key off canonical
  revision hashes and `0.8.37` Slice 50 `QueryVectorInput`);
- **multiple named semantic projections per record (`1C`, parked pre-`1.0`, review at `0.9.1`):**
  gated on proving net gain via derived child records + `0.8.37` `CollapseOptions`;
- **automatic engine-maintained semantic relationship graph (`1D`) & Cypher analytical graph queries (`1F`):**
  ephemeral `similar_to_record` is deferred past `0.8.40` instead of auto-edges,
  and FathomDB remains a bounded retrieval property graph;
- **engine-owned fixed-window overflow chunking beyond 512 tokens** (closed
  `2026-12-08`, `TC-2a9f89fa`: callers own structure-aware chunking;
  `_fathomdb_vector_spans` remains single-window `window_number = 0` for
  stored-head telemetry; engine-side long-document gain is delivered via opt-in
  bounded Best-Window CE in `0.8.37`);
- arbitrary dependency or liveness languages;
- mandatory frozen snapshots and unbounded browse/trace APIs;
- public projection-work schedulers or generalized repair planners without a
  concrete operational requirement;
- multi-field / per-kind-tokenizer FTS (`0.9.x+`); and
- exhaustive release matrices where representative regression cells suffice.

## Maintenance rule

When placement changes, update [`plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`](plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md)
or the owning decision record first, then update this roadmap in the same change.
Do not use this summary to bypass release-state, plan, board, review, or HITL
gates.

## Inspector product roadmap

Inspector owns its [engineering index](inspector/README.md),
[ROADMAP](inspector/ROADMAP.md), and
[0.3.0 release notes](../docs/inspector/releases/0.3.0.md). Inspector versioning
is independent of the FathomDB database release ladder.
