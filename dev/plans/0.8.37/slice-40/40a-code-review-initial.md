---
title: Slice 40A initial independent code review
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40A final code/design review

**REQUEST_CHANGES — two P2 findings. No P0/P1 findings.**

Independent read-only review of the staged45-file snapshot, plus the subsequent
two reported-module policy entries, in
`/home/coreyt/.codex/worktrees/s40a/fathomdb` against0b42a3598. Latest staged
binary-diff SHA-256 observed is
`944ac34c7f13947673ab82005af6dee3ba2639526efe3accc71dd91c4f5541ec`.
Also reviewed the coordinator's three pending progress/memory documents. No
builds, tests, models, benchmarks or repository edits by this reviewer.

## P2 — malformed nested host values escape the documented typed boundary

The new public functions promise InvalidArgument for malformed input, but both
SDK adapters access nested values before validating their carrier shape.
Python `_resolved` dereferences `projection_origin.artifact_class`, mapping
dereferences `hit.id` and winner fields, and pack enumerates inputs without an
iterability guard. Corresponding plain malformed values produce AttributeError
or TypeError rather than InvalidArgumentError. TypeScript similarly dereferences
projectionOrigin, hit.id and winnerSpan members without validating their nested
object shape. Static annotations/dataclass construction do not enforce these
runtime constraints for caller-created data. Python's math.isfinite on an
arbitrarily large integer can also raise OverflowError before typed refusal.

Required fix: validate the necessary nested carriers/fields and input iterable
before dereference, returning the existing InvalidArgumentError. Add negative
cases for a non-iterable Python input, missing/null projection origin, malformed
hit ID and winner carrier in both languages. Do not broadly swallow arbitrary
exceptions thrown by user iterators/getters. Keep the single native error family
and exact source/authority checks unchanged.

## P2 — smaller decoded byte admission occurs after avoidable owned copies

Python `_Admission.add` calls `value.encode('utf-8')` before checking the byte
total. A string under the character-length guard can allocate several times the
8MiB body allowance before refusal; duplicates/previous slots can also exhaust
the aggregate before another full encoding allocation. Native codec
`bounded_string` first performs `String::deserialize`, then checks8MiB/256KiB;
aggregate admission occurs only after a complete Input is decoded. A raw JSON
field below the128MiB transport limit can therefore be copied in full before
its much smaller native decoded admission rejects it. Hashing is correctly
after admission, but these extra copies precede the promised byte preflight.
Additionally, observation.status is forwarded without a closed-enum/size check
or byte charge in either SDK. A caller-created huge string/object can reach
JSON serialization outside every smaller admission counter, before the
post-serialization128MiB transport check. This is an actual unbounded extra
wire-copy path, not just a process-RSS inference from the bounded core.

Required fix: count UTF-8 and decoded field/aggregate admission before the
extra owned copy, including escaped JSON and prior admitted slots. A bounded
counting/preflight or seed/visitor design is suitable; no unbounded whole Value
tree is needed. Keep raw transport admission before decoding. Add targeted
multibyte and native oversized-field/aggregate cases proving early rejection,
not merely eventual error. Also preserve the512KiB map-output limit without
requiring an oversized serialized temporary (a bounded counting writer suffices).
Validate status against the existing five-value enum before serialization.
Do not weaken the accepted admission wording into an RSS promise or drop caps.

## Reviewed correct behavior and governance

The Rust packer validates all slots before rendering, including later omissions;
checks source hash/locator/exact evidence text; preserves original UTF-8 bytes,
whole-span skip/continue, duplicate arity, label gaps, framing-inclusive budgets
and exact source/rendered maps. The CE adapter joins public ID/index and
sidecar/resolved revision, verifies exact body hash and substring equality, and
does not decode record_version as provenance or invent authority. Fallback and
derived mismatches stay unmappable with no substituted whole-source selection.

Tests contain independent expected literals, meaningful Unicode properties and
real frozen-resolution/derived/foreign/erasure flows; no database mocks or
generated ranking/source goldens were found. Existing context-pack code and
ungrouped engine routes are unchanged. Focused passes do not claim a full gate.

Independently checked governance data: all prior operation rows remain identical;
exactly two package operations/four spellings yield63live/105signed. Core5,
runtime2/recovery5 and facade55 remain unchanged. The signed SHA and Git blob
match the allowlist bytes. All previous Python registry rows/native stub digest
remain intact; exactly31 named declarations describe five values/two functions,
and the boundary test reverses only the exact two appended private bridge stubs.
The two module-policy additions are reported modules, not rule exemptions.
Needs/REQ/AC/tests/traceability and MCP's intentional exclusion are documented
in-slice. No EARP config/runner or new Engine operation is introduced.

Coordinator progress metadata is truthful: neither40 part is integrated/closed
or fully qualified, current scoped work and isolated writers are identified,
and the first dirty native hash is expressly an observation because untracked
runtime files were absent from its diff digest. The product-generic memory
correction is sound. Fresh committed source-bound setup/nonce and the required
full verifier remain future gates; no campaign/quality/publication claim is made.
