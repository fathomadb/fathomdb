---
title: FathomDB 0.8.36 Slice 55 qualification results
target_release: 0.8.36
slice: 55
date: 2026-12-09
---

# Slice 55 qualification results

The [plan](plan.md) targeted the release through `989e43d9a`. The earliest runs used the native build under test at that point. Subsequent builds are identified below so a pre-fix measurement cannot be mistaken for a retest. The product and test fixes landed on `dev/0.8.36`.

## Defects found

| Behavior before the fix | Regression witness | Disposition |
| --- | --- | --- |
| A caller-supplied BGE tokenizer could lose most of a valid 512-token input when the fast prefix heuristic assumed the pinned Chinese segmentation rules. | Native IDs, masks and type IDs for the custom tokenizer, plus a real 384-dimensional ONNX inference comparison. The early path produced 3 IDs on the motivating input. | `efe17c415` restricts the prefix optimization to the pinned tokenizer bytes. Other accepted configurations use native truncation. The default-tokenizer corpus and paired reranker controls passed. |
| Both paged and unbounded doctor kept every adjacent duplicate body or property FTS payload, and unbounded `sp = 11` / bounded `sp = 11` kept every duplicate `canonical_attributes` payload for the current owner. | Four distinct FTS read paths retained four members where two decide the outcome, and `canonical_attributes` lacked a two-row cap. In a separate Linux CLI process, growing one duplicate group from 4 to 512 entries of 96 KiB grew body-FTS peak RSS from 17,836 to 67,464 KiB and `canonical_attributes` peak RSS from 19,604 to 68,988 KiB before the fixes. | `4cd9a51d4` breaks once two FTS members are retained and skips trailing duplicates on the next strictly-increasing cursor advance; the follow-up `canonical_attributes` fix adds `LIMIT 2` on bounded scans and caps unbounded `eav_map` to two values per declared `wants_eav()` key (filtering `pv_map` to declared keys as well). After the fixes peak RSS stayed flat at 18,388/19,580 KiB (body FTS), 19,204/20,352 KiB (property FTS), and 18,980/19,612 KiB (`canonical_attributes`), with identical findings and exit 65 at both sizes. |
| Batch erasure, single-source erasure and purge materialized all matching cursors while holding the SQLite writer, then reported an over-limit target. Global operator excision could also collect all matching canonical scopes first. | 20k, 40k and 80k source cohorts, 20k edges touching one node, and a 20k-scope store. At 80k, the initial batch showed a sampled RSS increase of roughly 7.7 MiB. The original single-source path reported 80k. The global operator reached a poisoned metadata row beyond the admission boundary. | `4cd9a51d4`, `bcffc98fe` and `cb9f065e9` stop at 16,385 distinct direct cursors for a 16,384 cap. At/below-cap controls complete. A refusal preserves rows and debt. The operator still includes metadata-only scopes on admitted operations. |
| The installed CLI migration smoke assumed that the Schema 40 input had an empty migration ledger. The golden already includes a bootstrap row. | Installed CLI dry-run and apply for Schemas 37–40, with the input history preserved and exactly the expected steps appended. | `bcffc98fe` corrects the oracle. The same commit fixes Inspector build metadata lookup after the tokenizer digest moved modules. Four real Inspector backup/export cases passed. |

The broader qualification run found a stale standalone benchmark lock and two inventories that had missed release changes. The locked Rust driver now resolves the supported engine features and passes its five protocol tests and real-database case. The docs include the 61st governed operation. The experiment registry records the batch operation's benchmark disposition, and the SQL audit distinguishes production sanitation from test fixture statements. Three path-free benchmark receipts were verified against actual local summary bytes on FathomDB, SQLite-Vec and LanceDB.

The full verifier also caught drift in the release's engine module inventory and a release-feature-only unused import. The inventory now includes the closure tests and the reviewed packed-vector property macro. The test refers to the timer in its feature-gated block.

## Adversarial coverage

| Plan lane | Execution and independent observation |
| --- | --- |
| A1 | Real ORT model with custom tokenization, native token sequence, attention mask and type IDs. The pinned reference corpus and paired reranker tests passed. |
| A2 | All six rich upgrade cases passed, including the 37–40 matrix, dirty FTS, activated debt, legacy refusal, pre-stamp rollback and retry. The installed CLI independently verified upgrade history. In KVM the Schema 39 guest reached the pre-stamp barrier and lost power before ACK. The separate Schema 37 drop-write run reached ACK before poweroff. |
| A3 | Checked actual SDK receipts and surviving canonical rows for 16,383/16,384/16,385 owners and separately for empty source IDs. Fresh and migrated copies each ran a success control and exited at the after-delete and after-sanitation hooks with code 73. Both retries preserved the survivor and all 10k controls. The recovery and availability suites additionally exercised positive segment work, idle recovery, externally pinned readers and oversized historical metadata. |
| A4 | 76 initial operator integrity cases and four CLI cases passed. The separate Linux RSS regression compares two multiplicities (4 vs. 512 × 96 KiB) across all three non-unique projection tables (`search_index`, `property_search_index`, and `canonical_attributes`) on isolated processes and real SQLite tables. Damage, truncation, cursor drift and ordered finding fixtures exercise both API and CLI behavior. |
| A5 | Forced-full-sort and optimized evidence reads, portable/SIMD comparisons, typed filtered retrieval and cross-scope SDK/MCP frozen evidence. Query-plan checks exercised real canonical-property operations. Python and TS checked their own bindings. |
| A6 | An absent selector yielded zero tests and the execution wrapper returned 1. `controls.py` and `oracle_controls.py` invoke the real `mixed.py`/`summarize.py` verification helpers and CLI doctor (`check-integrity --full` + `data-plane-integrity --unbounded`) against real mutated disposable SQLite copies (wrong-scope reads and perturbed scope counts, a deleted page-boundary row, zeroed control vector bytes after a clean erase receipt, a dropped FTS member, and a cleared active chunk slot) and confirm every verifier fails closed. |
| F1 | A second query over the same bodies reverses the score order and excludes the first query's graph-only survivor. The 12-test lightweight control target includes a scorer that changes the winning seed. FusedTopK and Both score three distinct bodies once each on both routes. Resolved graph-only evidence names the expected survivor and traversal hop. Both can also reach the survivor through its independent graph-FTS seed. |
| F2 | Historical scope-local graph/self-loop test, string/bool Ne truth table, canonical page EQ/range/Ne and clustered CPV lookup plans. The historical self-loop counted once. |
| F3 | Equal-Hamming boundary and sparse row-location widths under both quantizers, alongside harvested SIMD, 1% selectivity, SQ8 integrity and malformed packed-store controls. |
| F4 | Genuine batch rollback retains a valid sibling when the linked derived revision alone or both revisions are missing. Actual 1/2/499/500/501 distinct keys include a NUL tail. A surviving control is independently queried after close. With two targets held fixed, 1/32/256 unrelated completed closures retained all their public receipts across reopen. The target proofs each reported zero residue. Differing admission generations in opposite source orders both returned Storage, preserved six nodes and three dependencies, and admitted a clean retry after removal of the fault. The packed erasure matrix compared batch and single erasure at 255/256/257 occupants, nine attributes, both quantizers and both interleavings. All 24 combinations preserved survivor bytes, slots and IDs. |
| F5 | New edge-owner controls complement node-owner controls for legacy/retired receipts. The cap test presents an earlier-ordered property on a later owner. Production audit cases check early truncation and transition boundaries. |
| F6 | The autonomous worker traced actual partial-unit page arguments, injected a failed sanitation unit and a later completion failure, then observed the reset to 64 for retry and the next job. Separate A3 crash and reader runs establish durable replay and survivor behavior. |

## Historical and platform checks

| Lane | Actual run |
| --- | --- |
| H33 | Checked 234 Rust targets, 33 feature-only targets, 70 shell registrations and 3,747 nextest paths. The four consumers of preregistration fixtures ran 144 tests. Three historical selectors passed individually and in the parallel runner. A failing child and SIGKILL propagated statuses 1 and 137. Ten rounds on CPUs 0 and 1 passed 140 tests, repeated at `bcffc98fe` in 98.10 seconds. |
| H34a | Fourteen CLI migration tests passed, including corrupt-backup rejection. The wheel's golden matrix checked preservation of prior history and exact appended migrations. |
| H34b | Six archive and nine backup/compact tests passed. The suite included real concurrent writes, vector reuse, 50k compaction, incremental and NONE stores. Inspector passed its four real worker operations. |
| H34c | Fourteen installed Python read/combine tests passed. A real Docker PostgreSQL/pgvector service returned the expected three hits in order, with six source vectors and two active edges. On native Windows/MSVC the directory and tar round-trip test at `b0678dac6` passed in 2.18 seconds, with vector, audit, auto-vacuum and token-invalidation assertions. The separate concurrent hot-backup and reopen test passed in 0.53 seconds. The guest was returned to its original stopped state. |
| H35a | Two canonical-page property planner tests and eight TypeScript functional read/list cases passed. The installed CLI exercised directory/tar archive round trips and resumed doctor from a returned cursor. Three mutations that the prior smoke accepted now fail under `306c3ce66` — missing terminal findings, loss of one vector owner and an equal-count changed canonical row. |
| H35b | A staged mid-import SIGKILL passed. Twelve CLI, Rust SDK, MCP, Inspector and installed Python lifecycle cycles passed in 57.73 seconds at `bcffc98fe`. A KVM guest ran actual FUSE ENOSPC and hard-link fallback cases, including failure inside migration DDL. The real FUSE run repeated at `cb9f065e9` in 18.26 seconds. At the same revision a Jetson Orin CUDA 12.6 run drained real BGE work during concurrent backup and compact. Its exact selector executed one test in 4.78 seconds. |

The historical lanes and platform executable digests are in [historical results](qualification/historical-results.json). The initial `989e43d9a` baseline binary and feature selectors, executed test names and timings are in [targeted results](qualification/targeted-results.json). Several post-fix checks ran via unit/integration tests and standalone verification runs outside that initial `989e43d9a` baseline JSON capture: the A1 custom-tokenizer 384-dim ONNX comparison (`efe17c415`), the A4 Linux duplicate-owner RSS regression (`4cd9a51d4` and the `canonical_attributes` cap fix), the H35a `306c3ce66` CLI migration smoke tightening, the H33 target/feature inventory and failing-child/SIGKILL status propagation (`1`/`137`), and the post-`4cd9a51d4` Rust test targets (`slice40_day2_cli`, `slice38_graph_predicates_and_seeding`, and `streaming.rs` cap tests). The physical cursor bounds, crash stages and deliberate oracle failures are in [boundary and fault results](qualification/boundary-and-fault-results.json).

## Stress round

Five 600-second runs on the final engine fix `cb9f065e9` completed 152,146 actor operations. Every actor made progress in every minute, and all four had overlapping in-flight intervals. Each run started with 10k documents split evenly between two scopes and 280 live vectors. Every closed database returned a successful truncate checkpoint, matched its expected canonical rows and had zero physical debt. All five offline doctors returned exit 0 with empty physical, logical and semantic findings on their first inspection.

| Seed and fixture | Writer | Page reader | Evidence reader | Erase/compact | Longest actor gap |
| --- | ---: | ---: | ---: | ---: | ---: |
| 36 | 6,086 | 15,588 | 7,216 | 1,239 | 2.57 s |
| 55 | 6,101 | 15,663 | 7,190 | 1,239 | 4.12 s |
| 3655 | 6,121 | 15,832 | 7,640 | 1,311 | 1.77 s |
| 36 (unrestricted) | 6,145 | 15,625 | 7,744 | 1,350 | 2.38 s |
| 36 (migrated) | 6,024 | 15,643 | 7,156 | 1,233 | 2.54 s |

The 6,372 batch erasures verified physical removal of 12,744 target vectors and byte-for-byte preservation of controls sharing their chunks. On 23 postcommit checkpoint refusals the harness witnessed the committed deletion and completed the same request with zero new deletions. Another 13 attempts retried after singleton contention. An external reader control independently observed the target rows, the outstanding debt and its discharge. Five earlier runs on `bcffc98fe` also finished 600 seconds each with clean first inspections. The unrestricted CPU run shared the host with other processes.

The supplementary 600.82-second graph workload completed 3,627 FusedTopK and 3,626 Both searches while the writer ran 214 batches at each of 499, 500 and 501 source IDs. Both scopes retained their eight expected survivors. There were 43.14 seconds of reader/writer overlap and zero final doctor findings.

At fixed fanout, three interleaved repetitions per size gave median unbounded doctor CPU times of 2.30/4.33/8.72 seconds on `989e43d9a` and 2.30/4.56/8.61 seconds on `efe17c415` at 10k/20k/40k owners. At fixed 10k owners, fanout 1/2/4 took 2.30/2.49/3.13 seconds on the latter build. Bounded and unbounded routes agreed on logical work. Eighteen final oversized admission trials preserved the canonical digest, created zero debt and stopped at 16,385 across all three populations.

During calibration, live readers pinned the WAL after a successful logical erase. Earlier runners treated that return as a wholly failed call. The qualifying runner records the receipt and independent durable state before retry. It also verifies a typed evidence refusal against the same frozen query and requires successful evidence reads on both sides of the workload. The machine-readable results distinguish those early exits from the completed runs.

[Build identities, per-minute counters, latency percentiles, peak handles, scaling trials and doctor reports](qualification/stress-results.json) (all 11 per-operation `journal_sha256` digests and full per-minute metrics are preserved in `qualification/stress-results.json`; the raw 11.79 MB compressed operation journals are not tracked in git).

## Replaying the workload

Use the checkout-owned Python wheel, the matching CLI and the cached pinned BGE weights. Each invocation below creates a disposable store under a new output directory. The journal records overlapping operations, physical observations and typed refusals. The reader and maintenance controls require real packed vectors.

```bash
q=dev/plans/0.8.36/slice-55/qualification
out=$(mktemp -d)
taskset -c 2,3 .venv/bin/python "$q/mixed.py" "$out/seed36" --seed 36 --seconds 600
native=$( .venv/bin/python -c 'import fathomdb._fathomdb as m; print(m.__file__)' )
.venv/bin/python "$q/summarize.py" "$out/seed36" --cli target/debug/fathomdb \
    --source "$(git rev-parse HEAD)" --native-sha256 "$(sha256sum "$native" | cut -d " " -f1)"
.venv/bin/python "$q/graph_tail.py" "$out/graph" --cli target/debug/fathomdb --seconds 600
.venv/bin/python "$q/boundaries.py"
.venv/bin/python "$q/closure_scale.py"
```

Repeat with seeds 55 and 3655 and with seed 36 on unrestricted CPUs. For the migrated lane, migrate a genuine Schema 40 store containing a pre-upgrade `migration-sentinel` canonical node (`scope=''`, `logical_id='migration-sentinel'`, `body='durable preupgrade sentinel'`, which `summarize.py` asserts for any lane directory ending in `-migrated`), populate it with `mixed.seed_store`, then run `mixed.py --preseed` against a copy named `store.sqlite` in the output directory. For scan scaling use `scale.py dpi OUTPUT OWNERS FANOUT --cli CLI`, then `compare.py DB BASELINE_CLI CANDIDATE_CLI` to alternate the binaries on one closed store. The 10k/20k/40k cohort sizes and property fanouts of 1/2/4 vary independently. Use `admission_probe.py DB single 16385` and the corresponding `batch` mode on an oversized database produced by the seed function in `scale.py`. The last argument is the expected measured count in the typed refusal.
