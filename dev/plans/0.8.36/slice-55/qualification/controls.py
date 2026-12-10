"""Check scope, scanner and packed-slot oracles against one independent fault per fixture."""

import argparse
import json
from pathlib import Path
from shutil import copyfile
import sqlite3
import subprocess

import fathomdb as f
from fathomdb import read


def doctor(cli, path, check):
    process = subprocess.run(
        [
            cli,
            "doctor",
            "data-plane-integrity",
            "--json",
            "--unbounded",
            "--check",
            check,
            str(path),
        ],
        capture_output=True,
        text=True,
    )
    report = json.loads(process.stdout)["report"]
    return process.returncode, report["findings"]


def expect_red(name, check):
    try:
        check()
    except AssertionError as exc:
        return {"case": name, "detected": True, "assertion": str(exc)}
    raise RuntimeError(f"{name} did not detect the injected fault")


def equal(left, right, label):
    assert left == right, f"{label}: actual={left} expected={right}"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("fixture", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("cli")
    a = p.parse_args()
    a.out.mkdir(exist_ok=True, parents=True)
    receipts = []
    for check in ("active_searchable_orphans", "projection_generation"):
        equal(doctor(a.cli, a.fixture, check), (0, []), "healthy CLI baseline")
    eng = f.Engine.open(str(a.fixture), scope_policy=f.ScopePolicy.single("red"))
    observed = read.list(eng, "chunk", limit=3)
    scopes = set(r.logical_id.split(":")[0] for r in observed)
    assert len(observed) == 3 and scopes == {"red"}
    receipts.append(
        expect_red(
            "wrong-scope expectation", lambda: equal(scopes, {"blue"}, "reader scope")
        )
    )
    context = eng.freeze_read_context(f.ReadContextV1())
    cursor = None
    page_ids = []
    for step in range(3):
        result = read.canonical_page(
            eng, "chunk", context, f.PageRequestV1(limit=5, cursor=cursor)
        )
        assert result.next_cursor
        page_ids.extend(row.logical_id for row in result.items)
        cursor = result.next_cursor
    eng.close()
    with sqlite3.connect(a.fixture) as observer:
        expected = [
            r[0]
            for r in observer.execute(
                "SELECT logical_id FROM canonical_nodes WHERE kind='chunk' AND scope='red' AND state='active' AND superseded_at IS NULL ORDER BY write_cursor LIMIT 15"
            )
        ]
    equal(page_ids, expected, "three-page positive control")
    receipts.append(
        expect_red(
            "discard final row on first page",
            lambda: equal(page_ids[:4] + page_ids[5:], expected, "ordered page resume"),
        )
    )
    missing = a.out / "missing.sqlite"
    copyfile(a.fixture, missing)
    with sqlite3.connect(missing) as c:
        cursor = c.execute(
            "SELECT write_cursor FROM canonical_nodes WHERE logical_id='red:base0'"
        ).fetchone()[0]
        equal(
            c.execute(
                "DELETE FROM search_index WHERE write_cursor=?", (cursor,)
            ).rowcount,
            1,
            "single missing row",
        )
    outcome, findings = doctor(a.cli, missing, "active_searchable_orphans")
    assert outcome == 65 and any(
        int(i.get("writeCursor", -1)) == cursor for i in findings
    ), (outcome, findings)
    receipts.append(
        expect_red(
            "missing FTS row", lambda: equal(findings, [], "expected clean fixture")
        )
    )
    receipts[-1].update(cli_exit=outcome, findings=findings)
    broken = a.out / "dead.sqlite"
    copyfile(a.fixture, broken)
    with sqlite3.connect(broken) as c:
        cid, slot = c.execute(
            "SELECT chunk_id,slot FROM _fathomdb_vector_row_loc WHERE rowid=?",
            (cursor,),
        ).fetchone()
        mask = bytearray(
            c.execute(
                "SELECT active_mask FROM _fathomdb_vector_chunks WHERE chunk_id=?",
                (cid,),
            ).fetchone()[0]
        )
        assert mask[slot // 8] & (1 << (slot % 8))
        mask[slot // 8] &= ~(1 << (slot % 8))
        c.execute(
            "UPDATE _fathomdb_vector_chunks SET active_mask=?,live_count=live_count-1 WHERE chunk_id=?",
            (mask, cid),
        )
    outcome, findings = doctor(a.cli, broken, "projection_generation")
    assert outcome == 65 and findings, (outcome, findings)
    receipts.append(
        expect_red(
            "cleared live control slot",
            lambda: equal(findings, [], "expected healthy packed slot"),
        )
    )
    receipts[-1].update(cli_exit=outcome, findings=findings, target_cursor=cursor)
    print(json.dumps(receipts, indent=2))


if __name__ == "__main__":
    main()
