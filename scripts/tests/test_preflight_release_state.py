#!/usr/bin/env python3
"""Focused RED/GREEN tests for Slice 72 release-state preflight facts."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
MODULE_PATH = ROOT / "scripts" / "preflight-release-state.py"
SPEC = importlib.util.spec_from_file_location("preflight_release_state", MODULE_PATH)
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


def git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "-C", str(root), *args],
        check=True,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    return result.stdout.strip()


class Fixture:
    def __init__(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        git(self.root, "init", "-q", "-b", "main")
        git(self.root, "config", "user.email", "slice72@example.invalid")
        git(self.root, "config", "user.name", "Slice 72")
        git(self.root, "config", "commit.gpgsign", "false")
        (self.root / "seed").write_text("seed\n", encoding="utf-8")
        git(self.root, "add", "seed")
        git(self.root, "commit", "-q", "-m", "seed")
        self.dependency_sha = git(self.root, "rev-parse", "HEAD")
        git(self.root, "checkout", "-q", "-b", "release/9.1.0")
        self.board = "dev/plans/runs/STATUS-9.1.0.md"
        self.plan = "dev/plans/plan-9.1.0.md"
        self.state = "dev/plans/release-state-9.1.0.json"
        for relative in [self.board, self.plan, self.state]:
            (self.root / relative).parent.mkdir(parents=True, exist_ok=True)
        (self.root / self.board).write_text("# live\n", encoding="utf-8")
        (self.root / self.plan).write_text("# plan\n", encoding="utf-8")
        self.data = {
            "release": "9.1.0",
            "board": self.board,
            "plan": self.plan,
            "active_ref": "refs/heads/release/9.1.0",
            "ladder": [
                {
                    "slice": 71,
                    "status": "COMPLETE_ON_RELEASE_BRANCH",
                    "sha": self.dependency_sha,
                }
            ],
        }
        self.write_state()
        git(self.root, "add", "dev")
        git(self.root, "commit", "-q", "-m", "state")

    def write_state(self) -> None:
        (self.root / self.state).write_text(
            json.dumps(self.data, sort_keys=True) + "\n", encoding="utf-8"
        )

    def validate(self, *, target_head: str | None = None) -> dict:
        return MODULE.validate_state(
            repo_root=self.root,
            release="9.1.0",
            board=self.board,
            state_file=self.state,
            plan=self.plan,
            expect_closed=71,
            target_head=target_head or git(self.root, "rev-parse", "HEAD"),
        )

    def close(self) -> None:
        self.temp.cleanup()


class PublishedReleasePreflightTests(unittest.TestCase):
    def test_no_active_release_reports_verified_terminal_scope_and_refuses_commission(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            repo = Path(temporary)
            git(repo, "init", "-q", "-b", "main")
            state = "dev/plans/release-state-0.8.29.json"
            board = "dev/plans/runs/STATUS-0.8.29.md"
            (repo / board).parent.mkdir(parents=True)
            (repo / board).write_text("# Closed — historical record\n", encoding="utf-8")
            published_bytes = (ROOT / state).read_bytes()
            (repo / state).write_bytes(published_bytes)
            git(repo, "add", "dev")
            git(
                repo, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                "-c", "commit.gpgsign=false", "commit", "-qm", "published state",
            )
            selector = subprocess.run(
                ["python3", str(ROOT / "scripts/release-current.py")],
                cwd=repo, capture_output=True, text=True, check=True,
            )
            self.assertEqual(selector.stdout, "")

            def preflight() -> subprocess.CompletedProcess:
                return subprocess.run(
                    [
                        "bash",
                        str(ROOT / "scripts/preflight.sh"),
                        "--min-disk-gb",
                        "1",
                        "--min-root-disk-gb",
                        "1",
                        "--expect-closed",
                        "120",
                    ],
                    cwd=repo, capture_output=True, text=True, check=False,
                )

            completed = preflight()
            self.assertEqual(completed.returncode, 1, completed.stderr)
            self.assertIn("published ladder 0.8.29 verified; no live release to commission", completed.stderr)
            self.assertEqual(json.loads(completed.stdout.splitlines()[-1])["state_status"], "no-active")
            self.assertEqual((repo / state).read_bytes(), published_bytes)

            selected = json.loads(published_bytes)
            row = next(item for item in selected["ladder"] if item["slice"] == 120)
            row["status"] = "ACTIVE"
            (repo / state).write_text(json.dumps(selected), encoding="utf-8")
            incomplete = preflight()
            self.assertEqual(incomplete.returncode, 1, incomplete.stderr)
            self.assertIn("Slice 120", incomplete.stderr)
            self.assertNotIn("published ladder 0.8.29 verified", incomplete.stderr)
            self.assertEqual(json.loads(incomplete.stdout.splitlines()[-1])["state_status"], "invalid")


class PreflightReleaseStateTests(unittest.TestCase):
    def setUp(self) -> None:
        self.fixture = Fixture()

    def tearDown(self) -> None:
        self.fixture.close()

    def test_active_release_and_dependency_only_head_pass(self) -> None:
        facts = self.fixture.validate()
        self.assertEqual(facts["baseline_ref"], "refs/heads/release/9.1.0")
        self.assertEqual(facts["dependency_sha"], self.fixture.dependency_sha)

    def test_dev_branch_active_ref_passes(self) -> None:
        release_head = git(self.fixture.root, "rev-parse", "release/9.1.0")
        git(self.fixture.root, "update-ref", "refs/heads/dev/9.1.0", release_head)
        self.fixture.data["active_ref"] = "refs/heads/dev/9.1.0"
        self.fixture.write_state()
        facts = self.fixture.validate()
        self.assertEqual(facts["baseline_ref"], "refs/heads/dev/9.1.0")
        self.assertEqual(facts["dependency_sha"], self.fixture.dependency_sha)

    def test_wrong_active_ref_fails(self) -> None:
        for bad_ref in ("refs/heads/release/9.1.1", "refs/heads/dev/9.1.1", "refs/heads/main"):
            self.fixture.data["active_ref"] = bad_ref
            self.fixture.write_state()
            with self.assertRaisesRegex(MODULE.StateError, "active_ref"):
                self.fixture.validate()

    def test_plan_identity_fails_closed(self) -> None:
        self.fixture.data["plan"] = "dev/plans/wrong.md"
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "plan"):
            self.fixture.validate()

    def test_plan_path_spellings_normalize_but_escape_fails(self) -> None:
        for spelling in [
            str(self.fixture.root / self.fixture.plan),
            "dev/plans/../plans/plan-9.1.0.md",
        ]:
            facts = MODULE.validate_state(
                repo_root=self.fixture.root,
                release="9.1.0",
                board=str(self.fixture.root / self.fixture.board),
                state_file=str(self.fixture.root / self.fixture.state),
                plan=spelling,
                expect_closed=71,
                target_head=git(self.fixture.root, "rev-parse", "HEAD"),
            )
            self.assertEqual(facts["state_file"], self.fixture.state)
        with self.assertRaisesRegex(MODULE.StateError, "escapes the repository"):
            MODULE.validate_state(
                repo_root=self.fixture.root,
                release="9.1.0",
                board=self.fixture.board,
                state_file=self.fixture.state,
                plan="../outside.md",
                expect_closed=71,
                target_head=git(self.fixture.root, "rev-parse", "HEAD"),
            )

    def test_dependency_must_be_unique_and_closed(self) -> None:
        self.fixture.data["ladder"] = []
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "exactly one"):
            self.fixture.validate()
        self.fixture.data["ladder"] = [
            {
                "slice": 71,
                "status": "COMPLETE_ON_RELEASE_BRANCH",
                "sha": self.fixture.dependency_sha,
            }
        ]
        self.fixture.data["ladder"].append(dict(self.fixture.data["ladder"][0]))
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "exactly one"):
            self.fixture.validate()

    def test_malformed_state_fails_closed(self) -> None:
        (self.fixture.root / self.fixture.state).write_text("{not json\n", encoding="utf-8")
        with self.assertRaisesRegex(MODULE.StateError, "cannot parse release state"):
            self.fixture.validate()
        self.fixture.data["ladder"] = [self.fixture.data["ladder"][0]]
        self.fixture.data["ladder"][0]["status"] = "NOT_STARTED"
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "not closed"):
            self.fixture.validate()

    def test_dependency_sha_must_resolve_and_be_ancestor(self) -> None:
        self.fixture.data["ladder"][0]["sha"] = "deadbeef"
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "does not resolve"):
            self.fixture.validate()

        self.fixture.data["ladder"][0]["sha"] = self.fixture.dependency_sha
        self.fixture.write_state()
        git(self.fixture.root, "checkout", "-q", "--orphan", "unrelated")
        (self.fixture.root / "other").write_text("other\n", encoding="utf-8")
        git(self.fixture.root, "add", "other")
        git(self.fixture.root, "commit", "-q", "-m", "unrelated")
        target = git(self.fixture.root, "rev-parse", "HEAD")
        with self.assertRaisesRegex(MODULE.StateError, "target HEAD"):
            self.fixture.validate(target_head=target)

    def test_dependency_ancestry_is_checked_independently(self) -> None:
        git(self.fixture.root, "checkout", "-q", "--orphan", "dependency-side")
        (self.fixture.root / "side").write_text("side\n", encoding="utf-8")
        git(self.fixture.root, "add", "side")
        git(self.fixture.root, "commit", "-q", "-m", "side")
        side_sha = git(self.fixture.root, "rev-parse", "HEAD")
        self.fixture.data["ladder"][0]["sha"] = side_sha
        self.fixture.write_state()
        target = git(self.fixture.root, "rev-parse", "release/9.1.0")
        with self.assertRaisesRegex(MODULE.StateError, "dependency Slice 71 SHA"):
            self.fixture.validate(target_head=target)

    def test_pending_and_complete_completion_lifecycles(self) -> None:
        release_head = git(self.fixture.root, "rev-parse", "release/9.1.0")
        git(
            self.fixture.root,
            "update-ref",
            "refs/remotes/origin/release/9.1.0",
            release_head,
        )
        self.fixture.data["completion"] = {
            "ref": "origin/release/9.1.0",
            "main_integration": "PENDING",
        }
        self.fixture.write_state()
        self.assertEqual(
            self.fixture.validate()["baseline_ref"], "origin/release/9.1.0"
        )

        git(self.fixture.root, "update-ref", "refs/remotes/origin/main", release_head)
        self.fixture.data["completion"]["main_integration"] = "COMPLETE"
        self.fixture.write_state()
        self.assertEqual(self.fixture.validate()["baseline_ref"], "origin/main")

    def test_completion_lifecycle_fails_closed(self) -> None:
        self.fixture.data["completion"] = {
            "ref": "origin/release/9.1.0",
            "main_integration": "PENDING",
        }
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "does not resolve"):
            self.fixture.validate()

        self.fixture.data["completion"] = {
            "ref": "origin/release/WRONG",
            "main_integration": "PENDING",
        }
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "completion.ref"):
            self.fixture.validate()

        release_head = git(self.fixture.root, "rev-parse", "release/9.1.0")
        git(self.fixture.root, "update-ref", "refs/remotes/origin/release/9.1.0", release_head)
        git(self.fixture.root, "checkout", "-q", "--orphan", "main-side")
        (self.fixture.root / "main-side").write_text("main side\n", encoding="utf-8")
        git(self.fixture.root, "add", "main-side")
        git(self.fixture.root, "commit", "-q", "-m", "main side")
        git(self.fixture.root, "update-ref", "refs/remotes/origin/main", "HEAD")
        self.fixture.data["completion"] = {
            "ref": "origin/release/9.1.0",
            "main_integration": "COMPLETE",
        }
        self.fixture.write_state()
        with self.assertRaisesRegex(MODULE.StateError, "not reachable"):
            self.fixture.validate(target_head=release_head)


class RealPreflightRegressionTest(unittest.TestCase):
    def test_current_release_worktree_and_latest_closed_slice_are_accepted(self) -> None:
        current = subprocess.run(
            ["python3", str(ROOT / "scripts" / "release-current.py")],
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=True,
        ).stdout.strip()
        if not current:
            states = [
                json.loads(path.read_text(encoding="utf-8"))
                for path in (ROOT / "dev/plans").glob("release-state-*.json")
            ]
            published = [state for state in states if state.get("published")]
            self.assertTrue(published, "closed release set must include a published state")
            latest = max(
                published,
                key=lambda state: tuple(int(part) for part in state["release"].split(".")),
            )
            result = subprocess.run(
                ["python3", str(MODULE_PATH), "--repo-root", str(ROOT), "--check-published"],
                cwd=ROOT, capture_output=True, text=True, check=True,
            )
            self.assertEqual(result.stdout.strip(), latest["release"])
            return
        release, _board, state_path = current.split("\t")
        state = json.loads((ROOT / state_path).read_text(encoding="utf-8"))
        closed = [
            item["slice"]
            for item in state["ladder"]
            if item["status"] in {"COMPLETE_ON_RELEASE_BRANCH", "LANDED"}
        ]
        cmd = [
            "bash",
            str(ROOT / "scripts" / "preflight.sh"),
            "--worktree",
            str(ROOT),
        ]
        if closed:
            cmd.extend(["--expect-closed", str(max(closed))])
        cmd.extend([
            "--plan",
            state["plan"],
            "--min-disk-gb",
            "1",
            "--min-root-disk-gb",
            "1",
        ])

        result = subprocess.run(
            cmd,
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertIn(f'"release":"{release}"', result.stdout)

    def test_parse_slice_id_accepts_integer_and_fractional_and_rejects_invalid(self):
        self.assertEqual(MODULE.parse_slice_id("58"), 58)
        self.assertEqual(MODULE.parse_slice_id("58.5"), 58.5)
        self.assertEqual(MODULE.parse_slice_id("58.0"), 58)
        for bad in (True, False, "", "abc", "58.x", "-1", "NaN", "inf", "1e2", "58."):
            with self.assertRaises(MODULE.StateError):
                MODULE.parse_slice_id(bad)


if __name__ == "__main__":
    unittest.main()
