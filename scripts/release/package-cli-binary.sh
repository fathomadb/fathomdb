#!/usr/bin/env bash
# scripts/release/package-cli-binary.sh — Deterministic 5-target GitHub Release
# packager for prebuilt `fathomdb` CLI archives (.tar.gz / .zip) + .sha256
# sidecars (ADR-0.8.39 #114 §3).
set -euo pipefail

usage() {
  printf 'usage: %s --binary <path> --version <semver> --target <triple> --out-dir <dir>\n' \
    "$(basename "$0")" >&2
}

fail() {
  printf 'package-cli-binary: %s\n' "$1" >&2
  exit 1
}

BINARY=""
VERSION=""
TARGET=""
OUT_DIR=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --binary)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      BINARY="$2"
      shift 2
      ;;
    --version)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      VERSION="$2"
      shift 2
      ;;
    --target)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      TARGET="$2"
      shift 2
      ;;
    --out-dir)
      [ "$#" -ge 2 ] || { usage; exit 2; }
      OUT_DIR="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'package-cli-binary: unknown argument: %s\n' "$1" >&2
      usage
      exit 2
      ;;
  esac
done

if [ -z "$BINARY" ] || [ -z "$VERSION" ] || [ -z "$TARGET" ] || [ -z "$OUT_DIR" ]; then
  usage
  exit 2
fi

if [ ! -f "$BINARY" ] || [ -L "$BINARY" ]; then
  fail "--binary must be a regular non-symlink file: $BINARY"
fi

if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  fail "invalid --version (expected semver MAJOR.MINOR.PATCH[-PRERELEASE]): $VERSION"
fi

EXT="tar.gz"
BIN_NAME="fathomdb"
case "$TARGET" in
  x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu | x86_64-apple-darwin | aarch64-apple-darwin)
    EXT="tar.gz"
    BIN_NAME="fathomdb"
    ;;
  x86_64-pc-windows-msvc)
    EXT="zip"
    BIN_NAME="fathomdb.exe"
    ;;
  *)
    fail "unsupported Tier-1 --target: $TARGET"
    ;;
esac

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
LICENSE_PATH="$REPO_ROOT/src/rust/crates/fathomdb-cli/LICENSE"
README_PATH="$REPO_ROOT/src/rust/crates/fathomdb-cli/README.md"

[ -f "$LICENSE_PATH" ] || fail "missing CLI LICENSE at $LICENSE_PATH"
[ -f "$README_PATH" ] || fail "missing CLI README.md at $README_PATH"

mkdir -p "$OUT_DIR"

ROOT_DIR="fathomdb-${VERSION}-${TARGET}"
ARCHIVE_NAME="${ROOT_DIR}.${EXT}"
ARCHIVE_PATH="${OUT_DIR}/${ARCHIVE_NAME}"
SHA_PATH="${ARCHIVE_PATH}.sha256"

if [ -e "$ARCHIVE_PATH" ] || [ -e "$SHA_PATH" ]; then
  fail "output already exists (clean output path required): $ARCHIVE_PATH"
fi

PYTHON_BIN=""
if command -v python3 >/dev/null 2>&1; then
  PYTHON_BIN="python3"
elif command -v python >/dev/null 2>&1; then
  PYTHON_BIN="python"
else
  fail "python3 is required for deterministic archive packaging"
fi

"$PYTHON_BIN" - "$BINARY" "$LICENSE_PATH" "$README_PATH" "$ROOT_DIR" "$BIN_NAME" "$ARCHIVE_PATH" "$SHA_PATH" <<'PY'
import gzip
import hashlib
import io
from pathlib import Path
import sys
import tarfile
import zipfile

binary_path = Path(sys.argv[1])
license_path = Path(sys.argv[2])
readme_path = Path(sys.argv[3])
root_dir = sys.argv[4]
bin_name = sys.argv[5]
archive_path = Path(sys.argv[6])
sha_path = Path(sys.argv[7])

entries = sorted(
    [
        (f"{root_dir}/{bin_name}", binary_path.read_bytes(), 0o755),
        (f"{root_dir}/LICENSE", license_path.read_bytes(), 0o644),
        (f"{root_dir}/README.md", readme_path.read_bytes(), 0o644),
    ],
    key=lambda item: item[0],
)

if archive_path.name.endswith(".tar.gz"):
    with archive_path.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w", format=tarfile.PAX_FORMAT) as tf:
                dir_info = tarfile.TarInfo(name=root_dir)
                dir_info.type = tarfile.DIRTYPE
                dir_info.mode = 0o755
                dir_info.mtime = 0
                dir_info.uid = 0
                dir_info.gid = 0
                dir_info.uname = ""
                dir_info.gname = ""
                dir_info.pax_headers = {}
                tf.addfile(dir_info)

                for arcname, data, mode in entries:
                    info = tarfile.TarInfo(name=arcname)
                    info.type = tarfile.REGTYPE
                    info.size = len(data)
                    info.mode = mode
                    info.mtime = 0
                    info.uid = 0
                    info.gid = 0
                    info.uname = ""
                    info.gname = ""
                    info.pax_headers = {}
                    tf.addfile(info, io.BytesIO(data))
elif archive_path.name.endswith(".zip"):
    with zipfile.ZipFile(archive_path, mode="w", compression=zipfile.ZIP_DEFLATED) as zf:
        for arcname, data, mode in entries:
            zi = zipfile.ZipInfo(filename=arcname, date_time=(1980, 1, 1, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_DEFLATED
            zi.create_system = 3
            zi.external_attr = (mode & 0xFFFF) << 16
            zf.writestr(zi, data)
else:
    raise SystemExit(f"unsupported archive extension: {archive_path.name}")

digest = hashlib.sha256(archive_path.read_bytes()).hexdigest()
sha_path.write_text(f"{digest}  {archive_path.name}\n", encoding="utf-8")
PY

printf 'package-cli-binary: ok — %s (%s)\n' "$ARCHIVE_PATH" "$(cat "$SHA_PATH")"
