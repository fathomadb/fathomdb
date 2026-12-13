---
title: 0.8.37 Gate 1 owner rulings
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Gate 1 owner rulings

The append-only ledger is authoritative. Explicit owner answers were recorded
verbatim through ledgerwrite; this index cites their sources rather than creating
a second copy of the rulings.

| Answer | Ledger authority | Closes |
| --- | --- | --- |
| R0 | `dev/steward/steward-ledger.jsonl` seq-419 | H1-H4 package and seven-slice scope |
| R1 | `dev/steward/steward-ledger.jsonl` seq-420 | H1/H5 Candle blocker-versus-target distinction |
| R2 | `dev/steward/steward-ledger.jsonl` seq-421 | H4 compatible profile/query-input boundary |
| R3 | `dev/steward/steward-ledger.jsonl` seq-422 | H5 no-answer operating guardrail |
| R4 | `dev/steward/steward-ledger.jsonl` seq-423 | H5 baseline-derived ceilings and hard-SLO question |

H1-H5 and R0-R4 are closed. Priority seq-418 remains closed. Do not re-ask these
choices or reopen them from historical analysis. Gate 2 plan/manifests are next;
publication remains a distinct explicit owner decision. No feature code or
benchmark/model run is commissioned by recording these rulings.
