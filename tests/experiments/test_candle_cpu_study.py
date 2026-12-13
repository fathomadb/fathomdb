"""Fixed Candle grid and promotion contracts, independent of measured speed."""

from __future__ import annotations

import struct

import pytest

from experiments import candle_cpu_study as study


def test_grid_is_exactly_four_configs_and_twelve_fresh_stores():
    assert study.GRID == {
        "C0": {"batch": False, "threads": 2, "pool": 5},
        "C1": {"batch": True, "threads": 2, "pool": 5},
        "C2": {"batch": True, "threads": 1, "pool": 5},
        "C3": {"batch": True, "threads": 2, "pool": 2},
    }
    order = study.study_order()
    assert len(order) == 12 and len(set(order)) == 12
    assert order == study.study_order()
    for rep in range(3):
        assert order[rep * 4][1] == "C0"


def test_equivalence_checks_signs_and_uncentered_l2_independently():
    def pack(v):
        return struct.pack("<2f", *v)

    same = study.vector_equivalence(
        {1: pack([1, 0.2])}, {1: pack([1, 0.2])}, pack([0, 0])
    )
    assert same["zero_binary_flips"] and same["max_l2"] == 0 and same["compatible"]
    near = study.vector_equivalence(
        {1: pack([1, 0.2])}, {1: pack([1, 0.200001])}, pack([0, 0])
    )
    assert near["compatible"]
    flip = study.vector_equivalence(
        {1: pack([1, 0.2])}, {1: pack([1, -0.2])}, pack([0, 0])
    )
    assert not flip["compatible"] and not flip["zero_binary_flips"]
    distant = study.vector_equivalence(
        {1: pack([1, 0.2])}, {1: pack([1, 0.21])}, pack([0, 0])
    )
    assert distant["zero_binary_flips"] and not distant["compatible"]
    with pytest.raises(ValueError):
        study.vector_equivalence({1: pack([1, 0.2])}, {}, pack([0, 0]))


@pytest.mark.parametrize(
    "bad",
    [b"x", struct.pack("<2f", float("nan"), 0), struct.pack("<2f", float("inf"), 0)],
)
def test_invalid_vector_is_never_identity_proof(bad):
    with pytest.raises(ValueError):
        study.vector_equivalence({1: bad}, {1: bad}, struct.pack("<2f", 0, 0))


def test_speed_target_is_not_a_correctness_or_default_promotion_override():
    assert not study.promotion_allowed(
        identity=True, idle=True, busy=True, memory=False, speed_gain=2.0
    )
    assert not study.promotion_allowed(
        identity=False, idle=True, busy=True, memory=True, speed_gain=2.0
    )
    assert not study.promotion_allowed(
        identity=True, idle=False, busy=True, memory=True, speed_gain=2.0
    )
    assert not study.promotion_allowed(
        identity=True, idle=True, busy=False, memory=True, speed_gain=2.0
    )
    assert study.promotion_allowed(
        identity=True, idle=True, busy=True, memory=True, speed_gain=0.01
    )


def test_busy_guard_does_not_drop_calls_after_backlog_drains():
    samples = [
        {"query_id": "q0", "elapsed_ns": 100, "pending_before": 1, "pending_after": 1},
        {"query_id": "q1", "elapsed_ns": 100, "pending_before": 1, "pending_after": 0},
    ]
    assert study.backlog_complete(samples) is False
    assert study.backlog_complete(samples[:1]) is True
    assert study.backlog_complete([]) is False


def test_budget_and_unknown_settings_fail_before_runtime():
    plan = {
        "schema_version": study.SCHEMA,
        "base_plan": {"path": "/tmp/base", "sha256": "a" * 64},
        "old_store": {"path": "/tmp/old", "sha256": "b" * 64},
        "runner": {"path": "/tmp/runner", "sha256": "c" * 64},
        "wall_seconds": 3600,
        "grid": study.GRID,
        "memory_ceiling_bytes": None,
    }
    study.check_plan(plan)
    for invalid in (
        {**plan, "wall_seconds": 3601},
        {**plan, "grid": {}},
        {**plan, "threads": 10},
    ):
        with pytest.raises(ValueError):
            study.check_plan(invalid)


def test_background_fixture_keeps_query_population_separate():
    rows = [{"id": "a", "body": "needle", "kind": "doc", "source_id": "source"}]
    actual = study.background_rows(rows)
    assert actual[0]["id"] == "background-a"
    assert actual[0]["kind"] == "background"
    assert actual[0]["source_id"] == "background-source"
    assert rows[0]["kind"] == "doc"


def test_zero_centered_component_uses_native_strict_positive_sign():
    def pack(v):
        return struct.pack("<2f", *v)

    actual = study.vector_equivalence(
        {1: pack([0, 1])}, {1: pack([1e-6, 1])}, pack([0, 0])
    )
    assert actual["binary_flips"] == 1
    assert actual["max_l2"] < 1e-5
    assert not actual["compatible"]


def test_ratio_guard_reads_existing_statistics_ratio_status():
    assert study.ratio_pass({"ratio": {"status": "pass"}})
    for value in [
        {"ratio": {"status": "fail"}},
        {"ratio": {"status": "inconclusive"}},
        {},
    ]:
        assert not study.ratio_pass(value)


def test_grid_rejects_boolean_integer_aliases():
    import copy

    grid = copy.deepcopy(study.GRID)
    grid["C2"]["threads"] = True
    plan = {
        "schema_version": study.SCHEMA,
        "base_plan": {"path": "/tmp/base", "sha256": "a" * 64},
        "old_store": {"path": "/tmp/old", "sha256": "b" * 64},
        "runner": {"path": "/tmp/runner", "sha256": "c" * 64},
        "wall_seconds": 3600,
        "grid": grid,
        "memory_ceiling_bytes": None,
    }
    with pytest.raises(ValueError):
        study.check_plan(plan)


def test_storage_budget_accounts_for_all_child_directories(tmp_path):
    child = tmp_path / "0-C0"
    child.mkdir()
    (child / "store.sqlite").write_bytes(b"1234")
    (child / "raw.json").write_bytes(b"12345")
    assert study.storage_observation(tmp_path, cap=5) == {
        "store_bytes": 4,
        "raw_bytes": 5,
    }
    with pytest.raises(ValueError):
        study.storage_observation(tmp_path, cap=4)


def test_projection_control_enrolls_background_only_on_vector_declaration():
    import fathomdb as sdk

    dense = study.projection_options(
        {"name": "dense", "roles": ["searchable", "vector"], "entity_class": "node"}
    )
    bucket = study.projection_options(
        {
            "name": "bucket",
            "roles": ["filterable", "searchable"],
            "entity_class": "node",
        }
    )
    assert sdk.ProjectionSpec(**dense).vector_kinds == ["background"]
    assert sdk.ProjectionSpec(**bucket).vector_kinds is None


def _process(config, rep, *, complete=True, constant=False):
    calls = [
        {
            "query_id": f"q{q}",
            "mode": mode,
            "cell": cell,
            "timed": True,
            "elapsed_ns": 1000000 if constant else 1000000 + q * 1000 + r * 100,
            "pending_before": 1,
            "pending_after": 1,
        }
        for mode in ("idle", "backlog")
        for cell in ("M02", "M03")
        for r in range(5)
        for q in range(20)
    ]
    return {
        "config": config,
        "repetition": rep,
        "status": "complete" if complete else "blocked",
        "useful_items_per_second": 10,
        "stored_vector_equivalence": {"compatible": True},
        "resources": {"process_peak_rss_bytes": 100},
        "calls": calls if complete else [],
    }


def test_missing_control_preserves_candidate_absolute_evidence_without_ratio_pass():
    processes = [_process("C0", r, complete=False) for r in range(3)] + [
        _process("C1", r) for r in range(3)
    ]
    result = study._summarize(processes)
    cell = result["C1"]["query_guards"]["idle-M02"]
    assert cell["analysis"]["status"] == "estimated"
    assert cell["paired_ratio"] is None
    assert not cell["guard_pass"]
    assert result["C1"]["median_gain_vs_c0"] is None


def test_inconclusive_absolute_control_never_passes_guard():
    result = study._summarize([_process("C0", r, constant=True) for r in range(3)])
    cell = result["C0"]["query_guards"]["idle-M02"]
    assert cell["analysis"]["status"] == "inconclusive"
    assert not cell["guard_pass"]
