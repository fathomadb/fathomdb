"""Qualify the real mixed.py page, resume, and vector survivor verifiers against mutated copies."""

import argparse
import hashlib
import json
from pathlib import Path
from shutil import copyfile
import sqlite3
import tempfile

import fathomdb
from mixed import (
    verify_canonical_page_resume,
    verify_page_batch,
    verify_shared_vector_survivors,
)


def require_rejected(name, fn):
    try:
        fn()
    except AssertionError as exc:
        print(
            json.dumps(
                dict(oracle=name, result="rejected injection", detail=str(exc))
            ),
            flush=True,
        )
        return
    raise AssertionError(f"{name} admitted the injected error")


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

        # 1. Wrong-scope control: invoke `mixed.verify_page_batch` against a live Engine
        #    opened on the wrong scope.
        red_eng = fathomdb.Engine.open(
            str(path), scope_policy=fathomdb.ScopePolicy.single("red")
        )
        try:
            verify_page_batch(red_eng, expected_scope="red")
        finally:
            red_eng.close()

        blue_eng = fathomdb.Engine.open(
            str(path), scope_policy=fathomdb.ScopePolicy.single("blue")
        )
        try:
            require_rejected(
                "wrong scope via mixed.verify_page_batch",
                lambda: verify_page_batch(blue_eng, expected_scope="red"),
            )
        finally:
            blue_eng.close()

        # 2. Omitted boundary-row control: capture expected 15-row manifest, verify
        #    `mixed.verify_canonical_page_resume` passes on the clean store, then remove
        #    the exact page-1/page-2 boundary row in SQLite on a copy and assert rejection.
        with sqlite3.connect(f"file:{path}?mode=ro", uri=True) as conn:
            expected_manifest = [
                row[0]
                for row in conn.execute(
                    "SELECT logical_id FROM canonical_nodes "
                    "WHERE kind='chunk' AND scope='red' AND state='active' "
                    "AND superseded_at IS NULL ORDER BY write_cursor LIMIT 15"
                )
            ]
        assert len(expected_manifest) == 15, len(expected_manifest)

        clean_eng = fathomdb.Engine.open(
            str(path), scope_policy=fathomdb.ScopePolicy.single("red")
        )
        try:
            verify_canonical_page_resume(
                clean_eng, expected_manifest, page_size=5, pages=3
            )
        finally:
            clean_eng.close()

        boundary_copy = Path(directory) / "boundary_mutated.db"
        copyfile(path, boundary_copy)
        with sqlite3.connect(boundary_copy) as conn:
            updated = conn.execute(
                "UPDATE canonical_nodes SET superseded_at=1 WHERE scope='red' AND logical_id=?",
                (expected_manifest[4],),
            ).rowcount
            assert updated == 1, updated
        mut_eng = fathomdb.Engine.open(
            str(boundary_copy), scope_policy=fathomdb.ScopePolicy.single("red")
        )
        try:
            require_rejected(
                "omitted boundary row via mixed.verify_canonical_page_resume",
                lambda: verify_canonical_page_resume(
                    mut_eng, expected_manifest, page_size=5, pages=3
                ),
            )
        finally:
            mut_eng.close()

        # 3. Cleared control vector bytes control: capture a real peer tuple before
        #    `erase_sources`, confirm `mixed.verify_shared_vector_survivors` passes on the
        #    clean store after the erase receipt, then zero `_fathomdb_vector_f32` bytes
        #    in SQLite and confirm `mixed.verify_shared_vector_survivors` rejects it.
        with sqlite3.connect(path) as conn:
            rowid, cid, slot, logical_id, embedding = conn.execute(
                "SELECT l.rowid,l.chunk_id,l.slot,n.logical_id,v.embedding "
                "FROM _fathomdb_vector_row_loc l "
                "JOIN canonical_nodes n ON n.write_cursor=l.rowid "
                "JOIN _fathomdb_vector_f32 v USING(rowid) "
                "ORDER BY l.rowid LIMIT 1"
            ).fetchone()
            assert any(embedding)
            peers = [(cid, slot, logical_id, hashlib.sha256(embedding).hexdigest())]

        engine = fathomdb.Engine.open(
            str(path), scope_policy=fathomdb.ScopePolicy.single("red")
        )
        try:
            receipt = engine.erase_sources(["absent-1", "absent-2"])
            assert receipt.nodes_excised == 0
        finally:
            engine.close()

        with sqlite3.connect(path) as conn:
            def query_all(sql, params):
                return conn.execute(sql, params).fetchall()

            verify_shared_vector_survivors(query_all, peers)
            conn.execute(
                "UPDATE _fathomdb_vector_f32 SET embedding=zeroblob(length(embedding)) WHERE rowid=?",
                (rowid,),
            )
            require_rejected(
                "cleared control vector bytes via mixed.verify_shared_vector_survivors",
                lambda: verify_shared_vector_survivors(query_all, peers),
            )


if __name__ == "__main__":
    main()
