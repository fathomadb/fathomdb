---
title: FathomDB 0.8.37 CUDA Version Support Review Closure
status: COMPLETE
target_release: 0.8.37
date: 2026-12-14
---

# FathomDB 0.8.37 — CUDA Version Support Review Closure (`R37-QUAL-CUDA`)

Closes the per-release CUDA version usage and importance review required by
[`dev/design/cuda-version-support-review.md`](../../../design/cuda-version-support-review.md)
against accepted policy
[`dev/adr/ADR-0.8.28-cuda-version-support-policy.md`](../../../adr/ADR-0.8.28-cuda-version-support-policy.md)
(`#63`), using the raw signals recorded in
[`dev/plans/0.8.37/research/cuda-version-adoption.md`](../research/cuda-version-adoption.md)
and
[`dev/plans/0.8.37/research/data/cuda-version-signals.json`](../research/data/cuda-version-signals.json)
plus read-only local artifact and host verification on `2026-12-14`.

**Truthfulness status:** The external usage collection remains
**`PARTIAL`** (`PARTIAL_READ_ONLY_COLLECTION_NOT_QUALIFICATION`). This closure
preserves every `UNMEASURED` gap verbatim and does **not** relabel partial
read-only collection as a completed usage qualification or a CUDA runtime
performance qualification. No packages, drivers, or CUDA toolkits were
installed or modified.

## 1. Signal Inventory (Source URL, Date, Evidence Label)

| Signal | Source URL / Local Artifact | Retrieval Date | Label | Summary & Explicit Caveat |
| --- | --- | --- | --- | --- |
| Desktop end-user CUDA 12 vs 13 downloads (`llama.cpp` `b13171`, x64 app assets only) | <https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=1> (saved in `research/data/cuda-version-signals.json`) | `2026-12-12` | **`REPORTED`** counts / **`INFERRED`** shares | CUDA 12 x64 `34,048` (`59.43%`: Linux 12.8 `9,267`, Windows 12.4 `24,781`) vs CUDA 13 x64 `23,242` (`40.57%`: Linux 13.5 `2,409`, Windows 13.5 `20,833`). Single ~1-day prerelease snapshot (`2026-12-11T06:49:18Z`); not unique users, fleet share, or monthly trend. |
| Jetson platform availability | <https://developer.nvidia.com/embedded/jetpack-archive> | `2026-12-12` | **`REPORTED`** | JetPack `7.2.2` / L4T `39.2.2` lists Thor and Orin families; JetPack `6.2.3` / L4T `36.5.2` lists AGX Orin, Orin NX, and Orin Nano. Platform availability only; does not measure JetPack 6 vs 7 fleet migration or authorize upgrading the pinned Orin host. |
| Peer default GPU packaging (ONNX Runtime) | <https://onnxruntime.ai/docs/execution-providers/CUDA-ExecutionProvider.html> | `2026-12-12` | **`REPORTED`** | ORT `1.27+` defaults to CUDA `13.0` GPU packages with alternate CUDA `12.8` packages. Supply-side signal only; FathomDB ORT remains CPU eval-only (`60D` `NO_GO_FOR_0_8_37_PRODUCTION_INTEGRATION`). |
| NVIDIA minor-version compatibility floor | <https://docs.nvidia.com/deploy/cuda-compatibility/latest/minor-version-compatibility.html> | `2026-12-12` | **`REPORTED`** | Generic family minima: driver branch `525` (CUDA 12) and `580` (CUDA 13). PTX caveat applies; FathomDB artifact driver floor remains governed by PTX ISA (`8.5` for CUDA `12.6`, Linux driver `>= 560.28.03`). |
| Checked-in FathomDB release artifact contract | `scripts/release/cuda-artifact-contract.sh` & `.github/workflows/release.yml` | `2026-12-14` | **`MEASURED`** (repo inspection) | Shipping floor unchanged: CUDA `12.6` (`/usr/local/cuda-12.6`, `Cuda compilation tools, release 12.6, V12.6.68`), `CUDARC_CUDA_VERSION=12060`, Linux x86_64 `CUDA_COMPUTE_CAP_X86_64=75` (`sm_75`), Jetson Orin `CUDA_COMPUTE_CAP_TEGRA_ORIN=87` (`sm_87`, `tegra-pool`). No CUDA `13.0` artifact route exists in `0.8.37`. |
| Local `windchill3` GPU & CUDA toolkit state | Read-only `nvidia-smi --query-gpu=name,driver_version,compute_cap --format=csv` & `/usr/local/cuda/bin/nvcc --version` | `2026-12-14` | **`MEASURED`** (local read-only probe) | GPUs: `2x NVIDIA GeForce RTX 3090` (`compute_cap 8.6`) + `Quadro K620` (`compute_cap 5.0`), all on driver **`580.196.07`** (R580 branch preserved per `ADR-0.8.28` Decision 7). Local toolkit: `/usr/local/cuda -> /etc/alternatives/cuda`, `/usr/local/cuda-12.6` present, `nvcc`: `Cuda compilation tools, release 12.6, V12.6.68` (`nvcc` not on default non-interactive `PATH`, resolved at `/usr/local/cuda/bin/nvcc`). No CUDA 13.x toolkit installed. |
| PyPI `torch` default CUDA (`requires_dist`) | <https://pypi.org/pypi/torch/json> | `2026-12-12` | **`UNMEASURED`** | Shell DNS unavailable in bounded collection environment; native web fetch did not yield reliably parsed `requires_dist`. No current `torch` default-CUDA claim is made. |
| ClickPy monthly CUDA runtime shares, `pypistats.org`/`pepy.tech` cross-checks, Ollama JetPack demand, distro/cloud defaults, external Candle/cudarc matrix | `dev/design/cuda-version-support-review.md` §1 table | `2026-12-12` | **`UNMEASURED`** | Not collected within bounded offline/sandbox review. No fleet-share inference is made from absent signals. |
| Local RTX 3090 CUDA runtime qualification for `0.8.37` O1 Best-Window CE & Slice 50 | Local RTX 3090 GPU 0 (`GPU-5f9cfc90-2be1-06a7-ce39-5a6d294b209b`, `sm_86`, driver `580.196.07`, CUDA `12.6.68`, `--features embed-cuda,rerank-cuda`, `FATHOMDB_EMBED_DEVICE=cuda:0 FATHOMDB_RERANK_DEVICE=cuda:0 FATHOMDB_REQUIRE_LIVE=1`, receipt `/mnt/data/fathomdb/0.8.37/slice-70-qualification/b23eca3987d54658c77819cd52aa0d532315e0cc/p1-2-receipt.json`) | `2026-12-14` | **`MEASURED`** (local RTX 3090) / **`UNMEASURED`** (hosted T4 / Orin pre-tag gates) | Local RTX 3090 `embed-cuda,rerank-cuda` tests **PASS** (`fathomdb-embedder::ce_windows` `7/7`, `fathomdb-engine::rerank::tests` `30/30`, `fathomdb-engine::slice50_query_vector::real_default_embedder` `1/1`, `81 s`). `scripts/test-feature-complete.sh` remains offline-blocked on cached FP32 `model.onnx` digest mismatch (`c92689ec...` != pinned `4346fadab...`); hosted T4 (`release.yml`) and Jetson Orin (`jetson-tegra-cuda-evidence.yml`) CUDA artifact gates remain held until owner authorizes tagging/publication. |

## 2. Importance Table & Action Review vs `ADR-0.8.28`

| Policy Row (`ADR-0.8.28`) | Current Rating | `0.8.37` Review Disposition | Policy Amendment Needed? |
| --- | --- | --- | --- |
| CUDA `11.x` | `none` (unsupported) | **Retain unchanged.** Zero evidence supports reopening CUDA 11.x. | No |
| CUDA `12.6` | `tier 1, shipping floor` | **Retain unchanged in `0.8.37`.** Ships both x86_64 (`sm_75`, driver `>= 560.28.03`) and Jetson Orin (`sm_87`, JetPack 6) artifacts. Matched `llama.cpp` x64 snapshot still shows `59.43%` CUDA 12 share, and pinned Orin host remains on JetPack 6. | No |
| Other CUDA `12.x` (`12.0`–`12.9`) | `covered by 12.6 build` | **Retain unchanged.** Compatibility cells remain governed by existing CUDA library checks (`ADR-0.8.28` Slice 31 amendment); not re-run in this doc closure. | No |
| CUDA `13.0` | `tier 1 next` | **Retain importance; deferral out of `0.8.37` owner-ratified (`seq-441`) and moved to `0.8.39` (see §3).** Peer defaults (ORT `1.27+`) and `40.57%` narrow `llama.cpp` x64 share confirm ongoing relevance, while `0.8.37` ships zero CUDA `13.0` artifact route. | Owner-ratified (`seq-441`) deferral to `0.8.39`; `ADR-0.8.28` preserved unchanged for `0.8.37` |
| CUDA `13.2` | `low` | **Retain unchanged.** No separate build; newer peer toolkits do not justify raising the PTX driver floor. | No |
| CUDA `13.4+` | `compile-check only` | **Retain unchanged.** Never build release artifacts with `13.4+` toolkits. | No |
| Immutable test hosts (`windchill3` R580 + Orin JetPack 6) | Pinned (`ADR-0.8.28` Decision 7) | **Retain unchanged.** `windchill3` verified on R580 (`580.196.07`) preserving Quadro K620 (`sm_50`); no driver or toolkit changes authorized. | No |

## 3. Explicit CUDA `13.0` Artifact Deferral Disposition (Owner-Ratified `seq-441` → `0.8.39`)

`ADR-0.8.28` (Decision 2, accepted `2026-10-11`) recorded CUDA `13.0` as
`tier 1 next` ("a second artifact beside 12.6 in the release after 0.8.28").
Across `0.8.29`–`0.8.37`, no CUDA `13.0` artifact lane was scheduled or
commissioned, and `0.8.37` is a retrieval/SDK/precomputed-query release with
unchanged CUDA `12.6` packaging (`scripts/release/cuda-artifact-contract.sh`).

**Owner-ratified disposition (`seq-441`, `2026-12-14`):**

1. **CUDA `13.0` dual-artifact decisions and lane scoping are deferred out of
   `0.8.37` and placed in `0.8.39`** (`dev/plans/0.8.39/scope.md`,
   `dev/ROADMAP.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`), informed by
   the `2026-12-14` CUDA 12/13, Jetson, and Quadro analysis (`windchill3` R580
   + K620 decoupled without blocking CUDA `13.0`, forks already `13000`-ready,
   skip `12.8`/`12.9`, resolve `libcublas.so.12 -> .13` packaging UX, complete
   `UNMEASURED` usage/Blackwell checks, and qualify JetPack 7.2 Orin separately).
2. **Preserve `ADR-0.8.28` unchanged for `0.8.37`** — CUDA `12.6` remains the
   sole tier-1 shipping floor (`sm_75` x86_64 / `sm_87` Orin), `windchill3`
   stays on R580 (`580.196.07`) with `/usr/local/cuda-12.6`, and CUDA 13-only
   environments continue to receive the typed `cuda_library_unavailable`
   diagnostic with the `nvidia-cublas-cu12`/`nvidia-curand-cu12` remedy
   (`ADR-0.8.28` Slice 31 amendment).
3. **Recorded in single-writer state and ledger** (`dev/plans/release-state-0.8.37.json`
   `CUDA-13-DEFER-TO-039` and `dev/steward/steward-ledger.jsonl` `seq-441`).
