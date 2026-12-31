---
title: Slice 20 local completion record
status: COMPLETE
target_release: 0.8.37
date: 2026-12-13
---

# O8/O1 mechanically qualified on the local release branch

Seq-428 is implemented and independently reviewed. Verified source candidate
`e485ed07105a5497dfbdd07ff5ff278ca0f18312` is on local `dev/0.8.37`; this is
not an origin/main, publication or release-readiness claim.

- O8 reports actual finite raw logits, explicit inference/fallback status,
  full pre-limit phase populations and query-scoped cache/work accounting.
- Opt-in O1 samples1–4original-byte windows under a1–160whole-query pair budget,
  deterministic earliest-span ties and exact body/revision witnesses. It keeps
  the disabled offset-free head path and existing RRF head/tail semantics.
- Rust/Python/TypeScript ordinary, frozen and evidence paths forward the options.
  MCP and non-CE projected/text-only paths refuse unsupported controls explicitly.
  Existing shipping CPU feature flags are unchanged; CE requires a CE-enabled
  compiled profile. No Exact grouping mode or new governed operation was added.

[Independent verification](independent-verification-report.md) records the unchanged
full verifier passing68/70suites (2skips,0exclusions) in29m44.94s, with a fresh
nonce-bound Python receipt validated before and after qualification. Required
actual two-core3×2stress and7tokenizer tests pass; exact native-source object
identity justifies their carryforward. Separate CE-enabled Node qualification
passes7/7with0skips and proves the actual loaded native artifact hash.

[Verification metadata](verification.json) retains all prior nonpasses, the
reviewed EARP catalog repair, raw artifact hashes and standard/qualified native
artifacts. [Source review](code-review.md) and [catalog review](earp-fix-review.md)
have no remaining P0/P1/P2 findings. [Recovery](verification-recovery.md) records
preparation corrections without weakening a test, hash guard or campaign schema.

Quality improvement, R3 no-answer promotion and long-window absolute latency/RSS
claims remain unproved: inputs are locked, but the resource/pilot campaign did
not run. Default remains head-only. The all-feature union failed on this Linux
host's Apple-only objc2 dependency and unavailable nvcc command; platform/CUDA
qualification stays in Slice70. Publication remains held.
