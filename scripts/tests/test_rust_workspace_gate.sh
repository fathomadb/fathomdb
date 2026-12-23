#!/usr/bin/env bash
# Behavioral contract for the canonical Rust-workspace test runner.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
RUNNER="$REPO_ROOT/scripts/test-rust-workspace.sh"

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

FAKE_BIN="$TMPROOT/bin"
mkdir -p "$FAKE_BIN"
cat >"$FAKE_BIN/cargo" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
: "${FAKE_CARGO_ARGS:?}"
printf '%s\n' "$*" >>"$FAKE_CARGO_ARGS"
if [ -n "${FAKE_CARGO_ENV:-}" ]; then
  printf '%s\n' "${AGENT_LONG:-unset}" >>"$FAKE_CARGO_ENV"
fi
if [ -n "${FAKE_CARGO_FAIL_ON:-}" ]; then
  if [[ "$*" == *"$FAKE_CARGO_FAIL_ON"* ]]; then
    exit "${FAKE_CARGO_RC:-1}"
  fi
  exit 0
fi
exit "${FAKE_CARGO_RC:-0}"
EOF
chmod +x "$FAKE_BIN/cargo"

run_runner() {
  local label="$1"
  shift
  ARGS_FILE="$TMPROOT/$label.args"
  RUN_OUTPUT="$TMPROOT/$label.out"
  set +e
  PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" "$@" >"$RUN_OUTPUT" 2>&1
  RUN_RC=$?
  set -e
}

assert_calls() {
  local label="$1"
  shift
  local expected actual
  expected="$(printf '%s\n' "$@")"
  actual="$(cat "$ARGS_FILE" 2>/dev/null || true)"
  if [ "$actual" = "$expected" ]; then
    pass "$label uses the exact Cargo invocation sequence"
  else
    fail "$label invocations differed; expected [$expected], got [$actual]"
  fi
}

run_runner serial --serial
if [ "$RUN_RC" -eq 0 ]; then
  pass "--serial returns Cargo's zero exit unchanged"
else
  fail "--serial returned $RUN_RC, expected 0: $(cat "$RUN_OUTPUT")"
fi
assert_calls --serial \
  "test --workspace --quiet --no-run" \
  "test --workspace --quiet --no-fail-fast --jobs 1 -- --test-threads=1"

run_runner serial-release-perf --serial --release-perf-gates
if [ "$RUN_RC" -eq 0 ]; then
  pass "--serial --release-perf-gates returns Cargo's zero exit unchanged"
else
  fail "--serial --release-perf-gates returned $RUN_RC, expected 0: $(cat "$RUN_OUTPUT")"
fi
assert_calls --serial-release-perf \
  "test --workspace --quiet --no-run" \
  "test --workspace --quiet --no-fail-fast --jobs 1 -- --test-threads=1 --skip ac_011a_write_throughput_1kb --skip ac_011b_write_throughput_100kb --skip ac_012_text_query_latency_on_fts5_path --skip ac_013_vector_retrieval_latency --skip ac_013b_recall_at_10_floor --skip ac_017_vector_projection_freshness_p99_le_five_seconds --skip ac_018_drain_of_100_vectors_le_two_seconds --skip ac_019_mixed_retrieval_stress_workload_tail --skip ac_081_absolute_read_performance" \
  "test --release --locked -p fathomdb-engine --features test-hooks --test perf_gates -- --test-threads=1"

ARGS_FILE="$TMPROOT/serial-release-perf-failfast.args"
RUN_OUTPUT="$TMPROOT/serial-release-perf-failfast.out"
set +e
PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_FAIL_ON="--no-fail-fast" FAKE_CARGO_RC=101 \
  "$RUNNER" --serial --release-perf-gates >"$RUN_OUTPUT" 2>&1
RUN_RC=$?
set -e
if [ "$RUN_RC" -eq 101 ] && [ "$(wc -l <"$ARGS_FILE")" -eq 2 ]; then
  pass "--serial --release-perf-gates stops before release perf_gates when debug workspace pass fails"
else
  fail "--serial --release-perf-gates must fail fast when debug pass fails (rc=$RUN_RC calls=$(cat "$ARGS_FILE" 2>/dev/null || true))"
fi

# Verify AGENT_LONG=1 propagates into every invocation, including the --release perf_gates pass.
ARGS_FILE="$TMPROOT/serial-release-perf-long.args"
ENV_FILE="$TMPROOT/serial-release-perf-long.env"
RUN_OUTPUT="$TMPROOT/serial-release-perf-long.out"
set +e
AGENT_LONG=1 PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_ENV="$ENV_FILE" \
  "$RUNNER" --serial --release-perf-gates >"$RUN_OUTPUT" 2>&1
RUN_RC=$?
set -e
LAST_CALL="$(tail -n1 "$ARGS_FILE" 2>/dev/null || true)"
if [ "$RUN_RC" -eq 0 ] \
  && [ "$(wc -l <"$ENV_FILE")" -eq 3 ] \
  && [ "$(grep -cx '1' "$ENV_FILE")" -eq 3 ] \
  && grep -q -- '--release --locked -p fathomdb-engine --features test-hooks --test perf_gates' <<<"$LAST_CALL"; then
  pass "--serial --release-perf-gates propagates AGENT_LONG=1 into the --release perf_gates invocation"
else
  fail "--serial --release-perf-gates must propagate AGENT_LONG=1 to all 3 calls (rc=$RUN_RC env=$(cat "$ENV_FILE" 2>/dev/null || true))"
fi

# Cross-check every --skip entry in scripts/test-rust-workspace.sh against actual #[test] fns in perf_gates.rs.
if python3 - "$RUNNER" "$REPO_ROOT/src/rust/crates/fathomdb-engine/tests/perf_gates.rs" <<'PY'
import pathlib, re, sys

runner = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
perf_gates = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")

skips = re.findall(r"--skip\s+([A-Za-z0-9_]+)", runner)
assert len(skips) == 9, f"expected 9 --skip entries in test-rust-workspace.sh, got {len(skips)}: {skips}"
assert len(set(skips)) == len(skips), f"duplicate --skip entries: {skips}"

lines = perf_gates.splitlines()
test_fns = set()
for idx, line in enumerate(lines):
    if line.strip() == "#[test]":
        j = idx + 1
        while j < len(lines) and not lines[j].lstrip().startswith("fn "):
            j += 1
        if j < len(lines):
            m = re.match(r"\s*fn\s+([A-Za-z0-9_]+)\s*\(", lines[j])
            if m:
                test_fns.add(m.group(1))

missing = [name for name in skips if name not in test_fns]
assert not missing, f"--skip targets absent from perf_gates.rs #[test] functions: {missing}"
PY
then
  pass "every --skip entry in test-rust-workspace.sh matches a real #[test] fn in perf_gates.rs"
else
  fail "test-rust-workspace.sh --skip list drifted from perf_gates.rs"
fi

ARGS_FILE="$TMPROOT/serial-long.args"
ENV_FILE="$TMPROOT/serial-long.env"
RUN_OUTPUT="$TMPROOT/serial-long.out"
set +e
AGENT_LONG=1 PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_ENV="$ENV_FILE" \
  "$RUNNER" --serial >"$RUN_OUTPUT" 2>&1
RUN_RC=$?
set -e
if [ "$RUN_RC" -eq 0 ] && [ "$(tail -n1 "$ENV_FILE")" = "1" ]; then
  pass "--serial preserves AGENT_LONG for callers that explicitly select the mode"
else
  fail "--serial must preserve AGENT_LONG without using it to select a mode"
fi

# Failing --no-run prebuild must stop before invoking the serial test run.
ARGS_FILE="$TMPROOT/serial-prebuild-fail.args"
RUN_OUTPUT="$TMPROOT/serial-prebuild-fail.out"
set +e
PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_FAIL_ON="--no-run" FAKE_CARGO_RC=101 \
  "$RUNNER" --serial >"$RUN_OUTPUT" 2>&1
RUN_RC=$?
set -e
if [ "$RUN_RC" -eq 101 ] && [ "$(wc -l <"$ARGS_FILE")" -eq 1 ]; then
  pass "--serial fails fast when --no-run prebuild fails (does not run tests)"
else
  fail "--serial must fail fast on --no-run error (rc=$RUN_RC calls=$(cat "$ARGS_FILE" 2>/dev/null || true))"
fi

run_runner parallel --parallel-report
if [ "$RUN_RC" -eq 0 ]; then
  pass "--parallel-report returns Cargo's zero exit unchanged"
else
  fail "--parallel-report returned $RUN_RC, expected 0: $(cat "$RUN_OUTPUT")"
fi
assert_calls --parallel-report "test --workspace --quiet --no-fail-fast"

for mode in --serial --parallel-report --nextest; do
  label="failure-${mode#--}"
  ARGS_FILE="$TMPROOT/$label.args"
  RUN_OUTPUT="$TMPROOT/$label.out"
  set +e
  PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_FAIL_ON="$mode" FAKE_CARGO_RC=73 \
    "$RUNNER" "$mode" >"$RUN_OUTPUT" 2>&1
  RUN_RC=$?
  set -e
  if [ "$RUN_RC" -ne 73 ]; then
    # Fake fail match for --serial/--parallel-report is --no-fail-fast, and nextest for --nextest.
    if [ "$mode" = "--nextest" ]; then
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_FAIL_ON="nextest run" FAKE_CARGO_RC=73 \
        "$RUNNER" "$mode" >"$RUN_OUTPUT" 2>&1 || RUN_RC=$?
    else
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_FAIL_ON="--no-fail-fast" FAKE_CARGO_RC=73 \
        "$RUNNER" "$mode" >"$RUN_OUTPUT" 2>&1 || RUN_RC=$?
    fi
  fi
  if [ "$RUN_RC" -eq 73 ]; then
    pass "$mode returns Cargo's non-zero exit unchanged"
  else
    fail "$mode returned $RUN_RC, expected 73: $(cat "$RUN_OUTPUT")"
  fi
done

run_runner nextest --nextest
if [ "$RUN_RC" -eq 0 ]; then
  pass "--nextest returns zero cleanly"
else
  fail "--nextest returned $RUN_RC, expected 0: $(cat "$RUN_OUTPUT")"
fi
assert_calls --nextest \
  "nextest run --no-pager --locked --workspace" \
  "test --locked --workspace --doc"

ARGS_FILE="$TMPROOT/nextest-fail-fast.args"
RUN_OUTPUT="$TMPROOT/nextest-fail-fast.out"
set +e
PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" FAKE_CARGO_FAIL_ON="nextest run" FAKE_CARGO_RC=42 \
  "$RUNNER" --nextest >"$RUN_OUTPUT" 2>&1
RUN_RC=$?
set -e
if [ "$RUN_RC" -eq 42 ] && [ "$(wc -l <"$ARGS_FILE")" -eq 1 ]; then
  pass "--nextest fails fast before --doc when cargo nextest run fails"
else
  fail "--nextest must stop before --doc on failure (rc=$RUN_RC calls=$(cat "$ARGS_FILE" 2>/dev/null || true))"
fi

ARCHIVE_FILE="$TMPROOT/nested/archive.tar.zst"
run_runner archive --archive "$ARCHIVE_FILE"
if [ "$RUN_RC" -eq 0 ] && [ -d "$TMPROOT/nested" ]; then
  pass "--archive creates parent dir and returns zero"
else
  fail "--archive returned $RUN_RC: $(cat "$RUN_OUTPUT")"
fi
assert_calls --archive \
  "nextest archive --no-pager --locked --workspace --archive-file $ARCHIVE_FILE"

run_runner run-archive --run-archive "$ARCHIVE_FILE" --partition hash:2/4
if [ "$RUN_RC" -eq 0 ]; then
  pass "--run-archive returns zero cleanly"
else
  fail "--run-archive returned $RUN_RC: $(cat "$RUN_OUTPUT")"
fi
assert_calls --run-archive \
  "nextest run --no-pager --profile ci --archive-file $ARCHIVE_FILE --extract-to $REPO_ROOT --extract-overwrite --workspace-remap $REPO_ROOT --partition hash:2/4 -E not (binary(compile_fail_provenance) | test(slice55_explanation_hook_surface) | test(ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies))"

run_runner run-archive-remap --run-archive "$ARCHIVE_FILE" --partition hash:3/4 --workspace-remap /tmp/custom-ws
if [ "$RUN_RC" -eq 0 ]; then
  pass "--run-archive accepts explicit --workspace-remap"
else
  fail "--run-archive custom remap returned $RUN_RC: $(cat "$RUN_OUTPUT")"
fi
assert_calls --run-archive-remap \
  "nextest run --no-pager --profile ci --archive-file $ARCHIVE_FILE --extract-to /tmp/custom-ws --extract-overwrite --workspace-remap /tmp/custom-ws --partition hash:3/4 -E not (binary(compile_fail_provenance) | test(slice55_explanation_hook_surface) | test(ac32_fuzz_01_shipping_crates_have_zero_fuzz_dependencies))"

for invalid_case in missing repeated unknown run-archive-no-partition partition-with-serial remap-with-archive empty-archive release-perf-with-nextest release-perf-repeated; do
  label="invalid-$invalid_case"
  ARGS_FILE="$TMPROOT/$label.args"
  RUN_OUTPUT="$TMPROOT/$label.out"
  set +e
  case "$invalid_case" in
    missing)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" >"$RUN_OUTPUT" 2>&1
      ;;
    repeated)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --serial --serial >"$RUN_OUTPUT" 2>&1
      ;;
    unknown)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --unknown >"$RUN_OUTPUT" 2>&1
      ;;
    run-archive-no-partition)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --run-archive "$ARCHIVE_FILE" >"$RUN_OUTPUT" 2>&1
      ;;
    partition-with-serial)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --serial --partition hash:1/4 >"$RUN_OUTPUT" 2>&1
      ;;
    remap-with-archive)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --archive "$ARCHIVE_FILE" --workspace-remap "$REPO_ROOT" >"$RUN_OUTPUT" 2>&1
      ;;
    empty-archive)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --archive "" >"$RUN_OUTPUT" 2>&1
      ;;
    release-perf-with-nextest)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --nextest --release-perf-gates >"$RUN_OUTPUT" 2>&1
      ;;
    release-perf-repeated)
      PATH="$FAKE_BIN:$PATH" FAKE_CARGO_ARGS="$ARGS_FILE" "$RUNNER" --serial --release-perf-gates --release-perf-gates >"$RUN_OUTPUT" 2>&1
      ;;
  esac
  RUN_RC=$?
  set -e
  if [ "$RUN_RC" -eq 2 ] && [ ! -e "$ARGS_FILE" ]; then
    pass "$label exits 2 before Cargo executes"
  else
    fail "$label must exit 2 before Cargo executes (rc=$RUN_RC, args=$(cat "$ARGS_FILE" 2>/dev/null || true), out=$(cat "$RUN_OUTPUT"))"
  fi
done

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nall Rust-workspace runner tests passed\n'
