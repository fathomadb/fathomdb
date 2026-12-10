"""Exercise the physical target cap and grouped lookup widths on a temporary store."""

import json
import sqlite3
import tempfile
import time
from pathlib import Path

import fathomdb


def run(root, count, layout):
    path = root / f"{layout}-{count}.db"
    engine = fathomdb.Engine.open(str(path))
    sources = [f"bucket-{i}" for i in range(count)]
    sources[-1] += "\0tail"
    started = time.monotonic()
    if layout != "empty":
        for start in range(0, count, 256):
            engine.write(
                [
                    dict(
                        kind="doc",
                        logical_id=f"id-{i}",
                        body="target",
                        source_id=(sources[i] if layout == "buckets" else "group"),
                    )
                    for i in range(start, min(start + 256, count))
                ]
            )
    engine.write(
        [dict(kind="doc", logical_id="control", body="survivor", source_id="other")]
    )
    engine.drain(timeout_s=120)
    expected = 0 if layout == "empty" else count
    try:
        receipt = engine.erase_sources(
            sources if layout != "owners" else ["group", "absent"]
        )
        assert count <= 16384 and receipt.nodes_excised == expected, receipt
        remaining = 1
    except fathomdb.errors.ErasureIncompleteError as err:
        assert (
            count == 16385
            and err.stage == "physical_admission"
            and "measured=16385" in str(err)
        ), str(err)
        remaining = expected + 1
    engine.close()
    with sqlite3.connect(path) as conn:
        assert conn.execute("SELECT count(*) FROM canonical_nodes").fetchone() == (
            remaining,
        )
        assert conn.execute(
            "SELECT body FROM canonical_nodes WHERE logical_id='control'"
        ).fetchone() == ("survivor",)
    print(
        json.dumps(
            dict(
                layout=layout,
                count=count,
                remaining=remaining,
                seconds=round(time.monotonic() - started, 3),
            )
        ),
        flush=True,
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as name:
        for layout, sizes in [
            ("buckets", [1, 2, 499, 500, 501]),
            ("empty", [16383, 16384, 16385]),
            ("owners", [16383, 16384, 16385]),
        ]:
            for size in sizes:
                run(Path(name), size, layout)
