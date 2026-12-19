# FathomDB 0.8.38 release status

Baseline `origin/main` commit `d2b4a6f9278dff87dff26b3de4a806c85bf7b91e` (`seq-445` scope lock + `seq-446`). Profile: `Full`; rotation boundary: every `2` execution slices.

## Current state

<!-- BEGIN GENERATED release-state:0.8.38:status-current-state -->**Next is Slice 30 (SDK-CLI-MCP-READONLY-PARITY), NOT_STARTED.** Completed on local `dev/0.8.38` per release state: 10 (`5ac088c66`) · 20 (`2448e86a9`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.38:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-447`, `seq-448`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.38/prework/review-gate-1.md)). All five Gate 1 decisions are **RULED** in [`gate-1-rulings.md`](../0.8.38/prework/gate-1-rulings.md), backed by completed Phase 1 + Phase 2 empirical spikes ([`spike-a-lock-protocol.md`](../0.8.38/research/spike-a-lock-protocol.md), [`spike-b-litestream-close-ckpt.md`](../0.8.38/research/spike-b-litestream-close-ckpt.md)): dual-lockfile `G1-LOCK-PROTOCOL` (with A3/A4/A6/P4 guards) and Option 2 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`) `G1-LITESTREAM-GDPR` (+ `wal_autocheckpoint = 0` on all writable connections + `stat("-wal")` health gauge).
- **Schema version:** `41` unchanged (owner-ratified `seq-447`).
- **Publication posture:** `publication_authorized: false`, `pages_publication_authorized: false`; `"newest published release"` stays `0.8.37` until authorized post-tag closeout.

## Next action

<!-- BEGIN GENERATED release-state:0.8.38:status-next-action -->**Commission Slice 30 (SDK-CLI-MCP-READONLY-PARITY)** — Rust/Python/TS open_readonly parity, live CLI doctor safe-export, read-only fathomdb-mcp (SC-11), and Probe 3B multi-process soak. **Remaining ladder:** 30 → 40 → 50 → 55 → 60.<!-- END GENERATED release-state:0.8.38:status-next-action -->

**Rotation boundary (`10 + 20` + Carbon Medium hardening complete):** Slice `10` (`5ac088c66`) and Slice `20` (`ada99d55a` + Carbon Medium hardening pass `2448e86a9`, [`carbon-review.md`](../0.8.38/slice-20/carbon-review.md), `APPROVE` `0/0/0/0`) are landed on `dev/0.8.38`. Start a fresh coordinator session pointing at `/mnt/data/worktrees/fathomdb-0.8.38` (`dev/0.8.38`) to execute **Slices `30 + 40`** (`SDK-CLI-MCP-READONLY-PARITY` and `STAGE1-REPLICATION-AND-GDPR`) in isolated `/mnt/data/worktrees/fathomdb-0.8.38-s30` and `...-s40` worktrees, rotating again after `30 + 40`.

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Author 0.8.38 ADRs, reconcile post-0.8.37 traceability, harden CI/version-pin/smoke scripts, run online security audit, and clean bounded sediment | LANDED (`5ac088c66`) |
| 20 | Cross-process Engine::open_readonly, dual-lockfile protocol (Linux/macOS/Windows), mutation-free reader isolation, and cross-OS CI wiring | LANDED (`2448e86a9`; initial `ada99d55a` + Carbon hardening `2448e86a9`) |
| 30 | Rust/Python/TS open_readonly parity, live CLI doctor safe-export, read-only fathomdb-mcp (SC-11), and Probe 3B multi-process soak | NOT_STARTED |
| 40 | Formalized Engine::backup snapshots and opt-in Litestream WAL mode reconciled with ExplicitMaintenance GDPR physical erasure | NOT_STARTED |
| 50 | Explicit wal_autocheckpoint and coordinated post-drain/bulk-ingest WAL checkpoint bounds safe under open_readonly and Litestream | NOT_STARTED |
| 55 | Pre-tag adversarial almost-escape-hunt hardening pass across multi-process locks, 2-core concurrency, backup/erasure faults, and cross-OS semantics | NOT_STARTED |
| 60 | Public docs sync, version-pin audit, full local + AGENT_LONG + cross-OS CI qualification, and pre-publish hold awaiting owner authorization | NOT_STARTED |
