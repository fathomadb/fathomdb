---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 60
status: IN_PROGRESS
target_release: 0.8.38
date: 2026-12-21
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 60

## 1. Plan Review (`carbon-s60-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-60/plan.md` on `dev/0.8.38` @ `be9ecef54` (Round 1) -> `324892ff1` (`FIX-1`)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `4` P2, `2` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit; execution tip folded cleanly into `APPROVED` plan)
- **Key pre-execution catches (`9 / 9` resolved in `FIX-1`):**
  1. **`P1-1` (Verified `current-owner-authority.json` witnesses):** Replaced non-existent `database_lock.rs` and `slice50_wal_checkpoints.rs` with verified `open.rs`, `status.rs`, `wal_runtime.rs`, `slice20_open_readonly_locking.rs`, `slice40_stage1_replication_gdpr.rs`, `slice50_coordinated_wal_checkpoints.rs`, and `fathomdb-mcp/tests/{readonly,probe_3b_readonly_coexistence}.rs` (lexicographically sorted & deduplicated).
  2. **`P1-2` (Tier 3 RTX 3090 CUDA+CE contract):** Replaced Orin-only `slice31_engine_close_cuda` with live `x86_64` CUDA targets (`slice31_cuda_library_major`, `--lib ce_windows`, `slice31_cuda_pool_x86`, `slice45_gpu_backup_compact`, `--lib rerank::tests`) under `flock /tmp/fathomdb-gpu.lock`, `FATHOMDB_REQUIRE_LIVE=1`, RTX 3090 GPU0 UUID, `/usr/local/cuda-12.6` library paths, `CUDA_COMPUTE_CAP=75`, isolated `CARGO_TARGET_DIR`, and `src/python` `maturin build --features pyo3/extension-module,embed-cuda,rerank-cuda`.
  3. **`P1-3` (Complete shipped README & spec ownership):** Expanded `s60-docs-bump` ownership to `src/python-{cli,mcp}/README.md`, `src/inspector/{README,package/README,tools/README}.md`, `dev/inspector/**/*.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md`, and `dev/{acceptance,traceability}.md`, with explicit `SC-01`–`SC-11`, `doctor safe-export`, and `0.8.38` Inspector target prose requirements.
  4. **`P2-1`–`P2-4`, `Nit-1`–`Nit-2` & Blast-Radius Improvements:** Cited `GOVERNED_SURFACE_ALLOWLIST` (`61 -> 63` governed facade types), aligned `AC60-4` with `W60-3.3`, locked `W60-5.2`/`AC60-7` CodeQL handling to post-authorization `main`, added hand-written `STATUS-0.8.38.md:17,34` + `check-board-currency.sh --tip HEAD` + `check-release-contract-truth.py`, added `scripts/preflight.sh`, clarified omitting empty `### Removed` under `## 0.8.38`, and added residual `0.8.37` grep audit.

## 2. Code & Verification Review (`carbon-s60-code`, `gemini-4-carbon-medium`)

- *Pending execution of `W60-1`–`W60-3` on `feat/0.8.38-s60`.*
