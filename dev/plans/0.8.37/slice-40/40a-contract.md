---
title: Slice 40A Gate 2 evidence packaging contract
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 40A — stateless exact evidence packaging

## Authority, goals and dependencies

**G2-S40A APPROVED** at dev/steward/steward-ledger.jsonl seq-429. Gate1seq-419 approves a
mechanically gated helper; this document proposes its concrete surface, policy
and budgets. Slice20 is complete locally on `e485ed071`; 40B does not block 40A.
Follow the [canonical workflow](../../prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md)
with Standard ceremony, RED-first implementation and independent diff review.

Deliver exact, budgeted source excerpts with an immutable identity/source map.
Answer synthesis, compression, attribution/grounding improvement claims, a new
governed engine operation and provenance mutation are excluded. Claims belong
to Slice60. A mechanical pass can close 40A independently.

## Concrete public surface and semantics

Add one standalone Rust SDK helper, proposed `pack_evidence`, Python
`pack_evidence` and TypeScript `packEvidence`, with shared Rust implementation.
Proposed value types are `EvidencePackInput`, `EvidencePackOptions`,
`EvidencePack`, and `EvidencePackEntry`; exact owner/module names are frozen in
the reviewed API diff before RED. Existing `pack_context` remains unchanged:
it budgets Unicode scalars and excludes framing; it is not a source-map API.

Input is an ordered bounded sequence of opaque evidence references paired with
caller-supplied `ResolvedEvidenceV1` values. An optional selection is a half-open
**canonical-source UTF-8 byte range contained in that resolved locator**. Ordinary
search bodies, snippets and shortened MCP fetch records are not resolved inputs.

- Preserve input order and duplicate arity. Assign labels by original slot
  (`e1`, `e2`, …), so omissions leave label gaps. Do not merge revisions/locators.
- Render each accepted item as `[eN]\n` followed by its unchanged source excerpt;
  join emitted blocks with `\n\n`, with no trailing separator. Framing is
  presentation, not source. Never interpolate untrusted identity strings.
- Render the complete selected span or omit that slot with `budget_exceeded`;
  continue to later slots. No automatic prefix clipping, normalization, escaping
  of source bytes, ellipses or role-based compression. Empty selections are
  omitted with `empty_span`; empty input returns empty text and an empty map.
- Return exact `bytes_used`, text, and one positional entry per input slot.
  Emitted entries carry label, input index, opaque ref, artifact revision,
  source/version/revision IDs, canonical-source hash, canonical-source byte
  range and rendered excerpt byte range. Omitted entries carry the input index
  and reason, with no claim that text was emitted. Duplicate entries remain
  separate. Source text containing fake labels is inert: consumers use the map.
- Structural inconsistency (hash, locator, evidence_text, invalid UTF-8 boundary,
  range outside locator, malformed/oversized input) refuses the whole pure call
  using the existing SDK invalid-argument boundary. Budget/empty omissions are
  ordinary positional outcomes. No new governed error family is commissioned.

The helper has no engine handle. It **cannot authenticate opaque refs, establish
caller-constructed values are genuine, or detect later erasure/revocation**.
Resolve using the existing authorized current/frozen resolver before packing;
only successful resolver slots enter the helper. Validate source hash and that
`evidence_text` equals the canonical locator extraction. These checks establish
structural consistency, not new authority. Refused resolver inputs retain their
existing nondisclosing per-slot behavior and never become rendered content.

## CE-winning span adapter

Provide a small shared, stateless mapping adapter, proposed
`map_ce_winner_to_evidence`, with Python/TS parity. Its result is a canonical
selection or an explicit `unmappable` reason; it never silently substitutes a
whole source span. It joins the returned hit, measured CE observation, evidence
sidecar and resolved artifact using result index, record identity and revision.

Check `CeWinnerSpan.body_sha256` against the exact hit body. Translate offsets
only when that body is byte-identical to resolved `evidence_text` (or the whole
canonical source under a WholeBody locator), then verify the translated source
slice byte-for-byte. CE offsets refer to the **scored artifact body**; derived
facts may differ from their source. `record_version` is snapshot-local and is
not `artifact_revision_id`. Never search heuristically for a similar substring.
Missing/fallback/unavailable winners and mismatches are unmappable. A caller may
separately select the existing resolved locator, explicitly giving up the
CE-winner claim. Do not expand 40A into a new artifact-provenance mechanism.

## Approved fixed resource envelope

| Resource | Proposed admission / stop |
| --- | --- |
| Input slots | 0–50, checked before materializing an unbounded iterable |
| Rendered bytes | Required caller budget 1–65,536; includes labels/newlines/separators |
| Aggregate canonical source bodies | 8MiB, counting each supplied slot, including duplicates |
| Other supplied evidence / CE body text | 8MiB combined; validate against source before retaining copies |
| Returned machine source-map metadata | At most512KiB, separate from rendered bytes |
| Aggregate opaque refs and identity metadata | 256KiB UTF-8 input; existing individual ref limit also applies |
| Native bridge admission | Bounded collection and decoded payload; check sizes before extra clones/hash work; 128MiB serialized transport cap accommodates worst-case JSON escaping; decoded bodies/metadata retain their smaller caps |
| Mechanical campaign | At most 15 wall minutes, CPU only, $0, no model downloads/GPU/quality cohort |
| Receipt storage | At most 512MiB under ignored data/ or /tmp; tracked paths, hashes and concise receipts |
| Engineering forecast | 3–5 days; stop for scope review if a new engine verb or provenance mutation appears |

Metadata remains machine data outside rendered text. Callers rendering that
metadata into a prompt must budget it too. Native input admission is part of
acceptance; a Rust check after an unbounded Python/JSON copy is insufficient.
Byte caps do not claim a process RSS ceiling or constant runtime on arbitrary
caller-owned inputs. No new compression/format matrix is proposed.

## Needs, acceptance and RED-first verification

| Need → requirement → acceptance | Required witness |
| --- | --- |
| N37-EVIDENCE → R37-EVIDENCE → AC37-EVIDENCE-MAP | Every emitted excerpt equals its canonical source slice and rendered slice; all identity fields round-trip without loss |
| N37-EVIDENCE → R37-EVIDENCE-BUDGET → AC37-EVIDENCE-BUDGET | Exact full-rendered UTF-8 cap, positional omissions, fixed input/metadata admission |
| N37-EVIDENCE → R37-EVIDENCE-AUTH → AC37-EVIDENCE-RESOLVE | Real-DB resolver refusals stay nondisclosing; helper makes no authorization claim |
| N37-EVIDENCE → R37-EVIDENCE-CE → AC37-EVIDENCE-CE-MAP | Verified byte-identical CE mapping succeeds; derived body/revision/hash mismatch reports unmappable |

Before implementation, stage human-derived failing cases shared across SDKs;
use property tests for Unicode source/rendered round trips, byte budgets,
determinism, duplicate arity and bounded metadata. Include 0/1/50/51 inputs,
combining marks/emoji, invalid boundaries, stale hashes, invalid locators,
framing-only overflow, oversize-first/fit-later, empty spans, malicious labels,
TS decimal-string u64 offsets and unsafe numeric/surrogate refusal. Tests encode
these agreed contracts; do not regenerate goldens to fit an implementation.

Use real databases for current/frozen resolver flows, foreign scope, erasure,
supersession, derived artifacts and duplicate refs. CE mapping fixtures use
explicit measured observations and real resolved source identities, with
separate fallback/unavailable and mismatch cases; no model campaign is needed.

Affected Rust/helper/property/real-DB tests, Python pytest/Ruff/Pyright and TS
build/typecheck/conformance must run with checkout-owned native bindings. Run
`scripts/check-sdk-surface-parity.py`, `scripts/check-governed-surface-pin.sh`,
public-doc truth/freshness, Markdown/state and module-boundary checks. Update
shared graph-evidence/search helper contracts and language deltas in-slice.
Register the exact additive value/function export delta and any required ADR
before code; no automatic pin exemption or deferred parity to Slice70.

**Intentional MCP boundary:** no new tool or implicit packaging mode. Existing
fetch responses omit the locator and may truncate text; document that they are
unsuitable as exact helper input. SDK consumers resolve and package locally.

## Execution and closure budget

Propose up to **4 elapsed CPU-host hours** for owned native setup/build and
required affected/full source verification, separate from the 15-minute
mechanical campaign; at most one clean full verifier candidate. Targeted fixes
follow the repo two-attempt discipline. Use a new independent read-only code
review and verify the actual wheel/native receipt, not an older installed module.
Stop and report an incomplete gate at the cap; no automatic extension or weaker
oracle. This is a planning estimate, not approval to run any campaign now.

Freeze a prospective mechanical manifest before the optional campaign: source
SHA/diff, inputs, native hashes, fixed cases/iterations, baseline, admission
counters and receipt paths. No performance or attribution claim follows from
mechanical source-map correctness. Record passing actual test IDs and the
review/verification evidence before closing 40A; update canonical needs,
requirements/acceptance/traceability and affected design/interface owners in the
same slice. Full release/hardware qualification and publication remain separate.
