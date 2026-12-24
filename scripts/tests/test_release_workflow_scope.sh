#!/usr/bin/env bash
# scripts/tests/test_release_workflow_scope.sh — static structural assertions
# on .github/workflows/release.yml for the 0.8.18 GA capstone (Slice 20).
#
# Covers three signed acceptance criteria (dev/design/
# 0.8.18-slice-0-vector-equivalence-publish-design.md §U2):
#
#   0.8.22 stable matrix: Linux glibc x64/ARM64, macOS x64/ARM64, and
#   Windows x64 are active native routes. musl, Windows ARM/32-bit and other
#   targets remain unsupported.
#
#   R-REL-4c (ordered commit points): every tiered cargo publish (t1..t7) is
#     transitively gated on `all-builds-passed`, and t(N) needs t(N-1) — the
#     cross-ecosystem gate fires before ANY publish, and tiers run in dep
#     order. Also asserts the fixed `sleep 60` index-propagation heuristic is
#     replaced by a poll-for-resolvability step (wait-for-crate-version.sh).
#
#   0.8.22 npm policy: the main package publishes under `next`, then *only*
#   the main package is promoted to `latest` after every registry smoke and
#   the co-tagging check passes.
#
# Pure static parse (python3 + PyYAML); does not run the workflow.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
WF="$REPO_ROOT/.github/workflows/release.yml"

FAILED=0
pass() { printf 'PASS  %s\n' "$1"; }
fail() { printf 'FAIL  %s\n' "$1" >&2; FAILED=$((FAILED + 1)); }

if [ ! -f "$WF" ]; then
  fail "release.yml not found at $WF"
  exit 1
fi

# --- 0.8.22: matrix carries every supported native architecture ------------
scope_out="$(python3 - "$WF" <<'PY'
import sys, yaml
wf = yaml.safe_load(open(sys.argv[1]))
jobs = wf["jobs"]

def targets(job):
    inc = jobs[job].get("strategy", {}).get("matrix", {}).get("include", [])
    return [e.get("target") for e in inc]

py = targets("build-python")
py_cli = targets("build-python-cli")
py_mcp = targets("build-python-mcp")
cli_rel = targets("build-cli-release")
napi = targets("build-napi")
expected = [
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
]
expected_cli = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
]
ok_py = py == expected
ok_py_cli = py_cli == expected_cli
ok_py_mcp = py_mcp == expected_cli
ok_cli_rel = cli_rel == expected_cli
ok_napi = napi == expected
print("PY", ok_py, py)
print("PYCLI", ok_py_cli, py_cli)
print("PYMCP", ok_py_mcp, py_mcp)
print("CLIREL", ok_cli_rel, cli_rel)
print("NAPI", ok_napi, napi)
PY
)"
if printf '%s\n' "$scope_out" | grep -q '^PY True'; then
  pass "build-python matrix carries every supported 0.8.22 target"
else
  fail "build-python matrix must carry the 0.8.22 stable target matrix: $(printf '%s' "$scope_out" | sed -n '1p')"
fi
if printf '%s\n' "$scope_out" | grep -q '^PYCLI True'; then
  pass "build-python-cli matrix carries all five supported targets"
else
  fail "build-python-cli matrix must carry all five supported targets: $(printf '%s' "$scope_out" | sed -n '2p')"
fi
if printf '%s\n' "$scope_out" | grep -q '^PYMCP True'; then
  pass "build-python-mcp matrix carries all five supported targets"
else
  fail "build-python-mcp matrix must carry all five supported targets: $(printf '%s' "$scope_out" | sed -n '3p')"
fi
if printf '%s\n' "$scope_out" | grep -q '^CLIREL True'; then
  pass "build-cli-release matrix carries all five supported targets"
else
  fail "build-cli-release matrix must carry all five supported targets: $(printf '%s' "$scope_out" | sed -n '4p')"
fi
if printf '%s\n' "$scope_out" | grep -q '^NAPI True'; then
  pass "build-napi matrix carries every supported 0.8.22 target"
else
  fail "build-napi matrix must carry the 0.8.22 stable target matrix: $(printf '%s' "$scope_out" | sed -n '5p')"
fi

# --- Safe dry-run dispatch: all jobs use the one immutable candidate SHA ----
candidate_out="$(python3 - "$WF" <<'PY'
import sys, yaml
wf = yaml.safe_load(open(sys.argv[1]))
dispatch = wf.get(True, {}).get("workflow_dispatch", {})
candidate = dispatch.get("inputs", {}).get("candidate_commit", {})
env = wf.get("env", {})
checkouts = []
for job_name, job in wf["jobs"].items():
    for step in job.get("steps", []):
        if not isinstance(step, dict) or not str(step.get("uses", "")).startswith("actions/checkout@"):
            continue
        checkouts.append((job_name, step.get("with", {}).get("ref"), step.get("with", {})))
control_jobs = {
    "verify-cuda-trusted-route",
    "cuda-contract-preflight",
    "cuda-package-rehearsal",
    "cuda-reranker-package-rehearsal",
    "wait-for-package-registry-visibility",
    "promote-npm-latest",
}
control = [entry for entry in checkouts if entry[1] == "${{ github.workflow_sha }}"]
ordinary = [entry for entry in checkouts if entry[1] == "${{ env.RELEASE_CHECKOUT_REF }}"]
ok = (
    candidate.get("type") == "string"
    and candidate.get("required", False) is False
    and "inputs.candidate_commit" in env.get("RELEASE_CHECKOUT_REF", "")
    and env.get("RELEASE_GATES_CANDIDATE_COMMIT") == "${{ inputs.candidate_commit || '' }}"
    and checkouts
    and len(checkouts) == len(ordinary) + len(control)
    and len(control) == len(control_jobs)
    and {job for job, _, _ in control} == control_jobs
    and all(with_.get("persist-credentials") is False for _, _, with_ in control)
    and all(
        job not in {
            "cuda-contract-preflight",
            "cuda-package-rehearsal",
            "cuda-reranker-package-rehearsal",
            "wait-for-package-registry-visibility",
        } or with_.get("path") == "control-plane"
        for job, _, with_ in control
    )
)
print("CANDIDATE", ok, len(checkouts), len(control))
PY
)"
if printf '%s\n' "$candidate_out" | grep -q '^CANDIDATE True'; then
  pass "dry-run dispatch allows only the five reviewed main-owned control-plane checkout exceptions"
else
  fail "release checkout may escape the candidate/tag ref only through the reviewed main-owned control plane: $candidate_out"
fi

# A release dry-run may target the already-merged release commit. GitHub's
# commit-to-pull-request association is not a release eligibility condition.
if python3 - "$WF" <<'PY'
import sys, yaml

workflow = yaml.safe_load(open(sys.argv[1]))
steps = workflow["jobs"]["verify-cuda-trusted-route"]["steps"]
retired = [step for step in steps if step.get("name") == "Fetch and normalize read-only candidate review facts"]
raise SystemExit(0 if len(retired) == 1 and retired[0].get("if") == "${{ github.event_name == 'retired' }}" else 1)
PY
then
  pass "dry-run CUDA routing does not require a candidate PR association"
else
  fail "dry-run CUDA routing must not require a candidate SHA to resolve to one PR"
fi

# --- R-REL-4c: ordered commit points (all-builds-passed -> tiered chain) ----
order_out="$(python3 - "$WF" <<'PY'
import sys, yaml
wf = yaml.safe_load(open(sys.argv[1]))
jobs = wf["jobs"]

def needs(job):
    n = jobs.get(job, {}).get("needs", [])
    return n if isinstance(n, list) else [n]

# all-builds-passed must gate on every build lane.
abp = set(needs("all-builds-passed"))
gate_ok = {
    "verify-release", "build-python", "build-python-cli", "build-python-mcp",
    "build-cli-release", "build-napi", "build-rust", "build-inspector",
    "cuda-package-rehearsal", "build-cuda-linux-x64-gnu",
} <= abp
print("GATE", gate_ok, sorted(abp))

canonical = jobs.get("build-cuda-linux-x64-gnu", {})
aggregate_text = str(jobs.get("all-builds-passed", {}))
canonical_ok = (
    canonical.get("if") == "${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true }}"
    and canonical.get("environment") == "cuda-unmerged-preflight"
    and {"verify-release", "verify-cuda-trusted-route"} <= set(needs("build-cuda-linux-x64-gnu"))
    and "needs.cuda-package-rehearsal.result == 'success'" in aggregate_text
    and "needs.build-cuda-linux-x64-gnu.result == 'success'" in aggregate_text
)
print("CANONICAL", canonical_ok)

tiers = [
    "publish-rust-t1-embedder-api",
    "publish-rust-t2-schema",
    "publish-rust-t3-query",
    "publish-rust-t4-embedder",
    "publish-rust-t4b-vector-simd",
    "publish-rust-t5-engine",
    "publish-rust-t6-facade",
    "publish-rust-t7-cli",
]
# t1 gated on all-builds-passed; each subsequent tier gated on its predecessor.
# publish-rust-t7-mcp runs in parallel with publish-rust-t7-cli after t6-facade.
chain_ok = "all-builds-passed" in needs(tiers[0]) and "publish-rust-t6-facade" in needs("publish-rust-t7-mcp")
for prev, cur in zip(tiers, tiers[1:]):
    if prev not in needs(cur):
        chain_ok = False
print("CHAIN", chain_ok)
PY
)"
if printf '%s\n' "$order_out" | grep -q '^GATE True'; then
  pass "all-builds-passed gates every build lane before any publish"
else
  fail "all-builds-passed missing a build-lane dependency: $(printf '%s' "$order_out" | grep '^GATE')"
fi
if printf '%s\n' "$order_out" | grep -q '^CANONICAL True'; then
  pass "canonical routes require the normal-name CUDA package build before publishers"
else
  fail "canonical CUDA package route or route-conditional aggregate gate is missing"
fi
if printf '%s\n' "$order_out" | grep -q '^CHAIN True'; then
  pass "tiered publish chain t1<-...<-t7 rooted at all-builds-passed"
else
  fail "tiered publish chain broken: $(printf '%s' "$order_out" | grep '^CHAIN')"
fi

# poll-for-resolvability replaced the fixed 60s sleep.
if grep -qE '^\s*run:\s*sleep 60\s*$' "$WF"; then
  fail "fixed 'sleep 60' index-propagation heuristic still present (R-REL-4c: poll, do not sleep)"
else
  pass "no fixed 'sleep 60' — index propagation is poll-for-resolvability"
fi
if grep -q 'wait-for-crate-version.sh' "$WF"; then
  pass "wait-for-crate-version.sh poll step wired into tiers"
else
  fail "wait-for-crate-version.sh poll step missing"
fi

# --- 0.8.22: initial npm dist-tag is `next`, never direct-to-latest ---------
tag_out="$(python3 - "$WF" <<'PY'
import sys, yaml
wf = yaml.safe_load(open(sys.argv[1]))
env = wf.get("env", {})
tag = env.get("NPM_DIST_TAG")
print("TAG", repr(tag))
print("NOTLATEST", tag is not None and tag != "latest")
PY
)"
if printf '%s\n' "$tag_out" | grep -q "^TAG 'next'"; then
  pass "npm NPM_DIST_TAG is next before post-smoke promotion"
else
  fail "npm dist-tag must be next for the 0.8.22 initial publish: $(printf '%s' "$tag_out" | grep '^TAG')"
fi

# R-REL-4f: both Linux platform binary publish jobs + the publish-time
# optionalDependencies injection are wired.
if python3 - "$WF" <<'PY'
import sys, yaml
wf = yaml.safe_load(open(sys.argv[1]))
required = {
    "publish-npm-platform-linux-x64-gnu",
    "publish-npm-platform-linux-arm64-gnu",
    "publish-npm-platform-darwin-x64",
    "publish-npm-platform-darwin-arm64",
    "publish-npm-platform-win32-x64-msvc",
}
sys.exit(0 if required <= set(wf["jobs"]) else 1)
PY
then
  pass "per-platform npm publish jobs cover the stable matrix"
else
  fail "stable-matrix npm platform publish jobs missing"
fi
if grep -q 'npm-inject-optional-deps.sh' "$WF"; then
  pass "publish-time optionalDependencies injection wired into publish-npm"
else
  fail "npm-inject-optional-deps.sh not wired into the workflow"
fi

# The main package must promote only after *all* registry smokes and
# co-tagging have succeeded. Platform packages stay on `next`.
promotion_out="$(python3 - "$WF" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
job = jobs.get("promote-npm-latest", {})
needs = set(job.get("needs", []))
required = {
    "post-publish-smoke",
    "post-publish-smoke-aarch64",
    "post-publish-smoke-darwin-x64",
    "post-publish-smoke-darwin-arm64",
    "post-publish-smoke-win32-x64",
    "co-tagging-assert",
}
text = str(job)
print("PROMOTION", required <= needs and "python3 scripts/release/promote-npm-latest.py" in text)
PY
)"
if printf '%s\n' "$promotion_out" | grep -q '^PROMOTION True'; then
  pass "main npm package promotes to latest only after every platform smoke"
else
  fail "latest promotion must wait for every platform smoke and co-tagging"
fi

# An artifact-service DNS failure must retry the upload from the same runner,
# retaining the already-built bytes. All release uploads use the same bounded
# helper, and its final result must require an artifact ID from GitHub.
UPLOAD_ACTION="$REPO_ROOT/.github/actions/upload-artifact-retry/action.yml"
JETSON_WF="$REPO_ROOT/.github/workflows/jetson-tegra-cuda-evidence.yml"
if [ -f "$UPLOAD_ACTION" ] \
   && ! grep -q 'uses: actions/upload-artifact@' "$WF" \
   && [ "$(grep -c 'uses: .*/upload-artifact-retry' "$WF")" -eq 18 ] \
   && ! grep -q 'uses: actions/upload-artifact@' "$JETSON_WF" \
   && [ "$(grep -c 'uses: .*/upload-artifact-retry' "$JETSON_WF")" -eq 1 ] \
   && [ "$(grep -c 'uses: actions/upload-artifact@' "$UPLOAD_ACTION")" -eq 3 ] \
   && grep -q 'overwrite: true' "$UPLOAD_ACTION" \
   && grep -q 'artifact-id' "$UPLOAD_ACTION"; then
  pass "release uploads and the single Jetson package upload retry in-place"
else
  fail "all 18 release uploads and the single Jetson package upload must use bounded retries"
fi

# Runner connectivity must be delivered by GitHub without touching build inputs.
if python3 - "$REPO_ROOT/.github/workflows/runner-readiness.yml" <<'PYREADINESS'
import re
import sys
from pathlib import Path

path = Path(sys.argv[1])
assert path.is_file(), "manual-only runner readiness workflow is missing"
text = path.read_text()
assert sorted(re.findall(r"^([a-z-]+):", text, re.M)) == sorted(["name", "on", "permissions", "jobs"])
assert text.split("on:\n", 1)[1].split("\npermissions:", 1)[0].strip() == "workflow_dispatch:"
assert "\npermissions: {}\n" in text
jobs_text = text.split("\njobs:\n", 1)[1]
jobs = dict(re.findall(r"^  ([a-z-]+):\n(.*?)(?=^  [a-z-]+:\n|\Z)", jobs_text, re.M | re.S))
assert len(re.findall(r"^  [a-z-]+:", jobs_text, re.M)) == len(jobs) == 3
expected = {
    "linux-gpu": ("[self-hosted, Linux, X64, gpu, cuda-12]", "bash"),
    "windows": ("[self-hosted, Windows, X64, windchill3-windows-11]", "pwsh"),
    "jetson": ("[self-hosted, Linux, ARM64, jetson, aarch64]", "bash"),
}
assert set(jobs) == set(expected)
for name, (labels, shell) in expected.items():
    body = jobs[name]
    assert sorted(re.findall(r"^    ([a-z-]+):", body, re.M)) == sorted(["if", "runs-on", "timeout-minutes", "steps"])
    assert "    if: github.ref == 'refs/heads/main'\n" in body
    assert f"    runs-on: {labels}\n" in body
    assert "    timeout-minutes: 3\n" in body
    assert body.count("      - ") == 1
    before, script = body.split("        run: |\n", 1)
    assert before.endswith(f"    steps:\n      - shell: {shell}\n")
    commands = [line.removeprefix("          ") for line in script.splitlines() if line.strip()]
    if shell == "bash":
        assert commands == [
            "set -euo pipefail",
            "printf 'runner_name=%s\\nrunner_os=%s\\nrunner_arch=%s\\n' \"$RUNNER_NAME\" \"$RUNNER_OS\" \"$RUNNER_ARCH\"",
            "hostname",
        ]
    else:
        assert commands == [
            'Write-Output "runner_name=$env:RUNNER_NAME"',
            'Write-Output "runner_os=$env:RUNNER_OS"',
            'Write-Output "runner_arch=$env:RUNNER_ARCH"',
            "hostname",
        ]
PYREADINESS
then
  pass "manual main-only readiness jobs print only runner identity and hostname"
else
  fail "runner readiness must be three bounded manual main-only identity jobs"
fi

if [ "$FAILED" -gt 0 ]; then
  printf '\n%d test(s) failed\n' "$FAILED" >&2
  exit 1
fi
printf '\nAll release-workflow-scope tests passed\n'
