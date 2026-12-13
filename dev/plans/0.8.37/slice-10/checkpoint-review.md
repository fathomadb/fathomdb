---
title: Slice 10 one-attempt readiness checkpoint review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Independent one-attempt 10k checkpoint evidence review

Verdict: APPROVE AS A NON-BLOCKING CHECKPOINT NOT MET. The evidence supports incomplete dense readiness at the unchanged300s deadline on the declared shared CPU venue. It supports no completed10k throughput, successful dense query baseline or memory ceiling. No new measurement, model or test run was performed in this read-only review.

## Witnesses checked

- Executed measurement script `data/0.8.37/slice-10/readiness_once.py`, independently rehashed SHA256 `8d82f1d6e749d3f0ae5f14a0b760f296718a41a6b24048413b36bb1441808bf6`.
- Final receipt `data/0.8.37/slice-10/readiness-10k.json`, independently rehashed SHA256 `e604b95aa759cf46d41809120d65241b1bbb1c4b17365ab7138c28e3797ede1d`.
- Receipt's attempt1,10000 corpus rows,20queries and CPU affinity0,1,2,3 agree with the approved genuine-fixture checkpoint. Script pins genuine scale-10k fixture SHA `ce805de9ad56a1f0e4ef6b5cb0ea357d58495ae0f507b3bb7ffdd1d63c30f81e`, asserts counts, refuses an existing store and executes one write.
- CPU-only open report: Schema41, default BGE small identity/revision and384dimensions, cached model/config/tokenizer events, no CUDA compiled, effective device CPU, no model download time. Provenance and fixture fields are preserved using current helper's canonical provenance builder.
- Timer begins immediately before the single write.10000 committed row cursors observed; write acknowledgement `1.410950678982772s`. The only drain receives remaining positive budget `298.5890451929881s`. Elapsed first-write-to-return observation `300.0001268920023s`; SchedulerError caught and disclosed. No second drain, query run or new ingest attempt appears in the script.
- After the deadline, public projection generation status says observed_boundary10000, ready_through7168, readiness processing, runtime usable, pending_count2832, failed_count0. These are explicit generation facts; ready_through is a watermark, not by itself a vector count.
- Public projection runtime independently reports dense projection embedding and embedder available. Stored mapped-head coverage reports7168 known records, unknown0, no truncation; its population label remains stored_mapped_spans.
- After timing, public get_many confirms10000 expected canonical records. Read-only SQL separately counts7168 distinct doc write cursors in `_fathomdb_vector_rows`; this is explicitly a SQL-observed vector identity count after timing, not relabeled public-SDK API output or an exact simultaneous-at-deadline count.
- Counts are consistent:7168 distinct vector cursors plus2832pending equals10000committed/observed canonical rows. `dense_ready=false`; completed useful_items_per_second correctly null. Exit0 means the observation script completed, not the300s goal passed.
- Process observed peakRSS `316063744B`, process CPU638.183680776s and final process/store size30117895B. Multi-thread CPU time may exceed wall time. RSS includes setup/model/ingest and is a maximum observed process statistic, not a population confidence bound or design scratch ceiling. Store size glob also includes the lock file, a conservative budget count rather than exactly db+WAL+SHM.
- Declared shared-host load_start11.51/9.44/6.02 and load_end9.11/11.31/8.08. Concurrent verification and other peer work limit attribution. This does not estimate isolated Candle capacity or prove a hardware-independent throughput limit.

## Known predicate limitation, no result reversal

The script's readiness boolean requires every projection entry's dense_readiness to equal ready. That includes the bucket projection, whose correct dense_readiness is not_declared because it has no vector arm. Thus the predicate would wrongly reject a hypothetical fully complete store with this mixed declaration set. It should check the declared vector projection(s), alongside generation readiness/runtime/pending/failed, in any future separately authorized campaign.

The actual result does not rely on that defective conjunct: generation is processing with2832pending, dense is embedding, and observed vector cursors7168<10000. Even removing the bucket check leaves readiness false conclusively. Keep the executed script/hash and receipt intact; document the defect instead of retroactively editing the measured artifact or rerunning this one-attempt budget. No correction to the actual checkpoint-not-met verdict is needed.

## Remaining scope and permissions

This is a nonblocking checkpoint under seq-419/424, not a release blocker. Do not raise the300s timeout, run a second attempt or turn7168partially projected rows into a completed10k rate. B04 dense query cells remain unavailable, and B02/B03 oracle-contract blocks are unaffected. The observed316063744B ingestion peak cannot replace the null memory ceiling without a design-derived scratch bound and Gate2 approval. Treatment, quality/attribution claims and publication authorization remain held.
