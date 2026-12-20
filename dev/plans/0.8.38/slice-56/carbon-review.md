---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 56
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 56 (`4841fd6e4..5f3d2e58f`)

## 1. Plan Review (`carbon-s56-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-56/plan.md` on `dev/0.8.38` @ `77fa872f7`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `3` P1, `4` P2, `1` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `2` non-blocking implementation `Nit`s resolved before commit), committed at `4841fd6e4`
- **Key pre-execution catches:** Split `F56-4`/`M56-2` into `SC-05`/`SC-06`-compliant Topology A (`RO + roots`) and Topology B (`Mixed RW + RO + Hosted`, `roots: []`, in-DB `SECRET_TENANT_B_CANARY` for non-vacuous `AC32-MCP-SAFETY-04`); corrected `fathomdb-cli` real flags (`--resume`, `--after-id`, `--max-work`, `--max-findings`, `--max-pages`, `--wal-warn-bytes`, `doctor safe-export <OUT> <DB>`, `--out`/`--in`) and `fuzz/Cargo.toml` deps; kept `rmcp` strictly confined to `edge.rs`/`main.rs` (`only_the_edge_and_main_name_rmcp`); fixed dead Schema `39` Mode 1 payload in `fuzz_export_and_open_recovery.rs:90`; aligned behavioral + witness `wal_autocheckpoint == 0` checks and policy-specific erasure contracts; enforced multi-thousand-case stateful campaigns and mandatory checkout-owned `.venv` + `src/ts` provisioning.

## 2. Code & Verification Review (`carbon-s56-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `4841fd6e4..75106aa05` (Round 1) -> `75106aa05..21a70db67` (`FIX-1`), merged `--no-ff` onto `dev/0.8.38` at `5f3d2e58f`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`0` P0, `2` P1, `2` P2, `2` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit)
- **Confirmed Sound in Round 1:** Product defect fix in `src/rust/crates/fathomdb-engine/src/actuation.rs` (`stored_legacy_artifact_revision_id_is_valid` / `receipt_artifact_revision_id_is_valid` — zero `_fdb:` caller bypass, exact `_fdb:r:<64-lowercase-hex>` match, all 3 erasure paths & export v1/v2 safe), narrow `#[cfg(feature = "test-seams")]` `Adapter::expire_idle_for_test` / `Registry::expire_idle_now` seam, standalone `fuzz/` isolation (`ac32_fuzz_01` across 14 targets + corpora), and strict `seq-445` zero retrieval-code scope.

### Findings Remediated in `FIX-1` (`21a70db67`)

1. **`P1-1` (`slice56_stateful_models.rs:1067-1540`):** Added real atomic `MTP-L1` `invalidate` actuation (`PutDerivedEdge(..., t_invalid)` + `TransitionLifecycle(Deleted, "invalidated")`, plus `LifecycleRefused` stale-revision and `ReferenceUnavailable` guards) and real `MTP-L2` `refresh_source` chunk retirement (`sr-refresh-*` + `utf8_bytes` `k-v1-*` -> v2 `PutCanonicalNode` + `k-v2-*`, asserting `0` retired hits, verbatim span resolution, and `0` DPI findings).
2. **`P1-2` (`slice56_stateful_models.rs:1946-2239`):** Split `MTP-T2` across 2 distinct write transactions verifying real `.with_as_of_epoch_ms(mid_epoch_ms)` and `.with_as_of_write_cursor(cursor_after_batch_1)` transaction-time filtering plus typed `GraphExpansionError`, and upgraded `MTP-T3` to seed all 4 groups (`None`, `now + 10_000`, `grace_cut + 100`, `grace_cut - 100`) asserting exact inclusion of `(d)` and exclusion of `(a)`, `(b)`, and `(c)`.
3. **`P2-1` (`slice56_cli_boundary_fuzz.rs:389-453`):** Verified exact 6-field `MTP-O1` exit-`71` JSON schema on `doctor data-plane-integrity --json` / `--unbounded --json` under both live writer `.lock` and reader-only `.rlock`, plus structured error fields on `doctor compact --json`.
4. **`P2-2` (`slice56_stateful_mcp.rs`, `fuzz_mcp_session_lifecycle.rs`):** Tracked `selected_store` on `use_store` and exercised omitted-`"store"` routing (including `hosted_ro -> rw_a` with `AC32-MCP-SAFETY-04` canary non-disclosure).
5. **`Nit-1`, `Nit-2`, & Improvement:** Extended legacy-write regression test to cover both `PreparedWrite::Node` and `PreparedWrite::Edge` (`2` synthetic `_fdb:r:` IDs), documented `# Panics` on `Adapter::expire_idle_for_test`, and added randomized schedule variation to Properties 2 & 3.
