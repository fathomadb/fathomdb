# fathomdb-schema

The on-disk schema and versioned migration registry for **FathomDB**, a local-first embedded
retrieval engine built on SQLite.

## Is this the crate you want?

Probably not, unless you are working *on* FathomDB rather than *with* it.
Applications should use [`fathomdb-sdk`](https://crates.io/crates/fathomdb-sdk),
the Rust peer of the Python and TypeScript SDKs. The
[`fathomdb`](https://crates.io/crates/fathomdb) crate remains the lower-level facade.

Public `Engine::open` in `0.8.40` bootstraps a missing or zero-length database
at schema **42** (Path A packed-BLOB vectors; `41` in `0.8.36`–`0.8.39`, `40`
in `0.8.34`/`0.8.35`, `39` in `0.8.32`) with `PRAGMA auto_vacuum = INCREMENTAL`,
or by default opens a nonempty database only when its committed `user_version`
is exactly **42** (`CurrentOnly`). It rejects older, future, and nonempty
zero-version databases before product mutation unless the caller opts in
explicitly. Committed Schema 37–41 stores upgrade in one chain
(`37 -> 38 -> 39 -> 40 -> 41 -> 42`) via explicit offline `fathomdb migrate
--backup-dir <dir> <db-path>` in `fathomdb-cli` (which carries CLI-only
`legacy-vec0-migrate` for pre-`41` `vec0` stores; opt-in SDK `Engine.open(...,
migrate=True, migrate_backup_dir=...)` upgrades committed Schema `41 -> 42`
in-process and refuses `< 41` fail-closed), recording steps in
`_fathomdb_schema_migrations`.
See the [schema contract](https://github.com/fathomadb/fathomdb/blob/release/0.8.40/docs/compatibility/index.md#on-disk-schema).

This crate is published separately because it is a **leaf** — it depends only on `rusqlite` — and
because it is the useful thing to reach for when you need to reason about a FathomDB database file
without opening an engine: inspecting a database's schema version, checking whether a file is at a
version your build understands, or writing tooling over the canonical tables.

## Status: pre-1.0, beta

The 0.8.x line is under active development. The public surface can change between minor releases.
The **on-disk** format has its own schema version. The low-level migration
registry and helpers remain available for internal implementation, tests and
deliberate tooling; their presence is not a silent product-open upgrade
contract. Public applications open a fresh or current-schema store (or opt in
with an explicit backup directory for `41 -> 42`); committed Schema 37–41
stores upgrade offline via `fathomdb migrate --backup-dir <dir> <db-path>` in
`fathomdb-cli` (`37 -> 38 -> 39 -> 40 -> 41 -> 42`). For stores older
than Schema 37 or downgrades, export with the matching old product and
re-ingest through the current public write surface.

## What it contains

- `SCHEMA_VERSION` — **42** in `0.8.40` (**41** in `0.8.36`–`0.8.39`; **40** in `0.8.34`/`0.8.35`), the
  current bootstrap version and exact nonempty-store version accepted by
  default `CurrentOnly` open.
- `TABLE_MANIFEST` — the single-source table/shadow/trigger manifest (**40**
  named tables — 36 regular including `_fathomdb_schema_migrations`,
  `_fathomdb_scope_visibility_watermarks`, and the 5 Path A `_fathomdb_vector_*`
  packed-BLOB tables, plus 4 FTS5 virtual tables — and
  **20** visibility-trigger tables / **60** triggers).
- `MIGRATIONS` — the ordered, append-only migration registry. Each entry is a named step; the
  registry is accretion-checked, so an already-released step cannot be edited in place.
- `migrate`, `migrate_with_steps`, `migrate_with_event_sink` — run pending migrations against a
  `rusqlite::Connection`, returning a `MigrationReport` (per-step names and timings) or a typed
  `MigrationError` / `MigrationFailureReport`. These explicit low-level calls
  mutate schema and are separate from public Engine-open admission.
- `bootstrap_steps` and `CANONICAL_TABLES` — the initial schema and the canonical table set.
- File-suffix constants (`SQLITE_SUFFIX`, `WAL_SUFFIX`, `LOCK_SUFFIX`, `JOURNAL_SUFFIX`) and
  `PRAGMA_USER_VERSION`, which together describe the on-disk footprint of one database.

## Install

```bash
cargo add fathomdb-schema
```

## License

MIT. See the `LICENSE` file shipped in this crate.

Source, issues and full documentation: <https://github.com/fathomadb/fathomdb>
