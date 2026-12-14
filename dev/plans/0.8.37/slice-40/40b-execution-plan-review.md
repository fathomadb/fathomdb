---
title: Slice 40B continuation and parallelization adversarial review
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40B continuation plan — adversarial review

Independent read-only adversarial review plus coordinator audit of the proposed
three-track parallel continuation plan for Slice 40B on `dev/0.8.37` (baseline
`a663c7765`, preserved core checkpoint `f713e2abb`, preserved bindings patch
`SHA256 5e310b4bdfa0a8d8aca8d8bbc7e312b74c3210d73faa9a13856346a43222e250` on
`ecb4ce884`).

**Initial verdict:** `REQUEST_CHANGES` (3 P0 blockers, 3 P1 high-risk seams,
2 P2 governance/doc traps).
**Disposition:** All P0/P1/P2 adjustments are incorporated into
[Slice 40 plan](plan.md), [0.8.37 release plan](../plan.md),
[STATUS-0.8.37.md](../../runs/STATUS-0.8.37.md), and
[release-state-0.8.37.json](../../release-state-0.8.37.json). No code, test,
build, full verifier, or campaign ran during this review.

## P0 blockers resolved in the adjusted plan

1. **Base-branch divergence and immediate `fathomdb-mcp` compile break:**
   - `dev/0.8.37` (`a663c7765`) has zero 40B product code while carrying the
     owner-pause renderer repair, `seq-434` ledger entry, and handoff docs.
   - `f713e2abb` descends from `ecb4ce884` -> `d137dc67a`, does not include
     `a663c7765`, and adds `pub collapse: Option<CollapseOptions>` to
     `SearchExpandOptions` (not `#[non_exhaustive]`). `fathomdb-mcp`
     `probe_frozen_search_drift` constructs `SearchExpandOptions` with explicit
     fields and will fail to compile immediately against `f713e2abb`.
   - **Adjustment:** In Pre-wave Setup, verify live
     `/home/coreyt/.codex/worktrees/s40b-bindings/fathomdb` against the
     preserved patch (`5e310b4b...e250`), then construct ONE shared clean
     pre-Wave-1 base branch (`llm/0.8.37-s40b-base`) merging exact
     `dev/0.8.37` HEAD + `f713e2abb` (resolving plan/state/renderer paths in
     favor of `dev/0.8.37`). Cut all three active `/mnt/data/worktrees/`
     continuation branches from that common base so every worktree satisfies
     `preflight-release-state.py` ancestry from day 1:
     - `/mnt/data/worktrees/s40b-core` (`llm/0.8.37-s40b-core`)
     - `/mnt/data/worktrees/s40b-bindings` (`llm/0.8.37-s40b-bindings-cont`,
       applying the verified 26-path bindings patch and committing a clean WIP
       checkpoint before further edits)
     - `/mnt/data/worktrees/s40b-mcp` (`llm/0.8.37-s40b-mcp`, adding
       `collapse: None` to `probe_frozen_search_drift` in its first commit)
   - Keep `/home/coreyt/.codex/worktrees/s40b{,-bindings}/fathomdb` untouched
     until final verified merge and cleanup; do not reuse checked-out `.codex`
     branch names.

2. **Cross-track API and contract seams locked before Wave 1:**
   - **`EvidenceRefV1` capacity seam:** `EvidenceRefV1` exposes `as_str()`
     (not `.capacity()`) with `TOKEN_MAX_BYTES = 2_048`, while `encode_token`
     uses `format!`. Lock both sides pre-Wave-1 without any new public helper:
     Track A tightens `encode_token` / `EvidenceRefV1` allocation capacity to a
     proved bound (`<= TOKEN_MAX_BYTES` or exact capacity), and Track B charges
     a conservative proved upper bound (`TOKEN_MAX_BYTES` per token) in
     `grouped_output.rs` so Track B does not block on Track A.
   - **`QueryTrace.dropped_edge_hits` invariance and split docs:** Lock that
     `dropped_edge_hits` stays `u32` (no field/type change) per
     [40b-trace-counter-review.md](40b-trace-counter-review.md). Track A owns
     `ADR-0.8.37`, Rust `QueryTrace` docs, `dev/interfaces/rust*.md`, and
     real-DB legacy-1/grouped-0/no-census-entry/error-propagation witnesses;
     Track B owns Python `types.py`, TS `search.ts`, and
     `dev/interfaces/{python,typescript}.md`; Track C owns `SearchOutput.grouping`
     propagation alongside `explanation.trace` and `dev/interfaces/mcp-tools.md`.
   - **`Cargo.lock` freeze:** Freeze `Cargo.toml` dependencies on Tracks A and
     C during Wave 1 so ONLY Track B owns the single already-added `serde` edge
     for `fathomdb-py` in `Cargo.lock` (preserving `--locked` workspace checks).

3. **Mandatory Track B Python governance files added to scope:**
   - `src/python/eval/earp/knobs.py` and `src/python/tests/earp/`
     (`test_catalog_covers_the_search_signatures` introspects `Engine.search`,
     `search_projected_text`, and `search_text_only` and fails if `collapse` is
     unregistered; register as semantic while preserving closed EARP v1 config
     refusal).
   - `src/python/tests/python_surface_additions.json` and
     `src/python/tests/test_slice130_package_boundary.py` (resolve the expected
     `1759 vs 1729` surface delta, `Engine.search` signature pin, and
     `_fathomdb.pyi` stub reversal without regenerating baselines or altering
     40A `63` ops / `105` spellings / pin `468`).
   - Preserve export-parity guards (`src/ts/src/index.ts` exports types only;
     `fathomdb.__all__` exports frozen dataclasses only).

## P1 high-risk seams resolved

1. **Full Track C (`fathomdb-mcp`) file and invariant scope:**
   - Enumerated required MCP files: `src/shape.rs` (`CanonicalSearch`,
     `ACCEPTED_KEYS`), `src/edge.rs` (`context.id` borrowed length,
     1200-byte instructions cap), `src/tools.rs` (`SearchArgs`, `only_paging`
     rejecting `collapse` on continuation, `SearchRun::from_result`, fixed
     `run_limit = 100`, canonical snippet options `max_windows=1` /
     `highlights=true` / `max_point_queries=100`, pre/post `VisibilityStateV1`
     equality on BOTH ordinary and frozen paths, explicit
     `grouping.same_grouped_sequence(grouping)` check refusing `None` witness on
     initial and replay, and `probe_frozen_search_drift` `collapse: None`),
     `src/output.rs` (`SearchOutput.grouping` + draft 2020-12 schemas),
     `src/bridge.rs`, `src/session.rs` (1 MiB/entry, 16 MiB session-wide LRU
     with `Arc`-lifetime accounting, 256/bucket ceiling), `src/seams.rs`,
     `src/main.rs`, and `tests/*.rs`.
   - Any missing `fathomdb-sdk` plumbing discovered by Track C escalates via
     Coordinator to Track A; Track C never mutates `fathomdb-sdk`.

2. **Verification budget, target seeding, campaign placement, and single-shot full gate:**
   - **Budget math (unchanged, never reset):** 240m total, 44m used, **196m
     remaining** = **75m strictly reserved** (45m single clean full verifier +
     30m focused CE / actual 2-core stress) + **121m unreserved** across all
     remaining inner-loop builds, scoped tests, and integration checks.
   - **Target seeding & per-track caps:** Reuse warm
     `/mnt/data/worktrees/s40b-target` (Track A) and
     `/mnt/data/worktrees/s40b-bindings-target` (Track B), and seed
     `/mnt/data/worktrees/s40b-mcp-target` from `s40b-target` BEFORE Track C
     compiles. Enforce summed per-actor caps inside the 121m unreserved pool:
     Track A `<=25m`, Track B `<=30m` (includes owned `.venv` + `npm ci` +
     wheel/NAPI build), Track C `<=30m`, Integration + pre-full-gate checks
     `<=25m`, keeping `>=11m` margin. Stagger heavy Cargo compiles to avoid CPU
     contention.
   - **Campaign placement:** The separately budgeted 45m / `<=500`-request CPU
     campaign runs ONLY on the reviewed, logically verified integrated candidate
     after all non-campaign integration checks pass (with a committed
     prospective manifest first) on a quiet host.
   - **Pre-full-gate 6-point checklist (preventing 40A Attempt 1 failures):**
     1. Reconcile exact latest `dev/0.8.37` commit into the clean integrated
        candidate and **freeze `dev/0.8.37`** until qualification finishes.
     2. Pass `check-sdk-surface-parity.py`, `check-governed-surface-pin.sh`,
        `tests/experiments/test_sdk_registry.py`, `check-public-doc-truth.py`,
        `agent-lint-md.sh`, and `check-board-currency.sh`.
     3. Verify zero repo-hygiene violations (store all raw logs/receipts outside
        the checkout under `/mnt/data/fathomdb/0.8.37/slice-40b-qualification/`).
     4. Provision checkout-owned `.venv` (`setup-python-owned.sh --provision`,
        fresh nonce, verified wrapper digest), root `node_modules`, and
        `src/ts/node_modules` (`npm ci`); warm the integration
        `CARGO_TARGET_DIR`, prebuild `fathomdb` and `fathomdb-inspector` CLI
        binaries and prepend `.venv/bin` + target debug dir to `PATH`; prebuild
        debug NAPI (`FATHOMDB_NAPI_PREBUILT_DEBUG=1`).
     5. Launch ONE detached, unconfined (`PTRACE_TRACEME` for AC-036) `<=45m`
        `agent-verify.sh` supervisor with closed tool pipes, separate gate PGID,
        and durable host PID/start-tick/OS-exit receipts outside the checkout.
     6. Run CE-enabled NAPI (`default-reranker`, since hermetic
        `build-native.mjs` intentionally omits `default-reranker`) against its
        loaded hash (`dist/index.js`) plus actual 2-core stress
        (`taskset -c 0,1`) inside the separate reserved 30m window.

3. **Strict file ownership & two-commit closeout:**
   - **Track A:** `fathomdb-engine`, `fathomdb`, `fathomdb-sdk`,
     `dev/adr/ADR-0.8.37-group-aware-bounded-grouping.md`,
     `dev/interfaces/rust.md`, `dev/interfaces/rust-sdk.md`,
     `dev/interfaces/contracts/search-filter.md`.
   - **Track B:** `fathomdb-py`, `fathomdb-napi`, `src/python/`, `src/ts/`,
     `Cargo.lock`, `dev/interfaces/python.md`, `dev/interfaces/typescript.md`,
     `tests/experiments/test_sdk_registry.py`.
   - **Track C:** `fathomdb-mcp`, `dev/interfaces/mcp.md`,
     `dev/interfaces/mcp-tools.md`.
   - **Coordinator (`/mnt/data/worktrees/fathomdb-0.8.37`):**
     `dev/plans/release-state-0.8.37.json`, `dev/plans/runs/STATUS-0.8.37.md`,
     `dev/plans/0.8.37/**`, `dev/steward/steward-ledger.jsonl`.
   - **Shared cross-seam docs** (`dev/interfaces/wire.md`,
     `dev/interfaces/contracts/graph-evidence.md`): updated once at Integration
     before the cross-seam adversarial review.

## P2 governance and closeout rules locked

- **Two-commit closeout on `dev/0.8.37`:** (1) `git merge --no-ff` the
  qualified 40B candidate -> `<MERGE_SHA>`, then (2) state/board commit setting
  `ladder[40].status = "COMPLETE_ON_RELEASE_BRANCH"`, `sha = <MERGE_SHA>`,
  `next_slice = 50`, `remaining_ladder = [50, 60, 70]`, updating the Slice 40
  row in `STATUS-0.8.37.md` with `<MERGE_SHA>`, running
  `./scripts/check-release-state-views.sh --write` (confirming `execution_hold`
  renders PAUSE), and passing `./scripts/agent-lint-md.sh` +
  `./scripts/check-board-currency.sh`.
- **Worktree cleanup:** Remove verified merged worktrees (both
  `/mnt/data/worktrees/s40b*` and legacy `/home/coreyt/.codex/worktrees/s40b*`)
  only after the closeout commit passes checks, then **pause** per `seq-431`
  (no Slice 50+ or publication).
