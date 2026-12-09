"""0.8.36 Slice 60 Python SDK regression tests:

- Slice 52: ``> 2 MiB`` canonical row erases cleanly via ``erase_source`` and ``purge``,
  and ``ErasureIncompleteError`` preserves ``stage == "physical_admission"`` with
  payload-free ``detail`` without mutating rows.
- Schema 41 Path A: ``> 8`` (10) ``Filterable`` node projections queried on the 9th and
  10th attributes via ``search`` and ``search_text_only``.
"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest

from fathomdb import Engine, IdSpace, ProjectionSpec, SearchFilter, read
from fathomdb.errors import ErasureIncompleteError


def test_slice52_large_row_erases_cleanly_via_erase_source_and_purge(tmp_path: Path) -> None:
    db_path = str(tmp_path / "slice52_large_row.sqlite")
    huge_body = "x" * ((2 << 20) + 128)
    engine = Engine.open(db_path, use_default_embedder=False)
    try:
        engine.write(
            [
                {
                    "kind": "doc",
                    "body": huge_body,
                    "source_id": "src-huge-erase",
                    "logical_id": "huge-erase-id",
                },
                {
                    "kind": "doc",
                    "body": huge_body,
                    "source_id": "src-huge-purge",
                    "logical_id": "huge-purge-id",
                },
            ]
        )

        report = engine.erase_source("src-huge-erase")
        assert report.nodes_excised == 1
        assert read.get(engine, "huge-erase-id") is None

        engine.transition("huge-purge-id", "deleted", reason="retire large row")
        engine.purge("huge-purge-id")
        assert read.get(engine, "huge-purge-id") is None
    finally:
        engine.close()


def test_slice52_physical_admission_refusal_preserves_stage_and_payload_free_detail(
    tmp_path: Path,
) -> None:
    db_path = str(tmp_path / "slice52_admission.sqlite")
    engine = Engine.open(db_path, use_default_embedder=False)
    engine.close()

    # Seed 16,385 rows for one source (> MAX_TARGET_CURSORS = 16,384) to trigger
    # the real pre-delete physical_admission refusal path.
    with sqlite3.connect(db_path) as conn:
        conn.executemany(
            "INSERT INTO canonical_nodes(write_cursor, scope, kind, row_kind, logical_id, source_id, body, state) "
            "VALUES(?, '', 'doc', 'leaf', ?, 'src-secret-over-cap', 'secret-payload-body', 'active')",
            [(cursor, f"lid-{cursor}") for cursor in range(1, 16_386)],
        )
        conn.commit()

    engine = Engine.open(db_path, use_default_embedder=False)
    try:
        with pytest.raises(ErasureIncompleteError) as excinfo:
            engine.erase_source("src-secret-over-cap")
        err = excinfo.value
        assert err.stage == "physical_admission"
        assert "limit=target_cursors" in err.detail
        assert "measured=16385" in err.detail
        assert "cap=16384" in err.detail
        assert "src-secret-over-cap" not in err.detail
        assert "secret-payload-body" not in err.detail
    finally:
        engine.close()

    with sqlite3.connect(db_path) as conn:
        remaining = conn.execute(
            "SELECT count(*) FROM canonical_nodes WHERE source_id='src-secret-over-cap'"
        ).fetchone()[0]
    assert remaining == 16_385


def test_schema41_path_a_more_than_eight_filterable_attributes(tmp_path: Path) -> None:
    db_path = str(tmp_path / "path_a_ten_attrs.sqlite")
    engine = Engine.open(db_path, use_default_embedder=False)
    try:
        specs = [
            ProjectionSpec(name=f"attr_{i:02d}", roles=frozenset({"filterable"}))
            for i in range(1, 11)
        ]
        engine.configure_projections(specs)

        match_body = {
            "text": "pathapy river target",
            **{f"attr_{i:02d}": f"a{i}" for i in range(1, 9)},
            "attr_09": "ninth_match",
            "attr_10": "tenth_match",
        }
        other_body = {
            "text": "pathapy river distractor",
            **{f"attr_{i:02d}": f"a{i}" for i in range(1, 9)},
            "attr_09": "ninth_other",
            "attr_10": "tenth_other",
        }
        engine.write(
            [
                {
                    "kind": "doc",
                    "logical_id": "doc-match",
                    "body": json.dumps(match_body),
                    "source_id": "test:path-a-10-py",
                },
                {
                    "kind": "doc",
                    "logical_id": "doc-other",
                    "body": json.dumps(other_body),
                    "source_id": "test:path-a-10-py",
                },
            ]
        )

        for attrs in [
            (("attr_09", "ninth_match"),),
            (("attr_10", "tenth_match"),),
            (("attr_09", "ninth_match"), ("attr_10", "tenth_match")),
        ]:
            flt = SearchFilter(attributes=attrs)
            search_ids = [h.id for h in engine.search("pathapy", filter=flt).results]
            text_ids = [h.id for h in engine.search_text_only("pathapy", filter=flt).results]
            assert search_ids == [IdSpace("logical", "doc-match")], f"search failed for {attrs}"
            assert text_ids == [IdSpace("logical", "doc-match")], f"search_text_only failed for {attrs}"

        miss = SearchFilter(attributes=(("attr_09", "ninth_match"), ("attr_10", "tenth_other")))
        assert engine.search("pathapy", filter=miss).results == []
        assert engine.search_text_only("pathapy", filter=miss).results == []
    finally:
        engine.close()
