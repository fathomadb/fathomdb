#!/usr/bin/env bash
# Run the Rust workspace with an explicit, reviewable concurrency mode.
# AGENT_LONG may select long-running test variants, but callers must still pass
# one explicit mode; it never selects serial or parallel execution itself.
set -euo pipefail

usage() {
  cat >&2 <<'USAGE'
Usage: test-rust-workspace.sh --serial [--release-perf-gates]|--parallel-report|--nextest|--archive <path>|--run-archive <path> --partition <spec> [--workspace-remap <dir>]

  --serial                     Run the release-gating Rust workspace suite serially.
  --release-perf-gates         With --serial, skip wall-clock perf_gates tests in the debug pass
                               and run fathomdb-engine perf_gates under --release.
                               Note: AGENT_LONG=1 alone exercises ac_013/ac_017/ac_018/ac_081
                               hard budgets; ac_011a/ac_011b also require
                               FATHOMDB_TIER1_WRITE_PERF=1, and ac_012 defaults to report-only
                               100_000 rows unless AC012_CORPUS_N <= 10000.
  --parallel-report            Run the equivalent parallel diagnostic suite.
  --nextest                    Run local workspace tests via cargo-nextest plus doc-tests.
  --archive <path>             Build workspace test binaries into a nextest archive (no doc-tests).
  --run-archive <path>         Execute a partition from a nextest archive (no doc-tests).
  --partition <spec>           Partition selector required with --run-archive (e.g. hash:1/4).
  --workspace-remap <dir>      Workspace remap directory for --run-archive (default: repo root).

AGENT_LONG=1 is passed through to Cargo's test processes when callers need
the broader long-running variants. It does not select a mode.
USAGE
}

mode=""
archive_path=""
partition=""
workspace_remap=""
release_perf_gates=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --serial)
      if [ -n "$mode" ]; then
        usage
        exit 2
      fi
      mode="serial"
      shift
      ;;
    --release-perf-gates)
      if [ "$release_perf_gates" -ne 0 ]; then
        usage
        exit 2
      fi
      release_perf_gates=1
      shift
      ;;
    --parallel-report)
      if [ -n "$mode" ]; then
        usage
        exit 2
      fi
      mode="parallel-report"
      shift
      ;;
    --nextest)
      if [ -n "$mode" ]; then
        usage
        exit 2
      fi
      mode="nextest"
      shift
      ;;
    --archive)
      if [ -n "$mode" ] || [ "$#" -lt 2 ] || [ -z "$2" ]; then
        usage
        exit 2
      fi
      mode="archive"
      archive_path="$2"
      shift 2
      ;;
    --run-archive)
      if [ -n "$mode" ] || [ "$#" -lt 2 ] || [ -z "$2" ]; then
        usage
        exit 2
      fi
      mode="run-archive"
      archive_path="$2"
      shift 2
      ;;
    --partition)
      if [ -n "$partition" ] || [ "$#" -lt 2 ] || [ -z "$2" ]; then
        usage
        exit 2
      fi
      partition="$2"
      shift 2
      ;;
    --workspace-remap)
      if [ -n "$workspace_remap" ] || [ "$#" -lt 2 ] || [ -z "$2" ]; then
        usage
        exit 2
      fi
      workspace_remap="$2"
      shift 2
      ;;
    *)
      usage
      exit 2
      ;;
  esac
done

if [ -z "$mode" ]; then
  usage
  exit 2
fi

if [ "$mode" != "serial" ] && [ "$release_perf_gates" -ne 0 ]; then
  usage
  exit 2
fi

if [ "$mode" != "run-archive" ] && { [ -n "$partition" ] || [ -n "$workspace_remap" ]; }; then
  usage
  exit 2
fi

if [ "$mode" = "run-archive" ] && [ -z "$partition" ]; then
  usage
  exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(git -C "$SCRIPT_DIR/.." rev-parse --show-toplevel)"
cd "$REPO_ROOT"

case "$mode" in
  serial)
    cargo test --workspace --quiet --no-run
    if [ "$release_perf_gates" -eq 1 ]; then
      cargo test --workspace --quiet --no-fail-fast --jobs 1 -- --test-threads=1 \
        --skip ac_011a_write_throughput_1kb \
        --skip ac_011b_write_throughput_100kb \
        --skip ac_012_text_query_latency_on_fts5_path \
        --skip ac_013_vector_retrieval_latency \
        --skip ac_013b_recall_at_10_floor \
        --skip ac_017_vector_projection_freshness_p99_le_five_seconds \
        --skip ac_018_drain_of_100_vectors_le_two_seconds \
        --skip ac_019_mixed_retrieval_stress_workload_tail \
        --skip ac_081_absolute_read_performance
      exec cargo test --release --locked -p fathomdb-engine --features test-hooks --test perf_gates -- --test-threads=1
    fi
    exec cargo test --workspace --quiet --no-fail-fast --jobs 1 -- --test-threads=1
    ;;
  parallel-report)
    exec cargo test --workspace --quiet --no-fail-fast
    ;;
  nextest)
    cargo nextest run --no-pager --locked --workspace
    exec cargo test --locked --workspace --doc
    ;;
  archive)
    mkdir -p "$(dirname "$archive_path")"
    exec cargo nextest archive --no-pager --locked --workspace --archive-file "$archive_path"
    ;;
  run-archive)
    [ -n "$workspace_remap" ] || workspace_remap="$REPO_ROOT"
    exec cargo nextest run --no-pager --profile ci \
      --archive-file "$archive_path" \
      --extract-to "$workspace_remap" \
      --extract-overwrite \
      --workspace-remap "$workspace_remap" \
      --partition "$partition" \
      -E 'not (binary(compile_fail_provenance) | test(slice55_explanation_hook_surface) | test(ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies))'
    ;;
esac
