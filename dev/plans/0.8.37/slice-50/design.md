---
title: FathomDB 0.8.37 Slice 50 Design & Surface Lock
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Slice 50 Design & Surface Lock — Compatible Precomputed Query Input

This document locks the public surface, numerical/profile validation contract,
authenticated frozen/evidence/MCP bindings, cross-language parity plan, module
boundaries, and bounded `$0` verification manifest for Slice 50 prior to RED
test staging and product code edits. It satisfies the plan/design gate required
by [`plan.md`](plan.md) and `R2`/`seq-421`.

## 1. Scope, Ceremony Classification & Surface Pin Delta

- **Ceremony:** Standard ceremony confirmed. This slice is an additive query
  route that reuses existing `search/vector_arm.rs`, `packed_vector`, and
  `collapse::query` scanners. It adds zero native runtimes, zero model
  execution requirements, zero schema changes, and zero admission/security
  redesigns.
- **Governed Engine verbs (`src/conformance/governed-operation-parity.json`):**
  **`63` live canonical operations (`0` delta)**. `search`, `search_frozen`,
  and `search_with_evidence` remain the canonical operations across Rust SDK,
  Python, and TypeScript.
- **Governed surface pin (`src/conformance/governed-surface-allowlist.json` &
  `scripts/governed-surface-pin.json`):** **`105` allowlist spellings**, **`5`
  core**, **`5` recovery_denylist**, **`2` runtime_controls**,
  `pinned_at_commit_short: "468744b8f"` (**`0` byte delta**).
- **Error taxonomy (`dev/interfaces/contracts/errors.md`,
  `fathomdb-sdk/tests/surface.rs`):** **`49` shared error classes (`0` delta)**.
  Reuse existing `InvalidArgument`, `WriteValidation`, `FrozenRead`, `Evidence`,
  and `Storage`.
- **Rust facade type allowlist
  (`src/rust/crates/fathomdb/tests/governed_surface.rs::GOVERNED_SURFACE_ALLOWLIST`):**
  **`59 -> 61`** (additive DTOs only; zero change to `no_recovery_surface.rs`
  or `compile_fail` method-absence proofs; update `fathomdb/tests/reexports.rs`
  and `fathomdb-sdk/tests/surface.rs` to verify reexports, defaults, and
  signatures; keep all constructors/methods inside `impl` blocks rather than
  free `pub fn` helpers so `scripts/check-sdk-surface-parity.py` remains green
  with `0` pin delta):
  1. `QueryVectorRepresentation`: `#[non_exhaustive]`,
     `#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash, Serialize, Deserialize)]`:
     - `#[default] UncenteredNormalizedF32` with wire string
       `"uncentered_normalized_f32"`, `as_str(&self) -> &'static str`, and
       `from_str_opt(&str) -> Option<Self>`.
     - Single closed enum encoding both centering and normalization declarations.
  2. `QueryVectorInput`: `#[non_exhaustive]`,
     `#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]`,
     `#[serde(deny_unknown_fields)]`:
     - Fields: `pub profile: String`, `pub embedder_name: String`,
       `pub embedder_revision: String`, `pub dimension: u32`,
       `pub representation: QueryVectorRepresentation`, `pub values: Vec<f32>`.
     - Constructors/builders (`impl QueryVectorInput`):
       `QueryVectorInput::new(embedder_name, embedder_revision, dimension, values)`
       (defaults `profile = "default"`,
       `representation = QueryVectorRepresentation::UncenteredNormalizedF32`),
       `with_profile(...)`, `with_representation(...)`.
     - Identity remains a stored-profile selector/checker on the query request,
       never stored on vector projection configs (`ADR-0.6.0` row 11).
- **Additive options (all three Rust structs are already `#[non_exhaustive]`):**
  - `fathomdb_sdk::SearchOptions::query_vector: Option<QueryVectorInput>`
    (`default: None`)
  - `fathomdb_sdk::FrozenSearchOptions::query_vector: Option<QueryVectorInput>`
    (`default: None`)
  - `fathomdb_engine::EvidenceSearchRequestV1::query_vector: Option<QueryVectorInput>`
    (`default: None`) + `with_query_vector(mut self, query_vector: QueryVectorInput) -> Self`
  - Intentionally **not** added to `TextSearchOptions`,
    `ProjectedTextSearchOptions` (strictly lexical FTS), or
    `SearchExpandOptions` (outside Slice 50 scope).
- **Composition with Slice 40B `collapse` & `search_api.rs` routing:**
  - Thread `query_vector` through all `search_api.rs` short-circuit helpers
    (`search_frozen_with_ce_options` / `search_reranked_view_with_ce_options`
    must include `query_vector.is_none()` in their fast-path predicate or pass
    `query_vector` into `*_with_hints`, never dropping `query_vector` on
    non-CE / non-grouped calls).
  - In `search_api.rs` and `search/fusion_stage.rs::read_search_in_tx`, when
    `work.query_vector` is `Some(...)`, BOTH ordinary (`collapse: None`) and
    grouped/frozen (`collapse: Some(...)` / `is_frozen`) paths consume the
    validated `Option<&[f32]>` directly and **do not** overwrite it with
    `search_query_vector(&runtime.embed_dispatch, ...)` (while preserving text
    compile and view/CE/collapse validation).
  - Reconcile `slice30_observer::not_run("query_embedding_dispatch_wall",
    "precomputed_query_vector")` cleanly against `"frozen_reader_runtime"`, and
    keep `explanation.trace.embedder_id` consistent with the validated stored
    profile identity when `query_vector` executes without a runtime embedder.
- **Channel envelope bound (`reader_pool.rs`):** Carry `Option<Box<CanonicalQueryVector>>`
  inside `SearchReaderWork` so `size_of::<ReaderRequest>() <= 128` bytes remains
  satisfied.

## 2. Numerical & Stored-Profile Validation Contract

### 2.1 Single Admissible Cohort

Only the current default supported stored profile cohort is admissible:

- `profile == "default"`
- `name == DEFAULT_EMBEDDER_NAME` (`"fathomdb-bge-small-en-v1.5"`)
- `revision == DEFAULT_EMBEDDER_REVISION`
  (`"5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"`)
- `dimension == DEFAULT_EMBEDDER_DIMENSION` (`384`)

Unsupported historical stored profiles remain inspectable under
`EmbedderChoice::None` per `ADR-0.8.28`, but are rejected fail-closed with
`EngineError::InvalidArgument` before any vector scan even if the caller passes
a matching label.

### 2.2 Caller-Side Pre-Scan Validation & Error Precedence

1. **Frozen & Evidence error precedence (split explicitly by route):**
   - **`search_frozen`:** Run `validate_frozen_read_context_for_binding(context)?`
     FIRST (before `query_vector`, `guard::text`, and all other option guards
     across Rust SDK, `fathomdb-engine`, Python `_sdk_search.py`, and TypeScript
     `search.ts`) so forged/malformed frozen contexts fail with
     `EngineError::FrozenRead`.
   - **`search_with_evidence`:** Check `request.schema_version != 1 ->
     Evidence(EvidenceErrorV1::unsupported_schema_version("/schemaVersion"))`
     FIRST, then validate/authenticate the frozen context (mapping any
     `validate_frozen_read_context_for_binding(context)` error to
     `EngineError::Evidence(EvidenceErrorV1::unavailable())` across Rust SDK,
     `search_api.rs`, Python `_sdk_evidence.py`, and TypeScript `evidence.ts`,
     and verifying snapshot validity before `query_vector` / option guards) so
     forged or drifted frozen contexts fail with `Evidence(EvidenceUnavailable)`
     rather than being masked by `InvalidArgument` or changed to `FrozenRead`.
2. Preserve existing `guard::text(query)` / non-empty `query` validation
   (`WriteValidation`) because FTS5 lexical recall, snippets, and optional CE
   depend on query text.
3. Validate `QueryVectorInput` fail-closed (`EngineError::InvalidArgument`):
   - `profile == "default"`
   - `representation == QueryVectorRepresentation::UncenteredNormalizedF32`
     (wire `"uncentered_normalized_f32"`; reject unknown keys/strings).
   - `profile`, `embedder_name`, `embedder_revision` non-empty, `<= 4096` bytes,
     no `\0` or `\x1e`.
   - `dimension == DEFAULT_EMBEDDER_DIMENSION` (`384`) and
     `values.len() == 384`.
   - Single pass over `values`: reject `!v.is_finite()` (`NaN` / `±Inf`),
     canonicalize `-0.0_f32 -> +0.0_f32` (`if v == 0.0 { 0.0 } else { v }`
     clearing IEEE-754 sign bit `0x8000_0000`), accumulate
     `sum_sq += f64::from(c) * f64::from(c)` in **`f64`**, compute
     `norm = sum_sq.sqrt()`.
   - Reject `norm == 0.0 || !norm.is_finite()` and reject
     `(norm - 1.0_f64).abs() > QUERY_VECTOR_L2_NORM_TOLERANCE` where
     `QUERY_VECTOR_L2_NORM_TOLERANCE: f64 = 1e-4_f64`.
   - **Never silently renormalize or subtract `mean_vec` at the input boundary.**
   - In Python/TypeScript/MCP JSON boundaries: reject booleans, non-finite
     values, unknown keys, and `f64 -> f32` overflow to `±Inf`.

### 2.3 Snapshot DB Validation Inside `read_search_in_tx` (Before Any Scan)

Right after `frozen_read::validate_snapshot` on the `query_only=ON` reader WAL
transaction:

1. Read `SELECT name, revision, dimension, mean_vec, chunk_rows, quant_mode,
   model_blob FROM _fathomdb_embedder_profiles WHERE profile = 'default'`.
2. Corrupt stored metadata -> **`EngineError::Storage`** before any scan:
   - missing `'default'` row;
   - `dimension <= 0 || dimension > MAX_PROFILE_DIMENSION`;
   - `chunk_rows <= 0 || chunk_rows > MAX_CHUNK_ROWS`;
   - unrecognized `quant_mode`;
   - `model_blob.is_some()` under `Bin1F32` / `Bin1Sq8F32`;
   - `mean_vec` non-BLOB, `len != 4 * dim`, or contains any non-finite `f32`;
   - `identity_requires_mean_centering(&stored_id)` AND
     `SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc LIMIT 1 OFFSET 255)`
     is true (`>= MEAN_VEC_PIN_THRESHOLD = 256` rows) while `mean_vec IS NULL`.
     (When `< 256` rows and `mean_vec IS NULL`, uncentered execution is valid.)
3. Well-formed stored profile outside the supported cohort ->
   **`EngineError::InvalidArgument`** before any scan.
4. Caller `(embedder_name, embedder_revision, dimension)` != stored profile ->
   **`EngineError::InvalidArgument`** before any scan.
5. Fix `search/vector_arm.rs` (`map_packed_err`) and `packed_vector/grouped.rs`
   error mapping so post-open DB profile/chunk corruption stays `Storage` while
   caller/dimension errors stay `InvalidArgument`.

### 2.4 Path A Split, Zero Dispatch, Zero Mutation & Metadata Disclaimer

- **Path A split:** Uncentered canonical `f32` is used for SQ8, exact `f32` L2,
  and cosine scoring. Phase-1 1-bit Hamming quantization subtracts stored
  `mean_vec` **only** for 1-bit codes when pinned. Never double-subtract,
  recompute, or synthesize `mean_vec`.
- **Zero embedder dispatch:** Bypass `search_query_vector(&self.embed_dispatch,
  ...)` on both ordinary and grouped/frozen paths when `query_vector.is_some()`.
  Emit `slice30_observer::not_run("query_embedding_dispatch_wall",
  "precomputed_query_vector")`. Emit zero `EmbedDispatcher` admissions, zero
  model downloads/loads, and zero `DegradationReason::EmbedderAbsent`
  degradations (updating `compute_search_hints` accordingly).
- **Zero durable mutation & backlog honesty:** Reader runs on `query_only=ON`.
  Neither successful nor refused queries mutate `_fathomdb_embedder_profiles`,
  `_fathomdb_vector_compat_*`, `_fathomdb_projection_*`, or canonical tables.
  Preexisting dense backlogs remain truthfully reported as `Blocked` while
  `self.runtime_embedder.is_none()`.
- **Optional CE boundary:** Provider-free dense-only queries (`rerank_depth == 0`)
  are ML-free. Explicit CE (`rerank_depth > 0` / `ce_windows`) still uses
  `query` text and may load the reranker without loading an embedder.
- **Compatibility metadata, not provenance:** Recorded in the narrow
  `ADR-0.8.28` amendment — profile/dimension/norm validation closes the query
  boundary, does **not** certify skipped open-time probes as passed, and cannot
  cryptographically prove how an external vector was computed (e.g., a
  caller-centered-and-renormalized vector can satisfy shape/norm checks).

## 3. Authenticated Frozen / Evidence / MCP Binding

### 3.1 Generic `FrozenReadContextV1` Reuse, Snapshot Digests & Trigger-Bypass Protection

- `FrozenReadContextV1` (`492 B` / `556 B`) remains query-independent and
  byte-identical in wire layout and size, reusable across ordinary
  `search_frozen` and multiple distinct `query_vector` calls.
- **Snapshot digests (`fathomdb-engine::query_vector` — leaf module with no
  dependency on `search`, preserving `forbid-dependency frozen_read search`):**
  1. `vector_digest: [u8; 32]` = `SHA-256("fathomdb.query_vector.v1\0" ||
     len_prefixed(profile, name, revision, dimension, representation_wire,
     canonical_f32_le_bytes))`
  2. `profile_mean_digest: [u8; 32]` = `SHA-256("fathomdb.query_profile_mean.v1\0" ||
     len_prefixed(profile, name, revision, dimension, chunk_rows, quant_mode,
     mean_present, mean_f32_le_bytes))` (or explicit domain-tagged absent sentinel
     when `_fathomdb_embedder_profiles` has no `'default'` row).
- **Raw-SQL trigger-bypass protection on `search_frozen`:** In
  `frozen_read::serving_encoding_v4` (`frozen_read.rs`, Schema `>= 41` only;
  Schema 31/32 normative fixtures remain untouched and `FrozenReadContextV1`
  wire size stays `492 B` / `556 B`), hash the raw snapshot
  `_fathomdb_embedder_profiles` (`profile = 'default'`) state bytes (via the
  shared leaf helper in `query_vector.rs`, falling back to an explicit absent
  sentinel if missing) into `serving_digest_v4`. Consequently, BOTH managed
  writes AND raw-SQL trigger-bypass mutations of `mean_vec` / `chunk_rows` /
  `quant_mode` / profile metadata invalidate previously minted
  `FrozenReadContextV1` tokens with `FrozenRead(StateDrifted)` on `search_frozen`
  and `EvidenceUnavailable` on `search_with_evidence`.

### 3.2 `EvidenceRefV1` (`fdbev1.`) & `MintWitness` Binding

- Keyed commitments derived using the database HMAC key (`evidence::authority`):
  - `request_commitment = HMAC-SHA256(key, "fathomdb.evidence.query_vector_request.v1\0" || vector_digest)`
  - `profile_mean_commitment = HMAC-SHA256(key, "fathomdb.evidence.profile_mean.v1\0" || profile_mean_digest)`
- Add `pub(super) query_vector_binding: Option<QueryVectorEvidenceBinding>`
  (`request_commitment: [u8; 32]`, `profile_mean_commitment: [u8; 32]`) to
  `evidence::codec::Payload`.
- **Wire encoding:** When `None`, serialize identically (`0` extra bytes ->
  unchanged tokens). When `Some`, append trailing `0x51` (`'Q'`) +
  `request_commitment[32]` + `profile_mean_commitment[32]` (`+65 B` raw =
  `+130` hex chars; worst-case `402 B + 65 B = 467 B` raw -> `1006 B <=
  TOKEN_MAX_BYTES = 2048`), covered by `TOKEN_DOMAIN` HMAC. Malformed/truncated
  tails fail closed with `EvidenceUnavailable`.
- **Resolution (`evidence/ranked.rs::resolve_single_ref` & `resolve_many_raw`):**
  When `payload.query_vector_binding == Some(b)`, validate
  `_fathomdb_embedder_profiles` + `MEAN_VEC_PIN_THRESHOLD` on the resolver
  snapshot (cached once per `resolve_many_raw` transaction to avoid redundant
  SQL per slot), recompute `profile_mean_digest`, and verify
  `b.profile_mean_commitment` in constant time, returning per-slot
  `EvidenceErrorV1::unavailable()` on any mismatch or corruption so
  `resolve_many_raw` refuses only affected slots cleanly.
- **Grouped sequence witness (`evidence/witness.rs::MintWitness::begin`):**
  Stream `0x00` (if `None`) or `0x01 || request_commitment ||
  profile_mean_commitment` into `fathomdb.grouped.evidence-sequence.v1\0`.

### 3.3 MCP Server (`fathomdb-mcp`, Preserving `MR-070.2`)

- `SearchArgs.query_vector: Option<QueryVectorArg>` (`#[serde(deny_unknown_fields)]`:
  `profile: Option<String>` default `"default"`, `embedder_name: String`,
  `embedder_revision: String`, `dimension: u32`, `representation: Option<String>`
  default `"uncentered_normalized_f32"`, `values: Vec<f64>`).
- Refusals:
  - Add `&& args.query_vector.is_none()` to `only_paging` (`tools.rs:1968-1991`)
    so `continuation + query_vector` rejects with `ToolError::bad_argument`.
  - Update `seams.rs:720-738` (`parse_tool_arguments_for_fuzz` `"search"`).
  - `mode == Some(ModeArg::Text) && query_vector.is_some()` ->
    `ToolError::bad_argument`.
- Default mode: `query_vector.is_some() && mode.is_none()` selects
  `SearchMode::Hybrid` even when `use_default_embedder == false`.
- `CanonicalSearch.query_vector: Option<CanonicalQueryVector>` (`#[serde(skip_serializing_if = "Option::is_none")]`)
  stores `profile`, `embedder_name`, `embedder_revision`, `dimension`,
  `representation`, `vector_sha256: String`, and canonical `value_bits: Vec<u32>`
  (`-0.0 -> +0.0` cleared, overflow checked on `f64 -> f32`), charged in
  `ledger::canonical_search_owned_bytes` under existing session memory limits.
- `search_degradations`: still forward engine-emitted `run.soft_fallback` /
  `run.degradations`, suppressing only `{ arm: "vector", reason:
  "embedder_unavailable" }` when `canonical.query_vector.is_some()`.
- `probe_frozen_search_drift`: retains `FrozenSearchOptions::default()`
  (`query_vector: None`), which checks snapshot drift via
  `frozen_read::validate_snapshot` (including `serving_digest_v4` profile/mean
  binding) without embedding.
- **`GroupedState` replay (`session.rs`, honoring `MR-070.2` SDK-only dep):**
  Bind `pub(crate) query_vector_sha256: Option<[u8; 32]>` alongside existing
  `VisibilityStateV1` equality checks, `same_grouped_sequence`, `material`, and
  frozen/evidence digests (which now authenticate `_fathomdb_embedder_profiles`
  through `serving_digest_v4` and `EvidenceRefV1::profile_mean_commitment`
  without adding any non-SDK dependency or extra SDK field).

## 4. Module Boundaries & Phased Execution Plan

- **New engine module:** `src/rust/crates/fathomdb-engine/src/query_vector.rs`,
  classified in `dev/tools/module-boundary-policy.txt` as a leaf module (with
  no dependency on `search`, preserving `forbid-dependency frozen_read search`;
  plus any new `proptest!` macro fingerprints). Keep governed imports pointing
  to semantic owners (never crate-root re-exports), avoid helper names
  `authenticate` / `digest` in governed modules, avoid cycles, and place any
  `Connection::open` test helper inside a classified `#[cfg(test)] mod`.
- **Phase 50.1 (Core + ADR + Rust SDK):** `fathomdb-engine`, `fathomdb`
  (`59 -> 61`, `governed_surface.rs`, `reexports.rs`), `fathomdb-sdk`
  (`surface.rs`), `ADR-0.8.28` amendment + `ADR-0.6.0-decision-index.md`,
  `dev/interfaces/{contracts/{search-filter,graph-evidence,open-config},rust,rust-sdk,wire}.md`.
  Independent adversarial review before branching Phase 50.2.
- **Phase 50.2 (Parallel Bindings + MCP off committed 50.1):**
  - Track B (Bindings): `fathomdb-py`, `src/python/` (including `eval/earp/knobs.py`
    `KnobClass.SEMANTIC` classification + `test_slice130_package_boundary.py`),
    `fathomdb-napi`, `src/ts/`, `dev/interfaces/{python,typescript}.md`.
  - Track C (MCP): `fathomdb-mcp`, `dev/interfaces/{mcp,mcp-tools}.md`.
  - Independent adversarial reviews on both tracks -> integration -> cross-seam
    review -> full clean `scripts/agent-verify.sh` + `taskset -c 0,1 bash
    scripts/check-low-core-concurrency.sh` + CE-enabled NAPI check.

## 5. Bounded `$0` Pilot Manifest (Provider-Free Latency & RSS Check)

- **Budget:** `$0`, zero new downloads, zero use of Slice 10 budget.
- **Scope:** Local real-DB paired check on existing test fixture (`>= 256` rows
  mean-pinned store, `Bin1Sq8F32` / `Bin1F32`) comparing provider-free
  `EmbedderChoice::None` + `QueryVectorInput` dense search (`rerank_depth = 0`)
  against baseline provider-loaded `EmbedderChoice::Default` search on CPU
  cores `0..3` (`N = 20` warmup + `N = 50` timed queries).
- **Reporting honesty:** Report p50/p95 query latency and observed RSS separately
  from optional CE, explicitly stating observed RSS peaks are descriptive
  measurements rather than hard memory guarantees, and without claiming
  independent relevance gains beyond verified result/ranking equality.
