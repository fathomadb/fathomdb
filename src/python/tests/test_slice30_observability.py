"""Slice 30 (`ADR-0.8.39 #110`) — Python SDK observability, error ergonomics, and resource polish."""

from __future__ import annotations

import logging
import math
import os
import sys
import threading
from pathlib import Path
from typing import Any

from hypothesis import given, settings, strategies as st
import pytest

import fathomdb
from fathomdb import (
    CounterSnapshot,
    Engine,
    EngineConfig,
    ErrorCategory,
    GraphFrontierStats,
    HistogramSnapshot,
    MetricsSnapshot,
    QueryTimings,
    ScopePolicy,
)
from fathomdb.errors import (
    ActuationError,
    ClosingError,
    ConsolidatorError,
    CorruptionError,
    CudaContextLostError,
    CudaPoolExhaustedError,
    CudaPrivateBuildRefusedError,
    DatabaseLockedError,
    DatabaseNotFoundError,
    DependencyClosureError,
    DependencyError,
    DependencyTraceError,
    EmbedDevicePolicyError,
    EmbedderDimensionMismatchError,
    EmbedderError,
    EmbedderIdentityMismatchError,
    EmbedderNotConfiguredError,
    EmbedderRequiredError,
    EngineError,
    ErasureIncompleteError,
    EvidenceError,
    ExtractorError,
    FrozenReadError,
    GraphExpansionError,
    IllegalTransitionError,
    IncompatibleSchemaVersionError,
    InvalidArgumentError,
    InvalidFilterError,
    KindNotVectorIndexedError,
    MaintenanceError,
    MigrationError,
    NotLifecycleAddressableError,
    OpStoreError,
    OverloadedError,
    PageError,
    ProjectionDestructiveError,
    ProjectionError,
    ProjectionGenerationError,
    ProvenanceError,
    ReadOnlyError,
    RerankerDevicePolicyError,
    RuntimeConfigurationError,
    SchedulerError,
    SchemaValidationError,
    ScopeViolationError,
    StorageError,
    VectorEquivalenceMismatchError,
    VectorError,
    VectorVerificationError,
    WriteValidationError,
)


def test_pep561_py_typed_marker_present() -> None:
    pkg_dir = Path(fathomdb.__file__).resolve().parent
    marker = pkg_dir / "py.typed"
    assert marker.is_file(), f"PEP 561 py.typed marker missing at {marker}"


def test_engine_context_manager_and_sequential_idempotent_close(tmp_path: Path) -> None:
    db = str(tmp_path / "ctx.sqlite")
    with Engine.open(db) as engine:
        engine.write(
            [{"kind": "note", "body": "hello context", "source_id": "src:ctx", "logical_id": "l:ctx"}]
        )
        engine.close()
        engine.close()
    # Second __exit__ close on already-closed handle succeeded cleanly.


@pytest.mark.skipif(sys.platform != "linux", reason="Linux /proc/self/fd and task leak check")
def test_engine_context_manager_100_iterations_no_fd_or_thread_leak(tmp_path: Path) -> None:
    def _fd_count() -> int:
        return len(os.listdir("/proc/self/fd"))

    def _thread_count() -> int:
        return len(os.listdir("/proc/self/task"))

    # Warm up one open/write/search/close cycle so one-time runtime threads settle.
    warm_db = str(tmp_path / "warm.sqlite")
    with Engine.open(warm_db) as engine:
        engine.write([{"kind": "note", "body": "warm", "source_id": "src:w", "logical_id": "l:w"}])
        engine.search("warm")

    fds_before = _fd_count()
    threads_before = _thread_count()

    for idx in range(100):
        db = str(tmp_path / f"loop-{idx}.sqlite")
        with Engine.open(db) as engine:
            engine.write(
                [
                    {
                        "kind": "note",
                        "body": f"iter {idx}",
                        "source_id": f"src:{idx}",
                        "logical_id": f"l:{idx}",
                    }
                ]
            )
            engine.search(f"iter {idx}")

    assert _fd_count() - fds_before <= 0
    assert _thread_count() - threads_before == 0


def test_metrics_snapshot_counters_errors_by_code_d01_and_explain_timings(tmp_path: Path) -> None:
    db = str(tmp_path / "obs.sqlite")
    with Engine.open(db) as engine:
        engine.write(
            [
                {
                    "kind": "note",
                    "body": "photonic resonator lattice",
                    "source_id": "src:a",
                    "logical_id": "l:a",
                },
                {
                    "kind": "note",
                    "body": "optical waveguide coupler",
                    "source_id": "src:b",
                    "logical_id": "l:b",
                },
                {
                    "edge": {
                        "kind": "links",
                        "from": "l:a",
                        "to": "l:b",
                        "source_id": "src:e",
                        "logical_id": "l:e",
                    }
                },
            ]
        )
        engine.drain(timeout_s=5)

        plain = engine.search("photonic resonator")
        assert plain.explanation is None

        explained = engine.search("photonic resonator", use_graph_arm=True, explain=True)
        assert explained.explanation is not None
        trace = explained.explanation.trace
        assert isinstance(trace.timings_ms, QueryTimings)
        assert trace.timings_ms.total_tx_ms >= 0.0
        assert isinstance(trace.graph_frontier, GraphFrontierStats)
        assert trace.graph_frontier.seeds_considered >= 1

        # Trigger static zero-echo WriteValidationError.
        sentinel = "SENTINEL_SECRET_VALUE_99"
        with pytest.raises(WriteValidationError) as exc_info:
            engine.write(
                [
                    {
                        "kind": "note",
                        "body": sentinel,
                        "source_id": "src:bad",
                        "logical_id": f"{sentinel}\x1ebad",
                    }
                ]
            )
        err = exc_info.value
        assert err.field == "logical_id"
        assert err.reason == "contains_record_separator"
        assert sentinel not in str(err)
        assert err.category is ErrorCategory.CALLER
        assert err.is_retryable() is False

        snap = engine.counters()
        assert isinstance(snap, CounterSnapshot)
        assert isinstance(snap.errors_by_code, dict)
        assert snap.errors_by_code.get("WriteValidationError", 0) >= 1

        metrics = engine.metrics_snapshot()
        assert isinstance(metrics, MetricsSnapshot)
        assert isinstance(metrics.write_commit, HistogramSnapshot)
        assert len(metrics.write_commit.buckets) == 24
        assert metrics.write_commit.count >= 1
        assert metrics.storage_gauges_available is True
        assert metrics.db_bytes is not None and metrics.db_bytes > 0
        assert metrics.tegra_pool_used_bytes is None
        assert metrics.counters.errors_by_code.get("WriteValidationError", 0) >= 1

        # AC-004c non-perturbation.
        metrics2 = engine.metrics_snapshot()
        assert metrics2.counters == metrics.counters

    # D01 scoped nondisclosure.
    with Engine.open(db, config=EngineConfig(scope_policy=ScopePolicy.single("tenant-a"))) as scoped:
        scoped_metrics = scoped.metrics_snapshot()
        assert scoped_metrics.storage_gauges_available is False
        assert scoped_metrics.db_bytes is None
        assert scoped_metrics.page_count is None
        assert scoped_metrics.projection_lag_rows is None
        assert scoped_metrics.owed_physical_erasures_count is None


def test_all_50_error_classes_category_and_refinements() -> None:
    expected: dict[type[EngineError], ErrorCategory] = {
        OverloadedError: ErrorCategory.CAPACITY,
        CudaPoolExhaustedError: ErrorCategory.CAPACITY,
        DatabaseLockedError: ErrorCategory.TRANSIENT,
        ErasureIncompleteError: ErrorCategory.CALLER,  # absent stage fails closed to Caller
        SchedulerError: ErrorCategory.TRANSIENT,
        RuntimeConfigurationError: ErrorCategory.CALLER,
        KindNotVectorIndexedError: ErrorCategory.CALLER,
        EmbedDevicePolicyError: ErrorCategory.CALLER,
        RerankerDevicePolicyError: ErrorCategory.CALLER,
        EmbedderNotConfiguredError: ErrorCategory.CALLER,
        EmbedderRequiredError: ErrorCategory.CALLER,
        OpStoreError: ErrorCategory.CALLER,
        WriteValidationError: ErrorCategory.CALLER,
        SchemaValidationError: ErrorCategory.CALLER,
        ProvenanceError: ErrorCategory.CALLER,
        DependencyError: ErrorCategory.CALLER,
        DependencyClosureError: ErrorCategory.CALLER,
        ActuationError: ErrorCategory.CALLER,
        DatabaseNotFoundError: ErrorCategory.CALLER,
        EmbedderIdentityMismatchError: ErrorCategory.CALLER,
        EmbedderDimensionMismatchError: ErrorCategory.CALLER,
        InvalidFilterError: ErrorCategory.CALLER,
        FrozenReadError: ErrorCategory.CALLER,
        EvidenceError: ErrorCategory.CALLER,
        PageError: ErrorCategory.CALLER,
        DependencyTraceError: ErrorCategory.CALLER,
        GraphExpansionError: ErrorCategory.CALLER,
        InvalidArgumentError: ErrorCategory.CALLER,
        IllegalTransitionError: ErrorCategory.CALLER,
        NotLifecycleAddressableError: ErrorCategory.CALLER,
        MaintenanceError: ErrorCategory.CALLER,
        ProjectionDestructiveError: ErrorCategory.CALLER,
        ScopeViolationError: ErrorCategory.CALLER,
        ReadOnlyError: ErrorCategory.CALLER,
        EngineError: ErrorCategory.FATAL,
        StorageError: ErrorCategory.FATAL,
        ProjectionError: ErrorCategory.FATAL,
        ProjectionGenerationError: ErrorCategory.FATAL,
        VectorError: ErrorCategory.FATAL,
        EmbedderError: ErrorCategory.FATAL,
        ClosingError: ErrorCategory.FATAL,
        CorruptionError: ErrorCategory.FATAL,
        IncompatibleSchemaVersionError: ErrorCategory.FATAL,
        MigrationError: ErrorCategory.FATAL,
        ExtractorError: ErrorCategory.FATAL,
        ConsolidatorError: ErrorCategory.FATAL,
        VectorEquivalenceMismatchError: ErrorCategory.FATAL,
        VectorVerificationError: ErrorCategory.FATAL,
        CudaContextLostError: ErrorCategory.FATAL,
        CudaPrivateBuildRefusedError: ErrorCategory.FATAL,
    }
    assert len(expected) == 50
    for cls, cat in expected.items():
        inst: Any = cls("msg")
        assert inst.category is cat, f"{cls.__name__}: got {inst.category}, want {cat}"
        assert inst.is_retryable() is (cat in (ErrorCategory.TRANSIENT, ErrorCategory.CAPACITY))

    # Instance refinements.
    assert FrozenReadError("drift", reason="state_drifted", field_path="/c").category is ErrorCategory.TRANSIENT
    assert FrozenReadError("drift", reason="state_drifted", field_path="/c").is_retryable() is True
    assert FrozenReadError("bad", reason="invalid_token", field_path="/t").category is ErrorCategory.CALLER
    assert MaintenanceError("busy", reason="maintenance_busy").category is ErrorCategory.TRANSIENT
    assert MaintenanceError("cap", reason="capacity").category is ErrorCategory.CAPACITY
    assert MaintenanceError("bad", reason="invalid_state").category is ErrorCategory.CALLER
    assert ErasureIncompleteError("wal", stage="wal_checkpoint", detail="b").category is ErrorCategory.TRANSIENT
    assert ErasureIncompleteError("tel", stage="telemetry_redaction", detail="b").category is ErrorCategory.TRANSIENT
    assert ErasureIncompleteError("adm", stage="physical_admission", detail="b").category is ErrorCategory.CALLER


def test_engine_context_manager_propagates_exception_and_closes(tmp_path: Path) -> None:
    db = str(tmp_path / "ctx-exc.sqlite")
    captured: Engine | None = None
    with pytest.raises(RuntimeError, match="boom"):
        with Engine.open(db) as engine:
            captured = engine
            engine.write([{"kind": "note", "body": "exc", "source_id": "src:e", "logical_id": "l:e"}])
            raise RuntimeError("boom")
    assert captured is not None
    with pytest.raises(ClosingError):
        captured.metrics_snapshot()


def test_logging_subscriber_reentry_refuses_close_and_metrics(tmp_path: Path) -> None:
    db = str(tmp_path / "reentry.sqlite")
    reentry_errors: list[Exception] = []
    fired = threading.Event()

    class ReentrantHandler(logging.Handler):
        def __init__(self, eng: Engine) -> None:
            super().__init__()
            self._eng = eng
            self._tried = False

        def emit(self, record: logging.LogRecord) -> None:
            if self._tried:
                return
            self._tried = True
            try:
                for fn in (self._eng.metrics_snapshot, self._eng.close):
                    try:
                        fn()
                    except Exception as exc:  # noqa: BLE001
                        reentry_errors.append(exc)
            finally:
                fired.set()

    logger = logging.getLogger(f"fathomdb.s30.reentry.{tmp_path.name}")
    logger.setLevel(logging.DEBUG)
    with Engine.open(db) as engine:
        handler = ReentrantHandler(engine)
        logger.addHandler(handler)
        try:
            engine.attach_logging_subscriber(logger)
            engine.write([{"kind": "note", "body": "trigger", "source_id": "src:r", "logical_id": "l:r"}])
            engine.drain(timeout_s=5)
            assert fired.wait(timeout=5.0), "ReentrantHandler.emit must fire within 5s"
        finally:
            logger.removeHandler(handler)
    assert len(reentry_errors) == 2, f"expected 2 re-entry errors, got {reentry_errors!r}"
    assert all(isinstance(err, InvalidArgumentError) for err in reentry_errors)


def test_logging_subscriber_drop_on_full_tracks_dropped_events(tmp_path: Path) -> None:
    db = str(tmp_path / "drop-full.sqlite")
    gate = threading.Event()
    entered = threading.Event()
    done = threading.Event()
    delivered = 0

    class BlockingHandler(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:
            nonlocal delivered
            entered.set()
            gate.wait(timeout=5.0)
            delivered += 1
            done.set()

    logger = logging.getLogger(f"fathomdb.s30.drop.{tmp_path.name}")
    logger.setLevel(logging.DEBUG)
    with Engine.open(db) as engine:
        handler = BlockingHandler()
        logger.addHandler(handler)
        try:
            engine.attach_logging_subscriber(logger)
            # Trigger first event so consumer blocks inside emit(), then flood > 4096 events.
            engine.write([{"kind": "note", "body": "seed", "source_id": "src:d", "logical_id": "l:seed"}])
            assert entered.wait(timeout=5.0), "BlockingHandler must enter emit()"
            for idx in range(2_400):
                # Each search emits Started + Finished (2 events -> 4800 > 4096 queue capacity).
                engine.search("seed")
            snap = engine.metrics_snapshot()
            assert snap.dropped_events > 0, "flooding blocked 4096-slot subscriber must record dropped_events"
        finally:
            gate.set()
            logger.removeHandler(handler)
    assert done.wait(timeout=5.0), "BlockingHandler must complete emit()"
    assert delivered > 0


def test_histogram_snapshot_percentile_upper_us_parity_and_edges(tmp_path: Path) -> None:
    # Empty histogram returns None for all quantiles in [0.0, 1.0].
    empty = HistogramSnapshot()
    for p in (0.0, 0.5, 1.0):
        assert empty.percentile_upper_us(p) is None

    # Rust telemetry.rs:644-657 parity ([10, 50, 1000] -> b[0]=1, b[1]=1, b[5]=1).
    rust_buckets = [0] * 24
    rust_buckets[0] = 1
    rust_buckets[1] = 1
    rust_buckets[5] = 1
    rust_snap = HistogramSnapshot(count=3, sum_us=1060, max_us=1000, buckets=tuple(rust_buckets))
    assert rust_snap.percentile_upper_us(0.0) == 32
    assert rust_snap.percentile_upper_us(-0.0) == 32
    assert rust_snap.percentile_upper_us(0.5) == 64
    assert rust_snap.percentile_upper_us(1.0) == 1024

    # Tiny positive subnormal p=5e-324 clamps to target=1 (matches Rust).
    assert rust_snap.percentile_upper_us(5e-324) == 32

    # Out-of-range, non-finite, bool, string/bytes, and huge int p values return None.
    for bad_p in (-0.1, -0.0001, 1.0001, 1.1, 50.0, 100.0, float("nan"), float("inf"), float("-inf")):
        assert rust_snap.percentile_upper_us(bad_p) is None
    assert rust_snap.percentile_upper_us(True) is None
    assert rust_snap.percentile_upper_us(False) is None
    assert rust_snap.percentile_upper_us(10**400) is None
    bad_p_any: Any
    for bad_p_any in ("0.5", b"0.5", bytearray(b"0.5"), None):
        assert rust_snap.percentile_upper_us(bad_p_any) is None

    # Exact bucket boundaries 0..=22.
    for idx in range(23):
        b = [0] * 24
        b[idx] = 1
        start_us = 0 if idx == 0 else (32 << (idx - 1))
        snap = HistogramSnapshot(count=1, sum_us=start_us, max_us=start_us, buckets=tuple(b))
        expected = 32 << idx
        assert snap.percentile_upper_us(0.5) == expected
        assert snap.percentile_upper_us(1.0) == expected
    assert (32 << 22) == 134_217_728

    # Overflow bucket 23: floor dominates when max_us < 134_217_728.
    b_over = (0,) * 23 + (1,)
    over_floor = HistogramSnapshot(count=1, sum_us=10, max_us=10, buckets=b_over)
    assert over_floor.percentile_upper_us(0.5) == 134_217_728
    assert over_floor.percentile_upper_us(1.0) == 134_217_728

    # Overflow bucket 23: max_us dominates when max_us > 134_217_728.
    over_max = HistogramSnapshot(count=1, sum_us=500_000_000, max_us=500_000_000, buckets=b_over)
    assert over_max.percentile_upper_us(0.5) == 500_000_000
    assert over_max.percentile_upper_us(1.0) == 500_000_000

    # Boundary between bucket 22 (134_217_727) and bucket 23 (134_217_728+).
    b_22_23 = (0,) * 22 + (1, 1)
    boundary = HistogramSnapshot(count=2, sum_us=334_217_727, max_us=200_000_000, buckets=b_22_23)
    assert boundary.percentile_upper_us(0.5) == 134_217_728
    assert boundary.percentile_upper_us(1.0) == 200_000_000

    # Inconsistent synthetic snapshot (sum(buckets) < target) falls back to max_us.
    inconsistent = HistogramSnapshot(count=5, sum_us=777, max_us=777, buckets=(1,) + (0,) * 23)
    assert inconsistent.percentile_upper_us(1.0) == 777

    # u64::MAX saturation parity.
    u64_max = (1 << 64) - 1
    max_snap = HistogramSnapshot(count=u64_max, sum_us=u64_max, max_us=u64_max, buckets=(0,) * 23 + (u64_max,))
    assert max_snap.percentile_upper_us(1.0) == u64_max

    # Malformed snapshots return None (negative, overflow, float/nan/inf, bool, bytes, bad length).
    valid_b = (1,) + (0,) * 23
    assert HistogramSnapshot(count=-1, sum_us=0, max_us=0, buckets=valid_b).percentile_upper_us(0.5) is None
    assert HistogramSnapshot(count=10**400, sum_us=10, max_us=10, buckets=valid_b).percentile_upper_us(0.5) is None
    assert HistogramSnapshot(count=1, sum_us=10, max_us=10, buckets=(1,) + (0,) * 22).percentile_upper_us(0.5) is None
    assert HistogramSnapshot(count=1, sum_us=10, max_us=10, buckets=(1,) + (0,) * 24).percentile_upper_us(0.5) is None
    assert HistogramSnapshot(count=1, sum_us=10, max_us=10, buckets=(-1, 2) + (0,) * 22).percentile_upper_us(0.5) is None
    assert HistogramSnapshot(count=1, sum_us=10, max_us=-1, buckets=valid_b).percentile_upper_us(0.5) is None
    bad_any: Any
    for bad_any in (float("nan"), float("inf"), float("-inf"), True, 1.5):
        assert HistogramSnapshot(count=bad_any, sum_us=10, max_us=10, buckets=valid_b).percentile_upper_us(0.5) is None
        assert HistogramSnapshot(count=1, sum_us=10, max_us=bad_any, buckets=valid_b).percentile_upper_us(0.5) is None
        assert (
            HistogramSnapshot(count=1, sum_us=10, max_us=10, buckets=(bad_any,) + (0,) * 23).percentile_upper_us(0.5)
            is None
        )
    for bad_buckets in (bytes(24), bytearray(24)):
        bad_b_any: Any = bad_buckets
        assert HistogramSnapshot(count=1, sum_us=10, max_us=10, buckets=bad_b_any).percentile_upper_us(0.5) is None

    # Live real-DB snapshot monotonicity and bounds.
    db = str(tmp_path / "hist-live.sqlite")
    with Engine.open(db, use_default_embedder=False) as engine:
        engine.write([{"kind": "note", "body": "hist", "source_id": "src:h", "logical_id": "l:h"}])
        hist = engine.metrics_snapshot().write_commit
        vals = [hist.percentile_upper_us(p) for p in (0.0, 0.5, 0.99, 1.0)]
        assert all(isinstance(v, int) for v in vals)
        int_vals = [v for v in vals if v is not None]
        assert int_vals == sorted(int_vals)
        assert int_vals[0] >= 32
        assert int_vals[-1] <= max(hist.max_us, 134_217_728)


@settings(max_examples=120, deadline=None)
@given(
    buckets=st.lists(st.integers(min_value=0, max_value=10_000), min_size=24, max_size=24).filter(
        lambda bs: sum(bs) > 0
    ),
    max_us=st.integers(min_value=0, max_value=10**12),
    p_a=st.floats(min_value=0.0, max_value=1.0, allow_nan=False, allow_infinity=False),
    p_b=st.floats(min_value=0.0, max_value=1.0, allow_nan=False, allow_infinity=False),
)
def test_histogram_snapshot_percentile_upper_us_property(
    buckets: list[int], max_us: int, p_a: float, p_b: float
) -> None:
    p1, p2 = (p_a, p_b) if p_a <= p_b else (p_b, p_a)
    count = sum(buckets)
    snap = HistogramSnapshot(count=count, sum_us=max_us, max_us=max_us, buckets=tuple(buckets))
    q1 = snap.percentile_upper_us(p1)
    q2 = snap.percentile_upper_us(p2)
    assert q1 is not None and q2 is not None
    assert q1 <= q2

    # Reference formula verification.
    for p, got in ((p1, q1), (p2, q2)):
        target = 1 if p <= 0.0 else min(max(math.ceil(p * float(count)), 1), count)
        cum = 0
        expected = max_us
        for idx, b in enumerate(buckets):
            cum += b
            if cum >= target:
                expected = max(max_us, 134_217_728) if idx == 23 else (32 << idx)
                break
        assert got == expected
