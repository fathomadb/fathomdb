---
title: 0.8.37 surface-audit
status: PROPOSED
target_release: 0.8.37
date: 2026-12-12
---

# 0.8.37 surfaces feasibility audit

- ROLE_AUDITOR; read-only source at `/mnt/data/worktrees/fathomdb-0.8.37`, baseline `0fee614bf5d1bcd6df61f917656dee2f6a2d5324`.
- Scope: Standard prework Slices 3/4/5, O4 property grouping, evidence span packaging, O8 raw CE scores.
- No product changes, builds, model runs, or paid evaluation performed. Estimates below are subjective engineering judgments conditional on this scope and normal feature-release resources; they are not statistical confidence intervals or calendar commitments.
- All quality gains must be measured against the published 0.8.36 implementation; 0.8.35 scores are motivation, not the control.

## Assessment

| Goal and exact success definition | Implementation likelihood | Desired empirical benefit likelihood | Effort and confidence |
| --- | --- | --- | --- |
| O4: typed declared-property grouping with deterministic winner/max score, up to max_per_group, all existing visibility rules, all SDKs, and explicit bounded-candidate exhaustion | 80–90% | 60–80% that duplicate-heavy held-out workloads improve group coverage at matched latency; no basis for general answer-quality gain | L; medium confidence |
| O4 as currently worded: unconditional global top-K distinct groups under arbitrary group skew while preserving finite candidate/CE budgets | Unsupported by the present algorithm; do not promise this contract | Unknown | Requires scope decision and group-aware retrieval or exhaustive fallback |
| Evidence: deterministic bounded ID-tagged exact UTF-8 span packaging with reversible source/revision/span map, unchanged authorization/frozen behavior, and SDK parity | 85–95% | 40–60% that held-out Track 1/2 answer attribution rises with no accuracy/grounding regression; 25–40% for a robust >=10 percentage-point gain across both tracks | M; implementation confidence high, quality confidence low |
| O8: retain actual raw CE logits and opt-in per-hit/pool stats on the existing scoring passes with no extra CE call and unchanged ranking when disabled | 90–95% | 50–70% that margins permit a better caller-owned risk/coverage curve on a held-out evaluation; thresholds are dataset/model specific | S–M; high confidence for plumbing, low for abstention benefit |

Probabilities concern separate outcomes and must not be multiplied as if independent. O1 window scores, O4 pooling and O8 cache/stat semantics share the same pipeline; integration risk is correlated.

## O4: why simple post-collapse cannot establish the written guarantee

Evidence:

- `src/rust/crates/fathomdb-engine/src/search_api.rs` and the same file: finite arm candidate limit, derived from runtime search limit and requested result limit; the override is a test-only fanout seam.
- `src/rust/crates/fathomdb-engine/src/search/fusion_stage.rs`: deferred lexical hydration limited to max(final_limit, rerank_depth, pool_n), or final_limit without CE.
- `src/rust/crates/fathomdb-engine/src/search/fusion_stage.rs`–the same file: rerank followed by final truncation.
- `src/rust/crates/fathomdb-engine/src/properties.rs`: grouping values have typed String/Int/Float/Bool domains; `-0.0` canonicalizes to `0.0`. Absence is not an existing PropertyValue variant.
- `src/rust/crates/fathomdb-sdk/src/options.rs`: SearchOptions has no grouping fields; `EvidenceSearchRequestV1` also needs parity.

Counterexample: make every retrieved child belong to group A, and put the first child of B immediately past all finite arm limits. Collapsing returns A only although eligible B exists. No fixed over-fetch multiplier solves arbitrary skew. Increasing CE pool changes RRF normalization and score ordering, so a refill loop is not trivially equivalent to one globally ranked scan. Standard RRF also depends on arm ranks; group-by on one vector arm alone cannot certify exact hybrid top-K groups.

Recommended contract decision:

1. **Bounded grouping (recommended first implementation):** top eligible groups among a documented candidate budget, server-owned refill, explicit exhaustion/truncation evidence, no false claim of global completeness. Caller never guesses an over-fetch multiplier. This is a change to the current scope wording, requiring owner ruling.
2. **Exact top-K groups:** choose a group-aware/exhaustive algorithm and separately specify supported ranking modes, latency envelope and the completeness certificate. Do not retrofit a small post-filter and call it exact.
3. Defer native grouping if neither boundary is acceptable.

Semantics to ratify before coding: how `limit` counts groups vs rows when max_per_group > 1; missing-key behavior; cross-kind and node/edge grouping domains; Int(1) vs Float(1.0); Bool(false) vs Int(0); tie-breaks; sorting group max and child ordering; eligibility and scope isolation before grouping; graph and evidence identity; budget exhaustion; CE-off and fallback paths. Prefer distinct typed keys and singleton missing values or typed refusal, not silently merging every missing-key row.

Smallest disconfirming experiment: deterministic duplicate-skew fixture, with group sizes 1/10/1000 and B just beyond each candidate cap, across lexical-only, vector-only, hybrid+CE and graph arms. Count distinct groups, candidate scans, scorer calls, peak materialization and p95. Compare an exhaustive *test oracle on a small corpus* with production bounded grouping, reporting completeness honestly. No LLM required.

Go/no-go: proceed only after scope chooses bounded vs exact and the adversarial cap fixture has an expected, truthful result. If exact is mandatory and bounded latency cannot be met, defer rather than weaken the guarantee silently.

## Evidence packaging: strong substrate, weak causal evidence for answer gains

Evidence:

- `src/rust/crates/fathomdb-engine/src/evidence.rs`–the same file: batch resolution and exact canonical/source revision IDs, source locator, canonical bytes, evidence text, hash, lifecycle, retrieval contribution and properties already exist. Raw request arity is limited to 50 (the same file).
- `dev/interfaces/contracts/graph-evidence.md`–the same file: input order and duplicate arity preserved; nondisclosing per-slot refusal and frozen/scope/lifecycle rules already specified.
- `src/rust/crates/fathomdb-engine/src/snippet.rs`–the same file: precise body-relative UTF-8 windows/spans exist. `scored_bytes` is specifically stored-head coverage, not a winning CE-window endpoint; do not overload it for O1.
- `src/rust/crates/fathomdb-engine/src/snippet_query.rs`: snippets currently use bounded FTS match point queries, with no-span start fallback (the same file). O1 winning spans need a distinct trusted input path.
- `src/rust/crates/fathomdb-engine/src/context_pack.rs`–the same file, the same file–the same file: stateless context packer already has SDK parity; budgets count Unicode scalar values and exclude header rendering overhead. A new total-package bound must count IDs, mappings, separators and ellipses, not inherit a misleading item-only budget.
- `experiments/adapters/_common.py`–the same file: answer context ALREADY renders `[doc_id] (rev=...) text` and asks for cited_ids. Merely adding ID tags is not a new experimental treatment.
- `experiments/adapters/fathomdb_track1.py`–the same file: evidence refs are resolved, but adapter keeps only artifact revision/properties, dropping resolved span/body/hash. `fathomdb_track2.py`–the same file uses ordinary hit bodies and IDs, not frozen evidence resolution.
- Historical contrary evidence: `experiments/runs/reason-01-compact-ledger-v2-20260830T2156Z-572f51ea/record.json`–the same file rejects compact ledger v2 on a consumed 109-question cohort: answer accuracy +2.75pp but groundedness -9.17pp and attribution -5.50pp. This is not the proposed span package, but refutes any assumption that compression alone improves attribution.

Architecture recommendation: package deterministically from already authorized resolved evidence and O1/EP-17 spans. A short rendered ID is a presentation label mapped to the existing opaque evidence reference and exact source revision/span; it must never become an authorization token. Preserve the existing exact resolver contract and allow callers to request full evidence. Keep question decomposition, synthesis, answering and abstention application-owned. A stateless SDK helper or adapter recipe may suffice; prove need before adding another governed engine verb.

Smallest experiment: on a frozen 0.8.36 retrieval result set, compare existing tagged full-body context vs tagged bounded exact spans vs O1-winning spans with identical reader/judge, query set and token ceiling. First run free mechanical checks for source-map bijection, UTF-8 extraction, no span leakage and full rendered budget. Then request a bounded paid/authorized held-out cohort if needed. Score citation validity separately from judged attribution, answer accuracy, grounding and token usage. Preserve all refusal cases in the control and treatment.

Go/no-go: ship mechanically useful packaging only after provenance and parity gates. Claim attribution improvement only if paired held-out evaluation supports it; preregister minimum gain and non-inferiority margins. If compact packaging loses grounding/accuracy, keep full-span/full-body escape and do not promote it as a default. Existing consumed cohorts are diagnostic, not new held-out proof.

## O8: raw logits already computed but discarded, including cache path

Evidence:

- `src/rust/crates/fathomdb-embedder/src/candle_reranker.rs`: scorer returns raw relevance logit.
- `src/rust/crates/fathomdb-engine/src/rerank.rs`–the same file, the same file–the same file: raw logits converted to sigmoid norms before blending.
- `src/rust/crates/fathomdb-engine/src/rerank.rs`–the same file, the same file–the same file: CeScoreCache stores only sigmoid values, reused by FusedTopK/Both seed and final passes. Preserve raw logits in the cache rather than inverse-sigmoid reconstruction (which loses precision/saturates).
- `src/rust/crates/fathomdb-engine/src/rerank.rs`–the same file: ordinary scoring failure can produce a neutral synthetic 0.0. Exposing this as a valid measured raw logit would be false; carry availability/fallback status or omit the value from measured statistics.
- `src/rust/crates/fathomdb-engine/src/search_types.rs`–the same file, the same file–the same file: extensible QueryTrace/PerHitExplain exist, but only sigmoid ce_score is exposed.
- `src/rust/crates/fathomdb-engine/src/search/fusion_stage.rs`, the same file: truncation precedes explanation construction. Pool statistics must be accumulated before truncation; returned-hit statistics cannot masquerade as full rerank-pool statistics. Current ce_active is inferred from returned hits, another reason to use explicit scoring receipt/counts.
- N-API mirror/conversion: `src/rust/crates/fathomdb-napi/src/graph_evidence.rs` and the same file; Python mirror/conversion `src/rust/crates/fathomdb-py/src/graph_evidence.rs`, the same file; MCP `src/rust/crates/fathomdb-mcp/src/tools.rs`, the same file; graph serialization `src/rust/crates/fathomdb-engine/src/graph_expand/codec.rs`.
- Existing counting test `src/rust/crates/fathomdb-engine/src/rerank/tests.rs`–the same file proves shared hits scored once and new graph hits only once. Extend it instead of duplicating scoring.

Recommended design: per-query score receipt stores raw logit + normalized score + measured/fallback status per RecordKey (and O1 winner/config identity). Expose an opt-in raw logit per returned measured hit, and query-level pool population/count plus min/max/median, clearly defined top-1 vs top-k margin on a specified ordering. No score values for model-absent/out-of-pool/failed pairs; do not claim calibrated probability. O1 produces multiple window logits per candidate: candidate-level max and raw-window-count stats must be distinct. Cached graph seed scoring and final pool membership must not double count. Preserve rank/score bytes on the disabled path, and do not rerun CE to gather stats.

Smallest experiment: extend deterministic score/cache fixture with raw logits [-100, -2, 0, 2, 100], one failed pair, repeated cached hit and a new graph hit. Verify exact raw value retention, finite serialization, absence semantics, pool summary from all scored candidates even if final k=1, no extra scorer invocations, all SDK/MCP field parity, explain-off same ranking. Then one real CPU/GPU model check verifies values originate in the actual scorer. All model-absent skips are reported as unexercised, never proof.

Go/no-go: proceed with O8 as high-confidence plumbing. Abstention thresholds and achieved accuracy/coverage remain experimental; inspect risk/coverage curves on held-out relevant/irrelevant/conflicting-evidence classes rather than declaring a universal margin threshold.

## Draft Needs / Requirements / Acceptance Criteria

- N37-GROUP: caller receives useful diversity across declared corpus groups without guessing over-fetch. R37-GROUP: validate grouping controls/key before work; deterministic typed grouping after eligibility and under declared completeness/budget contract. AC37-GROUP: duplicate-skew cap fixture, all four scalar types, missing/undeclared key, tie, max_per_group, scope, lifecycle, hybrid/CE/graph, explain/snippet/evidence positional alignment, SDK parity. Property tests compare small bounded output with independent exhaustive eligible-group oracle where completeness is asserted.
- N37-EVIDENCE: reader receives compact attributable source spans with exact citation recovery. R37-EVIDENCE: every emitted label maps to authorized immutable revision/UTF-8 span, with bounded total rendering and no auth through labels. AC37-EVIDENCE: exact source-byte extraction, Unicode/grapheme boundaries, deterministic round trip label -> original ref/revision/span, escaped malicious IDs, duplicate refs, 0/1/50/51 boundary, stale/foreign/erased/superseded scoped refs, no false source association, parity. Pair with held-out citation/grounding experiment to evaluate actual benefit.
- N37-SCORES: application obtains genuine rerank scores without rerunning model. R37-SCORES: retain scorer raw values and declare pool/measured count/absence, no extra forwards, no ordering changes absent opt-in, no engine verdict. AC37-SCORES: cache-count/saturation/failure/empty/singleton/tie/out-of-pool tests, full pool vs final k, O1 max-window semantics, graph cache reuse, stable finite wire fields, parity, matched explain-off/on latency receipt.

## Contract changes needed in owning slices

- Update `dev/interfaces/contracts/search-filter.md`, language deltas (`rust-sdk.md`, `python.md`, `typescript.md`), wire/governed surface parity pins and allowlists where signatures/options change. `SearchOptions` and EvidenceSearchRequestV1 need grouping/window parity; avoid updating only plain search.
- Update `dev/interfaces/contracts/graph-evidence.md` for optional packaging/span semantics, keeping frozen eligibility and nondisclosure behavior explicit. Prefer helper-level documentation when no governed op is needed.
- Update MCP mirrors/tool schema only where the new controls or explanation fields are intentionally exposed; maintain continuation request binding (MCP continuation currently admits paging-only fields at tools.rs).
- Record ADR/interface decision on O4 completeness and on O8 population/absence semantics; no storage schema change required by these bounded surface proposals.

## Execution order recommendation

1. Ratify contracts and baseline capture (including O4 completeness), before code.
2. O8 score receipt first, sharing raw-score/cache representation with O1.
3. O1 winning-span flow, then exact span package helper.
4. O4 needs its own candidate-collection/hydration workstream, not a post-truncation filter.
5. Joint parity, real-model checks and paired held-out quality/latency review. Keep defaults unchanged until evidence supports promotion.
