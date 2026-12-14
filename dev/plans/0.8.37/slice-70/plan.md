---
title: FathomDB 0.8.37 Slice 70 integrated qualification and deep alignment
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Slice 70 — integrated qualification, deep alignment and release preparation

## Authority, dependencies and Slice Prep

Close selected core Slices 20/30/40/50 and the bounded disposition of Slice 60.
This planning draft commissions neither current feature implementation nor a tag.
Follow the [master](../plan.md), canonical release/slice template,
`dev/design/release.md`, cross-cutting checklist and accepted ADRs. Publication,
GPU-environment approvals and irreversible `v*` tag push remain separate HITL
steps after a concrete release candidate is reviewable.

Goal: the actual compiled 0.8.37 code, tests, interfaces, package versions and
current engineering/public docs describe the same product. Non-goals are a
surface-only version stamp, fabricated feature/quality claims, stale historical
rewrite, new feature work hidden in qualification or treating green local tests
as proof of successful publication. The seq-426 scoped-runner exception does not
replace final full verification, low-core concurrency or hosted qualification.

## Draft needs, requirements and acceptance

| Requirement | Required witness |
| --- | --- |
| R37-QUAL-VERSION | Discovered package/version inventory, intended exceptions, exact lockstep checks and pre-CI public-surface audit |
| R37-QUAL-TRACE | Every shipped 0.8.37 need/requirement traces Need -> REQ -> AC -> actual passing test ID on the candidate; no contradictory/orphan shipped claims |
| R37-QUAL-DESIGN | Active architecture, subsystem owners, ADR index, catalogs and interfaces agree with code/test behavior and actual counts |
| R37-QUAL-CUDA | Required usage/support review closed with raw source/date/status evidence and explicit owner disposition of policy/artifact actions |
| R37-QUAL-REVIEW | Dedicated independent read-only adversarial review of both alignment parts against compiled code/test evidence before HITL publication approval |

## Part A — repository-wide version and surface audit before CI

1. Discover the full inventory from root `Cargo.toml` and every member manifest,
   plus `Cargo.lock`, Python/runtime/companion packages, TS/npm metadata and
   release packaging scripts. Current inventory is 14 members: 13 under
   `src/rust/crates/` including `fathomdb-vector-simd`, and `src/inspector`.
   Do not rely on the older13-crate AGENTS summary or hardcode a stale list.
2. Apply `bash scripts/set-version.sh --workspace 0.8.37` at the authorized
   candidate-bump phase and verify `--check-files`. **Axis W** packages/dependency
   pins, Python packages/runtimes and TypeScript lockstep at 0.8.37. Preserve
   `fathomdb-embedder-api` **Axis E** 0.8.0 unless its trait changed and a deliberate
   independent bump is approved. Inspector currently has private
   `publish=false` package 0.3.0 rather than inherited Axis W; reconcile its archive,
   displayed version and manifest deliberately, without silently relabelling it.
   Record both exceptions in the audit inventory; an unexplained exception fails.
3. Audit root `README.md`, every workspace crate/Inspector README,
   `src/python*/README.md`, `src/ts/README.md`, `src/ts/npm/README.md`,
   `CHANGELOG.md`, `docs/index.md`, and reference/compatibility/operations/install
   pages for current install pins, options, examples, schema and release links.
   Review `dev/ROADMAP.md`, `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md` and
   `dev/plans/README.md` against the final shipped/deferred feature set.
4. Distinguish candidate truth from publication truth. Preserve historical
   release notes/benchmarks, origin/base-version titles, accepted historical ADR
   identifiers, protocol/schema version IDs, dependency/pin revisions and the
   actual newest-published-release/platform-capabilities state until publication.
   No global `.36 -> .37` replacement. Inventory intentional occurrences with
   reason and witness; remove stale current claims rather than broad lint waivers.
5. Run, before main/cross-OS CI:

   ```bash
   bash scripts/set-version.sh --check-files
   python3 scripts/check-public-doc-truth.py
   bash scripts/agent-lint-md.sh
   bash scripts/agent-lint-docs.sh
   python3 scripts/generate-public-docs.py --check
   python3 scripts/check-sdk-surface-parity.py
   bash scripts/check-governed-surface-pin.sh
   .venv/bin/python -m mkdocs build --strict
   ```

   Use `python3 scripts/generate-public-docs.py --write` only for actual generated
   changes, then inspect the diff and rerun freshness. Treat every nonzero exit
   as a real failure; keep exact compiler/tool diagnostics. Surface pin checks
   must match the exact owner-authorized delta, not merely a new unchecked hash.

## Part B — deep current engineering-document reconciliation

This is an audited behavior reconciliation, not a release-header bump. Build an
alignment table with document section, active claim/ID, shipped source symbol,
actual passing test ID/candidate, old claim disposition and reviewer result.
Historical requirements remain visibly historical/deferred rather than pretending
they shipped or deleting their decision provenance.

- **Needs:** Reconcile `dev/needs.md` Current applicability and shipped N37 needs.
  Remove or mark superseded/unshipped current claims. Preserve the 0.6.0 base
  title where it denotes document origin rather than current applicability.
- **Requirements:** Reconcile `dev/requirements.md` Current applicability and the
  exact shipped R37 requirements. Verify default behavior, bounded/O1/O4/query
  compatibility and fallback/refusal claims; no orphan or contradictory active
  requirement. A measured target is not automatically a product guarantee.
- **Acceptance/tests/traceability:** Reconcile `dev/acceptance.md`,
  `dev/test-plan.md` and `dev/traceability.md`. Every shipped requirement has an
  acceptance criterion and named passing test witness from the actual candidate.
  Connect mechanical delivery, performance claims and held-out quality claims to
  their different gates. Label unavailable/underpowered cells, not fictitious
  passes; include source/native/input and measurement-classification receipts.
- **Architecture:** Reconcile active
  `dev/design/fathomdb-data-plane-architecture-v2.md`: target_release 0.8.37,
  actual last_reconciled, Schema/table/trigger/governed-op/error/member counts and
  O8/O1/O4/precomputed-query data flows. Compute counts from canonical manifests
  and code; do not propagate old header counts. Confirm superseded
  `dev/architecture.md` redirects/pointers and lifecycle classification remain true.
- **Subsystem owners and catalogs:** Review changed owners including
  `dev/design/retrieval.md`, `rust-vec-path-a-design.md`, `bindings.md`, open/config,
  frozen/evidence and packaging/release designs. Update affected entries in
  `dev/design/document-lifecycle.json` and `current-owner-authority.json` with
  actual semantic authority and implementation witnesses. Register every
  new/amended accepted 0.8.37 ADR in
  `dev/adr/ADR-0.6.0-decision-index.md`; no pending proposal is labelled accepted.
- **Interfaces:** Reconcile actual shared contracts
  `dev/interfaces/contracts/search-filter.md`, `graph-evidence.md`,
  `open-config.md` and any affected errors/projections, plus
  `dev/interfaces/{rust,rust-sdk,python,typescript,mcp,mcp-tools,wire}.md`.
  `contracts/mcp.md` and `contracts/wire.md` do not currently exist: audit the
  real owner files rather than creating duplicates merely to satisfy a list.
  Compare signatures, options, errors, response absence/stat populations,
  frozen/evidence/continuation binding, snippets, normalization and defaults
  against compiled Rust/Python/TS/MCP artifacts. Earlier slices owe parity already;
  Slice 70 verifies it instead of absorbing planned parity debt.
- **CUDA review closure:** Complete the partial release review using
  `dev/design/cuda-version-support-review.md`, the saved research/raw signals and
  `ADR-0.8.28-cuda-version-support-policy.md`. Cover the required usage/cross-check,
  driver/Jetson/peer/platform signals with source URL, date and
  MEASURED/REPORTED/INFERRED/UNMEASURED labels. Resolve the accepted CUDA 13 artifact
  action and importance ratings with explicit owner ratification where required.
  Missing data stays disclosed with a concrete owner disposition; do not rename
  partial collection a completed usage qualification. No privileged host/toolkit
  change is implied. Close this review before final qualification starts.

Run the design lifecycle/current-owner and ADR/path checks included in Markdown
lint; inspect every applicable canonical doc manually against the alignment table.
A scripted freshness pass alone does not prove that prose matches behavior.

## Dedicated adversarial review and candidate qualification

Before requesting publication approval, assign an independent read-only reviewer
specifically to **both** alignment parts and their source/test witnesses. The
reviewer checks active versus historical truth, all version exceptions, claimed
score/group/vector semantics, generated inventories and trace completeness.
Resolve material findings with targeted verification and record the exact review
candidate/verdict. An author's checklist or a generic code review is insufficient.

Then freeze a clean candidate with checkout-owned tooling and real native artifact
provenance. Run the full strict `scripts/agent-verify.sh`, applicable
`scripts/check.sh`/long variants, per-slice cross-cutting checks, release/SDK
compile smoke, module boundaries, actual surface pins and
`bash scripts/check-low-core-concurrency.sh`. Qualify claimed CPU/CUDA/OS/arch
features on capable hosts, preserving the existing strict gate semantics; no
skip/unavailable cell becomes a pass. Record commands, exits, feature sets,
source/native receipts and exact candidate. Re-test affected changes after fixes;
never reuse an earlier clean candidate's full-green claim for a changed source.

After pre-CI alignment passes, merge/push only under authorized repo scope and
wait for cross-OS `ci.yml` on the actual main candidate. Review packaging artifacts,
licenses/SBOM where applicable, publisher state for any new package, CUDA route
and registry/install smoke plans before presenting the concrete publication
request. No tag, registry publication or GPU environment approval follows merely
from this plan or a green CI run.

## Closure and handback

Hand back: version/surface inventory with intentional exceptions; deep alignment
and Need->REQ->AC->test table; independent alignment review; resolved CUDA review;
full local/hosted candidate evidence; final shipped/deferred scope and limitations;
and a concrete separately gated publication action. Use release-state JSON and
generated views for slice/next-action status, with factual board prose updated
alongside. After any authorized publish, verify live exact-version registry
installs, GitHub Release and Docs Pages before declaring release completion.
