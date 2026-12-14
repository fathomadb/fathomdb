---
title: FathomDB 0.8.39 release scope — low-latency observability, expanded property filtering, CUDA 13.0 decisions & pre-0.9.0 SDK polish
status: PROPOSED
target_release: 0.8.39
date: 2026-12-14
---

# FathomDB `0.8.39` Release Scope

## Theme

Dedicated hot-path latency-gated observability, error ergonomics, and SDK
polish (`PR-14` / `Item 8`), expanded structured property filtering (`F3` +
Multi-device Need 1 `read.catalog()`), **CUDA `13.0` dual-artifact decisions &
lane scoping** (deferred from `0.8.37` per owner `seq-441`), and pre-`0.9.0`
backlog triage.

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
3. **CUDA `13.0` dual-artifact decisions & lane scoping (`ADR-0.8.28` amendment,
   owner-deferred from `0.8.37` per `seq-441`):**
   - **Verified technical starting points (2026-12-14 research):**
     - *Quadro K620 & R580 do NOT block CUDA `13.0`:* `windchill3` already runs
       driver R580 (`580.196.07`, security EOL Oct 2028), which preserves the
       K620 (`sm_50`) display while natively executing CUDA `13.0` binaries/PTX
       (`cuDriverGetVersion=13000`) on the RTX 3090s. Pre-Turing GPUs
       (`< sm_75`) are already refused at probe time (`cuda_incompatible` ->
       CPU fallback under `auto`); only CUDA `13.1+` / R590+ drops Maxwell.
     - *Custom forks are already CUDA `13.0`-ready:* `cudarc-fathomdb 0.21.0`
       and `candle-*-fathomdb 0.13.0` already support `CUDARC_CUDA_VERSION=13000`
       and passed CUDA `13.0` qualification on GCP Spot T4 + `windchill3` R580.
       Fork retention remains required on both 12 and 13 for `ADR-0.8.25` static
       `cudart_static` linkage, Tegra private pools, strict major `dlopen`, and
       `PrimaryContextLifetime`.
     - *Skip CUDA `12.8`/`12.9` bridge:* still requires `libcublas.so.12` (zero
       relief for PyTorch 2.11+ / ORT 1.27+ CUDA 13 environments), bumps the x86
       driver floor (`560 -> 570`), and breaks JetPack 6 `12.6` parity. Stay on
       `12.6` as the 12.x floor and target `13.0` directly (R580 floor +
       minor-version forward-compat on R590–R615 and JetPack 7.2 CUDA 13.2.x).
   - **Concrete `0.8.39` Slice 0 decisions & implementation touchpoints:**
     - *Distribution shape for the `libcublas.so.12 -> .13` split*
       (`cudart_static` is static and `libcurand` stays `.so.10`; reject
       cross-major cuBLAS header/library mixing): decide between a separate
       secondary artifact/index (`+cu130` PEP 503 index or `fathomdb-cu13` /
       `fathomdb-linux-x64-gnu-cu13`) vs. bundling both `cu12` and `cu13`
       extensions with lazy import-time selection (subject to PyPI 100 MiB wheel
       limits), and set the threshold for flipping the default PyPI/npm x86_64
       artifact to CUDA `13.0`.
     - *Code & CI wiring:* make `src/rust/crates/fathomdb-embedder/src/cuda_libraries.rs`
       major-aware (`CUDA_12_WHEEL_REMEDY` L60 & diagnostic fallback major
       L455); add a `13.0` variant of `scripts/release/Dockerfile.cuda-manylinux`
       plus isolated CUDA `13.0` N-API build (leaving `windchill3`
       `/usr/local/cuda -> 12.6` and R580 untouched); extend
       `scripts/release/cuda-artifact-contract.sh`,
       `scripts/check-cuda-release-contract.py`, and `.github/workflows/release.yml`.
     - *Pre-amendment evidence:* collect the `UNMEASURED` usage signals from
       `0.8.37` (ClickPy monthly shares, `pypistats.org`/`pepy.tech`, PyPI
       `torch` `requires_dist`, Ollama JetPack 6 vs 7 share) and smoke-test
       `12.6` (`compute_75` PTX) forward-compat on a real Blackwell (`sm_120`)
       GPU.
     - *Jetson Orin JetPack 7.2 (`TC-b267d940`):* keep the pinned `10.83.10.13`
       release Orin on JetPack 6 (CUDA `12.6`) while qualifying Tegra private
       pool & witness v2 on JetPack 7.2 / L4T `R39.2.2` (CUDA `13.2.x`, full
       re-flash required) on a separate/cloud Orin first.
     - *Long-term `windchill3` K620 plan (before Oct 2028 R580 EOL):* use
       `scripts/gcp-cuda-lab.sh` for any R590+/13.1+ checks, or swap the K620
       for a low-profile Turing+ display card (e.g., Quadro T400/T600) if local
       R590+ testing becomes worthwhile.
4. **Additional `0.9.0` backlog triage (`PR-15` embedder/dimension evolution,
   `PR-16` query/filter completeness, `seq-404` Vercel UI SDK research):**
   - Revalidate during `0.8.39` Slice 0 triage; retain any unallocated items in
     [0.9.0/backlog.md](../0.9.0/backlog.md).

## Non-Goals

- **No retrieval quality / CPU embedder backend swaps:** Placed in `0.8.37`
  ([0.8.37/scope.md](../0.8.37/scope.md)).
- **No multi-process locking, Stage 1 replication, or WAL checkpointer work:**
  Placed in `0.8.38` ([0.8.38/scope.md](../0.8.38/scope.md)).
- **No Path B partitioned IVF-Flat index or Stage 2 multi-writer logical delta
  sync (`PR-21` + `PR-19`):** Remain in post-1.0 backlog.
