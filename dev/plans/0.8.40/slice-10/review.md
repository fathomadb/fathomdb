---
title: FathomDB 0.8.40 — Slice 10 Review & Closeout Receipt
status: LANDED
target_release: 0.8.40
slice: 10
merge_sha: d211548df
date: 2026-12-31
---

# Slice 10 (`BASELINE-HYGIENE-ADRS-AND-SCHEMA-42`) — Review & Closeout Receipt

- **Merge commit on `dev/0.8.40`:** `d211548df` (`slice/0.8.40-s10` commits `d5c5c35f2` `W10-1`, `848211484` `W10-2`, `d9d7fa753` `W10-3`, `48dee7fd0` `FIX-1`).
- **Live security preflight (`S1-P1`):** `security-audit.yml` `workflow_dispatch` on `main` (`529080...`, `5m51s`) **GREEN**; live Dependabot API confirmed `0` shipped advisories (30 open alerts restricted to non-shipped `python/uv.lock`, `dev/tools/onnx/export-requirements.txt`, `experiments/comp_drivers/surrealdb/Cargo.lock`).
- **Golden Schema `41` fixture (`dev/fixtures/golden-0.8.39-schema41.sqlite`):** Generated from published `v0.8.39` (`15f0e9fdd`), `413,696` bytes (`< 512 KiB`), zero sidecars, canary-erased, SHA-256 `8c1eb1a36c7b926691bd4ea5e97fd4b38d408eeef966c7440ef1bbcce113e33b`.

## Independent Review Ledger (`Full` Profile)

| Stage | Reviewer | Round 1 | Round 2 (`FIX-1`) |
| --- | --- | --- | --- |
| Plan Review | `pro` (`e63bbf45`) | `REQUEST_CHANGES` (`4 P1`, `5 P2`) | **`APPROVE`** (`0 P1`, `0 P2`) |
| Code Review A (Engine/Schema/SQL) | `pro` (`38ffc7db`) | `REQUEST_CHANGES` (`1 P1`, `4 P2`) | **`APPROVE`** (`0 P1`, `0 P2`) |
| Code Review B (Hygiene/ADRs/Parity) | `pro` (`06f2db05`) | `REQUEST_CHANGES` (`2 P1`, `3 P2`) | **`APPROVE`** (`0 P1`, `0 P2`) |

## Closeout Notes

1. **`dev/` file count (`673 / 750`):** Restoring all 31 protected `S2-P02` slice `plan.md` files plus 45 relative Markdown link targets resolved `B-P1-1` with `0` allowlist violations and `0` broken relative Markdown links in `dev/plans/`, leaving `77` files of headroom under `MAX_TRACKED_FILES=750` (`scripts/check-dev-hygiene.sh` PASS).
2. **Holds preserved:** Zero new crates (`Cargo.lock` untouched), CUDA `12.6` unchanged, `1G` postponed to `0.8.41`, `dev/platform-capabilities.json` at `0.8.39`, `publication_authorized: false`, `pages_publication_authorized: false`.
3. **Carry-forward for Slice `20`:** Audit all `INSERT OR REPLACE INTO _fathomdb_embedder_profiles` sites (`packed_vector/mod.rs:1081`, `search/vector_arm.rs:607,826`, `open.rs:4823`, `logical_export.rs:1094`) so opt-in `vector_retention = 'active_only'` cannot be silently reset to `'all_revisions'`.
