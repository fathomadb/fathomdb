#!/usr/bin/env bash
# TDD unit tests for dual-partition disk headroom and /tmp hygiene in scripts/preflight.sh (0.8.39 Slice 10 W10-5).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
PREFLIGHT="$REPO_ROOT/scripts/preflight.sh"

FAILED=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1" >&2; FAILED=$((FAILED + 1)); }

TMPROOT="$(mktemp -d)"
cleanup() {
  case "$TMPROOT" in
    "${TMPDIR:-/tmp}"/*|/tmp/*) rm -rf "$TMPROOT" ;;
    *) printf 'refusing to remove unexpected temp path: %s\n' "$TMPROOT" >&2 ;;
  esac
}
trap cleanup EXIT

NO_HOOKS="$TMPROOT/empty-hooks"
mkdir -p "$NO_HOOKS"

REPO="$TMPROOT/repo"
mkdir -p "$REPO"
git init -q -b main "$REPO"
git -C "$REPO" config user.email disk-test@example.invalid
git -C "$REPO" config user.name 'Disk Test'
git -C "$REPO" config commit.gpgsign false
git -C "$REPO" config core.hooksPath "$NO_HOOKS"
printf 'ok\n' >"$REPO/README.md"
git -C "$REPO" add -A
git -C "$REPO" commit -q -m 'fixture: initial commit'

FAKE_BIN="$TMPROOT/fake-bin"
mkdir -p "$FAKE_BIN"
cat >"$FAKE_BIN/df" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
# Simulate GNU `df -BG --output=avail <path>` and `df --output=target <path>`.
mode=""
target_arg=""
for arg in "$@"; do
  case "$arg" in
    --output=avail) mode="avail" ;;
    --output=target) mode="target" ;;
    -*) ;;
    *) target_arg="$arg" ;;
  esac
done

case "$target_arg" in
  /)
    mount="${FAKE_ROOT_MOUNT:-/}"
    avail="${FAKE_ROOT_AVAIL:-50}"
    ;;
  "${FAKE_TMP_DIR:-/tmp}"*)
    mount="${FAKE_TMP_MOUNT:-/}"
    avail="${FAKE_TMP_AVAIL:-${FAKE_ROOT_AVAIL:-50}}"
    ;;
  *)
    mount="${FAKE_WT_MOUNT:-/mnt/data/worktrees}"
    avail="${FAKE_WT_AVAIL:-100}"
    ;;
esac

if [ "$mode" = "target" ]; then
  printf 'Mounted on\n%s\n' "$mount"
else
  printf 'Avail\n%sG\n' "$avail"
fi
EOF
chmod +x "$FAKE_BIN/df"

TMP_CLEAN="$TMPROOT/tmp-clean"
mkdir -p "$TMP_CLEAN"

run_case() {
  local root_avail="$1" tmp_avail="$2" root_mount="$3" tmp_mount="$4" tmp_dir="$5"
  shift 5
  set +e
  OUT="$(
    cd "$REPO" &&
      PATH="$FAKE_BIN:$PATH" \
      FAKE_ROOT_AVAIL="$root_avail" \
      FAKE_TMP_AVAIL="$tmp_avail" \
      FAKE_ROOT_MOUNT="$root_mount" \
      FAKE_TMP_MOUNT="$tmp_mount" \
      FAKE_TMP_DIR="$tmp_dir" \
      PREFLIGHT_TMP_DIR="$tmp_dir" \
      bash "$PREFLIGHT" "$@" 2>&1
  )"
  RC=$?
  set -e
}

# Arm 1: --min-root-disk-gb rejects invalid non-numeric value with exit 2.
run_case 50 50 / / "$TMP_CLEAN" --min-root-disk-gb abc
if [ "$RC" -eq 2 ]; then
  pass "--min-root-disk-gb rejects non-numeric value with exit 2"
else
  fail "--min-root-disk-gb abc should exit 2, got rc=$RC out=$OUT"
fi

# Arm 2: Root disk between 15G and 24G (e.g. 20G) warns (<25G) and exits 0; same mount deduplicates /tmp.
run_case 20 20 / / "$TMP_CLEAN"
if [ "$RC" -eq 0 ] \
  && grep -qE '^WARN  .*20G free.*< 25G' <<<"$OUT"; then
  pass "root disk at 20G emits WARN (<25G) and exits 0"
else
  fail "root disk at 20G should warn and exit 0; rc=$RC out=$OUT"
fi
warn_count="$(grep -cE '^WARN  .*free.*< 25G' <<<"$OUT" || true)"
if [ "$warn_count" -eq 1 ]; then
  pass "mount deduplication suppresses duplicate warning when / and /tmp share mount /"
else
  fail "expected 1 deduplicated disk warning when / and /tmp share mount /, got $warn_count; out=$OUT"
fi

# Arm 3: Root disk <15G (e.g. 12G) HARD-fails with default --min-root-disk-gb 15.
run_case 12 12 / / "$TMP_CLEAN"
if [ "$RC" -eq 1 ] \
  && grep -qE '^HARD  .*12G free.*/.*>= 15G' <<<"$OUT"; then
  pass "root disk at 12G HARD-fails under default --min-root-disk-gb 15"
else
  fail "root disk at 12G must HARD-fail; rc=$RC out=$OUT"
fi

# Arm 4: --min-root-disk-gb 10 overrides hard-fail at 12G (still warns <25G).
run_case 12 12 / / "$TMP_CLEAN" --min-root-disk-gb 10
if [ "$RC" -eq 0 ] \
  && grep -qE '^WARN  .*12G free.*< 25G' <<<"$OUT"; then
  pass "--min-root-disk-gb 10 allows 12G free with WARN (<25G)"
else
  fail "--min-root-disk-gb 10 should exit 0 with WARN; rc=$RC out=$OUT"
fi

# Arm 5: Separate /tmp mount (<15G) HARD-fails even when / has 60G free.
run_case 60 11 / /tmp "$TMP_CLEAN"
if [ "$RC" -eq 1 ] \
  && grep -qE "^HARD  .*11G free.*${TMP_CLEAN}.*>= 15G" <<<"$OUT"; then
  pass "separate /tmp mount at 11G HARD-fails even when / has 60G free"
else
  fail "separate /tmp mount at 11G must HARD-fail; rc=$RC out=$OUT"
fi

# Arm 6: >100 stale fathomdb-* dirs older than 24h in /tmp triggers WARN; <=100 old + fresh dirs does not.
TMP_STALE="$TMPROOT/tmp-stale"
mkdir -p "$TMP_STALE"
for i in $(seq 1 101); do
  d="$TMP_STALE/fathomdb-stale-$i"
  mkdir -p "$d"
  touch -d '25 hours ago' "$d"
done
run_case 60 60 / /tmp "$TMP_STALE"
if [ "$RC" -eq 0 ] \
  && grep -qE '^WARN  .*101 stale .*fathomdb-\*.*> 100' <<<"$OUT"; then
  pass "101 stale fathomdb-* dirs (>24h) triggers advisory WARN"
else
  fail "101 stale fathomdb-* dirs (>24h) must trigger WARN and exit 0; rc=$RC out=$OUT"
fi

TMP_MIXED="$TMPROOT/tmp-mixed"
mkdir -p "$TMP_MIXED"
for i in $(seq 1 50); do
  d="$TMP_MIXED/fathomdb-old-$i"
  mkdir -p "$d"
  touch -d '25 hours ago' "$d"
done
for i in $(seq 1 60); do
  mkdir -p "$TMP_MIXED/fathomdb-fresh-$i"
done
run_case 60 60 / /tmp "$TMP_MIXED"
if [ "$RC" -eq 0 ] \
  && ! grep -qE '^WARN  .*stale .*fathomdb-\*' <<<"$OUT" \
  && grep -qE '^ok    .*/tmp hygiene: 50 stale fathomdb-\*' <<<"$OUT"; then
  pass "50 stale (>24h) + 60 fresh fathomdb-* dirs stays ok without false WARN"
else
  fail "50 stale + 60 fresh dirs must not trigger stale-dir WARN; rc=$RC out=$OUT"
fi

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nall preflight disk & /tmp hygiene tests passed\n'
