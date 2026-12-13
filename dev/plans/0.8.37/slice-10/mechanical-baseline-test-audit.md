---
title: Independent scoped test baseline audit
status: APPROVED
target_release: 0.8.37
date: 2026-12-13
---

# Seq-426 broad experiment failures: baseline attribution

Verdict: all17 observed failures are independently reproduced on unchanged
HEAD-only sources with the new mechanical runner/test absent. They are baseline
failures or unavailable historical assets, not regressions introduced by this
diff. The requested broad pytest run remains RED; do not call it green.

## Actual evidence and controls

- Current candidate before changes:1e21532e52286073a9b1d19e8ac9341b9dd1458f.
- Supplied broad run /tmp/fathomdb-037-mechanical-experiments-final.log ends:
 17failed,1226passed,31skipped in145.04seconds. The new runner's41tests pass
 separately; that does not erase the broad failures.
- Created a temporary immutable git-archive HEAD source control at
 /tmp/fathomdb-037-mechanical-head-control-m0ngx178, covering experiments,
 tests/experiments,scripts,src/python/eval and relevant root/perf manifests.
 This is a selected-source control, not a claimed full workspace checkout.
- Both new sdk_mechanical_baseline.py and its new test are absent from control.
 Compared1713 control source/config/script/fixture files against the current
 checkout: zero byte differences. New runner cannot be imported by this control.
- Executed exactly the17 original failing node IDs on that HEAD-only snapshot
 using the same checkout-owned interpreter, PYTHONPATH bound to control sources
 and cache disabled. Actual pytest exit1:17failed in0.46seconds. Same node IDs
 and failure classes/messages reproduced (only temporary root path differs).
 No model, database, build, full gate or benchmark was run.
- Control metadata/node IDs: /tmp/fathomdb-037-mechanical-head-control.json;
 actual result: /tmp/fathomdb-037-mechanical-head-control-exit.json;
 full control log: /tmp/fathomdb-037-mechanical-head-control.log.

## Exact grouping and causes

1.12failures in test_release_0825_slice71.py all read missing historical
 dev/plans/runs/0.8.25-slice-71/receipt.v1.json before validator assertions.
 This asset is not tracked/present in currentHEAD; no newrunner edit affected it.
2.1failure in test_release_0825_slice71b.py: missing historical untracked
 data/performance-benchmarking/scale-02/slice71b/scale02-input.v1.jsonl. Manifest,
 validator, probe/config and test are unchanged. No sourcefixture fabrication.
3.1failure in test_scale_02_scale_followup.py: historical dependency digest
 mismatch. Config's baseline40000 record expects76445f78...d6e5 but actual
 unchanged record hashesfd107e42...10d7; baseline50000 expects5ce02194...b184
 but actual57021675...6eff. Existing loader correctly rejects dependency drift.
 Test's later seq265 expectation also differs from config's seq266, but it is
 not reached in the observed failure; do not relabel it as the observed cause.
4.1failure in test_locomo_live_executor_review_remediation.py: its helper creates
 parent_context=() for PARENT cells, while the unchanged validator requires a
 nonempty bounded context. Error: PARENT cell receipt parent context exceeds
 the released bound. Reproduced onHEAD without the new runner or test imports.
5.2failures in test_sdk_rust_patch_policy.py: unchanged test calls absent
 sdk_driver_duplicate_patch in unchanged scripts/check-pinned-override-rot.py.
 The function is actually absent from the script source. This is NOT evidence
 of a new module collision; an isolated HEAD-only run reproduces the same
 AttributeError without mechanical test collection.

## Scope consequence

No P1/P2 regression from the new runner is established by these17failures, and
none needs an out-of-scope product/test/oracle change to run the already approved
fixed campaign. Keep broadpytest exit1 and this attribution in durable receipts;
retain the independent newrunner approval/scoped Ruff/Pyright/41pass evidence
separately. This audit does not waive a gate, modify tests, manufacture historical
assets or declare a broad green result. Do not run a full workspace gate or
repair unrelated historical experiments under this narrow owner mandate.

## Original-wheel archive availability follow-up

Reusing the same qualified installed production nativeb335... can be supported
without a forbidden rebuild when the old /tmp wheel archive is gone. Bind and
verify installed distribution RECORD and direct_url metadata, every hashed
installed distribution file, exact native digest, original qualified wrapper
identity and unchanged historical owned-build receipt. direct_url archiveSHA
must equal the historical b790... receipt. Disclose that the original archive
is unavailable and was not freshly rehashed. Installation metadata is evidence
of the installed state/origin record, not cryptographic proof of an unavailable
wheel. No alternate native/model, SDK modification or download is implied.
This is advice pending independent review of the actual narrow implementation
and RED mismatch tests, not approval of yet-unseen code.
