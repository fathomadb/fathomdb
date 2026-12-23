"""Single-rooted exception hierarchy for the FathomDB Python SDK.

Layout owned by `dev/design/errors.md` § Binding-facing class matrix and
`dev/design/bindings.md` § 3. Concrete leaf classes are created by the
PyO3 binding (`fathomdb._fathomdb`); they inherit from `EngineError`
which inherits from Python `Exception`. Typed payload attributes
(`holder_pid`, `kind`, `stage`, `recovery_hint_code`, `doc_anchor`,
`stored`, `supplied`, `stored_name`, `stored_revision`, `supplied_name`,
`supplied_revision`, `reason`, `requested_mode`, `effective_mode`,
`sqlite_code`, and the CUDA pool payloads `ordinal`, `max_size_bytes`,
`message`, `recorded_context_id`, `current_context_id`, `driver_error`,
`operation`) are set by the binding's
`engine_error_to_py` / `engine_open_error_to_py` translators on raise.

For Python-only construction with typed kwargs (used by binding tests),
`_install_typed_init` layers a keyword-only `__init__` onto each
PyO3-created class that stores the documented payload fields as
instance attributes.
"""

from __future__ import annotations

from enum import Enum

from fathomdb._fathomdb import (
    ClosingError as _ClosingError,
)
from fathomdb._fathomdb import (
    CorruptionError as _CorruptionError,
)
from fathomdb._fathomdb import RuntimeConfigurationError as _RuntimeConfigurationError
from fathomdb._fathomdb import (
    DatabaseLockedError as _DatabaseLockedError,
    DatabaseNotFoundError as _DatabaseNotFoundError,
)
from fathomdb._fathomdb import (
    EmbedderDimensionMismatchError as _EmbedderDimensionMismatchError,
)
from fathomdb._fathomdb import (
    EmbedderError as _EmbedderError,
)
from fathomdb._fathomdb import (
    EmbedDevicePolicyError as _EmbedDevicePolicyError,
)
from fathomdb._fathomdb import (
    RerankerDevicePolicyError as _RerankerDevicePolicyError,
)
from fathomdb._fathomdb import (
    EmbedderNotConfiguredError as _EmbedderNotConfiguredError,
)
from fathomdb._fathomdb import CudaContextLostError as _CudaContextLostError
from fathomdb._fathomdb import CudaPoolExhaustedError as _CudaPoolExhaustedError
from fathomdb._fathomdb import (
    CudaPrivateBuildRefusedError as _CudaPrivateBuildRefusedError,
)
from fathomdb._fathomdb import EmbedderRequiredError as _EmbedderRequiredError
from fathomdb._fathomdb import (
    EmbedderIdentityMismatchError as _EmbedderIdentityMismatchError,
)
from fathomdb._fathomdb import (
    EngineError as _EngineError,
)
from fathomdb._fathomdb import (
    IncompatibleSchemaVersionError as _IncompatibleSchemaVersionError,
)
from fathomdb._fathomdb import (
    MigrationError as _MigrationError,
)
from fathomdb._fathomdb import (
    OpStoreError as _OpStoreError,
)
from fathomdb._fathomdb import (
    OverloadedError as _OverloadedError,
)
from fathomdb._fathomdb import (
    ProjectionError as _ProjectionError,
)
from fathomdb._fathomdb import ProjectionGenerationError as _ProjectionGenerationError
from fathomdb._fathomdb import ProvenanceError as _ProvenanceError
from fathomdb._fathomdb import DependencyError as _DependencyError
from fathomdb._fathomdb import DependencyClosureError as _DependencyClosureError
from fathomdb._fathomdb import DependencyTraceError as _DependencyTraceError
from fathomdb._fathomdb import ActuationError as _ActuationError
from fathomdb._fathomdb import (
    SchedulerError as _SchedulerError,
)
from fathomdb._fathomdb import (
    SchemaValidationError as _SchemaValidationError,
)
from fathomdb._fathomdb import (
    StorageError as _StorageError,
)
from fathomdb._fathomdb import (
    KindNotVectorIndexedError as _KindNotVectorIndexedError,
)
from fathomdb._fathomdb import (
    VectorError as _VectorError,
)
from fathomdb._fathomdb import (
    WriteValidationError as _WriteValidationError,
)
from fathomdb._fathomdb import (
    ExtractorError as _ExtractorError,
)
from fathomdb._fathomdb import (
    ConsolidatorError as _ConsolidatorError,
)
from fathomdb._fathomdb import (
    InvalidFilterError as _InvalidFilterError,
)
from fathomdb._fathomdb import (
    InvalidArgumentError as _InvalidArgumentError,
)
from fathomdb._fathomdb import (
    VectorEquivalenceMismatchError as _VectorEquivalenceMismatchError,
    VectorVerificationError as _VectorVerificationError,
)
from fathomdb._fathomdb import (
    IllegalTransitionError as _IllegalTransitionError,
)
from fathomdb._fathomdb import (
    NotLifecycleAddressableError as _NotLifecycleAddressableError,
)
from fathomdb._fathomdb import (
    ErasureIncompleteError as _ErasureIncompleteError,
    MaintenanceError as _MaintenanceError,
)
from fathomdb._fathomdb import (
    ProjectionDestructiveError as _ProjectionDestructiveError,
)
from fathomdb._fathomdb import FrozenReadError as _FrozenReadError
from fathomdb._fathomdb import EvidenceError as _EvidenceError
from fathomdb._fathomdb import PageError as _PageError
from fathomdb._fathomdb import GraphExpansionError as _GraphExpansionError
from fathomdb._fathomdb import ScopeViolationError as _ScopeViolationError
from fathomdb._fathomdb import ReadOnlyError as _ReadOnlyError

EngineError = _EngineError
StorageError = _StorageError
ProjectionError = _ProjectionError
ProjectionGenerationError = _ProjectionGenerationError
ProvenanceError = _ProvenanceError
DependencyError = _DependencyError
DependencyClosureError = _DependencyClosureError
ActuationError = _ActuationError
VectorError = _VectorError
EmbedderError = _EmbedderError
EmbedDevicePolicyError = _EmbedDevicePolicyError
RerankerDevicePolicyError = _RerankerDevicePolicyError
EmbedderNotConfiguredError = _EmbedderNotConfiguredError
EmbedderRequiredError = _EmbedderRequiredError
# 0.8.28 Slice 30 (R30-04) — CUDA private-memory-pool failures, under
# EmbedderError. Context ids are Python ints (64-bit values).
CudaPoolExhaustedError = _CudaPoolExhaustedError
CudaContextLostError = _CudaContextLostError
CudaPrivateBuildRefusedError = _CudaPrivateBuildRefusedError
KindNotVectorIndexedError = _KindNotVectorIndexedError
SchedulerError = _SchedulerError
OpStoreError = _OpStoreError
WriteValidationError = _WriteValidationError
SchemaValidationError = _SchemaValidationError
OverloadedError = _OverloadedError
ClosingError = _ClosingError
DatabaseLockedError = _DatabaseLockedError
DatabaseNotFoundError = _DatabaseNotFoundError
CorruptionError = _CorruptionError
RuntimeConfigurationError = _RuntimeConfigurationError
IncompatibleSchemaVersionError = _IncompatibleSchemaVersionError
MigrationError = _MigrationError
EmbedderIdentityMismatchError = _EmbedderIdentityMismatchError
EmbedderDimensionMismatchError = _EmbedderDimensionMismatchError
# G11 (Slice 15) — BYO-LLM extraction harness protocol error.
ExtractorError = _ExtractorError
# 0.8.12 Slice 15 (OPP-2) — consolidation harness protocol error.
ConsolidatorError = _ConsolidatorError
# G4 (Slice 35) — filter predicate construction error (non-allowlisted path).
InvalidFilterError = _InvalidFilterError
InvalidArgumentError = _InvalidArgumentError
# Open-time numeric refusal; no Engine is returned.
VectorEquivalenceMismatchError = _VectorEquivalenceMismatchError
VectorVerificationError = _VectorVerificationError
# OPP-12 Phase-1 (0.8.19 Slice 10) — lifecycle-verb typed errors. Parity-safe
# field names (S7): `from_state`/`to_state` (never `from`, a Python keyword).
IllegalTransitionError = _IllegalTransitionError
NotLifecycleAddressableError = _NotLifecycleAddressableError
# 0.8.20 Slice 5b (R-20-E5) + 0.8.36 Slice 52 — an erasure verb (`purge` /
# `erase_source`) either refused pre-delete (`stage == "physical_admission"`,
# leaving canonical rows untouched) or deleted its rows but could not complete
# the erasure AT REST (post-delete retryable stages such as WAL truncation
# blocked by a concurrent reader).
ErasureIncompleteError = _ErasureIncompleteError
MaintenanceError = _MaintenanceError
# 0.8.20 Slice 15d (R-20-PR) — `configure_projections` refused a destructive
# change to a live projection without an explicit `drop`; carries `name`/`delta`.
ProjectionDestructiveError = _ProjectionDestructiveError
FrozenReadError = _FrozenReadError
EvidenceError = _EvidenceError
PageError = _PageError
DependencyTraceError = _DependencyTraceError
setattr(DependencyTraceError, "code", "FDB_DEPENDENCY_TRACE")
GraphExpansionError = _GraphExpansionError
setattr(GraphExpansionError, "code", "FDB_GRAPH_EXPANSION")
ScopeViolationError = _ScopeViolationError
ReadOnlyError = _ReadOnlyError


class ErrorCategory(str, Enum):
    """Closed four-variant programmatic error category (`ADR-0.8.39 #110`)."""

    TRANSIENT = "transient"
    CALLER = "caller"
    CAPACITY = "capacity"
    FATAL = "fatal"


_CLASS_ERROR_CATEGORY: dict[type[BaseException], ErrorCategory] = {
    # Capacity (2)
    OverloadedError: ErrorCategory.CAPACITY,
    CudaPoolExhaustedError: ErrorCategory.CAPACITY,
    # Transient (3)
    DatabaseLockedError: ErrorCategory.TRANSIENT,
    ErasureIncompleteError: ErrorCategory.TRANSIENT,
    SchedulerError: ErrorCategory.TRANSIENT,
    # Caller (29)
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
    # Fatal (16)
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


def _error_category(self: BaseException) -> ErrorCategory:
    if isinstance(self, FrozenReadError):
        return (
            ErrorCategory.TRANSIENT
            if getattr(self, "reason", None) == "state_drifted"
            else ErrorCategory.CALLER
        )
    if isinstance(self, MaintenanceError):
        reason = getattr(self, "reason", None)
        if reason == "maintenance_busy":
            return ErrorCategory.TRANSIENT
        if reason == "capacity":
            return ErrorCategory.CAPACITY
        return ErrorCategory.CALLER
    if isinstance(self, ErasureIncompleteError):
        stage = getattr(self, "stage", None)
        if stage in ("wal_checkpoint", "telemetry_redaction"):
            return ErrorCategory.TRANSIENT
        return ErrorCategory.CALLER
    for cls in type(self).__mro__:
        cat = _CLASS_ERROR_CATEGORY.get(cls)
        if cat is not None:
            return cat
    return ErrorCategory.FATAL


def _error_is_retryable(self: BaseException) -> bool:
    return _error_category(self) in (ErrorCategory.TRANSIENT, ErrorCategory.CAPACITY)


setattr(EngineError, "category", property(_error_category))
setattr(EngineError, "is_retryable", _error_is_retryable)


def _install_typed_init(
    cls: type,
    fields: tuple[str, ...],
    defaults: dict[str, object] | None = None,
) -> None:
    field_defaults = defaults or {}

    def __init__(self, *args, **kwargs):  # type: ignore[no-untyped-def]
        payload = {name: kwargs.pop(name, field_defaults.get(name, None)) for name in fields}
        if kwargs:
            unexpected = ", ".join(sorted(kwargs))
            raise TypeError(f"unexpected keyword arguments: {unexpected}")
        Exception.__init__(self, *args)
        for name, value in payload.items():
            object.__setattr__(self, name, value)

    cls.__init__ = __init__  # type: ignore[method-assign]


_install_typed_init(DatabaseLockedError, ("holder_pid",))
_install_typed_init(DatabaseNotFoundError, ("path",))
_install_typed_init(
    RuntimeConfigurationError,
    ("reason", "requested_mode", "effective_mode", "sqlite_code"),
)
_install_typed_init(
    CorruptionError,
    ("kind", "stage", "recovery_hint_code", "doc_anchor"),
)
_install_typed_init(
    MigrationError,
    ("schema_version_before", "schema_version_current", "step_id"),
)
_install_typed_init(
    EmbedderIdentityMismatchError,
    ("stored_name", "stored_revision", "supplied_name", "supplied_revision"),
)
_install_typed_init(EmbedderDimensionMismatchError, ("stored", "supplied"))
_install_typed_init(EmbedDevicePolicyError, ("kind", "ordinal"))
_install_typed_init(RerankerDevicePolicyError, ("kind", "ordinal"))
_install_typed_init(CudaPoolExhaustedError, ("ordinal", "max_size_bytes", "message"))
_install_typed_init(
    CudaContextLostError,
    ("recorded_context_id", "current_context_id", "driver_error", "operation"),
)
_install_typed_init(CudaPrivateBuildRefusedError, ("ordinal", "message"))
_install_typed_init(
    EmbedderRequiredError, ("code", "operation", "state", "remediations", "documentation_url")
)
# Numeric refusal reuses the existing class and preserves its divergence reason.
_install_typed_init(VectorEquivalenceMismatchError, ("reason",))
_install_typed_init(VectorVerificationError, ("probe_ordinal", "cause_code", "cause_message", "provider_kind", "provider_error"))
# OPP-12 Phase-1 (0.8.19 Slice 10) — lifecycle-verb payloads.
_install_typed_init(IllegalTransitionError, ("from_state", "to_state", "legal"))
_install_typed_init(NotLifecycleAddressableError, ("id_space",))
# 0.8.20 Slice 5b — the incomplete-erasure refusal carries the uncompleted stage.
_install_typed_init(MaintenanceError, ("reason",))
_install_typed_init(ErasureIncompleteError, ("stage", "detail"))
# 0.8.20 Slice 15d — the destructive-projection refusal carries name/delta.
_install_typed_init(ProjectionDestructiveError, ("name", "delta"))
_install_typed_init(ProjectionGenerationError, ("reason", "field_path"))
_install_typed_init(ProvenanceError, ("reason", "field_path"))
_install_typed_init(DependencyError, ("reason", "field_path"))
_install_typed_init(DependencyClosureError, ("reason", "field_path"))
_install_typed_init(ActuationError, ("reason", "field_path"))
_install_typed_init(FrozenReadError, ("reason", "field_path"))
_install_typed_init(EvidenceError, ("reason", "field_path"))
_install_typed_init(DependencyTraceError, ("reason", "field_path"))
_install_typed_init(PageError, ("reason", "field_path"))
_install_typed_init(GraphExpansionError, ("reason", "field_path"))
_install_typed_init(
    WriteValidationError,
    ("field", "reason"),
    defaults={"field": None, "reason": "invalid_write"},
)


__all__ = [
    "ClosingError",
    "ActuationError",
    "CorruptionError",
    "CudaContextLostError",
    "CudaPoolExhaustedError",
    "CudaPrivateBuildRefusedError",
    "DatabaseLockedError",
    "DatabaseNotFoundError",
    "EmbedderDimensionMismatchError",
    "EmbedDevicePolicyError",
    "RerankerDevicePolicyError",
    "RuntimeConfigurationError",
    "EmbedderError",
    "EmbedderIdentityMismatchError",
    "EmbedderNotConfiguredError",
    "EmbedderRequiredError",
    "ConsolidatorError",
    "EngineError",
    "ErrorCategory",
    "ErasureIncompleteError",
    "MaintenanceError",
    "EvidenceError",
    "ExtractorError",
    "FrozenReadError",
    "GraphExpansionError",
    "PageError",
    "IllegalTransitionError",
    "IncompatibleSchemaVersionError",
    "InvalidArgumentError",
    "InvalidFilterError",
    "KindNotVectorIndexedError",
    "MigrationError",
    "NotLifecycleAddressableError",
    "OpStoreError",
    "OverloadedError",
    "ProjectionDestructiveError",
    "ProjectionError",
    "ProjectionGenerationError",
    "ProvenanceError",
    "DependencyError",
    "DependencyClosureError",
    "DependencyTraceError",
    "ReadOnlyError",
    "SchedulerError",
    "SchemaValidationError",
    "ScopeViolationError",
    "StorageError",
    "VectorEquivalenceMismatchError",
    "VectorVerificationError",
    "VectorError",
    "WriteValidationError",
]
