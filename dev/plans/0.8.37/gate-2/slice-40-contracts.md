---
title: Gate 2 Slice 40A and 40B contracts and open decisions
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Gate 2 — Slice 40A / 40B

**APPROVED at seq-429.** The owner approved G2-S40A/G2-S40B with every
recommended decision and proposed budget below. Keep40A independently
shippable;40B policy lock is mandatory before RED tests or runtime edits.
Publication and later-slice gates remain held. The tables retain the reviewed
proposal details as the execution contract, not new open questions.

Owner seq-430 amends40B to active-only CPV grouping, an at-least-one
reachable-class declaration rule and truthful public vector traversal status.
The amended ADR107/40B contract supersedes the original table where noted;
40A scope and both budgets remain unchanged.

## Owner rulings — all recommendations approved

| ID | Open decision | Recommendation |
| --- | --- | --- |
| G2-40A-SURFACE | New helper versus changing pack_context; MCP exposure | Separate shared Rust/Python/TS stateless helper and verified CE-source mapping adapter; no new governed engine verb or MCP tool. Existing MCP fetch output lacks an exact locator and may be clipped. |
| G2-40A-POLICY | Whole spans versus automatic clipping | Preserve order/duplicate arity; render a whole selected span or explicitly omit that slot, then try later slots. No silent compression. Approve50slots,64KiB maximum rendered output and the detailed bounded-input envelope. |
| G2-40B-SEMANTICS | Row limit, group identity, missing values, invalid keys and CE order | Rows remain the limit; default1row/group, configurable1..100. Namespace by scope/entity class/typed scalar, not kind; missing values are singletons. Require at least one reachable filterable declaration; other classes are missing singletons. Preserve tagged types and CE-head-before-RRF-tail order. |
| G2-40B-BINDING | Reusable frozen eligibility versus query-bound token redesign | Preserve existing frozen context reuse. Put collapse in each request and stored continuation; options cannot be replaced during replay. No new authenticated query-bound artifact. |
| G2-40B-GRAPH | Whether grouping must also support graph traversal now | Explicitly refuse collapse with GraphArm/search_expand in .37. Lexical/vector/hybrid+CE and frozen/evidence/MCP equivalents are included; graph needs a separate bounded design. |
| G2-S40A / G2-S40B | Authorize either/both concrete contracts and budgets | Approve independently, with the finite policy/stop rules below and in each contract. 40B must not stall40A. |

Technical correctness choices do not need individual preference rulings: exact
UTF-8 source maps, no new authorization claim from a pure helper, fail-closed
unmappable CE spans, typed snapshot lookup for numeric grouping, streaming before
unbounded intermediates, child identity through fusion, bounded caches and
truthful exhaustion are required by the proposed contracts.

## Approved budgets

| Budget | [40A contract](../slice-40/40a-contract.md) | [40B contract](../slice-40/40b-contract.md) |
| --- | --- | --- |
| Engineering timebox | 3–5days /24–40hours | 64hours /8days; design checkpoint at16hours |
| CPU measurement campaign | <=15wall minutes, fixed mechanical cases | <=45wall minutes, <=500timed calls, fixed1k/10k skew/paired controls |
| Paid compute / GPU | $0 / none | $0 / none |
| Temporary campaign storage | <=512MiB | <=10GiB |
| Separate setup/build/verification | <=4elapsed CPU-host hours; one clean full verifier candidate | <=4elapsed CPU-host hours, including one45-minute full verifier allocation and30-minute CE/actual-low-core qualification |
| Input/runtime envelope | <=50slots; caller-selected1..65,536rendered bytes;8MiB canonical bodies +8MiB other evidence/CE text;256KiB identity input;512KiB map output;128MiB serialized bridge cap | 1024live candidate descriptors/group entries;1MiB canonical keys,4KiB/key;16MiB retained text/output;zero stale heap entries;100k vector slots +100k eligible rows per three lexical sources |
| CE budget | No model campaign needed | Existing max4windows /160total pairs; one frozen group-diverse CE pool, no refill |

All figures are approved execution/design limits, not measured performance. Timeboxes
are stop/report limits, not permission to narrow promised parity. Warmups,
fixture setup and campaign retries consume campaign time. Verification is
separate; spent10/20/30 budgets do not carry forward. Scope redesign or a spent
allowance returns with incomplete receipts, rather than automatic extension.

## Acceptance and risk

40A ships on mechanical correctness, without an attribution gain claim. It can
package previously resolved data but cannot authenticate caller-created values
or detect later erasure. CE mapping succeeds only with proven body/source byte
identity; derived artifacts may legitimately be unmappable.

40B is the larger integration risk: authoritative typed lookup, pre-cap streaming
and MCP paging must all obey one finite policy. A retained/key budget does not
bound SQLite's internal scan/sort, model allocations or process RSS. Domain
traversal exhaustion and candidate pruning are separate; neither means global
exactness. Unsupported graph combinations fail explicitly. Active typed lookup
uses the indexed property table; historical lookup uses the exact canonical
row's typed properties/body under the same snapshot. Never infer an absent
historical key from the active-only cache. A deterministic survivor/eviction and
RRF-rank policy must pass the16-hour design checkpoint before RED/reference
fixtures are authored; do not silently drop numeric/frozen support.

71.2/111.5ms remain only the approved short1k control ceilings. Proposed disabled
control regression guard is<=2% paired p95, with uncertainty reported. Grouped
latency/RSS are measured diagnostics; broader absolute ceilings return with
receipts for review. No new hard consumer SLO is assumed.

Both parts require RED-first behavior/property/real-DB tests, in-slice SDK and
intentional MCP parity, reviewed API/ADR/pin deltas, owned native verification,
source-map/identity checks and independent code review. Full hardware/version/
engineering-document release alignment remains70. Publication remains held.

## Review and validation

Independent combined plan/design review and scoped Markdown/state validation
are recorded in [the review report](slice-40-review.md). This planning package
does not run models, benchmarks or the full workspace verifier. The release
state now records Slice40 IN_PROGRESS, with40B implementation held until its
independent policy lock passes.
