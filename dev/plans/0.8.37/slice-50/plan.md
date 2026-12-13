---
title: FathomDB 0.8.37 Slice 50 compatible precomputed query input
status: PROPOSED
target_release: 0.8.37
date: 2026-12-13
---

# Slice 50 — supported-profile queries without an embedding provider

## Authority, dependencies and Slice Prep

R2/seq-421 authorizes only compatible query input against existing supported
stored profiles; optional CE is separate. Slice 50 depends on closed Slice 10,
not Slices 20/30/40. This plan is a concrete draft awaiting its plan/design gate;
it does not commission product code by itself. Follow the [master](../plan.md),
[cpu audit](../research/cpu-audit.md), cross-cutting checklist and accepted
`ADR-0.8.28-vector-compatibility-open-policy.md`.

Goal: an ordinary store opened with `EmbedderChoice::None` can search its current
supported packed vectors using a compatible caller-supplied query vector without
loading/downloading an embedding model. Non-goals: arbitrary external-model
registration/ingestion/vector writes, caller provider injection, loaded QueryOnly,
new profile enrollment, numeric provenance attestation, dense backlog completion,
rebuild/recovery redesign, native runtime distribution or new schema.

## Draft needs, requirements and acceptance

| Need and requirement | Acceptance evidence |
| --- | --- |
| N37-THIN / R37-THIN-QUERY: compatible dense query input without provider | Query supplied from the supported provider before close gives the same eligible results/ranking after reopen with None; zero embedding calls/model loads/downloads |
| R37-THIN-VALIDATE: fail closed at the query boundary | Wrong dimension/profile, nonfinite components, zero norm, invalid declared representation or normalization, malformed profile/mean and stale binding reject before scan; no text fallback disguised as dense success |
| R37-THIN-STATE: query input cannot enroll or mutate a profile | Profile/mean/reference records, canonical data, write boundary and projection queue remain unchanged by successful/refused query; an existing backlog remains truthfully blocked |
| R37-THIN-FROZEN: preserve source/scope/view and freeze the input | Frozen/evidence calls authenticate query-vector digest and exact profile/mean interpretation; changed vector/profile/options or stale read state refuse without leaking content |

## ADR and ceremony check before RED

Draft a narrow additive amendment to
`dev/adr/ADR-0.8.28-vector-compatibility-open-policy.md`; register the accepted
amendment in the ADR index. Preserve Default/None admission, TC-68 marker/cache
cadence and the existing refusal taxonomy. State explicitly that profile identity
is **compatibility metadata, not cryptographic provenance** of external computation.
The current no-provider numerical-probe skip does not certify a supplied vector;
query-specific validation closes the new boundary rather than declaring skipped
open-time probes passed.

Standard ceremony remains valid for an additive query route reusing the existing
scanner and libraries. Confirm that the exact design adds no native runtime,
model execution requirement, schema change or admission/security redesign. If it
does, stop and reclassify that changed scope; do not silently weaken the ADR or
invoke Full merely because a Rust `&[f32]` input exists.

## Query representation and numerical contract

Lock the public request and exact pin delta before RED. Keep identity out of
vector configs: a query descriptor selects a supported **stored** profile and
checks its actual name/revision/dimension, rather than setting a new identity.
Only the currently supported profile cohort is admissible; unknown historical
profiles may remain inspectable but are not made searchable by supplying a label.

The proposed representation is an **uncentered L2-normalized f32 vector**, the
same representation produced by the compatible provider. Validate dimension,
finite values and positive norm using bounded arithmetic. The numerical tolerance
for already-normalized input must be specified in the design and parity tests;
recommend a bounded f64 norm check, with no silent renormalization or caller-side
centering. A different normalization policy needs explicit review because even
small rescaling can change signs relative to the pinned mean.

Structural validation cannot generally prove how an external vector was computed.
A caller-supplied centered-and-renormalized vector can satisfy every shape/norm
check. Reject invalid declared representation, norm, profile and mean binding;
actual uncentered/model provenance remains the caller’s responsibility. Tests
must not claim to detect mathematically indistinguishable wrong-centering input.

Preserve the current Path A split: f32 distances use the uncentered vector; binary
quantization alone applies the actual stored `mean_vec` under existing profile
rules. Validate mean dimension/finiteness and required pin state; never synthesize,
replace, recompute or double-subtract the mean. A supplied query must not execute
first-enrollment probes or write compatibility references.

Optional CE requires separate query text and explicit rerank settings; it may load
a reranker and incur inference even though no embedding weights load. Document
this cost and error boundary. Keep provider-free dense-only queries ML-free.

## Architecture and authenticated binding

Add a small validated query-input seam before ordinary search dispatch and reuse
`search/vector_arm.rs` and `PackedVectorStore` eligibility/scoring. Do not build a
parallel retrieval engine or bypass historical dense-incomplete/source barriers.
Choose one shared validated representation used by ordinary, frozen and evidence
search. Bind the canonical f32 bytes/digest, selected profile metadata and stored
mean interpretation into the authenticated result-affecting request binding.

`FrozenReadContextV1` currently authenticates database read state and generic
eligibility, not an arbitrary vector. The design must identify the precise
request-token/fingerprint extension and generic-context reuse semantics; merely
adding an echoed hash field does not authenticate the query. Preserve existing
ordinary frozen-token stability and refusal limits. Bind any MCP continuation to
the complete vector request without exposing model data in errors.

## TDD implementation and verification

1. Capture the compatible built-in provider query vector before closing an
   existing `.36` test store. Keep that vector and full profile metadata as test
   input; do not generate relevance gold from the new route.
2. Stage RED real-DB equality tests for ordinary/frozen/evidence queries reopened
   with None, existing mean-pinned and legitimate uncentered configurations,
   scoped/historical/inactive/source-dependency exclusions, and all requested
   SDK mirrors. Assert zero dispatch/model/download calls using existing
   observability/test seams, not a mocked database.
3. Stage refusals for dimension, NaN/Inf, zero vector, wrong profile/revision,
   malformed mean, unsupported historical profile, stale vector/profile digest,
   float-byte changes, and invalid declared representation/normalization metadata. Assert no scan or
   durable mutation on invalid query. Snapshot profile/reference/queue/write
   state before and after; preserve legitimate preexisting backlog status.
4. Add property tests for request codecs, canonical f32/digest round trips,
   unknown fields and cross-language numeric boundaries. Ensure `-0.0` and
   repeated serialization have an explicit canonical binding rule.
5. Update the facade/Rust SDK, Python/native stub, TypeScript/napi, intentional
   MCP controls, errors if needed, shared search/open/graph-evidence contracts,
   `dev/interfaces/wire.md` and language deltas in this slice. Review the exact
   governed pin delta; do not defer parity to qualification.
6. Independently review plan/design/code; run affected crate/unit/real-DB/SDK
   tests, surface/pin/generated-doc guards, module boundaries, required full
   product verification, and low-core concurrency tests for frozen changes.
   Run all-features/GPU checks only on capable executors and report gaps honestly.

## Bounded pilot and handback

Freeze any performance manifest after design with finite corpus/query/sample,
source/native/profile/mean/assets and affinity locks. `$0`; no new downloads,
provider experiments or use of Slice 10's spent budget. Benchmark provider-free
memory and complete query latency separately from optional CE. Observed peaks
are not memory guarantees; design scratch bounds and current baseline caps must
be reconciled before treatment claims. No independent quality claim is required
to establish supported-route equality.

Close with ADR/interface decisions, exact supported profiles/normalization and
binding rules, zero-dispatch/no-mutation evidence, SDK parity, actual test exits
and any unsupported combinations. Update state and generated views. Do not claim
None-mode repairs or numerically authenticates the existing dense store.
