---
title: Migrations Subsystem Design
date: 2026-04-30
target_release: 0.6.0
desc: Current fresh-bootstrap boundary, historical migration loop and accretion-guard ownership
blast_radius: fathomdb-schema; Engine.open; REQ-042, REQ-045
status: locked
---

# Migrations Design

This file owns internal fresh-bootstrap step authorship, its per-step event
contract and the accretion guard. The old public migration loop is retained
below as history; it is not current admission authority.

## Current public boundary (0.8.40, Schema 42)

The migration loop below is a locked historical implementation/design record.
Public `Engine::open` does not apply automatic migrations by default to a
nonempty earlier database. Public open accepts a missing/zero-length path and
internally constructs the current schema at version **42** (`0.8.40` adds
additive Step 42 `S42-SCALE-RETENTION` per `ADR #116`/`#117`; prior versions
were `41` in `0.8.36`–`0.8.39`, `40` in `0.8.34`–`0.8.35`, `39` in `0.8.32`,
`38` in `0.8.31`, `37` in `0.8.28`–`0.8.30`);
any nonempty database with another `user_version` is refused before product
mutation unless the caller explicitly opts into migration. Quiescent committed
stores at supported prior versions (`37 -> 38 -> 39 -> 40 -> 41 -> 42`) with no
pending erasures upgrade via explicit offline CLI
`fathomdb migrate --backup-dir <dir> <db-path>` (`ADR #104`; amended by
`ADR #105` / `H2` so `< 41 -> >= 41` `vec0 -> Path A` upgrades are CLI-only via
`legacy-vec0-migrate`, with in-process SDK `Engine::open(..., migrate=true,
migrate_backup_dir=...)` returning `IncompatibleSchemaVersion` directing callers
to `fathomdb migrate`, while supporting `41 -> 42` in-process and acting as a
clean no-op on Schema `42`); there is no silent automatic migration on
`Engine::open` and no older historical upgrade matrix.

Migration-step definitions and the accretion guard remain maintained developer
contracts for schema authorship, fresh bootstrap construction, and explicit
offline/opt-in upgrades. They do not override the public exact-schema admission
rule in `design/engine.md` and the accepted breaking-boundary ADRs.

In `0.8.32`, Step 39 (`S39-COMPOSITE`, `ADR #102` + `ADR #103`) introduced
scope-leading composite `(scope, ...)` keys/indexes, 8-column `vec0` (`scope
TEXT`), single-source `fathomdb_schema::TABLE_MANIFEST` (`36` tables at the
time: `31` regular + `5` virtual), `_fathomdb_scope_visibility_watermarks`
(`WITHOUT ROWID`), `_fathomdb_read_visibility_state.{global_struct_gen,
global_struct_nonce}`, and `60` classified visibility triggers across `20`
trigger-bearing tables (superseding Step 37's `57`-trigger coalescing set in
[ADR #70](../adr/ADR-0.8.28-transactional-visibility-coalescing.md)). In
`0.8.34`, Step 40 (`ADR #104`,
[schema-management/design.md](schema-management/design.md)) added standing
schema-migration metadata (`_fathomdb_schema_migrations`) and explicit
multi-version upgrade support (`37 -> 38 -> 39 -> 40`). In `0.8.36`, Step 41
(`S41-PATH-A-VECTOR`, [`ADR #105`](../adr/ADR-0.8.36-path-a-vector-storage.md))
replaced legacy `vec0` (`vector_default`) with `5` Path A packed-BLOB vector
tables (`_fathomdb_vector_{chunks,chunk_sq8,chunk_attrs,row_loc,f32}`) and
unified `_fathomdb_embedder_profiles`, expanding `TABLE_MANIFEST` to **`40`**
tables (`36` regular + `4` FTS5 virtual) and upgrading `37..=40 -> 41`
atomically inside `BEGIN IMMEDIATE` under `PRAGMA secure_delete = ON`. In
`0.8.40`, Step 42 (`S42-SCALE-RETENTION`, [`ADR #116`](../adr/ADR-0.8.40-superseded-vector-hygiene-and-active-only-retention.md)
and [`ADR #117`](../adr/ADR-0.8.40-high-scale-graph-readiness-and-ops.md)) adds
additive `_fathomdb_embedder_profiles.vector_retention` and
`_fathomdb_vector_chunks.active_head_count` columns (with strict bitmask/lifecycle
validated popcount backfill), partial `active_head_count > 0` and
`canonical_edges WHERE body IS NOT NULL` indexes, 4-column covering active edge
indexes (`canonical_edges_scope_{from,to}_active_idx`), and drops redundant
non-partial `canonical_edges_scope_{from,to}_id_idx` (zero table rebuilds, zero
`INSERT...SELECT`), keeping `TABLE_MANIFEST` at `40` tables.
Historical step SQL generators remain accretion-guarded and unchanged.

## Ownership boundary

This file owns:

- when schema migrations run on the open path
- the migration-step event payload schema
- the migration portion of the open-report contract
- the canonical `MigrationError` naming used on open failure
- the semantic rule enforced by the migration accretion guard

This file does not own:

- outer `Engine.open` lifetime / startup ordering (`design/engine.md`)
- lifecycle phase routing (`design/lifecycle.md`)
- binding-specific error spelling or result wrappers (`interfaces/*.md`)
- CI implementation of the accretion-guard linter (`design/release.md`)

Migration step events may be delivered through the lifecycle subscriber route,
but the step payload itself remains migration-owned.

## Historical migration-loop contract

0.6.0 runs schema migration automatically during `Engine.open`.

The migration slice of the open path is:

1. read the current `PRAGMA user_version`
2. reject 0.5.x-shaped databases and unsupported legacy layouts as
   `IncompatibleSchemaVersion` before any migration step runs
3. compare supported 0.6.x schema revisions to the engine-supported schema
   version
4. apply every required migration step in ascending order
5. advance `PRAGMA user_version` only as each step commits successfully
6. return the fully-updated schema version on success

`design/engine.md` owns the full open-step ordering around migrations. This
file owns only the migration loop once that stage is reached.

The migration loop is not a 0.5.x upgrade path. AC-047 and
ADR-0.6.0-no-shims-policy remain authoritative: 0.5.x-shaped databases
hard-error before partial read/write and before migration authorship rules are
considered.

## Public step-event schema

REQ-042 / AC-046b / AC-046c make the step-event payload public. The 0.6.0
public payload carries exactly these fields:

- `step_id`
- `duration_ms`
- `failed`

Semantics:

- one event is emitted per applied step
- successful step events carry `failed: false`
- a failed step emits exactly one event for that step with `failed: true`
- `duration_ms` is populated for both success and failure

  0.6.0 may carry additional internal migration metadata in implementation logs,
  but those fields are not part of the public migration-step payload contract
  until accepted elsewhere.

### Routing split with lifecycle

When migrations are observable through the host subscriber:

- lifecycle owns the surrounding route and any phase tag on the outer event
- migrations own the typed step payload listed above

This split is load-bearing and must remain consistent with
`design/lifecycle.md`.

## Open-report contract

REQ-042 requires the open call to report applied version + per-step duration on
completion or failure.

The migration-owned fields are:

- `schema_version_before`
- `schema_version_after`
- `migration_steps`

`migration_steps` is the ordered list of step payloads emitted during the open
attempt, using the same `step_id` / `duration_ms` / `failed` schema above.

Success semantics:

- `schema_version_before` is the observed pre-migration `PRAGMA user_version`
- `schema_version_after` is the post-migration `PRAGMA user_version`
- `migration_steps` includes one successful payload per applied step

Failure semantics:

- `MigrationError` carries `schema_version_before`
- `MigrationError` carries `schema_version_current`, the last committed
  `PRAGMA user_version` observed after the failed attempt
- `MigrationError` carries the ordered `migration_steps`, including the final
  failed step entry
- `schema_version_after` is not reported as a success value on failure

`design/engine.md` owns the outer success wrapper that returns the engine
handle alongside this migration report.

## Failure surface

The canonical open-path error name is `MigrationError`.

`acceptance.md` previously used `MigrationFailed` wording for AC-046c. The
canonical corpus name is now `MigrationError`, and the acceptance text has been
aligned to this file, `design/errors.md`, and `design/bindings.md`.

`MigrationError` is an open-path typed failure, not a lifecycle-owned payload
and not a runtime `EngineError` variant.

## Accretion guard

REQ-045's migration accretion guard is a semantic rule on migration authorship:

- every post-v1 migration that adds a table or column must name one table or
  column it removes, or
- document inline why removal is impossible in that migration

This file owns the meaning of that rule.

The guard keys on `CREATE TABLE` / `ADD COLUMN` only. A purely **index-only**
additive step (`CREATE INDEX` with no table or column add) adds no schema
surface to offset, so it is **not** flagged and needs **no** exemption marker —
e.g. step-13 (`SCHEMA_VERSION 13`, Slice 33) adds
`operational_mutations(collection_name, id)`
(`operational_mutations_collection_id_idx`) to make the op-store paginated
read-back index-driven (see `design/op-store.md` § Read-back contract), with no
table reshape and no marker. (Contrast step-12, whose `ADD COLUMN`s require the
marker.)

The release/CI gate that enforces the rule is owned by `design/release.md`.
Both docs should cross-reference each other rather than duplicate the same
linter description.
