"""Qualify the independent page and vector survivor oracles against disposable copies."""

import argparse
import hashlib
import json
from pathlib import Path
import sqlite3
import tempfile

import fathomdb
from fathomdb import read


def pages(path, scope):
    engine = fathomdb.Engine.open(
        str(path), scope_policy=fathomdb.ScopePolicy.single(scope)
    )
    try:
        page = read.list(engine, "chunk", limit=5)
        return [row.logical_id for row in page]
    finally:
        engine.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("seed_store", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "store.db"
        with (
            sqlite3.connect(f"file:{args.seed_store}?mode=ro", uri=True) as src,
            sqlite3.connect(path) as dst,
        ):
            src.backup(dst)
        expected = pages(path, "red")
        assert len(expected) == 5 and all(
            row.startswith("red:base") for row in expected
        )
        actual = pages(path, "blue")
        assert len(actual) == 5 and all(row.startswith("blue:base") for row in actual)

        def require_equal(name, observed, reference):
            try:
                assert observed == reference, name
            except AssertionError:
                print(
                    json.dumps(dict(oracle=name, result="rejected injection")),
                    flush=True,
                )
                return
            raise AssertionError(f"{name} admitted the injected error")

        require_equal("expected red scope", actual, expected)
        require_equal(
            "resume omitted boundary row", expected[:2] + expected[3:], expected
        )
        with sqlite3.connect(path) as conn:
            rowid, slot = conn.execute(
                "SELECT rowid,embedding FROM _fathomdb_vector_f32 ORDER BY rowid LIMIT 1"
            ).fetchone()
            assert any(slot)
        engine = fathomdb.Engine.open(
            str(path), scope_policy=fathomdb.ScopePolicy.single("red")
        )
        receipt = engine.erase_sources(["absent-1", "absent-2"])
        assert receipt.nodes_excised == 0
        engine.close()
        with sqlite3.connect(path) as conn:

            def slot_hash():
                value = conn.execute(
                    "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid=?", (rowid,)
                ).fetchone()[0]
                return hashlib.sha256(value).hexdigest()

            expected_hash = hashlib.sha256(slot).hexdigest()
            assert slot_hash() == expected_hash
            conn.execute(
                "UPDATE _fathomdb_vector_f32 SET embedding=zeroblob(length(embedding)) WHERE rowid=?",
                (rowid,),
            )
            require_equal(
                "control vector bytes after successful receipt",
                slot_hash(),
                expected_hash,
            )


if __name__ == "__main__":
    main()
