---
title: Interface Contracts Index
date: 2026-12-31
target_release: 0.8.40
desc: Routing index for FathomDB shared capability contracts, language deltas, CLI, wire, and MCP interfaces
status: ACTIVE
---

# Interface Contracts

Canonical internal contracts for the `0.8.40` baseline (Schema `42`, `66` live
governed SDK operations / `110` allowlist members, `50` shared error classes =
`1` base + `49` leaf, `23` CLI doctor verbs).
Shared semantics live once under [`contracts/`](contracts/open-config.md);
language files carry only per-language spelling, type mapping, and runtime
deltas. Exhaustive operation signatures and parity bindings live in
[`src/conformance/governed-operation-parity.json`](../../src/conformance/governed-operation-parity.json)
and [`docs/generated/sdk-operation-map.md`](../../docs/generated/sdk-operation-map.md).

- **Quick jump — Consolidated Configuration & Behavior Reference (`settings -> behavior`):**
  [`contracts/open-config.md` §7](contracts/open-config.md#7-configuration--behavior-reference-settings---behavior)
  documents defaults, trade-offs, and cross-setting interactions for
  `VectorRetentionMode`, `CpuBatchPacingConfig`, `include_superseded`,
  `CollapseOptions`, and `ActivateStagedSource` (`require_embedded`).

Every file under `dev/interfaces/**/*.md` should carry YAML `status:`
frontmatter and stay `<= 51,200 B` (`50 KiB`), monitored with non-blocking
loud warnings by `scripts/check-dev-hygiene.sh`.

## Shared capability contracts (`contracts/`)

| Contract | Owned capability | Primary design / ADR owners |
| --- | --- | --- |
| [`contracts/open-config.md`](contracts/open-config.md) | Schema 42 open boundary, `open_readonly` / `is_readonly`, `create_if_missing`, opt-in `migrate`/`migrate_backup_dir` (`< 41` CLI-only, `41 -> 42` in-process), `EngineConfig`, `VectorRetentionMode`, `ScopePolicy`, `SyncMode`, built-in embedder/CUDA admission, `OpenReport`, `release_models`, `visibility_state`, **Configuration & Behavior Reference (`settings -> behavior`)** | [`engine.md`](../design/engine.md), [`embedder.md`](../design/embedder.md), [`ADR-0.8.34 #104`](../adr/ADR-0.8.34-standing-migration-and-day2-maintenance.md), [`ADR-0.8.36 #105`](../adr/ADR-0.8.36-path-a-vector-storage.md), [`ADR-0.8.38 #108`](../adr/ADR-0.8.38-cross-process-readonly-lock-coexistence.md), [`ADR-0.8.40 #116`](../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md) |
| [`contracts/write-actuate.md`](contracts/write-actuate.md) | `PreparedWrite`, `write_with_options` bulk mode, `actuate` (incl. `ActivateStagedSource`), `put_latest_state`, inline properties, validity windows, provenance, dependencies, closure, extractor/consolidator | [`actuation.md`](../design/actuation.md), [`op-store.md`](../design/op-store.md), [`ADR-0.8.32 #100`](../adr/ADR-0.8.32-caller-scope-isolation.md), [`ADR-0.8.40 #118`](../adr/ADR-0.8.40-1e-staged-parent-chunk-cutover.md) |
| [`contracts/projections.md`](contracts/projections.md) | `ProjectionSpec`, `ProjectionRole`, `ProjectionDelta`, `configure_projections`, nested-source projections, `DenseReadiness`, generation/status reads, `search_projected_text` | [`projections.md`](../design/projections.md), [`recovery.md`](../design/recovery.md#projection-generation) |
| [`contracts/search-filter.md`](contracts/search-filter.md) | `search`, `search_text_only`, `Filter`/`Predicate` (incl. `F3` `in` + bounded `and`/`or`), `read.*` (incl. `read.catalog`), `ReadView`, `1..=100` limits, `SearchResult`, EP-17 snippets, stop words, `pack_context`, stored-head coverage, `SearchHints` | [`retrieval.md`](../design/retrieval.md), [`rust-vec-path-a-design.md`](../design/rust-vec-path-a-design.md), [`ADR-0.8.39 #111`](../adr/ADR-0.8.39-f3-property-predicate-in-and-bounded-or.md), [`ADR-0.8.39 #112`](../adr/ADR-0.8.39-governed-read-catalog.md), [`ADR-0.8.40 #116`](../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md) |
| [`contracts/graph-evidence.md`](contracts/graph-evidence.md) | `graph.{expand,neighbors,search_expand}`, strict endpoint integrity, traversal predicates, fused seeding, `as_of` graph reconstruction, `freeze_read_context`, `search_frozen`, additive stability, evidence resolution, `GraphArm` | [`retrieval.md`](../design/retrieval.md), [`ADR-0.8.32 #103`](../adr/ADR-0.8.32-frozen-read-additive-stability-and-evidence-eligibility.md), [`ADR-0.8.40 #117`](../adr/ADR-0.8.40-high-scale-graph-readiness-and-ops.md) |
| [`contracts/erasure-maintenance.md`](contracts/erasure-maintenance.md) | Public recovery-name-free posture, `purge`, `erase_source`, `erase_sources`, purge lineage, `queue_physical_erasure`, `physical_erasure_{policy,status}`, `withdraw_queued_erasure`, `begin_erasure_maintenance`, `backup`, `compact` (`vector_chunks_compacted`) | [`explicit-maintenance-erasure/contract.md`](../design/explicit-maintenance-erasure/contract.md), [`lifecycle.md`](../design/lifecycle.md), [`ADR-0.8.40 #116`](../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md) |
| [`contracts/errors.md`](contracts/errors.md) | `50` shared error classes (`1` base + `49` leaf), `EngineOpenError`/`EngineError` categories, SDK `ErrorKind`, vector/scope/endpoint/maintenance/readonly mappings | [`errors.md`](../design/errors.md), [`ADR-0.6.0-error-taxonomy.md`](../adr/ADR-0.6.0-error-taxonomy.md) |

## Language deltas & protocol surfaces

| Surface | File | Role |
| --- | --- | --- |
| Rust facade (`fathomdb`) | [`rust.md`](rust.md) | Governed allowlist (`79` types), `operator` feature (`53` types + `15` functions), `#[non_exhaustive]`, CUDA/open error shapes |
| Rust SDK (`fathomdb-sdk`) | [`rust-sdk.md`](rust-sdk.md) | `ADR-0.8.27` peer SDK boundary, `snake_case`/sync/`Default` options, `read`/`graph`/`admin` modules, features |
| Python SDK (`fathomdb`) | [`python.md`](python.md) | GIL/blocking rules, `TypedDict`/`@dataclass`, `.pyi` stub, `default-embedder` & `test-hooks` boundary |
| TypeScript SDK (`fathomdb`) | [`typescript.md`](typescript.md) | Async Promise API, `camelCase`, `FathomDbError.code`, `bigint` 64-bit integers, `default-embedder` & `test-hooks` |
| Operator CLI (`fathomdb`) | [`cli.md`](cli.md) | `doctor` (`23` verbs + 12-row `doctor gpu` matrix), `recover`, `migrate`, `export`, `import`, exit codes, JSON wrapping |
| On-disk wire format | [`wire.md`](wire.md) | `SCHEMA_VERSION = 42`, `TABLE_MANIFEST` (`40` tables), `0x53 0x39` frozen trailers, token grammars |
| MCP server (`fathomdb-mcp`) | [`mcp.md`](mcp.md) | Launch, JSON config, `SC-01`–`SC-11` startup matrix, continuations, errors, embedded Rust `Adapter` API |
| MCP tools & envelope | [`mcp-tools.md`](mcp-tools.md) | Common args, compact text grammar, field census, hints vocabulary, `7` read + `2` opt-in write tools |
