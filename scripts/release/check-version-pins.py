#!/usr/bin/env python3
"""Verify release version pins across shipped READMEs and non-historical docs.

Checks every tracked package/crate README (root, Rust crates, Python packages,
TypeScript/npm packages, and Inspector) plus tracked `docs/**/*.md` (excluding
`docs/release-notes/**` and `docs/benchmarks/**`) for stale install pins,
release-branch links, release headers, and published-release banners.

Exit codes:
  0 — all checked pins match the target version (and expected published version)
  1 — one or more mismatched version pins found
  2 — CLI or repository resolution error
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
from typing import Any

SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")
STATE_FILE_RE = re.compile(r"dev/plans/release-state-(\d+)\.(\d+)\.(\d+)\.json$")
WORKSPACE_VERSION_RE = re.compile(
    r'^version\s*=\s*"(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"',
    re.MULTILINE,
)

EXCLUDED_DOC_PREFIXES = (
    "docs/release-notes/",
    "docs/inspector/releases/",
    "docs/benchmarks/",
)

# Axis-W crate names only (excludes independent Axis-E `fathomdb-embedder-api`
# and independent `fathomdb-inspector`).
AXIS_W_CRATES = (
    r"fathomdb(?:-(?:sdk|engine|schema|query|embedder|vector-simd|cli|mcp|py|napi))?"
)

# High-signal target-version pin patterns; intentionally ignore historical
# ADR-0.8.xx and prose schema-history references like "schema 40 in 0.8.34".
TARGET_PIN_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "pip_install_pin",
        re.compile(
            r"""['"]?fathomdb(?:-(?:cli|mcp)|\[(?:cli|mcp)\])?==(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"""
        ),
    ),
    (
        "cargo_add_pin",
        re.compile(
            rf"""\bcargo\s+add\b[^\n`]*?\b{AXIS_W_CRATES}@=?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"""
        ),
    ),
    (
        "cargo_install_pin",
        re.compile(
            r"""\bcargo\s+install\b[^\n`]*?\bfathomdb-(?:cli|mcp)\b[^\n`]*?--version\s+['"]?=?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"""
        ),
    ),
    (
        "npm_install_pin",
        re.compile(
            r"""\bnpm\s+install\b[^\n`]*?(?:@fathomdb/[a-z0-9-]+|fathomdb)@(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"""
        ),
    ),
    (
        "cargo_toml_pin",
        re.compile(
            rf"""\b{AXIS_W_CRATES}\s*=\s*"=?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)" """.strip()
        ),
    ),
    (
        "release_branch_link",
        re.compile(
            r"""(?:github\.com/fathomadb/fathomdb/(?:blob|tree)/release|raw\.githubusercontent\.com/fathomadb/fathomdb/release)/(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)/(?!dev/plans/\1/)"""
        ),
    ),
    (
        "git_clone_release_branch",
        re.compile(
            r"""\bgit\s+clone\b[^\n`]*?--branch\s+release/(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)"""
        ),
    ),
    (
        "tegra_tarball_pin",
        re.compile(
            r"""\bfathomdb-linux-arm64-gnu-tegra-(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\.tgz\b"""
        ),
    ),
    (
        "release_heading",
        re.compile(
            r"""^##\s+(?:Release|Packages\s+for)\s+(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\b"""
        ),
    ),
    (
        "fathomdb_backtick_pin",
        re.compile(r"""\bFathomDB\s+`(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)`"""),
    ),
    (
        "fathomdb_bold_pin",
        re.compile(r"""\bFathomDB\s+\*\*(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\*\*"""),
    ),
    (
        "under_version_pin",
        re.compile(
            r"""\bunder\s+`?(\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)`?(?!`|[0-9A-Za-z\-]|\.[0-9A-Za-z]|\s*[–\-/])"""
        ),
    ),
    (
        "qualification_version_pin",
        re.compile(
            r"""\bfrom\s+`?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)`?\s+qualification\b"""
        ),
    ),
)

# Published-release banners stay on the prior published release pre-tag and
# flip to the new release only after live publication completes.
PUBLISHED_PIN_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "newest_published_release",
        re.compile(
            r"""(?i)\bnewest\s+published\s+release\s*:\s*`?v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)`?\b"""
        ),
    ),
    (
        "current_release_banner",
        re.compile(
            r"""\bRelease\s+\*\*(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\*\*\s+is\s+the\s+current\s+published\s+release\b"""
        ),
    ),
)


def read_workspace_version(repo_root: Path) -> str:
    """Read `[workspace.package] version` from Cargo.toml."""
    cargo_toml = repo_root / "Cargo.toml"
    if not cargo_toml.is_file():
        raise RuntimeError(f"Cargo.toml not found under {repo_root}")
    text = cargo_toml.read_text(encoding="utf-8")
    in_block = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_block = stripped == "[workspace.package]"
            continue
        if in_block:
            match = WORKSPACE_VERSION_RE.match(stripped)
            if match:
                return match.group(1)
    raise RuntimeError(f"could not resolve [workspace.package] version in {cargo_toml}")


def detect_newest_published_version(repo_root: Path) -> str | None:
    """Return newest `published != null` version from tracked release-state JSONs."""
    proc = subprocess.run(
        [
            "git",
            "-C",
            str(repo_root),
            "--no-optional-locks",
            "ls-files",
            "-z",
            "--",
            "dev/plans/release-state-*.json",
        ],
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        return None
    candidates: list[tuple[tuple[int, int, int], str]] = []
    for raw in proc.stdout.split(b"\0"):
        if not raw:
            continue
        rel = raw.decode("utf-8")
        match = STATE_FILE_RE.fullmatch(rel)
        if not match:
            continue
        full = repo_root / rel
        if not full.is_file():
            continue
        try:
            data = json.loads(full.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if isinstance(data, dict) and isinstance(data.get("published"), dict):
            ver = str(data.get("release") or ".".join(match.groups()))
            if SEMVER_RE.fullmatch(ver):
                candidates.append((tuple(int(x) for x in match.groups()), ver))
    if not candidates:
        return None
    return max(candidates, key=lambda item: item[0])[1]


def collect_target_files(repo_root: Path) -> list[Path]:
    """Return tracked shipped READMEs and non-historical `docs/**/*.md` files."""
    proc = subprocess.run(
        [
            "git",
            "-C",
            str(repo_root),
            "--no-optional-locks",
            "ls-files",
            "-z",
            "--",
            "*.md",
        ],
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        detail = proc.stderr.decode("utf-8", "replace").strip()
        raise RuntimeError(f"git ls-files failed in {repo_root}: {detail}")

    tracked = [p.decode("utf-8") for p in proc.stdout.split(b"\0") if p]
    selected: list[Path] = []
    for rel in sorted(tracked):
        if rel == "README.md":
            selected.append(Path(rel))
            continue
        if rel.startswith("docs/"):
            if any(rel.startswith(prefix) for prefix in EXCLUDED_DOC_PREFIXES):
                continue
            selected.append(Path(rel))
            continue
        if rel.endswith("/README.md") and (
            rel.startswith("src/rust/crates/")
            or rel
            in (
                "src/python/README.md",
                "src/python-cli/README.md",
                "src/python-mcp/README.md",
            )
            or rel
            in (
                "src/ts/README.md",
                "src/ts/npm/README.md",
                "src/inspector/README.md",
                "src/inspector/package/README.md",
                "src/inspector/tools/README.md",
            )
            or rel.startswith("src/ts/npm/")
            or rel.startswith("src/ts/npm-tegra/")
        ):
            selected.append(Path(rel))
    return selected


def scan_file(
    repo_root: Path,
    rel_path: Path,
    target_version: str,
    expected_published: str,
) -> list[dict[str, Any]]:
    """Scan one Markdown file and return mismatched version pin records."""
    full_path = repo_root / rel_path
    if not full_path.is_file():
        return []
    findings: list[dict[str, Any]] = []
    for lineno, line in enumerate(
        full_path.read_text(encoding="utf-8", errors="replace").splitlines(),
        start=1,
    ):
        for kind, pattern in TARGET_PIN_PATTERNS:
            for match in pattern.finditer(line):
                found = match.group(1)
                if found != target_version:
                    findings.append(
                        {
                            "file": rel_path.as_posix(),
                            "line": lineno,
                            "kind": kind,
                            "found": found,
                            "expected": target_version,
                            "snippet": line.strip()[:160],
                        }
                    )
        for kind, pattern in PUBLISHED_PIN_PATTERNS:
            for match in pattern.finditer(line):
                found = match.group(1)
                if found != expected_published:
                    findings.append(
                        {
                            "file": rel_path.as_posix(),
                            "line": lineno,
                            "kind": kind,
                            "found": found,
                            "expected": expected_published,
                            "snippet": line.strip()[:160],
                        }
                    )
    return findings


def main(argv: list[str] | None = None) -> int:
    """CLI entrypoint for release version pin verification."""
    parser = argparse.ArgumentParser(
        description="Verify release version pins across shipped READMEs and docs."
    )
    parser.add_argument(
        "--repo-root",
        default=str(Path(__file__).resolve().parents[2]),
        help="Target git repository root (defaults to this repository).",
    )
    parser.add_argument(
        "--version",
        default=None,
        help="Expected target release version X.Y.Z[-pre] (defaults to Cargo.toml [workspace.package]).",
    )
    parser.add_argument(
        "--expected-published",
        default=None,
        help="Expected version in published-release banners (defaults to newest published release-state JSON, else --version).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit machine-readable JSON output.",
    )
    args = parser.parse_args(argv)

    repo_root = Path(args.repo_root).resolve()
    try:
        target_version = args.version or read_workspace_version(repo_root)
        expected_published = (
            args.expected_published
            or detect_newest_published_version(repo_root)
            or target_version
        )
        for label, value in (
            ("--version", target_version),
            ("--expected-published", expected_published),
        ):
            if not SEMVER_RE.fullmatch(value):
                raise RuntimeError(f"{label} must be X.Y.Z[-pre], got {value!r}")
        files = collect_target_files(repo_root)
    except RuntimeError as exc:
        print(f"ERROR check-version-pins: {exc}", file=sys.stderr)
        return 2

    findings: list[dict[str, Any]] = []
    for rel_path in files:
        findings.extend(
            scan_file(repo_root, rel_path, target_version, expected_published)
        )

    payload = {
        "status": "ok" if not findings else "fail",
        "repo_root": str(repo_root),
        "target_version": target_version,
        "expected_published": expected_published,
        "files_checked": len(files),
        "findings": findings,
    }
    if args.json:
        print(json.dumps(payload, indent=2))
    elif not findings:
        print(
            f"OK check-version-pins: {len(files)} file(s) clean for target={target_version} "
            f"(expected_published={expected_published})"
        )
    else:
        print(
            f"FAIL check-version-pins: {len(findings)} mismatched pin(s) across {len(files)} file(s) "
            f"(target={target_version}, expected_published={expected_published}):",
            file=sys.stderr,
        )
        for item in findings:
            print(
                f"  {item['file']}:{item['line']} [{item['kind']}] found={item['found']} "
                f"expected={item['expected']} :: {item['snippet']}",
                file=sys.stderr,
            )
    return 0 if not findings else 1


if __name__ == "__main__":
    raise SystemExit(main())
