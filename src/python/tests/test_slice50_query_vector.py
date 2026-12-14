"""Slice 50 precomputed query-vector bindings, validation, precedence, and real-DB tests."""

from __future__ import annotations

import json
import math
import os
import sqlite3
import struct
from pathlib import Path
from typing import Any

import pytest
from hypothesis import given, strategies as st

from fathomdb import (
    CollapseOptions,
    Engine,
    EvidenceResolveRequestV1,
    EvidenceSearchRequestV1,
    FrozenReadContextV1,
    ProjectionRole,
    ProjectionSpec,
    QueryVectorInput,
    ReadContextV1,
    ReadView,
    SearchFilter,
    read,
)
from fathomdb._sdk_query_vector import validate_query_vector
from fathomdb.errors import (
    ClosingError,
    EvidenceError,
    FrozenReadError,
    InvalidArgumentError,
    StorageError,
    WriteValidationError,
)

DEFAULT_NAME = "fathomdb-bge-small-en-v1.5"
DEFAULT_REVISION = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a"
DEFAULT_DIM = 384


def _unit_vec_384(active_idx: int = 0, sign: float = 1.0) -> tuple[float, ...]:
    values = [0.0] * DEFAULT_DIM
    values[active_idx] = sign
    return tuple(values)


def _valid_qv(
    values: tuple[float, ...] | list[float] | None = None,
    *,
    profile: str = "default",
    embedder_name: str = DEFAULT_NAME,
    embedder_revision: str = DEFAULT_REVISION,
    dimension: int = DEFAULT_DIM,
    representation: Any = "uncentered_normalized_f32",
) -> QueryVectorInput:
    return QueryVectorInput(
        embedder_name=embedder_name,
        embedder_revision=embedder_revision,
        dimension=dimension,
        values=_unit_vec_384() if values is None else values,  # type: ignore[arg-type]
        profile=profile,
        representation=representation,
    )


def _provenanced_node(
    logical_id: str,
    body: str,
    rev_id: str,
    *,
    kind: str = "note",
    group_id: str | None = None,
) -> dict[str, Any]:
    item: dict[str, Any] = {
        "kind": kind,
        "body": body,
        "logical_id": logical_id,
        "source_id": f"src:{logical_id}",
        "valid_from": 100,
        "valid_until": 4_000_000_000,
        "provenance": {
            "schema_version": 1,
            "role": "canonical",
            "artifact_revision_id": rev_id,
            "source_version_id": f"sv:{logical_id}",
        },
    }
    if group_id is not None:
        item["properties"] = {"group_id": group_id}
    return item


# ---- Property-based tests (Hypothesis) ------------------------------------


@given(
    zero_mask=st.lists(st.booleans(), min_size=DEFAULT_DIM, max_size=DEFAULT_DIM),
    active_idx=st.integers(min_value=0, max_value=DEFAULT_DIM - 1),
    sign=st.sampled_from((-1.0, 1.0)),
)
def test_property_negative_zero_canonicalization_and_idempotence(
    zero_mask: list[bool],
    active_idx: int,
    sign: float,
) -> None:
    pos = [0.0] * DEFAULT_DIM
    neg = [-0.0 if flip else 0.0 for flip in zero_mask]
    pos[active_idx] = sign
    neg[active_idx] = sign

    encoded_pos = validate_query_vector(_valid_qv(tuple(pos)))
    encoded_neg = validate_query_vector(_valid_qv(tuple(neg)))
    assert encoded_pos is not None
    assert encoded_neg is not None
    assert encoded_pos == encoded_neg

    decoded = json.loads(encoded_neg)
    assert len(decoded["values"]) == DEFAULT_DIM
    for v in decoded["values"]:
        assert not (v == 0.0 and math.copysign(1.0, v) < 0.0)


@given(
    inside_delta=st.floats(min_value=-5e-5, max_value=5e-5, allow_nan=False, allow_infinity=False),
    outside_delta=st.floats(min_value=2e-4, max_value=0.5, allow_nan=False, allow_infinity=False),
    outside_neg=st.booleans(),
    idx=st.integers(min_value=0, max_value=DEFAULT_DIM - 1),
)
def test_property_norm_tolerance_boundary_and_no_silent_renormalization(
    inside_delta: float,
    outside_delta: float,
    outside_neg: bool,
    idx: int,
) -> None:
    ok_vals = [0.0] * DEFAULT_DIM
    expected_f32 = struct.unpack("<f", struct.pack("<f", 1.0 + inside_delta))[0]
    ok_vals[idx] = expected_f32
    encoded = validate_query_vector(_valid_qv(tuple(ok_vals)))
    assert encoded is not None
    decoded = json.loads(encoded)
    # Never silently renormalized: exact f32 value preserved.
    got_f32 = struct.unpack("<f", struct.pack("<f", decoded["values"][idx]))[0]
    assert struct.pack("<f", got_f32) == struct.pack("<f", expected_f32)

    bad_scale = (1.0 - outside_delta) if outside_neg else (1.0 + outside_delta)
    bad_vals = [0.0] * DEFAULT_DIM
    bad_vals[idx] = bad_scale
    with pytest.raises(InvalidArgumentError):
        validate_query_vector(_valid_qv(tuple(bad_vals)))


@given(
    bad_idx=st.integers(min_value=0, max_value=DEFAULT_DIM - 1),
    bad_val=st.one_of(
        st.booleans(),
        st.just(float("nan")),
        st.just(float("inf")),
        st.just(float("-inf")),
        st.just(1e39),
        st.just(-1e39),
        st.just(10**400),
    ),
)
def test_property_rejects_bool_nonfinite_and_f32_overflow(
    bad_idx: int,
    bad_val: Any,
) -> None:
    vals: list[Any] = [0.0] * DEFAULT_DIM
    vals[(bad_idx + 1) % DEFAULT_DIM] = 1.0
    vals[bad_idx] = bad_val
    with pytest.raises(InvalidArgumentError):
        validate_query_vector(_valid_qv(tuple(vals)))


# ---- Fail-closed refusal tests --------------------------------------------


def test_validate_query_vector_refusals_and_unknown_keys() -> None:
    assert validate_query_vector(None) is None

    # Closed dataclass rejects unknown kwargs at construction time.
    ctor: Any = QueryVectorInput
    with pytest.raises(TypeError):
        ctor(
            embedder_name=DEFAULT_NAME,
            embedder_revision=DEFAULT_REVISION,
            dimension=DEFAULT_DIM,
            values=_unit_vec_384(),
            extra=1,
        )

    # Both __dict__-based and __slots__-based subclasses are rejected fail-closed.
    class _SneakyQv(QueryVectorInput):
        pass

    class _SlottedSneakyQv(QueryVectorInput):
        __slots__ = ("extra",)

        def __init__(self) -> None:
            super().__init__(
                embedder_name=DEFAULT_NAME,
                embedder_revision=DEFAULT_REVISION,
                dimension=DEFAULT_DIM,
                values=_unit_vec_384(),
            )
            object.__setattr__(self, "extra", 1)

    sneaky = _SneakyQv(
        embedder_name=DEFAULT_NAME,
        embedder_revision=DEFAULT_REVISION,
        dimension=DEFAULT_DIM,
        values=_unit_vec_384(),
    )
    object.__setattr__(sneaky, "extra", 1)
    with pytest.raises(InvalidArgumentError):
        validate_query_vector(sneaky)
    with pytest.raises(InvalidArgumentError):
        validate_query_vector(_SlottedSneakyQv())

    # Non-QueryVectorInput values (including raw dicts) are rejected.
    for raw in ({"embedder_name": DEFAULT_NAME}, "vec", 123, []):
        with pytest.raises(InvalidArgumentError):
            validate_query_vector(raw)  # type: ignore[arg-type]

    # Non-sequence values (and str/bytes/set/dict) are rejected.
    for bad_values in ("a" * DEFAULT_DIM, b"a" * DEFAULT_DIM, {1.0}, {"0": 1.0}, 123, None):
        with pytest.raises(InvalidArgumentError):
            validate_query_vector(
                QueryVectorInput(
                    embedder_name=DEFAULT_NAME,
                    embedder_revision=DEFAULT_REVISION,
                    dimension=DEFAULT_DIM,
                    values=bad_values,  # type: ignore[arg-type]
                )
            )

    # Zero norm, bad norm, wrong dimension, wrong len, bad profile, bad representation, bool dim.
    bad_cases = [
        _valid_qv(tuple([0.0] * DEFAULT_DIM)),
        _valid_qv(tuple([1.0002] + [0.0] * (DEFAULT_DIM - 1))),
        _valid_qv(tuple([0.9998] + [0.0] * (DEFAULT_DIM - 1))),
        _valid_qv(dimension=768),
        _valid_qv(dimension=True),  # type: ignore[arg-type]
        _valid_qv(tuple([1.0] * 16)),
        _valid_qv(profile="alt"),
        _valid_qv(profile=""),
        _valid_qv(profile="default\x00"),
        _valid_qv(embedder_name=""),
        _valid_qv(embedder_name="bad\x1ename"),
        _valid_qv(embedder_revision="bad\ud800rev"),
        _valid_qv(representation="centered_normalized_f32"),
        _valid_qv(representation=""),
    ]
    for case in bad_cases:
        with pytest.raises(InvalidArgumentError):
            validate_query_vector(case)


def test_real_db_provider_free_validation_precedence_and_corrupt_profile(tmp_path: Path) -> None:
    db_path = tmp_path / "py-s50-precedence.sqlite"
    engine = Engine.open(str(db_path), use_default_embedder=False)
    try:
        engine.write([_provenanced_node("doc-1", "alpha glacier beacon", "rev-1")])
        valid_qv = _valid_qv()

        # Valid query_vector executes cleanly on provider-free open with zero degradation.
        res = engine.search("alpha", query_vector=valid_qv, explain=True)
        assert res.degradations is None
        assert res.explanation is not None
        assert DEFAULT_NAME in res.explanation.trace.embedder_id

        # Native bridge rejects unknown JSON key fail-closed.
        raw_payload = json.loads(validate_query_vector(valid_qv) or "{}")
        raw_payload["extra_field"] = 1
        with pytest.raises(InvalidArgumentError):
            engine._native.search("alpha", query_vector_json=json.dumps(raw_payload))

        # Wrong cohort identity (well-formed metadata != stored default profile) -> InvalidArgumentError.
        wrong_cohort = _valid_qv(embedder_name="other-embedder")
        with pytest.raises(InvalidArgumentError):
            engine.search("alpha", query_vector=wrong_cohort)

        # Empty query with valid query_vector -> WriteValidationError.
        with pytest.raises(WriteValidationError):
            engine.search("", query_vector=valid_qv)

        fixed_view = ReadView(valid_as_of=1_700_000_000)
        frozen = engine.freeze_read_context(ReadContextV1(view=fixed_view))

        # Valid search_frozen + search_with_evidence + resolve_evidence.
        fres = engine.search_frozen("alpha", frozen, query_vector=valid_qv)
        assert fres.degradations is None

        ev_res = engine.search_with_evidence(
            EvidenceSearchRequestV1(query="alpha", context=frozen, query_vector=valid_qv)
        )
        assert ev_res.search_result.degradations is None
        assert ev_res.evidence
        resolved = engine.resolve_evidence(
            EvidenceResolveRequestV1(
                evidence_ref=ev_res.evidence[0].evidence_ref,
                context=frozen,
            )
        )
        assert resolved.artifact_revision_id == ev_res.evidence[0].artifact_revision_id

        # Empty query on search_frozen & search_with_evidence -> WriteValidationError.
        with pytest.raises(WriteValidationError):
            engine.search_frozen("", frozen, query_vector=valid_qv)
        with pytest.raises(WriteValidationError):
            engine.search_with_evidence(
                EvidenceSearchRequestV1(query="", context=frozen, query_vector=valid_qv)
            )

        # Forged frozen context error precedence BEFORE option & query_vector validation.
        forged = FrozenReadContextV1(
            effective_valid_at=frozen.effective_valid_at,
            context=frozen.context,
            token=f"{frozen.token[:-4]}0000",
        )
        bad_qv = _valid_qv(tuple([0.0] * DEFAULT_DIM))

        with pytest.raises(FrozenReadError):
            engine.search_frozen("", forged, limit=0, query_vector=bad_qv)

        with pytest.raises(EvidenceError) as bad_ver:
            engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query="",
                    context=forged,
                    limit=0,
                    schema_version=7,
                    query_vector=bad_qv,
                )
            )
        assert bad_ver.value.reason == "unsupported_schema_version"
        assert bad_ver.value.field_path == "/schemaVersion"

        with pytest.raises(EvidenceError) as bad_ctx:
            engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query="",
                    context=forged,
                    limit=0,
                    query_vector=bad_qv,
                )
            )
        assert bad_ctx.value.reason == "evidence_unavailable"
        assert bad_ctx.value.field_path == "/evidenceRef"

        # Malformed nested ReadContextV1(schema_version=99) must also map to
        # EvidenceError(evidence_unavailable) BEFORE option/query_vector validation.
        bad_nested_ctx = FrozenReadContextV1(
            effective_valid_at=frozen.effective_valid_at,
            context=ReadContextV1(schema_version=99),
            token=frozen.token,
        )
        with pytest.raises(EvidenceError) as bad_nested:
            engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query="",
                    context=bad_nested_ctx,
                    limit=0,
                    query_vector=bad_qv,
                )
            )
        assert bad_nested.value.reason == "evidence_unavailable"
        assert bad_nested.value.field_path == "/evidenceRef"

        # Drifted frozen context precedence BEFORE option & query_vector validation.
        engine.write([_provenanced_node("doc-drift", "drift trigger note", "rev-drift")])
        with pytest.raises(FrozenReadError):
            engine.search_frozen("", frozen, limit=0, query_vector=bad_qv)
        with pytest.raises(EvidenceError) as drifted_ev:
            engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query="",
                    context=frozen,
                    limit=0,
                    query_vector=bad_qv,
                )
            )
        assert drifted_ev.value.reason == "evidence_unavailable"

        # Mint a fresh frozen context + evidence ref, then close to test ClosingError + raw-SQL tamper.
        fresh_frozen = engine.freeze_read_context(ReadContextV1(view=fixed_view))
        fresh_ev = engine.search_with_evidence(
            EvidenceSearchRequestV1(query="alpha", context=fresh_frozen, query_vector=valid_qv)
        )
        ev_ref = fresh_ev.evidence[0].evidence_ref
    finally:
        engine.close()

    # Closed engine preserves ClosingError on search_frozen and search_with_evidence.
    with pytest.raises(ClosingError):
        engine.search_frozen("alpha", fresh_frozen, query_vector=_valid_qv())
    with pytest.raises(ClosingError):
        engine.search_with_evidence(
            EvidenceSearchRequestV1(query="alpha", context=fresh_frozen, query_vector=_valid_qv())
        )

    # Raw-SQL mean_vec tamper is caught on BOTH search_frozen and resolve_evidence.
    fake_mean = struct.pack(f"<{DEFAULT_DIM}f", *([0.01] * DEFAULT_DIM))
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET mean_vec = ? WHERE profile = 'default'",
            (fake_mean,),
        )
        conn.commit()
    finally:
        conn.close()

    reopened = Engine.open(str(db_path), use_default_embedder=False)
    try:
        with pytest.raises(FrozenReadError):
            reopened.search_frozen("alpha", fresh_frozen, query_vector=_valid_qv())
        with pytest.raises(EvidenceError) as tampered_resolve:
            reopened.resolve_evidence(
                EvidenceResolveRequestV1(evidence_ref=ev_ref, context=fresh_frozen)
            )
        assert tampered_resolve.value.reason == "evidence_unavailable"

        # Post-open corrupt stored profile (truncated mean_vec blob) -> StorageError.
        conn = sqlite3.connect(str(db_path))
        try:
            conn.execute(
                "UPDATE _fathomdb_embedder_profiles SET mean_vec = X'010203' WHERE profile = 'default'"
            )
            conn.commit()
        finally:
            conn.close()

        with pytest.raises(StorageError):
            reopened.search("alpha", query_vector=_valid_qv())
    finally:
        reopened.close()


@pytest.mark.skipif(
    bool(os.environ.get("FATHOMDB_SKIP_NETWORK_TESTS")),
    reason="default embedder weight loading skipped under FATHOMDB_SKIP_NETWORK_TESTS",
)
def test_real_db_provider_free_matches_provider_baseline_collapse_and_backlog(
    tmp_path: Path,
) -> None:
    db_path = tmp_path / "py-s50-real-bge.sqlite"
    query = "orbital mechanics transfer trajectory"
    fixed_view = ReadView(valid_as_of=1_700_000_000)

    engine = Engine.open(str(db_path), use_default_embedder=True)
    try:
        engine.configure_projections(
            [
                ProjectionSpec(
                    name="body_vec",
                    roles=frozenset({ProjectionRole.SEARCHABLE}),
                    vector=True,
                    vector_kinds=["note"],
                ),
                ProjectionSpec(
                    name="group_id",
                    roles=frozenset({ProjectionRole.FILTERABLE}),
                ),
            ],
            [],
        )
        engine.write(
            [
                _provenanced_node(
                    "orb-1",
                    "hohmann transfer orbit delta-v calculation for interplanetary trajectory",
                    "rev-orb-1",
                    group_id="astro",
                ),
                _provenanced_node(
                    "orb-2",
                    "bi-elliptic orbital transfer maneuver and spacecraft propulsion trajectory",
                    "rev-orb-2",
                    group_id="astro",
                ),
                _provenanced_node(
                    "bot-1",
                    "botanical taxonomy of alpine wildflowers in rocky soil",
                    "rev-bot-1",
                    group_id="botany",
                ),
            ]
        )
        engine.drain(timeout_s=60)

        captured_vec = tuple(engine.embed(query))
        base_res = engine.search(query, view=fixed_view, explain=True)
        base_collapse = engine.search(
            query,
            view=fixed_view,
            explain=True,
            collapse=CollapseOptions(collapse_by="group_id", max_per_group=1),
        )
        base_frozen = engine.freeze_read_context(ReadContextV1(view=fixed_view))
        base_ev = engine.search_with_evidence(
            EvidenceSearchRequestV1(
                query=query,
                context=base_frozen,
                include_explanation=True,
                collapse=CollapseOptions(collapse_by="group_id", max_per_group=1),
            )
        )
    finally:
        engine.close()

    # Snapshot durable profile row before provider-free reads to verify zero mutation.
    conn = sqlite3.connect(str(db_path))
    try:
        profile_before = conn.execute(
            "SELECT profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode "
            "FROM _fathomdb_embedder_profiles WHERE profile = 'default'"
        ).fetchone()
    finally:
        conn.close()

    none_engine = Engine.open(str(db_path), use_default_embedder=False)
    try:
        qv = _valid_qv(captured_vec)
        none_res = none_engine.search(query, view=fixed_view, explain=True, query_vector=qv)
        assert none_res.degradations is None
        assert none_res.explanation is not None
        assert any(p.vector_rank is not None for p in none_res.explanation.per_hit)
        assert [h.id for h in none_res.results] == [h.id for h in base_res.results]
        assert [h.score for h in none_res.results] == [h.score for h in base_res.results]

        none_collapse = none_engine.search(
            query,
            view=fixed_view,
            explain=True,
            collapse=CollapseOptions(collapse_by="group_id", max_per_group=1),
            query_vector=qv,
        )
        assert none_collapse.degradations is None
        assert none_collapse.grouping is not None
        assert [h.id for h in none_collapse.results] == [h.id for h in base_collapse.results]
        assert [h.score for h in none_collapse.results] == [h.score for h in base_collapse.results]

        frozen = none_engine.freeze_read_context(ReadContextV1(view=fixed_view))
        frozen_res = none_engine.search_frozen(query, frozen, explain=True, query_vector=qv)
        assert frozen_res.degradations is None
        assert [h.id for h in frozen_res.results] == [h.id for h in base_res.results]
        assert [h.score for h in frozen_res.results] == [h.score for h in base_res.results]

        ev_res = none_engine.search_with_evidence(
            EvidenceSearchRequestV1(
                query=query,
                context=frozen,
                include_explanation=True,
                collapse=CollapseOptions(collapse_by="group_id", max_per_group=1),
                query_vector=qv,
            )
        )
        assert ev_res.search_result.degradations is None
        assert ev_res.search_result.grouping is not None
        assert [h.id for h in ev_res.search_result.results] == [
            h.id for h in base_ev.search_result.results
        ]
        resolved = none_engine.resolve_evidence(
            EvidenceResolveRequestV1(
                evidence_ref=ev_res.evidence[0].evidence_ref,
                context=frozen,
            )
        )
        assert resolved.artifact_revision_id == ev_res.evidence[0].artifact_revision_id

        # Preexisting Blocked backlog truthfulness: writing a new node while
        # use_default_embedder=False creates Blocked dense backlog that MUST
        # remain Blocked before and after a successful query_vector search.
        none_engine.write(
            [
                _provenanced_node(
                    "orb-blocked",
                    "unembedded orbital mechanics addendum awaiting provider",
                    "rev-orb-blocked",
                    group_id="astro",
                )
            ]
        )
        readiness_before = read.embedding_readiness(none_engine)
        assert readiness_before.state == "blocked"
        assert readiness_before.pending_count >= 1

        after_backlog = none_engine.search(query, view=fixed_view, query_vector=qv)
        assert after_backlog.degradations is None
        readiness_after = read.embedding_readiness(none_engine)
        assert readiness_after.state == "blocked"
        assert readiness_after.pending_count == readiness_before.pending_count
    finally:
        none_engine.close()

    conn = sqlite3.connect(str(db_path))
    try:
        profile_after = conn.execute(
            "SELECT profile, name, revision, dimension, mean_vec, chunk_rows, quant_mode "
            "FROM _fathomdb_embedder_profiles WHERE profile = 'default'"
        ).fetchone()
    finally:
        conn.close()
    assert profile_after == profile_before


def test_graph_or_edge_frozen_drift_precedes_option_and_query_vector_validation(
    tmp_path: Path,
) -> None:
    db_path = tmp_path / "py-s50-graph-drift.sqlite"
    engine = Engine.open(str(db_path), use_default_embedder=False)
    try:
        engine.write(
            [
                {
                    "kind": "Doc",
                    "body": "alpha glacier beacon",
                    "logical_id": "doc-1",
                    "source_id": "src-doc-1",
                    "valid_from": 100,
                    "valid_until": 4_000_000_000,
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "rev-doc-1",
                        "source_version_id": "sv-doc-1",
                    },
                }
            ]
        )
        frozen = engine.freeze_read_context(
            ReadContextV1(
                view=ReadView(valid_as_of=1_700_000_000),
                eligibility=SearchFilter(kind="Doc"),
            )
        )
        # Disjoint edge write drifts GraphOrEdge surfaces while leaving SearchNoGraph valid.
        engine.write(
            [
                {
                    "edge": {
                        "kind": "supports",
                        "from": "doc-1",
                        "to": "doc-1",
                        "source_id": "src-edge-1",
                    }
                }
            ]
        )

        # Positive contrast: non-graph search_frozen succeeds.
        ok = engine.search_frozen("alpha", frozen, use_graph_arm=False)
        assert ok.results

        # (a) search_expand_frozen with collapse fails closed with StateDrifted first.
        with pytest.raises(FrozenReadError) as expand_exc:
            engine.search_expand_frozen("alpha", frozen, 1, collapse=CollapseOptions("doc_id"))
        assert expand_exc.value.reason == "state_drifted"

        # (b) search_frozen with use_graph_arm=True and bad query_vector fails closed with StateDrifted first.
        bad_qv = _valid_qv(tuple([0.0] * DEFAULT_DIM))
        with pytest.raises(FrozenReadError) as frozen_exc:
            engine.search_frozen("alpha", frozen, use_graph_arm=True, query_vector=bad_qv)
        assert frozen_exc.value.reason == "state_drifted"

        # (c) search_with_evidence with use_graph_arm=True and collapse fails closed with EvidenceUnavailable first.
        with pytest.raises(EvidenceError) as ev_exc:
            engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query="alpha",
                    context=frozen,
                    use_graph_arm=True,
                    collapse=CollapseOptions("doc_id"),
                )
            )
        assert ev_exc.value.reason == "evidence_unavailable"
        assert ev_exc.value.field_path == "/evidenceRef"
    finally:
        engine.close()
