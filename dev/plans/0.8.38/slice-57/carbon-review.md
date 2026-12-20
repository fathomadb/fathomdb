---
title: Gemini Carbon (Medium) Adversarial Reviews — FathomDB 0.8.38 Slice 57
status: COMPLETE
target_release: 0.8.38
date: 2026-12-20
---

# Gemini Carbon (Medium) Adversarial Reviews — Slice 57 (`7b0842e86..81f369fd2`)

## 1. Plan Review (`carbon-s57-plan`, `gemini-4-carbon-medium`)

- **Reviewed artifact:** `dev/plans/0.8.38/slice-57/plan.md` on `dev/0.8.38` @ `2d9393183`
- **Round 1 Verdict:** `REQUEST_CHANGES` (`2` P0, `2` P1, `2` P2, `2` Nit)
- **`FIX-1` Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `0` Nit), committed at `7b0842e86`
- **Key pre-execution catches:** Prevented hosted CI (`verify-python` / `verify-ts` / `test_ts_cache_coverage_split.sh`) regressions by splitting provider-free CI defaults from hard-asserted `FATHOMDB_S57_FULL=1` / `FATHOMDB_S57_SOAK_SECS` requirements and keeping `slice57-e2e-polyglot.test.ts` strictly free of network-skip env-var tokens; eliminated `dm-flakey` QMP cut-timing races (`READY_FOR_CUT` emitted before sustained `>= 1.5–2.0 s` active loops + `! grep -F "SCENARIO_COMPLETE"` guard) and dedicated `verify_litestream_explicit_truncate` branch avoiding `recover_complete_erasures`/`engine.purge` on `ExplicitMaintenance`; aligned `fathomdb-mcp` `feedback` `TextMode` vs `default-embedder` `hybrid` recording + `SC-11` startup probe, `Engine.status()` `64 MiB` hardcoded WAL warning threshold vs CLI `--wal-warn-bytes`, Python `TypedDict` erasure contracts, `MTP-R7.1` CPU cohort shape, `MTP-F2` `8 MiB` `pack_evidence` cap, `MTP-O2` schema/exit-code contracts (`70`/`64`/`0`), and unconditional `.config/nextest.toml` `serial-contended` registration.

## 2. Code & Verification Review (`carbon-s57-code`, `gemini-4-carbon-medium`)

- **Reviewed range:** `7b0842e86..ad3c716ba` (`13` files changed, `+6,003 / -21`), merged `--no-ff` onto `dev/0.8.38` at `81f369fd2`
- **Round 1 Verdict:** **`APPROVE`** (`0` P0, `0` P1, `0` P2, `3` non-blocking `Nit`s)
- **Verified Sound in Deep Audit & Live Spot-Checks:**
  1. **Product Defect Fix #1 (`src/python/fathomdb/_sdk_evidence.py:550-551` + `test_slice50_evidence.py`):** Confirmed `str(...)` emits exact canonical ASCII decimal `u64` strings matching `Utf8BytesSourceLocator`, `_sdk_evidence_pack.py`, and TypeScript `evidence.ts`; audited all other Python locator paths (`_sdk_graph.py` already emits canonical decimal `str`); `16/16` + `10/10` live PASS.
  2. **Product Defect Fix #2 (`src/rust/crates/fathomdb-engine/src/erasure.rs:2033-2036,2393-2396` + `slice38_erasure_and_audit.rs`):** Confirmed mathematically across both `Some(scope)` and `None` (`operator`) paths in `excise_source_inner_with_prior` and `excise_sources_inner_with_prior` that `will_suppress_audit` holds iff `suppress_duplicate_audit` holds (`wrote_audit == false`, `erased_stable_ids` empty, `enqueue_pending_redaction` no-op), preserving all `physical_erasure::admit`/`validate_zero` invariants and matching `purge_inner`; deterministic regression test `slice57_suppress_duplicate_audit_never_regresses_canonical_write_boundary` live PASS.
  3. **`E57-6` QEMU/KVM `dm-flakey` (`fathomdb-dmflakey-harness.rs`, `scripts/run-dmflakey-campaign.sh`, `/mnt/data/worktrees/fathomdb-0.8.38-dmflakey-vm/results/campaign-summary.json`):** Verified genuine mid-stream QMP power cuts, `--unbounded` DPI + `verify-export`, verbatim match with `status.md` §3.6, `11/11` local unit tests PASS, and `16`-case `--self-test` PASS.
  4. **Hosted CI & Scope Compliance:** Verified strict `seq-445` zero retrieval-code scope; empirically tested simulated hosted GitHub Actions `verify-python` (`FATHOMDB_SKIP_NETWORK_TESTS=1 FATHOMDB_S57_CLI_BIN=/nonexistent/fathomdb FATHOMDB_S57_MCP_BIN=/nonexistent/fathomdb-mcp` -> `34/34` PASS); verified `test_ts_cache_coverage_split.sh` (`13/13`), `feature_complete.scan_output` (`0` skip markers across `slice57_migrate_recover_e2e` and `slice57_real_world_e2e`), `test_nextest_config_selectors.sh`, `check-test-target-coverage.py`, `check-sdk-surface-parity.py`, and `check-governed-surface-pin.sh`.
- **Non-Blocking Follow-Up `Nit`s Recorded (`3`):**
  - `Nit-1`: `test_slice57_consumer_e2e.py:1693` cross-source partial-erasure neighbor check can be tightened from `direction="outgoing"` to `direction="incoming"`/`"both"` (already backed by `read.get(...) is None` and unbounded DPI `edge_endpoint_integrity`).
  - `Nit-2`: `test_slice57_polyglot_chaos_soak.py:167-180,1079-1083` MCP contention loop serializes stdio requests per client (`admission_cap` saturation is already tested in `fathomdb-mcp/tests/admission.rs`); a burst-pipelining helper is optional polish.
  - `Nit-3`: `scripts/run-dmflakey-campaign.sh:809,826,830,865` `run_reopen_replay_case` still uses `$run_dir/p{1,2}-qmp.sock` (`96 < 108` B `sun_path` today; shortening to `$VM_DIR/work/p{1,2}qmp.sock` is optional uniformity polish).
