---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 30
status: COMPLETE
target_release: 0.8.38
date: 2026-12-19
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 30 (`8ac3e1360..0e8f7187c`)

## 1. Design Review (`carbon-s30-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-30/plan.md` on `dev/0.8.38` @ `d144fa331`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`1` P0, `4` P1, `3` P2, `1` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit), committed at `8ac3e1360`
- **Key catches remediated before coding:** dynamic `SC-06` canonical-path conflict check & tightened `SC-05` (`allow_writes || any_writes_enabled()`) in `fathomdb-mcp`; `candidate-cli.py` persistent `0`-byte `.rlock` allowance; per-crate resolution in `scripts/check-low-core-concurrency.sh`; explicit RED-phase migration of 8 MCP lock/drain tests (including `F-44` writable scoped drain) and 10 `SC-11` test files (`Fixture::scoped_store`, 7-tool vs. 9-tool `tests/schema.rs` split, 3 `register_engine` callers); `Probe 3B` `common::Spawned::start` + frozen-read + writer close/reopen + cross-OS CI wiring; and `Nit-1` sidecar suffix rejection in `parse_roots`.

## 2. Code & Verification Review (`carbon-s30-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `8ac3e1360..d411cf9f3` (Round 1) -> `d411cf9f3..f9c542672` (`FIX-1`), merged `--no-ff` onto `dev/0.8.38` at `0e8f7187c` (preserving `0522d09cf` governed-surface pin provenance)
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `4` P2, `0` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)

### Findings Remediated in `FIX-1` (`f9c542672`)

1. **`P1-1` & `P1-2` (`open_exclusive` for `recover --excise-*` & `doctor recompute-mean`):** Added `#[cfg(feature = "operator")]` `open_exclusive` (`hold_exclusive_rlock: true, operator_recovery_open: false`) in `fathomdb-engine` & `fathomdb::operator` (with `_no_open_exclusive` `compile_fail` doctest) and routed both `wire_recover` (`recover --excise-source` / `--excise-collection`) and `DoctorCommand::RecomputeMean` (`run_doctor_verb_exclusive`) through it, retaining exclusive `.lock -> .rlock` while preserving full normal admission (corrupt `_fathomdb_vector_spans` fail-closed, orphan-edge-vector pruning, boot reconciliations).
2. **`P1-3` (`fathomdb-mcp` `SC-05` in `register_hosted_with_policy`):** Rejected `policy.allow_writes && !self.config.roots.is_empty()` with `RegisterError::PolicyConflict` before slot reservation or `apply_on_open`, closing cross-scope `roots` aliasing on writable hosted engines.
3. **`P2-1` (Dynamic `SC-06` & symlink guards):** Aligned multi-root `seen_root_names` first-regular-file shadowing across `Config::addressable_names()` and `Config::resolve()`, and enforced `Config::is_root_path_valid` (`is_regular_file && !is_root_candidate_conflicting`) in both `Registry::ensure_slot()` and `open_store()` post-LRU-drain.
4. **`P2-2` (`fathomdb-sdk::OpenOptions`):** Gated `Engine::open_readonly` on `options.explicit_create_if_missing && options.create_if_missing`, marked `OpenOptions` `#[non_exhaustive]` with manual 5-field `PartialEq`/`Eq` and `with_config` / `with_default_embedder` fluent builders, and synced `dev/interfaces/rust-sdk.md`.
5. **`P2-3` (TypeScript `Engine.openReadonly` validation & doc lockstep):** Validated `null`/array/non-object `options` and wrong option types with `TypeError` before rejecting unknown keys and disallowed write/migration values with `InvalidArgumentError`, matching `dev/interfaces/typescript.md` and `dev/interfaces/contracts/open-config.md`.
6. **`P2-4` (`P2-3` MCP tests in `fathomdb-mcp/tests/readonly.rs`):** Asserted exact `usable_embedder`, `runtime_embedder_available`, `degradation`, and unchanged `pending_count` in default features AND added a live-verified `#[cfg(feature = "default-embedder")]` test confirming `usable_embedder == true`, zero `"embedder_unavailable"` degradation on hybrid search, and unchanged `pending_count > 0` across `search` + idle `drain()`.
