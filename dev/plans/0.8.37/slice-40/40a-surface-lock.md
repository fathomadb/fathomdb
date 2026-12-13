---
title: Slice 40A reviewed concrete surface lock
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40A proposed concrete surface lock

Authority: owner approved G2-S40A at seq429; source base0b42a3598.
No implementation or RED tests have been written. This is the requested pre-RED review artifact.

## Additive application SDK surface

Two package functions, shared Rust engine implementation, **no new Engine method**:

- Rust `pack_evidence(inputs: &[EvidencePackInput], options: &EvidencePackOptions) -> fathomdb_sdk::Result<EvidencePack>`.
- Python `pack_evidence(inputs: Iterable[EvidencePackInput], options: EvidencePackOptions) -> EvidencePack`.
- TypeScript `packEvidence(inputs: readonly EvidencePackInput[], options: EvidencePackOptions): EvidencePack`.
- Rust `map_ce_winner_to_evidence(hit: &SearchHit, observation: &CeHitObservation, sidecar: &EvidenceSidecarEntryV1, resolved: &ResolvedEvidenceV1) -> fathomdb_sdk::Result<CeEvidenceMapping>`; Python same snake_case and dataclasses; TypeScript camelCase.

Five newly exported value types in engine and application SDK, Python root, TS root:

1. `EvidencePackInput { evidence_ref: EvidenceRefV1, resolved: ResolvedEvidenceV1, selection: Option<SourceLocator> }`. Python uses str ref / existing SourceLocator TypedDict; TS existing locator union and ResolvedEvidenceV1. Selection defaults absent. WholeBody selection is accepted only if contained by resolved locator; source offsets always canonical source bytes.
2. `EvidencePackOptions { budget_bytes: u32 }`. Required field; no inferred byte budget/default.
3. `EvidencePack { text: String, bytes_used: u32, entries: Vec<EvidencePackEntry> }`.
4. `EvidencePackEntry`, closed enum/discriminated union tagged `status`: `emitted` with `input_index`, `label`, `evidence_ref`, `artifact_revision_id`, `source_id`, `source_version_id`, `source_revision_id`, `canonical_source_hash`, `source_start_byte: u64`, `source_end_byte: u64`, `rendered_start_byte: u32`, `rendered_end_byte: u32`; `budget_exceeded` or `empty_span` each carry only input_index. Python frozen dataclass with Literal status and optional emitted fields; shared native output owns valid combinations.
5. `CeEvidenceMapping`, closed enum/discriminated union: `mapped` with `source_start_byte: u64`, `source_end_byte: u64`; `unmappable` with a closed documented reason string: `winner_unavailable`, `identity_mismatch`, `body_hash_mismatch`, `body_mismatch`, `invalid_winner_span`. Python frozen dataclass mirrors union with optional fields; no fabricated source selection on refusal.

Output source u64 coordinates use **decimal strings** in TS and native JSON, integers in Python/Rust; rendered offsets and bounded counts are safe numeric values. All text outputs are valid UTF-8; Python lone surrogates and TS unpaired surrogates refuse InvalidArgument. Zero/negative/boolean/fractional/unsafe counts refuse across codecs. Unknown transport fields refuse.

Core module `fathomdb-engine/src/evidence_pack.rs` (private module, exports at engine root). SDK wrapper `standalone.rs`. Private shared JSON bridges `pack_evidence_json` and `map_ce_winner_to_evidence_json`, like existing context_pack bridges. PyO3/napi catch panics and map existing InvalidArgument; no new error class. Python `_sdk_evidence_pack.py`, TS `evidence-pack.ts` convert dataclasses/locator decimal strings. Existing pack_context unchanged. Facade currently does not reexport context pack; likewise **no new facade exports** or change to curated55-type pin.

## Admission and authority

0..50 slots checked before collecting Iterable; explicit1..65536 rendered bytes; canonical bodies8MiB aggregate (duplicates count); supplied evidence_text plus CE hit body8MiB; opaque refs+identity metadata256KiB; map output512KiB; serialized bridge128MiB before JSON decode, decoded limits preflight before further clone/hash work. Python/TS preflight checks metadata/body text before building a wire copy. Relevant identity metadata is exactly ref plus logical/artifact/source/version/revision/hash and CE record_id/version/entity_class; unrelated properties/dependency/explanation objects are not serialized or cloned by this stateless helper. Caller-owned input can already exceed limits; no process RSS promise.

Check all input structural consistency before rendering, including later omitted items: schema1; ref carrier1..2048bytes (not authentication); required identity strings nonempty and bounded; lowercase SHA256 syntax/digest of full canonical body; locator bounds and exact evidence_text equality; selection inside locator at UTF8 boundaries. All selected spans render whole or omit; slot labels are original index+1, unchanged source bytes, exact `[eN]\n` framing and `\n\n` inter-block join. Empty input empty. No output source metadata for omitted slots.

CE adapter checks structural resolved consistency and bounded input, then observation measured with winner plus finite raw/ce values; observation.result_index equals sidecar.result_index; record_id equals hit.id.to_prefixed(); sidecar artifact_revision_id equals resolved.artifact_revision_id; sidecar schema1; logical id and entity class agree where available. record_version stays opaque, not compared to revision and not decoded. Confirm winner body hash and valid body offsets, then require exact hit.body == resolved.evidence_text; compose source locator start+winner offsets with checked arithmetic and verify extracted substring. Match failure is explicit unmappable; malformed/oversize structural input refuses InvalidArgument. This does not authenticate the join, and cannot detect forged caller data, later revocation or post-resolution erasure. Never use a heuristic substring search.

## Conformance/governance delta for independent signoff

Although there is no new engine verb, existing package helpers **are** registered in the governed operation manifest. Proposed addition is2 live package operations and4 signed spellings:
`pack_evidence`, `packEvidence`, `map_ce_winner_to_evidence`, `mapCeWinnerToEvidence`.
Thus live operations61->63; signed allowlist101->105; core5/runtime2/recovery5 unchanged. Update allowlist+parity manifest+exact SHA/blob pin under owner's authorized scope. Update SDK compile pins; Python additive-surface registration (five types/two functions plus native two JSON bridges/stub hash), TS package operation/introspection assertions, shared interfaces and language deltas. No permission exemption; reviewer signs this exact delta before RED. Existing freeze/evidence/CE production requests and MCP tool schema unchanged. Intentional noMCPtool documented, shortened MCP fetch unsuitable input.

## Tests and verification (after review)

Stage RED behavior/property tests before core implementation, then SDK/native tests with owned bindings. Test exact Unicode source/rendered ranges; full frame budget; skips continuing; duplicate/arity;0/1/50/51; metadata/decoded/raw transport caps; invalid locators/hash/surrogates/unsafe integer codecs; CE success from real resolved source and explicit mismatches/fallback. Real-DB frozen/current, scope/erase/supersession/derived refusal cases preserve resolver authority; no model needed. Hand-derived expected literals encode approved contract, no generated golden output. Update requirements/AC/test plan/traceability with real test IDs. Root coordinates independent reviewer, integration and one full verifier within4hosthours; no full verifier launched autonomously. No optional mechanical campaign unless prospective committed manifest first.
