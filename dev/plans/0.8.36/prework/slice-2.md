---
title: FathomDB 0.8.36 Prework Slice 2 — Repo-Wide Cruft Review
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 2 — Repo-Wide Cruft Review (`0.8.36`)

Read-only audit on `/mnt/data/worktrees/fathomdb-0.8.36` (`dev/0.8.36`). `dev/` holds `439` tracked files (`8.90 MiB`; `437` / `8.88 MiB` on the `0.8.35` base), well below `scripts/check-dev-hygiene.sh` ceilings (`750` files / `25 MiB`). `dev/plans/` is `117` files (`2.09 MiB`); `scripts/` is `847` files (`6.59 MiB`, `536` in `scripts/tests/`); `experiments/` is `671` files (`10.01 MiB`, `attempts/` already pruned in `0.8.35`); `docs/` is `60` files (`0.56 MiB`).

## 1. Candidate Disposition Table

| Path | Current State | Action | Rationale |
| --- | --- | --- | --- |
| `.claude/agents/{orchestrator,sealed-orchestrator,steward,implementer}.md` | Retired legacy agent specs (`DEPRECATED` banners; stale `genview` path) | **delete** | `AGENTS.md` §7 retired Steward/Orchestrator; retained only for `test_seat_path_guard.sh` (keep `.claude/commands/decisions.md`). |
| `.claude/hooks/{seat-path-guard,sealed-worktree-guard}.sh` & `scripts/tests/test_{seat_path_guard,sealed_worktree_guard}.sh` | Unwired legacy seat/worktree hooks citing deleted `orchestration.md` | **delete** | Coupled exclusively to retired `.claude/agents/*`; remove from `scripts/agent-test.sh` to drop 2 dead fast suites. |
| `scripts/slice90-node-installed-qualification.sh` | Hardcodes `0.8.26` tarball filenames; `0` inbound refs | **delete** | Obsolete single-slice `0.8.26` script superseded by current CI/release smoke gates. |
| `scripts/run-slice30-live-controls.sh` & `scripts/test-slice30-{d,g,m}-control.sh` | Manual Linux-only `AGENT_SLICE30_LIVE_CONTROLS=1` guardian suite | **keep** | Active opt-in live-control suite outside `agent-test.sh`; `test-slice30-{g,m}-cli.sh` remain wired in `agent-test.sh`. |
| `scripts/repo-prune/bin/{context-clarity,memory-clarity}.sh` | `0.8.20`-era measurement scripts | **keep** | Enforced by `scripts/tests/test_md_generators.sh`; retiring requires coordinated test removal (low urgency). |
| `dev/plans/0.8.34/prework/slice-{0..8}.md`, `dev/plans/prompts/0.8.34-start-prompt.md`, `dev/plans/0.8.35/prework/slice-8.md` | Completed prework notes (`9` files, `~179 KiB`), `0.8.34` kickoff prompt, `233 B` `UNUSED` stub | **delete** | `0` refs in `release-state-0.8.{34,35}.json` (`check-design-refs.sh`); prune post-`0.8.35` merge to match `0.8.30..0.8.33` retention. |
| `dev/plans/0.8.34/{prework/slice-9-triage.md,slice-*/}` (`27` files), `release-state-0.8.{20..35}.json`, `runs/STATUS-*`, `plan-0.8.*` | Closed/active release records | **keep** | Required by `scripts/check-design-refs.sh` (`design_refs` in `release-state-0.8.34.json`) and `check-release-state-views.sh`. |
| `dev/design/worktree-branch-{consolidation,consolidator}.md` | `status: PROPOSED` specs; cites deleted `dev/design/orchestration.md` | **deprecate-in-place** | `scripts/worktree-consolidator.py` & `dev/tools/worktree-consolidation.md` are shipped; mark `superseded` in `document-lifecycle.json` & drop dead link. |
| `dev/design/recovery-0.8.25.md` (`42` lines) | Small `0.8.25` projection-generation addendum citing `vec0` | **deprecate-in-place** | Fold into `dev/design/recovery.md` during Phase 2 recovery doc update and mark `superseded`. |
| `dev/hygiene-roadmap.md`, `dev/notes/12-TX-parity-matrix.md`, `dev/architecture.md` | Marked `HISTORICAL` / `snapshot` / `0.6.0` | **keep** | Already labeled historical/superseded; zero active confusion. |
| `experiments/{comp02_inputs,extract_01_replay_harness}.py`, `experiments/adapters/sqlite_vec_stack.py`, `experiments/runs/*` | Active test-referenced helpers, Track 1 competitor adapter, immutable receipts | **keep** | Retained per `0.8.35` Slice 9; `sqlite_vec_stack.py` remains a Track 1 competitor baseline in `0.8.36+`. |
| `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md` | `status: ACTIVE` session hold note referencing `sqlite-vec` / Item 5–7 | **deprecate-in-place** | Update in Phase 2 once Path A lands to mark Item 5/7 `sqlite-vec` hold resolved and keep only `T1` chunking hold. |
| `dev/design/vector.md` (`status: locked`) & `vec0`-citing `dev/design/{engine,fathomdb-data-plane-architecture-v2,projections,retrieval,recovery,migrations,low-latency-observability,schema-management/*}.md` | Active design owners describing `vec0` virtual tables & `rebuild_vec0` | **deprecate-in-place** | Rewrite for Path A packed-`BLOB` tables & `fathomdb-vector-simd` in Phase 2 (`vector.md` unlocked/updated). |
| `dev/adr/ADR-0.6.0-{sqlite-vec-acceptance,vector-index-location}.md`, `ADR-0.7.0-vector-binary-quant.md`, `ADR-0.8.{28,32}` `vec0` clauses, `ADR-0.6.0-decision-index.md` | Accepted ADRs locking `sqlite-vec` / `vec0` | **deprecate-in-place** | Supersede via `ADR-0.8.36` in Phase 2 and update `ADR-0.6.0-decision-index.md` status/notes; preserve ADR history. |
| `dev/interfaces/{cli,rust,wire}.md`, `scripts/tests/test_sqlite_dependency_contract.sh` | Active surface contracts & dependency gate referencing `sqlite-vec` / `--rebuild-vec0` | **deprecate-in-place** | Update in Phase 2 Slice 40–60 for Schema 41 & `sqlite-vec` removal. |
| `README.md`, `ROADMAP.md`, `docs/{index,getting-started/index,concepts/index,compatibility/index,contributing/index,operations/*,guides/hybrid-search-filtering,reference/*,inspector/*}.md` | Public docs citing `sqlite-vec`, `vec0`, `LSan` `vec0_init` leak, `--rebuild-vec0` | **deprecate-in-place** | Update in Phase 2 Slice 60 to reflect Path A & SIMD; keep `docs/benchmarks/index.md` competitor rows & `docs/release-notes/*` historical. |
| `CHANGELOG.md`, `docs/release-notes/0.8.{28,31,32,35}.md`, `docs/inspector/releases/0.3.0.md`, `dev/perf-history/*`, `dev/steward/steward-ledger.jsonl`, `dev/todos-and-considerations-ledger*` | Immutable release notes, logs, and ledgers | **keep** | Historical provenance records; never rewrite shipped release notes or append-only ledgers. |

## 2. Leftover `sqlite-vec` / `vec0` Disposition Summary for Phase 2

- **Rewrite in Phase 2 (Slices 30–60):** `dev/design/vector.md` and `vec0`-referencing design docs, `dev/interfaces/{cli,rust,wire}.md`, `scripts/tests/test_sqlite_dependency_contract.sh`, `README.md`, `ROADMAP.md`, `docs/` user/API/ops/inspector pages, and `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md`.
- **Supersede in place:** `ADR-0.6.0-sqlite-vec-acceptance.md`, `ADR-0.6.0-vector-index-location.md`, `ADR-0.7.0-vector-binary-quant.md`, and `vec0` clauses in `ADR-0.8.28`/`ADR-0.8.32` via `ADR-0.8.36` + `ADR-0.6.0-decision-index.md`.
- **Keep untouched as historical/competitor:** `CHANGELOG.md`, `docs/release-notes/*`, `docs/benchmarks/index.md` (`sqlite_vec_stack` rows), `experiments/adapters/sqlite_vec_stack.py`, `experiments/runs/*`, ledgers, and `dev/plans/0.8.{20..35}*`.

## 3. Proposals for Slice 9 Triage

- **S2-P1:** Delete retired `.claude/agents/*.md`, `.claude/hooks/*.sh`, and `scripts/tests/test_{seat_path_guard,sealed_worktree_guard}.sh` (and unwire from `scripts/agent-test.sh`), plus obsolete `scripts/slice90-node-installed-qualification.sh`.
  - **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include` (Phase 1 Slice 10)
- **S2-P2:** Prune unreferenced `dev/plans/0.8.34/prework/slice-{0..8}.md`, `dev/plans/prompts/0.8.34-start-prompt.md`, and `dev/plans/0.8.35/prework/slice-8.md` once rebased past `0.8.35` merge; keep `release-state-*`-referenced `0.8.34/slice-*` intact.
  - **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include` (Phase 1 Slice 10 or post-rebase)
- **S2-P3:** Reclassify `dev/design/worktree-branch-{consolidation,consolidator}.md` as `superseded` by `dev/tools/worktree-consolidation.md` in `document-lifecycle.json` and remove the dangling `dev/design/orchestration.md` citation.
  - **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include` (Phase 1 Slice 10)
- **S2-P4:** Track and execute the Phase 2 `sqlite-vec`/`vec0` disposition map across ADRs (`ADR-0.8.36` supersession), `dev/design/` (including folding `recovery-0.8.25.md` into `recovery.md`), `dev/interfaces/`, `scripts/tests/test_sqlite_dependency_contract.sh`, `README.md`/`ROADMAP.md`, and `docs/` in Slices 30–60.
  - **Understood:** H | **Risk:** L | **Effort:** M | **Recommendation:** `include` (Phase 2 Slices 30–60)
- **S2-P5:** Retire `scripts/repo-prune/` and `scripts/tests/test_md_generators.sh`, or compact `dev/plans/0.8.34/slice-*` out of `release-state-0.8.34.json` `design_refs`.
  - **Understood:** M | **Risk:** M | **Effort:** M | **Recommendation:** `postpone` (keep Phase 1 focused on test-binary consolidation and zero-risk cruft wins)
