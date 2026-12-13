---
title: FathomDB 0.8.37 Slice 30 execution contract
status: PROPOSED
target_release: 0.8.37
date: 2026-12-13
---

# Slice 30 — bounded Candle CPU profiling and tuning

Gate 1 scope is approved at seq-419..423. Seq-426 closes Slice 10 measurement after the final M02/M03 campaign and moves long-body/no-answer input setup into Slice 20. This concrete feature plan is proposed for Gate 2 review; feature implementation is not authorized by the experiment-runner approval. The Slice 10 scoped verification exception does not waive native feature verification.

## Source-grounded boundaries

- `rerank.rs::score_pool` receives actual logits, but currently converts per-pair ordinary errors to synthetic0.0; sigmoid then gives0.5. O8 must distinguish a measured zero from this fallback. Cached CE values are presently sigmoid-only by full RecordKey.
- `rerank.rs::blend_ce_norms` min-max normalizes RRF only inside finite top-pool_n, blends sigmoid CE at default alpha0.3, stably sorts that head, and appends the raw-RRF tail unchanged. Preserve these semantics when window scoring/observations are disabled. The scores do not share one global scale, and no global-exact ranking claim follows.
- `search/fusion_stage.rs` has graph seed/final CE passes and a shared per-query cache. Avoid duplicate forwards and duplicate score-population counting across those passes. Do not introduce persistent score caches or a second retrieval executor.
- `candle_reranker.rs` exposes raw score/score_batch,512 packed token slots and MAX_CE_BATCH32. Existing prefix/encode_fast optimization does not compute offsets. The new opt-in route needs offset-preserving original-string windows; keep the existing fast route when disabled.
- `projection_worker.rs` already has an opt-in FATHOMDB_PROJECTION_BATCH path with one absolute batch deadline and per-row fallback. Current scheduler_runtime_threads default2, embedder_pool_size default5; pool workers share a provider. Candle Mean pooling/normalization/identity and strict zero binary flips/L2<=1e-5 existing-store requirements remain authoritative.

## Slice30 — bounded Candle profiling/tuning, no new identity

### Concrete scope, baseline and selection

Run independently after Slice10, serialize any shared-host timing with Slice20/M02/M03 and retain one writer. Freeze qualified .36 CPU native/model/tokenizer/features, existing mean-vector/profile semantics, fixed genuine1k corpus/readiness fixture and first-write boundary, actual CPU/core/ISA/load and complete readiness. Do not extrapolate short synthetic1k throughput to arbitrary long documents or repeat the10k checkpoint. B04 did not establish ~24useful completed items/s:7168post-deadline vector cursors divided by300 is partial progress, not completed10k ready throughput; completed useful_items_per_second remains null. Long-text performance inputs can be added only with their own fixed text/token hashes; labels are unnecessary for this efficiency study.

Profile tokenizer/forward/queue/SQL/ready time only where directly observable; otherwise record unmeasured. Minimal first grid (four configurations including control, not a Cartesian sweep): C0 defaults(batch off,scheduler2,pool5); C1 existing projection batch switch on with other defaults; C2 batch on+scheduler1/pool5; C3 batch on+scheduler2/pool2. Public EngineConfig knobs are supported; do not describe pool workers as cloned model instances. These are proposed treatment settings, not newly allowed environment overrides in the existing SDK benchmark. Use a narrowly declared experiment path/config and independent review instead of weakening its ambient-environment rejection. Rayon/padding/code optimizations require evidence and a reviewed amendment after this bounded grid, not automatic extra trials.

For three predeclared repetitions/configuration create fresh1k stores and matched model-warm state, balanced fixed-seed configuration order, one first-write-to-ready interval and separate write acknowledgement; record committed/eligible counts, ready/pending/failed plus valid canonical/vector coverage, CPU-time and process peaks. A ready=false or timed-out store contributes an explicit failure, never inflated useful throughput. Primary metric =1000useful fully-ready rows / measured first-write-to-ready seconds; query embedding remains secondary. Both M02(hybrid CEoff) and M03(head CE20/pool20), limit10, fixed20queries/read view are mandatory whole-query p95 guardrails, separate from the primary throughput target; do not show a throughput gain by hiding query contention or CE overhead. Freeze5query repetitions/2warmups, fixed ordering and eligibility/expected-ID mechanical checks before measurement, using the same qualified result contract as final Slice10 M02/M03. Preserve ranking-unverified labeling. Measure matched C0 control within this campaign; old provisional lexical3.7ms is not a hybrid/CE cap. Keep controls interleaved under current load; no indefinite idle-host wait.

### Hard acceptance versus20% target

Hard gates: complete bounded profiling/tuning receipts, truthful missing counters, preserved model identity/Mean pooling/L2/centering/tokenization/readiness/deadline rules, zero binary sign flips and uncentered L2<=1e-5 on the existing compatibility probes, old-store reopen with uncached probes, same eligible retrieval/evidence outputs and no new None-open model/network work. Existing embedder batch max-absolute tolerance1e-4 is **not** sufficient proof for the engine's stricter compatibility contract. A batch candidate failing strict equivalence is rejected, not relabelled same identity or excused by speed. No ORT/int8/native distribution, new profile/identity, model upgrade or relaxed compatibility threshold.

Stage failing tests for any actual code correction before implementation. Reuse existing actual-provider batch/single and engine vector_equivalence tests; add real-store fresh/reopen/profile-mean/frozen-query checks plus invalid batch length, row-fallback deadline, cancellation/close, saturated dispatcher and partial-failure tests where changed. Do not invent a bug just to add code: a negative profiling result can complete this selected core deliverable with documented best setting/default unchanged. Independent diff review and appropriate feature-source verification are priced separately.

>=20% primary useful-throughput improvement is a target, not a release blocker (seq-420). Select only configurations passing strict correctness and predeclared resource/latency constraints; report every attempted config and paired control deltas/uncertainty. No post-hoc primary-metric switch. Default-on promotion requires zero binary sign flips and uncentered L2<=1e-5 on an UNCACHED reopen of an existing .36 store, repeatable positive evidence, bounded RSS, and nonregressed p95 for BOTH matched M02 and M03. Proposed quantitative p95 evidence rule is upper paired candidate/control ratio<=1.02, lower>1.02 reject promotion, otherwise inconclusive (fixed samples); this2% margin is a prospective proposal, not an already owner-locked Candle SLO. No phase/operation may be silently substituted. Absent/inconclusive evidence leaves default unchanged; document any opt-in or negative result explicitly. No automatic gate is satisfied by an old .35 number, mean latency or increased timeout.

Proposed tuning timebox:1–2engineering days, then close honestly even if the20% target is unmet. Proposed new measurement budget: <=4configs×3fresh1k stores, one CPU campaign<=60minutes including failed cells and controls, fixed seed83730, one declared four-core profile,$0,2GiB stores+2GiB raw receipts,no extra samples/configurations or10k retry. Use first-write-to-ready300s maximum per1k cell inside that campaign (not a promise to achieve10k/300). Before tuning, freeze operational per-cell RSS/scratch and query-p95 bounds from its own controls/design; memory unknown stays blocked for default promotion. Ship no numerical improvement claim if20% is not supported, but close Slice30 when bounded study and preserved-identity engineering acceptance are complete.

### Interactive contention guard before default promotion

Measure both ready/idle queries and queries overlapping a fixed background
projection backlog; an after-drain-only p95 cannot demonstrate contention safety.
In Slice30 setup, freeze a matched mixed fixture, write size/order, query schedule
and filter/read view. Keep the original query-eligible1k documents isolated by
an existing declared kind/property filter while projecting a separately identified
background cohort in the same runtime. Verify eligibility and expected literal
targets throughout; record backlog/projection counts at query boundaries. Compare
C0 and each candidate under the same predeclared mixed workload, including failed
or incomplete cells, within the four-config/three-repetition/60-minute ceiling.
Do not treat different dense populations, variable padding inputs or unconstrained
extra threads as a matched query-latency control. If a stable mixed control cannot
be established, default-on contention safety stays unproved and defaults remain
unchanged; bounded profiling can still close. This setup is Slice30 work.

## Final Slice10 mechanical control references — proposed caps

| CPU control | p95 | One-sided upper p95 | Proposed absolute p95 ceiling | Observed process VmHWM |
| --- | --- | --- | --- | --- |
| M02 hybrid, CE disabled | 66.406262ms | 69.714900ms | 71.2ms | 322,281,472bytes |
| M03 hybrid, CE20/pool20 | 99.129646ms | 109.233567ms | 111.5ms | 322,334,720bytes |

Source: [final mechanical receipts](../slice-10/mechanical-campaign-receipt.json),
clean candidate `a46560ecc28e9927aaecaa54407d594b85320fed`. Formula is
`ceil_to_0.1ms(1.02 * upper_p95)`. These are proposed short-body,1k,limit10
control caps for Gate2 acceptance, not ratified general SLOs. Ranking remains
unverified. They do not prove a paired2% regression budget, long-window latency
or memory bounds. Memory ceilings stay null; design scratch bounds belong to
the affected feature slice. The separately approved lexical-only3.7ms reference
remains unchanged. Freeze matched controls/inputs before any treatment, and retain
the slice's explicit paired-ratio uncertainty/inconclusive rules.
