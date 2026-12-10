"""Summarize actor overlap, minute coverage and independent final checks."""

import argparse
from collections import defaultdict, Counter
import hashlib
import json
from pathlib import Path
import subprocess
import sqlite3


def sha(path):
    with path.open("rb") as src:
        return hashlib.file_digest(src, "sha256").hexdigest()


def summary(lane):
    result = json.loads((lane / "result.json").read_text())
    active, overlap = set(), Counter()
    minute_counts = defaultdict(Counter)
    refusals = defaultdict(Counter)
    per_min_max = defaultdict(int)
    last = 0.0
    max_overlap = 0
    writer, maintenance, retired = set(), set(), set()
    branch_counts = Counter()
    witnessed_shared = set()
    postcommit_retries = Counter()
    with (lane / "ops.jsonl").open() as rows:
        for line in rows:
            row = json.loads(line)
            actor = row["actor"]
            seq = row["seq"]
            event = row["event"]
            stamp = row["t"]
            max_overlap = max(max_overlap, len(active))
            minute = int(stamp // 60)
            per_min_max[minute] = max(per_min_max[minute], len(active))
            overlap[len(active)] += max(0, stamp - last)
            last = stamp
            if event == "vector-before":
                coordinates = row["coordinates"]
                controls = row["shared_survivors"]
                assert len(coordinates) == 2
                assert {v[1] for v in coordinates} == {v[0] for v in controls}
                assert all(len(v[-1]) == 64 for v in controls)
                witnessed_shared.add(seq)
            if event in ("postcommit-wal-refusal", "service-busy"):
                postcommit_retries[event] += 1
            if event == "invoke":
                assert actor not in active, (actor, seq)
                active.add(actor)
            elif event in (
                "return",
                "typed-precommit-refusal",
                "typed-read-refusal",
                "exception",
            ):
                assert actor in active
                active.remove(actor)
                if event == "return":
                    minute_counts[actor][minute] += 1
                else:
                    refusals[actor][row.get("reason", row.get("stage", event))] += 1
            elif event == "ack":
                writer.add(seq)
            elif event == "seed-ack":
                maintenance.add(seq)
            elif event == "erase-ack":
                retired.add(seq)
            elif event == "search-ack":
                branch_counts.update(row["branches"])
    assert not active
    assert writer == set(range(result["writes"]))
    assert maintenance == retired == set(range(result["counts"]["maintenance"]))
    assert all(minute_counts[a][m] > 0 for a in result["counts"] for m in range(10))
    assert all(per_min_max[m] >= 2 for m in range(10)), per_min_max
    assert max_overlap >= 2
    assert "vector" in branch_counts, branch_counts
    assert not result["failures"] and result["elapsed"] >= 600
    assert witnessed_shared == retired
    result["maintenance_refusals"] = postcommit_retries
    result["shared_vector_cases"] = len(witnessed_shared)
    assert result["vectors"] == 280 + 2 * len(maintenance)
    assert result["checkpoint"] == [0, 0, 0] and result["integrity"] == ["ok"]
    assert result["red"] == result["blue"] == 5000 and result["erased_remaining"] == 0
    assert all(v < 120 for v in result["longest_gap"].values())
    db = sqlite3.connect(f"file:{lane / 'store.sqlite'}?mode=ro", uri=True)
    try:
        actual = dict(
            db.execute("SELECT scope,count(*) FROM canonical_nodes GROUP BY scope")
        )
        expected = {"blue": 5000, "red": 5000 + 2 * len(writer) + 2 * len(maintenance)}
        if lane.name.endswith("-migrated"):
            expected[""] = 1
            assert db.execute(
                "SELECT body FROM canonical_nodes WHERE scope='' AND logical_id='migration-sentinel'"
            ).fetchone() == ("durable preupgrade sentinel",)
        assert actual == expected, (actual, expected)
        assert not db.execute(
            "SELECT 1 FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'"
        ).fetchone()
        result["independent_canonical_scopes"] = actual
    finally:
        db.close()
    result.update(
        overlap_seconds={n: round(v, 2) for n, v in sorted(overlap.items())},
        max_interval_overlap=max_overlap,
        per_minute_peak_overlap=per_min_max,
        typed_refusals=refusals,
        search_branch_counts=branch_counts,
        journal_sha256=sha(lane / "ops.jsonl"),
    )
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("lane", type=Path)
    p.add_argument("--cli", required=True)
    p.add_argument("--source", required=True)
    p.add_argument("--native-sha256", required=True)
    args = p.parse_args()
    receipt = summary(args.lane)
    receipt.update(
        source=args.source,
        native_sha256=args.native_sha256,
        cli_sha256=sha(Path(args.cli)),
    )
    if args.cli:
        command = [
            args.cli,
            "doctor",
            "check-integrity",
            "--full",
            "--json",
            str(args.lane / "store.sqlite"),
        ]
        res = subprocess.run(command, capture_output=True, text=True, timeout=180)
        (args.lane / "doctor.json").write_text(res.stdout)
        d = json.loads(res.stdout)
        assert d["verb"] == "check-integrity"
        clean = all(
            d[section]["status"] == "clean" and d[section]["findings"] == []
            for section in ("physical", "logical", "semantic")
        )
        receipt.update(
            offline_doctor_exit=res.returncode,
            offline_doctor_clean=clean,
            offline_doctor=d,
            offline_doctor_sha256=sha(args.lane / "doctor.json"),
        )
    (args.lane / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    assert clean and res.returncode == 0, (res.returncode, d)
