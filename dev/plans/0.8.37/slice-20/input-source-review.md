---
title: Independent source-domain QASPER input lock review
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Independent QASPER prospective input-lock review

Date: 2026-12-13. Read-only independent review of the authoritative source
archives/acquisition/card, qualification and selection helpers, draft payloads,
metadata and validation receipt. No downloads, model execution, treatment/policy
outputs, tracked changes or relevance-gold generation were performed.

## Verdict

**APPROVE — source/human-label extraction and prospective input lock only.**
No P1/P2 source-lock findings. This is not approval of a candidate pool, O1
stride/cap policy, statistical power, empirical quality claim or model threshold.

## Independent checks

1. Re-ran the supplied pure source/tokenizer validator in the checkout-owned
   environment: PASS for 1,075 quality rows, 2,067 original evidence spans and
   80 performance rows. No embedding/reranking model was imported or called.
2. Independently reconstructed all 1,585 original paper bodies from archive
   members, without relying on the prior candidate list. Rendering retains title,
   abstract, all section headings/paragraphs and figure/table captions; null
   headings map to empty strings and joining is exactly two newlines.
3. Rehashed the archives, primary dataset card and cached tokenizer; all match
   the pinned metadata and acquisition receipt. Actual tokenizers version is
   0.20.4, with padding/truncation off and document/query counts excluding special
   tokens. The dataset card explicitly declares CC-BY-4.0 and expert annotations;
   the receipt preserves the returned card repository commit and archive URLs.
4. Reconstructed eligible human-labeled cases directly from nested source flags,
   rejecting missing/nonboolean/disagreeing annotations. Positive cases require
   each annotator's nonempty evidence list to match exact rendered bytes. The
   labels are copied human annotations, not inferred negatives or agent answers.
5. Independently repeated family grouping and deterministic negative-priority
   primary-question selection, SHA256 role ordering and class cutoffs. Exact
   selected development/heldout case sets and family order match the payloads.
   There are 375 development rows (250 positive/125 negative), 700 heldout rows
   (500 positive/200 negative), and 1,075 unique quality source families.
6. Checked 3,644 exact human-flag/evidence JSON-pointer witnesses and the earliest
   exact evidence occurrence byte policy. Cross-development/heldout full-body
   hash overlap is zero; performance/heldout body-hash overlap is zero.
7. Independently reconstructed the performance selection: 20 families per each
   513–2048, 2049–4096, 4097–8192 and 8193–16384 token bucket, all within 64KiB.
   Performance rows contain no answerability/evidence labels and exclude all
   selected heldout families. No scarce <=512 paper is replicated to invent
   independent query blocks; existing synthetic short controls remain separate.
8. Payload digests match exactly:
   - development: `849b71ee1b0db9793a617df935cfab6e351c087f2b68b5f6eaaa3061c8562aa1`
   - heldout: `39508033113b914507d60075010f347bcf149d74b0d830856c6462847a08f435`
   - performance: `ab4f979902c51f63d5ae376d908cbdb8d04e23df3bdae93669cc30d52c073bcb`
   All three draft JSONL files have mode 0600.

Independent reconstruction receipt:
`/tmp/fathomdb-037-qasper-independent-validation.json`.
The reconstruction helper is `/tmp/fathomdb-037-qasper-review-reconstruct.py`.

## Required interpretation and later-lock boundaries

- This is an internal prospective paper-family-stratified split across all
  official source splits, not the official QASPER test protocol. That departure
  is explicit; no official-test-only or worldwide-unseen claim is supported.
- Legacy abstract ingestion is disclosed. The actual legacy-ID mapping and
  432-file known portable metadata audit are bounded historical evidence, not
  proof against untracked prior consumers, corpus-level indirect references,
  external model training or all possible historical exposure. No QASPER
  references were found in the bounded run/config source search during review.
- Human **unanswerable is source-paper-relative**. A future quality/candidate
  manifest must retain each case's source-paper eligible/context domain, or
  independently justify labels for a broader retrieval domain. A question
  unanswerable in its annotated paper is not thereby unanswerable in every
  other paper. The presently open candidate-pool lock must settle this before
  any quality run or no-answer policy claim.
- Full-body token buckets do not prove packed query+passage fits the 512-token
  scorer boundary, do not define sampling starts, and do not prove the presence
  or retrieval of late evidence. The locked source/evidence witnesses support
  prospectively declared position strata and later scorer correctness checks;
  do not change cases after observing model outcomes.
- Keep heldout labels isolated from policy implementers. Dev policy/threshold
  selection must precede the single heldout evaluation; no sample expansion,
  question replacement or hidden resplitting until a desired result appears.
- Two hundred heldout negatives do not guarantee enough precision for <=3pp
  false-acceptance acceptance. Underpowered evidence remains inconclusive.
- Retain raw data only under ignored isolated inputs, preserve exact payload
  hashes on copying, and lock the final path-adjusted metadata separately.
  No source/license payload or heldout labels should be committed merely as a
  convenience for implementers.

These limits are consistent with the draft's source-only approval boundary and
open candidate/pilot manifest. No outcome was inspected to select this sample.
