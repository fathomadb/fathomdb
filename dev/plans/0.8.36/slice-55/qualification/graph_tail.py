"""Exercise graph/vector/property reads while a writer erases 499/500/501 sources per batch."""

import argparse
from collections import Counter
from pathlib import Path
import json
import os
import sqlite3
import threading
import time
import traceback
import fathomdb as f
from summarize import run_offline_doctors


def scoped(path, scope):
    return f.Engine.open(
        str(path),
        use_default_embedder=True,
        scope_policy=f.ScopePolicy.single(scope),
        scheduler_runtime_threads=2,
        embedder_pool_size=1,
    )


def seed(path):
    for scope in ["blue", "red"]:
        e = scoped(path, scope)
        e.configure_projections(
            [
                f.ProjectionSpec(
                    "chunk",
                    frozenset({"searchable"}),
                    fts=True,
                    vector=True,
                    vector_kinds=["chunk"],
                ),
                f.ProjectionSpec("matched", frozenset({"filterable"})),
            ]
        )
        rows = []
        for i in range(8):
            ident = f"{scope}:node-{i}"
            rows.append(
                dict(
                    kind="chunk" if i < 2 else "graphnote",
                    body="graphseedneedle" if i == 0 else f"control leaf subject {i}",
                    source_id=ident,
                    logical_id=ident,
                    properties={"matched": i != 7},
                    provenance=dict(
                        schema_version=1,
                        role="canonical",
                        artifact_revision_id=ident + "-rev",
                        source_version_id=ident + "-version",
                    ),
                )
            )
        e.write(rows)
        e.write(
            [
                {
                    "edge": {
                        "kind": "link",
                        "from": f"{scope}:node-0",
                        "to": f"{scope}:node-{i}",
                        "logical_id": f"{scope}:link{i}",
                        "source_id": "links",
                        "confidence": 1.0,
                    }
                }
                for i in range(1, 8)
            ]
        )
        e.drain(timeout_s=60)
        e.close()


def read_graph(engine, mode):
    filt = f.SearchFilter(
        property_predicates=[f.PropertyPredicate("matched", "eq", True)]
    )
    res = engine.search(
        "graphseedneedle",
        filter=filt,
        explain=True,
        use_graph_arm=True,
        graph_seed=mode,
        graph_seed_k=2,
        limit=7,
    )
    ids = [r.id.value for r in res.results]
    assert ids and len(set(ids)) == len(ids)
    assert all(key in {f"red:node-{i}" for i in range(7)} for key in ids), ids
    t = res.explanation.trace
    assert t.graph_hits > 0 and t.vector_hits > 0 and t.use_graph_arm, (t, ids)
    graph_ids = [
        r.id.value
        for i, r in enumerate(res.results)
        if res.explanation.per_hit[i].graph_rank is not None
    ]
    assert graph_ids, (t, ids)
    return dict(
        ids=ids,
        graph_ids=graph_ids,
        graph_hits=t.graph_hits,
        vector_hits=t.vector_hits,
        text_hits=t.text_hits,
    )


def main(a):
    a.out.mkdir(parents=True, exist_ok=True)
    path = a.out / "store.sqlite"
    seed(path)
    engine = scoped(path, "red")
    baseline = {m: read_graph(engine, m) for m in ["fused_top_k", "both"]}
    print(baseline, flush=True)
    barrier = threading.Barrier(3)
    stop = threading.Event()
    allow_read = threading.Event()
    allow_read.set()
    error = []
    stats = Counter()
    longest = {}
    last = {}
    start = time.monotonic()
    journal = (a.out / "ops.jsonl").open("w", buffering=1)
    guard = threading.Lock()

    def log(actor, event, **values):
        now = time.monotonic() - start
        with guard:
            journal.write(
                json.dumps(dict(actor=actor, event=event, t=now, **values)) + "\n"
            )
            if event == "return":
                longest[actor] = max(longest.get(actor, 0), now - last.get(actor, 0))
                last[actor] = now

    def reader():
        for seq in range(1000000):
            if stop.is_set() or time.monotonic() - start >= a.seconds:
                break
            if not allow_read.wait(0.2):
                continue
            mode = ["fused_top_k", "both"][seq % 2]
            log("reader", "invoke", seq=seq, mode=mode)
            hit = read_graph(engine, mode)
            assert hit == baseline[mode], (baseline[mode], hit)
            stats[mode] += 1
            stats["graph_hits"] += hit["graph_hits"]
            stats["vector_hits"] += hit["vector_hits"]
            log(
                "reader",
                "return",
                seq=seq,
                mode=mode,
                graph=hit["graph_hits"],
                vector=hit["vector_hits"],
            )
            stop.wait(0.05)

    def writer():
        for n in range(100000):
            if stop.is_set() or time.monotonic() - start >= a.seconds:
                break
            target = [499, 500, 501][n % 3]
            ids = [
                f"cohort-{n}-x" + ("\0" if i == 0 else "") + str(i)
                for i in range(target)
            ]
            log("writer", "invoke", n=n, target=target)
            engine.write(
                [
                    dict(
                        kind="plain",
                        body="temporary row",
                        logical_id=f"pending-{n}-{i}",
                        source_id=sid,
                    )
                    for i, sid in enumerate(ids)
                ]
            )
            inputs = list(reversed(ids)) + [ids[-1]]
            owed = False
            try:
                deadline = time.monotonic() + 45
                while True:
                    try:
                        rep = engine.erase_sources(inputs)
                        assert rep.nodes_excised == (0 if owed else target), rep
                        break
                    except f.errors.ErasureIncompleteError as exc:
                        if time.monotonic() > deadline:
                            raise
                        if exc.stage == "wal_checkpoint":
                            assert all(
                                f.read.get(engine, f"pending-{n}-{i}") is None
                                for i in [0, target - 1]
                            )
                            owed = True
                        elif (
                            exc.stage == "physical_admission"
                            and "singleton physical cleanup service is already occupied"
                            in str(exc)
                        ):
                            assert (
                                f.read.get(engine, f"pending-{n}-0") is None
                            ) == owed
                        else:
                            raise
                        stats["retry_" + exc.stage] += 1
                        allow_read.clear()
                        time.sleep(0.2)
            finally:
                allow_read.set()
            stats[str(target)] += 1
            log("writer", "return", n=n, target=target, nodes=rep.nodes_excised)
            stop.wait(0.8)

    def guarded(fn):
        try:
            barrier.wait()
            fn()
        except BaseException:
            error.append(traceback.format_exc())
            stop.set()

    threads = [threading.Thread(target=guarded, args=(fn,)) for fn in (reader, writer)]
    for th in threads:
        th.start()
    barrier.wait()
    while not stop.wait(0.5):
        elapsed = time.monotonic() - start
        if elapsed >= a.seconds:
            break
        if any(elapsed - last.get(actor, 0) > 120 for actor in ("reader", "writer")):
            error.append("actor watchdog")
            stop.set()
    for th in threads:
        th.join(60)
    assert not any(th.is_alive() for th in threads)
    elapsed = time.monotonic() - start
    journal.close()
    for mode in baseline:
        assert read_graph(engine, mode) == baseline[mode]
    engine.close()
    with sqlite3.connect(path) as c:
        live = c.execute(
            "select count(*) from canonical_nodes where kind='plain'"
        ).fetchone()[0]
        survivors = c.execute(
            "select scope,count(*) from canonical_nodes where kind IN ('chunk','graphnote') group by scope order by scope"
        ).fetchall()
        integrity = c.execute("pragma integrity_check").fetchone()
    doctors = run_offline_doctors(a.cli, path, a.out)
    result = dict(
        elapsed=elapsed,
        cpus=sorted(os.sched_getaffinity(0)),
        baseline=baseline,
        counts=stats,
        max_gaps=longest,
        errors=error,
        remaining_plain=live,
        survivors=survivors,
        integrity=integrity,
        **doctors,
    )
    (a.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    assert (
        not error
        and live == 0
        and survivors == [("blue", 8), ("red", 8)]
        and integrity == ("ok",)
        and doctors["offline_doctor_clean"]
        and doctors["offline_doctor_exit"] == 0
        and doctors["offline_dpi_clean"]
        and doctors["offline_dpi_exit"] == 0
    ), result
    assert all(stats[k] > 0 for k in ("both", "fused_top_k", "499", "500", "501")), (
        stats
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--cli", required=True)
    parser.add_argument("--seconds", type=int, default=600)
    main(parser.parse_args())
