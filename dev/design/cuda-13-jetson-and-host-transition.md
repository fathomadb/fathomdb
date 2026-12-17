---
title: CUDA 12 vs. 13, Jetson Orin AGX JetPack Boundary, and windchill3 Quadro Upgrade — Design & Research Note
status: PROPOSED
date: 2026-12-17
target_release: TBD (deferred to January 2027 post-windchill3 Quadro display-card upgrade)
owner: dev/design/cuda-13-jetson-and-host-transition.md
desc: Hardware, binary-compatibility, and distribution architecture analysis for CUDA 12.6 vs. 13.0 across x86_64 Linux, Jetson Orin AGX (JetPack 6 vs. 7.2 system-wipe boundary), and windchill3's January 2027 Quadro display-card upgrade.
---

# CUDA 12 vs. 13, Jetson Orin AGX, and `windchill3` Quadro Upgrade — Design & Research Note

**Status:** `PROPOSED` — durable design and research plan capturing the `2026-12-15` / `2026-12-17` owner direction (`3c`) to **defer CUDA `13.0` upgrade and dual-artifact decisions to January 2027**, aligning research and experiments with the scheduled January 2027 upgrade of `windchill3`'s Maxwell Quadro K620 display card.

---

## 1. Executive Summary

FathomDB `0.8.37` ships GPU-accelerated embeddings and cross-encoder reranking on two Linux targets built against **CUDA `12.6` (`V12.6.68`)**:

1. **Linux `x86_64` (`manylinux_2_28` Python wheel + Ubuntu 24.04 glibc `2.39` N-API `.node`):** PTX floor `compute_75` (`sm_75`, Turing+), statically linking `cudart_static` and lazily loading `libcuda.so.1`, `libcublas.so.12`, and `libcurand.so.10` at runtime ([`ADR-0.8.25`](../adr/ADR-0.8.25-driverless-cuda-runtime-linkage.md), [`ADR-0.8.28`](../adr/ADR-0.8.28-cuda-version-support-policy.md)).
2. **Classic NVIDIA Jetson Orin (`0.8.37+tegra` Python wheel + `fathomdb-linux-arm64-gnu-tegra` tarball via GitHub Pages):** Host-native build against JetPack 6 (`L4T R36.x`, Ubuntu 22.04, glibc `2.35`, `sm_87`, `tegra-pool` private CUDA memory pool).

Three coupled realities govern FathomDB's CUDA `13.0+` strategy:

1. **Desktop `x86_64` compatibility is a user-space `libcublas` packaging problem, not a driver or kernel blocker:** A CUDA `12.6`-compiled FathomDB artifact (`PTX ISA 8.5`) **already executes natively on CUDA 13 drivers** (verified on `windchill3` driver `580.196.07`, `cuDriverGetVersion = 13000`). It falls back to CPU on a CUDA-13-only host *solely* when `libcublas.so.12` is absent from the dynamic loader search path (`libcurand` remained `.so.10` in CUDA 13).
2. **Jetson Orin AGX faces a destructive OS wipe/re-flash barrier between CUDA 12 and CUDA 13:** On Tegra, the integrated GPU driver (`nvgpu` / `libcuda.so.1`) is fused to the L4T kernel, bootloader firmware, and Ubuntu OS release. Moving an Orin AGX from CUDA `12.6` (**JetPack 6 / L4T R36 / Ubuntu 22.04**) to CUDA `13.2` (**JetPack 7.2 / L4T R39.2.2 / Ubuntu 24.04**) **cannot be done via an in-place `apt` upgrade**—it requires a **full system wipe and re-flash**, and a CUDA 13 Tegra binary cannot run on an un-wiped JetPack 6 Orin.
3. **`windchill3` carries a Maxwell Quadro K620 (`sm_50`) display card scheduled for replacement in January 2027:** Driver branch **R580** (`580.196.07`) is the last NVIDIA driver branch supporting Maxwell (`sm_50`). Replacing that display card with a Turing+ card (`>= sm_75`) in January removes `ADR-0.8.28` Decision 7's R580 driver ceiling on `windchill3`, unlocking local testing of R590+/CUDA `13.1+` drivers without risking display loss.

**Core architectural rule:** FathomDB must **decouple `x86_64` CUDA major support from Jetson Tegra (`+tegra`) CUDA major support** so desktop CUDA 13 options never force existing JetPack 6 Jetson Orin fleets into a full-system wipe.

---

## 2. Current Technical Baseline (`0.8.37` Verified Facts)

| Component | `x86_64` Linux CUDA Artifact | Jetson Orin Tegra (`+tegra`) Artifact | Authority / Witness |
| --- | --- | --- | --- |
| **Build environment** | `fathomdb-cuda-manylinux:12.6-manylinux_2_28` (wheel); Ubuntu 24.04 host (N-API) | Host-native on pinned Jetson Orin (`10.83.10.13`, JetPack 6) | [`scripts/release/cuda-artifact-contract.sh`](../../scripts/release/cuda-artifact-contract.sh) |
| **CUDA toolkit & PTX** | CUDA `12.6` (`V12.6.68`), `compute_75` (`sm_75`), PTX ISA `8.5` | CUDA `12.6` (`V12.6.68`), `compute_87` (`sm_87`) | [`ADR-0.8.28`](../adr/ADR-0.8.28-cuda-version-support-policy.md) |
| **glibc floor** | `2.28` (Python wheel) / `2.39` (N-API `.node`) | `2.35` (Ubuntu 22.04 host-bound) | [`docs/compatibility/index.md`](../../docs/compatibility/index.md) |
| **Runtime linkage** | `cudart_static` static; zero `DT_NEEDED` on `libcuda`/`libcublas`/`libcurand` | Static `cudart_static` + lazy `dlopen` + `tegra-pool` early `cuInit` | [`ADR-0.8.25`](../adr/ADR-0.8.25-driverless-cuda-runtime-linkage.md), [`cuda_libraries.rs`](../../src/rust/crates/fathomdb-embedder/src/cuda_libraries.rs) |
| **Required `dlopen` SONAMEs** | `libcuda.so.1`, `libcublas.so.12` (13 symbols), `libcurand.so.10` (14 symbols) | Same (`libcuda.so.1` under `/usr/lib/aarch64-linux-gnu/nvidia/`) | [`cuda_libraries.rs`](../../src/rust/crates/fathomdb-embedder/src/cuda_libraries.rs) |
| **Fork readiness for CUDA 13** | `cudarc-fathomdb 0.21.0` + `candle-*-fathomdb 0.13.0` compile and pass at `CUDARC_CUDA_VERSION=13000` | Untested on JetPack 7.2 (`tegra-pool` + allocation witness v2 require hardware verification) | [`cuda-review-closure.md`](../plans/0.8.37/slice-70/cuda-review-closure.md) |

---

## 3. The Three Coupled Challenges

### 3.1 `windchill3` Quadro K620 (`sm_50`) and the January 2027 Display-Card Upgrade

- **Current constraint (`ADR-0.8.28` Decision 7):** `windchill3` houses `2× RTX 3090` (`sm_86`, compute) plus `1× Quadro K620` (`sm_50` Maxwell, desktop display) on driver **R580 (`580.196.07`, security EOL Oct 2028)**.
  - R580 supports **CUDA `13.0`** (`cuDriverGetVersion = 13000`) on the RTX 3090s while keeping the Maxwell K620 display alive, **but** R590+ drivers and CUDA `13.1+` drop Maxwell (`sm_50`) completely.
  - Under `device="auto"`, FathomDB probes the lowest visible CUDA ordinal; if the K620 appears at ordinal 0 without `CUDA_VISIBLE_DEVICES` filtering, `auto` refuses `sm_50 < sm_75` (`cuda_incompatible`) and falls back to CPU.
- **What changes after the January 2027 Quadro upgrade:**
  - Swapping the K620 for a Turing-or-newer (`>= sm_75`) display card makes every GPU in `windchill3` meet FathomDB's `CUDA_COMPUTE_CAP_X86_64=75` floor, eliminates the ordinal-0 fallback hazard, and lifts the permanent R580 driver ceiling on `windchill3`.
  - Release builds on `x86_64` should still run inside digest-pinned containers (`Dockerfile.cuda-manylinux`) so `12.6` and `13.0` toolkits remain reproducible without mutating `windchill3`'s host `/usr/local/cuda`.

### 3.2 Jetson Orin AGX and the Full-System-Wipe Barrier (JetPack 6 → JetPack 7.2)

- **Why Tegra cannot upgrade in place across CUDA 12 → 13:**
  - Unlike `x86_64`, Jetson's integrated GPU driver (`nvgpu` + `/usr/lib/aarch64-linux-gnu/nvidia/libcuda.so.1`) is part of the L4T Board Support Package tied to kernel, UEFI/QSPI firmware, and Ubuntu release:
    - **JetPack 6 (`6.0`–`6.2.3` / `L4T R36.x`):** Ubuntu **22.04**, glibc **`2.35`**, CUDA **`12.6`** (`cuDriverGetVersion = 12060`). Powers FathomDB's pinned release Orin (`10.83.10.13`) and existing deployed Orin AGX fleets.
    - **JetPack 7.2 (`7.2.2` / `L4T R39.2.2`):** Ubuntu **24.04**, glibc **`2.39`**, CUDA **`13.2.x`**.
  - NVIDIA does **not** support in-place `apt dist-upgrade` from JetPack 6 (`R36`) to JetPack 7 (`R39`); upgrading requires a **full USB recovery-mode flash / NVMe wipe** via SDK Manager or `l4t_initrd_flash.sh`.
  - A CUDA `13.0`-built Tegra binary cannot execute on JetPack 6's CUDA 12 kernel driver, and a JetPack 7.2 binary compiled on Ubuntu 24.04 (`glibc 2.39`) cannot `dlopen` on JetPack 6's Ubuntu 22.04 (`glibc 2.35`).
- **Design rule:** Global replacement of CUDA `12.6` with `13.0` would force a full system wipe on every JetPack 6 Jetson Orin AGX. Keeping `CUDARC_CUDA_VERSION=12060` supported in our Cargo forks and keeping [`jetson-tegra-cuda-evidence.yml`](../../.github/workflows/jetson-tegra-cuda-evidence.yml) on JetPack 6 / CUDA `12.6` completely decouples Jetson stability from `x86_64` CUDA 13 adoption.

### 3.3 Desktop `x86_64` User-Space Library Friction (`libcublas.so.12` vs. `.13`)

In a clean Python virtualenv with CUDA-13 `torch` or `onnxruntime-gpu` (`nvidia-cublas-cu13` providing `libcublas.so.13`), Linux's dynamic loader does not automatically search Python's `site-packages/nvidia/*/lib` directories—and even when `nvidia-cublas-cu12` is installed, today's `CUDA_12_WHEEL_REMEDY` in [`cuda_libraries.rs`](../../src/rust/crates/fathomdb-embedder/src/cuda_libraries.rs) requires manually exporting `LD_LIBRARY_PATH` prior to process launch.

---

## 4. Candidate Packaging Architectures for January 2027 Evaluation

| Option | Architecture | Advantages | Costs / Risks to Test |
| --- | --- | --- | --- |
| **Option A — Single `12.6` Wheel + Automatic Python `site-packages` Discovery (Tegra stays `12.6`)** | Keep one `12.6` `x86_64` build (`sm_75` PTX runs on CUDA 12 & 13 drivers). Teach `fathomdb-py` / `cuda_libraries.rs` to auto-discover `site-packages/nvidia/{cublas,curand}/lib` when `nvidia-cublas-cu12` is installed (e.g. `fathomdb[cuda12-libs]`). | **Zero new CI release lanes**; works across drivers `560` through `590+`; removes manual `LD_LIBRARY_PATH`; zero Jetson wipe. | ~400 MB extra pip wheel download on pure CUDA-13 hosts; must verify `.so.12` and `.so.13` coexist cleanly in-process alongside PyTorch `cu13`. |
| **Option B — Dual `x86_64` Artifacts (`12.6` Default + `13.0` Secondary Index/Package), Tegra Stays `12.6`** | Ship `12.6` on PyPI/npm **plus** a containerized `13.0` `x86_64` build (`+cu130` PEP 503 index + `fathomdb-linux-x64-gnu-cu13`), while Tegra remains on JetPack 6 / `12.6`. | Zero duplicate `libcublas` wheel on pure CUDA-13 workstations; strict major isolation; **zero Jetson wipe**; retains `560–575` driver support on PyPI default. | Doubles `x86_64` GPU build, container, and smoke-test matrix on every release; secondary index install UX. |
| **Option C — Single Binary Runtime cuBLAS Major Dispatch (`12` or `13`)** | Audit whether all 13 `REQUIRED_CUBLAS_SYMBOLS` and enum constants in `cuda_libraries.rs` are ABI-identical across `libcublas.so.12` and `.so.13` under `12.6` PTX (`ISA 8.5`), allowing one binary to load either major dynamically (amending `ADR-0.8.28`). | **Single PyPI/npm artifact**, zero extra CI lanes, zero extra pip downloads on CUDA 12 or 13, zero Jetson wipe. | Requires rigorous header/enum ABI proof and numerical equivalence tests across `12.x` and `13.x` (`ADR-0.8.28` currently forbids cross-major loading). |
| **Option D — Hard Cutover to `13.0` Everywhere** | Drop `12.6` across `x86_64` and Tegra. | Single build lane eventually. | **Rejected for early 2027:** Forces a full NVMe wipe on all JetPack 6 Orins and drops `x86_64` drivers `560–575`. |

---

## 5. Planned January 2027 Research & Experiment Sequence

1. **E1 — Complete Usage & Ecosystem Telemetry (`1` day):** Collect PyPI `torch` / `onnxruntime-gpu` default CUDA majors, ClickPy / `pypistats.org` 30/90-day `nvidia-cublas-cu12` vs. `nvidia-cublas-cu13` download shares, Linux cloud/distro default driver branches, and JetPack 6 vs. 7 adoption signals ([`cuda-version-support-review.md`](cuda-version-support-review.md)).
2. **E2 — Python `site-packages` Auto-Discovery & `cu12`+`cu13` In-Process Coexistence (`1` day, Option A):** Test automatic `site-packages/nvidia/*/lib` resolution in a Python venv running PyTorch `cu13` + FathomDB `cu12` concurrently on `windchill3` RTX 3090 (checking context stability, VRAM, and `L2 = 0` parity).
3. **E3 — Cross-Major `libcublas.so.13` ABI & Blackwell (`sm_120`) PTX Forward-Compat Check (`1` day, Option C vs. Option B):** Audit the 13 `REQUIRED_CUBLAS_SYMBOLS` and `cublasGemmEx` enum values across CUDA `12.6` and `13.0`/`13.2` headers and run a Blackwell (`sm_120`) PTX `8.5` forward-compatibility smoke test. Choose Option A/C (single `x86_64` lane) if proven sound, or Option B (containerized `13.0` `x86_64` secondary lane) if strict major separation is required.
4. **E4 — Post-Quadro-Swap `windchill3` Qualification (`0.5` day):** Verify `nvidia-smi` ordinals and `device="auto"` probing after installing the Turing+ display card in `windchill3`, then amend `ADR-0.8.28` Decision 7 and [`dev/agent-memory/hardware-and-host-notes.md`](../agent-memory/hardware-and-host-notes.md).
5. **E5 — Non-Destructive JetPack 7.2 Orin Feasibility (`TC-b267d940`):** Keep `10.83.10.13` untouched on JetPack 6 (`CUDA 12.6`); test JetPack 7.2 (`L4T R39.2.2`, `CUDA 13.2`, `glibc 2.39`, `tegra-pool` + witness v2) only when a separate spare or cloud Orin/Thor unit is available without wiping existing JetPack 6 hosts.
