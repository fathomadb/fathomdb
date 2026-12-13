---
title: Mechanical hybrid and CE benchmark protocol amendment
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Approved amendment: mechanically checked hybrid/CE CPU baselines

Approved at seq-426 with amendments: known literal `expected_id` membership on every call; scoped RED-first experiment tests, Ruff/Pyright, Markdown/state checks and independent review only (no full workspace rerun); M02/M03 are the final Slice 10 measurements. Close Slice 10 with their cap proposals and concrete Slice 20/30 contracts. Long-body/no-answer inputs move into Slice 20 pilot setup. Seq-425 retains the provisional lexical-only3.7ms ceiling.

## What changes, and what stays honest

The pinned sdk-1k fixture's one-ID operation oracles cannot certify the whole limit10 hybrid/CE result. Preserve the current exact-oracle suite, fixtures, immutable B01 receipts, ranking oracles and `_check_oracle` unchanged. Add a separately named **mechanical performance** result contract: eligible result membership/cardinality/uniqueness, actual finite scores, ready CPU resources and reproducible measurement inputs. Its ranking-oracle/quality status is explicitly **unverified**, even when mechanical checks pass. It does not claim exact ranking, global top-K, relevance, no-answer separation, attribution or answer quality. It is not another B01 or a retroactive repair of B02/B03 exact-oracle results.

Planning mirror: [mechanical hybrid/CE proposal](manifests/mechanical-hybrid-ce-proposal.json); this is not runnable input.

## Fixed cells and input binding

- Corpus: existing genuine 1,000-row `scale-1k.json`, SHA256 `07251e0b461caebb081c4a1314d3e5d7cce0246958bed7855f8d7fcf6929bf10`; all 20 fixture queries in their original order. No staging, generated gold, token/label edits or external corpora.
- Both cells call existing public Python `Engine.search(query, view=ReadView(valid_as_of=1700000000), limit=10, use_graph_arm=False)`, no filter/snippet/hints/explanation. Default alpha remains0.3, recorded rather than tuned.
- M02: hybrid, `rerank_depth=0`, `pool_n=None`; M03: existing head-only CE, `rerank_depth=20`, `pool_n=20`. New IDs distinguish these observations from blocked exact-oracle B02/B03.
- Commit the reviewed runner before measurement and require a clean source candidate. Freeze source commit/clean-state proof, product .36 tag/source-equivalence receipt, Cargo.lock/features, owned wheel and installed native SHA, Python/runtime, measurement code/helper SHA, exact fixture/query/view/options, model/config/tokenizer hashes and resolved plan digest before any timed call. Rehash after the campaign; changes invalidate the affected cell. No editable/foreign interpreter or registry-install provenance claim.
- Reuse the qualified CPU-only native wheel, BGE small identity/revision/dimension384 and TinyBERT cached assets. Validate every loader-pinned cache file before open; absent/mismatched assets block rather than download. Record open_report actual CPU resolution and reranker readiness. Preserve existing mean-centering/normalization/default identity rules; no alternate identity, int8, batch/thread sweep or GPU environment workaround.

## One fresh store; readiness is a prerequisite

Use one new private 1k store, never the prior 10k store. Public SDK open/configure/write follows the fixture's exact scope(`bench`), projection declarations, provenance, body/properties/source/logical IDs and validity. Require 1,000 unique eligible fixture IDs, 1,000 committed row cursors and public read-back of all 1,000 expected active records at the fixed view. No graph edges or writes after setup.

Before timing, require public generation readiness=ready, runtime=usable, pending_count='0', failed_count='0'; runtime embedder available; specifically the **vector-declared** projection dense_readiness=ready. Nonvector not_declared entries are valid and must not be treated as incomplete. Record model-profile name/revision/dimension from stored coverage if available; absent profile proof blocks rather than assuming compatibility. Record canonical write boundary, generation/declaration identity and eligible-record digest; verify unchanged after each cell/campaign. These are read-state/eligibility attestations, not raw vector provenance or cryptographic model-origin proof.

Proposed setup deadline: at most 300s first-write-to-ready for this new1k store, a distinct setup failure threshold, not the10k checkpoint or latency SLO. Use positive remaining time after write acknowledgement; no zero-as-unbounded drain or second attempt. A setup failure blocks both mechanical cells. Do not run a query cell against partial dense readiness.

## Per-call mechanical contract

Outside the timer, validate each materialized result:

1. Each query’s known literal `expected_id` must be present among the returned hits. Bind this alias to the existing fixture’s singleton `gold[query.id]`, cross-check `seed_id` and literal body membership; do not edit or regenerate fixture gold. Exactly 10 hits; each ID has logical space and is a unique member of the prevalidated 1,000-ID eligible set. Hit kind/source identity agree with the pinned fixture/read state. All final hit scores are finite. This is cardinality/membership validation, not expected rank or expected relevance.
2. No unexpected soft_fallback/degradations; requested numerical runtime must be available. An exception, reported unavailable arm, unavailable score or invalid result invalidates that cell; preserve partial samples/errors, never drop failing queries or silently use the other retrieval arm as a complete hybrid result. Checks cover reported degradation/fallback and runtime readiness; absent per-arm execution/candidate counters remain unmeasured, so this does not prove every retrieval arm executed or quantify arm contributions.
3. M02 has no CE scores. M03 requires all 10 returned hits to have non-null finite `ce_score` within[0,1], plus reranker compiled/available CPU open proof. Existing `SearchHit.ce_score` is sigmoid-normalized in-pool evidence, **not O8 raw logits**. Missing/NaN/infinite scores invalidate M03; identity/fallback output cannot pass. Record 10 returned scored hits per successful call. Do not claim 20 actual forward calls or 20 observable pool scores: pool 20/depth 20 are configured limits; the SDK does not expose the whole scored pool or model invocation counter. If stronger proof is desired it needs separately reviewed observability, not invented measurements.
4. Retain the observed result-ID/score digest and counts in local raw artifacts. Do not compare whole result order against the fixture's one-ID oracle, synthesize top10 gold, or change an exact-oracle status to verified. Deterministic observed-repeat IDs can be reported, but no first run becomes a self-generated ranking oracle.

## Timing, scheduling and resource observations

- Fixed seed 83710; concurrency 1; four distinct physical NUMA0 cores selected under actual affinity (current profile 0,1,2,3). Record CPU/ISA/host load/affinity/memory/swap, scheduler overlap and relevant environment. Do not wait indefinitely for idle or claim reserved cores. No extra FATHOMDB/RAYON/OMP tuning keys or relaxed benchmark environment checks.
- Five repetitions per cell. For each repetition/cell, open the already-ready store in a fresh owned process; model/store open is untimed and separately observed. Two warmups per each of 20 queries, followed by one timed call for each query in original order. Repetition-major samples per cell:20queries×5=100 timed calls;200 warmup calls. Total two-cell campaign:200 timed + 400 warmup = 600 search calls, with separate explicit setup/read counters.
- Freeze a seed-balanced two-cell order per repetition (five repetitions imply at most one order-count imbalance); persist the order before execution. Serial cells only. Do not compare M03/M02 as a feature-regression pass/fail: their requested CE work differs by design.
- Timer begins immediately before public Engine.search and ends after fully materializing IDs, final scores and ce_score fields, including SDK/native query/model/result conversion. Eligibility/scalar validation and receipt serialization occur after timing. Failed calls retain elapsed/error records but cannot enter a complete-only p95 summary. Open/weights/setup/checkpoint/read-back overhead never enters warmed-query p95.
- Record Linux procfs `VmHWM` in bytes and process CPU time per fresh cell/repetition process, with observer/platform/unit metadata. Missing procfs observations block resource summaries rather than becoming zero. `ru_maxrss` may be recorded separately, with its inherited-high-water limitation; it is not a substitute for the process-owned observation. The high-water mark includes open/model/warmup/query/validation, not a per-query allocation or confidence bound. Record setup-process peak separately. Process maxima and design scratch caps are distinct; no memory ceiling until bounded scratch design and owner review exist.

## Smallest implementation and RED-first verification

A small explicit experiment entry point (proposed `experiments/sdk_mechanical_baseline.py` plus its focused tests) should reuse current fixture decoding, source/asset hashing, setup/provenance helpers and public SDK. Do **not** add a new general benchmark framework or loosen `sdk_benchmark`'s exact-oracle path. Produce a separately named internal result type, proposed `release037.mechanical-baseline.result.v1`: status, mechanical_status, ranking_oracle_status='unverified', exact input/source/options hashes, fixed counts, raw sample blocks, score/degradation diagnostics, readiness/host/RSS attestations and errors. This proposed format is not a currently accepted runner schema or `sdk.result.v1`.

Reuse `benchmark_statistics.analyze_p95` directly with validated per-cell sample arrays, 20 queries, 5 repetitions, seed 83710, resamples 10000. It accepts raw samples independent of the SDK result envelope. The current statistics **CLI** requires sdk.result.v1 and must not be handed this new receipt or a fabricated adapter status. A tiny new wrapper can hash-bind the mechanical receipt, call the existing Python function and emit a distinctly labelled content-free analysis. No changes to the existing stats method, mean CI fields or old receipts are necessary.

RED tests before implementation: strict plan/unknown-option/digest rejection; fixture count/duplicate/static eligibility validation; vector-only readiness selection with nonvector not_declared; result cardinality/duplicate/out-of-scope/nonfinite rejection; M03 missing scores/fallback refusal and M02 unexpected CE refusal; complete fixed query/repetition blocks and predeclared order; fresh output refusal; no ranking-quality/exact status promotion; distinct receipt adapter invokes existing stats function without pretending CLI compatibility. Pure validators may use literal data; SDK integration uses a real database and qualified cached models, never mocked DB, missing-model skip or model-generated gold as proof. Independent adversarial diff review, RED-first `pytest tests/experiments/`, Ruff/Pyright and Markdown/state checks precede measurement. Seq-426 explicitly scopes verification to this experiment-only diff; do not rerun `agent-verify.sh`. The clean `606a99e61` full pass remains the product baseline.

Before indexing a future run, prepare its source-bound measurement.plan.v3/classification sidecar and policy binding prospectively. Numeric timing/resource/checked-count observations are DATA_PLANE; no semantic-control/end-to-end/quality claim. Require clean committed source, immutable source/hash evidence and post-run source verification. Do not repeat the missing-classification or retrospective-oracle trap.

## New campaign approval and handback

Approved budget at seq-426: one campaign/one fresh1k store, no retries; 20 minutes total measurement wall time including setup and all 600 search calls; 300s setup ceiling inside that budget; 30s per-query watchdog; 2GiB fixture/store and 2GiB raw outputs;CPU only, $0; no new build/model download/treatment or 10k retry. Scoped implementation/verification is authorized at seq-426; the earlier45-minute extension is complete and is not charged to this campaign. Stop on invalid configuration/source/readiness, runtime error, count/score failure, resource limit or budget exhaustion. No extra samples until a bound passes.

Handback includes actual command/exit, locked hashes/read state, cell validity, all failure/availability counts, fixed100 timed/20query-block summaries per completed cell, p95 and bootstrap uncertainty, observed process peaks and load limits. The 20 synthetic queries do not establish broad workload quality or power; 10000 resamples do not create more data. Any hybrid/CE absolute ceiling is only a proposal returned for Gate2 review under this explicitly different mechanical contract; memory stays null without scratch bounds. Long-text/token/model performance inputs and independent answerability labels are Slice 20 pilot prerequisites; their absence does not extend Slice 10. Return concrete Slice 20/30 Gate 2 contracts together with the final campaign outcome.

## Installed artifact provenance supplement

The original qualified wheel archive was temporary and is no longer present.
Do not rebuild it, substitute an artifact or claim a fresh archive rehash. Reuse
the installed CPU nativeb335989e and wrapper77a3e9ca that match the previous
qualified control. Bind the owned build receipt, installed native, pip RECORD
and direct_url metadata; verify every hashed installed Python/native package file
against RECORD, and require the historical wheel origin SHA b7908356 to agree
with the immutable qualified receipt. These are installation/source-equivalence
attestations, not new archive or cryptographic model-provenance proof.
