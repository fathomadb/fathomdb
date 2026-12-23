#!/usr/bin/env bash
# preflight.sh — release/worktree gate, run before starting dependent work.
#
# Codifies the checks whose absence has cost real slices:
#   * agent-worktree-stale-base-trap — a worktree cut from a stale base (main had
#     advanced ~206 commits) silently lost two slices. The --worktree check below
#     fails loudly when a worktree does not descend from the active release-state
#     baseline.
#   * dependency-not-actually-CLOSED — starting a slice whose exact release-state
#     ladder dependency is open, missing, duplicated, or not Git-reachable.
#   * landing-in-the-primary-checkout — TC-RUBRIC-5 requires release orchestration
#     and all landing git-writes to run in a dedicated linked worktree. --landing
#     HARD-fails when invoked from the primary checkout.
#
# Witness-first (orchestration.md §1.5): every check derives from the repo on disk,
# never from belief. Emits a one-line JSON summary; exits non-zero on any HARD fail.
#
# Usage:
#   scripts/preflight.sh                              # general repo health (run anytime)
#   scripts/preflight.sh --worktree /tmp/fdb-slice-5-... # + stale-base guard on a freshly cut WT
#   scripts/preflight.sh --expect-closed 5 --plan dev/plans/plan-0.8.6.md
#   scripts/preflight.sh --landing                    # TC-RUBRIC-5: refuse to land in the primary checkout
#   scripts/preflight.sh --worktree <wt> --expect-closed 5 --plan <plan> --min-disk-gb 15 --min-root-disk-gb 15
#
# --landing composes with every other flag and is inert unless passed: without it
# the script behaves exactly as it did before the flag existed.
#
# Exit codes: 0 = all HARD checks pass (WARN/INFO may print); 1 = a HARD check failed.

set -euo pipefail

# Resolve this script's own directory BEFORE the toplevel cd below, so the
# board-currency check (§7) can find its sibling script regardless of which
# repo/worktree `cd` below lands us in (BASH_SOURCE is a file path, not
# affected by cwd, but resolving it AFTER a cd elsewhere would be needless
# fragility for no benefit).
SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# `git rev-parse` failing here used to degrade to `cd ""` — a bash no-op that
# leaves the script running in an arbitrary cwd. Bind and check it instead.
_repo_toplevel="$(git rev-parse --show-toplevel)" || exit 1
cd "$_repo_toplevel" || exit 1
CANON="$(pwd)"

WT=""
EXPECT_CLOSED=""
PLAN=""
MIN_DISK_GB=10
MIN_ROOT_DISK_GB=15
ROOT_WARN_DISK_GB=25
LANDING=0

while [ $# -gt 0 ]; do
  case "$1" in
    --landing)          LANDING=1; shift ;;
    --worktree)         WT="${2:?--worktree needs a path}"; shift 2 ;;
    --expect-closed)    EXPECT_CLOSED="${2:?--expect-closed needs a slice id}"; shift 2 ;;
    --plan)             PLAN="${2:?--plan needs a file}"; shift 2 ;;
    --min-disk-gb)      MIN_DISK_GB="${2:?--min-disk-gb needs a number}"; shift 2 ;;
    --min-root-disk-gb)
      if [ "$#" -lt 2 ]; then
        printf 'preflight: --min-root-disk-gb needs a positive integer\n' >&2
        exit 2
      fi
      MIN_ROOT_DISK_GB="$2"
      shift 2
      ;;
    *) printf 'preflight: unknown arg %q\n' "$1" >&2; exit 2 ;;
  esac
done

if ! [[ "$MIN_ROOT_DISK_GB" =~ ^[1-9][0-9]*$ ]]; then
  printf 'preflight: --min-root-disk-gb must be a positive integer without leading zeros (got %q)\n' "$MIN_ROOT_DISK_GB" >&2
  exit 2
fi

HARD_FAILS=()
WARNS=()

hard() { HARD_FAILS+=("$1"); printf 'HARD  %s\n' "$1" >&2; }
warn() { WARNS+=("$1");      printf 'WARN  %s\n' "$1" >&2; }
info() { printf 'INFO  %s\n' "$1" >&2; }
ok()   { printf 'ok    %s\n' "$1" >&2; }

# Resolve an existing directory to its absolute, symlink-resolved path. Uses
# cd+pwd -P rather than `readlink -f` so this works on macOS too. Prints nothing
# (and returns non-zero) if the path is not a reachable directory.
abs_dir() { ( cd "$1" 2>/dev/null && pwd -P ); }

MAIN_REF=""
MAIN_SHA=""
if git rev-parse --verify 'origin/main^{commit}' >/dev/null 2>&1; then
  MAIN_REF="origin/main"
  MAIN_SHA="$(git rev-parse 'origin/main^{commit}')"
  if git rev-parse --verify 'main^{commit}' >/dev/null 2>&1; then
    _behind_count="$(git rev-list --count 'main..origin/main' 2>/dev/null || printf '0')"
    if [ "${_behind_count:-0}" -gt 0 ]; then
      warn "local main is ${_behind_count} commit(s) behind origin/main — run bash scripts/release/post-release-closeout.sh --apply to align"
    fi
  fi
elif git rev-parse --verify 'main^{commit}' >/dev/null 2>&1; then
  MAIN_REF="main"
  MAIN_SHA="$(git rev-parse 'main^{commit}')"
  warn "origin/main is unavailable; using local main as the offline authority fallback"
else
  hard "neither origin/main nor local main resolves — main authority is unavailable"
fi

# --- 1. Canonical repo is not mid-operation -------------------------------------
GITDIR="$(git rev-parse --git-dir)"
if [ -d "$GITDIR/rebase-merge" ] || [ -d "$GITDIR/rebase-apply" ]; then
  hard "canonical repo is mid-rebase — finish or abort before continuing"
elif [ -f "$GITDIR/MERGE_HEAD" ]; then
  hard "canonical repo is mid-merge — finish or abort before spawning"
elif [ -f "$GITDIR/CHERRY_PICK_HEAD" ]; then
  hard "canonical repo is mid-cherry-pick — finish or abort before spawning"
else
  ok "canonical repo is not mid-merge/rebase/cherry-pick"
fi

# --- 2. Tracked source is clean (dev/ docs churn is expected, so only gate src/) -
DIRTY_SRC="$(git status --porcelain -- src/ scripts/ mkdocs.yml 2>/dev/null || true)"
if [ -n "$DIRTY_SRC" ]; then
  warn "tracked source dirty in the invoking checkout:"
  printf '%s\n' "$DIRTY_SRC" | sed 's/^/        /' >&2
else
  ok "tracked source (src/ scripts/ mkdocs.yml) is clean"
fi

# --- 3. Dual-partition disk headroom & /tmp hygiene -----------------------------
# Parse POSIX `df -Pk` (portable across Linux/macOS, floors KiB -> GiB so 14.9 GiB
# is 14, handles mount points with spaces, and tolerates blank-FS container rows).
df_pk_output() {
  df -Pk "$1" 2>/dev/null || return 1
}

df_avail_gb_from_pk() {
  awk 'NR==2 {
    for (i = 4; i <= NF; i++) {
      if ($i ~ /^[0-9]+%$/ && $(i-1) ~ /^[0-9]+$/ && $(i-2) ~ /^[0-9]+$/ && $(i-3) ~ /^[0-9]+$/) {
        printf "%d\n", int($(i-1) / 1048576)
        exit
      }
    }
  }' <<<"$1"
}

df_mount_target_from_pk() {
  awk 'NR==2 {
    if (sub(/^[[:space:]]*([^[:space:]]+[[:space:]]+)?[0-9]+[[:space:]]+[0-9]+[[:space:]]+[0-9]+[[:space:]]+[0-9]+%[[:space:]]+/, "")) {
      print
    }
  }' <<<"$1"
}

check_root_tmp_headroom() {
  local path="$1" free_gb="$2"
  if ! [[ "$free_gb" =~ ^[0-9]+$ ]]; then
    hard "unable to determine free disk headroom on $path (df -Pk returned non-numeric availability)"
  elif [ "$free_gb" -lt "$MIN_ROOT_DISK_GB" ]; then
    hard "only ${free_gb}G free on $path (need >= ${MIN_ROOT_DISK_GB}G; free root/tmp space before continuing)"
  elif [ "$free_gb" -lt "$ROOT_WARN_DISK_GB" ]; then
    warn "low disk headroom on $path: ${free_gb}G free (< ${ROOT_WARN_DISK_GB}G warn, >= ${MIN_ROOT_DISK_GB}G min)"
  else
    ok "disk headroom on $path: ${free_gb}G free (>= ${MIN_ROOT_DISK_GB}G)"
  fi
}

TMP_CHECK_DIR="${PREFLIGHT_TMP_DIR:-/tmp}"
ROOT_MOUNT=""
ROOT_DF_PK=""
if ROOT_DF_PK="$(df_pk_output "/")"; then
  ROOT_MOUNT="$(df_mount_target_from_pk "$ROOT_DF_PK")"
  ROOT_FREE_GB="$(df_avail_gb_from_pk "$ROOT_DF_PK")"
  if [ -z "$ROOT_MOUNT" ]; then
    hard "unable to determine mount point for / (df -Pk output unparseable)"
  else
    check_root_tmp_headroom "/" "$ROOT_FREE_GB"
  fi
else
  hard "unable to determine disk headroom on / (df -Pk failed)"
fi

TMP_MOUNT=""
TMP_DF_PK=""
if TMP_DF_PK="$(df_pk_output "$TMP_CHECK_DIR")"; then
  TMP_MOUNT="$(df_mount_target_from_pk "$TMP_DF_PK")"
  TMP_FREE_GB="$(df_avail_gb_from_pk "$TMP_DF_PK")"
  if [ -z "$TMP_MOUNT" ]; then
    hard "unable to determine mount point for $TMP_CHECK_DIR (df -Pk output unparseable)"
  elif [ "$TMP_MOUNT" != "$ROOT_MOUNT" ]; then
    check_root_tmp_headroom "$TMP_CHECK_DIR" "$TMP_FREE_GB"
  fi
else
  hard "unable to determine disk headroom on $TMP_CHECK_DIR (df -Pk failed)"
fi

WT_PARENT="${WT:+$(dirname "$WT")}"
WT_PARENT="${WT_PARENT:-$TMP_CHECK_DIR}"
WT_MOUNT=""
WT_DF_PK=""
if WT_DF_PK="$(df_pk_output "$WT_PARENT")"; then
  WT_MOUNT="$(df_mount_target_from_pk "$WT_DF_PK")"
  FREE_GB="$(df_avail_gb_from_pk "$WT_DF_PK")"
  if [ -z "$WT_MOUNT" ] || ! [[ "$FREE_GB" =~ ^[0-9]+$ ]]; then
    hard "unable to determine disk headroom on $WT_PARENT (df -Pk output unparseable)"
  elif [ "$FREE_GB" -lt "$MIN_DISK_GB" ]; then
    hard "only ${FREE_GB}G free on $WT_PARENT (need >= ${MIN_DISK_GB}G; prune stale worktrees)"
  elif [ "$WT_MOUNT" != "$ROOT_MOUNT" ] && [ "$WT_MOUNT" != "$TMP_MOUNT" ]; then
    ok "disk headroom on $WT_PARENT: ${FREE_GB}G free (>= ${MIN_DISK_GB}G)"
  fi
else
  hard "unable to determine disk headroom on $WT_PARENT (df -Pk failed)"
fi

if [ -d "$TMP_CHECK_DIR" ]; then
  STALE_TMP_DOTS="$(find "$TMP_CHECK_DIR" -maxdepth 1 -mindepth 1 -type d -name 'fathomdb-*' -mmin +1440 -exec printf '%.0s.\n' {} + 2>/dev/null || true)"
  if [ -n "$STALE_TMP_DOTS" ]; then
    STALE_TMP_COUNT="$(printf '%s\n' "$STALE_TMP_DOTS" | wc -l | tr -dc '0-9')"
  else
    STALE_TMP_COUNT=0
  fi
  if [ "$STALE_TMP_COUNT" -gt 100 ]; then
    warn "${STALE_TMP_COUNT} stale ${TMP_CHECK_DIR}/fathomdb-* directories older than 24h (> 100) — prune old temp dirs"
  else
    ok "${TMP_CHECK_DIR} hygiene: ${STALE_TMP_COUNT} stale fathomdb-* dir(s) >24h (<= 100)"
  fi
fi

# Resolve state only for checks that need release/dependency facts. Plain health
# and landing-only invocations stay independent of the active release.
RELEASE_STATE_STATUS="unused"
SELECTED_RELEASE=""
SELECTED_STATE_FILE=""
RELEASE_BASELINE_REF=""
RELEASE_BASELINE_SHA=""
DEPENDENCY_SHA=""
if [ -n "$WT" ] || [ -n "$EXPECT_CLOSED" ]; then
  STATE_TARGET_HEAD="$(git rev-parse HEAD)"
  if [ -n "$WT" ] && [ -d "$WT" ] \
    && [ "$(git -C "$WT" rev-parse --show-toplevel 2>/dev/null || true)" = "$WT" ]; then
    STATE_TARGET_HEAD="$(git -C "$WT" rev-parse HEAD)"
  fi
  if ! CURRENT_RELEASE_FACTS="$("$SELF_DIR/release-current.py" 2>&1)"; then
    RELEASE_STATE_STATUS="invalid"
    hard "release-state discovery failed: $CURRENT_RELEASE_FACTS"
  elif [ -z "$CURRENT_RELEASE_FACTS" ]; then
    if PUBLISHED_RELEASE="$(python3 "$SELF_DIR/preflight-release-state.py" --repo-root "$CANON" --check-published 2>&1)"; then
      RELEASE_STATE_STATUS="no-active"
      hard "published ladder $PUBLISHED_RELEASE verified; no live release to commission"
    else
      RELEASE_STATE_STATUS="invalid"
      hard "$PUBLISHED_RELEASE"
    fi
  else
    IFS=$'\t' read -r CURRENT_RELEASE CURRENT_BOARD CURRENT_STATE <<<"$CURRENT_RELEASE_FACTS"
    STATE_ARGS=(
      --repo-root "$CANON"
      --release "$CURRENT_RELEASE"
      --board "$CURRENT_BOARD"
      --state "$CURRENT_STATE"
      --target-head "$STATE_TARGET_HEAD"
      --format tsv
    )
    if [ -n "$PLAN" ]; then
      STATE_ARGS+=(--plan "$PLAN")
    fi
    if [ -n "$EXPECT_CLOSED" ]; then
      STATE_ARGS+=(--expect-closed "$EXPECT_CLOSED")
    fi
    if VERIFIED_RELEASE_FACTS="$(
      python3 "$SELF_DIR/preflight-release-state.py" "${STATE_ARGS[@]}" 2>&1
    )"; then
      IFS=$'\t' read -r SELECTED_RELEASE SELECTED_STATE_FILE RELEASE_BASELINE_REF \
        RELEASE_BASELINE_SHA DEPENDENCY_SHA <<<"$VERIFIED_RELEASE_FACTS"
      RELEASE_STATE_STATUS="valid"
      ok "release-state: $SELECTED_RELEASE uses $RELEASE_BASELINE_REF ($RELEASE_BASELINE_SHA)"
    else
      RELEASE_STATE_STATUS="invalid"
      hard "$VERIFIED_RELEASE_FACTS"
    fi
  fi
fi

# --- 4. Worktree stale-base guard (the load-bearing check) -----------------------
if [ -n "$WT" ]; then
  WT_TOPLEVEL=""
  if [ -d "$WT" ]; then
    WT_TOPLEVEL="$(git -C "$WT" rev-parse --show-toplevel 2>/dev/null || true)"
  fi
  if [ ! -d "$WT" ]; then
    hard "worktree path does not exist: $WT"
  elif [ "$WT_TOPLEVEL" != "$WT" ]; then
    hard "not a git worktree rooted at: $WT"
  else
    WT_HEAD="$(git -C "$WT" rev-parse HEAD)"
    if [ "$RELEASE_STATE_STATUS" = "valid" ]; then
      if [ "$WT_HEAD" = "$RELEASE_BASELINE_SHA" ]; then
        ok "worktree HEAD == release baseline $RELEASE_BASELINE_REF ($RELEASE_BASELINE_SHA) — freshly cut, no stale base"
      else
        warn "worktree has advanced past release baseline $RELEASE_BASELINE_REF — OK if it carries this slice's commits"
      fi
    else
      info "release state is invalid; stale-base acceptance is refused"
    fi
    # maturin/pip -e from a worktree rebinds the shared .venv to the worktree tree.
    info "reminder: do NOT 'maturin develop' / 'pip install -e' from a worktree — build on the MAIN tree only."
  fi
fi

# --- 5. Dependency-closed gate --------------------------------------------------
# The helper already verified the exact integer ladder ID, accepted state, commit
# resolution, and ancestry to both the release baseline and target HEAD. Plan
# prose is deliberately not an authority for closure.
if [ -n "$EXPECT_CLOSED" ]; then
  if [ "$RELEASE_STATE_STATUS" = "valid" ] && [ -n "$DEPENDENCY_SHA" ]; then
    ok "dependency Slice $EXPECT_CLOSED is closed at $DEPENDENCY_SHA in $SELECTED_STATE_FILE"
  else
    hard "dependency Slice $EXPECT_CLOSED is not verifiably closed in release state"
  fi
fi

# --- 6. Landing-mode guard (TC-RUBRIC-5) -----------------------------------------
# TC-RUBRIC-5 (HITL-ADOPTED 2026-07-11): release orchestration and ALL landing
# git-writes run in a dedicated linked worktree, never in the primary checkout.
#
# primary checkout <=> --git-dir and --git-common-dir name the SAME directory
# (a linked worktree's git-dir is <common>/worktrees/<name>).
#
# Both paths are canonicalized before comparing. git returns these relative or
# absolute depending on cwd and version: from a subdirectory, git 2.43 returns an
# ABSOLUTE --git-dir but a RELATIVE '../.git' --git-common-dir. Today the `cd` to
# the toplevel above normalizes that away (both read '.git' there), so a raw
# string compare would happen to work — but only by accident of that cd. Measured:
# with the toplevel cd removed, a raw compare run from a subdirectory of the
# primary checkout FAILS OPEN (exit 0, "cleared for landing"), while the
# canonicalized compare below still correctly HARD-fails. Canonicalizing makes
# this check self-sufficient rather than dependent on cwd, git version, and the
# ordering of an unrelated line.
if [ "$LANDING" -eq 1 ]; then
  GITDIR_ABS="$(abs_dir "$(git rev-parse --git-dir)" || true)"
  COMMONDIR_ABS="$(abs_dir "$(git rev-parse --git-common-dir)" || true)"
  if [ -z "$GITDIR_ABS" ] || [ -z "$COMMONDIR_ABS" ]; then
    hard "--landing: cannot resolve git-dir/git-common-dir — refusing to certify this tree for landing"
  elif [ "$GITDIR_ABS" = "$COMMONDIR_ABS" ]; then
    hard "TC-RUBRIC-5: --landing invoked in the PRIMARY checkout ($CANON) — landing git-writes are forbidden here."
    hard "  -> re-run from a dedicated linked worktree: git worktree add <path> <branch>, then run this from <path>."
  else
    ok "TC-RUBRIC-5: running in a linked worktree ($CANON) — cleared for landing git-writes"
  fi
fi

# --- 7. Board-currency gate (status-board-currency-enforcement design, item 2) --
# Refuse a land that would leave dev/plans/runs/STATUS-0.8.z.md stale. The
# incident: a slice's merge commit reached origin/main and the board kept saying
# "not landed" for four days — nobody's explicit job to update it at land time
# (an ownership seam between the orchestrator, who owns in-flight rows, and the
# Steward, who lands). See dev/design/status-board-currency-enforcement.md and
# orchestration.md §12.5 for the seam-ownership contract this gate enforces
# mechanically.
#
# The predicate lives in scripts/check-board-currency.sh (see that file's header
# for the full statement) so preflight and the CI drift job (item 3) share ONE
# implementation and cannot diverge. --landing-only: mid-build the board
# legitimately reads "in flight", so this must never run outside a land (that is
# precommit's false-positive trap the design doc rejects).
if [ "$LANDING" -eq 1 ]; then
  BOARD_CHECK_OUT="$(bash "$SELF_DIR/check-board-currency.sh" --tip HEAD 2>&1)" || BOARD_CHECK_RC=$?
  BOARD_CHECK_RC="${BOARD_CHECK_RC:-0}"
  if [ "$BOARD_CHECK_RC" -ne 0 ]; then
    BOARD_SAW_STALE=0
    while IFS= read -r line; do
      case "$line" in
        STALE*) hard "board-currency: $line"; BOARD_SAW_STALE=1 ;;
        *)      info "board-currency: $line" ;;
      esac
    done <<<"$BOARD_CHECK_OUT"
    # Anti-fail-open, as in §8/§9/§10/§11 — and §7 was the ONE landing sub-gate
    # missing it, because it predates the idiom. A non-zero rc carrying no STALE
    # line means the checker itself could not run, or died somewhere it did not
    # anticipate; every such line fell through to `info` above and the tree was
    # then CERTIFIED FOR LANDING. Measured (fix-2 finding B, arms 22b/22c in
    # scripts/tests/test_check_board_currency.sh): a release-state file whose
    # `landed` was a number instead of an array made the cross-read exit 1 with
    # a bare Python traceback, and `--landing` exited 0 on that tree. So did a
    # board carrying a byte that is not valid UTF-8. A gate that could not see
    # its subject is exactly the case where landing on its silence is worst.
    #
    # THIS IS THE LOCUS, deliberately, rather than a catch-and-re-emit inside
    # check-board-currency.sh's embedded Python. A Python-level catch can only
    # cover what is raised INSIDE that Python; the checker also fails at the
    # BASH level — an unresolvable `--tip` or an unknown arg exits 2, and it runs
    # under `set -euo pipefail` after sourcing lib/board-closed.sh, so a missing
    # lib or a failing `git log` aborts it — all with no STALE line at all. That
    # closes the instance, not the class. This guard is additive and can only
    # fire on a run that is ALREADY non-zero, so it cannot turn a green land red.
    if [ "$BOARD_SAW_STALE" -eq 0 ]; then
      hard "board-currency: check-board-currency.sh exited $BOARD_CHECK_RC without reporting a specific STALE defect — refusing to certify this tree for landing"
    fi
  else
    ok "board-currency: live STATUS-0.8.z.md board(s) match git ancestry for this tip"
  fi
fi

# --- 8. Ledger-integrity gate (DOC-HYGIENE-2 T1b) --------------------------------
# Refuse a land that would ship a `*.jsonl.seq` sidecar disagreeing with its
# ledger. The incident: 19 consecutive commits (f22e4947 -> 3264114a, four days)
# shipped dev/steward/steward-ledger.jsonl.seq frozen at 80 while max(seq) in
# the ledger had reached 98. The sidecar is TRACKED and is the only thing an
# appender reads to pick the next seq, so every clone taken in that window would
# have minted colliding seq numbers.
#
# The predicate lives in scripts/check-ledgers.sh (see that file's header for
# the full statement — exactly two checks: sidecar == max(seq), and seq
# contiguous) so preflight and the always-on CI job share ONE implementation and
# cannot diverge, exactly as §7 does for board-currency.
#
# --landing-only, mirroring §7's structure. The ledger invariant is in fact true
# at all times (unlike a board, which legitimately reads "in flight" mid-build),
# so an unconditional run would also be sound; it is kept behind --landing so
# preflight's non-landing path stays exactly as lean as it was, and the CI job —
# which is deliberately NOT docs_only-gated — is what covers every non-landing
# push.
if [ "$LANDING" -eq 1 ]; then
  LEDGER_CHECK_OUT="$(bash "$SELF_DIR/check-ledgers.sh" 2>&1)" || LEDGER_CHECK_RC=$?
  LEDGER_CHECK_RC="${LEDGER_CHECK_RC:-0}"
  if [ "$LEDGER_CHECK_RC" -ne 0 ]; then
    LEDGER_SAW_BROKEN=0
    while IFS= read -r line; do
      case "$line" in
        BROKEN*) hard "ledger-integrity: $line"; LEDGER_SAW_BROKEN=1 ;;
        *)       info "ledger-integrity: $line" ;;
      esac
    done <<<"$LEDGER_CHECK_OUT"
    # Anti-fail-open: a non-zero rc with no BROKEN line means the checker itself
    # could not run (exit 2 = usage/env, e.g. python3 absent) — that must still
    # block the land, never degrade into INFO lines and a green summary.
    if [ "$LEDGER_SAW_BROKEN" -eq 0 ]; then
      hard "ledger-integrity: check-ledgers.sh exited $LEDGER_CHECK_RC without reporting a specific defect — refusing to certify this tree for landing"
    fi
  else
    ok "ledger-integrity: every *.jsonl.seq sidecar agrees with its ledger and every seq run is contiguous"
  fi
fi

# --- 9. Governed-surface pin gate (DOC-HYGIENE-2 T1e) ----------------------------
# Refuse a land that would ship a governed surface the HITL has not signed. The
# HITL PRE-SIGNED the accumulated delta of 0.8.20 Slices 5d+10b+15b+15d (AC-079)
# pinned to the exact content of src/conformance/governed-surface-allowlist.json
# at the provenance commit recorded in its pin — 30 allowlist members,
# recovery_denylist unchanged at the five REQ-054 names. This gate makes that
# pin mechanical.
#
# The predicate lives in scripts/check-governed-surface-pin.sh (see that file's
# header) so preflight and the always-on CI job share ONE implementation and
# cannot diverge, exactly as §7 and §8 do. --landing-only, mirroring their
# structure: the CI job — deliberately NOT docs_only-gated — covers every
# non-landing push.
#
# Tripping this is CORRECT BEHAVIOUR, not a bug: Slices 20/25/30 are expected to
# trip it, and that is exactly what routes a changed surface back to the HITL
# instead of letting it land under a pre-sign that never covered it.
if [ "$LANDING" -eq 1 ]; then
  SURFACE_CHECK_OUT="$(bash "$SELF_DIR/check-governed-surface-pin.sh" 2>&1)" || SURFACE_CHECK_RC=$?
  SURFACE_CHECK_RC="${SURFACE_CHECK_RC:-0}"
  if [ "$SURFACE_CHECK_RC" -ne 0 ]; then
    SURFACE_SAW_FAIL=0
    while IFS= read -r line; do
      case "$line" in
        FAIL*) hard "governed-surface-pin: $line"; SURFACE_SAW_FAIL=1 ;;
        *)     info "governed-surface-pin: $line" ;;
      esac
    done <<<"$SURFACE_CHECK_OUT"
    # Anti-fail-open, as in §8: a non-zero rc with no FAIL line means the checker
    # itself could not run (exit 2 = usage/env, e.g. python3 absent or an
    # unreadable pin) — that must still block the land.
    if [ "$SURFACE_SAW_FAIL" -eq 0 ]; then
      hard "governed-surface-pin: check-governed-surface-pin.sh exited $SURFACE_CHECK_RC without reporting a specific defect — refusing to certify this tree for landing"
    fi
  else
    ok "governed-surface-pin: the governed surface matches the AC-079 pre-signed pin"
  fi
fi

# --- 10. C-1 contract-conformance gate (R-20-H7, RUBRIC-H7 can-i-deploy) --------
# Refuse a land whose code no longer satisfies the ratified cross-repo design
# contract dev/design/record-lifecycle-protocol/OPP-12-C1-converged-contract.md.
# R-20-H7 is a PUBLISH PRECONDITION: "Gate exists and is GREEN. An
# absent-or-failing gate HOLDS the breaking pair" (plan-0.8.20.md §3,
# HITL-directed 2026-07-10).
#
# The predicate lives in scripts/check-c1-conformance.sh (see that file's header
# for the full statement — and, just as importantly, for what it deliberately
# does NOT claim to check) so preflight and the always-on CI job share ONE
# implementation and cannot diverge, exactly as §7/§8/§9 do. --landing-only,
# mirroring their structure: the CI job — deliberately NOT docs_only-gated —
# covers every non-landing push.
#
# Tripping this is CORRECT BEHAVIOUR, not a bug. It means either as-built code
# drifted from a RATIFIED cross-repo contract, or that contract moved without
# its clause registry being re-derived — and both must route to the Steward
# rather than land.
if [ "$LANDING" -eq 1 ]; then
  C1_CHECK_OUT="$(bash "$SELF_DIR/check-c1-conformance.sh" 2>&1)" || C1_CHECK_RC=$?
  C1_CHECK_RC="${C1_CHECK_RC:-0}"
  if [ "$C1_CHECK_RC" -ne 0 ]; then
    C1_SAW_FAIL=0
    while IFS= read -r line; do
      case "$line" in
        FAIL*) hard "c1-contract-conformance: $line"; C1_SAW_FAIL=1 ;;
        *)     info "c1-contract-conformance: $line" ;;
      esac
    done <<<"$C1_CHECK_OUT"
    # Anti-fail-open, as in §8/§9: a non-zero rc with no FAIL line means the
    # checker itself could not run (exit 2 = python3 absent, a missing contract,
    # a malformed pin, an unreadable source file, or an evaporated check set).
    # That must still block the land — a gate that could not see its subject is
    # exactly the case where landing on its silence is worst.
    if [ "$C1_SAW_FAIL" -eq 0 ]; then
      hard "c1-contract-conformance: check-c1-conformance.sh exited $C1_CHECK_RC without reporting a specific defect — refusing to certify this tree for landing"
    fi
  else
    ok "c1-contract-conformance: as-built code still satisfies the pinned OPP-12 C-1 contract (R-20-H7)"
  fi
fi

# --- 11. TC-86 transcript-hygiene gate -------------------------------------------
# Refuse to land a tree in which any TRACKED file carries a home-anchored path
# into a user's Claude Code state directory — i.e. raw agent SESSION TRANSCRIPT
# content. github.com/coreyt/fathomdb is PUBLIC, so landing such a line publishes
# another project's conversation.
#
# This is not hypothetical. On 2026-07-28 a codex §9 review transcript arrived
# carrying 216 lines of raw session JSONL from three OTHER projects: codex runs
# under --dangerously-bypass-approvals-and-sandbox (which is what lets it read
# outside the repo), it `rg`'d across ~/.claude, and TC-RUBRIC-7 then required
# its stdout be persisted under a tracked path. Caught and redacted before
# landing; `git grep` proved reachability in history is ZERO. TC-86, steward
# `seq-129`, todos `TC-86`, master `F-36`.
#
# The predicate lives in scripts/check-transcript-hygiene.sh — see that file's
# header for the pattern's discriminators and, just as importantly, for what it
# deliberately does NOT claim to check (it is not a secrets scanner). preflight
# and the always-on CI job share ONE implementation and cannot diverge, exactly
# as §7–§10 do. --landing-only, mirroring their structure: the CI job —
# deliberately NOT docs_only-gated — covers every non-landing push, and is the
# load-bearing home because a pre-commit hook is bypassable with --no-verify.
#
# Tripping this is CORRECT BEHAVIOUR. The fix is `scripts/check-transcript-hygiene.sh
# --redact`, which rewrites the offending lines IN PLACE behind a banner and
# never deletes the transcript (TC-RUBRIC-7 closes a review on a persisted
# artifact). Do NOT weaken the pattern to clear a land — route that to the
# Steward.
if [ "$LANDING" -eq 1 ]; then
  TH_CHECK_OUT="$(bash "$SELF_DIR/check-transcript-hygiene.sh" 2>&1)" || TH_CHECK_RC=$?
  TH_CHECK_RC="${TH_CHECK_RC:-0}"
  if [ "$TH_CHECK_RC" -ne 0 ]; then
    TH_SAW_FAIL=0
    while IFS= read -r line; do
      case "$line" in
        FAIL*) hard "transcript-hygiene: $line"; TH_SAW_FAIL=1 ;;
        *)     info "transcript-hygiene: $line" ;;
      esac
    done <<<"$TH_CHECK_OUT"
    # Anti-fail-open, as in §8/§9/§10: a non-zero rc with no FAIL line means the
    # checker itself could not run (exit 2 = missing shared pattern, unreadable
    # path, not a git repo, or an evaporated tracked-file set). That must still
    # block the land — a gate that could not see its subject is exactly the case
    # where landing on its silence is worst.
    if [ "$TH_SAW_FAIL" -eq 0 ]; then
      hard "transcript-hygiene: check-transcript-hygiene.sh exited $TH_CHECK_RC without reporting a specific defect — refusing to certify this tree for landing"
    fi
  else
    # SAY ONLY WHAT WAS VERIFIED. Under the `seq-130` threat model this gate
    # hard-checks FOREIGN project state only; paths into THIS repo's own Claude
    # Code project directory are advisory and exit 0. So an unqualified "no
    # tracked file carries an agent-state path" would be a FALSE claim on a tree
    # that in fact carries sixteen of them. Run the gate directly to see the
    # WARN lines and its printed self-exemption.
    ok "transcript-hygiene: no tracked file carries a FOREIGN Claude Code agent-state path (TC-86; own-project paths are advisory — run scripts/check-transcript-hygiene.sh to see them)"
  fi
fi

# --- Summary (JSON, last line) ---------------------------------------------------
json_arr() { local out="" x; for x in "$@"; do out="${out:+$out,}\"$(printf '%s' "$x" | sed 's/\\/\\\\/g; s/"/\\"/g')\""; done; printf '[%s]' "$out"; }

STATUS=$([ ${#HARD_FAILS[@]} -eq 0 ] && echo pass || echo fail)
HARD_FAILS_JSON="$(json_arr "${HARD_FAILS[@]+"${HARD_FAILS[@]}"}")"
WARNINGS_JSON="$(json_arr "${WARNS[@]+"${WARNS[@]}"}")"
printf '{"preflight":"%s","main_ref":"%s","main_sha":"%s","worktree":"%s","release":"%s","state":"%s","state_status":"%s","baseline_ref":"%s","dependency_sha":"%s","hard_fails":%s,"warnings":%s}\n' \
  "$STATUS" "$MAIN_REF" "$MAIN_SHA" "${WT:-}" "$SELECTED_RELEASE" "$SELECTED_STATE_FILE" \
  "$RELEASE_STATE_STATUS" "$RELEASE_BASELINE_REF" "$DEPENDENCY_SHA" \
  "$HARD_FAILS_JSON" "$WARNINGS_JSON"

[ "$STATUS" = pass ]
