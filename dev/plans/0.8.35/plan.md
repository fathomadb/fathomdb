---
title: FathomDB 0.8.35 release plan
status: ACTIVE
target_release: 0.8.35
date: 2026-12-05
---

# FathomDB 0.8.35 release plan

> **Status: ACTIVE (Phase A Prework `Slices 0–9`) — `v0.8.34` is published
> (`7cd49bdbf`, `2026-12-04`) and Slice 0 HITL rulings are recorded.**
> Single source of truth for live state: [release-state-0.8.35.json](../release-state-0.8.35.json)
> and [STATUS-0.8.35.md](../runs/STATUS-0.8.35.md). Publication requires
> separate explicit HITL authorization.

<!-- BEGIN GENERATED release-state:0.8.35:plan-immediate-next -->
**IMMEDIATE NEXT: Slice 20** (`COMPETITIVE-ADAPTERS`) — Competitive adapter build and $0 dry-run validation (SQLite+FTS5/sqlite-vec, LanceDB, Mem0, Graphiti/Zep, Kuzu, SurrealDB, HippoRAG-2)

**Remaining ladder:** 20 → 25 → 30 → 40 → 45 → 50.<!-- END GENERATED release-state:0.8.35:plan-immediate-next -->

## Goal

Upgrade FathomDB's configurable, repeatable benchmarking suite
(`experiments/sdk_benchmark.py` and `experiments/competitive_runner.py`), run
four rigorous competitive and cross-platform benchmark tracks on the single
pinned `0.8.35` release candidate, and publish reproducible latency, scale,
retrieval-quality, and evidence-sufficiency benchmarks in `docs/benchmarks/`.

## Quality roadmap and standing tripwire check

- **Quality testing roadmap**
  ([fathomdb-quality-testing-roadmap.md](../../notes/fathomdb-quality-testing-roadmap.md)):
  - **Applies in `0.8.35`**: uses real benchmark corpora as workload stress
    tests, enforces exact operation/citation oracles alongside latency
    (preventing fast-but-wrong regressions), qualifies the declared scale and
    platform envelope honestly, and retains reproducible receipts and
    confidence intervals.
  - **Deferred**: new ANN/backend qualification (post-1.0 / 2.x).
- **Standing tripwires**
  ([vector-scaling-chunking-and-index-hold-note.md](../../notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md)):
  Track 1 and Track 2 answer-level evaluations will directly observe whether
  tripwire `T1` (answer-level loss traced to evidence past the 512-wordpiece
  cut) fires; if it fires, record the finding and schedule a separate
  re-evaluation without altering `0.8.35` mid-campaign.
- **CUDA version review**
  ([cuda-version-support-review.md](../../design/cuda-version-support-review.md),
  [ADR-0.8.28](../../adr/ADR-0.8.28-cuda-version-support-policy.md)):
  Supported CUDA/Tegra targets remain unchanged from `0.8.34` (Linux `x86_64`
  CUDA 12.6 on RTX 3090 + Jetson Orin `aarch64` Tegra L4T R36). No CUDA SDK
  floor bump is proposed in `0.8.35`; Track 4 (`R35-06`) and Slice 45 (`R35-08`)
  directly validate both targets.

## Requirements and acceptance signals

| ID | Requirement | Falsifiable acceptance signal |
| --- | --- | --- |
| R35-01 | Upgraded configurable, repeatable benchmark runner (`sdk.experiment.v2` / `competitive.experiment.v3`) | Same declarative manifest executed twice into distinct output roots produces identical treatment hashes, verified package/dataset SHA-256 attestations, and valid receipts; deterministic CI smoke passes on Linux/macOS/Windows. |
| R35-02 | Full SDK (Rust, Python, TS) + read/write MCP driver coverage and expanded metric families | Rust, Python, and TS SDK drivers execute the full 60-op governed surface (open, strict/bulk write & actuate, FTS/vector/hybrid/filtered search, property-predicated & fused-hit & historical `graph.expand`, frozen evidence `resolve_evidence_many`, erasure, and scoped reads/writes); the 4th read+write `fathomdb-mcp` driver executes all 9 governed MCP tools (`actuate`, `put_latest_state`, and 7 read tools) while marking non-MCP ops (`erase_source`, `purge`, `backup`, `compact`, bulk non-strict writes per `AC32-MCP-SAFETY-09`) explicitly unsupported; new citation, abstention, historical-path, RSS, and cost metrics populate cleanly. |
| R35-03 | Track 1 complete: Evidence Sufficiency & Embedded Retrieval vs. SQLite+FTS5 (+`sqlite-vec`), LanceDB | Paired, held-out Design-Controls suite (exact-ID, paraphrase, conflicting-revision, missing-evidence abstention, graph-hop) + NFCorpus/BEIR + 10k/50k/100k scale complete with 95% CIs; SQLite+FTS5 baseline receives identical revision IDs and source offsets. |
| R35-04 | Track 2 complete: Agent Memory vs. Mem0 (OSS), Graphiti/Zep, and naive RAG | LoCoMo and LongMemEval runs complete on pinned `0.8.35` under one shared reader/judge protocol (Gemini Hydrogen, \$50 total priced LLM cap) with checkpointed resume and recorded per-class recall, answer accuracy, temporal accuracy, latency, and cost per verified answer. |
| R35-05 | Track 3 complete: Property Graph & Multi-Hop vs. Kùzu, SurrealDB, and HippoRAG-2 | 1–3 hop property-predicated + historical `as_of` graph benchmarks and MuSiQue multi-hop reachability complete with verified exactness oracles and latency/memory profiles. |
| R35-06 | Track 4 complete: Cross-SDK, MCP & Hardware Matrix | Rust/Python/TS/MCP and CPU (x64/ARM64) / CUDA (RTX 3090) / Jetson Orin matrix completes on pinned `0.8.35` artifacts; TC5 exact-f32 fidelity is reported distinctly from IR relevance. |
| R35-07 | Publishable `docs/benchmarks/` report, reproduction manifests, and repo artifact hygiene | `docs/benchmarks/` passes `mkdocs build --strict`, `./scripts/agent-lint-md.sh`, `./scripts/agent-lint-docs.sh`, and `scripts/check-dev-hygiene.sh` (zero raw benchmark dumps committed under `dev/plans/`); every published number traces to a receipt, hardware spec, 95% CI, reproduction command (with explicit corpus-availability disclosure for non-committed held-out Design-Controls inputs), and scope-limits statement. |
| R35-08 | Pre-1.0 verification hardening (6 `0.8.34` adequacy items) | All 6 approved verification harnesses pass against the frozen `0.8.35` surface: (1) `CandleBgeEmbedder` + CUDA/Tegra concurrent `backup()`/`compact()`, (2) loopback/`tmpfs` `ENOSPC` fault injection (`migrate`/`backup`/`export`/`import`), (3) `SIGKILL` mid-`fathomdb import` recovery, (4) non-`hard_link` (`FAT32`/FUSE) fallback runtime test, (5) `cargo-fuzz` targets for `logical-export/v2` and `DataPlaneIntegrityCursorV1`, and (6) long-running stateful client-app lifecycle soak. |

## Slice ladder

| Slice | Title | Requirements | Depends on | Parallel / conflict notes |
| --- | --- | --- | --- | --- |
| 0–9 | Phase A prework audits, `TRACK-RUNNER-STATUS.md` reconciliation plan, Slice 9 triage, and Slice 10 plan | All | `v0.8.34` published + Slice 0 HITL rulings | Read-only audits (`prework/slice-0.md`..`slice-7.md`), `slice-9-triage.md`, and `slice-10/plan.md`. |
| 10 | Prework prep & benchmark runner upgrade (`sdk.experiment.v2`, `competitive.experiment.v3`, 4 drivers, cross-platform RSS, CIs, legacy track reconciliation) | R35-01, R35-02 | Prework `0–9` | Reconciles `TRACK-RUNNER-STATUS.md`, upgrades `experiments/sdk_benchmark.py`, `experiments/competitive_runner.py`, `experiments/sdk_drivers/`, adds read+write MCP driver, and wires lean CI smoke tests. |
| 20 | Competitive adapter build and `$0` dry-run validation (SQLite+FTS5/`sqlite-vec`, LanceDB, Mem0, Graphiti/Zep, Kùzu, SurrealDB, HippoRAG-2) | R35-03, R35-04, R35-05 | 10 | Builds/updates `experiments/adapters/` and `experiments/comp_drivers/` with `$0` cheap-validate + checkpoint/resume verification before priced runs. |
| 25 | Mutating & opaque-token SDK benchmark protocol (`sdk.fixture.v2`, `sdk.driver.v2`, `BT-R13` per-op isolation, `FrozenReadContextV1` tokens) | R35-02 | 10 | Extends `sdk_benchmark.py` and the 4 drivers for mutating (`open`/`write*`/`actuate`/`erase_source`/`purge`) and frozen-evidence ops before Track 4. |
| 30 | Track 1 & Track 4 execution (Evidence Sufficiency, Embedded Retrieval, Cross-SDK/MCP/Hardware Matrix) | R35-03, R35-06 | 20, 25 | Uses RTX 3090 GPUs when available for embedding/eval; runs on verified installed `0.8.34` published or staged release-mode `0.8.35` candidate packages (never accidental dev builds). |
| 40 | Track 2 & Track 3 execution (Agent Memory + Property Graph / Multi-Hop) | R35-04, R35-05 | 20 | Can run parallel to 30 on separate compute/budget envelopes with resumable checkpoints (`<= $50` total LLM budget, Gemini Hydrogen). |
| 45 | Pre-1.0 verification hardening (6 `0.8.34` adequacy items) | R35-08 | 10 | Exercises real GPU-concurrent backup/compact, `ENOSPC`, `SIGKILL`, non-`hard_link` fallback, `cargo-fuzz`, and stateful lifecycle soak without altering the frozen feature surface. |
| 50 | Independent result audit, `docs/benchmarks/` authoring, and publication | R35-07 | 30, 40, 45 | Audits receipts, CIs, and claims against `dev/performance-benchmarking/PROGRAM.md` and `competitive-testing-requirements.md`; generates charts/tables; publishes `docs/benchmarks/` and `0.8.35` release. |

## Approved HITL rulings (2026-12-05)

1. **Competitor final shortlist (`HITL-01`):** **LanceDB** in Track 1 (alongside SQLite+FTS5 and SQLite+FTS5+`sqlite-vec`); **both Graphiti/Zep and HippoRAG-2** required in Tracks 2/3.
2. **Priced LLM judge/reader budget (`HITL-02`):** **$50** total dollar cap approved; **Gemini Hydrogen** pinned as reader/judge model for Track 1 and Track 2.
3. **Held-out Design-Controls corpus source (`HITL-03`):** Track 1 Design-Controls / Evidence Sufficiency corpus will **initially not** be an authored open-license benchmark committed with FathomDB for verbatim external reproduction (disclose corpus availability in `docs/benchmarks/`).
4. **Pre-1.0 verification hardening (`HITL-04`):** Keep and add all **6 verification items** below into `0.8.35` (Slice 45 / `R35-08`).

## Approved Pre-1.0 Verification Scope (`R35-08`, Slice 45)

1. **Real `CandleBgeEmbedder` + CUDA/Tegra concurrent `Engine::backup()` / `Engine::compact()` test:**
   Exercise hot backup and bounded incremental compaction while real GPU-backed
   embedding workloads are actively draining on RTX 3090 / Jetson Orin hosts.
2. **Real loopback/tmpfs `ENOSPC` fault injection during `migrate`, `backup`, `export`, and `import` (`PR-09`):**
   Run each day-2 operation against a size-capped loopback or `tmpfs` mount so
   real kernel `ENOSPC` errors prove atomic fail-closed cleanup and zero source
   corruption.
3. **`SIGKILL` mid-`fathomdb import` recovery test:**
   Terminate an active `fathomdb import` process mid-stream with `SIGKILL` and
   verify that no partial destination database is promoted and retries succeed
   cleanly.
4. **Non-`hard_link` filesystem (`FAT32`/FUSE) fallback runtime test for `promote_file_no_clobber`:**
   Exercise the atomic file-promotion fallback path on a filesystem mount that
   returns `EPERM`/`EOPNOTSUPP` for `hard_link`.
5. **`cargo-fuzz` targets for `logical-export/v2` NDJSON/tar parsers and `DataPlaneIntegrityCursorV1` decoder (`PR-13`):**
   Add bounded fuzz harnesses over untrusted export archives and integrity
   cursor payloads to catch panics, OOMs, and malformed-input edge cases.
6. **Long-running stateful client-app lifecycle soak harness:**
   Multi-session end-to-end soak exercising migrate -> embed -> backup ->
   compact -> MCP -> export/import -> Inspector across repeated restarts and
   sustained write/read traffic.
