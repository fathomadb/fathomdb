# FathomDB 0.8.39 release status

Baseline `origin/main` commit `f5edfd54879199138d5c419c513d983e0263022e`. Profile: `Full`; amended 13-slice ladder (`seq-457`); rotation boundary: every `2` execution slices.

## Current state

<!-- BEGIN GENERATED release-state:0.8.39:status-current-state -->**Next is Slice 80 (QUALIFICATION-DOCS-AND-PREPUBLISH), PREP_COMPLETE_PUBLISH_HELD.** Completed on local `dev/0.8.39` per release state: 10 (`5993806ba`) · 20 (`69c378556`) · 30 (`dfa54ea1c`) · 40 (`a50e955a4`) · 50 (`8cdfd90b7`) · 52 (`5ee58f9ed`) · 53 (`0f3d678e1`) · 60 (`ce1818601`) · 64 (`6f027200e`) · 68 (`2c13fd9e1`) · 72 (`3246ca3b9`) · 75 (`c8a3ebffc`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.39:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-456`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.39/prework/review-gate-1.md)). All five Gate 1 decisions are **RULED** in [`gate-1-rulings.md`](../0.8.39/prework/gate-1-rulings.md), backed by empirical Spikes `3a` & `3b` ([`spike-3a-candle-cpu-batching.md`](../0.8.39/research/spike-3a-candle-cpu-batching.md), [`spike-3b-jetson-node-lts.md`](../0.8.39/research/spike-3b-jetson-node-lts.md)) and the per-release CUDA version review ([`cuda-version-adoption.md`](../0.8.39/research/cuda-version-adoption.md)).
- **Schema version:** `41` unchanged (owner-ratified `seq-456`; zero DDL/migrations).
- **Paid benchmark ceiling:** Hard cap `$25.00 USD` authorized (`seq-456`) for `EXT-P1-02` (Track 3) + `FOLLOWUP-01` (Track 1/2), strictly gated after `EXT-P1-03` + `FOLLOWUP-02`/`03` land and pass independent adversarial review in Slice `20`; all other slices remain `$0.00`.
- **Publication posture:** `HELD` (`publication_authorized: false`, `pages_publication_authorized: false`); `"newest published release"` and `dev/platform-capabilities.json` remain at `0.8.38` until explicit owner `$release-publish-gate` authorization.

## Next action

<!-- BEGIN GENERATED release-state:0.8.39:status-next-action -->**Await explicit publication authorization for Slice 80 (QUALIFICATION-DOCS-AND-PREPUBLISH)** — Public docs sync, version-pin audit, full clean-tree qualification (local, AGENT_LONG, low-core, Windows VM, RTX 3090, Jetson, hosted 5-platform ci.yml, CodeQL, security-audit), Trusted Publisher preflight, and pre-publish hold awaiting owner authorization. **Remaining ladder:** 80.<!-- END GENERATED release-state:0.8.39:status-next-action -->

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Resolve Rust security advisories (`serde_json`, `url`, `webpki-roots`, `rustix`, `rmcp` upgrade + feature guard), harden `security-audit.yml` and `ci.yml` reruns, wire local pre-CI parity/preflight/`check.sh` fixes, land `0.8.39` ADRs (`#110`–`#115`), and clean bounded doc/cruft drift | LANDED (`5993806ba`) |
| 20 | Remediate all 8 items in `remediation-backlog-0.8.35-0.8.38.md` (`EXT-P2-03`, `EXT-P1-03`, `EXT-P2-06`, `EXT-P2-02`, `FOLLOWUP-02`, `FOLLOWUP-03`, `FOLLOWUP-01`, `EXT-P1-02`) with TDD RED->GREEN, 8-row closeout matrix, and `$0.00` spent | LANDED (`69c378556`) |
| 30 | Implement `PR-14` / Item 8 (`ADR #110`): lock-free counters/24-bucket histograms, `QueryTrace.timings_ms` + `GraphFrontierStats`, governed `metrics_snapshot()`, `errors_by_code` Py/TS parity, `is_retryable()`/`WriteValidationError` diagnostics, and SDK lifecycle polish gated by matched latency benchmarks | LANDED (`dfa54ea1c`) |
| 40 | Implement governed `read.catalog()` (`ADR #112`, MCP `orient` adoption) and `F3` `PropertyPredicate` `in` + bounded OR (`ADR #111`, additive `FrozenReadContextV1` `0x50 0x02` framing, Path A pushdown/preselection, SQL parity across read/search/`graph.expand`, Rust/Py/TS parity, fuzz extensions) | LANDED (`a50e955a4`) |
| 50 | Implement `1F` 50-neighbor graph truncation truthfulness and bounded cursor pagination across `graph.expand` (including `cte_cap=2500` and codec `complete=false`) and `graph.neighbors` (in-place pre-1.0 replacement) with MCP `expand` parity | LANDED (`8cdfd90b7`) |
| 52 | Implement `PR-10` / Spike `3b` (`ADR #114`): switch to Node `24 LTS + 26 LTS` window across `src/ts/package.json` and CI/release/Tegra workflows, reconcile `npm` pin skew, and attach 5-target prebuilt `fathomdb` CLI binaries + SHA-256 checksums to GitHub Releases | LANDED (`5ee58f9ed`) |
| 53 | Implement Spike `3a` Candle CPU micro-batch + foreground-yield pacing (`ADR #115`, fail-closed opt-in `enabled = false`, `PART A: DEFERRED`, `1H-3` unparked) and execute real CLI/MCP/Inspector downstream consumer verification | LANDED (`0f3d678e1`) |
| 60 | Single-source `EngineError` category/retryability in `fathomdb-engine`, `fathomdb doctor catalog` & `doctor metrics` (`open_readonly`), structured JSON error keys, `ADR-0.6.0-cli-scope` & `cli.md` updates, and CLI smoke coverage | LANDED (`ce1818601`) |
| 64 | Amend `ADR #111` §4.4 (`seq-457`) to expose bounded `F3` predicates on MCP `search` & `expand`, opt-in `TraceOut` `timings_ms`/`graph_frontier`, static `WriteValidation` `ToolError` diagnostics, `orient(include_schema)`, and `mcp-stdio-smoke --with-fixture` | LANDED (`6f027200e`) |
| 68 | Bring `fathomdb-inspector` (`0.3.0`) up to `0.8.39` engine parity: `1F` graph pagination UI, lexical/serving `F3` predicates & `timings_ms`/`graph_frontier`, read-only `metrics` op & telemetry UI panel under Landlock/seccomp/CSP, and `parity-0839.mjs` Playwright smoke | LANDED (`2c13fd9e1`) |
| 72 | Add pure-language `HistogramSnapshot.percentile_upper_us(p)` in Python & TS, bring `registry-python.py` / `registry-node.mjs` / `installed-graph-evidence.mts` to `0.8.39` smoke parity, clear Slice `30` test tightenings, and sync `cross-cutting-change-checklist.md` counts | LANDED (`3246ca3b9`) |
| 75 | Pre-tag adversarial `$almost-escape-hunt` hardening pass (`DEF-S75-01`/`02`, `CAR-1..5`, `1,143,859` fuzz runs, 2-core concurrency, RTX 3090 `CUDA 12.6`) | LANDED (`c8a3ebffc`) |
| 80 | Public docs sync, version-pin audit, full clean-tree qualification (local, `AGENT_LONG`, low-core, Windows VM, RTX 3090, Jetson, hosted 5-platform `ci.yml`, CodeQL, `security-audit`), Trusted Publisher preflight, and pre-publish hold awaiting owner authorization | PREP_COMPLETE_PUBLISH_HELD (`a60319c79`) |
