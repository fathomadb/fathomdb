---
title: Slice40A replacement full qualification
status: CLOSED
target_release: 0.8.37
date: 2026-12-13
---

# Slice40A independent replacement full verification

PASS_LINUX_CPU — actual gate exit0 on clean candidate `5f1f7cf23f8c2e0325147a728f29291b05c8e3de` against frozen coordinator `2c39afafa7ff12155e046f8dc09dc2fdd183d06d`. The owner-authorized single replacement attempt completed normally: **68 passed, zero failed, two skipped, zero excluded** out of70 registered suites. Canonical verifier elapsed1,741.360s (29m01s); detached supervisor elapsed1,743.917s, including preflight and normal child reaping.

```text
registered=70 ran=68 passed=68 failed=0 skipped=2 excluded=0
ok verify tier=all 1741360ms
```

## Exact completion and control plane

The entire controller ran detached in its own session with archive-open stdout/stderr and DEVNULL stdin. The launcher returned in0.000401s; no tool pipe or foreground wait owned the long run. Controller PID/PG2962691 (start ticks2643199) retained the actual child wait authority. The separate original gate PID/PG2962741 (start ticks2643226) was the watchdog signal target, not the controller group. TERM59m30/KILL60 were configured but never used. No timeout, forced cleanup, fatal error or artifact-capture error occurred.

`exit_code.txt` contains the actual waited child returncode0; `exit.json` records normal_exit_code0 and no termination signal. `finished_at.txt` is00:56:50.311798 UTC on2026-12-14. Host-namespace checks at00:58:02 confirmed BOTH exact PIDs absent. No gate result was inferred from logs or a live process. The earlier sandbox-only ProcessLookupError was an observer namespace artifact: independent host PID/start-ticks checks showed the original processes alive; no signal/restart followed it.

Source/HEAD stayed unchanged and clean throughout; Root remained frozen at the recorded baseline. Existing C1 helper product objects remain identical. The additional executable qualifications are exactly the independently reviewed repair. All70 registered default-all suites were accounted for, with no exclusions, waivers or automatic retry. Original C1 attempt1 remains NONPASS in its separate archive; it is not relabeled by this successful second candidate.

## Verified coverage

Full lint and Rust/Python/TS typechecks passed. Strict security recorded zero violations, blockers and downgrades, including actual AC036 ptrace and AC037 live catch. Full workspace Rust passed, along with actual low-core concurrency, heavy engine/SDK suites, Slice30 controls, lifecycle smoke, SDK/pin/generated-doc/release-state/experiment tests, Python native receipt and hermetic NAPI checks.

Python:1,911 passed, zero failed and37 skipped. All six earlier CLI cases now execute successfully using the unchanged owned CLI through corrected PATH. TypeScript:708 passed, zero failed and eight skipped (716tests). The two canonical suite skips are the opt-in SurrealDB driver and FUSE's NoNewPrivs prerequisite; they remain explicit and unchanged.

Fresh hook nonce `agent-test-2972207` binds this candidate to native `db0ac3db8b1a5bce4176268f9adb1f2bdc4be102202882d024ef2441ea22c5f6`. The canonical gate validated it; independent validation passed before and after final artifact/identity collection and again at handoff. Fresh disposable test-hooks wheel SHA `a2391bef35668e1832670d80388aca66327d304abe2617c6e74dc75fcd40310f` was captured before deletion and its contained native digest matches the nonce receipt. Owned wheel SHA is `a336dd54bfa4491a2a1c4dcc1007312cee21c96e2fe42d851d74a538d0e1373d`; owned native SHA is `eb1a90dd0f9c2c1fc71220961af488924242a93c01575a33beb640bc93eada7a`. Source and owned Python wrappers share digest `4751e3bedc39d8a81a0041ac1d14f00206a5465256c25337f6e93aac34be1af4`.

The TS debug test-hooks artifact was captured at the native path before TS execution and before the later production overwrite: SHA `0ff203a52b2ab77d06c2fe0f9a74a61ce02035b5abf95ddae8008d6e07dab528`. Ordered close-write events and canonical producer logs retain this linkage; no fabricated in-test hash receipt is claimed. The later hermetic production rebuild and actual post-run wrapper import use SHA `ee3069e65ed7045b34f13d615bf4292b5485c3446d9b76d27230963df96c2cb2`. These are distinct profiles. Both are preserved, with matching existing bytes referenced by content hash rather than duplicated. CLI SHA is `377dee7c78b9a268d2df67b06cc30044b8552f3c150fc44f6b60aed64d7b8c70`.

## Retention, budget and handoff

All run/setup/exit/PID/source/nonce/artifact receipts, raw verifier output and captured suite logs are outside the checkout at:

`/mnt/data/fathomdb/0.8.37/slice-40a-qualification/5f1f7cf23f8c2e0325147a728f29291b05c8e3de/verifier-attempt2`

`preservation-manifest.json` identifies every retained file and content-addressed reuse from the C1 archive or this candidate's prelaunch directory. Those references remain outside A, so worktree removal does not remove the proof. Combined qualification storage is under328MB, below512MiB. New records preserve candidate-specific provenance even where artifact bytes match C1.

The original4hour/$0 allocation remains unchanged. The handoff estimate was115minutes remaining; after conservatively charging10minutes of preparation plus actual supervisor and post-run archival time, approximately72.8minutes remain. Owned setup receipts are retained separately and were included in the owner's handoff estimate. This is a conservative remaining-budget estimate, not an invented exact accounting. No campaign, paid provider call, extra model/GPU task or third full attempt was performed or authorized.

Execution ownership is released: supervisor and gate PIDs exited in the host namespace, all owned descendants were reaped, integrated artifact watcher ended, no A-working-directory processes remain, and no verifier command is active. This qualifies the reviewed slice for local release-branch integration with exact executable/source-tree checks and corresponding cleanup. Preserve C1/content-pin ancestry. No all-platform/all-feature/CUDA/provider-quality/performance/publication readiness is implied; seq431's pause after both parts are reviewed, verified, merged and cleaned up remains authoritative. No Slice50+ work is authorized.

Exact raw log: `/mnt/data/fathomdb/0.8.37/slice-40a-qualification/5f1f7cf23f8c2e0325147a728f29291b05c8e3de/verifier-attempt2/rawverify.log`.
