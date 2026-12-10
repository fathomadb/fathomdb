# FathomDB 0.8.36 release status

**PUBLISHED COMPLETE — `v0.8.36` (`2026-12-10`, tag commit `10d1a1604`).**
The [state](../release-state-0.8.36.json) owns structured status, decisions, and delivery receipts.
The [master plan](../0.8.36/plan.md) and [Slice 9 triage](../0.8.36/prework/slice-9-triage.md) own settled HITL decisions, requirements, and execution contracts.

## Current state

**Release `0.8.36` is published and verified (`2026-12-10`).** Completed slices on `main`: 10 (`a0ffea7d1`) · 20 (`d8cdba101`) · 30 (`586a9a895`) · 40 (`43fba2f93`) · 50 (`86131ca56`) · 51 (`f94d136c1`) · 52 (`e81ff5d6e`) · 55 (`7aaba45f7`) · 60 (`85b995202`) · 70 (`10d1a1604`).

## Publication receipts

- **`fathomdb-vector-simd` (crates.io):** One-time `0.0.0-reserve` + yank + OIDC Trusted Publisher bound to `fathomadb/fathomdb` (`release.yml`), and `0.8.36` published cleanly via OIDC.
- **Release workflow (`release.yml`):** [Run 48584694383](https://github.com/fathomadb/fathomdb/actions/runs/48584694383) — `55/55` green (`crates.io` `T1–T7`, PyPI `fathomdb`/`fathomdb-cli`/`fathomdb-mcp`, npm `latest`, GitHub Release `v0.8.36` with `27` assets, and all 10 cross-OS live-registry post-publish smokes).
- **Jetson Orin Tegra Pages (`jetson-tegra-cuda-evidence.yml`):** [Run 48598926608](https://github.com/fathomadb/fathomdb/actions/runs/48598926608) — `7/7` green (`19` artifacts served live with verified SHA-256 digests).

## Slice ladder

| Slice | Codename | Title | Depends on | Status |
| --- | --- | --- | --- | --- |
| 10 | `PREWORK-CLEANUP-AND-BENCH-FIXES` | Prework triage execution, repo cleanup, security-audit fix, root OSS files & `0.8.35` benchmark follow-ups | Prework `0–9` | `LANDED` (`a0ffea7d1`) |
| 20 | `TEST-CONSOLIDATION-AND-NEXTEST` | Standalone-to-grouped `fathomdb-engine/tests/` consolidation & `nextest.toml` repair | 10 | `LANDED` (`d8cdba101`) |
| 30 | `PATH-A-SIMD-AND-STORAGE` | `fathomdb-vector-simd` promotion (`publish = true`), `14`-member workspace lockstep, sibling `_fathomdb_vector_chunk_sq8` & `vector_storage` | 20 | `LANDED` (`586a9a895`) |
| 40 | `SCHEMA41-MIGRATION-AND-GATING` | Schema `41` (`40` tables, unified `_fathomdb_embedder_profiles`), `OptInVector`, atomic `40 -> 41` `migration_runner` & `legacy-vec0-migrate` CLI gating | 30 | `LANDED` (`43fba2f93`) |
| 50 | `ATOMIC-SCHEMA41-CUTOVER` | Atomic `SCHEMA_VERSION = 41` cutover, projector, search arm (`&[f32]` seam), dynamic `attr_<hex>` properties, bounded `compact_dead_chunks`, `logical-export/v2`, Inspector, `--rebuild-vectors` & flakey harness | 40 | `LANDED` (`86131ca56`) |
| 51 | `RETRIEVAL-AND-PROPERTY-PARITY` | Indexed property pagination (`F1`), cross-language `FilterTerm::Property` & `read.list` parity (`F4`), and roadmap/ledger disposition | 50 | `LANDED` (`f94d136c1`) |
| 52 | `ERASURE-ADMISSION-UNBRICK` | Physical-erasure admission catch-22 fix (`64 MiB` metadata / `2 MiB` row-size ceilings) & payload-free diagnostics | 51 | `LANDED` (`e81ff5d6e`) |
| 55 | `ADVERSARIAL-QUALIFICATION-AND-STRESS` | Find-a-bug adversarial tests, stress round, erasure/DPI/tokenizer/preselection hardening & qualification receipts | 52 | `LANDED` (`7aaba45f7`) |
| 60 | `HARVESTED-VV-AND-DOCS-LOCKSTEP` | Harvested vector V&V, HDF5 `Bin1F32`/`Bin1Sq8F32` equivalence, `10k` DB+WAL footprint (`-70.6%`) & SDK/docs lockstep | 50, 51, 52 | `LANDED` (`85b995202`) |
| 70 | `RELEASE-STATE-DOCS-AND-PUBLISH` | Release-state activation, workspace version bump to `0.8.36`, pre-tag docs lockstep, cross-platform qualification, Trusted Publisher preflight & HITL-gated `v0.8.36` publish | 55, 60 | `LANDED` (`10d1a1604`) |

## Next action

None — `0.8.36` release ladder is complete and published (`Remaining ladder: none`).
