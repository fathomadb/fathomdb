---
title: FathomDB 0.8.36 Prework Slice 6 — Stale Documentation Forensics
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 6 — Stale Documentation Forensics (`0.8.36`)

Read-only audit across Tier 1 (end-user), Tier 2 (developer/consumer), and Tier 3 (contributor) documentation in `/mnt/data/worktrees/fathomdb-0.8.36` (`dev/0.8.36`).

## 1. Stale Documentation Findings by Tier

| Tier | File / Area | Stale / Missing Claim | Target Phase |
| --- | --- | --- | --- |
| Tier 1 | `docs/index.md`, `docs/getting-started/index.md`, `docs/compatibility/index.md` | Link text `[0.8.35 release notes]` resolves to `release-notes/0.8.34.md` instead of `0.8.35.md`; `[0.8.35 release status]` links to `STATUS-0.8.34.md`. | Phase 1 (Slice 10) |
| Tier 1 | `README.md`, `CHANGELOG.md`, `docs/{index,getting-started/index,concepts/index,compatibility/index,embedder,use-cases,benchmarks/index,guides/mcp-server,guides/hybrid-search-filtering}.md` | Hardcode `0.8.35`, Schema `40`, `sqlite-vec`/`vec0` (`S39-COMPOSITE` 8-column `vec0`), `--rebuild-vec0`, `vec0` `status` sentinel caveat, `vec_distance_l2`, and `sqlite-vec` full-scan posture. | Phase 2 (Slice 60/70) |
| Tier 1 | `docs/architecture/`, `docs/recipes/`, `mkdocs.yml`, `scripts/generate-public-docs.py` | Rolled-forward `0.8.33` public OSS items (`docs/architecture/` with Mermaid/SVG diagrams, CI-executed `docs/recipes/`, `docs/mcp/` split, rich `rustdoc`/`typedoc`/MCP auto-docs, theme upgrade) do not yet exist. | Postpone (post-`0.8.36`) |
| Tier 2 | `dev/interfaces/{README,wire,cli,rust,rust-sdk,python,typescript,mcp,mcp-tools}.md`, `dev/interfaces/contracts/*.md` | Declare `target_release: 0.8.34`; `wire.md`, `cli.md`, `rust.md`, and contracts specify `36` tables (`31` regular + `5` virtual), `8`-column `vec0`, `VEC0_*` shadows, and `rebuild_vec0`/`--rebuild-vec0`. | Phase 2 (Slice 60) |
| Tier 2 | `docs/install/{python,typescript,rust}.md`, `docs/reference/*.md`, `docs/operations/{index,erasure,tegra-pages-publication}.md`, `src/{python,ts}/README.md` | Assert static `sqlite-vec` linkage, `--rebuild-vec0`, `VectorError` (`sqlite-vec`), `vec0` shadow tables, `sqlite-vec 0.1.9` `LSan` note, and `0.8.35`/Schema `40`. | Phase 2 (Slice 60/70) |
| Tier 2 | `docs/inspector/{reference/index,ROADMAP,getting-started/index,operations/index,releases/0.3.0}.md` | Assert Schema `40` + `8-column vec0` admission guard (`TABLE_MANIFEST` + `vec0`). | Phase 2 (Slice 50/60) |
| Tier 3 | `dev/ROADMAP.md`, `dev/README.md`, `dev/plans/README.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md` | `dev/ROADMAP.md` lists `Latest published public release: 0.8.32` (`v0.8.34` published `2026-12-04`) and `0.8.35` as `Active (Prework / Slice 10)`; `dev/README.md` cites Schema `39` / `0.8.32` Inspector pairing; `dev/plans/README.md` still lists `0.8.34` as `Planned / draft`. | Phase 1 (Slice 10) |
| Tier 3 | `src/rust/crates/fathomdb-engine/tests/README.md`, `AGENTS.md`, `docs/contributing/index.md` | Engine test README cites `93` binaries (`83` standalone + `14` grouped exist) and the grouped `set_var`/`configure_runtime` ban; `AGENTS.md` cites `13` Rust workspace crates (`fathomdb-vector-simd` adds a `14`th if promoted as workspace crate). | Phase 1 (Slice 20) & Phase 2 (Slice 60) |
| Tier 3 | `dev/design/{README,vector,migrations,fathomdb-data-plane-architecture-v2,projections,retrieval,recovery,perf-gates,cross-cutting-change-checklist}.md`, `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md` | `migrations.md` stops at `0.8.32`/Schema `39`; `vector.md`, `perf-gates.md`, `README.md`, and checklist document `vec0`/`sqlite-vec`/`36` tables; hold note still frames Path A as unscheduled Item 7. | Phase 1 (Slice 10) & Phase 2 (Slice 60) |
| Tier 3 | Root `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `.github/ISSUE_TEMPLATE/` | Standard OSS root files rolled forward from `0.8.33` are absent (`docs/contributing/index.md` exists without root entrypoints). | Phase 1 (Slice 10) |

## 2. Proposals for Slice 9 Triage

- **S6-P1 (Phase 1 · Slice 10):** Repair broken `0.8.35` release-notes/status links (`docs/index.md`, `docs/getting-started/index.md`, `docs/compatibility/index.md`) and reconcile currently stale governance/design baselines (`dev/ROADMAP.md`, `dev/README.md`, `dev/plans/README.md`, `dev/design/migrations.md`, and `dev/notes/production-readiness/vector-scaling-chunking-and-index-hold-note.md`).
  - *Understood:* H — factual link and status repairs already stale on `dev/0.8.36`. *Risk:* L (gated by `agent-lint-md.sh` / `agent-lint-docs.sh`). *Effort:* S. *Recommendation:* `include`.
- **S6-P2 (Phase 1 · Slice 10):** Add minimal standard OSS root files (`CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `.github/ISSUE_TEMPLATE/` + PR template) rolled forward from `0.8.33/rolled-forward-public-oss-scope.md`, linking to `docs/contributing/index.md` and `AGENTS.md`.
  - *Understood:* H — small public-repo hygiene files needed for public `0.8.36`. *Risk:* L (verify `lychee` and `agent-lint-md.sh`). *Effort:* S. *Recommendation:* `include`.
- **S6-P3 (Phase 1 · Slice 20):** Update `src/rust/crates/fathomdb-engine/tests/README.md`, `AGENTS.md`, and `docs/contributing/index.md` in lockstep with standalone-to-grouped engine test consolidation and any `TC-74` `--nextest` default switch (`scripts/agent-test.sh` and `check-test-target-coverage.py` rules).
  - *Understood:* H — keeps contributor test guidance aligned with `cargo-nextest` per-process isolation. *Risk:* L. *Effort:* S. *Recommendation:* `include`.
- **S6-P4 (Phase 2 · Slice 60):** Execute full Path A / Schema `41` / `sqlite-vec`-removal doc lockstep across Tier 2 (`dev/interfaces/{README,wire,cli,rust}.md`, `dev/interfaces/contracts/*.md`, `docs/install/`, `docs/reference/`, `docs/operations/`, `docs/inspector/`) and Tier 3 (`dev/design/{README,vector,migrations,cross-cutting-change-checklist,perf-gates,fathomdb-data-plane-architecture-v2}.md`, `docs/contributing/index.md`, `AGENTS.md` crate count), explicitly recording `--rebuild-vec0` disposition (deprecated alias vs. `CHANGELOG.md` `### Removed`).
  - *Understood:* H — tightly coupled to Slices 30–50 Path A schema, SIMD, and CLI changes. *Risk:* M (`check-public-doc-truth.py`, `check-design-lifecycle.py`, and `check-removal-changelog.sh` enforcement). *Effort:* M. *Recommendation:* `include`.
- **S6-P5 (Phase 2 · Slice 70):** Run final `0.8.36` release lockstep across Tier 1/2 (`README.md`, `CHANGELOG.md`, `docs/release-notes/0.8.36.md`, `src/python/README.md`, `src/ts/README.md`, `docs/benchmarks/index.md` Path A note while keeping `0.8.35` results historical, `scripts/generate-public-docs.py --write`, and `scripts/check-public-doc-truth.py`).
  - *Understood:* H — standard public-release lockstep gate. *Risk:* L (automated doc-truth and `mkdocs build --strict` checks). *Effort:* S–M. *Recommendation:* `include`.
- **S6-P6 (Postpone beyond `0.8.36`):** Defer the heavy rolled-forward `0.8.33` OSS overhaul (`mkdocs.yml` theme redesign, new `docs/architecture/` suite with Mermaid/SVG diagrams, CI-executed `docs/recipes/`, `docs/mcp/` split, and `rustdoc`/`typedoc`/MCP-schema auto-doc pipeline expansion) to a dedicated post-Path-A docs release.
  - *Understood:* H — prevents coupling a large docs-infrastructure buildout to `0.8.36`'s `Full`-ceremony Schema `40 -> 41` storage/SIMD release. *Risk:* L (existing `docs/` stays accurate and `mkdocs build --strict` green). *Effort:* L. *Recommendation:* `postpone`.
