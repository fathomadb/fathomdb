---
title: Slice 20 initial local input audit and source recovery
status: RECORDED
target_release: 0.8.37
date: 2026-12-13
---

# Slice20 prospective input audit — no policies selected

Read-only bounded inspection of repository engineering/configuration sources, known primary-checkout corpus-data and user-owned benchmark/HuggingFace cache paths. No network/downloads, model inference, pilot runs, labels generated, gold rewritten, source/checkout edits or stride/cap selection. File hashes/counts and metadata are frozen in `/tmp/fathomdb-037-s20-input-inventory.json`. This is a prospective audit inventory, **not a successful independent dev/test quality lock**.

## Performance text is available, exact token bins still pending

- Primary `data/corpus-data/raw/qasper.jsonl`:1585normalized papers, per-row CC-BY-4.0+hf:allenai/qasper@fdc9d821 provenance, body318–2095UTF8bytes. These are short/abstract-like bodies, not genuine8k-token papers; they cannot fill the full requested long-text envelope.
- `raw/qaconv.jsonl`:1250documents, per-row BSD-3-Clause/provenance,343–17199UTF8bytes. Potential short/intermediate controls; prior consumption means latency-only reuse, not untouched quality evidence.
- `raw/qmsum.jsonl`:600documents,96–147260UTF8bytes;156bodies>=32768B,60>65536B, hence96bodies in32768..65536B. These include genuine long original normalized meeting text, not padding/repetition, and are plausible8k+performance candidates once the actual pinned tokenizer confirms lengths and the source chain is admitted. License tag is `LicenseRef-QMSum-MIT-with-upstream-chain`, not blanket MIT. Existing acquisition code explicitly distinguishes MIT annotations from AMI CC-BY4/ICSI NC/other source text restrictions; keep payloads external and review selected-row provenance/permission, rather than claiming all transcript text is MIT.
- `raw/longmemeval-cleaned/longmemeval_s_cleaned.json`:500existing long conversation cases,277383467B,SHA d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442. Local LICENSE.txt is MIT, copyright2024DiWu, hash in inventory. Oracle variant also exists500rows. These are already used historical sources: permitted performance input candidates with exact source/session rendering and ID/body hash lock, not fresh quality proof. Thirty `_abs` IDs occur, but no independent label semantics/source annotation verification was established; do not manufacture no-answer labels from an ID suffix.
- TimeQA dev/test easy/hard local JSONL contexts contain genuine long text (max~79–88KiB). Repository CORPUS-01 declares BSD-3-Clause at dataset level; local primary license copy/selected passage chain not found in this audit. Registered license alone is insufficient for a fully qualified new text-source lock.

All length numbers above are **bytes, not tokenizer counts**. The exact pinned TinyBERT/BGE tokenizer file is cached (d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66), but the owned environment has no Python tokenizers package. No substitute token counter or foreign venv was borrowed. Freeze the selected licensed text IDs/body digests, render rule and model/tokenizer revision; use the model-free native pinned tokenizer to inventory512–2k/2–4k/4–8k+bins before policy selection. Do not claim byte lengths prove those bins, silently truncate above an approved body cap, synthesize long text by duplication or derive quality labels from these performance pools.

## MuSiQue: real explicit labels, but strict independence still fails

Local `raw/musique_dev.jsonl` has4834rows, SHA3cff37fd7221506a343a125cf7ca20aab7cd09877e376122da9627e1b935b26f,2417explicit answerable=true and2417false. Cached upstream validation Arrow at revision22873a405dd809893b22ada0b499299fb612d2df has the same ordered IDs/answerability, plus original question_decomposition IDs. This is genuine upstream label metadata, not unjudged qrels or agent inference.

Actual historical consumed witnesses:

- Primary `dev/plans/runs/0.8.2-m1-verdict-gpt54.checkpoint.json`:300qid records, SHA b316bb8340819c546542ef7dd69b7d832157d18813c15435293a753ba51f43b3.
- `0.8.2-m1-verdict-n300.checkpoint.json`:300qid records, SHA bc8cd5952f3e0a143738a06759a0bb6600746bcaba09230caa5f998416740c8e.
- Existing .35bench `fixtures/track3/musique_100/queries.json`:100IDs, SHA5b208016b309fafc14d218dfe166a98adc9765d5f3f05b6ad167dddc318f2fe9.

Their union is382distinct consumed questions (sorted-ID digestce050b0d7ceb823db5e83602aff9bfa986b691e0a920a116f80a91428048e4a7). This is a minimum known consumed set, not proof no other historical experiment saw a remaining row.

Unioning questions that share any original decomposition ID or identical normalized question produces544families. Excluding every family touched by those382consumed IDs excludes201families and leaves343families,1432rows(716positive/716negative). These are **not**1432independent families or a qualified untouched split.

Adding the stronger source-text edge for any shared normalized original paragraph (including supplied distractors) connects all4834rows into ONEcomponent. Because that component includes consumed questions, strict whole-source-family exclusion leaves zero eligible rows. A split of the343decomposition-only groups would therefore silently relax the existing independent-source rule. Do not adopt it or claim a dev/test lock without an explicit revised family-unit/risk contract. Context pruning/reconstruction would change annotation meaning and is not authorized by this audit.

License gap: repository CORPUS-01 declares CC-BY-4.0, but cached dataset_info license field is empty and no local upstream dataset card/README/license copy was located in bounded known caches. Source revision and actual payload are pinned; primary licensing evidence is still needed. Root may obtain permitted read-only primary metadata under its actual authorization, but this delegated task made no network call.

## QASPER original annotations: specific unavailable-source gap

Only the normalized1585paper bodies and7993QA rows were found under known corpus-data/raw/downloads/eval, bounded HuggingFace cache and /tmp QASPER-name searches. No original qasper-train-v0.3.json, qasper-dev-v0.3.json, qasper-test-v0.3.json, source tgz or Arrow source was located.

`tests/corpus/scripts/acquire_qasper.py::iter_rows` fetches the public train-dev/test tgz directly into memory and never archives it; `_section_pairs` accepts a dict while original JSON full_text commonly has another structure. `_answer_records(list)` retains outer answer wrappers while `_answer_text_and_type` looks for inner answer/unanswerable/evidence fields and defaults to abstain. Actual normalized7993rows are ALLanswer_type=abstain with emptyanswers/emptyevidence; all bodies are short. This strongly flags schema-conversion loss rather than7993verified human-negative judgments. The normalized rows lack original `answer.unanswerable` witness fields, so their true original answerability cannot be recovered safely from cached outputs alone.

Do not use these all-abstain rows as a negative cohort, derive positives by guessing, or manufacture labels from question/answer text. Recovering original human annotations would be decoding existing human gold rather than generating new gold, but the actual original payload is missing and new downloads are currently outside this task. A primary original annotation asset and valid paper-level source-family/consumption audit are required before a QASPER dev/test lock.

## Immediate action boundary

Mechanical O8 truthful-score/cache/status implementation and its fixed literal/native invariants proceed independently. Freeze this inventory with quality-lock status BLOCKED, null dev/test/labels/license digests and cap_stride_policy_selected=false. Long-body performance/bin locking and independent no-answer cohorts must be completed before stride/cap-policy selection or held-out quality/no-answer treatment runs. Failure to locate a valid cohort is an input gate, not permission to reclassify consumed gold, count unjudged as negative, weaken source independence, multiply cases or call a quality result passed.

The initial gaps above were followed by bounded authoritative QASPER source recovery under seq-428. The final [input lock](input-lock.json) and [independent source review](input-source-review.md) supersede the initial quality-blocked inventory; the eligible no-answer domain is each case’s source paper only. No model score or window policy was inspected before this lock.
