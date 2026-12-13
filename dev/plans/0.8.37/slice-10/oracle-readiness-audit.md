---
title: Slice 10 oracle readiness audit
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 oracle and one-attempt readiness audit

Read-only followup; no models/builds/measurements and no checkout changes.

## Exact oracle conflict is real

`experiments/sdk_benchmark.py:1007` `_check_oracle` requires exact entire per-query ordered-ID map equality. It does not test membership, top1 prefix or recall. `latency_capacity` requires a verified exact operation oracle. Retrieval results without verification have latency fields removed by `_publishable_metrics` at1030.

`experiments/prepare_track1_track4_fixtures.py:412–479` generates the cached scale files: unique literal `uqueryNNNz` occurs in one canonical body, each operation oracle is a one-ID list for every query, despite declaring both searchable and vector projections. The cached 1k and10k files each contain20 queries and respectively1000/10000 documents, and the oracle keys include engine.search_text_only, engine.search_projected_text, engine.search.

B01 lexical limit10 can correctly return one exact token match and pass its one-ID oracle. B02/B03 dense hybrid limit10 generally returns ten because vector similarity can add semantically close nonliteral docs; CE reranks a bounded pool and does not transform limit10 into an exact-token filter. Their one-ID fixture oracle is not a valid expected complete result list for that workload. Actual engine output must still be checked; this source fact is a planning blocker, not a fabricated observed failure.

Narrow truthful handling:

- Keep B01 limit10 and existing exact oracle, preserving the approved protocol.
- Keep B02/B03 approved limit10 cells explicit `BLOCKED_ORACLE_CONTRACT` unless already-existing independent exact oracle assets for that precise workload are discovered. A blocked run can report raw diagnostic observations but cannot supply a verified cap/control result.
- Do not regenerate gold/oracles from measured outputs, change `_check_oracle` to prefix/membership, strip the oracle to publish timings, substitute limit1, or add restrictive filters while calling it the same cell.
- An explicitly identified optional limit1 diagnostic (with unchanged gold and verified exact output) may inform investigation, but measures a different result limit and cannot satisfy or derive the requested limit10 cap. It is not needed to finish the honest initial checkpoint handback.
- Existing `sdk_benchmark` runner store reconstruction per repetition and exact-oracle check are real contract constraints. A separately observed public-SDK diagnostic can remain unverified evidence with direct result counts and degradation reporting; do not label it runner-certified or claim it satisfies missing controlled cells. Any protocol adjustment should be explicit in the evidence addendum and independently reviewed.

## Genuine 10k exactly once

The existing runner calls `_prepare_repetition` for each repetition, rebuilding a fresh store and invoking a fixed `engine.drain(timeout_s=300)` (`sdk_benchmark.py:1292,1428`). Using a five-repetition suite for B04 would violate its one-fresh-store-attempt budget. The helper also wraps creation/open/configure inside its ingest timer and does not expose a separate write acknowledgement, so its ingest_to_ready metric is not the approved first-write-to-readiness boundary.

Use one fresh, standalone owned-wheel Python process and existing public SDK for this checkpoint, with an explicit execution receipt rather than claiming it was the five-repetition runner cell. No new SDK/product behavior or benchmark framework is needed:

1. Rehash the pinned genuine scale-10k JSON; require exactly10000 corpus entries and20 query entries, unique logical IDs and the committed input digest. No staging helper or --smoke.
2. Prepare a fresh scoped bench store through `Engine.open(path, config=EngineConfig(scope_policy=ScopePolicy.single('bench')), use_default_embedder=True)` on the already-source-bound CPU-only wheel. Confirm CPU device/model resolution from open_report and cached assets before timing. Configure the fixture's exact projection declarations with existing `ProjectionSpec`, mapping fixture vector role to searchable exactly as current `_prepare_repetition` does.
3. Preserve fixture body/kind/source/logical-ID/properties/validity and provenance construction (the current helper's canonical provenance builder can be reused); do not trim or invent content. Load/setup stay outside the ingest interval.
4. Start monotonic/perf_counter timer immediately before the one `engine.write(all_10000_rows)` call. Capture returned WriteReceipt and acknowledgement duration. `len(receipt.row_cursors)` is a direct committed write-row count; record10000 only if it is observed.
5. Keep the total first-write-to-dense-ready deadline300seconds. After write acknowledgment compute positive remaining budget `300 - elapsed` and pass that to public `engine.drain(timeout_s=remaining)`. `drain` accepts float in `src/python/fathomdb/engine.py:682`; never pass zero because zero may be unbounded. If no budget remains, report timeout without another attempt. If choosing the exact fixed300s drain instead, disclose that it is a drain-only budget and do not call the total interval <=300 unless its measured value actually is.
6. Immediately capture `read.projection_generation_status(engine)` and `read.projection_status(engine)` after drain or exception. Required evidence: readiness ready, runtime usable, pending_count '0', failed_count '0', vector declaration dense_readiness ready, runtime embedder available. Public generation counts are decimal strings, not integers (`types.py:338–354`, `read.py:112`). Record errors/timeout and incomplete counters even if drain raises. Do not issue a second drain or wait longer until success.
7. Public `read.get_many` over fixed bounded batches can verify every expected logical ID after the timing boundary; alternatively `freeze_read_context` plus `read.canonical_page` (limit<=250) can count all10000 active canonical rows. Record counts/digests only, no source payload. The projection_status stored-head coverage can provide an observed record count if available, but its `records` denotes stored_mapped_spans, not literally vector rows. If cold/unavailable, report ready_vector_count unmeasured; never equate input row count with a measured vector table count.
8. Standalone process records `resource.getrusage(RUSAGE_SELF).ru_maxrss` with platform conversion (Linux KiB times1024) and process CPU time. This is peak of that process including open/model/config/ingest, not a sampled allocation maximum or a confidence bound. An external owned /usr/bin/time receipt can independently witness it. Record database+WAL+SHM byte counts and enforce approved storage budget. Never kill peer processes.
9. Persist a partial receipt in a finally/error path and ensure one store creation/write attempt. If total timeout/incomplete readiness, no B04 dense query measurements. If complete, any subsequent query observations must be separately labeled; no five new ingests. This checkpoint is nonblocking and cannot repair B02/B03 oracle mismatch.

The expected cap addendum may therefore contain a verified lexical baseline, one truthful10k readiness checkpoint, and explicitly unavailable hybrid/CE caps. That is preferable to weakening or fabricating oracle guarantees.
