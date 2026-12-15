# How to Prompt This Repo (FathomDB)

Concise operator manual for getting high-signal, low-ceremony engineering results from AI coding agents (Antigravity, Claude Code, Codex) in FathomDB. Grounded in [AGENTS.md](../AGENTS.md), [RELEASE-AND-SLICE-PLANNING-TEMPLATE.md](plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md), and the [2026-12-15 prompt & workflow journal](repo-hygiene-and-prompt-collaboration-journal.md).

---

## 1. Pick the Right Mode at Turn 0

The #1 source of wasted tokens and runaway sessions is letting an exploratory question snowball into a multi-slice implementation inside the same chat. Declare intent in the first 1–3 lines:

### A. Read-Only Questions & Research (Zero Mutations)

```text
[READ-ONLY QUESTION]
Inspect <files / roadmap / design> and answer: <question>.
Do not create branches, edit files, or draft implementation plans.
```

If an exploratory thread turns into real release work, close it with a 1-paragraph handoff and open a fresh session for execution.

### B. Light Chore / Tooling / Docs (`Light` Profile)

Skip Slices `0–9` and per-slice `plan.md`/`status.md` files:

```text
MODE: EXECUTE | PROFILE: Light | USE $release-slice-loop
WORKTREE: /mnt/data/worktrees/<name> (branch chore/<name> off origin/main)
GOAL: <1-2 sentences>
GATES: TDD on executable scripts/tests, scoped lint/tests, 1 independent adversarial diff review before merge.
```

### C. Feature Release or Slice Coordination (`Standard` / `Full` Profile)

```text
MODE: COORDINATE | PROFILE: Standard | ROTATE_AFTER: 2 slices | USE $release-slice-loop
WORKTREE: /mnt/data/worktrees/fathomdb-<x.y.z> (branch dev/<x.y.z> off origin/main)
GOAL: <release or slice scope>
PREWORK: Run dev/plans/workflows/prework-fanout.py (Antigravity) or parallel read-only audits, then stop at HITL Gate 1.
```

- Use **`Standard`** for normal SDK/engine/CLI/MCP feature releases (no schema migrations or durability/security rewrites).
- Use **`Full`** only for schema migrations, WAL/recovery/erasure/security invariants, or multi-platform ABI/CUDA/packaging work.

---

## 2. Invoke Installed Cross-Harness Skills Instead of Re-Typing Loops

Three canonical global skills are installed across Codex (`~/.agents/skills/`), Antigravity (`~/.gemini/config/skills/`), and Claude Code (`~/.claude/skills/`):

| Skill | When to Invoke | What It Replaces |
| --- | --- | --- |
| **`release-slice-loop`** | Planning or executing any feature slice | Re-typing `Req/AC/Design -> Blast-Radius -> Adversarial Review (findings + remediation + improvements) -> Fix/Re-review -> TDD RED/GREEN -> Adversarial Code Review`, coordinator edit caps, and 2–3 slice rotation |
| **`almost-escape-hunt`** | Pre-tag hardening (`Full` releases / Slice 55 slot) | Re-typing the prompt to mine tail-end fixes & post-release regressions from the last 2–4 releases, build non-vacuous adversarial + stress probes, and test Linux / 2-core / VM / device targets |
| **`release-publish-gate`** | Pre-CI freeze, `v*` tagging, and post-release closeout | Catching stale README versions late, re-approving chained commands, forgetting Trusted Publisher preflight, or leaving primary `main` stale / merged worktrees behind |

---

## 3. Use Deterministic Loops for Deterministic Work

Do not spend LLM tokens or manual polling loops on checks a script can execute deterministically:

- **Prework fan-out (Antigravity `run_workflow`):** Run `dev/plans/workflows/prework-fanout.py` with `Args: {"release": "<x.y.z>", "profile": "Standard", "plan_dir": "dev/plans/<x.y.z>"}` instead of spawning 7 subagents and polling timers manually. See [workflows/README.md](plans/workflows/README.md).
- **Pre-CI README & docs version audit (before pushing candidate to `main`):**

  ```bash
  python3 scripts/release/check-version-pins.py --version <X.Y.Z> --expected-published <PREV>
  ```

- **Worktree & base preflight (before spawning any release/slice worktree):**

  ```bash
  bash scripts/preflight.sh
  ```

- **Post-release closeout (align primary `main` + prune clean merged worktrees safely):**

  ```bash
  # Preview first (dry-run default):
  bash scripts/release/post-release-closeout.sh --prune-merged
  # Apply when satisfied (never touches dirty, locked, or unmerged worktrees):
  bash scripts/release/post-release-closeout.sh --apply --prune-merged
  ```

- **Cross-repo consumer qualification:** Exchange structured JSON + Markdown qualification receipts via a neutral directory outside both repos (such as `/mnt/data/worktrees/_handoffs/`) rather than copy-pasting conversation IDs and reports between separate agent chats.

---

## 4. Release Authorization Envelope (Avoid Re-Approval Fatigue)

When authorizing a public release, grant one bounded envelope so the agent can execute prefix-matchable single-binary commands without re-asking 5–8 times:

```text
USE $release-publish-gate
AUTHORIZED_RELEASE_ENVELOPE (v<X.Y.Z>):
- Run check-version-pins.py + pre-CI doc/lint checks, merge to main, and wait for cross-OS ci.yml green
- Tag v<X.Y.Z>, route CUDA/self-hosted runners via repo helpers, and monitor release.yml
- Verify live registries (crates.io, PyPI, npm), GitHub Release, clean install smokes, and Docs/Tegra Pages HTTP 200
- Land post-publish truth commit and run post-release-closeout.sh --apply --prune-merged
STOP ONLY IF: ci.yml fails, a new package lacks Trusted Publisher OIDC, or sudo/interactive auth is required.
```

---

## 5. Coordination, Session Rotation & Harness Specialization

- **Enforce Coordinator edit budget:** In multi-slice releases, keep the main thread editing only planning/state/memory docs (`dev/plans/`, `dev/ROADMAP.md`, `dev/agent-memory/`) or trivial `<= 20`-line glue; delegate source/test/multi-file edits to scoped subagents in isolated worktrees under `/mnt/data/worktrees/`.
- **Rotate sessions proactively:** Rotate coordinator sessions after Prework (`0–9`), every **2–3 execution slices**, and before final publication. State lives on disk (`dev/plans/release-state-<ver>.json` + `dev/plans/runs/STATUS-<ver>.md`), not in chat history.
- **Expect plain-English HITL packets:** Require agents to use structured multi-choice prompts (`ask_question` / `AskUserQuestion`) with plain-English impact (not bare internal IDs), 2–3 numbered options, and a clear recommendation with rationale.
- **Lean into harness strengths:**
  - **Antigravity:** Release coordination, `run_workflow` parallel prework fan-out, architectural design + independent `pro` adversarial reviews, and interactive HITL planning.
  - **Codex:** Deep isolated slice execution, independent pre-tag `almost-escape-hunt` stress campaigns, and end-to-end verification harnesses.
  - **Claude Code:** Focused single-session deep dives, surgical fixes, and cross-family second-opinion audits.

---

## 6. Anti-Patterns to Stop Immediately

1. **Never let a question turn into a 5,000-step release** in the same conversation without rotating and declaring a Ceremony Profile.
2. **Never skip independent adversarial review** on plans, designs, or code diffs—a single focused `pro` review catches real P1 bugs far faster than extra status documents.
3. **Never add prose memory bullets when a 20-line script can check the invariant** (move mechanical checks into `scripts/`).
4. **Never share a working tree across concurrent file-mutating writers** (`AGENTS.md` § 7 & § 10).
5. **Never rely on narration for git or test state**—verify from `git rev-parse`, `git status`, and actual command exit codes.
