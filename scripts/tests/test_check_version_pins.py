#!/usr/bin/env python3
"""Tests for scripts/release/check-version-pins.py."""

from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/release/check-version-pins.py"


def _init_temp_repo(base: Path, *, workspace_version: str = "0.8.38") -> Path:
    repo = base / "repo"
    repo.mkdir()
    subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
    subprocess.run(
        ["git", "config", "user.email", "test@example.com"], cwd=repo, check=True
    )
    subprocess.run(["git", "config", "user.name", "Test"], cwd=repo, check=True)
    (repo / "Cargo.toml").write_text(
        f'[workspace.package]\nversion = "{workspace_version}"\n',
        encoding="utf-8",
    )
    return repo


def _git_add_all(repo: Path) -> None:
    subprocess.run(["git", "add", "."], cwd=repo, check=True)


class CheckVersionPinsTests(unittest.TestCase):
    def test_clean_repo_passes_and_emits_json(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = _init_temp_repo(Path(tmp), workspace_version="0.8.38")
            (repo / "src/rust/crates/fathomdb-sdk").mkdir(parents=True)
            (repo / "src/python").mkdir(parents=True)
            (repo / "src/ts/npm").mkdir(parents=True)
            (repo / "docs/install").mkdir(parents=True)
            (repo / "docs/release-notes").mkdir(parents=True)

            (repo / "README.md").write_text(
                "## Release 0.8.38\n"
                "Release **0.8.38** is the current published release "
                "(newest published release: `0.8.38`).\n"
                "Historical note: under ADR-0.8.36 H2 and 0.8.34 schema 40.\n"
                "Historical plan link: https://github.com/fathomadb/fathomdb/blob/release/0.8.30/dev/plans/0.8.30/status.md\n"
                "Independent Axis-E crate: cargo add fathomdb-embedder-api@=0.8.0\n"
                "```bash\n"
                "pip install \\\n"
                "  'fathomdb[cli]==0.8.38'\n"
                "npm install --save-exact fathomdb@0.8.38\n"
                "cargo add fathomdb-sdk@=0.8.38\n"
                "cargo install fathomdb-cli --version '=0.8.38' --locked\n"
                "```\n",
                encoding="utf-8",
            )
            (repo / "src/rust/crates/fathomdb-sdk/README.md").write_text(
                "See https://github.com/fathomadb/fathomdb/blob/release/0.8.38/docs/install/rust.md\n"
                'fathomdb-sdk = "=0.8.38"\n'
                'fathomdb-embedder-api = "=0.8.0"\n',
                encoding="utf-8",
            )
            (repo / "src/python/README.md").write_text(
                "pip install fathomdb==0.8.38\n",
                encoding="utf-8",
            )
            (repo / "src/ts/npm/README.md").write_text(
                "## Packages for 0.8.38\n"
                "npm install fathomdb@0.8.38\n"
                "fathomdb-linux-arm64-gnu-tegra-0.8.38.tgz\n",
                encoding="utf-8",
            )
            (repo / "docs/release-notes/0.8.35.md").write_text(
                "pip install fathomdb==0.8.35\n"
                "https://github.com/fathomadb/fathomdb/blob/release/0.8.35/docs/index.md\n",
                encoding="utf-8",
            )
            _git_add_all(repo)

            proc = subprocess.run(
                [sys.executable, str(SCRIPT), "--repo-root", str(repo), "--json"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, msg=proc.stderr + proc.stdout)
            payload = json.loads(proc.stdout)
            self.assertEqual(payload["status"], "ok")
            self.assertEqual(payload["target_version"], "0.8.38")
            self.assertEqual(payload["findings"], [])
            self.assertGreaterEqual(payload["files_checked"], 4)

    def test_catches_stale_crate_npm_pip_clone_and_raw_links(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = _init_temp_repo(Path(tmp), workspace_version="0.8.38")
            (repo / "src/rust/crates/fathomdb-cli").mkdir(parents=True)
            (repo / "src/ts/npm").mkdir(parents=True)
            (repo / "src/python-mcp").mkdir(parents=True)
            (repo / "docs/install").mkdir(parents=True)

            (repo / "src/rust/crates/fathomdb-cli/README.md").write_text(
                "cargo install fathomdb-cli --version '=0.8.37' --locked\n"
                "See https://github.com/fathomadb/fathomdb/blob/release/0.8.37/docs/reference/cli.md\n",
                encoding="utf-8",
            )
            (repo / "src/ts/npm/README.md").write_text(
                "## Packages for 0.8.37\nnpm install --save-exact fathomdb@0.8.37\n",
                encoding="utf-8",
            )
            (repo / "src/python-mcp/README.md").write_text(
                "pip install 'fathomdb[mcp]==0.8.37'\n",
                encoding="utf-8",
            )
            (repo / "docs/install/typescript.md").write_text(
                "https://raw.githubusercontent.com/fathomadb/fathomdb/release/0.8.37/docs/x.md\n"
                "git clone --branch release/0.8.37 https://github.com/fathomadb/fathomdb.git\n",
                encoding="utf-8",
            )
            _git_add_all(repo)

            proc = subprocess.run(
                [sys.executable, str(SCRIPT), "--repo-root", str(repo), "--json"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            payload = json.loads(proc.stdout)
            self.assertEqual(payload["status"], "fail")
            kinds = {item["kind"] for item in payload["findings"]}
            self.assertIn("cargo_install_pin", kinds)
            self.assertIn("release_branch_link", kinds)
            self.assertIn("release_heading", kinds)
            self.assertIn("npm_install_pin", kinds)
            self.assertIn("pip_install_pin", kinds)
            self.assertIn("git_clone_release_branch", kinds)
            self.assertEqual(len(payload["findings"]), 7)

    def test_pre_tag_expected_published_mode_and_auto_detection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = _init_temp_repo(Path(tmp), workspace_version="0.8.38-rc.1")
            (repo / "dev/plans").mkdir(parents=True)
            (repo / "dev/plans/release-state-0.8.37.json").write_text(
                json.dumps(
                    {
                        "release": "0.8.37",
                        "published": {"tag": "v0.8.37", "published_on": "2026-12-14"},
                    }
                ),
                encoding="utf-8",
            )
            (repo / "README.md").write_text(
                "pip install fathomdb==0.8.38-rc.1\n"
                "Release **0.8.37** is the current published release "
                "(newest published release: `0.8.37`).\n",
                encoding="utf-8",
            )
            _git_add_all(repo)

            # Auto-detects newest published 0.8.37 from release-state JSON while
            # verifying install pins match Cargo.toml target 0.8.38-rc.1.
            proc_auto = subprocess.run(
                [sys.executable, str(SCRIPT), "--repo-root", str(repo), "--json"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(
                proc_auto.returncode, 0, msg=proc_auto.stderr + proc_auto.stdout
            )
            payload = json.loads(proc_auto.stdout)
            self.assertEqual(payload["target_version"], "0.8.38-rc.1")
            self.assertEqual(payload["expected_published"], "0.8.37")

            # Explicit mismatch on --expected-published must fail.
            proc_fail = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--repo-root",
                    str(repo),
                    "--expected-published",
                    "0.8.38-rc.1",
                    "--json",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_fail.returncode, 1)

    def test_catches_inspector_readmes_and_active_prose_pins(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = _init_temp_repo(Path(tmp), workspace_version="0.8.40")
            (repo / "src/inspector/package").mkdir(parents=True)
            (repo / "src/inspector/tools").mkdir(parents=True)
            (repo / "docs/operations").mkdir(parents=True)

            (repo / "src/inspector/package/README.md").write_text(
                "Builds against FathomDB `0.8.39` Engine source.\n",
                encoding="utf-8",
            )
            (repo / "src/inspector/tools/README.md").write_text(
                "Inspector targets FathomDB `0.8.39`.\n",
                encoding="utf-8",
            )
            (repo / "docs/operations/index.md").write_text(
                "Operations docs cover FathomDB **0.8.39**.\n"
                "Before opening under `0.8.39`, run migrate.\n"
                "Sentence-final plain under 0.8.39.\n"
                "Sentence-final backtick under `0.8.39`.\n"
                "Sentence-final rc under 0.8.39-rc.1.\n"
                "Excluded from 0.8.39 qualification.\n"
                "Historical range: Schema 41 under `0.8.36`–`0.8.39`; Schema 40 under `0.8.34`/`0.8.35`.\n"
                "Historical range plain: under 0.8.36–0.8.39.\n",
                encoding="utf-8",
            )
            _git_add_all(repo)

            proc = subprocess.run(
                [sys.executable, str(SCRIPT), "--repo-root", str(repo), "--json"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1)
            payload = json.loads(proc.stdout)
            self.assertEqual(payload["status"], "fail")
            files = {item["file"] for item in payload["findings"]}
            kinds = {item["kind"] for item in payload["findings"]}
            self.assertIn("src/inspector/package/README.md", files)
            self.assertIn("src/inspector/tools/README.md", files)
            self.assertEqual(
                kinds,
                {
                    "fathomdb_backtick_pin",
                    "fathomdb_bold_pin",
                    "under_version_pin",
                    "qualification_version_pin",
                },
            )
            under_findings = [
                item["found"]
                for item in payload["findings"]
                if item["kind"] == "under_version_pin"
            ]
            self.assertEqual(
                under_findings,
                ["0.8.39", "0.8.39", "0.8.39", "0.8.39-rc.1"],
            )
            # Historical ranges (`0.8.36`–`0.8.39`, `0.8.34`/`0.8.35`, `0.8.36–0.8.39`)
            # must NOT trigger false positives.
            self.assertEqual(len(payload["findings"]), 8)

    def test_real_repo_passes_on_current_main(self) -> None:
        proc = subprocess.run(
            [sys.executable, str(SCRIPT), "--repo-root", str(ROOT), "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, msg=proc.stderr + proc.stdout)
        payload = json.loads(proc.stdout)
        self.assertEqual(payload["status"], "ok")
        self.assertGreaterEqual(payload["files_checked"], 15)


if __name__ == "__main__":
    unittest.main()
