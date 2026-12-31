---
title: ADR-0.8.40-1e-staged-parent-chunk-cutover
date: 2026-12-30
target_release: 0.8.40
desc: Completes Workstream B (1E) Pattern 3 parent/chunk lifecycle and scored-text separation: fixes P0 scope-wide dependency_closure vector-arm fallback, batches soft_proof/apply_soft_effects, adopts Option B2 ActuationOperationV1::ActivateStagedSource (O(1) atomic cutover, +0 top-level governed ops, unbounded chunks, zero receipts table rebuild), tunes collapse/hydrate.rs TextLedger & grouped_output.rs parity, adds opt-in/bounded MCP properties readback, preserves 1A caller-owned chunking, and keeps Pattern 5 stand-off spans parked for 1.x.
blast_radius: src/rust/crates/fathomdb-engine/src/{dependency_closure,actuation,write_commit,collapse/hydrate,erasure}.rs; src/rust/crates/{fathomdb-sdk,fathomdb-py,fathomdb-napi,fathomdb-mcp}/**; src/python/**; src/ts/**; dev/design/{actuation,retrieval,mcp-adapter/design,mcp-adapter/requirements}.md; dev/interfaces/{contracts/write-actuate,contracts/search-filter,mcp-tools}.md
status: accepted
---

# ADR-0.8.40 — `1E` staged parent/chunk atomic cutover and scored-text separation (Pattern 3)

**Status:** accepted (HITL Gate 1 `seq-460`, 2026-12-30; Ruling `G1-040-1E-STAGED-CUTOVER`; Slices `10`, `40`, `50`, `65`). Amends [`ADR-0.8.25-bounded-atomic-actuation.md`](ADR-0.8.25-bounded-atomic-actuation.md) (`#44`), [`ADR-0.8.25-dependency-lifecycle-closure.md`](ADR-0.8.25-dependency-lifecycle-closure.md) (`#45`), and [`ADR-0.8.37-group-aware-bounded-grouping.md`](ADR-0.8.37-group-aware-bounded-grouping.md) (`#107`). Preserves `1A` caller-owned structure-aware chunking and keeps Pattern 5 stand-off byte-span tables formally parked for `1.x`.

## Context

Empirical spikes [`spike-s3-1e-properties-and-chunk-lifecycle.md`](../plans/0.8.40/research/spike-s3-1e-properties-and-chunk-lifecycle.md) and [`spike-s4-1e-pattern3-vs-pattern5-crossover.md`](../plans/0.8.40/research/spike-s4-1e-pattern3-vs-pattern5-crossover.md) evaluated `1E` parent/chunk documents (`200–1,500` derived chunks per parent) on Schema `41`:

1. **P0 scope-wide dense search disabling (`dependency_closure.rs:1133-1248`):** Superseding a single parent flipped `vector_arm_requires_fallback` to `true` across the entire scope, disabling dense vector search for all unrelated records in that scope.
2. **N+1 soft-closure overhead:** `dependency_closure::soft_proof` executed `N × ROW_OWNED_PROJECTIONS` `COUNT(*)` queries and per-dependent validation loops across `200–1,500` chunks.
3. **128-op actuation ceiling:** Raising `MAX_OPERATIONS = 128` (Option B1) would require rebuilding `_fathomdb_actuation_receipts` `CHECK` constraints, whereas staging chunks as `Pending` and committing an `O(1)` atomic cutover (Option B2) supports unbounded chunk counts with `321.5 ms` cutover lock, `0 ms` post-cutover lag, and zero table rebuilds.
4. **Hydration & MCP readback friction:** `collapse/hydrate.rs` charged a `128×` `TextLedger` reservation multiplier on inline `properties` (false resource-bound hits for Pattern 3 chunks), `fathomdb-py`/`fathomdb-napi` `grouped_output.rs:130` over-reserved `2,048 B`/key on property map slots relative to real host overhead, and `fathomdb-mcp` `output.rs` omitted `properties` on `Hit`/`RecordOut`/`Target`.

## Decision

### 1. P0 `dependency_closure` Fix & Batched Soft-Closure Execution

1. Restrict `dependency_closure::vector_arm_requires_fallback` on active reads to live eligible derived owners so superseding one parent **never** disables dense vector search scope-wide, while preserving `ADR #45` fail-closed closure semantics with zero retired-v1 leakage.
2. Cache parent body hashes (`load_cached_source_body_hash`), hoist invariant source lookups out of per-chunk loops, batch `apply_soft_effects` via `EraseTargets::Many`, and replace N+1 `soft_proof` queries with a 9-query `json_each` implementation.

### 2. Option B2: `ActuationOperationV1::ActivateStagedSource` (`+0` Top-Level Governed Ops)

Adopt **`ActuationOperationV1::ActivateStagedSource`** inside the existing governed `Engine::actuate` surface (`+0` top-level governed verbs, zero `_fathomdb_actuation_receipts` rebuild, unbounded chunk counts):

1. **Strict `Pending`-only write relaxation (`write_commit.rs:783`):** Permit staging derived child chunks pointing to a `Pending` parent revision without weakening strict endpoint integrity for active writes.
2. **Revision-scoped chunk `logical_id`:** Staged v2 chunks carry revision-scoped `logical_id`s so v1 remains live and queryable with zero visibility disruption while v2 chunks stage and embed.
3. **Optional `require_embedded: bool` guard:** When set, cutover fails closed cleanly if any staged chunk for the target parent revision is not yet embedded (`0 ms` post-cutover lag when enabled).
4. **Single-transaction atomic cutover:** Inside one transaction, activate the parent revision before its staged children, apply batched `lifecycle_blob (1 -> 0)` and `active_head_count` updates, and retire v1's soft-closure dependents atomically.
5. **Parent-only receipt & erasure/GC parity:** Record only the parent revision in `_fathomdb_actuation_receipts.affected_revision_ids` (staying strictly inside the existing `256`-entry `CHECK` bound), maintain `erase_source` redaction parity, and widen `apply_soft_effects` to `state IN ('active', 'pending')` so abandoned staging batches are cleanly garbage-collected on parent erasure.

### 3. Hydration `TextLedger` Tuning, Binding Alignment & Opt-In MCP `properties` Readback

1. Tune `src/rust/crates/fathomdb-engine/src/collapse/hydrate.rs` `TextLedger` (`128× -> 8–12×` reservation factor), drop duplicate evidence accounting, and deduplicate `source_body` by `source_revision_id`.
2. Tune `fathomdb-py` and `fathomdb-napi` `grouped_output.rs:130` property-key slot reservation in lockstep from `2,048 B` -> `512 B`/key while keeping `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048` intact (updating `"Many small metadata nodes"` in `grouped_output_tests.rs:265-310` so pre-converter `> 16 MiB` refusal remains genuinely exercised, preserving the `evidence_ref` `2,048 B` upper-bound test at `:312/:313`, and adding `100`-hit Pattern 3 rich-metadata admission tests in both crates).
3. Expose opt-in, bounded `properties` readback on `fathomdb-mcp` (`Hit`, `RecordOut`, `Target`), synced with `fathomdb-mcp/tests/field_census.rs`, `dev/interfaces/mcp-tools.md`, and cross-SDK parity (`check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`).

### 4. Preserved Architectural Boundaries

- **Caller-owned chunking (`1A`):** FathomDB performs zero engine-owned fixed-window auto-chunking (`TC-2a9f89fa`); callers retain structure-aware chunking with inline `properties` (`parent_id`, byte spans, URL, breadcrumbs) separated from scored passage bodies and mapped via `pack_evidence` / `map_ce_winner_to_evidence`.
- **Pattern 5 parked for `1.x`:** Stand-off `(parent_revision, start_byte, end_byte)` tables remain formally parked for `1.x` per `spike-s4` crossover data.

## Verification

- Real-DB P0 regression tests confirming superseding a parent with derived chunks keeps dense search active for unrelated records in the same scope with zero retired-v1 leakage.
- Real-DB `ActivateStagedSource` tests at `200–1,500` chunks: `Pending`-only write guard, `require_embedded` refusal/success, atomic cutover (zero orphan v1 children on shrink/grow/replace), rollback on mid-cutover fault, `erase_source` redaction & abandoned-staging GC (`state IN ('active', 'pending')`), and `doctor data-plane-integrity` (`0` findings).
- `collapse/hydrate.rs` `TextLedger` and `fathomdb-py`/`fathomdb-napi` `512 B`/key property-slot & `EVIDENCE_REF_TOKEN_MAX_BYTES = 2_048` parity tests.
- `fathomdb-mcp` opt-in/bounded `properties` readback tests + `field_census.rs` + `check-sdk-surface-parity.py` + `check-governed-surface-pin.sh`.

## Consequences

- Multi-hundred-chunk Pattern 3 documents gain atomic, zero-lag cutover and clean metadata/body separation without adding top-level verbs or rebuilding `_fathomdb_actuation_receipts`.
- Fixing `dependency_closure::vector_arm_requires_fallback` eliminates a silent P0 dense-search degradation bug across all derived-record workloads.
