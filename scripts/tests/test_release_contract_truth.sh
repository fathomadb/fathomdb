#!/usr/bin/env bash
# Regression fixtures for the release-ready native-artifact contract checker.
# The checker deliberately reads only its manifest, workflow, and npm package
# metadata; current public documentation is checked separately after publish.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
CHECKER="${CHECKER_UNDER_TEST:-$REPO_ROOT/scripts/check-release-contract-truth.py}"

TMPROOT="$(mktemp -d)"
trap 'rm -rf "$TMPROOT"' EXIT

make_fixture() {
  local root="$1"
  mkdir -p "$root/.github/workflows" "$root/dev" "$root/src/ts/npm" "$root/scripts/release"
  cp "$REPO_ROOT/Cargo.toml" "$root/Cargo.toml"
  cp "$REPO_ROOT/rust-toolchain.toml" "$root/rust-toolchain.toml"
  cp "$REPO_ROOT/dev/platform-capabilities.json" "$root/dev/"
  cp "$REPO_ROOT/.github/workflows/release.yml" "$root/.github/workflows/"
  cp "$REPO_ROOT/.github/workflows/promote-npm-release.yml" "$root/.github/workflows/"
  cp "$REPO_ROOT/scripts/release/Dockerfile.cli-manylinux-x86_64" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/provision-cli-manylinux-x86_64.sh" "$root/scripts/release/"
  cp -R "$REPO_ROOT/src/ts/npm/." "$root/src/ts/npm/"
}

expect_pass() {
  local root="$1" description="$2"
  if REPO_ROOT="$root" python3 "$CHECKER" >/dev/null; then
    printf 'PASS  %s\n' "$description"
  else
    printf 'FAIL  %s\n' "$description" >&2
    exit 1
  fi
}

expect_fail() {
  local root="$1" description="$2"
  if REPO_ROOT="$root" python3 "$CHECKER" >/dev/null 2>&1; then
    printf 'FAIL  %s\n' "$description" >&2
    exit 1
  fi
  printf 'PASS  %s\n' "$description"
}

FIXTURE="$TMPROOT/fixture"
make_fixture "$FIXTURE"
expect_pass "$FIXTURE" 'baseline release-ready contract agrees'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/dev/platform-capabilities.json" <<'PY'
import json
from pathlib import Path
import sys

path = Path(sys.argv[1])
manifest = json.loads(path.read_text())
manifest["release"] = "0.8.22"
path.write_text(json.dumps(manifest, indent=2) + "\n")
PY
expect_pass "$FIXTURE" 'candidate package versions follow the workspace version, not published manifest history'

for canonical_cuda_mutation in missing skipped aggregate-bypass candidate-bundle; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$canonical_cuda_mutation" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
mutation = sys.argv[2]
text = path.read_text()

if mutation == 'missing':
    text = text.replace('  build-cuda-linux-x64-gnu:\n', '  build-cuda-linux-x64-gnu-removed:\n', 1)
elif mutation == 'skipped':
    start = text.index('  build-cuda-linux-x64-gnu:\n')
    end = text.index('  all-builds-passed:\n', start)
    block = text[start:end]
    block = block.replace(
        "    if: ${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true }}\n",
        "    if: ${{ false }}\n",
        1,
    )
    text = text[:start] + block + text[end:]
elif mutation == 'aggregate-bypass':
    text = text.replace(
        "needs.build-cuda-linux-x64-gnu.result == 'success'",
        "needs.cuda-package-rehearsal.result == 'success'",
        1,
    )
elif mutation == 'candidate-bundle':
    insertion = '''      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c # v8.0.1
        with:
          name: cuda-package-rehearsal
          path: candidate-rehearsal
'''
    text = text.replace('  publish-pypi:\n', '  publish-pypi:\n' + insertion, 1)
else:
    raise SystemExit(f'unknown mutation: {mutation}')

path.write_text(text)
PY
  expect_fail "$FIXTURE" "rejects canonical CUDA producer mutation: $canonical_cuda_mutation"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  cuda-package-rehearsal:\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks the sole trusted Linux x64 CUDA package producer")
path.write_text(text.replace(needle, "  cuda-package-rehearsal-removed:\n", 1))
PY
expect_fail "$FIXTURE" 'rejects removal of the sole trusted Linux x64 CUDA package producer'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "        include:\n          - runner: ubuntu-24.04-arm\n"
replacement = (
    "        include:\n"
    "          - runner: ubuntu-latest\n"
    "            target: x86_64-unknown-linux-gnu\n"
    "            manylinux: \"2_28\"\n"
    "          - runner: ubuntu-24.04-arm\n"
)
start = text.index("  build-python:\n")
end = text.index("  build-napi:\n", start)
build_python = text[start:end]
if build_python.count(needle) != 1:
    raise SystemExit("test fixture lacks the build-python matrix insertion point")
path.write_text(text[:start] + build_python.replace(needle, replacement, 1) + text[end:])
PY
expect_fail "$FIXTURE" 'rejects restoration of the ordinary CPU Linux x64 wheel producer'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = (
    "  github-release:\n"
    "    runs-on: ubuntu-latest\n"
)
start = text.index(needle)
end = text.index("  record-v0820-partial-registry-recovery:\n", start)
block = text[start:end]
dependency = (
    "    needs:\n"
    "      - promote-npm-latest\n"
)
if block.count(dependency) != 1:
    raise SystemExit("test fixture no longer contains the github-release promotion dependency")
path.write_text(text[:start] + block.replace(dependency, "    needs: publish-npm\n", 1) + text[end:])
PY
expect_fail "$FIXTURE" 'rejects a GitHub Release that bypasses npm latest promotion'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  post-publish-smoke:\n    runs-on: ubuntu-latest\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the shared release-ready smoke job")
path.write_text(text.replace(needle, needle + "    continue-on-error: true\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a release-ready smoke job that continues after failure'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "      - name: Smoke AArch64 Python wheel\n        run: bash scripts/release/smoke/smoke-pypi-wheel.sh \"${{ steps.ver.outputs.version }}\"\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the AArch64 Python smoke step")
path.write_text(text.replace(needle, needle.replace("        run:", "        continue-on-error: true\n        run:"), 1))
PY
expect_fail "$FIXTURE" 'rejects a release-ready smoke step that continues after failure'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  post-publish-smoke-darwin-x64:\n    runs-on: macos-15-intel\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the Darwin x64 smoke job")
path.write_text(text.replace(needle, needle + "    continue-on-error: ${{ inputs.dry_run != true }}\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a dynamic release-ready smoke continuation'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.post-publish-smoke-win32-x64.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the Windows smoke success guard")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects an npm promotion missing one smoke success guard'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.promote-npm-latest.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the GitHub Release guard")
path.write_text(text.replace(needle, " && !cancelled()" + needle, 1))
PY
expect_fail "$FIXTURE" 'rejects a GitHub Release success-bypass condition'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.promote-npm-latest.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the GitHub Release guard")
path.write_text(text.replace(needle, " && !(success())" + needle, 1))
PY
expect_fail "$FIXTURE" 'rejects a GitHub Release parenthesized success-bypass condition'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.promote-npm-latest.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the GitHub Release guard")
path.write_text(text.replace(needle, " && ! ( success() )" + needle, 1))
PY
expect_fail "$FIXTURE" 'rejects a spaced parenthesized success-bypass condition'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  github-release:\n")
end = text.index("  record-v0820-partial-registry-recovery:\n", start)
block = text[start:end]
needle = "inputs.candidate_commit == '' && "
if block.count(needle) != 1:
    raise SystemExit("test fixture no longer contains the candidate-free GitHub Release guard")
path.write_text(text[:start] + block.replace(needle, "", 1) + text[end:])
PY
expect_fail "$FIXTURE" 'rejects a GitHub Release reachable from an unmerged candidate dispatch'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "    runs-on: ${{ matrix.runner }}\n"
if text.count(needle) != 5:
    raise SystemExit("test fixture no longer contains all five matrix runner bindings")
path.write_text(text.replace(needle, "    runs-on: ubuntu-latest\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a build matrix that ignores matrix.runner'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  build-python-mcp:\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-python-mcp")
path.write_text(text.replace(needle, "  build-python-mcp-removed:\n", 1))
PY
expect_fail "$FIXTURE" 'rejects removal of build-python-mcp'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "          pattern: python-mcp-dist-*\n"
if text.count(needle) != 2:
    raise SystemExit("test fixture lacks both python-mcp-dist-* artifact downloads")
path.write_text(text.replace(needle, "          pattern: python-dist-*\n", 1))
PY
expect_fail "$FIXTURE" 'rejects publish-pypi omitting python-mcp-dist-* download'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "          pattern: mcp-*\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks github-release mcp-* download")
path.write_text(text.replace(needle, "          pattern: mcp-missing-*\n", 1))
PY
expect_fail "$FIXTURE" 'rejects github-release omitting mcp-* download'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  build-python-cli:\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-python-cli")
path.write_text(text.replace(needle, "  build-python-cli-removed:\n", 1))
PY
expect_fail "$FIXTURE" 'rejects removal of build-python-cli'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.build-python-cli.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-python-cli gate condition")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects all-builds-passed missing build-python-cli success guard'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "          pattern: python-cli-dist-*\n"
if text.count(needle) != 2:
    raise SystemExit("test fixture lacks both python-cli-dist-* artifact downloads")
path.write_text(text.replace(needle, "          pattern: python-dist-*\n", 1))
PY
expect_fail "$FIXTURE" 'rejects publish-pypi omitting python-cli-dist-* download'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  build-inspector:\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-inspector")
path.write_text(text.replace(needle, "  build-inspector-removed:\n", 1))
PY
expect_fail "$FIXTURE" 'rejects removal of build-inspector'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.build-inspector.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-inspector gate condition")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects all-builds-passed missing build-inspector success guard'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  github-release:\n")
end = text.index("  record-v0820-partial-registry-recovery:\n", start)
block = text[start:end]
needle = "          name: inspector-linux-x64-gnu\n"
if block.count(needle) != 1:
    raise SystemExit("test fixture lacks github-release inspector-linux-x64-gnu download")
path.write_text(text[:start] + block.replace(needle, "          name: inspector-missing\n", 1) + text[end:])
PY
expect_fail "$FIXTURE" 'rejects github-release omitting inspector-linux-x64-gnu download'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  build-cli-release:\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-cli-release")
path.write_text(text.replace(needle, "  build-cli-release-removed:\n", 1))
PY
expect_fail "$FIXTURE" 'rejects removal of build-cli-release'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && needs.build-cli-release.result == 'success'"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks build-cli-release gate condition")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects all-builds-passed missing build-cli-release success guard'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  github-release:\n")
end = text.index("  record-v0820-partial-registry-recovery:\n", start)
block = text[start:end]
needle = "          pattern: cli-release-*\n"
if block.count(needle) != 1:
    raise SystemExit("test fixture lacks github-release cli-release-* download")
path.write_text(text[:start] + block.replace(needle, "          pattern: cli-missing-*\n", 1) + text[end:])
PY
expect_fail "$FIXTURE" 'rejects github-release omitting cli-release-* download'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  build-cli-release:\n")
end = text.index("\n  build-napi:\n", start)
block = text[start:end]
needle = "--features default-embedder"
if needle not in block:
    raise SystemExit("test fixture build-cli-release lacks --features default-embedder")
path.write_text(text[:start] + block.replace(needle, "") + text[end:])
PY
expect_fail "$FIXTURE" 'rejects build-cli-release omitting --features default-embedder'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  build-cli-release:\n")
end = text.index("\n  build-napi:\n", start)
block = text[start:end]
needle = "if-no-files-found: error"
if needle not in block:
    raise SystemExit("test fixture build-cli-release lacks if-no-files-found: error")
path.write_text(text[:start] + block.replace(needle, "if-no-files-found: warn") + text[end:])
PY
expect_fail "$FIXTURE" 'rejects build-cli-release without if-no-files-found: error'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  build-cli-release:\n")
end = text.index("\n  build-napi:\n", start)
block = text[start:end]
needle = "uses: ./.github/actions/upload-artifact-retry"
if needle not in block:
    raise SystemExit("test fixture build-cli-release lacks upload-artifact-retry")
path.write_text(text[:start] + block.replace(needle, "uses: actions/upload-artifact@v7") + text[end:])
PY
expect_fail "$FIXTURE" 'rejects build-cli-release without upload-artifact-retry'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  publish-npm:\n")
end = text.index("\n  wait-for-package-registry-visibility:\n", start)
block = text[start:end]
needle = "npm install --global npm@11.21.0"
if needle not in block:
    raise SystemExit("test fixture publish-npm lacks npm@11.21.0 pin")
path.write_text(text[:start] + block.replace(needle, "true") + text[end:])
PY
expect_fail "$FIXTURE" 'rejects npm publish job omitting npm@11.21.0 pin'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  publish-npm-platform-win32-x64-msvc:\n")
end = text.index("\n  publish-npm:\n", start)
block = text[start:end]
needle = 'npm prefix -g | tr -d \'\\r\' >> "$GITHUB_PATH"'
if needle not in block:
    raise SystemExit("test fixture win32 publish job lacks GITHUB_PATH export")
path.write_text(text[:start] + block.replace(needle, "true") + text[end:])
PY
expect_fail "$FIXTURE" 'rejects Windows npm publish job omitting GITHUB_PATH prefix export'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/promote-npm-release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " && inputs.release_version != '0.8.38'"
if needle not in text:
    raise SystemExit("test fixture promote-npm-release.yml lacks 0.8.38 historical exclusion")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects promote-npm-release.yml dropping historical cli-release-* exclusion'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/Dockerfile.cli-manylinux-x86_64" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "ARG RUST_VERSION=1.95.0\n"
if needle not in text:
    raise SystemExit("test fixture Dockerfile.cli-manylinux-x86_64 lacks RUST_VERSION")
path.write_text(text.replace(needle, "ARG RUST_VERSION=1.94.0\n", 1))
PY
expect_fail "$FIXTURE" 'rejects Dockerfile.cli-manylinux-x86_64 Rust version drift'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/provision-cli-manylinux-x86_64.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "CLI_GCC_RPM='gcc-toolset-13-gcc-13.3.1-2.2.el8_10.x86_64'\n"
if needle not in text:
    raise SystemExit("test fixture provision-cli-manylinux-x86_64.sh lacks CLI_GCC_RPM")
path.write_text(text.replace(needle, "CLI_GCC_RPM='gcc-toolset-13-gcc-13.3.0-1.el8.x86_64'\n", 1))
PY
expect_fail "$FIXTURE" 'rejects provision-cli-manylinux-x86_64.sh GCC RPM drift'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
start = text.index("  build-cli-release:\n")
end = text.index("\n  build-napi:\n", start)
block = text[start:end]
needle = "RUSTUP_TOOLCHAIN=1.95.0-x86_64-unknown-linux-gnu"
if needle not in block:
    raise SystemExit("test fixture build-cli-release lacks x86_64 RUSTUP_TOOLCHAIN")
path.write_text(text[:start] + block.replace(needle, "RUSTUP_TOOLCHAIN=1.94.0-x86_64-unknown-linux-gnu") + text[end:])
PY
expect_fail "$FIXTURE" 'rejects build-cli-release RUSTUP_TOOLCHAIN drift'

make_fixture "$FIXTURE"
sed -i '/target: aarch64-apple-darwin/d' "$FIXTURE/.github/workflows/release.yml"
expect_fail "$FIXTURE" 'rejects a missing native build target'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "          - runner: windows-latest\n            target: x86_64-pc-windows-msvc\n            label: win32-x64-msvc\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one Windows N-API row")
path.write_text(text.replace(needle, needle + needle))
PY
expect_fail "$FIXTURE" 'rejects a duplicate native build row'

make_fixture "$FIXTURE"
sed -i '0,/label: darwin-arm64/s//label: darwin-x64/' "$FIXTURE/.github/workflows/release.yml"
expect_fail "$FIXTURE" 'rejects a wrong N-API label'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "      - name: Publish fathomdb-native-win32-x64-msvc\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one Windows package publish label")
path.write_text(text.replace(needle, "      - name: Publish incorrect-windows-package\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a Windows publish label that disagrees with package metadata'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'smoke-${{ matrix.smoke }}.sh'
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one shared smoke command")
path.write_text(text.replace(needle, "smoke-crates-cli.sh", 1))
PY
expect_fail "$FIXTURE" 'rejects a shared Linux smoke matrix that does not execute its selected smoke'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '      - run: bash scripts/release/smoke/smoke-pypi-wheel.sh "${{ steps.ver.outputs.version }}"\n'
if text.count(needle) != 2:
    raise SystemExit("test fixture no longer contains both direct Unix wheel-smoke commands")
path.write_text(text.replace(needle, needle.replace("bash", "echo", 1), 1))
PY
expect_fail "$FIXTURE" 'rejects a direct platform smoke that merely mentions a wheel command'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "  post-publish-smoke-darwin-x64:\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one Darwin x64 smoke job")
path.write_text(text.replace(needle, "  smoke-darwin-x64-removed:\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a missing actual-runner platform smoke'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "    needs: [wait-for-package-registry-visibility]\n"
if text.count(needle) != 3:
    raise SystemExit("test fixture no longer contains three inline platform-smoke dependencies")
path.write_text(text.replace(needle, "    needs: [publish-npm]\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a platform smoke bypassing registry visibility'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "python3 control-plane/scripts/release/wait-for-registry-version.py wait-release"
if text.count(needle) != 1:
    raise SystemExit("test fixture lacks the recovery-safe registry helper invocation")
path.write_text(text.replace(needle, "python3 release-source/scripts/release/wait-for-registry-version.py wait-release", 1))
PY
expect_fail "$FIXTURE" 'rejects executing the visibility helper from the immutable v0.8.20 tag'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "      - post-publish-smoke-win32-x64\n"
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one Windows promotion need")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects a missing platform promotion dependency'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'run: python3 scripts/release/promote-npm-latest.py "${RELEASE_TAG#v}"'
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one main-package promotion command")
path.write_text(text.replace(needle, needle.replace("${RELEASE_TAG#v}", "fathomdb-linux-x64-gnu@${RELEASE_TAG#v}", 1)))
PY
expect_fail "$FIXTURE" 'rejects a latest promotion of a platform package'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '        run: python3 scripts/release/promote-npm-latest.py "${RELEASE_TAG#v}"\n'
if text.count(needle) != 1:
    raise SystemExit("test fixture no longer contains exactly one direct main-package promotion")
extra = (
    "      - name: Mutant platform promotion\n"
    "        run: |\n"
    '          npm dist-tag add "fathomdb-darwin-x64@${RELEASE_TAG#v}" latest\n'
)
path.write_text(text.replace(needle, needle + extra, 1))
PY
expect_fail "$FIXTURE" 'rejects a block-style extra platform-package promotion'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/dev/platform-capabilities.json" <<'PY'
import json
from pathlib import Path
import sys

path = Path(sys.argv[1])
manifest = json.loads(path.read_text())
for platform in manifest["platforms"]:
    if platform["triple"] == "linux-x64-musl":
        platform["status"] = "release-ready"
        break
else:
    raise SystemExit("test fixture lacks linux-x64-musl")
path.write_text(json.dumps(manifest, indent=2) + "\n")
PY
expect_fail "$FIXTURE" 'rejects musl becoming release-ready'

# CAR-1 negative fixture: sibling step carries 0.8.38 exclusion while cli-release-* step omits it.
make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/promote-npm-release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
mcp_if = "        if: ${{ inputs.release_version != '0.8.30' && inputs.release_version != '0.8.31' }}\n        with:\n          run-id: ${{ inputs.release_run_id }}\n          github-token: ${{ github.token }}\n          pattern: mcp-*"
if text.count(mcp_if) != 1:
    raise SystemExit("test fixture lacks expected mcp-* step in promote-npm-release.yml")
text = text.replace(
    mcp_if,
    mcp_if.replace(
        "inputs.release_version != '0.8.31'",
        "inputs.release_version != '0.8.31' && inputs.release_version != '0.8.38'",
        1,
    ),
    1,
)
cli_excl = " && inputs.release_version != '0.8.38' }}\n        with:\n          run-id: ${{ inputs.release_run_id }}\n          github-token: ${{ github.token }}\n          pattern: cli-release-*"
if text.count(cli_excl) != 1:
    raise SystemExit("test fixture lacks expected cli-release-* exclusion in promote-npm-release.yml")
text = text.replace(
    cli_excl,
    cli_excl.replace(" && inputs.release_version != '0.8.38'", "", 1),
    1,
)
path.write_text(text)
PY
expect_fail "$FIXTURE" 'rejects promote-npm-release.yml when sibling step holds 0.8.38 exclusion instead of cli-release-* step'

# CAR-1 positive fixture: valid YAML placing if: before uses: inside the cli-release-* step.
make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/promote-npm-release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
old_step = (
    "      - uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c # v8.0.1\n"
    "        if: ${{ inputs.release_version != '0.8.30' && inputs.release_version != '0.8.31' && inputs.release_version != '0.8.32' && inputs.release_version != '0.8.33' && inputs.release_version != '0.8.34' && inputs.release_version != '0.8.35' && inputs.release_version != '0.8.36' && inputs.release_version != '0.8.37' && inputs.release_version != '0.8.38' }}\n"
)
new_step = (
    "      - if: ${{ inputs.release_version != '0.8.30' && inputs.release_version != '0.8.31' && inputs.release_version != '0.8.32' && inputs.release_version != '0.8.33' && inputs.release_version != '0.8.34' && inputs.release_version != '0.8.35' && inputs.release_version != '0.8.36' && inputs.release_version != '0.8.37' && inputs.release_version != '0.8.38' }}\n"
    "        uses: actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c # v8.0.1\n"
)
if text.count(old_step) != 1:
    raise SystemExit("test fixture lacks expected cli-release-* step header in promote-npm-release.yml")
path.write_text(text.replace(old_step, new_step, 1))
PY
expect_pass "$FIXTURE" 'accepts promote-npm-release.yml cli-release-* step with if: placed before uses:'

printf '\nAll release-contract-truth tests passed\n'
