"""Bounded grouping preserves typed quotas and diagnostics across real SDK reads."""

from __future__ import annotations

import json
from collections import Counter
from types import SimpleNamespace
from typing import Any

import pytest
from hypothesis import given, strategies as st

from fathomdb import (
    CollapseOptions,
    Engine,
    EvidenceSearchRequestV1,
    FrozenReadContextV1,
    GraphExpandRequestV1,
    GroupingDiagnostics,
    GroupingSourceDiagnostics,
    GroupingStageDiagnostics,
    ProjectionRole,
    ProjectionSpec,
    ReadContextV1,
    ReadView,
    graph,
)
from fathomdb._sdk_evidence import _map_native_evidence_search
from fathomdb._sdk_grouping import map_native_grouping, validate_collapse
from fathomdb._sdk_search import _map_native_search_result
from fathomdb.errors import EvidenceError, FrozenReadError, InvalidArgumentError


class _CountingProxy:
    """Proxy recording attribute accesses to catch repeated native PyO3 getter clones."""

    def __init__(self, target: dict[str, Any], counts: Counter[str], prefix: str) -> None:
        object.__setattr__(self, "_target", target)
        object.__setattr__(self, "_counts", counts)
        object.__setattr__(self, "_prefix", prefix)

    def __getattr__(self, name: str) -> Any:
        target = object.__getattribute__(self, "_target")
        counts = object.__getattribute__(self, "_counts")
        prefix = object.__getattribute__(self, "_prefix")
        counts[f"{prefix}.{name}"] += 1
        if name not in target:
            raise AttributeError(name)
        return target[name]


@given(
    st.text(
        alphabet=st.characters(blacklist_categories=("Cs",), blacklist_characters="\x00\x1e"),
        min_size=1,
        max_size=60,
    ),
    st.integers(min_value=1, max_value=100),
)
def test_collapse_codec_is_closed_and_preserves_utf8(name: str, quota: int) -> None:
    encoded = validate_collapse(CollapseOptions(name, quota))
    assert encoded is not None
    assert json.loads(encoded) == {"collapse_by": name, "max_per_group": quota}


@pytest.mark.parametrize("name", ["", "a\x00b", "a\x1eb", "\ud800", "é" * 2049])
def test_invalid_collapse_name_refuses(name: str) -> None:
    with pytest.raises(InvalidArgumentError):
        validate_collapse(CollapseOptions(name))


@pytest.mark.parametrize("quota", [True, 1.5, 0, 101, 2**53, None])
def test_invalid_collapse_quota_refuses(quota: object) -> None:
    with pytest.raises((TypeError, InvalidArgumentError)):
        validate_collapse(CollapseOptions("doc_id", quota))  # type: ignore[arg-type]


def test_map_native_grouping_preserves_absent_and_null_counters() -> None:
    assert map_native_grouping(SimpleNamespace(grouping_json=None)) is None
    raw = {
        "schema_version": 1,
        "policy_id": "grouped_v1",
        "max_per_group": 2,
        "sources": [
            {
                "source": "vector",
                "eligible_observations": None,
                "retained_candidates": 3,
                "resident_groups": 2,
                "domain_complete": False,
                "stop_reason": "budget_exhausted",
            }
        ],
        "stages": [
            {
                "stage": "fusion",
                "considered": None,
                "retained": 2,
                "resident_groups": 2,
                "pruned": None,
            }
        ],
        "returned_rows": 2,
        "returned_groups": 2,
        "selection_pruned": None,
        "source_domains_complete": False,
    }
    mapped = map_native_grouping(SimpleNamespace(grouping_json=json.dumps(raw)))
    assert mapped == GroupingDiagnostics(
        schema_version=1,
        policy_id="grouped_v1",
        max_per_group=2,
        sources=[
            GroupingSourceDiagnostics(
                source="vector",
                eligible_observations=None,
                retained_candidates=3,
                resident_groups=2,
                domain_complete=False,
                stop_reason="budget_exhausted",
            )
        ],
        stages=[
            GroupingStageDiagnostics(
                stage="fusion",
                considered=None,
                retained=2,
                resident_groups=2,
                pruned=None,
            )
        ],
        returned_rows=2,
        returned_groups=2,
        selection_pruned=None,
        source_domains_complete=False,
    )


def test_native_search_and_evidence_mappers_read_each_getter_at_most_once() -> None:
    counts: Counter[str] = Counter()
    hit_id = _CountingProxy({"space": "logical", "value": "n:0"}, counts, "hit0.id")
    hit = _CountingProxy(
        {
            "id": hit_id,
            "kind": "doc",
            "body": "needle body",
            "score": 0.5,
            "branch": "text",
            "source_id": "group-test",
            "ce_score": None,
            "properties": {"doc_id": "a"},
        },
        counts,
        "hit0",
    )
    trace = _CountingProxy(
        {
            "query_chars": 6,
            "k": 10,
            "rerank_depth": 0,
            "pool_n": 0,
            "alpha": 0.3,
            "use_graph_arm": False,
            "recency": False,
            "embedder_id": "",
            "ce_active": False,
            "vector_hits": 0,
            "text_hits": 1,
            "graph_hits": 0,
            "dropped_edge_hits": 0,
            "stop_words_sha256": "0" * 64,
        },
        counts,
        "trace",
    )
    per_hit = _CountingProxy(
        {
            "id": 1,
            "arm": "text",
            "vector_rank": None,
            "text_rank": 0,
            "graph_rank": None,
            "fused_score": 0.5,
            "ce_score": None,
            "blended": 0.5,
            "importance": None,
            "confidence": None,
            "graph_seed_source": None,
            "graph_hop_depth": None,
            "vector_cosine": None,
            "structural": None,
        },
        counts,
        "explain0",
    )
    explanation = _CountingProxy(
        {"trace": trace, "per_hit": [per_hit], "correlation_id": "q1-0"},
        counts,
        "explanation",
    )
    grouping_json = json.dumps(
        {
            "schema_version": 1,
            "policy_id": "grouped_v1",
            "max_per_group": 1,
            "sources": [],
            "stages": [],
            "returned_rows": 1,
            "returned_groups": 1,
            "selection_pruned": False,
            "source_domains_complete": True,
        }
    )
    search_res = _CountingProxy(
        {
            "projection_cursor": 42,
            "soft_fallback": None,
            "results": [hit],
            "explanation": explanation,
            "degradations": None,
            "snippets": None,
            "hints": None,
            "ce_observations_json": None,
            "grouping_json": grouping_json,
        },
        counts,
        "search",
    )
    ev_entry = _CountingProxy(
        {
            "schema_version": 1,
            "result_index": 0,
            "artifact_revision_id": "rev-0",
            "evidence_ref": "ev1:tok",
        },
        counts,
        "ev0",
    )
    ev_res = _CountingProxy(
        {"schema_version": 1, "search_result": search_res, "evidence": [ev_entry]},
        counts,
        "evidence_res",
    )

    mapped = _map_native_evidence_search(ev_res)
    assert mapped.search_result.results[0].id.value == "n:0"
    assert mapped.search_result.results[0].properties == {"doc_id": "a"}
    assert mapped.search_result.grouping is not None
    assert mapped.search_result.explanation is not None
    assert mapped.search_result.explanation.trace.dropped_edge_hits == 0
    repeated = {k: v for k, v in counts.items() if v > 1}
    assert repeated == {}, f"native getters accessed more than once: {repeated}"

    # Verify standalone _map_native_search_result also accesses every getter at most once.
    counts2: Counter[str] = Counter()
    hit2 = _CountingProxy(
        {
            "id": _CountingProxy({"space": "logical", "value": "n:1"}, counts2, "hit.id"),
            "kind": "doc",
            "body": "body",
            "score": 0.25,
            "branch": "text",
            "source_id": None,
            "ce_score": None,
            "properties": {"doc_id": "b"},
        },
        counts2,
        "hit",
    )
    res2 = _CountingProxy(
        {
            "projection_cursor": 7,
            "soft_fallback": None,
            "results": [hit2],
            "explanation": None,
            "degradations": None,
            "snippets": None,
            "hints": None,
            "ce_observations_json": None,
            "grouping_json": grouping_json,
        },
        counts2,
        "res",
    )
    mapped2 = _map_native_search_result(res2)
    assert mapped2.results[0].id.value == "n:1"
    assert {k: v for k, v in counts2.items() if v > 1} == {}

    # Preserve existing exception behavior for corrupt explanation and corrupt evidence.
    with pytest.raises(ValueError, match="invalid explanation response at /perHit"):
        _map_native_search_result(
            SimpleNamespace(
                projection_cursor=1,
                soft_fallback=None,
                results=[],
                explanation=SimpleNamespace(
                    trace=SimpleNamespace(
                        query_chars=1,
                        k=1,
                        rerank_depth=0,
                        pool_n=0,
                        alpha=0.3,
                        use_graph_arm=False,
                        recency=False,
                        embedder_id="",
                        ce_active=False,
                        vector_hits=0,
                        text_hits=0,
                        graph_hits=0,
                        dropped_edge_hits=0,
                        stop_words_sha256="",
                    ),
                    per_hit=[SimpleNamespace()],
                    correlation_id="q1-0",
                ),
            )
        )
    with pytest.raises(EvidenceError):
        _map_native_evidence_search(SimpleNamespace(schema_version=2))


def test_grouping_routes_refusals_and_reusable_frozen_context(db_path: str) -> None:
    engine = Engine.open(db_path)
    try:
        engine.configure_projections(
            [
                ProjectionSpec(
                    name="doc_id",
                    roles=frozenset({ProjectionRole.FILTERABLE}),
                    entity_class="node",
                ),
                ProjectionSpec(
                    name="title",
                    roles=frozenset({ProjectionRole.SEARCHABLE}),
                    entity_class="node",
                    fts=True,
                ),
            ]
        )
        engine.write(
            [
                {
                    "logical_id": f"n:{i}",
                    "kind": "doc",
                    "body": "collapseparityneedle",
                    "source_id": "group-test",
                    "properties": {**props, "title": "collapseparityneedle title"},
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": f"group-r{i}",
                        "source_version_id": f"group-v{i}",
                    },
                }
                for i, props in enumerate([{"doc_id": "a"}, {"doc_id": "a"}, {"doc_id": "b"}, {}, {}])
            ]
        )
        collapse = CollapseOptions("doc_id")
        frozen = engine.freeze_read_context(ReadContextV1())

        # Ungrouped calls keep grouping=None.
        assert engine.search_text_only("collapseparityneedle").grouping is None
        assert engine.search("collapseparityneedle").grouping is None
        assert engine.search_frozen("collapseparityneedle", frozen).grouping is None
        assert engine.search_projected_text("collapseparityneedle", "title").grouping is None

        # All five supported routes honor CollapseOptions and emit GroupingDiagnostics.
        ordinary = engine.search("collapseparityneedle", explain=True, collapse=collapse)
        text_only = engine.search_text_only("collapseparityneedle", collapse=collapse)
        frozen_res = engine.search_frozen("collapseparityneedle", frozen, explain=True, collapse=collapse)
        projected = engine.search_projected_text("collapseparityneedle", "title", collapse=collapse)
        evidence = engine.search_with_evidence(
            EvidenceSearchRequestV1(query="collapseparityneedle", context=frozen, collapse=collapse)
        )

        for result in (ordinary, text_only, frozen_res, projected, evidence.search_result):
            receipt = result.grouping
            assert receipt is not None
            assert receipt.policy_id == "grouped_v1"
            assert receipt.returned_rows == receipt.returned_groups == len(result.results) == 4
            assert isinstance(receipt.source_domains_complete, bool)
            assert (
                sum(
                    hit.properties is not None and hit.properties.get("doc_id") == "a"
                    for hit in result.results
                )
                == 1
            )
            assert not hasattr(receipt, "same_grouped_sequence")

        assert ordinary.explanation is not None
        assert ordinary.explanation.trace.dropped_edge_hits == 0
        assert frozen_res.explanation is not None
        assert frozen_res.explanation.trace.dropped_edge_hits == 0
        assert len(evidence.evidence) == 4

        # Explicit GraphArm and view refusals across ordinary, frozen, and evidence routes.
        with pytest.raises(InvalidArgumentError):
            engine.search("collapseparityneedle", collapse=collapse, use_graph_arm=True)
        with pytest.raises(InvalidArgumentError):
            engine.search_frozen("collapseparityneedle", frozen, collapse=collapse, use_graph_arm=True)
        with pytest.raises(InvalidArgumentError):
            engine.search_with_evidence(
                EvidenceSearchRequestV1(
                    query="collapseparityneedle",
                    context=frozen,
                    use_graph_arm=True,
                    collapse=collapse,
                )
            )
        with pytest.raises(InvalidArgumentError):
            engine.search_text_only(
                "collapseparityneedle",
                collapse=collapse,
                view=ReadView(include_inactive=True),
            )
        with pytest.raises(InvalidArgumentError):
            engine.search_text_only(
                "collapseparityneedle",
                collapse=collapse,
                view=ReadView(include_superseded=True),
            )

        # Explicit search_expand & search_expand_frozen collapse refusals.
        with pytest.raises(InvalidArgumentError):
            graph.search_expand(engine, "collapseparityneedle", 1, collapse=collapse)
        with pytest.raises(InvalidArgumentError):
            engine.search_expand_frozen("collapseparityneedle", frozen, 1, collapse=collapse)

        # Malformed frozen context still precedes collapse refusal on frozen expand.
        malformed = FrozenReadContextV1(
            schema_version=frozen.schema_version,
            effective_valid_at=frozen.effective_valid_at,
            context=frozen.context,
            token=frozen.token + "0",
        )
        with pytest.raises(FrozenReadError, match="token_malformed"):
            engine.search_expand_frozen("collapseparityneedle", malformed, 1, collapse=collapse)

        # Reusable active frozen context still succeeds after refused calls.
        reused_expand = engine.search_expand_frozen("collapseparityneedle", frozen, 0)
        assert len(reused_expand.search_hits) == 5
        reused_grouped = engine.search_frozen("collapseparityneedle", frozen, collapse=collapse)
        assert reused_grouped.grouping is not None
        assert reused_grouped.grouping.returned_rows == 4

        # Standalone graph closed argument lists and lexical CE refusals remain intact.
        with pytest.raises(TypeError):
            graph.neighbors(engine, "n:0", 1, collapse=collapse)  # type: ignore[call-arg]
        with pytest.raises(TypeError):
            GraphExpandRequestV1(collapse=collapse)  # type: ignore[call-arg]
        with pytest.raises(TypeError):
            engine.search_text_only("collapseparityneedle", ce_observations=True)  # type: ignore[call-arg]
        with pytest.raises(TypeError):
            engine.search_projected_text("collapseparityneedle", "title", ce_observations=True)  # type: ignore[call-arg]
    finally:
        engine.close()
