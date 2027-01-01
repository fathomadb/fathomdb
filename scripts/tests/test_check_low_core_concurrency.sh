#!/usr/bin/env bash
# TDD unit tests for scripts/check-low-core-concurrency.sh.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$REPO_ROOT/scripts/check-low-core-concurrency.sh"

assert_fail_code() {
  local expected_code="$1"
  local label="$2"
  shift 2
  local rc=0
  "$@" >/dev/null 2>&1 || rc=$?
  if [ "$rc" -ne "$expected_code" ]; then
    printf 'FAIL [%s]: expected exit %s, got %s\n' "$label" "$expected_code" "$rc" >&2
    exit 1
  fi
  printf 'PASS %s\n' "$label"
}

# Arm 1: usage validation rejects zero/non-numeric iterations and unknown flags.
assert_fail_code 2 "rejects --iterations 0" bash "$SCRIPT" --iterations 0
assert_fail_code 2 "rejects --iterations abc" bash "$SCRIPT" --iterations abc
assert_fail_code 2 "rejects unknown flag" bash "$SCRIPT" --unknown-flag

# Arm 2: --dry-run prints exact taskset -c 0,1 command for frozen-read & status-cache targets.
dry_out="$(bash "$SCRIPT" --dry-run --iterations 2)"
grep -q -- 'taskset -c 0,1' <<<"$dry_out" || {
  printf 'FAIL [dry-run taskset]: missing taskset -c 0,1 in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- 'slice41_frozen_read_stability' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing slice41_frozen_read_stability in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- 'slice40_status_cache' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing slice40_status_cache in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- '-p fathomdb-engine --features operator test-hooks --test slice20_open_readonly_locking' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-engine slice20_open_readonly_locking in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- '-p fathomdb-engine --features operator test-hooks --test slice40_stage1_replication_gdpr' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-engine slice40_stage1_replication_gdpr in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- '-p fathomdb-engine --features operator test-hooks --test slice50_coordinated_wal_checkpoints' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-engine slice50_coordinated_wal_checkpoints in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- '-p fathomdb-engine --features operator test-hooks --test slice55_almost_escape_hunt' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-engine slice55_almost_escape_hunt in:\n%s\n' "$dry_out" >&2
  exit 1
}
grep -q -- '-p fathomdb-engine --features operator test-hooks --test slice58_remediation' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-engine slice58_remediation in:\n%s\n' "$dry_out" >&2
  exit 1
}
for added_target in slice40_reader_page_cache test_hooks_core op_hooks_suite slice30_high_scale_graph_and_ops slice40_parent_chunk_cutover slice65_almost_escape_hunt; do
  grep -q -- "-p fathomdb-engine --features operator test-hooks --test ${added_target}" <<<"$dry_out" || {
    printf 'FAIL [dry-run target]: missing fathomdb-engine %s in:\n%s\n' "$added_target" "$dry_out" >&2
    exit 1
  }
done
grep -q -- '-p fathomdb-sdk --test slice50_0840_parity' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-sdk slice50_0840_parity in:\n%s\n' "$dry_out" >&2
  exit 1
}
if grep -q -- '-p fathomdb-sdk --features' <<<"$dry_out"; then
  printf 'FAIL [dry-run features]: fathomdb-sdk target must not pass engine --features in:\n%s\n' "$dry_out" >&2
  exit 1
fi
grep -q -- '-p fathomdb-mcp --test probe_3b_readonly_coexistence' <<<"$dry_out" || {
  printf 'FAIL [dry-run target]: missing fathomdb-mcp probe_3b_readonly_coexistence in:\n%s\n' "$dry_out" >&2
  exit 1
}
if grep -q -- '-p fathomdb-mcp --features' <<<"$dry_out"; then
  printf 'FAIL [dry-run features]: fathomdb-mcp target must not pass engine --features in:\n%s\n' "$dry_out" >&2
  exit 1
fi
explicit_mcp="$(bash "$SCRIPT" --dry-run --iterations 1 --target fathomdb-mcp:probe_3b_readonly_coexistence)"
grep -q -- '-p fathomdb-mcp --test probe_3b_readonly_coexistence' <<<"$explicit_mcp" || {
  printf 'FAIL [dry-run explicit pkg]: missing fathomdb-mcp:probe_3b_readonly_coexistence resolution in:\n%s\n' "$explicit_mcp" >&2
  exit 1
}
printf 'PASS dry-run prints 2-core taskset concurrency targets for both engine and mcp crates\n'

# Arm 3: --require-taskset fails closed when taskset is unavailable on PATH.
empty_bin="$(mktemp -d)"
trap 'rm -rf "$empty_bin"' EXIT
bash_bin="$(command -v bash)"
uname_bin="$(command -v uname)"
ln -s "$bash_bin" "$empty_bin/bash"
ln -s "$uname_bin" "$empty_bin/uname"
assert_fail_code 1 "fails closed when taskset missing under --require-taskset" \
  env PATH="$empty_bin" bash "$SCRIPT" --dry-run --require-taskset

# Arm 4: live 1-iteration run of the 0.8.32 preemption regression test under 2 cores.
bash "$SCRIPT" --iterations 1 --target slice41_frozen_read_stability \
  --filter concurrent_disjoint_kind_write_and_actuate_zero_drift
printf 'PASS live 1-iteration 2-core run succeeded\n'

# Arm 5: non-matching --filter fails closed (never silently passes with 0 tests).
assert_fail_code 1 "fails closed when --filter executes 0 tests" \
  bash "$SCRIPT" --iterations 1 --target slice41_frozen_read_stability \
    --filter nonexistent_low_core_filter_xyz

# Arm 6: live 1-iteration filtered runs verify all 3 newly added targets compile and execute real tests.
bash "$SCRIPT" --iterations 1 --target slice40_reader_page_cache \
  --filter bundled_sqlite_keeps_a_page_cache_per_connection
bash "$SCRIPT" --iterations 1 --target test_hooks_core \
  --filter batched_write_produces_one_vec0_row_per_node
bash "$SCRIPT" --iterations 1 --target op_hooks_suite \
  --filter ac_040a_dump_profile_returns_stored_identity_and_dimension
printf 'PASS live 1-iteration 2-core runs succeeded for slice40_reader_page_cache, test_hooks_core, and op_hooks_suite\n'
