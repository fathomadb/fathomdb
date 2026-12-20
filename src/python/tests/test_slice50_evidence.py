"""Slice 50 source-complete evidence through the installed Python surface."""

from __future__ import annotations

import hashlib
from collections.abc import Callable
from types import SimpleNamespace

import fathomdb
import pytest  # pyright: ignore[reportMissingImports]
from fathomdb.engine import _map_native_evidence_search, _map_native_resolved_evidence
from fathomdb.errors import InvalidArgumentError


def _native_resolved_fixture() -> SimpleNamespace:
    return SimpleNamespace(
        schema_version=1,
        logical_id="claim",
        artifact_revision_id="claim-r1",
        source_id="source",
        source_version_id="source-v1",
        source_revision_id="source-r1",
        locator_kind="whole_body",
        locator_start_inclusive=None,
        locator_end_exclusive=None,
        canonical_source_body="source bytes",
        evidence_text="source bytes",
        canonical_source_hash="00",
        effective_valid_at=1,
        artifact_lifecycle_kind="node",
        artifact_lifecycle_state="active",
        artifact_superseded=False,
        artifact_valid_at_effective=None,
        source_lifecycle_state="active",
        projection_origin=SimpleNamespace(
            schema_version=1,
            artifact_class="node",
            representative_arm="text",
            projection_generation_id="generation",
            graph_origin_kind=None,
            graph_edge_artifact_revision_id=None,
            graph_hop_count=None,
        ),
        retrieval_contribution=SimpleNamespace(
            schema_version=1,
            vector_rank=None,
            text_rank=0,
            graph_rank=None,
            fused_score=1.0,
            ce_score=None,
            blended_score=1.0,
            importance=None,
            confidence=None,
        ),
        dependency=SimpleNamespace(
            schema_version=1,
            dependency_id="dependency",
            source_revision_id="source-r1",
            derived_revision_id="claim-r1",
            registered_dependency_generation="1",
        ),
    )


def test_search_and_resolve_exact_source_evidence(db_path: str) -> None:
    source_body = "canonical evidence bytes"
    engine = fathomdb.Engine.open(db_path, use_default_embedder=False)
    engine.write(
        [
            {
                "kind": "document",
                "body": source_body,
                "source_id": "python-evidence-source",
                "logical_id": "python-source",
                "provenance": {
                    "schema_version": 1,
                    "role": "canonical",
                    "artifact_revision_id": "python-source-r1",
                    "source_version_id": "python-version-r1",
                },
            },
            {
                "kind": "fact",
                "body": "pythonevidenceneedle",
                "source_id": "python-evidence-source",
                "logical_id": "python-claim",
                "provenance": {
                    "schema_version": 1,
                    "role": "derived",
                    "artifact_revision_id": "python-claim-r1",
                    "source_version_id": "python-version-r1",
                    "source_revision_id": "python-source-r1",
                    "source_locator": {"kind": "whole_body"},
                    "canonical_source_hash": {
                        "algorithm": "sha256",
                        "digest_hex": hashlib.sha256(source_body.encode()).hexdigest(),
                    },
                },
            },
        ]
    )
    frozen = engine.freeze_read_context(fathomdb.ReadContextV1())
    result = engine.search_with_evidence(
        fathomdb.EvidenceSearchRequestV1(
            query="pythonevidenceneedle",
            context=frozen,
            include_explanation=False,
        )
    )
    assert result.search_result.results[0].body == "pythonevidenceneedle"
    assert result.search_result.explanation is None
    assert result.evidence[0].result_index == 0
    assert result.evidence[0].artifact_revision_id == "python-claim-r1"

    resolved = engine.resolve_evidence(
        fathomdb.EvidenceResolveRequestV1(
            evidence_ref=result.evidence[0].evidence_ref,
            context=frozen,
        )
    )
    assert resolved.canonical_source_body == source_body
    assert resolved.evidence_text == source_body
    assert resolved.source_revision_id == "python-source-r1"
    assert resolved.projection_origin.representative_arm == "text"
    engine.close()


def test_evidence_explanation_maps_and_disabled_control_is_unchanged(db_path: str) -> None:
    source_body = "canonical explanation evidence"
    engine = fathomdb.Engine.open(db_path, use_default_embedder=False)
    engine.write(
        [
            {
                "kind": "document",
                "body": source_body,
                "source_id": "python-explanation-source",
                "logical_id": "python-explanation-source",
                "provenance": {
                    "schema_version": 1,
                    "role": "canonical",
                    "artifact_revision_id": "python-explanation-source-r1",
                    "source_version_id": "python-explanation-version-r1",
                },
            },
            {
                "kind": "fact",
                "body": "pythonevidenceexplanationneedle",
                "source_id": "python-explanation-source",
                "logical_id": "python-explanation-claim",
                "provenance": {
                    "schema_version": 1,
                    "role": "derived",
                    "artifact_revision_id": "python-explanation-claim-r1",
                    "source_version_id": "python-explanation-version-r1",
                    "source_revision_id": "python-explanation-source-r1",
                    "source_locator": {"kind": "whole_body"},
                    "canonical_source_hash": {
                        "algorithm": "sha256",
                        "digest_hex": hashlib.sha256(source_body.encode()).hexdigest(),
                    },
                },
            },
        ]
    )
    frozen = engine.freeze_read_context(fathomdb.ReadContextV1())
    plain = engine.search_with_evidence(
        fathomdb.EvidenceSearchRequestV1(
            query="pythonevidenceexplanationneedle",
            context=frozen,
            include_explanation=False,
        )
    )
    explained = engine.search_with_evidence(
        fathomdb.EvidenceSearchRequestV1(
            query="pythonevidenceexplanationneedle",
            context=frozen,
            include_explanation=True,
        )
    )

    assert plain.search_result.explanation is None
    assert explained.search_result.explanation is not None
    assert explained.search_result.explanation.correlation_id.startswith("x")
    assert plain.search_result.results == explained.search_result.results
    assert [entry.artifact_revision_id for entry in plain.evidence] == [
        entry.artifact_revision_id for entry in explained.evidence
    ]
    engine.close()


def test_unsupported_evidence_schema_is_typed(db_path: str) -> None:
    engine = fathomdb.Engine.open(db_path, use_default_embedder=False)
    frozen = engine.freeze_read_context(fathomdb.ReadContextV1())

    with pytest.raises(fathomdb.EvidenceError) as raised:
        engine.search_with_evidence(
            fathomdb.EvidenceSearchRequestV1(
                query="needle",
                context=frozen,
                schema_version=2,
            )
        )

    assert raised.value.reason == "unsupported_schema_version"
    assert raised.value.field_path == "/schemaVersion"

    tampered = fathomdb.FrozenReadContextV1(
        effective_valid_at=frozen.effective_valid_at,
        context=frozen.context,
        token=f"{frozen.token}0",
    )
    with pytest.raises(fathomdb.EvidenceError) as unavailable:
        engine.search_with_evidence(
            fathomdb.EvidenceSearchRequestV1(query="needle", context=tampered)
        )
    assert unavailable.value.reason == "evidence_unavailable"
    assert unavailable.value.field_path == "/evidenceRef"

    with pytest.raises(InvalidArgumentError, match="rerank_depth must be >= 0"):
        engine.search_with_evidence(
            fathomdb.EvidenceSearchRequestV1(
                query="needle",
                context=frozen,
                rerank_depth=-1,
            )
        )
    with pytest.raises(InvalidArgumentError, match="rerank_depth must be <= 4294967295"):
        engine.search_with_evidence(
            fathomdb.EvidenceSearchRequestV1(
                query="needle",
                context=frozen,
                rerank_depth=2**32,
            )
        )
    engine.close()


def test_unknown_native_evidence_versions_fail_closed() -> None:
    for mapper, native in [
        (_map_native_evidence_search, SimpleNamespace(schema_version=2)),
        (_map_native_resolved_evidence, SimpleNamespace(schema_version=2)),
    ]:
        with pytest.raises(fathomdb.EvidenceError) as raised:
            mapper(native)
        assert raised.value.reason == "unsupported_schema_version"
        assert raised.value.field_path == "/schemaVersion"


@pytest.mark.parametrize(
    ("mutate", "field_path"),
    [
        (lambda value: setattr(value, "locator_kind", "words"), "/locator/kind"),
        (
            lambda value: setattr(value.retrieval_contribution, "fused_score", float("nan")),
            "/retrievalContribution/fusedScore",
        ),
        (
            lambda value: setattr(value.retrieval_contribution, "fused_score", None),
            "/retrievalContribution/fusedScore",
        ),
        (
            lambda value: setattr(value.retrieval_contribution, "blended_score", None),
            "/retrievalContribution/blendedScore",
        ),
        (
            lambda value: setattr(value.projection_origin, "artifact_class", "edge"),
            "/projectionOrigin/artifactClass",
        ),
        (
            lambda value: setattr(value, "artifact_superseded", 1),
            "/artifactLifecycle/superseded",
        ),
        (
            lambda value: (
                setattr(value.projection_origin, "representative_arm", "graph_arm"),
                setattr(value.projection_origin, "graph_origin_kind", "edge_seed"),
                setattr(
                    value.projection_origin,
                    "graph_edge_artifact_revision_id",
                    1,
                ),
            ),
            "/projectionOrigin/graphOrigin/edgeArtifactRevisionId",
        ),
        (
            lambda value: (
                setattr(value.projection_origin, "representative_arm", "graph_arm"),
                setattr(value.projection_origin, "graph_origin_kind", "entity_seed"),
            ),
            "/projectionOrigin/graphOrigin/kind",
        ),
        (
            lambda value: setattr(value.dependency, "registered_dependency_generation", "01"),
            "/dependency/registeredDependencyGeneration",
        ),
        (
            lambda value: (
                setattr(value, "locator_kind", "utf8_bytes"),
                setattr(value, "locator_start_inclusive", 2**64),
                setattr(value, "locator_end_exclusive", 2**64),
            ),
            "/locator/startInclusive",
        ),
        (
            lambda value: (
                setattr(value, "locator_kind", "utf8_bytes"),
                setattr(value, "locator_start_inclusive", "1"),
                setattr(value, "locator_end_exclusive", 2),
            ),
            "/locator/startInclusive",
        ),
    ],
)
def test_unknown_unions_and_invalid_numerics_fail_closed(
    mutate: Callable[[SimpleNamespace], None], field_path: str
) -> None:
    value = _native_resolved_fixture()
    mutate(value)
    with pytest.raises(fathomdb.EvidenceError) as raised:
        _map_native_resolved_evidence(value)
    assert raised.value.reason == "evidence_corrupt"
    assert raised.value.field_path == field_path


def test_utf8_bytes_resolved_evidence_locator_uses_decimal_strings_and_packs(
    db_path: str,
) -> None:
    """Slice 57 regression: ResolvedEvidenceV1.locator utf8_bytes offsets must be
    canonical decimal strings per Utf8BytesSourceLocator so resolved records pass
    directly into pack_evidence and map_ce_winner_to_evidence."""
    fixture = _native_resolved_fixture()
    fixture.properties = None
    fixture.locator_kind = "utf8_bytes"
    fixture.locator_start_inclusive = 1
    fixture.locator_end_exclusive = 7
    mapped = _map_native_resolved_evidence(fixture)
    assert mapped.locator["kind"] == "utf8_bytes"
    assert mapped.locator == {
        "kind": "utf8_bytes",
        "start_inclusive": "1",
        "end_exclusive": "7",
    }
    assert isinstance(mapped.locator["start_inclusive"], str)
    assert isinstance(mapped.locator["end_exclusive"], str)

    source_body = "prefix :: target utf8 span :: suffix"
    start_b = len("prefix :: ".encode("utf-8"))
    end_b = start_b + len("target utf8 span".encode("utf-8"))
    engine = fathomdb.Engine.open(db_path, use_default_embedder=False)
    try:
        engine.write(
            [
                {
                    "kind": "document",
                    "body": source_body,
                    "source_id": "utf8-locator-source",
                    "logical_id": "utf8-locator-src-node",
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": "utf8-src-r1",
                        "source_version_id": "utf8-sv-1",
                    },
                },
                {
                    "kind": "chunk",
                    "body": "target utf8 span unique_pack_probe",
                    "source_id": "utf8-locator-source",
                    "logical_id": "utf8-locator-chunk-node",
                    "provenance": {
                        "schema_version": 1,
                        "role": "derived",
                        "artifact_revision_id": "utf8-chk-r1",
                        "source_version_id": "utf8-sv-1",
                        "source_revision_id": "utf8-src-r1",
                        "source_locator": {
                            "kind": "utf8_bytes",
                            "start_inclusive": str(start_b),
                            "end_exclusive": str(end_b),
                        },
                        "canonical_source_hash": {
                            "algorithm": "sha256",
                            "digest_hex": hashlib.sha256(source_body.encode("utf-8")).hexdigest(),
                        },
                    },
                },
            ]
        )
        engine.drain(timeout_s=10)
        frozen = engine.freeze_read_context(fathomdb.ReadContextV1())
        ev_search = engine.search_with_evidence(
            fathomdb.EvidenceSearchRequestV1(
                query="unique_pack_probe",
                context=frozen,
                limit=5,
            )
        )
        assert len(ev_search.evidence) == 1
        resolved = engine.resolve_evidence(
            fathomdb.EvidenceResolveRequestV1(
                evidence_ref=ev_search.evidence[0].evidence_ref,
                context=frozen,
            )
        )
        assert resolved.locator["kind"] == "utf8_bytes"
        assert resolved.locator == {
            "kind": "utf8_bytes",
            "start_inclusive": str(start_b),
            "end_exclusive": str(end_b),
        }
        assert isinstance(resolved.locator["start_inclusive"], str)
        assert isinstance(resolved.locator["end_exclusive"], str)
        packed = fathomdb.pack_evidence(
            [fathomdb.EvidencePackInput(ev_search.evidence[0].evidence_ref, resolved)],
            fathomdb.EvidencePackOptions(budget_bytes=256),
        )
        assert len(packed.entries) == 1
        entry = packed.entries[0]
        assert entry.status == "emitted"
        assert entry.source_start_byte == start_b
        assert entry.source_end_byte == end_b
        assert entry.rendered_start_byte is not None and entry.rendered_end_byte is not None
        assert (
            packed.text.encode("utf-8")[entry.rendered_start_byte:entry.rendered_end_byte]
            == b"target utf8 span"
        )
    finally:
        engine.close()
