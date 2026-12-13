---
title: Slice 40B Gate 2 bounded grouping contract
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40B — group-aware bounded O4

## Authority, scope and prerequisites

**G2-S40B APPROVED** at dev/steward/steward-ledger.jsonl seq-429; policy lock precedes RED/runtime edits. Gate1seq-419
already approves bounded grouping only. Do not reopen Exact mode, loaded
QueryOnly or production ORT. Slice20 is complete locally on `e485ed071`; preserve
its truthful raw-score/cache/window admission contract and unchanged defaults.
40A is independently closable. Follow the
[canonical workflow](../../prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md), Standard
ceremony while no schema, durability or authorization invariant is redesigned.

Deliver diversity **before existing lossy candidate cutoffs**, within a fixed
versioned policy. No guarantee of K groups, global top-K, exact global scores,
quality uplift or constant wall-clock latency. An all-slots binary scan does
not establish global final-score completeness. Preserve all ungrouped paths.

## Accepted pre-RED policy lock

[ADR107](../../../adr/ADR-0.8.37-group-aware-bounded-grouping.md) is accepted
under seq-429 after [independent review](40b-policy-review.md), before any40B
RED/reference test or runtime edit. It freezes survivor transitions, stream
orders, exact metrics, compact RRF ranks, CE admission, ownership, bounded
historical decoding/corpus construction and the exact four-value surface delta.
Public vector traversal work/status and transitive aggregate aliases are
uniformly unknown; exact counters remain internal. This keeps private work
non-reconstructible while retaining truthful selected-result diagnostics.
Implementation must prove the locked limits; the policy is not a test-pass claim.

## Public contract and six semantic locks

Propose additive optional `collapse: CollapseOptions` on applicable ordinary,
frozen and evidence search options, with `collapse_by` and `max_per_group`
(default1, integer1..100). No Exact enum or public tuning-knob matrix. Expose
structured grouping diagnostics whenever collapse is active. Absence preserves
existing request encoding and behavior. Make the new Rust options type
non-exhaustive with a constructor/builder; retain strict current wire-field
validation so future additive fields can be implemented deliberately without
exposing a partial mode today. Register exact exported values, wire
fields, EARP classification, parity and surface-pin changes before code.

| Decision surface | Proposed contract, to approve as one semantic packet |
| --- | --- |
| Row versus group limit | Existing `limit` stays a row cap1..100. Each group contributes at most `max_per_group`; fewer than limit groups/rows are possible. |
| Missing value | Singleton keyed by full physical RecordKey, never a shared missing bucket. |
| Scalar identity | Exact tagged String/Int/Float/Bool. Int1 differs from Float1.0; Bool differs from numeric. Preserve i64 exactly and finite float bits except -0→+0. String bytes are exact. Compute server-side, avoiding JS-number loss. |
| Declaration | Collapse key must be declared filterable for every physical entity class the requested route can return; otherwise InvalidFilter before retrieval/model work. A declared-but-absent value is missing. Projection-owner metadata determines property-hit class; ownerless hits are missing singletons. |
| Ranked ordering | CE-blended sorted head precedes unchanged raw-RRF tail; choose representatives in that order, with deterministic full physical identity tie-breaks. Do not compare head/tail scores as one calibrated numeric scale. |
| Request/read binding | Preserve reusable frozen eligibility/snapshot contexts. Carry collapse in each ordinary/frozen/evidence request and server-held MCP continuation. Do not claim the frozen context authenticates a query or ranking request. |

Group namespace is `(scope, physical entity class, tagged value)`, excluding
record `kind`, so compatible chunk/fact kinds can intentionally group. Missing
singleton namespace includes full physical record identity. Grouping equality
is separate from numeric filter comparison. Do not expose raw grouping values
in diagnostics. Caller tests need explicit node/edge projection declarations.

Validate declaration and eligibility in the same reader snapshot. Existing
ordinary/frozen validation can occur after embedding; move grouped admission
before model work without relying on a writer-side preflight that can race a
projection change. A writer-only check is not sufficient. Resolve scope/lifecycle/dependency/temporal eligibility before key materialization
or any quota/admission decision, so private keys cannot trigger visible errors.
Retain the existing snapshot/WAL lifetime and cancellation rules;
no new long-lived snapshot or request-wide authorization scheme is commissioned.

A new query on the same frozen eligibility context may change collapse options.
For a continuation, replay its stored canonical request unchanged and reject
caller-supplied replacement options. Existing signed request commitments, where
present, must include the new options using an explicitly reviewed versioned
encoding; no implicit expansion of eligibility-token semantics. Evidence refs
continue to authorize the selected artifacts, not certify global ranking or
which grouping policy selected them. If authenticated query-bound replay beyond
these existing artifacts is required, stop for a separate design decision.

## Supported route matrix

| Route | Proposed .37 boundary |
| --- | --- |
| Ordinary/direct lexical | Node/edge body FTS and projected-property FTS supported, with pre-cap diversity and row-level eligibility |
| Vector | Packed full-scan and relational preselection supported; diversity survives Hamming, SQ8 and f32 recuts |
| Hybrid and CE | Supported; diversify before fusion/hydration and before one frozen CE pool, retaining child identities |
| Frozen / evidence variants | Same policy, eligibility, option validation and result/sidecar positioning |
| MCP | Lexical/hybrid grouping and canonical continuation supported; retain explicit refusal of unsupported MCP CE controls |
| GraphArm / search_expand | Proposed explicit unsupported combination when collapse is requested; no silently post-grouped graph result |
| Grouping absent | Existing behavior, all supported routes and default CE/head behavior unchanged |

The graph restriction is approved at seq-429: graph seed/traversal caps are not
covered by the four-source policy below. Supporting grouping there requires a
new reviewed bounded design/budget, not an unapproved graph-ranking pipeline.
List all public engine/SDK operations in the implementation surface matrix;
unsupported combinations refuse at admission rather than ignore fields. Slice50
will compose compatible vector input with this policy only if that surface is
later approved; 40B does not commission Slice50.

## Code-backed implementation seams

Schema41 packed attributes alone are insufficient: `projection_registry.rs`
`encode_vector_property_attr` currently maps Int, Float and missing to the same
empty representation. For **active rows**, use authoritative
`canonical_property_values` tagged columns through bounded prepared lookup/cache.
That table is active-only: absence there does not establish historical absence.
For retained historical/inactive/superseded rows, read the exact canonical row by
full physical RecordKey in the same reader snapshot, apply registry declaration
rules and existing typed extraction with **properties > body** precedence.
`filter.rs` historical eligibility and `extract_typed_node_property` provide the
existing node behavior; establish the equivalent edge-owner extraction before
claiming that route. Preserve scalar tags/i64 exactly; do not reuse cross-type
numeric filter equality for grouping. Only authoritative absence becomes a
missing singleton. Cache keys include full physical identity, never logical ID
alone. Packed String/Bool shortcuts require proven current/history equivalence.
No projection regeneration, data migration, stored-schema change or invented
numeric decoder is authorized. A genuinely unsupported extraction stops for
scope review; the known active-only cache is not a reason to drop historical
support or silently classify old rows as missing.

Grouped vector preselection must stream rowids rather than collect an unbounded
Vec. FTS must stream thin identities and eligible keys before collecting bodies;
existing uncapped body materialization cannot precede the new bounded collector.
Protect diversity at every Hamming/SQ8/f32, lexical, fusion and hydration cutoff.
Maintain child RecordKey through fusion; never sum different children's arm
scores into a fabricated group representative score. Internal child allowance
is independent of the output quota because Hamming/f32/CE winners may differ.

Finalize one diverse CE pool and its normalization population before inference.
No refill or rescaling a population after scores arrive. Grouped CE remains
bounded by Slice20: max4windows/candidate, max160reserved pairs/query; no budget
credit for hypothetical future cache reuse. Validate all phase reservations
before any model forward, all-or-refuse, with no silent clamp. Default head CE
candidate admission also has a fixed bound; graph+collapse remains unsupported.

MCP applies group quotas to the full bounded ranked list **before paging**;
continuations must not reset quotas per page. Prefix stability must be tested
across page sizes. If existing limit-dependent reruns cannot preserve the full
list, store a bounded ranked identity list under the current session limits;
do not advertise exact continuation across writes or add unbounded session data.
Preserve existing continuation_exact truthfulness and frozen/scope constraints.

## Required deterministic policy lock before RED

Within the first16engineering hours, freeze a small collector-policy subsection
in the bounded-grouping ADR and obtain independent read-only design signoff.
Do this **before runtime edits, RED test expectations or reference authoring**;
resource counts alone do not define which candidates survive. This is an
engineering checkpoint inside the approved budget, not a new owner gate unless
it changes the approved semantics, route matrix or envelope.

The normative table must specify:

- Stable source enumeration and full RecordKey tie order; eligible observations
  consume their declared source budgets exactly once. State whether selection
  is stream-order dependent and make the reference consume the same stream.
- Existing metric/direction at Hamming, SQ8, f32, lexical and fused stages;
  exact per-group child ordering, replacement and global eviction/admission.
  Recommend first-child diversity before extra-child layers, then the existing
  stage score and physical-identity tie order. Internal alternatives remain
  bounded, with no promise that every group's second child can be retained.
- Shared source/fusion ownership transitions and what happens to evicted group
  state when a later child reappears; no hidden unlimited seen-group history.
- Whether arm ranks compact after group-aware selection, and the exact ranks
  fed into unchanged RRF weights/recency. Recommend compact surviving arm ranks
  once in stage-score order; never fabricate cross-child RRF contributions.
- Deterministic diverse CE admission from the bounded fused population, reserve
  all work before inference, freeze normalization once, and apply final quotas
  in the contracted CE-head/RRF-tail order. No refill.

Use hand-derived skew/tie/reappearance examples to review that table, then stage
RED fixtures and the independent reference against it. Never choose survivor
rules after seeing a performance/quality run or regenerate oracles to match
implementation. If no deterministic policy satisfies the envelopes, stop with
that design finding rather than treating any capped result as acceptable.

## Approved fixed policy envelope: grouped_v1

These are design caps, not measured capacities or claims about process RSS.
Policy version is engine-owned and diagnostic, not an unimplemented public mode.

| Resource | Proposed hard bound |
| --- | --- |
| Retained candidate descriptors | 4 source reservations×256 =1024 globally, across arm/fusion ownership; transfer ownership, do not copy another full fusion pool |
| Internal children/group per collector | max(2,max_per_group), still subordinate to global/source caps |
| Live group/key cache entries | 1024 globally, including lookup caches; no unbounded seen-groups set |
| Owned canonical key bytes | 1MiB globally; at most4096bytes/key, including namespace/type encoding |
| Heap stale entries | 0, through indexed/eager replacement |
| New grouped transient key/descriptor scratch | 64KiB maximum; chunk/model/SQLite resident allocations are not covered by this counter |
| Retained/hydrated text and staged output | 16MiB combined per request, counted before copies; admitted metadata/key budgets remain separate |
| Vector observations | 100,000 physical slots/query, charged before eligibility to bound vector iteration |
| Lexical observations | 100,000 delivered eligible rows per node/edge/property FTS source |
| Total source observations | At most400,000 across vector plus the three lexical sources; no uncharged restarts/refills |
| CE | At most160admitted candidates and160total reserved pairs; max4windows; existing query/body/token/batch caps retained |
| MCP retained grouping state | At most100ranked identities/needed tags and1MiB per continuation;16MiB total additional grouped state per session; evict by existing LRU before admission, retain256-entry ceiling |

The four256 source reservations are a **shared ownership envelope**, not four
new allocations at every ranking stage. Final/fused working copies, eligibility
lookups and candidate/key cache allocations consume that same envelope; allow
streamed iteration with the separately capped transient scratch. Existing
SQLite/chunk/model memory is measured separately, not relabeled collector state. Enforce byte admission before
materializing an oversized key/body (length/projection first where needed).
Account duplicates, source strings, staging and bridge copies explicitly; do
not call descriptor/key counts a bound on all allocator/SQLite/model memory.

Candidate pruning is normal bounded selection and is reported. Stop a source at
its observation cap, reporting domain_complete=false and a precise stop reason.
For an oversized required key or inability to admit its key/body within the
byte envelopes, refuse with content-free InvalidArgument; never truncate a key,
merge by an unchecked digest, or silently change policy. Do not leak the key,
row identity or private counts. Existing cancellation/error semantics apply.

SQL-delivered-row bounds do **not** bound SQLite's underlying physical scan,
full-text ranking/sorting or VM work. Do not describe this as a hard CPU-time
SLO. No request timeout/progress-handler rewrite is included; a future strict
CPU deadline requires separate design. Many ineligible rows are subject to the
existing engine cancellation; diagnostics expose only allowed eligible work.

Diagnostics distinguish eligible candidates examined, retained/pruned counts,
per-stage budget stops, returned rows/groups, CE admission/reserved/measured work
and domain exhaustion. Private physical-slot counts remain internal receipts.
Do not expose inaccessible group/row counts. No global exact/completeness flag:
`domain_complete` describes traversal only and is separate from candidate
pruning and CE population bounds. An exhausted domain can still have pruned
candidates and incomplete global-score coverage. Counters cannot prove unseen
distinct group counts without an unbounded set, so do not invent that telemetry.

## Needs, acceptance and RED-first execution

| Need → requirement → acceptance | Required witness |
| --- | --- |
| N37-GROUP → R37-GROUP → AC37-GROUP-DIVERSITY | Eligible B/C behind an A-heavy old shortlist survive in every supported arm before CE; no guaranteed K/global-score claim |
| N37-GROUP → R37-GROUP-SEMANTICS → AC37-GROUP-SEMANTICS | Row quotas, typed/scope keys, singleton missing, mixed entity declarations and head/tail order match the semantic packet |
| N37-GROUP → R37-GROUP-BOUND → AC37-GROUP-BOUND | Counts/bytes/stale entries/pairs obey grouped_v1 under skew, long keys, many groups, repeated stages and native bridges |
| N37-GROUP → R37-GROUP-BIND → AC37-GROUP-BIND | Ordinary/frozen/evidence options and MCP replay agree; refs/snippets/CE observations retain positional identity |
| N37-GROUP → R37-GROUP-DEFAULT → AC37-GROUP-DEFAULT | Collapse absent gives identical output and default feature paths, without extra property lookups |

Before implementation stage failing real-DB tests for all six semantics and
supported/refused route cells. Include 1/10/1000+children, B/C beyond old192 cap,
Hamming→f32 and f32→CE winner reversals, many long keys, bool/int/float/i64 edge
values, signed zero, UTF-8 keys, retained old/current revisions of the same
logical ID with changed typed values and properties/body conflicts, active-cache
absence with a present historical property, all budget +/-1 boundaries, invalid declaration
before any model work, projection-change races, temporal/scope/inactive children,
cancellation, frozen reuse and continuation replacement/page quotas. Preserve
source/evidence/CE positional identity after grouping and truncation.

Use properties for codecs/tagged equality/quotas/budgets and an independent small
reference of the **bounded policy**. Include disabled-path and targeted reference
comparisons plus small hand-derived mutation witnesses for quota/offset/identity
boundaries. No agent-created ranking golden or database mock. Required tests
are behavioral correctness, not a claim to an exhaustive search oracle.

Update search-filter, graph-evidence, open/frozen/wire and language/MCP contracts,
affected retrieval/vector/binding designs, needs/REQ/AC/test traceability and an
accepted bounded-grouping ADR in the same slice. Exact pins, registry and EARP
changes need their reviewed delta before code. No parity or security debt is
handed to Slice70. Scope/authorization/schema redesign stops for fresh review.

## Approved execution and measurement budget

- **Engineering:**64hours total, including RED/property tests, streaming/typed
  lookup, all SDK/MCP parity, docs and independent review fixes. Review the
  collector/surface design at16hours; stop at64hours with incomplete cells
  recorded rather than silently narrowing scope.
- **Performance campaign:** at most45wall minutes CPU-only,500timed requests
  total, $0, fixed1k/10k skew fixtures and paired controls. All warmups, data
  preparation and retries consume the45minutes; no GPU, model changes or paid
  cohorts. At most10GiB temporary data/receipts; no unbounded target build data.
- **Verification:** at most4elapsed CPU-host hours for owned setup/build and
  affected tests; include one clean full verifier run capped45minutes plus
 30minutes focused CE/actual-low-core checks. Stop at the allocation; no repeated
  full runs to fit an oracle and no borrowing Slice10/20/30 spent budgets.

Before timing commit the prospective manifest with source/native/input hashes,
fixed seeds, fixture identity/skew/type distributions, route matrix, warm/timed
counts, eligible/source-reference checks and finite-score/target-membership
sanity where defined. Freeze policy first; measurements cannot select a golden
ranking oracle after the fact. Up to500timed calls must cover grouped lexical,
vector/hybrid, CE head/window and disabled controls; enumerate exact cells and
counts within that limit before starting. Tiny quality samples are diagnostic.

Approved M02/M03 ceilings71.2/111.5ms remain limited to their original short1k
four-core controls. Re-run matched ungrouped controls on the candidate. Proposed
disabled-path guard is <=2% paired p95 regression plus the approved absolute
control ceilings, with sampling uncertainty reported. Grouped latency and peak
RSS/allocation deltas are measured diagnostics; there is no inherited grouping,
10k, long-body or process-memory SLO. Logical hard caps must pass before timing;
return any proposed broader absolute ceilings with their measurements for owner
review rather than manufacturing them from unrelated controls.

Run affected Rust/real-DB/property tests, Python/Ruff/Pyright and TS checks;
parity/pin/module-boundary/generated-doc/public-doc truth and Markdown/state
checks; independent read-only code review and the clean native full gate with
receipt validation. If frozen/read lifetime changes, run actual low-core stress,
not an environment label. Qualify CE-enabled Node against its loaded native
hash. Platform/all-feature gaps remain explicit qualification cells in70; Linux
Apple-only objc2 and unavailable nvcc cannot be claimed green. Close40B only
with actual passing test IDs, resource receipts and review disposition. No
quality/attribution promotion or publication follows from closure.
