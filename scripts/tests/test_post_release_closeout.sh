#!/usr/bin/env bash
# scripts/tests/test_post_release_closeout.sh — TDD tests for post-release-closeout.sh.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
TARGET_SCRIPT="$REPO_ROOT/scripts/release/post-release-closeout.sh"

TMP_ROOT="$(mktemp -d)"
trap 'rm -rf "$TMP_ROOT"' EXIT

fail() {
  printf 'FAIL test_post_release_closeout: %s\n' "$1" >&2
  exit 1
}

[ -x "$TARGET_SCRIPT" ] || fail "missing executable script: $TARGET_SCRIPT"

REMOTE="$TMP_ROOT/remote.git"
PRIMARY="$TMP_ROOT/primary"
WT_MERGED="$TMP_ROOT/wt-merged"
WT_KEPT="$TMP_ROOT/wt-kept"
WT_LOCKED="$TMP_ROOT/wt-locked"
WT_DIRTY="$TMP_ROOT/wt-dirty"
WT_UNMERGED="$TMP_ROOT/wt-unmerged"
WT_GONE="$TMP_ROOT/wt-gone"

git init --bare -q "$REMOTE"
git clone -q "$REMOTE" "$PRIMARY"
git -C "$PRIMARY" config user.email "test@example.com"
git -C "$PRIMARY" config user.name "Test"
git -C "$PRIMARY" checkout -q -b main
printf 'v1\n' >"$PRIMARY/file.txt"
git -C "$PRIMARY" add file.txt
git -C "$PRIMARY" commit -q -m "initial"
git -C "$PRIMARY" push -q -u origin main

# Linked worktree that commits a release and pushes to origin/main, leaving primary behind by 1.
git -C "$PRIMARY" worktree add -q -b dev/release "$WT_MERGED" origin/main
printf 'v2\n' >"$WT_MERGED/file.txt"
git -C "$WT_MERGED" add file.txt
git -C "$WT_MERGED" commit -q -m "release v2"
git -C "$WT_MERGED" push -q origin HEAD:refs/heads/main

# Additional linked worktrees exercising --keep, locked, dirty, unmerged, and prunable.
git -C "$PRIMARY" worktree add -q -b dev/kept "$WT_KEPT" origin/main
git -C "$PRIMARY" worktree add -q -b dev/locked "$WT_LOCKED" origin/main
git -C "$PRIMARY" worktree lock "$WT_LOCKED"
git -C "$PRIMARY" worktree add -q -b dev/dirty "$WT_DIRTY" origin/main
printf 'wip\n' >"$WT_DIRTY/dirty.txt"
git -C "$PRIMARY" worktree add -q -b dev/unmerged "$WT_UNMERGED" origin/main
printf 'feature\n' >"$WT_UNMERGED/feat.txt"
git -C "$WT_UNMERGED" add feat.txt
git -C "$WT_UNMERGED" commit -q -m "unmerged wip"
git -C "$PRIMARY" worktree add -q -b dev/gone "$WT_GONE" origin/main
rm -rf "$WT_GONE"

PRIMARY_BEFORE="$(git -C "$PRIMARY" rev-parse main)"
ORIGIN_MAIN="$(git -C "$PRIMARY" rev-parse origin/main)"
[ "$PRIMARY_BEFORE" != "$ORIGIN_MAIN" ] || fail "fixture setup failed: primary should be behind origin/main"

# 1. Passing a linked worktree as --primary-repo must fail with exit 2.
set +e
bash "$TARGET_SCRIPT" --primary-repo "$WT_MERGED" --no-fetch >/dev/null 2>"$TMP_ROOT/linked.err"
linked_rc=$?
set -e
[ "$linked_rc" -eq 2 ] || fail "expected exit 2 when linked worktree passed to --primary-repo (got $linked_rc)"

# 2. Dry-run (default) must NOT mutate primary main or remove any worktree.
dry_json="$TMP_ROOT/dry.json"
bash "$TARGET_SCRIPT" --primary-repo "$PRIMARY" --no-fetch --prune-merged --keep "$WT_KEPT" --json >"$dry_json"

PRIMARY_AFTER_DRY="$(git -C "$PRIMARY" rev-parse main)"
[ "$PRIMARY_AFTER_DRY" = "$PRIMARY_BEFORE" ] || fail "dry-run mutated primary main"
[ -d "$WT_MERGED" ] || fail "dry-run removed merged worktree"

python3 - "$dry_json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
assert data["mode"] == "dry-run", data
assert data["primary_behind"] == 1, data
assert data["primary_fast_forwarded"] is False, data
assert len(data["merged_clean_worktrees"]) == 1, data
assert len(data["prunable_worktrees"]) == 1, data
reasons = {item["reason"] for item in data["preserved_worktrees"]}
assert {"explicitly_kept", "locked", "dirty", "unmerged"} == reasons, reasons
PY

# 3. --apply --prune-merged removes ONLY wt-merged (and prunes wt-gone), preserving kept/locked/dirty/unmerged.
apply_json="$TMP_ROOT/apply.json"
bash "$TARGET_SCRIPT" --primary-repo "$PRIMARY" --no-fetch --apply --prune-merged --keep "$WT_KEPT" --json >"$apply_json"

PRIMARY_AFTER_APPLY="$(git -C "$PRIMARY" rev-parse main)"
[ "$PRIMARY_AFTER_APPLY" = "$ORIGIN_MAIN" ] || fail "apply did not fast-forward primary main"
[ ! -d "$WT_MERGED" ] || fail "apply --prune-merged failed to remove clean merged worktree"
[ -d "$WT_KEPT" ] || fail "apply erroneously removed --keep worktree"
[ -d "$WT_LOCKED" ] || fail "apply erroneously removed locked worktree"
[ -d "$WT_DIRTY" ] || fail "apply erroneously removed dirty worktree"
[ -d "$WT_UNMERGED" ] || fail "apply erroneously removed unmerged worktree"

python3 - "$apply_json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
assert data["mode"] == "apply", data
assert data["primary_fast_forwarded"] is True, data
assert len(data["removed_worktrees"]) == 1, data
assert len(data["preserved_worktrees"]) == 4, data
PY

# 4. Non-main branch on primary checkout must fail cleanly when behind origin/main.
printf 'v3\n' >"$WT_UNMERGED/file.txt"
git -C "$WT_UNMERGED" add file.txt
git -C "$WT_UNMERGED" commit -q -m "v3"
git -C "$WT_UNMERGED" push -q origin HEAD:refs/heads/main
git -C "$PRIMARY" checkout -q -b temp-other-branch

set +e
bash "$TARGET_SCRIPT" --primary-repo "$PRIMARY" --apply --json >"$TMP_ROOT/branch.json" 2>"$TMP_ROOT/branch.err"
branch_rc=$?
set -e
[ "$branch_rc" -ne 0 ] || fail "expected refusal when primary checkout is not on main"
git -C "$PRIMARY" checkout -q main

# 5. Dirty tracked edits blocking ff must refuse cleanly without losing edits.
printf 'local edit\n' >"$PRIMARY/file.txt"
set +e
bash "$TARGET_SCRIPT" --primary-repo "$PRIMARY" --no-fetch --apply --json >"$TMP_ROOT/conflict.json" 2>"$TMP_ROOT/conflict.err"
conflict_rc=$?
set -e
[ "$conflict_rc" -ne 0 ] || fail "expected non-zero exit when primary has dirty tracked edits blocking ff"
grep -q 'local edit' "$PRIMARY/file.txt" || fail "local edit was lost during refused fast-forward"
git -C "$PRIMARY" checkout -- file.txt

# 6. Diverged local main (ahead > 0 and behind > 0) must fail cleanly without mutating.
printf 'diverged\n' >"$PRIMARY/local-only.txt"
git -C "$PRIMARY" add local-only.txt
git -C "$PRIMARY" commit -q -m "local diverged"
set +e
bash "$TARGET_SCRIPT" --primary-repo "$PRIMARY" --no-fetch --apply --json >"$TMP_ROOT/div.json" 2>"$TMP_ROOT/div.err"
div_rc=$?
set -e
[ "$div_rc" -ne 0 ] || fail "expected non-zero exit when primary main has diverged"

printf 'PASS test_post_release_closeout\n'
