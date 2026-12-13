# Slice20 independent verification result

Verdict: PASS for the required supported-host verification and scoped functional qualifications on clean candidate `e485ed07105a5497dfbdd07ff5ff278ca0f18312`. No source/test/oracle edits were made by the verifier. Execution ownership is released. This is not a release/publication, all-platform/all-feature, quality-improvement or default-promotion approval.

## Completed evidence

| Check | Actual result | Evidence |
| --- | --- | --- |
| Unchanged `./scripts/agent-verify.sh`, default all, unconfined ptrace,3600s watchdog |Exit0 in1784.944275s;68/70 suites passed,2skipped,0failed,0excluded; clean source before/after | `/tmp/fathomdb-037-s20-independent-full-verify-attempt4.{json,log}` |
| Fresh canonical Python nonce |Exit0 before and after NAPI qualification; nonce `agent-test-1595638`; candidate e485; source native SHA `1da521b3f81051e69b23b5f11dd461ebecc469dc0bac77faeaa73a7b5b46d825` | `/tmp/fathomdb-037-s20-independent-attempt4-{nonce-validation.log,final-nonce-validation.log,python-receipt.json}` |
| Required actual two-core stress, unchanged `check-low-core-concurrency.sh --require-taskset` |Exit0 in12.968839s; default3iterations×2targets; CPUs0,1; all6target runs passed7tests each | `/tmp/fathomdb-037-s20-independent-{rust-scoped.json,low-core.log}` |
| Feature-enabled `fathomdb-embedder --features default-reranker --lib ce_windows::tests` |Exit0 in25.328989s including build;7passed,0failed,0ignored | `/tmp/fathomdb-037-s20-independent-tokenizer.log` |
| Explicit CE-enabled NAPI qualification build, offline installed CLI |Exit0 in29.236100s; features `default-embedder,default-reranker`; shipping source flags untouched | `/tmp/fathomdb-037-s20-independent-ce-napi-build.log` |
| Exact existing seven-case TypeScript CE file, TAP reporter |Exit0 in0.648051s;7passed,0failed,0skipped,0cancelled | `/tmp/fathomdb-037-s20-independent-ce-napi-tests.log` |

Node26.13.1/npm11.20.0 and root checkout-owned Python were selected explicitly. The two Rust scoped checks ran on clean865 and carry to e485 only because all six recorded native source/config/fixture/script Git object identities match exactly; equality was independently checked before attempt4. No duplicate Rust scoped run was made. The source/nonce remained intact during later NAPI qualification; no redundant Python winner probe or Python rebuild was made.

The low-core run used the unchanged script's required taskset0,1 launch for every target. Those CPUs were available. A separate actual-affinity probe observed[0,1]; the stress child had already completed when live inspection was attempted, and that distinction is recorded rather than fabricated.

## Artifact and source binding

- The standard full-gate Node artifact SHA `45c25bb834cc56354a4c62ccb50e2886b8cc309acb7cb97a1ddd364d56298c72` was retained byte-for-byte under ignored `data/0.8.37/slice-20/verification/attempt4-standard-45c25bb834cc56354a4c62ccb50e2886b8cc309acb7cb97a1ddd364d56298c72.node` before the qualification override.
- Qualified actual-loaded Node path was independently observed via Node's module cache: `/mnt/data/worktrees/fathomdb-0.8.37/src/ts/fathomdb.linux-x64-gnu.node`, SHA `6e64283787c08d9630a2c485a079949f7c5b3678f110e7987776ff925ede278f`. It matches the explicit qualification output. Six cached BGE/TinyBERT loader assets were rehashed against the existing qualified pins before runtime tests; no model download or new model identity.
- Detailed commands, actual exits, log/content hashes, cached asset pins, compiled-test hash, before/after source and archive identity are in `/tmp/fathomdb-037-s20-independent-ce-napi.json` and the attempt4/scoped JSON records. No raw dump was placed under tracked plans.

## Preserved nonpasses

1. Attempt1 on cc0 stopped at coordinator request after516.325s following two fast experiment wrapper-digest failures from the retained installed .36 control. It is `STOPPED_AFTER_FAST_FAILURE`, not green.
2. Attempt2 on cc0 stopped at coordinator request after418.811s following the real-repository hygiene self-test's rejection of a tracked raw diagnostic log. It is `STOPPED_AFTER_DOC_HYGIENE_FAILURE`, not green. Recovery preserved raw bytes in ignored data, not an extension rename/check suppression.
3. Attempt3 on865 completed exit1 after2140.446s:67passed/1failed/2skipped suites, no exclusions. Sole failed suite was Python: `test_catalog_covers_the_search_signatures`, exact assertion `search:ce_observations` (1896passed,1failed,37skipped within Python). Its fresh nonce still validated. The reviewed test-first Python EARP catalog fix was integrated before fresh attempt4; no existing oracle was weakened.

All prior JSON/raw evidence files remain distinct and unchanged. No attempt was silently retried by the verifier. Attempt4 is the first full aggregate pass.

## Limits retained

The writer's all-features host attempt remains failed/unqualified on Linux Apple-only objc2 and missing nvcc prerequisites. No all-feature green or gate waiver is inferred. This work ran functional verification only; no performance/quality/R3 campaign, learned policy selection, new cap/default promotion, ORT/model identity change or release publication was performed. Those holds remain governed by the approved contracts.
