---
title: "FathomDB 0.8.39 — End-of-Release Retrospective"
release: 0.8.39
date: 2026-12-30
status: FINAL
published_tag: v0.8.39
tag_commit: 15f0e9fddfdfa6f36e2a64ac5530cee1f652f847
post_publish_commit: 3dea3dff9c77840e91dc97a5d4a832ff6a90d01c
---

# FathomDB `0.8.39` — End-of-Release Retrospective

## 1. Release Scorecard & Delivery Summary

- **Scope delivered:** `13` execution slices (`10`, `20`, `30`, `40`, `50`, `52`, `53`, `60`, `64`, `68`, `72`, `75`, `80`) across Schema `41` (unchanged), zero DB mocking, `$0.00` paid API spend (under a `$25.00` authorized ceiling), and `6` ratified ADRs (`#110`–`#115`).
- **Publication cleanliness (first-attempt green across all pipelines):**
  - `release.yml` ([Run 51884856121](https://github.com/fathomadb/fathomdb/actions/runs/51884856121)): **`60/60`** green on first attempt — all 10 crates on `crates.io`, 3 PyPI packages (`fathomdb`, `fathomdb-cli`, `fathomdb-mcp`), `npm` `fathomdb@0.8.39` promoted directly to `latest` + 5 platform packages, RTX 3090 `CUDA 12.6`, `fathomdb-inspector`, and 5-target prebuilt `fathomdb` CLI binaries + `.sha256` (`37` GitHub Release assets).
  - `jetson-tegra-cuda-evidence.yml` ([Run 52112056465](https://github.com/fathomadb/fathomdb/actions/runs/52112056465)): **`7/7`** green on first attempt, smoked live on Jetson Orin.
  - `docs-pages.yml` ([Run 52558575921](https://github.com/fathomadb/fathomdb/actions/runs/52558575921)): **`4/4`** green, live docs updated.
  - Live multi-registry clean-venv consumer smokes: **`5/5`** PASS (`pypi-wheel`, `pypi-mcp`, `npm`, `crates-sdk`, `gh-release-cli`).
  - `post-release-closeout.sh --apply --prune-merged` aligned primary `main` cleanly (`3dea3dff9`) and reclaimed disk across 12 merged `0.8.39` worktrees.

## 2. What Went Very Well

1. **Empirical spikes before locking ADRs (`3a`, `3b`):**
   - Spike `3b` proved Node `24 LTS + 26 LTS` on real Jetson Orin hardware cleanly, letting Slice `52` ship smoothly on the first try.
   - Spike `3a` + Slice `53` 5-caveat qualification prevented a bad default promotion: real `representative10k` CPU pacing regressed throughput under 4-core load, so `CpuBatchPacingConfig` shipped fail-closed opt-in (`enabled = false`) instead of silently degrading users.
2. **Front-loaded Slice `10` security/CI baseline:** Clearing all 7 deferred Rust advisories (`rmcp = "=3.17.0"`, `serde_json`, `url`, `webpki-roots`, `rustix`) + `security-audit.yml` `if: always()` + `ci.yml` rerun overwrite fix in Slice `10` kept `security-audit.yml` green through the entire release and gave `0.8.40` a zero-advisory starting line.
3. **Mid-release non-engine parity expansion (`seq-457`, Slices `60`/`64`/`68`/`72`):** Opening Slices `60`–`72` and running `60` (CLI) + `64` (MCP) + `68` (Inspector) in parallel isolated worktrees delivered all 3 surfaces in ~65 minutes wall time with zero merge conflicts and shipped `0.8.39` as a genuinely cohesive cross-surface release.
4. **High-signal adversarial review + `$almost-escape-hunt` (Slice `75`):** Caught real production defects before tagging — `Arc<CandleBgeEmbedder>` post-`close()` leak (`Slice 53`), duplicate JSON key bypasses (`Slices 64`/`68`), malformed quantile crashes (`Slice 72`), `DEF-S75-01`/`02` & non-Linux `-D warnings` break (`Slice 75`), and the SQLite `3.54.1` `Both`-direction `EXPLAIN QUERY PLAN` `O(N^2)` timeout (`>360s -> 3.61s`, `Slice 80`).
5. **Parallel hosted 5-platform `ci.yml` + local clean-tree `agent-verify.sh`:** Cut Slice `80` wall time by ~40+ minutes and surfaced cross-OS + 2-core SQLite issues immediately.
6. **Levers #1 & #2 Token-Spend & Velocity Experiment (`Slices 75` & `80`) — PROVEN & ADOPTED:**
   - **Lever #1 (Targeted `FIX-n` re-review):** Sending `FIX-n` diffs only to blocking reviewer(s) when another reviewer already returned `APPROVE` and their invariants are untouched cut redundant `pro` turns (`44s` in Slice `75`, `11s` in Slice `80`) with **zero missed regressions** in hosted 5-platform CI or post-release verification.
   - **Lever #2 (Tiered `1× pro` + `1× flash` on docs/packaging/qualification slices; `2× pro` retained on high-risk engine/schema/security/hunt slices):** Cut `pro` review token spend by ~50% on Slice `80` while *widening* defect coverage — **zero overlap** between `flash` (`1 P1` + `4 P2` mechanical doc-pin and fixture-schema bugs in `~2m`) and `pro` (`1 P1` + `6 P2` deep SQL/EQP/API-truthfulness bugs in `~3–5m`).

## 3. Friction Points & Missed Traps (Directly Addressed in `0.8.40`)

1. **Unrotated coordinator thread grew long across 13+ slices:** Carrying a single coordinator context past 2–3 slices increased input-token overhead and required compaction. **Fix for `0.8.40`:** Enforce strict coordinator rotation boundaries (`Gate 1`, after `10+20`, after `30+40`, after `50+65`, before `70`/publish).
2. **Pre- vs. Post-`ANALYZE` SQLite query-plan flips (`traversal.rs` `Both` cliff):** SQLite `3.54.1` flipped index choices between fresh (`pre-ANALYZE`) and populated (`post-ANALYZE`) tables, causing a `>360s` 2-core timeout caught late in Slice `80` (and Spike `S2` later exposed a `337s`/`>600s` pre-`ANALYZE` `OR`-join cliff at `100k`/`1M`). **Fix for `0.8.40`:** Mandate BOTH pre- and post-`ANALYZE` `EXPLAIN QUERY PLAN` non-scan assertions in every SQL/index slice (`Slices 10`, `30`).
3. **Cross-surface registry & board-currency lag surfaced late in Slice `80`:**
   - `STATUS-0.8.39.md` hand-written ladder rows drifted behind `release-state-0.8.39.json` until Slice `80`. **Fix for `0.8.40`:** Run `scripts/check-board-currency.sh --tip HEAD` alongside `scripts/check-release-state-views.sh` at **every** slice closeout, and wire `check-board-currency.sh` into `agent-lint-md.sh` (`Slice 10`, `S7-01`).
   - `experiments/sdk_registry.py` and `scripts/tests/slice65_managed_connection_owners.py` were caught in Slice `80` instead of the originating SDK slice. **Fix for `0.8.40`:** Include both in per-slice fast checks whenever governed ops or managed connections change.
   - `src/inspector/{package,tools}/README.md` lacked `check-version-pins.py` coverage, and 5 `0.8.39` SDK reference docs lagged (`P-S6-01`). **Fix for `0.8.40`:** Add Inspector READMEs to `check-version-pins.py` (`S7-02`) and fix the 5 SDK reference docs in `Slice 10` (`W10-1`).
4. **Disk & `/tmp` hygiene pressure:** Accumulated worktrees (`fathomdb-worktrees`, old experiment worktrees), `target/` caches, and `5,262` stale `/tmp/fathomdb-*` dirs required mid-release disk cleanup; `dev/` also reached `727 / 750` tracked files. **Fix for `0.8.40`:** Prune zero-reference historical `dev/` intermediates in `W10-1` (`S2-P02`), prune completed spike worktrees once research commits land, and route `100k`/`1M` scale scratch DBs to `/mnt/data/...` rather than unchecked `/tmp`.
5. **Sequential 4-core CPU benchmark wall time (~2.5 h in Slice `53`) & bench-lock starvation (`Spike S2`):** Long unbudgeted benchmarks stall sibling work. **Fix for `0.8.40`:** Cap individual scale probes (`15s–60s` per locked slice), short-circuit redundant permutations once a Go/No-Go gate decides, and keep watchdog check-ins at `12–15 min` (replacing the too-noisy `8 min` timer from early `0.8.39`).
6. **Public settings->behavior discoverability:** New opt-in/tunable behaviors (`CpuBatchPacingConfig` in `0.8.39`, and now `VectorRetentionMode` / `ActivateStagedSource` in `0.8.40`) need a single, easy-to-find **settings -> behavior** reference in public docs rather than scattered release-note mentions (explicit owner mandate for `0.8.40` Gate 1 Ruling #2).

## 4. Concrete Rules Carried Forward Into `0.8.40`

| Lesson from `0.8.39` | Operational Rule for `0.8.40` |
| --- | --- |
| Levers #1 & #2 proven | `2× pro` on `10`, `20`, `30`, `40`, `50` code diffs, `65`; `1× pro` + `1× flash` on `70` & pure smoke/docs glue; targeted `FIX-n` re-review only to blocking reviewer(s). |
| Coordinator bloat | Rotate cleanly after Gate 1, after `10+20`, after `30+40`, after `50+65`, and before `70`/publish. |
| Shared-file serialization | Strictly serialize `10 -> 20 -> 30 -> 40 -> 50 -> 65 -> 70` (zero concurrent writers on shared engine modules). |
| SQLite `3.54.1` EQP flips | Assert BOTH pre- and post-`ANALYZE` `EXPLAIN QUERY PLAN` non-scan seeks on every SQL/index change (`erasure.rs`, `traversal.rs`, `readiness.rs`, `graph.expand`). |
| Board & registry drift | Run `check-board-currency.sh --tip HEAD`, `check-release-state-views.sh`, `sdk_registry.py`, and `slice65_managed_connection_owners.py` at every relevant slice closeout. |
| Watchdog cadence | Use `12–15 min` check-in cadence (never silent `>15 min`, never noisy `8 min` polling). |
| Slice `70` parallelization | Dispatch hosted 5-platform `ci.yml` on `release/0.8.40` in parallel with local clean-tree `agent-verify.sh` + `AGENT_LONG=1 check.sh`. |
