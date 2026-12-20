# FathomDB 0.8.38 release status

Baseline `origin/main` commit `d2b4a6f9278dff87dff26b3de4a806c85bf7b91e` (`seq-445` scope lock + `seq-446`). Profile: `Full`; rotation boundary: every `2` execution slices.

## Current state

<!-- BEGIN GENERATED release-state:0.8.38:status-current-state -->**Next is Slice 56 (FUZZ-AND-STATEFUL-MODEL-TESTING), NOT_STARTED.** Completed on local `dev/0.8.38` per release state: 10 (`5ac088c66`) · 20 (`2448e86a9`) · 30 (`0e8f7187c`) · 40 (`bc402abd9`) · 50 (`405695f97`) · 55 (`7123dcad3`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.38:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-447`, `seq-448`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.38/prework/review-gate-1.md)). All five Gate 1 decisions are **RULED** in [`gate-1-rulings.md`](../0.8.38/prework/gate-1-rulings.md), backed by completed Phase 1 + Phase 2 empirical spikes ([`spike-a-lock-protocol.md`](../0.8.38/research/spike-a-lock-protocol.md), [`spike-b-litestream-close-ckpt.md`](../0.8.38/research/spike-b-litestream-close-ckpt.md)): dual-lockfile `G1-LOCK-PROTOCOL` (with A3/A4/A6/P4 guards) and Option 2 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`) `G1-LITESTREAM-GDPR` (+ `wal_autocheckpoint = 0` on all writable connections + `stat("-wal")` health gauge).
- **Schema version:** `41` unchanged (owner-ratified `seq-447`).
- **Publication posture:** `publication_authorized: false`, `pages_publication_authorized: false`; `"newest published release"` stays `0.8.37` until authorized post-tag closeout.

## Next action

<!-- BEGIN GENERATED release-state:0.8.38:status-next-action -->**Commission Slice 56 (FUZZ-AND-STATEFUL-MODEL-TESTING)** — Structure-aware libFuzzer and stateful proptest/hypothesis campaigns across Stage 1 WAL/GDPR lifecycle, corrupt sidecars, MCP configs/SC-01..SC-11/JSON-RPC/sessions, and CLI/SDK boundaries, fixing verified defects. **Remaining ladder:** 56 → 57 → 60.<!-- END GENERATED release-state:0.8.38:status-next-action -->

**Rotation boundary (`50 + 55` complete; ready to rotate into `56 + 57`):** Slice `50` (`405695f97`; impl `0e720955e` + Carbon `FIX-1` `24b18f3b6`, [`carbon-review.md`](../0.8.38/slice-50/carbon-review.md), `APPROVE` `0/0/0/0`) and Slice `55` (`7123dcad3`; impl `c31c9d2a2` + Carbon `FIX-1` `57bebda6c`, `13` verified defects fixed, [`carbon-review.md`](../0.8.38/slice-55/carbon-review.md), `APPROVE` `0/0/0/0`) are landed on `dev/0.8.38`, and [`memex-consumer-test-plan.md`](../0.8.38/memex-consumer-test-plan.md) is integrated into Slices `55`–`60`. Start a fresh coordinator session pointing at `/mnt/data/worktrees/fathomdb-0.8.38` (`dev/0.8.38`) to execute **Slices `56 + 57`** (`FUZZ-AND-STATEFUL-MODEL-TESTING` and `REAL-WORLD-E2E-CHAOS-SOAK`) in isolated `/mnt/data/worktrees/fathomdb-0.8.38-s56` and `...-s57` worktrees, then rotate once more before Slice `60`.

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Author 0.8.38 ADRs, reconcile post-0.8.37 traceability, harden CI/version-pin/smoke scripts, run online security audit, and clean bounded sediment | LANDED (`5ac088c66`) |
| 20 | Cross-process Engine::open_readonly, dual-lockfile protocol (Linux/macOS/Windows), mutation-free reader isolation, and cross-OS CI wiring | LANDED (`2448e86a9`; initial `ada99d55a` + Carbon hardening `2448e86a9`) |
| 30 | Rust/Python/TS open_readonly parity, live CLI doctor safe-export, read-only fathomdb-mcp (SC-11), and Probe 3B multi-process soak | LANDED (`0e8f7187c`; impl `0522d09cf` + pin `d411cf9f3` + Carbon FIX-1 `f9c542672`) |
| 40 | Formalized Engine::backup snapshots and opt-in Litestream WAL mode reconciled with ExplicitMaintenance GDPR physical erasure | LANDED (`bc402abd9`; impl `2f3b9e8c7` + docs `953940c9a` + Carbon FIX-1 `b42a7ab17`) |
| 50 | Explicit wal_autocheckpoint and coordinated post-drain/bulk-ingest WAL checkpoint bounds safe under open_readonly and Litestream | LANDED (`405695f97`; impl `0e720955e` + Carbon FIX-1 `24b18f3b6`) |
| 55 | Pre-tag adversarial almost-escape-hunt hardening pass across multi-process locks, 2-core concurrency, backup/erasure faults, and cross-OS semantics | LANDED (`7123dcad3`; impl `c31c9d2a2` + Carbon FIX-1 `57bebda6c`; 13 defects fixed) |
| 56 | Structure-aware libFuzzer and stateful proptest/hypothesis campaigns across Stage 1 WAL/GDPR lifecycle, corrupt sidecars, MCP configs/SC-01..SC-11/JSON-RPC/sessions, and CLI/SDK boundaries, fixing verified defects | NOT_STARTED |
| 57 | Black-box polyglot + full fathomdb-mcp (RO/RW/hosted stdio) E2E covering 95% everyday ingest/serve/agent workloads, Stage 1 replication + GDPR runbook, SIGKILL/2-core chaos, 3 QEMU/KVM dm-flakey power-loss cases, and sustained soak, fixing verified defects | NOT_STARTED |
| 60 | Public docs sync, version-pin audit, full local + AGENT_LONG + cross-OS CI qualification, and pre-publish hold awaiting owner authorization | NOT_STARTED |
