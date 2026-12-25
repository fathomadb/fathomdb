---
title: "FathomDB 0.8.39 — Slice 53 Status (CANDLE-CPU-BATCH-PACING-AND-CONSUMER-CHECK)"
status: LANDED
slice: 53
release: 0.8.39
branch: dev/0.8.39
landed_sha: 0f3d678e1
date: 2026-12-24
---

# Slice 53 Status — `CANDLE-CPU-BATCH-PACING-AND-CONSUMER-CHECK` (`ADR #115`)

## Summary

Slice `53` landed onto `dev/0.8.39` (`60a9c970a` + `FIX-1` `0f3d678e1`, merged into `dev/0.8.39`) after passing **double independent `TIER_DEEP` adversarial code review** (`Reviewer A` + `Reviewer B`, both **`APPROVE`** after `FIX-1`, `0 P1`, `0 P2`). Zero governed-surface pin churn, `Cargo.lock` diff is `+1` line only (`rayon 1.12.0` edge to `fathomdb-embedder`, zero new crates), `SCHEMA_VERSION = 41` unchanged, `$0.00` paid spend, and `0.8.38` publication hold intact.

### Landed Commits (`slice/0.8.39-s53`)

1. `60a9c970a` — Opt-in Candle CPU batch pacing (`W53-1` private drop-clean `fathomdb-cpu-0..N-1` Rayon pool & `token_lengths_batch`; `W53-2` exact-token-length bucketing, reserved `proj_queue_capacity`, `max_consecutive_fg`, rate-limited early commit with lifted `uncommitted_indices`, default `CPU_PACING_DEFAULT_ENABLED = false`), `W53-3` offline `$0.00` 5-caveat qualification harness (`examples/slice53_cpu_pacing_qual.rs`) + 28 JSON receipts summarized in [results.md](results.md), and `W53-4` mandatory Part B real-DB/real-binary consumer checks across `fathomdb-cli`, `fathomdb-mcp`, `fathomdb-sdk`, and `fathomdb-inspector`.
2. `0f3d678e1` — `FIX-1`: Remediated all `1 P1` and `3 P2` findings from Double Adversarial Review Round 1:
   - `[Reviewer A P1]` Captured `Weak<CandleBgeEmbedder>` inside `token_lengths_fn`, attached it only when `cpu_pacing.enabled == true`, cleared/dropped it outside the lock in `ProjectionRuntime::stop()` after worker join, and added `engine_close_tears_down_cpu_pool_while_handle_retained` proving `fathomdb-cpu-* == 0` and `Threads: <= baseline` strictly before `drop(opened)` for both default-off and paced-on CPU opens.
   - `[Reviewer B P2 #1]` Hardened `fathomdb-cli/tests/slice53_consumer_check.rs` to panic immediately on missing `FATHOMDB_S53_SEED_BIN` and split the 384-dim CPU-paced BGE `verify-embedder` test into a dedicated `#[cfg(feature = "default-embedder")] #[ignore]` test that requires `FATHOMDB_S53_SEED_BIN`, plus `-wal`/`-shm` stability assertions.
   - `[Reviewer B P2 #2]` Clarified `results.md` (`registry-sdk.rs` compile-check vs `cargo test -p fathomdb-sdk` runtime `F3`/`errors_by_code` coverage; `g13_base_unpinned_short10k` `9,664/10,000` / `336` pending; truthful `local-ci.sh` missing prerequisites).
   - `[Reviewer B P2 #3]` Hardened `exact_10k_equiv` to fail closed on missing `shared_ref_mean` or any non-finite `f32` element, and recorded `CANDLE_NUM_THREADS` in `env_snapshot()`.
   - Bundled nits: early `break 'groups;` on `ProjectionOutcome::Deferred` in `projection_worker.rs`, RAII env-lock guards in `fathomdb-mcp` & `fathomdb-inspector` consumer tests, `c2` 16-hex cursor check, and `rw` `orient` `kinds.items` assertions.

## Part A Empirical Verdict (`PART A: DEFERRED`, Fail-Closed)

Per `slice-53/plan.md` §3.4 and [results.md](results.md):

- **Default preserved:** `CpuBatchPacingConfig.enabled = false` (`batch = 1`, FIFO unchanged); `dev/notes/parked-decisions-2026-12-17.md` and `dev/ROADMAP.md` remain untouched (`1H-3` stays unparked).
- **Why deferred:** (1) Genuine `scale-10k.json` (`ce805de9...`) is absent on host (`G-C4`); (2) on 4-core-pinned `representative10k` (`5% >512`-token), both Baseline (`990.44 s`) and Candidate B (`1,139.85 s`, `0.977x` CPU, `-94.9 MiB` RSS) exceed the `300 s` budget.
- **Strong opt-in results on Candidate B (`b16/t512`, `sched=2`, `pool=5`, `max_active_proj=1`, `max_consecutive_fg=4`, `yield_max_wait_ms=50`):**
  - `G-C1` (`exact_10k_equiv`): **5/5 literal bit-exact `PASS`** (`max_l2 = 0.0`, `rows_to_bits_mismatch = 0`, `uncentered_flips = 0`, `centered_flips = 0`, `rank_changes = 0`, `mean_vec_byte_eq = true`).
  - `G-C3` (Gate 2 mixed foreground latency, 4 pinned cores, `10k` bg rows, `100` queries): cleared all 4 cells (`p95 <= 101.8 ms` vs baseline `159.2 ms`, **`0` spikes `>= 300 ms`**, `bg_completed` up to `948`).
  - `G-C5` (`short10k` & low-core concurrency): `166.11 s` (4-core pinned) and `97.85 s` (unpinned `0-23`) vs Baseline `311.48 s` / `305.03 s` timeouts; `scripts/check-low-core-concurrency.sh --require-taskset` exit `0` (`3 iterations × 11 targets`).

## Part B Real Downstream Consumer Verification (`PASS`)

- **`fathomdb-cli`:** `slice53_consumer_check` (`2 passed` default + `1 passed` `--ignored` 384-dim BGE `verify-embedder`), `output::tests` (`32 passed`), `operator_cli` (`35 passed`).
- **`fathomdb-mcp`:** live stdio JSON-RPC `slice53_consumer_check` (`2 passed`, incl. `orient`, 3-page `1F` `expand`, `property_predicates` rejection, write-enabled `actuate` zero-echo refusal, scoped D01 nondisclosure, live BGE hybrid search), `field_census`, `slice57_real_world_e2e` — all `PASS`.
- **`fathomdb-sdk`:** `scripts/check-release-smoke-sdk-compile.sh`, live SQLite build-and-run of `registry-sdk.rs`, and `cargo test --locked --offline -p fathomdb-sdk` — all `PASS`.
- **`fathomdb-inspector`:** default (`97+1+3+12`) and `--no-default-features --features cached-cpu` (`99+1+3+12`) Rust suites `PASS`; `local-ci.sh --full-workspace` truthfully logged `UNAVAILABLE` (missing worktree `.venv >= 3.12` and `$INSPECTOR_FIXTURE_DIR`).

## Verification Receipts (`0f3d678e1`)

- `./scripts/agent-lint.sh`, `./scripts/agent-lint-docs.sh`, `./scripts/agent-lint-md.sh`, `python3 scripts/check-test-target-coverage.py` (`260 targets`), `bash scripts/check-module-boundaries.sh` (`199 modules`), `python3 scripts/check-sdk-surface-parity.py` (`110/66`), `bash scripts/check-governed-surface-pin.sh` — all exit `0`.
- `cargo test --locked --offline -p fathomdb-engine --features default-embedder --test slice53_cpu_pacing` (`3 passed`, incl. retained-`Engine` post-`close()` thread teardown) — exit `0`.
- `bash scripts/check-low-core-concurrency.sh --require-taskset` (`3 iterations, 11 targets, cpus=0,1`) — exit `0`.

## Non-Blocking Follow-Ups

- Pre-existing `pyright` type error in untouched `src/python/tests/test_slice38_properties.py:508` (`list[PropertyPredicate]` vs `list[PropertyPredicateExpr]`) — tracked for Slice `72` (`SDK-MICRO-PARITY-SMOKE-AND-CHECKLIST`).
- Flip `fathomdb-mcp/tests/slice53_consumer_check.rs` `search.property_predicates` rejection assertion to positive + adversarial bounded `F3` predicate coverage in Slice `64` (`MCP-F3-PREDICATES-AND-PARITY`), and guard `s53_mcp_stdio_orient_expand_search_actuate_and_scoped_readonly` with `MCP_ENV_LOCK`.
