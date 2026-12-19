---
title: FathomDB 0.8.38 Slice 30 Status — SDK-CLI-MCP-READONLY-PARITY
status: COMPLETE
target_release: 0.8.38
date: 2026-12-19
---

# Slice 30 Status — `SDK-CLI-MCP-READONLY-PARITY`

- **Status:** `LANDED` on `dev/0.8.38` at `0e8f7187c` (`--no-ff` merge of `0522d09cf` -> `d411cf9f3` -> `f9c542672`, preserving `0522d09cf` governed-surface pin provenance)
- **Design Review:** `carbon-s30-plan` (`gemini-4-carbon-medium`) — **`APPROVE`** after `FIX-1` (`0/0/0/0`)
- **Code Review:** `carbon-s30-code` (`gemini-4-carbon-medium`) — **`APPROVE`** after `FIX-1` (`0/0/0/0`), see [`carbon-review.md`](carbon-review.md)

## Landed Summary

1. **Cross-SDK `open_readonly` / `openReadonly` & `is_readonly` / `isReadonly` (`S30-AC-1`):** Exposed across `fathomdb`, `fathomdb-sdk` (`#[non_exhaustive] OpenOptions` with `with_config` / `with_default_embedder` / fail-closed `with_create_if_missing(true)`), `fathomdb-py` + `src/python/` (preserving `native_stub_sha256` via exact stub reversal), and `fathomdb-napi` + `src/ts/`. Advanced pre-signed `scripts/governed-surface-pin.json` (`seq-447`) from `63 -> 64` live canonical operations and `105 -> 107` allowlist members at `0522d09cf`, regenerated `docs/generated/sdk-operation-map.md` (retaining `0.8.37` public doc truth), and wired Python `test_open_readonly.py` under `src/python/tests/`.
2. **CLI `doctor` Read-Only Routing & Exclusive Offline Guard (`S30-AC-2`):** Routed all 8 read-only `doctor` verbs (`safe-export`, `trace`, `verify-embedder`, `dump-schema`, `dump-row-counts`, `dump-profile`, `orphan-provenance`, `dump-mutations`) through `Engine::open_readonly`; added `#[cfg(feature = "operator")]` `open_exclusive` (`hold_exclusive_rlock: true, operator_recovery_open: false`) for `recover --excise-*` and `doctor recompute-mean` (exit `71` against both writers and `open_readonly` readers, fail-closed exit `70` on corrupt `_fathomdb_vector_spans`); hardened `scripts/release/smoke/candidate-cli.py` for persistent `0`-byte `.rlock`.
3. **`fathomdb-mcp` Coexistence, `SC-05`/`SC-06`/`SC-10`/`SC-11` & `P2-3` (`S30-AC-3`):** Routed `!allow_writes` and `roots` stores through `Engine::open_readonly`; enforced tightened `SC-05` (both config and hosted registration), dynamic `SC-06` canonical-path and symlink validation (`resolve()`, `addressable_names()`, `ensure_slot()`, `open_store()`), `SC-10` hosted `is_readonly()` guard, fail-closed `SC-11` (`telemetry_dir` forbidden with any RO/roots/hosted-RO store), `Nit-1` sidecar suffix rejection, migrated all 10 `SC-11` + 8 lock/drain tests (`F-44` writable scoped drain, 7-tool vs. 9-tool `schema.rs`), updated `projection_generation.rs` docstrings & `dev/interfaces/contracts/projections.md`, and verified `P2-3` live under `--features default-embedder`.
4. **Probe 3B, 2-Core Stress & Cross-OS CI (`S30-AC-4`):** Added `fathomdb-mcp/tests/probe_3b_readonly_coexistence.rs` (`common::Spawned::start` stdio JSON-RPC + `Harness`, live commits, `freeze: true` + `conflict/state_drift`, writer `close()`/reopen, idle eviction), per-crate dispatch in `scripts/check-low-core-concurrency.sh`, `.config/nextest.toml` `serial-contended`, and macOS/Windows `ci.yml` wiring.
5. **Lockstep Docs (`S30-AC-5`):** Synced all 10 `dev/interfaces/` files, `dev/design/recovery.md`, and `dev/design/mcp-adapter/{requirements,design}.md`.

## Verified Gates (All Exit `0`)

- Rust crates: `fathomdb` (tests + 17/17 doctests), `fathomdb-sdk`, `fathomdb-cli` (32/32 `operator_cli`), `fathomdb-mcp` (all binaries incl. `probe_3b_readonly_coexistence` 2/2 & live `--features default-embedder --test readonly` 3/3), `fathomdb-engine --features operator --test slice20_open_readonly_locking`
- Bindings: `pytest src/python/tests` (`1935 passed, 46 skipped` on owned wheel + `28/28` targeted post-`FIX-1`), `npm --prefix src/ts run build && npm --prefix src/ts test` (`728 passed, 0 failed, 1 skipped`, `64/64` parity)
- Parity, pin, smoke, concurrency & lint: `check-sdk-surface-parity.py`, `test_check_sdk_surface_parity.py` (`41 OK`), `check-governed-surface-pin.sh`, `test_check_governed_surface_pin.sh`, `candidate-cli.py`, `check-release-smoke-sdk-compile.sh`, `check-module-boundaries.sh`, `check-low-core-concurrency.sh --iterations 2 --target probe_3b_readonly_coexistence`, `test_check_low_core_concurrency.sh`, `test_nextest_config_selectors.sh`, `test_windows_wal_attribution_ci_job.sh`, `test_native_artifact_runtime_validation.sh`, `test_agent_test_tiers.sh`, `test_ci_proportional_routing.py`, `generate-public-docs.py --check`, `check-public-doc-truth.py`, `agent-lint.sh`, `agent-typecheck.sh`.
