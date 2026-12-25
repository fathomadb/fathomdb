# Operations

Operations docs cover FathomDB **0.8.39** (prepared on `dev/0.8.39`; newest published release: `0.8.38`).

## Single-scope default and multi-agent isolation (0.8.32+, Schema 39/40/41)

**By default a FathomDB database is single-scope / single-agent** (one agent per
database, storing `scope = ""` under the default `ScopePolicy.unscoped()` /
`ScopePolicy::Unscoped`). Schema **39** (retained in Schema **40** and Schema
**41** Path A packed-BLOB vector storage) `scope` is the **opt-in** isolation
layer for multi-agent or shared-store deployments (`ScopePolicy.single`,
`read_only` / `readOnly`, or `read_write` / `readWrite`). Because FathomDB
enforces single-writer ownership via exclusive `<db-name>.sqlite.lock` while
admitting concurrent cross-process readers via `Engine.open_readonly` /
`openReadonly` on shared `<db-name>.sqlite.rlock`, a shared-store writer process
shares its writable handle across callers while read-only processes can attach
concurrently, and single-agent deployments can run without configuring
`ScopePolicy`.

- [Tegra Pages publication](tegra-pages-publication.md) — the separately
  authorized, exact-commit route for the matching Tegra wheel and Node addon.
- [Erasure](erasure.md) — what `erase_source` / `purge` guarantee, what they
  do not, the erasure-audit record, the non-PII `source_id` rule, and
  `fathomdb doctor orphan-provenance`.
- [Immutable integrity inspection](integrity-inspection.md) — exact-version
  installation, quiescence, bounded invocation, and exit/reason handling for
  `doctor data-plane-integrity`.
- [Postgres + `pgvector` exit and multi-database combine](postgres-exit-and-combine.md)
  — streaming `logical-export/v2` exit to PostgreSQL/`pgvector` and safe
  multi-database combine with conflict policies and erasure-resurrection
  blocking.

## Concurrency and durability limits

FathomDB enforces single-writer ownership per database file via exclusive
`<db>.lock` and supports concurrent cross-process read-only handles via
never-unlinked shared `<db>.rlock` (`ADR #108`):

- **One writer per database file:** Share the writable `Engine` handle across
  application calls in the writer process. `<db>.lock` rejects a second writer
  `Engine` in the same process or another process with `DatabaseLockedError`.
- **Concurrent cross-process readers (`0.8.38`):** Other processes can open the
  live store concurrently via `Engine.open_readonly` / `Engine.openReadonly`,
  read-only `fathomdb-mcp` (`SC-10`/`SC-11`), live `fathomdb doctor safe-export`
  and read-only `doctor` verbs, or `fathomdb-inspector` while the writer is
  active. Read-only directories (`0555`) use SQLite `immutable=1` fallback; any
  mutation on a read-only handle fails closed with `ReadOnlyError` /
  `ErrorKind::ReadOnly`.
- **Offline exclusive maintenance:** `fathomdb doctor data-plane-integrity`,
  `fathomdb migrate`, `fathomdb recover`, `fathomdb export`, `fathomdb import`,
  and `fathomdb doctor compact` / `recompute-mean` acquire `.lock -> .rlock`
  exclusively and exit `71` when any writer or reader holds a lock.
- **Projection lag & shutdown:** Reader workers and projection workers have
  their own connections; projection readiness can lag committed canonical
  writes. Use `drain` or the receipt/generation readiness APIs when your next
  step requires derived state. Close handles explicitly and wait for admitted
  work to finish.

A committed WAL can contain records absent from the main file. In `0.8.38`,
`fathomdb doctor safe-export` can run live out-of-process against an active
writer (via `open_readonly` + `VACUUM INTO`), while offline integrity
inspection still requires the [quiescence procedure](integrity-inspection.md).
Do not treat a copied main file alone as a complete WAL-mode backup. `doctor
check-integrity --full` and `doctor data-plane-integrity` inspect different
layers; neither repairs a store.

### Stage 1 single-writer replication & coordinated WAL checkpoints (`0.8.38`, `ADR #109`)

- **Coordinated WAL checkpoints (default `Standard` mode):** Writable engines set
  explicit `PRAGMA wal_autocheckpoint = 1000` and run coordinated post-`drain()`
  and outer-loop bulk-ingest checkpoints (non-blocking `PASSIVE` followed by
  unpinned-only `busy_timeout(0)` `RESTART`). Concurrent `open_readonly`
  readers are never blocked; if a reader pins older WAL frames, `RESTART`
  defers cleanly until unpinned.
- **Path B snapshots (`Engine::backup`):** Hot whole-database `VACUUM INTO`
  snapshots with `.sha256` sidecars verified by `fathomdb doctor verify-export`.
- **Path A opt-in `WalReplicationMode::ExternalLitestream`:** Disables
  autonomous checkpoints (`PRAGMA wal_autocheckpoint = 0` across primary writer
  and runtime workers, `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE = 0`), exposes
  lightweight `stat("-wal")` health telemetry via `Engine::status`, and
  reconciles fail-closed with `ExplicitMaintenance` GDPR physical erasure (see
  [Erasure](erasure.md#schedule-an-explicit-maintenance-window)).

### Declared WAL durability contract (`SyncMode`, 0.8.32)

FathomDB runs SQLite in `WAL` mode with `PRAGMA secure_delete = ON` and
mandatory sidecar `.lock` cross-process exclusion. Starting in **0.8.32**
(`ADR-0.8.32` `#101`), `EngineConfig` exposes an explicit
`sync_mode` / `syncMode` knob (`SyncMode::Normal` default, `SyncMode::Full`
opt-in), applied to both the primary writer connection and all
projection-worker/runtime connections:

- **`SyncMode::Normal` (default, `PRAGMA synchronous = NORMAL`):** Guarantees
  **zero database corruption** (`PRAGMA integrity_check == ok` and clean
  `fathomdb doctor check-integrity --full`) and **atomic prefix recovery** to
  the last flushed or checkpointed WAL frame upon unclean shutdown or power
  loss. Un-checkpointed commits buffered in volatile kernel or disk caches at
  power loss may roll back atomically as a contiguous suffix, never partially
  or out of order.
- **`SyncMode::Full` (opt-in, `PRAGMA synchronous = FULL`):** Issues per-commit
  WAL `fsync` (`SQLITE_SYNC_FULL`). Guarantees **strict zero loss of every
  client-acknowledged commit** (alongside zero corruption) across OS crash and
  storage power loss when backed by an `fsync`-honoring local POSIX filesystem
  and block device, at higher single-row unbatched commit latency (amortized
  across batched writes).

### Declared storage stack and non-recoverable fault boundaries

- **Supported host storage assumptions:** Local POSIX filesystem (such as
  `ext4` with barriers / `data=ordered` journaling) over a block device that
  honors write barriers and cache flushes (`FLUSH` / `FUA`).
- **Explicit exclusions:** Network filesystems lacking reliable `flock`/`fsync`
  semantics, write-back storage caches configured to ignore `FLUSH`/`FUA`,
  silent hardware media corruption returning bad sectors without I/O error,
  in-process stdlib `sqlite3` connections opened against the same `.sqlite`
  file alongside an open FathomDB `Engine` (distinct SQLite library copies in
  one process can corrupt POSIX file-lock state; separate-process inspection is
  safe), symlink/reparse-point `.lock` sidecars (refused fail-closed since
  `0.8.36`), and external processes bypassing the sidecar `.lock` fall outside
  automatic `Engine::open` recovery and require `fathomdb recover` or full
  rebuild/restore from backup.

### Empirical durability & fuzz verification (`0.8.32` & `0.8.34`)

- **QEMU/KVM `dm-flakey` power-loss campaign (`11 / 11` live cases + mid-migrate cut passed):**
  User-mode QEMU/KVM (`cache=none`, QMP `quit`, two-phase `INFLIGHT`/`ACK`/`ERR`
  virtio-serial oracle, `ext4` over `dm-flakey`) empirically verified
  `SyncMode::Normal` atomic checkpoint-bounded prefix rollback (including
  `4.3 MiB` WAL accumulation and `drop_writes`) and `SyncMode::Full` `0` lost
  acknowledged commits across active commit, `4.3 MiB` WAL accumulation,
  `wal_checkpoint(TRUNCATE)` + erasure, double-cut reopen/WAL replay, live
  mid-`INFLIGHT` atomic rollback and commit, mid-erasure cuts with stale
  `.lock` reclamation (`pending_erasures` `2 -> 0`), and fail-closed `EIO`
  (`error_writes`), passing `e2fsck`, `PRAGMA integrity_check`,
  `doctor check-integrity --full`, and `doctor data-plane-integrity` with `0`
  findings on every case.
- **Coverage-guided fuzzing (`2,185,400` runs across 7 structured targets):**
  Combined `ASan` and `UBSan`/`-Zub-checks=on` sweeps over query filters,
  property predicates, `ScopePolicy`, auth/frozen tokens, wire/export codecs,
  `fathomdb-mcp` JSON/tool parsing, and corrupt open recovery reported `0`
  FathomDB defects (`23.18%` merged `llvm-cov` line coverage; upstream
  `sqlite-vec 0.1.9` 280 B `LSan` allocation in `vec0_init` documented
  separately). No general MC/DC or hardware-wide fault-model claim follows.

## Backup, compaction, restore, and rebuild runbook (0.8.39)

Because a WAL-mode database can hold committed transactions in `<db>-wal` that
are not yet checkpointed into the main file, **never back up a live store by
copying only the main SQLite file**. Release target `0.8.39` provides three governed
maintenance tools:

- **Online hot backup (`Engine::backup`):** In-process `VACUUM INTO` snapshot
  on a pooled reader connection without acquiring the writer mutex (under the
  open `.lock`), checking `PRAGMA integrity_check == "ok"`, writing a companion
  `<out_path>.sha256` file, and returning a typed `BackupReport` (available in
  Rust `fathomdb-sdk` / `fathomdb`, Python `engine.backup(out_path)`, and
  TypeScript `engine.backup(outPath)`), paired with `fathomdb doctor
  verify-export` for read-only `.sha256` + `immutable=1` `PRAGMA quick_check`
  verification of `backup` / `safe-export` SQLite snapshots. Restore remains
  CLI-only.
- **Incremental compaction (`Engine::compact` / offline `fathomdb doctor compact`):**
  Reclaims up to `max_pages` freelist pages (`4096` default in Python,
  TypeScript, and CLI; explicit `u32` in Rust) on
  `PRAGMA auto_vacuum = INCREMENTAL` stores (fresh Schema `40+` and
  `fathomdb import --auto-vacuum incremental`) followed by `PRAGMA
  wal_checkpoint(PASSIVE)`, returning a typed `CompactReport`. On in-place
  migrated legacy stores retaining `auto_vacuum = NONE`, `compact` skips
  `incremental_vacuum` (`auto_vacuum_mode = "none"`, `pages_reclaimed = 0`) and
  still runs the passive WAL checkpoint; rebuild via `fathomdb export` and
  `fathomdb import` to enable incremental page reclamation.
- **Portable streaming logical export/import (`fathomdb export` / `fathomdb import`):**
  Streams canonical tables into a checksummed `fathomdb.logical-export/v2`
  directory or POSIX USTAR `.tar` archive (`.tar` enforces the 8 GiB - 1 byte
  USTAR per-member limit; use directory mode for larger shards) with optional
  vectors (`--include-vectors`), `--reuse-vectors`, `--auto-vacuum
  <incremental|none>`, and `phase='queued'` erasure refusal on export — for
  portable backup, embedder switches, and cross-database migration. See
  [Postgres exit & multi-DB combine](postgres-exit-and-combine.md).

For out-of-process SQLite-level snapshot and rebuild, `fathomdb doctor
safe-export` runs live alongside an active writer in `0.8.38` (via
`open_readonly` + `VACUUM INTO`) to create a self-contained logical snapshot
with a SHA-256 manifest, while offline rebuild of derived indexes on a restored
copy uses separate `recover` invocations when needed:

1. **Export a consistent snapshot and manifest** (safe live alongside an active
   writer in `0.8.38`, or offline when quiesced):

   ```bash
   fathomdb doctor safe-export ./backup.sqlite \
     --manifest ./backup.manifest.json \
     ./source.sqlite
   ```

   Verify the exported file's SHA-256 matches `sha256` in
   `backup.manifest.json`.
2. **Copy the verified snapshot to the restore destination:**

   ```bash
   cp ./backup.sqlite ./restored.sqlite
   ```

3. **Rebuild derived projections and Path A vector storage (when required):**
   `fathomdb recover` executes one selected action per command, so run
   `--rebuild-projections` and `--rebuild-vectors` as **separate** invocations
   (each exits `64` on accepted-loss completion):

   ```bash
   fathomdb recover --accept-data-loss --rebuild-projections --json ./restored.sqlite
   fathomdb recover --accept-data-loss --rebuild-vectors --json ./restored.sqlite
   ```

4. **Re-materialize dense vectors (if the store uses embeddings):** Reopen
   `./restored.sqlite` with its matching embedder enabled
   (`use_default_embedder=True` in Python, `useDefaultEmbedder: true` in
   TypeScript, or `OpenOptions { use_default_embedder: true,
   ..Default::default() }` in Rust `fathomdb-sdk`), call `drain(...)` until
   dense projections finish catching up, and close the handle cleanly. If FTS
   sanitation debt remains after rebuild, discharge it offline before integrity
   verification:

   ```bash
   fathomdb recover --accept-data-loss --complete-erasures --json ./restored.sqlite
   ```

5. **Verify post-restore integrity across both operator layers:**

   ```bash
   fathomdb doctor check-integrity --full --json ./restored.sqlite
   fathomdb doctor data-plane-integrity --json ./restored.sqlite
   ```

   Both commands must exit `0` with `clean` status and `0` findings before
   returning the restored store to application traffic.

See also [Reference — CLI](../reference/cli.md) for the full `doctor` /
`recover` / `migrate` verb tables, [Guide — MCP Server](../guides/mcp-server.md)
for `fathomdb-mcp` stdio lifecycle and opt-in scoped writes, and
[Positions — recovery surface](../positions/recovery-surface.md) for why
recovery is CLI-only while erasure is not.
