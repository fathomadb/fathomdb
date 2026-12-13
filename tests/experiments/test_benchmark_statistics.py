"""Analytical contracts for offline query-cluster latency analysis."""

from __future__ import annotations

import json
import math

import pytest
from hypothesis import given, strategies as st

from experiments import benchmark_statistics as stats


def _samples(values):
    return [
        {"query_id": f"private-q{i}", "elapsed_ns": value * 1_000_000, "ids": ["private-hit"]}
        for _ in range(2)
        for i, value in enumerate(values)
    ]


def test_nearest_rank_has_analytical_quantiles():
    assert stats.nearest_rank_p95(list(range(1, 21))) == 19
    assert stats.nearest_rank_p95(list(range(100, 0, -1))) == 95
    assert stats.nearest_rank_p95([3]) == 3


@pytest.mark.parametrize("values", [[], [True], [-1], [math.nan], [math.inf]])
def test_quantiles_reject_invalid_measurements(values):
    with pytest.raises(ValueError):
        stats.nearest_rank_p95(values)


def test_bootstrap_keeps_query_blocks_and_is_reproducible():
    samples = _samples([1, 9])
    result = stats.analyze_p95(samples, expected_queries=2, repetitions=2)
    assert result == stats.analyze_p95(samples, expected_queries=2, repetitions=2)
    assert result["p95_ms"] == 9
    assert result["lower_ms"] == 1
    assert result["upper_ms"] == 9
    assert result["query_count"] == 2
    assert result["sample_count"] == 4
    assert "private-" not in json.dumps(result)


@given(st.lists(st.integers(min_value=1, max_value=1000), min_size=2, max_size=8))
def test_paired_cluster_resampling_preserves_exact_scaling(values):
    result = stats.analyze_p95(
        _samples(values), candidate_samples=_samples([2 * v for v in values]),
        expected_queries=len(values), repetitions=2, resamples=100,
    )
    assert result["ratio"]["point"] == 2
    assert result["ratio"]["lower"] == result["ratio"]["upper"] == 2
    assert result["ratio"]["status"] == "inconclusive"


@pytest.mark.parametrize("field,value", [("elapsed_ns", True), ("elapsed_ns", 1.5),
                                           ("elapsed_ns", -1), ("query_id", "")])
def test_samples_reject_invalid_values(field, value):
    samples = _samples([1, 9])
    samples[0][field] = value
    with pytest.raises(ValueError):
        stats.analyze_p95(samples, expected_queries=2, repetitions=2)


def test_missing_repeats_and_unpaired_queries_fail_closed():
    samples = _samples([1, 9])
    with pytest.raises(ValueError):
        stats.analyze_p95(samples[:-1], expected_queries=2, repetitions=2)
    candidate = _samples([2, 18])
    candidate[0]["query_id"] = "different"
    with pytest.raises(ValueError):
        stats.analyze_p95(samples, candidate_samples=candidate, expected_queries=2, repetitions=2)


def test_degenerate_observations_are_inconclusive():
    result = stats.analyze_p95(_samples([0, 0]), expected_queries=2, repetitions=2,
                               candidate_samples=_samples([1, 1]))
    assert result["status"] == "inconclusive"
    assert result["ratio"]["status"] == "inconclusive"
    assert result["ratio"]["point"] is None


@pytest.mark.parametrize("kwargs", [{"seed": True}, {"resamples": 0}, {"ratio_limit": math.inf}])
def test_analysis_rejects_invalid_policy(kwargs):
    with pytest.raises(ValueError):
        stats.analyze_p95(_samples([1, 9]), expected_queries=2, repetitions=2, **kwargs)


def test_degenerate_baseline_cannot_pass_ratio_gate():
    result = stats.analyze_p95(_samples([1, 1]), candidate_samples=_samples([1, 2]),
                               expected_queries=2, repetitions=2, ratio_limit=3)
    assert result["status"] == "inconclusive"
    assert result["ratio"]["status"] == "inconclusive"


def test_scratch_budget_is_checked_before_sample_decoding():
    with pytest.raises(ValueError, match="scratch budget"):
        stats.analyze_p95([], expected_queries=10001, repetitions=1, resamples=10000)


def test_cli_digest_binding_and_fresh_content_free_output(tmp_path, monkeypatch):
    import hashlib
    import sys

    source = tmp_path / "result.json"
    source.write_text(json.dumps({"schema_version": "sdk.result.v1", "status": "complete",
                                  "samples": _samples([1, 9])}))
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    output = tmp_path / "receipt.json"
    argv = ["statistics", str(source), digest, str(output), "--queries", "2", "--repetitions", "2"]
    monkeypatch.setattr(sys, "argv", argv)
    stats.main()
    receipt = json.loads(output.read_text())
    assert receipt["baseline_sha256"] == digest
    assert receipt["p95_ms"] == 9
    assert "private-" not in output.read_text()
    with pytest.raises(FileExistsError):
        stats.main()
    with pytest.raises(ValueError, match="digest mismatch"):
        stats._read_result(source, "0" * 64)
    source.write_text(json.dumps({"schema_version": "sdk.result.v1", "status": "blocked", "samples": []}))
    with pytest.raises(ValueError, match="complete"):
        stats._read_result(source, hashlib.sha256(source.read_bytes()).hexdigest())
