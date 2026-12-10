"""Hold a real WAL reader across erasure and prove exact-retry recovery on a fixture copy."""

import argparse
import json
import multiprocessing as mp
from pathlib import Path
from shutil import copyfile
import sqlite3
import time
import fathomdb as f


def hold(path, ready, release):
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    db.execute("BEGIN")
    count = db.execute("SELECT COUNT(*) FROM canonical_nodes").fetchone()[0]
    assert count >= 10000
    ready.set()
    assert release.wait(90)
    db.rollback()
    db.close()


def inspect(path, sender):
    with sqlite3.connect(f"file:{path}?mode=ro", uri=True) as db:
        left = db.execute(
            "SELECT count(*) FROM canonical_nodes WHERE scope='red' AND source_id IN ('red:base2','red:base3')"
        ).fetchone()[0]
        roots = db.execute(
            "SELECT count(*) FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'"
        ).fetchone()[0]
        sentinel = db.execute(
            "SELECT count(*) FROM canonical_nodes WHERE scope='red' AND source_id='red:base0'"
        ).fetchone()[0]
        sender.send([left, roots, sentinel])
        sender.close()


def main(path, fixture):
    copyfile(fixture, path)
    engine = f.Engine.open(
        str(path), scope_policy=f.ScopePolicy.single("red"), use_default_embedder=True
    )
    ctx = mp.get_context("spawn")

    def snapshot():
        read, write = ctx.Pipe(duplex=False)
        child = ctx.Process(target=inspect, args=(path, write))
        child.start()
        write.close()
        assert read.poll(20)
        got = read.recv()
        child.join(20)
        assert child.exitcode == 0
        return got

    baseline = snapshot()
    assert baseline == [2, 0, 1], baseline
    ready, release = ctx.Event(), ctx.Event()
    reader = ctx.Process(target=hold, args=(path, ready, release))
    reader.start()
    assert ready.wait(10)
    started = time.monotonic()
    try:
        try:
            engine.erase_sources(["red:base2", "red:base3"])
            raise AssertionError("expected occupied WAL checkpoint to refuse")
        except f.errors.ErasureIncompleteError as exc:
            assert exc.stage == "wal_checkpoint", exc
            reason = str(exc)
            at_refusal = snapshot()
            assert at_refusal == [0, 1, 1], at_refusal
    finally:
        release.set()
        reader.join(20)
        assert reader.exitcode == 0
    rep = engine.erase_sources(["red:base3", "red:base2"])
    final = snapshot()
    assert rep.nodes_excised == 0 and final == [0, 0, 1], (rep, final)
    engine.close()
    print(
        json.dumps(
            dict(
                baseline=baseline,
                refusal=reason,
                refused_state=at_refusal,
                final=final,
                retry_count=rep.nodes_excised,
                retry_completed_pending=rep.completed_pending_erasure,
                elapsed=time.monotonic() - started,
            )
        )
    )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("fixture", type=Path)
    p.add_argument("target", type=Path)
    a = p.parse_args()
    main(a.target, a.fixture)
