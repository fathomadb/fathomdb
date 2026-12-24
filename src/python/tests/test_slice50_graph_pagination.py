"""Slice 50 (0.8.39 GRAPH-PAGINATION-1F / ADR #113) — Python graph pagination & truthfulness."""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from fathomdb import (
    CurrentGraphReadContextV1,
    Engine,
    FrozenGraphReadContextV1,
    FrozenReadError,
    GraphEvidenceResolveRequestV1,
    GraphExpansionError,
    GraphExpandRequestV1,
    GraphExplicitSeedV1,
    GraphNeighborsPageV1,
    IdSpace,
    PageError,
    ReadContextV1,
    ReadView,
    graph,
)
from fathomdb._sdk_graph import _map_native_graph_expand_result
from fathomdb.errors import InvalidArgumentError


def _node(logical_id: str, kind: str = "leaf", body: str | None = None) -> dict[str, Any]:
    return {
        "kind": kind,
        "body": body or f"body {logical_id}",
        "source_id": "src:s50-py",
        "logical_id": logical_id,
    }


def _edge(logical_id: str, src: str, dst: str, kind: str = "link") -> dict[str, Any]:
    return {
        "edge": {
            "kind": kind,
            "from": src,
            "to": dst,
            "source_id": "src:s50-py",
            "logical_id": logical_id,
        }
    }


def _base_native_expand_result() -> SimpleNamespace:
    fixture = json.loads(
        (
            Path(__file__).resolve().parents[3]
            / "dev"
            / "fixtures"
            / "slice60-graph-expand-conformance-v1.json"
        ).read_text(encoding="utf-8")
    )["response"]

    def convert(value: Any) -> Any:
        if isinstance(value, list):
            return [convert(item) for item in value]
        if isinstance(value, dict):
            return SimpleNamespace(
                **{
                    re.sub(r"(?<!^)(?=[A-Z])", "_", key).lower(): convert(item)
                    for key, item in value.items()
                }
            )
        return value

    ns = convert(fixture)
    assert isinstance(ns, SimpleNamespace)
    return ns


def test_graph_neighbors_paginates_past_50_and_enforces_tamper_and_drift(tmp_path: Path) -> None:
    db = str(tmp_path / "neighbors_120.sqlite")
    engine = Engine.open(db, use_default_embedder=False)
    try:
        writes: list[dict[str, Any]] = [_node("hub", kind="hub")]
        for i in range(120):
            lid = f"n:{i:03d}"
            writes.append(_node(lid))
            writes.append(_edge(f"e:{i:03d}", "hub", lid))
        engine.write(writes)

        # Default limit = 50 -> 3 pages (50 + 50 + 20)
        seen: list[str] = []
        cursor: str | None = None
        pages = 0
        while True:
            page = graph.neighbors(engine, "hub", depth=1, direction="outgoing", cursor=cursor)
            assert isinstance(page, GraphNeighborsPageV1)
            assert page.schema_version == 1
            pages += 1
            seen.extend(n.logical_id for n in page.nodes)
            if page.complete:
                assert page.truncation_reason is None
                assert page.next_cursor is None
                break
            assert page.truncation_reason == "result_limit"
            assert page.next_cursor is not None
            assert page.next_cursor.startswith("fdbgc1.")
            cursor = page.next_cursor
        assert pages == 3
        expected = [f"n:{i:03d}" for i in range(120)]
        assert seen == expected

        # Single page at limit = 250 completes immediately.
        full = graph.neighbors(engine, "hub", depth=1, direction="outgoing", limit=250)
        assert full.complete is True
        assert full.truncation_reason is None
        assert full.next_cursor is None
        assert [n.logical_id for n in full.nodes] == expected

        # Limit & cursor validation
        for bad_limit in (0, 251, True, False):
            with pytest.raises(InvalidArgumentError):
                graph.neighbors(engine, "hub", 1, "outgoing", limit=bad_limit)  # type: ignore[arg-type]

        with pytest.raises(PageError) as empty_err:
            graph.neighbors(engine, "hub", 1, "outgoing", cursor="")
        assert empty_err.value.reason == "cursor_malformed"
        assert empty_err.value.field_path == "/cursor"

        # Multi-byte UTF-8 cursor exceeding 2,048 bytes (683 * 3 = 2049 bytes, < 2048 chars).
        with pytest.raises(PageError) as big_err:
            graph.neighbors(engine, "hub", 1, "outgoing", cursor="\u20ac" * 683)
        assert big_err.value.reason == "cursor_too_large"
        assert big_err.value.field_path == "/cursor"

        p1 = graph.neighbors(engine, "hub", 1, "outgoing", limit=10)
        assert p1.next_cursor is not None
        tampered = p1.next_cursor[:-1] + ("A" if p1.next_cursor[-1] != "A" else "B")
        with pytest.raises(PageError):
            graph.neighbors(engine, "hub", 1, "outgoing", limit=10, cursor=tampered)

        # Changing limit with an existing cursor fails closed with PageError.
        with pytest.raises(PageError):
            graph.neighbors(engine, "hub", 1, "outgoing", limit=20, cursor=p1.next_cursor)

        # Mid-pagination write drifts watermark -> FrozenReadError.
        engine.write([_node("n:999")])
        with pytest.raises(FrozenReadError):
            graph.neighbors(engine, "hub", 1, "outgoing", limit=10, cursor=p1.next_cursor)
    finally:
        engine.close()


def test_graph_neighbors_depth2_cte_cap_reports_incomplete_without_cursor(tmp_path: Path) -> None:
    db = str(tmp_path / "cte_cap.sqlite")
    engine = Engine.open(db, use_default_embedder=False)
    try:
        # 52 intermediates * 50 edges to a shared sink = 2600 depth-2 paths (> 2500 cte_cap)
        # collapsing to 53 unique nodes, or 52 intermediates * 50 edges to 5 shared sinks (< 50 unique?
        # 51 intermediates + 5 sinks = 56, so use 40 intermediates * 63 multi-edges to 1 sink = 2520 paths -> 41 unique nodes).
        writes: list[dict[str, Any]] = [_node("root", kind="hub"), _node("sink", kind="sink")]
        for i in range(40):
            mid = f"m:{i:02d}"
            writes.append(_node(mid, kind="mid"))
            writes.append(_edge(f"rm:{i:02d}", "root", mid))
            for j in range(63):
                writes.append(_edge(f"ms:{i:02d}:{j:02d}", mid, "sink", kind=f"k{j:02d}"))
        engine.write(writes)

        page = graph.neighbors(engine, "root", depth=2, direction="outgoing", limit=50)
        assert page.complete is False
        assert page.truncation_reason == "cte_cap"
        assert page.next_cursor is None
        assert len(page.nodes) <= 50
    finally:
        engine.close()


def test_graph_expand_pagination_evidence_and_drift(tmp_path: Path) -> None:
    db = str(tmp_path / "expand_65.sqlite")
    engine = Engine.open(db, use_default_embedder=False)
    try:
        root_body = "body root canonical"
        root_hash = hashlib.sha256(root_body.encode("utf-8")).hexdigest()
        writes: list[dict[str, Any]] = [
            {
                "kind": "hub",
                "body": root_body,
                "source_id": "src:s50-py",
                "logical_id": "root",
                "provenance": {
                    "schema_version": 1,
                    "role": "canonical",
                    "artifact_revision_id": "rev-root",
                    "source_version_id": "sv-root-1",
                },
            }
        ]
        for i in range(65):
            lid = f"t:{i:03d}"
            writes.append(
                {
                    "kind": "leaf",
                    "body": f"body {lid}",
                    "source_id": "src:s50-py",
                    "logical_id": lid,
                    "provenance": {
                        "schema_version": 1,
                        "role": "canonical",
                        "artifact_revision_id": f"rev-t-{i:03d}",
                        "source_version_id": f"sv-t-{i:03d}",
                    },
                }
            )
            writes.append(
                {
                    "edge": {
                        "kind": "link",
                        "from": "root",
                        "to": lid,
                        "source_id": "src:s50-py",
                        "logical_id": f"e:{i:03d}",
                        "confidence": 0.95,
                        "provenance": {
                            "schema_version": 1,
                            "role": "derived",
                            "artifact_revision_id": f"rev-e-{i:03d}",
                            "source_version_id": "sv-root-1",
                            "source_revision_id": "rev-root",
                            "source_locator": {"kind": "whole_body"},
                            "canonical_source_hash": {
                                "algorithm": "sha256",
                                "digest_hex": root_hash,
                            },
                        },
                    }
                }
            )
        engine.write(writes)

        def make_req(cursor: str | None = None) -> GraphExpandRequestV1:
            return GraphExpandRequestV1(
                schema_version=1,
                seed=GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=(IdSpace(space="logical", value="root"),),
                ),
                direction="outgoing",
                edge_kinds=(),
                target_kinds=(),
                context=CurrentGraphReadContextV1(
                    schema_version=1,
                    type="current",
                    context=ReadContextV1(view=ReadView()),
                ),
                max_depth=1,
                result_limit=20,
                max_work_units="1000",
                include_explanation=True,
                cursor=cursor,
            )

        collected: list[str] = []
        cursor: str | None = None
        pages = 0
        first_cursor: str | None = None
        while True:
            res = graph.expand(engine, make_req(cursor))
            assert res.schema_version == 2
            assert res.seeds[0].schema_version == 1
            if res.targets:
                assert res.targets[0].schema_version == 1
                assert res.targets[0].origin.schema_version == 1
            assert res.explanation is not None and res.explanation.schema_version == 1
            pages += 1
            collected.extend(t.logical_id for t in res.targets)
            if res.complete:
                assert res.truncation_reason is None
                assert res.next_cursor is None
                break
            assert res.truncation_reason == "result_limit"
            assert res.next_cursor is not None
            if first_cursor is None:
                first_cursor = res.next_cursor
            cursor = res.next_cursor

        assert pages == 4
        assert collected == [f"t:{i:03d}" for i in range(65)]

        # Frozen pagination with include_evidence=True across pages + evidence resolution
        frozen = engine.freeze_read_context(ReadContextV1(view=ReadView()))
        f_req = GraphExpandRequestV1(
            schema_version=1,
            seed=GraphExplicitSeedV1(
                schema_version=1,
                type="explicit",
                logical_ids=(IdSpace(space="logical", value="root"),),
            ),
            direction="outgoing",
            edge_kinds=(),
            target_kinds=(),
            context=FrozenGraphReadContextV1(schema_version=1, type="frozen", context=frozen),
            max_depth=1,
            result_limit=20,
            max_work_units="1000",
            include_explanation=False,
            include_evidence=True,
        )
        fp1 = graph.expand(engine, f_req)
        assert fp1.complete is False and fp1.next_cursor is not None
        assert fp1.evidence is not None and len(fp1.evidence.entries) == 20
        fp2 = graph.expand(
            engine,
            GraphExpandRequestV1(**{**f_req.__dict__, "cursor": fp1.next_cursor}),
        )
        assert len(fp2.targets) == 20
        assert fp2.evidence is not None and len(fp2.evidence.entries) == 20
        assert set(t.logical_id for t in fp1.targets).isdisjoint(t.logical_id for t in fp2.targets)
        resolved_p2 = engine.resolve_graph_evidence(
            GraphEvidenceResolveRequestV1(
                evidence_ref=fp2.evidence.entries[0].target_evidence_ref,
                context=frozen,
            )
        )
        assert resolved_p2.artifact_revision_id == "rev-t-020"

        with pytest.raises(PageError) as big_err:
            graph.expand(engine, make_req("\u20ac" * 683))
        assert big_err.value.reason == "cursor_too_large"
        assert big_err.value.field_path == "/cursor"

        # Mid-pagination write drifts watermark -> FrozenReadError.
        engine.write([_node("t:999")])
        with pytest.raises(FrozenReadError):
            graph.expand(engine, make_req(first_cursor))
    finally:
        engine.close()


def test_expand_result_next_cursor_lone_surrogate_fails_graph_corrupt() -> None:
    native = _base_native_expand_result()
    native.complete = False
    native.truncation_reason = "result_limit"
    native.next_cursor = "fdbgc1.\ud800"
    with pytest.raises(GraphExpansionError) as exc:
        _map_native_graph_expand_result(native)
    assert exc.value.reason == "graph_corrupt"
    assert exc.value.field_path == "/nextCursor"


def test_search_expand_reports_truthful_completeness(tmp_path: Path) -> None:
    db = str(tmp_path / "search_expand_cap.sqlite")
    engine = Engine.open(db, use_default_embedder=False)
    try:
        writes: list[dict[str, Any]] = [
            _node("anchor", kind="hub", body="uniquesearchneedle anchor")
        ]
        for i in range(55):
            lid = f"x:{i:02d}"
            writes.append(_node(lid, kind="leaf", body=f"leaf {i:02d}"))
            writes.append(_edge(f"ex:{i:02d}", "anchor", lid))
        engine.write(writes)
        engine.drain(timeout_s=30)

        res = graph.search_expand(engine, "uniquesearchneedle", depth=1)
        assert len(res.search_hits) == 1
        assert len(res.expanded) == 50
        assert res.complete is False
        assert res.truncation_reason == "result_limit"
    finally:
        engine.close()


@given(
    schema_version=st.sampled_from([1, 2, 3]),
    complete=st.booleans(),
    truncation_reason=st.sampled_from([None, "result_limit", "work_limit", "cte_cap", "bogus"]),
    next_cursor=st.sampled_from([None, "", "fdbgc1.valid", "x" * 2049]),
)
@settings(max_examples=80, deadline=None)
def test_property_expand_result_coherence_matrix(
    schema_version: int,
    complete: bool,
    truncation_reason: str | None,
    next_cursor: str | None,
) -> None:
    native = _base_native_expand_result()
    native.schema_version = schema_version
    native.complete = complete
    native.truncation_reason = truncation_reason
    native.next_cursor = next_cursor

    valid = (
        schema_version == 2
        and (
            (complete and truncation_reason is None and next_cursor is None)
            or (
                not complete
                and truncation_reason == "result_limit"
                and next_cursor == "fdbgc1.valid"
            )
            or (
                not complete
                and truncation_reason in ("work_limit", "cte_cap")
                and next_cursor is None
            )
        )
    )
    if valid:
        mapped = _map_native_graph_expand_result(native)
        assert mapped.schema_version == 2
        assert mapped.complete is complete
        assert mapped.truncation_reason == truncation_reason
        assert mapped.next_cursor == next_cursor
    else:
        with pytest.raises(GraphExpansionError) as exc:
            _map_native_graph_expand_result(native)
        if schema_version != 2:
            assert exc.value.reason == "unsupported_schema_version"
            assert exc.value.field_path == "/schemaVersion"
        else:
            assert exc.value.reason == "graph_corrupt"


@given(
    count=st.integers(min_value=0, max_value=85),
    page_limit=st.integers(min_value=1, max_value=60),
)
@settings(max_examples=12, deadline=None)
def test_property_neighbors_pagination_partitions_exact_set(
    tmp_path_factory: pytest.TempPathFactory, count: int, page_limit: int
) -> None:
    db = str(tmp_path_factory.mktemp("s50_prop") / "prop.sqlite")
    engine = Engine.open(db, use_default_embedder=False)
    try:
        writes: list[dict[str, Any]] = [_node("hub", kind="hub")]
        for i in range(count):
            lid = f"p:{i:03d}"
            writes.append(_node(lid))
            writes.append(_edge(f"ep:{i:03d}", "hub", lid))
        engine.write(writes)

        single = graph.neighbors(engine, "hub", depth=1, direction="outgoing", limit=250)
        assert single.complete is True
        expected_ids = [n.logical_id for n in single.nodes]

        paged_ids: list[str] = []
        cursor: str | None = None
        while True:
            page = graph.neighbors(
                engine, "hub", depth=1, direction="outgoing", limit=page_limit, cursor=cursor
            )
            assert len(page.nodes) <= page_limit
            paged_ids.extend(n.logical_id for n in page.nodes)
            if page.complete:
                assert page.truncation_reason is None
                assert page.next_cursor is None
                break
            assert page.truncation_reason == "result_limit"
            assert page.next_cursor is not None
            cursor = page.next_cursor

        assert paged_ids == expected_ids
        assert len(paged_ids) == len(set(paged_ids))
    finally:
        engine.close()
