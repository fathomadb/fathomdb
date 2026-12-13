---
title: Slice 10 final handback and Slice 20/30 Gate 2 contracts
status: READY_FOR_REVIEW
target_release: 0.8.37
date: 2026-12-13
---

# Slice10 final handback

**CURRENT RULING: seq-428 approves G2-S20/G2-S30, narrow71.2/111.5ms control ceilings and their scoped budgets. The proposal/history below is retained as the reviewed contract; those approvals are closed. Publication and later-slice scope remain separate.**

Seq-426 is fulfilled: the reviewed mechanical runner completed its sole campaign
in110.33seconds of the20-minuteCPU/$0 budget on clean candidate `a46560ecc`.
The fresh1k store was fully ready in42.748265seconds; all11processes exited0,
with source/input bindings and read state unchanged. No additional Slice10
measurement is scheduled. [Receipt](../slice-10/mechanical-campaign-receipt.json)
and [independent evidence review](../slice-10/mechanical-evidence-review.md).

| Control | Timed / warmup calls | p95 / upper p95 | Proposed ceiling |
| --- | --- | --- | --- |
| M02 hybrid, CEoff | 100 / 200 | 66.406262 / 69.714900ms | 71.2ms |
| M03 hybrid, CE20/pool20 | 100 / 200 | 99.129646 / 109.233567ms | 111.5ms |

Each ceiling is `ceil_to_0.1ms(1.02 * upper_p95)`, limited to the pinned short1k
fixture/limit10/four-coreCPU control. All600calls passed10unique eligible IDs,
finite final scores and known-literal-target membership. All3000M03returned CE
scores were finite and nonneutral; raw forward/fallback counts are unobserved.
`ranking_oracle_status` remains `unverified`; no quality/global-ranking claim.
Lexical3.7ms remains provisional and lexical-only. VmHWM peaks were322,281,472
and322,334,720bytes; general memory ceilings remain null pending feature designs.

## Verification and provenance

The scoped exception was honored: no full workspace rerun. RED tests were staged
before implementation;42focused tests, Ruff/Pyright, Markdown/state checks and
independent code review pass. The requested broad experiment suite remains red
with17failures/1226passes/31skips; all17failures reproduce on unchanged HEAD
sources without the new runner ([audit](../slice-10/mechanical-baseline-test-audit.md)).
The full gate on `606a99e61` remains the separately recorded product baseline.

The exact qualified installed native/wrapper and21installed file hashes validate.
The original temporary wheel archive is unavailable; historical wheel origin and
owned build receipt agree, with no fresh archive rehash claim and no rebuild.
The prospective measurement.plan.v3 was committed before timing. Both per-cell
classification sidecars validate directly: numeric observations are DATA_PLANE,
claims/comparisons empty. They are unindexed receipts; do not claim the tree
validator discovered them automatically. Raw artifacts are retained locally
under ignored `data/0.8.37/slice-10/mechanical-seq426`.

## Gate2 contracts ready for owner review

| Contract | Concrete boundary | Proposed budget / promotion rule |
| --- | --- | --- |
| [Slice20](../slice-20/plan.md) | O8 truthful raw-score/cache/status receipts, then opt-in bounded O1 exact UTF-8 winners; unchanged offset-free head default; Rust/Py/TS/intentional MCP parity | max_windows1..4 and query max_total_pairs1..160, deterministic all-or-refuse admission; up to120-minuteCPU/$0 pilot after its input/resource lock |
| [Slice30](../slice-30/plan.md) | Preserved Candle identity, bounded profiling/tuning, strict uncached old-store equivalence | Four configs, three repetitions,60-minuteCPU/$0 campaign,1–2engineering-day grid;20%target nonblocking; default promotion requires correctness, bounded RSS and both M02/M03idle+contention p95 guards |

Approve the proposed71.2/111.5ms control ceilings with either or both concrete
contracts. These contracts do not inherit the experiment-only verification waiver;
native feature changes need their planned affected/full verification. No feature
implementation or publication has started. Long-body/no-answer inputs are locked
in Slice20 pilot setup before stride/cap selection; they do not keep Slice10 open.

## Subsequent-slice updates included

Standalone [40](../slice-40/plan.md), [50](../slice-50/plan.md),
[60](../slice-60/plan.md) and [70](../slice-70/plan.md) plans incorporate seq-427.
40A/40B receive independent review, six grouping semantics lock before RED;50
keeps supported-profile validation and honest caller-provenance limits;60 has
separate adapter controls, Mean-matched int8 and finite checkpoint budgets;70
requires pre-CI version/surface truth plus deep engineering traceability and a
dedicated independent alignment audit before publication approval. Preserve
AxisE0.8.0/privateInspector0.3.0 as explicit inventory exceptions to AxisW lockstep.
