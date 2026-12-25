---
title: "FathomDB 0.8.39 — Slice 60 Status (CLI-INSPECTION-AND-ERROR-ERGONOMICS)"
status: LANDED
slice: 60
release: 0.8.39
branch: dev/0.8.39
landed_sha: ce1818601
date: 2026-12-24
---

# Slice 60 Status — `CLI-INSPECTION-AND-ERROR-ERGONOMICS`

## Summary

Slice `60` landed onto `dev/0.8.39` (`ce1818601`, merged into `dev/0.8.39`) after passing **first-pass double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`**, `0 P1`, `0 P2`). Zero governed-surface pin churn (`110 / 5 / 5 / 2`, `66` canonical ops), zero `Cargo.toml`/`Cargo.lock` edits, `SCHEMA_VERSION = 41` unchanged, and `0.8.38` publication hold intact.

### Landed Commit (`slice/0.8.39-s60`)

1. `ce1818601` — Single-source error classification (`EngineError::{category_label, is_retryable}` & `EngineOpenError::{category_label, is_retryable}` in `fathomdb-engine/src/errors.rs` delegated by `fathomdb-sdk/src/error.rs` with zero drift across all `50` `ErrorKind` classes), read-only `fathomdb doctor catalog --json` and `fathomdb doctor metrics --json` (`21 -> 23` doctor verbs, `9 -> 11` live RO verbs via `Engine::open_readonly`, keeping `doctor status` strictly SQLite-lock-free and omitting non-persisted `wal_replication_mode`), additive structured JSON error keys (`"category"`, `"is_retryable"`, and zero-echo static `"field"`/`"reason"` on `WriteValidation`) across all CLI `EngineError` / `EngineOpenError` / `doctor compact` JSON emitters while preserving all legacy error codes and exit codes (`0/64/65/66/70/71`), `ADR-0.6.0-cli-scope.md` & `dev/interfaces/cli.md` (`31,021 B <= 51,200 B`) updates, and `smoke-crates-cli.sh` / `smoke-gh-release-cli.sh` + `test_smoke_scripts.sh` / `test_package_cli_binary.sh` (incl. 5 new negative controls).

## Verification Receipts (`ce1818601`)

- `cargo test --locked --offline -p fathomdb-engine --lib errors::` (default & `--features operator`): `3 passed` each.
- `cargo test --locked --offline -p fathomdb-sdk` (`lib: 6`, `behavior: 31`, `cuda_errors: 6`, `error_classification: 4`, `surface: 24`): all exit `0`.
- `cargo test --locked --offline -p fathomdb-cli` (default & `--features default-embedder`, incl. `operator_cli: 36`, `parser: 20`, `slice53_consumer_check`, `slice55_composed_recovery`, `slice56_cli_boundary_fuzz`) + `cargo nextest run` (`58/58 PASS`): all exit `0`.
- `cargo clippy --locked --offline -p fathomdb-engine -p fathomdb-sdk -p fathomdb-cli --all-targets -- -D warnings`, `cargo fmt --check`, `cargo check --locked --offline --workspace --all-targets`: all exit `0`.
- `check-module-boundaries.sh`, `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`, `check-release-smoke-sdk-compile.sh`, `check-test-target-coverage.py`, `check-release-contract-truth.py`, `check-public-doc-truth.py`, `check-dev-hygiene.sh`, `agent-lint-shell.sh`, `agent-lint-md.sh`, `test_smoke_scripts.sh`, `test_package_cli_binary.sh`: all exit `0`.
