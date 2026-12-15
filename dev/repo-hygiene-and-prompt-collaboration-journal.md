# Repo Hygiene & Prompt Collaboration Journal (2026-12-11 to 2026-12-15)

> **Reference record only** — captures what was audited, built, reviewed, and verified during the December 2026 prompting and workflow-efficiency pass. Active operator guidance lives in [how-to-prompt-this-repo.md](how-to-prompt-this-repo.md), [AGENTS.md](../AGENTS.md), and [dev/agent-memory/](agent-memory/README.md).

---

## 1. Why This Pass Happened

A cross-harness transcript audit (58 top-level sessions, 1,002 real human turns, and 353 subagent trajectories spanning September–December 2026 across Antigravity, Claude Code, and Codex) evaluated prompting patterns, prompt adjustments, token/step economics, and release outcomes.

### Key Empirical Findings

1. **High engineering rigor, high coordination drag:** Adversarial cross-model reviews, real downstream pre-release qualification, and pre-tag "find-a-bug" hardening (`Slice 55`) prevented real production escapes, but operational friction remained high.
2. **Human-as-message-bus overhead (`~8.1%` of FathomDB turns):** Manual copy-pasting of conversation IDs, cross-repo qualification findings, and one-file write exceptions across isolated sessions.
3. **Repeated hand-typing of the quality loop (`~6.9%` of turns):** The same `Req/AC/Design -> Blast-Radius -> Adversarial Review -> Fix -> TDD RED/GREEN -> Adversarial Code Review` loop was re-typed ad hoc rather than invoked as a skill.
4. **Accidental mega-coordinators & coordinator-as-implementer drift:** Exploratory questions sometimes morphed into 40–71 turn single-session releases (up to 8,643 steps, 733.9M cache-read tokens, and 1,513 direct `edit_file` calls by the coordinator itself), whereas Light-profile sessions completed equivalent hygiene work in 10 turns / 317 steps (**~12× cheaper**).
5. **Underused deterministic loops & checkout/worktree drift:** `run_workflow` had 0 invocations vs. 209 `schedule` polling timers; crate/package README version pins were caught manually twice (`0.8.35`, `0.8.36`); primary local `main` lagged `origin/main` by 267 commits across 3 releases (causing fresh sessions to read stale `AGENTS.md` and `dev/agent-memory/`); and merged release worktrees accumulated hundreds of GB on `/mnt/data/worktrees/`.

---

## 2. Completed Work (Landed on `main` @ `6bf5c1cb9`)

| Area | Deliverable | Verification & Outcome |
| --- | --- | --- |
| **Primary checkout alignment** | Aligned local `main` to `origin/main` (`b454b9534 -> 367774c91`, then pushed `6bf5c1cb9`) | Local and remote `main` aligned; pre-commit (`gitleaks`, `check-design-refs`, `ruff`, `md-safe-fix`) and pre-push (`cargo clippy --workspace --all-targets`, `actionlint`) green. |
| **Pre-CI version-pin checker** | [scripts/release/check-version-pins.py](../scripts/release/check-version-pins.py) + [test_check_version_pins.py](../scripts/tests/test_check_version_pins.py) | Scans root `README.md`, all shipped crate/package READMEs, and non-historical `docs/**/*.md` (`pip`, `cargo add/install`, `npm`, `Cargo.toml` snippets, `blob/tree/raw` release links, `git clone --branch release/`, Tegra `.tgz`, and published banners). Auto-derives `--expected-published` from tracked `release-state-*.json` so pre-tag CI never breaks; excludes independent Axis-E `fathomdb-embedder-api` and historical release-note directories. `4/4` tests PASS (wired in `scripts/agent-test.sh`). |
| **Post-release closeout helper** | [scripts/release/post-release-closeout.sh](../scripts/release/post-release-closeout.sh) + [test_post_release_closeout.sh](../scripts/tests/test_post_release_closeout.sh) + [preflight.sh](../scripts/preflight.sh) lag warning | Dry-run default; `--apply --prune-merged` fast-forwards primary `main` and removes only unlocked, clean, merged worktrees while failing closed on dirty, locked, errored, diverged, or unmerged worktrees. `shellcheck --severity=style --enable=check-extra-masked-returns` clean (0 warnings). |
| **Antigravity `run_workflow` template** | [dev/plans/workflows/prework-fanout.py](plans/workflows/prework-fanout.py), [workflow.json](plans/workflows/workflow.json), [README.md](plans/workflows/README.md) + [test_prework_fanout_workflow.py](../scripts/tests/test_prework_fanout_workflow.py) | Supports `Light`, `Standard`, and `Full` Ceremony Profiles (parallel Slices `1,2,3,5,6,7` then Slice `4` synthesizing `0–3`), respects `Cwd`, escapes GFM table cells, pairs results deterministically, and passes `ruff` + `4/4` unit tests. |
| **Context & rules alignment** | [AGENTS.md](../AGENTS.md), [release-and-packaging-traps.md](agent-memory/release-and-packaging-traps.md), [release.md](design/release.md), [RELEASE-AND-SLICE-PLANNING-TEMPLATE.md](plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md) | Added Coordinator edit budget, 2–3 slice session rotation, structured HITL guidance, and mechanical script pointers (`AGENTS.md` 192/300 lines; `check-agents-md-paths.py` PASS). |
| **Cross-harness skills** | Global canonical skills `~/.agents/skills/{release-slice-loop,release-publish-gate,almost-escape-hunt}/SKILL.md` symlinked into `~/.gemini/config/skills/` and `~/.claude/skills/` | All 3 scored **15/15** against `exceptional-skill-builder` rubric with zero Hard-Fail Gate violations. |
| **Neutral cross-repo handoffs** | `/mnt/data/worktrees/_handoffs/README.md` | Sandbox-writable neutral directory for downstream qualification receipts without violating upstream read-only repository boundaries. |

### Independent Adversarial Review Outcome

An independent read-only `pro` adversarial review returned `REQUEST_CHANGES` on the first pass with **7 P1** and **4 P2** findings—including a pre-tag `current_release_banner` mismatch in `check-version-pins.py`, a `pre-commit` `ruff` block (`F821`/`F704`) + `WORKSPACES[0]`-vs-`Cwd` override + empty Slice 4 context bug in `prework-fanout.py`, and fail-open `git status` / missing `locked` worktree handling in `post-release-closeout.sh`. All findings were remediated, re-verified across every linter and test suite, and signed off with **`VERDICT: APPROVE`**.

### First Live Production Receipt (`2026-12-15`)

Running `scripts/release/post-release-closeout.sh --primary-repo /home/coreyt/projects/fathomdb --apply --prune-merged` live on `windchill3` verified `main == origin/main` (`6bf5c1cb9e0c`) and safely reclaimed **`128.77 GB`** across 3 clean merged worktrees (`fathomdb-0.8.37` `127G`, `roadmap-resequence-0.8.37` `1.7G`, `s40b` `70M`) while preserving all 7 dirty or unmerged worktrees (`69.8+ GB` of active WIP untouched).

---

## 3. Proposed Remaining Follow-Up Work (Tracked in `dev/ROADMAP.md`)

1. **Align `scripts/agent-lint.sh` Python Ruff scope with `scripts/hooks/pre-commit`:** Include `scripts/` and `dev/plans/workflows/` in `agent-lint.sh`'s Ruff pass so pre-commit `ruff check` never surprises a contributor after `agent-lint.sh` passed.
2. **Path-scope `cargo clippy` in `scripts/hooks/pre-push`:** Skip full 14-crate `cargo clippy --workspace --all-targets` (`~43s+`) when the pushed commit range touches zero Rust/Cargo files (docs, plans, and shell/Python-only commits).
3. **Antigravity `run_workflow` slice execution pipeline (`dev/plans/workflows/slice-pipeline.py`):** Encapsulate the repeatable `Design -> Independent Review -> TDD Worker -> Independent Diff Review -> Verifier` micro-loop in a Python workflow script returning only verified diffs and verdicts to the coordinator.
4. **Single-entrypoint post-tag live verification script (`scripts/release/verify-published.sh <ver>`):** Wrap live crates.io / PyPI / npm metadata checks, clean-environment consumer smokes, GitHub Release asset checks, and Docs/Tegra Pages HTTP `200` checks into one prefix-matchable command.
