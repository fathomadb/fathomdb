---
title: FathomDB 0.8.37 Slice 50 Status & Handback
status: COMPLETE_ON_RELEASE_BRANCH
target_release: 0.8.37
date: 2026-12-14
---

# Slice 50 Status — Compatible Precomputed Query Input

**State:** `COMPLETE_ON_RELEASE_BRANCH` on `dev/0.8.37` (`f0f2579110b1c331ac108cfb686a2f627d691427`, merged from verified candidate `llm/0.8.37-s50-integ` @ `b6ed2199a43a425071331f4b3826ab6a7faefc56`; ledger `seq-437`).

## 1. ADR, Surface & Interface Decisions

- **ADR amendment:** Narrow additive Slice 50 amendment landed in [`dev/adr/ADR-0.8.28-vector-compatibility-open-policy.md`](../../../adr/ADR-0.8.28-vector-compatibility-open-policy.md) and registered in [`dev/adr/ADR-0.6.0-decision-index.md`](../../../adr/ADR-0.6.0-decision-index.md) (`#67`). Preserves `Default`/`None` open admission, TC-68 marker/cache cadence, and existing refusal taxonomy; explicitly states profile metadata is **compatibility metadata, not cryptographic provenance**, and `EmbedderChoice::None` neither repairs nor numerically authenticates an existing dense store.
- **Governed operation & pin parity:** **`63` live canonical operations**, **`105` allowlist spellings**, **`5` core**, **`5` recovery_denylist**, **`2` runtime_controls**, `pinned_at_commit_short: "468744b8f"` (**`0` byte delta**). Error taxonomy unchanged (`49` shared error classes).
- **Facade type allowlist:** `fathomdb` `GOVERNED_SURFACE_ALLOWLIST` updated `59 -> 61` (`QueryVectorInput`, `QueryVectorRepresentation`).
- **SDK & MCP parity:** Wired across Rust (`fathomdb-engine`, `fathomdb`, `fathomdb-sdk`), Python (`fathomdb-py`, `src/python/fathomdb`, EARP `KnobClass.SEMANTIC`), TypeScript (`fathomdb-napi`, `src/ts`), and `fathomdb-mcp` (honoring `MR-070.2` SDK-only runtime dependency, `field_census.rs` unchanged).
- **Interface contracts updated:** `dev/interfaces/contracts/{search-filter,graph-evidence,open-config}.md`, `dev/interfaces/{rust,rust-sdk,python,typescript,wire,mcp,mcp-tools}.md`, `dev/tools/module-boundary-policy.txt`.

## 2. Exact Supported Cohort, Numerical & Binding Rules

- **Supported cohort:** Single current default cohort (`profile = "default"`, `embedder_name = "fathomdb-bge-small-en-v1.5"`, `embedder_revision = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"`, `dimension = 384`, `representation = "uncentered_normalized_f32"`). Historical non-default profiles remain inspectable under `None` and fail closed (`InvalidArgument`) before scan.
- **Numerical validation:** Reject non-finite values, `f64 -> f32` overflow, zero norm, and `(norm - 1.0_f64).abs() > 1e-4_f64`; canonicalize `-0.0 -> +0.0` before hashing and scoring; no silent renormalization or boundary `mean_vec` subtraction. Path A retains uncentered `f32` for SQ8/`f32` L2/cosine and subtracts stored `mean_vec` only for 1-bit Hamming quantization when pinned (`>= 256` rows).
- **Snapshot integrity & error precedence:** Corrupt `_fathomdb_embedder_profiles` rows or `>= 256` vector rows with `mean_vec IS NULL` fail closed with `Storage` before scan. `search_frozen` authenticates frozen context first (`FrozenRead`); `search_with_evidence` checks `schema_version != 1` (`UnsupportedSchemaVersion`) then authenticates/validates context mapped to `Evidence(EvidenceUnavailable)` (preserving `Closing`) before option/`query_vector` guards.
- **Cryptographic bindings:**
  - `FrozenReadContextV1` (`492 B` / `556 B`) remains query-independent and reusable; `SERVING_DOMAIN_V4` folds `_fathomdb_embedder_profiles` (`profile = 'default'`) snapshot hash for Schema `>= 41`, catching both managed and raw-SQL trigger-bypass mutations (`StateDrifted`).
  - `EvidenceRefV1` (`fdbev1.`) appends optional trailing `0x51 || request_commitment[32] || profile_mean_commitment[32]` (`+65 B` raw, worst-case `1006 B <= 2048 B`, `0` extra bytes when `None`); `resolve_single_ref` / `resolve_many_raw` verify `profile_mean_commitment` in constant time with per-tx snapshot caching; `MintWitness` streams the binding.
  - MCP `CanonicalSearch` binds `"fathomdb.query_vector.v1\0"` SHA-256 and canonical `value_bits: Vec<u32>` (charged in `ledger::canonical_search_owned_bytes`); `GroupedState` binds `query_vector_sha256: Option<[u8; 32]>`.
- **Unsupported combinations:** Lexical routes (`search_text_only`, `search_projected_text`, MCP `mode = "text"`), `search_expand*`, MCP `continuation + query_vector`, non-default profiles, and unnormalized/non-finite inputs fail closed. Optional CE (`rerank_depth > 0`) still requires query text and may load the reranker separately from provider-free dense search (`rerank_depth == 0`).

## 3. Independent Adversarial Reviews (All `APPROVE`)

1. Design lock (`dev/plans/0.8.37/slice-50/design.md`): `12157fb8` (`REQUEST_CHANGES` 3 P1 + 3 P2 -> resolved -> **`APPROVE`**).
2. Phase 50.1 Core (`4e6b4901e`): `1c3bcd87` (**`APPROVE`**, 0 findings).
3. Phase 50.2 MCP (`c22676f00`): `68af3a86` (**`APPROVE`**, 0 findings, `MR-070.2` verified).
4. Phase 50.2 Bindings (`6455e4b60` -> FIX-1 `bb452cb39`): `937fec0f` (`REQUEST_CHANGES` 1 P1 -> FIX-1 -> **`APPROVE`**).
5. Cross-Seam Integration (`ddb8a0260` -> `f3bb345aa` -> `b6ed2199a`): `f8c4e840` (`REQUEST_CHANGES` 1 P1 TS context precedence -> fixed -> **`APPROVE`** at `b6ed2199a`).

## 4. Qualification Receipts (`b6ed2199a43a425071331f4b3826ab6a7faefc56`)

- **Full Clean Gate (`scripts/agent-verify.sh`, clean env stripping `FATHOMDB_*`):** **exit `0`** (`69/70` suites passed, `1` canonical skip `test-surrealdb-competitive-driver`, `0` failed, `0` excluded, AC-036/037/050a/050c clean, `1791s`; receipt `/mnt/data/fathomdb/0.8.37/slice-50-qualification/b6ed2199a43a425071331f4b3826ab6a7faefc56/verifier/{result.json,rawverify.log}`).
- **2-Core Concurrency (`taskset -c 0,1 bash scripts/check-low-core-concurrency.sh`):** **exit `0`** (`3` iterations × `2` targets on CPUs `0,1`; `low-core.log`).
- **Provider-Capture Real-DB Equality:** Passed across `fathomdb-engine`, `fathomdb-sdk`, `fathomdb-mcp` (`--features default-embedder`), Python (`test_slice50_query_vector.py`), and TypeScript (`slice50-query-vector.test.ts`), proving bit/rank equality, zero embedder dispatch (`slice30_observer::not_run`), zero `EmbedderAbsent` degradations, zero durable mutation, and truthful preexisting `Blocked` backlog reporting.
- **Bounded `$0` Provider-Free Pilot (`pilot.json`, 280-row mean-pinned `bin1_f32` store, CPUs `0..3`, `rerank_depth = 0`, 20 warmup + 50 timed queries):**
  - Baseline (`use_default_embedder = True`): open `8680.3 ms`, search p50 `53.53 ms` / p95 `54.44 ms`, observed child `VmHWM` `286.48 MiB`.
  - Treatment (`use_default_embedder = False` + `QueryVectorInput`): open `21.19 ms`, search p50 `1.33 ms` / p95 `1.50 ms`, observed child `VmHWM` `52.81 MiB`, `top_ids_exact_match: true`, `degradations: null`.
  - *Note:* Observed `VmHWM` RSS is a descriptive measurement under this pilot fixture, not a memory guarantee; optional CE is excluded.
