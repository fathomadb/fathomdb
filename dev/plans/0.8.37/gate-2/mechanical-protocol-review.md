---
title: Independent mechanical protocol and seq-425 review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Seq-425 ruling and mechanical protocol adversarial review

Verdict: APPROVE preparation-only amendment and ruling/state/doc diff.
No P1/P2 findings. No implementation, measurement or quality approval inferred.

## Authority and state

The new ledger entry records the owner's exact three-part direction: one
45-minute verification extension, provisional lexical-only3.7ms, broader caps
deferred, and preparation of a mechanical hybrid/CE protocol. G2-CAPS and
G2-VERIFY-BUDGET are closed with seq425 as authority; the concrete new
G2-MECHANICAL-PROTOCOL entry remains PROPOSAL_PREPARED, halts new measurements
but not the authorized verifier. Campaign extension is separately2700seconds,
one clean full run, zero new measurement attempts; original5400second budget
and prior timeout remain historical facts. Treatments and publication stayfalse.

Existing receipts/exact-oracle fixtures/B01 records were not changed in this
diff. Baseline-lock's3.7ms field is explicitly provisional lexical-only and
memory/other cells remain null/deferred; broad ceiling_review_approved and
feature_treatments_authorized remainfalse. Old decisions are not reopened.
The proposal's implementation/execution booleans arefalse and new20minute
campaign is explicitly unapproved. Frozen clean-candidate verification after
reviewed commit is consistent with the already-granted extension.

## Source/API and feasibility checks

- Independently rehashed the actual fixture: SHA07251e0b...bf10,1000documents,
  20queries, scoped bench, bucket(nonvector) and dense(vector) declarations,
  zeroedges. Proposed cardinality/ID membership/static-read setup is feasible
  without regenerating top10 gold or mutating the exact-oracle suite.
- Public Engine.search supports the proposed fixed view/limit/depth/pool/graph
  controls. SearchResult exposes soft_fallback/degradations and materialized
  SearchHit exposes logical ID,kind,source_id,score,ce_score. OpenReport exposes
  actual CPU resolution and reranker_compiled/available; public projection
  runtime/generation APIs expose the proposed ready/runtime/pending/failed,
  vector-declared readiness and stored profile facts.
- ce_score is sigmoid-normalized in-pool evidence, matching types and
  rerank.rs; it is not a raw logit. Requiring all10returned CE scores is a
  concrete mechanical check. The proposal correctly refuses to infer20actual
  forwards/full-pool scores from configured pool20 and preserves M02 depth0.
- Eligibility/scalar checks cannot validate relevance or ranking order. The
  distinct M02/M03 IDs, ranking_oracle_status=unverified and explicit exclusion
  of exact/global-topK/answer-quality claims preserve that distinction.
- One fresh1k store/setup, no retry, readiness before timing, vector-only
  readiness selection and positive remaining300s setup budget avoid the prior
  mixed-projection/zero-timeout/partial-store traps. Exact implementation still
  needs reviewed code and real cached-model SDK proof, as stated.
- Five repetitions times20queries times(2warmups+1timed) times2cells equals
  600search calls, of which200timed and400warmup. Setup/read counters remain
  separate. Fresh per-cell/repetition processes, fixed balanced order,
  concurrency1, total20minutes/30s per-query watchdog and byte budgets bound
  execution; missing inputs, errors or budget exhaustion block instead of
  expanding samples. Watchdog mechanics belong in the future executable review.
- Procfs VmHWM avoids inherited ru_maxrss as primary process observation, while
  setup/model/warmup/query/validation high-water scope remains explicit. No
  observed peak is promoted to a memory confidence/design ceiling.
- Existing analyze_p95 accepts sample arrays directly; CLI requires sdk.result.v1.
  A distinct wrapper/receipt proposal avoids pretending existing CLI support or
  weakening the exact-oracle metric publication gate. Prospective source-bound
  classification, committed clean source, post-run rehash and separate ranking
  quality status address the earlier provenance/classification failures.

No product/benchmark implementation or new measurement was performed in this
review. Only read-only source/diff inspection, fixture hash/count inspection and
plain planning-state assertions were used. Full verifier results must be recorded
from the actual authorized clean run; this review does not pre-certify them or
license the proposed mechanical campaign. Public/API/measurement implementation
review and explicit fresh campaign/verification budget remain future gates.

Recommended wording clarification (nonblocking for preparation): per-call arm
checks cover reported fallback/degradation and runtime availability. Public
non-explain results do not expose exhaustive per-arm execution or candidate
counters, so absent counters remain unmeasured; no proof that every retrieval
arm executed or quantitative arm contribution follows from these checks.
Interpret "missing arm" only within the available explicit signals. This
limitation must remain explicit in the future executable protocol/receipt.
