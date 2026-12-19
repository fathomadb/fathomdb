#!/usr/bin/env bash
# Install and run the published Rust SDK in an external consumer.
set -euo pipefail

if [ "$#" -ne 1 ] || ! [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  printf 'usage: %s <semver-version>\n' "$0" >&2
  exit 2
fi
version="$1"
max_install_attempts="${FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS:-12}"
if ! [[ "$max_install_attempts" =~ ^[1-9][0-9]*$ ]]; then
  printf 'smoke-crates-sdk: FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS must be >= 1 (got "%s")\n' "$max_install_attempts" >&2
  exit 2
fi
retry_delay_secs="${FATHOMDB_SMOKE_CRATES_RETRY_DELAY_SECS:-15}"
if ! [[ "$retry_delay_secs" =~ ^[0-9]+$ ]]; then
  printf 'smoke-crates-sdk: FATHOMDB_SMOKE_CRATES_RETRY_DELAY_SECS must be >= 0 (got "%s")\n' "$retry_delay_secs" >&2
  exit 2
fi
work="$(mktemp -d)"
smoke_complete=0
cleanup() {
  local status=$? cleanup_status=0
  trap - EXIT
  rm -rf "$work" || cleanup_status=$?
  # Bash 3 can enter EXIT with status 0 after a fatal nounset expansion.
  if [ "$status" -eq 0 ]; then
    if [ "$smoke_complete" -ne 1 ]; then status=1; else status=$cleanup_status; fi
  fi
  exit "$status"
}
trap cleanup EXIT
mkdir -p "$work/src"
cat > "$work/Cargo.toml" <<EOF
[package]
name = "fathomdb-sdk-registry-smoke"
version = "0.0.0"
edition = "2021"

[dependencies]
fathomdb-sdk = "=$version"
EOF
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/../../.." && pwd)"
golden_fixture_v39="$repo_root/dev/fixtures/golden-0.8.32-schema39.sqlite"
golden_fixture_v40="$repo_root/dev/fixtures/golden-0.8.35-schema40.sqlite"
cp "$script_dir/registry-sdk.rs" "$work/src/main.rs"
(
  cd "$work"
  attempt=1
  while true; do
    gen_exit=0
    cargo generate-lockfile > "$work/cargo-generate-lockfile.log" 2>&1 || gen_exit=$?
    if [ "$gen_exit" -eq 0 ]; then
      break
    fi
    if [ "$attempt" -lt "$max_install_attempts" ] \
      && grep -qE 'no matching package named|failed to select a version for the requirement|(status|HTTP/?[0-9.]*)[[:space:]]+404\b|\b404 Not Found\b' "$work/cargo-generate-lockfile.log"; then
      printf 'smoke-crates-sdk: transient crates.io index propagation skew on attempt %s/%s; retrying in %ss\n' \
        "$attempt" "$max_install_attempts" "$retry_delay_secs" >&2
      rm -f Cargo.lock
      attempt=$((attempt + 1))
      if [ "$retry_delay_secs" -gt 0 ]; then
        sleep "$retry_delay_secs"
      fi
      continue
    fi
    cat "$work/cargo-generate-lockfile.log" >&2
    exit "$gen_exit"
  done
  cargo build --locked --quiet --target-dir "$work/target"
  consumer="$work/target/debug/fathomdb-sdk-registry-smoke"
  if [ -f "$golden_fixture_v39" ]; then
    "$consumer" "$work/smoke.sqlite" write "--migrate-fixture=$golden_fixture_v39"
  else
    "$consumer" "$work/smoke.sqlite" write
  fi
  if [ -f "$golden_fixture_v40" ]; then
    "$consumer" "$work/smoke.sqlite" reopen "--migrate-fixture=$golden_fixture_v40"
  else
    "$consumer" "$work/smoke.sqlite" reopen
  fi
)
smoke_complete=1
printf 'smoke-crates-sdk: ok — fathomdb-sdk %s resolved from crates.io; independent write and reopen processes exited cleanly\n' "$version"
