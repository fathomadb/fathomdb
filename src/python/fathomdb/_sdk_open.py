"""Private open operations for the Python Engine facade."""

from __future__ import annotations

import math
from typing import TYPE_CHECKING, Any, Literal, NoReturn, cast

from fathomdb.config import EngineConfig, QueryStopWords, ScopePolicy
from fathomdb.errors import (
    FrozenReadError,
)
from fathomdb.types import (
    CudaAllocatorReport,
    CudaDeviceInfo,
    CudaLibraryReport,
    CudaVisibleDevice,
    DeviceResolution,
    EffectiveEmbedDevice,
    EmbedderIdentity,
    FrozenReadContextV1,
    GpuAllocationWitness,
    GpuAllocationMeasurement,
    GpuGlobalFreeMeasurement,
    GpuPrivatePoolUsedMeasurement,
    MigrationStepReport,
    OpenReport,
    ReadContextV1,
    ReadView,
    SearchFilter,
)

if TYPE_CHECKING:
    from fathomdb.engine import Engine


_KWARG_FIELDS = {
    "physical_erasure_policy",
    "vector_retention",
    "sync_mode",
    "wal_replication_mode",
    "embedder_pool_size",
    "scheduler_runtime_threads",
    "provenance_row_cap",
    "embedder_call_timeout_ms",
    "slow_threshold_ms",
    "cuda_pool",
    "cuda_pool_max_size",
    "cuda_pool_release_threshold",
    "query_stop_words",
    "scope_policy",
}


_ENGINE_CONFIG_RANGES = {
    "embedder_pool_size": (1, 64),
    "scheduler_runtime_threads": (1, 64),
    "provenance_row_cap": (0, 2**53 - 1),
    "embedder_call_timeout_ms": (1, 2**32 - 1),
    "slow_threshold_ms": (0, 2**53 - 1),
    "cuda_pool_max_size": (32 << 20, 2**64 - 1),
}

_ENGINE_CONFIG_CHOICES = {
    "physical_erasure_policy": ("autonomous", "explicit_maintenance"),
    "vector_retention": ("all_revisions", "active_only"),
    "sync_mode": ("normal", "full"),
    "wal_replication_mode": ("standard", "external_litestream"),
    "cuda_pool": ("auto", "on", "off"),
    "cuda_pool_release_threshold": ("0", "max"),
}


def _native_engine_config(config: EngineConfig) -> dict[str, Any]:
    if not isinstance(config, EngineConfig):
        raise TypeError("config must be an EngineConfig")
    native: dict[str, Any] = {}
    for name, (minimum, maximum) in _ENGINE_CONFIG_RANGES.items():
        value = getattr(config, name)
        if value is not None:
            if isinstance(value, bool) or not isinstance(value, int):
                raise TypeError(f"{name} must be an integer")
            if not minimum <= value <= maximum:
                raise ValueError(f"{name} must be in {minimum}..={maximum}")
        native[name] = value
    for name, choices in _ENGINE_CONFIG_CHOICES.items():
        choice = getattr(config, name)
        if choice is not None and choice not in choices:
            raise ValueError(f"{name} must be one of {', '.join(choices)}; got {choice!r}")
        native[name] = choice
    native["query_stop_words"] = _native_query_stop_words(config.query_stop_words)
    native["scope_policy"] = _native_scope_policy(config.scope_policy)
    return native


def _native_scope_policy(setting: object) -> dict[str, Any] | None:
    if setting is None:
        return None
    if not isinstance(setting, ScopePolicy):
        raise TypeError("scope_policy must be a ScopePolicy")
    if not isinstance(setting.scoped, bool):
        raise TypeError("scope_policy.scoped must be a bool")
    if isinstance(setting.read_scopes, (str, bytes)) or not isinstance(
        setting.read_scopes, (tuple, list)
    ):
        raise TypeError("scope_policy.read_scopes must be a sequence of str, not a str")
    if not all(isinstance(scope, str) for scope in setting.read_scopes):
        raise TypeError("scope_policy.read_scopes must hold only str")
    if setting.write_scope is not None and not isinstance(setting.write_scope, str):
        raise TypeError("scope_policy.write_scope must be a str or None")
    read_scopes = list(setting.read_scopes)
    if not setting.scoped:
        if read_scopes or setting.write_scope is not None:
            raise ValueError("unscoped ScopePolicy cannot carry read_scopes or write_scope")
        return {"mode": "unscoped", "read_scopes": [], "write_scope": None}
    return {
        "mode": "scoped",
        "read_scopes": read_scopes,
        "write_scope": setting.write_scope,
    }


def _native_query_stop_words(setting: object) -> dict[str, Any] | None:
    # Shape checks only; the engine validates the words themselves.
    if setting is None:
        return None
    if not isinstance(setting, QueryStopWords):
        raise TypeError("query_stop_words must be a QueryStopWords")
    if setting.base not in ("fathomdb", "none"):
        raise ValueError(f"query_stop_words.base must be fathomdb or none; got {setting.base!r}")
    lists: dict[str, list[str]] = {}
    for name in ("extra", "keep"):
        words = getattr(setting, name)
        if isinstance(words, str) or not isinstance(words, (tuple, list)):
            raise TypeError(f"query_stop_words.{name} must be a sequence of str, not a str")
        if not all(isinstance(word, str) for word in words):
            raise TypeError(f"query_stop_words.{name} must hold only str")
        lists[name] = list(words)
    return {"base": setting.base, "extra": lists["extra"], "keep": lists["keep"]}


def _frozen_trace_error(reason: str, path: str) -> NoReturn:
    raise FrozenReadError(f"{reason} at {path}", reason=reason, field_path=path)


def _validate_frozen_trace_keys(value: Any, allowed: set[str], path: str) -> None:
    unknown = sorted(set(vars(value)) - allowed)
    if unknown:
        escaped = unknown[0].replace("~", "~0").replace("/", "~1")
        _frozen_trace_error("context_invalid", f"{path}/{escaped}")


def _validate_frozen_trace_context(value: Any) -> FrozenReadContextV1:
    if not isinstance(value, FrozenReadContextV1):
        _frozen_trace_error("context_invalid", "/context")
    _validate_frozen_trace_keys(
        value,
        {"schema_version", "effective_valid_at", "context", "token"},
        "/context",
    )
    if (
        not isinstance(value.schema_version, int)
        or isinstance(value.schema_version, bool)
        or value.schema_version != 1
    ):
        _frozen_trace_error("unsupported_schema_version", "/context/schemaVersion")
    if (
        not isinstance(value.effective_valid_at, int)
        or isinstance(value.effective_valid_at, bool)
        or not -(2**63) <= value.effective_valid_at < 2**63
    ):
        _frozen_trace_error("context_invalid", "/context/effectiveValidAt")
    if not isinstance(value.token, str):
        _frozen_trace_error("token_malformed", "/context/token")
    if len(value.token.encode("utf-8")) > 1024:
        _frozen_trace_error("token_too_large", "/context/token")
    context = value.context
    if not isinstance(context, ReadContextV1):
        _frozen_trace_error("context_invalid", "/context/context")
    _validate_frozen_trace_keys(
        context,
        {"schema_version", "view", "eligibility"},
        "/context/context",
    )
    if (
        not isinstance(context.schema_version, int)
        or isinstance(context.schema_version, bool)
        or context.schema_version != 1
    ):
        _frozen_trace_error("unsupported_schema_version", "/context/context/schemaVersion")
    view = context.view
    if not isinstance(view, ReadView):
        _frozen_trace_error("context_invalid", "/context/context/view")
    _validate_frozen_trace_keys(
        view,
        {
            "include_superseded",
            "include_inactive",
            "include_out_of_window",
            "valid_as_of",
        },
        "/context/context/view",
    )
    for name, path in (
        ("include_superseded", "includeSuperseded"),
        ("include_inactive", "includeInactive"),
        ("include_out_of_window", "includeOutOfWindow"),
    ):
        if not isinstance(getattr(view, name, None), bool):
            _frozen_trace_error("context_invalid", f"/context/context/view/{path}")
    if view.valid_as_of is not None and (
        not isinstance(view.valid_as_of, int)
        or isinstance(view.valid_as_of, bool)
        or not -(2**63) <= view.valid_as_of < 2**63
    ):
        _frozen_trace_error("context_invalid", "/context/context/view/validAsOf")
    eligibility = context.eligibility
    if not isinstance(eligibility, SearchFilter):
        _frozen_trace_error("context_invalid", "/context/context/eligibility")
    _validate_frozen_trace_keys(
        eligibility,
        {"source_type", "kind", "created_after", "status", "attributes", "property_predicates"},
        "/context/context/eligibility",
    )
    for name, path in (
        ("source_type", "sourceType"),
        ("kind", "kind"),
        ("status", "status"),
    ):
        candidate = getattr(eligibility, name, None)
        if candidate is not None and not isinstance(candidate, str):
            _frozen_trace_error("context_invalid", f"/context/context/eligibility/{path}")
    if eligibility.created_after is not None and (
        not isinstance(eligibility.created_after, int)
        or isinstance(eligibility.created_after, bool)
        or not -(2**63) <= eligibility.created_after < 2**63
    ):
        _frozen_trace_error("context_invalid", "/context/context/eligibility/createdAfter")
    attributes = eligibility.attributes
    if not isinstance(attributes, (list, tuple)):
        _frozen_trace_error("context_invalid", "/context/context/eligibility/attributes")
    if len(attributes) > 64:
        _frozen_trace_error("context_invalid", "/context/context/eligibility/attributes")
    for index, pair in enumerate(attributes):
        if (
            not isinstance(pair, (list, tuple))
            or len(pair) != 2
            or not all(isinstance(item, str) for item in pair)
        ):
            _frozen_trace_error(
                "context_invalid",
                f"/context/context/eligibility/attributes/{index}",
            )
    property_predicates = getattr(eligibility, "property_predicates", ())
    if not isinstance(property_predicates, (list, tuple)):
        _frozen_trace_error("context_invalid", "/context/context/eligibility/propertyPredicates")

    def _scalar_tag(val: Any) -> int | None:
        if isinstance(val, bool):
            return 4
        if isinstance(val, int):
            return 2 if -(2**63) <= val < 2**63 else None
        if isinstance(val, float):
            return 3 if math.isfinite(val) else None
        if isinstance(val, str):
            if "\0" in val or "\x1e" in val:
                return None
            return 1
        return None

    total_terms = 0
    total_binds = 0

    def _check_closed_dict(pred: Any, allowed: set[str], path: str) -> None:
        if isinstance(pred, dict):
            extras = sorted((k for k in pred if not isinstance(k, str) or k not in allowed), key=str)
            if extras:
                escaped = str(extras[0]).replace("~", "~0").replace("/", "~1")
                _frozen_trace_error("context_invalid", f"{path}/{escaped}")

    def _validate_pred(pred: Any, depth: int, path: str) -> None:
        nonlocal total_terms, total_binds
        op = pred.get("op") if isinstance(pred, dict) else getattr(pred, "op", None)
        if op in ("and", "or"):
            _check_closed_dict(pred, {"op", "predicates"}, path)
            next_depth = depth + 1
            if next_depth > 2:
                _frozen_trace_error("context_invalid", path)
            children = (
                pred.get("predicates") if isinstance(pred, dict) else getattr(pred, "predicates", None)
            )
            if not isinstance(children, (list, tuple)) or not 1 <= len(children) <= 8:
                _frozen_trace_error("context_invalid", f"{path}/predicates")
            for idx, child in enumerate(children):
                _validate_pred(child, next_depth, f"{path}/predicates/{idx}")
            return
        if op == "in":
            _check_closed_dict(pred, {"key", "op", "values"}, path)
            total_terms += 1
            if total_terms > 64:
                _frozen_trace_error("context_invalid", "/context/context/eligibility/propertyPredicates")
            key = pred.get("key") if isinstance(pred, dict) else getattr(pred, "key", None)
            vals = pred.get("values") if isinstance(pred, dict) else getattr(pred, "values", None)
            if not isinstance(key, str) or not key or "\0" in key or "\x1e" in key:
                _frozen_trace_error("context_invalid", f"{path}/key")
            if not isinstance(vals, (list, tuple)) or not 1 <= len(vals) <= 64:
                _frozen_trace_error("context_invalid", f"{path}/values")
            total_binds += len(vals)
            if total_binds > 512:
                _frozen_trace_error("context_invalid", "/context/context/eligibility/propertyPredicates")
            first_tag = _scalar_tag(vals[0])
            if first_tag is None:
                _frozen_trace_error("context_invalid", f"{path}/values/0")
            for idx, v in enumerate(vals):
                if _scalar_tag(v) != first_tag:
                    _frozen_trace_error("context_invalid", f"{path}/values/{idx}")
            return
        if op in ("eq", "ne", "lt", "lte", "gt", "gte"):
            _check_closed_dict(pred, {"key", "op", "value"}, path)
            total_terms += 1
            total_binds += 1
            if total_terms > 64 or total_binds > 512:
                _frozen_trace_error("context_invalid", "/context/context/eligibility/propertyPredicates")
            key = pred.get("key") if isinstance(pred, dict) else getattr(pred, "key", None)
            val = pred.get("value") if isinstance(pred, dict) else getattr(pred, "value", None)
            if not isinstance(key, str) or not key or "\0" in key or "\x1e" in key:
                _frozen_trace_error("context_invalid", f"{path}/key")
            if _scalar_tag(val) is None:
                _frozen_trace_error("context_invalid", f"{path}/value")
            if isinstance(val, bool) and op in ("lt", "lte", "gt", "gte"):
                _frozen_trace_error("context_invalid", f"{path}/op")
            return
        _frozen_trace_error("context_invalid", path)

    for index, pred in enumerate(property_predicates):
        _validate_pred(pred, 0, f"/context/context/eligibility/propertyPredicates/{index}")
    return value


def _map_gpu_allocation_measurement(native: Any) -> GpuAllocationMeasurement:
    if native.kind == "global_free":
        return GpuGlobalFreeMeasurement(
            kind="global_free",
            control_allocation_request_bytes=native.control_allocation_request_bytes,
            control_block_count=native.control_block_count,
            control_free_before_bytes=native.control_free_before_bytes,
            control_free_after_bytes=native.control_free_after_bytes,
            control_delta_bytes=native.control_delta_bytes,
            sole_gpu_consumer_precondition=native.sole_gpu_consumer_precondition,
        )
    elif native.kind == "private_pool_used":
        return GpuPrivatePoolUsedMeasurement(
            kind="private_pool_used",
            context_id=native.context_id,
            pool_identity=native.pool_identity,
            used_before_bytes=native.used_before_bytes,
            used_after_bytes=native.used_after_bytes,
            delta_bytes=native.delta_bytes,
            control_request_bytes=native.control_request_bytes,
            control_before_bytes=native.control_before_bytes,
            control_live_bytes=native.control_live_bytes,
            control_released_bytes=native.control_released_bytes,
            pool_exclusivity_precondition=native.pool_exclusivity_precondition,
        )
    raise ValueError(f"invalid native GPU allocation measurement kind: {native.kind!r}")


def _map_gpu_allocation_witness(native: Any) -> GpuAllocationWitness:
    """Map common identity and the exact tagged native observations losslessly."""
    return GpuAllocationWitness(
        schema=native.schema,
        process_id=native.process_id,
        device_integrated=native.device_integrated,
        device_ordinal_requested=native.device_ordinal_requested,
        device_ordinal_actual=native.device_ordinal_actual,
        device_uuid=native.device_uuid,
        device_name=native.device_name,
        compute_capability=native.compute_capability,
        free_before_bytes=native.free_before_bytes,
        free_after_bytes=native.free_after_bytes,
        total_bytes=native.total_bytes,
        delta_bytes=native.delta_bytes,
        delta_floor_bytes=native.delta_floor_bytes,
        embedded_vector_dim=native.embedded_vector_dim,
        measurement=_map_gpu_allocation_measurement(native.measurement),
    )

def _map_cuda_device_info(native: Any) -> CudaDeviceInfo:
    allocator = native.cuda_allocator
    return CudaDeviceInfo(
        ordinal=native.ordinal,
        uuid=native.uuid,
        name=native.name,
        driver_version=native.driver_version,
        compute_capability=native.compute_capability,
        cuda_toolkit_version=native.cuda_toolkit_version,
        cuda_allocator=(
            None
            if allocator is None
            else CudaAllocatorReport(
                path=allocator.path,
                reason=allocator.reason,
                pool_max_size_bytes=allocator.pool_max_size_bytes,
                release_threshold=allocator.release_threshold,
                module_load_init=allocator.module_load_init,
                pool_mode=allocator.pool_mode,
                pool_mode_source=allocator.pool_mode_source,
                pool_max_size_source=allocator.pool_max_size_source,
                pool_release_threshold_source=allocator.pool_release_threshold_source,
            )
        ),
        cuda_libraries=tuple(
            CudaLibraryReport(
                library=report.library,
                opened_as=report.opened_as,
                path=report.path,
                version=report.version,
                built_major=report.built_major,
            )
            for report in getattr(native, "cuda_libraries", ())
        ),
    )


def _require_open_report_bool(native: Any, attr: str) -> bool:
    value = getattr(native, attr)
    if not isinstance(value, bool):
        raise TypeError(f"OpenReport.{attr} must be a bool, got {type(value).__name__!r}")
    return value


def _map_open_report(native: Any) -> OpenReport:
    """Map one native open-time snapshot into the public Python contract."""

    device_resolution = native.embedder_device_resolution
    reranker_device_resolution = native.reranker_device_resolution
    gpu_allocation_witness = native.embedder_gpu_allocation_witness
    return OpenReport(
        schema_version_before=native.schema_version_before,
        schema_version_after=native.schema_version_after,
        migration_steps=[
            MigrationStepReport(
                step_id=step.step_id,
                duration_ms=step.duration_ms,
                failed=step.failed,
            )
            for step in native.migration_steps
        ],
        embedder_warmup_ms=native.embedder_warmup_ms,
        query_backend=native.query_backend,
        default_embedder=EmbedderIdentity(
            name=native.default_embedder.name,
            revision=native.default_embedder.revision,
            dimension=native.default_embedder.dimension,
        ),
        embedder_download_ms=native.embedder_download_ms,
        embedder_events=list(native.embedder_events),
        embedder_mean_centering_required=native.embedder_mean_centering_required,
        embedder_mean_vec_pinned=native.embedder_mean_vec_pinned,
        embedder_device_resolution=(
            None
            if device_resolution is None
            else DeviceResolution(
                requested_policy=device_resolution.requested_policy,
                cuda_compiled=device_resolution.cuda_compiled,
                effective_device=EffectiveEmbedDevice(
                    kind=cast(Literal["cpu", "cuda"], device_resolution.effective_device.kind),
                    cuda_device=(
                        None
                        if device_resolution.effective_device.cuda_device is None
                        else _map_cuda_device_info(device_resolution.effective_device.cuda_device)
                    ),
                ),
                visible_cuda_devices=tuple(
                    CudaVisibleDevice(
                        visible_ordinal=device.visible_ordinal,
                        uuid=device.uuid,
                        name=device.name,
                        compute_capability=device.compute_capability,
                    )
                    for device in device_resolution.visible_cuda_devices
                ),
                selected_cuda_uuid=device_resolution.selected_cuda_uuid,
                reason=device_resolution.reason,
            )
        ),
        reranker_device_resolution=(
            None
            if reranker_device_resolution is None
            else DeviceResolution(
                requested_policy=reranker_device_resolution.requested_policy,
                cuda_compiled=reranker_device_resolution.cuda_compiled,
                effective_device=EffectiveEmbedDevice(
                    kind=cast(
                        Literal["cpu", "cuda"],
                        reranker_device_resolution.effective_device.kind,
                    ),
                    cuda_device=(
                        None
                        if reranker_device_resolution.effective_device.cuda_device is None
                        else _map_cuda_device_info(
                            reranker_device_resolution.effective_device.cuda_device
                        )
                    ),
                ),
                visible_cuda_devices=tuple(
                    CudaVisibleDevice(
                        visible_ordinal=device.visible_ordinal,
                        uuid=device.uuid,
                        name=device.name,
                        compute_capability=device.compute_capability,
                    )
                    for device in reranker_device_resolution.visible_cuda_devices
                ),
                selected_cuda_uuid=reranker_device_resolution.selected_cuda_uuid,
                reason=reranker_device_resolution.reason,
            )
        ),
        embedder_gpu_allocation_witness=(
            None
            if gpu_allocation_witness is None
            else _map_gpu_allocation_witness(gpu_allocation_witness)
        ),
        stop_words_sha256=getattr(native, "stop_words_sha256", ""),
        reranker_compiled=_require_open_report_bool(native, "reranker_compiled"),
        cuda_compiled=_require_open_report_bool(native, "cuda_compiled"),
        rerank_available=_require_open_report_bool(native, "rerank_available"),
    )


def open_report(self: Engine) -> OpenReport:

    return _map_open_report(self._native.open_report())
