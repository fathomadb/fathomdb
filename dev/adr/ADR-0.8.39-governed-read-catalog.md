---
title: ADR-0.8.39-governed-read-catalog
date: 2026-12-23
target_release: 0.8.39
desc: Governed read.catalog() (+1 op / +1 allowlist member, single shared spelling; 65 -> 66 ops / 109 -> 110 allowlist members in Slice 40), reusing Inspector CatalogBudget bounded/truthful/D01-nondisclosure semantics on deferred reader transactions compatible with Engine::open_readonly, and MCP orient adoption clearing not_in_this_release ["kinds","counts"].
blast_radius: src/rust/crates/fathomdb-engine/src/{read,catalog,lib}.rs; src/rust/crates/{fathomdb-sdk,fathomdb-py,fathomdb-napi,fathomdb-mcp}/**; src/python/**; src/ts/**; src/conformance/**; scripts/governed-surface-pin.json; dev/interfaces/{rust,rust-sdk,python,typescript,mcp,mcp-tools}.md
status: accepted
---

# ADR-0.8.39 — Governed `read.catalog()` introspection

**Status:** accepted (HITL Gate 1 `seq-456`, 2026-12-23; Slice `40`). Extends [`ADR-0.8.0-supersede-five-verb-surface-cap.md`](ADR-0.8.0-supersede-five-verb-surface-cap.md) (`#35`), [`ADR-0.8.32-caller-scope-isolation.md`](ADR-0.8.32-caller-scope-isolation.md) (`#102`), and [`ADR-0.8.38-cross-process-readonly-lock-coexistence.md`](ADR-0.8.38-cross-process-readonly-lock-coexistence.md) (`#108`).

## Context

Callers and coding agents opening an unfamiliar FathomDB store lack a single governed, bounded, scope-isolated metadata read reporting what node kinds, counts, operational collections, declared projections, and embedder readiness exist in the store. In `fathomdb-mcp`, `orient` currently advertises `not_in_this_release: ["verdict", "kinds", "counts"]` (`dev/interfaces/mcp-tools.md:74`).

Meanwhile, `fathomdb-inspector` already ships a proven, bounded, truthfulness-flagged catalog scan (`CatalogBudget`, `src/inspector/src/storage.rs:976-1033`) with item limits, byte budgets, deadlines, and `erasure_pending_redaction` payload redaction. Promoting that contract into the governed engine API eliminates duplicated ad-hoc introspection queries while strictly preserving `ScopePolicy` nondisclosure (`D01`), `Engine::open_readonly` compatibility, and `SCHEMA_VERSION = 41`.

## Decision

### 1. Governed Operation & Single Shared Spelling (`seq-456`)

1. Add **`read.catalog()`** across Rust (`Engine::read_catalog` / `read.catalog` contract namespace), `fathomdb-sdk`, Python, and TypeScript using a **single shared governed spelling: `read.catalog`**.
2. Pre-authorized at Gate 1 (`seq-456`) for Slice `40`, advancing `scripts/governed-surface-pin.json` by **`+1` op / `+1` allowlist member** — following Slice `30`'s `metrics_snapshot()` (`64 -> 65` ops / `107 -> 109` allowlist members) to **`66` governed operations / `110` allowlist members**. `core = 5`, `recovery_denylist = 5`, and `runtime_controls = 2` remain unchanged.
3. Update `scripts/governed-surface-pin.json`, `src/conformance/governed-operation-parity.json`, `src/conformance/governed-surface-allowlist.json`, `scripts/check-sdk-surface-parity.py`, and their corresponding tests in the same Slice `40` commit.

### 2. Reuse Inspector `CatalogBudget` Bounded, Truthful, D01-Nondisclosure Model

Mirror `src/inspector/src/storage.rs:976-1033` directly inside `fathomdb-engine`:

1. **Hard bounds:**
   - Per-section row cap of **`200` items** (using `LIMIT 201` probe queries so truncation is detected deterministically without unbounded scans).
   - Cumulative Unicode/JSON byte budget (`CatalogBudget`).
   - Hard wall-clock deadline (`WORK_TIME` budget); exceeding the deadline stops iteration cleanly rather than hanging or returning partial data disguised as exact.
2. **Truthful completeness flags:** Return explicit `exact: bool`, `time_capped: bool`, and per-section completeness booleans (`collections_complete`, `projections_complete`, `kinds_complete`, `operational_groups_complete`, plus per-name `name_complete` when preview-truncated). Never report truncated counts or names as exact.
3. **Catalog payload sections:**
   - Active canonical node `kinds` and bounded per-kind counts (respecting `ReadView` and caller `ScopePolicy`).
   - Registered `operational_collections` (`name`, `mode`, `engine_owned`, payload-availability flag; never exposing `erasure_pending_redaction` payloads).
   - Declared projections (`entity_class`, `name`, `roles`, `fts`, `vector`, `dense_readiness`).
   - Active embedder profile metadata and projection readiness summary (without exposing secrets, filesystem paths, or raw record content).
4. **D01 `ScopePolicy` nondisclosure:** Apply `ScopePredicate` to every canonical and scope-bearing table query. Callers MUST NOT learn the existence, names, or counts of nodes, kinds, or activity inside unauthorized, inactive, or erased scopes. Do not expose a cross-scope summary map to scope-restricted callers.

### 3. Deferred Reader Transaction & `Engine::open_readonly` Compatibility

- Execute `read.catalog()` on a **single `DEFERRED` reader transaction** through `ReaderWorkerPool` (consistent snapshot across all sections of one response).
- Acquire **zero writer locks**, emit **zero boot or metadata writes**, and work identically on `Engine::open_readonly` handles (`ADR-0.8.38 #108`).
- Requires **`SCHEMA_VERSION = 41` unchanged** — pure reads over existing tables.

### 4. MCP `orient` Adoption

- Wire `fathomdb-mcp` `orient` to `read.catalog()`, populating `kinds` and `counts` (with explicit completeness/truncation semantics) and clearing `"kinds"` and `"counts"` from `orient`'s `not_in_this_release` list (`dev/interfaces/mcp-tools.md:74`), leaving only `["verdict"]`.
- Update `fathomdb-mcp/tests/field_census.rs` and MCP contract docs in lockstep in Slice `40`.

## Verification

- Real-DB tests on both read-write and `Engine::open_readonly` handles verifying `>200` kinds/collections truncation sets `exact = false` and exact per-section `*_complete = false` flags, byte-budget cutoff, and deadline cutoff.
- Multi-scope `ScopePolicy` nondisclosure tests proving unauthorized/inactive/erased scopes contribute zero kinds, zero counts, and zero existence leaks.
- `fathomdb-mcp` `orient` test asserting `not_in_this_release == ["verdict"]` and exact `kinds`/`counts` completeness parity with the engine.
- `scripts/check-sdk-surface-parity.py` and `scripts/check-governed-surface-pin.sh` exit `0` at `66` ops / `110` allowlist members.

## Consequences

- SDKs and MCP agents receive a single bounded, snapshot-consistent, scope-safe store overview without querying internal SQLite tables or escalating to `fathomdb-inspector`.
- Inspector remains aligned with the engine's `CatalogBudget` semantics on Schema `41`.
