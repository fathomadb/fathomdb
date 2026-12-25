---
title: "FathomDB 0.8.39 — End-of-Release Retrospective Notes (In-Progress Capture)"
release: 0.8.39
date: 2026-12-24
---

# 0.8.39 Retrospective Notes (Captured Mid-Release)

## Token-Spend & Velocity Experiment (Owner-Authorized During Slice 75)

Captured after landing Slices `10`, `20`, `30`, `40`, `50`, `52`, `53`, `60`, `64`, `68`, and `72` (`62` subagents spawned across `11` slices):

- **Baseline observation (Slices `10`–`72`):**
  - High quality and strong bug-prevention ROI (caught Slice `53` P1 `Arc<CandleBgeEmbedder>` post-`close()` leak, Slice `53` `representative10k` throughput regression preventing a bad default flip, Slices `64`/`68` duplicate JSON key bypasses, Slice `72` malformed quantile edge crashes and drop-on-full test race).
  - Parallelizing disjoint slices (`60` + `64` + `68` in isolated worktrees) was the highest-leverage velocity pattern (~65 min wall time for all 3 slices, zero merge conflicts).
  - Token-spend inefficiencies observed:
    1. Re-sending `FIX-1` diffs to *both* `pro` reviewers even when one reviewer already returned `APPROVE` and `FIX-1` did not touch their core invariants (Slices `64`, `72`).
    2. Uniform 2× `pro` review ceremony on bounded docs/packaging/micro-parity slices.
    3. Long unrotated coordinator thread accumulating input-token overhead across 11+ slices instead of rotating every 2–3 slices.
    4. Slice `53` 4-core `10k` CPU benchmark runs consumed ~2.5 h sequentially; short-circuiting redundant `representative10k` permutations once `PART A: DEFERRED` was proved saved ~30 min.

- **Active experiment applied from Slice `75` review through Slice `80` closeout:**
  1. **Targeted `FIX-n` re-review (Lever #1):** When one reviewer returns `APPROVE` on Round 1 and `FIX-n` does not modify their core invariants, re-review only with the blocking reviewer(s).
  2. **Tiered reviewer models (Lever #2):** Retain 2× `pro` adversarial review for Slice `75` (`ALMOST-ESCAPE-HUNT`, high-risk engine/security hardening); use tiered review (`1× pro` + `1× flash` on code/packaging diffs, or `1× pro` on doc-only passes) for Slice `80` (`QUALIFICATION-DOCS-AND-PREPUBLISH`).

- **Slice `75` live observation (`ALMOST-ESCAPE-HUNT`):**
  - Round 1 used full 2× `pro` review (`Reviewer A` caught `2 P1` + `4 P2` including a real non-Linux CI `-D warnings` break in `slice75_feature_gates.rs:11`, vacuous base64url vs. hex token tampering, and 5 remaining `StateDrifted` telemetry sites; `Reviewer B` returned `APPROVE` with `0 P1`, `0 P2`).
  - Applying **Lever #1** on `FIX-1` (`22111e482..c8a3ebffc`) sent the diff only to `Reviewer A`, who completed verification and returned `APPROVE` in **44 seconds** (`04:58:39Z` -> `04:59:23Z`), saving 1 full redundant `pro` reviewer turn with zero quality loss.
  - High-risk Slice `75` keeping 2× `pro` on Round 1 paid off strongly (`DEF-S75-01`, `DEF-S75-02`, plus `Reviewer A`'s cross-OS build break and oracle fixes).

- **Slice `80` live observation (`QUALIFICATION-DOCS-AND-PREPUBLISH` — Levers #1 & #2 Combined):**
  - **Wave A (Axis W `0.8.39` bump + 69-file public docs sync) — Tiered `1× pro` + `1× flash`:**
    - `Reviewer B` (`flash`, `2m18s`) caught `3` real `P2` stale `0.8.38` doc pins (`src/inspector/package/README.md`, `docs/use-cases.md`, `src/inspector/tools/README.md`, `docs/embedder.md`, `docs/operations/*`) + `CHANGELOG.md` `### Removed` nit, then confirmed `FIX-1` in **`15s`**.
    - `Reviewer A` (`pro`, `5m04s`) caught `1 P1` (`0.8.39.md` Node `26.13.1`/Jetson phrasing) + `4 P2` (MCP `include_timings`/`ToolError` keys, `WriteValidationError` template, lockfile scopes), caught `CHANGELOG.md:129` `(Slice 64) -> (Slice 40)` in `FIX-1`, and confirmed targeted `FIX-2` (Lever #1 — Reviewer B skipped) in **`11s`**.
    - **Zero overlap** between `pro` and `flash` findings; `flash` handled mechanical pin/manifest sweeps cleanly while `pro` focused deep attention on API/truthfulness exactness.
  - **CI & Harness Remediation (`50ebc2f1f` + `FIX-1` `96751c878`) — Tiered `1× pro` + `1× flash`:**
    - `Reviewer B` (`flash`, `1m38s`) caught `1 P1` (`test_m_wire.py` `COUNTS` fixture vs `CatalogCountsOut`) + `1 P2` (weak `m_wire.py` catalog/schema validation) and confirmed `FIX-1` in **`19s`**.
    - `Reviewer A` (`pro`, `3m09s`) caught `2 P2`s in production `traversal.rs` (`EXPLAIN QUERY PLAN` index flip / `SCAN e` / `SCAN next_n` under keyset cursor + `ANALYZE`, and blind `EXPLAIN` test seam), leading to the `CROSS JOIN ... INDEXED BY` fix verified across all 24 bundled SQLite `3.54.1` combinations (`>360s` timeout -> `3.61s` on 2 cores), and confirmed `FIX-1` in **`26s`**.
  - **Verdict on Levers #1 & #2 (`RECOMMEND ADOPT FOR 0.8.40+`):**
    - **Lever #1 (Targeted `FIX-n` re-review)** saved 2 full redundant reviewer turns across Slices `75` and `80` (`44s` and `11s` targeted confirmations) with zero missed regressions.
    - **Lever #2 (Tiered `1× pro` + `1× flash` on qualification/docs/harness slices, keeping 2× `pro` on high-risk engine/security/almost-escape-hunt slices)** cut `pro` review token spend by ~50% on Slice `80` while **actually increasing defect-catch breadth** (non-overlapping scopes: `flash` caught `1 P1` + `4 P2` mechanical/schema-pin issues in ~2 min; `pro` caught `1 P1` + `6 P2` deep SQL/EQP/API-truth issues), culminating in **`28/28` GREEN hosted 5-platform `ci.yml` (`51753178660`)**, **GREEN strict `security-audit.yml` (`51753200857`)**, and **`68/70` (`0` failed) local clean-tree `agent-verify.sh`**.
  - **Additional high-leverage process findings for `0.8.40+`:**
    1. **Dispatch hosted 5-platform `ci.yml` on `release/<ver>` in parallel with local `agent-verify.sh`:** Cut total Slice `80` wall time by ~40+ minutes and surfaced Windows (`0.8.22` wheel) + CI-only 2-core SQLite timeout (`traversal.rs` `Both` keyset `O(N^2)` bug) immediately.
    2. **Check `STATUS-<ver>.md` hand-written ladder rows (`check-board-currency.sh --tip HEAD`) at every slice closeout** (not just `check-release-state-views.sh`), so the board never drifts behind `release-state-*.json`.
    3. **Keep `experiments/sdk_registry.py` and `scripts/tests/slice65_managed_connection_owners.py` in the Slice 30/40/50 per-slice fast check list** so governed-op (`64 -> 66`) and `RuntimeProbe` census updates land in the originating slice rather than surfacing in Slice `80`.

- **End-of-release retro evaluation questions:**
  - Did Levers #1 and #2 measurably reduce subagent turns / `pro` token spend across Slices `75` and `80` without any missed defects or regressions in hosted 5-platform CI / post-release verification?
  - Which additional `0.8.40`+ levers (batch-parallel disjoint slices, 2–3 slice coordinator rotation, scoped `FIX-n` test runs, early benchmark short-circuiting) should be codified into `dev/plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md` and `dev/agent-memory/execution-and-review-traps.md`?
