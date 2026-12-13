---
title: Slice 10 integration review
status: COMPLETE
target_release: 0.8.37
date: 2026-12-12
---

# Slice 10 integration fixture and runner-binding supplement

Verdict: APPROVE the two concrete execution corrections below. No product or
oracle change is required or authorized by this review.

## Real CE proof fixture

Inspected new `test_real_owned_ce_forwarding` and initial failure receipt
`/tmp/fathomdb-037-s10-real-ce.log`. It creates `ReadView()` then copies its
`valid_as_of=None` into a strict benchmark request. The public SDK intentionally
allows this default read view; the benchmark codec intentionally requires an
explicit nonnegative integer for reproducible timing/validity. Failure occurs
in `_validate_arguments` before `_search` or CE forwarding is reached.

Correct this newly authored fixture to `sdk.ReadView(valid_as_of=2000000000)`.
Use that same view/timestamp for both CE-on and depth0 control. These new docs
have no explicit validity windows, so the explicit timestamp does not selectively
remove a difficult case or weaken retrieval correctness. Preserve the existing
assertions: nonempty hits, all CE-on scores finite and non-null, and nonempty
depth0 hits with all CE scores None. Do not edit the driver to accept None.

This is a fixture-authoring correction, not evidence that the implementation was
RED or that CE is now qualified. Retain the initial failure receipt and require
an actual passing opt-in CPU run. Model absence/skip cannot qualify B03. The test
uses a real database and real SDK; no database fake was added.

## Output path correction

`experiments/sdk_benchmark.py:554-565` explicitly requires a new, absolute output
root outside the repository. Earlier plan examples with repo-relative
`data/.../run-output` were not executable. Substituting a fresh
`/tmp/fathomdb-037-s10-...` output root is the correct existing-contract binding,
not a benchmark/feature treatment or expansion of approved scope. Update the
plan/manifest command examples to agree with actual receipts, retain invalid
setup logs, and hash the actual resolved manifest.

I independently called the existing read-only `preflight` on actual
`resolved-b01.json` with an uncreated external validation-only path. Exit 0;
plan SHA256 `d89aaa310748c03e7e2e220f3983d5fbb59a148c99d6edc41095de859c3291ef`.
The actual arm's runtime, driver, native library and bootstrap CLI byte hashes
all match their declared digests. No run directory was created by that check.
This certifies binding consistency, not the source-build chain or benchmark
metric validity.

Real CE proof/full verification and any dependent cells still need their actual
execution evidence. Preserve separately reported blocked oracle/quality cells;
these setup corrections waive none of them.
