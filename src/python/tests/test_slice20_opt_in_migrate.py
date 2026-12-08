"""0.8.34 Slice 20 (HITL-1) + 0.8.36 H2 Python Engine.open(..., migrate=True, migrate_backup_dir=...) tests."""

from __future__ import annotations

import shutil
from pathlib import Path

import pytest

from fathomdb import Engine
from fathomdb.errors import (
    DatabaseLockedError,
    IncompatibleSchemaVersionError,
    StorageError,
)

GOLDEN_V37 = (
    Path(__file__).resolve().parents[3]
    / "dev"
    / "fixtures"
    / "golden-0.8.30-schema37.sqlite"
)
GOLDEN_V39 = (
    Path(__file__).resolve().parents[3]
    / "dev"
    / "fixtures"
    / "golden-0.8.32-schema39.sqlite"
)
GOLDEN_V40 = (
    Path(__file__).resolve().parents[3]
    / "dev"
    / "fixtures"
    / "golden-0.8.35-schema40.sqlite"
)


def test_python_open_default_refuses_legacy_schema_and_opt_in_requires_backup_dir(
    tmp_path: Path,
) -> None:
    db = tmp_path / "golden40.sqlite"
    shutil.copy2(GOLDEN_V40, db)

    with pytest.raises(IncompatibleSchemaVersionError):
        Engine.open(str(db))

    with pytest.raises(StorageError):
        Engine.open(str(db), migrate=True)

    with pytest.raises(TypeError):
        Engine.open(str(db), migrate="yes")  # type: ignore[arg-type]


def test_python_open_opt_in_migrate_refuses_legacy_vec0_stores_and_is_noop_on_schema_41(
    tmp_path: Path,
) -> None:
    backup_dir = tmp_path / "backups"
    for label, fixture in [("v37", GOLDEN_V37), ("v39", GOLDEN_V39), ("v40", GOLDEN_V40)]:
        db = tmp_path / f"{label}_py.sqlite"
        shutil.copy2(fixture, db)
        before = db.read_bytes()
        with pytest.raises(IncompatibleSchemaVersionError, match="fathomdb migrate"):
            Engine.open(str(db), migrate=True, migrate_backup_dir=backup_dir)
        assert db.read_bytes() == before
        assert not backup_dir.exists()

    # Already-current Schema 41 DB with migrate=True is a clean no-op.
    db41 = tmp_path / "current41_py.sqlite"
    created = Engine.open(str(db41))
    try:
        report = created.open_report()
        assert report.schema_version_before == 0
        assert report.schema_version_after == 41
    finally:
        created.close()

    reopened = Engine.open(str(db41), migrate=True, migrate_backup_dir=backup_dir)
    try:
        report2 = reopened.open_report()
        assert report2.schema_version_before == 41
        assert report2.schema_version_after == 41
        assert len(report2.migration_steps) == 0
    finally:
        reopened.close()
    assert not backup_dir.exists()


def test_python_open_opt_in_migrate_negative_guards(tmp_path: Path) -> None:
    db = tmp_path / "schema41_neg.sqlite"
    init = Engine.open(str(db))
    init.close()

    # Empty backup dir fails closed.
    with pytest.raises(StorageError):
        Engine.open(str(db), migrate=True, migrate_backup_dir="")

    # Parent-dir collision fails closed on both existing DB and fresh DB.
    with pytest.raises(StorageError):
        Engine.open(str(db), migrate=True, migrate_backup_dir=tmp_path)
    fresh = tmp_path / "fresh_collision.sqlite"
    with pytest.raises(StorageError):
        Engine.open(str(fresh), migrate=True, migrate_backup_dir=tmp_path)
    assert not fresh.exists()

    # Live locked DB fails with DatabaseLockedError.
    live_db = tmp_path / "live41.sqlite"
    backup_dir = tmp_path / "backups"
    live = Engine.open(str(live_db))
    try:
        with pytest.raises(DatabaseLockedError):
            Engine.open(str(live_db), migrate=True, migrate_backup_dir=backup_dir)
    finally:
        live.close()
