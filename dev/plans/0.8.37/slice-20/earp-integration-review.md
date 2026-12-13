# S20 EARP integration evidence review

**APPROVE — no P0, P1 or P2 findings.**

Independent read-only review of the pending metadata in
`/mnt/data/worktrees/fathomdb-0.8.37` at
`c65229196f127da0bdb7a70285277b567e32458e`. No tests, builds, models or tracked
edits were performed by this reviewer.

- The integrated EARP delta is exactly the previously approved three-file fix;
  independently recomputed patch SHA-256 matches
  `16560966eeadb687fd1613dbe7bad1c9eb66e672ad84103c87aafd1ee24cf4a2`.
  The copied independent review is identical. Original signature coverage and
  campaign/config admission remain unchanged.
- Attempt3 evidence records exit1,67 suite passes, one Python-suite failure,
  two suite skips and no exclusions. The raw Python receipt reports the named
  catalog failure with1896 other tests passed and37 skipped. Fresh nonce
  validation belongs to candidate8650332c and is not represented as aggregate
  success. All eight newly referenced archived evidence files exist and match
  their recorded SHA-256 values.
- The actual low-core script is unchanged and invokes each cargo test through
  `taskset -c 0,1` under `--require-taskset`. The retained log records six
  successful7-test blocks and completion of3 iterations across2 targets.
  The separate affinity probe truthfully identifies itself as a separate probe,
  not live inspection of the terminated stress child. Feature-enabled tokenizer
  evidence records7 passing tests. No soft affinity fallback or ignored test is
  presented as actual constrained execution.
- Independently checked all six recorded Rust/Inspector/Cargo/test/low-core
  Git-object identities at the executed8650332c candidate and catalog
  integrationc6522919. They equal the recorded before/after/integration objects.
  The entire commit delta between those candidates is the three reviewed Python
  EARP files, so carrying forward these explicitly scoped native proofs is
  justified; it does not carry forward full-gate acceptance.
- State and verification records still require full re-verification. The updated
  recovery plan requires a clean committed candidate, fresh owned setup and new
  immutable attempt4 artifacts from the unchanged full verifier. All-feature
  host limitations, unrun quality/resource pilot, unchanged defaults and
  publication holds remain explicit. No slice closure or quality promotion is
  inferred from the partial proofs.

This approves the metadata and scoped-proof carry-forward only. It does not
claim the currently running metadata validators or the next aggregate run
passed; the required full gate remains outstanding.
