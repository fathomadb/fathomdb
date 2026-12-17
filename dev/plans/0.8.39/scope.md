---
title: FathomDB 0.8.39 release scope — low-latency observability, expanded property filtering, graph neighbor pagination, Node 24/26 LTS & pre-0.9.0 SDK polish
status: PROPOSED
target_release: 0.8.39
date: 2026-12-17
---

# FathomDB `0.8.39` Release Scope

## Theme

Dedicated hot-path latency-gated observability, error ergonomics, and SDK
polish (`PR-14` / `Item 8`), expanded structured property filtering (`F3` +
Multi-device Need 1 `read.catalog()`), 50-neighbor graph truncation
truthfulness and pagination (`1F`), Node 24 + 26 LTS & prebuilt CLI delivery
(`PR-10`, gated on pre-`0.8.39` Jetson Node test), and experiment-gated Candle
CPU projection batch pacing (`3a`).

> **CUDA `13.0` Rescheduled (`2026-12-15`, `seq-445` `3c`):** Active CUDA `13.0`
> dual-artifact and Jetson/host transition decisions are deferred out of
> December `0.8.39` to **January 2027** to align with the scheduled upgrade of
> `windchill3`'s Maxwell Quadro K620 display card and the 5-step research plan
> in [`cuda-13-jetson-and-host-transition.md`](../../design/cuda-13-jetson-and-host-transition.md).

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
   - Governed `read.catalog()` (if not pulled into `0.8.38`) and expanded
     structured `properties` filtering on canonical kind schemas building
     directly on `0.8.36` Path A dynamic `_fathomdb_vector_chunk_attrs`.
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

## Non-Goals

- **No multi-process locking, Stage 1 replication, or WAL checkpointer work:**
  Placed in `0.8.38` ([0.8.38/scope.md](../0.8.38/scope.md)).
- **No CUDA `13.0` dual-artifact release lanes in December:** Deferred to
  January 2027 post-`windchill3` Quadro display-card upgrade
  ([`cuda-13-jetson-and-host-transition.md`](../../design/cuda-13-jetson-and-host-transition.md)).
- **No formally parked items (`1H-1`–`1H-4`, `1C`, `1D` auto-graph, `1F` Cypher):**
  Governed by [`parked-decisions-2026-12-17.md`](../../notes/parked-decisions-2026-12-17.md).
