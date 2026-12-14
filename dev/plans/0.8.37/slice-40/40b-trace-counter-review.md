---
title: Slice 40B trace counter review
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Grouped dropped_edge_hits contract — bounded read-only decision review

Recommendation: APPROVE the proposed precise grouped_v1 known-work definition as an in-scope contract refinement, before any further implementation. The current literal0 under the unchanged legacy documentation is NOT approved as a completed truthful contract. Runtime/doc integration remains OPEN; no test/build/code change was performed by this review.

Smallest defensible contract keeps the existing u32/int/number carrier and encodings:

- Without collapse, preserve the exact existing counterfactual diagnostic, saturation and errors.
- With successful grouping.policy_id=grouped_v1, define this field as edge-FTS candidates delivered to the grouped collector and then rejected by a node-scoped attribute predicate. Current grouped policy admits eligibility in SQL before delivery and has no such post-admission rejection stage, so its exact known-work count is0. It is NOT the legacy counterfactual census, NOT an unknown encoded as zero, NOT a count/estimate of SQL-filtered edges, and does not imply that no matching/excluded edges exist. Group/quota/cap pruning is not this metric.

The route distinction must be explicit in ADR107, Rust QueryTrace docs, Python/TS field docs and MCP/interface documentation, with grouping context preserved wherever this trace is emitted. Explain why this deliberate new-route definition differs from the ungrouped legacy quantity. Do not silently redefine the common field or market the grouped zero as an empty-corpus/excluded-edge claim. The same trace already has explicitly route-qualified vector_hits semantics.

Source basis:

- Engine search_types.rs:504–507 currently promises Edge-FTS candidates rejected because a predicate is node-scoped. Under that unqualified wording, a grouped zero is misleading when matching edges were SQL-excluded.
- search/fts_fast_path.rs:1007–1061 strips attribute/property predicates, executes a separate unbounded matching-edge query and tests node filters to produce the legacy census. That query must not be imported into grouped scope or bounded/truncated and then called an exact count.
- Grouped collapse/sources.rs:89–103 places edge eligibility into SQL before rows are delivered; :162–193 counts/adopts only delivered rows. Grouped search/fusion_stage.rs:575–590 currently constructs the trace with literal0; this is defensible only with the new explicit known-work definition and proof that no post-admission attribute rejection occurs.
- ADR107:47 requires lexical SQL eligibility before delivery; :120–124 limits diagnostics/legacy aliases to allowed work and rejects reconstructible withheld counts. The proposed grouped known-work definition satisfies that scope without an auxiliary scan or new budget.
- Native PyO3/NAPI and MCP forward u32. Python _sdk_search.py:540–547 and TS search.ts:978–981 require u32; Python types.py:1386–1388 and TS search.ts:744–745 repeat the legacy semantic promise. Retyping null/optional or omitting the field would create a wider cross-SDK shape/compatibility change unnecessarily.
- Legacy slice135_edge_explanation_row_error.rs:43–98 requires ungrouped count decode failure to return Storage, not0. test_hooks_core/slice15e_prekn_filterable.rs:594–602 requires the ungrouped excluded-edge control to equal1. Preserve these tests unchanged.

Required future witnesses: a real-DB query with a known matching but node-attribute-excluded edge gives legacy1 and grouped0 with explicit grouped context; grouped execution does not enter the counterfactual query; actual grouped row/query decode failures still propagate rather than becoming0; empty/no-attribute and all supported serializers preserve the route context and unchanged u32 shape. Do not fabricate RED if an already-existing WIP behavior is baseline GREEN; report that honestly and use meaningful new integration/error/scan-entry witnesses for actual changes.

This is a deliberate public semantic clarification for the already approved versioned new route, requiring narrow ADR/interface registration and independent diff review, but not a new owner decision, public type/operation, extra scan/budget or field retype. If preserving the old counterfactual census on grouped routes is instead demanded, that requirement remains OPEN for a separate bounded-carrier/scope decision; an invented zero is not an acceptable fallback.

Wrap-up: no worker, test, build, full verifier, model or campaign was started; no source/test files were edited. All review commands have exited; no jobs remain. This report authorizes no further work, and implementation/qualification remains for the owner-directed next session.
