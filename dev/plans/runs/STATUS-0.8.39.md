# FathomDB 0.8.39 release status

Baseline `origin/main` commit `f5edfd54879199138d5c419c513d983e0263022e`. Profile: `Full`; rotation boundary: every `2` execution slices (`10+20`, `30+40`, `50+52`, `53+55`, `60`).

## Current state

<!-- BEGIN GENERATED release-state:0.8.39:status-current-state -->**Next is Slice 64 (MCP-F3-PREDICATES-AND-PARITY), NOT_STARTED.** Completed on local `dev/0.8.39` per release state: 10 (`5993806ba`) · 20 (`69c378556`) · 30 (`dfa54ea1c`) · 40 (`a50e955a4`) · 50 (`8cdfd90b7`) · 52 (`5ee58f9ed`) · 53 (`0f3d678e1`) · 60 (`ce1818601`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.39:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-456`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.39/prework/review-gate-1.md)). All five Gate 1 decisions are **RULED** in [`gate-1-rulings.md`](../0.8.39/prework/gate-1-rulings.md), backed by empirical Spikes `3a` & `3b` ([`spike-3a-candle-cpu-batching.md`](../0.8.39/research/spike-3a-candle-cpu-batching.md), [`spike-3b-jetson-node-lts.md`](../0.8.39/research/spike-3b-jetson-node-lts.md)) and the per-release CUDA version review ([`cuda-version-adoption.md`](../0.8.39/research/cuda-version-adoption.md)).
- **Schema version:** `41` unchanged (owner-ratified `seq-456`; zero DDL/migrations).
- **Paid benchmark ceiling:** Hard cap `$25.00 USD` authorized (`seq-456`) for `EXT-P1-02` (Track 3) + `FOLLOWUP-01` (Track 1/2), strictly gated after `EXT-P1-03` + `FOLLOWUP-02`/`03` land and pass independent adversarial review in Slice `20`; all other slices remain `$0.00`.
- **Publication posture:** `HELD` (`publication_authorized: false`, `pages_publication_authorized: false`); `"newest published release"` and `dev/platform-capabilities.json` remain at `0.8.38` until explicit owner `$release-publish-gate` authorization.

## Next action

<!-- BEGIN GENERATED release-state:0.8.39:status-next-action -->**Commission Slice 64 (MCP-F3-PREDICATES-AND-PARITY)** — Amend ADR #111 s4.4 per seq-457 to expose bounded F3 predicates on MCP search & expand (validation, ledger byte accounting, continuation hash, fail-closed collapse ceiling), opt-in TraceOut timings_ms/graph_frontier, static WriteValidation ToolError diagnostics, field_census/mcp-tools updates, and mcp-stdio-smoke --with-fixture. **Remaining ladder:** 64 → 68 → 72 → 75 → 80.<!-- END GENERATED release-state:0.8.39:status-next-action -->

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Resolve Rust security advisories (`serde_json`, `url`, `webpki-roots`, `rustix`, `rmcp` upgrade + feature guard), harden `security-audit.yml` and `ci.yml` reruns, wire local pre-CI parity/preflight/`check.sh` fixes, land `0.8.39` ADRs (`#110`–`#115`), and clean bounded doc/cruft drift | NOT_STARTED |
| 20 | Remediate all 8 items in `remediation-backlog-0.8.35-0.8.38.md` (`EXT-P2-03`, `EXT-P1-03`, `EXT-P2-06`, `EXT-P2-02`, `FOLLOWUP-02`, `FOLLOWUP-03`, `FOLLOWUP-01`, `EXT-P1-02`) with TDD RED->GREEN, 8-row closeout matrix, and gated `<= $25` USD replacement benchmark campaign | NOT_STARTED |
| 30 | Implement `PR-14` / Item 8 (`ADR #110`): lock-free counters/24-bucket histograms, `QueryTrace.timings_ms` + `GraphFrontierStats`, governed `metrics_snapshot()`, `errors_by_code` Py/TS parity, `is_retryable()`/`WriteValidationError` diagnostics, and SDK lifecycle polish gated by matched latency benchmarks | NOT_STARTED |
| 40 | Implement governed `read.catalog()` (`ADR #112`, MCP `orient` adoption) and `F3` `PropertyPredicate` `in` + bounded OR (`ADR #111`, additive `FrozenReadContextV1` `0x50 0x02` framing, Path A pushdown/preselection, SQL parity across read/search/`graph.expand`, Rust/Py/TS parity, fuzz extensions) | NOT_STARTED |
| 50 | Implement `1F` 50-neighbor graph truncation truthfulness and bounded cursor pagination across `graph.expand` (including `cte_cap=2500` and codec `complete=false`) and `graph.neighbors` (in-place pre-1.0 replacement) with MCP `expand` parity | NOT_STARTED |
| 52 | Implement `PR-10` / Spike `3b` (`ADR #114`): switch to Node `24 LTS + 26 LTS` window across `src/ts/package.json` and CI/release/Tegra workflows, reconcile `npm` pin skew, and attach 5-target prebuilt `fathomdb` CLI binaries + SHA-256 checksums to GitHub Releases | NOT_STARTED |
| 53 | Implement Spike `3a` Candle CPU micro-batch + foreground-yield pacing (`ADR #115`, gated on exact-token-length `L2=0.0`, 4-core `taskset` `10k/300s`, and anti-starvation proof before default promotion & `1H-3` ORT parking) and execute real CLI/MCP/Inspector downstream consumer verification | NOT_STARTED |
| 55 | Pre-tag adversarial `$almost-escape-hunt` hardening pass across new `0.8.39` surfaces, 2-core constrained concurrency, local Windows VM, RTX 3090, Jetson Orin, and bounded fuzz runs, fixing all verified defects via TDD | NOT_STARTED |
| 60 | Public docs sync, version-pin audit, full clean-tree qualification (local, `AGENT_LONG`, low-core, Windows VM, RTX 3090, Jetson, hosted 5-platform `ci.yml`, CodeQL, `security-audit`), Trusted Publisher preflight, and pre-publish hold awaiting owner authorization | NOT_STARTED |
