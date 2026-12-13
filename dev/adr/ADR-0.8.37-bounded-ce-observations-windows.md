---
title: ADR-0.8.37-bounded-ce-observations-windows
date: 2026-12-13
target_release: 0.8.37
desc: Opt-in actual CE observations and bounded sampled original-byte windows preserving the default head path and frozen eligibility.
status: accepted
---

# ADR-0.8.37 — CE observations and bounded sampled windows

Accepted implementation scope: owner Gate 2 decision seq-428. The mechanical
contract is distinct from efficacy/default-promotion claims. The input lock at
`33b2b1b964bcdb0839d65dc0029585a604bca7f1` precedes window-policy selection;
held-out outcomes do not select the policy.

## Decision

1. Existing ordinary, frozen and evidence-bearing SDK search accepts
   `ce_observations` (default false) and optional `CeWindowOptions` containing
   required `max_windows` in `1..=4` and `max_total_pairs` in `1..=160`.
   Windows require positive rerank depth and imply observations. These are
   scoring controls under the existing authenticated eligibility/read view;
   they neither mint new authority nor weaken context validation.
2. Opt-in `CeObservations` retains actual raw logits before sigmoid. A measured
   zero differs from ordinary-error neutral fallback, model unavailability,
   disabled reranking and out-of-pool hits. Missing logits/statistics are null.
   Malformed cardinality/nonfinite model outputs fail as `WriteValidation`;
   request/envelope/budget refusal uses `InvalidArgument`. Device policy errors
   preserve their existing kinds. Failed requests have no successful receipt.
3. Full CE phase populations are frozen before blend/result truncation and
   summarized separately for graph seed and final phases. Window raw statistics
   describe per-candidate sampled maxima, not all-window distributions. Phase
   attempted counts use new pairs; measured/failed/population counts use records.
   Query work counters
   count distinct candidate/window attempts, batch API calls and head-only
   pair-fallback API calls. They do not claim native model-forward counts.
   The cache is per query, immutable policy and reader snapshot, keyed by full
   record version identity. No persistent cache is introduced.
4. Default search keeps its current offset-free `encode_batch_fast` scorer,
   CE blend, stable head sort and unreranked RRF tail. Their scores are not
   one global scale. Neither observations nor windows establish global top-K
   exactness. The observation route uses the same lifecycle, query/error
   counters, slow detection and explanation/telemetry finalization.
5. Opt-in fixed policy `uniform_original_utf8_v1` samples bounded evenly spaced
   tokenizer positions, including head/tail for caps above one, snaps to full
   word boundaries (terminal start forward to retain the actual tail),
   deduplicates equal spans and verifies actual re-tokenized
   packed query/window length. No caller-controlled tokenizer, stride or model
   is added. Best means maximum actual logit among sampled windows; equal
   logits choose earliest original byte start, then end. Candidate rank ties
   retain the existing stable order. This engineering policy carries no
   published quality-improvement or no-answer-separation claim.
6. Bound preparation to `64KiB` original body bytes, `16,384` offset tokens per
   body, `4096` query UTF-8 bytes checked before tokenizer cloning/encoding,
   `128` query tokens and `512` packed positions including actual special
   tokens. Exact packed-fit short bodies reuse the existing scorer and require
   no offset-bearing encoding. A lazy model-owned immutable tokenizer clone
   disables truncation/padding only after opt-in byte guards. Default/head/O8
   never initialize it. Retained tokenizer memory and first-call cost belong
   in later resource receipts; this is not a persistent score cache. Invalid spans/packed overflow are
   refused rather than silently truncated.
7. Non-graph scoring prepares the fixed pool and reserves all unique sampled
   pairs before inference; final-only GraphFts uses that exact pool reservation.
   Two-phase graph seed/final routes reserve conservative phase
   population upper bounds times `max_windows` before the seed pass; unknown
   future cache reuse grants no admission credit. Checked arithmetic enforces
   the whole-query pair cap. An unbounded route is explicitly refused.
   Ordinary O1 batch failure does not trigger extra per-pair inference; affected
   candidates retain neutral fallback with no winner and incomplete status.
8. Winner offsets address the exact original UTF-8 substring and body SHA-256.
   The receipt includes public prefixed ID, entity class and an opaque
   namespaced `record_version` locator derived from full record key. That
   locator is store/snapshot-local, not a global artifact revision ID or
   cryptographic provenance. Node/edge/ownerless FTS namespaces cannot alias.
   `SnippetV1.scored_bytes` continues to describe stored-vector head coverage.
9. Rust, Python and TypeScript expose this contract together. MCP search has
   no caller CE depth/pool admission control: it recognizes these closed
   options but explicitly refuses requested CE observations/windows with
   `invalid_request/bad_argument` and SDK guidance. Default/false observations
   keep existing MCP behavior; no receipt is invented.

## Qualification boundaries

Mechanical correctness, bounded work, exact bytes, strict eligibility,
truthful status and language parity are required. Empirical promotion remains
separate: fixed-candidate controls, matched length-specific performance inputs,
source-family-disjoint development/held-out no-answer data, dev-calibrated
95% answerable recall and the owner R3 false-acceptance uncertainty rule.
Negative QASPER labels apply to their source paper only. No engine abstention
verdict or broader quality claim follows from this capability.

No schema change, new governed verb, new embedder identity, Exact grouping,
external runtime, vector multiplication or production ORT is introduced.
