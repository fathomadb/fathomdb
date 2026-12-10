"""Compare caller-visible physical admission with independent SQLite contention and state."""

import argparse
import hashlib
import json
import multiprocessing as mp
import os
from pathlib import Path
import sqlite3
import time
import fathomdb as f


def memory(pid):
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1])
    raise RuntimeError("missing process RSS")


def monitor(pid, path, ready, start, finished, out):
    connection = sqlite3.connect(path, timeout=0)
    base = memory(pid)
    peak = base
    ready.set()
    start.wait()
    samples = 0
    busy = 0
    busy_since = None
    blockage = 0.0
    while not finished.is_set():
        peak = max(peak, memory(pid))
        samples += 1
        now = time.monotonic()
        try:
            connection.execute("BEGIN IMMEDIATE")
            connection.rollback()
        except sqlite3.OperationalError as error:
            if error.sqlite_errorcode != sqlite3.SQLITE_BUSY:
                raise
            busy += 1
            if busy_since is None:
                busy_since = now
        else:
            if busy_since is not None:
                blockage = max(blockage, now - busy_since)
                busy_since = None
        time.sleep(0.0004)
    if busy_since is not None:
        blockage = max(blockage, time.monotonic() - busy_since)
    out.put(
        dict(
            samples=samples,
            external_writer_busy_samples=busy,
            external_writer_busy_ms=blockage * 1000,
            rss_delta_kib=peak - base,
        )
    )
    connection.close()


def state(path):
    c = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    q = "SELECT write_cursor,source_id,logical_id,body FROM canonical_nodes ORDER BY write_cursor"
    digest = hashlib.sha256()
    for row in c.execute(q):
        digest.update(json.dumps(row).encode())
    erasure_requests = c.execute(
        "SELECT count(*) FROM _fathomdb_erasure_requests"
    ).fetchone()[0]
    dependency_closures = c.execute(
        "SELECT count(*) FROM _fathomdb_dependency_closures"
    ).fetchone()[0]
    open_state_debt = c.execute(
        "SELECT count(*) FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'"
    ).fetchone()[0]
    debt = (erasure_requests, dependency_closures, open_state_debt)
    count = c.execute(
        "SELECT count(*) FROM canonical_nodes WHERE source_id='oversized'"
    ).fetchone()[0]
    c.close()
    return count, debt, digest.hexdigest()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("db", type=Path)
    p.add_argument("mode", choices=("single", "batch"))
    p.add_argument("expected", type=int)
    args = p.parse_args()
    before = state(args.db)
    assert before[0] > 16384 and before[1] == (0, 0, 0), before
    engine = f.Engine.open(str(args.db))
    ctx = mp.get_context("spawn")
    ready, start, done = [ctx.Event() for _ in range(3)]
    queue = ctx.Queue()
    proc = ctx.Process(
        target=monitor, args=(os.getpid(), str(args.db), ready, start, done, queue)
    )
    proc.start()
    assert ready.wait(15)
    start.set()
    wall = time.monotonic()
    cpu = time.process_time()
    try:
        if args.mode == "single":
            engine.erase_source("oversized")
        else:
            engine.erase_sources(["oversized", "absent"])
        raise AssertionError("oversized operation succeeded")
    except f.errors.ErasureIncompleteError as exc:
        error = str(exc)
        assert (
            exc.stage == "physical_admission"
            and f"measured={args.expected} cap=16384" in error
        ), error
    finally:
        duration = time.monotonic() - wall
        cpu = time.process_time() - cpu
        done.set()
        proc.join(10)
    assert proc.exitcode == 0
    result = queue.get(timeout=2)
    engine.close()
    assert before == state(args.db)
    result.update(
        owners=before[0],
        state_sha256=before[2],
        mode=args.mode,
        elapsed=duration,
        cpu=cpu,
        measured=args.expected,
    )
    print(json.dumps(result), flush=True)
