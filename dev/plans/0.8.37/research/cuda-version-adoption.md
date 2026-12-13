---
title: 0.8.37 CUDA usage and support review
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# 0.8.37 CUDA usage and support review

Date: 2026-12-12. Delegated, bounded read-only collection for `dev/design/cuda-version-support-review.md`. Raw small records: [raw numeric records](data/cuda-version-signals.json). Status: **PARTIAL collection; no support qualification performed**. No installations, driver/toolkit changes, GPU workload or policy amendment.

## Fresh signals

- **REPORTED download counts, INFERRED shares:** [llama.cpp latest release API](https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=1), tag `b13171`, published `2026-12-11T06:49:18Z`. Matched release exposure, excluding runtime bundles and ARM64, x64 application assets report CUDA 12 downloads `34,048` and CUDA 13 downloads `23,242`: `59.43%` / `40.57%` of this narrow denominator. Linux CUDA 12.8/13.5 assets report `9,267` / `2,409`; Windows CUDA 12.4/13.5 assets `24,781` / `20,833`. These are an approximately one-day prerelease snapshot, not unique users, installed fleet, monthly trend, or a general adoption survey. OS mix, automation and toolkit variants confound interpretation.
- **REPORTED platform availability:** [NVIDIA JetPack archive](https://developer.nvidia.com/embedded/jetpack-archive) lists JetPack `7.2.2` / L4T `39.2.2` for Thor and Orin families, and JetPack `6.2.3` / L4T `36.5.2` for AGX Orin, Orin NX and Orin Nano. This changes the old assumption that JetPack 7 is necessarily Thor-only; it does not measure fleet movement or authorize upgrading the pinned release Orin host.
- **REPORTED peer distribution:** [ORT CUDA EP requirements](https://onnxruntime.ai/docs/execution-providers/CUDA-ExecutionProvider.html) identify CUDA `13.0` as the default GPU package build beginning with ORT `1.27`, with separate CUDA `12.8` packages. This is supply-side pressure toward CUDA 13, not an installation share. FathomDB's existing ONNX backend is CPU-only evaluation; GPU ORT support is outside this release.
- **REPORTED compatibility limits:** [NVIDIA minor-version compatibility](https://docs.nvidia.com/deploy/cuda-compatibility/latest/minor-version-compatibility.html) lists generic minimum driver branches `525` for CUDA 12 and `580` for CUDA 13. Its PTX caveat prevents treating those family minima as FathomDB's artifact driver floor. Keep artifact-specific PTX/build/library verification.
- **UNMEASURED:** ClickPy monthly CUDA package version shares and pypistats cross-checks, JetPack/Ollama asset demand, distro/cloud defaults, current Candle/cudarc external support inventory. PyPI Torch JSON was attempted; shell DNS failed, and native web retrieval did not yield reliably parsed dependency metadata. No current Torch default-CUDA claim is made.

## Importance and actions compared with accepted ADR

| Existing policy row | Review disposition |
| --- | --- |
| CUDA 11.x unsupported | Retain; no new usage evidence supports reopening. |
| CUDA 12.6 tier 1 shipping floor | Retain .37 build floor and existing x64/Tegra artifacts. Matched llama.cpp snapshot still has substantial CUDA 12 demand; pinned Orin host remains JetPack 6. |
| Other CUDA 12.x library coverage | Retain contract, subject to existing compatibility cells; this review did not run them. |
| CUDA 13.0 tier 1 next artifact | Retain importance; peer defaults and 40.57% narrow download share justify explicit tracking. Existing ADR promised a subsequent artifact; the release must disposition that still-open action rather than imply .37 already ships it. Recommend separate scoped scheduling decision, not silently expand retrieval release. |
| CUDA 13.2 low, later minors compile-check only | No proposed rating change without fuller data or owner ratification. Newer peer artifact availability is not justification for raising the build PTX floor. |

Recommendation: **no .37 toolkit, driver, artifact-major or importance change** on this evidence. Complete the missing demand data and confirm the existing artifact/compatibility inventory during infrastructure prework; any changed rating or action needs owner ratification and an ADR amendment. Preserve `windchill3` R580 / primary CUDA 12.6 and the current Orin runtime. Best-Window CE must receive matched CPU/CUDA latency and memory qualification using supported existing hardware; none was performed here.

This partially fulfills the collection step and supplies a defensible no-change planning proposal. It does **not** certify the full per-release CUDA review complete, mark support gates passed, or measure compatibility of any new .37 feature.

## Local artifact inventory

Read `.github/workflows/release.yml` and
`scripts/release/cuda-artifact-contract.sh`: current builds use CUDA 12.6,
`CUDARC_CUDA_VERSION=12060`, Linux x64 `sm_75` and Tegra `sm_87`.
No separate CUDA 13 artifact route was found in this bounded inventory.
Disposition of the accepted tier-1-next artifact action remains open; do not
call its ongoing deferral an implemented support-policy change.
