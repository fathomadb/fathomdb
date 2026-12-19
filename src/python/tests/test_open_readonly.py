"""Slice 30 (S30-AC-1) — Python Engine.open_readonly & is_readonly tests."""

from __future__ import annotations

from contextlib import closing
from pathlib import Path
from typing import Any

import pytest

from fathomdb import DatabaseNotFoundError, Engine, EngineConfig, ReadOnlyError, read


def test_open_readonly_coexists_with_active_writer_and_refuses_writes(tmp_path: Path) -> None:
    db = tmp_path / "coexist.fdb"
    writer = Engine.open(str(db))
    try:
        assert writer.is_readonly is False
        writer.write(
            [
                {
                    "kind": "doc",
                    "body": "initial python body",
                    "source_id": "py-ro:test",
                    "logical_id": "doc:1",
                }
            ]
        )

        reader = Engine.open_readonly(str(db))
        try:
            assert reader.is_readonly is True
            node = read.get(reader, "doc:1")
            assert node is not None
            assert node.body == "initial python body"

            # Writer commits another row; reader sees it live.
            writer.write(
                [
                    {
                        "kind": "doc",
                        "body": "second python body",
                        "source_id": "py-ro:test",
                        "logical_id": "doc:2",
                    }
                ]
            )
            node2 = read.get(reader, "doc:2")
            assert node2 is not None
            assert node2.body == "second python body"

            # Mutating on a read-only handle raises ReadOnlyError.
            with pytest.raises(ReadOnlyError):
                reader.write(
                    [
                        {
                            "kind": "doc",
                            "body": "blocked",
                            "source_id": "py-ro:test",
                            "logical_id": "doc:3",
                        }
                    ]
                )

            reader.drain(timeout_s=1.0)
        finally:
            reader.close()

        # Explicit closing() context management works cleanly on open_readonly handles.
        with closing(Engine.open_readonly(str(db))) as cm_reader:
            assert cm_reader.is_readonly is True
            cm_node = read.get(cm_reader, "doc:2")
            assert cm_node is not None
            assert cm_node.body == "second python body"
    finally:
        writer.close()


def test_open_readonly_rejects_unknown_and_write_kwargs_with_type_error(tmp_path: Path) -> None:
    db = tmp_path / "missing.fdb"

    bad_cases: tuple[dict[str, Any], ...] = (
        {"create_if_missing": True},
        {"create_if_missing": False},
        {"migrate": True},
        {"migrate_backup_dir": str(tmp_path / "bak")},
        {"not_a_knob": 1},
    )
    for bad_kwargs in bad_cases:
        with pytest.raises(TypeError):
            Engine.open_readonly(str(db), **bad_kwargs)

    with pytest.raises(ValueError, match="not both"):
        Engine.open_readonly(str(db), config=EngineConfig(), slow_threshold_ms=10)

    assert not db.exists()
    assert not (tmp_path / "missing.fdb.rlock").exists()


def test_open_readonly_missing_path_zero_footprint(tmp_path: Path) -> None:
    missing = tmp_path / "absent.fdb"
    with pytest.raises(DatabaseNotFoundError):
        Engine.open_readonly(str(missing))

    assert not missing.exists()
    assert not (tmp_path / "absent.fdb.rlock").exists()
    assert not (tmp_path / "absent.fdb.lock").exists()
