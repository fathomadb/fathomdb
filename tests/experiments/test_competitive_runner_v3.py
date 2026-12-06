"""Tests for 0.8.35 competitive.experiment.v3, budget guard, and expanded metrics."""

from __future__ import annotations

import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from experiments import competitive_product, competitive_run, competitive_runner


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def test_competitive_v3_budget_and_model_guard():
    competitive_runner.validate_llm_budget(12.5, cap_usd=50.0, model="gemini-hydrogen")
    with pytest.raises(ValueError, match="exceeds cap"):
        competitive_runner.validate_llm_budget(50.01, cap_usd=50.0, model="gemini-hydrogen")
    with pytest.raises(ValueError, match=r"exceeds \$50.00 ceiling"):
        competitive_runner.validate_llm_budget(1.0, cap_usd=60.0, model="gemini-hydrogen")
    with pytest.raises(ValueError, match="finite"):
        competitive_runner.validate_llm_budget(float("nan"), cap_usd=50.0, model="gemini-hydrogen")
    with pytest.raises(ValueError, match="reader/judge model"):
        competitive_runner.validate_llm_budget(1.0, cap_usd=50.0, model="other-model")


def test_competitive_v3_rejects_tmp_receipt_paths():
    competitive_runner.validate_safe_receipt_path("experiments/runs/sample/record.json")
    with pytest.raises(ValueError, match="/tmp"):
        competitive_runner.validate_safe_receipt_path("/tmp/leak/record.json")
    with pytest.raises(ValueError, match="historical note"):
        competitive_runner.validate_safe_receipt_path("dev/performance-benchmarking/2026-10-15-comp-01-result.md")


def test_competitive_v3_example_loads_cleanly():
    plan, _ = competitive_runner.load_plan("experiments/configs/competitive/experiment-v3.example.json")
    assert plan["schema_version"] == "competitive.experiment.v3"
    assert plan["budget"]["cap_usd"] == 50.0
    assert plan["budget"]["reader_judge_model"] == "gemini-hydrogen"


def test_competitive_v3_preflight_and_dry_run_budget_enforcement(tmp_path: Path, monkeypatch):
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
        "        'metrics': {'accuracy': 1.0, 'cost_usd': 0.25},\n"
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
                "program_track": None,
                "budget": {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True},
                "run": {
                    "schema_version": "competitive.run.v1",
                    "case_id": "v3-dry-run-test",
                    "scoreboard": "answer",
                    "product": {"name": "FathomDB", "version": "0.8.35", "deployment": "embedded"},
                    "evidence": {"kind": "local", "reference_url": None},
                    "workload": {
                        "name": "w",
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
                    "target_hardware": {"cpu": "test", "cores": 4, "ram_gib": 16, "storage": "ssd", "gpu": "none"},
                    "settings": {"reader_threads": 1},
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": "test-adapter",
                    "path": str(adapter),
                    "sha256": _sha(adapter),
                    "timeout_s": 30,
                },
                "inputs": {
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                },
                "output": {"schema_version": "competitive.result.v2", "metrics": ["accuracy", "cost_usd"]},
            }
        ),
        encoding="utf-8",
    )
    pre = competitive_runner.preflight(plan_file, tmp_path / "out")
    assert pre["budget"]["dry_run"] is True
    receipts_root = tmp_path / "receipts"
    # dry_run=True with cost_usd=0.25 must block as dry_run_budget_violation
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        tmp_path / "out",
        receipts_root,
        ts=datetime(2026, 12, 5, 12, 0, tzinfo=UTC),
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    assert rec["metrics"]["competitive_result"]["schema_version"] == "competitive.result.v2"
    assert rec["metrics"]["competitive_result"]["status"] == "blocked"
    assert rec["metrics"]["competitive_result"]["reason"] == "dry_run_budget_violation"
    row = competitive_product.validate_receipt(rec, tmp_path / "out")
    assert row["evidence_status"] == "verified_local"


def test_competitive_v3_complete_zero_cost_dry_run(tmp_path: Path, monkeypatch):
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
    plan_file = tmp_path / "exp-v3-ok.json"
    plan_file.write_text(
        json.dumps(
            {
                "schema_version": "competitive.experiment.v3",
                "program_track": None,
                "budget": {"cap_usd": 50.0, "reader_judge_model": "gemini-hydrogen", "dry_run": True},
                "run": {
                    "schema_version": "competitive.run.v1",
                    "case_id": "v3-dry-run-ok",
                    "scoreboard": "answer",
                    "product": {"name": "FathomDB", "version": "0.8.35", "deployment": "embedded"},
                    "evidence": {"kind": "local", "reference_url": None},
                    "workload": {
                        "name": "w",
                        "corpus_sha256": _sha(corpus),
                        "queries_sha256": _sha(queries),
                        "items": 1,
                        "queries": 1,
                        "search_mode": "fts",
                        "top_k": 10,
                        "filter": "none",
                    },
                    "measurement": {"boundary": "e2e", "cache_state": "steady", "concurrency": 1, "repetitions": 1, "seed": 1},
                    "target_hardware": {"cpu": "test", "cores": 4, "ram_gib": 16, "storage": "ssd", "gpu": "none"},
                    "settings": {"reader_threads": 1},
                },
                "adapter": {
                    "protocol": "competitive.adapter.v1",
                    "id": "test-adapter",
                    "path": str(adapter),
                    "sha256": _sha(adapter),
                    "timeout_s": 30,
                },
                "inputs": {
                    "corpus": {"path": str(corpus), "sha256": _sha(corpus)},
                    "queries": {"path": str(queries), "sha256": _sha(queries)},
                    "gold": {"path": str(gold), "sha256": _sha(gold)},
                },
                "output": {"schema_version": "competitive.result.v2", "metrics": ["accuracy", "cost_usd"]},
            }
        ),
        encoding="utf-8",
    )
    out_dir = tmp_path / "out"
    ckpt_dir = tmp_path / "checkpoints"
    _, run_dir = competitive_runner.run_experiment(
        plan_file,
        out_dir,
        tmp_path / "receipts",
        ts=datetime(2026, 12, 5, 12, 5, tzinfo=UTC),
        checkpoint_root=ckpt_dir,
    )
    rec = json.loads((run_dir / "record.json").read_text(encoding="utf-8"))
    assert rec["metrics"]["competitive_result"]["schema_version"] == "competitive.result.v2"
    assert rec["metrics"]["competitive_result"]["status"] == "complete"
    row = competitive_product.validate_receipt(rec, out_dir)
    assert row["evidence_status"] == "verified_local"
    assert row["comparability"] == "candidate_match"
    exec_cfg = json.loads((out_dir / "execution-config.json").read_text(encoding="utf-8"))
    assert "checkpoint_root" not in exec_cfg


def test_competitive_run_v3_metrics_registered():
    assert "ingest_to_ready_ms" in competitive_run._METRICS["latency_capacity"]
    assert "ci95_low_ms" in competitive_run._METRICS["latency_capacity"]
    assert "ci95_high_ms" in competitive_run._METRICS["latency_capacity"]
    assert "complete_evidence_recall" in competitive_run._METRICS["retrieval"]
    assert "exact_citation_accuracy" in competitive_run._METRICS["retrieval"]
    assert "abstention_f1" in competitive_run._METRICS["retrieval"]
    assert "historical_path_exact_match" in competitive_run._METRICS["retrieval"]
    assert "scope_isolation_violations" in competitive_run._METRICS["retrieval"]
    assert "tokens_per_verified_answer" in competitive_run._METRICS["answer"]
    assert "tool_calls_per_verified_answer" in competitive_run._METRICS["answer"]
    for latency_key in ("p50_ms", "p95_ms", "answer_ms", "judge_ms"):
        assert latency_key in competitive_run._METRICS["answer"]
        assert latency_key not in competitive_run._PROPORTIONS
