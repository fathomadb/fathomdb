---
title: Slice 40 Gate 2 independent review and validation
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Slice40 combined Gate2 plan/design review

**APPROVE after FIX1 — no remaining P0, P1 or P2 findings.**

Independent read-only review of the current planning diff, both proposed40A/40B
contracts, Gate2 handback, state/board and relevant current source. No builds,
tests, models, network or tracked edits were performed.

The single FIX1 was reread against the contracts, Gate2 handback, state/board,
master-plan reconciliation and product-generic memory additions. The original
two P2 findings and their resolutions are retained below. Approval is of this
planning package, not implementation, measurement or publication authority.

## Resolved P2 — active typed cache versus historical property authority

40B's implementation-seam section directs numeric grouping to
`canonical_property_values` and leaves historical feasibility as a possible
later stop. The historical eligibility helpers in `filter.rs` explicitly identify
that table as active-only. Historical filters already read the exact canonical
row's `properties > body` representation and use typed extraction under the
reader snapshot (`text_hit_passes_filter_with_inline`, `extract_typed_node_property`).
Same-snapshot access to the active-only table does not make a missing cache row
an absent historical property. This matters for the promised temporal/frozen
route cells and missing-singleton semantics.

FIX1 now specifies active CPV lookup separately from exact same-snapshot
historical canonical-row extraction, full physical cache identity, registry
rules, properties precedence, scalar tags and exact integers. It requires
equivalent edge-owner extraction to be established before claiming that route.
Only authoritative absence becomes missing. The no-migration/rewrite boundary
and genuine unsupported-extraction stop remain. Historical/current revisions,
properties/body conflicts and absent active-cache/present historical-key cases
are now explicit pre-RED tests. The handback and memory correctly propagate
this distinction. Resolved.

## Resolved P2 — bounded survivor policy before RED/reference authoring

`grouped_v1` fixes resource caps, output quotas and CE-head/tail order, but does
not yet define the survivor/eviction contract inside those caps. Different
choices for Hamming/SQ8/f32 or lexical comparators, per-group retained children,
global replacement, fusion rank compaction and ties can all satisfy the counts
while returning different representatives. The proposed independent bounded-policy
reference therefore lacks a normative expected result at present.

FIX1 now requires an ADR collector-policy subsection and independent technical
design signoff within the first16 engineering hours, before runtime edits,
RED expectations or reference authoring. Required contents cover stable source
enumeration/stream dependence, existing stage metrics/directions, child/global
admission and eviction, ties, evicted-group reappearance, shared ownership,
arm-rank compaction under unchanged RRF and one-shot diverse CE admission.
Hand-derived examples precede RED/reference construction. Recommended child
layers remain recommendations until that normative lock; failure to find a
compliant deterministic policy stops work. No stronger global guarantee or
implementation code is required at this planning gate. Resolved.

## Other reviewed boundaries

40A correctly separates structural consistency from resolver authority,
scored-artifact bytes from canonical-source offsets, whole-span omissions from
clipping and rendered bytes from metadata. Its source-map/bridge/input budgets
and intentional MCP exclusion are coherent.

40B's six public semantic locks, reusable frozen eligibility, strict graph
refusal, private counters, finite work/text/key/CE limits and unchanged absent
path are coherent. Shared ownership can satisfy the1024 descriptor envelope;
fusion must transfer ownership rather than copy another pool, and group/lookup
entries share their separate global cap. The newly explicit64KiB transient
scratch and MCP1MiB-per-continuation/16MiB-session eviction-before-admission
limits address the otherwise material extra-state byte gap. SQLite/model memory
and physical SQL work are correctly excluded from those collector counters.

The state retains40 NOT_STARTED, only20/30 execution is authorized, owner
choices/budgets remain proposed and publication remains held. Scope/verification
allowances are prospective stop limits, not measured capacities or permission
to run now. Source snapshots may live longer with added work; there is no
constant-time or new process-RSS promise. The product-generic memory additions
and non-exhaustive Rust/current strict-wire posture are consistent with these
boundaries. No further material findings.

The package may now be handed to the owner for the explicit independent
G2-S40A/G2-S40B choices. Scope, API/wire deltas and verification remain governed
by those future rulings and the mandatory pre-RED policy checkpoint; this
review does not exercise them. No production source/scripts/tests were changed
by the planning diff. Scoped validation remains separate from full source
qualification; a documentation-only package does not need a full verifier run.

## Coordinator validation receipts

Reviewed against local release base `1772607a019d3e8ad191abd51a97ddabc19ebd0c`.
Two independent specialist audits inspected evidence packaging and grouped
retrieval; a separate read-only reviewer issued the combined plan/design
verdict above. One FIX1 resolved both material findings without source edits.

The coordinator observed exit0 from:

- `scripts/agent-lint-md.sh` (including scoped design/traceability/state checks).
- `scripts/check-release-state-views.sh` and `scripts/check-board-currency.sh`.
- `scripts/tests/test_check_board_currency.sh` and
  `scripts/tests/test_check_release_state_views.sh` (all focused cases passed).
- `git diff --check`.

These validate this documentation/state diff, not feature behavior. No full
workspace verifier, model, benchmark campaign or production test was executed
for this planning-only task. The proposed campaign/verification budgets are
unspent and unapproved. Slice40 remains NOT_STARTED; publication remains held.
