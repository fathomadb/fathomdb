"""Private instrumentation operations for the Python Engine facade."""

from __future__ import annotations

import logging
from typing import TYPE_CHECKING

from fathomdb._sdk_search import _validate_id_list
from fathomdb.types import (
    CounterSnapshot,
    EngineStatus,
    HistogramSnapshot,
    MetricsSnapshot,
)

if TYPE_CHECKING:
    from fathomdb.engine import Engine


def enable_telemetry(self: Engine, sink_path: str) -> None:
    if not isinstance(sink_path, str):
        raise TypeError(f"sink_path must be a str, got {type(sink_path).__name__!r}")
    self._native.enable_telemetry(sink_path)


def last_telemetry_query_id(self: Engine) -> str | None:
    return self._native.last_telemetry_query_id()


def record_feedback(
    self: Engine,
    query_id: str,
    relevant_ids: list[int],
    irrelevant_ids: list[int],
    label_source: str,
) -> None:
    if not isinstance(query_id, str):
        raise TypeError(f"query_id must be a str, got {type(query_id).__name__!r}")
    if not isinstance(label_source, str):
        raise TypeError(f"label_source must be a str, got {type(label_source).__name__!r}")
    relevant = _validate_id_list("relevant_ids", relevant_ids)
    irrelevant = _validate_id_list("irrelevant_ids", irrelevant_ids)
    self._native.record_feedback(query_id, relevant, irrelevant, label_source)


def _map_counter_snapshot(snap: object) -> CounterSnapshot:
    return CounterSnapshot(
        queries=getattr(snap, "queries"),
        writes=getattr(snap, "writes"),
        write_rows=getattr(snap, "write_rows"),
        admin_ops=getattr(snap, "admin_ops"),
        cache_hit=getattr(snap, "cache_hit"),
        cache_miss=getattr(snap, "cache_miss"),
        errors_by_code=dict(getattr(snap, "errors_by_code", {}) or {}),
    )


def _map_histogram_snapshot(raw: object) -> HistogramSnapshot:
    return HistogramSnapshot(
        count=int(getattr(raw, "count")),
        sum_us=int(getattr(raw, "sum_us")),
        max_us=int(getattr(raw, "max_us")),
        buckets=tuple(int(v) for v in getattr(raw, "buckets")),
    )


def _map_engine_status(raw: object) -> EngineStatus:
    return EngineStatus(
        wal_bytes=getattr(raw, "wal_bytes"),
        wal_exists=getattr(raw, "wal_exists"),
        wal_warning_threshold_bytes=getattr(raw, "wal_warning_threshold_bytes"),
        wal_growth_warning=getattr(raw, "wal_growth_warning"),
        wal_replication_mode=getattr(raw, "wal_replication_mode"),
        is_readonly=getattr(raw, "is_readonly"),
    )


def counters(self: Engine) -> CounterSnapshot:
    return _map_counter_snapshot(self._native.counters())


def status(self: Engine) -> EngineStatus:
    return _map_engine_status(self._native.status())


def metrics_snapshot(self: Engine) -> MetricsSnapshot:
    raw = self._native.metrics_snapshot()
    return MetricsSnapshot(
        status=_map_engine_status(raw.status),
        counters=_map_counter_snapshot(raw.counters),
        degradations_by_reason=dict(raw.degradations_by_reason),
        soft_fallback_count=raw.soft_fallback_count,
        rerank_fallback_count=raw.rerank_fallback_count,
        frozen_read_state_drifted_count=raw.frozen_read_state_drifted_count,
        projection_lag_rows=raw.projection_lag_rows,
        projection_queue_depth=raw.projection_queue_depth,
        projection_commit_failures=raw.projection_commit_failures,
        embed_dispatch_queue_depth=raw.embed_dispatch_queue_depth,
        embed_dispatch_active=raw.embed_dispatch_active,
        overloaded_rejections=raw.overloaded_rejections,
        storage_gauges_available=raw.storage_gauges_available,
        db_bytes=raw.db_bytes,
        page_count=raw.page_count,
        freelist_count=raw.freelist_count,
        page_size=raw.page_size,
        fragmentation_ratio=raw.fragmentation_ratio,
        wal_checkpoint_busy_count=raw.wal_checkpoint_busy_count,
        incremental_vacuum_pages_reclaimed=raw.incremental_vacuum_pages_reclaimed,
        reader_pool_busy_count=raw.reader_pool_busy_count,
        dropped_events=raw.dropped_events,
        write_commit=_map_histogram_snapshot(raw.write_commit),
        writer_lock_wait=_map_histogram_snapshot(raw.writer_lock_wait),
        embed_dispatch_wait=_map_histogram_snapshot(raw.embed_dispatch_wait),
        reader_pool_wait=_map_histogram_snapshot(raw.reader_pool_wait),
        mean_device=raw.mean_device,
        cls_device=raw.cls_device,
        reranker_device=raw.reranker_device,
        models_loaded_bitmap=raw.models_loaded_bitmap,
        release_models_calls=raw.release_models_calls,
        release_models_busy_rejections=raw.release_models_busy_rejections,
        tegra_pool_used_bytes=raw.tegra_pool_used_bytes,
        tegra_pool_reserved_bytes=raw.tegra_pool_reserved_bytes,
        cuda_pool_exhausted_count=raw.cuda_pool_exhausted_count,
        cuda_context_lost_count=raw.cuda_context_lost_count,
        owed_physical_erasures_count=raw.owed_physical_erasures_count,
        erasure_incomplete_by_stage=dict(raw.erasure_incomplete_by_stage),
        actuation_idempotent_replay_count=raw.actuation_idempotent_replay_count,
    )


def set_profiling(self: Engine, *, enabled: bool) -> None:
    self._native.set_profiling(enabled)


def set_slow_threshold_ms(self: Engine, *, value: int) -> None:
    self._native.set_slow_threshold_ms(value)


def attach_logging_subscriber(
    self: Engine,
    logger: logging.Logger,
) -> None:

    self._native.attach_logging_subscriber(logger)
