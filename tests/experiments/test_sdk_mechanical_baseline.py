"""Mechanical timing contracts; literal membership is weaker than ranking proof."""

from __future__ import annotations

import copy
import math

import pytest
from hypothesis import given, strategies as st

from experiments import sdk_mechanical_baseline as runner


def _fixture():
    rows = [
        {
            "id": f"d{i}",
            "kind": "doc",
            "body": f"literal{i} record",
            "source_id": f"s{i}",
            "valid_from": 100,
            "valid_until": 4000000000,
            "properties": {"bucket": "b0"},
        }
        for i in range(1000)
    ]
    return {
        "schema_version": "sdk.fixture.v2",
        "scope_policy": {"scoped": "bench"},
        "provenance_mode": True,
        "oracle_mode": "ids",
        "corpus": rows,
        "queries": [
            {"id": f"q{i}", "text": f"literal{i}", "seed_id": f"d{i}"}
            for i in range(20)
        ],
        "gold": {f"q{i}": [f"d{i}"] for i in range(20)},
        "projections": [
            {"name": "dense", "roles": ["searchable", "vector"], "entity_class": "node"}
        ],
        "oracles": {},
    }


def _result(ce=False):
    return {
        "hits": [
            {
                "id": {"space": "logical", "value": f"d{i}"},
                "kind": "doc",
                "source_id": f"s{i}",
                "score": 0.1,
                "ce_score": 0.5 if ce else None,
            }
            for i in range(10)
        ],
        "soft_fallback": None,
        "degradations": None,
    }


def _ready():
    return (
        {
            "readiness": "ready",
            "runtime_state": "usable",
            "pending_count": "0",
            "failed_count": "0",
            "generation_id": "g1",
            "declaration_sha256": "a" * 64,
            "observed_boundary": "1000",
            "ready_through": "1000",
        },
        {
            "runtime_embedder_available": True,
            "projections": [
                {"name": "bucket", "dense_readiness": "not_declared"},
                {"name": "dense", "dense_readiness": "ready"},
            ],
            "vector_coverage": {
                "status": "available",
                "records": 1000,
                "profile": {
                    "name": "fathomdb-bge-small-en-v1.5",
                    "revision": runner.BGE_REVISION,
                    "dimension": 384,
                },
            },
        },
    )


def test_fixture_binds_existing_gold_seed_and_literal_without_promoting_oracle():
    rows, queries = runner.check_fixture(_fixture())
    assert len(rows) == 1000
    assert queries[0] == {"id": "q0", "text": "literal0", "expected_id": "d0"}
    assert runner.RANKING_ORACLE_STATUS == "unverified"


@pytest.mark.parametrize(
    "mutation", ["gold", "seed", "literal", "duplicate", "validity", "count"]
)
def test_fixture_rejects_invalid_static_inputs(mutation):
    fixture = _fixture()
    if mutation == "gold":
        fixture["gold"]["q0"] = ["d1"]
    if mutation == "seed":
        fixture["queries"][0]["seed_id"] = "missing"
    if mutation == "literal":
        fixture["queries"][0]["text"] = "absent"
    if mutation == "duplicate":
        fixture["corpus"][1]["id"] = "d0"
    if mutation == "validity":
        fixture["corpus"][0]["valid_until"] = 200
    if mutation == "count":
        fixture["queries"].pop()
    with pytest.raises(ValueError):
        runner.check_fixture(fixture)


@pytest.mark.parametrize("ce", [False, True])
def test_valid_return_has_ten_eligible_ids_known_target_and_correct_ce(ce):
    rows, _ = runner.check_fixture(_fixture())
    summary = runner.check_result(_result(ce), rows, "d0", ce=ce)
    assert summary["hit_count"] == 10
    assert summary["expected_id_present"] is True
    assert summary["scored_hits"] == (10 if ce else 0)


@pytest.mark.parametrize(
    "mutation",
    [
        "missing_target",
        "duplicate",
        "short",
        "foreign",
        "space",
        "source",
        "kind",
        "nan",
        "inf",
        "bool",
        "fallback",
        "degraded",
        "ce_missing",
        "ce_inf",
        "ce_outside",
    ],
)
def test_bad_return_fails_closed_and_cannot_enter_summary(mutation):
    rows, _ = runner.check_fixture(_fixture())
    result = _result(ce=True)
    if mutation == "missing_target":
        result["hits"][0].update(
            id={"space": "logical", "value": "d10"}, source_id="s10"
        )
    if mutation == "duplicate":
        result["hits"][0] = copy.deepcopy(result["hits"][1])
    if mutation == "short":
        result["hits"].pop()
    if mutation == "foreign":
        result["hits"][0]["id"]["value"] = "outside"
    if mutation == "space":
        result["hits"][0]["id"]["space"] = "content"
    if mutation == "source":
        result["hits"][0]["source_id"] = "wrong"
    if mutation == "kind":
        result["hits"][0]["kind"] = "edge"
    if mutation == "nan":
        result["hits"][0]["score"] = math.nan
    if mutation == "inf":
        result["hits"][0]["score"] = math.inf
    if mutation == "bool":
        result["hits"][0]["score"] = True
    if mutation == "fallback":
        result["soft_fallback"] = {"reason": "unavailable"}
    if mutation == "degraded":
        result["degradations"] = [{"arm": "vector"}]
    if mutation == "ce_missing":
        result["hits"][0]["ce_score"] = None
    if mutation == "ce_inf":
        result["hits"][0]["ce_score"] = math.inf
    if mutation == "ce_outside":
        result["hits"][0]["ce_score"] = 1.1
    with pytest.raises(ValueError):
        runner.check_result(result, rows, "d0", ce=True)


def test_disabled_ce_refuses_unexpected_score():
    rows, _ = runner.check_fixture(_fixture())
    with pytest.raises(ValueError):
        runner.check_result(_result(True), rows, "d0", ce=False)


@given(st.permutations(tuple(range(10))))
def test_membership_check_is_order_independent_and_never_exact(order):
    rows, _ = runner.check_fixture(_fixture())
    result = _result()
    result["hits"] = [result["hits"][i] for i in order]
    assert runner.check_result(result, rows, "d0", ce=False)["expected_id_present"]
    assert runner.RANKING_ORACLE_STATUS == "unverified"


def test_vector_only_readiness_accepts_nonvector_not_declared():
    generation, runtime = _ready()
    witness = runner.check_readiness(generation, runtime)
    assert witness["generation_id"] == "g1"


@pytest.mark.parametrize(
    "mutation",
    ["pending", "failed", "runtime", "dense", "profile", "coverage", "boundary"],
)
def test_incomplete_or_incompatible_store_blocks_cells(mutation):
    generation, runtime = _ready()
    if mutation == "pending":
        generation["pending_count"] = "1"
    if mutation == "failed":
        generation["failed_count"] = "1"
    if mutation == "runtime":
        runtime["runtime_embedder_available"] = False
    if mutation == "dense":
        runtime["projections"][1]["dense_readiness"] = "embedding"
    if mutation == "profile":
        runtime["vector_coverage"]["profile"]["revision"] = "other"
    if mutation == "coverage":
        runtime["vector_coverage"]["records"] = 999
    if mutation == "boundary":
        generation["ready_through"] = "999"
    with pytest.raises(ValueError):
        runner.check_readiness(generation, runtime)


def test_order_is_fixed_balanced_and_contains_exactly_ten_processes():
    order = runner.cell_order()
    assert order == runner.cell_order()
    assert len(order) == 10
    for rep in range(5):
        assert set(order[2 * rep : 2 * rep + 2]) == {(rep, "M02"), (rep, "M03")}
    assert sum(order[2 * rep][1] == "M02" for rep in range(5)) in (2, 3)


def test_plan_rejects_unknown_or_changed_controls():
    plan = {
        "schema_version": runner.PLAN_SCHEMA,
        "bindings": {},
        "assets": [],
        "cpu_ids": [0, 1, 2, 3],
    }
    with pytest.raises(ValueError):
        runner.check_plan({**plan, "rerank_depth": 1})
    with pytest.raises(ValueError):
        runner.check_plan({**plan, "cpu_ids": [0]})
    with pytest.raises(ValueError):
        runner.check_plan(plan)


def test_summary_refuses_missing_query_block_and_labels_quality_unverified():
    samples = [
        {"query_id": f"q{q}", "elapsed_ns": 1000000 + rep * 10000 + q * 1000}
        for rep in range(5)
        for q in range(20)
    ]
    result = runner.summarize(samples)
    assert result["ranking_oracle_status"] == "unverified"
    assert result["analysis"]["sample_count"] == 100
    assert result["proposed_absolute_p95_ms"] >= result["analysis"]["upper_ms"]
    with pytest.raises(ValueError):
        runner.summarize(samples[:-1])


def test_fresh_output_refuses_reuse_before_any_sdk_open(tmp_path):
    with pytest.raises(FileExistsError):
        runner.fresh_output(tmp_path)


def test_workspace_lock_binding_uses_actual_root_lock():
    assert runner.source_paths()["lock"] == runner.ROOT / "Cargo.lock"
    assert runner.source_paths()["lock"].is_file()


def test_query_watchdog_terminates_native_block_without_python_handler():
    import subprocess
    import sys

    code = """
import ctypes, signal
from experiments.sdk_mechanical_baseline import _arm_query_watchdog
_arm_query_watchdog()
signal.setitimer(signal.ITIMER_REAL, 0.05)
ctypes.CDLL(None).sleep(1)
raise AssertionError('native watchdog did not terminate')
"""
    completed = subprocess.run([sys.executable, "-c", code], timeout=3)
    assert completed.returncode == -14


def test_only_exact_six_loader_asset_pins_are_admitted():
    binding = {"path": "/tmp/bound-input", "sha256": "a" * 64}
    plan = {
        "schema_version": runner.PLAN_SCHEMA,
        "bindings": {name: binding.copy() for name in runner.BINDINGS},
        "assets": runner.model_assets(),
        "cpu_ids": [0, 1, 2, 3],
    }
    runner.check_plan(plan)
    for bad_assets in (
        [plan["assets"][0]] * 6,
        [dict(p, sha256="b" * 64) for p in plan["assets"]],
    ):
        with pytest.raises(ValueError):
            runner.check_plan({**plan, "assets": bad_assets})


def test_historical_wheel_origin_requires_matching_archive_digest():
    owned = {"wheel_sha256": "b" * 64}
    origin = {
        "archive_info": {"hashes": {"sha256": "b" * 64}},
        "url": "file:///gone/qualified.whl",
    }
    assert runner.check_install_origin(owned, origin) == "b" * 64
    origin["archive_info"]["hashes"]["sha256"] = "c" * 64
    with pytest.raises(ValueError):
        runner.check_install_origin(owned, origin)
