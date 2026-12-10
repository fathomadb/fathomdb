"""Replay production erasure on fresh and migrated stores using the Rust crash rendezvous."""

import argparse
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

import fathomdb


def run(seed, child, phase):
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / "store.sqlite"
        with (
            sqlite3.connect(f"file:{seed}?mode=ro", uri=True) as src,
            sqlite3.connect(path) as dst,
        ):
            src.backup(dst)
        engine = fathomdb.Engine.open(str(path))
        for source in ("target", "survivor"):
            engine.write(
                [
                    dict(
                        kind="doc",
                        body="sentinel " + source,
                        source_id=source,
                        logical_id=source,
                    )
                ]
            )
        engine.drain(timeout_s=90)
        if phase == "control":
            assert engine.erase_source("target").nodes_excised == 1
        engine.close()
        if phase != "control":
            result = subprocess.run(
                [
                    child,
                    "--exact",
                    "slice82_recovery::erasure_crash_child",
                    "--ignored",
                ],
                env=dict(os.environ, SLICE82_DB=str(path), SLICE82_PHASE=phase),
                capture_output=True,
                text=True,
                timeout=90,
            )
            assert result.returncode == 73 and "running 1 test" in result.stdout, result
        with sqlite3.connect(path) as c:
            assert c.execute(
                "SELECT count(*) FROM canonical_nodes WHERE source_id='target'"
            ).fetchone() == (0,)
            assert c.execute(
                "SELECT count(*) FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'"
            ).fetchone() == (int(phase != "control"),)
        for _ in range(2):
            engine = fathomdb.Engine.open(str(path))
            assert engine.erase_source("target").nodes_excised == 0
            engine.close()
        with sqlite3.connect(path) as c:
            assert c.execute(
                "SELECT count(*) FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'"
            ).fetchone() == (0,)
            assert c.execute(
                "SELECT body FROM canonical_nodes WHERE logical_id='survivor'"
            ).fetchone() == ("sentinel survivor",)
            assert c.execute(
                "SELECT count(*) FROM canonical_nodes WHERE logical_id GLOB '*:base*'"
            ).fetchone() == (10000,)
            assert c.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        print(
            json.dumps(
                dict(
                    seed=str(seed),
                    stage=phase,
                    exit_code=0 if phase == "control" else 73,
                    replays=2,
                )
            ),
            flush=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("child")
    parser.add_argument("seeds", type=Path, nargs="+")
    args = parser.parse_args()
    for seed in args.seeds:
        for phase in ("control", "after_delete_commit", "after_sanitation_unit"):
            run(seed, args.child, phase)
