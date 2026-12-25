#!/usr/bin/env bash
# scripts/release/smoke/smoke-crates-cli.sh — AC-056 crates.io smoke.
#
#   $1 = version (e.g. 0.6.0)
#
# Installs fathomdb-cli from crates.io (NOT from this workspace), creates a
# fresh fixture DB in a tempdir, verifies binary identity, runs both integrity
# commands, and proves the immutable data-plane command leaves the complete
# product file set unchanged. Engine::open creates the DB file lazily, so the
# smoke does not need an init verb.
#
# Per `feedback_release_verification`: green CI + published artifact is NOT
# done. This script is the gate that proves the published crate actually
# installs and runs cleanly on a fresh ubuntu — distinct from the CI build,
# which only proves the workspace tree compiles.
set -euo pipefail

if [ "$#" -ne 1 ]; then
  printf 'usage: %s <version>\n' "$0" >&2
  exit 2
fi
VERSION="$1"
if ! printf '%s' "$VERSION" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$'; then
  printf 'smoke-crates-cli: invalid version "%s" — expected semver MAJOR.MINOR.PATCH[-PRERELEASE]\n' \
    "$VERSION" >&2
  exit 2
fi

max_install_attempts="${FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS:-12}"
if ! [[ "$max_install_attempts" =~ ^[1-9][0-9]*$ ]]; then
  printf 'smoke-crates-cli: FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS must be >= 1 (got "%s")\n' "$max_install_attempts" >&2
  exit 2
fi
retry_delay_secs="${FATHOMDB_SMOKE_CRATES_RETRY_DELAY_SECS:-15}"
if ! [[ "$retry_delay_secs" =~ ^[0-9]+$ ]]; then
  printf 'smoke-crates-cli: FATHOMDB_SMOKE_CRATES_RETRY_DELAY_SECS must be >= 0 (got "%s")\n' "$retry_delay_secs" >&2
  exit 2
fi

WORK="$(mktemp -d)"
smoke_complete=0
cleanup() {
  local status=$? cleanup_status=0
  trap - EXIT
  rm -rf "$WORK" || cleanup_status=$?
  # Bash 3 can enter EXIT with status 0 after a fatal nounset expansion.
  if [ "$status" -eq 0 ]; then
    if [ "$smoke_complete" -ne 1 ]; then status=1; else status=$cleanup_status; fi
  fi
  exit "$status"
}
trap cleanup EXIT

# `cargo install` honors --root for the install prefix; binary lands at
# $WORK/bin/fathomdb. Retry transient crates.io sparse-index propagation skew.
attempt=1
while true; do
  install_exit=0
  cargo install fathomdb-cli --version "=$VERSION" --root "$WORK" --locked > "$WORK/cargo-install.log" 2>&1 || install_exit=$?
  if [ "$install_exit" -eq 0 ]; then
    break
  fi
  if [ "$attempt" -lt "$max_install_attempts" ] \
    && grep -qE 'no matching package named|failed to select a version for the requirement|(status|HTTP/?[0-9.]*)[[:space:]]+404\b|\b404 Not Found\b' "$WORK/cargo-install.log"; then
    printf 'smoke-crates-cli: transient crates.io index propagation skew on attempt %s/%s; retrying in %ss\n' \
      "$attempt" "$max_install_attempts" "$retry_delay_secs" >&2
    attempt=$((attempt + 1))
    if [ "$retry_delay_secs" -gt 0 ]; then
      sleep "$retry_delay_secs"
    fi
    continue
  fi
  cat "$WORK/cargo-install.log" >&2
  exit "$install_exit"
done
VERSION_OUT="$("$WORK/bin/fathomdb" --version)"
if [ "$VERSION_OUT" != "fathomdb $VERSION" ]; then
  printf 'smoke-crates-cli: version mismatch — expected "fathomdb %s", got "%s"\n' \
    "$VERSION" "$VERSION_OUT" >&2
  exit 1
fi

DB="$WORK/smoke.fdb"
OUT="$("$WORK/bin/fathomdb" doctor check-integrity --json "$DB")"
printf '%s\n' "$OUT" | jq -e . >/dev/null

snapshot_product_files() {
  for suffix in '' '.lock' '-wal' '-shm' '-journal'; do
    candidate="${DB}${suffix}"
    if [ -f "$candidate" ]; then
      printf '%s present ' "$suffix"
      sha256sum "$candidate" | cut -d' ' -f1
    else
      printf '%s absent\n' "$suffix"
    fi
  done
}

BEFORE="$(snapshot_product_files)"
SLICE55_OUT="$("$WORK/bin/fathomdb" doctor data-plane-integrity --json "$DB")"
printf '%s\n' "$SLICE55_OUT" | jq -e \
  '.schemaVersion == "fathomdb.doctor.data-plane-integrity.v1" and .status == "clean"' >/dev/null
AFTER="$(snapshot_product_files)"
if [ "$BEFORE" != "$AFTER" ]; then
  printf 'smoke-crates-cli: data-plane inspection changed product files\n' >&2
  exit 1
fi

CATALOG_OUT="$("$WORK/bin/fathomdb" doctor catalog --json "$DB")"
printf '%s\n' "$CATALOG_OUT" | jq -e \
  '.verb == "catalog" and .schema_version == 1 and .exact == true' >/dev/null

METRICS_OUT="$("$WORK/bin/fathomdb" doctor metrics --json "$DB")"
printf '%s\n' "$METRICS_OUT" | jq -e \
  '.verb == "metrics" and .counter_scope == "process_cold_open" and .storage_gauges_available == true and (.status | has("wal_replication_mode") | not)' >/dev/null

MISSING_DB="$WORK/missing.fdb"
missing_exit=0
MISSING_OUT="$("$WORK/bin/fathomdb" doctor catalog --json "$MISSING_DB")" || missing_exit=$?
if [ "$missing_exit" -ne 70 ]; then
  printf 'smoke-crates-cli: missing DB probe expected exit 70, got %s\n' "$missing_exit" >&2
  exit 1
fi
printf '%s\n' "$MISSING_OUT" | jq -e \
  '.status == "error" and .verb == "catalog" and .code == "DatabaseNotFoundError" and .category == "caller" and .is_retryable == false' >/dev/null
for suffix in '' '.lock' '.rlock' '-wal' '-shm' '-journal'; do
  if [ -e "${MISSING_DB}${suffix}" ]; then
    printf 'smoke-crates-cli: missing DB probe created unexpected sidecar %s\n' "${MISSING_DB}${suffix}" >&2
    exit 1
  fi
done

smoke_complete=1
printf 'smoke-crates-cli: ok — fathomdb-cli %s identified; integrity, catalog, metrics, and error envelope verified\n' \
  "$VERSION"
