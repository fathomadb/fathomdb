#!/usr/bin/env bash
# Slice 45 Item 6: Stateful client-app lifecycle soak across CLI, Rust SDK,
# fathomdb-mcp stdio JSON-RPC, fathomdb-inspector OwnedWorker, and optional
# Python SDK restarts.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
cd "$REPO_ROOT"

MODE="smoke"
for arg in "$@"; do
  case "$arg" in
    --smoke) MODE="smoke" ;;
    --soak) MODE="soak" ;;
    *)
      printf 'Usage: %s [--smoke|--soak]\n' "$0" >&2
      exit 2
      ;;
  esac
done

ITERATIONS=2
if [ "$MODE" = "soak" ]; then
  ITERATIONS=12
fi

TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target/slice45-lifecycle}"
GOLDEN_V39="$REPO_ROOT/dev/fixtures/golden-0.8.32-schema39.sqlite"
if [ ! -f "$GOLDEN_V39" ]; then
  printf 'FAIL: missing golden fixture %s\n' "$GOLDEN_V39" >&2
  exit 1
fi

HOST_OS="$(uname -s)"

build_all() {
  local -a build_args=(
    cargo build --locked
    -p fathomdb-cli --bin fathomdb
    -p fathomdb-sdk --example slice45_lifecycle_helper
    -p fathomdb-mcp --bin fathomdb-mcp
  )
  if [ "$HOST_OS" = "Linux" ]; then
    build_args+=(
      -p fathomdb-inspector --bin fathomdb-inspector --example slice45_inspector_helper
    )
  fi
  CARGO_TARGET_DIR="$TARGET_DIR" "${build_args[@]}"
}

build_all

CLI_BIN="${FATHOMDB_CLI_BIN:-$TARGET_DIR/debug/fathomdb}"
SDK_HELPER="${FATHOMDB_SDK_HELPER_BIN:-$TARGET_DIR/debug/examples/slice45_lifecycle_helper}"
MCP_BIN="${FATHOMDB_MCP_BIN:-$TARGET_DIR/debug/fathomdb-mcp}"
INSPECTOR_BIN="${FATHOMDB_INSPECTOR_BIN:-$TARGET_DIR/debug/fathomdb-inspector}"
INSPECTOR_HELPER="${FATHOMDB_INSPECTOR_HELPER_BIN:-$TARGET_DIR/debug/examples/slice45_inspector_helper}"

for req in "$CLI_BIN" "$SDK_HELPER" "$MCP_BIN"; do
  if [ ! -x "$req" ]; then
    printf 'FAIL: missing executable %s\n' "$req" >&2
    exit 1
  fi
done
if [ "$HOST_OS" = "Linux" ]; then
  for req in "$INSPECTOR_BIN" "$INSPECTOR_HELPER"; do
    if [ ! -x "$req" ]; then
      printf 'FAIL: missing Linux inspector executable %s\n' "$req" >&2
      exit 1
    fi
  done
fi

TMPROOT="$(mktemp -d)"
cleanup() {
  case "$TMPROOT" in
    "${TMPDIR:-/tmp}"/*|/tmp/*) rm -rf "$TMPROOT" ;;
  esac
}
trap cleanup EXIT

MIGRATE_DB="$TMPROOT/migrate_v39.sqlite"
cp "$GOLDEN_V39" "$MIGRATE_DB"
MIGRATE_BACKUP_DIR="$TMPROOT/migrate-backups"
mkdir -p "$MIGRATE_BACKUP_DIR"

# 1. Initial CLI migrate (39 -> 40)
"$CLI_BIN" migrate --backup-dir "$MIGRATE_BACKUP_DIR" --json "$MIGRATE_DB" >/dev/null
"$CLI_BIN" doctor check-integrity --full --json "$MIGRATE_DB" >/dev/null

# Fresh Schema-40 DB for the export/import/SDK/MCP/Inspector restart loop
# (golden-0.8.32-schema39.sqlite carries a queued erasure request that export refuses).
ACTIVE_DB="$TMPROOT/active.sqlite"

PYTHON_BIN="python3"
if [ -x "$REPO_ROOT/.venv/bin/python" ]; then
  PYTHON_BIN="$REPO_ROOT/.venv/bin/python"
fi

HAVE_PYTHON_SDK=0
if "$PYTHON_BIN" -c 'import fathomdb' >/dev/null 2>&1; then
  HAVE_PYTHON_SDK=1
fi

run_mcp_roundtrip() {
  local db_path="$1"
  local cfg_path="$2"
  printf '{"stores":{"main":{"path":"%s"}}}\n' "$db_path" >"$cfg_path"
  "$PYTHON_BIN" - "$MCP_BIN" "$cfg_path" <<'PY'
import json
import subprocess
import sys

mcp_bin, cfg_path = sys.argv[1], sys.argv[2]
proc = subprocess.Popen(
    [mcp_bin, "--config", cfg_path],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    text=True,
)
assert proc.stdin is not None and proc.stdout is not None
msgs = [
    {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "slice45-soak", "version": "0.1.0"},
        },
    },
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    {
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {"name": "list_stores", "arguments": {}},
    },
    {
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": {"name": "orient", "arguments": {"store": "main"}},
    },
]
payload = "".join(json.dumps(m) + "\n" for m in msgs)
out, err = proc.communicate(input=payload, timeout=30)
assert proc.returncode == 0, f"fathomdb-mcp exited {proc.returncode}: {err}"
lines = [json.loads(line) for line in out.splitlines() if line.strip()]
ids = {item.get("id"): item for item in lines if "id" in item}
assert 1 in ids and "result" in ids[1], f"missing initialize result: {lines}"
assert 2 in ids and "result" in ids[2], f"missing tools/list result: {lines}"
assert 3 in ids and "result" in ids[3], f"missing list_stores result: {lines}"
assert 4 in ids and "result" in ids[4], f"missing orient result: {lines}"
assert not ids[4]["result"].get("isError", False), f"orient returned error: {ids[4]}"
PY
}

for iter in $(seq 1 "$ITERATIONS"); do
  iter_dir="$TMPROOT/iter-$iter"
  mkdir -p "$iter_dir"

  # 2. Rust SDK helper (open, write/embed, search, compact, backup, close)
  "$SDK_HELPER" "$ACTIVE_DB" "$iter_dir/sdk-backup.sqlite" "$iter"

  # 3. CLI export -> import -> doctor check-integrity
  "$CLI_BIN" export --out "$iter_dir/export.tar" --json "$ACTIVE_DB" >/dev/null
  "$CLI_BIN" import --in "$iter_dir/export.tar" --json "$iter_dir/reimported.sqlite" >/dev/null
  "$CLI_BIN" doctor check-integrity --full --json "$iter_dir/reimported.sqlite" >/dev/null

  # 4. fathomdb-mcp stdio JSON-RPC roundtrip
  run_mcp_roundtrip "$iter_dir/reimported.sqlite" "$iter_dir/mcp.json"

  # 5. fathomdb-inspector OwnedWorker::spawn + catalog + close (Linux)
  if [ "$HOST_OS" = "Linux" ]; then
    "$INSPECTOR_HELPER" "$INSPECTOR_BIN" "$iter_dir/reimported.sqlite"
  fi

  # 6. Optional Python SDK leg (only when fathomdb is already importable)
  if [ "$HAVE_PYTHON_SDK" -eq 1 ]; then
    "$PYTHON_BIN" - "$iter_dir/reimported.sqlite" <<'PY'
import sys
import fathomdb

db_path = sys.argv[1]
eng = fathomdb.Engine.open(db_path)
hits = eng.search("alpha", limit=3)
assert len(hits.results) >= 1, "expected Python SDK search hits"
eng.close()
PY
  fi

  # Rotate active DB to the reimported DB for the next restart cycle.
  ACTIVE_DB="$iter_dir/reimported.sqlite"
done

printf 'PASS  Slice 45 lifecycle soak (%s, iterations=%d, python_sdk=%d)\n' \
  "$MODE" "$ITERATIONS" "$HAVE_PYTHON_SDK"
