---
title: FathomDB 0.8.36 Prework Slice 3 — Product Documentation CRUD Drafts
status: DRAFT
target_release: 0.8.36
date: 2026-12-07
---

# Slice 3 — Product Documentation CRUD Drafts (`0.8.36`)

Read-only audit of Phase 1 (`TC-74` / test consolidation) and Phase 2 (Path A Rust vector
storage, Schema `40 -> 41`, `sqlite-vec`/`vec0` removal) against
`dev/design/cross-cutting-change-checklist.md` (§1–§7). No canonical docs are modified here.

## 1. Checklist §1–§7 Same-PR Mandates & Gate Traps

- **§1 Schema & Migrations (`Slice 40`):** `SCHEMA_VERSION = 41` and `TABLE_MANIFEST` edits
  require same-PR updates to `src/rust/crates/fathomdb-schema/README.md`, `dev/interfaces/wire.md`,
  `dev/design/migrations.md` (currently states `0.8.32, Schema 39`),
  `dev/design/schema-management/design.md`,
  `dev/design/schema-management/requirements-and-acceptance.md` (retire `SM-AC-05` `vector_default`
  rollback check for `>= 41`), `dev/interfaces/contracts/open-config.md`, and
  `dev/interfaces/cli.md`. Reconcile whether `_fathomdb_vector_meta` adds a 6th table or unifies
  with `_fathomdb_embedder_profiles` before freezing Schema `41` counts.
- **§2–§3 SDK, CLI, MCP & Errors (`Slices 40–50`):** Update `dev/interfaces/README.md`
  (`target_release: 0.8.36`), `contracts/{open-config,search-filter,erasure-maintenance,errors,projections}.md`,
  `{rust,rust-sdk,python,typescript,mcp,mcp-tools}.md`, and `cli.md` in the same PR as Path A
  cutover code (`attr_<hex>` lifting the 8-slot cap, `embedder = None`, `VACUUM INTO`, bounded
  `compact_dead_chunks`, `10_000`-unit resumable integrity, `logical-export/v2` `40 <-> 41`
  vector interop). Rule on `--rebuild-vec0` / `rebuild_vec0` (`ADR-0.6.0-no-shims-policy` vs
  `AC-058`/`AC-074`) and `VectorError` / `CorruptionLocator::Vec0ShadowRow` wording by Slice 50.
- **§4–§7 Boundaries, Release, Lifecycle & Fuzz (`Slices 20, 30, 50, 60, 70`):** Promoting
  `fathomdb-vector-simd` (`13 -> 14` members) needs same-PR `README.md`, `AGENTS.md`,
  `dev/tools/module-boundary-policy.txt`, `docs/generated/contributor-map.md`, and (if published)
  `dev/design/release.md` + `scripts/check-release-contract-truth.py` + `LICENSE` parity.
  `scripts/check-design-lifecycle.py` requires `document-lifecycle.json` +
  `current-owner-authority.json` lockstep and `accepted` (not `proposed`) `ADR-0.8.36` status.
  Superseding `dev/design/vector.md` (`locked` -> `SUPERSEDED`) requires lowering
  `LEGACY_BUDGET=10` in `scripts/lint-design-status.sh` in the same PR. Keep
  `scripts/check-public-doc-truth.py` `RELEASE_SCHEMAS` frozen until Slice 60/70 lock, and
  retire the `fuzz/` `sqlite-vec` LeakSanitizer note in `docs/contributing/index.md` (§7).

## 2. Documentation CRUD Allocation

| Document | Operation | Summary | Target Slice |
| --- | --- | --- | --- |
| `dev/test-plan.md`, `dev/ROADMAP.md`, `docs/{index,getting-started/index}.md` | Update | Phase 1/2 test architecture; fix `0.8.35` release-notes `0.8.34.md` link | `Slice 10` |
| `dev/design/release.md`, `docs/contributing/index.md`, `AGENTS.md` | Update | Flip `TC-74` `--serial` default to `--nextest`; retire race report docs | `Slice 20` |
| `dev/adr/ADR-0.8.36-path-a-vector-storage.md`, `dev/design/rust-vec-path-a-{design,verification-plan}.md` | Create | Ratify (`accepted`) Path A ADR, normal-table design, and harvested V&V plan | `Slice 30` |
| `dev/adr/ADR-0.6.0-decision-index.md`, `dev/design/{document-lifecycle,current-owner-authority}.json`, `README.md`, `AGENTS.md`, `dev/tools/module-boundary-policy.txt`, `docs/generated/contributor-map.md`, `dev/design/release.md` | Update | Supersede `sqlite-vec` ADRs; register new docs; `13 -> 14` members & tiered publish order (`fathomdb-vector-simd`) | `Slice 30` |
| `dev/interfaces/{wire,cli}.md`, `dev/interfaces/contracts/open-config.md`, `src/rust/crates/fathomdb-schema/README.md`, `dev/design/migrations.md`, `dev/design/schema-management/{design,requirements-and-acceptance}.md` | Update | `SCHEMA_VERSION = 41`, `OptInVector` tables, `40 -> 41` atomic migration removing `vec0`, `embedder = None`, `logical-export/v2` `40 <-> 41` | `Slice 40` |
| `dev/design/vector.md`, `scripts/lint-design-status.sh` | Supersede | Mark `vector.md` `SUPERSEDED` at `0.8.36`; decrement `LEGACY_BUDGET` | `Slice 50` |
| `dev/design/{README,engine,retrieval,projections,recovery,errors,fathomdb-data-plane-architecture-v2,low-latency-observability}.md`, `dev/inspector/**`, `dev/interfaces/{README,rust,rust-sdk,python,typescript,mcp,mcp-tools}.md`, `dev/interfaces/contracts/{search-filter,erasure-maintenance,errors,projections}.md` | Update / Rename | Path A cutover, dynamic attrs, `compact_dead_chunks`, `10_000`-unit integrity, `VACUUM INTO`, Inspector guard, `--rebuild-vec0` resolution | `Slice 50` |
| `docs/release-notes/0.8.36.md` | Create | Author `0.8.36` release notes (Path A, Schema `41`, `sqlite-vec` removal) | `Slice 60` |
| `README.md`, `src/ts/README.md`, `mkdocs.yml`, `scripts/generate-public-docs.py`, `docs/generated/{contributor-map,sdk-operation-map}.md`, `docs/{index,embedder}.md`, `docs/{compatibility,concepts,getting-started,install,operations,guides,reference,benchmarks,contributing,positions,inspector}/**`, `dev/{needs,requirements,acceptance,design/perf-gates}.md` | Update / Delete | Remove `sqlite-vec`/`vec0` & LSan notes; bump `SOURCE_URL`; update `16` `PUBLIC_DOCS`, `SearchFilter.status` rationale, Inspector, benchmarks, and `REQ-040/051/062` + `AC-*` applicability (`0.6.0` IDs preserved) | `Slice 60` |
| `CHANGELOG.md`, `scripts/check-public-doc-truth.py`, `dev/plans/release-state-0.8.36.json`, `dev/plans/runs/STATUS-0.8.36.md`, `docs/operations/tegra-pages-publication.md` | Update | Add `### Removed` (`AC-050c`), lock `RELEASE_SCHEMAS["0.8.36"] = 41`, run strict doc & MkDocs gates | `Slice 70` |

## 3. Proposals (`S3-P1`–`S3-P8`)

- **S3-P1 — Phase 1 Test-Plan & Broken Link Cleanup (`Slice 10`):**
  Update `dev/test-plan.md` and `dev/ROADMAP.md` for `0.8.36` test consolidation
  and fix `[0.8.35 release notes]` links pointing to `0.8.34.md` in `docs/index.md` and
  `docs/getting-started/index.md`.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include`.
- **S3-P2 — `TC-74` `--nextest` Default & Race-Report Retirement (`Slice 20`):**
  Once `>= 5` consecutive green sharded `nextest` CI runs on `main` and
  `TC-29`/`TC-72` pass, update `dev/design/release.md`, `docs/contributing/index.md`, and `AGENTS.md`
  to flip `--serial` -> `--nextest` and retire `rust-workspace-race-report`.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include`.
- **S3-P3 — Slice 30 Path A Promotion & `13 -> 14` Crate Docs (`Slice 30`):**
  Ratify `ADR-0.8.36` (`accepted`), promote `rust-vec-path-a-{design,verification-plan}.md`,
  and update `ADR-0.6.0-decision-index.md`, `document-lifecycle.json`, `current-owner-authority.json`,
  `README.md`, `AGENTS.md`, `module-boundary-policy.txt`, `contributor-map.md`, and publish-order
  docs for `fathomdb-vector-simd` in the same PR.
  **Understood:** H | **Risk:** H | **Effort:** M | **Recommendation:** `include`.
- **S3-P4 — Slice 40 Schema `41` & Migration Contracts (`Slice 40`):**
  Update `fathomdb-schema/README.md`, `wire.md`, `open-config.md`, `cli.md`,
  `migrations.md`, and `schema-management/*` in the same PR as `TABLE_MANIFEST` (`41`),
  `OptInVector`, `embedder = None`, `logical-export/v2` `40 <-> 41`, and atomic `40 -> 41`
  migration (`SM-AC-05`); resolve 5- vs 6-table `_fathomdb_vector_meta` count.
  **Understood:** H | **Risk:** H | **Effort:** M | **Recommendation:** `include`.
- **S3-P5 — Slice 50 Cutover Contracts, `vector.md` Supersession & `--rebuild-vec0` (`Slice 50`):**
  Mark `dev/design/vector.md` `SUPERSEDED` (decrementing `LEGACY_BUDGET` in the same
  PR); update `dev/design/*`, `dev/inspector/*`, `dev/interfaces/*`, and `contracts/*` for dynamic
  attrs, `compact_dead_chunks`, `10_000`-unit integrity, `VACUUM INTO`, and Inspector guard; decide
  `--rebuild-vec0` / `rebuild_vec0` (`ADR-0.6.0-no-shims-policy` vs `AC-058`) and error text.
  **Understood:** H | **Risk:** H | **Effort:** L | **Recommendation:** `include`.
- **S3-P6 — Slice 60 Public Docs Lockstep, Benchmarks & `0.6.0` Applicability (`Slice 60`):**
  Create `docs/release-notes/0.8.36.md`, bump `SOURCE_URL`, update all `16`
  `PUBLIC_DOCS`, `benchmarks/index.md`, `inspector/**`, `SearchFilter.status` rationale, and
  `dev/{needs,requirements,acceptance,design/perf-gates}.md` applicability while preserving `0.6.0`
  IDs/anchors for `check-traceability-contracts.py` and `check-architecture-authority.py`.
  **Understood:** H | **Risk:** M | **Effort:** L | **Recommendation:** `include`.
- **S3-P7 — Slice 70 Release Truth Lock & Strict Gates (`Slice 70`):**
  Update `CHANGELOG.md` (`### Removed` per `AC-050c`), `RELEASE_SCHEMAS["0.8.36"] = 41`,
  `release-state-0.8.36.json`, `STATUS-0.8.36.md`, and `tegra-pages-publication.md` at release
  lock; pass `agent-lint-md.sh`, `agent-lint-docs.sh`, `check-public-doc-truth.py`, and MkDocs.
  **Understood:** H | **Risk:** L | **Effort:** S | **Recommendation:** `include`.
- **S3-P8 — `open_readonly`/Litestream & Path B Docs (`Postponed`):**
  Leave `open_readonly`/Litestream docs in `0.8.37` and Path B vector docs
  post-1.0 per `dev/plans/0.8.36/scope.md` non-goals rather than drafting speculative stubs in `0.8.36`.
  **Understood:** H | **Risk:** L | **Effort:** M | **Recommendation:** `postpone`.
