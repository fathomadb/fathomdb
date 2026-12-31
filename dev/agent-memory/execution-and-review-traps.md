# Execution, Subagent, and Review Traps

Hard-won operational rules governing day-to-day agent execution in FathomDB.

## Worktree & checkout discipline

- **Place worktrees on `/mnt/data/worktrees/<name>`** (cut off `origin/main`),
  never on the root SSD under `/home/coreyt/projects/fathomdb-worktrees/`.
- **One writer per checkout.** Never run concurrent file-mutating sessions or
  subagents in the same working tree — concurrent writers race on `HEAD`,
  branch switches, and uncommitted edits. Isolate each writer in its own
  worktree or serialize them; read-only subagents (research, audit, review) may
  share a checkout.
- **Verify state from git, never from narration.** Before claiming a branch,
  commit SHA, or test result, run `git rev-parse` / `git status` and read the
  actual command exit code directly.
- **Push explicit branch refs** (`HEAD:refs/heads/<branch>`) after concurrent
  or multi-worktree work rather than assuming current `HEAD` tracking.
- **Sandbox note for worktrees:** Linked worktrees store git metadata under the
  parent repo's `.git/worktrees/`. Sandboxed `git commit` / `git push` commands
  that mount the parent `.git` read-only will fail with `Read-only file system`
  and must run with write access to the parent `.git` metadata.

## Reviews, watchdogs & progress reporting

- **Adversarial review fallback:** Every plan, design, and slice diff requires
  an independent read-only adversarial review before landing. When an external
  reviewer is unavailable or rate-limited, fall back to an independent
  adversarial review subagent rather than stalling.
- **Full-workspace gate before green claims:** Scoped checks are for inner-loop
  iteration; never make a release or full-workspace green claim without running
  full-workspace `clippy`, `check`, and `agent-verify.sh` on a clean tree.
- **2-core constrained concurrency stress before tagging:** High-core dev
  workstations mask preemption races that fire on 2-core hosted GitHub Actions
  runners (`0.8.32` `read_visibility_generation` race `15d19f573`). Run
  `bash scripts/check-low-core-concurrency.sh` (pinned via `taskset -c 0,1`)
  during qualification before cutting a release tag.
- **Watchdog & ETA cadence (≤15 min):** Never let a subagent or long local run
  wait silently for more than ~15 minutes without checking progress and
  reporting an ETA to the user. Use event-driven timers (`schedule` with
  `TimerCondition`) instead of tight polling loops.
- **Shared-host benchmarks:** Never stall indefinitely waiting for an idealized
  zero-load CPU on a shared workstation. Use interleaved paired runs / CPU-time
  controls or ask the user to confirm running on the current load floor.

## Act first & clear HITL prompts

- **Act first within agent-appropriate scope:** Before asking the user about
  repo state, CI runs, GitHub runners/environments, reachable build hosts, or
  published registry metadata, probe them directly with read-only / authorized
  tools (`gh api`, `nvidia-smi`, SSH, registry APIs). Escalate only genuine
  human gates (interactive auth/2FA, HITL design rulings, destructive ops,
  `sudo` host edits, and irreversible `v*` tag publication).
- **HITL prompt structure:** Whenever requesting a human decision, keep it
  clear and concise, present concrete numbered options, and state a clear
  **recommendation with justification**.

## Standing scope discipline

- **Physical erasure effort is complete (defects only):** Core physical erasure
  architecture is done; address only concrete defects and preserve existing
  `ROW_OWNED_PROJECTIONS` / `TABLE_MANIFEST` invariants rather than reopening
  erasure design in future release plans.

- **Feasibility is not release scope:** Before recommending a new exhaustive
  retrieval executor, evaluate group-aware candidate collection in the existing
  bounded pipeline and require evidence of the unmet need. Keep constant pass
  count, latency, global memory bounds, output quotas and intermediate candidate
  quotas as distinct claims; none implies the others.

- **Retrieval representation is not grouping identity:** In the Schema41 packed
  attribute encoding, Int/Float/missing share a sentinel; string/boolean filters
  do not prove numeric grouping support. Read authoritative typed values in the
  same snapshot: the indexed property cache is active-only; historical rows need
  their own typed properties > body extraction. Cache absence is not historical
  absence. Bound rowid/body materialization before collectors.
  Recheck `projection_registry.rs` and grouped-path allocation seams when these
  representations change; no data rewrite follows automatically.

- **Frozen eligibility is not query authentication:** Frozen read contexts bind
  eligibility/read state; ranking options belong to individual search requests.
  Preserve reuse unless a separately reviewed query-bound artifact is required.
  Store exact request options in continuations; do not claim an eligibility
  token authenticates grouping or a global ranking result.

- **Scored-body offsets are not automatically source offsets:** CE winners refer
  to exact scored artifact bytes. Verify body hash, sidecar/revision identity and
  byte equality before mapping into a resolved canonical-source locator; derived
  bodies can be unmappable. A stateless packer checks structural consistency,
  not evidence authority or later erasure. Existing pack_context character
  budgets exclude framing, so they are not all-in UTF-8 prompt budgets.

- **Separate selection from probability ordering:** Capability delivery and
  measured downstream benefit are different forecast events. Likelihood tiers
  order selected work after technical dependencies; they do not select release
  scope or promote an easier, lower-value alternative into the product.

- **New release-state activation:** A live release with no landing commits must
  keep its complete implementation ladder in `remaining_ladder`, with
  `next_slice` at its earliest entry. Keep completed planning prework separately;
  do not fabricate landed implementation. Declare all three live generated views
  (plan immediate-next, board current-state and board next-action), then run the
  focused release-state and board-currency tests; view rendering alone does not
  prove those declarations are complete. Use canonical `NOT_STARTED` for untouched
  future slices and expose the board ladder table required by the currency gate.

- **Measurement and verification provenance:** Commit reviewed measurement code
  and predeclare the measurement-classification plan before recording a run.
  Dirty measured code needs exact preserved source evidence and honest retrospective
  classification; never rewrite immutable records or weaken an oracle to qualify
  timings. The native Python verifier requires a clean committed candidate and a
  genuine nonce-bound receipt. A timed-out aggregate gate is not a pass, even
  when its component suites passed independently.

- **Dirty native receipts omit untracked source:** The owned-wheel receipt's
  git-diff digest cannot bind new files until they are staged/tracked. Stage
  new runtime files before a dirty build receipt, and use a clean committed
  candidate with a fresh native nonce for final verification. A native SHA alone
  proves an artifact observation, not complete dirty-source provenance.

- **Prepare before the full native gate:** Fast experiment tests can compare the
  repository wrapper with the installed owned wheel before the later Python
  rebuild. After SDK edits, canonically rebuild that checkout's wheel first and
  verify source/installed wrapper digests match. Preserve measured control
  artifacts before replacing them. Repository hygiene advisories can also fail
  the real-repository self-test: keep raw logs in ignored data or temporary
  storage, with durable path/checksum metadata, and check hygiene before a long
  gate. Never weaken hashes, test assertions or dump policy to recover a run.

- **Freeze the actual full-gate baseline:** Commit coordinator rulings first,
  merge that exact active release commit into the qualifying feature candidate,
  then freeze the release ref until qualification finishes. Metadata-only
  coordinator commits still affect ancestry preflights. Preserve content-pin
  commits through an ancestry-preserving integration.

- **Keep the full-gate waiter detached:** Detach the entire supervisor with closed
  tool pipes, not only its test child. Persist the exact waited exit and timestamps
  outside the checkout. A separate gate process group lets a watchdog stop tests
  while the supervisor remains alive to reap and write receipts. A log marker
  alone never proves the OS exit.

- **Check host PIDs in the host namespace:** A sandbox process namespace can
  report ProcessLookupError for a live detached host process. Use host-namespace
  inspection and recorded PID start ticks for liveness, signaling and exit proof;
  never restart or declare completion from sandbox-only absence. Distinguish
  controller and gate process groups before a deadline signal.

- **Expose checkout-owned tools before the gate:** Prepend the checkout .venv/bin
  and dedicated Cargo target/debug directory to PATH and verify actual resolution.
  Some unchanged CLI tests use PATH rather than CARGO_TARGET_DIR. Correct the
  launch environment instead of weakening their discovery or behavior assertions.

- **Local `nextest`, grouped-suite, skipped-FUSE, and local Windows VM pre-checks before hosted `ci.yml`:**
  Before dispatching the ~25-minute 5-platform hosted `ci.yml` matrix, run
  `cargo nextest run` locally on all new or modified Rust tests (single-process
  `cargo test` masks process-per-test `configure_runtime` `TooLate` errors), run
  `python3 scripts/check-test-target-coverage.py` (grouped engine suites such as
  `op_hooks_suite` forbid process-global `configure_runtime` mutations), audit
  or run canonically skipped local suites (such as FUSE ENOSPC) whenever
  lock/sidecar contracts change, and exercise Windows-sensitive lock, WAL, and
  sidecar tests on the host's local Windows VM (`virsh list --all`) rather than
  discovering NTFS behavior on hosted CI.

- **Run security/dependency advisory bumps in Prework / before Slice 10, never after final qualification:**
  Execute `cargo deny check advisories` / online `security-audit.yml` triage and
  land any required dependency bumps during Prework (before Slice 10) rather than
  discovering advisories after final multi-round qualification and hosted CI.
  Late dependency bumps force either a redundant full re-qualification cycle or
  an unnecessary release deferral (`0.8.38` `seq-454`).

- **Use targeted `FIX-n` re-reviews and tiered review pairing (`0.8.39` retro):**
  When a reviewer returns `APPROVE` on Round 1 and `FIX-n` does not touch their
  core invariants, re-invoke only the blocking reviewer(s) scoped to the fix
  diff rather than re-running approving reviewers. Pair `1× pro` + `1× flash`
  for docs, manifest, qualification, and CI-glue slices (`flash` catches
  mechanical pin/schema drift while `pro` focuses on API/SQL/truthfulness), and
  retain full `2× pro` adversarial review for engine, wire-codec, security,
  storage, and almost-escape-hunt slices (`0.8.39` `retro-notes.md`).

- **Pre/post-`ANALYZE` EQP, per-slice board/registry parity, and parallel CI (`0.8.39` retro):**
  Whenever touching SQLite queries or indexes, assert BOTH pre- and post-`ANALYZE`
  `EXPLAIN QUERY PLAN` seeks (SQLite `3.54.1` flipped `traversal.rs` `Both` keyset
  to `O(N^2)` `>360s` on 2-core CI). Run `scripts/check-board-currency.sh --tip HEAD`
  alongside `scripts/check-release-state-views.sh` at every slice closeout, and
  include `experiments/sdk_registry.py` + `scripts/tests/slice65_managed_connection_owners.py`
  in per-slice checks whenever governed ops or managed connections change. During
  final qualification, dispatch hosted 5-platform `ci.yml` on `release/<ver>` in
  parallel with local `agent-verify.sh`, and use a `12–15 min` watchdog check-in
  cadence (`dev/plans/0.8.39/retro-notes.md`).
