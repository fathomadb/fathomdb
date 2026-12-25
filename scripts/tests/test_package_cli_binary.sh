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
# doctor platform --json, doctor check-integrity --json, immutable
# doctor data-plane-integrity --json, doctor catalog --json (incl. missing-DB
# structured error), and doctor metrics --json.
make_stub_binary() {
  local path="$1" version_line="$2" embedder_expr="$3" mutate_db="${4:-0}" dpi_status="${5:-clean}" ci_verb="${6:-check-integrity}"
  local cat_verb="${7:-catalog}" metrics_gauges="${8:-true}" missing_exit="${9:-70}" missing_cat="${10:-caller}" missing_retry="${11:-false}"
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
        printf '{"schema_version":"fathomdb.doctor.platform.v1","platform_class":"non_aarch64","tegra_family":false,"sbsa_capable":false,"l4t_release":null,"reason":null,"default_embedder_compiled":${embedder_expr}}\\n'
        ;;
      check-integrity)
        db="\${4:-}"
        [ -n "\$db" ] && printf 'stub-db\\n' >"\$db"
        printf '{"verb":"${ci_verb}","status":"ok"}\\n'
        ;;
      data-plane-integrity)
        db="\${4:-}"
        if [ "${mutate_db}" = "1" ] && [ -n "\$db" ]; then
          printf 'mutated\\n' >>"\$db"
        fi
        printf '{"schemaVersion":"fathomdb.doctor.data-plane-integrity.v1","status":"${dpi_status}"}\\n'
        ;;
      catalog)
        db="\${4:-}"
        if [ ! -f "\$db" ]; then
          printf '{"status":"error","verb":"catalog","code":"DatabaseNotFoundError","category":"${missing_cat}","is_retryable":${missing_retry},"detail":"database not found"}\\n'
          exit ${missing_exit}
        fi
        printf '{"verb":"${cat_verb}","schema_version":1,"db_schema_version":41,"exact":true}\\n'
        ;;
      metrics)
        printf '{"verb":"metrics","counter_scope":"process_cold_open","status":{"wal_bytes":0,"wal_exists":false,"is_readonly":true},"storage_gauges_available":${metrics_gauges}}\\n'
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
STUB_STR_EMBEDDER="$WORK/fathomdb-stub-str-embedder"
make_stub_binary "$STUB_STR_EMBEDDER" 'fathomdb 0.8.39\n' '"true"'
STUB_INT_EMBEDDER="$WORK/fathomdb-stub-int-embedder"
make_stub_binary "$STUB_INT_EMBEDDER" 'fathomdb 0.8.39\n' '1'
STUB_MUTATES_DB="$WORK/fathomdb-stub-mutates"
make_stub_binary "$STUB_MUTATES_DB" 'fathomdb 0.8.39\n' 'true' '1'
STUB_DPI_FINDINGS="$WORK/fathomdb-stub-dpi-findings"
make_stub_binary "$STUB_DPI_FINDINGS" 'fathomdb 0.8.39\n' 'true' '0' 'findings'
STUB_BAD_CI_VERB="$WORK/fathomdb-stub-bad-ci-verb"
make_stub_binary "$STUB_BAD_CI_VERB" 'fathomdb 0.8.39\n' 'true' '0' 'clean' 'not-check-integrity'
STUB_BAD_CAT_VERB="$WORK/fathomdb-stub-bad-cat-verb"
make_stub_binary "$STUB_BAD_CAT_VERB" 'fathomdb 0.8.39\n' 'true' '0' 'clean' 'check-integrity' 'not-catalog'
STUB_BAD_METRICS_GAUGES="$WORK/fathomdb-stub-bad-metrics-gauges"
make_stub_binary "$STUB_BAD_METRICS_GAUGES" 'fathomdb 0.8.39\n' 'true' '0' 'clean' 'check-integrity' 'catalog' 'false'
STUB_BAD_MISSING_EXIT="$WORK/fathomdb-stub-bad-missing-exit"
make_stub_binary "$STUB_BAD_MISSING_EXIT" 'fathomdb 0.8.39\n' 'true' '0' 'clean' 'check-integrity' 'catalog' 'true' '71'
STUB_BAD_MISSING_CAT="$WORK/fathomdb-stub-bad-missing-cat"
make_stub_binary "$STUB_BAD_MISSING_CAT" 'fathomdb 0.8.39\n' 'true' '0' 'clean' 'check-integrity' 'catalog' 'true' '70' 'fatal'
STUB_BAD_MISSING_RETRY="$WORK/fathomdb-stub-bad-missing-retry"
make_stub_binary "$STUB_BAD_MISSING_RETRY" 'fathomdb 0.8.39\n' 'true' '0' 'clean' 'check-integrity' 'catalog' 'true' '70' 'caller' 'true'

# 1. All 5 Tier-1 target filenames, extensions, archive metadata & .sha256 format.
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
  if (umask 077 && bash "$PACKAGER" --binary "$STUB_GOOD" --version 0.8.39 --target "$target" --out-dir "$out_dir"); then
    archive="$out_dir/fathomdb-0.8.39-${target}.${ext}"
    sha_file="${archive}.sha256"
    if [ -f "$archive" ] && [ -f "$sha_file" ]; then
      python3 - "$archive" "$sha_file" "fathomdb-0.8.39-${target}" "$bin_name" <<'PY'
import hashlib, re, stat, sys, tarfile, zipfile
from pathlib import Path

archive = Path(sys.argv[1])
sha_file = Path(sys.argv[2])
root_dir = sys.argv[3]
bin_name = sys.argv[4]

# CAR-2: emitted archive and .sha256 sidecar must have world-readable 0644 mode
# (never NamedTemporaryFile's default 0600), even under restrictive umask.
for artifact in (archive, sha_file):
    mode = stat.S_IMODE(artifact.stat().st_mode)
    assert mode == 0o644, f"expected mode 0o644 for {artifact.name}, got {oct(mode)}"

raw_bytes = sha_file.read_bytes()
assert b"\r" not in raw_bytes, f"sha256 sidecar must use LF only: {raw_bytes!r}"
raw = raw_bytes.decode("utf-8")
assert raw.endswith("\n") and raw.count("\n") == 1, f"expected single LF line: {raw!r}"
m = re.fullmatch(r"([0-9a-f]{64})  (.+)", raw[:-1])
assert m is not None, f"bad sha256 line: {raw!r}"
assert m.group(2) == archive.name, f"basename mismatch: {m.group(2)!r} != {archive.name!r}"
actual = hashlib.sha256(archive.read_bytes()).hexdigest()
assert m.group(1) == actual, f"digest mismatch: {m.group(1)} != {actual}"

expected_modes = {
    f"{root_dir}/{bin_name}": 0o755,
    f"{root_dir}/LICENSE": 0o644,
    f"{root_dir}/README.md": 0o644,
}
expected_members = sorted(expected_modes)
if archive.name.endswith(".tar.gz"):
    with tarfile.open(archive, "r:gz") as tf:
        file_members = [member for member in tf.getmembers() if member.isfile()]
        names = sorted(member.name for member in file_members)
        assert names == expected_members, f"tar members {names} != {expected_members}"
        for member in tf.getmembers():
            assert member.uid == 0 and member.gid == 0 and member.mtime == 0
            assert member.uname == "" and member.gname == ""
            assert member.pax_headers == {}, f"unexpected pax_headers: {member.pax_headers!r}"
            if member.isfile():
                assert member.mode == expected_modes[member.name], (
                    f"tar mode {oct(member.mode)} != {oct(expected_modes[member.name])} for {member.name}"
                )
            elif member.isdir():
                assert member.name == root_dir and member.mode == 0o755
else:
    with zipfile.ZipFile(archive, "r") as zf:
        file_infos = [info for info in zf.infolist() if not info.is_dir()]
        names = sorted(info.filename for info in file_infos)
        assert names == expected_members, f"zip members {names} != {expected_members}"
        for info in file_infos:
            assert info.date_time == (1980, 1, 1, 0, 0, 0)
            assert info.create_system == 3, f"expected create_system=3, got {info.create_system}"
            expected_attr = (stat.S_IFREG | expected_modes[info.filename]) << 16
            assert info.external_attr == expected_attr, (
                f"zip external_attr {oct(info.external_attr)} != {oct(expected_attr)} for {info.filename}"
            )
PY
      pass "packaged $target -> $(basename "$archive") + LF .sha256 + deterministic metadata"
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
mkdir -p "$WORK/bad-out" "$WORK/dangling-archive-out" "$WORK/dangling-sha-out"
ln -s "$WORK/does-not-exist" "$WORK/dangling-archive-out/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz"
ln -s "$WORK/does-not-exist" "$WORK/dangling-sha-out/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256"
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
expect_packager_fail "rejects dangling symlink at archive output path" \
  --binary "$STUB_GOOD" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/dangling-archive-out"
expect_packager_fail "rejects dangling symlink at sha256 output path" \
  --binary "$STUB_GOOD" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$WORK/dangling-sha-out"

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

# 5. Smoke negative controls.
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

GOOD_TAR="$WORK/out-x86_64-unknown-linux-gnu/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz"
GOOD_SHA="$GOOD_TAR.sha256"

# 5a. Tampered archive bytes + malformed .sha256 sidecars (CRLF, multi-line, uppercase, wrong filename).
mkdir -p "$WORK/tamper"
cp "$GOOD_TAR" "$WORK/tamper/"
cp "$GOOD_SHA" "$WORK/tamper/"
printf 'tamper' >>"$WORK/tamper/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz"
expect_smoke_fail "smoke rejects tampered archive bytes" "sha256 mismatch" \
  --archive "$WORK/tamper/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tamper/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39

python3 - "$GOOD_SHA" "$WORK" <<'PY'
from pathlib import Path
import sys

good_line = Path(sys.argv[1]).read_bytes().decode("utf-8")[:-1]
digest, name = good_line.split("  ", 1)
work = Path(sys.argv[2])
(work / "bad-crlf.sha256").write_bytes((good_line + "\r\n").encode("utf-8"))
(work / "bad-multiline.sha256").write_bytes((good_line + "\n" + good_line + "\n").encode("utf-8"))
(work / "bad-upper.sha256").write_bytes((digest.upper() + "  " + name + "\n").encode("utf-8"))
(work / "bad-name.sha256").write_bytes((digest + "  wrong-name.tar.gz\n").encode("utf-8"))
PY

expect_smoke_fail "smoke rejects CRLF .sha256 sidecar" "single LF-terminated line without CR" \
  --archive "$GOOD_TAR" --sha256 "$WORK/bad-crlf.sha256" --version 0.8.39
expect_smoke_fail "smoke rejects multi-line .sha256 sidecar" "single LF-terminated line without CR" \
  --archive "$GOOD_TAR" --sha256 "$WORK/bad-multiline.sha256" --version 0.8.39
expect_smoke_fail "smoke rejects uppercase hex .sha256 sidecar" "unexpected sha256 line format" \
  --archive "$GOOD_TAR" --sha256 "$WORK/bad-upper.sha256" --version 0.8.39
expect_smoke_fail "smoke rejects wrong-filename .sha256 sidecar" "unexpected sha256 line format" \
  --archive "$GOOD_TAR" --sha256 "$WORK/bad-name.sha256" --version 0.8.39

# 5b. Craft adversarial archives using valid Tier-1 names (in isolated subdirs)
#     plus an invalid target triple archive name.
python3 - "$WORK" "$STUB_GOOD" <<'PY'
import hashlib, io, stat, sys, tarfile, zipfile
from pathlib import Path

work = Path(sys.argv[1])
stub_bytes = Path(sys.argv[2]).read_bytes()

def write_sha(archive: Path) -> None:
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    archive.with_name(archive.name + ".sha256").write_bytes(
        f"{digest}  {archive.name}\n".encode("utf-8")
    )

def mk(subdir: str, filename: str) -> Path:
    d = work / subdir
    d.mkdir(parents=True, exist_ok=True)
    return d / filename

# Unsupported target triple in filename
bad_target = mk("bad-target", "fathomdb-0.8.39-x86_64-unknown-linux-musl.tar.gz")
with tarfile.open(bad_target, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-unknown-linux-musl/fathomdb")
    info.size = len(stub_bytes)
    tf.addfile(info, io.BytesIO(stub_bytes))
write_sha(bad_target)

# Tar with path traversal
tar_trav = mk("tar-trav", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz")
with tarfile.open(tar_trav, "w:gz") as tf:
    info = tarfile.TarInfo("../evil.txt")
    data = b"evil"
    info.size = len(data)
    tf.addfile(info, io.BytesIO(data))
write_sha(tar_trav)

# Tar with symlink member
tar_sym = mk("tar-sym", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz")
with tarfile.open(tar_sym, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-unknown-linux-gnu/link")
    info.type = tarfile.SYMTYPE
    info.linkname = "/etc/passwd"
    tf.addfile(info)
write_sha(tar_sym)

# Tar with duplicate member
tar_dup = mk("tar-dup", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz")
with tarfile.open(tar_dup, "w:gz") as tf:
    for _ in range(2):
        info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-unknown-linux-gnu/LICENSE")
        info.size = 3
        tf.addfile(info, io.BytesIO(b"MIT"))
write_sha(tar_dup)

# Tar with extra file in root dir
tar_extra = mk("tar-extra", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz")
root = "fathomdb-0.8.39-x86_64-unknown-linux-gnu"
with tarfile.open(tar_extra, "w:gz") as tf:
    for rel, content in [
        (f"{root}/fathomdb", stub_bytes),
        (f"{root}/LICENSE", b"MIT"),
        (f"{root}/README.md", b"# CLI"),
        (f"{root}/EXTRA.txt", b"unexpected"),
    ]:
        info = tarfile.TarInfo(rel)
        info.size = len(content)
        info.mode = 0o755 if rel.endswith("fathomdb") else 0o644
        tf.addfile(info, io.BytesIO(content))
write_sha(tar_extra)

# Zip with path traversal
zip_trav = mk("zip-trav", "fathomdb-0.8.39-x86_64-pc-windows-msvc.zip")
with zipfile.ZipFile(zip_trav, "w") as zf:
    zf.writestr("../evil.txt", "evil")
write_sha(zip_trav)

# Zip with Unix symlink external_attr (0o120777 << 16)
zip_sym = mk("zip-sym", "fathomdb-0.8.39-x86_64-pc-windows-msvc.zip")
with zipfile.ZipFile(zip_sym, "w") as zf:
    zi = zipfile.ZipInfo("fathomdb-0.8.39-x86_64-pc-windows-msvc/link")
    zi.create_system = 3
    zi.external_attr = (stat.S_IFLNK | 0o777) << 16
    zf.writestr(zi, "/etc/passwd")
write_sha(zip_sym)

# Zip with Unix socket external_attr (S_IFSOCK)
zip_sock = mk("zip-sock", "fathomdb-0.8.39-x86_64-pc-windows-msvc.zip")
with zipfile.ZipFile(zip_sock, "w") as zf:
    zi = zipfile.ZipInfo("fathomdb-0.8.39-x86_64-pc-windows-msvc/sock")
    zi.create_system = 3
    zi.external_attr = (stat.S_IFSOCK | 0o755) << 16
    zf.writestr(zi, "")
write_sha(zip_sock)

# Zip with duplicate member
zip_dup = mk("zip-dup", "fathomdb-0.8.39-x86_64-pc-windows-msvc.zip")
with zipfile.ZipFile(zip_dup, "w") as zf:
    zf.writestr("fathomdb-0.8.39-x86_64-pc-windows-msvc/LICENSE", "MIT")
    zf.writestr("fathomdb-0.8.39-x86_64-pc-windows-msvc/LICENSE", "MIT2")
write_sha(zip_dup)

# P75-4 negative fixtures: hardlink tar member, FIFO tar member,
# mismatched target extensions (.zip for Linux / .tar.gz for Windows),
# and v-prefixed tag filename.
tar_hardlink = mk("tar-hardlink", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz")
with tarfile.open(tar_hardlink, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-unknown-linux-gnu/hardlink")
    info.type = tarfile.LNKTYPE
    info.linkname = "fathomdb-0.8.39-x86_64-unknown-linux-gnu/fathomdb"
    tf.addfile(info)
write_sha(tar_hardlink)

tar_fifo = mk("tar-fifo", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz")
with tarfile.open(tar_fifo, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-unknown-linux-gnu/pipe")
    info.type = tarfile.FIFOTYPE
    tf.addfile(info)
write_sha(tar_fifo)

linux_zip = mk("linux-zip", "fathomdb-0.8.39-x86_64-unknown-linux-gnu.zip")
with zipfile.ZipFile(linux_zip, "w") as zf:
    zf.writestr("fathomdb-0.8.39-x86_64-unknown-linux-gnu/fathomdb", stub_bytes)
write_sha(linux_zip)

win_targz = mk("win-targz", "fathomdb-0.8.39-x86_64-pc-windows-msvc.tar.gz")
with tarfile.open(win_targz, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-0.8.39-x86_64-pc-windows-msvc/fathomdb.exe")
    info.size = len(stub_bytes)
    tf.addfile(info, io.BytesIO(stub_bytes))
write_sha(win_targz)

v_prefix = mk("v-prefix", "fathomdb-v0.8.39-x86_64-unknown-linux-gnu.tar.gz")
with tarfile.open(v_prefix, "w:gz") as tf:
    info = tarfile.TarInfo("fathomdb-v0.8.39-x86_64-unknown-linux-gnu/fathomdb")
    info.size = len(stub_bytes)
    tf.addfile(info, io.BytesIO(stub_bytes))
write_sha(v_prefix)
PY

expect_smoke_fail "smoke rejects unsupported target triple in archive filename" "unsupported archive target triple" \
  --archive "$WORK/bad-target/fathomdb-0.8.39-x86_64-unknown-linux-musl.tar.gz" \
  --sha256 "$WORK/bad-target/fathomdb-0.8.39-x86_64-unknown-linux-musl.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz path-traversal member" "unsafe archive member" \
  --archive "$WORK/tar-trav/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tar-trav/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz symlink member" "unsafe archive member" \
  --archive "$WORK/tar-sym/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tar-sym/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz duplicate member" "duplicate archive member" \
  --archive "$WORK/tar-dup/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tar-dup/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz extra file in root dir" "unexpected archive root layout" \
  --archive "$WORK/tar-extra/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tar-extra/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects zip path-traversal member" "unsafe archive member" \
  --archive "$WORK/zip-trav/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip" \
  --sha256 "$WORK/zip-trav/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects zip symlink member" "unsafe archive member" \
  --archive "$WORK/zip-sym/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip" \
  --sha256 "$WORK/zip-sym/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects zip socket unix mode" "unsafe archive member" \
  --archive "$WORK/zip-sock/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip" \
  --sha256 "$WORK/zip-sock/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects zip duplicate member" "duplicate archive member" \
  --archive "$WORK/zip-dup/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip" \
  --sha256 "$WORK/zip-dup/fathomdb-0.8.39-x86_64-pc-windows-msvc.zip.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz hardlink member" "unsafe archive member" \
  --archive "$WORK/tar-hardlink/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tar-hardlink/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects tar.gz FIFO member" "unsafe archive member" \
  --archive "$WORK/tar-fifo/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/tar-fifo/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects mismatched .zip extension for Linux target" "unsupported archive target triple" \
  --archive "$WORK/linux-zip/fathomdb-0.8.39-x86_64-unknown-linux-gnu.zip" \
  --sha256 "$WORK/linux-zip/fathomdb-0.8.39-x86_64-unknown-linux-gnu.zip.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects mismatched .tar.gz extension for Windows target" "unsupported archive target triple" \
  --archive "$WORK/win-targz/fathomdb-0.8.39-x86_64-pc-windows-msvc.tar.gz" \
  --sha256 "$WORK/win-targz/fathomdb-0.8.39-x86_64-pc-windows-msvc.tar.gz.sha256" \
  --version 0.8.39
expect_smoke_fail "smoke rejects v-prefixed archive filename" "does not match expected prefix" \
  --archive "$WORK/v-prefix/fathomdb-v0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
  --sha256 "$WORK/v-prefix/fathomdb-v0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
  --version 0.8.39

# 5c. Runtime witness negative controls (--version mismatch, default_embedder_compiled
#     false / string "true" / integer 1, wrong check-integrity verb, non-clean DPI, DB mutation).
smoke_stub_case() {
  local name="$1" stub="$2" label="$3" expected_msg="$4"
  local dir="$WORK/case-$name"
  mkdir -p "$dir"
  bash "$PACKAGER" --binary "$stub" --version 0.8.39 --target x86_64-unknown-linux-gnu --out-dir "$dir" >/dev/null
  expect_smoke_fail "$label" "$expected_msg" \
    --archive "$dir/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz" \
    --sha256 "$dir/fathomdb-0.8.39-x86_64-unknown-linux-gnu.tar.gz.sha256" \
    --version 0.8.39
}

smoke_stub_case wrong-ver "$STUB_WRONG_VER" "smoke rejects --version mismatch" "version mismatch"
smoke_stub_case no-embedder "$STUB_NO_EMBEDDER" "smoke rejects default_embedder_compiled=false" "default_embedder_compiled"
smoke_stub_case str-embedder "$STUB_STR_EMBEDDER" "smoke rejects string \"true\" for default_embedder_compiled" "default_embedder_compiled"
smoke_stub_case int-embedder "$STUB_INT_EMBEDDER" "smoke rejects integer 1 for default_embedder_compiled" "default_embedder_compiled"
smoke_stub_case bad-ci-verb "$STUB_BAD_CI_VERB" "smoke rejects wrong check-integrity verb" "unexpected check-integrity verb"
smoke_stub_case dpi-findings "$STUB_DPI_FINDINGS" "smoke rejects non-clean data-plane-integrity status" "status='clean'"
smoke_stub_case mutates "$STUB_MUTATES_DB" "smoke rejects data-plane-integrity DB mutation" "changed product files"
smoke_stub_case bad-cat-verb "$STUB_BAD_CAT_VERB" "smoke rejects wrong catalog verb" "unexpected doctor catalog"
smoke_stub_case bad-metrics-gauges "$STUB_BAD_METRICS_GAUGES" "smoke rejects storage_gauges_available!=true" "storage_gauges_available"
smoke_stub_case bad-missing-exit "$STUB_BAD_MISSING_EXIT" "smoke rejects wrong missing-DB exit code" "expected exit 70"
smoke_stub_case bad-missing-cat "$STUB_BAD_MISSING_CAT" "smoke rejects wrong missing-DB category" "category"
smoke_stub_case bad-missing-retry "$STUB_BAD_MISSING_RETRY" "smoke rejects wrong missing-DB is_retryable" "is_retryable"

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d package-cli-binary test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nAll package-cli-binary tests passed\n'
