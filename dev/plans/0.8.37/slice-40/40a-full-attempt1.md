---
title: Slice 40A original full verification nonpass
status: CLOSED
target_release: 0.8.37
date: 2026-12-13
---

# 40A independent full verification

NONPASS / REQUEST_CHANGES. Clean candidate `468744b8f0504b4fc75a9e8e01903ea14f238134` completed its one unchanged default-all attempt with **62 PASS, 6 FAIL, 2 SKIP, 0 excluded** (70 registered,68 ran). Canonical elapsed:2,494.868s (41m35s). Source and HEAD stayed unchanged and clean.

The outer command supervisor returned143 while the original detached gate kept running. The original gate completed every registered suite and printed the failure summary below; its OS wait status is **unknown**, not inferred. A read-only sibling strace attachment was denied by the OS and did not attach or alter the gate. No rerun, patch, ref change, waiver, exclusion, test-oracle edit, campaign or provider call occurred.

```text
registered=70 ran=68 passed=62 failed=6 skipped=2 excluded=0
FAILED SUITES: test-release-publish-and-smoke test-docs-and-plan-contracts test-governance-pins test-program-experiment-harness test-program-experiment-native test-python
FAIL verify at step=test tier=all (2494868ms elapsed)
```

## Findings that block qualification

- Release baseline ancestry: actual C1 is not a descendant of shared `dev/0.8.37` at840da50dd. Original unaltered diagnostic:

```text
HARD  FAIL release-state preflight: target HEAD 468744b8f0504b4fc75a9e8e01903ea14f238134 is not a descendant of release baseline refs/heads/dev/0.8.37
HARD  dependency Slice 30 is not verifiably closed in release state
```

- Current generated-doc index census still expects61, actual63 (`scripts/tests/test_generated_public_docs.py:44`). Preserve exact row/determinism checks when recording the two approved new helpers.
- Governed fixtures still expect101 signed spellings/61 live operations versus105/63. The pin also falsely identifies de61e5684 as containing blob e5f9d0fb; C1 actually contains it. Authorization remains seq429; content provenance must identify a reachable real content commit. Existing negative drift and frozen-fixture oracles must remain strict.
- Experiment registry omits explicit `pack_evidence` and `map_ce_winner_to_evidence` dispositions. Existing strict coverage correctly raises:

```text
ValueError: SDK registry drift against live governed operations
```

  Harness28failed/388passed/8skipped; native3failed/58passed/11skipped. Helpers should receive the existing explicit pure-helper exclusion, with no measured driver/schema/campaign route.

- Python:6failed/1905passed/37skipped. All six stop at the unchanged CLI lookup (`test_slice50_postgres_exit_and_combine.py:43`):

```text
AssertionError: fathomdb CLI binary not built (target/{debug,release}/fathomdb)
```

  The owned dedicated-target CLI exists (SHA377dee7c78b9a268d2df67b06cc30044b8552f3c150fc44f6b60aed64d7b8c70); approved PATH omitted its directory. Correct executor setup, preserving the tests.

## Verified successes and retained proof

Complete lint/typechecks passed. Strict security passed with zero violations, zero blockers and zero downgrades, including AC036 ptrace and AC037 live catch. Workspace Rust, low-core, heavy engine/SDK, lifecycle smoke, TS and hermetic NAPI suites passed. TypeScript results: 708 passed, zero failed and eight skipped (716 tests). Two canonical suite skips are opt-in SurrealDB and FUSE NoNewPrivs; no exclusions were requested.

Fresh hook nonce `agent-test-2351660` binds C1 to native `db0ac3db8b1a5bce4176268f9adb1f2bdc4be102202882d024ef2441ea22c5f6`. The canonical gate validated it, and independent validation passed before and after preservation/identity probes. Captured hook wheel SHA73d7ef90ff2565ccc3dcdfd4275eaf93c08d040bafd4b27cde6ca9901b2ca47b contains exactly that native. Owned and source Python wrapper hashes match (`4751e3bedc39d8a81a0041ac1d14f00206a5465256c25337f6e93aac34be1af4`).

The TS suite's debug/test-hooks build and subsequent production hermetic rebuild are distinct profiles. Final loaded production NAPI hash isee3069e65ed7045b34f13d615bf4292b5485c3446d9b76d27230963df96c2cb2. Retained debug artifact hash is0ff203a52b2ab77d06c2fe0f9a74a61ce02035b5abf95ddae8008d6e07dab528; its provenance is canonical build commands plus retained target artifact, not a fabricated in-test hash receipt. Both binaries, actual post-run loaded identities, wrappers, owned/hook wheels/native, CLI, raw final/failure logs and successful remaining suite logs are retained under:

`/mnt/data/fathomdb/0.8.37/slice-40a-qualification/468744b8f0504b4fc75a9e8e01903ea14f238134/verifier`

Manifest: `preservation-manifest.json`. Canonical runner normally removes successful spill logs; those completed before the read-only watcher began are represented by the main raw gate log, not reconstructed logs. All failure logs are preserved verbatim.

## Closure assessment and handoff

Metadata-only repair cannot establish closure: the executable experiment registry and approved-surface census/provenance omissions also need reviewed correction. The proposed first five-file repair was independently reviewed without application; the newly found generated-doc census is an additional sixth-file correction. Keep helper runtime source AS-IS; obtain concrete targeted GREEN and clean corrected candidate before seeking the owner's explicit exception for another full attempt. C1 has no aggregate full-green claim and does not establish all-platform/CUDA/quality/performance/publication readiness.

Execution ownership is released: original gate group is empty, both managed watchers were reaped exit0, detached watcher is absent, and no process has a working directory in A. No children or commands remain active. Artifacts are outside A before its eventual authorized removal. Remaining approved4h budget is approximately139.9min after54min implementer use and conservative verifier wall time; no additional full run is authorized here.
