---
title: FathomDB 0.8.37 Slice 40 evidence helper and bounded grouping
status: PROPOSED
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40 — exact evidence packaging and group-aware bounded search

## Authority, dependencies and Slice Prep

Gate 1 approves the capability boundary at seq-419: a mechanically gated evidence
helper and bounded group-aware O4; Exact grouping is excluded. This draft is
planning only. Its exact semantics, public surface delta and executable budgets
require the slice plan/design review before implementation. Preserve the
[master](../plan.md), [group-aware design](../research/group-aware-bounded-grouping.md)
and current shared contracts; no standalone API is commissioned by this draft.

Stage two independently reviewed and closable parts:

- **40A:** stateless evidence-span packaging. Core exact-span input can use
  existing resolver output. Its CE-winner variant depends on Slice 20's winner
  sidecar. O4 does not block shipping or reviewing 40A.
- **40B:** group-aware bounded O4, after Slice 20's shared score/pool design.
  It owns arm collectors, fusion/hydration and CE admission, request binding,
  budget telemetry, and Rust/Python/TypeScript/intentional MCP parity.

Goals are exact source mapping and useful anti-skew diversity within explicit
bounded work. Non-goals are answer synthesis, an attribution improvement claim,
global top-K/exhaustive groups, an Exact enum, overflow vectors, a new graph
ranking pipeline, schema migration, or changed ungrouped defaults.

## Draft needs, requirements and acceptance

| Need and requirement | Acceptance evidence |
| --- | --- |
| N37-EVIDENCE / R37-EVIDENCE: compact exact authorized citations | AC37-EVIDENCE: emitted label maps to immutable ref/revision/half-open UTF-8 span, emitted source bytes match, and complete rendering stays within budget |
| R37-EVIDENCE-AUTH: labels never act as authorization | Foreign/erased/stale/invalid refs retain resolver refusal; no content or scope-count leakage; helper operates only on already resolved authorized input |
| N37-GROUP / R37-GROUP: bounded diversity before lossy cutoffs | Real-DB skew tests retain examined B/C candidates beyond the old A-dominated shortlist; no global completeness claim |
| R37-GROUP-BOUND: finite candidates, keys and model work | Adversarial many-group/long-key tests demonstrate declared global candidate, key-byte and stale-entry bounds; CE pair/window caps compose with Slice 20 |
| R37-GROUP-BIND: one grouping contract across read surfaces | Ordinary/frozen/evidence requests and all language decoders bind identical options, typed keys, eligibility and positional evidence/snippets |

## 40A design and execution

Prefer a package-level stateless helper over a new governed engine verb. Read
`dev/interfaces/contracts/graph-evidence.md`, search helper contracts and current
`pack_context` before choosing the smallest addition. Keep opaque resolver refs
and immutable revision/span identities separate from safe presentation labels.

The public budget must count **all rendered UTF-8 bytes**, including labels,
headers, separators, escaping and ellipses. Report character counts only with an
explicit Unicode-scalar/grapheme definition; do not silently substitute them for
bytes. A span is extracted from original bytes; any clipping must choose valid
UTF-8 boundaries, update the mapped span and retain exact extraction semantics.
Presentation text is distinguished from source text. Prefer generated short
labels (`e1`, `e2`, ...) over interpolating untrusted source identifiers.

Lock duplicate/ref ordering, empty input, over-budget single item, and maximum
arity before RED. Reuse existing resolver arity where applicable; test 0/1/50/51
without inventing a higher resolver limit. Maintain a reversible source map for
every emitted label; deduplication never merges different revisions or locators.

RED first: Unicode normalization/combining/multibyte boundaries, exact source-byte
extraction, header/separator-only budget overflow, escaped malicious identifiers,
duplicate refs, clipping/omission determinism, ref/revision/span round trip,
authorization refusal and cross-SDK rendering parity. Property tests assert
source-map round trips and rendered-byte bounds. A mechanical pass ships the
helper; Track 1 adapter controls and attribution claims belong to Slice 60.

## 40B semantic lock — required before RED

The following table is a **concrete recommendation for Gate 2**, not six already
settled owner rulings. Resolve any interface or architecture choice with the
reviewed contract/ADR before tests encode it. Do not ask the owner to re-ratify
the already approved bounded-only scope.

| Edge case | Recommended explicit contract |
| --- | --- |
| `limit` with `max_per_group > 1` | Keep existing `limit` as a returned-row cap; each group contributes at most `max_per_group` rows. Thus groups may number fewer than `limit`. If group-count semantics are wanted, decide that deliberate contract change before RED; never overload the two meanings implicitly. |
| Missing key | Each missing-key eligible record is its own singleton keyed by full record identity; missing rows never form one shared bucket. |
| Scalar identity | Tagged scalar grouping: `Int(1)` differs from `Float(1.0)`, Bool differs from numeric, finite float `-0.0` canonicalizes to `+0.0`. Preserve string bytes and exact integer range. Group equality is intentionally distinct from cross-type numeric filter equality. |
| Invalid key | An absent declaration or a non-filterable `collapse_by` key returns `InvalidFilter` before any retrieval scan/model work. No implicit property scan or declaration creation. |
| CE head and RRF tail | Preserve a two-region order: ranked CE-blended head first, then existing RRF tail order. Choose group representatives/extra children in that order, with stable full-record-identity ties. Do not compare CE-blended and raw-RRF numeric scores as a calibrated common scale. Document this grouping order explicitly; retain ordinary ungrouped ordering. |
| Frozen/evidence binding | Include collapse key, output quota, supported policy/version and all result-affecting selection controls in the authenticated request binding used by frozen/evidence/continuation operations. Changed options refuse rather than silently replay a different request. No caller-supplied plain hash is authentication. |

Group namespaces include scope, entity kind and canonical record identity where
needed to avoid accidental collisions. Lock node/edge/property and graph support
per operation; unsupported combinations fail explicitly. Design review must
verify that the typed distinctions survive SQLite, packed attributes, JSON and
every SDK codec. Current properties normalize signed zero, but filtering permits
some Int/Float comparisons: do not reuse that equality as a grouping oracle.

## 40B architecture and bounded implementation

Use existing packed filterable attributes in the Path A full-scan and relational
preselection routes; protect diversity before Hamming/SQ8/f32 truncation loses it.
Extend each claimed FTS/edge/property arm and fusion/hydration cutoff, plus the
selected CE pool. A vector-only change does not establish hybrid anti-skew.

Keep the internal child allowance distinct from `max_per_group`; retain bounded
alternatives because the best Hamming child can differ from the best f32/CE child.
Cap total retained rows, group/key bytes and heap stale entries globally, not
merely per group. Preserve full child identity during RRF; no invented sum of
scores from different children. Finalize one group-diverse CE pool and its
normalization population before scoring; no refill-induced normalization drift.

Reuse existing snapshot, cancellation, source dependency, temporal/lifecycle and
scope eligibility. Eligibility precedes every quota. Define telemetry by stage:
slots examined, eligible considered, retained rows/groups, CE work, corpus/domain
exhaustion versus candidate/key/CE budget exhaustion. A complete binary scan is
not global final-score completeness. Do not disclose inaccessible group counts.

RED first: 1/10/1000-child skew, B/C past old caps, child-winner reversals, many
long typed keys, missing keys, `max_per_group > 1`, score ties and head/tail order;
node/edge/property lexical, vector direct/preselected, hybrid/CE and graph where
claimed; invalid key pre-scan refusal; frozen/evidence/continuation tampering;
unauthorized and inactive children; cancellation; no-change ungrouped path.
Use real databases and an independent small reference implementation of the
**bounded policy**, with property tests for equality/quotas/budgets/round trips.
Do not turn the reference into an exhaustive global-score promise.

## Surfaces, verification and closure

Owning code: `packed_vector/mod.rs`, `search/vector_arm.rs`, FTS paths,
`search/fusion_stage.rs`, `rerank.rs`, `evidence.rs`, `frozen_read.rs`, the facade,
Rust SDK, PyO3/Python, napi/TypeScript and MCP handlers/continuations. Update shared
`search-filter.md` and `graph-evidence.md`, `dev/interfaces/wire.md`, language
and MCP deltas in the same part; no parity debt waits for Slice 70. Any exact
surface-pin change needs its own authorized diff. Standard remains appropriate
only while there is no schema/native/admission redesign.

For each part: stage failing behavior tests; implement; independently review
plan/design/code; run affected Rust and real-DB/SDK tests, property tests,
Ruff/Pyright/TS checks, parity/pin/generated-doc guards, module boundaries and
required full verification for product changes. Run the canonical per-slice
cross-cutting checks; exercise all-features/GPU cells on a qualified executor,
never claim an unavailable cell passed. Frozen-reader changes also require
`bash scripts/check-low-core-concurrency.sh`.

Before performance work, freeze a separate finite measurement manifest naming
source/native/assets, skew cases, query IDs, candidate/key/model budgets,
affinity, paired controls, latency/RSS limits and `$0` spend. Missing numeric
bounds block that measurement, not 40A review. Do not borrow Slice 10's spent
campaign budget. Stop after the declared samples or a breached bound; no grid
expansion until a pass. Coverage benefit is measured separately from delivery.

Close 40A and 40B with independent verdicts, exact candidate/test evidence,
contract deltas and remaining limits. Update the release state through its JSON
writer and regenerate views. Completion of 40A must not be narrated as completion
of O4 or used to claim improved answers.
