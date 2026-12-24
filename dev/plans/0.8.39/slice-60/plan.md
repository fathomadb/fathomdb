---
title: FathomDB 0.8.39 Slice 60 Plan — CLI Inspection Verbs and Structured Error Ergonomics
status: APPROVED
slice: 60
short_name: CLI-INSPECTION-AND-ERROR-ERGONOMICS
target_release: 0.8.39
adrs:
  - ADR-0.6.0-cli-scope (#22, amended)
  - ADR-0.8.26-cli-derived-maintenance-boundary (#55, preserved)
  - ADR-0.8.38-cross-process-readonly-lock-coexistence (#108, preserved)
  - ADR-0.8.38-wal-checkpoint-and-stage1-replication (#109, preserved)
  - ADR-0.8.39-low-latency-observability-and-error-ergonomics (#110)
  - ADR-0.8.39-governed-read-catalog (#112)
ledger_authority: seq-457
base_commit: d288bb7ad
date: 2026-12-24
---

# Slice 60 Plan — `CLI-INSPECTION-AND-ERROR-ERGONOMICS` (`seq-457`)

> **Status:** `DRAFT` (planning-only artifact; zero source, test, script, ADR, interface, or release-state edits made). Every line anchor and count below is verified read-only against `/mnt/data/worktrees/fathomdb-0.8.39` (`dev/0.8.39` @ `d288bb7ad`, post-Slice `52`).
>
> **Pre-RED Prerequisite:** `dev/plans/0.8.39/plan.md:57,86` schedules Slice `60` after Slice `53` (`CANDLE-CPU-BATCH-PACING-AND-CONSUMER-CHECK`). At `d288bb7ad`, Slice `53` has not yet landed. Re-verify cited anchors against post-Slice-`53` `HEAD` and pass independent `TIER_DEEP` plan review before starting TDD RED.

---

## 1. Slice Prep — Goals, Non-Goals & Ground-Truth Findings

### 1.1 Goals

1. **Single-source error classification in `fathomdb-engine` (`+0` new deps, `+0` pin churn):** Add `category_label(&self) -> &'static str` and `is_retryable(&self) -> bool` on `EngineError` (and companion `category_label` / `is_retryable` on `EngineOpenError` so `engine_open_error_json` and `doctor compact`'s inline `EngineOpenError` error arm avoid a second duplicate table) in `src/rust/crates/fathomdb-engine/src/errors.rs`. Delegate `fathomdb-sdk/src/error.rs` to those single-source methods with **zero behavior drift** across all `ErrorKind::ALL = 50` classes and instance-level refinements.
2. **Add two live read-only operator inspection verbs (`21 -> 23` doctor verbs, `9 -> 11` live RO verbs):** Wire `fathomdb doctor catalog [--json] <db_path>` (`DoctorCommand::Catalog(SimpleDoctorArgs)`) and `fathomdb doctor metrics [--json] <db_path>` (`DoctorCommand::Metrics(SimpleDoctorArgs)`) via `run_doctor_verb_readonly` (`Engine::open_readonly` -> `e.read_catalog()` / `e.metrics_snapshot()`), preserving `doctor status` / `Engine::status()` strictly SQLite-lock-free, `D01` scope posture, and exit codes `0 / 70 / 71`.
3. **Additive structured JSON error ergonomics (zero legacy breaks):** Add `"category"` (`"transient" | "caller" | "capacity" | "fatal"`) and `"is_retryable"` (`bool`) to `emit_engine_error_with_outcome`, `engine_open_error_json`, and `doctor compact`'s `EngineOpenError` error JSON path, plus static zero-echo `"field"` (`string | null`) and `"reason"` (`string`) on `EngineError::WriteValidation`, strictly preserving all legacy `"code"` strings (`"FDB_DEPENDENCY_TRACE"`, `"FDB_DATA_PLANE_INTEGRITY"`, etc.) and exit classes `0 / 64 / 65 / 66 / 70 / 71`.
4. **Update authoritative governance & interface docs:** Amend `dev/adr/ADR-0.6.0-cli-scope.md` (inline `**Status:**` + dated `## Consequences` bullet per existing convention, preserving Option B rejection and `ADR-0.8.26` read-only posture), update `dev/interfaces/cli.md` (currently `26,620 B`, well within its `51,200 B` cap), and sync `src/rust/crates/fathomdb-cli/src/lib.rs:11-17` doc comment and `src/rust/crates/fathomdb-cli/README.md` verb table (keeping all `0.8.38` install pins intact).
5. **Extend CLI release smoke scripts (without touching `0.8.38` pins):** Extend `scripts/release/smoke/smoke-crates-cli.sh` (`jq`), `scripts/release/smoke/smoke-gh-release-cli.sh` (`python3`), `scripts/tests/test_smoke_scripts.sh`, and `scripts/tests/test_package_cli_binary.sh` to verify `doctor catalog --json`, `doctor metrics --json`, and a missing-DB structured error probe (`exit 70`, zero sidecars, `category == "caller"`, `is_retryable == false`) after `data-plane-integrity`'s zero-mutation snapshot check.

### 1.2 Explicit Non-Goals

- **No `search` / `get` / `list` CLI application query verbs** (`ADR-0.6.0-cli-scope` Option B stays rejected).
- **No legacy `"FDB_*"` error code renames** (`"FDB_DEPENDENCY_TRACE"` at `output.rs:311` and `"FDB_DATA_PLANE_INTEGRITY"` at `output.rs:197,313` remain verbatim).
- **No `fathomdb-sdk` dependency added to `fathomdb-cli/Cargo.toml`** and **no `default-embedder` added to `fathomdb-cli` `[dependencies]` or `[dev-dependencies]`** (avoids bloating builds and model-loader coupling).
- **No governed-surface pin updates (`+0`):** `src/conformance/governed-operation-parity.json` (`66`), `src/conformance/governed-surface-allowlist.json` (`110`), `scripts/governed-surface-pin.json` (`110` allowlist / `5` core / `5` recovery_denylist / `2` runtime_controls, lines `275-280`), `src/rust/crates/fathomdb/tests/governed_surface.rs` (`78` types), and `ErrorKind::ALL` (`50`) remain untouched.
- **No `0.8.39` version bump or public-doc banner flip** (held at `0.8.38` until Slice `80`).
- **No DB mocking** — all CLI/engine integration tests hit real SQLite databases via `tempfile::TempDir` and `env!("CARGO_BIN_EXE_fathomdb")`.
- **No changes to `src/python-cli/`** — the lockstep binary wheel inherits `fathomdb-cli` automatically; version stays `0.8.38` until Slice `80`.
- **No changes to `fathomdb-mcp` (Slice `64`), `fathomdb-inspector` (Slice `68`), or SDK micro-parity / `cross-cutting-change-checklist.md` (Slice `72`).**

### 1.3 Verified Ground-Truth Anchors (`dev/0.8.39` @ `d288bb7ad`)

| File | Verified Lines | Current Fact |
| --- | --- | --- |
| `src/rust/crates/fathomdb-engine/src/errors.rs` | `:132-203`, `:393-569`, `:763-826` | `EngineOpenError` (`18` variants), `EngineError` (`40` default / `41` with `#[cfg(feature = "operator")] DataPlaneIntegrity`), `write_validation` (`:766-768`), `stable_code` (`:774-776`), `error_code_slot` (`:779-825`). Zero `category_label()` / `is_retryable()` today. |
| `src/rust/crates/fathomdb-engine/src/catalog.rs` | `:127-312`, `:357` | `CatalogV1` and all 7 nested DTO structs (`CatalogBoundsV1`, `CatalogKindCountV1`, `CatalogPropertyKeyV1`, `CatalogCollectionEntryV1`, `CatalogProjectionEntryV1`, `CatalogEmbedderSummaryV1`, `CatalogNamespaceCountsV1`). `is_excluded_sensitive_collection` (`:310-312`) hides `erasure_pending_redaction`, `excise_source_audit`, `excise_record_audit`. |
| `src/rust/crates/fathomdb-engine/src/read_api.rs` | `:231-240` | `Engine::read_catalog(&self) -> Result<CatalogV1, EngineError>` on one `DEFERRED` reader tx (`open_readonly`-compatible). |
| `src/rust/crates/fathomdb-engine/src/status.rs` | `:15-28`, `:59-73`, `:87-186` | `Engine::status()` is strictly SQLite-lock-free (`lstat("-wal")`). `Engine::metrics_snapshot()` calls `ensure_open()?`, `status()?`, `counters.extended_snapshot()`, and `read_metrics_storage_gauges()?` when `scope_policy().is_unscoped()`. |
| `src/rust/crates/fathomdb-engine/src/reader_pool.rs` | `:1366-1426` | `read_metrics_storage_gauges_in_tx` reads live on-disk `page_count`, `freelist_count`, `page_size`, `db_bytes`, `fragmentation_ratio`, `projection_lag_rows`, and `owed_physical_erasures_count` in a `DEFERRED` tx. |
| `src/rust/crates/fathomdb-engine/src/telemetry.rs` | `:75-111`, `:115-132`, `:176-217`, `:228-236` | `HistogramSnapshot` (`count`, `sum_us`, `max_us`, `buckets: [u64; 24]`), `ModelDeviceState::as_label()`, `MetricsSnapshot` (`#[non_exhaustive]`), `CounterSnapshot` (7 fields incl. `errors_by_code`). |
| `src/rust/crates/fathomdb-engine/src/open.rs` | `:1761-1767` | `Engine::open_readonly` passes `EmbedderChoice::None` and `EngineConfig::default()` (so `wal_replication_mode == WalReplicationMode::Standard` and `usable_dense_runtime() == false` on CLI cold open). |
| `src/rust/crates/fathomdb-engine/src/properties.rs` | `:71-76` | `PropertyEntityClass::as_str()` (`"node"` / `"edge"`). |
| `src/rust/crates/fathomdb-engine/src/projection_registry.rs` | `:25-31` | `ProjectionRole::as_str()` (`"filterable"` / `"rankable"` / `"searchable"`). |
| `src/rust/crates/fathomdb-engine/src/projection_runtime.rs` | `:42-47`, `:69-76` | `ProjectionRuntimeUnavailabilityReason::as_str()`, `ProjectionStatusDenseReadiness::as_str()`. |
| `src/rust/crates/fathomdb-engine/src/erasure_maintenance.rs` | `:130-161` | `MaintenanceError` (`MaintenanceBusy` -> `"transient"`, `Capacity` -> `"capacity"`, all others incl. `SelfPinnedReader`/`StaleHandle`/`PolicyMismatch` -> `"caller"`). |
| `src/rust/crates/fathomdb-embedder/src/reranker_device_policy.rs` | `:72-94` | `RerankerDevicePolicyError` (`ModelBusy`, `InvalidPolicy`, `Resolution`, `CudaPoolExhausted`, `CudaContextLost`, `CudaPrivateBuildRefused`). |
| `src/rust/crates/fathomdb/src/lib.rs` | `:237-248` | All `Catalog*`, `MetricsSnapshot`, `HistogramSnapshot`, `ModelDeviceState`, `EngineStatus`, and `CounterSnapshot` (`:174`) types are **already re-exported** on `fathomdb`. |
| `src/rust/crates/fathomdb/tests/governed_surface.rs` | `:281-285`, `:300-303` | Pins `78` governed types and `Engine::metrics_snapshot` + `Engine::read_catalog`. Zero facade edits needed. |
| `src/rust/crates/fathomdb-sdk/src/error.rs` | `:271-299`, `:303-377`, `:444`, `:458-509`, `:514-607` | `Error::category()`, `Error::is_retryable()`, `engine_kind`, `open_kind`, `ErrorKind::ALL = 50`, `ErrorCategory` (`Capacity=2, Transient=3, Caller=29, Fatal=16`). |
| `src/rust/crates/fathomdb-sdk/tests/error_classification.rs` | `:12-217` | Exhaustive 50-kind matrix, instance refinements, and zero-echo `WriteValidationError` test. |
| `src/rust/crates/fathomdb-cli/Cargo.toml` | `:28-38`, `:54-63` | Depends on `fathomdb` with `features = ["operator", "legacy-vec0-migrate"]`. No `fathomdb-sdk` regular dep; no `default-embedder` dep. |
| `src/rust/crates/fathomdb-cli/src/lib.rs` | `:11-17`, `:115-156`, `:325-521` | Module doc says `21` doctor verbs; `engine_error_to_outcome` (`:115-143`); `engine_open_error_to_outcome` (`:148-156`); unit tests (`:325-521`). |
| `src/rust/crates/fathomdb-cli/src/cli/args.rs` | `:176-251`, `:349-356` | `DoctorCommand` (`21` variants); `SimpleDoctorArgs` (`--json` + `db_path`). |
| `src/rust/crates/fathomdb-cli/src/cli/doctor.rs` | `:22-355` | `run_doctor`; `compact` error path at `:259-279` (inline `EngineOpenError` JSON); `status` at `:282-308` (omits `wal_replication_mode`); `dump-mutations` at `:314-353`. |
| `src/rust/crates/fathomdb-cli/src/cli/output.rs` | `:25-71`, `:146-277`, `:279-351` | `run_doctor_verb_readonly*`; `emit_engine_error_with_outcome` (`:150-163`); `emit_data_plane_integrity_error*` (`:165-203`); `engine_open_error_json` (`:211-277`); `engine_error_code` (`:279-328`); `engine_open_error_code` (`:330-351`). |
| `src/rust/crates/fathomdb-cli/src/cli/doctor_gpu.rs` | `:990-1020` | `warm-cache` JSON error path (non-`EngineError`/`EngineOpenError`). |
| `src/rust/crates/fathomdb-cli/src/cli/export.rs` | `:62-69` | `export`/`import` JSON error path (`LogicalExportV2Error`). |
| `src/rust/crates/fathomdb-cli/src/cli/migrate.rs` | `:152-183` | `migrate` JSON error path (`MigrateError`). |
| `src/rust/crates/fathomdb-cli/tests/operator_cli.rs` | `:31-47`, `:299-353`, `:861-1011`, `:1119-1429` | `DOCTOR_VERBS` (`14` entries; omits `status` and database-free verbs); `t_036`, `t_037`, `t_s30_*`, `t_s40_doctor_status_*`, `t_s55_p6_*`. |
| `src/rust/crates/fathomdb-cli/tests/parser.rs` | `:409-479` | `all_twenty_doctor_verbs_remain_parseable_alongside_migrate` hardcodes `[&[&str]; 21]` and `assert_eq!(parsed_count, 21)` (`:470-478` check `--wal-warn-bytes 0`). |
| `src/rust/crates/fathomdb-cli/tests/slice56_cli_boundary_fuzz.rs` | `:97-111` | `known_verbs` list (used for 1,200-case randomized clap fuzzing). |
| `src/rust/crates/fathomdb-cli/README.md` | `:87-110` | Doctor verb table (keep `0.8.38` install pins at `:19-28` untouched). |
| `dev/adr/ADR-0.6.0-cli-scope.md` | `:13`, `:57` | Amendment convention: inline `**Status:**` note + dated bullet under `## Consequences`. |
| `dev/interfaces/cli.md` | `:4`, `:66`, `:105-113`, `:245-256`, `:399-403` | `26,620 B` (`24,580 B` headroom under `51,200 B` cap). `target_release: 0.8.38` stays unchanged until Slice `80` (same pattern as Slice `52`). |
| `scripts/release/smoke/smoke-crates-cli.sh` | `:83-111` | Uses `jq`. Asserted structurally by `scripts/tests/test_smoke_scripts.sh:91-101,506-521`. |
| `scripts/release/smoke/smoke-gh-release-cli.sh` | `:268-316` | Uses `python3` (Windows-portable). Exercised by `scripts/tests/test_package_cli_binary.sh:32-72,435-455`. |
| `scripts/governed-surface-pin.json` | `:275-280` | `allowlist: 110`, `core: 5`, `recovery_denylist: 5`, `runtime_controls: 2`. |

### 1.4 Subtle Traps & Discrepancies Caught During Planning

1. **Nested CUDA error arms inside `EngineError` and `EngineOpenError`:** In `fathomdb-sdk/src/error.rs:311-312` and `:365-369`, `EngineError::RerankerDevicePolicy(err)` and `EngineOpenError::{Embedder, RerankerDevicePolicy}(err)` unwrap `CudaPoolExhausted` (`"capacity"`, `true`) and `CudaContextLost | CudaPrivateBuildRefused` (`"fatal"`, `false`). Notice also that direct `EngineError::RerankerDevicePolicy(ModelBusy)` and `EngineOpenError::RerankerDevicePolicy(ModelBusy)` return `ErrorKind::RerankerDevicePolicy` (`"caller"`, `false`) in `engine_kind` / `open_kind` (whereas `From<RerankerDevicePolicyError> for EngineError` converts `ModelBusy` to `EngineError::Overloaded` -> `"capacity"`, `true`). The single-source methods in `fathomdb-engine/src/errors.rs` MUST preserve that exact mapping.
2. **`EngineError::DataPlaneIntegrity` (`#[cfg(feature = "operator")]`) and `EngineError::Closing`:**
   - `fathomdb-sdk/src/error.rs:349` maps `DataPlaneIntegrity(_)` to `ErrorKind::Engine` (`"fatal"`, `false`), while `fathomdb-cli/src/cli/output.rs:168` exits `71` on `InspectionNotQuiescent`. Leave `emit_data_plane_integrity_error_fields` (`output.rs:188-203`, `MTP-O1` schema) unchanged so we neither contradict `exit 71` nor alter `fathomdb-sdk` classification.
   - `EngineError::Closing` exits `71` (`LOCK_HELD`, `lib.rs:117`) in the CLI, while `ADR-0.8.39 #110` and `fathomdb-sdk/tests/error_classification.rs:110` classify `Closing` as `"fatal"` / `is_retryable: false`. **Do not** flip `Closing` to `"transient"`; document the intentional exit-code vs. error-category split in `dev/interfaces/cli.md`.
3. **Cold-open CLI `Engine::open_readonly` semantics (`open.rs:1761-1767`):**
   - `doctor catalog`: runs with `EmbedderChoice::None`, so `embedder.runtime_available` is always `false`, `embedder.runtime_unavailability_reason` is always `"no_runtime"`, and any vector-declared projection reports `dense_readiness: "unavailable"` even while a live writer process has an embedder loaded. Stored profile metadata (`profile_configured`, `profile_name`, `profile_revision`, `dimension`, `quant_mode`) is live from SQLite.
   - `doctor metrics`: `EngineStatus.wal_replication_mode` is **not persisted** on disk and always reads `Standard` on cold open; therefore `doctor metrics --json` **omits `status.wal_replication_mode`** (matching `doctor status` at `doctor.rs:289-304` and `operator_cli.rs:1191-1193`). Per-process counters/histograms/queues/device states are cold-open values (`0` / `"unloaded"` / `null`), while `status.wal_bytes`, `status.wal_exists`, `status.is_readonly`, `db_bytes`, `page_count`, `freelist_count`, `page_size`, `fragmentation_ratio`, `projection_lag_rows`, and `owed_physical_erasures_count` are **live on-disk gauges**.
   - **SQLite-lock-free distinction:** `Engine::status()` (used by `doctor status`) executes zero SQLite queries and never enters `maintenance_admission`; `Engine::metrics_snapshot()` (used by `doctor metrics`) composes `Engine::status()` **plus** `ensure_open()?` and a `DEFERRED` SQLite reader transaction for storage/lag/erasure gauges. Both CLI verbs acquire shared `<db>.rlock` via `Engine::open_readonly`.
4. **Smoke-script snapshot trap:** Both `smoke-crates-cli.sh` (`:88,99-107`, snapshots `'' '.lock' '-wal' '-shm' '-journal'`) and `smoke-gh-release-cli.sh` (`:287,297-312`, snapshots `"" ".lock" ".rlock" "-wal" "-shm" "-journal"`) snapshot product files before and after `doctor data-plane-integrity --json "$DB"`. Place `doctor catalog`, `doctor metrics`, and the missing-DB probe strictly **after** `data-plane-integrity`'s `AFTER="$(snapshot_product_files)"` assertion so `open_readonly` sidecars (`.rlock`/`-shm`) cannot drift the snapshot.
5. **No `fathomdb-cli` `jq` drift:** Preserve `jq` in `smoke-crates-cli.sh` and `python3` in `smoke-gh-release-cli.sh` (Windows archive smoke compatibility).
6. **Existing test assertion check:** Verified via repo grep — no existing test in `fathomdb-cli/tests/` asserts closed exact keysets on `emit_engine_error_with_outcome` or `engine_open_error_json`. Only `t_040a_dump_schema_cli_emits_locked_top_level_keys` (`operator_cli.rs:580`) checks `dump-schema` keys, which are unchanged.

---

## 2. Draft Requirements & Acceptance Criteria (Slice-Local)

| ID | Requirement | Acceptance Criteria (Verifiable) |
| --- | --- | --- |
| `S60-REQ-01` | Single-source error classification | `EngineError::category_label(&self) -> &'static str`, `EngineError::is_retryable(&self) -> bool`, `EngineOpenError::category_label(&self) -> &'static str`, and `EngineOpenError::is_retryable(&self) -> bool` live in `fathomdb-engine/src/errors.rs` returning only `{"transient", "caller", "capacity", "fatal"}` (`is_retryable == matches!(label, "transient" \| "capacity")`). `fathomdb-sdk/src/error.rs` delegates `Self::Engine` and `Self::Open` to them with zero behavior drift (`fathomdb-sdk/tests/error_classification.rs` passes unaltered across all 50 `ErrorKind`s and refinements). Zero `fathomdb-sdk` dep added to `fathomdb-cli`. |
| `S60-REQ-02` | `doctor catalog [--json] <db_path>` | Added as `DoctorCommand::Catalog(SimpleDoctorArgs)` routed through `run_doctor_verb_readonly` -> `e.read_catalog()`. Emits one compact JSON object with `verb: "catalog"` matching `CatalogV1` fields (Section 3.2). Exits `0` on success (even on empty store or `exact: false`), `70` on missing/corrupt DB (creating zero files/sidecars), `71` under exclusive `.rlock`. Coexists concurrently with an active writer. Preserves `D01` sensitive-collection redaction (`erasure_pending_redaction`, `excise_source_audit`, `excise_record_audit` report `payload_available: false, scoped_entry_count: null`). Rejects `--accept-data-loss`. |
| `S60-REQ-03` | `doctor metrics [--json] <db_path>` | Added as `DoctorCommand::Metrics(SimpleDoctorArgs)` routed through `run_doctor_verb_readonly` -> `e.metrics_snapshot()`. Emits one compact JSON object with `verb: "metrics"`, `counter_scope: "process_cold_open"`, `status` omitting non-persisted `wal_replication_mode`, and full `MetricsSnapshot` fields (Section 3.3). Exits `0` on success, `70` on missing/corrupt DB (zero sidecars) or non-regular `-wal`, `71` under exclusive `.rlock`. Coexists concurrently with an active writer. `doctor status` and `Engine::status()` remain unchanged and strictly SQLite-lock-free. Rejects `--accept-data-loss`. |
| `S60-REQ-04` | Additive structured JSON error keys | `emit_engine_error_with_outcome`, `engine_open_error_json`, and `doctor compact`'s inline `EngineOpenError` error object include additive `"category"` and `"is_retryable"` keys sourced from `EngineError` / `EngineOpenError`. `EngineError::WriteValidation { field, reason }` additionally emits static zero-echo `"field"` (`string \| null`) and `"reason"` (`string`). Legacy `"code"` values (`"FDB_DEPENDENCY_TRACE"`, `"FDB_DATA_PLANE_INTEGRITY"`, etc.) and exit classes `0 / 64 / 65 / 66 / 70 / 71` are unchanged. Zero caller payload echoes in `WriteValidation` JSON. |
| `S60-REQ-05` | ADR & interface docs in lockstep | `dev/adr/ADR-0.6.0-cli-scope.md` amended (Option B stays rejected; `ADR-0.8.26` single mutable exception preserved). `dev/interfaces/cli.md` updated (`21 -> 23` doctor verbs, `9 -> 11` live RO verbs, schemas, cold-open semantics, `Closing` / `DataPlaneIntegrity` exit-vs-category note, `<= 51,200 B`). `fathomdb-cli/src/lib.rs:11-17` and `fathomdb-cli/README.md` verb table updated without altering any `0.8.38` install pin. |
| `S60-REQ-06` | Smoke script parity | `smoke-crates-cli.sh` (`jq`) and `smoke-gh-release-cli.sh` (`python3`) verify `doctor catalog --json`, `doctor metrics --json`, and a missing-DB error probe (`exit 70`, zero sidecars, `category == "caller"`, `is_retryable == false`) after `data-plane-integrity`'s snapshot check. `test_smoke_scripts.sh` and `test_package_cli_binary.sh` cover the additions with negative controls. |

---

## 3. Architecture & Exact Wire Contracts

### 3.1 Single-Source Error Classification (`src/rust/crates/fathomdb-engine/src/errors.rs` & `fathomdb-sdk/src/error.rs`)

Add a single private helper module-local constant/bool pair (zero new public types on `fathomdb-engine` or `fathomdb` facade, so `+0` allowlist members):

```rust
// Inside `impl EngineError` in `src/rust/crates/fathomdb-engine/src/errors.rs`:
/// Stable lowercase programmatic error category matching `fathomdb_sdk::ErrorCategory`
/// (`"transient"`, `"caller"`, `"capacity"`, or `"fatal"`, `ADR-0.8.39 #110`).
#[must_use]
pub fn category_label(&self) -> &'static str { /* exhaustive match over 40/41 variants */ }

/// Whether retrying the operation may succeed (`category_label()` is
/// `"transient"` or `"capacity"`).
#[must_use]
pub fn is_retryable(&self) -> bool {
    matches!(self.category_label(), "transient" | "capacity")
}

// Inside `impl EngineOpenError` in `src/rust/crates/fathomdb-engine/src/errors.rs`:
/// Stable lowercase programmatic error category matching `fathomdb_sdk::ErrorCategory`
/// (`"transient"`, `"caller"`, `"capacity"`, or `"fatal"`, `ADR-0.8.39 #110`).
#[must_use]
pub fn category_label(&self) -> &'static str { /* exhaustive match over 18 variants */ }

/// Whether retrying the open may succeed (`category_label()` is
/// `"transient"` or `"capacity"`).
#[must_use]
pub fn is_retryable(&self) -> bool {
    matches!(self.category_label(), "transient" | "capacity")
}
```

#### Exhaustive `EngineError::category_label()` Matrix (`40` default / `41` `operator`)

| Variant(s) | Label | `is_retryable` | Instance Rule (Exact Match to `fathomdb-sdk/src/error.rs`) |
| --- | --- | --- | --- |
| `Overloaded`, `CudaPoolExhausted { .. }` | `"capacity"` | `true` | Unconditional |
| `Scheduler` | `"transient"` | `true` | Unconditional |
| `Maintenance(me)` | `"transient"` / `"capacity"` / `"caller"` | `true` / `true` / `false` | `MaintenanceBusy => "transient"`, `Capacity => "capacity"`, `_ => "caller"` |
| `FrozenRead(fe)` | `"transient"` / `"caller"` | `true` / `false` | `fe.reason == FrozenReadErrorReason::StateDrifted => "transient"`, `_ => "caller"` |
| `ErasureIncomplete { stage, .. }` | `"transient"` / `"caller"` | `true` / `false` | `matches!(stage.as_str(), "wal_checkpoint" \| "telemetry_redaction") => "transient"`, `_ => "caller"` |
| `RerankerDevicePolicy(err)` | `"capacity"` / `"fatal"` / `"caller"` | `true` / `false` / `false` | `CudaPoolExhausted { .. } => "capacity"`, `CudaContextLost { .. } \| CudaPrivateBuildRefused { .. } => "fatal"`, `ModelBusy \| InvalidPolicy(_) \| Resolution(_) => "caller"` |
| `EmbedderNotConfigured`, `EmbedderRequired(_)`, `KindNotVectorIndexed`, `EmbedderDimensionMismatch { .. }`, `OpStore`, `WriteValidation { .. }`, `SchemaValidation`, `Provenance(_)`, `Dependency(_)`, `DependencyClosure(_)`, `Actuation(_)`, `Page(_)`, `Evidence(_)`, `DependencyTrace(_)`, `GraphExpansion(_)`, `InvalidFilter { .. }`, `InvalidArgument { .. }`, `IllegalTransition { .. }`, `NotLifecycleAddressable { .. }`, `ProjectionDestructive { .. }`, `ScopeViolation { .. }`, `ReadOnly` | `"caller"` | `false` | Unconditional (`22` variants) |
| `Storage`, `Projection`, `Vector`, `Embedder`, `CudaContextLost { .. }`, `CudaPrivateBuildRefused { .. }`, `ProjectionGeneration(_)`, `Closing`, `Extractor`, `Consolidator`, `VectorEquivalenceMismatch { .. }` | `"fatal"` | `false` | Unconditional (`11` variants; `Closing` stays `"fatal"` per `ADR #110` despite CLI exit `71`) |
| `#[cfg(feature = "operator")] DataPlaneIntegrity(_)` | `"fatal"` | `false` | Matches `fathomdb-sdk/src/error.rs:349` (`_ => ErrorKind::Engine`) |

#### Exhaustive `EngineOpenError::category_label()` Matrix (`18` variants)

| Variant(s) | Label | `is_retryable` | Instance Rule |
| --- | --- | --- | --- |
| `CudaPoolExhausted { .. }` | `"capacity"` | `true` | Unconditional |
| `DatabaseLocked { .. }` | `"transient"` | `true` | Unconditional |
| `Embedder(err)` | `"capacity"` / `"fatal"` | `true` / `false` | `CudaPoolExhausted { .. } => "capacity"`, `CudaContextLost { .. } \| CudaPrivateBuildRefused { .. } => "fatal"`, `_ => "fatal"` (handles `#[non_exhaustive]`) |
| `RerankerDevicePolicy(err)` | `"capacity"` / `"fatal"` / `"caller"` | `true` / `false` / `false` | `CudaPoolExhausted { .. } => "capacity"`, `CudaContextLost { .. } \| CudaPrivateBuildRefused { .. } => "fatal"`, `ModelBusy \| InvalidPolicy(_) \| Resolution(_) => "caller"` |
| `RuntimeConfiguration(_)`, `EngineConfiguration(_)`, `DatabaseNotFound { .. }`, `EmbedderIdentityMismatch { .. }`, `EmbedderDimensionMismatch { .. }`, `EmbedDevicePolicy(_)` | `"caller"` | `false` | Unconditional |
| `Corruption(_)`, `IncompatibleSchemaVersion { .. }`, `MigrationError { .. }`, `VectorEquivalenceMismatch { .. }`, `VectorVerification { .. }`, `CudaContextLost { .. }`, `CudaPrivateBuildRefused { .. }`, `Io { .. }` | `"fatal"` | `false` | Unconditional |

*(Use a small shared helper `fn reranker_category_label(err: &RerankerDevicePolicyError) -> &'static str` inside `errors.rs` so the reranker match isn't duplicated between `EngineError` and `EngineOpenError`. No wildcard `_` on `EngineError` or `EngineOpenError` itself so adding a future variant fails to compile!)*

#### Delegation in `src/rust/crates/fathomdb-sdk/src/error.rs`

```rust
fn parse_category_label(label: &str) -> ErrorCategory {
    match label {
        "transient" => ErrorCategory::Transient,
        "caller" => ErrorCategory::Caller,
        "capacity" => ErrorCategory::Capacity,
        "fatal" => ErrorCategory::Fatal,
        other => {
            debug_assert!(false, "unexpected EngineError/EngineOpenError category_label: {other}");
            ErrorCategory::Fatal
        }
    }
}

pub fn category(&self) -> ErrorCategory {
    match self {
        Self::Engine(error) => parse_category_label(error.category_label()),
        Self::Open(error) => parse_category_label(error.category_label()),
        Self::RuntimeConfiguration(_) => ErrorKind::RuntimeConfiguration.category(),
        Self::Sdk { kind: ErrorKind::ErasureIncomplete, .. } => ErrorCategory::Caller,
        Self::Sdk { kind, .. } => kind.category(),
        Self::Cuda(details) => details.kind().category(),
    }
}
```

- `Error::is_retryable(&self)` stays `self.category().is_retryable()` (delegation guarantees agreement!).
- `ErrorKind::category(self)` stays unchanged for standalone `ErrorKind` values (and for `Self::Sdk` / `Self::Cuda` / `Self::RuntimeConfiguration`).
- Add a unit test in `fathomdb-engine/src/errors.rs` checking `category_label()` + `is_retryable()` for every variant class (both default and `#[cfg(feature = "operator")] DataPlaneIntegrity`, run via `cargo test -p fathomdb-engine --features operator --lib errors::`), AND a parity test in `fathomdb-sdk/tests/error_classification.rs` asserting `Error::from(e).category().as_str() == e.category_label()` and `Error::from(e).is_retryable() == e.is_retryable()` for representative `EngineError` and `EngineOpenError` variants (including `RerankerDevicePolicy(ModelBusy)`, `RerankerDevicePolicy(CudaPoolExhausted)`, `Embedder(CudaPoolExhausted)`, `FrozenRead`, `Maintenance`, `ErasureIncomplete` — **never** put `#[cfg(feature = "operator")]` inside `fathomdb-sdk`, which declares no `operator` feature and would fail `clippy -D warnings` `unexpected_cfgs`; verify `DataPlaneIntegrity` in `fathomdb-engine/src/errors.rs` and `fathomdb-cli/src/lib.rs`).
- Keep `Error::from(EngineError::...)` `From` impl (`fathomdb-sdk/src/error.rs:404-411`) untouched; `Error::Engine(EngineError::RerankerDevicePolicy(...))` direct construction continues to work identically.

### 3.2 `fathomdb doctor catalog [--json] <db_path>` JSON Envelope

Reuses `SimpleDoctorArgs` (`args.rs:349-356`) and `run_doctor_verb_readonly(&args.db_path, "catalog", |e| ...)`. Constructs `serde_json::json!({ ... })` manually inside `catalog_report_json` (only `CatalogKindCountV1` derives `Serialize`; `CatalogV1` and the other 6 nested structs are `#[non_exhaustive]` non-`Serialize` DTOs; uses existing `.as_str()` helpers on `PropertyEntityClass`, `ProjectionRole`, `ProjectionStatusDenseReadiness`, and `ProjectionRuntimeUnavailabilityReason`).

```json
{
  "verb": "catalog",
  "schema_version": 1,
  "db_schema_version": 41,
  "exact": true,
  "time_capped": false,
  "collections_complete": true,
  "projections_complete": true,
  "kinds_complete": true,
  "edge_kinds_complete": true,
  "property_keys_complete": true,
  "operational_groups_complete": true,
  "bounds": {
    "section_item_cap": 200,
    "row_scan_cap": 100000,
    "response_byte_cap": 2097152,
    "name_preview_bytes": 4096,
    "work_deadline_ms": 25000,
    "examined": 0,
    "metadata_bytes": 65536,
    "reserved_envelope_bytes": 65536
  },
  "kinds": [
    { "kind": "doc", "name_complete": true, "count": 1, "exact": true }
  ],
  "edge_kinds": [],
  "property_keys": [
    {
      "entity_class": "node",
      "key": "tag",
      "name_complete": true,
      "declared_filterable": true,
      "declared_searchable": false
    }
  ],
  "operational_collections": [
    {
      "name": "erasure_pending_redaction",
      "name_complete": true,
      "mode": "append_only_log",
      "engine_owned": true,
      "payload_available": false,
      "scoped_entry_count": null,
      "count_exact": true
    }
  ],
  "projections": [
    {
      "entity_class": "node",
      "name": "tag",
      "name_complete": true,
      "roles": ["filterable"],
      "fts": false,
      "vector": false,
      "dense_readiness": "not_declared"
    }
  ],
  "embedder": {
    "runtime_available": false,
    "runtime_unavailability_reason": "no_runtime",
    "profile_configured": true,
    "profile_name": "fathomdb-bge-small-en-v1.5",
    "profile_revision": "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a",
    "dimension": 384,
    "quant_mode": "bin1_sq8_f32"
  },
  "namespace_counts": {
    "nodes": 1,
    "edges": 0,
    "operational_state_entries": 0,
    "operational_mutation_entries": 0,
    "nodes_exact": true,
    "edges_exact": true,
    "operational_state_exact": true,
    "operational_mutations_exact": true
  }
}
```

- **Exit codes:** `0` on success (including empty store or truncated `exact: false`), `70` on absent/corrupt DB (zero sidecars created), `71` when exclusive `.rlock` is held.
- **Note on `D01` posture:** The CLI opens unscoped (`ScopePolicy::default()`), so canonical node/edge counts cover all scopes in the store (matching `dump-row-counts` and `orphan-provenance`), while sensitive erasure/excise audit collections (`erasure_pending_redaction`, `excise_source_audit`, `excise_record_audit`) still stay redacted by `read_catalog_in_tx` (`payload_available: false`, `scoped_entry_count: null`).
- **Note on cold-open `embedder`:** Because `Engine::open_readonly` passes `EmbedderChoice::None`, `embedder.runtime_available` is always `false` (`runtime_unavailability_reason: "no_runtime"`) and vector-declared projections report `dense_readiness: "unavailable"` even while a live writer has an embedder loaded.

### 3.3 `fathomdb doctor metrics [--json] <db_path>` JSON Envelope

Reuses `SimpleDoctorArgs` and `run_doctor_verb_readonly(&args.db_path, "metrics", |e| ...)`. Constructs `serde_json::json!({ ... })` manually inside `metrics_report_json` (`MetricsSnapshot` and `CounterSnapshot` do not derive `Serialize`, and `ModelDeviceState` MUST be serialized via `.as_label()` rather than `serde_json` so CUDA renders as `"cuda:n"` instead of `{"cuda": n}`), **omitting non-persisted `status.wal_replication_mode`** (matching `doctor status` at `doctor.rs:289-304`) and adding `"counter_scope": "process_cold_open"` so scripts never mistake zeroed cold-open counters for live writer totals.

```json
{
  "verb": "metrics",
  "counter_scope": "process_cold_open",
  "status": {
    "wal_bytes": 0,
    "wal_exists": false,
    "wal_warning_threshold_bytes": 67108864,
    "wal_growth_warning": false,
    "is_readonly": true
  },
  "counters": {
    "queries": 0,
    "writes": 0,
    "write_rows": 0,
    "errors_by_code": {},
    "admin_ops": 0,
    "cache_hit": 0,
    "cache_miss": 0
  },
  "degradations_by_reason": {},
  "soft_fallback_count": 0,
  "rerank_fallback_count": 0,
  "frozen_read_state_drifted_count": 0,
  "projection_lag_rows": 0,
  "projection_queue_depth": 0,
  "projection_commit_failures": 0,
  "embed_dispatch_queue_depth": 0,
  "embed_dispatch_active": 0,
  "overloaded_rejections": 0,
  "storage_gauges_available": true,
  "db_bytes": 163840,
  "page_count": 40,
  "freelist_count": 0,
  "page_size": 4096,
  "fragmentation_ratio": 0.0,
  "wal_checkpoint_busy_count": 0,
  "incremental_vacuum_pages_reclaimed": 0,
  "reader_pool_busy_count": 0,
  "dropped_events": 0,
  "write_commit": { "count": 0, "sum_us": 0, "max_us": 0, "buckets": [0, 0, "... (24 u64s)"] },
  "writer_lock_wait": { "count": 0, "sum_us": 0, "max_us": 0, "buckets": [0, 0, "... (24 u64s)"] },
  "embed_dispatch_wait": { "count": 0, "sum_us": 0, "max_us": 0, "buckets": [0, 0, "... (24 u64s)"] },
  "reader_pool_wait": { "count": 0, "sum_us": 0, "max_us": 0, "buckets": [0, 0, "... (24 u64s)"] },
  "mean_device": "unloaded",
  "cls_device": "unloaded",
  "reranker_device": "unloaded",
  "models_loaded_bitmap": 0,
  "release_models_calls": 0,
  "release_models_busy_rejections": 0,
  "tegra_pool_used_bytes": null,
  "tegra_pool_reserved_bytes": null,
  "cuda_pool_exhausted_count": 0,
  "cuda_context_lost_count": 0,
  "owed_physical_erasures_count": 0,
  "erasure_incomplete_by_stage": {},
  "actuation_idempotent_replay_count": 0
}
```

- **Live on-disk gauges on CLI cold open:** `status.{wal_bytes, wal_exists, wal_warning_threshold_bytes, wal_growth_warning, is_readonly}`, `storage_gauges_available` (`true` for unscoped CLI), `db_bytes`, `page_count`, `freelist_count`, `page_size`, `fragmentation_ratio`, `projection_lag_rows`, `owed_physical_erasures_count`.
- **Cold-open per-process fields (zeroed / `"unloaded"` / `null` in single-shot CLI invocations):** `counters.*`, `degradations_by_reason`, `soft_fallback_count`, `rerank_fallback_count`, `frozen_read_state_drifted_count`, `projection_queue_depth`, `projection_commit_failures`, `embed_dispatch_*`, `overloaded_rejections`, `wal_checkpoint_busy_count`, `incremental_vacuum_pages_reclaimed`, `reader_pool_busy_count`, `dropped_events`, the 4 histograms (`write_commit`, `writer_lock_wait`, `embed_dispatch_wait`, `reader_pool_wait`), `mean_device`/`cls_device`/`reranker_device`, `models_loaded_bitmap`, `release_models_*`, `tegra_pool_*_bytes`, `cuda_*_count`, `erasure_incomplete_by_stage`, `actuation_idempotent_replay_count`.
- **Exit codes:** `0` on success, `70` on absent/corrupt DB (zero sidecars) or non-regular `-wal`, `71` when exclusive `.rlock` is held.

### 3.4 Additive JSON Error Paths Inventory (All `status == "error"` Emitters in `fathomdb-cli`)

| Emitter | Location | Error Type | Slice `60` Change |
| --- | --- | --- | --- |
| `emit_engine_error_with_outcome` | `output.rs:150-163` | `&EngineError` | Add `"category": err.category_label()`, `"is_retryable": err.is_retryable()`; on `EngineError::WriteValidation { field, reason }` also add `"field": field` (`string \| null`) and `"reason": reason` (`string`). Preserve `"code"` verbatim (incl. `"FDB_DEPENDENCY_TRACE"`, `"FDB_DATA_PLANE_INTEGRITY"`). |
| `engine_open_error_json` | `output.rs:211-277` | `&EngineOpenError` | Add `"category": err.category_label()`, `"is_retryable": err.is_retryable()`. Preserve `"code"`, `"detail"`, `"reason"` (on `VectorEquivalenceMismatch`), and all 5 `VectorVerification` fields verbatim. |
| `doctor compact` inline error | `doctor.rs:259-279` | `EngineOpenError` | Add `"category": err.category_label()`, `"is_retryable": err.is_retryable()`. Preserve legacy `"code"` (`E_LOCK_HELD` / `E_SCHEMA_VERSION_MISMATCH` / `recovery_hint.code` / `E_COMPACT_FAILED`), `"message"`, and exit codes `65 / 70 / 71`. |
| `emit_data_plane_integrity_error_fields` | `output.rs:188-203` | `DataPlaneIntegrityErrorReasonV1` | **Unchanged** (preserves `fathomdb.doctor.data-plane-integrity.v1` `MTP-O1` schema; avoids mismatching `exit 71` `inspection_not_quiescent` with `fathomdb-sdk`'s `"fatal"` fallback for `DataPlaneIntegrity`). |
| `migration-history` / `verify-export` / `warm-cache` / `export` / `import` / `migrate` | `doctor.rs:190-201,217-238`, `doctor_gpu.rs:990-1020`, `export.rs:62-69`, `migrate.rs:152-183` | Non-`EngineError` / non-`EngineOpenError` | **Unchanged** (distinct operator error enums outside `EngineError` / `EngineOpenError` scope). |

Example `emit_engine_error_with_outcome` payload for `EngineError::WriteValidation`:

```json
{
  "status": "error",
  "verb": "excise-source",
  "code": "WriteValidationError",
  "category": "caller",
  "is_retryable": false,
  "field": "source_id",
  "reason": "empty_or_whitespace",
  "detail": "write validation error: source_id: empty_or_whitespace"
}
```

Example `engine_open_error_json` payload for missing DB (`doctor catalog --json /missing.fdb`):

```json
{
  "status": "error",
  "verb": "catalog",
  "code": "DatabaseNotFoundError",
  "category": "caller",
  "is_retryable": false,
  "detail": "database not found at /missing.fdb"
}
```

Example `engine_open_error_json` payload for lock held (`exit 71`):

```json
{
  "status": "error",
  "verb": "metrics",
  "code": "DatabaseLockedError",
  "category": "transient",
  "is_retryable": true,
  "detail": "database is locked by process 12345"
}
```

---

## 4. Commit & TDD RED -> GREEN Sequence (4 Clean Commits)

Use an isolated worktree if concurrent writers exist; otherwise serialize on `dev/0.8.39`. Re-verify all line anchors post-Slice-`53` before Commit 1.

1. **Commit 1 (`W60-1` — Single-source `EngineError` / `EngineOpenError` classification):**
   - **RED:** Add unit tests in `src/rust/crates/fathomdb-engine/src/errors.rs` covering every `EngineError` (`40`/`41`) and `EngineOpenError` (`18`) class plus inner `RerankerDevicePolicyError` (`ModelBusy`, `CudaPoolExhausted`, `CudaContextLost`, `CudaPrivateBuildRefused`), `RuntimeEmbedderError`, `FrozenRead`, `Maintenance`, and `ErasureIncomplete` refinements. Add parity assertions in `src/rust/crates/fathomdb-sdk/tests/error_classification.rs` comparing `Error::from(...)` against `EngineError::category_label()`/`is_retryable()` and `EngineOpenError::category_label()`/`is_retryable()`.
   - **GREEN:** Implement `reranker_category_label`, `EngineError::{category_label, is_retryable}`, and `EngineOpenError::{category_label, is_retryable}` in `fathomdb-engine/src/errors.rs`. Delegate `fathomdb-sdk/src/error.rs:271-292` cleanly to `error.category_label()` via `parse_category_label` with zero behavior drift.
2. **Commit 2 (`W60-2` — `doctor catalog`, `doctor metrics`, and additive JSON error keys):**
   - **RED:**
     - `fathomdb-cli/tests/parser.rs`: update `all_twenty_doctor_verbs_remain_parseable_alongside_migrate` to `23` verbs (rename to `all_twenty_three_doctor_verbs_remain_parseable_alongside_migrate`), assert `doctor catalog --accept-data-loss` and `doctor metrics --accept-data-loss` fail parse.
     - `fathomdb-cli/src/lib.rs`: add unit tests for `emit_engine_error_with_outcome` (via a `#[cfg(test)]` `engine_error_json(verb, err)` helper so tests assert JSON directly without stdout capture!) covering `"category"`, `"is_retryable"`, `WriteValidation` with `field: Some(...)` and `field: None` (zero-echo sentinel check), legacy `"FDB_DEPENDENCY_TRACE"` and `"FDB_DATA_PLANE_INTEGRITY"` (also asserting `DataPlaneIntegrity`'s `"fatal"`/`false` parity), `Closing` (`"fatal"`, `false`, exit `71`), and `engine_open_error_json` (`DatabaseNotFound` `"caller"`/`false`, `DatabaseLocked` `"transient"`/`true`, `Corruption` `"fatal"`/`false`, `VectorVerification` preserving all 5 fields). Add unit tests for `catalog_report_json` (obtaining real `CatalogV1` instances via `TempDir` + `Engine::open_readonly` because all 8 catalog DTOs are `#[non_exhaustive]` — using `fathomdb-engine` `test-hooks` `set_catalog_row_scan_cap_for_test` for `exact: false` and `rusqlite` dev-dep to seed `erasure_pending_redaction`, verifying redacted sensitive collection and `embedder.runtime_available: false`) and `metrics_report_json` (real `TempDir` + `Engine::open_readonly`, verifying `counter_scope`, omitted `status.wal_replication_mode`, `"cuda:n"`/`.as_label()` formatting, and 24-bucket histograms).
     - `fathomdb-cli/tests/operator_cli.rs`: add `"catalog"` and `"metrics"` to `DOCTOR_VERBS` (`t_040a`, `t_040b`, `t_036`, `t_037` pick them up automatically); add `t_s60_doctor_catalog_and_metrics_live_ro_and_errors` covering: (a) empty store `exit 0`; (b) seeded real DB with nodes, edges, declared `F3` filterable/searchable property, user `append_only_log` collection, and `erasure_pending_redaction` row verifying `payload_available: false, scoped_entry_count: null`; (c) concurrent live `Engine::open` writer coexistence (`wal_bytes > 0` reflected live while `counters.writes == 0` and `status.wal_replication_mode` is absent on `metrics` even when writer uses `ExternalLitestream`, and `embedder.runtime_available == false` on `catalog`); (d) missing DB `exit 70` with zero file/`.rlock`/`.lock` sidecars and `category == "caller", is_retryable == false`; (e) exclusive `.rlock` held `exit 71` with `category == "transient", is_retryable == true`; (f) corrupt `-wal` symlink on `doctor metrics` `exit 70` with `code == "IoError"` (from `validate_sqlite_sidecars` in `open.rs:703-707`), `category == "fatal"`, `is_retryable == false` (plus optional in-process post-open `-wal` swap check for `EngineError::Storage` if desired); (g) `doctor compact` locked `exit 71` emitting `code == "E_LOCK_HELD", category == "transient", is_retryable == true`.
     - `fathomdb-cli/tests/slice56_cli_boundary_fuzz.rs`: add `&["doctor", "catalog"]` and `&["doctor", "metrics"]` to `known_verbs`.
   - **GREEN:** Add `DoctorCommand::Catalog(SimpleDoctorArgs)` and `DoctorCommand::Metrics(SimpleDoctorArgs)` in `args.rs`, serialize `catalog_report_json` and `metrics_report_json` (plus `engine_error_json` helper) in `output.rs`, wire both arms in `doctor.rs`, add `"category"`/`"is_retryable"` (+ `WriteValidation` `"field"`/`"reason"`) to `emit_engine_error_with_outcome`, `engine_open_error_json`, and `doctor.rs:259-279` (`compact`). Update `fathomdb-cli/src/lib.rs:11-17` doc comment (`21 -> 23`).
3. **Commit 3 (`W60-3` — ADR amendment, interface contract & crate README):**
   - Amend `dev/adr/ADR-0.6.0-cli-scope.md` (inline `**Status:**` paragraph + dated `## Consequences` bullet for Slice `60` `doctor catalog` and `doctor metrics`, confirming Option B remains rejected and `ADR-0.8.26` single mutable exception remains closed).
   - Update `dev/interfaces/cli.md` (`21 -> 23` subcommands, `9 -> 11` live RO verbs, `catalog` and `metrics` sections documenting cold-open semantics, additive error keys + `WriteValidation` + `Closing`/`DataPlaneIntegrity` exit-vs-category note, and `smoke-gh-release-cli.sh` bullet; verify byte size stays `<= 51,200 B` and `target_release: 0.8.38` remains unchanged).
   - Update `src/rust/crates/fathomdb-cli/README.md` verb table (adding `catalog` and `metrics` rows; keeping all `0.8.38` install pins untouched).
4. **Commit 4 (`W60-4` — Smoke scripts & structural/behavioral smoke tests):**
   - Extend `scripts/release/smoke/smoke-crates-cli.sh` (`jq`, keeping all existing checks asserted by `test_smoke_scripts.sh:91-101`): after `data-plane-integrity`'s `AFTER` check, run `doctor catalog --json "$DB"`, `doctor metrics --json "$DB"`, and missing-DB probe (`"$WORK/missing.fdb"`, captured under `set -euo pipefail` via `missing_exit=0; OUT="$(...)" || missing_exit=$?`, asserting `exit 70`, zero sidecars, `category == "caller"`, `is_retryable == false`).
   - Extend `scripts/release/smoke/smoke-gh-release-cli.sh` (`python3`): after `data-plane-integrity`'s `AFTER` check, run the same 3 checks (capturing `missing_exit=0; OUT="$(...)" || missing_exit=$?` under `set -euo pipefail`) and update the completion log message.
   - Update `scripts/tests/test_smoke_scripts.sh` (asserting the new `smoke-crates-cli.sh` checks) and `scripts/tests/test_package_cli_binary.sh` (extending `make_stub_binary` for `catalog`, `metrics`, and missing-DB error probe, plus negative controls for wrong `catalog` verb, `storage_gauges_available != true`, wrong missing-DB exit code, wrong missing-DB `category`/`is_retryable`).

---

## 5. Exact Verification Commands (Blast-Radius Scoped)

Run in latency order; short-circuit on first failure (never borrow another checkout's `.venv`, never mock DBs):

```bash
# 1. Workspace compile + feature-matrix check (no debuginfo bloat)
CARGO_PROFILE_DEV_DEBUG=0 cargo check --workspace --all-targets --all-features

# 2. Boundary, surface pin, parity, and smoke-compile guards (+0 pin drift)
bash scripts/check-module-boundaries.sh
python3 scripts/check-sdk-surface-parity.py
bash scripts/check-governed-surface-pin.sh
bash scripts/check-release-smoke-sdk-compile.sh
python3 scripts/check-test-target-coverage.py
python3 scripts/check-release-contract-truth.py

# 3. Targeted Rust tests (nextest when installed, else cargo test)
cargo test -p fathomdb-engine --lib errors::
cargo test -p fathomdb-engine --features operator --lib errors::
cargo test -p fathomdb-sdk --test error_classification --test surface
cargo test -p fathomdb --test governed_surface --test reexports --test no_recovery_surface
cargo test -p fathomdb-cli --lib
cargo test -p fathomdb-cli --test parser --test operator_cli --test slice40_day2_cli --test slice55_data_plane_integrity_cli --test slice56_cli_boundary_fuzz
# Prefer nextest for process-per-test isolation on new/modified Rust tests:
cargo nextest run -p fathomdb-cli --test operator_cli --test parser --test slice56_cli_boundary_fuzz

# 4. Clippy + rustfmt check on touched crates
cargo clippy -p fathomdb-engine -p fathomdb-sdk -p fathomdb-cli --all-targets -- -D warnings
cargo fmt --check

# 5. Smoke-script unit tests + local real-binary end-to-end smoke check (no crates.io 0.8.38 fetch!)
bash scripts/tests/test_smoke_scripts.sh
bash scripts/tests/test_package_cli_binary.sh

# 6. Markdown, doc-truth, and interface size-cap checks
bash scripts/agent-lint-md.sh
python3 scripts/check-public-doc-truth.py
bash scripts/check-dev-hygiene.sh
wc -c dev/interfaces/cli.md   # must be <= 51200

# 7. Real-binary `smoke-gh-release-cli.sh` check (only if packaging with --features default-embedder in CI/local check;
#    do NOT add `default-embedder` to fathomdb-cli Cargo.toml deps/dev-deps).
```

---

## 6. Independent Adversarial Review Checklist (`TIER_DEEP`)

- [ ] **Zero classification drift:** Every arm of `EngineError::category_label()` (`40`/`41` variants) and `EngineOpenError::category_label()` (`18` variants) matches `fathomdb-sdk/src/error.rs` verbatim — including `RerankerDevicePolicy(ModelBusy)` (`"caller"` when direct, `"capacity"` after `From` -> `Overloaded`), `RerankerDevicePolicy(CudaPoolExhausted)` (`"capacity"`), `Embedder(CudaPoolExhausted)` (`"capacity"`), `FrozenRead(StateDrifted)`, `Maintenance::{MaintenanceBusy, Capacity}`, `ErasureIncomplete` stages, `Closing` (`"fatal"` despite CLI exit `71`), and `DataPlaneIntegrity` (`"fatal"` matching `sdk` fallback).
- [ ] **No wildcard masking future variants:** Neither `EngineError::category_label()` nor `EngineOpenError::category_label()` uses a catch-all `_ =>` arm; adding a new variant is a compile error.
- [ ] **Zero-echo `WriteValidation`:** Sentinel payload passed to `EngineError::write_validation` never appears in `field`, `reason`, or `detail` JSON output.
- [ ] **Legacy wire & exit-class preservation:** `"FDB_DEPENDENCY_TRACE"`, `"FDB_DATA_PLANE_INTEGRITY"`, `VectorEquivalenceMismatchError` `"reason"`, all 5 `VectorVerificationError` keys, `MTP-O1` DPI error envelope, and exit classes `0 / 64 / 65 / 66 / 70 / 71` are untouched.
- [ ] **Cold-open honesty & `doctor status` invariant:** `doctor metrics --json` omits non-persisted `status.wal_replication_mode`, sets `counter_scope: "process_cold_open"`, distinguishes live on-disk gauges from cold-open counters, and leaves `Engine::status()` / `doctor status` strictly SQLite-lock-free. `doctor catalog --json` documents `embedder.runtime_available: false` on cold open and preserves `erasure_pending_redaction` / `excise_*_audit` redaction.
- [ ] **Read-only coexistence & zero sidecars:** Missing DBs leave zero `.fdb`/`.rlock`/`.lock` files (`exit 70`); live writers coexist (`exit 0`); exclusive `.rlock` blocks (`exit 71`).
- [ ] **Smoke script ordering & portability:** Both `smoke-crates-cli.sh` (`jq`) and `smoke-gh-release-cli.sh` (`python3`) invoke `catalog`/`metrics`/missing-DB strictly **after** `data-plane-integrity`'s `BEFORE`/`AFTER` snapshot, preserve all `test_smoke_scripts.sh` assertions, and never mutate `0.8.38` version pins.
- [ ] **Dependency & pin hygiene:** Zero `fathomdb-sdk` dep and zero `default-embedder` dep/dev-dep added to `fathomdb-cli/Cargo.toml`; `+0` governed-surface pin updates; `dev/interfaces/cli.md <= 51,200 B`.

---

## 7. Exit Criteria

1. All 4 commits (`W60-1`..`W60-4`) landed on `dev/0.8.39` after `FIX-n`-resolved independent `TIER_DEEP` adversarial code review (`APPROVE`).
2. Every verification command in Section 5 exits `0` with raw output recorded in `dev/plans/0.8.39/slice-60/status.md` (with `PASS` / `FAIL` / `UNAVAILABLE` separated strictly if `cargo-nextest` is absent).
3. `git status` is clean, `scripts/check-governed-surface-pin.sh` reports `110 / 5 / 5 / 2` unchanged, `0.8.38` published version pins are untouched, and `dev/plans/release-state-0.8.39.json` + `dev/plans/runs/STATUS-0.8.39.md` advance to Slice `64`.
