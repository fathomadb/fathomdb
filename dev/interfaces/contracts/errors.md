---
title: Shared Error Taxonomy Contract
date: 2026-12-18
target_release: 0.8.38
desc: Cross-language 50-class error taxonomy contract across Rust Engine/SDK, Python, TypeScript, CLI, and MCP
blast_radius: fathomdb-engine; fathomdb-sdk; fathomdb-py; fathomdb-napi; fathomdb-cli; fathomdb-mcp
status: locked
---

# Shared Error Taxonomy Contract

Cross-language error taxonomy for FathomDB `0.8.38`. Semantic authority lives in
[`dev/design/errors.md`](../../design/errors.md) and
[`ADR-0.6.0-error-taxonomy.md`](../../adr/ADR-0.6.0-error-taxonomy.md).

## 1. Shared 50-class inventory

FathomDB exposes **`50` shared error classes** across Python, TypeScript, and
Rust SDK (`1` catch-all base + `49` concrete leaf classes, verified by
`fathomdb-sdk/tests/surface.rs` `SHARED_ERROR_CLASSES: [&str; 50]` and
`dev/design/errors.md` § Binding-facing class matrix):

- **Base class (`1`):** Python `EngineError(Exception)` (`src/python/fathomdb/errors.py`),
  TypeScript `FathomDbError` (`src/ts/src/errors.ts`), and Rust SDK `Error`
  with `Error::kind() -> ErrorKind::Engine`.
- **Open-path & device/CUDA leaf classes (`15`):**
  `RuntimeConfigurationError`, `DatabaseLockedError`, `DatabaseNotFoundError`,
  `CorruptionError` (carries `CorruptionDetail`: `stage`, `kind`, `code`,
  `locator`, `recovery_hint`, `doc_anchor`), `IncompatibleSchemaVersionError`
  (including the [`ADR-0.8.36 #105`](../../adr/ADR-0.8.36-path-a-vector-storage.md)
  `H2` carve-out: under opt-in SDK `Engine::open(..., migrate=true)`, legacy
  pre-Schema-`41` `vec0` stores fail closed with
  `IncompatibleSchemaVersionError` directing callers to offline
  `fathomdb migrate --backup-dir <dir> <db_path>`, because default SDK builds
  ship zero `sqlite-vec`),
  `MigrationError` (carries typed `schema_version_before`, `schema_version_current`,
  `step_id` in Rust/Python and `schemaVersionBefore`, `schemaVersionCurrent`,
  `stepId` in TypeScript; during opt-in `Engine::open(..., migrate=true)`,
  `MigrateErrorCode::LockHeld` maps to `DatabaseLockedError`,
  `UnsupportedVersion` (including `< 41` SDK opens under `H2`) maps to
  `IncompatibleSchemaVersionError`,
  `RollbackFailedOrDdlAborted` with `failed_step: Some(...)` maps to `MigrationError`,
  `DatabaseInvalid` with prefix `"PHYSICAL_ERASURE_POLICY_MISMATCH:"` maps to
  `InvalidArgumentError`, and `BackupDirInvalid`/`PendingErasure`/`DanglingEdges`/
  `AlreadyCurrent`/`DatabaseInvalid` (other causes)/`RollbackFailedOrDdlAborted`
  without `failed_step` plus missing/empty `migrate_backup_dir` map to `StorageError`), `EmbedderIdentityMismatchError`,
  `EmbedderDimensionMismatchError`, `EmbedDevicePolicyError`,
  `RerankerDevicePolicyError`, `VectorEquivalenceMismatchError`,
  `VectorVerificationError`, `CudaPoolExhaustedError`, `CudaContextLostError`,
  `CudaPrivateBuildRefusedError`. (`EngineOpenError::Io` maps to
  `ErrorKind::Storage` / `StorageError`; `EngineOpenError::EngineConfiguration`
  maps to `ErrorKind::InvalidArgument` / `InvalidArgumentError`.)
- **Runtime & data-plane leaf classes (`34`):**
  `StorageError`, `ProjectionError`, `ProjectionGenerationError`
  (`FDB_PROJECTION_GENERATION`), `VectorError`, `KindNotVectorIndexedError`,
  `EmbedderError`, `EmbedderNotConfiguredError`, `EmbedderRequiredError`
  (`FDB_EMBEDDER_REQUIRED`: `operation`, `state`, ordered `remediations`,
  `documentation_url`/`documentationUrl`), `SchedulerError`, `OpStoreError`,
  `WriteValidationError` (fixed message-less unit variant),
  `SchemaValidationError`, `ProvenanceError`, `DependencyError`,
  `DependencyClosureError`, `ActuationError`, `OverloadedError`,
  `ClosingError`, `ExtractorError`, `ConsolidatorError`, `InvalidFilterError`,
  `FrozenReadError` (`FDB_FROZEN_READ`), `EvidenceError` (`FDB_EVIDENCE`),
  `PageError` (`FDB_PAGE`), `DependencyTraceError` (`FDB_DEPENDENCY_TRACE`),
  `GraphExpansionError` (`FDB_GRAPH_EXPANSION`), `InvalidArgumentError`,
  `IllegalTransitionError`, `NotLifecycleAddressableError`,
  `ErasureIncompleteError` (carries typed `stage` and payload-free `detail`:
  `stage == "physical_admission"` indicates a pre-delete refusal with zero rows
  deleted — e.g. `> 16,384` target cursors or `> 8 MiB` queue budget per
  `0.8.36` Slice 52 / `ADR-0.8.28` amendment — whereas `"wal_checkpoint"` and
  `"telemetry_redaction"` indicate post-delete at-rest completion stages safe to
  retry idempotently), `MaintenanceError`, `ProjectionDestructiveError`,
  `ScopeViolationError` (`FDB_SCOPE_VIOLATION`), `ReadOnlyError`
  (`FDB_READ_ONLY`). (CUDA runtime errors and
  `RerankerDevicePolicyError` reuse the corresponding leaf classes above.)

## 2. Structural invariants

- **One class per semantic category:** Bindings never collapse distinct leaf
  categories into generic runtime errors or require callers to parse error
  messages.
- **Typed machine fields:** Structured envelopes (`FDB_FROZEN_READ`, `FDB_PAGE`,
  `FDB_EVIDENCE`, `FDB_PROJECTION_GENERATION`, `FDB_DEPENDENCY_TRACE`,
  `FDB_GRAPH_EXPANSION`, `FDB_EMBEDDER_REQUIRED`, `FDB_SCOPE_VIOLATION`,
  `FDB_DATA_PLANE_INTEGRITY`) expose closed lower-snake `reason` values and
  non-disclosing RFC 6901 `fieldPath` / `field_path` fields.
- **Nondisclosure precedence:** Authorization, scope isolation, and frozen
  visibility checks fail closed with `evidence_unavailable` / `not_found` before
  revealing internal record existence or corruption details.
- **Host-language validation:** Python (`TypeError`/`ValueError`) and TypeScript
  (`TypeError`/`RangeError`) may reject malformed host types before crossing FFI;
  Rust SDK maps those host-checked boundaries to `ErrorKind::InvalidArgument`.
- **Panics:** Python (`PanicException`) and TypeScript (`FathomDbPanicError`)
  catch FFI panics cleanly; Rust SDK does not swallow panics.
- **CLI & MCP projections:** Operator CLI maps every variant to stable exit
  classes `{0, 64, 65, 66, 70, 71}` ([`cli.md`](../cli.md)); `fathomdb-mcp`
  projects errors into `{invalid_request, not_found, conflict, not_ready, unavailable, timeout, busy, internal}`
  with fixed templates and SDK `ErrorKind` in `detail` ([`mcp.md`](../mcp.md)).
