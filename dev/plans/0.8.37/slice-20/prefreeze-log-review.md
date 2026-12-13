# S20 pre-freeze verification selection and log review

Status: READ-ONLY PREPARATION; independent verification has NOT run. Writer's Python/NAPI builds remain active and root has not released a frozen candidate. No build/test/model/environment/target mutation was performed by this reviewer.

## What the inspected receipts actually say

| Existing writer log | Observed evidence |
| --- | --- |
| `s20-o1-routes-green2.log` |2 actual-route tests passed: current/frozen/evidence winners + tampered frozen zero scorer calls + disabled/O8 offset tripwire; graph branches and final-only admission. |
| `s20-o1-tokenizer-green2.log` |7 tokenizer/window tests passed, including Unicode property, byte refusal, word/subtoken tail, added specials and fast token-ID/type/mask parity. |
| `s20-o1-native-green2.log` |41 passed under a broad name filter, including unrelated tests whose names happen to match. This is not41 new CE tests nor a whole-crate pass. It predates the two later actual-route tests. |
| `s20-mcp-handler-green.log` |1 real-database MCP handler integration passed; positive CE controls refused with `bad_argument`/SDK guidance and query counter unchanged, false/absent controls retain ordinary search. |
| `s20-mcp-green.log` |1 closed-input/refusal unit test passed. |
| `s20-facade-green.log` |1 public facade reexport test passed. |
| `s20-ts-green.log` |NOT GREEN: contains TS2339 at tests/ce-observations.test.ts:39, accessing a property on openReport rather than invoking the method. Pending writer correction/rerun; filename is not evidence of success. |

The native logs contain test-result summaries but no embedded command exit-status/candidate metadata. These are inspected writer receipts, not independently executed frozen-source proof. All RED and intermediate failures must remain preserved. The working tree remains modified, so HEAD alone does not identify all tested feature bytes.

## Exact focused checks to independently execute only after freeze

The following filters select actual source/tests and avoid the misleading broad `ce_` count. Commands are prospective, not executed:

```bash
cargo test -p fathomdb-embedder --features default-reranker --lib ce_windows::tests
cargo test -p fathomdb-engine --lib rerank::tests
cargo test -p fathomdb-engine --lib ce_observation::tests
cargo test -p fathomdb-sdk --lib ce_options_tests
cargo test -p fathomdb-mcp --lib ce_controls_tests
cargo test -p fathomdb-mcp --test ce_controls
cargo test -p fathomdb --test reexports ce_observation_and_window_types_resolve_through_facade
```

The engine rerank module includes existing default batch/ordinary-failure/strict-device/blend/cache tests and the new O8/O1 cases. In particular, independently repeat:

- `ce_windows_actual_current_frozen_evidence_routes_and_disabled_offset_tripwire`: real DB, three ordinary/frozen/evidence scorer API calls total, full3-candidate/6-pair pool despite returned limit1, exact late Unicode span, frozen tamper adds zero calls, and O8/default route cannot request offsets.
- `ce_windows_actual_graph_phase_bounds_and_final_only_admission_on_both_hydration_routes`: real DB, optimized/deferred and reference/hydrated branches, FusedTopK pool4×W2×2phases refuses budget15 before scorer then reserves16/attempts8 with final cache_hits3; GraphFts pool_n100 can admit exact prepared6 pairs with only final phase.
- Helper tests retain conservative graph budget/cache behavior, first-call refusal on insufficient total, no ordinary window retry/partial winner, raw/tie/version identity and wrong-length/nonfinite error handling. Graph Both's shared branch and checked arithmetic remain final codediff/coverage checks, not falsely claimed directly exercised by the FusedTopK route test.

For Python, use the finalized checkout-owned candidate installation and its canonical native receipt, then execute `src/python/tests/test_ce_observations.py` plus existing frozen binding/evidence regressions. For TS, require successful candidate native build and typecheck before `tsc` plus node tests; select `ce-observations`, frozen-binding/read-stability and evidence-response tests from the existing package script flow. A newly named green log or a stale `test:prebuilt` .node cannot establish parity. Ensure successful non-null winners/record_version cross both bridges, not only disabled and invalid-option paths.

Before these checks, root/writer finishes lint/typecheck, interface/ADR/parity validators and the whole-diff independent review. After root merges/finalizes the approved feature, root's unchanged strict full verifier remains required; the Slice10 scoped exception is not inherited.

## Independent execution receipts after release

Record command/actual exit code/full log, frozen clean candidate SHA, interpreter/native or NAPI path and hash/features, process role and skipped/test counts. Reconfirm source still matches candidate after execution. Do not edit tests/fixtures, regenerate oracles, borrow another checkout's venv/target/native, or waive failures based on the historical Slice10 experiment baseline. If a failure needs a code change, writer owns it and RED/fix/new candidate replaces the previous frozen execution authority. Model/quality/performance pilots remain separate; this is functional verification only.
