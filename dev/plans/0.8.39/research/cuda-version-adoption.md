---
title: FathomDB 0.8.39 CUDA Version Usage & Importance Review
status: COMPLETE
target_release: 0.8.39
date: 2026-12-22
---

# FathomDB `0.8.39` — CUDA Version Usage & Importance Review

Per `AGENTS.md` §1 and [`dev/design/cuda-version-support-review.md`](../../../design/cuda-version-support-review.md), this note records the `0.8.39` release-planning CUDA check against accepted policy [`ADR-0.8.28-cuda-version-support-policy.md`](../../../adr/ADR-0.8.28-cuda-version-support-policy.md) and owner deferral `seq-445` `3c` ([`dev/design/cuda-13-jetson-and-host-transition.md`](../../../design/cuda-13-jetson-and-host-transition.md)).

## 1. Fresh Read-Only Signals (`2026-12-22`)

| Signal | Source | Date | Label | Observed Value & Caveat |
| --- | --- | --- | --- | --- |
| PyPI `torch` default CUDA (`requires_dist`) | <https://pypi.org/pypi/torch/json> | `2026-12-22` | `REPORTED` | Latest `torch == 2.16.0` requires `cuda-toolkit[...]==13.2.2`, `nvidia-cublas==13.4.3.11`, and `cuda-bindings<14,>=13.0.3` on Linux. Confirms new default Linux PyTorch venvs ship CUDA 13 user-space libraries (reinforcing `dev/design/cuda-13-jetson-and-host-transition.md` §3.3). |
| Desktop end-user `llama.cpp` CUDA 12 vs 13 assets | <https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=1> (`b13642`) | `2026-12-22` | `REPORTED` / `INFERRED` | `cu12 = 194` (`55.1%`) vs. `cu13 = 158` (`44.9%`) on a ~20-minute-old prerelease snapshot (`2026-12-23T04:23:49Z`); consistent with `0.8.37` (`59.4%` vs `40.6%`), not a monthly fleet share. |
| Host `windchill3` GPUs & toolkit | Local read-only `nvidia-smi` + `/usr/local/cuda/bin/nvcc --version` | `2026-12-22` | `MEASURED` | `2× RTX 3090` (`sm_86`) + `Quadro K620` (`sm_50`), driver `580.196.07` (R580 preserved per `ADR-0.8.28` Decision 7), `nvcc V12.6.68`. |
| Jetson Orin (`10.83.10.13`) OS & CUDA | Live SSH + Spike `3b` CUDA execution (`fathomdb@0.8.38` Tegra addon) | `2026-12-22` | `MEASURED` | `L4T R36.5.2` (JetPack 6, Ubuntu 22.04, `glibc 2.35`, CUDA `12.6`); `tegra-pool` CUDA embed & rerank verified live under both Node `v24.15.0` and `v26.10.0`. |
| ClickPy monthly shares, `pypistats.org`/`pepy.tech`, Ollama JetPack demand | `dev/design/cuda-version-support-review.md` §1 | `2026-12-22` | `UNMEASURED` | Intentionally deferred to January 2027 Experiment `E1` (`dev/design/cuda-13-jetson-and-host-transition.md` §5) alongside `windchill3`'s Quadro K620 upgrade. |

## 2. Importance Table & Action Review vs. `ADR-0.8.28`

| Policy Row (`ADR-0.8.28`) | Rating | `0.8.39` Disposition | ADR Amendment Needed? |
| --- | --- | --- | --- |
| CUDA `11.x` | `none` | **Unchanged** (unsupported). | No |
| CUDA `12.6` | `tier 1, shipping floor` | **Unchanged in `0.8.39`.** Sole shipping floor for both `x86_64` (`sm_75`, driver `>= 560.28.03`) and Jetson Orin (`sm_87`, JetPack 6). | No |
| Other CUDA `12.x` (`12.0`–`12.9`) | `covered by 12.6 build` | **Unchanged.** | No |
| CUDA `13.0` | `tier 1 next` | **Deferred to January 2027 (`seq-445` `3c`).** `torch 2.16.0` confirms continued urgency for January 2027 Experiments `E1`–`E5` (`Option A/B/C` evaluation), while December `0.8.39` introduces zero CUDA 13 artifacts. | No (`seq-445` `3c` already ratified; amend in January 2027 post-Quadro-swap) |
| CUDA `13.2` / `13.4+` | `low` / `compile-check only` | **Unchanged.** | No |
| Test hosts (`windchill3` R580 + Orin JetPack 6) | Pinned (`ADR-0.8.28` Decision 7) | **Unchanged** until January 2027 display-card replacement on `windchill3`. | No |
