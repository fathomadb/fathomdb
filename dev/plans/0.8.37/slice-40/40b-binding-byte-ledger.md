---
title: Slice40B binding and output byte ledger
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice40B binding/output byte ledger — read-only implementation plan

Accepted implementation admission model, not a measured memory/RSS claim.
The independent [design review](40b-byte-ledger-review.md) approves the model;
pre-copy admission and overlapping lifetimes still require actual RED proof. Inspected B checkpoint949b8f80c plus its paused dirty source.
No repository/A edits, builds, tests or models. Existing16MiB grouped request
allowance covers simultaneously retained/hydrated data AND controlled output
staging; it is not16MiB anew for each layer. MCP and Python/TS are alternative
routes, not three stages that every request traverses.

## Actual seams and missing proof

- PyO3 `read_search.rs::PySearchResult::from_rust` consumes RustSearchResult but
  borrows its fields: hit body/id/kind/source/properties, explanation/snippets
  are cloned while original Rust result still exists. CE uses allocating
  `serde_json::to_string`. Generated get/get_all getters can clone native values;
  `PySearchHit.properties` builds a fresh dict. Python `_sdk_search.py` repeatedly
  accesses `result.results` for explanation and hit mapping, and has separate
  ordinary/frozen/text/projected constructors. `_sdk_ce.py` retains encoded JSON,
  json.loads DOM and typed result construction concurrently. Evidence wrappers
  nest this result plus cloned ref/revision entries.
- NAPI `read_search.rs::{SearchHit,SearchResult}::from_rust` similarly clones Rust
  strings/properties and CE JSON. Conversion then creates JS strings/objects.
  `search.ts::mapNativeSearchResult` reuses JS body string references, but builds
  new objects/arrays and decodes properties; direct text/projected constructors
  also require admission. `ce.ts` JSON.parse adds DOM/typed mapping. Do not count
  body assignment as a second JS text copy, or pretend Rust ownership is already
  gone while the native conversion still owns it.
- MCP `tools.rs::search_page` clones page snippet/identity/evidence metadata from
  live SearchRun. `shape_search_page` clones Hit/page/explanation each iteration;
  `render_search` allocates text and temporary quotes/replacements. `finish`
  constructs a serde Value DOM then allocates serialization just to measure it.
  `edge.rs::to_result` serializes again for checking and again for text content,
  retaining both structured content and its JSON text; the outer protocol frame
  escapes that text again. Token counting after these allocations is not a byte
  admission gate. A low max_tokens does not prove bounded earlier staging.
- Core arena/CE/source cache truly cease to count only when their owners drop.
  B's source preflight/ledger remains required through same-reader evidence mint.
  A returned Rust result still owns hits/snippets/explain/diagnostics/refs after
  core scratch drops; those bytes survive into bridge conversion. Core body
  multipliers alone do not establish any of the bridge/MCP peaks above.

## One phase accounting rule

For every phase require `retained_owned + planned_new + scratch <= 16MiB`, using
checked addition/multiplication BEFORE the planned allocation. Release charge
only after the actual owner drops; a returned/cloned/Arc-held value still counts.
Recompute from the retained result at a private boundary instead of adding a new
public Engine budget verb/field/type. Do not reset ownership by entering a crate.
If exact ownership cannot be established, charge the overlapping upper bound.

Define `R` as current Rust result owned payload/capacities and typed container
allowances; `N` as planned native wrapper copies, `G` as getter-created native
copies, `H` as host text/container allowance, and `J` as exact JSON-encoded bytes.
Count all bodies, property keys/values, IDs, source/ref/revision strings,
explanation, snippets, CE/grouping receipts and enclosing list/map slots. Include
String/Vec capacities and known Rust struct sizes; declare conservative bounded
container allowances rather than treating number of characters as heap bytes.

| Boundary | Admission before copies | Lifetime rule |
| --- | --- | --- |
| Reader hydration/mint | Existing arena/text/source ledger plus output still retained; source/ref/metadata pre-copy checks | Source/cache ledger lives through mint; no separate source16MiB allowance |
| Rust to native | Borrowed typed walker computes max of `R+N+J+scratch` and each later controlled host-mapping peak | Existing from_rust clones coexist with R; moving fields may reduce charges only when proven |
| PyO3 to Python | Pre-reserve `N+G+H+JSON-text+parsed-DOM+typed-sidecars+scratch` from the conversion plan | Cache native hits once in grouped mapping; avoid repeated results/id/property getters, release intermediate views/DOM at explicit points |
| NAPI to TS | Pre-reserve native payload still live + JS strings/objects + parsed JSON and mapped containers | Assigning an existing JS string reuses it; JSON.parse/new object/map allocations remain additional |
| Rust SDK to MCP | Before page clones, then before render/DOM/JSON/frame staging, count all owners of current run/page/cache tags | After whole-list proof, extract needed page/attribution tags and explicitly drop full run bodies before later wire staging where possible |

The bridge preflight must be fallible BEFORE `from_rust` cloning/serialization,
cover ALL grouped routes (including evidence nesting), and reserve the entire
normal SDK getter/mapping plan. Private converters may return existing typed
InvalidArgument for envelope overflow. No public budget selector is added.
For grouped Python use one shared mapping path/cached native hit list; update
manual constructors to use that path. Native admission reserves its projected
host peak in advance, so no extra exported budget carrier is required. Arbitrary
user retention/repeated direct private-native getter calls after return are not
an SDK-controlled request or a process-wide heap guarantee.

Representation allowances must be explicit in code/tests:

- Rust strings are UTF-8 capacity, not Unicode character count. For Python reserve
  up to4bytes per Unicode scalar plus a possible UTF-8 cache, terminator and known
  object/container construction allowances; do not assume ASCII compact storage.
  Getter-side Rust temporary strings and native cloned hit carriers count too.
- JS strings reserve2bytes per UTF-16 code unit (safe upper bound2x UTF-8 bytes)
  plus construction allowances, not UTF-8 byte length alone. Supplementary scalar
  pairs, BigInt property conversion and property/container counts are included.
- JSON count uses the ACTUAL serde serializer with a bounded count-only writer
  (no String/Vec/DOM output). Control characters can expand to6ASCII bytes per
  input byte; quotes/backslashes expand too. Count framing/separators/field names,
  then reserve exact capacity and serialize through a bounded writer. Never use
  to_string/to_vec/to_value to discover that the value is already too large.
- For CE/grouping private JSON, account encoded native string + host encoded
  representation + decoded DOM + final typed containers at their real overlap.
  Count schema-directed typed values/slots before encoding; no body JSON parser.
  Host-container allowances are a declared admission model for supported bindings,
  not a proof of allocator arenas, VM bookkeeping or total RSS.

For MCP, use a grouped-only count-first shaping/finish path: choose the kept prefix
using borrowed output views and exact counting before constructing owned output.
Keep fixed-list membership/quota semantics; shrinking a presentation page never
reranks/refills. Count final SearchOutput DOM ownership, rendered text/quote scratch,
inner serialized JSON and the OUTER CallToolResult/JSON-RPC framing including the
nested escaped text. Drop earlier iteration buffers before the next attempt;
preferably construct only the final page once.
Do not allocate an unrestricted DOM/string and apply max_tokens afterward.

### Owned stdio envelope clarification

The actual adapter CAN preflight its successful grouped response contribution
without a generic protocol rewrite. `edge.rs::dispatch` owns a borrowed-accessible
`RequestContext<RoleServer>`; pinned rmcp3.5.1 `service.rs:1208` exposes `context.id`.
RequestId is Number(i64) or String(Arc<str>), and Serialize borrows it. Count the
actual escaped ID with the count-only writer BEFORE running grouped output
construction; carry only its encoded length in private Ctx. A grouped continuation
also takes this path even though its arguments omit collapse. No ID string clone,
public field/knob or assumed universal ID-length bound is necessary.

For current pinned serialization let I be exact encoded-ID length and P be exact
CallToolResult encoded length, INCLUDING content text's JSON escaping and optional
structuredContent/resultType/isError. The complete successful stdio frame is
`F = I + P + 34`: jsonrpc/id/result object syntax plus final newline. Prefer count
of a borrowed response-shaped view, and protect the34byte framing shape with an
explicit serializer-equivalence test. ServerResult is an untagged union; older
protocol stripping of resultType only reduces a count that includes complete.

Owned stdio is the tuple of Tokio Stdin/Stdout (`main.rs`), converted into rmcp's
AsyncRwTransport/FramedWrite. Its codec serializes the typed message directly to
BytesMut then adds newline: no hidden whole-frame JSON String intermediate.
Tokio1.54.1 stdout DOES copy to a blocking Vec, at most min(F,2MiB) per write.
ContentBlock::text and CallToolResult::success move the prepared String/Value;
they do not independently clone their payload. The typed result remains live
while its frame is encoded, then is consumed; frame and stdout chunk overlap.

Smallest private admission model: retain the earlier page/DOM/text ownership
charges, reserve the exact frame bytes INCLUDING the NEW serialized ID copy, and
reserve stdout chunk bytes before allocating grouped output. Conservatively allow
`3F + 3*min(F,2MiB)` for owned transport construction/growth/copy staging in the
phase peak, alongside still-live tool ownership and small headers/scratch. This
covers current/new frame allocation and current/new stdout chunk growth rather
than mistaking each for a fresh16MiB allowance; it may be tightened only with
pinned-buffer lifetime/capacity proof. Existing unrelated ID storage and persistent
transport buffers are baseline, not a global heap SLO, but NEW serialized copies
of ID/content and attributable buffer growth are charged. Retained original
source/hit bodies may leave the phase only after actual drop.

If ID plus mandatory successful response cannot fit this reservation, return the
existing grouped tool argument/unavailable error BEFORE result rendering/copies;
never echo the ID into error text. The generic protocol must still echo that ID
in its error envelope: this does not claim to bound arbitrary prior input/error
storage or total process RSS. Foreign embedders' additional transport allocations
are outside the owned-stdio claim, not implicitly certified. Counted CallToolResult
contribution remains valid there; no global custom transport wrapper is proposed.

Qualification must establish actual P/frame serializer equivalence, control-heavy
IDs and nested content, numeric ID limits, exact-cap/cap+1 refusal before encoder,
and pinned BytesMut/Tokio growth/copy lifetimes. No message-size bound is inferred:
rmcp codec default max_length is usize::MAX. A future change to transport copying,
result metadata or serialization must invalidate/review this private admission
model. This is a concrete controlled-output plan, not a pass already observed.

## Required RED boundaries and scope assessment

1. Real DB grouped results below core hydration allowance but above bridge combined
   allowance: refuse BEFORE native clone/JSON encoder; prove boundary with test-only
   allocation/encoder-entry counters, not only a generic returned error.
2. Control-heavy U+0001, quotes/backslashes, ASCII, BMP/non-BMP and mixed Unicode
   bodies/IDs/property strings/receipts. Exact-cap, cap+1, checked overflow and many
   small metadata nodes; include escape-heavy MCP text nested in structured output.
3. Python repeated-getter regression witness and all manual/evidence routes; TS
   JSON.parse/property/BigInt and text/projected routes. Default collapse-absent
   paths and output contracts remain unchanged.
4. Source17MiB/short-hit pre-copy refusal, source-cache/output coexistence, and
   actual phase-release witnesses. A dropped arena does not excuse retained hits;
   native conversion does not imply its input strings were moved.
5. MCP low max_tokens with huge metadata refuses or shapes BEFORE allocation;
   full-list validation precedes page shortening. JSON DOM+text+outer frame, retry
   lifetimes, session Arc retention and cross-store1MiB/16MiB ledgers are covered.
6. Native/host plans encode the same public values and preserve strict parity/pins.
   Generated fixtures/oracles are not regenerated to fit altered output.

These are necessary output-admission seams within approved B scope, but none is
proved by existing core multipliers. New public budget metadata/Engine helpers,
a general body parser, independent per-layer16MiB caps, or a hard VM/RSS guarantee
would be new scope and must not be smuggled into this implementation. If the
private phase model cannot bound a supported mapping path before its copies,
record that precise implementation blocker before runtime commission.
