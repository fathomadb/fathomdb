#!/usr/bin/env python3
"""Tests for dev/plans/workflows/prework-fanout.py and workflow.json."""

from __future__ import annotations

import asyncio
import json
import os
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW_DIR = ROOT / "dev/plans/workflows"
SCRIPT_PATH = WORKFLOW_DIR / "prework-fanout.py"
MANIFEST_PATH = WORKFLOW_DIR / "workflow.json"


async def _exec_workflow(
    script_text: str,
    *,
    args: dict,
    workspaces: tuple[str, ...],
    cwd: Path,
) -> tuple[list[str], list[dict]]:
    """Execute a top-level-await Antigravity run_workflow script against a mock runtime."""
    logs: list[str] = []
    calls: list[dict] = []

    def log(*items) -> None:
        logs.append(" ".join(str(x) for x in items))

    def phase(name: str) -> None:
        logs.append(f"PHASE:{name}")

    class _MockAgent:
        def __init__(
            self,
            prompt=None,
            schema=None,
            role=None,
            type_name="self",
            workspace="inherit",
            model=None,
        ):
            self.prompt = prompt
            self.schema = schema
            self.role = role
            self.type_name = type_name
            self.workspace = workspace
            self.model = model

        def __await__(self):
            async def _run():
                calls.append(
                    {
                        "role": self.role,
                        "type_name": self.type_name,
                        "workspace": self.workspace,
                        "model": self.model,
                        "prompt": self.prompt or "",
                    }
                )
                # Intentionally return a non-matching slice_id + pipe/newline in proposal
                # to prove deterministic pairing and Markdown cell escaping.
                return {
                    "slice_id": "../evil:untrusted",
                    "summary": f"Completed {self.role}",
                    "proposals": [
                        {
                            "id": f"P-{len(calls)}",
                            "source_slice": self.role or "audit",
                            "proposal": f"Proposal | with pipe\nand newline from {self.role}",
                            "understood": "H",
                            "risk": "L",
                            "effort": "S",
                            "recommendation": "include",
                        }
                    ],
                }

            return _run().__await__()

    async def parallel(items, fn):
        return await asyncio.gather(*(fn(item) for item in items))

    async def pipeline(items, fn):
        out = []
        for item in items:
            out.append(await fn(item))
        return out

    indented = "\n".join(f"    {line}" for line in script_text.splitlines())
    wrapped = f"async def __workflow_entry__():\n{indented}\n"
    ns = {
        "__name__": "__workflow__",
        "args": args,
        "WORKSPACES": workspaces,
        "CONVERSATION_ID": "test-conv",
        "STEP_INDEX": 1,
        "log": log,
        "phase": phase,
        "agent": _MockAgent,
        "parallel": parallel,
        "pipeline": pipeline,
    }
    prev_cwd = Path.cwd()
    os.chdir(cwd)
    try:
        exec(compile(wrapped, str(SCRIPT_PATH), "exec"), ns)
        await ns["__workflow_entry__"]()
    finally:
        os.chdir(prev_cwd)
    return logs, calls


class PreworkFanoutWorkflowTests(unittest.TestCase):
    def test_manifest_and_script_exist_and_schema_valid(self) -> None:
        self.assertTrue(SCRIPT_PATH.is_file(), f"missing {SCRIPT_PATH}")
        self.assertTrue(MANIFEST_PATH.is_file(), f"missing {MANIFEST_PATH}")
        manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
        self.assertEqual(manifest.get("entry"), "prework-fanout.py")
        props = manifest["args_schema"]["properties"]
        self.assertIn("release", props)
        self.assertEqual(props["release"]["minLength"], 1)
        self.assertIn("profile", props)
        self.assertIn("plan_dir", props)
        self.assertEqual(set(props["profile"]["enum"]), {"Light", "Standard", "Full"})

    def test_light_profile_uses_cwd_not_workspaces0_and_escapes_table(self) -> None:
        script_text = SCRIPT_PATH.read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as tmp:
            primary_ws = Path(tmp) / "primary"
            worktree_cwd = Path(tmp) / "worktree"
            primary_ws.mkdir()
            worktree_cwd.mkdir()

            logs, calls = asyncio.run(
                _exec_workflow(
                    script_text,
                    args={"release": "0.8.38", "profile": "Light"},
                    workspaces=(str(primary_ws),),
                    cwd=worktree_cwd,
                )
            )
            self.assertEqual(len(calls), 3)
            self.assertTrue(all(c["type_name"] == "research" for c in calls))
            self.assertTrue(all(c["model"] == "flash" for c in calls))
            # Must write into Cwd (worktree), NEVER into primary_ws.
            self.assertFalse((primary_ws / "dev/plans/0.8.38").exists())
            triage = worktree_cwd / "dev/plans/0.8.38/prework/slice-9-triage.md"
            self.assertTrue(triage.is_file(), f"expected {triage}")
            # Must use deterministic spec slice_id filenames, ignoring evil LLM slice_id.
            self.assertTrue(
                (worktree_cwd / "dev/plans/0.8.38/prework/light-deps.md").is_file()
            )
            content = triage.read_text(encoding="utf-8")
            self.assertIn(r"Proposal \| with pipe and newline", content)
            self.assertTrue(any("PHASE:" in line for line in logs))

    def test_full_profile_passes_nonempty_slices_1_to_3_to_slice4(self) -> None:
        script_text = SCRIPT_PATH.read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as tmp:
            cwd = Path(tmp)
            _, calls = asyncio.run(
                _exec_workflow(
                    script_text,
                    args={"release": "0.8.38", "profile": "Full"},
                    workspaces=(tmp,),
                    cwd=cwd,
                )
            )
            self.assertEqual(len(calls), 7)
            self.assertEqual(calls[-1]["role"], "Slice 4: Architecture Alignment")
            slice4_prompt = calls[-1]["prompt"]
            self.assertIn("### slice-1:", slice4_prompt)
            self.assertIn("### slice-2:", slice4_prompt)
            self.assertIn("### slice-3:", slice4_prompt)
            self.assertIn("slice-0.md", slice4_prompt)
            self.assertTrue((cwd / "dev/plans/0.8.38/prework/slice-4.md").is_file())

    def test_invalid_release_rejected(self) -> None:
        script_text = SCRIPT_PATH.read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                asyncio.run(
                    _exec_workflow(
                        script_text,
                        args={"release": "../escape", "profile": "Light"},
                        workspaces=(tmp,),
                        cwd=Path(tmp),
                    )
                )


if __name__ == "__main__":
    unittest.main()
