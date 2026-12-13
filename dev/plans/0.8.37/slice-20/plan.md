---
title: FathomDB 0.8.37 Slice 20 execution contract
status: ACTIVE
target_release: 0.8.37
date: 2026-12-13
---

# Slice 20 — raw scores then bounded Best-Window CE

Gate 1 scope is approved at seq-419..423. Seq-426 closes Slice 10 measurement after the final M02/M03 campaign and moves long-body/no-answer input setup into Slice 20. Gate2 implementation and the scoped budgets in this contract are approved at seq-428. The Slice 10 scoped verification exception does not waive native feature verification.

## Source-grounded boundaries

- `rerank.rs::score_pool` receives actual logits, but currently converts per-pair ordinary errors to synthetic0.0; sigmoid then gives0.5. O8 must distinguish a measured zero from this fallback. Cached CE values are presently sigmoid-only by full RecordKey.
- `rerank.rs::blend_ce_norms` min-max normalizes RRF only inside finite top-pool_n, blends sigmoid CE at default alpha0.3, stably sorts that head, and appends the raw-RRF tail unchanged. Preserve these semantics when window scoring/observations are disabled. The scores do not share one global scale, and no global-exact ranking claim follows.
- `search/fusion_stage.rs` has graph seed/final CE passes and a shared per-query cache. Avoid duplicate forwards and duplicate score-population counting across those passes. Do not introduce persistent score caches or a second retrieval executor.
- `candle_reranker.rs` exposes raw score/score_batch,512 packed token slots and MAX_CE_BATCH32. Existing prefix/encode_fast optimization does not compute offsets. The new opt-in route needs offset-preserving original-string windows; keep the existing fast route when disabled.
- `projection_worker.rs` already has an opt-in FATHOMDB_PROJECTION_BATCH path with one absolute batch deadline and per-row fallback. Current scheduler_runtime_threads default2, embedder_pool_size default5; pool workers share a provider. Candle Mean pooling/normalization/identity and strict zero binary flips/L2<=1e-5 existing-store requirements remain authoritative.

## Slice20 — O8 first, then bounded O1

### Approved scope and public contract

1. **O8 observation carrier before O1.** Extend the native per-query CE result/cache to retain measured raw logit, sigmoid score, scoring status and optional exact winner span. Separate measured, ordinary-error neutral fallback, model unavailable, disabled, out-of-pool and budget refusal. Do not retroactively label synthetic0.0/0.5 as inference. Keep old ce_score meaning and disabled ranking unchanged.
2. Provide an explicitly requested score-observation sidecar (exact public names/serialization are proposed in the interface diff, not asserted to exist). Per-hit fields align with returned positions; pool summary is taken over the declared pre-result-truncation CE pool, including losing candidates. Report attempted/scored/failed/unscored counts, population/phase and whether it is complete. Statistics use measured finite raw logits only; unavailable aggregate fields are null with status, never zero. Do not estimate raw logits by inverting sigmoid saturation or call pooled sigmoid values raw scores.
3. Define final-pool statistics separately from whole-query work. Graph seed/final populations can differ; identify phases, reuse the cache for repeated RecordKey+policy+revision, count measured values once per declared population and distinct forward work once per query. A graph-discovered losing candidate cannot disappear from a declared scored-pool denominator. Freeze the admitted CE pool before its RRF min/max blend. O4 group-aware admission later consumes this seam; Slice20 does not implement grouping/exhaustive recall.
4. O1 is opt-in; default remains current head-only behavior. Approved engineering envelope: max_windows2 or4 with deterministic deduplication when the document is short. Head/tail or evenly spaced starts are candidate policies only: lock the long-body and dev/test no-answer inputs BEFORE selecting stride, starts or the primary cap; do not treat these examples as a preapproved tuned policy. Best means maximum actual logit among those sampled windows, not every possible window in the body. Ties choose earliest original-byte start, then end; output hit ties preserve the existing stable candidate order.
5. Approved first-release safety envelope: preserve existing CE-pool controls; O1 permits max_windows in1..4 and max_total_pairs in1..160 across the whole query, including graph seed/final phases. Reject an O1 request whose mandatory one-pair-per-eligible-candidate reservation cannot fit, before starting partial CE work. Cache hits do not consume inference pairs twice. Enforce max4windows/candidate, max64KiB original body/candidate, max16,384 offset tokens/body and max128query tokens, plus an O1-only4096original-query-UTF8-byte refusal before tokenizer initialization, packed query+window<=512 including actual model special tokens. Native checked arithmetic reserves all work before scheduling; cache reuse releases no fictitious quota. Empty/short inputs produce at most one real pair; actual packed-fit short input reuses the old cheap route. No dynamic model/window/tokenizer/truncation policy options in this initial contract.
6. Above-envelope inputs fail with a documented typed request refusal before hidden truncation/unbounded work; explicitly requested O1 never silently becomes head-only while claiming a winner. If any ordinary model failure retains legacy neutral ranking, the O1 observation reports failed/not-fully-scored and cannot claim an exact best sampled window. CUDA/device/strict errors preserve existing typed propagation. The interface/error diff must identify the existing compatible refusal family or explicitly document any new governed code—no invented code is considered approved here.
7. Native windows carry half-open original UTF-8 byte offsets against the exact scored revision/body hash and full record identity. Verify char boundaries and the actual re-tokenized query/passage packed length; tokenizer normalization or substring boundaries must not silently overflow/truncate the declared window. Winner metadata is separate from SnippetV1.scored_bytes, which remains stored-vector head coverage. A300-byte displayed snippet does not automatically contain the entire512-token scoring window. No vector multiplication, schema/WAL redesign, engine abstention verdict or Exact grouping.
8. Add the chosen request/response fields, validation/error semantics and defaults to governed contracts plus Rust/SDK/Python/TS/MCP surfaces that actually expose affected search/rerank routes. Frozen eligibility/context binding stays intact; scoring policy does not replace or loosen it. Pin/wire/codec changes and full-source identity are reviewed in the same slice; explicitly include Rust, Python, TypeScript and intentional MCP parity, documenting any MCP unsupported path rather than silently ignoring the option; no partial enum or silently ignored language option. The implementation mandate includes the in-slice interface/ADR diffs and their independent review; no repeat approval of this scope is required.

### Deterministic pair admission

Window allocation is all-or-refuse; do not silently reduce windows or give early
candidates extra work. With graph disabled, construct the fixed CE pool and
deduplicated sampled-window list, then reserve the entire unique pair set before
any CE forward. Refuse the O1 request if that count exceeds `max_total_pairs`.
For graph seed/final phases, freeze conservative per-phase candidate upper bounds
and reserve their sum times `max_windows` before seed scoring. Do not credit
unknown future cache reuse to admission; if a route cannot expose a sound phase
bound, explicitly refuse O1 on that route until its bounded design is reviewed.
Actual repeated record/policy/revision pairs reuse one query cache entry and one
inference charge. Report reserved upper bound, actual attempted/measured pairs,
phase populations and cache hits separately. Equal logits choose the earliest
original UTF-8 start then end; failed/refused work cannot claim a sampled winner.

### Approved request and response direction for the interface diff

- Existing Rust `SearchOptions` and each supported binding gain optional `ce_observations: bool` (default false) and `ce_windows: CeWindowOptions | None` (default none). `CeWindowOptions` carries required `max_windows` and `max_total_pairs`; policy/stride are fixed by the reviewed, dev-selected preset and identified in the receipt, not arbitrary caller tuning fields in this slice.
- The optional `ce_observations` response sidecar carries per-returned-hit `raw_logit`, `ce_score`, `status`, `winner_span` plus phase-labelled pool summaries (`attempted`, `measured`, `failed`, `unscored`, finite raw-logit min/max/mean/population, completeness and policy identity). The score cache distinguishes measured zero from neutral fallback. Final interface names/codec definitions are part of the reviewed design diff, with typed bounded refusal using the existing compatible request-error family; any new governed error requires explicit documentation.
- Winner spans use original half-open UTF-8 byte coordinates, body/revision identity and deterministic earliest-start/earliest-end tie-breaking. They do not reuse `SnippetV1.scored_bytes`. The same policy must be bound in frozen/evidence-bearing requests, with no ignored Python/TS/MCP options.

### RED-first implementation ladder and hard mechanical gates

A. Preserve the current `encode_batch_fast` offset-free head default exactly; offset-bearing tokenization executes only for explicitly enabled O1. Stage failing native tests for actual-logit vs neutral fallback, nonfinite/length-mismatch refusal, full-pool statistics before limit10 truncation, losing candidates, seed/final cache reuse and truthful disabled/no-model output. Implement O8 in rerank/cache and normal/frozen fusion plumbing; retain raw logits exactly at score_pool, before sigmoid.

B. Stage pure/property tests for Unicode/combining marks/emoji/normalization, exact original substring recovery, empty/overlong queries/bodies, deterministic preset starts/ties, packed512 token budget, global pairs/overflow/memory bound and phase-cache identity. Implement offset/window preparation next to the existing scorer, with no disabled-path full-body tokenization.

C. Stage real-DB current/frozen and graph-seed/final integration tests covering scope/eligibility/revisions, no duplicate forwards, explicit failure/budget status, unchanged legacy results/ce_score, winner-vs-vector-span distinction and SDK parity. Model-free literal test scorers encode independently chosen logits/counters; cached-model native tests prove real model execution separately. Do not mock DB or regenerate snapshots/gold.

Primary source/test seams: engine `rerank.rs`, `rerank/tests.rs`, `search/fusion_stage.rs`; embedder `candle_reranker.rs` and its existing tests; default_reranker_suite/test-hooks suites; binding search/types/codec files and interface docs discovered via cross-cutting checklist. Independent adversarial diff review and affected Rust/SDK/codec/property checks are mandatory. Price the required source-code verification explicitly; the Slice10 experiments-only scoped waiver is not a blanket feature gate waiver.

Mechanical capability can finish without a claimed quality gain. O8 truthful observations, O1 bounded work/exact bytes, identity/eligibility/default parity and interface completeness are hard gates. Promotion of an O1 preset as effective/default-safe waits for the pilot below; failing/inconclusive research does not fabricate acceptance, widen budgets or silently switch defaults.

### Pilot setup, quality and resource acceptance

- BEFORE any stride/cap/policy selection, lock source-family-disjoint dev/test no-answer and512–8k+ long-body inputs and their split/query/text/model/tokenizer hashes. Before any treatment, freeze original .36/source-bound head control and candidate artifact hashes, same model/tokenizer/eligible first-stage candidates, model/profile/read view, native source and requested alpha/pool. Run a fixed-candidate track to isolate CE from candidate recall; an end-to-end track is explicitly separate. Graph disabled for primary pilot; native graph mechanics still tested. No paid reader/judge/model downloads.
- **Performance text lock:** fixed authorized/public source text hashes/license, actual tokenized buckets fitting512 packed tokens /513–2048 /2049–4096 /4097–16,384 under the proposed envelope, query/body distributions and window starts. Latency texts do not need answerability labels. Freeze up to20query blocks/bucket,5repetitions,2warmups,seed83710, identical serial four-core profile and prospective order. No spontaneous sample expansion.
- **Quality lock:** independently curated dev/held-out source-family-disjoint late/head/no-answer cases, label/provenance/license and qrel hashes; consumed historical experiments are not untouched held-out evidence. Proposed budget ceiling250answerable+250negative dev and500+500held-out is an input acquisition ceiling, not a power guarantee. Smaller valid cohorts may produce inconclusive diagnostics; no agent-generated answerability gold. Select one primary window preset on dev; other caps are diagnostic absent prospective multiplicity control.
- R3 stays owner-locked: calibrate each policy separately to the highest dev threshold attaining>=95%answerable recall with ties accepted together; insufficient scoreable positives is infeasible, missing held-out scores are nonacceptance. Freeze before held-out; report FAR delta<=3pp, actual held-out recall, paired uncertainty, availability and AUROC diagnostics. Approved stronger evidence rule (seq-428): one-sided95%upper delta<=.03 pass, lower>.03 fail, otherwise inconclusive; paired-discordance Clopper–Pearson union bound with .025 per tail for independent families, predeclared cluster method otherwise. Do not force held-out recall to95 or turn this caller-calibrated experiment into engine abstention behavior.
- Proposed quality-claim target remains late-evidence hit@10 +10pp, head loss<=2pp, with paired intervals/discordant counts and fixed candidates; no general benefit claim from direction/noise alone. These empirical promotion criteria do not block truthful O8 or mechanically correct opt-in window capability. If no-answer evidence fails/unavailable, preserve default head policy and report the promotion/claim gate unclosed.
- Reuse actual M02/M03 controls only where operation/options/input length match. M02/M03 short1k synthetic bodies cannot set long-text caps. Measure head-only controls on the locked performance texts **before** window treatments. Proposed p95 envelopes: cap2<=2x matched long head, cap4<=3x, exact packed-fit one-window<=1.02x, disabled<=1.02x. Same-query paired cluster inference uses the existing analyzed method; upper ratio<=limit pass, lower>limit fail, otherwise inconclusive.20blocks/100calls cannot establish narrow2% effects reliably; an inconclusive result is not a pass or a reason to keep rerunning.
- Absolute cap for each approved workload =ceil0.1ms(multiplier*its measured one-sided upper head p95), frozen and returned for review before its treatment. Record observed RSS separately; before treatment calculate checked maximum offset/window/body/score scratch bytes and propose RSS baseline observation+that bound as an operational ceiling, not a population guarantee. Token/window batches remain<=32. If no credible scratch bound or matched control exists, the resource-pilot cell is blocked, not the entire mechanical design.

Approved scope/budgets (seq-428): implementation4–8engineering days as forecast; perform the required owned affected/full native-source verification under this approved implementation scope. Pilot setup is permitted within Slice20 but measurement needs fixed input/resource-lock review; propose one CPU campaign<=120minutes total,<=2GiB local inputs/stores+2GiB receipts,$0,no model downloads/no GPU/10k attempt. Stop at missing inputs, wrong identity, false spans, budget breach, unexpected numerical error or fixed sample exhaustion. Default remains head; shipping/promotion decisions state exactly which mechanical and empirical gates passed or remain unavailable.

## Final Slice10 mechanical control references — approved narrow caps

| CPU control | p95 | One-sided upper p95 | Proposed absolute p95 ceiling | Observed process VmHWM |
| --- | --- | --- | --- | --- |
| M02 hybrid, CE disabled | 66.406262ms | 69.714900ms | 71.2ms | 322,281,472bytes |
| M03 hybrid, CE20/pool20 | 99.129646ms | 109.233567ms | 111.5ms | 322,334,720bytes |

Source: [final mechanical receipts](../slice-10/mechanical-campaign-receipt.json),
clean candidate `a46560ecc28e9927aaecaa54407d594b85320fed`. Formula is
`ceil_to_0.1ms(1.02 * upper_p95)`. Seq-428 approves these short-body,1k,limit10
control caps; they are not general SLOs. Ranking remains
unverified. They do not prove a paired2% regression budget, long-window latency
or memory bounds. Memory ceilings stay null; design scratch bounds belong to
the affected feature slice. The separately approved lexical-only3.7ms reference
remains unchanged. Freeze matched controls/inputs before any treatment, and retain
the slice's explicit paired-ratio uncertainty/inconclusive rules.
