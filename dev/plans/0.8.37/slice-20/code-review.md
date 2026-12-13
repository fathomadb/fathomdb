# S20 independent final source review

**Verdict: APPROVE. No remaining P0, P1 or P2 findings.**

Read-only review of `/mnt/data/worktrees/fathomdb-0.8.37-s20` against
`b4fb9101a5354cb5f681de8750628b91f9976b27`, including new files and final
staged corrections. The complete 66-file staged patch SHA-256 was independently
recomputed as `781a868af45bdf6556d7feb5a290d1d16778424a78cefd34ce422a245c077cad`.
There were no unstaged changes or untracked files at final inspection. This
review approves that source diff; it does not replace the required integrated
verification gate or authorize release publication or empirical promotion.

## Reviewed behavior

- Default/false options delegate to the existing head scorer. Offset-bearing
  preparation remains opt-in. The shared ordinary-search wrapper preserves
  lifecycle, query/error accounting, slow detection and finalization.
- O8 retains actual finite logits, distinguishes measured zero from fallback,
  unavailable/disabled/out-of-pool outcomes, checks scorer cardinality, and
  summarizes the complete admitted population before result truncation.
  Candidate counts, new candidate/window pairs and scorer API calls have
  distinct denominators. Window raw summaries describe candidate maxima.
- The query-local cache uses full namespaced `RecordKey` under one reader
  snapshot/query/policy. The public version locator is explicitly local;
  winner offsets and SHA-256 refer to the exact original body. Receipt mapping
  preserves these identities, null scores and ordered populations in both SDKs.
- O1 prepares and checks the entire missing candidate population before its
  scorer call; packed-fit verification uses the original substring. Byte,
  token, window and whole-query pair bounds are explicit. Graph seed/final
  admission reserves checked conservative phase bounds without speculative
  future cache credit; final-only GraphFts uses the exact prepared pool.
  Ordinary O1 batch failure does not retry unreserved pairs or publish a partial
  winner. Equal raw logits select the earliest original span.
- Frozen and evidence routes retain authenticated eligibility and existing
  wrapper validation precedence. Scoring options add no eligibility authority.
  MCP recognizes and explicitly refuses unsupported requested controls before
  search. Both direct TypeScript lexical routes refuse CE controls, including
  the final projected-text fix, instead of dropping them.
- ADR, shared/language contracts, public docs, Rust facade and binding options
  describe the implemented bounded sampled capability without exact-global,
  exhaustive-window, quality-improvement or abstention guarantees. CPU shipping
  profiles remain unchanged; CE-enabled qualification artifacts are identified
  separately.

## Final corrections checked

The P2 packaging-document inconsistency raised during review is resolved in
both language contracts and public API qualification paragraphs. Ordinary CPU
packages do not falsely claim a compiled reranker.

The Python surface delta preserves all 452 previous registry rows and the
historical native-stub digest. Exactly 88 named additions describe the same
44 approved CE declarations under root and `types`: five dataclasses and their
fields, two aliases, two evidence-request controls and one result field. Exactly
seven root exports are added. Four existing ordinary/frozen method declarations
gain only the two CE keywords through guarded exact replacement. Native stub
normalization reverses exactly one receipt field and two kwargs on three routes.
No historical baseline/golden regeneration, unrelated allowance, new governed
verb or relaxed assertion was found.

The property harness rewrite retains its strategies and assertions while making
dependencies parseable; semantic-owner imports replace root indirection without
a boundary waiver. Reviewed fixture provenance, accessor and graph-route
corrections preserve the intended assertions. The Python `db_path: str`
annotation matches the actual fixture. Graph initializer cleanup preserves the
same values. The final `open.rs` removal of identity `From<T> for T` preserves
the exact `RerankerDevicePolicyError` payload and error variant.

## Evidence and remaining gates

Inspected source and focused receipts include native scorer/route/property,
tokenizer, facade/SDK, MCP handler, Python7/7 and TypeScript7/7 tests. The actual
SDK CE qualification receipts have zero skips; a separate native feature-off
test confirms unavailable status without inference. The cached long-body
provider probe is mechanical integration evidence only. It supplies no timing
or answer-quality conclusion. Qualification artifacts were built from an
explicitly recorded dirty source delta and are not clean-final artifact proof.

Final scoped lint/typecheck, Markdown/design, surface/boundary/generated-doc and
strict MkDocs receipts are recorded in the writer handoff. The reviewer ran no
models, builds, benchmarks or heavy tests and changed no tracked files.

`cargo check --workspace --all-targets --all-features` was attempted and failed:
the raw receipt contains the Apple-only `objc2` diagnostic and missing `nvcc`.
It is not an all-feature pass. The strict integrated `agent-verify.sh` gate has
not run yet and remains required after the parent's clean candidate integration.
No pilot quality/performance outcome, default promotion, owner R3 acceptance or
release-completion claim follows from this source approval.
