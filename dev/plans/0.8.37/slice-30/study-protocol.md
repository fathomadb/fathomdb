---
title: Bounded Candle study execution protocol
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Seq-428 fixed study

The [approved contract](plan.md) permits four configurations and three fresh1k
stores/configuration, a single3600-secondCPU/$0 campaign, no extra settings or
10k retry. [Resolved run plan](../../../../experiments/configs/release037-candle-cpu-study.json)
binds the unchanged qualified .36native/wrapper/models, original old1kstore and
reviewed experiment source. [Prospective measurement authority](../../../../experiments/configs/measurement-classification/release037-candle-study.measurement-plan.v3.json)
is committed before timing. No production default is changed by this study.

- C0=batchoff/threads2/pool5; C1=batchon/2/5; C2=batchon/1/5; C3=batchon/2/2.
  One C0 first per block, remaining order balanced with fixedseed83730.
  The batch environment switch is set only inside the explicitly declared child
  after strict preflight; the existing general runner's ambient rejection stays.
- Every process clones the original .36store using SQLitebackup, clears only the
  private clone's cached equivalence verdict, verifies45reference rows unchanged,
  opens through the real qualified runtime, and requires the strict engine
  uncached-reopen verdict. Original source bytes must remain unchanged. Direct
  stored-f32 comparison uses matched1000rows, the old pinned mean, strict native
  `v-mean > 0` bits and uncenteredL2<=1e-5; provider/identity floors are unchanged.
- Fresh setup has1000canonical rows and a300-second first-write-to-ready bound.
  Measure acknowledgement and complete readiness separately, with useful rate
  only for fully ready populations. Report unobserved tokenizer/forward/queue/SQL
  internal timings as unmeasured; no attribution of the speed difference to an
  uninstrumented stage. Per-process CPUtime/VmHWM and load are observed.
- Each fresh store gets idle and then fixed background1k workload, not10k.
  The existing dense declaration explicitly enrolls customkind `background`;
  querykind `doc` stays disjoint. Idle M02/M03 use the original unfiltered1k
  controls; mixed calls use an explicit `kind=doc` filter and their own matched
  C0 comparison, with no transfer of unfiltered caps as a new filtered SLO.
- Five repetitions/cell/mode,20queries,2warmups/query plus one timed call:
  each process1200search calls; full study14,400, including4,800timed.
  Querytimer includes publicSDK/native/full result materialization, excludes
  scalar validation/receipt writes. Every call requires10unique eligible IDs,
  literal target, finite final scores and actual returned CE coverage forM03.
  Native hard30-second query alarm and parent3600-second deadline bound work.
- All mixed calls are retained. If the fixed backlog drains during any timed
  query, the contention gate is unproved; never drop quiescent samples or feed
  more work until a guard passes. An incomplete control preserves candidate
  absolute data but makes ratios/gain/promotion inconclusive. Estimated status is
  required for a passing p95 guard; degenerate uncertainty cannot pass.
- Enforce2GiB aggregate store/fixture and2GiB raw-output budgets across child
  directories. No general RSS ceiling is fabricated from observed peaks. Without
  a reviewed scratch-memory bound, default promotion remains false regardless
  of speed; both idle and valid-backlog guards plus strict identity are necessary.
  The20% speed target is nonblocking, and negative/inconclusive results close the
  bounded study honestly. Native feature qualification remains required later;
  the earlier Slice10 scoped exception is not a general gate waiver.

The runner's staged RED/green and independent review cover fixed controls,
finite/dimensional numeric invariants, strict-positive sign boundary, existing
ratio-status semantics, custom-kind enrollment, incomplete controls and nested
artifact budgets. Real model/store evidence is supplied by the one approved
study; no mocked database or generated quality oracle establishes acceptance.
