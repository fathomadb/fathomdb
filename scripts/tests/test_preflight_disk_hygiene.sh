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
# Simulate POSIX `df -Pk <path>`. Reject GNU-only flags so regressions fail immediately.
target_arg=""
saw_pk=0
for arg in "$@"; do
  case "$arg" in
    -Pk) saw_pk=1 ;;
    -P|-k) saw_pk=1 ;;
    --output=*|-BG)
      printf 'fake-df: GNU-only flag forbidden: %s\n' "$arg" >&2
      exit 99
      ;;
    -*)
      printf 'fake-df: unexpected flag: %s\n' "$arg" >&2
      exit 98
      ;;
    *) target_arg="$arg" ;;
  esac
done
if [ "$saw_pk" -ne 1 ]; then
  printf 'fake-df: expected POSIX -Pk flag\n' >&2
  exit 97
fi

if [ "${FAKE_DF_FAIL:-0}" = "1" ]; then
  exit 1
fi
if [ "${FAKE_DF_EMPTY:-0}" = "1" ]; then
  exit 0
fi

tmp_dir="${FAKE_TMP_DIR:-/tmp}"
wt_dir="${FAKE_WT_DIR:-/mnt/data/worktrees}"

if [ "$target_arg" = "/" ]; then
  mount="${FAKE_ROOT_MOUNT:-/}"
  avail_kib="${FAKE_ROOT_AVAIL_KIB:-$(( ${FAKE_ROOT_AVAIL:-50} * 1048576 ))}"
elif [ "$target_arg" = "$tmp_dir" ]; then
  mount="${FAKE_TMP_MOUNT:-/}"
  avail_kib="${FAKE_TMP_AVAIL_KIB:-$(( ${FAKE_TMP_AVAIL:-${FAKE_ROOT_AVAIL:-50}} * 1048576 ))}"
elif [ "$target_arg" = "$wt_dir" ]; then
  mount="${FAKE_WT_MOUNT:-/mnt/data/worktrees}"
  avail_kib="${FAKE_WT_AVAIL_KIB:-$(( ${FAKE_WT_AVAIL:-100} * 1048576 ))}"
else
  printf 'fake-df: unexpected path %s\n' "$target_arg" >&2
  exit 96
fi

if [ "${FAKE_DF_BLANK_FS:-0}" = "1" ] && [ "$target_arg" = "/" ]; then
  printf 'Filesystem     1024-blocks  Used Available Capacity Mounted on\n'
  printf '                  %s     0  %s       0%% %s\n' "$avail_kib" "$avail_kib" "$mount"
else
  printf 'Filesystem     1024-blocks  Used Available Capacity Mounted on\n'
  printf '/dev/fake0      %s     0  %s       0%% %s\n' "$avail_kib" "$avail_kib" "$mount"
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

# Arm 1: --min-root-disk-gb rejects invalid values (0, -1, 015, 15G, "", abc) with exit 2.
for bad_val in 0 -1 015 15G "" abc; do
  run_case 50 50 / / "$TMP_CLEAN" --min-root-disk-gb "$bad_val"
  if [ "$RC" -eq 2 ]; then
    pass "--min-root-disk-gb rejects invalid value '${bad_val}' with exit 2"
  else
    fail "--min-root-disk-gb '${bad_val}' should exit 2, got rc=$RC out=$OUT"
  fi
done

# Arm 2: Exact thresholds — 14G fails, 14.9 GiB floors to 14G and fails, 15G warns (passes), 24G warns, 25G ok (no warn).
run_case 14 14 / / "$TMP_CLEAN"
if [ "$RC" -eq 1 ] && grep -qE '^HARD  .*14G free.*/.*>= 15G' <<<"$OUT"; then
  pass "root disk at 14G HARD-fails under default --min-root-disk-gb 15"
else
  fail "root disk at 14G must HARD-fail; rc=$RC out=$OUT"
fi

# 14.9 GiB in KiB = 15623782 KiB -> floor(15623782 / 1048576) = 14 GiB (must NOT ceil-round to 15).
set +e
OUT="$(
  cd "$REPO" &&
    PATH="$FAKE_BIN:$PATH" \
    FAKE_ROOT_AVAIL_KIB=15623782 \
    FAKE_TMP_AVAIL_KIB=15623782 \
    FAKE_ROOT_MOUNT="/" \
    FAKE_TMP_MOUNT="/" \
    FAKE_TMP_DIR="$TMP_CLEAN" \
    PREFLIGHT_TMP_DIR="$TMP_CLEAN" \
    bash "$PREFLIGHT" 2>&1
)"
RC=$?
set -e
if [ "$RC" -eq 1 ] && grep -qE '^HARD  .*14G free.*/.*>= 15G' <<<"$OUT"; then
  pass "14.9 GiB (15623782 KiB) floors to 14G and HARD-fails (<15G)"
else
  fail "14.9 GiB must floor to 14G and HARD-fail; rc=$RC out=$OUT"
fi

run_case 15 15 / / "$TMP_CLEAN"
if [ "$RC" -eq 0 ] && grep -qE '^WARN  .*15G free.*< 25G' <<<"$OUT"; then
  pass "root disk at exact 15G boundary warns (<25G) and exits 0"
else
  fail "root disk at 15G must warn and exit 0; rc=$RC out=$OUT"
fi
warn_count="$(grep -cE '^WARN  .*free.*< 25G' <<<"$OUT" || true)"
if [ "$warn_count" -eq 1 ]; then
  pass "mount deduplication suppresses duplicate warning when / and /tmp share mount /"
else
  fail "expected 1 deduplicated disk warning when / and /tmp share mount /, got $warn_count; out=$OUT"
fi

run_case 24 24 / / "$TMP_CLEAN"
if [ "$RC" -eq 0 ] && grep -qE '^WARN  .*24G free.*< 25G' <<<"$OUT"; then
  pass "root disk at 24G emits WARN (<25G) and exits 0"
else
  fail "root disk at 24G must warn and exit 0; rc=$RC out=$OUT"
fi

run_case 25 25 / / "$TMP_CLEAN"
if [ "$RC" -eq 0 ] \
  && ! grep -qE '^WARN  .*free.*< 25G' <<<"$OUT" \
  && grep -qE '^ok    disk headroom on /: 25G free' <<<"$OUT"; then
  pass "root disk at exact 25G boundary passes ok with zero disk WARN"
else
  fail "root disk at 25G must pass ok without disk WARN; rc=$RC out=$OUT"
fi

# Arm 3: --min-root-disk-gb 10 overrides hard-fail at 12G (still warns <25G).
run_case 12 12 / / "$TMP_CLEAN" --min-root-disk-gb 10
if [ "$RC" -eq 0 ] && grep -qE '^WARN  .*12G free.*< 25G' <<<"$OUT"; then
  pass "--min-root-disk-gb 10 allows 12G free with WARN (<25G)"
else
  fail "--min-root-disk-gb 10 should exit 0 with WARN; rc=$RC out=$OUT"
fi

# Arm 4: Separate /tmp mount (<15G) HARD-fails even when / has 60G free; mount with spaces deduplicates cleanly.
run_case 60 11 / /tmp "$TMP_CLEAN"
if [ "$RC" -eq 1 ] && grep -qE "^HARD  .*11G free.*${TMP_CLEAN}.*>= 15G" <<<"$OUT"; then
  pass "separate /tmp mount at 11G HARD-fails even when / has 60G free"
else
  fail "separate /tmp mount at 11G must HARD-fail; rc=$RC out=$OUT"
fi

run_case 20 20 "/Volumes/My Disk" "/Volumes/My Disk" "$TMP_CLEAN"
space_warns="$(grep -cE '^WARN  .*free.*< 25G' <<<"$OUT" || true)"
if [ "$RC" -eq 0 ] && [ "$space_warns" -eq 1 ]; then
  pass "mount target containing spaces deduplicates cleanly across / and /tmp"
else
  fail "space-containing mount deduplication failed; rc=$RC warns=$space_warns out=$OUT"
fi

# Arm 5: Blank Filesystem column (sandbox overlayfs shape) parses cleanly without failing closed.
set +e
OUT="$(
  cd "$REPO" &&
    PATH="$FAKE_BIN:$PATH" \
    FAKE_DF_BLANK_FS=1 \
    FAKE_ROOT_AVAIL=31 \
    FAKE_TMP_AVAIL=72 \
    FAKE_ROOT_MOUNT="/" \
    FAKE_TMP_MOUNT="/tmp" \
    FAKE_TMP_DIR="$TMP_CLEAN" \
    PREFLIGHT_TMP_DIR="$TMP_CLEAN" \
    bash "$PREFLIGHT" 2>&1
)"
RC=$?
set -e
if [ "$RC" -eq 0 ] \
  && grep -qE '^ok    disk headroom on /: 31G free' <<<"$OUT" \
  && grep -qE "^ok    disk headroom on ${TMP_CLEAN}: 72G free" <<<"$OUT"; then
  pass "blank Filesystem column (overlayfs df -Pk) parses avail and mount accurately"
else
  fail "blank Filesystem column parsing failed; rc=$RC out=$OUT"
fi

# Arm 6: Third distinct --worktree mount (WT_MOUNT != ROOT_MOUNT && WT_MOUNT != TMP_MOUNT) checked against --min-disk-gb.
WT_DIR="$TMPROOT/wt-parent"
mkdir -p "$WT_DIR"
WT_PATH="$WT_DIR/slice-wt"
set +e
OUT="$(
  cd "$REPO" &&
    PATH="$FAKE_BIN:$PATH" \
    FAKE_ROOT_AVAIL=60 \
    FAKE_TMP_AVAIL=60 \
    FAKE_WT_AVAIL=8 \
    FAKE_ROOT_MOUNT="/" \
    FAKE_TMP_MOUNT="/tmp" \
    FAKE_WT_MOUNT="/mnt/data/worktrees" \
    FAKE_WT_DIR="$WT_DIR" \
    FAKE_TMP_DIR="$TMP_CLEAN" \
    PREFLIGHT_TMP_DIR="$TMP_CLEAN" \
    bash "$PREFLIGHT" --worktree "$WT_PATH" --min-disk-gb 10 2>&1
)"
RC=$?
set -e
if [ "$RC" -eq 1 ] && grep -qE "^HARD  only 8G free on ${WT_DIR} \(need >= 10G" <<<"$OUT"; then
  pass "third distinct --worktree mount at 8G HARD-fails under --min-disk-gb 10"
else
  fail "third distinct --worktree mount at 8G must HARD-fail; rc=$RC out=$OUT"
fi

set +e
OUT="$(
  cd "$REPO" &&
    PATH="$FAKE_BIN:$PATH" \
    FAKE_ROOT_AVAIL=60 \
    FAKE_TMP_AVAIL=60 \
    FAKE_WT_AVAIL=40 \
    FAKE_ROOT_MOUNT="/" \
    FAKE_TMP_MOUNT="/tmp" \
    FAKE_WT_MOUNT="/mnt/data/worktrees" \
    FAKE_WT_DIR="$WT_DIR" \
    FAKE_TMP_DIR="$TMP_CLEAN" \
    PREFLIGHT_TMP_DIR="$TMP_CLEAN" \
    bash "$PREFLIGHT" --worktree "$WT_PATH" --min-disk-gb 10 2>&1
)"
RC=$?
set -e
if grep -qE "^ok    disk headroom on ${WT_DIR}: 40G free \(>= 10G\)" <<<"$OUT"; then
  pass "third distinct --worktree mount at 40G reports ok headroom"
else
  fail "third distinct --worktree mount at 40G must report ok headroom; rc=$RC out=$OUT"
fi

# Arm 7: df failing or returning empty output FAILS CLOSED (never emits `ok ... ?G`).
for df_mode in fail empty; do
  set +e
  if [ "$df_mode" = "fail" ]; then
    OUT="$(
      cd "$REPO" &&
        PATH="$FAKE_BIN:$PATH" \
        FAKE_DF_FAIL=1 \
        FAKE_TMP_DIR="$TMP_CLEAN" \
        PREFLIGHT_TMP_DIR="$TMP_CLEAN" \
        bash "$PREFLIGHT" 2>&1
    )"
  else
    OUT="$(
      cd "$REPO" &&
        PATH="$FAKE_BIN:$PATH" \
        FAKE_DF_EMPTY=1 \
        FAKE_TMP_DIR="$TMP_CLEAN" \
        PREFLIGHT_TMP_DIR="$TMP_CLEAN" \
        bash "$PREFLIGHT" 2>&1
    )"
  fi
  RC=$?
  set -e
  if [ "$RC" -eq 1 ] \
    && grep -qE '^HARD  .*unable to determine' <<<"$OUT" \
    && ! grep -q '\?G' <<<"$OUT"; then
    pass "df ${df_mode} fails closed with HARD and never emits ?G ok"
  else
    fail "df ${df_mode} must fail closed without ?G; rc=$RC out=$OUT"
  fi
done

# Arm 8: Stale fathomdb-* dir hygiene — exact 100 boundary is ok, 101 warns, uses TMP_CHECK_DIR label.
TMP_100="$TMPROOT/tmp-100"
mkdir -p "$TMP_100"
for i in $(seq 1 100); do
  d="$TMP_100/fathomdb-old-$i"
  mkdir -p "$d"
  touch -d '25 hours ago' "$d"
done
for i in $(seq 1 10); do
  mkdir -p "$TMP_100/fathomdb-fresh-$i"
done
run_case 60 60 / /tmp "$TMP_100"
if [ "$RC" -eq 0 ] \
  && ! grep -qE '^WARN  .*stale .*fathomdb-\*' <<<"$OUT" \
  && grep -qE "^ok    ${TMP_100} hygiene: 100 stale fathomdb-\*" <<<"$OUT"; then
  pass "exact 100 stale (>24h) + 10 fresh fathomdb-* dirs stays ok and names TMP_CHECK_DIR"
else
  fail "100 stale + 10 fresh dirs must stay ok and name TMP_CHECK_DIR; rc=$RC out=$OUT"
fi

d101="$TMP_100/fathomdb-old-101"
mkdir -p "$d101"
touch -d '25 hours ago' "$d101"
run_case 60 60 / /tmp "$TMP_100"
if [ "$RC" -eq 0 ] \
  && grep -qE "^WARN  101 stale ${TMP_100}/fathomdb-\* directories older than 24h \(> 100\)" <<<"$OUT"; then
  pass "101 stale fathomdb-* dirs (>24h) triggers advisory WARN"
else
  fail "101 stale fathomdb-* dirs (>24h) must trigger WARN and exit 0; rc=$RC out=$OUT"
fi

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nall preflight disk & /tmp hygiene tests passed\n'
