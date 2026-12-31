---
title: "FathomDB 0.8.40 — CUDA Version Usage & Importance Review"
status: COMPLETE
release: 0.8.40
date: 2026-12-29
policy_adr: dev/adr/ADR-0.8.28-cuda-version-support-policy.md
review_procedure: dev/design/cuda-version-support-review.md
---

# FathomDB `0.8.40` — CUDA Version Usage & Importance Review

Per `AGENTS.md` §1 and [`dev/design/cuda-version-support-review.md`](../../../design/cuda-version-support-review.md), this record executes the per-release CUDA review for `0.8.40`.

## 1. Observed Host & Ecosystem Signals (`2026-12-29`)

- **`MEASURED` (Local `windchill3`, `2026-12-29`):**
  - GPUs: `2× NVIDIA GeForce RTX 3090` (`sm_86`, `24,576 MiB` VRAM) + `1× Quadro K620` (`sm_50`, display).
  - Driver: NVIDIA R580 (`580.196.07`, Maxwell EOL floor intact).
  - Toolkit: `/usr/local/cuda-12.6`, `nvcc V12.6.68`.
  - Release Jetson Orin (`jetson-fathomdb`, `id: 22`): `online`, `busy: false`, JetPack 6 / L4T R36 / CUDA `12.6` (verified `7/7` GREEN on `v0.8.39` Run `52112056465`).
- **`CARRIED FORWARD` (`2026-12-22` snapshot from [`0.8.39/research/cuda-version-adoption.md`](../../0.8.39/research/cuda-version-adoption.md), 7 days old):**
  - PyTorch CUDA 13 wheels (`torch 2.16.0` `cu130`/`cu132`, `nvidia-cublas-cu13`) remain active mainstream CUDA 13 distribution; `llama.cpp` ~55/45 split.
  - ClickPy / `pypistats.org` 30/90-day `nvidia-cublas-cu12` vs. `cu13` shares and JetPack 7.2 adoption remain `UNMEASURED` pending January 2027 Experiment `E1`.

## 2. Importance & Disposition for `0.8.40`

- **Owner Ruling (`2026-12-29`):** **Keep CUDA `12.6` unchanged in `0.8.40`** (decoupled from the January 2027 `E1`–`E5` research window and `windchill3`'s Maxwell Quadro K620 display-card upgrade in [`dev/design/cuda-13-jetson-and-host-transition.md`](../../../design/cuda-13-jetson-and-host-transition.md)).
- **Actions in `0.8.40`:** Zero `ADR-0.8.28` amendments, zero CUDA `13.0` dual-artifact lanes, zero changes to `cudarc-fathomdb = "=0.21.0"` or `candle-*-fathomdb = "=0.13.0"` fork pins, and zero changes to `release.yml` CUDA or `jetson-tegra-cuda-evidence.yml` Tegra workflows.
- **Transparency note:** `scripts/test-feature-complete.sh` (`slice31_cuda_library_major`, `tegra_fragmented_va_cuda`, `slice31_engine_close_cuda`) continues to execute manually on `windchill3` RTX 3090 under `flock /tmp/fathomdb-gpu.lock` during pre-tag qualification (no `.github/workflows/` invocation on hosted runners).
