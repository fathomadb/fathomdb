---
title: FathomDB 0.8.37 Slice 10 baseline and manifests
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 — owned setup, current baseline and acceptance manifests

## Authority and current status

**COMPLETE LOCALLY — final receipt commit `98c733adc`; closure authorized by seq-426.**
See the [final handback](../gate-2/slice-10-final-handback.md). The execution instructions
below preserve the approved protocol/history; they commission no further Slice10 run.

**INITIAL GATE 2 SCOPE APPROVED — seq-424.** Gate 1 rulings are authoritative at
seq-419..423. [Package review](../gate-2/review.md) defines baseline-only execution
permission. Do not treat the approved core scope as an implementation commission.

Branch `dev/0.8.37`, worktree `/mnt/data/worktrees/fathomdb-0.8.37`.
Published .36 tag is `10d1a16044d007de4e1a63c1d790b7bbba7267c2`;
planning base is `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`. Code/manifests/locks
must match the tag for the source-bound CPU control. Post-tag README-only
changes are disclosed. No registry-installed provenance is claimed for it.

## Slice Prep — goals, non-goals and deliverables

Prepare owned tooling/native CPU artifacts, lock actual fixture/model/native
hashes and host affinity, execute only existing .36 baseline behavior within
budgets, inventory a valid independent quality split, and propose absolute
latency/RSS caps for evidence-backed Gate 2 review. Preserve .36 numeric,
readiness, snapshot and scope invariants.

No product feature implementation; no batch/thread tuning, O1 windows, grouping,
precomputed-query or adapter policy treatments; no paid LLMs, model downloads,
CUDA/driver changes, production ORT, Exact mode or loaded QueryOnly. No broad
50k/100k or all-SDK/platform matrix. A blocked quality cell stays blocked. The only proposed executable changes
are the two narrowly scoped, test-first baseline-tooling items below; they
become authorized only with this Gate2 plan approval.

Outputs: provenance lock, resolved real runner/arm bindings, host lock, baseline
raw samples and aggregate receipts, exact corpus/query/label/split hashes,
filled baseline-lock where measurable, and a ceiling/manifest addendum. Keep raw
corpora, model data and predictions under ignored `data/0.8.37/slice-10`; commit
only content-free digests, counts, commands/exits, summaries and approval status.
The SDK runner requires a fresh absolute output directory outside the checkout;
its raw B01 output is `/tmp/fathomdb-037-s10-run-b01`. The ignored local data
root retains resolved inputs and standalone checkpoint receipts.

## Draft needs, requirements and acceptance

- N37-BASELINE: comparisons use a current, inspectable source/model/data control.
- R37-S10-PROVENANCE: exact source, native wheel/library, model and fixture digests;
  own .venv, no editable wheel, no inherited treatment overrides or false verified
  runner metadata. AC37-S10-PROVENANCE: independent rehash and ownership check.
- R37-S10-SAMPLING: fixed query IDs, cell/seed/budget, warm/cold boundary and
  paired units. AC37-S10-SAMPLING: command/config/exit receipts and unchanged
  manifests; no expanding repeats until pass or calling20queries100independent.
- R37-S10-CAPS: caps are baseline-derived and reviewed before treatment.
  AC37-S10-CAPS: actual p95/RSS receipts, correct uncertainty, explicit design
  scratch bound, proposed cap values or a named unresolved cell; no null-as-pass.
- R37-S10-QUALITY: disjoint curated labels and dev-calibrated operating policy.
  AC37-S10-QUALITY: split/label/license hashes, family independence evidence and
  no held-out tuning. Insufficient valid cases is blocked/inconclusive evidence,
  not a reason to generate gold or reuse consumed experiments as untouched proof.
- R37-S10-BOUNDARY: no feature/treatment/publish action before its approval.
  AC37-S10-BOUNDARY: diff/receipt audit and authorization flags remain accurate.

## Architecture and source alignment

Use existing SDK benchmark/driver schemas and source-bound setup. Current
`sdk_benchmark.py::bootstrap_ci95` describes mean uncertainty, while p95 is
computed separately. Do not relabel a mean interval as p95 confidence. Baseline
source provenance must supplement current runner `source_provenance=unverified`.

The runner explicitly rejects FATHOMDB/RAYON/OMP/OPENBLAS overrides; default CPU
artifact avoids a forced-device environment bypass. Tuning env/grid and new
feature driver support belong to later approved TDD work. The existing
`gpu_speedup` example compares single/batch aggregate throughput and relaxed
cosine parity; it is not a stage-timing/strict-equivalence/ingest oracle and is
not part of this default-only baseline campaign.

Existing caches and genuine SDK fixtures are inventoried and rehashed in
inputs.json. Full staging helper also emits50k/100k; --smoke reduces10k to24.
Use the verified existing selected fixtures, not either shortcut. Cached previous
quality results cannot be a new untouched hold-out.

## Narrow benchmark-tooling prerequisites (included in this Gate2 proposal)

The initial source inventory found two missing capabilities. They are explicit
Slice10 work, not unsupported controls disguised as existing executable inputs.

1. **Existing CE argument forwarding only.** Extend strict benchmark case
   validation in `experiments/sdk_benchmark.py` and decoding/forwarding in
   `experiments/sdk_drivers/python_driver.py` for existing production
   `engine.search` controls `rerank_depth` and `pool_n`. No new product option,
   environment bypass, alternate SDK, window/group/query-vector mode or ranking
   semantics. Preserve old defaults and strict unknown-key/range rejection.
   The arm artifact schema is `sdk.arm.v1`; `sdk.driver.v2` is the protocol,
   not the arm-file schema. Resolve and hash both after the extension is tested.
   RED: add pure codec/validator assertions for accepted and invalid CE controls
   in `tests/experiments/test_sdk_benchmark_v2.py` and
   `tests/experiments/test_sdk_python_driver.py`; stage failing tests before code.
   Real-database owned-wheel integration must show B03 actually reaches the
   existing reranker and emits measured CE output; no mocked DB or model-absent
   skip can establish this. Forwarding tests do not prove .36 model performance.
2. **Small reusable offline statistics module.** Add
   `experiments/benchmark_statistics.py` and
   `tests/experiments/test_benchmark_statistics.py`, using existing NumPy/SciPy
   dev dependencies, not a new framework. Scope: read locked per-query sample
   blocks, nearest-rank p95, fixed-seed query-cluster resampling, ratio/upper
   uncertainty, input/sample validation and content-free receipt output. Never
   change or relabel existing mean-CI fields. RED fixtures encode analytic
   quantiles, repeated paired query blocks, fixed-seed reproducibility, invalid
   samples/missing cluster identities, degenerate intervals and explicit
   inconclusive outcomes. Compare analytic quantiles with a separate reference;
   do not generate gold from the new helper. The future analysis invocation is
   executable only after those tests and its strict input/output binding pass.

Register the offline statistics tests in the existing explicit experiment-test
list in `scripts/agent-test.sh`; do not remove or weaken any existing gate.
Review these diffs independently. Run scoped lint/typecheck and affected tests;
source/test/executable changes also require `agent-verify.sh` per AGENTS.md.
Provision the checkout-owned developer environment first; a full-gate preflight
failure is a blocker, not permission to borrow system/foreign Python. Add a
90-minute verification budget separate from the build and measurement budgets.
That original budget ended with an incomplete verifier. Seq-425 authorizes one
additional clean full run within45minutes; [extension record](../gate-2/verification-budget-review.md).
Seq-426 approves the [mechanical hybrid/CE amendment](../gate-2/mechanical-hybrid-ce-protocol.md),
one additional final20-minuteCPU/$0 campaign and experiment-only scoped verification.
Do not rerun the full workspace gate for that runner. Require known literal target
membership on every call with ranking unverified. Close Slice10 after M02/M03;
long-body/no-answer inputs are Slice20 pilot setup, not a Slice10 extension.
Original measurement attempts remain spent; the new campaign has one attempt.
No product/native identity change follows from benchmark-only work.

## Execution steps — only after initial Gate 2 approval

1. **Freeze inputs and authorization.** Run `python3 scripts/release-current.py`,
   inspect branch/status and run `bash scripts/preflight.sh --worktree
   /mnt/data/worktrees/fathomdb-0.8.37`. Confirm Gate2 baseline authorization and
   manifest digests before model/build work; benchmark-tooling RED tests follow owned setup. Stage/commit reviewed planning
   work first; no product changes or foreign writer in this checkout.
2. **Select owned tools.** Select Node26.13.1 from .nvmrc and npm11.20.0 from
   packageManager; use Rust1.95.0 and Python>=3.11. Validate exact actual versions.
   Root Markdown tooling may already be provisioned for plan checks. Do not use
   broad bootstrap that can change hooks or invoke sudo. Commands:

   ```bash
   npm ci --offline
   bash scripts/setup-python-owned.sh --tools-only
   bash scripts/setup-python-owned.sh --check-ownership
   ```

   If an offline package is missing, use allowed registry access for pinned
   setup; never borrow another checkout's mutable install or venv. No upgrades.
3. **Verify source equivalence and build CPU control.** Compare code/manifest/
   lock inputs against the recorded .36 tag (exclude documented README-only
   changes); record file-set and diff exit. Run owned noneditable build:

   ```bash
   bash scripts/setup-python-owned.sh --provision --features pyo3/extension-module,default-embedder,default-reranker
   ```

   Record actual wheel/native hashes, source/build receipt, cargo feature closure,
   Python version and installed package path. Confirm no embed/rerank CUDA feature
   and no foreign module path. The source-bound control is not a published-wheel
   smoke. Hash cached BGE/TinyBERT assets against loader pins before loading; if
   cache is missing/corrupt, report the missing prerequisite before downloads.
4. **Lock host/data and real runner inputs.** Rehash all inputs again. Verify
   actual1000/10000 row and20query counts, model identity and token lengths for
   any long-input cells. Use `lscpu -p=CPU,CORE,SOCKET,NODE` to select/freeze the
   first four distinct NUMA0 physical cores permitted by current affinity; record
   CPU model/ISA/load/memory, exact IDs and process allocation. No idle-host loop.
   After the tested forwarding extension, construct real sdk.experiment.v2
   config and Python sdk.arm.v1 artifact (sdk.driver.v2 protocol) from
   existing templates, selected cases/fixtures and owned interpreter. Resolve
   every path/hash and original query order. Preserve raw source_provenance value
   and add independent attestations. Verify no undeclared environment keys.
5. **Validate then run current-product controls.** These are actual CLI shapes;
   planning JSON is never passed directly to a runner:

   ```bash
   .venv/bin/python -m experiments.sdk_benchmark validate data/0.8.37/slice-10/resolved-sdk.json /tmp/fathomdb-037-s10-validate-output
   .venv/bin/python -m experiments.sdk_benchmark run data/0.8.37/slice-10/resolved-sdk.json /tmp/fathomdb-037-s10-run-output
   ```

   Launch under the locked taskset and selected environment, serialize cells,
   use fresh output paths, capture real exits. Five repeats and2warmups per each
   of20queries are100timed calls per cell. Observe cold setup separately. Use
   the unchanged300s genuine10k dense-readiness attempt; a timeout is a checkpoint
   result and blocks dependent query cells, not a reason to extend the deadline
   or score a partially ready store as complete. Stay within fixed budgets.
6. **Calculate receipt-backed caps and quality readiness.** Derive p95 with
   nearest-rank convention and paired query-cluster uncertainty from raw samples;
   do not use the runner mean CI. Use the tested, independently reviewed offline
   helper above; failed/missing analysis remains a blocked cap. Fill observed
   baseline-lock fields and
   propose absolute caps by the locked formulas; freeze design scratch budgets.
   Long-body/quality cells without valid fixtures remain pending. Collect only
   permitted label/split metadata; do not execute O1 or no-answer treatments.
7. **Independent evidence review and Gate 2 return.** Check actual receipt/hash/
   command/exit consistency and sampling, flag all unexercised cells. Present
   numeric absolute ceilings and missing inputs for Gate2 review before any
   feature-treatment evaluation. A partial lock unlocks no unsupported cell.
   Public API/admission ADR and exact governed-pin deltas remain later concrete
   review work within approved core scope.

## TDD and proportional verification

This slice measures existing product behavior with narrowly scoped benchmark
plumbing. No new SDK/engine feature is authorized. Stage failing tests before the
CE-forwarding and offline-statistics code, then implement and run their affected
real-DB/protocol/statistical checks; keep test oracles fixed. Verify JSON/cross-refs,
release-state views, exact source/tag/assets, owned environments, real runner
validation and control/control reproducibility. Native setup is a build; report
failures and compiler diagnostics unaltered. Run the required full gate for
executable/test changes, with its owned-venv preflight; no skipped gate is green.

If the two scoped extensions are insufficient, stop the affected cell and report
the concrete gap rather than widen the harness or bypass schema/environment
checks. No snapshot/gold regeneration. Source-bound product files must still
match .36; benchmark-only commits and exact helper/driver hashes are disclosed.

## Stop rules and hand-back

Stop a cell on wrong provenance, digest/count mismatch, unknown source ownership,
invalid configuration, unavailable metric/host/model input, cap violation or
corrupt/ineligible store. Fixed sample/build/time/storage budgets cannot grow
silently. Report inconclusive statistics honestly; missing CUDA or cross-OS
cells are unexercised. Re-read relevant source/ADRs/memory after two same-issue
failures. Do not change driver/toolkit, production identity, timeout or oracle.

Hand back content-free receipts and a filled/reviewed cap proposal. Gate 1
rulings are closed and cited; no confirmation of them is scheduled. The approval
requested now concerns this concrete Slice10 protocol and its evidence-dependent
Gate2 cap lock, not publication or all future feature treatments.

## Execution corrections and blocked cells

Initial approval is seq-424. See [approval digests](approval.json). Concrete
runner binding uses lowercase case IDs and `steady_after_declared_warmup` for
the approved two warmups; existing runner validation rejects uppercase IDs,
first-pass-plus-warmup and checkout-relative output paths. Those validation
failures ran no measurements and are not RED implementation evidence. The
[review supplement](integration-review.md) independently checked the corrected
path/manifest/artifact bindings.

The newly authored real CE proof initially omitted the required explicit
benchmark timestamp. Independent review identified a fixture-authoring error;
only that setup was corrected, preserving every finite-CE and default-path
assertion. The real owned-wheel proof subsequently passed. This is distinct
from the valid failing codec and statistics regression receipts.

[Oracle audit](oracle-readiness-audit.md) found the pinned fixtures have only
one-ID exact oracles. B01 limit10 can return its one lexical match. B02/B03
limit10 dense/CE cells remain blocked; neither generated gold, a weaker oracle
nor a silent limit1 substitution is authorized. B04 uses one standalone public
SDK process because the normal five-repetition runner rebuilds five stores and
uses a different ingest timer. Its first-write deadline remains300seconds.

All timings disclose shared-host load and overlapping verification activity.
A derived lexical-only number is a review proposal, not a clean-host, hybrid,
CE or long-window guarantee. Missing quality inputs and memory scratch bounds
remain explicit; no partial receipt authorizes a feature treatment.
