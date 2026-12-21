# FathomDB 0.8.38 release status

Baseline `origin/main` commit `d2b4a6f9278dff87dff26b3de4a806c85bf7b91e` (`seq-445` scope lock + `seq-446`). Profile: `Full`; rotation boundary: every `2` execution slices.

## Current state

<!-- BEGIN GENERATED release-state:0.8.38:status-current-state -->**Next is Slice 60 (QUALIFICATION-DOCS-AND-PREPUBLISH), NOT_STARTED.** Completed on local `dev/0.8.38` per release state: 10 (`5ac088c66`) · 20 (`2448e86a9`) · 30 (`0e8f7187c`) · 40 (`bc402abd9`) · 50 (`405695f97`) · 55 (`7123dcad3`) · 56 (`5f3d2e58f`) · 57 (`81f369fd2`) · 58 (`826e524f6`) · 58.5 (`5904daea5`) · 59 (`9f6b6c3ce`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.38:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-447`, `seq-448`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.38/prework/review-gate-1.md)). All five Gate 1 decisions are **RULED** in [`gate-1-rulings.md`](../0.8.38/prework/gate-1-rulings.md), backed by completed Phase 1 + Phase 2 empirical spikes ([`spike-a-lock-protocol.md`](../0.8.38/research/spike-a-lock-protocol.md), [`spike-b-litestream-close-ckpt.md`](../0.8.38/research/spike-b-litestream-close-ckpt.md)): dual-lockfile `G1-LOCK-PROTOCOL` (with A3/A4/A6/P4 guards) and Option 2 (`SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`) `G1-LITESTREAM-GDPR` (+ `wal_autocheckpoint = 0` on all writable connections + `stat("-wal")` health gauge).
- **Schema version:** `41` unchanged (owner-ratified `seq-447`).
- **Publication posture:** `publication_authorized: false`, `pages_publication_authorized: false`; `"newest published release"` stays `0.8.37` until authorized post-tag closeout.

## Next action

<!-- BEGIN GENERATED release-state:0.8.38:status-next-action -->**Commission Slice 60 (QUALIFICATION-DOCS-AND-PREPUBLISH)** — Public docs sync, version-pin audit, full local + AGENT_LONG + cross-OS CI qualification, and pre-publish hold awaiting owner authorization. **Remaining ladder:** 60.<!-- END GENERATED release-state:0.8.38:status-next-action -->

**Rotation boundary (`58.5` + `59` complete; ready to rotate into `60`):** Slice `58-b` (`58.5`, `5904daea5`; `fathomdb-inspector` `0.8.38` parity + `bm25f.rs` `open_readonly` fix + `91/91` `local-ci.sh` + Neon XHigh & Carbon Medium `APPROVE`, [`slice-58b/status.md`](../0.8.38/slice-58b/status.md)) and Slice `59` (`9f6b6c3ce`; `7b3fe9a3c` 9 full-gate drifts remediated + `T59-1` strict `agent-verify.sh` exit `0` + `T59-2` `AGENT_LONG=1` / release `perf_gates` `17/17` / `mkdocs --strict` / 2-core `2×8` + Inspector `6/6` + `T59-3` full Slice `57` release E2E/`50k`/`50 MiB`/`600 s` soak + `T59-4` offline experiments & `91/91` Inspector `local-ci.sh` + `T59-5` `15/15` audit + Carbon Medium `APPROVE` `0/0/0/0`, [`slice-59/carbon-review.md`](../0.8.38/slice-59/carbon-review.md), [`slice-59/status.md`](../0.8.38/slice-59/status.md)) are landed on `dev/0.8.38`, and `/mnt/data/worktrees/fathomdb-0.8.38-s58b` + `/mnt/data/worktrees/fathomdb-0.8.38-s59` are pruned. Start a fresh coordinator session pointing at `/mnt/data/worktrees/fathomdb-0.8.38` (`dev/0.8.38`) to plan, review, and execute **Slice `60` (`QUALIFICATION-DOCS-AND-PREPUBLISH`)** (`publication_authorized: false`, `pages_publication_authorized: false`).

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Author 0.8.38 ADRs, reconcile post-0.8.37 traceability, harden CI/version-pin/smoke scripts, run online security audit, and clean bounded sediment | LANDED (`5ac088c66`) |
| 20 | Cross-process Engine::open_readonly, dual-lockfile protocol (Linux/macOS/Windows), mutation-free reader isolation, and cross-OS CI wiring | LANDED (`2448e86a9`; initial `ada99d55a` + Carbon hardening `2448e86a9`) |
| 30 | Rust/Python/TS open_readonly parity, live CLI doctor safe-export, read-only fathomdb-mcp (SC-11), and Probe 3B multi-process soak | LANDED (`0e8f7187c`; impl `0522d09cf` + pin `d411cf9f3` + Carbon FIX-1 `f9c542672`) |
| 40 | Formalized Engine::backup snapshots and opt-in Litestream WAL mode reconciled with ExplicitMaintenance GDPR physical erasure | LANDED (`bc402abd9`; impl `2f3b9e8c7` + docs `953940c9a` + Carbon FIX-1 `b42a7ab17`) |
| 50 | Explicit wal_autocheckpoint and coordinated post-drain/bulk-ingest WAL checkpoint bounds safe under open_readonly and Litestream | LANDED (`405695f97`; impl `0e720955e` + Carbon FIX-1 `24b18f3b6`) |
| 55 | Pre-tag adversarial almost-escape-hunt hardening pass across multi-process locks, 2-core concurrency, backup/erasure faults, and cross-OS semantics | LANDED (`7123dcad3`; impl `c31c9d2a2` + Carbon FIX-1 `57bebda6c`; 13 defects fixed) |
| 56 | Structure-aware libFuzzer and stateful proptest/hypothesis campaigns across Stage 1 WAL/GDPR lifecycle, corrupt sidecars, MCP configs/SC-01..SC-11/JSON-RPC/sessions, and CLI/SDK boundaries, fixing verified defects | LANDED (`5f3d2e58f`; impl `75106aa05` + Carbon FIX-1 `21a70db67`; 1 defect fixed, 7 ASan fuzz + 7,950 stateful cases) |
| 57 | Black-box polyglot + full fathomdb-mcp (RO/RW/hosted stdio) E2E covering 95% everyday ingest/serve/agent workloads, Stage 1 replication + GDPR runbook, SIGKILL/2-core chaos, 3 QEMU/KVM dm-flakey power-loss cases, and sustained soak, fixing verified defects | LANDED (`81f369fd2`; impl `ad3c716ba`; 2 defects fixed, 4/4 live KVM dm-flakey, 600 s polyglot+MCP soak) |
| 58 | Remediate independent multi-reviewer 4 P1 blockers (POSIX lock drop, immutable fallback lifetime exclusion, SHM restore vs Litestream, MCP SC-06 canonicalization), 8 P2 findings, KVM mid-INFLIGHT oracle proof, and 16 incoming 0.8.35-0.8.37 audit findings (seq-451) | LANDED (`826e524f6`; `28/28` findings fixed, live `4/4` KVM mid-`INFLIGHT` + `RESTART` proof, Carbon `APPROVE` `0/0/0/2`) |
| 58.5 | Slice 58-b: Bring fathomdb-inspector to full 0.8.38 parity (Engine::open_readonly live-writer & 0555/snapshot coexistence, zero raw-FD header probe, WAL health telemetry in API/UI, live backup & fail-closed export exclusion, and Rust/browser parity proof) | LANDED (`5904daea5`; `bm25f` RO fix `10a57081b` + Inspector parity `ffec06ae9` + Neon FIX-1 `403c03fa9`; `91/91` `local-ci.sh`, Neon & Carbon `APPROVE`) |
| 59 | Post-Slice-58 full-surface testing round: full agent-verify across all 14 crates (incl. fathomdb-inspector), AGENT_LONG=1 check.sh, 2-core stress, full Slice 57 real-binary E2E/MCP/chaos/soak re-run, and full offline tests/experiments sweep, fixing any regressions via TDD | LANDED (`9f6b6c3ce`; 9 full-gate drifts fixed `7b3fe9a3c`, `T59-1`–`T59-5` PASS, Carbon `APPROVE` `0/0/0/0`) |
| 60 | Public docs sync, version-pin audit, full local + AGENT_LONG + cross-OS CI qualification, and pre-publish hold awaiting owner authorization | NOT_STARTED |
