---
title: Slice 10 statistics CI registration review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 verification coverage wiring review

Verdict: APPROVE. No P1/P2 findings.

The complete scripts/agent-test.sh diff against HEAD adds exactly one array
entry: tests/experiments/test_benchmark_statistics.py, alongside the existing
SDK benchmark suites in experiment_track_runner_command. No existing test,
flag, selection, skip, failure handling, interpreter or tier logic was removed
or altered. The unchanged strict agent-verify.sh still invokes agent-test.sh,
so the required rerun will cover the new offline-statistics tests.

Independently inspected the diff and command wiring and ran bash -n without a
syntax diagnostic. This is narrow coverage integration for the approved
benchmark prerequisite, not a test/gate waiver or a new performance framework.
Existing metadata failures remain recorded failures; an already-running older
script does not establish coverage of this entry. Root must report the actual
new strict full-run exit and evidence, including any remaining failures, within
the original verification budget. No measurement rerun or green gate is inferred.

Read-only review; no source mutation, model, build or benchmark execution.

## Final codec property supplement

APPROVE the added `test_ce_option_json_round_trip_preserves_portable_values`.
It generates portable nonnegative u32 depth values and u32-or-None pool values,
JSON-encodes/decodes the actual argument object, calls the strict pure decoder
and checks exact field preservation. It exercises a real codec invariant and
preserves explicit None; no SDK/native/model call or fake database is involved.
Existing separate malformed-value tests retain bool/negative/noninteger/overflow
rejection. No implementation or test oracle was altered by this addition.

Independently ran the targeted property with owned Python and cache disabled:
1passed/30deselected, exit0. Hypothesis warned its persistent example directory
was unavailable in the read-only review executor and used in-memory storage;
no test assertion failed. No new P1/P2 finding. Actual broad verification still
requires its own execution receipt, not an inference from this targeted pass.
