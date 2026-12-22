---
title: FathomDB 0.8.39 release scope — low-latency observability, expanded property filtering, graph neighbor pagination, Node 24/26 LTS & pre-0.9.0 SDK polish
status: PROPOSED
target_release: 0.8.39
date: 2026-12-22
---

# FathomDB `0.8.39` Release Scope

## Theme

Dedicated hot-path latency-gated observability, error ergonomics, and SDK
polish (`PR-14` / `Item 8`), expanded structured property filtering (`F3` +
Multi-device Need 1 `read.catalog()`), 50-neighbor graph truncation
truthfulness and pagination (`1F`), Node 24 + 26 LTS & prebuilt CLI delivery
(`PR-10`, gated on pre-`0.8.39` Jetson Node test), experiment-gated Candle
CPU projection batch pacing (`3a`), `0.8.38`-retrospective Slice 10
security & CI/preflight hardening (`seq-454`), and full closure of the **8
remaining cross-release remediation & follow-up items** (`EXT-P1-03`,
`EXT-P2-03`, `EXT-P2-02`, `EXT-P2-06`, `EXT-P1-02`, `FOLLOWUP-01`–`03`).

> **CUDA `13.0` Rescheduled (`2026-12-15`, `seq-445` `3c`):** Active CUDA `13.0`
> dual-artifact and Jetson/host transition decisions are deferred out of
> December `0.8.39` to **January 2027** to align with the scheduled upgrade of
> `windchill3`'s Maxwell Quadro K620 display card and the 5-step research plan
> in [`cuda-13-jetson-and-host-transition.md`](../../design/cuda-13-jetson-and-host-transition.md).

## Slice 10 Baseline, Security & CI/Workflow Hardening (`0.8.38` Retrospective)

Land all five mechanical hygiene/CI fixes in **Slice 10** before starting
feature Slices `20+` so security advisories and test-harness gaps never
resurface after final qualification:

1. **Resolve the 7 deferred `0.8.38` Rust advisories (`seq-454`) & harden
   `security-audit.yml`:**
   - Bump `url >= 2.5.9` (`RUSTSEC-2026-0592`) and `serde_json`
     (`RUSTSEC-2026-0649`/`0650`/`0659`) across root `Cargo.lock` and
     `experiments/sdk_drivers/rust/Cargo.lock` (the two lockfiles carrying
     those crates; `dev/tools/module-boundary-gate/Cargo.lock` stays covered
     under `cargo audit` without unnecessary churn).
   - Record and execute the owner ruling on `rmcp = "=3.5.1"` (upgrade to
     `>= 3.9.0` with full MCP regression verification vs. documented
     uncompiled-feature ignores for `RUSTSEC-2026-0457`/`0461`/`0462` in
     `deny.toml` and `.cargo/audit.toml` backed by a feature-guard check).
   - Add `if: always()` to `Run cargo audit` in
     `.github/workflows/security-audit.yml` so a `cargo deny` failure never
     suppresses `cargo audit` output; extend
     `scripts/tests/test_security_audit_workflow.sh`.
2. **Fix `ci.yml` `--failed` rerun artifact naming:**
   - Remove `-${{ github.run_attempt }}` from **both** upload (`ci.yml:479`,
     adding `overwrite: true` so full reruns of `verify-rust-build` do not
     collide) and download (`ci.yml:548`) of `workspace-tests-${{ github.run_id }}`
     (mirroring `native-artifact-receipt-*` naming without `run_attempt`) so
     `gh run rerun --failed` on a single Rust shard reuses attempt 1's
     compiled archive; lock with a contract assertion in
     `scripts/tests/test_ci_rust_workspace_gate.sh`.
3. **Wire fast local pre-CI parity (`check-test-target-coverage` + `nextest`):**
   - Also run `scripts/check-test-target-coverage.py` inside
     `scripts/agent-lint.sh` for ~1 s lint-only feedback on grouped-suite
     `configure_runtime` violations while keeping the existing `fast`-tier
     entry in `scripts/agent-test.sh` intact (`scripts/tests/test_test_targets.py`).
   - Exercise `cargo nextest run` locally on modified Rust tests (using
     `scripts/test-rust-workspace.sh --nextest`), audit canonically skipped
     local suites (e.g., FUSE sidecar tests) when storage/lock contracts
     change, and run OS-sensitive tests on the local Windows VM (`virsh`)
     before dispatching hosted 5-platform `ci.yml`.
4. **Align `AGENT_LONG=1 ./scripts/check.sh` `perf_gates` profile:**
   - Stop running release-budget wall-clock latency tests (`perf_gates`) under
     unoptimized debug codegen in `scripts/check.sh`; execute non-`perf_gates`
     workspace tests serially and run `perf_gates` with
     `cargo test --release --locked -p fathomdb-engine --features test-hooks --test perf_gates -- --test-threads=1`
     so `AGENT_LONG=1 ./scripts/check.sh` is a self-contained exit-`0` gate
     (keeping `scripts/agent-test.sh` heavy-tier coverage consistent); update
     `scripts/tests/test_ci_rust_workspace_gate.sh` (and
     `scripts/tests/test_rust_workspace_gate.sh` if `--serial` options change).
5. **Add dual-partition disk & `/tmp` hygiene checks to `scripts/preflight.sh`:**
   - Check **both** `$WT_PARENT` (existing `--min-disk-gb`) and root `/` +
     `/tmp` (warn `< 25 GB`, hard-fail `< 15 GB`, configurable via
     `--min-root-disk-gb`, deduplicating cleanly when both resolve to the same
     mount), and warn when `/tmp` holds `> 100` stale `fathomdb-*` directories
     older than 24 h; add unit test coverage under `scripts/tests/`.

## Pre-`0.8.39` Experiments & Prerequisites (`seq-445`)

1. **Candle CPU Micro-Batch + Foreground-Yield Experiment (`3a` / `1H-3`):**
   - Run on an `experiment/` branch prior to locking `0.8.39` implementation to
     test whether pure-Rust Candle's `4×` batching lever (`0.8.37` Slice 30
     `C3`: `30.0 -> 120.8 items/s`, `L2 = 0`) clears `10k / 300s` dense
     readiness under token-budgeted micro-batches and foreground-query yielding
     without regressing interactive p95 or `10k` peak RSS.
   - Include in `0.8.39` **only if empirically better**; proving this lever also
     activates the `1H-3` formal post-`1.5` parking of production `int8` ONNX
     Runtime shipping ([`parked-decisions-2026-12-17.md`](../../notes/parked-decisions-2026-12-17.md)).
2. **Jetson Orin Node 24 & Node 26 Compatibility Smoke (`3b`):**
   - Verify clean standalone `linux-arm64` execution and Tegra `.node` addon
     smoke under Node 24 LTS and Node 26 LTS on Jetson Orin before changing
     `engines.node`.

## Proposed Scope

1. **Low-latency observability, error ergonomics & SDK polish (`PR-14` / `Item 8`):**
   - Opt-in `QueryTrace` stage `timings_ms` + `GraphFrontierStats`,
     zero-overhead-when-disabled `Relaxed` atomics / fixed-bucket histograms /
     `tracing` spans, `errors_by_code` parity in Python/TS,
     `Error::is_retryable()`, structured `WriteValidationError` diagnostics,
     WAL/freelist/model/GPU gauges, and SDK lifecycle ergonomics (`py.typed`,
     Python `Engine` context manager, TypeScript `Symbol.asyncDispose`),
     strictly gated by matched before/after hot-path latency regression tests
     per [low-latency-observability.md](../../design/low-latency-observability.md).
2. **Multi-device Need 1 & expanded structured property filtering (`F3`):**
   - Governed `read.catalog()` (deferred from `0.8.38` per `seq-447`) and
     expanded structured `properties` filtering on canonical kind schemas
     building directly on `0.8.36` Path A dynamic `_fathomdb_vector_chunk_attrs`.
   - **Priority 1 (`F3` — `PropertyPredicate` `in` operator & bounded OR groups):**
     Extend the closed property-predicate grammar (via ADR amending implicit-AND
     filter rules, `FrozenReadContextV1` wire codec update, Path A packed-attr
     pushdown/preselection, SQL compilation across `search`/`read.canonical_page`/
     `read.list`/`graph.expand`, and Rust/Python/TypeScript/MCP parity) so
     multi-value membership (`in`) and bounded disjunctive date/metadata windows
     execute in a single pass instead of multi-pass client merges.
3. **Graph 50-neighbor truncation truthfulness & pagination (`1F`):**
   - Fix silent truncation where `> 50` direct neighbors return `50` targets
     with `complete = true` and no continuation cursor; provide truthful
     completion signaling and bounded pagination while keeping Cypher and
     unrestricted analytical graph queries excluded ([`parked-decisions-2026-12-17.md`](../../notes/parked-decisions-2026-12-17.md) `1F`).
4. **Node `24 LTS + 26 LTS` 2-version window & prebuilt `fathomdb-cli` binaries (`PR-10`, `3b`):**
   - Conditioned on the pre-`0.8.39` Jetson Node test passing, enforce the
     owner's 2-Node-version cap by supporting strictly **`Node 24 LTS + Node 26 LTS`**
     (retiring EOL odd-numbered Node 25 and excluding Node 22) over the shared
     `napi8` ABI, and attach prebuilt 5-target `fathomdb` CLI binaries with
     SHA-256 checksums to GitHub Releases.
5. **Conditional: Foreground-aware Candle CPU projection batch pacing (`3a`):**
   - Included if and only if the pre-`0.8.39` `3a` experiment passes all four
     Go/No-Go gates (`10k / 300s` dense readiness, mixed foreground p95, peak
     RSS, and exact `L2 = 0` / zero sign flips).
6. **Remaining `0.8.35`–`0.8.38` Review Remediation & Benchmark Integrity Closure (8 items):**
   - Full specification, counterexamples, primary inspection locations,
     regression matrices, acceptance criteria, and required closeout table live
     in [`remediation-backlog-0.8.35-0.8.38.md`](remediation-backlog-0.8.35-0.8.38.md)
     (inspection baseline: `a06954e4e` → `ecea52b20` → `0822b1986`).
   - **Recommended execution order:**
     1. **`EXT-P2-03`** (`P2`, reassess escalation) — Batch packed-vector
        deletion active-mask population validation before chunk deletion
        (`packed_vector/mod.rs`, `vector_storage.rs`).
     2. **`EXT-P1-03`** (`P1`) — Shared cumulative paid-benchmark budget
        authority & conservative prompt-token upper bounds across
        `experiments/adapters/{_common,graphiti_track2,mem0_track2,hipporag2_track3}.py`.
     3. **`EXT-P2-06`** (`P2`) — Pre-allocation grouped FTS5 `highlight()`
        memory-ledger enforcement via borrowed SQLite value inspection
        (`snippet_query.rs`, `ADR-0.8.37` §6, line 96).
     4. **`EXT-P2-02`** (`P2`) — Schema 40 → 41 `MigrationPartitionBufferPool`
        reserved-capacity (`Vec::capacity()`) & partition-key allocation
        accounting (`migration_runner.rs`).
     5. **`FOLLOWUP-02`** (`P2`, related `EXT-P2-11`) — Derive effective
        `cache_state` receipt metadata from actual cold-open/subprocess
        execution (`experiments/sdk_benchmark.py`).
     6. **`FOLLOWUP-03`** (`P2`, related `EXT-P2-12`) — Cross-adapter raw
        scope-violation accounting across HippoRAG, Kuzu, SurrealDB, and
        FathomDB Track 3 adapters (distinguishing native constraints,
        post-filtering, and unavailable raw observations).
     7. **`FOLLOWUP-01`** (`P2`, related `EXT-P2-09`) — Audit and qualify,
        withdraw, or relabel historical Grounded and Attribution benchmark
        claims generated under the pre-`0.8.38` evidence-free judge input
        (`docs/benchmarks/index.md`).
     8. **`EXT-P1-02`** (`P1`, gated on spending authorization) — Execute
        replacement Track 3 benchmark campaign (graph-temporal & MuSiQue)
        using the corrected spending, scope-accounting, and receipt
        instrumentation above; retain the `docs/benchmarks/index.md` hold
        until validated replacement measurements land.
   - **Hard rules:** Independently confirm each finding against current `HEAD`,
     require TDD RED → GREEN regression proof on real DBs / deterministic
     zero-cost fixtures, run independent read-only adversarial review on each
     remediation diff, never initiate paid benchmark runs without explicit
     spending authorization, and deliver the 8-row consolidated closeout matrix.

## Non-Goals

- **No multi-process locking, Stage 1 replication, or WAL checkpointer work:**
  Placed in `0.8.38` ([0.8.38/scope.md](../0.8.38/scope.md)).
- **No CUDA `13.0` dual-artifact release lanes in December:** Deferred to
  January 2027 post-`windchill3` Quadro display-card upgrade
  ([`cuda-13-jetson-and-host-transition.md`](../../design/cuda-13-jetson-and-host-transition.md)).
- **No formally parked items (`1H-1`–`1H-4`, `1C`, `1D` auto-graph, `1F` Cypher):**
  Governed by [`parked-decisions-2026-12-17.md`](../../notes/parked-decisions-2026-12-17.md).

## Execution Practices to Keep (`0.8.38` Reinforcements)

- **Prove high-risk unknowns with timeboxed empirical spikes first:** Execute
  the `3a` Candle CPU micro-batch and `3b` Jetson Node `24`/`26` spikes before
  locking `0.8.39` design ADRs (just as `0.8.38` Spikes A & B prevented
  mid-slice rework).
- **Exercise a real downstream consumer before final qualification:** Validate
  new `0.8.39` engine/SDK APIs (`read.catalog()`, `F3` predicates, `1F` graph
  pagination, observability hooks) through at least one real consumer surface
  (CLI, MCP, or `fathomdb-inspector`) before cutting the release candidate.
- **Keep Ceremony Profile proportional and Non-Goals strict:** Match profile
  weight (`Standard` vs. `Full`) to actual schema/ABI risk, avoid stacking
  redundant full-workspace runs during iteration, and preserve the single-try
  release-gate sequence (`local-dry-run.sh` → `check-version-pins.py` →
  helper-script runner routing → live smokes → `post-release-closeout.sh`).
