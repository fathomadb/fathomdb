"""Slice 56 (`M56-4`) — Python Hypothesis stateful model & boundary tests.

Covers both `(standard + autonomous -> erase_source succeeds)` and
`(external_litestream + explicit_maintenance -> erase_source raises MaintenanceError
while begin_erasure_maintenance + queue/complete_physical_erasure succeeds)`,
`Engine.open_readonly`, `actuate` replay & conflict, mixed `write`,
`[valid_from, valid_until)` windows, `backup`, `status` WAL gauge, and
`ReadOnlyError` on mutating calls.

Default `HYPOTHESIS_MAX_EXAMPLES` is CI-fast (`<= 60 s`); Slice 56 campaigns
run with `HYPOTHESIS_MAX_EXAMPLES=1000`.
"""

from __future__ import annotations

import os
import shutil
import tempfile
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from hypothesis.stateful import RuleBasedStateMachine, initialize, invariant, rule

from fathomdb import (
    ActuationBatchV1,
    Engine,
    EngineConfig,
    EngineStatus,
    ReadView,
    read,
)
from fathomdb.errors import (
    ActuationError,
    InvalidArgumentError,
    MaintenanceError,
    ReadOnlyError,
    WriteValidationError,
)

_MAX_EXAMPLES = int(os.environ.get("HYPOTHESIS_MAX_EXAMPLES", "25"))
_STATEFUL_EXAMPLES = max(8, _MAX_EXAMPLES // 4)
_BOUNDARY_EXAMPLES = max(25, _MAX_EXAMPLES)


def _actuate_batch(op_id: str, lid: str, body: str, source_id: str, rev_id: str) -> ActuationBatchV1:
    return {
        "schema_version": 1,
        "operation_id": op_id,
        "operations": [
            {
                "type": "put_canonical_node",
                "record": {
                    "kind": "doc",
                    "body": body,
                    "source_id": source_id,
                    "logical_id": lid,
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": rev_id,
                        "source_version_id": f"sv-{rev_id}",
                    },
                },
            }
        ],
    }


class Stage1LifecycleMachine(RuleBasedStateMachine):
    """Stateful model testing both Stage 1 replication + erasure lifecycles."""

    def __init__(self) -> None:
        super().__init__()
        self._tmpdir = Path(tempfile.mkdtemp(prefix="fathomdb-s56-hyp-"))
        self._db_path = self._tmpdir / "store.sqlite"
        self._engine: Engine | None = None
        self._ro: Engine | None = None
        self._mode: str = "standard"
        self._policy: str = "autonomous"
        self._live: dict[str, tuple[str, str]] = {}
        self._canaries_by_source: dict[str, list[str]] = {}
        self._erased_canaries: set[str] = set()
        self._op_seq = 0
        self._key_seq = 1
        self._backup_seq = 0

    @initialize(use_litestream=st.booleans())
    def init_store(self, use_litestream: bool) -> None:
        if use_litestream:
            self._mode = "external_litestream"
            self._policy = "explicit_maintenance"
            # Verify fail-closed guard on autonomous/None first.
            with pytest.raises(InvalidArgumentError):
                Engine.open(str(self._db_path), wal_replication_mode="external_litestream")
            assert not self._db_path.exists()
            cfg = EngineConfig(
                physical_erasure_policy="explicit_maintenance",
                wal_replication_mode="external_litestream",
                scheduler_runtime_threads=1,
            )
            self._engine = Engine.open(str(self._db_path), config=cfg)
        else:
            self._mode = "standard"
            self._policy = "autonomous"
            cfg = EngineConfig(
                physical_erasure_policy="autonomous",
                wal_replication_mode="standard",
                scheduler_runtime_threads=1,
            )
            self._engine = Engine.open(str(self._db_path), config=cfg)

    def _eng(self) -> Engine:
        assert self._engine is not None
        return self._engine

    @rule(
        slot=st.integers(min_value=0, max_value=4),
        src_slot=st.integers(min_value=0, max_value=2),
        is_canary=st.booleans(),
    )
    def write_node(self, slot: int, src_slot: int, is_canary: bool) -> None:
        self._op_seq += 1
        lid = f"lid-{slot}"
        sid = f"src-{src_slot}"
        if is_canary:
            canary = f"PY_S56_CANARY_{src_slot}_{self._op_seq}_TOKEN"
            self._canaries_by_source.setdefault(sid, []).append(canary)
            body = f"payload {canary} text"
        else:
            body = f"plain node slot={slot} seq={self._op_seq}"
        self._eng().write([{"kind": "doc", "body": body, "source_id": sid, "logical_id": lid}])
        self._live[lid] = (sid, body)

    @rule(
        slot=st.integers(min_value=0, max_value=4),
        src_slot=st.integers(min_value=0, max_value=2),
    )
    def actuate_replay_and_conflict(self, slot: int, src_slot: int) -> None:
        self._op_seq += 1
        lid = f"act-{slot}"
        sid = f"src-{src_slot}"
        op_id = f"py-op-{self._op_seq}"
        rev_id = f"py-rev-{self._op_seq}"
        body = f"actuated body {self._op_seq}"
        batch = _actuate_batch(op_id, lid, body, sid, rev_id)
        r1 = self._eng().actuate(batch)
        # Byte-identical replay must return identical receipt.
        r2 = self._eng().actuate(batch)
        assert r1 == r2
        # Altered payload with same operation_id must fail closed with ActuationError.
        conflict_batch = _actuate_batch(op_id, lid, body + " tampered", sid, rev_id)
        with pytest.raises(ActuationError):
            self._eng().actuate(conflict_batch)
        self._live[lid] = (sid, body)

    @rule()
    def toggle_readonly_and_verify_refusal(self) -> None:
        if self._ro is None:
            self._ro = Engine.open_readonly(
                str(self._db_path),
                wal_replication_mode=self._mode,  # type: ignore[arg-type]
            )
            assert self._ro.is_readonly is True
            with pytest.raises(ReadOnlyError):
                self._ro.write([{"kind": "doc", "body": "denied", "source_id": "ro-deny"}])
        else:
            self._ro.close()
            self._ro = None

    @rule(src_slot=st.integers(min_value=0, max_value=2))
    def erase_source_policy_accurate(self, src_slot: int) -> None:
        sid = f"src-{src_slot}"
        # Close RO handle so physical erasure WAL TRUNCATE can finish cleanly.
        if self._ro is not None:
            self._ro.close()
            self._ro = None

        if self._policy == "autonomous":
            self._eng().erase_source(sid)
        else:
            # ExplicitMaintenance must refuse direct erase_source with MaintenanceError.
            with pytest.raises(MaintenanceError):
                self._eng().erase_source(sid)
            opaque = f"{self._key_seq:032x}"
            self._key_seq += 1
            with self._eng().begin_erasure_maintenance(2000) as handle:
                accepted = handle.queue_physical_erasure(
                    {"kind": "source_all_at_cut", "source_id": sid}, opaque
                )
                assert accepted["outcome"] == "accepted"
                result = handle.complete_physical_erasure(accepted["ticket"])
                assert result["outcome"] == "complete"

        self._live = {k: v for k, v in self._live.items() if v[0] != sid}
        for canary in self._canaries_by_source.pop(sid, []):
            self._erased_canaries.add(canary)

        # Verify 0 completed-erased canary bytes on disk.
        for artifact in (self._db_path, Path(f"{self._db_path}-wal")):
            if artifact.exists():
                raw = artifact.read_bytes()
                for canary in self._erased_canaries:
                    assert canary.encode() not in raw

    @rule()
    def backup_and_status(self) -> None:
        st_obj = self._eng().status()
        assert isinstance(st_obj, EngineStatus)
        wal_path = Path(f"{self._db_path}-wal")
        expected_wal = wal_path.stat().st_size if wal_path.exists() else 0
        assert st_obj.wal_bytes == expected_wal
        assert st_obj.wal_replication_mode == self._mode

        self._backup_seq += 1
        snap = self._tmpdir / f"bak-{self._backup_seq}.sqlite"
        self._eng().backup(str(snap))
        snap_bytes = snap.read_bytes()
        for canary in self._erased_canaries:
            assert canary.encode() not in snap_bytes
        snap.unlink(missing_ok=True)
        Path(f"{snap}.sha256").unlink(missing_ok=True)

    @invariant()
    def check_oracle_equivalence(self) -> None:
        if self._engine is None:
            return
        for lid, (_, expected_body) in self._live.items():
            row = read.get(self._engine, lid)
            assert row is not None and row.body == expected_body
            if self._ro is not None:
                ro_row = read.get(self._ro, lid)
                assert ro_row is not None and ro_row.body == expected_body

    def teardown(self) -> None:
        if self._ro is not None:
            self._ro.close()
            self._ro = None
        if self._engine is not None:
            self._engine.close()
            self._engine = None
        shutil.rmtree(self._tmpdir, ignore_errors=True)


TestStage1LifecycleStateful = Stage1LifecycleMachine.TestCase
TestStage1LifecycleStateful.settings = settings(
    max_examples=_STATEFUL_EXAMPLES,
    stateful_step_count=12,
    deadline=None,
    suppress_health_check=[HealthCheck.too_slow],
)


@settings(
    max_examples=_BOUNDARY_EXAMPLES,
    deadline=None,
    suppress_health_check=[HealthCheck.too_slow],
)
@given(
    t0=st.integers(min_value=1_000_000, max_value=2_000_000_000),
    span=st.integers(min_value=1, max_value=86_400),
    body=st.text(
        alphabet=st.characters(blacklist_categories=("Cs",), blacklist_characters=("\x00", "\x1e")),
        min_size=1,
        max_size=64,
    ),
)
def test_slice56_hypothesis_half_open_validity_window_and_mixed_write(
    t0: int, span: int, body: str
) -> None:
    """Property: half-open [valid_from, valid_until) window semantics and mixed write atomicity."""
    t1 = t0 + span
    with tempfile.TemporaryDirectory(prefix="fathomdb-s56-win-") as tmp:
        db = Path(tmp) / "win.sqlite"
        engine = Engine.open(str(db), scheduler_runtime_threads=1)
        try:
            try:
                engine.write(
                    [
                        {
                            "kind": "doc",
                            "body": body,
                            "source_id": "src-win",
                            "logical_id": "win-node",
                            "valid_from": t0,
                            "valid_until": t1,
                        }
                    ]
                )
            except WriteValidationError:
                assert body.strip() == "", f"unexpected WriteValidationError for non-blank {body!r}"
                return
            assert read.get(engine, "win-node", view=ReadView(valid_as_of=t0 - 1)) is None
            hit_start = read.get(engine, "win-node", view=ReadView(valid_as_of=t0))
            assert hit_start is not None and hit_start.body == body
            hit_end_minus_1 = read.get(engine, "win-node", view=ReadView(valid_as_of=t1 - 1))
            assert hit_end_minus_1 is not None and hit_end_minus_1.body == body
            assert read.get(engine, "win-node", view=ReadView(valid_as_of=t1)) is None

            guard = read.get(
                engine,
                "win-node",
                view=ReadView(
                    valid_as_of=t1,
                    include_superseded=True,
                    include_inactive=True,
                    include_out_of_window=True,
                ),
            )
            assert guard is not None and guard.body == body
        finally:
            engine.close()


@settings(
    max_examples=max(20, _BOUNDARY_EXAMPLES // 2),
    deadline=None,
    suppress_health_check=[HealthCheck.too_slow],
)
@given(bad_mode=st.text(min_size=1, max_size=24).filter(lambda s: s not in {"standard", "external_litestream"}))
def test_slice56_hypothesis_invalid_wal_replication_mode_rejected(bad_mode: str) -> None:
    with tempfile.TemporaryDirectory(prefix="fathomdb-s56-badmode-") as tmp:
        db = Path(tmp) / "bad.sqlite"
        with pytest.raises((ValueError, InvalidArgumentError)):
            Engine.open(str(db), wal_replication_mode=bad_mode)  # type: ignore[arg-type]
        assert not db.exists()
