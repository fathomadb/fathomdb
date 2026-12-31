"""Slice 58 (`PRE-QUAL-REVIEW-REMEDIATION`) Python SDK TDD regression tests.

Covers:
- `P2-03`: `EngineConfig` 0.8.37 positional compatibility after adding
  `wal_replication_mode` at the end of the dataclass.
- `EXT-P2-07`: Bounded `i64`/`u32` (and non-`bool`) validation + `ClosingError`
  precedence across all frozen-context entry points (evidence, frozen search,
  graph/trace, and `read.*` frozen page/state APIs), never leaking raw
  `OverflowError`.
"""

from __future__ import annotations

from dataclasses import fields
from pathlib import Path
from typing import Any, cast

import pytest

import fathomdb
from fathomdb import (
    DependencyTraceRequestV1,
    Engine,
    EngineConfig,
    EvidenceResolveManyRequestV1,
    EvidenceResolveRequestV1,
    EvidenceSearchRequestV1,
    FrozenReadContextV1,
    GraphEvidenceResolveRequestV1,
    PageRequestV1,
    ReadContextV1,
    ReadView,
    SearchFilter,
    read,
)
from fathomdb.errors import ClosingError, EvidenceError, FrozenReadError


def test_p2_03_engine_config_preserves_0837_positional_compatibility() -> None:
    """P2-03: `wal_replication_mode` and `vector_retention` must trail `scope_policy` so 0.8.37
    positional `EngineConfig(...)` calls map to the exact same fields."""
    field_names = [f.name for f in fields(EngineConfig)]
    assert field_names[-1] == "vector_retention", (
        f"vector_retention must be last for positional compatibility; got {field_names}"
    )
    assert (
        field_names.index("scope_policy")
        < field_names.index("wal_replication_mode")
        < field_names.index("vector_retention")
    )

    cfg_pool = EngineConfig(None, "full", 4)
    assert cfg_pool.sync_mode == "full"
    assert cfg_pool.embedder_pool_size == 4
    assert cfg_pool.wal_replication_mode is None
    assert cfg_pool.vector_retention is None

    cfg_sched = EngineConfig(None, None, None, 4)
    assert cfg_sched.scheduler_runtime_threads == 4
    assert cfg_sched.wal_replication_mode is None
    assert cfg_sched.vector_retention is None

    cfg_kw = EngineConfig(wal_replication_mode="external_litestream", vector_retention="active_only")
    assert cfg_kw.wal_replication_mode == "external_litestream"
    assert cfg_kw.vector_retention == "active_only"


def _make_out_of_range_frozen(
    base: FrozenReadContextV1,
    *,
    effective_valid_at: Any | None = None,
    schema_version: Any | None = None,
    inner_schema_version: Any | None = None,
    valid_as_of: Any | None = None,
    created_after: Any | None = None,
) -> FrozenReadContextV1:
    view = ReadView(
        include_superseded=base.context.view.include_superseded,
        include_inactive=base.context.view.include_inactive,
        include_out_of_window=base.context.view.include_out_of_window,
        valid_as_of=base.context.view.valid_as_of if valid_as_of is None else valid_as_of,
    )
    eligibility = SearchFilter(
        source_type=base.context.eligibility.source_type,
        kind=base.context.eligibility.kind,
        created_after=(
            base.context.eligibility.created_after
            if created_after is None
            else created_after
        ),
        status=base.context.eligibility.status,
        attributes=base.context.eligibility.attributes,
        property_predicates=base.context.eligibility.property_predicates,
    )
    ctx = ReadContextV1(
        view=view,
        eligibility=eligibility,
        schema_version=(
            base.context.schema_version if inner_schema_version is None else inner_schema_version
        ),
    )
    return FrozenReadContextV1(
        effective_valid_at=(
            base.effective_valid_at if effective_valid_at is None else effective_valid_at
        ),
        context=ctx,
        token=base.token,
        schema_version=base.schema_version if schema_version is None else schema_version,
    )


@pytest.mark.parametrize("bad_valid_at", [2**80, -(2**80), True])
def test_ext_p2_07_open_engine_frozen_context_bounds_never_leak_overflow_error(
    tmp_path: Path,
    bad_valid_at: Any,
) -> None:
    """EXT-P2-07: On an open engine, out-of-range i64 / bool `effective_valid_at`
    must raise the operation's governed refusal error across every frozen-context
    call site, never raw `OverflowError`."""
    engine = Engine.open(str(tmp_path / "ext-p2-07-open.sqlite"), use_default_embedder=False)
    try:
        base = engine.freeze_read_context(ReadContextV1())
        bad_ctx = _make_out_of_range_frozen(base, effective_valid_at=bad_valid_at)

        # 1. search_with_evidence -> EvidenceError(evidence_unavailable, /evidenceRef)
        with pytest.raises(EvidenceError) as ev_search:
            engine.search_with_evidence(
                EvidenceSearchRequestV1(query="needle", context=bad_ctx)
            )
        assert ev_search.value.reason == "evidence_unavailable"
        assert ev_search.value.field_path == "/evidenceRef"

        # 2. resolve_evidence -> EvidenceError(evidence_unavailable, /evidenceRef)
        with pytest.raises(EvidenceError) as ev_resolve:
            engine.resolve_evidence(
                EvidenceResolveRequestV1(evidence_ref="fdbev1.stub", context=bad_ctx)
            )
        assert ev_resolve.value.reason == "evidence_unavailable"
        assert ev_resolve.value.field_path == "/evidenceRef"

        # 3. resolve_evidence_many -> EvidenceError(evidence_unavailable, /evidenceRef)
        with pytest.raises(EvidenceError) as ev_resolve_many:
            engine.resolve_evidence_many(
                EvidenceResolveManyRequestV1(evidence_refs=("fdbev1.stub",), context=bad_ctx)
            )
        assert ev_resolve_many.value.reason == "evidence_unavailable"
        assert ev_resolve_many.value.field_path == "/evidenceRef"

        # 4. resolve_graph_evidence -> EvidenceError(evidence_unavailable, /evidenceRef)
        with pytest.raises(EvidenceError) as ev_graph:
            engine.resolve_graph_evidence(
                GraphEvidenceResolveRequestV1(evidence_ref="fdbgev1.stub", context=bad_ctx)
            )
        assert ev_graph.value.reason == "evidence_unavailable"
        assert ev_graph.value.field_path == "/evidenceRef"

        # 5. trace_dependency -> FrozenReadError(context_invalid, /context/effectiveValidAt)
        with pytest.raises(FrozenReadError) as trace_err:
            engine.trace_dependency(
                DependencyTraceRequestV1(
                    root_revision_id="source-r1",
                    direction="to_dependents",
                    context=bad_ctx,
                )
            )
        assert trace_err.value.reason == "context_invalid"
        assert trace_err.value.field_path == "/context/effectiveValidAt"

        # 6. search_frozen -> FrozenReadError(context_invalid, /effectiveValidAt)
        with pytest.raises(FrozenReadError) as frozen_search:
            engine.search_frozen("needle", bad_ctx)
        assert frozen_search.value.reason == "context_invalid"
        assert frozen_search.value.field_path == "/effectiveValidAt"

        # 7. search_expand_frozen -> FrozenReadError(context_invalid, /effectiveValidAt)
        with pytest.raises(FrozenReadError) as frozen_expand:
            engine.search_expand_frozen("needle", bad_ctx, depth=1)
        assert frozen_expand.value.reason == "context_invalid"
        assert frozen_expand.value.field_path == "/effectiveValidAt"

        # 8. read.canonical_page -> FrozenReadError(context_invalid, /effectiveValidAt)
        with pytest.raises(FrozenReadError) as page_err:
            read.canonical_page(engine, "doc", bad_ctx, PageRequestV1(limit=10))
        assert page_err.value.reason == "context_invalid"
        assert page_err.value.field_path == "/effectiveValidAt"

        # 9. read.operational_state -> FrozenReadError(context_invalid, /effectiveValidAt)
        with pytest.raises(FrozenReadError) as op_state_err:
            read.operational_state(engine, "col", "key", context=bad_ctx)
        assert op_state_err.value.reason == "context_invalid"
        assert op_state_err.value.field_path == "/effectiveValidAt"

        # 10. read.operational_state_page -> FrozenReadError(context_invalid, /effectiveValidAt)
        with pytest.raises(FrozenReadError) as op_page_err:
            read.operational_state_page(engine, "col", bad_ctx, PageRequestV1(limit=10))
        assert op_page_err.value.reason == "context_invalid"
        assert op_page_err.value.field_path == "/effectiveValidAt"
    finally:
        engine.close()


@pytest.mark.parametrize("bad_valid_at", [2**80, -(2**80)])
def test_ext_p2_07_closed_engine_closing_error_takes_precedence(
    tmp_path: Path,
    bad_valid_at: int,
) -> None:
    """EXT-P2-07: On a closed/closing engine, `ClosingError` MUST take
    precedence over out-of-range frozen-context integers across all 10 sites."""
    engine = Engine.open(str(tmp_path / "ext-p2-07-closed.sqlite"), use_default_embedder=False)
    base = engine.freeze_read_context(ReadContextV1())
    engine.close()

    bad_ctx = _make_out_of_range_frozen(base, effective_valid_at=bad_valid_at)

    with pytest.raises(ClosingError):
        engine.search_with_evidence(EvidenceSearchRequestV1(query="needle", context=bad_ctx))
    with pytest.raises(ClosingError):
        engine.resolve_evidence(
            EvidenceResolveRequestV1(evidence_ref="fdbev1.stub", context=bad_ctx)
        )
    with pytest.raises(ClosingError):
        engine.resolve_evidence_many(
            EvidenceResolveManyRequestV1(evidence_refs=("fdbev1.stub",), context=bad_ctx)
        )
    with pytest.raises(ClosingError):
        engine.resolve_graph_evidence(
            GraphEvidenceResolveRequestV1(evidence_ref="fdbgev1.stub", context=bad_ctx)
        )
    with pytest.raises(ClosingError):
        engine.trace_dependency(
            DependencyTraceRequestV1(
                root_revision_id="source-r1",
                direction="to_dependents",
                context=bad_ctx,
            )
        )
    with pytest.raises(ClosingError):
        engine.search_frozen("needle", bad_ctx)
    with pytest.raises(ClosingError):
        engine.search_expand_frozen("needle", bad_ctx, depth=1)
    with pytest.raises(ClosingError):
        read.canonical_page(engine, "doc", bad_ctx, PageRequestV1(limit=10))
    with pytest.raises(ClosingError):
        read.operational_state(engine, "col", "key", context=bad_ctx)
    with pytest.raises(ClosingError):
        read.operational_state_page(engine, "col", bad_ctx, PageRequestV1(limit=10))


def test_ext_p2_07_nested_u32_and_i64_bounds_checked_without_overflow(tmp_path: Path) -> None:
    """EXT-P2-07: Nested `schema_version`, `valid_as_of`, and `created_after`
    out-of-range ints and bools also raise governed errors, never OverflowError."""
    engine = Engine.open(str(tmp_path / "ext-p2-07-nested.sqlite"), use_default_embedder=False)
    try:
        base = engine.freeze_read_context(ReadContextV1())

        bad_outer_schema = _make_out_of_range_frozen(base, schema_version=2**40)
        with pytest.raises(FrozenReadError) as err_s1:
            engine.search_frozen("needle", bad_outer_schema)
        assert err_s1.value.reason == "unsupported_schema_version"
        assert err_s1.value.field_path == "/schemaVersion"

        bad_inner_schema = _make_out_of_range_frozen(base, inner_schema_version=-1)
        with pytest.raises(FrozenReadError) as err_s2:
            engine.search_frozen("needle", bad_inner_schema)
        assert err_s2.value.reason == "unsupported_schema_version"
        assert err_s2.value.field_path == "/context/schemaVersion"

        bad_valid_as_of = _make_out_of_range_frozen(base, valid_as_of=2**80)
        with pytest.raises(FrozenReadError) as err_v:
            engine.search_frozen("needle", bad_valid_as_of)
        assert err_v.value.reason == "context_invalid"
        assert err_v.value.field_path == "/context/view/validAsOf"

        bad_created_after = _make_out_of_range_frozen(base, created_after=-(2**80))
        with pytest.raises(EvidenceError) as err_c:
            engine.resolve_evidence(
                EvidenceResolveRequestV1(evidence_ref="fdbev1.stub", context=bad_created_after)
            )
        assert err_c.value.reason == "evidence_unavailable"
        assert err_c.value.field_path == "/evidenceRef"

        bad_bool_schema = _make_out_of_range_frozen(base, schema_version=cast(Any, True))
        with pytest.raises(FrozenReadError) as err_b:
            read.canonical_page(engine, "doc", bad_bool_schema, PageRequestV1(limit=10))
        assert err_b.value.reason == "unsupported_schema_version"
        assert err_b.value.field_path == "/schemaVersion"
    finally:
        engine.close()
        assert fathomdb.__name__ == "fathomdb"
