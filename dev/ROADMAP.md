---
status: ACTIVE
scope: post-0.8.37
updated: 2026-12-18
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
- **Latest published public release:** **`0.8.37`** (`v0.8.37`, `55d4ae660`,
  `2026-12-14`, Schema `41`, `seq-444`): `O8` actual raw CE logits/pool stats & `O1` opt-in
  bounded Best-Window CE (`ADR #106`, Slice 20), bounded Candle CPU study with
  unchanged production defaults (Slice 30), stateless exact UTF-8 evidence
  packaging `pack_evidence` / `map_ce_winner_to_evidence` (Slice 40A), `O4`
  group-aware bounded grouping `CollapseOptions` (`ADR #107`, Slice 40B), and
  compatible default-profile `QueryVectorInput` under `EmbedderChoice::None`
  (`ADR #67` Slice 50 amendment). Prior release **`0.8.36`** (`v0.8.36`,
  `2026-12-10`, Schema `41`) delivered Path A Rust vector storage & SIMD kernel
  (`fathomdb-vector-simd`), indexed `canonical_property_values` driving,
  Python/TS `FilterTerm::Property` parity, and physical-erasure admission fixes.
  See [0.8.37 plan](plans/0.8.37/plan.md),
  [state](plans/release-state-0.8.37.json), and
  [board](plans/runs/STATUS-0.8.37.md).
- **Immediate post-`0.8.37` alignment (`seq-445`, `2026-12-15`–`2026-12-17`):**
  1. **Early `chore/` benchmark-truth repair (`D-4`):** fix benchmark adapter
     metric calculations (`track3` conventional nDCG@10 & fractional Recall@10
     vs. binary Complete Support@10; `track1` NFCorpus `qrels` handling) and
     refresh Path A receipts before any new retrieval investments.
  2. **`0.8.38` strict concurrency & WAL lock (`D-2`):** execute
     [0.8.38 scope](plans/0.8.38/scope.md) with zero retrieval scope added.
  3. **Post-`0.8.38` external validation pilots (`D-5`):** run timeboxed
     **Coding-Agent Project Memory (`fathomdb-mcp` + `open_readonly`)** and
     **Hermes Memory Provider** pilots after `0.8.38` to gate `0.9.0` surface
     additions.
  4. **Pre-`0.8.39` experiments (`3a`, `3b`):** run the Candle CPU `4×`
     micro-batch + foreground-yield experiment (`3a`) and Jetson Orin Node 24/26
     compatibility smoke (`3b`) prior to `0.8.39`.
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
| **`0.8.38`** | **Active qualification (`dev/0.8.38`, Slices `10`–`59` landed; Slice `60` pre-publish hold)** | **Live multi-process operations, Stage 1 replication & bounded WAL checkpointing** (strictly locked to concurrency & WAL; zero retrieval scope): cross-process read-only coexistence (`Engine::open_readonly` / dual-lockfile `.lock` + `.rlock`, `ADR #108`) enabling live out-of-process CLI `doctor safe-export`, concurrent `fathomdb-mcp` reads (`SC-10`/`SC-11`), and `fathomdb-inspector` `0.8.38` live-writer/WAL parity, Stage 1 single-writer replication (`Engine::backup` snapshots and opt-in `WalReplicationMode::ExternalLitestream` under Option 2 `NO_CKPT_ON_CLOSE = 0`, `ADR #109`), coordinated post-`drain()` / bulk-ingest WAL checkpointing bounding `-wal` growth, and Slice `58` remediations (`seq-451`; [0.8.38 plan](plans/0.8.38/plan.md), [0.8.38 scope](plans/0.8.38/scope.md), [backup & reclamation decisions](notes/production-readiness/hot-backup-and-disk-reclamation-decisions.md)). Followed by timeboxed **`fathomdb-mcp` Coding-Agent** and **Hermes** validation pilots (`D-5`). |
| **`0.8.39`** | **Proposed** | **Low-latency observability, expanded property filtering, graph neighbor pagination, Node 24/26 LTS & pre-`0.9.0` SDK polish**: low-latency observability (`PR-14` / `Item 8`, hot-path latency-gated), Multi-device Need 1 (`read.catalog()`, `F3` `PropertyPredicate` `in` operator and bounded OR groups on `0.8.36` Path A attrs), **50-neighbor graph truncation truthfulness & pagination fix (`1F`)**, `PR-10` prebuilt CLI binaries + strict **`Node 24 LTS + Node 26 LTS`** window (gated on pre-`.39` Jetson Node test, `3b`), and **experiment-gated Candle CPU batch pacing** (if pre-`.39` `3a` experiment passes). CUDA `13.0` moved to January 2027 (`3c`, [0.8.39 scope](plans/0.8.39/scope.md)). |
| **`0.8.40` / `0.9.0`** | **Proposed / Planning** | **Public OSS readiness, package-local agent recipes & pilot-validated pre-`1.0` triage (`seq-445`)**: dedicated slot for rolled-forward Public OSS docs, MkDocs overhaul, CI-tested recipes, and MSRV evaluation (`1G`, [rolled-forward scope](plans/0.8.33/rolled-forward-public-oss-scope.md)) + package-local agent data docs ([agent storage proposal](notes/agent-storage-sdk/03-fathomdb-agent-storage-proposal.md)); **narrow on-demand `similar_to_record` candidate triage** gated on pilot/consumer pull (`1D`); **`1E` parent/chunk & scored-text research review** ([research brief](notes/parent-chunk-and-scored-text-research-2026-12-17.md)); **joint Armada use-case & evidence review** (`1F`, proposing rejection of Cypher/analytical graph expansion); and remaining [0.9.0 backlog](plans/0.9.0/backlog.md) (`PR-15`/`PR-16`/`PR-18`, `seq-404`). |
| **January 2027 GPU window** | **Planned research** | **CUDA `12.6` vs. `13.0`, Jetson Orin AGX wipe boundary & post-Quadro `windchill3` qualification (`3c`, `seq-445`)**: execute the 5-step usage, `site-packages` coexistence/ABI, Blackwell PTX, and decoupled JetPack 6 preservation research plan after `windchill3`'s January 2027 Quadro display-card upgrade ([CUDA/Jetson/host design note](design/cuda-13-jetson-and-host-transition.md)). |
| **Post-`0.9.0` / Post-`1.0`** | **Checkpoints & Parked** | **`0.9.1` review checkpoint:** re-evaluate multiple named semantic projections per record (`1C`, parked pre-`1.0`). **Post-`0.9.0` (`1.2.x` candidate):** explore progressive operating-tier resource budgets experimentally (`1B`). **Post-`1.0` / Post-`1.5` backlog & formally parked ([2026-12-17 parking register](notes/parked-decisions-2026-12-17.md)):** Multi-device Need 2 Stage 2 (`PR-21` + `PR-19`), Path B Partitioned IVF-Flat / ANN beyond `~2–4M` vectors (`1H-2`, post-`1.0`; `HG-8` cleared), Browser-native WASM/OPFS (`1H-1`, post-`1.0`), Production cross-platform `int8` ORT shipping (`1H-3`, post-`1.5` conditional on `3a` proving Candle's `4×` batching lever), and Engine-stored LLM KV caches / hidden-state infrastructure (`1H-4`, permanently outside pre-`1.0`). |

## Needs discussion before planning

These workstreams require dedicated research or architectural discussion before being committed into an executable release plan (see [Path to Production Checklist](notes/production-readiness/PATH-TO-PRODUCTION-CHECKLIST.md)):

- **Parent/chunk lifecycle & scored-text separation 3-question research spike (`1E`, `seq-445`):**
  - Execute the bounded `0.8.37` research spike in [parent-chunk-and-scored-text-research-2026-12-17.md](notes/parent-chunk-and-scored-text-research-2026-12-17.md): (1) test Schema 41 inline `properties` for `O9` scored-text vs. metadata separation, (2) evaluate `Engine::actuate`'s `1–128` op cap and atomic stale-child retirement for `O5`+`O7`, and (3) measure Pattern 3 vs. Pattern 5 storage/latency crossover against `0.8.37` `O1` Best-Window CE before proposing any `0.9.0` Option 2 gap-fill.
- **Armada empirical sizing, graph use-case collection & superseded-vector retention (`1F` / `1H-2`, `seq-445`, `seq-446`):**
  - **Measured Armada sizing (`2026-12-17` census):** Evidenced 5-repository workspace holds `~21k–30k` nodes (`16,142` broader tracked source/docs), `~50k–100k` relationships, and **`10,546–12,716` (`10k–20k` planning allowance) active 384-d vectors** (`15.45–29.30 MiB` raw `f32`); initial qualification target is **`100k` nodes + `1M` bodyless relationships + `100k` active vectors** (`146.48 MiB` raw `f32`), while `2M` active vectors requires `~30M–110M` LOC (`~60M` LOC at Armada's mix).
  - **Proposed Armada migration contract:** (1) **no-op-aware writes** via separate canonical-record and embedding fingerprints (reindexing an unchanged workspace produces `0` canonical revisions and `0` new vector rows), (2) **active-only vectors by default** (historical text/graph remain available via Git/canonical records without keeping embeddings for every superseded code revision), and (3) **one FathomDB store per configured workspace** (with repository filters inside the workspace store and one owning Armada service).
  - **FathomDB `0.9.0` qualification & engine candidates:**
    1. **High-churn superseded-vector benchmark & retention hygiene:** Benchmark Path A scan latency and disk footprint at `100k` active + `1M–2M` superseded vectors (`_fathomdb_vector_chunks` currently filters `live_count > 0` without a chunk-level `active_count` zone map, and `projection_rebuild.rs` retains historical vector shadows). Evaluate adding a chunk-level `active_count` zone map, an opt-in **active-only vector retention policy** (reclaiming/reusing old vector storage with bounded crash-recoverable cleanup and full `--rebuild-vectors`/recovery/`logical-export/v2` parity), and optional unchanged-body vector reuse when only canonical metadata changes.
    2. **`100k`-node / `1M`-edge / `100k`-active-vector qualification cell:** Qualify `canonical_edges` indexing, `0.8.39`'s 50-neighbor truncation truthfulness/pagination fix (`1F`), `graph.expand` work-unit ceilings, and `doctor data-plane-integrity` at `1M` bodyless relationships while proposing rejection of Cypher/analytical graph expansion and gathering Armada's non-Cypher access patterns.
- **January 2027 CUDA `12.6` vs. `13.0`, Jetson Orin AGX & `windchill3` Quadro transition (`3c`, `seq-445`):**
  - Deferred out of December `0.8.39` to **January 2027** to align with upgrading `windchill3`'s Maxwell Quadro K620 display card (`sm_50`). All hardware constraints (including the JetPack 6 -> JetPack 7.2 full-system-wipe barrier on Jetson Orin AGX and `x86_64`/Tegra CUDA-major decoupling), 4 candidate packaging options, and the 5-step January experiment plan are recorded in [cuda-13-jetson-and-host-transition.md](design/cuda-13-jetson-and-host-transition.md) (see also [ADR-0.8.28](adr/ADR-0.8.28-cuda-version-support-policy.md) and [0.8.37 CUDA review closure](plans/0.8.37/slice-70/cuda-review-closure.md)).
- **Low-latency observability, error ergonomics & SDK polish (Item 8 — slotted in `0.8.39`):**
  - Covered in [low-latency-observability.md](design/low-latency-observability.md) and [0.8.39 scope](plans/0.8.39/scope.md), strictly gated by matched before/after hot-path latency regression tests.

## Experimental review checkpoints

Promotion from any checkpoint requires requirements, acceptance criteria,
design, TDD, and verification:

- **Pre-`0.8.39` Candle CPU `4×` micro-batch + foreground-yield experiment (`3a` / `1H-3`, `seq-445`):**
  test token-budgeted micro-batches + foreground-query yielding on an
  `experiment/` branch against `10k / 300s` dense readiness, concurrent M02/M03
  foreground p95, peak RSS, and `L2 = 0` parity; promotes to `0.8.39` only if
  empirically superior and activates `1H-3` post-`1.5` parking of production
  `int8` ORT ([parked-decisions-2026-12-17.md](notes/parked-decisions-2026-12-17.md)).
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
- **production cross-platform `int8` ONNX Runtime distribution (`1H-3`, parked post-`1.5` conditional on `3a`):**
  shipping native `libonnxruntime` + quantized `int8` models across 5 OS/arch
  targets, gated first on the pre-`0.8.39` `3a` experiment proving pure-Rust
  Candle's `4×` batching lever;
- **engine-stored LLM KV caches & hidden-state infrastructure (`1H-4`, permanently outside pre-`1.0`):**
  research-only / inference-runtime owned (external caches key off canonical
  revision hashes and `0.8.37` Slice 50 `QueryVectorInput`);
- **multiple named semantic projections per record (`1C`, parked pre-`1.0`, review at `0.9.1`):**
  gated on proving net gain via derived child records + `0.8.37` `CollapseOptions`;
- **automatic engine-maintained semantic relationship graph (`1D`) & Cypher analytical graph queries (`1F`):**
  ephemeral `similar_to_record` is triaged for `0.8.40` instead of auto-edges,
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
