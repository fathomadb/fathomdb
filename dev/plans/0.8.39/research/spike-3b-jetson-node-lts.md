---
title: Pre-0.8.39 Empirical Spike 3b — Jetson Orin Node 24 LTS & Node 26 LTS Compatibility Smoke
status: COMPLETE
target_release: 0.8.39
date: 2026-12-22
verdict: GO
---

# Spike `3b` — Jetson Orin Node `24 LTS` & Node `26 LTS` Compatibility Smoke (`seq-445`)

## 1. Verdict

**`GO` — All 4/4 hardware verification cells PASSED cleanly on live Jetson Orin (`10.83.10.13`) with zero errors, `< 5 s` clean close-to-exit, verified kernel `/proc/self/maps` `.node` resolution, active `tegra-pool` CUDA allocation witnesses, and identical CUDA cross-encoder scores across Node `v24.15.0` (LTS) and Node `v26.10.0` (LTS).**

This empirically satisfies the `seq-445` `3b` prerequisite and clears `0.8.39` `PR-10` to move `engines.node` from `>=25 <27` to the 2-version LTS window **`Node 24 LTS + Node 26 LTS`** (`>=24 <25 || >=26 <27`, retiring EOL odd-numbered Node 25 and excluding Node 22) over the shared `napi8` ABI.

## 2. Host & Artifact Ground Truth

- **Hardware host:** Jetson Orin (`10.83.10.13`, `ubuntu`, `Linux 5.15.199-tegra #1 SMP PREEMPT aarch64`, `L4T R36.5.2` / JetPack 6 / CUDA `12.6`, `Ubuntu GLIBC 2.35`).
- **Node runtimes tested (pre-installed via `~/.nvm/versions/node/`):**
  - **Node 24 LTS:** `v24.15.0` (`process.versions.napi = "10"`, npm `12.2.0`)
  - **Node 26 LTS:** `v26.10.0` (`process.versions.napi = "10"`)
- **Published artifacts tested (no shipping config modified):**
  - Generic CPU: `fathomdb@0.8.38` + `fathomdb-linux-arm64-gnu@0.8.38` from live npm registry.
  - Tegra CUDA: `fathomdb@0.8.38` + `https://fathomadb.github.io/fathomdb/tegra/packages/fathomdb-linux-arm64-gnu-tegra-0.8.38.tgz` (verified SHA-256: `8fac65748d235b3203b9ed10b64108d386e45a5dc79acc9c6155dd77c2cec2b2`).
- **Execution hygiene:** Executed strictly in disposable `/tmp/fathomdb-spike-3b-*` directories removed automatically on exit (`trap 'rm -rf "$WORK"' EXIT`); `jetson-fathomdb` runner listener untouched and left stopped.

## 3. Matrix Results (`4 / 4 PASS`)

Every cell executed: clean `npm install`, `/proc/self/maps` native `.node` verification, `Engine.open`, `write` (UTF-8 body), `read.get` exact equality, `drain(60000)`, `search(..., explain=true)` (`>= 1` hit), `backup()` (`schemaVersion === 41`), timed `engine.close()` (`< 5 s`), and second-handle `Engine.openReadonly()` persistence readback. Tegra CUDA cells additionally enforced `FATHOMDB_GPU_ALLOCATION_WITNESS=1 FATHOMDB_EMBED_DEVICE=cuda:0 FATHOMDB_RERANK_DEVICE=cuda:0`, verified `openReport()` (`cudaCompiled === true`, `effectiveDevice.kind === "cuda"` for both embedder and reranker, process-owned `embedderGpuAllocationWitness.processId === process.pid`), `engine.embed()` (`384`-d finite), `embedBatchCls(32 items)` (`32 × 384` finite), and `rerank()` on CUDA.

| Cell | Node Runtime | N-API | Mapped `.node` (`/proc/self/maps`) | CUDA & `tegra-pool` Witness | Embed / Batch32 / Rerank | `openReadonly` & Backup | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | `v24.15.0` (LTS) | `10` | `fathomdb-linux-arm64-gnu/fathomdb.linux-arm64-gnu.node` | N/A (CPU-only generic) | FTS search + write/read PASS | Schema 41 backup + RO reopen PASS | **PASS** *(expected `EBADENGINE` warn for `0.8.38` `>=25 <27`)* |
| 2 | `v24.15.0` (LTS) | `10` | `fathomdb-linux-arm64-gnu-tegra/fathomdb.linux-arm64-gnu.node` | `cudaCompiled=true`, embed=`cuda`, rerank=`cuda`, witness PID `3608035` | `384`-d finite, `32×384` PASS, CE `[0.91873706, 0.00000917]` | Schema 41 backup + RO reopen PASS | **PASS** *(expected `EBADENGINE` warn for `0.8.38` `>=25 <27`)* |
| 3 | `v26.10.0` (LTS) | `10` | `fathomdb-linux-arm64-gnu/fathomdb.linux-arm64-gnu.node` | N/A (CPU-only generic) | FTS search + write/read PASS | Schema 41 backup + RO reopen PASS | **PASS** *(0 warnings)* |
| 4 | `v26.10.0` (LTS) | `10` | `fathomdb-linux-arm64-gnu-tegra/fathomdb.linux-arm64-gnu.node` | `cudaCompiled=true`, embed=`cuda`, rerank=`cuda`, witness PID `3608324` | `384`-d finite, `32×384` PASS, CE `[0.91873706, 0.00000917]` | Schema 41 backup + RO reopen PASS | **PASS** *(0 warnings)* |

## 4. Observations & Implications for `0.8.39`

1. **`engines.node` update required (`PR-10`):** On Node `v24.15.0`, `npm install fathomdb@0.8.38` emits `npm warn EBADENGINE Unsupported engine { required: { node: '>=25 <27' }, current: { node: 'v24.15.0' } }` (which becomes a hard install error under `--engine-strict`). Updating `engines.node` in `src/ts/package.json` to `">=24 <25 || >=26 <27"` (note `src/ts/npm/*/package.json` platform packages do not declare `engines.node`), plus CI/release workflows and `docs/compatibility/index.md`, cleanly enforces the owner's 2-Node-version LTS cap while dropping EOL Node 25.
2. **Jetson workflow Node pin:** `.github/workflows/jetson-tegra-cuda-evidence.yml` and `release.yml` currently pin Node `25.9.0` for held release/Tegra producers (`docs/compatibility/index.md:23`); `PR-10` should align CI/release/Tegra producer pins to the `Node 24 LTS + Node 26 LTS` window (both `v24.15.0` and `v26.10.0` are already installed on the Jetson Orin host).
3. **Bonus SDK ergonomics finding (for `PR-14`):** Calling `engine.drain()` with no argument in TypeScript `0.8.38` throws `Error: Failed to convert napi value Undefined into rust type u32` (`NumberExpected`), whereas defaulting `timeoutMs` (e.g., matching Rust/Python optional drain timeout) would improve ergonomics if scoped into `PR-14`.
