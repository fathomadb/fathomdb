---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 59
status: COMPLETE
target_release: 0.8.38
date: 2026-12-21
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 59

## 1. Plan Review (`carbon-s59-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-59/plan.md` on `dev/0.8.38` @ `ef171437e` (verified against all build/verify/governance scripts, `test-feature-matrix.toml`, Slice `57`/`58`/`58-b` suites, `src/inspector/`, and all `105` experiment test modules)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `5` P1, `3` P2, `1` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit; committed @ `fe80cfea5`)
- **Key pre-execution catches (`9 / 9` resolved in `FIX-1`):**
  1. **`P1-1` (`T59-1` setup):** Fixed `setup-python-owned.sh --provision` (removing invalid `--build`), added repo-root `(npm ci --offline || npm ci)` and `src/ts` `npm ci` fallback, and added `PATH="$PWD/.venv/bin:$PWD/target/debug:$PATH" FATHOMDB_NAPI_PREBUILT_DEBUG=1 ./scripts/agent-verify.sh`.
  2. **`P1-2` (`T59-4` offline experiments):** Added `PYTHONPATH=.:src/python`, `--ignore=tests/experiments/test_global_01_live.py` (unguarded optional `pyarrow`), and `env -u GEMINI_API_KEY -u GOOGLE_API_KEY -u OPENAI_API_KEY FATHOMDB_SKIP_NETWORK_TESTS=1` (`$0.00` guarantee).
  3. **`P1-3` (`T59-4` `fathomdb-inspector`):** Added `--bins --examples`, `--release --example fixture`, all 3 feature configs (`default`, `--features fixture-control`, `--no-default-features --features cached-cpu`), staged `/tmp/fathomdb-s59-inspector-fixtures`, and clean-tree `local-ci.sh --scoped --base HEAD`.
  4. **`P1-4` (`T59-3` full Slice `57` re-run):** Added explicit release `--features` (`default-embedder default-reranker` for CLI, `default-embedder` for MCP), `setup-python-owned.sh --build`, `npm run build:native && npx tsc -p tsconfig.json`, and `FATHOMDB_S57_FULL=1 FATHOMDB_S57_SCALE_50K=1 FATHOMDB_S57_BULK_50MB=1 FATHOMDB_S57_SOAK_SECS=600`.
  5. **`P1-5` (Clean-tree ordering & skip precision):** Locked 100% clean worktree across `T59-1`–`T59-4` (spilling to `/tmp/fathomdb-s59-*` and writing/committing `status.md` right before `T59-5`) and clarified non-vacuous skip accounting.
  6. **`P2-1`–`P2-3` & `Nit-1`:** Updated Candidate Baseline to post-Slice-`58-b` (`5904daea5` / `ef171437e`), added `command -v mkdocs` + explicit `mkdocs build --strict` and 2-core `fathomdb-inspector` `parity_0838_tests` to `T59-2`, named all 8 `check-low-core-concurrency.sh` targets, and added `fathomdb-dmflakey-harness --features dmflakey-test-hooks`, `check-module-boundaries.sh`, and `check-version-pins.py --version 0.8.37 --expected-published 0.8.37` to `T59-5`.

## 2. Code & Verification Review (`carbon-s59-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `fe80cfea5..3df7ddab1` (`21` files changed, `+299 / -122` across Commit 1 `7b3fe9a3c` [9 `T59-1` remediation fixes] + Commit 2 `3df7ddab1` [`dev/plans/0.8.38/slice-59/status.md`]), merged `--no-ff` onto `dev/0.8.38` at `9f6b6c3ce`
- **Round 1 Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)
- **Verified Sound via Line-by-Line Audit & Independent Read-Only Spot-Checks (all exit `0`):**
  - Audited all 9 fixes in `7b3fe9a3c`: fractional slice ID parsing (`scripts/preflight-release-state.py`), 5 read-only/in-memory SQLite openers in `slice65_managed_connection_owners.py`, consumer-token redaction across 5 tracked files keeping `ZC20` untouched (`check-ledgers.sh` & `test_check_transcript_hygiene.sh` exit `0`), `63 -> 64` governed op count in `test_generated_public_docs.py` & `experiments/sdk_registry.py`, `default-macos`/`default-windows` boundary qualification (`50/50`) with zero weakened `module-boundary-policy.txt` rules, `snippet_query_tests` relocation under `#[cfg(test)] mod unit_tests`, `experiments/sdk_drivers/rust` `OpenOptions::default()` (`10/10`), and faithful Slice `58` `EXT-P2-01` / `P1-3` contract alignments in `slice15e_prekn_filterable.rs` & `truncate_wal.rs` (`15/15`).
  - Independently reproduced all 5 historical offline experiment test files (`17` failed, `48` passed) and confirmed every root cause predates `0.8.38` (`git merge-base --is-ancestor f0b767b6d v0.8.37` exit `0`, **zero `0.8.38` regressions**).
  - Verified `T59-1`–`T59-5` receipts in `status.md` are transparent and corroborated; `SCHEMA_VERSION = 41`, `scripts/governed-surface-pin.json` (`64` ops / `107` allowlist / `50` errors), `0.8.37` version pins (`70` files), and `.github/workflows/ci.yml` untouched.
