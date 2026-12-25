# Inspector `catalog_scoped` vs. SDK `read.catalog()`

FathomDB Inspector intentionally retains its own read-only `catalog_scoped` inventory path (`src/inspector/src/storage.rs`) instead of delegating to SDK `read.catalog()` (`src/rust/crates/fathomdb-engine/src/catalog.rs`). The two surfaces serve different trust boundaries and operational roles.

## Intentional Distinction Matrix

| Dimension | Inspector `catalog_scoped` (`src/inspector/src/storage.rs`) | SDK `read.catalog()` (`fathomdb-engine/src/catalog.rs`) |
| --- | --- | --- |
| Scope model | Multi-scope operator discovery: returns a `scopes` array of all policy-visible scopes filtered by `--no-show-inactive` and `--show-erased` per `D01` (verified in `tests/integration/scope.rs`), plus an optional `scope_filter` narrowing class counts. | Single-caller `ScopePolicy`-bound (`D01` nondisclosing); never enumerates sibling scopes or returns a `scopes` array. |
| Disclosure flags | Honors CLI launch disclosure flags (`--no-show-inactive`, `--show-erased`, `--show-payloads`) defined in `src/inspector/src/policy.rs`. | Uses `ReadView::default()` only; has no Inspector CLI disclosure flags. |
| `erasure_pending_redaction` | Listed in `collections` with `engine_owned: true`; marks `telemetry = true` and returns `payload_status: "refused"` unless `--show-payloads` is enabled, and excludes exact identity lookup when `!show_payloads` (verified across all 8 launch-flag combinations in `tests/integration/disclosure.rs`). | Excluded from `operational_state` and `operational_mutations` scans and counts (`is_excluded_sensitive_collection`). |
| `excise_source_audit` and `excise_record_audit` | Listed in `collections` with `engine_owned: true` and `payload_status: "available"` even under `Policy::default()` (`!show_payloads`) because they are retention-exempt audit logs (verified in `tests/integration/operational.rs`). | Excluded from `operational_state` and `operational_mutations` scans and counts (`is_excluded_sensitive_collection`). |
| `projection_failures` | Listed with `engine_owned: true` and `payload_status: "available"`. | Marked `is_engine_owned_collection`; not excluded by `is_excluded_sensitive_collection`. |
| WAL and read-only posture | Embeds `engine.status()` fields (`is_readonly`, `immutable`, `wal_exists`, `wal_bytes`, `wal_warning_threshold_bytes`, `wal_growth_warning`), deliberately omitting `wal_replication_mode` (verified in `tests/integration/parity_0838.rs`). | Exposes `embedder` summary and `namespace_counts`; does not expose `wal_*` sidecar posture fields. |

## Maintenance Contract

- Do **not** replace `Reader::catalog_scoped` with SDK `read.catalog()`.
- Keep engine-owned collection classification in `storage.rs` aligned with `tests/integration/disclosure.rs`, `tests/integration/operational.rs`, and `tests/integration/scope.rs`.
- Keep operational telemetry (`metrics_snapshot()`) on the dedicated read-only `"metrics"` operation rather than folding per-process counters into `catalog_scoped`.
