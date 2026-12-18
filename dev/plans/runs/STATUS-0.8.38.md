# FathomDB 0.8.38 release status

Baseline `origin/main` commit `d2b4a6f9278dff87dff26b3de4a806c85bf7b91e` (`seq-445` scope lock + `seq-446`). Profile: `Full`; rotation boundary: every `2` execution slices.

## Current state

<!-- BEGIN GENERATED release-state:0.8.38:status-current-state -->**Next is Slice 10 (BASELINE-ADRS-AND-HYGIENE), NOT_STARTED.** Completed on local `dev/0.8.38` per release state: no slices — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.38:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-447`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.38/prework/review-gate-1.md)). Owner rulings recorded in [`gate-1-rulings.md`](../0.8.38/prework/gate-1-rulings.md): `G1-API-AND-ERROR`, `G1-SCHEMA-AND-CATALOG`, and `G1-LADDER-APPROVAL` are **RULED**; `G1-LOCK-PROTOCOL` (**Spike A**) and `G1-LITESTREAM-GDPR` (**Spike B**) are gated on internet research, technical spikes, and adversarial tests prior to ADR lock.
- **Schema version:** `41` unchanged (owner-ratified `seq-447`).
- **Publication posture:** `publication_authorized: false`, `pages_publication_authorized: false`; `"newest published release"` stays `0.8.37` until authorized post-tag closeout.

## Next action

<!-- BEGIN GENERATED release-state:0.8.38:status-next-action -->**Commission Slice 10 (BASELINE-ADRS-AND-HYGIENE)** — Author 0.8.38 ADRs, reconcile post-0.8.37 traceability, harden CI/version-pin/smoke scripts, run online security audit, and clean bounded sediment. **Remaining ladder:** 10 → 20 → 30 → 40 → 50 → 55 → 60.<!-- END GENERATED release-state:0.8.38:status-next-action -->

**Spike hold (`seq-447`):** Complete owner-mandated **Spike A** (`G1-LOCK-PROTOCOL` internet research + prototype + adversarial test) and **Spike B** (`G1-LITESTREAM-GDPR` Option 1 vs. Option 2 `NO_CKPT_ON_CLOSE` comparative test + risk analysis) and obtain owner lock before finalizing Slice `10` ADRs or starting Slice `20`.

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Author 0.8.38 ADRs, reconcile post-0.8.37 traceability, harden CI/version-pin/smoke scripts, run online security audit, and clean bounded sediment | NOT_STARTED |
| 20 | Cross-process Engine::open_readonly, dual-lockfile protocol (Linux/macOS/Windows), mutation-free reader isolation, and cross-OS CI wiring | NOT_STARTED |
| 30 | Rust/Python/TS open_readonly parity, live CLI doctor safe-export, read-only fathomdb-mcp (SC-11), and Probe 3B multi-process soak | NOT_STARTED |
| 40 | Formalized Engine::backup snapshots and opt-in Litestream WAL mode reconciled with ExplicitMaintenance GDPR physical erasure | NOT_STARTED |
| 50 | Explicit wal_autocheckpoint and coordinated post-drain/bulk-ingest WAL checkpoint bounds safe under open_readonly and Litestream | NOT_STARTED |
| 55 | Pre-tag adversarial almost-escape-hunt hardening pass across multi-process locks, 2-core concurrency, backup/erasure faults, and cross-OS semantics | NOT_STARTED |
| 60 | Public docs sync, version-pin audit, full local + AGENT_LONG + cross-OS CI qualification, and pre-publish hold awaiting owner authorization | NOT_STARTED |
