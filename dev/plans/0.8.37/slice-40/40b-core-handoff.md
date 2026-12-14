---
title: Slice 40B core handoff
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B core next-session handoff — OWNER WRAP-UP

## Stop boundary and exact state

Owner requested wrap-up and next-session handoff. STOP implementation, new tests,
builds, full gate and campaign. All owned commands have finished and been reaped.
No running job remains. Do not delete this unmerged worktree. Next session
continues40B only, then owner seq431 pause after both40A/40B implementation,
review, qualification, dev merges and cleanup. No Slice50/publication/unrelated
work. Root coordinates all state/ledger/Root integration and final gate.

- Worktree: /home/coreyt/.codex/worktrees/s40b/fathomdb
- Branch: llm/0.8.37-s40b
- Exact CLEAN private HEAD: f713e2abb907ea79cd6c4b26eee0ad32954958f2
- No dirty/staged/untracked files after normal-hook checkpoint.
- No Root integration or forcepush/tag/publication performed.
- This is WIP, NOT a complete40B/release/full-workspace-green claim.

Ancestry/checkpoints:

1. 949b8f80c0a276a57dbaf57daa274ab02b9a9b9f initial active vector/property/diverse CE WIP.
2. b77e5f9abcd768b6b9f0e4dd92ceb44f085c75b2 paused sidecars/resource checkpoint.
3. 2019a886772794caf3aa2999328c5bb54b961e1b merges EXACT qualified40A closure
   f29c2e8834c567fb48768c1e03b7656fac0bc83a; kept both A helper/B grouping
   interface append conflicts. A63 operations/105 spellings/pin468 preserved.
4. 888c0ca5b core canonical FTS/ownerless controls.
5. cfbbf35c6d3b75ba9582dfede13527249b7d440a merges EXACT reviewed continuation/
   byte-ledger policy d137dc67aec92b89a68b033e5a84d67148b47f64 BEFORE seam RED.
6. ecb4ce8845d77d2783f24a7e07b032e4ec70b35c stable public carrier/comparator.
   B2 currently bases on this checkpoint.
7. f713e2abb907ea79cd6c4b26eee0ad32954958f2 stronger evidence mint WIP, latest.

## Ownership / coordination

Core worker owns engine/core/RustSDK tests/interface deltas only. Native PyO3,
Python and napi/TS belong to separate B2 /root/s40b_bindings writer in
/home/coreyt/.codex/worktrees/s40b-bindings/fathomdb, base ecb4ce884. Root confirms
all B2 writers are now stopped. MCP IMPLEMENTATION IS NOT COMMISSIONED; it remains
future reserved work requiring Root commission despite approved design.
No shared checkout writers. Send new mint checkpoint via Root before B2 imports;
never mutate B2 checkout. Core has made no new native/Python/TS/MCP edits beyond
initial pre-949 mechanical None arguments. Root owns authoritative release JSON,
boards, ledger and ADR index; latest Root policy state was imported exactly.

## Implemented core / stable public shape

Four facade/SDK values remain the ONLY B type delta (55→59 facade types):
CollapseOptions, GroupingDiagnostics, GroupingSourceDiagnostics,
GroupingStageDiagnostics. No Engine/package/core/runtime/recovery operation or
signed spelling delta. Optional collapse on existing options/evidence seams;
SearchResult.grouping optional. Source completion is BOOL, vector observations
and Hamming considered/pruned null; trace.vector_hits is retained vector count.

GroupingDiagnostics has private serde-skipped Option<[u8;32]>, custom Debug and
public Eq that omit it, and exact documented Rust-only value API:

    #[doc(hidden)]
    pub fn same_grouped_sequence(&self, other: &Self) -> bool

Only Some/Some engine-minted witnesses match; None/None false. No digest/getter/
public setter/type export. Clone preserves hidden state; serde erases it. Public
material and authorization are separate obligations, not implied by comparator.

Core features:

- One fixed1024-slot thin arena/four256 source reservations, shared1024 interned
  key entries/1MiB capacity/4KiB key, zero stale heap; direct heap initialization
  avoids whole-descriptor-array stack temporary. No second fusion universe.
- Exact typed active CPV authority; at least one reachable filterable class;
  undeclared other classes missing singletons; active flags enforced before
  model/source. Node-only property/attribute selectors cannot borrow unreachable
  edge declaration. Old ungrouped history retained; no body key decoder/history
  corpus rewrite. Graph/search_expand collapse refused.
- Ordered lexical node/edge/property sources, pre-quota eligibility, merged one
  text arm/compact child ranks/unchanged RRF. Hamming/SQ8/f32 full/preselected
  vector path with alternatives; one last-chunk cache/adjacent rowid only.
- Source validates authorized losing FTS body/kind borrowed UTF-8/type before
  diversity; canonical FTS mismatch is Storage, never ownerless reinterpretation.
  Ownerless means no canonical node owner, including edge-cursor collision.
- Recency/importance/confidence on bounded population; distinct physical owners.
  Lexical edge preserves actual kind; vector-represented edge uses legacy
  edge_fact kind/TextEdge branch. Vector snippet membership has fixed100 bool
  sidecar rather than inferring from branch.
- One-shot diverse CE ≤160 admitted, O1≤4/≤160 actual pairs, no refill. Disabled
  depth0 bypasses admission even unused huge pool. Preserve unavailable order;
  blended head physical ties then raw tail. Shared borrowed S20 window scorer;
  raw logits, exact UTF8 winners/receipt positions. No body clone universe.
- Winning-body cache moves strings into results; same16MiB ledger covers result,
  source/evidence preflight and existing decoder/token metadata reservations.
  Real17MiB source behind a short derived claim now refuses before old source
  loader; strict entry/allocation-counter proof remains TODO below.
- Contributions/explanations/snippets/CE receipts align emitted physical rows.
  Existing ownerless+explain whole-request Storage refusal and evidence
  unavailable preserved; ordinary ownerless/snippets/O8 supported.

## Latest physical / evidence proof implementation

collapse/witness.rs streams final selected occurrence count/order/actual scope/
class/locator before arena removal. Private version1 encoding: domain, LE-u32
count, then LE-u32 ordinal and scope length, raw scope bytes, class byte, checked
positive LE-u64 canonical cursor or signed LE-i64 ownerless rowid. No key vector.
Empty successful physical sequence mints a sealed witness.

New files evidence/authority.rs and evidence/witness.rs:

- Shared authority authenticate→EvidenceNode and checkpoint wrappers keep exact
  old resolver pre/edge-subject/post call positions and error mapping.
- ranked.rs::authorize_stored_subject factors EXACT old intrinsic lifecycle →
  artifact filter → source access sequence; resolver calls it at the old point.
  Normal mint-required checks remain unchanged. Additional stronger proof borrows
  already loaded StoredEvidence and verified normal validation results.
- At mint entry take/clear physical-only witness. MintWitness reauthenticates
  original context on SAME reader connection, validates EvidenceNode plus edge
  EvidenceGraph pre/subject/post, checks plaintext generation existence, and
  streams complete stable Payload/artifact revision/positions/physical digest
  with current page-cursor/read-context key HMAC. Both key accessors use the same
  READ_CONTEXT_KEY; rotation preserves ordinary SDK auth refusal.
- HMAC includes all six commitments, class/cursor/effective time, contribution
  schema/ranks/f64 option tags+bits, graph variants/edge commitment and plaintext
  generation; excludes only fresh generation nonce/ciphertext. Runtime grouped
  graph/origin unexpected state refuses stronger proof rather than ignoring it.
- Only after all fresh token encodes and final checks install evidence-domain
  Some. Additional witness-only failures leave None, never physical-only fallback;
  normal SDK mint-required errors retain prior behavior. No resolver paging,
  original-ref decoding, extra source-body load, new public operation/type.
- Existing resolver auth/filter/source order is now shared, not broadened. Scope
  partition drift can withhold proof while legacy ordinary SDK mint succeeds;
  MCP must refuse initial/replay without proof (B2 work).

## Completed scoped receipts (no full gate)

Logs remain unmodified in /tmp. Key receipts:

- /tmp/fathomdb-s40b-ce-fused-tie-green.log: diverse pool preserves original fused
  vector-membership tie before physical-only blended-head sort.
- /tmp/fathomdb-s40b-facade-pin-green.log:59-type facade PASS.
- /tmp/fathomdb-s40b-fts-boundaries-green-2.log:8 grouped tests PASS, including
  canonical node/edge FTS conflicts, malformed losing ownerless BLOB, ordinary
  ownerless snippets/O8 + inherited explain/evidence refusals, edge-kind/
  confidence, CE/O1/evidence and recency.
- /tmp/fathomdb-s40b-physical-witness-red.log missing-method RED →
  /tmp/fathomdb-s40b-physical-witness-green-2.log PASS27 selected tests:3 new
  physical/serde/Debug/property controls plus24 existing physical-prefixed tests.
  Real ownerless rowid swap retained identical public results + Visibility yet
  comparison failed. Same physical row/body change comparison remained true,
  correctly requiring separate full-material commitment.
- /tmp/fathomdb-s40b-public-witness-signature.log: exact RustSDK method signature PASS.
- Surface parity and governed pin PASS at ecb:63 canonical/105 signed, pin468.
- /tmp/fathomdb-s40b-stable-mint-red.log: intended behavioral RED (proof withheld)
  → /tmp/fathomdb-s40b-stable-mint-green-1.log PASS. Real fresh nonces compare
  stable; changed recency contribution differs; original frozen key rotation
  retains existing auth refusal; restored key works.
- /tmp/fathomdb-s40b-mint-partition-red.log was SETUP FAILURE (missing provider),
  NOT intended behavioral RED. Parent approved ONLY new fixture Noop caller
  setup, equivalent canonical source/endpoints, no legacy fixture changes.
  Actual RED /tmp/fathomdb-s40b-mint-partition-red-2.log →
  /tmp/fathomdb-s40b-mint-partition-green-1.log PASS. Unrelated edge-kind write
  leaves ordinary SDK evidence success but clears stronger proof; original
  resolver correctly refuses old edge ref under EvidenceGraph.
- /tmp/fathomdb-s40b-evidence-unit-control.log PASS11: new complete stable-Payload
  field mutations/HMAC chunk-boundary equivalence + old token/graph/generation/
  source-hash-cache controls. Initial new unit generation literals were invalid;
  corrected only to valid pgen1:32hex fixture names before intended assertions.
- /tmp/fathomdb-s40b-engine-clippy-2.log: engine --lib clippy -D warnings PASS.
  First lint prescribed equivalent saturating_add instead of manual saturation.
- LAST bounded command /tmp/fathomdb-s40b-resolver-property-controls.log PASS4
  existing source-scope/access-bearing-attribute/artifact-property/graph/trace
  controls. Command exited0 and reaped before owner checkpoint.

Older receipts/journal: /tmp/fathomdb-s40b-core-pause-20261213.md lists original
seq430 RED/GREEN/vector4cells/projected/lexical/CE0/source controls. Do not call
latest selected passes a full new suite/default/off-path/lowcore qualification.

Approved NEW fixture corrections (no old oracle changes):

- Recency newest-first expectation contradicted fixed0.002 near-tie nudge. Root
  read/approved exact delta+unchanged membership/order checks. Original source/
  RED/rationale retained in /tmp/fathomdb-s40b-original-new-recency-oracle.rs,
  /tmp/fathomdb-s40b-recency-red.log,
  /tmp/fathomdb-s40b-new-recency-oracle-correction.md.
- Two new confidence edges originally shared(scope,from,to,kind), so high
  correctly superseded low. Root approved high endpoints b→a, lowa→b ONLY;
  every kind/confidence/score/order assertion unchanged. source_id is NOT in
  the upsert predicate. Original source/RED/rationale in
  /tmp/fathomdb-s40b-original-new-edge-fixture.rs,
  /tmp/fathomdb-s40b-fts-boundaries-red.log,
  /tmp/fathomdb-s40b-new-edge-fixture-correction.md.

## Remaining technical work / do not overclaim

1. B2 binding/native phase ledgers remain unfinished. MCP IMPLEMENTATION IS NOT
   COMMISSIONED: future frozen fixed100 continuation replay,
   original-ref authority preservation, full material hash, real frame counting,
   actual getter/DOM/codec/stdout overlap and global session Arc/drop accounting
   are unfinished and independent. Latest core f713 must be imported VIA ROOT.
   Engine proof alone does not complete MCP paging or16MiB bridge guarantee.
2. trace.dropped_edge_hits currently0 is UNQUALIFIED. Root independent review
   /tmp/fathomdb-s40b-dropped-edge-contract-review.md recommends known grouped_v1
   POST-ADMISSION drops0, explicitly distinct from old counterfactual census.
   Future work: ADR/Rust/Py/TS/MCP docs/context + realDB legacy1/grouped0,
   no-census-entry and error-propagation witnesses. Preserve old slice135 decode/
   15e count1 tests. No aux scan/null-type change/new budget. DO NOT fix during
   wrap-up; Root recorded this technical direction, not runtime green.
3. Quantified core64KiB scratch proof still unfinished. Direct heap arena init
   and bounded ordering arrays solved the obvious whole-array temporary, but
   predicted eight-copy SQL/parameter upper bound and actual CE planner/score/
   hash/string capacities need adversarial accounting/witnesses. No instrumented
   allocator-bound claim yet. SQLite/model/chunk memory excluded transparently.
4. Grouped packed profile preflight checks dimensions/mean length/model_blob
   before PackedVectorStore::load_meta, but not quant_mode text length/supported
   tag before load_meta copies it. Guard borrowed/tag/length BEFORE copy and add
   genuine pre-copy loader-entry witness (avoid changing required Storage
   semantics for corrupt metadata). No new public hook/helper/budget.
5. Source17MiB refusal test passed, but exact before-copy entry counters and
   source-cache/metadata/dependency/token/output coexistence still need proof.
   Conservative body/property/metadata multipliers are not universal bridge or
   allocator proof. Scope/auth eligibility must precede observable key errors.
6. Exact source100000 boundary/no-lookahead completion, overflow/cancellation,
   inaccessible malformed keys/rows, no-default CPP lookups and all route matrix
   controls need final scoped coverage. Preserve class/typed/missing semantics.
7. Stronger mint generation deletion/unavailability, source/link/hash/locator/
   lifecycle/dependency/filter drift, phased pre/post race/error ordering and
   no-extra-body-lookup witnesses need broader qualification. Existing happy
   remint/key/score + real EdgeGraph drift pass is not every obligation.
8. All newly composed grouped SDK/vector4cells/projected/source/sidecars/default
   off-path/ordinary resolver suites need final affected reruns after source
   changes. Last geometry/projected receipts predate final authority/physical
   proof changes. Stable raw scorer refactor needs legacy CE controls and
   commissioned actual2core/disabled-path qualification. Do not spend reserved
   full/CE time twice or call earlier selected green full green.
9. Independent read-only adversarial CODE review and Root-commissioned one clean
   full gate still required before40B completion/Root merge/cleanup. No full gate
   or optional campaign has been run by this core actor. ADR/surface policy
   designs were independently approved, not source implementation as a whole.
10. Generic test trap worth durable memory: proptest prop_assert! auto-generated
    diagnostic stringifies expressions containing struct literal braces and can
    fail Rust formatting; give an explicit safe message (or bind expression).
    Only new test diagnostic syntax was corrected, not test expectations.

## Budgets, tools, artifacts

Approved B TOTAL (all actors)64 engineering hours +4 host verification hours,
$0. Actor-specific conservative cumulative core estimate:4h15 engineering,
35min host verification CHARGED. Recovered successful build+test durations399.17s
across70 /tmp/fathomdb-s40b*.log files; failed compile/hooks/setup overhead is not
fully duration-stamped, so35min is conservative accounting, not measured total.
Root confirms current B aggregate conservative verification charge42min:
core35min +bindings5min +pause/controller2min, before final Root scoped wrap checks.
No other full/campaign ran. Root owns the final aggregate. Preserve75min reserved
(45min final full +30min CE/actual-lowcore). Optional45min CPU/$0/<=500 timed/
10GiB campaign NEVER started; requires committed prospective manifest and Root
commission. No GPU, native ORT, new identity/profile, network/model download,
source release publish, actual answer-quality/global-exact claim.

Compiled Rust cache/artifacts: /mnt/data/worktrees/s40b-target. No production
native/wheel/npm artifact receipt produced by core actor. Existing own .venv/
Node setup has not been borrowed from another checkout; B2 owns its separate
native environment work. Temporary real DB fixtures cleaned by normal test
lifetimes; source worktree retained. All raw logs and /tmp correction/review
receipts remain local for Root to preserve canonically in the release handoff.

Commands/settings after next explicit resume:

    FATHOMDB_EMBED_DEVICE=cpu FATHOMDB_RERANK_DEVICE=cpu
    CARGO_TARGET_DIR=/mnt/data/worktrees/s40b-target
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=4

Writes in this isolated checkout require authorized exec require_escalated
because sandbox writable roots exclude it. No user reconfirmation needed for
already authorized workspace edits. Keep all writers isolated. No new full gate,
campaign or Root integration absent commission. No Git destructive cleanup or
unmerged-worktree deletion. User stop AFTER40 remains authoritative.
