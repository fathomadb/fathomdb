---
title: FathomDB 0.8.35 Prework Slice 6 — Stale Documentation Forensics
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 6 — Stale Documentation Forensics (`0.8.35`)

Read-only audit of `dev/performance-benchmarking/`, `experiments/`, and `docs/` in `/mnt/data/worktrees/fathomdb-0.8.35`.

## 1. Key Forensics Summary

1. **`dev/performance-benchmarking/README.md` does not exist:** Deleted in `2b750478b` (`2026-11-29`, *"chore(0.8.33): close Slice 20 dev/ sediment detox"*). `dev/plans/0.8.35/plan.md` (Slice 50) still references it.
2. **`TRACK-RUNNER-STATUS.md` is ~7 weeks stale (`2026-10-13`):** Claims no data-generating run is active and `COMP-01` is in `Preparation` on `0.8.27`. In reality, `experiments/index.jsonl` contains **31 post-`2026-10-13` runs** (`comp-01`, `comp-02a`, `comp-02b`, `comp-03`, and `slice95-tc5-release-fidelity`).
3. **Deleted result notes leave broken/orphan references:** `2b750478b` deleted `2026-*-result.md` files under `dev/performance-benchmarking/`, leaving unlinked plain-text labels in `PROGRAM.md`, broken `path=dev/performance-benchmarking/...` metadata in `experiments/INDEX.md` (rows 64–66) and `comp-01-comp01-3633-*/record.json`, and stale `0.8.25` design/plan filenames in `PROGRAM.md` and `FATHOMDB-BOUNDARY.md`.
4. **Scoreboard renderers do not reflect executed campaigns:** `experiments/COMPETITIVE-SCOREBOARDS.md` is **empty (0 rows)** and `experiments/SCOREBOARD.md` contains **only 1 row** (`2026-08-14` `locomo-capability-a0-baseline`).
5. **Pre-`0.8.34` benchmark claims in `docs/`:** `docs/embedder.md`, `docs/release-notes/{0.8.30,0.8.32}.md`, and `docs/compatibility/index.md` still carry historical `0.8.30`/`0.8.32` Orin TC5, memory, and 10k/100k latency figures without `0.8.35` context or `docs/benchmarks/` cross-links.

## 2. Stale Documentation Findings Table

| File | Issue | Recommended Fix |
| --- | --- | --- |
| `dev/performance-benchmarking/README.md` | Missing file (deleted in `2b750478b`), still cited in `0.8.35/plan.md`. | Update `0.8.35/plan.md` to cite `PROGRAM.md` + `competitive-testing-requirements.md` (or add thin index). |
| `dev/performance-benchmarking/TRACK-RUNNER-STATUS.md` | Last reconciled `2026-10-13`; omits 31 executed runs (`comp-01..03`, `slice95`); no `0.8.35` Tracks 1–4. | Reconcile in Slice 10: mark pre-`0.8.35` tracks historical/superseded and register `0.8.35` Tracks 1–4. |
| `dev/performance-benchmarking/PROGRAM.md` | Frames program as closed at `0.8.25`, cites missing `0.8.25` docs, leaves unlinked labels, and calls Track Runner *"Codex-native"*. | Update in Slice 10 to mark `0.8.25`–`0.8.28` historical, link `COMP-01`..`COMP-03` receipt IDs, remove dead labels, add `0.8.35` section, and align with `AGENTS.md` §7. |
| `dev/performance-benchmarking/tracks/comp-01-nfcorpus-fts.md` | States `Status: preparation; no measured result` on `0.8.27`. | Mark historical/completed on `0.8.27` (linking `comp-01-comp01-3633-20261016T1755Z-b9aa1214`) and superseded by `0.8.35` Track 1. |
| `dev/performance-benchmarking/FATHOMDB-BOUNDARY.md` | Cites missing `0.8.25` docs and untagged `0.8.23` numbers (`75.19%` vs. Mem0, `12.95 ms p50`). | Tag `0.8.23` figures explicitly as historical and point architecture refs to `../design/fathomdb-data-plane-architecture-v2.md`. |
| `dev/performance-benchmarking/competitive-testing-requirements.md` | Dated `2026-10-13` (`0.8.27`, 44 ops, 3 drivers, `v1` schemas). | Update in Slice 10 to `0.8.35` (60 ops, 4 drivers incl. MCP, `v2`/`v3` schemas, `HITL-01..03`). |
| `experiments/README.md` | Hardcodes stale `0.8.29` `/mnt/data/tmp2/...` lock path, cites non-existent `eval/*/config.py`, and describes `v1`/`v2` only. | Update in Slice 10 for `sdk.experiment.v2` / `competitive.experiment.v3`, `experiments/configs/<track>/`, and parameterized lease docs. |
| `experiments/COMPETITIVE-SCOREBOARDS.md` & `SCOREBOARD.md` | Empty (`0` rows) / stuck at 1 `2026-08-14` row. | Upgrade `competitive_run.py` & `scorecard.py` in Slice 10 for `0.8.35` receipts; forbid `/tmp` and deleted `dev/` paths in new receipts. |
| `experiments/configs/scale-01/slice95-release-fidelity-postrun.md` | Line 15 has broken relative link to `../../../dev/plans/0.8.28/features/slice-95/qualification.md`. | Fix or remove the dead link. |
| `docs/embedder.md` & `docs/compatibility/index.md` | Cite historical `0.8.30` Orin TC5 / `0.8.34` status without `docs/benchmarks/`. | Refresh in Slice 50 using audited `0.8.35` Track 4 receipts and link `docs/benchmarks/`. |

## 3. Proposals for Slice 9 Triage

- **S6-P1 (Slice 10):** Reconcile `TRACK-RUNNER-STATUS.md`, `PROGRAM.md`, `FATHOMDB-BOUNDARY.md`, and `tracks/comp-01-nfcorpus-fts.md` — close/supersede pre-`0.8.35` tracks, remove dead `0.8.25`/`2026-*-result.md` refs, align harness wording with `AGENTS.md` §7, and register `0.8.35` Tracks 1–4.
- **S6-P2 (Slice 10):** Resolve `dev/performance-benchmarking/README.md` dangling reference in `0.8.35/plan.md`.
- **S6-P3 (Slice 10):** Upgrade `experiments/competitive_run.py` and `experiments/scorecard.py` so `0.8.35` runs populate `COMPETITIVE-SCOREBOARDS.md` and `SCOREBOARD.md`, forbid `/tmp` or deleted `dev/` paths in new receipts, update `experiments/README.md`, and fix the broken link in `slice95-release-fidelity-postrun.md`.
- **S6-P4 (Slice 50):** Refresh pre-`0.8.34` public benchmark references in `docs/embedder.md` and `docs/compatibility/index.md` using audited `0.8.35` Track 4 receipts while keeping historical release notes clearly scoped.
