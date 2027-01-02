#!/usr/bin/env bash
# The tracked pre-push hook runs an optional per-clone check, pre-push.private in
# the common git directory. Both readers must receive git's ref lines, and a
# failing private check must stop the push.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

# Under a real hook git exports these, which would redirect the fixture to this repo.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_PREFIX

PASS=0
FAIL=0
check() {
  local description="$1"
  shift
  if "$@"; then
    printf 'PASS  %s\n' "$description"
    PASS=$((PASS + 1))
  else
    printf 'FAIL  %s\n' "$description" >&2
    FAIL=$((FAIL + 1))
  fi
}

WORK="$(mktemp -d)"
cleanup() {
  case "$WORK" in
    "${TMPDIR:-/tmp}"/*|/tmp/*) rm -rf "$WORK" ;;
    *) printf 'refusing to remove unexpected temp path: %s\n' "$WORK" >&2 ;;
  esac
}
trap cleanup EXIT

FIXTURE="$WORK/repo"
LINKED="$WORK/linked"
mkdir -p "$FIXTURE/scripts/hooks" "$WORK/bin"
cp "$REPO_ROOT/scripts/hooks/pre-push" "$FIXTURE/scripts/hooks/pre-push"
# shellcheck disable=SC2016 # expanded when the stub runs
printf '#!/usr/bin/env bash\necho "$*" >>"$FIXTURE_LOG/tracked"\ncat >/dev/null\n' \
  >"$FIXTURE/scripts/warn-ci-skip-message.sh"
printf '#!/usr/bin/env bash\nexit 0\n' >"$WORK/bin/cargo"
cp "$WORK/bin/cargo" "$WORK/bin/actionlint"
chmod +x "$FIXTURE"/scripts/hooks/pre-push "$FIXTURE"/scripts/*.sh "$WORK"/bin/*

export FIXTURE_LOG="$WORK"
export PATH="$WORK/bin:$PATH"
export FATHOMDB_PREPUSH_FULL=0
git init -q -b main "$FIXTURE"
git -C "$FIXTURE" config user.name fixture
git -C "$FIXTURE" config user.email fixture@example.invalid
git -C "$FIXTURE" config core.hooksPath scripts/hooks
git -C "$FIXTURE" add -A
git -C "$FIXTURE" -c commit.gpgsign=false commit -q --no-verify -m fixture
git -C "$FIXTURE" worktree add -q "$LINKED" -b linked
git init -q --bare "$WORK/remote.git"
PRIVATE="$FIXTURE/.git/hooks/pre-push.private"
mkdir -p "$(dirname "$PRIVATE")"

push() { # checkout refspec...
  local checkout="$1"
  shift
  : >"$WORK/tracked"
  : >"$WORK/private"
  git -C "$checkout" push -q "$WORK/remote.git" "$@" >"$WORK/out" 2>&1
}
rejected() { ! push "$@"; }
on_remote() { git -C "$WORK/remote.git" rev-parse -q --verify "refs/heads/$1" >/dev/null; }
absent() { ! on_remote "$1"; }
private_hook() { # exit status
  # shellcheck disable=SC2016 # expanded when the stub runs
  printf '#!/usr/bin/env bash\necho "args $*" >>"$FIXTURE_LOG/private"\ncat >>"$FIXTURE_LOG/private"\nexit %s\n' \
    "$1" >"$PRIVATE"
  chmod +x "$PRIVATE"
}

check "push succeeds without a private check" push "$FIXTURE" main:plain
check "tracked scan still sees the ref" grep -q 'refs/heads/plain' "$WORK/tracked"

private_hook 0
check "push succeeds when the private check passes" push "$FIXTURE" main:one main:two
check "private check receives the remote" grep -qF "args $WORK/remote.git" "$WORK/private"
check "private check receives the first ref" grep -q 'refs/heads/one' "$WORK/private"
check "private check receives the last ref" grep -q 'refs/heads/two' "$WORK/private"
check "tracked scan receives the first ref" grep -q 'refs/heads/one' "$WORK/tracked"
check "tracked scan receives the last ref" grep -q 'refs/heads/two' "$WORK/tracked"

private_hook 1
check "failing private check stops the push" rejected "$FIXTURE" main:blocked
check "stopped push leaves the remote unchanged" absent blocked
check "failing private check also covers linked worktrees" rejected "$LINKED" linked:blocked
check "linked worktree push leaves the remote unchanged" absent blocked
check "push with nothing to send is not stopped" push "$FIXTURE" main:plain

chmod -x "$PRIVATE"
check "non-executable private check stops the push" rejected "$FIXTURE" main:unusable
check "  and says why" grep -q 'cannot run' "$WORK/out"
mv "$PRIVATE" "$PRIVATE.away"
ln -s "$WORK/missing" "$PRIVATE"
check "dangling private check stops the push" rejected "$FIXTURE" main:unusable
check "unusable private check leaves the remote unchanged" absent unusable

printf '\n%d passed, %d failed\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
