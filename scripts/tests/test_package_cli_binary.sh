#!/usr/bin/env bash
# scripts/tests/test_package_cli_binary.sh — Unit tests for deterministic
# 5-target GitHub Release CLI binary packaging (package-cli-binary.sh) and
# offline release smoke verification (smoke-gh-release-cli.sh).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
PACKAGER="$REPO_ROOT/scripts/release/package-cli-binary.sh"
SMOKE="$REPO_ROOT/scripts/release/smoke/smoke-gh-release-cli.sh"

FAILED=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1" >&2; FAILED=$((FAILED + 1)); }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [ ! -f "$PACKAGER" ]; then
  fail "missing packager script: $PACKAGER"
fi
if [ ! -f "$SMOKE" ]; then
  fail "missing smoke script: $SMOKE"
fi
if [ "$FAILED" -gt 0 ]; then
  exit 1
fi

# Create a tiny executable stub binary supporting --version, --help,
# doctor platform --json, doctor check-integrity --json, and immutable
# doctor data-plane-integrity --json.
make_stub_binary() {
  local path="$1" version_line="$2" embedder_flag="$3" mutate_db="${4:-0}"
  cat >"$path" <<EOF
#!/usr/bin/env bash
set -euo pipefail
case "\${1:-}" in
  --version)
    printf '${version_line}'
    ;;
  --help)
    printf 'fathomdb stub help\\n'
    ;;
  doctor)
    case "\${2:-}" in
      platform)
        printf '{"schema_version":"fathomdb.doctor.platform.v1","platform_class":"non_aarch64","tegra_family":false,"sbsa_capable":false,"l4t_release":null,"reason":null,"default_embedder_compiled":${embedder_flag}}\\n'
        ;;
      check-integrity)
        db="\${4:-}"
        [ -n "\$db" ] && printf 'stub-db\\n' >"\$db"
        printf '{"verb":"check-integrity","status":"ok"}\\n'
        ;;
      data-plane-integrity)
        db="\${4:-}"
        if [ "${mutate_db}" = "1" ] && [ -n "\$db" ]; then
          printf 'mutated\\n' >>"\$db"
        fi
        printf '{"schemaVersion":"fathomdb.doctor.data-plane-integrity.v1","status":"clean"}\\n'
        ;;
      *)
        exit 2
        ;;
    esac
    ;;
  *)
    exit 2
    ;;
esac
EOF
  chmod 0755 "$path"
}

STUB_GOOD="$WORK/fathomdb-stub-good"
make_stub_binary "$STUB_GOOD" 'fathomdb 0.8.39\n' 'true'
STUB_CRLF="$WORK/fathomdb-stub-crlf"
make_stub_binary "$STUB_CRLF" 'fathomdb 0.8.39\r\n' 'true'
STUB_WRONG_VER="$WORK/fathomdb-stub-wrong-ver"
make_stub_binary "$STUB_WRONG_VER" 'fathomdb 0.8.38\n' 'true'
STUB_NO_EMBEDDER="$WORK/fathomdb-stub-no-embedder"
make_stub_binary "$STUB_NO_EMBEDDER" 'fathomdb 0.8.39\n' 'false'
STUB_MUTATES_DB="$WORK/fathomdb-stub-mutates"
make_stub_binary "$STUB_MUTATES_DB" 'fathomdb 0.8.39\n' 'true' '1'

# 1. All 5 Tier-1 target filenames, extensions, archive members & .sha256 format.
TARGETS=(
  "x86_64-unknown-linux-gnu:tar.gz:fathomdb"
  "aarch64-unknown-linux-gnu:tar.gz:fathomdb"
  "x86_64-apple-darwin:tar.gz:fathomdb"
  "aarch64-apple-darwin:tar.gz:fathomdb"
  "x86_64-pc-windows-msvc:zip:fathomdb.exe"
)

for entry in "${TARGETS[@]}"; do
  IFS=':' read -r target ext bin_name <<<"$entry"
  out_dir="$WORK/out-$target"
  mkdir -p "$out_dir"
  if bash "$PACKAGER" --binary "$STUB_GOOD" --version 0.8.39 --target "$target" --out-dir "$out_dir"; then
    archive="$out_dir/fathomdb-0.8.39-${target}.${ext}"
    sha_file="${archive}.sha256"
    if [ -f "$archive" ] && [ -f "$sha_file" ]; then
      python3 - "$archive" "$sha_file" "fathomdb-0.8.39-${target}" "$bin_name" <<'PY'
import hashlib, re, sys, tarfile, zipfile
from pathlib import Path

archive = Path(sys.argv[1])
sha_file = Path(sys.argv[2])
root_dir = sys.argv[3]
bin_name = sys.argv[4]

raw = sha_file.read_text(encoding="utf-8")
assert raw.endswith("\n"), f"sha256 file must end with newline: {raw!r}"
lines = raw.splitlines()
assert len(lines) == 1, f"expected 1 line, got {len(lines)}"
m = re.fullmatch(r"([0-9a-f]{64})  (.+)", lines[0])
assert m is not None, f"bad sha256 line: {lines[0]!r}"
assert m.group(2) == archive.name, f"basename mismatch: {m.group(2)!r} != {archive.name!r}"
actual = hashlib.sha256(archive.read_bytes()).hexdigest()
assert m.group(1) == actual, f"digest mismatch: {m.group(1)} != {actual}"

expected_members = sorted([
    f"{root_dir}/{bin_name}",
    f"{root_dir}/LICENSE",
    f"{root_dir}/README.md",
])
if archive.name.endswith(".tar.gz"):
    with tarfile.open(archive, "r:gz") as tf:
        names = sorted(m.name for m in tf.getmembers() if m.isfile())
        assert names == expected_members, f"tar members {names} != {expected_members}"
        for member in tf.getmembers():
            assert member.uid == 0 and member.gid == 0 and member.mtime == 0
else:
    with zipfile.ZipFile(archive, "r") as zf:
        names = sorted(info.filename for info in zf.infolist() if not info.is_dir())
        assert names == expected_members, f"zip members {names} != {expected_members}"
        for info in zf.infolist():
            assert info.date_time == (1980, 1, 1, 0, 0, 0)
PY
      pass "packaged $target -> $(basename "$archive") + single-line .sha256 + exact members"
    else
      fail "packager did not emit expected archive/sha256 for $target"
    fi
  else
    fail "packager failed for valid target $target"
  fi
done

# 2. Determinism: two independent runs produce byte-identical archives & SHA-256.
for det_target in x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
  det1="$WORK/det1-$det_target"
  det2="$WORK/det2-$det_target"
  mkdir -p "$det1" "$det2"
  bash "$PACKAGER" --binary "$STUB_GOOD" --version 0.8.39 --target "$det_target" --out-dir "$det1"
  bash "$PACKAGER" --binary "$STUB_GOOD" --version 0.8.39 --target "$det_target" --out-dir "$det2"
  ext="tar.gz"
  [ "$det_target" = "x86_64-pc-windows-msvc" ] && ext="zip"
  if cmp -s "$det1/fathomdb-0.8.39-${det_target}.${ext}" "$det2/fathomdb-0.8.39-${det_target}.${ext}" \
    && cmp -s "$det1/fathomdb-0.8.39-${det_target}.${ext}.sha256" "$det2/fathomdb-0.8.39-${det_target}.${ext}.sha256"; then
    pass "packager is byte-for-byte deterministic for $det_target (.$ext)"
  else
    fail "packager output differed across runs for $det_target"
  fi
done

# 3. Packager input-validation failures (fail closed).
expect_packager_fail() {
  local label="$1"
  shift
  set +e
  bash "$PACKAGER" "$@" >/dev/null 2>&1
  local rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then
    pass "$label (exit $rc)"
  else
    fail "$label unexpectedly succeeded"
  fi
}

ln -s "$STUB_GOOD" "$WORK/symlink-bin"
mkdir -p "$WORK/bad-out"
expect_packager_fail "rejects symlink --binary" \
  --binary "$WORK/symlink-bin" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/bad-out"
expect_packager_fail "rejects v-prefixed --version" \
  --binary "$STUB_GOOD" --version v0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/bad-out"
expect_packager_fail "rejects malformed --version" \
  --binary "$STUB_GOOD" --version 0.8 --target x86_64-unknown-linux-gnu --out-dir "$WORK/bad-out"
expect_packager_fail "rejects unknown --target" \
  --binary "$STUB_GOOD" --version 0.8.39 --target x86_64-unknown-linux-musl --out-dir "$WORK/bad-out"
expect_packager_fail "rejects occupied output path" \
  --binary "$STUB_GOOD" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/out-x86_64-unknown-linux-gnu"

# 4. Smoke positive runs: Unix LF and Windows CRLF --version output.
if bash "$SMOKE" \
  --archive "$WORK/out-x86_64-unknown-linux-gnu/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/out-x86_64-unknown-linux-gnu/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39; then
  pass "smoke passes valid tar.gz archive with default_embedder_compiled=true"
else
  fail "smoke rejected valid tar.gz archive"
fi

mkdir -p "$WORK/out-crlf"
bash "$PACKAGER" --binary "$STUB_CRLF" --version 0.8.39 --target x86_64-pc-windows-msvc --out-dir "$WORK/out-crlf"
if bash "$SMOKE" \
  --archive "$WORK/out-crlf/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip" \
  --sha256 "$WORK/out-crlf/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip.sha256" \
  --version 0.8.39; then
  pass "smoke passes zip archive and strips CRLF from --version"
else
  fail "smoke failed on zip archive with CRLF --version"
fi

# 5. Smoke negative controls (tamper, traversal, symlink member, version mismatch,
#    default_embedder_compiled=false, DB mutation).
expect_smoke_fail() {
  local label="$1" expected_msg="$2"
  shift 2
  set +e
  local out
  out="$(bash "$SMOKE" "$@" 2>&1)"
  local rc=$?
  set -e
  if [ "$rc" -ne 0 ] && grep -Fq "$expected_msg" <<<"$out"; then
    pass "$label"
  else
    fail "$label (exit=$rc, expected '$expected_msg'): $out"
  fi
}

# 5a. Tampered archive bytes.
mkdir -p "$WORK/tamper"
cp "$WORK/out-x86_64-unknown-linux-gnu/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" "$WORK/tamper/"
cp "$WORK/out-x86_64-unknown-linux-gnu/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" "$WORK/tamper/"
printf 'tamper' >>"$WORK/tamper/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz"
expect_smoke_fail "smoke rejects tampered archive bytes" "sha256 mismatch" \
  --archive "$WORK/tamper/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tamper/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39

# 5b. Path-traversal and symlink archive members (both tar.gz and zip).
python3 - "$WORK" <<'PY'
import hashlib, io, tarfile, zipfile
from pathlib import Path

work = Path(__import__("sys").argv[1])

def write_sha(archive: Path) -> None:
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_name(archive.name + ".sha256").write_text(
        f"{digest}  {archive.name}\n", encoding="utf-8"
    )

# Tar with path traversal
tar_trav = work / "fathomdb-0.8.39-x86_64-unknown-linux-gnu-trav.tar.gz"
with tarfile.open(tar_trav, "w:gz") as tf:
    info = tarfile.TarInfo("../evil.txt")
    data = b"evil"
    info.size = len(data)
    tf.addfile(info, io.BytesIO(data))
write_sha(tar_trav)

# Tar with symlink member
tar_sym = work / "fathomdb-0.8.39-x86_64-unknown-linux-gnu-sym.tar.gz"
with tarfile.open(tar_sym, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-unknown-linux-gnu/link")
    info.type = tarfile.SYMTYPE
    info.linkname = "/etc/passwd"
    tf.addfile(info)
write_sha(tar_sym)

# Zip with path traversal
zip_trav = work / "fathomdb-0.8.39-x86_64-pc-windows-msvc-trav.zip"
with zipfile.ZipFile(zip_trav, "w") as zf:
    zf.writestr("../evil.txt", "evil")
write_sha(zip_trav)

# Zip with Unix symlink external_attr (0o120777 << 16)
zip_sym = work / "fathomdb-0.8.39-x86_64-pc-windows-msvc-sym.zip"
with zipfile.ZipFile(zip_sym, "w") as zf:
    zi = zipfile.ZipInfo("fathomdb-0.8.39-x86_64-pc-windows-msvc/link")
    zi.create_system = 3
    zi.external_attr = 0o120777 << 16
    zf.writestr(zi, "/etc/passwd")
write_sha(zip_sym)
PY

expect_smoke_fail "smoke rejects tar.gz path-traversal member" "unsafe archive member" \
  --archive "$WORK/fathomdb-0.8.39-x86_64-unknown-linux-gnu-trav.tar.gz" \
  --sha256 "$WORK/fathomdb-0.8.39-x86_64-unknown-linux-gnu-trav.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz symlink member" "unsafe archive member" \
  --archive "$WORK/fathomdb-0.8.39-x86_64-unknown-linux-gnu-sym.tar.gz" \
  --sha256 "$WORK/fathomdb-0.8.39-x86_64-unknown-linux-gnu-sym.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects zip path-traversal member" "unsafe archive member" \
  --archive "$WORK/fathomdb-0.8.39-x86_64-pc-windows-msvc-trav.zip" \
  --sha256 "$WORK/fathomdb-0.8.39-x86_64-pc-windows-msvc-trav.zip.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects zip symlink member" "unsafe archive member" \
  --archive "$WORK/fathomdb-0.8.39-x86_64-pc-windows-msvc-sym.zip" \
  --sha256 "$WORK/fathomdb-0.8.39-x86_64-pc-windows-msvc-sym.zip.sha256" \
  --version 0.8.39

# 5c. --version mismatch.
mkdir -p "$WORK/out-wrong-ver"
bash "$PACKAGER" --binary "$STUB_WRONG_VER" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/out-wrong-ver"
expect_smoke_fail "smoke rejects --version mismatch" "version mismatch" \
  --archive "$WORK/out-wrong-ver/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/out-wrong-ver/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39

# 5d. default_embedder_compiled=false negative witness.
mkdir -p "$WORK/out-no-embedder"
bash "$PACKAGER" --binary "$STUB_NO_EMBEDDER" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/out-no-embedder"
expect_smoke_fail "smoke rejects default_embedder_compiled=false" "default_embedder_compiled" \
  --archive "$WORK/out-no-embedder/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/out-no-embedder/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39

# 5e. Immutable data-plane-integrity mutation detection.
mkdir -p "$WORK/out-mutates"
bash "$PACKAGER" --binary "$STUB_MUTATES_DB" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/out-mutates"
expect_smoke_fail "smoke rejects data-plane-integrity DB mutation" "changed product files" \
  --archive "$WORK/out-mutates/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/out-mutates/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d package-cli-binary test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nAll package-cli-binary tests passed\n'
