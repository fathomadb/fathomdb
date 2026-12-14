# FathomDB 0.8.37 release status

Gate1seq-419..423; initial Slice10seq-424; extensionseq-425; final mechanical
campaign/closureseq-426; subsequent planning requirementsseq-427.

## Current state

<!-- BEGIN GENERATED release-state:0.8.37:status-current-state -->**Next is Slice 70 (QUALIFICATION-AND-CLOSURE), PREP_COMPLETE_PUBLISH_HELD.** Completed on local `dev/0.8.37` per release state: 10 (`98c733adcb1becb82454ef86f5e098131c1e8f5f`) · 20 (`e485ed07105a5497dfbdd07ff5ff278ca0f18312`) · 30 (`e485ed07105a5497dfbdd07ff5ff278ca0f18312`) · 40 (`13b91d98f7c36ee90b09624d256d63e030333ff9`) · 50 (`f0f2579110b1c331ac108cfb686a2f627d691427`) · 60 (`05a082d16d717e88e65131a7916fa51d89fc4dda`) — state-owned, not an `origin/main` claim.<!-- END GENERATED release-state:0.8.37:status-current-state -->

## Current authority

- Gate1seq-419..423 and G2-S20/G2-S30seq-428 are implemented within their scopes.
  Slices10/20/30 are complete locally, with no origin/main or publication claim.
- [Slice20](../0.8.37/slice-20/status.md): O8 raw receipts and bounded O1 original
  UTF-8 winner spans, Rust/Python/TS parity and intentional MCP refusal; default
  head behavior and shipping feature profiles are unchanged.
- Clean `e485ed071` passed the full verifier:68/70suites,2skips,0exclusions,
 29m44.94s; fresh native nonce validated. Actual two-core3×2stress and7tokenizer
  tests pass; CE-enabled Node qualification7/7,0skips. See
  [independent verification](../0.8.37/slice-20/independent-verification-report.md).
- [Slice30](../0.8.37/slice-30/status.md):12fresh stores/14,400calls in21m40.52s/$0;
  short1k median30.03→111.29–120.76items/s. Identity preserved, defaults unchanged;
  sustained-contention and memory promotion guards remain unproved.
- M02/M03 narrow approved control ceilings remain71.2/111.5ms; lexical3.7ms stays
  provisional. Long-window/resource and R3 quality promotion are not claimed.
  All-feature/platform qualification remains open for70; publication stays held.
- [Slice 40 status](../0.8.37/slice-40/status.md): **40A and 40B are COMPLETE locally on `dev/0.8.37`** (`13b91d98f7c36ee90b09624d256d63e030333ff9`, seq-435): 40A (`4874b7ac1`, 68 PASS / 2 canonical SKIP); 40B qualified candidate `f8de835b7` passed all 4 independent adversarial reviews (Core, Bindings, MCP, Cross-Seam), detached full verifier exit 0 (69/70 suites passed, 1 canonical skip, 0 failed, 0 excluded in 37m 26.5s), actual 2-core low-core concurrency (3x2 PASS), and CE-enabled NAPI (11/11 PASS).
- Owner `seq-436` lifts the `seq-431` post-Slice-40 pause and authorizes completing **Slices 50, 60, and 70** through full qualification and pre-publish CI readiness, stopping before actual `v0.8.37` publish/tag push for owner review (`publication_authorized: false`, worktree removal deferred per no-`rm` rule).
- Slices [50](../0.8.37/slice-50/status.md) (`COMPLETE_ON_RELEASE_BRANCH` `f0f257911`, `seq-437`) and [60](../0.8.37/slice-60/status.md) (`COMPLETE_ON_RELEASE_BRANCH` `05a082d16`, `seq-438`) are closed; [Slice 70](../0.8.37/slice-70/status.md) (`PREP_COMPLETE_PUBLISH_HELD` `8bd418b76`, `seq-439..442`) includes the Carbon-Medium adversarial code review remediations (`F-01`–`F-04`) and Slice 50/60 test wiring (`914d8739b`, full `agent-verify.sh` `69/70` PASS + 2-core stress PASS + `local-dry-run.sh` GREEN + `mkdocs build --strict` PASS), with CUDA `13.0` deferral to `0.8.39` owner-ratified (`seq-441`) and publication held before publish/tag.

## Next action

<!-- BEGIN GENERATED release-state:0.8.37:status-next-action -->**Await explicit publication authorization for Slice 70 (QUALIFICATION-AND-CLOSURE)** — Qualify selected core, documentation and prepare separately authorized publication. **Remaining ladder:** 70.<!-- END GENERATED release-state:0.8.37:status-next-action -->

All slices (`10`–`70`) plus the Carbon-Medium adversarial review fixes (`F-01`–`F-04`) and Slice 50/60 CI/runner wiring (`seq-442`) are locally qualified (`914d8739b`) and merged on `dev/0.8.37` (`8bd418b76`) and `main` (`PREP_COMPLETE_PUBLISH_HELD`, `seq-439..442`). CUDA `13.0` deferral to `0.8.39` is owner-ratified (`seq-441`); paused solely for fresh cross-OS `main` CI confirmation and explicit owner publication/tag sign-off before tagging `v0.8.37`. Actual `v0.8.37` tag push and registry/Pages publication remain held (`publication_authorized: false`, `pages_publication_authorized: false`).

## Implementation ladder

| Slice | Title | Status |
| --- | --- | --- |
| 10 | Baseline, owned setup and evidence-derived acceptance manifests | COMPLETE_ON_RELEASE_BRANCH `98c733adcb1becb82454ef86f5e098131c1e8f5f` |
| 20 | O8 score receipt then bounded O1 windows/winner spans | COMPLETE_ON_RELEASE_BRANCH `e485ed07105a5497dfbdd07ff5ff278ca0f18312` |
| 30 | Bounded profiling/tuning and identity-preserving receipts;20%target | COMPLETE_ON_RELEASE_BRANCH `e485ed07105a5497dfbdd07ff5ff278ca0f18312` |
| 40 | 40A evidence helper (`4874b7ac1`) + 40B group-aware bounded O4 (`f8de835b7`) | COMPLETE_ON_RELEASE_BRANCH `13b91d98f7c36ee90b09624d256d63e030333ff9` |
| 50 | Compatible no-provider query-vector input (`b6ed2199a`) | COMPLETE_ON_RELEASE_BRANCH `f0f2579110b1c331ac108cfb686a2f627d691427` |
| 60 | Four bounded nonblocking measurement checkpoints (`9c5b86489`) | COMPLETE_ON_RELEASE_BRANCH `05a082d16d717e88e65131a7916fa51d89fc4dda` |
| 70 | Integrated qualification, deep alignment, Carbon review fixes & CUDA closure (`914d8739b`) | PREP_COMPLETE_PUBLISH_HELD `8bd418b76a81d6544b2d63cf5be59f25c026fb76` |
