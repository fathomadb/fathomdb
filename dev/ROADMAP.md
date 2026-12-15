---
status: ACTIVE
scope: post-0.8.36
updated: 2026-12-15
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
- **Latest published public release:** **`0.8.36`** (`v0.8.36`, `2026-12-10`,
  Schema `41`): Phase 1 repo cleanup, engine test consolidation, `0.8.35`
  benchmark follow-ups, and security-audit hardening; Phase 2 **Path A Rust
  vector storage & SIMD kernel** (`fathomdb-vector-simd`, packed-`BLOB` SQLite
  tables replacing `sqlite-vec`/`vec0`), indexed `canonical_property_values`
  driving, Python/TS `FilterTerm::Property` parity, and physical-erasure
  admission fix. See [0.8.36 plan](plans/0.8.36/plan.md),
  [state](plans/release-state-0.8.36.json), and
  [board](plans/runs/STATUS-0.8.36.md).
- **Active release candidate (`0.8.37`, Schema `41` unchanged):** Retrieval
  precision, bounded grouping, exact evidence packaging, and provider-free
  precomputed queries: `O8` actual raw CE logits/pool stats & `O1` opt-in
  bounded Best-Window CE (`ADR #106`, Slice 20), bounded Candle CPU study with
  unchanged production defaults (Slice 30), stateless exact UTF-8 evidence
  packaging `pack_evidence` / `map_ce_winner_to_evidence` (Slice 40A), `O4`
  group-aware bounded grouping `CollapseOptions` (`ADR #107`, Slice 40B), and
  compatible default-profile `QueryVectorInput` under `EmbedderChoice::None`
  (`ADR #67` Slice 50 amendment, Slice 50). Explicitly **excluded** from
  `0.8.37`: loaded `EmbedderMode::QueryOnly` (`R2`/`seq-421`), exhaustive
  Exact grouping, production ORT/int8 shipping, and engine graph-ranking
  changes (Slice 60 checkpoints closed non-blocking: `60A` `INCONCLUSIVE`,
  `60B-1` packaging `PASS` / answer-quality `UNAVAILABLE`, `60B-2` primary
  `win_4` `INCONCLUSIVE` / diagnostic `win_2` `PASS`, `60C` `UNMET`, `60D`
  `UNAVAILABLE` / `NO_GO_FOR_0_8_37_PRODUCTION_INTEGRATION`). See
  [0.8.37 plan](plans/0.8.37/plan.md) and [0.8.37 scope](plans/0.8.37/scope.md).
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
| **Next public OSS release** | **Rolled forward** | Public OSS readiness, MkDocs overhaul, architecture guides, CI-tested recipes, and MSRV evaluation ([rolled-forward scope](plans/0.8.33/rolled-forward-public-oss-scope.md)). |
| **`0.8.35`** | **Published (`v0.8.35`)** | Publishable scale/latency benchmarking (`docs/benchmarks/index.md`), runner upgrades, competitive evaluations on frozen `0.8.34` Schema `40` surface, and 6 pre-1.0 verification hardening harnesses ([plan](plans/0.8.35/plan.md), [status](plans/runs/STATUS-0.8.35.md)). |
| **`0.8.36`** | **Published (`v0.8.36`)** | Two-phase release (`2026-12-10`, Schema `40 -> 41`): **Phase 1** repo cleanup, residual `fathomdb-engine/tests/` standalone-to-grouped consolidation, targeted `0.8.35` benchmark & security-audit fixes; **Phase 2** **Path A Rust vector storage & SIMD kernel** replacing `sqlite-vec`/`vec0` with normal SQLite packed-`BLOB` tables + published `fathomdb-vector-simd` (`Bin1F32` default + optional `Bin1Sq8F32`), indexed `canonical_property_values` driving on `read.canonical_page`/`read.list`, Python/TS `FilterTerm::Property` parity, and physical-erasure admission fix ([plan](plans/0.8.36/plan.md), [status](plans/runs/STATUS-0.8.36.md)). |
| **`0.8.37`** | **Pre-Publish Ready (`main` CI green; publish held)** | **Retrieval precision, bounded grouping, exact evidence packaging & provider-free queries** (Schema `41` unchanged): `O8` actual raw CE logits/pool stats & `O1` opt-in bounded Best-Window CE (`ADR #106`, Slice 20); bounded Candle CPU study with unchanged defaults (Slice 30); stateless exact UTF-8 evidence packaging `pack_evidence` / `map_ce_winner_to_evidence` (Slice 40A); `O4` group-aware bounded grouping `CollapseOptions` (`ADR #107`, Slice 40B); compatible provider-free `QueryVectorInput` under `EmbedderChoice::None` (`ADR #67` Slice 50 amendment, Slice 50); and Slice 60 non-blocking empirical dispositions (`60A` `INCONCLUSIVE`, `60B-1` packaging `PASS` / quality `UNAVAILABLE`, `60B-2` `win_4` `INCONCLUSIVE` / `win_2` `PASS`, `60C` `UNMET`, `60D` `UNAVAILABLE`). Loaded `QueryOnly` (`R2`/`seq-421`), Exact grouping, and production ORT are excluded ([0.8.37 plan](plans/0.8.37/plan.md), [status](plans/runs/STATUS-0.8.37.md)). |
| **`0.8.38`** | **Proposed** | **Live multi-process operations, Stage 1 replication & bounded WAL checkpointing** (built directly on `0.8.36` Path A without `vec0`): cross-process read-only coexistence (`Engine::open_readonly` / shared reader lock) enabling live out-of-process CLI `doctor safe-export` and concurrent `fathomdb-mcp` reads, Stage 1 single-writer replication (`Engine::backup` snapshots and opt-in Litestream-compatible WAL/checkpoint mode), and coordinated post-`drain()` WAL checkpointing bounding `-wal` growth ([0.8.38 scope](plans/0.8.38/scope.md), [backup & reclamation decisions](notes/production-readiness/hot-backup-and-disk-reclamation-decisions.md)). |
| **`0.8.39` / `0.9.0`** | **Proposed / Planning** | **Low-latency observability, expanded property filtering, CUDA `13.0` decisions & pre-`0.9.0` SDK polish**: low-latency observability (`PR-14` / `Item 8`, hot-path latency-gated), Multi-device Need 1 (`read.catalog()`, expanded structured `properties` filtering including `PropertyPredicate` `in` operator and bounded OR groups on `0.8.36` Path A attrs), **CUDA `13.0` dual-artifact decisions & lane scoping** (`ADR-0.8.28`, owner-deferred from `0.8.37` per `seq-441` — see *Needs discussion* below), plus `PR-15`/`PR-16`/Vercel UI SDK research ([0.8.39 scope](plans/0.8.39/scope.md), [0.9.0 backlog](plans/0.9.0/backlog.md), `seq-404`, `seq-441`). |
| **Post-1.0, pre-2.1** | **Backlog** | **Path B** beyond Path A's `~2–4M` single-partition envelope: **IVF-Flat over SQLite `BLOB`s (Partitioned Path A)** reusing the packed-`BLOB` + Rust SIMD kernel; plus **Multi-device Need 2 Stage 2** (`PR-21` + `PR-19`: transport-agnostic logical delta sync over `DurableAuthority` tables, `replica_id` + HLC, replica-local derived vector/FTS indexes). |

## Needs discussion before planning

These production-readiness workstreams are explicitly on the roadmap but require dedicated architectural discussion and scoping before being assigned to a release plan (see [Path to Production Checklist](notes/production-readiness/PATH-TO-PRODUCTION-CHECKLIST.md)):

- **Vector scale testing, chunked embedding & vector index strategy (Items 5, 6, 7):**
  - **E1 + Item 5 + HDF5 baseline (`experiment/rust_vec`):** Measured `vec0` vs. packed-BLOB Rust AVX2 SIMD at `10k`–`2M` (384-d): `vec0` hits `~387k` rows at `< 100 ms` p50 (`503.6 ms` @ 2M), whereas packed-BLOB Rust SIMD achieves a `~10×` speedup (`25.4 ms` @ 1M, `50.1 ms` @ 2M; `< 100 ms` p50 crossover `~4.0M` rows). Real-embedding HDF5 checks verified `cosine_distance(1-cos)` parity (`max_abs_err <= 1.6e-7`), `0.9898–0.9996` Recall@10 on `yahoo-minilm-384-normalized` (`677k × 384-d`), `0.9064–0.9438` Recall@10 on `nytimes-256-angular` (`290k × 256-d`), and `0.0000` recall loss under `bin1_sq8_f32`.
  - **Owner direction (2026-12-05, updated 2026-12-07):** Prefer **Path A** (FathomDB-owned Rust SIMD exact scan over normal SQLite `BLOB` tables, bypassing `vec0`, moved into **`0.8.36` Phase 2** after Phase 1 repo cleanup/test consolidation) with an optional accuracy upgrade (`1-bit -> int8 (SQ8) -> f32` via sibling `_fathomdb_vector_chunk_sq8`, or `RaBitQ` instead of plain sign-bit); then, as needed beyond `~2–4M`, **IVF-Flat over SQLite `BLOB`s (Partitioned Path A)** reusing the same kernel.
  - **Long-document `T1` closure (`2026-12-08`):** Fixed-window overflow
    chunking in FathomDB is **closed** (`TC-2a9f89fa` closed). Discriminating
    long-document evaluation proved caller-owned structure-aware chunking
    outperforms fixed windows (`p = 0.006`), while opt-in bounded Best-Window
    CE recovers retrieval and abstention gains at `1×` vector storage.
    `_fathomdb_vector_spans` remains single-window (`window_number = 0`) for
    stored-head coverage telemetry, and opt-in Best-Window CE + winning byte
    span landed in `0.8.37` Slice 20.
  - Reference: [vector-scaling-chunking-and-index-hold-note.md](notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md).
- **Low-latency observability, error ergonomics & SDK polish (Item 8 — dedicated release candidate):**
  - Target a dedicated focused release (candidate `0.8.39` or `0.9.0` pre-`1.0` polish) covering opt-in `QueryTrace` stage `timings_ms` + `GraphFrontierStats`, zero-overhead-when-disabled `Relaxed` atomics / fixed-bucket histograms / `tracing` spans, `errors_by_code` parity in Python/TS, `Error::is_retryable()`, structured `WriteValidationError` diagnostics, WAL/freelist/model/GPU gauges, and SDK lifecycle ergonomics (`py.typed`, Python `Engine` context manager, TypeScript `Symbol.asyncDispose`), strictly gated by matched before/after latency regression tests.
  - Reference: [low-latency-observability.md](design/low-latency-observability.md).
- **CUDA `13.0` dual-artifact decisions, Jetson JetPack 7.2 & Quadro strategy (slotted for `0.8.39` per owner `seq-441`):**
  - **Key starting facts (not blockers):** `windchill3` already runs driver **R580 (`580.196.07`, security EOL Oct 2028)**, which preserves the Quadro K620 (`sm_50`) display *and* natively executes CUDA `13.0` (`cuDriverGetVersion=13000`) on the RTX 3090s (only CUDA `13.1+` / R590+ drops Maxwell; pre-Turing GPUs are already refused at probe time via `CUDA_COMPUTE_CAP=75`). Both custom forks (`cudarc-fathomdb 0.21.0`, `candle-*-fathomdb 0.13.0`) already support and passed CUDA `13.0` qualification (`CUDARC_CUDA_VERSION=13000`), while remaining required for `ADR-0.8.25` static `cudart_static`, Tegra private pools, strict major `dlopen`, and `PrimaryContextLifetime`.
  - **Toolkit floor direction:** Skip a CUDA `12.8`/`12.9` bridge (still requires `libcublas.so.12`, raises driver floor `560 -> 570`, breaks JetPack 6 `12.6` parity). Retain **`12.6`** as the 12.x floor and target **`13.0`** directly (R580 floor + forward-compat on R590–R615 and JetPack 7.2 CUDA 13.2.x).
  - **Decisions to settle in `0.8.39` Slice 0:** (1) dual `12.6` + `13.0` distribution UX for the `libcublas.so.12 -> .13` split (separate `+cu130` PEP 503 index / `fathomdb-cu13` / `fathomdb-linux-x64-gnu-cu13` vs. dual-extension lazy router within PyPI 100 MiB wheel limits, plus threshold for making `13.0` default); (2) major-13 wiring in `cuda_libraries.rs` (`CUDA_12_WHEEL_REMEDY` & diagnostic fallback), `Dockerfile.cuda-manylinux` `13.0` variant + isolated N-API build, and `cuda-artifact-contract.sh`/`release.yml`; (3) completing `0.8.37`'s `UNMEASURED` usage checks (ClickPy, `pypistats.org`, PyPI `torch` `requires_dist`, Ollama JetPack share) and Blackwell (`sm_120`) PTX smoke; (4) qualifying JetPack 7.2 / L4T `R39.2.2` Orin (`TC-b267d940`) on a separate/cloud Orin before re-flashing the pinned JetPack 6 release Orin (`10.83.10.13`); and (5) long-term `windchill3` K620 plan before Oct 2028 (GCP lab for R590+/13.1+ vs. low-profile Turing+ display swap).
  - References: [ADR-0.8.28](adr/ADR-0.8.28-cuda-version-support-policy.md), [0.8.39 scope](plans/0.8.39/scope.md), [0.8.37 CUDA review closure](plans/0.8.37/slice-70/cuda-review-closure.md).

## Experimental review checkpoints

Promotion from any checkpoint requires requirements, acceptance criteria,
design, TDD, and verification:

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
  support, `graph.neighbors` label filtering and pagination beyond its 50-result
  cap, and raising `engine.actuate`'s `1–128` operation cap / bulk-derive API
  (requires `_fathomdb_actuation_receipts` `CHECK` constraint migration + DPI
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
program-direction decision reopens it:

- database-owned query decomposition, synthesis, consolidation judgment,
  answer verification, or abstention;
- engine-owned fixed-window overflow chunking beyond 512 tokens (closed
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
