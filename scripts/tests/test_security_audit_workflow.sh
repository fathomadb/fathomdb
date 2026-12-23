#!/usr/bin/env bash
# Contract checks for .github/workflows/security-audit.yml (0.8.36 Slice 10 WS-2).
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKFLOW="$REPO_ROOT/.github/workflows/security-audit.yml"

python3 - "$WORKFLOW" <<'PY'
import pathlib
import re
import sys
import yaml

path = pathlib.Path(sys.argv[1])
doc = yaml.safe_load(path.read_text(encoding="utf-8"))
assert isinstance(doc, dict), "workflow must parse as a mapping"

PINNED_USES_RE = re.compile(r"^[^@]+@[0-9a-f]{40}$")

on_block = doc.get("on", doc.get(True, {}))
pr_paths = set((on_block.get("pull_request") or {}).get("paths") or [])
for required_path in (
    "Cargo.lock",
    "dev/tools/module-boundary-gate/Cargo.lock",
    "dev/tools/mermaid/package-lock.json",
    "experiments/sdk_drivers/rust/Cargo.lock",
    "src/python/pyproject.toml",
    "src/python-cli/pyproject.toml",
    "src/python-mcp/pyproject.toml",
    "experiments/comp_drivers/surrealdb/Cargo.lock",
):
    assert required_path in pr_paths, f"missing pull_request path trigger: {required_path}"

jobs = doc.get("jobs") or {}

# 1. Blocking rust-supply-chain must audit root + module-boundary-gate + rust sdk driver,
# NOT eval-only surrealdb, and must run cargo audit with `if: always()` so cargo-deny
# failures cannot mask cargo-audit findings.
rust_job = jobs.get("rust-supply-chain") or {}
rust_steps = rust_job.get("steps") or []
rust_runs = "\n".join(str(s.get("run", "")) for s in rust_steps)
assert "dev/tools/module-boundary-gate/Cargo.lock" in rust_runs, (
    "rust-supply-chain must audit dev/tools/module-boundary-gate/Cargo.lock"
)
assert "experiments/sdk_drivers/rust/Cargo.lock" in rust_runs, (
    "rust-supply-chain must audit experiments/sdk_drivers/rust/Cargo.lock"
)
assert "experiments/comp_drivers/surrealdb/Cargo.lock" not in rust_runs, (
    "blocking rust-supply-chain must not audit eval-only surrealdb Cargo.lock"
)
audit_steps = [s for s in rust_steps if s.get("name") == "Run cargo audit"]
assert len(audit_steps) == 1, f"expected single 'Run cargo audit' step, got {len(audit_steps)}"
assert audit_steps[0].get("if") == "always()", (
    f"'Run cargo audit' must set if: always() so cargo-deny failures never skip cargo-audit, got {audit_steps[0].get('if')!r}"
)

# 2. Eval-only surrealdb audit must live in advisory rust-audit-experiments.
exp_rust = jobs.get("rust-audit-experiments")
assert isinstance(exp_rust, dict), "missing advisory rust-audit-experiments job"
assert exp_rust.get("continue-on-error") is True, (
    "rust-audit-experiments must set continue-on-error: true"
)
exp_rust_runs = "\n".join(str(s.get("run", "")) for s in exp_rust.get("steps") or [])
assert "experiments/comp_drivers/surrealdb/Cargo.lock" in exp_rust_runs, (
    "rust-audit-experiments must audit experiments/comp_drivers/surrealdb/Cargo.lock"
)

# 3. Blocking npm-audit must cover root + src/ts only; dev/tools/mermaid must be advisory.
npm_job = jobs.get("npm-audit") or {}
npm_runs = "\n".join(
    f"{s.get('working-directory', '')}:{s.get('run', '')}" for s in npm_job.get("steps") or []
)
assert "dev/tools/mermaid" not in npm_runs, (
    "blocking npm-audit must not include non-shipped dev/tools/mermaid"
)
npm_dev = jobs.get("npm-audit-dev-tools")
assert isinstance(npm_dev, dict), "missing advisory npm-audit-dev-tools job"
assert npm_dev.get("continue-on-error") is True, (
    "npm-audit-dev-tools must set continue-on-error: true"
)
npm_dev_text = "\n".join(
    f"{s.get('working-directory', '')}:{s.get('run', '')}" for s in npm_dev.get("steps") or []
)
assert "dev/tools/mermaid" in npm_dev_text, (
    "npm-audit-dev-tools must audit dev/tools/mermaid"
)

# 4. Blocking pip-audit must cover all 3 shipped Python manifests.
pip_job = jobs.get("pip-audit") or {}
pip_runs = "\n".join(str(s.get("run", "")) for s in pip_job.get("steps") or [])
for manifest in (
    "src/python/pyproject.toml",
    "src/python-cli/pyproject.toml",
    "src/python-mcp/pyproject.toml",
):
    assert manifest in pip_runs, f"pip-audit must check {manifest}"

# 5. Every action uses: across all jobs must be pinned to a full 40-hex commit SHA.
for job_name, job_cfg in jobs.items():
    for step_idx, step in enumerate(job_cfg.get("steps") or []):
        uses = step.get("uses")
        if uses is not None:
            assert PINNED_USES_RE.fullmatch(str(uses).strip()), (
                f"job {job_name} step[{step_idx}] uses non-40-hex pin: {uses!r}"
            )

print("PASS test_security_audit_workflow")
PY
