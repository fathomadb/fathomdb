#!/usr/bin/env bash
# scripts/check-low-core-concurrency.sh — 2-core constrained concurrency stress check.
#
# Runs concurrency-sensitive engine tests pinned to 2 CPU cores (`taskset -c 0,1`)
# on Linux to reproduce hosted 2-core CI preemption schedules locally before tag cut.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

usage() {
  printf 'usage: %s [--iterations N] [--cpus LIST] [--target TEST_TARGET] [--filter TEST_FILTER] [--dry-run] [--require-taskset]\n' \
    "$(basename "$0")" >&2
}

iterations=3
cpus='0,1'
dry_run=0
require_taskset=0
filter=''
targets=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --iterations)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      iterations="$2"
      shift 2
      ;;
    --cpus)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      cpus="$2"
      shift 2
      ;;
    --target)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      targets+=("$2")
      shift 2
      ;;
    --filter)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      filter="$2"
      shift 2
      ;;
    --dry-run)
      dry_run=1
      shift
      ;;
    --require-taskset)
      require_taskset=1
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      printf 'check-low-core-concurrency: unknown argument: %s\n' "$1" >&2
      usage
      exit 2
      ;;
  esac
done

if ! [[ "$iterations" =~ ^[1-9][0-9]*$ ]]; then
  printf 'check-low-core-concurrency: --iterations must be a positive integer (got %s)\n' "$iterations" >&2
  exit 2
fi

if ! [[ "$cpus" =~ ^[0-9]+(,[0-9]+)*$ ]]; then
  printf 'check-low-core-concurrency: --cpus must be a comma-separated CPU list (got %s)\n' "$cpus" >&2
  exit 2
fi

if [ "${#targets[@]}" -eq 0 ]; then
  targets=(
    "slice41_frozen_read_stability"
    "slice40_status_cache"
    "slice20_open_readonly_locking"
    "slice40_stage1_replication_gdpr"
    "slice50_coordinated_wal_checkpoints"
    "slice55_almost_escape_hunt"
    "slice58_remediation"
    "slice40_reader_page_cache"
    "test_hooks_core"
    "op_hooks_suite"
    "probe_3b_readonly_coexistence"
    "slice50_logical_export_and_rebuild"
    "slice40_day2_ops"
    "slice30_high_scale_graph_and_ops"
    "slice40_parent_chunk_cutover"
    "fathomdb-sdk:slice50_0840_parity"
    "slice65_almost_escape_hunt"
  )
fi

prefix=()
os_name="$(uname -s)"
if [ "$os_name" = "Linux" ] && command -v taskset >/dev/null 2>&1; then
  prefix=(taskset -c "$cpus")
elif [ "$require_taskset" -eq 1 ]; then
  printf 'check-low-core-concurrency: taskset is required under --require-taskset but unavailable\n' >&2
  exit 1
else
  printf 'check-low-core-concurrency: WARN taskset unavailable; running without CPU pinning\n' >&2
fi

resolve_target_cmd() {
  local spec="$1"
  local pkg=""
  local test_name=""
  if [[ "$spec" == *:* ]]; then
    pkg="${spec%%:*}"
    test_name="${spec#*:}"
  else
    test_name="$spec"
    case "$test_name" in
      probe_3b_readonly_coexistence)
        pkg="fathomdb-mcp"
        ;;
      *)
        pkg="fathomdb-engine"
        ;;
    esac
  fi

  cmd=("${prefix[@]}" cargo test --locked --offline -p "$pkg")
  if [ "$pkg" = "fathomdb-engine" ]; then
    cmd+=(--features "operator test-hooks")
  fi
  cmd+=(--test "$test_name")
  if [ -n "$filter" ]; then
    cmd+=("$filter")
  fi
}

for ((iter = 1; iter <= iterations; iter++)); do
  for target in "${targets[@]}"; do
    resolve_target_cmd "$target"
    if [ "$dry_run" -eq 1 ]; then
      printf '[iter %d/%d] %s\n' "$iter" "$iterations" "${cmd[*]}"
    else
      printf 'check-low-core-concurrency: [iter %d/%d] running %s\n' "$iter" "$iterations" "$target"
      run_log="$(mktemp "${TMPDIR:-/tmp}/fathomdb-low-core-XXXXXX.log")"
      rc=0
      (
        cd "$REPO_ROOT"
        "${cmd[@]}"
      ) >"$run_log" 2>&1 || rc=$?
      cat "$run_log"
      if [ "$rc" -ne 0 ]; then
        rm -f "$run_log"
        exit "$rc"
      fi
      if ! grep -qE 'test result: ok\. [1-9][0-9]* passed;' "$run_log"; then
        printf 'check-low-core-concurrency: FAIL %s executed 0 passing tests (filter=%q)\n' "$target" "$filter" >&2
        rm -f "$run_log"
        exit 1
      fi
      rm -f "$run_log"
    fi
  done
done

printf 'check-low-core-concurrency: ok (%d iteration(s), %d target(s), cpus=%s)\n' \
  "$iterations" "${#targets[@]}" "$cpus"
