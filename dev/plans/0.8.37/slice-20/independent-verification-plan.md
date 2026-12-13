# S20 independent verification checklist

Prepared read-only from the active S20 checkout, approved Slice20 contract and FIX1 window-policy design. Execution is NOT started: C30 quiet window remains in effect. Root coordinates the final frozen candidate and serialized execution; this plan does not add a pilot, numerical claim or owner gate.

## Entry and evidence rules

- Freeze the feature-complete commit, actual branch/source hashes and clean status. Preserve staged RED receipts before GREEN; do not regenerate gold/snapshots or change an existing oracle to pass.
- Use this checkout's owned interpreter/noneditable native wheel and exact selected source/features; validate the canonical native receipt. Never borrow the release checkout's qualified .36 wheel for candidate binding tests. Keep production-native and test-hook receipts distinct.
- Follow lint → typecheck → affected tests → strict full verifier. Report skip/exclusion/preflight failures explicitly. A model-free/scoped pass is not full green. No native/model/download/timing execution until root releases the C30 quiet window.

## Regression matrix

| Area | Required invariant and concrete check | Existing anchors / remaining proof |
| --- | --- | --- |
| Default and O8 | No options returns no sidecar and retains legacy numeric order/blend/head+raw-RRF-tail, error behavior and offset-free fast path. Observation-only preserves successful numeric results while exposing actual raw0 versus failed neutral0.5; unavailable/disabled/out-of-pool stay distinct. No inverse-sigmoid fabrication. | `rerank/tests.rs` existing batch/error/blend/cache tests plus `ce_observations_*`; add/confirm explicit option-off scorer/tokenizer-path tripwire and successful default-versus-observed result parity. |
| Ordinary / frozen / evidence | Same selected-record logits, policy, spans and phase receipt after final sort/limit. Tampered/wrong-store/stale eligibility tokens fail before scoring and preserve existing error precedence; evidence adds no hidden second search/scoring pass. Lifecycle start/completed/failed events remain correlated. | Native `search_api.rs` normal/frozen/evidence adapters and `search/fusion_stage.rs`; existing real-DB ordinary/frozen and lifecycle tests; require O1 real-DB evidence and valid/failing frozen paths, not just disabled receipt parity. |
| Full pool / graph | Losing CE candidates remain in phase populations; seed/final shared members reuse structured cache once. GraphFts final-only reserves exact prepared final pool; FusedTopK/Both reserve checked2*pool_n*W before first seed. Exercise both deferred-node-FTS and hydrated fusion branches. | Existing `ce_observations_share_query_cache_*`, `ce_windows_graph_reservation_*` prove helper semantics; require actual graph routing test asserting phase list, final-only GraphFts admission and zero scorer calls on graph envelope refusal. |
| Pair/input admission | Non-graph prepare/dedup entire selected pool before first call; invalid later candidate or insufficient total refuses with zero CE calls. Bounds W1..4/global1..160; checked arithmetic; no speculative cache credit. O1 failure makes no per-pair retry or partial winner; strict/device errors and malformed finite/cardinality failures remain truthful. | Existing `ce_windows_reserve_all_pairs_*`, failure and graph tests. Confirm typed InvalidArgument for request limits on every route, model-output compatible error separately; phase/window pair counts versus candidate population/API calls must remain distinct. |
| Original spans | Original UTF-8 byte slices, body hash, char boundaries, packed pair<=512 including actual specials; no truncation/padding in planner clone and default tokenizer unchanged. Query>4096bytes/body>64KiB refused before clone/encoding; then query>128/body>16384tokens. Head/interiors backward snap, terminal forward snap and exact tail bytes actually scored. Short packed-fit body uses cheap offset-free route. | `embedder/ce_windows/tests.rs`: literal spans, multi-subtoken terminal, pre-tokenizer factory byte bounds, added specials, declared bounds and Unicode property. Confirm composed/decomposed accents, controls, CJK/emoji and literal special-token boundaries; None word IDs cannot combine all added specials into one word. |
| Identity / ties | Cache uses full RecordKey under one immutable query/policy/snapshot. Same public ID/new cursor/body cannot reuse witness; node/edge/ownerless namespace collisions stay separate. Earliest start/end wins equal RAW logits, including logits whose sigmoid saturates; existing stable output ties remain. | `ce_observations_version_locators_*`, `ce_windows_same_logical_id_*`, literal tie test. Verify actual record_version plus body hash survive all bridges; locator is store/snapshot-local, never global provenance. |
| Public parity / codecs | Rust SDK ordinary/frozen/evidence options forward explicitly; windows imply observations. Python and TS models/defaults/null scores/ordered populations include record_version. Invalid types, booleans-as-integers, unknown fields and bounded limits are rejected; no ignored controls. Use property tests for options/receipt round trips and UTF-8 invariants. | `sdk/options.rs`, Python `_sdk_ce.py`/test_ce_observations, TS ce.ts/ce-observations tests, PyO3/NAPI search/read bridges. Current disabled parity tests are insufficient proof of successful window receipt mapping; confirm actual non-null winner and identity conversion. MCP may intentionally refuse with documented SDK guidance, but schema must recognize fields and real handler must call refusal before search; current MCP staged test alone does not prove handler wiring. |

Literal scoring/tokenizer doubles are valid unit seams; integration tests must use real databases. No database mocks, generated answerability gold, held-out tuning or exact-global/exhaustive-window assertions.

## Affected execution after feature completion

Use existing typed lint/typecheck scripts first. The narrow native tests below are model-free and can diagnose failures before the strict gate; do not substitute them for the full source-change gate:

```bash
cargo test -p fathomdb-embedder --features default-reranker --lib ce_windows
cargo test -p fathomdb-engine --lib rerank::tests
cargo test -p fathomdb-sdk --lib ce_options
cargo test -p fathomdb-mcp --lib ce_controls_tests
```

Then run the owned Python CE test plus existing frozen-binding/evidence regressions; build the candidate NAPI artifact via its canonical build path and run the TS CE/frozen/evidence tests with that artifact. Do not use `test:prebuilt` against an unverified stale binary. Confirm feature-off/default-reranker compile branches in normal and release profiles; default unavailable-model tests must remain no-network. Exact test commands/features will be checked against final source, not guessed from these preimplementation names.

Run `scripts/check-sdk-surface-parity.py`, `scripts/check-governed-surface-pin.sh`, `scripts/check-public-doc-truth.py` and the Markdown/interface/ADR checks through their established entrypoints. Verify the in-slice contract/error/default/4096-byte-envelope documentation, generated surfaces and intended MCP limitation. Finally run unchanged `./scripts/agent-verify.sh` on root's frozen candidate with checkout-owned setup and required ptrace capability; no exclusion, waived metadata check or full-green inference from the S10 exception.

Cached real-model scoring parity, performance/quality treatments and resource ceilings are separate evidence: execute only the already approved, separately frozen resource/pilot lock after root schedules them. This checklist does not authorize a model campaign or infer a quality/default promotion from mechanical GREEN.

## Pre-freeze source/log selection update

The exact actual-route tests and prospective post-freeze commands are now selected in `/tmp/fathomdb-037-s20-prefreeze-log-review.md`. Native writer logs support2 actual-route and7 tokenizer passes, plus helper/MCP/facade receipts; independent execution is still pending root's clean-source release. The current `s20-ts-green.log` contains TS2339 and must not be called green. No build/test/model/environment mutation was performed for this update.
