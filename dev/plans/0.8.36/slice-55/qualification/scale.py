"""Measure bounded and unbounded candidate DPI and candidate physical-admission refusals."""

import argparse
from pathlib import Path
import sqlite3
import json
import subprocess
import time
import tempfile
import threading
import fathomdb as f


def seed(path, owners, fanout):
    e = f.Engine.open(str(path))
    if fanout:
        e.configure_projections(
            [
                f.ProjectionSpec(
                    f"prop{idx}", frozenset(["filterable", "searchable"]), fts=True
                )
                for idx in range(fanout)
            ]
        )
    for offset in range(0, owners, 400):
        rows = []
        for i in range(offset, min(offset + 400, owners)):
            properties = {f"prop{idx}": f"val{i % 10}" for idx in range(fanout)}
            rows.append(
                dict(
                    kind="plain",
                    body=json.dumps(properties),
                    logical_id=f"node{i}",
                    source_id="oversized",
                    properties=properties,
                )
            )
        e.write(rows)
    e.drain(timeout_s=120)
    e.close()


def kb(field):
    for line in Path("/proc/self/status").read_text().splitlines():
        if line.startswith(field + ":"):
            return int(line.split()[1])


def admission(path, owners):
    e = f.Engine.open(str(path))
    cpu = time.process_time()
    start = time.monotonic()
    before = kb("VmRSS")
    peaks = [before]
    ready = threading.Barrier(2)
    done = threading.Event()
    durations = []

    def monitor():
        c = sqlite3.connect(path, timeout=10)
        ready.wait()
        while not done.wait(0.0004):
            peaks.append(kb("VmRSS"))
            t = time.monotonic()
            c.execute("BEGIN IMMEDIATE")
            c.rollback()
            durations.append(time.monotonic() - t)
        c.close()

    observer = threading.Thread(target=monitor)
    observer.start()
    ready.wait()
    t = time.monotonic()
    try:
        e.erase_sources(["oversized", "absent"])
        raise AssertionError("oversized request admitted")
    except f.errors.ErasureIncompleteError as ex:
        assert ex.stage == "physical_admission" and f"measured={owners}" in str(ex), (
            repr(ex)
        )
        err = str(ex)
    wall = time.monotonic() - t
    done.set()
    observer.join()
    e.close()
    c = sqlite3.connect(path)
    after = c.execute(
        "SELECT count(*),min(write_cursor),max(write_cursor) FROM canonical_nodes WHERE source_id='oversized'"
    ).fetchone()
    assert after == (owners, 1, owners), after
    debt = c.execute("SELECT count(*) FROM _fathomdb_erasure_requests").fetchone()[0]
    assert debt == 0
    reference_cpu = time.process_time()
    seen = c.execute(
        "SELECT count(*) FROM (SELECT write_cursor FROM canonical_nodes WHERE source_id IN (?,?) LIMIT ?)",
        ("oversized", "absent", 16385),
    ).fetchone()[0]
    reference_cpu = time.process_time() - reference_cpu
    assert seen == 16385
    print(
        json.dumps(
            dict(
                case="admission",
                owners=owners,
                engine_error=err,
                wall=wall,
                cpu=time.process_time() - cpu,
                process_elapsed=time.monotonic() - start,
                observed_rss_peak_delta_kib=max(peaks) - before,
                process_hwm_kib=kb("VmHWM"),
                competing_writer_wait_max_ms=1000 * max(durations, default=0),
                observer_count=len(durations),
                independent_matched_rows=after[0],
                bounded_sql_rows=seen,
                bounded_sql_cpu=reference_cpu,
                queued=debt,
            )
        ),
        flush=True,
    )


def scan(cli, path, route):
    cursor = None
    jobs = 0
    counts = 0
    cpu = 0.0
    hwm = 0
    timings = []
    start = time.monotonic()
    while True:
        with tempfile.NamedTemporaryFile() as stat:
            cmd = [
                "/usr/bin/time",
                "-f",
                "%U %S %M",
                "-o",
                stat.name,
                cli,
                "doctor",
                "data-plane-integrity",
                "--check",
                "active_searchable_orphans",
                "--json",
            ]
            if route == "unbounded":
                cmd += ["--unbounded"]
            else:
                cmd += ["--max-work", "10000"]
            if cursor:
                cmd += ["--resume", cursor]
            t = time.monotonic()
            res = subprocess.run(
                cmd + [str(path)], capture_output=True, timeout=180, check=True
            )
            timings.append(time.monotonic() - t)
            fields = Path(stat.name).read_text().split()
            cpu += float(fields[0]) + float(fields[1])
            hwm = max(hwm, int(fields[2]))
        result = json.loads(res.stdout)["report"]
        assert not result["findings"] and result["checkedCount"] > 0, result
        counts += result["checkedCount"]
        jobs += 1
        if result["complete"]:
            break
        assert result["nextCursor"] and result["nextCursor"] != cursor
        cursor = result["nextCursor"]
    return dict(
        route=route,
        steps=jobs,
        logical_work=counts,
        cpu=cpu,
        hwm_kib=hwm,
        elapsed=time.monotonic() - start,
        page_ms=[round(v * 1000, 2) for v in timings],
    )


if __name__ == "__main__":
    a = argparse.ArgumentParser()
    a.add_argument("case", choices=["baseline-admission", "dpi"])
    a.add_argument("out", type=Path)
    a.add_argument("owners", type=int)
    a.add_argument("fanout", type=int)
    a.add_argument("--cli")
    args = a.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    db = args.out / "store.sqlite"
    if not db.exists():
        seed(db, args.owners, args.fanout)
    if args.case == "baseline-admission":
        admission(db, args.owners)
    else:
        result = []
        for rep in range(3):
            for route in (
                ["bounded", "unbounded"] if rep % 2 == 0 else ["unbounded", "bounded"]
            ):
                hit = scan(args.cli, db, route)
                hit.update(
                    rep=rep,
                    owners=args.owners,
                    fanout=args.fanout,
                    db_bytes=db.stat().st_size,
                )
                result.append(hit)
                print(json.dumps(hit), flush=True)
        assert len({v["logical_work"] for v in result}) == 1, result
