---
title: FathomDB 0.8.39 Remediation Backlog — Remaining 0.8.35–0.8.38 Review & Verification Findings
status: PROPOSED
target_release: 0.8.39
date: 2026-12-22
---

# FathomDB `0.8.39` Remediation Backlog — Remaining `0.8.35`–`0.8.38` Review & Verification Findings

Investigate and remediate the remaining findings from the independent
`0.8.35`–`0.8.37` regular and adversarial reviews and the subsequent
inspection-only verification of the `0.8.38` remediation.

The original review identified 16 findings. The follow-up inspection
determined that 11 were remediated, four were partially remediated, and
one had its implementation corrected while replacement benchmark
measurements remain outstanding. Three additional related caveats were
identified.

This work comprises **eight actionable items**.

## Review baseline

| Reference | Commit |
| --- | --- |
| Original remediation review baseline | `a06954e4e` |
| Published `v0.8.38` | `ecea52b20` |
| Main at follow-up inspection | `0822b1986` |

Relevant prior records:

- [`dev/plans/0.8.38/slice-58/plan.md`](../0.8.38/slice-58/plan.md)
- [`dev/plans/0.8.38/slice-58/status.md`](../0.8.38/slice-58/status.md)
- [`dev/plans/0.8.38/slice-58/carbon-review.md`](../0.8.38/slice-58/carbon-review.md)
- [`dev/adr/ADR-0.8.37-group-aware-bounded-grouping.md`](../../adr/ADR-0.8.37-group-aware-bounded-grouping.md)
- [`dev/design/retrieval.md`](../../design/retrieval.md)
- `docs/benchmarks/index.md`

The original cross-release finding IDs have an `EXT-` prefix in the
`0.8.38` Slice 58 records.

The follow-up review was inspection-only. No tests, builds, benchmarks,
or application code were executed during verification. Treat the
findings as evidence-backed remediation candidates requiring independent
confirmation against the current implementation.

## Execution requirements

- Follow `AGENTS.md`, the active release plan, relevant ADRs, and
  durable agent memory.
- Verify the current branch, HEAD, worktree status, and live release
  before beginning.
- Preserve the finding IDs below for traceability.
- Independently verify each finding against current HEAD.
- Follow mandatory TDD. Establish a failing regression test before
  implementing each confirmed code defect.
- Use real databases for engine and integration tests.
- Preserve existing public contracts unless an approved architectural
  decision explicitly changes them.
- Inspect equivalent sibling paths for the same defect.
- Require independent read-only adversarial review of each remediation
  diff.
- Record evidence, verification results, commit SHAs, and remaining
  limitations in the appropriate release records.
- Do not represent historical benchmark results as corrected without
  valid replacement measurements.
- Do not initiate paid benchmark execution without the applicable
  spending authorization.

---

## Group A — Incomplete implementation remediations

### EXT-P1-03 — Paid benchmark budget enforcement remains incomplete

- **Severity:** P1
- **Status:** Partially remediated
- **Category:** Benchmark execution and spending controls

#### Issue definition

The `0.8.38` remediation introduced maximum output-token limits,
pre-dispatch cost estimation, durable per-call spending records, and
checkpoint-based spending restoration.

Two independent gaps remain.

##### A. Prompt-cost estimates are not guaranteed upper bounds

`experiments/adapters/_common.py:330–331` estimates prompt token count
using approximately one token per four characters.

The resulting estimate is used alongside the maximum completion-token
allowance to authorize a paid model invocation.

Character-based estimates can underestimate actual token consumption,
particularly for punctuation-heavy input, structured data, multilingual
text, and other token-dense content.

Actual usage is reconciled after the provider has already processed the
request. Consequently, the configured spending limit can still be
exceeded.

##### B. Internal adapter spending is separated from reader/judge spending

Graphiti, Mem0, and HippoRAG maintain internal model usage separately
from the shared reader/judge client's spending state.

For example, Graphiti can consume the available allowance during its
internal retrieval work. The reader/judge client can subsequently
authorize another paid invocation because its own spending state does
not include that internal consumption.

The combined cost is checked during final aggregation, after the
additional expense has occurred.

Internal spending can also be omitted from the durable state used for
resume accounting.

#### Primary inspection locations

- `experiments/adapters/_common.py:330–338`
- `experiments/adapters/_common.py:487–510`
- `experiments/adapters/_common.py:533–571`
- `experiments/adapters/_common.py:625–640`
- `experiments/adapters/_common.py:756–771`
- `experiments/adapters/graphiti_track2.py:418–449`
- `experiments/adapters/graphiti_track2.py:472–485`
- `experiments/adapters/graphiti_track2.py:538–544`
- `experiments/adapters/mem0_track2.py:383,488–492`
- `experiments/adapters/hipporag2_track3.py:125–154,522–524,585–596,693–694`
- `experiments/tests/test_slice58_benchmark_integrity.py:203–318`

#### Required remediation

- Establish a shared cumulative spending authority covering every
  billable stage of an experiment.
- Include ingestion, indexing, embedding, retrieval, reader, judge, and
  adapter-internal provider calls where applicable.
- Use provider-supported token accounting or a defensible conservative
  upper bound for admission.
- Reserve the maximum authorized cost before dispatch.
- Persist and reconcile each billed operation against the shared
  spending authority.
- Restore all relevant spending on resume, including interrupted and
  partially completed items.
- Ensure final summaries agree with durable spending records.
- Explicitly handle providers or integrations that cannot guarantee
  bounded spending.

#### Required regression coverage

1. A token-dense prompt whose actual token count exceeds the previous
   character-based estimate.
2. Internal retrieval consuming the entire available allowance before
   an answer invocation.
3. Internal retrieval consuming enough allowance that the remaining
   balance cannot cover the maximum answer cost.
4. Successful answer followed by a blocked judge invocation.
5. Interrupted internal operations followed by resume.
6. Repeated resume without double-counting or resetting spending.
7. Zero-cost dry-run behavior.
8. Equivalent accounting across every affected adapter.

Use deterministic provider-boundary test fixtures. Regression tests
must not incur real provider charges.

#### Acceptance criteria

- Every billable stage participates in cumulative budget enforcement.
- No invocation is admitted when its authorized maximum cost exceeds
  the remaining allowance.
- Interrupted and resumed runs preserve cumulative spending.
- Reported spending agrees with the durable accounting records.

---

### EXT-P2-03 — Batch packed-vector deletion can orphan surviving records

- **Severity:** P2, reassess for escalation based on demonstrated impact
- **Status:** Partially remediated
- **Category:** Storage integrity and corruption containment

#### Issue definition

The `0.8.38` remediation added active-mask population validation to the
single-row packed-vector deletion path.

The multi-row batch deletion path still validates only the individual
target slots before calculating:

`new_live = c.live_count.saturating_sub(slots.len())`

When `new_live == 0`, the entire packed chunk can be deleted.

The batch implementation does not first establish that the stored
`live_count` equals the population of active slots across the complete
chunk.

An existing metadata inconsistency can therefore cause deletion of a
chunk that still contains an unrelated active vector.

#### Concrete counterexample

| Property | Value |
| --- | ---: |
| Actual active slots | 3 |
| Stored `live_count` | 2 |
| Valid targeted slots | 2 |
| Computed `new_live` | 0 |
| Actual surviving active slots | 1 |

Both target slots can independently validate successfully.

The batch path subsequently deletes the entire chunk, potentially
leaving the surviving vector's location and full-precision storage
orphaned.

This finding requires pre-existing inconsistent metadata. It does not
establish spontaneous corruption of a healthy database.

#### Primary inspection locations

- `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs:1842–1874`
  — individual slot validation.
- `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs:2066–2150`
  — batch deletion implementation.
- `src/rust/crates/fathomdb-engine/src/packed_vector/mod.rs:2267–2287`
  — single-row population validation.
- `src/rust/crates/fathomdb-engine/src/vector_storage.rs:1158`
  — production batch deletion caller.
- `src/rust/crates/fathomdb-engine/src/packed_vector/tests.rs:2232`
  — existing single-row regression.

#### Required remediation

- Centralize the invariant that the active-mask population across
  valid slots equals the stored `live_count`.
- Validate the invariant before destructive mutation in both
  single-row and batch deletion paths.
- Examine other packed-vector mutation paths that trust `live_count`.
- Return the appropriate `CorruptChunk` error on inconsistency.
- Preserve transactional rollback and unrelated surviving records.
- Do not silently repair inconsistent metadata during normal deletion.

#### Required regression coverage

1. Three active slots, stored `live_count = 2`, batch deletion of two.
2. Underreported and overreported live counts.
3. Multiple affected chunks where a later chunk is inconsistent.
4. Duplicate deletion requests.
5. Healthy partial-chunk deletion.
6. Healthy complete-chunk deletion.
7. Batch deletion involving an unrelated surviving vector.
8. Verification that failed operations preserve chunk, location,
   full-precision, SQ8, and attribute records.

Exercise the actual multi-row production path. A singleton batch may
delegate to the already-corrected single-row implementation.

#### Acceptance criteria

- Inconsistent chunks fail closed before destructive mutation.
- Failed multi-chunk operations roll back atomically.
- Unrelated surviving vectors remain intact and addressable.
- Healthy deletion behavior remains unchanged.

---

### EXT-P2-02 — Migration buffer accounting excludes reserved memory

- **Severity:** P2
- **Status:** Partially remediated
- **Category:** Migration scalability and bounded memory

#### Issue definition

The Schema 40 → 41 migration now uses a
`MigrationPartitionBufferPool` with a nominal 64 MiB aggregate budget
and an eviction policy that flushes the largest partition under
pressure.

The implementation estimates memory from occupied rows while excluding
significant memory reserved for partially populated partitions.

The underlying buffer allocation includes:

`Vec::with_capacity(self.flush_cap.min(64))`

Each newly encountered partition can therefore reserve space for 64
`OwnedMigratedRow` structures while the accounting initially charges
only one occupied row.

Additional unaccounted allocations include partition keys and
container overhead.

#### Concrete counterexample

A database containing 10,000 distinct partitions with one
384-dimensional vector per partition can reserve approximately 68 MiB
for the row-structure arrays alone on a typical 64-bit platform.

The occupied-row estimate can remain substantially below the nominal
64 MiB threshold.

The existing regression test checks the same estimated-byte counter
used by the implementation, so it does not independently establish the
actual allocation bound.

#### Primary inspection locations

- `src/rust/crates/fathomdb-engine/src/migration_runner.rs:467–518`
- `src/rust/crates/fathomdb-engine/src/migration_runner.rs:532–566`
- `src/rust/crates/fathomdb-engine/src/migration_runner.rs:580–610`
- `src/rust/crates/fathomdb-engine/src/migration_runner.rs:849`
- `src/rust/crates/fathomdb-engine/src/migration_runner.rs:4600–4634`

#### Required remediation

- Account for reserved buffer capacity as well as occupied elements.
- Account for partition-key ownership and relevant nested allocations.
- Avoid excessive initial allocation for low-occupancy partitions.
- Evaluate temporary allocation overlap during flushing.
- Preserve deterministic migration behavior and row identity.
- Define and document precisely which allocations are covered by the
  migration memory envelope.
- Review eviction complexity under high partition cardinality.

#### Required regression coverage

1. Thousands of distinct partitions with one row each.
2. Interleaved low-occupancy partitions.
3. A mixture of large and small partitions.
4. Large status strings and attribute values.
5. A row approaching or exceeding the configured buffer budget.
6. Repeated pressure-driven eviction.
7. Independent allocation accounting that includes `Vec::capacity()`.
8. Migration row parity, vector equality, attribute preservation, and
   packed-store integrity after eviction.

#### Acceptance criteria

- The documented memory envelope is enforced using defensible
  allocation accounting.
- The low-occupancy partition case cannot bypass the intended bound.
- Regression verification independently measures the relevant
  allocation behavior.
- Migration correctness and transactional failure semantics are
  preserved.

---

### EXT-P2-06 — Grouped snippet memory checks occur after allocation

- **Severity:** P2
- **Status:** Partially remediated
- **Category:** Retrieval memory invariants

#### Issue definition

The `0.8.38` implementation eliminated a redundant stripped-body
allocation and introduced transient accounting for highlighted text and
span vectors.

However, `match_spans` still obtains the SQLite FTS5 `highlight()`
result as an owned Rust `String` before checking whether it fits inside
the shared grouped retrieval text budget.

The relevant sequence is effectively:

1. Execute the highlight query.
2. Convert the result into `Option<String>` using `row.get(0)`.
3. Determine the owned string's length.
4. Call `ledger.check_transient(...)`.
5. Reject the operation if the memory budget is exceeded.

The text allocation has already occurred by step 4.

The accepted grouped-retrieval ADR requires reservation before copying
text into newly owned buffers.

#### Concrete counterexample

A 5 MiB body containing repeated occurrences of `"fox "` and a matching
query can produce approximately 12.5 MiB of highlighted text because
each match receives two three-byte UTF-8 markers.

| Allocation | Size |
| --- | ---: |
| Retained body | 5 MiB |
| Highlighted text | 12.5 MiB |
| Concurrent total | 17.5 MiB |
| Contractual ceiling | 16 MiB |

The previous review confirmed the marker expansion ratio with an
in-memory SQLite FTS5 experiment. A 4,096-byte input expanded to
10,240 highlighted bytes.

The full-size engine counterexample still requires regression
verification.

#### Primary inspection locations

- `dev/adr/ADR-0.8.37-group-aware-bounded-grouping.md:96`
- `src/rust/crates/fathomdb-engine/src/snippet_query.rs:138–180`
- `src/rust/crates/fathomdb-engine/src/snippet_query.rs:186–224`
- `src/rust/crates/fathomdb-engine/src/collapse/hydrate.rs`
- `src/rust/crates/fathomdb-engine/src/search/fusion_stage.rs:647–681`
- `src/rust/crates/fathomdb-engine/src/unit_tests/snippet_query_tests.rs:78–91`

#### Required remediation

- Inspect SQLite's borrowed result using `row.get_ref(...)` or an
  equivalent borrowed representation.
- Establish validity and byte length before taking ownership.
- Check the shared text ledger before allocating owned highlighted
  text, or parse directly from the borrowed result.
- Account for simultaneous marked-text, retained-body, existing-span,
  and additional span-vector allocations.
- Review actual span-vector capacity growth against the budget.
- Preserve the ADR's content-free `InvalidArgument` failure behavior.
- Preserve normal snippet semantics and Unicode byte-offset correctness.

#### Required regression coverage

1. Repeated high-density matched terms.
2. Input that fits the hydration budget but exceeds the budget after
   highlight-marker expansion.
3. Multiple grouped hits sharing the same text ledger.
4. Multi-term refinement with previously retained spans.
5. Exact budget boundary and one-byte-over-budget cases.
6. Multibyte Unicode content.
7. Independent evidence that refusal occurs before oversized owned
   allocation.

#### Acceptance criteria

- The grouped text budget is enforced before checked text is copied
  into owned buffers.
- Oversized highlight results cannot transiently exceed the
  contractual owned-text ceiling.
- Valid snippets retain existing semantics.
- The regression test distinguishes pre-allocation refusal from
  post-allocation refusal.

---

## Group B — Outstanding benchmark replacement

### EXT-P1-02 — Corrected Track 3 metrics require replacement measurements

- **Severity:** P1 historical benchmark integrity finding
- **Status:** Implementation corrected, replacement measurements pending
- **Category:** Benchmark validity and public documentation

#### Issue definition

The original `0.8.35` Track 3 adapters calculated several standard
ranking metrics incorrectly.

| Metric | Historical implementation |
| --- | --- |
| Recall@10 | Binary all-required-evidence-present check |
| nDCG@10 | Binary complete-evidence check |
| MRR | Relevant result at rank one |
| Complete Support@10 | Complete support across the entire candidate pool |

The `0.8.38` remediation corrected the shared scoring functions and
updated all four Track 3 adapters.

The historical claims are explicitly withdrawn in the public benchmark
documentation.

The original per-query rankings were not preserved in Git, so the
historical summary receipts cannot establish corrected replacement
scores.

#### Primary inspection locations

- `experiments/adapters/_common.py:799–868`
- `experiments/adapters/fathomdb_track3.py`
- `experiments/adapters/kuzu_track3.py`
- `experiments/adapters/surrealdb_track3.py`
- `experiments/adapters/hipporag2_track3.py`
- `experiments/tests/test_slice58_benchmark_integrity.py`
- `docs/benchmarks/index.md:104–125`

#### Required remediation

- Independently verify the corrected ranking formulas and cutoff
  semantics across all Track 3 adapters.
- Prepare and execute an appropriately authorized replacement benchmark
  campaign.
- Cover the affected graph-temporal and MuSiQue comparisons.
- Preserve exact per-query ranked IDs, relevance judgments, candidate
  counts, scope observations, configuration, version identity, costs,
  and timing evidence.
- Establish the treatment of unanswerable queries and empty relevance
  sets explicitly.
- Ensure the reported metrics use comparable cutoffs.
- Document meaningful differences in candidate generation, retrieval
  budgets, and adapter capabilities.
- Update public claims only from validated replacement measurements.
- Preserve the historical correction record.

#### Required regression coverage

1. A single relevant result at rank two.
2. A single relevant result at rank eleven.
3. Partial multi-document support.
4. All required documents within the cutoff.
5. Duplicate retrieved document IDs.
6. Empty relevance sets and abstention cases.
7. Identical input rankings producing identical metrics across
   adapters.
8. Complete support beyond rank ten receiving no credit for
   Complete Support@10.

#### Acceptance criteria

- Replacement measurements exist for every republished comparison.
- Each published metric is independently reproducible from preserved
  per-query evidence.
- Historical invalid measurements remain explicitly withdrawn until
  replacements are available.
- No unsupported superiority or parity claim is published.

If execution requires unavailable infrastructure, external services,
or new spending authorization, retain the hold and record the precise
remaining dependency.

---

## Group C — Additional caveats discovered during remediation verification

### FOLLOWUP-01 — Historical grounding and attribution scores remain unqualified

- **Related finding:** EXT-P2-09
- **Suggested severity:** P2
- **Category:** Public benchmark accuracy

#### Issue definition

The original benchmark judge received the query, candidate answer,
and gold reference without the actual retrieved evidence or cited
document IDs.

Consequently, it could not independently establish whether an answer
was grounded in the retrieved evidence or whether its citations
supported the answer.

The `0.8.38` implementation now supplies evidence and citations to the
judge across the affected adapters.

Historical Grounded and Attribution results generated using the
previous method remain published without an equivalent correction or
qualification notice.

#### Primary inspection locations

- `experiments/adapters/_common.py:671–768`
- `experiments/adapters/fathomdb_track2.py:203–209`
- `experiments/tests/test_slice58_benchmark_integrity.py`
- `docs/benchmarks/index.md:23–95`

#### Required remediation

- Identify every published historical Grounded and Attribution
  measurement generated using the incomplete judge input.
- Trace the measurement methodology for each affected table and
  narrative claim.
- Withdraw, qualify, or correctly relabel unsupported measurements.
- Preserve independently valid metrics and operational measurements.
- Determine whether original evidence and citation records permit
  authorized rejudging or whether replacement runs are necessary.
- Ensure future benchmark receipts identify the judge methodology and
  evidence supplied.

#### Required regression coverage

- Identical answers supported by different evidence.
- Correct citations versus unrelated citations.
- Missing citations.
- Unknown citation IDs.
- Correct factual answers unsupported by retrieved evidence.
- Abstention behavior.
- Differentiation of historical and corrected judge methodology.

#### Acceptance criteria

- Public documentation accurately describes what the historical
  measurements established.
- Unsupported historical Grounded and Attribution claims have been
  withdrawn, qualified, or replaced.
- Replacement claims are supported by evidence-aware judgments.

---

### FOLLOWUP-02 — Cold-open receipts retain incompatible planned cache-state labels

- **Related finding:** EXT-P2-11
- **Suggested severity:** P2
- **Category:** Benchmark receipt accuracy

#### Issue definition

The original implementation reported planned warmup counts when the
actual execution path forced zero warmups.

The `0.8.38` remediation correctly tracks effective warmup counts.

However, receipt generation still copies the planned sampling
configuration, including its cache-state label, and overrides only the
warmup count.

A forced cold-open benchmark can therefore report a configuration
equivalent to:

```yaml
cache_state: steady_after_declared_warmup
warmup_per_query: 0
```

The execution path may actually launch a fresh subprocess for each
sample.

The numeric warmup count is correct, but the accompanying cache-state
description can misrepresent the measurement methodology.

#### Primary inspection locations

- `experiments/sdk_benchmark.py:1896–1904`
- `experiments/sdk_benchmark.py:1968–1985`
- `experiments/sdk_benchmark.py:2046–2057`
- `experiments/sdk_benchmark.py:2167–2174`
- `experiments/sdk_benchmark.py:2248–2256`
- `experiments/tests/test_slice58_benchmark_integrity.py:552–671`

#### Required remediation

- Derive effective cache-state metadata from the actual execution path.
- Ensure receipt sampling metadata, experienced warmup count, and
  subprocess behavior describe the same experiment.
- Preserve requested configuration separately where necessary for
  reproducibility.
- Reject incompatible plans where the intended sampling contract
  cannot be honored.
- Avoid claiming a cold operating-system cache when only process-level
  cold initialization has been established.
- Review other paths that override sampling behavior after plan
  validation.

#### Required regression coverage

1. `engine.open` with `use_default_embedder=true` and requested warm
   sampling.
2. Explicit cold-open sampling.
3. First-pass-after-populated-reopen sampling.
4. Genuine steady-state sampling with warmups.
5. A zero-warmup configuration.
6. Receipt round-trip validation for both requested and effective
   sampling metadata.

#### Acceptance criteria

- No receipt describes a sampling state inconsistent with execution.
- Effective warmup counts and cache-state labels agree.
- Requested and effective configurations remain distinguishable when
  they differ.
- Existing valid benchmark receipts retain their intended meaning.

---

### FOLLOWUP-03 — Cross-adapter raw scope violation accounting remains incomplete

- **Related finding:** EXT-P2-12
- **Suggested severity:** P2
- **Category:** Experimental validity and scope-isolation evidence

#### Issue definition

The original FathomDB Track 3 and `0.8.37` Slice 60 measurement paths
filtered candidate IDs before counting scope violations.

The `0.8.38` remediation corrected those paths by counting raw foreign
and unknown IDs before filtering.

The broader claim that equivalent raw-scope accounting exists across
every Track 3 adapter requires further work.

HippoRAG still removes foreign-scope candidates and unmappable passages
inside its retrieval worker before the outer measurement code receives
the returned IDs.

The later scope counter consequently cannot observe those discarded
candidates.

Kuzu also applies scope eligibility during traversal. Its behavior
requires explicit classification to distinguish native retrieval
constraints from adapter-side filtering.

#### Primary inspection locations

- `experiments/adapters/_common.py:948–972`
- `experiments/adapters/hipporag2_track3.py:175–187`
- `experiments/adapters/hipporag2_track3.py:564–575`
- `experiments/adapters/kuzu_track3.py:426–442`
- `experiments/adapters/surrealdb_track3.py`
- `experiments/adapters/fathomdb_track3.py:461–463`
- `experiments/slice60_checkpoints.py:375–384`
- `experiments/tests/test_slice58_benchmark_integrity.py:679–735`
- `docs/benchmarks/index.md`

#### Required remediation

- Audit the complete candidate lifecycle in every Track 3 adapter.
- Establish where native retrieval ends and adapter-side filtering
  begins.
- Capture raw scope observations before adapter-side filtering removes
  relevant evidence.
- Preserve unmappable passages and unknown candidate counts as
  independent diagnostic information.
- Distinguish native scope-constrained retrieval, post-filtered
  retrieval, and unavailable raw observations.
- Do not report an observed zero when the underlying measurement is
  unavailable.
- Ensure public benchmark comparisons describe equivalent measurement
  semantics or disclose the differences.
- Preserve production retrieval semantics while improving experimental
  instrumentation.

#### Required regression coverage

1. Raw candidates containing one valid, one foreign, and one unknown
   candidate.
2. An unmappable HippoRAG passage.
3. Duplicate passage bodies associated with different scopes.
4. Foreign candidates removed during adapter-side post-filtering.
5. Native scope-constrained traversal.
6. Adapter paths where raw observations are genuinely unavailable.
7. Comparison of raw and final candidate counts.
8. Per-adapter verification using each actual candidate-processing
   path, beyond shared-helper tests.

#### Acceptance criteria

- Foreign and unknown candidates remain observable before adapter-side
  removal.
- Native retrieval constraints and post-filtering are distinguishable.
- Missing observations cannot silently become zero violations.
- Scope-isolation claims are supported by the recorded measurement
  methodology.

This finding concerns experimental instrumentation. It does not
establish that FathomDB itself returned unauthorized or out-of-scope
records.

---

## Recommended execution order

| Order | Finding | Rationale |
| ---: | --- | --- |
| 1 | `EXT-P2-03` | Storage integrity and surviving-record preservation |
| 2 | `EXT-P1-03` | Paid execution and cumulative spending control |
| 3 | `EXT-P2-06` | Enforced grouped retrieval memory contract |
| 4 | `EXT-P2-02` | Migration scalability and allocation accounting |
| 5 | `FOLLOWUP-02` | Benchmark receipt methodology |
| 6 | `FOLLOWUP-03` | Cross-adapter measurement integrity |
| 7 | `FOLLOWUP-01` | Historical benchmark documentation accuracy |
| 8 | `EXT-P1-02` | Replacement benchmark execution using corrected instrumentation |

The replacement benchmark campaign should incorporate the applicable
spending, scope-accounting, receipt, and experimental-integrity
corrections before generating replacement public claims.

## Required closeout report

Return a consolidated remediation matrix covering all eight items.

| Finding | Confirmed at HEAD | Root cause | RED evidence | GREEN evidence | Commit SHA | Independent review | Final disposition |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `EXT-P1-03` | | | | | | | |
| `EXT-P2-03` | | | | | | | |
| `EXT-P2-02` | | | | | | | |
| `EXT-P2-06` | | | | | | | |
| `EXT-P1-02` | | | | | | | |
| `FOLLOWUP-01` | | | | | | | |
| `FOLLOWUP-02` | | | | | | | |
| `FOLLOWUP-03` | | | | | | | |

Use explicit dispositions:

- `REMEDIATED`
- `PARTIALLY_REMEDIATED`
- `ALREADY_REMEDIATED`
- `DISPROVED_WITH_EVIDENCE`
- `BLOCKED_EXTERNAL_DEPENDENCY`
- `PENDING_AUTHORIZED_BENCHMARK_EXECUTION`
- `OPEN`

For each item, include:

- Exact affected files and functions.
- Independent confirmation or disproof of the reported defect.
- Regression-test names and coverage.
- Relevant scoped verification and full-gate outcomes.
- Independent adversarial review findings and their resolution.
- Remaining limitations or external dependencies.
- Public documentation and release-state updates where applicable.

Do not close an item solely because an implementation exists, a prior
release record describes it as resolved, or a regression test passes
without exercising the reported failure mode.

A finding is closed when the underlying failure mode has been
demonstrably addressed across the affected execution paths.
