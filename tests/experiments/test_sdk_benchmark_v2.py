"""Tests for 0.8.35 sdk.experiment.v2, MCP driver, cross-platform RSS, and CIs."""

from __future__ import annotations

import platform
import json

import pytest

from experiments import sdk_benchmark
from experiments.sdk_drivers import mcp_driver, python_driver


def test_mcp_driver_advertises_9_tools_and_blocks_unsafe_ops():
    caps = mcp_driver.execute({"schema_version": "sdk.driver.v1", "mode": "capabilities"})
    assert caps["status"] == "complete"
    assert len(caps["governed_tools"]) == 9
    assert "actuate" in caps["governed_tools"]
    assert "put_latest_state" in caps["governed_tools"]
    for forbidden in (
        "engine.erase_source",
        "engine.purge",
        "engine.backup",
        "engine.compact",
        "engine.write",
    ):
        assert forbidden in caps["unsupported_operations"]
        res = mcp_driver.execute(
            {
                "schema_version": "sdk.driver.v1",
                "mode": "run-repetition",
                "operation_id": forbidden,
            }
        )
        assert res["status"] == "blocked"
        assert res["error"]["kind"] == "unsupported_operation"


def test_mcp_driver_run_repetition_and_tool_args():
    args_fetch = mcp_driver._mcp_tool_args(
        "fetch", {"id": "q1", "text": "doc-1"}, {"view": {"valid_as_of": 1700000000}}
    )
    assert args_fetch == {"refs": ["l:doc-1"], "as_of": 1700000000}
    args_expand = mcp_driver._mcp_tool_args(
        "expand", {"id": "q1", "text": "l:doc-1"}, {"depth": 2, "view": {"valid_as_of": 1700000005}}
    )
    assert args_expand == {"refs": ["l:doc-1"], "max_depth": 2, "as_of": 1700000005}
    extracted_hits = mcp_driver._extract_ids({"result": {"structuredContent": {"hits": [{"id": "l:doc-1"}]}}})
    assert extracted_hits == ["l:doc-1"]
    extracted_targets = mcp_driver._extract_ids(
        {"result": {"structuredContent": {"targets": [{"ref": "l:doc-2"}, {"ref": "l:missing", "error": {"code": "not_found"}}]}}}
    )
    assert extracted_targets == ["l:doc-2"]
    assert mcp_driver._store_config("/tmp/db.sqlite", "search")["stores"]["default"] == {
        "path": "/tmp/db.sqlite",
        "eager": True,
        "allow_writes": False,
    }
    assert mcp_driver._store_config("/tmp/db.sqlite", "actuate")["stores"]["default"] == {
        "path": "/tmp/db.sqlite",
        "eager": True,
        "allow_writes": True,
        "scope": "bench",
    }

    class _FakeMcpClient:
        def run_repetition(self, raw):
            return [{"query_id": "q1", "elapsed_ns": 1000, "ids": ["l:doc-1"]}]

    res = mcp_driver.execute(
        {
            "schema_version": "sdk.driver.v1",
            "mode": "run-repetition",
            "operation_id": "engine.search_text_only",
            "operation_version": 1,
            "sdk_version": "0.8.35",
            "mcp_bin": "/nonexistent/fathomdb-mcp",
            "arguments": {"limit": 10},
            "queries": [{"id": "q1", "text": "amber"}],
        },
        mcp_client=_FakeMcpClient(),
    )
    assert res["status"] == "complete"
    assert res["identity"]["sdk_version"] == "0.8.35"
    assert res["effective_options"] == {"limit": 10}
    assert res["samples"][0]["ids"] == ["l:doc-1"]


def test_sdk_v2_example_loads_cleanly():
    plan, _ = sdk_benchmark.load_plan("experiments/configs/sdk/sdk-v2.example.json")
    assert plan["schema_version"] == "sdk.experiment.v2"
    assert [a["sdk"] for a in plan["arms"]] == ["python", "typescript", "rust", "mcp"]


def test_python_driver_peak_rss_positive_on_supported_os():
    rss = python_driver._peak_rss_bytes()
    if platform.system() in {"Linux", "Darwin", "Windows"}:
        assert isinstance(rss, int) and rss > 0


def test_bootstrap_ci95_bounds_and_determinism():
    lo1, hi1 = sdk_benchmark.bootstrap_ci95([1.0, 2.0, 3.0, 4.0, 5.0], seed=42, resamples=200)
    lo2, hi2 = sdk_benchmark.bootstrap_ci95([1.0, 2.0, 3.0, 4.0, 5.0], seed=42, resamples=200)
    assert (lo1, hi1) == (lo2, hi2)
    assert 1.0 <= lo1 <= 3.0 <= hi1 <= 5.0
    assert sdk_benchmark.bootstrap_ci95([2.5]) == (2.5, 2.5)


def test_sdk_v2_metrics_registered():
    assert "ingest_to_ready_ms" in sdk_benchmark._METRICS["latency_capacity"]
    assert "complete_evidence_recall" in sdk_benchmark._METRICS["retrieval"]
    assert "exact_citation_accuracy" in sdk_benchmark._METRICS["retrieval"]
    assert "abstention_f1" in sdk_benchmark._METRICS["retrieval"]
    assert "historical_path_exact_match" in sdk_benchmark._METRICS["retrieval"]
    assert "scope_isolation_violations" in sdk_benchmark._METRICS["retrieval"]
    assert "tokens_per_verified_answer" in sdk_benchmark._METRICS["answer"]
    assert "tool_calls_per_verified_answer" in sdk_benchmark._METRICS["answer"]


def test_sdk_v2_accepts_existing_ce_options(tmp_path):
    plan, _ = sdk_benchmark.load_plan("experiments/configs/sdk/sdk-v2.example.json")
    case = plan["cases"][0]
    case["operation_id"] = "engine.search"
    case["arguments"].update(rerank_depth=20, pool_n=20)
    path = tmp_path / "plan.json"
    path.write_text(json.dumps(plan))
    loaded, _ = sdk_benchmark.load_plan(path)
    assert loaded["cases"][0]["arguments"]["rerank_depth"] == 20
    assert loaded["cases"][0]["arguments"]["pool_n"] == 20


@pytest.mark.parametrize("key", ["rerank_depth", "pool_n"])
@pytest.mark.parametrize("value", [True, -1, 1.5, "20", 2**32])
def test_sdk_v2_rejects_invalid_ce_options(tmp_path, key, value):
    plan, _ = sdk_benchmark.load_plan("experiments/configs/sdk/sdk-v2.example.json")
    plan["cases"][0]["operation_id"] = "engine.search"
    plan["cases"][0]["arguments"][key] = value
    path = tmp_path / "plan.json"
    path.write_text(json.dumps(plan))
    with pytest.raises(ValueError, match=key):
        sdk_benchmark.load_plan(path)


def test_ce_plan_preflight_refuses_unsupported_shared_arms():
    plan, _ = sdk_benchmark.load_plan("experiments/configs/sdk/sdk-v2.example.json")
    plan["cases"][0]["operation_id"] = "engine.search"
    plan["cases"][0]["arguments"].update(rerank_depth=20, pool_n=20)
    with pytest.raises(ValueError, match="Python"):
        sdk_benchmark._validate_ce_arms(plan)
    plan["arms"] = plan["arms"][:1]
    sdk_benchmark._validate_ce_arms(plan)
