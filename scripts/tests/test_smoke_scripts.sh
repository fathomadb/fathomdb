#!/usr/bin/env bash
# scripts/tests/test_smoke_scripts.sh — STRUCTURAL coverage for the three
# post-publish smoke scripts under scripts/release/smoke/.
#
# WHY this is structural (no shelled-out integration):
#   The smoke scripts install from real registries (crates.io / PyPI /
#   npm). Running them in unit tests would require network, the published
#   artifact already existing at the test version, and tens of seconds of
#   wall time per script — all flaky in CI. Their behavior is exercised
#   in production at tag time by the release workflow's post-publish-smoke
#   job. What we CAN test cheaply is that the script body has the
#   contract-shape we depend on:
#     * hardened bash (`set -euo pipefail`).
#     * version regex check on $1 BEFORE any registry call.
#     * mktemp -d + EXIT trap for cleanup (no leaked work dirs on failure).
#     * version-pinned install command (the published version is the
#       version under test, not "latest" or "*").
#   These are the structural invariants that, if broken, would cause the
#   real smoke job to install the wrong artifact or leak files.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
SMOKE_DIR="$REPO_ROOT/scripts/release/smoke"

FAILED=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1" >&2; FAILED=$((FAILED + 1)); }

# Asserts a string is present in the file body; fails with the literal
# needle in the diagnostic so debugging is one grep away.
assert_contains() {
  local label="$1" file="$2" needle="$3"
  if grep -qF -- "$needle" "$file"; then
    pass "$label"
  else
    fail "$label (missing literal: $needle)"
  fi
}

assert_matches() {
  local label="$1" file="$2" pattern="$3"
  if grep -qE -- "$pattern" "$file"; then
    pass "$label"
  else
    fail "$label (no match for pattern: $pattern)"
  fi
}

assert_next_line() {
  local label="$1" file="$2" command="$3" expected="$4"
  if awk -v command="$command" -v expected="$expected" '
    $0 == command { getline; if ($0 == expected) { found = 1 } }
    END { exit(found ? 0 : 1) }
  ' "$file"; then
    pass "$label"
  else
    fail "$label (native command is not immediately followed by: $expected)"
  fi
}

check_common() {
  local script="$1" label_prefix="$2"
  [ -x "$script" ] || fail "$label_prefix: not executable"
  # Shebang.
  if head -1 "$script" | grep -qE '^#!.*bash'; then
    pass "$label_prefix: bash shebang"
  else
    fail "$label_prefix: missing bash shebang"
  fi
  assert_contains "$label_prefix: set -euo pipefail" "$script" 'set -euo pipefail'
  # Version regex — SemVer 2.0 (MAJOR.MINOR.PATCH with optional
  # pre-release identifier) guard on $1.
  assert_matches  "$label_prefix: version regex guard on \$1" "$script" \
    '\^\[0-9\]\+\\\.\[0-9\]\+\\\.\[0-9\]\+\(-\[0-9A-Za-z\.-\]\+\)\?\$'
  assert_contains "$label_prefix: mktemp -d for fixture dir" "$script" 'mktemp -d'
  assert_matches "$label_prefix: EXIT trap registered" "$script" 'trap .* EXIT'
  assert_matches "$label_prefix: temporary directory cleanup" "$script" 'rm -rf "\$(WORK|work)"'
  assert_contains "$label_prefix: Bash 3 EXIT completion sentinel initialized" "$script" 'smoke_complete=0'
  assert_contains "$label_prefix: Bash 3 EXIT completion sentinel set before exit" "$script" 'smoke_complete=1'
}

CRATES="$SMOKE_DIR/smoke-crates-cli.sh"
PYPI="$SMOKE_DIR/smoke-pypi-wheel.sh"
NPM="$SMOKE_DIR/smoke-npm-package.sh"
PYPI_WINDOWS="$SMOKE_DIR/smoke-pypi-wheel.ps1"
NPM_WINDOWS="$SMOKE_DIR/smoke-npm-package.ps1"
PY_CONSUMER="$SMOKE_DIR/registry-python.py"
NODE_CONSUMER="$SMOKE_DIR/registry-node.mjs"

check_common "$CRATES" "smoke-crates-cli"
# Exact-version cargo install (--version "=$VERSION", not a compatible range).
assert_contains "smoke-crates-cli: exact cargo install" "$CRATES" \
  'cargo install fathomdb-cli --version "=$VERSION"'
assert_contains "smoke-crates-cli: transient crates.io index retry" "$CRATES" \
  'no matching package named|failed to select a version for the requirement|(status|HTTP/?[0-9.]*)[[:space:]]+404\b|\b404 Not Found\b'
assert_contains "smoke-crates-cli: default 12 retry attempts" "$CRATES" \
  'FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS:-12'
# JSON parses post-run.
assert_contains "smoke-crates-cli: jq parses check-integrity output" "$CRATES" \
  'jq -e . >/dev/null'
assert_contains "smoke-crates-cli: runs doctor catalog --json" "$CRATES" \
  'doctor catalog --json "$DB"'
assert_contains "smoke-crates-cli: runs doctor metrics --json" "$CRATES" \
  'doctor metrics --json "$DB"'
assert_contains "smoke-crates-cli: validates missing-DB structured error probe" "$CRATES" \
  '.status == "error" and .verb == "catalog" and .code == "DatabaseNotFoundError" and .category == "caller" and .is_retryable == false'

check_common "$PYPI" "smoke-pypi-wheel"
assert_contains "smoke-pypi-wheel: fresh venv" "$PYPI" 'python3 -m venv'
assert_contains "smoke-pypi-wheel: pinned pip install with cli extra" "$PYPI" \
  'pip install --no-cache-dir --quiet "fathomdb[cli]==${PIP_VERSION}"'
assert_contains "smoke-pypi-wheel: default 12 retry attempts" "$PYPI" \
  'FATHOMDB_SMOKE_PYPI_INSTALL_ATTEMPTS:-12'
assert_contains "smoke-pypi-wheel: retry delay integer validation" "$PYPI" \
  'FATHOMDB_SMOKE_PYPI_RETRY_DELAY_SECS must be >= 0'
assert_contains "smoke-pypi-wheel: transient CDN skew retries fathomdb or fathomdb-cli" "$PYPI" \
  'No matching distribution found for (fathomdb|fathomdb-cli)=='
assert_contains "smoke-pypi-wheel: verifies co-installed python import" "$PYPI" \
  'import fathomdb; print(fathomdb.__version__)'
assert_contains "smoke-pypi-wheel: runs installed CLI --version" "$PYPI" '"$CLI_BIN" --version'
assert_contains "smoke-pypi-wheel: runs installed CLI doctor platform --json" "$PYPI" \
  '"$CLI_BIN" doctor platform --json'
assert_contains "smoke-pypi-wheel: rejects perf-regression-check in CLI wheel" "$PYPI" \
  'perf-regression-check'
assert_contains "smoke-pypi-wheel: checks Linux glibc floor on installed CLI binary" "$PYPI" \
  'check-glibc-floor.sh" --floor "$GLIBC_FLOOR" "$CLI_BIN"'
# PEP 440 normalization helper present (SemVer -rc.N -> PEP 440 rcN).
assert_contains "smoke-pypi-wheel: PEP 440 normalization" "$PYPI" \
  'pep440_normalize()'
assert_contains "smoke-pypi-wheel: open/close exercise" "$PY_CONSUMER" 'Engine.open'
assert_contains "smoke-pypi-wheel: close call" "$PY_CONSUMER" 'engine.close()'
# Canonical writes require provenance. Keep this structural assertion alongside
# the real-registry smoke contract so a future edit cannot reintroduce a
# publish-only WriteValidationError.
assert_contains "smoke-pypi-wheel: write carries source_id" "$PY_CONSUMER" \
  '"source_id": "smoke:pypi-wheel"'
assert_contains "smoke-pypi-wheel: exercises Engine.backup" "$PY_CONSUMER" 'engine.backup('
assert_contains "smoke-pypi-wheel: exercises Engine.compact" "$PY_CONSUMER" 'engine.compact('
assert_contains "smoke-pypi-wheel: exercises conditional migrate=True" "$PY_CONSUMER" 'migrate_backup_dir='
assert_contains "smoke-pypi-wheel: exercises metrics_snapshot and percentile_upper_us" "$PY_CONSUMER" 'percentile_upper_us('
assert_contains "smoke-pypi-wheel: exercises static WriteValidationError + ErrorCategory" "$PY_CONSUMER" 'ErrorCategory.CALLER'
assert_contains "smoke-pypi-wheel: exercises read.catalog" "$PY_CONSUMER" 'read.catalog('
assert_contains "smoke-pypi-wheel: exercises F3 PropertyOrGroup/PropertyInPredicate" "$PY_CONSUMER" 'PropertyInPredicate('
assert_contains "smoke-pypi-wheel: exercises 1F graph.neighbors/graph.expand pagination" "$PY_CONSUMER" 'graph.neighbors('
assert_contains "smoke-pypi-wheel: exercises Engine.open_readonly" "$PY_CONSUMER" 'Engine.open_readonly('

check_common "$NPM" "smoke-npm-package"
assert_contains "smoke-npm-package: fresh npm init" "$NPM" 'npm init -y'
assert_contains "smoke-npm-package: pinned npm install" "$NPM" \
  'npm install --loglevel=warn "fathomdb@${VERSION}"'
assert_contains "smoke-npm-package: default 12 retry attempts" "$NPM" \
  'FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS:-12'
assert_contains "smoke-npm-package: transient CDN retry matches ETARGET/E404" "$NPM" \
  'ETARGET|E404|No matching version found for'
assert_contains "smoke-npm-package: Engine.open exercise" "$NODE_CONSUMER" 'Engine.open'
assert_contains "smoke-npm-package: close call" "$NODE_CONSUMER" 'await engine.close()'
# TypeScript accepts camelCase at the N-API boundary; the opaque id is the
# smoke fixture's provenance, not caller content.
assert_contains "smoke-npm-package: write carries sourceId" "$NODE_CONSUMER" \
  'sourceId: "smoke:npm-package"'
assert_contains "smoke-npm-package: exercises engine.backup" "$NODE_CONSUMER" 'await engine.backup('
assert_contains "smoke-npm-package: exercises engine.compact" "$NODE_CONSUMER" 'await engine.compact('
assert_contains "smoke-npm-package: exercises conditional migrateBackupDir" "$NODE_CONSUMER" 'migrateBackupDir'
assert_contains "smoke-npm-package: exercises metricsSnapshot and histogramPercentileUpperUs" "$NODE_CONSUMER" 'histogramPercentileUpperUs('
assert_contains "smoke-npm-package: exercises static WriteValidationError + category" "$NODE_CONSUMER" 'error instanceof WriteValidationError'
assert_contains "smoke-npm-package: exercises read.catalog" "$NODE_CONSUMER" 'read.catalog('
assert_contains "smoke-npm-package: exercises F3 propertyPredicates in + or" "$NODE_CONSUMER" 'op: "in"'
assert_contains "smoke-npm-package: exercises 1F graph.neighbors/graph.expand pagination" "$NODE_CONSUMER" 'graph.neighbors('
assert_contains "smoke-npm-package: exercises Engine.openReadonly" "$NODE_CONSUMER" 'Engine.openReadonly('

# Windows uses PowerShell rather than assuming a Unix shell. Its scripts retain
# the same registry-pinned open/write/search/close contract as the bash legs.
assert_contains "windows PyPI smoke: creates a fresh venv" "$PYPI_WINDOWS" 'python -m venv'
assert_contains "windows PyPI smoke: pinned install with cli extra" "$PYPI_WINDOWS" '--no-cache-dir --quiet "fathomdb[cli]==$Version"'
assert_contains "windows PyPI smoke: default 12 retry attempts" "$PYPI_WINDOWS" '$maxAttempts = 12'
assert_contains "windows PyPI smoke: strict regex attempts validation" "$PYPI_WINDOWS" "-cnotmatch '^[1-9][0-9]*\$'"
assert_contains "windows PyPI smoke: strict regex retry delay validation" "$PYPI_WINDOWS" "-cnotmatch '^[0-9]+\$'"
assert_contains "windows PyPI smoke: uses the shared wheel consumer" "$PYPI_WINDOWS" 'registry-python.py'
assert_contains "windows npm smoke: pinned install" "$NPM_WINDOWS" '"fathomdb@$Version"'
assert_contains "windows npm smoke: uses the shared Node consumer" "$NPM_WINDOWS" 'registry-node.mjs'

# `$ErrorActionPreference` does not reliably turn a nonzero native-process
# exit into a terminating PowerShell error.  Every native command therefore
# needs an adjacent `$LASTEXITCODE` guard, so a later successful command
# cannot mask an install or runtime failure.
native_exit_guard='  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }'
assert_next_line "windows PyPI smoke: venv propagates native failure" "$PYPI_WINDOWS" \
  '  python -m venv "$work/venv"' "$native_exit_guard"
assert_next_line "windows PyPI smoke: pip upgrade propagates native failure" "$PYPI_WINDOWS" \
  '  & $python -m pip install --quiet --upgrade pip' "$native_exit_guard"
assert_contains "windows PyPI smoke: wheel install retries transient CDN skew" "$PYPI_WINDOWS" \
  'No matching distribution found for (fathomdb|fathomdb-cli)=='
assert_contains "windows PyPI smoke: wheel install propagates non-retry failure" "$PYPI_WINDOWS" \
  'if ($installExit -ne 0) { exit $installExit }'
assert_next_line "windows PyPI smoke: co-install import propagates native failure" "$PYPI_WINDOWS" \
  '  & $python -c "import fathomdb; print(fathomdb.__version__)"' "$native_exit_guard"
assert_next_line "windows PyPI smoke: CLI --version propagates native failure" "$PYPI_WINDOWS" \
  '  & $cli --version' "$native_exit_guard"
assert_next_line "windows PyPI smoke: CLI doctor platform propagates native failure" "$PYPI_WINDOWS" \
  '  & $cli doctor platform --json' "$native_exit_guard"
assert_contains "windows PyPI smoke: rejects perf-regression-check.exe" "$PYPI_WINDOWS" \
  'perf-regression-check.exe'
assert_next_line "windows PyPI smoke: SDK exercise propagates native failure" "$PYPI_WINDOWS" \
  '  & $python -I $consumer $Version $db write' "$native_exit_guard"
assert_next_line "windows PyPI smoke: reopen propagates native failure" "$PYPI_WINDOWS" \
  '  & $python -I $consumer $Version $db reopen' "$native_exit_guard"
assert_contains "windows PyPI smoke: runs Slice 55 installed trace/explain/refusals smoke" "$PYPI_WINDOWS" \
  'smoke_slice55_installed.py'
assert_next_line "windows PyPI smoke: Slice 55 installed smoke propagates native failure" "$PYPI_WINDOWS" \
  '  & $python $slice55' "$native_exit_guard"
assert_next_line "windows npm smoke: npm init propagates native failure" "$NPM_WINDOWS" \
  '  npm init -y | Out-Null' "$native_exit_guard"
assert_contains "windows npm smoke: npm install retries transient ETARGET/E404" "$NPM_WINDOWS" \
  'ETARGET|E404|No matching version found for'
assert_contains "windows npm smoke: retry warning uses ErrorAction Continue" "$NPM_WINDOWS" \
  '-ErrorAction Continue'
assert_contains "windows npm smoke: default 12 retry attempts" "$NPM_WINDOWS" '$maxAttempts = 12'
assert_contains "windows npm smoke: strict regex attempts validation" "$NPM_WINDOWS" "-cnotmatch '^[1-9][0-9]*\$'"
assert_contains "windows npm smoke: strict regex retry delay validation" "$NPM_WINDOWS" "-cnotmatch '^[0-9]+\$'"
assert_next_line "windows npm smoke: npm install propagates native failure" "$NPM_WINDOWS" \
  '    npm install --loglevel=warn "fathomdb@$Version" *> $installLog' '    $installExit = $LASTEXITCODE'
assert_contains "windows npm smoke: original install exit takes precedence" "$NPM_WINDOWS" \
  'if ($installExit -ne 0) { exit $installExit }'
assert_next_line "windows npm smoke: Node exercise propagates native failure" "$NPM_WINDOWS" \
  '  node $consumer write $work $Version' "$native_exit_guard"
assert_next_line "windows npm smoke: reopen propagates native failure" "$NPM_WINDOWS" \
  '  node $consumer reopen $work $Version' "$native_exit_guard"

# Run each smoke with a bad version arg — must exit non-zero BEFORE doing
# any network work, with a usage-shaped diagnostic.
for s in "$CRATES" "$PYPI" "$NPM"; do
  name="$(basename "$s")"
  if out="$("$s" not-a-semver 2>&1)"; then
    fail "$name: non-semver version should be rejected"
  else
    if printf '%s' "$out" | grep -qiE 'invalid|usage|version'; then
      pass "$name: non-semver rejected pre-install"
    else
      fail "$name: wrong diagnostic for non-semver; got: $out"
    fi
  fi
  if out="$("$s" 2>&1)"; then
    fail "$name: missing arg should fail"
  else
    if printf '%s' "$out" | grep -qi usage; then
      pass "$name: missing arg → usage"
    else
      fail "$name: wrong diagnostic for missing arg; got: $out"
    fi
  fi
done

SDK="$SMOKE_DIR/smoke-crates-sdk.sh"
SDK_CONSUMER="$SMOKE_DIR/registry-sdk.rs"
check_common "$SDK" "smoke-crates-sdk"
assert_contains "Rust SDK reads in a separate process" "$SDK" '"$consumer" "$work/smoke.sqlite" reopen'
assert_contains "smoke-crates-sdk: transient crates.io index retry" "$SDK" \
  'no matching package named|failed to select a version for the requirement|(status|HTTP/?[0-9.]*)[[:space:]]+404\b|\b404 Not Found\b'
assert_contains "smoke-crates-sdk: cleans partial Cargo.lock before retrying" "$SDK" \
  'rm -f Cargo.lock'
assert_contains "smoke-crates-sdk: default 12 retry attempts" "$SDK" \
  'FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS:-12'
assert_contains "Rust SDK exercises engine.backup" "$SDK_CONSUMER" 'engine.backup('
assert_contains "Rust SDK exercises engine.compact" "$SDK_CONSUMER" 'engine.compact('
assert_contains "Rust SDK exercises conditional with_migrate" "$SDK_CONSUMER" '.with_migrate('

CRATES_MCP="$SMOKE_DIR/smoke-crates-mcp.sh"
PYPI_MCP="$SMOKE_DIR/smoke-pypi-mcp.sh"
PYPI_MCP_WINDOWS="$SMOKE_DIR/smoke-pypi-mcp.ps1"
GH_MCP="$SMOKE_DIR/smoke-gh-release-mcp.sh"
MCP_STDIO="$SMOKE_DIR/mcp-stdio-smoke.py"

check_common "$CRATES_MCP" "smoke-crates-mcp"
assert_contains "smoke-crates-mcp: exact cargo install" "$CRATES_MCP" \
  'cargo install fathomdb-mcp --version "=$VERSION" --root "$WORK" --locked'
assert_contains "smoke-crates-mcp: transient crates.io index retry" "$CRATES_MCP" \
  'no matching package named|failed to select a version for the requirement|(status|HTTP/?[0-9.]*)[[:space:]]+404\b|\b404 Not Found\b'
assert_contains "smoke-crates-mcp: default 12 retry attempts" "$CRATES_MCP" \
  'FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS:-12'
assert_contains "smoke-crates-mcp: runs shared stdio smoke" "$CRATES_MCP" \
  'mcp-stdio-smoke.py" --binary "$MCP_BIN"'

check_common "$PYPI_MCP" "smoke-pypi-mcp"
assert_contains "smoke-pypi-mcp: fresh venv" "$PYPI_MCP" 'python3 -m venv'
assert_contains "smoke-pypi-mcp: pinned pip install with mcp extra" "$PYPI_MCP" \
  'pip install --no-cache-dir --quiet "fathomdb[mcp]==${PIP_VERSION}"'
assert_contains "smoke-pypi-mcp: default 12 retry attempts" "$PYPI_MCP" \
  'FATHOMDB_SMOKE_PYPI_INSTALL_ATTEMPTS:-12'
assert_contains "smoke-pypi-mcp: retry delay integer validation" "$PYPI_MCP" \
  'FATHOMDB_SMOKE_PYPI_RETRY_DELAY_SECS must be >= 0'
assert_contains "smoke-pypi-mcp: transient CDN skew retries fathomdb or fathomdb-mcp" "$PYPI_MCP" \
  'No matching distribution found for (fathomdb|fathomdb-mcp)=='
assert_contains "smoke-pypi-mcp: verifies co-installed python import" "$PYPI_MCP" \
  'import fathomdb; print(fathomdb.__version__)'
assert_contains "smoke-pypi-mcp: checks Linux glibc floor on installed MCP binary" "$PYPI_MCP" \
  'check-glibc-floor.sh" --floor "$GLIBC_FLOOR" "$MCP_BIN"'
assert_contains "smoke-pypi-mcp: runs shared stdio smoke" "$PYPI_MCP" \
  'mcp-stdio-smoke.py" --binary "$MCP_BIN"'
assert_contains "smoke-pypi-mcp: PEP 440 normalization" "$PYPI_MCP" \
  'pep440_normalize()'

assert_contains "windows PyPI MCP smoke: creates a fresh venv" "$PYPI_MCP_WINDOWS" 'python -m venv'
assert_contains "windows PyPI MCP smoke: pinned install with mcp extra" "$PYPI_MCP_WINDOWS" '--no-cache-dir --quiet "fathomdb[mcp]==$Version"'
assert_contains "windows PyPI MCP smoke: default 12 retry attempts" "$PYPI_MCP_WINDOWS" '$maxAttempts = 12'
assert_contains "windows PyPI MCP smoke: strict regex attempts validation" "$PYPI_MCP_WINDOWS" "-cnotmatch '^[1-9][0-9]*\$'"
assert_contains "windows PyPI MCP smoke: strict regex retry delay validation" "$PYPI_MCP_WINDOWS" "-cnotmatch '^[0-9]+\$'"
assert_contains "windows PyPI MCP smoke: wheel install retries transient CDN skew" "$PYPI_MCP_WINDOWS" \
  'No matching distribution found for (fathomdb|fathomdb-mcp)=='
assert_contains "windows PyPI MCP smoke: wheel install propagates non-retry failure" "$PYPI_MCP_WINDOWS" \
  'if ($installExit -ne 0) { exit $installExit }'
assert_next_line "windows PyPI MCP smoke: co-install import propagates native failure" "$PYPI_MCP_WINDOWS" \
  '  & $python -c "import fathomdb; print(fathomdb.__version__)"' "$native_exit_guard"
assert_next_line "windows PyPI MCP smoke: stdio smoke propagates native failure" "$PYPI_MCP_WINDOWS" \
  '  & $python $stdioSmoke --binary $mcp' "$native_exit_guard"

[ -x "$GH_MCP" ] && pass "smoke-gh-release-mcp: executable" || fail "smoke-gh-release-mcp: not executable"
assert_contains "smoke-gh-release-mcp: set -euo pipefail" "$GH_MCP" 'set -euo pipefail'
assert_contains "smoke-gh-release-mcp: verifies sha256" "$GH_MCP" 'hashlib.sha256'
assert_contains "smoke-gh-release-mcp: checks Linux glibc floor" "$GH_MCP" \
  'check-glibc-floor.sh" --floor "$GLIBC_FLOOR" "$MCP_BIN"'
assert_contains "smoke-gh-release-mcp: runs shared stdio smoke" "$GH_MCP" \
  'mcp-stdio-smoke.py" --binary "$MCP_BIN"'
assert_contains "mcp-stdio-smoke: validates 7 read-only tools" "$MCP_STDIO" \
  'EXPECTED_READONLY_TOOLS'

for s in "$CRATES_MCP" "$PYPI_MCP"; do
  name="$(basename "$s")"
  if out="$("$s" not-a-semver 2>&1)"; then
    fail "$name: non-semver version should be rejected"
  else
    if printf '%s' "$out" | grep -qiE 'invalid|usage|version'; then
      pass "$name: non-semver rejected pre-install"
    else
      fail "$name: wrong diagnostic for non-semver; got: $out"
    fi
  fi
  if out="$("$s" 2>&1)"; then
    fail "$name: missing arg should fail"
  else
    if printf '%s' "$out" | grep -qi usage; then
      pass "$name: missing arg → usage"
    else
      fail "$name: wrong diagnostic for missing arg; got: $out"
    fi
  fi
done
if out="$("$GH_MCP" 2>&1)"; then
  fail "smoke-gh-release-mcp.sh: missing args should fail"
else
  if printf '%s' "$out" | grep -qi usage; then
    pass "smoke-gh-release-mcp.sh: missing args → usage"
  else
    fail "smoke-gh-release-mcp.sh: wrong diagnostic for missing args; got: $out"
  fi
fi

assert_contains "Python SDK reads in a separate process" "$PYPI" '"$consumer" "$PIP_VERSION" "$DB" reopen'
assert_contains "Windows Python SDK reads in a separate process" "$PYPI_WINDOWS" '& $python -I $consumer $Version $db reopen'
assert_contains "Node SDK reads in a separate process" "$NPM" 'node "$consumer" reopen "$WORK" "$VERSION"'
assert_contains "Windows Node SDK reads in a separate process" "$NPM_WINDOWS" 'node $consumer reopen $work $Version'

fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/bin"
cat > "$fixture/bin/npm" <<'SHIM'
#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = init ]; then
  printf '{}\n' > package.json
  exit 0
fi
[ "$1" = install ]
printf 'npm fixture: optional dependency failed to resolve\n'
printf 'NPM_TOKEN=synthetic-private-marker\n'
if [ "${SMOKE_PARTIAL_CREDENTIAL:-0}" = 1 ]; then
  head -c 22000 /dev/zero | tr '\000' x
  printf '\n'
  canary=synthetic-bounded-tail-marker
  printf 'Authorization: Bearer %s\n' "$canary"
  head -c "$((16384 - ${#canary} - 1))" /dev/zero | tr '\000' x
fi
[ "${SMOKE_INSTALL_EXIT:-0}" = 0 ] || exit "$SMOKE_INSTALL_EXIT"
mkdir -p node_modules/fathomdb node_modules/fathomdb-linux-x64-gnu node_modules/fathomdb-linux-arm64-gnu
printf '{"name":"fathomdb","version":"0.8.30","optionalDependencies":{"fathomdb-linux-x64-gnu":"0.8.30"}}\n' > node_modules/fathomdb/package.json
printf '{"name":"fathomdb-linux-x64-gnu","version":"0.8.30","main":"fathomdb.linux-x64-gnu.node"}\n' > node_modules/fathomdb-linux-x64-gnu/package.json
printf 'wrong platform binary\n' > node_modules/fathomdb-linux-arm64-gnu/fathomdb.linux-arm64-gnu.node
SHIM
chmod +x "$fixture/bin/npm"
host_machine="$(uname -sm)"
if [ "$host_machine" = "Linux x86_64" ] && node -e 'process.exit(process.report.getReport().header.glibcVersionRuntime ? 0 : 1)'; then
  result=0
  diagnostic="$(PATH="$fixture/bin:$PATH" bash "$NPM" 0.8.30 2>&1)" || result=$?
  if [ "$result" -ne 0 ] && [[ "$diagnostic" == *"requested=0.8.30 resolved=0.8.30"* ]] \
    && [[ "$diagnostic" == *"optional=fathomdb-linux-x64-gnu expected_version=0.8.30 installed_version=0.8.30"* ]] \
    && [[ "$diagnostic" == *"expected_path="*"/fathomdb.linux-x64-gnu.node"* ]] \
    && [[ "$diagnostic" == *"observed_native=missing"* ]] \
    && [[ "$diagnostic" == *"optional dependency failed to resolve"* ]] \
    && [[ "$diagnostic" != *synthetic-private-marker* ]]; then
    pass "Bash npm smoke rejects a missing matching addon even with a wrong-platform binary installed"
  else
    fail "npm missing-native diagnostic lost version, path, install output or redaction: exit=$result output=$diagnostic"
  fi
  result=0
  diagnostic="$(PATH="$fixture/bin:$PATH" SMOKE_INSTALL_EXIT=43 bash "$NPM" 0.8.30 2>&1)" || result=$?
  if [ "$result" -eq 43 ] && [[ "$diagnostic" == *"optional dependency failed to resolve"* ]] \
    && [[ "$diagnostic" != *synthetic-private-marker* ]]; then
    pass "Bash npm smoke preserves the exact install failure and redacted output"
  else
    fail "npm install failure lost its exit, diagnostic or redaction: exit=$result output=$diagnostic"
  fi
  result=0
  diagnostic="$(PATH="$fixture/bin:$PATH" SMOKE_INSTALL_EXIT=43 SMOKE_PARTIAL_CREDENTIAL=1 \
    bash "$NPM" 0.8.30 2>&1)" || result=$?
  if [ "$result" -eq 43 ] && [[ "$diagnostic" == *"npm install output truncated"* ]] \
    && [[ "$diagnostic" != *synthetic-bounded-tail-marker* ]]; then
    pass "npm log capping cannot expose a partial authorization header"
  else
    fail "npm log capping exposed a partial authorization header or erased the failure"
  fi

  # Behavioral PATH-shim retry + redaction test for npm (P7-02):
  # Attempt 1 fails with transient ETARGET + synthetic secret; attempt 2 fails
  # with non-retryable exit 44. Must retry once, never leak the secret, and
  # return exact final exit 44.
  mkdir -p "$fixture/npm-retry-bin"
  cat > "$fixture/npm-retry-bin/npm" <<'RETRYSHIM'
#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = init ]; then
  printf '{}\n' > package.json
  exit 0
fi
count_file="${SMOKE_NPM_COUNT_FILE:?}"
count=0
if [ -f "$count_file" ]; then count="$(cat "$count_file")"; fi
count=$((count + 1))
printf '%s' "$count" > "$count_file"
if [ "$count" -eq 1 ]; then
  printf 'npm error code ETARGET\n'
  printf 'npm error notarget No matching version found for fathomdb@0.8.30.\n'
  printf 'NPM_TOKEN=synthetic-retry-secret-marker\n'
  exit 1
fi
printf 'npm fixture: permanent failure on attempt %s\n' "$count"
printf 'Authorization: Bearer synthetic-retry-bearer-marker\n'
exit 44
RETRYSHIM
  chmod +x "$fixture/npm-retry-bin/npm"
  npm_count_file="$fixture/npm-attempts.txt"
  result=0
  diagnostic="$(PATH="$fixture/npm-retry-bin:$PATH" \
    SMOKE_NPM_COUNT_FILE="$npm_count_file" \
    FATHOMDB_SMOKE_NPM_INSTALL_ATTEMPTS=3 \
    FATHOMDB_SMOKE_NPM_RETRY_DELAY_SECS=0 \
    bash "$NPM" 0.8.30 2>&1)" || result=$?
  npm_attempts=0
  if [ -f "$npm_count_file" ]; then
    npm_attempts="$(cat "$npm_count_file")"
  fi
  if [ "$result" -eq 44 ] \
    && [ "$npm_attempts" -eq 2 ] \
    && [[ "$diagnostic" == *"retrying"* ]] \
    && [[ "$diagnostic" != *synthetic-retry-secret-marker* ]] \
    && [[ "$diagnostic" != *synthetic-retry-bearer-marker* ]]; then
    pass "Bash npm smoke retries transient ETARGET once and redacts secrets across retries"
  else
    fail "npm transient retry/redaction failed: exit=$result attempts=$npm_attempts output=$diagnostic"
  fi
fi

# Behavioral PATH-shim retry tests for crates.io scripts (P7-02):
mkdir -p "$fixture/crates-retry-bin"
cat > "$fixture/crates-retry-bin/cargo" <<'CARGOSHIM'
#!/usr/bin/env bash
set -euo pipefail
count_file="${SMOKE_CARGO_COUNT_FILE:?}"
count=0
if [ -f "$count_file" ]; then count="$(cat "$count_file")"; fi
count=$((count + 1))
printf '%s' "$count" > "$count_file"
if [ "$1" = "generate-lockfile" ]; then
  if [ "$count" -eq 1 ]; then
    printf 'partial-lockfile-marker\n' > Cargo.lock
    printf 'error: failed to select a version for the requirement `fathomdb-sdk = "=0.8.30"`\n' >&2
    exit 101
  fi
  if [ -e Cargo.lock ]; then
    printf 'FAIL: stale partial Cargo.lock was not removed before retry\n' >&2
    exit 99
  fi
  printf 'fatal non-retryable stop after clean retry\n' >&2
  exit 45
fi
if [ "$1" = "install" ]; then
  if [ "$count" -eq 1 ]; then
    printf 'error: could not find `fathomdb-cli` in registry `crates-io` — no matching package named `fathomdb-cli`\n' >&2
    exit 101
  fi
  printf 'fatal non-retryable stop after crates install retry\n' >&2
  exit 46
fi
exit 1
CARGOSHIM
chmod +x "$fixture/crates-retry-bin/cargo"

cargo_sdk_count="$fixture/cargo-sdk-attempts.txt"
result=0
diagnostic="$(PATH="$fixture/crates-retry-bin:$PATH" \
  SMOKE_CARGO_COUNT_FILE="$cargo_sdk_count" \
  FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS=3 \
  FATHOMDB_SMOKE_CRATES_RETRY_DELAY_SECS=0 \
  bash "$SDK" 0.8.30 2>&1)" || result=$?
cargo_sdk_attempts=0
if [ -f "$cargo_sdk_count" ]; then
  cargo_sdk_attempts="$(cat "$cargo_sdk_count")"
fi
if [ "$result" -eq 45 ] && [ "$cargo_sdk_attempts" -eq 2 ]; then
  pass "smoke-crates-sdk retries transient crates.io propagation and removes partial Cargo.lock"
else
  fail "smoke-crates-sdk retry/cleanup failed: exit=$result attempts=$cargo_sdk_attempts output=$diagnostic"
fi

cargo_cli_count="$fixture/cargo-cli-attempts.txt"
result=0
diagnostic="$(PATH="$fixture/crates-retry-bin:$PATH" \
  SMOKE_CARGO_COUNT_FILE="$cargo_cli_count" \
  FATHOMDB_SMOKE_CRATES_INSTALL_ATTEMPTS=3 \
  FATHOMDB_SMOKE_CRATES_RETRY_DELAY_SECS=0 \
  bash "$CRATES" 0.8.30 2>&1)" || result=$?
cargo_cli_attempts=0
if [ -f "$cargo_cli_count" ]; then
  cargo_cli_attempts="$(cat "$cargo_cli_count")"
fi
if [ "$result" -eq 46 ] && [ "$cargo_cli_attempts" -eq 2 ]; then
  pass "smoke-crates-cli retries transient crates.io index propagation"
else
  fail "smoke-crates-cli retry failed: exit=$result attempts=$cargo_cli_attempts output=$diagnostic"
fi

# Invalid retry env vars fail fast with exit 2.
result=0
diagnostic="$(FATHOMDB_SMOKE_PYPI_RETRY_DELAY_SECS=-1 bash "$PYPI" 0.8.30 2>&1)" || result=$?
if [ "$result" -eq 2 ]; then
  pass "smoke-pypi-wheel rejects negative retry delay with exit 2"
else
  fail "smoke-pypi-wheel should reject negative retry delay with exit 2 (got $result): $diagnostic"
fi

CLI_WHEEL_SH="$SMOKE_DIR/smoke-cli-wheel-migrate.sh"
CLI_WHEEL_PS1="$SMOKE_DIR/smoke-cli-wheel-migrate.ps1"
[ -x "$CLI_WHEEL_SH" ] && pass "smoke-cli-wheel-migrate.sh: executable" || fail "smoke-cli-wheel-migrate.sh: not executable"
assert_contains "smoke-cli-wheel-migrate.sh: set -euo pipefail" "$CLI_WHEEL_SH" 'set -euo pipefail'
assert_contains "smoke-cli-wheel-migrate.sh: mktemp -d" "$CLI_WHEEL_SH" 'mktemp -d'
assert_contains "smoke-cli-wheel-migrate.sh: smoke_complete sentinel" "$CLI_WHEEL_SH" 'smoke_complete=1'
assert_contains "smoke-cli-wheel-migrate.sh: offline wheel install" "$CLI_WHEEL_SH" '--no-deps --no-index'
assert_contains "smoke-cli-wheel-migrate.sh: unset PYTHONPATH" "$CLI_WHEEL_SH" 'unset PYTHONPATH'
assert_contains "smoke-cli-wheel-migrate.ps1: offline wheel install" "$CLI_WHEEL_PS1" '--no-deps --no-index'
assert_contains "smoke-cli-wheel-migrate.ps1: LASTEXITCODE guard" "$CLI_WHEEL_PS1" 'if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }'

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nAll smoke-script structural tests passed\n'
