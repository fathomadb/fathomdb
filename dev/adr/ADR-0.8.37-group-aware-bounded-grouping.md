---
title: ADR-0.8.37-group-aware-bounded-grouping
date: 2026-12-13
target_release: 0.8.37
desc: Deterministic bounded group-aware collectors, typed snapshot identity, truthful bounded diagnostics and shared ownership.
status: accepted
---

# ADR107 — group-aware bounded policy grouped_v1

Owner seq-429 approved the original policy lock at `483b64c89`, before initial
40B RED/runtime work. **Owner seq-430 amends that lock** with the three targeted
changes below. Coding paused at clean private WIP `e65b81471`; the amendment
passed independent scoped review before further40B RED/runtime work.40A
continues independently with its existing scope, fixes and verification.
Original [policy review](../plans/0.8.37/slice-40/40b-policy-review.md) remains
historical evidence, not authority to restore the superseded wider scope.

## 1. Public scope and identities

`collapse = None` MUST bypass all new grouping machinery and preserve existing encodings/defaults/results. Supported grouped operations are ordinary hybrid, direct lexical node/edge bodies, projected-property lexical, and their applicable frozen/evidence forms. GraphArm and search_expand with collapse MUST refuse InvalidArgument at admission; no ignored option. MCP supports its existing lexical/hybrid no-CE routes; existing CE refusal remains. The implementation surface matrix MUST enumerate each public operation and intentional refusal.

A group is `(scope UTF-8 bytes, physical class, scalar tag, scalar payload)`. Class tags are canonical_node=0, canonical_edge=1, ownerless_node_fts=2. `kind` is NOT included. Scalar tags String/Int/Float/Bool remain disjoint. String equality is byte equality without normalization; Int is exact signed i64; Float is finite IEEE754 identity with -0 canonicalized to +0; Bool is one bit. Do not reuse cross-type numeric filter equality. Missing groups append the full physical RecordKey instead of a scalar. Ownerless hits have missing keys, never inferred body-property keys.

The deterministic full-record tie key is `(scope bytes ascending, physical class tag ascending, physical locator ascending)`: unsigned cursor order for canonical node/edge, signed SQLite rowid order for ownerless FTS. Public logical ID, source ID, body hash, kind, branch and text equality are not physical identity. They MUST NOT merge candidates.

Each requested route requires a filterable collapse declaration on AT LEAST ONE canonical entity class reachable by that route. If no reachable class declares the key filterable, refuse InvalidFilter. For hits from a reachable class without a filterable declaration (including a declaration lacking the Filterable role), use missing singletons keyed by full physical identity; never require a dummy edge declaration or infer grouping from undeclared inline/body values. A declared key whose authoritative tagged value is absent is also missing. Validate on the SAME reader snapshot before grouped query embedding/scans/model work. Writer-only validation is insufficient. Scope/lifecycle/dependency/temporal eligibility precedes value extraction, quota decisions and visible errors.

## 2. Active-only typed key authority

Collapse is supported only when `include_superseded == false && include_inactive == false`. Refuse a grouped request that relaxes either flag with InvalidArgument at admission, before retrieval/model work, across ordinary/frozen/evidence/projected/MCP routes. Collapse absent preserves all existing historical/inactive behavior. This lifecycle restriction is not a byte-for-byte comparison with ReadView::default(): valid_as_of is world-time validity, not transaction history, and active frozen contexts remain supported. Existing validity-window, scope, dependency and temporal eligibility still apply.

Use canonical_property_values as the SINGLE authoritative tagged source for eligible active canonical rows, keyed by full physical class+cursor+attribute and the same reader snapshot. Read value_type plus text_val/num_val/bool_val; preserve exact signed i64, Float versus Int despite NUMERIC affinity, finite Float bits with signed-zero normalization, Bool and exact UTF-8 String. Absence in the applicable active authority means missing. Hits whose class lacks a filterable declaration become missing singletons without value lookup. Projected-property hits use their canonical owner class/cursor; ownerless hits remain missing singletons.

No custom body/properties JSON streaming decoder, lexical preflight, nested duplicate-key replay, historical typed extraction or historical projected-corpus rewrite is part of40B. Source declarations may have nested source paths, but their active values are already materialized in CPV; grouping does not reparse bodies or rebuild projections. Packed attrs are not an alternate authority: encode_vector_property_attr conflates Int, Float and missing. No new encoding, schema change, projection mutation or data rebuild is authorized.

Canonical group keys remain tagged, length-prefixed and collision-free. Measure encoded key length before allocation (including namespace), enforce4096bytes/key and shared1MiB key capacity. Borrow CPV text/typed SQL values, check length before copying, and load only the requested declaration via bounded prepared lookup; do not clone the full registry or whole body/property map for grouping.

Hand checks before resumed RED: node-only filterable doc_id on ordinary hybrid is sufficient; edge hits without an edge declaration are separate missing singletons even if their bodies/properties contain doc_id. No reachable filterable declaration => InvalidFilter before model work. Int9007199254740993 remains exact; Float1.0 differs from Int1; signed zero normalizes. Either lifecycle relaxation => InvalidArgument before source work; ungrouped historical requests remain unchanged.

## 3. Prescribed source streams and charged work

Sources are processed in fixed order vector, node_fts, edge_fts, property_fts when applicable. Property FTS is currently a SEPARATE search_projected_text operation, not a fourth hybrid RRF arm; inactive source reservations consume no work. Ordinary hybrid normally activates only the first three.

Vector full scan: add explicit ORDER BY chunk_id ascending and visit slots ascending within each selected chunk. Charge each physical slot before per-slot eligibility/Hamming/key extraction, including tombstoned/ineligible slots visited inside scope-selected chunks. Stop before visiting slot100001. Chunk SQL predicates remain existing eligibility-safe pruning; the counter does not imply all corpus slots were visible or examined. Relational-preselection vector route: stream eligible physical locators in vector rowid ascending order, resolve one packed slot at a time, charge the same vector budget once per slot. Do not first collect all rowids. No fallback/retry may reset the counter or silently restart with a different source stream.

Node/edge/property lexical: SQL applies scope/view/filter/dependency eligibility before delivery; order by actual BM25 ASC, then full-record tie key. Preserve the existing active rank corpus/statistics. No pre-group LIMIT on hit rows. Charge each delivered eligible physical source row BEFORE grouping; stop before row100001 for that source. A source cursor delivers each physical source row once. If one record can have multiple matching property rows, charge each row and retain only its best resident candidate; loser repeats remain charged offers. No unbounded seen-record set or cross-child RRF credit.

Grouped projected-property search uses the existing ACTIVE property index and its current scoring corpus. The admission guard prevents entry into the historical projected-text branch. Leave the existing ungrouped historical private corpus, its JSON extraction and data structures unchanged. No new private-SQLite membership/deduplication corpus or custom JSON parser is needed for40B.

Caps are100000 vector slots +100000 delivered eligible rows each for node/edge/property FTS =400000 observations across the union. They do NOT bound SQLite's internal physical scans/sorts, VM instructions or wall-clock CPU. Reordering/chunk compaction may change which vector prefix is examined at the cap. This is a deterministic bounded-stream policy, not layout invariance or global completeness. SQLite errors do not trigger an uncharged permissive fallback.

Do not fetch one extra candidate to learn whether a cap-sized prefix is EOF. If cap reached without EOF already known, set source domain_complete=false, stop_reason=observation_budget; if cursor EOF arrives before the cap, domain_complete=true, stop_reason=domain_end. This deliberately conservative distinction avoids uncharged probe work. Exact raw/eligible/ineligible vector counts and keys remain internal; the owner explicitly requires public truthful traversal completion and stop class as specified in§8. Do not label that completion/status private.

## 4. Exact online collector transition

For every collector let C be its capacity and m=max(2,max_per_group), with max_per_group1..100. Each resident candidate carries one physical identity, interned canonical group-key reference, current finite stage metric and fixed tie key. A record appearing again within a source replaces its own resident value only if its stage comparator improves; identical repeats do not create a second child. Counters still charge the source offer. Group state exists only while at least one resident descriptor references it.

For one eligible offered candidate x:

1. Extract/validate its key within the4096-byte/key and64KiB scratch envelope. A transient offer is scratch, not an extra persistent candidate descriptor. Existing resident same-record identity MUST resolve to the same group in this snapshot, else refuse an inconsistent source.
2. Let U be resident candidates plus x, deduplicated by full physical record identity. Within each group sort by the stage comparator and assign child layers1,2,... . Discard layers>m.
3. Sort these bounded offers conceptually by `(child layer ASC, stage comparator, full-record tie)` and keep the first C. Implement in place/indexed state; the mathematical rule does not authorize cloning descriptors/bodies/maps. Within each group retained children are a stage-score prefix. Every group gets its first-child layer before any group's second child; alternatives are not guaranteed.
4. Destroy evicted descriptors and their key references BEFORE persistent admission of x. If the last resident reference vanishes globally, delete the group/key entry. Reappearance later is treated as a fresh group, with no remembered best child/count. There is no ever-seen group map, tombstone map or lazy-heap history.
5. Before committing x, enforce live descriptor, key-entry and owned-key-byte budgets using the hypothetical survivor set. If x loses, no persistent key-cache entry is required. If x would survive but its canonical key cannot fit after scheduled evictions, refuse content-free InvalidArgument; do not substitute a different eviction strategy based on byte size. A too-long eligible key refuses even if its candidate would later lose. Existing resident body/identity conflicts propagate existing errors.

Indexed/eager replacement has0 stale heap entries. This defines exact admission, replacement and eviction, without promising permutation invariance. Prescribed stream prefixes and multiple metric stages are observable policy inputs. A fixed-metric collector may have stronger algebraic properties; do not invent an order-dependence counterexample solely from reappearance.

Admission layering controls membership only. Whenever a stage exports/ranks survivors it MUST order by its ordinary stage score comparator, not layer order.

## 5. Metrics and all lossy cuts

Hamming: distance ASC, full physical tie ASC. Existing BitCandidate compares distance then vector rowid; grouped tie adds the authenticated physical class/scope identity where needed.
SQ8: exact existing l2_distance_sq8_blob metric ASC, full physical tie ASC.
f32: existing uncentered exact f32 L2 distance ASC, full physical tie ASC. No cosine substitution or cross-stage score comparison.
Lexical: actual BM25 ASC, full physical tie ASC. Public lexical score remains -BM25.
Fused: unchanged RRF score DESC; preserve existing vector-input membership preference on equal score, then full-record tie ASC for the grouped path. Optional existing recency/importance/confidence reweight formulas remain unchanged and are evaluated on the declared bounded population; grouped ties use the same physical tie. Do not alter ungrouped stable ordering.
CE head: existing normalized sigmoid CE / minmax RRF blend DESC, then full-record tie ASC. Tail: pre-CE fused/reweighted order unchanged.

Each active SOURCE owns at most256 resident descriptors. Vector runs the layer collector at Hamming capacity256, then rescores survivors in place under SQ8 if enabled and f32, reapplying m and capacity256 at each phase. All stage capacities are independent of requested output limit. The grouped path MUST bypass the legacy final_limit-derived SQ8 cut, vector hydration max(limit,10), and any other smaller truncation; if such a cut is retained its exact capacity must be separately locked and it must use the same layer rule before loss. This lock proposes capacity256 at every vector cut, so SQ8/f32 may reorder all surviving Hamming candidates but cannot recover rejected ones.

Node and edge source collectors each retain256. Merge their survivors into ONE text-arm collector of capacity256 by BM25 comparator and the same layer rule, consuming/moving existing descriptors. They are not independently weighted RRF arms. Projected-property FTS uses its own256 collector only for its separate operation, then direct lexical output.

Export vector and merged text survivors in ordinary metric order, assign compact ranks1..n ONCE after group-aware arm selection, then use unchanged RRF constants k=30, vector weight1, text weight3. One physical record can receive one contribution from each actual arm, at that arm's surviving rank. Different children never share rank credits. Canonical ownerless/node/edge collisions do not fuse. Existing conflicting-body refusal applies.

Fusion transfers descriptor ownership and deduplicates the shared arena in place; it MUST NOT allocate an additional1024 candidate/body pool. Reapply the per-group m rule and diversity layering against capacity1024 (the global arena envelope); the number is an upper bound, not an instruction to refill. With only vector+merged-text sources there are at most512 offers before deduplication. All stage indices/order arrays/small accumulator state fit within64KiB scratch; persistent per-record RRF contribution slots live in the same arena descriptors. Output/hydration staging does not create another retained descriptor universe.

## 6. Shared ownership, bytes and text admission

The request owns a single1024-slot descriptor arena with four256 source reservations. A source's sequential Hamming/SQ8/f32/hydration phases transfer its existing reservation. Text merge/fusion transfer ownership and release losing/duplicate slots; they do not reset source budgets or allocate a second arena. Cross-arm duplicates may temporarily occupy separate source slots, charged twice until fusion merges them, with a shared interned group-key allocation.

At most1024 live group/key cache entries and1MiB owned canonical key bytes globally, including lookup caches and encoded scope/type namespaces. No negative cache/visited map outside this accounting. An interned group key shared by multiple records/sources is charged once; reference-count/entry metadata remains bounded by live descriptor/entry counts. Cache an authoritative absence only with its resident missing singleton; never an unbounded absent-record table.

At most64KiB NEW grouped transient key/descriptor scratch in aggregate, including incoming offer, index arrays, bounded decode buffers, bridge/serializer staging introduced by grouping, and source lookup batches. No256-row batch is automatically allowed: its actual byte size must fit. Existing chunk/model/SQLite allocations are measured separately and excluded transparently, not claimed bounded by collector caps.

Retained/hydrated text plus staged result/presentation copies share16MiB per request. Reserve byte lengths BEFORE copying/reading text into new owned buffers; borrowed SQLite field access still needs validity/length checks. Moving ownership does not add bytes; cloning a body, source string, properties JSON or bridge staging does. Do not hydrate all matched bodies to compute keys. Physical record identity plus bounded authoritative scalar lookup suffices for losers. If required survivors/output cannot fit the text envelope, content-free InvalidArgument, no silent output shrink/partial UTF8 body. CE window input's64KiB/body and token/query bounds remain separately authoritative and may refuse a body that fits the overall16MiB text cap.

## 7. One-shot CE and final rows

When rerank_depth=0, BYPASS CE admission, permutation and reservation entirely: an unused large pool_n does not trigger a160-candidate refusal. Preserve existing invalid-window-with-zero-depth refusal. Final quotas consume the ordinary fused/reweighted order. No new CE work is introduced by grouping alone.

Start from the finalized bounded fused/reweighted population. Apply the layer selection rule to select the resolved requested pool_n population from it, up to160 admitted candidates. This membership selection uses m, fused comparator and full-record ties; it is not a prefix truncation of a duplicate-heavy list. If the effective requested admission exceeds160, refuse InvalidArgument before CE; do not silently lower pool_n. Keep the admitted head in pre-CE fused order before invoking existing CE machinery; preserve every non-admitted tail record in its original fused order. Moving a nonprefix pool forward MUST NOT recompute RRF ranks/scores.

Reserve and freeze the whole actual one-phase population and all distinct sampled window plans before any inference, composing existing Slice20 max4 windows/candidate, max160 unique pairs, body/query/token limits and overflow errors. No hypothetical cache-hit credit, no postscore refill, no cap reduction based on observed scores. Graph+collapse refusal means there is no grouped seed phase. Head-only grouping also limits admission to160 candidates. Existing scorer/model fallback receipts remain truthful; counters are candidates versus attempted pairs, not assumed model-forward counts.

If CE is disabled or wholly unavailable without blending, restore original fused population order rather than accidentally treating the admission permutation as a scored head. If the existing fallback actually blends neutral scores, retain that scored head and truthful failure statuses, consistent with Slice20. Sort a blended head by blend DESC + physical tie; append the unreranked original-order tail. Never globally numerically compare these two scales.

Walk that final order and emit at most max_per_group per group until the existing row limit1..100 is reached. This final quota is not a new ranking phase. No refill or new model work follows quota shortfall. Missing singletons never conflict. Remap snippets, evidence refs, CE observations, explanations and result_index to the emitted physical positions; every companion remains bound to the same physical owner/version. Grouping results do not certify exact best children or K groups.

## 8. Exact public additive delta and redacted diagnostics

Add FOUR governed facade/SDK values: CollapseOptions, GroupingDiagnostics, GroupingSourceDiagnostics and GroupingStageDiagnostics. Curated facade value pin55->59; no new governed operation/core/runtime/recovery verb is added by40B.40A's separately approved package operations account for any live61->63/signed101->105 change; do not count them twice. Register matching Python dataclasses/TS interfaces and exact native/additive-stub normalization. All four Rust structs are non_exhaustive; output-only structs use documented closed serialized field names. Source/stage/reason fields are engine-emitted documented closed strings, not additional exported enum types.

CollapseOptions has collapse_by:String and max_per_group:u32, constructor new(collapse_by) default1 plus checked builder. Add optional collapse to SearchOptions, TextSearchOptions, ProjectedTextSearchOptions, FrozenSearchOptions, SearchExpandOptions (refusal only), applicable evidence requests and matching existing engine/SDK seams. Existing operation names stay unchanged; add no ad-hoc Engine, namespace or package helper that evades the registry. The passive Rust value comparator below is explicitly documented and observed as no additional governed operation. Frozen eligibility schemas/tokens stay unchanged. Python snake_case; TS camelCase; MCP snake_case. Unknown fields/mode, empty/invalid names, bool/fractional/unsafe quotas and values outside1..100 refuse. No Exact enum, policy selector, public budget knobs or plaintext digest as authority. Absence preserves old serialization/pins/behavior.

The existing GroupingDiagnostics also carries one PRIVATE engine-minted optional32-byte sequence witness, serde-skipped and omitted from Debug and ordinary public diagnostic equality. Decoding leaves None. A documented doc-hidden Rust VALUE method, same_grouped_sequence(&self,other)->bool, compares only two minted Some witnesses; None never proves identity. It exposes no digest, key, setter or authority. This is an intentional Rust-only value-method contract, not a new Engine verb or operation/type/spelling count. Python/TS/native/MCP output contains neither witness nor comparison/presence fields. Exact construction, lifetimes and RED obligations are locked in [the continuation refinement](../plans/0.8.37/slice-40/40b-continuation-lock.md).

SearchResult gains optional grouping only when active. GroupingDiagnostics fields: schema_version:u32=1, policy_id:String="grouped_v1", max_per_group:u32, sources:Vec<GroupingSourceDiagnostics>, stages:Vec<GroupingStageDiagnostics>, returned_rows:u32, returned_groups:u32, selection_pruned:Option<bool>, source_domains_complete:bool. Optional count/pruning values serialize explicit null when withheld; completion fields are booleans. There is no generic global exact/complete/total_groups field.

GroupingSourceDiagnostics fields: source:String, eligible_observations:Option<u64>, retained_candidates:u32, resident_groups:u32, domain_complete:bool, stop_reason:String. ALL sources, including VECTOR, report truthful domain_complete and stop_reason="domain_end" or "observation_budget". domain_complete=true means EOF was observed; false means the observation cap halted traversal without proof of EOF, including exact-cap boundaries where no extra lookahead is charged. It does not assert that more eligible matches exist. VECTOR eligible_observations remains null; lexical counters describe only authorized delivered rows. Retained/resident counts describe admitted eligible survivors, not the physical scan.

GroupingStageDiagnostics fields: stage:String, considered:Option<u64>, retained:u32, resident_groups:u32, pruned:Option<u64>. Fixed executed-stage names remain vector_hamming/vector_sq8/vector_f32/node_fts/edge_fts/property_fts/text_merge/fusion/ce_admission/output. vector_hamming considered/pruned stay null; later vector populations count only already admitted eligible candidates. When VECTOR is active selection_pruned may remain null to withhold a reconstructible eligible/pruning total. Explain/trace/MCP serializers must not reintroduce raw or eligible scan counts via legacy aliases.

`QueryTrace.dropped_edge_hits` preserves its existing `u32` carrier across all surfaces and is explicitly route-qualified by `SearchResult.grouping` (just as `trace.vector_hits` is route-qualified): without `collapse` (`grouping == None`), it preserves the exact legacy counterfactual census of matching edge-FTS rows rejected only by node-scoped attribute/property predicates, including existing saturation and row-decode error propagation; with successful `grouping.policy_id == "grouped_v1"`, it is defined strictly as edge-FTS candidates delivered to the grouped collector and then rejected by a node-scoped attribute predicate. Because `grouped_v1` enforces edge eligibility in SQL before delivery and has no post-admission attribute-rejection stage, its exact known-post-admission-work count is `0`, and grouped execution MUST NOT enter the legacy unbounded counterfactual census query. This grouped `0` is neither the legacy counterfactual census nor an unknown encoded as zero, is not a count or estimate of SQL-filtered edges, does not imply that no matching or excluded edges exist, and excludes group/quota/cap pruning; grouped row/query decode errors still propagate rather than collapsing to `0`.

Aggregate source_domains_complete is the BOOL conjunction of domain_complete over active sources, including VECTOR. It MUST NOT be forced null just because VECTOR participates. This is traversal completeness only: candidate pruning, approximate Hamming/SQ8 choices, CE pool bounds and group quota shortfalls remain separate and can occur even when every source domain is exhausted. The owner chooses to disclose stop class/completion; do not claim blanket non-inference of all traversal facts. Withholding eligible observations/Hamming totals prevents direct raw-slot subtraction from exposed count pairs; it is not a stronger privacy guarantee about every observable result.

Counters use checked bounded integers. Lexical/stage considered means offered transitions; pruned includes losing offers/evictions, never distinct-ever records/groups. Omitted stages did not run. Internal receipts retain exact source EOF/budget stops, physical/eligible visits, peak descriptor/key/scratch/text ownership and actual CE attempted pairs. Withheld count/pruning values are null, not invented zero/false; traversal completion/status remain truthful and public. No successful result follows a hard resource/input refusal.

MCP CanonicalSearch stores collapse and rejects replacements on continuation. New request fields are SEMANTIC in the EARP catalog, grouping output is diagnostic only; do not widen the separate closed EARP config surface. All SDK parity/pin/docs/interface deltas land in-slice.

## 9. MCP bounded full-list pagination

For initial grouped MCP search, compute one full bounded ranked list with row limit100 BEFORE applying page budget/size. Apply engine group quotas globally once, then retain up to100 exact physical ranked identities and necessary presentation/evidence tags under1MiB per continuation entry. Subsequent pages reuse this fixed list/order and never rerun a changed limit-dependent ranking that resets quotas. Fetch/revalidate exact physical records under existing scope, epoch and frozen constraints before rendering. An unavailable/erased/stale required identity refuses the continuation under existing stale/not-found behavior; never substitute a newer logical record or return cached erased text. Render costs and needed tags count toward the entry byte allowance.

Revalidation uses the SAME actual fixed100 SDK route and original frozen authority. Require complete pre/post VisibilityStateV1 equality, the engine-owned ordered full-physical-key witness, and a full stable public-material commitment before rendering fresh records by original position. Bind request/store/scope/epoch/view/ranking and every emitted positional score/snippet/explanation/evidence tag; exclude only specified ephemeral correlation/timing and page presentation. Do not infer physical identity from public IDs/body/branch or accept guessed joins. Managed visibility alone does not cover raw ownerless FTS rowid replacement.

For evidence routes, enrich the private witness at existing SAME-reader mint validation with a keyed commitment to ALL nonce-independent authenticated Payload fields, plaintext generation/current key, physical witness, route/count/order and positions. Retain immutable ORIGINAL server-minted refs; discard freshly randomized tokens after stable comparison. Never compare fresh nonce bytes or call the unbounded full-body resolver to validate paging. Reuse private phased stored-subject validators with exact resolver filter/EvidenceNode and applicable edge EvidenceGraph checkpoints. Additional witness-only proof failure leaves the evidence witness None (never physical-only fallback), preserving ordinary SDK mint/authorization/error behavior; MCP refuses initial admission or stales replay without proof and does not globally invalidate a valid frozen context. Shared validation/error order, key/generation, mutation and pre-copy source-budget equivalence require actual RED witnesses. The [locked refinement](../plans/0.8.37/slice-40/40b-continuation-lock.md) specifies these obligations; it introduces no new authorization, WAL snapshot or graph/CE route.

Controlled binding/MCP output uses ONE shared16MiB phase ledger for retained owners plus planned copies and scratch. Preflight before native clones, host mapping, serde DOM/text and controlled wire contribution; no independent16MiB per layer or after-copy size check. Count actual escaped CallToolResult and borrowed request-ID encoding for owned stdio, including outer framing and bounded codec/stdout copy allowances. Existing generic input/ID-echo error behavior and foreign transport allocations are not a process/RSS or universal response-size guarantee. Follow [the binding byte ledger](../plans/0.8.37/slice-40/40b-binding-byte-ledger.md); actual capacities and all supported routes must be proved before claiming this envelope.

Additional grouped state is <=16MiB across the entire session, across stores/scope buckets. Evict least-recently-used grouped continuation state before admission until both aggregate bytes and the existing256 handles PER(store,scope) bucket fit. Existing session.rs::Lru is count-bounded per bucket; add session-wide grouped-byte accounting, not a claimed existing global256 ceiling. A single oversized entry refuses cleanly. Drop frees bytes atomically. Store only one shared bounded ranked-list allocation when continuation handles share it, or count actual duplicate owned bytes; a refcount is not permission for hidden retained data. Requests fail stale if the entry was evicted. Preserve continuation_exact=false where current MCP truthfulness requires it; fixed paging order does not prove snapshot continuity across writes.

## 10. Hand-derived review examples and implementation risks

Example A — anti-skew, lower metric better: C=3,m=2, stream A1:1,A2:2,A3:3,B1:8,C1:9. After A prefix retain A1,A2 (m limit). B offers layers A1/B1 first,A2 second: retain A1,A2,B1. C arrival retains A1,B1,C1 (all layer1), evicts A2. Export stage-score order A1,B1,C1. B/C survive though all three A children outrank them. This is membership policy, not a claim B outranks A2 by metric.

Example B — ties and alternatives: C=3,m=2, A1:1,A2:4,B1:1,B2:2. Tie keys A1<B1. After all offers first layer A1,B1; the remaining slot chooses B2:2 over A2:4. Export A1,B1,B2 (metric/tie order). Output max_per_group1 returns A1,B1; B2 is still a legitimate pre-CE alternative.

Example C — forgotten group: C=2,m=2, A1:1,B1:9,C1:8,B2:0. After C1 retain A1,C1 and delete B's state. B2 reappears with a fresh resident group and evicts C1; retain B2,A1. Do not claim B2 carries remembered B1 count/history. No invented distinct-ever group count exists.

Example D — prefix dependence: vector observation budget2, streams A1:1,A2:2,B1:3 versus A1:1,B1:3,A2:2. First stream examines only A1,A2; second examines A1,B1. Survivors differ and both internal and public traversal receipts say domain_complete=false with observation_budget stop. Source order/layout at observation cutoff matters; no global completeness or permutation guarantee.

Example E — stage reversal: Hamming retains A1,A2,B1 under capacity3,m2. f32 distances A1:10,A2:1,B1:2 export A2,B1,A1; CE may later favor A1. Alternative admission preserved that possibility, but no rejected A3 can be recovered. Outputquota1 still emits only one A child.

Example F — RRF child identity: compact vector survivors [A1,B1], text survivors [A2,B1]. A1 gets1/31, A2 gets3/31, B1 gets1/32+3/32=0.125. Do NOT assign A1 both A1 and A2 contributions. Fused B1>A2>A1; grouping quota1 selects B1,A2 (unless later CE legitimately changes it).

Example G — diverse CE membership: fused [A1,A2,A3,B1,C1], pool_n3,m2. Admit A1,B1,C1, preserve their original fused scores; tail A2,A3 remains original order. Three4-window candidates reserve12 actual pairs if each offers4 windows; max_total_pairs<12 refuses before any inference. An unavailable model restores fused order; a successfully blended head sorts only admitted candidates then appends tail.

Example H — MCP: fixed engine list [A1,B1,C1], groupquota1. Page byte budgets yield first[A1], next[B1,C1] or first[A1,B1], next[C1]; concatenations equal the same list. A later write/erasure can cause stale refusal; it cannot authorize recomputing replacements or claiming exact cross-write continuation.

## 11. Concrete lifetime ledger and resolved risk dispositions

The arena is one allocation of1024 FIXED-SIZE descriptors (no owned bodies/keys/Vecs inside a descriptor), at most256bytes/slot. Score/contribution/identity/group-reference fields live there. The intern table has at most1024 fixed headers plus1MiB charged KEY CAPACITY bytes; keys are shared, not cloned across arms. Row bodies, IDs/source strings, optional properties and output/JSON staging use separate move-only handles into the16MiB owned-text ledger. Source reserve256, text merge and fusion transfer those slots; no second candidate universe. Dense vector rescoring stores metrics, not256 owned f32 vectors.

| Simultaneous new scratch | Reserved bytes | Lifetime |
| --- | ---: | --- |
| Ordering/index arrays, ranks/ties/visited bookkeeping | 8192 | Reused across collector/text/fusion/CE phases; explicit total comparator |
| Incoming canonical key/scalar buffer | 4096 | Borrow/check CPV then transfer/free before persistent admission |
| Requested declaration/name/comparison state | 8192 | Requested declarations only; no full registry clone or body parser |
| CPV lookup, metric and serializer working buffers | 8192 | Shared/reused, not one buffer per source; owned output uses text ledger |
| Bounded transfer/per-stage bookkeeping | 4096 | Shared fixed state, no replay/parse-tree frames |
| Explicit unused margin | 32768 | Former decoder/replay allowance is not a new feature budget |
| Total | 65536 | Request-global across stages |

Ordinary fixed function call frames and existing model/chunk/SQLite memory are not instrumented buffer bytes or an RSS claim; new variable-size buffers/frame RECORDS are counted. If a chosen library allocates beyond its reserved partition, stop before that operation or replace its adapter; the ledger is not permission to ignore allocator capacity. Body/source/metadata clones and public/native response staging count to16MiB including coexistence:16MiB is a shared byte envelope, not16MiB per layer. Reserve lengths BEFORE copy, move ownership where possible, release losing bodies before admission. Request-to-MCP handoff charges the same allocation until it is moved into the1MiB-entry/16MiB-session byte ledger; sharing is counted once only when genuinely shared, duplicated allocations are counted twice. Existing per-(store,scope)256-entry caps remain alongside the session byte cap.

| Original risk | Required disposition at this lock |
| --- | --- |
| 1 historical corpus Vec/sets | OUT OF SCOPE: grouped historical/inactive requests refuse before that branch; ungrouped corpus code unchanged |
| 2 source/layout prefix differences | Explicit chunk/slot order versus rowid-preselection order; deterministic prescribed prefix, no layout/permutation guarantee |
| 3 SQLite ranking/sort cost | Excluded transparently from logical Rust bounds; measured RSS/latency, no new hard SLO |
| 4 mixed class declarations | At least one reachable filterable declaration; all other classes yield missing singletons; same-snapshot admission before model work |
| 5 lexical topology | Node+edge share one text arm; property search separate; compact ranks/unchanged RRF |
| 6 fusion/CE owned Vecs | CHOSEN: one fixed arena + move-only text ownership; nonprefix head/tail indices; zero-depth bypass; lifetime ledger above |
| 7 historical typed extraction | OUT OF SCOPE: CPV is sole active authority; no grouping JSON decoder/preflight/duplicate replay |
| 8 checkpoint | Original lock preceded initial RED; seq-430 amendment review precedes resumed RED/runtime work. Superseded new tests/code are removed or replaced to match the owner-approved narrower scope, without weakening ungrouped behavior |

These are normative design requirements, not assertions that code/tests already pass. No benchmark, generated oracle or implementation output selected this policy.
