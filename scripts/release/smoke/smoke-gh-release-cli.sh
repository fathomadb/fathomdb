#!/usr/bin/env bash
# scripts/release/smoke/smoke-gh-release-cli.sh — Verify a sealed GitHub Release
# fathomdb CLI binary archive (.tar.gz or .zip + .sha256) offline:
#   1. Single-line SHA-256 verification before extraction
#   2. Safe archive extraction (no symlinks/hardlinks/devices/absolute/traversal)
#   3. Exact layout under fathomdb-<version>-<target>/ (binary + LICENSE + README.md)
#   4. Linux glibc floor enforcement (GLIBC_FLOOR from glibc-floor-contract.sh)
#   5. Runtime checks: --version (CRLF-stripped), --help, zero-network
#      doctor platform --json (schema_version + default_embedder_compiled == true),
#      and check-integrity + immutable data-plane-integrity on a disposable DB.
set -euo pipefail

usage() {
  printf 'usage: %s --archive <path> --sha256 <path> --version <semver>\n' \
    "$(basename "$0")" >&2
}

fail() {
  printf 'smoke-gh-release-cli: %s\n' "$1" >&2
  exit 1
}

ARCHIVE=""
SHA_FILE=""
VERSION=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --archive)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      ARCHIVE="$2"
      shift 2
      ;;
    --sha256)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      SHA_FILE="$2"
      shift 2
      ;;
    --version)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      VERSION="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'smoke-gh-release-cli: unknown argument: %s\n' "$1" >&2
      usage
      exit 2
      ;;
  esac
done

if [ -z "$ARCHIVE" ] || [ -z "$SHA_FILE" ] || [ -z "$VERSION" ]; then
  usage
  exit 2
fi
if [ ! -f "$ARCHIVE" ] || [ ! -f "$SHA_FILE" ]; then
  fail "archive or sha256 file missing"
fi
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  fail "invalid --version: $VERSION"
fi

PYTHON_BIN=""
if command -v python3 >/dev/null 2>&1; then
  PYTHON_BIN="python3"
elif command -v python >/dev/null 2>&1; then
  PYTHON_BIN="python"
else
  fail "python3 is required for smoke verification"
fi

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
WORK="$(mktemp -d)"
smoke_complete=0
cleanup() {
  local status=$? cleanup_status=0
  trap - EXIT
  rm -rf "$WORK" || cleanup_status=$?
  if [ "$status" -eq 0 ]; then
    if [ "$smoke_complete" -ne 1 ]; then status=1; else status=$cleanup_status; fi
  fi
  exit "$status"
}
trap cleanup EXIT

EXTRACT_DIR="$WORK/extracted"
mkdir -p "$EXTRACT_DIR"

CLI_BIN="$("$PYTHON_BIN" - "$ARCHIVE" "$SHA_FILE" "$EXTRACT_DIR" "$VERSION" <<'PY'
import hashlib
from pathlib import Path, PurePosixPath
import re
import stat
import sys
import tarfile
import zipfile

archive = Path(sys.argv[1]).resolve()
sha_file = Path(sys.argv[2]).resolve()
extract_dir = Path(sys.argv[3]).resolve()
version = sys.argv[4]

# 1. Verify exact single-line LF `<64-lowercase-hex>  <basename>\n` and SHA-256.
raw_sha = sha_file.read_bytes().decode("utf-8")
if not raw_sha.endswith("\n") or "\r" in raw_sha or raw_sha.count("\n") != 1:
    raise SystemExit(f"sha256 sidecar must be a single LF-terminated line without CR: {raw_sha!r}")
line = raw_sha[:-1]
match = re.fullmatch(r"([0-9a-f]{64})  (.+)", line)
if match is None or match.group(2) != archive.name:
    raise SystemExit(f"unexpected sha256 line format: {line!r}")
actual = hashlib.sha256(archive.read_bytes()).hexdigest()
if actual != match.group(1):
    raise SystemExit(f"sha256 mismatch: expected {match.group(1)}, got {actual}")

UNIX_TARGETS = frozenset({
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
})
WINDOWS_TARGETS = frozenset({
    "x86_64-pc-windows-msvc",
})

expected_prefix = f"fathomdb-{version}-"
if archive.name.endswith(".tar.gz"):
    expected_root = archive.name[:-len(".tar.gz")]
    expected_bin = "fathomdb"
    allowed_targets = UNIX_TARGETS
elif archive.name.endswith(".zip"):
    expected_root = archive.name[:-len(".zip")]
    expected_bin = "fathomdb.exe"
    allowed_targets = WINDOWS_TARGETS
else:
    raise SystemExit(f"unsupported archive format: {archive.name}")

if not expected_root.startswith(expected_prefix):
    raise SystemExit(
        f"archive root {expected_root!r} does not match expected prefix {expected_prefix!r}"
    )
target_triple = expected_root[len(expected_prefix):]
if target_triple not in allowed_targets:
    raise SystemExit(
        f"unsupported archive target triple {target_triple!r} for {archive.name}"
    )

def validate_rel_path(member_name: str) -> tuple[str, Path]:
    if not member_name or member_name.startswith("/") or member_name.startswith("\\"):
        raise SystemExit(f"unsafe archive member (absolute path): {member_name!r}")
    if "\\" in member_name:
        raise SystemExit(f"unsafe archive member (backslash): {member_name!r}")
    posix = PurePosixPath(member_name)
    if posix.is_absolute() or ".." in posix.parts:
        raise SystemExit(f"unsafe archive member (path traversal): {member_name!r}")
    if any(":" in part for part in posix.parts):
        raise SystemExit(f"unsafe archive member (drive/colon): {member_name!r}")
    dest = (extract_dir / Path(*posix.parts)).resolve()
    try:
        dest.relative_to(extract_dir)
    except ValueError:
        raise SystemExit(f"unsafe archive member (escapes extract dir): {member_name!r}")
    return posix.as_posix(), dest

# 2. Safe extraction (reject symlinks, hardlinks, devices, sockets, fifos,
#    absolute/traversal paths, and duplicate member names).
seen_members: set[str] = set()
if archive.name.endswith(".tar.gz"):
    with tarfile.open(archive, "r:gz") as tf:
        for member in tf.getmembers():
            norm_name, dest = validate_rel_path(member.name)
            if norm_name in seen_members:
                raise SystemExit(f"duplicate archive member: {member.name!r}")
            seen_members.add(norm_name)
            if member.issym() or member.islnk() or member.isdev() or member.isfifo():
                raise SystemExit(f"unsafe archive member (non-regular link/device): {member.name!r}")
            if member.isdir():
                dest.mkdir(parents=True, exist_ok=True)
            elif member.isfile():
                dest.parent.mkdir(parents=True, exist_ok=True)
                src = tf.extractfile(member)
                if src is None:
                    raise SystemExit(f"unable to read archive member: {member.name!r}")
                dest.write_bytes(src.read())
                if member.mode & 0o111:
                    dest.chmod(0o755)
            else:
                raise SystemExit(f"unsafe archive member (unsupported type): {member.name!r}")
else:
    with zipfile.ZipFile(archive, "r") as zf:
        for info in zf.infolist():
            norm_name, dest = validate_rel_path(info.filename)
            if norm_name in seen_members:
                raise SystemExit(f"duplicate archive member: {info.filename!r}")
            seen_members.add(norm_name)
            unix_mode = info.external_attr >> 16
            file_type = stat.S_IFMT(unix_mode)
            if file_type not in (0, stat.S_IFREG, stat.S_IFDIR):
                raise SystemExit(
                    f"unsafe archive member (disallowed unix mode {oct(unix_mode)}): {info.filename!r}"
                )
            if info.is_dir():
                dest.mkdir(parents=True, exist_ok=True)
            else:
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(zf.read(info))
                if unix_mode & 0o111:
                    dest.chmod(0o755)

# 3. Validate expected single top-level directory `fathomdb-<version>-<target>/`
#    with exact 3-file layout (binary + LICENSE + README.md).
top_entries = sorted(p.name for p in extract_dir.iterdir())
if top_entries != [expected_root]:
    raise SystemExit(f"expected single top-level dir [{expected_root!r}], got {top_entries!r}")

root_path = extract_dir / expected_root
expected_files = sorted((expected_bin, "LICENSE", "README.md"))
actual_files = sorted(p.name for p in root_path.iterdir())
if actual_files != expected_files:
    raise SystemExit(
        f"unexpected archive root layout: expected {expected_files!r}, got {actual_files!r}"
    )
for required in expected_files:
    candidate = root_path / required
    if not candidate.is_file() or candidate.is_symlink():
        raise SystemExit(f"missing required regular archive member: {expected_root}/{required}")

print(str(root_path / expected_bin))
PY
)"

chmod +x "$CLI_BIN" 2>/dev/null || true

# 4. On Linux, enforce declared glibc floor (2.28).
host_os="$(uname -s)"
if [ "$host_os" = "Linux" ]; then
  # shellcheck source=/dev/null
  . "$REPO_ROOT/scripts/release/glibc-floor-contract.sh"
  bash "$REPO_ROOT/scripts/check-glibc-floor.sh" --floor "$GLIBC_FLOOR" "$CLI_BIN"
fi

# 5. Execute --version (CRLF stripped) and assert exact version match.
VERSION_OUT="$("$CLI_BIN" --version | tr -d '\r')"
if [ "$VERSION_OUT" != "fathomdb $VERSION" ]; then
  fail "version mismatch — expected 'fathomdb $VERSION', got '$VERSION_OUT'"
fi

# 6. Execute --help.
"$CLI_BIN" --help >/dev/null

# 7. Zero-network compile-time witness via `doctor platform --json`.
PLATFORM_OUT="$("$CLI_BIN" doctor platform --json)"
"$PYTHON_BIN" - "$PLATFORM_OUT" <<'PY'
import json
import sys

data = json.loads(sys.argv[1])
if data.get("schema_version") != "fathomdb.doctor.platform.v1":
    raise SystemExit(f"unexpected doctor platform schema_version: {data!r}")
if data.get("default_embedder_compiled") is not True:
    raise SystemExit(
        f"expected default_embedder_compiled=true in release CLI binary, got: {data!r}"
    )
PY

# 8. Disposable DB integrity + zero-mutation data-plane-integrity check.
DB="$WORK/smoke.fdb"
CHECK_OUT="$("$CLI_BIN" doctor check-integrity --json "$DB")"
"$PYTHON_BIN" - "$CHECK_OUT" <<'PY'
import json
import sys

data = json.loads(sys.argv[1])
if data.get("verb") != "check-integrity":
    raise SystemExit(f"unexpected check-integrity verb: {data!r}")
PY

snapshot_product_files() {
  "$PYTHON_BIN" - "$DB" <<'PY'
import hashlib
from pathlib import Path
import sys

base = sys.argv[1]
for suffix in ("", ".lock", ".rlock", "-wal", "-shm", "-journal"):
    candidate = Path(f"{base}{suffix}")
    if candidate.is_file():
        digest = hashlib.sha256(candidate.read_bytes()).hexdigest()
        print(f"{suffix} present {digest}")
    else:
        print(f"{suffix} absent")
PY
}

BEFORE="$(snapshot_product_files)"
DPI_OUT="$("$CLI_BIN" doctor data-plane-integrity --json "$DB")"
"$PYTHON_BIN" - "$DPI_OUT" <<'PY'
import json
import sys

data = json.loads(sys.argv[1])
if data.get("schemaVersion") != "fathomdb.doctor.data-plane-integrity.v1":
    raise SystemExit(f"unexpected data-plane-integrity schemaVersion: {data!r}")
if data.get("status") != "clean":
    raise SystemExit(f"expected data-plane-integrity status='clean', got: {data!r}")
PY
AFTER="$(snapshot_product_files)"
if [ "$BEFORE" != "$AFTER" ]; then
  fail "data-plane-integrity changed product files"
fi

# 9. Read-only operator inspection verbs (`doctor catalog`, `doctor metrics`)
#    and missing-DB structured error probe (after data-plane-integrity's snapshot).
CATALOG_OUT="$("$CLI_BIN" doctor catalog --json "$DB")"
"$PYTHON_BIN" - "$CATALOG_OUT" <<'PY'
import json
import sys

data = json.loads(sys.argv[1])
if data.get("verb") != "catalog" or data.get("schema_version") != 1 or data.get("exact") is not True:
    raise SystemExit(f"unexpected doctor catalog output: {data!r}")
PY

METRICS_OUT="$("$CLI_BIN" doctor metrics --json "$DB")"
"$PYTHON_BIN" - "$METRICS_OUT" <<'PY'
import json
import sys

data = json.loads(sys.argv[1])
if data.get("verb") != "metrics" or data.get("counter_scope") != "process_cold_open":
    raise SystemExit(f"unexpected doctor metrics header: {data!r}")
if data.get("storage_gauges_available") is not True:
    raise SystemExit(f"expected storage_gauges_available=true, got: {data!r}")
status = data.get("status")
if not isinstance(status, dict) or "wal_replication_mode" in status:
    raise SystemExit(f"unexpected doctor metrics status object: {status!r}")
PY

MISSING_DB="$WORK/missing.fdb"
missing_exit=0
MISSING_OUT="$("$CLI_BIN" doctor catalog --json "$MISSING_DB")" || missing_exit=$?
if [ "$missing_exit" -ne 70 ]; then
  fail "missing-DB probe expected exit 70, got $missing_exit"
fi
"$PYTHON_BIN" - "$MISSING_OUT" "$MISSING_DB" <<'PY'
import json
from pathlib import Path
import sys

data = json.loads(sys.argv[1])
missing_base = sys.argv[2]
if data.get("status") != "error" or data.get("verb") != "catalog" or data.get("code") != "DatabaseNotFoundError":
    raise SystemExit(f"unexpected missing-DB error envelope: {data!r}")
if data.get("category") != "caller":
    raise SystemExit(f"expected missing-DB category='caller', got: {data!r}")
if data.get("is_retryable") is not False:
    raise SystemExit(f"expected missing-DB is_retryable=false, got: {data!r}")
for suffix in ("", ".lock", ".rlock", "-wal", "-shm", "-journal"):
    candidate = Path(f"{missing_base}{suffix}")
    if candidate.exists() or candidate.is_symlink():
        raise SystemExit(f"missing-DB probe created unexpected sidecar: {candidate}")
PY

smoke_complete=1
printf 'smoke-gh-release-cli: ok — %s verified (default_embedder_compiled=true, integrity/catalog/metrics/errors clean)\n' \
  "$(basename "$ARCHIVE")"
