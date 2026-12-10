"""Drive the .36 mixed stress lane with the checkout's owned native wheel."""

import argparse
import hashlib
import multiprocessing as mp
from contextlib import nullcontext
import json
import os
from pathlib import Path
import random
import resource
import sqlite3
import threading
import time
import traceback

import fathomdb as f
from fathomdb import read
from fathomdb.errors import ErasureIncompleteError, FrozenReadError, EvidenceError


def node(scope, name, kind, body, source=None, version=0):
    logical_id = f"{scope}:{name}"
    revision = f"{logical_id}:v{version}"
    return {
        "kind": kind,
        "body": body,
        "source_id": source or logical_id,
        "logical_id": logical_id,
        "provenance": {
            "schema_version": 1,
            "role": "canonical",
            "artifact_revision_id": revision,
            "source_version_id": revision,
        },
    }


def opened(db, scope):
    return f.Engine.open(
        str(db),
        use_default_embedder=True,
        scope_policy=f.ScopePolicy.single(scope),
        scheduler_runtime_threads=2,
        embedder_pool_size=1,
    )


def verify_shared_vector_survivors(query_all, peers):
    """Verify every shared-chunk survivor keeps its exact slot, logical_id, and f32 bytes."""
    for chunk_id, slot, logical, digest in peers:
        retained = query_all(
            "SELECT n.logical_id,v.embedding FROM _fathomdb_vector_row_loc l "
            "JOIN canonical_nodes n ON n.write_cursor=l.rowid "
            "JOIN _fathomdb_vector_f32 v USING(rowid) WHERE chunk_id=? AND slot=?",
            (chunk_id, slot),
        )
        assert (
            len(retained) == 1
            and retained[0][0] == logical
            and hashlib.sha256(retained[0][1]).hexdigest() == digest
        ), (logical, chunk_id, slot)


def verify_page_batch(engine, expected_scope="red", page_limit=5, list_limit=4):
    """Verify a frozen canonical_page + read.list batch belongs strictly to `expected_scope`."""
    prefix = f"{expected_scope}:base"
    frozen = engine.freeze_read_context(
        f.ReadContextV1(eligibility=f.SearchFilter(kind="chunk"))
    )
    page = read.canonical_page(
        engine, "chunk", frozen, f.PageRequestV1(limit=page_limit)
    )
    assert len(page.items) == page_limit, len(page.items)
    ids = [row.logical_id for row in page.items]
    assert all(v.startswith(prefix) for v in ids), (expected_scope, ids)
    assert len(set(ids)) == len(ids), ids
    rows = read.list(engine, "chunk", limit=list_limit)
    assert len(rows) == list_limit and all(
        row.logical_id.startswith(prefix) for row in rows
    ), (expected_scope, [row.logical_id for row in rows])
    return ids


def verify_canonical_page_resume(engine, expected_ids, page_size=5, pages=3):
    """Walk `pages` sequential frozen canonical pages and verify exact manifest equality."""
    context = engine.freeze_read_context(f.ReadContextV1())
    cursor = None
    observed = []
    for _ in range(pages):
        result = read.canonical_page(
            engine, "chunk", context, f.PageRequestV1(limit=page_size, cursor=cursor)
        )
        assert result.next_cursor, "expected continuation cursor"
        observed.extend(row.logical_id for row in result.items)
        cursor = result.next_cursor
    assert observed == expected_ids, (
        f"ordered page resume mismatch: actual={observed} expected={expected_ids}"
    )
    return observed


def seed_store(db, count):
    for scope in ("blue", "red"):
        engine = opened(db, scope)
        engine.configure_projections(
            [
                f.ProjectionSpec(
                    "chunk",
                    frozenset(["searchable"]),
                    fts=True,
                    vector=True,
                    vector_kinds=["chunk"],
                )
            ]
        )
        total = count // 2
        for start in range(0, total, 200):
            batch = []
            for i in range(start, min(total, start + 200)):
                kind = "chunk" if i < 140 else "plain"
                batch.append(
                    node(
                        scope, f"base{i}", kind, f"{scope} keepstone stable number {i}"
                    )
                )
            engine.write(batch)
        engine.drain(timeout_s=180)
        engine.close()
    with sqlite3.connect(db) as conn:
        return {
            "scopes": conn.execute(
                "SELECT scope,count(*) FROM canonical_nodes GROUP BY scope"
            ).fetchall(),
            "vectors": conn.execute(
                "SELECT count(*) FROM _fathomdb_vector_row_loc"
            ).fetchone()[0],
        }


def observe_db(channel, path):
    # The native library embeds SQLite. Use a separate process for the independent observer.
    conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    try:
        while True:
            request = channel.recv()
            if request is None:
                break
            sql, params = request
            try:
                channel.send(("rows", conn.execute(sql, params).fetchall()))
            except Exception as exc:
                channel.send(("error", repr(exc)))
    finally:
        conn.close()


class Observer:
    def __init__(self, path):
        ctx = mp.get_context("spawn")
        self.channel, child = ctx.Pipe()
        self.child = ctx.Process(target=observe_db, args=(child, path))
        self.child.start()
        child.close()

    def all(self, sql, params):
        self.channel.send((sql, params))
        if not self.channel.poll(30):
            raise TimeoutError("SQLite observer did not reply")
        kind, value = self.channel.recv()
        if kind != "rows":
            raise RuntimeError(value)
        return value

    def close(self):
        self.channel.send(None)
        self.child.join(10)
        assert self.child.exitcode == 0
        self.channel.close()


def run(args):
    root = Path(args.output)
    root.mkdir(parents=True, exist_ok=True)
    db = root / "store.sqlite"
    if not args.preseed:
        print("seeded", seed_store(db, args.count), flush=True)
    actor_names = ["writer", "page", "evidence", "maintenance"]
    counts = dict.fromkeys(actor_names, 0)
    gaps = dict.fromkeys(actor_names, 0)
    windows = {a: {} for a in actor_names}
    samples = {a: [] for a in actor_names}
    barrier = threading.Barrier(5)
    gate = threading.Lock()
    journal = (root / "ops.jsonl").open("w", buffering=1)
    sql_observer = Observer(db)
    engine = opened(db, "red")

    def quiescent_evidence(engine):
        frozen = engine.freeze_read_context(
            f.ReadContextV1(eligibility=f.SearchFilter(kind="chunk"))
        )
        ev = engine.search_with_evidence(
            f.EvidenceSearchRequestV1("keepstone", frozen, limit=3)
        )
        assert len(ev.evidence) == 3
        assert all(hit.id.value.startswith("red:") for hit in ev.search_result.results)
        return [hit.id.value for hit in ev.search_result.results]

    positive_before = quiescent_evidence(engine)
    start = time.monotonic()
    last = dict.fromkeys(actor_names, start)
    stop = threading.Event()
    failures = []
    cleanup_complete = threading.Event()
    cleanup_complete.set()
    last_erased = [-1]
    state = {"max_fd": 0}

    def record(actor, seq, event, **extras):
        with gate:
            journal.write(
                json.dumps(
                    dict(
                        actor=actor,
                        seq=seq,
                        event=event,
                        t=time.monotonic() - start,
                        **extras,
                    )
                )
                + "\n"
            )

    def work(actor):
        seq = 0
        rng = random.Random(args.seed + actor_names.index(actor))
        try:
            barrier.wait()
            while not stop.is_set() and time.monotonic() - start < args.seconds:
                if not cleanup_complete.wait(0.25):
                    continue
                stamp = time.monotonic()
                with gate:
                    completed_erasure_seq = last_erased[0]
                record(actor, seq, "invoke")
                if actor == "writer":
                    a = seq % 16
                    rows = [
                        node(
                            "red",
                            f"live{a}",
                            "plain",
                            f"active body {seq}",
                            version=seq,
                        ),
                        node("red", f"write{seq}", "plain", f"stable ledger {seq}"),
                    ]
                    try:
                        receipt = engine.write(rows)
                    except ErasureIncompleteError as exc:
                        if (
                            exc.stage != "dependency_closure"
                            or "outside its admitted scope" not in str(exc)
                        ):
                            raise
                        record(actor, seq, "typed-precommit-refusal", stage=exc.stage)
                        stop.wait(0.03)
                        continue
                    record(
                        actor,
                        seq,
                        "ack",
                        cursor=receipt.cursor,
                        rows=receipt.row_cursors,
                    )
                    if seq % 24 == 0:
                        engine.drain(timeout_s=60)
                elif actor == "maintenance":
                    ids = [f"red:retire{seq}a", f"red:retire{seq}b"]
                    new_rows = [
                        node("red", f"peer{seq}a", "chunk", f"peer anchor {seq}a")
                    ]
                    new_rows.extend(
                        node(
                            "red",
                            f"retire{seq}{suffix}",
                            "chunk",
                            f"keepstone volatile{seq} fresh item",
                        )
                        for suffix in "ab"
                    )
                    new_rows.append(
                        node("red", f"peer{seq}b", "chunk", f"peer anchor {seq}b")
                    )
                    receipt = engine.write(new_rows)
                    record(actor, seq, "seed-ack", cursor=receipt.cursor)
                    engine.drain(timeout_s=60)
                    with nullcontext(sql_observer) as observer:
                        coordinates = observer.all(
                            "SELECT n.write_cursor,l.chunk_id,l.slot FROM canonical_nodes n JOIN _fathomdb_vector_row_loc l ON l.rowid=n.write_cursor WHERE n.scope='red' AND n.source_id IN (?,?) ORDER BY n.write_cursor",
                            ids,
                        )
                        assert len(coordinates) == 2, coordinates
                        peers = []
                        for chunk_id in sorted({r[1] for r in coordinates}):
                            candidates = observer.all(
                                "SELECT l.chunk_id,l.slot,n.logical_id,v.embedding FROM _fathomdb_vector_row_loc l JOIN canonical_nodes n ON n.write_cursor=l.rowid JOIN _fathomdb_vector_f32 v USING(rowid) WHERE l.chunk_id=? AND (n.logical_id LIKE 'red:base%' OR n.logical_id LIKE 'red:peer%') LIMIT 1",
                                (chunk_id,),
                            )
                            assert len(candidates) == 1, (
                                "missing shared control",
                                chunk_id,
                            )
                            cid, slot, logical, embedding = candidates[0]
                            peers.append(
                                (
                                    cid,
                                    slot,
                                    logical,
                                    hashlib.sha256(embedding).hexdigest(),
                                )
                            )
                    record(
                        actor,
                        seq,
                        "vector-before",
                        coordinates=coordinates,
                        shared_survivors=peers,
                    )
                    post_commit = False
                    deadline = time.monotonic() + 45
                    try:
                        while True:
                            try:
                                report = engine.erase_sources(ids)
                                if post_commit:
                                    assert report.nodes_excised == 0
                                    assert (
                                        sql_observer.all(
                                            "SELECT count(*) FROM _fathomdb_open_state WHERE key='_fathomdb_physical_erasure'",
                                            (),
                                        )[0][0]
                                        == 0
                                    )
                                else:
                                    assert report.nodes_excised == 2
                                break
                            except ErasureIncompleteError as exc:
                                if time.monotonic() >= deadline:
                                    raise
                                if exc.stage == "wal_checkpoint":
                                    remaining = sql_observer.all(
                                        "SELECT count(*) FROM canonical_nodes WHERE scope='red' AND source_id IN (?,?)",
                                        ids,
                                    )[0][0]
                                    assert remaining == 0
                                    post_commit = True
                                    record(
                                        actor,
                                        seq,
                                        "postcommit-wal-refusal",
                                        remaining=remaining,
                                    )
                                elif (
                                    exc.stage == "physical_admission"
                                    and "singleton physical cleanup service is already occupied"
                                    in str(exc)
                                ):
                                    remaining = sql_observer.all(
                                        "SELECT count(*) FROM canonical_nodes WHERE scope='red' AND source_id IN (?,?)",
                                        ids,
                                    )[0][0]
                                    assert remaining == (0 if post_commit else 2)
                                    record(
                                        actor, seq, "service-busy", remaining=remaining
                                    )
                                else:
                                    raise
                                cleanup_complete.clear()
                                time.sleep(0.15)
                    finally:
                        cleanup_complete.set()
                    with gate:
                        last_erased[0] = seq
                    with nullcontext(sql_observer) as observer:
                        for cursor, chunk_id, slot in coordinates:
                            assert (
                                observer.all(
                                    "SELECT COUNT(*) FROM _fathomdb_vector_row_loc WHERE rowid=?",
                                    (cursor,),
                                )[0][0]
                                == 0
                            )
                            assert (
                                observer.all(
                                    "SELECT COUNT(*) FROM _fathomdb_vector_f32 WHERE rowid=?",
                                    (cursor,),
                                )[0][0]
                                == 0
                            )
                        verify_shared_vector_survivors(observer.all, peers)
                    assert all(read.get(engine, sid) is None for sid in ids)

                    record(
                        actor,
                        seq,
                        "erase-ack",
                        source_ref=report.source_ref,
                        nodes=report.nodes_excised,
                        pending_completed=report.completed_pending_erasure,
                    )
                    if seq % 3 == 0:
                        engine.compact(max_pages=8)
                else:
                    try:
                        if actor == "page":
                            verify_page_batch(engine, expected_scope="red")
                        else:
                            frozen = engine.freeze_read_context(
                                f.ReadContextV1(
                                    eligibility=f.SearchFilter(kind="chunk")
                                )
                            )
                            query = "keepstone " + str(rng.randrange(140))
                            result = engine.search_with_evidence(
                                f.EvidenceSearchRequestV1(query, frozen, limit=3)
                            )
                            hits = result.search_result.results
                            assert len(hits) == len(result.evidence) == 3
                            for hit, evidence in zip(hits, result.evidence):
                                ident = hit.id.value
                                assert (
                                    ident.startswith("red:")
                                    and evidence.artifact_revision_id == ident + ":v0"
                                ), (hit, evidence)
                                if not ident.startswith(("red:base", "red:peer")):
                                    assert (
                                        ident.startswith("red:retire")
                                        and int(ident[len("red:retire") : -1])
                                        > completed_erasure_seq
                                    ), (ident, completed_erasure_seq)
                            record(
                                actor,
                                seq,
                                "search-ack",
                                branches=[hit.branch for hit in hits],
                            )
                    except EvidenceError as exc:
                        if "evidence_unavailable at /evidenceRef" not in str(exc):
                            raise
                        try:
                            engine.search_frozen(query, frozen, limit=3)
                        except FrozenReadError as drift:
                            if "state_drifted at /token" not in str(drift):
                                raise
                            record(
                                actor,
                                seq,
                                "typed-read-refusal",
                                reason="witnessed-state-drift",
                            )
                            continue
                        raise
                    except FrozenReadError as exc:
                        if "state_drifted at /token" not in str(exc):
                            raise
                        record(actor, seq, "typed-read-refusal", reason="state_drifted")
                        continue
                now = time.monotonic()
                record(actor, seq, "return")
                with gate:
                    counts[actor] += 1
                    samples[actor].append(now - stamp)
                    gaps[actor] = max(gaps[actor], now - last[actor])
                    last[actor] = now
                    minute = int((now - start) // 60)
                    windows[actor][minute] = windows[actor].get(minute, 0) + 1
                seq += 1
                stop.wait(
                    0.07
                    if actor == "writer"
                    else 0.12
                    if actor == "maintenance"
                    else 0.03
                )
        except BaseException as exc:
            record(
                actor, seq, "exception", error=repr(exc), trace=traceback.format_exc()
            )
            failures.append((actor, seq, repr(exc)))
            stop.set()

    threads = [
        threading.Thread(target=work, args=(name,), daemon=True) for name in actor_names
    ]
    for thr in threads:
        thr.start()
    barrier.wait()
    while not stop.wait(0.5):
        now = time.monotonic()
        state["max_fd"] = max(state["max_fd"], len(os.listdir("/proc/self/fd")))
        if any(now - value > 120 for value in last.values()):
            failures.append(("watchdog", -1, "120s without actor progress"))
            stop.set()
        if now - start >= args.seconds:
            break
    for thr in threads:
        thr.join(120)
    assert not any(thr.is_alive() for thr in threads), "worker failed to terminate"
    elapsed = time.monotonic() - start
    journal.close()
    sql_observer.close()
    engine.close()
    reopened = opened(db, "red")
    positive_after = quiescent_evidence(reopened)
    survivor = read.list(reopened, "chunk", limit=1)
    assert survivor and survivor[0].logical_id.startswith("red:base")
    reopened.close()
    with sqlite3.connect(db) as conn:
        checkpoint = conn.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()
        intact = conn.execute("PRAGMA integrity_check").fetchone()
        blue = conn.execute(
            "SELECT COUNT(*) FROM canonical_nodes WHERE scope='blue' AND logical_id LIKE 'blue:base%'"
        ).fetchone()[0]
        red = conn.execute(
            "SELECT COUNT(*) FROM canonical_nodes WHERE scope='red' AND logical_id LIKE 'red:base%'"
        ).fetchone()[0]
        writes = conn.execute(
            "SELECT logical_id FROM canonical_nodes WHERE scope='red' AND logical_id GLOB 'red:write*'"
        ).fetchall()
        active = dict(
            conn.execute(
                "SELECT logical_id,body FROM canonical_nodes WHERE scope='red' AND logical_id GLOB 'red:live*' AND superseded_at IS NULL"
            )
        )
        rows = conn.execute(
            "SELECT COUNT(*) FROM canonical_nodes WHERE scope='red' AND logical_id GLOB 'red:retire*'"
        ).fetchone()[0]
        vectors = conn.execute(
            "SELECT COUNT(*) FROM _fathomdb_vector_row_loc"
        ).fetchone()[0]
    if not failures:
        assert {x[0] for x in writes} == {
            f"red:write{i}" for i in range(counts["writer"])
        }
        assert active == {
            f"red:live{i % 16}": f"active body {i}" for i in range(counts["writer"])
        }
        assert (
            rows == 0
            and blue == red == args.count // 2
            and intact == ("ok",)
            and vectors == 280 + 2 * counts["maintenance"]
        )

    def quantiles(nums):
        if not nums:
            return []
        nums = sorted(nums)
        return [
            round(nums[min(int(len(nums) * p), len(nums) - 1)] * 1000, 2)
            for p in (0.5, 0.95, 0.99)
        ]

    result = dict(
        seed=args.seed,
        cpus=sorted(os.sched_getaffinity(0)),
        elapsed=elapsed,
        counts=counts,
        longest_gap=gaps,
        minute_counts=windows,
        latency_ms={k: quantiles(v) for k, v in samples.items()},
        failures=failures,
        blue=blue,
        red=red,
        live=len(active),
        writes=len(writes),
        erased_remaining=rows,
        vectors=vectors,
        integrity=intact,
        checkpoint=checkpoint,
        hwm_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
        db_bytes=db.stat().st_size,
        positive_before=positive_before,
        positive_after=positive_after,
        **state,
    )
    (root / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(result, flush=True)
    return bool(failures)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output")
    parser.add_argument("--seed", type=int, default=36)
    parser.add_argument("--seconds", type=int, default=600)
    parser.add_argument("--count", type=int, default=10000)
    parser.add_argument("--preseed", action="store_true")
    raise SystemExit(run(parser.parse_args()))
