---
title: Frozen Slice 20 pilot source and cohort contract
status: LOCKED
target_release: 0.8.37
date: 2026-12-13
---

# Pre-policy input lock

Seq-428 authorizes pilot setup. Before selecting stride/cap/preset, freeze the
[locked metadata](input-lock.json), [human-source validation](input-source-validation.json)
and [independent review](input-source-review.md). No model inference, treatment
result, policy choice or agent-created answerability label entered this lock.

- Development250positive/125negative cases and heldout500positive/200negative
  cases have one primary question per unique paper family, with disjoint source
  papers and body hashes. This is a prospective internal family-stratified
  partition of all official splits, not an official-test-only score. Historical
  normalized abstract ingestion and the bounded known-consumption audit remain
  disclosed; no worldwide-unseen or pretraining-contamination guarantee.
- Human nested annotations are unanimous; positive evidence is bound to exact
  original rendered UTF-8 spans. Negatives are not fabricated from absent qrels
  or the earlier broken all-abstain normalization. Raw original archives are
  SHA-bound and the upstream dataset card declares CC-BY-4.0; attribution/source
  URLs are in the acquisition receipt, with raw copyrighted text kept local.
- QASPER unanswerable is relative to its source paper: the primary R3 calibration
  and heldout score-discrimination track must restrict eligibility/context to
  that paper. Never pool all papers and inherit those negative labels. Broad
  ranking hit@10 and end-to-end claims need their own justified candidate pools.
- Performance has20independent papers in each513–2048/2049–4096/4097–8192/
  8193–16384token bucket, all<=64KiB, no heldout-family overlap. No short<=512
  paper is duplicated to invent20independent cases; the genuine short synthetic
  control remains separate. Tokenizer0.20.4, exact pinned bytes, no truncation
  or padding, no special tokens for body-length bins; packed-pair limits still
  account for actual query/special tokens in native O1.
- Window selection uses development data only after this lock. Calibration at
  dev95%answerable recall precedes heldout; FARdelta<=3pp and confidence/recall/
  AUROC diagnostics follow the approved contract.200heldout negatives are a
  finite cohort, not a power guarantee; insufficient precision is inconclusive.

Raw payloads live under ignored `data/0.8.37/slice-20/inputs/locked-v1`.
Qualification/extraction/independent-validator source is retained as non-executable
text evidence with the lock, not a new shipped SDK or generated golden oracle.
