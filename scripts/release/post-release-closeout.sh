#!/usr/bin/env bash
# scripts/release/post-release-closeout.sh — Post-release primary-checkout
# alignment and clean merged-worktree closeout helper.
#
# Dry-run by default. Pass --apply to fast-forward the primary checkout's local
# `main` to `origin/main` (refusing safely if tracked edits block ff) and
# optionally pass --prune-merged to remove ONLY unlocked, clean linked worktrees
# whose HEAD is already an ancestor of `origin/main`.
#
# Dirty, locked, errored, or unmerged worktrees are ALWAYS preserved and
# reported loudly.
#
# Usage:
#   bash scripts/release/post-release-closeout.sh [options]
#
# Options:
#   --primary-repo PATH   Primary checkout path (defaults to common repo root)
#   --apply               Apply safe mutations (default: dry-run)
#   --prune-merged        Include clean, merged linked worktrees for removal
#   --no-fetch            Skip `git fetch origin` (offline / fixture mode)
#   --keep PATH           Preserve a specific worktree path (repeatable)
#   --json                Emit machine-readable JSON summary
#   -h, --help            Show help
set -euo pipefail

PRIMARY_REPO=""
APPLY=0
PRUNE_MERGED=0
DO_FETCH=1
JSON_OUT=0
KEEP_PATHS=()

usage() {
  cat <<'EOF'
Usage: post-release-closeout.sh [--primary-repo PATH] [--apply] [--prune-merged] [--no-fetch] [--keep PATH]... [--json]
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --primary-repo)
      if [ "$#" -lt 2 ]; then
        printf 'FAIL post-release-closeout: --primary-repo requires a path\n' >&2
        exit 2
      fi
      PRIMARY_REPO="$2"
      shift 2
      ;;
    --apply)
      APPLY=1
      shift
      ;;
    --prune-merged)
      PRUNE_MERGED=1
      shift
      ;;
    --no-fetch)
      DO_FETCH=0
      shift
      ;;
    --keep)
      if [ "$#" -lt 2 ]; then
        printf 'FAIL post-release-closeout: --keep requires a path\n' >&2
        exit 2
      fi
      KEEP_PATHS+=("$2")
      shift 2
      ;;
    --json)
      JSON_OUT=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'FAIL post-release-closeout: unknown argument: %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

if [ -z "$PRIMARY_REPO" ]; then
  git_common_dir="$(git rev-parse --path-format=absolute --git-common-dir)"
  PRIMARY_REPO="$(cd "$git_common_dir/.." && pwd -P)"
else
  PRIMARY_REPO="$(cd "$PRIMARY_REPO" && pwd -P)"
  # Refuse linked worktrees passed as --primary-repo so ff-only never mutates the wrong tree.
  _git_dir="$(git -C "$PRIMARY_REPO" rev-parse --path-format=absolute --git-dir)"
  _common_dir="$(git -C "$PRIMARY_REPO" rev-parse --path-format=absolute --git-common-dir)"
  if [ "$_git_dir" != "$_common_dir" ]; then
    printf 'FAIL post-release-closeout: --primary-repo %s is a linked worktree, not the primary checkout\n' "$PRIMARY_REPO" >&2
    exit 2
  fi
fi

if [ "$DO_FETCH" -eq 1 ]; then
  git -C "$PRIMARY_REPO" fetch origin --prune >&2
fi

keep_joined=""
if [ "${#KEEP_PATHS[@]}" -gt 0 ]; then
  printf -v keep_joined '%s\n' "${KEEP_PATHS[@]}"
fi

exec python3 - "$PRIMARY_REPO" "$APPLY" "$PRUNE_MERGED" "$JSON_OUT" "$keep_joined" <<'PY'
from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys
from typing import Any

primary = Path(sys.argv[1]).resolve()
apply_mode = sys.argv[2] == "1"
prune_merged = sys.argv[3] == "1"
json_out = sys.argv[4] == "1"
keep_set = {str(Path(p).resolve()) for p in sys.argv[5].splitlines() if p.strip()}


def run_git(repo: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        text=True,
        check=check,
    )


def du_human(path: Path) -> str:
    if not path.exists():
        return "0B"
    proc = subprocess.run(["du", "-sh", str(path)], capture_output=True, text=True, check=False)
    if proc.returncode != 0 or not proc.stdout.strip():
        return "unknown"
    return proc.stdout.split()[0]


def parse_worktrees(repo: Path) -> list[dict[str, Any]]:
    proc = run_git(repo, "worktree", "list", "--porcelain")
    entries: list[dict[str, Any]] = []
    cur: dict[str, Any] = {}
    for line in proc.stdout.splitlines():
        if not line.strip():
            if cur:
                entries.append(cur)
                cur = {}
            continue
        key, _, value = line.partition(" ")
        if key == "worktree":
            cur["path"] = str(Path(value).resolve()) if Path(value).exists() else value
        elif key == "HEAD":
            cur["head"] = value
        elif key == "branch":
            cur["branch"] = value.removeprefix("refs/heads/")
        elif key == "prunable":
            cur["prunable"] = True
        elif key == "locked":
            cur["locked"] = True
        elif key == "detached":
            cur["detached"] = True
    if cur:
        entries.append(cur)
    return entries


origin_ref = run_git(primary, "rev-parse", "--verify", "origin/main^{commit}", check=False)
if origin_ref.returncode != 0:
    print("FAIL post-release-closeout: origin/main does not resolve", file=sys.stderr)
    sys.exit(1)
origin_sha = origin_ref.stdout.strip()

local_ref = run_git(primary, "rev-parse", "--verify", "main^{commit}", check=False)
if local_ref.returncode != 0:
    print("FAIL post-release-closeout: local main does not resolve", file=sys.stderr)
    sys.exit(1)
local_sha = local_ref.stdout.strip()

counts = run_git(primary, "rev-list", "--left-right", "--count", "main...origin/main").stdout.split()
primary_ahead = int(counts[0])
primary_behind = int(counts[1])
primary_branch = run_git(primary, "symbolic-ref", "--short", "HEAD", check=False).stdout.strip()

primary_fast_forwarded = False
errors: list[str] = []

if primary_behind > 0:
    if primary_ahead > 0:
        errors.append(
            f"primary main diverged from origin/main (ahead={primary_ahead}, behind={primary_behind}); manual reconcile required"
        )
    elif primary_branch != "main":
        errors.append(
            f"primary checkout is on {primary_branch!r} instead of 'main'; refusing automatic fast-forward"
        )
    elif apply_mode:
        ff = run_git(primary, "merge", "--ff-only", "origin/main", check=False)
        if ff.returncode != 0:
            errors.append(f"fast-forward failed cleanly: {ff.stderr.strip() or ff.stdout.strip()}")
        else:
            primary_fast_forwarded = True
            local_sha = run_git(primary, "rev-parse", "main").stdout.strip()

merged_clean: list[dict[str, Any]] = []
prunable_list: list[dict[str, Any]] = []
preserved: list[dict[str, Any]] = []
removed: list[dict[str, Any]] = []

for entry in parse_worktrees(primary):
    wt_path = Path(entry["path"])
    if str(wt_path) == str(primary):
        continue
    if entry.get("prunable") or not wt_path.exists():
        prunable_list.append({"path": str(wt_path), "branch": entry.get("branch", "(detached)")})
        continue

    size = du_human(wt_path)
    head_sha = entry.get("head", "")
    is_locked = bool(entry.get("locked"))
    status_proc = run_git(wt_path, "status", "--porcelain", check=False)
    status_failed = status_proc.returncode != 0
    is_dirty = status_failed or bool(status_proc.stdout.strip())
    is_merged = (
        bool(head_sha)
        and run_git(primary, "merge-base", "--is-ancestor", head_sha, origin_sha, check=False).returncode == 0
    )

    info: dict[str, Any] = {
        "path": str(wt_path),
        "branch": entry.get("branch", "(detached)"),
        "head": head_sha[:12],
        "size": size,
        "dirty": is_dirty,
        "locked": is_locked,
        "merged_into_origin_main": is_merged,
    }

    if str(wt_path) in keep_set:
        info["reason"] = "explicitly_kept"
        preserved.append(info)
    elif is_locked:
        info["reason"] = "locked"
        preserved.append(info)
    elif status_failed:
        errors.append(f"git status failed in {wt_path}: {status_proc.stderr.strip()}")
        info["reason"] = "status_error"
        preserved.append(info)
    elif is_merged and not is_dirty:
        if apply_mode and prune_merged:
            rm_proc = run_git(primary, "worktree", "remove", str(wt_path), check=False)
            if rm_proc.returncode == 0:
                merged_clean.append(info)
                removed.append(info)
            else:
                errors.append(f"failed to remove {wt_path}: {rm_proc.stderr.strip()}")
                info["reason"] = "remove_failed"
                preserved.append(info)
        else:
            merged_clean.append(info)
    else:
        reasons = []
        if is_dirty:
            reasons.append("dirty")
        if not is_merged:
            reasons.append("unmerged")
        info["reason"] = "+".join(reasons)
        preserved.append(info)

if apply_mode and prune_merged and prunable_list:
    prune_proc = run_git(primary, "worktree", "prune", check=False)
    if prune_proc.returncode != 0:
        errors.append(f"git worktree prune failed: {prune_proc.stderr.strip()}")

payload = {
    "status": "ok" if not errors else "fail",
    "mode": "apply" if apply_mode else "dry-run",
    "primary_repo": str(primary),
    "origin_main": origin_sha,
    "primary_main": local_sha,
    "primary_ahead": primary_ahead,
    "primary_behind": primary_behind,
    "primary_fast_forwarded": primary_fast_forwarded,
    "merged_clean_worktrees": merged_clean,
    "prunable_worktrees": prunable_list,
    "removed_worktrees": removed,
    "preserved_worktrees": preserved,
    "errors": errors,
}

if json_out:
    print(json.dumps(payload, indent=2))
else:
    print(f"post-release-closeout ({payload['mode']}): primary={primary}")
    print(
        f"  main={local_sha[:12]} origin/main={origin_sha[:12]} "
        f"(ahead={primary_ahead}, behind={primary_behind}, fast_forwarded={primary_fast_forwarded})"
    )
    print(
        f"  worktrees: merged_clean={len(merged_clean)} prunable={len(prunable_list)} "
        f"removed={len(removed)} preserved={len(preserved)}"
    )
    for item in merged_clean:
        action = "REMOVED" if item in removed else "ELIGIBLE"
        print(f"    [{action}] {item['path']} ({item['branch']}, {item['size']})")
    for item in preserved:
        print(f"    [KEEP:{item['reason']}] {item['path']} ({item['branch']}, {item['size']})")
    for err in errors:
        print(f"  ERROR: {err}", file=sys.stderr)

sys.exit(0 if not errors else 1)
PY
