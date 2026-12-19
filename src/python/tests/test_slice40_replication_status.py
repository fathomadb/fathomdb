"""Slice 40 (`STAGE1-REPLICATION-AND-GDPR`) Python SDK tests for
`wal_replication_mode` fail-closed GDPR enforcement and `Engine.status()`.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any, cast

import pytest

from fathomdb import (
    Engine,
    EngineConfig,
    EngineStatus,
)
from fathomdb.errors import ClosingError, InvalidArgumentError


def test_wal_replication_mode_fail_closed_gdpr_and_status(tmp_path: Path) -> None:
    fresh_none = tmp_path / "fresh-none.sqlite"
    with pytest.raises(InvalidArgumentError):
        Engine.open(str(fresh_none), wal_replication_mode="external_litestream")
    assert not fresh_none.exists()
    assert not Path(f"{fresh_none}.lock").exists()
    assert not Path(f"{fresh_none}.rlock").exists()

    fresh_auto = tmp_path / "fresh-auto.sqlite"
    with pytest.raises(InvalidArgumentError):
        Engine.open(
            str(fresh_auto),
            config=EngineConfig(
                physical_erasure_policy="autonomous",
                wal_replication_mode="external_litestream",
            ),
        )
    assert not fresh_auto.exists()

    existing_auto = tmp_path / "existing-auto.sqlite"
    auto_eng = Engine.open(str(existing_auto), scheduler_runtime_threads=1)
    auto_eng.close()
    rlock = Path(f"{existing_auto}.rlock")
    if rlock.exists():
        rlock.unlink()
    with pytest.raises(InvalidArgumentError):
        Engine.open(str(existing_auto), wal_replication_mode="external_litestream")
    with pytest.raises(InvalidArgumentError):
        Engine.open_readonly(str(existing_auto), wal_replication_mode="external_litestream")
    assert not rlock.exists()

    with pytest.raises(ValueError):
        Engine.open(str(tmp_path / "bad.sqlite"), wal_replication_mode=cast(Any, "litestream"))

    good_db = tmp_path / "good-ls.sqlite"
    cfg = EngineConfig(
        physical_erasure_policy="explicit_maintenance",
        wal_replication_mode="external_litestream",
        scheduler_runtime_threads=1,
    )
    engine = Engine.open(str(good_db), config=cfg)
    try:
        assert engine.config.wal_replication_mode == "external_litestream"
        engine.write(
            [
                {
                    "kind": "doc",
                    "body": "x" * 8192,
                    "source_id": "py-s40:src",
                    "logical_id": "doc:py-s40",
                }
            ]
        )
        wal_path = Path(f"{good_db}-wal")
        st = engine.status()
        assert isinstance(st, EngineStatus)
        assert st.wal_exists is True
        assert st.wal_bytes == wal_path.stat().st_size
        assert st.wal_bytes > 0
        assert st.wal_warning_threshold_bytes == 64 * 1024 * 1024
        assert st.wal_growth_warning is False
        assert st.wal_replication_mode == "external_litestream"
        assert st.is_readonly is False

        ro = Engine.open_readonly(str(good_db), wal_replication_mode="external_litestream")
        try:
            ro_st = ro.status()
            assert ro_st.is_readonly is True
            assert ro_st.wal_replication_mode == "external_litestream"
            assert ro_st.wal_bytes == st.wal_bytes
        finally:
            ro.close()
    finally:
        engine.close()

    with pytest.raises(ClosingError):
        engine.status()
