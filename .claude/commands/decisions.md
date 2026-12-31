---
description: Enumerate the open HITL decisions for the live FathomDB release — situation, options, recommendation
argument-hint: [optional scope — e.g. "before we land Slice 20" or "just the publish gate"]
---

# Open HITL decisions

Enumerate the decisions that are genuinely the owner's (`coreyt`, the HITL) to
make on the live release line. Work from the repo, the live release state file,
the steward ledger, and anything in flight.

## Start from the live machine-readable release state — do NOT assemble one by hand

Resolve the active release dynamically rather than hardcoding a version:

```bash
python3 scripts/release-current.py
```

Read the `state`, `board`, and `plan` paths it emits. The returned
`dev/plans/release-state-<version>.json` is the **single-writer** state file for
the current release. Its `decisions.unruled` and `decisions.ruled` arrays are
the authoritative answer to "what is actually open", and every entry carries a
`source`. Read it first; treat it as the spine of your report and the prose docs
as its evidence.

Cross-check with the ledger projection, which is read-only and advances no
cursor:

```bash
python3 dev/agent-tools/ledgerwatch/ledgerwatch.py --project rulings dev/steward/steward-ledger.jsonl
```

Caveat: the ledger keys by `seq-N` (and is an append-only decision *record*, not
the live open set). The live open set is always the active
`dev/plans/release-state-<version>.json` returned by `scripts/release-current.py`.

Then read, in this order, for the framing behind each item:

- The active `dev/plans/<version>/plan.md` and `dev/plans/<version>/prework/gate-1-rulings.md` (if present).
- `dev/plans/0.8.20-0.9.0-PROGRAM-SEQUENCING.md` — active program sequencing of record.
- The active `dev/plans/runs/STATUS-<version>.md` board (verified against git via `bash scripts/check-board-currency.sh --tip HEAD`).

## Then harvest the SESSION — the repo does not know about these

The sources above only know what has been written down. **A question raised in
this session and never recorded is invisible to every one of them**, and it is
usually the one actually blocking progress. Sweep the conversation for:

- anything a subagent **escalated** and you triaged but did not yet place;
- anything you deferred with "I'll flag this" or "worth your attention" and no
  durable id was minted;
- assumptions you stated and acted on that the owner never actually confirmed;
- work you scoped or re-sequenced yourself that arguably crossed into an
  **always-HITL** boundary.

Mark each one **`[session]`** so it is clear at a glance which items have no
repo home yet. If the owner closes a `[session]` item, it gets a durable `seq-N`
entry at close time.

## What qualifies

Follow the decision-rights boundaries in `AGENTS.md` §7 & §11 and
`dev/plans/prompts/RELEASE-AND-SLICE-PLANNING-TEMPLATE.md`:

- **Observe / verify**, **analyze / triage**, and **propose** are **autonomous,
  always**. Never escalate read-only inspection or repo/CI/registry checks that
  can be verified directly.
- **Mutate the repo within an approved slice/plan** is **autonomous under the
  standing mandate** for that defined unit of work.
- **Change program direction or cross an irreversible gate** — a release slot,
  moving scope between releases, altering a governed surface pin without
  pre-sign, destructive/privileged (`sudo`) host ops, interactive auth/2FA, or
  pushing a `v*` publication tag — is **ALWAYS explicit HITL**.

## Ruled decisions are CITED, never re-opened

Before listing anything, check it against `decisions.ruled` in the live
`dev/plans/release-state-<version>.json`. If it is already ruled, write
**"already ruled at `<source>`"** and move on — do not re-surface it, do not
schedule a confirming check, and do not ask the owner to reaffirm it.

## Do not pad the list

**Zero open decisions is a valid and useful answer** — say so plainly rather
than manufacturing one to fill the template. Rank genuine open items by what is
blocking the most, not by what is easiest to describe.

## Every load-bearing claim needs a witness

Provide `file:line`, a commit SHA, or a command **and its real exit code**.
Capture exit codes immediately (`rc=$?` on the very next line before any command
substitution) so shell wrappers never mask failures.

## Per decision

- **Situation** — what is true now, in 2–4 sentences, each load-bearing claim
  witnessed as above.
- **The question** — one sentence, answerable as posed.
- **Options** — 2–4, each materially different, each with its cost and what it
  forecloses.
- **Recommendation** — one option, and *why this one over the runner-up
  specifically*.
- **What would change it** — the concrete fact that would flip the
  recommendation, and whether it is cheaply checkable.
- **Blocked / reversible** — what stops until answered, and whether anything
  irreversible waits behind the gate (`halts_run` vs. boundary-scheduled).

## Then stop — enumeration ends here

Do not begin work on any open HITL decision until the owner answers.

---

## Closing a decision — the second half of this command

When the owner answers, **record it durably** in three writes, in this order:

**1. The ledger — the append-only trail, and the authority.**

```bash
python3 dev/agent-tools/ledgerwrite/ledgerwrite.py dev/steward/steward-ledger.jsonl \
  --kind decision --field decider=hitl \
  --summary '<the ruling, in the owner'\''s words, and what it forecloses>' \
  --ref plan:dev/plans/<version>/plan.md
```

**Single-quote the summary** to prevent shell substitution corruption (`TC-53`).

**2. The live state file — the single writer.** Move the entry from
`decisions.unruled` to `decisions.ruled` in the active
`dev/plans/release-state-<version>.json` (from `scripts/release-current.py`),
with `source` set to the new `seq-N`.

**3. Regenerate and verify.** Run both:

```bash
bash scripts/check-release-state-views.sh
bash scripts/check-board-currency.sh --tip HEAD
```

Never hand-edit inside generated marker blocks; update the JSON and regenerate
or sync prose tables cleanly.

**For a session question with no repo home yet**, mint a durable todo id first:

```bash
python3 dev/agent-tools/ledgerwrite/ledgerwrite.py dev/todos-and-considerations-ledger.jsonl \
  --kind todo --field decider=hitl --field id=TC-<n> --field status=open --summary '<...>'
```

### What closing must never do

- **Never close a decision by making it yourself.** `decider=hitl` means the
  human answered.
- **Record the owner's answer, not your reading of it.**
- **Cite `seq-N`, never restate across competing prose copies.**
- **Never schedule a confirming check** for a decision already closed.

### Report back after closing

One line per decision: what was decided, the `seq-N` it landed at, and what is
now unblocked.

$ARGUMENTS
