---
title: ADR-0.8.37-group-aware-bounded-grouping
date: 2026-12-13
target_release: 0.8.37
desc: Deterministic bounded group-aware collectors, typed snapshot identity, private diagnostics and shared ownership.
status: accepted
---

# ADR107 — group-aware bounded policy grouped_v1

Accepted under owner seq-429 after independent pre-RED design review and one FIX1. No40B runtime edits, RED/reference tests, models or measurements preceded this lock. Feature base0b42a3598 and activation de61e5684 were inspected; the [policy review](../plans/0.8.37/slice-40/40b-policy-review.md) records closure of all eight design risks. This decision defines the expected bounded policy; implementation must prove it rather than weaken its limits.

## 1. Public scope and identities

`collapse = None` MUST bypass all new grouping machinery and preserve existing encodings/defaults/results. Supported grouped operations are ordinary hybrid, direct lexical node/edge bodies, projected-property lexical, and their applicable frozen/evidence forms. GraphArm and search_expand with collapse MUST refuse InvalidArgument at admission; no ignored option. MCP supports its existing lexical/hybrid no-CE routes; existing CE refusal remains. The implementation surface matrix MUST enumerate each public operation and intentional refusal.

A group is `(scope UTF-8 bytes, physical class, scalar tag, scalar payload)`. Class tags are canonical_node=0, canonical_edge=1, ownerless_node_fts=2. `kind` is NOT included. Scalar tags String/Int/Float/Bool remain disjoint. String equality is byte equality without normalization; Int is exact signed i64; Float is finite IEEE754 identity with -0 canonicalized to +0; Bool is one bit. Do not reuse cross-type numeric filter equality. Missing groups append the full physical RecordKey instead of a scalar. Ownerless hits have missing keys, never inferred body-property keys.

The deterministic full-record tie key is `(scope bytes ascending, physical class tag ascending, physical locator ascending)`: unsigned cursor order for canonical node/edge, signed SQLite rowid order for ownerless FTS. Public logical ID, source ID, body hash, kind, branch and text equality are not physical identity. They MUST NOT merge candidates.

Each requested route requires a filterable collapse declaration for every canonical physical entity class that route may return, as the approved contract specifies. A declared key whose authoritative value is absent is missing; an undeclared or non-filterable key is InvalidFilter. Validate on the SAME reader snapshot before grouped query embedding/scans/model work. Writer-only validation is insufficient. Scope/lifecycle/dependency/temporal eligibility precedes value extraction, quota decisions and visible errors.

## 2. Typed key authority and bounded decoding

For active canonical records use canonical_property_values `value_type,text_val,num_val,bool_val` by full physical class+cursor+attribute. Read integer as i64 even when beyond 2^53; use value_type to distinguish Float(1.0) from Int(1) despite SQLite NUMERIC affinity. Absence means missing only when the active authority is applicable and complete under existing projection invariants. Do not infer historical absence from this active-only table.

For inactive/superseded/historical records use the exact physical row in the same snapshot and registry-defined extraction, preserving existing properties-over-body precedence. Node extraction semantics are projection_registry.rs::extract_typed_node_property, with filter.rs historical paths as control. Establish edge extraction from its actual inline properties and declared owner rules before claiming parity. Null/non-scalar/nonexistent source is missing according to existing declaration extraction; malformed/corrupt authority propagates its existing error, never missing. Projected-property hits use their canonical owner class/cursor, not an invented property-entity class.

Packed attrs are an optional proven-equivalent optimization only: encode_vector_property_attr maps Int, Float and absent to the same empty value. They cannot establish numeric/missing identity. No new encoding, stored data rebuild, schema write or projection mutation is authorized.

Canonical key encoding is tagged, length-prefixed and collision-free, including namespace. Encoded key length MUST be measured before allocation and be <=4096 bytes. Choose a **borrowed-input streaming serde decoder**, not SQL numeric conversion or a whole Value/Map:

- Borrow source TEXT with the same main reader snapshot and full physical row identity. Active CPV needs no body parsing. Historical canonical nodes first validate/extract stored properties; a present property wins over the registry's nested body-source path. Canonical edges use their inline properties only, never node-body fallback. Ownerless records remain missing singletons.
- Use serde_json's existing Number parsing and as_i64/normalized as_f64 rules, UTF-8/escape handling and recursion limit; traverse objects/arrays through a bounded visitor without retaining whole maps. Non-object/invalid body JSON within resource bounds is missing; malformed or invalid canonical properties use existing Storage refusal. Parse the entire object before accepting a body result, so malformed suffixes do not produce a partial key.
- Follow StoredProjection.source OBJECT segments exactly, including quoted/dotted/escaped key names; absent source uses the top-level declaration name. Last duplicate key wins at EVERY ancestor: a later parent replaces the previous parent subtree, including absence/type changes. Each matching child visitor returns an optional scalar, overwriting the preceding match even with None. No heuristic JSON path conversion or SQLite numeric parser is used.
- A read-only lexical preflight bounds escaped-string/numeric-token scratch BEFORE serde can allocate it. Unescaped long strings are borrowed; ignored nested values stream. Escaped-token decoding has a16KiB scratch allocation ceiling; numeric-token/selected-key/registry-path buffers use the fixed ledger below. An input exceeding these resource bounds refuses content-free InvalidArgument, not missing or a partial value. Invalid/non-object bodies below bounds keep existing missing semantics. This preflight does not replace serde's grammar/number validator.
- Stored properties validation must match the FINAL last-wins map, including overwritten invalid earlier values. Use a constant-state canonical-order fast path; if duplicate/noncanonical key order requires it, bounded borrowed-input replay/lookups validate the LAST value for each encountered key, without an unbounded seen-key set. Normal persisted canonical maps stay one-pass. A malformed final map is Storage; an overwritten invalid value alone is not a new corruption error. Replays count parser work internally and do not reset source observation budgets. No new CPU-time guarantee is made.
- Cap registry-path/option-name/comparison bookkeeping within8KiB; selected scalar/key payload within4096bytes including final namespace. Avoid allocating the full registry: load the requested declaration for each applicable class using bounded prepared lookups. All buffers and replay state consume the fixed scratch ledger. Do not clone a whole JSON body/property map.

Hand checks before RED: body `{ "a": { "b": 1 }, "a": { "c": 2 } }`, source[a,b] => missing; `{ "a": 1, "a": { "b": 2 } }` => Int2; a literal quoted/dotted key remains one exact object segment. Int9007199254740993 remains exact and distinct from Float9007199254740992.0; Float1.0 stays distinct from Int1. A present inline property overrides a conflicting body value. An edge with only a body field has no inline grouping value. Invalid body => missing; invalid canonical properties => Storage. A properties duplicate whose last value is valid follows that final value, not an earlier overwritten invalid object. Over-limit decode scratch refuses before allocation.

## 3. Prescribed source streams and charged work

Sources are processed in fixed order vector, node_fts, edge_fts, property_fts when applicable. Property FTS is currently a SEPARATE search_projected_text operation, not a fourth hybrid RRF arm; inactive source reservations consume no work. Ordinary hybrid normally activates only the first three.

Vector full scan: add explicit ORDER BY chunk_id ascending and visit slots ascending within each selected chunk. Charge each physical slot before per-slot eligibility/Hamming/key extraction, including tombstoned/ineligible slots visited inside scope-selected chunks. Stop before visiting slot100001. Chunk SQL predicates remain existing eligibility-safe pruning; the counter does not imply all corpus slots were visible or examined. Relational-preselection vector route: stream eligible physical locators in vector rowid ascending order, resolve one packed slot at a time, charge the same vector budget once per slot. Do not first collect all rowids. No fallback/retry may reset the counter or silently restart with a different source stream.

Node/edge/property lexical: SQL applies scope/view/filter/dependency eligibility before delivery; order by actual BM25 ASC, then full-record tie key. Preserve actual rank corpus/statistics and historical-corpus semantics. No pre-group LIMIT on hit rows. Charge each delivered eligible physical source row BEFORE grouping; stop before row100001 for that source. A source cursor delivers each physical source row once. If one record can have multiple matching property rows, charge each row and retain only its best resident candidate; loser repeats remain charged offers. No unbounded seen-record set or cross-child RRF credit.

Historical projected-property search uses a GROUPED-ONLY streaming builder. Replace the existing eligible/baseline Rust HashSets and relaxed_rows Vec<PropertyMap/body> with private-SQLite membership/deduplication tables beside the existing private FTS corpus. Populate them by streaming the SAME main snapshot: borrow one row's text/typed scalar at a time, perform bounded extraction above and insert/move into the private corpus. Membership and NOT EXISTS queries replace Rust seen sets. Preserve the COMPLETE caller-authorized BM25 corpus, including fields/rows excluded by output filters, and the existing eligible marker/lifecycle semantics; never cap corpus statistics at the100k delivered-hit limit. No attach/reopen of the main database or second drifting snapshot. The private corpus remains in memory as currently specified; its SQLite-owned tables/index/cache allocations are explicitly outside the grouped Rust scratch/text counters and must be reported in RSS diagnostics. A row/scalar crossing Rust ownership is charged before allocation/copy under the ledger below. No whole-result body Vec or unbounded Rust key set may precede the grouped collector.

Caps are100000 vector slots +100000 delivered eligible rows each for node/edge/property FTS =400000 observations across the union. They do NOT bound SQLite's internal physical scans, historical-corpus construction, VM instructions or wall-clock CPU. Reordering/chunk compaction may change which vector prefix is examined at the cap. This is a deterministic bounded-stream policy, not layout invariance or global completeness. SQLite errors do not trigger an uncharged permissive fallback.

Do not fetch one extra candidate to learn whether a cap-sized prefix is EOF. If cap reached without EOF already known, set source domain_complete=false, stop_reason=observation_budget; if cursor EOF arrives before the cap, domain_complete=true, stop_reason=domain_end. This deliberately conservative distinction avoids uncharged probe work. Raw vector/ineligible counts are internal only; public diagnostics cannot disclose inaccessible counts/keys.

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

CollapseOptions has collapse_by:String and max_per_group:u32, constructor new(collapse_by) default1 plus checked builder. Add optional collapse to SearchOptions, TextSearchOptions, ProjectedTextSearchOptions, FrozenSearchOptions, SearchExpandOptions (refusal only), applicable evidence requests and matching existing engine/SDK seams. Existing operation names stay unchanged; add no ad-hoc public helper method that evades the registry. Frozen eligibility schemas/tokens stay unchanged. Python snake_case; TS camelCase; MCP snake_case. Unknown fields/mode, empty/invalid names, bool/fractional/unsafe quotas and values outside1..100 refuse. No Exact enum, policy selector, public budget knobs or plaintext digest as authority. Absence preserves old serialization/pins/behavior.

SearchResult gains optional grouping only when active. GroupingDiagnostics fields: schema_version:u32=1, policy_id:String="grouped_v1", max_per_group:u32, sources:Vec<GroupingSourceDiagnostics>, stages:Vec<GroupingStageDiagnostics>, returned_rows:u32, returned_groups:u32, selection_pruned:Option<bool>, source_domains_complete:Option<bool>. Option values serialize explicit null for unknown; no generic global exact/complete/total_groups field.

GroupingSourceDiagnostics fields: source:String, eligible_observations:Option<u64>, retained_candidates:u32, resident_groups:u32, domain_complete:Option<bool>, stop_reason:String. Lexical sources expose only authorized delivered rows and domain_end/observation_budget status. VECTOR always exposes eligible_observations=null, domain_complete=null and stop_reason="not_disclosed", regardless of actual EOF/stop. Its retained_candidates/resident_groups describe admitted eligible survivors only. Do not make the redaction conditional on a private budget event.

GroupingStageDiagnostics fields: stage:String, considered:Option<u64>, retained:u32, resident_groups:u32, pruned:Option<u64>. Fixed executed-stage names are vector_hamming/vector_sq8/vector_f32/node_fts/edge_fts/property_fts/text_merge/fusion/ce_admission/output. vector_hamming considered/pruned are ALWAYS null; subsequent vector stage populations describe only already admitted eligible candidates. If VECTOR is active, aggregate selection_pruned and source_domains_complete are ALWAYS null: neither aliases hidden traversal work. Lexical-only aggregates may report their defined booleans. Explain/trace/MCP serializers must apply the SAME redaction to legacy aliases (physical slots, hamming eligible counts, pruning totals or end/stop flags); exact vector traversal counts/status remain internal receipts. No public event/field combination may reconstruct private work by subtracting a published eligible count from the known100k physical cap. Returned rows/groups and admitted survivor counts are authorized selected-result metadata, not physical scan totals.

Counters use checked bounded integers. Lexical/stage considered means offered transitions; pruned includes losing offers/evictions, never distinct-ever records/groups. Omitted stages did not run. Internal receipts retain exact source EOF/budget stops, physical/eligible visits, peak descriptor/key/scratch/text ownership and actual CE attempted pairs. Public unknown is deliberate truthfulness, not zero/false/completeness. No successful result follows a hard resource/input refusal.

MCP CanonicalSearch stores collapse and rejects replacements on continuation. New request fields are SEMANTIC in the EARP catalog, grouping output is diagnostic only; do not widen the separate closed EARP config surface. All SDK parity/pin/docs/interface deltas land in-slice.

## 9. MCP bounded full-list pagination

For initial grouped MCP search, compute one full bounded ranked list with row limit100 BEFORE applying page budget/size. Apply engine group quotas globally once, then retain up to100 exact physical ranked identities and necessary presentation/evidence tags under1MiB per continuation entry. Subsequent pages reuse this fixed list/order and never rerun a changed limit-dependent ranking that resets quotas. Fetch/revalidate exact physical records under existing scope, epoch and frozen constraints before rendering. An unavailable/erased/stale required identity refuses the continuation under existing stale/not-found behavior; never substitute a newer logical record or return cached erased text. Render costs and needed tags count toward the entry byte allowance.

Additional grouped state is <=16MiB across the entire session, across stores/scope buckets. Evict least-recently-used grouped continuation state before admission until both aggregate bytes and the existing256 handles PER(store,scope) bucket fit. Existing session.rs::Lru is count-bounded per bucket; add session-wide grouped-byte accounting, not a claimed existing global256 ceiling. A single oversized entry refuses cleanly. Drop frees bytes atomically. Store only one shared bounded ranked-list allocation when continuation handles share it, or count actual duplicate owned bytes; a refcount is not permission for hidden retained data. Requests fail stale if the entry was evicted. Preserve continuation_exact=false where current MCP truthfulness requires it; fixed paging order does not prove snapshot continuity across writes.

## 10. Hand-derived review examples and implementation risks

Example A — anti-skew, lower metric better: C=3,m=2, stream A1:1,A2:2,A3:3,B1:8,C1:9. After A prefix retain A1,A2 (m limit). B offers layers A1/B1 first,A2 second: retain A1,A2,B1. C arrival retains A1,B1,C1 (all layer1), evicts A2. Export stage-score order A1,B1,C1. B/C survive though all three A children outrank them. This is membership policy, not a claim B outranks A2 by metric.

Example B — ties and alternatives: C=3,m=2, A1:1,A2:4,B1:1,B2:2. Tie keys A1<B1. After all offers first layer A1,B1; the remaining slot chooses B2:2 over A2:4. Export A1,B1,B2 (metric/tie order). Output max_per_group1 returns A1,B1; B2 is still a legitimate pre-CE alternative.

Example C — forgotten group: C=2,m=2, A1:1,B1:9,C1:8,B2:0. After C1 retain A1,C1 and delete B's state. B2 reappears with a fresh resident group and evicts C1; retain B2,A1. Do not claim B2 carries remembered B1 count/history. No invented distinct-ever group count exists.

Example D — prefix dependence: vector observation budget2, streams A1:1,A2:2,B1:3 versus A1:1,B1:3,A2:2. First stream examines only A1,A2; second examines A1,B1. Survivors differ and both INTERNAL receipts say domain_complete=false. Source order/layout at observation cutoff matters; no global completeness or permutation guarantee.

Example E — stage reversal: Hamming retains A1,A2,B1 under capacity3,m2. f32 distances A1:10,A2:1,B1:2 export A2,B1,A1; CE may later favor A1. Alternative admission preserved that possibility, but no rejected A3 can be recovered. Outputquota1 still emits only one A child.

Example F — RRF child identity: compact vector survivors [A1,B1], text survivors [A2,B1]. A1 gets1/31, A2 gets3/31, B1 gets1/32+3/32=0.125. Do NOT assign A1 both A1 and A2 contributions. Fused B1>A2>A1; grouping quota1 selects B1,A2 (unless later CE legitimately changes it).

Example G — diverse CE membership: fused [A1,A2,A3,B1,C1], pool_n3,m2. Admit A1,B1,C1, preserve their original fused scores; tail A2,A3 remains original order. Three4-window candidates reserve12 actual pairs if each offers4 windows; max_total_pairs<12 refuses before any inference. An unavailable model restores fused order; a successfully blended head sorts only admitted candidates then appends tail.

Example H — MCP: fixed engine list [A1,B1,C1], groupquota1. Page byte budgets yield first[A1], next[B1,C1] or first[A1,B1], next[C1]; concatenations equal the same list. A later write/erasure can cause stale refusal; it cannot authorize recomputing replacements or claiming exact cross-write continuation.

## 11. Concrete lifetime ledger and resolved risk dispositions

The arena is one allocation of1024 FIXED-SIZE descriptors (no owned bodies/keys/Vecs inside a descriptor), at most256bytes/slot. Score/contribution/identity/group-reference fields live there. The intern table has at most1024 fixed headers plus1MiB charged KEY CAPACITY bytes; keys are shared, not cloned across arms. Row bodies, IDs/source strings, optional properties and output/JSON staging use separate move-only handles into the16MiB owned-text ledger. Source reserve256, text merge and fusion transfer those slots; no second candidate universe. Dense vector rescoring stores metrics, not256 owned f32 vectors.

| Simultaneous new scratch | Reserved bytes | Lifetime |
| --- | ---: | --- |
| Two ordering/index arrays plus ranks/tie/visited bit bookkeeping | 8192 | Reused across collector/text/fusion/CE phases; in-place unstable sorting with explicit total comparator |
| Borrowed JSON decoder escaped-string/numeric scratch | 16384 | One row at a time, preflight before serde; reused between node/edge/property parsing |
| Bounded traversal/visitor/replay frame records | 8192 | At most existing recursion-depth policy; no per-record retained parse tree |
| Source-path/name/comparison bookkeeping | 8192 | Requested declarations only, not a full registry clone |
| Incoming canonical key/scalar buffer | 4096 | Freed/transferred before persistent admission; includes namespace |
| Metric/lookup and serializer working buffers | 8192 | Shared/reused, not one buffer per source; serializers charge owned output to text ledger |
| Explicit remaining margin | 12288 | Required for incidental bounded bookkeeping; no uncapped allocation escape |
| Total | 65536 | Request-global across stages, never64KiB/source |

Ordinary fixed function call frames and existing model/chunk/SQLite memory are not instrumented buffer bytes or an RSS claim; new variable-size buffers/frame RECORDS are counted. If a chosen library allocates beyond its reserved partition, stop before that operation or replace its adapter; the ledger is not permission to ignore allocator capacity. Body/source/metadata clones and public/native response staging count to16MiB including coexistence:16MiB is a shared byte envelope, not16MiB per layer. Reserve lengths BEFORE copy, move ownership where possible, release losing bodies before admission. Request-to-MCP handoff charges the same allocation until it is moved into the1MiB-entry/16MiB-session byte ledger; sharing is counted once only when genuinely shared, duplicated allocations are counted twice. Existing per-(store,scope)256-entry caps remain alongside the session byte cap.

| Original risk | Required disposition at this lock |
| --- | --- |
| 1 historical corpus Vec/sets | CHOSEN: streaming same-snapshot private-SQLite corpus/membership; preserve full statistics; no new unbounded Rust collections |
| 2 source/layout prefix differences | Explicit chunk/slot order versus rowid-preselection order; deterministic prescribed prefix, no layout/permutation guarantee |
| 3 SQLite ranking/sort cost | Excluded transparently from logical Rust bounds; measured RSS/latency, no new hard SLO |
| 4 mixed class declarations | Same-snapshot strict validation before model work; fixtures declare every returnable canonical class |
| 5 lexical topology | Node+edge share one text arm; property search separate; compact ranks/unchanged RRF |
| 6 fusion/CE owned Vecs | CHOSEN: one fixed arena + move-only text ownership; nonprefix head/tail indices; zero-depth bypass; lifetime ledger above |
| 7 historical typed extraction | CHOSEN: bounded borrowed serde visitor/preflight + final-map replay as needed; nested last-wins, exact Number parsing, edge inline-only and distinct corruption/missing errors |
| 8 checkpoint | Independent review must approve this complete policy/API/ownership lock before RED/reference/runtime edits; failing the chosen seam reopens design, not weakens tests |

These are normative design requirements, not assertions that code/tests already pass. No benchmark, generated oracle or implementation output selected this policy.
