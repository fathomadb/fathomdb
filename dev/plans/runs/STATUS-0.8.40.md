# FathomDB 0.8.40 release status

Baseline `origin/main` commit `3dea3dff9c77840e91dc97a5d4a832ff6a90d01c`. Profile: `Full`; strictly serialized 7-slice ladder (`seq-460`); rotation boundary: after Prework/Gate 1, after `10+20`, after `30+40`, after `50+65`, and before Slice `70` / publication.

## Current state

<!-- BEGIN GENERATED release-state:0.8.40:status-current-state -->**Next is Slice 70 (DOCS-QUALIFICATION-AND-PREPUBLISH), NOT_STARTED.** Completed on local `dev/0.8.40` per release state: 10 (`d211548df`) · 20 (`351807569`) · 30 (`6dcc7bd26`) · 40 (`51ef0046d`) · 50 (`c7373b86c`) · 65 (`0580a61c8`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.40:status-current-state -->

- **Prework (`Slices 0–9`) & Gate 1 (`seq-460`):** Complete and independently reviewed (`APPROVE` after `FIX-1`, [`review-gate-1.md`](../0.8.40/prework/review-gate-1.md)). All five Gate 1 decisions are **RULED** (Option A across all 5, plus owner mandates on settings->behavior documentation clarity and watermarked `status()` happy-path/failure-mode unit + E2E reliability/performance testing) in [`gate-1-rulings.md`](../0.8.40/prework/gate-1-rulings.md), backed by four `$0.00` offline empirical spikes ([`spike-s1`](../0.8.40/research/spike-s1-superseded-vectors.md), [`spike-s2`](../0.8.40/research/spike-s2-100k-1m-scale-profile.md), [`spike-s3`](../0.8.40/research/spike-s3-1e-properties-and-chunk-lifecycle.md), [`spike-s4`](../0.8.40/research/spike-s4-1e-pattern3-vs-pattern5-crossover.md)) and the per-release CUDA review ([`cuda-version-adoption.md`](../0.8.40/research/cuda-version-adoption.md)).
- **Schema version:** Candidate `42` (one clean additive `41 -> 42` migration in Slice `10` `W10-3`; `origin/main` remains at `41`).
- **CUDA & Non-Goals:** CUDA `12.6` unchanged (`ADR-0.8.28`); `1G` Public OSS / MkDocs overhaul postponed to `0.8.41`; `$0.00` paid API spend ceiling.
- **Publication posture:** `HELD` (`publication_authorized: false`, `pages_publication_authorized: false`, `"newest published release": "0.8.39"`, `dev/platform-capabilities.json` at `0.8.39`).

## Next action

<!-- BEGIN GENERATED release-state:0.8.40:status-next-action -->**Commission Slice 70 (DOCS-QUALIFICATION-AND-PREPUBLISH)** — Axis W 0.8.40 bump, CHANGELOG/release notes, clear discoverable public Configuration & Behavior Reference (settings->behavior), version-pin & doc-truth audits, parallel clean-tree local + hosted 5-platform ci.yml + Windows VM + Trusted Publisher preflight, and pre-publish hold. **Remaining ladder:** 70.<!-- END GENERATED release-state:0.8.40:status-next-action -->

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Land `W10-1` baseline hygiene (CI/workflow pins, `dev/` pruning under 750 cap, `0.8.39` doc-lag fixes, `0.8.40` REQs/ACs), `W10-2` ADRs `#116`–`#118`, and `W10-3` additive Schema `41 -> 42` migration (with `erasure.rs` 4-arm rewrite, atomic `declaration_digest` sync, and golden Schema `41` fixture) | LANDED (`d211548df`) |
| 20 | Implement `ADR #116`: `grouped.rs` P0 recall & `100k` off-by-one fixes, default-on `P3` unchanged-body vector reuse (5 edge guards), opt-in `P2` `VectorRetentionMode::ActiveOnly` + lifted-cap chunk compaction + `secure_delete` zeroing + `logical-export/v2` & `doctor` parity, `P1` `active_head_count` zone map, and batched `backfill_node_vector_attrs` | LANDED (`351807569`) |
| 30 | Implement `ADR #117`: `UNION ALL` + `INDEXED BY` graph traversals, bounded iterative Rust BFS, covering-index `graph.expand` keyset pushdown, `doctor` + `check_integrity(full=true)` streaming provenance check + watermarked `status()` with exhaustive happy-path/failure-mode unit & E2E reliability/perf tests, and streaming Day-2 ops | LANDED (`6dcc7bd26`) |
| 40 | Implement `ADR #118` (Pattern 3 completion): `dependency_closure` P0 vector-arm fallback fix, cached parent body hash + batched soft closure, `ActuationOperationV1::ActivateStagedSource` `O(1)`-op atomic cutover with `require_embedded` & abandoned-staging GC, and `TextLedger` + Py/NAPI `grouped_output` budget alignment | LANDED (`51ef0046d`) |
| 50 | Bring Rust/Py/TS SDKs, `fathomdb-mcp` (opt-in bounded `properties` + `ActivateStagedSource`), `fathomdb-cli` (`migrate 42`, `compact` chunks, `doctor` provenance/active-only), `fathomdb-inspector` (Schema `42` + `parity-0840` Playwright), governed pins, and interface settings->behavior tables to `0.8.40` parity | LANDED (`c7373b86c`) |
| 65 | Execute `$almost-escape-hunt` adversarial pass, `AGENT_LONG=1` `100k`/`1M`/`100k` scale & watermarked `status` E2E reliability/perf qual, `1M`-superseded compaction/GDPR soak, `1,500`-chunk cutover crash soak, bounded `libFuzzer` runs, 2-core low-core stress, RTX 3090 CUDA `12.6`, and scoped `dm-flakey` WAL checks | LANDED (`0580a61c8`) |
| 70 | Axis W `0.8.40` bump, `CHANGELOG`/release notes, clear discoverable public Configuration & Behavior Reference (settings->behavior), version-pin & doc-truth audits, parallel clean-tree local + hosted 5-platform `ci.yml` + Windows VM + Trusted Publisher preflight, and pre-publish hold | NOT_STARTED |
