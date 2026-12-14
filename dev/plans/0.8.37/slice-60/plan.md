---
title: FathomDB 0.8.37 Slice 60 bounded empirical checkpoints
status: APPROVED
target_release: 0.8.37
date: 2026-12-14
---

# Slice 60 — four non-blocking measurement checkpoints

## Authority, dependencies and Slice Prep

Seq-419 makes adapter-first graph, attribution/risk curves, unchanged 300 s / 10k
readiness and a standalone int8 pilot non-blocking checkpoints. No checkpoint
may create product scope merely because a result is interesting or a target is
missed. This draft awaits its concrete manifest/plan gate. Depend on Slice 10
and the relevant Slice 20/30/40 features; run only cells whose actual prerequisites
are complete. Missing datasets/assets/hardware produce a bounded unavailable
receipt, not indefinite waiting or a fabricated success.

Goals are evidence for product claims and future decisions. Non-goals are a new
engine graph ranking pipeline, changed traversal ordering, paid readers/judges,
engine abstention, production ORT integration/packaging, altered Candle identity,
weakened compatibility probes, a longer10k deadline, or a future release-slot
commitment. Standard remains appropriate for experiments; native distribution,
CUDA/ABI or admission redesign would require a new approved scope/ceremony.

## Proposed hard timeboxes and spend

These are concrete Gate 2 budget proposals, not a new authorization or an
extension of Slice 10. One engineering day means at most 8 hours of active work.
Each checkpoint closes independently when its timebox ends, even if the target
is unmet. Reserve source-bound clean-run verification separately; never expand
samples or a tuning grid until a desired result appears.

| Checkpoint | Active engineering ceiling | Measurement ceiling | Spend and retry rule |
| --- | --- | --- | --- |
| 60A adapter-first graph | 1 day | 1 CPU-hour on fixed retrieval cohorts | `$0`, one predeclared campaign; no new engine slice |
| 60B span attribution/risk | 1 day | 1 CPU-hour of retrieval/packaging and offline analysis | `$0`; reader/judge calls require a separate paid cohort approval |
| 60C 10k readiness | 0.5 day | One genuine 300 s first-write-to-dense-ready attempt plus bounded validation | `$0`, no second drain/attempt and no timeout increase |
| 60D standalone int8 | 2 days | At most2 CPU-hours, including fixed export/validation/profile cells | `$0`, one locked grid; unavailable assets or unsupported ISA close the cell unavailable |

Before each run, lock exact source/native/model/data/label hashes, transformations,
query IDs/splits, source-family disjointness, controls, seed, candidate/pair/thread
caps, wall/storage/RSS limits, affinity and operation boundary. Predeclare the
measurement classification and claims. Lock acquisition/download permissions and
stop if absent; an experiment timebox is not blanket network or host permission.

## Draft needs, requirements and acceptance

| Requirement | Acceptance evidence and claim limit |
| --- | --- |
| R37-GRAPH-CONTROL | Same-candidate adapter-only comparison precedes any engine attribution; bounded work and paired uncertainty reported |
| R37-ATTRIBUTION-CONTROL | Corrected Track 1 span-preserving adapter is a separate control from helper/engine treatment; exact packaging remains mechanical |
| R37-RISK-CURVE | Caller policy is calibrated only on dev; R3 test false acceptance and recall/uncertainty are reported without engine abstention claims |
| R37-READY-CHECKPOINT | Actual complete dense readiness, canonical rows and vectors are checked at unchanged300s; post-deadline counters do not become completed throughput |
| R37-INT8-COMPARAND | Mean pooling, preprocessing, normalization, batches and hardware are explicit; saturation/fidelity controls precede speed/recall conclusions |

## 60A — adapter-first graph

Read `experiments/adapters/fathomdb_track3.py`, the existing `GraphArm` fusion path
and traversal contracts. Preserve an immutable current adapter control that
concatenates seeds/targets. Compare a separate adapter-only interleaving control
using the same collected candidate IDs, eligibility, direction, budget and query.
Do not use gold to order candidates. Separately declare any outgoing/both or
larger bounded-candidate experiment; these change recall/work, not just ordering.

RED tests cover candidate retention, deterministic ordering, no gold access,
source/eligibility mapping and unmodified traversal response semantics. Keep
explicit-seed traversal and `SearchExpandResult` contracts unchanged. Use current
fixed retrieval labels and prospectively disjoint source/query families. Report
candidate oracle recall separately from Recall@10 and Complete Support@10, paired
deltas/uncertainty, discordant cases and latency/RSS/work. A 1–2-question swing on
50 held-out questions cannot support a broad superiority claim.

Only propose an engine ranking change if adapter controls leave a reproducible
material gap on adequate held-out evidence. That proposal needs its own owner
scope/interface decision; Slice 60 cannot silently open a new engine pipeline.

## 60B — attribution and caller risk controls

Read `experiments/adapters/fathomdb_track1.py` and `_common.py`. First preserve
resolved evidence spans in a distinct adapter control, recording exact IDs,
revision/span mapping and total rendered budget. Keep the old adapter, corrected
adapter and helper/engine treatment as separate cells. Improved labels or a
fixed adapter do not establish that the engine answers better.

Use the mechanically qualified Slice 40A helper with unchanged authorization.
RED tests cover retained resolved spans, Unicode/source maps, full rendered
budget and absence of stale/foreign evidence. For any answer/citation claim,
freeze same reader/judge/prompt, input budget, independently licensed labels and
dev/test split before treatment. Existing historical compressed-ledger losses
are motivation for the control, not proof that all compact packaging fails.

`+5pp` attribution with `<=2pp` grounding/accuracy loss is a claim gate, not a
helper delivery blocker. Without authorized paid calls or suitable fixed answer
outputs, record the answer-quality cell unavailable and still close the checkpoint.
Risk/coverage policy uses Slice 20 O8/O1 scores with dev-calibrated 95% answerable
recall and R3's held-out false-acceptance increase `<=3pp`; report held-out recall,
uncertainty and AUROC. No test-set threshold tuning, generated relevance gold or
conversion of a dataset-specific threshold into engine abstention behavior.

## 60C — one real 10k readiness checkpoint

Use the actual 10,000-row fixture, not `--smoke`, 24-row staging, canonical commit
acknowledgement or partial vector count. Start the timer at first write; include
write acknowledgement in the 300 s remaining drain budget. Success requires the
expected canonical records, ready generation/runtime, zero pending/failed and
all vector-declared projections ready. A nonvector `not_declared` projection is
not a failure. Use one attempt and stop at the deadline.

Record useful completed items per second only on actual within-deadline success.
B04 observed 7,168 vector cursors after the original deadline, with 2,832 pending;
it did **not** establish a completed baseline of 24 useful items/s. Preserve that
receipt. The >=40/s and 10k/300s targets remain checkpoints under seq-419/420;
a miss does not block the release, authorize ORT shipping or change 300 seconds.

## 60D — standalone int8 ORT pilot

Keep the pilot outside production engine admission and distribution. Existing
`ort_bge.rs` defaults to CLS and lacks a true batch override; Candle's production
comparison uses Mean. Explicitly match attention-mask **Mean pooling**, query
prefix/tokenizer/truncation, normalization, model revision and input lengths in
the standalone FP32 control before comparing int8. A CLS/Mean mismatch cannot
be explained as an int8 speed/quality tradeoff. If batching is implemented in the
standalone harness, verify real batch shapes and report it as a separate factor.

Use a distinct standalone model/profile identity; do not enroll it under Candle's
stored profile or weaken zero-binary-flip/L2 compatibility. Hash export inputs,
quantization recipe, runtime/library version and artifacts. Record AVX2/VNNI ISA,
thread/session settings, representative length buckets, single/batch throughput,
complete query latency, RSS, cosine/L2/sign flips and held-out retrieval metrics
where valid qrels exist. On non-VNNI AVX2, include predeclared U8S8 saturation
checks against FP32 and an appropriate reduced-range/U8U8 control when supported;
report unavailable controls honestly. U8S8 is a risk to measure, not a presumed
defect in today's FP32 runtime.

RED tests cover pooling/attention-mask arithmetic, normalized output, batch/single
agreement, quantization metadata and invalid/fallback refusal. No product ORT,
new native wheels/SBOM/license surface or cross-OS shipping work follows a pilot
result. Hand back an ADR/go-no-go evidence packet, including a plateau/negative
result if the timebox ends.

## Verification and closure

Each experiment diff receives independent adversarial review and affected tests,
Ruff/Pyright/format/state checks, plus the repo's applicable executable-code gate
unless an explicit owner exception applies. Seq-426's scoped-only exception was
for the Slice 10 mechanical runner; it is not inherited blanket permission here.
Do not run a full product matrix solely for Markdown-only manifests.

Report every control/treatment separately with actual commands/exits, clean source
bindings, counts, metrics/uncertainty, time/spend consumed and unavailable cells.
Claims require their declared gates; mechanical passes alone do not imply gains.
Close each checkpoint with PASS/UNMET/INCONCLUSIVE/UNAVAILABLE, then close Slice 60
without waiting for speculative targets. Update release-state JSON and generated
views; no publication permission is created.
