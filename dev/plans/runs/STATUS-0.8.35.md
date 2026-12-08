# FathomDB 0.8.35 release status

**PUBLISHED — CLOSED (`v0.8.35` published `2026-12-08` at `48bd26010`; Slices 10–50 `LANDED`).**
The [state](../release-state-0.8.35.json) owns structured status, decisions, and delivery receipts.
The [master plan](../0.8.35/plan.md), [scope](../0.8.35/scope.md), and [Slice 9 triage](../0.8.35/prework/slice-9-triage.md) own settled HITL decisions, requirements, and execution contracts.

## Current state

**Published (`v0.8.35`, `2026-12-08`, commit `48bd26010`, release run `47935494216`).** Completed on `origin/main` and `origin/release/0.8.35`: 10 (`5c4a69c02`) · 20 (`5495c79dd`) · 25 (`02c6be4ca`) · 30 (`433984a3a`) · 40 (`eadc7fc0d`) · 45 (`5c7621ed8`) · 50 (`2cc1f8a80`). Remaining ladder: none.

## Slice ladder

| Slice | Codename | Title | Depends on | Status |
| --- | --- | --- | --- | --- |
| 10 | `PREWORK-AND-RUNNER-UPGRADE` | Prework triage execution, `TRACK-RUNNER-STATUS.md` reconciliation, `sdk.experiment.v2` & `competitive.experiment.v3` runner upgrade, 4 drivers (incl. read+write MCP), cross-platform RSS, CIs, and CI smoke | Prework `0–9` | `LANDED` (`5c4a69c02`) |
| 20 | `COMPETITIVE-ADAPTERS` | Competitive adapter build and `$0` dry-run validation (`SQLite+FTS5`/`sqlite-vec`, `LanceDB`, `Mem0`, `Graphiti/Zep`, `Kùzu`, `SurrealDB`, `HippoRAG-2`) | 10 | `LANDED` (`5495c79dd`) |
| 25 | `SDK-DRIVER-PARITY` | Mutating & opaque-token SDK benchmark protocol (`sdk.fixture.v2`, `sdk.driver.v2`, `BT-R13` per-op isolation, `FrozenReadContextV1` tokens) | 10 | `LANDED` (`02c6be4ca`) |
| 30 | `TRACKS-ONE-FOUR` | Track 1 & Track 4 execution (Evidence Sufficiency, Embedded Retrieval vs. SQLite/LanceDB, Cross-SDK/MCP/Hardware Matrix) | 20, 25 | `LANDED` (`433984a3a`) |
| 40 | `TRACKS-TWO-THREE` | Track 2 & Track 3 execution (Agent Memory vs. Mem0/Graphiti/Zep + Property Graph/Multi-Hop vs. Kùzu/SurrealDB/HippoRAG-2) | 20 | `LANDED` (`eadc7fc0d`) |
| 45 | `VERIFICATION-HARDENING` | Pre-1.0 verification hardening: GPU-concurrent backup/compact, loopback/`tmpfs` `ENOSPC`, `SIGKILL` mid-import, non-`hard_link` fallback, `cargo-fuzz` export/cursor targets, and stateful lifecycle soak | 10 | `LANDED` (`5c7621ed8`) |
| 50 | `AUDIT-DOCS-AND-PUBLISH` | Independent result audit, `docs/benchmarks/` authoring, full qualification, and HITL-gated publication | 30, 40, 45 | `LANDED` (`2cc1f8a80`) |

## Next action

**Closed — historical record:** `v0.8.35` published `2026-12-08` (commit `48bd26010`, release run `47935494216`). **Remaining ladder:** none.
