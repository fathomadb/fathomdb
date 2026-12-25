"""Slice 40 (`READ-CATALOG-AND-F3-PREDICATES`, ADR #111 + ADR #112) Python real-DB + Hypothesis tests."""

from __future__ import annotations

from pathlib import Path
from typing import Any
import itertools

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from fathomdb import (
    CatalogV1,
    CurrentGraphReadContextV1,
    Engine,
    EngineConfig,
    FrozenGraphReadContextV1,
    FrozenReadError,
    GraphExpandRequestV1,
    GraphExplicitSeedV1,
    GraphExpansionError,
    IdSpace,
    PageRequestV1,
    ProjectionSpec,
    PropertyAndGroup,
    PropertyInPredicate,
    PropertyOrGroup,
    PropertyPredicate,
    PropertyPredicateExpr,
    ReadContextV1,
    ReadView,
    ScopePolicy,
    SearchFilter,
    graph,
    read,
)
from fathomdb.errors import InvalidFilterError
from fathomdb.filter import Filter, Property

_SRC = "py-s40:src"


def _eval_oracle(props: dict[str, Any] | None, pred: PropertyPredicateExpr) -> bool:
    if isinstance(pred, PropertyPredicate):
        if props is None or pred.key not in props:
            return False
        lhs = props[pred.key]
        rhs = pred.value
        if isinstance(lhs, bool) or isinstance(rhs, bool):
            if not (isinstance(lhs, bool) and isinstance(rhs, bool)):
                return False
            if pred.op == "eq":
                return lhs == rhs
            if pred.op == "ne":
                return lhs != rhs
            return False
        if isinstance(lhs, str) or isinstance(rhs, str):
            if not (isinstance(lhs, str) and isinstance(rhs, str)):
                return False
            if pred.op == "eq":
                return lhs == rhs
            if pred.op == "ne":
                return lhs != rhs
            if pred.op == "lt":
                return lhs < rhs
            if pred.op == "lte":
                return lhs <= rhs
            if pred.op == "gt":
                return lhs > rhs
            if pred.op == "gte":
                return lhs >= rhs
            return False
        if not (isinstance(lhs, (int, float)) and isinstance(rhs, (int, float))):
            return False
        if pred.op == "eq":
            return bool(lhs == rhs)
        if pred.op == "ne":
            return bool(lhs != rhs)
        if pred.op == "lt":
            return bool(lhs < rhs)
        if pred.op == "lte":
            return bool(lhs <= rhs)
        if pred.op == "gt":
            return bool(lhs > rhs)
        if pred.op == "gte":
            return bool(lhs >= rhs)
        return False
    if isinstance(pred, PropertyInPredicate):
        return any(
            _eval_oracle(props, PropertyPredicate(key=pred.key, op="eq", value=v))
            for v in pred.values
        )
    if isinstance(pred, PropertyAndGroup):
        return all(_eval_oracle(props, child) for child in pred.predicates)
    if isinstance(pred, PropertyOrGroup):
        return any(_eval_oracle(props, child) for child in pred.predicates)
    raise AssertionError(f"unexpected predicate: {pred!r}")


def test_read_catalog_rw_ro_scope_and_truncation(tmp_path: Path) -> None:
    db = tmp_path / "catalog.sqlite"
    with Engine.open(str(db), use_default_embedder=False) as eng:
        eng.configure_projections([
            ProjectionSpec(name="tag", roles=frozenset({"filterable"}), entity_class="node"),
        ])
        eng.write([
            {"kind": "note", "body": "a", "logical_id": "n1", "source_id": _SRC, "properties": {"tag": "x"}},
            {"kind": "note", "body": "b", "logical_id": "n2", "source_id": _SRC, "properties": {"tag": "y"}},
            {"kind": "person", "body": "p", "logical_id": "p1", "source_id": _SRC},
            {"edge": {"kind": "mentions", "from": "n1", "to": "p1", "logical_id": "e1", "source_id": _SRC}},
        ])
        rw_cat: CatalogV1 = read.catalog(eng)
        assert rw_cat.schema_version == 1
        assert rw_cat.db_schema_version == 41
        assert rw_cat.exact is True
        assert rw_cat.time_capped is False
        assert rw_cat.bounds.section_item_cap == 200
        assert rw_cat.bounds.row_scan_cap == 100_000
        assert rw_cat.bounds.response_byte_cap == 2_097_152
        assert rw_cat.bounds.name_preview_bytes == 4096
        assert rw_cat.bounds.work_deadline_ms == 25_000
        assert rw_cat.bounds.examined >= 4
        assert rw_cat.namespace_counts.nodes == 3
        assert rw_cat.namespace_counts.edges == 1
        assert [(k.kind, k.count) for k in rw_cat.kinds] == [("note", 2), ("person", 1)]
        assert [(k.kind, k.count) for k in rw_cat.edge_kinds] == [("mentions", 1)]
        assert any(pk.key == "tag" and pk.declared_filterable for pk in rw_cat.property_keys)
        assert any(
            p.name == "tag" and p.entity_class == "node" and "filterable" in p.roles
            for p in rw_cat.projections
        )
        assert isinstance(rw_cat.operational_collections, tuple)
        assert rw_cat.embedder.runtime_available is False
        assert rw_cat.embedder.runtime_unavailability_reason == "no_runtime"
        assert rw_cat.embedder.profile_configured is True
        assert rw_cat.embedder.dimension == 384
        assert rw_cat.embedder.quant_mode == "bin1_f32"

        with Engine.open_readonly(str(db)) as ro:
            ro_cat = read.catalog(ro)
            assert ro_cat == rw_cat

    # Scope nondisclosure (D01)
    scoped_db = tmp_path / "scoped_catalog.sqlite"
    with Engine.open(
        str(scoped_db),
        use_default_embedder=False,
        config=EngineConfig(scope_policy=ScopePolicy.single("tenant_a")),
    ) as eng_a:
        eng_a.write([{"kind": "alpha_kind", "body": "a", "logical_id": "a1", "source_id": _SRC}])
    with Engine.open(
        str(scoped_db),
        use_default_embedder=False,
        config=EngineConfig(scope_policy=ScopePolicy.single("tenant_b")),
    ) as eng_b:
        eng_b.write([{"kind": "secret_beta", "body": "b", "logical_id": "b1", "source_id": _SRC}])
    with Engine.open(
        str(scoped_db),
        use_default_embedder=False,
        config=EngineConfig(scope_policy=ScopePolicy.single("tenant_a")),
    ) as eng_a:
        cat_a = read.catalog(eng_a)
        assert cat_a.exact is True
        assert cat_a.namespace_counts.nodes == 1
        assert [k.kind for k in cat_a.kinds] == ["alpha_kind"]

    # Over-200 kinds truncation
    trunc_db = tmp_path / "trunc_catalog.sqlite"
    with Engine.open(str(trunc_db), use_default_embedder=False) as eng_t:
        eng_t.write([
            {"kind": f"k_{i:04d}", "body": f"b{i}", "logical_id": f"id_{i:04d}", "source_id": _SRC}
            for i in range(205)
        ])
        cat_t = read.catalog(eng_t)
        assert cat_t.exact is False
        assert cat_t.kinds_complete is False
        assert len(cat_t.kinds) == 200
        assert cat_t.namespace_counts.nodes == 205
        assert cat_t.namespace_counts.nodes_exact is True


def test_f3_predicates_sentinel_collision_bool_guard_and_frozen_roundtrip(tmp_path: Path) -> None:
    db = tmp_path / "f3.sqlite"
    with Engine.open(str(db), use_default_embedder=False) as eng:
        eng.configure_projections([
            ProjectionSpec(name="p", roles=frozenset({"filterable"}), entity_class="node"),
            ProjectionSpec(name="q", roles=frozenset({"filterable"}), entity_class="node"),
        ])
        rows: list[tuple[str, dict[str, Any] | None]] = [
            ("r_empty_str", {"p": "", "q": 0}),
            ("r_str_one", {"p": "1", "q": -0.0}),
            ("r_int_one", {"p": 1, "q": True}),
            ("r_flt_one", {"p": 1.0, "q": False}),
            ("r_bool_true", {"p": True, "q": "a"}),
            ("r_missing", None),
        ]
        eng.write([
            {
                "kind": "doc",
                "body": f"sentinel {lid}",
                "logical_id": lid,
                "source_id": _SRC,
                **({"properties": props} if props is not None else {}),
            }
            for lid, props in rows
        ])
        eng.write([
            {
                "edge": {
                    "kind": "links",
                    "from": "r_empty_str",
                    "to": "r_str_one",
                    "logical_id": "e_link",
                    "source_id": _SRC,
                    "properties": {"p": "edge_yes"},
                }
            }
        ])

        # Schema 41 sentinel-collision seeds: String in ["", "1"] MUST exclude Int/Float/Bool/missing!
        cases: list[list[PropertyPredicateExpr]] = [
            [PropertyInPredicate(key="p", values=("", "1"))],
            [PropertyPredicate(key="p", op="ne", value="x")],
            [PropertyInPredicate(key="p", values=(True, False))],
            [
                PropertyOrGroup((
                    PropertyInPredicate(key="p", values=("", "1")),
                    PropertyAndGroup((
                        PropertyPredicate(key="p", op="eq", value=1),
                        PropertyInPredicate(key="q", values=(True, False)),
                    )),
                ))
            ],
        ]
        for preds in cases:
            expected = {
                lid for lid, props in rows if all(_eval_oracle(props, p) for p in preds)
            }
            sf = SearchFilter(kind="doc", property_predicates=preds)
            text_ids = {h.id.value for h in eng.search_text_only("sentinel", filter=sf, limit=50).results}
            assert text_ids == expected
            hybrid_ids = {h.id.value for h in eng.search("sentinel", filter=sf, limit=50).results}
            assert hybrid_ids == expected
            list_ids = {
                r.logical_id
                for r in read.list(engine=eng, kind="doc", filter=Filter(tuple(Property(p) for p in preds)), limit=50)
            }
            assert list_ids == expected
            frozen = eng.freeze_read_context(
                ReadContextV1(view=ReadView(valid_as_of=1_700_000_000), eligibility=sf)
            )
            assert len(frozen.token) <= 1024
            page = read.canonical_page(eng, "doc", frozen, PageRequestV1(limit=50))
            assert {r.logical_id for r in page.items} == expected

        # Python bool subclasses int: [True, 1] MUST fail closed as mixed bool/int!
        with pytest.raises(InvalidFilterError):
            eng.search_text_only(
                "sentinel",
                filter=SearchFilter(property_predicates=[PropertyInPredicate(key="p", values=(True, 1))]),
            )
        with pytest.raises(InvalidFilterError):
            eng.search_text_only(
                "sentinel",
                filter=SearchFilter(property_predicates=[PropertyInPredicate(key="p", values=())]),
            )
        with pytest.raises(InvalidFilterError):
            eng.search_text_only(
                "sentinel",
                filter=SearchFilter(
                    property_predicates=[
                        PropertyOrGroup((
                            PropertyAndGroup((
                                PropertyOrGroup((PropertyPredicate(key="p", op="eq", value="1"),)),
                            )),
                        ))
                    ]
                ),
            )
        invalid_f3_cases: list[list[PropertyPredicateExpr]] = [
            [PropertyInPredicate(key="p", values=(True, 1))],
            [PropertyInPredicate(key="p", values=())],
            [
                PropertyOrGroup((
                    PropertyAndGroup((
                        PropertyOrGroup((PropertyPredicate(key="p", op="eq", value="1"),)),
                    )),
                ))
            ],
            [PropertyOrGroup(tuple(PropertyPredicate(key="p", op="eq", value=str(i)) for i in range(9)))],
        ]
        for invalid_f3 in invalid_f3_cases:
            with pytest.raises(FrozenReadError) as exc_info:
                eng.freeze_read_context(
                    ReadContextV1(
                        view=ReadView(valid_as_of=1_700_000_000),
                        eligibility=SearchFilter(property_predicates=invalid_f3),
                    )
                )
            assert exc_info.value.reason == "context_invalid"
            assert exc_info.value.field_path == "/eligibility/propertyPredicates"

        # graph.expand with F3 edge_predicates + target_predicates (current + frozen)
        g_ctx = eng.freeze_read_context(
            ReadContextV1(view=ReadView(), eligibility=SearchFilter())
        )
        g_res = graph.expand(
            eng,
            GraphExpandRequestV1(
                schema_version=1,
                seed=GraphExplicitSeedV1(
                    schema_version=1,
                    type="explicit",
                    logical_ids=(IdSpace(space="logical", value="r_empty_str"),),
                ),
                direction="outgoing",
                edge_kinds=("links",),
                target_kinds=("doc",),
                context=FrozenGraphReadContextV1(schema_version=1, type="frozen", context=g_ctx),
                max_depth=1,
                result_limit=10,
                max_work_units="100",
                include_explanation=False,
                edge_predicates=(PropertyInPredicate(key="p", values=("edge_yes", "alt")),),
                target_predicates=(
                    PropertyOrGroup((PropertyInPredicate(key="p", values=("1", "2")),)),
                ),
            ),
        )
        assert [t.logical_id for t in g_res.targets] == ["r_str_one"]

        with pytest.raises(GraphExpansionError) as g_exc:
            graph.expand(
                eng,
                GraphExpandRequestV1(
                    schema_version=1,
                    seed=GraphExplicitSeedV1(
                        schema_version=1,
                        type="explicit",
                        logical_ids=(IdSpace(space="logical", value="r_empty_str"),),
                    ),
                    direction="outgoing",
                    edge_kinds=("links",),
                    target_kinds=("doc",),
                    context=CurrentGraphReadContextV1(
                        schema_version=1,
                        type="current",
                        context=ReadContextV1(view=ReadView(), eligibility=SearchFilter()),
                    ),
                    max_depth=1,
                    result_limit=10,
                    max_work_units="100",
                    include_explanation=False,
                    edge_predicates=(PropertyInPredicate(key="p", values=(True, 1)),),
                ),
            )
        assert g_exc.value.reason == "graph_edge_predicates_invalid"
        assert g_exc.value.field_path == "/edgePredicates/0/values/1"

        # B-P2-1: str / bytes / deeply nested groups fail closed with InvalidFilterError (never split / RecursionError).
        for bad_vals in ("abc", b"ab", bytearray(b"ab"), {"a": 1}):
            with pytest.raises(InvalidFilterError):
                eng.search_text_only(
                    "sentinel",
                    filter=SearchFilter(
                        property_predicates=[PropertyInPredicate(key="p", values=bad_vals)]  # type: ignore[arg-type]
                    ),
                )
        deep: Any = PropertyPredicate(key="p", op="eq", value="1")
        for _ in range(50):
            deep = PropertyOrGroup((deep,))
        with pytest.raises(InvalidFilterError):
            eng.search_text_only("sentinel", filter=SearchFilter(property_predicates=[deep]))

        # A-P2-3 / B-P2-3: infinite iterables fail closed immediately without draining (both SDK and direct PyO3).
        with pytest.raises(InvalidFilterError):
            eng.search_text_only(
                "sentinel",
                filter=SearchFilter(
                    property_predicates=[
                        PropertyInPredicate(key="p", values=itertools.repeat("a"))  # type: ignore[arg-type]
                    ]
                ),
            )
        from fathomdb import _fathomdb  # type: ignore[attr-defined]

        with pytest.raises(InvalidFilterError):
            _fathomdb.read_list_filter(
                eng._native,
                "doc",
                [{"term": "property", "predicate": {"key": "p", "op": "in", "values": itertools.repeat("a")}}],
                10,
                None,
            )

        # B-P2-4: closed outer & inner dict keys on read_list_filter {"term": "property", "predicate": ...}.
        with pytest.raises(InvalidFilterError):
            _fathomdb.read_list_filter(
                eng._native,
                "doc",
                [
                    {
                        "term": "property",
                        "predicate": {"key": "p", "op": "in", "values": ["1"]},
                        "extra": 1,
                    }
                ],
                10,
                None,
            )
        with pytest.raises(InvalidFilterError):
            _fathomdb.read_list_filter(
                eng._native,
                "doc",
                [
                    {
                        "term": "property",
                        "predicate": {
                            "key": "p",
                            "op": "in",
                            "values": ["1"],
                            "term": "property",
                        },
                    }
                ],
                10,
                None,
            )

        # B-P2-5: _validate_frozen_trace_context rejects NUL/RS and extra dict keys.
        from fathomdb._sdk_open import _validate_frozen_trace_context

        base_frozen = eng.freeze_read_context(
            ReadContextV1(view=ReadView(valid_as_of=1_700_000_000), eligibility=SearchFilter())
        )
        for bad_pred in (
            {"key": "p\0k", "op": "eq", "value": "1"},
            {"key": "p", "op": "eq", "value": "v\x1e"},
            {"key": "p", "op": "in", "values": ["ok", "bad\0"]},
            {"key": "p", "op": "in", "values": ["ok"], "extra": True},
        ):
            tampered = type(base_frozen)(
                schema_version=1,
                effective_valid_at=base_frozen.effective_valid_at,
                context=ReadContextV1(
                    view=base_frozen.context.view,
                    eligibility=SearchFilter(property_predicates=[bad_pred]),  # type: ignore[list-item]
                ),
                token=base_frozen.token,
            )
            with pytest.raises(FrozenReadError) as trace_exc:
                _validate_frozen_trace_context(tampered)
            assert trace_exc.value.reason == "context_invalid"


_KEYS = st.sampled_from(["p", "q"])
_STRS = st.sampled_from(["", "1", "a", "x"])
_INTS = st.sampled_from([0, 1, -1, (1 << 53) + 1])
_FLOATS = st.sampled_from([-0.0, 0.0, 1.0, 2.5])
_BOOLS = st.booleans()

_LEAF = st.one_of(
    st.builds(PropertyPredicate, key=_KEYS, op=st.sampled_from(["eq", "ne", "lt", "lte", "gt", "gte"]), value=st.one_of(_STRS, _INTS, _FLOATS)),
    st.builds(PropertyPredicate, key=_KEYS, op=st.sampled_from(["eq", "ne"]), value=_BOOLS),
    st.builds(PropertyInPredicate, key=_KEYS, values=st.lists(_STRS, min_size=1, max_size=4).map(tuple)),
    st.builds(PropertyInPredicate, key=_KEYS, values=st.lists(_INTS, min_size=1, max_size=4).map(tuple)),
    st.builds(PropertyInPredicate, key=_KEYS, values=st.lists(_FLOATS, min_size=1, max_size=4).map(tuple)),
    st.builds(PropertyInPredicate, key=_KEYS, values=st.lists(_BOOLS, min_size=1, max_size=3).map(tuple)),
)
_DEPTH2 = st.one_of(
    _LEAF,
    st.builds(PropertyAndGroup, predicates=st.lists(_LEAF, min_size=1, max_size=3).map(tuple)),
    st.builds(PropertyOrGroup, predicates=st.lists(_LEAF, min_size=1, max_size=3).map(tuple)),
)
_TREE = st.lists(
    st.one_of(
        _LEAF,
        st.builds(PropertyAndGroup, predicates=st.lists(_DEPTH2, min_size=1, max_size=3).map(tuple)),
        st.builds(PropertyOrGroup, predicates=st.lists(_DEPTH2, min_size=1, max_size=3).map(tuple)),
    ),
    min_size=1,
    max_size=3,
)


@settings(max_examples=20, deadline=None)
@given(preds=_TREE)
def test_hypothesis_f3_python_oracle(tmp_path_factory: pytest.TempPathFactory, preds: list[PropertyPredicateExpr]) -> None:
    db = tmp_path_factory.mktemp("hyp_f3") / "hyp.sqlite"
    rows: list[tuple[str, dict[str, Any] | None]] = [
        ("r0", {"p": "", "q": 0}),
        ("r1", {"p": "1", "q": -0.0}),
        ("r2", {"p": 1, "q": True}),
        ("r3", {"p": 1.0, "q": False}),
        ("r4", {"p": (1 << 53) + 1, "q": "a"}),
        ("r5", {"p": True, "q": 2.5}),
        ("r6", None),
    ]
    with Engine.open(str(db), use_default_embedder=False) as eng:
        eng.configure_projections([
            ProjectionSpec(name="p", roles=frozenset({"filterable"}), entity_class="node"),
            ProjectionSpec(name="q", roles=frozenset({"filterable"}), entity_class="node"),
            ProjectionSpec(name="p", roles=frozenset({"filterable"}), entity_class="edge"),
            ProjectionSpec(name="q", roles=frozenset({"filterable"}), entity_class="edge"),
        ])
        eng.write([
            {
                "kind": "hub",
                "body": "hyp root hub",
                "logical_id": "hub0",
                "source_id": _SRC,
            },
            *[
                {
                    "kind": "doc",
                    "body": f"hyp token {lid}",
                    "logical_id": lid,
                    "source_id": _SRC,
                    **({"properties": props} if props is not None else {}),
                }
                for lid, props in rows
            ],
            *[
                {
                    "edge": {
                        "kind": "links",
                        "from": "hub0",
                        "to": lid,
                        "logical_id": f"e_{lid}",
                        "source_id": _SRC,
                        **({"properties": props} if props is not None else {}),
                    }
                }
                for lid, props in rows
            ],
        ])
        expected = {lid for lid, props in rows if all(_eval_oracle(props, p) for p in preds)}
        sf = SearchFilter(kind="doc", property_predicates=preds)
        text_ids = {h.id.value for h in eng.search_text_only("hyp", filter=sf, limit=50).results}
        assert text_ids == expected
        hybrid_ids = {h.id.value for h in eng.search("hyp", filter=sf, limit=50).results}
        assert hybrid_ids == expected
        list_ids = {
            r.logical_id
            for r in read.list(eng, "doc", filter=Filter(tuple(Property(p) for p in preds)), limit=50)
        }
        assert list_ids == expected
        frozen = eng.freeze_read_context(
            ReadContextV1(view=ReadView(valid_as_of=1_700_000_000), eligibility=sf)
        )
        page_ids = {
            r.logical_id for r in read.canonical_page(eng, "doc", frozen, PageRequestV1(limit=50)).items
        }
        assert page_ids == expected
        base_ctx = CurrentGraphReadContextV1(
            schema_version=1,
            type="current",
            context=ReadContextV1(view=ReadView(), eligibility=SearchFilter()),
        )
        seed = GraphExplicitSeedV1(
            schema_version=1,
            type="explicit",
            logical_ids=(IdSpace(space="logical", value="hub0"),),
        )
        expand_target_ids = {
            t.logical_id
            for t in graph.expand(
                eng,
                GraphExpandRequestV1(
                    schema_version=1,
                    seed=seed,
                    direction="outgoing",
                    edge_kinds=("links",),
                    target_kinds=("doc",),
                    context=base_ctx,
                    max_depth=1,
                    result_limit=50,
                    max_work_units="200",
                    include_explanation=False,
                    target_predicates=tuple(preds),
                ),
            ).targets
        }
        assert expand_target_ids == expected
        expand_edge_ids = {
            t.logical_id
            for t in graph.expand(
                eng,
                GraphExpandRequestV1(
                    schema_version=1,
                    seed=seed,
                    direction="outgoing",
                    edge_kinds=("links",),
                    target_kinds=("doc",),
                    context=base_ctx,
                    max_depth=1,
                    result_limit=50,
                    max_work_units="200",
                    include_explanation=False,
                    edge_predicates=tuple(preds),
                ),
            ).targets
        }
        assert expand_edge_ids == expected


def test_car4_freeze_read_context_double_fault_schema_version_precedence(tmp_path: Path) -> None:
    """CAR-4: schema_version != 1 takes precedence over invalid property predicates on double-fault."""
    db = tmp_path / "car4_precedence.sqlite"
    deep: Any = PropertyPredicate(key="p", op="eq", value="1")
    for _ in range(4):
        deep = PropertyOrGroup((deep,))
    with Engine.open(str(db), use_default_embedder=False) as eng:
        for bad_ver, bad_pred in (
            (2, PropertyInPredicate(key="p", values="abc")),  # type: ignore[arg-type]
            (0, deep),
        ):
            with pytest.raises(FrozenReadError) as exc_info:
                eng.freeze_read_context(
                    ReadContextV1(
                        schema_version=bad_ver,
                        view=ReadView(valid_as_of=1_700_000_000),
                        eligibility=SearchFilter(property_predicates=[bad_pred]),
                    )
                )
            assert exc_info.value.reason == "unsupported_schema_version"
            assert exc_info.value.field_path == "/schemaVersion"


def test_car4_materialized_list_slice_before_copy_guard(tmp_path: Path) -> None:
    """CAR-4: materialized list/tuple inputs are sliced to cap+1 before copying and still fail closed."""
    from fathomdb.types import _encode_native_property_predicate

    big_in = PropertyInPredicate(key="p", values=tuple(f"v{i}" for i in range(5000)))
    encoded_in = _encode_native_property_predicate(big_in)
    assert len(encoded_in["values"]) == 65

    big_group = PropertyOrGroup(predicates=tuple(PropertyPredicate("p", "eq", "1") for _ in range(500)))
    encoded_group = _encode_native_property_predicate(big_group)
    assert len(encoded_group["predicates"]) == 9

    db = tmp_path / "car4_slice_cap.sqlite"
    with Engine.open(str(db), use_default_embedder=False) as eng:
        eng.configure_projections([
            ProjectionSpec(name="p", roles=frozenset({"filterable"}), entity_class="node"),
        ])
        with pytest.raises(InvalidFilterError):
            eng.search_text_only("x", filter=SearchFilter(property_predicates=[big_in]))
        with pytest.raises(InvalidFilterError):
            eng.search_text_only("x", filter=SearchFilter(property_predicates=[big_group]))
