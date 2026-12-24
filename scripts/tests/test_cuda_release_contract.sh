#!/usr/bin/env bash
# Regression fixtures for the Linux CUDA release-contract checker.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
CHECKER="${CHECKER_UNDER_TEST:-$REPO_ROOT/scripts/check-cuda-release-contract.py}"

TMPROOT="$(mktemp -d)"
trap 'rm -rf "$TMPROOT"' EXIT

make_fixture() {
  local root="$1"
  mkdir -p "$root/.github/workflows" "$root/.github/actions/upload-artifact-retry" "$root/scripts/lib" "$root/scripts/release" "$root/src/rust/crates/fathomdb-napi" "$root/src/ts" "$root/dev/release"
  cp "$REPO_ROOT/Cargo.toml" "$REPO_ROOT/Cargo.lock" "$root/"
  cp "$REPO_ROOT/scripts/pinned-override-rot.json" "$root/scripts/"
  cp "$REPO_ROOT/.github/workflows/release.yml" "$root/.github/workflows/"
  cp "$REPO_ROOT/.github/actions/upload-artifact-retry/action.yml" "$root/.github/actions/upload-artifact-retry/"
  cp "$REPO_ROOT/scripts/verify-release-gates.sh" "$root/scripts/"
  cp "$REPO_ROOT/scripts/release/cuda-artifact-contract.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/build-napi-cuda.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/build-python-cuda-tegra.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/build-napi-cuda-tegra.sh" "$root/scripts/release/"
  mkdir -p "$root/src/ts/npm/linux-arm64-gnu" "$root/src/ts/npm-tegra/linux-arm64-gnu-tegra"
  cp "$REPO_ROOT/src/ts/npm/linux-arm64-gnu/package.json" "$root/src/ts/npm/linux-arm64-gnu/"
  cp "$REPO_ROOT/src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json" "$root/src/ts/npm-tegra/linux-arm64-gnu-tegra/"
  cp "$REPO_ROOT/scripts/release/cuda-preflight.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/inspect-cuda-artifacts.py" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/lib/cuda-gpu-selection.sh" "$root/scripts/lib/"
  cp "$REPO_ROOT/scripts/release/cuda-image-attestation.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/cuda-preflight-witness.schema.json" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/verify-cuda-preflight-witness.py" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/verify-cuda-unmerged-candidate.py" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/verify-cuda-unmerged-receipt.py" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/cuda-unmerged-route-receipt.schema.json" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/cuda-package-rehearsal.schema.json" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/verify-cuda-package-rehearsal.py" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/cuda-package-rehearsal.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/cuda-package-rehearsal-smoke.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/seal-cuda-cli-archive.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/Dockerfile.cuda-manylinux" "$root/scripts/release/"
  cp "$REPO_ROOT/scripts/release/provision-cuda-manylinux.sh" "$root/scripts/release/"
  cp "$REPO_ROOT/src/rust/crates/fathomdb-napi/Cargo.toml" "$root/src/rust/crates/fathomdb-napi/"
  cp "$REPO_ROOT/src/ts/package.json" "$root/src/ts/"
  mkdir -p "$root/src/python"
  cp "$REPO_ROOT/src/python/pyproject.toml" "$root/src/python/"
  cp "$REPO_ROOT/dev/release/cuda-unmerged-candidates.json" "$root/dev/release/"
  cp "$REPO_ROOT/dev/release/cuda-unmerged-candidates.schema.json" "$root/dev/release/"
  cp "$REPO_ROOT/dev/release/cuda-protection-baseline.json" "$root/dev/release/"
}

require_provisioning_assets() {
  local file
  for file in \
    "$REPO_ROOT/scripts/release/Dockerfile.cuda-manylinux" \
    "$REPO_ROOT/scripts/release/provision-cuda-manylinux.sh"; do
    if [ ! -f "$file" ]; then
      printf 'FAIL  missing reproducible CUDA provisioning asset: %s\n' "$file" >&2
      exit 1
    fi
  done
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

# The checker must fail for the stated reason: its stderr must contain the
# expected message, not merely exit nonzero.
expect_fail_with() {
  local root="$1" message="$2" description="$3" output
  if output="$(REPO_ROOT="$root" python3 "$CHECKER" 2>&1)"; then
    printf 'FAIL  %s (the checker passed)\n' "$description" >&2
    exit 1
  fi
  if ! grep -Fq -- "$message" <<<"$output"; then
    printf 'FAIL  %s (expected %s; got: %s)\n' "$description" "$message" "$output" >&2
    exit 1
  fi
  printf 'PASS  %s\n' "$description"
}

assert_unmerged_control_plane() {
  local root="$1"
  REPO_ROOT="$root" python3 "$CHECKER" >/dev/null
}

require_provisioning_assets

# The CUDA contract checker is part of the Python 3.10 release-tooling
# envelope. `datetime.UTC` was introduced in Python 3.11, so use the
# long-standing `timezone.utc` spelling instead.
if grep -Fq 'from datetime import UTC, datetime' "$CHECKER" \
  || ! grep -Fq 'from datetime import datetime, timezone' "$CHECKER" \
  || ! grep -Fq 'datetime.now(timezone.utc)' "$CHECKER"; then
  printf 'FAIL  CUDA release-contract checker must remain compatible with Python 3.10\n' >&2
  exit 1
fi
printf 'PASS  CUDA release-contract checker remains Python 3.10 compatible\n'

# The verifier's eligibility decision is inline in the trusted workflow. A
# candidate can alter its ordinary release-gate script without making the
# self-hosted job eligible.
assert_unmerged_control_plane "$REPO_ROOT"
printf 'PASS  hosted CUDA verifier is main-owned and candidate-independent\n'

FIXTURE="$TMPROOT/fixture"
make_fixture "$FIXTURE"
expect_pass "$FIXTURE" 'baseline CUDA contract agrees'

# Development npm metadata must not change the sealed Tegra runtime.
ROLE_FIXTURE="$TMPROOT/development-npm"
make_fixture "$ROLE_FIXTURE"
python3 - "$ROLE_FIXTURE/src/ts/package.json" <<'PY_ROLE'
import json
from pathlib import Path
import sys

path = Path(sys.argv[1])
package = json.loads(path.read_text())
package["packageManager"] = "npm@11.21.0"
path.write_text(json.dumps(package))
PY_ROLE
expect_pass "$ROLE_FIXTURE" 'Tegra release pins are independent of the development npm manifest'
if ! grep -Fxq "export CUDA_TEGRA_NAPI_FEATURES='embed-cuda,rerank-cuda,tegra-pool'" \
  "$FIXTURE/scripts/release/cuda-artifact-contract.sh"; then
  printf '%s\n' 'FAIL  Tegra N-API artifact must include the private pool' >&2
  exit 1
fi

if grep -Fq 'bash candidate/scripts/release/cuda-package-rehearsal' "$REPO_ROOT/.github/workflows/release.yml" \
  || grep -Fq 'bash scripts/release/cuda-package-rehearsal-smoke.sh' "$REPO_ROOT/.github/workflows/release.yml"; then
  printf 'FAIL  Slice 20 self-hosted rehearsal must execute only trusted control-plane helpers\n' >&2
  exit 1
fi
printf 'PASS  Slice 20 self-hosted rehearsal executes only trusted control-plane helpers\n'

# The canonical tag build sends only the two publisher inputs off the
# self-hosted GPU machine. In particular, setup-node must not archive the
# runner's shared npm cache: that cache is not a release artifact and can be
# far larger than the wheel and .node bytes this job actually produces.
python3 - "$REPO_ROOT/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import re
import sys

text = Path(sys.argv[1]).read_text(encoding="utf-8")
match = re.search(
    r"^  build-cuda-linux-x64-gnu:\n(?P<body>.*?)(?=^  # Cross-ecosystem gate:)",
    text,
    re.MULTILINE | re.DOTALL,
)
if match is None:
    raise SystemExit("canonical CUDA build job is missing")
body = match.group("body")

node = re.search(
    r"actions/setup-node@[^\n]*\n(?P<with>        with:\n(?:          [^\n]*\n)+)",
    body,
)
if node is None or "package-manager-cache: false\n" not in node.group("with"):
    raise SystemExit("canonical CUDA build must disable setup-node package-manager cache saves")

uploads = re.findall(
    r"uses: \./\.github/actions/upload-artifact-retry\n        with:\n(?P<with>(?:          [^\n]*\n)+)",
    body,
)
expected = {
    "name: python-dist-x86_64-unknown-linux-gnu\npath: cuda-canonical-artifacts/python/*.whl\nif-no-files-found: error\n",
    "name: napi-linux-x64-gnu\npath: cuda-canonical-artifacts/napi/fathomdb.linux-x64-gnu.node\nif-no-files-found: error\n",
}
actual = {part.replace("          ", "") for part in uploads}
if actual != expected:
    raise SystemExit(f"canonical CUDA build must upload only publisher inputs; got {actual!r}")
PY
printf 'PASS  canonical CUDA build uploads only publisher inputs without caching the host npm store\n'

# R25-CUDA-LOAD: a "driverless" CPU proof is invalid if its container has a
# CUDA runtime mount or dynamic-library search path. The installed module must
# be able to load before runtime policy has a chance to select CPU.
python3 - "$REPO_ROOT/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

text = Path(sys.argv[1]).read_text(encoding="utf-8")
start = text.index("printf 'cuda-preflight: prove the installed Python wheel defaults to CPU in a driverless container\\n'")
end = text.index("run_forced_python()", start)
driverless = text[start:end]
for forbidden in (
    'dst=/opt/cuda/lib64,readonly',
    'dst=/usr/lib/x86_64-linux-gnu/libcudart.so.12,readonly',
    'LD_LIBRARY_PATH=/opt/cuda/lib64',
    'LD_LIBRARY_PATH=/usr/local/cuda/lib64',
):
    if forbidden in driverless:
        raise SystemExit(f"driverless CPU smoke must not expose CUDA runtime: {forbidden}")
PY
printf 'PASS  driverless CPU preflight smokes expose no CUDA runtime library\n'

# Slice 80.7: the Tegra wrapper stages only metadata, stamps +tegra, proves
# both wheel surfaces, and prints the concrete install command after success.
python3 - "$REPO_ROOT/scripts/release/build-python-cuda-tegra.sh" <<'PY'
from pathlib import Path
import sys

text = Path(sys.argv[1]).read_text()
required = (
    '--base-version)',
    'BASE_VERSION="$2"',
    'TEGRA_LOCAL_VERSION="${BASE_VERSION}+tegra"',
    'mktemp -d',
    'Version: ${TEGRA_LOCAL_VERSION}',
    'python -m pip install $WHEEL',
    "printf '%q' \"$WHEEL\"",
)
missing = [needle for needle in required if needle not in text]
if missing:
    raise SystemExit(f"Slice 80.7 Tegra metadata/install contract missing: {missing}")
PY
printf 'PASS  Slice 80.7 Tegra wrapper stamps and proves local-version metadata\n'

# Execute the wrapper's actual staging/build block, stopping at the compiler
# boundary. Source replacement must survive staging outside the checkout.
python3 - "$REPO_ROOT" "$TMPROOT" <<'PYTEST'
import os
from pathlib import Path
import shutil
import subprocess
import sys

root, work = map(Path, sys.argv[1:])
fixture = work / "source checkout with spaces"
(fixture / ".cargo").mkdir(parents=True)
(fixture / "src/python").mkdir(parents=True)
shutil.copy2(root / ".cargo/config.toml", fixture / ".cargo/config.toml")
shutil.copy2(root / "src/python/pyproject.toml", fixture / "src/python/pyproject.toml")
source = (root / "scripts/release/build-python-cuda-tegra.sh").read_text()
block = source[source.index('mkdir -p "$OUT_DIR"'):source.index('# Use shell globbing')]
probe_bin = work / "probe bin"
probe_bin.mkdir()
probe = probe_bin / "maturin"
probe.write_text("#!" + sys.executable + "\n" + r'''
import os
from pathlib import Path
import sys

args = sys.argv[1:]
root = Path(os.environ["REPO_ROOT"])
assert args[0] == "build", args
cwd = Path.cwd()
config = cwd / ".cargo/config.toml"
assert config.is_file(), "staged maturin metadata lost discoverable Cargo source config"
assert config.read_bytes() == Path(os.environ["EXPECTED_CONFIG"]).read_bytes()
assert "--" not in args, "Cargo config must not be forwarded as Rustc arguments"
assert "--locked" in args and "--release" in args, args
observer = os.environ["OBSERVER"] == "1"
assert ("--offline" in args) == observer, args
features = args[args.index("--features") + 1]
assert features == "pyo3/extension-module,embed-cuda,rerank-cuda,tegra-pool" + (",cuda-pool-observer" if observer else ""), features
assert root not in cwd.parents, cwd
metadata = (cwd / "pyproject.toml").read_text()
assert 'version = "0.8.29+tegra"' in metadata
assert f'manifest-path = "{root}/src/rust/crates/fathomdb-py/Cargo.toml"' in metadata
print("staged-source-config-ok")
sys.exit(78)
''')
probe.chmod(0o755)
for observer in (False, True):
    env = dict(os.environ, REPO_ROOT=str(fixture), SOURCE_PYTHON=str(fixture / "src/python"),
               OUT_DIR=str(work / "wheel output"), BASE_VERSION="0.8.29", INTERPRETER=sys.executable,
               EXPECTED_CONFIG=str(root / ".cargo/config.toml"), OBSERVER=str(int(observer)),
               PATH=str(probe_bin) + os.pathsep + os.environ["PATH"])
    features = "pyo3/extension-module,embed-cuda,rerank-cuda,tegra-pool"
    if observer:
        features += ",cuda-pool-observer"
    env.update(CUDA_PYTHON_FEATURES_TEGRA=features, CUDA_TEGRA_WHEEL_COMPATIBILITY="linux")
    flags = "BUILD_CARGO_FLAGS=(--locked" + (" --offline" if observer else "") + ")\n"
    result = subprocess.run(["bash", "-euc", flags + block], env=env, text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    assert result.returncode == 78 and "staged-source-config-ok" in result.stdout, result.stdout
PYTEST
printf 'PASS  staged Tegra wheel build retains exact Cargo sources and shipping/observer flags\n'

# A Tegra wheel may not leave CUDA Runtime imports unresolved: the Python
# loader otherwise accepts a wheel that fails on its first import unless a
# host CUDA library happens to be preloaded. The wrapper must inspect the
# extracted extension and prove a fresh wheel imports with build-time CUDA
# paths removed.
python3 - "$REPO_ROOT/scripts/release/build-python-cuda-tegra.sh" <<'PY'
from pathlib import Path
import sys

text = Path(sys.argv[1]).read_text()
required = (
    'check-tegra-wheel-linkage.sh" "$EXTENSION"',
    '-m venv "$RUNTIME_VENV"',
    'cd "$RUNTIME_VENV"',
    'env -u LD_LIBRARY_PATH -u LIBRARY_PATH',
    'import fathomdb',
)
missing = [needle for needle in required if needle not in text]
if missing:
    raise SystemExit(
        'Tegra wrapper lacks the static-CUDART artifact/import proof: '
        + repr(missing)
    )
PY
printf 'PASS  Tegra wrapper rejects unresolved or dynamically loaded CUDA Runtime symbols\n'

SPACE_WHEEL='/tmp/fathomdb wheel;literal.whl'
QUOTED_WHEEL="$(printf '%q' "$SPACE_WHEEL")"
ROUND_TRIP="$(bash -c "set -- python -m pip install $QUOTED_WHEEL; printf '%s' \"\$5\"")"
if [ "$ROUND_TRIP" = "$SPACE_WHEEL" ]; then
  printf 'PASS  Slice 80.7 final wheel-install command preserves a space/metacharacter path\n'
else
  printf 'FAIL  Slice 80.7 final wheel-install command did not preserve a quoted wheel path\n' >&2
  exit 1
fi

if grep -Fq 'exec env -i PATH=/opt/python/cp311-cp311/bin:/usr/local/bin:/usr/bin:/bin HOME=/tmp/unavailable HF_HOME=/fathomdb-hf XDG_CACHE_HOME=/fathomdb-product-cache LD_LIBRARY_PATH=/usr/local/cuda/lib64 FATHOMDB_EMBED_DEVICE=cuda:0' \
  "$REPO_ROOT/scripts/release/cuda-package-rehearsal-smoke.sh" \
  && grep -Fq 'exec env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=/tmp/unavailable HF_HOME=/fathomdb-hf XDG_CACHE_HOME=/fathomdb-product-cache LD_LIBRARY_PATH=/usr/local/cuda/lib64 FATHOMDB_EMBED_DEVICE=cuda:0 node' \
  "$REPO_ROOT/scripts/release/cuda-package-rehearsal-smoke.sh"; then
  printf 'PASS  Slice 20 GPU PID attestations exec the actual Python and Node runtimes\n'
else
  printf 'FAIL  Slice 20 GPU PID attestations must exec the actual Python and Node runtimes\n' >&2
  exit 1
fi

python_cpu_smoke="$(sed -n '/docker run --rm --network none/,/write_cpu python/p' "$REPO_ROOT/scripts/release/cuda-package-rehearsal-smoke.sh")"
if grep -Fq 'test ! -e /dev/nvidiactl' <<<"$python_cpu_smoke"; then
  printf 'PASS  Slice 20 Python CPU smoke proves driverless execution\n'
else
  printf 'FAIL  Slice 20 Python CPU smoke must prove /dev/nvidiactl is absent\n' >&2
  exit 1
fi

napi_cpu_smoke="$(sed -n '/write_cpu python/,/write_cpu napi/p' "$REPO_ROOT/scripts/release/cuda-package-rehearsal-smoke.sh")"
if grep -Fq 'test ! -e /dev/nvidiactl' <<<"$napi_cpu_smoke" \
  && grep -Fq 'dst=/usr/lib/x86_64-linux-gnu/libcudart.so.12,readonly' <<<"$napi_cpu_smoke"; then
  printf 'PASS  Slice 20 N-API CPU smoke loads the CUDA-linked candidate without exposing a GPU\n'
else
  printf 'FAIL  Slice 20 N-API CPU smoke must mount libcudart while proving the GPU is hidden\n' >&2
  exit 1
fi

if grep -Fq -- '--reranker-cache-root "${FATHOMDB_CUDA_PREFLIGHT_RERANKER_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}}"' \
  "$REPO_ROOT/.github/workflows/release.yml"; then
  printf 'PASS  reranker package rehearsal binds the retained cache root\n'
else
  printf 'FAIL  reranker package rehearsal must bind the retained cache root\n' >&2
  exit 1
fi

for package_rehearsal_mutation in missing-gate source-smoke host-network; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$FIXTURE/scripts/release/cuda-package-rehearsal-smoke.sh" "$package_rehearsal_mutation" <<'PY'
from pathlib import Path
import sys

workflow = Path(sys.argv[1])
smoke = Path(sys.argv[2])
mutation = sys.argv[3]
if mutation == "missing-gate":
    text = workflow.read_text()
    needle = "      - cuda-package-rehearsal\n"
    if text.count(needle) != 1:
        raise SystemExit("fixture lacks the aggregate CUDA package rehearsal gate")
    workflow.write_text(text.replace(needle, "", 1))
elif mutation == "source-smoke":
    text = smoke.read_text()
    needle = "# never mounted; env -i"
    if needle not in text:
        raise SystemExit("fixture lacks source-isolation marker")
    smoke.write_text(text.replace(needle, "--mount type=bind,src=$PWD,dst=/source ", 1))
elif mutation == "host-network":
    text = smoke.read_text()
    needle = "docker run --rm --network none"
    if text.count(needle) < 2:
        raise SystemExit("fixture lacks isolated container smoke")
    smoke.write_text(text.replace(needle, "docker run --rm --network host", 1))
else:
    raise SystemExit("unknown mutation")
PY
  expect_fail "$FIXTURE" "rejects CUDA package rehearsal mutation: $package_rehearsal_mutation"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/dev/release/cuda-unmerged-candidates.json" <<'PY'
import json
import sys

path = sys.argv[1]
record = {
    "schema_version": "fathomdb.cuda-unmerged-candidate/v1",
    "candidate_sha": "0123456789abcdef0123456789abcdef01234567",
    "candidate_pr": 228,
    "candidate_pr_head_sha": "0123456789abcdef0123456789abcdef01234567",
    "required_reviewers": ["independent-reviewer"],
    "expires_at": "2999-01-01T00:00:00Z",
    "purpose": "0.8.23 non-publishing CUDA preflight",
    "provenance_pr": 229,
    "provenance_head_sha": "2222222222222222222222222222222222222222",
    "provenance_commit": "1111111111111111111111111111111111111111",
    "provenance_required_reviewers": ["independent-provenance-reviewer"],
}
value = {"schema_version": "fathomdb.cuda-unmerged-candidates/v1", "candidates": [record]}
open(path, "w", encoding="utf-8").write(json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n")
PY
expect_pass "$FIXTURE" 'accepts one canonical future unmerged candidate record without authorizing it'

for manifest_mutation in multiple expired noncanonical; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/dev/release/cuda-unmerged-candidates.json" "$manifest_mutation" <<'PY'
import json
import sys

path, mutation = sys.argv[1:]
record = {
    "schema_version": "fathomdb.cuda-unmerged-candidate/v1",
    "candidate_sha": "0123456789abcdef0123456789abcdef01234567",
    "candidate_pr": 228,
    "candidate_pr_head_sha": "0123456789abcdef0123456789abcdef01234567",
    "required_reviewers": ["independent-reviewer"],
    "expires_at": "2999-01-01T00:00:00Z",
    "purpose": "0.8.23 non-publishing CUDA preflight",
    "provenance_pr": 229,
    "provenance_head_sha": "2222222222222222222222222222222222222222",
    "provenance_commit": "1111111111111111111111111111111111111111",
    "provenance_required_reviewers": ["independent-provenance-reviewer"],
}
if mutation == "multiple":
    candidates = [record, dict(record, candidate_sha="89abcdef0123456789abcdef0123456789abcdef", candidate_pr_head_sha="89abcdef0123456789abcdef0123456789abcdef")]
elif mutation == "expired":
    candidates = [dict(record, expires_at="2000-01-01T00:00:00Z")]
elif mutation == "noncanonical":
    candidates = [record]
else:
    raise SystemExit("unknown mutation")
value = {"schema_version": "fathomdb.cuda-unmerged-candidates/v1", "candidates": candidates}
if mutation == "noncanonical":
    rendered = json.dumps(value, indent=2, sort_keys=True) + "\n"
else:
    rendered = json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n"
open(path, "w", encoding="utf-8").write(rendered)
PY
  expect_fail "$FIXTURE" "rejects a $manifest_mutation unmerged candidate manifest"
done

make_fixture "$FIXTURE"
printf 'exit 0\n' > "$FIXTURE/scripts/verify-release-gates.sh"
assert_unmerged_control_plane "$FIXTURE"
printf 'PASS  candidate release-gate mutation cannot supply CUDA eligibility\n'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '-e "LIBRARY_PATH=$CUDA_MANYLINUX_CUDA_LIB64:$CUDA_MANYLINUX_GCC_LIB"'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains exactly one CUDA runtime linker search path")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA build without image-owned runtime link search paths'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = " -e FATHOMDB_GPU_ALLOCATION_WITNESS=1"
if text.count(needle) != 2:
    raise SystemExit("fixture no longer contains both CUDA allocation-witness opt-ins")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects CUDA preflight without both in-process allocation witnesses'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" "$FIXTURE/scripts/release/cuda-package-rehearsal-smoke.sh" <<'PY'
from pathlib import Path
import sys

preflight, rehearsal = map(Path, sys.argv[1:])
for path in (preflight, rehearsal):
    text = path.read_text()
    if "FATHOMDB_CUDA_GPU_UUID" not in text:
        raise SystemExit(f"{path.name} does not require an environment-owned GPU UUID")
    if 'device=$CUDA_GPU_UUID' not in text:
        raise SystemExit(f"{path.name} does not pass the exact GPU UUID to Docker")
    if "device=0" in text:
        raise SystemExit(f"{path.name} still pins CUDA evidence to a mutable host index")
preflight.write_text(preflight.read_text().replace('device=$CUDA_GPU_UUID', 'device=0', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA preflight whose Docker GPU selector is downgraded to host index zero'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '    env:\n      FATHOMDB_CUDA_GPU_UUID: ${{ vars.FATHOMDB_CUDA_GPU_UUID }}\n'
if text.count(needle) != 4:
    raise SystemExit("fixture no longer contains the four environment-owned CUDA GPU UUID bindings")
path.write_text(text.replace(needle, '', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA job without its environment-owned GPU UUID binding'

for cuda_job in \
  cuda-contract-preflight \
  cuda-package-rehearsal \
  cuda-reranker-package-rehearsal \
  build-cuda-linux-x64-gnu; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$cuda_job" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
job = sys.argv[2]
text = path.read_text()
needle = '      CUDA_PATH: /usr/local/cuda-12.6\n'
match = re.search(
    rf"^  {re.escape(job)}:\n(?P<body>.*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)",
    text,
    re.MULTILINE | re.DOTALL,
)
if match is None:
    raise SystemExit(f"fixture lacks CUDA job {job}")
body = match.group("body")
if body.count(needle) != 1:
    raise SystemExit(f"fixture CUDA job {job} must contain exactly one toolkit binding")
path.write_text(
    text[:match.start("body")] + body.replace(needle, "", 1) + text[match.end("body"):]
)
PY
  expect_fail "$FIXTURE" "rejects $cuda_job without its CUDART static-link search path"
done

# 0.8.28 Slice 31 (D-8W, AC31-03b): release_cuda_jobs_pin_the_cudarc_binding_version.
# Each CUDA job selects the cudarc binding version through CUDARC_CUDA_VERSION,
# derived from the toolkit root's 12.6, never through a manifest feature.
for cuda_job in \
  cuda-contract-preflight:cuda-contract-preflight \
  cuda-package-rehearsal:cuda-package-rehearsal \
  cuda-reranker-package-rehearsal:cuda-reranker-package-rehearsal \
  'build-cuda-linux-x64-gnu:canonical CUDA builder'; do
  job_name="${cuda_job%%:*}"
  job_label="${cuda_job#*:}"
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$job_name" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
job = sys.argv[2]
text = path.read_text()
needle = '      CUDARC_CUDA_VERSION: "12060"\n'
match = re.search(
    rf"^  {re.escape(job)}:\n(?P<body>.*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)",
    text,
    re.MULTILINE | re.DOTALL,
)
if match is None:
    raise SystemExit(f"fixture lacks CUDA job {job}")
body = match.group("body")
if body.count(needle) != 1:
    raise SystemExit(f"fixture CUDA job {job} must contain exactly one cudarc binding version")
path.write_text(
    text[:match.start("body")] + body.replace(needle, "", 1) + text[match.end("body"):]
)
PY
  expect_fail_with "$FIXTURE" "$job_label CUDA binding version is missing 'CUDARC_CUDA_VERSION: \"12060\"'" \
    "rejects a CUDA job without CUDARC_CUDA_VERSION 12060 ($job_name)"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" "$FIXTURE/scripts/release/cuda-package-rehearsal-smoke.sh" <<'PY'
from pathlib import Path
import sys

preflight, rehearsal = map(Path, sys.argv[1:])
for path in (preflight, rehearsal):
    text = path.read_text()
    if "WHEEL_FILENAME" not in text:
        raise SystemExit(f"{path.name} does not preserve the valid wheel filename")
    if "/input/fathomdb.whl" in text:
        raise SystemExit(f"{path.name} renames an installed wheel to an invalid filename")
preflight.write_text(preflight.read_text().replace('dst=/input/$WHEEL_FILENAME', 'dst=/input/fathomdb.whl', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA preflight that renames an installed wheel to an invalid filename'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" "$FIXTURE/scripts/release/cuda-package-rehearsal-smoke.sh" <<'PY'
from pathlib import Path
import sys

preflight, rehearsal = map(Path, sys.argv[1:])
needle = '-e "WHEEL_FILENAME=$WHEEL_FILENAME"'
for path, expected_count in ((preflight, 3), (rehearsal, 2)):
    actual_count = path.read_text().count(needle)
    if actual_count != expected_count:
        raise SystemExit(f"{path.name} must pass its local wheel filename explicitly to every wheel container; got {actual_count}")
preflight.write_text(preflight.read_text().replace(needle, '-e WHEEL_FILENAME', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA preflight that forwards an unexported wheel filename'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-artifact-contract.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "export CUDA_DRIVERLESS_NODE_IMAGE='node:26-trixie-slim'"
if needle not in text:
    raise SystemExit("CUDA driverless Node image does not provide the required glibc baseline")
path.write_text(text.replace(needle, "export CUDA_DRIVERLESS_NODE_IMAGE='node:26-bookworm-slim'", 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA driverless N-API smoke image below the host artifact glibc baseline'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/build-napi-cuda.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'export LIBRARY_PATH="$CUDA_NAPI_HOST_TOOLKIT_ROOT/targets/x86_64-linux/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"\n'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains exactly one N-API CUDA runtime linker search path")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects an N-API CUDA build without a toolkit runtime link search path'

# K9 remains the static-runtime boundary. Slice110 also governs the exact
# repository-only fork patch cohort; arbitrary source/revision/path changes
# remain unsupported even when the kernel entry itself is unchanged.
make_fixture "$FIXTURE"
python3 - "$FIXTURE/Cargo.toml" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
text, count = re.subn(
    r'^(candle-kernels-fathomdb = \{ git = "https://github\.com/coreyt/candle-fathomdb\.git", rev = ")[0-9a-f]{40}(" \})$',
    r"\g<1>89abcdef0123456789abcdef0123456789abcdef\g<2>",
    path.read_text(),
    count=1,
    flags=re.MULTILINE,
)
if count != 1:
    raise SystemExit("fixture no longer contains the root candle-kernels-fathomdb git patch")
path.write_text(text)
PY
expect_fail_with "$FIXTURE" "[patch.crates-io] candle-kernels-fathomdb must pin https://github.com/coreyt/candle-fathomdb.git@952edb7dcd1e29563acedd485a3c1ce8ef07a85c" \
  'rejects a candle-kernels-fathomdb patch at a rev other than K9'

for fork_patch_mutation in candle-source cudarc-revision path-override extra-patch missing-file-kernel; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/Cargo.toml" "$fork_patch_mutation" <<'PYFIXTURE'
from pathlib import Path
import sys

path = Path(sys.argv[1])
mutation = sys.argv[2]
text = path.read_text()
candle = 'candle-core-fathomdb = { git = "file:///home/coreyt/projects/fathomdb-forks/candle-fathomdb", rev = "952edb7dcd1e29563acedd485a3c1ce8ef07a85c" }'
cudarc = 'cudarc-fathomdb = { git = "file:///home/coreyt/projects/fathomdb-forks/cudarc", rev = "3509cd6bd83b44204be1880e833474ab0f75e060" }'
if mutation == "candle-source":
    before, after = candle, 'candle-core-fathomdb = { git = "https://github.com/coreyt/candle-fathomdb.git", rev = "952edb7dcd1e29563acedd485a3c1ce8ef07a85c" }'
elif mutation == "cudarc-revision":
    before, after = cudarc, cudarc.replace("3509cd6bd83b44204be1880e833474ab0f75e060", "0" * 40)
elif mutation == "path-override":
    before, after = candle, 'candle-core-fathomdb = { path = "local/candle-core" }'
elif mutation == "extra-patch":
    before = "[patch.crates-io]\n"
    after = before + 'libsqlite3-sys = { path = "local/sqlite" }\n'
else:
    before = ('[patch."file:///home/coreyt/projects/fathomdb-forks/candle-fathomdb"]\n'
              'candle-kernels-fathomdb = { git = "https://github.com/coreyt/candle-fathomdb.git", rev = "952edb7dcd1e29563acedd485a3c1ce8ef07a85c" }\n')
    after = ""
if text.count(before) != 1:
    raise SystemExit(f"fixture no longer contains exactly one {mutation} target")
path.write_text(text.replace(before, after, 1))
PYFIXTURE
  expect_fail_with "$FIXTURE" 'workspace Cargo patches must equal the governed fork/kernel cohort' \
    "rejects an unqualified fork patch mutation: $fork_patch_mutation"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/Cargo.lock" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
text, count = re.subn(
    r'(\[\[package\]\]\nname = "candle-kernels-fathomdb"\nversion = "[^"]+"\n)source = "git\+[^"]+"\n',
    r'\1source = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "' + "1" * 64 + '"\n',
    path.read_text(),
)
if count != 1:
    raise SystemExit("fixture no longer contains exactly one candle-kernels-fathomdb git lock entry")
path.write_text(text)
PY
expect_fail_with "$FIXTURE" "Cargo.lock must resolve 'candle-kernels-fathomdb' from 'git+https://github.com/coreyt/candle-fathomdb.git?rev=952edb7dcd1e29563acedd485a3c1ce8ef07a85c#952edb7dcd1e29563acedd485a3c1ce8ef07a85c'" \
  'rejects a candle-kernels-fathomdb lock entry from crates.io'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/src/rust/crates/fathomdb-napi/Cargo.toml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'embed-cuda = ["default-embedder", "tegra-pool", "fathomdb-engine/embed-cuda"]\n'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains exactly one N-API CUDA forwarding feature")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects a N-API binary without CUDA feature forwarding'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '    runs-on: [self-hosted, Linux, X64, gpu, cuda-12]\n'
if text.count(needle) != 4:
    raise SystemExit("fixture no longer contains all restricted CUDA runner selections")
path.write_text(text.replace(needle, '    runs-on: ubuntu-latest\n', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA preflight moved onto ordinary CI'

for least_privilege_mutation in candidate-write candidate-credentials publishing-reach; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$least_privilege_mutation" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
mutation = sys.argv[2]
text = path.read_text()
if mutation == "candidate-write":
    needle = "  verify-release:\n    needs: verify-cuda-trusted-route\n"
    replacement = needle + "    permissions:\n      contents: write\n      id-token: write\n"
elif mutation == "candidate-credentials":
    start = text.index("  build-python:\n")
    end_match = re.search(r"\n  [A-Za-z0-9_-]+:\n", text[start + 1:])
    if end_match is None:
        raise SystemExit("fixture lacks the end of the build-python job")
    end = start + 1 + end_match.start() + 1
    job = text[start:end]
    needle = "          ref: ${{ env.RELEASE_CHECKOUT_REF }}\n"
    replacement = needle + "          persist-credentials: true\n"
    if job.count(needle) != 1:
        raise SystemExit("fixture lacks the build-python candidate checkout")
    path.write_text(text[:start] + job.replace(needle, replacement, 1) + text[end:])
    raise SystemExit(0)
elif mutation == "publishing-reach":
    needle = "  publish-rust-t1-embedder-api:\n"
    replacement = needle + "    if: ${{ true }}\n"
else:
    raise SystemExit("unknown least-privilege mutation")
if text.count(needle) != 1:
    raise SystemExit(f"fixture lacks {mutation} mutation target: {needle!r}")
path.write_text(text.replace(needle, replacement, 1))
PY
  expect_fail "$FIXTURE" "rejects unmerged candidate least-privilege mutation: $least_privilege_mutation"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '    environment: cuda-unmerged-preflight\n'
if text.count(needle) != 4:
    raise SystemExit("fixture no longer contains all exact protected CUDA environments")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects removal of the protected unmerged-candidate environment'

for environment_mutation in comment-only substituted mapping; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$environment_mutation" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
mutation = sys.argv[2]
text = path.read_text()
needle = "    environment: cuda-unmerged-preflight\n"
if text.count(needle) != 4:
    raise SystemExit("fixture no longer contains all exact protected CUDA environments")
replacements = {
    "comment-only": "    # environment: cuda-unmerged-preflight\n",
    "substituted": "    environment: ${{ inputs.cuda_environment }} # environment: cuda-unmerged-preflight\n",
    "mapping": "    environment:\n      name: cuda-unmerged-preflight # environment: cuda-unmerged-preflight\n",
}
path.write_text(text.replace(needle, replacements[mutation], 1))
PY
  expect_fail "$FIXTURE" "rejects a $environment_mutation protected environment lookalike"
done

for control_plane_mutation in remove reorder; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$control_plane_mutation" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
mutation = sys.argv[2]
text = path.read_text()
checkout_marker = (
    "      - uses: actions/checkout@9c091bb21b7c1c1d1991bb908d89e4e9dddfe3e0 "
    "# v7.0.0, main-owned receipt verifier only\n"
)
receipt_marker = "      - name: Verify same-run unmerged route receipt before candidate checkout\n"
candidate_marker = (
    "      - uses: actions/checkout@9c091bb21b7c1c1d1991bb908d89e4e9dddfe3e0 "
    "# v7.0.0, hosted route and receipt verified\n"
)
checkout_start = text.index(checkout_marker)
receipt_start = text.index(receipt_marker, checkout_start)
candidate_start = text.index(candidate_marker, receipt_start)
checkout = text[checkout_start:receipt_start]
receipt = text[receipt_start:candidate_start]
if mutation == "remove":
    replacement = receipt
elif mutation == "reorder":
    replacement = receipt + checkout
else:
    raise SystemExit("unknown mutation")
path.write_text(text[:checkout_start] + replacement + text[candidate_start:])
PY
  expect_fail "$FIXTURE" "rejects a $control_plane_mutation control-plane checkout before receipt verification"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import re
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = (
    "  cuda-contract-preflight:\n"
    "    needs: [verify-release, verify-cuda-trusted-route]\n"
    "    if: ${{ github.event_name == 'workflow_dispatch' && inputs.dry_run == true }}\n"
)
replacement = (
    "  cuda-contract-preflight:\n"
    "    needs: [verify-release, verify-cuda-trusted-route]\n"
    "    if: ${{ github.event_name == 'workflow_dispatch' }}\n"
)
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains the CUDA job-level dry-run-only guard")
path.write_text(text.replace(needle, replacement, 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA preflight that could run on a publishing dispatch'

for route_mutation in hosted-dependency unsafe-checkout; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$route_mutation" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
mutation = sys.argv[2]
text = path.read_text()
if mutation == "hosted-dependency":
    needle = "  cuda-contract-preflight:\n    needs: [verify-release, verify-cuda-trusted-route]\n"
    replacement = "  cuda-contract-preflight:\n    needs: verify-release\n"
elif mutation == "unsafe-checkout":
    needle = "          ref: ${{ github.workflow_sha }}\n          fetch-depth: 1\n          persist-credentials: false"
    replacement = "          ref: ${{ github.workflow_sha }}\n          fetch-depth: 1\n          persist-credentials: true"
else:
    raise SystemExit(f"unknown mutation {mutation}")
if text.count(needle) != 1:
    raise SystemExit(f"fixture lacks {mutation} mutation target: {needle!r}")
path.write_text(text.replace(needle, replacement, 1))
PY
  if assert_unmerged_control_plane "$FIXTURE"; then
    printf 'FAIL  rejects a CUDA preflight route with %s\n' "$route_mutation" >&2
    exit 1
  fi
  printf 'PASS  rejects a CUDA preflight route with %s\n' "$route_mutation"
done

for unsafe_step in \
  'run: ./candidate-gate' \
  'run: bash candidate-gate' \
  'uses: owner/action@ref'; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/.github/workflows/release.yml" "$unsafe_step" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
unsafe_step = sys.argv[2]
text = path.read_text()
needle = "\n  # Slice 0: a dry-run release dispatch from the trusted main workflow is the\n"
if text.count(needle) != 1:
    raise SystemExit("fixture lacks CUDA preflight boundary for hosted-verifier mutation")
step = "\n      - name: Candidate-controlled mutation\n        " + unsafe_step + "\n"
path.write_text(text.replace(needle, step + needle, 1))
PY
  expect_fail "$FIXTURE" "rejects an unsafe hosted-verifier step: $unsafe_step"
done

for device_variable in \
  FATHOMDB_EMBED_DEVICE \
  FATHOMDB_RERANK_DEVICE \
  CUDA_VISIBLE_DEVICES \
  NVIDIA_VISIBLE_DEVICES \
  HIP_VISIBLE_DEVICES \
  ROCR_VISIBLE_DEVICES; do
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" "$device_variable" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
variable = sys.argv[2]
text = path.read_text()
needle = (
    "env -u FATHOMDB_EMBED_DEVICE -u FATHOMDB_RERANK_DEVICE -u CUDA_VISIBLE_DEVICES "
    "-u NVIDIA_VISIBLE_DEVICES -u HIP_VISIBLE_DEVICES -u ROCR_VISIBLE_DEVICES "
    "-u HUGGINGFACE_HUB_CACHE -u TRANSFORMERS_CACHE -u FATHOMDB_EMBEDDER_CACHE_DIR sh -ceu '"
)
if text.count(needle) != 2:
    raise SystemExit("fixture no longer contains exactly two driverless device scrubs")
path.write_text(text.replace(needle, f"{needle[:-8]} {variable}=injected sh -ceu '", 1))
PY
  expect_fail "$FIXTURE" "rejects $device_variable injected after the driverless scrub"
done

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '--network none'
if text.count(needle) < 2:
    raise SystemExit("fixture no longer contains both network-isolated driverless smokes")
path.write_text(text.replace(needle, '--network host', 1))
PY
expect_fail "$FIXTURE" 'rejects either driverless smoke without network isolation'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'Engine.open(str(pathlib.Path(directory) / f"driverless-{policy}.fdb"), use_default_embedder=True)'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains exactly one driverless Python open")
path.write_text(text.replace(needle, 'Engine.open(str(pathlib.Path(directory) / f"driverless-{policy}.fdb"), use_default_embedder=False)', 1))
PY
expect_fail "$FIXTURE" 'rejects a driverless Python smoke that skips the default embedder'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'Engine.open(`/fathomdb-tmp/driverless-node-${policy}.fdb`, { useDefaultEmbedder: true })'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains exactly one driverless N-API default-embedder open")
path.write_text(text.replace(needle, 'Engine.open(`/fathomdb-tmp/driverless-node-${policy}.fdb`, { useDefaultEmbedder: false })', 1))
PY
expect_fail "$FIXTURE" 'rejects a driverless installed N-API smoke that skips the default embedder'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '--mount "type=bind,src=$DEFAULT_EMBEDDER_HF_HOME,dst=/fathomdb-hf,readonly"'
if text.count(needle) < 2:
    raise SystemExit("fixture no longer mounts the local default-embedder mirror for both smokes")
path.write_text(text.replace(needle, '--mount "type=bind,src=/missing-model-cache,dst=/fathomdb-hf,readonly"', 1))
PY
expect_fail "$FIXTURE" 'rejects a driverless artifact smoke without the pinned local model mirror'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/workflows/release.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = '    runs-on: [self-hosted, Linux, X64, gpu, cuda-12]\n'
if text.count(needle) != 4:
    raise SystemExit("fixture no longer contains all CUDA runner selections")
path.write_text(text.replace(needle, needle + '    permissions:\n      contents: write\n', 1))
PY
expect_fail "$FIXTURE" 'rejects CUDA preflight permissions broader than read-only'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/.github/actions/upload-artifact-retry/action.yml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a'
if text.count(needle) != 3:
    raise SystemExit("retry action must pin all three upload attempts")
path.write_text(text.replace(needle, needle[:-1], 2))
PY
expect_fail "$FIXTURE" 'rejects a CUDA witness uploader with a shortened action SHA'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/Dockerfile.cuda-manylinux" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "@sha256:"
if needle not in text:
    raise SystemExit("fixture Dockerfile no longer pins its base image by digest")
path.write_text(text.replace(needle, ":", 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA manylinux Dockerfile with a mutable base image'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/provision-cuda-manylinux.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'sha256sum --check --status'
if text.count(needle) != 1:
    raise SystemExit("fixture provisioner no longer verifies exactly one pinned cache manifest")
path.write_text(text.replace(needle, 'true', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA provisioner that accepts an unchecked model cache'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-preflight.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'sha256sum --check --status'
if text.count(needle) != 2:
    raise SystemExit("fixture preflight no longer verifies both pinned cache manifests")
path.write_text(text.replace(needle, 'true', 1))
PY
expect_fail "$FIXTURE" 'rejects a CUDA preflight that accepts an unchecked model cache'

# --- 0.8.23 Slice 80.6 (D-80.6-1/2/4, AC80-8): Tegra toolchain axis ---------
# The x86_64 arms above are unchanged; these add the Tegra target's own.

# The Tegra wrapper is covered by the SC2312 ratchet.  Keep the wheel
# discovery path free of process-substitution return masking: a failed
# discovery must not be converted into an empty wheel list.
if ! shellcheck --severity=style --include=SC2312 \
  "$REPO_ROOT/scripts/release/build-python-cuda-tegra.sh" >/dev/null; then
  printf '%s\n' 'FAIL  rejects a Tegra CUDA build wrapper with an SC2312 masked-return finding' >&2
  exit 1
fi
printf '%s\n' 'PASS  accepts a Tegra CUDA build wrapper without SC2312 masked-return findings'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/build-python-cuda-tegra.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'export LIBRARY_PATH="$CUDA_TEGRA_HOST_CUDART_LIB${LIBRARY_PATH:+:$LIBRARY_PATH}"\n'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer contains exactly one Tegra cudart link search path")
path.write_text(text.replace(needle, "", 1))
PY
expect_fail "$FIXTURE" 'rejects a Tegra CUDA build without the measured cudart link search path'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/build-python-cuda-tegra.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'export CUDA_COMPUTE_CAP="$CUDA_COMPUTE_CAP_TEGRA_ORIN"\n'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer selects the Tegra compute capability exactly once")
path.write_text(text.replace(needle, 'export CUDA_COMPUTE_CAP="$CUDA_COMPUTE_CAP_X86_64"\n', 1))
PY
expect_fail "$FIXTURE" 'rejects a Tegra CUDA build that selects the x86_64 compute capability'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/build-python-cuda-tegra.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
path.write_text(text + 'twine upload "$OUT_DIR"/*.whl\n')
PY
expect_fail "$FIXTURE" 'rejects a Tegra CUDA build wrapper that publishes (D-80.6-1)'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/build-python-cuda-tegra.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'TEGRA_FLOOR="$(glibc_floor_for_family tegra)"\n'
if text.count(needle) != 1:
    raise SystemExit("fixture no longer resolves the Tegra glibc floor exactly once")
path.write_text(text.replace(needle, 'TEGRA_FLOOR="2.28"\n', 1))
PY
expect_fail "$FIXTURE" 'rejects a Tegra CUDA build that hard-codes its glibc floor instead of declaring it (D-80.6-5)'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-artifact-contract.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = "export CUDA_HOST_GCC_VERSION_TEGRA_ORIN='11.4.0'\n"
if text.count(needle) != 1:
    raise SystemExit("fixture contract no longer pins the Tegra host gcc exactly once")
path.write_text(text.replace(needle, "export CUDA_HOST_GCC_VERSION_TEGRA_ORIN='13.3.0'\n", 1))
PY
expect_fail "$FIXTURE" 'rejects a contract that re-points the Tegra host gcc at the x86_64 pin'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-artifact-contract.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'export CUDA_TEGRA_HOST_NVCC_VERSION="$CUDA_NAPI_HOST_NVCC_VERSION"\n'
if text.count(needle) != 1:
    raise SystemExit("fixture contract no longer shares the nvcc pin by reference")
replacement = (
    "export CUDA_TEGRA_HOST_NVCC_VERSION="
    "'Cuda compilation tools, release 12.6, V12.6.68'\n"
)
path.write_text(text.replace(needle, replacement, 1))
PY
expect_fail "$FIXTURE" 'rejects a second nvcc literal split off from the shared x86_64 pin'

make_fixture "$FIXTURE"
python3 - "$FIXTURE/scripts/release/cuda-artifact-contract.sh" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
needle = 'export CUDA_NAPI_HOST_CC="$CUDA_HOST_CC_X86_64"\n'
if text.count(needle) != 1:
    raise SystemExit("fixture contract no longer selects the N-API host CC from the x86_64 axis")
path.write_text(text.replace(needle, 'export CUDA_NAPI_HOST_CC="$CUDA_HOST_CC_TEGRA_ORIN"\n', 1))
PY
expect_fail "$FIXTURE" 'rejects an N-API host CC silently re-pointed at the Tegra axis'

# --- 0.8.28 Slice 30 (R30-07, AC30-07): tegra-pool is Tegra-only ------------
# The Tegra wheel selects its own feature set carrying `tegra-pool`; every x86
# and CPU set refuses it.
mutate_tegra_pool() {
  local file="$1" needle="$2" replacement="$3" description="$4"
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/$file" "$needle" "$replacement" <<'PY'
from pathlib import Path
import sys

path, needle, replacement = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
text = path.read_text()
if text.count(needle) != 1:
    raise SystemExit(f"fixture {path.name} no longer contains {needle!r} exactly once")
path.write_text(text.replace(needle, replacement, 1))
PY
  expect_fail "$FIXTURE" "$description"
}

mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "CUDA_PYTHON_FEATURES='pyo3/extension-module,embed-cuda'" \
  "CUDA_PYTHON_FEATURES='pyo3/extension-module,embed-cuda,tegra-pool'" \
  'rejects tegra-pool in the x86_64 CUDA Python feature set'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "CUDA_NAPI_FEATURES='embed-cuda'" \
  "CUDA_NAPI_FEATURES='embed-cuda,tegra-pool'" \
  'rejects tegra-pool in the x86_64 CUDA N-API feature set'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "CUDA_RERANK_PYTHON_FEATURES='pyo3/extension-module,embed-cuda,rerank-cuda'" \
  "CUDA_RERANK_PYTHON_FEATURES='pyo3/extension-module,embed-cuda,rerank-cuda,tegra-pool'" \
  'rejects tegra-pool in the x86_64 CUDA reranker Python feature set'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "CUDA_RERANK_NAPI_FEATURES='embed-cuda,rerank-cuda'" \
  "CUDA_RERANK_NAPI_FEATURES='embed-cuda,rerank-cuda,tegra-pool'" \
  'rejects tegra-pool in the x86_64 CUDA reranker N-API feature set'
mutate_tegra_pool .github/workflows/release.yml \
  '--features pyo3/extension-module,default-embedder -i' \
  '--features pyo3/extension-module,default-embedder,tegra-pool -i' \
  'rejects tegra-pool in the CPU Python release build'
mutate_tegra_pool src/rust/crates/fathomdb-napi/Cargo.toml \
  'default-reranker = ["fathomdb-engine/default-reranker"]' \
  'default-reranker = ["fathomdb-engine/default-reranker", "tegra-pool"]' \
  'rejects tegra-pool reached through a default N-API feature'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "CUDA_PYTHON_FEATURES_TEGRA='pyo3/extension-module,embed-cuda,rerank-cuda,tegra-pool'" \
  "CUDA_PYTHON_FEATURES_TEGRA='pyo3/extension-module,embed-cuda,rerank-cuda'" \
  'rejects a Tegra CUDA Python feature set without tegra-pool'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "CUDA_PYTHON_FEATURES_TEGRA='pyo3/extension-module,embed-cuda,rerank-cuda,tegra-pool'" \
  "CUDA_PYTHON_FEATURES_TEGRA='pyo3/extension-module,embed-cuda,tegra-pool'" \
  'rejects a Tegra CUDA Python feature set without rerank-cuda'
mutate_tegra_pool scripts/release/build-python-cuda-tegra.sh \
  '--features "$CUDA_PYTHON_FEATURES_TEGRA"' \
  '--features "$CUDA_PYTHON_FEATURES"' \
  'rejects a Tegra CUDA Python build that uses the x86_64 feature set'

# The guard is not a single-quoted-literal match: a double-quoted or composed
# value, a reference to the Tegra set from an x86 build, the CPU wheel's
# default features, and any workflow are all refused (CR-6).
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "export CUDA_RERANK_NAPI_FEATURES='embed-cuda,rerank-cuda'" \
  "export CUDA_RERANK_NAPI_FEATURES='embed-cuda,rerank-cuda'
export CUDA_NAPI_FEATURES=\"embed-cuda,tegra-pool\"" \
  'rejects tegra-pool in a double-quoted x86_64 CUDA feature set'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "export CUDA_RERANK_NAPI_FEATURES='embed-cuda,rerank-cuda'" \
  "export CUDA_RERANK_NAPI_FEATURES='embed-cuda,rerank-cuda'
export CUDA_PYTHON_FEATURES=\"\$CUDA_PYTHON_FEATURES,tegra-pool\"" \
  'rejects tegra-pool composed onto an x86_64 CUDA feature set'
mutate_tegra_pool scripts/release/cuda-artifact-contract.sh \
  "export CUDA_RERANK_PYTHON_FEATURES='pyo3/extension-module,embed-cuda,rerank-cuda'" \
  "export CUDA_RERANK_PYTHON_FEATURES=\"\$CUDA_PYTHON_FEATURES_TEGRA,rerank-cuda\"" \
  'rejects an x86_64 CUDA feature set composed from the Tegra set'
mutate_tegra_pool scripts/release/cuda-preflight.sh \
  '--features "$CUDA_PYTHON_FEATURES"' \
  '--features "$CUDA_PYTHON_FEATURES" --features "$CUDA_PYTHON_FEATURES_TEGRA"' \
  'rejects the Tegra feature set in the x86_64 CUDA Python build'
mutate_tegra_pool src/python/pyproject.toml \
  'features = ["pyo3/extension-module", "default-embedder", "default-reranker"]' \
  'features = ["pyo3/extension-module", "default-embedder", "default-reranker", "tegra-pool"]' \
  'rejects tegra-pool in the CPU Python wheel default features'
make_fixture "$FIXTURE"
printf 'name: extra\non: push\njobs:\n  b:\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo build --features "embed-cuda,tegra-pool"\n' \
  >"$FIXTURE/.github/workflows/extra.yml"
expect_fail "$FIXTURE" 'rejects tegra-pool in any workflow feature string'
# --- Jetson Tegra N-API build (ADR-0.8.27-jetson-tegra-node-addon-distribution)
# The Tegra .node wrapper consumes its own contract axis, asserts every pin
# before an --assert-only exit, proves the tegra floor and CUDA linkage on the
# .node, records digests, and publishes nothing. The x86_64 N-API wrapper, its
# feature set and the generic linux-arm64-gnu package are left untouched.
if ! shellcheck --severity=style --include=SC2312 \
  "$REPO_ROOT/scripts/release/build-napi-cuda-tegra.sh" >/dev/null; then
  printf '%s\n' 'FAIL  rejects a Tegra N-API build wrapper with an SC2312 masked-return finding' >&2
  exit 1
fi
printf '%s\n' 'PASS  accepts a Tegra N-API build wrapper without SC2312 masked-return findings'

mutate_tegra_napi() {
  local target="$1" needle="$2" replacement="$3" label="$4"
  make_fixture "$FIXTURE"
  python3 - "$FIXTURE/$target" "$needle" "$replacement" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
needle, replacement = sys.argv[2], sys.argv[3]
text = path.read_text()
if needle == "<<APPEND>>":
    path.write_text(text + replacement)
else:
    if text.count(needle) != 1:
        raise SystemExit(f"fixture {path.name} no longer contains exactly one {needle!r}")
    path.write_text(text.replace(needle, replacement, 1))
PY
  expect_fail "$FIXTURE" "$label"
}

TEGRA_NAPI=scripts/release/build-napi-cuda-tegra.sh
mutate_tegra_napi "$TEGRA_NAPI" '<<APPEND>>' 'npm publish "$TEGRA_TARBALL"
' 'rejects a Tegra N-API build wrapper that publishes to npm'
mutate_tegra_napi "$TEGRA_NAPI" '<<APPEND>>' 'git push origin HEAD:gh-pages
' 'rejects a Tegra N-API build wrapper that pushes to Pages'
mutate_tegra_napi "$TEGRA_NAPI" '<<APPEND>>' 'gh workflow run docs-pages.yml
' 'rejects a Tegra N-API build wrapper that dispatches a publication workflow'
mutate_tegra_napi "$TEGRA_NAPI" 'if [ "$ASSERT_ONLY" -eq 1 ]; then' 'if false; then' \
  'rejects a Tegra N-API build wrapper without an --assert-only arm'
mutate_tegra_napi "$TEGRA_NAPI" 'export CC="$CUDA_HOST_CC_TEGRA_ORIN"' 'export CC="$CUDA_NAPI_HOST_CC"' \
  'rejects a Tegra N-API build that selects the x86_64 N-API host compiler'
mutate_tegra_napi "$TEGRA_NAPI" 'export CUDA_COMPUTE_CAP="$CUDA_COMPUTE_CAP_TEGRA_ORIN"' 'export CUDA_COMPUTE_CAP="$CUDA_COMPUTE_CAP_X86_64"' \
  'rejects a Tegra N-API build that selects the x86_64 compute capability'
mutate_tegra_napi "$TEGRA_NAPI" '--features "$CUDA_TEGRA_NAPI_FEATURES"' '--features "$CUDA_NAPI_FEATURES"' \
  'rejects a Tegra N-API build that drops the reranker from its feature tuple'
# @napi-rs/cli 2.x joins process.cwd() onto destDir for the type
# definitions, so an absolute staging path aborts the build after compiling.
mutate_tegra_napi "$TEGRA_NAPI" '"$NATIVE_DEST"' '"$NATIVE_DIR"' \
  'rejects a Tegra N-API build that hands napi an absolute destination'
mutate_tegra_napi "$TEGRA_NAPI" 'TEGRA_FLOOR="$(glibc_floor_for_family tegra)"' 'TEGRA_FLOOR="2.28"' \
  'rejects a Tegra N-API build that hard-codes its glibc floor'
mutate_tegra_napi "$TEGRA_NAPI" 'bash "$SCRIPT_DIR/check-tegra-wheel-linkage.sh" "$NATIVE_BINARY"' 'true' \
  'rejects a Tegra N-API build that skips the .node CUDA linkage check'
mutate_tegra_napi "$TEGRA_NAPI" 'sha256sum --' 'true --' \
  'rejects a Tegra N-API build that records no artifact digests'
mutate_tegra_napi "$TEGRA_NAPI" '<<APPEND>>' 'cp "$NATIVE_BINARY" "$REPO_ROOT/src/ts/npm/linux-arm64-gnu/"
' 'rejects a Tegra N-API build that writes into the generic linux-arm64-gnu package'
mutate_tegra_napi scripts/release/cuda-artifact-contract.sh \
  "export CUDA_TEGRA_NAPI_FEATURES='embed-cuda,rerank-cuda,tegra-pool'" 'export CUDA_TEGRA_NAPI_FEATURES="$CUDA_NAPI_FEATURES"' \
  'rejects a contract that narrows the Tegra N-API feature tuple'
mutate_tegra_napi scripts/release/cuda-artifact-contract.sh \
  "export CUDA_TEGRA_NAPI_FEATURES='embed-cuda,rerank-cuda,tegra-pool'" \
  "export CUDA_TEGRA_NAPI_FEATURES='embed-cuda,rerank-cuda'" \
  'rejects a Tegra N-API tuple without tegra-pool'
mutate_tegra_napi scripts/release/cuda-artifact-contract.sh \
  "export CUDA_TEGRA_NAPI_NODE_VERSION='26.13.1'" "export CUDA_TEGRA_NAPI_NODE_VERSION='24.15.0'" \
  'rejects a contract that moves the Tegra N-API Node pin'
mutate_tegra_napi scripts/release/cuda-artifact-contract.sh \
  "export CUDA_TEGRA_NAPI_NPM_VERSION='11.21.0'" "export CUDA_TEGRA_NAPI_NPM_VERSION='12.2.0'" \
  'rejects a contract that moves the Tegra N-API npm pin'
mutate_tegra_napi scripts/release/cuda-artifact-contract.sh \
  'export CUDA_TEGRA_NAPI_RUST_VERSION="$CUDA_RUST_VERSION"' "export CUDA_TEGRA_NAPI_RUST_VERSION='1.94.0'" \
  'rejects a contract that splits the Tegra N-API Rust pin from the shared one'
mutate_tegra_napi scripts/release/cuda-artifact-contract.sh \
  "export CUDA_NAPI_FEATURES='embed-cuda'" 'export CUDA_NAPI_FEATURES="$CUDA_TEGRA_NAPI_FEATURES"' \
  'rejects an x86_64 N-API feature set re-pointed at the Tegra tuple'
mutate_tegra_napi scripts/release/build-napi-cuda.sh '<<APPEND>>' 'export CUDA_COMPUTE_CAP="$CUDA_COMPUTE_CAP_TEGRA_ORIN"
' 'rejects an x86_64 N-API build wrapper that consumes the Tegra axis'
mutate_tegra_napi src/ts/npm-tegra/linux-arm64-gnu-tegra/package.json \
  '"name": "fathomdb-linux-arm64-gnu-tegra"' '"name": "fathomdb-linux-arm64-gnu"' \
  'rejects a Tegra platform package that takes the generic package name'
mutate_tegra_napi src/ts/npm/linux-arm64-gnu/package.json \
  '"name": "fathomdb-linux-arm64-gnu"' '"name": "fathomdb-linux-arm64-gnu-tegra"' \
  'rejects a generic linux-arm64-gnu package renamed to the Tegra identity'

printf '\nCUDA release-contract tests passed\n'
