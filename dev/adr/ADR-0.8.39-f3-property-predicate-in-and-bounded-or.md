---
title: ADR-0.8.39-f3-property-predicate-in-and-bounded-or
date: 2026-12-23
target_release: 0.8.39
desc: Realizes reserved-additive F3 PropertyPredicate `in` membership and bounded disjunctive OR groups under explicit cardinality/depth/branch/term bounds, encode-only FrozenReadContextV1 0x50 0x02 canonical context framing (zero shims; 468 B token headroom preserved), fdbgev1. canonical bytes, evidence/ranked.rs clearing, Path A packed-attr pushdown vs indexed preselection with differential SQL oracle, and seq-456 MCP exclusion.
blast_radius: src/rust/crates/fathomdb-engine/src/{properties,filter,frozen_read,read}.rs; src/rust/crates/fathomdb-engine/src/search/vector_arm.rs; src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs; src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs; src/rust/crates/fathomdb-engine/src/evidence/ranked.rs; src/rust/crates/{fathomdb-sdk,fathomdb-py,fathomdb-napi}/**; src/python/**; src/ts/**; fuzz/**; dev/adr/ADR-0.8.0-filter-grammar.md; dev/interfaces/**
status: accepted
---

# ADR-0.8.39 — `F3` `PropertyPredicate` `in` membership and bounded OR groups

**Status:** accepted (HITL Gate 1 `seq-456`, 2026-12-23; Slice `40`). Amends [`ADR-0.8.0-filter-grammar.md`](ADR-0.8.0-filter-grammar.md) (`#80`, D-F5 and `EXCLUDE` list), [`ADR-0.8.25-eligibility-and-frozen-reads.md`](ADR-0.8.25-eligibility-and-frozen-reads.md) (`#46`), [`ADR-0.8.31-property-graph-inline-and-declared-indexes.md`](ADR-0.8.31-property-graph-inline-and-declared-indexes.md) (`#73`), and [`ADR-0.8.32-frozen-read-additive-stability-and-evidence-eligibility.md`](ADR-0.8.32-frozen-read-additive-stability-and-evidence-eligibility.md) (`#103`), and supersedes the deferred `in`/OR notes in historical draft [`ADR-0.8.11-filter-grammar-unification.md`](ADR-0.8.11-filter-grammar-unification.md) (`#96`).

## Context

`ADR-0.8.0` D-F5 (`dev/adr/ADR-0.8.0-filter-grammar.md:185-212`) intentionally shipped implicit AND over scalar comparison predicates while reserving both `in` membership and nested boolean OR groups as clean additive extensions. At `HEAD` (`f5edfd548`):

- `PropertyPredicate` (`src/rust/crates/fathomdb-engine/src/properties.rs:137-144`) holds only `{ key, op: Eq|Ne|Lt|Lte|Gt|Gte, value: PropertyValue }`.
- `encode_context` (`src/rust/crates/fathomdb-engine/src/frozen_read.rs:1288-1327`) serializes predicates under trailer magic `0x50 0x01` with `op_byte` `1..=6` and `val_tag` `1..=4`, then hashes the resulting context bytes (`<= CONTEXT_MAX_BYTES = 64 KiB`, `frozen_read.rs:23,187`) into the 32-byte `binding.context_digest` (`frozen_read.rs:260`).
- `canonical_predicate_bytes` (`src/rust/crates/fathomdb-engine/src/graph_expand/execution.rs:1896-1927`) encodes graph-expansion predicates for `fdbgev1.` evidence commitments.
- `authorize_source_access` (`src/rust/crates/fathomdb-engine/src/evidence/ranked.rs:731-737`) clears artifact-scoped `property_predicates` before re-authorizing the canonical source record.
- Path A vector search (`src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs:146-152,602-630` and `src/rust/crates/fathomdb-engine/src/search/vector_arm.rs:155-237`) pushes down only `Eq` (`String`/`Bool`) and `Ne` (`Bool`/`String`), routing `Int`/`Float`/range predicates through SQLite `canonical_property_values_*` preselection + `score_preselected_rowids_filtered_for_vector_arm` (`vector_arm.rs:171-180`).

`SCHEMA_VERSION = 41` already stores inline canonical JSON `properties` and `canonical_property_values_*` indexes; zero DDL or migrations are needed.

## Decision

### 1. Closed `in` Membership and Bounded OR Grammar

Extend the closed `PropertyPredicate` filter grammar (no raw SQL, no JSON-path DSL, no `*_unchecked` builders, no fused variants) with two additive capabilities:

1. **Closed `in` membership:**
   - Tests equality of a single validated property key against a **non-empty, homogeneous scalar list** of `PropertyValue` (`String`, `Int`, `Float`, or `Bool` — all items MUST share the exact variant tag; mixed-type lists are rejected with a typed validation error).
   - Existing scalar guards apply to every key and item (no NUL or `\x1e`, finite `f64` only, `-0.0` canonicalized to `0.0`).
   - **Empty list refusal:** An empty `in` list (`[]`) is **rejected explicitly** as invalid input (`InvalidArgument` / `ContextInvalid` / `Graph*PredicatesInvalid`), never silently compiled to constant `FALSE` or `TRUE`.
   - **Canonicalization:** Deduplicate identical canonical values and sort canonically before encoding into context digests, `fdbgev1.` evidence bytes, and SQL bind vectors so logically identical sets produce identical digests.
   - **Max list cardinality:** `MAX_IN_LIST_CARDINALITY = 64` items per `in` predicate.
2. **Bounded OR groups (and implicit AND composition):**
   - Allow explicit bounded disjunctive OR groups combining leaf predicates (and nested AND/OR sub-groups) under the top-level implicit AND list.
   - **Empty OR group refusal:** An empty OR branch list is rejected explicitly as invalid input.
   - **Hard structural bounds:**
     - `MAX_PREDICATE_DEPTH = 2` (top-level implicit AND is depth `0`; an OR group is depth `1`; a nested sub-group inside OR is depth `2`; depth `>= 3` fails closed).
     - `MAX_OR_BRANCHES = 8` branches per OR group.
     - `MAX_TOTAL_PREDICATE_TERMS = 64` total leaf predicate terms across the entire filter expression (matching `CONTEXT_MAX_ATTRIBUTES = 64` at `frozen_read.rs:24,180`, with each `in` list also counting toward `CONTEXT_MAX_BYTES = 64 KiB` at `frozen_read.rs:23,187`).
   - Every compiled SQL predicate remains strictly `?`-parameterized (`ADR-0.8.0` D-F4).

### 2. Additive Encode-Only `FrozenReadContextV1` Framing (`0x50 0x02`) & Token Headroom

1. **`0x50 0x01` preserved; `0x50 0x02` for `in`/OR:** In `encode_context` (`frozen_read.rs:1288-1328`):
   - Emit existing **`0x50 0x01`** bytes unchanged whenever a filter contains only simple scalar comparisons (`Eq`/`Ne`/`Lt`/`Lte`/`Gt`/`Gte`), keeping historical context digests for existing simple predicates byte-stable.
   - Emit **`0x50 0x02`** whenever any `in` predicate or OR group is present, using prefix-free tags for leaf comparison vs. `in` set vs. AND/OR group nodes, sorted canonically so reordered logically equivalent predicates hash identically.
2. **Encode-only, zero shims:** `encode_context` has no decoder — it feeds `digest(CONTEXT_DOMAIN, &context_bytes)` (`frozen_read.rs:260`) into the 32-byte `binding.context_digest` inside `FrozenReadBinding`. No backwards-compatibility decoder shim is introduced (`AGENTS.md` §10, `ADR #9`, `ADR #53`).
3. **`1,024 B` token cap & `468 B` headroom:** Because the context payload is digested into the fixed 32-byte `context_digest`, the serialized `FrozenReadContextV1` token remains **`556 B` scoped / `492 B` unscoped** (`dev/interfaces/wire.md:121`), preserving the full **`468 B` remaining headroom** under `TOKEN_MAX_BYTES = 1,024 B` (`frozen_read.rs:22,274`). Raw encoded context bytes stay bounded by `CONTEXT_MAX_BYTES = 64 KiB` (`frozen_read.rs:23,187`). Any future token-resident framing extension MUST fit within the `468 B` remaining raw headroom or bind exclusively via deterministic 32-byte digest overflow.

### 3. `fdbgev1.` Evidence Commitments & Source Clearing

1. **`fdbgev1.` canonical bytes (`graph_expand/execution.rs:1896-1927`):** Extend `canonical_predicate_bytes` / `encode_sorted_predicates` in lockstep with `0x50 0x02` using unambiguous prefix-free tags for `in` sets and AND/OR groups, preventing distinct trees or `in` lists from colliding in graph-evidence HMAC commitments.
2. **`evidence/ranked.rs:731-737` artifact-scoped clearing:** `authorize_source_access` clears the full top-level `source_filter.property_predicates` list (including `in` and OR groups) because property predicates select the returned artifact, while access-bearing attributes, metadata, lifecycle, and `ScopePolicy` continue constraining both artifact and canonical source bytes (`ADR-0.8.32 #103`).

### 4. Path A Execution, Differential SQL Oracle & Surface Parity

1. **Path A packed-attr pushdown vs. indexed preselection:**
   - Extend `PackedAttrOp` (`packed_vector/mod.rs:146-152,602-630`) and `vector_arm.rs:182-237` to push down homogeneous `String`/`Bool` `in` predicates (and bounded pure-pushable OR groups only where micro-benchmarks prove win without per-chunk regression).
   - Route `Int`/`Float`, range operators, mixed-arm OR groups containing SQL-only predicates, and any non-pushable predicate cleanly through SQLite `canonical_property_values_*` preselection + `PackedVectorStore::score_preselected_rowids_filtered_for_vector_arm` (`vector_arm.rs:171-180`).
2. **Real-DB differential SQL oracle (mandatory):** Compare Path A pushdown/preselection against authoritative canonical inline-JSON SQL evaluation on identical snapshots, explicitly testing:
   - Schema `41` `Int` vs. `Float` vs. `missing` sentinel collisions (and large `i64` precision beyond `f64` 53-bit mantissa),
   - `-0.0` vs. `+0.0` normalization,
   - `as_of` historical, superseded, and inactive rows,
   - multi-scope `ScopePolicy` nondisclosure.
3. **Query surface coverage:** Cover SQL compilation across `search`, `read.canonical_page` (`src/rust/crates/fathomdb-engine/src/read.rs:660-680`), `read.list` (`read.rs:442-460`), and `graph.expand`, with Rust, `fathomdb-sdk`, Python, and TypeScript parity (zero new governed verbs; existing pin counts unchanged by `#111`).
4. **MCP exposure (amended `seq-457`, Slice `64`):** Superseding the interim `seq-456` Slice `40` exclusion, `fathomdb-mcp` exposes closed bounded `F3` predicates (`search.property_predicates`, `expand.edge_predicates`, and `expand.target_predicates`) using the exact `graph_expand/codec.rs` JSON wire grammar and the same fail-closed bounds (`1..=64` homogeneous `in`, `1..=8` `and`/`or` branches, depth `<= 2`, `<= 64` leaf terms, `<= 512` raw binds, zero caller-data echo). The `7` read-only / `9` write-enabled tool counts, `+0` governed-surface pin, `collapse` `16,384 B` / `49,152 B` working ceilings, `1 MiB` / `16 MiB` grouped continuation caps, and default `0 B` baseline serialization (`hints_off_baseline.jsonl`) are preserved.

## Verification

- `proptest` (Rust) and `hypothesis` (Python) round-trip, canonicalization, bound-enforcement, collision-resistance, and tamper tests covering `0x50 0x01` vs. `0x50 0x02`, `fdbgev1.`, and `TOKEN_MAX_BYTES = 1,024 B`.
- Extended standalone `fuzz/` targets (`fuzz_property_predicates`, `fuzz_wire_codecs`, `fuzz_auth_tokens`) with minimized regression seeds committed in Slice `55`.
- Real-DB differential oracle tests across `search`, `read.list`, `read.canonical_page`, and `graph.expand` with Schema `41` `Int`/`Float`/`missing` sentinel collisions.

## Consequences

- Callers gain expressive `in` membership and bounded OR filtering across Rust, Python, and TypeScript on Schema `41` with zero DDL and zero MCP blast radius.
- Existing simple-predicate frozen context digests remain byte-stable (`0x50 0x01`), while `in`/OR expressions commit unambiguously under `0x50 0x02` without growing the serialized token past `556 B` scoped.
