---
title: Slice 20 verification preparation recovery
status: COMPLETE
target_release: 0.8.37
date: 2026-12-13
---

# Correct preparation before restarting the unchanged gate

The implementation and independent approval remain unchanged. Neither stopped
run is a full pass. Preserve both attempts and their exact failure evidence in
[the verification record](verification.json), without rewriting their outcomes.

1. Attempt1 stopped after a strict public-wrapper mismatch: the measured .36
   control remained installed while the repository wrapper had changed. The
   canonical checkout-owned build now matches the source wrapper exactly, and
   both failed tests pass unchanged. The old control was retained before rebuild.
2. Attempt2 stopped after the real-repository hygiene self-test rejected the
   tracked raw diagnostic log. The checker itself emits an advisory, but its
   regression test requires a clean repository. Preserve identical raw bytes
   under ignored `data/0.8.37/slice-20/verification`, remove only the task-created
   tracked copy, and record the retained path and SHA. Do not rename a raw dump
   inside plans to evade the policy, weaken tests, or suppress the advisory.
3. Before restarting, require the direct hygiene check, its complete self-test,
   the complete13-member docs/plan group, Markdown/state checks and independent
   review of this metadata correction. Read the retry/provenance memory and
   failing assertions; this is a deliberate preparation correction, not a blind
   retry. No production source or functional oracle changes.
4. Commit the reviewed preparation. Prepare the owned wheel against that clean
   candidate; verify current source/installed wrapper hashes again. Keep exact
   Node26.13.1/npm11.20.0 and owned Python tools. Restart the unchanged full
   `agent-verify.sh`, with distinct artifacts and a3600-second watchdog; freeze
   tracked files until terminal source/nonce checks finish. No green inference
   from prior scoped passes or stopped attempts.
5. Then run the required actual two-core frozen/status-cache stress and only
   necessary uncovered CE-enabled qualification checks. Close the slices only
   against actual results. Platform all-feature failure and unrun quality/resource
   pilot remain explicit; defaults and publication holds remain unchanged.

## Catalog integration found by the complete run

Attempt3 completed with67suite passes, one Python-suite failure and two skips.
The native nonce was valid; the aggregate was not a pass. The existing EARP
signature-coverage test caught the omitted CE catalog entries. The
[independently reviewed fix](earp-fix-review.md) adds two real SDK capabilities
with correct observability/semantic classes and documents the closed config
subset. Original assertions and config/runner admission remain unchanged.
Affected checks pass363tests with one existing opt-in skip.

Required actual two-core3×2stress and seven feature-enabled tokenizer tests
passed independently on8650332c. Their exact Rust/config/test object identities
match the Python-only catalog integration; see
[native scoped evidence](native-scoped-verification.json). Do not label these
scoped passes or the failed aggregate as a new full gate. Prepare the owned
artifact against the next clean candidate and rerun the unchanged full verifier
with new immutable attempt4artifacts; retain platform and quality limits.

## Final outcome

Attempt4 passed the unchanged full verifier on clean `e485ed071` in29m44.94s:
68suites passed,2skipped,0excluded, fresh nonce validated. The CE-enabled Node
qualification then passed7/7with0skips; final nonce validation remained green.
The earlier stopped/failed attempts stay nonpasses. See [verification](verification.json).
