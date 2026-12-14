---
title: Slice 40A independent surface review
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40A pre-RED surface-lock review

**APPROVE — no P0, P1 or P2 findings.**

Independent read-only review of `/tmp/fathomdb-037-s40a-surface-lock.md`, the
approved40A contract and existing source/conformance patterns in
`/home/coreyt/.codex/worktrees/s40a/fathomdb`. No runtime/tests are changed in
that checkout; this reviewer ran no builds, tests or models and made no tracked
edits. Explicit seq429 owner approval governs the older proposed-document copy.

## Scope and governance

The two standalone functions implement the authorized packer and CE mapping
adapter. Existing `pack_context` is a governed package operation in the parity
manifest; standalone does not mean ungoverned. The exact two-operation/four-name
delta therefore correctly changes live operations61→63 and signed members
101→105. This is within the approved helper/adapter scope and required reviewed
pin delta, without a new Engine method or permission exemption. Core5,
runtime2, recovery5 and curated facade55 remain unchanged. Five SDK value types
and two private native JSON bridges are proportionate to that surface.

Register the exact reviewed operation/type/function/stub additions and current
signed SHA/blob pin in-slice. Preserve historical Python baseline rows/digest;
private bridge normalization and additive declarations must be exact reviewed
deltas, not regenerated goldens or broad exemptions. EARP's existing bounded
EngineConfig/search-signature catalog and closed campaign config do not need
new admission merely because standalone helpers exist. No new campaign/schema
or search request field is authorized here.

## Contracts and admission

The packer's whole-span/continue-later behavior, positional labels/duplicate
arity, framing-inclusive byte budget, empty input/spans, separate machine map
and whole-call structural refusal match the approved contract. Resource caps
cover bounded iteration, decoded bodies/identity, output map and raw bridge
transport. Preflight occurs before wire-copy/clone/hash work; unrelated caller
properties/dependencies/explanations are not copied. Those caps make no process
RSS or arbitrary-input runtime promise.

The mapping adapter's body hash, index/ID/sidecar revision, resolved-source
consistency and exact-byte composition checks are appropriate structural gates.
Its explicit unmappable outcomes never substitute a larger source span.
Snapshot-local record_version is not treated as an artifact revision. Neither
function authenticates caller-created data or detects later revocation/erasure.
MCP remains intentionally unexposed and shortened fetch output is unsuitable.

The numeric contract is coherent: Rust source coordinates are u64, new Python
output coordinates are integers, and TS/native-JSON source coordinates are
canonical decimal strings. Existing Python SourceLocator input fields are also
decimal strings, so adapters must perform explicit checked conversion rather
than silently pass new integer outputs as existing locator dictionaries.
Preserve valid zero-based indices/source/rendered offsets and empty-output
counts; positive-budget rejection applies to the required1..65536 budget.
Boolean/fractional/unsafe numeric values, invalid decimal u64 strings, lone
surrogates, unknown fields and invalid UTF-8 cuts must refuse as specified.

Approval permits the exact surface/governance contract to be recorded and its
human-derived RED cases staged. Actual implementation, codec/parity/pin changes,
owned native verification and independent final code review remain required;
no optional campaign, quality claim, later-slice work or publication follows
from this surface signoff.
