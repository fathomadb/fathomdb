"""Unit tests for Slice 20 WS-5: MCP driver fixes, search bounds, RSS helper, and v3 scoreboards."""

from __future__ import annotations

import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from experiments import competitive_run, competitive_runner, sdk_benchmark
from experiments.adapters import (
    fathomdb_fts,
    fathomdb_track3,
    hipporag2_track3,
    kuzu_track3,
    naive_rag_track2,
    sqlite_fts5,
    surrealdb_track3,
)
from experiments.adapters._common import peak_rss_mib
from experiments.sdk_drivers import mcp_driver


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def test_mcp_driver_resolve_graph_evidence_routes_to_fetch():
    caps = mcp_driver.execute({"schema_version": "sdk.driver.v1", "mode": "capabilities"})
    assert caps["status"] == "complete"
    assert caps["mcp_tools"]["engine.resolve_graph_evidence"] == "fetch"


def test_mcp_tool_args_three_arg_backwards_compatibility():
    args_fetch = mcp_driver._mcp_tool_args(
        "fetch", {"id": "q1", "text": "doc-1"}, {"view": {"valid_as_of": 1700000000}}
    )
    assert args_fetch == {"refs": ["l:doc-1"], "as_of": 1700000000}


def test_mcp_tool_args_mutual_exclusion_rules():
    # fetch: omit refs and as_of when evidence_refs or graph_evidence_refs are set
    fetch_ev = mcp_driver._mcp_tool_args(
        "fetch",
        {"id": "q1", "text": "ev-tok-1"},
        {
            "frozen_context": "fc-123",
            "evidence_refs": ["ev-tok-1"],
            "view": {"valid_as_of": 1700000000},
        },
        operation_id="engine.resolve_evidence",
    )
    assert fetch_ev == {"frozen_context": "fc-123", "evidence_refs": ["ev-tok-1"]}
    assert "refs" not in fetch_ev
    assert "as_of" not in fetch_ev

    fetch_graph_ev = mcp_driver._mcp_tool_args(
        "fetch",
        {"id": "q1", "text": "gev-tok-1"},
        {"frozen_context": "fc-123", "view": {"valid_as_of": 1700000000}},
        operation_id="engine.resolve_graph_evidence",
    )
    assert fetch_graph_ev == {
        "frozen_context": "fc-123",
        "graph_evidence_refs": ["gev-tok-1"],
    }
    assert "refs" not in fetch_graph_ev
    assert "as_of" not in fetch_graph_ev

    # expand: omit as_of when frozen_context is set
    expand_frozen = mcp_driver._mcp_tool_args(
        "expand",
        {"id": "q1", "text": "doc-1", "seed_id": "doc-1"},
        {"depth": 2, "frozen_context": "fc-123", "view": {"valid_as_of": 1700000000}},
        operation_id="graph.expand",
    )
    assert expand_frozen == {
        "refs": ["l:doc-1"],
        "max_depth": 2,
        "frozen_context": "fc-123",
    }
    assert "as_of" not in expand_frozen

    # search: omit freeze when frozen_context is set; forward mode/freeze otherwise
    search_frozen_ctx = mcp_driver._mcp_tool_args(
        "search",
        {"id": "q1", "text": "amber"},
        {"limit": 5, "freeze": True, "frozen_context": "fc-123"},
        operation_id="engine.search_frozen",
    )
    assert search_frozen_ctx == {
        "query": "amber",
        "limit": 5,
        "frozen_context": "fc-123",
    }
    assert "freeze" not in search_frozen_ctx

    search_text_only = mcp_driver._mcp_tool_args(
        "search",
        {"id": "q1", "text": "amber"},
        {"limit": 5},
        operation_id="engine.search_text_only",
    )
    assert search_text_only == {"query": "amber", "limit": 5, "mode": "text"}

    search_freeze = mcp_driver._mcp_tool_args(
        "search",
        {"id": "q1", "text": "amber"},
        {"limit": 5},
        operation_id="engine.search_with_evidence",
    )
    assert search_freeze == {"query": "amber", "limit": 5, "freeze": True}


@pytest.mark.parametrize(
    "op_id",
    [
        "engine.search_text_only",
        "engine.search_projected_text",
        "engine.search",
        "engine.search_frozen",
        "engine.search_with_evidence",
    ],
)
def test_aggregate_enforces_limit_on_pure_search_ops(op_id: str):
    fixture = {"queries": [{"id": "q1", "text": "amber"}]}
    case = {"operation_id": op_id, "family": "latency_capacity", "arguments": {"limit": 2}}

    ok_samples = [{"query_id": "q1", "elapsed_ns": 1000, "ids": ["l:1", "l:2"]}]
    metrics, _, _ = sdk_benchmark._aggregate(case, ok_samples, fixture)
    assert "p50_ms" in metrics

    bad_samples = [{"query_id": "q1", "elapsed_ns": 1000, "ids": ["l:1", "l:2", "l:3"]}]
    with pytest.raises(ValueError, match="result count exceeds declared limit"):
        sdk_benchmark._aggregate(case, bad_samples, fixture)


@pytest.mark.parametrize("op_id", ["graph.search_expand", "engine.search_expand_frozen"])
def test_aggregate_allows_expanded_ids_above_limit(op_id: str):
    fixture = {"queries": [{"id": "q1", "text": "amber"}]}
    case = {"operation_id": op_id, "family": "latency_capacity", "arguments": {"limit": 2}}
    samples = [
        {"query_id": "q1", "elapsed_ns": 1000, "ids": ["l:1", "l:2", "l:3", "l:4"]}
    ]
    metrics, ordered, _ = sdk_benchmark._aggregate(case, samples, fixture)
    assert "p50_ms" in metrics
    assert ordered["q1"] == ["l:1", "l:2", "l:3", "l:4"]


def test_fathomdb_fts_uses_shared_peak_rss_mib():
    assert fathomdb_fts.peak_rss_mib is peak_rss_mib


def test_render_scoreboards_renders_v3_competitive_result_v2_receipt(
    tmp_path: Path, monkeypatch
):
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)
    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text('[{"id":"d1"}]\n', encoding="utf-8")
    queries.write_text('[{"id":"q1","text":"hello"}]\n', encoding="utf-8")
    gold.write_text('{"q1":"yes"}\n', encoding="utf-8")

    adapter = tmp_path / "adapter.py"
    adapter.write_text(
        "import hashlib\n"
        "from pathlib import Path\n"
        "from experiments import _lib\n"
        "def run(definition, inputs, out):\n"
        "    src = Path(out) / 'source.json'\n"
        "    src.write_text('{}', encoding='utf-8')\n"
        "    sha = hashlib.sha256(src.read_bytes()).hexdigest()\n"
        "    return {\n"
        "        'schema_version': 'competitive.result.v1',\n"
        "        'case_id': definition['case_id'],\n"
        "        'config_sha256': _lib.config_sha256(definition),\n"
        "        'status': 'complete',\n"
        "        'reason': None,\n"
        "        'observed': {\n"
        "            'product_version': definition['product']['version'],\n"
        "            **definition['target_hardware'],\n"
        "            'settings': definition['settings'],\n"
        "            'workload': definition['workload'],\n"
        "            'measurement': definition['measurement'],\n"
        "            'queries_completed': 1,\n"
        "            'errors': 0,\n"
        "        },\n"
        "        'metrics': {'accuracy': 1.0, 'cost_usd': 0.0},\n"
        "        'source': {'url': None, 'locator': str(src), 'sha256': sha},\n"
        "        'comparability': 'candidate_match',\n"
        "    }\n",
        encoding="utf-8",
    )

    plan_file = tmp_path / "exp-v3.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema_version": "competitive.experiment.v3",
                "program_track": "COMP-02",
                "budget": {
                    "cap_usd": 50.0,
                    "reader_judge_model": "gemini-hydrogen",
                    "dry_run": True,
                },
                "run": {
                    "schema_version": "competitive.run.v1",
                    "case_id": "v3-scoreboard-test",
                    "scoreboard": "answer",
                    "product": {
                        "name": "FathomDB",
                        "version": "0.8.35",
                        "deployment": "embedded",
                    },
                    "evidence": {"kind": "local", "reference_url": None},
                    "workload": {
                        "name": "w-ws5",
                        "corpus_sha256": _sha(corpus),
                        "queries_sha256": _sha(queries),
                        "items": 1,
                        "queries": 1,
                        "search_mode": "fts",
                        "top_k": 10,
                        "filter": "none",
                    },
                    "measurement": {
                        "boundary": "e2e",
                        "cache_state": "steady",
                        "concurrency": 1,
                        "repetitions": 1,
                        "seed": 1,
                    },
                    "target_hardware": {
                        "cpu": "test-cpu",
                        "cores": 4,
                        "ram_gib": 16,
                        "storage": "ssd",
                        "gpu": "none",
                    },
                    "settings": {"reader_threads": 1},
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": "ws5-adapter",
                    "path": str(adapter),
                    "sha256": _sha(adapter),
                    "timeout_s": 30,
                },
                "inputs": {
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                },
                "output": {
                    "schema_version": "competitive.result.v2",
                    "metrics": ["accuracy", "cost_usd"],
                },
            }
        ),
        encoding="utf-8",
    )

    receipts_root = tmp_path / "receipts"
    run_id, _ = competitive_runner.run_experiment(
        plan_file,
        tmp_path / "out",
        receipts_root,
        ts=datetime(2026, 12, 5, 13, 0, tzinfo=UTC),
    )

    rendered = competitive_run.render_scoreboards(receipts_root / "runs")
    assert run_id in rendered
    assert "ws5-adapter" in rendered
    assert "FathomDB 0.8.35" in rendered
    assert "hash_linked_local" in rendered
    assert "candidate_match" in rendered
    assert "accuracy=1" in rendered
    assert "Invalid evidence" not in rendered


def test_v3_output_metrics_forwarded_and_honored_across_tracks(
    tmp_path: Path, monkeypatch
):
    monkeypatch.setattr(competitive_runner._lib, "EXPERIMENTS_DIR", tmp_path)

    corpus = tmp_path / "corpus.json"
    queries = tmp_path / "queries.json"
    gold = tmp_path / "gold.json"
    corpus.write_text(
        json.dumps(
            [
                {
                    "id": "d1",
                    "body": "amber beacon protocol",
                    "revision_id": "rev1",
                    "source_offset": 0,
                    "scope": "s1",
                    "kind": "note",
                },
                {
                    "id": "d2",
                    "body": "cobalt harbor signal",
                    "revision_id": "rev2",
                    "source_offset": 0,
                    "scope": "s1",
                    "kind": "note",
                },
            ]
        ),
        encoding="utf-8",
    )
    queries.write_text(
        json.dumps([{"id": "q1", "text": "amber beacon", "scope": "s1"}]),
        encoding="utf-8",
    )
    gold.write_text(
        json.dumps(
            {
                "q1": {
                    "answer": "amber beacon protocol",
                    "evidence_ids": ["d1"],
                    "scope": "s1",
                    "abstain": False,
                }
            }
        ),
        encoding="utf-8",
    )

    sqlite_adapter = Path(sqlite_fts5.__file__).resolve()
    subset_metrics = ["recall_at_5", "recall_at_10", "ndcg_at_10", "mrr"]
    plan_file = tmp_path / "plan.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema_version": "competitive.experiment.v3",
                "program_track": None,
                "budget": {
                    "cap_usd": 1.0,
                    "reader_judge_model": "gemini-hydrogen",
                    "dry_run": True,
                },
                "run": {
                    "schema_version": "competitive.run.v1",
                    "case_id": "ws5-sqlite-subset-metrics",
                    "scoreboard": "retrieval",
                    "product": {
                        "name": "SQLite FTS5",
                        "version": "3.45",
                        "deployment": "embedded",
                    },
                    "evidence": {"kind": "local", "reference_url": None},
                    "workload": {
                        "name": "mini",
                        "corpus_sha256": _sha(corpus),
                        "queries_sha256": _sha(queries),
                        "items": 2,
                        "queries": 1,
                        "search_mode": "fts",
                        "top_k": 5,
                        "filter": "none",
                    },
                    "measurement": {
                        "boundary": "e2e",
                        "cache_state": "steady",
                        "concurrency": 1,
                        "repetitions": 1,
                        "seed": 1,
                    },
                    "target_hardware": {
                        "cpu": "test-cpu",
                        "cores": 4,
                        "ram_gib": 16,
                        "storage": "ssd",
                        "gpu": "none",
                    },
                    "settings": {"reader_threads": 1},
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": "sqlite-fts5",
                    "path": str(sqlite_adapter),
                    "sha256": _sha(sqlite_adapter),
                    "timeout_s": 30,
                },
                "inputs": {
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                },
                "output": {
                    "schema_version": "competitive.result.v2",
                    "metrics": subset_metrics,
                },
            }
        ),
        encoding="utf-8",
    )

    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        tmp_path / "out-sqlite",
        tmp_path / "receipts",
        ts=datetime(2026, 12, 5, 13, 5, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    comp_res = rec["metrics"]["competitive_result"]
    assert comp_res["status"] == "complete"
    assert list(comp_res["metrics"]) == subset_metrics

    # Track 2: naive_rag_track2 honors output_metrics in context
    t2_def = {
        "schema_version": "competitive.run.v1",
        "case_id": "ws5-track2-subset",
        "scoreboard": "answer",
        "product": {"name": "NaiveRAG", "version": "1.0", "deployment": "embedded"},
        "evidence": {"kind": "local", "reference_url": None},
        "workload": {
            "name": "mini",
            "corpus_sha256": _sha(corpus),
            "queries_sha256": _sha(queries),
            "items": 2,
            "queries": 1,
            "search_mode": "vector",
            "top_k": 2,
            "filter": "none",
        },
        "measurement": {
            "boundary": "e2e",
            "cache_state": "steady",
            "concurrency": 1,
            "repetitions": 1,
            "seed": 1,
        },
        "target_hardware": {
            "cpu": "test-cpu",
            "cores": 4,
            "ram_gib": 16,
            "storage": "ssd",
            "gpu": "none",
        },
        "settings": {"chunk_size": 100, "chunk_overlap": 10},
    }
    t2_res = naive_rag_track2.run(
        t2_def,
        {"corpus": corpus, "queries": queries, "gold": gold},
        tmp_path / "out-track2",
        context={
            "budget": {"cap_usd": 1.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True},
            "output_metrics": ["accuracy", "cost_usd"],
        },
    )
    assert list(t2_res["metrics"]) == ["accuracy", "cost_usd"]

    # Track 3: _build_metrics honors output_metrics across all Track 3 adapters
    per_item = [
        {"correct": True, "f1": 0.75, "grounded": True, "attributed": True, "temporal_correct": True}
    ]
    t3_ctx = {"output_metrics": ["accuracy", "f1", "temporal_correctness"]}
    for mod in (fathomdb_track3, kuzu_track3, hipporag2_track3):
        kwargs: dict[str, object] = {
            "per_item": per_item,
            "timings_ms": [1.0],
            "ingest_s": 0.1,
            "num_items": 1,
            "totals": {"cost_usd": 0.0, "total_tokens": 0, "tool_calls": 1},
            "context": t3_ctx,
        }
        if mod is not hipporag2_track3:
            kwargs["storage_mib"] = 0.1
        filtered = mod._build_metrics("answer", **kwargs)
        assert list(filtered) == ["accuracy", "f1", "temporal_correctness"]
        assert filtered["f1"] == 0.75

    surreal_filtered = surrealdb_track3._build_metrics(
        "answer",
        per_item=per_item,
        timings_ms=[1.0],
        ingest_s=0.1,
        num_items=1,
        storage_mib=0.1,
        driver_rss_mib=1.0,
        totals={"cost_usd": 0.0, "total_tokens": 0, "tool_calls": 1},
        context=t3_ctx,
    )
    assert list(surreal_filtered) == ["accuracy", "f1", "temporal_correctness"]
    assert surreal_filtered["f1"] == 0.75
