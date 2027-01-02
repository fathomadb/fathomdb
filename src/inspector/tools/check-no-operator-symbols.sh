#!/usr/bin/env bash
# AC-IS30-01 (D-IS-03): Verify standalone unstripped `fathomdb-inspector` binary
# links read-only `integrity-check` symbols (`check_integrity_bounded_on_connection`)
# and contains ZERO `fathomdb-engine/operator`-only recovery/admin symbols.
#
# Usage: check-no-operator-symbols.sh PATH_TO_UNSTRIPPED_BINARY
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 PATH_TO_UNSTRIPPED_BINARY" >&2
  exit 2
fi

bin="$1"
if [[ ! -f "$bin" ]]; then
  echo "FAIL: binary not found: $bin" >&2
  exit 1
fi

command -v nm >/dev/null || { echo "FAIL: nm is required" >&2; exit 2; }

syms="$(nm -C "$bin")"
if [[ -z "$syms" ]]; then
  echo "FAIL: nm returned an empty symbol table for $bin (binary may be stripped)" >&2
  exit 1
fi

# Positive guard: assert non-empty unstripped table containing the read-only integrity-check symbol.
if ! grep -Fq "check_integrity_bounded_on_connection" <<<"$syms"; then
  echo "FAIL: expected read-only symbol check_integrity_bounded_on_connection not found in $bin (binary may be stripped or missing integrity-check)" >&2
  exit 1
fi

# Negative guard: assert ZERO operator-only recovery/admin symbols are linked.
forbidden=(
  "excise_source"
  "rebuild_"
  "recover_truncate_wal"
  "truncate_wal"
  "truncate_all_row_projections"
  "open_for_recovery"
  "open_exclusive"
  "safe_export"
  "compact_offline"
  "recompute_mean"
  "inspect_data_plane_integrity"
  "pending_erasures"
  "migrate_to_current"
  "dump_"
  "trace_source_ref"
)

failed=0
for pat in "${forbidden[@]}"; do
  matches="$(grep -F "$pat" <<<"$syms" | grep -F "fathomdb_engine::" || true)"
  if [[ -n "$matches" ]]; then
    echo "FAIL: forbidden operator-only symbol matching '$pat' found in $bin:" >&2
    head -n 5 <<<"$matches" >&2
    failed=1
  fi
done

if [[ "$failed" -ne 0 ]]; then
  exit 1
fi

echo "ok    check-no-operator-symbols: $bin contains check_integrity_bounded_on_connection and 0 forbidden operator symbols"
