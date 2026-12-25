#!/usr/bin/env python3
"""Fail closed when the release-candidate native contract drifts.

Usage: ``python3 scripts/check-release-contract-truth.py``.

This intentionally parses only the small, known-shaped release workflow
blocks.  GitHub's workflow syntax remains actionlint's responsibility.  Public
documentation is intentionally excluded: it describes only published
artifacts and is checked by ``check-public-doc-truth.py``.  The capability
manifest records the last public native-artifact state; candidate package
versions instead follow the workspace's Axis-W version.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import sys


READY_STATUSES = {"published", "release-ready"}
EXPECTED_READY_TRIPLES = {
    "linux-x64-gnu",
    "linux-arm64-gnu",
    "darwin-x64",
    "darwin-arm64",
    "win32-x64-msvc",
}
CUDA_LINUX_X64 = ("ubuntu-latest", "x86_64-unknown-linux-gnu", "linux-x64-gnu")
CANONICAL_CUDA_ROUTE_IF = "${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true }}"
RELEASE_JOB_NEEDS = {
    "publish-rust-t1-embedder-api": ("all-builds-passed",),
    "publish-rust-t2-schema": ("publish-rust-t1-embedder-api",),
    "publish-rust-t3-query": ("publish-rust-t2-schema",),
    "publish-rust-t4-embedder": ("publish-rust-t3-query",),
    "publish-rust-t4b-vector-simd": ("publish-rust-t4-embedder",),
    "publish-rust-t5-engine": ("publish-rust-t4b-vector-simd",),
    "publish-rust-t6-facade": ("publish-rust-t5-engine",),
    "publish-rust-t7-cli": ("publish-rust-t6-facade",),
    "publish-rust-t7-mcp": ("publish-rust-t6-facade",),
    "publish-pypi": ("publish-rust-t5-engine",),
    "publish-npm-platform-linux-x64-gnu": ("all-builds-passed",),
    "publish-npm-platform-linux-arm64-gnu": ("all-builds-passed",),
    "publish-npm-platform-darwin-x64": ("all-builds-passed",),
    "publish-npm-platform-darwin-arm64": ("all-builds-passed",),
    "publish-npm-platform-win32-x64-msvc": ("all-builds-passed",),
    "publish-npm": (
        "publish-rust-t5-engine",
        "publish-npm-platform-linux-x64-gnu",
        "publish-npm-platform-linux-arm64-gnu",
        "publish-npm-platform-darwin-x64",
        "publish-npm-platform-darwin-arm64",
        "publish-npm-platform-win32-x64-msvc",
    ),
    "wait-for-package-registry-visibility": (
        "publish-rust-t7-cli",
        "publish-rust-t7-mcp",
        "publish-pypi",
        "publish-npm",
    ),
    "post-publish-smoke": ("wait-for-package-registry-visibility",),
    "post-publish-smoke-aarch64": ("wait-for-package-registry-visibility",),
    "post-publish-smoke-darwin-x64": ("wait-for-package-registry-visibility",),
    "post-publish-smoke-darwin-arm64": ("wait-for-package-registry-visibility",),
    "post-publish-smoke-win32-x64": ("wait-for-package-registry-visibility",),
    "co-tagging-assert": (
        "publish-rust-t7-cli",
        "publish-rust-t7-mcp",
        "publish-pypi",
        "publish-npm",
    ),
    "promote-npm-latest": (
        "post-publish-smoke",
        "post-publish-smoke-aarch64",
        "post-publish-smoke-darwin-x64",
        "post-publish-smoke-darwin-arm64",
        "post-publish-smoke-win32-x64",
        "co-tagging-assert",
    ),
    "github-release": ("promote-npm-latest",),
    "record-v0820-partial-registry-recovery": (
        "publish-rust-t7-cli",
        "publish-pypi",
        "post-publish-smoke",
    ),
}
RECOVERY_ROUTE = (
    "github.event_name == 'workflow_dispatch' && inputs.recovery_skip_npm == true "
    "&& inputs.release_version == '0.8.20'"
)
RECOVERY_ALLOWED_JOBS = {
    "publish-rust-t1-embedder-api",
    "publish-rust-t2-schema",
    "publish-rust-t3-query",
    "publish-rust-t4-embedder",
    "publish-rust-t4b-vector-simd",
    "publish-rust-t5-engine",
    "publish-rust-t6-facade",
    "publish-rust-t7-cli",
    "publish-pypi",
}
JOB_HEADER = re.compile(r"^  ([A-Za-z][A-Za-z0-9_-]*):\s*$")
MATRIX_RUNNER = re.compile(r"^          - runner: ([^\s#]+)\s*$")
MATRIX_VALUE = re.compile(r"^            ([a-z_]+): ([^\s#]+)\s*$")
RUNNER = re.compile(r"^    runs-on: ([^\s#]+)\s*$", re.MULTILINE)
MATRIX_RUNS_ON = re.compile(r"^    runs-on: \$\{\{ matrix\.runner \}\}\s*$", re.MULTILINE)
INLINE_NEEDS = re.compile(r"^    needs: \[([^]]*)\]\s*$", re.MULTILINE)
SCALAR_NEEDS = re.compile(r"^    needs: ([A-Za-z0-9_-]+)\s*$", re.MULTILINE)
SHARED_SMOKE_COMMAND = re.compile(
    r'^        run: bash "scripts/release/smoke/smoke-\$\{\{ matrix\.smoke \}\}\.sh" '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
UNIX_WHEEL_SMOKE = re.compile(
    r'^(?:      - |        )run: bash scripts/release/smoke/smoke-pypi-wheel\.sh '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
UNIX_NPM_SMOKE = re.compile(
    r'^(?:      - |        )run: bash scripts/release/smoke/smoke-npm-package\.sh '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
UNIX_MCP_SMOKE = re.compile(
    r'^(?:      - |        )run: bash scripts/release/smoke/smoke-pypi-mcp\.sh '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
WINDOWS_WHEEL_SMOKE = re.compile(
    r'^        run: \./scripts/release/smoke/smoke-pypi-wheel\.ps1 '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
WINDOWS_MCP_SMOKE = re.compile(
    r'^        run: \./scripts/release/smoke/smoke-pypi-mcp\.ps1 '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
WINDOWS_NPM_SMOKE = re.compile(
    r'^        run: \./scripts/release/smoke/smoke-npm-package\.ps1 '
    r'"\$\{\{ steps\.ver\.outputs\.version \}\}"\s*$',
    re.MULTILINE,
)
PROMOTION_COMMAND = re.compile(
    r'^        run: python3 scripts/release/promote-npm-latest\.py "\$\{RELEASE_TAG#v\}"\s*$',
    re.MULTILINE,
)
CONTINUE_ON_ERROR = re.compile(
    r"^\s+continue-on-error:\s*(?P<value>[^#\n]+?)(?:\s+#.*)?$",
    re.MULTILINE,
)
UNSAFE_STATUS_BYPASS = re.compile(
    r"(?:\b(?:cancelled|failure)\s*\(|!\s*(?:\(\s*)*success\s*\()",
    re.IGNORECASE,
)


def root() -> Path:
    return Path(os.environ.get("REPO_ROOT", Path(__file__).parent.parent)).resolve()


def fail(message: str) -> None:
    print(f"FAIL release-contract-truth: {message}", file=sys.stderr)
    raise SystemExit(1)


def read_json(path: Path) -> dict:
    try:
        value = json.loads(path.read_text())
    except (OSError, json.JSONDecodeError) as exc:
        fail(f"cannot read {path}: {exc}")
    if not isinstance(value, dict):
        fail(f"{path} must contain a JSON object")
    return value


def workspace_release(path: Path) -> str:
    """Read the candidate Axis-W version from ``[workspace.package]``."""
    try:
        text = path.read_text()
    except OSError as exc:
        fail(f"cannot read {path}: {exc}")
    match = re.search(
        r"(?ms)^\[workspace\.package\]\n.*?^version\s*=\s*\"(\d+\.\d+\.\d+)\"\s*$",
        text,
    )
    if not match:
        fail("Cargo.toml lacks a semver [workspace.package] version")
    return match.group(1)


def workflow_jobs(path: Path) -> dict[str, str]:
    try:
        lines = path.read_text().splitlines()
    except OSError as exc:
        fail(f"cannot read {path}: {exc}")

    starts: list[tuple[str, int]] = []
    for index, line in enumerate(lines):
        match = JOB_HEADER.match(line)
        if match:
            starts.append((match.group(1), index))
    if not starts:
        fail("release workflow has no recognized jobs")

    jobs: dict[str, str] = {}
    for offset, (name, start) in enumerate(starts):
        if name in jobs:
            fail(f"release workflow declares job {name!r} more than once")
        end = starts[offset + 1][1] if offset + 1 < len(starts) else len(lines)
        jobs[name] = "\n".join(lines[start:end]) + "\n"
    return jobs


def matrix_rows(job_name: str, block: str, label_required: bool) -> list[tuple[str, str, str | None]]:
    lines = block.splitlines()
    rows: list[tuple[str, str, str | None]] = []
    for start, line in enumerate(lines):
        match = MATRIX_RUNNER.match(line)
        if not match:
            continue
        values: dict[str, str] = {}
        for candidate in lines[start + 1 :]:
            if MATRIX_RUNNER.match(candidate) or (candidate and len(candidate) - len(candidate.lstrip()) < 12):
                break
            value = MATRIX_VALUE.match(candidate)
            if value:
                values[value.group(1)] = value.group(2)
        target = values.get("target")
        if target is None:
            fail(f"{job_name} matrix row for runner {match.group(1)!r} has no target")
        label = values.get("label")
        if label_required and label is None:
            fail(f"{job_name} matrix row for target {target!r} has no N-API label")
        rows.append((match.group(1), target, label))
    if not rows:
        fail(f"{job_name} has no recognized matrix rows")
    return rows


def needs(job_name: str, block: str) -> list[str]:
    inline = INLINE_NEEDS.search(block)
    if inline:
        values = [value.strip() for value in inline.group(1).split(",") if value.strip()]
    else:
        scalar = SCALAR_NEEDS.search(block)
        if scalar:
            values = [scalar.group(1)]
        else:
            match = re.search(r"^    needs:\s*$\n((?:      - [A-Za-z0-9_-]+\s*$\n?)+)", block, re.MULTILINE)
            if not match:
                fail(f"{job_name} has no recognized needs block")
            values = re.findall(r"^      - ([A-Za-z0-9_-]+)\s*$", match.group(1), re.MULTILINE)
    if len(values) != len(set(values)):
        fail(f"{job_name} repeats a dependency")
    return values


def expected_package_fields(triple: str) -> tuple[list[str], list[str], list[str] | None]:
    if triple.startswith("linux-"):
        _, cpu, libc = triple.split("-", maxsplit=2)
        if libc != "gnu":
            fail(f"release-ready Linux triple {triple!r} is not glibc")
        return ["linux"], [cpu], ["glibc"]
    if triple.startswith("darwin-"):
        return ["darwin"], [triple.removeprefix("darwin-")], None
    if triple.startswith("win32-"):
        _, cpu, toolchain = triple.split("-", maxsplit=2)
        if toolchain != "msvc":
            fail(f"release-ready Windows triple {triple!r} is not MSVC")
        return ["win32"], [cpu], None
    fail(f"release-ready triple {triple!r} is not a supported platform family")


def require_runner(job_name: str, block: str, expected: str) -> None:
    match = RUNNER.search(block)
    if not match:
        fail(f"{job_name} has no recognized runs-on")
    if match.group(1) != expected:
        fail(f"{job_name} runs on {match.group(1)!r}, expected {expected!r}")


def require_matrix_runner(job_name: str, block: str) -> None:
    if not MATRIX_RUNS_ON.search(block):
        fail(f"{job_name} must run each matrix entry on ${{{{ matrix.runner }}}}")


def require_smoke_commands(job_name: str, block: str, runner: str) -> None:
    if job_name == "post-publish-smoke":
        smoke_matrix = re.search(r"^        smoke: (.+)$", block, re.MULTILINE)
        if smoke_matrix is None or not all(
            token in smoke_matrix.group(1)
            for token in ('"pypi-wheel"', '"pypi-mcp"', '"crates-mcp"', '"npm-package"')
        ):
            fail(
                f"{job_name} matrix must select Python-wheel, Python-MCP, crates-MCP, and npm-package smokes"
            )
        if not SHARED_SMOKE_COMMAND.search(block):
            fail(f"{job_name} must execute the selected shared smoke command")
        return

    wheel = WINDOWS_WHEEL_SMOKE if runner == "windows-latest" else UNIX_WHEEL_SMOKE
    mcp = WINDOWS_MCP_SMOKE if runner == "windows-latest" else UNIX_MCP_SMOKE
    npm = WINDOWS_NPM_SMOKE if runner == "windows-latest" else UNIX_NPM_SMOKE
    if not wheel.search(block) or not mcp.search(block) or not npm.search(block):
        fail(f"{job_name} must execute Python-wheel, Python-MCP, and npm-package smoke commands")


def require_failing_smoke_stops(job_name: str, block: str) -> None:
    for match in CONTINUE_ON_ERROR.finditer(block):
        if match.group("value").strip().lower() != "false":
            fail(f"{job_name} must not use a non-false continue-on-error setting")


def job_condition(job_name: str, block: str) -> str:
    conditions = re.findall(r"^    if:\s*(.+)$", block, re.MULTILINE)
    if len(conditions) != 1:
        fail(f"{job_name} must have exactly one recognized job-level if condition")
    return conditions[0].strip()


def expected_release_condition(job_name: str, expected_needs: tuple[str, ...]) -> str:
    success = [f"needs.{dependency}.result == 'success'" for dependency in expected_needs]
    candidate_release = "always() && inputs.candidate_commit == '' && inputs.dry_run != true"
    if job_name == "wait-for-package-registry-visibility":
        guarded = [
            f"needs.{dependency}.result == 'success'"
            if dependency in RECOVERY_ALLOWED_JOBS
            else f"(({RECOVERY_ROUTE}) || needs.{dependency}.result == 'success')"
            for dependency in expected_needs
        ]
        return "${{ " + " && ".join([candidate_release, *guarded]) + " }}"
    if job_name == "post-publish-smoke":
        return "${{ " + " && ".join([candidate_release, *success]) + " }}"
    if job_name == "record-v0820-partial-registry-recovery":
        return "${{ " + " && ".join(["always()", "inputs.candidate_commit == ''", RECOVERY_ROUTE, *success]) + " }}"
    route = [candidate_release]
    if job_name not in RECOVERY_ALLOWED_JOBS:
        route.append(f"!({RECOVERY_ROUTE})")
    return "${{ " + " && ".join([*route, *success]) + " }}"


def require_fail_closed_release_job(
    job_name: str,
    block: str,
    expected_needs: tuple[str, ...],
) -> None:
    condition = job_condition(job_name, block)
    actual_needs = needs(job_name, block)
    if set(actual_needs) != set(expected_needs):
        fail(f"{job_name} dependencies are {actual_needs}, expected {list(expected_needs)}")
    expected_condition = expected_release_condition(job_name, expected_needs)
    if condition != expected_condition:
        fail(f"{job_name} must use its exact fail-closed canonical/recovery condition")
    if UNSAFE_STATUS_BYPASS.search(condition):
        fail(f"{job_name} must not accept a failed or cancelled dependency state")
    if job_name == "wait-for-package-registry-visibility":
        required = (
            "path: control-plane",
            "path: release-source",
            "python3 control-plane/scripts/release/wait-for-registry-version.py wait-release",
            "--repo-root release-source",
        )
        for fragment in required:
            if fragment not in block:
                fail(f"{job_name} lacks recovery-safe control/data split: {fragment}")


def require_trusted_linux_x64_cuda_producer(jobs: dict[str, str]) -> None:
    job_name = "cuda-package-rehearsal"
    block = jobs.get(job_name)
    if block is None:
        fail("release workflow lacks the sole trusted Linux x64 CUDA package producer")
    required = (
        "needs: [verify-release, verify-cuda-trusted-route, cuda-contract-preflight]",
        "if: ${{ github.event_name == 'workflow_dispatch' && inputs.dry_run == true }}",
        "runs-on: [self-hosted, Linux, X64, gpu, cuda-12]",
        "environment: cuda-unmerged-preflight",
        "permissions:\n      contents: read",
        "ref: ${{ github.workflow_sha }}",
        "persist-credentials: false",
        "control-plane/scripts/release/verify-cuda-unmerged-receipt.py",
        "control-plane/scripts/release/verify-cuda-preflight-witness.py",
        "ref: ${{ env.RELEASE_CHECKOUT_REF }}",
        "bash ../control-plane/scripts/release/cuda-package-rehearsal-smoke.sh",
        "bash control-plane/scripts/release/cuda-package-rehearsal.sh",
    )
    for fragment in required:
        if fragment not in block:
            fail(f"{job_name} is missing required trusted-producer fragment {fragment!r}")
    if "contents: write" in block or "id-token: write" in block or "registry-url:" in block:
        fail("trusted Linux x64 CUDA producer must not receive publishing capability")
    for publisher_artifact in (
        "name: python-dist-x86_64-unknown-linux-gnu",
        "name: napi-linux-x64-gnu",
    ):
        if publisher_artifact in block:
            fail("candidate CUDA rehearsal must not emit a canonical publisher-name artifact")

    canonical_name = "build-cuda-linux-x64-gnu"
    canonical = jobs.get(canonical_name)
    if canonical is None:
        fail("release workflow lacks the canonical Linux x64 CUDA package producer")
    if f"if: {CANONICAL_CUDA_ROUTE_IF}" not in canonical:
        fail("canonical CUDA package producer must run on every tag or non-dry-run route")
    required = (
        "needs: [verify-release, verify-cuda-trusted-route]",
        "runs-on: [self-hosted, Linux, X64, gpu, cuda-12]",
        "environment: cuda-unmerged-preflight",
        "permissions:\n      contents: read",
        "ref: ${{ env.RELEASE_CHECKOUT_REF }}",
        "persist-credentials: false",
        'bash scripts/release/cuda-preflight.sh "${{ github.workspace }}/cuda-canonical-preflight-witness" --rerank-cuda',
        "name: python-dist-x86_64-unknown-linux-gnu",
        "name: napi-linux-x64-gnu",
    )
    for fragment in required:
        if fragment not in canonical:
            fail(f"canonical CUDA package producer is missing {fragment!r}")
    for forbidden in (
        "contents: write", "id-token: write", "registry-url:", "candidate_commit",
        "cuda-unmerged-route-receipt", "cuda-package-rehearsal", "npm publish", "twine upload", "cargo publish",
    ):
        if forbidden in canonical:
            fail(f"canonical CUDA package producer must not publish or consume a candidate route: {forbidden!r}")

    all_builds = jobs.get("all-builds-passed")
    if all_builds is None or job_name not in needs("all-builds-passed", all_builds):
        fail("all-builds-passed must depend on the trusted Linux x64 CUDA producer")
    if canonical_name not in needs("all-builds-passed", all_builds):
        fail("all-builds-passed must depend on the canonical CUDA package producer")
    for route_condition in (
        "github.event_name == 'workflow_dispatch' && inputs.dry_run == true && needs.cuda-package-rehearsal.result == 'success'",
        "(github.event_name != 'workflow_dispatch' || inputs.dry_run != true) && needs.build-cuda-linux-x64-gnu.result == 'success'",
    ):
        if route_condition not in all_builds:
            fail("all-builds-passed must select the candidate rehearsal or canonical producer by route")

    for publisher in RELEASE_JOB_NEEDS:
        publisher_block = jobs.get(publisher)
        if publisher_block is None:
            fail(f"release workflow lacks {publisher}")
        if "cuda-package-rehearsal" in publisher_block:
            fail(f"{publisher} must not consume a candidate CUDA rehearsal artifact")


def main() -> None:
    repo = root()
    manifest = read_json(repo / "dev/platform-capabilities.json")
    manifest_release = manifest.get("release")
    platforms = manifest.get("platforms")
    if not isinstance(manifest_release, str) or not isinstance(platforms, list):
        fail("platform manifest must declare a string release and platforms list")
    if not all(isinstance(entry, dict) for entry in platforms):
        fail("platform manifest contains a non-object platform")
    release = workspace_release(repo / "Cargo.toml")

    ready = [entry for entry in platforms if entry.get("status") in READY_STATUSES]
    triples = [entry.get("triple") for entry in ready]
    if any(not isinstance(triple, str) for triple in triples):
        fail("release-ready platform has no string triple")
    if len(triples) != len(set(triples)):
        fail("release-ready platform matrix has a duplicate triple")

    forbidden = [
        triple for triple in triples
        if "musl" in triple or triple.startswith("win32-arm") or triple.startswith("win32-ia32")
    ]
    if forbidden:
        fail(f"unsupported triplets became release-ready: {sorted(forbidden)}")
    if set(triples) != EXPECTED_READY_TRIPLES:
        fail(
            "release-ready platform matrix must be exactly "
            f"{sorted(EXPECTED_READY_TRIPLES)}, got {sorted(triples)}"
        )

    for entry in ready:
        for field in ("triple", "rust_target", "runner", "smoke_job", "npm_package", "package_dir"):
            if not isinstance(entry.get(field), str) or not entry[field]:
                fail(f"release-ready platform {entry.get('triple')!r} lacks {field}")

    jobs = workflow_jobs(repo / ".github/workflows/release.yml")
    for job_name, expected_needs in RELEASE_JOB_NEEDS.items():
        block = jobs.get(job_name)
        if block is None:
            fail(f"release workflow lacks {job_name}")
        require_fail_closed_release_job(job_name, block, expected_needs)

    expected_build = {(entry["runner"], entry["rust_target"]) for entry in ready}
    cuda_build = CUDA_LINUX_X64[:2]
    if cuda_build not in expected_build:
        fail("platform manifest lacks the Linux x64 native triple routed through trusted CUDA rehearsal")
    expected_ordinary_build = expected_build - {cuda_build}
    for job_name, label_required in (("build-python", False), ("build-napi", True)):
        block = jobs.get(job_name)
        if block is None:
            fail(f"release workflow lacks {job_name}")
        require_matrix_runner(job_name, block)
        rows = matrix_rows(job_name, block, label_required)
        actual = {(runner, target) for runner, target, _ in rows}
        if len(rows) != len(actual):
            fail(f"{job_name} matrix repeats a runner/target row")
        if actual != expected_ordinary_build:
            fail(
                f"{job_name} ordinary runner/target coverage is {sorted(actual)}, "
                f"expected {sorted(expected_ordinary_build)}"
            )
        if label_required:
            expected_napi = {
                (entry["runner"], entry["rust_target"], entry["triple"])
                for entry in ready
                if entry["triple"] != CUDA_LINUX_X64[2]
            }
            actual_napi = set(rows)
            if len(rows) != len(actual_napi) or actual_napi != expected_napi:
                fail(f"build-napi runner/target/label coverage is {sorted(actual_napi)}, expected {sorted(expected_napi)}")

    require_trusted_linux_x64_cuda_producer(jobs)

    cli_block = jobs.get("build-python-cli")
    if cli_block is None:
        fail("release workflow lacks build-python-cli")
    require_matrix_runner("build-python-cli", cli_block)
    cli_rows = matrix_rows("build-python-cli", cli_block, False)
    actual_cli = {(runner, target) for runner, target, _ in cli_rows}
    if len(cli_rows) != len(actual_cli):
        fail("build-python-cli matrix repeats a runner/target row")
    if actual_cli != expected_build:
        fail(
            f"build-python-cli runner/target coverage is {sorted(actual_cli)}, "
            f"expected {sorted(expected_build)}"
        )
    for fragment in (
        "scripts/release/smoke/smoke-cli-wheel-migrate.sh",
        "scripts/release/smoke/smoke-cli-wheel-migrate.ps1",
    ):
        if fragment not in cli_block:
            fail(f"build-python-cli is missing required CLI wheel smoke fragment {fragment!r}")
    all_builds = jobs.get("all-builds-passed")
    if all_builds is None or "build-python-cli" not in needs("all-builds-passed", all_builds):
        fail("all-builds-passed must depend on build-python-cli")
    if "needs.build-python-cli.result == 'success'" not in all_builds:
        fail("all-builds-passed must gate on build-python-cli success")
    for consumer in ("publish-pypi", "github-release"):
        consumer_block = jobs.get(consumer)
        if consumer_block is None or "pattern: python-cli-dist-*" not in consumer_block:
            fail(f"{consumer} must download python-cli-dist-* artifacts")

    mcp_block = jobs.get("build-python-mcp")
    if mcp_block is None:
        fail("release workflow lacks build-python-mcp")
    require_matrix_runner("build-python-mcp", mcp_block)
    mcp_rows = matrix_rows("build-python-mcp", mcp_block, False)
    actual_mcp = {(runner, target) for runner, target, _ in mcp_rows}
    if len(mcp_rows) != len(actual_mcp):
        fail("build-python-mcp matrix repeats a runner/target row")
    if actual_mcp != expected_build:
        fail(
            f"build-python-mcp runner/target coverage is {sorted(actual_mcp)}, "
            f"expected {sorted(expected_build)}"
        )
    for fragment in (
        "--features default-embedder",
        "scripts/check_python_wheel_contents.py --kind mcp",
        "scripts/release/smoke/smoke-gh-release-mcp.sh",
        "name: python-mcp-dist-${{ matrix.target }}",
        "name: mcp-${{ matrix.target }}",
    ):
        if fragment not in mcp_block:
            fail(f"build-python-mcp is missing required fragment {fragment!r}")
    if "build-python-mcp" not in needs("all-builds-passed", all_builds):
        fail("all-builds-passed must depend on build-python-mcp")
    if "needs.build-python-mcp.result == 'success'" not in all_builds:
        fail("all-builds-passed must gate on build-python-mcp success")
    for consumer in ("publish-pypi", "github-release"):
        consumer_block = jobs.get(consumer)
        if consumer_block is None or "pattern: python-mcp-dist-*" not in consumer_block:
            fail(f"{consumer} must download python-mcp-dist-* artifacts")
    github_release_block = jobs.get("github-release")
    if github_release_block is None or "pattern: mcp-*" not in github_release_block:
        fail("github-release must download mcp-* artifacts")

    cli_release_block = jobs.get("build-cli-release")
    if cli_release_block is None:
        fail("release workflow lacks build-cli-release")
    require_matrix_runner("build-cli-release", cli_release_block)
    cli_release_rows = matrix_rows("build-cli-release", cli_release_block, False)
    actual_cli_release = {(runner, target) for runner, target, _ in cli_release_rows}
    if len(cli_release_rows) != len(actual_cli_release):
        fail("build-cli-release matrix repeats a runner/target row")
    if actual_cli_release != expected_build:
        fail(
            f"build-cli-release runner/target coverage is {sorted(actual_cli_release)}, "
            f"expected {sorted(expected_build)}"
        )
    cli_release_needs = set(needs("build-cli-release", cli_release_block))
    if not {"verify-release", "verify-cuda-trusted-route"} <= cli_release_needs:
        fail("build-cli-release must depend on verify-release and verify-cuda-trusted-route")
    if UNSAFE_STATUS_BYPASS.search(cli_release_block):
        fail("build-cli-release must not use an unsafe status bypass")
    for fragment in (
        "permissions:\n      contents: read",
        "ref: ${{ env.RELEASE_CHECKOUT_REF }}",
        "persist-credentials: false",
        "--features default-embedder",
        "scripts/release/provision-cli-manylinux-x86_64.sh",
        "scripts/release/provision-napi-manylinux.sh",
        "scripts/release/package-cli-binary.sh",
        "scripts/release/smoke/smoke-gh-release-cli.sh",
        "uses: ./.github/actions/upload-artifact-retry",
        "name: cli-release-${{ matrix.target }}",
        "if-no-files-found: error",
    ):
        if fragment not in cli_release_block:
            fail(f"build-cli-release is missing required fragment {fragment!r}")
    if "build-cli-release" not in needs("all-builds-passed", all_builds):
        fail("all-builds-passed must depend on build-cli-release")
    if "needs.build-cli-release.result == 'success'" not in all_builds:
        fail("all-builds-passed must gate on build-cli-release success")
    if github_release_block is None or "pattern: cli-release-*" not in github_release_block:
        fail("github-release must download cli-release-* artifacts")

    # Verify promote-npm-release.yml downloads cli-release-* with explicit
    # exclusions for all 9 historical tags (0.8.30..0.8.38).
    promote_wf_path = repo / ".github/workflows/promote-npm-release.yml"
    if not promote_wf_path.is_file():
        fail("missing .github/workflows/promote-npm-release.yml")
    promote_jobs = workflow_jobs(promote_wf_path)
    promote_gh = promote_jobs.get("github-release")
    if promote_gh is None:
        fail("promote-npm-release.yml lacks github-release job")
    steps_match = re.search(r"^(\s*)steps:\s*$", promote_gh, re.MULTILINE)
    if steps_match is None:
        fail("promote-npm-release.yml github-release lacks steps:")
    steps_body = promote_gh[steps_match.end() :]
    step_indent_match = re.search(r"^( +)-\s", steps_body, re.MULTILINE)
    if step_indent_match is None:
        fail("promote-npm-release.yml github-release has no YAML step entries")
    step_indent = step_indent_match.group(1)
    step_starts = [
        m.start()
        for m in re.finditer(rf"^{re.escape(step_indent)}-\s", steps_body, re.MULTILINE)
    ]
    promote_steps = [
        steps_body[start : step_starts[idx + 1] if idx + 1 < len(step_starts) else len(steps_body)]
        for idx, start in enumerate(step_starts)
    ]
    cli_dl_steps = [
        step
        for step in promote_steps
        if re.search(r"(?:^|\n)\s*(?:-\s+)?uses:\s*actions/download-artifact@", step)
        and re.search(r"(?:^|\n)\s+pattern:\s*cli-release-\*\s*(?:#.*)?(?:\n|$)", step)
    ]
    if len(cli_dl_steps) != 1:
        fail("promote-npm-release.yml github-release must download cli-release-* artifacts in one step")
    cli_dl_step = cli_dl_steps[0]
    cli_dl_if_match = re.search(r"(?:^|\n)\s*(?:-\s+)?if:\s*([^\n]+)", cli_dl_step)
    if cli_dl_if_match is None:
        fail("promote-npm-release.yml cli-release-* download step must guard historical releases with if:")
    cli_dl_if = cli_dl_if_match.group(1)
    for hist_tag in (
        "0.8.30",
        "0.8.31",
        "0.8.32",
        "0.8.33",
        "0.8.34",
        "0.8.35",
        "0.8.36",
        "0.8.37",
        "0.8.38",
    ):
        if f"inputs.release_version != '{hist_tag}'" not in cli_dl_if:
            fail(
                "promote-npm-release.yml cli-release-* download must exclude historical "
                f"release {hist_tag!r}"
            )

    # Verify pin parity across rust-toolchain.toml, Dockerfile.cli-manylinux-x86_64,
    # provision-cli-manylinux-x86_64.sh, and release.yml build-cli-release.
    toolchain_path = repo / "rust-toolchain.toml"
    cli_dockerfile_path = repo / "scripts/release/Dockerfile.cli-manylinux-x86_64"
    cli_provision_path = repo / "scripts/release/provision-cli-manylinux-x86_64.sh"
    for req_path in (toolchain_path, cli_dockerfile_path, cli_provision_path):
        if not req_path.is_file():
            fail(f"missing CLI manylinux contract file: {req_path.relative_to(repo)}")
    toolchain_text = toolchain_path.read_text(encoding="utf-8")
    rust_match = re.search(r'^channel\s*=\s*"([^"]+)"', toolchain_text, re.MULTILINE)
    if rust_match is None:
        fail("rust-toolchain.toml must declare channel = \"<version>\"")
    pinned_rust = rust_match.group(1)
    cli_dockerfile = cli_dockerfile_path.read_text(encoding="utf-8")
    cli_provision = cli_provision_path.read_text(encoding="utf-8")
    if not re.search(
        r"^FROM quay\.io/pypa/manylinux_2_28_x86_64@sha256:[0-9a-f]{64}$",
        cli_dockerfile,
        re.MULTILINE,
    ):
        fail("Dockerfile.cli-manylinux-x86_64 must digest-pin manylinux_2_28_x86_64")

    def extract_arg(text: str, key: str, source: str) -> str:
        m = re.search(rf"^ARG {re.escape(key)}=([^\s]+)$", text, re.MULTILINE)
        if m is None:
            fail(f"{source} missing ARG {key}")
        return m.group(1)

    def extract_sh_var(text: str, key: str, source: str) -> str:
        m = re.search(rf"^{re.escape(key)}='([^']+)'$", text, re.MULTILINE)
        if m is None:
            fail(f"{source} missing {key}='...'")
        return m.group(1)

    docker_rust = extract_arg(cli_dockerfile, "RUST_VERSION", "Dockerfile.cli-manylinux-x86_64")
    prov_rust = extract_sh_var(
        cli_provision, "CLI_RUST_VERSION", "provision-cli-manylinux-x86_64.sh"
    )
    if docker_rust != pinned_rust or prov_rust != pinned_rust:
        fail(
            f"CLI manylinux Rust pin drift: rust-toolchain.toml={pinned_rust!r}, "
            f"Dockerfile={docker_rust!r}, provisioner={prov_rust!r}"
        )
    for df_key, sh_key in (
        ("CLI_GCC_VERSION", "CLI_GCC_VERSION"),
        ("CLI_GCC_RPM", "CLI_GCC_RPM"),
        ("CLI_GXX_RPM", "CLI_GXX_RPM"),
        ("RUSTUP_INIT_URL", "CLI_RUSTUP_INIT_URL"),
        ("RUSTUP_INIT_SHA256", "CLI_RUSTUP_INIT_SHA256"),
    ):
        df_val = extract_arg(cli_dockerfile, df_key, "Dockerfile.cli-manylinux-x86_64")
        sh_val = extract_sh_var(cli_provision, sh_key, "provision-cli-manylinux-x86_64.sh")
        if df_val != sh_val:
            fail(
                f"CLI manylinux pin mismatch for {df_key}/{sh_key}: "
                f"Dockerfile={df_val!r} != provisioner={sh_val!r}"
            )
    cli_image = extract_sh_var(
        cli_provision, "CLI_MANYLINUX_IMAGE", "provision-cli-manylinux-x86_64.sh"
    )
    if cli_image != "fathomdb-cli-manylinux:2_28-x86_64" or cli_image not in cli_release_block:
        fail(f"build-cli-release must use provisioned image {cli_image!r}")
    expected_x64_toolchain = f"RUSTUP_TOOLCHAIN={pinned_rust}-x86_64-unknown-linux-gnu"
    if expected_x64_toolchain not in cli_release_block:
        fail(f"build-cli-release missing {expected_x64_toolchain!r}")
    if f'rustc {pinned_rust}' not in cli_release_block:
        fail(f"build-cli-release must verify rustc {pinned_rust!r}")

    inspector_block = jobs.get("build-inspector")
    if inspector_block is None:
        fail("release workflow lacks build-inspector")
    require_runner("build-inspector", inspector_block, "ubuntu-24.04")
    inspector_needs = set(needs("build-inspector", inspector_block))
    if not {"verify-release", "verify-cuda-trusted-route"} <= inspector_needs:
        fail("build-inspector must depend on verify-release and verify-cuda-trusted-route")
    if UNSAFE_STATUS_BYPASS.search(inspector_block):
        fail("build-inspector must not use an unsafe status bypass")
    for fragment in (
        "permissions:\n      contents: read",
        "ref: ${{ env.RELEASE_CHECKOUT_REF }}",
        "persist-credentials: false",
        "cargo fetch --locked",
        "bash src/inspector/tools/package.sh",
        "bash scripts/check-glibc-floor.sh --floor 2.39",
        "python3 src/inspector/tools/local-release.py seal",
        "python3 src/inspector/tools/local-release.py verify --source",
        "uses: ./.github/actions/upload-artifact-retry",
        "name: inspector-linux-x64-gnu",
    ):
        if fragment not in inspector_block:
            fail(f"build-inspector is missing required fragment {fragment!r}")
    if "build-inspector" not in needs("all-builds-passed", all_builds):
        fail("all-builds-passed must depend on build-inspector")
    if "needs.build-inspector.result == 'success'" not in all_builds:
        fail("all-builds-passed must gate on build-inspector success")
    github_release_block = jobs.get("github-release")
    if github_release_block is None or "name: inspector-linux-x64-gnu" not in github_release_block:
        fail("github-release must download inspector-linux-x64-gnu artifact")

    publish_jobs: list[str] = []
    smoke_jobs: list[str] = []
    for entry in ready:
        triple = entry["triple"]
        package_dir = repo / entry["package_dir"]
        package = read_json(package_dir / "package.json")
        os_values, cpu_values, libc_values = expected_package_fields(triple)
        expected_package = {
            "name": entry["npm_package"],
            "version": release,
            "os": os_values,
            "cpu": cpu_values,
            "main": f"fathomdb.{triple}.node",
            "files": [f"fathomdb.{triple}.node"],
        }
        for field, expected in expected_package.items():
            if package.get(field) != expected:
                fail(f"{entry['package_dir']}/package.json {field!r} is {package.get(field)!r}, expected {expected!r}")
        if libc_values is None:
            if "libc" in package:
                fail(f"{entry['package_dir']}/package.json must not declare libc")
        elif package.get("libc") != libc_values:
            fail(f"{entry['package_dir']}/package.json libc is {package.get('libc')!r}, expected {libc_values!r}")

        publish_job = f"publish-npm-platform-{triple}"
        publish_block = jobs.get(publish_job)
        if publish_block is None:
            fail(f"release workflow lacks {publish_job}")
        require_runner(publish_job, publish_block, entry["runner"])
        if "all-builds-passed" not in needs(publish_job, publish_block):
            fail(f"{publish_job} must depend on all-builds-passed")
        if f"name: napi-{triple}" not in publish_block:
            fail(f"{publish_job} does not stage napi-{triple}")
        if f"working-directory: {entry['package_dir']}" not in publish_block:
            fail(f"{publish_job} does not publish {entry['package_dir']}")
        if f"name: Publish {entry['npm_package']}" not in publish_block:
            fail(f"{publish_job} does not name its published npm package")
        if "npm install --global npm@11.21.0" not in publish_block:
            fail(f"{publish_job} must pin npm@11.21.0 before publishing")
        if "npm --version | tr -d '\\r' | grep -Fx '11.21.0'" not in publish_block:
            fail(f"{publish_job} must verify npm 11.21.0 is active before publishing")
        if triple == "win32-x64-msvc" and 'npm prefix -g | tr -d \'\\r\' >> "$GITHUB_PATH"' not in publish_block:
            fail(f"{publish_job} must prepend npm global prefix to GITHUB_PATH on Windows")
        publish_jobs.append(publish_job)

        smoke_job = entry["smoke_job"]
        smoke_block = jobs.get(smoke_job)
        if smoke_block is None:
            fail(f"release workflow lacks {smoke_job}")
        require_runner(smoke_job, smoke_block, entry["runner"])
        if "wait-for-package-registry-visibility" not in needs(smoke_job, smoke_block):
            fail(f"{smoke_job} must depend on registry visibility")
        require_smoke_commands(smoke_job, smoke_block, entry["runner"])
        require_failing_smoke_stops(smoke_job, smoke_block)
        smoke_jobs.append(smoke_job)

    publish_main = jobs.get("publish-npm")
    if publish_main is None:
        fail("release workflow lacks publish-npm")
    if "npm install --global npm@11.21.0" not in publish_main:
        fail("publish-npm must pin npm@11.21.0 before publishing")
    if "npm --version | tr -d '\\r' | grep -Fx '11.21.0'" not in publish_main:
        fail("publish-npm must verify npm 11.21.0 is active before publishing")
    if not set(publish_jobs) <= set(needs("publish-npm", publish_main)):
        fail("publish-npm must depend on every release-ready platform publish job")

    if len(smoke_jobs) != len(set(smoke_jobs)):
        fail("release-ready platforms share a smoke job")
    promotion = jobs.get("promote-npm-latest")
    if promotion is None:
        fail("release workflow lacks promote-npm-latest")
    promotion_needs = set(needs("promote-npm-latest", promotion))
    if not set(smoke_jobs) <= promotion_needs:
        fail("promote-npm-latest must depend on every release-ready platform smoke")
    if "co-tagging-assert" not in promotion_needs:
        fail("promote-npm-latest must depend on co-tagging-assert")
    if (
        len(PROMOTION_COMMAND.findall(promotion)) != 1
        or re.search(r"dist-tag\s+(?:add|a|set|s|rm|r|del|d|remove)\b", promotion)
        or "NPM_TOKEN" in promotion
        or "NODE_AUTH_TOKEN" in promotion
        or 'npm install --global npm@11.21.0' not in promotion
        or 'ref: ${{ github.workflow_sha }}' not in promotion
        or 'persist-credentials: false' not in promotion
    ):
        fail("promote-npm-latest must use the pinned OIDC helper at the reviewed workflow SHA")

    github_release = jobs.get("github-release")
    if github_release is None:
        fail("release workflow lacks github-release")
    if "promote-npm-latest" not in needs("github-release", github_release):
        fail("github-release must depend on promote-npm-latest")
    print(f"ok    release-contract-truth: {release} has {len(ready)} release-ready native triples")


if __name__ == "__main__":
    main()
