---
title: FathomDB 0.8.35 Prework Slice 3 — Product Documentation CRUD Drafts
status: DRAFT
target_release: 0.8.35
date: 2026-12-05
---

# Slice 3 — Product Documentation CRUD Drafts (`0.8.35`)

Read-only audit of `docs/`, `mkdocs.yml`, `dev/test-plan.md`, and `dev/performance-benchmarking/{competitive-testing-requirements.md,FATHOMDB-BOUNDARY.md}` against `R35-01..R35-08` and `HITL-01..HITL-04` in `/mnt/data/worktrees/fathomdb-0.8.35`.

## 1. Key Findings

1. **No `docs/benchmarks/` exists yet:** `docs/` has no `benchmarks/` directory, and `mkdocs.yml` and `docs/index.md` have no Benchmarks navigation or links. `docs/compatibility/index.md` (§ *Performance posture*) points only to `STATUS-0.8.34.md` and `dev/test-plan.md`.
2. **Public doc version & truth gates:** `dev/plans/release-state-0.8.35.json` sets `"public_docs_target_release": "0.8.35"`. `scripts/check-public-doc-truth.py` checks all `PUBLIC_DOCS` (`README.md`, `docs/index.md`, `docs/getting-started/index.md`, `docs/install/{python,typescript,rust}.md`, `docs/compatibility/index.md`, `docs/concepts/index.md`, `docs/operations/index.md`, `docs/reference/{index,python-api,typescript-api,rust-api,cli}.md`, `docs/embedder.md`, `src/ts/README.md`) for target version `0.8.35` (while `0.8.34` remains `newest published release` until `v0.8.35` is tagged) and requires `RELEASE_SCHEMAS` to include `"0.8.35": 40` at publication.
3. **`dev/test-plan.md` alignment gap (`R35-01..R35-08`):** Scoped to `0.8.34`. Lacks `0.8.35` rows for `R35-01`/`R35-02` runner CI smoke checks and the 6 approved Slice 45 (`R35-08`) pre-1.0 verification harnesses.
4. **`dev/performance-benchmarking/` alignment gaps:**
   - `competitive-testing-requirements.md` (dated `2026-10-13`, `0.8.27`) specifies `sdk.experiment.v1` / `competitive.experiment.v1`, 3 SDK drivers (Python/TS/Rust), and 44 `0.8.27` operations. It needs alignment with `sdk.experiment.v2` / `competitive.experiment.v3`, the 4th read+write `fathomdb-mcp` driver, `0.8.34`/`0.8.35` 60-op surface parity, expanded metric families, `HITL-02` (**Gemini Hydrogen**, **\$50** cap), and `HITL-03` (held-out Design-Controls corpus digest-pinned externally, non-committed, with explicit availability disclosure).
   - `FATHOMDB-BOUNDARY.md` already matches `R35-01..R35-07` data-plane vs. end-to-end separation.
   - Note: `dev/plans/0.8.35/plan.md` (Slice 50) cites `dev/performance-benchmarking/README.md`, which does not exist (`PROGRAM.md` and `competitive-testing-requirements.md` hold the rules).

## 2. CRUD Table

| Target Doc | Action | Target Slice | Summary |
| :--- | :--- | :--- | :--- |
| `docs/benchmarks/index.md` | Create | Slice 50 | Methodology, hardware/software disclosure, data-plane vs. E2E layer boundary (`FATHOMDB-BOUNDARY.md`), pinned `0.8.35` package/dataset attestations, 95% CI methodology, reproduction commands, and explicit `HITL-03` corpus-availability disclosure for non-committed Design-Controls inputs. |
| `docs/benchmarks/track-1-evidence-retrieval.md` | Create | Slice 50 | Track 1 results (Design-Controls, NFCorpus/BEIR, 10k/50k/100k vs. SQLite+FTS5, SQLite+FTS5+`sqlite-vec`, LanceDB), receipts, CIs, `HITL-03` disclosure, and *"What this proves and what it does not establish"*. |
| `docs/benchmarks/track-2-agent-memory.md` | Create | Slice 50 | Track 2 results (LoCoMo, LongMemEval vs. Mem0 OSS, Graphiti/Zep, naive RAG under pinned Gemini Hydrogen), per-class recall, temporal/abstention, cost/tokens per verified answer, and *"What this proves and what it does not establish"*. |
| `docs/benchmarks/track-3-property-graph.md` | Create | Slice 50 | Track 3 results (1–3 hop property-predicated + historical `as_of`, MuSiQue vs. Kùzu, SurrealDB, HippoRAG-2), exactness oracles, latency/memory, and *"What this proves and what it does not establish"*. |
| `docs/benchmarks/track-4-sdk-hardware-matrix.md` | Create | Slice 50 | Track 4 results (Rust/Python/TS/MCP × CPU x64/ARM64, CUDA RTX 3090, Jetson Orin at 1k–100k+), TC5 exact-f32 fidelity separated from IR relevance, and *"What this proves and what it does not establish"*. |
| `docs/release-notes/0.8.35.md` | Create | Slice 50 | `0.8.35` release notes summarizing benchmark suite results, `docs/benchmarks/` publication, and the 6 Slice 45 pre-1.0 verification hardening items. |
| `mkdocs.yml` | Update | Slice 50 | Add `Benchmarks` nav section (`docs/benchmarks/*`) and `0.8.35` under `Release Notes`; verify `mkdocs build --strict`. |
| `docs/index.md` | Update | Slice 50 | Update release callout to `0.8.35` (preserving `0.8.34` as newest published until tag) and link `docs/benchmarks/`. |
| `docs/compatibility/index.md` | Update | Slice 50 | Update `0.8.35` target version and link `docs/benchmarks/` from `## Performance posture`. |
| `docs/operations/index.md` | Update | Slice 50 | Update `0.8.35` target version and add Slice 45 (`R35-08`) empirical durability/fault-injection/fuzz/soak verification summary. |
| `README.md` & remaining `PUBLIC_DOCS` | Update | Slice 50 | Bump `0.8.35` documentation target references to satisfy `scripts/check-public-doc-truth.py` and add `docs/benchmarks/` pointer from `README.md`. |
| `dev/test-plan.md` | Update | Slice 10 / Slice 45 | Add `0.8.35` Operational Test Architecture rows covering `R35-01`/`R35-02` runner CI smoke checks (Slice 10) and the 6 Slice 45 (`R35-08`) verification hardening harnesses (Slice 45). |
| `dev/performance-benchmarking/competitive-testing-requirements.md` | Update | Slice 10 | Extend contract for `sdk.experiment.v2` / `competitive.experiment.v3`, 4th read+write `fathomdb-mcp` driver, `0.8.34`/`0.8.35` 60-op surface parity, new evidence/abstention/RSS/cost metrics, 95% CIs, `HITL-02` (\$50 / Gemini Hydrogen), and `HITL-03` held-out corpus disclosure rules. |
| `dev/performance-benchmarking/TRACK-RUNNER-STATUS.md` | Update | Slice 10 | Reconcile/supersede pre-`0.8.35` entries so active `0.8.35` tracks are unambiguous. |
| `dev/performance-benchmarking/FATHOMDB-BOUNDARY.md` | Keep | — | Data-plane vs. end-to-end thesis already aligns with `R35-01..R35-07`; keep unchanged. |
| `docs/use-cases.md` | Keep | — | Consumer use-case patterns remain accurate for frozen `0.8.34`/`0.8.35` surface (Schema 40). |

## 3. Proposals for Slice 9 Triage

- **S3-P1:** Update `dev/performance-benchmarking/competitive-testing-requirements.md` and `TRACK-RUNNER-STATUS.md` in **Slice 10** alongside the `sdk.experiment.v2` / `competitive.experiment.v3` runner upgrade so schema, 4th MCP driver, 60-op parity, new metrics, and `HITL-02`/`HITL-03` rules are locked before Slice 20 adapters.
- **S3-P2:** Add `0.8.35` coverage rows to `dev/test-plan.md` incrementally: runner CI smoke checks in **Slice 10**, and the 6 `R35-08` pre-1.0 verification harnesses in **Slice 45**.
- **S3-P3:** Author `docs/benchmarks/` (index + 4 track pages), `docs/release-notes/0.8.35.md`, `mkdocs.yml` nav, and `PUBLIC_DOCS` `0.8.35` updates in **Slice 50** after Slices 30/40/45 receipts are audited; enforce `HITL-03` corpus-availability disclosure and per-track *"What this proves and what it does not establish"* sections on every track page.
- **S3-P4:** Fix the dangling reference in `dev/plans/0.8.35/plan.md` (Slice 50) from `dev/performance-benchmarking/README.md` (non-existent) to `dev/performance-benchmarking/PROGRAM.md` and `competitive-testing-requirements.md`, and update `scripts/check-public-doc-truth.py` (`RELEASE_SCHEMAS`) for `0.8.35` at Slice 50 publication.
