---
title: HITL Gate 1 Rulings — FathomDB 0.8.39
status: RULED
target_release: 0.8.39
date: 2026-12-23
ledger_seq: seq-456
---

# HITL Gate 1 Rulings — FathomDB `0.8.39` (`seq-456`)

Recorded in [`dev/steward/steward-ledger.jsonl`](../../../steward/steward-ledger.jsonl) (`seq-456`) and [`dev/plans/release-state-0.8.39.json`](../../release-state-0.8.39.json) following independent `TIER_DEEP` adversarial plan review (`APPROVE` after `FIX-1`, [`review-gate-1.md`](review-gate-1.md)).

| Decision ID | Topic | Owner Ruling | Ledger Authority |
| --- | --- | --- | --- |
| `G1-RMCP-351` | `rmcp = "=3.5.1"` security advisories (`RUSTSEC-2026-0457`/`0461`/`0462`) | **Option 1 (`OPTION_1_UPGRADE_WITH_FEATURE_GUARD`):** Upgrade exact pin `=3.5.1` -> `=3.17.0` (or minimum patched `=3.9.0` if `3.17.0` introduces breaking churn) in lockstep across `fathomdb-mcp/Cargo.toml:25,59` and `fuzz/Cargo.toml:23`, verify exact stdio framing (`ledger.rs:30-46`, `edge.rs:471-525`) and full `fathomdb-mcp` regression suite, and add a manifest feature-guard test in `fathomdb-mcp/tests/manifest.rs` forbidding `auth` / `transport-streamable-http-*` / `transport-sse-*` (fall back to documented uncompiled-feature ignores only if upstream wire/schema churn exceeds Slice 10 budget). | `seq-456` |
| `G1-SPIKE-3A-AND-3B` | Empirical Spikes `3a` (Candle CPU pacing) & `3b` (Jetson Node 24/26 LTS) | **Option 1 (`CONFIRM_NODE_24_26_LTS_SLICE_52` + `INCLUDE_GATED_SLICE_53`):** Confirm `Node 24 LTS + 26 LTS` (`>=24 <25 \|\| >=26 <27`) lock in Slice `52` (Spike `3b` passed `4/4` on live Jetson Orin) AND include Spike `3a` Candle CPU pacing in dedicated Slice `53` **strictly gated on closing all 5 empirical caveats** (end-to-end exact-token-length bucketing proving literal `L2 = 0.0` / `0` flips across all 10k SQLite rows, `10k/300s` under `taskset -c 0,1,2,3`, and `mixed`-corpus anti-starvation progress via `max_consecutive_fg`) before promoting to default and formally parking `int8` ORT post-`1.5` (`1H-3`). | `seq-456` |
| `G1-SURFACE-AND-CODECS` | Schema `41`, governed surface pre-sign, `F3` wire codec & `1F` pagination | **Option 1 (`OPTION_1_CATALOG_METRICS_F3_1F`):** Keep `SCHEMA_VERSION = 41` unchanged; pre-authorize governed `metrics_snapshot()` (`+1` op / `+2` allowlist members in Slice `30`, keeping `Engine::status()` SQLite-lock-free) and governed `read.catalog()` (`+1` op / `+1` allowlist member in Slice `40`, advancing total `64 -> 66` ops and `107 -> 110` allowlist members); pre-authorize additive encode-only `FrozenReadContextV1` `0x50 0x02` framing for `F3` (`in` + bounded OR within the `468 B` remaining token headroom or digest overflow; excluding MCP `property_predicates` for `0.8.39`), pre-1.0 in-place paginated replacement of `graph.neighbors` + `complete = false` / `cte_cap = 2500` on `graph.expand` (`+0` extra governed ops), static-only zero-echo `WriteValidationError` field/reason diagnostics, and MCP `orient` adopting `read.catalog()`. | `seq-456` |
| `G1-SLICE-LADDER` | Master plan, slice ladder & Slice 10 execution | **Option 1 (`APPROVE_9_SLICE_LADDER`):** Approve the 9-slice `Full`-profile ladder (`10`, `20`, `30`, `40`, `50`, `52`, `53`, `55`, `60`) with 2-slice coordinator rotation (`10+20`, `30+40`, `50+52`, `53+55`, `60`) and the 4-commit [`slice-10/plan.md`](../slice-10/plan.md) for Session 2 execution. | `seq-456` |
| `G1-PAID-BENCHMARK-SPEND` | `EXT-P1-02` / `FOLLOWUP-01` paid API benchmark spending cap | **Authorized Hard Cap: `$25.00 USD`** covering both the Track 3 replacement campaign (`EXT-P1-02`, graph-temporal + MuSiQue) AND Track 1/2 evidence-aware rejudging/replacement (`FOLLOWUP-01`), **strictly gated** to execute ONLY after `EXT-P1-03` (shared cumulative budget authority + conservative prompt-token upper bounds) and `FOLLOWUP-02`/`03` (effective `cache_state` + raw cross-adapter scope accounting) land and pass independent `TIER_DEEP` adversarial review in Slice `20`. All other slices maintain `$0.00` spend. | `seq-456` |

## Standing Holds (Unchanged)

- **`publication_authorized`:** `false`
- **`pages_publication_authorized`:** `false`
- **`newest published release` / `dev/platform-capabilities.json`:** `0.8.38`
- **CUDA `13.0` dual-artifact lanes:** Deferred to January 2027 (`seq-445` `3c`; `ADR-0.8.28` CUDA `12.6` floor unchanged).
