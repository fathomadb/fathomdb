---
title: FathomDB 0.8.37 Slice 40 evidence helper and bounded grouping
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40 — independently closable 40A and 40B

## Authority and current state

Gate1 seq-419 approves the capabilities. **G2-S40A/G2-S40B are approved at
seq-429**, amended at **seq-430** (active-only CPV grouping, at-least-one
reachable filterable class, truthful vector exhaustion), and bounded by the
**seq-431** owner pause after Slice 40. Slices 20/30 closed locally on
`e485ed071`; Slice 40 is `IN_PROGRESS`:

- **40A — `COMPLETE_ON_RELEASE_BRANCH`** (`4874b7ac1` / `f29c2e883`, seq-432/433):
  qualified candidate `5f1f7cf23` passed the replacement full verifier (exit 0,
  68 PASS / 2 canonical SKIP / 0 FAIL / 0 excluded, Linux CPU), merged as-is,
  and its worktree was removed. No further 40A work or full run is authorized.
- **40B — `PAUSED_AT_OWNER_SESSION_HANDOFF`** (`a663c7765`, seq-434):
  [ADR 107](../../../adr/ADR-0.8.37-group-aware-bounded-grouping.md),
  [40b-surface-lock.md](40b-surface-lock.md),
  [40b-continuation-lock.md](40b-continuation-lock.md),
  [40b-binding-byte-ledger.md](40b-binding-byte-ledger.md), and
  [40b-trace-counter-review.md](40b-trace-counter-review.md) are locked.
  Preserved WIP consists of clean core checkpoint `f713e2abb`, 26 staged
  uncommitted bindings paths on `ecb4ce884` (backed up at verified patch
  `SHA256 5e310b4b...e250`), and untouched MCP. Verification budget: **44m/240m
  used, 196m remaining** (**75m strictly reserved** for one clean full verifier
  `<=45m` + focused CE / actual 2-core stress `<=30m`, **121m unreserved**);
  separately budgeted 45m / `<=500`-request CPU campaign is untouched.
- **Later slices and publication remain held** (`seq-431`).

Use the [canonical workflow](../../prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md),
Standard ceremony, direct read-only specialists, one writer per checkout,
RED-first code and independent adversarial review. All active continuation
worktrees live under `/mnt/data/worktrees/` (owner confirmed 2026-12-13).

## Execution contracts

| Part | Deliverable and dependency | Current state & closure |
| --- | --- | --- |
| [40A](40a-contract.md) | Shared stateless Rust/Python/TS exact evidence packer plus verified CE-source mapping; uses existing resolver, CE variant consumes completed 20 | **COMPLETE locally (`4874b7ac1`)**, full verifier exit 0, worktree removed; no further 40A runs |
| [40B](40b-contract.md) | Group-aware bounded collectors before lexical/vector/fusion/CE cutoffs; consumes completed 20 score/pool semantics | **IN_PROGRESS (paused at `a663c7765`)**; finish all supported route/semantic/resource/SDK/MCP cells, unchanged ungrouped path, independent review, and single full qualification, then pause (`seq-431`) |

The owner approved both independently closable parts. Preserve source/identity/authorization
boundaries; no new schema/native runtime, provenance mutation or governed engine
verb. Exact mode, answer synthesis, graph-ranking redesign, attribution/quality
promotion and publication remain excluded. Nonblocking empirical claims stay60;
full release/hardware/deep engineering alignment stays70.

## Material design corrections from current code

- Existing pack_context budgets characters and excludes framing. 40A adds a
  separate helper with an all-in rendered UTF-8 byte cap and positional maps.
- CE winner offsets identify the scored artifact body, not automatically the
  canonical source. Mapping requires verified byte identity, otherwise unmappable.
- Schema41 packed attributes conflate numeric values with missing values. 40B
  requires authoritative typed snapshot-local lookup without projection rewrites.
- Current preselection/FTS materializations can precede collectors. Grouped paths
  stream thin identities before those allocations and every claimed lossy cap.
- FrozenReadContextV1 binds eligibility/read state, not query/ranking controls.
  Preserve reuse and carry collapse in requests and stored continuations.

## Recorded owner rulings and approved budgets

The [Gate2 handback](../gate-2/slice-40-contracts.md) records the approved
choices and independent execution approvals G2-S40A / G2-S40B. Detailed
resource limits, TDD acceptance, interface/ADR deltas, campaign protocols and
stop rules are in each contract. No approval is inferred from elapsed time.

Engineering forecasts are24–40hours for40A and64hours for40B. New CPU campaigns
are15/45minutes respectively, $0; separate verification allowances are4hours
per part with one clean full source verifier candidate each. No budget is
borrowed from completed10/20/30. There is no new general latency/RSS SLO:
71.2/111.5ms remain only the approved short1k M02/M03 control ceilings.

## Prerequisites and handback discipline

Before RED: record owner-approved semantics/budgets, the exact public/wire/pin
and any ADR delta, prospective input/measurement manifest and source/native
identity. Before closure: actual passing test IDs, bounded receipts, owned
native verification and independent code review; update state through its JSON
single writer and regenerate views. Source work does not inherit Slice10's
experiment-only scoped-verification exception. Unsupported platform gates stay
explicit; local closure is not origin/main landing or publication approval.

## Adjusted Slice 40B parallel continuation plan

Incorporates all P0/P1/P2 findings from the independent adversarial plan review
in [40b-execution-plan-review.md](40b-execution-plan-review.md).

### Pre-wave setup (serialized, before Wave 1)

1. Verify live `/home/coreyt/.codex/worktrees/s40b-bindings/fathomdb` matches
   the preserved binary patch (`SHA256 5e310b4b...e250`); leave both legacy
   `/home/coreyt/.codex/worktrees/s40b{,-bindings}/fathomdb` checkouts
   untouched until final verified merge and cleanup.
2. Construct ONE clean shared pre-Wave-1 base branch
   `llm/0.8.37-s40b-base` merging exact `dev/0.8.37` HEAD + `f713e2abb`
   (resolving plan/state/renderer paths in favor of `dev/0.8.37`) so every
   continuation worktree satisfies `preflight-release-state.py` ancestry and
   inherits `f713e2abb`'s stronger evidence-mint witness from day 1.
3. Cut three isolated worktrees under `/mnt/data/worktrees/` from
   `llm/0.8.37-s40b-base` (never reusing checked-out `.codex` branch names):
   - `/mnt/data/worktrees/s40b-core` (`llm/0.8.37-s40b-core`, reusing warm
     `/mnt/data/worktrees/s40b-target`)
   - `/mnt/data/worktrees/s40b-bindings` (`llm/0.8.37-s40b-bindings-cont`,
     reusing warm `/mnt/data/worktrees/s40b-bindings-target`; apply verified
     26-path bindings patch and commit a clean WIP checkpoint first)
   - `/mnt/data/worktrees/s40b-mcp` (`llm/0.8.37-s40b-mcp`, seeding
     `/mnt/data/worktrees/s40b-mcp-target` from `s40b-target` before compiling;
     first commit adds `collapse: None` to `probe_frozen_search_drift` so
     `fathomdb-mcp` compiles cleanly against `f713e2abb`)
4. Lock three cross-track contracts before Wave 1 edits:
   - **`EvidenceRefV1` capacity seam (no new public helper):** Track A tightens
     `encode_token` / `EvidenceRefV1` allocation capacity to a proved bound
     (`<= TOKEN_MAX_BYTES`), while Track B charges a conservative proved upper
     bound (`TOKEN_MAX_BYTES` per token) in `grouped_output.rs`.
   - **`QueryTrace.dropped_edge_hits` invariance:** Field stays `u32`; Track A
     owns `ADR-0.8.37` / Rust `QueryTrace` docs / real-DB witnesses, Track B
     owns Python `types.py` and TS `search.ts` docs, Track C owns
     `SearchOutput.grouping` alongside `explanation.trace` and `mcp-tools.md`.
   - **`Cargo.lock` freeze:** Tracks A and C add zero `Cargo.toml` dependencies
     during Wave 1 so ONLY Track B owns the single `serde` edge for
     `fathomdb-py` in `Cargo.lock` (`--locked` checks stay green).

### Wave 1 — Three parallel tracks with strict file ownership

| Track | Worktree / Cap (of 121m unreserved) | Exclusive owned scope | Deliverables |
| --- | --- | --- | --- |
| **A: Core** | `/mnt/data/worktrees/s40b-core` (`<=25m`) | `fathomdb-engine`, `fathomdb`, `fathomdb-sdk`, `ADR-0.8.37`, `dev/interfaces/{rust,rust-sdk,contracts/search-filter}.md` | `dropped_edge_hits` docs + real-DB witnesses; pre-copy `quant_mode` guard; 64 KiB scratch & 16 MiB coexistence witnesses; 100k boundary/cancellation/route matrix; broader stronger-mint witnesses; `EvidenceRefV1` allocation bound |
| **B: Bindings** | `/mnt/data/worktrees/s40b-bindings` (`<=30m`) | `fathomdb-py`, `fathomdb-napi`, `src/python/`, `src/ts/`, `Cargo.lock`, `dev/interfaces/{python,typescript}.md`, `tests/experiments/test_sdk_registry.py` | 16 MiB bridge phase ledger (real large-body refusal, Unicode/control/exact-cap±1, CE/JSON entry counters); Python getter caching + real-DB rerun + `eval/earp/knobs.py` + `python_surface_additions.json` + `test_slice130_package_boundary.py`; TS explicit-`null` refusal + export parity; GraphArm/expand refusals |
| **C: MCP** | `/mnt/data/worktrees/s40b-mcp` (`<=30m`) | `fathomdb-mcp` (`shape.rs`, `edge.rs`, `tools.rs`, `output.rs`, `bridge.rs`, `session.rs`, `seams.rs`, `main.rs`, `tests/*.rs`), `dev/interfaces/{mcp,mcp-tools}.md` | Fixed-100 same-route replay; pre/post `VisibilityStateV1` equality on ordinary & frozen routes; explicit `same_grouped_sequence` check refusing `None`; stable material commitment + original-ref retention; `SearchOutput.grouping` + draft 2020-12 schemas; owned-stdio `F = I + P + 34` / `3F + 3*min(F,2MiB)` framing & 1 MiB/16 MiB session LRU + `Arc` accounting |

- Stagger heavy Cargo compiles across tracks (`CARGO_PROFILE_DEV_DEBUG=0`,
  `CARGO_BUILD_JOBS=4`, CPU-only `FATHOMDB_EMBED_DEVICE=cpu` /
  `FATHOMDB_RERANK_DEVICE=cpu`) and track summed per-actor verification time
  against the `121m` unreserved balance (`<=25m` remaining for Integration +
  pre-gate, `>=11m` margin).
- Any `fathomdb-sdk` gap discovered by Track C escalates via Coordinator to
  Track A; Track C never mutates `fathomdb-sdk`.

### Wave 2 — Parallel seam reviews, integration, campaign & qualification

1. **Parallel read-only adversarial reviews:** Audit Tracks A, B, and C
   independently as each completes scoped RED->GREEN checks; fix P0/P1/P2
   findings in each track's own worktree.
2. **Serialized integration & cross-seam review (`<=25m` budget):** Merge
   verified Tracks A + B + C onto one clean candidate reconciled with exact
   `dev/0.8.37` HEAD, update shared cross-seam docs (`dev/interfaces/wire.md`,
   `dev/interfaces/contracts/graph-evidence.md`), pass parity/pin/EARP/doc-truth/
   markdown/state/hygiene checks, and complete a read-only integrated diff
   review.
3. **Quiet-host bounded CPU campaign (separately budgeted `<=45m`, `<=500` reqs):**
   Run ONLY after all non-campaign integration checks and reviews are green,
   with a committed prospective manifest first, checking `71.2/111.5ms`
   short-control ceilings and `<=2%` paired disabled p95 guard with uncertainty.
4. **Pre-full-gate 6-point checklist & single reserved qualification (`75m` reserved):**
   - Freeze `dev/0.8.37` at the reconciled commit until qualification finishes.
   - Pre-warm the integration `CARGO_TARGET_DIR`, prebuild `fathomdb` and
     `fathomdb-inspector` CLI binaries on `PATH`, provision checkout-owned
     `.venv` (`setup-python-owned.sh --provision`, fresh nonce, matched wrapper
     digest), root `node_modules`, and `src/ts/node_modules` (`npm ci`), and
     prebuild debug NAPI (`FATHOMDB_NAPI_PREBUILT_DEBUG=1`). Keep all raw logs
     outside the checkout under `/mnt/data/fathomdb/0.8.37/slice-40b-qualification/`.
   - Run ONE detached, unconfined (`PTRACE_TRACEME` for AC-036) `<=45m`
     `agent-verify.sh` supervisor with closed pipes, separate gate PGID, and
     host PID/start-tick/OS-exit receipts.
   - Run CE-enabled NAPI (`default-reranker`) against loaded hash
     (`dist/index.js`) plus actual 2-core concurrency stress
     (`taskset -c 0,1`) in the separate reserved `30m` window.
5. **Two-commit closeout on `dev/0.8.37`, cleanup & owner pause (`seq-431`):**
   - Commit 1: `git merge --no-ff` qualified 40B candidate -> `<MERGE_SHA>`.
   - Commit 2: update `dev/plans/release-state-0.8.37.json` (Slice 40
     `COMPLETE_ON_RELEASE_BRANCH` with `<MERGE_SHA>`, `next_slice: 50`,
     `remaining_ladder: [50, 60, 70]`, `execution_hold` active), update the
     Slice 40 row in `STATUS-0.8.37.md`, run
     `./scripts/check-release-state-views.sh --write`, and pass
     `./scripts/agent-lint-md.sh` + `./scripts/check-board-currency.sh`.
   - Remove verified merged worktrees (both `/mnt/data/worktrees/s40b*` and
     legacy `/home/coreyt/.codex/worktrees/s40b*`), then **stop and hand back**
     per `seq-431` (no Slice 50+ or publication).
