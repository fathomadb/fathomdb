---
title: Slice40B continuation implementation lock
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B exact physical continuation refinement

Accepted implementation design under G2-S40B and seq-430. The independent
[design review](40b-continuation-review.md) approves this refinement; actual RED
witnesses and code review still must prove it. This adds one documented passive
Rust value comparator, no Engine/namespace/package operation, exported value
type, CE route, mode or budget. ADR107 remains the policy owner.

## 1. Engine-owned identity witness

Add one private `#[serde(skip)] Option<[u8; 32]>` field to the existing
non-exhaustive `GroupingDiagnostics`. Only successful engine grouping can mint
Some; evidence routes additionally require the stronger proof below. Failed queries
return no successful receipt. Successful empty output with complete proof mints
the versioned empty-sequence witness. Deserialization leaves None. Caller-created or
decoded diagnostics cannot construct a witness; accepting caller bytes or a
public setter/constructor for it is forbidden.

Add a documented `#[doc(hidden)] pub fn same_grouped_sequence(&self, other: &Self)
-> bool` value comparator on this existing type. It returns true only for
Some/Some equal witnesses; None/None and Some/None return false. No digest accessor,
physical locator accessor or public witness type is added. RustSDK already
reexports this engine value directly. This method is a Rust public contract even
though doc-hidden; it is not an Engine verb or an additional governed operation.

Use explicit Debug and public PartialEq/Eq implementations: Debug omits the field
entirely, and ordinary diagnostic equality compares only existing public fields.
Serialize/native/Python/TS/MCP JSON/text/trace omit witness bytes, presence and the
comparison result. Cloning an engine result preserves its private comparison
state, but the witness grants no authorization or eligibility.

Hash a domain-separated versioned encoding of final returned occurrence count,
then each occurrence in final post-CE/quota order: ordinal, actual scope UTF-8
bytes with length, physical class tag, and exact physical locator. Encode
canonical cursors as checked u64 and ownerless SQLite rowids as signed i64; these
are distinct class-tagged domains. No logical-ID/source/body/branch inference.
Use the authenticated descriptor/FusionHit and same-snapshot scope authority,
before arena removal/ownership loss in `collapse/query.rs::finish_ranked` and
before fusion/projected output conversion. Include repetitions and count/order;
never sort/deduplicate after ranking. Stream directly from the existing selected
slots, with fixed digest scratch; allocate no second physical-key vector. A
preliminary/fusion-order witness must not be mistaken for final output identity.

## 2. One canonical route and two server-owned commitments

For grouped MCP only, initial execution and every replay request the SAME actual
SDK route at engine row limit100. Canonical request binds store identity/name,
current scope-policy key, epoch, effective validity instant/view/filter/query,
collapse, all effective ranking knobs and explain settings, plus original frozen
handle/context when present. Page size/offset never changes the engine limit or
resets a quota. Preserve grouping in `tools.rs::SearchRun::from_result`.

Route identity is explicit:

- Ordinary Text uses existing `search_text_only`/TextSearchOptions: no CE controls.
- Ordinary Hybrid uses existing `search`/SearchOptions with graph disabled for
  collapse and unchanged effective CE behavior. Existing MCP observation/window
  refusal stays intact; do not request O8 at depth0 to obtain identity.
- Existing freeze/reuse uses `search_with_evidence` even when requested mode is
  Text. Replay that actual evidence route with the original context; constructor
  defaults graph=false and CE-depth0 remain. This refinement creates no new
  pure-lexical frozen promise or new graph/CE configuration.

Capture the COMPLETE `VisibilityStateV1` before and after initial execution and
replay: schema_version, database_id, generation, nonce, canonical_write_boundary,
projection_cursor. Require each pre/post value equals the stored original proof.
Also require unchanged store/epoch/scope-policy authority and existing frozen
authentication/partitioned eligibility. A visibility mismatch can conservatively
stale this continuation without declaring its frozen context globally invalid.

Cache the small engine-minted grouping value and a second, server-private stable
material commitment. Replay must pass `same_grouped_sequence` AND complete stable
material equality for the WHOLE original list before rendering any page. Compare
count/order/multiplicity; fresh records are then rendered by original position.
No ID joins, newer logical replacements, refill, new representatives, quota
reset or cached erased body is allowed. Missing/evicted original frozen authority
refuses under existing scope-private stale/not-found behavior.

Stable material uses a versioned typed length-prefixed streaming encoding. Bind
all emitted hit fields, full body bytes/hash+length, exact score/CE-score f64
bits, typed properties (deterministically ordered), source/revision identity,
grouping's existing public fields and stable degradation/fallback state. Bind
all positional sidecars used by rendering: CE statuses/version/spans if present,
evidence artifact/source revisions and original server-minted ref authority,
complete per-hit explanation fields, and snippet text/anchor/cut/scored_bytes/windows/spans/
highlight offsets. Validate sidecar arity/result_index before comparison.

For grouped `search_with_evidence`, ENRICH the existing physical32-byte witness
at the already-successful evidence mint boundary. Stream one versioned,
domain-separated HMAC under the current page-cursor key across: the physical
sequence digest, evidence-route tag, total count and each ordinal/result_index,
artifact revision, COMPLETE stable Payload and authenticated plaintext projection
generation. Include artifact_class/cursor/effective_valid_at; all six database,
context, artifact, source, locator and hash commitments; arm; contribution schema,
optional vector/text/graph ranks, fused/optional CE/blended/importance/confidence
f64 bits with option tags; graph-origin variant/edge/hop/seed and graph-edge
commitment. Grouped graph remains refused: unexpected graph origin is not ignored.
Exclude ONLY fresh generation_nonce/ciphertext, replacing those with the exact
valid generation string and its existence proof. Finalize Some only after all
fresh token encodes and stronger proof checks succeed. Evidence and non-evidence
witness domains differ; no second physical/payload vector or public digest accessor.

Retain original immutable ENGINE-MINTED token bytes/positions in a server-owned
authority commitment. No caller-token admission, old-token decoding, resolver
call, secondary source-body lookup or newly minted token substitution occurs in
continuation validation. Fresh same-route mint already loads and validates the
current source in its reader snapshot. After fresh keyed witness, stable material,
VisibilityState and original frozen-authority checks ALL match, discard fresh
nonce-bearing refs and return ORIGINAL refs with the validated fresh hit bodies.
Original raw token bytes stay bound to cache authority; cross-run material compares
stable evidence schema/positions/revisions, not randomized token text. Equal keyed
stable payload/generation makes the old canonical token's MAC/decryption semantics
valid under the current key without resolving its full source again.

Factor a small PRIVATE already-loaded-StoredEvidence authority validator shared
by resolver and witness publisher. Reuse the EXACT artifact eligibility predicate,
EvidenceNode and edge-class EvidenceGraph snapshot validation, current original
frozen-context authentication, scope/effective-time, key/database/context binding,
valid generation/existence and full source/lifecycle/provenance/dependency checks.
Use existing validators and borrowed verified-source/hash facts from mint; no body
clone/reload or new operation. Preserve existing resolver checkpoint/error ordering:
this composition is invoked at its current pre/subject/post checkpoints, not a
monolithic reordered validation. Mint uses it only for the additional witness
proof after its normal required validations, with the applicable EvidenceNode and
EvidenceGraph checks before AND after subject/sidecar construction on the SAME
reader transaction. SearchNoGraph alone is insufficient for the edge proof.

Failure behavior is explicit. Existing mint-required errors retain their current
SDK semantics. Additional stronger witness-only proof failure/unavailability
clears the evidence witness toNone ONLY; it must not newly reject otherwise valid
ordinary SDK grouped results or globally invalidate frozen authority. Never leave
a physical-only Some in an evidence result lacking the stronger proof. MCP requires
`grouping.same_grouped_sequence(&grouping)` for initial grouped-list admission;
absence refuses using existing state-drift/unavailable behavior. Replay None or
mismatch stales under existing scope-private errors. None/None never proves identity.
This is a snapshot-local validation argument, not immunity to a later write/key
rotation, arbitrary control-table corruption or a promise of frozen continuity.

Fix canonical engine snippet options on initial/replay: the same validated server
snippet byte/head limits, max_windows=1, highlights=true, and max_point_queries=100.
Freeze effective explain/telemetry extraction behavior with the canonical route.
For the evidence route use the existing deterministic fallback snippet path with
these same options where needed. Page highlights/hints/max_tokens are applied only
AFTER validation; they cannot affect ranking or canonical commitments. Exclude
correlation IDs, wall timings and page presentation from cross-run identity, not
stable score/explanation/snippet content. Fresh correlation metadata is not
silently paired with cached query attribution.

## 3. Bounds, semantics and minimal lock delta

Limits stay1MiB per entry,16MiB additional grouped state across the whole session,
256 handles PER(store,scope) bucket, and the shared16MiB request envelope. Charge
both32-byte digests, the witness Option/tag/alignment via actual struct size,
digest scratch, authority strings/sidecar tags and actual owned capacities.
No additional16MiB staging allowance. Use one shared allocation/reservation with
lifetime-aware accounting; eviction cannot release charge while an in-flight Arc
still owns it. Admission/eviction/drop remain atomic under session accounting.

This guards final returned physical identity and stable material. Managed writes
must advance existing relevant visibility state; raw ownerless FTS rowid swaps
can instead be detected by the witness even with unchanged visibility/public
material. It is not a blanket raw-SQL tamper/control-table integrity guarantee,
a proof of all intermediate writes, global exact grouping or snapshot continuity.
Preserve `continuation_exact=false` and existing frozen-context semantics.

Before core RED: amend ADR107 §§8–9 and40B surface lock to name this private
carrier/public value comparator and exact replay algorithm; clarify affected
RustSDK/MCP/interface contracts, private `SearchRun`/session types, export/serde/
Debug/equality behavior and budget ledger. Observer/pin expectations add ZERO
operations/types/spellings; four approved facade values remain the only B type
delta. Do not edit A helpers or its operation pin. Independent read-only approval
of this refinement precedes continuation/core seam RED; a later isolated binding writer still
requires coordinator commission.

## 4. Required RED witnesses and scoped verification

- Real DB stable multi-page prefixes equal the original fixed100 order; page
  size/highlight/hint changes neither rerank nor reset quotas. Missing canonical
  node/edge or ownerless identity refuses instead of substituting logical twins.
- Real DB canonical-node/edge/ownerless rows with identical public fields stay
  distinct. Replace ownerless rowid while retaining public material/visibility:
  internal sequence comparison must refuse. Order/multiplicity changes refuse.
- Changed body, score, evidence revision/ref authority, explanation or snippet
  sidecar refuses. Randomly reminted otherwise-identical refs pass and ORIGINAL
  refs remain rendered. No resolver/old-ref decode/extra body lookup occurs.
- Key rotation, old-generation deletion/change, artifact-filter drift and
  EvidenceNode/edge EvidenceGraph partition drift refuse or produce witnessNone.
  Extra proof failure leaves ordinary SDK grouped success/required-error semantics
  intact; MCP initial/replay refuses. No physical-only fallback proof is accepted.
- A17MiB canonical source behind a short claim refuses BEFORE owned source copy;
  same-reader reservation/mint and actual simultaneous source-cache, validation,
  properties/metadata/token/output/hash scratch stay within shared16MiB. Existing
  cache capacity or after-copy checks are not proof. Resolver checkpoint/error
  ordering and ordinary SDK authorization regressions are explicit controls.
- Managed write/erase/projection and epoch/scope changes stale conservatively.
  Unchanged frozen replay authenticates original authority; missing/evicted
  authority refuses without invalidating an otherwise valid context globally.
- Serde round-trip erases the witness: decoded/decoded and minted/decoded compare
  false despite ordinary diagnostic equality. Debug/native/MCP serializers expose
  no field/bytes/presence/comparison result. Clone/minted compares true.
- Property witnesses cover count/order/class/scope/locator distinction and
  canonical material encoding; signed ownerless rowids and cursor classes cannot
  collide. Ledger tests cover byte-limit refusal, shared Arc lifetime and eviction.

Run targeted engine/SDK/MCP real-DB/property/serde/Debug and surface-observer tests,
then the normal independently commissioned qualification. This document runs or
authorizes no implementation, model, campaign or A verification command.
